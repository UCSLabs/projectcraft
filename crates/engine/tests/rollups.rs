//! Worked examples: summary % complete, actual and remaining work and cost, rolled up to the
//! summary and the project, to the penny.
//!
//! Sources: Microsoft's "% Complete fields"
//! (https://support.microsoft.com/en-US/project/percent-complete-fields): "Percent Complete =
//! (Actual Duration / Duration) * 100", and "changes to a task's percent complete value affect the
//! actual work value". A summary's % complete is its subtasks' actual durations over their
//! durations. Accrue At (Microsoft's Resource.AccrueAt: "Start: costs are accrued as soon as the
//! task assignment starts"; "End: costs are not accrued until the remaining work is zero";
//! "Prorated: costs accrue as work is scheduled to occur and as actual work is reported"). Fixed
//! costs accrue prorated (Project's default Fixed Cost Accrual); a cost per use as soon as the
//! assignment starts.
//!
//! Project start Monday 5 January 2026, 8 hours a day, in pounds. Resources: Ann £40.01/h and
//! £10 a use (Prorated), Bob £30/h (Start), Cy £20/h (End), Concrete £50 a ton and £5 a use
//! (Prorated), Travel a cost resource. Phase (summary) over A (4 days: Ann, 3 tons of Concrete,
//! £333.33 of Travel, £100 fixed cost) → B (2 days: Bob, Cy at 50%); C (4 days: Ann) on its own.
//! Every figure worked by hand first.

use projectcraft_engine::Session;
use projectcraft_engine::model::{Amounts, Date, Project, ResourceId, TaskDates, TaskId};
use serde_json::{Value, json};

const D: i64 = 480;

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.run(cmd, &params).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
}

fn dates(s: &Session, id: u32) -> TaskDates {
    s.schedule.as_ref().unwrap().tasks[&TaskId(id)]
}

fn amounts(s: &Session, id: u32) -> Amounts {
    dates(s, id).amounts
}

fn assignment(s: &Session, task: u32, resource: u32) -> Amounts {
    s.schedule.as_ref().unwrap().assignment_amounts.get(&(TaskId(task), ResourceId(resource))).copied().unwrap()
}

/// (work, actual work, remaining work, cost, actual cost, remaining cost).
fn six(a: Amounts) -> (i64, i64, i64, i64, i64, i64) {
    (a.work, a.actual_work, a.remaining_work, a.cost, a.actual_cost, a.remaining_cost)
}

fn plan() -> Session {
    let mut s = Session::new(Project::new("t", "2026-01-05".parse::<Date>().unwrap()));
    for (i, r) in (1..).zip([
        json!({"name": "Ann", "standardRate": 4001, "costPerUse": 1000}),
        json!({"name": "Bob", "standardRate": 3000, "accrueAt": "Start"}),
        json!({"name": "Cy", "standardRate": 2000, "accrueAt": "End"}),
        json!({"name": "Concrete", "type": "Material", "materialLabel": "tons", "standardRate": 5000, "costPerUse": 500}),
        json!({"name": "Travel", "type": "Cost"}),
    ]) {
        let kind = r.get("type").cloned().unwrap_or(json!("Work"));
        run(&mut s, "resource.add", json!({"name": r["name"], "type": kind}));
        let mut set = r.as_object().unwrap().clone();
        set.remove("name");
        set.remove("type");
        set.insert("id".into(), json!(i));
        run(&mut s, "resource.set", Value::Object(set));
    }
    for (name, days) in [("Phase", 1), ("A", 4), ("B", 2), ("C", 4)] {
        run(&mut s, "task.add", json!({"name": name, "duration": days}));
    }
    run(&mut s, "task.indent", json!({"ids": [2, 3]}));
    run(&mut s, "task.setPredecessors", json!({"id": 3, "text": "2"}));
    run(&mut s, "task.setResourceNames", json!({"id": 2, "text": "Ann, Concrete[3 tons], Travel[£333.33]"}));
    run(&mut s, "task.setFixedCost", json!({"id": 2, "amount": 10_000}));
    run(&mut s, "task.setResourceNames", json!({"id": 3, "text": "Bob, Cy[50%]"}));
    run(&mut s, "task.setResourceNames", json!({"id": 4, "text": "Ann"}));
    s
}

