//! Custom fields: a fixed set of spare fields on every task and resource, as Microsoft Project's
//! Text1 to Finish10, for a plan's own data. Each can be given a name. A value is kept in its
//! field's own type and none of it moves a date.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::details::{one_line, within};
use crate::resource::{fixed_text, parse_grouped};
use crate::{Date, DurationUnit, MAX_MINUTES, MAX_MONEY, ModelError, Project, ResourceId, TaskId, duration_text, parse_duration};

/// Most characters of a text value and of a field's own name.
pub const MAX_FIELD_TEXT: usize = 255;
pub const MAX_FIELD_NAME: usize = 100;
/// Number fields hold four decimal places.
const NUMBER_DIGITS: u32 = 4;
/// The largest number: a million million, in ten-thousandths.
pub const MAX_FIELD_NUMBER: i64 = 10_000_000_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FieldKind {
    Text,
    Number,
    Flag,
    Cost,
    Duration,
    Date,
    Start,
    Finish,
    /// A place in a tree of values ([`crate::Lookup`]).
    OutlineCode,
}

impl FieldKind {
    pub fn is_date(self) -> bool {
        matches!(self, FieldKind::Date | FieldKind::Start | FieldKind::Finish)
    }

    pub const ALL: [FieldKind; 9] = [
        FieldKind::Text,
        FieldKind::Number,
        FieldKind::Flag,
        FieldKind::Cost,
        FieldKind::Duration,
        FieldKind::Date,
        FieldKind::Start,
        FieldKind::Finish,
        FieldKind::OutlineCode,
    ];
    pub const NAMES: [&'static str; 9] = ["Text", "Number", "Flag", "Cost", "Duration", "Date", "Start", "Finish", "Outline Code"];

    pub fn name(self) -> &'static str {
        FieldKind::NAMES.get(self as usize).copied().unwrap_or("Text")
    }

    /// How many fields of this kind there are.
    pub fn count(self) -> u8 {
        match self {
            FieldKind::Text => 30,
            FieldKind::Number | FieldKind::Flag => 20,
            _ => 10,
        }
    }
}

/// One custom field: Text1, Number20. Written to files by that name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CustomField {
    kind: FieldKind,
    /// 1 to the kind's count.
    number: u8,
}

impl CustomField {
    pub fn new(kind: FieldKind, number: u8) -> Option<CustomField> {
        (1..=kind.count()).contains(&number).then_some(CustomField { kind, number })
    }

    pub fn kind(self) -> FieldKind {
        self.kind
    }

    pub fn number(self) -> u8 {
        self.number
    }

    /// Its original name: `Text1`.
    pub fn name(self) -> &'static str {
        static NAMES: std::sync::LazyLock<Vec<String>> =
            std::sync::LazyLock::new(|| CustomField::all().map(|f| format!("{}{}", f.kind.name(), f.number)).collect());
        let before: usize = FieldKind::ALL.into_iter().take_while(|k| *k != self.kind).map(|k| usize::from(k.count())).sum();
        NAMES.get(before.saturating_add(usize::from(self.number)).saturating_sub(1)).map_or("", String::as_str)
    }

    /// Every field, by kind and number.
    pub fn all() -> impl Iterator<Item = CustomField> {
        FieldKind::ALL.into_iter().flat_map(|kind| (1..=kind.count()).map(move |number| CustomField { kind, number }))
    }

    /// The field called `text`, in any case.
    pub fn from_name(text: &str) -> Option<CustomField> {
        let text = text.trim();
        let digits = text.find(|c: char| c.is_ascii_digit())?;
        let (name, number) = text.split_at_checked(digits)?;
        if number.starts_with('0') {
            return None;
        }
        let kind = FieldKind::ALL.into_iter().find(|k| k.name().eq_ignore_ascii_case(name))?;
        CustomField::new(kind, number.parse().ok()?)
    }
}

impl std::fmt::Display for CustomField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl From<CustomField> for String {
    fn from(f: CustomField) -> String {
        f.to_string()
    }
}

