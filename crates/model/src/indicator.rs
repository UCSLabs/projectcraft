//! Graphical indicators: a mark beside a task field's value, chosen by tests on it, as Microsoft
//! Project's. The marks are shapes the program draws itself.

use serde::{Deserialize, Serialize};

use crate::arrange::Ready;
use crate::details::within;
use crate::resource::pick;
use crate::{Column, Compare, CustomField, FieldTable, MAX_FIELD_TEXT, ModelError, Project, RowField, RowTest, Schedule, SheetText, ShownFields};

/// Most tests a field's indicators have.
pub const MAX_INDICATORS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mark {
    #[default]
    Circle,
    Square,
    Diamond,
    Up,
    Down,
    Flag,
    Tick,
    Cross,
}

impl Mark {
    pub const ALL: [Mark; 8] = [Mark::Circle, Mark::Square, Mark::Diamond, Mark::Up, Mark::Down, Mark::Flag, Mark::Tick, Mark::Cross];
    pub const NAMES: [&'static str; 8] = ["Circle", "Square", "Diamond", "Up", "Down", "Flag", "Tick", "Cross"];

    pub fn name(self) -> &'static str {
        Mark::NAMES.get(self as usize).copied().unwrap_or("Circle")
    }

    pub fn from_name(text: &str) -> Result<Mark, ModelError> {
        pick(text.trim(), &Mark::ALL, Mark::name, "mark")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MarkColour {
    Red,
    Amber,
    #[default]
    Green,
    Blue,
    Grey,
}

impl MarkColour {
    pub const ALL: [MarkColour; 5] = [MarkColour::Red, MarkColour::Amber, MarkColour::Green, MarkColour::Blue, MarkColour::Grey];
    pub const NAMES: [&'static str; 5] = ["Red", "Amber", "Green", "Blue", "Grey"];

    pub fn name(self) -> &'static str {
        MarkColour::NAMES.get(self as usize).copied().unwrap_or("Grey")
    }

    pub fn from_name(text: &str) -> Result<MarkColour, ModelError> {
        pick(text.trim(), &MarkColour::ALL, MarkColour::name, "colour")
    }
}

/// The mark a value gets when it passes the test.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Indicator {
    pub compare: Compare,
    /// As typed; empty for no value.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    pub mark: Mark,
    pub colour: MarkColour,
}

fn test_of(field: CustomField, i: &Indicator) -> RowTest {
    RowTest { field: RowField::Column(Column::Custom(field)), compare: i.compare, value: i.value.clone() }
}

pub(crate) fn check_indicators(list: &[Indicator]) -> Result<(), ModelError> {
    if list.len() > MAX_INDICATORS {
        return Err(ModelError::Invalid(format!("a field's indicators have at most {MAX_INDICATORS} tests")));
    }
    list.iter().try_for_each(|i| within(&i.value, MAX_FIELD_TEXT, "an indicator's value"))
}

impl Project {
    /// The marks of a task field, the first whose test a value passes being the one it gets.
    pub fn set_indicators(&mut self, field: CustomField, list: Vec<Indicator>) -> Result<(), ModelError> {
        self.set_indicators_in(FieldTable::Task, field, list)
    }

    /// The marks of a task field on summary tasks; none for the other tasks'.
    pub fn set_summary_indicators(&mut self, field: CustomField, list: Option<Vec<Indicator>>) -> Result<(), ModelError> {
        check_indicators(list.as_deref().unwrap_or_default())?;
        for i in list.iter().flatten() {
            Ready::of(self, &test_of(field, i))?;
        }
        self.setup(FieldTable::Task, field, |s| s.summary_indicators = list);
        Ok(())
    }

    /// Each resource's marks, over its fields as shown in `values`.
    pub(crate) fn resource_marks(&self, values: &[crate::FieldValues]) -> std::collections::BTreeMap<(usize, CustomField), (Mark, MarkColour)> {
        let mut marks = std::collections::BTreeMap::new();
        for (field, s) in &self.resource_fields {
            let tests: Vec<RowTest> = s.indicators.iter().map(|i| test_of(*field, i)).collect();
            // One a damaged file has wrong marks nothing.
            let ready: Vec<_> = tests.iter().zip(&s.indicators).filter_map(|(t, i)| Some((Ready::of(self, t).ok()?, i))).collect();
            for (row, v) in values.iter().enumerate() {
                if let Some((_, i)) = ready.iter().find(|(r, _)| r.passes_value(self, *field, v.get(field))) {
                    marks.insert((row, *field), (i.mark, i.colour));
                }
            }
        }
        marks
    }

