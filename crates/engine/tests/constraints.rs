//! Worked examples for soft
//! constraints (Start No Earlier Than, Finish No Earlier Than) and typed dates. Each is worked out
//! by hand from the Microsoft documentation it cites, before the code. The hard types are in
//! `hard_constraints.rs`.

use projectcraft_engine::Session;
use projectcraft_engine::model::{Constraint, Date, Moment, Project, TaskDates, TaskId, WorkingTime};
use serde_json::json;

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

/// Project start Monday 2026-01-05. A (3 days) → B (2 days), FS. A runs Mon 5 – Wed 7, so B is
/// link-driven to Thu 8 – Fri 9.
fn a_then_b() -> Session {
    let mut s = Session::new(Project::new("t", date("2026-01-05")));
    s.run("task.add", &json!({"name": "A", "duration": 3})).unwrap();
    s.run("task.add", &json!({"name": "B", "duration": 2})).unwrap();
    s.run("task.setPredecessors", &json!({"id": 2, "text": "1"})).unwrap();
    s
}

/// The scheduler's dates, with total slack in working days (it counts working minutes), as
/// these examples count it.
fn dates(s: &Session, id: u32) -> TaskDates {
    let mut d = s.schedule.as_ref().unwrap().tasks[&TaskId(id)];
    let day = s.project.minutes_per_day();
    assert_eq!(d.slack % day, 0, "whole days of slack");
    d.slack /= day;
    d
}

fn start_finish(s: &Session, id: u32) -> (Date, Date) {
    let d = dates(s, id);
    (d.start, d.finish)
}

/// Worked example 5: Start No Earlier Than later than the predecessor's finish wins; earlier, the
/// link wins (ES = max(link-driven ES, constraint date)).
/// Source: "Start No Earlier Than (SNET): Schedules the task to start on or after a specified
/// date", https://learn.microsoft.com/en-us/office/troubleshoot/project/definition-of-project-constraints
#[test]
fn worked_example_05_snet_later_than_the_predecessor_finish_wins() {
    let mut s = a_then_b();
    assert_eq!(start_finish(&s, 2), (date("2026-01-08"), date("2026-01-09")));

    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-01-12"})).unwrap();
    assert_eq!(s.project.task(TaskId(2)).unwrap().constraint, Constraint::StartNoEarlierThan(date("2026-01-12").into()));
    assert_eq!(start_finish(&s, 2), (date("2026-01-12"), date("2026-01-13")));
    // B now drives the finish; A has the gap as slack (Thu 8, Fri 9: 2 days).
    assert!(dates(&s, 2).critical);
    assert_eq!(dates(&s, 1).slack, 2);
    assert_eq!(s.schedule.as_ref().unwrap().finish, date("2026-01-13"));

    // Earlier than the link allows: the link wins.
    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-01-06"})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-08"), date("2026-01-09")));

    // Finish No Earlier Than: EF = max(link-driven EF, constraint date).
    s.run("task.setConstraint", &json!({"id": 2, "type": "FNET", "date": "2026-01-14"})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-13"), date("2026-01-14")));
}

/// Worked example 11: setting As Soon As Possible clears the constraint, and the task goes back
/// to link-driven dates. Undo brings the constraint back as one step.
/// Source: "As Soon As Possible (ASAP): Schedules the task as early as it can, based on other
/// scheduling parameters. ... No constraint date", https://learn.microsoft.com/en-us/office/troubleshoot/project/definition-of-project-constraints
#[test]
fn worked_example_11_clearing_to_asap_returns_to_link_driven_dates() {
    let mut s = a_then_b();
    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-01-19"})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-19"), date("2026-01-20")));

    // A date given with ASAP is ignored: ASAP has none.
    s.run("task.setConstraint", &json!({"id": 2, "type": "ASAP", "date": "2026-01-19"})).unwrap();
    assert_eq!(s.project.task(TaskId(2)).unwrap().constraint, Constraint::Asap);
    assert_eq!(start_finish(&s, 2), (date("2026-01-08"), date("2026-01-09")));

    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-19"), date("2026-01-20")));
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-08"), date("2026-01-09")));

    // The cleared task follows its predecessor again.
    s.run("task.setDuration", &json!({"id": 1, "duration": 1})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-06"), date("2026-01-07")));
}

