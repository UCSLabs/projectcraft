//! A task added on given days, as one drawn on the Gantt Chart is.
use projectcraft_engine::Session;
use projectcraft_engine::model::Constraint;
use serde_json::json;

#[test]
fn a_task_added_on_its_days() {
    let mut s = projectcraft_engine::sample();
    let days = json!({"name": "Snag list", "start": "2026-11-05", "finish": "2026-11-10"});
    s.run("task.add", &days).unwrap();
    let dates = |s: &Session| {
        let t = s.project.tasks.last().unwrap();
        let d = s.schedule.as_ref().unwrap().tasks[&t.id];
        (t.name.clone(), t.duration, d.start.to_string(), d.finish.to_string())
    };
    // Thursday to Tuesday: four working days.
    let want = ("Snag list".to_owned(), 4 * 480, "2026-11-05".to_owned(), "2026-11-10".to_owned());
    assert_eq!(dates(&s), want);
    assert_eq!(s.project.tasks.last().unwrap().constraint, Constraint::StartNoEarlierThan("2026-11-05".parse().unwrap()));
    s.run("edit.undo", &json!({})).unwrap();
    // Whatever day it is, where new tasks start today.
    s.set_today("2026-11-03".parse().ok());
    s.project.options.new_on_today = true;
    s.run("task.add", &days).unwrap();
    assert_eq!(dates(&s), want);
    s.run("edit.undo", &json!({})).unwrap();
    s.project.options.new_on_today = false;
    // One of a plan whose new tasks are manually scheduled has them typed on it.
    s.project.options.manual = true;
    s.run("task.add", &days).unwrap();
    assert_eq!(dates(&s), want);
    let t = s.project.tasks.last().unwrap();
    assert!(t.manual.unwrap().start.is_some() && t.constraint == Constraint::Asap);
    let n = s.project.tasks.len();
    for bad in [
        json!({"start": "2026-11-05"}),
        json!({"start": "2026-11-10", "finish": "2026-11-05"}),
        json!({"start": "2026-11-07", "finish": "2026-11-08"}),
        json!({"start": "2026-11-05", "finish": "9999-12-31"}),
    ] {
        assert!(s.run("task.add", &bad).is_err(), "{bad}");
        assert_eq!(s.project.tasks.len(), n);
    }
}
