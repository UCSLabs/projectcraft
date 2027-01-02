//! The `.projectcraft` file: versioned JSON of the [`Project`], saved atomically.
//!
//! The file is the project's fields plus `format_version`, a whole number that goes up only
//! when old readers can't read new files. A newer version is refused; an older one is migrated
//! on load ([`migrate`]). M0 files have no `format_version` and count as version 0. Version 2
//! counts durations and lags in working minutes; version 1 counted whole working days. Version 3
//! carries tracking data (the status date first), so a build that reads only up to version 2
//! refuses the file instead of dropping that data on its next save.
//!
//! A plan can be kept as Microsoft Project XML (`.xml`) instead: the same JSON goes in a part of its own
//! after the XML ([`interchange::with_own_part`]), so nothing is lost.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
use std::io::{self, Write as _};
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use serde_json::Value;

#[cfg(not(target_arch = "wasm32"))]
use crate::atomic;
use crate::interchange::{self, Format, MAX_IMPORT_BYTES, Report};
use crate::model::{self, Project};
use crate::{CmdError, Session};

/// The extension of a ProjectCraft project file.
pub(crate) const EXTENSION: &str = "projectcraft";
/// The version this build writes and the newest it reads.
pub const FORMAT_VERSION: u64 = 7;
/// Most days the named exceptions and work weeks of all a file's calendars cover together, so a
/// small hostile file can't fill memory. An edit that would pass it is refused ([`Session::apply`]),
/// so every plan saved opens again; an import stops well short of it.
pub(crate) const MAX_RULE_DAYS: u64 = 5_000_000;
/// Largest file read, so a hostile file can't exhaust memory. ponytail: about 1,000 bytes a task at `MAX_TASKS`.
pub const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

/// Whether `path` is named as Microsoft Project XML, which a plan can be kept as; the backup of one too.
pub fn is_xml(path: &Path) -> bool {
    let bak = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("bak"));
    let path = if bak { Path::new(path.file_stem().unwrap_or_default()) } else { path };
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(Format::Mspdi.extension()))
}

/// Tells one version of the file at `path` from another; none when it can't be read.
pub fn file_mark(path: &Path) -> Option<u64> {
    crate::disk::read(path, MAX_FILE_BYTES).ok().map(|bytes| mark(&bytes))
}

/// [`file_mark`] of a file of these `bytes`.
pub(crate) fn mark(bytes: &[u8]) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(bytes, &mut hash);
    std::hash::Hasher::finish(&hash)
}

/// Whether `path` is an XML file that ProjectCraft wasn't the last to save.
pub fn is_anothers(path: &Path) -> bool {
    is_xml(path) && crate::disk::is_file(path) && !holds_plan(path)
}

/// Whether the file at `path` is XML holding a whole plan of ProjectCraft's.
pub(crate) fn holds_plan(path: &Path) -> bool {
    crate::disk::read(path, MAX_IMPORT_BYTES as u64).is_ok_and(|b| matches!(interchange::own_part(&b), interchange::OwnPart::Kept(_)))
}

impl Session {
    fn json(&self) -> Result<Value, CmdError> {
        Session::json_of(&self.project)
    }

    fn json_of(p: &Project) -> Result<Value, CmdError> {
        let mut v = serde_json::to_value(p).map_err(|e| CmdError::Io(e.to_string()))?;
        if let Value::Object(m) = &mut v {
            m.insert("format_version".into(), FORMAT_VERSION.into());
        }
        Ok(v)
    }

    /// The project as Microsoft Project XML that opens here with nothing lost, and what other
    /// programs won't see in it.
    fn save_xml(&self, p: &Project) -> Result<(String, Report), CmdError> {
        let file = interchange::export(Format::Mspdi, p, self.schedule.as_ref().ok()).map_err(|e| CmdError::Io(e.to_string()))?;
        let text = interchange::with_own_part(file.text(), &Session::json_of(p)?.to_string())
            .ok_or_else(|| CmdError::Io(format!("larger than {} MB as XML: save it as a .projectcraft file", MAX_IMPORT_BYTES / 1024 / 1024)))?;
        Ok((text, file.report))
    }

    /// The project as `.projectcraft` JSON, with its `format_version`.
    pub fn save_json(&self) -> Result<String, CmdError> {
        serde_json::to_string_pretty(&self.json()?).map_err(|e| CmdError::Io(e.to_string()))
    }

    /// Reads `.projectcraft` JSON: refuses a newer version, migrates an older one, validates the rest.
    pub fn load_json(text: &str) -> Result<Session, CmdError> {
        let bad = |e: String| CmdError::Io(format!("not a ProjectCraft project: {e}"));
        let mut v: Value = serde_json::from_str(text).map_err(|e| bad(e.to_string()))?;
        let m = v.as_object_mut().ok_or_else(|| bad("expected a JSON object".into()))?;
        let version = match m.remove("format_version") {
            None => 0,
            Some(n) => n.as_u64().ok_or_else(|| bad("`format_version` is not a whole number".into()))?,
        };
        if version > FORMAT_VERSION {
            return Err(CmdError::Io(format!(
                "this file was saved by a newer ProjectCraft (file format {version}; this version reads up to {FORMAT_VERSION}). Update ProjectCraft to open it."
            )));
        }
        migrate(&mut v, version)?;
        check_rule_days(&v)?;
        let mut p: Project = serde_json::from_value(v).map_err(|e| bad(e.to_string()))?;
        validate(&mut p)?;
        Ok(Session::new(p))
    }

    /// Opens a plan's own file, `.projectcraft` or Microsoft Project XML. One in XML that isn't as
    /// ProjectCraft saved it has an import report ([`Session::import_report`]).
    pub fn open(path: &Path) -> Result<Session, CmdError> {
        if is_xml(path) {
            let mut s = Session::import_file(path, Some(Format::Mspdi))?;
            s.set_folder(path.parent());
            return Ok(s);
        }
        let io = |e: io::Error| CmdError::Io(format!("{}: {e}", path.display()));
        let bytes = crate::disk::read(path, MAX_FILE_BYTES).map_err(io)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(CmdError::Io(format!("{}: larger than {} MB", path.display(), MAX_FILE_BYTES / 1024 / 1024)));
        }
        let read = mark(&bytes);
        let text = String::from_utf8(bytes).map_err(|_| CmdError::Io(format!("{}: not a ProjectCraft project (not UTF-8 text)", path.display())))?;
        let mut s = Session::load_json(&text)?;
        s.read_mark = Some(read);
        s.set_folder(path.parent());
        Ok(s)
    }

    /// [`Session::save_json`] for a file: refused when it is more than opens again.
    pub(crate) fn file_text(p: &Project, most: u64) -> Result<String, CmdError> {
        let text = serde_json::to_string_pretty(&Session::json_of(p)?).map_err(|e| CmdError::Io(e.to_string()))?;
        if text.len() as u64 > most {
            return Err(CmdError::Io(format!(
                "the plan would be larger than the {} MB that opens again, so it wasn't saved: the file there is as it was. Deleting old progress records, reports or pictures makes it smaller",
                most / 1024 / 1024
            )));
        }
        Ok(text)
    }

    /// Saves atomically: the file at `path` is always the previous save or this one, never half of
    /// either. The previous save is kept as `<path>.bak`. A `.xml` is written as Microsoft Project
    /// XML, with a report of what other programs won't see in it and the [`file_mark`] of what was written.
    pub fn save_to(&self, path: &Path) -> Result<Option<(Report, u64)>, CmdError> {
        self.save_marked(path).map(|(report, mark)| Some((report?, mark)))
    }

    /// [`Session::save_to`], with the [`file_mark`] of what was written, whatever is there by now.
    pub fn save_marked(&self, path: &Path) -> Result<(Option<Report>, u64), CmdError> {
        let p = self.written_for(Cow::Borrowed(&self.project), path, usize::MAX);
        crate::pictures::check_links(&p)?;
        let (text, report) = match is_xml(path) {
            true => self.save_xml(&p).map(|(text, report)| (text, Some(report)))?,
            false => (Session::file_text(&p, MAX_FILE_BYTES)?, None),
        };
        write_plan(path, &text)?;
        Ok((report, mark(text.as_bytes())))
    }

    /// Saves a copy atomically, always as `.projectcraft` JSON and without a `.bak`.
    pub fn save_copy_to(&self, path: &Path) -> Result<(), CmdError> {
        let p = self.written_for(Cow::Borrowed(&self.project), path, usize::MAX);
        crate::pictures::check_links(&p)?;
        Session::write_copy(&p, path)
    }

    /// The recovery copy: [`Session::save_copy_to`], but the plan matters more than its links, so any too
    /// long to write from there stay as they are. A browser keeps too little for pictures: there they are left out.
    pub fn save_recovery_to(&self, path: &Path) -> Result<(), CmdError> {
        if cfg!(target_arch = "wasm32") && !self.project.pictures.is_empty() {
            return Session::write_copy(&Project { pictures: Vec::new(), ..self.project.clone() }, path);
        }
        // The plan matters more than its links: any too long to write from there stay as they are. A browser keeps too little for pictures: there they are left out.
        Session::write_copy(&self.written_for(Cow::Borrowed(&self.project), path, crate::model::MAX_PICTURE_LINK), path)
    }

    pub(crate) fn write_copy(p: &Project, path: &Path) -> Result<(), CmdError> {
        let text = Session::file_text(p, MAX_FILE_BYTES)?;
        replace_file(path, false, |f| f.write_all(text.as_bytes())).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))
    }
}

/// Writes a plan's text atomically, with what was there kept as `<path>.bak`.
pub(crate) fn write_plan(path: &Path, text: &str) -> Result<(), CmdError> {
    replace_file(path, true, |f| f.write_all(text.as_bytes())).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))
}

