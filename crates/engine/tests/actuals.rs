//! Worked examples: actual dates pin the schedule.
//!
//! Sources: Microsoft's "% Complete fields"
//! (https://support.microsoft.com/en-US/project/percent-complete-fields) and "Actual Finish
//! fields" (https://support.microsoft.com/en-us/project/actual-finish-fields): a started task has
//! an actual start, a finished one an actual finish, and "If you enter the actual finish date, the
//! scheduled finish date changes to match the actual finish date." The scheduler still computes
//! every date: an actual start holds the task's start over its links and constraints (a conflict
//! gives negative slack and a warning, as a constraint that wins over a link does); an actual
//! finish fixes a complete task's dates; the remaining duration follows straight on from the done
//! part (no split), unless a late predecessor holds it. A complete task is never critical and its finish no longer drives the
//! critical path; levelling never moves a started or complete task.
//!
//! The project calendar works Monday to Friday, 8:00–12:00 and 13:00–17:00. The project starts on
//! Monday 5 January 2026. Every date is worked out by hand first.

use projectcraft_engine::model::{Date, Driver, Moment, Project, ResourceId, TaskDates, TaskId};
use projectcraft_engine::{Session, sample};
use serde_json::{Value, json};

const D: i64 = 480;

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

fn at(d: &str, h: u16, m: u16) -> Moment {
    Moment { date: date(d), minute: h * 60 + m }
}

/// A plan of these tasks (name, duration in days, predecessors by Unique ID).
fn plan(tasks: &[(&str, i64, &str)]) -> Session {
    let mut s = Session::new(Project::new("t", date("2026-01-05")));
    for (i, (name, days, preds)) in (1..).zip(tasks) {
        run(&mut s, "task.add", json!({"name": name, "duration": days}));
        run(&mut s, "task.setPredecessors", json!({"id": i, "text": preds}));
    }
    s
}

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.run(cmd, &params).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
}

fn dates(s: &Session, id: u32) -> TaskDates {
    s.schedule.as_ref().unwrap().tasks[&TaskId(id)]
}

fn span(s: &Session, id: u32) -> (Moment, Moment) {
    let d = dates(s, id);
    (d.start_at, d.finish_at)
}

/// A (2 days, Monday–Tuesday) → B (2 days, Wednesday–Thursday). B started on Tuesday 6, while A
/// still ran: the actual start holds, and B's work waits for A, so it still finishes on Thursday.
/// With tasks in progress left whole, B runs Tuesday–Wednesday. Its link wanted Wednesday, a
/// day later: a warning, and a day of negative slack, which the late dates carry back to A.
#[test]
fn an_actual_start_holds_over_a_link_with_negative_slack_and_a_warning() {
    let mut s = plan(&[("A", 2, ""), ("B", 2, "1")]);
    assert_eq!(span(&s, 2), (at("2026-01-07", 8, 0), at("2026-01-08", 17, 0)));
    run(&mut s, "task.setProgress", json!({"id": 2, "actualStart": "2026-01-06"}));
    assert_eq!(span(&s, 2), (at("2026-01-06", 8, 0), at("2026-01-08", 17, 0)));
    assert!(!dates(&s, 2).constraint_conflict && dates(&s, 2).slack == 0);
    run(&mut s, "project.setOptions", json!({"splitInProgress": false}));
    assert_eq!(span(&s, 2), (at("2026-01-06", 8, 0), at("2026-01-07", 17, 0)));
    let (a, b) = (dates(&s, 1), dates(&s, 2));
    assert!(b.constraint_conflict, "the warning");
    assert_eq!(b.driver, Driver::ActualStart);
    assert_eq!((b.slack, a.slack), (-D, -D));
    assert!(a.critical && b.critical);
    assert_eq!(span(&s, 1), (at("2026-01-05", 8, 0), at("2026-01-06", 17, 0)), "A doesn't move");
}

