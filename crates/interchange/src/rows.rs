//! Rows as text for the system's clipboard: tab-separated, as every spreadsheet copies and pastes
//! them, with the headings and guards a CSV has.

use crate::ImportError;
use crate::csv::{Reader, import_separated};
use crate::csv_export::{Cells, free_text, guard};
use crate::model::{Project, Schedule};
use crate::table::SheetColumn;

/// The rows (0-based) as text: the headings, then a line each.
pub fn rows_text(p: &Project, schedule: Option<&Schedule>, rows: &[usize], columns: &[SheetColumn]) -> String {
    let cells = Cells::new(p, schedule);
    let mut lines = vec![["ID", "Task Name"].into_iter().chain(columns.iter().map(|c| c.name())).collect::<Vec<_>>().join("\t")];
    for &row in rows {
        // A tab or a line break in a cell would start another.
        let one = |text: &str| text.replace(['\t', '\r', '\n'], " ");
        let mut line = vec![row.saturating_add(1).to_string(), one(&guard(cells.sheet.name(row).to_owned()))];
        line.extend(columns.iter().map(|c| {
            let text = cells.text(row, *c);
            one(&if free_text(*c) { guard(text) } else { text.into() })
        }));
        lines.push(line.join("\t"));
    }
    lines.push(String::new());
    lines.join("\r\n")
}

/// The tasks text from the clipboard holds, as a plan of their own: with a `Task Name` heading,
/// read as a CSV is; without, a task for each line, named by its first cell with anything in it.
/// Predecessors are kept only when the lines are numbered from 1, or not at all: other numbers are
/// rows of the plan they came from.
pub fn rows_from_text(text: &str) -> Result<Project, ImportError> {
    let first = text.lines().next().unwrap_or("");
    let tabbed = first.contains('\t').then_some(b'\t');
    match import_separated(text.as_bytes(), tabbed) {
        Ok(i) => {
            let mut p = i.project;
            let mut reader = Reader::new(text, tabbed.unwrap_or(b','));
            let headings = reader.record(crate::csv::MAX_COLUMNS).map(|r| r.0).unwrap_or_default();
            let first = reader.record(crate::csv::MAX_COLUMNS).map(|r| r.0).unwrap_or_default();
            let id = headings.iter().position(|h| h.trim().eq_ignore_ascii_case("id")).and_then(|i| first.get(i));
            if id.is_some_and(|id| id.trim() != "1") {
                p.tasks.iter_mut().for_each(|t| t.preds.clear());
            }
            Ok(p)
        }
        Err(ImportError::NoTaskName) => {
            let mut p = Project::new("", crate::model::Date::EPOCH);
            let mut reader = Reader::new(text, b'\t');
            while let Some((cells, _)) = reader.record(crate::csv::MAX_COLUMNS) {
                let Some(name) = cells.iter().map(|c| c.trim()).find(|c| !c.is_empty()) else { continue };
                let day = p.minutes_per_day();
                p.add_task(crate::csv_export::unguard(name), day).map_err(|_| ImportError::TooManyTasks)?;
            }
            Ok(p)
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Table;

    #[test]
    fn rows_copy_out_and_read_back() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for n in ["Brief", "=Survey\tof \"it\"", "Move"] {
            p.add_task(n, 960).unwrap();
        }
        let s = crate::model::schedule(&p).unwrap();
        let text = rows_text(&p, Some(&s), &[0, 1], &Table::Entry.columns(&p));
        assert!(
            text.starts_with("ID\tTask Name\tTask Mode\tDuration\t") && text.contains("\r\n2\t'=Survey of \"it\"\tAuto Scheduled\t2d\t"),
            "{text}"
        );
        let back = rows_from_text(&text).unwrap();
        assert_eq!(back.tasks.iter().map(|t| (t.name.as_str(), t.duration)).collect::<Vec<_>>(), [("Brief", 960), ("=Survey of \"it\"", 960)]);
    }

    #[test]
    fn text_files_round_trip_and_unicode_text_reads() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        p.add_task("Dig, \"deep\"; naïve", 960).unwrap();
        let text = crate::export(crate::Format::Txt, &p, None).unwrap().text();
        assert!(text.contains("\tTask Name\tDuration"));
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain(text.trim_start_matches('\u{FEFF}').encode_utf16().flat_map(u16::to_le_bytes)).collect();
        for bytes in [text.as_bytes(), &wide] {
            let back = crate::import(crate::Format::Txt, bytes).unwrap().project;
            assert_eq!((back.tasks[0].name.as_str(), back.tasks[0].duration), ("Dig, \"deep\"; naïve", 960));
        }
        assert!(crate::import(crate::Format::Txt, &[0xFF, 0xFE, 0x00, 0xD8]).is_err());
    }

    #[test]
    fn plain_lines_and_a_spreadsheets_table_become_tasks() {
        let names = |t: &str| rows_from_text(t).unwrap().tasks.iter().map(|t| (t.name.clone(), t.preds.len())).collect::<Vec<_>>();
        let of = |list: &[(&str, usize)]| list.iter().map(|(n, k)| ((*n).to_owned(), *k)).collect::<Vec<_>>();
        assert_eq!(names("Dig\r\n\r\n\tPour, then wait\n"), of(&[("Dig", 0), ("Pour, then wait", 0)]));
        assert_eq!(names("Task Name\tPredecessors\nDig\t\nPour\t1\n"), of(&[("Dig", 0), ("Pour", 1)]));
        assert_eq!(names("ID\tTask Name\tPredecessors\n4\tDig\t\n5\tPour\t1\n"), of(&[("Dig", 0), ("Pour", 0)]));
        assert_eq!(names(""), of(&[]));
    }
}
