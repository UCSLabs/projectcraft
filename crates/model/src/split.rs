//! Split tasks: work stops part way and resumes later, as Microsoft Project's Split Task. A split
//! is held by how much of the work comes before it and how long it lasts, both in the working
//! time the task is scheduled in, so it moves with the task and keeps its length.

use serde::{Deserialize, Serialize};

use crate::resource_calendar::{Counted, count_to};
use crate::{MAX_MINUTES, ModelError, Moment, Project, Task, TaskId, schedule};

/// The most splits one task holds.
pub const MAX_SPLITS: usize = 100;

/// A stop in a task's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Split {
    /// Minutes of the task's duration done before it stops. 0 only in a break worked out for a task
    /// that has started with nothing done ([`crate::Schedule::waits`]), never in one that is kept.
    pub after: i64,
    /// Minutes of working time until it resumes.
    pub gap: i64,
    /// How much of the gap levelling made: Clear Leveling takes it away again.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub leveling: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

impl Split {
    pub fn new(after: i64, gap: i64) -> Split {
        Split { after, gap, leveling: 0 }
    }
}

impl Task {
    /// The splits inside the first `worked` minutes: one at the end or past it stops nothing.
    fn splits_within(&self, worked: i64) -> impl Iterator<Item = &Split> {
        self.splits.iter().filter(move |s| s.after >= 0 && s.after < worked && s.gap > 0)
    }

    /// `worked` minutes from the start with the splits among them.
    pub(crate) fn with_splits(&self, worked: i64) -> i64 {
        self.splits_within(worked).fold(worked, |n, s| n.saturating_add(s.gap)).min(MAX_MINUTES.max(worked))
    }

    /// Where the work goes on after `worked` minutes: past a split that comes just then.
    pub(crate) fn resumes_after(&self, worked: i64) -> i64 {
        if worked < 0 { 0 } else { self.with_splits(worked.saturating_add(1)).saturating_sub(1) }
    }

    /// Started and not finished, so that the rest (all of it, with nothing done yet) can wait: not
    /// typed by hand.
    pub(crate) fn can_wait(&self) -> bool {
        self.actual_start.is_some() && self.actual_duration < self.duration && self.actual_finish.is_none() && self.manual.is_none()
    }

    /// How long the split just after the work done lasts, 0 without one.
    pub(crate) fn rests_for(&self) -> i64 {
        self.splits.iter().find(|s| s.after == self.actual_duration).map_or(0, |s| s.gap)
    }

    /// Makes the split just after the work done last `gap`; 0 removes it.
    pub(crate) fn rest_after(&mut self, gap: i64) {
        let after = self.actual_duration;
        let leveling = self.splits.iter().find(|s| s.after == after).map_or(0, |s| s.leveling.min(gap));
        self.splits.retain(|s| s.after != after);
        if gap > 0 {
            self.splits.push(Split { after, gap, leveling });
            self.splits.sort_by_key(|s| s.after);
        }
    }

    /// The minutes worked in the first `span` from the start, splits left out.
    pub(crate) fn without_splits(&self, span: i64) -> i64 {
        let mut out = span;
        // Where each split starts, in the span.
        let mut before = 0i64;
        for s in &self.splits {
            let at = s.after.saturating_add(before);
            if s.after < 0 || at >= span {
                break;
            }
            out = out.saturating_sub(s.gap.min(span - at));
            before = before.saturating_add(s.gap);
        }
        out
    }

    /// The stretches it is worked in, as minutes from its start: one without splits.
    pub(crate) fn stretches(&self) -> Vec<(i64, i64)> {
        let mut out = Vec::new();
        let (mut from, mut done) = (0i64, 0i64);
        for s in self.splits_within(self.duration) {
            let to = from.saturating_add(s.after - done);
            out.push((from, to));
            (from, done) = (to.saturating_add(s.gap), s.after);
        }
        out.push((from, from.saturating_add(self.duration - done)));
        out
    }

    /// Splits in order, inside the duration, with lengths in range.
    pub fn check_splits(&self) -> Result<(), ModelError> {
        let ordered = self.splits.windows(2).all(|w| matches!(w, [a, b] if a.after < b.after));
        let ranged = self
            .splits
            .iter()
            .all(|s| s.after > 0 && s.after < self.duration && (1..=MAX_MINUTES).contains(&s.gap) && (0..=s.gap).contains(&s.leveling));
        if ordered && ranged && self.splits.len() <= MAX_SPLITS {
            return Ok(());
        }
        Err(ModelError::Invalid(format!("the splits of {} aren't in order inside its duration", self.name)))
    }
}

