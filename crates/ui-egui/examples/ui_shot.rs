//! Headless UI screenshots: renders the whole ProjectCraft window offscreen (wgpu), so it works
//! with a locked screen or no display at all. As MailCraft's and WordCraft's.
//!
//! `cargo run -p projectcraft-ui-egui --example ui_shot -- out_dir` writes `gantt-light.png` and
//! `gantt-dark.png` of the sample project's Gantt Chart into `out_dir`.
//!
//! `cargo run -p projectcraft-ui-egui --example ui_shot -- script.jsonl` runs a script of JSON
//! lines instead: `{"cmd": "task.add", "params": {…}}` runs a command (as the CLI's `--cmd`),
//! `{"theme": "light" | "dark"}` switches the theme, `{"library": "/abs/dir"}` keeps the report library there, `{"shot": "/abs/out.png"}` saves the window
//! as PNG, `{"steps": n}` runs extra frames,
//! `{"click": "label"}` clicks the first widget with that label (say `File`, or `Open` with
//! unsaved changes for the Save changes? prompt; a task's name selects its row; `"last": true`
//! clicks the last, such as an open list's entry over a sheet showing the same text), with
//! `"mods": "shift" | "ctrl" | "alt+shift"` held, `{"key": "ArrowDown"}` presses a key (egui's key
//! names, same `mods`), `{"menu": "label"}` right-clicks it, `{"drag": "label", "x": 40, "y": 0}` drags it and holds on, `{"letters": "V"}` shows the ribbon's key letters and types one, `{"browse": "open" | "save" | "export", "dir": "/abs/dir"}` (with `"format": "csv"`
//! for a CSV export; Microsoft Project XML otherwise) opens the built-in file
//! browser as when no system dialog can be shown, `{"open": "/abs/file"}` opens a file as Open
//! does (a `.xml` is imported, with its report), `{"pick": "/abs/file"}` answers the file dialog
//! a click asked for, `{"export": "/abs/file.csv"}` exports as a
//! picked File › Export name does (`.csv`, `.txt`, `.xlsx`, `.pdf` or `.mpp`, else Microsoft
//! Project XML; a lossy one and every `.mpp` ask first, for `{"click": "Save Anyway"}`), `{"recover": "/abs/dir"}` turns on the
//! recovery copy with `dir` as the untitled folder (an `untitled.projectcraft.recovery` there is
//! offered back), `{"today": "YYYY-MM-DD"}` sets the day the shell's clock would give (the
//! Status Date picker's start, a baseline's saved date). The window is 1280×720 pt at 2× (override with
//! `{"width": w, "height": h}` and `{"scale": s}` on any line) and opens the sample project
//! unless the first line is `{"empty": true}`.

use egui::ThemePreference;
use egui_kittest::kittest::Queryable;
use projectcraft_engine::Session;
use projectcraft_engine::interchange::Format;
use projectcraft_ui_egui::{App, FileRequest};
use serde_json::{Value, json};

