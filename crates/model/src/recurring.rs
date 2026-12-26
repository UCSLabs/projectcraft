//! Recurring tasks, as Microsoft Project makes them: a summary with a task for each occurrence,
//! each starting no earlier than its day. And interim plans: dates kept in Start1 and Finish1 to
//! Start10 and Finish10.

use crate::{
    CalendarException, Constraint, CustomField, FieldKind, FieldTable, FieldValue, MAX_OUTLINE_LEVEL, MAX_TASKS, ModelError, Outline, Project,
    Schedule, TaskId,
};

/// The dates an interim plan is made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterimFrom {
    Scheduled,
    /// Baseline (0) to Baseline10.
    Baseline(u8),
    /// Start1 and Finish1 to Start10 and Finish10.
    Interim(u8),
}

impl Project {
    /// Adds a task for each day `rule` gives, under a summary named as it is, above `before` (at
    /// the end if `None`); each `duration` working minutes long. Gives the summary's Unique ID and
    /// the tasks'. An occurrence on a day off starts on the next working day.
    pub fn insert_recurring(&mut self, rule: &CalendarException, duration: i64, before: Option<TaskId>) -> Result<Vec<TaskId>, ModelError> {
        let days = rule.days(&mut 0)?;
        if days.is_empty() {
            return Err(ModelError::Invalid("nothing recurs between those dates".into()));
        }
        if self.tasks.len().saturating_add(days.len()) >= MAX_TASKS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_TASKS} tasks")));
        }
        let outline = Outline::of(self);
        let (row, level) = match before {
            Some(b) => {
                let row = self.row_of(b).and_then(|r| r.checked_sub(1)).ok_or_else(|| ModelError::Invalid(format!("no task {b}")))?;
                (row, outline.level(row))
            }
            None => (self.tasks.len(), 1),
        };
        if level >= MAX_OUTLINE_LEVEL {
            return Err(ModelError::Invalid("the outline is too deep there for a recurring task".into()));
        }
        let mut new = vec![self.new_task(rule.name.clone(), duration, level)?];
        for (i, day) in days.into_iter().enumerate() {
            let mut t = self.new_task(format!("{} {}", rule.name, i.saturating_add(1)), duration, level.saturating_add(1))?;
            t.constraint = Constraint::from_code("SNET", Some(day.into()))?;
            // A date to keep to, whatever new tasks are.
            t.manual = None;
            new.push(t);
        }
        if let Some(summary) = new.first_mut() {
            summary.manual = None;
        }
        let ids = new.iter().map(|t| t.id).collect();
        self.tasks.splice(row..row, new);
        self.normalize_outline();
        Ok(ids)
    }

    /// Copies each task's start and finish (every task's if `None`) into Start and Finish `into`,
    /// 1 to 10. A task without them there keeps what it had.
    pub fn set_interim(&mut self, s: &Schedule, from: InterimFrom, into: u8, tasks: Option<&[TaskId]>) -> Result<(), ModelError> {
        let field = |kind, n| CustomField::new(kind, n).ok_or_else(|| ModelError::Invalid("an interim plan is 1 to 10".into()));
        let (start, finish) = (field(FieldKind::Start, into)?, field(FieldKind::Finish, into)?);
        let ids: Vec<TaskId> = tasks.map_or_else(|| self.tasks.iter().map(|t| t.id).collect(), <[TaskId]>::to_vec);
        let mut any = false;
        for id in ids {
            let t = self.task(id)?;
            let dates = match from {
                InterimFrom::Scheduled => s.tasks.get(&id).map(|d| (d.start, d.finish)),
                InterimFrom::Baseline(slot) => t.baselines.iter().find(|b| b.slot == slot).map(|b| (b.start.date, b.finish.date)),
                InterimFrom::Interim(n) => {
                    let day = |f| match t.details.custom.get(&f) {
                        Some(FieldValue::Date(d)) => Some(*d),
                        _ => None,
                    };
                    day(field(FieldKind::Start, n)?).zip(day(field(FieldKind::Finish, n)?))
                }
            };
            let Some((a, b)) = dates else { continue };
            any = true;
            self.set_task_field(id, start, Some(FieldValue::Date(a)))?;
            self.set_task_field(id, finish, Some(FieldValue::Date(b)))?;
        }
        let name = match from {
            InterimFrom::Scheduled => return Ok(()),
            InterimFrom::Baseline(0) => "Baseline".to_owned(),
            InterimFrom::Baseline(n) => format!("Baseline {n}"),
            InterimFrom::Interim(n) => {
                let f = |kind| field(kind, n).map(|f| self.field_name(FieldTable::Task, f));
                format!("{} and {}", f(FieldKind::Start)?, f(FieldKind::Finish)?)
            }
        };
        if any { Ok(()) } else { Err(ModelError::Invalid(format!("{name} holds no dates for these tasks"))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Recurrence, schedule};

    fn d(s: &str) -> crate::Date {
        s.parse().unwrap()
    }

    fn rule(start: &str, finish: &str, recurrence: Recurrence) -> CalendarException {
        CalendarException { name: "Review".into(), start: d(start), finish: d(finish), occurrences: None, recurrence, times: Vec::new() }
    }

    #[test]
    fn a_task_for_each_occurrence_under_a_summary() {
        let mut p = Project::new("t", d("2026-01-05"));
        let a = p.add_task("A", 480).unwrap();
        // The 10th of each month; 10 January 2026 is a Saturday.
        let ids = p.insert_recurring(&rule("2026-01-01", "2026-03-31", Recurrence::MonthlyDay { every: 1, day: 10 }), 60, Some(a)).unwrap();
        let shown: Vec<_> = p.tasks.iter().map(|t| (t.name.as_str(), t.outline_level)).collect();
        assert_eq!(shown, [("Review", 1), ("Review 1", 2), ("Review 2", 2), ("Review 3", 2), ("A", 1)]);
        let s = schedule(&p).unwrap();
        let starts: Vec<_> = ids[1..].iter().map(|id| s.tasks[id].start.to_string()).collect();
        assert_eq!(starts, ["2026-01-12", "2026-02-10", "2026-03-10"]);
        assert_eq!((s.tasks[&ids[0]].start, s.tasks[&ids[0]].finish), (d("2026-01-12"), d("2026-03-10")));
        assert!(p.insert_recurring(&rule("2026-01-01", "2026-01-05", Recurrence::MonthlyDay { every: 1, day: 10 }), 60, None).is_err());
        // Room for five more, and no more.
        let one = p.tasks[0].clone();
        p.tasks.resize(MAX_TASKS - 5, one);
        let daily = |finish| rule("2026-01-01", finish, Recurrence::Daily { every: 1 });
        assert!(p.insert_recurring(&daily("2026-01-05"), 60, None).is_err(), "more tasks than a project holds");
        assert!(p.insert_recurring(&daily("2026-01-04"), 60, None).is_ok());
    }

    #[test]
    fn interim_plans_keep_dates_and_pass_them_on() {
        let mut p = Project::new("t", d("2026-01-05"));
        let a = p.add_task("A", 960).unwrap();
        let s = schedule(&p).unwrap();
        let shown = |p: &Project, n| {
            [FieldKind::Start, FieldKind::Finish].map(|k| p.task(a).unwrap().details.custom.get(&CustomField::new(k, n).unwrap()).cloned())
        };
        let dates = [Some(FieldValue::Date(d("2026-01-05"))), Some(FieldValue::Date(d("2026-01-06")))];
        assert!(p.set_interim(&s, InterimFrom::Baseline(0), 1, None).is_err(), "no baseline yet");
        p.set_interim(&s, InterimFrom::Scheduled, 1, None).unwrap();
        p.set_interim(&s, InterimFrom::Interim(1), 10, Some(&[a])).unwrap();
        assert_eq!((shown(&p, 1), shown(&p, 10)), (dates.clone(), dates));
        assert!(p.set_interim(&s, InterimFrom::Interim(2), 3, None).is_err());
        assert!(p.set_interim(&s, InterimFrom::Scheduled, 11, None).is_err());
    }

    #[test]
    fn tasks_within_the_slack_limit_are_critical() {
        let mut p = Project::new("t", d("2026-01-05"));
        let (long, near, far) = (p.add_task("Long", 5 * 480).unwrap(), p.add_task("Near", 3 * 480).unwrap(), p.add_task("Far", 480).unwrap());
        let critical = |p: &Project| [long, near, far].map(|id| schedule(p).unwrap().tasks[&id].critical);
        assert_eq!(critical(&p), [true, false, false]);
        p.options.critical_slack = 2;
        assert_eq!(critical(&p), [true, true, false]);
        // A critical path for each chain: what nothing waits on, and what holds it up.
        p.options.critical_slack = 0;
        p.options.multiple_critical = true;
        assert_eq!(critical(&p), [true, true, true]);
        let link = |pred| crate::Link { pred, kind: crate::LinkKind::FS, lag: 0, lag_unit: crate::DurationUnit::Days };
        let end = p.add_task("End", 480).unwrap();
        p.set_preds(end, vec![link(near), link(far)]).unwrap();
        assert_eq!(critical(&p), [true, true, false]);
    }
}
