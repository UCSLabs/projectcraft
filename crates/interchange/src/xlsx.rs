//! Excel workbook export (`.xlsx`), by the published Office Open XML standard (ECMA-376): sheets
//! for the tasks (a table's columns, as CSV has them), the resources and the assignments. Dates,
//! money, percentages, hours and days are numbers a spreadsheet can add up; every other cell is
//! text, held as a string, which a spreadsheet never runs as a formula. Summary tasks are bold and
//! their subtasks grouped under them; names are indented as in the sheet.

use std::fmt::Write as _;

use crate::csv_export::{Cells, free_text};
use crate::model::{Currency, Date, Project, ResourceType, Schedule, duration_text};
use crate::mspdi_export::Escaped;
use crate::table::SheetColumn;
use crate::zip;

/// The longest text written: a cell holds 32,767 characters, and escaping makes one at most seven.
const MAX_TEXT: usize = 32_767 / 7;
/// The units a duration or work is shown in, each a number format of its own.
const UNITS: [&str; 5] = ["mo", "m", "h", "d", "w"];

/// How a cell's number shows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    Plain,
    Date,
    Percent,
    Money,
    /// Days, hours and so on: one of [`UNITS`].
    Unit(usize),
}

enum Cell {
    Text(String),
    /// Its digits, as written.
    Number(String, Shown),
}

/// A cell's text as a number where it is one: a date, a percentage, an amount of money, or a
/// length of time.
fn typed(text: String, currency: &Currency) -> Cell {
    let plain = |t: &str| {
        let digits = t.strip_prefix('-').unwrap_or(t);
        let ok = digits.starts_with(|c: char| c.is_ascii_digit()) && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
        ok && digits.matches('.').count() <= 1 && !digits.ends_with('.') && digits.len() <= 17
    };
    if text.is_empty() {
        return Cell::Text(text);
    }
    if plain(&text) {
        return Cell::Number(text, Shown::Plain);
    }
    // Day 60 is 29 February 1900, which never was: a spreadsheet's dates are sound after it.
    if let Some(day) = text.parse::<Date>().ok().and_then(|d| Some(d.days_since(Date::from_ymd(1899, 12, 30)?))).filter(|n| *n > 60) {
        return Cell::Number(day.to_string(), Shown::Date);
    }
    if let Some(n) = text.strip_suffix('%').filter(|n| plain(n)).and_then(|n| n.parse::<f64>().ok()) {
        return Cell::Number((n / 100.0).to_string(), Shown::Percent);
    }
    let unit = UNITS.iter().enumerate().find_map(|(i, u)| Some((i, text.strip_suffix(u)?)));
    if let Some((i, n)) = unit.filter(|(_, n)| plain(n)) {
        return Cell::Number(n.to_owned(), Shown::Unit(i));
    }
    let (sign, amount) = text.strip_prefix('-').map_or(("", text.as_str()), |rest| ("-", rest));
    if let Ok(minor) = currency.parse(amount) {
        let bare = Currency { symbol: String::new(), ..currency.clone() }.format(minor).replace(',', "");
        if plain(&bare) {
            return Cell::Number(format!("{sign}{bare}"), Shown::Money);
        }
    }
    Cell::Text(text)
}

/// The cell formats used, each made once: the number format, bold, and a name's indent.
#[derive(Default)]
struct Styles(Vec<(Option<Shown>, bool, u32)>);

impl Styles {
    fn index(&mut self, style: (Option<Shown>, bool, u32)) -> usize {
        // 0 is the plain style every workbook has.
        if style == (None, false, 0) {
            return 0;
        }
        let at = self.0.iter().position(|s| *s == style).unwrap_or_else(|| {
            self.0.push(style);
            self.0.len() - 1
        });
        at.saturating_add(1)
    }

