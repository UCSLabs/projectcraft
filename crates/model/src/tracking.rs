//! Tracking values worked out from progress, never stored: a summary's % complete, actual and
//! remaining work and cost per assignment, task, summary and project, and variance against the
//! baseline. Part of the schedule output ([`crate::schedule`]).
//!
//! - **% complete** is actual ÷ duration (Microsoft's "% Complete fields":
//!   <https://support.microsoft.com/en-US/project/percent-complete-fields>). A summary's is its
//!   subtasks' actual durations over their durations (every non-summary task below it), so long
//!   tasks weigh more; 100 only when all of them are complete.
//! - **Actual work** of an assignment is its work × the task's share done (actual duration ÷
//!   duration, exact, not the rounded %), rounded half to even to the minute (a material: to the
//!   hundredth). Remaining work is the rest. One that starts late, is done sooner or doesn't work
//!   evenly has done what it does by the time its task has reached.
//! - **Actual cost** follows the resource's Accrue At: Prorated, the actual work at its rate (a
//!   cost resource: its amount × the share done); Start, all of it once the task has started;
//!   End, none until it is complete. A cost per use accrues when the task starts; a task's fixed
//!   cost accrues with its share done (Project's default Fixed Cost Accrual, Prorated).
//!   Remaining cost is the cost less the actual cost. One typed takes the place of that
//!   ([`crate::ActualCosts`]): the remaining cost stays, and the cost is the two together.
//! - **Variance** is the current value less Baseline's (slot 0): start and finish in working
//!   minutes of the project calendar, duration, work and cost. None without a baseline, so a
//!   task never added to one never shows a misleading zero.
//!
//! Money is whole minor units, each assignment rounded once ([`crate::div_half_even`]), so the
//! same plan gives the same pennies on every platform; sums saturate.

use std::collections::BTreeMap;

use crate::resource_calendar::count_to;
use crate::{AccrueAt, AssignmentWork, Outline, Project, Resource, Schedule, TaskId, Units, assignment_cost, assignment_work, div_half_even};

/// Work and cost, done and to do. Work is a work resource's working minutes (a task's, a summary's
/// and the project's count only work resources); a material assignment's is its quantity in
/// hundredths of its label. Cost is minor units of the project currency.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Amounts {
    pub work: i64,
    pub actual_work: i64,
    pub remaining_work: i64,
    pub cost: i64,
    pub actual_cost: i64,
    pub remaining_cost: i64,
}

impl Amounts {
    /// With `typed`, if any, as the actual cost; a cost resource's comes out of its `amount`.
    fn spent(self, typed: Option<i64>, units: Units) -> Amounts {
        if let (Units::Cost(amount), Some(c)) = (units, typed) {
            let cost = amount.max(c);
            return Amounts { actual_cost: c, remaining_cost: cost.saturating_sub(c), cost, ..self };
        }
        let actual_cost = typed.unwrap_or(self.actual_cost);
        Amounts { actual_cost, cost: actual_cost.saturating_add(self.remaining_cost), ..self }
    }

    pub(crate) fn add(&mut self, o: &Amounts) {
        self.work = self.work.saturating_add(o.work);
        self.actual_work = self.actual_work.saturating_add(o.actual_work);
        self.remaining_work = self.remaining_work.saturating_add(o.remaining_work);
        self.cost = self.cost.saturating_add(o.cost);
        self.actual_cost = self.actual_cost.saturating_add(o.actual_cost);
        self.remaining_cost = self.remaining_cost.saturating_add(o.remaining_cost);
    }
}

/// Current less Baseline (slot 0): start and finish in working minutes of the project calendar
/// (later is positive), duration and work in working minutes, cost in minor units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Variance {
    pub start: i64,
    pub finish: i64,
    pub duration: i64,
    pub work: i64,
    pub cost: i64,
}

/// How far a task has got: done of all (a share, exact), whether it has started and whether it
/// is complete.
#[derive(Clone, Copy)]
pub(crate) struct Share {
    done: i128,
    all: i128,
    started: bool,
    complete: bool,
}

impl Share {
    /// Of no tasks at all.
    pub(crate) const NONE: Share = Share { done: 0, all: 0, started: false, complete: true };