/// Before any progress: nothing done, everything remaining; the costs are the M2 costs.
#[test]
fn before_progress_everything_remains() {
    let s = plan();
    // A: 32h × £40.01 + £10 = £1,290.32; 3 tons × £50 + £5 = £155; £333.33; £100 fixed.
    assert_eq!(six(amounts(&s, 2)), (32 * 60, 0, 32 * 60, 187_865, 0, 187_865));
    assert_eq!(s.project.cost_by_task(None)[&TaskId(2)], 187_865, "the same cost as the Cost column");
    let t = s.schedule.as_ref().unwrap().totals;
    assert_eq!(six(t), (88 * 60, 0, 88 * 60, 380_897, 0, 380_897));
    assert_eq!(t.cost, s.project.total_cost(None));
    assert_eq!(dates(&s, 1).percent_complete, 0);
}

/// A at 30% (576 of its 1,920 minutes), B at 50% (a day of 2).
#[test]
fn actual_and_remaining_work_and_cost_to_the_penny() {
    let mut s = plan();
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 30}));
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 50}));
    // Ann on A: 30% of 32h is 9.6h (576 minutes) × £40.01 = £384.096, to £384.10, plus her £10
    // fee, which accrues as soon as she starts.
    assert_eq!(six(assignment(&s, 2, 1)), (1920, 576, 1344, 129_032, 39_410, 89_622));
    // Concrete: 30% of 3 tons is 0.9 tons (90 hundredths) × £50 = £45, plus its £5 a use.
    assert_eq!(six(assignment(&s, 2, 4)), (300, 90, 210, 15_500, 5_000, 10_500));
    // Travel, prorated: 30% of £333.33 is £99.999, to £100.00. Its work is nothing.
    assert_eq!(six(assignment(&s, 2, 5)), (0, 0, 0, 33_333, 10_000, 23_333));
    // A: the work of its work resources only; £100 fixed cost × 30% = £30.
    assert_eq!(six(amounts(&s, 2)), (1920, 576, 1344, 187_865, 57_410, 130_455));
    // Bob accrues at the start: all £480 the moment B starts. Cy at the end: nothing until B is
    // complete, though half his work is done.
    assert_eq!(six(assignment(&s, 3, 2)), (960, 480, 480, 48_000, 48_000, 0));
    assert_eq!(six(assignment(&s, 3, 3)), (480, 240, 240, 16_000, 0, 16_000));
    assert_eq!(six(amounts(&s, 3)), (1440, 720, 720, 64_000, 48_000, 16_000));
    // The summary: its subtasks' sums. The project: every task once.
    assert_eq!(six(amounts(&s, 1)), (3360, 1296, 2064, 251_865, 105_410, 146_455));
    assert_eq!(six(s.schedule.as_ref().unwrap().totals), (5280, 1296, 3984, 380_897, 105_410, 275_487));
    // B complete: Cy's £160 accrues.
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 100}));
    assert_eq!(six(assignment(&s, 3, 3)), (480, 480, 0, 16_000, 16_000, 0));
    assert_eq!(six(amounts(&s, 3)), (1440, 1440, 0, 64_000, 64_000, 0));
}

/// Summary % complete is weighted by duration: (576 + 480) of (1,920 + 960) minutes is 36.67%,
/// shown as 37; its actual duration is that share of its 6-day span. Read-only: refused.
#[test]
fn summary_percent_complete_is_weighted_by_duration() {
    let mut s = plan();
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 30}));
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 50}));
    let p = dates(&s, 1);
    assert_eq!((p.percent_complete, p.actual_duration, p.remaining_duration), (37, 1056, 6 * D - 1056));
    // Not a plain average of 30 and 50 (which would be 40).
    assert!(s.run("task.setProgress", &json!({"id": 1, "percent": 50})).is_err(), "a summary's % is calculated");
    // A summary is 100% only when every subtask is complete.
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 100}));
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 99}));
    assert_eq!(dates(&s, 1).percent_complete, 99);
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 100}));
    assert_eq!((dates(&s, 1).percent_complete, dates(&s, 1).remaining_duration), (100, 0));
}

/// A summary's own fixed cost accrues with the summary's % complete; a material on a task with
/// progress follows it; the project totals count each task once.
#[test]
fn a_summarys_own_fixed_cost_follows_its_percent() {
    let mut s = plan();
    run(&mut s, "task.setFixedCost", json!({"id": 1, "amount": 2_885}));
    run(&mut s, "task.setProgress", json!({"id": 2, "percent": 30}));
    run(&mut s, "task.setProgress", json!({"id": 3, "percent": 50}));
    // £28.85 × 1056/2880 = £10.578..., to £10.58.
    let p = amounts(&s, 1);
    assert_eq!((p.cost, p.actual_cost), (251_865 + 2_885, 105_410 + 1_058));
    assert_eq!(s.schedule.as_ref().unwrap().totals.actual_cost, 105_410 + 1_058);
}
