//! Worked examples: start, finish, duration, work and cost variance against the baseline
//! (slot 0): the current value less the baseline's. Blank (none) without a baseline, never a
//! misleading zero; zero on plan; a slip after a late actual start.
//!
//! Sources: Microsoft's "% Complete fields"
//! (https://support.microsoft.com/en-US/project/percent-complete-fields) for the actuals, and
//! Project's variance fields (Start Variance = Start − Baseline Start, in working time; Cost
//! Variance = Cost − Baseline Cost; and so on).
//!
//! Project start Monday 5 January 2026, 8 hours a day. A (4 days, Ann at £40/h) → B (2 days).

use projectcraft_engine::Session;
use projectcraft_engine::model::{Date, Project, TaskId, Variance};
use serde_json::{Value, json};

const D: i64 = 480;

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.run(cmd, &params).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
}

fn variance(s: &Session, id: u32) -> Option<Variance> {
    s.schedule.as_ref().unwrap().tasks[&TaskId(id)].variance
}

fn plan() -> Session {
    let mut s = Session::new(Project::new("t", "2026-01-05".parse::<Date>().unwrap()));
    run(&mut s, "resource.add", json!({"name": "Ann"}));
    run(&mut s, "resource.set", json!({"id": 1, "standardRate": 4000}));
    run(&mut s, "task.add", json!({"name": "A", "duration": 4}));
    run(&mut s, "task.add", json!({"name": "B", "duration": 2}));
    run(&mut s, "task.setPredecessors", json!({"id": 2, "text": "1"}));
    run(&mut s, "task.setResourceNames", json!({"id": 1, "text": "Ann"}));
    s
}

/// No baseline: every variance is blank, not zero. A baseline in another slot doesn't count.
#[test]
fn variance_is_blank_without_a_baseline() {
    let mut s = plan();
    assert_eq!((variance(&s, 1), variance(&s, 2)), (None, None));
    run(&mut s, "baseline.set", json!({"slot": 1}));
    assert_eq!(variance(&s, 1), None, "only Baseline (slot 0) gives variance");
    // A task added after baselining has none either.
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "task.add", json!({"name": "New", "duration": 1}));
    assert!(variance(&s, 1).is_some());
    assert_eq!(variance(&s, 3), None);
}

/// Baselined and on plan: every variance is zero.
#[test]
fn variance_is_zero_on_plan() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0}));
    let zero = Variance { start: 0, finish: 0, duration: 0, work: 0, cost: 0 };
    assert_eq!((variance(&s, 1), variance(&s, 2)), (Some(zero), Some(zero)));
}

/// A starts a day late (actual start Tuesday 6, 8:00): A and B start and finish a working day
/// later. Then A grows to 5 days: a day more duration, 8h more of Ann's work at £40 = £320.
#[test]
fn a_late_actual_start_shows_as_slip() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "task.setProgress", json!({"id": 1, "actualStart": "2026-01-06"}));
    let late = Variance { start: D, finish: D, duration: 0, work: 0, cost: 0 };
    assert_eq!((variance(&s, 1), variance(&s, 2)), (Some(late), Some(late)));
    run(&mut s, "task.setDuration", json!({"id": 1, "duration": 5}));
    assert_eq!(variance(&s, 1), Some(Variance { start: D, finish: 2 * D, duration: D, work: D, cost: 32_000 }));
    assert_eq!(variance(&s, 2), Some(Variance { start: 2 * D, finish: 2 * D, duration: 0, work: 0, cost: 0 }));
    // Clearing the baseline blanks the variance again.
    run(&mut s, "baseline.clear", json!({"slot": 0}));
    assert_eq!(variance(&s, 1), None);
}

/// A summary's variance is its rolled-up values' against its baseline.
#[test]
fn a_summarys_variance_rolls_up() {
    let mut s = plan();
    run(&mut s, "task.insert", json!({"name": "Phase", "before": 1, "duration": 1}));
    run(&mut s, "task.indent", json!({"ids": [1, 2]}));
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "task.setDuration", json!({"id": 2, "duration": 3}));
    // Phase (id 3) spans a day longer, finishing a day later; B's work is none.
    assert_eq!(variance(&s, 3), Some(Variance { start: 0, finish: D, duration: D, work: 0, cost: 0 }));
}
