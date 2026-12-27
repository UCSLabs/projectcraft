//! ProjectCraft interchange: other programs' files in, a new [`Project`] and a [`Report`] out;
//! the project out as a file, with a [`Report`] of what the file can't hold. Pure functions of bytes; no files, no clock, no UI.
//!
//! Microsoft Project's own `.mpp` files are read from a clean-room layout description ([`mpp`]),
//! decoded to the Microsoft Project XML Project would write and imported as that.
//! Microsoft Project XML (MSPDI, Project's "Save as XML") is read from Microsoft's published
//! schema documentation (<https://learn.microsoft.com/office-project/xml-data-interchange/>). A CSV
//! (comma- or semicolon-separated values, UTF-8) is read as a heading row matched to the task
//! sheet's column names, then a task a row.
//! An import always makes a new project; its dates are always worked out by ProjectCraft's
//! scheduler, never taken from the file. Everything in the file that the project can't hold yet is
//! listed in the report as converted, dropped or not yet imported; nothing is kept hidden. The
//! file's own Start and Finish dates are only compared: each task whose dates differ is a line.
//!
//! Export writes the open project ([`export`]) as Microsoft Project XML, everything it holds with
//! ProjectCraft's computed dates, so an exported file imports as the same project; or as a CSV of
//! the task sheet's shown columns, each cell as the sheet shows it.
//!
//! Every file is hostile: DTDs and entities are refused, the file is capped at
//! [`MAX_IMPORT_BYTES`] and its nesting at [`MAX_DEPTH`], and the model's caps (tasks, resources,
//! assignments) and clamps (durations, lags, units, work, money) apply.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod breaks;
pub mod builtin;
pub mod canvas;
mod chain_fields;
mod chart;
mod csv;
mod csv_export;
mod csv_loss;
mod curves;
mod custom;
mod effects;
pub use effects::Turned;
mod formula;
mod links;
mod lookup;
mod mpp;
mod mspdi;
mod mspdi_check;
mod mspdi_export;
mod mspdi_links;
mod own_part;
pub mod page;
pub mod pdf;
pub mod picture;
pub mod print;
mod progress;
pub mod report;
pub mod report_data;
mod rows;
mod shapes;
mod table;
mod usage_print;
pub mod views;
mod xlsx;
mod xlsx_import;
mod xml;
mod zip;

pub use own_part::{OwnPart, own_part, with_own_part};
pub use projectcraft_model as model;
pub use report::Printout;
pub use rows::{rows_from_text, rows_text};
pub use table::{SheetColumn, Table, TrackingColumn};

use model::{Project, Schedule};

/// Largest file imported: 100 MB.
pub const MAX_IMPORT_BYTES: usize = 100 * 1024 * 1024;
/// Deepest element nesting read. MSPDI itself goes about eight deep.
pub const MAX_DEPTH: usize = 64;

/// A format ProjectCraft imports. Serialized as its [`Format::code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Microsoft Project XML (MSPDI).
    Mspdi,
    /// Comma- or semicolon-separated values with a `Task Name` column.
    Csv,
    /// Tab-separated text with a `Task Name` column.
    Txt,
    /// Microsoft Project's own file (`.mpp`), Project 2007 and later.
    Mpp,
    /// An Excel workbook: written, not read.
    Xlsx,
    /// The task sheet and its bars as pages to print: written, not read.
    Pdf,
}

impl Format {
    pub const ALL: [Format; 6] = [Format::Mspdi, Format::Csv, Format::Txt, Format::Mpp, Format::Xlsx, Format::Pdf];

    /// The formats ProjectCraft imports.
    pub const IMPORTS: [Format; 5] = [Format::Mspdi, Format::Csv, Format::Txt, Format::Mpp, Format::Xlsx];

