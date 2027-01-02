//! ProjectCraft desktop app. `projectcraft [file.projectcraft | plan.mpp | plan.xml | plan.csv] [--sample]`;
//! any file but a `.projectcraft` is imported as a new, untitled project.
//! `--control=PORT` lets an AI assistant work on the plan open here ([`control`], docs/mcp.md).
//! `--go-back` puts the version before the last update back, for one whose window doesn't open.
//! `--version` prints the version (a released Windows build has no console to print it on:
//! `projectcraft-cli --version` does).
// A released build opens no console window beside its own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use projectcraft_engine::Session;
use projectcraft_engine::model::problem::NotSent;
use projectcraft_ui_egui::App;

mod control;
mod dialogs;
mod install;
mod quit;
mod self_update;
mod settings;
mod updates;
mod web_page;

struct Shell {
    app: App,
    dialogs: dialogs::Dialogs,
    /// The only clock the app reads for autosave and the recovery copy ([`App::tick`]).
    started: std::time::Instant,
    /// The assistant that works on the plan here, if the owner started the window with `--control`.
    control: Option<control::Control>,
    updates: Option<updates::Updater>,
    /// The answer to the problem report that is on its way.
    report: Option<std::sync::mpsc::Receiver<Result<u64, NotSent>>>,
}

