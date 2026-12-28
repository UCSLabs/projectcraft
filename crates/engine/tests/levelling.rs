//! Worked examples: Level All and Clear Leveling as commands.
//!
//! Source: Microsoft's "Level resource assignments"
//! (https://support.microsoft.com/en-US/project/distribute-project-work-evenly-level-resource-assignments):
//! levelling resolves overallocation by delaying tasks (ProjectCraft never splits them); it looks
//! for overallocation day by day; the Standard order examines predecessors, slack, dates,
//! priority and constraints; priority runs to 1000, default 500, a lower priority is delayed
//! first and 1000 is not levelled; levelling values are cleared before levelling; Clear Leveling
//! removes them.
//!
//! The default calendar works Monday to Friday, 8 hours a day. The sample project starts on
//! Monday 2 November 2026. Every date is worked out by hand first.

use projectcraft_engine::model::{DEFAULT_PRIORITY, Project, ResourceType, TaskId, Units};
use projectcraft_engine::{Session, sample};
use serde_json::json;

fn dates(s: &Session, id: u32) -> (String, String) {
    let d = s.schedule.as_ref().unwrap().tasks[&TaskId(id)];
    (d.start.to_string(), d.finish.to_string())
}

fn over(s: &Session) -> Vec<String> {
    let u = s.usage().unwrap();
    u.resources.iter().filter(|r| r.is_overallocated()).map(|r| s.project.resource(r.id).unwrap().name.clone()).collect()
}

/// The sample: Priya Shah works half time on "Survey the new floor" (3 days, 2 days of slack)
/// and full time on "Order furniture" (1 day, critical), both from Wednesday 4 November: 150%.
/// Levelling delays the survey, which has the slack, by a day, and the cabling after it. Tom
/// Okafor, 50% on the survey and the cabling, is never over: he begins the survey on Wednesday all
/// the same, unless levelling moves tasks whole. The Removals crew's 300% on Move day
/// is within its Max Units.
#[test]
fn level_all_delays_the_task_with_slack_in_one_undo_step() {
    let mut s = sample();
    assert_eq!(over(&s), vec!["Priya Shah"]);
    assert_eq!(dates(&s, 2), ("2026-11-04".into(), "2026-11-06".into()));
    let before = s.project.clone();
    let finish = s.schedule.as_ref().unwrap().finish;
    s.run("project.level", &json!({})).unwrap();
    assert!(over(&s).is_empty());
    assert_eq!(dates(&s, 2), ("2026-11-04".into(), "2026-11-09".into()));
    let waits: Vec<i64> = s.project.assignments.iter().filter(|a| a.task == TaskId(2)).map(|a| a.leveling_delay).collect();
    assert_eq!((waits, s.project.task(TaskId(2)).unwrap().leveling_delay), (vec![480, 0], 0));
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.run("project.level", &json!({"tasks": []})).is_err(), "none named is not all of them");
    s.run("project.level", &json!({"individualAssignments": false})).unwrap();
    assert!(over(&s).is_empty());
    assert_eq!(dates(&s, 3), ("2026-11-04".into(), "2026-11-04".into()), "the critical task stays");
    assert_eq!(dates(&s, 2), ("2026-11-05".into(), "2026-11-09".into()));
    assert_eq!(dates(&s, 5), ("2026-11-10".into(), "2026-11-16".into()), "its successor moves with it");
    assert_eq!(s.schedule.as_ref().unwrap().finish, finish, "within slack: the finish holds");
    let report = s.level_report().unwrap();
    assert_eq!(report.delayed, vec![TaskId(2)]);
    assert_eq!(report.text(&s.project), "Levelling delayed 1 task.");
    // One undo step.
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.project, before);
    s.run("edit.redo", &json!({})).unwrap();
    // Clear Leveling: one undo step back to the plan as it was.
    s.run("project.clearLeveling", &json!({})).unwrap();
    assert_eq!(s.project, before);
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(dates(&s, 2).0, "2026-11-05");
}