/// Refuses calendars whose exceptions and work weeks cover more days together than
/// [`MAX_RULE_DAYS`], before any is worked out. One that can't be read is left for loading to refuse.
fn check_rule_days(v: &Value) -> Result<(), CmdError> {
    let each = |key: &str| v.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|x| x.get("calendar"));
    let days: u64 = v
        .get("calendar")
        .into_iter()
        .chain(each("calendars"))
        .chain(each("resources"))
        .flat_map(|c| {
            let of = |key: &str| c.get(key).and_then(Value::as_array).into_iter().flatten().cloned();
            let rules = of("rules").filter_map(|r| serde_json::from_value::<model::CalendarException>(r).ok()).map(|r| r.most_days());
            let weeks = of("work_weeks").filter_map(|w| serde_json::from_value::<model::WorkWeek>(w).ok()).map(|w| w.most_days());
            rules.chain(weeks).collect::<Vec<_>>()
        })
        .fold(0, u64::saturating_add);
    if days > MAX_RULE_DAYS {
        return Err(CmdError::Io(format!("not a valid ProjectCraft project: its calendars' exceptions cover more than {MAX_RULE_DAYS} days")));
    }
    Ok(())
}

/// The days `p`'s named exceptions and work weeks cover, counted as [`check_rule_days`] does.
pub(crate) fn rule_days(p: &Project) -> u64 {
    let bases = std::iter::once(&p.calendar).chain(p.calendars.iter().map(|c| &c.calendar)).map(model::Calendar::rules);
    bases
        .chain(p.resources.iter().map(|r| r.calendar.rules()))
        .flat_map(|r| r.exceptions().iter().map(|e| e.most_days()).chain(r.work_weeks().iter().map(|w| w.most_days())))
        .fold(0, u64::saturating_add)
}

/// Brings a file of an older `version` up to [`FORMAT_VERSION`], one step at a time.
/// Migration code stays forever for every released version.
///
/// A new field with a default (`constraint`, `outline_level`, `resources`) needs no new version: older files
/// read as the default, and the outline is kept to its rule on load ([`Session::new`]).
fn migrate(v: &mut Value, version: u64) -> Result<(), CmdError> {
    if version == 0 {
        // M0 → 1: same fields; only `format_version` is new.
    }
    // Calendar `holidays` (M0 and early version 1) became `exceptions` without a version bump:
    // the calendar reads both (`model::Calendar`), and writes only `exceptions`.
    // Calendar working times and project `options` arrived the same way: a file without them
    // reads as the default hours and the default options.
    if version < 2 {
        days_to_minutes(v)?;
    }
    // 2 → 3: same fields; a version-2 file has no tracking data, so it reads with no status date.
    // 3 → 4: same fields; a version-3 file has one base calendar and no named exceptions or work weeks.
    // 4 → 5: same fields; a version-4 file has no notes, hyperlinks, WBS codes or estimates.
    // 5 → 6: same fields; a version-5 file's constraints have no time of day.
    // 6 → 7: same fields; a version-6 file has no progress records and no reports of its own.
    Ok(())
}

/// Version 1 → 2: durations and lags were whole working days; they become working minutes, at
/// the file's own hours per day (the default 8 when it has none, or none in range). A day count
/// past [`model::MAX_DAYS`] is refused, as version 1 refused it. Anything that isn't a whole
/// number is left for loading to refuse.
fn days_to_minutes(v: &mut Value) -> Result<(), CmdError> {
    let day = v
        .pointer("/options/minutes_per_day")
        .and_then(Value::as_u64)
        .and_then(|m| u32::try_from(m).ok())
        .map_or_else(|| model::Options::default().day(), |m| model::Options { minutes_per_day: m, ..model::Options::default() }.day());
    let convert = |n: &mut Value, what: &dyn Fn() -> String| -> Result<(), CmdError> {
        let Some(days) = n.as_i64() else { return Ok(()) };
        model::check_days(days.saturating_abs()).map_err(|e| CmdError::Io(format!("not a valid ProjectCraft project: {}: {e}", what())))?;
        *n = Value::from(days * day);
        Ok(())
    };
    let Some(tasks) = v.get_mut("tasks").and_then(Value::as_array_mut) else { return Ok(()) };
    for t in tasks {
        let id = t.get("id").map_or_else(String::new, Value::to_string);
        if let Some(d) = t.get_mut("duration") {
            convert(d, &|| format!("task {id}"))?;
        }
        for l in t.get_mut("preds").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(lag) = l.get_mut("lag") {
                convert(lag, &|| format!("task {id}: lag"))?;
            }
        }
    }
    Ok(())
}

/// Refuses what the editing commands could never have produced; repairs `next_id` so ids are never reused.
pub(crate) fn validate(p: &mut Project) -> Result<(), CmdError> {
    let bad = |e: String| CmdError::Io(format!("not a valid ProjectCraft project: {e}"));
    if p.tasks.len() > model::MAX_TASKS {
        return Err(bad(format!("more than {} tasks", model::MAX_TASKS)));
    }
    p.options.check().map_err(|e| bad(format!("project options: {e}")))?;
    p.currency.check().map_err(|e| bad(format!("currency: {e}")))?;
    if p.calendar.exceptions.len() > model::MAX_EXCEPTIONS {
        return Err(bad(format!("more than {} calendar exceptions", model::MAX_EXCEPTIONS)));
    }
    p.check_calendars().map_err(|e| bad(e.to_string()))?;
    p.check_fields().map_err(|e| bad(e.to_string()))?;
    p.check_other_plans().map_err(|e| bad(e.to_string()))?;
    p.check_chain().map_err(|e| bad(e.to_string()))?;
    if let Some(id) = p.bad_external().first() {
        return Err(bad(format!("task {id} can't be a task of another plan")));
    }
    p.page.check().map_err(|e| bad(e.to_string()))?;
    p.page_text.check().map_err(|e| bad(e.to_string()))?;
    p.properties.check().map_err(|e| bad(e.to_string()))?;
    let mut ids = HashSet::with_capacity(p.tasks.len());
    for t in &p.tasks {
        if t.id.0 == 0 || !ids.insert(t.id) {
            return Err(bad(format!("task id {} is zero or used twice", t.id)));
        }
        model::check_minutes(t.duration).map_err(|e| bad(format!("task {}: {e}", t.id)))?;
        model::check_money(t.fixed_cost).map_err(|e| bad(format!("task {}: fixed cost: {e}", t.id)))?;
        model::check_money(t.details.actual_fixed_cost.unwrap_or(0)).map_err(|e| bad(format!("task {}: actual cost: {e}", t.id)))?;
        model::check_priority(i64::from(t.priority)).map_err(|e| bad(format!("task {}: {e}", t.id)))?;
        model::check_minutes(t.leveling_delay).map_err(|e| bad(format!("task {}: leveling delay: {e}", t.id)))?;
        t.details.check().map_err(|e| bad(format!("task {}: {e}", t.id)))?;
        t.check_splits().map_err(|e| bad(format!("task {}: {e}", t.id)))?;
    }
    for t in &p.tasks {
        for l in &t.preds {
            if !ids.contains(&l.pred) {
                return Err(bad(format!("task {} links to missing task {}", t.id, l.pred)));
            }
            model::check_minutes(l.lag.saturating_abs()).map_err(|e| bad(format!("task {}: lag {e}", t.id)))?;
        }
    }
    let max = p.tasks.iter().map(|t| t.id.0).max().unwrap_or(0);
    p.next_id = p.next_id.max(max.saturating_add(1)).max(1);
    // Assignments from before task types: their work and duration from the task's duration.
    p.fill_assignment_work();
    // Baselines, actual dates and actual duration in range.
    model::check_baselines(p).map_err(|e| bad(e.to_string()))?;
    // Resources: count, Unique IDs, names and every field in range; `next_resource_id` repaired.
    p.check_resources().map_err(|e| bad(e.to_string()))
}

/// Saves `path` through [`crate::atomic`]: `write` fills an owner-only staging file beside it, which
/// is flushed and renamed over `path`. When `bak`, the previous file is copied to `<path>.bak`
/// once the new content is written, before it replaces the old. On any error `path` is untouched.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn replace_file(path: &Path, bak: bool, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    replace_file_with(&atomic::RealFs, atomic::RenameRetry::platform(), path, bak, write)
}

