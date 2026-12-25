//! Tasks of other plans that tasks of this one follow, or that follow them, as Microsoft Project's external tasks:
//! each has a row here, held at the dates it had when the other plan was last looked at. So this
//! plan's dates never depend on another file; bringing them up to date is a command.
//!
//! The other plan isn't written to: it shows what follows its tasks once told where to look
//! ([`Project::show_followers`]). A file read by Microsoft Project's XML names the plan but not the
//! task in it, found by its name.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{Link, LinkKind, Manual, ModelError, Outline, Project, Schedule, Task, TaskId};

/// Where a task of another plan is from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct External {
    /// Its plan's file, as linked: a name, or a path from a file of another program.
    pub plan: String,
    /// Its Unique ID there, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// Of a plan inserted whole ([`Project::insert_project`]); with no task, the plan's own summary task.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub inserted: bool,
    /// In an inserted plan, a row that is itself of another plan: that plan, and its Unique ID there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stands_for: Option<(String, TaskId)>,
    /// The tasks of other inserted plans it follows in place of such rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joined: Vec<TaskId>,
    /// On an inserted plan's summary task: the plan as changed from here, not yet saved to its file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Held>,
}

/// An inserted plan changed from here, until it is saved to its own file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// The plan, as its file is to be. It is checked as a file is whenever it is read.
    pub text: Arc<str>,
    /// Which version of its file it was made from.
    pub base: u64,
}

impl External {
    pub fn new(plan: &str, task: Option<TaskId>, inserted: bool) -> External {
        External { plan: plan.to_owned(), task, inserted, stands_for: None, joined: Vec::new(), held: None }
    }
}

/// The longest file name or path kept.
pub(crate) const MAX_PLAN: usize = 512;

/// The name of the file at `path`, of any system.
pub fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether two paths name the same plan: the same file name, whatever its folder and kind.
pub fn same_plan(a: &str, b: &str) -> bool {
    plan_key(a) == plan_key(b)
}

/// What the paths of the same plan have in common.
pub(crate) fn plan_key(path: &str) -> String {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_lowercase()
}

/// How a task of another plan is here, and there now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalChange {
    pub id: TaskId,
    pub name: String,
    pub was: Manual,
    /// Its name and dates there; none when it isn't there any more.
    pub now: Option<(String, Manual)>,
    /// Of an inserted plan: something of it, which its dates may not show.
    pub changed: bool,
}

impl ExternalChange {
    pub fn is_same(&self) -> bool {
        !self.changed && self.now.as_ref().is_some_and(|(name, dates)| (name, dates) == (&self.name, &self.was))
    }
}

/// What of a task of `other`, scheduled as `s`, is kept here.
pub(crate) struct Theirs {
    id: TaskId,
    name: String,
    duration: i64,
    unit: crate::DurationUnit,
    dates: Manual,
}

impl Theirs {
    pub(crate) fn of(t: &Task, s: &Schedule) -> Option<Theirs> {
        let d = s.tasks.get(&t.id)?;
        let dates = Manual { start: Some(d.start_at), finish: Some(d.finish_at) };
        let rolled = s.rolled_up.get(&t.id).copied();
        let unit = if rolled.is_some() { crate::DurationUnit::Days } else { t.duration_unit };
        Some(Theirs { id: t.id, name: t.name.clone(), duration: rolled.unwrap_or(t.duration), unit, dates })
    }

    /// The task a row here is of: by its Unique ID, or the only one of its name.
    fn find(t: &Task, from: &External, other: &Project, s: &Schedule) -> Option<Theirs> {
        let there = match from.task {
            Some(id) => other.task(id).ok()?,
            None => {
                let mut named = other.tasks.iter().filter(|o| o.name == t.name);
                named.next().filter(|_| named.next().is_none())?
            }
        };
        Theirs::of(there, s)
    }

