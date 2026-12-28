//! The settings of custom fields in an `.mpp`: a formula, what summary tasks show, and the marks
//! values are given. One block of the project's settings: its length, how many fields there are,
//! each with its place, and then for each what it has, where its texts and tests end, and those.

use std::collections::BTreeMap;

use super::bin::{f64_at, u16_at, u32_at, utf16};
use super::write::{u32s, utf16 as text16};
use crate::custom::{field_id, field_of};
use crate::model::{Compare, CustomField, FieldKind, FieldTable, FieldValue, Indicator, Mark, MarkColour, Project, Rollup};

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
/// A test's values: each has a 1 and its type before it.
const DURATION: u16 = 0x03;
const NUMBER: u16 = 0x05;
const TEXT: u16 = 0x08;
const FLAG: u16 = 0x0B;
const DATE: u16 = 0x13;
/// With none, or not known to have one.
const ANY_VALUE: u32 = 1011;
/// Fields read from a file; it has one entry each.
const MAX_FIELDS: usize = 1000;

/// Each comparison's number, 1000 more than Microsoft's published one (PjComparison).
const COMPARES: [(Compare, u32); 10] = [
    (Compare::Equals, 1005),
    (Compare::DoesNotEqual, 1006),
    (Compare::IsGreaterThan, 1001),
    (Compare::IsAtLeast, 1003),
    (Compare::IsLessThan, 1002),
    (Compare::IsAtMost, 1004),
    (Compare::Contains, 1007),
    (Compare::DoesNotContain, 1009),
    // With two values.
    (Compare::IsWithin, 1000),
    (Compare::IsNotWithin, 1008),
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

/// The value of a test on a field with its type, and as it reads back; none if it can't be written.
/// lean: none for a code's, for no value, or for a part of what a field but a text shows.
pub(crate) fn test_value(p: &Project, field: CustomField, i: &Indicator) -> Option<(Vec<u8>, String)> {
    if !i.compare.is_range() {
        return one_value(p, field, i.compare, &i.value);
    }
    let (from, to) = Compare::ends(&i.value)?;
    // A date from its day's start to its day's end.
    let of = |compare, text: &str| one_value(p, field, compare, text);
    let (from, to) = (of(Compare::IsAtLeast, from)?, of(Compare::IsAtMost, to)?);
    Some(([from.0, 1u32.to_le_bytes().to_vec(), to.0].concat(), format!("{}; {}", from.1, to.1)))
}

fn one_value(p: &Project, field: CustomField, compare: Compare, text: &str) -> Option<(Vec<u8>, String)> {
    let of = |kind: u16, value: &[u8]| [&kind.to_le_bytes()[..], value].concat();
    let typed = text.trim();
    match field.kind() {
        FieldKind::Number => return typed.parse().ok().filter(|n: &f64| n.is_finite()).map(|n| (of(NUMBER, &n.to_le_bytes()), n.to_string())),
        FieldKind::Text => return (!text.is_empty()).then(|| (of(TEXT, &text16(text)), text.to_owned())),
        FieldKind::OutlineCode => return None,
        _ if typed.is_empty() || matches!(compare, Compare::Contains | Compare::DoesNotContain) => return None,
        _ => {}
    }
    let value = p.parse_field(field, typed).ok()?;
    let bytes = match &value {
        None | Some(FieldValue::Yes) if field.kind() == FieldKind::Flag => {
            return Some((of(FLAG, &u16::from(value.is_some()).to_le_bytes()), if value.is_some() { "Yes" } else { "No" }.to_owned()));
        }
        Some(FieldValue::Cost(n)) => of(NUMBER, &crate::mspdi_export::cost(*n, p.currency.digits).parse::<f64>().ok()?.to_le_bytes()),
        Some(FieldValue::Duration(m, unit)) => {
            let tenths = u32::try_from(m.saturating_mul(10)).ok()?;
            of(DURATION, &[&tenths.to_le_bytes()[..], &u16::from(crate::mspdi_export::format_code(*unit)).to_le_bytes()].concat())
        }
        Some(FieldValue::Date(d)) => {
            // Ours is of the day, Project's of the minute: the day's start or end, whichever says the same.
            let time = match compare {
                Compare::IsLessThan | Compare::IsAtLeast => "00:00",
                Compare::IsGreaterThan | Compare::IsAtMost => "23:59",
                _ if field.kind() == FieldKind::Finish => "17:00",
                _ => "08:00",
            };
            of(DATE, &super::write::date_number(&format!("{d}T{time}:00"))?.to_le_bytes())
        }
        _ => return None,
    };
    Some((bytes, p.field_text(value.as_ref()?)))
}

/// A value of a test on a field, if it is of the field's type, and how long it is.
fn value_at(p: &Project, field: CustomField, b: &[u8]) -> Option<(Option<String>, usize)> {
    if u32_at(b, 0)? != 1 {
        return None;
    }
    let (kind, b) = (u16_at(b, 4)?, b.get(6..)?);
    let as_file = |value: String, format: Option<i64>| {
        let read = crate::custom::FileValue { value, format, ..Default::default() }.value_of(p, field).0?;
        Some(p.field_text(&read))
    };
    let own = field.kind();
    let (value, size) = match kind {
        DURATION => {
            let (tenths, unit) = (u32_at(b, 0)?, u16_at(b, 4)?);
            let text = format!("PT{}M{}S", tenths / 10, tenths % 10 * 6);
            ((own == FieldKind::Duration).then(|| as_file(text, Some(unit.into()))).flatten(), 6)
        }
        NUMBER => {
            let n = f64_at(b, 0)?;
            let value = match own {
                FieldKind::Number if n.is_finite() => Some(n.to_string()),
                FieldKind::Cost if n.is_finite() => as_file(n.to_string(), None),
                _ => None,
            };
            (value, 8)
        }
        TEXT => {
            let text = utf16(b);
            let size = 2 * (text.encode_utf16().count() + 1);
            ((own == FieldKind::Text).then_some(text), size)
        }
        FLAG => ((own == FieldKind::Flag).then_some(if u16_at(b, 0)? != 0 { "Yes" } else { "No" }.to_owned()), 2),
        DATE => {
            let day = super::bin::stamp_at(b, 0).map(|s| s.date_at(""));
            let dated = matches!(own, FieldKind::Date | FieldKind::Start | FieldKind::Finish);
            (day.filter(|_| dated).and_then(|d| as_file(d.trim_end_matches('T').to_owned(), None)), 4)
        }
        _ => return None,
    };
    Some((value, 6 + size))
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
            let tests = |list: &[Indicator]| -> Vec<u8> {
                let test = |i: &Indicator| {
                    let compare = COMPARES.iter().find(|(c, _)| *c == i.compare)?.1;
                    let value = test_value(p, *f, i)?.0;
                    Some([&u32s(&[mark_number(i).0, compare, 1])[..], &value].concat())
                };
                list.iter().filter_map(test).flatten().collect()
            };
            let on_summaries = tests(s.summary_indicators.as_ref().unwrap_or(&s.indicators));
            let tests = tests(&s.indicators);
            if !tests.is_empty() || !on_summaries.is_empty() {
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
            let end = |tests: usize| u32::try_from(HEAD + formula.len() + tests).unwrap_or(u32::MAX);
            let (own, both) = (tests.len(), tests.len() + on_summaries.len());
            let head = u32s(&[has, u32::MAX, end(0), end(0), end(0), end(0), end(own), end(both), end(both + own)]);
            if let Ok(id) = u32::try_from(field_id(table, *f)) {
                records.insert(id, [&head[..], &formula, &tests, &on_summaries, &tests].concat());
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
    summary_indicators: Option<Vec<Indicator>>,
    /// A test that can't be read or has another mark here, or other tests for the project itself.
    unlike: bool,
}

fn read(p: &Project, b: &[u8], id: u32, at: usize) -> Option<Read> {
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
        summary_indicators: None,
        unlike: false,
    };
    if has & MARKS != 0 {
        let (own, theirs, whole) = (text(before, tests), text(tests, on_summaries), text(on_summaries, on_project));
        let mut list = |b| {
            let (list, unlike) = tests_at(p, field, b);
            out.unlike |= unlike;
            list
        };
        let (indicators, summaries) = (list(own), (theirs != own && table == FieldTable::Task).then(|| list(theirs)));
        (out.indicators, out.summary_indicators) = (indicators, summaries);
        out.unlike |= whole != own && whole != theirs;
    }
    Some(out)
}

/// A list of tests, and whether there is one that can't be read or has another mark here.
fn tests_at(p: &Project, field: CustomField, mut rest: &[u8]) -> (Vec<Indicator>, bool) {
    let (mut out, mut unlike) = (Vec::new(), false);
    while let (Some(mark), Some(number)) = (u32_at(rest, 0), u32_at(rest, 4)) {
        let mut values = rest.get(8..).unwrap_or_default();
        let first = if number == ANY_VALUE { None } else { value_at(p, field, values) };
        let Some((mut value, size)) = first else { break };
        values = values.get(size..).unwrap_or_default();
        let compare = COMPARES.iter().find(|c| c.1 == number).map(|c| c.0);
        if compare.is_some_and(Compare::is_range) {
            let Some((to, size)) = value_at(p, field, values) else { break };
            values = values.get(size..).unwrap_or_default();
            value = value.zip(to).map(|(from, to)| format!("{from}; {to}"));
        }
        rest = values;
        let (Some(compare), Some(value)) = (compare, value) else {
            // Not one ProjectCraft has; those after it are read all the same.
            unlike = true;
            continue;
        };
        let (mark, colour, same) = mark_of(mark);
        unlike |= !same;
        if out.len() < crate::model::MAX_INDICATORS {
            out.push(Indicator { compare, value, mark, colour });
        } else {
            unlike = true;
        }
    }
    // Where the next one starts couldn't be told.
    (out, unlike || !rest.is_empty())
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
    let all: Vec<Read> = entries.filter_map(|e| read(p, block, u32_at(e, 0)?, u32_at(e, 4).and_then(|n| usize::try_from(n).ok())?)).collect();
    for r in &all {
        if r.rollup.is_some() && (r.table == FieldTable::Resource || p.set_rollup(r.field, r.rollup).is_err()) {
            out.rollups.push(r.field.to_string());
        }
        let set = r.indicators.is_empty() || p.set_indicators_in(r.table, r.field, r.indicators.clone()).is_ok();
        let set = set && (r.summary_indicators.is_none() || p.set_summary_indicators(r.field, r.summary_indicators.clone()).is_ok());
        if r.unlike || !set {
            out.marks.push(r.field.to_string());
        }
    }
    // A formula can read another's field, and only one that isn't yet reading it.
    for r in all.iter().filter(|r| !r.formula.is_empty()) {
        if p.set_kept_formula(r.table, r.field, &r.formula, r.on_summaries).is_err() {
            out.formulas.push(r.field.to_string());
        }
    }
    out
}
