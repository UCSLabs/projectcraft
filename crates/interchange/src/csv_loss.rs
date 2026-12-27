//! The CSV export check: what a CSV of these columns leaves out, as a fixed list, with a line only
//! for what this plan holds. A CSV is lossy by design: it holds a row a task of the columns
//! written, and the CSV import ([`crate::csv`]) reads back no more than those. Each line names
//! the tasks or resources that hold the feature (the first few, then "and n more").
//!
//! Never written to a CSV: constraints, the calendar, the options, the status date, resources no
//! task uses, resource details (rates, cost per use, max units, group, calendar), baselines other
//! than Baseline (and its dates only with the Baseline Start and Baseline Finish columns), and
//! assignments' baselines. The rest is lost when its column isn't written, or when the column
//! doesn't carry it exactly: the CSV is imported back and a written column counts only for the
//! tasks whose value comes back the same (Baseline Finish holds no time, a currency symbol the
//! import doesn't know makes amounts unreadable, Start is empty without a schedule).

use std::collections::{HashMap, HashSet};

use crate::model::{Calendar, Column, Options, Outline, Project, Resource, Task, TaskId, TaskType};
use crate::mspdi::{named_list, rows_named};
use crate::table::{SheetColumn, TrackingColumn};
use crate::{Outcome, ReportLine};

