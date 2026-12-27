//! Progress by day: how much of each task was done on each day, as Microsoft Project's timephased
//! Percent Complete and Cumulative Percent Complete.
//!
//! - The done part of a task lies on the first days it is worked on from its actual start, or with
//!   [`crate::ActualCosts::spread_percent`] over those up to the status date.
//! - Where work was typed by day, the done part lies on the days the work was done, as that work.
//! - A summary's is its subtasks' together, a longer one counting for more, as its % complete is.
//!
//! Worked out from the plan as it stands, never stored: what was reported when is another thing.

use std::collections::BTreeMap;

use crate::by_day::{done_of, put};
use crate::usage::Spreader;
use crate::{Date, DayAmounts, ModelError, Outline, Project, Schedule, TaskId};

/// A task's working minutes done, by day.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DoneDays {
    /// They add up to its actual duration.
    pub days: BTreeMap<Date, i64>,
    /// Its duration.
    pub all: i64,
    /// The day it was complete.
    pub finished: Option<Date>,
}

impl DoneDays {
    /// The minutes done by the end of `day`.
    pub fn through(&self, day: Date) -> i64 {
        self.days.range(..=day).fold(0, |sum, (_, n)| sum.saturating_add(*n))
    }

    /// Cumulative % complete at the end of `day`: half up, 100 only once complete and never 0 once
    /// some is done.
    pub fn percent_through(&self, day: Date) -> u8 {
        if self.finished.is_some_and(|f| f <= day) {
            return 100;
        }
        let (done, all) = (i128::from(self.through(day)), i128::from(self.all));
        if done <= 0 || all <= 0 {
            return 0;
        }
        u8::try_from(((done * 200 + all) / (all * 2)).clamp(1, 99)).unwrap_or(99)
    }

    /// `amount`, earned by all that is done, as far as it was by the end of `day`.
    pub(crate) fn share_through(&self, amount: i64, day: Date) -> i64 {
        let all = self.days.values().fold(0i64, |sum, n| sum.saturating_add(*n));
        if self.finished.is_some_and(|f| f <= day) { amount } else { crate::usage::part(amount, self.through(day), all) }
    }
}

