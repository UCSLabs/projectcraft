//! Installing a new version once the last window has closed, and going back to the one before.
//!
//! - **Only when no window is open.** Each window holds `windows.lock` in the settings folder, shared; whoever
//!   installs has it alone. A start meanwhile waits, or says that ProjectCraft is being updated.
//! - **Checked again.** What is installed is what [`signed`] says now, from the disk, and not what was
//!   downloaded earlier. Any window may be the last, whichever downloaded it.
//! - **AppImage:** the new file is copied beside the old one and renamed over it: one or the other is always there.
//! - **Windows:** the installer can't replace a program that runs. A copy of it in the settings folder waits for it
//!   to have gone, holding the lock, and runs Windows Installer, which asks for an administrator's yes.
//! - **Going back:** the version replaced is kept, one back. For an `.msi` that is the one the version before came
//!   from, so there is one from the second update on.
//!
//! `update-record.txt` says what was last installed, until that version has run for a minute or closed as it should.

use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use projectcraft_engine::model::update::Version;
use projectcraft_engine::{create_private_dir_all, write_private};
use projectcraft_net::download::{Signed, sha256, signed};
use projectcraft_ui_egui::updates::Leave;

use crate::install::{Way, system32};

/// Started with this, the program installs an `.msi` and nothing else ([`finish`]).
pub const FINISH: &str = "--finish-update";
/// How long a new version runs before it counts as one that starts.
pub const SETTLED: Duration = Duration::from_secs(60);
const FAILED_STARTS: u32 = 2;
const WAIT: Duration = Duration::from_secs(30);

pub fn running() -> Option<Version> {
    Version::parse(env!("CARGO_PKG_VERSION"))
}

/// The places in the settings folder that updates are kept in.
#[derive(Clone, Debug)]
pub struct Folders(pub PathBuf);

impl Folders {
    pub fn updates(&self) -> PathBuf {
        self.0.join("updates")
    }
    fn previous(&self) -> PathBuf {
        self.0.join("previous-version")
    }
    /// The `.msi` this version came from, if it came by an update.
    fn current(&self) -> PathBuf {
        self.0.join("this-version")
    }
    fn helper(&self) -> PathBuf {
        self.0.join("update-helper")
    }
    fn record(&self) -> PathBuf {
        self.0.join("update-record.txt")
    }

    /// The version that can be gone back to.
    pub fn kept(&self, way: &Way) -> Option<Version> {
        self.kept_file(way).map(|(v, _)| v)
    }

    fn kept_file(&self, way: &Way) -> Option<(Version, PathBuf)> {
        let entries = fs::read_dir(self.previous()).ok()?.flatten().take(100);
        entries
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .find_map(|e| Some((Version::of_file(e.file_name().to_str()?, way.ending()?)?, e.path())))
    }
}

/// This program's hold on `windows.lock`.
pub struct Window {
    /// None where files can't be locked: then nothing is ever installed.
    file: Option<File>,
    /// Whether no other window was open when it started.
    pub alone: bool,
}

fn open_lock(f: &Folders) -> io::Result<File> {
    create_private_dir_all(&f.0)?;
    fs::OpenOptions::new().create(true).truncate(false).read(true).write(true).open(f.0.join("windows.lock"))
}

impl Window {
    /// For a window about to open; `None` while a new version is being installed, after `patience`.
    pub fn open(f: &Folders, patience: Duration) -> Option<Window> {
        let none = Some(Window { file: None, alone: false });
        let Ok(file) = open_lock(f) else { return none };
        let began = Instant::now();
        loop {
            let alone = match file.try_lock() {
                Ok(()) => file.unlock().is_ok(),
                Err(TryLockError::WouldBlock) => false,
                Err(TryLockError::Error(_)) => return none,
            };
            match file.try_lock_shared() {
                Ok(()) => return Some(Window { file: Some(file), alone }),
                Err(TryLockError::WouldBlock) if began.elapsed() < patience => std::thread::sleep(Duration::from_millis(50)),
                Err(TryLockError::WouldBlock) => return None,
                Err(TryLockError::Error(_)) => return none,
            }
        }
    }

    /// Whether this is the only window.
    /// lean: its own hold is let go for a moment; another window closing in that moment may install then, which
    /// waits for the next start here as for any other.
    pub fn is_last(&self) -> bool {
        let Some(file) = &self.file else { return false };
        let last = file.unlock().is_ok() && file.try_lock().is_ok();
        let _ = file.unlock();
        let _ = file.lock_shared();
        last
    }

    /// The lock alone, if this was the last window.
    fn close(self) -> Option<File> {
        let file = self.file?;
        file.unlock().ok()?;
        // A few times: a program just being started has it for a moment too.
        let had = (0..5).any(|i| {
            std::thread::sleep(Duration::from_millis(20 * i));
            file.try_lock().is_ok()
        });
        had.then_some(file)
    }
}

/// What was last installed, or gone back to.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    from: Version,
    to: Version,
    back: bool,
    /// Starts of it that aren't known to have worked.
    starts: u32,
}