/// B (2 days) Start No Earlier Than Thursday 8, but it started on Monday 5: it runs Monday–Tuesday,
/// with the warning and three days of negative slack (Monday against Thursday).
#[test]
fn an_actual_start_holds_over_a_constraint_with_negative_slack_and_a_warning() {
    let mut s = plan(&[("A", 5, ""), ("B", 2, "")]);
    run(&mut s, "task.setConstraint", json!({"id": 2, "type": "SNET", "date": "2026-01-08"}));
    assert_eq!(span(&s, 2).0, at("2026-01-08", 8, 0));
    run(&mut s, "task.setProgress", json!({"id": 2, "actualStart": "2026-01-05"}));
    assert_eq!(span(&s, 2), (at("2026-01-05", 8, 0), at("2026-01-06", 17, 0)));
    assert!(dates(&s, 2).constraint_conflict);
    assert_eq!(dates(&s, 2).slack, -3 * D);
}

/// A started late (Wednesday 7, planned Monday) does no harm to its link: no warning, and the
/// start is where it really was.
#[test]
fn a_late_actual_start_is_no_conflict() {
    let mut s = plan(&[("A", 2, ""), ("B", 2, "1")]);
    run(&mut s, "task.setProgress", json!({"id": 1, "actualStart": "2026-01-07"}));
    assert_eq!(span(&s, 1), (at("2026-01-07", 8, 0), at("2026-01-08", 17, 0)));
    assert!(!dates(&s, 1).constraint_conflict);
    assert_eq!(span(&s, 2), (at("2026-01-09", 8, 0), at("2026-01-12", 17, 0)), "B follows");
}

/// A (2 days) finished a day late, Wednesday 7: B after it moves to Thursday–Friday.
#[test]
fn a_late_actual_finish_moves_the_successors() {
    let mut s = plan(&[("A", 2, ""), ("B", 2, "1")]);
    run(&mut s, "task.setProgress", json!({"id": 1, "actualStart": "2026-01-05", "actualFinish": "2026-01-07"}));
    assert_eq!(span(&s, 1), (at("2026-01-05", 8, 0), at("2026-01-07", 17, 0)));
    assert_eq!(span(&s, 2), (at("2026-01-08", 8, 0), at("2026-01-09", 17, 0)));
}

/// A complete task is never critical, and its finish no longer drives the critical path: X, done
/// on Monday 12 (later than anything left), doesn't give B, the last task still to do, any slack.
#[test]
fn a_complete_task_is_never_critical_and_drives_nothing() {
    let mut s = plan(&[("A", 2, ""), ("B", 2, "1"), ("X", 1, "")]);
    run(&mut s, "task.setProgress", json!({"id": 1, "percent": 100}));
    assert_eq!(span(&s, 1), (at("2026-01-05", 8, 0), at("2026-01-06", 17, 0)));
    assert!(!dates(&s, 1).critical, "complete");
    assert!(dates(&s, 2).critical);
    run(&mut s, "task.setProgress", json!({"id": 3, "actualStart": "2026-01-12", "actualFinish": "2026-01-12"}));
    assert_eq!(s.schedule.as_ref().unwrap().finish, date("2026-01-12"), "the project still finishes when X did");
    assert!(!dates(&s, 3).critical);
    assert_eq!(dates(&s, 2).slack, 0);
    assert!(dates(&s, 2).critical);
}

/// A (4 days) started on Wednesday 7 and has done 1 day: the done part is Wednesday and the 3
/// days left follow straight on, Thursday, Friday and Monday 12. B after it starts Tuesday 13.
#[test]
fn the_remaining_duration_follows_straight_on() {
    let mut s = plan(&[("A", 4, ""), ("B", 1, "1")]);
    run(&mut s, "task.setProgress", json!({"id": 1, "actualStart": "2026-01-07", "actualDuration": 1}));
    assert_eq!(span(&s, 1), (at("2026-01-07", 8, 0), at("2026-01-12", 17, 0)));
    assert_eq!((dates(&s, 1).actual_duration, dates(&s, 1).remaining_duration), (D, 3 * D));
    assert_eq!(span(&s, 2).0, at("2026-01-13", 8, 0));
}

