//! Resource usage and overallocation: each work resource's work, day by day, and the days it is
//! **overallocated**: given more work in a working day than its Max Units allow on its calendar
//! that day (Max Units × the day's working time), as Microsoft Project's resource workloads
//! (<https://support.microsoft.com/en-US/project/view-resource-workloads-and-availability-in-project-desktop>),
//! counted day by day.
//!
//! Without a contour ([`crate::Contour`]) an assignment's work is spread over the working minutes it spans, each
//! day taking its share (rounded so the days add up to the assignment's work exactly). A work
//! assignment worked on its resource's calendar spans what the schedule says
//! ([`Schedule::assignments`]); any other runs from its task's start for its own duration.
//!
//! Materials and cost resources have no calendar and no Max Units: they are never overallocated
//! and are not listed here.
//!
//! Worked out from a project and its schedule, never stored; the UI shows it. Bounded: a plan
//! whose assignments span more than [`MAX_USAGE_DAYS`] days in all is refused, not walked.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::{Calendar, Date, FULL_TIME, MAX_MINUTES, ModelError, Moment, Project, ResourceId, ResourceType, Schedule, TaskId, Units};

/// Most days walked over every assignment together: far more than any real plan's resources
/// work (300 assignments of a year each is about 110,000), so a hostile file costs a bounded time.
pub const MAX_USAGE_DAYS: usize = 5_000_000;

/// One work resource's work, day by day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceUsage {
    pub id: ResourceId,
    /// Work on each day it works, in working minutes, all its assignments together.
    pub days: BTreeMap<Date, i64>,
    /// Each assignment's work by day, by task, in the project's assignment order.
    pub assignments: Vec<(TaskId, BTreeMap<Date, i64>)>,
    /// The part of that which is overtime, by day and task: it doesn't count towards `over`.
    pub overtime: BTreeMap<(Date, TaskId), i64>,
    /// Its regular work in other plans ([`Project::work_elsewhere`]): in none of the above.
    pub elsewhere: BTreeMap<Date, i64>,
    /// The days this plan works it that it is overallocated, its work in other plans counted.
    pub over: BTreeSet<Date>,
    /// The units it works each day, overtime aside and other plans' counted, in hundredths of a percent.
    pub units: BTreeMap<Date, i64>,
}

impl ResourceUsage {
    /// Whether it is overallocated on any day.
    pub fn is_overallocated(&self) -> bool {
        !self.over.is_empty()
    }

    /// The most units it works on any day, in hundredths of a percent.
    pub fn peak(&self) -> i64 {
        self.units.values().copied().max().unwrap_or(0)
    }

    /// Its total work, in working minutes.
    pub fn work(&self) -> i64 {
        self.days.values().fold(0i64, |a, w| a.saturating_add(*w))
    }
}

impl Project {
    /// The working minutes a work resource has free on the days `from` to `to`: its working time at
    /// its units each day, less its regular work here and in other plans. A day given too much has
    /// none, and takes none from the others. 0 for a material or a cost.
    pub fn minutes_free(&self, usage: &Usage, id: ResourceId, from: Date, to: Date) -> i64 {
        let Some(r) = self.resource(id).ok().filter(|r| r.kind == ResourceType::Work) else { return 0 };
        let calendar = self.calendar_of(r);
        let used = usage.resource(id);
        let mut free = 0i64;
        let mut day = Some(from);
        while let Some(d) = day.filter(|d| *d <= to) {
            let there = calendar.minutes_on(d).saturating_mul(r.units_on(d).into()) / i64::from(FULL_TIME);
            let work = used.map_or(0, |u| {
                let over: i64 = u.overtime.range((d, TaskId(0))..=(d, TaskId(u32::MAX))).map(|(_, w)| *w).sum();
                let here = u.days.get(&d).copied().unwrap_or(0).saturating_sub(over);
                here.saturating_add(u.elsewhere.get(&d).copied().unwrap_or(0))
            });
            free = free.saturating_add(there.saturating_sub(work).max(0));
            day = d.add_days(1);
        }
        free
    }
}

