//! Earned value, as Microsoft Project's Earned Value table: what the baseline said would be spent
//! by the status date, what the work done was worth in it, and what was spent, with the variances,
//! indices and forecast these give. Worked out from a schedule and a date it is given, never from a
//! clock, and never stored.
//! Only what was done and spent by the date counts, day by day ([`crate::progress_by_day`]): the
//! baseline cost × the % complete of each day up to it
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/bcwp-element>).
//! lean: a baseline holds totals, so its cost is spread evenly over the working time between its
//! dates.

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

/// Each task's earned value, a summary's with its subtasks', and the whole project's.
pub type EarnedValues = (BTreeMap<TaskId, EarnedValue>, EarnedValue);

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
    /// This and `o` together, spent as well.
    pub(crate) fn with(mut self, o: &EarnedValue) -> EarnedValue {
        self.add(o);
        EarnedValue { actual: self.actual.saturating_add(o.actual), ..self }
    }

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

/// When a plan's work was done and its money spent.
struct Timing {
    done: BTreeMap<TaskId, crate::DoneDays>,
    /// Each task's own actual cost by day.
    spent: BTreeMap<TaskId, BTreeMap<Date, i64>>,
}

impl Timing {
    fn new(p: &Project, s: &Schedule) -> Result<Timing, ModelError> {
        let amounts = crate::day_amounts(p, s)?;
        let done = crate::progress_by_day(p, s, &amounts)?;
        let mut spent: BTreeMap<TaskId, BTreeMap<Date, i64>> = BTreeMap::new();
        let each = amounts.assignments.iter().map(|((task, _), days)| (task, days)).chain(&amounts.fixed);
        for (task, days) in each {
            let own = spent.entry(*task).or_default();
            for (d, n) in &days.actual_cost {
                let e = own.entry(*d).or_insert(0);
                *e = e.saturating_add(*n);
            }
        }
        Ok(Timing { done, spent })
    }

    /// The same without the days between, for a plan of more than are walked: what is done by the end
    /// of `day`, evenly over the project's working time from its start to where it has got, and the
    /// rest the day after.
    fn coarse(p: &Project, s: &Schedule, day: Date) -> Timing {
        let by = Moment { date: day, minute: 1440 };
        let later = day.add_days(1).unwrap_or(day);
        // Of so many minutes from the actual start, those by then.
        let split = |d: &crate::TaskDates| {
            let start = d.actual_start.unwrap_or(d.start_at);
            let end = d.actual_finish.or(d.complete_through).unwrap_or(start);
            let all = minutes_between(&p.calendar, start, end);
            match all {
                _ if by >= end => (1, 1),
                _ if by <= start || all == 0 => (0, 1),
                _ => (minutes_between(&p.calendar, start, by).min(all), all),
            }
        };
        // On the last day there is nothing is later.
        let spread = |all: i64, now: i64| {
            let mut days = BTreeMap::from([(later, all.saturating_sub(now))]);
            let e = days.entry(day).or_insert(0);
            *e = e.saturating_add(now);
            days
        };
        let mut costs = s.own_actual_costs.clone();
        for ((task, _), a) in s.assignment_amounts.iter() {
            let e = costs.entry(*task).or_insert(0);
            *e = e.saturating_add(a.actual_cost);
        }
        let inactive = p.inactive_tasks();
        let children = Outline::of(p).children();
        let (mut rows, mut spent) = (vec![crate::DoneDays::default(); p.tasks.len()], BTreeMap::new());
        for (row, t) in p.tasks.iter().enumerate().rev() {
            let Some(d) = s.tasks.get(&t.id).filter(|_| !inactive.contains(&t.id)) else { continue };
            let (part, all) = split(d);
            let cost = costs.get(&t.id).copied().unwrap_or(0);
            spent.insert(t.id, spread(cost, share(cost, part, all)));
            let below = children.get(row).map(Vec::as_slice).unwrap_or_default();
            let mut out = crate::DoneDays { all: d.actual_duration.saturating_add(d.remaining_duration), ..Default::default() };
            if below.is_empty() {
                out.days = spread(d.actual_duration, share(d.actual_duration, part, all));
                out.finished = d.actual_finish.map(|m| m.date);
            } else {
                for (d, n) in below.iter().filter_map(|c| rows.get(*c)).flat_map(|x| &x.days) {
                    let e = out.days.entry(*d).or_insert(0);
                    *e = e.saturating_add(*n);
                }
                out.finished = d.actual_finish.map(|m| m.date);
            }
            if let Some(r) = rows.get_mut(row) {
                *r = out;
            }
        }
        Timing { done: p.tasks.iter().map(|t| t.id).zip(rows).collect(), spent }
    }

