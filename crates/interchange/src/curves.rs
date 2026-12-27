//! A plan's running totals at the end of each day, week, month, quarter or year, for the reports
//! with a chart: what is planned, what is done and what the baseline said.

use std::collections::BTreeMap;

use crate::model::{Baseline, Date, DayAmounts, ModelError, Project, Schedule, TaskDates, Usage};
use crate::page::Rgb;
use crate::print::{BAR, BASELINE, SUMMARY};
use crate::usage_print::periods;

/// Most periods across a chart.
const PERIODS: usize = 24;

/// A line of a chart: a point where the first period begins, and one where each ends.
pub(crate) struct Curve {
    pub(crate) name: &'static str,
    pub(crate) colour: Rgb,
    pub(crate) dashed: bool,
    pub(crate) points: Vec<i64>,
}

pub(crate) struct Curves<'a> {
    p: &'a Project,
    s: &'a Schedule,
    /// What a period is, and the first day of each.
    pub(crate) period: &'static str,
    pub(crate) starts: Vec<Date>,
    /// The plan goes on past the last of them.
    pub(crate) left_off: bool,
    /// The last day before the first period, and the last of each.
    pub(crate) ends: Vec<Date>,
    /// How many of those points there is progress for.
    reported: usize,
    days: DayAmounts,
    used: Usage,
}

fn running(days: &BTreeMap<Date, i64>, ends: &[Date]) -> Vec<i64> {
    let (mut left, mut sum) = (days.iter().peekable(), 0i64);
    let mut upto = |end: &Date| {
        while let Some((_, n)) = left.next_if(|(d, _)| *d <= end) {
            sum = sum.saturating_add(*n);
        }
        sum
    };
    ends.iter().map(&mut upto).collect()
}

/// What is left of the most there is, at each point.
fn left(curve: Vec<i64>, all: i64) -> Vec<i64> {
    curve.into_iter().map(|n| all.saturating_sub(n).max(0)).collect()
}

fn add<'a>(days: impl Iterator<Item = (&'a Date, &'a i64)>, to: &mut BTreeMap<Date, i64>) {
    for (d, n) in days {
        let e = to.entry(*d).or_insert(0);
        *e = e.saturating_add(*n);
    }
}

