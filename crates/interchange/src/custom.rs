//! Custom fields in Microsoft Project's files: each field's number, and its value as Project XML
//! writes it. The numbers are Microsoft's published ones, the `PjField` enumeration
//! (<https://learn.microsoft.com/office/vba/api/project.pjfield>).

use crate::model::{CustomField, FieldKind, FieldTable, FieldValue, MAX_FIELD_NUMBER, MAX_FIELD_TEXT, MAX_MINUTES, MAX_MONEY, Moment, Project};
use crate::mspdi::{duration_minutes, number, unit_of};

/// Why the import report lists a task's or resource's custom fields.
pub(crate) const DROPPED: &str = "enterprise fields, and values that can't be read or don't fit (a longer text is cut, a finer number rounded)";

/// What a table's field numbers start from.
pub(crate) const TASK: i64 = 0x0B40_0000;
pub(crate) const RESOURCE: i64 = 0x0C40_0000;

/// Runs of consecutive numbers: (the field's first number within its kind, its place, how many, and
/// how far apart).
type Run = (u8, u16, u8, u16);

fn runs(table: FieldTable, kind: FieldKind) -> &'static [Run] {
    match (table, kind) {
        (FieldTable::Task, FieldKind::Text) => &[(1, 51, 5, 3), (6, 66, 5, 1), (11, 317, 20, 1)],
        (FieldTable::Task, FieldKind::Start) => &[(1, 52, 5, 3), (6, 282, 5, 2)],
        (FieldTable::Task, FieldKind::Finish) => &[(1, 53, 5, 3), (6, 283, 5, 2)],
        (FieldTable::Task, FieldKind::Flag) => &[(1, 72, 10, 1), (11, 292, 10, 1)],
        (FieldTable::Task, FieldKind::Number) => &[(1, 87, 5, 1), (6, 302, 15, 1)],
        (FieldTable::Task, FieldKind::Duration) => &[(1, 103, 3, 1), (4, 275, 7, 1)],
        (FieldTable::Task, FieldKind::Cost) => &[(1, 106, 3, 1), (4, 258, 7, 1)],
        (FieldTable::Task, FieldKind::Date) => &[(1, 265, 10, 1)],
        (FieldTable::Resource, FieldKind::Text) => &[(1, 8, 2, 1), (3, 30, 3, 1), (6, 97, 5, 1), (11, 225, 20, 1)],
        (FieldTable::Resource, FieldKind::Start) => &[(1, 102, 5, 1), (6, 220, 5, 1)],
        (FieldTable::Resource, FieldKind::Finish) => &[(1, 107, 5, 1), (6, 190, 5, 1)],
        (FieldTable::Resource, FieldKind::Number) => &[(1, 112, 5, 1), (6, 205, 15, 1)],
        (FieldTable::Resource, FieldKind::Duration) => &[(1, 117, 3, 1), (4, 183, 7, 1)],
        (FieldTable::Resource, FieldKind::Cost) => &[(1, 123, 3, 1), (4, 166, 7, 1)],
        // Flag10 comes before Flag1.
        (FieldTable::Resource, FieldKind::Flag) => &[(1, 127, 9, 1), (10, 126, 1, 1), (11, 195, 10, 1)],
        (FieldTable::Resource, FieldKind::Date) => &[(1, 173, 10, 1)],
        (FieldTable::Task, FieldKind::OutlineCode) => &[(1, 416, 10, 2)],
        (FieldTable::Resource, FieldKind::OutlineCode) => &[(1, 278, 10, 2)],
    }
}

/// Its `FieldID`.
pub(crate) fn field_id(table: FieldTable, field: CustomField) -> i64 {
    let base = if table == FieldTable::Task { TASK } else { RESOURCE };
    let at = runs(table, field.kind()).iter().find_map(|&(first, place, count, step)| {
        let i = field.number().checked_sub(first).filter(|i| *i < count)?;
        Some(i64::from(place) + i64::from(i) * i64::from(step))
    });
    base + at.unwrap_or(0)
}

/// An assignment's number for one of the tasks' fields, which a definition has as `SecondaryPID`;
/// none for an outline code. Seen in files Microsoft Project saved: not among the published ones.
pub(crate) fn assignment_id(field: CustomField) -> Option<i64> {
    let first = match field.kind() {
        FieldKind::Date => 0,
        FieldKind::Flag => 10,
        FieldKind::Cost => 30,
        FieldKind::Duration => 40,
        FieldKind::Finish => 50,
        FieldKind::Number => 60,
        FieldKind::Start => 90,
        FieldKind::Text => 100,
        FieldKind::OutlineCode => return None,
    };
    Some(0x0F40_4000 + first + i64::from(field.number()) - 1)
}

/// The tasks' field an assignment's number names.
pub(crate) fn assignment_field(id: i64) -> Option<CustomField> {
    CustomField::all().find(|f| assignment_id(*f) == Some(id))
}

/// The field a `FieldID` names; none for an enterprise field or a built-in one.
pub(crate) fn field_of(id: i64) -> Option<(FieldTable, CustomField)> {
    use std::collections::HashMap;
    use std::sync::LazyLock;
    static FIELDS: LazyLock<HashMap<i64, (FieldTable, CustomField)>> = LazyLock::new(|| {
        let tables = [FieldTable::Task, FieldTable::Resource];
        tables.into_iter().flat_map(|t| CustomField::all().map(move |f| (field_id(t, f), (t, f)))).collect()
    });
    FIELDS.get(&id).copied()
}

