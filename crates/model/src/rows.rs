//! Inserting, moving and deleting rows. A summary task moves or deletes with its whole subtree, as
//! in Microsoft Project. Unique IDs never change and are never reused, so links (stored by Unique
//! ID) survive any reorder; only the ID column, the row number, renumbers.
//!
//! Each edit is all or nothing: a refused one leaves the project exactly as it was.

use std::collections::BTreeSet;

use crate::{
    CIRCULAR_OUTLINE, Constraint, DurationUnit, Link, LinkKind, MAX_OUTLINE_LEVEL, MAX_TASKS, ModelError, Outline, Project, Task, TaskId, TaskType,
    check_minutes, schedule,
};

impl Project {
    /// Inserts a task above `before` at that row's outline level, or at the end at the last row's
    /// level, and returns its new Unique ID.
    pub fn insert_task(&mut self, before: Option<TaskId>, name: impl Into<String>, duration: i64) -> Result<TaskId, ModelError> {
        let outline = Outline::of(self);
        let (row, level) = match before {
            Some(b) => {
                let row = self.row_index(b)?;
                (row, outline.level(row))
            }
            // Never in an inserted project: beside it.
            None => {
                let own = self.tasks.iter().rposition(|t| !t.is_inserted() || t.is_inserted_project());
                (self.tasks.len(), own.map_or(1, |row| outline.level(row)))
            }
        };
        let task = self.new_task(name.into(), duration, level)?;
        let id = task.id;
        self.tasks.insert(row, task);
        if self.options.autolink {
            self.join_chain(row, row);
        }
        Ok(id)
    }

    /// Insert Summary: a new summary task over these tasks and those between them, at their level;
    /// they go under it with their subtasks, and keep their links.
    pub fn insert_summary(&mut self, ids: &[TaskId], name: impl Into<String>) -> Result<TaskId, ModelError> {
        let row_of: std::collections::BTreeMap<TaskId, usize> = self.tasks.iter().enumerate().map(|(row, t)| (t.id, row)).collect();
        let rows = ids.iter().map(|id| row_of.get(id).copied().ok_or(ModelError::NoTask(*id))).collect::<Result<Vec<usize>, _>>()?;
        let (Some(first), Some(last)) = (rows.iter().min().copied(), rows.iter().max().copied()) else {
            return Err(ModelError::Invalid("select the tasks to put under a summary".into()));
        };
        let outline = Outline::of(self);
        let level = outline.level(first);
        if (first..=last).any(|row| outline.level(row) < level) {
            return Err(ModelError::Invalid("the tasks to put under a summary are under different ones now".into()));
        }
        let under: Vec<TaskId> = self
            .tasks
            .iter()
            .enumerate()
            .take(last.saturating_add(1))
            .skip(first)
            .filter(|(row, _)| outline.level(*row) == level)
            .map(|(_, t)| t.id)
            .collect();
        // Not a link of the chain its subtasks are in.
        let (autolink, next_id) = (std::mem::take(&mut self.options.autolink), self.next_id);
        let made = under.first().copied().ok_or(ModelError::Invalid("select tasks first".into())).and_then(|above| {
            let day = self.days_to_minutes(1)?;
            let id = self.insert_task(Some(above), name, day)?;
            if let Err(e) = self.indent(&under) {
                self.tasks.retain(|t| t.id != id);
                self.next_id = next_id;
                return Err(e);
            }
            Ok(id)
        });
        self.options.autolink = autolink;
        made
    }

    /// The siblings above and below the rows `first` to `last`, themselves siblings, when the one
    /// below follows the one above by a Finish-to-Start link.
    fn chain_around(&self, outline: &Outline, first: usize, last: usize) -> Option<(TaskId, usize)> {
        let level = outline.level(first);
        let above = (0..first).rev().find(|r| outline.level(*r) <= level).filter(|r| outline.level(*r) == level)?;
        let below = outline.subtree_end(last);
        let next = self.tasks.get(below).filter(|_| outline.level(below) == level)?;
        let above = self.tasks.get(above)?.id;
        next.preds.iter().any(|l| l.pred == above && l.kind == LinkKind::FS).then_some((above, below))
    }