    fn xml(&self, currency: &Currency) -> String {
        // The currency's symbol is text of the owner's: quoted, with nothing that ends the quote.
        let symbol: String = currency.symbol.chars().filter(|c| !matches!(c, '"' | '\\')).collect();
        let places = if currency.digits == 0 { String::new() } else { format!(".{}", "0".repeat(currency.digits.min(10) as usize)) };
        let quoted = |s: &str| if s.is_empty() { String::new() } else { format!("\"{s}\"") };
        // The space is quoted with the symbol, so nothing reads it as a scale.
        let amount = match currency.position {
            crate::model::SymbolPosition::Before => format!("\"{symbol}\"#,##0{places}"),
            crate::model::SymbolPosition::After => format!("#,##0{places}{}", quoted(&symbol)),
            crate::model::SymbolPosition::BeforeWithSpace => format!("{}#,##0{places}", quoted(&format!("{symbol} "))),
            crate::model::SymbolPosition::AfterWithSpace => format!("#,##0{places}{}", quoted(&format!(" {symbol}"))),
        };
        let mut formats = vec!["yyyy\\-mm\\-dd".to_owned(), format!("{amount};-{amount}")];
        formats.extend(UNITS.iter().map(|u| format!("General\"{u}\"")));
        let mut out = String::from("<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">");
        let _ = write!(out, "<numFmts count=\"{}\">", formats.len());
        for (i, f) in formats.iter().enumerate() {
            let _ = write!(out, "<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + i, escaped(f));
        }
        out.push_str("</numFmts><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>");
        out.push_str(
            "<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>",
        );
        out.push_str("<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>");
        out.push_str("<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>");
        let _ = write!(out, "<cellXfs count=\"{}\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>", self.0.len() + 1);
        for (shown, bold, indent) in &self.0 {
            let number = match shown {
                None | Some(Shown::Plain) => 0,
                Some(Shown::Percent) => 9,
                Some(Shown::Date) => 164,
                Some(Shown::Money) => 165,
                Some(Shown::Unit(i)) => 166 + i,
            };
            let _ = write!(
                out,
                "<xf numFmtId=\"{number}\" fontId=\"{}\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\"",
                u8::from(*bold)
            );
            if *indent > 0 {
                let _ = write!(out, " applyAlignment=\"1\"><alignment horizontal=\"left\" indent=\"{indent}\"/></xf>");
            } else {
                out.push_str("/>");
            }
        }
        out.push_str("</cellXfs></styleSheet>");
        out
    }
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let _ = Escaped(&mut out).write_str(text);
    out
}

/// A cell's name: A1, B1 … AA1.
fn name(column: usize, row: usize) -> String {
    let (mut letters, mut n) = (Vec::new(), column.saturating_add(1));
    while n > 0 {
        n -= 1;
        letters.push(char::from(b'A' + u8::try_from(n % 26).unwrap_or(0)));
        n /= 26;
    }
    format!("{}{row}", letters.iter().rev().collect::<String>())
}

/// One sheet being written, a row at a time.
struct Sheet {
    rows: String,
    row: usize,
    widths: Vec<usize>,
}

/// How a row stands out: bold, its outline level, and its name's column and indent.
#[derive(Clone, Copy, Default)]
struct Row {
    bold: bool,
    level: u32,
    indent: Option<(usize, u32)>,
}

impl Sheet {
    fn new(headings: &[&str], styles: &mut Styles) -> Sheet {
        let mut s = Sheet { rows: String::new(), row: 0, widths: vec![8; headings.len()] };
        s.add(headings.iter().map(|h| Cell::Text((*h).to_owned())).collect(), Row { bold: true, ..Row::default() }, styles);
        s
    }

    fn add(&mut self, cells: Vec<Cell>, how: Row, styles: &mut Styles) {
        self.row = self.row.saturating_add(1);
        let _ = write!(self.rows, "<row r=\"{}\"", self.row);
        if how.level > 0 {
            // A spreadsheet groups rows seven deep at most.
            let _ = write!(self.rows, " outlineLevel=\"{}\"", how.level.min(7));
        }
        self.rows.push('>');
        for (i, cell) in cells.into_iter().enumerate() {
            let at = name(i, self.row);
            let length = match &cell {
                Cell::Text(t) if t.is_empty() => continue,
                Cell::Text(t) => {
                    let indent = how.indent.filter(|(column, _)| *column == i).map_or(0, |(_, n)| n.min(15));
                    let style = styles.index((None, how.bold, indent));
                    // `_x0041_` would be read as an escape for a letter: the underscore is escaped itself.
                    let text: String = t.chars().take(MAX_TEXT).collect::<String>().replace("_x", "_x005F_x");
                    let _ = write!(self.rows, "<c r=\"{at}\" s=\"{style}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">");
                    let _ = Escaped(&mut self.rows).write_str(&text);
                    self.rows.push_str("</t></is></c>");
                    t.chars().count().saturating_add(indent as usize * 2)
                }
                Cell::Number(n, shown) => {
                    let style = styles.index((Some(*shown), how.bold, 0));
                    let _ = write!(self.rows, "<c r=\"{at}\" s=\"{style}\"><v>{n}</v></c>");
                    n.len().max(if *shown == Shown::Date { 10 } else { 0 }).saturating_add(if *shown == Shown::Money { 4 } else { 1 })
                }
            };
            if let Some(w) = self.widths.get_mut(i) {
                *w = (*w).max(length.min(58));
            }
        }
        self.rows.push_str("</row>");
    }

    fn xml(&self) -> Vec<u8> {
        let mut out = String::with_capacity(self.rows.len() + 1_000);
        out.push_str(HEAD);
        out.push_str(
            "<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetPr><outlinePr summaryBelow=\"0\"/></sheetPr>",
        );
        out.push_str("<sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews>");
        out.push_str("<sheetFormatPr defaultRowHeight=\"15\" outlineLevelRow=\"7\"/><cols>");
        for (i, w) in (1usize..).zip(&self.widths) {
            let _ = write!(out, "<col min=\"{i}\" max=\"{i}\" width=\"{}\" customWidth=\"1\"/>", w.saturating_add(2));
        }
        out.push_str("</cols><sheetData>");
        out.push_str(&self.rows);
        out.push_str("</sheetData></worksheet>");
        out.into_bytes()
    }
}

const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const TYPES: &str = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/><Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet2.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/><Override PartName=\"/xl/worksheets/sheet3.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/></Types>";
const RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>";
const WORKBOOK: &str = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Tasks\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"Resources\" sheetId=\"2\" r:id=\"rId2\"/><sheet name=\"Assignments\" sheetId=\"3\" r:id=\"rId3\"/></sheets></workbook>";
const WORKBOOK_RELS: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet2.xml\"/><Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet3.xml\"/><Relationship Id=\"rId4\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>";

/// The plan as a workbook, its tasks with `columns` after ID and Task Name; `None` past 4 GB.
pub(crate) fn export(p: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn]) -> Option<Vec<u8>> {
    let p = &*p.with_short_labels();
    let mut styles = Styles::default();
    let money = &p.currency;
    let number = |n: usize| Cell::Number(n.to_string(), Shown::Plain);

    let cells = Cells::new(p, schedule);
    let mut headings = vec!["ID", "Task Name"];
    headings.extend(columns.iter().map(|c| c.name()));
    let mut tasks = Sheet::new(&headings, &mut styles);
    for row in 0..cells.sheet.len() {
        let mut line = vec![number(row.saturating_add(1)), Cell::Text(cells.sheet.name(row).to_owned())];
        for &c in columns {
            let text = cells.text(row, c);
            line.push(if free_text(c) { Cell::Text(text) } else { typed(text, money) });
        }
        let level = cells.sheet.level(row).saturating_sub(1);
        tasks.add(line, Row { bold: cells.sheet.is_summary(row), level, indent: Some((1, level)) }, &mut styles);
    }

    let (headings, rows) = crate::report::resources(p, schedule);
    let mut resources = Sheet::new(&headings, &mut styles);
    for (row, r) in rows.into_iter().zip(&p.resources) {
        // The name, labels and group are the owner's text, and so is the label after a material's quantity.
        let text = |i: usize| (1..=5).contains(&i) || (i == 10 && r.kind != ResourceType::Work);
        let line = row.into_iter().enumerate().map(|(i, t)| if text(i) { Cell::Text(t) } else { typed(t, money) }).collect();
        resources.add(line, Row::default(), &mut styles);
    }

    let headings = ["Task ID", "Task Name", "Resource Name", "Units", "Work", "Start", "Finish", "Cost"];
    let mut assignments = Sheet::new(&headings, &mut styles);
    let rows: std::collections::HashMap<_, _> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, (i, t))).collect();
    let mut list: Vec<_> = p.assignments.iter().filter_map(|a| rows.get(&a.task).map(|(i, t)| (*i, *t, a))).collect();
    list.sort_by_key(|(i, ..)| *i);
    for (i, t, a) in list {
        let Ok(r) = p.resource(a.resource) else { continue };
        let own = schedule.and_then(|s| s.assignments.get(&(a.task, a.resource))).map(|(f, l)| (f.date, l.date));
        let dates = own.or_else(|| schedule.and_then(|s| s.tasks.get(&a.task)).map(|d| (d.start, d.finish)));
        let date = |d: Option<Date>| typed(d.map_or_else(String::new, |d| d.to_string()), money);
        let work = r.kind == ResourceType::Work;
        let units = p.units_text_full(a);
        let line = vec![
            number(i.saturating_add(1)),
            Cell::Text(t.name.clone()),
            Cell::Text(r.name.clone()),
            if work { typed(units, money) } else { Cell::Text(units) },
            if work { typed(duration_text(a.work, p.options.work_unit, &p.options), money) } else { Cell::Text(String::new()) },
            date(dates.map(|d| d.0)),
            date(dates.map(|d| d.1)),
            typed(money.format(p.assignment_cost(a, schedule)), money),
        ];
        assignments.add(line, Row::default(), &mut styles);
    }

