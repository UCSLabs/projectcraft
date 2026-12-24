//! Work typed day by day, as in Microsoft Project's Task Usage: an assignment can have so much on
//! one day and so much on the next, and none on a day in the middle, which splits that resource's
//! work and no one else's. Microsoft Project calls its contour Contoured.
//!
//! What is kept is a **shape**: stretches of working time with their work. It is stretched to
//! whatever the assignment's duration and work are, so an edit of either keeps it in proportion,
//! as Microsoft Project keeps an edited contour. The units stay what they were; the shape has an
//! average of them, as the other contours do.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::resource_calendar::{Counted, count_to, moment_at};
use crate::usage::Spreader;
use crate::{Assignment, Contour, Date, FULL_TIME, MAX_MINUTES, MAX_WORK, ModelError, Moment, Project, ResourceId, Schedule, TaskId, Units};

/// The most stretches kept of one assignment: over ten years of days.
pub const MAX_STRETCHES: usize = 4_000;
/// The most work a day takes: every hour of it, at the most units.
const MAX_DAY_WORK: i64 = 1_440 * (crate::MAX_UNITS / FULL_TIME) as i64;

/// How an assignment's work goes over its time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    /// Working minutes, and the work in them. The first and last have some.
    parts: Vec<(i64, i64)>,
    /// The average percentage of the assignment's units, as [`Contour::average`].
    average: i64,
}

fn total(parts: &[(i64, i64)]) -> (i64, i64) {
    parts.iter().fold((0, 0), |(l, w), (len, work)| (l.saturating_add(*len), w.saturating_add(*work)))
}

impl Shape {
    /// `None` for one that isn't sound: see [`Shape::is_sound`].
    pub fn new(parts: Vec<(i64, i64)>, units: u32) -> Option<Shape> {
        let (length, work) = total(&parts);
        let average = i128::from(work) * i128::from(FULL_TIME) * 100 / (i128::from(units) * i128::from(length)).max(1);
        Some(Shape { parts, average: i64::try_from(average).unwrap_or(i64::MAX).max(1) }).filter(Shape::is_sound)
    }

    /// Within what the arithmetic holds: for a loaded file.
    pub(crate) fn is_sound(&self) -> bool {
        let (length, work) = total(&self.parts);
        let ends = [self.parts.first(), self.parts.last()];
        self.parts.len() <= MAX_STRETCHES
            && ends.iter().all(|p| p.is_some_and(|(_, w)| *w > 0))
            && self.parts.iter().all(|(l, w)| (1..=MAX_MINUTES).contains(l) && (0..=MAX_WORK).contains(w))
            && length <= MAX_MINUTES
            && work <= MAX_WORK
            && (1..=100_000_000).contains(&self.average)
    }

    /// Its stretches: working minutes, and the work in them.
    pub fn parts(&self) -> &[(i64, i64)] {
        &self.parts
    }

    pub(crate) fn average(&self) -> i64 {
        self.average
    }

    /// Its working minutes, before it is stretched.
    pub fn minutes(&self) -> i64 {
        total(&self.parts).0
    }

    /// Where each stretch ends.
    fn ends(&self) -> impl Iterator<Item = i128> {
        self.parts.iter().scan(0i128, |end, (length, _)| {
            *end += i128::from(*length);
            Some(*end)
        })
    }

    /// The work done of `work` after `at` of `all` minutes. Rounded down.
    pub(crate) fn work_by(&self, work: i64, at: i128, all: i128) -> i64 {
        self.work_after(work, std::iter::once(at), all).first().copied().unwrap_or(0)
    }

    /// The work done of `work` after each of `ends`, in order, out of `all` minutes. Rounded down.
    fn work_after(&self, work: i64, ends: impl Iterator<Item = i128>, all: i128) -> Vec<i64> {
        let (length, whole) = total(&self.parts);
        let (length, whole, all) = (i128::from(length.max(1)), i128::from(whole.max(1)), all.max(1));
        let mut parts = self.parts.iter().map(|(l, w)| (i128::from(*l), i128::from(*w)));
        let (mut now, mut before, mut done) = (parts.next(), 0i128, 0i128);
        ends.map(|end| {
            // Where that is in the shape, in `all`ths of a minute.
            let at = end.clamp(0, all) * length;
            while let Some((l, w)) = now.filter(|(l, _)| (before + l) * all <= at) {
                (before, done, now) = (before + l, done + w, parts.next());
            }
            // Whole stretches and the part of the next, as one fraction.
            let (n, d) = now.map_or((done, 1), |(l, w)| (done * l * all + w * (at - before * all), l * all));
            i64::try_from(i128::from(work.max(0)) * n / (d * whole)).unwrap_or(i64::MAX)
        })
        .collect()
    }
}