    /// A task's own.
    pub(crate) fn of_task(t: &crate::Task) -> Share {
        let all = t.duration.max(0);
        let done = if t.is_complete() { all } else { t.actual_duration.clamp(0, all) };
        Share { done: i128::from(done), all: i128::from(all), started: t.actual_start.is_some(), complete: t.is_complete() }
    }

    /// This and `l` together.
    pub(crate) fn with(self, l: Share) -> Share {
        Share {
            done: self.done.saturating_add(l.done),
            all: self.all.saturating_add(l.all),
            started: self.started || l.started,
            complete: self.complete && l.complete,
        }
    }

    /// `n` × the share done, rounded half to even; all of it once complete.
    fn of(&self, n: i64) -> i64 {
        if self.complete {
            return n;
        }
        // Most of a plan is not begun.
        if self.done == 0 {
            return 0;
        }
        i64::try_from(div_half_even(i128::from(n).saturating_mul(self.done), self.all)).unwrap_or(n)
    }

    /// % complete as shown: half up, never 0 once some is done, never 100 until complete.
    fn percent(&self) -> u8 {
        if self.complete {
            return 100;
        }
        if self.done <= 0 || self.all <= 0 {
            return 0;
        }
        let pc = (self.done.saturating_mul(200).saturating_add(self.all) / self.all.saturating_mul(2)).clamp(1, 99);
        u8::try_from(pc).unwrap_or(99)
    }
}

/// What a rate that changes needs to know of an assignment: the day it starts, and each day's work
/// when it works through a change.
struct When {
    start: crate::Date,
    days: Option<BTreeMap<crate::Date, i64>>,
}

/// The first `minutes` of the work in `days`, `overtime` of them spread evenly through it, each at its
/// day's rate, rounded once.
fn dated_cost(r: &Resource, table: u8, days: &BTreeMap<crate::Date, i64>, minutes: i64, overtime: i64) -> i64 {
    let (mut left, mut extra) = (minutes, 0i64);
    let mut sum = 0i128;
    for (day, work) in days {
        let w = (*work).min(left);
        if w <= 0 {
            break;
        }
        left -= w;
        let upto = crate::usage::part(overtime, minutes - left, minutes);
        sum = sum.saturating_add(crate::cost::work_cost(w, upto - extra, &r.rates_on(table, Some(*day))));
        extra = upto;
    }
    i64::try_from(div_half_even(sum, 60)).unwrap_or(i64::MAX)
}

impl Project {
    /// Work done typed for assignments, as a file has it: none where each is the task's share after
    /// all, else every one of the task's. `s` is this project's schedule.
    pub fn settle_actual_work(&mut self, s: &Schedule) {
        let mut typed: BTreeMap<TaskId, bool> = self.assignments.iter().filter(|a| a.actual_work.is_some()).map(|a| (a.task, false)).collect();
        if typed.is_empty() {
            return;
        }
        let amount = |a: &crate::Assignment| s.assignment_amounts.get(&(a.task, a.resource)).map_or(0, |x| x.actual_work);
        let shares: BTreeMap<TaskId, (&crate::Task, Share)> = self
            .tasks
            .iter()
            .filter(|t| typed.contains_key(&t.id))
            .map(|t| (t.id, (t, Share { done: t.actual_duration.into(), all: t.duration.into(), started: true, complete: t.is_complete() })))
            .collect();
        let work = |a: &&crate::Assignment| matches!(a.units, Units::Work(_));
        for a in self.assignments.iter().filter(work) {
            if let (Some(own), Some((t, sh))) = (typed.get_mut(&a.task), shares.get(&a.task)) {
                *own |= gone(a, t, *sh).of(a.work) != amount(a);
            }
        }
        for a in self.assignments.iter_mut().filter(|a| matches!(a.units, Units::Work(_))) {
            if let Some(own) = typed.get(&a.task) {
                a.actual_work = own.then(|| amount(a));
            }
        }
    }
}

