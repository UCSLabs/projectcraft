//! Costs and work done day by day, for the usage views, as Microsoft Project's timephased Cost,
//! Actual Cost and Actual Work fields.
//!
//! - **Work done** is the first of the work planned, up to where the task has got; with
//!   [`crate::ActualCosts::spread_percent`] it is spread over the planned days up to the status date.
//! - **Costs** follow the work at each day's rate; a cost per use falls on the first day; a
//!   material, a cost resource and a fixed cost are spread over the task's working days. What
//!   accrues at the start or the end is all on that day. An actual cost lies on the days work is
//!   done, the remaining cost on the others.
//! - A **typed** actual cost is spread evenly over the days work is done, or with
//!   [`crate::ActualCosts::spread_cost`] over the planned days up to the status date; one typed by day
//!   lies on those days.
//!
//! Each adds up exactly to the schedule's own amount ([`Schedule::assignment_amounts`]). Worked
//! out, never stored.

use std::collections::BTreeMap;

use crate::usage::Spreader;
use crate::{AccrueAt, Amounts, Date, ModelError, Project, ResourceId, Schedule, TaskId, Units, div_half_even};

/// What a usage view shows in each day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DayFigure {
    #[default]
    Work,
    ActualWork,
    Cost,
    ActualCost,
    CumulativeCost,
    /// A budget resource's, work or material; on no task.
    BudgetWork,
    BudgetCost,
    /// The same as Baseline (slot 0) saved it.
    BaselineBudgetWork,
    BaselineBudgetCost,
}

impl DayFigure {
    pub const ALL: [DayFigure; 9] = [
        DayFigure::Work,
        DayFigure::ActualWork,
        DayFigure::Cost,
        DayFigure::ActualCost,
        DayFigure::CumulativeCost,
        DayFigure::BudgetWork,
        DayFigure::BudgetCost,
        DayFigure::BaselineBudgetWork,
        DayFigure::BaselineBudgetCost,
    ];

    pub fn is_budget(self) -> bool {
        matches!(self, DayFigure::BudgetWork | DayFigure::BudgetCost) || self.is_baseline_budget()
    }

    /// A budget as the baseline saved it: shown, never typed.
    pub fn is_baseline_budget(self) -> bool {
        matches!(self, DayFigure::BaselineBudgetWork | DayFigure::BaselineBudgetCost)
    }

    pub fn name(self) -> &'static str {
        match self {
            DayFigure::Work => "Work",
            DayFigure::ActualWork => "Actual Work",
            DayFigure::Cost => "Cost",
            DayFigure::ActualCost => "Actual Cost",
            DayFigure::CumulativeCost => "Cumulative Cost",
            DayFigure::BudgetWork => "Budget Work",
            DayFigure::BudgetCost => "Budget Cost",
            DayFigure::BaselineBudgetWork => "Baseline Budget Work",
            DayFigure::BaselineBudgetCost => "Baseline Budget Cost",
        }
    }
}

/// One assignment's amounts by day, or a task's fixed cost's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ByDay {
    /// Working minutes; a work resource's only.
    pub actual_work: BTreeMap<Date, i64>,
    /// Minor units of the currency.
    pub cost: BTreeMap<Date, i64>,
    pub actual_cost: BTreeMap<Date, i64>,
}

impl ByDay {
    /// The days of `figure`; none for the work, which is the usage's, and a budget, which is a resource's.
    pub fn of(&self, figure: DayFigure) -> Option<&BTreeMap<Date, i64>> {
        match figure {
            DayFigure::ActualWork => Some(&self.actual_work),
            DayFigure::ActualCost => Some(&self.actual_cost),
            DayFigure::Cost | DayFigure::CumulativeCost => Some(&self.cost),
            _ => None,
        }
    }
}

