//! Excel workbook import (`.xlsx`, `.xlsm`), by the published Office Open XML standard (ECMA-376):
//! the first sheet with a `Task Name` column, from the row that has it. Its cells become the text a
//! CSV of them would hold, a date as `2026-11-02`, 0.5 shown as a percentage as `50%`, an amount
//! or a length of time with the symbol or unit its number format shows, and are read as one
//! ([`crate::csv`]). Rows grouped under the row above them are its subtasks, where no `Outline
//! Level` column says so. A formula is its last result; it is never worked out.

use std::collections::HashMap;
use std::fmt::Write as _;

use quick_xml::events::BytesStart;

use crate::model::Date;
use crate::xml::{self, Visitor};
use crate::zip::Zip;
use crate::{Format, Import, ImportError, MAX_IMPORT_BYTES, csv};

/// The most rows and columns a sheet has.
const MAX_ROWS: usize = 1_048_576;
const MAX_CELLS: usize = 16_384;
/// Sheets looked through for the tasks.
const MAX_SHEETS: usize = 100;
/// Day 0 of dates counted from 1904, in days from 30 December 1899.
const FROM_1904: f64 = 1_462.0;

/// An element's attributes, by local name.
struct Attributes(Vec<(String, String)>);

impl Attributes {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    fn number(&self, name: &str) -> Option<usize> {
        self.get(name)?.parse().ok()
    }
}

