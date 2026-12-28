//! Which rows a view shows and in what order: filter, sort, group and collapsed summaries, as
//! Microsoft Project's View tab. Only what is shown changes: links, outline and dates stay as they
//! are. The sheet and its bars read
//! the one list, [`SheetText::rows`]; a saved or exported file holds every task.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::custom::MAX_FIELD_TEXT;
use crate::details::within;
use crate::sheet::yes_no;
use crate::{Column, CustomField, Date, FieldKind, FieldValue, ModelError, Project, SheetText, TaskId, parse_duration};

/// Most fields a sort or a group goes by, as in Project's dialogs.
pub const MAX_KEYS: usize = 3;
/// Most tests in a filter.
pub const MAX_TESTS: usize = 50;

/// What a filter tests, and a sort or group goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum RowField {
    Id,
    Name,
    PercentComplete,
    TotalSlack,
    ActualStart,
    ActualFinish,
    Critical,
    Milestone,
    Summary,
    Active,
    Estimated,
    Column(Column),
}

impl RowField {
    /// Those that aren't columns of the Entry table.
    pub const OWN: [RowField; 11] = [
        RowField::Id,
        RowField::Name,
        RowField::PercentComplete,
        RowField::TotalSlack,
        RowField::ActualStart,
        RowField::ActualFinish,
        RowField::Critical,
        RowField::Milestone,
        RowField::Summary,
        RowField::Active,
        RowField::Estimated,
    ];

    /// Every one but the custom fields.
    pub fn all() -> impl Iterator<Item = RowField> {
        RowField::OWN.into_iter().chain(Column::ALL.map(RowField::Column))
    }

    pub fn name(self) -> &'static str {
        match self {
            RowField::Id => "ID",
            RowField::Name => "Task Name",
            RowField::PercentComplete => "% Complete",
            RowField::TotalSlack => "Total Slack",
            RowField::ActualStart => "Actual Start",
            RowField::ActualFinish => "Actual Finish",
            RowField::Critical => "Critical",
            RowField::Milestone => "Milestone",
            RowField::Summary => "Summary",
            RowField::Active => "Active",
            RowField::Estimated => "Estimated",
            RowField::Column(c) => c.name(),
        }
    }

    pub fn from_name(text: &str) -> Option<RowField> {
        let t = text.trim();
        RowField::OWN.into_iter().find(|f| f.name().eq_ignore_ascii_case(t)).or_else(|| Column::from_name(t).map(RowField::Column))
    }

    pub fn is_date(self) -> bool {
        matches!(self.kind(), Kind::Date)
    }

    fn kind(self) -> Kind {
        match self {
            RowField::Id | RowField::Column(Column::Priority) => Kind::Count,
            RowField::PercentComplete => Kind::Percent,
            RowField::TotalSlack | RowField::Column(Column::Duration | Column::LevelingDelay) => Kind::Minutes,
            RowField::Column(Column::Work) => Kind::Work,
            RowField::ActualStart | RowField::ActualFinish | RowField::Column(Column::Start | Column::Finish | Column::Deadline) => Kind::Date,
            RowField::Critical | RowField::Milestone | RowField::Summary | RowField::Active | RowField::Estimated => Kind::YesNo,
            RowField::Column(Column::EffortDriven) => Kind::YesNo,
            RowField::Column(Column::Cost | Column::FixedCost) => Kind::Money,
            RowField::Column(Column::Custom(f)) => Kind::Custom(f),
            RowField::Name | RowField::Column(Column::Predecessors | Column::ResourceNames | Column::Type | Column::Wbs | Column::Mode) => Kind::Text,
        }
    }
}

impl From<RowField> for String {
    fn from(f: RowField) -> String {
        f.name().to_owned()
    }
}

impl TryFrom<String> for RowField {
    type Error = String;

    fn try_from(text: String) -> Result<RowField, String> {
        RowField::from_name(&text).ok_or_else(|| format!("no field {:?} to arrange rows by", text.chars().take(40).collect::<String>()))
    }
}

/// How a field's typed value is read.
#[derive(Clone, Copy)]
enum Kind {
    Count,
    Percent,
    Minutes,
    Work,
    Money,
    Date,
    YesNo,
    Text,
    Custom(CustomField),
}

/// A row's value of a field, to compare. Text compares without case.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum RowValue {
    Number(i64),
    Date(Date),
    Text(String),
}

fn yes(on: bool) -> Option<RowValue> {
    Some(RowValue::Number(i64::from(on)))
}

fn text_value(text: &str) -> Option<RowValue> {
    (!text.is_empty()).then(|| RowValue::Text(text.to_lowercase()))
}

