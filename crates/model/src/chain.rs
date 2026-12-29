//! Critical chain scheduling: each task at its **focused** duration (what it takes worked on without
//! interruption), and the **safety** taken out (its **safe** duration less that) pooled in buffers.
//!
//! The critical chain is the longest path once each resource does one thing at a time. A project
//! buffer goes after it, a feeding buffer where another chain joins it, and a milestone buffer before
//! each milestone chosen. Buffers are tasks with no work. As a chain slips its buffer shrinks, so what
//! follows it stays where it was planned until the buffer is used up.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::chain_sim::{Simulation, Spread};
use crate::resource_calendar::count_to;
use crate::{
    Assignment, Constraint, Date, Driver, DurationUnit, LevelBasis, LevelOptions, LevelOrder, Link, LinkKind, MAX_MINUTES, MAX_TASKS, MINUTES_IN_DAY,
    ModelError, Moment, Outline, Project, ResourceId, Schedule, Split, TaskId, TaskType, Units, schedule,
};

/// Most buffers one plan gets; chains past it are named as unprotected.
pub const MAX_BUFFERS: usize = 2_000;
/// Most readings kept of one buffer.
const MAX_READINGS: usize = 1_000;
/// Most schedules tried to start feeding chains later.
const MAX_TRIES: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BufferKind {
    Project,
    Feeding,
    Milestone,
}

impl BufferKind {
    pub fn name(self) -> &'static str {
        match self {
            BufferKind::Project => "Project",
            BufferKind::Feeding => "Feeding",
            BufferKind::Milestone => "Milestone",
        }
    }

    pub fn from_name(text: &str) -> Option<BufferKind> {
        [BufferKind::Project, BufferKind::Feeding, BufferKind::Milestone].into_iter().find(|k| k.name().eq_ignore_ascii_case(text.trim()))
    }
}

/// What a task keeps for the critical chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Estimates {
    /// Working minutes when worked on without interruption, about as likely as not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<i64>,
    /// Working minutes with the usual allowance, about 90% sure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safe: Option<i64>,
    /// Set on a buffer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer: Option<BufferKind>,
}

impl Estimates {
    /// For `skip_serializing_if`.
    pub fn is_empty(&self) -> bool {
        *self == Estimates::default()
    }

    /// Refuses what a command would, for a loaded file.
    pub fn check(&self) -> Result<(), ModelError> {
        for n in [self.focused, self.safe].into_iter().flatten() {
            crate::check_minutes(n)?;
        }
        match self.focused.zip(self.safe) {
            Some((f, s)) if f > s => Err(ModelError::Invalid("a focused duration can't be longer than the safe one".into())),
            _ => Ok(()),
        }
    }
}

/// How a buffer's size is worked out from its chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Sizing {
    /// Half the safety taken out of the chain's tasks.
    #[default]
    CutAndPaste,
    /// The square root of the sum of its squares.
    RootSquareError,
    /// A percent of the chain's own length.
    Percent,
    /// What makes the project finish in time in so many of 100 simulations.
    MonteCarlo,
}

impl Sizing {
    pub const ALL: [Sizing; 4] = [Sizing::CutAndPaste, Sizing::RootSquareError, Sizing::Percent, Sizing::MonteCarlo];
    pub const NAMES: [&'static str; 4] = ["Cut and Paste", "Root Square Error", "Percent of Chain", "Monte Carlo"];

    pub fn name(self) -> &'static str {
        Sizing::NAMES.get(self as usize).copied().unwrap_or("Cut and Paste")
    }

    pub fn from_name(text: &str) -> Result<Sizing, ModelError> {
        crate::resource::pick(text.trim(), &Sizing::ALL, Sizing::name, "buffer sizing method")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChainSettings {
    pub sizing: Sizing,
    /// Of the chain's length, for [`Sizing::Percent`].
    pub percent: u8,
    /// How sure the project buffer makes the finish, for [`Sizing::MonteCarlo`].
    pub target: u8,
    pub runs: u32,
    pub seed: u64,
    pub spread: Spread,
    /// The focused duration of a task without one, as a percent of its safe one.
    pub focus: u8,
    /// Working minutes; no buffer is smaller.
    pub minimum: i64,
    /// Sizes rounded up to whole days.
    pub whole_days: bool,
    /// Milestones on the critical chain to put a buffer before.
    pub milestones: BTreeSet<TaskId>,
    /// The percent of a buffer used where yellow begins, with none of the chain done and with all of it.
    pub yellow: [u8; 2],
    pub red: [u8; 2],
}

impl Default for ChainSettings {
    fn default() -> Self {
        ChainSettings {
            sizing: Sizing::default(),
            percent: 50,
            target: 90,
            runs: 1_000,
            seed: 1,
            spread: Spread::default(),
            focus: 50,
            minimum: 0,
            whole_days: false,
            milestones: BTreeSet::new(),
            yellow: [15, 70],
            red: [30, 90],
        }
    }
}

impl ChainSettings {
    pub fn check(&self) -> Result<(), ModelError> {
        let bad = |what: &str| Err(ModelError::Invalid(what.into()));
        crate::check_minutes(self.minimum)?;
        if !(1..=100).contains(&self.percent) || !(1..=100).contains(&self.focus) {
            return bad("the percent of the chain and the share of the safe duration are between 1 and 100");
        }
        if !(50..=99).contains(&self.target) {
            return bad("the target confidence is between 50 and 99");
        }
        if !(100..=crate::chain_sim::MAX_RUNS).contains(&self.runs) {
            return bad("a simulation takes between 100 and 10000 runs");
        }
        if self.milestones.len() > MAX_BUFFERS {
            return bad("too many milestones to buffer");
        }
        if self.yellow.iter().zip(&self.red).any(|(y, r)| y >= r || *r > 100) {
            return bad("the red line is above the yellow one, and neither is over 100");
        }
        Ok(())
    }

    /// The size of the buffer of a chain with these tasks' safeties and this length.
    fn size(&self, safeties: &[i64], length: i64, p: &Project) -> i64 {
        let sum: i128 = safeties.iter().map(|s| i128::from(*s)).sum();
        let raw = match self.sizing {
            Sizing::CutAndPaste => (sum + 1) / 2,
            Sizing::Percent => (i128::from(length) * i128::from(self.percent) + 99) / 100,
            // Monte Carlo sizes the project buffer from outside.
            Sizing::RootSquareError | Sizing::MonteCarlo => {
                let squares: u128 = safeties.iter().map(|s| u128::from(s.unsigned_abs()).pow(2)).sum();
                let root = squares.isqrt();
                i128::try_from(if root * root < squares { root + 1 } else { root }).unwrap_or(0)
            }
        };
        self.fit(i64::try_from(raw).unwrap_or(MAX_MINUTES), p)
    }

    fn fit(&self, size: i64, p: &Project) -> i64 {
        let size = size.max(self.minimum).min(MAX_MINUTES);
        let day = p.minutes_per_day().max(1);
        if !self.whole_days || size % day == 0 { size } else { (size / day + 1).saturating_mul(day).min(MAX_MINUTES) }
    }

    /// The zone of a buffer with so many percent of its chain done and of itself used.
    pub fn zone(&self, complete: i64, used: i64) -> Zone {
        let at = |[from, to]: [u8; 2]| i64::from(from) * 100 + (i64::from(to) - i64::from(from)) * complete.clamp(0, 100);
        match used.saturating_mul(100) {
            u if u >= at(self.red) => Zone::Red,
            u if u >= at(self.yellow) => Zone::Yellow,
            _ => Zone::Green,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Green,
    Yellow,
    Red,
}

impl Zone {
    pub fn name(self) -> &'static str {
        match self {
            Zone::Green => "Green",
            Zone::Yellow => "Yellow",
            Zone::Red => "Red",
        }
    }
}

/// A buffer as it stood on a status date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    pub date: Date,
    /// Percent of the chain done, and of the buffer used (over 100 once it is overrun).
    pub complete: i64,
    pub used: i64,
}

/// A buffer and the chain it protects, as planned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Buffer {
    pub task: TaskId,
    pub kind: BufferKind,
    /// Its chain, first to last.
    pub chain: Vec<TaskId>,
    /// When the chain was planned to start and to end.
    pub start: Moment,
    pub end: Moment,
    pub size: i64,
    pub sizing: Sizing,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readings: Vec<Reading>,
}

/// A buffer now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferStatus {
    /// Working minutes of the buffer used, and the percents of [`Reading`].
    pub minutes: i64,
    pub complete: i64,
    pub used: i64,
    pub zone: Zone,
}

/// Whether the critical chain can give a task another duration.
fn shortens(t: &crate::Task) -> bool {
    let still = t.actual_start.is_none() && t.manual.is_none() && !t.inactive && !t.is_external() && !t.is_inserted();
    still && !t.duration_unit.is_elapsed() && t.chain.buffer.is_none()
}

/// A task as it was before, where the critical chain changed it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Before {
    duration: i64,
    unit: DurationUnit,
    constraint: Constraint,
    leveling_delay: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    leveling_elapsed: bool,
    splits: Vec<Split>,
    assignments: Vec<Assignment>,
    /// Its estimates, and those it was given in place of missing ones.
    estimates: Estimates,
    given: Estimates,
}

/// The critical chain while it is on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainPlan {
    pub buffers: Vec<Buffer>,
    /// When the critical chain and the project buffer after it were planned to end.
    pub focused: Moment,
    pub committed: Moment,
    /// Tasks nothing follows, off the critical chain: no buffer protects what they are for.
    pub loose: Vec<TaskId>,
    /// Tasks that join the critical chain with no buffer between: by another kind of link, or past [`MAX_BUFFERS`].
    pub unprotected: Vec<TaskId>,
    /// The critical chain waits for a feeding buffer.
    pub waits: bool,
    before: BTreeMap<TaskId, Before>,
    /// The links added: a task and its predecessor.
    tied: Vec<(TaskId, TaskId)>,
    /// The links buffers took the place of, and where they were in their task's list.
    cut: Vec<(TaskId, usize, Link)>,
}

/// The critical chain of a plan: how it is set up, and the chain while it is on.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Chain {
    #[serde(default)]
    pub settings: ChainSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<ChainPlan>,
}

fn fs(pred: TaskId) -> Link {
    Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days }
}

