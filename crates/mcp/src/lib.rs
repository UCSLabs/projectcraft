//! ProjectCraft's MCP server (Model Context Protocol, JSON-RPC 2.0, one message a line): an AI
//! assistant works on one plan through the same commands as the window ([`Server::serve`]).
//!
//! It gets only what the plan's owner allowed when starting it ([`Policy`]):
//! - looking and ordinary edits, which are undoable and stay in memory;
//! - what removes work (deleting tasks, clearing a baseline), and saving over the plan's file, only
//!   when named with `--allow`;
//! - files only inside the folder given with `--files` ([`files`]), and there never one written over
//!   by an export.
//!
//! The words in a plan were written by people the owner may not know. They are only ever data: what
//! is allowed is settled at the start, and nothing read from a plan changes it.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(not(target_arch = "wasm32"))]
pub mod control;
pub mod files;
mod server;
mod tools;

use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};

pub use files::FilesDir;
use projectcraft_engine::{MAX_FILE_BYTES, Session};
pub use server::{MAX_LINE, Server};

/// What an assistant may do only when the owner said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Allow {
    /// Take work away: delete tasks, clear a baseline, put another plan in this one's place.
    Destructive,
    /// Write the plan back to its file, one inserted in it to its own, or its work to its resource pool.
    Save,
}

impl Allow {
    pub const ALL: [Allow; 2] = [Allow::Destructive, Allow::Save];

    pub fn name(self) -> &'static str {
        match self {
            Allow::Destructive => "destructive",
            Allow::Save => "save",
        }
    }
}

/// What the owner allows beyond looking and undoable edits.
#[derive(Clone, Debug, Default)]
pub struct Policy {
    pub allow: Vec<Allow>,
    pub files: Option<FilesDir>,
}

impl Policy {
    /// Adds what an option of the command line allows: `--allow` or `--files`, and its value.
    pub fn option(&mut self, name: &str, value: &str) -> Result<(), String> {
        match name {
            "--files" => self.files = Some(FilesDir::new(Path::new(value))?),
            "--allow" => {
                self.allow.push(Allow::ALL.into_iter().find(|w| w.name() == value).ok_or_else(|| format!("--allow {value}: destructive or save"))?)
            }
            _ => return Err(format!("unknown option {name}")),
        }
        Ok(())
    }
}

/// The program's settings folder: macOS `~/Library/Application Support/ProjectCraft`, Windows
/// `%APPDATA%\ProjectCraft`, otherwise `$XDG_CONFIG_HOME/projectcraft` or `~/.config/projectcraft`.
/// `PROJECTCRAFT_PROFILE_DIR` overrides the whole folder for isolated runs.
pub fn settings_dir() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PROJECTCRAFT_PROFILE_DIR").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/ProjectCraft"))
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("ProjectCraft"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|c| c.join("projectcraft"))
    }
}

/// The folder of untitled plans' recovery copies, and of the locks of the plans open in windows.
pub fn recovery_dir() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("recovery"))
}

/// The words the owner added to the spelling checker.
pub fn words_file() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("words.txt"))
}

/// The folder of the owner's report library.
pub fn library_dir() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("reports"))
}

/// The file the plan was opened from, and what it held then or when last saved.
struct Own {
    path: PathBuf,
    held: u64,
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// Which version of a plan is in the file `path`. One too large to be a plan is only read as far as that shows.
fn version(path: &Path) -> Result<u64, String> {
    let mut bytes = Vec::new();
    let read = File::open(path).and_then(|f| f.take(MAX_FILE_BYTES.saturating_add(1)).read_to_end(&mut bytes));
    read.map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(fingerprint(&bytes))
}

/// The plan an assistant works on.
pub struct Plan {
    pub session: Session,
    own: Option<Own>,
    /// The plan is open in a window: its owner saves it there.
    in_window: bool,
    /// Which of the plans opened there was last asked about ([`Server::lent`]).
    which: Option<u64>,
    /// The owner has opened another since the assistant last read what it works on.
    another: bool,
    policy: Policy,
}

impl Plan {
    /// A plan of no file, such as the sample.
    pub fn set_library(&mut self, library: Option<projectcraft_engine::library::Library>) {
        self.session.set_library(library);
    }

