//! The settings of custom fields in an `.mpp`: a formula, what summary tasks show, and the marks
//! values are given. One block of the project's settings: its length, how many fields there are,
//! each with its place, and then for each what it has, where its texts and tests end, and those.

use std::collections::BTreeMap;

use super::bin::{f64_at, u16_at, u32_at, utf16};
use super::write::{u32s, utf16 as text16};
use crate::custom::{field_id, field_of};
use crate::model::{Compare, CustomField, FieldKind, FieldTable, Indicator, Mark, MarkColour, Project, Rollup};

/// The project's setting they are kept in, and the one that says there are any.
pub(super) const FIELDS: u32 = 0x0240_1390;
pub(super) const ANY: u32 = 0x0240_1392;

/// What a field has. A roll-up's kind is in the top half of the second byte.
const PLAIN: u32 = 0x0D;
const MARKS: u32 = 0x02;
const FORMULA: u32 = 0x10;
const LIST: u32 = 0x20;
const ROLLUP: u32 = 0x40;
const ON_SUMMARIES: u32 = 0x80;
const KIND: u32 = 12;
const LISTED: u32 = 0x1_0000;

/// Where the formula starts: after what the field has, a number no one reads, and seven ends. The
/// formula's is first; the last three are the tests' of other tasks, summary tasks and the project.
const HEAD: usize = 0x24;
/// A test: its mark, its comparison, one value, the value's type, and the value: a number.
const TEST: usize = 22;
const NUMBER: u16 = 5;
/// Fields read from a file; it has one entry each.
const MAX_FIELDS: usize = 1000;

/// Each comparison's number, 1000 more than Microsoft's published one (PjComparison).
const COMPARES: [(Compare, u32); 8] = [
    (Compare::Equals, 1005),
    (Compare::DoesNotEqual, 1006),
    (Compare::IsGreaterThan, 1001),
    (Compare::IsAtLeast, 1003),
    (Compare::IsLessThan, 1002),
    (Compare::IsAtMost, 1004),
    (Compare::Contains, 1007),
    (Compare::DoesNotContain, 1009),
];

/// The marks ProjectCraft has too, by Microsoft's published numbers (PjIndicator).
const SAME: [(u32, Mark, MarkColour); 23] = {
    use Mark::*;
    use MarkColour::*;
    [
        (1, Circle, Green),
        (2, Circle, Amber),
        (3, Circle, Red),
        (8, Circle, Blue),
        (12, Circle, Grey),
        (14, Flag, Green),
        (15, Flag, Amber),
        (16, Flag, Red),
        (19, Flag, Blue),
        (21, Flag, Grey),
        (22, Square, Green),
        (23, Square, Amber),
        (24, Square, Red),
        (37, Diamond, Green),
        (38, Diamond, Amber),
        (39, Diamond, Red),
        (43, Up, Grey),
        (44, Down, Grey),
        (54, Tick, Green),
        (55, Cross, Red),
        // Near enough: a green sphere for a lime one, and black for grey.
        (7, Circle, Green),
        (4, Circle, Grey),
        (25, Square, Grey),
    ]
};

/// The number of a mark, and whether it is that very one: else of the same shape in another colour.
pub(crate) fn mark_number(i: &Indicator) -> (u32, bool) {
    let same = SAME.iter().find(|(_, m, c)| (*m, *c) == (i.mark, i.colour));
    let shape = || SAME.iter().find(|(_, m, _)| *m == i.mark);
    same.map(|s| (s.0, true)).or_else(|| shape().map(|s| (s.0, false))).unwrap_or((1, false))
}

/// The mark of a number, and whether ProjectCraft has it: else a circle of the nearest colour.
pub(crate) fn mark_of(n: u32) -> (Mark, MarkColour, bool) {
    if let Some((_, m, c)) = SAME.iter().find(|s| s.0 == n) {
        return (*m, *c, true);
    }
    let colour = match n {
        27 | 32 | 60 => MarkColour::Green,
        28 | 33 | 53 | 59 | 61 | 63 => MarkColour::Amber,
        9 | 11 | 20 | 29 | 34 | 64 => MarkColour::Red,
        6 | 10 | 18 | 62 => MarkColour::Blue,
        _ => MarkColour::Grey,
    };
    let mark = match n {
        17 | 18 | 20 => Mark::Flag,
        26 => Mark::Square,
        _ => Mark::Circle,
    };
    (mark, colour, false)
}

/// The value of a test on a field, if it can be written.
/// lean: a number's alone, until Project's own files show how the other types' are kept.
pub(crate) fn test_value(field: CustomField, i: &Indicator) -> Option<f64> {
    (field.kind() == FieldKind::Number).then(|| i.value.trim().parse().ok()).flatten().filter(|n: &f64| n.is_finite())
}

/// The settings of a project's fields, and the `FieldID`s of those that have any.
#[derive(Default)]
pub(crate) struct Fields {
    pub(super) block: Vec<u8>,
    pub(super) ids: Vec<u32>,
}