/// The plan's tasks as a chain is followed back through them.
struct Net<'a> {
    p: &'a Project,
    s: &'a Schedule,
    rows: HashMap<TaskId, usize>,
    parent: Vec<Option<usize>>,
    kids: Vec<Vec<usize>>,
    /// Each resource's tasks, by when they finish.
    crews: HashMap<ResourceId, Vec<(Moment, usize)>>,
    works: HashMap<TaskId, Vec<ResourceId>>,
}

impl<'a> Net<'a> {
    fn of(p: &'a Project, s: &'a Schedule) -> Net<'a> {
        let kids = Outline::of(p).children();
        let mut parent = vec![None; kids.len()];
        for (row, ks) in kids.iter().enumerate() {
            for k in ks {
                if let Some(x) = parent.get_mut(*k) {
                    *x = Some(row);
                }
            }
        }
        let rows: HashMap<TaskId, usize> = p.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
        let mut net = Net { p, s, rows, parent, kids, crews: HashMap::new(), works: HashMap::new() };
        for a in p.assignments.iter().filter(|a| matches!(a.units, Units::Work(u) if u > 0)) {
            let Some(row) = net.rows.get(&a.task).copied().filter(|r| net.counts(*r)) else { continue };
            let Some(d) = s.tasks.get(&a.task) else { continue };
            net.crews.entry(a.resource).or_default().push((d.finish_at, row));
            net.works.entry(a.task).or_default().push(a.resource);
        }
        net.crews.values_mut().for_each(|c| c.sort_unstable());
        net
    }

    fn id(&self, row: usize) -> Option<TaskId> {
        self.p.tasks.get(row).map(|t| t.id)
    }

    fn is_leaf(&self, row: usize) -> bool {
        self.kids.get(row).is_some_and(Vec::is_empty)
    }

    /// An active task that isn't a summary.
    fn counts(&self, row: usize) -> bool {
        self.is_leaf(row) && self.id(row).and_then(|id| self.s.tasks.get(&id)).is_some_and(|d| !d.inactive)
    }

    fn span(&self, row: usize) -> Option<(Moment, Moment)> {
        self.id(row).and_then(|id| self.s.tasks.get(&id)).map(|d| (d.start_at, d.finish_at))
    }

    /// Itself, or of a summary's tasks the one that sets the end the link counts from.
    fn leaf(&self, row: usize, kind: LinkKind) -> Option<usize> {
        let (mut todo, mut best) = (vec![row], None::<(Moment, usize)>);
        while let Some(r) = todo.pop() {
            todo.extend(self.kids.get(r).into_iter().flatten().copied());
            let Some((from, to)) = self.span(r).filter(|_| self.counts(r)) else { continue };
            let better = |b: &(Moment, usize)| match kind {
                LinkKind::FS | LinkKind::FF => (to, std::cmp::Reverse(r)) > (b.0, std::cmp::Reverse(b.1)),
                LinkKind::SS | LinkKind::SF => (from, r) < *b,
            };
            if best.as_ref().is_none_or(better) {
                best = Some((if matches!(kind, LinkKind::FS | LinkKind::FF) { to } else { from }, r));
            }
        }
        best.map(|(_, r)| r)
    }

    /// The task and the summaries it is in.
    fn over(&self, row: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(row), |r| self.parent.get(*r).copied().flatten())
    }

    /// The last to finish of those that share a resource with it and are done when it starts.
    fn same_resource(&self, row: usize) -> Option<usize> {
        let ((from, _), id) = self.span(row).zip(self.id(row))?;
        let before = self.works.get(&id)?.iter().filter_map(|r| {
            let crew = self.crews.get(r)?;
            let n = crew.partition_point(|(to, _)| *to <= from);
            crew.get(..n)?.iter().rev().take(8).find(|(_, r)| *r != row && self.span(*r).is_some_and(|(at, _)| at < from)).copied()
        });
        before.max().map(|(_, r)| r)
    }

    /// What set the start of `row`, and whether that was a shared resource.
    fn prev(&self, row: usize) -> Option<(usize, bool)> {
        let from = self.span(row)?.0;
        // The link that drives it may be a summary's it is in.
        for r in self.over(row) {
            let Some(t) = self.p.tasks.get(r) else { break };
            match self.s.tasks.get(&t.id).map(|d| d.driver) {
                Some(Driver::Link(pred)) => {
                    let link = t.preds.iter().find(|l| l.pred == pred)?;
                    return self.leaf(self.rows.get(&pred).copied()?, link.kind).map(|r| (r, false));
                }
                Some(Driver::ParentSummary(_)) => {}
                Some(Driver::ProjectStart | Driver::Constraint) if r == row => return None,
                _ => break,
            }
        }
        // Held by levelling, or where it really started or was put: the last thing done before it.
        let links = self.over(row).filter_map(|r| self.p.tasks.get(r)).flat_map(|t| t.preds.iter()).filter(|l| l.kind == LinkKind::FS);
        let linked = links
            .filter_map(|l| self.leaf(self.rows.get(&l.pred).copied()?, l.kind))
            .filter_map(|r| Some((self.span(r)?.1, r)))
            .filter(|(to, r)| *to <= from && *r != row)
            .max();
        let shared = self.same_resource(row).and_then(|r| Some((self.span(r)?.1, r)));
        match (linked, shared) {
            (Some(l), Some(s)) if s.0 > l.0 => Some((s.1, true)),
            (Some(l), _) => Some((l.1, false)),
            (None, s) => s.map(|s| (s.1, true)),
        }
    }

    /// The chain that ends at `row`, first to last, back to the start or to a task in `stop`; each
    /// with whether a resource ties it to the one before.
    fn chain(&self, row: usize, stop: &HashSet<usize>) -> Vec<(usize, bool)> {
        let (mut out, mut seen, mut at) = (Vec::new(), HashSet::new(), Some(row));
        while let Some(r) = at.filter(|r| !stop.contains(r) && seen.insert(*r)) {
            let before = self.prev(r);
            out.push((r, before.is_some_and(|(b, shared)| shared && !stop.contains(&b))));
            at = before.map(|(b, _)| b);
        }
        out.reverse();
        out
    }
}

impl Project {
    /// The buffer that task `id` is, while the critical chain is on.
    pub fn buffer_of(&self, id: TaskId) -> Option<&Buffer> {
        self.chain_plan()?.buffers.iter().find(|b| b.task == id)
    }

    pub fn chain_plan(&self) -> Option<&ChainPlan> {
        self.chain.as_ref()?.plan.as_ref()
    }

    /// The focused and safe durations of a task the critical chain can shorten.
    fn estimates_of(&self, id: TaskId, focus: u8) -> Option<(i64, i64)> {
        let t = self.task(id).ok()?;
        if !shortens(t) || t.duration <= 0 {
            return None;
        }
        let safe = t.chain.safe.unwrap_or(t.duration).max(t.chain.focused.unwrap_or(0));
        if safe <= 0 {
            return None;
        }
        let focused = t.chain.focused.unwrap_or(safe.saturating_mul(i64::from(focus)).saturating_add(99) / 100);
        Some((focused.max(1).min(safe), safe))
    }

    /// Sets a task's focused and safe durations; none clears one. While the critical chain is on, a
    /// task not started takes its new focused duration.
    pub fn set_estimates(&mut self, id: TaskId, focused: Option<Option<i64>>, safe: Option<Option<i64>>) -> Result<(), ModelError> {
        if self.is_summary(id) {
            return Err(ModelError::Invalid("a summary has no focused or safe duration of its own".into()));
        }
        let t = self.task(id)?;
        if t.chain.buffer.is_some() {
            return Err(ModelError::Invalid("a buffer's size is worked out from its chain".into()));
        }
        let new = Estimates { focused: focused.unwrap_or(t.chain.focused), safe: safe.unwrap_or(t.chain.safe), buffer: None };
        new.check()?;
        let unit = t.duration_unit;
        // One with no duration is a milestone, unless the critical chain had it as a task.
        let takes = shortens(t) && self.chain_plan().is_some_and(|c| t.duration > 0 || c.before.contains_key(&id));
        self.task_mut(id)?.chain = new;
        if takes && let Some(f) = new.focused {
            self.set_focused(id, f, unit)?;
        }
        Ok(())
    }

    /// A shorter duration with less work, whatever the task's type: the units stay.
    fn set_focused(&mut self, id: TaskId, duration: i64, unit: DurationUnit) -> Result<(), ModelError> {
        let t = self.task_mut(id)?;
        let was = std::mem::replace(&mut t.task_type, TaskType::FixedUnits);
        let done = self.set_duration(id, duration, unit);
        self.task_mut(id)?.task_type = was;
        done
    }

    /// Turns the critical chain on with these settings, or works it out again when it is.
    pub fn start_chain(&mut self, settings: ChainSettings) -> Result<(), ModelError> {
        // The same chain's readings carry on.
        let readings: HashMap<(BufferKind, Option<TaskId>), Vec<Reading>> = self
            .chain_plan()
            .into_iter()
            .flat_map(|c| &c.buffers)
            .map(|b| ((b.kind, b.chain.last().copied().filter(|_| b.kind != BufferKind::Project)), b.readings.clone()))
            .collect();
        self.stop_chain()?;
        let old = self.clone();
        let mut plan = self.chained(&settings)?;
        for b in &mut plan.buffers {
            let key = (b.kind, b.chain.last().copied().filter(|_| b.kind != BufferKind::Project));
            b.readings = readings.get(&key).cloned().unwrap_or_default();
        }
        let crews = |p: &Project| -> HashMap<TaskId, Vec<Assignment>> {
            p.assignments.iter().fold(HashMap::new(), |mut m, a| {
                m.entry(a.task).or_insert_with(Vec::new).push(a.clone());
                m
            })
        };
        let (mut was, now) = (crews(&old), crews(self));
        for t in &old.tasks {
            let Ok(n) = self.task(t.id) else { continue };
            let crew = was.remove(&t.id);
            let same = (n.duration, n.constraint, n.leveling_delay, n.leveling_elapsed, &n.splits, n.chain)
                == (t.duration, t.constraint, t.leveling_delay, t.leveling_elapsed, &t.splits, t.chain);
            if same && crew.as_ref() == now.get(&t.id) {
                continue;
            }
            let before = Before {
                duration: t.duration,
                unit: t.duration_unit,
                constraint: t.constraint,
                leveling_delay: t.leveling_delay,
                leveling_elapsed: t.leveling_elapsed,
                splits: t.splits.clone(),
                assignments: crew.unwrap_or_default(),
                estimates: t.chain,
                given: n.chain,
            };
            plan.before.insert(t.id, before);
        }
        self.chain = Some(Box::new(Chain { settings, plan: Some(plan) }));
        Ok(())
    }

