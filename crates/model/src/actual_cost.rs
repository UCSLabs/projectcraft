//! Actual costs typed in, in place of those worked out from the work done, as Microsoft Project's
//! "Actual costs are always calculated by Project" turned off
//! (<https://support.microsoft.com/en-us/project/actual-cost-fields>):
//! - Turned off, an actual cost is what was typed, 0 until then; the remaining cost still comes
//!   from the remaining work, and the cost is the two together. What was worked out so far stays.
//! - Left on, one can be typed once the task is complete. Turning it on clears those typed.
//!
//! A cost resource's part is an amount, whatever the work: its cost stays that amount, of which the
//! typed is spent; more than it, or any typed once the task is complete, is the new amount.
//!
//! One can be typed day by day too, as in Project's usage views: the total is then what the days add
//! up to. Typing the total again spreads it as ProjectCraft does.
//!
//! A task's is held as its assignments' ([`crate::Assignment::actual_cost`]) and what is no
//! resource's ([`crate::Details::actual_fixed_cost`]).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::resource::check_money;
use crate::{Date, ModelError, Project, ResourceId, TaskId, Units, div_half_even, schedule};

/// Who enters actual costs, and the days what is typed falls on ([`crate::day_amounts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ActualCosts {
    /// They are typed, never worked out.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub by_hand: bool,
    /// Those typed are spread up to the status date, not just over the days work is done.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub spread_cost: bool,
    /// And so is the work done.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub spread_percent: bool,
}

impl ActualCosts {
    pub(crate) fn is_default(&self) -> bool {
        *self == ActualCosts::default()
    }

    /// The actual cost in force, when it isn't the one worked out.
    pub(crate) fn typed(self, cost: Option<i64>, complete: bool) -> Option<i64> {
        if self.by_hand { Some(cost.unwrap_or(0)) } else { cost.filter(|_| complete) }
    }
}

/// The most days with an amount typed on them, of one actual cost or budget: over ten years of them.
pub const MAX_COST_DAYS: usize = 4_000;

/// Refuses days no command could have made.
pub(crate) fn check_days(days: &BTreeMap<Date, i64>) -> Result<(), ModelError> {
    if days.len() > MAX_COST_DAYS {
        return Err(ModelError::Invalid(format!("more than {MAX_COST_DAYS} days with amounts typed on them")));
    }
    days.values().try_for_each(|c| check_money(*c).map(|_| ()))
}

pub(crate) fn sum(days: &BTreeMap<Date, i64>) -> i64 {
    days.values().fold(0, |a, c| a.saturating_add(*c))
}

impl crate::Assignment {
    /// Takes these days' costs, and so their total, as its actual cost.
    pub fn spend_by_day(&mut self, days: BTreeMap<Date, i64>, complete: bool) {
        self.spend(Some(sum(&days)), complete);
        self.actual_cost_days = days;
    }

    /// Takes `cost` as its actual cost, on a task `complete` or not.
    pub fn spend(&mut self, cost: Option<i64>, complete: bool) {
        self.actual_cost = cost;
        self.actual_cost_days.clear();
        if let (Units::Cost(amount), Some(c)) = (self.units, cost)
            && (complete || c > amount)
        {
            self.units = Units::Cost(c);
        }
    }
}

impl Project {
    /// Whether actual costs are typed. Those worked out so far are kept as typed; the other way
    /// round, those typed go.
    pub fn set_actual_costs_by_hand(&mut self, by_hand: bool) -> Result<(), ModelError> {
        if by_hand == self.options.actual_costs.by_hand {
            return Ok(());
        }
        let now = if by_hand { Some(schedule(self)?) } else { None };
        self.options.actual_costs.by_hand = by_hand;
        for a in &mut self.assignments {
            a.actual_cost = now.as_ref().and_then(|s| s.assignment_amounts.get(&(a.task, a.resource))).map(|x| x.actual_cost);
        }
        for t in &mut self.tasks {
            t.details.actual_fixed_cost = now.as_ref().and_then(|s| s.own_actual_costs.get(&t.id)).copied();
        }
        self.normalize_actual_costs();
        Ok(())
    }

