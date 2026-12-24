//! Outline codes and their value tables (layout spec §12b), as Project XML has them. A task's value
//! names a row of the table by GUID, and each row names the list it is in, so a list is the field's
//! whose definition names it, or whose values are in it.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::bin::{Table, i32_at, u16_at, u32_at};
use super::xml_out::Out;
use super::{Storage, Version};
use crate::custom::field_id;
use crate::model::{CustomField, FieldKind, FieldTable};

/// Field ID prefix, and the fields of a value: its description and text.
const CODE: u32 = 0x1640_0000;
const DESCRIPTION: u32 = CODE | 0x08;
const TEXT: u32 = CODE | 0x16;

type Guid = [u8; 16];

/// The project's setting with each list's separators.
pub(super) const RULES: u32 = 0x0240_138C;
/// The size of a custom field's definition, and where the GUID of its list is in it.
pub(super) const DEFINITION: usize = 88;
pub(super) const LIST_AT: usize = 0x24;
/// The list the table's own first row is in.
pub(super) const NO_LIST: Guid = [0x7E, 0x8B, 0xCB, 0xA0, 0x8C, 0x2A, 0x6D, 0x43, 0, 0, 0, 0, 0, 0, 0, 0xFF];
/// Levels of a code read: more than Project has.
const MAX_LEVELS: usize = 100;

fn guid_at(b: &[u8], at: usize) -> Option<Guid> {
    b.get(at..)?.first_chunk().copied()
}

fn guid_text(g: &Guid) -> String {
    let hex = |b: &[u8]| b.iter().map(|v| format!("{v:02x}")).collect::<String>();
    let (a, rest) = g.split_at(4);
    let (b, rest) = rest.split_at(2);
    let (c, rest) = rest.split_at(2);
    let (d, e) = rest.split_at(2);
    let back = |s: &[u8]| hex(&s.iter().rev().copied().collect::<Vec<_>>());
    format!("{}-{}-{}-{}-{}", back(a), back(b), back(c), hex(d), hex(e))
}

/// The bytes of a GUID as text; none if it isn't one.
pub(super) fn guid_bytes(text: &str) -> Option<Guid> {
    let digits: Vec<u8> = text.chars().filter(|c| *c != '-').map(|c| c.to_digit(16).and_then(|d| u8::try_from(d).ok())).collect::<Option<_>>()?;
    let mut g: Guid = digits.as_chunks::<2>().0.iter().map(|p| p.iter().fold(0, |a, d| (a << 4) | d)).collect::<Vec<u8>>().try_into().ok()?;
    let (a, rest) = g.split_at_mut(4);
    let (b, rest) = rest.split_at_mut(2);
    let (c, _) = rest.split_at_mut(2);
    a.reverse();
    b.reverse();
    c.reverse();
    (digits.len() == 32).then_some(g)
}

/// The list each field's definition names (layout §12): after the names and two more blocks, a
/// record a field.
fn defined(t: &Table) -> Vec<(u32, Guid)> {
    let Some(b) = t.props.get(&0x0440_0001) else { return Vec::new() };
    let mut at = 0usize;
    for _ in 0..3 {
        let Some(next) = u32_at(b, at).and_then(|n| at.checked_add(usize::try_from(n).ok()?)?.checked_add(4)) else { return Vec::new() };
        at = next;
    }
    let Some(records) = at.checked_add(8).and_then(|at| b.get(at..)) else { return Vec::new() };
    let count = u32_at(b, at).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let list = |r: &[u8; DEFINITION]| Some((u32_at(r, 0)?, guid_at(r, LIST_AT).filter(|g| *g != Guid::default() && *g != NO_LIST)?));
    records.as_chunks::<DEFINITION>().0.iter().take(count).filter_map(list).collect()
}

/// A level of a code: its kind, what follows it and its length, as Project XML numbers them.
type Level = (u32, char, u32);

