//! The program's part in updates: what this copy is, the check and the download on threads of their own, and what is
//! done once the window has closed ([`crate::self_update`]). The window decides when ([`App::take_update_ask`]).

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;
use projectcraft_engine::model::update::{Release, Version};
use projectcraft_ui_egui::App;
use projectcraft_ui_egui::updates::{Leave, UpdateAsk, UpdateCopy, going_back_text};

use crate::install::{self, Way};
use crate::self_update::{self, Folders, Job, Started, Window};
use crate::settings;

/// How long a start waits for an update to be installed. On Windows a program that waits is one the installer
/// can't replace.
const WAIT: Duration = Duration::from_secs(if cfg!(windows) { 3 } else { 30 });

enum Answer {
    Checked(Result<Option<Release>, String>),
    Downloaded(Result<(), String>),
}

/// What is kept until the window has closed.
struct Closing {
    folders: Folders,
    way: Option<Way>,
    window: Option<Window>,
    leave: Option<Leave>,
    reopen: Option<PathBuf>,
}

pub struct Updater {
    folders: Folders,
    way: Option<Way>,
    /// By the organisation.
    off: bool,
    running: Version,
    started: Started,
    settled: bool,
    answers: (Sender<Answer>, Receiver<Answer>),
    closing: Rc<RefCell<Closing>>,
}

/// For after the window: what it said to do.
pub struct Leaving(Rc<RefCell<Closing>>);

impl Updater {
    /// Before the window opens: waits for an update being installed, and offers to go back from a version that
    /// doesn't start. `None` where there is no settings folder, and so no updates.
    pub fn start(go_back: bool) -> Result<Option<Updater>, String> {
        let (Some(folders), Some(running)) = (settings::settings_dir().map(Folders), self_update::running()) else { return Ok(None) };
        let window = Window::open(&folders, WAIT).ok_or("ProjectCraft is being updated. Start it again in a minute.")?;
        let off = install::updates_are_off();
        let way = if off { None } else { Way::of_this_copy() };
        let mut started = Started::default();
        if let Some(way) = &way {
            started = self_update::at_start(&folders, &running, &window, way);
            if let Some(version) = &started.not_installed {
                settings::skip_update(version);
            }
            let asked = if go_back { folders.kept(way) } else { started.go_back.clone().filter(|kept| offer(&running, kept)) };
            if asked.is_some() {
                if !window.is_last() {
                    return Err("another ProjectCraft window is open: close the others first".into());
                }
                self_update::on_close(&folders, way, window, Some(Leave::GoBack), None, settings::skip_update)?;
                std::process::exit(0);
            }
        }
        if go_back {
            return Err("there is no version to go back to".into());
        }
        let closing = Closing { folders: folders.clone(), way: way.clone(), window: Some(window), leave: None, reopen: None };
        Ok(Some(Updater { folders, way, off, running, started, settled: false, answers: channel(), closing: Rc::new(RefCell::new(closing)) }))
    }

    /// Tells the window what this copy is. One that shows the sample does nothing by itself.
    pub fn tell(&mut self, app: &mut App, sample: bool) {
        let copy = UpdateCopy {
            running: self.running.clone(),
            installs: self.way.is_some(),
            off: self.off,
            development: sample || install::is_development(),
            kept: self.way.as_ref().and_then(|w| self.folders.kept(w)),
            not_installed: self.started.not_installed.take(),
        };
        app.set_updates(copy, settings::load_updates());
    }

    pub fn leaving(&self) -> Leaving {
        Leaving(self.closing.clone())
    }

    /// Each frame.
    pub fn tick(&mut self, app: &mut App, ctx: &egui::Context, open_for: Duration) {
        if !self.settled && open_for >= self_update::SETTLED {
            self.settled = true;
            self_update::settle(&self.folders, &self.running);
        }
        for answer in self.answers.1.try_iter() {
            match answer {
                Answer::Checked(found) => app.update_checked(found),
                Answer::Downloaded(done) => app.update_downloaded(done),
            }
        }
        let now = now();
        app.updates_tick(now);
        while let Some(ask) = app.take_update_ask() {
            match ask {
                UpdateAsk::Keep(setting) => settings::save_update(setting),
                UpdateAsk::Check if app.update_checked_elsewhere(settings::load_updates().checked) => {}
                UpdateAsk::Check => self.on_a_thread(ctx, || Answer::Checked(projectcraft_net::update::latest().map_err(|e| e.to_string()))),
                UpdateAsk::Download(release) => {
                    let (folders, ending) = (self.folders.clone(), self.way.as_ref().and_then(Way::ending));
                    self.on_a_thread(ctx, move || Answer::Downloaded(download(&folders, &release, ending)));
                }
                UpdateAsk::Forget => _ = std::fs::remove_dir_all(self.folders.updates()),
                UpdateAsk::Leave(leave) => {
                    let alone = self.closing.borrow().window.as_ref().is_some_and(Window::is_last);
                    app.leave(leave, alone, ctx);
                }
            }
        }
        let mut closing = self.closing.borrow_mut();
        closing.leave = app.leaving();
        if closing.leave.is_some() {
            closing.reopen = app.path.clone();
        }
    }

    fn on_a_thread(&self, ctx: &egui::Context, work: impl FnOnce() -> Answer + Send + 'static) {
        let (to, ctx) = (self.answers.0.clone(), ctx.clone());
        let started = std::thread::Builder::new().name("updates".into()).spawn(move || {
            let _ = to.send(work());
            ctx.request_repaint();
        });
        if let Err(e) = started {
            eprintln!("couldn't look for updates: {e}");
        }
    }
}

/// One window at a time: another then finds it there.
fn download(folders: &Folders, release: &Release, ending: Option<&str>) -> Result<(), String> {
    let ending = ending.ok_or("there is no file for this copy")?;
    let dir = folders.updates();
    projectcraft_engine::create_private_dir_all(&dir).map_err(|e| e.to_string())?;
    let lock = std::fs::File::create(dir.join("lock")).map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    projectcraft_net::download::download(release, ending, &dir).map_err(|e| e.to_string())
}

impl Leaving {
    /// Once the window has closed as it should.
    pub fn done(self) -> Result<(), String> {
        let mut c = self.0.borrow_mut();
        if let Some(running) = self_update::running() {
            self_update::settle(&c.folders, &running);
        }
        match (c.way.take(), c.window.take()) {
            (Some(way), Some(window)) => self_update::on_close(&c.folders, &way, window, c.leave, c.reopen.as_deref(), settings::skip_update),
            _ => Ok(()),
        }
    }
}

/// `--finish-update`: the whole of this run.
pub fn finish() -> i32 {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let installed = Job::parse(&args).zip(settings::settings_dir()).is_some_and(|(job, dir)| self_update::finish(&job, &Folders(dir)));
    i32::from(!installed)
}

/// Asked outside the window, which may be what doesn't open.
fn offer(running: &Version, kept: &Version) -> bool {
    let text = format!("ProjectCraft {running} didn't start properly the last times. Go back to {kept}?\n\n{}", going_back_text(running, kept));
    eprintln!("{text}\n(projectcraft --go-back does.)");
    let dialog = rfd::MessageDialog::new().set_title("ProjectCraft").set_description(text).set_buttons(rfd::MessageButtons::YesNo);
    dialog.show() == rfd::MessageDialogResult::Yes
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}