    /// Gives tasks their focused durations and levels them. How much of each safe duration went, and the dates.
    pub(crate) fn focus(&mut self, settings: &ChainSettings) -> Result<(HashMap<TaskId, i64>, Schedule), ModelError> {
        settings.check()?;
        if self.finish.is_some() {
            return Err(ModelError::Invalid("the critical chain needs a project scheduled from its start date".into()));
        }
        let mut safety: HashMap<TaskId, i64> = HashMap::new();
        let outline = Outline::of(self);
        let leaves: Vec<TaskId> = self.tasks.iter().enumerate().filter(|(i, _)| !outline.is_summary(*i)).map(|(_, t)| t.id).collect();
        for id in leaves {
            let Some((focused, safe)) = self.estimates_of(id, settings.focus) else { continue };
            let unit = self.task(id)?.duration_unit;
            self.set_focused(id, focused, unit)?;
            self.task_mut(id)?.chain = Estimates { focused: Some(focused), safe: Some(safe), buffer: None };
            safety.insert(id, safe - focused);
        }
        // Each levelling order in turn, for the one that finishes first.
        let mut best: Option<(Moment, Project, Schedule)> = None;
        for order in LevelOrder::ALL {
            let mut trial = self.clone();
            let report = trial.level_with(&LevelOptions {
                basis: LevelBasis::Minute,
                order,
                whole_tasks: true,
                no_splits: true,
                ..LevelOptions::default()
            })?;
            let s = schedule(&trial)?;
            let end = s.tasks.values().filter(|d| !d.inactive).map(|d| d.finish_at).max();
            if let Some(end) = end.filter(|end| best.as_ref().is_none_or(|(b, ..)| end < b)) {
                best = Some((end, trial, s));
            }
            // Nothing to order, or a plan no order settles.
            if report.stopped || (report.delayed.is_empty() && report.split.is_empty()) {
                break;
            }
        }
        let Some((_, levelled, s)) = best else { return Err(ModelError::Invalid("the plan has no tasks to make a chain of".into())) };
        *self = levelled;
        Ok((safety, s))
    }

    fn chained(&mut self, settings: &ChainSettings) -> Result<ChainPlan, ModelError> {
        let (safety, s) = self.focus(settings)?;
        if safety.values().all(|s| *s == 0) {
            return Err(ModelError::Invalid(
                "there is no safety to pool: type tasks a Safe duration longer than their Focused one, or use a smaller share for those without"
                    .into(),
            ));
        }
        let net = Net::of(self, &s);
        let rows = 0..self.tasks.len();
        let ends = |r: &usize| net.span(*r).map(|(_, to)| (to, self.tasks.get(*r).is_some_and(|t| t.duration == 0), *r));
        let last = rows.clone().filter(|r| net.counts(*r)).filter_map(|r| ends(&r)).max();
        let Some((_, _, last)) = last else { return Err(ModelError::Invalid("the plan has no tasks to make a chain of".into())) };
        let steps = net.chain(last, &HashSet::new());
        let on: HashSet<usize> = steps.iter().map(|(r, _)| *r).collect();
        // A summary with part of the critical chain in it is on it too.
        let through: HashSet<usize> = on.iter().flat_map(|r| net.over(*r)).collect();
        let ids = |rows: &[usize]| rows.iter().filter_map(|r| net.id(*r)).collect::<Vec<_>>();
        let critical: Vec<TaskId> = ids(&steps.iter().map(|(r, _)| *r).collect::<Vec<_>>());
        let ties: Vec<(TaskId, TaskId)> =
            steps.windows(2).filter_map(|w| if let [(a, _), (b, true)] = w { net.id(*b).zip(net.id(*a)) } else { None }).collect();

        // Where other chains join the critical one: the task joined, the link, and the chain.
        let mut joins: Vec<(TaskId, Link, Vec<TaskId>)> = Vec::new();
        let mut unprotected = Vec::new();
        for r in rows.clone().filter(|r| through.contains(r)) {
            let Some(t) = self.tasks.get(r) else { continue };
            for l in t.preds.iter() {
                let Some(pred) = net.rows.get(&l.pred).copied().filter(|x| !through.contains(x)) else { continue };
                let Some(leaf) = net.leaf(pred, l.kind) else { continue };
                if l.kind != LinkKind::FS || joins.len() >= MAX_BUFFERS {
                    unprotected.push(l.pred);
                    continue;
                }
                joins.push((t.id, *l, ids(&net.chain(leaf, &on).iter().map(|(r, _)| *r).collect::<Vec<_>>())));
            }
        }
        let followed: HashSet<TaskId> = self.tasks.iter().flat_map(|t| t.preds.iter().map(|l| l.pred)).collect();
        let leads = |r: usize| net.over(r).filter_map(|x| net.id(x)).any(|id| followed.contains(&id));
        let loose = ids(&rows.filter(|r| net.counts(*r) && !on.contains(r) && !leads(*r)).collect::<Vec<_>>());
        let ends_in_milestone = self.tasks.get(last).is_some_and(|t| t.duration == 0) && critical.len() > 1;

        // The stretches of the critical chain, and what the buffer after each goes before.
        let mut stretches: Vec<(Vec<TaskId>, Option<TaskId>, BufferKind)> = Vec::new();
        let mut stretch: Vec<TaskId> = Vec::new();
        for (i, id) in critical.iter().enumerate() {
            let final_one = i + 1 == critical.len();
            let marks = self.task(*id).is_ok_and(|t| t.duration == 0) && settings.milestones.contains(id);
            if final_one && ends_in_milestone {
                stretches.push((std::mem::take(&mut stretch), Some(*id), BufferKind::Project));
            } else if marks && !stretch.is_empty() && !final_one {
                stretches.push((std::mem::take(&mut stretch), Some(*id), BufferKind::Milestone));
                stretch.push(*id);
            } else {
                stretch.push(*id);
            }
        }
        if !stretch.is_empty() {
            stretches.push((stretch, None, BufferKind::Project));
        }
        let mut tied: Vec<(TaskId, TaskId)> = Vec::new();
        for (task, pred) in ties {
            let mut preds = self.task(task)?.preds.to_vec();
            if preds.iter().any(|l| l.pred == pred) {
                continue;
            }
            preds.push(fs(pred));
            // One that would close a loop through a summary is left out: levelling holds the task there.
            if self.set_preds(task, preds).is_ok() {
                self.task_mut(task)?.leveling_delay = 0;
                tied.push((task, pred));
            }
        }

        let planned = schedule(self)?;
        let safeties = |chain: &[TaskId]| chain.iter().map(|id| safety.get(id).copied().unwrap_or(0)).filter(|s| *s > 0).collect::<Vec<_>>();
        let mut plan = ChainPlan {
            buffers: Vec::new(),
            focused: Moment { date: planned.finish, minute: 0 },
            committed: Moment { date: planned.finish, minute: 0 },
            loose,
            unprotected,
            waits: false,
            before: BTreeMap::new(),
            tied,
            cut: Vec::new(),
        };
        let simulated = match settings.sizing {
            Sizing::MonteCarlo => {
                let mut sim = Simulation::of(self.clone(), settings)?;
                sim.run(settings.runs);
                let end = sim.finish_at(settings.target);
                let whole = self.span_of(&critical, &planned).map(|(_, to)| to);
                end.zip(whole).map(|(end, whole)| settings.fit(self.working_between(whole, end), self))
            }
            _ => None,
        };
        let links: HashMap<TaskId, crate::Shared<Link>> = self.tasks.iter().map(|t| (t.id, t.preds.clone())).collect();
        let place = |t: TaskId, l: &Link| links.get(&t).and_then(|all| all.iter().position(|x| x == l)).unwrap_or(0);
        // What the chains that join a buffer's milestone go before instead.
        let mut gates: HashMap<TaskId, TaskId> = HashMap::new();
        for (chain, before, kind) in stretches {
            let length = self.span_of(&chain, &planned).map_or(0, |(a, b)| self.working_between(a, b));
            let size = match simulated.filter(|_| kind == BufferKind::Project) {
                Some(n) => n,
                None => settings.size(&safeties(&chain), length, self),
            };
            // A simulation may find the project needs none; it is there for the chain to be followed.
            if size <= 0 && kind != BufferKind::Project {
                continue;
            }
            let name = match before.filter(|_| kind == BufferKind::Milestone) {
                Some(m) => format!("Milestone buffer: {}", self.task(m)?.name),
                None => "Project buffer".to_owned(),
            };
            let Some(end) = chain.last().copied() else { continue };
            let id = self.add_buffer(before, &name, size, kind)?;
            let mut preds = vec![fs(end)];
            if let Some(m) = before {
                gates.insert(m, id);
                // What led to the milestone from the critical chain now leads to the buffer.
                let (moved, mut kept): (Vec<Link>, Vec<Link>) =
                    self.task(m)?.preds.iter().copied().partition(|l| l.kind == LinkKind::FS && !joins.iter().any(|(t, j, _)| *t == m && j == l));
                preds.extend(moved.iter().filter(|l| l.pred != end).copied());
                if let Some(l) = moved.iter().find(|l| l.pred == end) {
                    preds.splice(..1, [*l]);
                }
                let tied = &plan.tied;
                plan.cut.extend(moved.into_iter().filter(|l| !tied.contains(&(m, l.pred))).map(|l| (m, place(m, &l), l)));
                kept.push(fs(id));
                self.task_mut(m)?.preds = kept.into();
            }
            self.task_mut(id)?.preds = preds.into();
            plan.buffers.push(self.buffer(id, kind, chain, size, settings.sizing, &planned));
        }
        let mut feeding: Vec<Vec<TaskId>> = Vec::new();
        for (task, link, chain) in joins {
            let length = self.span_of(&chain, &planned).map_or(0, |(a, b)| self.working_between(a, b));
            let gate = gates.get(&task).copied();
            let size = settings.size(&safeties(&chain), length, self);
            let from = if size > 0 {
                let name = format!("Feeding buffer: {}", self.task(link.pred)?.name);
                let id = self.add_buffer(Some(gate.unwrap_or(task)), &name, size, BufferKind::Feeding)?;
                // Any lag comes before the buffer, where a percent is still of the task's duration.
                self.task_mut(id)?.preds = vec![link].into();
                plan.buffers.push(self.buffer(id, BufferKind::Feeding, chain.clone(), size, settings.sizing, &planned));
                feeding.push(chain);
                fs(id)
            } else if gate.is_some() {
                link
            } else {
                continue;
            };
            let t = self.task_mut(task)?;
            t.preds.retain(|l| *l != link);
            plan.cut.push((task, place(task, &link), link));
            self.task_mut(gate.unwrap_or(task))?.preds.push(from);
        }
        schedule::order(self)?;
        let whole = |s: &Schedule| critical.last().and_then(|id| s.tasks.get(id)).map(|d| d.finish_at);
        let chain_end = critical.iter().rev().find(|id| !gates.contains_key(id)).copied();
        let ends_at = |s: &Schedule| chain_end.and_then(|id| s.tasks.get(&id)).map(|d| d.finish_at);
        let mut now = schedule(self)?;
        plan.waits = ends_at(&now) > ends_at(&planned);
        self.start_later(&feeding, &critical, &mut now)?;
        self.keep_order(&mut plan.tied, &mut now);
        // Chains are where they were planned once everything is in place.
        for b in &mut plan.buffers {
            if let Some((from, to)) = self.span_of(&b.chain, &now) {
                (b.start, b.end) = (from, to);
            }
        }
        let after = plan.buffers.iter().find(|b| b.kind == BufferKind::Project).and_then(|b| now.tasks.get(&b.task)).map(|d| d.finish_at);
        plan.focused = ends_at(&now).unwrap_or(plan.focused);
        plan.committed = after.or(whole(&now)).unwrap_or(plan.committed);
        Ok(plan)
    }