/// The levels of a code from here: twelve bytes each.
fn levels(b: &[u8], count: usize) -> Vec<Level> {
    let level = |r: &[u8; 12]| {
        let separator = u32_at(r, 4).and_then(char::from_u32).filter(|c| !c.is_control()).unwrap_or('.');
        // The lists of numbers, dates and the like have kinds of their own: any characters here.
        (u16_at(r, 0).filter(|k| *k <= 3).unwrap_or(3).into(), separator, u16_at(r, 2).unwrap_or(0).into())
    };
    b.as_chunks::<12>().0.iter().take(count.min(MAX_LEVELS)).map(level).collect()
}

fn write_levels(o: &mut Out, element: &str, levels: &[Level]) {
    o.open("Masks");
    for (i, (kind, separator, length)) in levels.iter().enumerate() {
        o.open(element);
        o.el("Level", i + 1);
        o.el("Type", kind);
        o.el("Length", length);
        o.text("Separator", &separator.to_string());
        o.close(element);
    }
    o.close("Masks");
}

/// The project's settings with its WBS codes' levels and marks, and with their prefix.
pub(super) const WBS: u32 = 0x0240_138B;
pub(super) const WBS_PREFIX: u32 = 0x0240_13BE;
/// The marks after the levels: a new task gets a code, and each must be unique. One more is always on.
pub(super) const WBS_MADE: u32 = 1;
pub(super) const WBS_KNOWN: u32 = 2;
pub(super) const WBS_UNIQUE: u32 = 4;

/// A task's own part of its WBS code, where the project defines how they are made; and on a summary
/// task, or the project itself, the last part given under it.
pub(super) const WBS_PART: u32 = 0x0B40_018D;
pub(super) const WBS_LAST: u32 = 0x0B40_019F;

/// The WBS codes put together from their parts, row by row.
pub(super) struct WbsParts {
    prefix: String,
    levels: Vec<Level>,
    above: Vec<String>,
}

impl WbsParts {
    pub fn new(props: &HashMap<u32, Vec<u8>>) -> Self {
        let (prefix, levels, _) = wbs_rules(props);
        WbsParts { prefix, levels, above: Vec::new() }
    }

    /// The code of the next row: from its own part, or the whole one it has instead.
    pub fn code(&mut self, level: u16, part: Option<String>, whole: Option<String>) -> Option<String> {
        self.above.truncate(usize::from(level).saturating_sub(1));
        let after = self.above.len().checked_sub(1).and_then(|n| self.levels.get(n)).map_or('.', |l| l.1);
        let start = self.above.last().map_or_else(|| self.prefix.clone(), |up| format!("{up}{after}"));
        let code = part.map(|p| start.chars().chain(p.chars()).take(crate::model::MAX_WBS).collect()).or(whole);
        self.above.push(code.clone().unwrap_or_default());
        code
    }
}

/// The prefix, the levels and the marks of the project's WBS codes.
fn wbs_rules(props: &HashMap<u32, Vec<u8>>) -> (String, Vec<Level>, u32) {
    let prefix = props.get(&WBS_PREFIX).map(|b| super::bin::utf16(b)).unwrap_or_default();
    let mask = props.get(&WBS).map(Vec::as_slice).unwrap_or_default();
    let count = u32_at(mask, 0).and_then(|n| usize::try_from(n).ok()).unwrap_or(0);
    let levels = levels(mask.get(4..).unwrap_or_default(), count);
    (prefix, levels, u32_at(mask, 4 + 12 * count.min(MAX_LEVELS)).unwrap_or(WBS_MADE))
}

/// How WBS codes are made: the prefix, and the levels after their count.
pub(super) fn wbs(o: &mut Out, props: &HashMap<u32, Vec<u8>>) {
    let (prefix, levels, marks) = wbs_rules(props);
    if prefix.is_empty() && levels.is_empty() {
        return;
    }
    o.open("WBSMasks");
    o.el("VerifyUniqueCodes", u8::from(marks & WBS_UNIQUE != 0));
    o.el("GenerateCodes", u8::from(marks & WBS_MADE != 0));
    if !prefix.is_empty() {
        o.text("Prefix", &prefix);
    }
    write_levels(o, "WBSMask", &levels);
    o.close("WBSMasks");
}