/// The lines of what a CSV of `columns` (after ID and Task Name) drops from `p`; `back` is that
/// CSV imported again (`None` when it can't be: then no written column counts).
pub(crate) fn losses(p: &Project, columns: &[SheetColumn], back: Option<&Project>) -> Vec<ReportLine> {
    let back = back.filter(|b| b.tasks.len() == p.tasks.len());
    let same = |r: usize, f: &dyn Fn(&Task) -> bool| back.and_then(|b| b.tasks.get(r)).is_some_and(f);
    let (here, there) = (Side::of(p), back.map(Side::of));
    let has = |c: Column| columns.contains(&SheetColumn::Entry(c));
    let has_t = |c: TrackingColumn| columns.contains(&SheetColumn::Tracking(c));
    let outline = Outline::of(p);
    let leaf = |row: usize| !outline.is_summary(row);
    let assigned: HashSet<_> = p.assignments.iter().map(|a| a.task).collect();
    // % Complete alone (the Summary table) brings progress back too, from the scheduled start.
    let progress = has_t(TrackingColumn::PercentComplete)
        || (has_t(TrackingColumn::ActualStart) && has_t(TrackingColumn::ActualFinish) && has_t(TrackingColumn::ActualDuration));
    let baseline = has_t(TrackingColumn::BaselineStart) && has_t(TrackingColumn::BaselineFinish);
    // Without a Duration column the import adds Actual and Remaining Duration.
    let durations = has(Column::Duration) || (has_t(TrackingColumn::ActualDuration) && has_t(TrackingColumn::RemainingDuration));
    let day = p.minutes_per_day();
    let o = p.options;

    type Holds<'a> = Box<dyn Fn(usize, &Task) -> bool + 'a>;
    let tasks: [(&str, bool, Holds, &str); 14] = [
        ("Durations", durations, Box::new(|r, t| leaf(r) && (durations || t.duration != day)), "no Duration column; the tasks import as 1 day"),
        ("Links", has(Column::Predecessors), Box::new(|_, t| !t.preds.is_empty()), "no Predecessors column; the tasks import unlinked"),
        (
            "Assignments",
            has(Column::ResourceNames),
            Box::new(|_, t| assigned.contains(&t.id)),
            "no Resource Names column; the tasks import with no resources",
        ),
        (
            "Constraints",
            false,
            Box::new(|_, t| !t.constraint.is_asap()),
            "a CSV export has no constraint columns; the tasks import As Soon As Possible",
        ),
        ("Deadlines", has(Column::Deadline), Box::new(|_, t| t.deadline.is_some()), "no Deadline column"),
        ("Fixed cost", has(Column::FixedCost), Box::new(|_, t| t.fixed_cost != 0), "no Fixed Cost column"),
        ("Task type", has(Column::Type), Box::new(|_, t| t.task_type != o.task_type), "no Type column; the tasks import as the default type"),
        (
            "Effort driven",
            has(Column::EffortDriven),
            Box::new(|_, t| t.effort_driven != (o.effort_driven || t.task_type == TaskType::FixedWork)),
            "no Effort Driven column; the tasks import with the default",
        ),
        (
            "Priority",
            has(Column::Priority),
            Box::new(|_, t| t.priority != crate::model::DEFAULT_PRIORITY),
            "no Priority column; the tasks import at 500",
        ),
        ("Leveling delay", has(Column::LevelingDelay), Box::new(|_, t| t.leveling_delay != 0), "no Leveling Delay column"),
        (
            "Progress",
            progress,
            Box::new(|r, t| leaf(r) && (t.actual_start.is_some() || t.actual_duration != 0)),
            "no progress columns, as the Tracking table has; the tasks import not started",
        ),
        ("Milestone mark", has_t(TrackingColumn::Milestone), Box::new(|_, t| t.milestone.is_some()), "no Milestone column"),
        (
            "Focused and safe durations",
            (has_t(TrackingColumn::Focused) || p.tasks.iter().all(|t| t.chain.focused.is_none()))
                && (has_t(TrackingColumn::Safe) || p.tasks.iter().all(|t| t.chain.safe.is_none())),
            Box::new(|_, t| t.chain.focused.is_some() || t.chain.safe.is_some()),
            "only the Critical Chain table holds them",
        ),
        (
            "Buffers",
            false,
            Box::new(|_, t| t.chain.buffer.is_some()),
            "a CSV doesn't say which tasks are the critical chain's buffers; they import as tasks",
        ),
    ];
    let mut lines = Vec::new();
    // What each written column carries, to compare with what comes back.
    let part: [fn(&Side, &Task) -> String; 14] = [
        |_, t| format!("{}{}", t.duration, t.estimated),
        |s, t| format!("{:?}", t.preds.iter().map(|l| (s.rows.get(&l.pred), l.kind, l.lag)).collect::<Vec<_>>()),
        |s, t| format!("{:?}", s.assigned.get(&t.id)),
        |_, _| String::new(),
        |_, t| format!("{:?}", t.deadline),
        |_, t| t.fixed_cost.to_string(),
        |_, t| format!("{:?}", t.task_type),
        |_, t| t.effort_driven.to_string(),
        |_, t| t.priority.to_string(),
        |_, t| t.leveling_delay.to_string(),
        |_, t| format!("{:?}", (t.actual_start, t.actual_finish, t.actual_duration)),
        |_, t| format!("{:?}", t.milestone),
        |_, t| format!("{:?}", (t.chain.focused, t.chain.safe)),
        |_, _| String::new(),
    ];
    let kept = |r: usize, part: fn(&Side, &Task) -> String, t: &Task| there.as_ref().is_some_and(|th| same(r, &|b| part(th, b) == part(&here, t)));
    let renamed: Vec<usize> = (0..p.tasks.len()).filter(|r| !same(*r, &|b| p.tasks.get(*r).is_some_and(|t| t.name == b.name))).collect();
    if !renamed.is_empty() {
        lines.push(line("Task names", &rows_named(&p.tasks, &renamed), "the CSV import reads them otherwise (a line break as a space)"));
    }
    for ((feature, carried, holds, why), part) in tasks.into_iter().zip(part) {
        let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(r, t)| holds(*r, t) && !(carried && kept(*r, part, t))).map(|(r, _)| r).collect();
        if !rows.is_empty() {
            let why = if carried { "the CSV doesn't carry it exactly: it imports otherwise" } else { why };
            lines.push(line(feature, &rows_named(&p.tasks, &rows), why));
        }
    }
    let rows: Vec<usize> = p
        .tasks
        .iter()
        .enumerate()
        .filter(|(r, t)| t.baselines.iter().any(|b| !(baseline && b.slot == 0 && same(*r, &|u| u.baselines.first() == Some(b)))))
        .map(|(r, _)| r)
        .collect();
    if !rows.is_empty() {
        let why = if baseline {
            "a CSV holds Baseline only, its dates without times; Baseline 1 to 10 are left out"
        } else {
            "only the Variance table holds Baseline"
        };
        lines.push(line("Baselines", &rows_named(&p.tasks, &rows), why));
    }
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| t.calendar.is_some()).map(|(r, _)| r).collect();
    if !rows.is_empty() {
        lines.push(line("Task calendar", &rows_named(&p.tasks, &rows), "a CSV has no calendars; the tasks import on the project's"));
    }
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| t.manual.is_some()).map(|(r, _)| r).collect();
    if !rows.is_empty() {
        lines.push(line(
            "Manually scheduled tasks",
            &rows_named(&p.tasks, &rows),
            "an import doesn't read Task Mode; they import as automatically scheduled",
        ));
    }
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| !t.splits.is_empty()).map(|(r, _)| r).collect();
    if !rows.is_empty() {
        lines.push(line("Split tasks", &rows_named(&p.tasks, &rows), "a CSV has no column for it; they import without the breaks"));
    }
    let rows: Vec<usize> = p.inactive_rows().iter().enumerate().filter(|(_, off)| **off).map(|(r, _)| r).collect();
    if !rows.is_empty() {
        lines.push(line("Inactive tasks", &rows_named(&p.tasks, &rows), "a CSV has no column for it; they import as active tasks"));
    }
    let rows: Vec<usize> = p
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| !crate::model::Details { custom: Default::default(), ..t.details.clone() }.is_empty())
        .map(|(r, _)| r)
        .collect();
    if !rows.is_empty() {
        lines.push(line("Notes, hyperlinks, WBS codes and other details", &rows_named(&p.tasks, &rows), "a CSV import reads no columns for them"));
    }
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| !t.details.custom.is_empty()).map(|(r, _)| r).collect();
    if !rows.is_empty() {
        lines.push(line(
            "Custom fields",
            &rows_named(&p.tasks, &rows),
            "those shown as columns are written, but an import of the CSV doesn't read them",
        ));
    }
    if p.resources.iter().any(|r| !r.details.custom.is_empty()) || !p.task_fields.is_empty() || !p.resource_fields.is_empty() {
        lines.push(line("Resource custom fields, field names and lookup tables", "Project", "a CSV has a row a task, none for these"));
    }
    if p.assignments.iter().any(|a| {
        !a.is_even() || a.rate_table > 0 || a.offset() > 0 || a.overtime > 0 || !a.notes.is_empty() || !a.hyperlink.is_empty() || !a.custom.is_empty()
    }) {
        let why =
            "work contours, cost rate tables, delays, overtime, notes, hyperlinks and custom fields: a CSV has a row a task, none for assignments";
        lines.push(line("Assignment details", "Project", why));
    }
    if p.assignments.iter().any(|a| !a.baselines.is_empty()) {
        lines.push(line("Assignment baselines", "Project", "a CSV has a row a task, none for assignments"));
    }
    if !p.properties.is_empty() {
        lines.push(line("Project properties", "Project", "a CSV has no project fields"));
    }
    if !p.reports.is_empty() {
        lines.push(line("Your own reports", "Project", "a CSV has no reports"));
    }
    if !p.progress_records.is_empty() {
        lines.push(line("Progress records", "Project", "a CSV has no project fields"));
    }
    if !p.baselines_saved.is_empty() {
        lines.push(line("Baseline saved dates", "Project", "a CSV has no project fields"));
    }

    let used: HashSet<_> = p.assignments.iter().map(|a| a.resource).collect();
    let unused: Vec<&Resource> = p.resources.iter().filter(|r| !has(Column::ResourceNames) || !used.contains(&r.id)).collect();
    if !unused.is_empty() {
        let why = if has(Column::ResourceNames) { "a CSV names only the resources a task uses" } else { "no Resource Names column" };
        lines.push(line("Resources", &resources(&unused), why));
    }
    if has(Column::ResourceNames) {
        let detailed: Vec<&Resource> = p.resources.iter().filter(|r| used.contains(&r.id) && *r != &plain(r)).collect();
        if !detailed.is_empty() {
            lines.push(line(
                "Resource details",
                &resources(&detailed),
                "a CSV names resources only: rates, cost per use, max units, availability, group and calendars are left out",
            ));
        }
    }
    let project: [(&str, bool, &str); 6] = [
        (
            "Project start",
            !p.tasks.is_empty() && back.is_none_or(|b| b.start != p.start),
            "a CSV has no project start; the import takes the earliest Start written",
        ),
        ("Calendar", p.calendar != Calendar::default(), "a CSV has no calendar; the import uses the standard one"),
        ("Base calendars", !p.calendars.is_empty(), "a CSV has no calendars"),
        ("Options", p.options != Options::default(), "a CSV has no project options (hours per day, defaults)"),
        ("Status date", p.status_date.is_some(), "a CSV has no project fields"),
        (
            "Currency",
            p.currency != Default::default() && back.is_none_or(|b| b.currency != p.currency),
            "the import knows a currency only by a known symbol in a Cost or Fixed Cost column",
        ),
    ];
    for (feature, holds, why) in project {
        if holds {
            lines.push(line(feature, "Project", why));
        }
    }
    lines
}

