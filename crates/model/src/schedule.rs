//! Critical-path scheduling: a forward pass for the early dates, a backward pass for the late
//! dates, slack as the difference. Times are offsets in working minutes from the first working
//! minute on or after the project start, counted on the plan's working time (the project calendar,
//! with any resource calendar's time outside it added: see [`Crews`]); at the end each is turned
//! into a [`Moment`] (a date and a minute of the day) through it. Durations, lags and slack are
//! working minutes; slack counts on the project calendar, and so does a link's lag,
//! unless its successor has a task calendar: then it counts on that. Integer arithmetic only. A late
//! start before the early one only by time outside the project calendar (a Saturday morning a
//! resource works) is no slack, so the late dates are then never before the early ones.
//!
//! Constraints: Start No Earlier Than raises the early start to its date, Finish No Earlier Than
//! the early finish (ES = max(ES, CD), EF = max(EF, CD)). A constraint date without a time is a day:
//! a start type means the start of that day's working time, a finish type its end. On a non-working day that is
//! the start of the next working day for a start type and the end of the previous one for a finish
//! type.
//!
//! Hard constraints win over links, Project's default "Tasks will always honor their constraint
//! dates". Per Microsoft's definitions
//! (https://learn.microsoft.com/en-us/office/troubleshoot/project/definition-of-project-constraints):
//! Start No Later Than sets LS = CD if CD < LS, Finish No Later Than LF = CD if CD < LF; Must Start
//! On sets ES, LS and the scheduled start to CD, Must Finish On EF, LF and the scheduled finish.
//! A task whose links would take it past an SNLT or FNLT date is held at the date; its early start
//! stays where the links put it, so its slack (LS − ES) goes negative. The late dates carry the cap
//! back to its predecessors, so their slack goes negative too. Either way the task is flagged
//! ([`TaskDates::constraint_conflict`]) on every run.
//!
//! A milestone is a moment, not a day: at the end of a working day (after a finish-to-start link,
//! on its predecessor's finish date) or at the start of one (constrained to start on a date, on
//! that date). The end of one working day and the start of the next are the same working minute
//! offset; which side it is decides the moment. A task finish-to-finish after a milestone at the
//! start of a day finishes at that moment too, never at the end of the day before. See [`moments`].
//!
//! A deadline is not a constraint: it never moves a task, but caps its late finish
//! (LF = min(LF, deadline)), so slack counts from the deadline when that is earlier, and a finish
//! after it gives negative slack that the late dates carry back to the predecessors, as Microsoft's
//! Deadline field and "Show slack" pages describe. A deadline is the end of its day's working
//! time; on a non-working day, the end of the previous working day. The task is flagged ([`TaskDates::deadline_missed`]) when it finishes
//! after the deadline. On a summary, the cap reaches every subtask.
//!
//! Summary tasks ([`Outline`]) are rolled up, not scheduled: a summary starts at its earliest
//! subtask's start and finishes at its latest subtask's finish, and its duration is the working
//! time between. Each subtask comes before its summary in [`order`], so a summary's dates are
//! known before its successors are scheduled. The roll-up steps are marked "Roll-up".
//!
//! A summary's own links and constraint (Project allows both:
//! https://learn.microsoft.com/en-us/archive/technet-wiki/29569.ms-project-linking-andor-assigning-resources-to-summary-tasks)
//! give it a **hold**: the earliest any of its subtasks may start, worked out as for a task (links,
//! then the constraint) and never earlier than its own summary's hold. One forward pass does it:
//! the hold is a node of its own in [`order`], after the summary's predecessors and before its
//! subtasks. A subtask held later than its own links is driven by [`Driver::ParentSummary`]. In
//! the backward pass a summary's late start and finish (from its subtasks) bound its predecessors,
//! and a hard constraint on a summary caps the late finish of every subtask. A link between a
//! summary and one of its own subtasks is a loop through the outline, so [`order`] refuses it.
//!
//! A finish-type link or constraint on a summary (FF, SF, Finish No Earlier/Later Than, Must
//! Finish On) is about the summary's finish, which its subtasks set, so the hold is searched for:
//! the earliest hold at which the summary finishes on or after the date (for Finish No Later Than,
//! the latest at which it finishes by it), trying a hold by scheduling the summary's subtasks again
//! from it. A later hold never makes the finish earlier, and moves it at most a minute per minute, so a
//! few tries land on the date exactly, even when a subtask's own link or constraint makes the span
//! depend on the hold. The search is bounded (see `HOLD_STEPS`).
//!
//! As Late As Possible, per Microsoft's definition (ES = calculated LS): the task is scheduled as
//! late as it can without delaying its successors or the project finish. The rule here:
//! 1. One forward and one backward pass with every As Late As Possible task as soon as possible
//!    give each one its late start, which doesn't depend on its own early dates (only on its
//!    successors' late dates, its deadline and the project finish).
//! 2. Another forward pass holds each such task at that late start (never before where its links
//!    put it); its successors follow from there, so it uses up their slack too (as in Project, a
//!    successor of an As Late As Possible task can become critical).
//! 3. A summary starts with its earliest subtask, and the late dates take a summary's late start
//!    as its late finish less its span, which doesn't hold a subtask that moves. So for these
//!    holds a subtask may also start no later than its summaries' start-to-start and
//!    start-to-finish successors let the summary start (its start cap, see `backward`), and its
//!    predecessors are bound by that. Moving a subtask can change its summary's span, so the
//!    holds are worked out again from the new dates until they settle, a few rounds at most
//!    (`ALAP_ROUNDS`).
//! 4. A last backward pass gives the late dates shown. The task's early start for slack is where
//!    it is held, so its slack is 0 unless something holds it before its late start (its start
//!    cap) or its links hold it after (negative, as for any task).
//! 5. Last resort: if the holds would still make the project finish later (a finish-type link
//!    into a summary holds all its subtasks, so one moved subtask can move the others), they give
//!    way and the plan is scheduled as soon as possible, the same on every run.
//!
//! Plans with no As Late As Possible task make one pass each way, as before.
//!
//! Worked example (Monday 2026-01-05, 8-hour days): A (5d) alone sets the finish, Friday 9th. B
//! (1d, As Late As Possible) is linked to C (2d), B → C. Backward: C's late start is Thursday, so
//! B's late finish is Wednesday evening and its late start Wednesday. B is held there, Wednesday;
//! C follows it, Thursday to Friday, with no slack left. A deadline caps the late finish, so an
//! As Late As Possible task finishes on its deadline when that is earlier. A levelling delay puts
//! it off from its late start. On a summary the constraint holds nothing (its subtasks keep their
//! own constraints), and a summary over As Late As Possible subtasks rolls up where they end up.
//!
//! Actual dates (Microsoft's % Complete and Actual Finish fields:
//! https://support.microsoft.com/en-US/project/percent-complete-fields) are inputs that pin a
//! task. An actual start holds the start over the task's links, constraint, levelling delay, As
//! Late As Possible and its summaries' holds; where they would start it later, that is its early
//! start for slack, so the slack goes negative and the conflict is flagged, and its late dates are
//! held too (LS = ES, as Must Start On), carrying the negative slack back to its predecessors. A
//! started task runs its whole duration straight on from the actual start, but for its splits; and
//! what is left of it (all of it, with nothing done yet) waits for a finish-to-start or start-to-start predecessor that
//! turns out late (Project's "Split in-progress tasks", on unless [`crate::Options::whole_in_progress`]).
//! Such a link, its own or of a summary over it, then holds the rest, not the start: no negative slack, no conflict. A complete task (an actual finish) runs from its actual
//! start to its actual finish, is never critical, bounds none of its predecessors' late dates,
//! and its finish is left out of the finish the late dates count back from. The task's start
//! and finish shown are the actual moments, as entered. Plans with no actual dates schedule as if
//! none of this were here.
//!
//! ponytail: schedules forward from the project start. A Must Start On before the project start
//! is held at the project start. An actual date before the project start pins the task at the
//! project start (its shown dates stay as entered).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;

use crate::base_calendar::Worked;
use crate::per_assignment::PerAssignment;
use crate::resource_calendar::{Counted, OnProject, ResView, Work, count_to, counts_to, moment_at, moment_from, plan_time};
use crate::row_of::RowOf;
use crate::{
    Amounts, Calendar, Constraint, ConstraintDate, Date, LinkKind, MAX_MINUTES, ModelError, Outline, Project, ResourceId, Task, TaskId, Units,
    Variance,
};

/// A point in time on the calendar: a date and a minute of that day (0 is midnight, 1440 the
/// midnight after). A task starts at the start of a working minute and finishes at the end of one.
/// Saved as `{"date": "2026-01-05", "minute": 480}` where the file holds one (baselines, actuals).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct Moment {
    pub date: Date,
    pub minute: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskDates {
    /// Kept but not counted ([`Task::inactive`]); a summary, when all its subtasks are.
    pub inactive: bool,
    /// The day of [`TaskDates::start_at`].
    pub start: Date,
    /// The last working day of the task, the day of [`TaskDates::finish_at`]; the start for a milestone.
    pub finish: Date,
    /// When it starts: the start of its first working minute (a milestone: its moment).
    pub start_at: Moment,
    /// When it finishes: the end of its last working minute (a milestone: its moment).
    pub finish_at: Moment,
    pub late_start: Date,
    pub late_finish: Date,
    /// Total slack in working minutes.
    pub slack: i64,
    /// Free slack in working minutes: how far it can slip before it moves a task linked to it, or
    /// with none, the project's finish; never more than the total slack.
    pub free_slack: i64,
    pub critical: bool,
    /// A link can't be honoured because a hard constraint holds the task earlier: show a warning.
    pub constraint_conflict: bool,
    /// It finishes after its deadline: show the missed-deadline indicator.
    pub deadline_missed: bool,
    /// What set the start.
    pub driver: Driver,
    /// % complete ([`crate::Task::percent_complete`]); a summary's from its subtasks, weighted by
    /// duration ([`crate::tracking`]).
    pub percent_complete: u8,
    /// When it really started and finished, as entered: the schedule's start and finish then
    /// are these moments.
    pub actual_start: Option<Moment>,
    pub actual_finish: Option<Moment>,
    /// Working minutes done and still to do (a summary's: its % complete of its duration).
    pub actual_duration: i64,
    pub remaining_duration: i64,
    /// How far the work has got (Microsoft Project's "complete through"): the end of the actual
    /// duration's working time from the start, on the calendars the task is worked on (with
    /// several resources' calendars, the latest); the finish once complete. `None` for a task
    /// not started, with nothing done, or a summary. The Gantt Chart's progress fill ends here.
    pub complete_through: Option<Moment>,
    /// Its work and cost, done and to do; a summary's with its subtasks'.
    pub amounts: Amounts,
    /// Current less Baseline (slot 0); none without one.
    pub variance: Option<Variance>,
    /// Shown as a milestone: its Milestone mark, or unset, a duration of 0. Never a summary.
    pub milestone: bool,
}

/// What drove a task's start: the scheduler's answer to "why this date?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driver {
    /// Nothing later: it starts at the project start.
    ProjectStart,
    /// The link from this predecessor (by Unique ID); the first in the list when several tie.
    Link(TaskId),
    /// Its constraint: a Start/Finish No Earlier Than date later than the links, a No Later Than
    /// date holding it earlier, or a Must Start/Finish On date.
    Constraint,
    /// The hold of a summary it sits in (by Unique ID): the summary whose own link or constraint
    /// allows no earlier start, the innermost when several tie.
    ParentSummary(TaskId),
    /// Its levelling delay ([`crate::Task::leveling_delay`]) put it off from where its links and
    /// constraint allow.
    LevelingDelay,
    /// Its actual start: it started then, whatever its links and constraint say.
    ActualStart,
    /// The dates typed on it: it is manually scheduled ([`crate::Manual`]).
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub tasks: HashMap<TaskId, TaskDates>,
    pub finish: Date,
    /// The whole project as one task, Microsoft Project's project summary task; none without tasks.
    /// Its duration is its actual and remaining durations together.
    pub project: Option<TaskDates>,
    /// Each summary task's duration in working minutes, rolled up from its subtasks.
    pub rolled_up: BTreeMap<TaskId, i64>,
    /// When each work assignment of a task worked on its resources' calendars starts and
    /// finishes. Other tasks' assignments run from the task's start for their own duration on the
    /// project calendar, so they aren't listed.
    pub assignments: PerAssignment<(Moment, Moment)>,
    /// Each assignment's work and cost, done and to do.
    pub assignment_amounts: PerAssignment<Amounts>,
    /// Each task's actual cost apart from its assignments' and subtasks'.
    pub own_actual_costs: BTreeMap<TaskId, i64>,
    /// And its remaining cost, the same way.
    pub own_remaining_costs: BTreeMap<TaskId, i64>,
    /// The project's: every task's own, once.
    pub totals: Amounts,
    /// The stretches a split task is worked in, in order; only tasks with a break in them. The first is
    /// empty, at its start, for one that has started with nothing done and waits.
    pub segments: BTreeMap<TaskId, Vec<(Moment, Moment)>>,
    /// The splits of each task in progress whose remaining work waits for a late predecessor, in
    /// place of its own ([`Project::with_waits`]).
    pub waits: BTreeMap<TaskId, Vec<crate::Split>>,
    /// When each task with a levelling delay in calendar time would start without it, and the
    /// calendar minutes from then to where the delay puts it.
    pub elapsed_delays: BTreeMap<TaskId, (Moment, i64)>,
    /// The day it is, for formulas that ask: given by the program, never read here, and no date
    /// depends on it.
    pub today: Option<Date>,
    /// The custom fields worked out over this schedule, when the session has.
    pub fields: Option<crate::ShownFields>,
    /// The same for resources.
    pub resource_fields: Option<crate::ShownFields>,
}

/// The outline as the scheduler uses it: each row's direct subtasks, its summary, and where its
/// subtree ends.
struct Tree {
    /// The subtasks a summary rolls up: an active one's active ones. `None` when that is all.
    kids: Option<Vec<Vec<usize>>>,
    /// Every subtask.
    all: Vec<Vec<usize>>,
    /// Those that count for nothing: inactive ones, and other plans' that only follow this one's.
    inactive: Vec<bool>,
    parent: Vec<Option<usize>>,
    outline: Outline,
}

impl Tree {
    fn of(p: &Project) -> Tree {
        let outline = Outline::of(p);
        let all = outline.children();
        let inactive = p.aside_rows();
        let off = |i: usize| inactive.get(i).copied().unwrap_or(false);
        let some = |(s, ks): (usize, &Vec<usize>)| ks.iter().copied().filter(|&k| !off(k) || off(s)).collect();
        let kids = inactive.contains(&true).then(|| all.iter().enumerate().map(some).collect());
        let mut parent = vec![None; all.len()];
        for (s, ks) in all.iter().enumerate() {
            for &k in ks {
                if let Some(x) = parent.get_mut(k) {
                    *x = Some(s);
                }
            }
        }
        Tree { kids, all, inactive, parent, outline }
    }

    fn inactive(&self, i: usize) -> bool {
        self.inactive.get(i).copied().unwrap_or(false)
    }

    fn summary(&self, i: usize) -> Option<&[usize]> {
        self.kids.as_ref().unwrap_or(&self.all).get(i).map(Vec::as_slice).filter(|k| !k.is_empty())
    }

    fn parent(&self, i: usize) -> Option<usize> {
        self.parent.get(i).copied().flatten()
    }

    /// The rows below a summary that it rolls up and that aren't summaries themselves, at any depth.
    fn leaves(&self, s: usize) -> impl Iterator<Item = usize> + '_ {
        (s + 1..self.outline.subtree_end(s)).filter(move |&r| self.summary(r).is_none() && (!self.inactive(r) || self.inactive(s)))
    }
}

/// Nodes in an order where every predecessor comes before its successors and every subtask before
/// its summary. Nodes `0..n` are the tasks (by row); node `n + s` is summary `s`'s hold. A
/// summary's predecessors come before its hold, its own summary's hold before its hold, and its
/// hold before each of its subtasks.
pub(crate) fn order(p: &Project) -> Result<Vec<usize>, ModelError> {
    order_with(p, &Tree::of(p))
}

fn order_with(p: &Project, tree: &Tree) -> Result<Vec<usize>, ModelError> {
    let n = p.tasks.len();
    let index = RowOf::new(&p.tasks);
    let mut waiting = vec![0usize; 2 * n];
    // One list, and not one for each node: asked for on every edit.
    let mut edges: Vec<(usize, usize)> = Vec::with_capacity(4 * n);
    let mut edge = |from: usize, to: usize| {
        if let Some(w) = waiting.get_mut(to).filter(|_| from < 2 * n) {
            *w += 1;
            edges.push((from, to));
        }
    };
    for (i, t) in p.tasks.iter().enumerate() {
        let kids = tree.all.get(i).filter(|k| !k.is_empty());
        for l in &t.preds {
            if let Some(j) = index.get(l.pred) {
                // A summary's predecessors feed its hold.
                edge(j, if kids.is_some() { n + i } else { i });
            }
        }
        if let Some(kids) = kids {
            if let Some(up) = tree.parent(i) {
                edge(n + up, n + i);
            }
            for &k in kids {
                // Roll-up: a summary waits for its subtasks. Its hold comes before them.
                edge(k, i);
                edge(n + i, k);
            }
        }
    }
    // Put together by the node they come from, each node's in the order they were found: node `i`'s
    // are at `first[i]..first[i + 1]`.
    let mut first = vec![0usize; 2 * n + 1];
    for (from, _) in &edges {
        first.get_mut(from + 1).into_iter().for_each(|x| *x += 1);
    }
    let mut sum = 0;
    for x in &mut first {
        sum += *x;
        *x = sum;
    }
    let (mut next, mut to) = (first.clone(), vec![0usize; edges.len()]);
    for (from, x) in edges {
        if let Some(at) = next.get_mut(from) {
            to.get_mut(*at).into_iter().for_each(|t| *t = x);
            *at += 1;
        }
    }
    let succs = |i: usize| to.get(*first.get(i)?..*first.get(i + 1)?);
    let mut ready: Vec<usize> = (0..2 * n).filter(|&i| waiting.get(i) == Some(&0)).rev().collect();
    let mut out = Vec::with_capacity(2 * n);
    while let Some(i) = ready.pop() {
        out.push(i);
        for &s in succs(i).into_iter().flatten() {
            if let Some(w) = waiting.get_mut(s) {
                *w -= 1;
                if *w == 0 {
                    ready.push(s);
                }
            }
        }
    }
    if out.len() == 2 * n {
        return Ok(out);
    }
    let stuck = (0..2 * n)
        .find(|i| waiting.get(*i).is_some_and(|w| *w > 0))
        .and_then(|i| p.tasks.get(i.checked_sub(n).unwrap_or(i)))
        .map_or(TaskId(0), |t| t.id);
    Err(ModelError::Cycle(stuck))
}

/// Each constraint and deadline date's offsets, worked out once from the calendar: the passes
/// (and the finish-type hold searches, which run them many times) only look them up. With the
/// lags, worked on the successor's task calendar or the project calendar.
struct Days<'a> {
    /// The project start: a date before it is offset 0.
    start: Date,
    /// Date on or after the start → (start of its working time, end of its working time).
    at: HashMap<Date, (i64, i64)>,
    /// Constraint dates with a time, on or after the start.
    times: HashMap<ConstraintDate, i64>,
    lags: Lags<'a>,
    /// By row: a task's duration, for percent lags; `None` for a summary.
    lengths: Vec<Option<i64>>,
    /// The calendars of the tasks with links that have their own, for their lags.
    own: BTreeMap<crate::CalendarId, Counted<'a>>,
    /// Summaries with a calendar of their own: the lags of links to them stay on the project's.
    /// lean: what Microsoft Project does with those isn't known.
    summaries: BTreeSet<TaskId>,
    /// By row: the actual or typed start and finish of a milestone that has one, whatever the
    /// working time. Lags after it count from those moments.
    entered: BTreeMap<usize, (Moment, Moment)>,
    /// Whether to work out what levelling delays of working time are in calendar time.
    record: bool,
}

impl<'a> Days<'a> {
    /// Counted on `lags.line`, the plan's working time indexed once, so each date costs a binary
    /// search however many exceptions the calendar has.
    fn of(p: &'a Project, tree: &Tree, lags: Lags<'a>) -> Days<'a> {
        let mut at = HashMap::new();
        for cd in p.tasks.iter().flat_map(|t| t.constraint.date().into_iter().chain(t.deadline)).chain(p.finish).filter(|cd| *cd >= p.start) {
            at.entry(cd).or_insert_with(|| {
                // The project's own hours, whatever else a resource works that day.
                let times = p.calendar.times_on(cd);
                if let (Some(first), Some(last)) = (times.first(), times.last()) {
                    let to = |minute| count_to(lags.line, p.start, Moment { date: cd, minute });
                    return (to(first.from), to(last.to));
                }
                let start = lags.line.minutes_between(p.start, cd);
                (start, start + lags.line.cal.minutes_on(cd))
            });
        }
        let timed = p.tasks.iter().filter_map(|t| t.constraint.at()).filter(|at| at.date >= p.start);
        let times = timed.filter_map(|at| Some((at, count_to(lags.line, p.start, Moment { date: at.date, minute: at.minute? })))).collect();
        let lengths = p.tasks.iter().enumerate().map(|(i, t)| tree.summary(i).is_none().then_some(t.duration)).collect();
        let mut own = BTreeMap::new();
        for id in p.tasks.iter().filter(|t| !t.preds.is_empty()).filter_map(|t| t.calendar) {
            if !own.contains_key(&id)
                && let Ok(cal) = p.base_calendar(id)
            {
                own.insert(id, Counted::new(cal));
            }
        }
        let summaries = p.tasks.iter().enumerate().filter(|(i, t)| t.calendar.is_some() && tree.summary(*i).is_some()).map(|(_, t)| t.id).collect();
        let entered = |(i, t): (usize, &Task)| {
            let typed = || t.manual.and_then(|m| Some((m.start.or(m.finish)?, m.finish.or(m.start)?)));
            // One of an inserted plan is at its dates there (see the pins).
            let there = t.is_inserted() && t.manual.is_some() && t.actual_finish.is_none();
            let done = t.actual_start.filter(|_| !there).map(|a| (a, t.actual_finish.unwrap_or(a)));
            let at = done.or_else(typed).filter(|(m, _)| m.date >= p.start)?;
            (t.duration == 0 && tree.summary(i).is_none()).then_some((i, at))
        };
        let entered = p.tasks.iter().enumerate().filter_map(entered).collect();
        Days { start: p.start, at, times, lags, lengths, own, summaries, entered, record: false }
    }

    /// The lag of link `l` of task `t` from row `j`, which runs over `span`: a percent lag is
    /// its share of the row's duration (a summary's, the working time it spans).
    fn lag(&self, t: &Task, l: &crate::Link, j: usize, span: (i64, i64)) -> Lag<'_> {
        let mut minutes = l.lag;
        if l.lag_unit.is_percent() {
            let on = |off: i64| match self.lags.project {
                Some(pc) => moment_at(self.lags.line, self.lags.r, off, false).map_or(off, |m| count_to(pc, self.lags.r, m)),
                None => off,
            };
            let length = self.lengths.get(j).copied().flatten().unwrap_or_else(|| on(span.1) - on(span.0));
            let part = i128::from(length) * i128::from(l.lag);
            minutes = i64::try_from((part + 500 * part.signum()) / 1_000).unwrap_or(0);
        }
        Lag {
            minutes: minutes.clamp(-MAX_MINUTES, MAX_MINUTES),
            elapsed: l.lag_unit.is_elapsed(),
            from: self.entered.get(&j).map(|(s, f)| if matches!(l.kind, LinkKind::FS | LinkKind::FF) { *f } else { *s }),
            on: t.calendar.filter(|_| !self.summaries.contains(&t.id)).and_then(|id| self.own.get(&id)).or(self.lags.project),
        }
    }
}