fn custom_value(f: CustomField, v: Option<&FieldValue>) -> Option<RowValue> {
    match v {
        None if f.kind() == FieldKind::Flag => yes(false),
        None => None,
        Some(FieldValue::Text(t)) => text_value(t),
        Some(FieldValue::Number(n) | FieldValue::Cost(n) | FieldValue::Duration(n, _)) => Some(RowValue::Number(*n)),
        Some(FieldValue::Yes) => yes(true),
        Some(FieldValue::Date(d)) => Some(RowValue::Date(*d)),
    }
}

/// A value typed for a field; none when empty, which stands for a row with no value.
fn typed(p: &Project, field: RowField, text: &str) -> Result<Option<RowValue>, ModelError> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let bad = |why: &str| ModelError::Invalid(format!("{}: {:?} is not {why}", field.name(), t.chars().take(40).collect::<String>()));
    let whole = |t: &str| t.trim().parse::<i64>().map_err(|_| bad("a whole number"));
    Ok(match field.kind() {
        Kind::Count => Some(RowValue::Number(whole(t)?)),
        Kind::Percent => Some(RowValue::Number(whole(t.trim_end_matches('%'))?)),
        Kind::Minutes => Some(RowValue::Number(parse_duration(t.trim_end_matches('?'), &p.options)?.0)),
        Kind::Work => Some(RowValue::Number(crate::parse_work(t, &p.options)?)),
        Kind::Money => Some(RowValue::Number(p.currency.parse(t)?)),
        Kind::Date => Some(RowValue::Date(t.parse().map_err(|_| bad("a date (YYYY-MM-DD)"))?)),
        Kind::YesNo => match t.to_lowercase().as_str() {
            "yes" | "true" | "1" => yes(true),
            "no" | "false" | "0" => yes(false),
            _ => return Err(bad("Yes or No")),
        },
        Kind::Text => text_value(t),
        Kind::Custom(f) => custom_value(f, p.parse_field(f, t)?.as_ref()),
    })
}

/// How a test compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Compare {
    Equals,
    DoesNotEqual,
    IsGreaterThan,
    IsAtLeast,
    IsLessThan,
    IsAtMost,
    Contains,
    DoesNotContain,
    /// From one value to another, both of them too: [`Compare::ends`].
    IsWithin,
    IsNotWithin,
}

impl Compare {
    pub const ALL: [Compare; 10] = [
        Compare::Equals,
        Compare::DoesNotEqual,
        Compare::IsGreaterThan,
        Compare::IsAtLeast,
        Compare::IsLessThan,
        Compare::IsAtMost,
        Compare::Contains,
        Compare::DoesNotContain,
        Compare::IsWithin,
        Compare::IsNotWithin,
    ];
    pub const NAMES: [&'static str; 10] = [
        "equals",
        "does not equal",
        "is greater than",
        "is greater than or equal to",
        "is less than",
        "is less than or equal to",
        "contains",
        "does not contain",
        "is within",
        "is not within",
    ];

    pub fn is_range(self) -> bool {
        matches!(self, Compare::IsWithin | Compare::IsNotWithin)
    }

    /// The two ends of a range as typed: `10; 20`, or `10,20` where that is the only comma.
    pub fn ends(text: &str) -> Option<(&str, &str)> {
        let (from, to) = text.split_once(';').or_else(|| text.split_once(',').filter(|(_, to)| !to.contains(',')))?;
        Some((from.trim(), to.trim())).filter(|(from, to)| !from.is_empty() && !to.is_empty() && !to.contains(';'))
    }

    pub fn name(self) -> &'static str {
        Compare::NAMES.get(self as usize).copied().unwrap_or("equals")
    }

    pub fn from_name(text: &str) -> Result<Compare, ModelError> {
        let t = text.trim();
        let found = Compare::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(t));
        found.ok_or_else(|| {
            ModelError::Invalid(format!("no test {:?}: use one of {}", t.chars().take(40).collect::<String>(), Compare::NAMES.join(", ")))
        })
    }
}

/// One test of a filter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowTest {
    pub field: RowField,
    pub compare: Compare,
    /// As typed; empty for a row with no value there.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

/// A test ready to run on every row.
pub(crate) struct Ready<'a> {
    test: &'a RowTest,
    value: Option<RowValue>,
    /// The end of a range; its start is `value`.
    to: Option<RowValue>,
    /// What Contains looks for.
    part: String,
}

