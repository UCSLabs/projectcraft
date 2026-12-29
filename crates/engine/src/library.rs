//! Reports kept for every plan: a report in a file of its own, to share, and the folder of them that
//! is the owner's library. What is taken into a plan is a copy; neither changes the other afterwards.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::model::{CustomField, CustomReport, FieldTable, ObjectKind, Picture, Project, ReportBy, ReportObject, report_name};
use crate::{CmdError, CommandSpec, Session, create_private_dir_all, object, opt_str_param, str_param, write_private};

/// The extension of a report's file.
pub const REPORT_EXTENSION: &str = "projectcraft-report";
/// The most reports a library shows.
pub const MAX_LIBRARY: usize = 500;
/// A report's file is at most this large: the pictures of a plan, as text, and the rest.
const MAX_REPORT_FILE: u64 = 80 * 1024 * 1024;
/// The version this build writes, and the newest it reads.
const REPORT_VERSION: u64 = 1;

/// A report in a file of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportFile {
    report_version: u64,
    pub report: CustomReport,
    /// Those stored on it.
    #[serde(default)]
    pictures: Vec<Picture>,
    /// What the plan it is from calls the custom fields it uses, by their first names.
    #[serde(default)]
    task_fields: BTreeMap<String, String>,
    #[serde(default)]
    resource_fields: BTreeMap<String, String>,
}

fn unreadable(e: impl std::fmt::Display) -> CmdError {
    CmdError::Io(format!("not a ProjectCraft report: {e}"))
}

/// The custom fields a report uses, and whether of tasks or of resources.
fn custom_fields(r: &CustomReport) -> impl Iterator<Item = (FieldTable, CustomField)> {
    r.objects.iter().filter_map(|o| o.kind.data()).flat_map(|d| {
        let table = if d.by == ReportBy::Resources { FieldTable::Resource } else { FieldTable::Task };
        let tests = d.filter.iter().flatten().map(|t| &t.field);
        let keys = d.sort.iter().chain(&d.group).map(|k| &k.field);
        d.fields.iter().chain(tests).chain(keys).filter_map(move |f| Some((table, CustomField::from_name(f)?)))
    })
}

impl ReportFile {
    /// One of the plan's reports, with its pictures and what its custom fields are called.
    pub fn of(p: &Project, name: &str) -> Result<ReportFile, CmdError> {
        let report = p.report(name)?.clone();
        let mut out = ReportFile {
            report_version: REPORT_VERSION,
            pictures: Vec::new(),
            task_fields: BTreeMap::new(),
            resource_fields: BTreeMap::new(),
            report,
        };
        for (table, field) in custom_fields(&out.report) {
            let names = if table == FieldTable::Resource { &mut out.resource_fields } else { &mut out.task_fields };
            names.insert(field.name().to_owned(), p.field_name(table, field));
        }
        let shown = |q: &&Picture| out.report.objects.iter().any(|o| matches!(&o.kind, ObjectKind::Picture(r) if r.picture.as_ref() == Some(&q.id)));
        out.pictures = p.pictures.iter().filter(shown).cloned().collect();
        Ok(out)
    }

    /// Reads one from anywhere: it is held to what a plan's own reports are.
    pub fn read(bytes: &[u8]) -> Result<ReportFile, CmdError> {
        if bytes.len() as u64 > MAX_REPORT_FILE {
            return Err(unreadable(format!("larger than {} MB", MAX_REPORT_FILE / 1024 / 1024)));
        }
        let v: serde_json::Value = serde_json::from_slice(bytes).map_err(unreadable)?;
        match v.get("report_version").and_then(serde_json::Value::as_u64) {
            Some(1..=REPORT_VERSION) => {}
            Some(n) if n > 0 => return Err(CmdError::Io("this report was saved by a newer ProjectCraft. Update ProjectCraft to open it.".into())),
            _ => return Err(unreadable("it doesn't say which version it is")),
        }
        let mut file: ReportFile = serde_json::from_value(v).map_err(unreadable)?;
        if file.report.objects.len() > crate::model::MAX_REPORT_OBJECTS || file.pictures.len() > crate::model::MAX_REPORT_OBJECTS {
            return Err(unreadable(format!("a report has at most {} objects", crate::model::MAX_REPORT_OBJECTS)));
        }
        file.report.name = report_name(&file.report.name)?;
        // One from a folder would be looked for in the folder of whoever opens it, unasked.
        if file.links().any(|l| !crate::pictures::is_whole(l)) {
            return Err(unreadable("a linked picture's file isn't given in full"));
        }
        // A plan of nothing else is checked as any plan is.
        file.put(&mut Project { reports: Vec::new(), pictures: Vec::new(), ..Project::new("", crate::model::Date::EPOCH) })?;
        Ok(file)
    }

