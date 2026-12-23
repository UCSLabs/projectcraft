//! What the Gantt Chart's bars show, as Microsoft Project's Gantt Chart Format tab: kept with the
//! project, and no part of the schedule.

use serde::{Deserialize, Serialize};

use crate::{MarkColour, ModelError, TaskDates};

/// The text to the right of a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BarText {
    None,
    #[default]
    ResourceNames,
    Name,
    Dates,
    PercentComplete,
}

impl BarText {
    pub const ALL: [BarText; 5] = [BarText::ResourceNames, BarText::Name, BarText::Dates, BarText::PercentComplete, BarText::None];
    pub const NAMES: [&'static str; 5] = ["Resource Names", "Task Name", "Dates", "% Complete", "None"];

    pub fn name(self) -> &'static str {
        BarText::ALL.iter().position(|t| *t == self).and_then(|i| BarText::NAMES.get(i)).copied().unwrap_or("None")
    }

    pub fn from_name(text: &str) -> Result<BarText, ModelError> {
        let t = text.trim();
        let found = BarText::ALL.into_iter().find(|b| b.name().eq_ignore_ascii_case(t));
        found.ok_or_else(|| ModelError::Invalid(format!("bar text is one of {}", BarText::NAMES.join(", "))))
    }
}

/// The colour of each kind of bar; none: the usual one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BarColours {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub critical: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late: Option<MarkColour>,
    /// Every milestone, critical and late ones too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<MarkColour>,
}

impl BarColours {
    fn is_default(&self) -> bool {
        *self == BarColours::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GanttFormat {
    /// Critical tasks in their own colour.
    pub critical: bool,
    /// A line after a bar for its total slack.
    pub slack: bool,
    /// Tasks behind at the status date in their own colour.
    pub late: bool,
    /// The baseline shown, under each bar.
    pub baseline: bool,
    /// Which baseline the bars and the Tracking Gantt show: 0 is Baseline.
    #[serde(skip_serializing_if = "crate::earned::is_zero")]
    pub baseline_shown: u8,
    /// A line from where that baseline starts to where the task does.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub slippage: bool,
    /// Lines for the links.
    pub links: bool,
    pub text: BarText,
    #[serde(skip_serializing_if = "BarColours::is_default")]
    pub colours: BarColours,
    /// A line under each row of the chart.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub row_lines: bool,
    pub shade_days_off: bool,
}

impl Default for GanttFormat {
    fn default() -> Self {
        GanttFormat {
            critical: true,
            slack: false,
            late: false,
            baseline: false,
            baseline_shown: 0,
            slippage: false,
            links: true,
            text: BarText::ResourceNames,
            colours: BarColours::default(),
            row_lines: false,
            shade_days_off: true,
        }
    }
}

impl GanttFormat {
    pub fn is_default(&self) -> bool {
        *self == GanttFormat::default()
    }
}

impl TaskDates {
    /// Whether a task, not a summary, is behind at the end of `status`: it should have started and
    /// nothing is done, or what is done stops short of that day and of its finish.
    pub fn is_late(&self, status: crate::Date) -> bool {
        let short = self.complete_through.is_none_or(|m| m.date < status && m < self.finish_at);
        !self.inactive && self.percent_complete < 100 && self.start <= status && short
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_is_late_only_while_work_due_is_not_done() {
        let mut p = crate::Project::new("t", "2026-01-05".parse().unwrap());
        // Monday to Friday.
        let id = p.add_task("A", 5 * 480).unwrap();
        let late = |p: &crate::Project, day: &str| crate::schedule(p).unwrap().tasks[&id].is_late(day.parse().unwrap());
        assert!(!late(&p, "2026-01-04") && late(&p, "2026-01-05"));
        // Done to Wednesday's end.
        p.set_progress(id, &crate::Progress { percent: Some(60), ..Default::default() }).unwrap();
        assert!(!late(&p, "2026-01-07") && late(&p, "2026-01-08"));
        p.set_progress(id, &crate::Progress { percent: Some(100), ..Default::default() }).unwrap();
        assert!(!late(&p, "2026-02-01"));
    }

    #[test]
    fn bar_text_names_round_trip() {
        for t in BarText::ALL {
            assert_eq!(BarText::from_name(t.name()).unwrap(), t);
        }
        assert!(BarText::from_name("Fish").is_err());
    }
}