/// Worked example 14: a constraint date on a non-working day moves to the next working day for a
/// start type and to the previous working day for a finish type (spec, "Constraints and
/// deadlines"). Constraint dates are scheduled in working time like every other date:
/// https://learn.microsoft.com/en-us/office/troubleshoot/project/definition-of-project-constraints,
/// https://support.microsoft.com/en-us/project/set-the-general-working-days-and-times-for-a-project
#[test]
fn worked_example_14_a_constraint_date_on_a_non_working_day_moves_to_a_working_day() {
    let mut p = Project::new("t", date("2026-01-05"));
    p.add_task("C", 2 * 480).unwrap();
    // Monday 2026-01-19 is a holiday.
    p.calendar.exceptions.insert(date("2026-01-19"), false);
    let mut s = Session::new(p);

    // SNET Saturday 10 → Monday 12.
    s.run("task.setConstraint", &json!({"id": 1, "type": "SNET", "date": "2026-01-10"})).unwrap();
    assert_eq!(start_finish(&s, 1), (date("2026-01-12"), date("2026-01-13")));
    // SNET Sunday 18 → past the Monday 19 holiday → Tuesday 20.
    s.run("task.setConstraint", &json!({"id": 1, "type": "SNET", "date": "2026-01-18"})).unwrap();
    assert_eq!(start_finish(&s, 1), (date("2026-01-20"), date("2026-01-21")));

    // FNET Sunday 11 → Friday 9.
    s.run("task.setConstraint", &json!({"id": 1, "type": "FNET", "date": "2026-01-11"})).unwrap();
    assert_eq!(start_finish(&s, 1), (date("2026-01-08"), date("2026-01-09")));
    // FNET on the Monday 19 holiday → Friday 16.
    s.run("task.setConstraint", &json!({"id": 1, "type": "FNET", "date": "2026-01-19"})).unwrap();
    assert_eq!(start_finish(&s, 1), (date("2026-01-15"), date("2026-01-16")));

    // The stored date is what was typed; only the schedule moves it.
    assert_eq!(s.project.task(TaskId(1)).unwrap().constraint, Constraint::FinishNoEarlierThan(date("2026-01-19").into()));
}

/// Worked example 15: typing a Start sets Start No Earlier Than, typing a Finish sets Finish No
/// Earlier Than, and the dates shown still come from the scheduler. The sheet sends exactly these
/// commands (see `projectcraft_ui_egui`'s `typed_date` and its test).
/// Sources: Start, "If you enter a start date ... Project sets a Start No Earlier Than
/// constraint", https://support.microsoft.com/en-US/project/constraint-type-task-field; Finish sets
/// Finish No Earlier Than, https://support.microsoft.com/en-us/project/finish-task-field (the
/// Constraint Type page says FNLT; we follow the more specific Finish page, as the spec records).
#[test]
fn worked_example_15_typing_a_start_or_finish_sets_snet_or_fnet() {
    let mut s = a_then_b();

    // Typed Start, later than the link allows: B starts on it.
    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-01-14"})).unwrap();
    assert_eq!(s.project.task(TaskId(2)).unwrap().constraint, Constraint::StartNoEarlierThan(date("2026-01-14").into()));
    assert_eq!(start_finish(&s, 2), (date("2026-01-14"), date("2026-01-15")));

    // Typed Start, earlier than the link allows: the constraint is kept, but the shown Start is
    // the scheduler's, after A.
    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-01-05"})).unwrap();
    assert_eq!(s.project.task(TaskId(2)).unwrap().constraint, Constraint::StartNoEarlierThan(date("2026-01-05").into()));
    assert_eq!(start_finish(&s, 2), (date("2026-01-08"), date("2026-01-09")));

    // Typed Finish Friday 16: B finishes then, starting Thursday 15 (duration kept).
    s.run("task.setConstraint", &json!({"id": 2, "type": "FNET", "date": "2026-01-16"})).unwrap();
    assert_eq!(s.project.task(TaskId(2)).unwrap().constraint, Constraint::FinishNoEarlierThan(date("2026-01-16").into()));
    assert_eq!(start_finish(&s, 2), (date("2026-01-15"), date("2026-01-16")));
    assert_eq!(s.project.task(TaskId(2)).unwrap().duration, 2 * 480);
}

/// Bad params are refused and change nothing.
#[test]
fn bad_constraint_params_change_nothing() {
    let mut s = a_then_b();
    let before = s.project.clone();
    let e = s.run("task.setConstraint", &json!({"id": 2, "type": "SNET"})).unwrap_err().to_string();
    assert!(e.contains("date"), "{e}");
    assert!(s.run("task.setConstraint", &json!({"id": 2, "type": "MSO"})).is_err());
    assert!(s.run("task.setConstraint", &json!({"id": 2, "type": "ALAPX"})).is_err());
    assert!(s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-02-30"})).is_err());
    assert!(s.run("task.setConstraint", &json!({"id": 9, "type": "SNET", "date": "2026-01-12"})).is_err());
    assert_eq!(s.project, before);
}

/// Dates at the ends of the calendar schedule or fail cleanly; they never panic.
#[test]
fn far_and_early_constraint_dates_never_panic() {
    let mut s = a_then_b();
    // Before the project start: no effect.
    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "1984-01-01"})).unwrap();
    assert_eq!(start_finish(&s, 2), (date("2026-01-08"), date("2026-01-09")));
    // Dates no command takes now, in a plan from before they were refused.
    for d in ["9999-12-31", "9999-12-30", "0001-01-01"] {
        for ty in ["SNET", "FNET", "SNLT", "FNLT", "MSO", "MFO"] {
            let c = projectcraft_engine::model::Constraint::from_code(ty, Some(date(d).into())).unwrap();
            s.project.task_mut(TaskId(2)).unwrap().constraint = c;
            let _ = Session::load_json(&s.save_json().unwrap()).map(|s| s.schedule.is_ok());
        }
    }
}

