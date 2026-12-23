//! Roll-ups: a task field's value on a summary row, worked out from the tasks under it as Microsoft
//! Project's "Calculation for task and group summary rows". Never stored; a value the summary was
//! given before it was one, or before the field had a roll-up, is kept but not shown.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::custom::MAX_FIELD_NUMBER;
use crate::{
    CustomField, Date, DurationUnit, FieldKind, FieldTable, FieldValue, FieldValues, MAX_MINUTES, MAX_MONEY, ModelError, Outline, Project, TaskId,
};

/// How a summary's value is worked out, in the order of Project XML's `RollupType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rollup {
    /// The most; for a flag, Yes if any is.
    Maximum,
    /// The least; for a flag, Yes if all are.
    Minimum,
    /// Every task under it, summaries too.
    CountAll,
    Sum,
    /// Over the tasks under it that aren't summaries; one with no value counts as 0.
    Average,
    /// Over the tasks one level down, a summary by its own roll-up.
    AverageFirstSublevel,
    CountFirstSublevel,
    CountNonsummaries,
}

impl Rollup {
    pub const ALL: [Rollup; 8] = [
        Rollup::Maximum,
        Rollup::Minimum,
        Rollup::CountAll,
        Rollup::Sum,
        Rollup::Average,
        Rollup::AverageFirstSublevel,
        Rollup::CountFirstSublevel,
        Rollup::CountNonsummaries,
    ];
    pub const NAMES: [&'static str; 8] =
        ["Maximum", "Minimum", "Count All", "Sum", "Average", "Average First Sublevel", "Count First Sublevel", "Count Nonsummaries"];

    pub fn name(self) -> &'static str {
        Rollup::NAMES.get(self as usize).copied().unwrap_or("Sum")
    }

    pub fn from_name(text: &str) -> Result<Rollup, ModelError> {
        crate::resource::pick(text.trim(), &Rollup::ALL, Rollup::name, "roll-up")
    }

    /// The ones a kind of field can have; text has none.
    pub fn of(kind: FieldKind) -> &'static [Rollup] {
        use Rollup::{Average, AverageFirstSublevel, Maximum, Minimum, Sum};
        match kind {
            FieldKind::Number => &Rollup::ALL,
            FieldKind::Cost | FieldKind::Duration => &[Maximum, Minimum, Sum, Average, AverageFirstSublevel],
            FieldKind::Date | FieldKind::Start | FieldKind::Finish | FieldKind::Flag => &[Maximum, Minimum],
            FieldKind::Text | FieldKind::OutlineCode => &[],
        }
    }
}

/// What the tasks at and under a row come to.
#[derive(Default, Clone, Copy)]
struct Totals {
    sum: i128,
    leaves: i128,
    /// Every row, itself too.
    rows: i128,
    max: Option<i64>,
    min: Option<i64>,
    any: bool,
    /// The row's own value: a summary's is its roll-up.
    own: i64,
}

/// `sum / n`, to the nearest.
fn mean(sum: i128, n: i128) -> i128 {
    let half = n / 2;
    sum.saturating_add(if sum < 0 { -half } else { half }).checked_div(n).unwrap_or(0)
}

fn number(value: &FieldValue) -> Option<i64> {
    match value {
        FieldValue::Number(n) | FieldValue::Cost(n) | FieldValue::Duration(n, _) => Some(*n),
        FieldValue::Yes => Some(1),
        FieldValue::Date(d) => Some(d.days_since(Date::EPOCH)),
        FieldValue::Text(_) => None,
    }
}

impl Project {
    pub fn rollup(&self, field: CustomField) -> Option<Rollup> {
        self.task_fields.get(&field).and_then(|s| s.rollup)
    }

    /// Has summary tasks show a roll-up in a field, or with none their own values.
    pub fn set_rollup(&mut self, field: CustomField, rollup: Option<Rollup>) -> Result<(), ModelError> {
        check_rollup(field, rollup)?;
        self.setup(FieldTable::Task, field, |s| s.rollup = rollup);
        Ok(())
    }

    /// Refuses to type over a roll-up.
    pub fn check_not_rolled_up(&self, ids: &[TaskId], field: CustomField) -> Result<(), ModelError> {
        if self.rollup(field).is_none() {
            return Ok(());
        }
        let outline = Outline::of(self);
        let chosen: std::collections::HashSet<TaskId> = ids.iter().copied().collect();
        match self.tasks.iter().enumerate().find(|(row, t)| chosen.contains(&t.id) && outline.is_summary(*row)) {
            Some((_, t)) => {
                Err(ModelError::Invalid(format!("{} of {:?} is rolled up from its subtasks", self.field_name(FieldTable::Task, field), t.name)))
            }
            None => Ok(()),
        }
    }