/// B (1 day, As Late As Possible) sits on Friday 9 beside A (5 days). It started on Monday: the
/// actual start overrides the constraint, with no warning.
#[test]
fn an_actual_start_overrides_as_late_as_possible() {
    let mut s = plan(&[("A", 5, ""), ("B", 1, "")]);
    run(&mut s, "task.setConstraint", json!({"id": 2, "type": "ALAP"}));
    assert_eq!(span(&s, 2).0, at("2026-01-09", 8, 0));
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 50, "actualStart": "2026-01-05"}));
    assert_eq!(span(&s, 2), (at("2026-01-05", 8, 0), at("2026-01-05", 17, 0)));
    assert!(!dates(&s, 2).constraint_conflict);
    assert_eq!(dates(&s, 2).driver, Driver::ActualStart);
}

/// Ann is on leave Wednesday 7. Her 2-day task started Tuesday 6: she works Tuesday and Thursday,
/// so it finishes Thursday 8, 17:00, on her calendar.
#[test]
fn a_task_on_a_resource_calendar_is_pinned_too() {
    let mut s = plan(&[("Build", 2, "")]);
    run(&mut s, "resource.add", json!({"name": "Ann"}));
    run(&mut s, "task.setResourceNames", json!({"id": 1, "text": "Ann"}));
    run(&mut s, "calendar.addException", json!({"date": "2026-01-07", "resource": 1}));
    run(&mut s, "task.setProgress", json!({"id": 1, "actualStart": "2026-01-06"}));
    assert_eq!(span(&s, 1), (at("2026-01-06", 8, 0), at("2026-01-08", 17, 0)));
    let worked = s.schedule.as_ref().unwrap().assignments.get(&(TaskId(1), ResourceId(1))).copied().unwrap();
    assert_eq!(worked, (at("2026-01-06", 8, 0), at("2026-01-08", 17, 0)));
}

/// Ann is on leave Wednesday 7. Her task started Tuesday 6 and finished Thursday 8, 17:00: on her
/// calendar that is 2 days, not the 3 the project calendar counts, and the task's dates stay
/// those actual dates. Bob, on the project calendar, works all 3 days of a task with the same
/// actuals.
#[test]
fn an_actual_finish_counts_the_duration_on_the_tasks_resource_calendar() {
    let mut s = plan(&[("Build", 5, ""), ("Paint", 5, "")]);
    run(&mut s, "resource.add", json!({"name": "Ann"}));
    run(&mut s, "resource.add", json!({"name": "Bob"}));
    run(&mut s, "task.setResourceNames", json!({"id": 1, "text": "Ann"}));
    run(&mut s, "task.setResourceNames", json!({"id": 2, "text": "Bob"}));
    run(&mut s, "calendar.addException", json!({"date": "2026-01-07", "resource": 1}));
    for id in [1, 2] {
        run(&mut s, "task.setProgress", json!({"id": id, "actualStart": "2026-01-06", "actualFinish": "2026-01-08 17:00"}));
    }
    let p = &s.project;
    assert_eq!(p.task(TaskId(1)).unwrap().duration, 2 * D);
    assert_eq!(p.task(TaskId(2)).unwrap().duration, 3 * D);
    assert_eq!(span(&s, 1), (at("2026-01-06", 8, 0), at("2026-01-08", 17, 0)));
    assert_eq!(span(&s, 2), (at("2026-01-06", 8, 0), at("2026-01-08", 17, 0)));
}

/// Complete through: 3 of 5 days done from Monday 5 reach Wednesday 7, 17:00; Ann, on leave
/// that Wednesday, gets to Thursday 8, 17:00 on her calendar; a task over a weekend reaches the
/// working day after it; a complete task is through its finish; one not started, nowhere.
#[test]
fn complete_through_is_the_done_work_on_the_tasks_calendar() {
    let mut s = plan(&[("Build", 5, ""), ("Paint", 5, ""), ("Clean", 5, ""), ("Fit", 2, ""), ("Snag", 2, "")]);
    run(&mut s, "resource.add", json!({"name": "Ann"}));
    run(&mut s, "task.setResourceNames", json!({"id": 2, "text": "Ann"}));
    run(&mut s, "calendar.addException", json!({"date": "2026-01-07", "resource": 1}));
    run(&mut s, "task.setProgress", json!({"id": 1, "actualStart": "2026-01-05", "actualDuration": "3d"}));
    run(&mut s, "task.setProgress", json!({"id": 2, "actualStart": "2026-01-05", "actualDuration": "3d"}));
    run(&mut s, "task.setProgress", json!({"id": 3, "actualStart": "2026-01-08", "actualDuration": "2.5d"}));
    run(&mut s, "task.setProgress", json!({"id": 4, "percent": 100}));
    assert_eq!(dates(&s, 1).complete_through, Some(at("2026-01-07", 17, 0)));
    assert_eq!(dates(&s, 2).complete_through, Some(at("2026-01-08", 17, 0)));
    assert_eq!(dates(&s, 3).complete_through, Some(at("2026-01-12", 12, 0)));
    assert_eq!(dates(&s, 4).complete_through, Some(dates(&s, 4).finish_at));
    assert_eq!(dates(&s, 5).complete_through, None);
}

