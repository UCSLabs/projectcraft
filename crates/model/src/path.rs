//! A task's path, as Microsoft Project's Task Path: every task before it and after it through the
//! links, and of those the ones that decide when it starts, or start when they do because of it.

use std::collections::{BTreeSet, HashMap};

use crate::{Driver, Link, LinkKind, Outline, Project, Schedule, TaskId};

/// The tasks a task's links lead to, the task itself in none.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TaskPath {
    pub predecessors: BTreeSet<TaskId>,
    /// Those of them that set when it starts, directly or through others.
    pub driving: BTreeSet<TaskId>,
    pub successors: BTreeSet<TaskId>,
    /// Those of them whose start it sets, directly or through others.
    pub driven: BTreeSet<TaskId>,
}

/// Which parts of a path are shown, in the order of [`TaskPath::PARTS`].
pub type PathParts = [bool; 4];

impl TaskPath {
    pub const PARTS: [&'static str; 4] = ["Predecessors", "Driving Predecessors", "Successors", "Driven Successors"];

    /// The part `id` is coloured as when `shown` are: one that sets a start before one only linked.
    pub fn part(&self, shown: PathParts, id: TaskId) -> Option<usize> {
        let [before, driving, after, driven] = shown;
        match () {
            () if driving && self.driving.contains(&id) => Some(1),
            () if driven && self.driven.contains(&id) => Some(3),
            () if before && self.predecessors.contains(&id) => Some(0),
            () if after && self.successors.contains(&id) => Some(2),
            () => None,
        }
    }
}

/// Where a link holds a row or leaves it. A summary's hold is on its subtasks, and its start and
/// finish are theirs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Held = 0,
    Start = 1,
    Finish = 2,
}

/// The steps between the rows' ends, by node: to which, and whether it decides the date there.
struct Steps {
    on: Vec<Vec<(usize, bool)>>,
    back: Vec<Vec<(usize, bool)>>,
}

fn node(row: usize, end: End) -> usize {
    row.saturating_mul(3).saturating_add(end as usize)
}

impl Steps {
    fn of(p: &Project, s: &Schedule) -> Steps {
        let n = p.tasks.len().saturating_mul(3);
        let mut out = Steps { on: vec![Vec::new(); n], back: vec![Vec::new(); n] };
        let rows: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let kids = Outline::of(p).children();
        for (row, t) in p.tasks.iter().enumerate() {
            let Some(d) = s.tasks.get(&t.id) else { continue };
            let kids = kids.get(row).map_or(&[][..], Vec::as_slice);
            if kids.is_empty() {
                out.add(node(row, End::Held), node(row, End::Start), true);
                out.add(node(row, End::Held), node(row, End::Finish), true);
            }
            for k in kids {
                let Some(kid) = p.tasks.get(*k).and_then(|t| s.tasks.get(&t.id)) else { continue };
                out.add(node(row, End::Held), node(*k, End::Held), matches!(kid.driver, Driver::ParentSummary(_)));
                out.add(node(*k, End::Start), node(row, End::Start), kid.start_at == d.start_at);
                out.add(node(*k, End::Finish), node(row, End::Finish), kid.finish_at == d.finish_at);
            }
            // The date a link counts from.
            let from = |l: &Link| s.tasks.get(&l.pred).map(|d| if leaves(l) == End::Finish { d.finish_at } else { d.start_at });
            let driver = t.preds.iter().find(|l| d.driver == Driver::Link(l.pred));
            for l in &t.preds {
                // An inactive task holds no active one.
                let Some(pred) = rows.get(&l.pred).filter(|_| d.inactive || s.tasks.get(&l.pred).is_some_and(|d| !d.inactive)) else { continue };
                // The scheduler names the first of those that tie.
                // lean: a tie of links of different kinds or lags isn't seen.
                let ties =
                    driver.is_some_and(|x| l.pred == x.pred || ((l.kind, l.lag, l.lag_unit) == (x.kind, x.lag, x.lag_unit) && from(l) == from(x)));
                out.add(node(*pred, leaves(l)), node(row, End::Held), ties);
            }
        }
        out
    }

    fn add(&mut self, from: usize, to: usize, decides: bool) {
        if let (Some(a), Some(b)) = (self.on.get_mut(from), self.back.get_mut(to)) {
            a.push((to, decides));
            b.push((from, decides));
        }
    }
}