impl<'a> Ready<'a> {
    /// A test ready to put to rows; refused when its value isn't one its field has.
    pub(crate) fn of(p: &Project, test: &'a RowTest) -> Result<Ready<'a>, ModelError> {
        let contains = matches!(test.compare, Compare::Contains | Compare::DoesNotContain);
        let (value, to) = if test.compare.is_range() {
            let (from, to) = Compare::ends(&test.value)
                .ok_or_else(|| ModelError::Invalid(format!("{}: a range has two values, such as 10; 20", test.field.name())))?;
            let (from, to) = (typed(p, test.field, from)?, typed(p, test.field, to)?);
            // Either way round.
            if from > to { (to, from) } else { (from, to) }
        } else {
            (if contains { None } else { typed(p, test.field, &test.value)? }, None)
        };
        Ok(Ready { test, value, to, part: test.value.trim().to_lowercase() })
    }

    pub(crate) fn passes(&self, sheet: &SheetText, row: usize) -> bool {
        self.check(|| sheet.row_value(row, self.test.field), || sheet.row_text(row, self.test.field))
    }

    /// Whether a custom field's value on its own passes: a resource's.
    pub(crate) fn passes_value(&self, p: &Project, field: CustomField, value: Option<&FieldValue>) -> bool {
        self.check(|| custom_value(field, value), || value.map(|v| p.field_text(v)).unwrap_or_default())
    }

    fn check(&self, value: impl Fn() -> Option<RowValue>, text: impl Fn() -> String) -> bool {
        let part = |has: bool| text().to_lowercase().contains(&self.part) == has;
        let order = |want: &[Ordering]| match (value(), &self.value) {
            (Some(a), Some(b)) => want.contains(&a.cmp(b)),
            // No value is neither more nor less than any.
            _ => false,
        };
        match self.test.compare {
            Compare::Equals => value() == self.value,
            Compare::DoesNotEqual => value() != self.value,
            Compare::IsGreaterThan => order(&[Ordering::Greater]),
            Compare::IsAtLeast => order(&[Ordering::Greater, Ordering::Equal]),
            Compare::IsLessThan => order(&[Ordering::Less]),
            Compare::IsAtMost => order(&[Ordering::Less, Ordering::Equal]),
            Compare::Contains => part(true),
            Compare::DoesNotContain => part(false),
            Compare::IsWithin | Compare::IsNotWithin => match (value(), &self.value, &self.to) {
                (Some(v), Some(from), Some(to)) => (*from <= v && v <= *to) == (self.test.compare == Compare::IsWithin),
                _ => false,
            },
        }
    }
}

/// Rows to show: those that pass every test of any one of the lists.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Filter {
    pub name: String,
    pub any: Vec<Vec<RowTest>>,
}

impl Filter {
    fn one(name: &str, tests: &[(RowField, Compare, &str)]) -> Filter {
        let tests = tests.iter().map(|(field, compare, value)| RowTest { field: *field, compare: *compare, value: (*value).to_owned() });
        Filter { name: name.to_owned(), any: vec![tests.collect()] }
    }

    /// The ready-made ones.
    pub fn built_in() -> Vec<Filter> {
        use Compare::{DoesNotEqual, Equals, IsGreaterThan, IsLessThan};
        let (done, active) = (RowField::PercentComplete, (RowField::Active, Equals, "Yes"));
        vec![
            Filter::one("Active Tasks", &[active]),
            Filter::one("Completed Tasks", &[(done, Equals, "100")]),
            Filter::one("Critical", &[(RowField::Critical, Equals, "Yes")]),
            Filter::one("In Progress Tasks", &[(done, IsLessThan, "100"), (RowField::ActualStart, DoesNotEqual, "")]),
            Filter::one("Incomplete Tasks", &[(done, IsLessThan, "100")]),
            Filter::one("Milestones", &[(RowField::Milestone, Equals, "Yes")]),
            Filter::one("Summary Tasks", &[(RowField::Summary, Equals, "Yes")]),
            Filter::one("Tasks With Deadlines", &[(RowField::Column(Column::Deadline), DoesNotEqual, "")]),
            Filter::one("Tasks With Estimated Durations", &[(RowField::Estimated, Equals, "Yes")]),
            Filter::one("Tasks With Fixed Cost", &[(RowField::Column(Column::FixedCost), IsGreaterThan, "0")]),
            Filter::one("Unstarted Tasks", &[(RowField::ActualStart, Equals, "")]),
        ]
    }

