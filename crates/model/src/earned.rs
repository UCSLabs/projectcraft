//! Earned value, as Microsoft Project's Earned Value table: what the baseline said would be spent
//! by the status date, what the work done was worth in it, and what was spent, with the variances,
//! indices and forecast these give. Worked out from a schedule and a date it is given, never from a
//! clock, and never stored.
//! lean: a baseline holds totals, so its cost is spread evenly over the working time between its
//! dates; and progress entered past the status date counts, as each day's isn't held.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::baseline::{Baseline, minutes_between};
use crate::{Currency, Date, ModelError, Moment, Outline, Project, Schedule, TaskId, div_half_even};

/// How a task's earned value is measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EarnedBy {
    /// By its physical % complete, not its % complete.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub physical: bool,
    /// Physical % complete, 0 to 100: how much of the work is really there, whatever time it took.
    #[serde(skip_serializing_if = "is_zero")]
    pub percent: u8,
}

pub(crate) fn is_zero(n: &u8) -> bool {
    *n == 0
}

impl EarnedBy {
    pub(crate) fn is_default(&self) -> bool {
        *self == EarnedBy::default()
    }
}

/// Money in minor units; by the status date but for the budget and forecasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EarnedValue {
    /// Planned value (BCWS): the baseline cost of the work due by the status date.
    pub planned: i64,
    /// Earned value (BCWP): the baseline cost of the work done.
    pub earned: i64,
    /// Actual cost (ACWP).
    pub actual: i64,
    /// Budget at completion (BAC): the baseline cost.
    pub budget: i64,
}

/// `100 × n / d`, to the nearest; none when there is nothing to divide by.
fn hundredths(n: i64, d: i64) -> Option<i64> {
    if d == 0 {
        return None;
    }
    let (n, d) = if d < 0 { (-i128::from(n), -i128::from(d)) } else { (i128::from(n), i128::from(d)) };
    i64::try_from(div_half_even(n.saturating_mul(100), d)).ok()
}

/// `n × part / whole`, kept to money that fits.
fn share(n: i64, part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        return 0;
    }
    i64::try_from(div_half_even(i128::from(n).saturating_mul(i128::from(part)), i128::from(whole))).unwrap_or(i64::MAX)
}

impl EarnedValue {
    fn add(&mut self, o: &EarnedValue) {
        self.planned = self.planned.saturating_add(o.planned);
        self.earned = self.earned.saturating_add(o.earned);
        self.budget = self.budget.saturating_add(o.budget);
    }

    /// SV: ahead of plan is positive.
    pub fn schedule_variance(&self) -> i64 {
        self.earned.saturating_sub(self.planned)
    }

    /// CV: under cost is positive.
    pub fn cost_variance(&self) -> i64 {
        self.earned.saturating_sub(self.actual)
    }

    /// SV as a % of the planned value.
    pub fn schedule_variance_percent(&self) -> Option<i64> {
        hundredths(self.schedule_variance(), self.planned)
    }

    /// CV as a % of the earned value.
    pub fn cost_variance_percent(&self) -> Option<i64> {
        hundredths(self.cost_variance(), self.earned)
    }

    /// SPI, in hundredths.
    pub fn schedule_index(&self) -> Option<i64> {
        hundredths(self.earned, self.planned)
    }

    /// CPI, in hundredths.
    pub fn cost_index(&self) -> Option<i64> {
        hundredths(self.earned, self.actual)
    }

    /// EAC: what is spent, and the rest of the budget at the cost index so far; at the budget's own
    /// rate while nothing is earned or spent.
    pub fn at_completion(&self) -> i64 {
        let left = self.budget.saturating_sub(self.earned);
        let rest = if self.earned > 0 && self.actual > 0 { share(left, self.actual, self.earned) } else { left };
        self.actual.saturating_add(rest)
    }

    /// VAC: the budget less the forecast.
    pub fn variance_at_completion(&self) -> i64 {
        self.budget.saturating_sub(self.at_completion())
    }

    /// TCPI, in hundredths: the index the rest must reach to end on budget.
    pub fn to_complete_index(&self) -> Option<i64> {
        hundredths(self.budget.saturating_sub(self.earned), self.budget.saturating_sub(self.actual))
    }
}