/// Every work resource's usage, in Resource Sheet order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Usage {
    pub resources: Vec<ResourceUsage>,
}

impl Usage {
    /// A work resource's usage; `None` for a material, a cost resource or an unknown one.
    pub fn resource(&self, id: ResourceId) -> Option<&ResourceUsage> {
        self.resources.iter().find(|r| r.id == id)
    }

    /// Whether a resource is overallocated on any day; never a material or cost resource.
    pub fn is_overallocated(&self, id: ResourceId) -> bool {
        self.resource(id).is_some_and(ResourceUsage::is_overallocated)
    }

    /// The tasks with an overallocated assignment: one whose resource is overallocated on a day
    /// the assignment works.
    pub fn overallocated_tasks(&self) -> BTreeSet<TaskId> {
        let mut out = BTreeSet::new();
        for r in self.resources.iter().filter(|r| r.is_overallocated()) {
            for (task, days) in &r.assignments {
                if days.keys().any(|d| r.over.contains(d)) {
                    out.insert(*task);
                }
            }
        }
        out
    }

    /// Each overallocated assignment with the first day it is, the earliest first.
    pub fn overallocations(&self) -> Vec<(Date, TaskId, ResourceId)> {
        let first = |r: &ResourceUsage, days: &BTreeMap<Date, i64>| days.keys().find(|d| r.over.contains(d)).copied();
        let of = |r: &ResourceUsage| r.assignments.iter().filter_map(|(t, days)| Some((first(r, days)?, *t, r.id))).collect::<Vec<_>>();
        let mut out: Vec<_> = self.resources.iter().flat_map(of).collect();
        out.sort();
        out
    }
}

/// The working minutes of `times` between minutes `lo` and `hi` of the day.
fn clipped(times: &[crate::WorkingTime], lo: u16, hi: u16) -> i64 {
    times.iter().map(|t| i64::from(t.to.min(hi).saturating_sub(t.from.max(lo)))).sum()
}

fn too_long() -> ModelError {
    ModelError::Invalid(format!("the resources' work spans more than {MAX_USAGE_DAYS} days: too much to show day by day"))
}

/// Walks a calendar from `from`, day by day: the working minutes of each day up to `to` (if
/// given) and no more than `budget` minutes in all. Counts each day it steps against `steps`;
/// `None` when that runs out.
pub(crate) fn walk(cal: &Calendar, from: Moment, to: Option<Moment>, budget: i64, steps: &mut usize) -> Option<Vec<(Date, i64)>> {
    let mut out = Vec::new();
    let mut left = budget.clamp(0, MAX_MINUTES);
    let mut d = from.date;
    while left > 0 {
        if to.is_some_and(|t| d > t.date) {
            break;
        }
        *steps = steps.checked_sub(1)?;
        let lo = if d == from.date { from.minute } else { 0 };
        let hi = match to {
            Some(t) if t.date == d => t.minute,
            _ => u16::MAX,
        };
        let m = clipped(cal.times_on(d), lo, hi).min(left);
        if m > 0 {
            out.push((d, m));
            left -= m;
        }
        d = d.add_days(1)?;
    }
    Some(out)
}

/// Spreads `work` over the days in proportion to their minutes, as the contour shapes it, rounding so they add up to it.
pub(crate) fn spread(work: i64, contour: crate::Contour, minutes: &[(Date, i64)]) -> BTreeMap<Date, i64> {
    let total: i128 = minutes.iter().map(|(_, m)| i128::from(*m)).sum();
    let mut out = BTreeMap::new();
    if total <= 0 {
        return out;
    }
    let (mut done, mut given) = (0i128, 0i64);
    for (d, m) in minutes {
        done += i128::from(*m);
        let upto = contour.work_after(work, done, total);
        let w = upto.saturating_sub(given);
        given = upto;
        if w > 0 {
            *out.entry(*d).or_insert(0) += w;
        }
    }
    out
}

/// What a task's own calendar makes of a resource's: its calendar, whether resources' are
/// ignored, and whether it runs in elapsed time.
type Own = (Option<crate::CalendarId>, bool, bool);

