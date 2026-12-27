//! Files by path. A browser gives a page no disk, so there ([`memory`]) those the person picked,
//! and those saved, are kept in the page's memory under a path of their own; the shell puts them
//! in and hands out what was written, as downloads.

use std::io;
use std::path::{Path, PathBuf};

#[cfg(any(test, target_arch = "wasm32"))]
pub mod memory;

/// The bytes of the file at `path`, read no further than one past `most`: a caller refuses one longer.
pub fn read(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::io::Read as _;
        let mut bytes = Vec::new();
        std::fs::File::open(path)?.take(most.saturating_add(1)).read_to_end(&mut bytes)?;
        Ok(bytes)
    }
    #[cfg(target_arch = "wasm32")]
    memory::read(path, most)
}

pub fn is_file(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return path.is_file();
    #[cfg(target_arch = "wasm32")]
    memory::is_file(path)
}

/// The files in a folder, in no order; none when it can't be read.
pub fn list(folder: &Path) -> Vec<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok).map(|f| f.path()).collect();
    #[cfg(target_arch = "wasm32")]
    memory::list(folder)
}

/// In a browser the shell is told that it was renamed, not written.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::rename(from, to);
    #[cfg(target_arch = "wasm32")]
    memory::rename(from, to)
}

pub fn remove(path: &Path) -> io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::remove_file(path);
    #[cfg(target_arch = "wasm32")]
    memory::remove(path)
}
