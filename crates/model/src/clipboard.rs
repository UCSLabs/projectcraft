//! Tasks copied or cut, to paste into this plan or another: with their subtasks, the links among
//! them and their assignments.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Assignment, MAX_ASSIGNMENTS, MAX_OUTLINE_LEVEL, MAX_TASKS, ModelError, Outline, Project, Resource, ResourceId, Task, TaskId};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clip {
    /// Each copied task at level 1 and its subtasks as deep under it as they were.
    tasks: Vec<Task>,
    assignments: Vec<Assignment>,
    resources: Vec<Resource>,
    cut: bool,
}

impl Clip {
    /// The tasks it holds.
    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    /// The rows (0-based) its tasks are on in the plan they were copied from.
    pub fn rows(&self, p: &Project) -> Vec<usize> {
        let held: BTreeSet<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        p.tasks.iter().enumerate().filter(|(_, t)| held.contains(&t.id)).map(|(i, _)| i).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }
}

impl Project {
    /// The tasks and their subtasks, in the plan's order. A cut's keep their Unique IDs and
    /// baselines when they are pasted back.
    pub fn copy_tasks(&self, ids: &[TaskId], cut: bool) -> Result<Clip, ModelError> {
        let outline = Outline::of(self);
        let marked = self.subtree_rows(&outline, ids)?;
        let mut clip = Clip { cut, ..Clip::default() };
        let (mut end, mut top) = (0, 1);
        for (row, t) in self.tasks.iter().enumerate().filter(|(row, _)| marked.get(*row) == Some(&true)) {
            if row >= end {
                (end, top) = (outline.subtree_end(row), outline.level(row));
            }
            clip.tasks.push(Task { outline_level: outline.level(row).saturating_sub(top).saturating_add(1), ..t.clone() });
        }
        let held: BTreeSet<TaskId> = clip.tasks.iter().map(|t| t.id).collect();
        for t in &mut clip.tasks {
            t.preds.retain(|l| held.contains(&l.pred));
        }
        clip.assignments = self.assignments.iter().filter(|a| held.contains(&a.task)).cloned().collect();
        let used: BTreeSet<ResourceId> = clip.assignments.iter().map(|a| a.resource).collect();
        clip.resources = self.resources.iter().filter(|r| used.contains(&r.id)).cloned().collect();
        Ok(clip)
    }