impl Assignment {
    /// The average percentage of its units its work is done at, by its shape or its contour.
    pub fn average(&self) -> i64 {
        self.shape.as_ref().map_or_else(|| self.contour.average(), Shape::average)
    }

    /// Whether its work goes evenly over its time.
    pub fn is_even(&self) -> bool {
        self.shape.is_none() && self.contour.is_flat()
    }

    /// Its contour's name, as shown.
    pub fn contour_name(&self) -> &'static str {
        if self.shape.is_some() { "Contoured" } else { self.contour.name() }
    }

    /// Spreads its work evenly again, over the time it takes at its units.
    pub fn even_out(&mut self) {
        if self.shape.take().is_some()
            && let Units::Work(u) = self.units
            && u > 0
        {
            let length = crate::div_half_even(i128::from(self.regular_work()) * i128::from(FULL_TIME), i128::from(u));
            self.duration = i64::try_from(length).unwrap_or(MAX_MINUTES).clamp(0, MAX_MINUTES);
        }
    }

    /// Its shape as stretched to its duration and work now: the same days, in whole minutes.
    pub fn settle_shape(&mut self) {
        if matches!(self.units, Units::Work(_)) {
            self.shape = self.settled();
        }
    }

    fn settled(&self) -> Option<Shape> {
        let (Some(shape), Units::Work(units)) = (&self.shape, self.units) else { return None };
        let ends: Vec<i128> = shape.ends().collect();
        let all = ends.last().copied().unwrap_or(1).max(1);
        let mut parts: Vec<(i64, i64)> = Vec::with_capacity(ends.len());
        let (mut begun, mut given) = (0i64, 0i64);
        for (end, upto) in ends.iter().zip(shape.work_after(self.work, ends.iter().copied(), all)) {
            let end = i64::try_from(end * i128::from(self.duration) / all).unwrap_or(begun);
            // One squeezed to nothing leaves its work to the next.
            if end <= begun {
                continue;
            }
            match parts.last_mut().filter(|p| p.1 == 0 && upto <= given) {
                Some(gap) => gap.0 += end - begun,
                None => parts.push((end - begun, (upto - given).max(0))),
            }
            (begun, given) = (end, given.max(upto));
        }
        Shape::new(parts, units)
    }

    /// How long it works at which units, one after the other: a gap in days typed is at none. Without
    /// its overtime, which isn't in the working time.
    pub(crate) fn pieces(&self) -> Vec<(i64, i64)> {
        let Units::Work(units) = self.units else { return Vec::new() };
        if self.shape.is_none() {
            let mut begun = 0;
            let tenth = |(i, share): (i64, i64)| {
                let end = self.duration.saturating_mul(i) / 10;
                let length = end - std::mem::replace(&mut begun, end);
                (length, i64::from(units) * share / 100)
            };
            return (1..).zip(self.contour.shares()).map(tenth).filter(|(length, _)| *length > 0).collect();
        }
        let part = |(length, work): &(i64, i64)| {
            let regular = i128::from(*work) * i128::from(FULL_TIME) * i128::from(self.regular_work());
            let all = i128::from((*length).max(1)) * i128::from(self.work.max(1));
            (*length, i64::try_from(regular / all).unwrap_or(i64::MAX))
        };
        self.settled().map_or_else(|| vec![(self.duration, i64::from(units))], |s| s.parts.iter().map(part).collect())
    }

    /// Its work on each of these days, which have so many minutes for it. By its shape in whole
    /// minutes, as a file has it: a fraction of one over midnight could cost another day's rate.
    pub(crate) fn spread(&self, minutes: &[(Date, i64)]) -> BTreeMap<Date, i64> {
        let Some(stretched) = &self.shape else { return crate::usage::spread(self.work, self.contour, minutes) };
        let settled = self.settled();
        let shape = settled.as_ref().unwrap_or(stretched);
        let all: i128 = minutes.iter().map(|(_, m)| i128::from(*m)).sum();
        let mut end = 0i128;
        let ends = minutes.iter().map(|(_, m)| {
            end += i128::from(*m);
            end
        });
        let mut out = BTreeMap::new();
        let mut given = 0;
        for ((d, _), upto) in minutes.iter().zip(shape.work_after(self.work, ends, all)) {
            if upto > given {
                *out.entry(*d).or_insert(0) += upto - given;
            }
            given = given.max(upto);
        }
        out
    }
}