    /// Each summary row's custom fields as shown, its roll-ups among them; empty when no field has
    /// one, as then every row shows its own.
    pub fn rolled_values(&self) -> BTreeMap<usize, FieldValues> {
        let rolled: Vec<(CustomField, Rollup)> = self.task_fields.iter().filter_map(|(f, s)| Some((*f, s.rollup?))).collect();
        let mut out = BTreeMap::new();
        if rolled.is_empty() {
            return out;
        }
        let children = Outline::of(self).children();
        for (row, t) in self.tasks.iter().enumerate().filter(|(row, _)| children.get(*row).is_some_and(|c| !c.is_empty())) {
            let mut own = t.details.custom.clone();
            own.retain(|f, _| rolled.iter().all(|(r, _)| r != f));
            out.insert(row, own);
        }
        for (field, rollup) in rolled {
            self.roll_up(field, rollup, &children, &mut out);
        }
        out
    }

    fn roll_up(&self, field: CustomField, rollup: Rollup, children: &[Vec<usize>], out: &mut BTreeMap<usize, FieldValues>) {
        let dated = matches!(field.kind(), FieldKind::Date | FieldKind::Start | FieldKind::Finish);
        // One unit for all, or days when they differ.
        let mut units = self.tasks.iter().zip(children).filter(|(_, c)| c.is_empty()).filter_map(|(t, _)| match t.details.custom.get(&field) {
            Some(FieldValue::Duration(_, u)) => Some(*u),
            _ => None,
        });
        let unit = units.next().filter(|first| units.all(|u| u == *first)).unwrap_or(DurationUnit::Days);
        let mut totals = vec![Totals::default(); self.tasks.len()];
        // Subtasks come after their summary, so from the last row up each is ready before it.
        for (row, t) in self.tasks.iter().enumerate().rev() {
            let under = children.get(row).map_or(&[][..], Vec::as_slice);
            let mut all = Totals::default();
            if under.is_empty() {
                let n = t.details.custom.get(&field).and_then(number);
                // No value is 0, or for a date no date.
                let counted = if dated { n } else { Some(n.unwrap_or(0)) };
                let own = n.unwrap_or(0);
                all = Totals { sum: i128::from(own), leaves: 1, rows: 1, max: counted, min: counted, any: n.is_some(), own };
            } else {
                let mut firsts = 0i128;
                for c in under.iter().filter_map(|c| totals.get(*c)) {
                    firsts = firsts.saturating_add(i128::from(c.own));
                    all.sum = all.sum.saturating_add(c.sum);
                    all.leaves = all.leaves.saturating_add(c.leaves);
                    all.rows = all.rows.saturating_add(c.rows);
                    all.max = all.max.max(c.max);
                    all.min = [all.min, c.min].into_iter().flatten().min();
                    all.any |= c.any;
                }
                let first = i128::try_from(under.len()).unwrap_or(i128::MAX);
                let count = |n: i128| Some(n.saturating_mul(10_000));
                let some = |n: i128| all.any.then_some(n);
                let value = match rollup {
                    Rollup::Maximum => all.max.map(i128::from).and_then(some),
                    Rollup::Minimum => all.min.map(i128::from).and_then(some),
                    Rollup::Sum => some(all.sum),
                    Rollup::Average => some(mean(all.sum, all.leaves)),
                    Rollup::AverageFirstSublevel => some(mean(firsts, first)),
                    Rollup::CountAll => count(all.rows),
                    Rollup::CountFirstSublevel => count(first),
                    Rollup::CountNonsummaries => count(all.leaves),
                };
                all.rows = all.rows.saturating_add(1);
                let value = value.and_then(|n| value_of(field.kind(), n, unit));
                all.own = value.as_ref().and_then(number).unwrap_or(0);
                if let (Some(v), Some(values)) = (value, out.get_mut(&row)) {
                    values.insert(field, v);
                }
            }
            if let Some(slot) = totals.get_mut(row) {
                *slot = all;
            }
        }
    }
}

/// A worked-out number as a field's value, kept to what the field holds.
fn value_of(kind: FieldKind, n: i128, unit: DurationUnit) -> Option<FieldValue> {
    let kept = |least: i64, most: i64| i64::try_from(n.clamp(i128::from(least), i128::from(most))).unwrap_or(0);
    Some(match kind {
        FieldKind::Number => FieldValue::Number(kept(-MAX_FIELD_NUMBER, MAX_FIELD_NUMBER)),
        FieldKind::Cost => FieldValue::Cost(kept(-MAX_MONEY, MAX_MONEY)),
        FieldKind::Duration => FieldValue::Duration(kept(0, MAX_MINUTES), unit),
        FieldKind::Flag if n > 0 => FieldValue::Yes,
        FieldKind::Date | FieldKind::Start | FieldKind::Finish => FieldValue::Date(Date::EPOCH.add_days(i64::try_from(n).ok()?)?),
        FieldKind::Flag | FieldKind::Text | FieldKind::OutlineCode => return None,
    })
}