    pub fn set_words(&mut self, file: Option<&Path>) {
        self.session.set_words(file);
    }

    pub fn new(session: Session, policy: Policy) -> Plan {
        Plan { session, own: None, in_window: false, which: None, another: false, policy }
    }

    /// The plan open in a window, which lends its session for each message ([`Server::lent`]).
    pub fn in_window(policy: Policy) -> Plan {
        let empty = projectcraft_engine::model::Project::new("", projectcraft_engine::time::Date::EPOCH);
        Plan { in_window: true, ..Plan::new(Session::new(empty), policy) }
    }

    /// The plan in the `.projectcraft` file `path`.
    pub fn open(path: &Path, policy: Policy) -> Result<Plan, String> {
        if projectcraft_engine::is_xml(path) {
            return Err(format!("{}: this server works on .projectcraft files", path.display()));
        }
        // Before it is read: a change in between is found when it is saved, not missed.
        let held = version(path)?;
        let session = Session::open(path).map_err(|e| e.to_string())?;
        Ok(Plan { own: Some(Own { path: path.to_path_buf(), held }), ..Plan::new(session, policy) })
    }

    fn may(&self, what: Allow, doing: &str) -> Result<(), String> {
        if self.policy.allow.contains(&what) {
            return Ok(());
        }
        let (start, space, name) = if self.in_window { ("the window", "=", what.name()) } else { ("this server", " ", what.name()) };
        Err(format!(
            "{doing} is for the plan's owner to allow: they can start {start} with `--allow{space}{name}`. Ask them; don't look for another way"
        ))
    }

    /// Whether the plan's own file holds it as it is now.
    fn is_saved(&self) -> Result<bool, String> {
        let Some(own) = &self.own else { return Ok(false) };
        let now = fingerprint(self.session.save_json().map_err(|e| e.to_string())?.as_bytes());
        Ok(now == own.held && version(&own.path)? == now)
    }

    /// Saves the plan to its own file, unless that has changed since it was opened or last saved;
    /// or, given `copy`, to a new file in the folder of files.
    fn save(&mut self, copy: Option<&str>, include: bool) -> Result<PathBuf, String> {
        if let Some(name) = copy {
            let files = files::folder(self.policy.files.as_ref())?;
            if Path::new(name).extension().and_then(|e| e.to_str()) != Some("projectcraft") {
                return Err("a plan is saved as a .projectcraft file; file.export writes other kinds".into());
            }
            // Pictures it links to are read only from the folder the owner gave.
            let before = self.session.hold_to(projectcraft_engine::Others::In(files.root().to_path_buf()));
            let saved = files.new_file(name, |to| {
                let done = if include { self.session.save_copy_with_pictures(to) } else { self.session.save_copy_to(to) };
                done.map_err(|e| e.to_string()).map(|()| to.to_path_buf())
            });
            self.session.hold_to(before);
            return saved;
        }
        if self.in_window {
            return Err("the plan is open in its owner's window: they save it there. Tell them it has changed".into());
        }
        self.may(Allow::Save, "saving over the plan's file")?;
        let own = self.own.as_mut().ok_or("this plan has no file yet: give `copy`, the name of a new one")?;
        // lean: a save by another program between this look and the write isn't seen, and is kept as the
        // `.bak`; a lock would have to be taken by every program that saves plans.
        if version(&own.path)? != own.held {
            return Err(
                "the plan's file has been changed by someone else since it was opened here: nothing was written. Save a `copy` instead".into()
            );
        }
        // What is written here, not what is there afterwards: that may be someone else's by then.
        let held = fingerprint(self.session.save_json().map_err(|e| e.to_string())?.as_bytes());
        self.session.save_to(&own.path).map_err(|e| e.to_string())?;
        own.held = held;
        Ok(own.path.clone())
    }
}

#[cfg(test)]
mod tests;