/// The line the scheduler counts offsets on: the plan's working time ([`plan_time`]), and the
/// project calendar when that is something else (a resource works outside the project's working
/// time).
#[derive(Clone, Copy)]
struct Lags<'a> {
    r: Date,
    line: &'a Counted<'a>,
    /// The project calendar, when it isn't the line.
    project: Option<&'a Counted<'a>>,
}

/// A link's lag, in minutes of working time or, `elapsed`, of calendar time.
#[derive(Clone, Copy)]
struct Lag<'a> {
    minutes: i64,
    elapsed: bool,
    /// The moment it counts from, when that isn't where the offset it follows is.
    from: Option<Moment>,
    /// The calendar it counts on, when that isn't the line.
    on: Option<&'a Counted<'a>>,
}

impl Lags<'_> {
    /// The offset `lag` working minutes of the lag's calendar after the point at offset `off`:
    /// a finish (the end of the working minute before) when `finish`, else a start. Counted on
    /// the line itself, `off + lag`.
    /// Where it lands is the earliest moment that far on (the end of the working minute before):
    /// a successor's earliest start or finish.
    fn after(&self, off: i64, lag: Lag<'_>, finish: bool) -> i64 {
        self.shift(off, lag, finish, false)
    }

    /// The offset `lag` working minutes of the lag's calendar before the point at offset `off`,
    /// landing on the latest moment that far back (the start of the next working minute): a
    /// predecessor's latest finish.
    fn before(&self, off: i64, lag: Lag<'_>, finish: bool) -> i64 {
        self.shift(off, Lag { minutes: lag.minutes.saturating_neg(), from: None, ..lag }, finish, true)
    }

    /// [`Lags::after`] in the project's hours, for an elapsed lag: where it ends if that is in them
    /// or as they end, else their next start.
    fn after_in_project_hours(&self, off: i64, lag: Lag<'_>) -> i64 {
        let on_project = || {
            let (pc, to) = (self.project?, self.elapsed(off, lag, false)?);
            let k = count_to(pc, self.r, to);
            if k > 0 && moment_at(pc, self.r, k, false) == Some(to) { Some(to) } else { moment_at(pc, self.r, k, true) }
        };
        on_project().map_or_else(|| self.after(off, lag, false), |m| count_to(self.line, self.r, m))
    }

    /// The moment a lag after offset `off` counts from.
    fn from(&self, off: i64, lag: Lag<'_>, finish: bool) -> Option<Moment> {
        lag.from.or_else(|| moment_at(self.line, self.r, off, !(finish && off > 0)))
    }

    /// Where an elapsed lag from offset `off` ends on the clock.
    fn elapsed(&self, off: i64, lag: Lag<'_>, finish: bool) -> Option<Moment> {
        let from = self.from(off, lag, finish)?;
        let day = i64::from(crate::MINUTES_IN_DAY);
        let total = i64::from(from.minute).saturating_add(lag.minutes);
        let date = from.date.add_days(total.div_euclid(day))?;
        Some(Moment { date, minute: u16::try_from(total.rem_euclid(day)).unwrap_or(0) })
    }

    /// [`Lags::after`] as a point: an elapsed lag that ends outside working time, or as it starts,
    /// is the start of the next working minute; otherwise the side is `side`.
    fn point(&self, off: i64, lag: Lag<'_>, side: bool) -> Point {
        let k = self.after(off, lag, !side);
        if !lag.elapsed || lag.minutes == 0 {
            return (k, side);
        }
        (k, self.elapsed(off, lag, !side) != moment_at(self.line, self.r, k, false))
    }

    fn shift(&self, off: i64, lag: Lag<'_>, finish: bool, late: bool) -> i64 {
        let (whole, Lag { minutes: lag, elapsed, on, .. }) = (lag, lag);
        if elapsed && lag != 0 {
            return self.elapsed(off, whole, finish).map_or(off.saturating_add(lag), |m| count_to(self.line, self.r, m));
        }
        let Some(pc) = on.filter(|_| lag != 0) else { return off.saturating_add(lag) };
        let Some(from) = self.from(off, whole, finish) else { return off.saturating_add(lag) };
        let k = count_to(pc, self.r, from).saturating_add(lag);
        // The latest moment nothing before is the calendar's first opening, which can be after the line's.
        if k < 0 || (k == 0 && !late) {
            return k;
        }
        moment_at(pc, self.r, k, late).map_or(off.saturating_add(lag), |m| count_to(self.line, self.r, m))
    }
}

/// The offset of the start of `cd`'s working time (on a day off, the next working day's): where a
/// task constrained to start on `cd` begins; at its time if it has one. Before the project start, 0.
fn start_offset(o: &Days, cd: ConstraintDate) -> i64 {
    o.times.get(&cd).copied().unwrap_or_else(|| if cd.date < o.start { 0 } else { o.at.get(&cd.date).map_or(0, |x| x.0) })
}

/// The offset of the end of `cd`'s working time (on a day off, the previous working day's): where
/// a task constrained to finish on `cd` ends; at its time if it has one. Before the project start, 0.
fn finish_offset(o: &Days, cd: impl Into<ConstraintDate>) -> i64 {
    let cd = cd.into();
    o.times.get(&cd).copied().unwrap_or_else(|| if cd.date < o.start { 0 } else { o.at.get(&cd.date).map_or(0, |x| x.1) })
}

/// Where an actual start or typed dates pin a task, as offsets: its start, and its finish once
/// complete or typed.
#[derive(Clone, Copy)]
struct Pin {
    start: i64,
    finish: Option<i64>,
    /// By the dates typed on a manually scheduled task, not by actual ones.
    manual: bool,
}

/// The early dates from one forward pass, by row.
struct Forward {
    es: Vec<i64>,
    ef: Vec<i64>,
    /// Early start for slack: where the links put the task before a hard constraint held it.
    early: Vec<i64>,
    conflict: Vec<bool>,
    driver: Vec<Driver>,
    /// Where it is held to start: a task on its resources' calendars is worked from here.
    held: Vec<i64>,
    /// Where the finish-to-start and start-to-start links of a summary, and of those over it, let
    /// what is left of a started task under it go on.
    awaits: Vec<i64>,
    /// See [`Schedule::elapsed_delays`].
    delays: BTreeMap<TaskId, (Moment, i64)>,
    /// Whether each row's start and finish are at the start of a working minute, as lags after
    /// them were counted; without a row, its start is and its finish isn't. See [`moments`].
    sides: Vec<(bool, bool)>,
    /// The scheduling steps it took.
    steps: u64,
}

impl Forward {
    /// Where link `l` of task `t` leads: its lag after the start or the finish of row `j`.
    fn after(&self, o: &Days, t: &Task, l: &crate::Link, j: usize) -> i64 {
        let (s, f) = (self.es.get(j).copied().unwrap_or(0), self.ef.get(j).copied().unwrap_or(0));
        let lag = o.lag(t, l, j, (s, f));
        let (starts, ends) = self.sides.get(j).copied().unwrap_or((true, false));
        match l.kind {
            LinkKind::FS | LinkKind::FF => o.lags.after(f, lag, !ends),
            LinkKind::SS | LinkKind::SF => o.lags.after(s, lag, !starts),
        }
    }

    /// Where row `i`'s links, and its summaries', let what is left of it go on, once started.
    fn rest_from(&self, t: &Task, i: usize, o: &Days, index: &RowOf, tree: &Tree) -> i64 {
        let (own, _) = link_start(t, o, index, self, &|f| f, Links::Starts);
        own.max(self.awaits_over(i, tree))
    }

    fn awaits_over(&self, i: usize, tree: &Tree) -> i64 {
        tree.parent(i).and_then(|up| self.awaits.get(up).copied()).unwrap_or(0)
    }
}

/// Which of a task's links to read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Links {
    All,
    /// Finish-to-start and start-to-start.
    Starts,
    /// Finish-to-finish and start-to-finish.
    Finishes,
}

/// Where a task's links put its start, and which link did it. `back` is where it starts to finish
/// at an offset: the offset less its duration, or worked back on its resources' calendars.
fn link_start(t: &Task, o: &Days, index: &RowOf, f: &Forward, back: &impl Fn(i64) -> i64, which: Links) -> (i64, Driver) {
    let mut start = 0i64;
    let mut why = Driver::ProjectStart;
    for l in &t.preds {
        let starts = matches!(l.kind, LinkKind::FS | LinkKind::SS);
        if (which == Links::Starts && !starts) || (which == Links::Finishes && starts) {
            continue;
        }
        let Some(j) = index.get(l.pred) else { continue };
        let s = f.after(o, t, l, j);
        let s = if starts { s } else { back(s) };
        if s > start || (s == start && why == Driver::ProjectStart) {
            (start, why) = (s, Driver::Link(l.pred));
        }
    }
    (start, why)
}

/// The constraint that sets a task's early dates. With links winning, a Must date sets only the
/// late dates of a task that has links: Microsoft Project leaves it where they put it, before the
/// date or after.
/// lean: a summary's, and one of a task without links, holds as a No Earlier Than date does; what
/// Microsoft Project does with those isn't known.
fn early_constraint(p: &Project, t: &Task) -> Constraint {
    match t.constraint {
        Constraint::MustStartOn(_) | Constraint::MustFinishOn(_) if p.options.soft_constraints && !t.preds.is_empty() => Constraint::Asap,
        c => c,
    }
}

/// What a constraint makes of a start the links put at `start` (driven by `why`), for a task that
/// starts at `back(f)` to finish at `f`: the start it is held at, its early start for slack, what
/// drove it, and whether a link can't be honoured.
///
/// A levelling delay puts the start off to `delayed`, before a No Later Than date caps it; Must
/// Start/Finish On ignore it.
///
/// With `soft`, links win: a No Later Than date holds nothing, and a Must date only until the
/// links put the task after it (see [`early_constraint`]).
///
/// `late` is an As Late As Possible task's late start, once the first passes have worked it out:
/// it is held there, or where its links put it if that is later, and that is its early start too.
fn constrain(
    o: &Days,
    soft: bool,
    c: Constraint,
    start: i64,
    why: Driver,
    back: &impl Fn(i64) -> i64,
    delayed: Option<i64>,
    late: Option<i64>,
) -> (i64, i64, Driver, bool) {
    // Where the links (and a No Earlier Than date, or an As Late As Possible task's late start)
    // put it, and any levelling delay; then what a hard constraint makes of it.
    let natural = match c {
        Constraint::StartNoEarlierThan(cd) => start.max(start_offset(o, cd)),
        Constraint::FinishNoEarlierThan(cd) => start.max(back(finish_offset(o, cd))),
        Constraint::AsLateAsPossible => late.map_or(start, |ls| start.max(ls)),
        _ => start,
    };
    let undelayed = natural;
    let natural = delayed.map_or(natural, |to| to.max(natural));
    let must = matches!(c, Constraint::MustStartOn(_) | Constraint::MustFinishOn(_));
    let held = match c {
        Constraint::StartNoLaterThan(_) | Constraint::FinishNoLaterThan(_) if soft => natural,
        Constraint::MustStartOn(cd) if soft => natural.max(start_offset(o, cd)),
        Constraint::MustFinishOn(cd) if soft => natural.max(back(finish_offset(o, cd))),
        Constraint::StartNoLaterThan(cd) => natural.min(start_offset(o, cd)),
        Constraint::FinishNoLaterThan(cd) => natural.min(back(finish_offset(o, cd))),
        Constraint::MustStartOn(cd) => start_offset(o, cd),
        Constraint::MustFinishOn(cd) => back(finish_offset(o, cd)),
        _ => natural,
    }
    .max(0);
    let why = if held != natural || (must && !soft) {
        Driver::Constraint
    } else if natural > undelayed {
        Driver::LevelingDelay
    } else if undelayed > start {
        Driver::Constraint
    } else {
        why
    };
    // Must Start/Finish On set the early dates too (ES = CD); the No Later Than types leave them.
    let soft_early = if must { held } else { natural };
    (held, soft_early, why, start > held)
}

/// Bounds on the search for a finish-type hold (below), so a damaged file can't make the pass
/// spin. Each summary's hold is searched for in the pass itself until `HOLD_STEPS` scheduling
/// steps are taken in all; a summary inside one being searched for is searched for again at each
/// try, so nested searches stop `HOLD_DEPTH` deep or after `HOLD_NESTED_STEPS` steps. A step counts
/// one plus the task's links. Past a bound a summary keeps its start-type hold, the same way on
/// every run. The bounds keep the worst file a full-size plan can hold to a few hundred
/// milliseconds a reschedule in release (`cargo xtask perf` times it).
const HOLD_DEPTH: u32 = 8;
const HOLD_NESTED_STEPS: u64 = 2_000_000;
const HOLD_STEPS: u64 = 8_000_000;
/// What walking one assignment on its resource's calendar counts for, in steps: a few dozen
/// binary searches, against one step for a link.
const WALK_STEPS: u64 = 48;
/// Jumps straight to the earliest hold the finish allows, before halving what range is left.
const HOLD_JUMPS: u32 = 8;

/// The forward pass: each node in [`order`] in turn, and each summary's hold.
struct Pass<'a> {
    p: &'a Project,
    o: &'a Days<'a>,
    tree: &'a Tree,
    order: &'a [usize],
    /// Where each node sits in `order`.
    at: Vec<usize>,
    index: RowOf,
    dur: &'a [i64],
    crews: &'a Crews<'a>,
    /// By row: an As Late As Possible task's late start, in the second forward pass.
    alap: &'a [Option<i64>],
    /// By row: where an actual start (and finish) pins the task.
    pins: &'a [Option<Pin>],
    rests: &'a [Option<i64>],
    f: Forward,
    /// Each summary's hold, and the summary whose own link or constraint set it (none: the
    /// project start).
    hold: Vec<i64>,
    source: Vec<Option<usize>>,
    /// Scheduling steps taken, finish-type hold searches included.
    steps: u64,
}

/// One forward pass. `alap` holds As Late As Possible tasks at their late starts (empty: as soon
/// as possible); `pins` holds tasks at their actual dates.
#[allow(clippy::too_many_arguments)]
fn forward<'a>(
    p: &'a Project,
    o: &'a Days<'a>,
    tree: &'a Tree,
    order: &'a [usize],
    dur: &'a [i64],
    crews: &'a Crews<'a>,
    alap: &'a [Option<i64>],
    pins: &'a [Option<Pin>],
    rests: &'a [Option<i64>],
    sides: Vec<(bool, bool)>,
) -> Forward {
    let n = p.tasks.len();
    let mut at = vec![0usize; 2 * n];
    for (k, &node) in order.iter().enumerate() {
        if let Some(x) = at.get_mut(node) {
            *x = k;
        }
    }
    // Offsets stay small: at most MAX_TASKS chains of MAX_MINUTES-bounded steps fit in i64.
    let f = Forward {
        es: vec![0; n],
        ef: vec![0; n],
        early: vec![0; n],
        conflict: vec![false; n],
        driver: vec![Driver::ProjectStart; n],
        held: vec![0; n],
        awaits: vec![0; n],
        delays: BTreeMap::new(),
        sides,
        steps: 0,
    };
    let index = RowOf::new(&p.tasks);
    let mut pass = Pass { p, o, tree, order, at, index, dur, crews, alap, pins, rests, f, hold: vec![0; n], source: vec![None; n], steps: 0 };
    pass.run(0, order.len(), 0);
    pass.f.steps = pass.steps;
    pass.f
}

impl Pass<'_> {
    /// The nodes at `from..to` in `order`.
    fn run(&mut self, from: usize, to: usize, depth: u32) {
        for k in from..to {
            let Some(&node) = self.order.get(k) else { break };
            let row = node.checked_sub(self.p.tasks.len()).unwrap_or(node);
            let links = self.p.tasks.get(row).map_or(0, |t| t.preds.len());
            // A task on its resources' calendars costs a walk of each assignment as well.
            let crew = if node < self.p.tasks.len() { self.crews.crew(node).map_or(0, <[_]>::len) } else { 0 };
            let walks = u64::try_from(crew).unwrap_or(u64::MAX).saturating_mul(WALK_STEPS);
            self.steps = self.steps.saturating_add(1).saturating_add(u64::try_from(links).unwrap_or(u64::MAX)).saturating_add(walks);
            self.step(node, depth);
        }
    }

    fn id(&self, i: usize) -> TaskId {
        self.p.tasks.get(i).map_or(TaskId(0), |t| t.id)
    }

    /// A subtask's start from its summary's hold, if that is later than `start`.
    fn held_by(&self, i: usize, start: i64) -> Option<(i64, Option<usize>)> {
        let up = self.tree.parent(i)?;
        let h = self.hold.get(up).copied().unwrap_or(0);
        (h > start).then(|| (h, self.source.get(up).copied().flatten()))
    }

    fn step(&mut self, node: usize, depth: u32) {
        let (p, o, tree) = (self.p, self.o, self.tree);
        if let Some(s) = node.checked_sub(p.tasks.len()) {
            self.summary_hold(s, depth);
            return;
        }
        let i = node;
        let Some(t) = p.tasks.get(i) else { return };
        if let Some(k) = tree.summary(i) {
            let f = &mut self.f;
            roll_up(k, &mut f.es, &mut f.ef, i);
            let (s, e) = (f.es.get(i).copied().unwrap_or(0), f.ef.get(i).copied().unwrap_or(0));
            // The subtasks' own links can still take the summary past a No Later Than or Must date.
            let missed = match t.constraint {
                Constraint::StartNoLaterThan(cd) => s > start_offset(o, cd),
                Constraint::FinishNoLaterThan(cd) => e > finish_offset(o, cd),
                Constraint::MustStartOn(cd) => s > start_offset(o, cd),
                Constraint::MustFinishOn(cd) => e > finish_offset(o, cd),
                _ => false,
            };
            if let (Some(a), Some(c)) = (f.early.get_mut(i), f.conflict.get_mut(i)) {
                *a = s;
                *c |= missed;
            }
            // A manually scheduled summary keeps its dates, flagged when a subtask lies outside.
            if let Some(Pin { start, finish: Some(f), .. }) = self.pins.get(i).copied().flatten() {
                self.set(i, (start, f, start, s < start || e > f, Driver::Manual, start));
            }
            return;
        }
        let d = self.dur.get(i).copied().unwrap_or(0);
        let crews = self.crews;
        let back = |f: i64| crews.back(i, f).unwrap_or(f - d);
        // Those a task in progress waits for hold its remaining work, not the start it has made.
        let rest = self.rests.get(i).copied().flatten();
        let which = if rest.is_some() { Links::Finishes } else { Links::All };
        let (mut start, mut why) = link_start(t, o, &self.index, &self.f, &back, which);
        let over = if rest.is_some() { self.f.awaits_over(i, tree) } else { 0 };
        if let Some((h, src)) = self.held_by(i, start).filter(|(h, _)| *h > over) {
            start = h;
            why = src.map_or(Driver::ProjectStart, |u| Driver::ParentSummary(self.id(u)));
        }
        if let Some(pin) = self.pins.get(i).copied().flatten() {
            // Pinned by its actual start: where its links and constraint (no levelling delay, no
            // As Late As Possible hold) would start it is only its early start for slack, so a
            // pin before it gives negative slack and the conflict warning.
            // A manually scheduled task's constraint isn't read.
            let (constraint, driver) = if pin.manual { (Constraint::Asap, Driver::Manual) } else { (early_constraint(p, t), Driver::ActualStart) };
            let (_, wanted, _, _) = constrain(self.o, p.options.soft_constraints, constraint, start, why, &back, None, None);
            let (es, ef) = match pin.finish {
                Some(f) => (pin.start, f),
                None => crews.fwd(i, pin.start).unwrap_or_else(|| {
                    // The rest of it waits for a late predecessor. (On resources' calendars that
                    // shows only once its splits have the break: see `schedule_dates`.)
                    let wait = rest.map_or(0, |rest| self.f.rest_from(t, i, o, &self.index, tree).saturating_sub(rest).max(0));
                    (pin.start, (pin.start + d).saturating_add(wait))
                }),
            };
            self.set(i, (es, ef, wanted.max(es), wanted > pin.start, driver, pin.start));
            return;
        }
        let late = self.alap.get(i).copied().flatten();
        let (soft, constraint) = (p.options.soft_constraints, early_constraint(p, t));
        let delayed = (t.leveling_delay > 0).then(|| {
            // Where it would start without it, before a No Later Than date caps it.
            let (_, from, why, _) = constrain(self.o, soft, constraint, start, why, &back, None, late);
            let lags = &self.o.lags;
            let lag = Lag { minutes: t.leveling_delay.min(MAX_MINUTES), elapsed: t.leveling_elapsed, from: None, on: lags.project };
            if !t.leveling_elapsed && !self.o.record {
                return lags.after(from, lag, false);
            }
            // Calendar time counts from when its own work would begin, whatever hours others work.
            let begins = self.opening(t, from, why);
            let begins = crews.fwd(i, begins).map_or(begins, |(s, _)| s);
            let to = match t.leveling_elapsed {
                // A milestone is put off to the project's hours, whatever hours others work.
                true if t.duration == 0 && t.calendar.is_none() => lags.after_in_project_hours(begins, lag),
                true => lags.after(begins, lag, false),
                false => lags.after(from, lag, false),
            };
            // A milestone put off by working time is at the end of it, not the next start of work.
            let on = t.leveling_elapsed || d > 0;
            if let Some((from, to)) = moment_at(lags.line, lags.r, begins, true).zip(moment_at(lags.line, lags.r, to, on)) {
                self.f.delays.insert(t.id, (from, crate::level::minutes_between(from, to).max(0)));
            }
            to
        });
        let (held, soft_early, why, conflict) = constrain(self.o, soft, constraint, start, why, &back, delayed, late);
        let held = self.opening(t, held, why);
        // On its resources' calendars it may start later than it is held (one on leave).
        let (es, ef) = crews.fwd(i, held).unwrap_or((held, held + d));
        self.set(i, (es, ef, soft_early.max(es), conflict, why, held));
    }

    /// A milestone, or a task that can work through the night (an elapsed duration, or a calendar of its own), held
    /// to the first minute of a day by the project start or a start constraint begins when the
    /// project's working day does, as those dates mean in Microsoft Project; otherwise `held`.
    fn opening(&self, t: &Task, held: i64, why: Driver) -> i64 {
        let dated = match why {
            Driver::ProjectStart => true,
            Driver::Constraint => {
                matches!(t.constraint, Constraint::StartNoEarlierThan(_) | Constraint::MustStartOn(_) | Constraint::StartNoLaterThan(_))
            }
            _ => false,
        };
        if !dated || !(t.duration == 0 || t.duration_unit.is_elapsed() || t.calendar.is_some()) {
            return held;
        }
        let lags = &self.o.lags;
        let first = |m: Moment| {
            let on = self.p.calendar.times_on(m.date).first().or_else(|| (0..7).find_map(|d| self.p.calendar.weekday_times(d).first()));
            on.map(|w| Moment { minute: w.from, ..m })
        };
        moment_at(lags.line, lags.r, held, true).filter(|m| m.minute == 0).and_then(first).map_or(held, |m| count_to(lags.line, lags.r, m).max(held))
    }

    /// Row `i`'s early start and finish, early start for slack, conflict, driver and hold.
    fn set(&mut self, i: usize, (es, ef, early, conflict, why, held): (i64, i64, i64, bool, Driver, i64)) {
        let f = &mut self.f;
        if let (Some(a), Some(b), Some(e), Some(c), Some(w)) =
            (f.es.get_mut(i), f.ef.get_mut(i), f.early.get_mut(i), f.conflict.get_mut(i), f.driver.get_mut(i))
        {
            *a = es;
            *b = ef;
            *e = early;
            *c = conflict;
            *w = why;
        }
        if let Some(h) = f.held.get_mut(i) {
            *h = held;
        }
    }

    /// A summary's hold: its start-type links, at least its own summary's hold, then its
    /// finish-type links, then its constraint, per Microsoft's definitions. A finish-type link or
    /// constraint holds the subtasks just as much as lets the summary finish on (or by) its date.
    fn summary_hold(&mut self, s: usize, depth: u32) {
        let (p, o) = (self.p, self.o);
        let Some(t) = p.tasks.get(s).filter(|_| self.tree.summary(s).is_some()) else { return };
        // A manually scheduled summary's links move only it, so not its subtasks.
        if self.pins.get(s).copied().flatten().is_some() {
            let (h, src) = self.held_by(s, 0).unwrap_or((0, None));
            let over = self.f.awaits_over(s, self.tree);
            if let Some(x) = self.f.awaits.get_mut(s) {
                *x = over;
            }
            if let (Some(a), Some(b)) = (self.hold.get_mut(s), self.source.get_mut(s)) {
                (*a, *b) = (h, src);
            }
            return;
        }
        // FS and SS: the earliest the subtasks may start. FF and SF: the earliest the summary may finish.
        let (mut start, mut why) = (0i64, Driver::ProjectStart);
        let mut finish: Option<(i64, Driver)> = None;
        for l in &t.preds {
            let Some(j) = self.index.get(l.pred) else { continue };
            let x = self.f.after(o, t, l, j);
            match l.kind {
                LinkKind::FS | LinkKind::SS => {
                    if x > start || (x == start && why == Driver::ProjectStart) {
                        (start, why) = (x, Driver::Link(l.pred));
                    }
                }
                LinkKind::FF | LinkKind::SF => {
                    if finish.is_none_or(|(f, _)| x > f) {
                        finish = Some((x, Driver::Link(l.pred)));
                    }
                }
            }
        }
        let awaits = start.max(self.f.awaits_over(s, self.tree));
        let mut src = Some(s);
        if let Some((h, up_src)) = self.held_by(s, start) {
            (start, src) = (h, up_src);
            why = up_src.map_or(Driver::ProjectStart, |u| Driver::ParentSummary(self.id(u)));
        }
        if let Some((target, w)) = finish {
            let h = self.earliest_hold(s, start, target, depth);
            if h > start {
                (start, why) = (h, w);
            }
        }
        // Where the links put it (and a No Earlier Than date); then what a hard constraint makes of it.
        let natural = match t.constraint {
            Constraint::StartNoEarlierThan(cd) => start.max(start_offset(o, cd)),
            Constraint::FinishNoEarlierThan(cd) => self.earliest_hold(s, start, finish_offset(o, cd), depth),
            _ => start,
        };
        let must = matches!(t.constraint, Constraint::MustStartOn(_) | Constraint::MustFinishOn(_));
        let soft = p.options.soft_constraints;
        let held = match t.constraint {
            Constraint::StartNoLaterThan(_) | Constraint::FinishNoLaterThan(_) if soft => natural,
            Constraint::MustStartOn(cd) if soft => natural.max(start_offset(o, cd)),
            Constraint::MustFinishOn(cd) if soft => self.earliest_hold(s, natural, finish_offset(o, cd), depth).max(natural),
            Constraint::StartNoLaterThan(cd) => natural.min(start_offset(o, cd)),
            // The latest hold that finishes by the date: one before the earliest that finishes after it.
            Constraint::FinishNoLaterThan(cd) => {
                natural.min(self.earliest_hold(s, 0, finish_offset(o, cd).saturating_add(1), depth).saturating_sub(1))
            }
            Constraint::MustStartOn(cd) => start_offset(o, cd),
            Constraint::MustFinishOn(cd) => self.earliest_hold(s, 0, finish_offset(o, cd), depth),
            _ => natural,
        }
        .max(0);
        let why = if natural > start || held != natural || (must && !soft) { Driver::Constraint } else { why };
        let conflict = start > held;
        if why == Driver::ProjectStart {
            src = None;
        } else if matches!(why, Driver::Link(_) | Driver::Constraint) {
            src = Some(s);
        }
        let f = &mut self.f;
        if let Some(x) = f.awaits.get_mut(s) {
            // No later than a hard constraint lets the subtasks be.
            *x = awaits.min(held);
        }
        if let (Some(h), Some(sr), Some(w), Some(c)) = (self.hold.get_mut(s), self.source.get_mut(s), f.driver.get_mut(s), f.conflict.get_mut(s)) {
            *h = held;
            *sr = src;
            *w = why;
            *c = conflict;
        }
    }

    /// Where summary `s` finishes (its early finish offset) if its hold is `h`: the pass from its
    /// hold to its roll-up, run again. Every node there is worked out again by the pass itself
    /// before anything reads it, so nothing is left behind. None once the bounds are spent.
    fn finish_with_hold(&mut self, s: usize, h: i64, depth: u32) -> Option<i64> {
        let limit = if depth == 0 { HOLD_STEPS } else { HOLD_NESTED_STEPS };
        if depth >= HOLD_DEPTH || self.steps >= limit {
            return None;
        }
        let n = self.p.tasks.len();
        let (from, to) = (self.at.get(n + s)?.saturating_add(1), self.at.get(s)?.saturating_add(1));
        *self.hold.get_mut(s)? = h;
        self.run(from, to, depth + 1);
        self.f.ef.get(s).copied()
    }

    /// The earliest hold from `lo` on at which summary `s` finishes at `target` or later. The
    /// finish never moves earlier as the hold moves later, and at most a minute per minute, so
    /// `lo + (target − finish)` is never past the answer: jump there, then halve what is left.
    fn earliest_hold(&mut self, s: usize, mut lo: i64, target: i64, depth: u32) -> i64 {
        for _ in 0..HOLD_JUMPS {
            let Some(f) = self.finish_with_hold(s, lo, depth) else { return lo };
            if f >= target {
                return lo;
            }
            lo = lo.saturating_add(target.saturating_sub(f)).min(lo.max(target));
        }
        // From `target` on, any subtask that follows the hold finishes after it.
        let mut hi = lo.max(target);
        match self.finish_with_hold(s, hi, depth) {
            Some(f) if f >= target => {}
            _ => return hi,
        }
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.finish_with_hold(s, mid, depth) {
                Some(f) if f >= target => hi = mid,
                Some(_) => lo = mid + 1,
                None => return hi,
            }
        }
        hi
    }
}

