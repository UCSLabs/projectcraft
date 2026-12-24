//! Lookup tables and outline codes in Project XML. The file keeps both as `OutlineCode` tables,
//! each value with its parent; a field's definition names its table by GUID (`Ltuid`), and a task's
//! value names the listed value it is (`ValueGUID`), beside its text. Older files put the field in
//! the table (`FieldID`), or a flat list in the field's definition (`ValueList`).

use std::collections::{HashMap, HashSet};

use crate::custom::{FileValue, field_of};
use crate::model::{
    CodeKind, CustomField, FieldKind, FieldTable, FieldValue, FieldValues, Lookup, LookupValue, MAX_CODE_LEVELS, MAX_FIELD_TEXT, MAX_LOOKUP,
    MAX_SEPARATOR, MaskLevel, Project, WbsCodes,
};

const TABLE: [&str; 3] = ["Project", "OutlineCodes", "OutlineCode"];
const WBS: [&str; 2] = ["Project", "WBSMasks"];
/// Tables read: more than there are fields.
const MAX_TABLES: usize = 1_000;
/// Values of all tables read together, so a file's tables take bounded memory.
const MAX_ROWS: usize = 200_000;
/// Codes a field refuses before the rest are given up on.
const MAX_REFUSED: usize = 1_000;

/// A listed value as the file has it.
#[derive(Debug, Default, Clone)]
struct Row {
    id: Option<i64>,
    guid: String,
    parent: i64,
    value: FileValue,
    description: String,
}

#[derive(Debug, Default)]
pub(crate) struct FileTable {
    guid: String,
    pub id: Option<i64>,
    pub alias: String,
    enterprise: bool,
    only_listed: bool,
    leaf_only: bool,
    masks: Vec<MaskLevel>,
    rows: Vec<Row>,
    /// It had more values than a field's list holds.
    cut: bool,
}

fn truthy(text: &str) -> bool {
    matches!(text.trim(), "1" | "true")
}

fn mask_field(m: &mut MaskLevel, name: &str, text: &str) {
    match name {
        "Type" => m.kind = text.trim().parse::<usize>().ok().and_then(|n| CodeKind::ALL.get(n).copied()).unwrap_or_default(),
        "Length" => m.length = text.trim().parse().unwrap_or(0),
        "Separator" if (1..=MAX_SEPARATOR).contains(&text.chars().count()) && !text.chars().any(char::is_control) => {
            text.clone_into(&mut m.separator);
        }
        _ => {}
    }
}

impl FileTable {
    pub fn open_value(&mut self) {
        if self.rows.len() < MAX_LOOKUP {
            self.rows.push(Row::default());
        } else {
            self.cut = true;
        }
    }

    /// Part of the value open; one past the most changes nothing.
    pub fn value_field(&mut self, name: &str, text: &str) {
        let Some(r) = self.rows.last_mut().filter(|_| !self.cut) else { return };
        match name {
            "ValueID" | "ID" => r.id = text.trim().parse().ok(),
            "FieldGUID" => r.guid = text.trim().to_lowercase(),
            "ParentValueID" => r.parent = text.trim().parse().unwrap_or(0),
            "Value" => text.trim().clone_into(&mut r.value.value),
            "Description" => text.clone_into(&mut r.description),
            _ => {}
        }
    }

    pub fn restrict(&mut self, text: &str) {
        self.only_listed = truthy(text);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.masks.is_empty()
    }

    /// The rows from the top of the tree down, each after its parent, with their levels.
    fn tree(&self, field: CustomField) -> Vec<(usize, u8)> {
        if field.kind() != FieldKind::OutlineCode {
            return (0..self.rows.len()).map(|i| (i, 1)).collect();
        }
        let ids: HashSet<i64> = self.rows.iter().filter_map(|r| r.id).collect();
        let mut under: HashMap<i64, Vec<usize>> = HashMap::new();
        for (i, r) in self.rows.iter().enumerate() {
            // One whose parent isn't in the table is at the top.
            under.entry(if ids.contains(&r.parent) { r.parent } else { 0 }).or_default().push(i);
        }
        let mut out = Vec::with_capacity(self.rows.len());
        // Taken out as they are used, so a value that is its own ancestor is met at most once.
        let mut stack: Vec<(usize, u8)> = under.remove(&0).unwrap_or_default().into_iter().rev().map(|i| (i, 1)).collect();
        while let Some((i, level)) = stack.pop() {
            out.push((i, level));
            let below = self.rows.get(i).and_then(|r| r.id).filter(|id| *id != 0).and_then(|id| under.remove(&id));
            if usize::from(level) < MAX_CODE_LEVELS {
                stack.extend(below.unwrap_or_default().into_iter().rev().map(|i| (i, level.saturating_add(1))));
            }
        }
        out
    }