    fn check(&self) -> Result<(), ModelError> {
        within(&self.name, crate::MAX_FIELD_NAME, "a filter's name")?;
        if self.any.iter().map(Vec::len).sum::<usize>() > MAX_TESTS || self.any.len() > MAX_TESTS {
            return Err(ModelError::Invalid(format!("a filter holds at most {MAX_TESTS} tests")));
        }
        if self.any.is_empty() || self.any.iter().any(Vec::is_empty) {
            return Err(ModelError::Invalid("a filter needs a test".into()));
        }
        for t in self.any.iter().flatten() {
            within(&t.value, MAX_FIELD_TEXT, "a filter's value")?;
        }
        Ok(())
    }

    /// Refuses a value its field can't be compared with.
    fn check_values(&self, p: &Project) -> Result<(), ModelError> {
        self.any.iter().flatten().try_for_each(|t| Ready::of(p, t).map(|_| ()))
    }
}

/// A field to sort or group by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowKey {
    pub field: RowField,
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub descending: bool,
}

/// How the task sheet's rows are arranged. The default shows every task in ID order.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<Filter>,
    /// The filter colours the rows that pass, and hides none.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub highlight: bool,
    /// A row that passes comes without the summaries above it.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub without_summaries: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sort: Vec<RowKey>,
    /// Sorts through the outline, not within each summary.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub flat: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub group: Vec<RowKey>,
    /// Summaries whose subtasks are hidden.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub collapsed: BTreeSet<TaskId>,
}

impl Arrangement {
    pub fn is_default(&self) -> bool {
        *self == Arrangement::default()
    }

    /// Refuses one no command could have made. A filter's values aren't read: an option changed since
    /// (the currency) can make one unreadable, and the plan must still open.
    pub fn check(&self) -> Result<(), ModelError> {
        if self.sort.len() > MAX_KEYS || self.group.len() > MAX_KEYS {
            return Err(ModelError::Invalid(format!("rows are sorted and grouped by at most {MAX_KEYS} fields")));
        }
        self.filter.as_ref().map_or(Ok(()), Filter::check)
    }
}

/// A row a view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShownRow {
    /// A task, by its row (0-based).
    Task(usize),
    /// A heading over the `count` rows and headings after it that it holds.
    Group { level: usize, title: String, count: usize },
}

/// The rows a view shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShownRows {
    pub rows: Vec<ShownRow>,
    /// The task rows (0-based) a highlight filter picks out.
    pub highlighted: BTreeSet<usize>,
}

impl ShownRows {
    /// The tasks shown, by row, top to bottom.
    pub fn tasks(&self) -> impl Iterator<Item = usize> {
        self.rows.iter().filter_map(|r| if let ShownRow::Task(row) = r { Some(*row) } else { None })
    }

    /// The tasks (rows) under the heading on `line`, those of the headings under it as well.
    pub fn under(&self, line: usize) -> impl Iterator<Item = usize> {
        let count = if let Some(ShownRow::Group { count, .. }) = self.rows.get(line) { *count } else { 0 };
        let rows = self.rows.iter().skip(line.saturating_add(1)).take(count);
        rows.filter_map(|r| if let ShownRow::Task(row) = r { Some(*row) } else { None })
    }
}