/// A point in working time: a working-minute offset, and whether it is the start of the working
/// minute there (`true`) or the end of the one before (`false`). Both are the same working time,
/// but across a break (lunch, a night, a weekend) the start of the next working time is later on
/// the clock, so it wins a tie in `max` and loses one in `min`. A milestone shows the moment its
/// point is.
type Point = (i64, bool);

/// Each row's start and finish as points, for the moments a milestone (and a summary over one)
/// shows; a task with duration starts at the start of a working minute and finishes at the end of
/// one. A link from a finish or a finish-type constraint puts a milestone at the end of working
/// time, a link from a start or a start-type constraint at the start of it, so a milestone after a
/// task shows the task's finish and one constrained to start on a date shows that date, as in
/// Microsoft Project. The offsets are the forward pass's: only the side is worked out here.
fn moments(
    p: &Project,
    o: &Days,
    tree: &Tree,
    order: &[usize],
    es: &[i64],
    ef: &[i64],
    d: &impl Fn(usize) -> i64,
    delays: &BTreeMap<TaskId, (Moment, i64)>,
) -> (Vec<Point>, Vec<Point>) {
    let n = p.tasks.len();
    let index = RowOf::new(&p.tasks);
    let mut start: Vec<Point> = es.iter().map(|&s| (s, true)).collect();
    let mut finish: Vec<Point> = ef.iter().map(|&f| (f, false)).collect();
    let mut hold: Vec<Point> = vec![(0, true); n];
    // The latest finish each row's finish-type links (and its summaries') ask for, as a point.
    let mut due: Vec<Point> = vec![(0, false); n];
    // A start worked back from a finish is the start of a day for a task with duration.
    let back = |o: i64, side: bool, dur: i64| (o, side || dur > 0);
    for &node in order {
        let (i, is_hold) = node.checked_sub(n).map_or((node, false), |s| (s, true));
        let Some(t) = p.tasks.get(i) else { continue };
        let kids = tree.summary(i);
        if is_hold == kids.is_some() {
            // A finish-to-finish link with no lag from a moment at the start of a day (a milestone
            // there, or a finish already held to one) asks for that moment, as does a
            // start-to-finish link with no lag from a milestone there; the end of the working
            // minute before is earlier on the clock. A summary's ask reaches its subtasks.
            let mut ask = tree.parent(i).and_then(|up| due.get(up).copied()).unwrap_or((0, false));
            for l in &t.preds {
                let Some(j) = index.get(l.pred) else { continue };
                let (Some(&ps), Some(&pf)) = (start.get(j), finish.get(j)) else { continue };
                let lag = o.lag(t, l, j, (ps.0, pf.0));
                // Only with no lag: a lag or lead is working time counted from the moment, so the
                // finish it gives is the end of a working minute, as a file from M1 schedules
                // (issue #60).
                ask = ask.max(match l.kind {
                    LinkKind::FF => (o.lags.after(pf.0, lag, !pf.1), pf.1 && lag.minutes == 0),
                    LinkKind::SF => (o.lags.after(ps.0, lag, !ps.1), ps.1 && d(j) == 0 && lag.minutes == 0),
                    LinkKind::FS | LinkKind::SS => continue,
                });
            }
            if let Some(x) = due.get_mut(i) {
                *x = ask;
            }
            // A task with duration that the forward pass finishes at that moment finishes there.
            let f = ef.get(i).copied().unwrap_or(0);
            if !is_hold
                && d(i) > 0
                && ask == (f, true)
                && let Some(x) = finish.get_mut(i)
            {
                *x = ask;
            }
        }
        if let (Some(k), false) = (kids, is_hold) {
            // Roll-up: the earliest start and the latest finish of the subtasks.
            let s = k.iter().filter_map(|&c| start.get(c).copied()).min();
            let f = k.iter().filter_map(|&c| finish.get(c).copied()).max();
            if let (Some(s), Some(a)) = (s.filter(|s| Some(&s.0) == es.get(i)), start.get_mut(i)) {
                *a = s;
            }
            if let (Some(f), Some(b)) = (f.filter(|f| Some(&f.0) == ef.get(i)), finish.get_mut(i)) {
                *b = f;
            }
            continue;
        }
        if is_hold && kids.is_none() || !is_hold && d(i) > 0 {
            continue;
        }
        let dur = d(i);
        let mut m: Point = (0, true);
        for l in &t.preds {
            let Some(j) = index.get(l.pred) else { continue };
            let (Some(&ps), Some(&pf)) = (start.get(j), finish.get(j)) else { continue };
            let lag = o.lag(t, l, j, (ps.0, pf.0));
            let (pf, ps) = (o.lags.point(pf.0, lag, pf.1), o.lags.point(ps.0, lag, ps.1));
            m = m.max(match l.kind {
                LinkKind::FS => pf,
                LinkKind::SS => ps,
                LinkKind::FF => back(pf.0 - dur, pf.1, dur),
                LinkKind::SF => back(ps.0 - dur, ps.1, dur),
            });
        }
        if let Some(&h) = tree.parent(i).and_then(|up| hold.get(up)) {
            m = m.max(h);
        }
        let on = |cd: ConstraintDate| (start_offset(o, cd), true);
        let by = |cd: ConstraintDate| {
            let k = finish_offset(o, cd);
            // A milestone asked for at the start of working time is there, not at the end before it.
            let opens = |minute| moment_at(o.lags.line, o.start, k, true) == Some(Moment { date: cd.date, minute });
            back(k - dur, dur == 0 && cd.minute.is_some_and(opens), dur)
        };
        m = match if is_hold { t.constraint } else { early_constraint(p, t) } {
            Constraint::StartNoEarlierThan(cd) => m.max(on(cd)),
            Constraint::FinishNoEarlierThan(cd) => m.max(by(cd)),
            Constraint::StartNoLaterThan(cd) => m.min(on(cd)),
            Constraint::FinishNoLaterThan(cd) => m.min(by(cd)),
            Constraint::MustStartOn(cd) => on(cd),
            Constraint::MustFinishOn(cd) => by(cd),
            _ => m,
        };
        if m.0 < 0 {
            m = (0, true);
        }
        if is_hold {
            if let Some(h) = hold.get_mut(i) {
                *h = m;
            }
            continue;
        }
        // A milestone: where the forward pass put it, on the side of the day worked out here.
        let at = es.get(i).copied().unwrap_or(0);
        // One delayed in calendar time is there if that is the end of the day's work, else at the
        // next start of work.
        let late = delays.get(&t.id).filter(|_| t.leveling_elapsed).is_some_and(|(from, minutes)| {
            let after = |start| moment_at(o.lags.line, o.start, at, start).map(|m| crate::level::minutes_between(*from, m));
            after(true) == Some(*minutes) && after(false) != Some(t.leveling_delay)
        });
        // One with an actual or typed date is on the side that date is.
        let m = match o.entered.get(&i) {
            Some((g, _)) => (at, moment_at(o.lags.line, o.start, at, false) != Some(*g)),
            None if m.0 == at => m,
            None => (at, late),
        };
        if let (Some(a), Some(b)) = (start.get_mut(i), finish.get_mut(i)) {
            (*a, *b) = (m, m);
        }
    }
    (start, finish)
}

/// The tasks worked on resource calendars: those with a work assignment whose resource has a
/// calendar of its own ([`crate::ResourceCalendar`]). Each assignment of such a task is worked
/// on its resource's calendar from the task's start, for its own duration; the task spans its
/// earliest assignment's start to its latest's finish, as Microsoft Project does. A task with a
/// calendar of its own is worked in the time it shares with each resource, or on it alone (see
/// [`Worked`]; its Ignore Resource Calendar field is No by default:
/// <https://support.microsoft.com/en-us/project/ignore-resource-calendar-task-field>). A resource
/// may work outside the project calendar's working time, so the forward and backward passes count
/// offsets on the plan's working time ([`plan_time`]), which holds every minute any of these
/// calendars works, and see the span as the working time it covers there. Other tasks, those
/// without resources included, are worked on the project calendar: when that is the plan's
/// working time (no resource works outside it, as in most plans) as plain offsets, else walked on
/// it like an assignment, so a Saturday only a resource works never counts for them.
///
/// No calendar is copied: the project calendar is indexed once ([`Counted`]) and each resource
/// on such a task adds only its own days ([`ResView`]). A resource left with no working weekday
/// (a project-calendar edit refuses that, but a file may hold it) is worked on the project
/// calendar instead, so the plan keeps its dates.
struct Crews<'a> {
    /// The project start: counts of working minutes run from it.
    r: Date,
    /// The project calendar.
    base: &'a Counted<'a>,
    /// The plan's working time, which the offsets count: `base` unless a resource works outside it.
    line: &'a Counted<'a>,
    /// The resource calendars in use.
    views: Vec<ResView<'a>>,
    /// By row: each walk's calendar (an index into `views`, `None` for the project calendar), its
    /// duration and its resource (`None` for the task itself, on the project calendar); `None`
    /// for a task counted as plain offsets. The walks are in `crew`, row by row: one list, as a
    /// plan can have a million assignments, and a list for each task is a lot more memory to fill.
    rows: Vec<Option<Range<usize>>>,
    crew: Vec<(usize, Crew)>,
    /// What `fwd` and `back` worked out, by row and offset: the finish-type hold searches ask
    /// the same again and again. Only looked up, never iterated, so the dates stay the same.
    fwd_memo: RefCell<HashMap<(usize, i64), Option<(i64, i64)>>>,
    back_memo: RefCell<HashMap<(usize, i64), Option<i64>>>,
    /// Each row's latest walk and the offset it started from: the final dates reuse it rather
    /// than walking the task again.
    last: RefCell<Vec<Option<(i64, Walk)>>>,
}

/// Most walks remembered, each way: a hostile plan's hold searches can't grow the memo without
/// bound. Past it walks are worked out again, to the same answer.
const MAX_MEMO: usize = 200_000;

/// A task worked on its resources' calendars: when it starts and finishes, and each assignment.
struct Walk {
    start: Moment,
    finish: Moment,
    each: Vec<(ResourceId, Moment, Moment)>,
}

/// One walk of a task on its resources' calendars: its calendar, the minutes from the task's start
/// to its own and to its finish, its resource.
type Crew = (Option<usize>, i64, i64, Option<ResourceId>);

/// Whether an assignment is worked on its resource's calendar when it has one: it does work (one
/// at 0% holds nothing, as for the task's duration).
pub(crate) fn works(a: &crate::Assignment) -> bool {
    matches!(a.units, Units::Work(_)) && a.work > 0 && a.duration > 0
}

impl<'a> Crews<'a> {
    /// `line` is the plan's working time; when it isn't `base` (`walk_all`), every task with
    /// duration is walked.
    /// A complete task (`done`) runs between its actual dates, so it is never walked.
    fn of(
        p: &'a Project,
        tree: &Tree,
        worked: &'a Worked<'a>,
        base: &'a Counted<'a>,
        line: &'a Counted<'a>,
        walk_all: bool,
        done: &[bool],
    ) -> Crews<'a> {
        let n = p.tasks.len();
        let mut rows: Vec<Option<Range<usize>>> = vec![None; n];
        let mut crew: Vec<(usize, Crew)> = Vec::new();
        let mut views = Vec::new();
        if !worked.each().is_empty() {
            views = worked.each().iter().map(|c| ResView::new(base, c)).collect();
            crew.reserve_exact(p.assignments.len());
            let index = RowOf::new(&p.tasks);
            // A task's assignments are mostly together.
            let mut last: Option<(TaskId, Option<(usize, &crate::Task)>)> = None;
            for a in p.assignments.iter().filter(|a| works(a)) {
                let found =
                    last.filter(|(id, _)| *id == a.task).map_or_else(|| index.get(a.task).and_then(|i| Some((i, p.tasks.get(i)?))), |(_, x)| x);
                last = Some((a.task, found));
                let Some((i, t)) = found else { continue };
                if tree.summary(i).is_some() {
                    continue;
                }
                let (wait, span) = (t.resumes_after(a.offset().min(MAX_MINUTES)), t.with_splits(a.span().clamp(0, MAX_MINUTES)));
                crew.push((i, (worked.index(t, Some(a.resource)), wait, span, Some(a.resource))));
            }
            // Each task's together, in the order they have in the plan.
            if !crew.is_sorted_by_key(|(i, _)| *i) {
                crew.sort_by_key(|(i, _)| *i);
            }
            let mut from = 0;
            for of_row in crew.chunk_by(|a, b| a.0 == b.0) {
                let to = from + of_row.len();
                // All on the project calendar: plain offsets do.
                if let Some((i, _)) = of_row.first()
                    && of_row.iter().any(|(_, (c, ..))| c.is_some())
                    && let Some(row) = rows.get_mut(*i)
                {
                    *row = Some(from..to);
                }
                from = to;
            }
            let mut has = vec![false; n];
            for (i, _) in &crew {
                has.get_mut(*i).into_iter().for_each(|x| *x = true);
            }
            for (i, ((row, t), has)) in rows.iter_mut().zip(&p.tasks).zip(has).enumerate() {
                if !has
                    && tree.summary(i).is_none()
                    && t.duration > 0
                    && let Some(c) = worked.index(t, None)
                {
                    // No resource works on it: the task on its own calendar.
                    crew.push((i, (Some(c), 0, t.with_splits(t.duration.clamp(0, MAX_MINUTES)), None)));
                    *row = Some(crew.len() - 1..crew.len());
                }
            }
        }
        if walk_all {
            for (i, t) in p.tasks.iter().enumerate() {
                if let Some(row) = rows.get_mut(i).filter(|r| r.is_none() && tree.summary(i).is_none() && t.duration > 0) {
                    crew.push((i, (None, 0, t.with_splits(t.duration.clamp(0, MAX_MINUTES)), None)));
                    *row = Some(crew.len() - 1..crew.len());
                }
            }
        }
        for (row, _) in rows.iter_mut().zip(done).filter(|(_, d)| **d) {
            *row = None;
        }
        let last = RefCell::new(rows.iter().map(|_| None).collect());
        Crews { r: p.start, base, line, views, rows, crew, fwd_memo: RefCell::default(), back_memo: RefCell::default(), last }
    }

    fn has(&self, i: usize) -> bool {
        self.rows.get(i).is_some_and(Option::is_some)
    }

    fn crew(&self, i: usize) -> Option<&[(usize, Crew)]> {
        self.crew.get(self.rows.get(i)?.clone()?)
    }

    /// `f` on calendar `c`: a resource's view, or the project calendar.
    fn on<R>(&self, c: Option<usize>, f: impl FnOnce(&dyn Work) -> R) -> R {
        match c.and_then(|k| self.views.get(k)) {
            Some(view) => f(&OnProject { base: self.base, view }),
            None => f(self.base),
        }
    }

    /// Row `i` from offset `s` on its resources' calendars: `None` for a task counted as plain
    /// offsets; an error naming the resource whose calendar has no working time left (`None`:
    /// the project calendar's).
    fn walk(&self, i: usize, s: i64) -> Option<Result<Walk, Option<ResourceId>>> {
        let crew = self.crew(i)?;
        let Some(from) = moment_at(self.line, self.r, s, true) else { return Some(Err(None)) };
        let mut w = Walk { start: from, finish: from, each: Vec::with_capacity(crew.len()) };
        for (k, &(_, (c, wait, dur, r))) in crew.iter().enumerate() {
            let span = self.on(c, |cal| {
                // One count to the day it starts from; the rest is a few days' scan.
                let (day, at) = counts_to(cal, self.r, from);
                let first = moment_from(cal, self.r, from.date, day, at, true)?;
                let a = if wait > 0 { moment_from(cal, self.r, from.date, day, at.saturating_add(wait), true)? } else { first };
                Some((first, a, moment_from(cal, self.r, from.date, day, at.saturating_add(dur), false)?))
            });
            // A resource that waits leaves the task's start where it is.
            let Some((first, a, b)) = span else { return Some(Err(r)) };
            if k == 0 {
                (w.start, w.finish) = (first, b);
            }
            w.start = w.start.min(first);
            w.finish = w.finish.max(b);
            if let Some(r) = r {
                w.each.push((r, a, b));
            }
        }
        Some(Ok(w))
    }

    /// Row `i`'s early start and finish offsets from `s`, if it is on its resources' calendars.
    fn fwd(&self, i: usize, s: i64) -> Option<(i64, i64)> {
        self.crew(i)?;
        if let Some(known) = self.fwd_memo.borrow().get(&(i, s)) {
            return *known;
        }
        let worked = self.fwd_walk(i, s);
        let mut memo = self.fwd_memo.borrow_mut();
        if memo.len() < MAX_MEMO {
            memo.insert((i, s), worked);
        }
        worked
    }

    fn fwd_walk(&self, i: usize, s: i64) -> Option<(i64, i64)> {
        let w = self.walk(i, s)?.ok()?;
        let es = count_to(self.line, self.r, w.start).max(s);
        let ef = count_to(self.line, self.r, w.finish).max(es);
        if let Some(slot) = self.last.borrow_mut().get_mut(i) {
            *slot = Some((s, w));
        }
        Some((es, ef))
    }

    /// Row `i`'s walk from offset `s` for its final dates: the one the forward pass made from
    /// there, if it was the last it made, or a new one.
    fn final_walk(&self, i: usize, s: i64) -> Option<Result<Walk, Option<ResourceId>>> {
        self.crew(i)?;
        let kept = self.last.borrow_mut().get_mut(i).and_then(Option::take);
        match kept {
            Some((from, w)) if from == s => Some(Ok(w)),
            _ => self.walk(i, s),
        }
    }

    /// Where row `i` starts to finish at offset `f`, worked back on its resources' calendars:
    /// each assignment ends by then, and the earliest start is the task's.
    fn back(&self, i: usize, f: i64) -> Option<i64> {
        self.crew(i)?;
        if let Some(known) = self.back_memo.borrow().get(&(i, f)) {
            return *known;
        }
        let worked = self.back_walk(i, f);
        let mut memo = self.back_memo.borrow_mut();
        if memo.len() < MAX_MEMO {
            memo.insert((i, f), worked);
        }
        worked
    }

    /// Before the project start there is no calendar to walk: offsets there count plain working
    /// minutes, as for a task without resources (`lf - d`) and for lags. So an assignment whose
    /// walk back runs past offset 0 starts as many minutes before it as it has left to work, and
    /// a finish at or before offset 0 starts its whole duration before that: late dates, and so
    /// negative slack, that don't depend on whether a resource has a calendar of its own.
    fn back_walk(&self, i: usize, f: i64) -> Option<i64> {
        let crew = self.crew(i)?;
        let to = if f > 0 { Some(moment_at(self.line, self.r, f, false)?) } else { None };
        let mut start: Option<i64> = None;
        for &(_, (c, _, dur, _)) in crew {
            let a = match to {
                None => f.saturating_sub(dur),
                Some(to) => self.on(c, |cal| {
                    let (day, at) = counts_to(cal, self.r, to);
                    let k = at.saturating_sub(dur);
                    if k < 0 { Some(k) } else { moment_from(cal, self.r, to.date, day, k, true).map(|m| count_to(self.line, self.r, m)) }
                })?,
            };
            start = Some(start.map_or(a, |s| s.min(a)));
        }
        start
    }
}