/// The marks after a list's levels: no values but those listed, and none with others under it. One
/// more is always on, and another once there is such a rule.
pub(super) const ONLY_LISTED: u32 = 1;
pub(super) const RULED: u32 = 4;
pub(super) const LEAF_ONLY: u32 = 0x10;
pub(super) const LISTED: u32 = 0x100;

/// The levels of each list's codes, and its marks.
fn masks(s: &Storage) -> HashMap<Guid, (Vec<Level>, u32)> {
    let props = super::bin::props(&s.props);
    let mut out = HashMap::new();
    let Some(b) = props.get(&RULES) else { return out };
    let mut at = 4usize;
    while let (Some(list), Some(levels)) = (guid_at(b, at), at.checked_add(16).and_then(|at| u32_at(b, at)).and_then(|n| usize::try_from(n).ok())) {
        if levels > MAX_LEVELS {
            break;
        }
        // The table's own has none, and nothing after; it can be the first.
        if levels > 0 {
            let marks = u32_at(b, at + 20 + 12 * levels).unwrap_or(0);
            out.insert(list, (self::levels(b.get(at + 20..).unwrap_or_default(), levels), marks));
        }
        at += 20 + if levels > 0 { 12 * levels + 6 } else { 0 };
    }
    out
}

struct Value {
    id: u32,
    parent: i32,
    guid: Guid,
    list: Guid,
}

/// The rows of every list, in file order. lean: only as Project 2010 and later keep them; no
/// Project 2007 file with a list has been seen.
fn values(s: &Storage) -> Vec<Value> {
    if s.version == Version::Mpp12 {
        return Vec::new();
    }
    let value = |r: &super::bin::Row| {
        // Level 0 is the table's own first row, not a value.
        u16_at(&r.fixed, 8).filter(|&level| level > 0)?;
        Some(Value { id: u32_at(&r.fixed, 0)?, parent: i32_at(&r.fixed, 10)?.max(0), guid: guid_at(&r.fixed2, 0)?, list: guid_at(&r.fixed2, 18)? })
    };
    s.codes.records(14).filter_map(value).collect()
}

/// The GUID of the listed value a task or resource has in an outline code: kept beside the code's
/// own field number, as saved (4) or as picked in Project since (7). lean: seen for Outline Code1; the others follow the published numbering, and
/// count only when they name a value of a list.
fn chosen(t: &Table, uid: u32, code: u32) -> Option<Guid> {
    let v = t.var(uid, code + 1).filter(|v| matches!(v, [1, 4 | 7, ..]))?;
    guid_at(v, 6)
}

/// Kinds of field whose list is known both ways: its values are kept as the field's own are.
/// lean: the others', once a file of Project's own shows them.
pub(crate) fn listable(kind: FieldKind) -> bool {
    matches!(kind, FieldKind::Text | FieldKind::Number | FieldKind::Date | FieldKind::OutlineCode)
}

/// By GUID, the rows of every list, each as its field's values are kept.
pub(super) type Picks<'a> = HashMap<Guid, &'a [u8]>;

pub(super) fn picks(s: &Storage) -> Picks<'_> {
    values(s).iter().map(|v| (v.guid, s.codes.var(v.id, TEXT).unwrap_or_default())).collect()
}

/// The row of a list a field's own value names, if it does.
pub(super) fn picked<'a>(v: &[u8], picks: &Picks<'a>) -> Option<&'a [u8]> {
    picks.get(&guid_at(v, 6).filter(|_| matches!(v, [1, 4 | 7, ..]))?).copied()
}

fn code_fields(table: FieldTable) -> impl Iterator<Item = u32> {
    CustomField::all().filter(|f| f.kind() == FieldKind::OutlineCode).filter_map(move |f| u32::try_from(field_id(table, f)).ok())
}