pub(crate) fn of(p: &Project) -> Fields {
    let mut records: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    for table in [FieldTable::Task, FieldTable::Resource] {
        for (f, s) in p.fields(table) {
            let mut has = PLAIN;
            if !s.formula.is_empty() {
                has |= FORMULA | if s.formula_on_summaries { ON_SUMMARIES } else { 0 };
            }
            if !s.lookup.is_empty() && f.kind() != FieldKind::OutlineCode {
                has |= LIST | LISTED;
            }
            if let Some(r) = s.rollup {
                has |= ROLLUP | (r as u32) << KIND;
            }
            let tests: Vec<u8> = s
                .indicators
                .iter()
                .filter_map(|i| {
                    let compare = COMPARES.iter().find(|(c, _)| *c == i.compare)?.1;
                    let value = test_value(*f, i)?;
                    Some([&u32s(&[mark_number(i).0, compare, 1])[..], &NUMBER.to_le_bytes(), &value.to_le_bytes()].concat())
                })
                .flatten()
                .collect();
            if !tests.is_empty() {
                has |= MARKS;
            }
            if has == PLAIN {
                continue;
            }
            let mut formula = Vec::new();
            if !s.formula.is_empty() {
                formula = text16(&crate::formula::to_file(p, table, &s.formula));
                formula.resize(formula.len().next_multiple_of(8), 0);
            }
            let end = |tests_in: usize| u32::try_from(HEAD + formula.len() + tests.len() * tests_in).unwrap_or(u32::MAX);
            let head = u32s(&[has, u32::MAX, end(0), end(0), end(0), end(0), end(1), end(2), end(3)]);
            if let Ok(id) = u32::try_from(field_id(table, *f)) {
                records.insert(id, [&head[..], &formula, &tests, &tests, &tests].concat());
            }
        }
    }
    let (mut index, mut data) = (Vec::new(), Vec::new());
    let start = 8 + 8 * records.len();
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    for (id, r) in &records {
        index.extend(u32s(&[*id, count(start + data.len())]));
        data.extend(r);
    }
    let block = [u32s(&[count(start + data.len()), count(records.len())]), index, data].concat();
    Fields { block, ids: records.into_keys().collect() }
}

/// What a file says a field has.
struct Read {
    table: FieldTable,
    field: CustomField,
    formula: String,
    on_summaries: bool,
    rollup: Option<Rollup>,
    indicators: Vec<Indicator>,
    /// A test that can't be read or has another mark here, or other tests for summary tasks.
    unlike: bool,
}

fn read(b: &[u8], id: u32, at: usize) -> Option<Read> {
    let r = b.get(at..)?;
    let has = u32_at(r, 0)?;
    let (table, field) = field_of(i64::from(id))?;
    let ends = [2, 3, 4, 5, 6, 7, 8].map(|i| u32_at(r, 4 * i).and_then(|n| usize::try_from(n).ok()).unwrap_or(0));
    let [formula, _, _, before, tests, on_summaries, on_project] = ends;
    let text = |a: usize, b: usize| r.get(a..b).unwrap_or_default();
    let formula = if has & FORMULA != 0 { utf16(text(HEAD, formula)) } else { String::new() };
    let mut out = Read {
        table,
        field,
        formula: crate::formula::from_file(&formula),
        on_summaries: has & ON_SUMMARIES != 0,
        rollup: (has & ROLLUP != 0).then(|| usize::try_from(has >> KIND & 0xF).ok().and_then(|n| Rollup::ALL.get(n).copied())).flatten(),
        indicators: Vec::new(),
        unlike: false,
    };
    if has & MARKS != 0 {
        let own = text(before, tests);
        out.unlike = !own.len().is_multiple_of(TEST) || text(tests, on_summaries) != own || text(on_summaries, on_project) != own;
        for t in own.as_chunks::<TEST>().0.iter().take(crate::model::MAX_INDICATORS) {
            let compare = COMPARES.iter().find(|c| u32_at(t, 4) == Some(c.1)).map(|c| c.0);
            let value = f64_at(t, 14).filter(|n| n.is_finite() && u32_at(t, 8) == Some(1) && u16_at(t, 12) == Some(NUMBER));
            let (Some(compare), Some(value)) = (compare, value) else {
                // Where the next one starts can't be told.
                out.unlike = true;
                break;
            };
            let (mark, colour, same) = mark_of(u32_at(t, 0).unwrap_or(0));
            out.unlike |= !same;
            out.indicators.push(Indicator { compare, value: value.to_string(), mark, colour });
        }
        out.unlike |= own.len() / TEST > out.indicators.len();
    }
    Some(out)
}

/// The fields with something that couldn't be kept as it is, by what it was.
#[derive(Default)]
pub(super) struct Unread {
    pub formulas: Vec<String>,
    pub rollups: Vec<String>,
    pub marks: Vec<String>,
}

/// Gives a project's fields the settings its file has, once they have their names, lists and values.
pub(super) fn apply(p: &mut Project, block: &[u8]) -> Unread {
    let mut out = Unread::default();
    let count = u32_at(block, 4).and_then(|n| usize::try_from(n).ok()).unwrap_or(0).min(MAX_FIELDS);
    let entries = block.get(8..).unwrap_or_default().as_chunks::<8>().0.iter().take(count);
    let all: Vec<Read> = entries.filter_map(|e| read(block, u32_at(e, 0)?, u32_at(e, 4).and_then(|n| usize::try_from(n).ok())?)).collect();
    for r in &all {
        if r.rollup.is_some() && (r.table == FieldTable::Resource || p.set_rollup(r.field, r.rollup).is_err()) {
            out.rollups.push(r.field.to_string());
        }
        let set = r.indicators.is_empty() || p.set_indicators_in(r.table, r.field, r.indicators.clone()).is_ok();
        if r.unlike || !set {
            out.marks.push(r.field.to_string());
        }
    }
    // A formula can read another's field, and only one that isn't yet reading it.
    for r in all.iter().filter(|r| !r.formula.is_empty()) {
        if p.set_formula_in(r.table, r.field, &r.formula, r.on_summaries).is_err() {
            out.formulas.push(r.field.to_string());
        }
    }
    out
}
