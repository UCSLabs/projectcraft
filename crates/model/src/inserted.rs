//! Other plans inserted whole in this one, a master project, as Microsoft Project's inserted projects:
//! a summary task named as the plan, over a row for each of its tasks. As a task of another plan
//! does ([`External`]), each stays as it was when the plan was last looked at, and is changed there.

use std::collections::{BTreeMap, BTreeSet};

use crate::external::{Theirs, file_name, same_plan};
use crate::{
    Constraint, External, ExternalChange, Link, MAX_OUTLINE_LEVEL, MAX_TASKS, Manual, ModelError, Outline, Project, Schedule, Task, TaskId,
    check_money,
};

/// The first start and last finish of these.
fn span(all: impl Iterator<Item = Manual>) -> Manual {
    all.fold(Manual::default(), |a, m| Manual { start: a.start.into_iter().chain(m.start).min(), finish: a.finish.into_iter().chain(m.finish).max() })
}

impl Task {
    /// Whether it is of a plan inserted whole.
    pub fn is_inserted(&self) -> bool {
        self.details.external.as_ref().is_some_and(|x| x.inserted)
    }

    /// Whether it is the summary task that stands for one.
    pub fn is_inserted_project(&self) -> bool {
        self.details.external.as_ref().is_some_and(|x| x.inserted && x.task.is_none())
    }
}

impl Project {
    /// Inserts `other`, the plan in the file `plan` scheduled as `s`, above `before` or at the end.
    pub fn insert_project(&mut self, plan: &str, (other, s): (&Project, &Schedule), before: Option<TaskId>) -> Result<TaskId, ModelError> {
        if self.tasks.iter().any(|t| t.is_inserted_project() && t.details.external.as_ref().is_some_and(|x| same_plan(&x.plan, plan))) {
            return Err(ModelError::Invalid(format!("{} is inserted here already: update the links between projects", file_name(plan))));
        }
        if other.tasks.is_empty() {
            return Err(ModelError::Invalid(format!("{} has no tasks", file_name(plan))));
        }
        let autolink = std::mem::take(&mut self.options.autolink);
        let id = self.insert_task(before, "", 0);
        self.options.autolink = autolink;
        let id = id?;
        let top = self.task_mut(id)?;
        (top.estimated, top.constraint) = (false, Constraint::Asap);
        top.details.external = Some(External { plan: plan.to_owned(), task: None, inserted: true });
        self.fill_inserted(id, plan, (other, s))?;
        Ok(id)
    }

