//! Progress records: what the plan said of itself on a status date, kept when the owner asks. One
//! for each status date. Unlike progress by day ([`crate::progress_by_day`]) a record never changes
//! with the plan: together they show how the forecast moved. The scheduler doesn't read them.
//!
//! A record holds only the tasks whose figures aren't as in the one before, so a long plan
//! recorded each week stays small. Records are shared, not copied, by the undo history.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::details::one_line;
use crate::{Amounts, Date, EarnedValue, ModelError, Moment, Project, TaskId, schedule};

/// Most progress records a plan keeps.
pub const MAX_RECORDS: usize = 500;
/// Most task rows they hold together.
pub const MAX_RECORD_ROWS: usize = 500_000;
/// Most of a task's name a record keeps.
const MAX_RECORDED_NAME: usize = 255;

/// The figures of a task, or of the whole project, on the day. Work in minutes, money in minor units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recorded {
    #[serde(default, skip_serializing_if = "crate::earned::is_zero")]
    pub percent_complete: u8,
    pub start: Moment,
    pub finish: Moment,
    #[serde(default, skip_serializing_if = "none")]
    pub work: i64,
    #[serde(default, skip_serializing_if = "none")]
    pub actual_work: i64,
    #[serde(default, skip_serializing_if = "none")]
    pub cost: i64,
    #[serde(default, skip_serializing_if = "none")]
    pub actual_cost: i64,
    /// What of it was spent by the status date: earned value's own.
    #[serde(default, skip_serializing_if = "none")]
    pub actual_to_date: i64,
    /// Earned value against the baseline the options named then.
    #[serde(default, skip_serializing_if = "none")]
    pub planned_value: i64,
    #[serde(default, skip_serializing_if = "none")]
    pub earned_value: i64,
    #[serde(default, skip_serializing_if = "none")]
    pub budget: i64,
}

fn none(n: &i64) -> bool {
    *n == 0
}

impl Recorded {
    fn of(percent_complete: u8, (start, finish): (Moment, Moment), a: &Amounts, v: &EarnedValue) -> Recorded {
        Recorded {
            percent_complete,
            start,
            finish,
            work: a.work,
            actual_work: a.actual_work,
            cost: a.cost,
            actual_cost: a.actual_cost,
            actual_to_date: v.actual,
            planned_value: v.planned,
            earned_value: v.earned,
            budget: v.budget,
        }
    }

    /// Its earned value figures, for the variances and indices they give.
    pub fn earned(&self) -> EarnedValue {
        EarnedValue { planned: self.planned_value, earned: self.earned_value, actual: self.actual_to_date, budget: self.budget }
    }
}

/// A task as a record has it: its name then, as it may be renamed or deleted since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedTask {
    pub name: String,
    #[serde(flatten)]
    pub figures: Recorded,
}

/// What the plan said on one status date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProgressRecord {
    pub date: Date,
    pub total: Recorded,
    /// The tasks not as in the record before, or new since.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    tasks: BTreeMap<TaskId, RecordedTask>,
    /// The tasks in the record before that the plan no longer had, or no longer counted.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    gone: BTreeSet<TaskId>,
}

type Tasks = BTreeMap<TaskId, RecordedTask>;

impl Recorded {
    /// Every amount of money in it, for a currency with other decimal places.
    pub(crate) fn money(&mut self) -> [&mut i64; 6] {
        [&mut self.cost, &mut self.actual_cost, &mut self.actual_to_date, &mut self.planned_value, &mut self.earned_value, &mut self.budget]
    }
}

impl ProgressRecord {
    /// Every task's figures it holds, and the whole project's.
    pub(crate) fn figures_mut(&mut self) -> impl Iterator<Item = &mut Recorded> {
        std::iter::once(&mut self.total).chain(self.tasks.values_mut().map(|t| &mut t.figures))
    }

    fn rows(&self) -> usize {
        self.tasks.len().saturating_add(self.gone.len())
    }

    /// `all` its tasks, kept as what isn't in `before`.
    fn since(date: Date, total: Recorded, before: &Tasks, all: &Tasks) -> ProgressRecord {
        let tasks = all.iter().filter(|(id, t)| before.get(id) != Some(t)).map(|(id, t)| (*id, t.clone())).collect();
        let gone = before.keys().filter(|id| !all.contains_key(id)).copied().collect();
        ProgressRecord { date, total, tasks, gone }
    }
}