impl Project {
    /// Types a work assignment's work on `day`: none splits it there, for that resource alone. A
    /// day after its end makes it longer. The rest of its work stays as it is, on its days.
    pub fn set_day_work(&mut self, s: &Schedule, task: TaskId, resource: ResourceId, day: Date, work: i64) -> Result<(), ModelError> {
        self.type_day(s, task, resource, day, work, false)
    }

    /// Types the work a resource did on `day`. What it leaves of the day's work is still to do,
    /// after the rest (<https://support.microsoft.com/en-us/project/remaining-work-fields>: the work
    /// less the actual work); more than was planned is more work. The days before are typed first.
    /// The others' work done stays as it is. The task is as far on as the last day worked if no one
    /// else is on it, as in Microsoft Project, however little was done by then.
    /// lean: with others, as all their work together, until how Project counts that is checked.
    pub fn set_day_actual_work(&mut self, s: &Schedule, task: TaskId, resource: ResourceId, day: Date, work: i64) -> Result<(), ModelError> {
        let amount = |r: ResourceId| s.assignment_amounts.get(&(task, r)).map_or(0, |a| a.actual_work);
        let done = amount(resource);
        let (mut before, mut was) = (0i64, 0i64);
        let held = self.with_waits(s);
        if let Some(a) = self.assignments.iter().find(|a| a.task == task && a.resource == resource)
            && let Some(minutes) = Spreader::new(held.as_ref(), s).minutes(a, self.resource(resource)?, None)?
        {
            let planned = a.spread(&minutes);
            before = planned.range(..day).fold(0, |sum, (_, w)| sum.saturating_add(*w));
            was = done.saturating_sub(before).clamp(0, planned.get(&day).copied().unwrap_or(0));
        }
        if before > done {
            return Err(ModelError::Invalid("type the days before it first: 0 for one with no work done".into()));
        }
        if work == was && work > 0 {
            return Ok(());
        }
        self.type_day(s, task, resource, day, work, true)?;
        let own = done.saturating_sub(was).saturating_add(work);
        let mut each: BTreeMap<ResourceId, i64> = BTreeMap::new();
        let (mut sum, mut all) = (0i64, 0i64);
        for a in self.assignments.iter().filter(|a| a.task == task && matches!(a.units, Units::Work(_))) {
            let w = if a.resource == resource { own } else { amount(a.resource) }.clamp(0, a.work.max(0));
            each.insert(a.resource, w);
            (sum, all) = (sum.saturating_add(w), all.saturating_add(a.work));
        }
        let duration = self.task(task)?.duration.max(0);
        let progress = if sum == 0 {
            if self.task(task)?.actual_start.is_none() {
                return Ok(());
            }
            crate::Progress { percent: Some(0), ..Default::default() }
        } else if sum >= all {
            crate::Progress { percent: Some(100), ..Default::default() }
        } else {
            let through = if each.len() == 1 { self.worked_through(task, resource, sum) } else { None };
            let share = through.unwrap_or_else(|| crate::div_half_even(i128::from(sum) * i128::from(duration), i128::from(all.max(1))));
            let share = i64::try_from(share).unwrap_or(duration).min(duration.saturating_sub(1)).max(1);
            crate::Progress { actual_duration: Some(share), ..Default::default() }
        };
        self.set_progress(task, &progress)?;
        // On its own, it is as far as the task: nothing to say.
        let alone = each.len() == 1 && {
            let t = self.task(task)?;
            self.assignments.iter().any(|a| a.task == task && a.resource == resource && crate::tracking::work_gone(a, t) == own)
        };
        if sum > 0 && sum < all && !alone {
            for a in self.assignments.iter_mut().filter(|a| a.task == task) {
                a.actual_work = each.get(&a.resource).copied();
            }
        }
        Ok(())
    }