impl TryFrom<String> for CustomField {
    type Error = String;

    fn try_from(text: String) -> Result<CustomField, String> {
        CustomField::from_name(&text).ok_or_else(|| format!("no custom field {:?}", text.chars().take(40).collect::<String>()))
    }
}

/// What a field holds. A field with nothing in it, and a flag that is No, has no value at all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldValue {
    /// One line; an outline code's whole path.
    Text(String),
    /// Ten-thousandths.
    Number(i64),
    Yes,
    /// Minor units; may be negative.
    Cost(i64),
    /// Minutes, with the unit typed.
    Duration(i64, DurationUnit),
    Date(Date),
}

pub type FieldValues = BTreeMap<CustomField, FieldValue>;

impl FieldValue {
    /// Refuses a value of another type than `field`'s, or out of range.
    pub fn check(&self, field: CustomField) -> Result<(), ModelError> {
        let bad = |why: &str| Err(ModelError::Invalid(format!("{field}: {why}")));
        match (field.kind, self) {
            (FieldKind::Text | FieldKind::OutlineCode, FieldValue::Text(t)) => {
                if t.is_empty() || one_line(t) != *t {
                    return bad("a text is one line, with no blank at its ends");
                }
                within(t, MAX_FIELD_TEXT, &field.to_string())
            }
            (FieldKind::Number, FieldValue::Number(n)) if n.unsigned_abs() <= MAX_FIELD_NUMBER.unsigned_abs() => Ok(()),
            (FieldKind::Cost, FieldValue::Cost(n)) if n.unsigned_abs() <= MAX_MONEY.unsigned_abs() => Ok(()),
            (FieldKind::Number | FieldKind::Cost, FieldValue::Number(_) | FieldValue::Cost(_)) => bad("the amount is out of range"),
            (FieldKind::Flag, FieldValue::Yes) => Ok(()),
            (FieldKind::Duration, FieldValue::Duration(m, u)) if (0..=MAX_MINUTES).contains(m) && !u.is_percent() => Ok(()),
            (FieldKind::Date | FieldKind::Start | FieldKind::Finish, FieldValue::Date(_)) => Ok(()),
            _ => bad("the value is of another type, or out of range"),
        }
    }
}

/// Refuses values no command could have set: for a loaded file.
pub(crate) fn check_values(values: &FieldValues) -> Result<(), ModelError> {
    values.iter().try_for_each(|(f, v)| v.check(*f))
}

/// How a project has set a field up.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FieldSetup {
    /// Its own name, shown in place of Text1; empty for none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// The values it can be given.
    #[serde(skip_serializing_if = "crate::Lookup::is_empty")]
    pub lookup: crate::Lookup,
    /// What summary tasks show; none for their own values. Tasks' fields only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rollup: Option<crate::Rollup>,
    /// What works out every task's or resource's value ([`Project::set_formula_in`]); empty for typed values.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub formula: String,
    /// An assignment with no value of its own shows its task's. Tasks' fields only.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub roll_down: bool,
    /// Summary tasks use the formula too, in place of a roll-up.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub formula_on_summaries: bool,
    /// The marks its values are given ([`Project::set_indicators_in`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub indicators: Vec<crate::Indicator>,
    /// Summary tasks' own marks, in place of those ([`Project::set_summary_indicators`]). Tasks' fields only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_indicators: Option<Vec<crate::Indicator>>,
}

impl FieldSetup {
    /// Every test its values are put to.
    pub fn all_indicators(&self) -> impl Iterator<Item = &crate::Indicator> {
        self.indicators.iter().chain(self.summary_indicators.iter().flatten())
    }
}

/// Whose fields: tasks and resources each have the whole set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FieldTable {
    Task,
    Resource,
}

