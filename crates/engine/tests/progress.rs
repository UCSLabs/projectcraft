//! Worked examples: entering progress with `task.setProgress`.
//!
//! Sources: Microsoft's "% Complete fields"
//! (https://support.microsoft.com/en-US/project/percent-complete-fields): "Percent Complete =
//! (Actual Duration / Duration) * 100"; typing a % Complete calculates the actual and remaining
//! duration, and entering either of those recalculates the others; "If the % Complete field is set
//! to a value greater than zero, the Actual Start field is set to the scheduled start date ... if
//! you have not yet entered an actual start date"; "If the % Complete field is set to 100, the
//! Actual Finish field is set to the scheduled finish date." And "Actual Finish fields"
//! (https://support.microsoft.com/en-us/project/actual-finish-fields): a task set to 100% gets an
//! actual finish (the scheduled finish, Project's default), and "If you enter the actual finish
//! date, the scheduled finish date changes to match the actual finish date."
//!
//! The fields of one command are applied in a fixed order, each on what the one before left:
//! actual start, % complete, actual duration, remaining duration, actual finish. So a typed actual
//! start is never replaced by the scheduled start, an exact duration wins over a %, and an actual
//! finish wins over everything (the task is complete).
//!
//! The project calendar works Monday to Friday, 8:00–12:00 and 13:00–17:00. The project starts on
//! Monday 5 January 2026. A (4 days, Monday 5 – Thursday 8) → B (4 days, Friday 9 – Wednesday 14),
//! and a milestone M after A (Thursday 8, 17:00). Every date is worked out by hand first.

use projectcraft_engine::Session;
use projectcraft_engine::model::{Date, Moment, Project, TaskDates, TaskId};
use serde_json::{Value, json};

const D: i64 = 480;

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

fn at(d: &str, h: u16, m: u16) -> Moment {
    Moment { date: date(d), minute: h * 60 + m }
}

fn plan() -> Session {
    let mut s = Session::new(Project::new("t", date("2026-01-05")));
    for (i, (name, days, preds)) in (1..).zip([("A", 4, ""), ("B", 4, "1"), ("M", 0, "1")]) {
        run(&mut s, "task.add", json!({"name": name, "duration": days}));
        run(&mut s, "task.setPredecessors", json!({"id": i, "text": preds}));
    }
    s
}

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.run(cmd, &params).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
}

fn progress(s: &mut Session, params: Value) {
    run(s, "task.setProgress", params);
}

fn dates(s: &Session, id: u32) -> TaskDates {
    s.schedule.as_ref().unwrap().tasks[&TaskId(id)]
}

/// (% complete, actual start, actual finish, actual duration, remaining duration) as the schedule
/// output shows them.
fn shown(s: &Session, id: u32) -> (u8, Option<Moment>, Option<Moment>, i64, i64) {
    let d = dates(s, id);
    (d.percent_complete, d.actual_start, d.actual_finish, d.actual_duration, d.remaining_duration)
}

/// "% Complete > 0 sets Actual Start to the scheduled start": B at 50% has started on Friday 9,
/// 8:00, with 2 of its 4 days done and 2 to go. Its dates don't move.
#[test]
fn a_percent_above_0_sets_the_actual_start_to_the_scheduled_start() {
    let mut s = plan();
    progress(&mut s, json!({"id": 2, "percent": 50}));
    assert_eq!(shown(&s, 2), (50, Some(at("2026-01-09", 8, 0)), None, 2 * D, 2 * D));
    assert_eq!((dates(&s, 2).start_at, dates(&s, 2).finish_at), (at("2026-01-09", 8, 0), at("2026-01-14", 17, 0)));
    assert_eq!(s.project.task(TaskId(2)).unwrap().actual_duration, 2 * D, "stored: actual start and actual duration");
}

/// "% Complete = 100 sets Actual Finish to the scheduled finish": B complete, Friday 9 8:00 to
/// Wednesday 14 17:00, all 4 days done.
#[test]
fn a_hundred_percent_sets_the_actual_finish_to_the_scheduled_finish() {
    let mut s = plan();
    progress(&mut s, json!({"id": 2, "percent": 100}));
    assert_eq!(shown(&s, 2), (100, Some(at("2026-01-09", 8, 0)), Some(at("2026-01-14", 17, 0)), 4 * D, 0));
}