enum At<'a> {
    Open(&'a Attributes),
    Close(&'a str),
}

struct Each<F>(F);

impl<F: FnMut(&[String], At)> Visitor for Each<F> {
    fn open(&mut self, _: &[String]) -> Result<(), ImportError> {
        Ok(())
    }

    fn attributes(&mut self, path: &[String], e: &BytesStart) -> Result<(), ImportError> {
        let mut list = Vec::new();
        for a in e.attributes() {
            let a = a.map_err(|e| ImportError::Xml(e.to_string()))?;
            let value = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_err(|e| ImportError::Xml(e.to_string()))?;
            list.push((String::from_utf8_lossy(a.key.local_name().as_ref()).into_owned(), value.into_owned()));
        }
        (self.0)(path, At::Open(&Attributes(list)));
        Ok(())
    }

    fn close(&mut self, path: &[String], text: &str) -> Result<(), ImportError> {
        (self.0)(path, At::Close(text));
        Ok(())
    }
}

/// Runs `f` as each element of the part opens and closes.
fn each(text: &str, f: impl FnMut(&[String], At)) -> Result<(), ImportError> {
    xml::walk(text, &mut Each(f)).map_err(|e| if matches!(e, ImportError::NotMspdi(_)) { ImportError::Workbook } else { e })
}

fn ends(path: &[String], tail: &[&str]) -> bool {
    path.len() >= tail.len() && path.iter().rev().zip(tail.iter().rev()).all(|(a, b)| a == b)
}

/// What the part `of` points to: by Id, the last word of its Type and the part's name.
fn relations(zip: &mut Zip, of: &str) -> Result<HashMap<String, (String, String)>, ImportError> {
    let (dir, name) = of.rsplit_once('/').unwrap_or(("", of));
    let at = |part: &str| if dir.is_empty() { part.to_owned() } else { format!("{dir}/{part}") };
    let mut out = HashMap::new();
    let Some(text) = zip.part(&at(&format!("_rels/{name}.rels")))? else { return Ok(out) };
    each(&text, |path, x| {
        if let (true, At::Open(a)) = (ends(path, &["Relationships", "Relationship"]), x)
            && let (Some(id), Some(kind), Some(target)) = (a.get("Id"), a.get("Type"), a.get("Target"))
        {
            let part = target.strip_prefix('/').map_or_else(|| at(target.strip_prefix("./").unwrap_or(target)), str::to_owned);
            out.insert(id.to_owned(), (kind.rsplit('/').next().unwrap_or(kind).to_owned(), part));
        }
    })?;
    Ok(out)
}

/// How a number format shows its number.
#[derive(Debug, Clone, PartialEq, Default)]
enum Shown {
    #[default]
    Plain,
    Date,
    /// `[h]:mm`: hours, past a day's.
    Elapsed,
    Percent,
    /// With this text before and after it: a currency's symbol, a unit.
    With(String, String),
}

/// How the number format with this Id, and this code if it is the workbook's own, shows numbers.
fn shown(id: usize, code: Option<&str>) -> Shown {
    let Some(code) = code else {
        return match id {
            9 | 10 => Shown::Percent,
            46 => Shown::Elapsed,
            14..=22 | 27..=36 | 45 | 47 | 50..=58 => Shown::Date,
            _ => Shown::Plain,
        };
    };
    let (mut before, mut after, mut digits) = (String::new(), String::new(), false);
    let mut chars = code.chars();
    // Only a positive number's part counts: the first.
    while let Some(c) = chars.next() {
        let mut literal = String::new();
        match c {
            ';' => break,
            '"' => literal.extend(chars.by_ref().take_while(|c| *c != '"')),
            '\\' => literal.extend(chars.next()),
            // As wide as the next character, or filled with it.
            '_' | '*' => drop(chars.next()),
            '[' => {
                let inside: String = chars.by_ref().take_while(|c| *c != ']').collect();
                match inside.strip_prefix('$') {
                    Some(symbol) => literal.push_str(symbol.split('-').next().unwrap_or_default()),
                    None if !inside.is_empty() && inside.chars().all(|c| matches!(c.to_ascii_lowercase(), 'h' | 'm' | 's')) => return Shown::Elapsed,
                    None => {}
                }
            }
            '%' => return Shown::Percent,
            '0' | '#' | '?' | '.' | ',' => digits = true,
            'G' => {
                // General: the number as it is.
                chars.by_ref().take(6).for_each(drop);
                digits = true;
            }
            'y' | 'm' | 'd' | 'h' | 's' | 'Y' | 'M' | 'D' | 'H' | 'S' => return Shown::Date,
            other => literal.push(other),
        }
        if digits { &mut after } else { &mut before }.push_str(&literal);
    }
    if before.is_empty() && after.is_empty() { Shown::Plain } else { Shown::With(before, after) }
}

/// A number without the noise of its binary form: `0.3`, not `0.30000000000000004`.
fn digits(n: f64) -> String {
    let text = format!("{n:.9}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}

/// A cell's number as text.
fn number(raw: &str, how: &Shown, from_1904: bool) -> String {
    let Some(n) = raw.trim().parse::<f64>().ok().filter(|n| n.abs() < 1e15) else { return raw.trim().to_owned() };
    match how {
        Shown::Plain => digits(n),
        Shown::Percent => format!("{}%", digits(n * 100.0)),
        Shown::Elapsed => format!("{}h", digits(n * 24.0)),
        Shown::With(before, after) => format!("{}{before}{}{after}", if n < 0.0 { "-" } else { "" }, digits(n.abs())),
        Shown::Date => {
            let minutes = ((if from_1904 { n + FROM_1904 } else { n }) * 1_440.0).round();
            // A time of day alone, or past the year 9999.
            if !(1_440.0..=2_958_466.0 * 1_440.0).contains(&minutes) {
                return digits(n);
            }
            let minutes = minutes as i64;
            // Day 60 is 29 February 1900, which never was: the days before it count from the 31st.
            let day = minutes / 1_440 + i64::from(minutes < 60 * 1_440);
            let Some(date) = Date::from_ymd(1899, 12, 30).and_then(|d| d.add_days(day)) else { return digits(n) };
            match minutes % 1_440 {
                0 => date.to_string(),
                m => format!("{date} {:02}:{:02}", m / 60, m % 60),
            }
        }
    }
}

/// `_x000D_`, a character written by its number, as the character.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let hex = from.get(2..6).filter(|h| from.get(6..7) == Some("_") && h.bytes().all(|b| b.is_ascii_hexdigit()));
        match hex.and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) {
            Some(c) => {
                out.push(c);
                rest = from.get(7..).unwrap_or_default();
            }
            None => {
                out.push_str("_x");
                rest = from.get(2..).unwrap_or_default();
            }
        }
    }
    out.push_str(rest);
    out
}

/// The column of a cell named `B3`, from 0.
fn column(name: &str) -> Option<usize> {
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic);
    let n = letters.take(4).fold(0usize, |n, b| n * 26 + usize::from(b.to_ascii_uppercase() - b'A') + 1);
    n.checked_sub(1).filter(|n| *n < MAX_CELLS)
}

#[derive(Default)]
struct Row {
    /// Its number, from 1.
    at: usize,
    /// How deep it is grouped.
    level: usize,
    cells: Vec<(usize, String)>,
}

impl Row {
    fn line(&self) -> Vec<String> {
        let mut out = vec![String::new(); self.cells.iter().map(|c| c.0 + 1).max().unwrap_or(0)];
        for (at, text) in &self.cells {
            if let Some(slot) = out.get_mut(*at) {
                slot.clone_from(text);
            }
        }
        out
    }
}

struct Book {
    strings: Vec<String>,
    /// How each cell style shows its number.
    styles: Vec<Shown>,
    from_1904: bool,
}