fn main() {
    if let Err(e) = run() {
        eprintln!("ui_shot: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arg = std::env::args().nth(1).ok_or("usage: ui_shot out_dir | script.jsonl")?;
    let lines: Vec<Value> = if arg.ends_with(".jsonl") {
        let script = std::fs::read_to_string(&arg).map_err(|e| format!("{arg}: {e}"))?;
        script.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).map_err(|e| format!("{l}: {e}"))).collect::<Result<_, _>>()?
    } else {
        let dir = std::path::Path::new(&arg);
        std::fs::create_dir_all(dir).map_err(|e| format!("{arg}: {e}"))?;
        let shot = |name: &str| dir.join(name).display().to_string();
        vec![json!({"theme": "light"}), json!({"shot": shot("gantt-light.png")}), json!({"theme": "dark"}), json!({"shot": shot("gantt-dark.png")})]
    };
    let number = |key: &str, default: f64| lines.iter().find_map(|l| l.get(key).and_then(Value::as_f64)).unwrap_or(default) as f32;
    let session = if lines.first().is_some_and(|l| l.get("empty").is_some()) {
        Session::new(projectcraft_engine::model::Project::new("New project", projectcraft_engine::time::Date::EPOCH))
    } else {
        projectcraft_engine::sample()
    };
    let mut harness = egui_kittest::Harness::builder()
        .with_size(egui::vec2(number("width", 1280.0), number("height", 720.0)))
        .with_pixels_per_point(number("scale", 2.0))
        .wgpu()
        .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(session, None));
    let about = projectcraft_engine::diagnostics::About {
        version: env!("CARGO_PKG_VERSION").into(),
        platform: "linux x86_64".into(),
        install: "AppImage".into(),
        graphics: "Vulkan".into(),
    };
    harness.state_mut().set_about(about, true);
    harness.run_steps(4);
    for l in lines {
        if let Some(theme) = l.get("theme").and_then(Value::as_str) {
            harness.state_mut().appearance = if theme == "dark" { ThemePreference::Dark } else { ThemePreference::Light };
            harness.run_steps(4);
        } else if let Some(what) = l.get("updates").and_then(Value::as_str) {
            updates(harness.state_mut(), what);
            harness.run_steps(4);
        } else if let Some(dir) = l.get("library").and_then(Value::as_str) {
            harness.state_mut().keep_library(dir.into());
        } else if let Some(id) = l.get("cmd").and_then(Value::as_str) {
            let params = l.get("params").cloned().unwrap_or_else(|| json!({}));
            if let Err(e) = harness.state_mut().session.run(id, &params) {
                println!("{id}: {e}");
            }
            harness.run_steps(2);
        } else if let Some(path) = l.get("pick").and_then(Value::as_str) {
            // Answers the file dialog a click asked for.
            if let Some(request) = harness.state_mut().take_file_request() {
                harness.state_mut().file_picked(request, Some(path.into()));
            }
            harness.run_steps(3);
        } else if let Some(label) = l.get("click").and_then(Value::as_str) {
            // The first widget with this label (a toolbar button, a menu, a menu item).
            let last = l.get("last").and_then(Value::as_bool).unwrap_or(false);
            let found = if last { harness.query_all_by_label(label).last() } else { harness.query_all_by_label(label).next() };
            // A submenu's button carries its arrow in its label: match the start of it.
            let found = found.or_else(|| harness.query_by_label_contains(label));
            match found {
                Some(node) => node.click_modifiers(mods(&l)),
                None => println!("click: no `{label}`"),
            }
            harness.run_steps(4);
        } else if let Some(what) = l.get("browse").and_then(Value::as_str) {
            let request = match what {
                "save" => FileRequest::SaveAs,
                "export" => FileRequest::Export(
                    l.get("format")
                        .and_then(Value::as_str)
                        .and_then(projectcraft_engine::interchange::Format::from_code)
                        .unwrap_or(projectcraft_engine::interchange::Format::Mspdi),
                ),
                _ => FileRequest::Open,
            };
            let dir = l.get("dir").and_then(Value::as_str).map(std::path::PathBuf::from);
            harness.state_mut().open_file_browser(request, dir, true);
            harness.run_steps(4);
        } else if let Some(path) = l.get("open").and_then(Value::as_str) {
            harness.state_mut().open_path(std::path::Path::new(path));
            harness.run_steps(6);
        } else if let Some(path) = l.get("export").and_then(Value::as_str) {
            let format = std::path::Path::new(path).extension().and_then(|e| Format::from_code(e.to_str()?)).unwrap_or(Format::Mspdi);
            harness.state_mut().file_picked(FileRequest::Export(format), Some(path.into()));
            harness.run_steps(6);
        } else if let Some(path) = l.get("compare").and_then(Value::as_str) {
            harness.state_mut().file_picked(FileRequest::Compare, Some(path.into()));
            harness.run_steps(6);
        } else if let Some(dir) = l.get("recover").and_then(Value::as_str) {
            harness.state_mut().keep_recovery(Some(dir.into()), true);
            harness.run_steps(4);
        } else if l.get("letters").is_some() {
            for m in [egui::Modifiers::ALT, egui::Modifiers::NONE] {
                harness.event(egui::Event::ModifiersChanged(m));
            }
            harness.run_steps(3);
            if let Some(typed) = l.get("letters").and_then(Value::as_str) {
                harness.event(egui::Event::Text(typed.into()));
                harness.run_steps(3);
            }
        } else if let Some(label) = l.get("menu").and_then(Value::as_str) {
            let pos = harness.get_by_label(label).rect().center();
            pointer(&mut harness, pos, egui::Vec2::ZERO, egui::PointerButton::Secondary, true);
        } else if let Some(label) = l.get("drag").and_then(Value::as_str) {
            let by = |k: &str| l.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let pos = harness.get_by_label(label).rect().center();
            pointer(&mut harness, pos, egui::Vec2::new(by("x"), by("y")), egui::PointerButton::Primary, false);
        } else if let Some(name) = l.get("key").and_then(Value::as_str) {
            match egui::Key::from_name(name) {
                Some(key) => harness.key_press_modifiers(mods(&l), key),
                None => println!("key: no `{name}`"),
            }
            harness.run_steps(4);
        } else if let Some(day) = l.get("today").and_then(Value::as_str) {
            harness.state_mut().today = day.parse().ok();
            harness.run_steps(2);
        } else if let Some(n) = l.get("steps").and_then(Value::as_u64) {
            harness.run_steps(n.min(10_000) as usize);
        } else if let Some(p) = l.get("shot").and_then(Value::as_str) {
            harness.run_steps(4);
            let img = harness.render().map_err(|e| format!("render failed: {e}"))?;
            img.save(p).map_err(|e| format!("{p}: {e}"))?;
            println!("{p}");
        }
    }
    Ok(())
}

