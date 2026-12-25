//! Tracking from Microsoft Project XML, by Microsoft's published schema documentation: a task's
//! `ActualStart`, `ActualFinish`, `ActualDuration`, `RemainingDuration` and `PercentComplete`
//! (made into its progress by [`crate::progress`]), its `Milestone` flag, and the `Baseline`
//! elements of tasks and assignments
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/baseline-element>): `Number`
//! 0 to 10 (Baseline, Baseline1–Baseline10), `Start`, `Finish`, `Duration`, `Work` and `Cost`.
//! `ActualWork` and `ActualCost` are worked out by ProjectCraft: the file's are compared with
//! them, a report line where they differ, as dates are.
//!
//! A material's work is its quantity written as hours (`PT2H0M0S` is 2 of its label), so a
//! quantity in hundredths is 36 seconds each. Interim plans, timephased baselines and actuals,
//! Actual overtime is dropped, with a report line.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::model::{
    AssignmentBaseline, BASELINE_SLOTS, Baseline, Date, MAX_MINUTES, MAX_MONEY, MAX_QUANTITY, MAX_WORK, Moment, Outline, Project, ResourceId,
    ResourceType, Schedule, TaskId,
};
use crate::progress::FileProgress;
use crate::{Outcome, ReportLine};

use super::number::{self, Read};
use super::{date_of, duration_minutes, duration_ms, int, line, plural, rows_named, truthy};

/// Longest text kept of a field.
const MAX_FIELD: usize = 64;
/// Baselines kept of one task or assignment; more are counted as repeated.
const MAX_BASELINES: usize = 2 * BASELINE_SLOTS as usize;

fn kept(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.chars().take(MAX_FIELD).collect())
}

/// An `xs:dateTime` (`2026-03-02T08:00:00`) as a moment; `T24:00:00` (or past it) is the end of
/// the day, and a date without a time its start.
pub(super) fn moment(text: &str) -> Option<Moment> {
    let date: Date = date_of(text)?;
    let minute = super::fields::time_of(text).unwrap_or(0).min(crate::model::MINUTES_IN_DAY);
    Some(Moment { date, minute })
}

/// Hundredths of a material's label in a work duration written as hours, to the nearest.
pub(crate) fn quantity(text: &str) -> Option<i64> {
    let ms = duration_ms(text)?;
    let q = (ms.abs() + 18_000) / 36_000;
    let q = i64::try_from(q).unwrap_or(i64::MAX);
    Some(if ms < 0 { -q } else { q })
}

/// One `Baseline` as the file has it.
#[derive(Debug, Default)]
pub(super) struct FileBaseline {
    number: Option<String>,
    interim: bool,
    start: Option<String>,
    finish: Option<String>,
    duration: Option<String>,
    work: Option<String>,
    cost: Option<String>,
    timephased: bool,
}

impl FileBaseline {
    pub(super) fn read(&mut self, name: &str, text: &str) {
        match name {
            "Number" => self.number = kept(text),
            "Interim" => self.interim = truthy(text),
            "Start" => self.start = kept(text),
            "Finish" => self.finish = kept(text),
            "Duration" => self.duration = kept(text),
            "Work" => self.work = kept(text),
            "Cost" => self.cost = kept(text),
            _ => {}
        }
    }

    pub(super) fn timephased(&mut self) {
        self.timephased = true;
    }
}

/// Baselines being read: those kept, the one open, and whether more were left uncounted.
#[derive(Debug, Default)]
pub(super) struct Baselines {
    list: Vec<FileBaseline>,
    open: Option<FileBaseline>,
    overflow: bool,
}

impl Baselines {
    pub(super) fn open(&mut self) {
        self.open = Some(FileBaseline::default());
    }

    pub(super) fn current(&mut self) -> Option<&mut FileBaseline> {
        self.open.as_mut()
    }

    pub(super) fn close(&mut self) {
        let Some(b) = self.open.take() else { return };
        if self.list.len() < MAX_BASELINES {
            self.list.push(b);
        } else {
            self.overflow = true;
        }
    }
}