impl Book {
    /// The sheet's rows that hold something, in order, and whether a group's own row is above it.
    fn rows(&self, text: &str) -> Result<(Vec<Row>, bool), ImportError> {
        let (mut rows, mut above): (Vec<Row>, bool) = (Vec::new(), false);
        let (mut row, mut last) = (Row::default(), 0usize);
        let (mut at, mut next, mut kind, mut style, mut value) = (0usize, 0usize, String::new(), 0usize, String::new());
        each(text, |path, x| match x {
            At::Open(a) if ends(path, &["sheetPr", "outlinePr"]) => above = matches!(a.get("summaryBelow"), Some("0" | "false")),
            At::Open(a) if ends(path, &["sheetData", "row"]) => {
                last = a.number("r").unwrap_or(last.saturating_add(1));
                row = Row { at: last, level: a.number("outlineLevel").unwrap_or(0).min(7), cells: Vec::new() };
                next = 0;
            }
            At::Close(_) if ends(path, &["sheetData", "row"]) => {
                // Out of order, or past a sheet's end: not a row a spreadsheet writes.
                if !row.cells.is_empty() && row.at <= MAX_ROWS && rows.last().is_none_or(|r| r.at < row.at) {
                    rows.push(std::mem::take(&mut row));
                }
            }
            At::Open(a) if ends(path, &["row", "c"]) => {
                at = a.get("r").and_then(column).unwrap_or(next);
                next = at.saturating_add(1);
                kind = a.get("t").unwrap_or("n").to_owned();
                style = a.number("s").unwrap_or(0);
                value.clear();
            }
            At::Close(text) if ends(path, &["c", "v"]) => value.push_str(text),
            // How a word is said is no part of it.
            At::Close(text) if path.last().is_some_and(|n| n == "t") && path.iter().any(|n| n == "is") && !path.iter().any(|n| n == "rPh") => {
                value.push_str(&unescaped(text));
            }
            At::Close(_) if ends(path, &["row", "c"]) => {
                let text = match kind.as_str() {
                    "s" => value.trim().parse().ok().and_then(|i: usize| self.strings.get(i)).cloned().unwrap_or_default(),
                    "b" => if value.trim() == "1" { "Yes" } else { "No" }.to_owned(),
                    // An error such as #REF!.
                    "e" => String::new(),
                    "n" if value.trim().is_empty() => String::new(),
                    "n" => number(&value, self.styles.get(style).unwrap_or(&Shown::Plain), self.from_1904),
                    _ => std::mem::take(&mut value),
                };
                if !text.is_empty() && at < MAX_CELLS {
                    row.cells.push((at, text));
                }
            }
            _ => {}
        })?;
        Ok((rows, above))
    }
}

fn strings(text: &str) -> Result<Vec<String>, ImportError> {
    let (mut out, mut one) = (Vec::new(), String::new());
    each(text, |path, x| match x {
        At::Close(text) if path.last().is_some_and(|n| n == "t") && !path.iter().any(|n| n == "rPh") => one.push_str(&unescaped(text)),
        At::Close(_) if ends(path, &["sst", "si"]) => out.push(std::mem::take(&mut one)),
        _ => {}
    })?;
    Ok(out)
}

fn styles(text: &str) -> Result<Vec<Shown>, ImportError> {
    let (mut own, mut used): (HashMap<usize, String>, Vec<usize>) = (HashMap::new(), Vec::new());
    each(text, |path, x| {
        let At::Open(a) = x else { return };
        if ends(path, &["styleSheet", "numFmts", "numFmt"])
            && let (Some(id), Some(code)) = (a.number("numFmtId"), a.get("formatCode"))
        {
            own.insert(id, code.to_owned());
        } else if ends(path, &["cellXfs", "xf"]) {
            used.push(a.number("numFmtId").unwrap_or(0));
        }
    })?;
    let made: HashMap<usize, Shown> = own.iter().map(|(id, code)| (*id, shown(*id, Some(code)))).collect();
    Ok(used.into_iter().map(|id| made.get(&id).cloned().unwrap_or_else(|| shown(id, None))).collect())
}

/// The rows from the headings on as a CSV: blank ones too, as Predecessors counts them.
fn as_csv(rows: &[Row], grouped: bool) -> Result<String, ImportError> {
    let mut out = String::new();
    let Some(first) = rows.first() else { return Ok(out) };
    let width = first.line().len();
    let mut at = first.at;
    for (i, row) in rows.iter().enumerate() {
        while at < row.at {
            out.push('\n');
            at = at.saturating_add(1);
        }
        let mut cells = row.line();
        if grouped {
            // In the column after the last heading; what a row holds past that has none.
            cells.resize(width, String::new());
            cells.push(if i == 0 { "Outline Level".to_owned() } else { row.level.saturating_add(1).to_string() });
        }
        for (j, c) in cells.iter().enumerate() {
            // The import takes off the apostrophe a CSV export guards such a text with; this one is the text's.
            let kept = c.starts_with('\'') && c.trim_start_matches('\'').starts_with(['=', '+', '-', '@', '\t', '\r']);
            let _ = write!(out, "{}\"{}{}\"", if j > 0 { "," } else { "" }, if kept { "'" } else { "" }, c.replace('"', "\"\""));
        }
        if out.len() > MAX_IMPORT_BYTES {
            return Err(ImportError::TooLarge);
        }
    }
    Ok(out)
}