    /// Puts the clip's tasks above `before` (at the end if `None`), at its outline level, and gives
    /// their Unique IDs. A resource is this plan's one of the same name, added when it has none.
    /// Copies are new tasks: no baseline holds them.
    pub fn paste_tasks(&mut self, clip: &Clip, before: Option<TaskId>) -> Result<Vec<TaskId>, ModelError> {
        if self.tasks.len().saturating_add(clip.tasks.len()) > MAX_TASKS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_TASKS} tasks")));
        }
        if self.assignments.len().saturating_add(clip.assignments.len()) > MAX_ASSIGNMENTS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_ASSIGNMENTS} assignments")));
        }
        let outline = Outline::of(self);
        let (row, goal) = match before {
            Some(b) => {
                let row = self.row_of(b).and_then(|r| r.checked_sub(1)).ok_or_else(|| ModelError::Invalid(format!("no task {b}")))?;
                (row, outline.level(row))
            }
            None => (self.tasks.len(), 1),
        };
        // What was cut comes back as itself, once.
        let here: BTreeSet<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let back = clip.cut && clip.tasks.iter().all(|t| t.id.0 < self.next_id && !here.contains(&t.id));
        let mut ids = BTreeMap::new();
        for t in &clip.tasks {
            let id = if back { t.id } else { TaskId(self.next_id.max(1)) };
            if !back {
                self.next_id = id.0.checked_add(1).ok_or_else(|| ModelError::Invalid("out of task ids".into()))?;
            }
            ids.insert(t.id, id);
        }
        let mut resources = BTreeMap::new();
        for r in &clip.resources {
            let same = self.resources.iter().find(|own| own.name.to_lowercase() == r.name.to_lowercase()).map(|own| own.id);
            let id = match same {
                Some(id) => id,
                None => {
                    let id = self.add_resource(Some(&r.name), r.kind, None)?;
                    // Its calendar and lists are the other plan's: it starts on this one's.
                    let own = self.resource_mut(id)?;
                    own.material_label.clone_from(&r.material_label);
                    own.initials.clone_from(&r.initials);
                    own.group.clone_from(&r.group);
                    (own.standard_rate, own.overtime_rate, own.cost_per_use) = (r.standard_rate, r.overtime_rate, r.cost_per_use);
                    id
                }
            };
            resources.insert(r.id, id);
        }
        let mut pasted = Vec::with_capacity(clip.tasks.len());
        for t in &clip.tasks {
            let mut t = t.clone();
            t.id = ids.get(&t.id).copied().unwrap_or(t.id);
            t.outline_level = t.outline_level.saturating_sub(1).saturating_add(goal).clamp(1, MAX_OUTLINE_LEVEL);
            for l in &mut t.preds {
                l.pred = ids.get(&l.pred).copied().unwrap_or(l.pred);
            }
            if t.calendar.is_some_and(|c| c != self.calendar_id && !self.calendars.iter().any(|own| own.id == c)) {
                t.calendar = None;
            }
            if !back {
                t.baselines.clear();
            }
            // Only a buffer the critical chain still has.
            if self.buffer_of(t.id).is_none() {
                t.chain.buffer = None;
            }
            pasted.push(t);
        }
        for a in &clip.assignments {
            let (Some(task), Some(resource)) = (ids.get(&a.task), resources.get(&a.resource)) else { continue };
            // A resource of the same name here may be of another type.
            let kind = |id: ResourceId, of: &[Resource]| of.iter().find(|r| r.id == id).map(|r| r.kind);
            if kind(*resource, &self.resources) != kind(a.resource, &clip.resources) {
                continue;
            }
            let baselines = if back { a.baselines.clone() } else { Vec::new() };
            self.assignments.push(Assignment { task: *task, resource: *resource, baselines, ..a.clone() });
        }
        let new = pasted.iter().map(|t| t.id).collect();
        self.tasks.splice(row..row, pasted);
        self.normalize_outline();
        Ok(new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, Link, LinkKind, ResourceType, Units};

    /// A (1), its subtasks B and C (C after B, B after D), and D; Ann works on B.
    fn plan() -> (Project, Vec<TaskId>) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let t: Vec<TaskId> = ["A", "B", "C", "D"].iter().map(|n| p.add_task(*n, 480).unwrap()).collect();
        for id in &t[1..3] {
            p.task_mut(*id).unwrap().outline_level = 2;
        }
        let link = |pred| Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days };
        p.task_mut(t[2]).unwrap().preds = vec![link(t[1])].into();
        p.task_mut(t[1]).unwrap().preds = vec![link(t[3])].into();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t[1], ann, Some(Units::Work(5_000))).unwrap();
        let s = crate::schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        (p, t)
    }

    fn names(p: &Project) -> Vec<(&str, u32)> {
        p.tasks.iter().map(|t| (t.name.as_str(), t.outline_level)).collect()
    }

    #[test]
    fn a_copy_takes_the_subtasks_their_links_and_their_assignments() {
        let (mut p, t) = plan();
        let clip = p.copy_tasks(&[t[0]], false).unwrap();
        // Above C, a subtask: the copies go in at its level.
        let new = p.paste_tasks(&clip, Some(t[2])).unwrap();
        assert_eq!(names(&p), [("A", 1), ("B", 2), ("A", 2), ("B", 3), ("C", 3), ("C", 2), ("D", 1)]);
        let c = p.task(new[2]).unwrap();
        assert_eq!(c.preds[0].pred, new[1], "a link among the copies joins the copies");
        assert!(p.task(new[1]).unwrap().preds.is_empty(), "a link to a task that wasn't copied goes");
        assert!(p.tasks.iter().filter(|t| new.contains(&t.id)).all(|t| t.baselines.is_empty()));
        assert_eq!((p.assignments.len(), p.resources.len()), (2, 1));
        assert_eq!((p.assignments[1].task, p.assignments[1].units), (new[1], Units::Work(5_000)));
        crate::schedule(&p).unwrap();
    }

    #[test]
    fn what_is_cut_comes_back_once_as_itself() {
        let (mut p, t) = plan();
        let clip = p.copy_tasks(&[t[0]], true).unwrap();
        p.delete_tasks(&[t[0]]).unwrap();
        assert_eq!(p.paste_tasks(&clip, None).unwrap(), t[..3]);
        assert_eq!(p.task(t[1]).unwrap().baselines.len(), 1);
        let again = p.paste_tasks(&clip, None).unwrap();
        assert!(again.iter().all(|id| !t.contains(id)));
    }

    #[test]
    fn another_plan_gets_the_resources_it_lacks() {
        let (from, t) = plan();
        let clip = from.copy_tasks(&[t[1]], false).unwrap();
        let mut to = Project::new("other", "2026-01-05".parse().unwrap());
        to.paste_tasks(&clip, None).unwrap();
        assert_eq!((to.resources[0].name.as_str(), to.assignments.len()), ("Ann", 1));
        // An Ann of another type isn't given work she can't do.
        let mut to = Project::new("other", "2026-01-05".parse().unwrap());
        to.add_resource(Some("ann"), ResourceType::Material, None).unwrap();
        to.paste_tasks(&clip, None).unwrap();
        assert_eq!((to.resources.len(), to.assignments.len()), (1, 0));
    }
}
