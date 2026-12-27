//! Worked examples: Update Project (`project.update`), as Microsoft Project's "Update work as
//! complete through" with "Set 0% – 100% complete": each task's % complete is set as scheduled up
//! to the end of the status date. A task wholly before it is complete at its scheduled dates; one
//! spanning it has the working time up to it done; one wholly after it is left alone. Progress
//! already entered is never lowered.
//!
//! Sources: Microsoft's "% Complete fields"
//! (https://support.microsoft.com/en-US/project/percent-complete-fields): "Percent Complete =
//! (Actual Duration / Duration) * 100"; % above 0 sets the actual start to the scheduled start,
//! 100 the actual finish to the scheduled finish. Milestone field
//! (https://support.microsoft.com/en-us/project/milestone-task-field): a milestone with no
//! duration is done or not.
//!
//! Project start Monday 5 January 2026, Monday to Friday 8:00–12:00 and 13:00–17:00. A (4 days,
//! Mon 5 – Thu 8) → B (4 days, Fri 9 – Wed 14) → C (2 days, Thu 15 – Fri 16); milestone M after A
//! (Thu 8, 17:00). Status date Monday 12 January.

use projectcraft_engine::Session;
use projectcraft_engine::model::{Date, Moment, Project, TaskId};
use serde_json::{Value, json};

const D: i64 = 480;

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

fn at(d: &str, h: u16) -> Moment {
    Moment { date: date(d), minute: h * 60 }
}

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.run(cmd, &params).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
}

fn plan() -> Session {
    let mut s = Session::new(Project::new("t", date("2026-01-05")));
    for (i, (name, days, preds)) in (1..).zip([("A", 4, ""), ("B", 4, "1"), ("C", 2, "2"), ("M", 0, "1")]) {
        run(&mut s, "task.add", json!({"name": name, "duration": days}));
        run(&mut s, "task.setPredecessors", json!({"id": i, "text": preds}));
    }
    run(&mut s, "project.setStatusDate", json!({"date": "2026-01-12"}));
    s
}

/// (% complete, actual start, actual finish, actual duration) as the schedule shows them.
fn shown(s: &Session, id: u32) -> (u8, Option<Moment>, Option<Moment>, i64) {
    let d = s.schedule.as_ref().unwrap().tasks[&TaskId(id)];
    (d.percent_complete, d.actual_start, d.actual_finish, d.actual_duration)
}

/// `record` keeps the plan as the update leaves it, in the same undo step; again it is destructive.
/// Saved and opened, as `.projectcraft` or `.xml`, the records are the same.
#[test]
fn update_project_can_record_what_it_leaves() {
    let mut s = plan();
    let effect = |s: &Session, id: &str, v| format!("{:?}", s.effect(id, &v).unwrap());
    assert_eq!(effect(&s, "project.update", json!({"record": true})), "Edit");
    run(&mut s, "project.update", json!({"record": true}));
    let whole = s.schedule.as_ref().unwrap().project.unwrap().percent_complete;
    assert_eq!(s.project.records().map(|r| r.total.percent_complete).collect::<Vec<_>>(), [whole]);
    assert_eq!(effect(&s, "project.update", json!({"record": true})), "Destructive");
    assert_eq!((effect(&s, "progress.record", json!({})), effect(&s, "project.update", json!({}))), ("Destructive".into(), "Edit".into()));
    run(&mut s, "project.setStatusDate", json!({"date": "2026-01-20"}));
    run(&mut s, "progress.record", json!({}));
    for name in ["projectcraft", "xml"] {
        let path = std::env::temp_dir().join(format!("projectcraft-records-{}.{name}", std::process::id()));
        s.save_to(&path).unwrap();
        assert_eq!(Session::open(&path).unwrap().project.progress_records, s.project.progress_records, "{name}");
        std::fs::remove_file(&path).unwrap();
    }
    run(&mut s, "progress.deleteRecord", json!({"date": "2026-01-12"}));
    assert_eq!(s.project.records().len(), 1);
    // Taken back, doing it again is as destructive; so is rounding what is saved.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s, "edit.redo", json!({})), "Destructive");
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(effect(&s, "project.setOptions", json!({"currency": "JPY"})), "Destructive");
    assert_eq!(effect(&s, "project.setOptions", json!({"currency": "EUR"})), "Edit");
    assert!(s.run("progress.deleteRecord", &json!({"date": "2026-01-12"})).is_err());
    assert!(s.run("project.update", &json!({"record": true, "rescheduleAfter": "2026-01-20"})).is_err());
    for _ in 0..4 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert!(s.project.records().len() == 0 && shown(&s, 1).0 == 0, "one step with the update");
}

