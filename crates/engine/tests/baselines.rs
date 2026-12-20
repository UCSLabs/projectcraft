//! Worked examples: baselines, as Microsoft Project's Set Baseline and Clear Baseline
//! (Project ▸ Set Baseline; https://support.microsoft.com/en-us/office/create-or-update-a-baseline-or-an-interim-plan-in-project-desktop-7e775482-4a0a-4f8e-a9b3-1b6ab0e9e4ea).
//! A baseline is a saved copy of each task's start, finish, duration, work and cost, and each
//! assignment's start, finish, work and cost, in one of eleven slots (Baseline, Baseline1–10).
//! It is copied from the schedule when it is set and never recomputed: it stays put when the plan
//! changes. Baselining selected tasks recalculates their summaries' baselines from their subtasks
//! ("Roll up baselines: To all summary tasks").
//!
//! The project calendar works Monday to Friday, 8:00–12:00 and 13:00–17:00. The project starts on
//! Monday 5 January 2026. The plan, worked out by hand:
//! - 1 Phase (summary of 2 and 3): Mon 5 8:00 – Fri 9 17:00, 5 days.
//! - 2 A, 3 days, fixed cost £100, Sam at 100% and £60/h: Mon 5 8:00 – Wed 7 17:00; work 24h
//!   (1,440 min), cost 24 × £60 + £100 = £1,540.
//! - 3 B, 2 days after A, fixed cost £50: Thu 8 8:00 – Fri 9 17:00; no work, cost £50.
//! - 4 C, 1 day after B: Mon 12 8:00 – 17:00.

use projectcraft_engine::model::{AssignmentBaseline, Baseline, Date, Moment, Project, TaskId};
use projectcraft_engine::{Effect, Session};
use serde_json::{Value, json};

fn date(s: &str) -> Date {
    s.parse().unwrap()
}

fn at(d: &str, h: u16) -> Moment {
    Moment { date: date(d), minute: h * 60 }
}

fn run(s: &mut Session, cmd: &str, params: Value) {
    s.run(cmd, &params).unwrap_or_else(|e| panic!("{cmd} {params}: {e}"));
}

const DAY: i64 = 480;

fn plan() -> Session {
    let mut s = Session::new(Project::new("t", date("2026-01-05")));
    for (name, days) in [("Phase", 1), ("A", 3), ("B", 2), ("C", 1)] {
        run(&mut s, "task.add", json!({"name": name, "duration": days}));
    }
    run(&mut s, "task.indent", json!({"ids": [2, 3]}));
    run(&mut s, "task.setPredecessors", json!({"id": 3, "text": "2"}));
    run(&mut s, "task.setPredecessors", json!({"id": 4, "text": "3"}));
    run(&mut s, "task.setFixedCost", json!({"id": 2, "amount": 10_000}));
    run(&mut s, "task.setFixedCost", json!({"id": 3, "amount": 5_000}));
    run(&mut s, "resource.add", json!({"name": "Sam"}));
    run(&mut s, "resource.set", json!({"id": 1, "standardRate": 6_000}));
    run(&mut s, "assignment.add", json!({"task": 2, "resource": 1}));
    s
}

fn baseline(s: &Session, id: u32, slot: u8) -> Option<Baseline> {
    s.project.task(TaskId(id)).unwrap().baselines.iter().find(|b| b.slot == slot).copied()
}

fn sam_baseline(s: &Session, slot: u8) -> Option<AssignmentBaseline> {
    s.project.assignments.iter().find(|a| a.task == TaskId(2)).unwrap().baselines.iter().find(|b| b.slot == slot).copied()
}

fn b(slot: u8, start: Moment, finish: Moment, duration: i64, work: i64, cost: i64) -> Baseline {
    Baseline { slot, start, finish, duration, work, cost }
}

/// The plan's scheduled values, as a whole-project baseline in `slot` copies them.
fn as_planned(slot: u8) -> [Baseline; 4] {
    [
        b(slot, at("2026-01-05", 8), at("2026-01-09", 17), 5 * DAY, 3 * DAY, 159_000),
        b(slot, at("2026-01-05", 8), at("2026-01-07", 17), 3 * DAY, 3 * DAY, 154_000),
        b(slot, at("2026-01-08", 8), at("2026-01-09", 17), 2 * DAY, 0, 5_000),
        b(slot, at("2026-01-12", 8), at("2026-01-12", 17), DAY, 0, 0),
    ]
}

fn all(s: &Session, slot: u8) -> Vec<Option<Baseline>> {
    (1..=4).map(|id| baseline(s, id, slot)).collect()
}

