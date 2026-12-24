//! Quitting the platform's own way.
//!
//! On macOS the app must not leave by eframe closing its window: eframe drops the window while
//! AppKit's run loop still runs, and on its next display cycle the Touch Bar finder removes a KVO
//! observer from the view that is gone, an uncaught Objective-C exception that crashes the
//! process. `-[NSApplication terminate:]`, what Cmd+Q does in winit's default menu, ends the
//! process before another display cycle. It runs only after the app's own close handling, so the
//! unsaved-changes prompt still comes first: while the prompt holds the window open (it cancels
//! the close), nothing quits; Save or Don't Save asks the window to close again, and then it does.
//! Elsewhere nothing changes and eframe closes the window as before.
//!
//! Adapted from craft-libs `crates/quit` (rev 8f5a283), Copyright (c) 2026 ArtCraft Team and the
//! craft-libs contributors, MIT OR Apache-2.0.

use eframe::egui::{Context, ViewportCommand, ViewportId};

/// Whether the app is free to quit at the end of this frame: the main window was asked to close
/// (close button, Cmd+Q, the app itself) and the app's close handling did not hold it back.
/// Call it after the app's frame, as [`finish_frame`] does.
pub fn may_quit(ctx: &Context) -> bool {
    ctx.viewport_id() == ViewportId::ROOT
        && ctx.input(|i| i.viewport().close_requested())
        && !ctx.viewport(|v| v.commands.contains(&ViewportCommand::CancelClose))
}

/// The last call of every frame. When the app may quit, quits the platform's own way (macOS):
/// keeps the window for `terminate:` to close and returns `true`. Otherwise `false`, and eframe
/// closes the window as usual.
pub fn finish_frame(ctx: &Context) -> bool {
    if !may_quit(ctx) || !cfg!(target_os = "macos") {
        return false;
    }
    #[cfg(target_os = "macos")]
    macos::terminate_later();
    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
    true
}

/// macOS: replace winit's app menu, whose Quit (Cmd+Q) ends the process without asking, with one
/// whose Quit asks the main window to close, so the unsaved-changes prompt runs as it does for
/// the close button. Call once, from the eframe app creator (winit builds its menu before that).
/// On error winit's menu stays and Cmd+Q quits without asking. Elsewhere: nothing.
pub fn install_app_menu(ctx: &Context, app_name: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(target_os = "macos")]
    macos::install_menu(ctx, app_name)?;
    #[cfg(not(target_os = "macos"))]
    let _ = (ctx, app_name);
    Ok(())
}

/// The id of the app menu's Quit item.
#[cfg(any(test, target_os = "macos"))]
const QUIT_MENU_ID: &str = "projectcraft.quit";

/// A native menu event: Quit asks the main window to close (from any window) and returns `true`;
/// other items are left alone. Safe between frames: egui keeps the command for the next one.
#[cfg(any(test, target_os = "macos"))]
fn on_menu_event(ctx: &Context, id: &str) -> bool {
    if id != QUIT_MENU_ID {
        return false;
    }
    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    true
}

#[cfg(target_os = "macos")]
mod macos {
    //! `terminate:` and the app menu. All safe objc2 and muda calls.

    use std::cell::RefCell;
    use std::sync::Arc;

    use dispatch2::DispatchQueue;
    use eframe::egui::Context;
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;