/// The error for a schedule that runs off a resource's calendar.
fn off_calendar(p: &Project, r: ResourceId) -> ModelError {
    let name = p.resource(r).map_or_else(|_| r.to_string(), |r| r.name.clone());
    ModelError::Invalid(format!("{name}'s calendar has no working time left for its work (no working days, or past year 9999)"))
}

pub fn schedule(p: &Project) -> Result<Schedule, ModelError> {
    let (mut out, held) = dates_and_waits(p, false)?;
    crate::tracking::track(held.as_ref().unwrap_or(p), &crate::Outline::of(p), &mut out);
    Ok(out)
}

/// [`schedule`], without a copy of the plan when tasks in progress wait: the breaks they get are put
/// in `p` itself, and taken out again whatever happens.
pub fn schedule_own(p: &mut Project) -> Result<Schedule, ModelError> {
    match dates_once(p, None, false, false)? {
        Once::Dates(mut out) => {
            crate::tracking::track(p, &crate::Outline::of(p), &mut out);
            Ok(*out)
        }
        Once::Waits(waits, same) => {
            let mut lent = Lent { p, was: BTreeMap::new() };
            let mut out = with_waits(lent.p, waits, same, &mut lent.was, false)?;
            crate::tracking::track(lent.p, &crate::Outline::of(lent.p), &mut out);
            Ok(out)
        }
    }
}

/// A plan whose tasks have breaks for a while: their own splits, by row, are put back when it goes.
struct Lent<'a> {
    p: &'a mut Project,
    was: BTreeMap<usize, Vec<crate::Split>>,
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        for (row, splits) in std::mem::take(&mut self.was) {
            if let Some(t) = self.p.tasks.get_mut(row) {
                t.splits = splits;
            }
        }
    }
}

/// [`schedule`] without the tracking values (amounts, variance, summary progress): the dates
/// alone, for levelling's rounds, which read only dates and assignments.
pub(crate) fn schedule_dates(p: &Project) -> Result<Schedule, ModelError> {
    dates_and_waits(p, false).map(|(out, _)| out)
}

/// [`Schedule::elapsed_delays`], of the delays of working time too.
pub(crate) fn delays_in_calendar_time(p: &Project) -> Result<BTreeMap<TaskId, (Moment, i64)>, ModelError> {
    dates_and_waits(p, true).map(|(out, _)| out.elapsed_delays)
}

/// The dates, and the plan with the breaks its tasks in progress get ([`Project::with_waits`]) if
/// any do.
fn dates_and_waits(p: &Project, record: bool) -> Result<(Schedule, Option<Project>), ModelError> {
    let (waits, same) = match dates_once(p, None, false, record)? {
        Once::Dates(out) => return Ok((*out, None)),
        Once::Waits(w, same) => (w, same),
    };
    let mut held = p.clone();
    let out = with_waits(&mut held, waits, same, &mut BTreeMap::new(), record)?;
    Ok((out, Some(held)))
}

/// The dates with these breaks, put in `held`; `was` gets the splits each task had before.
fn with_waits(
    held: &mut Project,
    mut waits: Vec<(usize, i64)>,
    mut same: Box<Same>,
    was: &mut BTreeMap<usize, Vec<crate::Split>>,
    record: bool,
) -> Result<Schedule, ModelError> {
    // Once more with the breaks as splits; and, on resources' calendars, for each such task in
    // turn that waits on another.
    // lean: at most 50 of those in a row, fewer on a very large plan; the forward pass can walk a
    // crew through a break if longer chains turn up.
    let size = held.tasks.len().saturating_add(held.assignments.len()).max(1);
    let rounds = (WAIT_BUDGET / size).clamp(3, 50);
    let mut splits = BTreeMap::new();
    let mut round = 1;
    loop {
        for (row, gap) in waits {
            if let Some(t) = held.tasks.get_mut(row) {
                was.entry(row).or_insert_with(|| t.splits.clone());
                t.rest_after(gap);
                splits.insert(t.id, t.splits.clone());
            }
        }
        match dates_once(held, Some(same), round >= rounds, record)? {
            Once::Dates(mut out) => {
                out.waits = splits;
                return Ok(*out);
            }
            Once::Waits(w, s) => (waits, same) = (w, s),
        }
        round += 1;
    }
}

/// Tasks and assignments scheduled again, in all, for tasks in progress that wait.
const WAIT_BUDGET: usize = 2_000_000;

/// What scheduling once comes to.
enum Once {
    Dates(Box<Schedule>),
    /// No dates yet: the rows of tasks in progress whose remaining work a late predecessor holds
    /// longer than their splits do, with how long the break has to be.
    Waits(Vec<(usize, i64)>, Box<Same>),
}

/// What a break in a task in progress doesn't change, for scheduling again.
struct Same {
    tree: Tree,
    order: Vec<usize>,
    index: RowOf,
    pins: Vec<Option<Pin>>,
}

/// The dates, or as soon as they are known the waits that would change them. `last`: the dates
/// whatever waits. `same`: from scheduling the plan before, with other breaks.
fn dates_once(p: &Project, same: Option<Box<Same>>, last: bool, record: bool) -> Result<Once, ModelError> {
    let (tree, known) = match same {
        Some(s) => (s.tree, Some((s.order, s.index, s.pins))),
        None => (Tree::of(p), None),
    };
    let marked = p.inactive_rows();
    // Links go through an inactive task, which still follows its own.
    let view = p.through_inactive(&tree.inactive)?;
    let p = view.as_ref();
    let (order, index, known) = match known {
        Some((order, index, pins)) => (order, index, Some(pins)),
        None => (order_with(p, &tree)?, RowOf::new(&p.tasks), None),
    };
    let base = Counted::new(&p.calendar);
    let worked = Worked::of(p, |i| tree.summary(i).is_none())?;
    // The plan's working time: the project calendar, unless a resource or a task works outside it.
    let outside: Vec<&crate::ResourceCalendar> = worked.each().iter().map(AsRef::as_ref).filter(|c| !c.within(&p.calendar)).collect();
    let plan = plan_time(&p.calendar, &outside);
    let plan = plan.as_ref().map(Counted::new);
    let line = plan.as_ref().unwrap_or(&base);
    let lags = Lags { r: p.start, line, project: plan.as_ref().map(|_| &base) };
    let o = &Days { record, ..Days::of(p, &tree, lags) };
    let n = p.tasks.len();
    let summary = |i: usize| tree.summary(i);
    // Actual dates pin the tasks that have them (a summary's own are not read): offsets on the
    // plan's working time, never before the project start nor past the longest duration.
    let pins: Vec<Option<Pin>> = known.unwrap_or_else(|| {
        p.tasks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let leaf = summary(i).is_none();
                // One of an inserted plan is at its dates there, under way or not.
                let there = t.is_inserted() && t.manual.is_some() && t.actual_finish.is_none();
                let Some(a) = t.actual_start.filter(|_| leaf && !there) else {
                    let m = t.manual?;
                    let at = |m: Moment| count_to(line, p.start, m).clamp(0, MAX_MINUTES);
                    let finish = m.finish.map(at);
                    return match (m.start.map(at), finish) {
                        (Some(start), Some(f)) => Some(Pin { start, finish: Some(f.max(start)), manual: true }),
                        (Some(start), None) if leaf => Some(Pin { start, finish: None, manual: true }),
                        (None, Some(f)) if leaf => {
                            Some(Pin { start: f.saturating_sub(t.with_splits(t.duration)).max(0), finish: None, manual: true })
                        }
                        _ => None,
                    };
                };
                let start = count_to(line, p.start, a).clamp(0, MAX_MINUTES);
                let finish = t.actual_finish.map(|f| count_to(line, p.start, f).clamp(start, MAX_MINUTES));
                Some(Pin { start, finish, manual: false })
            })
            .collect()
    });
    // The longest work assignment of each task, the first of equals; only wanted for tasks with a
    // break, or that may get one.
    let mut longest: HashMap<TaskId, (i64, ResourceId)> = HashMap::new();
    if p.tasks.iter().any(|t| !t.splits.is_empty() || t.can_wait()) {
        for a in p.assignments.iter().filter(|a| works(a)) {
            let e = longest.entry(a.task).or_insert((a.span(), a.resource));
            if a.span() > e.0 {
                *e = (a.span(), a.resource);
            }
        }
    }
    // The working time a task's breaks are counted in.
    let breaks_on = |t: &Task| p.working_time_for(t, longest.get(&t.id).and_then(|(_, r)| p.resource(*r).ok()));
    // The project calendar's is counted already.
    let counted = |time: &Cow<'_, Calendar>, f: &dyn Fn(&dyn Work) -> Option<i64>| match time {
        Cow::Borrowed(c) if std::ptr::eq(*c, &p.calendar) => f(&base),
        c => f(c.as_ref()),
    };
    // The rows with links of their own or over them. A summary comes before its subtasks.
    let mut linked: Vec<bool> = p.tasks.iter().map(|t| !t.preds.is_empty()).collect();
    for i in 0..n {
        if let (Some(true), Some(x)) = (tree.parent(i).and_then(|up| linked.get(up).copied()), linked.get_mut(i)) {
            *x = true;
        }
    }
    // Where the remaining work of each task in progress starts, when it may wait for a predecessor.
    let resumes = |i: usize, t: &Task| -> Option<i64> {
        linked.get(i).filter(|x| **x)?;
        let a = t.actual_start.filter(|_| t.can_wait() && !p.options.whole_in_progress && summary(i).is_none() && !tree.inactive(i))?;
        let time = breaks_on(t);
        counted(&time, &|time| {
            let k = count_to(time, a.date, a).saturating_add(t.resumes_after(t.actual_duration));
            Some(count_to(line, p.start, moment_at(time, a.date, k, true)?).clamp(0, MAX_MINUTES))
        })
    };
    let rests: Vec<Option<i64>> = p.tasks.iter().enumerate().map(|(i, t)| resumes(i, t)).collect();
    let done: Vec<bool> = pins.iter().map(|x| x.is_some_and(|x| x.finish.is_some() && !x.manual)).collect();
    // Between two dates given: complete, or typed.
    let fixed: Vec<bool> = pins.iter().map(|x| x.is_some_and(|x| x.finish.is_some())).collect();
    // A complete task lasts from its actual start to its actual finish.
    let dur: Vec<i64> = p
        .tasks
        .iter()
        .zip(&pins)
        .map(|(t, pin)| match pin {
            Some(Pin { start, finish: Some(f), .. }) => f - start,
            _ => t.with_splits(t.duration.clamp(0, MAX_MINUTES)),
        })
        .collect();
    let crews = Crews::of(p, &tree, &worked, &base, line, plan.is_some(), &fixed);
    // The finish the late dates count back from: the latest of the tasks not yet complete, so a
    // complete task's finish drives nothing (all of them when every task is complete).
    // Nor does an inactive one.
    let aside: Vec<bool> = done.iter().enumerate().map(|(i, d)| *d || tree.inactive(i)).collect();
    let any_done = aside.contains(&true);
    // A project scheduled from its finish counts back from that, or from later work it can't avoid.
    let least = p.finish.map_or(0, |f| finish_offset(o, f));
    let end_of = |fw: &Forward| -> i64 {
        let live = fw.ef.iter().zip(&aside).filter(|(_, d)| !**d).map(|(f, _)| *f).max();
        let end = if any_done { live.unwrap_or_else(|| fw.ef.iter().copied().max().unwrap_or(0)) } else { fw.ef.iter().copied().max().unwrap_or(0) };
        end.max(least)
    };

    // Forward and backward passes; again with each As Late As Possible task held at its late
    // start, if there are any (see the module notes).
    //
    // A lag on the clock, or on a task's own calendar, counts from the side of the night a
    // milestone is on, which the pass before has worked out: again until none that one counts
    // from changes sides.
    let mut lagged: Vec<usize> = Vec::new();
    for t in &p.tasks {
        let counts = |l: &&crate::Link| l.lag != 0 && (l.lag_unit.is_elapsed() || t.calendar.is_some());
        lagged.extend(t.preds.iter().filter(counts).filter_map(|l| index.get(l.pred)));
    }
    let pass = |alap: &[Option<i64>]| -> Forward {
        let mut fw = forward(p, o, &tree, &order, &dur, &crews, alap, &pins, &rests, Vec::new());
        let mut steps = fw.steps;
        for _ in 0..SIDE_ROUNDS {
            if lagged.is_empty() || steps > HOLD_STEPS {
                break;
            }
            let span = |i: usize| fw.ef.get(i).copied().unwrap_or(0) - fw.es.get(i).copied().unwrap_or(0);
            let d = |i: usize| if summary(i).is_some() || crews.has(i) { span(i) } else { dur.get(i).copied().unwrap_or(0) };
            let (s, f) = moments(p, o, &tree, &order, &fw.es, &fw.ef, &d, &fw.delays);
            let sides: Vec<(bool, bool)> = s.iter().zip(&f).map(|(s, f)| (s.1, f.1)).collect();
            if lagged.iter().all(|&j| sides.get(j) == Some(fw.sides.get(j).unwrap_or(&(true, false)))) {
                break;
            }
            fw = forward(p, o, &tree, &order, &dur, &crews, alap, &pins, &rests, sides);
            steps = steps.saturating_add(fw.steps);
        }
        fw
    };
    let mut fw = pass(&[]);
    let any_alap = p.tasks.iter().enumerate().any(|(i, t)| t.constraint == Constraint::AsLateAsPossible && summary(i).is_none());
    // A break up to where the links let the rest start.
    let waits_in = |fw: &Forward| -> Vec<(usize, i64)> {
        let wait = |(i, t): (usize, &Task)| {
            let (rest, a) = (rests.get(i).copied().flatten()?, t.actual_start?);
            let from = fw.rest_from(t, i, o, &index, &tree);
            if from <= rest {
                return None;
            }
            let time = breaks_on(t);
            let gap = counted(&time, &|time| {
                let at = |m: Moment| count_to(time, a.date, m);
                let stop = at(a).saturating_add(t.with_splits(t.actual_duration));
                Some(moment_at(line, p.start, from, true).map_or(0, |m| at(m).saturating_sub(stop)).min(MAX_MINUTES))
            })?;
            (gap > t.rests_for()).then_some((i, gap))
        };
        p.tasks.iter().enumerate().filter_map(wait).collect()
    };
    if !any_alap && !last {
        let waits = waits_in(&fw);
        if !waits.is_empty() {
            return Ok(Once::Waits(waits, Box::new(Same { tree, order, index, pins })));
        }
    }
    let mut end = end_of(&fw);
    let mut late = backward(p, o, &tree, &order, &index, &crews, &dur, &fw, end, false, &pins, &rests);
    // Where each As Late As Possible task is held: its late start, held by its summaries' start-type
    // successors too.
    let holds = |fw: &Forward, end: i64| -> Vec<Option<i64>> {
        let late = backward(p, o, &tree, &order, &index, &crews, &dur, fw, end, true, &pins, &rests);
        p.tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.constraint == Constraint::AsLateAsPossible && summary(i).is_none()).then(|| late.ls.get(i).copied().unwrap_or(0)))
            .collect()
    };
    // The finish with the waits that show only once they are splits (see `forward`): a held task
    // that can't start just then goes on later, and what waits for it with it.
    let waited_end = |fw: &Forward, end: i64| -> i64 {
        let wait = |(i, t): (usize, &Task)| {
            let rest = rests.get(i).copied().flatten().filter(|_| crews.has(i))?;
            let from = fw.rest_from(t, i, o, &index, &tree);
            Some(fw.ef.get(i)?.saturating_add(from.saturating_sub(rest).max(0)))
        };
        p.tasks.iter().enumerate().filter_map(wait).max().map_or(end, |w| w.max(end))
    };
    if any_alap {
        let asap_end = end;
        let asap_waited = waited_end(&fw, end);
        let mut alap = holds(&fw, end);
        for _ in 0..ALAP_ROUNDS {
            fw = pass(&alap);
            end = end_of(&fw);
            let next = holds(&fw, end);
            if next == alap {
                break;
            }
            alap = next;
        }
        // Last resort: holds that would make the project finish later (a plan the rules above
        // don't settle) give way, and every task is scheduled as soon as possible.
        if end > asap_end || waited_end(&fw, end) > asap_waited {
            fw = pass(&[]);
            end = asap_end;
        }
        late = backward(p, o, &tree, &order, &index, &crews, &dur, &fw, end, false, &pins, &rests);
    }
    if any_alap && !last {
        let waits = waits_in(&fw);
        if !waits.is_empty() {
            return Ok(Once::Waits(waits, Box::new(Same { tree, order, index, pins })));
        }
    }
    // Every offset shown, a complete task's finish included.
    let last_off = fw.ef.iter().copied().max().unwrap_or(0).max(end);
    let Forward { es, ef, early, conflict, driver, held, delays, .. } = fw;
    let Late { lf, ls, dur } = late;
    let d = |i: usize| dur.get(i).copied().unwrap_or(0);

    let bad = || ModelError::Invalid("the schedule runs off the calendar (no working days, or past year 9999)".into());
    // Every offset used is in 0..=end, or up to a Must date where links win; one walk of the
    // calendar serves them all.
    let reach = lf.iter().chain(&ls).copied().max().unwrap_or(0).max(last_off);
    let days = |to| line.cal.working_days(p.start, to, MAX_CALENDAR_DAYS);
    let clock = Clock { cal: line.cal, days: days(reach).or_else(|| days(last_off)).ok_or_else(bad)? };
    let day = |off: i64| clock.date(off).ok_or_else(bad);
    // Slack and a summary's duration are working time on the project calendar: an offset on the
    // plan's working time as a count there (the same when they are one; before the start, as is).
    let on_project = |off: i64, start: bool| -> i64 {
        match lags.project {
            Some(pc) if off > 0 => clock.moment((off, start)).map_or(off, |m| count_to(pc, p.start, m)),
            _ => off,
        }
    };
    // A task occupying [s, f) working minutes ends in minute f-1. A milestone at offset s is the
    // end of minute s-1 (it sits on its predecessor's finish) or the start of minute s (a
    // start-type constraint's date), as in Microsoft Project: see `moments`.
    let last = |s: i64, f: i64| day(if f > s { f - 1 } else { s - 1 });
    let (start_m, finish_m) = moments(p, o, &tree, &order, &es, &ef, &d, &delays);
    let free = free_finishes(p, o, &tree, &index, &es, &ef, &d, &done, end, &rests);
    let mut tasks = HashMap::with_capacity(n);
    let mut assignments = Vec::with_capacity(crews.crew.len());
    let mut segments = BTreeMap::new();
    // What counts to the project finish: every active task's.
    let counted = (0..n).filter(|&i| !tree.inactive(i)).filter_map(|i| ef.get(i).copied()).max().unwrap_or(0);
    let mut finish_all = last(0, if tree.inactive.contains(&true) { counted } else { last_off })?;
    let critical_slack = i64::from(p.options.critical_slack).saturating_mul(p.options.day());
    for (i, t) in p.tasks.iter().enumerate() {
        let (s, f, lfi) = (es.get(i).copied().unwrap_or(0), ef.get(i).copied().unwrap_or(0), lf.get(i).copied().unwrap_or(end));
        let ls = ls.get(i).copied().unwrap_or(lfi - d(i));
        // Roll-up: a summary takes the tighter of its start and finish slack.
        let slack = if summary(i).is_some() {
            (on_project(ls, true) - on_project(s, true)).min(on_project(lfi, false) - on_project(f, false))
        } else {
            on_project(ls, true) - on_project(early.get(i).copied().unwrap_or(s), true)
        };
        let first = |o: i64| if d(i) == 0 { day(o - 1) } else { day(o) };
        let (sm, fm) = (start_m.get(i).copied().unwrap_or((s, d(i) > 0)), finish_m.get(i).copied().unwrap_or((f, false)));
        let (start_at, finish_at) = match crews.final_walk(i, held.get(i).copied().unwrap_or(s)) {
            // On its resources' calendars: its earliest assignment's start to its latest's finish.
            Some(Ok(w)) => {
                for (r, a, b) in w.each {
                    assignments.push(((t.id, r), (a, b)));
                }
                // A finish a link holds to a moment at the start of a day is that moment, as for
                // a task on the project calendar (see `moments`): the same working minute, so the
                // same offset, on the side the link asks for.
                let finish = if fm.1 && fm.0 == f { clock.moment(fm).ok_or_else(bad)?.max(w.finish) } else { w.finish };
                (w.start, finish)
            }
            Some(Err(Some(r))) => return Err(off_calendar(p, r)),
            Some(Err(None)) => return Err(bad()),
            None => (clock.moment(sm).ok_or_else(bad)?, clock.moment(fm).ok_or_else(bad)?),
        };
        // A pinned task starts (and a complete one finishes) exactly when it really did.
        let leaf = summary(i).is_none();
        let pinned = pins.get(i).copied().flatten().is_some();
        let complete = done.get(i).copied().unwrap_or(false);
        // One manually scheduled shows the dates typed, whatever the working time.
        let typed = t.manual.filter(|_| pins.get(i).copied().flatten().is_some_and(|x| x.manual));
        let start_at = match typed {
            Some(m) => m.start.unwrap_or(start_at),
            None if pinned => t.actual_start.unwrap_or(start_at),
            None => start_at,
        };
        let entered = typed.and_then(|m| m.start.and(m.finish)).or(t.actual_finish.filter(|_| complete));
        let finish_at = match entered {
            Some(f) => f.max(start_at),
            // A started milestone is a moment: its actual start.
            None if pinned && d(i) == 0 => start_at,
            None => finish_at.max(start_at),
        };
        let complete_through = if !leaf || t.actual_duration <= 0 {
            None
        } else if complete {
            Some(finish_at)
        } else {
            let k = t.with_splits(t.actual_duration);
            let at = |w: &dyn Work| moment_at(w, p.start, count_to(w, p.start, start_at).saturating_add(k), false);
            let m = match crews.crew(i) {
                Some(crew) => crew.iter().filter_map(|(_, (c, ..))| crews.on(*c, at)).max(),
                None => at(&base),
            };
            m.map(|m| m.clamp(start_at, finish_at))
        };
        if leaf && !t.splits.is_empty() {
            // On the calendar of its longest assignment, else its own; a finished task's too, which
            // has no crew.
            let longest = worked.index(t, longest.get(&t.id).map(|(_, r)| *r));
            // Counted from its own first day: it can have started before the project does.
            let day = start_at.date;
            let parts: Vec<(Moment, Moment)> = t
                .stretches()
                .into_iter()
                .filter_map(|(a, b)| {
                    if b == 0 {
                        return Some((start_at, start_at));
                    }
                    let at = |k: i64, start: bool| {
                        crews.on(longest, |w: &dyn Work| moment_at(w, day, count_to(w, day, start_at).saturating_add(k), start))
                    };
                    let (a, b) = (at(a, true)?.clamp(start_at, finish_at), at(b, false)?.clamp(start_at, finish_at));
                    (a < b).then_some((a, b))
                })
                .collect();
            if parts.len() > 1 {
                segments.insert(t.id, parts);
            }
        }
        let finish = finish_at.date;
        if !tree.inactive(i) {
            finish_all = finish_all.max(finish);
        }
        // A milestone at the start of its day has its late dates there too when they are its
        // early ones (no slack; a summary of such milestones too) or a start-type constraint's
        // date holds them.
        let late_on_day = d(i) == 0
            && ((lfi == s && sm.1)
                || (summary(i).is_none()
                    && matches!(t.constraint, Constraint::StartNoLaterThan(cd) | Constraint::MustStartOn(cd) if lfi == start_offset(o, cd))));
        let (late_start, late_finish) = if late_on_day { (day(lfi)?, day(lfi)?) } else { (first(ls)?, last(ls, lfi)?) };
        // Slack counts on the project calendar, so a late start before the early one only by
        // time outside it (a Saturday morning a resource works) is no slack, not negative: the
        // late dates are then the early ones, never before them. Plans on the project calendar
        // alone never get here.
        let early_i = if summary(i).is_some() { s } else { early.get(i).copied().unwrap_or(s) };
        let (late_start, late_finish) = if slack >= 0 && ls < early_i { (start_at.date, late_finish.max(finish)) } else { (late_start, late_finish) };
        tasks.insert(
            t.id,
            TaskDates {
                start: start_at.date,
                finish,
                start_at,
                finish_at,
                late_start,
                late_finish,
                slack,
                free_slack: (on_project(free.get(i).copied().unwrap_or(end), false) - on_project(f, false)).min(slack).max(0),
                // A complete task is never critical: nothing about it can still change.
                critical: slack <= critical_slack && !complete && !tree.inactive(i),
                inactive: marked.get(i).copied().unwrap_or(false),
                constraint_conflict: conflict.get(i).copied().unwrap_or(false),
                deadline_missed: t.deadline.is_some_and(|dl| finish > dl),
                driver: driver.get(i).copied().unwrap_or(Driver::ProjectStart),
                // A summary's own are not read (its roll-up is its subtasks'): none shown.
                percent_complete: if leaf { t.percent_complete() } else { 0 },
                actual_start: t.actual_start.filter(|_| leaf),
                actual_finish: t.actual_finish.filter(|_| leaf),
                actual_duration: if leaf { t.actual_duration } else { 0 },
                remaining_duration: if leaf { t.remaining_duration() } else { 0 },
                complete_through,
                amounts: Amounts::default(),
                variance: None,
                milestone: false,
            },
        );
    }
    let rolled_up = (0..n)
        .filter(|&i| summary(i).is_some())
        .filter_map(|i| {
            let (s, f) = (es.get(i).copied().unwrap_or(0), ef.get(i).copied().unwrap_or(0));
            p.tasks.get(i).map(|t| (t.id, if lags.project.is_some() { on_project(f, false) - on_project(s, true) } else { d(i) }))
        })
        .collect();
    let out = Schedule {
        waits: BTreeMap::new(),
        elapsed_delays: delays,
        today: None,
        fields: None,
        resource_fields: None,
        tasks,
        finish: finish_all,
        project: None,
        rolled_up,
        segments,
        assignments: assignments.into(),
        assignment_amounts: PerAssignment::default(),
        own_actual_costs: BTreeMap::new(),
        own_remaining_costs: BTreeMap::new(),
        totals: Amounts::default(),
    };
    Ok(Once::Dates(Box::new(out)))
}