    /// The links that keep each resource within its units however long its tasks take, as `s` has them
    /// in order: each task after those whose units it takes over.
    /// lean: a resource whose units change counts as the most it has as any of its tasks start.
    pub(crate) fn resource_waits(&self, s: &Schedule) -> Vec<(TaskId, TaskId)> {
        let mut crews: HashMap<ResourceId, Vec<(Moment, Moment, TaskId, i64)>> = HashMap::new();
        for a in &self.assignments {
            let Units::Work(units @ 1..) = a.units else { continue };
            if let Some(d) = s.tasks.get(&a.task).filter(|d| !d.inactive && d.start_at < d.finish_at) {
                crews.entry(a.resource).or_default().push((d.start_at, d.finish_at, a.task, i64::from(units)));
            }
        }
        let mut waits = Vec::new();
        for (id, mut crew) in crews {
            let Ok(r) = self.resource(id) else { continue };
            crew.sort_unstable();
            let most = crew.iter().map(|(at, ..)| r.units_on(at.date)).max().unwrap_or(0);
            // Units, each with the task that had them last and when that finishes.
            let mut free: Vec<(Option<(Moment, TaskId)>, i64)> = vec![(None, i64::from(most))];
            for (from, to, task, units) in crew {
                let mut wanted = units;
                // Those left idle the shortest first.
                free.sort_unstable_by(|a, b| b.cmp(a));
                for (last, has) in &mut free {
                    if wanted == 0 || last.is_some_and(|(done, _)| done > from) {
                        continue;
                    }
                    let taken = wanted.min(*has);
                    (*has, wanted) = (*has - taken, wanted - taken);
                    waits.extend(last.filter(|_| taken > 0).map(|(_, before)| (task, before)));
                }
                free.retain(|(_, has)| *has > 0);
                free.push((Some((to, task)), units - wanted));
            }
        }
        waits.sort_unstable();
        waits.dedup();
        waits
    }

    /// Links in place of levelling's delays, so that tasks sharing a resource still wait for one
    /// another when one takes longer. Every date stays as it is: a task the links would move keeps
    /// its delay instead, such as one waiting for work in another plan.
    fn keep_order(&mut self, tied: &mut Vec<(TaskId, TaskId)>, now: &mut Schedule) {
        let mut waits: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
        for (task, before) in self.resource_waits(now) {
            waits.entry(task).or_default().push(before);
        }
        // One link between two tasks: where theirs is of another kind, the delay stays.
        waits.retain(|id, before| {
            let Ok(t) = self.task(*id) else { return false };
            let ordered = |l: &Link| l.kind == LinkKind::FS && l.lag >= 0;
            t.actual_start.is_none() && t.preds.iter().filter(|l| before.contains(&l.pred)).all(ordered)
        });
        for _ in 0..MAX_TRIES / 10 {
            let mut trial = self.clone();
            let mut added = Vec::new();
            for t in &mut trial.tasks {
                let Some(before) = waits.get(&t.id) else { continue };
                t.leveling_delay = 0;
                for pred in before.iter().filter(|b| self.task(t.id).is_ok_and(|t| t.preds.iter().all(|l| l.pred != **b))) {
                    t.preds.push(fs(*pred));
                    added.push((t.id, *pred));
                }
            }
            let Ok(s) = schedule(&trial) else { return };
            let span = |s: &Schedule, id: TaskId| s.tasks.get(&id).map(|d| (d.start_at, d.finish_at));
            let moved: HashSet<TaskId> = trial.tasks.iter().map(|t| t.id).filter(|id| span(&s, *id) != span(now, *id)).collect();
            if moved.is_empty() {
                (*self, *now) = (trial, s);
                tied.extend(added);
                return;
            }
            // Those that moved first, rather than those they moved.
            let first = |t: &&crate::Task| moved.contains(&t.id) && !t.preds.iter().any(|l| moved.contains(&l.pred));
            let n = waits.len();
            trial.tasks.iter().filter(first).for_each(|t| {
                waits.remove(&t.id);
            });
            if waits.len() == n {
                return;
            }
        }
    }

    /// When the first of these starts and the last finishes.
    fn span_of(&self, chain: &[TaskId], s: &Schedule) -> Option<(Moment, Moment)> {
        let each = || chain.iter().filter_map(|id| s.tasks.get(id));
        each().map(|d| d.start_at).min().zip(each().map(|d| d.finish_at).max())
    }

    /// Working minutes on the project calendar from `a` to `b`; negative when `b` is first.
    fn working_between(&self, a: Moment, b: Moment) -> i64 {
        let at = |m| count_to(&self.calendar, self.start, m);
        at(b).saturating_sub(at(a))
    }

    fn buffer(&self, task: TaskId, kind: BufferKind, chain: Vec<TaskId>, size: i64, sizing: Sizing, s: &Schedule) -> Buffer {
        let start = Moment { date: self.start, minute: 0 };
        let (start, end) = self.span_of(&chain, s).unwrap_or((start, start));
        Buffer { task, kind, chain, start, end, size, sizing, readings: Vec::new() }
    }

    /// A buffer above `before` at its level, or at the end at the top one.
    fn add_buffer(&mut self, before: Option<TaskId>, name: &str, size: i64, kind: BufferKind) -> Result<TaskId, ModelError> {
        let row = match before {
            Some(id) => self.tasks.iter().position(|t| t.id == id).ok_or(ModelError::NoTask(id))?,
            None => self.tasks.len(),
        };
        let level = self.tasks.get(row).map_or(1, |t| t.outline_level);
        let mut t = self.new_task(name.chars().take(200).collect(), size, level)?;
        (t.manual, t.estimated, t.effort_driven, t.milestone) = (None, false, false, Some(false));
        (t.task_type, t.duration_unit) = (TaskType::FixedDuration, DurationUnit::Days);
        t.constraint = if kind == BufferKind::Feeding { Constraint::AsLateAsPossible } else { Constraint::Asap };
        t.chain.buffer = Some(kind);
        let id = t.id;
        self.tasks.insert(row, t);
        Ok(id)
    }

    /// Feeding chains as late as their buffers let them, each only where it moves nothing on the
    /// critical chain and gives no resource two things to do at once.
    fn start_later(&mut self, chains: &[Vec<TaskId>], critical: &[TaskId], now: &mut Schedule) -> Result<(), ModelError> {
        let held = |s: &Schedule| critical.iter().map(|id| s.tasks.get(id).map(|d| (d.start_at, d.finish_at))).collect::<Vec<_>>();
        let want = held(now);
        let mut tries = 0;
        for chain in chains {
            let mut attempts: Vec<Vec<TaskId>> = vec![chain.clone()];
            attempts.extend(chain.iter().rev().map(|id| vec![*id]));
            for (i, ids) in attempts.into_iter().enumerate() {
                if tries >= MAX_TRIES {
                    return Ok(());
                }
                let free = |t: &crate::Task| t.constraint == Constraint::Asap && t.actual_start.is_none() && t.manual.is_none() && !t.is_external();
                let was: Vec<(TaskId, i64)> =
                    ids.iter().filter_map(|id| self.task(*id).ok()).filter(|t| free(t)).map(|t| (t.id, t.leveling_delay)).collect();
                if was.is_empty() || (i > 0 && chain.len() == 1) {
                    continue;
                }
                for (id, _) in &was {
                    let t = self.task_mut(*id)?;
                    (t.constraint, t.leveling_delay) = (Constraint::AsLateAsPossible, 0);
                }
                tries += 1;
                let trial = schedule(self)?;
                if held(&trial) == want && trial.finish <= now.finish && !self.clashes(chain, &trial) {
                    *now = trial;
                    if i == 0 {
                        break;
                    }
                    continue;
                }
                for (id, delay) in was {
                    let t = self.task_mut(id)?;
                    (t.constraint, t.leveling_delay) = (Constraint::Asap, delay);
                }
            }
        }
        Ok(())
    }

    /// Whether one of these gives a resource more than it has room for at once.
    /// lean: a resource other plans use counts as full, and Max Units are those of the task's first day.
    fn clashes(&self, ids: &[TaskId], s: &Schedule) -> bool {
        let units = |a: &Assignment| if let Units::Work(u) = a.units { i64::from(u) } else { 0 };
        let mine: Vec<&Assignment> = self.assignments.iter().filter(|a| units(a) > 0 && ids.contains(&a.task)).collect();
        let used: HashSet<ResourceId> = mine.iter().map(|a| a.resource).collect();
        let mut by: HashMap<ResourceId, Vec<(Moment, Moment, i64)>> = HashMap::new();
        for a in self.assignments.iter().filter(|a| units(a) > 0 && used.contains(&a.resource)) {
            if let Some(d) = s.tasks.get(&a.task).filter(|d| !d.inactive && d.start_at < d.finish_at) {
                by.entry(a.resource).or_default().push((d.start_at, d.finish_at, units(a)));
            }
        }
        mine.iter().any(|a| {
            let Some(d) = s.tasks.get(&a.task) else { return false };
            let Ok(r) = self.resource(a.resource) else { return false };
            if self.other_plans.iter().any(|o| o.work.contains_key(&a.resource)) {
                return true;
            }
            let near: Vec<_> = by.get(&a.resource).into_iter().flatten().filter(|(from, to, _)| *from < d.finish_at && d.start_at < *to).collect();
            // The most at once is where one of them begins.
            near.iter().any(|(at, _, _)| {
                let at = (*at).max(d.start_at);
                near.iter().filter(|(from, to, _)| *from <= at && at < *to).map(|(_, _, u)| *u).sum::<i64>() > i64::from(r.units_on(at.date))
            })
        })
    }

