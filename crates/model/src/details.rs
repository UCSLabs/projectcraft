//! What a task says about itself besides its schedule: notes, a hyperlink and a WBS code, as
//! Microsoft Project's Notes, Hyperlink and WBS fields. None of it moves a date.

use serde::{Deserialize, Serialize};

use crate::{ModelError, Outline, Project, TaskId};

/// Most characters of a note.
pub const MAX_NOTES: usize = 32_000;
/// Most characters of a link's text, address or sub-address, and of a WBS code.
pub const MAX_DETAIL: usize = 2_000;
pub const MAX_WBS: usize = 255;
/// Most characters of a project property, and of a task's contact.
pub const MAX_PROPERTY: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Details {
    /// Plain text; lines end in `\n`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(skip_serializing_if = "Hyperlink::is_empty")]
    pub hyperlink: Hyperlink,
    /// A code typed over the outline number; empty for the outline number.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub wbs: String,
    /// Its custom fields that have a value.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub custom: crate::FieldValues,
    #[serde(skip_serializing_if = "crate::EarnedBy::is_default")]
    pub earned_by: crate::EarnedBy,
    /// Who to ask about the task.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub contact: String,
    /// Its bar isn't drawn, in the Gantt Chart or the Calendar.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub hide_bar: bool,
    /// Leveling may not split it, or not move its assignments one by one.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub no_level_split: bool,
    #[serde(skip_serializing_if = "crate::is_false")]
    pub no_level_assignments: bool,
    /// When its fixed cost is spent; it moves the actual cost, never the cost.
    #[serde(skip_serializing_if = "crate::AccrueAt::is_prorated")]
    pub fixed_cost_accrual: crate::AccrueAt,
    /// What was really spent on it apart from its resources, typed in place of the share of its
    /// fixed cost worked out ([`crate::ActualCosts`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_fixed_cost: Option<i64>,
    /// The days that was typed on, when it was by day ([`crate::Project::set_task_day_actual_cost`]);
    /// they add up to it, or don't count.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub actual_fixed_days: std::collections::BTreeMap<crate::Date, i64>,
    /// Shown on the Timeline.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub on_timeline: bool,
    /// The colour of its text in the sheet; none: the usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_colour: Option<crate::MarkColour>,
    /// How its text is written in the sheet, whatever its kind's is; none: as its kind's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_font: Option<crate::Font>,
    /// The colour behind its text in the sheet; none: its kind's, or none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<crate::MarkColour>,
    /// The colour of its bar, whatever else would colour it; none: the usual one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_colour: Option<crate::MarkColour>,
    /// The plan it is really in: its row here is held at its dates there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external: Option<crate::External>,
}

/// What the plan says about itself, as Microsoft Project's file properties; its title is
/// [`Project::name`]. One line each.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Properties {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub manager: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub company: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
}

impl Properties {
    pub fn is_empty(&self) -> bool {
        *self == Properties::default()
    }