/// The modifiers a script line holds: `"mods": "shift"`, `"ctrl"`, `"alt+shift"` and so on.
fn mods(l: &Value) -> egui::Modifiers {
    let text = l.get("mods").and_then(Value::as_str).unwrap_or("");
    let mut m = egui::Modifiers::NONE;
    for part in text.split('+') {
        m |= match part.trim() {
            "shift" => egui::Modifiers::SHIFT,
            "ctrl" => egui::Modifiers::COMMAND,
            "alt" => egui::Modifiers::ALT,
            _ => egui::Modifiers::NONE,
        };
    }
    m
}

/// Presses at `pos`, moves `by`, and lets go or holds on.
fn pointer(h: &mut egui_kittest::Harness<App>, pos: egui::Pos2, by: egui::Vec2, button: egui::PointerButton, release: bool) {
    let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
    h.hover_at(pos);
    h.run_steps(1);
    h.event(press(pos, true));
    h.run_steps(1);
    if by != egui::Vec2::ZERO {
        for k in 1..=4 {
            h.event(egui::Event::PointerMoved(pos + by * (k as f32 / 4.0)));
            h.run_steps(1);
        }
    }
    if release {
        h.event(press(pos + by, false));
    }
    h.run_steps(3);
}

/// `{"updates": "ask" | "ready" | "told"}`: the bar under the ribbon.
fn updates(app: &mut App, what: &str) {
    use projectcraft_engine::model::update::{Release, Version};
    use projectcraft_ui_egui::updates::{UpdateCopy, UpdateSettings};
    let v = |text| Version::parse(text).expect("a version");
    let copy =
        UpdateCopy { running: v("0.3.0"), installs: what != "told", off: false, development: false, kept: Some(v("0.2.0")), not_installed: None };
    app.set_updates(copy, UpdateSettings { check: (what != "ask").then_some(true), ..UpdateSettings::default() });
    if what != "ask" {
        app.updates_tick(1_800_000_000);
        app.update_checked(Ok(Some(Release { version: v("0.4.0"), page: "https://github.com".into(), security: true, assets: vec![] })));
        app.update_downloaded(Ok(()));
    }
}
