//! CSV export: the task sheet as a spreadsheet opens it. The heading row is `ID`, `Task Name` and
//! a table's columns ([`Table`]): the Entry table's are the sheet's shown columns (all the usual ones if they were never changed), left to right as
//! the column chooser has them; each row is a task, every cell exactly as the sheet shows it
//! ([`SheetText`]). A plan with summary tasks gets an `Outline Level` column last, since a CSV
//! can't indent a name.
//!
//! The Tracking and Variance columns ([`TrackingColumn`]) are written as Microsoft Project shows
//! them: dates as `YYYY-MM-DD` (empty for none), % complete as `45%`, durations in the task's unit
//! (a summary's in days), work in hours, money in the project's currency, a start or finish
//! variance in days of working time and a variance empty without a baseline (Baseline, slot 0),
//! Milestone as Yes or No.
//!
//! The file is what the CSV importer and spreadsheet programs read best: UTF-8 with a byte order
//! mark (without one, Excel reads a double-clicked CSV in the machine's legacy code page and
//! garbles `café`), commas, CRLF line ends, and RFC 4180 quoting
//! (<https://www.rfc-editor.org/rfc/rfc4180>) of every cell holding a comma, semicolon, quote or
//! line break, or starting or ending with a space, so nothing is split or trimmed.
//!
//! Formula injection: a spreadsheet runs a cell that starts with `=`, `+`, `-` or `@` (or a tab
//! or carriage return before one) as a formula. The cells that hold the owner's own text, Task
//! Name and Resource Names, are written with an apostrophe in front when they start like that,
//! after any apostrophes of their own; spreadsheets show such a cell as text and hide the
//! apostrophe, and the CSV importer takes it off again ([`unguard`]). Every other cell is
//! written by ProjectCraft from a number or a date and can't start like a formula (a negative
//! variance starts with a minus sign, but is ProjectCraft's own number, never the owner's text).

use std::borrow::Cow;

use crate::model::{Column, DateFormat, DurationUnit, FieldKind, Outline, Project, Schedule, SheetText, duration_text};
use crate::table::{SheetColumn, TrackingColumn};

/// The byte order mark the file starts with.
const BOM: char = '\u{FEFF}';
/// What a spreadsheet takes for the start of a formula.
const FORMULA_START: [char; 6] = ['=', '+', '-', '@', '\t', '\r'];

/// The sheet as a CSV of `columns` after ID and Task Name.
pub(crate) fn export_columns(p: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn], sep: char) -> String {
    let p = &*p.with_short_labels();
    let cells_of = Cells::new(p, schedule);
    let sheet = &cells_of.sheet;
    let outline = (0..sheet.len()).any(|row| sheet.level(row) > 1);
    let mut out = String::new();
    out.push(BOM);
    let mut headings = vec!["ID", "Task Name"];
    headings.extend(columns.iter().map(|c| c.name()));
    if outline {
        headings.push("Outline Level");
    }
    record(&mut out, sep, headings.into_iter().map(Cow::Borrowed));
    for row in 0..sheet.len() {
        let mut cells: Vec<Cow<str>> = Vec::with_capacity(columns.len() + 3);
        cells.push(Cow::Owned(row.saturating_add(1).to_string()));
        cells.push(guard(sheet.name(row).to_owned()));
        for &c in columns {
            let text = cells_of.text(row, c);
            cells.push(if free_text(c) { guard(text) } else { Cow::Owned(text) });
        }
        if outline {
            cells.push(Cow::Owned(sheet.level(row).to_string()));
        }
        record(&mut out, sep, cells.into_iter());
    }
    out
}

/// Whether a column holds the owner's own text, which a spreadsheet mustn't take for a formula.
pub(crate) fn free_text(c: SheetColumn) -> bool {
    match c {
        SheetColumn::Entry(Column::ResourceNames | Column::Wbs) => true,
        SheetColumn::Entry(Column::Custom(f)) => matches!(f.kind(), FieldKind::Text | FieldKind::OutlineCode),
        _ => false,
    }
}

/// Every column's cells, as the sheet shows them.
pub(crate) struct Cells<'a> {
    pub sheet: SheetText<'a>,
    /// How its dates are written.
    pub dates: DateFormat,
    tracking: Tracking<'a>,
}