/// Every active task's amounts by day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DayAmounts {
    pub assignments: BTreeMap<(TaskId, ResourceId), ByDay>,
    /// Each task's fixed cost.
    pub fixed: BTreeMap<TaskId, ByDay>,
    /// Each budget resource's budget, in what it counts.
    pub budgets: BTreeMap<ResourceId, BTreeMap<Date, i64>>,
}

impl DayAmounts {
    /// The days of `r`'s budget, when `figure` is the one it has.
    pub fn budget<'a>(&'a self, r: &'a crate::Resource, figure: DayFigure) -> Option<&'a BTreeMap<Date, i64>> {
        let cost = matches!(figure, DayFigure::BudgetCost | DayFigure::BaselineBudgetCost);
        if !figure.is_budget() || cost != (r.kind == crate::ResourceType::Cost) {
            None
        } else if figure.is_baseline_budget() {
            r.details.budget_baselines.get(&0).map(|b| &b.days)
        } else {
            self.budgets.get(&r.id)
        }
    }
}

/// A budget resource's budget by day: as typed, else evenly over the project's working time.
pub(crate) fn budget_days(p: &Project, s: &Schedule, r: &crate::Resource) -> Result<BTreeMap<Date, i64>, ModelError> {
    let d = &r.details;
    if !d.budget_days.is_empty() && crate::actual_cost::sum(&d.budget_days) == d.budget_amount {
        return Ok(d.budget_days.clone());
    }
    let whole = s.project.as_ref().map(|x| Spreader::new(p, s).project_days(x.start_at, x.finish_at)).transpose()?.unwrap_or_default();
    let shares: Shares = whole.into_iter().map(|(d, m)| (d, i128::from(m))).collect();
    let mut out = BTreeMap::new();
    put(&mut out, d.budget_amount, &shares, s.project.as_ref().map_or(p.start, |x| x.start));
    Ok(out)
}

impl Project {
    /// `amount` over the project calendar's working time between two moments, by day; all of it on the
    /// first day when there is none, or more days than are walked.
    pub fn spread_evenly(&self, amount: i64, from: crate::Moment, to: crate::Moment) -> BTreeMap<Date, i64> {
        let days = crate::usage::walk(&self.calendar, from, Some(to), crate::MAX_MINUTES, &mut crate::MAX_USAGE_DAYS.clone());
        let shares: Shares = days.unwrap_or_default().into_iter().map(|(d, m)| (d, i128::from(m))).collect();
        let mut out = BTreeMap::new();
        put(&mut out, amount, &shares, from.date);
        out
    }
}

/// Days with their share of something.
pub(crate) type Shares = Vec<(Date, i128)>;

/// Adds `total` to `out` in proportion to `shares`, to the unit exactly; all of it on `day` when
/// they are nothing.
pub(crate) fn put(out: &mut BTreeMap<Date, i64>, total: i64, shares: &[(Date, i128)], day: Date) {
    let mut add = |d: Date, n: i64| {
        if n != 0 {
            let e = out.entry(d).or_insert(0);
            *e = e.saturating_add(n);
        }
    };
    let all = shares.iter().fold(0i128, |sum, (_, w)| sum.saturating_add(*w));
    if all <= 0 {
        return add(day, total);
    }
    let (mut done, mut given) = (0i128, 0i64);
    for (d, w) in shares {
        done = done.saturating_add(*w);
        let upto = i64::try_from(div_half_even(i128::from(total).saturating_mul(done), all)).unwrap_or(total);
        add(*d, upto.saturating_sub(given));
        given = upto;
    }
}

/// `plan` cut where `done` of it is: the days before with their share, and those after.
fn cut(plan: &BTreeMap<Date, i64>, done: i64) -> (Shares, Shares) {
    let (mut before, mut after, mut left) = (Vec::new(), Vec::new(), done);
    for (d, w) in plan {
        let now = (*w).min(left).max(0);
        left -= now;
        if now > 0 {
            before.push((*d, i128::from(now)));
        }
        if *w > now {
            after.push((*d, i128::from(*w - now)));
        }
    }
    (before, after)
}

