//! The Microsoft Project XML export check: measured, not listed. The exported file is imported
//! again ([`crate::mspdi`]) and the project it gives is compared with the one exported, field by
//! field. A difference that a rule below explains is that rule's line; any other is a "Changed
//! on export" line naming the field and the tasks, never hidden: each one is a new rule or a bug.
//!
//! The rules, each a worked example in the tests:
//! - names lose spaces at their ends (the importer trims every name): Converted;
//! - a project without a name imports as "Imported project": Converted;
//! - an assignment's duration is worked out again from its work and units, and can be a minute
//!   off when its work was rounded to the minute: Converted;
//! - a material used at a rate (2 tons/day) is written as the quantity used over the task, as
//!   the schema has no field for a rate: Converted;
//! - a resource weekday with the project's own times reads back as following the project: same
//!   time, so no line;
//! - a Milestone mark that says what the duration does already reads back as unset (no line);
//!   a summary's mark is left out (MSPDI's flag on a summary isn't a mark): Dropped;
//! - the task sheet's columns and how units show ride on the tasks in ProjectCraft's own field:
//!   a plan without tasks drops them when not the defaults: Dropped;
//! - the date a baseline was saved is kept only while some task holds that baseline: Converted;
//! - the next free IDs are counters, not plan data: no line.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::model::{AssignmentWork, Columns, Options, Outline, Project, Units, assignment_work};
use crate::mspdi::{plural, rows_named};
use crate::{Format, Outcome, ReportLine};

/// The lines of what a Microsoft Project XML `text` of `p` loses or changes, measured by
/// importing it again.
pub(crate) fn check(p: &Project, text: &str) -> Vec<ReportLine> {
    check_as(Format::Mspdi, p, text.as_bytes())
}

/// The same of a Microsoft Project file, with the warning every one carries for now.
pub(crate) fn check_mpp(p: &Project, file: &[u8]) -> Vec<ReportLine> {
    let mut lines = vec![line(
        Outcome::Converted,
        "Microsoft Project file",
        "Project",
        "experimental: checked by reading it back, not yet by Microsoft Project; keep a Microsoft Project XML copy too",
    )];
    let mut p = std::borrow::Cow::Borrowed(p);
    let held = p.assignments.iter().filter(|a| !a.baselines.is_empty()).count();
    if held > 0 {
        lines.push(line(
            Outcome::Dropped,
            "Assignment baselines",
            &plural(held, "assignment"),
            "where a Microsoft Project file keeps their dates isn't known; the tasks' baselines are written",
        ));
        p.to_mut().assignments.iter_mut().for_each(|a| a.baselines.clear());
    }
    // The project's own row is one Project needs and ProjectCraft works out.
    let known = ["Project summary task", "Assignment baselines"];
    lines.extend(check_as(Format::Mpp, &p, file).into_iter().filter(|l| !known.contains(&l.feature.as_str())));
    lines
}

fn check_as(format: Format, p: &Project, file: &[u8]) -> Vec<ReportLine> {
    let back = match crate::import(format, file) {
        Ok(i) => i,
        Err(e) => return vec![line(Outcome::ChangedOnExport, "The whole file", "Project", &format!("the file doesn't import again: {e}"))],
    };
    // Our own file imports without a line; any it has says what it couldn't read back.
    let mut lines = back.report.lines;
    let mut b = back.project;
    rules(p, &mut b, &mut lines);
    compare(p, &b, &mut lines);
    lines
}