/// A task's tracking fields as the file writes them.
#[derive(Debug, Default)]
pub(super) struct TaskTracking {
    actual_start: Option<String>,
    actual_finish: Option<String>,
    actual_duration: Option<String>,
    remaining: Option<String>,
    percent: Option<String>,
    actual_work: Option<String>,
    actual_cost: Option<String>,
    milestone: Option<bool>,
    /// The Milestone mark ProjectCraft's own field gives ([`super::own`]): `Some` when the task
    /// has that field, then it wins over the `Milestone` flag.
    pub(super) own_mark: Option<Option<bool>>,
    overtime: bool,
    pub(super) baselines: Baselines,
}

impl TaskTracking {
    /// Takes `name`'s text when it is one of these fields; whether it was.
    pub(super) fn read(&mut self, name: &str, text: &str) -> bool {
        match name {
            "ActualStart" => self.actual_start = kept(text),
            "ActualFinish" => self.actual_finish = kept(text),
            "ActualDuration" => self.actual_duration = kept(text),
            "RemainingDuration" => self.remaining = kept(text),
            "PercentComplete" => self.percent = kept(text),
            "ActualWork" => self.actual_work = kept(text),
            "ActualCost" => self.actual_cost = kept(text),
            "Milestone" => self.milestone = Some(truthy(text)),
            "ActualOvertimeWork" => self.overtime |= duration_minutes(text).is_some_and(|m| m != 0),
            "ActualOvertimeCost" => self.overtime |= number::scaled(text, 4).is_some_and(|(v, _)| v != 0),
            _ => return false,
        }
        true
    }
}

/// Something about a task's tracking that the report mentions. The order is the report's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Note {
    BadActual,
    SummaryMilestone,
    BaselineNumber,
    BaselineRepeated,
    BaselineDates,
    BaselineAmounts,
    BaselineTimephased,
    Overtime,
    ActualWork,
    ActualCost,
}

impl Note {
    const ALL: [Note; 10] = [
        Note::BadActual,
        Note::SummaryMilestone,
        Note::BaselineNumber,
        Note::BaselineRepeated,
        Note::BaselineDates,
        Note::BaselineAmounts,
        Note::BaselineTimephased,
        Note::Overtime,
        Note::ActualWork,
        Note::ActualCost,
    ];

    fn bit(self) -> u32 {
        1 << (self as u8)
    }

    fn line(self) -> (Outcome, &'static str, &'static str) {
        use Outcome::*;
        match self {
            Note::BadActual => (Dropped, "Progress", "an actual date, actual or remaining duration or % complete that can't be read; left out"),
            Note::SummaryMilestone => (Dropped, "Milestone", "a summary task can't be a milestone; the mark is dropped"),
            Note::BaselineNumber => (Dropped, "Baselines", "a baseline numbered outside 0 to 10, or an interim plan; dropped"),
            Note::BaselineRepeated => (Dropped, "Baselines", "the same baseline number twice; the first is kept"),
            Note::BaselineDates => (Dropped, "Baselines", "a baseline without a start and finish that can be read in order; dropped"),
            Note::BaselineAmounts => (
                Converted,
                "Baselines",
                "a baseline duration, work or cost that is unreadable, negative or larger than ProjectCraft holds; 0 or the largest used",
            ),
            Note::BaselineTimephased => {
                (Dropped, "Timephased baselines", "ProjectCraft holds each baseline's totals; the day-by-day values are dropped")
            }
            Note::Overtime => (Dropped, "Actual overtime", "ProjectCraft works out how much overtime is done from % complete"),
            Note::ActualWork => {
                (Converted, "Actual work", "the file's isn't ProjectCraft's, worked out from each task's % complete and its assignments' work")
            }
            Note::ActualCost => (
                Converted,
                "Actual cost",
                "the file's isn't ProjectCraft's, worked out from the actual work at the resources' rates and the share of fixed and per-use costs",
            ),
        }
    }
}