impl Project {
    /// The progress records, the earliest first.
    pub fn records(&self) -> impl ExactSizeIterator<Item = &ProgressRecord> + DoubleEndedIterator {
        self.progress_records.iter().map(Arc::as_ref)
    }

    pub fn has_record(&self, date: Date) -> bool {
        self.progress_records.iter().any(|r| r.date == date)
    }

    /// Every task as the record of `date` has it, or the last before it: those that aren't in the
    /// plan any more too. Empty before the first.
    pub fn recorded(&self, date: Date) -> BTreeMap<TaskId, RecordedTask> {
        self.recorded_in(self.progress_records.partition_point(|r| r.date <= date))
    }

    /// The tasks as the first `count` records leave them.
    fn recorded_in(&self, count: usize) -> Tasks {
        let mut out = Tasks::new();
        for r in self.progress_records.iter().take(count) {
            out.retain(|id, _| !r.gone.contains(id));
            out.extend(r.tasks.iter().map(|(id, t)| (*id, t.clone())));
        }
        out
    }

    /// Keeps the plan's figures as they are, for the status date; in place of the record it has.
    pub fn record_progress(&mut self) -> Result<(), ModelError> {
        let date = self.status_date.ok_or_else(|| ModelError::Invalid("set a status date first: a progress record is for one".into()))?;
        if !self.has_record(date) && self.progress_records.len() >= MAX_RECORDS {
            return Err(ModelError::Invalid(format!("a plan keeps at most {MAX_RECORDS} progress records; delete some old ones first")));
        }
        let s = schedule(self)?;
        let whole = s.project.as_ref().ok_or_else(|| ModelError::Invalid("the plan has no tasks to record the progress of".into()))?;
        let (earned, all) = self.earned_value(&s, date);
        let total = Recorded::of(whole.percent_complete, (whole.start_at, whole.finish_at), &s.totals, &all);
        let inactive = self.inactive_tasks();
        let each = self.tasks.iter().filter(|t| !inactive.contains(&t.id)).filter_map(|t| {
            let d = s.tasks.get(&t.id)?;
            let v = earned.get(&t.id).copied().unwrap_or_default();
            // Cleaned again: the cut can leave a space at its end.
            let name = one_line(&one_line(&t.name).chars().take(MAX_RECORDED_NAME).collect::<String>());
            Some((t.id, RecordedTask { name, figures: Recorded::of(d.percent_complete, (d.start_at, d.finish_at), &d.amounts, &v) }))
        });
        let tasks = each.collect();
        self.put_record(date, Some((total, tasks)))
    }

    pub fn delete_record(&mut self, date: Date) -> Result<(), ModelError> {
        if !self.has_record(date) {
            return Err(ModelError::Invalid(format!("there is no progress record for {date}")));
        }
        self.put_record(date, None)
    }

    /// Puts a record at `date`, or takes the one there away; the one after it stays as it was.
    fn put_record(&mut self, date: Date, new: Option<(Recorded, Tasks)>) -> Result<(), ModelError> {
        let at = self.progress_records.partition_point(|r| r.date < date);
        let next = at.saturating_add(usize::from(self.has_record(date)));
        let mut before = self.recorded_in(at);
        // In full, before what it is counted from changes.
        let after = self.progress_records.get(next).map(|r| (r.date, r.total, self.recorded_in(next.saturating_add(1))));
        let mut put = Vec::new();
        if let Some((total, tasks)) = new {
            put.push(Arc::new(ProgressRecord::since(date, total, &before, &tasks)));
            before = tasks;
        }
        let end = next.saturating_add(usize::from(after.is_some()));
        put.extend(after.map(|(date, total, tasks)| Arc::new(ProgressRecord::since(date, total, &before, &tasks))));
        let was = self.progress_records.clone();
        self.progress_records.splice(at..end, put);
        self.check_rows().inspect_err(|_| self.progress_records = was)
    }