    /// Turns the critical chain off: the buffers go, and what it changed is as it was. A task
    /// started since keeps its duration.
    pub fn stop_chain(&mut self) -> Result<(), ModelError> {
        let Some(plan) = self.chain.as_mut().and_then(|c| c.plan.take()) else { return Ok(()) };
        let mut gone: HashSet<TaskId> = plan.buffers.iter().map(|b| b.task).collect();
        let held: HashSet<(TaskId, Date)> = plan.buffers.iter().flat_map(|b| b.chain.iter().map(|id| (*id, b.start.date))).collect();
        gone.extend(self.tasks.iter().filter(|t| t.chain.buffer.is_some()).map(|t| t.id));
        self.tasks.retain(|t| !gone.contains(&t.id));
        self.assignments.retain(|a| !gone.contains(&a.task));
        let tied: HashSet<(TaskId, TaskId)> = plan.tied.into_iter().collect();
        let here: HashSet<TaskId> = self.tasks.iter().map(|t| t.id).collect();
        let mut cut: HashMap<TaskId, Vec<(usize, Link)>> = HashMap::new();
        for (task, at, link) in plan.cut.into_iter().filter(|(_, _, l)| here.contains(&l.pred)) {
            cut.entry(task).or_default().push((at, link));
        }
        cut.values_mut().for_each(|c| c.sort_by_key(|(at, _)| *at));
        for t in &mut self.tasks {
            let (id, back) = (t.id, cut.remove(&t.id).unwrap_or_default());
            if t.preds.iter().any(|l| gone.contains(&l.pred) || tied.contains(&(id, l.pred))) || !back.is_empty() {
                t.preds.retain(|l| !gone.contains(&l.pred) && !tied.contains(&(id, l.pred)));
                // One typed since stands for one that was cut; the others go back.
                let mut since = t.preds.to_vec();
                let mut back = back;
                // The very same link first, then one with another lag.
                back.retain(|(_, l)| since.iter().position(|x| x == l).map(|i| since.swap_remove(i)).is_none());
                for (at, l) in back {
                    if let Some(i) = since.iter().position(|x| (x.pred, x.kind) == (l.pred, l.kind)) {
                        since.swap_remove(i);
                    } else {
                        let at = at.min(t.preds.len());
                        t.preds.insert(at, l);
                    }
                }
            }
        }
        self.normalize_outline();
        for (id, b) in plan.before {
            let Ok(t) = self.task(id) else { continue };
            if t.actual_start.is_none() && !self.is_summary(id) {
                // What levelling delayed them since can be more than the duration that goes back.
                for a in self.assignments.iter_mut().filter(|a| a.task == id) {
                    a.leveling_delay = 0;
                    if b.assignments.iter().any(|w| w.resource == a.resource && w.units == a.units) {
                        a.delay = 0;
                    }
                }
                self.set_focused(id, b.duration, b.unit)?;
                for a in self.assignments.iter_mut().filter(|a| a.task == id) {
                    if let Some(was) = b.assignments.iter().find(|w| w.resource == a.resource && w.units == a.units) {
                        // Its baselines, notes and costs since are its own.
                        (a.work, a.duration, a.leveling_delay, a.overtime) = (was.work, was.duration, was.leveling_delay, was.overtime);
                        (a.contour, a.shape, a.delay) = (was.contour, was.shape.clone(), was.delay);
                    }
                }
                self.task_mut(id)?.splits = b.splits;
            }
            let t = self.task_mut(id)?;
            (t.leveling_delay, t.leveling_elapsed) = (b.leveling_delay, b.leveling_elapsed);
            let put_back = match t.constraint {
                Constraint::AsLateAsPossible => true,
                // Its own had no time: one with a time was typed since.
                Constraint::StartNoEarlierThan(day) => day.minute.is_none() && held.contains(&(id, day.date)),
                _ => false,
            };
            if put_back {
                t.constraint = b.constraint;
            }
            // Estimates typed since stay.
            if t.chain == b.given {
                t.chain = b.estimates;
            }
        }
        // Links typed since can close a loop with those put back.
        schedule::order(self)?;
        Ok(())
    }

    /// The critical chain on again from the buffers another program's file has kept, with each one's
    /// size and when its chain was planned to start and end. Without a project buffer, or where the
    /// plan can't be scheduled, buffers become tasks like any other.
    pub fn recover_chain(&mut self, planned: &[(TaskId, i64, Moment, Moment)]) {
        let plan = self.recovered(planned);
        match plan {
            Some(plan) => self.chain = Some(Box::new(Chain { settings: ChainSettings::default(), plan: Some(plan) })),
            None => self.tasks.iter_mut().for_each(|t| t.chain.buffer = None),
        }
    }

    fn recovered(&self, planned: &[(TaskId, i64, Moment, Moment)]) -> Option<ChainPlan> {
        let good = |size: i64, a: Moment, b: Moment| crate::check_minutes(size).is_ok() && a.minute <= MINUTES_IN_DAY && b.minute <= MINUTES_IN_DAY;
        let marked: HashMap<TaskId, BufferKind> = self.tasks.iter().filter_map(|t| t.chain.buffer.map(|k| (t.id, k))).collect();
        if marked.len() > MAX_BUFFERS || !marked.values().any(|k| *k == BufferKind::Project) {
            return None;
        }
        let s = schedule(self).ok()?;
        let net = Net::of(self, &s);
        let is = |row: usize, kind| net.id(row).and_then(|id| marked.get(&id)).is_some_and(|k| *k == kind);
        // Back from the project buffer, through the milestones' buffers.
        let end = (0..self.tasks.len()).find(|r| is(*r, BufferKind::Project))?;
        let critical: Vec<usize> = net.chain(end, &HashSet::new()).into_iter().map(|(r, _)| r).collect();
        let on: HashSet<usize> = critical.iter().copied().collect();
        let mut plan = ChainPlan {
            buffers: Vec::new(),
            focused: s.tasks.get(&net.id(end)?)?.start_at,
            committed: s.tasks.get(&net.id(end)?)?.finish_at,
            loose: Vec::new(),
            unprotected: Vec::new(),
            waits: false,
            before: BTreeMap::new(),
            tied: Vec::new(),
            cut: Vec::new(),
        };
        for t in self.tasks.iter().filter(|t| marked.contains_key(&t.id)) {
            let kind = marked.get(&t.id).copied()?;
            let row = net.rows.get(&t.id).copied()?;
            let mut chain: Vec<TaskId> = match critical.iter().position(|r| *r == row) {
                Some(at) => {
                    let before = critical.get(..at)?;
                    let from = before.iter().rposition(|r| net.id(*r).is_some_and(|id| marked.contains_key(&id))).map_or(0, |i| i + 1);
                    before.get(from..)?.iter().filter_map(|r| net.id(*r)).collect()
                }
                None => net.chain(row, &on).iter().filter_map(|(r, _)| net.id(*r)).collect(),
            };
            chain.retain(|id| !marked.contains_key(id));
            let (from, to) = self.span_of(&chain, &s)?;
            let (size, start, end) =
                planned.iter().find(|(id, n, a, b)| *id == t.id && good(*n, *a, *b)).map_or((t.duration, from, to), |x| (x.1, x.2, x.3));
            plan.buffers.push(Buffer { task: t.id, kind, chain, start, end, size, sizing: Sizing::default(), readings: Vec::new() });
        }
        plan.buffers.sort_by_key(|b| b.task);
        if let Some(b) = plan.buffers.iter().find(|b| b.kind == BufferKind::Project) {
            plan.focused = b.end;
        }
        // The links the buffers stand in.
        let into = |id: TaskId| self.task(id).ok().map(|t| t.preds.iter().copied().collect::<Vec<Link>>()).unwrap_or_default();
        for t in self.tasks.iter().filter(|t| !marked.contains_key(&t.id)) {
            let (mut todo, mut seen) = (t.preds.iter().filter(|l| marked.contains_key(&l.pred)).copied().collect::<Vec<_>>(), HashSet::new());
            todo.reverse();
            while let Some(l) = todo.pop().filter(|l| seen.insert(l.pred)) {
                for x in into(l.pred).into_iter().rev() {
                    if marked.contains_key(&x.pred) {
                        todo.push(x);
                    } else {
                        plan.cut.push((t.id, plan.cut.len(), Link { lag: x.lag.saturating_add(l.lag).clamp(-MAX_MINUTES, MAX_MINUTES), ..x }));
                    }
                }
            }
        }
        for t in &self.tasks {
            let Some(safe) = t.chain.safe.filter(|_| t.chain.buffer.is_none() && t.actual_start.is_none()) else { continue };
            let before = Before {
                duration: safe,
                unit: t.duration_unit,
                constraint: Constraint::Asap,
                leveling_delay: t.leveling_delay,
                leveling_elapsed: t.leveling_elapsed,
                splits: t.splits.clone(),
                assignments: Vec::new(),
                estimates: t.chain,
                given: t.chain,
            };
            plan.before.insert(t.id, before);
        }
        Some(plan)
    }

    /// Shrinks each buffer by what its chain has slipped. Whether one changed: the plan is then
    /// scheduled again.
    pub fn settle_buffers(&mut self, s: &Schedule) -> bool {
        let Some(mut chain) = self.chain.take() else { return false };
        let mut changed = false;
        if let Some(plan) = &mut chain.plan {
            let rows: HashMap<TaskId, usize> = self.tasks.iter().enumerate().map(|(i, t)| (t.id, i)).collect();
            plan.buffers.retain(|b| rows.contains_key(&b.task));
            for b in &plan.buffers {
                // Left as late as it can go, a late chain would only be put off by what its buffer loses:
                // from here on it starts as soon as it can, though not before it was planned to.
                if b.kind == BufferKind::Feeding && self.slip(b, s) > 0 {
                    let mut freed = false;
                    for t in b.chain.iter().filter_map(|id| rows.get(id)) {
                        let Some(t) = self.tasks.get_mut(*t) else { continue };
                        if t.constraint == Constraint::AsLateAsPossible && t.actual_start.is_none() {
                            t.constraint = Constraint::StartNoEarlierThan(b.start.date.into());
                            freed = true;
                        }
                    }
                    if freed {
                        changed = true;
                        continue;
                    }
                }
                let left = b.size.saturating_sub(self.slip(b, s)).clamp(0, b.size);
                let Some(t) = rows.get(&b.task).and_then(|r| self.tasks.get_mut(*r)) else { continue };
                if t.duration != left && t.actual_start.is_none() {
                    t.duration = left;
                    changed = true;
                }
            }
        }
        self.chain = Some(chain);
        changed
    }

