//! Resource levelling: Level All resolves overallocation by delaying tasks, as Microsoft
//! Project's "Level resource assignments"; [`LevelOptions`] are its Leveling Options, and these their
//! defaults
//! (<https://support.microsoft.com/en-US/project/distribute-project-work-evenly-level-resource-assignments>):
//! overallocations are looked for **day by day**, the **Standard** levelling order decides which
//! task is delayed, levelling values are **cleared before levelling**, levelling may delay the
//! project finish, may adjust **individual assignments**, and may **split** remaining work.
//!
//! A delay is stored on the task as its **Leveling Delay** ([`crate::Task::leveling_delay`]),
//! working minutes of the project calendar after its links and constraint (or calendar minutes,
//! as Microsoft Project counts them: [`crate::Task::leveling_elapsed`]), and the scheduler adds
//! it: dates still come only from [`crate::schedule`]. Clear Leveling sets every delay back to
//! nothing.
//!
//! What moves work off a day depends on where the task stands:
//! - Work under way by that day, or on a started task, stops the evening before and goes on the
//!   next working day: a split ([`crate::Split::leveling`]), made longer day by day as needed.
//! - Work that would begin that day waits: only the overallocated resource's
//!   ([`crate::Assignment::leveling_delay`]) when others work on the task too, else the task.
//!   A Fixed Duration task always moves whole, as that could make it longer.
//!
//! Both can be turned off, for all tasks or for one ([`crate::Details::no_level_split`],
//! [`crate::Details::no_level_assignments`]); the task is then delayed whole.
//! lean: a split is the whole task's, also when one of several resources caused it; splits held by
//! an assignment if plans need them.
//!
//! The method, one round at a time:
//! 1. Schedule the plan and work out each work resource's usage ([`crate::usage`]).
//! 2. Take the earliest day any work resource is overallocated (more work than its Max Units
//!    allow on its calendar that day).
//! 3. For each resource overallocated that day, go through the tasks it works on that day in the
//!    Standard order, keeping each whose work still fits; the rest are moved to the start of
//!    the next working day. In the Standard order a task levelling can't
//!    move comes first, then one with successors (a predecessor) before one without, less total
//!    slack before more, an earlier start before a later one (slack and start as the plan had
//!    them before levelling, so the order never changes between rounds), a higher priority before
//!    a lower one, a constrained task before an As Soon As Possible one, and finally the higher
//!    row. The
//!    first task kept is always kept, even when its own work is more than the resource allows: a
//!    delay can't fix that.
//! 4. Repeat until no resource is overallocated on a day levelling can still do something about.
//!
//! Levelling never moves a summary task, a milestone, a task of priority [`MAX_PRIORITY`], one
//! that must start or finish on a date, a manually scheduled one unless told to, or an As Late As Possible one in a plan scheduled from its
//! start. Of a task that has started, only the work still to do can be split off. Material and cost resources are never overallocated, so
//! never levelled.
//!
//! Bounded and deterministic: a round always moves a task later, gives up on a task its delays
//! don't move, or gives up on a day; and the rounds are capped ([`MAX_LEVEL_ROUNDS`], fewer on a
//! large plan), so a plan that can't be levelled stops with a report of what is still
//! overallocated, the same way on every run. Nothing depends on hash order or the clock.

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::resource_calendar::{count_to, moment_at};
use crate::row_of::RowOf;
use crate::schedule::{schedule_dates, works};
use crate::split::MAX_SPLITS;
use crate::{Calendar, Constraint, Date, FULL_TIME, MAX_MINUTES, ModelError, Moment, Project, ResourceId, ResourceType, Split, Task, TaskId, usage};

/// A new task's priority, as in Microsoft Project.
pub const DEFAULT_PRIORITY: u32 = 500;
/// The highest priority: levelling never delays a task with it.
pub const MAX_PRIORITY: u32 = 1000;
/// Most rounds of levelling (each a reschedule). A large plan gets fewer: see `LEVEL_BUDGET`.
pub const MAX_LEVEL_ROUNDS: usize = 5_000;
/// Rounds × (tasks + assignments) levelling may spend in all, so a large plan's levelling takes
/// a bounded time: a 200-task plan with 300 assignments gets the full [`MAX_LEVEL_ROUNDS`], one
/// at the task cap a few.
const LEVEL_BUDGET: u64 = 5_000_000;
/// Times in a row a task's delay may grow without moving it before levelling leaves it where it
/// last moved to (a No Later Than date holding it, say).
const MAX_STRIKES: u32 = 3;
/// Most days looked ahead for the project calendar's next working day.
const MAX_LOOK_AHEAD: i64 = 3_700;

/// A priority in range: 0 to [`MAX_PRIORITY`].
pub fn check_priority(n: i64) -> Result<u32, ModelError> {
    u32::try_from(n)
        .ok()
        .filter(|p| *p <= MAX_PRIORITY)
        .ok_or_else(|| ModelError::Invalid(format!("a priority is between 0 and {MAX_PRIORITY}, not {n}")))
}

/// What Level All did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LevelReport {
    /// The tasks it delayed, or some of whose resources it did, top to bottom.
    pub delayed: Vec<TaskId>,
    /// The tasks it split, top to bottom.
    pub split: Vec<TaskId>,
    /// The work resources still overallocated afterwards, in Resource Sheet order, each with the
    /// first day it is: delaying tasks couldn't resolve it (one assignment alone over Max Units,
    /// tasks levelling may not move), or levelling stopped first.
    pub still_over: Vec<(ResourceId, Date)>,
    /// It stopped at its round cap before every overallocation it could resolve was resolved.
    pub stopped: bool,
    /// Rounds taken, each a reschedule.
    pub rounds: usize,
}

impl LevelReport {
    /// One line for the status bar or the command line.
    pub fn text(&self, p: &Project) -> String {
        let tasks = |n: usize| if n == 1 { "1 task".to_owned() } else { format!("{n} tasks") };
        let mut out = match (self.delayed.len(), self.split.len()) {
            (0, 0) if self.still_over.is_empty() => "Nothing to level: no resource is overallocated.".to_owned(),
            (0, 0) => "Levelling delayed no task.".to_owned(),
            (n, 0) => format!("Levelling delayed {}.", tasks(n)),
            (0, n) => format!("Levelling split {}.", tasks(n)),
            (n, m) => format!("Levelling delayed {} and split {}.", tasks(n), tasks(m)),
        };
        if self.stopped {
            out.push_str(&format!(" It stopped after {} rounds, the most it takes on a plan this size.", self.rounds));
        }
        if !self.still_over.is_empty() {
            let names: Vec<String> =
                self.still_over.iter().take(5).map(|(id, d)| format!("{} (from {d})", p.resource(*id).map_or("?", |r| r.name.as_str()))).collect();
            let more = self.still_over.len().saturating_sub(names.len());
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            out.push_str(&format!(" Still overallocated: {}{more}.", names.join(", ")));
        }
        out
    }
}

/// How much of a resource's time is looked at together: a week with too much work on Monday but
/// room on Friday is overallocated by the day and not by the week. By the minute or the hour, two
/// tasks at the same time are, though the day has room for both one after the other.
///
/// Work in other plans is known by the day: by the minute or the hour it takes the same share of the
/// resource all through its working day.
///
/// lean: by the minute or the hour Max Units are those of the moment the overlap begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LevelBasis {
    Minute,
    Hour,
    #[default]
    Day,
    Week,
    Month,
}

impl LevelBasis {
    pub const ALL: [LevelBasis; 5] = [LevelBasis::Minute, LevelBasis::Hour, LevelBasis::Day, LevelBasis::Week, LevelBasis::Month];
    pub const NAMES: [&'static str; 5] = ["Minute by Minute", "Hour by Hour", "Day by Day", "Week by Week", "Month by Month"];

    /// The least work over the room that counts, by the minute or the hour.
    fn least(self) -> Option<i64> {
        match self {
            LevelBasis::Minute => Some(1),
            LevelBasis::Hour => Some(60),
            LevelBasis::Day | LevelBasis::Week | LevelBasis::Month => None,
        }
    }

    pub fn name(self) -> &'static str {
        LevelBasis::NAMES.get(self as usize).copied().unwrap_or("Day by Day")
    }

    pub fn from_name(text: &str) -> Result<LevelBasis, ModelError> {
        crate::resource::pick(text.trim(), &LevelBasis::ALL, LevelBasis::name, "levelling basis")
    }

    /// The first day of the period `d` is in; weeks start on Monday.
    fn start(self, d: Date) -> Date {
        let back = match self {
            LevelBasis::Minute | LevelBasis::Hour | LevelBasis::Day => 0,
            LevelBasis::Week => i64::from(d.weekday()),
            LevelBasis::Month => i64::from(d.ymd().2) - 1,
        };
        d.add_days(-back).unwrap_or(d)
    }
}

/// Which of the tasks that clash is delayed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LevelOrder {
    /// The lower row.
    IdOnly,
    /// By links, slack, dates, priority and constraint (see the module).
    #[default]
    Standard,
    /// The lower priority, then as Standard.
    PriorityStandard,
}

impl LevelOrder {
    pub const ALL: [LevelOrder; 3] = [LevelOrder::IdOnly, LevelOrder::Standard, LevelOrder::PriorityStandard];
    pub const NAMES: [&'static str; 3] = ["ID Only", "Standard", "Priority, Standard"];

    pub fn name(self) -> &'static str {
        LevelOrder::NAMES.get(self as usize).copied().unwrap_or("Standard")
    }

    pub fn from_name(text: &str) -> Result<LevelOrder, ModelError> {
        crate::resource::pick(text.trim(), &LevelOrder::ALL, LevelOrder::name, "levelling order")
    }
}

/// Leveling Options, as a plan keeps them. The default is what Level All does in a plan without any.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LevelOptions {
    /// Levels after each edit that leaves an overallocation.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub automatic: bool,
    pub basis: LevelBasis,
    pub order: LevelOrder,
    /// Only overallocations from and to these days; none for no limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Date>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Date>,
    /// Delays no task by more than its slack, so the project's finish stays.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub within_slack: bool,
    /// Only these resources (Level Resource); empty for all.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceId>,
    /// Moves only these tasks and their subtasks (Level Selection), and clears only their delays; empty for all.
    /// Never kept in a plan.
    #[serde(skip)]
    pub tasks: Vec<TaskId>,
    /// Levels resources with the Proposed booking type too.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub proposed: bool,
    /// Adds to the levelling delays there are, instead of clearing them first.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub keep_delays: bool,
    /// Moves tasks whole: "Leveling can adjust individual assignments on a task" off.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub whole_tasks: bool,
    /// Stops no task part way: "Leveling can create splits in remaining work" off.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub no_splits: bool,
    /// Moves manually scheduled tasks too: the dates typed on them, which Clear Leveling doesn't
    /// put back.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub manual: bool,
}

/// The first day of each resource that is over at all.
fn first_days(over: &[(ResourceId, BTreeSet<Moment>)]) -> Vec<(ResourceId, Date)> {
    over.iter().filter_map(|(r, at)| at.first().map(|m| (*r, m.date))).collect()
}

impl LevelOptions {
    pub fn is_default(&self) -> bool {
        *self == LevelOptions::default()
    }

    /// Refuses a resource `p` doesn't have, and a range that ends before it begins.
    pub fn check(&self, p: &Project) -> Result<(), ModelError> {
        // A file can name very many, so no search of the resources for each.
        if !self.resources.is_empty() {
            let there: BTreeSet<ResourceId> = p.resources.iter().map(|r| r.id).collect();
            if let Some(r) = self.resources.iter().find(|r| !there.contains(r)) {
                return Err(ModelError::Invalid(format!("no resource {r}")));
            }
        }
        if self.from.zip(self.to).is_some_and(|(f, t)| t < f) {
            return Err(ModelError::Invalid("the levelling range ends before it begins".into()));
        }
        Ok(())
    }