/// On the web a file is written to the page's memory, for the shell to hand out ([`crate::disk`]).
#[cfg(target_arch = "wasm32")]
pub(crate) fn replace_file(path: &Path, _: bool, write: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> io::Result<()> {
    let mut bytes = Vec::new();
    write(&mut bytes)?;
    crate::disk::memory::write(path, bytes)
}

/// [`replace_file`] through `fs`, so a test can make the disk fail at any step.
#[cfg(not(target_arch = "wasm32"))]
fn replace_file_with(
    fs: &dyn atomic::AtomicFs,
    retry: atomic::RenameRetry,
    path: &Path,
    bak: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    owner_only(path);
    atomic::replace(fs, retry, path, |f| {
        write(f)?;
        if bak && path.exists() {
            // Staged owner-only from its first byte, so the `.bak` is never readable by others.
            let bak = sibling(path, ".bak");
            owner_only(&bak);
            atomic::replace(&atomic::RealFs, atomic::RenameRetry::platform(), &bak, |to| io::copy(&mut File::open(path)?, to).map(drop))?;
        }
        Ok(())
    })
}

/// [`crate::atomic`] keeps the mode of a file it replaces, so an existing file wider than owner-only
/// (an old `.bak`, a plan another program saved) is narrowed to 0600 first. Best effort: a file
/// another account owns can't be narrowed, and keeps its mode.
#[cfg(not(target_arch = "wasm32"))]
fn owner_only(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = fs::metadata(path)
            && m.is_file()
            && m.permissions().mode() & 0o077 != 0
        {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// A save's staging file older than this is left over from a save that never finished: a save
/// takes seconds, so no save still running staged its file an hour ago. Age, not "is its
/// process running", because std can't ask that on every platform and process ids are reused.
#[cfg(not(target_arch = "wasm32"))]
const STALE_TEMP_SECS: u64 = 60 * 60;
/// Most folder entries looked at in one sweep, so a huge folder can't stall an open or a save.
#[cfg(not(target_arch = "wasm32"))]
const MAX_SWEEP_ENTRIES: usize = 10_000;
/// [`crate::atomic`] names a staging file `.<first 64 chars of the name>.<pid>-<n>.craft_tmp`.
#[cfg(not(target_arch = "wasm32"))]
const TEMP_STEM_CHARS: usize = 64;

/// What a [`sweep_stale_temps`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TempSweep {
    /// Staging files removed.
    pub removed: usize,
    /// Something couldn't be looked at or removed; whatever it was is left where it is.
    pub failed: bool,
}

/// Removes the staging files that saves of `path` (and of its `.bak`) left beside it when the
/// program was killed mid-save and that are older than an hour. Only regular files named exactly
/// as [`crate::atomic`] names that file's staging files are touched; a symbolic link is never followed
/// or removed. Best effort, never an error: a failure leaves the file where it is and is reported
/// in [`TempSweep::failed`]. Call it after opening or saving `path`.
#[cfg(not(target_arch = "wasm32"))]
pub fn sweep_stale_temps(path: &Path) -> TempSweep {
    sweep_stale_temps_older_than(path, std::time::Duration::from_secs(STALE_TEMP_SECS))
}

/// The web build has no files to sweep.
#[cfg(target_arch = "wasm32")]
pub fn sweep_stale_temps(_: &Path) -> TempSweep {
    TempSweep::default()
}

/// [`sweep_stale_temps`] with the age a staging file must reach to be removed.
#[cfg(not(target_arch = "wasm32"))]
fn sweep_stale_temps_older_than(path: &Path, age: std::time::Duration) -> TempSweep {
    let mut out = TempSweep::default();
    // The atomic save stages beside the file a symbolic link points to, so look there.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let Some(name) = target.file_name().and_then(|n| n.to_str()) else { return out };
    let bak = format!("{name}.bak");
    // A longer name is cut short in the staging name, where another file's could match it.
    if bak.chars().count() > TEMP_STEM_CHARS {
        return out;
    }
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            out.failed = e.kind() != io::ErrorKind::NotFound;
            return out;
        }
    };
    let now = std::time::SystemTime::now();
    for entry in entries.take(MAX_SWEEP_ENTRIES) {
        let Ok(entry) = entry else {
            out.failed = true;
            continue;
        };
        let file_name = entry.file_name();
        let Some(entry_name) = file_name.to_str() else { continue };
        if !is_temp_of(entry_name, name) && !is_temp_of(entry_name, &bak) {
            continue;
        }
        // `file_type` and `symlink_metadata` describe the entry itself, never a link's target.
        let Ok(meta) = fs::symlink_metadata(entry.path()) else { continue };
        if !entry.file_type().is_ok_and(|t| t.is_file()) || !meta.is_file() {
            continue;
        }
        // A modified time in the future (the clock moved back) counts as fresh.
        let stale = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|d| d >= age);
        if !stale {
            continue;
        }
        match fs::remove_file(entry.path()) {
            Ok(()) => out.removed = out.removed.saturating_add(1),
            // Another sweep got there first.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => out.failed = true,
        }
    }
    out
}

/// Whether `entry` is an atomic-save staging file for a file named `name`: `.<name>.<pid>-<n>.craft_tmp`.
#[cfg(not(target_arch = "wasm32"))]
fn is_temp_of(entry: &str, name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit());
    entry
        .strip_prefix('.')
        .and_then(|e| e.strip_prefix(name))
        .and_then(|e| e.strip_prefix('.'))
        .and_then(|e| e.strip_suffix(".craft_tmp"))
        .and_then(|e| e.split_once('-'))
        .is_some_and(|(pid, n)| digits(pid) && digits(n))
}

/// Writes `bytes` to `path` atomically, owner-only (0600) on Unix. For small app files such as settings.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    owner_only(path);
    atomic::replace(&atomic::RealFs, atomic::RenameRetry::platform(), path, |f| f.write_all(bytes))
}

#[cfg(target_arch = "wasm32")]
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    crate::disk::memory::write(path, bytes.to_vec())
}