impl FieldTable {
    pub const NAMES: [&'static str; 2] = ["Task", "Resource"];

    pub fn from_name(text: &str) -> Result<FieldTable, ModelError> {
        crate::resource::pick(
            text.trim(),
            &[FieldTable::Task, FieldTable::Resource],
            |t| if t == FieldTable::Task { "Task" } else { "Resource" },
            "table",
        )
    }
}

/// A number with a sign, up to `digits` decimal places.
fn signed(text: &str, digits: u32, most: i64) -> Option<i64> {
    let t = text.trim();
    let (minus, t) = t.strip_prefix('-').map_or((false, t), |t| (true, t));
    parse_grouped(t, digits).filter(|n| *n <= most).map(|n| if minus { -n } else { n })
}

impl Project {
    pub fn fields(&self, table: FieldTable) -> &BTreeMap<CustomField, FieldSetup> {
        match table {
            FieldTable::Task => &self.task_fields,
            FieldTable::Resource => &self.resource_fields,
        }
    }

    /// Every set of values of a table's fields; the tasks' are their assignments' too.
    pub fn custom_values(&self, table: FieldTable) -> impl Iterator<Item = &FieldValues> {
        let (tasks, resources) = match table {
            FieldTable::Task => (Some((&self.tasks, &self.assignments)), None),
            FieldTable::Resource => (None, Some(&self.resources)),
        };
        let tasks = tasks.into_iter().flat_map(|(t, a)| t.iter().map(|t| &t.details.custom).chain(a.iter().map(|a| &a.custom)));
        tasks.chain(resources.into_iter().flatten().map(|r| &r.details.custom))
    }

    /// What a field is called: its own name, else Text1.
    pub fn field_name(&self, table: FieldTable, field: CustomField) -> String {
        self.fields(table).get(&field).filter(|s| !s.name.is_empty()).map_or_else(|| field.to_string(), |s| s.name.clone())
    }

    /// The field called `text`: Text1, or its own name.
    pub fn field_named(&self, table: FieldTable, text: &str) -> Result<CustomField, ModelError> {
        let t = text.trim().to_lowercase();
        CustomField::from_name(&t)
            .or_else(|| self.fields(table).iter().find(|(_, s)| !t.is_empty() && s.name.to_lowercase() == t).map(|(f, _)| *f))
            .ok_or_else(|| {
                ModelError::Invalid(format!(
                    "no custom field {:?}: use Text1 to Text30, Number1 to Number20 and so on, or a field's own name",
                    t.chars().take(40).collect::<String>()
                ))
            })
    }

    /// Gives a field its own name; empty, or its original name, takes it away.
    pub fn set_field_name(&mut self, table: FieldTable, field: CustomField, name: &str) -> Result<(), ModelError> {
        let name = one_line(name);
        let clear = name.is_empty() || CustomField::from_name(&name) == Some(field);
        let name = if clear { String::new() } else { name };
        check_name(&name)?;
        let lower = name.to_lowercase();
        if !name.is_empty() && self.fields(table).iter().any(|(f, s)| *f != field && s.name.to_lowercase() == lower) {
            return Err(ModelError::Invalid(format!("another field is called {name:?}")));
        }
        self.setup(table, field, |s| s.name = name);
        Ok(())
    }

    /// Changes how a field is set up; one back to nothing is forgotten.
    pub(crate) fn setup(&mut self, table: FieldTable, field: CustomField, change: impl FnOnce(&mut FieldSetup)) {
        let fields = match table {
            FieldTable::Task => &mut self.task_fields,
            FieldTable::Resource => &mut self.resource_fields,
        };
        let setup = fields.entry(field).or_default();
        change(setup);
        if *setup == FieldSetup::default() {
            fields.remove(&field);
        }
    }

