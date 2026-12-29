//! Which plans are open in a window: the operating system's file locks, on empty files in the app's
//! recovery folder. A lock goes when its program ends, however it ends.
//! lean: not across users or computers sharing a folder; needs a lock beside the plan.

use std::fs::{File, TryLockError};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

/// Locks the empty file at `path`: `None` when another window has it.
pub fn lock(path: &Path) -> Option<std::io::Result<File>> {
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
pub fn whole(path: &Path) -> Option<PathBuf> {
    let there = || {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Some(parent.canonicalize().ok()?.join(path.file_name()?))
    };
    path.canonicalize().ok().or_else(there)
}

/// The file in `dir` that is locked while the plan at `key` ([`whole`]) is open.
pub fn plan_lock(dir: &Path, key: &Path) -> PathBuf {
    let mut hash = DefaultHasher::new();
    key.hash(&mut hash);
    dir.join(format!("open-{:016x}.lock", hash.finish()))
}