/// Spreads assignments' work over the days they are worked, walking at most [`MAX_USAGE_DAYS`].
pub(crate) struct Spreader<'a> {
    p: &'a Project,
    s: &'a Schedule,
    /// The tasks with a calendar of their own: their work falls in the time both work.
    own: HashMap<TaskId, &'a crate::Task>,
    splits: HashMap<TaskId, &'a crate::Task>,
    calendars: BTreeMap<(ResourceId, Option<Own>), Cow<'a, Calendar>>,
    steps: usize,
}

impl<'a> Spreader<'a> {
    pub(crate) fn new(p: &'a Project, s: &'a Schedule) -> Self {
        let of = |f: fn(&crate::Task) -> bool| p.tasks.iter().filter(|t| f(t)).map(|t| (t.id, t)).collect();
        let own = of(|t| t.calendar.is_some() || t.duration_unit.is_elapsed());
        Spreader { p, s, own, splits: of(|t| !t.splits.is_empty()), calendars: BTreeMap::new(), steps: MAX_USAGE_DAYS }
    }

    /// The calendar a resource works on by itself.
    fn calendar(&mut self, r: &'a crate::Resource) -> &Calendar {
        let p = self.p;
        self.calendars.entry((r.id, None)).or_insert_with(|| p.calendar_of(r))
    }

    /// The working minutes of each day of a task, in its own working time; a summary's in the project's.
    pub(crate) fn task_days(&mut self, t: &crate::Task, d: &crate::TaskDates, summary: bool) -> Result<BTreeMap<Date, i64>, ModelError> {
        let cal = if summary { Cow::Borrowed(&self.p.calendar) } else { self.p.working_time_for(t, None) };
        let minutes = walk(&cal, d.start_at, Some(d.finish_at), MAX_MINUTES, &mut self.steps).ok_or_else(too_long)?;
        Ok(if summary || t.splits.is_empty() { minutes } else { worked_days(t, &minutes) }.into_iter().collect())
    }