    /// Its short name, as the `file.import` command's `format` param takes it.
    pub fn code(self) -> &'static str {
        match self {
            Format::Mspdi => "mspdi",
            Format::Csv => "csv",
            Format::Txt => "txt",
            Format::Mpp => "mpp",
            Format::Xlsx => "xlsx",
            Format::Pdf => "pdf",
        }
    }

    /// The name shown to the owner.
    pub fn name(self) -> &'static str {
        match self {
            Format::Mspdi => "Microsoft Project XML",
            Format::Csv => "CSV",
            Format::Txt => "Text",
            Format::Mpp => "Microsoft Project",
            Format::Xlsx => "Excel Workbook",
            Format::Pdf => "PDF",
        }
    }

    pub fn from_code(code: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.code().eq_ignore_ascii_case(code.trim()))
    }

    /// The formats ProjectCraft exports to so far.
    pub const EXPORTS: [Format; 6] = [Format::Pdf, Format::Xlsx, Format::Csv, Format::Txt, Format::Mspdi, Format::Mpp];

    /// Whether the project can be exported in this format yet.
    pub fn exports(self) -> bool {
        Format::EXPORTS.contains(&self)
    }

    /// The extension of a file in this format, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Mspdi => "xml",
            Format::Csv => "csv",
            Format::Txt => "txt",
            Format::Mpp => "mpp",
            Format::Xlsx => "xlsx",
            Format::Pdf => "pdf",
        }
    }
}

/// Why a project couldn't be exported.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("a Microsoft Project file holds dates from 1984-01-01 to 2149-12-31 only, and this project has one outside them")]
    DatesOutside,
    #[error("the Microsoft Project file couldn't be written: {0}")]
    Mpp(String),
    #[error("the workbook would be larger than 4 GB")]
    TooLarge,
}

/// A project as a file's text, and the report of what the file can't hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// The file: UTF-8 text, or a Microsoft Project file's bytes.
    pub bytes: Vec<u8>,
    pub report: Report,
}

impl Export {
    /// A text format's file as text.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    fn new(format: Format, project: &Project, text: String, lines: Vec<ReportLine>) -> Export {
        Export { bytes: text.into_bytes(), report: Report { direction: Direction::Export, format, tasks: project.tasks.len(), lines } }
    }
}

/// Microsoft Project XML, and whether a contour is in it as its days (`by_day`).
fn mspdi_file(project: &Project, schedule: Option<&Schedule>, by_day: bool) -> (Export, bool) {
    let mut held = schedule.map_or(std::borrow::Cow::Borrowed(project), |s| project.with_waits(s));
    let contours = if by_day { breaks::begun_contours(&mut held, schedule) } else { None };
    let room = breaks::room_for_overtime(&mut held, schedule);
    let off = breaks::days_off(&mut held, true);
    let (mut days, left) = breaks::within(std::borrow::Cow::Borrowed(&*held), schedule, true);
    if !left.is_empty() {
        // Spread evenly round the break, which the check says.
        days.to_mut().assignments.iter_mut().filter(|a| left.contains(&a.task)).for_each(|a| a.shape = None);
    }
    let text = match chain_fields::shown(&days) {
        // The fields worked out with the schedule are without them.
        std::borrow::Cow::Owned(p) => mspdi_export::export(&p, schedule.map(|s| Schedule { fields: None, ..s.clone() }).as_ref()),
        _ => mspdi_export::export(&days, schedule),
    };
    let mut lines = mspdi_check::check(&held, &text);
    let made = contours.is_some();
    lines.extend(contours);
    lines.extend(room);
    lines.extend(off);
    (Export::new(Format::Mspdi, project, text, lines), made)
}