/// Actual Finish: entering one makes the task 100% complete, its actual start the scheduled start
/// when it has none, and its scheduled finish the actual finish. A finished on Friday 9 (a date
/// alone is the end of that day's working time): 5 days, Monday to Friday, so B now starts on
/// Monday 12 and finishes Thursday 15.
#[test]
fn an_actual_finish_sets_100_percent_and_the_actual_start() {
    let mut s = plan();
    progress(&mut s, json!({"id": 1, "actualFinish": "2026-01-09"}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-05", 8, 0)), Some(at("2026-01-09", 17, 0)), 5 * D, 0));
    assert_eq!(s.project.task(TaskId(1)).unwrap().duration, 5 * D, "the duration follows the actual dates");
    assert_eq!((dates(&s, 2).start_at, dates(&s, 2).finish_at), (at("2026-01-12", 8, 0), at("2026-01-15", 17, 0)));
    // A time of day too: finished at 12:00 on Thursday 8 is 3.5 days.
    progress(&mut s, json!({"id": 1, "actualFinish": "2026-01-08 12:00"}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-05", 8, 0)), Some(at("2026-01-08", 12, 0)), 3 * D + 240, 0));
    assert_eq!(dates(&s, 2).start_at, at("2026-01-08", 13, 0));
}

/// Actual Duration: 1 day of A's 4 done is 25%, and starts it; 3 days remain. An actual duration
/// longer than the duration makes it the duration and completes the task: 6 days from Monday 5 is
/// Monday 12, 17:00.
#[test]
fn an_actual_duration_recalculates_percent_and_remaining() {
    let mut s = plan();
    progress(&mut s, json!({"id": 1, "actualDuration": "1d"}));
    assert_eq!(shown(&s, 1), (25, Some(at("2026-01-05", 8, 0)), None, D, 3 * D));
    progress(&mut s, json!({"id": 1, "actualDuration": 6}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-05", 8, 0)), Some(at("2026-01-12", 17, 0)), 6 * D, 0));
    assert_eq!(s.project.task(TaskId(1)).unwrap().duration, 6 * D);
}

/// Remaining Duration changes the duration (actual + remaining): 1 day done and 5 to go makes A 6
/// days, finishing Monday 12; 1 of 6 is 16.7%, shown 17%. "3 days done, 4 to go" in one command
/// is 7 days, 3 of 7 = 42.9%, shown 43%. No remaining duration on a started task completes it.
#[test]
fn a_remaining_duration_changes_the_duration() {
    let mut s = plan();
    progress(&mut s, json!({"id": 1, "actualDuration": "1d"}));
    progress(&mut s, json!({"id": 1, "remainingDuration": "5d"}));
    assert_eq!(s.project.task(TaskId(1)).unwrap().duration, 6 * D);
    assert_eq!(shown(&s, 1), (17, Some(at("2026-01-05", 8, 0)), None, D, 5 * D));
    assert_eq!(dates(&s, 1).finish_at, at("2026-01-12", 17, 0));
    progress(&mut s, json!({"id": 1, "actualDuration": 3, "remainingDuration": 4}));
    assert_eq!(shown(&s, 1), (43, Some(at("2026-01-05", 8, 0)), None, 3 * D, 4 * D));
    progress(&mut s, json!({"id": 1, "remainingDuration": 0}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-05", 8, 0)), Some(at("2026-01-07", 17, 0)), 3 * D, 0));
    // On a task not started, the remaining duration is the duration and starts nothing.
    progress(&mut s, json!({"id": 2, "remainingDuration": 2}));
    assert_eq!(s.project.task(TaskId(2)).unwrap().duration, 2 * D);
    assert_eq!(shown(&s, 2), (0, None, None, 0, 2 * D));
}

/// Changing a started task's duration keeps its actual duration and recalculates % complete: A
/// at 50% (2 days done) made 8 days is 25%. A duration below the work already done is refused.
/// A complete task made longer is no longer complete: 4 of 5 days is 80%, and the actual finish
/// goes.
#[test]
fn a_duration_change_keeps_the_actual_duration() {
    let mut s = plan();
    progress(&mut s, json!({"id": 1, "percent": 50}));
    run(&mut s, "task.setDuration", json!({"id": 1, "duration": 8}));
    assert_eq!(shown(&s, 1), (25, Some(at("2026-01-05", 8, 0)), None, 2 * D, 6 * D));
    assert!(s.run("task.setDuration", &json!({"id": 1, "duration": 1})).is_err(), "less than the 2 days done");
    assert_eq!(s.project.task(TaskId(1)).unwrap().duration, 8 * D);
    progress(&mut s, json!({"id": 1, "percent": 100}));
    run(&mut s, "task.setDuration", json!({"id": 1, "duration": 10}));
    assert_eq!(shown(&s, 1), (80, Some(at("2026-01-05", 8, 0)), None, 8 * D, 2 * D));
}

/// A milestone with no duration is done or not: 0% or 100%. At 100% its actual start and finish
/// are its date, Thursday 8, 17:00.
#[test]
fn a_milestone_is_0_or_100_percent() {
    let mut s = plan();
    assert!(s.run("task.setProgress", &json!({"id": 3, "percent": 50})).is_err());
    progress(&mut s, json!({"id": 3, "percent": 100}));
    assert_eq!(shown(&s, 3), (100, Some(at("2026-01-08", 17, 0)), Some(at("2026-01-08", 17, 0)), 0, 0));
    progress(&mut s, json!({"id": 3, "percent": 0}));
    assert_eq!(shown(&s, 3), (0, None, None, 0, 0));
}

/// A summary's progress comes from its subtasks: entering it is refused.
#[test]
fn a_summary_refuses_progress() {
    let mut s = plan();
    run(&mut s, "task.add", json!({"name": "D", "duration": 1}));
    run(&mut s, "task.indent", json!({"ids": [4]}));
    let err = s.run("task.setProgress", &json!({"id": 3, "percent": 100})).unwrap_err();
    assert!(err.to_string().contains("summary"), "{err}");
}

/// 0% clears the actuals: the task is not started.
#[test]
fn zero_percent_clears_the_actuals() {
    let mut s = plan();
    progress(&mut s, json!({"id": 2, "actualStart": "2026-01-12", "percent": 75}));
    progress(&mut s, json!({"id": 2, "percent": 0}));
    assert_eq!(shown(&s, 2), (0, None, None, 0, 4 * D));
    assert_eq!(dates(&s, 2).start_at, at("2026-01-09", 8, 0), "back where its link puts it");
}

/// The order: a typed actual start wins over the scheduled one (a date alone is the start of its
/// working time); an actual duration over a % given with it; an actual finish over a %.
#[test]
fn several_fields_in_one_command_apply_in_a_fixed_order() {
    let mut s = plan();
    progress(&mut s, json!({"id": 1, "percent": 50, "actualStart": "2026-01-06"}));
    assert_eq!(shown(&s, 1), (50, Some(at("2026-01-06", 8, 0)), None, 2 * D, 2 * D));
    progress(&mut s, json!({"id": 1, "percent": 75, "actualDuration": "1d"}));
    assert_eq!(shown(&s, 1).0, 25);
    progress(&mut s, json!({"id": 1, "percent": 50, "actualFinish": "2026-01-09"}));
    // Tuesday 6 to Friday 9: 4 days.
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-06", 8, 0)), Some(at("2026-01-09", 17, 0)), 4 * D, 0));
    // Both dates moved at once, the new start after the old finish: Monday 12 to Tuesday 13.
    progress(&mut s, json!({"id": 1, "actualStart": "2026-01-12", "actualFinish": "2026-01-13"}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-12", 8, 0)), Some(at("2026-01-13", 17, 0)), 2 * D, 0));
    // A new start on a complete task keeps its finish: Wednesday 7 to Tuesday 13 is 5 days.
    progress(&mut s, json!({"id": 1, "actualStart": "2026-01-07"}));
    assert_eq!(shown(&s, 1), (100, Some(at("2026-01-07", 8, 0)), Some(at("2026-01-13", 17, 0)), 5 * D, 0));
}

/// Progress is one undo step; entering what is already there adds none.
#[test]
fn progress_is_one_undo_step_and_a_no_op_adds_none() {
    let mut s = plan();
    let before = s.project.clone();
    progress(&mut s, json!({"id": 2, "percent": 50}));
    let after = s.project.clone();
    progress(&mut s, json!({"id": 2, "percent": 50}));
    assert_eq!(s.project, after);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.project, before, "one step back is the plan before any progress");
}

/// Hostile params are refused, never a crash, and change nothing: % above 100 or below 0,
/// negative durations, dates centuries away, a finish before the start, nothing to set, unknown
/// tasks.
#[test]
fn hostile_progress_is_refused() {
    let mut s = plan();
    let before = s.project.clone();
    for bad in [
        json!({"id": 1, "percent": 101}),
        json!({"id": 1, "percent": -1}),
        json!({"id": 1, "percent": 50.5}),
        json!({"id": 1, "actualDuration": -3}),
        json!({"id": 1, "remainingDuration": "-2d"}),
        json!({"id": 1, "actualStart": "1066-10-14"}),
        json!({"id": 1, "actualStart": "9999-12-31"}),
        json!({"id": 1, "actualFinish": "2026-01-01"}),
        json!({"id": 1, "actualStart": "2026-01-07", "actualFinish": "2026-01-06"}),
        json!({"id": 1, "actualStart": "2026-01-07 25:00"}),
        json!({"id": 1, "actualStart": "yesterday"}),
        json!({"id": 1}),
        json!({"id": 99, "percent": 10}),
    ] {
        assert!(s.run("task.setProgress", &bad).is_err(), "{bad} was accepted");
        assert_eq!(s.project, before, "{bad} changed the plan");
    }
    // A duration past the longest is clamped to it, as any duration is: never a crash.
    let _ = s.run("task.setProgress", &json!({"id": 1, "actualDuration": "99999999d"}));
    assert!(s.project.task(TaskId(1)).unwrap().actual_duration <= projectcraft_engine::model::MAX_MINUTES);
}
