//! Other plans inserted whole in this one, a master project, as Microsoft Project's inserted projects:
//! a summary task named as the plan, over a row for each of its tasks. As a task of another plan
//! does ([`External`]), each stays as it was when the plan was last looked at, and is changed there.

use std::collections::{BTreeMap, BTreeSet};

use crate::external::{Held, Theirs, file_name, plan_key, same_plan};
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
        top.details.external = Some(External::new(plan, None, true));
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
            // Links to other inserted plans are made again, from this plan as it is now.
            let joined = mine.details.external.take().map(|x| x.joined).unwrap_or_default();
            mine.preds.retain(|l| !joined.contains(&l.pred));
            there.put(&mut mine, plan);
            let stands_for = t.details.external.as_ref().and_then(|x| Some((x.plan.clone(), x.task?)));
            mine.details.external = Some(External { stands_for, ..External::new(plan, Some(t.id), true) });
            mine.outline_level = level.saturating_add(theirs.level(r));
            if mine.outline_level > MAX_OUTLINE_LEVEL {
                return Err(ModelError::Invalid("the outline is too deep there for this plan".into()));
            }
            let summary = theirs.is_summary(r);
            let cost = if costs.is_empty() || summary { t.fixed_cost } else { costs.get(&t.id).copied().unwrap_or(0) };
            mine.fixed_cost = if costs.is_empty() { 0 } else { check_money(cost)? };
            if summary && t.manual.is_none() {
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
        self.bring_crew(plan, (other, s), &ids, &was)?;
        let name = if other.name.trim().is_empty() { file_name(plan) } else { &other.name };
        let top = self.task_mut(top)?;
        // Its dates are its tasks' now, where only its own were known.
        (top.name, top.manual) = (name.to_owned(), None);
        self.join_inserted();
        Ok(())
    }

    /// Where an inserted plan has a row for a task of another one inserted here, what follows that
    /// row follows the task itself, and the row goes. It stays where that would close a loop, leave a
    /// summary task without subtasks, or lose a link the task hasn't.
    /// lean: each link is checked by itself; check them together if plans with thousands turn up.
    fn join_inserted(&mut self) {
        let rows = || self.tasks.iter().filter_map(|t| Some((t.id, t.details.external.as_ref().filter(|x| x.inserted)?)));
        let own: BTreeMap<(String, TaskId), TaskId> =
            rows().filter(|(_, x)| x.stands_for.is_none()).filter_map(|(id, x)| Some(((plan_key(&x.plan), x.task?), id))).collect();
        let find = |(id, x): (TaskId, &External)| {
            let (plan, task) = x.stands_for.as_ref()?;
            Some((id, *own.get(&(plan_key(plan), *task))?))
        };
        let pairs: BTreeMap<TaskId, TaskId> = rows().filter_map(find).collect();
        if pairs.is_empty() {
            return;
        }
        let followers: Vec<TaskId> = self.tasks.iter().filter(|t| t.preds.iter().any(|l| pairs.contains_key(&l.pred))).map(|t| t.id).collect();
        for id in followers {
            let Ok(t) = self.task(id) else { continue };
            let (mut preds, mut joined): (Vec<Link>, Vec<TaskId>) = (Vec::with_capacity(t.preds.len()), Vec::new());
            for l in &t.preds {
                let to = pairs.get(&l.pred).copied().unwrap_or(l.pred);
                if to != l.pred {
                    // Once, where it follows the task already.
                    if t.preds.iter().chain(&preds).any(|x| x.pred == to) {
                        continue;
                    }
                    joined.push(to);
                }
                preds.push(Link { pred: to, ..*l });
            }
            if self.set_preds(id, preds).is_ok()
                && let Ok(t) = self.task_mut(id)
                && let Some(x) = t.details.external.as_mut()
            {
                x.joined.extend(joined);
            }
        }
        for (row, task) in pairs {
            let needed = self.tasks.iter().any(|t| t.preds.iter().any(|l| l.pred == row));
            let follows: BTreeSet<TaskId> = self.task(task).iter().flat_map(|t| &t.preds).map(|l| l.pred).collect();
            let told = self.task(row).is_ok_and(|t| t.preds.iter().all(|l| follows.contains(&l.pred)));
            let Ok(i) = self.row_index(row) else { continue };
            let level = |i: Option<usize>| i.and_then(|i| self.tasks.get(i)).map_or(0, |t| t.outline_level);
            let mine = level(Some(i));
            let alone = level(i.checked_sub(1)) < mine && level(i.checked_add(1)) < mine;
            if !needed && told && !alone {
                self.tasks.remove(i);
            }
        }
    }

    /// The inserted plan's summary task `id` is under, the plan, and the task's Unique ID there. None for
    /// that summary task itself.
    pub fn inserted_task(&self, id: TaskId) -> Option<(TaskId, &str, TaskId)> {
        let x = self.task(id).ok()?.details.external.as_ref().filter(|x| x.inserted)?;
        Some((self.inserted_plan(&x.plan)?.0, &x.plan, x.task?))
    }

    /// The summary task of the inserted plan in the file `plan`, and what is held of it.
    pub fn inserted_plan(&self, plan: &str) -> Option<(TaskId, Option<&Held>)> {
        let of = |t: &&Task| t.is_inserted_project() && t.details.external.as_ref().is_some_and(|x| same_plan(&x.plan, plan));
        let top = self.tasks.iter().find(of)?;
        Some((top.id, top.details.external.as_ref().and_then(|x| x.held.as_ref())))
    }

    /// The files of the inserted plans changed from here and not saved to them.
    pub fn held_plans(&self) -> Vec<&str> {
        self.tasks.iter().filter_map(|t| t.details.external.as_ref().filter(|x| x.held.is_some())).map(|x| x.plan.as_str()).collect()
    }

    /// Makes the plan inserted at `top` that of `other`, scheduled as `s`: as it is in its file, or
    /// `held` here until it is saved there.
    pub fn change_inserted(&mut self, top: TaskId, other: (&Project, &Schedule), held: Option<Held>) -> Result<(), ModelError> {
        let x = self.task_mut(top)?.details.external.as_mut().ok_or(ModelError::NoTask(top))?;
        x.held = held;
        let plan = x.plan.clone();
        if other.0.tasks.is_empty() {
            return Err(ModelError::Invalid(format!("{} has no tasks left: delete it here instead", file_name(&plan))));
        }
        self.fill_inserted(top, &plan, other)
    }

    /// How the inserted plan at `top` is here, and there now.
    pub(crate) fn inserted_change(&self, top: &Task, plan: &str, (other, s): (&Project, &Schedule)) -> Result<ExternalChange, ModelError> {
        let mut updated = self.clone();
        updated.fill_inserted(top.id, plan, (other, s))?;
        let now = updated.task(top.id)?.name.clone();
        let there = updated.inserted_dates(top.id);
        let (updated, own) = (updated.settled(), self.settled());
        // Their order is this plan's.
        let crew = |p: &Project| -> BTreeMap<_, _> { p.assignments.iter().map(|a| ((a.task, a.resource), a.clone())).collect() };
        let people = |p: &Project| -> BTreeMap<_, _> { p.resources.iter().map(|r| (r.id, r.clone())).collect() };
        let changed =
            updated.tasks != own.tasks || crew(&updated) != crew(&own) || people(&updated) != people(&own) || updated.calendars != own.calendars;
        Ok(ExternalChange { id: top.id, name: top.name.clone(), was: self.inserted_dates(top.id), now: Some((now, there)), changed })
    }

    /// When the plan inserted at `top` starts and finishes, as it is here.
    pub fn inserted_dates(&self, top: TaskId) -> Manual {
        let row = self.row_index(top).unwrap_or(usize::MAX);
        // Of a file that names the plan and hasn't its tasks.
        if let Some(dates) = self.tasks.get(row).and_then(|t| t.manual) {
            return dates;
        }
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
                (Some(x), above) => above.is_some() || (!outline.is_summary(row) && t.manual.is_none()) || !tops.insert(&x.plan),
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
        q.task_mut(paint).unwrap().details.external = Some(External::new("x", None, true));
        assert!(!q.bad_external().is_empty());
    }

    /// Frame, and Skin, whose Cladding follows Frame's Bolts by a row it has for it.
    fn frame_and_skin() -> (Project, Project, [TaskId; 3]) {
        let (f, ids) = frame();
        let mut skin = Project::new("Skin", "2026-01-05".parse().unwrap());
        let cladding = skin.add_task("Cladding", 480).unwrap();
        skin.link_external("Frame.projectcraft", (&f, &schedule(&f).unwrap()), ids[2], cladding, (LinkKind::FS, 0, DurationUnit::Days)).unwrap();
        (f, skin, ids)
    }

    fn names(p: &Project) -> Vec<&str> {
        p.tasks.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn links_between_inserted_plans_are_joined() {
        let (f, mut skin, _) = frame_and_skin();
        for frame_first in [true, false] {
            let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
            let mut plans = [("Frame.projectcraft", &f), ("Skin.projectcraft", &skin)];
            if !frame_first {
                plans.reverse();
            }
            for (name, q) in plans {
                p.insert_project(name, (q, &schedule(q).unwrap()), None).unwrap();
            }
            assert_eq!(p.tasks.iter().filter(|t| t.name == "Bolts").count(), 1, "{:?}", names(&p));
            assert_eq!(*row(&p, "Cladding").preds, fs(row(&p, "Bolts").id));
            assert!(p.bad_external().is_empty());
            schedule(&p).unwrap();
            // Up to date with both, and still so once updated.
            for (name, q) in plans {
                let s = schedule(q).unwrap();
                let (was, change) = (p.clone(), p.external_changes(name, q, &s).unwrap().remove(0));
                p.update_external(name, q, &s).unwrap();
                assert_eq!(p.tasks, was.tasks);
                assert!(change.is_same(), "{change:?}");
            }
        }
        // Frame goes: Skin's own row for Bolts is back when it is updated.
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let top = p.insert_project("Frame.projectcraft", (&f, &schedule(&f).unwrap()), None).unwrap();
        p.insert_project("Skin.projectcraft", (&skin, &schedule(&skin).unwrap()), None).unwrap();
        let mut without = p.clone();
        without.delete_tasks(&[top]).unwrap();
        without.update_external("Skin.projectcraft", &skin, &schedule(&skin).unwrap()).unwrap();
        assert_eq!(names(&without), ["Skin", "Bolts", "Cladding"]);
        assert_eq!(*row(&without, "Cladding").preds, fs(row(&without, "Bolts").id));
        // The link is taken away in Skin, and so here.
        let cladding = row(&skin, "Cladding").id;
        skin.set_preds(cladding, Vec::new()).unwrap();
        p.update_external("Skin.projectcraft", &skin, &schedule(&skin).unwrap()).unwrap();
        assert!(row(&p, "Cladding").preds.is_empty());
    }

    #[test]
    fn a_link_that_would_close_a_loop_keeps_its_row() {
        let (mut f, skin, ids) = frame_and_skin();
        // Frame's Steel has come to follow Cladding, which follows Bolts, which follows Steel.
        let s = schedule(&skin).unwrap();
        let cladding = row(&skin, "Cladding").id;
        f.link_external("Skin.projectcraft", (&skin, &s), cladding, ids[1], (LinkKind::FS, 0, DurationUnit::Days)).unwrap();
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        p.insert_project("Skin.projectcraft", (&skin, &s), None).unwrap();
        p.insert_project("Frame.projectcraft", (&f, &schedule(&f).unwrap()), None).unwrap();
        schedule(&p).unwrap();
        assert!(p.bad_external().is_empty());
        assert_eq!(names(&p).iter().filter(|n| **n == "Bolts" || **n == "Cladding").count(), 3, "{:?}", names(&p));
    }

    #[test]
    fn a_summary_keeps_its_last_row() {
        let (f, mut skin, _) = frame_and_skin();
        let over = skin.insert_task(Some(skin.tasks[0].id), "Before", 480).unwrap();
        let bolts = skin.tasks[1].id;
        skin.indent(&[bolts]).unwrap();
        assert!(Outline::of(&skin).is_summary(0), "{over:?}");
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        for (name, q) in [("Frame.projectcraft", &f), ("Skin.projectcraft", &skin)] {
            p.insert_project(name, (q, &schedule(q).unwrap()), None).unwrap();
        }
        assert_eq!(names(&p), ["Frame", "Works", "Steel", "Bolts", "Skin", "Before", "Bolts", "Cladding"]);
        assert_eq!(*row(&p, "Cladding").preds, fs(p.tasks[3].id));
        assert!(p.bad_external().is_empty());
    }
}
