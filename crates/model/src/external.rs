//! Tasks of other plans that tasks of this one follow, as Microsoft Project's external tasks:
//! each has a row here, held at the dates it had when the other plan was last looked at. So this
//! plan's dates never depend on another file; bringing them up to date is a command.
//!
//! lean: the other plan isn't written to, so it shows nothing of the link; and a file read by
//! Microsoft Project's XML names the plan but not the task in it, found by its name.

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
}

/// The longest file name or path kept.
pub(crate) const MAX_PLAN: usize = 512;

/// The name of the file at `path`, of any system.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Whether two paths name the same plan: the same file name, whatever its folder and kind.
fn same_plan(a: &str, b: &str) -> bool {
    let stem = |p: &str| {
        let name = file_name(p);
        name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_lowercase()
    };
    stem(a) == stem(b)
}

/// How a task of another plan is here, and there now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalChange {
    pub id: TaskId,
    pub name: String,
    pub was: Manual,
    /// Its name and dates there; none when it isn't there any more.
    pub now: Option<(String, Manual)>,
}

impl ExternalChange {
    pub fn is_same(&self) -> bool {
        self.now.as_ref().is_some_and(|(name, dates)| (name, dates) == (&self.name, &self.was))
    }
}

/// What of a task of `other`, scheduled as `s`, is kept here.
struct Theirs {
    id: TaskId,
    name: String,
    duration: i64,
    unit: crate::DurationUnit,
    dates: Manual,
}

impl Theirs {
    fn of(t: &Task, s: &Schedule) -> Option<Theirs> {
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

    fn put(self, t: &mut Task, plan: &str) {
        (t.name, t.duration, t.duration_unit, t.manual) = (self.name, self.duration, self.unit, Some(self.dates));
        t.details.external = Some(External { plan: plan.to_owned(), task: Some(self.id) });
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
        let has = |t: &&Task| t.details.external.as_ref().is_some_and(|x| x.task == Some(theirs) && same_plan(&x.plan, plan));
        let id = match self.tasks.iter().find(has).map(|t| t.id) {
            Some(id) => id,
            None => {
                // Its row isn't a step in a chain here.
                let autolink = std::mem::take(&mut self.options.autolink);
                let id = self.insert_task(Some(successor), there.name.clone(), 0);
                self.options.autolink = autolink;
                id?
            }
        };
        let t = self.task_mut(id)?;
        t.estimated = false;
        there.put(t, plan);
        let mut preds = self.task(successor)?.preds.clone();
        preds.retain(|l| l.pred != id);
        preds.push(Link { pred: id, kind, lag, lag_unit });
        self.set_preds(successor, preds)
    }

    /// How the tasks here of the plan in the file `plan` are in `other`, scheduled as `s`. An
    /// error when none is of it.
    pub fn external_changes(&self, plan: &str, other: &Project, s: &Schedule) -> Result<Vec<ExternalChange>, ModelError> {
        let of = |t: &Task| {
            let from = t.details.external.as_ref().filter(|x| same_plan(&x.plan, plan))?;
            let now = Theirs::find(t, from, other, s).map(|x| (x.name, x.dates));
            Some(ExternalChange { id: t.id, name: t.name.clone(), was: t.manual.unwrap_or_default(), now })
        };
        let list: Vec<ExternalChange> = self.tasks.iter().filter_map(of).collect();
        if list.is_empty() { Err(ModelError::Invalid(format!("no task here is from {}", file_name(plan)))) } else { Ok(list) }
    }

    /// Brings the tasks here of the plan in the file `plan` up to date. One that isn't there any
    /// more stays as it was.
    pub fn update_external(&mut self, plan: &str, other: &Project, s: &Schedule) -> Result<(), ModelError> {
        for c in self.external_changes(plan, other, s)? {
            let t = self.task_mut(c.id)?;
            let found = t.details.external.as_ref().and_then(|x| Theirs::find(t, x, other, s));
            if let Some(x) = found {
                x.put(t, plan);
            }
        }
        Ok(())
    }

    /// The rows marked as another plan's that can't be: with no plan or dates, subtasks or resources.
    pub fn bad_external(&self) -> Vec<TaskId> {
        if self.tasks.iter().all(|t| t.details.external.is_none()) {
            return Vec::new();
        }
        let outline = Outline::of(self);
        let staffed: std::collections::BTreeSet<TaskId> = self.assignments.iter().map(|a| a.task).collect();
        let bad = |(row, t): &(usize, &Task)| {
            t.details.external.as_ref().is_some_and(|x| {
                x.plan.is_empty() || t.manual.is_none_or(|m| m.start.is_none()) || outline.is_summary(*row) || staffed.contains(&t.id)
            })
        };
        self.tasks.iter().enumerate().filter(bad).map(|(_, t)| t.id).collect()
    }

    /// After an edit since `before`: what is another plan's to say is put back where the edit was of
    /// the whole plan, and the edit refused where it `named` the task.
    pub fn keep_external(&mut self, before: &Project, named: &[TaskId]) -> Result<(), ModelError> {
        let refuse = |t: &Task| {
            let plan = t.details.external.as_ref().map_or("", |x| file_name(&x.plan));
            Err(ModelError::Invalid(format!("{} is a task of {plan}: change it there, then update the links between projects", t.name)))
        };
        if let Some(t) = self.bad_external().first().and_then(|id| self.task(*id).ok()) {
            return refuse(t);
        }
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
}
