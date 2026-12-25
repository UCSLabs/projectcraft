//! `--files DIR`: the one folder an assistant may name files in. A name is taken from there, `..` is
//! refused, and with every link followed the file must still lie in it.

use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug)]
pub struct FilesDir {
    root: PathBuf,
}

pub(crate) fn folder(files: Option<&FilesDir>) -> Result<&FilesDir, String> {
    files.ok_or_else(|| {
        "files are for the plan's owner to allow: they can start this server with `--files FOLDER`, the one folder it may use. Ask them; don't look for another way".into()
    })
}

impl FilesDir {
    /// `dir` must be a folder that exists.
    pub fn new(dir: &Path) -> Result<FilesDir, String> {
        let root = dir.canonicalize().map_err(|e| format!("--files {}: {e}", dir.display()))?;
        if !root.is_dir() {
            return Err(format!("--files {}: not a folder", dir.display()));
        }
        Ok(FilesDir { root })
    }

    /// The same words whatever is wrong outside the folder: they don't tell what is there.
    fn outside(given: &str) -> String {
        let given: String = given.chars().take(200).collect();
        format!("{given}: only files inside the folder the owner gave can be used")
    }

    fn under(&self, given: &str) -> Result<PathBuf, String> {
        let p = Path::new(given);
        if given.trim().is_empty() || given.contains('\0') || p.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(FilesDir::outside(given));
        }
        Ok(self.root.join(p))
    }

    /// A plain file there is.
    pub fn existing(&self, given: &str) -> Result<PathBuf, String> {
        let real = self.under(given)?.canonicalize().ok().filter(|p| p.starts_with(&self.root) && p.is_file());
        real.ok_or_else(|| format!("{}, and there is no such file in it", FilesDir::outside(given)))
    }

    /// Where a new file goes: nothing of the name is there yet, not even a link.
    pub fn new_file(&self, given: &str) -> Result<PathBuf, String> {
        // lean: a link put there between this look and the write isn't seen; it takes someone who can already write in the folder.
        let to = self.under(given)?;
        let name = to.file_name().and_then(|n| n.to_str()).filter(|n| !n.starts_with('.') && !n.chars().any(char::is_control));
        let folder = to.parent().and_then(|p| p.canonicalize().ok()).filter(|p| p.starts_with(&self.root));
        let (Some(name), Some(folder)) = (name, folder) else { return Err(FilesDir::outside(given)) };
        let to = folder.join(name);
        if to.symlink_metadata().is_ok() {
            return Err(format!("{name} is already there: a new name is needed, as nothing is written over"));
        }
        Ok(to)
    }
}