    /// The table as `field`'s list, the row each value came from, and whether all of it was kept.
    fn lookup(&self, p: &Project, field: CustomField) -> (Lookup, Vec<usize>, bool) {
        let code = field.kind() == FieldKind::OutlineCode;
        let mut l = Lookup { only_listed: self.only_listed, leaf_only: self.leaf_only && code, ..Lookup::default() };
        if code {
            l.mask = self.masks.iter().take(MAX_CODE_LEVELS).cloned().collect();
            // The mask every table has, which says nothing.
            if l.mask.iter().all(|m| *m == MaskLevel::default()) {
                l.mask.clear();
            }
        }
        let (mut from, mut whole) = (Vec::new(), !self.cut);
        let mut path: Vec<String> = Vec::new();
        let mut seen = HashSet::new();
        for (i, level) in self.tree(field) {
            let Some(r) = self.rows.get(i) else { continue };
            // Under a value that was left out: left out too.
            let above = usize::from(level).saturating_sub(1);
            let mut own = r.value.clone();
            // Microsoft Project writes a listed date or duration as the number it is in its own files.
            let number = own.value.parse::<u32>().ok();
            let told = number.and_then(|n| match field.kind() {
                FieldKind::Date | FieldKind::Start | FieldKind::Finish => crate::mpp::date_of(n),
                // Tenths of a minute.
                FieldKind::Duration => Some(format!("PT{}M{}S", n / 10, n % 10 * 6)),
                _ => None,
            });
            if let Some(told) = told {
                own.value = told;
            }
            let (value, fits) = own.value_of(p, field);
            whole &= fits;
            let Some(value) = value.filter(|v| above <= path.len() && v.check(field).is_ok()) else {
                path.truncate(above);
                whole = false;
                continue;
            };
            path.truncate(above);
            path.push(p.field_text(&value));
            if !seen.insert(path.clone()) || path.iter().map(|s| s.chars().count() + MAX_SEPARATOR).sum::<usize>() > MAX_FIELD_TEXT {
                path.pop();
                whole = false;
                continue;
            }
            let clean: String = r.description.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            let description = clean.trim().chars().take(MAX_FIELD_TEXT).collect::<String>().trim().to_owned();
            l.values.push(LookupValue { value, description, level });
            from.push(i);
        }
        // One in a ring of parents is never met.
        whole &= from.len() == self.rows.len();
        (l, from, whole)
    }
}

/// The file's `OutlineCodes`.
#[derive(Debug, Default)]
pub(crate) struct Tables {
    list: Vec<FileTable>,
    open: Option<FileTable>,
    rows: usize,
    pub enterprise: usize,
    /// How the file makes WBS codes, and whether it doesn't for new tasks.
    pub wbs: WbsCodes,
    pub wbs_by_hand: bool,
}

/// Within the WBS definition: Microsoft Project has the levels in an element of their own, which the
/// published schema doesn't.
fn wbs_level(rest: &[String]) -> &[String] {
    match rest {
        [masks, inner @ ..] if masks == "Masks" => inner,
        _ => rest,
    }
}

impl Tables {
    /// An element opened; whether it was one of these.
    pub fn open(&mut self, path: &[String]) -> bool {
        if let Some(rest) = within(path, &WBS) {
            if matches!(wbs_level(rest), [a] if a == "WBSMask") && self.wbs.mask.len() < MAX_CODE_LEVELS {
                self.wbs.mask.push(MaskLevel::default());
            }
            return true;
        }
        let Some(rest) = within(path, &TABLE) else { return false };
        match rest {
            [] => self.open = Some(FileTable::default()),
            [a, b] if a == "Values" && b == "Value" => {
                self.rows = self.rows.saturating_add(1);
                if let Some(t) = self.open.as_mut() {
                    if self.rows <= MAX_ROWS { t.open_value() } else { t.cut = true }
                }
            }
            [a, b] if a == "Masks" && b == "Mask" => {
                if let Some(t) = self.open.as_mut().filter(|t| t.masks.len() < MAX_CODE_LEVELS) {
                    t.masks.push(MaskLevel::default());
                }
            }
            _ => {}
        }
        true
    }