/// `done` of a plan and the rest of it: the first of it, or the same amount spread over its days up
/// to `until`.
pub(crate) fn done_of(plan: &BTreeMap<Date, i64>, done: i64, until: Option<Date>, start: Date) -> (Shares, Shares) {
    let (before, rest) = cut(plan, done);
    let to_date: Shares = until.map(|u| plan.range(..=u).map(|(d, w)| (*d, i128::from(*w))).collect()).unwrap_or_default();
    if to_date.is_empty() || done <= 0 {
        return (before, rest);
    }
    let mut days = BTreeMap::new();
    put(&mut days, done, &to_date, start);
    (days.into_iter().map(|(d, w)| (d, i128::from(w))).collect(), rest)
}

/// What the costs of one assignment, or a task's fixed cost, are made of.
struct Costs<'a> {
    amounts: Amounts,
    accrue: AccrueAt,
    /// Spent when the task starts.
    per_use: i64,
    /// Whether its actual cost is typed, and up to when it is spread if not just where work is done.
    typed: bool,
    /// The days it was typed on, if it was by day.
    by_day: Option<&'a BTreeMap<Date, i64>>,
    until: Option<Date>,
    /// What a day's share of the work costs.
    rate: &'a dyn Fn(Date) -> i128,
}

impl Costs<'_> {
    /// By day, over the days `plan` works, `before` of it done and `rest` to do. `first` and `last` are the task's.
    fn spread(&self, plan: &BTreeMap<Date, i64>, before: &Shares, rest: &Shares, first: Date, last: Date) -> ByDay {
        let mut out = ByDay::default();
        let Amounts { actual_cost, remaining_cost, .. } = self.amounts;
        let start = plan.keys().next().copied().unwrap_or(first);
        let end = plan.keys().next_back().copied().unwrap_or(last);
        let priced = |days: &Shares| -> Shares { days.iter().map(|(d, w)| (*d, w.saturating_mul((self.rate)(*d)))).collect() };
        if let Some(days) = self.by_day.filter(|days| self.typed && !days.is_empty()) {
            out.actual_cost.clone_from(days);
        } else if self.typed {
            let to_date = self.until.map(|u| plan.range(..=u).map(|(d, w)| (*d, i128::from(*w))).collect::<Shares>());
            put(&mut out.actual_cost, actual_cost, to_date.as_ref().filter(|x| !x.is_empty()).unwrap_or(before), start);
        } else {
            match self.accrue {
                AccrueAt::Start => put(&mut out.actual_cost, actual_cost, &[], start),
                // All spent only once complete; until then, no more than the cost per use.
                AccrueAt::End if remaining_cost == 0 => {
                    put(&mut out.actual_cost, self.per_use.min(actual_cost), &[], start);
                    put(&mut out.actual_cost, actual_cost.saturating_sub(self.per_use.min(actual_cost)), &[], end);
                }
                AccrueAt::End => put(&mut out.actual_cost, actual_cost, &[], start),
                AccrueAt::Prorated => {
                    let once = self.per_use.min(actual_cost);
                    put(&mut out.actual_cost, once, &[], start);
                    put(&mut out.actual_cost, actual_cost.saturating_sub(once), &priced(before), start);
                }
            }
        }
        out.cost.clone_from(&out.actual_cost);
        // The cost per use is still to come on a task not started.
        let once = if before.is_empty() && actual_cost == 0 { self.per_use.min(remaining_cost) } else { 0 };
        let left = remaining_cost.saturating_sub(once);
        put(&mut out.cost, once, &[], start);
        match self.accrue {
            AccrueAt::Start => put(&mut out.cost, left, &[], start),
            AccrueAt::End => put(&mut out.cost, left, &[], end),
            AccrueAt::Prorated => put(&mut out.cost, left, &priced(rest), if rest.is_empty() { end } else { start }),
        }
        out
    }
}