/// The lists that are a field's: the field and the list, once each.
fn claimed(s: &Storage, values: &[Value]) -> Vec<(u32, Guid)> {
    let list_of: HashMap<Guid, Guid> = values.iter().map(|v| (v.guid, v.list)).collect();
    let mut out = BTreeMap::new();
    for (table, t) in [(FieldTable::Task, &s.tasks), (FieldTable::Resource, &s.resources)] {
        let defined: HashMap<u32, Guid> = defined(t).into_iter().collect();
        // Another field's list is told by its definition alone.
        let texts = CustomField::all()
            .filter(|f| f.kind() != FieldKind::OutlineCode && listable(f.kind()))
            .filter_map(|f| u32::try_from(field_id(table, f)).ok());
        out.extend(texts.filter_map(|f| Some((f, *defined.get(&f)?))));
        for code in code_fields(table) {
            if let Some(list) = defined.get(&code) {
                out.insert(code, *list);
                continue;
            }
            // The smallest Unique ID's, so the order things are kept in doesn't matter.
            let first = t.var.keys().filter(|(_, f)| *f == code + 1).map(|(uid, _)| *uid).collect::<std::collections::BTreeSet<_>>();
            if let Some(list) = first.into_iter().find_map(|uid| list_of.get(&chosen(t, uid, code)?)) {
                out.insert(code, *list);
            }
        }
    }
    out.into_iter().collect()
}

/// Whether a list isn't known to be any field's.
pub(super) fn unclaimed(s: &Storage) -> bool {
    let values = values(s);
    let known: HashSet<Guid> = claimed(s, &values).into_iter().map(|(_, l)| l).collect();
    // Project 2007's: whether there are any rows but the table's own.
    values.iter().any(|v| !known.contains(&v.list)) || (s.version == Version::Mpp12 && s.codes.records(14).count() > 1)
}

pub(super) fn tables(o: &mut Out, s: &Storage) {
    let values = values(s);
    let claimed = claimed(s, &values);
    if claimed.is_empty() {
        return;
    }
    let masks = masks(s);
    o.open("OutlineCodes");
    for (field, list) in claimed {
        let kind = crate::custom::field_of(i64::from(field)).map_or(FieldKind::Text, |(_, f)| f.kind());
        let kind = if kind == FieldKind::OutlineCode { FieldKind::Text } else { kind };
        o.open("OutlineCode");
        o.el("FieldID", field);
        let (levels, marks) = masks.get(&list).map(|(l, m)| (l.as_slice(), *m)).unwrap_or_default();
        o.el("LeafOnly", u8::from(marks & LEAF_ONLY != 0));
        o.el("OnlyTableValuesAllowed", u8::from(marks & ONLY_LISTED != 0));
        write_levels(o, "Mask", levels);
        o.open("Values");
        for v in values.iter().filter(|v| v.list == list) {
            o.open("Value");
            o.el("ValueID", v.id);
            o.el("FieldGUID", guid_text(&v.guid));
            o.el("ParentValueID", v.parent);
            let value = s.codes.var(v.id, TEXT).and_then(|b| super::xml_out::custom_value(kind, b, &Picks::new()));
            for (name, text) in [("Value", value), ("Description", s.codes.text(v.id, DESCRIPTION))] {
                if let Some(text) = text {
                    o.text(name, &text);
                }
            }
            o.close("Value");
        }
        o.close("Values");
        o.close("OutlineCode");
    }
    o.close("OutlineCodes");
}

/// A task's or resource's codes, each as the listed value it is.
pub(super) fn codes(o: &mut Out, t: &Table, table: FieldTable, uid: u32) {
    for code in code_fields(table) {
        // One of no list, too: the report says it couldn't be read.
        if let Some(guid) = chosen(t, uid, code) {
            o.open("ExtendedAttribute");
            o.el("FieldID", code);
            o.el("ValueGUID", guid_text(&guid));
            o.close("ExtendedAttribute");
        }
    }
}
