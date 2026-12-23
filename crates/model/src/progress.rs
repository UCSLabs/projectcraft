//! Progress: % complete, actual start and finish, actual and remaining duration, as Microsoft
//! Project's tracking fields
//! (<https://support.microsoft.com/en-US/project/percent-complete-fields>,
//! <https://support.microsoft.com/en-us/project/actual-finish-fields>).
//!
//! Only the actual start, the actual finish and the actual duration are stored; % complete
//! (actual ÷ duration) and remaining duration (duration − actual) are worked out from them. An
//! actual finish makes a task complete. The scheduler reads the actual dates ([`crate::schedule`]);
//! nothing here writes a start or finish.
//!
//! [`Project::set_progress`] applies the fields of one entry in a fixed order, each on what the
//! one before left, so the result never depends on how the fields were listed:
//! 1. **Actual start**: as typed.
//! 2. **% complete**: the actual duration is that share of the duration (rounded to the minute).
//!    Above 0 sets the actual start to the scheduled start when there is none; 100 sets the
//!    actual finish to the scheduled finish; 0 clears all three. A task with no duration takes
//!    only 0 or 100.
//! 3. **Actual duration**: above 0 starts the task as % does; longer than the duration makes it
//!    the duration; equal to the duration completes the task.
//! 4. **Remaining duration**: the duration becomes actual + remaining; none left on a started
//!    task completes it.
//! 5. **Actual finish**: starts the task at its scheduled start if it has no actual start; the
//!    duration becomes the working time from the actual start to the actual finish on the
//!    calendar the task is scheduled on (its resources', else the project's), so the scheduled
//!    finish matches the actual finish; all of it done.
//!
//! So a typed actual start is never replaced by the scheduled one, an exact duration wins over a
//! %, and an actual finish wins over everything.

use crate::resource_calendar::count_to;
use crate::{DurationUnit, ModelError, Moment, Project, Task, TaskId, check_minutes};

/// The most days an actual date may lie from the project start, either way: a century. A date
/// further off is a typing slip (or a hostile script), refused.
pub const MAX_ACTUAL_DAYS: i64 = 36_525;

/// One progress entry ([`Project::set_progress`]): the fields given, the rest left as they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    /// % complete, 0 to 100.
    pub percent: Option<i64>,
    pub actual_start: Option<Moment>,
    pub actual_finish: Option<Moment>,
    /// Working minutes done.
    pub actual_duration: Option<i64>,
    /// Working minutes still to do.
    pub remaining_duration: Option<i64>,
}

impl Task {
    /// Complete: it has an actual finish.
    pub fn is_complete(&self) -> bool {
        self.actual_finish.is_some()
    }

    /// % complete, as Project shows it: actual ÷ duration as a whole number, rounded half up,
    /// but 100 only when complete and never 0 once work is done. A task with no duration is 0 or
    /// 100 (complete).
    pub fn percent_complete(&self) -> u8 {
        if self.is_complete() {
            return 100;
        }
        let (done, all) = (self.actual_duration.max(0), self.duration.max(0));
        if done == 0 || all == 0 {
            return 0;
        }
        let pc = (done.saturating_mul(200).saturating_add(all) / all.saturating_mul(2)).clamp(1, 99);
        u8::try_from(pc).unwrap_or(99)
    }

    /// Working minutes still to do: the duration less the actual duration; none once complete.
    pub fn remaining_duration(&self) -> i64 {
        if self.is_complete() { 0 } else { self.duration.max(0).saturating_sub(self.actual_duration.max(0)).max(0) }
    }
}

