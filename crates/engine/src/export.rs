//! Exporting the open project to other programs' files (`file.export`): a copy, written
//! atomically, that never changes the project, never takes an undo step, and is never written
//! over a `.projectcraft` file (so never over the open project's own). Each export, and the
//! export check (`file.exportCheck`, which writes nothing), leaves its report of what the file
//! loses or changes on the session ([`Session::export_report`]).

use std::borrow::Cow;
use std::io::Write as _;
use std::path::Path;

use serde_json::Value;

use crate::interchange::{self, Export, Format, Outcome, Printout, Report, ReportLine, Table};
use crate::model::{DateFormat, DayFigure, PathParts, TaskId, TaskPath};
use crate::{CmdError, Session};

impl Session {
    /// The project as text in `format`, with the schedule's dates when it has one. An `.mpp`
    /// isn't text: [`Self::exported`] has its bytes.
    pub fn export(&self, format: Format) -> Result<String, CmdError> {
        String::from_utf8(self.exported(format, None)?.bytes).map_err(|_| CmdError::Params(format!("a {} file isn't text", format.name())))
    }

    /// The project as a file in `format` (a CSV of `table`'s columns; Entry when `None`) and the
    /// report of what the file loses or changes. Nothing is written.
    pub fn exported(&self, format: Format, table: Option<Table>) -> Result<Export, CmdError> {
        let schedule = self.schedule.as_ref().ok();
        match table {
            None => interchange::export(format, &self.project, schedule).map_err(|e| CmdError::Io(e.to_string())),
            Some(t) if format == Format::Xlsx => {
                interchange::export_xlsx(&self.project, schedule, &t.file_columns(&self.project)).map_err(|e| CmdError::Io(e.to_string()))
            }
            Some(t) if format == Format::Pdf => Ok(self.printed(Printout::Tasks, t, &[], DateFormat::Iso, None)),
            Some(t) if format == Format::Txt => Ok(interchange::export_txt(&self.project, schedule, &t.file_columns(&self.project))),
            Some(_) if format != Format::Csv => Err(CmdError::Params("a table is chosen for a CSV, text, Excel or PDF export only".into())),
            Some(t) => Ok(interchange::export_csv(&self.project, schedule, &t.file_columns(&self.project))),
        }
    }

    /// `what` as a PDF; the task sheet with `table`'s columns and the bars of `path` coloured, a
    /// usage view with `figures`.
    pub fn printed(&self, what: Printout, table: Table, figures: &[DayFigure], dates: DateFormat, path: Option<(TaskId, PathParts)>) -> Export {
        let path = path.and_then(|(id, parts)| Some((self.task_path(id)?, parts)));
        let path = path.as_ref().map(|(path, parts)| (path.as_ref(), *parts));
        let own = if let Printout::Own(i) = what { self.project.reports.get(usize::from(i)).map(|r| r.name.as_str()) } else { None };
        let p = own.map_or(Cow::Borrowed(&self.project), |name| self.with_links(Some(name)));
        let mut e = interchange::export_pdf(&p, self.schedule.as_ref().ok(), what, &table.columns(&self.project), figures, dates, path);
        let missing: std::collections::BTreeMap<_, _> = p.report_pictures().filter_map(|q| q.link.as_ref().zip(q.missing.as_ref())).collect();
        e.report.lines.extend(missing.into_iter().map(|(link, why)| ReportLine {
            outcome: Outcome::Dropped,
            feature: "Linked picture".into(),
            place: link.clone(),
            why: why.clone(),
        }));
        e
    }

    /// Writes the project to `path` in `format`, atomically: the file there is always the
    /// previous one or this export, never half of either. Refused unless the name has the
    /// format's extension (`.xml`, `.csv`), so an export never lands on a `.projectcraft` project.
    /// Returns the export's report.
    pub fn export_to(&self, path: &Path, format: Format) -> Result<Report, CmdError> {
        let e = self.exported(format, None)?;
        write_export(path, format, &e.bytes)?;
        Ok(e.report)
    }

    /// The task sheet as a CSV of `table`'s columns (Entry as [`Self::export`]).
    pub fn export_table(&self, table: Table) -> String {
        interchange::export_csv(&self.project, self.schedule.as_ref().ok(), &table.file_columns(&self.project)).text()
    }

    /// The report of the last `file.export` or `file.exportCheck`, until the next one.
    pub fn export_report(&self) -> Option<&Report> {
        self.export_report.as_ref()
    }