/// How much of its work an assignment has done once its task has got as far as `task`, as Microsoft
/// Project counts it: what it does up to then, which isn't the task's share for one that starts
/// late, is done sooner or doesn't work evenly.
fn gone(a: &crate::Assignment, t: &crate::Task, task: Share) -> Share {
    let whole = a.is_even() && a.offset() == 0 && a.duration == t.duration;
    if whole || !task.started || task.complete || a.duration <= 0 || a.work <= 0 || !matches!(a.units, Units::Work(_)) {
        return task;
    }
    let at = i128::from(t.actual_duration.saturating_sub(a.offset()).clamp(0, a.duration));
    let all = i128::from(a.duration);
    if a.is_even() {
        return Share { done: at, all, ..task };
    }
    // To the nearest minute: half of twice as much.
    let twice = a.work.saturating_mul(2);
    let done = if a.shape.is_some() {
        // In whole minutes, as a file has it.
        let mut own = a.clone();
        own.settle_shape();
        own.shape.map_or(0, |s| s.work_by(twice, at, all))
    } else {
        a.contour.work_after(twice, at, all)
    };
    let done = (done.saturating_add(1) / 2).min(a.work);
    Share { done: done.into(), all: a.work.into(), ..task }
}

/// The work an assignment of `t` has done by where the task has got to.
pub fn work_gone(a: &crate::Assignment, t: &crate::Task) -> i64 {
    let share = Share { done: t.actual_duration.into(), all: t.duration.into(), started: t.actual_start.is_some(), complete: t.is_complete() };
    gone(a, t, share).of(a.work)
}

/// One assignment's amounts on a task `share` done, with `duration` its task's working minutes.
fn assignment_amounts(p: &Project, a: &crate::Assignment, r: &Resource, duration: i64, share: Share, when: Option<&When>) -> Amounts {
    let work = assignment_work(a, duration, &p.options);
    let rates = r.rates_on(a.rate_table, when.map(|w| w.start));
    let per_use = crate::cost::per_use(a.units, &rates);
    let days = when.and_then(|w| w.days.as_ref());
    let price = |work: AssignmentWork, overtime: i64| match (work, days) {
        (AssignmentWork::Minutes(m), Some(days)) => dated_cost(r, a.rate_table, days, m, overtime).saturating_add(per_use),
        _ => assignment_cost(a.units, work, overtime, &rates),
    };
    let cost = price(work, a.overtime);
    let (all, done) = match work {
        AssignmentWork::Minutes(m) => (m, AssignmentWork::Minutes(share.of(m))),
        AssignmentWork::Quantity(q) => (q, AssignmentWork::Quantity(share.of(q))),
        AssignmentWork::None => (0, AssignmentWork::None),
    };
    let actual_work = match done {
        AssignmentWork::Minutes(m) | AssignmentWork::Quantity(m) => m,
        AssignmentWork::None => 0,
    };
    let rate_part = cost.saturating_sub(per_use);
    let actual_rate = match r.accrue_at {
        _ if share.complete => rate_part,
        AccrueAt::Start if share.started => rate_part,
        AccrueAt::Start | AccrueAt::End => 0,
        AccrueAt::Prorated => match a.units {
            Units::Cost(amount) => share.of(amount),
            _ if actual_work == 0 => 0,
            // The actual work at its rate, rounded once, as the cost of that much work.
            // The overtime goes with the work done, whoever's share that is.
            _ => {
                let overtime = div_half_even(i128::from(a.overtime).saturating_mul(actual_work.into()), i128::from(all.max(1)));
                price(done, i64::try_from(overtime).unwrap_or(a.overtime)).saturating_sub(per_use)
            }
        },
    };
    let actual_cost = actual_rate.saturating_add(if share.started { per_use } else { 0 });
    Amounts {
        work: all,
        actual_work,
        remaining_work: all.saturating_sub(actual_work),
        cost,
        actual_cost,
        remaining_cost: cost.saturating_sub(actual_cost),
    }
}

