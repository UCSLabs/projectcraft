//! What ProjectCraft keeps that MSPDI has no field for, carried in one task text custom field of
//! its own (Text30, aliased `ProjectCraft`), so a ProjectCraft round trip keeps it:
//!
//! - a task's Milestone mark when it is set (`milestone=yes` or `milestone=no`): MSPDI's
//!   `Milestone` flag can't tell a mark from a task that is a milestone by its duration;
//! - when each baseline slot was saved (`baseline=2026-11-02`, `baseline3=2026-12-01`), on the
//!   first task only: the schema has no field for it.
//!
//! Entries are `key=value`, separated by `; `. The field is found by its alias, so a file from
//! Microsoft Project, which has no such field, imports as before; one whose user moved or renamed
//! it keeps it as long as the alias stays. Unknown keys and unreadable values are ignored.

use crate::model::{BASELINE_SLOTS, Date};

/// Text30 (Task), as the `PjField` enumeration numbers it
/// (<https://learn.microsoft.com/office/vba/api/project.pjfield>).
pub(crate) const FIELD_ID: i64 = 188_744_016;
pub(crate) const FIELD_NAME: &str = "Text30";
pub(crate) const ALIAS: &str = "ProjectCraft";
/// A Text custom field holds at most 255 characters; a longer value isn't ours.
const MAX_LEN: usize = 255;

/// The field's value for a task: its mark and the saved dates it carries; `None` when empty.
pub(crate) fn value(mark: Option<bool>, saved: &[(u8, Date)]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(m) = mark {
        parts.push(format!("milestone={}", if m { "yes" } else { "no" }));
    }
    for (slot, d) in saved {
        let key = if *slot == 0 { "baseline".to_owned() } else { format!("baseline{slot}") };
        parts.push(format!("{key}={d}"));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// What a task's field holds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    pub mark: Option<bool>,
    pub saved: Vec<(u8, Date)>,
}

/// Reads the field's value; what it can't read is left out.
pub(crate) fn parse(text: &str) -> Own {
    let mut own = Own::default();
    if text.len() > MAX_LEN {
        return own;
    }
    for (key, v) in text.split(';').filter_map(|e| e.split_once('=')) {
        let (key, v) = (key.trim(), v.trim());
        if key == "milestone" {
            own.mark = match v {
                "yes" => Some(true),
                "no" => Some(false),
                _ => None,
            };
        } else if let Some(n) = key.strip_prefix("baseline") {
            let slot = if n.is_empty() { Some(0) } else { n.parse::<u8>().ok().filter(|s| *s > 0) };
            if let (Some(slot), Ok(d)) = (slot.filter(|s| *s < BASELINE_SLOTS), v.parse::<Date>())
                && !own.saved.iter().any(|(s, _)| *s == slot)
            {
                own.saved.push((slot, d));
            }
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_and_parse_round_trip_and_skip_junk() {
        let d = |s: &str| s.parse::<Date>().unwrap();
        let saved = [(0, d("2026-11-02")), (3, d("2026-12-01"))];
        let v = value(Some(false), &saved).unwrap();
        assert_eq!(v, "milestone=no; baseline=2026-11-02; baseline3=2026-12-01");
        assert_eq!(parse(&v), Own { mark: Some(false), saved: saved.to_vec() });
        assert_eq!(value(None, &[]), None);
        let junk = parse("milestone=maybe; baseline11=2026-01-01; baseline0=2026-01-01; baselineX=1; baseline=13/1/26; =; x");
        assert_eq!(junk, Own::default());
        assert_eq!(parse(&"a".repeat(MAX_LEN + 1)), Own::default());
    }
}