    /// `file.export` (`write`) and `file.exportCheck`: the report on the session; the export
    /// writes a copy, and the project, its undo history and its schedule stay as they are.
    pub(crate) fn export_command(&mut self, params: &Value, write: bool) -> Result<(), CmdError> {
        let code = crate::str_param(params, "format")?;
        let format = Format::from_code(code)
            .filter(|f| f.exports())
            .ok_or_else(|| CmdError::Params(format!("ProjectCraft can't export `{}`", code.chars().take(20).collect::<String>())))?;
        let path = Path::new(crate::str_param(params, "path")?);
        let table = match params.get("table").filter(|t| !t.is_null()) {
            None => None,
            Some(t) => {
                let name = t.as_str().ok_or_else(|| CmdError::Params("`table` is a table's name".into()))?;
                Some(Table::named(name, &self.project).ok_or_else(|| {
                    CmdError::Params(format!(
                        "no table `{}`: use one of {}, or one saved with the project",
                        name.chars().take(20).collect::<String>(),
                        Table::ALL.map(Table::name).join(", ")
                    ))
                })?)
            }
        };
        check_export_path(path, format)?;
        if format == Format::Mspdi && crate::file::holds_plan(path) {
            return Err(CmdError::Params(
                "`path` is a plan ProjectCraft saved, and an export would leave out what only ProjectCraft holds: use another name".into(),
            ));
        }
        let figures = params.get("figures").and_then(Value::as_str).unwrap_or_default();
        let figures = figures.split(',').map(str::trim).filter(|f| !f.is_empty()).map(|name| {
            let known = DayFigure::ALL.into_iter().find(|f| f.name().eq_ignore_ascii_case(name));
            known.ok_or_else(|| CmdError::Params(format!("`figures` are some of {}", DayFigure::ALL.map(DayFigure::name).join(", "))))
        });
        let figures = figures.collect::<Result<Vec<DayFigure>, CmdError>>()?;
        if figures.len() > DayFigure::ALL.len() {
            return Err(CmdError::Params("a figure is named twice".into()));
        }
        let dates = match params.get("dates").and_then(Value::as_str) {
            None => DateFormat::Iso,
            Some(_) if format != Format::Pdf => return Err(CmdError::Params("how dates are written is chosen for a PDF only".into())),
            Some(key) => DateFormat::from_key(key)
                .ok_or_else(|| CmdError::Params(format!("`dates` is one of {}", DateFormat::ALL.map(|(_, k)| k).join(", "))))?,
        };
        let coloured = match crate::opt_id_param(params, "pathOf")? {
            None => None,
            Some(_) if format != Format::Pdf => return Err(CmdError::Params("a task's path is coloured on a PDF only".into())),
            Some(id) => {
                self.project.task(id)?;
                let mut parts = PathParts::default();
                for name in params.get("pathShows").and_then(Value::as_str).unwrap_or("Predecessors, Successors").split(',').map(str::trim) {
                    let at = TaskPath::PARTS.iter().position(|p| p.eq_ignore_ascii_case(name));
                    let part = at.and_then(|at| parts.get_mut(at));
                    *part.ok_or_else(|| CmdError::Params(format!("`pathShows` is some of {}", TaskPath::PARTS.join(", "))))? = true;
                }
                Some((id, parts))
            }
        };
        let own = match params.get("report").and_then(Value::as_str) {
            None => None,
            Some(_) if format != Format::Pdf || params.get("print").is_some() => {
                return Err(CmdError::Params("`report` is for a PDF only, and in place of `print`".into()));
            }
            Some(name) => Some(
                u8::try_from(self.project.report_at(name)?).map(Printout::Own).map_err(|_| CmdError::Params("there are too many reports".into()))?,
            ),
        };
        let e = match params.get("print").and_then(Value::as_str) {
            None if let Some(own) = own => self.printed(own, Table::Entry, &figures, dates, None),
            None if format == Format::Pdf => self.printed(Printout::Tasks, table.unwrap_or(Table::Entry), &figures, dates, coloured),
            None => self.exported(format, table)?,
            Some(_) if format != Format::Pdf => return Err(CmdError::Params("what to print is chosen for a PDF only".into())),
            Some(name) => self.printed(Printout::from_name(name)?, table.unwrap_or(Table::Entry), &figures, dates, coloured),
        };
        if write {
            write_export(path, format, &e.bytes)?;
        }
        self.export_report = Some(e.report);
        Ok(())
    }
}

/// Writes `bytes` to `path` atomically, once the name is checked for `format`.
fn write_export(path: &Path, format: Format, bytes: &[u8]) -> Result<(), CmdError> {
    check_export_path(path, format)?;
    crate::file::replace_file(path, false, |f| f.write_all(bytes)).map_err(|e| CmdError::Io(format!("{}: {e}", path.display())))
}