/// Priority 1000 on the survey: it can't be delayed, so the furniture order is, though it is
/// critical, and the plan finishes a day later.
#[test]
fn priority_is_a_command_and_1000_is_never_levelled() {
    let mut s = sample();
    assert_eq!(s.project.task(TaskId(2)).unwrap().priority, DEFAULT_PRIORITY);
    s.run("task.setPriority", &json!({"id": 2, "priority": 1000})).unwrap();
    s.run("project.level", &json!({})).unwrap();
    assert_eq!(s.level_report().unwrap().delayed, vec![TaskId(3)]);
    assert_eq!(dates(&s, 2).0, "2026-11-04");
    // Priya is half time on the survey until Friday: the order waits for Monday 9 November.
    assert_eq!(dates(&s, 3).0, "2026-11-09");
    assert_eq!(s.schedule.as_ref().unwrap().finish.to_string(), "2026-11-25");
    assert!(over(&s).is_empty());
    for bad in [json!({"id": 2, "priority": 1001}), json!({"id": 2, "priority": -1}), json!({"id": 99, "priority": 5})] {
        assert!(s.run("task.setPriority", &bad).is_err(), "{bad}");
    }
}

/// The Leveling Delay can be typed too, and saved; the scheduler adds it after the links.
#[test]
fn a_typed_leveling_delay_moves_the_task_and_is_saved() {
    let mut s = sample();
    s.run("task.setLevelingDelay", &json!({"id": 5, "delay": "1d"})).unwrap();
    assert_eq!(dates(&s, 5).0, "2026-11-10");
    s.run("task.setLevelingDelay", &json!({"id": 5, "delay": 0})).unwrap();
    assert_eq!(dates(&s, 5).0, "2026-11-09");
    s.run("task.setLevelingDelay", &json!({"id": 5, "delay": "4h"})).unwrap();
    let saved = Session::load_json(&s.save_json().unwrap()).unwrap();
    assert_eq!(saved.project.task(TaskId(5)).unwrap().leveling_delay, 240);
    assert_eq!(saved.schedule, s.schedule);
    // Calendar time: 3 days from Monday the 9th, shown as typed.
    s.run("task.setLevelingDelay", &json!({"id": 5, "delay": "3ed"})).unwrap();
    assert_eq!(dates(&s, 5).0, "2026-11-12");
    assert!(s.project.task(TaskId(5)).unwrap().leveling_elapsed);
    s.run("project.clearLeveling", &json!({})).unwrap();
    assert_eq!(dates(&s, 5).0, "2026-11-09");
    // A summary is never delayed itself.
    s.run("task.indent", &json!({"ids": [3]})).unwrap();
    assert!(s.run("task.setLevelingDelay", &json!({"id": 2, "delay": 1})).is_err());
}

/// A plan nothing can level: Tom Okafor at 100% on a task when his Max Units are 50%. Level All
/// still runs, changes nothing, and says what is left.
#[test]
fn a_plan_that_cannot_be_levelled_says_so_and_changes_nothing() {
    let mut s = sample();
    s.run("assignment.setUnits", &json!({"task": 5, "resource": 2, "units": "100%"})).unwrap();
    s.run("task.setPriority", &json!({"id": 3, "priority": 1000})).unwrap();
    s.run("task.setPriority", &json!({"id": 2, "priority": 1000})).unwrap();
    let before = s.project.clone();
    let undo = s.can_undo();
    s.run("project.level", &json!({})).unwrap();
    assert_eq!(s.project, before);
    assert_eq!(s.can_undo(), undo);
    let text = s.level_report().unwrap().text(&s.project);
    assert_eq!(text, "Levelling delayed no task. Still overallocated: Priya Shah (from 2026-11-04), Tom Okafor (from 2026-11-09).");
}

/// Two days ending on Friday 9 January, delayed a day, and an As Soon As Possible day beside them: the
/// plan starts on Wednesday, and without the delay on Thursday.
#[test]
fn the_plan_without_levelling_starts_where_clearing_it_would() {
    let mut p = projectcraft_engine::model::Project::new("t", "2026-01-05".parse().unwrap());
    let long = p.add_task("Long", 960).unwrap();
    let short = p.add_task("Short", 480).unwrap();
    let mut s = projectcraft_engine::Session::new(p);
    s.run("project.setFinish", &json!({"date": "2026-01-09"})).unwrap();
    s.run("task.setConstraint", &json!({"id": short.0, "type": "ASAP"})).unwrap();
    s.run("task.setLevelingDelay", &json!({"id": long.0, "delay": "1d"})).unwrap();
    let shown = s.unlevelled().clone();
    let levelled = s.project.start;
    s.run("project.clearLeveling", &json!({})).unwrap();
    assert_eq!((levelled.to_string(), s.project.start.to_string()), ("2026-01-07".into(), "2026-01-08".into()));
    for (id, d) in &s.schedule.as_ref().unwrap().tasks {
        assert_eq!(shown[id], (d.start_at, d.finish_at), "{id}");
    }
}