impl SheetText<'_> {
    /// A row's value of `field`, or none when it has none.
    fn row_value(&self, row: usize, field: RowField) -> Option<RowValue> {
        let p = self.project();
        let t = p.tasks.get(row)?;
        let d = self.dates(t.id);
        let n = |n: i64| Some(RowValue::Number(n));
        let summary = self.is_summary(row);
        match field {
            RowField::Id => n(i64::try_from(row).unwrap_or(i64::MAX).saturating_add(1)),
            RowField::Name => text_value(&t.name),
            RowField::PercentComplete => n(i64::from(d.map_or_else(|| t.percent_complete(), |d| d.percent_complete))),
            RowField::TotalSlack => n(d?.slack),
            RowField::ActualStart => d.map_or(t.actual_start, |d| d.actual_start).map(|m| RowValue::Date(m.date)),
            RowField::ActualFinish => d.map_or(t.actual_finish, |d| d.actual_finish).map(|m| RowValue::Date(m.date)),
            RowField::Critical => yes(d.is_some_and(|d| d.critical)),
            RowField::Milestone => yes(!summary && t.milestone.unwrap_or(t.duration == 0)),
            RowField::Summary => yes(summary),
            RowField::Active => yes(!self.is_inactive(row)),
            RowField::Estimated => yes(t.estimated && !summary),
            RowField::Column(c) => match c {
                Column::Duration => n(t.duration),
                Column::Work => n(self.work_minutes(row)),
                Column::Start => d.map(|d| RowValue::Date(d.start)),
                Column::Finish => d.map(|d| RowValue::Date(d.finish)),
                Column::Deadline => t.deadline.map(RowValue::Date),
                Column::Cost => n(self.cost_minor(row)),
                Column::FixedCost => n(t.fixed_cost),
                Column::Priority => n(i64::from(t.priority)),
                Column::LevelingDelay => n(t.leveling_delay),
                Column::EffortDriven => yes(self.cell(row, c) == yes_no(true)),
                Column::Custom(f) => custom_value(f, self.custom(row, f)),
                Column::Predecessors | Column::ResourceNames | Column::Type | Column::Wbs | Column::Mode => text_value(&self.cell(row, c)),
            },
        }
    }

    /// A row's `field` as shown.
    pub fn row_text(&self, row: usize, field: RowField) -> String {
        let p = self.project();
        match (field, self.row_value(row, field)) {
            (RowField::Name, _) => self.name(row).to_owned(),
            (RowField::Column(c), _) => self.cell(row, c),
            (_, None) => String::new(),
            (_, Some(RowValue::Date(d))) => d.to_string(),
            (_, Some(RowValue::Text(t))) => t,
            (_, Some(RowValue::Number(n))) => match field.kind() {
                Kind::YesNo => yes_no(n != 0).to_owned(),
                Kind::Percent => format!("{n}%"),
                Kind::Minutes => crate::duration_text(n, crate::DurationUnit::Days, &p.options),
                _ => n.to_string(),
            },
        }
    }

    /// The different values of `field`, as shown, in the order it sorts in; no value is last.
    pub fn values(&self, field: RowField) -> Vec<String> {
        let mut all: Vec<(KeyValue, String)> =
            (0..self.len()).map(|row| (KeyValue { value: self.row_value(row, field), descending: false }, self.row_text(row, field))).collect();
        all.sort();
        let mut texts: Vec<String> = all.into_iter().map(|(_, text)| text).collect();
        texts.dedup();
        texts
    }

    /// The tasks (0-based rows) `filter` passes. One that can no longer be read, as when a
    /// currency has changed, passes none.
    fn passing(&self, filter: &Filter) -> Vec<bool> {
        let p = self.project();
        let lists: Vec<Vec<Ready>> = filter.any.iter().filter_map(|l| l.iter().map(|t| Ready::of(p, t).ok()).collect()).collect();
        (0..self.len()).map(|row| lists.iter().any(|l| l.iter().all(|t| t.passes(self, row)))).collect()
    }

    /// Rows in order by `keys`, each with its values of them: those with no value last, and in ID
    /// order where they tie.
    fn sorted(&self, rows: Vec<usize>, keys: &[RowKey]) -> Vec<(Vec<KeyValue>, usize)> {
        let value = |row: usize, k: &RowKey| KeyValue { value: self.row_value(row, k.field), descending: k.descending };
        let mut out: Vec<(Vec<KeyValue>, usize)> = rows.into_iter().map(|row| (keys.iter().map(|k| value(row, k)).collect(), row)).collect();
        out.sort();
        out
    }

    fn sort_rows(&self, rows: &mut Vec<usize>, keys: &[RowKey]) {
        if !keys.is_empty() {
            *rows = self.sorted(std::mem::take(rows), keys).into_iter().map(|(_, row)| row).collect();
        }
    }

    /// The rows to show, as the project's arrangement has them.
    pub fn rows(&self) -> ShownRows {
        let a = &self.project().arrangement;
        if a.is_default() {
            return ShownRows { rows: (0..self.len()).map(ShownRow::Task).collect(), highlighted: BTreeSet::new() };
        }
        let passing = a.filter.as_ref().map(|f| self.passing(f));
        let highlighted = match &passing {
            Some(on) if a.highlight => on.iter().enumerate().filter(|(_, on)| **on).map(|(row, _)| row).collect(),
            _ => BTreeSet::new(),
        };
        let mut keep = passing.filter(|_| !a.highlight).unwrap_or_else(|| vec![true; self.len()]);
        if !a.group.is_empty() {
            // Headings stand in for the outline.
            let rows: Vec<usize> = (0..self.len()).filter(|r| keep.get(*r) == Some(&true) && !self.is_summary(*r)).collect();
            let keys: Vec<RowKey> = a.group.iter().chain(&a.sort).copied().collect();
            let mut out = Vec::new();
            self.group_rows(&self.sorted(rows, &keys), &a.group, 0, &mut out);
            return ShownRows { rows: out, highlighted };
        }
        let children = crate::Outline::of(self.project()).children();
        if !a.without_summaries {
            // A summary's subtasks come after it, so from the last row up each is settled before it.
            for row in (0..self.len()).rev() {
                let below = children.get(row).is_some_and(|c| c.iter().any(|c| keep.get(*c) == Some(&true)));
                if let Some(k) = keep.get_mut(row) {
                    *k |= below;
                }
            }
        }
        let hidden = self.under_collapsed(&a.collapsed);
        let shown = |row: &usize| keep.get(*row) == Some(&true) && hidden.get(*row) != Some(&true);
        if a.sort.is_empty() || a.flat {
            let mut rows: Vec<usize> = (0..self.len()).filter(shown).collect();
            self.sort_rows(&mut rows, &a.sort);
            return ShownRows { rows: rows.into_iter().map(ShownRow::Task).collect(), highlighted };
        }
        // Each summary's subtasks sorted among themselves, the outline as it was.
        let mut roots: Vec<bool> = vec![true; self.len()];
        for c in children.iter().flatten() {
            if let Some(r) = roots.get_mut(*c) {
                *r = false;
            }
        }
        let mut top: Vec<usize> = roots.iter().enumerate().filter(|(_, root)| **root).map(|(row, _)| row).collect();
        self.sort_rows(&mut top, &a.sort);
        top.reverse();
        let (mut stack, mut rows) = (top, Vec::new());
        while let Some(row) = stack.pop() {
            if shown(&row) {
                rows.push(ShownRow::Task(row));
            }
            let mut under = children.get(row).cloned().unwrap_or_default();
            self.sort_rows(&mut under, &a.sort);
            stack.extend(under.into_iter().rev());
        }
        ShownRows { rows, highlighted }
    }

    /// Sorted rows under a heading for each value of the first key, and so on.
    fn group_rows(&self, rows: &[(Vec<KeyValue>, usize)], keys: &[RowKey], level: usize, out: &mut Vec<ShownRow>) {
        let Some((key, rest)) = keys.split_first() else {
            out.extend(rows.iter().map(|(_, row)| ShownRow::Task(*row)));
            return;
        };
        for run in rows.chunk_by(|(a, _), (b, _)| a.get(level) == b.get(level)) {
            let text = run.first().map_or_else(String::new, |(_, row)| self.row_text(*row, key.field));
            let title = format!("{}: {}", self.project().row_field_name(key.field), if text.is_empty() { "No Value" } else { &text });
            let at = out.len();
            out.push(ShownRow::Group { level, title, count: 0 });
            self.group_rows(run, rest, level.saturating_add(1), out);
            let held = out.len().saturating_sub(at).saturating_sub(1);
            if let Some(ShownRow::Group { count, .. }) = out.get_mut(at) {
                *count = held;
            }
        }
    }

    /// Whether each row is somewhere under a collapsed summary.
    fn under_collapsed(&self, collapsed: &BTreeSet<TaskId>) -> Vec<bool> {
        let mut inside: Option<u32> = None;
        let rows = self.project().tasks.iter().enumerate();
        rows.map(|(row, t)| {
            let level = self.level(row);
            if inside.is_some_and(|top| level > top) {
                return true;
            }
            inside = (collapsed.contains(&t.id) && self.is_summary(row)).then_some(level);
            false
        })
        .collect()
    }
}