    /// Autolink: the sibling rows `first` to `last` go into the chain they were put in the middle of.
    fn join_chain(&mut self, first: usize, last: usize) {
        let Some((above, below)) = self.chain_around(&Outline::of(self), first, last) else { return };
        let Some(end) = self.tasks.get(last).map(|t| t.id) else { return };
        if let Some(t) = self.tasks.get_mut(below) {
            t.preds.retain(|l| l.pred != end);
            t.preds.iter_mut().filter(|l| l.pred == above).for_each(|l| l.pred = end);
        }
        if let Some(t) = self.tasks.get_mut(first).filter(|t| t.preds.iter().all(|l| l.pred != above)) {
            t.preds.push(Link { pred: above, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
        }
    }

    /// Autolink: each run of `leaving` siblings comes out of its Finish-to-Start chain, and the
    /// task above the run is linked to the one below it.
    fn leave_chains(&mut self, outline: &Outline, leaving: &[bool]) {
        let leaves = |r: usize| leaving.get(r).copied().unwrap_or(false);
        let mut first = 0;
        while first < self.tasks.len() {
            if !leaves(first) {
                first += 1;
                continue;
            }
            let level = outline.level(first);
            let (mut last, mut below) = (first, outline.subtree_end(first));
            while leaves(below) && outline.level(below) == level {
                (last, below) = (below, outline.subtree_end(below));
            }
            let above = (0..first).rev().find(|r| outline.level(*r) <= level).filter(|r| outline.level(*r) == level);
            let id = |r: usize| self.tasks.get(r).map(|t| t.id);
            let follows =
                |r: usize, pred: TaskId| self.tasks.get(r).is_some_and(|t| t.preds.iter().any(|l| l.pred == pred && l.kind == LinkKind::FS));
            if let (Some(above), Some(end)) = (above.and_then(id), id(last))
                && outline.levels.get(below) == Some(&level)
                && follows(first, above)
                && follows(below, end)
            {
                if let Some(t) = self.tasks.get_mut(first) {
                    t.preds.retain(|l| l.pred != above);
                }
                if let Some(t) = self.tasks.get_mut(below) {
                    if t.preds.iter().any(|l| l.pred == above) {
                        t.preds.retain(|l| l.pred != end);
                    } else {
                        t.preds.iter_mut().filter(|l| l.pred == end).for_each(|l| l.pred = above);
                    }
                }
            }
            first = below;
        }
    }

    /// Moves the tasks, each with its subtasks, above `to` (to the end if `None`), keeping their
    /// order. Each moved task takes the outline level of the row it goes above (the top level at
    /// the end) and its subtasks keep their depth under it, so no row that stays put becomes a
    /// summary. All or nothing.
    pub fn move_tasks(&mut self, ids: &[TaskId], to: Option<TaskId>) -> Result<(), ModelError> {
        if self.options.autolink {
            let old = self.tasks.clone();
            let outline = Outline::of(self);
            let moving = self.subtree_rows(&outline, ids)?;
            let count = moving.iter().filter(|m| **m).count();
            self.leave_chains(&outline, &moving);
            let moved = self.shift_tasks(ids, to);
            // The moved rows, together now: above `to`, or last.
            let end = to.and_then(|t| self.row_index(t).ok()).unwrap_or(self.tasks.len());
            if let (Ok(()), Some(first), Some(before)) = (&moved, end.checked_sub(count), end.checked_sub(1)) {
                let outline = Outline::of(self);
                let level = outline.level(first);
                let last = (first..=before).rev().find(|r| outline.level(*r) == level).unwrap_or(first);
                self.join_chain(first, last);
            }
            if moved.is_ok() && schedule::order(self).is_ok() {
                return Ok(());
            }
            // Its other links would make a loop of the chain: moved with its links as they are.
            self.tasks = old;
        }
        self.shift_tasks(ids, to)
    }

    fn shift_tasks(&mut self, ids: &[TaskId], to: Option<TaskId>) -> Result<(), ModelError> {
        let outline = Outline::of(self);
        let moving = self.subtree_rows(&outline, ids)?;
        if !moving.contains(&true) {
            return Ok(());
        }
        let target = match to {
            Some(t) => {
                let row = self.row_index(t)?;
                if moving.get(row).copied().unwrap_or(false) {
                    let name = self.tasks.get(row).map_or_else(String::new, |t| t.name.clone());
                    return Err(ModelError::Invalid(format!("a task can't move above itself or one of its own subtasks ({name})")));
                }
                Some((t, outline.level(row)))
            }
            None => None,
        };
        let old = self.tasks.clone();
        let goal = i64::from(target.map_or(1, |(_, l)| l));
        let (mut block, mut rest): (Vec<Task>, Vec<Task>) = (Vec::new(), Vec::new());
        // Each moved subtree's top row goes to `goal`; its subtasks keep their depth under it.
        let (mut subtree_end, mut shift) = (0, 0i64);
        for (row, ((mut t, &level), &m)) in std::mem::take(&mut self.tasks).into_iter().zip(&outline.levels).zip(&moving).enumerate() {
            if !m {
                t.outline_level = level;
                rest.push(t);
                continue;
            }
            if row >= subtree_end {
                subtree_end = outline.subtree_end(row);
                shift = goal - i64::from(level);
            }
            let shifted = i64::from(level).saturating_add(shift).clamp(1, i64::from(MAX_OUTLINE_LEVEL));
            t.outline_level = u32::try_from(shifted).unwrap_or(1);
            block.push(t);
        }
        let at = target.and_then(|(t, _)| rest.iter().position(|r| r.id == t)).unwrap_or(rest.len());
        rest.splice(at..at, block);
        self.tasks = rest;
        self.normalize_outline();
        // Moved rows can land under a summary they're linked with: a loop through the outline.
        if schedule::order(self).is_err() {
            self.tasks = old;
            return Err(ModelError::Invalid(CIRCULAR_OUTLINE.into()));
        }
        Ok(())
    }

    /// Deletes the tasks, each with its subtasks, and every link to them. All or nothing. The rows
    /// left keep their levels and their summaries: a deleted row's subtasks go with it, so no row
    /// below it gains a new summary (and with it a loop through the outline).
    pub fn delete_tasks(&mut self, ids: &[TaskId]) -> Result<(), ModelError> {
        let outline = Outline::of(self);
        let doomed = self.subtree_rows(&outline, ids)?;
        if !doomed.contains(&true) {
            return Ok(());
        }
        if self.options.autolink {
            self.leave_chains(&outline, &doomed);
        }
        let gone: BTreeSet<TaskId> = self.tasks.iter().zip(&doomed).filter(|(_, d)| **d).map(|(t, _)| t.id).collect();
        self.tasks.retain(|t| !gone.contains(&t.id));
        self.assignments.retain(|a| !gone.contains(&a.task));
        for t in &mut self.tasks {
            t.preds.retain(|l| !gone.contains(&l.pred));
        }
        self.normalize_outline();
        Ok(())
    }

    /// A new task with the next Unique ID. Unique IDs only count up, so a deleted one never returns.
    pub(crate) fn new_task(&mut self, name: String, duration: i64, outline_level: u32) -> Result<Task, ModelError> {
        if self.tasks.len() >= MAX_TASKS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_TASKS} tasks")));
        }
        let duration = check_minutes(duration)?;
        let id = TaskId(self.next_id.max(1));
        self.next_id = id.0.checked_add(1).ok_or_else(|| ModelError::Invalid("out of task ids".into()))?;
        Ok(Task {
            id,
            name,
            duration,
            duration_unit: self.options.duration_unit,
            preds: crate::Shared::default(),
            constraint: if self.finish.is_some() { Constraint::AsLateAsPossible } else { Constraint::Asap },
            outline_level,
            deadline: None,
            fixed_cost: 0,
            task_type: self.options.task_type,
            effort_driven: self.options.effort_driven || self.options.task_type == TaskType::FixedWork,
            priority: crate::DEFAULT_PRIORITY,
            leveling_delay: 0,
            leveling_elapsed: false,
            milestone: None,
            actual_start: None,
            actual_finish: None,
            actual_duration: 0,
            baselines: crate::Shared::default(),
            calendar: None,
            ignore_resource_calendar: false,
            estimated: self.options.estimated,
            inactive: false,
            manual: self.options.manual.then(crate::Manual::default),
            splits: Vec::new(),
            details: crate::Details {
                fixed_cost_accrual: self.options.fixed_cost_accrual,
                earned_by: crate::EarnedBy { physical: self.options.earned_physical, percent: 0 },
                ..crate::Details::default()
            },
            chain: Default::default(),
        })
    }