    /// A value as typed; none when it is empty or No.
    pub fn parse_field(&self, field: CustomField, text: &str) -> Result<Option<FieldValue>, ModelError> {
        let t = one_line(text);
        if t.is_empty() {
            return Ok(None);
        }
        let bad = |why: &str| ModelError::Invalid(format!("{field}: {:?} is not {why}", t.chars().take(40).collect::<String>()));
        let value = match field.kind {
            FieldKind::Text | FieldKind::OutlineCode => FieldValue::Text(t),
            FieldKind::Number => {
                FieldValue::Number(signed(&t, NUMBER_DIGITS, MAX_FIELD_NUMBER).ok_or_else(|| bad("a number of up to four decimal places"))?)
            }
            FieldKind::Flag => match t.to_lowercase().as_str() {
                "yes" | "true" | "1" => FieldValue::Yes,
                "no" | "false" | "0" => return Ok(None),
                _ => return Err(bad("Yes or No")),
            },
            FieldKind::Cost => {
                let (minus, rest) = t.strip_prefix('-').map_or((false, t.as_str()), |r| (true, r));
                let n = self.currency.parse(rest)?;
                FieldValue::Cost(if minus { -n } else { n })
            }
            FieldKind::Duration => {
                let (m, u) = parse_duration(&t, &self.options)?;
                FieldValue::Duration(m, u)
            }
            FieldKind::Date | FieldKind::Start | FieldKind::Finish => FieldValue::Date(t.parse().map_err(|_| bad("a date (YYYY-MM-DD)"))?),
        };
        value.check(field)?;
        Ok(Some(value))
    }

    /// A value as shown, which [`Project::parse_field`] reads back.
    pub fn field_text(&self, value: &FieldValue) -> String {
        match value {
            FieldValue::Text(t) => t.clone(),
            FieldValue::Number(n) => {
                let t = fixed_text(*n, NUMBER_DIGITS);
                if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_owned() } else { t }
            }
            FieldValue::Yes => "Yes".to_owned(),
            FieldValue::Cost(n) => self.currency.format(*n),
            FieldValue::Duration(m, u) => duration_text(*m, *u, &self.options),
            FieldValue::Date(d) => d.to_string(),
        }
    }

    /// Sets a task's field, or clears it.
    pub fn set_task_field(&mut self, id: TaskId, field: CustomField, value: Option<FieldValue>) -> Result<(), ModelError> {
        self.task(id)?;
        if let Some(v) = &value {
            self.admit(FieldTable::Task, field, v)?;
        }
        put(&mut self.task_mut(id)?.details.custom, field, value)
    }

    /// Sets a resource's field, or clears it.
    pub fn set_resource_field(&mut self, id: ResourceId, field: CustomField, value: Option<FieldValue>) -> Result<(), ModelError> {
        self.resource(id)?;
        if let Some(v) = &value {
            self.admit(FieldTable::Resource, field, v)?;
        }
        put(&mut self.resource_mut(id)?.details.custom, field, value)
    }

    /// Sets one of the tasks' fields on an assignment, or clears it.
    /// lean: no outline codes, as where Microsoft Project's files have an assignment's isn't known.
    pub fn set_assignment_field(
        &mut self,
        task: TaskId,
        resource: ResourceId,
        field: CustomField,
        value: Option<FieldValue>,
    ) -> Result<(), ModelError> {
        if field.kind() == FieldKind::OutlineCode {
            return Err(ModelError::Invalid("an assignment has no outline codes".into()));
        }
        if let Some(v) = &value {
            self.admit(FieldTable::Task, field, v)?;
        }
        let a = self.assignments.iter_mut().find(|a| a.task == task && a.resource == resource);
        let a = a.ok_or_else(|| ModelError::Invalid(format!("resource {resource} is not assigned to task {task}")))?;
        put(&mut a.custom, field, value)
    }

    /// Whether assignments with no value of a task's field show their task's.
    pub fn set_roll_down(&mut self, field: CustomField, on: bool) -> Result<(), ModelError> {
        if field.kind() == FieldKind::OutlineCode {
            return Err(ModelError::Invalid("an assignment has no outline codes".into()));
        }
        self.setup(FieldTable::Task, field, |s| s.roll_down = on);
        Ok(())
    }

    /// An assignment's value of a field: its own, else its task's where the field rolls down.
    /// `shown` is the task's, a formula's among them.
    pub fn assignment_field<'a>(&self, a: &'a crate::Assignment, field: CustomField, shown: &'a FieldValues) -> Option<&'a FieldValue> {
        let down = self.task_fields.get(&field).is_some_and(|s| s.roll_down);
        a.custom.get(&field).or_else(|| shown.get(&field).filter(|_| down))
    }

