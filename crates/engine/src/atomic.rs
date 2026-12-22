//! Crash-safe file replacement for saves.
//!
//! Adapted from craft-libs `crates/atomic` (rev 8f5a283), Copyright (c) 2026 ArtCraft Team and
//! the craft-libs contributors, MIT OR Apache-2.0. Cut down to the replace path ProjectCraft uses;
//! new and staging files are always owner-only.
//!
//! [`replace`] never truncates the destination in place. It writes a staging file in the **same
//! folder** (`.<name>.<pid>-<n>.craft_tmp`, which `file::sweep` knows), flushes it, renames it
//! over the destination and then, on Unix, flushes the folder as best effort. If a step fails
//! the destination keeps its bytes and the staging file is removed. A process killed mid-save
//! leaves the staging file behind; the destination is never broken.
//!
//! - **Order**: content flush (`F_FULLFSYNC` on Apple, falling back to `fsync` where a network
//!   share refuses it) < rename < folder flush.
//! - **Windows**: antivirus and indexers briefly lock files; the rename is retried with backoff.
//! - **Permissions**: new files are created 0600 on Unix. A replaced file keeps its mode.
//! - **Faults**: [`AtomicFs`] lets tests fail any step.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The file-system steps of a save. [`RealFs`] is the real disk; tests inject faults.
pub(crate) trait AtomicFs {
    /// Exclusively create a staging file, owner-only (0600 before the umask) on Unix.
    fn create_new(&self, path: &Path) -> io::Result<File>;
    /// Flush a written file to durable storage.
    fn sync(&self, file: &File) -> io::Result<()>;
    /// Rename `from` over `to`, replacing it atomically.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Remove a file.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Flush a folder's entries to durable storage (Unix); nothing elsewhere.
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
    /// Give the open staging file its final permissions.
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()>;
}

/// The real disk.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct RealFs;

impl AtomicFs for RealFs {
    fn create_new(&self, path: &Path) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // At creation: a chmod afterwards can't take back a handle already open.
            options.mode(0o600);
        }
        options.open(path)
    }

    fn sync(&self, file: &File) -> io::Result<()> {
        sync_file(file)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            sync_file(&File::open(dir)?)
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
            Ok(())
        }
    }

    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        file.set_permissions(perms)
    }
}

/// `sync_all`. On Apple that is `F_FULLFSYNC`; where the file system refuses it (SMB shares,
/// virtual file systems), a plain `fsync`.
fn sync_file(file: &File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        or_plain_fsync(file.sync_all(), || rustix::fs::fsync(file).map_err(io::Error::from))
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        file.sync_all()
    }
}

/// `full`, or `fsync()` when `full` failed only because `F_FULLFSYNC` is unsupported.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
fn or_plain_fsync(full: io::Result<()>, fsync: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    const ENOTTY: i32 = 25;
    const ENOTSUP: i32 = 45;
    match full {
        Err(e) if cfg!(target_vendor = "apple") && matches!(e.raw_os_error(), Some(ENOTSUP | ENOTTY)) => fsync(),
        other => other,
    }
}

/// Retries for a rename another process briefly holds the file for (see [`retry_rename`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RenameRetry {
    /// Retries after the first attempt (0 = none).
    pub attempts: u32,
    /// Delay before the first retry in milliseconds; doubles each time, at most 200 ms.
    pub first_delay_ms: u64,
}

impl RenameRetry {
    /// Windows: 7 retries from 10 ms. Elsewhere none.
    pub(crate) fn platform() -> Self {
        if cfg!(windows) { Self { attempts: 7, first_delay_ms: 10 } } else { Self { attempts: 0, first_delay_ms: 0 } }
    }
}

/// Replace `path` with what `fill` writes: stage beside it, flush, rename over it. On any error
/// `path` is as it was and no staging file is left.
pub(crate) fn replace(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let target = resolve_links(path)?;
    let (dir, name) = split(&target, path)?;
    let existing = std::fs::metadata(&target).ok();
    let existed = existing.is_some();
    if existing.as_ref().is_some_and(|m| m.is_file()) {
        check_writable(&target).map_err(|e| read_only_error(e, path))?;
    }

    let tmp = stage(fs, &dir, &name, path, existing.as_ref(), fill)?;

    if let Err(e) = retry_rename(retry, || fs.rename(&tmp, &target)) {
        let _ = fs.remove(&tmp);
        return Err(rename_error(e, path, existed));
    }

    // The new bytes are in place; a failed folder flush can't be undone and must not report the
    // save as failed.
    let _ = fs.sync_dir(&dir);
    Ok(())
}

