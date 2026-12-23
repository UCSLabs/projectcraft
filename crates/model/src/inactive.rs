//! Inactive tasks: kept in the plan with everything about them, but counting for nothing. An
//! inactive task shows the dates its own links give it; no other task, summary, resource, cost or
//! project total takes it into account.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::{ModelError, Outline, Project, TaskId};

impl Project {
    /// By row, whether the task is inactive. A summary is when every task below it is.
    pub fn inactive_rows(&self) -> Vec<bool> {
        self.rolled(self.tasks.iter().map(|t| t.inactive).collect())
    }

    /// By row, whether it counts for nothing in the schedule: inactive, or another plan's task that
    /// only follows this one's ([`Project::followers`]).
    pub(crate) fn aside_rows(&self) -> Vec<bool> {
        let followers = self.followers();
        self.rolled(self.tasks.iter().map(|t| t.inactive || followers.contains(&t.id)).collect())
    }

    /// `out`, by row, with each summary as every task below it is.
    fn rolled(&self, mut out: Vec<bool>) -> Vec<bool> {
        if !out.contains(&true) {
            return out;
        }
        let kids = Outline::of(self).children();
        // Inner summaries sit lower in the outline: bottom-up.
        for (row, k) in kids.iter().enumerate().rev().filter(|(_, k)| !k.is_empty()) {
            let all = k.iter().all(|&c| out.get(c).copied().unwrap_or(false));
            if let Some(x) = out.get_mut(row) {
                *x = all;
            }
        }
        out
    }

    /// The inactive tasks, summaries of nothing else included.
    pub fn inactive_tasks(&self) -> HashSet<TaskId> {
        self.tasks.iter().zip(self.inactive_rows()).filter(|(_, off)| *off).map(|(t, _)| t.id).collect()
    }

    /// Makes tasks active or inactive, a summary with its subtasks. A complete task can't be
    /// made inactive: its work is done.
    pub fn set_active(&mut self, ids: &[TaskId], active: bool) -> Result<(), ModelError> {
        let outline = Outline::of(self);
        let mut rows = Vec::new();
        for id in ids {
            let row = self.tasks.iter().position(|t| t.id == *id).ok_or(ModelError::NoTask(*id))?;
            rows.extend(row..outline.subtree_end(row));
        }
        let done = |&&r: &&usize| !outline.is_summary(r) && self.tasks.get(r).is_some_and(crate::Task::is_complete);
        if !active && let Some(t) = rows.iter().find(done).and_then(|r| self.tasks.get(*r)) {
            return Err(ModelError::Invalid(format!("{} is complete: a complete task can't be made inactive", t.name)));
        }
        for r in rows {
            let summary = outline.is_summary(r);
            if let Some(t) = self.tasks.get_mut(r) {
                t.inactive = !active && !summary;
            }
        }
        Ok(())
    }

    /// The plan without the links an inactive task would drive an active one by.
    pub(crate) fn without_inactive_links<'a>(&'a self, inactive: &[bool]) -> Cow<'a, Project> {
        if !inactive.contains(&true) {
            return Cow::Borrowed(self);
        }
        let off: HashSet<TaskId> = self.tasks.iter().zip(inactive).filter(|(_, x)| **x).map(|(t, _)| t.id).collect();
        let mut p = self.clone();
        for t in p.tasks.iter_mut().filter(|t| !off.contains(&t.id)) {
            t.preds.retain(|l| !off.contains(&l.pred));
        }
        Cow::Owned(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, ResourceType, Units, parse_preds, schedule};

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    /// Monday 5 January 2026: Fit out (summary) over Paint 2d → Carpet 3d → Clean 1d, one person
    /// on each at £10 an hour. With Carpet inactive, Clean loses its link and starts on Monday;
    /// Carpet still shows the dates Paint gives it.
    #[test]
    fn an_inactive_task_counts_for_nothing() {
        let mut p = Project::new("Fit out", d("2026-01-05"));
        let top = p.add_task("Fit out", 480).unwrap();
        let ids: Vec<TaskId> = [("Paint", 2), ("Carpet", 3), ("Clean", 1)].map(|(n, days)| p.add_task(n, days * 480).unwrap()).to_vec();
        ids.iter().for_each(|id| p.task_mut(*id).unwrap().outline_level = 2);
        for (at, pred) in [(1, "2"), (2, "3")] {
            let l = parse_preds(pred, &p.options).unwrap();
            p.set_preds(ids[at], l).unwrap();
        }
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.resources[0].standard_rate = 1_000;
        for id in &ids {
            p.assign(*id, ann, Some(Units::Work(10_000))).unwrap();
        }
        let s = schedule(&p).unwrap();
        assert_eq!((s.finish, p.total_cost(None), p.work_by_task()[&top]), (d("2026-01-12"), 48_000, 2_880));

        p.set_active(&[ids[1]], false).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&ids[1]].start, s.tasks[&ids[1]].finish), (d("2026-01-07"), d("2026-01-09")));
        assert_eq!(s.tasks[&ids[2]].start, d("2026-01-05"));
        assert_eq!((s.finish, s.tasks[&top].finish), (d("2026-01-06"), d("2026-01-06")));
        assert!(s.tasks[&ids[1]].inactive && !s.tasks[&ids[1]].critical && s.tasks[&ids[0]].critical);
        assert_eq!((p.total_cost(None), p.cost_by_task(None)[&top], p.work_by_task()[&top]), (24_000, 24_000, 1_440));
        assert_eq!((s.totals.cost, s.tasks[&top].amounts.work), (24_000, 1_440));
        let u = p.usage(&s).unwrap();
        assert_eq!(u.resources[0].days.values().sum::<i64>(), 1_440);

        // The whole summary: nothing left to count, and nothing breaks.
        p.set_active(&[top], false).unwrap();
        assert!(p.inactive_rows().iter().all(|x| *x));
        assert_eq!(schedule(&p).unwrap().totals.cost, 0);
        p.set_active(&[top], true).unwrap();
        assert_eq!(schedule(&p).unwrap().finish, d("2026-01-12"));
        assert!(p.set_active(&[TaskId(99)], false).is_err());
    }
}
