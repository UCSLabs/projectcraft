//! Lookup tables: the values a custom field can be given, as Microsoft Project's. An outline code's
//! values form a tree, and a code is the path to one of them, its parts joined by the separators of
//! the code mask (`EMEA.UK`). Every code in use is in its field's table: one typed that isn't is
//! added, unless the field takes only listed values.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::custom::MAX_FIELD_TEXT;
use crate::details::{one_line, within};
use crate::{CustomField, FieldKind, FieldTable, FieldValue, ModelError, Project};

/// Most values one table holds, and most levels of an outline code.
pub const MAX_LOOKUP: usize = 1_000;
pub const MAX_CODE_LEVELS: usize = 20;
/// Most characters between two levels, and between levels the mask says nothing of.
pub const MAX_SEPARATOR: usize = 3;
const SEPARATOR: &str = ".";

/// What a level of a code is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CodeKind {
    Numbers,
    Uppercase,
    Lowercase,
    #[default]
    Characters,
}

impl CodeKind {
    pub const ALL: [CodeKind; 4] = [CodeKind::Numbers, CodeKind::Uppercase, CodeKind::Lowercase, CodeKind::Characters];
    pub const NAMES: [&'static str; 4] = ["Numbers", "Uppercase Letters", "Lowercase Letters", "Characters"];

    pub fn name(self) -> &'static str {
        CodeKind::NAMES.get(self as usize).copied().unwrap_or("Characters")
    }

    pub fn from_name(text: &str) -> Result<CodeKind, ModelError> {
        crate::resource::pick(text.trim(), &CodeKind::ALL, CodeKind::name, "code type")
    }
}

/// One level of a code mask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskLevel {
    pub kind: CodeKind,
    /// Its characters; 0 for any number.
    #[serde(default)]
    pub length: u8,
    /// What comes between it and the next level.
    pub separator: String,
}

impl Default for MaskLevel {
    fn default() -> Self {
        MaskLevel { kind: CodeKind::Characters, length: 0, separator: SEPARATOR.to_owned() }
    }
}

impl MaskLevel {
    fn takes(&self, part: &str) -> bool {
        let of_kind = |c: char| match self.kind {
            CodeKind::Numbers => c.is_ascii_digit(),
            CodeKind::Uppercase => c.is_uppercase(),
            CodeKind::Lowercase => c.is_lowercase(),
            CodeKind::Characters => true,
        };
        !part.is_empty() && part.chars().all(of_kind) && (self.length == 0 || part.chars().count() == usize::from(self.length))
    }
}

/// A listed value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LookupValue {
    /// Of the field's type; for an outline code, this level's part.
    pub value: FieldValue,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// 1, or how deep in an outline code's tree: at most one more than the value above it.
    #[serde(default = "top", skip_serializing_if = "is_top")]
    pub level: u8,
}

fn top() -> u8 {
    1
}