impl Shell {
    /// Sends the report its owner let go, on a thread, and hands back the answer.
    fn send_report(&mut self, ctx: &eframe::egui::Context) {
        use std::sync::mpsc::{TryRecvError, channel};
        if let Some(report) = self.app.take_report() {
            let ((to, answer), ctx) = (channel(), ctx.clone());
            let sent = std::thread::Builder::new().name("report".into()).spawn(move || {
                let _ = to.send(projectcraft_net::report::send(&report));
                ctx.request_repaint();
            });
            // (Without the thread nothing went, and its end of the channel is gone.)
            self.report = sent.is_ok().then_some(answer);
            if self.report.is_none() {
                self.app.report_answered(Err(NotSent::Unreachable));
            }
        }
        match self.report.as_ref().map(|r| r.try_recv()) {
            Some(Ok(answer)) => self.app.report_answered(answer),
            Some(Err(TryRecvError::Disconnected)) => self.app.report_answered(Err(NotSent::Garbled)),
            Some(Err(TryRecvError::Empty)) | None => return,
        }
        self.report = None;
    }
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
        match self.dialogs.answer() {
            Some((request, dialogs::Answer::Picked(path))) => self.app.file_picked(request, path),
            Some((request, dialogs::Answer::Unavailable)) => self.app.file_unavailable(request),
            None => {}
        }
        self.app.tick(self.started.elapsed());
        // Wake now and then so autosave and the recovery copy run while the window is idle.
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
        self.app.ui(ui);
        if !self.dialogs.busy()
            && let Some(request) = self.app.take_file_request()
        {
            self.dialogs.show(request, &self.app, frame, ui.ctx());
        }
        if let Some(path) = self.app.take_window_request()
            && let Err(e) = another(path.as_deref())
        {
            eprintln!("couldn't start another window: {e}");
        }
        self.send_report(ui.ctx());
        if let Some(updates) = &mut self.updates {
            updates.tick(&mut self.app, ui.ctx(), self.started.elapsed());
        }
        if let Some(page) = self.app.take_web_page()
            && let Err(e) = web_page::open(&page)
        {
            eprintln!("couldn't open the browser: {e}");
        }
        if let Some(recent) = self.app.take_recent_changed() {
            settings::save_recent(recent);
        }
        if let Some(pools) = self.app.take_pools_changed() {
            settings::save_pools(pools);
        }
        if let Some(on) = self.app.take_autosave_changed() {
            settings::save_autosave(on);
        }
        if let Some(on) = self.app.take_start_screen_changed() {
            settings::save_start_screen(on);
        }
        if let Some(folded) = self.app.take_ribbon_folded_changed() {
            settings::save_ribbon_folded(folded);
        }
        if let Some(format) = self.app.take_date_format_changed() {
            settings::save_date_format(format);
        }
    }

    /// Runs before `ui`, and also while the window is minimized or hidden, when `ui` does not:
    /// the unsaved-changes check first, then the platform quit.
    fn logic(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        self.app.logic(ctx);
        // While the owner is asked about a file, an assistant waits.
        if let Some(control) = self.control.as_mut().filter(|_| !self.dialogs.busy() && !self.app.is_asking()) {
            control.answer(&mut self.app);
        }
        quit::finish_frame(ctx);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("projectcraft {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.first().is_some_and(|a| a == self_update::FINISH) {
        std::process::exit(updates::finish());
    }
    projectcraft_engine::faults::watch();
    let policy = match control::options(&args) {
        Ok(p) => p,
        Err(e) => refuse(&e),
    };
    let path = args.iter().find(|a| !a.starts_with("--")).map(std::path::PathBuf::from);
    let sample = args.iter().any(|a| a == "--sample");
    let go_back = args.iter().any(|a| a == "--go-back");
    let mut updates = updates::Updater::start(go_back).unwrap_or_else(|e| refuse(&e));
    // Another program's file is imported as a new, untitled project; the window opens on its report.
    let (import, path) = match path {
        Some(p) if projectcraft_ui_egui::is_import(&p) && !sample => (Some(p), None),
        other => (None, other),
    };
    let session = match &path {
        _ if sample => projectcraft_engine::sample(),
        Some(p) if p.exists() => match Session::open(p) {
            Ok(s) => s,
            Err(e) => {
                refuse(&format!("{}: {e}", p.display()));
            }
        },
        _ => Session::new(projectcraft_engine::model::Project::new("New project", today())),
    };
    let mut app = App::new(session, if sample { None } else { path.clone() });
    // For the Status Date picker and when a baseline is saved; the project never reads the clock.
    app.today = Some(today());
    app.windows = true;
    if let Some(folder) = settings::library_dir().filter(|_| !sample) {
        app.keep_library(folder);
    }
    if let Some(file) = settings::words_file() {
        app.keep_words(&file, sample);
    }
    app.recent = settings::load_recent();
    app.pools = settings::load_pools();
    app.show_start_screen(settings::load_start_screen());
    app.show_dates_as(settings::load_date_format());
    app.fold_ribbon(settings::load_ribbon_folded());
    if sample || path.is_some() || import.is_some() {
        app.close_start_screen();
    }
    // `--sample` keeps nothing: no autosave, no recovery copy.
    if !sample {
        app.keep_recovery(settings::recovery_dir(), settings::load_autosave());
    }
    if let Some(p) = path.filter(|p| !sample && p.exists()) {
        projectcraft_ui_egui::push_recent(&mut app.recent, &p);
        settings::save_recent(&app.recent);
    }
    if let Some(p) = import {
        app.import_path(&p);
        if app.shown_import_report().is_none() {
            refuse(&format!("{}: {}", p.display(), app.status()));
        }
    }
    if let Some(updates) = &mut updates {
        updates.tell(&mut app, sample);
    }
    let leaving = updates.as_ref().map(|u| u.leaving());
    let ran = eframe::run_native(
        "ProjectCraft",
        eframe::NativeOptions {
            // The name the desktop finds the program's entry and icon by (packaging/linux/).
            viewport: eframe::egui::ViewportBuilder::default().with_app_id("io.github.ucslabs.projectcraft"),
            ..Default::default()
        },
        Box::new(|cc| {
            // macOS: an app menu whose Quit (Cmd+Q) asks about unsaved changes first; nothing
            // elsewhere. Without it Cmd+Q still quits, only without asking, so the app runs on.
            if let Err(e) = quit::install_app_menu(&cc.egui_ctx, "ProjectCraft") {
                eprintln!("app menu: {e}");
            }
            let control = match policy.map(|(port, policy)| control::Control::start(port, policy, &cc.egui_ctx)).transpose() {
                Ok(c) => c,
                Err(e) => refuse(&format!("--control: {e}")),
            };
            let about = projectcraft_engine::diagnostics::About {
                version: env!("CARGO_PKG_VERSION").into(),
                platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
                install: install::kind().into(),
                graphics: cc.wgpu_render_state.as_ref().map(|s| format!("{:?}", s.adapter.get_info().backend)).unwrap_or_default(),
            };
            app.set_about(about, projectcraft_net::report::relay().is_some());
            Ok(Box::new(Shell { app, dialogs: dialogs::Dialogs::default(), started: std::time::Instant::now(), control, updates, report: None }))
        }),
    );
    if let Err(e) = ran {
        refuse(&format!("ProjectCraft can't open its window: {e}"));
    }
    if let Some(leaving) = leaving
        && let Err(e) = leaving.done()
    {
        eprintln!("{e}");
    }
}

/// Says why the file or the window can't be opened, and ends the program. A released Windows build has no
/// console to say it on, so there it is a message box.
fn refuse(why: &str) -> ! {
    eprintln!("{why}");
    #[cfg(windows)]
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("ProjectCraft").set_description(why).show();
    std::process::exit(1);
}

/// The program again, in a window of its own, with the plan at `path` or a new one.
fn another(path: Option<&std::path::Path>) -> std::io::Result<()> {
    let mut child = std::process::Command::new(std::env::current_exe()?).args(path).stdin(std::process::Stdio::null()).spawn()?;
    // Waited for, so that it doesn't linger once it closes; it runs on when this one closes first.
    std::thread::Builder::new().name("window".into()).spawn(move || child.wait()).map(|_| ())
}

fn today() -> projectcraft_engine::time::Date {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86_400);
    projectcraft_engine::time::Date::EPOCH.add_days(days as i64).unwrap_or(projectcraft_engine::time::Date::EPOCH)
}