    /// Each property's name, and its text to change.
    pub fn parts(&mut self) -> [(&'static str, &mut String); 5] {
        [
            ("Subject", &mut self.subject),
            ("Author", &mut self.author),
            ("Manager", &mut self.manager),
            ("Company", &mut self.company),
            ("Category", &mut self.category),
        ]
    }

    /// Cleaned, and cut to what the model holds. Whether anything was cut.
    pub fn fit(&mut self) -> bool {
        self.parts().into_iter().fold(false, |cut, (_, t)| fit_line(t, MAX_PROPERTY) || cut)
    }

    /// Refuses properties no command could have set: for a loaded file.
    pub fn check(&self) -> Result<(), ModelError> {
        let mut fitted = self.clone();
        if fitted.fit() || fitted != *self {
            return Err(ModelError::Invalid(format!("a project property is one line of at most {MAX_PROPERTY} characters")));
        }
        Ok(())
    }
}

/// Makes `text` one line of at most `most` characters; whether it was cut.
fn fit_line(text: &mut String, most: usize) -> bool {
    *text = one_line(text);
    let long = text.chars().count() > most;
    if long {
        *text = text.chars().take(most).collect::<String>().trim().to_owned();
    }
    long
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hyperlink {
    /// What is shown; empty shows the address.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address: String,
    /// A place inside the address.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sub_address: String,
}

impl Hyperlink {
    pub fn is_empty(&self) -> bool {
        *self == Hyperlink::default()
    }

    /// Each part as one line; refused when one is too long.
    pub(crate) fn cleaned(&self) -> Result<Hyperlink, ModelError> {
        let link = Hyperlink { text: one_line(&self.text), address: one_line(&self.address), sub_address: one_line(&self.sub_address) };
        for (t, what) in [(&link.text, "the text"), (&link.address, "the address"), (&link.sub_address, "the sub-address")] {
            within(t, MAX_DETAIL, what)?;
        }
        Ok(link)
    }

    /// One from a file: cleaned, and cut to what is held. Whether anything was cut.
    pub fn fit(&mut self) -> bool {
        let mut d = Details { hyperlink: std::mem::take(self), ..Details::default() };
        let cut = d.fit();
        *self = d.hyperlink;
        cut
    }

    /// The address to open, if it is one that is safe to: a web page or an e-mail address, never
    /// a program or a file.
    pub fn url(&self) -> Option<String> {
        let a = self.address.trim();
        let lower = a.to_ascii_lowercase();
        let safe = ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) && !a.contains(char::is_whitespace);
        safe.then(|| if self.sub_address.is_empty() || lower.starts_with("mailto:") { a.to_owned() } else { format!("{a}#{}", self.sub_address) })
    }
}

/// One line of text: control characters as spaces, none at its ends.
pub(crate) fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).filter(|c| !is_noncharacter(*c)).collect::<String>().trim().to_owned()
}

/// Not text in any file format.
fn is_noncharacter(c: char) -> bool {
    matches!(c, '\u{FFFE}' | '\u{FFFF}')
}

/// `text` as a note holds it: lines ending in `\n`, tabs kept, no other control characters and
/// no blank at its ends.
pub fn clean_notes(text: &str) -> String {
    let lines = text.replace("\r\n", "\n").replace('\r', "\n");
    lines.chars().filter(|c| (!c.is_control() || matches!(c, '\n' | '\t')) && !is_noncharacter(*c)).collect::<String>().trim().to_owned()
}

pub(crate) fn within(text: &str, most: usize, what: &str) -> Result<(), ModelError> {
    if text.chars().count() > most {
        return Err(ModelError::Invalid(format!("{what} is longer than {most} characters")));
    }
    Ok(())
}

impl Details {
    pub fn is_empty(&self) -> bool {
        *self == Details::default()
    }

    /// Details from a file: cleaned, and cut to what the model holds. Whether anything was cut.
    pub fn fit(&mut self) -> bool {
        let mut cut = false;
        let mut keep = |text: &mut String, clean: String, most: usize| {
            *text = clean;
            if text.chars().count() > most {
                *text = text.chars().take(most).collect::<String>().trim().to_owned();
                cut = true;
            }
        };
        let notes = clean_notes(&self.notes);
        keep(&mut self.notes, notes, MAX_NOTES);
        for t in [&mut self.hyperlink.text, &mut self.hyperlink.address, &mut self.hyperlink.sub_address] {
            let clean = one_line(t);
            keep(t, clean, MAX_DETAIL);
        }
        let wbs = one_line(&self.wbs);
        keep(&mut self.wbs, wbs, MAX_WBS);
        let plan = self.external.as_mut().is_some_and(|x| fit_line(&mut x.plan, crate::external::MAX_PLAN));
        fit_line(&mut self.contact, MAX_PROPERTY) || plan || cut
    }

    /// Refuses details no command could have set: for a loaded file.
    pub fn check(&self) -> Result<(), ModelError> {
        let mut fitted = self.clone();
        if fitted.fit() || fitted != *self {
            return Err(ModelError::Invalid(
                "its notes, hyperlink, WBS code or contact is too long, or has control characters or blanks at its ends".into(),
            ));
        }
        if self.earned_by.percent > 100 {
            return Err(ModelError::Invalid("physical % complete is 0 to 100".into()));
        }
        crate::actual_cost::check_days(&self.actual_fixed_days)?;
        crate::custom::check_values(&self.custom)
    }
}

impl Outline {
    /// Each row's outline number: `1`, `1.1`, `1.2`, `2`.
    pub fn numbers(&self) -> Vec<String> {
        let mut at: Vec<u32> = Vec::new();
        self.levels
            .iter()
            .map(|level| {
                let level = usize::try_from(*level).unwrap_or(1).max(1);
                at.resize(level, 0);
                if let Some(n) = at.last_mut() {
                    *n = n.saturating_add(1);
                }
                at.iter().map(u32::to_string).collect::<Vec<_>>().join(".")
            })
            .collect()
    }
}

