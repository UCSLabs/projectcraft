//! What the ribbon does to several tasks at once: Link and Unlink Tasks, Move Task, and one
//! percentage complete for them all.

use crate::{
    Calendar, Constraint, ConstraintDate, Date, DurationUnit, Link, LinkKind, ModelError, Moment, Outline, Progress, Project, ResourceType, Schedule,
    Task, TaskId, schedule,
};
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

/// The most days a task moves at once.
pub const MAX_MOVE: i64 = 3_660;

/// The most tasks a percentage is set on, times the tasks of the plan.
/// lean: each task set reschedules; dates kept from one task to the next if whole plans need it.
const MAX_PERCENT_WORK: usize = 500_000;

/// `days` working days on from `d`, or back.
fn working_days_on(p: &Project, d: Date, days: i64) -> Option<Date> {
    let step = days.signum();
    let (mut at, mut left) = (d, days.abs());
    // A calendar with years off ends the count, not the program.
    for _ in 0..crate::MAX_DAYS {
        if left == 0 {
            return Some(at);
        }
        at = at.add_days(step)?;
        if p.calendar.is_workday(at) {
            left -= 1;
        }
    }
    None
}

/// The minutes `t` is worked from `start` to `end` in this working time, its splits left out.
fn worked(t: &Task, time: &Calendar, start: Moment, end: Moment) -> i64 {
    let part = |m: Moment| -> i64 { time.times_on(m.date).iter().map(|w| i64::from(m.minute.clamp(w.from, w.to) - w.from)).sum() };
    t.without_splits(time.minutes_between(start.date, end.date).saturating_add(part(end)).saturating_sub(part(start)).max(0))
}