    fn can_type_actual_cost(&self, id: TaskId) -> Result<(), ModelError> {
        let t = self.task(id)?;
        if self.is_summary(id) {
            return Err(ModelError::Invalid("a summary task's actual cost is its subtasks'".into()));
        }
        if !self.options.actual_costs.by_hand && !t.is_complete() {
            return Err(ModelError::Invalid(
                "an actual cost can be entered once the task is complete, or when Project Options don't have actual costs calculated".into(),
            ));
        }
        Ok(())
    }

    /// Sets a task's actual cost, or with none takes away what was typed. It is shared among its
    /// assignments and its fixed cost as their costs are; all of it is the task's own when they
    /// cost nothing.
    pub fn set_actual_cost(&mut self, id: TaskId, minor: Option<i64>) -> Result<(), ModelError> {
        self.can_type_actual_cost(id)?;
        let total = minor.map(check_money).transpose()?;
        let d = &mut self.task_mut(id)?.details;
        d.actual_fixed_cost = None;
        d.actual_fixed_days.clear();
        self.assignments.iter_mut().filter(|a| a.task == id).for_each(|a| a.actual_cost = None);
        let Some(total) = total else { return Ok(()) };
        let s = self.worked_out(id)?;
        let complete = self.task(id)?.is_complete();
        let costs = s.assignment_amounts.range((id, ResourceId(0))..=(id, ResourceId(u32::MAX))).map(|((_, r), x)| (*r, x.cost));
        let costs: Vec<(ResourceId, i64)> = costs.collect();
        let all: i128 = costs.iter().map(|(_, c)| i128::from(*c)).sum::<i128>() + i128::from(self.task(id)?.fixed_cost);
        let (mut upto, mut given) = (0i128, 0i64);
        for (r, cost) in costs {
            // Each up to the running total, so the rounding never adds up.
            upto += i128::from(cost);
            let next = if all > 0 { i64::try_from(div_half_even(i128::from(total) * upto, all)).unwrap_or(total) } else { 0 };
            if let Some(a) = self.assignments.iter_mut().find(|a| a.task == id && a.resource == r) {
                a.spend(Some(next.saturating_sub(given)), complete);
            }
            given = next;
        }
        self.task_mut(id)?.details.actual_fixed_cost = Some(total.saturating_sub(given));
        self.drop_worked_out(id, &s);
        Ok(())
    }

    /// The schedule with nothing typed on `id`, and actual costs worked out.
    fn worked_out(&self, id: TaskId) -> Result<crate::Schedule, ModelError> {
        let mut plain = self.clone();
        plain.options.actual_costs.by_hand = false;
        plain.task_mut(id)?.details.actual_fixed_cost = None;
        plain.assignments.iter_mut().filter(|a| a.task == id).for_each(|a| a.actual_cost = None);
        schedule(&plain)
    }

    /// Where they are worked out, one typed the same as that isn't typed.
    fn drop_worked_out(&mut self, id: TaskId, s: &crate::Schedule) {
        if !self.options.actual_costs.by_hand {
            let own = s.own_actual_costs.get(&id).copied();
            if let Ok(t) = self.task_mut(id) {
                t.details.actual_fixed_cost = t.details.actual_fixed_cost.filter(|c| Some(*c) != own);
            }
            for a in self.assignments.iter_mut().filter(|a| a.task == id) {
                let ours = s.assignment_amounts.get(&(id, a.resource)).map(|x| x.actual_cost);
                a.actual_cost = a.actual_cost.filter(|c| Some(*c) != ours);
            }
        }
        self.normalize_actual_costs();
    }

    /// The same for one assignment.
    pub fn set_assignment_actual_cost(&mut self, task: TaskId, resource: ResourceId, minor: Option<i64>) -> Result<(), ModelError> {
        self.can_type_actual_cost(task)?;
        let minor = minor.map(check_money).transpose()?;
        let s = self.worked_out(task)?;
        let complete = self.task(task)?.is_complete();
        let a = self.assignments.iter_mut().find(|a| a.task == task && a.resource == resource);
        a.ok_or_else(|| ModelError::Invalid(format!("resource {resource} is not assigned to task {task}")))?.spend(minor, complete);
        self.drop_worked_out(task, &s);
        Ok(())
    }