    pub fn open(path: &Path) -> Result<ReportFile, CmdError> {
        let bytes = crate::disk::read(path, MAX_REPORT_FILE).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))?;
        ReportFile::read(&bytes)
    }

    pub fn save(&self, path: &Path) -> Result<(), CmdError> {
        let text = serde_json::to_vec_pretty(self).map_err(|e| CmdError::Io(e.to_string()))?;
        if text.len() as u64 > MAX_REPORT_FILE {
            return Err(CmdError::Io(format!("the report would be larger than the {} MB that opens again", MAX_REPORT_FILE / 1024 / 1024)));
        }
        // Never over a good one with one that doesn't open again.
        ReportFile::read(&text)?;
        write_private(path, &text).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))
    }

    /// The files its linked pictures are in.
    pub fn links(&self) -> impl Iterator<Item = &str> {
        self.report.objects.iter().filter_map(|o| if let ObjectKind::Picture(q) = &o.kind { q.link.as_deref() } else { None })
    }

    /// Puts a copy in the plan. On an error the plan may hold part of it: the caller puts it back.
    pub(crate) fn put(&self, p: &mut Project) -> Result<(), CmdError> {
        let mut report = self.report.clone();
        // A picture may go by another number there.
        let mut ids = BTreeMap::new();
        let used: BTreeSet<&String> =
            report.objects.iter().filter_map(|o| if let ObjectKind::Picture(q) = &o.kind { q.picture.as_ref() } else { None }).collect();
        for q in self.pictures.iter().filter(|q| used.contains(&q.id)) {
            ids.insert(q.id.as_str(), p.add_picture(&q.bytes)?);
        }
        for o in &mut report.objects {
            if let ReportObject { kind: ObjectKind::Picture(q), .. } = o {
                q.picture = match &q.picture {
                    Some(id) => Some(ids.get(id.as_str()).cloned().ok_or_else(|| unreadable("one of its pictures isn't in it"))?),
                    None => None,
                };
            }
        }
        Ok(p.add_report(report)?)
    }

    /// The custom fields it uses that the plan `p` calls something else: each by its first name, what
    /// it was called, and what it is there. Nothing is guessed: the report still shows the field it names.
    pub fn other_fields(&self, p: &Project) -> Vec<(String, String, String)> {
        let tables = [(FieldTable::Task, &self.task_fields), (FieldTable::Resource, &self.resource_fields)];
        let all = tables.into_iter().flat_map(|(table, names)| names.iter().map(move |(first, was)| (table, first, was)));
        all.filter_map(|(table, first, was)| {
            let now = p.field_name(table, CustomField::from_name(first)?);
            (now.trim().to_lowercase() != was.trim().to_lowercase()).then(|| (first.clone(), was.chars().take(100).collect(), now))
        })
        .collect()
    }
}

/// The owner's reports, one file each in a folder of the settings.
#[derive(Debug, Clone)]
pub struct Library {
    folder: PathBuf,
    /// What each file read last was called, and when it was changed and how long it was then.
    known: RefCell<BTreeMap<PathBuf, (SystemTime, u64, String)>>,
}

/// What a library holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Shelf {
    /// By name, in order.
    pub reports: Vec<(String, PathBuf)>,
    /// The files that can't be used, and why.
    pub damaged: Vec<(String, String)>,
}

impl Library {
    pub fn new(folder: PathBuf) -> Library {
        Library { folder, known: RefCell::default() }
    }