/// A sort key's value: no value comes last whichever way it goes.
#[derive(PartialEq, Eq)]
struct KeyValue {
    value: Option<RowValue>,
    descending: bool,
}

impl Ord for KeyValue {
    fn cmp(&self, other: &Self) -> Ordering {
        match (&self.value, &other.value) {
            (Some(a), Some(b)) if self.descending => b.cmp(a),
            (Some(a), Some(b)) => a.cmp(b),
            (a, b) => a.is_none().cmp(&b.is_none()),
        }
    }
}

impl PartialOrd for KeyValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Project {
    /// What a field is called here: a custom field by its own name.
    pub fn row_field_name(&self, field: RowField) -> String {
        match field {
            RowField::Column(Column::Custom(f)) => self.field_name(crate::FieldTable::Task, f),
            f => f.name().to_owned(),
        }
    }

    /// The field called `text`, a custom field by either name.
    pub fn row_field_named(&self, text: &str) -> Result<RowField, ModelError> {
        if let Some(f) = RowField::from_name(text) {
            return Ok(f);
        }
        self.field_named(crate::FieldTable::Task, text).map(|f| RowField::Column(Column::Custom(f)))
    }

    /// Arranges the task sheet's rows.
    pub fn set_arrangement(&mut self, mut a: Arrangement) -> Result<(), ModelError> {
        a.check()?;
        a.filter.as_ref().map_or(Ok(()), |f| f.check_values(self))?;
        let ids: BTreeSet<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        a.collapsed.retain(|id| ids.contains(id));
        self.arrangement = a;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Units;

    /// 1 Build (2 Walls (3 Bricks 2d, 4 Mortar 1d), 5 Roof 3d), 6 Pay 0d.
    fn plan() -> Project {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, level, days) in [("Build", 1, 1), ("Walls", 2, 1), ("Bricks", 3, 2), ("Mortar", 3, 1), ("Roof", 2, 3), ("Pay", 1, 0)] {
            let id = p.add_task(name, days * 480).unwrap();
            p.task_mut(id).unwrap().outline_level = level;
        }
        p
    }