    /// A task's own actual cost by the end of `day`.
    fn spent(&self, task: TaskId, day: Date) -> i64 {
        self.spent.get(&task).map_or(0, |days| days.range(..=day).fold(0, |sum, (_, n)| sum.saturating_add(*n)))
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
    /// as `of` says, of the tasks `keep` does, inactive ones left out. None when none of them has that
    /// baseline.
    pub fn baseline_through(&self, slot: u8, days: &[Date], keep: impl Fn(TaskId) -> bool, of: impl Fn(&Baseline) -> i64) -> Option<(Vec<i64>, i64)> {
        let children = Outline::of(self).children();
        let inactive = self.inactive_tasks();
        let baseline = |row: usize| self.tasks.get(row)?.baselines.iter().find(|b| b.slot == slot);
        let counts = |row: usize| self.tasks.get(row).is_some_and(|t| !inactive.contains(&t.id) && keep(t.id));
        // What a task has in all, itself or in its subtasks, inactive ones too: the rest of a summary's is its own.
        let mut whole = vec![0i64; self.tasks.len()];
        let (mut due, mut total, mut any) = (vec![0i64; days.len()], 0i64, false);
        for row in (0..self.tasks.len()).rev() {
            let below = children.get(row).into_iter().flatten().filter_map(|c| whole.get(*c)).fold(0i64, |sum, n| sum.saturating_add(*n));
            let mut all = below;
            if let Some(b) = baseline(row) {
                let own = of(b).saturating_sub(below).max(0);
                all = below.saturating_add(own);
                if counts(row) {
                    any = true;
                    total = total.saturating_add(own);
                    for (n, day) in due.iter_mut().zip(days) {
                        *n = n.saturating_add(self.due(b, own, Moment { date: *day, minute: 1440 }));
                    }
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
    pub fn earned_value(&self, s: &Schedule, status: Date) -> EarnedValues {
        let timing = Timing::new(self, s).unwrap_or_else(|_| Timing::coarse(self, s, status));
        let (rows, total) = self.earned_by(s, status, status, &timing);
        (self.tasks.iter().map(|t| t.id).zip(rows).collect(), total)
    }

    /// The whole project's earned value at the end of each of `days`, as known at `status`: one
    /// after it is as at `status` itself. An error when the plan spans more days than are walked.
    pub fn earned_through(&self, s: &Schedule, days: &[Date], status: Date) -> Result<Vec<EarnedValue>, ModelError> {
        let timing = Timing::new(self, s)?;
        Ok(days.iter().map(|day| self.earned_by(s, (*day).min(status), status, &timing).1).collect())
    }

    /// What `of` makes of [`Project::earned_value`] at the end of each of `days`, as known at `status`:
    /// one day's rows are let go before the next's are worked out.
    pub fn earned_each_through<T>(&self, s: &Schedule, days: &[Date], status: Date, of: impl Fn(EarnedValues) -> T) -> Result<Vec<T>, ModelError> {
        let timing = Timing::new(self, s)?;
        let one = |day: &Date| {
            let (rows, total) = self.earned_by(s, (*day).min(status), status, &timing);
            of((self.tasks.iter().map(|t| t.id).zip(rows).collect(), total))
        };
        Ok(days.iter().map(one).collect())
    }

    /// Each row's earned value at the end of `day`, and the project's; `status` is when the plan is
    /// reported as of.
    fn earned_by(&self, s: &Schedule, day: Date, status: Date, timing: &Timing) -> (Vec<EarnedValue>, EarnedValue) {
        let slot = self.options.earned_baseline;
        let outline = Outline::of(self);
        let children = outline.children();
        let by = Moment { date: day, minute: 1440 };
        let inactive = self.inactive_tasks();
        let mut rows = vec![EarnedValue::default(); self.tasks.len()];
        // What each has in its baseline with its subtasks', inactive ones too: the rest of a summary's is its own.
        let mut whole = vec![0i64; self.tasks.len()];
        // Subtasks come after their summary, so from the last row up each is ready before it.
        for (row, t) in self.tasks.iter().enumerate().rev() {
            let mut v = EarnedValue::default();
            for c in children.get(row).into_iter().flatten().filter_map(|c| rows.get(*c)) {
                v.add(c);
                v.actual = v.actual.saturating_add(c.actual);
            }
            let dates = s.tasks.get(&t.id);
            let below = children.get(row).into_iter().flatten().filter_map(|c| whole.get(*c)).fold(0i64, |sum, n| sum.saturating_add(*n));
            let baseline = t.baselines.iter().find(|b| b.slot == slot);
            // Its own part: a summary's fixed cost.
            let own = baseline.map_or(0, |b| b.cost.saturating_sub(below).max(0));
            if let Some(w) = whole.get_mut(row) {
                *w = below.saturating_add(own);
            }
            // An inactive task is planned and earned no more than it is done.
            if let Some(b) = baseline.filter(|_| !inactive.contains(&t.id)) {
                let due = self.due(b, own, by);
                let percent = i64::from(t.details.earned_by.percent.min(100));
                let physical = t.details.earned_by.physical;
                let earned = if physical {
                    share(own, percent, 100)
                } else if t.is_complete() {
                    own
                } else if children.get(row).is_some_and(|c| !c.is_empty()) {
                    share(own, dates.map_or(0, |d| i64::from(d.percent_complete)), 100)
                } else {
                    share(own, t.actual_duration.clamp(0, t.duration.max(0)), t.duration)
                };
                let earned = if physical {
                    self.physical_by(dates, earned, by, status)
                } else {
                    timing.done.get(&t.id).map_or(0, |done| done.share_through(earned, day))
                };
                v.add(&EarnedValue { planned: due, earned, actual: 0, budget: own });
            }
            v.actual = v.actual.saturating_add(timing.spent(t.id, day));
            if let Some(r) = rows.get_mut(row) {
                *r = v;
            }
        }
        let mut total = EarnedValue::default();
        for (_, v) in rows.iter().enumerate().filter(|(row, _)| outline.level(*row) <= 1) {
            total.add(v);
            total.actual = total.actual.saturating_add(v.actual);
        }
        (rows, total)
    }

    /// How much of `earned`, by physical % complete, was by a moment: there are no days behind it, so
    /// evenly over the working time from the actual start to the actual finish, or the status date.
    fn physical_by(&self, dates: Option<&crate::TaskDates>, earned: i64, by: Moment, status: Date) -> i64 {
        let end = Moment { date: status, minute: 1440 };
        let end = dates.and_then(|d| d.actual_finish).unwrap_or(end);
        // Not started: said on the status date.
        let start = dates.and_then(|d| d.actual_start).unwrap_or(end);
        if by >= end && by >= start {
            earned
        } else if by <= start {
            0
        } else {
            let all = minutes_between(&self.calendar, start, end);
            share(earned, minutes_between(&self.calendar, start, by).min(all), all)
        }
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

    /// 60% done by hand, to Monday 12 January, with a status date of Thursday 8: four days count.
    #[test]
    fn what_was_done_after_the_status_date_does_not_count_yet() {
        let (mut p, id) = plan();
        p.set_progress(id, &Progress { percent: Some(60), ..Progress::default() }).unwrap();
        assert_eq!((value(&p, id, "2026-01-12").earned, value(&p, id, "2026-01-12").actual), (60_000, 60_000));
        let v = value(&p, id, "2026-01-08");
        assert_eq!((v.planned, v.earned, v.actual), (40_000, 40_000, 40_000));
    }

    #[test]
    fn earned_value_over_time_ends_where_the_table_is() {
        let (mut p, id) = plan();
        p.set_progress(id, &Progress { percent: Some(40), ..Progress::default() }).unwrap();
        let days = ["2026-01-04", "2026-01-05", "2026-01-07", "2026-01-09", "2026-01-30"].map(d);
        let s = schedule(&p).unwrap();
        let earned = |p: &Project| p.earned_through(&s, &days, d("2026-01-09")).unwrap().iter().map(|v| v.earned).collect::<Vec<_>>();
        assert_eq!(earned(&p), [0, 10_000, 30_000, 40_000, 40_000]);
        // By physical %: evenly from the start to the status date.
        p.set_physical_percent(id, 25).unwrap();
        p.set_earned_by_physical(id, true).unwrap();
        assert_eq!(earned(&p), [0, 5_000, 15_000, 25_000, 25_000]);
    }

    /// Two days from Monday 5 January, Ann off on Tuesday, half done: all of it on the Monday.
    #[test]
    fn what_is_done_lies_on_the_days_its_resource_works() {
        let mut p = Project::new("t", d("2026-01-05"));
        let id = p.add_task("Dig", 960).unwrap();
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.set_resource_exception(ann, d("2026-01-06"), vec![]).unwrap();
        p.assign(id, ann, None).unwrap();
        p.set_fixed_cost(id, 1_000).unwrap();
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        let v = value(&p, id, "2026-01-05");
        assert_eq!((v.earned, v.actual), (500, 500));
    }

    #[test]
    fn an_inactive_task_is_neither_planned_nor_earned() {
        let (mut p, id) = plan();
        p.add_task("Other", 480).unwrap();
        p.set_progress(id, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        p.task_mut(id).unwrap().inactive = true;
        let s = schedule(&p).unwrap();
        assert_eq!(p.earned_value(&s, d("2026-01-30")).1, EarnedValue::default());
        assert_eq!(p.baseline_through(0, &[d("2026-01-30")], |_| true, |b| b.cost), None);
    }

    /// Without the days between, the figures still stop at the status date: ten days for 1,000.00, 60%
    /// done, four of them by Thursday; and the same for its summary.
    #[test]
    fn a_plan_of_too_many_days_to_walk_still_stops_at_the_status_date() {
        let (mut p, id) = plan();
        p.set_progress(id, &Progress { percent: Some(60), ..Progress::default() }).unwrap();
        let s = schedule(&p).unwrap();
        for day in ["2026-01-02", "2026-01-05", "2026-01-08", "2026-01-12", "2026-01-30", "9999-12-31"].map(d) {
            let coarse = p.earned_by(&s, day, day, &Timing::coarse(&p, &s, day));
            assert_eq!(coarse, p.earned_by(&s, day, day, &Timing::new(&p, &s).unwrap()), "{day}");
        }
        assert_eq!(p.earned_by(&s, d("2026-01-08"), d("2026-01-08"), &Timing::coarse(&p, &s, d("2026-01-08"))).1.actual, 40_000);
        // More days in all than are walked.
        let mut big = Project::new("t", d("2026-01-05"));
        for n in 0..=crate::MAX_USAGE_DAYS / 2_000 {
            let id = big.add_task(n.to_string(), 2_000 * 480).unwrap();
            big.set_fixed_cost(id, 200_000).unwrap();
        }
        let s = schedule(&big).unwrap();
        big.set_baseline(&s, 0, None, None).unwrap();
        let ids: Vec<_> = big.tasks.iter().map(|t| t.id).collect();
        ids.iter().for_each(|id| big.set_progress(*id, &Progress { percent: Some(50), ..Progress::default() }).unwrap());
        let s = schedule(&big).unwrap();
        assert!(big.earned_through(&s, &[d("2026-01-05")], d("2026-01-05")).is_err());
        let total = big.earned_value(&s, d("2026-01-05")).1;
        let each = i64::try_from(ids.len()).unwrap() * 100;
        assert_eq!((total.planned, total.earned, total.actual), (each, each, each), "the first day of each");
    }

    /// One of two subtasks made inactive: its budget goes, and doesn't come back as the summary's own.
    #[test]
    fn an_inactive_subtask_leaves_nothing_to_its_summary() {
        let mut p = Project::new("t", d("2026-01-05"));
        let [top, a, b] = ["Top", "A", "B"].map(|n| p.add_task(n, 480).unwrap());
        p.indent(&[a, b]).unwrap();
        [a, b].iter().for_each(|id| p.set_fixed_cost(*id, 10_000).unwrap());
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        p.task_mut(a).unwrap().inactive = true;
        p.set_progress(b, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        let v = value(&p, top, "2026-01-05");
        assert_eq!((v.planned, v.earned, v.budget), (10_000, 10_000, 10_000));
        assert_eq!(p.baseline_through(0, &[d("2026-01-05")], |_| true, |b| b.cost), Some((vec![10_000], 10_000)));
    }

    proptest::proptest! {
        /// Any progress on any plan: over time nothing earned goes down, the last day is the
        /// table's, and once all is past it is all the plan's own progress and actual cost.
        #[test]
        fn over_time_and_the_table_agree(
            tasks in proptest::collection::vec((0i64..4_000, 1u32..4, 0i64..=100, 0i64..50_000, 0u8..128), 1..9),
            leave in proptest::collection::vec(0i64..30, 0..6),
            status in 0i64..40,
            spread in proptest::prelude::any::<bool>(),
        ) {
            let start = d("2026-01-05");
            let mut p = Project::new("t", start);
            let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
            p.set_resource(ann, &[crate::ResourceField::StandardRate(1_000), crate::ResourceField::CostPerUse(700)]).unwrap();
            let bob = p.add_resource(Some("Bob"), crate::ResourceType::Work, None).unwrap();
            p.set_resource(bob, &[crate::ResourceField::StandardRate(1_500), crate::ResourceField::CostPerUse(500)]).unwrap();
            for day in leave {
                let _ = p.set_resource_exception(ann, start.add_days(day).unwrap(), vec![]);
            }
            p.options.actual_costs.spread_percent = spread;
            for (i, (length, level, ..)) in tasks.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), *length).unwrap();
                p.task_mut(id).unwrap().outline_level = if i == 0 { 1 } else { *level };
            }
            p.normalize_outline();
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            for (id, (.., cost, kind)) in ids.iter().zip(&tasks) {
                let _ = p.set_fixed_cost(*id, *cost);
                if kind & 1 == 1 {
                    let _ = p.assign(*id, ann, None);
                }
                if kind & 24 == 24 {
                    let _ = p.assign(*id, bob, None);
                    p.assignments.iter_mut().filter(|a| a.task == *id && a.resource == bob).for_each(|a| a.delay = 700);
                }
            }
            let Ok(s) = schedule(&p) else { return Ok(()) };
            p.set_baseline(&s, 0, None, None).unwrap();
            for (id, (_, _, percent, _, kind)) in ids.iter().zip(&tasks) {
                let _ = p.set_progress(*id, &Progress { percent: Some(*percent), ..Progress::default() });
                if kind & 96 == 96 {
                    p.task_mut(*id).unwrap().inactive = true;
                }
                if kind & 2 == 2 {
                    let _ = p.set_physical_percent(*id, *percent);
                    let _ = p.set_earned_by_physical(*id, kind & 4 == 4);
                }
            }
            let status = start.add_days(status).unwrap();
            p.status_date = Some(status);
            let Ok(s) = schedule(&p) else { return Ok(()) };
            let days: Vec<Date> = (-1..60).filter_map(|n| start.add_days(n)).collect();
            let over = p.earned_through(&s, &days, status).unwrap();
            for pair in over.windows(2) {
                proptest::prop_assert!(pair[0].earned <= pair[1].earned && pair[0].actual <= pair[1].actual && pair[0].planned <= pair[1].planned);
            }
            proptest::prop_assert_eq!(*over.last().unwrap(), p.earned_value(&s, status).1);
            let far = d("2030-01-01");
            let (all, timed) = (p.earned_value(&s, far).1, p.earned_through(&s, &[far], far).unwrap()[0]);
            proptest::prop_assert_eq!(all, timed);
            proptest::prop_assert_eq!(all.actual, s.totals.actual_cost);
        }
    }
}