    /// The working minutes of each day somebody works on a task: with work resources, the most any of
    /// them has that day, on their own calendars; else, or where those are fewer than its duration,
    /// [`Spreader::task_days`].
    pub(crate) fn worked_on(
        &mut self,
        t: &crate::Task,
        d: &crate::TaskDates,
        summary: bool,
        crew: &[(&crate::Assignment, &'a crate::Resource)],
    ) -> Result<BTreeMap<Date, i64>, ModelError> {
        let mut out: BTreeMap<Date, i64> = BTreeMap::new();
        for (a, r) in crew.iter().filter(|_| !summary) {
            for (day, m) in self.minutes(a, r, None)?.into_iter().flatten() {
                let e = out.entry(day).or_insert(0);
                *e = m.max(*e);
            }
        }
        let all = out.values().fold(0i64, |sum, m| sum.saturating_add(*m));
        if out.is_empty() || all < d.actual_duration.saturating_add(d.remaining_duration) { self.task_days(t, d, summary) } else { Ok(out) }
    }

    /// The project calendar's minutes on each day between two moments.
    pub(crate) fn project_days(&mut self, from: Moment, to: Moment) -> Result<Vec<(Date, i64)>, ModelError> {
        walk(&self.p.calendar, from, Some(to), MAX_MINUTES, &mut self.steps).ok_or_else(too_long)
    }

    /// A work assignment's work on each day; `None` for another kind, or a task without dates.
    pub(crate) fn days(&mut self, a: &crate::Assignment, r: &'a crate::Resource) -> Result<Option<BTreeMap<Date, i64>>, ModelError> {
        Ok(self.minutes(a, r, None)?.map(|minutes| a.spread(&minutes)))
    }

    /// The working minutes a work assignment has on each day: from its start to its end, or to the
    /// end of the day `through`.
    pub(crate) fn minutes(
        &mut self,
        a: &crate::Assignment,
        r: &'a crate::Resource,
        through: Option<Date>,
    ) -> Result<Option<Vec<(Date, i64)>>, ModelError> {
        let Units::Work(_) = a.units else { return Ok(None) };
        let through = through.map(|date| Moment { date, minute: 1_440 });
        let (p, own) = (self.p, self.own.get(&a.task).copied());
        let key = own.map(|t| (t.calendar, t.ignore_resource_calendar, t.duration_unit.is_elapsed()));
        let cal = self.calendars.entry((r.id, key)).or_insert_with(|| own.map_or_else(|| p.calendar_of(r), |t| p.working_time_for(t, Some(r))));
        let split = self.splits.get(&a.task);
        let length = split.map_or(a.span(), |t| t.with_splits(a.span()));
        let wait = a.offset();
        // One that waits is counted from the task's start, so a split before it does is seen.
        let own = if wait == 0 { self.s.assignments.get(&(a.task, r.id)) } else { None };
        let minutes = match own {
            Some((from, to)) => walk(cal, *from, Some(through.unwrap_or(*to)), MAX_MINUTES, &mut self.steps),
            None => {
                let Some(dates) = self.s.tasks.get(&a.task) else { return Ok(None) };
                walk(cal, dates.start_at, through, if through.is_some() { MAX_MINUTES } else { length }, &mut self.steps)
            }
        }
        .ok_or_else(too_long)?;
        let worked = split.map(|t| worked_days(t, &minutes)).unwrap_or(minutes);
        Ok(Some(if wait > 0 { after(wait, worked) } else { worked }))
    }
}

/// Each work resource's usage over `s`, the schedule of `p`. An error when the assignments span
/// more than [`MAX_USAGE_DAYS`] days in all.
pub fn usage(p: &Project, s: &Schedule) -> Result<Usage, ModelError> {
    let held = p.with_waits(s);
    let p = held.as_ref();
    let mut spreader = Spreader::new(p, s);
    let mut resources = Vec::new();
    // Each resource's assignments, in the project's order: one pass, however many resources.
    let mut by_resource: HashMap<ResourceId, Vec<&crate::Assignment>> = HashMap::new();
    let inactive = p.inactive_tasks();
    for a in p.assignments.iter().filter(|a| !inactive.contains(&a.task)) {
        by_resource.entry(a.resource).or_default().push(a);
    }
    for r in p.resources.iter().filter(|r| r.kind == ResourceType::Work) {
        let mut u = ResourceUsage {
            id: r.id,
            days: BTreeMap::new(),
            assignments: Vec::new(),
            overtime: BTreeMap::new(),
            elsewhere: p.work_elsewhere(r.id),
            over: BTreeSet::new(),
            units: BTreeMap::new(),
        };
        for a in by_resource.get(&r.id).into_iter().flatten() {
            let Some(days) = spreader.days(a, r)? else { continue };
            for (d, w) in &days {
                let e = u.days.entry(*d).or_insert(0);
                *e = e.saturating_add(*w);
            }
            if a.overtime > 0 {
                // Spread as the work is.
                let (mut done, mut given) = (0i64, 0i64);
                for (d, w) in &days {
                    done = done.saturating_add(*w);
                    let upto = part(a.overtime, done, a.work);
                    u.overtime.insert((*d, a.task), upto - given);
                    given = upto;
                }
            }
            u.assignments.push((a.task, days));
        }
        let mut extra: BTreeMap<Date, i64> = BTreeMap::new();
        for ((d, _), w) in &u.overtime {
            *extra.entry(*d).or_insert(0) += *w;
        }
        // Over when regular work × 100% > Max Units × the day's working time.
        let cal = spreader.calendar(r);
        let all: BTreeSet<Date> = u.days.keys().chain(u.elsewhere.keys()).copied().collect();
        for d in &all {
            let own = u.days.get(d).copied().unwrap_or(0);
            let minutes = i128::from(cal.minutes_on(*d));
            let room = i128::from(r.units_on(*d)) * minutes;
            let there = u.elsewhere.get(d).copied().unwrap_or(0);
            let regular = own.saturating_sub(extra.get(d).copied().unwrap_or(0)).saturating_add(there);
            // On a day off by its calendar (a task's own works it), of a day as the options count one.
            let whole = if minutes > 0 { minutes } else { i128::from(p.minutes_per_day()).max(1) };
            u.units.insert(*d, i64::try_from(i128::from(regular) * i128::from(FULL_TIME) / whole).unwrap_or(i64::MAX));
            if own > 0 && i128::from(regular) * i128::from(FULL_TIME) > room {
                u.over.insert(*d);
            }
        }
        resources.push(u);
    }
    Ok(Usage { resources })
}

/// `n` × `done` ÷ `all`, rounded down.
pub(crate) fn part(n: i64, done: i64, all: i64) -> i64 {
    if all <= 0 { 0 } else { i64::try_from(i128::from(n) * i128::from(done) / i128::from(all)).unwrap_or(i64::MAX) }
}

/// Each day's minutes less the first `wait` in all.
fn after(mut wait: i64, days: Vec<(Date, i64)>) -> Vec<(Date, i64)> {
    days.into_iter()
        .filter_map(|(d, m)| {
            let skip = wait.min(m);
            wait -= skip;
            (m > skip).then_some((d, m - skip))
        })
        .collect()
}

/// Each day's minutes of a split task's span less those in its gaps.
fn worked_days(t: &crate::Task, days: &[(Date, i64)]) -> Vec<(Date, i64)> {
    let (mut span, mut worked) = (0i64, 0i64);
    let mut out = Vec::with_capacity(days.len());
    for (d, m) in days {
        span = span.saturating_add(*m);
        let now = t.without_splits(span);
        if now > worked {
            out.push((*d, now - worked));
        }
        worked = now;
    }
    out
}

impl Project {
    /// Each work resource's usage over `s`, this project's schedule ([`usage`]).
    pub fn usage(&self, s: &Schedule) -> Result<Usage, ModelError> {
        usage(self, s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn minutes_free_are_what_its_work_leaves_each_day() {
        // A week from Monday 5 January 2026: two days full, then nothing.
        let mut p = Project::new("t", d("2026-01-05"));
        let task = p.add_task("Dig", 960).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let sand = p.add_resource(Some("Sand"), ResourceType::Material, None).unwrap();
        p.assign(task, ann, None).unwrap();
        let free = |p: &Project, id| {
            let s = crate::schedule(p).unwrap();
            p.minutes_free(&usage(p, &s).unwrap(), id, d("2026-01-05"), d("2026-01-11"))
        };
        assert_eq!((free(&p, ann), free(&p, sand)), (3 * 480, 0), "the weekend has none");
        // Half time: too much on Monday and Tuesday takes nothing from the other days.
        p.resource_mut(ann).unwrap().max_units = FULL_TIME / 2;
        assert_eq!(free(&p, ann), 3 * 240);
        // A day off, and work in another plan on another.
        p.set_resource_exception(ann, d("2026-01-07"), Vec::new()).unwrap();
        p.other_plans.push(crate::OtherPlan {
            name: "Shed".into(),
            id: None,
            kept: Default::default(),
            work: [(ann, vec![(d("2026-01-08"), 60)])].into(),
            times: BTreeMap::new(),
        });
        assert_eq!(free(&p, ann), 180 + 240);
    }

    #[test]
    fn work_is_spread_by_minutes_and_adds_up_exactly() {
        let days = [(d("2026-01-05"), 240), (d("2026-01-06"), 480), (d("2026-01-07"), 240)];
        let w = spread(1000, crate::Contour::Flat, &days);
        assert_eq!(w.values().sum::<i64>(), 1000);
        assert_eq!(w[&d("2026-01-06")], 500);
        assert!(spread(100, crate::Contour::Flat, &[]).is_empty());
        assert_eq!(spread(-5, crate::Contour::Flat, &days).values().sum::<i64>(), 0);
    }

    #[test]
    fn a_walk_clips_its_first_and_last_days_and_stops_at_its_budget() {
        let cal = Calendar::default();
        let mon = d("2026-01-05");
        let from = Moment { date: mon, minute: 13 * 60 };
        let to = Moment { date: d("2026-01-06"), minute: 10 * 60 };
        let mut steps = 100;
        assert_eq!(walk(&cal, from, Some(to), MAX_MINUTES, &mut steps), Some(vec![(mon, 240), (d("2026-01-06"), 120)]));
        // Over the weekend: Friday afternoon and Monday.
        let fri = Moment { date: d("2026-01-09"), minute: 13 * 60 };
        assert_eq!(walk(&cal, fri, None, 600, &mut steps), Some(vec![(d("2026-01-09"), 240), (d("2026-01-12"), 360)]));
        let mut none = 1;
        assert_eq!(walk(&cal, fri, None, 600, &mut none), None, "out of steps");
    }

    proptest::proptest! {
        /// Plans whose work resources have calendars of their own, Max Units and assignments on
        /// overlapping tasks: never a panic, each assignment's days add up to its work, a
        /// resource's days are its assignments' together, and a day is over exactly when its work
        /// is more than Max Units × that day's working time.
        #[test]
        fn usage_adds_up_and_flags_only_days_over_max_units(
            durations in proptest::collection::vec(0i64..3000, 1..8),
            preds in proptest::collection::vec((0usize..8, 0u32..9), 0..6),
            leave in proptest::collection::vec((0usize..3, 0i64..30), 0..8),
            mornings in proptest::collection::vec((0usize..3, 0usize..7), 0..6),
            max in proptest::collection::vec(0u32..40_000, 3),
            assigned in proptest::collection::vec((0usize..8, 0usize..3, 1u32..30_000), 0..12),
        ) {
            let mut p = Project::new("t", d("2026-01-05"));
            let ids: Vec<TaskId> = durations.iter().enumerate().map(|(i, m)| p.add_task(format!("T{i}"), *m).unwrap()).collect();
            for (succ, pred) in preds {
                if let Some(&id) = ids.get(succ) {
                    let _ = p.set_preds(id, vec![crate::Link { pred: TaskId(pred), kind: crate::LinkKind::FS, lag: 0, lag_unit: crate::DurationUnit::Days }]);
                }
            }
            let people: Vec<ResourceId> = ["Ann", "Bob", "Cat"].iter().map(|n| p.add_resource(Some(n), ResourceType::Work, None).unwrap()).collect();
            for (r, m) in people.iter().zip(&max) {
                p.resource_mut(*r).unwrap().max_units = *m;
            }
            for (r, day) in leave {
                let _ = p.set_resource_exception(people[r], d("2026-01-05").add_days(day).unwrap(), vec![]);
            }
            for (r, weekday) in mornings {
                let _ = p.set_resource_weekday_times(people[r], weekday, Some(vec![crate::parse_working_time("8:00-12:00").unwrap()]));
            }
            let steel = p.add_resource(Some("Steel"), ResourceType::Material, None).unwrap();
            for (row, r, units) in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, people[r], Some(Units::Work(units)));
                    let _ = p.assign(id, steel, None);
                }
            }
            let Ok(s) = crate::schedule(&p) else { return Ok(()) };
            let u = usage(&p, &s).unwrap();
            proptest::prop_assert!(u.resource(steel).is_none());
            for r in &u.resources {
                let mut sum = BTreeMap::new();
                for (task, days) in &r.assignments {
                    let a = p.assignments_of(*task).find(|a| a.resource == r.id).unwrap();
                    let total: i64 = days.values().sum();
                    proptest::prop_assert!(total == a.work, "{:?} on {:?}: {} of {}", r.id, task, total, a.work);
                    for (day, w) in days {
                        *sum.entry(*day).or_insert(0i64) += w;
                    }
                }
                proptest::prop_assert_eq!(&sum, &r.days);
                let cal = p.resource_calendar(r.id).unwrap();
                let max_units = p.resource(r.id).unwrap().max_units;
                for (day, w) in &r.days {
                    let over = i128::from(*w) * i128::from(FULL_TIME) > i128::from(max_units) * i128::from(cal.minutes_on(*day));
                    proptest::prop_assert_eq!(over, r.over.contains(day));
                }
            }
        }
    }
}