/// The late dates from one backward pass, by row (summaries rolled up), and each row's duration
/// from here on.
struct Late {
    lf: Vec<i64>,
    ls: Vec<i64>,
    dur: Vec<i64>,
}

/// One backward pass over the early dates `fw` with the project finishing at `end`.
///
/// With `caps`, the late dates As Late As Possible tasks are held at, not the ones shown: each
/// subtask may also start no later than a summary it sits in may start by that summary's
/// start-to-start and start-to-finish successors (its start cap), and its predecessors are bound
/// by that. A summary's start is its earliest subtask's, so the late finish less the span, which
/// the shown late dates take for a summary's late start, doesn't hold a subtask that moves.
#[allow(clippy::too_many_arguments)]
fn backward(
    p: &Project,
    o: &Days,
    tree: &Tree,
    order: &[usize],
    index: &RowOf,
    crews: &Crews,
    dur: &[i64],
    fw: &Forward,
    end: i64,
    caps: bool,
    pins: &[Option<Pin>],
    rests: &[Option<i64>],
) -> Late {
    let n = p.tasks.len();
    let (es, ef) = (&fw.es, &fw.ef);
    let summary = |i: usize| tree.summary(i);

    // Roll-up: from here on a summary's duration is its rolled-up one, and a task on its
    // resources' calendars spans the working time it takes there.
    let dur: Vec<i64> = (0..n)
        .map(|i| {
            if summary(i).is_some() || crews.has(i) {
                ef.get(i).copied().unwrap_or(0) - es.get(i).copied().unwrap_or(0)
            } else {
                dur.get(i).copied().unwrap_or(0)
            }
        })
        .collect();
    let d = |i: usize| dur.get(i).copied().unwrap_or(0);
    // Where a task starts to finish at `lf`: worked back on its resources' calendars, if it has any.
    // A task on its resources' calendars that must finish when it does starts when it does: no
    // walk back needed.
    let late_start = |i: usize, lf: i64| match (es.get(i), ef.get(i)) {
        (Some(&s), Some(&f)) if crews.has(i) && lf == f => s,
        _ => crews.back(i, lf).unwrap_or(lf - d(i)),
    };

    let span = |j: usize| (es.get(j).copied().unwrap_or(0), ef.get(j).copied().unwrap_or(0));
    // Where what a task's predecessors hold has to start, to finish at `lf`: only the remaining
    // work of a task in progress.
    let late_rest = |i: usize, lf: i64| {
        let rest = rests.get(i).copied().flatten()?;
        Some(lf.saturating_sub(ef.get(i).copied().unwrap_or(rest).saturating_sub(rest)))
    };

    // Backward pass.
    let mut lf = vec![end; n];
    // With a critical path for each chain, a task nothing waits on ends its own.
    if p.options.multiple_critical && !caps {
        let mut waited_on = vec![false; n];
        for l in p.tasks.iter().enumerate().filter(|(i, _)| !tree.inactive(*i)).flat_map(|(_, t)| &t.preds) {
            if let Some(w) = index.get(l.pred).and_then(|i| waited_on.get_mut(i)) {
                *w = true;
            }
        }
        for i in 0..n {
            // What waits on a summary waits on all under it, which come after it.
            let waited = waited_on.get(i) == Some(&true) || tree.parent(i).is_some_and(|s| waited_on.get(s) == Some(&true));
            if let Some(w) = waited_on.get_mut(i) {
                *w = waited;
            }
            if let (false, Some(x), Some(f)) = (waited || summary(i).is_some(), lf.get_mut(i), ef.get(i)) {
                *x = *f;
            }
        }
    }
    let mut start_cap = vec![i64::MAX; n];
    // What each task leaves room for: its late finish, but for a Must date later than that.
    let mut room = lf.clone();
    for &node in order.iter().rev() {
        if let Some(s) = node.checked_sub(n) {
            // A summary's hold: every subtask is final here, so the summary's late start and
            // finish (rolled up from them) bound its predecessors.
            let Some(t) = p.tasks.get(s) else { continue };
            if t.preds.is_empty() || summary(s).is_none() || tree.inactive(s) {
                continue;
            }
            let my_lf = tree.leaves(s).filter_map(|r| room.get(r).copied()).max().unwrap_or(end);
            let my_ls = tree
                .leaves(s)
                .filter_map(|r| room.get(r).map(|x| late_rest(r, *x).unwrap_or_else(|| late_start(r, *x))))
                .min()
                .unwrap_or(my_lf)
                .min(my_lf);
            bound_preds(t, o, index, &mut lf, my_ls, my_lf, &d, &span);
            cap_summary_preds(t, o, index, tree, &mut start_cap, my_ls, my_lf, &span);
            continue;
        }
        let i = node;
        let Some(t) = p.tasks.get(i) else { continue };
        let my_lf = lf.get(i).copied().unwrap_or(end);
        // A hard constraint caps the late finish: LS = CD (SNLT, MSO), LF = CD (FNLT, MFO).
        let pin = pins.get(i).copied().flatten();
        let cap = match t.constraint {
            // An actual start before where its links or constraint put it holds its late dates
            // too (LS = ES), as Must Start On does: the negative slack reaches its predecessors.
            _ if pin.is_some() && fw.conflict.get(i).copied().unwrap_or(false) => ef.get(i).copied().unwrap_or(end),
            _ if pin.is_some_and(|x| x.manual) => end,
            Constraint::StartNoLaterThan(cd) => start_offset(o, cd) + d(i),
            Constraint::FinishNoLaterThan(cd) => finish_offset(o, cd),
            // Pushed past its date by a link: late, and so negative slack.
            Constraint::MustStartOn(cd) if p.options.soft_constraints => {
                let from = start_offset(o, cd);
                crews.fwd(i, from).map_or(from + d(i), |(_, f)| f)
            }
            Constraint::MustFinishOn(cd) if p.options.soft_constraints => finish_offset(o, cd),
            Constraint::MustStartOn(_) | Constraint::MustFinishOn(_) => ef.get(i).copied().unwrap_or(end),
            _ => end,
        };
        // A deadline caps the late finish too (LF = min(LF, deadline)) and never moves the task.
        let deadline = t.deadline.map(|dl| finish_offset(o, dl));
        // With links winning, a Must date is a task's late date, whatever comes after it; what
        // comes before still leaves room for all that (see below).
        let must = matches!(t.constraint, Constraint::MustStartOn(_) | Constraint::MustFinishOn(_)) && pin.is_none() && summary(i).is_none();
        let held = my_lf.min(cap);
        let my_lf = if must && p.options.soft_constraints { cap } else { held }.min(deadline.unwrap_or(i64::MAX));
        // Roll-up: a summary's successors, constraint and deadline hold back each of its subtasks.
        if let Some(k) = summary(i) {
            let cap = start_cap.get(i).copied().unwrap_or(i64::MAX);
            for &c in k {
                if let Some(x) = lf.get_mut(c) {
                    *x = (*x).min(my_lf);
                }
                if let Some(x) = start_cap.get_mut(c) {
                    *x = (*x).min(cap);
                }
            }
            continue;
        }
        // Held to start by a summary's start-type successors (its start cap), and so to
        // finish its duration after: for As Late As Possible holds only.
        let cap = start_cap.get(i).copied().filter(|_| caps).unwrap_or(i64::MAX);
        let my_lf = if cap < late_start(i, my_lf) { my_lf.min(cap.saturating_add(d(i))) } else { my_lf };
        if let (Some(x), Some(y)) = (lf.get_mut(i), room.get_mut(i)) {
            (*x, *y) = (my_lf, my_lf.min(held));
        }
        let my_ls = late_start(i, my_lf).min(cap);
        // A complete task's dates are history, and an inactive one's count for nothing: they hold
        // back none of its predecessors.
        if pin.is_some_and(|x| x.finish.is_some() && !x.manual) || tree.inactive(i) {
            continue;
        }
        let (my_ls, my_lf) = if held < my_lf { (late_start(i, held).min(cap), held) } else { (my_ls, my_lf) };
        let my_ls = late_rest(i, my_lf).unwrap_or(my_ls);
        bound_preds(t, o, index, &mut lf, my_ls, my_lf, &d, &span);
        cap_summary_preds(t, o, index, tree, &mut start_cap, my_ls, my_lf, &span);
    }

    let mut ls: Vec<i64> = (0..n).map(|i| late_start(i, lf.get(i).copied().unwrap_or(end))).collect();
    // Roll-up of the late dates: inner summaries sit lower in the outline, so go bottom-up.
    for i in (0..n).rev() {
        if let Some(k) = summary(i) {
            roll_up(k, &mut ls, &mut lf, i);
        }
    }
    Late { lf, ls, dur }
}

/// The latest start each summary predecessor of a task may have by its start-to-start and
/// start-to-finish links, given the task's late start and finish: the start cap (see `backward`).
fn cap_summary_preds(t: &Task, o: &Days, index: &RowOf, tree: &Tree, cap: &mut [i64], my_ls: i64, my_lf: i64, span: &impl Fn(usize) -> (i64, i64)) {
    for l in &t.preds {
        let Some(j) = index.get(l.pred) else { continue };
        if tree.summary(j).is_none() {
            continue;
        }
        let lag = o.lag(t, l, j, span(j));
        let bound = match l.kind {
            LinkKind::SS => o.lags.before(my_ls, lag, false),
            LinkKind::SF => o.lags.before(my_lf, lag, true),
            LinkKind::FS | LinkKind::FF => continue,
        };
        if let Some(x) = cap.get_mut(j) {
            *x = (*x).min(bound);
        }
    }
}

/// Most rounds of holding As Late As Possible tasks at their late starts (see the module notes):
/// a later round is needed only when moving one changes a summary's span. Past it the last
/// round's dates stand, the same on every run.
const ALAP_ROUNDS: u32 = 4;

/// Most times a pass is made again for the sides of milestones that lags count from; each settles
/// one more in a chain of them. Bounded by `HOLD_STEPS` too.
const SIDE_ROUNDS: u32 = 32;

/// Most working days a schedule spans: past year 9999 from any start, so only a calendar of a
/// few working minutes a day can reach it. Bounds the calendar walk.
const MAX_CALENDAR_DAYS: usize = 4_000_000;

/// Working-minute offsets turned into dates and moments: the working days from the project start,
/// each with the working minutes before it.
struct Clock<'a> {
    /// The plan's working time, which the offsets count.
    cal: &'a crate::Calendar,
    days: Vec<(Date, i64)>,
}

impl Clock<'_> {
    /// The working day minute `off` falls in, and the minutes of that day's working time before it.
    /// An offset before the project start is its first working minute.
    fn find(&self, off: i64) -> Option<(Date, i64)> {
        let off = off.max(0);
        let k = self.days.partition_point(|&(_, before)| before <= off).checked_sub(1)?;
        self.days.get(k).map(|&(d, before)| (d, off - before))
    }

    fn date(&self, off: i64) -> Option<Date> {
        self.find(off).map(|(d, _)| d)
    }

    /// The moment a point is: the start of its working minute, or the end of the minute before.
    fn moment(&self, at: Point) -> Option<Moment> {
        let end = !at.1 && at.0 > 0;
        let (date, mut into) = self.find(if end { at.0 - 1 } else { at.0 })?;
        for t in self.cal.times_on(date) {
            let len = i64::from(t.minutes());
            if into < len {
                let minute = i64::from(t.from) + into + i64::from(end);
                return Some(Moment { date, minute: u16::try_from(minute).ok()? });
            }
            into -= len;
        }
        None
    }
}

/// The latest each row may finish without moving a task linked to it, by its early dates; the
/// project's finish for one with none. A summary's holds its subtasks too.
#[allow(clippy::too_many_arguments)]
fn free_finishes(
    p: &Project,
    o: &Days,
    tree: &Tree,
    index: &RowOf,
    es: &[i64],
    ef: &[i64],
    d: &impl Fn(usize) -> i64,
    done: &[bool],
    end: i64,
    rests: &[Option<i64>],
) -> Vec<i64> {
    let span = |j: usize| (es.get(j).copied().unwrap_or(0), ef.get(j).copied().unwrap_or(0));
    let mut free = vec![end; p.tasks.len()];
    for (i, t) in p.tasks.iter().enumerate() {
        // As in the backward pass, a complete task or an inactive one holds nothing back.
        if !tree.inactive(i) && !done.get(i).copied().unwrap_or(false) {
            let (s, f) = span(i);
            // A summary's hold what its subtasks have left to start.
            let from = |r: usize| rests.get(r).copied().flatten().or_else(|| es.get(r).copied());
            let s = if t.preds.is_empty() || tree.summary(i).is_none() { from(i) } else { tree.leaves(i).filter_map(from).min() }.unwrap_or(s);
            bound_preds(t, o, index, &mut free, s, f, d, &span);
        }
    }
    // Rows go down the outline, so a summary's is settled before its subtasks'.
    for i in 0..free.len() {
        let mine = free.get(i).copied().unwrap_or(end);
        for &c in tree.summary(i).unwrap_or_default() {
            if let Some(x) = free.get_mut(c) {
                *x = (*x).min(mine);
            }
        }
    }
    free
}

/// The late finish each of a task's predecessors may have, given the task's late start and finish.
fn bound_preds(
    t: &Task,
    o: &Days,
    index: &RowOf,
    lf: &mut [i64],
    my_ls: i64,
    my_lf: i64,
    d: &impl Fn(usize) -> i64,
    span: &impl Fn(usize) -> (i64, i64),
) {
    for l in &t.preds {
        let Some(j) = index.get(l.pred) else { continue };
        let lag = o.lag(t, l, j, span(j));
        let bound = match l.kind {
            LinkKind::FS => o.lags.before(my_ls, lag, false),
            LinkKind::SS => o.lags.before(my_ls, lag, false) + d(j),
            LinkKind::FF => o.lags.before(my_lf, lag, true),
            LinkKind::SF => o.lags.before(my_lf, lag, true) + d(j),
        };
        if let Some(x) = lf.get_mut(j) {
            *x = (*x).min(bound);
        }
    }
}