/// Each active task's work done and costs over `s`, the schedule of `p`, day by day. An error when
/// the plan spans more days than the usage walks ([`crate::MAX_USAGE_DAYS`]).
pub fn day_amounts(p: &Project, s: &Schedule) -> Result<DayAmounts, ModelError> {
    let held = p.with_waits(s);
    let p = held.as_ref();
    let mut spreader = Spreader::new(p, s);
    let mut out = DayAmounts::default();
    let inactive = p.inactive_tasks();
    let outline = crate::Outline::of(p);
    let resources: BTreeMap<ResourceId, &crate::Resource> = p.resources.iter().map(|r| (r.id, r)).collect();
    let mut crews: BTreeMap<TaskId, Vec<&crate::Assignment>> = BTreeMap::new();
    for a in &p.assignments {
        crews.entry(a.task).or_default().push(a);
    }
    let how = p.options.actual_costs;
    // Where done work is spread up to, if not from the start on.
    let until = |on: bool| p.status_date.filter(|_| on);
    for (row, t) in p.tasks.iter().enumerate().filter(|(_, t)| !inactive.contains(&t.id)) {
        let Some(d) = s.tasks.get(&t.id) else { continue };
        let crew = crews.get(&t.id).map(Vec::as_slice).unwrap_or_default();
        // Work typed day by day stays on its days.
        let split = |plan: &BTreeMap<Date, i64>, done: i64, by_day: bool| {
            done_of(plan, done, until(how.spread_percent && !t.is_complete() && !by_day), d.start)
        };
        let by_task = t.fixed_cost != 0 || t.details.actual_fixed_cost.is_some() || crew.iter().any(|a| !matches!(a.units, Units::Work(_)));
        // The days of the task itself, and how much of them is done.
        let days = if by_task {
            let workers: Vec<_> = crew.iter().filter_map(|a| Some((*a, *resources.get(&a.resource)?))).collect();
            spreader.worked_on(t, d, outline.is_summary(row), &workers)?
        } else {
            BTreeMap::new()
        };
        let length = days.values().fold(0i64, |sum, w| sum.saturating_add(*w));
        let share = if d.percent_complete == 100 {
            length
        } else {
            crate::usage::part(length, d.actual_duration, d.actual_duration.saturating_add(d.remaining_duration))
        };
        let (before, rest) = split(&days, share, false);
        for a in crew {
            let (Some(r), Some(amounts)) = (resources.get(&a.resource), s.assignment_amounts.get(&(a.task, a.resource))) else { continue };
            let work = spreader.days(a, r)?;
            let first = work.as_ref().and_then(|w| w.keys().next().copied()).unwrap_or(d.start);
            let rate = |day: Date| if work.is_some() { i128::from(r.rates_on(a.rate_table, Some(day)).standard_rate) } else { 1 };
            let costs = Costs {
                amounts: *amounts,
                accrue: r.accrue_at,
                per_use: crate::cost::per_use(a.units, &r.rates_on(a.rate_table, Some(first))),
                typed: how.typed(a.actual_cost, t.is_complete()).is_some(),
                by_day: Some(&a.actual_cost_days),
                until: until(how.spread_cost),
                rate: &rate,
            };
            let made = match &work {
                Some(plan) => {
                    let (before, rest) = split(plan, amounts.actual_work, a.shape.is_some());
                    let mut made = costs.spread(plan, &before, &rest, d.start, d.finish);
                    made.actual_work = before.iter().map(|(d, w)| (*d, i64::try_from(*w).unwrap_or(i64::MAX))).collect();
                    made
                }
                None => costs.spread(&days, &before, &rest, d.start, d.finish),
            };
            out.assignments.insert((a.task, a.resource), made);
        }
        let actual = s.own_actual_costs.get(&t.id).copied().unwrap_or(0);
        // What the task costs apart from its assignments: its fixed cost, as spent.
        let typed = how.typed(t.details.actual_fixed_cost, t.is_complete()).is_some();
        let plain = s.own_remaining_costs.get(&t.id).copied().unwrap_or(0);
        if actual != 0 || plain != 0 {
            let amounts = Amounts { actual_cost: actual, remaining_cost: plain, ..Amounts::default() };
            let costs = Costs {
                amounts,
                accrue: t.details.fixed_cost_accrual,
                per_use: 0,
                typed,
                by_day: Some(&t.details.actual_fixed_days),
                until: until(how.spread_cost),
                rate: &|_| 1,
            };
            out.fixed.insert(t.id, costs.spread(&days, &before, &rest, d.start, d.finish));
        }
    }
    for r in p.resources.iter().filter(|r| r.details.budget) {
        out.budgets.insert(r.id, budget_days(p, s, r)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, ResourceField, ResourceType, schedule};

    fn day(n: u32) -> Date {
        format!("2026-01-{n:02}").parse().unwrap()
    }

    /// Monday 5 January: Dig, 4 days of Ann at 10.00 an hour and 25.00 a use, 40.00 of fixed cost,
    /// half done.
    fn plan() -> (Project, TaskId, ResourceId) {
        let mut p = Project::new("t", day(5));
        let id = p.add_task("Dig", 4 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.set_resource(ann, &[ResourceField::StandardRate(1_000), ResourceField::CostPerUse(2_500)]).unwrap();
        p.assign(id, ann, None).unwrap();
        p.set_fixed_cost(id, 4_000).unwrap();
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        (p, id, ann)
    }

    fn of(p: &Project) -> DayAmounts {
        day_amounts(p, &schedule(p).unwrap()).unwrap()
    }

    fn list(days: &BTreeMap<Date, i64>) -> Vec<(u32, i64)> {
        days.iter().map(|(d, n)| (d.ymd().2, *n)).collect()
    }

    #[test]
    fn costs_follow_the_work_and_accrue_as_said() {
        let (mut p, id, ann) = plan();
        let a = of(&p);
        let x = &a.assignments[&(id, ann)];
        assert_eq!(list(&x.actual_work), [(5, 480), (6, 480)]);
        assert_eq!(list(&x.actual_cost), [(5, 10_500), (6, 8_000)]);
        assert_eq!(list(&x.cost), [(5, 10_500), (6, 8_000), (7, 8_000), (8, 8_000)]);
        assert_eq!(list(&a.fixed[&id].cost), [(5, 1_000), (6, 1_000), (7, 1_000), (8, 1_000)]);
        p.set_resource(ann, &[ResourceField::AccrueAt(AccrueAt::End)]).unwrap();
        let x = &of(&p).assignments[&(id, ann)];
        assert_eq!((list(&x.actual_cost), list(&x.cost)), (vec![(5, 2_500)], vec![(5, 2_500), (8, 32_000)]));
        p.set_resource(ann, &[ResourceField::AccrueAt(AccrueAt::Start)]).unwrap();
        assert_eq!(list(&of(&p).assignments[&(id, ann)].cost), [(5, 34_500)]);
    }

    /// 90.00 typed: over the two days done, or with the option over the three to the status date.
    #[test]
    fn a_typed_cost_is_spread_to_the_status_date_when_asked() {
        let (mut p, id, ann) = plan();
        p.set_actual_costs_by_hand(true).unwrap();
        p.set_assignment_actual_cost(id, ann, Some(9_000)).unwrap();
        p.status_date = Some(day(7));
        assert_eq!(list(&of(&p).assignments[&(id, ann)].actual_cost), [(5, 4_500), (6, 4_500)]);
        p.options.actual_costs.spread_cost = true;
        assert_eq!(list(&of(&p).assignments[&(id, ann)].actual_cost), [(5, 3_000), (6, 3_000), (7, 3_000)]);
        p.options.actual_costs.spread_percent = true;
        assert_eq!(list(&of(&p).assignments[&(id, ann)].actual_work), [(5, 320), (6, 320), (7, 320)]);
    }
}