/// Each active task's progress by day, over `s`, the schedule of `p`; `amounts` are the plan's
/// ([`crate::day_amounts`]). An error when it spans more days than are walked.
pub fn progress_by_day(p: &Project, s: &Schedule, amounts: &DayAmounts) -> Result<BTreeMap<TaskId, DoneDays>, ModelError> {
    let held = p.with_waits(s);
    let p = held.as_ref();
    let mut spreader = Spreader::new(p, s);
    let inactive = p.inactive_tasks();
    let children = Outline::of(p).children();
    // The work done by day on the tasks it was typed by day on.
    let mut typed: BTreeMap<TaskId, BTreeMap<Date, i64>> = BTreeMap::new();
    for a in p.assignments.iter().filter(|a| a.shape.is_some() || a.actual_work.is_some()) {
        typed.entry(a.task).or_default();
    }
    for ((task, _), days) in &amounts.assignments {
        if let Some(all) = typed.get_mut(task) {
            for (d, n) in &days.actual_work {
                let e = all.entry(*d).or_insert(0);
                *e = e.saturating_add(*n);
            }
        }
    }
    let resources: BTreeMap<crate::ResourceId, &crate::Resource> = p.resources.iter().map(|r| (r.id, r)).collect();
    let mut crews: BTreeMap<TaskId, Vec<(&crate::Assignment, &crate::Resource)>> = BTreeMap::new();
    for a in &p.assignments {
        if let Some(r) = resources.get(&a.resource) {
            crews.entry(a.task).or_default().push((a, r));
        }
    }
    let mut rows = vec![None::<DoneDays>; p.tasks.len()];
    // Subtasks come after their summary, so from the last row up each is ready before it.
    for (row, t) in p.tasks.iter().enumerate().rev() {
        let Some(d) = s.tasks.get(&t.id).filter(|_| !inactive.contains(&t.id)) else { continue };
        let below = children.get(row).map(Vec::as_slice).unwrap_or_default();
        let mut out = DoneDays::default();
        if below.is_empty() {
            out.all = d.actual_duration.saturating_add(d.remaining_duration);
            out.finished = d.actual_finish.map(|m| m.date);
            let by_work: Vec<(Date, i128)> = typed.get(&t.id).into_iter().flatten().map(|(d, n)| (*d, i128::from(*n))).collect();
            if d.actual_duration > 0 {
                let shares = if by_work.is_empty() {
                    let crew = crews.get(&t.id).map(Vec::as_slice).unwrap_or_default();
                    let plan = spreader.worked_on(t, d, false, crew)?;
                    let length = plan.values().fold(0i64, |sum, n| sum.saturating_add(*n));
                    let until = p.status_date.filter(|_| p.options.actual_costs.spread_percent && !t.is_complete());
                    done_of(&plan, crate::usage::part(length, d.actual_duration, out.all), until, d.start).0
                } else {
                    by_work
                };
                put(&mut out.days, d.actual_duration, &shares, d.start);
            }
        } else {
            let each: Vec<&DoneDays> = below.iter().filter_map(|c| rows.get(*c)?.as_ref()).collect();
            for x in &each {
                out.all = out.all.saturating_add(x.all);
                for (d, n) in &x.days {
                    let e = out.days.entry(*d).or_insert(0);
                    *e = e.saturating_add(*n);
                }
            }
            let finishes: Option<Vec<Date>> = each.iter().map(|x| x.finished).collect();
            out.finished = finishes.and_then(|f| f.into_iter().max());
        }
        if let Some(r) = rows.get_mut(row) {
            *r = Some(out);
        }
    }
    Ok(p.tasks.iter().zip(rows).filter_map(|(t, r)| Some((t.id, r?))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Progress, ResourceId, ResourceType, day_amounts, parse_working_time, schedule};

    fn day(n: u32) -> Date {
        format!("2026-01-{n:02}").parse().unwrap()
    }

    fn of(p: &Project) -> BTreeMap<TaskId, DoneDays> {
        let s = schedule(p).unwrap();
        progress_by_day(p, &s, &day_amounts(p, &s).unwrap()).unwrap()
    }

    fn list(d: &DoneDays) -> Vec<(u32, i64)> {
        d.days.iter().map(|(d, n)| (d.ymd().2, *n)).collect()
    }

    /// Dig, 4 days from Monday 5 January, half done, under Build with Pour, 4 days, not begun.
    fn plan() -> (Project, [TaskId; 3]) {
        let mut p = Project::new("t", day(5));
        let ids = ["Build", "Dig", "Pour"].map(|n| p.add_task(n, 4 * 480).unwrap());
        for id in &ids[1..] {
            p.task_mut(*id).unwrap().outline_level = 2;
        }
        p.set_progress(ids[1], &Progress { percent: Some(50), ..Progress::default() }).unwrap();
        (p, ids)
    }

    #[test]
    fn the_done_part_is_the_first_days_and_a_summary_adds_its_tasks_up() {
        let (p, [build, dig, pour]) = plan();
        let done = of(&p);
        assert_eq!(list(&done[&dig]), [(5, 480), (6, 480)]);
        assert_eq!([4, 5, 6, 30].map(|n| done[&dig].percent_through(day(n))), [0, 25, 50, 50]);
        assert_eq!((list(&done[&build]), done[&build].all), (vec![(5, 480), (6, 480)], 8 * 480));
        assert_eq!([5, 6].map(|n| done[&build].percent_through(day(n))), [13, 25]);
        assert!(done[&pour].days.is_empty() && done[&pour].percent_through(day(30)) == 0);
    }

    /// Mornings only on Monday, a day off on Tuesday.
    #[test]
    fn a_day_counts_for_its_working_time() {
        let (mut p, [_, dig, _]) = plan();
        p.calendar.set_weekday_times(0, vec![parse_working_time("8:00-12:00").unwrap()]).unwrap();
        p.calendar.set_exception(day(6), Vec::new()).unwrap();
        assert_eq!(list(&of(&p)[&dig]), [(5, 240), (7, 480), (8, 240)]);
    }

    #[test]
    fn a_milestone_is_done_on_its_day_and_an_inactive_task_never() {
        let (mut p, [build, dig, _]) = plan();
        let handover = p.add_task("Handover", 0).unwrap();
        p.set_progress(handover, &Progress { percent: Some(100), ..Progress::default() }).unwrap();
        let s = schedule(&p).unwrap();
        let on = s.tasks[&handover].actual_finish.unwrap().date;
        let done = of(&p);
        assert_eq!([on.add_days(-1).unwrap(), on].map(|d| done[&handover].percent_through(d)), [0, 100]);
        p.set_progress(dig, &Progress { percent: Some(0), ..Progress::default() }).unwrap();
        p.task_mut(dig).unwrap().inactive = true;
        let done = of(&p);
        assert!(!done.contains_key(&dig) && done[&build].all == 4 * 480);
    }

    #[test]
    fn work_typed_by_day_puts_the_progress_on_its_days() {
        let (mut p, [_, _, pour]) = plan();
        let ann: ResourceId = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(pour, ann, None).unwrap();
        for (n, hours) in [(5, 2), (6, 6)] {
            let s = schedule(&p).unwrap();
            p.set_day_actual_work(&s, pour, ann, day(n), hours * 60).unwrap();
        }
        let done = of(&p);
        let (first, second) = (done[&pour].days[&day(5)], done[&pour].days[&day(6)]);
        assert_eq!(second, first * 3, "{:?}", done[&pour]);
        assert_eq!(first + second, schedule(&p).unwrap().tasks[&pour].actual_duration);
    }

    #[test]
    fn progress_spread_to_the_status_date_is() {
        let (mut p, [_, dig, _]) = plan();
        p.status_date = Some(day(7));
        p.options.actual_costs.spread_percent = true;
        assert_eq!(list(&of(&p)[&dig]), [(5, 320), (6, 320), (7, 320)]);
    }

    /// 2h on Monday and 6h on Tuesday as typed; Wednesday's status date moves neither.
    #[test]
    fn work_typed_by_day_stays_there_when_progress_is_spread() {
        let mut p = Project::new("t", day(5));
        let dig = p.add_task("Dig", 5 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(dig, ann, None).unwrap();
        for (n, work) in [(5, 120), (6, 360)] {
            let s = schedule(&p).unwrap();
            p.set_day_actual_work(&s, dig, ann, day(n), work).unwrap();
        }
        let typed = list(&of(&p)[&dig]);
        p.status_date = Some(day(7));
        p.options.actual_costs.spread_percent = true;
        assert_eq!((list(&of(&p)[&dig]), typed.iter().map(|(d, _)| *d).collect::<Vec<_>>()), (typed, vec![5, 6]));
    }
}