    /// The working minutes of the task when the assignment's first `done` minutes of work are, if it
    /// has days typed.
    fn worked_through(&self, task: TaskId, resource: ResourceId, done: i64) -> Option<i128> {
        let a = self.assignments.iter().find(|a| a.task == task && a.resource == resource)?;
        let shape = a.shape.as_ref()?;
        let (length, work) = total(&shape.parts);
        let (mut at, mut so_far) = (0i128, 0i128);
        // In the shape's own work, which is stretched to the assignment's.
        let goal = i128::from(done) * i128::from(work);
        for &(l, w) in &shape.parts {
            let (l, w) = (i128::from(l), i128::from(w) * i128::from(a.work));
            if so_far + w >= goal {
                at += if w > 0 { l * (goal - so_far) / w } else { 0 };
                break;
            }
            (at, so_far) = (at + l, so_far + w);
        }
        Some(i128::from(a.offset()) + at * i128::from(a.duration) / i128::from(length.max(1)))
    }

    /// [`Self::set_day_work`], or with `did` [`Self::set_day_actual_work`]'s days.
    fn type_day(&mut self, s: &Schedule, task: TaskId, resource: ResourceId, day: Date, work: i64, did: bool) -> Result<(), ModelError> {
        let refuse = |why: &str| Err(ModelError::Invalid(why.into()));
        if !(0..=MAX_DAY_WORK).contains(&work) {
            return Err(ModelError::Invalid(format!("a day holds 0 to {} hours", MAX_DAY_WORK / 60)));
        }
        let t = self.task(task)?;
        if self.is_summary(task) {
            return refuse("a summary task's days are its subtasks'");
        }
        if t.is_complete() {
            return refuse("the task is complete");
        }
        let (t_splits, started) = (!t.splits.is_empty(), t.actual_start.is_some());
        let r = self.resource(resource)?;
        let at = self.assignments.iter().position(|a| a.task == task && a.resource == resource);
        let Some(a) = at.and_then(|i| self.assignments.get(i)) else { return refuse("the resource isn't assigned to the task") };
        let Units::Work(units) = a.units else { return refuse("only a work resource's work is typed by day") };
        if units == 0 {
            return refuse("an assignment at 0% can't do work; give it units first");
        }
        // As it is now, and the working time from its start to the end of that day or of its work.
        let held = self.with_waits(s);
        let mut spreader = Spreader::new(held.as_ref(), s);
        let Some(now) = spreader.minutes(a, r, None)? else { return refuse("the task has no dates") };
        let mut worked = a.spread(&now);
        let (Some((first, _)), Some((last, last_minutes))) = (now.first().copied(), now.last().copied()) else {
            return refuse("the task has no duration: give it one first");
        };
        if day < first {
            return Err(ModelError::Invalid(format!("the work starts on {first}: start the task earlier, or change the assignment's delay")));
        }
        let Some(room) = spreader.minutes(a, r, Some(day.max(last)))? else { return refuse("the task has no dates") };
        if !room.iter().any(|(d, _)| *d == day) {
            let why = if t_splits { "it has no working time that day, or the task is split then" } else { "it has no working time that day" };
            return refuse(why);
        }
        let done = s.assignment_amounts.get(&(task, resource)).map_or(0, |a| a.actual_work);
        if !did && done > 0 && worked.range(..day).map(|(_, w)| *w).sum::<i64>() < done {
            return refuse("that work is done: change % complete instead");
        }
        let planned = worked.insert(day, work).unwrap_or(0);
        if planned == work {
            return Ok(());
        }
        // Not done that day, and still to do.
        let left = if did { planned.saturating_sub(work).max(0) } else { 0 };
        let has = |d: &Date| worked.get(d).is_some_and(|w| *w > 0);
        let to = room.iter().rposition(|(d, _)| has(d) || (left > 0 && *d == day));
        // With none of it done yet and the first day empty, what is left starts the day after.
        let from = room.iter().position(|(d, _)| has(d)).or(to.filter(|_| left > 0).map(|to| to.saturating_add(1)));
        let (Some(from), Some(to)) = (from, to) else {
            return refuse("that leaves no work: remove the resource from the task instead");
        };
        // Nothing on its first days: it starts later.
        let wait = room.iter().take(from).fold(0i64, |sum, (_, m)| sum.saturating_add(*m));
        if wait > 0 && started && !did {
            return refuse("the task has started: split it instead");
        }
        let mut parts: Vec<(i64, i64)> = room
            .iter()
            .enumerate()
            .take(to.saturating_add(1))
            .skip(from)
            .map(|(i, (d, m))| {
                let w = worked.get(d).copied().unwrap_or(0);
                let length = match i == to {
                    // The last day ends when its work does.
                    true if *d == last && *d != day => last_minutes,
                    // What is left of it is for the next day.
                    true if left > 0 && *d == day => *m,
                    true => (i128::from(w) * i128::from(FULL_TIME) / i128::from(units)).try_into().unwrap_or(*m).clamp(1, *m),
                    false => *m,
                };
                (length, w)
            })
            .collect();
        if left > 0 {
            let length = (i128::from(left) * i128::from(FULL_TIME) / i128::from(units)).max(1);
            parts.push((i64::try_from(length).unwrap_or(crate::MAX_MINUTES), left));
        }
        let even = parts.iter().all(|(l, w)| i128::from(*w) * i128::from(FULL_TIME) == i128::from(*l) * i128::from(units));
        let (length, all) = total(&parts);
        let shape =
            Shape::new(parts, units).ok_or_else(|| ModelError::Invalid("that is more days, or more work, than an assignment holds".into()))?;
        let delay = crate::check_minutes(a.delay.saturating_add(wait))?;
        crate::check_minutes(delay.saturating_add(a.leveling_delay.max(0)).saturating_add(length))?;
        if let Some(a) = at.and_then(|i| self.assignments.get_mut(i)) {
            (a.work, a.duration, a.delay, a.contour) = (all, length, delay, Contour::Flat);
            a.limit_overtime();
            a.shape = (!even || a.overtime > 0).then_some(shape);
            a.settle_shape();
        }
        // The task lasts as long as its longest, and one at 0% as long as it.
        let mut crew = self.crew(task)?;
        crew.settle();
        self.put_crew(crew);
        self.normalize_splits();
        Ok(())
    }