/// A rename replaces a file the user can't write (Unix only needs the folder writable), so
/// refuse, as writing in place would. Opening for writing without truncating changes nothing.
#[cfg(unix)]
fn check_writable(target: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(target).map(drop)
}

/// Windows refuses to rename over a read-only file by itself.
#[cfg(not(unix))]
fn check_writable(_: &Path) -> io::Result<()> {
    Ok(())
}

/// The folder `target` is in and its file name. `path` is the caller's, for the error.
fn split(target: &Path, path: &Path) -> io::Result<(PathBuf, String)> {
    let name = target.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file path", path.display())))?;
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    Ok((dir, name.to_string_lossy().into_owned()))
}

/// Create a staging file in `dir`, fill it, give it the mode of the file it replaces (Unix) and
/// flush it. A leftover with the same name is skipped. On any failure it is removed.
fn stage(
    fs: &dyn AtomicFs,
    dir: &Path,
    name: &str,
    path: &Path,
    replaced: Option<&std::fs::Metadata>,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let existed = replaced.is_some();
    // Windows files carry only a read-only flag, and a read-only file can't be replaced.
    let perms = replaced.filter(|_| cfg!(unix)).map(|m| m.permissions());
    for _ in 0..8 {
        let tmp = dir.join(temp_name(name));
        let mut file = match fs.create_new(&tmp) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(write_error(e, path, dir, existed)),
        };
        let written = fill(&mut file)
            .map_err(|e| write_error(e, path, dir, existed))
            .and_then(|()| perms.map_or(Ok(()), |p| fs.set_permissions(&file, p).map_err(|e| permissions_error(e, path))))
            .and_then(|()| fs.sync(&file).map_err(|e| write_error(e, path, dir, existed)));
        drop(file);
        if written.is_err() {
            let _ = fs.remove(&tmp);
        }
        return written.map(|()| tmp);
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: could not create a temporary file", dir.display())))
}

/// The longest pause between two rename attempts.
const MAX_RETRY_DELAY_MS: u64 = 200;

/// Retry `rename` with backoff while another process holds the file: `PermissionDenied`, or on
/// Windows a sharing or lock violation.
fn retry_rename(retry: RenameRetry, mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut delay = retry.first_delay_ms.min(MAX_RETRY_DELAY_MS);
    let mut left = retry.attempts;
    loop {
        match rename() {
            Err(e) if is_transient_lock(&e) && left > 0 => {
                left -= 1;
                if delay > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(delay));
                }
                delay = delay.saturating_mul(2).min(MAX_RETRY_DELAY_MS);
            }
            r => return r,
        }
    }
}

fn is_transient_lock(e: &io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    e.kind() == io::ErrorKind::PermissionDenied || (cfg!(windows) && matches!(e.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)))
}

/// Symbolic links followed before giving up (a loop, or an absurd chain).
const MAX_LINKS: usize = 40;

/// The file a chain of symbolic links ends at (`path` itself when it is not a link), so the link
/// is kept and the file it names is written. A dangling link names the file to create.
fn resolve_links(path: &Path) -> io::Result<PathBuf> {
    let mut p = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {
                let to = std::fs::read_link(&p).map_err(|e| io::Error::new(e.kind(), format!("cannot save {}: {e}", path.display())))?;
                p = match p.parent() {
                    Some(dir) if to.is_relative() => dir.join(to),
                    _ => to,
                };
            }
            _ => return Ok(p),
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, format!("cannot save {}: too many levels of symbolic links", path.display())))
}

/// A unique hidden staging name beside `file`: `.<first 64 chars>.<pid>-<n>.craft_tmp`.
fn temp_name(file: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stem: String = file.chars().take(64).collect();
    format!(".{stem}.{}-{n}.craft_tmp", std::process::id())
}

/// The end of an error message: whether the original file was left as it was.
fn unchanged(existed: bool) -> &'static str {
    if existed { "; the original file was not changed" } else { "" }
}

fn write_error(e: io::Error, path: &Path, dir: &Path, existed: bool) -> io::Error {
    let kept = unchanged(existed);
    let msg = match e.kind() {
        io::ErrorKind::NotFound => format!("cannot save {}: the folder {} does not exist ({e}){kept}", path.display(), dir.display()),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!("cannot save {}: the folder {} is not writable ({e}){kept}", path.display(), dir.display())
        }
        io::ErrorKind::StorageFull => format!("cannot save {}: the disk is full ({e}){kept}", path.display()),
        _ => format!("cannot save {}: {e}{kept}", path.display()),
    };
    io::Error::new(e.kind(), msg)
}

