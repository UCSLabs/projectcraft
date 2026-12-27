//! Baselines, as Microsoft Project's Set Baseline: a saved copy of each task's start, finish,
//! duration, work and cost, and each assignment's start, finish, work and cost, in one of
//! [`BASELINE_SLOTS`] slots (0 is Baseline, 1–10 Baseline1–Baseline10). Copied from a schedule
//! when set and never recomputed, so it never feeds the scheduler. Stored sparsely: a task or
//! assignment holds only the slots set for it.
//!
//! Baselining selected tasks recalculates the baselines of the summaries above them from their
//! subtasks' (Project's "Roll up baselines: To all summary tasks"): the earliest start, the
//! latest finish, the working time between them on the project calendar, and the subtasks' work
//! and cost plus the summary's own.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{Assignment, AssignmentWork, Calendar, MAX_MINUTES, ModelError, Moment, Outline, Project, Schedule, TaskId, Units, assignment_work};

/// Baseline slots: Baseline and Baseline1–Baseline10.
pub const BASELINE_SLOTS: u8 = 11;

/// One slot of a task's baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    /// 0 is Baseline, 1–10 Baseline1–Baseline10.
    pub slot: u8,
    pub start: Moment,
    pub finish: Moment,
    /// Working minutes.
    pub duration: i64,
    /// Working minutes of its work resources, a summary's with its subtasks'.
    pub work: i64,
    /// Minor units of the project currency, a summary's with its subtasks'.
    pub cost: i64,
}

/// One slot of an assignment's baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentBaseline {
    pub slot: u8,
    pub start: Moment,
    pub finish: Moment,
    /// A work resource's working minutes; a material's quantity in hundredths of its label; 0 for a cost.
    pub work: i64,
    /// Minor units of the project currency.
    pub cost: i64,
}

pub(crate) fn check_slot(slot: u8) -> Result<(), ModelError> {
    if slot < BASELINE_SLOTS { Ok(()) } else { Err(ModelError::Invalid(format!("baseline slot {slot} is not between 0 and 10"))) }
}

fn check_moment(m: Moment) -> Result<(), ModelError> {
    if m.minute <= 1440 { Ok(()) } else { Err(ModelError::Invalid(format!("minute {} of a day is past midnight", m.minute))) }
}

/// One baseline's fields in range (for a loaded file): slot, moments in order, amounts not negative.
fn check_one(slot: u8, start: Moment, finish: Moment, amounts: &[i64]) -> Result<(), ModelError> {
    check_slot(slot)?;
    check_moment(start)?;
    check_moment(finish)?;
    if finish < start {
        return Err(ModelError::Invalid(format!("baseline {slot} finishes before it starts")));
    }
    if amounts.iter().any(|n| *n < 0) {
        return Err(ModelError::Invalid(format!("baseline {slot} holds a negative amount")));
    }
    Ok(())
}

/// Slots strictly rising: each at most once, in order.
fn check_order(slots: impl Iterator<Item = u8>) -> Result<(), ModelError> {
    let mut last: Option<u8> = None;
    for s in slots {
        if last.is_some_and(|l| l >= s) {
            return Err(ModelError::Invalid(format!("baseline {s} given twice or out of order")));
        }
        last = Some(s);
    }
    Ok(())
}

/// Refuses tracking fields no command could have made (for a loaded file): baselines, actual
/// dates and actual duration out of range, and baseline dates saved for a slot that doesn't exist.
pub fn check_baselines(p: &Project) -> Result<(), ModelError> {
    let at = |id: TaskId, e: ModelError| ModelError::Invalid(format!("task {id}: {e}"));
    for t in &p.tasks {
        for b in &t.baselines {
            crate::check_minutes(b.duration).map_err(|e| at(t.id, e))?;
            check_one(b.slot, b.start, b.finish, &[b.work, b.cost]).map_err(|e| at(t.id, e))?;
        }
        check_order(t.baselines.iter().map(|b| b.slot)).map_err(|e| at(t.id, e))?;
        crate::check_minutes(t.actual_duration).map_err(|e| at(t.id, e))?;
        for m in t.manual.iter().flat_map(|m| [m.start, m.finish]).flatten() {
            check_moment(m)?;
        }
        for m in t.actual_start.iter().chain(&t.actual_finish) {
            check_moment(*m).map_err(|e| at(t.id, e))?;
        }
        match (t.actual_start, t.actual_finish) {
            (None, Some(_)) => return Err(at(t.id, ModelError::Invalid("an actual finish without an actual start".into()))),
            (Some(s), Some(f)) if f < s => return Err(at(t.id, ModelError::Invalid("the actual finish is before the actual start".into()))),
            _ => {}
        }
    }
    for a in &p.assignments {
        for b in &a.baselines {
            check_one(b.slot, b.start, b.finish, &[b.work, b.cost]).map_err(|e| at(a.task, e))?;
        }
        check_order(a.baselines.iter().map(|b| b.slot)).map_err(|e| at(a.task, e))?;
    }
    p.baselines_saved.keys().try_for_each(|s| check_slot(*s))
}