impl Project {
    /// This plan with the breaks `s`, its schedule, gives tasks in progress as their splits.
    pub fn with_waits(&self, s: &crate::Schedule) -> std::borrow::Cow<'_, Project> {
        let mut out = std::borrow::Cow::Borrowed(self);
        if !s.waits.is_empty() {
            for t in &mut out.to_mut().tasks {
                if let Some(w) = s.waits.get(&t.id) {
                    t.splits.clone_from(w);
                }
            }
        }
        out
    }

    /// The working time a task's breaks are counted in: its longest work assignment's (the first
    /// of equals), else its own.
    pub(crate) fn breaks_on(&self, t: &Task) -> std::borrow::Cow<'_, crate::Calendar> {
        let mut longest: Option<&crate::Assignment> = None;
        for a in self.assignments.iter().filter(|a| a.task == t.id && crate::schedule::works(a)) {
            if longest.is_none_or(|l| a.span() > l.span()) {
                longest = Some(a);
            }
        }
        self.working_time_for(t, longest.and_then(|a| self.resource(a.resource).ok()))
    }

    /// Before the work of task `id` is changed: the break a late predecessor gives it now is its
    /// own from here on, as what happened.
    pub(crate) fn keep_wait(&mut self, id: TaskId) -> Result<(), ModelError> {
        if self.task(id)?.can_wait()
            && let Some(mut w) = schedule(self)?.waits.remove(&id)
        {
            // Before any work there is nothing to keep apart: what is done is from the actual start.
            w.retain(|s| s.after > 0);
            self.task_mut(id)?.splits = w;
        }
        Ok(())
    }

    /// Stops a task's work at `stop` until `resume`. A stop where one already is makes it longer.
    pub fn split_task(&mut self, id: TaskId, stop: Moment, resume: Moment) -> Result<(), ModelError> {
        let bad = |why: &str| Err(ModelError::Invalid(why.into()));
        if self.is_summary(id) {
            return bad("a summary task can't be split: split its subtasks");
        }
        self.keep_wait(id)?;
        let start = schedule(self)?.tasks.get(&id).map(|d| d.start_at).ok_or(ModelError::NoTask(id))?;
        let t = self.task(id)?;
        let time = self.breaks_on(t);
        let cal = Counted::new(&time);
        let at = |m: Moment| count_to(&cal, self.start, m);
        let (span, gap) = (at(stop) - at(start), at(resume) - at(stop));
        let after = t.without_splits(span);
        if after <= 0 || after >= t.duration {
            return bad("the task isn't being worked on then: a split is between its start and its finish");
        }
        if after < t.actual_duration {
            return bad("the work before then is already done: split what remains");
        }
        if gap <= 0 {
            return bad("the task resumes at a later working time than it stops");
        }
        let mut splits = t.splits.clone();
        match splits.iter_mut().find(|s| s.after == after) {
            Some(s) => s.gap = s.gap.saturating_add(gap).min(MAX_MINUTES),
            None => splits.push(Split::new(after, gap.min(MAX_MINUTES))),
        }
        if splits.len() > MAX_SPLITS {
            return bad("a task holds at most 100 splits");
        }
        splits.sort_by_key(|s| s.after);
        self.task_mut(id)?.splits = splits;
        Ok(())
    }

    /// The splits a file's periods of work give a task: the working time between them, on the
    /// calendar `resource` works it on, beside those it has, for one who starts `lead` minutes of it
    /// after the task. The periods are put in order.
    pub fn splits_between(&self, id: TaskId, resource: Option<crate::ResourceId>, lead: i64, periods: &mut [(Moment, Moment)]) -> Vec<Split> {
        if periods.len() < 2 {
            return Vec::new();
        }
        let Ok(t) = self.task(id) else { return Vec::new() };
        periods.sort_unstable();
        let time = self.working_time_for(t, resource.and_then(|r| self.resource(r).ok()));
        let cal = Counted::new(&time);
        let mut out: Vec<Split> = Vec::new();
        let (mut worked, mut end): (i64, Option<i64>) = (lead, None);
        for (a, b) in periods {
            let (a, b) = (count_to(&cal, self.start, *a), count_to(&cal, self.start, *b));
            let gap = end.map_or(0, |e| a - e);
            let after = t.without_splits(worked);
            if gap > 0 && after > 0 && after < t.duration.saturating_add(lead) && out.len() < MAX_SPLITS {
                out.push(Split::new(after, gap.min(MAX_MINUTES)));
            }
            worked = worked.saturating_add((b - end.map_or(a, |e| e.max(a))).max(0));
            end = Some(end.map_or(b, |e| e.max(b)));
        }
        out
    }

    /// Works tasks without a break again.
    pub fn remove_splits(&mut self, ids: &[TaskId]) -> Result<(), ModelError> {
        ids.iter().try_for_each(|id| self.task_mut(*id).map(|t| t.splits.clear()))
    }

    /// Drops splits a shorter duration left at or past the end, and those of a task that has
    /// become a summary: its duration is its subtasks'.
    pub fn normalize_splits(&mut self) {
        if self.tasks.iter().all(|t| t.splits.is_empty()) {
            return;
        }
        let outline = crate::Outline::of(self);
        for (i, t) in self.tasks.iter_mut().enumerate().filter(|(_, t)| !t.splits.is_empty()) {
            let end = if outline.is_summary(i) { 0 } else { t.duration };
            t.splits.retain(|s| s.after > 0 && s.after < end && s.gap > 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, ResourceType, Units, parse_preds};

    fn at(day: &str, hour: u16) -> Moment {
        Moment { date: day.parse::<Date>().unwrap(), minute: hour * 60 }
    }

    /// Monday 5 January 2026: Wire 4d stops on Wednesday morning until Friday, so it works Monday,
    /// Tuesday, Friday and Monday; Test follows on Tuesday. Its work and cost don't change, and no
    /// work falls in the gap.
    #[test]
    fn a_split_moves_the_rest_and_adds_no_work() {
        let mut p = Project::new("Fit", "2026-01-05".parse().unwrap());
        let (a, b) = (p.add_task("Wire", 4 * 480).unwrap(), p.add_task("Test", 480).unwrap());
        let l = parse_preds("1", &p.options).unwrap();
        p.set_preds(b, l).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(a, ann, Some(Units::Work(10_000))).unwrap();
        let work = p.assignments[0].work;
        p.split_task(a, at("2026-01-07", 8), at("2026-01-09", 8)).unwrap();
        assert_eq!(p.task(a).unwrap().splits, [Split::new(960, 960)]);
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&a].finish_at, s.tasks[&b].start_at), (at("2026-01-12", 17), at("2026-01-13", 8)));
        assert_eq!(s.segments[&a], [(at("2026-01-05", 8), at("2026-01-06", 17)), (at("2026-01-09", 8), at("2026-01-12", 17))]);
        assert_eq!((s.tasks[&a].slack, p.assignments[0].work, p.task(a).unwrap().duration), (0, work, 4 * 480));
        // Pulled in to before, into and after the gap, and half done by the end of the first stretch.
        let to = |day: &str| p.duration_to(a, day.parse().unwrap(), &s);
        assert_eq!((to("2026-01-06"), to("2026-01-07"), to("2026-01-09"), to("2026-01-13")), (Ok(960), Ok(960), Ok(1440), Ok(5 * 480)));
        assert!(to("2026-01-02").is_err());
        assert_eq!((p.percent_at(a, at("2026-01-06", 17), &s), p.percent_at(a, at("2026-01-12", 17), &s)), (Ok(50), Ok(100)));
        let days: Vec<String> = p.usage(&s).unwrap().resources[0].days.keys().map(ToString::to_string).collect();
        assert_eq!(days, ["2026-01-05", "2026-01-06", "2026-01-09", "2026-01-12"]);

        // A second stop on Monday afternoon; then a shorter task keeps only the first.
        p.split_task(a, at("2026-01-12", 13), at("2026-01-13", 13)).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&a].finish_at, at("2026-01-13", 17));
        for (stop, resume) in [("2026-01-05", "2026-01-06"), ("2026-02-05", "2026-02-06"), ("2026-01-06", "2026-01-05")] {
            assert!(p.split_task(a, at(stop, 8), at(resume, 8)).is_err(), "{stop}");
        }
        p.set_duration(a, 3 * 480, crate::DurationUnit::Days).unwrap();
        p.normalize_splits();
        assert_eq!(p.task(a).unwrap().splits.len(), 1);
        p.remove_splits(&[a]).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&a].finish_at, at("2026-01-07", 17));
    }

    #[test]
    fn spans_and_work_convert_both_ways() {
        let mut p = Project::new("x", "2026-01-05".parse().unwrap());
        let a = p.add_task("A", 100).unwrap();
        let t = p.task_mut(a).unwrap();
        t.splits = vec![Split::new(30, 5), Split::new(60, 7)];
        assert_eq!(t.stretches(), [(0, 30), (35, 65), (72, 112)]);
        for worked in 0..=100 {
            assert_eq!(t.without_splits(t.with_splits(worked)), worked, "{worked}");
        }
        assert!(t.check_splits().is_ok());
        t.splits.reverse();
        assert!(t.check_splits().is_err());
    }
}