/// The end of its predecessor a link leaves from.
fn leaves(l: &Link) -> End {
    if matches!(l.kind, LinkKind::FS | LinkKind::FF) { End::Finish } else { End::Start }
}

/// The rows `steps` lead to from `from`, counting only the ends in `at`.
fn walk(steps: &[Vec<(usize, bool)>], from: Vec<usize>, deciding: bool, at: &[End]) -> BTreeSet<usize> {
    let mut seen = vec![false; steps.len()];
    let (mut todo, mut out) = (from, BTreeSet::new());
    while let Some(n) = todo.pop() {
        for (to, decides) in steps.get(n).into_iter().flatten() {
            let Some(seen) = seen.get_mut(*to).filter(|seen| !**seen && (*decides || !deciding)) else { continue };
            *seen = true;
            todo.push(*to);
            if at.iter().any(|end| to % 3 == *end as usize) {
                out.insert(to / 3);
            }
        }
    }
    out
}

impl Project {
    /// What comes before and after task `id` in `s`, this plan's schedule.
    pub fn task_path(&self, s: &Schedule, id: TaskId) -> TaskPath {
        let Some(row) = self.tasks.iter().position(|t| t.id == id) else { return TaskPath::default() };
        // Links go through inactive tasks, as the schedule has them.
        let view = self.through_inactive(&self.aside_rows());
        let steps = Steps::of(view.as_deref().unwrap_or(self), s);
        let ids = |rows: BTreeSet<usize>| rows.into_iter().filter(|r| *r != row).filter_map(|r| self.tasks.get(r)).map(|t| t.id).collect();
        let before = |deciding| ids(walk(&steps.back, vec![node(row, End::Held)], deciding, &[End::Start, End::Finish]));
        let after = |deciding| ids(walk(&steps.on, vec![node(row, End::Start), node(row, End::Finish)], deciding, &[End::Held]));
        TaskPath { predecessors: before(false), driving: before(true), successors: after(false), driven: after(true) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, schedule};

    /// Dig (2 days) and Order (1) both come before Build, a summary of Walls (3 days) and Doors (1);
    /// Paint follows Build. Dig, the longer, sets when the building starts, and Walls when Paint does.
    #[test]
    fn a_path_goes_through_links_and_summaries() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let mut add = |name: &str, days: i64| p.add_task(name, days * 480).unwrap();
        let (dig, order, build, walls, doors, paint) =
            (add("Dig", 2), add("Order", 1), add("Build", 1), add("Walls", 3), add("Doors", 1), add("Paint", 1));
        p.indent(&[walls, doors]).unwrap();
        let fs = |pred: TaskId| Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days };
        p.set_preds(build, vec![fs(order), fs(dig)]).unwrap();
        p.set_preds(paint, vec![fs(build)]).unwrap();
        let path = |p: &Project, id| p.task_path(&schedule(p).unwrap(), id);
        let set = |ids: &[TaskId]| ids.iter().copied().collect::<BTreeSet<_>>();

        let x = path(&p, paint);
        assert_eq!((x.predecessors, x.driving), (set(&[dig, order, build, walls, doors]), set(&[dig, build, walls])));
        assert!(x.successors.is_empty() && x.driven.is_empty());
        let x = path(&p, dig);
        assert_eq!((x.successors, x.driven), (set(&[build, walls, doors, paint]), set(&[build, walls, doors, paint])));
        let x = path(&p, order);
        assert_eq!((x.successors.len(), x.driven.len(), x.predecessors.len()), (4, 0, 0));
        // Doors is after both, but Paint doesn't wait for it.
        let x = path(&p, doors);
        assert_eq!((x.predecessors, x.driving), (set(&[dig, order]), set(&[dig])));
        assert_eq!((x.successors, x.driven), (set(&[paint]), set(&[])));

        // As long as Dig, Order drives too.
        p.set_duration(order, 960, DurationUnit::Days).unwrap();
        assert_eq!(path(&p, walls).driving, set(&[dig, order]));
        // A task held by hand is driven by nothing; an inactive one is on no path of an active one.
        p.set_active(&[dig], false).unwrap();
        assert_eq!(path(&p, walls).predecessors, set(&[order]));
        assert_eq!(path(&p, TaskId(99)), TaskPath::default());
    }
}
