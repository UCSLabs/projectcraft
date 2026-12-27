//! The files of a page, in its memory: gone with the page.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// The most kept at once: a page has at most 4 GB in all, and a plan is worked on in some of it.
const MOST: usize = 512 * 1024 * 1024;

/// What became of a file since the shell last asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Written(PathBuf, Rc<[u8]>),
    Removed(PathBuf),
    Renamed(PathBuf, PathBuf),
}

#[derive(Default)]
struct Disk {
    files: BTreeMap<PathBuf, Rc<[u8]>>,
    changes: Vec<Change>,
}

thread_local! {
    // A page has one thread.
    static DISK: RefCell<Disk> = RefCell::default();
}

impl Disk {
    fn put(&mut self, path: &Path, bytes: Rc<[u8]>) -> io::Result<()> {
        let others = self.files.iter().filter(|(p, _)| *p != path).map(|(_, b)| b.len()).fold(0, usize::saturating_add);
        if others.saturating_add(bytes.len()) > MOST {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "too many large files are open in this page: reload it"));
        }
        self.files.insert(path.to_path_buf(), bytes);
        Ok(())
    }
}

/// A file the person picked.
pub fn put(path: &Path, bytes: Vec<u8>) -> io::Result<()> {
    DISK.with_borrow_mut(|d| d.put(path, bytes.into()))
}

/// A file the program wrote, for [`take_changes`].
pub(crate) fn write(path: &Path, bytes: Vec<u8>) -> io::Result<()> {
    let bytes: Rc<[u8]> = bytes.into();
    DISK.with_borrow_mut(|d| {
        d.put(path, bytes.clone())?;
        d.changes.push(Change::Written(path.to_path_buf(), bytes));
        Ok(())
    })
}

/// What the program wrote and removed since this was last asked, in order.
pub fn take_changes() -> Vec<Change> {
    DISK.with_borrow_mut(|d| std::mem::take(&mut d.changes))
}

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "there is no such file in this page")
}

pub(super) fn read(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let most = usize::try_from(most.saturating_add(1)).unwrap_or(usize::MAX);
    DISK.with_borrow(|d| d.files.get(path).map(|b| b.iter().take(most).copied().collect())).ok_or_else(missing)
}

pub(super) fn is_file(path: &Path) -> bool {
    DISK.with_borrow(|d| d.files.contains_key(path))
}

pub(super) fn list(folder: &Path) -> Vec<PathBuf> {
    DISK.with_borrow(|d| d.files.keys().filter(|p| p.parent() == Some(folder)).cloned().collect())
}

/// Forgets a file the browser couldn't keep, and tells nobody.
pub fn forget(path: &Path) {
    DISK.with_borrow_mut(|d| _ = d.files.remove(path));
}

pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    DISK.with_borrow_mut(|d| {
        // Counted once: it is in one place or the other.
        let bytes = d.files.remove(from).ok_or_else(missing)?;
        if let Err(e) = d.put(to, bytes.clone()) {
            d.files.insert(from.to_path_buf(), bytes);
            return Err(e);
        }
        d.changes.push(Change::Renamed(from.to_path_buf(), to.to_path_buf()));
        Ok(())
    })
}

pub(super) fn remove(path: &Path) -> io::Result<()> {
    DISK.with_borrow_mut(|d| {
        d.files.remove(path).ok_or_else(missing)?;
        d.changes.push(Change::Removed(path.to_path_buf()));
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_kept_read_and_handed_out() {
        let (a, b) = (Path::new("/a.xml"), Path::new("/b.projectcraft"));
        put(a, b"picked".to_vec()).unwrap();
        assert!(is_file(a) && !is_file(b) && take_changes().is_empty(), "what was picked is not handed back");
        assert_eq!(read(a, 100).unwrap(), b"picked");
        assert_eq!(read(a, 2).unwrap().len(), 3, "one past the most, so that it is seen to be too long");
        assert_eq!(read(b, 1).unwrap_err().kind(), io::ErrorKind::NotFound);
        write(b, b"1".to_vec()).unwrap();
        write(b, b"2".to_vec()).unwrap();
        remove(a).unwrap();
        assert!(remove(a).is_err());
        let of = |c: &[u8]| Change::Written(b.into(), c.into());
        assert_eq!(take_changes(), [of(b"1"), of(b"2"), Change::Removed(a.into())]);
        assert!(take_changes().is_empty() && read(b, 9).unwrap() == b"2");
    }

    #[test]
    fn a_renamed_file_is_told_from_one_written() {
        let (a, b) = (Path::new("/r.recovery"), Path::new("/r.recovery.kept-1"));
        put(a, b"plan".to_vec()).unwrap();
        rename(a, b).unwrap();
        assert!(!is_file(a) && read(b, 9).unwrap() == b"plan" && list(Path::new("/")).contains(&b.to_path_buf()));
        assert_eq!(take_changes(), [Change::Renamed(a.into(), b.into())]);
    }
}