    /// Working minutes the chain now ends after its plan.
    fn slip(&self, b: &Buffer, s: &Schedule) -> i64 {
        self.span_of(&b.chain, s).map_or(0, |(_, to)| self.working_between(b.end, to)).max(0)
    }

    /// How a buffer stands: the chain done and the buffer used, up to the status date.
    pub fn buffer_status(&self, b: &Buffer, s: &Schedule, on: Option<Date>) -> BufferStatus {
        self.status_among(b, s, on, &self.tasks.iter().map(|t| (t.id, t)).collect())
    }

    /// How every buffer stands on the status date.
    pub fn buffer_statuses(&self, s: &Schedule) -> BTreeMap<TaskId, BufferStatus> {
        let Some(plan) = self.chain_plan() else { return BTreeMap::new() };
        let tasks = self.tasks.iter().map(|t| (t.id, t)).collect();
        plan.buffers.iter().map(|b| (b.task, self.status_among(b, s, self.status_date, &tasks))).collect()
    }

    fn status_among(&self, b: &Buffer, s: &Schedule, on: Option<Date>, tasks: &HashMap<TaskId, &crate::Task>) -> BufferStatus {
        let Some(chain) = &self.chain else { return BufferStatus { minutes: 0, complete: 0, used: 0, zone: Zone::Green } };
        let (mut done, mut all) = (0i128, 0i128);
        for t in b.chain.iter().filter_map(|id| tasks.get(id)) {
            let planned = i128::from(t.chain.focused.unwrap_or(t.duration));
            all += planned;
            done += match t.actual_finish {
                Some(_) => planned,
                None => planned * i128::from(t.actual_duration.min(t.duration)) / i128::from(t.duration.max(1)),
            };
        }
        let mut minutes = self.slip(b, s);
        // Work that should have been done by the status date and wasn't comes after it.
        if let Some(day) = on.filter(|_| done < all) {
            let length = i128::from(self.working_between(b.start, b.end));
            let gone = i128::from(self.working_between(b.start, Moment { date: day, minute: MINUTES_IN_DAY }));
            let late = gone - length * done / all.max(1);
            minutes = minutes.max(i64::try_from(late).unwrap_or(0));
        }
        let percent = |n: i128, of: i128| i64::try_from((n * 100 + of / 2) / of.max(1)).unwrap_or(0);
        let complete = if all == 0 || done >= all { 100 } else { percent(done, all).min(99) };
        let used = percent(i128::from(minutes), i128::from(b.size.max(1)));
        BufferStatus { minutes, complete, used, zone: chain.settings.zone(complete, used) }
    }

    /// Keeps how each buffer stands on the status date, one reading a date: for the moment it moves on.
    pub fn keep_readings(&mut self) -> Result<(), ModelError> {
        let Some(day) = self.status_date.filter(|_| self.chain_plan().is_some()) else { return Ok(()) };
        let s = schedule(self)?;
        let Some(plan) = self.chain_plan() else { return Ok(()) };
        let now = self.buffer_statuses(&s);
        let each = plan.buffers.iter().filter_map(|b| now.get(&b.task));
        let new: Vec<Reading> = each.map(|now| Reading { date: day, complete: now.complete, used: now.used }).collect();
        if let Some(plan) = self.chain.as_mut().and_then(|c| c.plan.as_mut()) {
            for (b, r) in plan.buffers.iter_mut().zip(new) {
                b.readings.retain(|x| x.date != day);
                b.readings.push(r);
                b.readings.sort_by_key(|r| r.date);
                let extra = b.readings.len().saturating_sub(MAX_READINGS);
                b.readings.drain(..extra);
            }
        }
        Ok(())
    }

    /// Refuses, in a loaded file, what the critical chain could not have made.
    pub fn check_chain(&self) -> Result<(), ModelError> {
        for t in &self.tasks {
            t.chain.check()?;
        }
        let Some(chain) = &self.chain else { return Ok(()) };
        chain.settings.check()?;
        let Some(plan) = &chain.plan else { return Ok(()) };
        let lists = [plan.buffers.len(), plan.loose.len(), plan.before.len()];
        let far = |m: &Moment| m.minute > MINUTES_IN_DAY;
        let bad = |b: &Buffer| {
            crate::check_minutes(b.size).is_err()
                || far(&b.start)
                || far(&b.end)
                || b.chain.len() > MAX_TASKS
                || b.readings.len() > MAX_READINGS
                || b.readings.iter().any(|r| !(0..=100).contains(&r.complete) || r.used < 0)
        };
        if lists.iter().any(|n| *n > MAX_TASKS) || plan.buffers.len() > MAX_BUFFERS * 2 || plan.buffers.iter().any(bad) {
            return Err(ModelError::Invalid("the critical chain's buffers are out of range".into()));
        }
        if plan.tied.len() > crate::MAX_ASSIGNMENTS * 2
            || plan.cut.len() > crate::MAX_ASSIGNMENTS
            || plan.cut.iter().any(|(_, _, l)| crate::check_minutes(l.lag.saturating_abs()).is_err())
        {
            return Err(ModelError::Invalid("the critical chain's links are out of range".into()));
        }
        for b in plan.before.values() {
            crate::check_minutes(b.duration)?;
            crate::check_minutes(b.leveling_delay)?;
            b.estimates.check()?;
        }
        Ok(())
    }