pub(crate) fn import(bytes: &[u8]) -> Result<Import, ImportError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    let mut zip = Zip::open(bytes).ok_or(ImportError::Workbook)?;
    let named = |r: &HashMap<String, (String, String)>, kind: &str| r.values().filter(|(k, _)| k == kind).map(|(_, p)| p.clone()).min();
    let main = named(&relations(&mut zip, "")?, "officeDocument").unwrap_or_else(|| "xl/workbook.xml".to_owned());
    let parts = relations(&mut zip, &main)?;
    let (mut sheets, mut from_1904) = (Vec::new(), false);
    each(&zip.part(&main)?.ok_or(ImportError::Workbook)?, |path, x| {
        let At::Open(a) = x else { return };
        if ends(path, &["workbook", "workbookPr"]) {
            from_1904 = matches!(a.get("date1904"), Some("1" | "true"));
        } else if ends(path, &["sheets", "sheet"]) {
            sheets.extend(a.get("id").and_then(|id| parts.get(id)).filter(|(kind, _)| kind == "worksheet").map(|(_, part)| part.clone()));
        }
    })?;
    let mut part = |kind: &str| named(&parts, kind).map_or(Ok(None), |p| zip.part(&p));
    let strings = part("sharedStrings")?.map_or(Ok(Vec::new()), |t| strings(&t))?;
    let styles = part("styles")?.map_or(Ok(Vec::new()), |t| styles(&t))?;
    let book = Book { strings, styles, from_1904 };
    for sheet in sheets.iter().take(MAX_SHEETS) {
        let Some(text) = zip.part(sheet)? else { continue };
        let (rows, above) = book.rows(&text)?;
        let Some(first) = rows.iter().position(|r| csv::names_tasks(&r.line())) else { continue };
        let rows = rows.get(first..).unwrap_or_default();
        let levelled = rows.first().is_some_and(|r| csv::has_levels(&r.line()));
        let grouped = above && !levelled && rows.iter().any(|r| r.level > 0);
        let mut i = csv::import_separated(as_csv(rows, grouped)?.as_bytes(), Some(b','))?;
        i.report.format = Format::Xlsx;
        return Ok(i);
    }
    Err(ImportError::NoTaskName)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_their_formats_show_them() {
        let show = |raw: &str, id, code: Option<&str>| number(raw, &shown(id, code), false);
        assert_eq!(show("0.30000000000000004", 0, None), "0.3");
        assert_eq!(show("0.5", 9, None), "50%");
        assert_eq!(show("46328", 14, None), "2026-11-02");
        assert_eq!(show("46328.333333333336", 22, None), "2026-11-02 08:00");
        assert_eq!(number("44866", &Shown::Date, true), "2026-11-02");
        assert_eq!((show("61", 14, None), show("59", 14, None)), ("1900-03-01".into(), "1900-02-28".into()));
        assert_eq!(show("46328", 164, Some("yyyy\\-mm\\-dd;@")), "2026-11-02");
        assert_eq!(show("46328", 164, Some("[$-809]dd mmmm yyyy")), "2026-11-02");
        assert_eq!(show("1.6666666666666667", 46, None), "40h");
        assert_eq!(show("1.5", 164, Some("General\"d\"")), "1.5d");
        assert_eq!(show("-12.5", 164, Some("\"£\"#,##0.00;[Red]-\"£\"#,##0.00")), "-£12.5");
        assert_eq!(show("12.5", 164, Some("_-[$£-809]* #,##0.00_-")), "£12.5");
        assert_eq!(show("7", 164, Some("0.00E+00")), "7E+");
        for raw in ["", "x", "NaN", "inf", "1e300", "-5"] {
            for id in [0, 9, 14, 46] {
                show(raw, id, None);
            }
        }
    }

    #[test]
    fn cells_are_placed_and_escapes_read() {
        assert_eq!([column("A1"), column("AA10"), column("XFD1"), column("XFE1"), column("1")], [Some(0), Some(26), Some(16_383), None, None]);
        assert_eq!(unescaped("a_x000A_b _x005F_x0041_ _xyz"), "a\nb _x0041_ _xyz");
    }
}
