//! What ProjectCraft keeps that MSPDI has no field for, carried in one task text custom field of
//! its own (the last text field the plan doesn't use, aliased `ProjectCraft`), so a ProjectCraft round trip keeps it:
//!
//! - a task's Milestone mark when it is set (`milestone=yes` or `milestone=no`): MSPDI's
//!   `Milestone` flag can't tell a mark from a task that is a milestone by its duration;
//! - when each baseline slot was saved (`baseline=2026-11-02`, `baseline3=2026-12-01`): the
//!   schema has no field for it;
//! - the task sheet's columns when not the default ones (`columns=Duration,Resource Names`), and
//!   how units show when not as a percentage (`units=Decimal`): the schema has no view settings.
//!
//! The project's entries (saved dates, columns, units) ride on the first tasks, each task taking
//! as many as fit in the field after its own mark; a plan without tasks has nowhere for them.
//! Entries are `key=value`, separated by `; `. The field is found by its alias (numbered when
//! the plan has a field so called: the highest is ours), so a file from
//! Microsoft Project, which has no such field, imports as before; one whose user moved or renamed
//! it keeps it as long as the alias stays. Unknown keys and unreadable values are ignored.

use crate::model::{BASELINE_SLOTS, Columns, Date, UnitsFormat};

/// Its name, by which an import finds it.
pub(crate) const ALIAS: &str = "ProjectCraft";

/// Which of the fields so called this name is: `ProjectCraft` itself, `ProjectCraft 2` and so on.
pub(crate) fn number(name: &str) -> Option<u32> {
    crate::chain_fields::number(name, ALIAS)
}
/// A Text custom field holds at most 255 characters; a longer value isn't ours.
const MAX_LEN: usize = 255;

/// The project's entries: when each baseline slot was saved, and its view settings when not the
/// defaults.
pub(crate) fn project_entries(saved: &[(u8, Date)], columns: &Columns, units: UnitsFormat) -> Vec<String> {
    let mut parts: Vec<String> =
        saved.iter().map(|(slot, d)| if *slot == 0 { format!("baseline={d}") } else { format!("baseline{slot}={d}") }).collect();
    if !columns.is_default() {
        parts.push(format!("columns={}", columns.shown().iter().map(|c| c.name()).collect::<Vec<_>>().join(",")));
    }
    if units != UnitsFormat::default() {
        parts.push(format!("units={}", units.name()));
    }
    parts
}

/// Each task's value of the field: its mark (`marks`, a task each), then each of the project's
/// `entries` that still fits, first tasks first, so one that doesn't fit holds back no other;
/// `None` when empty. What fits on no task is left out (the export check reports it).
pub(crate) fn values(marks: &[Option<bool>], mut entries: Vec<String>) -> Vec<Option<String>> {
    marks
        .iter()
        .map(|mark| {
            let mut v = mark.map(|m| format!("milestone={}", if m { "yes" } else { "no" })).unwrap_or_default();
            entries.retain(|e| {
                let fits = v.len() + 2 + e.len() <= MAX_LEN;
                if fits {
                    if !v.is_empty() {
                        v.push_str("; ");
                    }
                    v.push_str(e);
                }
                !fits
            });
            (!v.is_empty()).then_some(v)
        })
        .collect()
}

/// What a task's field holds.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Own {
    pub mark: Option<bool>,
    pub saved: Vec<(u8, Date)>,
    pub columns: Option<Columns>,
    pub units: Option<UnitsFormat>,
}

/// Whether every part of a value is an entry of ours.
pub(crate) fn is_ours(text: &str) -> bool {
    !text.trim().is_empty() && text.split(';').all(|part| parse(part) != Own::default())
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
        } else if key == "columns" {
            own.columns = Columns::from_names(v.split(',').filter(|n| !n.trim().is_empty())).ok();
        } else if key == "units" {
            own.units = UnitsFormat::ALL.into_iter().find(|u| u.name() == v);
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
    fn values_and_parse_round_trip_and_skip_junk() {
        let d = |s: &str| s.parse::<Date>().unwrap();
        let saved = [(0, d("2026-11-02")), (3, d("2026-12-01"))];
        let columns = Columns::from_names(["Duration", "Resource Names"]).unwrap();
        let entries = project_entries(&saved, &columns, UnitsFormat::Decimal);
        let v = values(&[Some(false), None], entries);
        assert_eq!(v, [Some("milestone=no; baseline=2026-11-02; baseline3=2026-12-01; columns=Duration,Resource Names; units=Decimal".into()), None]);
        let own = parse(v[0].as_deref().unwrap());
        assert_eq!(own, Own { mark: Some(false), saved: saved.to_vec(), columns: Some(columns), units: Some(UnitsFormat::Decimal) });
        assert_eq!(values(&[None], project_entries(&[], &Columns::default(), UnitsFormat::Percentage)), [None]);
        assert_eq!(parse("columns="), Own { columns: Some(Columns::new([])), ..Own::default() }, "every column hidden");
        let junk =
            parse("milestone=maybe; baseline11=2026-01-01; baseline0=2026-01-01; baselineX=1; baseline=13/1/26; columns=Nope; units=lots; =; x");
        assert_eq!(junk, Own::default());
        assert_eq!(parse(&"a".repeat(MAX_LEN + 1)), Own::default());
    }

    /// Every slot saved and every column shown don't fit one task's 255 characters: the rest
    /// ride on the next tasks, and none is longer than the field holds.
    #[test]
    fn entries_that_do_not_fit_ride_on_the_next_tasks() {
        let saved: Vec<(u8, Date)> = (0..BASELINE_SLOTS).map(|s| (s, Date::from_ymd(2026, 1, 5).unwrap())).collect();
        let entries = project_entries(&saved, &Columns::all(), UnitsFormat::Decimal);
        let v = values(&[Some(true), Some(false), None], entries);
        assert!(v.iter().flatten().all(|x| x.len() <= MAX_LEN), "{v:?}");
        assert!(v[1].is_some(), "the second task carries the rest: {v:?}");
        let got: Vec<Own> = v.iter().flatten().map(|x| parse(x)).collect();
        assert_eq!(got.iter().flat_map(|o| o.saved.clone()).collect::<Vec<_>>(), saved);
        assert_eq!(got.iter().find_map(|o| o.columns.clone()), Some(Columns::all()));
        assert_eq!(got.iter().find_map(|o| o.units), Some(UnitsFormat::Decimal));
    }

    /// One task with every slot saved has no room for every column shown: that entry is left out
    /// (the export check reports it), and the units format after it still rides.
    #[test]
    fn an_entry_that_fits_nowhere_holds_back_no_other() {
        let saved: Vec<(u8, Date)> = (0..BASELINE_SLOTS).map(|s| (s, Date::from_ymd(2026, 1, 5).unwrap())).collect();
        let v = values(&[None], project_entries(&saved, &Columns::all(), UnitsFormat::Decimal));
        let own = parse(v[0].as_deref().unwrap());
        assert_eq!((own.saved, own.columns, own.units), (saved, None, Some(UnitsFormat::Decimal)));
    }
}
