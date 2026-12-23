//! How the plan prints, as Microsoft Project's Page Setup: kept with the project, and no part of
//! the schedule.

use serde::{Deserialize, Serialize};

use crate::{Date, ModelError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Paper {
    #[default]
    A4,
    A3,
    Letter,
    Tabloid,
}

impl Paper {
    pub const ALL: [Paper; 4] = [Paper::A4, Paper::A3, Paper::Letter, Paper::Tabloid];
    pub const NAMES: [&'static str; 4] = ["A4", "A3", "Letter", "Tabloid"];

    pub fn name(self) -> &'static str {
        Paper::ALL.iter().position(|t| *t == self).and_then(|i| Paper::NAMES.get(i)).copied().unwrap_or("A4")
    }

    pub fn from_name(text: &str) -> Result<Paper, ModelError> {
        let found = Paper::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(text.trim()));
        found.ok_or_else(|| ModelError::Invalid(format!("the paper is one of {}", Paper::NAMES.join(", "))))
    }

    /// Its width and height upright, in points.
    fn points(self) -> (f32, f32) {
        match self {
            Paper::A4 => (595.28, 841.89),
            Paper::A3 => (841.89, 1190.55),
            Paper::Letter => (612.0, 792.0),
            Paper::Tabloid => (792.0, 1224.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageSetup {
    pub paper: Paper,
    pub landscape: bool,
    /// Every margin, in millimetres.
    pub margin: u8,
    /// Bars beside the sheet.
    pub chart: bool,
    /// What the bars mean, at the foot of each page.
    pub legend: bool,
    /// The days the bars run from and to; none: the whole plan.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Date>,
}

impl Default for PageSetup {
    fn default() -> Self {
        PageSetup { paper: Paper::A4, landscape: true, margin: 12, chart: true, legend: true, from: None, to: None }
    }
}

impl PageSetup {
    /// The widest margin: every paper keeps room to print on.
    pub const MAX_MARGIN: u8 = 50;

    pub fn is_default(&self) -> bool {
        *self == PageSetup::default()
    }

    pub fn check(&self) -> Result<(), ModelError> {
        if self.margin > PageSetup::MAX_MARGIN {
            return Err(ModelError::Invalid(format!("a margin is at most {} mm", PageSetup::MAX_MARGIN)));
        }
        if self.from.zip(self.to).is_some_and(|(a, b)| b < a) {
            return Err(ModelError::Invalid("the last day printed is before the first".into()));
        }
        Ok(())
    }

    /// The page's width and height, and its margin, in points.
    pub fn points(&self) -> (f32, f32, f32) {
        let (w, h) = self.paper.points();
        let margin = f32::from(self.margin.min(PageSetup::MAX_MARGIN)) * 72.0 / 25.4;
        if self.landscape { (h, w, margin) } else { (w, h, margin) }
    }
}