/// A baseline's slot, start and finish, and cost in minor units of a currency with `digits`
/// places; or the note why it is dropped. `seen` holds the slots taken so far.
fn common(b: &FileBaseline, digits: u32, seen: &mut [bool; BASELINE_SLOTS as usize], n: &mut u32) -> Option<(u8, Moment, Moment, i64)> {
    if b.timephased {
        *n |= Note::BaselineTimephased.bit();
    }
    let slot = b.number.as_deref().and_then(int).and_then(|s| u8::try_from(s).ok()).filter(|s| *s < BASELINE_SLOTS && !b.interim);
    let Some(slot) = slot else {
        *n |= Note::BaselineNumber.bit();
        return None;
    };
    let taken = seen.get_mut(usize::from(slot))?;
    if *taken {
        *n |= Note::BaselineRepeated.bit();
        return None;
    }
    let (Some(start), Some(finish)) = (b.start.as_deref().and_then(moment), b.finish.as_deref().and_then(moment)) else {
        *n |= Note::BaselineDates.bit();
        return None;
    };
    if finish < start {
        *n |= Note::BaselineDates.bit();
        return None;
    }
    *taken = true;
    let cost = match b.cost.as_deref() {
        None => 0,
        Some(text) => {
            let (v, read) = number::cost_within(text, digits, MAX_MONEY);
            if read == Read::OutOfRange {
                *n |= Note::BaselineAmounts.bit();
            }
            v
        }
    };
    Some((slot, start, finish, cost))
}

/// An amount within `0..=max`, read by `read`; absent is 0, and a clamp or an unreadable one a note.
fn amount(text: Option<&str>, max: i64, read: impl Fn(&str) -> Option<i64>, n: &mut u32) -> i64 {
    let Some(text) = text else { return 0 };
    match read(text) {
        Some(v) if (0..=max).contains(&v) => v,
        Some(v) => {
            *n |= Note::BaselineAmounts.bit();
            v.clamp(0, max)
        }
        None => {
            *n |= Note::BaselineAmounts.bit();
            0
        }
    }
}

/// A task's baselines, in slot order, with notes.
fn task_baselines(b: &Baselines, digits: u32, n: &mut u32) -> Vec<Baseline> {
    if b.overflow {
        *n |= Note::BaselineRepeated.bit();
    }
    let mut seen = [false; BASELINE_SLOTS as usize];
    let mut out: Vec<Baseline> = b
        .list
        .iter()
        .filter_map(|fb| {
            let (slot, start, finish, cost) = common(fb, digits, &mut seen, n)?;
            let duration = amount(fb.duration.as_deref(), MAX_MINUTES, duration_minutes, n);
            let work = amount(fb.work.as_deref(), MAX_WORK, duration_minutes, n);
            Some(Baseline { slot, start, finish, duration, work, cost })
        })
        .collect();
    out.sort_by_key(|b| b.slot);
    out
}

/// An assignment's baselines, in slot order, for a resource of `kind`, and whether any was noted.
pub(super) fn assignment_baselines(b: &Baselines, kind: ResourceType, digits: u32) -> (Vec<AssignmentBaseline>, bool) {
    let mut n = 0u32;
    if b.overflow {
        n |= Note::BaselineRepeated.bit();
    }
    let mut seen = [false; BASELINE_SLOTS as usize];
    let mut out: Vec<AssignmentBaseline> = b
        .list
        .iter()
        .filter_map(|fb| {
            let (slot, start, finish, cost) = common(fb, digits, &mut seen, &mut n)?;
            let work = match kind {
                ResourceType::Work => amount(fb.work.as_deref(), MAX_WORK, duration_minutes, &mut n),
                ResourceType::Material => amount(fb.work.as_deref(), MAX_QUANTITY, quantity, &mut n),
                ResourceType::Cost => 0,
            };
            Some(AssignmentBaseline { slot, start, finish, work, cost })
        })
        .collect();
    out.sort_by_key(|b| b.slot);
    (out, n != 0)
}

/// A field read: `None` absent, `Some(None)` unreadable.
fn parsed<T>(text: Option<&str>, read: impl Fn(&str) -> Option<T>, n: &mut u32) -> Option<T> {
    let text = text?;
    let v = read(text);
    if v.is_none() {
        *n |= Note::BadActual.bit();
    }
    v
}