    /// Each work resource of `p` to level, with its calendar, for its room each day.
    fn rooms(&self, p: &Project) -> BTreeMap<ResourceId, Room> {
        let only: BTreeSet<ResourceId> = self.resources.iter().copied().collect();
        let chosen = |r: &crate::Resource| {
            r.kind == ResourceType::Work
                && !r.details.no_leveling
                && (self.proposed || !r.details.proposed)
                && (only.is_empty() || only.contains(&r.id))
        };
        let each = p.resources.iter().filter(|r| chosen(r));
        let mut room: BTreeMap<ResourceId, Room> =
            each.map(|r| (r.id, Room { resource: r.clone(), cal: p.calendar_of(r).into_owned(), there: Vec::new() })).collect();
        if self.basis.least().is_some() && !p.other_plans.is_empty() {
            room.values_mut().for_each(|room| room.fill(&p.other_plans));
        }
        room
    }

    /// The periods each resource of `room` is over in, in the range.
    fn over_in(&self, load: &Load, room: &BTreeMap<ResourceId, Room>) -> Vec<(ResourceId, BTreeSet<Moment>)> {
        let first = self.from.map(|d| self.basis.start(d));
        let within = |d: Date| first.is_none_or(|f| f <= d) && self.to.is_none_or(|t| d <= t);
        let of_day = |r: &crate::ResourceUsage| {
            let days = room.get(&r.id)?.over(self.basis, r).into_iter().filter(|d| within(*d));
            Some((r.id, days.map(|date| Moment { date, minute: 0 }).collect()))
        };
        match load {
            Load::Days(u) => u.resources.iter().filter_map(of_day).collect(),
            Load::Times(work, least) => {
                let of = |(r, room): (&ResourceId, &Room)| {
                    Some((*r, over_from(work.get(r)?, room, *least).into_iter().filter(|m| within(m.date)).collect()))
                };
                room.iter().filter_map(of).collect()
            }
        }
    }
}

/// A task's place in the levelling order: the smaller is kept first. The Standard order's from the
/// fourth on, with what the other orders put before it; its row last.
type Key = (bool, Reverse<u32>, usize, bool, i64, Moment, Reverse<u32>, bool, usize);

/// A resource's room, and the periods it is over it.
struct Room {
    resource: crate::Resource,
    cal: Calendar,
    /// By the minute or the hour, when other plans take how much of it.
    there: Vec<Stretch>,
}

impl Room {
    /// The work `plans` give it: at its times, or a day's spread over its working time there.
    fn fill(&mut self, plans: &[crate::OtherPlan]) {
        let mut all = Vec::new();
        for o in plans {
            if let Some(times) = o.times.get(&self.resource.id) {
                all.extend(times.iter().map(|b| Stretch { task: ELSEWHERE, units: i64::from(b.units), from: b.from, to: b.to }));
                continue;
            }
            for (d, w) in o.work.get(&self.resource.id).into_iter().flatten() {
                let times = self.cal.times_on(*d);
                let (Some(first), Some(last)) = (times.first(), times.last()) else { continue };
                let units = w.saturating_mul(i64::from(FULL_TIME)).checked_div(self.cal.minutes_on(*d)).unwrap_or(0);
                let (from, to) = (Moment { date: *d, minute: first.from }, Moment { date: *d, minute: last.to });
                all.push(Stretch { task: ELSEWHERE, units, from, to });
            }
        }
        self.there = together(&all, &self.cal);
    }

    fn on(&self, day: Date) -> i128 {
        i128::from(self.resource.units_on(day)).saturating_mul(i128::from(self.cal.minutes_on(day)))
    }

    /// The room of the period of `basis` that starts on `start`.
    fn of(&self, basis: LevelBasis, start: Date) -> i128 {
        if basis == LevelBasis::Day {
            return self.on(start);
        }
        // A month at most.
        let days = (0..31).filter_map(|n| start.add_days(n)).take_while(|d| basis.start(*d) == start);
        days.fold(0i128, |sum, d| sum.saturating_add(self.on(d)))
    }

    /// The first days of the periods with more regular work than room.
    fn over(&self, basis: LevelBasis, u: &crate::ResourceUsage) -> BTreeSet<Date> {
        if basis == LevelBasis::Day {
            return u.over.clone();
        }
        let mut work: BTreeMap<Date, i64> = BTreeMap::new();
        for (d, w) in &u.days {
            let e = work.entry(basis.start(*d)).or_insert(0);
            *e = e.saturating_add(*w);
        }
        for ((d, _), w) in &u.overtime {
            let e = work.entry(basis.start(*d)).or_insert(0);
            *e = e.saturating_sub(*w);
        }
        for (d, w) in &u.elsewhere {
            // Only where this plan has work to delay.
            work.entry(basis.start(*d)).and_modify(|e| *e = e.saturating_add(*w));
        }
        work.into_iter().filter(|(d, w)| i128::from(*w) * i128::from(FULL_TIME) > self.of(basis, *d)).map(|(d, _)| d).collect()
    }
}

/// What levelling knows of a task through the rounds.
#[derive(Default, Clone)]
struct Track {
    /// As it was before levelling.
    was: Held,
    /// What it last moved with.
    good: Held,
    /// Rounds in a row its delay grew without moving it.
    strikes: u32,
    /// Levelling leaves it where it is from now on.
    frozen: bool,
}

/// Where each task and its working assignments are in the plan: levelling moves neither.
struct Rows {
    // Asked for every task of every clash, and never gone through in order.
    row: RowOf,
    /// By row: the task's work assignments, as places in the project's.
    crew: Vec<Vec<usize>>,
    /// The working times worked out so far: a long calendar isn't built again for each assignment.
    times: RefCell<BTreeMap<TimeOf, Rc<Time>>>,
}

/// What an assignment's working time depends on: the resource, and the task's calendar, whether it
/// ignores the resource's, and whether its duration is elapsed.
type TimeOf = (Option<ResourceId>, Option<crate::CalendarId>, bool, bool);

struct Time {
    cal: Calendar,
    /// It is the project's.
    usual: bool,
}

impl Rows {
    fn of(p: &Project) -> Rows {
        let row = RowOf::new(&p.tasks);
        let mut crew = vec![Vec::new(); p.tasks.len()];
        for (i, a) in p.assignments.iter().enumerate().filter(|(_, a)| works(a)) {
            if let Some(c) = row.get(a.task).and_then(|k| crew.get_mut(k)) {
                c.push(i);
            }
        }
        Rows { row, crew, times: RefCell::default() }
    }

    fn task<'a>(&self, p: &'a Project, id: TaskId) -> Option<&'a Task> {
        self.row.get(id).and_then(|i| p.tasks.get(i))
    }

    /// The time `r` (none: nobody) works on `t` in: `Project::working_time_for`.
    fn time(&self, p: &Project, t: &Task, r: Option<ResourceId>) -> Rc<Time> {
        let key = (r, t.calendar, t.ignore_resource_calendar, t.duration_unit.is_elapsed());
        let make = || {
            let cal = p.working_time_for(t, r.and_then(|r| p.resource(r).ok())).into_owned();
            Rc::new(Time { usual: cal == p.calendar, cal })
        };
        self.times.borrow_mut().entry(key).or_insert_with(make).clone()
    }

    fn places(&self, id: TaskId) -> &[usize] {
        self.row.get(id).and_then(|i| self.crew.get(i)).map_or(&[], Vec::as_slice)
    }

    fn crew<'a>(&'a self, p: &'a Project, id: TaskId) -> impl Iterator<Item = &'a crate::Assignment> {
        self.places(id).iter().filter_map(|&i| p.assignments.get(i))
    }
}

/// What levelling changes of a task: its delay, its splits and its assignments' delays.
#[derive(Default, Clone, PartialEq)]
struct Held {
    delay: i64,
    splits: Vec<Split>,
    crew: Vec<(ResourceId, i64)>,
    manual: Option<crate::Manual>,
}

impl Held {
    fn of(p: &Project, rows: &Rows, id: TaskId) -> Held {
        let Some(t) = rows.task(p, id) else { return Held::default() };
        let crew = rows.crew(p, id).map(|a| (a.resource, a.leveling_delay)).collect();
        Held { delay: t.leveling_delay, splits: t.splits.clone(), crew, manual: t.manual }
    }

    fn put_back(&self, p: &mut Project, rows: &Rows, id: TaskId) -> Result<(), ModelError> {
        if Held::of(p, rows, id).crew != self.crew {
            put_delays(p, rows, id, &self.crew)?;
        }
        let t = task_mut(p, rows, id)?;
        t.leveling_delay = self.delay;
        t.splits.clone_from(&self.splits);
        t.manual = self.manual;
        Ok(())
    }
}

/// Gives a task's assignments these levelling delays; it lasts until the last is done. Their work
/// and lengths stay exactly as they are, so taking the delays away gives the plan back.
fn put_delays(p: &mut Project, rows: &Rows, id: TaskId, crew: &[(ResourceId, i64)]) -> Result<(), ModelError> {
    let mut longest = 0;
    for i in rows.places(id) {
        let Some(a) = p.assignments.get_mut(*i) else { continue };
        if let Some((_, delay)) = crew.iter().find(|(r, _)| *r == a.resource) {
            let room = MAX_MINUTES.saturating_sub(a.span().saturating_sub(a.leveling_delay)).max(0);
            a.leveling_delay = (*delay).clamp(0, room);
        }
        longest = longest.max(a.span());
    }
    if longest > 0 {
        task_mut(p, rows, id)?.duration = longest;
    }
    Ok(())
}

/// How a task's work goes from a day it is too much on.
#[derive(Clone, Copy)]
enum Push {
    /// The task later.
    Delay,
    /// One resource's work on it later.
    Assignment(ResourceId),
    /// A split after `after` minutes that lasts `gap`, `more` longer than it did.
    Split { after: i64, gap: i64, more: i64 },
}

/// Where a resource has too much to do, and from when its work can go on.
#[derive(Clone, Copy)]
struct When {
    from: Moment,
    /// When what is kept is done, by the minute or the hour; none for the next working day.
    until: Option<Moment>,
}

impl When {
    /// Working minutes of `cal` from `start` until then: how much later that makes work which starts there.
    fn later(self, cal: &Calendar, start: Moment) -> Option<i64> {
        match self.until {
            Some(u) => Some(count_to(cal, start.date, u) - count_to(cal, start.date, start)).filter(|n| *n > 0),
            None => to_next_day(cal, start, self.from.date.max(start.date)),
        }
    }
}

/// Stands for every other plan's tasks.
const ELSEWHERE: TaskId = TaskId(0);

/// One stretch of a resource's work on a task.
#[derive(Clone, Copy)]
struct Stretch {
    task: TaskId,
    units: i64,
    from: Moment,
    to: Moment,
}

/// `work` as one: in order, none over another, and those alike with no working time of `cal` between
/// them a single stretch, so that what waits for them does so at once.
fn together(work: &[Stretch], cal: &Calendar) -> Vec<Stretch> {
    let mut change: BTreeMap<Moment, i64> = BTreeMap::new();
    for x in work {
        for (at, by) in [(x.from, x.units), (x.to, -x.units)] {
            let e = change.entry(at).or_insert(0);
            *e = e.saturating_add(by);
        }
    }
    let (mut out, mut units) = (Vec::<Stretch>::new(), 0i64);
    for ((from, by), to) in change.iter().zip(change.keys().skip(1)) {
        units = units.saturating_add(*by);
        if units <= 0 {
            continue;
        }
        match out.last_mut() {
            Some(x) if x.units == units && count_to(cal, x.to.date, *from) == count_to(cal, x.to.date, x.to) => x.to = *to,
            _ => out.push(Stretch { task: ELSEWHERE, units, from: *from, to: *to }),
        }
    }
    out
}