/// Roll-up: a summary's start is its subtasks' earliest, its finish their latest. `start` and
/// `finish` are early or late offsets.
fn roll_up(kids: &[usize], start: &mut [i64], finish: &mut [i64], summary: usize) {
    let s = kids.iter().filter_map(|&k| start.get(k).copied()).min().unwrap_or(0);
    let f = kids.iter().filter_map(|&k| finish.get(k).copied()).max().unwrap_or(s);
    if let (Some(a), Some(b)) = (start.get_mut(summary), finish.get_mut(summary)) {
        *a = s;
        *b = f.max(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_preds;

    /// A day of duration at the default 8 hours.
    const D: i64 = 480;

    fn date(s: &str) -> Date {
        s.parse().unwrap()
    }

    /// Monday 5 January: A is five days, B follows it and should have been on Wednesday.
    #[test]
    fn links_win_when_constraints_are_not_honoured() {
        let at = |constraint: Constraint, soft: bool| {
            let mut p = Project::new("t", "2026-01-05".parse().unwrap());
            p.options.soft_constraints = soft;
            let (a, b) = (p.add_task("A", 5 * 480).unwrap(), p.add_task("B", 480).unwrap());
            p.task_mut(b).unwrap().preds = parse_preds("1", &p.options).unwrap().into();
            p.task_mut(b).unwrap().constraint = constraint;
            let s = schedule(&p).unwrap();
            let (d, a) = (s.tasks[&b], s.tasks[&a]);
            (d.start.to_string(), d.constraint_conflict, d.slack < 0, a.slack < 0, matches!(d.driver, Driver::Link(_)))
        };
        let (wed, next) = ("2026-01-07".parse().unwrap(), "2026-01-14".parse().unwrap());
        for c in [Constraint::MustStartOn(wed), Constraint::MustFinishOn(wed), Constraint::StartNoLaterThan(wed), Constraint::FinishNoLaterThan(wed)]
        {
            assert_eq!((at(c, false).0.as_str(), at(c, false).1), ("2026-01-07", true), "{c:?}");
            assert_eq!(at(c, true), ("2026-01-12".to_owned(), false, true, true, true), "{c:?}");
        }
        // One the links leave room for doesn't hold the task back either.
        assert_eq!(at(Constraint::MustStartOn(next), true).0, "2026-01-12");
    }

    /// A late date past the plan's finish shows as itself, and one worked forward from a Must Start
    /// On date is on the resources' calendars: B's two days from Monday 12 January miss Ann's day off.
    #[test]
    fn a_must_date_past_the_finish_shows_and_misses_days_off() {
        let mut p = Project::new("t", date("2026-01-05"));
        p.options.soft_constraints = true;
        let ids = ["A", "B", "Free"].map(|n| p.add_task(n, D).unwrap());
        p.set_preds(ids[1], parse_preds("1", &p.options).unwrap()).unwrap();
        let mut q = p.clone();
        for deadline in [None, Some(date("2026-01-19"))] {
            let b = p.task_mut(ids[1]).unwrap();
            (b.constraint, b.deadline) = (Constraint::MustFinishOn(date("2026-01-14").into()), deadline);
            let s = schedule(&p).unwrap();
            assert_eq!(
                (s.finish, s.tasks[&ids[1]].late_start, s.tasks[&ids[1]].late_finish),
                (date("2026-01-06"), date("2026-01-14"), date("2026-01-14"))
            );
            // Later would move the project's finish all the same.
            assert_eq!(s.tasks[&ids[0]].slack, 0);
        }
        // A milestone's Must Start On date is its late date, not the day before.
        p.set_duration(ids[1], 0, crate::DurationUnit::Days).unwrap();
        p.task_mut(ids[1]).unwrap().constraint = Constraint::MustStartOn(date("2026-01-14").into());
        let b = schedule(&p).unwrap().tasks[&ids[1]];
        assert_eq!((b.finish, b.late_start, b.late_finish), (date("2026-01-05"), date("2026-01-14"), date("2026-01-14")));

        q.set_duration(ids[1], 2 * D, crate::DurationUnit::Days).unwrap();
        q.task_mut(ids[1]).unwrap().constraint = Constraint::MustStartOn(date("2026-01-12").into());
        q.task_mut(ids[2]).unwrap().constraint = Constraint::MustStartOn(date("2026-01-19").into());
        let ann = q.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        q.set_resource_exception(ann, date("2026-01-13"), vec![]).unwrap();
        q.assign(ids[1], ann, None).unwrap();
        let s = schedule(&q).unwrap();
        assert_eq!((s.tasks[&ids[1]].start, s.tasks[&ids[1]].finish), (date("2026-01-06"), date("2026-01-07")));
        assert_eq!((s.tasks[&ids[1]].late_start, s.tasks[&ids[1]].late_finish), (date("2026-01-12"), date("2026-01-14")));
    }

    /// With links winning, a Must date is the late date of a task with links, whatever follows it,
    /// and links set the rest: A runs Monday 5 and Tuesday 6 January, B is next with room to its
    /// Wednesday 14, and C after it must be done by Thursday 8.
    #[test]
    fn a_must_date_is_the_late_date_when_links_win() {
        let mut p = Project::new("t", date("2026-01-05"));
        p.options.soft_constraints = true;
        let ids = ["A", "B", "C", "Free"].map(|n| p.add_task(n, if n == "A" { 2 * D } else { D }).unwrap());
        for (at, pred) in [(1, "1"), (2, "2")] {
            let l = parse_preds(pred, &p.options).unwrap();
            p.set_preds(ids[at], l).unwrap();
        }
        p.task_mut(ids[1]).unwrap().constraint = Constraint::MustFinishOn(date("2026-01-14").into());
        p.task_mut(ids[2]).unwrap().constraint = Constraint::MustFinishOn(date("2026-01-08").into());
        // Without links there is nothing to win over the date.
        p.task_mut(ids[3]).unwrap().constraint = Constraint::MustStartOn(date("2026-01-19").into());
        let s = schedule(&p).unwrap();
        let (b, c) = (s.tasks[&ids[1]], s.tasks[&ids[2]]);
        assert_eq!((b.start, b.finish, b.late_finish, b.slack), (date("2026-01-07"), date("2026-01-07"), date("2026-01-14"), 5 * D));
        assert_eq!((c.start, c.late_finish, c.slack), (date("2026-01-08"), date("2026-01-08"), 0));
        assert_eq!(s.tasks[&ids[3]].start, date("2026-01-19"));
    }

    #[test]
    fn critical_path_over_a_weekend() {
        // Monday 2026-01-05. A(3) -> B(2), A -> C(1), B,C -> D(0 milestone).
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 3 * D).unwrap();
        let b = p.add_task("B", 2 * D).unwrap();
        let c = p.add_task("C", D).unwrap();
        let m = p.add_task("D", 0).unwrap();
        p.set_preds(b, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(c, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(m, parse_preds("2,3", &crate::Options::default()).unwrap()).unwrap();
        let s = schedule(&p).unwrap();
        let t = |id| s.tasks[&id];
        assert_eq!((t(a).start, t(a).finish), (date("2026-01-05"), date("2026-01-07")));
        // B: Thu, Fri.
        assert_eq!((t(b).start, t(b).finish), (date("2026-01-08"), date("2026-01-09")));
        assert!(t(a).critical && t(b).critical && t(m).critical);
        assert_eq!(t(c).slack, D);
        assert!(!t(c).critical);
        // The milestone sits on its predecessor's finish, Friday; one at the project start, on the start.
        assert_eq!((t(m).start, t(m).finish), (date("2026-01-09"), date("2026-01-09")));
        let first = p.add_task("Kick-off", 0).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&first].start, date("2026-01-05"));
        assert_eq!(s.finish, date("2026-01-09"));
    }

    /// Thursday 8 January 2026: Pour 1d, then Cure 3ed from its finish at 17:00 to Sunday 17:00,
    /// then Strike 1d on Monday. By lag instead: Pour → Strike FS+3ed gives the same Monday, and
    /// FS+2ed a milestone on Saturday that shows on Monday morning. Half of Dig's 4 days is 2.
    #[test]
    fn elapsed_durations_and_lags_and_percent_lags() {
        let mut p = Project::new("Slab", date("2026-01-08"));
        let ids: Vec<TaskId> = [("Pour", 480), ("Cure", 0), ("Strike", 480), ("By lag", 480), ("Check", 0), ("Dig", 4 * 480), ("Fill", 480)]
            .map(|(n, d)| p.add_task(n, d).unwrap())
            .to_vec();
        p.set_duration(ids[1], 3 * 1_440, crate::DurationUnit::ElapsedDays).unwrap();
        for (i, text) in [(1, "1"), (2, "2"), (3, "1FS+3ed"), (4, "1FS+2ed"), (6, "6SS+50%")] {
            let l = crate::parse_preds(text, &p.options).unwrap();
            p.set_preds(ids[i], l).unwrap();
        }
        let s = schedule(&p).unwrap();
        let t = |i: usize| &s.tasks[&ids[i]];
        assert_eq!((t(1).start_at, t(1).finish_at), (at("2026-01-08", 17, 0), at("2026-01-11", 17, 0)));
        assert_eq!((t(2).start_at, t(3).start_at), (at("2026-01-12", 8, 0), at("2026-01-12", 8, 0)));
        assert_eq!(t(4).start_at.date, date("2026-01-10"));
        assert_eq!(t(6).start_at, at("2026-01-12", 8, 0));

        // With no task elapsed, the plan's time is the project calendar's: the same dates.
        p.delete_tasks(&ids[1..=2]).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!(s.tasks[&ids[3]].start_at, at("2026-01-12", 8, 0));
        assert_eq!(s.tasks[&ids[4]].start_at, at("2026-01-12", 8, 0));
        // The late dates come back over the same weekend: no slack on the way.
        assert_eq!((s.finish, s.tasks[&ids[0]].slack >= 0), (date("2026-01-13"), true));
    }

    /// A day alone is the project's hours on the project's first day too, whoever starts earlier.
    #[test]
    fn a_start_date_on_the_first_day_is_the_projects_opening_time() {
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let early = p.add_calendar("Early", crate::NewCalendar::Standard).unwrap();
        for wd in 0..5 {
            p.base_calendar_mut(early).unwrap().set_weekday_times(wd, vec![crate::WorkingTime { from: 6 * 60, to: 14 * 60 }]).unwrap();
        }
        let ids: Vec<TaskId> = ["Today", "Tomorrow"].into_iter().map(|n| p.add_task(n, 60).unwrap()).collect();
        for (id, day) in ids.iter().zip(["2026-01-05", "2026-01-06"]) {
            p.set_task_calendar(*id, Some(early), false).unwrap();
            p.task_mut(*id).unwrap().constraint = Constraint::StartNoEarlierThan(day.parse().unwrap());
        }
        let s = schedule(&p).unwrap();
        assert_eq!(ids.iter().map(|id| s.tasks[id].start_at.minute).collect::<Vec<_>>(), [480, 480]);
    }

    /// An elapsed levelling delay is time on the clock, as Microsoft Project counts one: 4 hours
    /// from 9:00 is 13:00 across a lunch break, and 2 days from a Friday is Monday. A delay of
    /// working time comes to the same dates as calendar time.
    #[test]
    fn an_elapsed_leveling_delay_is_time_on_the_clock() {
        let mut p = Project::new("Site", "2026-01-09".parse().unwrap());
        let hours = [crate::WorkingTime { from: 540, to: 720 }, crate::WorkingTime { from: 750, to: 960 }];
        for wd in 0..5 {
            p.calendar.set_weekday_times(wd, hours.to_vec()).unwrap();
        }
        let at = |d: &str, minute: u16| Moment { date: d.parse().unwrap(), minute };
        for (minutes, elapsed, want) in [
            (240, true, at("2026-01-09", 780)),
            (240, false, at("2026-01-09", 810)),
            (2 * 1440, true, at("2026-01-12", 540)),
            (2 * 390, false, at("2026-01-13", 540)),
        ] {
            let mut q = p.clone();
            let id = q.add_task("Dig", 60).unwrap();
            let t = q.task_mut(id).unwrap();
            (t.leveling_delay, t.leveling_elapsed) = (minutes, elapsed);
            let s = schedule(&q).unwrap();
            assert_eq!(s.tasks[&id].start_at, want, "{minutes} {elapsed}");
            let e = q.with_elapsed_delays(Some(&s));
            assert!(e.task(id).unwrap().leveling_elapsed);
            assert_eq!(schedule(&e).unwrap().tasks, s.tasks);
        }
    }

    /// A milestone put off to the end of a day's work is there, not at the next day's start, as one
    /// after a task is; put off into the night, it is at the next start of work.
    #[test]
    fn a_milestone_delayed_to_the_end_of_a_day_is_on_that_day() {
        for (delay, elapsed, want) in [
            (540, true, ("2026-01-05", 1_020)),
            (600, true, ("2026-01-06", 480)),
            (1_440, true, ("2026-01-06", 480)),
            (240, true, ("2026-01-05", 720)),
        ] {
            let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
            let id = p.add_task("Handover", 0).unwrap();
            let t = p.task_mut(id).unwrap();
            (t.leveling_delay, t.leveling_elapsed) = (delay, elapsed);
            let d = schedule(&p).unwrap().tasks[&id];
            assert_eq!((d.start_at.date.to_string().as_str(), d.start_at.minute), want, "{delay}");
            assert_eq!(d.finish_at, d.start_at);
        }
        // Held by a No Later Than date, the delay doesn't place it.
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let id = p.add_task("Handover", 0).unwrap();
        let t = p.task_mut(id).unwrap();
        (t.leveling_delay, t.leveling_elapsed) = (5 * 1_440, true);
        t.constraint = Constraint::FinishNoLaterThan(date("2026-01-06").into());
        assert_eq!(schedule(&p).unwrap().tasks[&id].finish_at, Moment { date: date("2026-01-06"), minute: 1_020 });
    }

    /// A lag on the clock counts from where a milestone is: two days after Monday at 8:00 is
    /// Wednesday, not Monday, two days after Friday's close. A chain of them, one delayed, too.
    #[test]
    fn an_elapsed_lag_counts_from_the_morning_a_milestone_is_on() {
        let after = |pred, lag| vec![crate::Link { pred, kind: LinkKind::FS, lag, lag_unit: crate::DurationUnit::ElapsedMinutes }];
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let ids: Vec<TaskId> =
            [("Poured", 0), ("Strike", 480), ("Checked", 0), ("Load", 480)].into_iter().map(|(n, d)| p.add_task(n, d).unwrap()).collect();
        p.task_mut(ids[0]).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-12").into());
        p.set_preds(ids[1], after(ids[0], 2 * 1_440)).unwrap();
        p.set_preds(ids[2], after(ids[0], 1_440)).unwrap();
        p.set_preds(ids[3], after(ids[2], 1_440)).unwrap();
        let s = schedule(&p).unwrap();
        let at = |id| (s.tasks[&id].start_at.date.to_string(), s.tasks[&id].start_at.minute);
        assert_eq!(ids.iter().map(|id| at(*id)).collect::<Vec<_>>(), [12, 14, 13, 14].map(|d| (format!("2026-01-{d}"), 480)));
        assert_eq!(s.tasks[&ids[0]].slack, 0);

        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let (m, n) = (p.add_task("M", 0).unwrap(), p.add_task("N", 0).unwrap());
        let t = p.task_mut(m).unwrap();
        (t.leveling_delay, t.leveling_elapsed) = (600, true);
        p.set_preds(n, after(m, 60)).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!(s.tasks[&m].start_at, Moment { date: date("2026-01-06"), minute: 480 });
        assert_eq!(s.tasks[&n].start_at, Moment { date: date("2026-01-06"), minute: 540 });
    }

    /// One after a milestone with an actual or a typed date counts from that date, in the night too.
    #[test]
    fn an_elapsed_lag_counts_from_a_milestone_s_own_date() {
        let monday = Moment { date: date("2026-01-12"), minute: 480 };
        let friday = Moment { date: date("2026-01-09"), minute: 1_020 };
        let evening = Moment { minute: 1_080, ..friday };
        for (at, want) in [(monday, "2026-01-14"), (friday, "2026-01-12"), (evening, "2026-01-12")] {
            for (kind, typed) in [(LinkKind::SS, false), (LinkKind::SS, true), (LinkKind::FS, false), (LinkKind::FS, true)] {
                let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
                let (m, n) = (p.add_task("M", 0).unwrap(), p.add_task("N", 60).unwrap());
                p.set_preds(n, vec![crate::Link { pred: m, kind, lag: 2 * 1_440, lag_unit: crate::DurationUnit::ElapsedMinutes }]).unwrap();
                let t = p.task_mut(m).unwrap();
                if typed {
                    t.manual = Some(crate::Manual { start: Some(at), ..Default::default() });
                } else {
                    t.actual_start = Some(at);
                }
                let s = schedule(&p).unwrap();
                assert_eq!((s.tasks[&m].start_at, s.tasks[&n].start), (at, date(want)), "{kind:?} {typed}");
            }
        }
    }

    /// Put off to the project's closing time, a milestone is there, where others start at midnight too.
    #[test]
    fn a_milestone_delayed_to_closing_time_stays_on_that_day() {
        for (delay, elapsed) in [(480, true), (420, false)] {
            let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
            let (a, m, early) = (p.add_task("A", 60).unwrap(), p.add_task("M", 0).unwrap(), p.add_task("Early", 60).unwrap());
            p.set_preds(m, vec![crate::Link { pred: a, kind: LinkKind::FS, lag: 0, lag_unit: crate::DurationUnit::Days }]).unwrap();
            let id = p.add_calendar("Early", crate::NewCalendar::CopyOf(p.calendar_id)).unwrap();
            for day in 0..5 {
                p.base_calendar_mut(id).unwrap().set_weekday_times(day, vec![crate::WorkingTime { from: 0, to: 720 }]).unwrap();
            }
            p.task_mut(early).unwrap().calendar = Some(id);
            let t = p.task_mut(m).unwrap();
            (t.leveling_delay, t.leveling_elapsed) = (delay, elapsed);
            let closes = Moment { date: date("2026-01-05"), minute: 1_020 };
            let s = schedule(&p).unwrap();
            assert_eq!(s.tasks[&m].start_at, closes, "{delay} {elapsed}");
            assert_eq!(schedule(&p.with_elapsed_delays(Some(&s))).unwrap().tasks[&m].start_at, closes);
        }
    }

    /// Typed to finish later than it starts, over a weekend, each lag counts from its own end.
    #[test]
    fn an_elapsed_lag_counts_from_the_typed_end_its_link_is_from() {
        for (kind, want) in [(LinkKind::FS, "2026-01-14"), (LinkKind::SS, "2026-01-12")] {
            let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
            let (m, n) = (p.add_task("M", 0).unwrap(), p.add_task("N", 60).unwrap());
            p.set_preds(n, vec![crate::Link { pred: m, kind, lag: 2 * 1_440, lag_unit: crate::DurationUnit::ElapsedMinutes }]).unwrap();
            let at = |d| Some(Moment { date: date(d), minute: 1_080 });
            p.task_mut(m).unwrap().manual = Some(crate::Manual { start: at("2026-01-09"), finish: at("2026-01-11") });
            assert_eq!(schedule(&p).unwrap().tasks[&n].start, date(want), "{kind:?}");
        }
    }

    /// A milestone keeps the project's hours whatever hours another task works, delayed or not.
    #[test]
    fn a_milestone_keeps_the_project_s_hours_beside_a_task_that_works_all_day() {
        for (delay, want) in [
            (0, ("2026-01-05", 480)),
            (240, ("2026-01-05", 720)),
            (540, ("2026-01-05", 1_020)),
            (720, ("2026-01-06", 480)),
            (1_440, ("2026-01-06", 480)),
        ] {
            for round_the_clock in [false, true] {
                let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
                let id = p.add_task("Gate", 0).unwrap();
                let t = p.task_mut(id).unwrap();
                (t.leveling_delay, t.leveling_elapsed) = (delay, delay > 0);
                if round_the_clock {
                    let cure = p.add_task("Cure", 0).unwrap();
                    p.set_duration(cure, 3, crate::DurationUnit::ElapsedDays).unwrap();
                }
                let at = schedule(&p).unwrap().tasks[&id].start_at;
                assert_eq!((at.date.to_string().as_str(), at.minute), want, "{delay} {round_the_clock}");
            }
        }
    }

    /// A task's Must date, later than the finish, gives what comes before its summary no slack.
    #[test]
    fn a_must_date_under_a_summary_leaves_those_before_it_no_more_room() {
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        p.options.soft_constraints = true;
        let [a, m, s, b] = [("A", 480), ("P", 0), ("S", 480), ("B", 480)].map(|(n, d)| p.add_task(n, d).unwrap());
        p.indent(&[b]).unwrap();
        let link = |pred, kind| vec![crate::Link { pred, kind, lag: 0, lag_unit: crate::DurationUnit::Days }];
        p.set_preds(s, link(a, LinkKind::FS)).unwrap();
        p.set_preds(b, link(m, LinkKind::SS)).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::MustFinishOn(date("2026-01-14").into());
        let out = schedule(&p).unwrap();
        assert_eq!((out.tasks[&a].slack, out.tasks[&b].late_finish), (0, date("2026-01-14")));
    }

    /// An elapsed delay counts from when the task's own work would begin, whatever hours another
    /// task works: an hour from 8:00 is 9:00, and a day from Monday morning, after Friday, Tuesday.
    #[test]
    fn an_elapsed_delay_is_the_same_whatever_hours_others_work() {
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let ids: Vec<TaskId> = [("Hour", 60), ("Week", 5 * 480), ("After", 60)].into_iter().map(|(n, d)| p.add_task(n, d).unwrap()).collect();
        p.set_preds(ids[2], vec![crate::Link { pred: ids[1], kind: LinkKind::FS, lag: 0, lag_unit: crate::DurationUnit::Days }]).unwrap();
        for (id, minutes) in [(ids[0], 60), (ids[2], 1440)] {
            let t = p.task_mut(id).unwrap();
            (t.leveling_delay, t.leveling_elapsed) = (minutes, true);
        }
        let starts = |p: &Project| {
            let s = schedule(p).unwrap();
            [ids[0], ids[2]].map(|id| (s.tasks[&id].start_at.date.to_string(), s.tasks[&id].start_at.minute))
        };
        let want = [("2026-01-05".to_owned(), 540), ("2026-01-13".to_owned(), 480)];
        assert_eq!(starts(&p), want);
        let cure = p.add_task("Cure", 0).unwrap();
        p.set_duration(cure, 1, crate::DurationUnit::ElapsedMinutes).unwrap();
        assert_eq!(starts(&p), want);
    }

    /// A lag counts on the successor's task calendar, as in Microsoft Project: 24 hours on a
    /// calendar of every hour is the same time the next day, and 8 on one
    /// of 18:00 to 23:00 from Friday at 17:00 is Monday at 21:00.
    #[test]
    fn a_lag_counts_on_the_successors_task_calendar() {
        let mut p = Project::new("Site", "2026-01-05".parse().unwrap());
        let all = p.add_calendar("Curing", crate::NewCalendar::AllHours).unwrap();
        let evening = p.add_calendar("Evening", crate::NewCalendar::Standard).unwrap();
        let hours = [crate::WorkingTime { from: 18 * 60, to: 23 * 60 }];
        for wd in 0..5 {
            p.base_calendar_mut(evening).unwrap().set_weekday_times(wd, hours.to_vec()).unwrap();
        }
        let at = |d: &str, h: u16, m: u16| Moment { date: d.parse().unwrap(), minute: h * 60 + m };
        let ids: Vec<TaskId> = [("Pour", 150), ("Cured", 0), ("Plain", 0), ("Dig", 5 * 480), ("Night check", 0)]
            .into_iter()
            .map(|(name, d)| p.add_task(name, d).unwrap())
            .collect();
        let link = |pred, kind, h: i64| vec![crate::Link { pred, kind, lag: h * 60, lag_unit: crate::DurationUnit::Hours }];
        p.set_preds(ids[1], link(ids[0], LinkKind::FS, 24)).unwrap();
        p.set_preds(ids[2], link(ids[0], LinkKind::FS, 24)).unwrap();
        p.set_preds(ids[4], link(ids[3], LinkKind::FF, 8)).unwrap();
        p.set_task_calendar(ids[1], Some(all), false).unwrap();
        p.set_task_calendar(ids[4], Some(evening), false).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!(s.tasks[&ids[0]].finish_at, at("2026-01-05", 10, 30));
        assert_eq!(s.tasks[&ids[1]].finish_at, at("2026-01-06", 10, 30));
        assert_eq!(s.tasks[&ids[2]].finish_at, at("2026-01-08", 10, 30));
        // Dig ends on Friday at 17:00: five of the hours are that evening, three are Monday's.
        assert_eq!(s.tasks[&ids[4]].finish_at, at("2026-01-12", 21, 0));
        // Back over all the lag's evening is that evening's start: the predecessor can end by 17:00.
        let mut q = p.clone();
        q.tasks.retain(|t| t.id == ids[0]);
        let check = q.add_task("Evening check", 0).unwrap();
        q.set_preds(check, link(ids[0], LinkKind::FS, 5)).unwrap();
        q.set_task_calendar(check, Some(evening), false).unwrap();
        assert_eq!(schedule(&q).unwrap().tasks[&ids[0]].slack, 330);
        // A summary's calendar doesn't count: its subtask finishes a working day after, not on
        // the Saturday, when it can't.
        let mut q = p.clone();
        let (over, under) = (q.add_task("Over", 480).unwrap(), q.add_task("Under", 480).unwrap());
        q.indent(&[under]).unwrap();
        q.set_preds(over, link(ids[3], LinkKind::FF, 8)).unwrap();
        q.set_task_calendar(over, Some(all), false).unwrap();
        assert_eq!(schedule(&q).unwrap().tasks[&over].finish_at, at("2026-01-12", 17, 0));
        // The predecessor's late finish counts back the same lag.
        let mut q = p.clone();
        q.tasks.retain(|t| t.id == ids[0] || t.id == ids[1]);
        assert_eq!(schedule(&q).unwrap().tasks[&ids[0]].slack, 0);
    }

    #[test]
    fn link_kinds_and_lags() {
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 4 * D).unwrap();
        let b = p.add_task("B", 2 * D).unwrap();
        p.set_preds(b, parse_preds("1SS+1", &crate::Options::default()).unwrap()).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&b].start, date("2026-01-06"));
        p.set_preds(b, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&b].finish, schedule(&p).unwrap().tasks[&a].finish);
        p.set_preds(b, parse_preds("1FS-2", &crate::Options::default()).unwrap()).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&b].start, date("2026-01-07"));
    }

    /// A summary over A (3d, Mon–Wed) and B (2d, after A, Thu–Fri), then C after the summary.
    fn phase() -> (Project, [TaskId; 4]) {
        let mut p = Project::new("t", date("2026-01-05"));
        let s = p.add_task("Phase", 99 * D).unwrap();
        let a = p.add_task("A", 3 * D).unwrap();
        let b = p.add_task("B", 2 * D).unwrap();
        let c = p.add_task("C", D).unwrap();
        p.indent(&[a, b]).unwrap();
        p.set_preds(b, parse_preds("2", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(c, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        (p, [s, a, b, c])
    }

    #[test]
    fn a_summary_rolls_up_its_subtasks_and_ignores_its_own_duration() {
        let (p, [s, a, b, c]) = phase();
        let sch = schedule(&p).unwrap();
        let t = |id| sch.tasks[&id];
        assert_eq!((t(s).start, t(s).finish), (date("2026-01-05"), date("2026-01-09")), "earliest start to latest finish");
        assert_eq!(sch.rolled_up.get(&s), Some(&(5 * D)), "working time between, not its own 99");
        assert_eq!(sch.rolled_up.len(), 1);
        // The summary as a predecessor: C follows the summary's finish, the following Monday.
        assert_eq!(t(c).start, date("2026-01-12"));
        assert!(t(s).critical && t(a).critical && t(b).critical && t(c).critical);
        assert_eq!(sch.finish, date("2026-01-12"));
    }

    #[test]
    fn summaries_nest_and_take_their_slack_from_their_subtasks() {
        // Phase { A(3); Sub { B(1); D(1) } }; E(5) alone sets the project finish.
        let mut p = Project::new("t", date("2026-01-05"));
        let phase = p.add_task("Phase", D).unwrap();
        let a = p.add_task("A", 3 * D).unwrap();
        let sub = p.add_task("Sub", D).unwrap();
        let b = p.add_task("B", D).unwrap();
        let dd = p.add_task("D", D).unwrap();
        let e = p.add_task("E", 5 * D).unwrap();
        p.indent(&[a, sub, b, dd]).unwrap();
        p.indent(&[b, dd]).unwrap();
        p.set_preds(dd, parse_preds("4", &crate::Options::default()).unwrap()).unwrap();
        let sch = schedule(&p).unwrap();
        let t = |id| sch.tasks[&id];
        assert_eq!((t(sub).start, t(sub).finish), (date("2026-01-05"), date("2026-01-06")));
        assert_eq!((t(phase).start, t(phase).finish), (date("2026-01-05"), date("2026-01-07")));
        assert_eq!((sch.rolled_up[&sub], sch.rolled_up[&phase]), (2 * D, 3 * D));
        assert!(t(e).critical);
        assert_eq!((t(a).slack, t(sub).slack, t(phase).slack), (2 * D, 3 * D, 2 * D));
        assert_eq!((t(phase).late_start, t(phase).late_finish), (date("2026-01-07"), date("2026-01-09")));
    }

    #[test]
    fn a_summary_of_milestones_has_no_duration() {
        let mut p = Project::new("t", date("2026-01-05"));
        let s = p.add_task("Gates", 4 * D).unwrap();
        let m = p.add_task("Gate", 0).unwrap();
        p.indent(&[m]).unwrap();
        let sch = schedule(&p).unwrap();
        assert_eq!(sch.rolled_up[&s], 0);
        assert_eq!(sch.tasks[&s].start, sch.tasks[&m].start);
    }

    fn at(d: &str, h: u16, m: u16) -> Moment {
        Moment { date: date(d), minute: h * 60 + m }
    }

    /// Starts and finishes are moments on the working times: a task starts at the start of its
    /// first working minute and finishes at the end of its last; a milestone after it sits at
    /// that end (17:00), one constrained to start on a date at the start of the day (8:00).
    #[test]
    fn starts_and_finishes_are_moments_on_the_working_times() {
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 3 * D).unwrap();
        let m = p.add_task("M", 0).unwrap();
        let k = p.add_task("K", 0).unwrap();
        p.set_preds(m, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(k).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-12").into());
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&a].start_at, s.tasks[&a].finish_at), (at("2026-01-05", 8, 0), at("2026-01-07", 17, 0)));
        assert_eq!((s.tasks[&m].start_at, s.tasks[&m].finish_at), (at("2026-01-07", 17, 0), at("2026-01-07", 17, 0)));
        assert_eq!((s.tasks[&k].start_at, s.tasks[&k].finish_at), (at("2026-01-12", 8, 0), at("2026-01-12", 8, 0)));
    }

    /// Part-day durations and lags count working minutes across the lunch break and the night.
    #[test]
    fn part_days_count_working_minutes() {
        let mut p = Project::new("t", date("2026-01-05"));
        let a = p.add_task("A", 240).unwrap();
        let b = p.add_task("B", D).unwrap();
        let c = p.add_task("C", 90).unwrap();
        p.set_preds(b, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(c, parse_preds("2FS+30m", &crate::Options::default()).unwrap()).unwrap();
        let s = schedule(&p).unwrap();
        // A Mon 8:00–12:00; B from 13:00, a working day, to Tue 12:00; C 30 minutes later, 13:30–15:00.
        assert_eq!(s.tasks[&a].finish_at, at("2026-01-05", 12, 0));
        assert_eq!((s.tasks[&b].start_at, s.tasks[&b].finish_at), (at("2026-01-05", 13, 0), at("2026-01-06", 12, 0)));
        assert_eq!((s.tasks[&c].start_at, s.tasks[&c].finish_at), (at("2026-01-06", 13, 30), at("2026-01-06", 15, 0)));
        assert_eq!(s.tasks[&a].slack, 0);
    }

    /// A short Friday (8:00–12:00) holds half a day of work: a 2-day task from Thursday works
    /// Thursday, Friday morning and Monday morning. Constraint dates on days off land on the
    /// working time either side: Finish No Later Than a Saturday is the end of Friday.
    #[test]
    fn working_times_set_how_much_a_day_holds() {
        let mut p = Project::new("t", date("2026-01-08"));
        p.calendar.set_weekday_times(4, vec![crate::parse_working_time("8:00-12:00").unwrap()]).unwrap();
        let a = p.add_task("A", 2 * D).unwrap();
        let b = p.add_task("B", D).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::FinishNoLaterThan(date("2026-01-10").into());
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&a].start_at, s.tasks[&a].finish_at), (at("2026-01-08", 8, 0), at("2026-01-12", 12, 0)));
        assert_eq!(s.tasks[&b].late_finish, date("2026-01-09"));
        // B must finish by Friday 12:00, so it may start as late as Thursday 12:00: 4 hours of slack.
        assert_eq!(s.tasks[&b].slack, 240);
    }

    /// Issue #74: a milestone Start No Earlier Than a Saturday sits at Monday 8:00. A summary
    /// finish-to-finish after it, over one 1-day subtask, finishes at that moment too (Friday
    /// 8:00 – Monday 8:00, a day of working time), not at Friday 17:00 before it; so does a task
    /// finish-to-finish after the summary. Working time, and so slack, is the same either way.
    #[test]
    fn a_finish_to_finish_successor_never_finishes_before_a_milestone_at_the_start_of_a_day() {
        let mut p = Project::new("t", date("2026-01-05"));
        let m = p.add_task("M", 0).unwrap();
        let s = p.add_task("S", 0).unwrap();
        let a = p.add_task("A", D).unwrap();
        let b = p.add_task("B", D).unwrap();
        p.task_mut(a).unwrap().outline_level = 2;
        p.task_mut(m).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-10").into());
        p.set_preds(s, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        p.set_preds(b, parse_preds("2FF", &crate::Options::default()).unwrap()).unwrap();
        let sch = schedule(&p).unwrap();
        let t = |id| sch.tasks[&id];
        assert_eq!((t(m).start_at, t(m).finish_at), (at("2026-01-12", 8, 0), at("2026-01-12", 8, 0)));
        for id in [s, a, b] {
            assert_eq!((t(id).start_at, t(id).finish_at), (at("2026-01-09", 8, 0), at("2026-01-12", 8, 0)), "{id:?}");
        }
        assert_eq!(t(a).slack, 0);
        assert_eq!(sch.finish, date("2026-01-12"));
    }

    /// Issue #60: with a lag or lead, a finish-to-finish or start-to-finish successor of a
    /// milestone at the start of a day finishes at the end of working time, as files from M1 did:
    /// a day after Wednesday 8:00 is the end of Wednesday, not Thursday 8:00, and a day before it
    /// the end of Monday. With no lag it finishes at the milestone's moment (#74).
    #[test]
    fn a_lag_after_a_milestone_at_the_start_of_a_day_ends_at_the_end_of_working_time() {
        let mut p = Project::new("t", date("2026-01-05"));
        let m = p.add_task("M", 0).unwrap();
        p.task_mut(m).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-01-07").into());
        let cases = [
            ("1FF+1d", "2026-01-07", 8, "2026-01-07", 17),
            ("1SF+1d", "2026-01-07", 8, "2026-01-07", 17),
            ("1FF-1d", "2026-01-05", 8, "2026-01-05", 17),
        ];
        let ids: Vec<TaskId> = cases
            .iter()
            .map(|(preds, ..)| {
                let id = p.add_task("T", D).unwrap();
                p.set_preds(id, parse_preds(preds, &crate::Options::default()).unwrap()).unwrap();
                id
            })
            .collect();
        let none = p.add_task("T", D).unwrap();
        p.set_preds(none, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        let sch = schedule(&p).unwrap();
        assert_eq!(sch.tasks[&m].start_at, at("2026-01-07", 8, 0));
        for (id, (preds, sd, sh, fd, fh)) in ids.iter().zip(cases) {
            let t = sch.tasks[id];
            assert_eq!((t.start_at, t.finish_at), (at(sd, sh, 0), at(fd, fh, 0)), "{preds}");
            assert_eq!((t.start, t.finish), (date(sd), date(fd)), "{preds}: a one-day task on one day");
        }
        assert_eq!(sch.tasks[&none].finish_at, at("2026-01-07", 8, 0), "no lag: the milestone's moment");
    }

    #[test]
    fn a_summary_milestone_must_start_on_has_no_late_start_before_its_start() {
        let mut p = Project::new("t", date("2026-01-05"));
        let sum = p.add_task("T0", 0).unwrap();
        let sub = p.add_task("T1", 0).unwrap();
        p.task_mut(sub).unwrap().outline_level = 2;
        p.task_mut(sum).unwrap().constraint = Constraint::MustStartOn(date("2026-01-06").into());
        for n in ["Ann", "Bob", "Cat"] {
            p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap();
        }
        let sch = schedule(&p).unwrap();
        for id in [sum, sub] {
            let t = sch.tasks[&id];
            assert!(t.slack < 0 || t.late_start >= t.start, "{id:?}: {t:?}");
        }
    }

    #[test]
    fn a_calendar_with_no_working_days_is_an_error() {
        let mut p = Project::new("t", date("2026-01-05"));
        p.add_task("A", D).unwrap();
        p.calendar.working = [false; 7];
        assert!(schedule(&p).is_err());
    }

    /// A start and finish moment and the progress fields left out: what scheduling decides.
    fn when(s: &Schedule) -> Vec<(TaskId, Moment, Moment, i64, bool, bool)> {
        let mut out: Vec<_> = s.tasks.iter().map(|(id, d)| (*id, d.start_at, d.finish_at, d.slack, d.critical, d.constraint_conflict)).collect();
        out.sort_by_key(|x| x.0);
        out
    }

    proptest::proptest! {
        /// Random plans (outline, links, constraints including As Late As Possible, a resource on a
        /// calendar of its own) with random actuals: the same dates twice; a started task starts
        /// exactly at its actual start and a complete one finishes at its actual finish, never
        /// critical; and a plan whose only actuals sit on summaries (which the scheduler doesn't
        /// read) schedules exactly as with none.
        #[test]
        fn actuals_pin_their_dates_and_schedule_deterministically(
            levels in proptest::collection::vec(0u32..4, 1..10),
            durations in proptest::collection::vec(0i64..6, 10),
            links in proptest::collection::vec((0usize..10, 0u32..12, 0u8..4, -2i64..3), 0..10),
            constraints in proptest::collection::vec((0usize..10, 0u8..8, 0i64..30), 0..4),
            actuals in proptest::collection::vec((0usize..10, -3i64..25, 0u16..=1440, proptest::option::of(0i64..6), 0i64..3000), 0..6),
            assigned in proptest::collection::vec(0usize..10, 0..4),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * D).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    p.task_mut(id).unwrap().preds.push(crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days });
                }
            }
            for (row, ty, day) in constraints {
                let d = timed(date("2026-01-01").add_days(day).unwrap(), day);
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            // Ann, off on Wednesday 7 January, works some of the tasks.
            let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
            p.set_resource_exception(ann, date("2026-01-07"), vec![]).unwrap();
            for row in assigned {
                if let Some(&id) = ids.get(row) {
                    let d = p.task(id).unwrap().duration;
                    if d > 0 && !p.is_summary(id) && !p.assignments.iter().any(|a| a.task == id) {
                        p.assignments.push(crate::Assignment { task: id, resource: ann, units: Units::Work(10_000), work: d, duration: d, baselines: Vec::new(), rate_table: 0, contour: Default::default(), shape: None, delay: 0, leveling_delay: 0, overtime: 0, notes: String::new(), hyperlink: Default::default(), actual_cost: None, actual_work: None, custom: Default::default(), actual_cost_days: Default::default() });
                    }
                }
            }
            let bare = p.clone();
            let mut on_summaries = p.clone();
            for (row, day, minute, finish, done) in actuals {
                let Some(&id) = ids.get(row) else { continue };
                let start = Moment { date: date("2026-01-05").add_days(day).unwrap(), minute };
                let fin = finish.map(|k| Moment { date: start.date.add_days(k).unwrap(), minute: 1020 }.max(start));
                let t = p.task_mut(id).unwrap();
                (t.actual_start, t.actual_finish, t.actual_duration) = (Some(start), fin, done.min(t.duration));
                if on_summaries.is_summary(id) {
                    let t = on_summaries.task_mut(id).unwrap();
                    (t.actual_start, t.actual_finish, t.actual_duration) = (Some(start), fin, done);
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            match (schedule(&bare), schedule(&on_summaries)) {
                (Ok(a), Ok(b)) => proptest::prop_assert_eq!(when(&a), when(&b)),
                (a, b) => proptest::prop_assert_eq!(a.err(), b.err()),
            }
            let Ok(sch) = first else { return Ok(()) };
            for t in p.tasks.iter().filter(|t| !p.is_summary(t.id)) {
                let d = sch.tasks[&t.id];
                if let Some(a) = t.actual_start {
                    proptest::prop_assert_eq!(d.start_at, a, "{} moved off its actual start", t.name);
                }
                if let Some(f) = t.actual_finish {
                    proptest::prop_assert_eq!(d.finish_at, f, "{} moved off its actual finish", t.name);
                    proptest::prop_assert!(!d.critical, "{} is complete but critical", t.name);
                }
                proptest::prop_assert!(d.start_at <= d.finish_at, "{} finishes before it starts", t.name);
            }
        }
    }

    proptest::proptest! {
        /// Any outline with any links and constraints (as a damaged file could hold them, loops and
        /// summary-to-own-subtask links included) schedules or reports an error, never panics, and
        /// gives the same dates twice.
        #[test]
        fn summaries_with_links_and_constraints_never_panic(
            levels in proptest::collection::vec(0u32..5, 1..10),
            links in proptest::collection::vec((0usize..10, 0u32..12, 0u8..4, -3i64..4), 0..12),
            constraints in proptest::collection::vec((0usize..10, 0u8..8, 0i64..30), 0..5),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), (i % 4) as i64 * D).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    p.task_mut(id).unwrap().preds.push(crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days });
                }
            }
            for (row, ty, day) in constraints {
                let d = timed(date("2026-01-01").add_days(day).unwrap(), day);
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
        }
    }

    proptest::proptest! {
        /// Plans with links, constraints and summaries whose tasks have work resources on calendars
        /// of their own (leave, short and non-working weekdays, worked Saturdays): never a panic,
        /// the same dates twice, and every task spans its assignments, which each work as long as
        /// they should on their resource's calendar.
        #[test]
        fn resource_calendars_never_panic_and_tasks_span_their_assignments(
            levels in proptest::collection::vec(0u32..3, 1..10),
            durations in proptest::collection::vec(0i64..2000, 10),
            links in proptest::collection::vec((0usize..10, 0u32..12, 0u8..4, -2i64..3), 0..10),
            constraints in proptest::collection::vec((0usize..10, 0u8..8, 0i64..30), 0..4),
            leave in proptest::collection::vec((0usize..3, 0i64..40, 0u8..5), 0..12),
            weeks in proptest::collection::vec((0usize..3, 0usize..7, 0u8..5), 0..6),
            assigned in proptest::collection::vec((0usize..10, 0usize..3, 1u32..30_000), 0..14),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i]).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    let _ = p.set_preds(id, vec![crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days }]);
                }
            }
            for (row, ty, day) in constraints {
                let d = timed(date("2026-01-01").add_days(day).unwrap(), day);
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            let people: Vec<crate::ResourceId> =
                ["Ann", "Bob", "Cat"].iter().map(|n| p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap()).collect();
            // Leave, short days, and time outside the project's: worked weekends and holidays,
            // early mornings and evenings.
            let t = |s: &str| crate::parse_working_time(s).unwrap();
            let morning = vec![t("8:00-12:00")];
            let long_day = vec![t("6:00-10:00"), t("14:00-20:00")];
            for (r, day, kind) in leave {
                let times = [vec![], morning.clone(), vec![t("9:00-13:00")], crate::DEFAULT_WORKING_TIMES.to_vec(), long_day.clone()][usize::from(kind)].clone();
                let _ = p.set_resource_exception(people[r], date("2026-01-05").add_days(day).unwrap(), times);
            }
            for (r, weekday, kind) in weeks {
                let times = [None, Some(vec![]), Some(morning.clone()), Some(crate::DEFAULT_WORKING_TIMES.to_vec()), Some(long_day.clone())][usize::from(kind)].clone();
                let _ = p.set_resource_weekday_times(people[r], weekday, times);
            }
            for (row, r, units) in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, people[r], Some(crate::Units::Work(units)));
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            let Ok(sch) = first else { return Ok(()) };
            // Every summary spans its subtasks; nothing with slack to spare starts late before it starts.
            let outline = Outline::of(&p);
            for (row, t) in p.tasks.iter().enumerate() {
                let me = sch.tasks[&t.id];
                if me.slack >= 0 {
                    proptest::prop_assert!(me.late_start >= me.start, "{} late start {:?} before start {:?}", t.name, me.late_start, me.start);
                }
                if outline.is_summary(row) {
                    for sub in p.tasks.get(row + 1..outline.subtree_end(row)).into_iter().flatten() {
                        let s = sch.tasks[&sub.id];
                        proptest::prop_assert!(me.start_at <= s.start_at && s.finish_at <= me.finish_at, "{} doesn't span {}", t.name, sub.name);
                    }
                } else if t.duration > 0 && !sch.assignments.keys().any(|(task, _)| *task == t.id) {
                    // On the project calendar, whatever the resources work: its duration there,
                    // from the start of a working minute of the project's.
                    let cal = &p.calendar;
                    proptest::prop_assert_eq!(cal.count_to(p.start, me.finish_at) - cal.count_to(p.start, me.start_at), t.duration, "{}", t.name);
                    proptest::prop_assert!(cal.times_on(me.start_at.date).iter().any(|w| w.from <= me.start_at.minute && me.start_at.minute < w.to), "{} starts outside the project's time", t.name);
                }
            }
            for ((task, r), (a, b)) in sch.assignments.iter() {
                let t = sch.tasks[task];
                proptest::prop_assert!(t.start_at <= *a && *b <= t.finish_at, "{task:?} doesn't span {r:?}");
                let x = p.assignments_of(*task).find(|x| x.resource == *r).unwrap();
                let cal = p.resource_calendar(*r).unwrap();
                proptest::prop_assert_eq!(cal.count_to(p.start, *b) - cal.count_to(p.start, *a), x.duration, "{:?} on {:?}", r, task);
            }
        }
    }

    /// The last working day on or before `d`: where a finish-type date lands.
    fn workday_back(p: &Project, d: Date) -> Date {
        let mut d = d;
        for _ in 0..7 {
            if p.calendar.is_workday(d) {
                break;
            }
            d = d.add_days(-1).unwrap();
        }
        d
    }

    /// Nested summaries 40 deep, each Finish No Earlier Than a later date than the one inside it,
    /// over a subtask fixed by Must Start On and one linked after it: the searches stay within
    /// their bounds, the outermost lands on its date, and the dates come out the same twice.
    #[test]
    fn deeply_nested_finish_holds_are_bounded_and_land_on_their_dates() {
        let mut p = Project::new("t", date("2026-01-05"));
        let depth = 40u32;
        for l in 0..depth {
            let id = p.add_task(format!("S{l}"), D).unwrap();
            let t = p.task_mut(id).unwrap();
            t.outline_level = l + 1;
            t.constraint = Constraint::FinishNoEarlierThan(date("2026-03-02").add_days(i64::from(depth - l)).unwrap().into());
        }
        let a = p.add_task("A", 2 * D).unwrap();
        let b = p.add_task("B", 3 * D).unwrap();
        for id in [a, b] {
            p.task_mut(id).unwrap().outline_level = depth + 1;
        }
        p.task_mut(a).unwrap().constraint = Constraint::MustStartOn(date("2026-01-05").into());
        p.set_preds(b, parse_preds(&a.0.to_string(), &crate::Options::default()).unwrap()).unwrap();
        let first = schedule(&p).unwrap();
        assert_eq!(first, schedule(&p).unwrap());
        let outer = p.tasks[0].id;
        let cd = date("2026-03-02").add_days(i64::from(depth)).unwrap();
        assert_eq!(p.tasks[0].constraint, Constraint::FinishNoEarlierThan(cd.into()));
        assert_eq!(first.tasks[&outer].finish, workday_back(&p, cd));
    }

    proptest::proptest! {
        /// Finish-type holds on summaries (Finish No Earlier Than, finish-to-finish and
        /// start-to-finish links into them) over subtasks that are As Soon As Possible or Start No
        /// Earlier Than: every such summary finishes on or after its date, never panics, and gives
        /// the same dates twice.
        #[test]
        fn finish_holds_on_summaries_are_met_and_deterministic(
            levels in proptest::collection::vec(0u32..5, 1..12),
            links in proptest::collection::vec((0usize..12, 0u32..14, 0u8..4, -3i64..4), 0..14),
            constraints in proptest::collection::vec((0usize..12, 0u8..2, 0i64..40), 0..6),
            durations in proptest::collection::vec(0i64..6, 12),
        ) {
            let mut p = Project::new("t", date("2026-01-05"));
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * D).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let Some(&id) = ids.get(succ) {
                    p.task_mut(id).unwrap().preds.push(crate::Link { pred: TaskId(pred), kind: kinds[usize::from(kind)], lag: lag * D, lag_unit: crate::DurationUnit::Days });
                }
            }
            for (row, ty, day) in constraints {
                let d = timed(date("2026-01-01").add_days(day).unwrap(), day);
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint =
                        if ty == 0 { Constraint::StartNoEarlierThan(d) } else { Constraint::FinishNoEarlierThan(d) };
                }
            }
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            let Ok(sch) = first else { return Ok(()) };
            for t in p.tasks.iter().filter(|t| p.is_summary(t.id)) {
                let finish = sch.tasks[&t.id].finish;
                if let Constraint::FinishNoEarlierThan(cd) = t.constraint
                    && cd.date >= p.start
                {
                    proptest::prop_assert!(finish >= workday_back(&p, cd.date), "{} finishes {finish:?} before {cd:?}", t.name);
                }
                for l in t.preds.iter().filter(|l| l.kind == LinkKind::FF && l.lag == 0) {
                    let Some(pd) = sch.tasks.get(&l.pred) else { continue };
                    proptest::prop_assert!(finish >= pd.finish, "{} finishes {finish:?} before its FF predecessor", t.name);
                }
            }
        }
    }

    /// `date`, on some days with a time.
    fn timed(date: Date, day: i64) -> ConstraintDate {
        let minute = match day.rem_euclid(4) {
            0 => Some(780),
            1 => Some(1439),
            _ => None,
        };
        ConstraintDate { date, minute }
    }

    /// The plan scheduled twice: as it is, and with Ann's own `weekday` set to exactly the
    /// project calendar's times for it, which changes nothing she works. Her tasks are then walked
    /// on her calendar rather than counted as plain offsets; the dates must not care.
    fn with_and_without_own_weekday(p: &Project, ann: crate::ResourceId, weekday: usize) -> (Schedule, Schedule) {
        let mut own = p.clone();
        own.set_resource_weekday_times(ann, weekday, Some(p.calendar.weekday_times(weekday).to_vec())).unwrap();
        (schedule(p).unwrap(), schedule(&own).unwrap())
    }

    fn tuesday() -> usize {
        usize::from(date("2026-03-03").weekday())
    }

    /// Monday 2026-03-02. P (1 day) → A (3 days, Ann), A Finish No Later Than Tuesday: A may start
    /// as late as a day before the project start, so it has −2 days of slack (LS −1 day, early
    /// start day 1), and P, which must finish by then, −2 days too. Walked back on Ann's calendar
    /// the late start used to stop at the project start (−1 day for A, 0 for P).
    #[test]
    fn a_late_start_before_the_project_start_gives_negative_slack_on_a_resource_calendar() {
        let mut p = Project::new("t", date("2026-03-02"));
        let pre = p.add_task("P", D).unwrap();
        let a = p.add_task("A", 3 * D).unwrap();
        p.set_preds(a, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(a).unwrap().constraint = Constraint::FinishNoLaterThan(date("2026-03-03").into());
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(a, ann, Some(crate::Units::Work(10_000))).unwrap();
        let (plain, own) = with_and_without_own_weekday(&p, ann, tuesday());
        assert_eq!((plain.tasks[&pre].slack, plain.tasks[&a].slack), (-2 * D, -2 * D));
        assert_eq!(own.tasks, plain.tasks);
    }

    /// B (3 days, Ann) finish-to-finish after A (1 day) would start two days before the project
    /// start, so the project start drives it, not the link, on Ann's calendar too (her walk back
    /// used to stop at the start, tie with it and name the link).
    #[test]
    fn a_link_that_reaches_before_the_project_start_does_not_drive_on_a_resource_calendar() {
        let mut p = Project::new("t", date("2026-03-02"));
        p.add_task("A", D).unwrap();
        let b = p.add_task("B", 3 * D).unwrap();
        p.set_preds(b, parse_preds("1FF", &crate::Options::default()).unwrap()).unwrap();
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(b, ann, Some(crate::Units::Work(10_000))).unwrap();
        let (plain, own) = with_and_without_own_weekday(&p, ann, tuesday());
        assert_eq!(plain.tasks[&b].driver, Driver::ProjectStart);
        assert_eq!(own.tasks, plain.tasks);
    }

    /// B (1 day, Ann) start-to-finish after a milestone that must start on Wednesday (8:00)
    /// finishes at that moment, not at Tuesday 17:00 (the same working minute), on Ann's calendar
    /// too: the walk's finish used to keep the end of the day before.
    #[test]
    fn a_finish_held_to_the_start_of_a_day_is_that_moment_on_a_resource_calendar() {
        let mut p = Project::new("t", date("2026-03-02"));
        let m = p.add_task("M", 0).unwrap();
        p.task_mut(m).unwrap().constraint = Constraint::MustStartOn(date("2026-03-04").into());
        let b = p.add_task("B", D).unwrap();
        p.set_preds(b, parse_preds("1SF", &crate::Options::default()).unwrap()).unwrap();
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(b, ann, Some(crate::Units::Work(10_000))).unwrap();
        let (plain, own) = with_and_without_own_weekday(&p, ann, tuesday());
        assert_eq!((plain.tasks[&b].start_at, plain.tasks[&b].finish_at), (at("2026-03-03", 8, 0), at("2026-03-04", 8, 0)));
        assert_eq!(own.tasks, plain.tasks);
    }

    /// Monday 2026-03-02; Cat also works Saturday mornings (8:00-12:00). Summary S, Start No
    /// Earlier Than Monday 9th, over milestone M; B (2 hours, Cat) after S, Start No Later Than
    /// Saturday 7th, so it starts Saturday 8:00. S and M must finish by then: the end of Friday,
    /// the same working minute on the project calendar as Monday 8:00, where they are. No slack,
    /// and the late dates are Monday, not Friday (they used to be Friday: a late start before the
    /// start with no negative slack).
    #[test]
    fn a_milestone_with_no_slack_keeps_its_late_dates_on_its_day_beside_a_resource_saturday() {
        let mut p = Project::new("t", date("2026-03-02"));
        let s = p.add_task("S", 0).unwrap();
        p.task_mut(s).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-03-09").into());
        let m = p.add_task("M", 0).unwrap();
        p.task_mut(m).unwrap().outline_level = 2;
        let b = p.add_task("B", 120).unwrap();
        p.set_preds(b, parse_preds("1", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::StartNoLaterThan(date("2026-03-07").into());
        let cat = p.add_resource(Some("Cat"), crate::ResourceType::Work, None).unwrap();
        p.set_resource_weekday_times(cat, 5, Some(vec![crate::parse_working_time("8:00-12:00").unwrap()])).unwrap();
        p.assign(b, cat, Some(crate::Units::Work(10_000))).unwrap();
        let sch = schedule(&p).unwrap();
        assert_eq!(sch.tasks[&b].start_at, at("2026-03-07", 8, 0));
        for id in [s, m] {
            let t = sch.tasks[&id];
            assert_eq!((t.start, t.slack), (date("2026-03-09"), 0), "{id:?}");
            assert_eq!((t.late_start, t.late_finish), (date("2026-03-09"), date("2026-03-09")), "{id:?}");
        }
    }

    /// As above, but the summary holds A (1 hour, Cat), and milestone B is start-to-start after
    /// the summary, Start No Later Than Saturday 7th. Walked back on Cat's calendar A could start
    /// Saturday 8:00, four of her hours before Monday 8:00, but slack counts on the project
    /// calendar, where those are the same minute: no slack, and late dates on Monday, not
    /// Saturday.
    #[test]
    fn a_late_start_before_the_start_only_by_a_resources_own_time_is_no_slack() {
        let mut p = Project::new("t", date("2026-03-02"));
        let s = p.add_task("S", 0).unwrap();
        p.task_mut(s).unwrap().constraint = Constraint::StartNoEarlierThan(date("2026-03-09").into());
        let a = p.add_task("A", 60).unwrap();
        p.task_mut(a).unwrap().outline_level = 2;
        let b = p.add_task("B", 0).unwrap();
        p.set_preds(b, parse_preds("1SS", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::StartNoLaterThan(date("2026-03-07").into());
        let cat = p.add_resource(Some("Cat"), crate::ResourceType::Work, None).unwrap();
        p.set_resource_weekday_times(cat, 5, Some(vec![crate::parse_working_time("8:00-12:00").unwrap()])).unwrap();
        p.assign(a, cat, Some(crate::Units::Work(10_000))).unwrap();
        let sch = schedule(&p).unwrap();
        let t = sch.tasks[&a];
        assert_eq!((t.start, t.slack), (date("2026-03-09"), 0));
        assert_eq!((t.late_start, t.late_finish), (date("2026-03-09"), date("2026-03-09")));
    }

    proptest::proptest! {
        /// A resource whose own weekday is exactly the project calendar's times for it works just
        /// as one with no calendar of its own, so the plan schedules the same: every task's dates,
        /// late dates, slack and driver, the finish and the summaries' durations. Plans with
        /// summaries, links with lags and leads, every constraint type (dates before the start
        /// too, As Late As Possible), deadlines, a project holiday and the other resource's leave.
        #[test]
        fn a_resource_weekday_equal_to_the_projects_changes_no_dates(
            levels in proptest::collection::vec(0u32..3, 2..9),
            durations in proptest::collection::vec(0i64..9, 9),
            links in proptest::collection::vec((0usize..9, 0usize..9, 0u8..4, -2i64..3), 0..9),
            constraints in proptest::collection::vec((0usize..9, 0u8..8, -3i64..16), 0..4),
            deadlines in proptest::collection::vec((0usize..9, 0i64..14), 0..2),
            assigned in proptest::collection::vec((0usize..9, 0usize..2, 0usize..4), 0..10),
            holiday in proptest::option::of(0i64..10),
            leave in proptest::option::of(0i64..10),
            weekday in 0usize..7,
        ) {
            let start = date("2026-03-02");
            let mut p = Project::new("t", start);
            if let Some(day) = holiday {
                p.calendar.add_exception(start.add_days(day).unwrap(), false).unwrap();
            }
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * 240).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let (Some(&s), Some(&pr)) = (ids.get(succ), ids.get(pred)) {
                    let _ = p.set_preds(s, vec![crate::Link { pred: pr, kind: kinds[usize::from(kind)], lag: lag * 240, lag_unit: crate::DurationUnit::Hours }]);
                }
            }
            for (row, ty, day) in constraints {
                let d = timed(start.add_days(day).unwrap(), day);
                let c = [Constraint::Asap, Constraint::StartNoEarlierThan(d), Constraint::FinishNoEarlierThan(d), Constraint::StartNoLaterThan(d),
                    Constraint::FinishNoLaterThan(d), Constraint::MustStartOn(d), Constraint::MustFinishOn(d), Constraint::AsLateAsPossible][usize::from(ty)];
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = c;
                }
            }
            for (row, day) in deadlines {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().deadline = Some(start.add_days(day).unwrap());
                }
            }
            let people: Vec<crate::ResourceId> =
                ["Ann", "Bob"].iter().map(|n| p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap()).collect();
            for (row, r, units) in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, people[r], Some(crate::Units::Work([2500, 5000, 10_000, 20_000][units])));
                }
            }
            if let Some(day) = leave {
                p.set_resource_exception(people[1], start.add_days(day).unwrap(), vec![]).unwrap();
            }
            let mut own = p.clone();
            own.set_resource_weekday_times(people[0], weekday, Some(p.calendar.weekday_times(weekday).to_vec())).unwrap();
            match (schedule(&p), schedule(&own)) {
                (Ok(a), Ok(b)) => {
                    for (id, x) in &a.tasks {
                        proptest::prop_assert_eq!(Some(x), b.tasks.get(id), "{:?}", id);
                    }
                    proptest::prop_assert_eq!(a.tasks.len(), b.tasks.len());
                    proptest::prop_assert_eq!((a.finish, a.rolled_up), (b.finish, b.rolled_up));
                }
                (a, b) => proptest::prop_assert_eq!(a.err(), b.err()),
            }
        }
    }

    /// The worked example in the module notes: B (1 day, As Late As Possible) → C (2 days), beside
    /// A (5 days). B is held at its late start, Wednesday; C follows, Thursday–Friday; neither
    /// has slack and the finish stays Friday.
    #[test]
    fn as_late_as_possible_takes_the_late_dates() {
        let mut p = Project::new("t", date("2026-01-05"));
        p.add_task("A", 5 * D).unwrap();
        let b = p.add_task("B", D).unwrap();
        let c = p.add_task("C", 2 * D).unwrap();
        p.set_preds(c, parse_preds("2", &crate::Options::default()).unwrap()).unwrap();
        p.task_mut(b).unwrap().constraint = Constraint::AsLateAsPossible;
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&b].start_at, s.tasks[&b].finish_at), (at("2026-01-07", 8, 0), at("2026-01-07", 17, 0)));
        assert_eq!((s.tasks[&c].start, s.tasks[&c].finish), (date("2026-01-08"), date("2026-01-09")));
        assert_eq!((s.tasks[&b].slack, s.tasks[&c].slack), (0, 0));
        assert_eq!(s.finish, date("2026-01-09"));
    }

    proptest::proptest! {
        /// Plans with summaries, links with lags and leads, Start No Earlier Than dates, deadlines
        /// and a resource on leave, some tasks As Late As Possible: the same dates twice, no
        /// later project finish than with every task As Soon As Possible, no task earlier than it
        /// would be then (unless a summary has a finish-type link), and each As Late As Possible task (not a summary) with no slack left
        /// unless its links hold it past its late start.
        #[test]
        fn as_late_as_possible_keeps_the_finish_and_moves_nothing_earlier(
            levels in proptest::collection::vec(0u32..3, 1..10),
            durations in proptest::collection::vec(0i64..9, 10),
            links in proptest::collection::vec((0usize..10, 0usize..10, 0u8..4, -2i64..3), 0..10),
            late in proptest::collection::vec(0usize..10, 1..5),
            snet in proptest::collection::vec((0usize..10, 0i64..12), 0..3),
            deadlines in proptest::collection::vec((0usize..10, 0i64..14), 0..2),
            assigned in proptest::collection::vec(0usize..10, 0..4),
            leave in proptest::option::of(0i64..10),
        ) {
            let start = date("2026-03-02");
            let mut p = Project::new("t", start);
            for (i, l) in levels.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), durations[i] * 240).unwrap();
                p.task_mut(id).unwrap().outline_level = *l;
            }
            let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
            let kinds = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF];
            for (succ, pred, kind, lag) in links {
                if let (Some(&s), Some(&pr)) = (ids.get(succ), ids.get(pred)) {
                    let _ = p.set_preds(s, vec![crate::Link { pred: pr, kind: kinds[usize::from(kind)], lag: lag * 240, lag_unit: crate::DurationUnit::Hours }]);
                }
            }
            for (row, day) in snet {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = Constraint::StartNoEarlierThan(start.add_days(day).unwrap().into());
                }
            }
            for (row, day) in deadlines {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().deadline = Some(start.add_days(day).unwrap());
                }
            }
            let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
            for row in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, ann, Some(crate::Units::Work(10_000)));
                }
            }
            if let Some(day) = leave {
                p.set_resource_exception(ann, start.add_days(day).unwrap(), vec![]).unwrap();
            }
            for row in late {
                if let Some(&id) = ids.get(row) {
                    p.task_mut(id).unwrap().constraint = Constraint::AsLateAsPossible;
                }
            }
            // The same plan with those tasks As Soon As Possible.
            let mut soon = p.clone();
            for t in soon.tasks.iter_mut().filter(|t| t.constraint == Constraint::AsLateAsPossible) {
                t.constraint = Constraint::Asap;
            }
            let asap = schedule(&soon);
            let first = schedule(&p);
            proptest::prop_assert_eq!(&first, &schedule(&p));
            let (Ok(asap), Ok(alap)) = (asap, first) else { return Ok(()) };
            // The project doesn't finish later: every task finishes by the latest finish as soon as
            // possible, counted in working minutes (the end of a working day and the start of the
            // next are the same working minute, which a milestone can show either way: see
            // `moments`).
            let at = |m: Moment| p.calendar.count_to(p.start, m);
            let end = asap.tasks.values().map(|d| at(d.finish_at)).max().unwrap_or(0);
            for t in &p.tasks {
                proptest::prop_assert!(at(alap.tasks[&t.id].finish_at) <= end, "{} finishes after the project", t.name);
            }
            // A finish-type link into a summary holds its subtasks only as much as its finish
            // needs: an As Late As Possible subtask finishing late lets the others start earlier.
            let finish_holds = p.tasks.iter().any(|t| p.is_summary(t.id) && t.preds.iter().any(|l| matches!(l.kind, LinkKind::FF | LinkKind::SF)));
            // A start-to-start or start-to-finish link from a summary holds an As Late As Possible
            // subtask before its late start (its start cap: see `backward`), so it keeps some
            // slack; and a task walked on a resource calendar spans its leave once it moves, which
            // the late dates of its start-type successors count. Otherwise ES = LS exactly.
            let start_caps = !p.assignments.is_empty()
                || p.tasks.iter().any(|t| t.preds.iter().any(|l| matches!(l.kind, LinkKind::SS | LinkKind::SF) && p.is_summary(l.pred)));
            for t in &p.tasks {
                let (a, b) = (&asap.tasks[&t.id], &alap.tasks[&t.id]);
                if !finish_holds {
                    proptest::prop_assert!(b.start_at >= a.start_at, "{} moved earlier: {:?} before {:?}", t.name, b.start_at, a.start_at);
                }
                if t.constraint == Constraint::AsLateAsPossible && !p.is_summary(t.id) && b.driver == Driver::Constraint && !start_caps {
                    proptest::prop_assert_eq!(b.slack, 0, "{} keeps slack", t.name);
                }
            }
        }
    }

    /// A (4 days) turns out longer after B, which follows it, was started and half done: the rest of B
    /// waits for it. Turned off, B runs straight on and its slack is negative.
    #[test]
    fn the_rest_of_a_task_in_progress_waits_for_a_late_predecessor() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let (a, b, c) = (p.add_task("A", 4 * 480).unwrap(), p.add_task("B", 2 * 480).unwrap(), p.add_task("C", 480).unwrap());
        p.task_mut(b).unwrap().preds = crate::parse_preds("1", &crate::Options::default()).unwrap().into();
        p.task_mut(c).unwrap().preds = crate::parse_preds("2", &crate::Options::default()).unwrap().into();
        let start = Moment { date: "2026-01-05".parse().unwrap(), minute: 480 };
        p.set_progress(b, &crate::Progress { percent: Some(50), actual_start: Some(start), ..Default::default() }).unwrap();
        // C is begun too, a quarter done, and waits for B in its turn.
        p.set_progress(c, &crate::Progress { percent: Some(25), actual_start: Some(start), ..Default::default() }).unwrap();
        let day = |s: &Schedule, id: TaskId| (s.tasks[&id].start_at.date.to_string(), s.tasks[&id].finish_at.date.to_string());
        let s = schedule(&p).unwrap();
        assert_eq!(day(&s, b), ("2026-01-05".into(), "2026-01-09".into()));
        assert_eq!(s.segments[&b][1].0, Moment { date: "2026-01-09".parse().unwrap(), minute: 480 });
        assert_eq!(day(&s, c), ("2026-01-05".into(), "2026-01-12".into()));
        assert_eq!([a, b, c].map(|t| (s.tasks[&t].slack, s.tasks[&t].constraint_conflict)), [(0, false); 3]);
        assert!(p.tasks.iter().all(|t| t.splits.is_empty()), "worked out, not kept");
        // More of it done: through the break, which is kept from then on.
        p.set_progress(b, &crate::Progress { percent: Some(75), ..Default::default() }).unwrap();
        assert_eq!(p.task(b).unwrap().splits, [crate::Split::new(480, 3 * 480)]);
        assert_eq!(day(&schedule(&p).unwrap(), b), ("2026-01-05".into(), "2026-01-09".into()));
        p.task_mut(b).unwrap().splits.clear();
        p.options.whole_in_progress = true;
        let s = schedule(&p).unwrap();
        assert_eq!(day(&s, b), ("2026-01-05".into(), "2026-01-06".into()));
        assert!(s.tasks[&b].constraint_conflict && s.tasks[&b].slack < 0);
    }

    /// Started with nothing done: the start is what happened, and all the work waits. What follows
    /// it isn't brought forward.
    #[test]
    fn a_started_task_with_nothing_done_waits_for_a_late_predecessor() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, days) in [("A", 4), ("B", 2), ("C", 1)] {
            p.add_task(name, days * 480).unwrap();
        }
        let [a, b, c] = [p.tasks[0].id, p.tasks[1].id, p.tasks[2].id];
        p.task_mut(b).unwrap().preds = crate::parse_preds("1", &crate::Options::default()).unwrap().into();
        p.task_mut(c).unwrap().preds = crate::parse_preds("2", &crate::Options::default()).unwrap().into();
        let start = Moment { date: "2026-01-06".parse().unwrap(), minute: 480 };
        p.set_progress(b, &crate::Progress { actual_start: Some(start), ..Default::default() }).unwrap();
        let day = |s: &Schedule, id: TaskId| (s.tasks[&id].start_at.date.to_string(), s.tasks[&id].finish_at.date.to_string());
        let s = schedule(&p).unwrap();
        assert_eq!((day(&s, b), day(&s, c)), (("2026-01-06".into(), "2026-01-12".into()), ("2026-01-13".into(), "2026-01-13".into())));
        assert_eq!([a, b, c].map(|t| (s.tasks[&t].slack, s.tasks[&t].constraint_conflict)), [(0, false); 3]);
        let resumes = Moment { date: "2026-01-09".parse().unwrap(), minute: 480 };
        assert_eq!(s.segments[&b], [(start, start), (resumes, s.tasks[&b].finish_at)]);
        // The same with someone on it, whose work is all after the wait.
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(b, ann, None).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!(day(&s, b), ("2026-01-06".into(), "2026-01-12".into()));
        let used = crate::usage(&p, &s).unwrap();
        let days: Vec<String> = used.resource(ann).unwrap().days.iter().filter(|(_, n)| **n > 0).map(|(d, _)| d.to_string()).collect();
        assert_eq!(days, ["2026-01-09", "2026-01-12"]);
        // Half done: that was from its start, and only the rest waits. No break is kept but a real one.
        p.set_progress(b, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        p.task(b).unwrap().check_splits().unwrap();
        assert_eq!(day(&schedule(&p).unwrap(), b), ("2026-01-06".into(), "2026-01-09".into()));
    }

    /// The same when it is a summary over the task, or over that, that follows the late one. A
    /// constraint on the summary holds the task as it always did.
    #[test]
    fn a_started_task_waits_for_its_summary_s_late_predecessor() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, days) in [("A", 4), ("Phase", 1), ("Part", 1), ("B", 2), ("C", 1)] {
            p.add_task(name, days * 480).unwrap();
        }
        for (i, level) in [(1, 1), (2, 2), (3, 3), (4, 3)] {
            p.tasks[i].outline_level = level;
        }
        p.tasks[1].preds = crate::parse_preds("1", &crate::Options::default()).unwrap().into();
        let [a, phase, b, c] = [0, 1, 3, 4].map(|i| p.tasks[i].id);
        let start = Moment { date: "2026-01-05".parse().unwrap(), minute: 480 };
        p.set_progress(b, &crate::Progress { percent: Some(50), actual_start: Some(start), ..Default::default() }).unwrap();
        let day = |s: &Schedule, id: TaskId| (s.tasks[&id].start_at.date.to_string(), s.tasks[&id].finish_at.date.to_string());
        // A runs to the 8th; B's other day is the 9th, as is C, not started.
        let waits = |p: &Project| {
            let s = schedule(p).unwrap();
            assert_eq!((day(&s, b), day(&s, c)), (("2026-01-05".into(), "2026-01-09".into()), ("2026-01-09".into(), "2026-01-09".into())));
            assert_eq!([a, b, c].map(|t| (s.tasks[&t].slack, s.tasks[&t].free_slack, s.tasks[&t].constraint_conflict)), [(0, 0, false); 3]);
            assert_eq!(s.waits[&b], [crate::Split::new(480, 3 * 480)]);
        };
        waits(&p);
        // With someone on it, off on no day the project works; and then away on the 9th.
        let mut crewed = p.clone();
        let ann = crewed.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        crewed.assign(b, ann, None).unwrap();
        waits(&crewed);
        crewed.set_resource_exception(ann, "2026-01-09".parse().unwrap(), vec![]).unwrap();
        assert_eq!(day(&schedule(&crewed).unwrap(), b), ("2026-01-05".into(), "2026-01-12".into()));
        // Half as late, it waits half as long; and one that isn't late holds nothing.
        let mut early = p.clone();
        early.set_duration(a, 480, crate::DurationUnit::Days).unwrap();
        let s = schedule(&early).unwrap();
        assert_eq!((day(&s, b).1, s.waits.len()), ("2026-01-06".to_string(), 0));
        // Kept whole, or held by the summary's own date: as before, a conflict.
        let mut whole = p.clone();
        whole.options.whole_in_progress = true;
        let mut dated = p.clone();
        dated.task_mut(phase).unwrap().constraint = Constraint::StartNoEarlierThan("2026-01-19".parse().unwrap());
        for p in [whole, dated] {
            let s = schedule(&p).unwrap();
            assert!(s.tasks[&b].constraint_conflict && s.tasks[&b].slack < 0, "{:?}", day(&s, b));
        }
    }

    /// Each half done in the morning of the first day, before the one it follows: a half day each,
    /// one after another, however long the chain.
    #[test]
    fn a_long_chain_of_waiting_tasks_is_right() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for i in 0..401u32 {
            p.add_task(format!("T{i}"), 480).unwrap();
        }
        for i in 0..p.tasks.len() {
            let pred = i.checked_sub(1).map(|j| p.tasks[j].id);
            let t = &mut p.tasks[i];
            (t.actual_start, t.actual_duration) = (Some(Moment { date: p.start, minute: 480 }), 240);
            t.preds.extend(pred.map(|pred| crate::Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: crate::DurationUnit::Days }));
        }
        let s = schedule(&p).unwrap();
        // The first takes a day, the other 400 a half each: 201 working days.
        assert_eq!(s.finish.to_string(), "2026-10-12");
        assert!(s.tasks.values().all(|d| d.slack == 0));
    }
}