#[test]
fn a_new_plan_has_no_baseline() {
    let s = plan();
    assert_eq!(all(&s, 0), vec![None; 4]);
    assert!(s.project.baselines_saved.is_empty());
}

#[test]
fn baselining_the_whole_project_copies_every_task_and_assignment() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0, "saved": "2026-01-02"}));
    assert_eq!(all(&s, 0), as_planned(0).map(Some).to_vec());
    assert_eq!(
        sam_baseline(&s, 0),
        Some(AssignmentBaseline { slot: 0, start: at("2026-01-05", 8), finish: at("2026-01-07", 17), work: 3 * DAY, cost: 144_000 })
    );
    assert_eq!(s.project.baselines_saved.get(&0), Some(&date("2026-01-02")));
    // The baseline moves no task: the same schedule, but for the variance it now gives.
    let mut after = s.schedule.as_ref().unwrap().clone();
    after.tasks.values_mut().for_each(|d| d.variance = None);
    assert_eq!(&after, plan().schedule.as_ref().unwrap());
}

#[test]
fn a_baseline_never_changes_when_the_schedule_changes() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "task.setDuration", json!({"id": 2, "duration": 5}));
    run(&mut s, "task.setFixedCost", json!({"id": 3, "amount": 9_999}));
    run(&mut s, "project.setStart", json!({"date": "2026-02-02"}));
    assert_eq!(all(&s, 0), as_planned(0).map(Some).to_vec());
    assert_eq!(sam_baseline(&s, 0).map(|b| (b.work, b.cost)), Some((3 * DAY, 144_000)));
}

#[test]
fn a_task_added_after_baselining_has_no_baseline() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "task.add", json!({"name": "D", "duration": 2}));
    assert_eq!(baseline(&s, 5, 0), None);
    assert!(s.project.task(TaskId(5)).unwrap().baselines.is_empty());
}

/// A grows to 5 days (Mon 5 – Fri 9), so B moves to Mon 12 – Tue 13. Baselining B alone takes
/// its new dates; A keeps its old baseline; Phase is recalculated from its subtasks' baselines:
/// Mon 5 8:00 (A's) to Tue 13 17:00 (B's), 7 working days; work and cost their sums (A's
/// baseline £1,540 and 24h, not its current £2,500 and 40h). C, not selected, is untouched.
#[test]
fn baselining_selected_tasks_recalculates_their_summaries() {
    let mut s = plan();
    let [phase, a, _, c] = as_planned(1);
    run(&mut s, "baseline.set", json!({"slot": 1}));
    run(&mut s, "task.setDuration", json!({"id": 2, "duration": 5}));
    run(&mut s, "baseline.set", json!({"slot": 1, "tasks": [3]}));
    assert_eq!(baseline(&s, 3, 1), Some(b(1, at("2026-01-12", 8), at("2026-01-13", 17), 2 * DAY, 0, 5_000)));
    assert_eq!(baseline(&s, 2, 1), Some(a));
    assert_eq!(baseline(&s, 1, 1), Some(b(1, phase.start, at("2026-01-13", 17), 7 * DAY, 3 * DAY, 159_000)));
    assert_eq!(baseline(&s, 4, 1), Some(c));
}

/// Into an empty slot, only the selected tasks get one; their summary is rolled up from them.
#[test]
fn baselining_selected_tasks_into_an_empty_slot_leaves_the_rest_blank() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 2, "tasks": [3]}));
    let b3 = b(2, at("2026-01-08", 8), at("2026-01-09", 17), 2 * DAY, 0, 5_000);
    assert_eq!(all(&s, 2), vec![Some(b3), None, Some(b3), None]);
    assert_eq!(sam_baseline(&s, 2), None);
}

#[test]
fn overwriting_a_slot_takes_the_new_schedule_and_is_destructive() {
    let mut s = plan();
    let set0 = json!({"slot": 0});
    assert_eq!(s.effect("baseline.set", &set0), Some(Effect::Edit), "an empty slot");
    run(&mut s, "baseline.set", set0.clone());
    assert_eq!(s.effect("baseline.set", &set0), Some(Effect::Destructive), "a slot in use");
    assert_eq!(s.effect("baseline.set", &json!({"slot": 3})), Some(Effect::Edit));
    assert_eq!(s.effect("baseline.set", &json!({"slot": 0, "tasks": [4]})), Some(Effect::Destructive));
    assert_eq!(s.effect("baseline.clear", &set0), Some(Effect::Destructive));
    assert_eq!(s.effect("task.add", &json!({})), Some(Effect::Edit));
    assert_eq!(s.effect("no.such", &json!({})), None);
    run(&mut s, "task.setDuration", json!({"id": 4, "duration": 2}));
    run(&mut s, "baseline.set", set0);
    assert_eq!(baseline(&s, 4, 0), Some(b(0, at("2026-01-12", 8), at("2026-01-13", 17), 2 * DAY, 0, 0)));
}