/// A constraint with a time of day holds the task to that minute; without one, to the day.
#[test]
fn a_constraint_can_have_a_time_of_day() {
    let dates = |kind: &str, date: &str| {
        // One day of work, 8:00 to 12:00 and 13:00 to 17:00, in a plan from Monday 5 January.
        let mut s = Session::new(Project::new("Fit-out", "2026-01-05".parse().unwrap()));
        s.run("task.add", &json!({"name": "Wire", "duration": 1})).unwrap();
        s.run("task.setConstraint", &json!({"id": 1, "type": kind, "date": date})).unwrap();
        let t = s.schedule.as_ref().unwrap().tasks[&TaskId(1)];
        let text = |m: Moment| format!("{} {:02}:{:02}", &m.date.to_string()[8..], m.minute / 60, m.minute % 60);
        let saved = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(saved.project, s.project);
        (text(t.start_at), text(t.finish_at))
    };
    let at = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    for kind in ["SNET", "MSO"] {
        assert_eq!(dates(kind, "2026-01-07 13:00"), at("07 13:00", "08 12:00"));
        assert_eq!(dates(kind, "2026-01-07T10:30"), at("07 10:30", "08 10:30"));
        assert_eq!(dates(kind, "2026-01-07"), at("07 08:00", "07 17:00"));
        assert_eq!(dates(kind, "2026-01-07 12:00"), at("07 13:00", "08 12:00"), "in the break, after it");
        assert_eq!(dates(kind, "2026-01-07 18:00"), at("08 08:00", "08 17:00"), "after work, the next day");
    }
    for kind in ["FNET", "MFO"] {
        assert_eq!(dates(kind, "2026-01-07 12:00"), at("06 13:00", "07 12:00"));
        assert_eq!(dates(kind, "2026-01-07"), at("07 08:00", "07 17:00"));
    }
    // Neither holds back a task that can start before it, nor moves one before the plan's start.
    assert_eq!(dates("SNLT", "2026-01-07 13:00"), at("05 08:00", "05 17:00"));
    assert_eq!(dates("MSO", "2026-01-02 13:00"), at("05 08:00", "05 17:00"));
}

/// The time a constraint would have anyway is the day alone; a time that isn't one is refused.
#[test]
fn a_constraints_usual_time_is_the_day_alone() {
    let mut s = Session::new(Project::new("Fit-out", "2026-01-05".parse().unwrap()));
    s.run("task.add", &json!({"name": "Wire", "duration": 1})).unwrap();
    let mut set = |kind: &str, date: &str| {
        s.run("task.setConstraint", &json!({"id": 1, "type": kind, "date": date})).map(|_| s.project.tasks[0].constraint.at().unwrap().to_string())
    };
    assert_eq!(set("SNET", "2026-01-07 08:00").unwrap(), "2026-01-07");
    assert_eq!(set("SNET", "2026-01-07 17:00").unwrap(), "2026-01-07T17:00");
    assert_eq!(set("FNLT", "2026-01-07 17:00").unwrap(), "2026-01-07");
    assert_eq!(set("FNLT", "2026-01-07 00:00").unwrap(), "2026-01-06T24:00", "midnight is the end of the day before");
    for junk in ["2026-01-07 25:00", "2026-01-07 24:01", "2026-01-07 9:5", "2026-01-07T", "2026-01-07 :", "13:00", "", "2026-01-07 99999:00"] {
        assert!(set("SNET", junk).is_err(), "{junk}");
    }
}

/// A day alone is the project's working time on it, however late a resource works; a milestone
/// asked for at the start of a day's work is there.
#[test]
fn a_day_alone_is_the_projects_hours() {
    let mut s = Session::new(Project::new("Fit-out", "2026-01-05".parse().unwrap()));
    s.run("task.add", &json!({"name": "Wire", "duration": "4h"})).unwrap();
    s.run("resource.add", &json!({"name": "Ann"})).unwrap();
    let ann = s.project.resources[0].id;
    s.project.set_resource_exception(ann, date("2026-01-07"), vec![WorkingTime { from: 480, to: 1320 }]).unwrap();
    s.project.assign(TaskId(1), ann, None).unwrap();
    for by in ["2026-01-07", "2026-01-07 17:00"] {
        s.run("task.setConstraint", &json!({"id": 1, "type": "MFO", "date": by})).unwrap();
        let t = s.schedule.as_ref().unwrap().tasks[&TaskId(1)];
        assert_eq!((t.finish_at.date, t.finish_at.minute), (date("2026-01-07"), 1020), "{by}");
    }
    s.run("task.add", &json!({"name": "Handover", "duration": 0})).unwrap();
    s.run("task.setConstraint", &json!({"id": 2, "type": "MFO", "date": "2026-01-08 08:00"})).unwrap();
    let t = s.schedule.as_ref().unwrap().tasks[&TaskId(2)];
    assert_eq!((t.finish_at.date, t.finish_at.minute), (date("2026-01-08"), 480));
}
