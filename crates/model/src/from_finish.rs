//! A project scheduled from its finish date: the finish is entered and the start worked out, as
//! the latest day the plan can start and still finish by it. The scheduler counts from
//! [`Project::start`] as always; [`Project::settle_start`] keeps that day right after an edit.

use crate::schedule::schedule_dates;
use crate::{Constraint, Date, ModelError, Project};

/// Doublings when looking for a start early enough: 2^15 days is 89 years.
const REACH: u32 = 15;

impl Project {
    /// Schedules the project from `finish`, or with `None` from its start again. Tasks that were
    /// as soon as possible become as late as possible, and back: each way's default.
    pub fn schedule_from_finish(&mut self, finish: Option<Date>) -> Result<(), ModelError> {
        let (from, to) = match (self.finish.is_some(), finish.is_some()) {
            (false, true) => (Constraint::Asap, Constraint::AsLateAsPossible),
            (true, false) => (Constraint::AsLateAsPossible, Constraint::Asap),
            _ => (Constraint::Asap, Constraint::Asap),
        };
        // A summary's subtasks carry the rule; its own would be refused.
        let outline = crate::Outline::of(self);
        for (row, t) in self.tasks.iter_mut().enumerate() {
            if t.constraint == from && !outline.is_summary(row) {
                t.constraint = to;
            }
        }
        self.finish = finish;
        self.settle_start()
    }

    /// Works out the start of a project scheduled from its finish; nothing for another. When its
    /// fixed dates can't meet the finish, the latest start that finishes no later than they force.
    pub fn settle_start(&mut self) -> Result<(), ModelError> {
        let Some(finish) = self.finish else { return Ok(()) };
        if self.tasks.is_empty() {
            self.start = finish;
            return Ok(());
        }
        // As soon as possible from each start tried: how long the plan takes.
        let mut trial = self.clone();
        trial.finish = None;
        for t in trial.tasks.iter_mut().filter(|t| t.constraint == Constraint::AsLateAsPossible) {
            t.constraint = Constraint::Asap;
        }
        let mut ends = |start: Date| -> Result<Date, ModelError> {
            trial.start = start;
            schedule_dates(&trial).map(|s| s.finish)
        };
        // Nothing already dated may fall before the start.
        let fixed = self.tasks.iter().flat_map(|t| {
            let must = match t.constraint {
                Constraint::MustStartOn(d) => Some(d.date),
                _ => None,
            };
            [t.actual_start.map(|m| m.date), t.manual.and_then(|m| m.start).map(|m| m.date), must]
        });
        let last = fixed.flatten().min().map_or(finish, |d| d.min(finish));
        // A start early enough, twice as far back each time.
        let (mut early, mut target) = (last, finish);
        for k in 0..=REACH {
            let end = ends(early)?;
            if end <= target {
                break;
            }
            match last.add_days(-(1i64 << k)) {
                Some(d) if k < REACH => early = d,
                // Fixed dates past the finish: the soonest it can end.
                _ => target = end,
            }
        }
        // Halve to the latest one that still ends in time: a later start never ends sooner.
        let mut late = last;
        while early < late {
            let half = (late.days_since(early) + 1) / 2;
            let Some(mid) = early.add_days(half) else { break };
            if ends(mid)? <= target {
                early = mid;
            } else {
                match mid.add_days(-1) {
                    Some(d) => late = d,
                    None => break,
                }
            }
        }
        self.start = early;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TaskId, parse_preds, schedule};

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    /// Finish by Friday 30 January 2026: Print 3d → Pack 2d → Post 1d is six working days, so it
    /// starts on Friday 23 January. Label 1d, linked to nothing, waits until the last day.
    #[test]
    fn a_plan_is_worked_back_from_its_finish() {
        let mut p = Project::new("Mailing", d("2026-01-05"));
        let ids: Vec<TaskId> = [("Print", 3), ("Pack", 2), ("Post", 1), ("Label", 1)].map(|(n, days)| p.add_task(n, days * 480).unwrap()).to_vec();
        for (i, text) in [(1, "1"), (2, "2")] {
            let l = parse_preds(text, &p.options).unwrap();
            p.set_preds(ids[i], l).unwrap();
        }
        let from_start = p.clone();
        p.schedule_from_finish(Some(d("2026-01-30"))).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!((p.start, s.finish), (d("2026-01-23"), d("2026-01-30")));
        let dates: Vec<(Date, Date)> = ids.iter().map(|id| (s.tasks[id].start, s.tasks[id].finish)).collect();
        let want = [("2026-01-23", "2026-01-27"), ("2026-01-28", "2026-01-29"), ("2026-01-30", "2026-01-30"), ("2026-01-30", "2026-01-30")];
        assert_eq!(dates, want.map(|(a, b)| (d(a), d(b))));
        assert!(s.tasks.values().all(|t| t.critical));

        // Longer work starts sooner; a new task waits for the finish too.
        p.set_duration(ids[0], 4 * 480, crate::DurationUnit::Days).unwrap();
        let new = p.add_task("Thank", 480).unwrap();
        p.settle_start().unwrap();
        assert_eq!((p.start, schedule(&p).unwrap().tasks[&new].start), (d("2026-01-22"), d("2026-01-30")));

        // A task that must start after the finish can't be helped: the plan ends when it does.
        p.task_mut(new).unwrap().constraint = Constraint::MustStartOn(d("2026-02-04").into());
        p.settle_start().unwrap();
        assert_eq!(schedule(&p).unwrap().finish, d("2026-02-04"));

        // And back: the plan it was, but for its start.
        let mut p = from_start.clone();
        p.schedule_from_finish(Some(d("2026-01-30"))).unwrap();
        p.schedule_from_finish(None).unwrap();
        p.start = from_start.start;
        assert_eq!(p, from_start);
    }

    /// A finish date with slack to spare after the last day the calendar allows a full plan: the
    /// tasks still sit against the finish.
    #[test]
    fn tasks_sit_against_the_finish() {
        let mut p = Project::new("One", d("2026-01-05"));
        let a = p.add_task("A", 240).unwrap();
        p.schedule_from_finish(Some(d("2026-01-30"))).unwrap();
        let t = &schedule(&p).unwrap().tasks[&a];
        assert_eq!((t.start_at.minute, t.finish_at.minute), (13 * 60, 17 * 60));
    }
}
