//! Two versions of a plan side by side, as Microsoft Project's Compare Projects: the tasks added,
//! removed and changed, and what changed about each.

use std::collections::{HashMap, HashSet};

use crate::{Column, Project, RowField, Schedule, SheetText, Task, TaskId};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Added,
    Removed,
    Changed,
}

impl Change {
    pub fn name(self) -> &'static str {
        match self {
            Change::Added => "Added",
            Change::Removed => "Removed",
            Change::Changed => "Changed",
        }
    }
}

/// A task that isn't the same in both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    pub change: Change,
    /// Its row (from 1) and name: the later plan's, or a removed task's in the earlier.
    pub row: usize,
    pub name: String,
    /// Each field that changed, with what it was and what it is.
    pub fields: Vec<(&'static str, String, String)>,
}

/// Which task of `new` each of `old`'s is: the same Unique ID and name, else the same name, else
/// the same Unique ID.
fn pairs(old: &Project, new: &Project) -> HashMap<TaskId, TaskId> {
    let mut out = HashMap::new();
    let mut taken = HashSet::new();
    let names: HashMap<TaskId, &str> = new.tasks.iter().map(|t| (t.id, t.name.as_str())).collect();
    let mut pair = |out: &mut HashMap<TaskId, TaskId>, a: TaskId, b: TaskId| {
        if taken.insert(b) {
            out.insert(a, b);
        }
    };
    for t in old.tasks.iter().filter(|t| names.get(&t.id) == Some(&t.name.as_str())) {
        pair(&mut out, t.id, t.id);
    }
    let matched: HashSet<TaskId> = out.values().copied().collect();
    let mut by_name: HashMap<&str, Vec<TaskId>> = HashMap::new();
    // Last first, so the first is the one taken off the end.
    for t in new.tasks.iter().rev().filter(|t| !matched.contains(&t.id)) {
        by_name.entry(&t.name).or_default().push(t.id);
    }
    for t in &old.tasks {
        if !out.contains_key(&t.id)
            && let Some(b) = by_name.get_mut(t.name.as_str()).and_then(Vec::pop)
        {
            pair(&mut out, t.id, b);
        }
    }
    for t in &old.tasks {
        if !out.contains_key(&t.id) && names.contains_key(&t.id) {
            pair(&mut out, t.id, t.id);
        }
    }
    out
}

/// How `new` differs from `old`: `new`'s tasks in its order, then the ones it no longer has.
pub fn compare(old: (&Project, Option<&Schedule>), new: (&Project, Option<&Schedule>)) -> Vec<Difference> {
    // Units labelled otherwise are no difference.
    let mut was = std::borrow::Cow::Borrowed(old.0);
    if was.options.labels != new.0.options.labels {
        was.to_mut().options.labels = new.0.options.labels;
    }
    let old = (was.as_ref(), old.1);
    let same = pairs(old.0, new.0);
    let back: HashMap<TaskId, usize> = old.0.tasks.iter().enumerate().filter_map(|(i, t)| Some((*same.get(&t.id)?, i))).collect();
    let (a, b) = (SheetText::new(old.0, old.1), SheetText::new(new.0, new.1));
    // Links by the task they are to: a row put in above renumbers the text of all of them.
    let links = |t: &Task, map: &dyn Fn(TaskId) -> Option<TaskId>| {
        let mut l: Vec<_> = t.preds.iter().map(|l| (map(l.pred).map(|id| id.0), format!("{:?}", l.kind), l.lag)).collect();
        l.sort();
        l
    };
    let mut out = Vec::new();
    for (row, t) in new.0.tasks.iter().enumerate() {
        let mut d = Difference { change: Change::Added, row: row.saturating_add(1), name: t.name.clone(), fields: Vec::new() };
        if let Some((was_row, was)) = back.get(&t.id).and_then(|i| Some((*i, old.0.tasks.get(*i)?))) {
            d.change = Change::Changed;
            let mut field = |name, x: String, y: String| {
                if x != y {
                    d.fields.push((name, x, y));
                }
            };
            field("Task Name", was.name.clone(), t.name.clone());
            field("Outline Level", a.level(was_row).to_string(), b.level(row).to_string());
            for c in [Column::Duration, Column::Start, Column::Finish, Column::Work, Column::Cost, Column::ResourceNames, Column::Deadline] {
                field(c.name(), a.cell(was_row, c), b.cell(row, c));
            }
            field("% Complete", a.row_text(was_row, RowField::PercentComplete), b.row_text(row, RowField::PercentComplete));
            if links(was, &|id| same.get(&id).copied()) != links(t, &Some) {
                d.fields.push((Column::Predecessors.name(), a.cell(was_row, Column::Predecessors), b.cell(row, Column::Predecessors)));
            }
            if d.fields.is_empty() {
                continue;
            }
        }
        out.push(d);
    }
    for (row, t) in old.0.tasks.iter().enumerate().filter(|(_, t)| !same.contains_key(&t.id)) {
        out.push(Difference { change: Change::Removed, row: row.saturating_add(1), name: t.name.clone(), fields: Vec::new() });
    }
    out
}