/// When `p` has each of the resources `shared` busy, under the ID it is paired with.
/// lean: a stretch runs through the time off of its own calendar, as one of this plan's does; cut
/// it there if a resource's calendars differ from plan to plan.
pub(crate) fn busy_times(p: &Project, s: &crate::Schedule, shared: &BTreeMap<ResourceId, ResourceId>) -> BTreeMap<ResourceId, Vec<crate::Busy>> {
    let of = |r: &crate::Resource| (r.id, Room { resource: r.clone(), cal: p.calendar_of(r).into_owned(), there: Vec::new() });
    let room: BTreeMap<ResourceId, Room> = p.resources.iter().filter(|r| shared.contains_key(&r.id)).map(of).collect();
    let held = p.with_waits(s);
    let busy = |x: Stretch| crate::Busy { from: x.from, to: x.to, units: u32::try_from(x.units).unwrap_or(u32::MAX) };
    let work = stretches(&held, &Rows::of(&held), s, &room);
    let all = work.iter().filter_map(|(r, work)| {
        let times: Vec<_> = together(work, &room.get(r)?.cal).into_iter().map(busy).collect();
        Some((*shared.get(r)?, times)).filter(|(_, times)| !times.is_empty())
    });
    all.collect()
}

/// When each resource to level works on what, in the order of the stretches' starts.
fn stretches(p: &Project, rows: &Rows, s: &crate::Schedule, room: &BTreeMap<ResourceId, Room>) -> BTreeMap<ResourceId, Vec<Stretch>> {
    let inactive = p.inactive_tasks();
    let mut out: BTreeMap<ResourceId, Vec<Stretch>> = BTreeMap::new();
    for a in p.assignments.iter().filter(|a| works(a) && room.contains_key(&a.resource) && !inactive.contains(&a.task)) {
        let (Some(t), crate::Units::Work(units)) = (rows.task(p, a.task), a.units) else { continue };
        let Some((from, to)) = assignment_times(p, rows, s, t, a) else { continue };
        let mut push = |units: i64, from: Moment, to: Moment| {
            if from < to && units > 0 {
                out.entry(a.resource).or_default().push(Stretch { task: a.task, units, from, to });
            }
        };
        let whole = [(from, to)];
        let parts = s.segments.get(&a.task).map_or(&whole[..], Vec::as_slice);
        if !a.is_even() {
            // Its pieces one after the other, over what it works of each stretch of the task.
            let cal = &rows.time(p, t, Some(a.resource)).cal;
            let mut pieces = a.pieces().into_iter();
            let (mut left, mut units) = pieces.next().unwrap_or_default();
            for (x, y) in parts.iter().map(|(x, y)| (from.max(*x), to.min(*y))).filter(|(x, y)| x < y) {
                let (mut at, end) = (count_to(cal, x.date, x), count_to(cal, x.date, y));
                while at < end {
                    if left <= 0 {
                        let Some(next) = pieces.next() else { break };
                        (left, units) = next;
                        continue;
                    }
                    let upto = at.saturating_add(left).min(end);
                    if let (Some(m), Some(n)) = (moment_at(cal, x.date, at, true), moment_at(cal, x.date, upto, false)) {
                        push(units, m, n);
                    }
                    left -= upto - at;
                    at = upto;
                }
            }
            continue;
        }
        let mut add = |from: Moment, to: Moment| push(i64::from(units), from, to);
        parts.iter().for_each(|(x, y)| add(from.max(*x), to.min(*y)));
    }
    for (r, work) in &mut out {
        // What other plans take while it works here.
        let (from, to) = (work.iter().map(|x| x.from).min(), work.iter().map(|x| x.to).max());
        if let (Some(from), Some(to), Some(room)) = (from, to, room.get(r)) {
            work.extend(room.there.iter().skip_while(|x| x.to <= from).take_while(|x| x.from < to));
        }
        work.sort_by_key(|x| (x.from, x.task));
    }
    out
}

/// The moments from which `work` is over the room, `least` working minutes of it or more in one go.
/// Other plans' work alone isn't: there is nothing here to move.
fn over_from(work: &[Stretch], room: &Room, least: i64) -> BTreeSet<Moment> {
    // Of all the work, and of this plan's.
    let mut change: BTreeMap<Moment, (i64, i64)> = BTreeMap::new();
    for x in work {
        let own = if x.task == ELSEWHERE { 0 } else { x.units };
        for (at, by, own) in [(x.from, x.units, own), (x.to, -x.units, -own)] {
            let e = change.entry(at).or_insert((0, 0));
            *e = (e.0.saturating_add(by), e.1.saturating_add(own));
        }
    }
    let (mut out, mut run, mut excess, mut units, mut ours) = (BTreeSet::new(), Vec::new(), 0i128, 0i64, 0i64);
    let ends = change.keys().skip(1).copied().map(Some).chain([None]);
    for ((at, (by, own)), end) in change.iter().zip(ends) {
        (units, ours) = (units.saturating_add(*by), ours.saturating_add(*own));
        let above = if ours > 0 { units.saturating_sub(i64::from(room.resource.units_on(at.date))) } else { 0 };
        let time = end.map_or(0, |e| count_to(&room.cal, at.date, e) - count_to(&room.cal, at.date, *at));
        if above > 0 && time > 0 {
            run.push(*at);
            excess += i128::from(above) * i128::from(time);
        }
        // Time off between two stretches doesn't end the run.
        if (above <= 0 && time > 0) || end.is_none() {
            if excess >= i128::from(least) * i128::from(FULL_TIME) {
                out.extend(run.iter().copied());
            }
            run.clear();
            excess = 0;
        }
    }
    out
}

/// The split that takes the work `t` (its waits among its splits) has left there to when it can go on, when some work comes before it and some after.
fn split_at(p: &Project, rows: &Rows, t: &Task, start: Moment, basis: LevelBasis, when: When) -> Option<Push> {
    // On its longest assignment's calendar, the first of equals: see `Project::breaks_on`.
    let longest = rows.crew(p, t.id).reduce(|l, a| if a.span() > l.span() { a } else { l });
    let time = rows.time(p, t, longest.map(|a| a.resource));
    let time = &time.cal;
    let at = |m: Moment| count_to(time, start.date, m);
    let from = at(start);
    let span = if when.from > start { at(when.from).saturating_sub(from) } else { 0 };
    let after = t.without_splits(span).max(t.actual_duration);
    if after <= 0 || after >= t.duration {
        return None;
    }
    let resumes = moment_at(time, start.date, from.saturating_add(t.resumes_after(after)), true)?;
    // What is left of it on that day is done already.
    if basis.start(resumes.date) > when.from.date || when.until.is_some_and(|u| resumes >= u) {
        return None;
    }
    let old = t.splits.iter().find(|s| s.after == after);
    if old.is_none() && t.splits.len() >= MAX_SPLITS {
        return None;
    }
    let more = when.later(time, resumes)?;
    Some(Push::Split { after, gap: old.map_or(0, |s| s.gap).saturating_add(more).min(MAX_MINUTES), more })
}

impl Project {
    /// Clear Leveling: every task's and assignment's levelling delay back to none, and the splits
    /// levelling made in work still to do gone. Not of a task with the highest priority, which
    /// levelling leaves alone.
    pub fn clear_leveling(&mut self) {
        self.clear_leveling_of(&BTreeSet::new());
    }

    /// [`Self::clear_leveling`] of these tasks; all of them if there are none.
    fn clear_leveling_of(&mut self, only: &BTreeSet<TaskId>) {
        for t in self.tasks.iter_mut().filter(|t| t.priority < MAX_PRIORITY && (only.is_empty() || only.contains(&t.id))) {
            (t.leveling_delay, t.leveling_elapsed) = (0, false);
            let done = t.actual_duration;
            for s in t.splits.iter_mut().filter(|s| s.after >= done) {
                (s.gap, s.leveling) = (s.gap.saturating_sub(s.leveling), 0);
            }
            t.splits.retain(|s| s.gap > 0);
        }
        self.clear_assignment_leveling(only);
    }

    /// Level All ([`level`]).
    pub fn level(&mut self) -> Result<LevelReport, ModelError> {
        level(self, &LevelOptions::default())
    }

    /// Level All, or a resource, with Leveling Options.
    pub fn level_with(&mut self, options: &LevelOptions) -> Result<LevelReport, ModelError> {
        options.check(self)?;
        level(self, options)
    }

    /// The resources `options` level that have too much to do, each with the first day it has, with
    /// the plan scheduled as `s`: as [`LevelReport::still_over`].
    pub fn over(&self, s: &crate::Schedule, options: &LevelOptions) -> Result<Vec<(ResourceId, Date)>, ModelError> {
        let room = options.rooms(self);
        let load = load(&self.with_waits(s), s, &Rows::of(self), &room, options.basis)?;
        Ok(first_days(&options.over_in(&load, &room)))
    }

    /// Keeps `options` as the plan's own.
    pub fn set_leveling(&mut self, options: LevelOptions) -> Result<(), ModelError> {
        options.check(self)?;
        self.leveling = LevelOptions { tasks: Vec::new(), ..options };
        Ok(())
    }
}

/// What each resource has to do: by the day, or when exactly, with the least work over that counts.
enum Load {
    Days(crate::Usage),
    Times(BTreeMap<ResourceId, Vec<Stretch>>, i64),
}

fn load(p: &Project, s: &crate::Schedule, rows: &Rows, room: &BTreeMap<ResourceId, Room>, basis: LevelBasis) -> Result<Load, ModelError> {
    Ok(match basis.least() {
        Some(least) => Load::Times(stretches(p, rows, s, room), least),
        None => Load::Days(usage(p, s)?),
    })
}

/// One resource's work where it has too much.
#[derive(Default)]
struct Clash {
    /// Its tasks there, with their work, or by the minute or hour their units.
    work: BTreeMap<TaskId, i64>,
    /// When it first works on each.
    began: BTreeMap<TaskId, Moment>,
    /// When the stretch of each there ends, by the minute or hour.
    ends: BTreeMap<TaskId, Moment>,
    /// How much it has room for, and what other plans take of that; until when, by the minute or hour.
    room: i128,
    there: i128,
    there_until: Option<Moment>,
}

impl Clash {
    fn of(load: &Load, basis: LevelBasis, r: ResourceId, room: &Room, at: Moment) -> Clash {
        let mut out = Clash::default();
        match load {
            Load::Days(u) => {
                let Some(r) = u.resource(r) else { return out };
                let day = at.date;
                out.room = room.of(basis, day);
                for (task, days) in &r.assignments {
                    if let Some((d, _)) = days.iter().find(|(_, w)| **w > 0) {
                        out.began.insert(*task, Moment { date: *d, minute: 0 });
                    }
                    let inside = days.range(day..).take_while(|(d, _)| basis.start(**d) == day);
                    for (d, w) in inside.filter(|(_, w)| **w > 0) {
                        let e = out.work.entry(*task).or_insert(0);
                        *e = e.saturating_add(w.saturating_sub(r.overtime.get(&(*d, *task)).copied().unwrap_or(0)));
                    }
                }
                // Work in other plans is there already: a task goes after it unless it is too much alone.
                out.there = r.elsewhere.range(day..).take_while(|(d, _)| basis.start(**d) == day).map(|(_, w)| i128::from(*w)).sum();
            }
            Load::Times(work, _) => {
                out.room = i128::from(room.resource.units_on(at.date)) * i128::from(FULL_TIME);
                for x in work.get(&r).into_iter().flatten() {
                    if x.task == ELSEWHERE {
                        if x.from <= at && at < x.to {
                            (out.there, out.there_until) = (i128::from(x.units), Some(x.to));
                        }
                        continue;
                    }
                    out.began.entry(x.task).or_insert(x.from);
                    if x.from <= at && at < x.to {
                        out.work.insert(x.task, x.units);
                        out.ends.insert(x.task, x.to);
                    }
                }
            }
        }
        out
    }
}

