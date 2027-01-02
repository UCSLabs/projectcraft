//! What a problem report says of the program and the computer: a short fixed list, with nothing of a
//! plan but how much is in it.

use crate::{Session, faults};

/// What only the program around the plan knows. Fixed words, never a path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct About {
    pub version: String,
    /// The system and the processor, such as `linux x86_64`.
    pub platform: String,
    /// The kind of install, such as `AppImage`.
    pub install: String,
    /// What draws the window, such as `Vulkan`.
    pub graphics: String,
}

impl Session {
    pub fn diagnostics(&self, about: &About, dark: bool) -> String {
        let p = &self.project;
        let links: usize = p.tasks.iter().map(|t| t.preds.len()).sum();
        let error = faults::last().unwrap_or_else(|| "none".into());
        let lines = [
            ("Version", about.version.clone()),
            ("Platform", about.platform.clone()),
            ("Install", about.install.clone()),
            ("Graphics", about.graphics.clone()),
            ("Theme", if dark { "dark" } else { "light" }.into()),
            ("Tasks", p.tasks.len().to_string()),
            ("Resources", p.resources.len().to_string()),
            ("Links", links.to_string()),
            ("Last internal error", error),
        ];
        lines.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}: {v}\n")).collect()
    }
}
