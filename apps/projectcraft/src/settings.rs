//! The app's settings folder and what's kept in it: the recent-files list (`recent-files.txt`, one
//! path a line), where resource pools are (`pools.txt`, the same), the autosave switch (`autosave.txt`, `off` when turned off) and an untitled
//! project's recovery copy (`recovery/`), the report library (`reports/`), and the words added to the spelling checker (`words.txt`).

use std::path::PathBuf;

use projectcraft_engine::model::DateFormat;
use projectcraft_engine::model::update::Version;
use projectcraft_ui_egui::updates::{UpdateSetting, UpdateSettings};

pub use projectcraft_mcp::{library_dir, recovery_dir, settings_dir, words_file};

fn recent_file() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("recent-files.txt"))
}

/// Where the resource pools shared lately are (`pools.txt`): plans keep only their names.
fn pools_file() -> Option<PathBuf> {
    settings_dir().map(|d| d.join("pools.txt"))
}

/// The recent-files list, with files that no longer exist pruned. Empty when there is none or it can't be read.
pub fn load_recent() -> Vec<PathBuf> {
    load_paths(recent_file())
}

pub fn load_pools() -> Vec<PathBuf> {
    load_paths(pools_file())
}

fn load_paths(file: Option<PathBuf>) -> Vec<PathBuf> {
    // Capped read: the file is ours, but a damaged one shouldn't cost memory.
    let mut bytes = Vec::new();
    if let Some(Ok(f)) = file.map(std::fs::File::open) {
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(f, 64 * 1024), &mut bytes);
    }
    let text = String::from_utf8_lossy(&bytes);
    projectcraft_ui_egui::parse_recent(&text).into_iter().filter(|p| p.exists()).collect()
}

/// Writes the recent-files list, followed by what other windows have put there since.
/// A failure only loses the list, so it's reported and otherwise ignored.
pub fn save_recent(list: &[PathBuf]) {
    save_paths(recent_file(), list);
}

pub fn save_pools(list: &[PathBuf]) {
    save_paths(pools_file(), list);
}

fn save_paths(file: Option<PathBuf>, list: &[PathBuf]) {
    let mut list = list.to_vec();
    let others: Vec<PathBuf> = load_paths(file.clone()).into_iter().filter(|p| !list.contains(p)).collect();
    list.extend(others);
    list.truncate(projectcraft_ui_egui::MAX_RECENT);
    let Some(file) = file else {
        return;
    };
    let result = file
        .parent()
        .map_or(Ok(()), projectcraft_engine::create_private_dir_all)
        .and_then(|()| projectcraft_engine::write_private(&file, projectcraft_ui_egui::recent_text(&list).as_bytes()));
    if let Err(e) = result {
        eprintln!("couldn't save the list of files in {}: {e}", file.display());
    }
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

const UPDATE_CHECK: &str = "update-check.txt";
const UPDATE_AUTOMATIC: &str = "update-automatic.txt";
const UPDATE_CHECKED: &str = "update-checked.txt";
const UPDATE_ASKED: &str = "update-asked.txt";
const UPDATE_SKIPPED: &str = "update-skipped.txt";

/// What the owner said about updates. Each is a file of its own, so that two windows don't undo each other's.
pub fn load_updates() -> UpdateSettings {
    let check = match read(UPDATE_CHECK).as_str() {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    };
    UpdateSettings {
        check,
        automatic: is_on(UPDATE_AUTOMATIC),
        checked: read(UPDATE_CHECKED).parse().unwrap_or(0),
        asked: read(UPDATE_ASKED).parse().unwrap_or(0),
        skipped: Version::parse(&read(UPDATE_SKIPPED)),
    }
}

pub fn save_update(setting: UpdateSetting) {
    match setting {
        UpdateSetting::Check(on) => keep(UPDATE_CHECK, on_off(on)),
        UpdateSetting::Automatic(on) => keep(UPDATE_AUTOMATIC, on_off(on)),
        UpdateSetting::Checked(at) => keep(UPDATE_CHECKED, &at.to_string()),
        UpdateSetting::Asked(n) => keep(UPDATE_ASKED, &n.to_string()),
    }
}

/// A version never to install by itself again.
pub fn skip_update(version: &Version) {
    keep(UPDATE_SKIPPED, &version.to_string());
}

/// Whether the ribbon is folded to its tabs: `ribbon.txt` is `off` then.
pub fn load_ribbon_folded() -> bool {
    !is_on(RIBBON)
}

pub fn save_ribbon_folded(folded: bool) {
    keep(RIBBON, on_off(!folded));
}