/// A column of the Earned Value table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EarnedColumn {
    Planned,
    Earned,
    Actual,
    ScheduleVariance,
    CostVariance,
    AtCompletion,
    Budget,
    VarianceAtCompletion,
    ScheduleVariancePercent,
    CostVariancePercent,
    ScheduleIndex,
    CostIndex,
    ToCompleteIndex,
}

impl EarnedColumn {
    /// As the table shows them, left to right.
    pub const ALL: [EarnedColumn; 13] = [
        EarnedColumn::Planned,
        EarnedColumn::Earned,
        EarnedColumn::Actual,
        EarnedColumn::ScheduleVariance,
        EarnedColumn::CostVariance,
        EarnedColumn::AtCompletion,
        EarnedColumn::Budget,
        EarnedColumn::VarianceAtCompletion,
        EarnedColumn::ScheduleVariancePercent,
        EarnedColumn::CostVariancePercent,
        EarnedColumn::ScheduleIndex,
        EarnedColumn::CostIndex,
        EarnedColumn::ToCompleteIndex,
    ];

    pub fn name(self) -> &'static str {
        match self {
            EarnedColumn::Planned => "Planned Value",
            EarnedColumn::Earned => "Earned Value",
            EarnedColumn::Actual => "AC",
            EarnedColumn::ScheduleVariance => "SV",
            EarnedColumn::CostVariance => "CV",
            EarnedColumn::AtCompletion => "EAC",
            EarnedColumn::Budget => "BAC",
            EarnedColumn::VarianceAtCompletion => "VAC",
            EarnedColumn::ScheduleVariancePercent => "SV%",
            EarnedColumn::CostVariancePercent => "CV%",
            EarnedColumn::ScheduleIndex => "SPI",
            EarnedColumn::CostIndex => "CPI",
            EarnedColumn::ToCompleteIndex => "TCPI",
        }
    }

    /// What it means, in a line.
    pub fn about(self) -> &'static str {
        match self {
            EarnedColumn::Planned => "Baseline cost of the work due by the status date",
            EarnedColumn::Earned => "Baseline cost of the work done",
            EarnedColumn::Actual => "Actual cost of the work done",
            EarnedColumn::ScheduleVariance => "Earned value less planned value: below zero is behind",
            EarnedColumn::CostVariance => "Earned value less actual cost: below zero is over cost",
            EarnedColumn::AtCompletion => "Estimate at completion: the cost forecast from progress so far",
            EarnedColumn::Budget => "Budget at completion: the baseline cost",
            EarnedColumn::VarianceAtCompletion => "Budget less estimate at completion",
            EarnedColumn::ScheduleVariancePercent => "Schedule variance as a part of planned value",
            EarnedColumn::CostVariancePercent => "Cost variance as a part of earned value",
            EarnedColumn::ScheduleIndex => "Earned value ÷ planned value: below 1 is behind",
            EarnedColumn::CostIndex => "Earned value ÷ actual cost: below 1 is over cost",
            EarnedColumn::ToCompleteIndex => "The cost index the rest needs to end on budget",
        }
    }

    pub fn text(self, v: &EarnedValue, currency: &Currency) -> String {
        let money = |n: i64| currency.format(n);
        let index = |n: Option<i64>| n.map_or_else(String::new, |n| crate::resource::fixed_text(n, 2));
        let percent = |n: Option<i64>| n.map_or_else(String::new, |n| format!("{n}%"));
        match self {
            EarnedColumn::Planned => money(v.planned),
            EarnedColumn::Earned => money(v.earned),
            EarnedColumn::Actual => money(v.actual),
            EarnedColumn::ScheduleVariance => money(v.schedule_variance()),
            EarnedColumn::CostVariance => money(v.cost_variance()),
            EarnedColumn::AtCompletion => money(v.at_completion()),
            EarnedColumn::Budget => money(v.budget),
            EarnedColumn::VarianceAtCompletion => money(v.variance_at_completion()),
            EarnedColumn::ScheduleVariancePercent => percent(v.schedule_variance_percent()),
            EarnedColumn::CostVariancePercent => percent(v.cost_variance_percent()),
            EarnedColumn::ScheduleIndex => index(v.schedule_index()),
            EarnedColumn::CostIndex => index(v.cost_index()),
            EarnedColumn::ToCompleteIndex => index(v.to_complete_index()),
        }
    }
}