    /// The names shown, headings in brackets.
    fn shown(p: &Project) -> Vec<String> {
        let s = crate::schedule(p).unwrap();
        let sheet = SheetText::new(p, Some(&s));
        let text = |r: &ShownRow| match r {
            ShownRow::Task(row) => sheet.name(*row).to_owned(),
            ShownRow::Group { level, title, count } => format!("[{level} {title} {count}]"),
        };
        sheet.rows().rows.iter().map(text).collect()
    }

    fn arrange(p: &mut Project, change: impl FnOnce(&mut Arrangement)) -> Vec<String> {
        let mut a = Arrangement::default();
        change(&mut a);
        p.set_arrangement(a).unwrap();
        shown(p)
    }

    fn filter(field: &str, compare: Compare, value: &str) -> Option<Filter> {
        Some(Filter::one("mine", &[(RowField::from_name(field).unwrap(), compare, value)]))
    }

    fn key(field: &str, descending: bool) -> RowKey {
        RowKey { field: RowField::from_name(field).unwrap(), descending }
    }

    #[test]
    fn a_filter_keeps_the_summaries_above_what_passes() {
        let mut p = plan();
        assert_eq!(shown(&p), ["Build", "Walls", "Bricks", "Mortar", "Roof", "Pay"]);
        assert_eq!(arrange(&mut p, |a| a.filter = filter("Task Name", Compare::Contains, "BRICK")), ["Build", "Walls", "Bricks"]);
        let alone = |a: &mut Arrangement| (a.filter, a.without_summaries) = (filter("Task Name", Compare::Contains, "o"), true);
        assert_eq!(arrange(&mut p, alone), ["Mortar", "Roof"]);
        let mut p = plan();
        assert_eq!(
            arrange(&mut p, |a| (a.filter, a.without_summaries) = (filter("Duration", Compare::IsAtLeast, "3d"), true)).last().unwrap(),
            "Roof"
        );
        assert_eq!(arrange(&mut p, |a| (a.filter, a.highlight) = (filter("Milestone", Compare::Equals, "yes"), true)).len(), 6);
        let s = crate::schedule(&p).unwrap();
        assert_eq!(SheetText::new(&p, Some(&s)).rows().highlighted, BTreeSet::from([5]));
    }

    #[test]
    fn a_range_has_both_its_ends_in_it() {
        assert_eq!(Compare::ends("1,000; 2,000"), Some(("1,000", "2,000")));
        assert_eq!(Compare::ends("1d,3d"), Some(("1d", "3d")));
        for bad in ["", "5", "5;", ";5", "1,2,3", "1;2;3"] {
            assert_eq!(Compare::ends(bad), None, "{bad}");
        }
        let mut p = plan();
        let rows = |p: &mut Project, compare, value| arrange(p, |a| (a.filter, a.without_summaries) = (filter("ID", compare, value), true));
        let all = rows(&mut p, Compare::IsAtLeast, "1");
        assert_eq!(rows(&mut p, Compare::IsWithin, "2; 4"), all[1..4]);
        assert_eq!(rows(&mut p, Compare::IsWithin, "4,2"), all[1..4], "either way round");
        assert_eq!(rows(&mut p, Compare::IsNotWithin, "2; 4"), [&all[..1], &all[4..]].concat());
    }

    #[test]
    fn every_ready_made_filter_works() {
        let mut p = plan();
        let roof = p.tasks[4].id;
        p.task_mut(roof).unwrap().deadline = Some("2026-02-02".parse().unwrap());
        p.set_fixed_cost(roof, 100).unwrap();
        for f in Filter::built_in() {
            let name = f.name.clone();
            let got = arrange(&mut p, |a| (a.filter, a.without_summaries) = (Some(f), true));
            let want: Option<&[&str]> = match name.as_str() {
                "Milestones" => Some(&["Pay"]),
                "Summary Tasks" => Some(&["Build", "Walls"]),
                "Tasks With Deadlines" | "Tasks With Fixed Cost" => Some(&["Roof"]),
                "Completed Tasks" | "In Progress Tasks" | "Tasks With Estimated Durations" => Some(&[]),
                "Active Tasks" | "Incomplete Tasks" | "Unstarted Tasks" => Some(&["Build", "Walls", "Bricks", "Mortar", "Roof", "Pay"]),
                _ => None,
            };
            if let Some(want) = want {
                assert_eq!(got, want, "{name}");
            }
        }
    }