/// Undo and redo are as destructive as what they lose.
#[test]
fn undo_and_redo_are_held_to_what_they_lose() {
    let mut s = plan();
    let effect = |s: &Session, id: &str, v| format!("{:?}", s.effect(id, &v).unwrap());
    run(&mut s, "progress.record", json!({}));
    run(&mut s, "project.setStatusDate", json!({"date": "2026-01-20"}));
    run(&mut s, "progress.record", json!({}));
    run(&mut s, "progress.deleteRecord", json!({"date": "2026-01-12"}));
    assert_eq!(effect(&s, "edit.undo", json!({})), "Edit", "it brings the record back");
    run(&mut s, "project.setOptions", json!({"currency": "JPY"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s, "edit.redo", json!({})), "Destructive");
    run(&mut s, "project.setStatusDate", json!({"date": "2026-01-27"}));
    run(&mut s, "progress.record", json!({}));
    assert_eq!(effect(&s, "edit.undo", json!({})), "Destructive", "it takes the record away");
    for (first, want) in [(true, "Edit"), (false, "Destructive")] {
        run(&mut s, "baseline.set", json!({"slot": 3}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(effect(&s, "edit.redo", json!({})), want, "{first}");
        run(&mut s, "edit.redo", json!({}));
        run(&mut s, "task.setDuration", json!({"id": 1, "duration": 9}));
    }
}

/// The whole project through Monday 12: A and M complete at their scheduled dates, B has Friday 9
/// and Monday 12 done (2 of 4 days, 50%), C untouched. No date moves.
#[test]
fn update_project_sets_progress_as_scheduled_through_the_status_date() {
    let mut s = plan();
    let before = s.schedule.as_ref().unwrap().clone();
    run(&mut s, "project.update", json!({}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-05", 8)), Some(at("2026-01-08", 17)), 4 * D));
    assert_eq!(shown(&s, 4), (100, Some(at("2026-01-08", 17)), Some(at("2026-01-08", 17)), 0));
    assert_eq!(shown(&s, 2), (50, Some(at("2026-01-09", 8)), None, 2 * D));
    assert_eq!(shown(&s, 3), (0, None, None, 0));
    let after = s.schedule.as_ref().unwrap();
    for id in 1..=4 {
        let (b, a) = (&before.tasks[&TaskId(id)], &after.tasks[&TaskId(id)]);
        assert_eq!((a.start_at, a.finish_at), (b.start_at, b.finish_at), "task {id} moved");
    }
}

/// Only the selected tasks: B alone.
#[test]
fn update_project_on_selected_tasks_only() {
    let mut s = plan();
    run(&mut s, "project.update", json!({"tasks": [2]}));
    assert_eq!(shown(&s, 2).0, 50);
    assert_eq!((shown(&s, 1).0, shown(&s, 4).0), (0, 0));
}

/// A selected summary updates its subtasks (its own progress is calculated from them).
#[test]
fn a_selected_summary_updates_its_subtasks() {
    let mut s = plan();
    run(&mut s, "task.insert", json!({"name": "Phase", "before": 1}));
    run(&mut s, "task.indent", json!({"ids": [1, 2]}));
    run(&mut s, "project.update", json!({"tasks": [5]}));
    assert_eq!((shown(&s, 1).0, shown(&s, 2).0, shown(&s, 3).0), (100, 50, 0));
    // (4 + 2) of 8 days: 75%.
    assert_eq!(shown(&s, 5).0, 75);
}

/// No status date: refused with a clear message, nothing changed.
#[test]
fn update_project_is_refused_without_a_status_date() {
    let mut s = plan();
    run(&mut s, "project.setStatusDate", json!({}));
    let before = s.project.clone();
    let e = s.run("project.update", &json!({})).unwrap_err().to_string();
    assert!(e.contains("status date"), "{e}");
    assert_eq!(s.project, before);
    assert!(s.run("project.update", &json!({"tasks": []})).is_err());
    assert!(s.run("project.update", &json!({"tasks": [99]})).is_err());
}

/// One undo step; running it again changes nothing and adds none; progress already entered past
/// the status date is never lowered.
#[test]
fn update_project_is_one_undo_step_and_never_lowers_progress() {
    let mut s = plan();
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 75}));
    let before = s.project.clone();
    run(&mut s, "project.update", json!({}));
    assert_eq!(shown(&s, 2).0, 75, "B keeps its 75%");
    assert_eq!(shown(&s, 1).0, 100);
    run(&mut s, "project.update", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.project, before, "one step undoes it all; the second run added none");
}

/// A baseline of the whole project saves the budgets too: replacing only those is still replacing.
#[test]
fn redoing_a_baseline_minds_the_budgets_it_saved() {
    let mut s = plan();
    let effect = |s: &Session| format!("{:?}", s.effect("edit.redo", &json!({})).unwrap());
    run(&mut s, "resource.add", json!({"name": "Fees", "type": "Cost"}));
    let id = s.project.resources.last().unwrap().id.0;
    run(&mut s, "resource.set", json!({"id": id, "budget": true, "budgetAmount": "500"}));
    run(&mut s, "baseline.set", json!({"slot": 4}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s), "Edit", "nothing was saved there");
    run(&mut s, "edit.redo", json!({}));
    run(&mut s, "resource.set", json!({"id": id, "budgetAmount": "700"}));
    run(&mut s, "baseline.set", json!({"slot": 4}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s), "Destructive", "only the budget differs");
    run(&mut s, "resource.setDayBudget", json!({"resource": id, "date": "2026-01-06", "amount": "900", "baseline": 4}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s), "Destructive", "typed over");
    run(&mut s, "resource.add", json!({"name": "Another"}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s), "Edit", "nothing to do with it");
    // More decimal places are the same amounts.
    run(&mut s, "project.setOptions", json!({"currencyDigits": 3}));
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(effect(&s), "Edit");
    run(&mut s, "resource.set", json!({"id": id, "budget": false}));
    run(&mut s, "task.setFixedCost", json!({"id": 1, "amount": 100}));
    run(&mut s, "progress.record", json!({}));
    run(&mut s, "project.setOptions", json!({"currencyDigits": 4}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.project.progress_records[0].total.cost > 0);
    assert_eq!(effect(&s), "Edit", "a record's too");
    // Undo too: taking back a baseline saved over another brings back the first, and loses the second.
    let undo = |s: &Session| format!("{:?}", s.effect("edit.undo", &json!({})).unwrap());
    run(&mut s, "baseline.set", json!({"slot": 5}));
    assert_eq!(undo(&s), "Edit", "saved where there was none");
    run(&mut s, "task.setDuration", json!({"id": 1, "duration": 8}));
    assert_eq!(undo(&s), "Edit");
    run(&mut s, "baseline.set", json!({"slot": 5}));
    assert_eq!(undo(&s), "Destructive");
}
