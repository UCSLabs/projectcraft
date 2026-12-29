//! Importing other programs' files (`file.import`): always into a new session, never into the
//! open project, with the import report kept beside it ([`Session::import_report`]).

use std::io;
use std::path::Path;

use serde_json::Value;

use crate::interchange::{self, Format, MAX_IMPORT_BYTES, Outcome, OwnPart, Report, ReportLine};
use crate::{CmdError, Session};

/// The name of the file at `path`.
pub(crate) fn own_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Session {
    /// A new session holding `bytes` imported as `format`, scheduled by ProjectCraft, with its report.
    pub fn import(format: Format, bytes: &[u8]) -> Result<Session, CmdError> {
        let i = interchange::import(format, bytes).map_err(|e| CmdError::Io(format!("couldn't import the {}: {e}", format.name())))?;
        // Checked as a `.projectcraft` file is, so nothing an import makes is new to the scheduler.
        let mut project = i.project;
        crate::file::validate(&mut project)?;
        let mut s = Session::new(project);
        s.import_report = Some(i.report);
        Ok(s)
    }

    /// Imports the file at `path` into a new session. Without a `format`, the file's content
    /// says which, else its name: `.xml` is Microsoft Project XML (so its own errors show), `.csv`
    /// is CSV, `.mpp` a Microsoft Project file. A CSV has no project name: the file's is used.
    pub fn import_file(path: &Path, format: Option<Format>) -> Result<Session, CmdError> {
        let io = |e: io::Error| CmdError::Io(format!("{}: {e}", path.display()));
        let bytes = crate::disk::read(path, MAX_IMPORT_BYTES as u64).map_err(io)?;
        let by_name = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
            Some("xml") => Some(Format::Mspdi),
            Some("csv") => Some(Format::Csv),
            Some("txt") => Some(Format::Txt),
            // A template is a Microsoft Project file by another name.
            Some("mpp" | "mpt") => Some(Format::Mpp),
            Some("xlsx" | "xlsm") => Some(Format::Xlsx),
            _ => None,
        };
        let format = format.or_else(|| interchange::detect(&bytes)).or(by_name).ok_or_else(|| {
            CmdError::Io(format!(
                "{}: not a file ProjectCraft can import (it imports Microsoft Project files and XML, Excel workbooks, CSV and text)",
                path.display()
            ))
        })?;
        // A plan ProjectCraft kept as XML is read whole, unless another program changed the file since.
        let changed = match interchange::own_part(&bytes) {
            OwnPart::Kept(json) if format == Format::Mspdi && bytes.len() <= MAX_IMPORT_BYTES => match Session::load_json(json) {
                Ok(mut s) => {
                    s.read_mark = Some(crate::file::mark(&bytes));
                    return Ok(s);
                }
                Err(e) => Some(format!("it couldn't be read ({e}), so the plan is what the XML says")),
            },
            OwnPart::Changed if format == Format::Mspdi => {
                Some("another program changed the file since ProjectCraft saved it, so the plan is what the XML says now".to_owned())
            }
            _ => None,
        };
        let mut s = Session::import(format, &bytes).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))?;
        if let (Some(why), Some(report)) = (changed, &mut s.import_report) {
            report.lines.insert(
                0,
                ReportLine { outcome: Outcome::Dropped, feature: "What only ProjectCraft holds".into(), place: "the project".into(), why },
            );
        }
        if let Some(report) = s.import_report.as_mut().filter(|_| format == Format::Mpp) {
            // Whether it has any isn't known: that part of the file isn't read.
            let why = "any reports of the file's own aren't read; make them again on the Report tab";
            report.lines.push(ReportLine {
                outcome: Outcome::Dropped,
                feature: "Custom reports".into(),
                place: "the project".into(),
                why: why.into(),
            });
        }
        if matches!(format, Format::Csv | Format::Txt | Format::Xlsx)
            && let Some(stem) = path
                .file_stem()
                .map(|n| n.to_string_lossy().chars().filter(|c| !c.is_control()).collect::<String>().trim().to_owned())
                .filter(|n| !n.is_empty())
        {
            s.project.name = stem;
        }
        Ok(s)
    }

    /// Opens the file at `path`, a project or one to import, whichever it is.
    pub fn open_any(path: &Path) -> Result<Session, CmdError> {
        let own = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(crate::file::EXTENSION));
        if own { Session::open(path) } else { Session::import_file(path, None) }
    }

    /// `project.takeResources`: one undo step; the pool's file is only read.
    pub(crate) fn take_resources_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let pool = Session::open_any(Path::new(crate::str_param(params, "path")?))?.project;
        let plan_wins = params.get("planWins").and_then(Value::as_bool).unwrap_or(false);
        self.apply("project.takeResources", |p| {
            p.take_resources(&pool, plan_wins)?;
            // Held to what a file is, or the plan saved with it wouldn't open.
            crate::file::validate(p)
        })
    }

    /// `project.importField`: one undo step; the other plan is only read.
    pub(crate) fn import_field_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let other = Session::open_any(Path::new(crate::str_param(params, "path")?))?.project;
        let table = crate::table_param(params)?;
        let theirs = other.field_named(table, crate::str_param(params, "from")?)?;
        let replace = params.get("replace").and_then(Value::as_bool).unwrap_or(false);
        self.apply("project.importField", |p| {
            let field = params.get("field").and_then(Value::as_str).map_or(Ok(theirs), |f| p.field_named(table, f))?;
            // A listed date from outside the limits comes only if it is listed here already.
            let listed = |p: &crate::model::Project, f| p.fields(table).get(&f).map(|s| s.lookup.values.clone()).unwrap_or_default();
            let held = listed(p, field);
            for new in listed(&other, theirs) {
                if let crate::model::FieldValue::Date(d) = new.value
                    && !held.iter().any(|h| h.value == new.value)
                {
                    crate::in_limits(d)?;
                }
            }
            Ok(p.import_field(table, field, (&other, theirs), replace)?)
        })
    }

    /// `project.countPlan`: the work the plan at `path` gives this one's resources, one undo step.
    pub(crate) fn count_plan_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let path = Path::new(crate::str_param(params, "path")?);
        let other = Session::open_any(path)?;
        let usage = other.usage().map_err(|e| CmdError::Params(e.to_string()))?;
        let s = other.schedule.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.apply("project.countPlan", |p| Ok(p.count_plan(&name, &other.project, s, usage)?))
    }

    /// How the tasks here of the plan at `path` are there now ([`Project::external_changes`]).
    pub fn external_changes(&mut self, path: &Path) -> Result<Vec<crate::model::ExternalChange>, CmdError> {
        let other = Session::open_any(path)?;
        self.found(path);
        let s = other.schedule.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
        Ok(self.project.external_changes(&own_name(path), &other.project, s)?)
    }

    /// `task.linkExternal`, `project.updateExternal` and `project.showFollowers`, one undo step; the other plan is only read.
    pub(crate) fn external_command(&mut self, id: &str, params: &Value) -> Result<(), CmdError> {
        let path = Path::new(crate::str_param(params, "path")?);
        let other = Session::open_any(path)?;
        let s = other.schedule.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
        let name = own_name(path);
        let here = self.schedule.clone();
        self.found(path);
        let drop = params.get("dropChanges").and_then(Value::as_bool).unwrap_or(false);
        if id == "project.updateExternal" && !drop && self.project.inserted_plan(&name).is_some_and(|(_, held)| held.is_some()) {
            return Err(CmdError::Params(format!("{name} was changed here and not saved to its file: save it there, or say to drop the changes")));
        }
        self.apply_to(id, None, |p| {
            if id == "project.showFollowers" {
                let here = here.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
                return Ok(p.show_followers((crate::str_param(params, "name")?, here), &name, (&other.project, s))?);
            }
            if id == "project.insertProject" {
                let before = match params.get("before") {
                    None => None,
                    Some(b) => {
                        let n = b.as_u64().and_then(|n| u32::try_from(n).ok());
                        Some(crate::model::TaskId(n.ok_or_else(|| CmdError::Params("before is a Unique ID".into()))?))
                    }
                };
                p.insert_project(&name, (&other.project, s), before)?;
                // Inside another inserted plan, or too much for a file.
                return match p.bad_external().is_empty() {
                    true => Ok(()),
                    false => Err(CmdError::Params("a project can't go inside an inserted one".into())),
                };
            }
            if id == "project.updateExternal" {
                return Ok(p.update_external(&name, &other.project, s)?);
            }
            let theirs = params.get("predecessor").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
            let theirs = crate::model::TaskId(theirs.ok_or_else(|| CmdError::Params("predecessor is a Unique ID".into()))?);
            use crate::model::LinkKind;
            let kind = match params.get("type").and_then(Value::as_str) {
                Some("SS") => LinkKind::SS,
                Some("FF") => LinkKind::FF,
                Some("SF") => LinkKind::SF,
                _ => LinkKind::FS,
            };
            let (lag, unit) = match params.get("lag").and_then(Value::as_str).map(str::trim).filter(|l| !l.is_empty()) {
                Some(l) => crate::model::parse_lag(l, &p.options)?,
                None => (0, crate::model::DurationUnit::Days),
            };
            Ok(p.link_external(&name, (&other.project, s), theirs, crate::id_param(params)?, (kind, lag, unit))?)
        })
    }

    /// `file.compare`: how the open plan differs from the one at `path`.
    pub(crate) fn compare_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let old = Session::open_any(Path::new(crate::str_param(params, "path")?))?;
        self.comparison = Some(self.differences_from(&old));
        Ok(())
    }

    /// How this plan differs from `old`, an earlier version of it.
    pub fn differences_from(&self, old: &Session) -> Vec<crate::model::Difference> {
        crate::model::compare((&old.project, old.schedule.as_ref().ok()), (&self.project, self.schedule.as_ref().ok()))
    }

    /// What the last `file.compare` found.
    pub fn comparison(&self) -> Option<&[crate::model::Difference]> {
        self.comparison.as_deref()
    }

    /// The report of the import that made this session's project, if one did.
    pub fn import_report(&self) -> Option<&Report> {
        self.import_report.as_ref()
    }

    /// The [`crate::file_mark`] of the XML file the plan was read whole from.
    pub fn read_mark(&self) -> Option<u64> {
        self.read_mark
    }

    /// `file.import`: the session becomes the imported file's, a new project with no undo history;
    /// on any error it stays exactly as it was.
    pub(crate) fn import_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let code = crate::str_param(params, "format")?;
        let format =
            Format::from_code(code).ok_or_else(|| CmdError::Params(format!("unknown format `{}`", code.chars().take(20).collect::<String>())))?;
        let path = crate::str_param(params, "path")?;
        let new = Session::import_file(Path::new(path), Some(format))?;
        // The owner's library is theirs, whichever plan is open; and so are the locks.
        let (library, locks) = (self.library.take(), self.locks.take());
        *self = new;
        (self.library, self.locks) = (library, locks);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model;

    const FILE: &str = "<Project xmlns=\"http://schemas.microsoft.com/project\"><Title>Shed</Title><StartDate>2026-11-02T08:00:00</StartDate><Tasks>\
        <Task><UID>0</UID><Name>Shed</Name><OutlineLevel>0</OutlineLevel></Task>\
        <Task><UID>1</UID><ID>1</ID><Name>Base</Name><OutlineLevel>1</OutlineLevel><Duration>PT24H0M0S</Duration></Task>\
        <Task><UID>2</UID><ID>2</ID><Name>Dig</Name><OutlineLevel>2</OutlineLevel><Duration>PT16H0M0S</Duration></Task>\
        <Task><UID>3</UID><ID>3</ID><Name>Pour</Name><OutlineLevel>2</OutlineLevel><Duration>PT8H0M0S</Duration>\
        <PredecessorLink><PredecessorUID>2</PredecessorUID></PredecessorLink></Task>\
        </Tasks></Project>";

    fn tmp(name: &str, text: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("projectcraft-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn an_imported_file_is_scheduled_by_projectcraft() {
        let s = Session::import(Format::Mspdi, FILE.as_bytes()).unwrap();
        assert_eq!(s.project.name, "Shed");
        let sched = s.schedule.as_ref().unwrap();
        // Pour follows Dig by its link; the summary rolls both up.
        let dates = |uid| sched.tasks.get(&model::TaskId(uid)).map(|d| (d.start.to_string(), d.finish.to_string())).unwrap();
        assert_eq!(dates(2), ("2026-11-02".into(), "2026-11-03".into()));
        assert_eq!(dates(3), ("2026-11-04".into(), "2026-11-04".into()));
        assert_eq!(dates(1), ("2026-11-02".into(), "2026-11-04".into()));
        assert_eq!(s.project.task(model::TaskId(1)).unwrap().duration, 24 * 60, "the summary's duration is rolled up");
        let r = s.import_report().unwrap();
        assert_eq!(r.tasks, 3);
        assert!(r.lines.iter().any(|l| l.feature == "Project summary task"));
        assert!(!r.lines.iter().any(|l| l.feature.starts_with("Links")), "the link is imported");
        assert!(!s.can_undo());
    }

    #[test]
    fn file_import_replaces_the_session_and_leaves_it_on_error() {
        let xml = tmp("shed.xml", FILE);
        let mut s = crate::sample();
        s.run("task.add", &json!({"name": "Mine"})).unwrap();
        let before = s.project.clone();
        for bad in
            [json!({"format": "mspdi", "path": "/no/such/file.xml"}), json!({"format": "csv", "path": xml.to_str().unwrap()}), json!({"path": "x"})]
        {
            assert!(s.run("file.import", &bad).is_err(), "{bad}");
            assert_eq!(s.project, before);
            assert!(s.can_undo());
        }
        let junk = tmp("junk.xml", "<!DOCTYPE x [<!ENTITY a \"b\">]><Project/>");
        let e = s.run("file.import", &json!({"format": "mspdi", "path": junk.to_str().unwrap()})).unwrap_err();
        assert!(e.to_string().contains("document type definition"), "{e}");
        assert_eq!(s.project, before);
        s.set_library(Some(crate::library::Library::new(std::env::temp_dir().join("projectcraft-no-library"))));
        s.run("file.import", &json!({"format": "mspdi", "path": xml.to_str().unwrap()})).unwrap();
        assert!(s.library().is_some(), "the owner's, whichever plan is open");
        assert_eq!(s.project.name, "Shed");
        assert!(!s.can_undo(), "an import is a new project, not an edit of the old one");
        assert!(s.import_report().is_some());
    }

    #[test]
    fn a_field_is_imported_from_another_plan() {
        let mut there = crate::sample();
        let mut set = |id: &str, v: Value| there.run(id, &v).unwrap();
        set("project.setFieldName", json!({"field": "Number1", "name": "Rate"}));
        set("project.setFieldFormula", json!({"field": "Number2", "formula": "[Rate] * 2"}));
        set("project.setFieldName", json!({"field": "Number2", "name": "Twice"}));
        set("project.setFieldList", json!({"field": "Text1", "values": [{"value": "North"}], "onlyListed": true}));
        set("task.setField", json!({"ids": [2], "field": "Text1", "value": "North"}));
        let path = tmp("fields.projectcraft", &there.save_json().unwrap());
        let held = std::fs::read(&path).unwrap();
        let mut s = crate::sample();
        let ask = |v: Value| {
            let mut v = v;
            v["path"] = json!(path.display().to_string());
            v
        };
        let before = s.project.clone();
        for (v, why) in [
            (json!({"from": "Twice"}), "Rate"),
            (json!({"from": "Text1", "field": "Number5"}), "different kinds"),
            (json!({"from": "Text9"}), "isn't set up"),
            (json!({"from": "Nobody"}), "no custom field"),
        ] {
            let e = s.run("project.importField", &ask(v)).unwrap_err().to_string();
            assert!(e.contains(why), "{e}");
        }
        assert_eq!(s.project, before);
        s.run("project.importField", &ask(json!({"from": "Rate"}))).unwrap();
        s.run("project.importField", &ask(json!({"from": "Twice"}))).unwrap();
        let f = |n: &str| model::CustomField::from_name(n).unwrap();
        let setup = |p: &model::Project, n: &str| p.fields(model::FieldTable::Task).get(&f(n)).cloned();
        assert_eq!(setup(&s.project, "Number2"), setup(&there.project, "Number2"));
        // One with values is replaced when told to, and keeps them.
        s.run("task.setField", &json!({"ids": [3], "field": "Text1", "value": "South"})).unwrap();
        let v = ask(json!({"from": "Text1"}));
        assert!(s.run("project.importField", &v).unwrap_err().to_string().contains("in use"));
        let v = ask(json!({"from": "Text1", "replace": true}));
        assert_eq!(s.effect("project.importField", &v), Some(crate::Effect::Destructive));
        s.run("project.importField", &v).unwrap();
        assert_eq!(setup(&s.project, "Text1"), setup(&there.project, "Text1"));
        let values = |id: u32| s.project.task(model::TaskId(id)).unwrap().details.custom.get(&f("Text1")).map(|v| s.project.field_text(v));
        assert_eq!((values(2), values(3).as_deref()), (None, Some("South")), "no values come, and those here stay");
        assert_eq!(std::fs::read(&path).unwrap(), held);
        // Done again it replaces again; one that replaced nothing doesn't.
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.effect("edit.redo", &json!({})), Some(crate::Effect::Destructive));
        let mut fresh = crate::sample();
        fresh.run("project.importField", &ask(json!({"from": "Rate"}))).unwrap();
        fresh.run("edit.undo", &json!({})).unwrap();
        assert_eq!(fresh.effect("edit.redo", &json!({})), Some(crate::Effect::Edit));
    }

    /// A name its formula reads may be a field's own name here.
    #[test]
    fn an_imported_formula_reads_what_it_read_there() {
        let mut there = crate::sample();
        there.run("project.setFieldFormula", &json!({"field": "Number2", "formula": "[Duration]"})).unwrap();
        let path = tmp("reads.projectcraft", &there.save_json().unwrap());
        let ask = json!({"path": path.display().to_string(), "from": "Number2"});
        let mut s = crate::sample();
        s.run("project.setFieldName", &json!({"field": "Number1", "name": "Duration"})).unwrap();
        s.run("task.setField", &json!({"ids": [2], "field": "Number1", "value": 7})).unwrap();
        s.run("project.importField", &ask).unwrap();
        let shown = |s: &Session| {
            let csv = s.export(Format::Csv).unwrap();
            csv.lines().nth(2).unwrap().trim_end().rsplit(',').next().unwrap().to_owned()
        };
        s.run("view.setColumns", &json!({"columns": ["Number2"]})).unwrap();
        let minutes = "1440";
        assert_eq!(shown(&s), minutes, "three days");
        // Nor does a name given or taken away later change it, nor a trip through a file.
        s.run("project.setFieldName", &json!({"field": "Number1", "name": ""})).unwrap();
        assert_eq!(shown(&s), minutes);
        s.run("project.setFieldName", &json!({"field": "Number1", "name": "Duration"})).unwrap();
        assert_eq!(shown(&s), minutes);
        let back = Session::import(Format::Mspdi, s.export(Format::Mspdi).unwrap().as_bytes()).unwrap();
        let field = crate::model::CustomField::from_name("Number2").unwrap();
        assert_eq!(back.project.formula(field), Some("[Duration]"));
        let mut back = back;
        back.run("view.setColumns", &json!({"columns": ["Number2"]})).unwrap();
        assert_eq!(shown(&back), minutes);
        // One a file has by the name a field was given is that field of its own plan's.
        let mut there = crate::sample();
        there.run("project.setFieldName", &json!({"field": "Number1", "name": "Rate"})).unwrap();
        there.run("project.setFieldFormula", &json!({"field": "Number2", "formula": "[Rate]"})).unwrap();
        let file = there.save_json().unwrap();
        assert!(file.contains("[Number1]"));
        let path = tmp("by-name.projectcraft", &file.replace("[Number1]", "[Rate]"));
        let mut s = crate::sample();
        s.run("project.setFieldName", &json!({"field": "Number3", "name": "Rate"})).unwrap();
        let ask = json!({"path": path.display().to_string(), "from": "Number2"});
        assert!(s.run("project.importField", &ask).unwrap_err().to_string().contains("isn't set up the same here"));
        // One no field there has is refused, whatever has that name here.
        let path = tmp("by-no-name.projectcraft", &file.replace("[Number1]", "[Nobody]"));
        s.run("project.setFieldName", &json!({"field": "Number4", "name": "Nobody"})).unwrap();
        let ask = json!({"path": path.display().to_string(), "from": "Number2"});
        assert!(s.run("project.importField", &ask).unwrap_err().to_string().contains("a field there isn't: [Nobody]"));
    }

    #[test]
    fn an_imported_list_brings_no_date_outside_the_limits() {
        use crate::model::{CustomField, FieldTable, FieldValue, Lookup, LookupValue};
        let field = CustomField::from_name("Date1").unwrap();
        let value = FieldValue::Date("1983-12-31".parse().unwrap());
        let list = Lookup { values: vec![LookupValue { value, description: String::new(), level: 1 }], ..Default::default() };
        let mut there = crate::sample();
        there.project.set_lookup(FieldTable::Task, field, list.clone()).unwrap();
        let path = tmp("old-dates.projectcraft", &there.save_json().unwrap());
        let ask = json!({"path": path.display().to_string(), "from": "Date1", "replace": true});
        let mut s = crate::sample();
        let before = s.project.clone();
        let e = s.run("project.importField", &ask).unwrap_err().to_string();
        assert!(e.contains("dates run from"), "{e}");
        assert_eq!(s.project, before);
        s.project.set_lookup(FieldTable::Task, field, list).unwrap();
        s.run("project.importField", &ask).unwrap();
    }

    #[test]
    fn a_csv_imports_by_its_name_and_is_named_after_the_file() {
        let csv = tmp("Loft conversion.csv", "\u{feff}Task Name;Duration;Predecessors\r\nPlans;5;\r\nBuild;10;1\r\n");
        let s = Session::import_file(&csv, None).unwrap();
        assert_eq!(s.project.name, "Loft conversion");
        assert_eq!(s.import_report().unwrap().format, Format::Csv);
        let sched = s.schedule.as_ref().unwrap();
        assert_eq!(sched.tasks.get(&model::TaskId(2)).map(|d| d.start.to_string()), Some("1970-01-08".into()), "after Plans' 5 days");
        let mut s = crate::sample();
        s.run("file.import", &json!({"format": "csv", "path": csv.to_str().unwrap()})).unwrap();
        assert_eq!(s.project.tasks.len(), 2);
        // A CSV without a Task Name column says so, and the open project stays.
        let bad = tmp("bad.csv", "Name of task,Duration\nA,1\n");
        let before = s.project.clone();
        let e = s.run("file.import", &json!({"format": "csv", "path": bad.to_str().unwrap()})).unwrap_err();
        assert!(e.to_string().contains("Task Name"), "{e}");
        assert_eq!(s.project, before);
    }

    #[test]
    fn import_file_detects_mspdi_and_refuses_other_files() {
        let xml = tmp("shed-no-ext", FILE);
        assert_eq!(Session::import_file(&xml, None).unwrap().project.tasks.len(), 3);
        let other = tmp("notes.doc", "hello");
        assert!(Session::import_file(&other, None).err().unwrap().to_string().contains("not a file ProjectCraft can import"));
        // A .xml that isn't MSPDI says why.
        let html = tmp("page.xml", "<html/>");
        assert!(Session::import_file(&html, None).err().unwrap().to_string().contains("root element is `html`"));
    }
}