/// Fills `s`, the schedule of `p`, with the tracking values: each task's amounts, variance and
/// milestone flag, a summary's % complete and actual and remaining duration, each assignment's
/// amounts and the project's totals.
pub(crate) fn track(p: &Project, outline: &Outline, s: &mut Schedule) {
    let n = p.tasks.len();
    let summary = |row: usize| outline.is_summary(row);
    // An inactive task, or one of another plan that only follows, counts for nothing but summaries that are inactive too.
    let inactive = p.aside_rows();
    let off = |row: usize| inactive.get(row).copied().unwrap_or(false);
    // Nor does a task of another plan for how much of this one is done.
    let here = |row: usize| p.tasks.get(row).is_some_and(|t| !t.is_external() || t.is_inserted());
    // Each row's duration: a summary's rolled up in this schedule.
    let duration = |row: usize, id: TaskId, own: i64| if summary(row) { s.rolled_up.get(&id).copied().unwrap_or(own) } else { own };
    // Each row's share done: a task's own; a summary's from every non-summary task below it.
    let mut shares: Vec<Share> = p.tasks.iter().map(Share::of_task).collect();
    for row in (0..n).rev().filter(|&r| summary(r)) {
        let end = outline.subtree_end(row).min(n);
        let leaves = ((row + 1)..end).filter(|&r| !summary(r) && here(r) && (!off(r) || off(row))).filter_map(|r| shares.get(r).copied());
        let sum = leaves.fold(Share::NONE, Share::with);
        if let Some(x) = shares.get_mut(row) {
            *x = sum;
        }
    }
    let resources = crate::row_of::RowOf::resources(&p.resources);
    let rows = crate::row_of::RowOf::new(&p.tasks);
    // Each task's own amounts: its assignments' and its fixed cost, not its subtasks'.
    let mut own: Vec<Amounts> = p
        .tasks
        .iter()
        .zip(&shares)
        .map(|(t, sh)| {
            let actual = match t.details.fixed_cost_accrual {
                AccrueAt::Start if sh.started => t.fixed_cost,
                AccrueAt::Start | AccrueAt::End if !sh.complete => 0,
                _ => sh.of(t.fixed_cost),
            };
            let typed = p.options.actual_costs.typed(t.details.actual_fixed_cost, sh.complete);
            Amounts { cost: t.fixed_cost, actual_cost: actual, remaining_cost: t.fixed_cost.saturating_sub(actual), ..Amounts::default() }
                .spent(typed, Units::Work(0))
        })
        .collect();
    s.own_actual_costs = p.tasks.iter().zip(&own).map(|(t, o)| (t.id, o.actual_cost)).collect();
    s.own_remaining_costs = p.tasks.iter().zip(&own).map(|(t, o)| (t.id, o.remaining_cost)).collect();
    let mut by_assignment = Vec::with_capacity(p.assignments.len());
    // A task's assignments are mostly together.
    let mut last: Option<(TaskId, Option<usize>)> = None;
    let mut spreader = crate::usage::Spreader::new(p, s);
    for a in &p.assignments {
        let row = last.filter(|(id, _)| *id == a.task).map_or_else(|| rows.get(a.task), |(_, row)| row);
        last = Some((a.task, row));
        let (Some(row), Some(r)) = (row, resources.get(a.resource).and_then(|r| p.resources.get(r))) else { continue };
        let (Some(t), Some(sh)) = (p.tasks.get(row), shares.get(row).copied()) else { continue };
        // lean: past the days usage walks, an assignment keeps the rates of its start.
        let when = if r.rates.iter().any(|x| x.table == a.rate_table) {
            let start = s.assignments.get(&(a.task, a.resource)).map(|(f, _)| f.date).or_else(|| s.tasks.get(&a.task).map(|d| d.start));
            let days = if r.rates_change(a.rate_table) { spreader.days(a, r).ok().flatten() } else { None };
            start.map(|start| When { start, days })
        } else {
            None
        };
        let sh = if summary(row) { sh } else { gone(a, t, sh) };
        // One with work done of its own is as far on as that. What is paid at the start or the end
        // is still the task's, as it is in a file, which has the work done and no more.
        let its = a.actual_work.filter(|_| sh.started && !sh.complete).map_or(sh, |w| Share { done: i128::from(w), all: i128::from(a.work), ..sh });
        let am = assignment_amounts(p, a, r, duration(row, t.id, t.duration), its, when.as_ref())
            .spent(p.options.actual_costs.typed(a.actual_cost, sh.complete), a.units);
        if let Some(o) = own.get_mut(row) {
            // A task's work is its work resources' only (a material's is a quantity).
            let counted = if matches!(a.units, Units::Work(_)) { am } else { Amounts { work: 0, actual_work: 0, remaining_work: 0, ..am } };
            o.add(&counted);
        }
        by_assignment.push(((a.task, a.resource), am));
    }
    let mut totals = Amounts::default();
    own.iter().enumerate().filter(|(row, _)| !off(*row)).for_each(|(_, o)| totals.add(o));
    // Roll up: each row's own plus every row below it in its subtree.
    let mut rolled = own.clone();
    for row in (0..n).rev().filter(|&r| summary(r)) {
        let end = outline.subtree_end(row).min(n);
        let mut sum = own.get(row).copied().unwrap_or_default();
        ((row + 1)..end).filter(|&r| !off(r) || off(row)).filter_map(|r| own.get(r)).for_each(|o| sum.add(o));
        if let Some(x) = rolled.get_mut(row) {
            *x = sum;
        }
    }
    for (row, t) in p.tasks.iter().enumerate() {
        let dur = duration(row, t.id, t.duration);
        let (Some(d), Some(sh), Some(am)) = (s.tasks.get_mut(&t.id), shares.get(row), rolled.get(row)) else { continue };
        d.amounts = *am;
        d.milestone = !summary(row) && t.milestone.unwrap_or(t.duration == 0);
        if summary(row) {
            d.percent_complete = sh.percent();
            d.actual_duration = sh.of(dur).clamp(0, dur.max(0));
            d.remaining_duration = dur.saturating_sub(d.actual_duration).max(0);
        }
        d.variance = t.baselines.iter().find(|b| b.slot == 0).map(|b| Variance {
            start: slip(&p.calendar, b.start, d.start_at),
            finish: slip(&p.calendar, b.finish, d.finish_at),
            duration: dur.saturating_sub(b.duration),
            work: am.work.saturating_sub(b.work),
            cost: am.cost.saturating_sub(b.cost),
        });
    }
    let all: Vec<usize> = (0..n).filter(|&r| !off(r)).collect();
    let leaves = all.iter().filter(|&&r| !summary(r) && here(r)).filter_map(|&r| shares.get(r).copied());
    let share = leaves.fold(Share::NONE, Share::with);
    let dates = all.iter().filter_map(|&r| s.tasks.get(&p.tasks.get(r)?.id));
    s.project = whole(p, dates, share, totals);
    s.assignment_amounts = by_assignment.into();
    s.totals = totals;
}