    pub(crate) fn put(self, t: &mut Task, plan: &str) {
        (t.name, t.duration, t.duration_unit, t.manual) = (self.name, self.duration, self.unit, Some(self.dates));
        t.details.external = Some(External::new(plan, Some(self.id), false));
    }
}

impl Project {
    /// Makes `successor` follow task `theirs` of `other`, the plan in the file `plan` scheduled as
    /// `s`: it gets a row above the successor, unless it has one.
    pub fn link_external(
        &mut self,
        plan: &str,
        (other, s): (&Project, &Schedule),
        theirs: TaskId,
        successor: TaskId,
        (kind, lag, lag_unit): (LinkKind, i64, crate::DurationUnit),
    ) -> Result<(), ModelError> {
        let there = Theirs::of(other.task(theirs)?, s).ok_or(ModelError::NoTask(theirs))?;
        if self.task(successor)?.details.external.is_some() {
            return Err(ModelError::Invalid("the successor is itself a task of another plan".into()));
        }
        let id = match self.row_of_external(plan, theirs) {
            Some(id) => id,
            None => self.insert_external(Some(successor), &there)?,
        };
        there.put(self.task_mut(id)?, plan);
        let mut preds = self.task(successor)?.preds.clone();
        preds.retain(|l| l.pred != id);
        preds.push(Link { pred: id, kind, lag, lag_unit });
        self.set_preds(successor, preds.to_vec())
    }

    /// Shows the tasks of `other`, the plan in the file `plan` scheduled as `s`, that follow this
    /// one's: each gets a row after the task it follows, unless it has one, and its links. `own` is
    /// this plan's file, as `other` knows it, and `here` its schedule.
    /// lean: a link since taken away there stays here until its row is deleted.
    pub fn show_followers(&mut self, (own, here): (&str, &Schedule), plan: &str, (other, s): (&Project, &Schedule)) -> Result<(), ModelError> {
        // This plan's tasks, by their rows there.
        let ours = |t: &Task| {
            let from = t.details.external.as_ref().filter(|x| same_plan(&x.plan, own))?;
            let task = Theirs::find(t, from, self, here)?.id;
            self.task(task).is_ok_and(|t| !t.is_external()).then_some((t.id, task))
        };
        let ours: BTreeMap<TaskId, TaskId> = other.tasks.iter().filter_map(ours).collect();
        // The last first, as each goes right after what it follows.
        let mut any = false;
        for t in other.tasks.iter().rev().filter(|t| !t.is_external()) {
            let links: Vec<Link> = t.preds.iter().filter_map(|l| Some(Link { pred: *ours.get(&l.pred)?, ..*l })).collect();
            let (Some(first), Some(there)) = (links.first(), Theirs::of(t, s)) else { continue };
            any = true;
            let id = match self.row_of_external(plan, t.id) {
                Some(id) => id,
                None => {
                    let outline = Outline::of(self);
                    let row = self.row_index(first.pred)?;
                    let below = self.tasks.get(outline.subtree_end(row)).map(|t| t.id);
                    let id = self.insert_external(below, &there)?;
                    self.task_mut(id)?.outline_level = outline.level(row);
                    id
                }
            };
            there.put(self.task_mut(id)?, plan);
            let mut preds = self.task(id)?.preds.clone();
            preds.retain(|l| links.iter().all(|x| x.pred != l.pred));
            preds.extend(links);
            self.set_preds(id, preds.to_vec())?;
        }
        if any { Ok(()) } else { Err(ModelError::Invalid(format!("nothing in {} follows a task of {}", file_name(plan), file_name(own)))) }
    }

    /// Other plans' tasks that only follow this one's: they show where the work goes on, and move
    /// neither the finish of this plan nor what is critical in it.
    pub(crate) fn followers(&self) -> BTreeSet<TaskId> {
        let mut out: BTreeSet<TaskId> =
            self.tasks.iter().filter(|t| t.is_external() && !t.is_inserted() && !t.preds.is_empty()).map(|t| t.id).collect();
        if !out.is_empty() {
            self.tasks.iter().flat_map(|t| &t.preds).for_each(|l| {
                out.remove(&l.pred);
            });
        }
        out
    }