/// Puts `b` in its slot of `list`, kept in slot order, replacing what was there.
fn put<B>(list: &mut Vec<B>, b: B, slot: impl Fn(&B) -> u8) {
    match list.binary_search_by_key(&slot(&b), &slot) {
        Ok(i) => {
            if let Some(x) = list.get_mut(i) {
                *x = b;
            }
        }
        Err(i) => list.insert(i, b),
    }
}

/// Working minutes of `cal` from moment `a` to moment `b`; 0 when `b` is not after `a`.
pub(crate) fn minutes_between(cal: &Calendar, a: Moment, b: Moment) -> i64 {
    let before = |m: Moment| cal.times_on(m.date).iter().map(|t| i64::from(t.to.min(m.minute).saturating_sub(t.from))).sum::<i64>();
    cal.minutes_between(a.date, b.date).saturating_sub(before(a)).saturating_add(before(b)).max(0)
}

/// When `minutes` working minutes of `cal` from `from` are done, looking no further than `limit`.
fn finish_after(cal: &Calendar, from: Moment, minutes: i64, limit: Moment) -> Option<Moment> {
    let mut left = minutes.clamp(0, MAX_MINUTES);
    let mut d = from.date;
    while left > 0 && d <= limit.date {
        let lo = if d == from.date { from.minute } else { 0 };
        for t in cal.times_on(d) {
            let start = t.from.max(lo);
            let m = i64::from(t.to.saturating_sub(start));
            if m >= left {
                return Some(Moment { date: d, minute: start.saturating_add(u16::try_from(left).ok()?) });
            }
            left -= m;
        }
        d = d.add_days(1)?;
    }
    (left == 0).then_some(from)
}

impl Project {
    /// Whether any of `tasks` (every task, and the budgets, when `None`), or their assignments, holds baseline `slot`:
    /// setting it again overwrites a saved baseline.
    pub fn baseline_used(&self, slot: u8, tasks: Option<&[TaskId]>) -> bool {
        let chosen = |id: TaskId| tasks.is_none_or(|ids| ids.contains(&id));
        self.tasks.iter().any(|t| chosen(t.id) && t.baselines.iter().any(|b| b.slot == slot))
            || self.assignments.iter().any(|a| chosen(a.task) && a.baselines.iter().any(|b| b.slot == slot))
            || (tasks.is_none() && self.resources.iter().any(|r| r.details.budget_baselines.contains_key(&slot)))
    }

    /// The tasks `tasks` names (every task when `None`), refusing a missing one or an empty list.
    fn baseline_scope(&self, tasks: Option<&[TaskId]>) -> Result<BTreeSet<TaskId>, ModelError> {
        match tasks {
            None => Ok(self.tasks.iter().map(|t| t.id).collect()),
            Some([]) => Err(ModelError::Invalid("no tasks given to baseline".into())),
            Some(ids) => ids.iter().map(|id| self.task(*id).map(|t| t.id)).collect(),
        }
    }