    /// When a shaped assignment's stretches with work in them are, with their work.
    pub fn shape_periods(&self, s: &Schedule, a: &Assignment) -> Option<Vec<(Moment, Moment, i64)>> {
        let mut a = a.clone();
        a.settle_shape();
        let shape = a.shape.as_ref()?;
        let t = self.task(a.task).ok()?;
        let time = self.working_time_for(t, self.resource(a.resource).ok());
        let cal = Counted::new(&time);
        let own = s.assignments.get(&(a.task, a.resource)).map(|x| x.0);
        let start = own.or_else(|| s.tasks.get(&a.task).map(|d| d.start_at))?;
        let mut from = count_to(&cal, start.date, start).saturating_add(if own.is_some() { 0 } else { a.offset() });
        let mut out = Vec::new();
        for (length, work) in &shape.parts {
            let to = from.saturating_add(*length);
            if *work > 0 {
                out.push((moment_at(&cal, start.date, from, true)?, moment_at(&cal, start.date, to, false)?, *work));
            }
            from = to;
        }
        Some(out)
    }

    /// The working minutes a resource has for a task from one moment to another.
    pub fn minutes_for(&self, t: &crate::Task, resource: &crate::Resource, from: Moment, to: Moment) -> i64 {
        let time = self.working_time_for(t, Some(resource));
        let cal = Counted::new(&time);
        count_to(&cal, from.date, to) - count_to(&cal, from.date, from)
    }

