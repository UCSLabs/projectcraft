//! Work around the status date, as Microsoft Project's Advanced options and Update Project.
//!
//! Progress entered on a task can say it was worked on when it wasn't planned to be: the part done
//! lies after the status date, or the part left before it. With [`StatusMoves`] on, entering the
//! progress puts them right: the done part ends, or the rest starts, at the end of the status
//! date, with a split between them where they no longer meet. All off unless chosen, as in Project.
//!
//! [`Project::reschedule_after`] does the same for a whole plan at once: no work left before a
//! date.

use serde::{Deserialize, Serialize};

use crate::resource_calendar::{Counted, Work, count_to, moment_at};
use crate::split::MAX_SPLITS;
use crate::{Constraint, Date, MAX_MINUTES, MINUTES_IN_DAY, ModelError, Moment, Project, Schedule, Split, TaskId};

/// What entering progress moves to the status date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusMoves {
    /// A done part that ends after it ends there instead.
    pub completed_back: bool,
    /// And the rest starts there too, not where it was.
    pub remaining_back: bool,
    /// The rest of a task, where it would start before it, starts there instead.
    pub remaining_forward: bool,
    /// And the done part ends there too, not where it was.
    pub completed_forward: bool,
}

impl StatusMoves {
    pub fn is_none(&self) -> bool {
        *self == StatusMoves::default()
    }
}

/// Where a started task's done part ends and the rest starts, in minutes on its calendar.
struct Parts {
    stop: i64,
    resume: i64,
}

/// The end of `day`.
fn end_of(day: Date) -> Moment {
    Moment { date: day, minute: MINUTES_IN_DAY }
}

impl Project {
    /// After progress is entered on `id`: moves its parts to the status date as the options say.
    /// `typed` when the entry gave an actual date, which stays.
    pub(crate) fn settle_at_status(&mut self, id: TaskId, typed: bool) -> Result<(), ModelError> {
        let o = self.options.status_moves;
        let Some(status) = self.status_date.filter(|_| !o.is_none()) else { return Ok(()) };
        self.move_parts(id, end_of(status), |now, was| {
            let mut to = Parts { stop: was.stop, resume: was.resume };
            if was.stop > now && o.completed_back && !typed {
                to.stop = now;
                if o.remaining_back {
                    to.resume = now;
                }
            } else if was.resume < now && o.remaining_forward {
                to.resume = now;
                if o.completed_forward && !typed {
                    to.stop = now;
                }
            }
            to
        })
    }

    /// Update Project's "Reschedule uncompleted work to start after": on each of `tasks` (every
    /// task when `None`), the work not done by the end of `after` starts then. A task not started
    /// gets a Start No Earlier Than of the day after, unless its own constraint is of another
    /// kind; a manual one is left alone. `s` is this project's schedule.
    pub fn reschedule_after(&mut self, s: &Schedule, tasks: Option<&[TaskId]>, after: Date) -> Result<(), ModelError> {
        let chosen = self.chosen_rows(tasks)?;
        let next = after.add_days(1).ok_or_else(|| ModelError::Invalid("no day comes after that".into()))?;
        let mut started = Vec::new();
        for (row, t) in self.tasks.iter_mut().enumerate() {
            if !chosen.get(row).copied().unwrap_or(false) || t.is_complete() || t.manual.is_some() {
                continue;
            }
            let d = s.tasks.get(&t.id).ok_or(ModelError::NoTask(t.id))?;
            if t.actual_duration > 0 {
                started.push(t.id);
            } else if t.actual_start.is_none() && d.start_at < end_of(after) {
                match t.constraint {
                    Constraint::Asap => t.constraint = Constraint::StartNoEarlierThan(next.into()),
                    Constraint::StartNoEarlierThan(d) if d.date < next => t.constraint = Constraint::StartNoEarlierThan(next.into()),
                    _ => {}
                }
            }
        }
        for id in started {
            self.move_parts(id, end_of(after), |now, was| Parts { stop: was.stop, resume: was.resume.max(now) })?;
        }
        Ok(())
    }