    /// The row here of task `theirs` of the plan in the file `plan`.
    fn row_of_external(&self, plan: &str, theirs: TaskId) -> Option<TaskId> {
        let has = |t: &&Task| t.details.external.as_ref().is_some_and(|x| !x.inserted && x.task == Some(theirs) && same_plan(&x.plan, plan));
        self.tasks.iter().find(has).map(|t| t.id)
    }

    /// A row above `before` for another plan's task: not a step in a chain here.
    fn insert_external(&mut self, before: Option<TaskId>, there: &Theirs) -> Result<TaskId, ModelError> {
        let autolink = std::mem::take(&mut self.options.autolink);
        let id = self.insert_task(before, there.name.clone(), 0);
        self.options.autolink = autolink;
        let id = id?;
        self.task_mut(id)?.estimated = false;
        Ok(id)
    }

    /// How the tasks here of the plan in the file `plan` are in `other`, scheduled as `s`. An
    /// error when none is of it.
    pub fn external_changes(&self, plan: &str, other: &Project, s: &Schedule) -> Result<Vec<ExternalChange>, ModelError> {
        let of = |t: &Task| {
            let from = t.details.external.as_ref().filter(|x| !x.inserted && same_plan(&x.plan, plan))?;
            let now = Theirs::find(t, from, other, s).map(|x| (x.name, x.dates));
            Some(ExternalChange { id: t.id, name: t.name.clone(), was: t.manual.unwrap_or_default(), now, changed: false })
        };
        let mut list: Vec<ExternalChange> = self.tasks.iter().filter_map(of).collect();
        for t in self.tasks.iter().filter(|t| t.is_inserted_project()) {
            if let Some(x) = t.details.external.as_ref().filter(|x| same_plan(&x.plan, plan)) {
                list.push(self.inserted_change(t, &x.plan, (other, s))?);
            }
        }
        if list.is_empty() { Err(ModelError::Invalid(format!("no task here is from {}", file_name(plan)))) } else { Ok(list) }
    }

    /// Brings the tasks here of the plan in the file `plan` up to date. One that isn't there any
    /// more stays as it was.
    pub fn update_external(&mut self, plan: &str, other: &Project, s: &Schedule) -> Result<(), ModelError> {
        for c in self.external_changes(plan, other, s)? {
            let t = self.task_mut(c.id)?;
            if t.is_inserted() {
                self.change_inserted(c.id, (other, s), None)?;
                continue;
            }
            let found = t.details.external.as_ref().and_then(|x| Theirs::find(t, x, other, s));
            if let Some(x) = found {
                x.put(t, plan);
            }
        }
        Ok(())
    }

    /// The rows marked as another plan's that can't be: with no plan or dates, subtasks or resources.
    pub fn bad_external(&self) -> Vec<TaskId> {
        if self.tasks.iter().all(|t| t.details.external.is_none()) && self.resources.iter().all(|r| r.details.from.is_none()) {
            return Vec::new();
        }
        let outline = Outline::of(self);
        let staffed = self.misplaced_crew();
        let misplaced = self.misplaced(&outline);
        let bad = |(row, t): &(usize, &Task)| {
            let summary = outline.is_summary(*row);
            misplaced.contains(&t.id)
                || staffed.contains(&t.id)
                || t.details.external.as_ref().is_some_and(|x| {
                    let undated = t.manual.is_none_or(|m| m.start.is_none());
                    x.plan.is_empty() || (undated && !(x.inserted && summary)) || (summary && !x.inserted)
                })
        };
        self.tasks.iter().enumerate().filter(bad).map(|(_, t)| t.id).collect()
    }

