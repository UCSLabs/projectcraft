//! A Monte Carlo simulation: the plan scheduled over and over, each task lasting something between its
//! focused and safe durations. Each resource keeps its tasks in the order they are planned, so no run
//! needs levelling. Whole numbers and square roots only, so one seed gives one answer everywhere.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::{
    ChainSettings, Constraint, Date, DurationUnit, Link, LinkKind, ModelError, Moment, Project, ResourceId, TaskId, TaskType, Units, schedule,
};

pub const MAX_RUNS: u32 = 10_000;

/// How likely a duration between focused and safe is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Spread {
    /// Falls evenly from the focused duration to the safe one.
    #[default]
    Triangular,
    /// Beta-PERT: falls faster, so more runs are near the focused one.
    Pert,
}

impl Spread {
    pub const ALL: [Spread; 2] = [Spread::Triangular, Spread::Pert];
    pub const NAMES: [&'static str; 2] = ["Triangular", "Beta-PERT"];

    pub fn name(self) -> &'static str {
        Spread::NAMES.get(self as usize).copied().unwrap_or("Triangular")
    }

    pub fn from_name(text: &str) -> Result<Spread, ModelError> {
        crate::resource::pick(text.trim(), &Spread::ALL, Spread::name, "distribution")
    }
}

/// SplitMix64, a public-domain generator.
#[derive(Debug, Clone)]
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// From 0 up to 2³².
    fn unit(&mut self) -> u64 {
        self.next() >> 32
    }

    /// Between `focused` and `safe`, each run anew.
    fn draw(&mut self, spread: Spread, focused: i64, safe: i64) -> i64 {
        let room = u128::from(safe.saturating_sub(focused).max(0).unsigned_abs());
        // How far from focused to safe, of 2³².
        let far = match spread {
            Spread::Triangular => (1u64 << 32).saturating_sub((u128::from((1u64 << 32) - self.unit()) << 32).isqrt() as u64),
            // The least of five even draws is the PERT of a range whose likeliest end is its first.
            Spread::Pert => (0..5).map(|_| self.unit()).min().unwrap_or(0),
        };
        focused.saturating_add(i64::try_from((room * u128::from(far)) >> 32).unwrap_or(0))
    }
}

/// A simulation under way: some runs at a time, so a window stays live.
#[derive(Debug, Clone)]
pub struct Simulation {
    plan: Project,
    tasks: Vec<(TaskId, i64, i64, DurationUnit)>,
    /// The milestones whose dates are kept.
    marks: Vec<TaskId>,
    spread: Spread,
    random: Random,
    ends: Vec<Moment>,
    mark_ends: Vec<Vec<Moment>>,
    failed: bool,
}

impl Simulation {
    /// Of a plan whose critical chain is on, or worked out here with `settings`; the buffers count for nothing.
    pub fn new(p: &Project, settings: &ChainSettings) -> Result<Simulation, ModelError> {
        let mut plan = p.clone();
        let started = plan.tasks.iter().any(|t| t.chain.focused.is_some());
        if plan.chain_plan().is_none() && !started {
            plan.start_chain(ChainSettings { sizing: crate::Sizing::CutAndPaste, ..settings.clone() })?;
        }
        plan.chain = None;
        for t in &mut plan.tasks {
            t.baselines = Default::default();
            if t.chain.buffer.is_some() {
                t.duration = 0;
            }
        }
        let s = schedule(&plan)?;
        let tied = Self::in_order(&plan, &s);
        // Order alone, or as levelled where a link more would close a loop through a summary.
        let plan = if schedule(&tied).is_ok() { tied } else { plan };
        let free = |t: &&crate::Task| t.actual_start.is_none() && t.manual.is_none() && !t.inactive && t.chain.buffer.is_none();
        let tasks: Vec<_> = plan
            .tasks
            .iter()
            .filter(free)
            .filter_map(|t| t.chain.focused.zip(t.chain.safe).map(|(f, s)| (t.id, f, s, t.duration_unit)))
            .filter(|(_, f, s, _)| f < s)
            .collect();
        let marks: Vec<TaskId> = plan
            .tasks
            .iter()
            .filter(|t| t.chain.buffer.is_none() && s.tasks.get(&t.id).is_some_and(|d| d.milestone && !d.inactive))
            .map(|t| t.id)
            .take(200)
            .collect();
        let mark_ends = vec![Vec::new(); marks.len()];
        let mut plan = plan;
        for (id, ..) in &tasks {
            plan.task_mut(*id)?.task_type = TaskType::FixedUnits;
        }
        Ok(Simulation { plan, tasks, marks, spread: settings.spread, random: Random(settings.seed), ends: Vec::new(), mark_ends, failed: false })
    }

