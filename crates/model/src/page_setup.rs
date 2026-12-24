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
    /// How large everything is, in percent.
    pub scale: u8,
    /// Shrunk to at most this many pages, instead of `scale`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fit: Option<u16>,
}

impl Default for PageSetup {
    fn default() -> Self {
        PageSetup { paper: Paper::A4, landscape: true, margin: 12, chart: true, legend: true, from: None, to: None, scale: 100, fit: None }
    }
}

impl PageSetup {
    /// The widest margin: every paper keeps room to print on.
    pub const MAX_MARGIN: u8 = 50;
    pub const MIN_SCALE: u8 = 25;
    pub const MAX_SCALE: u8 = 200;
    pub const MAX_FIT: u16 = 300;

    pub fn is_default(&self) -> bool {
        *self == PageSetup::default()
    }

    pub fn check(&self) -> Result<(), ModelError> {
        if self.margin > PageSetup::MAX_MARGIN {
            return Err(ModelError::Invalid(format!("a margin is at most {} mm", PageSetup::MAX_MARGIN)));
        }
        if !(PageSetup::MIN_SCALE..=PageSetup::MAX_SCALE).contains(&self.scale) {
            return Err(ModelError::Invalid(format!("the scale is from {} to {}%", PageSetup::MIN_SCALE, PageSetup::MAX_SCALE)));
        }
        if self.fit.is_some_and(|n| !(1..=PageSetup::MAX_FIT).contains(&n)) {
            return Err(ModelError::Invalid(format!("a plan is fitted to 1 to {} pages", PageSetup::MAX_FIT)));
        }
        if self.from.zip(self.to).is_some_and(|(a, b)| b < a) {
            return Err(ModelError::Invalid("the last day printed is before the first".into()));
        }
        Ok(())
    }

    /// What everything laid out is multiplied by.
    pub fn factor(&self) -> f32 {
        f32::from(self.scale.clamp(PageSetup::MIN_SCALE, PageSetup::MAX_SCALE)) / 100.0
    }

    /// The page's width and height, and its margin, in points before it is scaled.
    pub fn points(&self) -> (f32, f32, f32) {
        let k = self.factor();
        let (w, h) = self.paper.points();
        let (w, h) = (w / k, h / k);
        let margin = f32::from(self.margin.min(PageSetup::MAX_MARGIN)) * 72.0 / 25.4 / k;
        if self.landscape { (h, w, margin) } else { (w, h, margin) }
    }
}

/// Longest text one part of a header or footer holds, in characters.
pub const MAX_PAGE_TEXT: usize = 200;

/// What the head and the foot of each printed page say, on the left, in the middle and on the
/// right, with [`PageText::CODES`] in them for what differs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageText {
    pub header: [String; 3],
    pub footer: [String; 3],
}

impl Default for PageText {
    fn default() -> Self {
        let own = |t: [&str; 3]| t.map(str::to_owned);
        PageText { header: own(["[Project]", "", "[View]"]), footer: own(["[Status Date]", "", "Page [Page] of [Pages]"]) }
    }
}

impl PageText {
    /// The project's name, what is printed (or the task sheet's dates), the page's number, how
    /// many there are, the project's start and finish, its status date, and who made and runs it.
    pub const CODES: [&'static str; 10] =
        ["[Project]", "[View]", "[Page]", "[Pages]", "[Start]", "[Finish]", "[Status Date]", "[Author]", "[Manager]", "[Company]"];

    pub fn is_default(&self) -> bool {
        *self == PageText::default()
    }

    pub fn check(&self) -> Result<(), ModelError> {
        let long = |t: &String| t.chars().count() > MAX_PAGE_TEXT || t.chars().any(char::is_control);
        if self.header.iter().chain(&self.footer).any(long) {
            return Err(ModelError::Invalid(format!("a header or footer is one line of at most {MAX_PAGE_TEXT} characters")));
        }
        Ok(())
    }
}