/// One `ExtendedAttribute` of a task or a resource, as read.
#[derive(Debug, Default, Clone)]
pub(crate) struct FileValue {
    pub id: Option<i64>,
    pub value: String,
    /// `DurationFormat`.
    pub format: Option<i64>,
    /// `ValueGUID` and `ValueID`: the listed value it is.
    pub guid: String,
    pub value_id: Option<i64>,
}

impl FileValue {
    pub fn read(&mut self, name: &str, text: &str) {
        match name {
            "FieldID" => self.id = text.trim().parse().ok(),
            "Value" => text.trim().clone_into(&mut self.value),
            "ValueGUID" => self.guid = text.trim().to_lowercase(),
            "ValueID" => self.value_id = text.trim().parse().ok(),
            "DurationFormat" => self.format = text.trim().parse().ok(),
            _ => {}
        }
    }

    /// Its value, brought within what the field holds, and whether that changed it.
    pub fn value_of(&self, p: &Project, field: CustomField) -> (Option<FieldValue>, bool) {
        let text = &self.value;
        let within = |read: Option<(i128, bool)>, most: i64| {
            let (n, rounded) = read?;
            let kept = i64::try_from(n.clamp(-i128::from(most), i128::from(most))).ok()?;
            Some((kept, !rounded && i128::from(kept) == n))
        };
        let number = |read: Option<(i64, bool)>, make: fn(i64) -> FieldValue| read.map_or((None, false), |(n, whole)| (Some(make(n)), whole));
        match field.kind() {
            FieldKind::Text | FieldKind::OutlineCode => match p.parse_field(field, text) {
                Ok(v) => (v, true),
                Err(_) => {
                    let cut: String = text.chars().take(MAX_FIELD_TEXT).collect();
                    (p.parse_field(field, &cut).ok().flatten(), false)
                }
            },
            FieldKind::Number => number(within(number::scaled(text, 4), MAX_FIELD_NUMBER), FieldValue::Number),
            FieldKind::Cost => number(within(number::cost(text, p.currency.digits), MAX_MONEY), FieldValue::Cost),
            FieldKind::Flag => (matches!(text.as_str(), "1" | "true").then_some(FieldValue::Yes), true),
            FieldKind::Duration => match duration_minutes(text) {
                Some(m) => {
                    let kept = m.clamp(0, MAX_MINUTES);
                    (Some(FieldValue::Duration(kept, unit_of(self.format).0)), kept == m)
                }
                None => (None, false),
            },
            FieldKind::Date | FieldKind::Start | FieldKind::Finish => {
                let day: Option<crate::model::Date> = text.get(..10).and_then(|d| d.parse().ok());
                // A finish at midnight is the end of the day before.
                let ends = field.kind() == FieldKind::Finish && text.get(10..).is_some_and(|t| t.starts_with("T00:00"));
                let day = if ends { day.and_then(|d| d.add_days(-1)) } else { day };
                (day.map(FieldValue::Date), day.is_some())
            }
        }
    }
}

/// A value as Project XML writes it, but for a duration's unit; `day` gives a day's first and last
/// working minutes.
pub(crate) fn value_text(p: &Project, field: CustomField, value: &FieldValue, day: impl Fn(crate::model::Date) -> (u16, u16)) -> String {
    match value {
        FieldValue::Text(t) => t.clone(),
        FieldValue::Number(_) => p.field_text(value),
        FieldValue::Yes => "1".to_owned(),
        FieldValue::Cost(n) => crate::mspdi_export::cost(*n, p.currency.digits),
        FieldValue::Duration(m, _) => crate::mspdi_export::duration(*m),
        FieldValue::Date(d) => {
            let (from, to) = day(*d);
            crate::mspdi_export::date_time(Moment { date: *d, minute: if field.kind() == FieldKind::Finish { to } else { from } })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_assignments_fields_have_numbers_of_their_own() {
        for (name, id) in [("Text1", 255_869_028), ("Text30", 255_869_057), ("Number1", 255_868_988), ("Flag20", 255_868_957), ("Date1", 255_868_928)]
        {
            let f = CustomField::from_name(name).unwrap();
            assert_eq!((assignment_id(f), assignment_field(id)), (Some(id), Some(f)), "{name}");
        }
        let ids: std::collections::BTreeSet<i64> = CustomField::all().filter_map(assignment_id).collect();
        assert_eq!(ids.len(), 120);
        assert_eq!(assignment_field(field_id(FieldTable::Task, CustomField::from_name("Text1").unwrap())), None);
    }

    #[test]
    fn every_field_has_a_number_of_its_own() {
        for t in [FieldTable::Task, FieldTable::Resource] {
            let ids: std::collections::BTreeSet<i64> = CustomField::all().map(|f| field_id(t, f)).collect();
            assert_eq!(ids.len(), 130);
            assert!(CustomField::all().all(|f| field_of(field_id(t, f)) == Some((t, f))));
        }
        // From the published enumeration.
        for (t, name, id) in [
            (FieldTable::Task, "Text1", 188_743_731),
            (FieldTable::Task, "Text30", 188_744_016),
            (FieldTable::Task, "Finish10", 188_743_971),
            (FieldTable::Task, "Number20", 188_743_996),
            (FieldTable::Resource, "Text5", 205_520_928),
            (FieldTable::Resource, "Cost1", 205_521_019),
            (FieldTable::Resource, "Flag10", 205_521_022),
            (FieldTable::Resource, "Flag20", 205_521_100),
            (FieldTable::Task, "Outline Code6", 188_744_106),
            (FieldTable::Resource, "Outline Code10", 205_521_192),
        ] {
            assert_eq!(field_id(t, CustomField::from_name(name).unwrap()), id, "{name}");
        }
        assert_eq!(field_of(188_744_339), None, "an enterprise field");
    }
}