    /// [`Project::set_indicators`], of a task's or a resource's field.
    pub fn set_indicators_in(&mut self, table: FieldTable, field: CustomField, list: Vec<Indicator>) -> Result<(), ModelError> {
        check_indicators(&list)?;
        for i in &list {
            Ready::of(self, &test_of(field, i))?;
        }
        self.setup(table, field, |s| s.indicators = list);
        Ok(())
    }

    /// Adds each task's marks to its fields as shown.
    pub(crate) fn mark_fields(&self, schedule: Option<&Schedule>, shown: ShownFields) -> ShownFields {
        if self.task_fields.values().all(|s| s.all_indicators().next().is_none()) {
            return shown;
        }
        let sheet = SheetText::with_fields(self, schedule, shown);
        let mut marks = std::collections::BTreeMap::new();
        let outline = crate::Outline::of(self);
        for (field, s) in &self.task_fields {
            for summaries in [false, true] {
                let list = s.summary_indicators.as_ref().filter(|_| summaries).unwrap_or(&s.indicators);
                let tests: Vec<RowTest> = list.iter().map(|i| test_of(*field, i)).collect();
                // One a damaged file has wrong marks nothing.
                let ready: Vec<_> = tests.iter().zip(list).filter_map(|(t, i)| Some((Ready::of(self, t).ok()?, i))).collect();
                for row in (0..self.tasks.len()).filter(|row| !ready.is_empty() && outline.is_summary(*row) == summaries) {
                    if let Some((_, i)) = ready.iter().find(|(r, _)| r.passes(&sheet, row)) {
                        marks.insert((row, *field), (i.mark, i.colour));
                    }
                }
            }
        }
        let mut shown = sheet.into_fields();
        shown.marks = marks;
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FieldValue, Rollup};

    #[test]
    fn the_first_test_passed_gives_the_mark() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, level) in [("Phase", 1), ("A", 2), ("B", 2), ("C", 2)] {
            let id = p.add_task(name, 480).unwrap();
            p.task_mut(id).unwrap().outline_level = level;
        }
        let f = CustomField::from_name("Number1").unwrap();
        for (row, n) in [(1, 5), (2, 50)] {
            p.set_task_field(p.tasks[row].id, f, Some(FieldValue::Number(n * 10_000))).unwrap();
        }
        p.set_rollup(f, Some(Rollup::Sum)).unwrap();
        let i = |compare, value: &str, mark, colour| Indicator { compare, value: value.into(), mark, colour };
        let list = vec![
            i(Compare::IsGreaterThan, "52.5", Mark::Flag, MarkColour::Red),
            i(Compare::IsAtLeast, "10", Mark::Up, MarkColour::Amber),
            i(Compare::DoesNotEqual, "", Mark::Circle, MarkColour::Green),
        ];
        p.set_indicators(f, list.clone()).unwrap();
        let marks = |p: &Project| (0..4).map(|row| p.shown_fields(None).marks.get(&(row, f)).copied()).collect::<Vec<_>>();
        let want = [Some((Mark::Flag, MarkColour::Red)), Some((Mark::Circle, MarkColour::Green)), Some((Mark::Up, MarkColour::Amber)), None];
        assert_eq!(marks(&p), want);
        assert!(p.set_indicators(f, vec![i(Compare::Equals, "lots", Mark::Tick, MarkColour::Blue)]).is_err());
        assert!(p.set_indicators(f, vec![list[1].clone(); MAX_INDICATORS + 1]).is_err());
        // Summary tasks' own, or none for them.
        p.set_summary_indicators(f, Some(vec![i(Compare::IsWithin, "50; 60", Mark::Cross, MarkColour::Red)])).unwrap();
        assert_eq!(marks(&p)[0], Some((Mark::Cross, MarkColour::Red)));
        assert_eq!(marks(&p)[1..], want[1..]);
        p.set_summary_indicators(f, Some(Vec::new())).unwrap();
        assert_eq!((marks(&p)[0], marks(&p)[2]), (None, want[2]));
        p.set_summary_indicators(f, None).unwrap();
        assert_eq!(marks(&p), want);
        // A resource's, by what it shows.
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.set_resource_field(ann, f, Some(FieldValue::Number(200_000))).unwrap();
        p.set_indicators_in(FieldTable::Resource, f, list).unwrap();
        assert_eq!(p.shown_resource_fields(None).marks.get(&(0, f)), Some(&(Mark::Up, MarkColour::Amber)));
        p.set_indicators(f, Vec::new()).unwrap();
        assert!(p.shown_fields(None).marks.is_empty());
    }
}