impl Record {
    fn read(f: &Folders) -> Option<Record> {
        let bytes = projectcraft_engine::disk::read(&f.record(), 200).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let mut words = text.split_whitespace();
        let (from, to) = (Version::parse(words.next()?)?, Version::parse(words.next()?)?);
        let back = words.next()? == "back";
        Some(Record { from, to, back, starts: words.next()?.parse().ok()? })
    }

    fn write(&self, f: &Folders) -> Result<(), String> {
        let way = if self.back { "back" } else { "on" };
        let text = format!("{} {} {way} {}\n", self.from, self.to, self.starts);
        write_private(&f.record(), text.as_bytes()).map_err(|e| format!("{}: {e}", f.record().display()))
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Started {
    /// What was to be installed when ProjectCraft last closed, and wasn't.
    pub not_installed: Option<Version>,
    /// This version hasn't started properly: the one to go back to.
    pub go_back: Option<Version>,
}

/// At the start of version `running`, before its window: what came of the last update.
pub fn at_start(f: &Folders, running: &Version, window: &Window, way: &Way) -> Started {
    let mut out = Started::default();
    if window.alone {
        // The copy of the program that installed it has gone.
        let _ = fs::remove_dir_all(f.helper());
    }
    let Some(mut r) = Record::read(f) else { return out };
    if r.to != *running {
        out.not_installed = (r.from == *running).then_some(r.to);
        let _ = fs::remove_file(f.record());
    } else if window.alone && !r.back {
        // Beside another window it works, and the starts may be that window's own.
        out.go_back = f.kept(way).filter(|k| r.starts >= FAILED_STARTS && *k == r.from);
        r.starts = r.starts.saturating_add(1).min(99);
        if let Err(e) = r.write(f) {
            eprintln!("{e}");
        }
    }
    out
}

/// Version `running` starts, and closes, as it should.
pub fn settle(f: &Folders, running: &Version) {
    if Record::read(f).is_some_and(|r| r.to == *running) {
        let _ = fs::remove_file(f.record());
    }
}

/// Once the window has closed. Installs what is ready, or goes back, if this was the last one; then starts
/// ProjectCraft with `reopen` if `leave` says to. `skip` is told a version not to install by itself again.
pub fn on_close(
    f: &Folders,
    way: &Way,
    window: Window,
    leave: Option<Leave>,
    reopen: Option<&Path>,
    skip: impl FnOnce(&Version),
) -> Result<(), String> {
    on_close_with(f, way, window, leave, reopen, skip, &signed)
}

type Check<'a> = &'a dyn Fn(&Path, &str) -> Option<Signed>;

fn on_close_with(
    f: &Folders,
    way: &Way,
    window: Window,
    leave: Option<Leave>,
    reopen: Option<&Path>,
    skip: impl FnOnce(&Version),
    check: Check<'_>,
) -> Result<(), String> {
    let (Some(_alone), Some(running)) = (window.close(), running()) else { return Ok(()) };
    let back = leave == Some(Leave::GoBack);
    let ending = way.ending().ok_or("there is no file for this copy")?;
    let new = check(&f.updates(), ending).filter(|s| !back && s.version.is_newer_than(&running));
    let kept = f.kept_file(way).filter(|_| back);
    let (to, file) = match (&new, &kept) {
        (Some(s), _) => (&s.version, &s.path),
        (_, Some((version, path))) => (version, path),
        _ if back => return Err("the version before isn't kept".into()),
        // Nothing to install after all.
        _ => return if leave.is_some() { start(&program(way)?, reopen) } else { Ok(()) },
    };
    let record = Record { from: running.clone(), to: to.clone(), back, starts: 0 };
    record.write(f)?;
    if back {
        skip(&running);
        let _ = fs::remove_dir_all(f.updates());
    }
    match way {
        Way::Msi => {
            // Let go, so that the installer can read it.
            drop(new);
            start_helper(f, back, leave.is_some(), reopen)
        }
        Way::AppImage(image) => {
            let sum = new.as_ref().map(|s| s.sha256);
            replace_image(f, image, file, sum, &running, ending)?;
            if leave.is_some() { start(image, reopen) } else { Ok(()) }
        }
    }
}

fn program(way: &Way) -> Result<PathBuf, String> {
    match way {
        Way::Msi => std::env::current_exe().map_err(|e| e.to_string()),
        Way::AppImage(image) => Ok(image.clone()),
    }
}

/// `new` in the place of `image`, which is kept unless `new` is the one kept (without a `sum`).
fn replace_image(f: &Folders, image: &Path, new: &Path, sum: Option<[u8; 32]>, running: &Version, ending: &str) -> Result<(), String> {
    let said = |what: &str, e: io::Error| format!("{what}: {e}");
    let name = image.file_name().unwrap_or_default().to_string_lossy();
    let staged = image.with_file_name(format!(".{name}.new"));
    let stage = || -> io::Result<()> {
        // Never through a link that is there.
        let _ = fs::remove_file(&staged);
        fs::copy(new, &staged)?;
        #[cfg(unix)]
        fs::set_permissions(&staged, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        // (Windows flushes only what can be written.)
        let mut file = fs::OpenOptions::new().read(true).write(true).open(&staged)?;
        if sum.is_some() && sha256(&mut file) != sum {
            return Err(io::Error::other("it isn't the file that was checked"));
        }
        file.sync_all()?;
        drop(file);
        if sum.is_some() {
            // One back, and no more.
            let _ = fs::remove_dir_all(f.previous());
            create_private_dir_all(&f.previous())?;
            let part = f.previous().join("part");
            fs::copy(image, &part)?;
            fs::rename(part, f.previous().join(running.file_name(ending)))?;
        }
        fs::rename(&staged, image)
    };
    stage().map_err(|e| {
        let _ = fs::remove_file(&staged);
        said("the new version couldn't be put in place", e)
    })?;
    let _ = fs::remove_dir_all(if sum.is_some() { f.updates() } else { f.previous() });
    Ok(())
}

/// Starts `program`, which waits for this one to have gone.
fn start(program: &Path, reopen: Option<&Path>) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(reopen).stdin(Stdio::null());
    command.spawn().map(|_| ()).map_err(|e| format!("ProjectCraft couldn't be started again: {e}"))
}

/// A copy of this program, which Windows Installer can't replace while it runs, to install once this has gone.
/// (Windows takes a name with "update", "setup" or "install" in it for an installer's.)
fn start_helper(f: &Folders, back: bool, restart: bool, reopen: Option<&Path>) -> Result<(), String> {
    let exe = program(&Way::Msi)?;
    let copy = f.helper().join("projectcraft-handover.exe");
    let made = || -> io::Result<()> {
        create_private_dir_all(&f.helper())?;
        fs::copy(&exe, &copy)?;
        let mut command = Command::new(&copy);
        command.args(Job { back, program: restart.then(|| exe.clone()), reopen: reopen.map(Path::to_path_buf) }.args());
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(|_| ())
    };
    made().map_err(|e| format!("the installer couldn't be started: {e}"))
}

/// What the copy is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    back: bool,
    /// What to start afterwards, and with which plan.
    program: Option<PathBuf>,
    reopen: Option<PathBuf>,
}

impl Job {
    fn args(self) -> Vec<OsString> {
        let way = if self.back { "back" } else { "on" };
        let rest = self.program.into_iter().chain(self.reopen).map(PathBuf::into_os_string);
        [FINISH.into(), way.into()].into_iter().chain(rest).collect()
    }

