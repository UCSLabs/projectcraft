//! Custom reports by commands alone: made, changed, undone, saved, opened and exported.
use projectcraft_engine::{Session, sample};
use serde_json::json;

fn weekly() -> Session {
    let mut s = sample();
    s.run("report.create", &json!({"name": "Weekly", "template": "Chart"})).unwrap();
    s
}

#[test]
fn a_report_is_made_saved_and_exported() {
    let mut s = weekly();
    s.run(
        "report.addObjects",
        &json!({"report": "weekly", "objects": [
            {"type": "Table", "by": "Tasks", "fields": ["Task Name", "Finish"], "y": 3000, "width": 5000, "title": "Finishing"},
            {"type": "Text", "text": "[Report] of [Project]", "y": 2700, "width": 4000, "height": 200},
        ]}),
    )
    .unwrap();
    let dir = std::env::temp_dir().join(format!("projectcraft-reports-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("plan.projectcraft");
    s.save_to(&plan).unwrap();
    let mut back = Session::open(&plan).unwrap();
    assert_eq!(back.project.reports, s.project.reports);
    let pdf = dir.join("weekly.pdf");
    back.run("file.export", &json!({"format": "pdf", "path": pdf.to_str().unwrap(), "report": "Weekly"})).unwrap();
    let text = String::from_utf8_lossy(&std::fs::read(&pdf).unwrap()).into_owned();
    let written = |t: &str| text.contains(&t.bytes().map(|b| format!("{b:02X}")).collect::<String>());
    assert!(written("Finishing") && written("Move day") && written("Weekly of Office move"));
    let both = json!({"format": "pdf", "path": pdf.to_str().unwrap(), "report": "Weekly", "print": "Burndown"});
    assert!(back.run("file.export", &both).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A built-in report is copied as it is, whatever the plan has of its own by its name.
#[test]
fn a_built_in_report_is_copied_whole_again() {
    let mut s = sample();
    s.run("report.copy", &json!({"report": "Cost Overview"})).unwrap();
    s.run("report.deleteObjects", &json!({"report": "Cost Overview", "objects": [1]})).unwrap();
    s.run("report.copy", &json!({"report": "Cost Overview", "builtIn": true})).unwrap();
    s.run("report.copy", &json!({"report": "Cost Overview"})).unwrap();
    assert_eq!(s.project.reports.iter().map(|r| r.objects.len()).collect::<Vec<_>>(), [3, 4, 3]);
    assert!(s.run("report.copy", &json!({"report": "Weekly", "builtIn": true})).is_err());
}

/// The schedule is the one from before: it isn't worked out again, and one undo takes a change back.
#[test]
fn a_change_to_a_report_leaves_the_schedule_alone() {
    let mut s = weekly();
    let marked = s.schedule.as_mut().unwrap();
    marked.today = Some("2001-01-01".parse().unwrap());
    let before = s.project.clone();
    s.run("report.setObject", &json!({"report": "Weekly", "object": 1, "set": {"x": 100, "width": 3000, "fields": ["Cost"]}})).unwrap();
    s.run("report.arrange", &json!({"report": "Weekly", "objects": [1], "dx": 50})).unwrap();
    assert_eq!(s.schedule.as_ref().unwrap().today, Some("2001-01-01".parse().unwrap()));
    assert_eq!(s.project.reports[0].objects[0].x, 150);
    s.run("edit.undo", &json!({})).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.project, before);
}

#[test]
fn what_an_object_does_not_have_is_refused() {
    let mut s = weekly();
    let before = s.project.clone();
    for object in [
        json!({"nonsense": 1}),
        json!({"type": "Text"}),
        json!({"text": "a chart has none"}),
        json!({"chart": "Waterfall"}),
        json!({"width": 5}),
        json!({"by": "Project"}),
        json!({"filter": [[{"field": "Work", "compare": "is about", "value": "1"}]]}),
    ] {
        assert!(s.run("report.setObject", &json!({"report": "Weekly", "object": 1, "set": object})).is_err(), "{object}");
    }
    assert!(s.run("report.setObject", &json!({"report": "Weekly", "object": 9, "set": {}})).is_err());
    assert!(s.run("report.create", &json!({"name": "weekly"})).is_err());
    assert_eq!(s.project, before);
}

/// A line goes where what it joins is: moving it alone is no change, and joining it to nothing, to
/// itself or to a line is refused.
#[test]
fn a_joined_line_is_held_to_its_objects() {
    let mut s = projectcraft_engine::sample();
    s.run("report.create", &json!({"name": "R"})).unwrap();
    let shape = |kind: &str, x: i32| json!({"type": "Shape", "shape": kind, "x": x, "y": 0, "width": 500, "height": 500});
    let line = |from: i32, to: i32| json!({"type": "Shape", "shape": "Line", "joinFrom": from, "joinTo": to});
    s.run("report.addObjects", &json!({"report": "R", "objects": [shape("Star", 0), shape("Cross", 3_000), line(-1, -2)]})).unwrap();
    let before = s.project.reports.clone();
    s.run("report.arrange", &json!({"report": "R", "objects": [3], "dy": 100})).unwrap();
    assert_eq!(s.project.reports, before);
    for bad in [line(1, 9), line(1, 1), line(1, 3), line(1, -1)] {
        assert!(s.run("report.addObjects", &json!({"report": "R", "objects": [bad]})).is_err(), "{bad}");
    }
    assert!(s.run("report.setObject", &json!({"report": "R", "object": 3, "set": {"joinTo": 3}})).is_err());
    assert_eq!(s.project.reports, before);
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.project.reports[0].objects.is_empty(), "the add, not the move that changed nothing");
}
