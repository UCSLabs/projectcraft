//! Several windows, each the program started again with a plan of its own: a plan is open in one
//! at a time, and untitled ones keep recovery copies of their own.
//!
//! Kept apart by the operating system's file locks, on empty files in the app's recovery folder:
//! a lock goes when its program ends, however it ends.
//! lean: not across users or computers sharing a folder; needs a lock beside the plan.

use std::fs::{File, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::App;

/// Most untitled plans that keep recovery copies at once.
const MAX_UNTITLED: usize = 50;

/// The plan this window has, for as long as this is kept.
#[derive(Debug, Default)]
pub(crate) struct Held {
    key: Option<PathBuf>,
    _lock: Option<File>,
}

/// Locks the empty file at `path`: `None` when another window has it.
fn lock(path: &Path) -> Option<std::io::Result<File>> {
    let file = match File::options().create(true).truncate(false).write(true).open(path) {
        Ok(f) => f,
        Err(e) => return Some(Err(e)),
    };
    match file.try_lock() {
        Ok(()) => Some(Ok(file)),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Error(e)) => Some(Err(e)),
    }
}

/// `path` however it was written, though the file may not exist yet.
fn whole(path: &Path) -> Option<PathBuf> {
    let there = || {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Some(parent.canonicalize().ok()?.join(path.file_name()?))
    };
    path.canonicalize().ok().or_else(there)
}

/// An untitled plan's recovery copy, in a folder other windows use too: the first no window has,
/// with one left by a crash first when it is to be `offered`, else one without.
pub(crate) fn untitled_copy(dir: &Path, offered: bool) -> (PathBuf, Option<File>) {
    let first = dir.join(crate::recovery::UNTITLED_RECOVERY);
    if projectcraft_engine::create_private_dir_all(dir).is_err() {
        return (first, None);
    }
    let name = |n: usize| if n == 1 { first.clone() } else { dir.join(format!("untitled-{n}.projectcraft.recovery")) };
    let copies = (1..=MAX_UNTITLED).map(|n| (name(n), dir.join(format!("untitled-{n}.lock"))));
    let (left, free): (Vec<_>, Vec<_>) = copies.partition(|(copy, _)| copy.is_file());
    let order = if offered { left.into_iter().chain(free) } else { free.into_iter().chain(left) };
    for (copy, at) in order {
        match lock(&at) {
            Some(Ok(file)) => return (copy, Some(file)),
            // Without locks, as one window always was.
            Some(Err(_)) => return (first, None),
            None => {}
        }
    }
    (first, None)
}

impl App {
    /// The plan at `path` for this window; an error, to show, when another has it.
    pub(crate) fn hold(&self, path: &Path) -> Result<Held, String> {
        let Some((dir, key)) = self.lock_dir().zip(whole(path)) else { return Ok(Held::default()) };
        if let Some(own) = self.held.as_ref().filter(|h| h.key.as_ref() == Some(&key)) {
            // A copy of the handle holds the same lock.
            let _lock = own._lock.as_ref().and_then(|f| f.try_clone().ok());
            return Ok(Held { key: Some(key), _lock });
        }
        if projectcraft_engine::create_private_dir_all(dir).is_err() {
            return Ok(Held::default());
        }
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        match lock(&dir.join(format!("open-{:016x}.lock", hash.finish()))) {
            Some(held) => Ok(Held { key: Some(key), _lock: held.ok() }),
            None => Err(crate::i18n::fmt(tl!("{path} is open in another window"), &[("path", &path.display().to_string())])),
        }
    }

    /// The window the owner asked for since the last call, and the plan to open in it (for the
    /// shell to start).
    pub fn take_window_request(&mut self) -> Option<Option<PathBuf>> {
        self.window_request.take()
    }

    /// Opens the plan at `path` in a window of its own.
    pub(crate) fn open_in_new_window(&mut self, path: &Path) {
        match self.hold(path) {
            // Let go again at once, for the new window to take.
            Ok(_) if self.path.as_deref().and_then(whole) != whole(path) => {
                self.window_request = Some(Some(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())));
            }
            Ok(_) => self.status = tl!("That is the open plan: choose another").to_owned(),
            Err(why) => self.status = why,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectcraft_engine::{Session, sample};
    use serde_json::json;
    use std::time::Duration;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("projectcraft-windows-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn window(dir: &Path, path: Option<&Path>) -> App {
        let session = path.map_or_else(sample, |p| Session::open(p).unwrap());
        let mut a = App::new(session, path.map(Path::to_path_buf));
        a.keep_recovery(Some(dir.join("recovery")), false);
        a
    }

    #[test]
    fn a_plan_is_open_in_one_window_at_a_time() {
        let dir = dir("one");
        let (plan, other) = (dir.join("plan.projectcraft"), dir.join("other.projectcraft"));
        for p in [&plan, &other] {
            sample().save_to(p).unwrap();
        }
        let mut a = window(&dir, Some(&plan));
        let mut b = window(&dir, Some(&other));
        b.open_path(&dir.join(".").join("plan.projectcraft"));
        assert!(b.status.contains("another window"), "{}", b.status);
        assert_eq!(b.path.as_deref(), Some(other.as_path()));
        b.file_picked(crate::FileRequest::SaveAs, Some(plan.clone()));
        assert!(b.status.contains("another window") && b.path.as_deref() == Some(other.as_path()), "{}", b.status);
        b.open_in_new_window(&plan);
        assert!(b.take_window_request().is_none());
        // Started on a plan that is open: an untitled one, and why.
        let c = window(&dir, Some(&plan));
        assert!(c.path.is_none() && c.status.contains("another window"), "{}", c.status);
        // Its own again is fine, and another once the first window has left it.
        a.open_path(&plan);
        assert!(a.status.starts_with("Opened"), "{}", a.status);
        b.open_path(&plan);
        assert!(b.status.contains("another window"));
        a.file_picked(crate::FileRequest::SaveAs, Some(dir.join("third.projectcraft")));
        b.open_path(&plan);
        assert!(b.status.starts_with("Opened"), "{}", b.status);
        drop(b);
        a.open_in_new_window(&plan);
        assert_eq!(a.take_window_request(), Some(Some(plan)));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn untitled_plans_keep_their_own_recovery_copies() {
        let dir = dir("untitled");
        let edited = |name: &str| {
            let mut a = window(&dir, None);
            a.run("task.add", json!({"name": name}));
            a.tick(Duration::from_secs(1));
            a
        };
        let (a, b) = (edited("One"), edited("Two"));
        let copies =
            || std::fs::read_dir(dir.join("recovery")).unwrap().filter(|f| f.as_ref().unwrap().path().extension().unwrap() == "recovery").count();
        assert_eq!(copies(), 2);
        assert!(!window(&dir, None).recovery_offered(), "both are in use");
        // Both crash: each is offered to a window.
        drop((a, b));
        let (c, d) = (window(&dir, None), window(&dir, None));
        assert!(c.recovery_offered() && d.recovery_offered());
        assert!(!window(&dir, None).recovery_offered());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