/// Sets each task's Milestone mark, baselines and progress (by row; the outline settled, links
/// and assignments in place) from the file's; the report lines about them. A task's amounts are
/// in minor units of a currency with `digits` places.
pub(super) fn apply(p: &mut Project, file: &[TaskTracking], digits: u32) -> Vec<ReportLine> {
    let outline = Outline::of(p);
    let mut notes = vec![0u32; p.tasks.len()];
    let mut progress = vec![FileProgress::default(); p.tasks.len()];
    for (row, ((t, f), n)) in p.tasks.iter_mut().zip(file).zip(notes.iter_mut()).enumerate() {
        let summary = outline.is_summary(row);
        t.milestone = match (f.own_mark, summary) {
            (Some(mark), false) => mark,
            (Some(_), true) => None,
            (None, _) => match (f.milestone, summary, t.duration == 0) {
                (Some(true), true, _) => {
                    *n |= Note::SummaryMilestone.bit();
                    None
                }
                (_, true, _) => None,
                (Some(true), false, false) => Some(true),
                (Some(false), false, true) => Some(false),
                _ => None,
            },
        };
        t.baselines = task_baselines(&f.baselines, digits, n).into();
        if f.overtime {
            *n |= Note::Overtime.bit();
        }
        if summary {
            // Rolled up from its subtasks: the file's are not read.
            continue;
        }
        if let Some(g) = progress.get_mut(row) {
            *g = FileProgress {
                actual_start: parsed(f.actual_start.as_deref(), moment, n),
                actual_finish: parsed(f.actual_finish.as_deref(), moment, n),
                actual_duration: parsed(f.actual_duration.as_deref(), duration_minutes, n),
                remaining: parsed(f.remaining.as_deref(), duration_minutes, n),
                percent: parsed(f.percent.as_deref(), |t| number::scaled(t, 0).and_then(|(v, _)| i64::try_from(v).ok()), n),
            };
        }
    }
    let given = vec![true; p.tasks.len()];
    let progress_notes = crate::progress::apply(p, &progress, &given);
    let mut lines = lines(p, &notes);
    lines.extend(crate::progress::lines(&progress_notes, |rows| rows_named(&p.tasks, rows)));
    lines
}

fn lines(p: &Project, notes: &[u32]) -> Vec<ReportLine> {
    let mut out = Vec::new();
    for n in Note::ALL {
        let rows: Vec<usize> = notes.iter().enumerate().filter(|(_, b)| *b & n.bit() != 0).map(|(i, _)| i).collect();
        if !rows.is_empty() {
            let (outcome, feature, why) = n.line();
            out.push(line(outcome, feature, &rows_named(&p.tasks, &rows), why));
        }
    }
    out
}

/// An assignment's `ActualWork` and `ActualCost` as the file writes them, to compare.
#[derive(Debug)]
pub(super) struct AssignmentActuals {
    pub(super) task: TaskId,
    pub(super) resource: ResourceId,
    pub(super) kind: ResourceType,
    pub(super) work: Option<String>,
    pub(super) cost: Option<String>,
    /// The actual cost by day; no day for a period of several.
    pub(super) cost_days: Vec<(Option<Date>, String)>,
}

/// Costs by day added up, when each is of one day and within what ProjectCraft holds.
pub(super) fn cost_days(file: &[(Option<Date>, String)], digits: u32) -> Option<BTreeMap<Date, i64>> {
    let mut days = BTreeMap::new();
    for (day, text) in file {
        let cost = i64::try_from(number::cost(text, digits)?.0).ok().filter(|v| (0..=crate::model::MAX_MONEY).contains(v))?;
        let e = days.entry((*day)?).or_insert(0i64);
        *e = e.saturating_add(cost);
    }
    Some(days).filter(|d| d.len() <= crate::model::MAX_COST_DAYS)
}

/// Whether the file's actual work `text` (a work resource's minutes, a material's hundredths)
/// isn't `ours`.
fn work_differs(text: Option<&str>, kind: ResourceType, ours: i64) -> bool {
    let read = match kind {
        ResourceType::Work => text.and_then(duration_minutes),
        ResourceType::Material => text.and_then(quantity),
        ResourceType::Cost => return false,
    };
    text.is_some() && read != Some(ours)
}