impl Project {
    /// Sets a task's notes; empty clears them.
    pub fn set_notes(&mut self, id: TaskId, text: &str) -> Result<(), ModelError> {
        let text = clean_notes(text);
        within(&text, MAX_NOTES, "the note")?;
        self.task_mut(id)?.details.notes = text;
        Ok(())
    }

    /// Sets a task's contact; empty clears it.
    pub fn set_contact(&mut self, id: TaskId, text: &str) -> Result<(), ModelError> {
        let text = one_line(text);
        within(&text, MAX_PROPERTY, "the contact")?;
        self.task_mut(id)?.details.contact = text;
        Ok(())
    }

    /// Sets a task's hyperlink; an empty one clears it.
    pub fn set_hyperlink(&mut self, id: TaskId, link: &Hyperlink) -> Result<(), ModelError> {
        let link = link.cleaned()?;
        self.task_mut(id)?.details.hyperlink = link;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Date;

    #[test]
    fn wbs_is_the_outline_number_unless_typed() {
        let mut p = Project::new("Shed", Date::EPOCH);
        for (name, level) in [("Base", 1), ("Dig", 2), ("Pour", 2), ("Walls", 1), ("Frame", 2)] {
            let id = p.add_task(name, 480).unwrap();
            p.task_mut(id).unwrap().outline_level = level;
        }
        assert_eq!(p.wbs_codes(), ["1", "1.1", "1.2", "2", "2.1"]);
        let pour = p.tasks[2].id;
        p.set_wbs(pour, " CIV-7\n").unwrap();
        assert_eq!(p.wbs_codes()[2], "CIV-7");
        p.set_wbs(pour, "1.2").unwrap();
        assert!(p.tasks[2].details.wbs.is_empty());
        assert!(p.set_wbs(pour, &"x".repeat(MAX_WBS + 1)).is_err());
    }

    #[test]
    fn notes_keep_their_lines_and_links_open_only_when_safe() {
        assert_eq!(clean_notes("  a\r\nb\rc\u{1}\t d \n"), "a\nb\nc\t d");
        let link = |a: &str| Hyperlink { address: a.into(), sub_address: "p2".into(), ..Hyperlink::default() }.url();
        assert_eq!(link("https://example.org/x").as_deref(), Some("https://example.org/x#p2"));
        assert_eq!(link("MAILTO:a@example.org").as_deref(), Some("MAILTO:a@example.org"));
        for bad in ["file:///etc/passwd", "C:\\run.exe", "javascript:alert(1)", "", "https://a b"] {
            assert_eq!(link(bad), None, "{bad}");
        }
        let mut d = Details { notes: "n".repeat(MAX_NOTES + 5), ..Details::default() };
        assert!(d.check().is_err() && d.fit() && d.check().is_ok());
    }

    /// Pour costs 100.00 on top, half done: prorated half is spent, all of it from the start, or
    /// none until the end.
    #[test]
    fn a_fixed_cost_is_spent_when_it_accrues() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let id = p.add_task("Pour", 960).unwrap();
        p.set_fixed_cost(id, 10_000).unwrap();
        let spent = |p: &Project| crate::schedule(p).unwrap().tasks[&id].amounts.actual_cost;
        for (percent, want) in [(0, [0, 0, 0]), (50, [10_000, 0, 5_000]), (100, [10_000; 3])] {
            p.set_progress(id, &crate::Progress { percent: Some(percent), ..Default::default() }).unwrap();
            for (accrual, want) in crate::AccrueAt::ALL.into_iter().zip(want) {
                p.task_mut(id).unwrap().details.fixed_cost_accrual = accrual;
                assert_eq!(spent(&p), want, "{percent}% {accrual:?}");
            }
        }
    }

    #[test]
    fn properties_are_one_line_each() {
        let mut d = Properties { author: " Ann\n Lee ".into(), company: "x".repeat(300), ..Properties::default() };
        assert!(d.check().is_err());
        assert!(d.fit());
        assert_eq!((d.author.as_str(), d.company.len()), ("Ann  Lee", MAX_PROPERTY));
        assert!(d.check().is_ok());
    }
}
