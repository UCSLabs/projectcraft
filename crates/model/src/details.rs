//! What a task says about itself besides its schedule: notes, a hyperlink and a WBS code, as
//! Microsoft Project's Notes, Hyperlink and WBS fields. None of it moves a date.

use serde::{Deserialize, Serialize};

use crate::{ModelError, Outline, Project, TaskId};

/// Most characters of a note.
pub const MAX_NOTES: usize = 32_000;
/// Most characters of a link's text, address or sub-address, and of a WBS code.
pub const MAX_DETAIL: usize = 2_000;
pub const MAX_WBS: usize = 255;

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
        cut
    }

    /// Refuses details no command could have set: for a loaded file.
    pub fn check(&self) -> Result<(), ModelError> {
        let mut fitted = self.clone();
        if fitted.fit() || fitted != *self {
            return Err(ModelError::Invalid("its notes, hyperlink or WBS code is too long, or has control characters or blanks at its ends".into()));
        }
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
    /// Each row's WBS code: the one typed, else its outline number.
    pub fn wbs_codes(&self) -> Vec<String> {
        let numbers = Outline::of(self).numbers();
        self.tasks.iter().zip(numbers).map(|(t, n)| if t.details.wbs.is_empty() { n } else { t.details.wbs.clone() }).collect()
    }

    /// Sets a task's notes; empty clears them.
    pub fn set_notes(&mut self, id: TaskId, text: &str) -> Result<(), ModelError> {
        let text = clean_notes(text);
        within(&text, MAX_NOTES, "the note")?;
        self.task_mut(id)?.details.notes = text;
        Ok(())
    }

    /// Sets a task's hyperlink; an empty one clears it.
    pub fn set_hyperlink(&mut self, id: TaskId, link: &Hyperlink) -> Result<(), ModelError> {
        let link = Hyperlink { text: one_line(&link.text), address: one_line(&link.address), sub_address: one_line(&link.sub_address) };
        for (t, what) in [(&link.text, "the text"), (&link.address, "the address"), (&link.sub_address, "the sub-address")] {
            within(t, MAX_DETAIL, what)?;
        }
        self.task_mut(id)?.details.hyperlink = link;
        Ok(())
    }

    /// Types a WBS code over a task's outline number; empty, or the number itself, goes back to it.
    pub fn set_wbs(&mut self, id: TaskId, code: &str) -> Result<(), ModelError> {
        let code = one_line(code);
        within(&code, MAX_WBS, "the WBS code")?;
        let number = self.tasks.iter().position(|t| t.id == id).and_then(|row| Outline::of(self).numbers().into_iter().nth(row));
        self.task_mut(id)?.details.wbs = if number.as_ref() == Some(&code) { String::new() } else { code };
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
}