    /// Moves the done part of each of `ids` to end at the status date, or (`completed` false) the
    /// rest to start there, whichever way that is. A task not started has only a rest.
    pub fn move_to_status(&mut self, ids: &[TaskId], completed: bool) -> Result<(), ModelError> {
        let status = self.status_date.ok_or_else(|| ModelError::Invalid("there is no status date to move work to: set one first".into()))?;
        let next = status.add_days(1).ok_or_else(|| ModelError::Invalid("no day comes after that".into()))?;
        let chosen = self.chosen_rows(Some(ids))?;
        let mut started = Vec::new();
        for (t, _) in self.tasks.iter_mut().zip(chosen).filter(|(t, chosen)| *chosen && t.manual.is_none()) {
            if t.actual_duration > 0 {
                started.push(t.id);
            } else if !completed && t.actual_start.is_none() && matches!(t.constraint, Constraint::Asap | Constraint::StartNoEarlierThan(_)) {
                t.constraint = Constraint::StartNoEarlierThan(next.into());
            }
        }
        for id in started {
            self.move_parts(id, end_of(status), |now, was| match completed {
                true => Parts { stop: now, resume: was.resume.max(now) },
                false => Parts { stop: was.stop, resume: now },
            })?;
        }
        Ok(())
    }

    /// Moves the done part of a task in progress and the rest of it to where `to` says, given
    /// where `now` is and where they are. Without [`crate::Options::whole_in_progress`] a split
    /// comes between them; with it the rest stays joined to the done part.
    fn move_parts(&mut self, id: TaskId, now: Moment, to: impl Fn(i64, &Parts) -> Parts) -> Result<(), ModelError> {
        self.keep_wait(id)?;
        let t = self.task(id)?;
        let done = t.actual_duration;
        let Some(start) = t.actual_start.filter(|_| done > 0 && !t.is_complete() && done < t.duration) else { return Ok(()) };
        // On the calendar splits are counted on.
        let time = self.breaks_on(t);
        let cal = Counted::new(&time);
        let span = t.with_splits(done);
        // Counted from a day early enough for the done part to end at `now`.
        let weeks = span.checked_div(cal.per_week()).unwrap_or(0).saturating_add(2).min(MAX_MINUTES);
        let first = self.start.min(start.date).min(now.date);
        let from = first.add_days(weeks.saturating_mul(-7).max(-crate::MAX_ACTUAL_DAYS)).unwrap_or(first);
        let at = |m: Moment| count_to(&cal, from, m);
        let was = Parts { stop: at(start).saturating_add(span), resume: at(start).saturating_add(t.resumes_after(done)) };
        let to = to(at(now), &was);
        let gap = if self.options.whole_in_progress { was.resume - was.stop } else { to.resume - to.stop };
        let gap = gap.clamp(0, MAX_MINUTES);
        let moved = if to.stop == was.stop { Some(start) } else { moment_at(&cal, from, to.stop.saturating_sub(span), true) };
        let moved = moved.ok_or_else(|| ModelError::Invalid(format!("{} has no working time to move to", t.name)))?;
        self.check_actual(moved)?;
        let mut splits: Vec<Split> = t.splits.iter().copied().filter(|s| s.after != done).collect();
        if gap > 0 {
            splits.push(Split::new(done, gap));
            splits.sort_by_key(|s| s.after);
        }
        if splits.len() > MAX_SPLITS {
            return Err(ModelError::Invalid("a task holds at most 100 splits".into()));
        }
        let t = self.task_mut(id)?;
        (t.actual_start, t.splits) = (Some(moved), splits);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, schedule};

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    /// A four-day task from `start`, status Wednesday 7 January 2026, half done under `o`: its
    /// actual start, where the rest starts, and its finish.
    fn half_done(start: &str, o: StatusMoves, whole: bool) -> [String; 3] {
        let mut p = Project::new("t", d("2026-01-01"));
        let id = p.add_task("Dig", 4 * 480).unwrap();
        p.task_mut(id).unwrap().constraint = Constraint::StartNoEarlierThan(d(start).into());
        p.status_date = Some(d("2026-01-07"));
        (p.options.status_moves, p.options.whole_in_progress) = (o, whole);
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        let s = schedule(&p).unwrap();
        let t = &s.tasks[&id];
        assert_eq!((t.percent_complete, p.task(id).unwrap().duration), (50, 4 * 480));
        let rest = s.segments.get(&id).map_or("joined".into(), |parts| parts[1].0.date.to_string());
        [t.start_at.date.to_string(), rest, t.finish_at.date.to_string()]
    }