    /// Where a report of this name is kept: the same in any case, whatever the file system does.
    fn place(&self, name: &str) -> PathBuf {
        let low = name.trim().to_lowercase();
        let number = low.bytes().fold(0xcbf2_9ce4_8422_2325u64, |n, b| (n ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        let plain: String = low.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(40).collect();
        self.folder.join(format!("{plain}-{number:016x}.{REPORT_EXTENSION}"))
    }

    /// Where it is: a file put in the folder by hand may be called anything.
    fn find(&self, name: &str) -> Option<PathBuf> {
        let (place, low) = (self.place(name), name.trim().to_lowercase());
        // One put there by hand may hold another report.
        let held = crate::disk::is_file(&place).then(|| self.name_of(&place));
        if matches!(&held, Some(Ok(n)) if n.trim().to_lowercase() == low) {
            return Some(place);
        }
        let other = self.list().reports.into_iter().find(|(n, _)| n.trim().to_lowercase() == low).map(|(_, path)| path);
        // A damaged one is taken for what it was only where no other has the name.
        other.or_else(|| matches!(held, Some(Err(_))).then_some(place))
    }

    fn found(&self, name: &str) -> Result<PathBuf, CmdError> {
        let none = || CmdError::Params(format!("the library has no report {:?}", name.chars().take(60).collect::<String>()));
        self.find(name).ok_or_else(none)
    }

    /// What the report in a file is called. Read again only when the file has changed.
    fn name_of(&self, path: &Path) -> Result<String, CmdError> {
        let now = std::fs::metadata(path).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
        if let (Some(now), Some((when, long, name))) = (now, self.known.borrow().get(path))
            && now == (*when, *long)
        {
            return Ok(name.clone());
        }
        let name = ReportFile::open(path)?.report.name;
        if let Some((when, long)) = now {
            self.known.borrow_mut().insert(path.to_path_buf(), (when, long, name.clone()));
        }
        Ok(name)
    }

    /// Every report there. One that can't be read hides none of the others.
    pub fn list(&self) -> Shelf {
        let mut shelf = Shelf::default();
        let mut files: Vec<PathBuf> =
            crate::disk::list(&self.folder).into_iter().filter(|p| p.extension().is_some_and(|e| e == REPORT_EXTENSION)).collect();
        files.sort();
        let mut names: BTreeMap<String, (String, PathBuf)> = BTreeMap::new();
        for path in files.into_iter().take(MAX_LIBRARY) {
            let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            match self.name_of(&path) {
                Ok(name) => {
                    // Of two with one name, that where it belongs.
                    let other = match names.get(&name.trim().to_lowercase()) {
                        Some((_, first)) if self.place(&name) == *first => Some(file),
                        Some((_, first)) => Some(first.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                        None => None,
                    };
                    let kept = other.as_ref() != Some(&path.file_name().unwrap_or_default().to_string_lossy().into_owned());
                    shelf.damaged.extend(other.map(|o| (o, format!("another file has the report {name:?} too"))));
                    if kept {
                        names.insert(name.trim().to_lowercase(), (name, path));
                    }
                }
                Err(e) => shelf.damaged.push((file, e.to_string())),
            }
        }
        shelf.reports = names.into_values().collect();
        shelf
    }

    pub fn has(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    fn save_as(&self, file: &ReportFile, replace: bool, full: bool) -> Result<(), CmdError> {
        let there = self.find(&file.report.name);
        if !replace && there.is_some() {
            return Err(CmdError::Params(format!("the library has a report {:?} already", file.report.name)));
        }
        if there.is_none() && full {
            return Err(CmdError::Params(format!("the library keeps at most {MAX_LIBRARY} files: delete one first")));
        }
        create_private_dir_all(&self.folder).map_err(|e| CmdError::Io(format!("{}: {e}", self.folder.display())))?;
        // Not over another report that somebody put there.
        let place = self.place(&file.report.name);
        let beside = |n: usize| place.with_file_name(format!("{n}-{}", place.file_name().unwrap_or_default().to_string_lossy()));
        let free = || std::iter::once(place.clone()).chain((2..=MAX_LIBRARY.saturating_add(2)).map(beside)).find(|p| !crate::disk::is_file(p));
        let to = there.or_else(free).ok_or_else(|| CmdError::Params("the library has no place for the report".into()))?;
        file.save(&to)
    }

    /// Keeps every other window out of the library until what is given back goes: what is looked for
    /// there is still so when it is written. A browser's page has its own.
    fn alone(&self) -> Result<Option<std::fs::File>, CmdError> {
        if cfg!(target_arch = "wasm32") {
            return Ok(None);
        }
        let bad = |e: std::io::Error| CmdError::Io(format!("{}: {e}", self.folder.display()));
        create_private_dir_all(&self.folder).map_err(bad)?;
        let lock = std::fs::File::options().create(true).truncate(false).write(true).open(self.folder.join("library.lock")).map_err(bad)?;
        for _ in 0..100 {
            match lock.try_lock() {
                Ok(()) => return Ok(Some(lock)),
                Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(20)),
                // lean: some network folders have no locks; two windows there may still save over each other.
                Err(std::fs::TryLockError::Error(e)) if e.kind() == std::io::ErrorKind::Unsupported => return Ok(None),
                Err(std::fs::TryLockError::Error(e)) => return Err(bad(e)),
            }
        }
        Err(CmdError::Io("another window is using the report library: try again".into()))
    }

    /// Keeps a report under its name, or with `keep_both` under the first free one after it; over one there
    /// only when `replace`.
    pub fn save(&self, file: &mut ReportFile, replace: bool, keep_both: bool) -> Result<(), CmdError> {
        let _alone = self.alone()?;
        if keep_both {
            file.report.name = self.free_name(&file.report.name);
        }
        let files = crate::disk::list(&self.folder).into_iter().filter(|p| p.extension().is_some_and(|e| e == REPORT_EXTENSION));
        self.save_as(file, replace, files.count() >= MAX_LIBRARY)
    }

    /// `name`, or with the first number after it that no report has.
    fn free_name(&self, name: &str) -> String {
        let base: String = name.chars().take(54).collect();
        let numbered = (2..=MAX_LIBRARY.saturating_add(2)).map(|n| format!("{} {n}", base.trim()));
        std::iter::once(name.to_owned()).chain(numbered).find(|n| !self.has(n)).unwrap_or_else(|| name.to_owned())
    }

    pub fn open(&self, name: &str) -> Result<ReportFile, CmdError> {
        ReportFile::open(&self.found(name)?)
    }

    pub fn delete(&self, name: &str) -> Result<(), CmdError> {
        let _alone = self.alone()?;
        let path = self.found(name)?;
        crate::disk::remove(&path).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))
    }

    /// The new file is written before the old one goes.
    pub fn rename(&self, name: &str, to: &str) -> Result<(), CmdError> {
        let _alone = self.alone()?;
        let from = self.found(name)?;
        let mut file = ReportFile::open(&from)?;
        file.report.name = report_name(to)?;
        let same = self.find(&file.report.name).is_some_and(|there| there == from);
        self.save_as(&file, same, false)?;
        if same { Ok(()) } else { crate::disk::remove(&from).map_err(|e| CmdError::Io(format!("{}: {e}", from.display()))) }
    }
}

const CLASHES: [&str; 2] = ["Replace", "Keep Both"];

fn clash(there: &str) -> Value {
    json!({"type": "string", "enum": CLASHES, "description": format!("what to do when {there} has a report of this name: Replace it, or Keep Both, this one with a number after its name; an error if absent")})
}

fn include() -> Value {
    json!({"type": "boolean", "description": "store the linked pictures that can be read in it; absent, they stay links to where the files are"})
}

fn own() -> Value {
    json!({"type": "string", "description": "one of the plan's own reports, by its name in any case"})
}

fn in_library() -> Value {
    json!({"type": "string", "description": "a report of the library, by its name in any case"})
}

pub(crate) fn save_schema() -> Value {
    object(json!({"report": own(), "clash": clash("the library"), "includeLinks": include()}), &["report"])
}

pub(crate) fn use_schema() -> Value {
    object(json!({"name": in_library(), "clash": clash("the plan")}), &["name"])
}

pub(crate) fn rename_schema() -> Value {
    let new = json!({"type": "string", "description": "its new name: one line of up to 60 characters, that no other report of the library has"});
    object(json!({"name": in_library(), "newName": new}), &["name", "newName"])
}

pub(crate) fn name_schema() -> Value {
    object(json!({"name": in_library()}), &["name"])
}

pub(crate) fn save_file_schema() -> Value {
    let path = json!({"type": "string", "description": format!("the file to write, a .{REPORT_EXTENSION}")});
    object(json!({"report": own(), "path": path, "includeLinks": include()}), &["report", "path"])
}

pub(crate) fn open_file_schema() -> Value {
    let path = json!({"type": "string", "description": format!("a .{REPORT_EXTENSION} file; it is only read, and the plan gets a copy")});
    object(json!({"path": path, "clash": clash("the plan")}), &["path"])
}

pub(crate) fn copy_schema() -> Value {
    let path = json!({"type": "string", "description": "the plan to copy it from, a .projectcraft file; it is only read"});
    let report = json!({"type": "string", "description": "one of that plan's reports, by its name in any case"});
    object(json!({"path": path, "report": report, "clash": clash("this plan")}), &["path", "report"])
}

/// What the last report brought into the plan is called here, and the custom fields it uses that the
/// plan calls something else ([`ReportFile::other_fields`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    pub name: String,
    pub other_fields: Vec<(String, String, String)>,
}