/// Turning Automatic on levels once, as Level All would, in the same undo step; from then on so does
/// an edit that leaves an overallocation. Here, giving the furniture order a day more.
#[test]
fn an_automatic_plan_is_levelled_with_each_edit_in_one_undo_step() {
    let mut by_hand = sample();
    by_hand.run("project.level", &json!({})).unwrap();
    let mut s = sample();
    let first = s.project.clone();
    s.run("project.setLeveling", &json!({"automatic": true})).unwrap();
    assert!(over(&s).is_empty() && s.auto_levelled().is_some());
    assert_eq!(s.project.assignments, by_hand.project.assignments);
    let on = s.project.clone();

    s.run("task.setDuration", &json!({"id": 3, "duration": 2})).unwrap();
    assert!(over(&s).is_empty());
    assert_eq!(s.auto_levelled().unwrap().text(&s.project), "Levelling delayed 1 task.");
    by_hand.run("task.setDuration", &json!({"id": 3, "duration": 2})).unwrap();
    by_hand.run("project.level", &json!({})).unwrap();
    assert_eq!(s.schedule.as_ref().unwrap().tasks, by_hand.schedule.as_ref().unwrap().tasks, "the dates Level All gives");
    let edited = s.project.clone();

    // Undo and redo put back what was, and level nothing.
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.project, on);
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!((&s.project, over(&s)), (&first, vec!["Priya Shah".to_owned()]));
    s.run("edit.redo", &json!({})).unwrap();
    s.run("edit.redo", &json!({})).unwrap();
    assert!(s.project == edited && s.auto_levelled().is_none());
}

/// A plan saved with Automatic on and too much to do opens as it was saved. How it is shown levels
/// nothing; an edit does.
#[test]
fn opening_or_showing_an_automatic_plan_does_not_level_it() {
    let mut p = sample().project;
    p.leveling.automatic = true;
    let mut s = Session::load_json(&Session::new(p).save_json().unwrap()).unwrap();
    assert!(s.project.leveling.automatic);
    s.run("view.setGroup", &json!({"by": [{"field": "Critical"}]})).unwrap();
    assert_eq!(over(&s), vec!["Priya Shah"]);
    s.run("task.add", &json!({"name": "Snag list"})).unwrap();
    assert!(over(&s).is_empty());
}

/// Nothing can be moved: the edit stands, a typed delay stays, and what is left is said.
#[test]
fn an_edit_stands_when_levelling_cannot_settle_it() {
    let mut s = sample();
    for id in [2, 3] {
        s.run("task.setPriority", &json!({"id": id, "priority": 1000})).unwrap();
    }
    s.run("task.setLevelingDelay", &json!({"id": 5, "delay": "1d"})).unwrap();
    s.run("project.setLeveling", &json!({"automatic": true})).unwrap();
    s.run("task.rename", &json!({"id": 5, "name": "Cabling"})).unwrap();
    let t = s.project.task(TaskId(5)).unwrap();
    assert_eq!((t.name.as_str(), t.leveling_delay), ("Cabling", 480));
    assert_eq!(s.auto_levelled().unwrap().text(&s.project), "Levelling delayed no task. Still overallocated: Priya Shah (from 2026-11-04).");
}