/// The project as a file in `format`, with `schedule`'s computed dates (Start, Finish, slack)
/// where there is one, and the breaks it gives tasks in progress as splits. Deterministic: the same project and schedule give the same bytes, with
/// nothing taken from the clock. A CSV starts with a byte order mark.
pub fn export(format: Format, project: &Project, schedule: Option<&Schedule>) -> Result<Export, ExportError> {
    match format {
        Format::Mspdi => {
            let elapsed = project.with_elapsed_delays(schedule);
            let project = elapsed.as_ref();
            let (made, by_day) = mspdi_file(project, schedule, true);
            // A contour that wouldn't come back as its days is written as it is.
            // A lag rounded is rounded either way.
            let odd = |l: &ReportLine| l.outcome == Outcome::ChangedOnExport && l.feature != mspdi_check::ROUNDED_LAGS;
            let changed = by_day && made.report.lines.iter().any(odd);
            Ok(if changed { mspdi_file(project, schedule, false).0 } else { made })
        }
        Format::Csv => Ok(export_csv(project, schedule, &Table::Entry.file_columns(project))),
        Format::Txt => Ok(export_txt(project, schedule, &Table::Entry.file_columns(project))),
        Format::Xlsx => export_xlsx(project, schedule, &Table::Entry.file_columns(project)),
        Format::Pdf => Ok(export_pdf(project, schedule, Printout::Tasks, &Table::Entry.columns(project), &[], model::DateFormat::Iso, None)),
        Format::Mpp => {
            let elapsed = project.with_elapsed_delays(schedule);
            let project = elapsed.as_ref();
            let waits = schedule.map_or(std::borrow::Cow::Borrowed(project), |s| project.with_waits(s));
            let bare;
            let (waits, schedule) = match chain_fields::shown(&waits) {
                std::borrow::Cow::Owned(p) => {
                    bare = schedule.map(|s| Schedule { fields: None, ..s.clone() });
                    (std::borrow::Cow::Owned(p), bare.as_ref())
                }
                _ => (waits, schedule),
            };
            let (held, changed) = mspdi_check::for_mpp(&waits, schedule);
            let whole = schedule.and_then(|s| s.project.as_ref());
            let length = whole.map_or(0, |d| d.actual_duration.saturating_add(d.remaining_duration));
            let bytes = mpp::write(
                &mspdi_export::export(&held, schedule),
                length,
                &mspdi_check::uneven(&held, schedule),
                &mspdi_check::stops(&held, schedule),
                &mspdi_check::own_dates(&held, schedule),
                &mspdi_check::another_plans(&held),
                (&mpp::fields_of(&held), &mspdi_check::saved_budgets(&held), &mspdi_check::own_costs(&held)),
            )?;
            let mut held = held.into_owned();
            chain_fields::take(&mut held);
            let durations: Vec<i64> = held.tasks.iter().map(|t| t.duration).collect();
            breaks::settle(&mut held, &durations, &Default::default());
            let mut lines = mspdi_check::check_mpp(&held, &bytes);
            lines.extend(changed);
            Ok(Export { bytes, report: Report { direction: Direction::Export, format, tasks: project.tasks.len(), lines } })
        }
    }
}

/// The task sheet as a CSV of `columns` after ID and Task Name (a table's: [`Table::columns`]),
/// with `schedule`'s dates and tracking values where there is one. [`export`] as CSV writes the
/// Entry table's.
pub fn export_csv(project: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn]) -> Export {
    separated(Format::Csv, ',', project, schedule, columns)
}

/// [`export_csv`], with tabs between the cells.
pub fn export_txt(project: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn]) -> Export {
    separated(Format::Txt, '\t', project, schedule, columns)
}

fn separated(format: Format, sep: char, project: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn]) -> Export {
    let text = csv_export::export_columns(project, schedule, columns, sep);
    // The check imports the file back: a written column counts only where its value returns.
    let back = import(format, text.as_bytes()).ok();
    let losses = csv_loss::losses(project, columns, back.as_ref().map(|i| &i.project));
    Export::new(format, project, text, losses)
}

/// The plan as an Excel workbook: the tasks with `columns` after ID and Task Name, the resources
/// and the assignments.
pub fn export_xlsx(project: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn]) -> Result<Export, ExportError> {
    let bytes = xlsx::export(project, schedule, columns).ok_or(ExportError::TooLarge)?;
    let dropped = |feature: &str, why: &str| ReportLine {
        outcome: Outcome::Dropped,
        feature: feature.to_owned(),
        place: "Project".to_owned(),
        why: why.to_owned(),
    };
    let mut lines = vec![ReportLine {
        outcome: Outcome::Dropped,
        feature: "The rest of the plan".to_owned(),
        place: "Project".to_owned(),
        why: "a workbook holds what the sheets show; calendars, constraints, notes and baselines the columns don't show stay in the project, and ProjectCraft doesn't open workbooks".to_owned(),
    }];
    if !project.reports.is_empty() {
        lines.push(dropped("Your own reports", "a workbook doesn't hold reports: export one as a PDF"));
    }
    if !project.progress_records.is_empty() {
        lines.push(dropped("Progress records", "a workbook has no place for what the plan said on past status dates"));
    }
    Ok(Export { bytes, report: Report { direction: Direction::Export, format: Format::Xlsx, tasks: project.tasks.len(), lines } })
}