    /// The shape of work done in these periods on a task by a resource at `units`. `None` when
    /// they aren't in order, or hold too much.
    pub fn shape_of(&self, task: TaskId, resource: ResourceId, units: u32, periods: &mut [(Moment, Moment, i64)]) -> Option<Shape> {
        let t = self.task(task).ok()?;
        let time = self.working_time_for(t, self.resource(resource).ok());
        let cal = Counted::new(&time);
        periods.sort_unstable();
        let first = periods.first()?.0;
        let mut parts = Vec::new();
        let mut end = count_to(&cal, first.date, first);
        for (a, b, work) in periods {
            let (from, to) = (count_to(&cal, first.date, *a), count_to(&cal, first.date, *b));
            if from < end || to <= from {
                return None;
            }
            if from > end {
                parts.push((from - end, 0));
            }
            parts.push((to - from, *work));
            end = to;
        }
        Shape::new(parts, units)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, ResourceType, schedule};

    fn day(n: u32) -> Date {
        format!("2026-01-{n:02}").parse().unwrap()
    }

    /// Monday 5 January: Dig, 4 days, Ann and Bob full time.
    fn plan() -> (Project, TaskId, [ResourceId; 2]) {
        let mut p = Project::new("t", day(5));
        let id = p.add_task("Dig", 4 * 480).unwrap();
        let who = ["Ann", "Bob"].map(|n| p.add_resource(Some(n), ResourceType::Work, None).unwrap());
        who.iter().for_each(|r| p.assign(id, *r, None).unwrap());
        (p, id, who)
    }

    fn put(p: &mut Project, id: TaskId, r: ResourceId, n: u32, hours: i64) -> Result<(), ModelError> {
        let s = schedule(p).unwrap();
        p.set_day_work(&s, id, r, day(n), hours * 60)
    }

    fn hours(p: &Project, id: TaskId, r: ResourceId) -> Vec<(u32, i64)> {
        let s = schedule(p).unwrap();
        let u = p.usage(&s).unwrap();
        let days = u.resource(r).unwrap().assignments.iter().find(|(t, _)| *t == id).unwrap().1.clone();
        days.into_iter().map(|(d, w)| (d.ymd().2, w / 60)).collect()
    }