#[test]
fn clearing_a_slot_for_the_whole_project_keeps_the_other_slots() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0, "saved": "2026-01-02"}));
    run(&mut s, "baseline.set", json!({"slot": 1, "saved": "2026-01-03"}));
    run(&mut s, "baseline.clear", json!({"slot": 0}));
    assert_eq!(all(&s, 0), vec![None; 4]);
    assert_eq!(sam_baseline(&s, 0), None);
    assert_eq!(all(&s, 1), as_planned(1).map(Some).to_vec());
    assert_eq!(s.project.baselines_saved.keys().copied().collect::<Vec<_>>(), vec![1]);
}

#[test]
fn clearing_a_slot_for_selected_tasks_clears_only_them() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 1, "saved": "2026-01-03"}));
    run(&mut s, "baseline.clear", json!({"slot": 1, "tasks": [2, 4]}));
    let [phase, _, b3, _] = as_planned(1);
    assert_eq!(all(&s, 1), vec![Some(phase), None, Some(b3), None]);
    assert_eq!(sam_baseline(&s, 1), None, "A's assignment goes with it");
    assert!(s.project.baselines_saved.contains_key(&1), "the slot still holds tasks");
    run(&mut s, "baseline.clear", json!({"slot": 1, "tasks": [1, 3]}));
    assert!(s.project.baselines_saved.is_empty(), "nothing left in the slot");
}

#[test]
fn there_are_eleven_slots() {
    let mut s = plan();
    for slot in 0..=10 {
        run(&mut s, "baseline.set", json!({"slot": slot}));
    }
    for id in 1..=4 {
        let slots: Vec<u8> = s.project.task(TaskId(id)).unwrap().baselines.iter().map(|b| b.slot).collect();
        assert_eq!(slots, (0..=10).collect::<Vec<u8>>());
    }
    let before = s.project.clone();
    assert!(s.run("baseline.set", &json!({"slot": 11})).is_err());
    assert_eq!(s.project, before);
}

#[test]
fn setting_and_clearing_are_one_undo_step_each() {
    let mut s = plan();
    let start = s.project.clone();
    run(&mut s, "baseline.set", json!({"slot": 0}));
    let set = s.project.clone();
    run(&mut s, "baseline.clear", json!({"slot": 0}));
    assert_eq!(s.project, start);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.project, set);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.project, start);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.project, set);
}

#[test]
fn a_change_that_changes_nothing_adds_no_undo_step() {
    let mut s = Session::new(Project::new("t", date("2026-01-05")));
    run(&mut s, "task.add", json!({"name": "A"}));
    run(&mut s, "baseline.clear", json!({"slot": 0}));
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "baseline.set", json!({"slot": 0}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.project.tasks[0].baselines.is_empty());
    run(&mut s, "edit.undo", json!({}));
    assert!(s.project.tasks.is_empty());
    assert!(!s.can_undo());
}

#[test]
fn baselines_survive_a_save_and_open() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0, "saved": "2026-01-02"}));
    run(&mut s, "baseline.set", json!({"slot": 10, "tasks": [3]}));
    let text = s.save_json().unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["baselines_saved"], json!({"0": "2026-01-02"}));
    assert_eq!(
        v["tasks"][3]["baselines"],
        json!([{"slot": 0, "start": {"date": "2026-01-12", "minute": 480}, "finish": {"date": "2026-01-12", "minute": 1020}, "duration": 480, "work": 0, "cost": 0}])
    );
    assert_eq!(Session::load_json(&text).unwrap().project, s.project);
}

#[test]
fn a_plan_without_tracking_data_saves_as_before() {
    let text = plan().save_json().unwrap();
    for field in ["baselines", "milestone", "actual_start", "actual_finish", "actual_duration"] {
        assert!(!text.contains(field), "{field} written for a plan without it");
    }
}

/// A file from before tracking (format 2) loads with none.
#[test]
fn a_format_2_file_loads() {
    let mut v: Value = serde_json::from_str(&plan().save_json().unwrap()).unwrap();
    v["format_version"] = json!(2);
    let s = Session::load_json(&v.to_string()).unwrap();
    assert_eq!(s.project, plan().project);
}

