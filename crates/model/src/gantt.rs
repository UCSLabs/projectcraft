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

/// The colour of the text of each kind of row; none: the usual one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextColours {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub critical: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub late: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MarkColour>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<MarkColour>,
}

impl TextColours {
    fn is_default(&self) -> bool {
        *self == TextColours::default()
    }
}

/// How text is written, apart from its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Font {
    #[serde(skip_serializing_if = "crate::is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub underline: bool,
}

impl Font {
    pub fn is_plain(&self) -> bool {
        *self == Font::default()
    }

    /// Each part's name, and whether it is on.
    pub fn parts(&mut self) -> [(&'static str, &mut bool); 3] {
        [("bold", &mut self.bold), ("italic", &mut self.italic), ("underline", &mut self.underline)]
    }
}

/// How the text of each kind of row is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextFonts {
    #[serde(skip_serializing_if = "Font::is_plain")]
    pub critical: Font,
    #[serde(skip_serializing_if = "Font::is_plain")]
    pub late: Font,
    #[serde(skip_serializing_if = "Font::is_plain")]
    pub milestone: Font,
    #[serde(skip_serializing_if = "Font::is_plain")]
    pub summary: Font,
}

impl TextFonts {
    pub fn is_default(&self) -> bool {
        *self == TextFonts::default()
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
    #[serde(skip_serializing_if = "TextColours::is_default")]
    pub text_colours: TextColours,
    #[serde(skip_serializing_if = "TextFonts::is_default")]
    pub text_fonts: TextFonts,
    /// The colours behind it.
    #[serde(skip_serializing_if = "TextColours::is_default")]
    pub highlights: TextColours,
    /// A line under each row of the chart.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub row_lines: bool,
    pub shade_days_off: bool,
    /// A folded summary's bar has its subtasks' bars and milestones on it.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub roll_up: bool,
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
            text_colours: TextColours::default(),
            text_fonts: TextFonts::default(),
            highlights: TextColours::default(),
            row_lines: false,
            shade_days_off: true,
            roll_up: false,
        }
    }
}

impl GanttFormat {
    pub fn is_default(&self) -> bool {
        *self == GanttFormat::default()
    }
}