impl Project {
    /// `own` of a baseline's amount that was due by a moment: evenly over its working time.
    fn due(&self, b: &Baseline, own: i64, by: Moment) -> i64 {
        if by >= b.finish {
            own
        } else if by <= b.start {
            0
        } else {
            let all = minutes_between(&self.calendar, b.start, b.finish);
            share(own, minutes_between(&self.calendar, b.start, by).min(all), all)
        }
    }

    /// What baseline `slot` had due by the end of each of `days`, and in all: its work or its cost,
    /// as `of` says. None when no task has that baseline.
    pub fn baseline_through(&self, slot: u8, days: &[Date], of: impl Fn(&Baseline) -> i64) -> Option<(Vec<i64>, i64)> {
        let children = Outline::of(self).children();
        let baseline = |row: usize| self.tasks.get(row)?.baselines.iter().find(|b| b.slot == slot);
        // What a task has in all, itself or in its subtasks.
        let mut whole = vec![0i64; self.tasks.len()];
        let (mut due, mut total, mut any) = (vec![0i64; days.len()], 0i64, false);
        for row in (0..self.tasks.len()).rev() {
            let below = children.get(row).into_iter().flatten().filter_map(|c| whole.get(*c)).fold(0i64, |sum, n| sum.saturating_add(*n));
            let mut all = below;
            if let Some(b) = baseline(row) {
                any = true;
                let own = of(b).saturating_sub(below).max(0);
                all = below.saturating_add(own);
                total = total.saturating_add(own);
                for (n, day) in due.iter_mut().zip(days) {
                    *n = n.saturating_add(self.due(b, own, Moment { date: *day, minute: 1440 }));
                }
            }
            if let Some(w) = whole.get_mut(row) {
                *w = all;
            }
        }
        any.then_some((due, total))
    }

    /// Each task's earned value to the end of `status`, a summary's with its subtasks', against the
    /// baseline the options name, and the whole project's.
    pub fn earned_value(&self, s: &Schedule, status: Date) -> (BTreeMap<TaskId, EarnedValue>, EarnedValue) {
        let slot = self.options.earned_baseline;
        let children = Outline::of(self).children();
        let by = Moment { date: status, minute: 1440 };
        let mut rows = vec![EarnedValue::default(); self.tasks.len()];
        // Subtasks come after their summary, so from the last row up each is ready before it.
        for (row, t) in self.tasks.iter().enumerate().rev() {
            let mut v = EarnedValue::default();
            children.get(row).into_iter().flatten().filter_map(|c| rows.get(*c)).for_each(|c| v.add(c));
            let dates = s.tasks.get(&t.id);
            if let Some(b) = t.baselines.iter().find(|b| b.slot == slot) {
                // Its own part: a summary's fixed cost.
                let own = b.cost.saturating_sub(v.budget).max(0);
                let due = self.due(b, own, by);
                let percent = i64::from(t.details.earned_by.percent.min(100));
                let earned = if t.details.earned_by.physical {
                    share(own, percent, 100)
                } else if t.is_complete() {
                    own
                } else if children.get(row).is_some_and(|c| !c.is_empty()) {
                    share(own, dates.map_or(0, |d| i64::from(d.percent_complete)), 100)
                } else {
                    share(own, t.actual_duration.clamp(0, t.duration.max(0)), t.duration)
                };
                v.add(&EarnedValue { planned: due, earned, actual: 0, budget: own });
            }
            v.actual = dates.map_or(0, |d| d.amounts.actual_cost);
            if let Some(r) = rows.get_mut(row) {
                *r = v;
            }
        }
        let mut total = EarnedValue { actual: s.totals.actual_cost, ..EarnedValue::default() };
        let outline = Outline::of(self);
        rows.iter().enumerate().filter(|(row, _)| outline.level(*row) <= 1).for_each(|(_, v)| total.add(v));
        (self.tasks.iter().map(|t| t.id).zip(rows).collect(), total)
    }

    /// Sets a task's physical % complete.
    pub fn set_physical_percent(&mut self, id: TaskId, percent: i64) -> Result<(), ModelError> {
        let n = u8::try_from(percent).ok().filter(|n| *n <= 100);
        let n = n.ok_or_else(|| ModelError::Invalid(format!("physical % complete {percent} is not between 0 and 100")))?;
        self.task_mut(id)?.details.earned_by.percent = n;
        Ok(())
    }