/// `what` as a PDF, laid out as the project's Page Setup has it; the task sheet with `columns`
/// after ID and Task Name as far as they fit, and dates written as `dates` shows them.
pub fn export_pdf(
    project: &Project,
    schedule: Option<&Schedule>,
    what: Printout,
    columns: &[SheetColumn],
    figures: &[model::DayFigure],
    dates: model::DateFormat,
    path: report::PathShown,
) -> Export {
    let printed = report::pages(project, schedule, what, columns, figures, dates, path);
    let pdf = pdf::write(&printed.pages, &project.name);
    let line = |outcome, feature: &str, why: String| ReportLine { outcome, feature: feature.to_owned(), place: "Project".to_owned(), why };
    let mut lines = vec![line(Outcome::Converted, "The plan", "printed as pages to read; ProjectCraft doesn't open PDFs".to_owned())];
    let (fit, off): (Vec<_>, Vec<_>) = printed.left_off.into_iter().partition(|o| o.starts_with(print::EVERYTHING_ON));
    if let Some(all) = fit.first() {
        lines.push(line(Outcome::Converted, "Scale", format!("{all} would be too small to read, so there are more")));
    }
    if !off.is_empty() {
        let off = off.join(", ");
        lines.push(if matches!(what, Printout::Own(_)) || builtin::definition(what, project).is_some() {
            line(Outcome::Dropped, "Pages", format!("the last {off} aren't printed: filter the report's tables"))
        } else {
            line(Outcome::Converted, "Columns", format!("{off} didn't fit across the page; print fewer columns, on larger paper or without the bars"))
        });
    }
    if pdf.replaced > 0 {
        let why = format!("{} printed as `?`: the PDF's font has Western European characters only", pdf.replaced);
        lines.push(line(Outcome::Dropped, "Characters", why));
    }
    // Those whose size can't be read either, which aren't on the page; linked ones say so themselves.
    let own = if let Printout::Own(i) = what { project.reports.get(usize::from(i)) } else { None };
    let gone = |q: &model::ReportPicture| {
        q.missing.is_none() && q.picture.as_deref().is_some_and(|id| project.picture(id).is_none_or(|s| picture::size(&s.bytes).is_err()))
    };
    let objects = own.into_iter().flat_map(|r| &r.objects);
    let spoilt = pdf.spoilt + objects.filter(|o| matches!(&o.kind, model::ObjectKind::Picture(q) if gone(q))).count();
    if spoilt > 0 {
        let why = format!("{spoilt} can't be read, so an empty box is printed: add it again from its file");
        lines.push(line(Outcome::Dropped, "Pictures", why));
    }
    Export { bytes: pdf.bytes, report: Report { direction: Direction::Export, format: Format::Pdf, tasks: project.tasks.len(), lines } }
}

/// Why a file couldn't be imported at all. Nothing is imported when one of these is returned.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImportError {
    #[error("the file is larger than {} MB", MAX_IMPORT_BYTES / 1024 / 1024)]
    TooLarge,
    #[error("the file isn't UTF-8 text; save it from Microsoft Project as XML (UTF-8)")]
    NotUtf8,
    #[error("the file has a document type definition (<!DOCTYPE>); ProjectCraft refuses those in imported files")]
    Dtd,
    #[error("the file uses the entity `&{0};`; ProjectCraft refuses entities other than XML's own five")]
    Entity(String),
    #[error("the file nests elements more than {MAX_DEPTH} deep")]
    TooDeep,
    #[error("the file isn't Microsoft Project XML (its root element is `{0}`)")]
    NotMspdi(String),
    #[error("the file holds more than {} tasks", model::MAX_TASKS)]
    TooManyTasks,
    #[error("the file isn't well-formed XML: {0}")]
    Xml(String),
    #[error("the file isn't UTF-8 text; save it as CSV UTF-8")]
    CsvNotUtf8,
    #[error("the file has no `Task Name` column; its first row must name the columns, one of them Task Name")]
    NoTaskName,
    #[error("the file isn't an Excel workbook (.xlsx or .xlsm) ProjectCraft can read: it is damaged, or has a password")]
    Workbook,
    #[error("a PDF holds pages to read, not a plan ProjectCraft can open")]
    Pages,
    #[error("the file isn't a Microsoft Project file (.mpp)")]
    NotMpp,
    #[error("the Microsoft Project file is damaged: {0}")]
    MppDamaged(String),
    #[error("the file is from Microsoft Project 2003 or earlier; open it in Project and save it as XML, then import that")]
    MppTooOld,
}