impl Brought {
    /// The warning, a line for each field; empty when there is none.
    pub fn text(&self) -> String {
        let line = |(first, was, now): &(String, String, String)| format!("{first} was called {was:?} where the report was made; here it is {now:?}");
        self.other_fields.iter().map(line).collect::<Vec<_>>().join("\n")
    }
}

impl Session {
    /// The files of the linked pictures that the last report saved, to the library or a file, still
    /// only links to.
    pub fn left_linked(&self) -> &[String] {
        &self.left_linked
    }

    /// The same as a warning; none when there are none.
    pub fn left_linked_text(&self) -> Option<String> {
        let list = self.left_linked.join("\n");
        (!list.is_empty()).then(|| format!("Its linked pictures show only where these files are:\n{list}"))
    }

    pub fn brought(&self) -> Option<&Brought> {
        self.brought.as_ref()
    }

    /// Where the owner's library is; none until the program says.
    pub fn set_library(&mut self, library: Option<Library>) {
        self.library = library;
    }

    pub fn library(&self) -> Option<&Library> {
        self.library.as_ref()
    }

    /// One of the plan's reports to go anywhere: its links are whole paths, or included.
    pub fn report_file(&self, name: &str, include: bool) -> Result<ReportFile, CmdError> {
        let own = &self.project.report(name)?.name;
        let p = if include { Cow::Owned(self.included(Some(own))) } else { Cow::Borrowed(&self.project) };
        let p = self.placed(p, None, usize::MAX);
        crate::pictures::check_links(&p)?;
        ReportFile::of(&p, name)
    }

