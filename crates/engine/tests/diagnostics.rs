//! What a problem report's diagnostics hold, and that nothing of a plan is in them. A test program of
//! its own: the place of the last internal error is the whole program's.

use projectcraft_engine::diagnostics::About;
use projectcraft_engine::model::Project;
use projectcraft_engine::{Session, faults};
use serde_json::json;

#[test]
fn nothing_of_a_plan_is_in_the_diagnostics_but_how_much_there_is() {
    const MARK: &str = "Zanzibar";
    faults::watch();
    let mut s = Session::new(Project::new(MARK, "2026-01-05".parse().unwrap()));
    for (id, params) in [
        ("task.add", json!({"name": format!("{MARK} one")})),
        ("task.add", json!({"name": format!("{MARK} two")})),
        ("task.setNotes", json!({"id": 1, "notes": MARK})),
        ("task.setField", json!({"ids": [1], "field": "Text1", "value": MARK})),
        ("resource.add", json!({"name": MARK})),
        ("task.link", json!({"ids": [1, 2]})),
    ] {
        s.run(id, &params).unwrap();
    }
    let dir = std::env::temp_dir().join(format!("projectcraft-{MARK}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.save_to(&dir.join(format!("{MARK}.projectcraft"))).unwrap();
    let about = About { version: "1.2.3".into(), platform: "linux x86_64".into(), install: "AppImage".into(), graphics: "Vulkan".into() };
    let said = s.diagnostics(&about, true);
    assert_eq!(
        said,
        "Version: 1.2.3\nPlatform: linux x86_64\nInstall: AppImage\nGraphics: Vulkan\nTheme: dark\nTasks: 2\nResources: 1\nLinks: 1\nLast internal error: none\n"
    );
    // An internal error leaves its place, and not what it said.
    let _ = std::panic::catch_unwind(|| panic!("{MARK} went wrong"));
    let said = s.diagnostics(&about, false);
    let place = said.lines().last().unwrap();
    assert!(place.starts_with("Last internal error: diagnostics.rs:"), "{place}");
    assert!(!said.contains(MARK) && !said.contains(&dir.display().to_string()) && said.contains("Theme: light"));
    std::fs::remove_dir_all(dir).unwrap();
}