impl Project {
    /// Enters progress on a task (see the module for the rules and their order). Refused on a
    /// summary (its progress comes from its subtasks), for a % outside 0–100 (only 0 or 100 on a
    /// task with no duration), a negative or too long duration, an actual date more than
    /// [`MAX_ACTUAL_DAYS`] from the project start, or an actual finish before the actual start.
    /// An error leaves the caller to restore the project.
    pub fn set_progress(&mut self, id: TaskId, g: &Progress) -> Result<(), ModelError> {
        if self.is_summary(id) {
            return Err(ModelError::Invalid("a summary task's progress is calculated from its subtasks and can't be entered".into()));
        }
        self.task(id)?;
        if *g == Progress::default() {
            return Err(ModelError::Invalid(
                "give at least one of % complete, actual start, actual finish, actual duration or remaining duration".into(),
            ));
        }
        if let Some(pc) = g.percent.filter(|pc| !(0..=100).contains(pc)) {
            return Err(ModelError::Invalid(format!("% complete is 0 to 100, not {pc}")));
        }
        for d in g.actual_duration.iter().chain(&g.remaining_duration) {
            check_minutes(*d)?;
        }
        for m in g.actual_start.iter().chain(&g.actual_finish) {
            self.check_actual(*m)?;
        }
        if g.percent != Some(0) {
            self.keep_wait(id)?;
        }
        // The task's progress is every assignment's again.
        if g.percent.or(g.actual_duration).or(g.remaining_duration).is_some() || g.actual_finish.is_some() {
            self.assignments.iter_mut().filter(|a| a.task == id).for_each(|a| a.actual_work = None);
        }
        if let Some(s) = g.actual_start {
            let t = self.task_mut(id)?;
            if t.actual_finish.is_some_and(|f| f < s) && g.actual_finish.is_none() {
                return Err(ModelError::Invalid("the actual start is after the actual finish".into()));
            }
            t.actual_start = Some(s);
            // Complete already: the duration follows the new start (a new finish, if given, does that below).
            if let Some(f) = t.actual_finish.filter(|_| g.actual_finish.is_none()) {
                self.finish_at(id, f)?;
            }
        }
        if let Some(pc) = g.percent {
            let dur = self.task(id)?.duration.max(0);
            if dur == 0 && pc != 0 && pc != 100 {
                return Err(ModelError::Invalid("a milestone with no duration is 0% or 100% complete".into()));
            }
            match pc {
                0 => {
                    let t = self.task_mut(id)?;
                    (t.actual_start, t.actual_finish, t.actual_duration) = (None, None, 0);
                }
                100 => self.complete(id)?,
                _ => {
                    // Half up, to the minute: dur ≤ MAX_MINUTES, so no overflow.
                    let done = (dur * pc * 2 + 100) / 200;
                    self.start_if_needed(id)?;
                    let t = self.task_mut(id)?;
                    (t.actual_duration, t.actual_finish) = (done, None);
                }
            }
        }
        if let Some(done) = g.actual_duration {
            let t = self.task(id)?;
            let unit = t.duration_unit;
            if done > t.duration {
                self.set_duration(id, done, unit)?;
            }
            let dur = self.task(id)?.duration;
            if done == 0 {
                let t = self.task_mut(id)?;
                (t.actual_duration, t.actual_finish) = (0, None);
            } else if done == dur {
                self.complete(id)?;
            } else {
                self.start_if_needed(id)?;
                let t = self.task_mut(id)?;
                (t.actual_duration, t.actual_finish) = (done, None);
            }
        }
        if let Some(left) = g.remaining_duration {
            let t = self.task(id)?;
            let (done, unit, started) = (t.actual_duration, t.duration_unit, t.actual_start.is_some());
            let dur = check_minutes(done.saturating_add(left))?;
            self.task_mut(id)?.actual_finish = None;
            self.set_duration(id, dur, unit)?;
            if left == 0 && (started || done > 0) {
                self.complete(id)?;
            }
        }
        if let Some(f) = g.actual_finish {
            self.start_if_needed(id)?;
            self.finish_at(id, f)?;
        }
        self.settle_at_status(id, g.actual_start.is_some() || g.actual_finish.is_some())
    }

    /// Sets the Milestone mark (Microsoft's Milestone field:
    /// <https://support.microsoft.com/en-us/project/milestone-task-field>): `Some(true)` shows the
    /// task as a milestone whatever its duration, `Some(false)` as a task even with none, `None`
    /// a milestone when its duration is 0. Only how it is shown; kept as the duration changes.
    /// Refused on a summary: a task can't be both.
    pub fn set_milestone(&mut self, id: TaskId, mark: Option<bool>) -> Result<(), ModelError> {
        if self.is_summary(id) {
            return Err(ModelError::Invalid("a summary task can't be a milestone".into()));
        }
        self.task_mut(id)?.milestone = mark;
        Ok(())
    }