    /// Saves baseline `slot` of `tasks` (every task when `None`) and their assignments from `s`,
    /// this project's schedule, replacing what the slot held for them; `saved` is when, if the
    /// caller knows. For selected tasks, the summaries above them that aren't selected are
    /// recalculated from their subtasks. The budgets are the whole project's: they are saved with
    /// every task.
    pub fn set_baseline(&mut self, s: &Schedule, slot: u8, tasks: Option<&[TaskId]>, saved: Option<crate::Date>) -> Result<(), ModelError> {
        check_slot(slot)?;
        let chosen = self.baseline_scope(tasks)?;
        let work = self.work_by_task();
        let cost = self.cost_by_task(Some(s));
        let mut task_baselines = Vec::with_capacity(chosen.len());
        for t in self.tasks.iter().filter(|t| chosen.contains(&t.id)) {
            let d = s.tasks.get(&t.id).ok_or(ModelError::NoTask(t.id))?;
            let (work, cost) = (work.get(&t.id).copied().unwrap_or(0), cost.get(&t.id).copied().unwrap_or(0));
            task_baselines.push((t.id, Baseline { slot, start: d.start_at, finish: d.finish_at, duration: t.duration, work, cost }));
        }
        let mut assignment_baselines = Vec::new();
        for (i, a) in self.assignments.iter().enumerate().filter(|(_, a)| chosen.contains(&a.task)) {
            let (start, finish) = self.assignment_span(s, a)?;
            let work = match assignment_work(a, self.task(a.task)?.duration, &self.options) {
                AssignmentWork::Minutes(n) | AssignmentWork::Quantity(n) => n,
                AssignmentWork::None => 0,
            };
            assignment_baselines.push((i, AssignmentBaseline { slot, start, finish, work, cost: self.assignment_cost(a, Some(s)) }));
        }
        if tasks.is_none() {
            let budgets = self.resources.iter().filter(|r| r.details.budget).map(|r| Ok((r.id, crate::by_day::budget_days(self, s, r)?)));
            for (id, days) in budgets.collect::<Result<Vec<_>, ModelError>>()? {
                let d = &mut self.resource_mut(id)?.details;
                // lean: a budget over more days than are kept is saved as its amount.
                let days = if crate::actual_cost::check_days(&days).is_ok() { days } else { BTreeMap::new() };
                // None is what one of nothing says.
                d.budget_baselines.remove(&slot);
                if d.budget_amount > 0 {
                    d.budget_baselines.insert(slot, crate::BudgetBaseline { amount: d.budget_amount, days });
                }
            }
        }
        for (id, b) in task_baselines {
            put(&mut self.task_mut(id)?.baselines, b, |b| b.slot);
        }
        for (i, b) in assignment_baselines {
            if let Some(a) = self.assignments.get_mut(i) {
                put(&mut a.baselines, b, |b| b.slot);
            }
        }
        if tasks.is_some() {
            self.roll_up_baseline(slot, &chosen, &work, &cost);
        }
        if let Some(d) = saved {
            self.baselines_saved.insert(slot, d);
        }
        Ok(())
    }

    /// Clears baseline `slot` from `tasks` (every task when `None`) and their assignments. The
    /// slot's saved date goes when nothing holds the slot any more.
    pub fn clear_baseline(&mut self, slot: u8, tasks: Option<&[TaskId]>) -> Result<(), ModelError> {
        check_slot(slot)?;
        let chosen = self.baseline_scope(tasks)?;
        for t in self.tasks.iter_mut().filter(|t| chosen.contains(&t.id)) {
            t.baselines.retain(|b| b.slot != slot);
        }
        for a in self.assignments.iter_mut().filter(|a| chosen.contains(&a.task)) {
            a.baselines.retain(|b| b.slot != slot);
        }
        if tasks.is_none() {
            self.resources.iter_mut().for_each(|r| drop(r.details.budget_baselines.remove(&slot)));
        }
        if !self.baseline_used(slot, None) {
            self.baselines_saved.remove(&slot);
        }
        Ok(())
    }

    /// When an assignment starts and finishes in `s`: on its resource's calendar where the
    /// schedule lists it, else from its task's start for its own duration on the project calendar
    /// (a work resource), or its task's start and finish (a material or cost).
    pub fn assignment_span(&self, s: &Schedule, a: &Assignment) -> Result<(Moment, Moment), ModelError> {
        if let Some(span) = s.assignments.get(&(a.task, a.resource)) {
            return Ok(*span);
        }
        let d = s.tasks.get(&a.task).ok_or(ModelError::NoTask(a.task))?;
        let short = matches!(a.units, Units::Work(_)) && a.span() < self.task(a.task)?.duration;
        let finish = if short { finish_after(&self.calendar, d.start_at, a.span(), d.finish_at) } else { None };
        // The start of its first working minute, once it has waited.
        let wait = a.offset();
        let first = if wait > 0 { finish_after(&self.calendar, d.start_at, wait.saturating_add(1), d.finish_at) } else { None };
        let start = first.map_or(d.start_at, |m| Moment { minute: m.minute.saturating_sub(1), ..m });
        let finish = finish.unwrap_or(d.finish_at);
        // One that does no work doesn't hold the task, however long it would wait.
        Ok((start.min(finish), finish))
    }