    /// The 0-based row of a task.
    pub(crate) fn row_index(&self, id: TaskId) -> Result<usize, ModelError> {
        self.tasks.iter().position(|t| t.id == id).ok_or(ModelError::NoTask(id))
    }

    /// Marks the rows of each named task and its subtasks. Any unknown task refuses the lot.
    pub(crate) fn subtree_rows(&self, outline: &Outline, ids: &[TaskId]) -> Result<Vec<bool>, ModelError> {
        let mut marked = vec![false; self.tasks.len()];
        let row_of: std::collections::HashMap<TaskId, usize> = self.tasks.iter().enumerate().map(|(row, t)| (t.id, row)).collect();
        let rows = ids.iter().take(MAX_TASKS).map(|id| row_of.get(id).copied().ok_or(ModelError::NoTask(*id)));
        // Down the rows, each marked once, however many summaries it is under.
        let mut done = 0;
        for row in rows.collect::<Result<std::collections::BTreeSet<usize>, _>>()? {
            let end = outline.subtree_end(row);
            for m in marked.iter_mut().take(end).skip(row.max(done)) {
                *m = true;
            }
            done = done.max(end);
        }
        Ok(marked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, parse_preds};

    fn project(levels: &[u32]) -> (Project, Vec<TaskId>) {
        let mut p = Project::new("t", Date::from_ymd(2026, 1, 5).unwrap());
        let ids = levels
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let id = p.add_task(format!("T{}", i + 1), 1).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
                id
            })
            .collect();
        (p, ids)
    }

    fn rows(p: &Project) -> Vec<(u32, u32)> {
        p.tasks.iter().map(|t| (t.id.0, t.outline_level)).collect()
    }

    #[test]
    fn a_new_summary_takes_the_tasks_chosen_and_those_between() {
        let (mut p, ids) = project(&[1, 1, 2, 1, 1]);
        p.task_mut(ids[3]).unwrap().preds = parse_preds("1", &p.options).unwrap().into();
        // Tasks 2 (with 3 under it) and 4.
        let s = p.insert_summary(&[ids[3], ids[1]], "Phase").unwrap();
        assert_eq!(rows(&p), [(1, 1), (s.0, 1), (2, 2), (3, 3), (4, 2), (5, 1)]);
        assert_eq!(p.task(ids[3]).unwrap().preds.len(), 1);
        assert!(p.task(s).unwrap().preds.is_empty());
        // One under another summary than the other: refused, as nothing chosen is.
        assert!(p.insert_summary(&[ids[2], ids[4]], "No").is_err());
        assert!(p.insert_summary(&[], "No").is_err());
        // Nor one that can't go a level deeper, and it leaves nothing behind.
        let levels: Vec<u32> = (1..=crate::MAX_OUTLINE_LEVEL).collect();
        let (mut p, ids) = project(&levels);
        let before = p.clone();
        assert!(p.insert_summary(&ids[ids.len() - 1..], "No").is_err());
        assert!(p == before);
    }

    #[test]
    fn autolink_keeps_a_chain_joined_up() {
        let (mut p, ids) = project(&[1, 1, 1, 1]);
        for (row, w) in ids.windows(2).enumerate() {
            let text = format!("{}{}", row + 1, if row == 1 { "FS+2d" } else { "" });
            p.task_mut(w[1]).unwrap().preds = p.parse_preds_rows(&text).unwrap().into();
        }
        let preds = |p: &Project| p.tasks.iter().map(|t| p.preds_text_rows(&t.preds)).collect::<Vec<_>>();
        let plain = p.clone();
        p.insert_task(Some(ids[1]), "New", 1).unwrap();
        assert_eq!(preds(&p), ["", "", "1", "3FS+2", "4"], "off: the chain is left as it was");
        let mut p = plain.clone();
        p.options.autolink = true;
        let new = p.insert_task(Some(ids[2]), "New", 1).unwrap();
        assert_eq!(preds(&p), ["", "1", "2", "3FS+2", "4"]);
        // Out of the chain, two at once and one alone.
        p.delete_tasks(&[ids[1], new]).unwrap();
        assert_eq!(preds(&p), ["", "1FS+2", "2"]);
        // Moved with its links: out of the one place, into the other.
        let mut p = plain.clone();
        p.options.autolink = true;
        p.move_tasks(&[ids[1]], Some(ids[3])).unwrap();
        assert_eq!(p.tasks.iter().map(|t| t.id).collect::<Vec<_>>(), [ids[0], ids[2], ids[1], ids[3]]);
        assert_eq!(preds(&p), ["", "1FS+2", "2", "3"]);
        // At an end there is no chain to join.
        p.move_tasks(&[ids[2]], None).unwrap();
        assert_eq!(preds(&p), ["", "1", "2", ""]);
        p.insert_task(None, "Last", 1).unwrap();
        assert_eq!(preds(&p).last().unwrap(), "");
        // A link that would make a loop of the chain: moved, with its links as they were.
        let mut p = plain;
        p.options.autolink = true;
        let late = p.add_task("Late", 1).unwrap();
        p.task_mut(late).unwrap().preds = p.parse_preds_rows("4").unwrap().into();
        p.move_tasks(&[late], Some(ids[1])).unwrap();
        assert_eq!(preds(&p), ["", "5", "1", "3FS+2", "4"]);
    }

    #[test]
    fn a_move_that_links_a_summary_to_its_own_subtask_is_refused() {
        // T3 follows T1; moving it above T2 would make it T1's subtask.
        let (mut p, ids) = project(&[1, 2, 1]);
        p.set_preds(ids[2], parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        let before = p.clone();
        assert_eq!(p.move_tasks(&[ids[2]], Some(ids[1])).unwrap_err().to_string(), CIRCULAR_OUTLINE);
        assert_eq!(p, before);
    }

    #[test]
    fn tasks_picked_at_different_levels_each_land_at_the_target_level() {
        // T1 (top level) and T4 (a subtask of T3), moved to the end together: both land at the
        // top level, so T1 doesn't become T4's summary.
        let (mut p, ids) = project(&[1, 1, 1, 2]);
        p.move_tasks(&[ids[0], ids[3]], None).unwrap();
        assert_eq!(rows(&p), [(2, 1), (3, 1), (1, 1), (4, 1)]);
        assert!(!p.is_summary(ids[0]));
    }

    #[test]
    fn insert_and_move_keep_the_outline_rule() {
        let (mut p, ids) = project(&[1, 2, 3, 1]);
        let n = p.insert_task(Some(ids[2]), "x", 1).unwrap();
        assert_eq!(rows(&p), [(1, 1), (2, 2), (5, 3), (3, 3), (4, 1)]);
        // A deep subtree moved to the top keeps its shape.
        p.move_tasks(&[ids[1]], Some(ids[0])).unwrap();
        assert_eq!(rows(&p), [(2, 1), (5, 2), (3, 2), (1, 1), (4, 1)]);
        p.move_tasks(&[n], None).unwrap();
        assert_eq!(rows(&p), [(2, 1), (3, 2), (1, 1), (4, 1), (5, 1)]);
        assert!(p.insert_task(Some(TaskId(42)), "y", 1).is_err());
        assert!(p.insert_task(None, "y", -1).is_err());
        assert_eq!(p.next_id, 6, "a refused insert spends no Unique ID");
    }

    proptest::proptest! {
        #[test]
        fn row_edits_never_panic_and_keep_the_rule(
            stored in proptest::collection::vec(0u32..5, 0..10),
            edits in proptest::collection::vec((0u8..3, proptest::collection::vec(0u32..12, 0..3), proptest::option::of(0u32..12)), 0..8),
        ) {
            let (mut p, _) = project(&stored);
            p.normalize_outline();
            for (kind, ids, to) in edits {
                let ids: Vec<TaskId> = ids.into_iter().map(TaskId).collect();
                let to = to.map(TaskId);
                let before = p.clone();
                let r = match kind {
                    0 => p.insert_task(to, "n", 1).map(|_| ()),
                    1 => p.move_tasks(&ids, to),
                    _ => p.delete_tasks(&ids),
                };
                if r.is_err() {
                    proptest::prop_assert_eq!(&p, &before);
                }
                // No row becomes a summary it wasn't: moved tasks land at the level of the row below them.
                let summaries = |p: &Project| -> BTreeSet<TaskId> {
                    let o = Outline::of(p);
                    p.tasks.iter().enumerate().filter(|(row, _)| o.is_summary(*row)).map(|(_, t)| t.id).collect()
                };
                proptest::prop_assert!(summaries(&p).is_subset(&summaries(&before)));
                let now: Vec<u32> = p.tasks.iter().map(|t| t.outline_level).collect();
                proptest::prop_assert_eq!(&Outline::of(&p).levels, &now);
                let mut seen: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
                seen.sort();
                seen.dedup();
                proptest::prop_assert_eq!(seen.len(), p.tasks.len());
            }
        }
    }
}