    #[test]
    fn progress_moves_its_parts_to_the_status_date() {
        let off = StatusMoves::default();
        // Planned for Monday 12 to Thursday 15, after the status date.
        let late = |o, whole| half_done("2026-01-12", o, whole);
        assert_eq!(late(off, false), ["2026-01-12", "joined", "2026-01-15"]);
        let back = StatusMoves { completed_back: true, ..off };
        assert_eq!(late(back, false), ["2026-01-06", "2026-01-14", "2026-01-15"], "the rest stays");
        assert_eq!(late(StatusMoves { remaining_back: true, ..back }, false), ["2026-01-06", "joined", "2026-01-09"]);
        // Planned for Thursday 1 to Tuesday 6, all before it.
        let early = |o, whole| half_done("2026-01-01", o, whole);
        assert_eq!(early(back, false), ["2026-01-01", "joined", "2026-01-06"]);
        let forward = StatusMoves { remaining_forward: true, ..off };
        assert_eq!(early(forward, false), ["2026-01-01", "2026-01-08", "2026-01-09"]);
        assert_eq!(early(forward, true), ["2026-01-01", "joined", "2026-01-06"], "never split");
        assert_eq!(early(StatusMoves { completed_forward: true, ..forward }, false), ["2026-01-06", "joined", "2026-01-09"]);
    }

    /// The done part can end at a status date just after the project starts.
    #[test]
    fn a_part_moved_back_can_start_before_the_project() {
        let mut p = Project::new("t", d("2026-01-07"));
        let id = p.add_task("Dig", 10 * 480).unwrap();
        (p.status_date, p.options.status_moves.completed_back) = (Some(d("2026-01-07")), true);
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        assert_eq!(p.task(id).unwrap().actual_start.unwrap().date, d("2026-01-01"));
        // A typed actual start stays.
        let start = Moment { date: d("2026-01-08"), minute: 480 };
        p.set_progress(id, &Progress { percent: Some(50), actual_start: Some(start), ..Progress::default() }).unwrap();
        assert_eq!(p.task(id).unwrap().actual_start, Some(start));
    }

    #[test]
    fn parts_move_to_the_status_date_by_hand() {
        for (start, completed, want) in [
            ("2026-01-12", true, ["2026-01-06", "2026-01-14", "2026-01-15"]),
            ("2026-01-12", false, ["2026-01-12", "joined", "2026-01-15"]),
            ("2026-01-01", true, ["2026-01-06", "joined", "2026-01-09"]),
            ("2026-01-01", false, ["2026-01-01", "2026-01-08", "2026-01-09"]),
        ] {
            let mut p = Project::new("t", d("2026-01-01"));
            let (id, idle) = (p.add_task("Dig", 4 * 480).unwrap(), p.add_task("Idle", 480).unwrap());
            p.task_mut(id).unwrap().constraint = Constraint::StartNoEarlierThan(d(start).into());
            p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
            assert!(p.move_to_status(&[id], completed).is_err(), "no status date");
            p.status_date = Some(d("2026-01-07"));
            p.move_to_status(&[id, idle], completed).unwrap();
            let s = schedule(&p).unwrap();
            let rest = s.segments.get(&id).map_or("joined".into(), |parts| parts[1].0.date.to_string());
            let t = &s.tasks[&id];
            assert_eq!([t.start_at.date.to_string(), rest, t.finish_at.date.to_string()], want, "{start} {completed}");
            assert_eq!(s.tasks[&idle].start_at.date, d(if completed { "2026-01-01" } else { "2026-01-08" }));
        }
    }