/// One side of the round trip, indexed so the comparison stays linear: each task's row, and
/// each task's assignments as a CSV writes them (resource name and type, units).
struct Side {
    rows: HashMap<TaskId, usize>,
    assigned: HashMap<TaskId, Vec<String>>,
}

impl Side {
    fn of(p: &Project) -> Side {
        let resources: HashMap<_, _> = p.resources.iter().map(|r| (r.id, (r.name.as_str(), r.kind))).collect();
        let mut assigned: HashMap<TaskId, Vec<String>> = HashMap::new();
        for a in &p.assignments {
            assigned.entry(a.task).or_default().push(format!("{:?}", (resources.get(&a.resource), a.units)));
        }
        assigned.values_mut().for_each(|v| v.sort_unstable());
        Side { rows: p.tasks.iter().enumerate().map(|(r, t)| (t.id, r)).collect(), assigned }
    }
}

/// The resource as the CSV import makes it from its name and type alone.
fn plain(r: &Resource) -> Resource {
    let mut p = Resource::new(r.id, r.name.clone(), r.kind);
    p.material_label.clone_from(&r.material_label);
    p
}

fn resources(rs: &[&Resource]) -> String {
    named_list(rs.iter().map(|r| r.name.chars().take(40).collect()).collect(), rs.len(), "more resource")
}

fn line(feature: &str, place: &str, why: &str) -> ReportLine {
    ReportLine { outcome: Outcome::Dropped, feature: feature.into(), place: place.into(), why: why.into() }
}