    /// Each resource's tasks linked one after another as `s` has them, in place of levelling's delays.
    fn in_order(p: &Project, s: &crate::Schedule) -> Project {
        let mut out = p.clone();
        let mut crews: HashMap<ResourceId, Vec<(Moment, Moment, TaskId)>> = HashMap::new();
        for a in p.assignments.iter().filter(|a| matches!(a.units, Units::Work(u) if u > 0)) {
            if let Some(d) = s.tasks.get(&a.task).filter(|d| !d.inactive && d.start_at < d.finish_at) {
                crews.entry(a.resource).or_default().push((d.start_at, d.finish_at, a.task));
            }
        }
        let mut after: HashMap<TaskId, Vec<TaskId>> = HashMap::new();
        for crew in crews.values_mut() {
            crew.sort_unstable();
            for (i, (from, _, task)) in crew.iter().enumerate() {
                // The last few that were done by then; more at once when it has the units.
                let done = crew.get(..i).into_iter().flatten().rev().take(8).filter(|(_, to, _)| to <= from).max_by_key(|x| (x.1, x.2));
                if let Some((_, _, pred)) = done {
                    after.entry(*task).or_default().push(*pred);
                }
            }
        }
        for t in &mut out.tasks {
            t.leveling_delay = 0;
            if t.constraint == Constraint::AsLateAsPossible {
                t.constraint = Constraint::Asap;
            }
            let mut preds = after.remove(&t.id).unwrap_or_default();
            preds.sort_unstable();
            preds.dedup();
            for pred in preds {
                if t.preds.iter().all(|l| l.pred != pred) {
                    t.preds.push(Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
                }
            }
        }
        out
    }

    /// `runs` more.
    pub fn run(&mut self, runs: u32) {
        for _ in 0..runs {
            if self.failed || self.ends.len() >= MAX_RUNS as usize {
                return;
            }
            for (id, focused, safe, unit) in &self.tasks {
                let lasts = self.random.draw(self.spread, *focused, *safe);
                self.failed |= self.plan.set_duration(*id, lasts, *unit).is_err();
            }
            let Ok(s) = crate::schedule::schedule_dates(&self.plan) else {
                self.failed = true;
                return;
            };
            let end = s.tasks.values().filter(|d| !d.inactive).map(|d| d.finish_at).max();
            self.ends.extend(end);
            for (ends, id) in self.mark_ends.iter_mut().zip(&self.marks) {
                ends.extend(s.tasks.get(id).map(|d| d.finish_at));
            }
        }
    }

    /// The runs done, and whether there can be no more.
    pub fn done(&self) -> (u32, bool) {
        (u32::try_from(self.ends.len()).unwrap_or(MAX_RUNS), self.failed)
    }

    /// When the project finishes in `percent` of 100 runs, or sooner.
    pub fn finish_at(&self, percent: u8) -> Option<Moment> {
        at(&sorted(&self.ends), percent)
    }

    pub fn outcome(&self) -> Outcome {
        let ends = sorted(&self.ends);
        let row = |ends: &[Moment]| [50, 80, 90].map(|p| at(ends, p).map(|m| m.date));
        let mut days: Vec<(Date, u32)> = Vec::new();
        for m in &ends {
            match days.last_mut() {
                Some((d, n)) if *d == m.date => *n += 1,
                _ => days.push((m.date, 1)),
            }
        }
        let marks = self.marks.iter().zip(&self.mark_ends).map(|(id, ends)| (*id, row(&sorted(ends)))).collect();
        Outcome { runs: self.done().0, finish: row(&ends), milestones: marks, days }
    }
}

fn sorted(ends: &[Moment]) -> Vec<Moment> {
    let mut out = ends.to_vec();
    out.sort_unstable();
    out
}

fn at(sorted: &[Moment], percent: u8) -> Option<Moment> {
    let n = (sorted.len() * usize::from(percent)).div_ceil(100).max(1);
    sorted.get(n - 1).copied()
}

/// What a simulation found: the dates 50, 80 and 90 of 100 runs finish by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub runs: u32,
    pub finish: [Option<Date>; 3],
    pub milestones: Vec<(TaskId, [Option<Date>; 3])>,
    /// How many runs finished on each day, the first day first.
    pub days: Vec<(Date, u32)>,
}

impl Outcome {
    /// How many of 100 runs finish by `day`.
    pub fn chance(&self, day: Date) -> u32 {
        let by: u32 = self.days.iter().filter(|(d, _)| *d <= day).map(|(_, n)| *n).sum();
        by.saturating_mul(100).checked_div(self.runs).unwrap_or(0)
    }

    pub fn text(&self, p: &Project) -> String {
        let row = |name: &str, dates: &[Option<Date>; 3]| {
            let [a, b, c] = dates.map(|d| d.map_or_else(|| "?".to_owned(), |d| d.to_string()));
            format!("{name}: 50% by {a}, 80% by {b}, 90% by {c}")
        };
        let mut out = format!("{} runs, without the buffers.\n{}", self.runs, row("Project finish", &self.finish));
        if let Some(plan) = p.chain_plan() {
            out.push_str(&format!("\nBy the committed finish, {}: {}%", plan.committed.date, self.chance(plan.committed.date)));
        }
        for (id, dates) in &self.milestones {
            out.push_str(&format!("\n{}", row(p.task(*id).map_or("?", |t| t.name.as_str()), dates)));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mean of a triangular draw is a third of the way, of a PERT one a sixth; none is outside.
    #[test]
    fn draws_stay_in_range_and_average_as_their_distribution_does() {
        for (spread, mean) in [(Spread::Triangular, 1333), (Spread::Pert, 1167)] {
            let mut r = Random(7);
            let all: Vec<i64> = (0..20_000).map(|_| r.draw(spread, 1000, 2000)).collect();
            assert!(all.iter().all(|n| (1000..=2000).contains(n)));
            let got = all.iter().sum::<i64>() / 20_000;
            assert!((got - mean).abs() < 10, "{spread:?}: {got}");
        }
        assert_eq!(Random(1).draw(Spread::Pert, i64::MAX, i64::MIN), i64::MAX);
    }
}