    /// Types what a resource's part in a task cost on `day`; the other days stay as they are.
    pub fn set_day_actual_cost(&mut self, s: &crate::Schedule, task: TaskId, resource: ResourceId, day: Date, minor: i64) -> Result<(), ModelError> {
        if !self.assignments.iter().any(|a| a.task == task && a.resource == resource) {
            return Err(ModelError::Invalid(format!("resource {resource} is not assigned to task {task}")));
        }
        self.set_part_on_day(s, task, Some(resource), day, minor)
    }

    /// Types what a task cost on `day`, its resources' parts and its own together; the other days stay
    /// as they are. It is shared among them as that day's actual cost is, else as their costs are; all
    /// of it is the task's own when they cost nothing.
    pub fn set_task_day_actual_cost(&mut self, s: &crate::Schedule, id: TaskId, day: Date, minor: i64) -> Result<(), ModelError> {
        self.can_type_actual_cost(id)?;
        check_money(minor)?;
        let amounts = crate::day_amounts(self, s)?;
        let on_day = |d: Option<&crate::ByDay>| d.and_then(|d| d.actual_cost.get(&day)).copied().unwrap_or(0);
        let crew: Vec<ResourceId> = self.assignments.iter().filter(|a| a.task == id).map(|a| a.resource).collect();
        let mut parts: Vec<(Option<ResourceId>, i64)> = crew.iter().map(|r| (Some(*r), on_day(amounts.assignments.get(&(id, *r))))).collect();
        parts.push((None, on_day(amounts.fixed.get(&id))));
        if parts.iter().all(|(_, c)| *c == 0) {
            // Those worked out: with costs typed, one nothing is typed for yet costs nothing.
            let plain = self.worked_out(id)?;
            let own = self.task(id)?.fixed_cost;
            for (r, c) in &mut parts {
                *c = r.map_or(own, |r| plain.assignment_amounts.get(&(id, r)).map_or(0, |x| x.cost));
            }
        }
        let all: i128 = parts.iter().map(|(_, c)| i128::from(*c)).sum();
        let (mut upto, mut given) = (0i128, 0i64);
        let mut out = self.clone();
        for (r, c) in parts {
            upto += i128::from(c);
            // The task's own is last: what is left.
            let next = match r {
                None => minor,
                Some(_) if all > 0 => i64::try_from(div_half_even(i128::from(minor) * upto, all)).unwrap_or(minor),
                Some(_) => 0,
            };
            out.set_part_on_day(s, id, r, day, next.saturating_sub(given))?;
            given = next;
        }
        *self = out;
        Ok(())
    }

    /// Types the actual cost on `day` of a resource's part in a task, or with none of the task's own.
    fn set_part_on_day(&mut self, s: &crate::Schedule, task: TaskId, resource: Option<ResourceId>, day: Date, minor: i64) -> Result<(), ModelError> {
        self.can_type_actual_cost(task)?;
        if self.inactive_tasks().contains(&task) {
            return Err(ModelError::Invalid("the task is inactive: it costs nothing".into()));
        }
        let by_day = |p: &Project, s: &crate::Schedule| {
            let mut all = crate::day_amounts(p, s)?;
            let part = resource.map_or_else(|| all.fixed.remove(&task), |r| all.assignments.remove(&(task, r)));
            Ok::<_, ModelError>(part.map(|d| d.actual_cost).unwrap_or_default())
        };
        let mut days = by_day(self, s)?;
        if days.get(&day).copied().unwrap_or(0) == minor {
            return Ok(());
        }
        days.insert(day, minor);
        days.retain(|_, c| *c != 0);
        check_days(&days)?;
        check_money(minor)?;
        check_money(sum(&days))?;
        let complete = self.task(task)?.is_complete();
        self.spend_part(task, resource, Some(&days), complete);
        if !self.options.actual_costs.by_hand {
            // Typed as it is worked out anyway isn't typed.
            let mut plain = self.clone();
            plain.spend_part(task, resource, None, complete);
            if by_day(&plain, &schedule(&plain)?)? == days {
                *self = plain;
            }
        }
        self.normalize_actual_costs();
        Ok(())
    }

    /// Takes these days as what a part of a task cost, or with none what is worked out.
    fn spend_part(&mut self, task: TaskId, resource: Option<ResourceId>, days: Option<&BTreeMap<Date, i64>>, complete: bool) {
        let Some(r) = resource else {
            if let Ok(t) = self.task_mut(task) {
                t.details.actual_fixed_cost = days.map(sum);
                t.details.actual_fixed_days = days.cloned().unwrap_or_default();
            }
            return;
        };
        for a in self.assignments.iter_mut().filter(|a| a.task == task && a.resource == r) {
            match days {
                Some(days) => a.spend_by_day(days.clone(), complete),
                None => a.spend(None, complete),
            }
        }
    }