impl<'a> Cells<'a> {
    pub fn new(p: &'a Project, schedule: Option<&'a Schedule>) -> Cells<'a> {
        Cells { dates: DateFormat::Iso, sheet: SheetText::new(p, schedule), tracking: Tracking { p, schedule, outline: Outline::of(p) } }
    }

    /// [`Cells::new`], for people to read: dates as `dates` shows them.
    pub fn dated(p: &'a Project, schedule: Option<&'a Schedule>, dates: DateFormat) -> Cells<'a> {
        Cells { dates, ..Cells::new(p, schedule) }
    }

    /// A cell of a row (0-based).
    pub fn text(&self, row: usize, c: SheetColumn) -> String {
        let text = match c {
            SheetColumn::Entry(c) => self.sheet.cell(row, c),
            SheetColumn::Tracking(TrackingColumn::Earned(c)) => self.sheet.earned_cell(Some(row), c),
            SheetColumn::Tracking(TrackingColumn::Figure(f)) => self.sheet.figure(Some(row), f),
            SheetColumn::Tracking(c) => self.tracking.cell(row, c),
        };
        if c.is_date() { self.dates.restyle(text) } else { text }
    }

    /// A cell of the whole project's own row; empty where a project has no such value.
    pub fn project_text(&self, c: SheetColumn) -> String {
        let p = self.tracking.p;
        let Some(d) = self.tracking.schedule.and_then(|s| s.project.as_ref()) else { return String::new() };
        let span = |m: i64, unit| duration_text(m, unit, &p.options);
        let day = |m: Option<crate::model::Moment>| m.map_or_else(|| "NA".to_owned(), |m| m.date.to_string());
        let text = match c {
            SheetColumn::Entry(Column::Duration) => span(d.actual_duration.saturating_add(d.remaining_duration), DurationUnit::Days),
            SheetColumn::Entry(Column::Start) => d.start.to_string(),
            SheetColumn::Entry(Column::Finish) => d.finish.to_string(),
            SheetColumn::Entry(Column::Work) => span(d.amounts.work, p.options.work_unit),
            SheetColumn::Entry(Column::Cost) => p.currency.format(d.amounts.cost),
            SheetColumn::Tracking(TrackingColumn::ActualStart) => day(d.actual_start),
            SheetColumn::Tracking(TrackingColumn::ActualFinish) => day(d.actual_finish),
            SheetColumn::Tracking(TrackingColumn::PercentComplete) => format!("{}%", d.percent_complete),
            SheetColumn::Tracking(TrackingColumn::ActualDuration) => span(d.actual_duration, DurationUnit::Days),
            SheetColumn::Tracking(TrackingColumn::RemainingDuration) => span(d.remaining_duration, DurationUnit::Days),
            SheetColumn::Tracking(TrackingColumn::ActualCost) => p.currency.format(d.amounts.actual_cost),
            SheetColumn::Tracking(TrackingColumn::ActualWork) => span(d.amounts.actual_work, p.options.work_unit),
            SheetColumn::Tracking(TrackingColumn::Earned(c)) => self.sheet.earned_cell(None, c),
            SheetColumn::Tracking(TrackingColumn::Figure(f)) => self.sheet.figure(None, f),
            _ => String::new(),
        };
        if c.is_date() { self.dates.restyle(text) } else { text }
    }
}

/// The Tracking and Variance columns' cells.
struct Tracking<'a> {
    p: &'a Project,
    schedule: Option<&'a Schedule>,
    outline: Outline,
}

impl Tracking<'_> {
    /// A cell of a row (0-based) as the sheet shows it; empty past the last row.
    fn cell(&self, row: usize, c: TrackingColumn) -> String {
        let Some(t) = self.p.tasks.get(row) else { return String::new() };
        let p = self.p;
        let summary = self.outline.is_summary(row);
        let d = self.schedule.and_then(|s| s.tasks.get(&t.id));
        let date = |m: Option<crate::model::Moment>| m.map_or_else(String::new, |m| m.date.to_string());
        let unit = if summary { DurationUnit::Days } else { t.duration_unit };
        let baseline = t.baselines.iter().find(|b| b.slot == 0);
        let variance = d.and_then(|d| d.variance);
        let money = |n: Option<i64>| n.map_or_else(String::new, |n| p.currency.format(n));
        let span = |n: Option<i64>, unit| n.map_or_else(String::new, |n| duration_text(n, unit, &p.options));
        match c {
            TrackingColumn::ActualStart => date(d.map_or(t.actual_start, |d| d.actual_start)),
            TrackingColumn::ActualFinish => date(d.map_or(t.actual_finish, |d| d.actual_finish)),
            TrackingColumn::PercentComplete => format!("{}%", d.map_or_else(|| t.percent_complete(), |d| d.percent_complete)),
            TrackingColumn::ActualDuration => span(Some(d.map_or(t.actual_duration, |d| d.actual_duration)), unit),
            TrackingColumn::RemainingDuration => span(Some(d.map_or_else(|| t.remaining_duration(), |d| d.remaining_duration)), unit),
            TrackingColumn::ActualCost => money(d.map(|d| d.amounts.actual_cost)),
            TrackingColumn::ActualWork => span(d.map(|d| d.amounts.actual_work), p.options.work_unit),
            TrackingColumn::BaselineStart => date(baseline.map(|b| b.start)),
            TrackingColumn::BaselineFinish => date(baseline.map(|b| b.finish)),
            TrackingColumn::StartVariance => span(variance.map(|v| v.start), DurationUnit::Days),
            TrackingColumn::FinishVariance => span(variance.map(|v| v.finish), DurationUnit::Days),
            TrackingColumn::DurationVariance => span(variance.map(|v| v.duration), unit),
            TrackingColumn::WorkVariance => span(variance.map(|v| v.work), p.options.work_unit),
            TrackingColumn::CostVariance => money(variance.map(|v| v.cost)),
            TrackingColumn::Focused => span(t.chain.focused, unit.working()),
            TrackingColumn::Safe => span(t.chain.safe, unit.working()),
            // The sheet's own.
            TrackingColumn::Earned(_) | TrackingColumn::Figure(_) => String::new(),
            TrackingColumn::Milestone => {
                let shown = d.map_or_else(|| !summary && t.milestone.unwrap_or(t.duration == 0), |d| d.milestone);
                if shown { "Yes" } else { "No" }.to_owned()
            }
        }
    }
}