    /// Refuses names no command could have given: for a loaded file.
    pub fn check_fields(&self) -> Result<(), ModelError> {
        self.wbs.check()?;
        self.arrangement.check()?;
        self.leveling.check(self)?;
        self.check_saved()?;
        self.check_records()?;
        self.check_reports()?;
        self.check_column_looks()?;
        for (f, v) in self.assignments.iter().flat_map(|a| &a.custom) {
            v.check(*f)?;
            if f.kind() == FieldKind::OutlineCode {
                return Err(ModelError::Invalid("an assignment has no outline codes".into()));
            }
        }
        for table in [FieldTable::Task, FieldTable::Resource] {
            check_fields(self.fields(table))?;
            if table == FieldTable::Resource && self.fields(table).values().any(|s| s.rollup.is_some()) {
                return Err(ModelError::Invalid("a resource's field can't be rolled up".into()));
            }
            if table == FieldTable::Resource && self.fields(table).values().any(|s| s.roll_down) {
                return Err(ModelError::Invalid("a resource's field can't roll down".into()));
            }
            let values: Vec<&FieldValues> = self.custom_values(table).collect();
            let mut worked = self.fields(table).iter().filter(|(_, s)| !s.formula.is_empty()).map(|(f, _)| *f);
            if let Some(f) = worked.find(|f| values.iter().any(|v| v.contains_key(f))) {
                return Err(ModelError::Invalid(format!("{f} has a formula and typed values")));
            }
            for f in CustomField::all().filter(|f| f.kind == FieldKind::OutlineCode) {
                let none = crate::Lookup::default();
                if self.unlisted(table, f, self.lookup(table, f).unwrap_or(&none)).is_some() {
                    return Err(ModelError::Invalid(format!("a code in use isn't in {f}'s list")));
                }
            }
        }
        Ok(())
    }
}

fn put(values: &mut FieldValues, field: CustomField, value: Option<FieldValue>) -> Result<(), ModelError> {
    match value {
        Some(v) => {
            v.check(field)?;
            values.insert(field, v);
        }
        None => {
            values.remove(&field);
        }
    }
    Ok(())
}

fn check_fields(fields: &BTreeMap<CustomField, FieldSetup>) -> Result<(), ModelError> {
    let mut seen = std::collections::BTreeSet::new();
    for (f, s) in fields {
        s.lookup.check(*f)?;
        crate::rollup::check_rollup(*f, s.rollup)?;
        within(&s.formula, crate::MAX_FORMULA, "a formula")?;
        crate::indicator::check_indicators(&s.indicators)?;
        crate::indicator::check_indicators(s.summary_indicators.as_deref().unwrap_or_default())?;
        let on_summaries = s.formula_on_summaries && (s.rollup.is_some() || s.formula.is_empty());
        if on_summaries || (!s.formula.is_empty() && (!s.lookup.is_empty() || f.kind == FieldKind::OutlineCode)) {
            return Err(ModelError::Invalid(format!("{f} can't have that and a formula")));
        }
        check_name(&s.name)?;
        if !s.name.is_empty() && !seen.insert(s.name.to_lowercase()) {
            return Err(ModelError::Invalid(format!("another field is called {:?}", s.name)));
        }
    }
    Ok(())
}