/// Brings `b` (the import) in line with `p` wherever a rule explains the difference, with the
/// rule's line.
fn rules(p: &Project, b: &mut Project, lines: &mut Vec<ReportLine>) {
    let trimmed: Vec<usize> = (0..p.tasks.len())
        .filter(|&r| match (p.tasks.get(r), b.tasks.get(r)) {
            (Some(t), Some(u)) => t.name != u.name && t.name.trim() == u.name,
            _ => false,
        })
        .collect();
    for &r in &trimmed {
        if let (Some(t), Some(u)) = (p.tasks.get(r), b.tasks.get_mut(r)) {
            u.name.clone_from(&t.name);
        }
    }
    if !trimmed.is_empty() {
        lines.push(line(Outcome::Converted, "Task names", &rows_named(&p.tasks, &trimmed), "spaces at the ends of a name are left out"));
    }
    if p.name != b.name && (p.name.trim() == b.name || (p.name.trim().is_empty() && b.name == "Imported project")) {
        lines.push(line(Outcome::Converted, "Project name", "Project", &format!("written as {:?}", b.name)));
        b.name.clone_from(&p.name);
    }
    let mut minute = 0;
    for (a, l) in b.assignments.iter_mut().zip(&p.assignments) {
        if a.units == l.units && a.work == l.work && a.duration != l.duration && a.duration.abs_diff(l.duration) <= 1 {
            a.duration = l.duration;
            minute += 1;
        }
    }
    if minute > 0 {
        lines.push(line(
            Outcome::Converted,
            "Assignment durations",
            &crate::mspdi::plural(minute, "assignment"),
            "worked out again from work and units, a minute from what the project held",
        ));
    }
    let mut rated = Vec::new();
    for (a, l) in b.assignments.iter_mut().zip(&p.assignments) {
        // The file holds the quantity used over the task: converted only when it is that whole
        // quantity, not one the import clipped.
        let over_task = p.task(l.task).ok().map(|t| assignment_work(l, t.duration, &p.options));
        if matches!(l.units, Units::Rate { .. })
            && matches!(a.units, Units::Fixed(q) if over_task == Some(AssignmentWork::Quantity(q)))
            && a.work == l.work
        {
            a.units = l.units;
            rated.extend(p.tasks.iter().position(|t| t.id == l.task));
        }
    }
    if !rated.is_empty() {
        rated.sort_unstable();
        rated.dedup();
        lines.push(line(Outcome::Converted, "Material rates", &rows_named(&p.tasks, &rated), "written as the quantity used over the task"));
    }
    for (r, l) in b.resources.iter_mut().zip(&p.resources) {
        for (i, (day, want)) in r.calendar.week.iter_mut().zip(&l.calendar.week).enumerate() {
            if day.is_none() && want.as_deref() == Some(p.calendar.weekday_times(i)) {
                day.clone_from(want);
            }
        }
    }
    let outline = Outline::of(p);
    let mut summaries = Vec::new();
    for (row, (u, t)) in b.tasks.iter_mut().zip(&p.tasks).enumerate() {
        if u.milestone.is_none() && t.milestone.is_some() {
            if outline.is_summary(row) {
                summaries.push(row);
            } else if t.milestone != Some(t.duration == 0) {
                continue;
            }
            u.milestone = t.milestone;
        }
    }
    if !summaries.is_empty() {
        lines.push(line(Outcome::Dropped, "Milestone mark", &rows_named(&p.tasks, &summaries), "a summary task has no Milestone mark in the file"));
    }
    // They ride on the tasks, in ProjectCraft's own field: a plan without tasks drops them.
    if p.tasks.is_empty() && b.columns != p.columns && b.columns == Columns::default() {
        lines.push(line(Outcome::Dropped, "Task sheet columns", "Project", "a plan without tasks has nowhere in the file for them"));
        b.columns = p.columns.clone();
    }
    if p.tasks.is_empty() && b.options.units_format != p.options.units_format && b.options.units_format == Options::default().units_format {
        lines.push(line(Outcome::Dropped, "Units format", "Project", "a plan without tasks has nowhere in the file for it"));
        b.options.units_format = p.options.units_format;
    }
    let mut held = p.baselines_saved.clone();
    held.retain(|slot, _| p.tasks.iter().any(|t| t.baselines.iter().any(|x| x.slot == *slot)));
    if b.baselines_saved != p.baselines_saved && b.baselines_saved == held {
        lines.push(line(Outcome::Converted, "Baseline saved dates", "Project", "the dates of baselines no task holds are left out"));
        b.baselines_saved.clone_from(&p.baselines_saved);
    }
    b.next_id = p.next_id;
    b.next_resource_id = p.next_resource_id;
}

