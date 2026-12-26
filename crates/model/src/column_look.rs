//! How a column of the task sheet looks: its width, and which side its text is on. What isn't set
//! is as ProjectCraft has it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ModelError, Project};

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

impl Project {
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
        if self.column_looks.len() > MAX_LOOKS || self.column_looks.keys().any(|k| k.len() > 100) {
            return Err(ModelError::Invalid("too many columns have a width of their own".into()));
        }
        self.column_looks.values().try_for_each(ColumnLook::check)
    }
}