/// One record: the cells, quoted where they need it, separated by commas, ending with CRLF.
fn record<'a>(out: &mut String, sep: char, cells: impl Iterator<Item = Cow<'a, str>>) {
    for (i, cell) in cells.enumerate() {
        if i > 0 {
            out.push(sep);
        }
        quote_into(out, &cell);
    }
    out.push_str("\r\n");
}

/// A cell as RFC 4180 writes it: in quotes, each quote doubled, when it holds a separator (either
/// one, for spreadsheets set to semicolons), a quote or a line break, or has spaces at its ends.
fn quote_into(out: &mut String, cell: &str) {
    let edge = |c: Option<char>| c.is_some_and(char::is_whitespace);
    if cell.contains([',', ';', '\t', '"', '\n', '\r']) || edge(cell.chars().next()) || edge(cell.chars().next_back()) {
        out.push('"');
        out.push_str(&cell.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(cell);
    }
}

/// Whether a spreadsheet would run `text`, once any apostrophes in front are passed over, as a
/// formula.
pub(crate) fn formula_like(text: &str) -> bool {
    text.trim_start_matches('\'').starts_with(FORMULA_START)
}

/// The owner's text with an apostrophe in front when it starts like a formula.
pub(crate) fn guard(text: String) -> Cow<'static, str> {
    if formula_like(&text) { Cow::Owned(format!("'{text}")) } else { Cow::Owned(text) }
}

/// The text a guarded cell held: the apostrophe [`guard`] put in front taken off. Text that
/// doesn't start like a formula is left alone, so `'Tis` stays as it is.
pub(crate) fn unguard(text: &str) -> &str {
    match text.strip_prefix('\'') {
        Some(rest) if formula_like(rest) => rest,
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field that holds free text is guarded, not only names.
    #[test]
    fn custom_text_and_outline_codes_are_guarded() {
        use crate::model::{CustomField, FieldValue};
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let id = p.add_task("Dig", 480).unwrap();
        for name in ["Text1", "Outline Code1"] {
            let f = CustomField::from_name(name).unwrap();
            p.set_task_field(id, f, Some(FieldValue::Text("=1+1".into()))).unwrap();
            let csv = export_columns(&p, None, &[SheetColumn::Entry(Column::Custom(f))], ',');
            assert!(csv.contains("Dig,'=1+1"), "{name}: {csv}");
        }
        p.set_wbs(id, "=2+2").unwrap();
        assert!(export_columns(&p, None, &[SheetColumn::Entry(Column::Wbs)], ',').contains("Dig,'=2+2"));
    }

    fn quoted(cell: &str) -> String {
        let mut out = String::new();
        quote_into(&mut out, cell);
        out
    }

    #[test]
    fn cells_are_quoted_only_when_they_need_it() {
        assert_eq!(quoted("Dig"), "Dig");
        assert_eq!(quoted("café Ω 日本"), "café Ω 日本");
        assert_eq!(quoted("a,b"), "\"a,b\"");
        assert_eq!(quoted("a;b"), "\"a;b\"");
        assert_eq!(quoted("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(quoted("two\nlines"), "\"two\nlines\"");
        assert_eq!(quoted("cr\r"), "\"cr\r\"");
        assert_eq!(quoted(" lead"), "\" lead\"");
        assert_eq!(quoted("trail "), "\"trail \"");
        assert_eq!(quoted("in side"), "in side");
        assert_eq!(quoted(""), "");
    }

    #[test]
    fn text_that_starts_like_a_formula_is_guarded_and_unguarded() {
        for text in ["=1+1", "+44 call", "-2 days early", "@SUM(A1)", "\t=x", "'=x", "''@x", "=", "'''-"] {
            let g = guard(text.to_owned());
            assert!(g.starts_with('\''), "{text}");
            assert_eq!(unguard(&g), text, "{text}");
        }
        for text in ["Dig", "'Tis the season", "'", "''", "", " =x", "1-2", "a=b", "Ω"] {
            assert_eq!(guard(text.to_owned()), text, "{text}");
            assert_eq!(unguard(text), text, "{text}");
        }
    }
}