    /// An element closed with its text; whether it was one of these.
    pub fn close(&mut self, path: &[String], text: &str) -> bool {
        if let Some(rest) = within(path, &WBS) {
            match wbs_level(rest) {
                [a] if a == "Prefix" => text.trim().clone_into(&mut self.wbs.prefix),
                [a] if a == "VerifyUniqueCodes" => self.wbs.unique = truthy(text),
                [a] if a == "GenerateCodes" => self.wbs_by_hand = !truthy(text),
                [_, name] => {
                    if let Some(m) = self.wbs.mask.last_mut() {
                        mask_field(m, name, text);
                    }
                }
                _ => {}
            }
            return true;
        }
        let Some(rest) = within(path, &TABLE) else { return false };
        let Some(t) = self.open.as_mut() else { return true };
        match rest {
            [] => {
                if let Some(t) = self.open.take() {
                    if t.enterprise {
                        self.enterprise = self.enterprise.saturating_add(1);
                    } else if self.list.len() < MAX_TABLES {
                        self.list.push(t);
                    }
                }
            }
            [name] => match name.as_str() {
                "Guid" => t.guid = text.trim().to_lowercase(),
                "FieldID" => t.id = text.trim().parse().ok(),
                "Alias" => text.trim().clone_into(&mut t.alias),
                "Enterprise" => t.enterprise = truthy(text),
                "OnlyTableValuesAllowed" => t.only_listed = truthy(text),
                "LeafOnly" => t.leaf_only = truthy(text),
                _ => {}
            },
            [_, item, name] if item == "Value" => t.value_field(name, text),
            [_, item, name] if item == "Mask" => {
                if let Some(m) = t.masks.last_mut() {
                    mask_field(m, name, text);
                }
            }
            _ => {}
        }
        true
    }

    /// The table a field's definition names.
    pub fn named(&self, guid: &str) -> Option<&FileTable> {
        self.list.iter().find(|t| !guid.is_empty() && t.guid == guid)
    }

    /// The tables that name their own field, as older files have them.
    pub fn by_field(&self) -> impl Iterator<Item = &FileTable> {
        self.list.iter().filter(|t| t.id.and_then(field_of).is_some())
    }
}

/// The rest of `path` when it is `head` or in it.
fn within<'a>(path: &'a [String], head: &[&str]) -> Option<&'a [String]> {
    let (start, rest) = path.split_at_checked(head.len())?;
    start.iter().zip(head).all(|(a, b)| a == b).then_some(rest)
}

type Of = (FieldTable, CustomField);

/// What a task's or resource's values are looked up in, once the lists are in the project.
#[derive(Default)]
pub(crate) struct Listed {
    by_guid: HashMap<(FieldTable, CustomField, String), FieldValue>,
    by_id: HashMap<(FieldTable, CustomField, i64), FieldValue>,
    codes: HashMap<Of, HashSet<String>>,
    refused: HashMap<Of, usize>,
}

impl Listed {
    /// Puts a table in the project as `field`'s list; whether all of it was kept.
    pub fn add(&mut self, p: &mut Project, table: FieldTable, field: CustomField, file: &FileTable) -> bool {
        let (lookup, from, whole) = file.lookup(p, field);
        let values = lookup.whole(field);
        if p.put_lookup(table, field, lookup).is_err() {
            return false;
        }
        for (v, r) in values.iter().zip(from.iter().filter_map(|i| file.rows.get(*i))) {
            if !r.guid.is_empty() {
                self.by_guid.insert((table, field, r.guid.clone()), v.clone());
            }
            if let Some(id) = r.id {
                self.by_id.insert((table, field, id), v.clone());
            }
        }
        if field.kind() == FieldKind::OutlineCode {
            self.codes.insert((table, field), values.iter().map(|v| p.field_text(v)).collect());
        }
        whole
    }

    /// Puts a file's value in `values` if it is one of `table`'s fields; whether it all fitted.
    pub fn keep(&mut self, p: &mut Project, table: FieldTable, v: &FileValue, values: &mut FieldValues) -> bool {
        let Some((_, field)) = v.id.and_then(field_of).filter(|(t, _)| *t == table) else { return false };
        // Worked out again, not read.
        if p.formula_in(table, field).is_some() {
            return true;
        }
        let code = field.kind() == FieldKind::OutlineCode;
        if code || v.value.is_empty() {
            let named = self.by_guid.get(&(table, field, v.guid.clone()));
            let named = named.or_else(|| self.by_id.get(&(table, field, v.value_id?)).filter(|_| v.value.is_empty()));
            if let Some(value) = named {
                values.insert(field, value.clone());
                return true;
            }
            if v.value.is_empty() {
                return !code;
            }
        }
        let (value, whole) = v.value_of(p, field);
        let Some(value) = value.filter(|v| v.check(field).is_ok()) else { return whole };
        if code && !self.list(p, table, field, &value) {
            return false;
        }
        values.insert(field, value);
        whole
    }

    /// Makes sure a code is in its field's list, whatever the list allows.
    fn list(&mut self, p: &mut Project, table: FieldTable, field: CustomField, value: &FieldValue) -> bool {
        let text = p.field_text(value);
        let known = self.codes.entry((table, field)).or_default();
        if known.contains(&text) {
            return true;
        }
        let refused = self.refused.entry((table, field)).or_default();
        if *refused >= MAX_REFUSED {
            return false;
        }
        if p.list_code(table, field, &text).is_err() {
            *refused = refused.saturating_add(1);
            return false;
        }
        known.insert(text);
        true
    }
}