fn cost_differs(text: Option<&str>, digits: u32, ours: i64) -> bool {
    text.is_some_and(|t| number::cost(t, digits).is_none_or(|(v, _)| v != i128::from(ours)))
}

/// Takes the file's actual work of assignments where it isn't their task's share, on tasks in
/// progress. Whether any was.
pub(super) fn typed_work(p: &mut Project, s: &Schedule, assignments: &[AssignmentActuals]) -> bool {
    let going: BTreeSet<TaskId> = p.tasks.iter().filter(|t| t.actual_start.is_some() && !t.is_complete()).map(|t| t.id).collect();
    let file: HashMap<(TaskId, ResourceId), i64> = assignments
        .iter()
        .filter(|a| a.kind == ResourceType::Work && going.contains(&a.task))
        .filter_map(|a| Some(((a.task, a.resource), a.work.as_deref().and_then(duration_minutes)?)))
        .collect();
    let ours = |key: &(TaskId, ResourceId)| s.assignment_amounts.get(key).map_or(0, |x| x.actual_work);
    let own: BTreeSet<TaskId> = file.iter().filter(|(key, w)| **w != ours(key)).map(|(key, _)| key.0).collect();
    for a in p.assignments.iter_mut().filter(|a| own.contains(&a.task) && matches!(a.units, crate::model::Units::Work(_))) {
        let key = (a.task, a.resource);
        a.actual_work = Some(file.get(&key).copied().unwrap_or_else(|| ours(&key)).clamp(0, a.work.max(0)));
    }
    !own.is_empty()
}