    /// Measures a task's earned value by its physical % complete, or by its % complete.
    pub fn set_earned_by_physical(&mut self, id: TaskId, physical: bool) -> Result<(), ModelError> {
        self.task_mut(id)?.details.earned_by.physical = physical;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, schedule};

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    /// Ten days from Monday 5 January for 1,000.00, all of it fixed cost.
    fn plan() -> (Project, TaskId) {
        let mut p = Project::new("t", d("2026-01-05"));
        let id = p.add_task("Dig", 4_800).unwrap();
        p.set_fixed_cost(id, 100_000).unwrap();
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        (p, id)
    }

    fn value(p: &Project, id: TaskId, status: &str) -> EarnedValue {
        p.earned_value(&schedule(p).unwrap(), d(status)).0[&id]
    }

    /// Half the time gone, 40% done, 500.00 spent.
    #[test]
    fn the_usual_worked_example() {
        let v = EarnedValue { planned: 50_000, earned: 40_000, actual: 50_000, budget: 100_000 };
        assert_eq!((v.schedule_variance(), v.cost_variance()), (-10_000, -10_000));
        assert_eq!((v.schedule_variance_percent(), v.cost_variance_percent()), (Some(-20), Some(-25)));
        assert_eq!((v.schedule_index(), v.cost_index()), (Some(80), Some(80)));
        assert_eq!((v.at_completion(), v.variance_at_completion()), (125_000, -25_000));
        assert_eq!(v.to_complete_index(), Some(120));
        let none = EarnedValue { budget: 100_000, ..EarnedValue::default() };
        assert_eq!((none.at_completion(), none.schedule_index(), none.cost_index()), (100_000, None, None));
        let huge = EarnedValue { planned: 1, earned: i64::MAX, actual: i64::MAX, budget: i64::MIN };
        let _ = (huge.at_completion(), huge.schedule_index(), huge.to_complete_index(), huge.variance_at_completion());
    }

    #[test]
    fn planned_value_grows_with_the_working_days_to_the_status_date() {
        let (p, id) = plan();
        for (status, planned) in [("2026-01-04", 0), ("2026-01-05", 10_000), ("2026-01-09", 50_000), ("2026-01-11", 50_000), ("2026-01-30", 100_000)]
        {
            assert_eq!(value(&p, id, status), EarnedValue { planned, budget: 100_000, ..EarnedValue::default() }, "{status}");
        }
    }

    #[test]
    fn earned_value_follows_progress_or_the_physical_share() {
        let (mut p, id) = plan();
        p.set_progress(id, &Progress { percent: Some(40), ..Progress::default() }).unwrap();
        let v = value(&p, id, "2026-01-09");
        assert_eq!((v.earned, v.actual), (40_000, 40_000));
        p.set_physical_percent(id, 25).unwrap();
        assert_eq!(value(&p, id, "2026-01-09").earned, 40_000, "not asked for yet");
        p.set_earned_by_physical(id, true).unwrap();
        assert_eq!(value(&p, id, "2026-01-09").earned, 25_000);
        assert!(p.set_physical_percent(id, 101).is_err() && p.set_physical_percent(id, -1).is_err());
        // Another baseline, which the plan doesn't have.
        p.options.earned_baseline = 3;
        assert_eq!(value(&p, id, "2026-01-09"), EarnedValue { actual: 40_000, ..EarnedValue::default() });
        p.options.earned_baseline = 11;
        assert!(p.options.check().is_err());
    }

    #[test]
    fn a_summary_and_the_project_add_up_their_tasks() {
        let (mut p, dig) = plan();
        let pour = p.add_task("Pour", 2_400).unwrap();
        p.set_fixed_cost(pour, 30_000).unwrap();
        let build = p.tasks[0].id;
        p.task_mut(pour).unwrap().outline_level = 2;
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        p.set_progress(pour, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        let (by_task, total) = p.earned_value(&schedule(&p).unwrap(), d("2026-01-30"));
        assert_eq!(dig, build);
        assert_eq!(by_task[&pour].earned, 30_000);
        assert_eq!((by_task[&build].budget, by_task[&build].planned), (130_000, 130_000));
        assert_eq!((total.budget, total.actual), (130_000, by_task[&build].actual));
    }
}