/// The plan keeps its options, and Level All uses them unless told otherwise. One without any is as before.
#[test]
fn the_plan_keeps_its_leveling_options() {
    let mut s = sample();
    assert!(!s.save_json().unwrap().contains("leveling\""), "none are written");
    let options = json!({"order": "ID Only", "withinSlack": true, "individualAssignments": false, "start": "2026-11-02", "resources": [1]});
    s.run("project.setLeveling", &options).unwrap();
    assert!(!s.project.leveling.automatic && over(&s) == vec!["Priya Shah"], "off unless asked for");
    let mut s = Session::load_json(&s.save_json().unwrap()).unwrap();
    let kept = s.project.leveling.clone();
    assert!(kept.whole_tasks && kept.within_slack && kept.from.is_some() && kept.resources.len() == 1);
    let mut told = sample();
    told.run("project.level", &options).unwrap();
    s.run("project.level", &json!({})).unwrap();
    assert_eq!((&s.project.tasks, &s.project.assignments), (&told.project.tasks, &told.project.assignments));
    assert!(s.run("project.setLeveling", &json!({"start": "2026-11-02", "finish": "2026-11-01"})).is_err());
    assert!(s.run("project.setLeveling", &json!({"resources": [99]})).is_err());
    assert_eq!(s.project.leveling, kept);
    // Its one resource gone, every one is levelled again.
    s.run("resource.delete", &json!({"ids": [1]})).unwrap();
    assert!(s.project.leveling.resources.is_empty() && s.save_json().is_ok_and(|t| Session::load_json(&t).is_ok()));
}

/// Two tasks clash only because of a delay typed on one: clearing it settles them, as Level All would.
#[test]
fn a_typed_delay_that_makes_the_clash_is_cleared() {
    let mut p = Project::new("Shed", "2026-01-05".parse().unwrap());
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    for name in ["Base", "Walls"] {
        let id = p.add_task(name, 480).unwrap();
        p.assign(id, ann, None).unwrap();
    }
    let mut s = Session::new(p);
    s.run("task.setConstraint", &json!({"id": 2, "type": "SNET", "date": "2026-01-06"})).unwrap();
    s.run("project.setLeveling", &json!({"automatic": true})).unwrap();
    s.run("task.setLevelingDelay", &json!({"id": 1, "delay": "1d"})).unwrap();
    assert!(over(&s).is_empty() && s.auto_levelled().unwrap().still_over.is_empty());
    assert_eq!((dates(&s, 1).0, dates(&s, 2).0), ("2026-01-05".into(), "2026-01-06".into()));
}

/// What isn't a resource's number is refused, never taken as every resource.
#[test]
fn malformed_resources_to_level_are_refused() {
    let mut s = sample();
    let before = s.project.clone();
    for bad in [json!(["1"]), json!([1, -1]), json!([4_294_967_296_u64]), json!([null])] {
        for id in ["project.setLeveling", "project.level"] {
            assert!(s.run(id, &json!({"resources": bad})).is_err(), "{id} {bad}");
        }
    }
    assert_eq!(s.project, before);
}

/// An inserted plan's person chosen for levelling goes with the plan, and the file still opens.
#[test]
fn an_inserted_plan_taken_out_leaves_no_one_to_level() {
    let other = sample();
    let mut p = Project::new("Master", "2026-11-02".parse().unwrap());
    p.add_task("Own", 480).unwrap();
    p.insert_project("Other.projectcraft", (&other.project, other.schedule.as_ref().unwrap()), None).unwrap();
    let theirs = p.resources.iter().find(|r| r.details.from.is_some()).unwrap().id;
    let top = p.tasks[1].id;
    let mut s = Session::new(p);
    s.run("project.setLeveling", &json!({"resources": [theirs]})).unwrap();
    s.run("task.delete", &json!({"ids": [top]})).unwrap();
    assert!(s.project.resources.is_empty() && s.project.leveling.resources.is_empty());
    Session::load_json(&s.save_json().unwrap()).unwrap();
}

/// One person at 200% on one task is over wherever it goes: clearing the delay typed on it gains nothing.
#[test]
fn a_typed_delay_stays_when_clearing_it_only_moves_the_clash() {
    let mut p = Project::new("Shed", "2026-01-05".parse().unwrap());
    let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
    let base = p.add_task("Base", 480).unwrap();
    p.assign(base, ann, Some(Units::Work(20_000))).unwrap();
    let mut s = Session::new(p);
    s.run("task.setLevelingDelay", &json!({"id": 1, "delay": "1d"})).unwrap();
    s.run("project.setLeveling", &json!({"automatic": true})).unwrap();
    assert_eq!(dates(&s, 1).0, "2026-01-06");
    assert_eq!(s.auto_levelled().unwrap().text(&s.project), "Levelling delayed no task. Still overallocated: Ann (from 2026-01-06).");
}