    /// What the critical chain is and how its buffers stand, for the status bar, the command line and assistants.
    pub fn chain_text(&self, s: &Schedule) -> String {
        let Some(plan) = self.chain_plan() else { return "The critical chain is off.".to_owned() };
        let name = |id: &TaskId| self.task(*id).map_or("?", |t| t.name.as_str()).to_owned();
        let names = |ids: &[TaskId]| {
            let more = ids.len().saturating_sub(5);
            let list = ids.iter().take(5).map(name).collect::<Vec<_>>().join(", ");
            if more > 0 { format!("{list} and {more} more") } else { list }
        };
        let span = |n| crate::duration_text(n, DurationUnit::Days, &self.options);
        let statuses = self.buffer_statuses(s);
        let mut out = format!("Focused finish {}, committed finish {}.", plan.focused.date, plan.committed.date);
        for b in &plan.buffers {
            let Some(now) = statuses.get(&b.task) else { continue };
            out.push_str(&format!(
                "\n{}: {} ({}), {}% used, chain {}% done, {}. Chain: {}.",
                name(&b.task),
                span(b.size),
                b.sizing.name(),
                now.used,
                now.complete,
                now.zone.name(),
                b.chain.iter().map(name).take(50).collect::<Vec<_>>().join(", ")
            ));
        }
        if plan.waits {
            out.push_str("\nThe critical chain waits for a feeding buffer: a chain that joins it can't start any earlier.");
        }
        if !plan.loose.is_empty() {
            out.push_str(&format!("\nNothing follows these, so no buffer protects them: {}.", names(&plan.loose)));
        }
        if !plan.unprotected.is_empty() {
            out.push_str(&format!("\nThese join the critical chain with no buffer between: {}.", names(&plan.unprotected)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 480;

    fn days(n: i64) -> Option<Option<i64>> {
        Some(Some(n * DAY))
    }

    /// Design (5 days focused, 10 safe) leads to Build (4, 8) and Manual (6, 12); Test (3, 6) follows
    /// Build, and both it and Manual are Ann's. Finish is after Test and Manual. The critical path is
    /// Design, Build, Test (12 days); with one Ann, the critical chain is Design, Manual, Test (14).
    fn plan() -> (Project, [TaskId; 5]) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let mut add = |name: &str, safe: i64| p.add_task(name, safe * DAY).unwrap();
        let (design, build, manual, test, finish) = (add("Design", 10), add("Build", 8), add("Manual", 12), add("Test", 6), add("Finish", 0));
        for (id, f, s) in [(design, 5, 10), (build, 4, 8), (manual, 6, 12), (test, 3, 6)] {
            p.set_estimates(id, days(f), days(s)).unwrap();
        }
        for (id, preds) in [(build, vec![design]), (manual, vec![design]), (test, vec![build]), (finish, vec![test, manual])] {
            p.set_preds(id, preds.into_iter().map(fs).collect()).unwrap();
        }
        for (id, name) in [(design, "Cho"), (build, "Bob"), (manual, "Ann"), (test, "Ann")] {
            p.set_resource_names(id, name).unwrap();
        }
        (p, [design, build, manual, test, finish])
    }

    fn on(p: &mut Project, settings: ChainSettings) -> Schedule {
        p.start_chain(settings).unwrap();
        schedule(p).unwrap()
    }

    fn of(p: &Project, kind: BufferKind) -> Vec<Buffer> {
        p.chain_plan().unwrap().buffers.iter().filter(|b| b.kind == kind).cloned().collect()
    }

    #[test]
    fn the_chain_goes_through_the_resource_and_buffers_are_the_formulas_sizes() {
        let (before, [design, build, manual, test, finish]) = plan();
        let mut p = before.clone();
        let s = on(&mut p, ChainSettings::default());
        let whole = of(&p, BufferKind::Project);
        assert_eq!(whole[0].chain, [design, manual, test], "{}", p.chain_text(&s));
        // Half of 5 + 6 + 3 days; half of Build's 4.
        assert_eq!((whole.len(), whole[0].size), (1, 7 * DAY));
        let feeding = of(&p, BufferKind::Feeding);
        assert_eq!((feeding.len(), feeding[0].size, &feeding[0].chain), (1, 2 * DAY, &vec![build]));
        // 14 working days from Monday 5 January, then 7 more.
        let c = p.chain_plan().unwrap();
        assert_eq!((c.focused.date.to_string(), c.committed.date.to_string()), ("2026-01-22".into(), "2026-02-02".into()));
        assert_eq!(s.finish, c.committed.date);
        assert_eq!(s.tasks[&finish].finish_at, c.committed);
        assert!(!c.waits && c.loose.is_empty() && c.unprotected.is_empty());
        // Test follows Manual by a link now: a slip pushes it.
        assert!(p.task(test).unwrap().preds.iter().any(|l| l.pred == manual));
        assert_eq!(p.task(manual).unwrap().duration, 6 * DAY);

        // The square root of 25 + 36 + 9 days squared, in minutes; Build's own 4 days, which Test waits for.
        let s = on(&mut p, ChainSettings { sizing: Sizing::RootSquareError, ..Default::default() });
        assert_eq!(of(&p, BufferKind::Project)[0].size, 4016);
        assert_eq!(of(&p, BufferKind::Feeding)[0].size, 4 * DAY);
        assert!(p.chain_plan().unwrap().waits, "{}", p.chain_text(&s));
        on(&mut p, ChainSettings { sizing: Sizing::Percent, percent: 50, whole_days: true, minimum: 3 * DAY, ..Default::default() });
        assert_eq!((of(&p, BufferKind::Project)[0].size, of(&p, BufferKind::Feeding)[0].size), (7 * DAY, 3 * DAY));

        p.stop_chain().unwrap();
        let settings = p.chain.take().unwrap();
        assert!(settings.plan.is_none() && settings.settings.whole_days);
        p.next_id = before.next_id;
        assert_eq!(p, before);
    }

    #[test]
    fn a_task_without_estimates_uses_its_duration_and_the_share() {
        let (mut p, ids) = plan();
        for id in ids {
            p.set_estimates(id, Some(None), Some(None)).unwrap();
        }
        let before = p.clone();
        on(&mut p, ChainSettings { focus: 25, ..Default::default() });
        assert_eq!(p.task(ids[2]).unwrap().chain, Estimates { focused: Some(3 * DAY), safe: Some(12 * DAY), buffer: None });
        p.stop_chain().unwrap();
        assert_eq!(p.tasks, before.tasks);
        assert_eq!(p.assignments, before.assignments);
        // With no safety there is nothing to pool.
        assert!(p.clone().start_chain(ChainSettings { focus: 100, ..Default::default() }).is_err());
    }

    #[test]
    fn dangling_chains_and_other_links_are_named() {
        let (mut p, [_, build, manual, test, finish]) = plan();
        let notes = p.add_task("Notes", 2 * DAY).unwrap();
        p.set_preds(notes, vec![fs(build)]).unwrap();
        p.set_preds(finish, vec![fs(test)]).unwrap();
        let extra = p.add_task("Extra", DAY).unwrap();
        p.set_preds(test, vec![fs(build), Link { kind: LinkKind::SS, ..fs(extra) }]).unwrap();
        let s = on(&mut p, ChainSettings::default());
        let c = p.chain_plan().unwrap();
        assert_eq!((&c.loose, &c.unprotected), (&vec![notes], &vec![extra]), "{}", p.chain_text(&s));
        assert!(p.chain_text(&s).contains("Nothing follows these, so no buffer protects them: Notes."));
        assert!(of(&p, BufferKind::Project)[0].chain.contains(&manual));
    }

    /// A gate half way: the stretch before it has a buffer of its own, and the project's covers the rest.
    #[test]
    fn a_milestone_buffer_covers_the_stretch_before_it() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let mut add = |name: &str, d: i64| p.add_task(name, d * DAY).unwrap();
        let (a, gate, b) = (add("A", 4), add("Gate", 0), add("B", 8));
        p.set_preds(gate, vec![fs(a)]).unwrap();
        p.set_preds(b, vec![fs(gate)]).unwrap();
        let s = on(&mut p, ChainSettings { milestones: [gate].into(), ..Default::default() });
        let (mark, whole) = (of(&p, BufferKind::Milestone), of(&p, BufferKind::Project));
        assert_eq!((mark[0].size, whole[0].size), (DAY, 2 * DAY));
        assert_eq!((&mark[0].chain, &whole[0].chain), (&vec![a], &vec![gate, b]));
        // 2 days of A, 1 of buffer, then the gate.
        assert_eq!(s.tasks[&gate].finish.to_string(), "2026-01-07");
        assert_eq!(p.chain_plan().unwrap().committed.date.to_string(), "2026-01-15");
    }

    /// Design takes 7 days, not 5: 2 of the project buffer's 7 are used, and the committed finish holds.
    #[test]
    fn a_slip_is_taken_from_the_buffer_and_the_committed_finish_holds() {
        let (before, [design, build, ..]) = plan();
        let mut p = before.clone();
        on(&mut p, ChainSettings::default());
        let committed = p.chain_plan().unwrap().committed;
        p.set_duration(design, 7 * DAY, DurationUnit::Days).unwrap();
        let mut s = schedule(&p).unwrap();
        let mut times = 0;
        while p.settle_buffers(&s) {
            s = schedule(&p).unwrap();
            times += 1;
        }
        assert!((1..=3).contains(&times), "{times}");
        assert_eq!(s.finish, committed.date);
        // Build, on the feeding chain, follows Design at once and is as late as Design made it, no more.
        assert_eq!(s.tasks[&build].start.to_string(), "2026-01-14");
        let feeding = of(&p, BufferKind::Feeding)[0].clone();
        assert_eq!(p.buffer_status(&feeding, &s, None).minutes, 2 * DAY);
        let mut off = p.clone();
        off.stop_chain().unwrap();
        assert_eq!(off.task(build).unwrap().constraint, before.task(build).unwrap().constraint);
        let b = of(&p, BufferKind::Project)[0].clone();
        assert_eq!(p.task(b.task).unwrap().duration, 5 * DAY);
        let now = p.buffer_status(&b, &s, None);
        assert_eq!((now.minutes, now.complete, now.used, now.zone), (2 * DAY, 0, 29, Zone::Yellow));
        // Design done as planned, by the end of its fifth day: nothing used. Nothing done by then: 5 days.
        let (mut p, [design, ..]) = plan();
        on(&mut p, ChainSettings::default());
        let b = of(&p, BufferKind::Project)[0].clone();
        let friday: Date = "2026-01-09".parse().unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!(p.buffer_status(&b, &s, Some(friday)).minutes, 5 * DAY);
        p.set_progress(design, &crate::Progress { percent: Some(100), ..Default::default() }).unwrap();
        let s = schedule(&p).unwrap();
        let now = p.buffer_status(&b, &s, Some(friday));
        assert_eq!((now.minutes, now.complete, now.zone), (0, 36, Zone::Green));

        // Three status dates, three readings, kept as the date moves on and when the chain is worked out again.
        for d in ["2026-01-09", "2026-01-16", "2026-01-16", "2026-01-23"] {
            p.status_date = Some(d.parse().unwrap());
            p.keep_readings().unwrap();
        }
        let used: Vec<i64> = of(&p, BufferKind::Project)[0].readings.iter().map(|r| r.used).collect();
        assert_eq!(used, [0, 71, 143]);
        // Design is done: started tasks keep their durations when the chain goes.
        let settings = p.chain.as_ref().unwrap().settings.clone();
        p.start_chain(settings).unwrap();
        assert_eq!(of(&p, BufferKind::Project)[0].readings.len(), 3);
        p.stop_chain().unwrap();
        assert_eq!(p.task(design).unwrap().duration, 5 * DAY);
    }

    /// Two tasks off the critical chain share Ann: when the first grows, the second still waits for it.
    #[test]
    fn tasks_sharing_a_resource_wait_for_one_another_when_one_grows() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let [long, one, two, end] = [("Long", 20), ("One", 6), ("Two", 6), ("End", 0)].map(|(n, d)| p.add_task(n, d * DAY).unwrap());
        for id in [one, two] {
            p.set_resource_names(id, "Ann").unwrap();
            p.task_mut(id).unwrap().constraint = Constraint::StartNoEarlierThan(p.start.into());
        }
        p.set_preds(end, [long, one, two].map(fs).to_vec()).unwrap();
        let before = p.clone();
        on(&mut p, ChainSettings::default());
        let s = schedule(&p).unwrap();
        let (first, second) = if s.tasks[&one].start_at < s.tasks[&two].start_at { (one, two) } else { (two, one) };
        p.set_duration(first, 8 * DAY, DurationUnit::Days).unwrap();
        let s = schedule(&p).unwrap();
        assert!(s.tasks[&second].start_at >= s.tasks[&first].finish_at);
        p.set_duration(first, 3 * DAY, DurationUnit::Days).unwrap();
        p.stop_chain().unwrap();
        assert!(p.tasks.iter().zip(&before.tasks).all(|(a, b)| (a.duration, &a.preds, a.leveling_delay) == (b.duration, &b.preds, b.leveling_delay)));
    }

    /// Bob's delay is for another plan's work, which no link can stand for: Ann's tasks are still linked.
    #[test]
    fn a_delay_for_another_plans_work_stays_and_the_others_become_links() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let [long, one, two, other] = [("Long", 20), ("One", 6), ("Two", 6), ("Other", 2)].map(|(n, d)| p.add_task(n, d * DAY).unwrap());
        for (id, who) in [(long, ""), (one, "Ann"), (two, "Ann"), (other, "Bob")] {
            p.set_resource_names(id, who).unwrap();
        }
        p.task_mut(other).unwrap().leveling_delay = 4 * DAY;
        let mut s = schedule(&p).unwrap();
        p.level_with(&LevelOptions { keep_delays: true, ..Default::default() }).unwrap();
        s.clone_from(&schedule(&p).unwrap());
        let mut tied = Vec::new();
        p.keep_order(&mut tied, &mut s);
        assert_eq!(tied.len(), 1);
        assert_eq!(p.task(other).unwrap().leveling_delay, 4 * DAY);
    }