    /// After an edit since `before`: what is another plan's to say is put back where the edit was of
    /// the whole plan, and the edit refused where it `named` the task.
    pub fn keep_external(&mut self, before: &Project, named: &[TaskId]) -> Result<(), ModelError> {
        let refuse = |t: &Task| {
            let text = match &t.details.external {
                Some(x) => format!("{} is of {}: change it there, then update the links between projects", t.name, file_name(&x.plan)),
                None => format!("{} can't go among the tasks of an inserted project, nor have its resources", t.name),
            };
            Err(ModelError::Invalid(text))
        };
        if let Some(t) = self.bad_external().first().and_then(|id| self.task(*id).ok()) {
            return refuse(t);
        }
        // An inserted plan stays whole, in its order, or goes whole.
        let (was, is) = (before.inserted_rows(), self.inserted_rows());
        let broken = was.iter().find(|(plan, rows)| is.get(*plan).is_some_and(|now| now != *rows));
        if let Some(t) = broken.and_then(|(_, rows)| before.task(rows.first()?.0).ok()) {
            return refuse(t);
        }
        self.keep_crew(before, named)?;
        for old in before.tasks.iter().filter(|t| t.details.external.is_some()) {
            let Ok(t) = self.task_mut(old.id) else { continue };
            // Where it is, what it follows here and how it looks are this plan's.
            let mut same = old.clone();
            same.details = t.details.clone();
            (same.details.external, same.details.actual_fixed_cost) = (old.details.external.clone(), old.details.actual_fixed_cost);
            same.details.actual_fixed_days.clone_from(&old.details.actual_fixed_days);
            same.preds.clone_from(&t.preds);
            same.baselines.clone_from(&t.baselines);
            (same.inactive, same.priority, same.outline_level, same.deadline) = (t.inactive, t.priority, t.outline_level, t.deadline);
            if same != *t {
                if named.contains(&old.id) {
                    return refuse(old);
                }
                *t = same;
            }
        }
        Ok(())
    }
}

impl Task {
    /// Whether it is another plan's ([`External`]).
    pub fn is_external(&self) -> bool {
        self.details.external.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, schedule};