pub(crate) fn check_rollup(field: CustomField, rollup: Option<Rollup>) -> Result<(), ModelError> {
    match rollup {
        Some(r) if !Rollup::of(field.kind()).contains(&r) => Err(ModelError::Invalid(format!("{field} can't be rolled up by {}", r.name()))),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str) -> CustomField {
        CustomField::from_name(name).unwrap()
    }

    /// Build (Walls (Bricks, Mortar), Roof), then a task on its own.
    fn plan() -> Project {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, level) in [("Build", 1), ("Walls", 2), ("Bricks", 3), ("Mortar", 3), ("Roof", 2), ("Pay", 1)] {
            let id = p.add_task(name, 480).unwrap();
            p.task_mut(id).unwrap().outline_level = level;
        }
        p
    }

    /// `field` as Build and Walls show it, by each roll-up it can have.
    fn shown(p: &mut Project, field: &str) -> Vec<(&'static str, String, String)> {
        let field = f(field);
        let mut out = Vec::new();
        for r in Rollup::of(field.kind()) {
            p.set_rollup(field, Some(*r)).unwrap();
            let all = p.rolled_values();
            let text = |row: usize| all[&row].get(&field).map_or(String::new(), |v| p.field_text(v));
            out.push((r.name(), text(0), text(1)));
        }
        out
    }

    fn set(p: &mut Project, field: &str, values: [&str; 3]) {
        for (row, v) in [2, 3, 4].into_iter().zip(values) {
            let v = p.parse_field(f(field), v).unwrap();
            p.set_task_field(p.tasks[row].id, f(field), v).unwrap();
        }
    }

    #[test]
    fn numbers_roll_up_every_way() {
        let mut p = plan();
        set(&mut p, "Number1", ["10", "20", "6"]);
        let want = [
            ("Maximum", "20", "20"),
            ("Minimum", "6", "10"),
            ("Count All", "4", "2"),
            ("Sum", "36", "30"),
            ("Average", "12", "15"),
            ("Average First Sublevel", "10.5", "15"),
            ("Count First Sublevel", "2", "2"),
            ("Count Nonsummaries", "3", "2"),
        ];
        assert_eq!(shown(&mut p, "Number1"), want.map(|(r, a, b)| (r, a.to_owned(), b.to_owned())));
        // No value is 0, but a summary of none has none.
        set(&mut p, "Number2", ["-1", "", ""]);
        let got = shown(&mut p, "Number2");
        assert_eq!((got[0].1.as_str(), got[1].1.as_str(), got[4].1.as_str()), ("0", "-1", "-0.3333"));
        set(&mut p, "Number3", ["", "", "3"]);
        assert_eq!(shown(&mut p, "Number3")[3], ("Sum", "3".into(), String::new()));
    }

    #[test]
    fn dates_flags_and_durations_roll_up() {
        let mut p = plan();
        set(&mut p, "Date1", ["2026-03-02", "", "2026-05-01"]);
        assert_eq!(
            shown(&mut p, "Date1"),
            [("Maximum", "2026-05-01".into(), "2026-03-02".into()), ("Minimum", "2026-03-02".into(), "2026-03-02".into())]
        );
        set(&mut p, "Flag1", ["Yes", "Yes", "No"]);
        assert_eq!(shown(&mut p, "Flag1"), [("Maximum", "Yes".into(), "Yes".into()), ("Minimum", String::new(), "Yes".into())]);
        set(&mut p, "Duration1", ["4h", "2h", "6h"]);
        assert_eq!(shown(&mut p, "Duration1")[2], ("Sum", "12h".into(), "6h".into()));
        set(&mut p, "Duration1", ["4h", "2h", "1d"]);
        assert_eq!(shown(&mut p, "Duration1")[0].1, "1d");
    }

    #[test]
    fn a_roll_up_is_not_typed_over_and_hides_what_was_there() {
        let mut p = plan();
        let (build, n) = (p.tasks[0].id, f("Number1"));
        p.set_task_field(build, n, Some(FieldValue::Number(990_000))).unwrap();
        assert!(p.rolled_values().is_empty());
        p.set_rollup(n, Some(Rollup::Sum)).unwrap();
        assert!(!p.rolled_values()[&0].contains_key(&n));
        assert!(p.check_not_rolled_up(&[build], n).is_err());
        p.check_not_rolled_up(&[p.tasks[2].id], n).unwrap();
        assert!(p.set_rollup(f("Text1"), Some(Rollup::Sum)).is_err());
        assert!(p.set_rollup(f("Cost1"), Some(Rollup::CountAll)).is_err());
        p.set_rollup(n, None).unwrap();
        assert!(p.task_fields.is_empty() && p.tasks[0].details.custom.contains_key(&n));
        // The most every task can hold adds up to the most a field can.
        for t in &mut p.tasks {
            t.details.custom.insert(n, FieldValue::Number(MAX_FIELD_NUMBER));
        }
        p.set_rollup(n, Some(Rollup::Sum)).unwrap();
        assert_eq!(p.rolled_values()[&0][&n], FieldValue::Number(MAX_FIELD_NUMBER));
    }
}