/// Creates `dir` and any missing parents; each folder it creates is owner-only (0700) on Unix.
/// Folders that already exist are left as they are.
pub fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    if cfg!(target_arch = "wasm32") {
        // A page's files are in no folders.
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// `plan.projectcraft` → `plan.projectcraft<suffix>`, in the same folder.
#[cfg(not(target_arch = "wasm32"))]
fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AccrueAt, Constraint, Date, Link, LinkKind, Resource, ResourceId, ResourceType, Task, TaskId};
    use serde_json::json;

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("projectcraft-file-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A project with every field set to something other than its default.
    fn full() -> Project {
        let mut p = Project::new("Every field", Date::from_ymd(2026, 3, 2).unwrap());
        p.calendar.working = [true, false, true, false, true, true, false];
        p.calendar.exceptions.insert(Date::from_ymd(2026, 4, 3).unwrap(), false);
        p.calendar.exceptions.insert(Date::from_ymd(2026, 4, 4).unwrap(), true);
        p.calendar.set_weekday_times(4, vec![model::parse_working_time("7:30-15:30").unwrap()]).unwrap();
        p.calendar.set_exception(Date::from_ymd(2026, 4, 11).unwrap(), vec![model::parse_working_time("9:00-13:00").unwrap()]).unwrap();
        p.options = model::Options {
            minutes_per_day: 450,
            minutes_per_week: 2250,
            days_per_month: 21,
            task_type: model::TaskType::FixedDuration,
            effort_driven: true,
            manual: true,
            estimated: true,
            units_format: model::UnitsFormat::Decimal,
            duration_unit: model::DurationUnit::Hours,
            work_unit: model::DurationUnit::Weeks,
            labels: model::UnitLabels { hours: 1, days: 2, space: true, ..Default::default() },
            earned_baseline: 2,
            earned_physical: true,
            critical_slack: 3,
            multiple_critical: true,
            soft_constraints: true,
            autolink: true,
            new_on_today: true,
            spelling: model::PlanSpelling::American,
            standard_rate: 1250,
            overtime_rate: 1875,
            fixed_cost_accrual: AccrueAt::End,
            status_moves: model::StatusMoves { completed_back: true, remaining_back: true, remaining_forward: true, completed_forward: true },
            whole_in_progress: true,
            actual_costs: model::ActualCosts { by_hand: true, spread_cost: true, spread_percent: true },
            periods: model::Periods { week_start: 6, fiscal_month: 4, fiscal_by_start: true },
        };
        p.tasks = vec![
            Task {
                id: TaskId(2),
                name: "Dig «foundations» ✓".into(),
                duration: 4,
                duration_unit: model::DurationUnit::Hours,
                preds: Default::default(),
                constraint: Constraint::Asap,
                outline_level: 1,
                deadline: None,
                fixed_cost: 0,
                task_type: model::TaskType::FixedUnits,
                effort_driven: false,
                priority: 500,
                leveling_delay: 0,
                leveling_elapsed: false,
                milestone: None,
                actual_start: None,
                actual_finish: None,
                actual_duration: 0,
                baselines: Default::default(),
                calendar: None,
                ignore_resource_calendar: false,
                estimated: false,
                inactive: false,
                manual: None,
                splits: Vec::new(),
                details: model::Details::default(),
                chain: model::Estimates { focused: Some(960), safe: Some(1920), buffer: None },
            },
            // A subtask of task 2, which is a summary storing its rolled-up duration.
            Task {
                id: TaskId(7),
                name: "Excavate".into(),
                duration: 4,
                duration_unit: model::DurationUnit::Days,
                preds: Default::default(),
                constraint: Constraint::Asap,
                outline_level: 2,
                deadline: None,
                fixed_cost: 123_456,
                task_type: model::TaskType::FixedWork,
                effort_driven: true,
                priority: 750,
                leveling_delay: 960,
                leveling_elapsed: false,
                milestone: Some(true),
                // Complete: its 4 minutes done, Monday 2 March 8:00–8:04.
                actual_start: Some(model::Moment { date: Date::from_ymd(2026, 3, 2).unwrap(), minute: 480 }),
                actual_finish: Some(model::Moment { date: Date::from_ymd(2026, 3, 2).unwrap(), minute: 484 }),
                actual_duration: 4,
                baselines: vec![
                    model::Baseline {
                        slot: 0,
                        start: model::Moment { date: Date::from_ymd(2026, 3, 2).unwrap(), minute: 480 },
                        finish: model::Moment { date: Date::from_ymd(2026, 3, 5).unwrap(), minute: 1020 },
                        duration: 1_920,
                        work: 2,
                        cost: 123_457,
                    },
                    model::Baseline {
                        slot: 10,
                        start: model::Moment { date: Date::from_ymd(2026, 3, 9).unwrap(), minute: 0 },
                        finish: model::Moment { date: Date::from_ymd(2026, 3, 9).unwrap(), minute: 1440 },
                        duration: 0,
                        work: 0,
                        cost: 0,
                    },
                ]
                .into(),
                calendar: Some(model::CalendarId(4)),
                ignore_resource_calendar: true,
                estimated: true,
                inactive: false,
                manual: None,
                splits: Vec::new(),
                details: model::Details {
                    notes: "Ask first\nThen dig".into(),
                    wbs: "CIV-2".into(),
                    custom: custom(),
                    earned_by: model::EarnedBy { physical: true, percent: 40 },
                    on_timeline: true,
                    contact: "Cy".into(),
                    hide_bar: true,
                    no_level_split: true,
                    no_level_assignments: true,
                    fixed_cost_accrual: AccrueAt::End,
                    actual_fixed_cost: Some(5),
                    text_colour: Some(model::MarkColour::Blue),
                    text_font: Some(model::Font { italic: true, ..Default::default() }),
                    bar_colour: Some(model::MarkColour::Amber),
                    highlight: Some(model::MarkColour::Red),
                    ..Default::default()
                },
                chain: Default::default(),
            },
            Task {
                id: TaskId(5),
                name: "Pour".into(),
                duration: 0,
                duration_unit: model::DurationUnit::Days,
                preds: vec![Link { pred: TaskId(2), kind: LinkKind::SF, lag: -3, lag_unit: model::DurationUnit::Minutes }].into(),
                constraint: Constraint::StartNoEarlierThan(Date::from_ymd(2026, 3, 9).unwrap().into()),
                outline_level: 1,
                deadline: Date::from_ymd(2026, 3, 20),
                fixed_cost: 0,
                task_type: model::TaskType::FixedDuration,
                effort_driven: true,
                priority: 500,
                leveling_delay: 0,
                leveling_elapsed: false,
                milestone: Some(false),
                actual_start: Some(model::Moment { date: Date::from_ymd(2026, 3, 9).unwrap(), minute: 480 }),
                actual_finish: None,
                actual_duration: 0,
                baselines: Default::default(),
                calendar: None,
                ignore_resource_calendar: false,
                estimated: false,
                inactive: false,
                manual: None,
                splits: Vec::new(),
                details: model::Details::default(),
                chain: Default::default(),
            },
        ];
        p.next_id = 9;
        p.calendar_name = "Site hours".into();
        p.calendars = vec![model::BaseCalendar { id: model::CalendarId(4), name: "Crane".into(), calendar: model::Calendar::default(), from: None }];
        p.resources = vec![
            Resource {
                id: ResourceId(3),
                name: "Zoë «Site» Lead".into(),
                initials: "ZL".into(),
                group: "Site".into(),
                kind: ResourceType::Work,
                max_units: 5_050,
                material_label: String::new(),
                standard_rate: 4_550,
                overtime_rate: 6_000,
                cost_per_use: 1_000,
                availability: vec![model::Available { from: None, to: Date::from_ymd(2026, 6, 30), units: 5_050 }],
                rates: vec![model::RateRow { table: 1, from: None, standard_rate: 100, overtime_rate: 0, cost_per_use: 5 }],
                accrue_at: AccrueAt::Start,
                details: model::ResourceDetails {
                    email: "zoe@example.org".into(),
                    code: "C1".into(),
                    custom: custom(),
                    generic: true,
                    notes: "Two\nlines".into(),
                    no_leveling: true,
                    ..Default::default()
                },
                calendar: model::ResourceCalendar::new(
                    [None, None, None, None, Some(vec![]), None, None],
                    [(Date::from_ymd(2026, 3, 10).unwrap(), vec![])].into(),
                ),
                base: Some(model::CalendarId(4)),
            },
            Resource {
                material_label: "tons".into(),
                accrue_at: AccrueAt::End,
                details: Default::default(),
                availability: Vec::new(),
                ..Resource::new(ResourceId(1), "Concrete".into(), ResourceType::Material)
            },
            Resource::new(ResourceId(4), "Travel".into(), ResourceType::Cost),
        ];
        p.next_resource_id = 6;
        p.currency = model::Currency::new("BHD", Some("BD"), None).unwrap();
        p.assignments = vec![model::Assignment {
            task: TaskId(7),
            resource: ResourceId(3),
            units: model::Units::Work(5_050),
            work: 2,
            duration: 2,
            rate_table: 1,
            contour: model::Contour::Bell,
            shape: None,
            delay: 1,
            leveling_delay: 1,
            overtime: 1,
            notes: "Two\nlines".into(),
            hyperlink: model::Hyperlink { address: "https://example.org".into(), ..Default::default() },
            actual_cost: Some(77),
            actual_work: None,
            custom: Default::default(),
            actual_cost_days: Default::default(),
            baselines: vec![model::AssignmentBaseline {
                slot: 3,
                start: model::Moment { date: Date::from_ymd(2026, 3, 2).unwrap(), minute: 480 },
                finish: model::Moment { date: Date::from_ymd(2026, 3, 2).unwrap(), minute: 482 },
                work: 2,
                cost: 9,
            }],
        }];
        p.baselines_saved = [(0, Date::from_ymd(2026, 3, 1).unwrap()), (10, Date::from_ymd(2026, 3, 2).unwrap())].into();
        p.status_date = Some(Date::from_ymd(2026, 3, 20).unwrap());
        let there = [(Date::from_ymd(2026, 3, 2).unwrap(), 480), (Date::from_ymd(2026, 3, 4).unwrap(), 90)];
        let busy =
            model::Busy { from: model::Moment { date: there[0].0, minute: 480 }, to: model::Moment { date: there[1].0, minute: 570 }, units: 10_000 };
        p.other_plans = vec![model::OtherPlan {
            name: "Shop fit.projectcraft".into(),
            id: Some(7),
            kept: model::Kept::FromPool,
            work: [(model::ResourceId(1), there.to_vec())].into(),
            times: [(model::ResourceId(1), vec![busy])].into(),
        }];
        (p.pool, p.plan_id) = (Some(model::PoolLink { file: "People.projectcraft".into(), plan_wins: true }), Some(u64::MAX));
        p.gantt = model::GanttFormat {
            critical: false,
            slack: true,
            late: true,
            baseline: true,
            baseline_shown: 4,
            slippage: true,
            roll_up: true,
            links: false,
            text: model::BarText::Dates,
            colours: model::BarColours { task: Some(model::MarkColour::Green), summary: Some(model::MarkColour::Blue), ..Default::default() },
            text_colours: model::TextColours { late: Some(model::MarkColour::Amber), ..Default::default() },
            text_fonts: model::TextFonts { late: model::Font { bold: true, underline: true, ..Default::default() }, ..Default::default() },
            highlights: model::TextColours { summary: Some(model::MarkColour::Grey), ..Default::default() },
            row_lines: true,
            shade_days_off: false,
        };
        p.page = model::PageSetup {
            paper: model::Paper::A3,
            landscape: false,
            margin: 20,
            legend: false,
            chart: false,
            from: Date::from_ymd(2026, 3, 1),
            to: Date::from_ymd(2026, 4, 1),
            scale: 70,
            fit: Some(3),
        };
        p.properties = model::Properties { author: "Ann".into(), company: "Sheds".into(), ..Default::default() };
        p.page_text = model::PageText { header: ["Draft", "", "[View]"].map(str::to_owned), ..Default::default() };
        p.set_column_look("Cost", model::ColumnLook { width: Some(90), align: Some(model::Align::Centre) }).unwrap();
        p.resource_columns = [model::CustomField::all().next().unwrap()].into();
        p.arrangement = model::Arrangement {
            filter: model::Filter::built_in().into_iter().nth(3),
            highlight: true,
            without_summaries: true,
            sort: vec![model::RowKey { field: model::RowField::Column(model::Column::Start), descending: true }],
            flat: true,
            group: vec![model::RowKey { field: model::RowField::Critical, descending: false }],
            collapsed: [TaskId(2)].into(),
        };
        p.saved_tables = vec![model::SavedTable { name: "Money".into(), columns: vec!["Cost".into(), "Not yet known".into()] }];
        p.save_view("Weekly", "Task Usage", "Money").unwrap();
        p.wbs = model::WbsCodes { prefix: "P-".into(), mask: vec![model::MaskLevel::default()], unique: true };
        p.task_fields = [
            (model::CustomField::from_name("Text1").unwrap(), model::FieldSetup { name: "Site".into(), lookup: lookup(), ..Default::default() }),
            (
                model::CustomField::from_name("Cost2").unwrap(),
                model::FieldSetup {
                    rollup: Some(model::Rollup::Sum),
                    formula: "[Cost] * 2".into(),
                    indicators: vec![model::Indicator {
                        compare: model::Compare::IsAtLeast,
                        value: "£5.00".into(),
                        mark: model::Mark::Flag,
                        colour: model::MarkColour::Amber,
                    }],
                    ..Default::default()
                },
            ),
        ]
        .into();
        let field = |name: &str| model::CustomField::from_name(name).unwrap();
        p.resource_fields = [
            (field("Flag20"), model::FieldSetup { name: "Driver".into(), ..Default::default() }),
            (field("Flag19"), model::FieldSetup { formula: "[Cost] > 100".into(), ..Default::default() }),
        ]
        .into();
        p
    }

    fn lookup() -> model::Lookup {
        let value = model::FieldValue::Text("North".into());
        model::Lookup { values: vec![model::LookupValue { value, description: "Yard".into(), level: 1 }], only_listed: true, ..Default::default() }
    }

    /// A custom field of each type.
    fn custom() -> model::FieldValues {
        use model::FieldValue as V;
        let day = V::Date(Date::from_ymd(2026, 3, 9).unwrap());
        let all = [
            ("Text30", V::Text("North".into())),
            ("Number1", V::Number(-12_500)),
            ("Flag20", V::Yes),
            ("Cost10", V::Cost(-5)),
            ("Duration1", V::Duration(90, model::DurationUnit::Hours)),
            ("Date1", day.clone()),
            ("Start2", day.clone()),
            ("Finish3", day),
        ];
        all.into_iter().map(|(n, v)| (model::CustomField::from_name(n).unwrap(), v)).collect()
    }

    /// A plan kept as Microsoft Project XML comes back exactly, what the XML can't hold included; one
    /// another program changed is read for what it says now, and says so.
    #[test]
    fn a_plan_kept_as_xml_loses_nothing_until_another_program_changes_it() {
        let dir = tmp_dir("xml");
        let path = dir.join("Plan.XML");
        for project in [full(), crate::sample().project] {
            let s = Session::new(project);
            let (report, wrote) = s.save_to(&path).unwrap().unwrap();
            assert_eq!(file_mark(&path), Some(wrote));
            assert_eq!(report.direction, crate::interchange::Direction::Export);
            let back = Session::open(&path).unwrap();
            assert_eq!(back.project, s.project);
            assert_eq!(back.schedule, s.schedule);
            assert!(back.import_report().is_none());
            assert_eq!(back.read_mark(), Some(wrote));
            assert!(!is_anothers(&path));
            assert_eq!(Session::open_any(&path).unwrap().project, s.project);
            // The rest of the file is what an export is, for other programs.
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.starts_with(&s.export(Format::Mspdi).unwrap()), "{}", &text[..200]);
        }
        // Its backup opens as it did, and an export never takes the plan out of it.
        let backup = Session::open(&dir.join("Plan.XML.bak")).unwrap();
        assert_eq!(backup.project, full());
        let over = json!({"format": "mspdi", "path": path});
        assert!(crate::sample().run("file.export", &over).unwrap_err().to_string().contains("a plan ProjectCraft saved"));
        // Nothing past the most an import reads is let in.
        let mut long = fs::read(&path).unwrap();
        long.resize(MAX_IMPORT_BYTES + 1, b' ');
        fs::write(dir.join("Long.xml"), long).unwrap();
        assert!(Session::open(&dir.join("Long.xml")).is_err());
        let mark = file_mark(&path);
        let text = fs::read_to_string(&path).unwrap();
        let name = &crate::sample().project.tasks[1].name;
        fs::write(&path, text.replacen(name.as_str(), "Renamed elsewhere", 1)).unwrap();
        assert_ne!(file_mark(&path), mark);
        assert!(is_anothers(&path));
        let back = Session::open(&path).unwrap();
        assert_eq!(back.read_mark(), None);
        assert_eq!(back.project.tasks[1].name, "Renamed elsewhere");
        assert!(back.import_report().unwrap().lines[0].why.contains("another program changed"));
        // A part that is no plan, or a newer ProjectCraft's: the XML is read.
        let xml = &text[..text.find("<?projectcraft").unwrap()];
        for json in ["{", "[]", "{\"format_version\": 999}"] {
            fs::write(&path, crate::interchange::with_own_part(xml.into(), json).unwrap()).unwrap();
            let back = Session::open(&path).unwrap();
            assert_eq!(back.project.tasks.len(), crate::sample().project.tasks.len());
            assert!(back.import_report().unwrap().lines[0].why.contains("couldn't be read"), "{json}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn custom_fields_are_checked_on_load() {
        let text = Session::new(full()).save_json().unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        let load = |change: &dyn Fn(&mut Value)| {
            let mut v = file.clone();
            change(&mut v);
            Session::load_json(&v.to_string())
        };
        assert!(load(&|_| ()).is_ok());
        for (field, value) in [
            ("Text31", json!({"text": "x"})),
            ("Text1", json!({"text": " x"})),
            ("Text1", json!({"text": ""})),
            ("Text1", json!({"text": "x".repeat(256)})),
            ("Text1", json!({"number": 1})),
            ("Number1", json!({"number": i64::MIN})),
            ("Cost1", json!({"cost": i64::MAX})),
            ("Duration1", json!({"duration": [-1, "d"]})),
            ("Duration1", json!({"duration": [1, "%"]})),
        ] {
            assert!(load(&|v| v["tasks"][0]["details"]["custom"] = json!({field: value})).is_err(), "{field} {value}");
            assert!(load(&|v| v["resources"][0]["details"]["custom"] = json!({field: value})).is_err(), "{field} {value}");
        }
        for names in
            [json!({"Text1": {"name": "Text2"}}), json!({"Text1": {"name": "A"}, "Text2": {"name": "a"}}), json!({"Text1": {"name": "x\ny"}})]
        {
            assert!(load(&|v| v["resource_fields"] = names.clone()).is_err(), "{names}");
        }
    }

    #[test]
    fn every_field_round_trips_with_a_format_version() {
        let s = Session::new(full());
        let text = s.save_json().unwrap();
        let v = serde_json::from_str::<Value>(&text).unwrap();
        assert_eq!(v["format_version"], json!(FORMAT_VERSION));
        assert_eq!(v["tasks"][2]["constraint"], json!({"SNET": "2026-03-09"}));
        assert!(v["tasks"][0].get("constraint").is_none(), "ASAP is not written");
        assert_eq!(v["tasks"][1]["outline_level"], json!(2));
        assert!(v["tasks"][0].get("outline_level").is_none(), "level 1 is not written");
        assert_eq!(v["resources"][0]["max_units"], json!(5_050));
        assert_eq!(v["resources"][1]["type"], json!("Material"));
        assert!(v["resources"][2].get("max_units").is_none(), "100% is not written");
        assert_eq!(v["next_resource_id"], json!(6));
        assert_eq!(v["status_date"], json!("2026-03-20"));
        assert_eq!(v["baselines_saved"], json!({"0": "2026-03-01", "10": "2026-03-02"}));
        assert_eq!(v["tasks"][1]["baselines"][1]["finish"], json!({"date": "2026-03-09", "minute": 1440}));
        assert_eq!((v["tasks"][1]["milestone"].clone(), v["tasks"][2]["milestone"].clone()), (json!(true), json!(false)));
        assert!(v["tasks"][0].get("baselines").is_none() && v["tasks"][0].get("actual_duration").is_none(), "none is not written");
        assert_eq!(Session::load_json(&text).unwrap().project, full());
    }

    /// File format 3 is the first with tracking data. A version-2 file opens unchanged with no
    /// status date and saves as version 3; a project without a status date writes none; a
    /// version-3 file reads its status date back; a bad one is refused.
    #[test]
    fn a_version_2_file_opens_unchanged_and_saves_as_the_newest() {
        assert_eq!(FORMAT_VERSION, 7);
        let v2 = json!({"name": "Old", "start": "2026-01-05", "format_version": 2,
            "tasks": [{"id": 1, "name": "A", "duration": 960}, {"id": 2, "name": "B", "duration": 480, "preds": [{"pred": 1, "kind": "FS", "lag": 480}]}],
            "next_id": 3});
        let s = Session::load_json(&v2.to_string()).unwrap();
        assert_eq!(s.project.status_date, None);
        let t = &s.project.tasks;
        assert_eq!((t[0].duration, t[1].duration, t[1].preds[0].lag), (960, 480, 480), "minutes are not migrated again");
        // A Mon 5 – Tue 6 (two 8-hour days); B after a day's lag, Thu 8.
        let sch = s.schedule.as_ref().unwrap();
        let d = |s: &str| s.parse::<Date>().unwrap();
        assert_eq!((sch.tasks[&TaskId(1)].start, sch.tasks[&TaskId(1)].finish), (d("2026-01-05"), d("2026-01-06")));
        assert_eq!((sch.tasks[&TaskId(2)].start, sch.tasks[&TaskId(2)].finish), (d("2026-01-08"), d("2026-01-08")));
        let text = s.save_json().unwrap();
        let saved = serde_json::from_str::<Value>(&text).unwrap();
        assert_eq!(saved["format_version"], json!(7));
        assert!(saved.get("status_date").is_none(), "no status date, none written");
        assert_eq!(Session::load_json(&text).unwrap().project, s.project);

        let mut v3 = v2.clone();
        v3["format_version"] = json!(3);
        v3["status_date"] = json!("2026-01-07");
        let s = Session::load_json(&v3.to_string()).unwrap();
        assert_eq!(s.project.status_date, Some(d("2026-01-07")));
        let again = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(again.project.status_date, Some(d("2026-01-07")));
        for bad in [json!("2026-02-30"), json!("07/01/2026"), json!(20260107), json!("10000-01-01")] {
            v3["status_date"] = bad.clone();
            assert!(Session::load_json(&v3.to_string()).is_err(), "{bad}");
        }
    }

    #[test]
    fn resources_are_validated_on_load_and_unique_ids_never_reused() {
        let mut p = full();
        p.next_resource_id = 0;
        let s = Session::load_json(&Session::new(p).save_json().unwrap()).unwrap();
        assert_eq!(s.project.next_resource_id, 5, "an existing Unique ID is never handed out again");
        // A file from before resources has none and writes none.
        let old = json!({"name": "x", "start": "2026-01-05", "tasks": [], "next_id": 1, "format_version": 1});
        let s = Session::load_json(&old.to_string()).unwrap();
        assert!(s.project.resources.is_empty());
        assert!(!s.save_json().unwrap().contains("resource"));
        let r = |extra: Value| {
            let mut one = json!({"id": 1, "name": "Ann"});
            if let (Some(o), Some(e)) = (one.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            json!({"name": "x", "start": "2026-01-05", "resources": [one]}).to_string()
        };
        assert!(Session::load_json(&r(json!({}))).is_ok());
        for broken in [
            json!({"id": 0}),
            json!({"name": "  "}),
            json!({"name": "A[1]"}),
            json!({"max_units": model::MAX_UNITS + 1}),
            json!({"max_units": -1}),
            json!({"standard_rate": -5}),
            json!({"cost_per_use": model::MAX_MONEY + 1}),
            json!({"type": "Person"}),
            json!({"accrue_at": "Never"}),
            json!({"initials": "x".repeat(300)}),
        ] {
            assert!(Session::load_json(&r(broken.clone())).is_err(), "{broken}");
        }
        let twice = json!({"name": "x", "start": "2026-01-05", "resources": [{"id": 2, "name": "A"}, {"id": 2, "name": "B"}]});
        assert!(Session::load_json(&twice.to_string()).is_err());
        let same_name = json!({"name": "x", "start": "2026-01-05", "resources": [{"id": 1, "name": "Ann"}, {"id": 2, "name": "ANN"}]});
        assert!(Session::load_json(&same_name.to_string()).is_err());
    }

    #[test]
    fn a_newer_version_is_refused_clearly() {
        let mut v = serde_json::from_str::<Value>(&Session::new(full()).save_json().unwrap()).unwrap();
        v["format_version"] = json!(FORMAT_VERSION + 1);
        let e = Session::load_json(&v.to_string()).err().unwrap().to_string();
        assert!(e.contains("newer ProjectCraft"), "{e}");
        v["format_version"] = json!("1");
        assert!(Session::load_json(&v.to_string()).is_err());
    }

    #[test]
    fn an_m0_file_loads_through_migration() {
        // As M0 wrote it: no format_version.
        let m0 = r#"{"name":"Old","start":"2026-01-05","calendar":{"working":[true,true,true,true,true,false,false],"holidays":[]},
            "tasks":[{"id":1,"name":"A","duration":2,"preds":[]},{"id":2,"name":"B","duration":1,"preds":[{"pred":1,"kind":"FS","lag":0}]}],"next_id":3}"#;
        let s = Session::load_json(m0).unwrap();
        assert_eq!(s.project.tasks.len(), 2);
        // No constraint field: As Soon As Possible, and none is written back.
        assert!(s.project.tasks.iter().all(|t| t.constraint == Constraint::Asap));
        assert!(!s.save_json().unwrap().contains("constraint"));
        assert!(s.schedule.is_ok());
    }

    /// A version-1 file counted whole working days. It opens with the same dates, its durations
    /// and lags in working minutes at its own hours per day, and saves as the current version that
    /// reads back the same.
    #[test]
    fn a_version_1_file_migrates_to_minutes_with_the_same_dates() {
        let v1 = |options: Value| {
            json!({"name": "Old", "start": "2026-01-05", "format_version": 1, "options": options,
                "tasks": [{"id": 1, "name": "A", "duration": 3}, {"id": 2, "name": "B", "duration": 2, "preds": [{"pred": 1, "kind": "FS", "lag": 2}]},
                    {"id": 3, "name": "M", "duration": 0, "preds": [{"pred": 2, "kind": "SS", "lag": -1}]}], "next_id": 4})
            .to_string()
        };
        let d = |s: &str| s.parse::<Date>().unwrap();
        for (options, day) in [(json!({}), 480), (json!({"minutes_per_day": 450}), 450), (json!({"minutes_per_day": 1440}), 1440)] {
            let s = Session::load_json(&v1(options.clone())).unwrap();
            let t = &s.project.tasks;
            assert_eq!((t[0].duration, t[1].duration, t[2].duration), (3 * day, 2 * day, 0), "{options}");
            assert_eq!((t[1].preds[0].lag, t[2].preds[0].lag), (2 * day, -day));
            assert_eq!(s.project.preds_text_rows(&t[1].preds), "1FS+2", "shown as days, as before");
            let sch = s.schedule.as_ref().unwrap();
            if day == 480 {
                // The calendar's 8-hour days: A Mon 5 – Wed 7; B after two days' lag, Mon 12 – Tue
                // 13; M one day before B starts, Fri 9.
                let shown = |id: u32| (sch.tasks[&TaskId(id)].start, sch.tasks[&TaskId(id)].finish);
                assert_eq!(shown(1), (d("2026-01-05"), d("2026-01-07")));
                assert_eq!(shown(2), (d("2026-01-12"), d("2026-01-13")));
                assert_eq!(shown(3), (d("2026-01-09"), d("2026-01-09")));
            }
            let text = s.save_json().unwrap();
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["format_version"], json!(FORMAT_VERSION));
            let again = Session::load_json(&text).unwrap();
            assert_eq!(again.project, s.project, "a saved file is not migrated again");
            assert_eq!(again.schedule.as_ref().unwrap(), sch);
        }
        // A day count version 1 refused is still refused, not let through as minutes.
        let mut big = serde_json::from_str::<Value>(&v1(json!({}))).unwrap();
        big["tasks"][0]["duration"] = json!(model::MAX_DAYS + 1);
        assert!(Session::load_json(&big.to_string()).err().unwrap().to_string().contains("task 1"));
        big["tasks"][0]["duration"] = json!(model::MAX_DAYS);
        assert_eq!(Session::load_json(&big.to_string()).unwrap().project.tasks[0].duration, model::MAX_DAYS * 480);
        big["tasks"][1]["preds"][0]["lag"] = json!(i64::MIN);
        assert!(Session::load_json(&big.to_string()).is_err());
        // A version-2 file's values are minutes already.
        let v2 = json!({"name": "New", "start": "2026-01-05", "format_version": 2, "tasks": [{"id": 1, "name": "A", "duration": 240}], "next_id": 2});
        let s = Session::load_json(&v2.to_string()).unwrap();
        assert_eq!(s.project.tasks[0].duration, 240);
        assert_eq!(s.schedule.as_ref().unwrap().tasks[&TaskId(1)].finish_at.minute, 12 * 60, "half a day: Monday 8:00–12:00");
    }

    #[test]
    fn calendar_exceptions_are_written_as_such_and_old_holidays_load_as_non_working() {
        let text = Session::new(full()).save_json().unwrap();
        let v = serde_json::from_str::<Value>(&text).unwrap();
        assert_eq!(
            v["calendar"]["exceptions"],
            json!([{"date": "2026-04-03", "working": false}, {"date": "2026-04-04", "working": true}, {"date": "2026-04-11", "working": true, "times": [{"from": 540, "to": 780}]}])
        );
        assert!(v["calendar"].get("holidays").is_none());
        // M0 and early version 1 files wrote non-working days as `holidays`.
        for version in [json!(null), json!(1)] {
            let mut old = json!({"name": "Old", "start": "2026-01-05", "calendar": {"working": [true, true, true, true, true, false, false], "holidays": ["2026-01-07"]},
                "tasks": [{"id": 1, "name": "A", "duration": 3}], "next_id": 2});
            if !version.is_null() {
                old["format_version"] = version;
            }
            let s = Session::load_json(&old.to_string()).unwrap();
            assert_eq!(s.project.calendar.exceptions.get(&Date::from_ymd(2026, 1, 7).unwrap()), Some(&false));
            // Mon 5, Tue 6, (Wed 7 off), Thu 8.
            assert_eq!(s.schedule.as_ref().unwrap().tasks[&TaskId(1)].finish, Date::from_ymd(2026, 1, 8).unwrap());
            assert!(!s.save_json().unwrap().contains("holidays"));
        }
        // Too many exceptions, or a bad exception date, is refused.
        let many: Vec<Value> = (0..=model::MAX_EXCEPTIONS as i64)
            .map(|n| json!({"date": Date::from_ymd(2000, 1, 1).unwrap().add_days(n).unwrap().to_string(), "working": true}))
            .collect();
        let big =
            json!({"name": "x", "start": "2026-01-05", "calendar": {"working": [true, true, true, true, true, true, true], "exceptions": many}});
        assert!(Session::load_json(&big.to_string()).is_err());
        let junk = json!({"name": "x", "start": "2026-01-05", "calendar": {"working": [true, true, true, true, true, true, true], "exceptions": [{"date": "2026-02-30"}]}});
        assert!(Session::load_json(&junk.to_string()).is_err());
    }

    #[test]
    fn working_times_and_options_are_additive_and_bad_ones_are_refused() {
        let v = serde_json::from_str::<Value>(&Session::new(full()).save_json().unwrap()).unwrap();
        assert_eq!(v["calendar"]["times"][0], json!([{"from": 480, "to": 720}, {"from": 780, "to": 1020}]));
        assert_eq!(v["calendar"]["times"][1], json!([]));
        assert_eq!(v["calendar"]["times"][4], json!([{"from": 450, "to": 930}]));
        assert_eq!(
            v["options"],
            json!({"minutes_per_day": 450, "minutes_per_week": 2250, "days_per_month": 21, "task_type": "FixedDuration", "effort_driven": true, "estimated": true, "manual": true, "units_format": "Decimal", "duration_unit": "h", "work_unit": "w", "labels": {"minutes": 0, "hours": 1, "days": 2, "weeks": 0, "months": 0, "space": true}, "earned_baseline": 2, "earned_physical": true, "critical_slack": 3, "multiple_critical": true, "soft_constraints": true, "autolink": true, "new_on_today": true, "spelling": "American", "standard_rate": 1250, "overtime_rate": 1875, "fixed_cost_accrual": "End", "status_moves": {"completed_back": true, "remaining_back": true, "remaining_forward": true, "completed_forward": true}, "whole_in_progress": true, "actual_costs": {"by_hand": true, "spread_cost": true, "spread_percent": true},
                "periods": {"week_start": 6, "fiscal_month": 4, "fiscal_by_start": true}})
        );
        // The task-type options are written only when they differ from Project's defaults.
        let plain = serde_json::from_str::<Value>(&Session::new(Project::new("x", Date::EPOCH)).save_json().unwrap()).unwrap();
        assert_eq!(plain["options"], json!({"minutes_per_day": 480, "minutes_per_week": 2400, "days_per_month": 20}));
        // A file from before working times: the default hours on every working weekday, default options.
        let old = json!({"name": "Old", "start": "2026-01-05", "format_version": 1, "calendar": {"working": [true, true, true, true, true, false, false],
            "exceptions": [{"date": "2026-01-10", "working": true}]}, "tasks": [{"id": 1, "name": "A", "duration": 3}], "next_id": 2});
        let s = Session::load_json(&old.to_string()).unwrap();
        let c = &s.project.calendar;
        assert_eq!(c.weekday_times(0), &model::DEFAULT_WORKING_TIMES);
        assert!(c.weekday_times(5).is_empty());
        assert_eq!(c.times_on(Date::from_ymd(2026, 1, 10).unwrap()), &model::DEFAULT_WORKING_TIMES);
        assert_eq!(s.project.options, model::Options::default());
        let partial = json!({"name": "x", "start": "2026-01-05", "options": {"minutes_per_day": 420}});
        assert_eq!(Session::load_json(&partial.to_string()).unwrap().project.options.minutes_per_week, 2400);
        // Times win over the flags: a week whose only times are Saturday's works Saturday only.
        let week = |day: Value| json!({"name": "x", "start": "2026-01-05", "calendar": {"working": [true, true, true, true, true, true, true], "times": [[], [], [], [], [], day, []]}});
        let sat = Session::load_json(&week(json!([{"from": 540, "to": 780}])).to_string()).unwrap();
        assert_eq!(sat.project.calendar.working, [false, false, false, false, false, true, false]);
        // Hostile times and options are refused, never trusted.
        for bad in [
            json!([{"from": 720, "to": 480}]),
            json!([{"from": 0, "to": 1441}]),
            json!([{"from": 480, "to": 780}, {"from": 720, "to": 900}]),
            json!([{"from": -1, "to": 5}]),
            json!([{"from": 70000, "to": 5}]),
            Value::Array(vec![json!({"from": 0, "to": 1}); 11]),
        ] {
            assert!(Session::load_json(&week(bad.clone()).to_string()).is_err(), "{bad}");
        }
        let off_with_times = json!({"name": "x", "start": "2026-01-05", "calendar": {"working": [true, true, true, true, true, true, true],
            "exceptions": [{"date": "2026-01-12", "working": false, "times": [{"from": 540, "to": 780}]}]}});
        assert!(Session::load_json(&off_with_times.to_string()).is_err());
        for bad in [json!({"minutes_per_day": 0}), json!({"minutes_per_week": 999_999}), json!({"days_per_month": 32}), json!({"days_per_month": -1})]
        {
            let p = json!({"name": "x", "start": "2026-01-05", "options": bad});
            assert!(Session::load_json(&p.to_string()).is_err(), "{p}");
        }
    }

    #[test]
    fn validation_refuses_what_commands_never_make_and_repairs_next_id() {
        let mut p = full();
        p.next_id = 1;
        let s = Session::load_json(&Session::new(p).save_json().unwrap()).unwrap();
        assert_eq!(s.project.next_id, 8, "a deleted or existing id is never reused");
        for broken in [
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1}, {"id": 1, "name": "b", "duration": 1}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 0, "name": "a", "duration": 1}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": -1}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1, "priority": 1001}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1, "priority": -1}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1, "leveling_delay": -1}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1, "leveling_delay": model::MAX_MINUTES + 1}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1, "preds": [{"pred": 7}]}]}),
            json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1}, {"id": 2, "name": "b", "duration": 1, "preds": [{"pred": 1, "lag": i64::MIN}]}]}),
            json!([1, 2]),
        ] {
            assert!(Session::load_json(&broken.to_string()).is_err(), "{broken}");
        }
        // A loop of links loads; the scheduler reports it.
        let looped = json!({"name": "x", "start": "2026-01-05", "tasks": [{"id": 1, "name": "a", "duration": 1, "preds": [{"pred": 2}]}, {"id": 2, "name": "b", "duration": 1, "preds": [{"pred": 1}]}]});
        assert!(Session::load_json(&looped.to_string()).unwrap().schedule.is_err());
    }

    #[test]
    fn save_is_atomic_and_keeps_the_previous_save_as_bak() {
        let dir = tmp_dir("save");
        let path = dir.join("plan.projectcraft");
        let mut s = Session::new(full());
        s.save_to(&path).unwrap();
        assert!(!sibling(&path, ".bak").exists());
        s.run("task.add", &json!({"name": "Snag list", "duration": 3})).unwrap();
        s.save_to(&path).unwrap();
        assert_eq!(Session::open(&path).unwrap().project, s.project);
        assert_eq!(Session::open(&sibling(&path, ".bak")).unwrap().project, full());
        assert!(!sibling(&path, ".tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn saves_and_bak_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("modes");
        let path = dir.join("plan.projectcraft");
        // An existing file and stale temp, both world-readable, end owner-only.
        fs::write(&path, b"{}").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(sibling(&path, ".tmp"), b"").unwrap();
        fs::set_permissions(sibling(&path, ".tmp"), fs::Permissions::from_mode(0o666)).unwrap();
        let s = Session::new(full());
        s.save_to(&path).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&sibling(&path, ".bak")), 0o600);
        s.save_to(&path).unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&sibling(&path, ".bak")), 0o600);
        let copy = dir.join("plan.projectcraft.recovery");
        s.save_copy_to(&copy).unwrap();
        assert_eq!(mode(&copy), 0o600);
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn private_files_and_folders_are_owner_only() {
        let dir = tmp_dir("private");
        let nested = dir.join("a").join("b");
        create_private_dir_all(&nested).unwrap();
        assert_eq!(mode(&dir.join("a")), 0o700);
        assert_eq!(mode(&nested), 0o700);
        let file = nested.join("recent-files.txt");
        write_private(&file, b"one\n").unwrap();
        write_private(&file, b"two\n").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two\n");
        assert_eq!(mode(&file), 0o600);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_copy_is_saved_without_a_bak() {
        let dir = tmp_dir("copy");
        let path = dir.join("plan.projectcraft.recovery");
        let s = Session::new(full());
        s.save_copy_to(&path).unwrap();
        s.save_copy_to(&path).unwrap();
        assert_eq!(Session::open(&path).unwrap().project, full());
        assert!(!sibling(&path, ".bak").exists() && !sibling(&path, ".tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_interrupted_save_leaves_the_previous_file_intact() {
        let dir = tmp_dir("interrupted");
        let path = dir.join("plan.projectcraft");
        Session::new(full()).save_to(&path).unwrap();
        let before = fs::read(&path).unwrap();

        // The writer fails halfway through.
        let failed = replace_file(&path, true, |f| {
            f.write_all(b"{\"name\": \"half")?;
            Err(io::Error::other("disk full"))
        });
        assert!(failed.is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!sibling(&path, ".tmp").exists());

        // The process died after writing the temp file, before the rename.
        fs::write(sibling(&path, ".tmp"), b"{\"name\": \"half").unwrap();
        assert_eq!(Session::open(&path).unwrap().project, full());
        Session::new(full()).save_to(&path).unwrap();
        assert_eq!(Session::open(&path).unwrap().project, full());
        let _ = fs::remove_dir_all(dir);
    }

    /// A disk that fails at one step of a save: the flush of the staged file, or the rename.
    struct FailingDisk {
        sync: bool,
        rename: bool,
    }

    impl atomic::AtomicFs for FailingDisk {
        fn create_new(&self, path: &Path) -> io::Result<File> {
            atomic::RealFs.create_new(path)
        }
        fn sync(&self, file: &File) -> io::Result<()> {
            if self.sync { Err(io::Error::new(io::ErrorKind::StorageFull, "injected: disk full")) } else { atomic::RealFs.sync(file) }
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            if self.rename { Err(io::Error::other("injected: power cut before the rename")) } else { atomic::RealFs.rename(from, to) }
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            atomic::RealFs.remove(path)
        }
        fn sync_dir(&self, dir: &Path) -> io::Result<()> {
            atomic::RealFs.sync_dir(dir)
        }
        fn set_permissions(&self, file: &File, perms: fs::Permissions) -> io::Result<()> {
            atomic::RealFs.set_permissions(file, perms)
        }
    }

    #[test]
    fn a_save_interrupted_by_the_disk_leaves_the_old_file_whole() {
        let dir = tmp_dir("injected");
        let path = dir.join("plan.projectcraft");
        Session::new(full()).save_to(&path).unwrap();
        let before = fs::read(&path).unwrap();
        let mut s = Session::new(full());
        s.run("task.add", &json!({"name": "Snag list", "duration": 3})).unwrap();
        let text = s.save_json().unwrap();
        let no_retry = atomic::RenameRetry { attempts: 0, first_delay_ms: 0 };
        for disk in [FailingDisk { sync: true, rename: false }, FailingDisk { sync: false, rename: true }] {
            let failed = replace_file_with(&disk, no_retry, &path, true, |f| f.write_all(text.as_bytes()));
            assert!(failed.is_err());
            assert_eq!(fs::read(&path).unwrap(), before, "the old file, never a broken one");
            assert_eq!(Session::open(&path).unwrap().project, full());
            let left: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
            assert_eq!(left.len(), 2, "only the file and its .bak: {left:?}");
        }
        // The next save on a working disk lands whole.
        replace_file_with(&FailingDisk { sync: false, rename: false }, no_retry, &path, true, |f| f.write_all(text.as_bytes())).unwrap();
        assert_eq!(Session::open(&path).unwrap().project, s.project);
        assert_eq!(Session::open(&sibling(&path, ".bak")).unwrap().project, full());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn opening_a_missing_or_binary_file_is_an_error() {
        let dir = tmp_dir("open");
        assert!(Session::open(&dir.join("missing.projectcraft")).is_err());
        fs::write(dir.join("bin.projectcraft"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(Session::open(&dir.join("bin.projectcraft")).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    /// Writes `dir/name`, last modified `secs_ago` seconds ago.
    fn aged(dir: &Path, name: &str, secs_ago: u64) -> PathBuf {
        let p = dir.join(name);
        let f = File::create(&p).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs_ago)).unwrap();
        p
    }

    #[test]
    fn stale_save_temps_are_swept_and_nothing_else() {
        let dir = tmp_dir("sweep");
        let path = dir.join("plan.projectcraft");
        Session::new(full()).save_to(&path).unwrap();
        let old = 2 * STALE_TEMP_SECS;
        let stale = aged(&dir, ".plan.projectcraft.4242-0.craft_tmp", old);
        let stale_bak = aged(&dir, ".plan.projectcraft.bak.4242-1.craft_tmp", old);
        let kept = [
            aged(&dir, &format!(".plan.projectcraft.{}-7.craft_tmp", std::process::id()), 5), // a save in progress
            aged(&dir, ".plan.projectcraft.4243-0.craft_tmp", 60),                            // recent
            aged(&dir, ".other.projectcraft.4242-0.craft_tmp", old),                          // another file's
            aged(&dir, ".plan.projectcraft.recovery.4242-0.craft_tmp", old),                  // another file's
            aged(&dir, ".plan.projectcraft.x-0.craft_tmp", old),                              // not our pattern
            aged(&dir, ".plan.projectcraft.4242-0.craft_tmp.keep", old),
            aged(&dir, "plan.projectcraft.4242-0.craft_tmp", old),
            aged(&dir, "notes.txt", old),
        ];
        fs::create_dir(dir.join(".plan.projectcraft.4244-0.craft_tmp")).unwrap(); // a folder, not a file
        assert_eq!(sweep_stale_temps(&path), TempSweep { removed: 2, failed: false });
        assert!(!stale.exists() && !stale_bak.exists());
        for k in &kept {
            assert!(k.exists(), "{} kept", k.display());
        }
        assert!(dir.join(".plan.projectcraft.4244-0.craft_tmp").is_dir());
        // A missing folder or file is no failure.
        assert_eq!(sweep_stale_temps(&dir.join("nope").join("plan.projectcraft")), TempSweep::default());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_long_name_is_never_swept() {
        let dir = tmp_dir("sweep-long");
        let name = format!("{}.projectcraft", "a".repeat(60));
        let stem: String = name.chars().take(TEMP_STEM_CHARS).collect();
        let t = aged(&dir, &format!(".{stem}.4242-0.craft_tmp"), 2 * STALE_TEMP_SECS);
        assert_eq!(sweep_stale_temps(&dir.join(&name)), TempSweep::default());
        assert!(t.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_named_like_a_temp_is_not_followed_or_removed() {
        let dir = tmp_dir("sweep-link");
        let path = dir.join("plan.projectcraft");
        Session::new(full()).save_to(&path).unwrap();
        let target = aged(&dir, "precious.txt", 2 * STALE_TEMP_SECS);
        let link = dir.join(".plan.projectcraft.4242-0.craft_tmp");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert_eq!(sweep_stale_temps_older_than(&path, std::time::Duration::ZERO), TempSweep::default());
        assert!(fs::symlink_metadata(&link).is_ok() && target.exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_temp_that_cannot_be_removed_is_reported_and_left() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("sweep-locked");
        let path = dir.join("plan.projectcraft");
        Session::new(full()).save_to(&path).unwrap();
        let stale = aged(&dir, ".plan.projectcraft.4242-0.craft_tmp", 2 * STALE_TEMP_SECS);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        // Root can remove from a read-only folder; there is nothing to check then.
        if File::create(dir.join("probe")).is_err() {
            assert_eq!(sweep_stale_temps(&path), TempSweep { removed: 0, failed: true });
            assert!(stale.exists());
        }
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(dir);
    }

    proptest::proptest! {
        #[test]
        fn load_never_panics_on_arbitrary_bytes(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
            let _ = Session::load_json(&String::from_utf8_lossy(&bytes));
        }

        #[test]
        fn load_never_panics_on_mutated_files(cut in 0usize..2000, junk in "\\PC{0,8}") {
            let text = Session::new(full()).save_json().unwrap();
            let at = text.char_indices().map(|(i, _)| i).nth(cut).unwrap_or(text.len());
            let _ = Session::load_json(&format!("{}{junk}{}", &text[..at], &text[at..]));
        }
    }

    #[test]
    fn a_small_file_whose_calendars_cover_too_many_days_is_refused() {
        let mut p = Project::new("x", Date::EPOCH);
        let (start, finish) = model::rule_dates();
        p.calendar
            .add_rule(model::CalendarException {
                name: "Always".into(),
                start,
                finish,
                occurrences: None,
                recurrence: Default::default(),
                times: vec![],
            })
            .unwrap();
        let text = Session::new(p.clone()).save_json().unwrap();
        assert_eq!(Session::load_json(&text).unwrap().project, p, "one is fine");
        let mut v = serde_json::from_str::<Value>(&text).unwrap();
        let rule = v["calendar"]["rules"][0].clone();
        v["resources"] = (1..=100).map(|i| json!({"id": i, "name": format!("R{i}"), "calendar": {"rules": [rule]}})).collect();
        let e = Session::load_json(&v.to_string()).err().unwrap().to_string();
        assert!(e.contains("cover more than"), "{e}");
    }
}

#[cfg(test)]
mod rule_day_tests {
    use serde_json::json;

    /// The project summary task: first start to last finish, the totals, and % complete by
    /// duration; an inactive task counts for nothing.
    #[test]
    fn the_whole_project_as_one_task() {
        let mut s = crate::Session::new(crate::model::Project::new("Fair", "2026-01-05".parse().unwrap()));
        assert!(s.schedule.as_ref().unwrap().project.is_none(), "no tasks");
        for (name, days) in [("Book", 1), ("Build", 3), ("Later", 20)] {
            s.run("task.add", &json!({"name": name, "duration": days})).unwrap();
        }
        s.run("task.setPredecessors", &json!({"id": 2, "text": "1"})).unwrap();
        s.run("task.setFixedCost", &json!({"id": 1, "amount": 2500})).unwrap();
        s.run("task.setActive", &json!({"ids": [3], "active": false})).unwrap();
        s.run("task.setProgress", &json!({"id": 1, "percent": 100})).unwrap();
        let d = s.schedule.as_ref().unwrap().project.unwrap();
        assert_eq!((d.start.to_string(), d.finish.to_string()), ("2026-01-05".into(), "2026-01-08".into()));
        assert_eq!((d.actual_duration, d.remaining_duration, d.percent_complete, d.amounts.cost), (480, 3 * 480, 25, 2500));
    }

    #[test]
    fn an_inactive_resource_keeps_its_work_and_takes_no_more() {
        let mut s = crate::sample();
        s.run(
            "resource.set",
            &json!({"id": 1, "inactive": true, "email": " priya@example.org ", "booking": "Proposed", "notes": "Part time\r\nfrom May"}),
        )
        .unwrap();
        let d = &s.project.resources[0].details;
        assert_eq!((d.email.as_str(), d.proposed, d.notes.as_str()), ("priya@example.org", true, "Part time\nfrom May"));
        assert!(s.project.assignments.iter().any(|a| a.resource.0 == 1), "its work stays");
        assert!(s.run("assignment.add", &json!({"task": 4, "resource": 1})).is_err());
        // A material has no email; too long a note is refused whole.
        assert!(s.run("resource.set", &json!({"id": 4, "email": "x"})).is_err());
        let before = s.project.clone();
        assert!(s.run("resource.set", &json!({"id": 2, "code": "x", "notes": "x".repeat(32_001)})).is_err());
        assert_eq!(s.project, before);
    }

    /// The option marks a new task's duration until one is typed.
    #[test]
    fn new_tasks_can_have_estimated_durations() {
        let mut s = crate::Session::new(crate::model::Project::new("Fair", "2026-01-05".parse().unwrap()));
        s.run("project.setOptions", &json!({"newTasksEstimated": true})).unwrap();
        for v in [json!({}), json!({"duration": 2}), json!({"duration": "2d?"})] {
            s.run("task.add", &v).unwrap();
        }
        assert_eq!(s.project.tasks.iter().map(|t| t.estimated).collect::<Vec<_>>(), [true, false, true]);
    }

    /// A split task that gains subtasks takes their duration: its splits go, or the file its plan
    /// saves to would be refused.
    #[test]
    fn a_split_task_made_a_summary_opens_again() {
        let mut s = crate::sample();
        s.run("task.split", &json!({"id": 4, "stop": "2026-11-12", "resume": "2026-11-13"})).unwrap();
        assert_eq!(s.project.tasks[3].splits.len(), 1);
        assert_eq!(crate::Session::load_json(&s.save_json().unwrap()).unwrap().project, s.project);
        s.run("task.indent", &json!({"ids": [5]})).unwrap();
        assert!(s.project.tasks[3].splits.is_empty());
        assert_eq!(crate::Session::load_json(&s.save_json().unwrap()).unwrap().project, s.project);
    }

    /// Every plan the commands can make opens again: past the days a file may hold, the edit is
    /// refused and changes nothing.
    #[test]
    fn a_plan_too_large_to_open_again_is_not_saved() {
        let s = crate::sample();
        let size = s.save_json().unwrap().len() as u64;
        assert!(crate::Session::file_text(&s.project, size).is_ok());
        assert!(crate::Session::file_text(&s.project, size - 1).unwrap_err().to_string().contains("wasn't saved"));
    }

    #[test]
    fn an_edit_past_the_files_rule_days_is_refused() {
        let mut s = crate::sample();
        // 166 years of days: about 60,000 each.
        for name in ["B", "C", "D"] {
            s.run("calendar.add", &json!({"name": name})).unwrap();
        }
        // 20 on each of the four calendars, then one at a time.
        let long = |n: usize| json!({"name": format!("Long {n}"), "date": "1984-01-01", "finish": "2149-12-31", "working": true});
        s.run("calendar.addException", &long(0)).unwrap();
        let rule = s.project.calendar.rules().exceptions()[0].clone();
        s.project.calendar.set_rules(vec![rule; 20], vec![], None).unwrap();
        let full = s.project.calendar.clone();
        s.project.calendars.iter_mut().for_each(|c| c.calendar = full.clone());
        let refused = (80..100).find(|&n| s.run("calendar.addException", &long(n)).is_err()).unwrap();
        assert_eq!(refused, 82, "5,000,000 days at 60,631 each");
        let before = s.project.clone();
        assert!(s.run("calendar.addException", &long(refused)).unwrap_err().to_string().contains("5000000 days"));
        assert_eq!(s.project, before);
        assert_eq!(crate::Session::load_json(&s.save_json().unwrap()).unwrap().project, before);
    }
}