/// Takes the file's actual costs where they are typed, not worked out: all of them when the plan
/// says so, else a complete task's or its assignment's that isn't ProjectCraft's. Whether any was.
pub(super) fn typed_costs(p: &mut Project, s: &Schedule, file: &[TaskTracking], assignments: &[AssignmentActuals]) -> bool {
    let (digits, by_hand) = (p.currency.digits, p.options.actual_costs.by_hand);
    let read = |text: &Option<String>| {
        let v = number::cost(text.as_deref()?, digits)?.0;
        i64::try_from(v).ok().filter(|v| (0..=crate::model::MAX_MONEY).contains(v))
    };
    let far = |file: i64, ours: i64| by_hand || file != ours;
    let done: BTreeSet<TaskId> = p.tasks.iter().filter(|t| by_hand || t.is_complete()).map(|t| t.id).collect();
    let at: HashMap<(TaskId, ResourceId), usize> = p.assignments.iter().enumerate().map(|(i, a)| ((a.task, a.resource), i)).collect();
    let complete: BTreeSet<TaskId> = p.tasks.iter().filter(|t| t.is_complete()).map(|t| t.id).collect();
    let mut any = false;
    // What of each task's actual cost its assignments and subtasks account for: the file's, and ours.
    let mut held: HashMap<TaskId, (i64, i64)> = HashMap::new();
    let mut add = |id: TaskId, file: i64, ours: i64| {
        let e = held.entry(id).or_default();
        *e = (e.0.saturating_add(file), e.1.saturating_add(ours));
    };
    let costs: HashMap<(TaskId, ResourceId), i64> = assignments.iter().filter_map(|a| Some(((a.task, a.resource), read(&a.cost)?))).collect();
    let by_day: HashMap<(TaskId, ResourceId), BTreeMap<Date, i64>> = assignments
        .iter()
        .filter(|a| !a.cost_days.is_empty())
        .filter_map(|a| Some(((a.task, a.resource), cost_days(&a.cost_days, digits)?)))
        .collect();
    // On other days than ours, though the total is the same.
    let spread = if by_day.is_empty() { None } else { crate::model::day_amounts(p, s).ok() };
    let days_differ = |key: &(TaskId, ResourceId)| {
        let ours = spread.as_ref().and_then(|d| d.assignments.get(key)).map(|d| &d.actual_cost);
        by_day.get(key).is_some_and(|days| ours.is_some_and(|ours| ours != days))
    };
    for (key, x) in s.assignment_amounts.iter() {
        let theirs = costs.get(key).copied();
        add(key.0, theirs.unwrap_or(x.actual_cost), x.actual_cost);
        let typed = theirs.filter(|c| done.contains(&key.0) && (far(*c, x.actual_cost) || days_differ(key)));
        if let (Some(c), Some(a)) = (typed, at.get(key).and_then(|i| p.assignments.get_mut(*i))) {
            let complete = complete.contains(&key.0);
            // By day, when the days read add up to it.
            match by_day.get(key).filter(|days| days.values().fold(0i64, |sum, c| sum.saturating_add(*c)) == c) {
                Some(days) => a.spend_by_day(days.clone(), complete),
                None => a.spend(Some(c), complete),
            }
            any = true;
        }
    }
    let ours = |id: TaskId| s.tasks.get(&id).map_or(0, |d| d.amounts.actual_cost);
    let outline = crate::model::Outline::of(p);
    let inactive = p.inactive_rows();
    for (row, kids) in outline.children().iter().enumerate() {
        let Some(id) = p.tasks.get(row).map(|t| t.id) else { continue };
        // An inactive one counts for nothing in an active summary.
        for k in kids.iter().filter(|k| inactive.get(**k) != Some(&true) || inactive.get(row) == Some(&true)) {
            let Some(kid) = p.tasks.get(*k).map(|t| t.id) else { continue };
            add(id, file.get(*k).and_then(|f| read(&f.actual_cost)).unwrap_or_else(|| ours(kid)), ours(kid));
        }
    }
    for (row, (t, f)) in p.tasks.iter_mut().zip(file).enumerate() {
        let (file_held, our_held) = held.get(&t.id).copied().unwrap_or_default();
        let Some(own) = read(&f.actual_cost).map(|c| c.saturating_sub(file_held)).filter(|c| *c >= 0) else { continue };
        let days = &t.details.actual_fixed_days;
        let by_day = !days.is_empty() && days.values().fold(0i64, |sum, c| sum.saturating_add(*c)) == own;
        if done.contains(&t.id) && (by_hand || !outline.is_summary(row)) && (by_day || far(own, ours(t.id).saturating_sub(our_held))) {
            t.details.actual_fixed_cost = Some(own);
            any = true;
        }
    }
    p.normalize_actual_costs();
    any
}

/// Compares the file's `ActualWork` and `ActualCost` of tasks (by row) and assignments with the
/// schedule's; a line for each kind that differs.
pub(super) fn compare(p: &Project, s: &Schedule, file: &[TaskTracking], assignments: &[AssignmentActuals]) -> Vec<ReportLine> {
    let digits = p.currency.digits;
    let mut notes = vec![0u32; p.tasks.len()];
    for ((t, f), n) in p.tasks.iter().zip(file).zip(notes.iter_mut()) {
        let Some(d) = s.tasks.get(&t.id) else { continue };
        if work_differs(f.actual_work.as_deref(), ResourceType::Work, d.amounts.actual_work) {
            *n |= Note::ActualWork.bit();
        }
        if cost_differs(f.actual_cost.as_deref(), digits, d.amounts.actual_cost) {
            *n |= Note::ActualCost.bit();
        }
    }
    let mut out = lines(p, &notes);
    let kept: BTreeSet<_> = p.assignments.iter().filter(|a| !a.actual_cost_days.is_empty()).map(|a| (a.task, a.resource)).collect();
    let lost = assignments.iter().filter(|a| !a.cost_days.is_empty() && !kept.contains(&(a.task, a.resource))).count();
    if lost > 0 {
        let why = "only actual costs that are typed, each on a day of its own, are kept by day; the others are spread as ProjectCraft works them out";
        out.push(line(Outcome::Dropped, "Actual costs by day", &plural(lost, "assignment"), why));
    }
    let (mut work, mut cost) = (0usize, 0usize);
    for a in assignments {
        let Some(ours) = s.assignment_amounts.get(&(a.task, a.resource)) else { continue };
        work += usize::from(work_differs(a.work.as_deref(), a.kind, ours.actual_work));
        cost += usize::from(cost_differs(a.cost.as_deref(), digits, ours.actual_cost));
    }
    for (count, note) in [(work, Note::ActualWork), (cost, Note::ActualCost)] {
        if count > 0 {
            let (outcome, feature, why) = note.line();
            out.push(line(outcome, &format!("Assignment {}", feature.to_lowercase()), &plural(count, "assignment"), why));
        }
    }
    out
}