/// Level All: clears every levelling delay (unless told to keep them), then delays tasks until no work resource is
/// overallocated on a day levelling can do something about (see the module). An error only when
/// the plan can't be scheduled or its usage worked out; the caller keeps the project as it was.
fn level(p: &mut Project, options: &LevelOptions) -> Result<LevelReport, ModelError> {
    // A summary's are its subtasks.
    let under = p.subtree_rows(&crate::Outline::of(p), &options.tasks)?;
    let only: BTreeSet<TaskId> = p.tasks.iter().zip(under).filter(|(_, u)| *u).map(|(t, _)| t.id).collect();
    if !options.keep_delays {
        p.clear_leveling_of(&only);
    }
    let basis = options.basis;
    // Levelling changes neither a resource nor its calendar.
    let room = options.rooms(p);
    let there = room.values().map(|r| r.there.len()).fold(0usize, usize::saturating_add);
    let size = u64::try_from(p.tasks.len().saturating_add(p.assignments.len()).saturating_add(there)).unwrap_or(u64::MAX).max(1);
    let rounds = usize::try_from(LEVEL_BUDGET / size).unwrap_or(MAX_LEVEL_ROUNDS).clamp(1, MAX_LEVEL_ROUNDS);
    let over_in = |load: &Load| options.over_in(load, &room);
    let rows = Rows::of(p);
    let row = &rows.row;
    let n = p.tasks.len();
    // By row, as all that is asked for every task of every clash.
    let mut has_succs = vec![false; n];
    for i in p.tasks.iter().flat_map(|t| &t.preds).filter_map(|l| row.get(l.pred)) {
        if let Some(x) = has_succs.get_mut(i) {
            *x = true;
        }
    }
    let outline = crate::Outline::of(p);
    let moves = Moves::of(p);
    let mut track: BTreeMap<TaskId, Track> = BTreeMap::new();
    // Days given up on, for a resource: nothing there levelling can move.
    let mut skip: BTreeSet<(Moment, ResourceId)> = BTreeSet::new();
    // The tasks delayed last round, with where they were.
    let mut pending: Vec<Moved> = Vec::new();
    // The Standard order's slack and start are the plan's before levelling, so the order stays
    // the same through the rounds: a task kept before another is never delayed for it later.
    let unlevelled: Vec<Option<(i64, Moment)>> = {
        let s = schedule_dates(p)?;
        p.tasks.iter().map(|t| s.tasks.get(&t.id).map(|d| (d.slack, d.start_at))).collect()
    };
    let mut report = LevelReport::default();
    let mut done = false;
    while report.rounds < rounds {
        report.rounds += 1;
        let s = schedule_dates(p)?;
        settle(p, &rows, &s, &mut pending, &mut track)?;
        let held = p.with_waits(&s);
        let load = load(&held, &s, &rows, &room, basis)?;
        let periods = over_in(&load);
        let mut frozen = vec![false; n];
        for i in track.iter().filter(|(_, k)| k.frozen).filter_map(|(id, _)| row.get(*id)) {
            if let Some(x) = frozen.get_mut(i) {
                *x = true;
            }
        }
        // Whether task `id` can leave where it is too much.
        let movable = |i: usize, when: When| -> bool {
            let Some(t) = held.tasks.get(i) else { return false };
            let id = t.id;
            let fixed = matches!(t.constraint, Constraint::MustStartOn(_) | Constraint::MustFinishOn(_))
                || (t.constraint == Constraint::AsLateAsPossible && p.finish.is_none());
            if t.priority >= MAX_PRIORITY
                || !(only.is_empty() || only.contains(&id))
                || t.duration <= 0
                || (t.manual.is_some() && !options.manual)
                || t.is_external()
                || fixed
                || outline.is_summary(i)
                || t.leveling_delay >= MAX_MINUTES
                || frozen.get(i).copied().unwrap_or(false)
            {
                return false;
            }
            // What is left of a started task can, when it may be split there.
            let split = || s.tasks.get(&id).and_then(|d| split_at(p, &rows, t, d.start_at, basis, when));
            t.actual_start.is_none() || (t.manual.is_none() && !options.no_splits && !t.details.no_level_split && split().is_some())
        };
        // How it does, when it can and `r` first works on it at `first`.
        let push = |i: usize, r: ResourceId, first: Moment, when: When| -> Option<Push> {
            let t = held.tasks.get(i)?;
            let started = t.actual_start.is_some();
            if (started || first < when.from) && t.manual.is_none() && !options.no_splits && !t.details.no_level_split {
                let split = split_at(p, &rows, t, s.tasks.get(&t.id)?.start_at, basis, when);
                if split.is_some() {
                    return split;
                }
            }
            if started {
                return None;
            }
            let alone = options.whole_tasks || t.manual.is_some() || t.details.no_level_assignments || t.task_type == crate::TaskType::FixedDuration;
            Some(if first >= when.from && !alone && rows.crew.get(i).is_some_and(|c| c.len() > 1) { Push::Assignment(r) } else { Push::Delay })
        };
        // The earliest day with something to delay, and what.
        let mut delay: Vec<((TaskId, Option<ResourceId>), (When, Push))> = Vec::new();
        // Those of whole tasks.
        let mut whole: HashSet<TaskId> = HashSet::new();
        while delay.is_empty() {
            let first = periods.iter().filter_map(|(r, over)| over.iter().find(|d| !skip.contains(&(**d, *r))).copied()).min();
            let Some(at) = first else {
                done = true;
                break;
            };
            let clash = periods.iter().filter(|(r, over)| over.contains(&at) && !skip.contains(&(at, *r))).map(|(r, _)| *r);
            for r in clash.collect::<Vec<_>>() {
                let Some(room) = room.get(&r) else { continue };
                // Its tasks there, in the levelling order.
                let Clash { work, began, ends, room, there, there_until } = Clash::of(&load, basis, r, room, at);
                let mut when = When { from: at, until: there_until };
                // Only asked whether something can move: when what is kept ends isn't known yet.
                let soon = When { until: ends.values().copied().chain(there_until).min(), ..when };
                let mut order: Vec<(Key, TaskId, i64)> = Vec::with_capacity(work.len());
                for (id, w) in work {
                    let Some(i) = row.get(id) else { continue };
                    let (Some(t), Some(&Some((slack, start)))) = (p.tasks.get(i), unlevelled.get(i)) else { continue };
                    let key = (
                        movable(i, soon),
                        Reverse(if options.order == LevelOrder::PriorityStandard { t.priority } else { 0 }),
                        if options.order == LevelOrder::IdOnly { i } else { 0 },
                        !has_succs.get(i).copied().unwrap_or(false),
                        slack,
                        start,
                        Reverse(t.priority),
                        t.constraint.is_asap(),
                        i,
                    );
                    order.push((key, id, w));
                }
                // The row, last in the key, is each one's own.
                order.sort_unstable_by_key(|x| x.0);
                let mut others: Vec<usize> = order.iter().map(|(key, ..)| key.8).collect();
                others.sort_unstable();
                let (mut kept, mut any) = (there, false);
                let mut moved = false;
                for (key, id, w) in order {
                    if whole.contains(&id) {
                        // Already being delayed for another resource: its work goes from this day.
                        moved = true;
                        continue;
                    }
                    let fits = (kept + i128::from(w)) * i128::from(FULL_TIME) <= room;
                    // Delaying a task that the others that day follow would take them along: the
                    // overallocation would follow it for ever.
                    let alone = !any && (there == 0 || i128::from(w) * i128::from(FULL_TIME) > room);
                    // One resource's work on it later takes along only what follows the task's finish.
                    let stays = fits || alone || !key.0 || moves.reaches(key.8, &others);
                    match if stays { None } else { push(key.8, r, began.get(&id).copied().unwrap_or(at), when) } {
                        None => {
                            when.until = ends.get(&id).copied().into_iter().chain(when.until).min();
                            kept += i128::from(w);
                            any = true;
                        }
                        Some(how) => {
                            let who = if let Push::Assignment(r) = how { Some(r) } else { None };
                            if who.is_none() {
                                whole.insert(id);
                            }
                            delay.push(((id, who), (when, how)));
                            moved = true;
                        }
                    }
                }
                if !moved {
                    skip.insert((at, r));
                }
            }
        }
        if done {
            break;
        }
        // When all who work on a task are to wait, the task does.
        let mut delay: BTreeMap<(TaskId, Option<ResourceId>), (When, Push)> = delay.into_iter().collect();
        let mut waiting: BTreeMap<TaskId, (usize, When)> = BTreeMap::new();
        for ((id, _), (when, _)) in delay.iter().filter(|(_, (_, how))| matches!(how, Push::Assignment(_))) {
            waiting.entry(*id).or_insert((0, *when)).0 += 1;
        }
        waiting.retain(|id, (n, _)| rows.places(*id).len() == *n);
        delay.retain(|(id, _), _| !waiting.contains_key(id));
        delay.extend(waiting.into_iter().map(|(id, (_, when))| ((id, None), (when, Push::Delay))));
        for ((id, _), (when, how)) in delay {
            let Some(d) = s.tasks.get(&id) else { continue };
            track.entry(id).or_insert_with(|| {
                let was = Held::of(p, &rows, id);
                Track { good: was.clone(), was, ..Track::default() }
            });
            // By the week or month, a day at a time until it fits.
            let more = match how {
                Push::Delay => when.later(&p.calendar, d.start_at),
                Push::Assignment(r) => assignment_more(p, &rows, &s, id, r, when),
                Push::Split { more, .. } => Some(more),
            };
            let Some(more) = more.filter(|more| !options.within_slack || *more <= d.slack) else {
                if let Some(k) = track.get_mut(&id) {
                    k.frozen = true;
                }
                continue;
            };
            let mut sure = false;
            match how {
                Push::Delay if delay_typed(p, &rows, id, more)? => {}
                Push::Delay => {
                    delay_task(p, &rows, id, (&s, d.start_at), more)?;
                }
                Push::Assignment(r) => sure = delay_assignment(p, &rows, id, r, (&s, d.start_at), more)?,
                Push::Split { after, gap, .. } => {
                    let t = task_mut(p, &rows, id)?;
                    // What it had by hand stays that.
                    let by_hand = t.splits.iter().find(|s| s.after == after).map_or(0, |s| s.gap.saturating_sub(s.leveling));
                    t.splits.retain(|s| s.after != after);
                    t.splits.push(Split { after, gap, leveling: gap.saturating_sub(by_hand) });
                    t.splits.sort_by_key(|s| s.after);
                }
            }
            pending.push(Moved { id, start: d.start_at, finish: d.finish_at, sure });
        }
    }
    report.stopped = !done;
    // Delays that didn't move their task: back to where they last moved it (the same dates).
    let mut last = None;
    if !pending.is_empty() {
        let s = schedule_dates(p)?;
        settle(p, &rows, &s, &mut pending, &mut track)?;
        last = Some(s);
    }
    for (id, k) in &track {
        if k.strikes > 0 || k.frozen {
            k.good.put_back(p, &rows, *id)?;
            last = None;
        }
    }
    let s = last.map_or_else(|| schedule_dates(p), Ok)?;
    let load = load(&p.with_waits(&s), &s, &rows, &room, basis)?;
    report.still_over = first_days(&over_in(&load));
    for t in &p.tasks {
        let Some(k) = track.get(&t.id) else { continue };
        let now = Held::of(p, &rows, t.id);
        if now.splits != k.was.splits {
            report.split.push(t.id);
        }
        if (now.delay, now.crew, now.manual) != (k.was.delay, k.was.crew.clone(), k.was.manual) {
            report.delayed.push(t.id);
        }
    }
    Ok(report)
}

/// A task by its row, found through `rows` rather than a search of every task.
fn task_mut<'a>(p: &'a mut Project, rows: &Rows, id: TaskId) -> Result<&'a mut crate::Task, ModelError> {
    rows.row.get(id).and_then(|i| p.tasks.get_mut(i)).ok_or(ModelError::NoTask(id))
}

/// Most tasks looked through to see whether delaying one moves another; past it, it is taken to.
const MAX_REACH: usize = 20_000;

/// What delaying a task moves along with it: its successors by link (a summary successor's
/// subtasks too), and the successors of the summaries it is in. Worked out as needed, so a
/// hostile outline costs no more than the tasks looked through.
struct Moves {
    /// By row: its link successors.
    succ: Vec<Vec<usize>>,
    /// By row: its summary.
    parent: Vec<Option<usize>>,
    /// By row: the end of its subtree (one past its last subtask; itself plus one when none).
    end: Vec<usize>,
}