    /// Update Project: sets each of `tasks` (every task when `None`; a summary stands for its
    /// subtasks) to its progress as scheduled in `s`, this project's schedule, through the end of
    /// the status date. A task finishing by then is complete at its scheduled dates; one
    /// starting before then has the working time up to it done; one starting after it, a
    /// complete one and a summary are left alone, and progress already entered is never lowered.
    /// With `whole`, only complete tasks are set, none part done.
    /// Refused without a status date. Moves no task: actual dates are the scheduled ones.
    pub fn update_progress(&mut self, s: &crate::Schedule, tasks: Option<&[TaskId]>, whole: bool) -> Result<(), ModelError> {
        let status =
            self.status_date.ok_or_else(|| ModelError::Invalid("Update Project needs a status date: set the project's status date first".into()))?;
        let through = Moment { date: status, minute: crate::MINUTES_IN_DAY };
        let chosen = self.chosen_rows(tasks)?;
        let since = |m: Moment| count_to(&self.calendar, self.start, m);
        let mut updates = Vec::new();
        for (row, t) in self.tasks.iter().enumerate() {
            if !chosen.get(row).copied().unwrap_or(false) || t.is_complete() {
                continue;
            }
            let d = s.tasks.get(&t.id).ok_or(ModelError::NoTask(t.id))?;
            let dur = t.duration.max(0);
            if d.finish_at <= through {
                updates.push((row, d.start_at, dur, Some(d.finish_at.max(d.start_at))));
            } else if d.start_at < through && dur > 0 && !whole {
                // lean: counted on the project calendar, also for a task on its resources' calendars.
                let mut held = t.clone();
                if let Some(w) = s.waits.get(&t.id) {
                    held.splits.clone_from(w);
                }
                let done = held.without_splits(since(through).saturating_sub(since(d.start_at)).max(0)).clamp(0, dur);
                if done == dur {
                    updates.push((row, d.start_at, dur, Some(d.finish_at.max(d.start_at))));
                } else if done > t.actual_duration {
                    updates.push((row, d.start_at, done, None));
                }
            }
        }
        for (row, start, done, finish) in updates {
            if let Some(t) = self.tasks.get_mut(row) {
                t.actual_start = Some(t.actual_start.unwrap_or(start));
                (t.actual_duration, t.actual_finish) = (done, finish);
                let id = t.id;
                self.assignments.iter_mut().filter(|a| a.task == id).for_each(|a| a.actual_work = None);
                if let Some(w) = s.waits.get(&t.id) {
                    t.splits.clone_from(w);
                }
            }
        }
        Ok(())
    }

    /// The rows Update Project is for: `tasks` and their subtasks, or all, less summaries and
    /// inactive tasks.
    pub(crate) fn chosen_rows(&self, tasks: Option<&[TaskId]>) -> Result<Vec<bool>, ModelError> {
        let outline = crate::Outline::of(self);
        let mut chosen = vec![tasks.is_none(); self.tasks.len()];
        if tasks.is_some_and(<[TaskId]>::is_empty) {
            return Err(ModelError::Invalid("no tasks given to update".into()));
        }
        for id in tasks.unwrap_or_default() {
            let row = self.tasks.iter().position(|t| t.id == *id).ok_or(ModelError::NoTask(*id))?;
            chosen.iter_mut().take(outline.subtree_end(row)).skip(row).for_each(|c| *c = true);
        }
        for (row, (c, inactive)) in chosen.iter_mut().zip(self.inactive_rows()).enumerate() {
            *c &= !inactive && !outline.is_summary(row);
        }
        Ok(chosen)
    }

    /// An actual date in range: a minute of the day, within [`MAX_ACTUAL_DAYS`] of the start.
    pub(crate) fn check_actual(&self, m: Moment) -> Result<(), ModelError> {
        if m.minute > crate::MINUTES_IN_DAY {
            return Err(ModelError::Invalid(format!("minute {} of a day is past midnight", m.minute)));
        }
        if m.date.days_since(self.start).abs() > MAX_ACTUAL_DAYS {
            return Err(ModelError::Invalid(format!("an actual or manual date is within a century of the project start, not {}", m.date)));
        }
        Ok(())
    }