    #[test]
    fn unfinished_work_is_rescheduled_after_a_day() {
        let mut p = Project::new("t", d("2026-01-01"));
        let ids: Vec<TaskId> = ["Done", "Begun", "Waiting", "Fixed", "Later"].iter().map(|n| p.add_task(*n, 4 * 480).unwrap()).collect();
        p.set_progress(ids[0], &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        p.set_progress(ids[1], &Progress { percent: Some(25), ..Progress::default() }).unwrap();
        p.task_mut(ids[3]).unwrap().constraint = Constraint::MustStartOn(d("2026-01-05").into());
        p.task_mut(ids[4]).unwrap().constraint = Constraint::StartNoEarlierThan(d("2026-02-02").into());
        let s = schedule(&p).unwrap();
        p.reschedule_after(&s, None, d("2026-01-07")).unwrap();
        let s = schedule(&p).unwrap();
        let dates = ids.iter().map(|i| (s.tasks[i].start_at.date.to_string(), s.tasks[i].finish_at.date.to_string())).collect::<Vec<_>>();
        let want = [
            ("2026-01-01", "2026-01-06"),
            ("2026-01-01", "2026-01-12"),
            ("2026-01-08", "2026-01-13"),
            ("2026-01-05", "2026-01-08"),
            ("2026-02-02", "2026-02-05"),
        ];
        assert_eq!(dates, want.map(|(a, b)| (a.to_owned(), b.to_owned())));
        assert_eq!(s.segments[&ids[1]][1].0.date, d("2026-01-08"));
        // Again changes nothing.
        let before = p.clone();
        p.reschedule_after(&s, None, d("2026-01-07")).unwrap();
        assert_eq!(p.tasks, before.tasks);
        assert!(p.reschedule_after(&s, None, d("9999-12-31")).is_err());
    }

    /// A break is counted on the calendar of whoever works on the task: Ann works Saturdays, and
    /// the rest of the task still starts the day after the status date, or when B lets it.
    #[test]
    fn a_break_is_counted_in_its_resource_s_time() {
        let mut p = Project::new("t", d("2026-01-05"));
        let (b, id) = (p.add_task("B", 10 * 480).unwrap(), p.add_task("Dig", 4 * 480).unwrap());
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.resource_mut(ann).unwrap().calendar.week[5] = Some(crate::DEFAULT_WORKING_TIMES.to_vec());
        p.assign(id, ann, None).unwrap();
        p.set_progress(id, &Progress { percent: Some(25), ..Progress::default() }).unwrap();
        let rest = |p: &Project| schedule(p).unwrap().segments[&id][1].0.date.to_string();
        let mut moved = p.clone();
        moved.status_date = Some(d("2026-01-14"));
        moved.move_to_status(&[id], false).unwrap();
        assert_eq!(rest(&moved), "2026-01-15");
        p.task_mut(id).unwrap().preds = crate::parse_preds("1", &crate::Options::default()).unwrap().into();
        assert_eq!(schedule(&p).unwrap().tasks[&b].finish.to_string(), "2026-01-16");
        assert_eq!(rest(&p), "2026-01-17", "the Saturday after B's Friday");
        let at = |day: &str| Moment { date: d(day), minute: 480 };
        let mut split = p.clone();
        split.task_mut(id).unwrap().preds.clear();
        split.split_task(id, at("2026-01-07"), at("2026-01-15")).unwrap();
        assert_eq!(rest(&split), "2026-01-15");
    }
}