    /// C needs all of Ann, and waits for both A and B, each of which has half.
    #[test]
    fn a_task_waits_for_everyone_whose_units_it_takes() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let [a, b, c] = ["A", "B", "C"].map(|n| p.add_task(n, 2 * DAY).unwrap());
        for (id, who) in [(a, "Ann[50%]"), (b, "Ann[50%]"), (c, "Ann")] {
            p.set_resource_names(id, who).unwrap();
        }
        p.level_with(&LevelOptions::default()).unwrap();
        let s = schedule(&p).unwrap();
        let last = [a, b, c].into_iter().max_by_key(|id| s.tasks[id].start_at).unwrap();
        let waits = p.resource_waits(&s);
        assert_eq!(waits.len(), 2, "{waits:?}");
        assert!(last == c && waits.iter().all(|(t, _)| *t == c) || waits.iter().all(|(_, before)| *before == c), "{waits:?}");
    }

    #[test]
    fn odd_estimates_are_taken_or_refused_before_anything_changes() {
        let (mut p, [design, build, ..]) = plan();
        p.set_estimates(build, Some(None), Some(Some(0))).unwrap();
        on(&mut p, ChainSettings::default());
        p.check_chain().unwrap();
        // To nothing and back.
        p.set_estimates(design, Some(Some(0)), None).unwrap();
        assert_eq!(p.task(design).unwrap().duration, 0);
        p.set_estimates(design, days(1), None).unwrap();
        assert_eq!(p.task(design).unwrap().duration, DAY);
    }

    /// What is done to an assignment while the chain is on stays when it goes.
    #[test]
    fn turning_it_off_keeps_baselines_saved_and_notes_written_since() {
        let (mut p, [design, ..]) = plan();
        on(&mut p, ChainSettings::default());
        let work = |p: &Project| p.assignments.iter().find(|a| a.task == design).unwrap().work;
        assert_eq!(work(&p), 5 * DAY);
        let a = p.assignments.iter_mut().find(|a| a.task == design).unwrap();
        a.notes = "Ring first".into();
        p.stop_chain().unwrap();
        assert_eq!(work(&p), 10 * DAY);
        assert_eq!(p.assignments.iter().find(|a| a.task == design).unwrap().notes, "Ring first");
    }

    /// Two links to the one task, each with its own lag, are both there again when it goes.
    #[test]
    fn two_links_to_one_task_both_come_back() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let [side, long, last] = ["Side", "Long", "Last"].map(|n| p.add_task(n, 2 * DAY).unwrap());
        p.set_duration(long, 9 * DAY, DurationUnit::Days).unwrap();
        p.set_preds(last, vec![Link { lag: -120, ..fs(side) }, Link { lag: 120, ..fs(side) }, fs(long)]).unwrap();
        let before = p.clone();
        on(&mut p, ChainSettings::default());
        assert!(!of(&p, BufferKind::Feeding).is_empty());
        p.stop_chain().unwrap();
        assert_eq!(p.task(last).unwrap().preds, before.task(last).unwrap().preds);
        // One typed meanwhile takes the place of one of them, not of both.
        on(&mut p, ChainSettings::default());
        let mut now = p.task(last).unwrap().preds.to_vec();
        now.push(Link { lag: 60, ..fs(side) });
        p.set_preds(last, now).unwrap();
        p.stop_chain().unwrap();
        let lags: Vec<i64> = p.task(last).unwrap().preds.iter().filter(|l| l.pred == side).map(|l| l.lag).collect();
        assert_eq!((lags.len(), lags.contains(&60), lags.contains(&120)), (2, true, true), "{lags:?}");
        // The second typed again as it was: it stands for itself, and the first comes back.
        on(&mut p, ChainSettings::default());
        let mut now = p.task(last).unwrap().preds.to_vec();
        now.push(Link { lag: 120, ..fs(side) });
        p.set_preds(last, now).unwrap();
        p.stop_chain().unwrap();
        let mut lags: Vec<i64> = p.task(last).unwrap().preds.iter().filter(|l| l.pred == side).map(|l| l.lag).collect();
        lags.sort_unstable();
        assert_eq!(lags, [60, 120]);
    }

    /// A lag that is a percent stays one of the task it follows, not of the buffer.
    #[test]
    fn a_percent_lag_keeps_its_length() {
        let (mut p, [_, build, manual, test, finish]) = plan();
        p.set_preds(test, vec![Link { lag: 500, lag_unit: DurationUnit::Percent, ..fs(build) }]).unwrap();
        p.set_preds(finish, vec![fs(test), fs(manual)]).unwrap();
        on(&mut p, ChainSettings::default());
        for b in &p.chain_plan().unwrap().buffers {
            for t in p.tasks.iter().filter(|t| t.preds.iter().any(|l| l.pred == b.task)) {
                assert!(t.preds.iter().filter(|l| l.pred == b.task).all(|l| l.lag == 0), "{}", t.name);
            }
        }
        let kept = p.tasks.iter().flat_map(|t| t.preds.iter()).filter(|l| l.lag_unit == DurationUnit::Percent).all(|l| l.pred == build);
        assert!(kept);
    }

    #[test]
    fn a_simulation_is_the_same_each_time_and_sizes_the_buffer() {
        let (p, _) = plan();
        let settings = ChainSettings { sizing: Sizing::MonteCarlo, runs: 400, target: 90, ..Default::default() };
        let mut one = p.clone();
        on(&mut one, settings.clone());
        let mut two = p.clone();
        on(&mut two, settings.clone());
        assert_eq!(one, two);
        let size = of(&one, BufferKind::Project)[0].size;
        assert!(size > 0 && size < 14 * DAY, "{size}");
        let outcome = |p: &Project, runs: &[u32]| {
            let mut sim = Simulation::new(p, &settings).unwrap();
            runs.iter().for_each(|n| sim.run(*n));
            sim.outcome()
        };
        let all = outcome(&one, &[400]);
        assert_eq!(all, outcome(&one, &[1, 150, 249]));
        assert_eq!((all.runs, all.days.iter().map(|(_, n)| n).sum::<u32>()), (400, 400));
        assert!(all.finish[0] <= all.finish[1] && all.finish[1] <= all.finish[2]);
        // No run is shorter than the focused chain or longer than the safe one.
        assert!(all.days[0].0 >= "2026-01-22".parse().unwrap());
        assert!((85..=100).contains(&all.chance(one.chain_plan().unwrap().committed.date)), "{}", all.text(&one));
        assert_eq!(outcome(&p, &[100]).runs, 100, "with the chain off");
        // Off, with some estimates typed or none, it finds what it finds with the chain on.
        let mut bare = p.clone();
        bare.tasks.iter_mut().skip(1).for_each(|t| t.chain = Default::default());
        let mut set = bare.clone();
        set.start_chain(settings.clone()).unwrap();
        assert_eq!(outcome(&bare, &[100]).finish, outcome(&set, &[100]).finish);
        // Nothing to pool: every run is the same.
        let mut sure = p.clone();
        sure.tasks.iter_mut().for_each(|t| t.chain = Estimates { focused: Some(t.duration), safe: Some(t.duration), buffer: None });
        let mut sim = Simulation::new(&sure, &settings).unwrap();
        sim.run(5);
        assert_eq!(sim.outcome().days.len(), 1);
        // Nothing left to finish: it says so rather than never being done.
        let mut idle = set.clone();
        idle.tasks.iter_mut().for_each(|t| t.inactive = true);
        let mut sim = Simulation::new(&idle, &settings).unwrap();
        sim.run(1);
        assert!(sim.done().1);
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]

        /// Any plan: on, on again, worked on and off, with nothing lost and never a loop.
        #[test]
        fn on_and_off_leaves_any_plan_as_it_was(
            tasks in proptest::collection::vec((0i64..6, 0usize..4, 1u32..4, proptest::collection::vec((0usize..12, 0u8..4, -2i64..3), 0..3), 0u8..12), 1..14),
            sizing in 0usize..4,
            slips in proptest::collection::vec((0usize..14, 1i64..9), 0..4),
        ) {
            let mut p = Project::new("t", "2026-01-05".parse().unwrap());
            for (i, (d, crew, level, links, extra)) in tasks.iter().enumerate() {
                let id = p.add_task(format!("T{i}"), d * DAY / 2).unwrap();
                p.task_mut(id).unwrap().outline_level = *level;
                p.normalize_outline();
                for (to, kind, lag) in links {
                    let Some(pred) = p.tasks.get(*to).map(|t| t.id).filter(|x| *x != id) else { continue };
                    let kind = [LinkKind::FS, LinkKind::SS, LinkKind::FF, LinkKind::SF][usize::from(*kind)];
                    let mut preds = p.task(id).unwrap().preds.to_vec();
                    preds.push(Link { kind, lag: lag * 60, ..fs(pred) });
                    let _ = p.set_preds(id, preds);
                }
                if *crew > 0 {
                    let _ = p.set_resource_names(id, ["", "Ann", "Bob", "Ann, Bob[50%]"][*crew]);
                }
                let t = p.task_mut(id).unwrap();
                match extra {
                    0 => t.inactive = true,
                    1 => t.constraint = Constraint::AsLateAsPossible,
                    2 => t.constraint = Constraint::StartNoEarlierThan("2026-01-14".parse().unwrap()),
                    3 => t.task_type = TaskType::FixedWork,
                    4 => t.chain.safe = Some(5 * DAY),
                    _ => {}
                }
            }
            let last = p.tasks.last().unwrap().id;
            if schedule(&p).is_ok() {
                p.set_rolled_up(&schedule(&p).unwrap().rolled_up);
                let before = p.clone();
                let settings = ChainSettings { sizing: Sizing::ALL[sizing], runs: 100, milestones: [last].into(), ..Default::default() };
                if p.start_chain(settings.clone()).is_ok() {
                    let s = schedule(&p).unwrap();
                    p.check_chain().unwrap();
                    let _ = p.chain_text(&s);
                    let first = p.clone();
                    p.start_chain(settings).unwrap();
                    prop_assert_eq!(p.tasks.len(), first.tasks.len());
                    let mut worked = p.clone();
                    p.stop_chain().unwrap();
                    p.chain = None;
                    p.next_id = before.next_id;
                    for (a, b) in p.tasks.iter().zip(&before.tasks) {
                        prop_assert_eq!((a.id, a.duration, a.leveling_delay, a.constraint, &a.preds, a.chain, &a.splits), (b.id, b.duration, b.leveling_delay, b.constraint, &b.preds, b.chain, &b.splits));
                    }
                    prop_assert_eq!(&p.assignments, &before.assignments);
                    prop_assert!(p == before);
                    for (row, d) in slips {
                        let Some(id) = worked.tasks.get(row).map(|t| t.id) else { continue };
                        let _ = worked.set_duration(id, d * DAY, DurationUnit::Days);
                        let s = schedule(&worked).unwrap();
                        for _ in 0..3 { worked.settle_buffers(&s); }
                        worked.status_date = Some("2026-01-16".parse().unwrap());
                        worked.keep_readings().unwrap();
                    }
                    worked.stop_chain().unwrap();
                    prop_assert!(worked.tasks.iter().all(|t| t.chain.buffer.is_none()));
                    schedule(&worked).unwrap();
                }
            }
        }
    }
}