/// The differences as text, a line each.
pub fn compare_text(list: &[Difference]) -> String {
    let mut out = String::new();
    for d in list {
        out.push_str(&format!("{} {} {}\n", d.change.name(), d.row, d.name));
        for (field, was, is) in &d.fields {
            out.push_str(&format!("  {field}: {} -> {}\n", if was.is_empty() { "(none)" } else { was }, if is.is_empty() { "(none)" } else { is }));
        }
    }
    if list.is_empty() {
        out.push_str("No differences\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, Link, LinkKind, schedule};

    #[test]
    fn tasks_are_matched_and_only_real_changes_listed() {
        let mut old = Project::new("t", "2026-01-05".parse().unwrap());
        let t: Vec<TaskId> = ["Dig", "Pour", "Cure", "Paint"].iter().map(|n| old.add_task(*n, 480).unwrap()).collect();
        let link = |pred| Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days };
        old.set_preds(t[1], vec![link(t[0])]).unwrap();
        old.set_preds(t[2], vec![link(t[1])]).unwrap();
        let s = schedule(&old).unwrap();
        assert!(compare((&old, Some(&s)), (&old, Some(&s))).is_empty());

        let mut new = old.clone();
        // A row above renumbers every link's text, but changes none of them.
        new.insert_task(Some(t[0]), "Survey", 480).unwrap();
        new.task_mut(t[3]).unwrap().name = "Varnish".into();
        new.delete_tasks(&[t[0]]).unwrap();
        new.set_duration(t[2], 960, DurationUnit::Days).unwrap();
        let list = compare((&old, Some(&s)), (&new, Some(&schedule(&new).unwrap())));
        let text = compare_text(&list);
        assert_eq!(
            text,
            "Added 1 Survey\nChanged 2 Pour\n  Start: 2026-01-06 -> 2026-01-05\n  Finish: 2026-01-06 -> 2026-01-05\n  Predecessors: 1 -> (none)\n\
             Changed 3 Cure\n  Duration: 1d -> 2d\n  Start: 2026-01-07 -> 2026-01-06\nChanged 4 Varnish\n  Task Name: Paint -> Varnish\nRemoved 1 Dig\n"
        );
    }

    #[test]
    fn a_plan_with_other_unique_ids_is_matched_by_name() {
        let mut old = Project::new("t", "2026-01-05".parse().unwrap());
        let mut new = old.clone();
        for n in ["A", "B", "B"] {
            old.add_task(n, 480).unwrap();
        }
        for n in ["B", "A", "B"] {
            new.add_task(n, 480).unwrap();
        }
        assert!(compare((&old, None), (&new, None)).is_empty());
    }
}