/// Working minutes from `base` to `now`, negative when earlier, counted over the gap alone: counting
/// both from the project start walks the calendar's exceptions over the whole plan, for every task.
pub(crate) fn slip(calendar: &crate::Calendar, base: crate::Moment, now: crate::Moment) -> i64 {
    // Most tasks are where they were.
    if base == now { 0 } else { count_to(calendar, base.date, now).saturating_sub(count_to(calendar, base.date, base)) }
}

/// Tasks scheduled as `dates` as one, `share` done, with `amounts` in all; none without tasks.
pub(crate) fn whole<'a>(
    p: &Project,
    dates: impl Iterator<Item = &'a crate::TaskDates> + Clone,
    share: Share,
    amounts: Amounts,
) -> Option<crate::TaskDates> {
    let first = dates.clone().min_by_key(|d| d.start_at)?;
    let last = dates.clone().max_by_key(|d| d.finish_at)?;
    let dur = slip(&p.calendar, first.start_at, last.finish_at).max(0);
    let done = share.of(dur).clamp(0, dur);
    Some(crate::TaskDates {
        finish: last.finish,
        finish_at: last.finish_at,
        late_start: first.start,
        late_finish: last.finish,
        slack: 0,
        free_slack: 0,
        critical: false,
        constraint_conflict: false,
        deadline_missed: false,
        driver: crate::Driver::ProjectStart,
        percent_complete: share.percent(),
        actual_start: dates.clone().filter_map(|d| d.actual_start).min(),
        actual_finish: dates.filter_map(|d| d.actual_finish).max().filter(|_| share.complete),
        actual_duration: done,
        remaining_duration: dur - done,
        complete_through: None,
        amounts,
        variance: None,
        milestone: false,
        ..*first
    })
}
