//! Manually scheduled tasks: the start and finish typed are the task's dates. Links, calendars
//! and constraints don't move it, and its successors follow it. The dates are inputs to the
//! scheduler, as actual dates are; it still works out every date shown.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::resource_calendar::{Counted, Work, count_to};
use crate::{Constraint, Date, ModelError, Moment, Project, Schedule, Task, TaskId, schedule};

/// A manually scheduled task's dates. With a start alone it runs its duration from there; with a
/// finish alone, its duration up to there; with neither the scheduler places it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Manual {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<Moment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<Moment>,
}

impl Project {
    /// Makes tasks manually scheduled, at the dates `schedule` gives them now, or automatically
    /// scheduled again.
    pub fn set_manual(&mut self, ids: &[TaskId], manual: bool, schedule: &Schedule) -> Result<(), ModelError> {
        for id in ids {
            let t = self.task_mut(*id)?;
            t.manual = match (manual, t.manual, schedule.tasks.get(id)) {
                (false, ..) => None,
                (true, Some(m), _) => Some(m),
                (true, None, d) => Some(Manual { start: d.map(|d| d.start_at), finish: d.map(|d| d.finish_at) }),
            };
        }
        Ok(())
    }

    /// Types a manually scheduled task's start, finish or both. A new start alone keeps the
    /// duration (a summary's: its finish); a finish with a start sets the duration between them,
    /// in working time.
    pub fn set_manual_dates(&mut self, id: TaskId, start: Option<Moment>, finish: Option<Moment>) -> Result<(), ModelError> {
        let summary = self.is_summary(id);
        let t = self.task(id)?;
        let unit = t.duration_unit;
        let old = t.manual.ok_or_else(|| ModelError::Invalid(format!("{} is automatically scheduled: make it manually scheduled first", t.name)))?;
        let new = Manual { start: start.or(old.start), finish: finish.or(old.finish.filter(|_| summary)) };
        self.check_manual(&new)?;
        if let (Some(s), Some(f), false) = (new.start, new.finish, summary) {
            let cal = Counted::new(&self.calendar);
            // An elapsed duration counts every minute between.
            let length = if unit.is_elapsed() {
                f.date.days_since(s.date).saturating_mul(1_440).saturating_add(i64::from(f.minute) - i64::from(s.minute))
            } else {
                count_to(&cal, s.date, f) - count_to(&cal, s.date, s)
            };
            let worked = self.task(id)?.without_splits(length);
            self.set_duration(id, worked, unit)?;
        }
        self.task_mut(id)?.manual = Some(new);
        Ok(())
    }

    /// Adds a task worked from `start` to `finish`, both days included, at the end. One scheduled
    /// automatically starts no earlier than `start`; a manual one has it as its start.
    pub fn add_task_on(&mut self, name: impl Into<String>, start: Date, finish: Date) -> Result<TaskId, ModelError> {
        let minutes = finish.add_days(1).map_or(0, |end| Counted::new(&self.calendar).minutes_between(start, end));
        if minutes <= 0 {
            return Err(ModelError::Invalid(format!("there is no working time from {start} to {finish}")));
        }
        let opening = self.calendar.times_on(start).first().map_or(0, |t| t.from);
        let id = self.add_task(name, minutes)?;
        let t = self.task_mut(id)?;
        match &mut t.manual {
            Some(m) => m.start = Some(Moment { date: start, minute: opening }),
            None => t.constraint = Constraint::StartNoEarlierThan(start.into()),
        }
        if let Some(m) = self.task(id)?.manual {
            self.check_manual(&m)?;
        }
        Ok(id)
    }

    /// Moves manually scheduled tasks to where their links put them. Summaries keep their dates.
    pub fn respect_links(&mut self, ids: &[TaskId]) -> Result<(), ModelError> {
        let mut free = self.clone();
        let mut moved = Vec::new();
        for id in ids {
            let summary = self.is_summary(*id);
            let t = free.task_mut(*id)?;
            if t.manual.is_some() && !summary {
                (t.manual, t.constraint, t.leveling_delay) = (None, Constraint::Asap, 0);
                moved.push(*id);
            }
        }
        let s = schedule(&free)?;
        for id in moved {
            if let Some(d) = s.tasks.get(&id) {
                self.task_mut(id)?.manual = Some(Manual { start: Some(d.start_at), finish: Some(d.finish_at) });
            }
        }
        Ok(())
    }

    /// After an edit: a manually scheduled task whose duration changed, but not its dates, gives
    /// up its finish and runs the new duration from its start.
    pub fn settle_manual(&mut self, before: &Project) {
        if self.tasks.iter().all(|t| t.manual.is_none()) {
            return;
        }
        let old: HashMap<TaskId, &Task> = before.tasks.iter().map(|t| (t.id, t)).collect();
        for t in &mut self.tasks {
            let same = old.get(&t.id).is_some_and(|o| o.manual == t.manual && (o.duration != t.duration || o.splits != t.splits));
            if let Some(m) = t.manual.as_mut().filter(|m| same && m.start.is_some()) {
                m.finish = None;
            }
        }
    }