impl crate::Project {
    /// The rows whose bars show on the folded summary at `row`: the tasks below it with dates and a
    /// bar of their own.
    pub fn rolled_up_bars<'a>(&'a self, outline: &crate::Outline, row: usize, s: &'a crate::Schedule) -> Vec<(usize, &'a TaskDates)> {
        let folded = self.tasks.get(row).is_some_and(|t| self.arrangement.collapsed.contains(&t.id));
        if !self.gantt.roll_up || !folded {
            return Vec::new();
        }
        let below = row.saturating_add(1)..outline.subtree_end(row);
        let own = below.filter(|r| !outline.is_summary(*r)).filter_map(|r| {
            let t = self.tasks.get(r).filter(|t| !t.details.hide_bar)?;
            Some((r, s.tasks.get(&t.id).filter(|d| !d.inactive)?))
        });
        own.collect()
    }

    /// The colour of a task's text: its own, else its kind's, as the bars choose theirs.
    pub fn text_colour(&self, t: &crate::Task, dates: Option<&TaskDates>, summary: bool) -> Option<MarkColour> {
        let c = &self.gantt.text_colours;
        t.details.text_colour.or_else(|| self.of_kind(dates?, summary, [c.summary, c.milestone, c.late, c.critical]))
    }

    /// The colour behind a task's text: its own, else its kind's.
    pub fn highlight(&self, t: &crate::Task, dates: Option<&TaskDates>, summary: bool) -> Option<MarkColour> {
        let c = &self.gantt.highlights;
        t.details.highlight.or_else(|| self.of_kind(dates?, summary, [c.summary, c.milestone, c.late, c.critical]))
    }

    /// How a task's text is written: its own way, else its kind's.
    pub fn text_font(&self, t: &crate::Task, dates: Option<&TaskDates>, summary: bool) -> Font {
        let f = &self.gantt.text_fonts;
        let kind = || Some(self.of_kind(dates?, summary, [f.summary, f.milestone, f.late, f.critical]));
        t.details.text_font.or_else(kind).unwrap_or_default()
    }

    /// Of what summaries, milestones, late and critical tasks have, this one's: a summary's own, else
    /// the first of the others that it is and that has any.
    fn of_kind<T: Copy + Default + PartialEq>(&self, d: &TaskDates, is_summary: bool, [summary, milestone, late, critical]: [T; 4]) -> T {
        let any = |v: T| v != T::default();
        match () {
            () if is_summary => summary,
            () if d.milestone && any(milestone) => milestone,
            () if any(late) && self.status_date.is_some_and(|s| d.is_late(s)) => late,
            () if d.critical => critical,
            () => T::default(),
        }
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

    /// Build: Dig, and Sign off; only when folded, and only what has a bar.
    #[test]
    fn a_folded_summary_has_its_subtasks_bars() {
        let mut p = crate::Project::new("t", "2026-01-05".parse().unwrap());
        for (name, minutes) in [("Build", 480), ("Dig", 960), ("Sign off", 0), ("After", 480)] {
            p.add_task(name, minutes).unwrap();
        }
        p.tasks[1].outline_level = 2;
        p.tasks[2].outline_level = 2;
        let s = crate::schedule(&p).unwrap();
        let rows = |p: &crate::Project| -> Vec<usize> { p.rolled_up_bars(&crate::Outline::of(p), 0, &s).iter().map(|x| x.0).collect() };
        p.gantt.roll_up = true;
        assert!(rows(&p).is_empty(), "open: they have rows of their own");
        p.arrangement.collapsed.insert(p.tasks[0].id);
        assert_eq!(rows(&p), [1, 2]);
        p.tasks[1].details.hide_bar = true;
        assert_eq!(rows(&p), [2]);
        p.gantt.roll_up = false;
        assert!(rows(&p).is_empty());
    }

    #[test]
    fn a_row_s_text_takes_its_kind_s_colour_unless_it_has_its_own() {
        let mut p = crate::Project::new("t", "2026-01-05".parse().unwrap());
        let ids = [("All", 480), ("A", 960), ("Short", 480), ("Done", 0)].map(|(n, d)| p.add_task(n, d).unwrap());
        for id in &ids[1..] {
            p.task_mut(*id).unwrap().outline_level = 2;
        }
        use MarkColour::{Amber, Blue, Green, Grey, Red};
        p.gantt.text_colours = TextColours { critical: Some(Red), late: Some(Amber), milestone: Some(Blue), summary: Some(Grey) };
        let colours = |p: &crate::Project| {
            let s = crate::schedule(p).unwrap();
            let of = |(i, t): (usize, &crate::Task)| p.text_colour(t, s.tasks.get(&t.id), i == 0);
            p.tasks.iter().enumerate().map(of).collect::<Vec<_>>()
        };
        assert_eq!(colours(&p), [Some(Grey), Some(Red), None, Some(Blue)]);
        p.status_date = Some("2026-01-05".parse().unwrap());
        p.task_mut(ids[1]).unwrap().details.text_colour = Some(Green);
        assert_eq!(colours(&p), [Some(Grey), Some(Green), Some(Amber), Some(Blue)]);
        // So are the colours behind it, each apart from the text's.
        p.gantt.highlights = TextColours { critical: Some(Blue), ..TextColours::default() };
        p.task_mut(ids[3]).unwrap().details.highlight = Some(Red);
        let s = crate::schedule(&p).unwrap();
        let behind = p.tasks.iter().enumerate().map(|(i, t)| p.highlight(t, s.tasks.get(&t.id), i == 0)).collect::<Vec<_>>();
        assert_eq!(behind, [None, Some(Blue), None, Some(Red)]);
        // Fonts likewise; a task's own is instead of its kind's, not as well.
        let bold = Font { bold: true, ..Font::default() };
        let italic = Font { italic: true, ..Font::default() };
        p.gantt.text_fonts = TextFonts { summary: bold, critical: italic, ..TextFonts::default() };
        p.task_mut(ids[0]).unwrap().details.text_font = Some(italic);
        p.task_mut(ids[3]).unwrap().details.text_font = Some(Font::default());
        let s = crate::schedule(&p).unwrap();
        let fonts = p.tasks.iter().enumerate().map(|(i, t)| p.text_font(t, s.tasks.get(&t.id), i == 0)).collect::<Vec<_>>();
        assert_eq!(fonts, [italic, italic, Font::default(), Font::default()]);
    }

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