    /// Drops typed actual costs that no longer count: of a task complete no more, unless they are
    /// always typed, when nothing typed is 0.
    pub fn normalize_actual_costs(&mut self) {
        if self.tasks.iter().all(|t| t.details.actual_fixed_cost.is_none() && t.details.actual_fixed_days.is_empty())
            && self.assignments.iter().all(|a| a.actual_cost.is_none() && a.actual_cost_days.is_empty())
        {
            return;
        }
        let by_hand = self.options.actual_costs.by_hand;
        let done: BTreeSet<TaskId> = self.tasks.iter().filter(|t| t.is_complete()).map(|t| t.id).collect();
        let kept = |id: TaskId, c: Option<i64>| c.filter(|c| if by_hand { *c != 0 } else { done.contains(&id) });
        for t in &mut self.tasks {
            t.details.actual_fixed_cost = kept(t.id, t.details.actual_fixed_cost);
            if t.details.actual_fixed_cost != Some(sum(&t.details.actual_fixed_days)) {
                t.details.actual_fixed_days.clear();
            }
        }
        for a in &mut self.assignments {
            // A cost resource's on a complete task is its amount.
            let by_day = !a.actual_cost_days.is_empty() && a.actual_cost == Some(sum(&a.actual_cost_days));
            a.actual_cost = kept(a.task, a.actual_cost).filter(|c| by_hand || !matches!(a.units, Units::Cost(all) if !by_day || all != *c));
            if a.actual_cost.is_none() || !by_day {
                a.actual_cost_days.clear();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, ResourceField, ResourceType};

    /// Half done: 80.00 on Monday. 5.00 more on Tuesday and 60.00 on Monday make 65.00.
    #[test]
    fn an_actual_cost_is_typed_by_day() {
        let (mut p, id, ann) = plan();
        let day = |n: u32| format!("2026-01-{n:02}").parse::<Date>().unwrap();
        let put = |p: &mut Project, n, minor| p.set_day_actual_cost(&schedule(p).unwrap(), id, ann, day(n), minor);
        let days = |p: &Project| crate::day_amounts(p, &schedule(p).unwrap()).unwrap().assignments[&(id, ann)].clone();
        assert!(put(&mut p, 5, 1).is_err(), "worked out, and not complete");
        p.set_actual_costs_by_hand(true).unwrap();
        put(&mut p, 6, 500).unwrap();
        put(&mut p, 5, 6_000).unwrap();
        assert_eq!(p.assignments[0].actual_cost, Some(6_500));
        assert_eq!(days(&p).actual_cost.into_iter().collect::<Vec<_>>(), [(day(5), 6_000), (day(6), 500)]);
        // What is left to do costs what it did, on its own day.
        assert_eq!(days(&p).cost.into_iter().collect::<Vec<_>>(), [(day(5), 6_000), (day(6), 8_500)]);
        // In a currency of three decimal places the days are ten times the number, too.
        let mut other = p.clone();
        other.set_currency(crate::Currency { digits: 3, ..p.currency.clone() }).unwrap();
        assert_eq!((other.assignments[0].actual_cost, other.assignments[0].actual_cost_days[&day(6)]), (Some(65_000), 5_000));
        assert!(put(&mut p, 5, -1).is_err() && put(&mut p, 5, crate::MAX_MONEY).is_err());
        // A total typed is spread again, and days that don't add up to it don't count.
        let before = p.clone();
        p.set_assignment_actual_cost(id, ann, Some(6_500)).unwrap();
        assert!(p.assignments[0].actual_cost_days.is_empty());
        p = before;
        p.assignments[0].actual_cost = Some(1);
        p.normalize_actual_costs();
        assert!(p.assignments[0].actual_cost_days.is_empty());
        // Of a complete task, where they are worked out: the same total on other days is typed.
        p.set_actual_costs_by_hand(false).unwrap();
        p.set_progress(id, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        put(&mut p, 6, 0).unwrap();
        put(&mut p, 9, 8_000).unwrap();
        assert_eq!(days(&p).actual_cost.into_iter().collect::<Vec<_>>(), [(day(5), 8_000), (day(9), 8_000)]);
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        p.normalize_actual_costs();
        assert!(p.assignments[0].actual_cost_days.is_empty());
    }

    /// Half done, 100.00 on Monday: 80.00 of Ann and 20.00 of the task's own. 50.00 typed there is
    /// shared the same way; 30.00 on Wednesday, when nothing was spent, as their costs are.
    #[test]
    fn a_task_s_actual_cost_is_typed_by_day() {
        let (mut p, id, ann) = plan();
        let day = |n: u32| format!("2026-01-{n:02}").parse::<Date>().unwrap();
        let put = |p: &mut Project, n, minor| p.set_task_day_actual_cost(&schedule(p).unwrap(), id, day(n), minor);
        let days = |p: &Project| {
            let all = crate::day_amounts(p, &schedule(p).unwrap()).unwrap();
            let list = |d: &BTreeMap<Date, i64>| d.iter().map(|(d, c)| (d.ymd().2, *c)).collect::<Vec<_>>();
            (list(&all.assignments[&(id, ann)].actual_cost), list(&all.fixed[&id].actual_cost))
        };
        assert!(put(&mut p, 5, 1).is_err(), "worked out, and not complete");
        p.set_actual_costs_by_hand(true).unwrap();
        put(&mut p, 5, 5_000).unwrap();
        put(&mut p, 7, 3_000).unwrap();
        assert_eq!(days(&p), (vec![(5, 4_000), (7, 2_400)], vec![(5, 1_000), (7, 600)]));
        assert_eq!(amounts(&p, id).0, 8_000);
        assert!(put(&mut p, 5, -1).is_err() && put(&mut p, 5, crate::MAX_MONEY + 1).is_err());
        assert_eq!(amounts(&p, id).0, 8_000, "refused whole");
        let mut other = p.clone();
        other.set_currency(crate::Currency { digits: 3, ..p.currency.clone() }).unwrap();
        assert_eq!(other.task(id).unwrap().details.actual_fixed_days[&day(7)], 6_000);
        // A total typed is spread again.
        p.set_actual_cost(id, Some(8_000)).unwrap();
        assert!(p.task(id).unwrap().details.actual_fixed_days.is_empty() && p.assignments[0].actual_cost_days.is_empty());
        // Of a complete task, where they are worked out: what is typed as it is anyway isn't typed.
        p.set_actual_costs_by_hand(false).unwrap();
        p.set_progress(id, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        let plain = p.clone();
        put(&mut p, 6, 0).unwrap();
        assert_eq!(days(&p), (vec![(5, 8_000)], vec![(5, 2_000)]));
        put(&mut p, 6, 10_000).unwrap();
        assert_eq!(p, plain);
        // Complete, costs typed and none yet: still shared as they would cost.
        p.set_actual_costs_by_hand(true).unwrap();
        p.set_actual_cost(id, None).unwrap();
        assert_eq!(amounts(&p, id).0, 0);
        put(&mut p, 5, 5_000).unwrap();
        assert_eq!(days(&p), (vec![(5, 4_000)], vec![(5, 1_000)]));
        // Nothing costs anything: all the task's own.
        let trip = p.add_task("Trip", 480).unwrap();
        p.set_actual_costs_by_hand(true).unwrap();
        p.set_task_day_actual_cost(&schedule(&p).unwrap(), trip, day(5), 700).unwrap();
        assert_eq!(p.task(trip).unwrap().details.actual_fixed_cost, Some(700));
        p.indent(&[trip]).unwrap();
        assert!(put(&mut p, 5, 1).is_err(), "a summary's is its subtasks'");
    }

    /// Two days of Ann at 10.00 an hour (160.00) and 40.00 of fixed cost, half done.
    fn plan() -> (Project, TaskId, ResourceId) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let id = p.add_task("Dig", 960).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.set_resource(ann, &[ResourceField::StandardRate(1_000)]).unwrap();
        p.assign(id, ann, None).unwrap();
        p.set_fixed_cost(id, 4_000).unwrap();
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        (p, id, ann)
    }

    fn amounts(p: &Project, id: TaskId) -> (i64, i64, i64) {
        let a = schedule(p).unwrap().tasks[&id].amounts;
        assert_eq!(p.cost_by_task(schedule(p).ok().as_ref())[&id], a.cost);
        assert_eq!(p.total_cost(schedule(p).ok().as_ref()), schedule(p).unwrap().totals.cost);
        (a.actual_cost, a.remaining_cost, a.cost)
    }

    #[test]
    fn typed_actual_costs_keep_the_remaining_cost_and_change_the_cost() {
        let (mut p, id, ann) = plan();
        assert_eq!(amounts(&p, id), (10_000, 10_000, 20_000));
        assert!(p.set_actual_cost(id, Some(1)).is_err(), "worked out, and not complete");
        // Turned off, what there is stays; then 130.00 is typed, shared 4 to 1.
        p.set_actual_costs_by_hand(true).unwrap();
        assert_eq!(amounts(&p, id), (10_000, 10_000, 20_000));
        p.set_actual_cost(id, Some(13_000)).unwrap();
        assert_eq!((p.assignments[0].actual_cost, p.task(id).unwrap().details.actual_fixed_cost), (Some(10_400), Some(2_600)));
        assert_eq!(amounts(&p, id), (13_000, 10_000, 23_000));
        p.set_assignment_actual_cost(id, ann, Some(9_000)).unwrap();
        // More done: only what is left to pay for changes.
        p.set_progress(id, &Progress { percent: Some(75), ..Progress::default() }).unwrap();
        assert_eq!(amounts(&p, id), (11_600, 5_000, 16_600));
        // None typed is none spent.
        p.set_actual_cost(id, None).unwrap();
        assert_eq!(amounts(&p, id), (0, 5_000, 5_000));
        // Worked out again: what was typed is gone.
        p.set_actual_cost(id, Some(500)).unwrap();
        p.set_actual_costs_by_hand(false).unwrap();
        assert_eq!(amounts(&p, id), (15_000, 5_000, 20_000));
        assert!(p.set_actual_cost(id, Some(-1)).is_err() && p.set_actual_cost(TaskId(99), None).is_err());
    }

    /// 50.00 of travel: 20.00 spent leaves 30.00; 60.00 spent is what it costs.
    #[test]
    fn a_cost_resource_keeps_its_amount_until_more_is_spent() {
        let (mut p, id, _) = plan();
        let travel = p.add_resource(Some("Travel"), ResourceType::Cost, None).unwrap();
        p.assign(id, travel, Some(Units::Cost(5_000))).unwrap();
        p.set_actual_costs_by_hand(true).unwrap();
        let of = |p: &Project| {
            let a = schedule(p).unwrap().assignment_amounts[&(id, travel)];
            (a.actual_cost, a.remaining_cost, a.cost)
        };
        assert_eq!(of(&p), (2_500, 2_500, 5_000));
        p.set_assignment_actual_cost(id, travel, Some(2_000)).unwrap();
        assert_eq!(of(&p), (2_000, 3_000, 5_000));
        p.set_assignment_actual_cost(id, travel, Some(6_000)).unwrap();
        assert_eq!(of(&p), (6_000, 0, 6_000));
        p.set_progress(id, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        p.set_assignment_actual_cost(id, travel, Some(1_000)).unwrap();
        assert_eq!(of(&p), (1_000, 0, 1_000));
    }

    #[test]
    fn a_complete_task_takes_one_until_it_is_open_again() {
        let (mut p, id, _) = plan();
        p.set_progress(id, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        p.set_actual_cost(id, Some(21_001)).unwrap();
        assert_eq!(amounts(&p, id), (21_001, 0, 21_001));
        p.set_progress(id, &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        assert_eq!(amounts(&p, id), (10_000, 10_000, 20_000));
        p.normalize_actual_costs();
        p.set_progress(id, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        assert_eq!(amounts(&p, id), (20_000, 0, 20_000));
        // No rate and no fixed cost: all the task's own.
        let trip = p.add_task("Trip", 480).unwrap();
        p.set_actual_costs_by_hand(true).unwrap();
        p.set_actual_cost(trip, Some(700)).unwrap();
        assert_eq!(amounts(&p, trip), (700, 0, 700));
        p.indent(&[trip]).unwrap();
        assert!(p.set_actual_cost(id, Some(1)).is_err(), "a summary's is its subtasks'");
    }
}