    /// Puts a copy of `file` in the plan, one undo step.
    fn take_report(&mut self, spec: &CommandSpec, mut file: ReportFile, clash: Option<&str>) -> Result<(), CmdError> {
        let mut name = String::new();
        let other_fields = file.other_fields(&self.project);
        self.report_step(spec, |p| {
            let at = p.report_at(&file.report.name).ok();
            match (at, clash) {
                (Some(at), Some("Replace")) => _ = p.reports.remove(at),
                (Some(_), Some(_)) => file.report.name = p.free_report_name(&file.report.name),
                _ => {}
            }
            file.report.name.clone_into(&mut name);
            p.drop_unused_pictures();
            file.put(p)?;
            // In the place of the one it replaces.
            if let Some(at) = at.filter(|_| clash == Some("Replace"))
                && let Some(new) = p.reports.pop()
            {
                p.reports.insert(at.min(p.reports.len()), new);
            }
            Ok(())
        })?;
        self.brought = Some(Brought { name, other_fields });
        Ok(())
    }

    pub(crate) fn library_command(&mut self, spec: &CommandSpec, params: &Value) -> Result<(), CmdError> {
        let library = || self.library.clone().ok_or_else(|| CmdError::Params("there is no report library here".into()));
        let include = params.get("includeLinks").and_then(Value::as_bool).unwrap_or(false);
        let clash = opt_str_param(params, "clash");
        match spec.id {
            "library.save" => {
                let (library, mut file) = (library()?, self.report_file(str_param(params, "report")?, include)?);
                library.save(&mut file, clash == Some("Replace"), clash == Some("Keep Both"))?;
                self.left_linked = file.links().map(str::to_owned).collect();
                Ok(())
            }
            "library.rename" => library()?.rename(str_param(params, "name")?, str_param(params, "newName")?),
            "library.delete" => library()?.delete(str_param(params, "name")?),
            "library.use" => {
                let file = library()?.open(str_param(params, "name")?)?;
                self.take_report(spec, file, clash)
            }
            "report.saveFile" => {
                let path = Path::new(str_param(params, "path")?);
                if path.extension().is_none_or(|e| e != REPORT_EXTENSION) {
                    return Err(CmdError::Params(format!("a report is saved as a .{REPORT_EXTENSION} file")));
                }
                let file = self.report_file(str_param(params, "report")?, include)?;
                file.save(path)?;
                self.left_linked = file.links().map(str::to_owned).collect();
                Ok(())
            }
            "report.openFile" => {
                let file = ReportFile::open(Path::new(str_param(params, "path")?))?;
                self.take_report(spec, file, clash)
            }
            _ => {
                let other = Session::open(Path::new(str_param(params, "path")?))?;
                self.take_report(spec, other.report_file(str_param(params, "report")?, false)?, clash)
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used)] // the setup its tests share
mod tests {
    use super::*;
    use crate::Session;
    use serde_json::json;

    fn plan() -> Session {
        let mut s = crate::sample();
        s.run("report.create", &json!({"name": "Weekly", "template": "Table"})).unwrap();
        s.run("report.addObjects", &json!({"report": "Weekly", "objects": [{"type": "Chart", "by": "Tasks", "fields": ["Number1"]}]})).unwrap();
        let id = s.project.add_picture(crate::pictures::tests::PNG).unwrap();
        s.run("report.addObjects", &json!({"report": "Weekly", "objects": [{"type": "Picture", "picture": id}]})).unwrap();
        s
    }

    #[test]
    fn a_report_goes_to_another_plan_by_its_file() {
        let s = plan();
        let file = ReportFile::of(&s.project, "weekly").unwrap();
        let again = ReportFile::read(&serde_json::to_vec(&file).unwrap()).unwrap();
        assert_eq!(again, file);
        let mut other = crate::sample().project;
        again.put(&mut other).unwrap();
        assert_eq!((&other.reports, &other.pictures), (&s.project.reports, &s.project.pictures));
        assert!(again.put(&mut other).is_err(), "the name is taken");
        assert!(file.other_fields(&other).is_empty());
        other.set_field_name(FieldTable::Task, CustomField::from_name("Number1").unwrap(), "Risk").unwrap();
        assert_eq!(file.other_fields(&other), [("Number1".into(), "Number1".into(), "Risk".into())]);
    }

    #[test]
    fn a_hostile_report_is_refused() {
        let whole = serde_json::to_value(ReportFile::of(&plan().project, "Weekly").unwrap()).unwrap();
        for (at, with) in [
            ("/report_version", json!(2)),
            ("/report_version", json!("1")),
            ("/report/name", json!("")),
            ("/report/objects/0/width", json!(-5)),
            ("/pictures", json!([])),
            ("/pictures/0/bytes", json!("AAAA")),
        ] {
            let mut v = whole.clone();
            *v.pointer_mut(at).unwrap() = with;
            assert!(ReportFile::read(v.to_string().as_bytes()).is_err(), "{at}");
        }
        let mut v = whole.clone();
        v["report"]["objects"][2]["link"] = json!("private/plan.png");
        v["report"]["objects"][2].as_object_mut().unwrap().remove("picture");
        assert!(ReportFile::read(v.to_string().as_bytes()).unwrap_err().to_string().contains("in full"));
        // A picture nothing shows isn't brought in.
        v["report"]["objects"] = json!([]);
        let mut p = crate::sample().project;
        ReportFile::read(v.to_string().as_bytes()).unwrap().put(&mut p).unwrap();
        assert!(p.reports.len() == 1 && p.pictures.is_empty());
        let many = |n: usize| {
            (0..n)
                .map(|i| json!({"id": i + 1, "x": 0, "y": 0, "width": 10, "height": 10, "type": "Picture", "picture": format!("p{i}")}))
                .collect::<Vec<_>>()
        };
        v["report"]["objects"] = json!(many(501));
        assert!(ReportFile::read(v.to_string().as_bytes()).unwrap_err().to_string().contains("at most 500"));
        assert!(ReportFile::read(b"").is_err() && ReportFile::read(b"[1]").is_err());
    }

    /// Windows that save at the same moment: one gets the name, and Keep Both loses nobody's.
    #[test]
    fn windows_that_save_at_once_lose_nothing() {
        let dir = std::env::temp_dir().join(format!("projectcraft-library-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = ReportFile::of(&plan().project, "Weekly").unwrap();
        let save = |both: bool| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let (mut file, folder) = (file.clone(), dir.clone());
                    // One that waited too long says so, and is tried again as its owner would.
                    std::thread::spawn(move || {
                        loop {
                            match Library::new(folder.clone()).save(&mut file, false, both) {
                                Err(e) if e.to_string().contains("try again") => {}
                                Err(e) if both => panic!("{e}"),
                                done => return done.is_ok(),
                            }
                        }
                    })
                })
                .collect();
            threads.into_iter().map(|t| t.join().unwrap()).filter(|ok| *ok).count()
        };
        assert_eq!((save(false), Library::new(dir.clone()).list().reports.len()), (1, 1));
        assert_eq!((save(true), Library::new(dir.clone()).list().reports.len()), (8, 9));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_library_keeps_renames_and_deletes() {
        let dir = std::env::temp_dir().join(format!("projectcraft-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let shelf = Library::new(dir.join("reports"));
        assert_eq!(shelf.list(), Shelf::default());
        let mut file = ReportFile::of(&plan().project, "Weekly").unwrap();
        shelf.save(&mut file, false, false).unwrap();
        file.report.name = "WEEKLY".into();
        assert!(shelf.save(&mut file, false, false).is_err() && shelf.has(" weekly"));
        shelf.save(&mut file, true, false).unwrap();
        file.report.name = "../a: b".into();
        shelf.save(&mut file, false, false).unwrap();
        let names = |s: &Library| s.list().reports.into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names(&shelf), ["../a: b", "WEEKLY"]);
        assert!(shelf.rename("weekly", "../A: b").is_err() && names(&shelf).len() == 2, "taken");
        shelf.rename("weekly", "Weekly").unwrap();
        shelf.rename("../a: b", "Monthly").unwrap();
        std::fs::write(dir.join("reports").join(format!("bad.{REPORT_EXTENSION}")), "{").unwrap();
        assert_eq!((names(&shelf), shelf.list().damaged.len()), (vec!["Monthly".to_owned(), "Weekly".to_owned()], 1));
        #[cfg(unix)]
        for (_, path) in shelf.list().reports {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
        shelf.delete("Monthly").unwrap();
        assert!(shelf.delete("Monthly").is_err() && names(&shelf) == ["Weekly"]);
        // One put there by hand, and a copy of one there.
        let by_hand = |n: &str| dir.join("reports").join(format!("{n}.{REPORT_EXTENSION}"));
        file.report.name = "Theirs".into();
        file.save(&by_hand("0")).unwrap();
        std::fs::copy(shelf.place("Weekly"), by_hand("copy")).unwrap();
        assert_eq!((names(&shelf), shelf.list().damaged.len()), (vec!["Theirs".to_owned(), "Weekly".to_owned()], 2));
        assert!(shelf.save(&mut file, false, false).is_err() && shelf.open("weekly").is_ok());
        shelf.rename("theirs", "Ours").unwrap();
        shelf.delete("Weekly").unwrap();
        assert_eq!(names(&shelf), ["Ours", "Weekly"], "the copy, now that it is the only one");
        // Another report where one of this name goes: neither is taken for the other, nor saved over.
        let ours = shelf.open("Ours").unwrap();
        std::fs::rename(shelf.place("Ours"), shelf.place("Daily")).unwrap();
        assert!(shelf.open("Daily").is_err() && shelf.delete("Daily").is_err() && shelf.open("Ours").is_ok());
        file.report.name = "Daily".into();
        shelf.save(&mut file, false, false).unwrap();
        assert_eq!((names(&shelf), shelf.open("Ours").unwrap()), (vec!["Daily".to_owned(), "Ours".to_owned(), "Weekly".to_owned()], ours));
        shelf.delete("Daily").unwrap();
        // A damaged file where a good one of that name would go, which is listed from elsewhere: the good one is used.
        std::fs::write(shelf.place("Ours"), "{").unwrap();
        assert!(shelf.open("Ours").is_ok());
        file.report.name = "Extra".into();
        file.save(&by_hand("extra")).unwrap();
        std::fs::write(shelf.place("Extra"), "{").unwrap();
        shelf.delete("Extra").unwrap();
        assert!(!by_hand("extra").exists() && shelf.place("Extra").exists());
        shelf.delete("Extra").unwrap();
        std::fs::remove_file(shelf.place("Ours")).unwrap();
        // A picture the plan lost would leave a file that doesn't open: the good one stays.
        file.report.name = "Ours".into();
        file.pictures.clear();
        assert!(shelf.save(&mut file, true, false).is_err() && shelf.open("Ours").is_ok());
        for n in 0..MAX_LIBRARY {
            std::fs::write(by_hand(&format!("z{n}")), "{").unwrap();
        }
        file.pictures = ReportFile::of(&plan().project, "Weekly").unwrap().pictures;
        file.report.name = "One more".into();
        assert!(shelf.save(&mut file, false, false).is_err());
        shelf.rename("Ours", "Still ours").unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_report_is_used_copied_and_shared() {
        let dir = std::env::temp_dir().join(format!("projectcraft-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/site.png"), crate::pictures::tests::PNG).unwrap();
        let (mut a, mut b) = (plan(), crate::sample());
        a.set_folder(Some(&dir.join("a")));
        a.run("report.addObjects", &json!({"report": "Weekly", "objects": [{"type": "Picture", "link": "site.png"}]})).unwrap();
        for s in [&mut a, &mut b] {
            assert!(s.run("library.delete", &json!({"name": "Weekly"})).is_err(), "no library");
            s.set_library(Some(Library::new(dir.join("library"))));
        }
        a.run("library.save", &json!({"report": "Weekly"})).unwrap();
        assert!(a.run("library.save", &json!({"report": "Weekly"})).is_err());
        a.run("library.save", &json!({"report": "Weekly", "clash": "Keep Both", "includeLinks": true})).unwrap();
        let link = |s: &Session, name: &str| {
            s.project
                .report(name)
                .unwrap()
                .objects
                .iter()
                .filter_map(|o| if let ObjectKind::Picture(q) = &o.kind { q.link.clone() } else { None })
                .next()
        };
        b.run("library.use", &json!({"name": "weekly"})).unwrap();
        b.run("library.use", &json!({"name": "Weekly 2"})).unwrap();
        assert!(link(&b, "Weekly").is_some_and(|l| Path::new(&l).is_absolute() && l.ends_with("site.png")) && link(&b, "Weekly 2").is_none());
        assert_eq!(b.links_to_allow().len(), 1, "another plan's folder: asked about");
        // Its own from now on; replaced where it is, or beside it.
        b.run("report.deleteObjects", &json!({"report": "Weekly", "objects": [1]})).unwrap();
        let mine = b.project.clone();
        assert!(b.run("library.use", &json!({"name": "Weekly"})).is_err() && b.project == mine);
        b.run("library.use", &json!({"name": "Weekly", "clash": "Replace"})).unwrap();
        assert!(b.project.reports[0].name == "Weekly" && b.project.reports[0].objects.len() == 4 && b.project.reports.len() == 2);
        b.run("edit.undo", &json!({})).unwrap();
        assert_eq!(b.project, mine);
        assert_eq!(b.effect("edit.redo", &json!({})), Some(crate::Effect::Destructive), "it replaces again");
        let (file, from) = (dir.join(format!("w.{REPORT_EXTENSION}")).display().to_string(), dir.join("a/a.projectcraft"));
        a.run("report.saveFile", &json!({"report": "Weekly", "path": file})).unwrap();
        assert!(a.run("report.saveFile", &json!({"report": "Weekly", "path": "w.txt"})).is_err());
        b.run("report.openFile", &json!({"path": file, "clash": "Keep Both"})).unwrap();
        b.run("edit.undo", &json!({})).unwrap();
        assert_eq!(b.effect("edit.redo", &json!({})), Some(crate::Effect::Edit), "beside it, nothing goes");
        b.run("edit.redo", &json!({})).unwrap();
        for id in ["library.use", "report.openFile", "report.copyFrom"] {
            let effect = |clash: &str| b.effect(id, &json!({"clash": clash}));
            assert_eq!((effect("Replace"), effect("Keep Both")), (Some(crate::Effect::Destructive), Some(crate::Effect::Edit)), "{id}");
        }
        a.save_to(&from).unwrap();
        let held = std::fs::read(&from).unwrap();
        b.run("report.copyFrom", &json!({"path": from.display().to_string(), "report": "weekly", "clash": "Keep Both"})).unwrap();
        let names: Vec<&str> = b.project.reports.iter().map(|r| r.name.as_str()).collect();
        assert_eq!((names, std::fs::read(&from).unwrap()), (vec!["Weekly", "Weekly 2", "Weekly 3", "Weekly 4"], held));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