    #[test]
    fn a_day_typed_is_that_day_s_and_the_rest_stay() {
        let (mut p, id, [ann, bob]) = plan();
        put(&mut p, id, ann, 6, 3).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (6, 3), (7, 8), (8, 8)]);
        assert_eq!(p.assignments[0].work, 27 * 60);
        assert_eq!(p.assignments[0].units, Units::Work(FULL_TIME));
        // None on Tuesday splits Ann's work there; Bob's goes on.
        put(&mut p, id, ann, 6, 0).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (7, 8), (8, 8)]);
        assert_eq!(hours(&p, id, bob), [(5, 8), (6, 8), (7, 8), (8, 8)]);
        // Past the end, over a weekend: the task is longer; more than its units is allowed.
        put(&mut p, id, ann, 12, 10).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (7, 8), (8, 8), (12, 10)]);
        assert_eq!((p.task(id).unwrap().duration, schedule(&p).unwrap().finish), (6 * 480, day(12)));
        assert_eq!(p.usage(&schedule(&p).unwrap()).unwrap().resource(ann).unwrap().over.iter().copied().collect::<Vec<_>>(), [day(12)]);
        // None on the last day ends it sooner, and on the first starts it later.
        put(&mut p, id, ann, 12, 0).unwrap();
        put(&mut p, id, ann, 5, 0).unwrap();
        assert_eq!(hours(&p, id, ann), [(7, 8), (8, 8)]);
        assert_eq!((p.assignments[0].delay, p.assignments[0].shape.is_none()), (960, true), "even again");
        for (n, h) in [(6, 4), (10, 4), (5, -1), (5, 9_999)] {
            let before = p.clone();
            assert!(n == 6 && h == 4 || put(&mut p, id, ann, n, h).is_err() && p == before, "{n} {h}");
        }
    }

    /// Twice the work takes twice as long in the same proportions; an even contour drops the shape.
    #[test]
    fn a_shape_stretches_with_its_work() {
        let (mut p, id, [ann, bob]) = plan();
        p.unassign(id, bob).unwrap();
        put(&mut p, id, ann, 6, 0).unwrap();
        p.set_assignment_work(id, ann, 48 * 60).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (6, 8), (9, 8), (12, 8), (13, 8), (14, 8)]);
        assert_eq!(p.assignments[0].duration, 8 * 480);
        p.set_duration(id, 4 * 480, DurationUnit::Days).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (7, 8), (8, 8)]);
        p.set_contour(id, ann, Contour::Flat).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (6, 8), (7, 8)]);
    }

    #[test]
    fn done_work_isn_t_typed_over() {
        let (mut p, id, [ann, _]) = plan();
        p.set_progress(id, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        assert!(put(&mut p, id, ann, 6, 2).is_err());
        put(&mut p, id, ann, 7, 2).unwrap();
        assert_eq!(hours(&p, id, ann), [(5, 8), (6, 8), (7, 2), (8, 8)]);
    }

    fn did(p: &mut Project, id: TaskId, r: ResourceId, n: u32, hours: i64) -> Result<(), ModelError> {
        let s = schedule(p).unwrap();
        p.set_day_actual_work(&s, id, r, day(n), hours * 60)
    }

    /// Hours done, by day, and all the hours.
    fn done(p: &Project, id: TaskId, r: ResourceId) -> (Vec<(u32, i64)>, Vec<(u32, i64)>) {
        let s = schedule(p).unwrap();
        let days = crate::day_amounts(p, &s).unwrap().assignments.get(&(id, r)).map(|d| d.actual_work.clone()).unwrap_or_default();
        (days.into_iter().map(|(d, w)| (d.ymd().2, w / 60)).collect(), hours(p, id, r))
    }

    #[test]
    fn work_done_is_typed_by_day() {
        let (mut p, id, [ann, bob]) = plan();
        p.unassign(id, bob).unwrap();
        assert!(did(&mut p, id, ann, 6, 8).is_err(), "Monday first");
        // 6 hours of Monday's 8: the 2 left come after Thursday.
        did(&mut p, id, ann, 5, 6).unwrap();
        assert_eq!(done(&p, id, ann), (vec![(5, 6)], vec![(5, 6), (6, 8), (7, 8), (8, 8), (9, 2)]));
        assert_eq!(p.task(id).unwrap().actual_start.map(|m| m.date), Some(day(5)));
        // None on Tuesday, more than planned on Wednesday.
        did(&mut p, id, ann, 6, 0).unwrap();
        did(&mut p, id, ann, 7, 10).unwrap();
        assert_eq!(done(&p, id, ann), (vec![(5, 6), (7, 10)], vec![(5, 6), (7, 10), (8, 8), (9, 8), (12, 2)]));
        // Monday put right: two more hours done, and the rest as it was.
        did(&mut p, id, ann, 5, 8).unwrap();
        assert_eq!(done(&p, id, ann).0, [(5, 8), (7, 10)]);
        for (n, h) in [(8, 8), (9, 8), (12, 2)] {
            did(&mut p, id, ann, n, h).unwrap();
        }
        assert!(p.task(id).unwrap().is_complete());
        // The first day with none starts it later, and none of the only day done isn't started.
        let (mut p, id, [ann, bob]) = plan();
        p.unassign(id, bob).unwrap();
        did(&mut p, id, ann, 5, 0).unwrap();
        assert_eq!(done(&p, id, ann), (vec![], vec![(6, 8), (7, 8), (8, 8), (9, 8)]));
        did(&mut p, id, ann, 6, 4).unwrap();
        assert_eq!(done(&p, id, ann).0, [(6, 4)]);
    }

    /// As Microsoft Project counts it: 3 and 1 hours done of 8 a day are two days gone of what is now
    /// six, 33% complete, with 20% of the work done.
    #[test]
    fn work_done_takes_the_days_it_took() {
        let mut p = half_time();
        let (id, tom) = (p.tasks[0].id, p.resources[0].id);
        did(&mut p, id, tom, 5, 3).unwrap();
        did(&mut p, id, tom, 6, 1).unwrap();
        let t = p.task(id).unwrap();
        assert_eq!((t.duration, t.actual_duration, t.percent_complete()), (6 * 480, 2 * 480, 33));
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&id].amounts.work, s.tasks[&id].amounts.actual_work), (1_200, 240));
        assert_eq!(done(&p, id, tom).1, [(5, 3), (6, 1), (7, 4), (8, 4), (9, 4), (12, 4)]);
    }

    /// Five days at half time.
    fn half_time() -> Project {
        let mut p = Project::new("Fit-out", day(5));
        let id = p.add_task("Cabling", 5 * 480).unwrap();
        let tom = p.add_resource(Some("Tom"), crate::ResourceType::Work, None).unwrap();
        p.assign(id, tom, Some(Units::Work(5_000))).unwrap();
        p
    }

    /// Two on a task, each with their own hours: Bob's stay as Ann's are typed.
    #[test]
    fn each_has_work_done_of_their_own() {
        let (mut p, id, [ann, bob]) = plan();
        did(&mut p, id, ann, 5, 8).unwrap();
        did(&mut p, id, ann, 6, 8).unwrap();
        assert_eq!((done(&p, id, ann).0, done(&p, id, bob).0), (vec![(5, 8), (6, 8)], vec![]));
        // 16 of 64 hours.
        assert_eq!(p.task(id).unwrap().percent_complete(), 25);
        // Bob did nothing on Monday: he starts on Tuesday, and Friday is his last day.
        did(&mut p, id, bob, 5, 0).unwrap();
        did(&mut p, id, bob, 6, 4).unwrap();
        assert_eq!(done(&p, id, bob), (vec![(6, 4)], vec![(6, 4), (7, 8), (8, 8), (9, 8), (12, 4)]));
        assert_eq!(done(&p, id, ann).0, [(5, 8), (6, 8)]);
        // The task's own % is both's again.
        p.set_progress(id, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        assert!(p.assignments.iter().all(|a| a.actual_work.is_none()));
        // Both all done: complete.
        let (mut p, id, both) = plan();
        for r in both {
            for n in 5..9 {
                assert!(!p.task(id).unwrap().is_complete());
                did(&mut p, id, r, n, 8).unwrap();
            }
        }
        assert!(p.task(id).unwrap().is_complete() && p.assignments.iter().all(|a| a.actual_work.is_none()));
    }

    proptest::proptest! {
        /// Work done typed day after day is what was typed, and none is lost.
        #[test]
        fn typed_days_hold_the_work_done(typed in proptest::collection::vec(0i64..900, 1..6)) {
            let (mut p, id, [ann, bob]) = plan();
            p.unassign(id, bob).unwrap();
            let mut want = BTreeMap::new();
            for (n, w) in [5, 6, 7, 8, 9].into_iter().zip(typed) {
                if p.task(id).unwrap().is_complete() {
                    break;
                }
                let s = schedule(&p).unwrap();
                p.set_day_actual_work(&s, id, ann, day(n), w).unwrap();
                want.insert(day(n), w);
                want.retain(|_, w| *w > 0);
                let s = schedule(&p).unwrap();
                let now = crate::day_amounts(&p, &s).unwrap().assignments.get(&(id, ann)).map(|d| d.actual_work.clone()).unwrap_or_default();
                let near = now.len() == want.len() && now.iter().zip(&want).all(|((d, a), (e, b))| d == e && a == b);
                proptest::prop_assert!(near, "{:?} {:?}", now, want);
                proptest::prop_assert!(p.assignments[0].work >= 4 * 480);
                let t = p.task(id).unwrap();
                proptest::prop_assert!(t.is_complete() == (t.actual_duration >= t.duration), "{} of {}", t.actual_duration, t.duration);
            }
        }

        /// Whatever is typed, in any order, the days hold it and add up to the work.
        #[test]
        fn typed_days_hold_what_was_typed(edits in proptest::collection::vec((5u32..31, 0i64..1_440), 1..12), units in 1u32..200) {
            let (mut p, id, [ann, _]) = plan();
            p.set_assignment_units(id, ann, Units::Work(units * 100)).unwrap();
            for (n, w) in edits {
                let s = schedule(&p).unwrap();
                let before = p.usage(&s).unwrap().resource(ann).unwrap().days.clone();
                if p.set_day_work(&s, id, ann, day(n), w).is_ok() {
                    let now = p.usage(&schedule(&p).unwrap()).unwrap().resource(ann).unwrap().days.clone();
                    let mut want = before;
                    want.insert(day(n), w);
                    want.retain(|_, w| *w > 0);
                    proptest::prop_assert_eq!(&now, &want);
                    proptest::prop_assert_eq!(now.values().sum::<i64>(), p.assignments[0].work);
                }
            }
        }
    }
}