fn check_name(name: &str) -> Result<(), ModelError> {
    within(name, MAX_FIELD_NAME, "a field's name")?;
    if one_line(name) != name {
        return Err(ModelError::Invalid("a field's name has control characters or blanks at its ends".into()));
    }
    if CustomField::from_name(name).is_some() {
        return Err(ModelError::Invalid(format!("another field is called {name:?}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Currency, FieldTable::Task as T, ResourceType};

    fn f(name: &str) -> CustomField {
        CustomField::from_name(name).unwrap()
    }

    fn plan() -> (Project, TaskId) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let id = p.add_task("Dig", 480).unwrap();
        (p, id)
    }

    #[test]
    fn there_are_130_fields_each_with_its_name() {
        assert_eq!(CustomField::all().count(), 30 + 20 + 20 + 6 * 10);
        assert!(CustomField::all().all(|x| CustomField::from_name(&x.to_string()) == Some(x)));
        for bad in ["", "Text", "Text0", "Text01", "Text31", "Number21", "Cost11", "Text999", "Text1x", "é1", "7"] {
            assert_eq!(CustomField::from_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn values_read_back_as_shown() {
        let (p, _) = plan();
        for (field, typed, shown) in [
            ("Text1", " Ann \n Lee ", "Ann   Lee"),
            ("Number2", "-1,234.5", "-1234.5"),
            ("Number2", "10", "10"),
            ("Flag3", "true", "Yes"),
            ("Duration1", "1.5w", "1.5w"),
            ("Finish10", "2026-02-28", "2026-02-28"),
        ] {
            let v = p.parse_field(f(field), typed).unwrap().unwrap();
            assert_eq!(p.field_text(&v), shown);
            assert_eq!(p.parse_field(f(field), shown).unwrap(), Some(v));
        }
        let cost = p.parse_field(f("Cost1"), "-12.50").unwrap().unwrap();
        assert_eq!(cost, FieldValue::Cost(-1_250));
        assert_eq!(p.parse_field(f("Cost1"), &p.field_text(&cost)).unwrap(), Some(cost));
        for (field, none) in [("Text1", "  "), ("Flag1", "no"), ("Number1", "")] {
            assert_eq!(p.parse_field(f(field), none).unwrap(), None);
        }
        for (field, bad) in [
            ("Number1", "1.23456"),
            ("Number1", "--1"),
            ("Number1", "15,50"),
            ("Number1", "-0,500"),
            ("Cost1", "-15,50"),
            ("Number1", "9999999999999"),
            ("Flag1", "perhaps"),
            ("Cost1", "ten"),
            ("Date1", "2026-02-30"),
            ("Duration1", "50%"),
            ("Text1", &"x".repeat(256)),
        ] {
            assert!(p.parse_field(f(field), bad).is_err(), "{field} {bad}");
        }
    }

    #[test]
    fn a_field_can_have_its_own_name() {
        let (mut p, id) = plan();
        p.set_field_name(T, f("Text1"), " Site ").unwrap();
        assert_eq!((p.field_name(T, f("Text1")), p.field_named(T, "site").unwrap()), ("Site".into(), f("Text1")));
        assert!(p.field_named(FieldTable::Resource, "Site").is_err(), "resources name their own");
        for bad in ["Text1", "number2", "SITE", &"x".repeat(101)] {
            assert!(p.set_field_name(T, f("Text2"), bad).is_err(), "{bad}");
        }
        p.set_field_name(T, f("Text1"), "text1").unwrap();
        assert!(p.task_fields.is_empty());
        p.set_task_field(id, f("Text1"), Some(FieldValue::Text("North".into()))).unwrap();
        assert!(p.set_task_field(id, f("Number1"), Some(FieldValue::Yes)).is_err(), "another type");
        p.set_task_field(id, f("Text1"), None).unwrap();
        assert!(p.tasks[0].details.is_empty());
    }

    #[test]
    fn costs_follow_the_currency_s_decimal_places() {
        let (mut p, id) = plan();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.set_task_field(id, f("Cost1"), Some(FieldValue::Cost(-1_250))).unwrap();
        p.set_resource_field(ann, f("Cost1"), Some(FieldValue::Cost(300))).unwrap();
        p.set_currency(Currency { digits: 0, ..p.currency.clone() }).unwrap();
        assert_eq!(p.tasks[0].details.custom[&f("Cost1")], FieldValue::Cost(-12));
        assert_eq!(p.resources[0].details.custom[&f("Cost1")], FieldValue::Cost(3));
    }
}