    /// Send `terminate:` from the main queue, not from inside winit's event handler, which can't
    /// deliver its exit event while handling another. From the main queue winit is idle: it
    /// closes the windows, eframe runs `on_exit`, and AppKit ends the process.
    pub(super) fn terminate_later() {
        DispatchQueue::main().exec_async(|| {
            // The main queue runs on the main thread, so there is always a marker.
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).terminate(None);
            }
        });
    }

    thread_local! {
        /// The installed menu: muda's items must outlive the native menu showing them.
        static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    }

    pub(super) fn install_menu(ctx: &Context, app_name: &str) -> muda::Result<()> {
        if MENU.with_borrow(Option::is_some) {
            return Ok(());
        }
        let quit = MenuItem::with_id(super::QUIT_MENU_ID, format!("Quit {app_name}"), true, Some(Accelerator::new(Modifiers::META, Code::KeyQ)));
        let app_menu = Submenu::new(app_name, true);
        app_menu.append_items(&[
            &PredefinedMenuItem::about(Some(&format!("About {app_name}")), None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::services(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::hide(Some(&format!("Hide {app_name}"))),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &PredefinedMenuItem::separator(),
            &quit,
        ])?;
        let menu = Menu::new();
        menu.append(&app_menu)?;
        menu.init_for_nsapp();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            super::on_menu_event(&ctx, event.id.as_ref());
        })));
        MENU.set(Some(menu));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, ViewportEvent};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use projectcraft_engine::Session;
    use projectcraft_engine::model::Project;
    use projectcraft_ui_egui::App;
    use serde_json::json;

    use super::*;

    struct State {
        app: App,
        /// Whether any frame so far ended free to quit (where macOS would quit).
        quit: bool,
    }

    type H = Harness<'static, State>;

    fn harness(app: App) -> H {
        Harness::builder().with_size(egui::vec2(1000.0, 700.0)).build_ui_state(
            // As `Shell`: `logic` (the close check), then `ui`, in one frame.
            |ui, s: &mut State| {
                s.app.logic(ui.ctx());
                s.quit |= may_quit(ui.ctx());
                s.app.ui(ui);
            },
            State { app, quit: false },
        )
    }

    fn app(dirty: bool) -> App {
        let mut app = App::new(Session::new(Project::new("Quit test", projectcraft_engine::time::Date::EPOCH)), None);
        if dirty {
            app.session.run("task.add", &json!({})).unwrap();
            assert!(app.is_dirty());
        }
        app
    }

    /// One frame with a close request: the close button, or Cmd+Q through the app menu.
    fn close(h: &mut H) {
        h.input_mut().viewports.entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close);
        h.step();
    }

    /// A few frames as eframe runs them: a `ViewportCommand::Close` the app sent comes back as a
    /// close request in the next frame.
    fn settle(h: &mut H) {
        for _ in 0..4 {
            let asked = h.output().viewport_output.get(&ViewportId::ROOT).is_some_and(|o| o.commands.contains(&ViewportCommand::Close));
            if asked { close(h) } else { h.step() }
        }
    }

    /// Clicks the prompt's button `label`: the one in the row with Don't Save (the toolbar has a
    /// Save of its own).
    fn answer(h: &mut H, label: &str) {
        let row = h.get_by_label("Don't Save").rect().center().y;
        h.get_all_by_label(label).find(|n| (n.rect().center().y - row).abs() < 1.0).unwrap().click();
        h.step();
    }

    #[test]
    fn a_clean_project_quits_at_once() {
        let mut h = harness(app(false));
        h.run_steps(2);
        assert!(!h.state().quit, "no close asked for");
        close(&mut h);
        assert!(h.state().quit);
    }

    #[test]
    fn unsaved_changes_ask_first_and_cancel_keeps_the_app() {
        let mut h = harness(app(true));
        close(&mut h);
        settle(&mut h);
        assert!(!h.state().quit, "the prompt holds the window open");
        assert!(h.query_by_label("Don't Save").is_some(), "the prompt is up");
        answer(&mut h, "Cancel");
        settle(&mut h);
        assert!(!h.state().quit, "Cancel aborts the quit");
        assert!(h.query_by_label("Don't Save").is_none(), "the prompt is gone");
        assert!(h.state().app.is_dirty(), "the changes are still there");
    }

    #[test]
    fn dont_save_quits() {
        let mut h = harness(app(true));
        close(&mut h);
        settle(&mut h);
        assert!(!h.state().quit);
        answer(&mut h, "Don't Save");
        settle(&mut h);
        assert!(h.state().quit);
    }

    #[test]
    fn save_writes_the_file_then_quits() {
        let dir = std::env::temp_dir().join(format!("projectcraft-quit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("q.projectcraft");
        let mut a = app(false);
        a.file_picked(projectcraft_ui_egui::FileRequest::SaveAs, Some(file.clone()));
        a.session.run("task.add", &json!({})).unwrap();
        assert!(a.is_dirty());
        let mut h = harness(a);
        close(&mut h);
        settle(&mut h);
        assert!(!h.state().quit);
        answer(&mut h, "Save");
        settle(&mut h);
        assert!(h.state().quit);
        assert!(!h.state().app.is_dirty());
        assert!(file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_quits_without_a_close_request() {
        let mut h = harness(app(true));
        h.run_steps(3);
        assert!(!h.state().quit);
    }

    /// A close while minimized: eframe runs only `logic`, never `ui`. Returns whether the app
    /// may quit and the root window's commands.
    fn minimized_close(mut a: App) -> (bool, Vec<ViewportCommand>) {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        let root = input.viewports.entry(ViewportId::ROOT).or_default();
        root.minimized = Some(true);
        root.events.push(ViewportEvent::Close);
        let mut quit = false;
        let mut out = ctx.run_logic(&input, |ctx| {
            a.logic(ctx);
            quit = may_quit(ctx);
        });
        (quit, out.viewport_commands.remove(&ViewportId::ROOT).unwrap_or_default())
    }

    #[test]
    fn minimized_with_unsaved_changes_comes_back_to_ask() {
        let (quit, commands) = minimized_close(app(true));
        assert!(!quit);
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert!(commands.contains(&ViewportCommand::Minimized(false)), "the prompt needs the window shown");
    }

    #[test]
    fn minimized_and_clean_quits() {
        let (quit, commands) = minimized_close(app(false));
        assert!(quit);
        assert!(!commands.contains(&ViewportCommand::CancelClose));
    }

    /// The root window's commands from one frame, after `before` ran between frames (as a native
    /// menu-event handler does).
    fn commands_after(before: impl FnOnce(&egui::Context)) -> Vec<ViewportCommand> {
        let ctx = egui::Context::default();
        before(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| {});
        out.textures_delta.clear();
        out.viewport_output.remove(&ViewportId::ROOT).map(|o| o.commands).unwrap_or_default()
    }

    #[test]
    fn the_quit_menu_item_asks_the_window_to_close() {
        let commands = commands_after(|ctx| assert!(on_menu_event(ctx, QUIT_MENU_ID)));
        assert!(commands.contains(&ViewportCommand::Close), "the app's close handling decides");
    }

    #[test]
    fn other_menu_items_are_left_alone() {
        let commands = commands_after(|ctx| assert!(!on_menu_event(ctx, "edit.copy")));
        assert!(!commands.contains(&ViewportCommand::Close));
    }
}