    let part = |xml: &str| format!("{HEAD}{xml}").into_bytes();
    zip::stored(&[
        ("[Content_Types].xml", part(TYPES)),
        ("_rels/.rels", part(RELS)),
        ("xl/workbook.xml", part(WORKBOOK)),
        ("xl/_rels/workbook.xml.rels", part(WORKBOOK_RELS)),
        ("xl/styles.xml", part(&styles.xml(money))),
        ("xl/worksheets/sheet1.xml", tasks.xml()),
        ("xl/worksheets/sheet2.xml", resources.xml()),
        ("xl/worksheets/sheet3.xml", assignments.xml()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(text: &str) -> String {
        match typed(text.to_owned(), &Currency::new("GBP", None, None).unwrap()) {
            Cell::Text(t) => format!("text {t}"),
            Cell::Number(n, s) => {
                let kind = match s {
                    Shown::Plain => "plain",
                    Shown::Date => "date",
                    Shown::Percent => "percent",
                    Shown::Money => "money",
                    Shown::Unit(i) => UNITS[i],
                };
                format!("{kind} {n}")
            }
        }
    }

    #[test]
    fn a_currency_s_symbol_goes_where_the_plan_has_it() {
        use crate::model::SymbolPosition;
        for (position, want) in SymbolPosition::ALL.into_iter().zip(["\"£\"#,##0.00", "#,##0.00\"£\"", "\"£ \"#,##0.00", "#,##0.00\" £\""]) {
            let xml = Styles::default().xml(&Currency { position, ..Currency::default() });
            let want = format!("formatCode=\"{}\"", escaped(&format!("{want};-{want}")));
            assert!(xml.contains(&want), "{want} in {xml}");
        }
    }

    #[test]
    fn values_become_numbers_and_the_rest_stays_text() {
        for (text, want) in [
            ("2026-11-02", "date 46328"),
            ("1900-01-05", "text 1900-01-05"),
            ("45%", "percent 0.45"),
            ("£1,234.50", "money 1234.50"),
            ("-£585.00", "money -585.00"),
            ("16h", "h 16"),
            ("1.5d", "d 1.5"),
            ("-2d", "d -2"),
            ("3mo", "mo 3"),
            ("2ed", "text 2ed"),
            ("3d?", "text 3d?"),
            ("500", "plain 500"),
            ("0.97", "plain 0.97"),
            ("Yes", "text Yes"),
            ("=1+1", "text =1+1"),
            ("", "text "),
        ] {
            assert_eq!(show(text), want, "{text}");
        }
    }

    #[test]
    fn cells_are_named_past_z() {
        assert_eq!([0, 25, 26, 701, 702].map(|c| name(c, 3)), ["A3", "Z3", "AA3", "ZZ3", "AAA3"].map(String::from));
    }
}