    /// Makes the rows under `top` those of `other`. A row its task had keeps its Unique ID, how it
    /// looks, and the links it has with this plan's own tasks.
    pub(crate) fn fill_inserted(&mut self, top: TaskId, plan: &str, (other, s): (&Project, &Schedule)) -> Result<(), ModelError> {
        let (row, outline) = (self.row_index(top)?, Outline::of(self));
        let (level, first) = (outline.level(row), row.saturating_add(1));
        let last = outline.subtree_end(row).max(first).min(self.tasks.len());
        let old: Vec<Task> = self.tasks.drain(first..last).collect();
        if self.tasks.len().saturating_add(other.tasks.len()) > MAX_TASKS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_TASKS} tasks")));
        }
        let mut was: BTreeSet<TaskId> = old.iter().map(|t| t.id).collect();
        let mut old: BTreeMap<TaskId, Task> = old.into_iter().filter_map(|t| Some((t.details.external.as_ref()?.task?, t))).collect();
        // Amounts of another currency would be added up as if they were of this one.
        let costs = if other.currency == self.currency { other.cost_by_task(Some(s)) } else { BTreeMap::new() };
        let theirs = Outline::of(other);
        let mut ids: BTreeMap<TaskId, TaskId> = BTreeMap::new();
        let mut rows = Vec::with_capacity(other.tasks.len());
        for (r, t) in other.tasks.iter().enumerate() {
            let there = Theirs::of(t, s).ok_or(ModelError::NoTask(t.id))?;
            let mut mine = match old.remove(&t.id) {
                Some(mine) => mine,
                None => self.new_task(String::new(), 0, 1)?,
            };
            there.put(&mut mine, plan);
            mine.details.external = Some(External { plan: plan.to_owned(), task: Some(t.id), inserted: true });
            mine.outline_level = level.saturating_add(theirs.level(r));
            if mine.outline_level > MAX_OUTLINE_LEVEL {
                return Err(ModelError::Invalid("the outline is too deep there for this plan".into()));
            }
            let summary = theirs.is_summary(r);
            let cost = if costs.is_empty() || summary { t.fixed_cost } else { costs.get(&t.id).copied().unwrap_or(0) };
            mine.fixed_cost = if costs.is_empty() { 0 } else { check_money(cost)? };
            if summary {
                mine.manual = None;
            }
            (mine.estimated, mine.milestone, mine.inactive, mine.constraint) = (t.estimated, t.milestone, t.inactive, Constraint::Asap);
            (mine.actual_start, mine.actual_finish, mine.actual_duration) = (t.actual_start, t.actual_finish, t.actual_duration);
            was.insert(mine.id);
            ids.insert(t.id, mine.id);
            rows.push(mine);
        }
        for (mine, t) in rows.iter_mut().zip(&other.tasks) {
            mine.preds.retain(|l| !was.contains(&l.pred));
            mine.preds.extend(t.preds.iter().filter_map(|l| Some(Link { pred: *ids.get(&l.pred)?, ..*l })));
        }
        self.tasks.splice(first..first, rows);
        let here: BTreeSet<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        self.tasks.iter_mut().for_each(|t| t.preds.retain(|l| here.contains(&l.pred)));
        let name = if other.name.trim().is_empty() { file_name(plan) } else { &other.name };
        self.task_mut(top)?.name = name.to_owned();
        Ok(())
    }

    /// How the inserted plan at `top` is here, and there now.
    pub(crate) fn inserted_change(&self, top: &Task, plan: &str, (other, s): (&Project, &Schedule)) -> Result<ExternalChange, ModelError> {
        let mut updated = self.clone();
        updated.fill_inserted(top.id, plan, (other, s))?;
        let now = updated.task(top.id)?.name.clone();
        let there = span(s.tasks.values().map(|d| Manual { start: Some(d.start_at), finish: Some(d.finish_at) }));
        let changed = updated.tasks != self.tasks;
        Ok(ExternalChange { id: top.id, name: top.name.clone(), was: self.inserted_dates(top.id), now: Some((now, there)), changed })
    }

    /// When the plan inserted at `top` starts and finishes, as it is here.
    pub fn inserted_dates(&self, top: TaskId) -> Manual {
        let row = self.row_index(top).unwrap_or(usize::MAX);
        let below = row.saturating_add(1)..Outline::of(self).subtree_end(row).min(self.tasks.len());
        span(self.tasks.get(below).unwrap_or_default().iter().filter_map(|t| t.manual))
    }

    /// The rows of each inserted plan, and how deep each is under its summary task.
    pub(crate) fn inserted_rows(&self) -> BTreeMap<&str, Vec<(TaskId, i64)>> {
        let mut out: BTreeMap<&str, Vec<(TaskId, i64)>> = BTreeMap::new();
        let mut top = 0;
        for (t, x) in self.tasks.iter().filter_map(|t| Some((t, t.details.external.as_ref().filter(|x| x.inserted)?))) {
            if x.task.is_none() {
                top = i64::from(t.outline_level);
            }
            out.entry(&x.plan).or_default().push((t.id, i64::from(t.outline_level).saturating_sub(top)));
        }
        out
    }

    /// The rows out of place: of an inserted plan and not under its summary task, or under it and
    /// not of the plan; and a plan inserted twice.
    pub(crate) fn misplaced(&self, outline: &Outline) -> BTreeSet<TaskId> {
        let plan = |row: usize| self.tasks.get(row).and_then(|t| t.details.external.as_ref()).filter(|x| x.inserted);
        let mut over: Vec<Option<usize>> = vec![None; self.tasks.len()];
        for (row, kids) in outline.children().into_iter().enumerate() {
            for k in kids {
                if let Some(x) = over.get_mut(k) {
                    *x = Some(row);
                }
            }
        }
        let mut tops = BTreeSet::new();
        let bad = |(row, t): (usize, &Task)| {
            let above = over.get(row).copied().flatten().and_then(plan);
            let wrong = match (plan(row), above) {
                (Some(x), above) if x.task.is_some() => above.is_none_or(|a| a.plan != x.plan),
                (Some(x), above) => above.is_some() || !outline.is_summary(row) || !tops.insert(&x.plan),
                (None, above) => above.is_some(),
            };
            wrong.then_some(t.id)
        };
        self.tasks.iter().enumerate().filter_map(bad).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, LinkKind, schedule};

    fn fs(pred: TaskId) -> Vec<Link> {
        vec![Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days }]
    }

    /// Frame: Works (Steel 2 days, then Bolts 1 day), £50 on Steel.
    fn frame() -> (Project, [TaskId; 3]) {
        let mut p = Project::new("Frame", "2026-01-05".parse().unwrap());
        let ids = [("Works", 480), ("Steel", 960), ("Bolts", 480)].map(|(n, d)| p.add_task(n, d).unwrap());
        p.indent(&ids[1..]).unwrap();
        p.set_preds(ids[2], fs(ids[1])).unwrap();
        p.set_fixed_cost(ids[1], 5000).unwrap();
        (p, ids)
    }

    fn row<'a>(p: &'a Project, name: &str) -> &'a Task {
        p.tasks.iter().find(|t| t.name == name).unwrap()
    }

    #[test]
    fn a_plan_is_inserted_whole_and_brought_up_to_date() {
        let (mut f, ids) = frame();
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let paint = p.add_task("Paint", 480).unwrap();
        let top = p.insert_project("Frame.projectcraft", (&f, &schedule(&f).unwrap()), Some(paint)).unwrap();
        let levels: Vec<_> = p.tasks.iter().map(|t| (t.name.as_str(), t.outline_level)).collect();
        assert_eq!(levels, [("Frame", 1), ("Works", 2), ("Steel", 3), ("Bolts", 3), ("Paint", 1)]);
        assert!(p.bad_external().is_empty());
        let bolts = row(&p, "Bolts").id;
        p.set_preds(paint, fs(bolts)).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!(s.tasks[&paint].start.to_string(), "2026-01-08");
        assert_eq!((s.tasks[&top].finish.to_string().as_str(), s.totals.cost), ("2026-01-07", 5000));
        assert!(s.tasks[&bolts].critical, "calculated like a summary task's");
        // The same there, until Steel is a day longer, has begun, and Bolts gives way to Rivets after Steel.
        let same = p.external_changes("frame.xml", &f, &schedule(&f).unwrap()).unwrap();
        assert!(same.len() == 1 && same[0].is_same(), "{same:?}");
        f.set_duration(ids[1], 1440, DurationUnit::Days).unwrap();
        let rivets = f.add_task("Rivets", 480).unwrap();
        f.set_preds(rivets, fs(ids[1])).unwrap();
        f.task_mut(ids[1]).unwrap().details.notes = "theirs".into();
        let there = schedule(&f).unwrap();
        let change = &p.external_changes("Frame.projectcraft", &f, &there).unwrap()[0];
        assert!(!change.is_same());
        assert_eq!(change.now.as_ref().unwrap().1.finish.unwrap().date.to_string(), "2026-01-08");
        p.update_external("Frame.projectcraft", &f, &there).unwrap();
        assert_eq!(row(&p, "Bolts").id, bolts, "it keeps its Unique ID, and Paint its link");
        assert_eq!(schedule(&p).unwrap().tasks[&paint].start.to_string(), "2026-01-09");
        assert_eq!(row(&p, "Rivets").preds[0].pred, row(&p, "Steel").id);
        // One gone from there goes here, with the links to it.
        f.delete_tasks(&[ids[2]]).unwrap();
        p.update_external("Frame.projectcraft", &f, &schedule(&f).unwrap()).unwrap();
        assert!(p.tasks.iter().all(|t| t.name != "Bolts") && p.task(paint).unwrap().preds.is_empty());
        assert!(p.external_changes("Frame.projectcraft", &f, &schedule(&f).unwrap()).unwrap()[0].is_same());
        assert!(p.insert_project("FRAME.xml", (&f, &schedule(&f).unwrap()), None).is_err(), "once");
    }

    #[test]
    fn an_inserted_plan_s_rows_are_changed_there_not_here() {
        let (f, _) = frame();
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let paint = p.add_task("Paint", 480).unwrap();
        let top = p.insert_project("Frame.projectcraft", (&f, &schedule(&f).unwrap()), None).unwrap();
        assert_eq!(p.task(top).unwrap().outline_level, 1);
        let before = p.clone();
        let steel = row(&p, "Steel").id;
        let refused = |edit: &dyn Fn(&mut Project)| {
            let mut q = before.clone();
            edit(&mut q);
            assert!(q.keep_external(&before, &[steel]).is_err());
        };
        refused(&|q| q.task_mut(steel).unwrap().name = "Iron".into());
        refused(&|q| q.delete_tasks(&[steel]).unwrap());
        refused(&|q| q.outdent(&[row(q, "Bolts").id]).unwrap());
        refused(&|q| assert!(q.insert_task(Some(steel), "Mine", 480).is_ok()));
        refused(&|q| q.tasks.swap(2, 3));
        // A new last task is this plan's own; the plan goes whole.
        p.insert_task(None, "Last", 480).unwrap();
        p.keep_external(&before, &[]).unwrap();
        assert_eq!(p.tasks.last().unwrap().outline_level, 1);
        p.delete_tasks(&[top]).unwrap();
        p.keep_external(&before, &[]).unwrap();
        assert_eq!(p.tasks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Paint", "Last"]);
        // A file's: rows out of place, or a plan twice.
        let mut q = before.clone();
        q.tasks.retain(|t| t.id != top);
        assert!(!q.bad_external().is_empty());
        let mut q = before.clone();
        q.task_mut(paint).unwrap().details.external = Some(External { plan: "x".into(), task: None, inserted: true });
        assert!(!q.bad_external().is_empty());
    }
}