/// Refuses a path whose name doesn't end in the format's extension: an export is a copy for
/// another program, and must never replace a ProjectCraft project.
pub fn check_export_path(path: &Path, format: Format) -> Result<(), CmdError> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    if ext.eq_ignore_ascii_case(format.extension()) && path.file_stem().is_some_and(|s| !s.is_empty()) {
        return Ok(());
    }
    let shown: String = path.display().to_string().chars().take(200).collect();
    if ext.eq_ignore_ascii_case(crate::file::EXTENSION) {
        return Err(CmdError::Io(format!("{shown}: an export never writes a ProjectCraft project; name it with .{}", format.extension())));
    }
    Err(CmdError::Io(format!("{shown}: a {} file is named with .{}", format.name(), format.extension())))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::interchange::Outcome;
    use crate::model;

    fn dir() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("projectcraft-export-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_sample_exports_and_imports_as_the_same_project() {
        let s = crate::sample();
        let xml = s.export(Format::Mspdi).unwrap();
        assert!(
            xml.starts_with(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Project xmlns=\"http://schemas.microsoft.com/project\">"
            )
        );
        assert_eq!(xml, s.export(Format::Mspdi).unwrap(), "deterministic");
        let back = Session::import(Format::Mspdi, xml.as_bytes()).unwrap();
        // The schema has no field for a material used at a rate: the packing boxes' 2 boxes/h
        // over the 2-day task go as the 32 boxes it uses.
        let mut expected = s.project.clone();
        for a in &mut expected.assignments {
            if let model::Units::Rate { .. } = a.units {
                a.units = model::Units::Fixed(3200);
            }
        }
        assert_eq!(back.project, expected);
        let report = back.import_report().unwrap();
        assert!(report.lines.is_empty(), "{}", report.text());
        assert_eq!(back.export(Format::Mspdi).unwrap(), xml, "export → import → export is byte for byte the same");
        // The computed dates and slack are in the file: Move day (UID 7) is critical.
        assert!(xml.contains("<Start>2026-11-02T08:00:00</Start>"), "{xml}");
        assert!(xml.contains("<TotalSlack>0</TotalSlack>"));
        assert!(!back.import_report().unwrap().lines.iter().any(|l| l.outcome == Outcome::DatesDiffer));
    }

    #[test]
    fn file_export_writes_a_copy_and_changes_nothing() {
        let mut s = crate::sample();
        s.run("task.add", &json!({"name": "Mine"})).unwrap();
        let before = s.project.clone();
        let path = dir().join("Office move.xml");
        s.run("file.export", &json!({"format": "mspdi", "path": path.to_str().unwrap()})).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), s.export(Format::Mspdi).unwrap());
        assert_eq!(s.project, before);
        s.run("edit.undo", &json!({})).unwrap();
        assert!(!s.project.tasks.iter().any(|t| t.name == "Mine"), "the export took no undo step: undo undid the task.add");
        // Written again over the old copy, atomically.
        s.run("file.export", &json!({"format": "mspdi", "path": path.to_str().unwrap()})).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), s.export(Format::Mspdi).unwrap());
    }

    #[test]
    fn a_task_path_is_printed_for_a_task_there_is() {
        let mut s = crate::sample();
        let path = dir().join("Path.pdf");
        let mut print = |more: Value| {
            let mut params = json!({"format": "pdf", "path": path.to_str().unwrap()});
            params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            s.run("file.export", &params).map(|()| std::fs::read(&path).unwrap())
        };
        let usual = print(json!({})).unwrap();
        assert_ne!(print(json!({"pathOf": 7})).unwrap(), usual);
        assert_ne!(print(json!({"pathOf": 7, "pathShows": "driving predecessors"})).unwrap(), print(json!({"pathOf": 7})).unwrap());
        for bad in [json!({"pathOf": 99}), json!({"pathOf": 7, "pathShows": "Sideways"}), json!({"pathOf": "7"})] {
            assert!(print(bad.clone()).is_err(), "{bad}");
        }
        let csv = dir().join("Path.csv");
        assert!(s.run("file.export", &json!({"format": "csv", "path": csv.to_str().unwrap(), "pathOf": 7})).is_err());
    }

    #[test]
    fn file_export_check_reports_and_writes_nothing() {
        let mut s = crate::sample();
        let before = s.project.clone();
        let path = dir().join("Check.csv");
        let _ = std::fs::remove_file(&path);
        let params = json!({"format": "csv", "path": path.to_str().unwrap(), "table": "Tracking"});
        s.run("file.exportCheck", &params).unwrap();
        assert!(!path.exists(), "the check writes nothing");
        assert_eq!(s.project, before);
        let report = s.export_report().unwrap().clone();
        assert_eq!(report.direction, crate::interchange::Direction::Export);
        assert!(report.has_loss() && report.lines.iter().any(|l| l.feature == "Links"), "{}", report.text());
        assert!(s.run("edit.undo", &json!({})).is_err() || s.project == before, "no undo step");
        // The export gives the same report with the file.
        s.run("file.export", &params).unwrap();
        assert!(path.exists());
        assert_eq!(s.export_report(), Some(&report));
        // A refused name is refused by the check too, before anything is reported.
        let bad = json!({"format": "csv", "path": dir().join("plan.projectcraft").to_str().unwrap()});
        assert!(s.run("file.exportCheck", &bad).is_err());
        assert_eq!(crate::Session::effect(&s, "file.exportCheck", &bad), Some(crate::Effect::Read));
    }

    #[test]
    fn the_sample_s_xml_export_has_only_changes() {
        let mut s = crate::sample();
        let path = dir().join("Sample check.xml");
        s.run("file.exportCheck", &json!({"format": "mspdi", "path": path.to_str().unwrap()})).unwrap();
        let report = s.export_report().unwrap();
        assert!(!report.has_loss(), "{}", report.text());
    }

    #[test]
    fn an_export_never_writes_a_project_or_a_nameless_file() {
        let s = crate::sample();
        let d = dir();
        let project = d.join("plan.projectcraft");
        s.save_to(&project).unwrap();
        let saved = std::fs::read(&project).unwrap();
        for bad in [project.clone(), d.join("plan"), d.join("plan.csv"), d.join(".xml"), d.join("plan.XML.projectcraft")] {
            let e = s.export_to(&bad, Format::Mspdi).unwrap_err().to_string();
            assert!(e.contains(".xml"), "{e}");
        }
        assert_eq!(std::fs::read(&project).unwrap(), saved, "the project file is untouched");
        assert!(s.export_to(&d.join("PLAN.XML"), Format::Mspdi).is_ok(), "any case");
        for bad in [project.clone(), d.join("plan.xml"), d.join(".csv"), d.join("plan.csv.projectcraft")] {
            let e = s.export_to(&bad, Format::Csv).unwrap_err().to_string();
            assert!(e.contains(".csv"), "{e}");
        }
        assert_eq!(std::fs::read(&project).unwrap(), saved, "the project file is untouched");
        let mut s = s;
        for bad in
            [json!({"format": "csv", "path": d.join("x.xml").to_str().unwrap()}), json!({"format": "xer", "path": "x.xml"}), json!({"path": "x.xml"})]
        {
            assert!(s.run("file.export", &bad).is_err(), "{bad}");
        }
    }

    /// The sample's task sheet as a CSV: ID, Task Name and the usual columns with their headings,
    /// each cell as the sheet shows it; UTF-8 with a byte order mark, CRLF line ends.
    #[test]
    fn the_sample_exports_as_its_task_sheet() {
        let s = crate::sample();
        let csv = s.export(Format::Csv).unwrap();
        assert_eq!(csv, s.export(Format::Csv).unwrap(), "deterministic");
        assert!(csv.starts_with('\u{FEFF}'), "a byte order mark");
        let lines: Vec<&str> = csv.trim_start_matches('\u{FEFF}').split_terminator("\r\n").collect();
        assert_eq!(lines[0], "ID,Task Name,Duration,Work,Start,Finish,Predecessors,Resource Names,Cost,Fixed Cost,Deadline,Type,Effort Driven");
        assert_eq!(lines.len(), s.project.tasks.len() + 1, "a row a task");
        assert!(!csv.replace("\r\n", "").contains(['\r', '\n']), "every line ends CRLF");
        let sheet = model::SheetText::new(&s.project, s.schedule.as_ref().ok());
        for (row, line) in lines.iter().skip(1).enumerate() {
            assert!(line.starts_with(&format!("{},", row + 1)), "{line}");
            assert!(line.contains(&sheet.cell(row, model::Column::Start)), "{line}");
        }
        // Hidden columns are not written; shown ones follow the column chooser's order.
        let mut s = s;
        s.run("view.setColumns", &json!({"columns": ["Resource Names", "Duration"]})).unwrap();
        let csv = s.export(Format::Csv).unwrap();
        assert!(csv.starts_with("\u{FEFF}ID,Task Name,Resource Names,Duration\r\n"), "{csv}");
        assert!(!csv.contains("Fixed Cost") && !csv.contains("2026-"), "{csv}");
    }

    #[test]
    fn file_export_writes_a_csv_copy() {
        let mut s = crate::sample();
        let before = s.project.clone();
        let path = dir().join("Office move.csv");
        s.run("file.export", &json!({"format": "csv", "path": path.to_str().unwrap()})).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"\xEF\xBB\xBFID,Task Name,"), "UTF-8 with a byte order mark");
        assert_eq!(bytes, s.export(Format::Csv).unwrap().into_bytes());
        assert_eq!(s.project, before);
        // The file opens again as the same task sheet.
        let back = Session::import_file(&path, None).unwrap();
        assert_eq!(back.project.tasks.iter().map(|t| &t.name).collect::<Vec<_>>(), before.tasks.iter().map(|t| &t.name).collect::<Vec<_>>());
    }
}