    /// Its actual start, the scheduled start if it has none.
    fn start_if_needed(&mut self, id: TaskId) -> Result<(), ModelError> {
        if self.task(id)?.actual_start.is_none() {
            let at = self.scheduled(id)?.start_at;
            self.task_mut(id)?.actual_start = Some(at);
        }
        Ok(())
    }

    /// 100%: started if it wasn't, all its duration done, finished at the scheduled finish (a
    /// task with no duration: its start).
    fn complete(&mut self, id: TaskId) -> Result<(), ModelError> {
        self.start_if_needed(id)?;
        let t = self.task_mut(id)?;
        (t.actual_duration, t.actual_finish) = (t.duration, None);
        let finish = self.scheduled(id)?.finish_at;
        let t = self.task_mut(id)?;
        let start = t.actual_start.unwrap_or(finish);
        t.actual_finish = Some(finish.max(start));
        Ok(())
    }

    /// Finished at `f`: the duration becomes the working time from the actual start, all done.
    fn finish_at(&mut self, id: TaskId, f: Moment) -> Result<(), ModelError> {
        let t = self.task(id)?;
        let start = t.actual_start.ok_or_else(|| ModelError::Invalid("an actual finish needs an actual start".into()))?;
        if f < start {
            return Err(ModelError::Invalid("the actual finish is before the actual start".into()));
        }
        let unit: DurationUnit = t.duration_unit;
        let dur = check_minutes(t.without_splits(self.working_time_of(id, start, f)?))?;
        self.task_mut(id)?.actual_duration = 0;
        self.set_duration(id, dur, unit)?;
        let t = self.task_mut(id)?;
        (t.actual_duration, t.actual_finish) = (dur, Some(f));
        Ok(())
    }

    /// Working minutes of task `id` from `a` to `b` on the calendars the scheduler works it on:
    /// each work assignment's, else the task's own ([`Project::working_time_for`]). With several, the
    /// fewest: the duration whose last assignment finishes at `b`.
    fn working_time_of(&self, id: TaskId, a: Moment, b: Moment) -> Result<i64, ModelError> {
        let span = |c: &crate::Calendar| count_to(c, self.start, b).saturating_sub(count_to(c, self.start, a)).max(0);
        let mut fewest: Option<i64> = None;
        let t = self.task(id)?;
        for x in self.assignments.iter().filter(|x| x.task == id && crate::schedule::works(x)) {
            let n = span(&self.working_time_for(t, Some(self.resource(x.resource)?)));
            fewest = Some(fewest.map_or(n, |f| f.min(n)));
        }
        Ok(fewest.unwrap_or_else(|| span(&self.working_time_for(t, None))))
    }

    /// The task's dates as the plan schedules now.
    fn scheduled(&self, id: TaskId) -> Result<crate::TaskDates, ModelError> {
        crate::schedule(self)?.tasks.get(&id).copied().ok_or(ModelError::NoTask(id))
    }

    /// Keeps each task's progress consistent after any edit: the actual duration never more than
    /// the duration (work or units can shorten it), and a complete task made longer no longer
    /// complete (its % recalculated from the actual duration it keeps). A summary's own actuals
    /// are left alone (the scheduler reads none). Changes nothing on a plan without progress.
    pub fn normalize_progress(&mut self) {
        for t in &mut self.tasks {
            let dur = t.duration.max(0);
            if t.actual_duration > dur {
                t.actual_duration = dur;
            }
            if t.actual_finish.is_some() && dur > t.actual_duration {
                t.actual_finish = None;
            }
        }
        // Work done of its own counts while the task is in progress.
        if self.assignments.iter().any(|a| a.actual_work.is_some()) {
            let going: std::collections::BTreeSet<TaskId> =
                self.tasks.iter().filter(|t| t.actual_start.is_some() && !t.is_complete()).map(|t| t.id).collect();
            for a in &mut self.assignments {
                a.actual_work = a.actual_work.filter(|_| going.contains(&a.task)).map(|w| w.clamp(0, a.work.max(0)));
            }
        }
    }
}