    fn check_rows(&self) -> Result<(), ModelError> {
        let rows = self.progress_records.iter().fold(0usize, |sum, r| sum.saturating_add(r.rows()));
        if rows > MAX_RECORD_ROWS {
            return Err(ModelError::Invalid(format!(
                "the progress records would hold more than {MAX_RECORD_ROWS} tasks' figures; delete some old ones first"
            )));
        }
        Ok(())
    }

    /// Refuses records no command could have made: for a loaded file.
    pub(crate) fn check_records(&self) -> Result<(), ModelError> {
        let bad = |what: &str| Err(ModelError::Invalid(format!("the progress records {what}")));
        if self.progress_records.len() > MAX_RECORDS {
            return bad(&format!("are more than {MAX_RECORDS}"));
        }
        if !self.progress_records.is_sorted_by(|a, b| a.date < b.date) {
            return bad("aren't one a day in order");
        }
        let sane = |f: &Recorded| f.percent_complete <= 100 && f.start.minute <= 1_440 && f.finish.minute <= 1_440;
        for r in self.records() {
            if !sane(&r.total) || r.tasks.values().any(|t| !sane(&t.figures)) {
                return bad(&format!("have figures out of range on {}", r.date));
            }
            if r.tasks.values().any(|t| t.name.chars().count() > MAX_RECORDED_NAME || one_line(&t.name) != t.name) {
                return bad(&format!("have a name that isn't one on {}", r.date));
            }
            if r.tasks.keys().any(|id| r.gone.contains(id)) {
                return bad(&format!("have a task both there and gone on {}", r.date));
            }
        }
        self.check_rows()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Progress;

    fn day(n: u32) -> Date {
        format!("2026-01-{n:02}").parse().unwrap()
    }

    /// Dig and Pour, 4 days each and 40.00, with a baseline.
    fn plan() -> (Project, [TaskId; 2]) {
        let mut p = Project::new("t", day(5));
        let ids = ["Dig", "Pour"].map(|n| p.add_task(n, 4 * 480).unwrap());
        ids.iter().for_each(|id| p.set_fixed_cost(*id, 4_000).unwrap());
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        (p, ids)
    }

    fn record(p: &mut Project, n: u32, id: TaskId, percent: i64) {
        p.status_date = Some(day(n));
        p.set_progress(id, &Progress { percent: Some(percent), ..Progress::default() }).unwrap();
        p.record_progress().unwrap();
    }

    #[test]
    fn a_record_keeps_what_the_plan_said_then() {
        let (mut p, [dig, pour]) = plan();
        assert!(p.record_progress().is_err(), "no status date");
        record(&mut p, 5, dig, 25);
        record(&mut p, 6, dig, 50);
        p.set_duration(dig, 8 * 480, crate::DurationUnit::Days).unwrap();
        let first = p.recorded(day(5));
        assert_eq!((first[&dig].figures.percent_complete, first[&dig].figures.finish.date), (25, day(8)));
        assert_eq!(
            p.records().map(|r| (r.tasks.len(), r.total.earned_value)).collect::<Vec<_>>(),
            [(2, 1_000), (2, 2_000)],
            "planned value moves too"
        );
        assert_eq!(p.recorded(day(9)), p.recorded(day(6)));
        assert!(p.recorded(day(4)).is_empty() && first[&pour].name == "Pour");
    }

    #[test]
    fn one_a_date_and_a_deleted_task_stays_in_the_old_ones() {
        let (mut p, [dig, pour]) = plan();
        record(&mut p, 5, dig, 25);
        record(&mut p, 5, dig, 20);
        assert_eq!((p.records().len(), p.recorded(day(5))[&dig].figures.percent_complete), (1, 20));
        p.delete_tasks(&[pour]).unwrap();
        record(&mut p, 7, dig, 75);
        assert!(p.recorded(day(6)).contains_key(&pour) && !p.recorded(day(7)).contains_key(&pour));
        p.check_records().unwrap();
        assert!(p.delete_record(day(6)).is_err());
    }

    /// 60% of ten days is done, 60,000 of cost, but only four days of it by the status date.
    #[test]
    fn a_record_earns_against_what_was_spent_by_then() {
        let mut p = Project::new("t", day(5));
        let dig = p.add_task("Dig", 4_800).unwrap();
        p.set_fixed_cost(dig, 100_000).unwrap();
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        record(&mut p, 8, dig, 60);
        let total = p.records().next().unwrap().total;
        assert_eq!((total.actual_cost, total.earned().actual, total.earned().earned), (60_000, 40_000, 40_000));
        assert_eq!(total.earned(), p.earned_value(&schedule(&p).unwrap(), day(8)).1);
        // In yen it is as many whole ones.
        p.set_currency(crate::Currency::new("JPY", None, None).unwrap()).unwrap();
        let yen = p.records().next().unwrap().total;
        assert_eq!((yen.actual_cost, yen.earned().earned, p.recorded(day(8))[&dig].figures.budget), (600, 400, 1_000));
        assert_eq!(p.tasks[0].baselines[0].cost, 1_000);
    }

    #[test]
    fn a_record_too_many_leaves_those_there_were() {
        let (mut p, [dig, _]) = plan();
        record(&mut p, 5, dig, 25);
        let task = p.recorded(day(5))[&dig].clone();
        let full: Tasks = (0..MAX_RECORD_ROWS).map(|n| (TaskId(u32::try_from(n).unwrap()), task.clone())).collect();
        let total = p.records().next().unwrap().total;
        let before = p.progress_records.clone();
        assert!(p.put_record(day(6), Some((total, full))).is_err());
        assert_eq!(p.progress_records, before);
    }

    /// An imported name can be longer than one typed.
    #[test]
    fn a_long_name_is_cut_to_one_that_loads() {
        let (mut p, [dig, _]) = plan();
        p.task_mut(dig).unwrap().name = format!("{} {}", "a".repeat(254), "b".repeat(20));
        record(&mut p, 5, dig, 25);
        p.check_records().unwrap();
        assert_eq!(p.recorded(day(5))[&dig].name, "a".repeat(254));
    }

    #[test]
    fn records_no_command_made_are_refused() {
        let (mut p, [dig, _]) = plan();
        record(&mut p, 5, dig, 25);
        record(&mut p, 6, dig, 50);
        p.check_records().unwrap();
        let hostile = |f: &dyn Fn(&mut Vec<Arc<ProgressRecord>>)| {
            let mut p = p.clone();
            f(&mut p.progress_records);
            p.check_records()
        };
        assert!(hostile(&|r| r.reverse()).is_err());
        assert!(hostile(&|r| *r = vec![r[0].clone(); 2]).is_err());
        assert!(hostile(&|r| Arc::make_mut(&mut r[0]).total.percent_complete = 101).is_err());
        assert!(hostile(&|r| Arc::make_mut(&mut r[0]).tasks.get_mut(&dig).unwrap().name = "a\nb".into()).is_err());
        assert!(
            hostile(&|r| {
                _ = Arc::make_mut(&mut r[1]).gone.insert(dig);
            })
            .is_err()
        );
    }

    proptest::proptest! {
        /// However records are made, replaced and deleted, each of the others reads as it did.
        #[test]
        fn a_change_to_one_record_leaves_the_others(steps in proptest::collection::vec((5u32..12, 0usize..3, 0i64..=100, 0u8..6), 1..14)) {
            let (mut p, _) = plan();
            let mut expected: BTreeMap<Date, Tasks> = BTreeMap::new();
            for (n, row, percent, kind) in steps {
                let date = day(n);
                match kind {
                    0 => {
                        proptest::prop_assert_eq!(p.delete_record(date).is_ok(), expected.remove(&date).is_some());
                    }
                    1 if p.tasks.len() > 1 => p.delete_tasks(&[p.tasks[0].id]).unwrap(),
                    2 => drop(p.add_task("More", 480).unwrap()),
                    _ => {
                        let id = p.tasks[row % p.tasks.len()].id;
                        record(&mut p, n, id, percent);
                        expected.insert(date, p.recorded(date));
                    }
                }
                p.check_records().unwrap();
                proptest::prop_assert_eq!(p.records().map(|r| r.date).collect::<Vec<_>>(), expected.keys().copied().collect::<Vec<_>>());
                for (date, tasks) in &expected {
                    proptest::prop_assert_eq!(&p.recorded(*date), tasks);
                }
            }
        }
    }
}
