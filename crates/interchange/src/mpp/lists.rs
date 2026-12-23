//! Outline codes and their value tables (layout spec §12b), as Project XML has them. A task's value
//! names a row of the table by GUID, and each row names the list it is in, so a list is the field's
//! whose values are in it.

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
/// own field number. lean: seen for Outline Code1; the others follow the published numbering, and
/// count only when they name a value of a list.
fn chosen(t: &Table, uid: u32, code: u32) -> Option<Guid> {
    let v = t.var(uid, code + 1).filter(|v| v.starts_with(&[0x01, 0x04]))?;
    guid_at(v, 6)
}

fn code_fields(table: FieldTable) -> impl Iterator<Item = u32> {
    CustomField::all().filter(|f| f.kind() == FieldKind::OutlineCode).filter_map(move |f| u32::try_from(field_id(table, f)).ok())
}

/// The lists that are a field's: the field and the list, once each.
fn claimed(s: &Storage, values: &[Value]) -> Vec<(u32, Guid)> {
    let list_of: HashMap<Guid, Guid> = values.iter().map(|v| (v.guid, v.list)).collect();
    let mut out = BTreeMap::new();
    for (table, t) in [(FieldTable::Task, &s.tasks), (FieldTable::Resource, &s.resources)] {
        for code in code_fields(table) {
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
    o.open("OutlineCodes");
    for (field, list) in claimed {
        o.open("OutlineCode");
        o.el("FieldID", field);
        o.open("Values");
        for v in values.iter().filter(|v| v.list == list) {
            o.open("Value");
            o.el("ValueID", v.id);
            o.el("FieldGUID", guid_text(&v.guid));
            o.el("ParentValueID", v.parent);
            for (name, id) in [("Value", TEXT), ("Description", DESCRIPTION)] {
                if let Some(text) = s.codes.text(v.id, id) {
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