#[test]
fn actual_fields_and_the_milestone_mark_survive_a_save_and_open() {
    let mut p = plan().project;
    let t = p.task_mut(TaskId(2)).unwrap();
    t.milestone = Some(true);
    t.actual_start = Some(at("2026-01-05", 8));
    t.actual_finish = Some(at("2026-01-07", 17));
    t.actual_duration = 3 * DAY;
    p.task_mut(TaskId(4)).unwrap().milestone = Some(false);
    let s = Session::new(p);
    let text = s.save_json().unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((v["tasks"][1]["milestone"].clone(), v["tasks"][1]["actual_duration"].clone()), (json!(true), json!(1440)));
    assert_eq!(v["tasks"][1]["actual_start"], json!({"date": "2026-01-05", "minute": 480}));
    assert_eq!(v["tasks"][3]["milestone"], json!(false));
    assert_eq!(Session::load_json(&text).unwrap().project, s.project);
}

/// A damaged or hostile file's tracking fields are refused on load, never a panic.
#[test]
fn bad_tracking_fields_in_a_file_are_refused() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0, "saved": "2026-01-02"}));
    let good: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
    let edits: &[(&str, Value)] = &[
        ("/tasks/0/baselines/0/slot", json!(11)),
        ("/tasks/0/baselines/0/slot", json!(-1)),
        ("/tasks/0/baselines/0/duration", json!(-5)),
        ("/tasks/0/baselines/0/duration", json!(i64::MAX)),
        ("/tasks/0/baselines/0/work", json!(-1)),
        ("/tasks/0/baselines/0/cost", json!(-1)),
        ("/tasks/0/baselines/0/start/minute", json!(1441)),
        ("/tasks/0/baselines/0/finish", json!({"date": "2026-01-01", "minute": 0})),
        ("/tasks/0/baselines/0/start", json!("2026-01-05")),
        ("/assignments/0/baselines/0/slot", json!(12)),
        ("/assignments/0/baselines/0/work", json!(-1)),
        ("/assignments/0/baselines/0/finish/minute", json!(5000)),
        ("/baselines_saved", json!({"11": "2026-01-02"})),
        ("/baselines_saved", json!({"x": "2026-01-02"})),
        ("/tasks/1/actual_duration", json!(-1)),
        ("/tasks/1/actual_duration", json!(i64::MAX)),
        ("/tasks/1/actual_start", json!({"date": "2026-01-05", "minute": 2000})),
        ("/tasks/1/actual_finish", json!({"date": "2026-01-05", "minute": 600})),
        ("/tasks/1/milestone", json!("yes")),
    ];
    for (path, value) in edits {
        let mut v = good.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        v.pointer_mut(parent).unwrap().as_object_mut().unwrap().insert(key.into(), value.clone());
        assert!(Session::load_json(&v.to_string()).is_err(), "{path} = {value} was accepted");
    }
    // Two baselines in one slot, and an actual finish before the actual start.
    let mut v = good.clone();
    let first = v["tasks"][0]["baselines"][0].clone();
    v["tasks"][0]["baselines"].as_array_mut().unwrap().push(first);
    assert!(Session::load_json(&v.to_string()).is_err());
    let mut v = good.clone();
    v["tasks"][1]["actual_start"] = json!({"date": "2026-01-06", "minute": 480});
    v["tasks"][1]["actual_finish"] = json!({"date": "2026-01-05", "minute": 1020});
    assert!(Session::load_json(&v.to_string()).is_err());
}

#[test]
fn bad_params_are_refused_and_change_nothing() {
    let mut s = plan();
    run(&mut s, "baseline.set", json!({"slot": 0}));
    let before = s.project.clone();
    for cmd in ["baseline.set", "baseline.clear"] {
        for bad in [
            json!({}),
            json!({"slot": -1}),
            json!({"slot": 11}),
            json!({"slot": "0"}),
            json!({"slot": 1.5}),
            json!({"slot": 0, "tasks": [99]}),
            json!({"slot": 0, "tasks": [2, 99]}),
            json!({"slot": 0, "tasks": []}),
            json!({"slot": 0, "tasks": [0]}),
            json!({"slot": 0, "tasks": "2"}),
            json!({"slot": 0, "tasks": [-2]}),
            json!({"slot": 0, "task": 2}),
        ] {
            assert!(s.run(cmd, &bad).is_err(), "{cmd} {bad}");
            assert_eq!(s.project, before, "{cmd} {bad}");
        }
    }
    for bad in [json!({"slot": 1, "saved": "2026-02-30"}), json!({"slot": 1, "saved": 20260102}), json!({"slot": 1, "saved": null})] {
        assert!(s.run("baseline.set", &bad).is_err(), "{bad}");
        assert_eq!(s.project, before, "{bad}");
    }
}
