//! Which row each task is, by Unique ID: asked for every link and assignment, many times over.

use std::collections::HashMap;

use crate::{Task, TaskId};

/// The last row with each Unique ID. IDs mostly run on from 1, so it is a list by ID; a file may
/// have any, so one with IDs far above its number of tasks is hashed instead.
pub(crate) struct RowOf {
    /// `u32::MAX` for no row.
    listed: Vec<u32>,
    hashed: HashMap<TaskId, usize>,
}

impl RowOf {
    pub fn new(tasks: &[Task]) -> RowOf {
        let most = tasks.iter().map(|t| t.id.0).max().and_then(|id| usize::try_from(id).ok()).unwrap_or(0);
        if most > tasks.len().saturating_mul(8).saturating_add(1_024) {
            return RowOf { listed: Vec::new(), hashed: tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect() };
        }
        let mut listed = vec![u32::MAX; most + 1];
        for (t, i) in tasks.iter().zip(0u32..) {
            if let Some(at) = usize::try_from(t.id.0).ok().and_then(|id| listed.get_mut(id)) {
                *at = i;
            }
        }
        RowOf { listed, hashed: HashMap::new() }
    }

    pub fn get(&self, id: TaskId) -> Option<usize> {
        if self.listed.is_empty() {
            return self.hashed.get(&id).copied();
        }
        let row = usize::try_from(id.0).ok().and_then(|id| self.listed.get(id))?;
        (*row != u32::MAX).then_some(*row).and_then(|row| usize::try_from(row).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_last_row_with_an_id_however_high_ids_go() {
        let mut p = crate::Project::new("Fit-out", "2026-01-05".parse().unwrap());
        p.add_task("Wire", 480).unwrap();
        let task = |id| Task { id: TaskId(id), ..p.tasks[0].clone() };
        for ids in [vec![], vec![0], vec![3, 1, 2, 1], vec![1, u32::MAX, 7], vec![u32::MAX]] {
            let tasks: Vec<Task> = ids.iter().map(|id| task(*id)).collect();
            let rows = RowOf::new(&tasks);
            for id in ids.iter().copied().chain([0, 5, u32::MAX - 1, u32::MAX]) {
                assert_eq!(rows.get(TaskId(id)), ids.iter().rposition(|x| *x == id), "{id} of {ids:?}");
            }
        }
    }
}