impl Moves {
    fn of(p: &Project) -> Moves {
        let outline = crate::Outline::of(p);
        let n = p.tasks.len();
        let index: BTreeMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, t) in p.tasks.iter().enumerate() {
            for l in &t.preds {
                if let Some(x) = index.get(&l.pred).and_then(|&j| succ.get_mut(j)) {
                    x.push(i);
                }
            }
        }
        let mut parent: Vec<Option<usize>> = vec![None; n];
        for (s, kids) in outline.children().iter().enumerate() {
            for &k in kids {
                if let Some(x) = parent.get_mut(k) {
                    *x = Some(s);
                }
            }
        }
        let end = (0..n).map(|i| outline.subtree_end(i).max(i + 1)).collect();
        Moves { succ, parent, end }
    }

    /// Whether delaying row `from` moves any of `rows`, in order (other than itself). Taken to when the
    /// search runs past [`MAX_REACH`] tasks.
    fn reaches(&self, from: usize, rows: &[usize]) -> bool {
        // Most often nothing follows it, nor is under or over it.
        let alone = self.succ.get(from).is_none_or(Vec::is_empty) && self.parent.get(from).is_none_or(Option::is_none);
        if alone && self.end.get(from).is_none_or(|end| *end <= from + 1) {
            return false;
        }
        let mut seen = BTreeSet::from([from]);
        let mut stack = vec![from];
        while let Some(i) = stack.pop() {
            // Its successors, its summaries' successors, and its own subtasks if a summary.
            let mut next: Vec<usize> = self.succ.get(i).cloned().unwrap_or_default();
            let mut up = self.parent.get(i).copied().flatten();
            for _ in 0..crate::MAX_OUTLINE_LEVEL {
                let Some(a) = up else { break };
                next.extend(self.succ.get(a).into_iter().flatten().copied());
                up = self.parent.get(a).copied().flatten();
            }
            next.extend(i + 1..self.end.get(i).copied().unwrap_or(i + 1));
            for j in next {
                if j != from && rows.binary_search(&j).is_ok() {
                    return true;
                }
                if seen.insert(j) {
                    if seen.len() > MAX_REACH {
                        return true;
                    }
                    stack.push(j);
                }
            }
        }
        false
    }
}

/// A task moved in the last round, and where it was before.
struct Moved {
    id: TaskId,
    start: Moment,
    finish: Moment,
    /// Only one resource's work moved, inside the task perhaps: its dates needn't tell.
    sure: bool,
}

/// When `a`'s resource starts and ends its work on `t`.
fn assignment_times(p: &Project, rows: &Rows, s: &crate::Schedule, t: &Task, a: &crate::Assignment) -> Option<(Moment, Moment)> {
    if let Some(times) = s.assignments.get(&(t.id, a.resource)) {
        return Some(*times);
    }
    let time = rows.time(p, t, Some(a.resource));
    let start = s.tasks.get(&t.id)?.start_at;
    let from = count_to(&time.cal, start.date, start);
    let first = moment_at(&time.cal, start.date, from.saturating_add(t.resumes_after(a.offset())), true)?;
    Some((first, moment_at(&time.cal, start.date, from.saturating_add(t.with_splits(a.span())), false)?))
}

/// How much later `r`'s work on a task has to start to be where it can go on, in the time it works it in.
fn assignment_more(p: &Project, rows: &Rows, s: &crate::Schedule, id: TaskId, r: ResourceId, when: When) -> Option<i64> {
    let t = rows.task(p, id)?;
    let a = rows.crew(p, id).find(|a| a.resource == r)?;
    when.later(&rows.time(p, t, Some(r)).cal, assignment_times(p, rows, s, t, a)?.0)
}

/// Moves the dates typed on a manually scheduled task `more` working minutes later. Whether it has any.
fn delay_typed(p: &mut Project, rows: &Rows, id: TaskId, more: i64) -> Result<bool, ModelError> {
    let Some(m) = rows.task(p, id).and_then(|t| t.manual).filter(|m| m.start.or(m.finish).is_some()) else { return Ok(false) };
    let later = |m: Moment, start: bool| moment_at(&p.calendar, m.date, count_to(&p.calendar, m.date, m).saturating_add(more), start);
    let moved = crate::Manual { start: m.start.and_then(|x| later(x, true)), finish: m.finish.and_then(|x| later(x, false)) };
    // One that runs off the calendar stays, and levelling gives up on the task.
    if moved.start.is_some() == m.start.is_some() && moved.finish.is_some() == m.finish.is_some() {
        task_mut(p, rows, id)?.manual = Some(moved);
    }
    Ok(true)
}

/// Delays `r`'s work on a task by `more`. When every resource on it then waits, the task does
/// instead, by as long as they all do, if they work in the project's time. Whether the work is
/// sure to have moved.
fn delay_assignment(
    p: &mut Project,
    rows: &Rows,
    id: TaskId,
    r: ResourceId,
    start: (&crate::Schedule, Moment),
    more: i64,
) -> Result<bool, ModelError> {
    let mut crew = Held::of(p, rows, id).crew;
    if let Some((_, delay)) = crew.iter_mut().find(|(x, _)| *x == r) {
        *delay = delay.saturating_add(more).min(MAX_MINUTES);
    }
    let all = crew.iter().map(|(_, delay)| *delay).min().unwrap_or(0);
    let t = rows.task(p, id).ok_or(ModelError::NoTask(id))?;
    let same = |r: ResourceId| rows.time(p, t, Some(r)).usual;
    if all == 0 || !crew.iter().all(|(r, _)| same(*r)) {
        put_delays(p, rows, id, &crew)?;
        return Ok(true);
    }
    crew.iter_mut().for_each(|(_, delay)| *delay = delay.saturating_sub(all));
    put_delays(p, rows, id, &crew)?;
    delay_task(p, rows, id, start, all)?;
    Ok(false)
}

/// Calendar minutes from one moment to another.
pub(crate) fn minutes_between(a: Moment, b: Moment) -> i64 {
    b.date.days_since(a.date).saturating_mul(i64::from(crate::MINUTES_IN_DAY)) + i64::from(b.minute) - i64::from(a.minute)
}

/// Delays a task that starts at `start`, in that schedule, by `more` working minutes; as calendar
/// time, from where it would start without a delay, if that is how its delay counts.
fn delay_task(p: &mut Project, rows: &Rows, id: TaskId, (s, start): (&crate::Schedule, Moment), more: i64) -> Result<(), ModelError> {
    let t = rows.row.get(id).and_then(|i| p.tasks.get(i)).ok_or(ModelError::NoTask(id))?;
    let elapsed = t.leveling_elapsed && t.leveling_delay > 0;
    let to = || {
        let (from, _) = s.elapsed_delays.get(&id)?;
        let to = moment_at(&p.calendar, start.date, count_to(&p.calendar, start.date, start).saturating_add(more), true)?;
        Some(minutes_between(*from, to).max(t.leveling_delay))
    };
    let delay = if elapsed { to() } else { None }.unwrap_or_else(|| t.leveling_delay.saturating_add(more));
    let t = task_mut(p, rows, id)?;
    t.leveling_delay = delay.min(MAX_MINUTES);
    t.leveling_elapsed = elapsed;
    Ok(())
}

impl Project {
    /// The plan with its tasks' levelling delays in calendar time, as Microsoft Project counts
    /// them, and the same dates. Without a schedule, each as it would be from the project's start.
    pub fn with_elapsed_delays(&self, s: Option<&crate::Schedule>) -> Cow<'_, Project> {
        let working = |t: &crate::Task| t.leveling_delay > 0 && !t.leveling_elapsed;
        if !self.tasks.iter().any(working) {
            return Cow::Borrowed(self);
        }
        let known = s.and_then(|_| crate::schedule::delays_in_calendar_time(self).ok()).unwrap_or_default();
        let mut p = self.clone();
        for t in p.tasks.iter_mut().filter(|t| working(t)) {
            // A milestone is at the end of the time it waits for.
            let at = |k: i64, start| moment_at(&self.calendar, self.start, k, start);
            // One that has started, or is manually scheduled, waits for no delay: as long back
            // from where it starts.
            let back = || {
                let start = s.and_then(|s| s.tasks.get(&t.id)).map_or(0, |d| count_to(&self.calendar, self.start, d.start_at));
                let from = start.saturating_sub(t.leveling_delay).max(0);
                at(from, true).zip(at(from.saturating_add(t.leveling_delay), t.duration > 0)).map(|(from, to)| minutes_between(from, to))
            };
            let known = known.get(&t.id).map(|(_, minutes)| *minutes);
            if let Some(minutes) = known.or_else(back) {
                (t.leveling_delay, t.leveling_elapsed) = (minutes.min(MAX_MINUTES), minutes > 0);
            }
        }
        Cow::Owned(p)
    }
}

/// After a round: each task delayed last round that moved keeps its delay; one that didn't gets
/// a strike, and after [`MAX_STRIKES`] goes back to the delay it last moved with and is left
/// there. A delay that doesn't move a task changes no date, so undoing it needs no reschedule.
fn settle(
    p: &mut Project,
    rows: &Rows,
    s: &crate::Schedule,
    pending: &mut Vec<Moved>,
    track: &mut BTreeMap<TaskId, Track>,
) -> Result<(), ModelError> {
    for Moved { id, start, finish, sure } in pending.drain(..) {
        let moved = sure || s.tasks.get(&id).is_some_and(|d| d.start_at > start || d.finish_at > finish);
        let k = track.entry(id).or_default();
        if moved {
            k.good = Held::of(p, rows, id);
            k.strikes = 0;
        } else {
            k.strikes += 1;
            if k.strikes >= MAX_STRIKES {
                k.good.put_back(p, rows, id)?;
                k.frozen = true;
            }
        }
    }
    Ok(())
}

/// Working minutes of `cal` from `start` to the start of its first working day after `day`:
/// how much more delay puts a task starting at `start` past `day`. `None` when there is no
/// working day soon after (a damaged calendar).
fn to_next_day(cal: &Calendar, start: Moment, day: Date) -> Option<i64> {
    let mut next = day.add_days(1)?;
    let mut looked = 0;
    while cal.minutes_on(next) == 0 {
        looked += 1;
        if looked > MAX_LOOK_AHEAD {
            return None;
        }
        next = next.add_days(1)?;
    }
    let before: i64 = cal.times_on(start.date).iter().map(|t| i64::from(t.to.min(start.minute).saturating_sub(t.from))).filter(|m| *m > 0).sum();
    let more = cal.minutes_between(start.date, next).saturating_sub(before);
    (more > 0).then_some(more)
}