    pub fn parse(args: &[OsString]) -> Option<Job> {
        let [first, way, rest @ ..] = args else { return None };
        let back = match way.to_str()? {
            "back" => true,
            "on" => false,
            _ => return None,
        };
        let path = |i: usize| rest.get(i).map(PathBuf::from);
        (first == FINISH && rest.len() <= 2).then(|| Job { back, program: path(0), reopen: path(1) })
    }
}

/// The copy's whole work. Whether it was installed; the next start says so if it wasn't.
pub fn finish(job: &Job, f: &Folders) -> bool {
    let installed = finish_with(job, f, &Way::Msi, &signed, &mut |msi| {
        let mut command = Command::new(system32("msiexec.exe"));
        command.arg("/i").arg(msi).args(["/passive", "/norestart", "/log"]).arg(f.helper().join("install.log"));
        // 3010 and 1641: installed, and Windows wants a restart.
        matches!(command.status().ok().and_then(|s| s.code()), Some(0 | 3010 | 1641))
    });
    if let Some(program) = &job.program
        && let Err(e) = start(program, job.reopen.as_deref())
    {
        eprintln!("{e}");
    }
    installed
}

fn finish_with(job: &Job, f: &Folders, way: &Way, check: Check<'_>, install: &mut dyn FnMut(&Path) -> bool) -> bool {
    let (Some(ending), Some(running), Ok(lock)) = (way.ending(), running(), open_lock(f)) else { return false };
    let began = Instant::now();
    while lock.try_lock().is_err() {
        // A window opened meanwhile, or the one that started this is still there.
        if began.elapsed() > WAIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let from = if job.back { f.previous() } else { f.updates() };
    // Open until it is installed: nobody can change it meanwhile.
    let Some(new) = check(&from, ending).filter(|s| s.version.is_newer_than(&running) != job.back) else { return false };
    let Signed { path, file, .. } = new;
    if !install(&path) {
        return false;
    }
    drop(file);
    turn(f, job.back);
    true
}

/// After an `.msi` was installed: it is this version's, and the one this version came from is kept.
fn turn(f: &Folders, back: bool) {
    if !back {
        let _ = fs::remove_dir_all(f.previous());
        let _ = fs::rename(f.current(), f.previous());
    }
    let _ = fs::remove_dir_all(f.current());
    let _ = fs::rename(if back { f.previous() } else { f.updates() }, f.current());
}

#[cfg(test)]
#[path = "self_update_tests.rs"]
mod tests;