impl<'a> Curves<'a> {
    /// Up to the plan's finish, or `until` when that is later.
    pub(crate) fn new(p: &'a Project, s: &'a Schedule, until: Option<Date>) -> Result<Curves<'a>, ModelError> {
        let (period, spans, left_off) = periods(p, s, PERIODS, until);
        let before = |d: Date| d.add_days(-1).unwrap_or(d);
        let first = spans.first().map(|(from, _)| before(*from));
        let ends: Vec<Date> = first.into_iter().chain(spans.iter().map(|(_, to)| before(*to))).collect();
        let last = |d: &TaskDates| d.actual_finish.into_iter().chain(d.complete_through).map(|m| m.date).max();
        let upto = p.status_date.or_else(|| s.tasks.values().filter(|d| !d.inactive).filter_map(last).max());
        // Up to the end of the period it is in.
        let reported = upto.map_or(0, |day| ends.iter().take_while(|end| **end < day).count().saturating_add(1));
        let starts = spans.iter().map(|(from, _)| *from).collect();
        let (days, used) = (crate::model::day_amounts(p, s)?, crate::model::usage(p, s)?);
        Ok(Curves { p, s, period: period.name(), starts, left_off, ends, reported, days, used })
    }

    fn lines(&self, planned: Vec<i64>, mut actual: Vec<i64>, baseline: Option<Vec<i64>>) -> Vec<Curve> {
        actual.truncate(self.reported);
        let mut out = vec![Curve { name: "Planned", colour: BAR, dashed: false, points: planned }];
        // One point is no line: it is where the plan starts.
        if actual.len() > 1 {
            out.push(Curve { name: "Actual", colour: SUMMARY, dashed: false, points: actual });
        }
        out.extend(baseline.map(|points| Curve { name: "Baseline", colour: BASELINE, dashed: true, points }));
        out
    }

    /// The work left.
    pub(crate) fn work_left(&self) -> Vec<Curve> {
        let (mut all, mut done) = (BTreeMap::new(), BTreeMap::new());
        self.used.resources.iter().flat_map(|r| &r.assignments).for_each(|(_, days)| add(days.iter(), &mut all));
        self.days.assignments.values().for_each(|a| add(a.actual_work.iter(), &mut done));
        let total = all.values().fold(0i64, |sum, n| sum.saturating_add(*n));
        let baseline = self.p.baseline_through(0, &self.ends, |_| true, |b: &Baseline| b.work).map(|(through, all)| left(through, all));
        self.lines(left(running(&all, &self.ends), total), left(running(&done, &self.ends), total), baseline)
    }

    /// The tasks left, summaries and inactive ones apart.
    pub(crate) fn tasks_left(&self) -> Vec<Curve> {
        let outline = crate::model::Outline::of(self.p);
        let rows = self.p.tasks.iter().enumerate().filter(|(row, _)| !outline.is_summary(*row));
        let tasks: Vec<_> = rows.filter_map(|(_, t)| Some((t, self.s.tasks.get(&t.id).filter(|d| !d.inactive)?))).collect();
        let count = |finishes: &mut dyn Iterator<Item = Date>| {
            let (mut days, mut all) = (BTreeMap::new(), 0);
            finishes.for_each(|d| {
                *days.entry(d).or_insert(0) += 1;
                all += 1;
            });
            (running(&days, &self.ends), all)
        };
        let (planned, all) = count(&mut tasks.iter().map(|(_, d)| d.finish));
        let (done, _) = count(&mut tasks.iter().filter_map(|(_, d)| d.actual_finish.map(|m| m.date)));
        let (due, saved) = count(&mut tasks.iter().filter_map(|(t, _)| t.baselines.iter().find(|b| b.slot == 0).map(|b| b.finish.date)));
        self.lines(left(planned, all), left(done, all), (saved > 0).then(|| left(due, saved)))
    }

    /// The cost so far, against Baseline.
    pub(crate) fn cost(&self) -> Vec<Curve> {
        let (mut all, mut spent) = (BTreeMap::new(), BTreeMap::new());
        for days in self.days.assignments.values().chain(self.days.fixed.values()) {
            add(days.cost.iter(), &mut all);
            add(days.actual_cost.iter(), &mut spent);
        }
        let baseline = self.p.baseline_through(0, &self.ends, |_| true, |b: &Baseline| b.cost).map(|(through, _)| through);
        self.lines(running(&all, &self.ends), running(&spent, &self.ends), baseline)
    }

    /// The last day each point of [`Curves::earned`] counts: the period the status date is in counts up
    /// to it.
    pub(crate) fn ends_by(&self, status: Date) -> Vec<Date> {
        self.ends.iter().enumerate().map(|(i, end)| if i < self.reported { (*end).min(status) } else { *end }).collect()
    }

    /// What was to be earned by each point, what was, and what that cost, up to the status date
    /// `status`; by the days the work was done.
    pub(crate) fn earned(&self, status: Date) -> Result<Vec<Curve>, ModelError> {
        let slot = self.p.options.earned_baseline;
        let ends = self.ends_by(status);
        let planned = self.p.baseline_through(slot, &ends, |_| true, |b: &Baseline| b.cost).map(|(through, _)| through);
        let by_then: Vec<Date> = self.ends.iter().copied().take(self.reported).collect();
        let values = self.p.earned_through(self.s, &by_then, status)?;
        let mut out: Vec<Curve> = planned.into_iter().map(|points| Curve { name: "Planned Value", colour: BASELINE, dashed: true, points }).collect();
        // One point is no line: it is where the plan starts.
        if values.len() > 1 {
            out.push(Curve { name: "Earned Value", colour: BAR, dashed: false, points: values.iter().map(|v| v.earned).collect() });
            out.push(Curve { name: "Actual Cost", colour: SUMMARY, dashed: false, points: values.iter().map(|v| v.actual).collect() });
        }
        Ok(out)
    }
}