/// A "Changed on export" line for each field still different, naming the tasks or resources.
fn compare(p: &Project, b: &Project, lines: &mut Vec<ReportLine>) {
    let (Ok(want), Ok(got)) = (serde_json::to_value(p), serde_json::to_value(b)) else {
        return lines.push(line(Outcome::ChangedOnExport, "The whole file", "Project", "the projects couldn't be compared"));
    };
    // Field → the rows (tasks, resources, assignments) it differs on; `None` for the project's own.
    let mut diffs: BTreeMap<String, Vec<Option<(&'static str, usize)>>> = BTreeMap::new();
    let (Value::Object(w), Value::Object(g)) = (&want, &got) else { return };
    for (key, wv) in w {
        let gv = g.get(key).unwrap_or(&Value::Null);
        match (key.as_str(), wv, gv) {
            (list @ ("tasks" | "resources" | "assignments"), Value::Array(wa), Value::Array(ga)) => {
                let kind: &'static str = match list {
                    "tasks" => "tasks",
                    "resources" => "resources",
                    _ => "assignments",
                };
                if wa.len() != ga.len() {
                    diffs.entry(format!("{kind} count")).or_default().push(None);
                }
                for (row, (a, c)) in wa.iter().zip(ga).enumerate() {
                    for field in fields_differing(a, c) {
                        diffs.entry(format!("{kind}.{field}")).or_default().push(Some((kind, row)));
                    }
                }
            }
            _ if wv != gv => diffs.entry(key.clone()).or_default().push(None),
            _ => {}
        }
    }
    for key in g.keys().filter(|k| !w.contains_key(*k)) {
        diffs.entry(key.clone()).or_default().push(None);
    }
    for (field, at) in diffs {
        let rows: Vec<usize> = at.iter().flatten().map(|&(_, r)| r).collect();
        let place = match at.iter().flatten().next() {
            Some(("tasks", _)) => rows_named(&p.tasks, &rows),
            Some((kind, _)) => crate::mspdi::plural(rows.len(), kind.trim_end_matches('s')),
            None => "Project".into(),
        };
        lines.push(line(Outcome::ChangedOnExport, &field, &place, "the file imports with a different value"));
    }
}

/// The keys of two objects whose values differ (a missing key is null).
fn fields_differing<'a>(a: &'a Value, b: &'a Value) -> Vec<&'a str> {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))).filter(|k| a.get(*k) != b.get(*k)).map(String::as_str).collect()
        }
        _ if a != b => vec!["(whole)"],
        _ => Vec::new(),
    }
}

fn line(outcome: Outcome, feature: &str, place: &str, why: &str) -> ReportLine {
    ReportLine { outcome, feature: feature.into(), place: place.into(), why: why.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Date, ResourceType};

    fn plan() -> Project {
        let mut p = Project::new("Shed", Date::from_ymd(2026, 3, 2).unwrap());
        p.add_task("Base", 480).unwrap();
        let walls = p.add_task("Walls", 960).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(walls, ann, None).unwrap();
        p
    }

    fn checked(p: &Project, mut b: Project) -> Vec<String> {
        let mut lines = Vec::new();
        rules(p, &mut b, &mut lines);
        compare(p, &b, &mut lines);
        lines.iter().map(|l| format!("{} | {} | {}", l.outcome.label(), l.feature, l.place)).collect()
    }

    #[test]
    fn an_assignment_a_minute_off_is_converted_and_two_minutes_is_not() {
        let p = plan();
        let mut b = p.clone();
        b.assignments[0].duration += 1;
        assert_eq!(checked(&p, b.clone()), ["Converted | Assignment durations | 1 assignment"]);
        b.assignments[0].duration += 1;
        assert_eq!(checked(&p, b), ["Changed on export | assignments.duration | 1 assignment"]);
    }

    #[test]
    fn a_material_rate_is_converted_to_its_quantity() {
        let mut p = plan();
        p.assignments[0].units = Units::Rate { quantity: 200, per: crate::model::DurationUnit::Days };
        let mut b = p.clone();
        b.assignments[0].units = Units::Fixed(400);
        assert_eq!(checked(&p, b.clone()), ["Converted | Material rates | ID 2 Walls"]);
        // A quantity the import clipped is a change, not the rate written another way.
        b.assignments[0].units = Units::Fixed(399);
        assert_eq!(checked(&p, b), ["Changed on export | assignments.units | 1 assignment"]);
    }

    #[test]
    fn an_unexplained_difference_names_the_field_and_the_tasks() {
        let p = plan();
        let mut b = p.clone();
        b.tasks[1].deadline = Date::from_ymd(2026, 4, 1);
        b.tasks[0].priority = 1;
        b.tasks[1].priority = 1;
        b.status_date = Date::from_ymd(2026, 3, 9);
        b.tasks.pop();
        assert_eq!(
            checked(&p, b),
            [
                "Changed on export | status_date | Project",
                "Changed on export | tasks count | Project",
                "Changed on export | tasks.priority | ID 1 Base"
            ]
        );
        assert!(Outcome::ChangedOnExport.is_loss());
    }
}