/// What happened to one thing that couldn't cross between ProjectCraft and the file as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Imported, changed to something ProjectCraft holds (said how).
    Converted,
    /// Left out, and ProjectCraft has no plan to hold it soon.
    Dropped,
    /// Left out for now: a later version imports it.
    NotYetImported,
    /// A task whose Start or Finish, as ProjectCraft schedules it, isn't the file's.
    DatesDiffer,
    /// Exported, but the file imports with a different value no rule explains: a bug to fix.
    ChangedOnExport,
}

impl Outcome {
    /// The words the report shows.
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Converted => "Converted",
            Outcome::Dropped => "Dropped",
            Outcome::NotYetImported => "Not yet imported",
            Outcome::DatesDiffer => "Dates differ",
            Outcome::ChangedOnExport => "Changed on export",
        }
    }

    /// Whether the line is a loss (something the other side won't have, or won't have as it
    /// was), not only a change.
    pub fn is_loss(self) -> bool {
        matches!(self, Outcome::Dropped | Outcome::NotYetImported | Outcome::ChangedOnExport)
    }
}

/// Which way a [`Report`] went: a file into a new project, or the project out to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Import,
    Export,
}

/// One line of a report: what, where, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReportLine {
    pub outcome: Outcome,
    /// The feature: "Links", "Calendar exceptions", "Resources".
    pub feature: String,
    /// Where: "Project", "3 resources", "ID 4 Order furniture and 2 more tasks".
    pub place: String,
    /// Why, and what was done instead.
    pub why: String,
}

/// The import or export report: everything converted, dropped or not yet carried, and every task
/// whose dates differ, between the project and the file.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Report {
    pub direction: Direction,
    pub format: Format,
    /// Tasks imported or exported.
    pub tasks: usize,
    pub lines: Vec<ReportLine>,
}

impl Report {
    /// Whether any line is a loss: an export with one asks before it writes.
    pub fn has_loss(&self) -> bool {
        self.lines.iter().any(|l| l.outcome.is_loss())
    }

    /// The report as plain text, a line each (for the CLI and the clipboard).
    pub fn text(&self) -> String {
        let (verb, prep, all) = match self.direction {
            Direction::Import => ("Imported", "from", "Everything in the file was imported."),
            Direction::Export => ("Exported", "to", "The file holds everything in the project."),
        };
        let mut out = format!("{verb} {} tasks {prep} {}.\n", self.tasks, self.format.name());
        if self.lines.is_empty() {
            out.push_str(all);
            out.push('\n');
        }
        for l in &self.lines {
            out.push_str(&format!("{}: {} ({}): {}\n", l.outcome.label(), l.feature, l.place, l.why));
        }
        out
    }
}

/// A new project and the report of what happened on the way.
#[derive(Debug, Clone)]
pub struct Import {
    pub project: Project,
    pub report: Report,
}

/// Imports `bytes` as `format` into a new project.
pub fn import(format: Format, bytes: &[u8]) -> Result<Import, ImportError> {
    match format {
        Format::Mspdi => mspdi::import(bytes),
        Format::Csv => csv::import(bytes),
        Format::Txt => csv::import_text(bytes),
        Format::Mpp => mpp::import(bytes),
        Format::Xlsx => xlsx_import::import(bytes),
        Format::Pdf => Err(ImportError::Pages),
    }
}

/// The format `bytes` are in, judged by their content, if one ProjectCraft imports. A CSV has
/// nothing to tell it by: it is known by its name (`.csv`).
pub fn detect(bytes: &[u8]) -> Option<Format> {
    if mpp::detect(bytes) {
        return Some(Format::Mpp);
    }
    if bytes.starts_with(b"PK\x03\x04") {
        return Some(Format::Xlsx);
    }
    mspdi::detect(bytes).then_some(Format::Mspdi)
}