fn is_top(level: &u8) -> bool {
    *level == 1
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Lookup {
    pub values: Vec<LookupValue>,
    /// The field takes only these values.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub only_listed: bool,
    /// An outline code must go down to a value with none under it.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub leaf_only: bool,
    /// An outline code's levels; any characters after them. Empty: any code.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mask: Vec<MaskLevel>,
}

impl Lookup {
    pub fn is_empty(&self) -> bool {
        *self == Lookup::default()
    }

    /// The mask of a level (from 0), or the usual one: any characters, then a full stop.
    fn level(&self, i: usize) -> MaskLevel {
        mask_level(&self.mask, i)
    }

    /// Every value as a field holds it: an outline code's as its whole path.
    pub fn whole(&self, field: CustomField) -> Vec<FieldValue> {
        if field.kind() != FieldKind::OutlineCode {
            return self.values.iter().map(|v| v.value.clone()).collect();
        }
        let mut path: Vec<&str> = Vec::new();
        let separators: Vec<String> = (0..MAX_CODE_LEVELS).map(|i| self.level(i).separator).collect();
        let mut out = Vec::with_capacity(self.values.len());
        for v in &self.values {
            path.truncate(usize::from(v.level).saturating_sub(1));
            path.push(if let FieldValue::Text(t) = &v.value { t } else { "" });
            let mut code = String::new();
            for (i, part) in path.iter().enumerate() {
                if let Some(s) = i.checked_sub(1).and_then(|i| separators.get(i)) {
                    code.push_str(s);
                }
                code.push_str(part);
            }
            out.push(FieldValue::Text(code));
        }
        out
    }

    /// Whether a value (by its place) has none under it.
    fn is_leaf(&self, i: usize) -> bool {
        let level = |i: usize| self.values.get(i).map_or(0, |v| v.level);
        level(i.saturating_add(1)) <= level(i)
    }

    /// Refuses a table no command could have made.
    pub(crate) fn check(&self, field: CustomField) -> Result<(), ModelError> {
        let bad = |why: &str| Err(ModelError::Invalid(format!("{field}'s list: {why}")));
        let code = field.kind() == FieldKind::OutlineCode;
        if self.values.len() > MAX_LOOKUP {
            return bad(&format!("more than {MAX_LOOKUP} values"));
        }
        if field.kind() == FieldKind::Flag && !self.is_empty() {
            return bad("a flag is only Yes or No");
        }
        if !code && (!self.mask.is_empty() || self.leaf_only) {
            return bad("only an outline code has a mask");
        }
        if let Err(e) = check_levels(&self.mask) {
            return bad(&e);
        }
        let mut above = 0u8;
        for v in &self.values {
            v.value.check(field)?;
            within(&v.description, MAX_FIELD_TEXT, "a value's description")?;
            if one_line(&v.description) != v.description {
                return bad("a description is one line, with no blank at its ends");
            }
            if v.level == 0 || v.level > above.saturating_add(1) || usize::from(v.level) > if code { MAX_CODE_LEVELS } else { 1 } {
                return bad("a value is too deep for the one above it");
            }
            above = v.level;
        }
        let mut seen = BTreeSet::new();
        for v in self.whole(field) {
            v.check(field)?;
            if !seen.insert(format!("{v:?}")) {
                return bad("a value is listed twice");
            }
        }
        Ok(())
    }

    /// Refuses values the mask doesn't take.
    fn check_mask(&self, field: CustomField) -> Result<(), ModelError> {
        for v in self.values.iter().filter(|_| field.kind() == FieldKind::OutlineCode) {
            if let FieldValue::Text(t) = &v.value
                && !self.level(usize::from(v.level).saturating_sub(1)).takes(t)
            {
                return Err(ModelError::Invalid(format!("{field}: {t:?} doesn't fit the mask at level {}", v.level)));
            }
        }
        Ok(())
    }

    /// Adds a code's parts that aren't listed, each under the one before it.
    fn add_code(&mut self, field: CustomField, code: &str) -> Result<(), ModelError> {
        let mut rest = Some(code);
        // The values under the part before: their places, and where the next would go.
        let (mut from, mut to) = (0usize, self.values.len());
        for i in 0..MAX_CODE_LEVELS {
            let Some(text) = rest else { return Ok(()) };
            let mask = self.level(i);
            let (part, after) = text.split_once(mask.separator.as_str()).map_or((text, None), |(a, b)| (a, Some(b)));
            if !mask.takes(part) || one_line(part) != part {
                return Err(ModelError::Invalid(format!("{field}: {code:?} doesn't fit the code's mask at level {}", i.saturating_add(1))));
            }
            let level = u8::try_from(i.saturating_add(1)).unwrap_or(u8::MAX);
            let under = |v: &LookupValue| v.level == level && matches!(&v.value, FieldValue::Text(t) if t == part);
            let found = self.values.get(from..to).and_then(|s| s.iter().position(under)).map(|n| n.saturating_add(from));
            let at = found.unwrap_or(to);
            if found.is_none() {
                self.values
                    .insert(at.min(self.values.len()), LookupValue { value: FieldValue::Text(part.to_owned()), description: String::new(), level });
            }
            from = at.saturating_add(1);
            let deeper = self.values.get(from..).map_or(0, |s| s.iter().take_while(|v| v.level > level).count());
            to = from.saturating_add(deeper);
            rest = after;
        }
        if rest.is_some() { Err(ModelError::Invalid(format!("{field}: a code has at most {MAX_CODE_LEVELS} levels"))) } else { Ok(()) }
    }
}

/// A level (from 0) of a mask, or the usual one past its end: any characters, then a full stop.
pub(crate) fn mask_level(mask: &[MaskLevel], i: usize) -> MaskLevel {
    mask.get(i).cloned().unwrap_or_default()
}

pub(crate) fn check_levels(mask: &[MaskLevel]) -> Result<(), String> {
    if mask.len() > MAX_CODE_LEVELS {
        return Err(format!("more than {MAX_CODE_LEVELS} levels"));
    }
    if mask.iter().any(|m| !(1..=MAX_SEPARATOR).contains(&m.separator.chars().count()) || m.separator.chars().any(char::is_control)) {
        return Err(format!("a separator is 1 to {MAX_SEPARATOR} characters"));
    }
    Ok(())
}

impl Project {
    pub fn lookup(&self, table: FieldTable, field: CustomField) -> Option<&Lookup> {
        self.fields(table).get(&field).map(|s| &s.lookup).filter(|l| !l.is_empty())
    }

    /// Gives a field a list of values, or with an empty one takes it away. An outline code's codes
    /// in use must stay in it.
    pub fn set_lookup(&mut self, table: FieldTable, field: CustomField, lookup: Lookup) -> Result<(), ModelError> {
        lookup.check_mask(field)?;
        self.put_lookup(table, field, lookup)
    }

    /// As [`Project::set_lookup`], for a file's list, whose values may not fit its own mask.
    pub fn put_lookup(&mut self, table: FieldTable, field: CustomField, lookup: Lookup) -> Result<(), ModelError> {
        lookup.check(field)?;
        if let Some(code) = self.unlisted(table, field, &lookup) {
            return Err(ModelError::Invalid(format!(
                "{} is in use, so it must stay in {}'s list",
                self.field_text(&code),
                self.field_name(table, field)
            )));
        }
        self.setup(table, field, |s| {
            // One or the other.
            if !lookup.is_empty() {
                (s.formula, s.formula_on_summaries) = (String::new(), false);
            }
            s.lookup = lookup;
        });
        Ok(())
    }

    /// An outline code in use that a list doesn't have.
    pub(crate) fn unlisted(&self, table: FieldTable, field: CustomField, lookup: &Lookup) -> Option<FieldValue> {
        if field.kind() != FieldKind::OutlineCode {
            return None;
        }
        let listed: BTreeSet<String> = lookup.whole(field).iter().map(|v| self.field_text(v)).collect();
        let missing = |v: &&FieldValue| !listed.contains(&self.field_text(v));
        match table {
            FieldTable::Task => self.tasks.iter().filter_map(|t| t.details.custom.get(&field)).find(missing).cloned(),
            FieldTable::Resource => self.resources.iter().filter_map(|r| r.details.custom.get(&field)).find(missing).cloned(),
        }
    }

    /// Puts a code in its field's list whatever the list allows: for a file's code, which has to stay.
    pub fn list_code(&mut self, table: FieldTable, field: CustomField, code: &str) -> Result<(), ModelError> {
        FieldValue::Text(code.to_owned()).check(field)?;
        let mut lookup = self.lookup(table, field).cloned().unwrap_or_default();
        lookup.add_code(field, code)?;
        // A code that fits adds only new parts, no longer than itself: just their number can be too many.
        if lookup.values.len() > MAX_LOOKUP {
            return Err(ModelError::Invalid(format!("{field}'s list: more than {MAX_LOOKUP} values")));
        }
        self.setup(table, field, |s| s.lookup = lookup);
        Ok(())
    }

    /// Lets a field take `value`: refused when it takes only listed ones and this isn't, and an
    /// outline code not yet listed is.
    pub fn admit(&mut self, table: FieldTable, field: CustomField, value: &FieldValue) -> Result<(), ModelError> {
        value.check(field)?;
        if table == FieldTable::Task && self.formula(field).is_some() {
            return Err(ModelError::Invalid(format!("{} is worked out by its formula", self.field_name(table, field))));
        }
        let had = self.lookup(table, field);
        let code = field.kind() == FieldKind::OutlineCode;
        if had.is_none() && !code {
            return Ok(());
        }
        let mut lookup = had.cloned().unwrap_or_default();
        let place = lookup.whole(field).iter().position(|v| v == value);
        let name = || self.field_name(table, field);
        if lookup.only_listed && place.is_none() {
            return Err(ModelError::Invalid(format!("{:?} isn't in {}'s list", self.field_text(value), name())));
        }
        if lookup.leaf_only && place.is_some_and(|i| !lookup.is_leaf(i)) {
            return Err(ModelError::Invalid(format!("{:?} isn't a whole code: {} needs its lowest level", self.field_text(value), name())));
        }
        if let (true, None, FieldValue::Text(t)) = (code, place, value) {
            lookup.add_code(field, t)?;
            lookup.check(field)?;
            self.setup(table, field, |s| s.lookup = lookup);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FieldTable::Task as T;

    fn f(name: &str) -> CustomField {
        CustomField::from_name(name).unwrap()
    }

    fn text(t: &str) -> FieldValue {
        FieldValue::Text(t.into())
    }

    fn row(level: u8, t: &str) -> LookupValue {
        LookupValue { value: text(t), description: String::new(), level }
    }

    fn plan() -> (Project, crate::TaskId) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let id = p.add_task("Dig", 480).unwrap();
        (p, id)
    }

    fn codes(p: &Project, field: CustomField) -> Vec<String> {
        p.lookup(T, field).map(|l| l.whole(field).iter().map(|v| p.field_text(v)).collect()).unwrap_or_default()
    }

    #[test]
    fn a_field_can_take_only_listed_values() {
        let (mut p, id) = plan();
        let list = |only_listed| Lookup { values: vec![row(1, "North"), row(1, "South")], only_listed, ..Lookup::default() };
        p.set_lookup(T, f("Text1"), list(false)).unwrap();
        p.set_task_field(id, f("Text1"), Some(text("East"))).unwrap();
        assert_eq!(codes(&p, f("Text1")), ["North", "South"], "a suggestion only");
        p.set_lookup(T, f("Text1"), list(true)).unwrap();
        assert!(p.set_task_field(id, f("Text1"), Some(text("West"))).is_err());
        p.set_task_field(id, f("Text1"), Some(text("South"))).unwrap();
        p.set_lookup(T, f("Text1"), Lookup::default()).unwrap();
        assert!(p.task_fields.is_empty());
        for bad in [
            Lookup { values: vec![row(1, "a"), row(1, "a")], ..Lookup::default() },
            Lookup { values: vec![row(1, "a"), row(2, "b")], ..Lookup::default() },
            Lookup { values: vec![row(1, "a"); MAX_LOOKUP + 1], ..Lookup::default() },
            Lookup { mask: vec![MaskLevel::default()], ..Lookup::default() },
        ] {
            assert!(p.set_lookup(T, f("Text1"), bad).is_err());
        }
        assert!(p.set_lookup(T, f("Number1"), list(true)).is_err(), "text in a number field");
        assert!(p.set_lookup(T, f("Flag1"), Lookup { only_listed: true, ..Lookup::default() }).is_err());
    }

    /// Typed codes are listed in their place in the tree, and stay while in use.
    #[test]
    fn outline_codes_make_a_tree() {
        let (mut p, id) = plan();
        let code = f("Outline Code1");
        for c in ["EMEA.UK", "APAC", "EMEA.DE", "EMEA.UK.North"] {
            p.set_task_field(id, code, Some(text(c))).unwrap();
        }
        assert_eq!(codes(&p, code), ["EMEA", "EMEA.UK", "EMEA.UK.North", "EMEA.DE", "APAC"]);
        let mut l = p.lookup(T, code).unwrap().clone();
        l.leaf_only = true;
        p.set_lookup(T, code, l.clone()).unwrap();
        assert!(p.set_task_field(id, code, Some(text("EMEA"))).is_err(), "not the lowest level");
        l.values.remove(2);
        let e = p.set_lookup(T, code, l.clone()).unwrap_err().to_string();
        assert!(e.contains("EMEA.UK.North is in use"), "{e}");
        p.set_task_field(id, code, None).unwrap();
        p.set_lookup(T, code, l).unwrap();
        assert!(p.set_task_field(id, code, Some(text("EMEA."))).is_err());
        assert!(p.set_task_field(id, code, Some(text(&vec!["a"; 21].join(".")))).is_err());
        assert_eq!(codes(&p, code).len(), 4, "a refused code lists nothing");
    }

    #[test]
    fn a_mask_says_what_each_level_is() {
        let (mut p, id) = plan();
        let code = f("Outline Code2");
        let level = |kind, length, s: &str| MaskLevel { kind, length, separator: s.into() };
        let mask = vec![level(CodeKind::Uppercase, 3, "-"), level(CodeKind::Numbers, 0, "/"), level(CodeKind::Lowercase, 0, ".")];
        p.set_lookup(T, code, Lookup { mask: mask.clone(), ..Lookup::default() }).unwrap();
        p.set_task_field(id, code, Some(text("CIV-12/ab"))).unwrap();
        assert_eq!(codes(&p, code), ["CIV", "CIV-12", "CIV-12/ab"]);
        for bad in ["civ", "CI", "CIVI", "CIV-x", "CIV-1/A", "CIV/1"] {
            assert!(p.set_task_field(id, code, Some(text(bad))).is_err(), "{bad}");
        }
        assert!(p.set_lookup(T, code, Lookup { mask, values: vec![row(1, "low")], ..Lookup::default() }).is_err());
        for k in CodeKind::ALL {
            assert_eq!(CodeKind::from_name(k.name()).unwrap(), k);
        }
    }
}