    /// Steel, of the frame's plan, is done on Thursday 8 January: Cladding here starts on Friday,
    /// and moves when Steel does, once told.
    #[test]
    fn a_task_follows_one_of_another_plan() {
        let day = "2026-01-05".parse().unwrap();
        let mut frame = Project::new("Frame", day);
        let steel = frame.add_task("Steel", 4 * 480).unwrap();
        let mut p = Project::new("Shell", day);
        p.options.autolink = true;
        let first = p.add_task("Order", 480).unwrap();
        let clad = p.add_task("Cladding", 2 * 480).unwrap();
        let fs = (LinkKind::FS, 0, DurationUnit::Days);
        let s = schedule(&frame).unwrap();
        for _ in 0..2 {
            p.link_external("Frame.projectcraft", (&frame, &s), steel, clad, fs).unwrap();
        }
        assert_eq!(p.tasks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Order", "Steel", "Cladding"]);
        let start = |p: &Project| schedule(p).unwrap().tasks[&clad].start.to_string();
        assert_eq!(start(&p), "2026-01-09");
        assert!(p.link_external("x", (&frame, &s), TaskId(9), clad, fs).is_err());

        frame.set_duration(steel, 5 * 480, DurationUnit::Days).unwrap();
        let s = schedule(&frame).unwrap();
        let there = p.external_changes(r"C:\Plans\frame.mpp", &frame, &s).unwrap();
        assert!(there.len() == 1 && !there[0].is_same());
        assert!(p.external_changes("Other.mpp", &frame, &s).is_err());
        p.update_external("Frame.projectcraft", &frame, &s).unwrap();
        assert_eq!(start(&p), "2026-01-12");
        assert!(p.external_changes("Frame.projectcraft", &frame, &s).unwrap()[0].is_same());

        // What is the other plan's stays so; its place and notes are this one's.
        let before = p.clone();
        let ghost = p.tasks[1].id;
        p.task_mut(ghost).unwrap().details.notes = "Ring first".into();
        p.set_duration(ghost, 480, DurationUnit::Days).unwrap();
        assert!(p.keep_external(&before, &[ghost]).is_err());
        p.keep_external(&before, &[]).unwrap();
        let t = p.task(ghost).unwrap();
        assert_eq!((t.duration, t.details.notes.as_str()), (5 * 480, "Ring first"));
        let mut p = before.clone();
        p.move_to("2026-01-19".parse().unwrap(), true).unwrap();
        assert_eq!(p.task(ghost), before.task(ghost));
        // It counts nothing towards the plan's own progress.
        for id in [first, clad] {
            p.set_progress(id, &crate::Progress { percent: Some(100), ..Default::default() }).unwrap();
        }
        assert_eq!(schedule(&p).unwrap().project.unwrap().percent_complete, 100);

        // Gone there: it stays.
        frame.tasks.clear();
        let s = schedule(&frame).unwrap();
        assert_eq!(p.external_changes("Frame", &frame, &s).unwrap()[0].now, None);
        p.update_external("Frame", &frame, &s).unwrap();
        assert_eq!(p.tasks.len(), 3);
    }

    /// Cladding, of the shell's plan, follows Steel and lasts past the frame's finish: the frame's
    /// plan shows it after Steel, and its own finish and critical path stay as they were.
    #[test]
    fn a_plan_shows_what_follows_it_in_another() {
        let day = "2026-01-05".parse().unwrap();
        let mut frame = Project::new("Frame", day);
        frame.options.autolink = true;
        let steel = frame.add_task("Steel", 4 * 480).unwrap();
        let paint = frame.add_task("Paint", 480).unwrap();
        frame.set_preds(paint, vec![Link { pred: steel, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days }]).unwrap();
        let before = schedule(&frame).unwrap();
        let mut shell = Project::new("Shell", day);
        let clad = shell.add_task("Cladding", 20 * 480).unwrap();
        let glaze = shell.add_task("Glazing", 480).unwrap();
        for t in [clad, glaze] {
            shell.link_external("Frame.projectcraft", (&frame, &before), steel, t, (LinkKind::SS, 480, DurationUnit::Days)).unwrap();
        }
        let s = schedule(&shell).unwrap();
        for _ in 0..2 {
            let here = schedule(&frame).unwrap();
            frame.show_followers(("frame.projectcraft", &here), "Shell.projectcraft", (&shell, &s)).unwrap();
            assert_eq!(frame.tasks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Steel", "Cladding", "Glazing", "Paint"]);
        }
        let row = frame.tasks[1].clone();
        assert_eq!(*row.preds, [Link { pred: steel, kind: LinkKind::SS, lag: 480, lag_unit: DurationUnit::Days }]);
        assert_eq!(frame.task(paint).unwrap().preds[0].pred, steel, "the chain is as it was");
        let now = schedule(&frame).unwrap();
        assert_eq!((now.tasks[&row.id].start_at, now.tasks[&row.id].finish_at), (s.tasks[&clad].start_at, s.tasks[&clad].finish_at));
        assert!(now.tasks[&row.id].finish > now.finish && !now.tasks[&row.id].critical && !now.tasks[&row.id].inactive);
        assert_eq!(now.finish, before.finish);
        for t in [steel, paint] {
            assert_eq!(now.tasks[&t], before.tasks[&t]);
        }
        assert!(now.project.unwrap().finish_at == before.project.unwrap().finish_at);

        // Another file name, or a plan with no such link.
        assert!(frame.show_followers(("Roof.projectcraft", &now), "Shell.projectcraft", (&shell, &s)).is_err());
        // A loop through both plans is refused.
        let mut loops = frame.clone();
        assert!(loops.link_external("Shell.projectcraft", (&shell, &s), clad, steel, (LinkKind::FS, 0, DurationUnit::Days)).is_err());
    }
}