    /// Dates in range and in order.
    pub fn check_manual(&self, m: &Manual) -> Result<(), ModelError> {
        for at in [m.start, m.finish].into_iter().flatten() {
            self.check_actual(at)?;
        }
        match (m.start, m.finish) {
            (Some(s), Some(f)) if f < s => Err(ModelError::Invalid("the finish is before the start".into())),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, parse_preds};

    fn at(day: &str, hour: u16) -> Moment {
        Moment { date: day.parse::<Date>().unwrap(), minute: hour * 60 }
    }

    /// Monday 5 January 2026: Dig 3d → Pour 2d → Cure 1d. Pour, manual at Wednesday to Thursday,
    /// overlaps Dig: it stays and is flagged, and Cure follows it on Friday. Respect Links moves
    /// it to Thursday and Friday, and Cure to Monday.
    #[test]
    fn a_manual_task_holds_its_dates_and_its_successors_follow() {
        let mut p = Project::new("Base", "2026-01-05".parse().unwrap());
        let ids: Vec<TaskId> = [("Dig", 3), ("Pour", 2), ("Cure", 1)].map(|(n, d)| p.add_task(n, d * 480).unwrap()).to_vec();
        for (id, pred) in [(ids[1], "1"), (ids[2], "2")] {
            let l = parse_preds(pred, &p.options).unwrap();
            p.set_preds(id, l).unwrap();
        }
        let dates = |p: &Project, id: TaskId| {
            let s = schedule(p).unwrap();
            (s.tasks[&id].start_at, s.tasks[&id].finish_at, s.tasks[&id].constraint_conflict)
        };
        let auto = dates(&p, ids[1]);
        let s = schedule(&p).unwrap();
        p.set_manual(&[ids[1]], true, &s).unwrap();
        assert_eq!(dates(&p, ids[1]), auto, "made manual where it is");

        p.set_manual_dates(ids[1], Some(at("2026-01-07", 8)), None).unwrap();
        assert_eq!(dates(&p, ids[1]), (at("2026-01-07", 8), at("2026-01-08", 17), true));
        assert_eq!(dates(&p, ids[2]).0, at("2026-01-09", 8));
        // Longer: the finish typed sets the duration.
        p.set_manual_dates(ids[1], None, Some(at("2026-01-09", 17))).unwrap();
        assert_eq!((p.task(ids[1]).unwrap().duration, dates(&p, ids[2]).0), (3 * 480, at("2026-01-12", 8)));
        // A new duration gives up the typed finish.
        let before = p.clone();
        p.set_duration(ids[1], 480, crate::DurationUnit::Days).unwrap();
        p.settle_manual(&before);
        assert_eq!(dates(&p, ids[1]).1, at("2026-01-07", 17));

        p.respect_links(&ids).unwrap();
        assert_eq!(dates(&p, ids[1]), (at("2026-01-08", 8), at("2026-01-08", 17), false));
        assert!(p.set_manual_dates(ids[0], Some(at("2026-01-07", 8)), None).is_err(), "Dig is automatic");
        assert!(p.set_manual_dates(ids[1], Some(at("2026-01-09", 8)), Some(at("2026-01-07", 8))).is_err());
    }

    /// Dates outside working time are kept, before the project start too, and a finish alone is
    /// worked back from.
    #[test]
    fn typed_dates_are_shown_as_typed() {
        let mut p = Project::new("Move", "2026-01-05".parse().unwrap());
        let (a, b) = (p.add_task("Van", 0).unwrap(), p.add_task("Pack", 960).unwrap());
        p.task_mut(a).unwrap().manual = Some(Manual { start: Some(at("2026-01-03", 9)), finish: Some(at("2026-01-04", 12)) });
        p.task_mut(b).unwrap().manual = Some(Manual { start: None, finish: Some(at("2026-01-09", 17)) });
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&a].start_at, s.tasks[&a].finish_at), (at("2026-01-03", 9), at("2026-01-04", 12)));
        assert_eq!((s.tasks[&b].start_at, s.tasks[&b].finish_at), (at("2026-01-08", 8), at("2026-01-09", 17)));
    }

    /// A manual summary keeps its own dates; a subtask that runs past them flags it.
    #[test]
    fn a_manual_summary_keeps_its_dates() {
        let mut p = Project::new("Phase", "2026-01-05".parse().unwrap());
        let (top, kid) = (p.add_task("Phase", 480).unwrap(), p.add_task("Work", 5 * 480).unwrap());
        p.task_mut(kid).unwrap().outline_level = 2;
        let s = schedule(&p).unwrap();
        p.set_manual(&[top], true, &s).unwrap();
        p.set_manual_dates(top, None, Some(at("2026-01-07", 17))).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&top].finish_at, s.tasks[&top].constraint_conflict), (at("2026-01-07", 17), true));
        assert_eq!((s.tasks[&kid].finish_at, s.rolled_up[&top]), (at("2026-01-09", 17), 3 * 480));
    }
}