/// Worked examples of Level All with Microsoft Project's default settings, as its page
/// "Level resource assignments" describes them
/// (<https://support.microsoft.com/en-US/project/distribute-project-work-evenly-level-resource-assignments>):
/// tasks are delayed, not split; overallocation is looked for day by day; the Standard order looks
/// at predecessors, slack, dates, priority and constraints; a lower priority is delayed first and
/// priority 1000 is never levelled; levelling values are cleared before levelling.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DurationUnit, Link, LinkKind, Units, schedule};

    const D: i64 = 480;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    /// A plan from Monday 5 January 2026 with one work resource, Ann, at 100%.
    fn plan() -> (Project, ResourceId) {
        let mut p = Project::new("t", d("2026-01-05"));
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        (p, ann)
    }

    fn task(p: &mut Project, name: &str, days: i64, who: &[(ResourceId, u32)]) -> TaskId {
        let id = p.add_task(name, days * D).unwrap();
        for (r, percent) in who {
            p.assign(id, *r, Some(Units::Work(percent * FULL_TIME / 100))).unwrap();
        }
        id
    }

    fn link(p: &mut Project, succ: TaskId, pred: TaskId) {
        let mut preds = p.task(succ).unwrap().preds.clone();
        preds.push(Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
        p.set_preds(succ, preds.to_vec()).unwrap();
    }

    /// A task's start and finish dates, as text.
    fn dates(p: &Project, id: TaskId) -> (String, String) {
        let s = schedule(p).unwrap();
        let t = s.tasks[&id];
        (t.start.to_string(), t.finish.to_string())
    }

    fn over(p: &Project) -> bool {
        let s = schedule(p).unwrap();
        usage(p, &s).unwrap().resources.iter().any(|r| r.is_overallocated())
    }

    #[test]
    fn the_lower_row_is_delayed_when_all_else_ties_and_clear_leveling_puts_it_back() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 2, &[(ann, 100)]);
        let b = task(&mut p, "B", 2, &[(ann, 100)]);
        let before = p.clone();
        assert!(over(&p));
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![b]);
        assert!(r.still_over.is_empty() && !r.stopped);
        assert_eq!(dates(&p, a), ("2026-01-05".into(), "2026-01-06".into()));
        // B waits for A: two days of delay, Wednesday and Thursday.
        assert_eq!(dates(&p, b), ("2026-01-07".into(), "2026-01-08".into()));
        assert_eq!(p.task(b).unwrap().leveling_delay, 2 * D);
        assert!(!over(&p));
        assert_eq!(schedule(&p).unwrap().tasks[&b].driver, crate::Driver::LevelingDelay);
        // Levelling again gives the same: it clears first.
        let again = p.clone();
        assert_eq!(p.level().unwrap(), r);
        assert_eq!(p, again);
        p.clear_leveling();
        assert_eq!(p, before);
    }

    #[test]
    fn less_slack_is_kept_before_an_earlier_row() {
        let (mut p, ann) = plan();
        // A has two days of slack; B is the critical path.
        let a = task(&mut p, "A", 1, &[(ann, 100)]);
        let b = task(&mut p, "B", 3, &[(ann, 100)]);
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![a]);
        assert_eq!(dates(&p, b), ("2026-01-05".into(), "2026-01-07".into()));
        assert_eq!(dates(&p, a), ("2026-01-08".into(), "2026-01-08".into()));
    }

    #[test]
    fn a_lower_priority_is_delayed_first_and_1000_never() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 2, &[(ann, 100)]);
        let b = task(&mut p, "B", 2, &[(ann, 100)]);
        p.task_mut(a).unwrap().priority = 400;
        assert_eq!(p.level().unwrap().delayed, vec![a]);
        assert_eq!(dates(&p, a), ("2026-01-07".into(), "2026-01-08".into()));
        // 1000 on the lower priority: it is never delayed, so the other one is. The delay it has
        // is its own from then on, so that goes first.
        p.clear_leveling();
        p.task_mut(a).unwrap().priority = MAX_PRIORITY;
        assert_eq!(p.level().unwrap().delayed, vec![b]);
        // Both at 1000: nothing moves, and the report says Ann is still overallocated.
        p.clear_leveling();
        p.task_mut(b).unwrap().priority = MAX_PRIORITY;
        let r = p.level().unwrap();
        assert!(r.delayed.is_empty());
        assert_eq!(r.still_over, vec![(ann, d("2026-01-05"))]);
        assert_eq!(r.text(&p), "Levelling delayed no task. Still overallocated: Ann (from 2026-01-05).");
    }

    #[test]
    fn a_task_with_successors_is_kept_and_its_successors_move_with_a_delayed_one() {
        let (mut p, ann) = plan();
        let bob = p.add_resource(Some("Bob"), ResourceType::Work, None).unwrap();
        let a = task(&mut p, "A", 2, &[(ann, 100)]);
        let b = task(&mut p, "B", 2, &[(ann, 100)]);
        let c = task(&mut p, "C", 1, &[(bob, 100)]);
        link(&mut p, c, a);
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![b]);
        // When A is the one delayed (B can't move), C goes with it.
        p.clear_leveling();
        p.task_mut(b).unwrap().priority = MAX_PRIORITY;
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![a]);
        assert_eq!(dates(&p, a), ("2026-01-07".into(), "2026-01-08".into()));
        assert_eq!(dates(&p, c), ("2026-01-09".into(), "2026-01-09".into()));
    }

    #[test]
    fn work_within_max_units_is_left_alone() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 2, &[(ann, 50)]);
        task(&mut p, "B", 2, &[(ann, 50)]);
        let before = p.clone();
        let r = p.level().unwrap();
        assert_eq!(r, LevelReport { rounds: 1, ..LevelReport::default() });
        assert_eq!(r.text(&p), "Nothing to level: no resource is overallocated.");
        assert_eq!(p, before);
        // At 50% Max Units, two half-time tasks are one too many.
        p.resource_mut(ann).unwrap().max_units = FULL_TIME / 2;
        let r = p.level().unwrap();
        assert_eq!(r.delayed.len(), 1);
        assert!(!over(&p));
        assert_eq!(dates(&p, a), ("2026-01-05".into(), "2026-01-06".into()));
    }

    #[test]
    fn one_assignment_over_max_units_can_not_be_levelled_and_says_so() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 3, &[(ann, 200)]);
        let r = p.level().unwrap();
        assert!(r.delayed.is_empty() && !r.stopped);
        assert_eq!(r.still_over, vec![(ann, d("2026-01-05"))]);
        assert_eq!(dates(&p, a).0, "2026-01-05");
        // With a second task, that one waits until the first is done.
        let b = task(&mut p, "B", 1, &[(ann, 100)]);
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![b]);
        assert_eq!(dates(&p, b).0, "2026-01-08");
    }

    fn with(p: &mut Project, f: impl FnOnce(&mut LevelOptions)) -> LevelReport {
        let mut o = LevelOptions::default();
        f(&mut o);
        p.level_with(&o).unwrap()
    }

    /// Monday has two days' work and Tuesday to Friday two more: too much by the day, not the week.
    #[test]
    fn a_week_looked_at_as_a_whole_can_have_room() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 1, &[(ann, 100)]);
        let b = task(&mut p, "B", 1, &[(ann, 100)]);
        assert!(with(&mut p, |o| o.basis = LevelBasis::Week).delayed.is_empty());
        assert!(with(&mut p, |o| o.basis = LevelBasis::Month).delayed.is_empty());
        assert_eq!(p.level().unwrap().delayed, [b]);
        // Six days' work in a week of five: the second waits until the first week has room.
        p.set_duration(a, 4 * D, DurationUnit::Days).unwrap();
        p.set_duration(b, 2 * D, DurationUnit::Days).unwrap();
        let r = with(&mut p, |o| o.basis = LevelBasis::Week);
        assert_eq!((r.delayed.as_slice(), r.still_over.len()), ([b].as_slice(), 0));
        assert_eq!(dates(&p, b).0, "2026-01-09");
    }

    /// A delay in calendar time over days off is made longer from where it began, so the task
    /// moves: Thursday and a day, over a Friday and Monday off, is Tuesday, when Ann is busy; then
    /// Wednesday.
    #[test]
    fn an_elapsed_delay_that_ends_on_days_off_is_levelled_on() {
        let day = |d: &str| d.parse::<crate::Date>().unwrap();
        let mut p = Project::new("t", day("2026-01-08"));
        for off in ["2026-01-09", "2026-01-12"] {
            p.calendar.set_exception(day(off), vec![]).unwrap();
        }
        let ann = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        let (busy, b) = (p.add_task("Busy", 480).unwrap(), p.add_task("B", 60).unwrap());
        for id in [busy, b] {
            p.assign(id, ann, None).unwrap();
        }
        let t = p.task_mut(busy).unwrap();
        (t.priority, t.constraint) = (MAX_PRIORITY, crate::Constraint::MustStartOn(day("2026-01-13").into()));
        let t = p.task_mut(b).unwrap();
        (t.leveling_delay, t.leveling_elapsed) = (1_440, true);
        assert_eq!(crate::schedule(&p).unwrap().tasks[&b].start, day("2026-01-13"));
        p.level_with(&LevelOptions { keep_delays: true, no_splits: true, ..LevelOptions::default() }).unwrap();
        assert_eq!(crate::schedule(&p).unwrap().tasks[&b].start, day("2026-01-14"));
        // Thursday 8:00 to Wednesday 8:00.
        assert_eq!((p.task(b).unwrap().leveling_delay, p.task(b).unwrap().leveling_elapsed), (6 * 1_440, true));
    }

    /// Written without a schedule, a working day's delay is still a day's: from the project's start.
    #[test]
    fn delays_become_calendar_time_without_a_schedule() {
        let mut p = Project::new("t", "2026-03-02".parse().unwrap());
        let id = p.add_task("A", 60).unwrap();
        p.task_mut(id).unwrap().leveling_delay = 480;
        let gate = p.add_task("Gate", 0).unwrap();
        p.task_mut(gate).unwrap().leveling_delay = 480;
        let e = p.with_elapsed_delays(None);
        assert_eq!((e.task(id).unwrap().leveling_delay, e.task(id).unwrap().leveling_elapsed), (1_440, true));
        assert_eq!(crate::schedule(&e).unwrap().tasks, crate::schedule(&p).unwrap().tasks);
    }

    /// Three tasks of Ann's at once: levelling the last alone leaves the first two on top of each other.
    #[test]
    fn level_selection_moves_only_the_tasks_chosen() {
        let (mut p, ann) = plan();
        let [a, b, c] = ["A", "B", "C"].map(|n| task(&mut p, n, 1, &[(ann, 100)]));
        let r = with(&mut p, |o| o.tasks = vec![c]);
        assert_eq!((r.delayed.as_slice(), r.still_over.is_empty()), ([c].as_slice(), false));
        assert_eq!([a, b, c].map(|t| p.task(t).unwrap().leveling_delay > 0), [false, false, true]);
        // And clears only theirs, a summary's being its subtasks'.
        p.level().unwrap();
        let had = p.task(c).unwrap().leveling_delay;
        assert!(had > 0);
        let sum = p.insert_summary(&[b], "S").unwrap();
        with(&mut p, |o| o.tasks = vec![sum]);
        assert_eq!(p.task(c).unwrap().leveling_delay, had);
        assert!(p.level_with(&LevelOptions { tasks: vec![TaskId(999)], ..LevelOptions::default() }).is_err());
    }

    #[test]
    fn a_range_and_a_resource_leave_the_rest_alone() {
        let (mut p, ann) = plan();
        let bob = p.add_resource(Some("Bob"), ResourceType::Work, None).unwrap();
        for who in [ann, bob] {
            task(&mut p, "First", 1, &[(who, 100)]);
            task(&mut p, "Second", 1, &[(who, 100)]);
        }
        assert_eq!(with(&mut p, |o| o.resources = vec![bob]).delayed, [TaskId(4)]);
        assert!(with(&mut p, |o| o.from = Some(d("2026-01-06"))).delayed.is_empty());
        assert!(with(&mut p, |o| o.to = Some(d("2026-01-04"))).delayed.is_empty());
        assert_eq!(with(&mut p, |o| (o.from, o.to) = (Some(d("2026-01-05")), Some(d("2026-01-05")))).delayed.len(), 2);
        // A proposed resource only when asked.
        p.resource_mut(ann).unwrap().details.proposed = true;
        assert_eq!(p.level().unwrap().delayed, [TaskId(4)]);
        assert_eq!(with(&mut p, |o| o.proposed = true).delayed.len(), 2);
        // One that can't be leveled never.
        p.resource_mut(ann).unwrap().details.no_leveling = true;
        assert_eq!(with(&mut p, |o| o.proposed = true).delayed, [TaskId(4)]);
        p.resource_mut(ann).unwrap().details.no_leveling = false;
        with(&mut p, |o| o.proposed = true);
        // Kept delays stay, and aren't counted as this time's.
        assert!(with(&mut p, |o| o.keep_delays = true).delayed.is_empty());
        assert_eq!(p.tasks.iter().filter(|t| t.leveling_delay > 0).count(), 2);
        for bad in [
            LevelOptions { resources: vec![ResourceId(9)], ..Default::default() },
            LevelOptions { from: Some(d("2026-01-06")), to: Some(d("2026-01-05")), ..Default::default() },
        ] {
            assert!(p.level_with(&bad).is_err());
        }
    }

    #[test]
    fn within_slack_the_project_finish_stays() {
        let (mut p, ann) = plan();
        task(&mut p, "Long", 2, &[(ann, 100)]);
        let short = task(&mut p, "Short", 1, &[(ann, 100)]);
        // Both are over on Monday and Tuesday; the second could only follow on Wednesday.
        let r = with(&mut p, |o| o.within_slack = true);
        assert_eq!((dates(&p, short).0.as_str(), r.still_over.len()), ("2026-01-06", 1));
        assert_eq!(schedule(&p).unwrap().finish, d("2026-01-06"));
        assert_eq!(p.level().unwrap().still_over, []);
        assert_eq!(schedule(&p).unwrap().finish, d("2026-01-07"));
    }

    /// The first row has the lower priority and no slack; which goes first depends on the order.
    #[test]
    fn the_levelling_order_decides_who_waits() {
        let (mut p, ann) = plan();
        let low = task(&mut p, "Low", 2, &[(ann, 100)]);
        let high = task(&mut p, "High", 1, &[(ann, 100)]);
        p.task_mut(low).unwrap().priority = 100;
        assert_eq!(with(&mut p, |o| o.order = LevelOrder::Standard).delayed, [high]);
        assert_eq!(with(&mut p, |o| o.order = LevelOrder::IdOnly).delayed, [high]);
        assert_eq!(with(&mut p, |o| o.order = LevelOrder::PriorityStandard).delayed, [low]);
        for o in LevelOrder::ALL {
            assert_eq!(LevelOrder::from_name(o.name()).unwrap(), o);
        }
        for b in LevelBasis::ALL {
            assert_eq!(LevelBasis::from_name(b.name()).unwrap(), b);
        }
    }

    #[test]
    fn must_start_on_is_never_moved() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 2, &[(ann, 100)]);
        let b = task(&mut p, "B", 2, &[(ann, 100)]);
        p.task_mut(a).unwrap().constraint = Constraint::MustStartOn(d("2026-01-05").into());
        p.task_mut(b).unwrap().priority = 900;
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![b], "the Must Start On task stays, whatever the priorities");
        assert_eq!(dates(&p, a).0, "2026-01-05");
    }

    #[test]
    fn a_no_later_than_date_stops_a_delay_and_levelling_gives_up_on_it() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 2, &[(ann, 100)]);
        let b = task(&mut p, "B", 2, &[(ann, 100)]);
        p.task_mut(a).unwrap().priority = MAX_PRIORITY;
        p.task_mut(b).unwrap().constraint = Constraint::StartNoLaterThan(d("2026-01-05").into());
        let r = p.level().unwrap();
        assert!(r.delayed.is_empty(), "a delay that can't move the task is taken back");
        assert_eq!(r.still_over, vec![(ann, d("2026-01-05"))]);
        assert!(!r.stopped);
    }

    #[test]
    fn a_resource_on_leave_is_levelled_on_its_own_calendar() {
        let (mut p, ann) = plan();
        // Ann is off on Tuesday 6 January: A works Monday and Wednesday.
        p.set_resource_exception(ann, d("2026-01-06"), vec![]).unwrap();
        let a = task(&mut p, "A", 2, &[(ann, 100)]);
        let b = task(&mut p, "B", 1, &[(ann, 100)]);
        p.task_mut(a).unwrap().priority = 900;
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![b]);
        assert!(!over(&p));
        assert_eq!(dates(&p, a), ("2026-01-05".into(), "2026-01-07".into()));
        assert_eq!(dates(&p, b), ("2026-01-08".into(), "2026-01-08".into()));
    }

    #[test]
    fn a_part_day_start_is_delayed_to_the_next_morning() {
        let (mut p, ann) = plan();
        // A finishes at 10:00 on Monday; B and C follow it, both Ann's: twelve hours on Monday.
        let a = p.add_task("A", 120).unwrap();
        let b = task(&mut p, "B", 1, &[(ann, 100)]);
        let c = task(&mut p, "C", 1, &[(ann, 100)]);
        link(&mut p, b, a);
        link(&mut p, c, a);
        let r = p.level().unwrap();
        assert_eq!(r.delayed, vec![c]);
        let s = schedule(&p).unwrap();
        // Day by day: B works Monday and two hours of Tuesday, so C waits for Wednesday.
        assert_eq!(s.tasks[&c].start_at, Moment { date: d("2026-01-07"), minute: 8 * 60 });
        assert!(!over(&p));
    }

    /// Dig is under way when Ann's more pressing day on Wednesday comes: it stops on Tuesday evening
    /// and goes on on Thursday. Clear Leveling joins it up again, but for the break made by hand.
    #[test]
    fn work_under_way_is_split_around_a_more_pressing_task() {
        let (mut p, ann) = plan();
        let dig = task(&mut p, "Dig", 4, &[(ann, 100)]);
        let visit = task(&mut p, "Visit", 1, &[(ann, 100)]);
        p.task_mut(visit).unwrap().priority = MAX_PRIORITY;
        p.task_mut(visit).unwrap().constraint = Constraint::StartNoEarlierThan(d("2026-01-07").into());
        let before = p.clone();
        let r = p.level().unwrap();
        assert_eq!((r.split.clone(), r.delayed.len(), r.still_over.len()), (vec![dig], 0, 0));
        assert_eq!(r.text(&p), "Levelling split 1 task.");
        assert_eq!(p.task(dig).unwrap().splits, [Split { after: 2 * D, gap: D, leveling: D }]);
        assert_eq!(dates(&p, dig), ("2026-01-05".into(), "2026-01-09".into()));
        p.clear_leveling();
        assert_eq!(p, before);
        // A day's break of its own there already: longer, and as it was after.
        p.task_mut(dig).unwrap().splits = vec![Split::new(D, D)];
        let own = p.clone();
        p.level().unwrap();
        assert_eq!(p.task(dig).unwrap().splits, [Split { after: D, gap: 2 * D, leveling: D }]);
        p.clear_leveling();
        assert_eq!(p, own);
        // Neither for all tasks nor for this one: it waits whole, for after the visit.
        for whole in [true, false] {
            let mut p = before.clone();
            p.task_mut(dig).unwrap().details.no_level_split = !whole;
            assert_eq!(with(&mut p, |o| o.no_splits = whole).delayed, vec![dig]);
            assert_eq!(dates(&p, dig), ("2026-01-08".into(), "2026-01-13".into()));
        }
    }

    /// A day of Dig is done; what remains makes way, the day done doesn't.
    #[test]
    fn only_the_work_still_to_do_of_a_started_task_moves() {
        let (mut p, ann) = plan();
        let dig = task(&mut p, "Dig", 3, &[(ann, 100)]);
        let visit = task(&mut p, "Visit", 2, &[(ann, 100)]);
        p.task_mut(visit).unwrap().priority = MAX_PRIORITY;
        p.set_progress(dig, &crate::Progress { percent: Some(34), ..Default::default() }).unwrap();
        let done = p.task(dig).unwrap().actual_duration;
        let r = p.level().unwrap();
        assert_eq!(r.split, vec![dig]);
        assert_eq!(p.task(dig).unwrap().splits.iter().map(|s| s.after).collect::<Vec<_>>(), [done]);
        assert_eq!(dates(&p, dig), ("2026-01-05".into(), "2026-01-08".into()));
        // Monday, when both were worked on, can't be helped.
        assert_eq!(r.still_over, vec![(ann, d("2026-01-05"))]);
        // Once more of it is done, the break is what happened.
        p.set_progress(dig, &crate::Progress { percent: Some(67), ..Default::default() }).unwrap();
        p.clear_leveling();
        assert_eq!(p.task(dig).unwrap().splits.len(), 1);
    }

    /// Ann and Bob lay pipes; Ann has another day's work first, and Bob doesn't wait for her.
    #[test]
    fn only_the_overallocated_resource_waits() {
        let (mut p, ann) = plan();
        let bob = p.add_resource(Some("Bob"), ResourceType::Work, None).unwrap();
        let first = task(&mut p, "First", 1, &[(ann, 100)]);
        p.task_mut(first).unwrap().priority = MAX_PRIORITY;
        let pipes = task(&mut p, "Pipes", 2, &[(ann, 100), (bob, 100)]);
        let before = p.clone();
        let r = p.level().unwrap();
        assert_eq!((r.delayed.clone(), r.still_over.len()), (vec![pipes], 0));
        let waits = |p: &Project| p.assignments.iter().filter(|a| a.task == pipes).map(|a| a.leveling_delay).collect::<Vec<_>>();
        assert_eq!((waits(&p), p.task(pipes).unwrap().leveling_delay), (vec![D, 0], 0));
        assert_eq!(dates(&p, pipes), ("2026-01-05".into(), "2026-01-07".into()));
        p.clear_leveling();
        assert_eq!(p, before);
        // Bob is needed on First too: both wait, so the task does.
        p.assign(first, bob, None).unwrap();
        p.level().unwrap();
        assert_eq!((waits(&p), p.task(pipes).unwrap().leveling_delay), (vec![0, 0], D));
        // Told to move tasks whole, or a Fixed Duration one: Bob waits with Ann.
        for way in 0..3 {
            let mut p = before.clone();
            match way {
                0 => p.task_mut(pipes).unwrap().task_type = crate::TaskType::FixedDuration,
                1 => p.task_mut(pipes).unwrap().details.no_level_assignments = true,
                _ => {}
            }
            with(&mut p, |o| o.whole_tasks = way == 2);
            assert_eq!((waits(&p), p.task(pipes).unwrap().leveling_delay), (vec![0, 0], D), "{way}");
        }
    }

    /// Two half days, both from Monday morning: the day has room, the morning hasn't.
    #[test]
    fn by_the_hour_an_overlap_in_the_day_is_levelled() {
        let (mut p, ann) = plan();
        let a = p.add_task("A", 240).unwrap();
        let b = p.add_task("B", 240).unwrap();
        for t in [a, b] {
            p.assign(t, ann, None).unwrap();
        }
        assert_eq!(p.clone().level().unwrap().text(&p), "Nothing to level: no resource is overallocated.");
        for basis in [LevelBasis::Minute, LevelBasis::Hour] {
            let mut p = p.clone();
            let r = with(&mut p, |o| o.basis = basis);
            assert_eq!((r.delayed.clone(), r.still_over.len()), (vec![b], 0));
            assert_eq!(schedule(&p).unwrap().tasks[&b].start_at, Moment { date: d("2026-01-05"), minute: 13 * 60 });
        }
        // Half an hour of overlap is over by the minute, not by the hour.
        p.task_mut(b).unwrap().leveling_delay = 210;
        for (basis, n) in [(LevelBasis::Minute, 1), (LevelBasis::Hour, 0)] {
            let r = with(&mut p.clone(), |o| (o.basis, o.keep_delays) = (basis, true));
            assert_eq!(r.delayed.len() + r.split.len(), n);
        }
        // A meeting in the middle of the morning: A stops for it, and goes on after.
        p.task_mut(b).unwrap().leveling_delay = 60;
        p.task_mut(b).unwrap().priority = MAX_PRIORITY;
        p.set_duration(b, 60, DurationUnit::Hours).unwrap();
        let r = with(&mut p, |o| (o.basis, o.keep_delays) = (LevelBasis::Minute, true));
        assert_eq!((r.split, r.still_over.len()), (vec![a], 0));
        assert_eq!(p.task(a).unwrap().splits, [Split { after: 60, gap: 60, leveling: 60 }]);
    }

    /// Another plan has Ann for half of Monday to Wednesday and all of Thursday. A full-time task goes
    /// after all of it, one at 50% runs beside it until Thursday; where she has nothing here, that
    /// she is too busy there is not this plan's to level.
    #[test]
    fn by_the_minute_other_plans_work_takes_its_share_of_the_day() {
        let there = |ann: ResourceId, days: &[(&str, i64)]| crate::OtherPlan {
            id: None,
            kept: Default::default(),
            name: "Fair".into(),
            work: [(ann, days.iter().map(|(day, w)| (d(day), *w)).collect())].into(),
            times: Default::default(),
        };
        let week = [("2026-01-05", 240), ("2026-01-06", 240), ("2026-01-07", 240), ("2026-01-08", 480)];
        for basis in [LevelBasis::Minute, LevelBasis::Hour] {
            let levelled = |days: i64, units: u32, week: &[(&str, i64)]| {
                let (mut p, ann) = plan();
                let a = task(&mut p, "A", days, &[(ann, units)]);
                p.other_plans = vec![there(ann, week)];
                let r = with(&mut p, |o| o.basis = basis);
                let now = schedule(&p).unwrap().tasks[&a];
                (now.start_at, now.finish_at.date, r)
            };
            let (start, finish, r) = levelled(1, 100, &week);
            assert_eq!((start, finish), (Moment { date: d("2026-01-09"), minute: 480 }, d("2026-01-09")));
            assert_eq!((r.delayed.len(), r.still_over.len()), (1, 0));
            assert!(r.rounds <= 4, "the days alike are waited for at once: {}", r.rounds);
            let (start, _, r) = levelled(3, 50, &week);
            assert_eq!((start.date, r.delayed.len(), r.still_over.len()), (d("2026-01-05"), 0, 0));
            // Four days of it: the last goes round Thursday.
            let (start, finish, r) = levelled(4, 50, &week);
            assert_eq!((start.date, finish, r.split.len(), r.still_over.len()), (d("2026-01-05"), d("2026-01-09"), 1, 0));
            // Too busy there, on Tuesday; here only Monday.
            let (start, _, r) = levelled(1, 100, &[("2026-01-06", 960)]);
            assert_eq!((start.date, r.delayed.len(), r.still_over.len()), (d("2026-01-05"), 0, 0));
            // Too much by itself stays where it is, and is said.
            let (start, _, r) = levelled(1, 200, &week);
            assert_eq!((start.date, r.delayed.len(), r.still_over.len()), (d("2026-01-05"), 0, 1));
        }
    }

    /// Two other plans have Ann on Monday morning, one of them full-time and one at 50% until noon on
    /// Tuesday: half a day here goes to Tuesday afternoon, and at 50% to Monday's.
    #[test]
    fn by_the_minute_other_plans_work_is_when_it_is_there() {
        let other = |minutes: i64, units: u32| {
            let (mut p, ann) = plan();
            let id = p.add_task("There", minutes).unwrap();
            p.assign(id, ann, Some(Units::Work(units * FULL_TIME / 100))).unwrap();
            p
        };
        for basis in [LevelBasis::Minute, LevelBasis::Hour] {
            let start = |units: u32, others: &[(i64, u32)]| {
                let (mut p, ann) = plan();
                let a = p.add_task("A", 240).unwrap();
                p.assign(a, ann, Some(Units::Work(units * FULL_TIME / 100))).unwrap();
                for (i, (minutes, units)) in others.iter().enumerate() {
                    let o = other(*minutes, *units);
                    let s = schedule(&o).unwrap();
                    p.count_plan(&format!("{i}.projectcraft"), &o, &s, &o.usage(&s).unwrap()).unwrap();
                }
                let r = with(&mut p, |o| o.basis = basis);
                assert!(r.still_over.is_empty());
                schedule(&p).unwrap().tasks[&a].start_at
            };
            let at = |day: &str, minute: u16| Moment { date: d(day), minute };
            assert_eq!(start(100, &[(240, 100)]), at("2026-01-05", 780));
            assert_eq!(start(100, &[(240, 100), (720, 50)]), at("2026-01-06", 780));
            assert_eq!(start(50, &[(240, 100), (720, 50)]), at("2026-01-05", 780));
        }
    }

    /// Ann is off Dig on Tuesday, typed by day, so a day's Survey then is no clash; on Wednesday it
    /// is. Nor is Survey at 50% while a Back Loaded task is at 50% or less.
    #[test]
    fn by_the_minute_work_counts_as_it_is_spread() {
        let on = |day: &str, shaped: bool| {
            let (mut p, ann) = plan();
            let dig = task(&mut p, "Dig", 3, &[(ann, 100)]);
            if shaped {
                let s = schedule(&p).unwrap();
                p.set_day_work(&s, dig, ann, d("2026-01-06"), 0).unwrap();
            }
            let survey = task(&mut p, "Survey", 1, &[(ann, 100)]);
            p.task_mut(survey).unwrap().constraint = Constraint::StartNoEarlierThan(d(day).into());
            let r = with(&mut p, |o| o.basis = LevelBasis::Minute);
            r.delayed.len() + r.split.len()
        };
        assert_eq!((on("2026-01-06", false), on("2026-01-06", true), on("2026-01-07", true)), (1, 0, 1));
        let loaded = |days: i64| {
            let (mut p, ann) = plan();
            let a = task(&mut p, "A", 5, &[(ann, 100)]);
            p.set_contour(a, ann, crate::Contour::BackLoaded).unwrap();
            task(&mut p, "B", days, &[(ann, 50)]);
            let r = with(&mut p, |o| o.basis = LevelBasis::Minute);
            r.delayed.len() + r.split.len()
        };
        assert_eq!((loaded(4), loaded(9) > 0), (0, true));
        // Back loaded over 5 days and stopped for a week after two: 10% and 25% or so before the
        // break, up to 100% after it. A full-time day's Survey clashes with either; at 50%, only after.
        let split = |day: &str, units: u32| {
            let (mut p, ann) = plan();
            let a = task(&mut p, "A", 5, &[(ann, 100)]);
            p.set_contour(a, ann, crate::Contour::BackLoaded).unwrap();
            let length = p.task(a).unwrap().duration;
            p.task_mut(a).unwrap().splits = vec![Split::new(960, 5 * 480)];
            let survey = task(&mut p, "Survey", 1, &[(ann, units)]);
            p.task_mut(survey).unwrap().constraint = Constraint::StartNoEarlierThan(d(day).into());
            let last = schedule(&p).unwrap().tasks[&a].finish_at.date;
            assert_eq!((p.task(a).unwrap().duration, last > d("2026-01-14")), (length, true));
            let r = with(&mut p, |o| (o.basis, o.keep_delays) = (LevelBasis::Minute, true));
            r.delayed.len() + r.split.len()
        };
        // Monday; in the break; the last days.
        assert_eq!([split("2026-01-05", 50), split("2026-01-08", 100), split("2026-01-05", 100), split("2026-01-20", 50)], [0, 0, 1, 1]);
    }

    #[test]
    fn a_manually_scheduled_task_moves_only_when_told_to() {
        let (mut p, ann) = plan();
        let a = task(&mut p, "A", 1, &[(ann, 100)]);
        let b = task(&mut p, "B", 2, &[(ann, 100)]);
        p.task_mut(a).unwrap().priority = MAX_PRIORITY;
        let s = schedule(&p).unwrap();
        p.set_manual(&[b], true, &s).unwrap();
        assert!(p.level().unwrap().delayed.is_empty());
        let r = with(&mut p, |o| o.manual = true);
        assert_eq!((r.delayed, r.still_over.len()), (vec![b], 0));
        assert_eq!(dates(&p, b), ("2026-01-06".into(), "2026-01-07".into()));
        assert_eq!(p.task(b).unwrap().leveling_delay, 0);
    }

    proptest::proptest! {
        /// Plans with links, priorities, constraints, leave and overlapping assignments: levelling
        /// never panics or spins, levelling twice is the same, and Clear Leveling restores the plan.
        #[test]
        fn levelling_is_bounded_deterministic_and_clears(
            durations in proptest::collection::vec(0i64..2400, 1..10),
            preds in proptest::collection::vec((0usize..10, 0u32..11), 0..8),
            priorities in proptest::collection::vec((0usize..10, 0u32..1001), 0..6),
            constrained in proptest::collection::vec((0usize..10, 0usize..8, 0i64..20), 0..4),
            leave in proptest::collection::vec((0usize..3, 0i64..30), 0..6),
            max in proptest::collection::vec(1u32..30_000, 3),
            assigned in proptest::collection::vec((0usize..10, 0usize..3, 1u32..30_000), 0..14),
            there in proptest::collection::btree_map((0u32..3, 0i64..20), 1i64..900, 0..12),
            shaped in proptest::collection::vec((0usize..10, 0usize..3, 0usize..8, 1i64..2_400, 1i64..3_000), 0..6),
            basis in 0usize..5,
        ) {
            let mut p = Project::new("t", d("2026-01-05"));
            let ids: Vec<TaskId> = durations.iter().enumerate().map(|(i, m)| p.add_task(format!("T{i}"), *m).unwrap()).collect();
            for (succ, pred) in preds {
                if let Some(&id) = ids.get(succ) {
                    let _ = p.set_preds(id, vec![Link { pred: TaskId(pred), kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days }]);
                }
            }
            for (row, pr) in priorities {
                p.tasks[row % ids.len()].priority = pr;
            }
            for (row, code, day) in constrained {
                let c = Constraint::from_code(Constraint::CODES[code], d("2026-01-05").add_days(day).map(Into::into)).unwrap();
                p.tasks[row % ids.len()].constraint = c;
            }
            let people: Vec<ResourceId> = ["Ann", "Bob", "Cat"].iter().map(|n| p.add_resource(Some(n), ResourceType::Work, None).unwrap()).collect();
            for (r, m) in people.iter().zip(&max) {
                p.resource_mut(*r).unwrap().max_units = *m;
            }
            for (r, day) in leave {
                let _ = p.set_resource_exception(people[r], d("2026-01-05").add_days(day).unwrap(), vec![]);
            }
            for (row, r, units) in assigned {
                if let Some(&id) = ids.get(row) {
                    let _ = p.assign(id, people[r], Some(Units::Work(units)));
                }
            }
            for (row, r, contour, after, gap) in shaped {
                let id = ids[row % ids.len()];
                let _ = p.set_contour(id, people[r], crate::Contour::ALL[contour]);
                let t = p.task_mut(id).unwrap();
                if after < t.duration && t.splits.is_empty() {
                    t.splits.push(Split::new(after, gap));
                }
            }
            p.normalize_splits();
            let mut elsewhere: BTreeMap<ResourceId, Vec<(Date, i64)>> = BTreeMap::new();
            for ((r, day), w) in there {
                elsewhere.entry(ResourceId(r + 1)).or_default().push((d("2026-01-05").add_days(day).unwrap(), w));
            }
            if !elsewhere.is_empty() {
                // Half of them know when: from ten to one, whatever the calendar says.
                let at = |date: Date, minute: u16| Moment { date, minute };
                let busy = |(d, w): &(Date, i64)| crate::Busy { from: at(*d, 600), to: at(*d, 780), units: *w as u32 * 20 };
                let times = elsewhere.iter().filter(|(r, _)| r.0 != 2).map(|(r, days)| (*r, days.iter().map(busy).collect())).collect();
                p.other_plans = vec![crate::OtherPlan { name: "Fair".into(), id: None, kept: Default::default(), work: elsewhere, times }];
                p.check_other_plans().unwrap();
            }
            let before = p.clone();
            if schedule(&p).is_err() {
                return Ok(());
            }
            let options = LevelOptions { basis: LevelBasis::ALL[basis], ..LevelOptions::default() };
            let r = p.level_with(&options).unwrap();
            let once = p.clone();
            proptest::prop_assert_eq!(&p.level_with(&options).unwrap(), &r);
            proptest::prop_assert_eq!(&p, &once);
            proptest::prop_assert!(r.rounds <= MAX_LEVEL_ROUNDS);
            // Every overallocation it leaves is reported.
            let s = schedule(&p).unwrap();
            let left: Vec<(ResourceId, Date)> = usage(&p, &s).unwrap().resources.iter().filter_map(|r| r.over.first().map(|d| (r.id, *d))).collect();
            proptest::prop_assert!(options.basis != LevelBasis::Day || left == r.still_over);
            for t in &p.tasks {
                proptest::prop_assert!((0..=MAX_MINUTES).contains(&t.leveling_delay));
                proptest::prop_assert!(t.check_splits().is_ok());
                if t.priority == MAX_PRIORITY || p.is_summary(t.id) || t.duration == 0 {
                    proptest::prop_assert_eq!(t.leveling_delay, 0);
                }
            }
            p.clear_leveling();
            proptest::prop_assert_eq!(p, before);
        }
    }
}