    #[test]
    fn a_sort_keeps_the_outline_unless_told_not_to() {
        let mut p = plan();
        assert_eq!(arrange(&mut p, |a| a.sort = vec![key("Task Name", true)]), ["Pay", "Build", "Walls", "Mortar", "Bricks", "Roof"]);
        let flat = |a: &mut Arrangement| (a.sort, a.flat) = (vec![key("Task Name", false)], true);
        assert_eq!(arrange(&mut p, flat), ["Bricks", "Build", "Mortar", "Pay", "Roof", "Walls"]);
        // No value comes last both ways, and ties keep ID order.
        p.tasks[3].deadline = Some("2026-02-02".parse().unwrap());
        for down in [false, true] {
            let got = arrange(&mut p, |a| (a.sort, a.flat) = (vec![key("Deadline", down)], true));
            assert_eq!(got, ["Mortar", "Build", "Walls", "Bricks", "Roof", "Pay"]);
        }
    }

    #[test]
    fn a_fields_values_come_in_its_own_order() {
        let mut p = plan();
        p.task_mut(p.tasks[4].id).unwrap().duration = 10 * 480;
        let s = crate::schedule(&p).unwrap();
        let sheet = SheetText::new(&p, Some(&s));
        assert_eq!(sheet.values(RowField::Id), ["1", "2", "3", "4", "5", "6"]);
        let days = sheet.values(RowField::Column(Column::Duration));
        assert_eq!(days.last().unwrap(), "10d", "{days:?}");
        assert_eq!(sheet.values(RowField::Column(Column::Deadline)), [""]);
    }

    #[test]
    fn groups_have_headings_in_place_of_summaries() {
        let mut p = plan();
        let r = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        for row in [2, 4] {
            p.assign(p.tasks[row].id, r, Some(Units::Work(10_000))).unwrap();
        }
        let got = arrange(&mut p, |a| (a.group, a.sort) = (vec![key("Resource Names", false)], vec![key("Task Name", true)]));
        assert_eq!(got, ["[0 Resource Names: Ann 2]", "Roof", "Bricks", "[0 Resource Names: No Value 2]", "Pay", "Mortar"]);
        let got = arrange(&mut p, |a| a.group = vec![key("Milestone", true), key("Resource Names", false)]);
        assert_eq!(got[..3], ["[0 Milestone: Yes 2]", "[1 Resource Names: No Value 1]", "Pay"]);
        assert_eq!(got[3], "[0 Milestone: No 5]");
    }

    #[test]
    fn a_collapsed_summary_hides_all_under_it() {
        let mut p = plan();
        let (build, walls, pay) = (p.tasks[0].id, p.tasks[1].id, p.tasks[5].id);
        assert_eq!(arrange(&mut p, |a| a.collapsed = [walls, pay, TaskId(99)].into()), ["Build", "Walls", "Roof", "Pay"]);
        assert_eq!(p.arrangement.collapsed.len(), 2, "one that isn't a task is forgotten");
        assert_eq!(arrange(&mut p, |a| (a.collapsed, a.sort) = ([build].into(), vec![key("Task Name", true)])), ["Pay", "Build"]);
    }

    #[test]
    fn what_can_t_be_read_is_refused() {
        let mut p = plan();
        for bad in [
            filter("Duration", Compare::Equals, "soon"),
            filter("Critical", Compare::Equals, "maybe"),
            filter("Start", Compare::IsLessThan, "Monday"),
            Some(Filter::default()),
        ] {
            assert!(p.set_arrangement(Arrangement { filter: bad, ..Arrangement::default() }).is_err());
        }
        assert!(p.set_arrangement(Arrangement { sort: vec![key("ID", false); MAX_KEYS + 1], ..Arrangement::default() }).is_err());
        assert!(p.arrangement.is_default());
        // A currency changed since leaves the filter showing nothing, not a plan that won't open.
        assert_eq!(arrange(&mut p, |a| a.filter = filter("Fixed Cost", Compare::IsLessThan, "£5")).len(), 6);
        p.set_currency(crate::Currency::new("USD", None, None).unwrap()).unwrap();
        p.check_fields().unwrap();
        assert!(shown(&p).is_empty());
        for f in RowField::all() {
            assert_eq!(RowField::from_name(f.name()), Some(f));
        }
    }
}
