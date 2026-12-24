//! The app's settings folder and what's kept in it: the recent-files list (`recent-files.txt`, one
//! path a line), the autosave switch (`autosave.txt`, `off` when turned off) and an untitled
//! project's recovery copy (`recovery/`).

use std::path::PathBuf;

use projectcraft_engine::model::DateFormat;

/// The settings folder: macOS `~/Library/Application Support/ProjectCraft`, Windows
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

fn recent_file() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("recent-files.txt"))
}

/// The recent-files list, with files that no longer exist pruned. Empty when there is none or it can't be read.
pub fn load_recent() -> Vec<PathBuf> {
    // Capped read: the file is ours, but a damaged one shouldn't cost memory.
    let mut bytes = Vec::new();
    if let Some(Ok(f)) = recent_file().map(std::fs::File::open) {
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(f, 64 * 1024), &mut bytes);
    }
    let text = String::from_utf8_lossy(&bytes);
    projectcraft_ui_egui::parse_recent(&text).into_iter().filter(|p| p.exists()).collect()
}

/// Writes the recent-files list, followed by what other windows have put there since.
/// A failure only loses the list, so it's reported and otherwise ignored.
pub fn save_recent(list: &[PathBuf]) {
    let mut list = list.to_vec();
    let others: Vec<PathBuf> = load_recent().into_iter().filter(|p| !list.contains(p)).collect();
    list.extend(others);
    list.truncate(projectcraft_ui_egui::MAX_RECENT);
    let Some(file) = recent_file() else {
        return;
    };
    let result = file
        .parent()
        .map_or(Ok(()), projectcraft_engine::create_private_dir_all)
        .and_then(|()| projectcraft_engine::write_private(&file, projectcraft_ui_egui::recent_text(&list).as_bytes()));
    if let Err(e) = result {
        eprintln!("couldn't save the recent-files list to {}: {e}", file.display());
    }
}

/// The folder for an untitled project's recovery copy.
pub fn recovery_dir() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("recovery"))
}

/// The files of the settings.
const DATES: &str = "dates.txt";
const AUTOSAVE: &str = "autosave.txt";
const START_SCREEN: &str = "start-screen.txt";
const RIBBON: &str = "ribbon.txt";

fn read(name: &str) -> String {
    let mut bytes = Vec::new();
    if let Some(Ok(f)) = settings_dir().map(|d| std::fs::File::open(d.join(name))) {
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(f, 64), &mut bytes);
    }
    String::from_utf8_lossy(&bytes).trim().to_owned()
}

/// Whether a setting is on: on unless its file says `off`.
fn is_on(name: &str) -> bool {
    read(name) != "off"
}

/// Writes a setting. A failure only loses it, so it's reported and otherwise ignored.
fn keep(name: &str, value: &str) {
    let Some(file) = settings_dir().map(|d| d.join(name)) else {
        return;
    };
    let result = file
        .parent()
        .map_or(Ok(()), projectcraft_engine::create_private_dir_all)
        .and_then(|()| projectcraft_engine::write_private(&file, format!("{value}\n").as_bytes()));
    if let Err(e) = result {
        eprintln!("couldn't save the setting to {}: {e}", file.display());
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// How dates are shown, by its name; `YYYY-MM-DD` until chosen.
pub fn load_date_format() -> DateFormat {
    DateFormat::from_key(&read(DATES)).unwrap_or_default()
}

pub fn save_date_format(format: DateFormat) {
    keep(DATES, format.key());
}

pub fn load_autosave() -> bool {
    is_on(AUTOSAVE)
}

pub fn save_autosave(on: bool) {
    keep(AUTOSAVE, on_off(on));
}

/// Whether the start screen shows when the program starts with no file.
pub fn load_start_screen() -> bool {
    is_on(START_SCREEN)
}

pub fn save_start_screen(on: bool) {
    keep(START_SCREEN, on_off(on));
}

/// Whether the ribbon is folded to its tabs: `ribbon.txt` is `off` then.
pub fn load_ribbon_folded() -> bool {
    !is_on(RIBBON)
}

pub fn save_ribbon_folded(folded: bool) {
    keep(RIBBON, on_off(!folded));
}
