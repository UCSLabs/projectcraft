//! How a column of the task sheet looks: its width, and which side its text is on; and how wide
//! the Resource Sheet's columns are. What isn't set is as ProjectCraft has it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{FieldTable, ModelError, Project, ResourceFigure};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Centre,
    Right,
}

impl Align {
    pub const ALL: [Align; 3] = [Align::Left, Align::Centre, Align::Right];
    pub const NAMES: [&'static str; 3] = ["left", "centre", "right"];

    pub fn from_name(text: &str) -> Option<Align> {
        Align::NAMES.iter().position(|n| n.eq_ignore_ascii_case(text.trim())).and_then(|i| Align::ALL.get(i)).copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ColumnLook {
    /// In points.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

/// By the column's heading; a custom field's by its own name (`Text1`).
pub type ColumnLooks = BTreeMap<String, ColumnLook>;

/// More than there are columns, custom fields and all.
const MAX_LOOKS: usize = 1_000;

impl ColumnLook {
    pub const MIN_WIDTH: u16 = 24;
    pub const MAX_WIDTH: u16 = 2_000;

    fn check(&self) -> Result<(), ModelError> {
        let (least, most) = (ColumnLook::MIN_WIDTH, ColumnLook::MAX_WIDTH);
        if self.width.is_some_and(|w| !(least..=most).contains(&w)) {
            return Err(ModelError::Invalid(format!("a column is {least} to {most} points wide")));
        }
        Ok(())
    }
}

/// The Resource Sheet's columns but for its figures ([`ResourceFigure`]) and custom fields.
pub const RESOURCE_HEADINGS: [&str; 12] = [
    "Resource Name",
    "Type",
    "Material",
    "Initials",
    "Group",
    "Max. Units",
    "Std. Rate",
    "Ovt. Rate",
    "Cost/Use",
    "Accrue At",
    "Base Calendar",
    "Peak",
];

impl Project {
    /// Sets how wide a column of the Resource Sheet is, by its heading; `None` for as it was at first.
    pub fn set_resource_width(&mut self, column: &str, width: Option<u16>) -> Result<(), ModelError> {
        let t = column.trim();
        let own = RESOURCE_HEADINGS.into_iter().chain(ResourceFigure::ALL.map(ResourceFigure::name)).find(|h| h.eq_ignore_ascii_case(t));
        let name = match own {
            Some(name) => name,
            None => self.field_named(FieldTable::Resource, t)?.name(),
        };
        ColumnLook { width, align: None }.check()?;
        match width {
            Some(w) => self.resource_widths.insert(name.to_owned(), w),
            None => self.resource_widths.remove(name),
        };
        Ok(())
    }

    /// Sets how the column headed `column` looks; nothing set puts it back as it was at first.
    pub fn set_column_look(&mut self, column: &str, look: ColumnLook) -> Result<(), ModelError> {
        look.check()?;
        if look == ColumnLook::default() {
            self.column_looks.remove(column);
        } else {
            self.column_looks.insert(column.to_owned(), look);
        }
        Ok(())
    }

    /// Refuses looks no command could have made: for a loaded file.
    pub(crate) fn check_column_looks(&self) -> Result<(), ModelError> {
        let names = self.column_looks.keys().chain(self.resource_widths.keys());
        if self.column_looks.len().max(self.resource_widths.len()) > MAX_LOOKS || names.into_iter().any(|k| k.len() > 100) {
            return Err(ModelError::Invalid("too many columns have a width of their own".into()));
        }
        self.resource_widths.values().try_for_each(|w| ColumnLook { width: Some(*w), align: None }.check())?;
        self.column_looks.values().try_for_each(ColumnLook::check)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_widths_are_kept_by_heading() {
        let mut p = Project::new("t", "2026-03-02".parse().unwrap());
        for (typed, name) in [("std. rate", "Std. Rate"), ("ACTUAL COST", "Actual Cost"), ("text1", "Text1")] {
            p.set_resource_width(typed, Some(90)).unwrap();
            assert_eq!(p.resource_widths.get(name), Some(&90));
            p.set_resource_width(typed, None).unwrap();
        }
        assert!(p.resource_widths.is_empty());
        assert!(p.set_resource_width("Shoe size", Some(90)).is_err());
        assert!(p.set_resource_width("Group", Some(0)).is_err());
        // A file's own widths are checked too.
        p.resource_widths.insert("Group".into(), 1);
        assert!(p.check_fields().is_err());
    }
}