    /// Recalculates baseline `slot` of every summary above `chosen` that isn't chosen itself,
    /// innermost first, from its direct subtasks' baselines and its own work and cost (`work` and
    /// `cost` are the rolled-up current values). A summary none of whose subtasks holds the slot
    /// is left as it is.
    fn roll_up_baseline(&mut self, slot: u8, chosen: &BTreeSet<TaskId>, work: &BTreeMap<TaskId, i64>, cost: &BTreeMap<TaskId, i64>) {
        let kids = Outline::of(self).children();
        let mut parent = vec![None; kids.len()];
        for (s, ks) in kids.iter().enumerate() {
            for k in ks {
                if let Some(x) = parent.get_mut(*k) {
                    *x = Some(s);
                }
            }
        }
        let mut above = BTreeSet::new();
        for (row, t) in self.tasks.iter().enumerate() {
            if chosen.contains(&t.id) {
                let mut r = parent.get(row).copied().flatten();
                // Bounded by the outline's depth: each step goes to a row above.
                while let Some(p) = r.filter(|p| above.insert(*p)) {
                    r = parent.get(p).copied().flatten();
                }
            }
        }
        // Deepest first: a summary's subtasks are below it, so later rows come first.
        for row in above.into_iter().rev() {
            let Some(id) = self.tasks.get(row).map(|t| t.id).filter(|id| !chosen.contains(id)) else { continue };
            let sub: Vec<(TaskId, Baseline)> = kids
                .get(row)
                .into_iter()
                .flatten()
                .filter_map(|k| self.tasks.get(*k))
                .filter_map(|t| t.baselines.iter().find(|b| b.slot == slot).map(|b| (t.id, *b)))
                .collect();
            let (Some(start), Some(finish)) = (sub.iter().map(|(_, b)| b.start).min(), sub.iter().map(|(_, b)| b.finish).max()) else { continue };
            // Its own work and cost: its rolled-up value less its direct subtasks'.
            let own = |m: &BTreeMap<TaskId, i64>| {
                let kids_now = kids.get(row).into_iter().flatten().filter_map(|k| self.tasks.get(*k)).map(|t| m.get(&t.id).copied().unwrap_or(0));
                m.get(&id).copied().unwrap_or(0).saturating_sub(kids_now.fold(0i64, i64::saturating_add)).max(0)
            };
            let b = Baseline {
                slot,
                start,
                finish,
                duration: minutes_between(&self.calendar, start, finish).min(MAX_MINUTES),
                work: sub.iter().fold(own(work), |n, (_, b)| n.saturating_add(b.work)),
                cost: sub.iter().fold(own(cost), |n, (_, b)| n.saturating_add(b.cost)),
            };
            if let Some(t) = self.tasks.get_mut(row) {
                put(&mut t.baselines, b, |b| b.slot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Date;

    fn at(d: &str, h: u16) -> Moment {
        Moment { date: d.parse::<Date>().unwrap(), minute: h * 60 }
    }

    #[test]
    fn working_time_between_moments_and_after_a_moment() {
        let cal = Calendar::default();
        // Monday 5 January 2026, 8:00–12:00 and 13:00–17:00.
        assert_eq!(minutes_between(&cal, at("2026-01-05", 8), at("2026-01-05", 17)), 480);
        assert_eq!(minutes_between(&cal, at("2026-01-05", 10), at("2026-01-06", 14)), 360 + 300);
        assert_eq!(minutes_between(&cal, at("2026-01-05", 8), at("2026-01-13", 17)), 7 * 480);
        assert_eq!(minutes_between(&cal, at("2026-01-06", 8), at("2026-01-05", 8)), 0);
        let limit = at("2026-01-09", 17);
        assert_eq!(finish_after(&cal, at("2026-01-05", 8), 240, limit), Some(at("2026-01-05", 12)));
        assert_eq!(finish_after(&cal, at("2026-01-05", 8), 300, limit), Some(at("2026-01-05", 14)));
        assert_eq!(finish_after(&cal, at("2026-01-08", 8), 960, limit), Some(at("2026-01-09", 17)));
        assert_eq!(finish_after(&cal, at("2026-01-08", 8), 961, limit), None);
        assert_eq!(finish_after(&cal, at("2026-01-08", 8), 0, limit), Some(at("2026-01-08", 8)));
    }
}