fn permissions_error(e: io::Error, path: &Path) -> io::Error {
    let msg = format!("cannot save {}: the new file cannot be given the original's permissions ({e}){}", path.display(), unchanged(true));
    io::Error::new(e.kind(), msg)
}

fn read_only_error(e: io::Error, path: &Path) -> io::Error {
    let kept = unchanged(true);
    let msg = match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!("cannot save {}: the file is read-only ({e}){kept}", path.display())
        }
        _ => format!("cannot save {}: {e}{kept}", path.display()),
    };
    io::Error::new(e.kind(), msg)
}

fn rename_error(e: io::Error, path: &Path, existed: bool) -> io::Error {
    let kept = unchanged(existed);
    let msg = if is_cross_device(&e) {
        format!("cannot save {}: the temporary file is on a different volume than the destination ({e}){kept}", path.display())
    } else if e.kind() == io::ErrorKind::PermissionDenied {
        format!("cannot save {}: the file is locked or read-only ({e}){kept}", path.display())
    } else {
        format!("cannot save {}: {e}{kept}", path.display())
    };
    io::Error::new(e.kind(), msg)
}

fn is_cross_device(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::CrossesDevices || (cfg!(unix) && e.raw_os_error() == Some(18)) || (cfg!(windows) && e.raw_os_error() == Some(17))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::io::Write;

    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let d = std::env::temp_dir().join(format!("projectcraft-atomic-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn assert_no_temp(dir: &Path) {
        let left: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".craft_tmp"))
            .collect();
        assert!(left.is_empty(), "staging files left behind: {left:?}");
    }

    const ORIGINAL: &[u8] = b"the user's precious original plan";
    const NO_RETRY: RenameRetry = RenameRetry { attempts: 0, first_delay_ms: 0 };

    #[derive(Default)]
    struct Faulty {
        events: RefCell<Vec<&'static str>>,
        fail_sync: bool,
        fail_rename: bool,
        locked_renames: Cell<u32>,
        renames: Cell<u32>,
        fail_permissions: bool,
        fail_sync_dir: bool,
    }

    impl AtomicFs for Faulty {
        fn create_new(&self, path: &Path) -> io::Result<File> {
            self.events.borrow_mut().push("create_new");
            RealFs.create_new(path)
        }
        fn sync(&self, file: &File) -> io::Result<()> {
            self.events.borrow_mut().push("sync_file");
            if self.fail_sync {
                return Err(io::Error::new(io::ErrorKind::StorageFull, "injected: no space left on device"));
            }
            RealFs.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            self.events.borrow_mut().push("rename");
            self.renames.set(self.renames.get() + 1);
            if self.fail_rename {
                return Err(io::Error::other("injected rename failure"));
            }
            if self.locked_renames.get() > 0 {
                self.locked_renames.set(self.locked_renames.get() - 1);
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: sharing violation"));
            }
            RealFs.rename(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            self.events.borrow_mut().push("remove");
            RealFs.remove(path)
        }
        fn sync_dir(&self, dir: &Path) -> io::Result<()> {
            self.events.borrow_mut().push("sync_dir");
            if self.fail_sync_dir {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: folder flush failed"));
            }
            RealFs.sync_dir(dir)
        }
        fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
            self.events.borrow_mut().push("set_permissions");
            if self.fail_permissions {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "injected: operation not permitted"));
            }
            RealFs.set_permissions(file, perms)
        }
    }

    fn write(fs: &dyn AtomicFs, retry: RenameRetry, p: &Path, bytes: &[u8]) -> io::Result<()> {
        replace(fs, retry, p, |f| f.write_all(bytes))
    }

    #[test]
    fn replaces_and_creates() {
        let d = TempDir::new("ok");
        let p = d.0.join("plan.projectcraft");
        write(&RealFs, NO_RETRY, &p, b"first").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"first");
        write(&RealFs, NO_RETRY, &p, b"second, longer").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"second, longer");
        assert_no_temp(&d.0);
    }

    #[test]
    fn a_missing_folder_is_an_error_naming_it() {
        let d = TempDir::new("parent");
        let folder = d.0.join("a/b");
        let msg = write(&RealFs, NO_RETRY, &folder.join("out.projectcraft"), b"x").unwrap_err().to_string();
        assert!(msg.contains(&folder.display().to_string()), "{msg}");
        assert!(!folder.exists(), "no folder is created");
    }

    #[test]
    fn a_failed_flush_keeps_the_original() {
        let d = TempDir::new("flush");
        let p = d.0.join("plan.projectcraft");
        std::fs::write(&p, ORIGINAL).unwrap();
        let fs = Faulty { fail_sync: true, ..Default::default() };
        assert_eq!(write(&fs, NO_RETRY, &p, &[7u8; 4096]).map_err(|e| e.kind()), Err(io::ErrorKind::StorageFull));
        assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);
        assert_eq!(fs.renames.get(), 0);
        assert_no_temp(&d.0);
    }

    #[test]
    fn a_failed_rename_keeps_the_original() {
        let d = TempDir::new("rename");
        let p = d.0.join("plan.projectcraft");
        std::fs::write(&p, ORIGINAL).unwrap();
        let fs = Faulty { fail_rename: true, ..Default::default() };
        assert!(write(&fs, NO_RETRY, &p, b"new").is_err());
        assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);
        assert_no_temp(&d.0);
    }

    #[test]
    fn a_locked_target_is_retried() {
        let d = TempDir::new("locked");
        let p = d.0.join("plan.projectcraft");
        std::fs::write(&p, ORIGINAL).unwrap();
        let fs = Faulty { locked_renames: Cell::new(2), ..Default::default() };
        write(&fs, RenameRetry { attempts: 3, first_delay_ms: 1 }, &p, b"new").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"new");
        assert_eq!(fs.renames.get(), 3);
        assert_no_temp(&d.0);
    }

    #[test]
    fn retry_delays_are_capped() {
        let d = TempDir::new("cap");
        let p = d.0.join("plan.projectcraft");
        let fs = Faulty { locked_renames: Cell::new(2), ..Default::default() };
        let started = std::time::Instant::now();
        write(&fs, RenameRetry { attempts: 2, first_delay_ms: 60_000 }, &p, b"new").unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert_eq!(fs.renames.get(), 3);
    }

    /// Unix only: Windows files keep no mode, so there is nothing to carry over.
    #[cfg(unix)]
    #[test]
    fn failing_to_keep_permissions_fails_the_save() {
        let d = TempDir::new("perms");
        let p = d.0.join("plan.projectcraft");
        std::fs::write(&p, ORIGINAL).unwrap();
        let fs = Faulty { fail_permissions: true, ..Default::default() };
        let msg = write(&fs, NO_RETRY, &p, b"new").unwrap_err().to_string();
        assert!(msg.contains("permissions"), "{msg}");
        assert_eq!(std::fs::read(&p).unwrap(), ORIGINAL);
        assert_eq!(fs.renames.get(), 0);
        assert_no_temp(&d.0);
    }

    #[cfg(unix)]
    #[test]
    fn new_files_are_owner_only_and_replaced_files_keep_their_mode() {
        use std::os::unix::fs::PermissionsExt;
        let d = TempDir::new("modes");
        let fresh = d.0.join("new.projectcraft");
        write(&RealFs, NO_RETRY, &fresh, b"x").unwrap();
        assert_eq!(std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o077, 0, "nothing for group or others");
        let shared = d.0.join("shared.projectcraft");
        std::fs::write(&shared, ORIGINAL).unwrap();
        std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o640)).unwrap();
        write(&RealFs, NO_RETRY, &shared, b"replacement").unwrap();
        assert_eq!(std::fs::metadata(&shared).unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn content_is_flushed_before_the_rename_and_the_folder_after() {
        let d = TempDir::new("order");
        let p = d.0.join("plan.projectcraft");
        std::fs::write(&p, ORIGINAL).unwrap();
        let fs = Faulty::default();
        write(&fs, NO_RETRY, &p, b"durable").unwrap();
        let events = fs.events.into_inner();
        let at = |e| events.iter().position(|&x| x == e).unwrap();
        assert!(at("sync_file") < at("rename"), "{events:?}");
        #[cfg(unix)]
        assert!(at("rename") < at("sync_dir"), "{events:?}");
    }

    #[test]
    fn a_failed_folder_flush_still_saves() {
        let d = TempDir::new("sync-dir");
        let p = d.0.join("plan.projectcraft");
        let fs = Faulty { fail_sync_dir: true, ..Default::default() };
        write(&fs, NO_RETRY, &p, b"saved").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"saved");
        assert_no_temp(&d.0);
    }

    #[test]
    fn only_an_unsupported_full_flush_falls_back() {
        let unsupported = || Err(io::Error::from_raw_os_error(45));
        let fallback = or_plain_fsync(unsupported(), || Ok(()));
        assert_eq!(fallback.is_ok(), cfg!(target_vendor = "apple"));
        assert!(or_plain_fsync(Err(io::Error::other("disk")), || Ok(())).is_err());
    }
}