/// A summary rolls up a pinned subtask; a marked milestone with duration takes any %; a task
/// pinned past its deadline misses it.
#[test]
fn summaries_marked_milestones_and_deadlines_follow_the_pins() {
    let mut s = plan(&[("Phase", 1, ""), ("A", 2, ""), ("B", 1, "2")]);
    run(&mut s, "task.indent", json!({"ids": [2, 3]}));
    run(&mut s, "task.setDeadline", json!({"id": 3, "date": "2026-01-07"}));
    run(&mut s, "task.setProgress", json!({"id": 2, "actualStart": "2026-01-06"}));
    assert_eq!(span(&s, 1), (at("2026-01-06", 8, 0), at("2026-01-08", 17, 0)));
    assert!(dates(&s, 3).deadline_missed);
    s.project.task_mut(TaskId(3)).unwrap().milestone = Some(true);
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 50}));
    assert_eq!(dates(&s, 3).percent_complete, 50);
    assert_eq!(span(&s, 3).0, at("2026-01-08", 8, 0));
}

/// The sample: Priya Shah is overallocated on Wednesday 4 November by the survey (task 2) and the
/// furniture order (task 3). The survey has started, so levelling can't move what is done of it on
/// Wednesday: the furniture order waits a day, and the rest of the survey for the order. Without
/// splits the order waits for the whole survey, to Monday 9 November, as when the survey has
/// priority 1000.
#[test]
fn levelling_never_moves_the_start_of_a_started_task() {
    let mut s = sample();
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 10}));
    run(&mut s, "project.level", json!({}));
    let r = s.level_report().unwrap();
    assert_eq!((&r.delayed, &r.split, r.still_over.len()), (&vec![TaskId(3)], &vec![TaskId(2)], 0));
    assert_eq!(dates(&s, 2).start.to_string(), "2026-11-04");
    assert_eq!(dates(&s, 3).start.to_string(), "2026-11-05");
    assert_eq!(s.schedule.as_ref().unwrap().segments[&TaskId(2)][1].0, at("2026-11-06", 8, 0));
    run(&mut s, "project.level", json!({"split": false}));
    let r = s.level_report().unwrap();
    assert_eq!((&r.delayed, r.split.len()), (&vec![TaskId(3)], 0));
    assert_eq!(dates(&s, 3).start.to_string(), "2026-11-09");
    // A complete task neither.
    let mut s = sample();
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 100}));
    run(&mut s, "project.level", json!({}));
    assert!(!s.level_report().unwrap().delayed.contains(&TaskId(2)));
    assert_eq!(dates(&s, 2).start.to_string(), "2026-11-04");
}

/// Actuals are undone like any edit and survive a save and open, with the same dates.
#[test]
fn actuals_undo_and_survive_a_save_and_open() {
    let mut s = plan(&[("A", 2, ""), ("B", 2, "1")]);
    let before = span(&s, 2);
    run(&mut s, "task.setProgress", json!({"id": 2, "actualStart": "2026-01-06 13:00", "actualDuration": "4h"}));
    assert_eq!(span(&s, 2), (at("2026-01-06", 13, 0), at("2026-01-08", 12, 0)));
    let text = s.save_json().unwrap();
    let opened = Session::load_json(&text).unwrap();
    assert_eq!(opened.project, s.project);
    assert_eq!(opened.schedule, s.schedule);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(span(&s, 2), before);
    assert_eq!(s.project.task(TaskId(2)).unwrap().actual_start, None);
}