impl Project {
    /// Link Tasks: each of these tasks starts when the one before it here finishes; those already
    /// linked stay as they are. An error can leave some linked: the caller keeps the project as it was.
    pub fn link_tasks(&mut self, ids: &[TaskId]) -> Result<(), ModelError> {
        if ids.len() < 2 {
            return Err(ModelError::Invalid("select two tasks or more to link".into()));
        }
        let outline = Outline::of(self);
        let rows: HashMap<TaskId, usize> = self.tasks.iter().enumerate().map(|(row, t)| (t.id, row)).collect();
        let row = |id: TaskId| rows.get(&id).copied().ok_or(ModelError::NoTask(id));
        let within = |inner: usize, outer: usize| inner > outer && inner < outline.subtree_end(outer);
        for w in ids.windows(2) {
            let [from, to] = w else { continue };
            let (a, b) = (row(*from)?, row(*to)?);
            if a == b {
                return Err(ModelError::Cycle(*to));
            }
            if within(a, b) || within(b, a) {
                return Err(ModelError::Invalid("a summary can't be linked to its own subtask".into()));
            }
            if let Some(t) = self.tasks.get_mut(b).filter(|t| t.preds.iter().all(|l| l.pred != *from)) {
                t.preds.push(Link { pred: *from, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
            }
        }
        schedule::order(self).map(|_| ())
    }

    /// Unlink Tasks: the links between these tasks go; of one alone, every link to and from it.
    pub fn unlink_tasks(&mut self, ids: &[TaskId]) -> Result<(), ModelError> {
        let these: BTreeSet<TaskId> = ids.iter().copied().collect();
        these.iter().try_for_each(|id| self.task(*id).map(|_| ()))?;
        let alone = these.len() == 1;
        for t in &mut self.tasks {
            let me = these.contains(&t.id);
            let goes = |l: &Link| if alone { me || these.contains(&l.pred) } else { me && these.contains(&l.pred) };
            if t.preds.iter().any(goes) {
                t.preds.retain(|l| !goes(l));
            }
        }
        Ok(())
    }

    /// The working times a task is worked in: its people's, each once, or its own with none.
    fn times_of(&self, t: &Task) -> Vec<Cow<'_, Calendar>> {
        let mut out: Vec<Cow<'_, Calendar>> = Vec::new();
        for a in self.assignments.iter().filter(|a| a.task == t.id && crate::schedule::works(a)) {
            let Some(r) = self.resources.iter().find(|r| r.id == a.resource && r.kind == ResourceType::Work) else { continue };
            let time = self.working_time_for(t, Some(r));
            if !out.contains(&time) {
                out.push(time);
            }
        }
        if out.is_empty() {
            out.push(self.working_time_for(t, None));
        }
        out
    }

    /// The duration that has a task finish at the end of `day`, from where it starts now.
    pub fn duration_to(&self, id: TaskId, day: Date, s: &Schedule) -> Result<i64, ModelError> {
        let t = self.task(id)?;
        let d = s.tasks.get(&id).ok_or(ModelError::NoTask(id))?;
        let end = Moment { date: day, minute: 1440 };
        let times = self.times_of(t);
        let n = match times.as_slice() {
            // By how much its finish moves, whatever else its length comes from.
            [one] => t.duration.saturating_add(worked(t, one, d.start_at, end)).saturating_sub(worked(t, one, d.start_at, d.finish_at)),
            // Each works the whole duration in their own time: the slowest sets the finish.
            many => many.iter().map(|time| worked(t, time, d.start_at, end)).min().unwrap_or(0),
        };
        if end < d.start_at || n <= 0 {
            return Err(ModelError::Invalid("a task finishes after it starts".into()));
        }
        crate::check_minutes(n)
    }

    /// How much of a task's working time, in percent, is before `at`.
    pub fn percent_at(&self, id: TaskId, at: Moment, s: &Schedule) -> Result<i64, ModelError> {
        let t = self.task(id)?;
        let d = s.tasks.get(&id).ok_or(ModelError::NoTask(id))?;
        let times = self.times_of(t);
        let share = |time: &Calendar| {
            // Of the task's length for each of several, who finish at different times.
            let all = if times.len() == 1 { worked(t, time, d.start_at, d.finish_at) } else { t.duration };
            if all <= 0 { 100 } else { worked(t, time, d.start_at, at).saturating_mul(100).saturating_add(all / 2) / all }
        };
        // Progress reaches as far as the one furthest behind.
        let least = if at >= d.finish_at { None } else { times.iter().map(|time| share(time)).min() };
        Ok(least.unwrap_or(100).clamp(0, 100))
    }

    /// Move Task: these tasks start `days` working days and `weeks` weeks later, or earlier when
    /// below none. One scheduled automatically may start no earlier than that day (finish no later,
    /// in a plan scheduled from its finish), so its links can still hold it; the dates typed on a
    /// manually scheduled one move. Summaries, tasks already begun and other plans' stay.
    pub fn move_dates(&mut self, ids: &[TaskId], days: i64, weeks: i64, s: &Schedule) -> Result<(), ModelError> {
        if days.saturating_abs().max(weeks.saturating_abs().saturating_mul(7)) > MAX_MOVE {
            return Err(ModelError::Invalid(format!("a task moves at most {MAX_MOVE} days at once")));
        }
        let outline = Outline::of(self);
        let these: BTreeSet<TaskId> = ids.iter().copied().collect();
        these.iter().try_for_each(|id| self.task(*id).map(|_| ()))?;
        let far = || ModelError::Invalid("that is too far from the project's start".into());
        let on = |p: &Project, d: Date| -> Result<Date, ModelError> {
            let to = d.add_days(weeks.saturating_mul(7)).and_then(|d| working_days_on(p, d, days)).ok_or_else(far)?;
            // A week on can be a day off: the next working day in the direction it goes.
            let to = if p.calendar.is_workday(to) { Some(to) } else { working_days_on(p, to, if weeks < 0 { -1 } else { 1 }) };
            let to = to.ok_or_else(far)?;
            p.check_actual(Moment { date: to, minute: 0 }).map(|()| to)
        };
        // At the time of day it has.
        let at = |p: &Project, m: Moment, start| Ok::<_, ModelError>(ConstraintDate::of(Moment { date: on(p, m.date)?, ..m }, start, &p.calendar));
        let mut moved = false;
        for row in 0..self.tasks.len() {
            let Some(t) = self.tasks.get(row).filter(|t| these.contains(&t.id)) else { continue };
            if outline.is_summary(row) || t.actual_start.is_some() || t.is_external() {
                continue;
            }
            let dates = s.tasks.get(&t.id).ok_or(ModelError::NoTask(t.id))?;
            let mut manual = t.manual;
            let mut constraint = t.constraint;
            if let Some(m) = &mut manual {
                if m.start.or(m.finish).is_none() {
                    m.start = Some(dates.start_at);
                }
                for at in [&mut m.start, &mut m.finish].into_iter().flatten() {
                    at.date = on(self, at.date)?;
                }
                self.check_manual(m)?;
            } else if self.finish.is_some() {
                constraint = Constraint::FinishNoLaterThan(at(self, dates.finish_at, false)?);
            } else {
                constraint = Constraint::StartNoEarlierThan(at(self, dates.start_at, true)?);
            }
            if let Some(t) = self.tasks.get_mut(row) {
                // Where it is now is with its levelling delay: that isn't added again.
                (t.manual, t.constraint, t.leveling_delay) = (manual, constraint, 0);
                moved = true;
            }
        }
        if moved { Ok(()) } else { Err(ModelError::Invalid("summaries and tasks already begun don't move: select others".into())) }
    }

    /// These tasks, and the subtasks of a summary among them, this much complete. A task of no
    /// duration is done or not, so it only takes 0 and 100; an inactive one is left alone.
    pub fn set_percent(&mut self, ids: &[TaskId], percent: i64) -> Result<(), ModelError> {
        let chosen = self.chosen_rows(Some(ids))?;
        let whole = matches!(percent, 0 | 100);
        let these: Vec<TaskId> =
            self.tasks.iter().zip(chosen).filter(|(t, c)| *c && !t.is_external() && (whole || t.duration > 0)).map(|(t, _)| t.id).collect();
        if these.len().saturating_mul(self.tasks.len()) > MAX_PERCENT_WORK.max(self.tasks.len()) {
            return Err(ModelError::Invalid("too many tasks at once: select fewer, or use Update Project".into()));
        }
        if these.is_empty() {
            return Err(ModelError::Invalid("a task with no duration is 0% or 100% complete".into()));
        }
        these.into_iter().try_for_each(|id| self.set_progress(id, &Progress { percent: Some(percent), ..Progress::default() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> (Project, Vec<TaskId>) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let ids = (0..4).map(|i| p.add_task(format!("T{i}"), 480).unwrap()).collect();
        (p, ids)
    }

    fn start(p: &Project, id: TaskId) -> String {
        schedule(p).unwrap().tasks[&id].start.to_string()
    }

    #[test]
    fn linked_in_the_order_given_and_unlinked() {
        let (mut p, t) = plan();
        p.link_tasks(&[t[0], t[2], t[1]]).unwrap();
        p.link_tasks(&[t[0], t[2]]).unwrap();
        assert_eq!([0, 2, 1].map(|i| start(&p, t[i])), ["2026-01-05", "2026-01-06", "2026-01-07"]);
        assert_eq!(p.task(t[2]).unwrap().preds.len(), 1, "linked already");
        assert!(p.clone().link_tasks(&[t[1], t[0]]).is_err(), "a loop");
        assert!(p.clone().link_tasks(&[t[0]]).is_err());
        assert!(p.clone().link_tasks(&[t[0], TaskId(99)]).is_err());
        // Those between two of them; then all of the one in the middle's.
        let mut q = p.clone();
        q.unlink_tasks(&[t[0], t[2]]).unwrap();
        assert_eq!((q.task(t[2]).unwrap().preds.len(), q.task(t[1]).unwrap().preds.len()), (0, 1));
        p.unlink_tasks(&[t[2]]).unwrap();
        assert!(p.tasks.iter().all(|t| t.preds.is_empty()));
        // Never a summary with what is under it.
        p.indent(&[t[1]]).unwrap();
        assert!(p.link_tasks(&[t[0], t[1]]).is_err());
    }

    /// Monday 5 January: a day back from Monday is Friday, and a week is a week whatever is off in it.
    #[test]
    fn moved_by_working_days_and_by_weeks() {
        let (mut p, t) = plan();
        let go = |p: &mut Project, id: TaskId, days: i64, weeks: i64| {
            let s = schedule(p).unwrap();
            p.move_dates(&[id], days, weeks, &s)
        };
        go(&mut p, t[0], 5, 0).unwrap();
        assert_eq!(start(&p, t[0]), "2026-01-12");
        go(&mut p, t[0], -1, 0).unwrap();
        assert_eq!(start(&p, t[0]), "2026-01-09");
        go(&mut p, t[0], 0, 4).unwrap();
        assert_eq!(start(&p, t[0]), "2026-02-06");
        // Typed dates move as they are.
        let s = schedule(&p).unwrap();
        p.set_manual(&[t[1]], true, &s).unwrap();
        go(&mut p, t[1], 1, 0).unwrap();
        assert_eq!((start(&p, t[1]).as_str(), p.task(t[1]).unwrap().constraint), ("2026-01-06", Constraint::Asap));
        // From where levelling put it, once.
        p.task_mut(t[3]).unwrap().leveling_delay = 960;
        assert_eq!(start(&p, t[3]), "2026-01-07");
        go(&mut p, t[3], 1, 0).unwrap();
        assert_eq!(start(&p, t[3]), "2026-01-08");
        // Dates typed over a weekend that would end up the wrong way round.
        let at = |date: &str, minute| Some(Moment { date: date.parse().unwrap(), minute });
        let mut q = p.clone();
        q.task_mut(t[1]).unwrap().manual = Some(crate::Manual { start: at("2026-01-10", 1020), finish: at("2026-01-11", 480) });
        assert!(go(&mut q, t[1], 1, 0).is_err());
        // Begun already, too far, or nowhere to go.
        p.set_percent(&[t[2]], 50).unwrap();
        assert!(go(&mut p, t[2], 1, 0).is_err());
        assert!(go(&mut p, t[3], i64::MIN, i64::MAX).is_err());
        assert!(go(&mut p, t[3], 0, -520).is_ok(), "ten years back");
    }

    #[test]
    fn a_summary_and_its_milestone_take_a_percentage() {
        let (mut p, t) = plan();
        p.indent(&[t[1], t[2]]).unwrap();
        p.set_duration(t[2], 0, DurationUnit::Days).unwrap();
        p.set_percent(&[t[0]], 50).unwrap();
        assert_eq!([1, 2, 3].map(|i| p.task(t[i]).unwrap().actual_duration), [240, 0, 0]);
        p.set_percent(&[t[0]], 100).unwrap();
        assert!([1, 2].iter().all(|i| p.task(t[*i]).unwrap().is_complete()));
        assert!(p.set_percent(&[t[2]], 50).is_err() && p.set_percent(&[t[1]], 101).is_err());
    }
}