/// Whether anything in the file's tasks or assignments needs the schedule to compare.
pub(super) fn has_actual_amounts(file: &[TaskTracking], assignments: &[AssignmentActuals]) -> bool {
    file.iter().any(|f| f.actual_work.is_some() || f.actual_cost.is_some()) || assignments.iter().any(|a| a.work.is_some() || a.cost.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moments_and_quantities_read_as_the_export_writes_them() {
        let d = Date::from_ymd(2026, 3, 2).unwrap();
        assert_eq!(moment("2026-03-02T08:00:00"), Some(Moment { date: d, minute: 480 }));
        assert_eq!(moment("2026-03-02T24:00:00"), Some(Moment { date: d, minute: 1440 }));
        assert_eq!(moment("2026-03-02T24:59:00"), Some(Moment { date: d, minute: 1440 }), "past the end of the day is its end");
        assert_eq!(moment("2026-03-02"), Some(Moment { date: d, minute: 0 }));
        assert_eq!(moment("junk"), None);
        assert_eq!(quantity("PT2H0M0S"), Some(200));
        assert_eq!(quantity("PT0H0M36S"), Some(1));
        assert_eq!(quantity("PT0H0M17S"), Some(0));
        assert_eq!(quantity("-PT1H0M0S"), Some(-100));
        assert_eq!(quantity("2h"), None);
    }

    #[test]
    fn every_note_has_its_own_bit_and_line() {
        let bits: Vec<u32> = Note::ALL.iter().map(|n| n.bit()).collect();
        assert!(bits.iter().enumerate().all(|(i, b)| *b == 1 << i));
        assert!(Note::ALL.iter().all(|n| !n.line().2.is_empty()));
    }

    /// A file whose actual costs are typed: they are the plan's, and what no assignment accounts
    /// for is the task's own. Where they are worked out only a complete task's can be.
    #[test]
    fn typed_actual_costs_come_in() {
        let xml = |by_hand: u8, done: u8| {
            format!(
                "<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-01-05T08:00:00</StartDate>\
                <EditableActualCosts>{by_hand}</EditableActualCosts><SpreadActualCost>1</SpreadActualCost><Tasks><Task><UID>1</UID><ID>1</ID>\
                <Name>Dig</Name><OutlineLevel>1</OutlineLevel><Duration>PT16H0M0S</Duration><DurationFormat>7</DurationFormat>\
                <PercentComplete>{done}</PercentComplete><ActualStart>2026-01-05T08:00:00</ActualStart><ActualCost>9000</ActualCost></Task></Tasks>\
                <Resources><Resource><UID>1</UID><ID>1</ID><Name>Ann</Name><Type>1</Type><StandardRate>10</StandardRate></Resource></Resources>\
                <Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT16H0M0S</Work>\
                <ActualCost>7000</ActualCost></Assignment></Assignments></Project>"
            )
        };
        let read = |by_hand, done| {
            let i = crate::import(crate::Format::Mspdi, xml(by_hand, done).as_bytes()).unwrap();
            let a = crate::model::schedule(&i.project).unwrap().totals;
            let told = i.report.lines.iter().filter(|l| l.feature.to_lowercase().contains("actual cost")).count();
            ((a.actual_cost, a.remaining_cost), i.project.options.actual_costs.spread_cost, told)
        };
        assert_eq!(read(1, 50), ((9_000, 8_000), true, 0));
        assert_eq!(read(0, 100), ((9_000, 0), true, 0));
        // Worked out while in progress: 80.00, and the report says the file's is another.
        assert_eq!(read(0, 50), ((8_000, 8_000), true, 2));
    }
}
