//! Cost rate tables: each resource has five, A to E, as Microsoft Project's, each a list of rates
//! with the day they take effect. An assignment uses one table, A unless changed. The cost of
//! work is each day's work at the rate in force that day ([`crate::tracking`]); a cost per use
//! and a material's rate are the ones in force when the assignment starts.

use serde::{Deserialize, Serialize};

use crate::{Date, ModelError, Project, Resource, ResourceId, ResourceType, TaskId, check_money};

/// The tables, by number.
pub const RATE_TABLES: [&str; 5] = ["A", "B", "C", "D", "E"];
/// The most rates one table holds, as Project.
pub const MAX_TABLE_RATES: usize = 25;

/// A table's rates from a day on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RateRow {
    /// 0 is A, 4 is E.
    pub table: u8,
    /// The first day they are in force; none for a table's first, in force until the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Date>,
    pub standard_rate: i64,
    #[serde(default)]
    pub overtime_rate: i64,
    #[serde(default)]
    pub cost_per_use: i64,
}

/// A table's number from its letter, any case.
pub fn rate_table_from_name(text: &str) -> Result<u8, ModelError> {
    let at = RATE_TABLES.iter().position(|t| t.eq_ignore_ascii_case(text.trim()));
    at.and_then(|i| u8::try_from(i).ok()).ok_or_else(|| ModelError::Invalid(format!("no cost rate table {text}: they are A to E")))
}

pub(crate) fn check_rate_table(table: u8) -> Result<u8, ModelError> {
    if usize::from(table) < RATE_TABLES.len() { Ok(table) } else { Err(ModelError::Invalid("the cost rate tables are A to E".into())) }
}

impl Resource {
    /// Table A's first row: the resource's own rates.
    fn own_rates(&self) -> RateRow {
        RateRow { table: 0, from: None, standard_rate: self.standard_rate, overtime_rate: self.overtime_rate, cost_per_use: self.cost_per_use }
    }

    /// A table's rows in date order; at least the undated first.
    pub fn rate_table(&self, table: u8) -> Vec<RateRow> {
        let mut rows: Vec<RateRow> = self.rates.iter().filter(|r| r.table == table).copied().collect();
        if rows.first().is_none_or(|r| r.from.is_some()) {
            rows.insert(0, if table == 0 { self.own_rates() } else { RateRow { table, ..RateRow::default() } });
        }
        rows
    }

    /// The rates of a table in force on `day`; without one, its first.
    pub fn rates_on(&self, table: u8, day: Option<Date>) -> RateRow {
        let first = if table == 0 { self.own_rates() } else { RateRow { table, ..RateRow::default() } };
        self.rates.iter().rfind(|r| r.table == table && r.from.is_none_or(|f| day.is_some_and(|d| f <= d))).copied().unwrap_or(first)
    }

    /// Whether a table's rates change on any day.
    pub fn rates_change(&self, table: u8) -> bool {
        self.rates.iter().any(|r| r.table == table && r.from.is_some())
    }

    /// Replaces a table: rows in any order, one of them undated, no two from the same day.
    pub fn set_rate_table(&mut self, table: u8, rows: &[RateRow]) -> Result<(), ModelError> {
        check_rate_table(table)?;
        let mut rows: Vec<RateRow> = rows.iter().map(|r| RateRow { table, ..*r }).collect();
        rows.sort_by_key(|r| r.from);
        for n in rows.iter().flat_map(|r| [r.standard_rate, r.overtime_rate, r.cost_per_use]) {
            check_money(n)?;
        }
        if self.kind == ResourceType::Cost {
            return Err(ModelError::Invalid("a cost resource has no rates: its cost is typed on each assignment".into()));
        }
        if self.kind == ResourceType::Material && rows.iter().any(|r| r.overtime_rate != 0) {
            return Err(ModelError::Invalid("a material resource has no overtime rate".into()));
        }
        if rows.first().is_none_or(|r| r.from.is_some()) {
            return Err(ModelError::Invalid("a rate table's first row has no date: it is in force from the beginning".into()));
        }
        let mut others: Vec<RateRow> = self.rates.iter().filter(|r| r.table != table).copied().collect();
        if table == 0 {
            // Its first row is the resource's own.
            let first = rows.remove(0);
            (self.standard_rate, self.overtime_rate, self.cost_per_use) = (first.standard_rate, first.overtime_rate, first.cost_per_use);
        } else if matches!(rows.as_slice(), [only] if *only == RateRow { table, ..RateRow::default() }) {
            rows.clear();
        }
        others.append(&mut rows);
        others.sort_by_key(|r| (r.table, r.from));
        self.rates = others;
        self.check_rates()
    }

    /// Refuses rates no command could have set: for a loaded file.
    pub(crate) fn check_rates(&self) -> Result<(), ModelError> {
        for r in &self.rates {
            check_rate_table(r.table)?;
            for n in [r.standard_rate, r.overtime_rate, r.cost_per_use] {
                check_money(n)?;
            }
        }
        for w in self.rates.windows(2) {
            if let [a, b] = w
                && (a.table, a.from) >= (b.table, b.from)
            {
                return Err(ModelError::Invalid(format!("{}: two rates take effect on the same date; use a different effective date", self.name)));
            }
        }
        for table in 0u8..5 {
            let mut rows = self.rates.iter().filter(|r| r.table == table);
            let undated = rows.next().is_some_and(|r| r.from.is_none());
            // A's first is the resource's own; another table's is its first here.
            if undated == (table == 0) && self.rates.iter().any(|r| r.table == table) {
                return Err(ModelError::Invalid(format!("{}: a rate table needs one first row without a date", self.name)));
            }
            if self.rates.iter().filter(|r| r.table == table).count() + usize::from(table == 0) > MAX_TABLE_RATES {
                return Err(ModelError::Invalid(format!("a rate table holds at most {MAX_TABLE_RATES} rates")));
            }
        }
        Ok(())
    }
}

impl Project {
    /// [`Resource::set_rate_table`]: all of it, or nothing.
    pub fn set_rate_table(&mut self, id: ResourceId, table: u8, rows: &[RateRow]) -> Result<(), ModelError> {
        let mut r = self.resource(id)?.clone();
        r.set_rate_table(table, rows)?;
        *self.resource_mut(id)? = r;
        Ok(())
    }

    /// Sets which of a resource's tables an assignment is costed with.
    pub fn set_assignment_rate_table(&mut self, task: TaskId, resource: ResourceId, table: u8) -> Result<(), ModelError> {
        check_rate_table(table)?;
        let a = self.assignments.iter_mut().find(|a| a.task == task && a.resource == resource);
        a.ok_or_else(|| ModelError::Invalid(format!("resource {resource} is not assigned to task {task}")))?.rate_table = table;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AccrueAt, Progress, Units, schedule};

    fn d(t: &str) -> Date {
        t.parse().unwrap()
    }

    fn row(from: Option<&str>, standard_rate: i64, cost_per_use: i64) -> RateRow {
        RateRow { table: 0, from: from.map(d), standard_rate, overtime_rate: 0, cost_per_use }
    }

    /// Fit runs Monday 5 to Friday 9 January 2026, 40 hours. Ann is £10/h and £5 a use until
    /// Thursday, then £15/h: 24 h × £10 + 16 h × £15 + £5 = £485. On table B, £20/h: £800.
    #[test]
    fn work_costs_the_rate_in_force_that_day() {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let t = p.add_task("Fit", 5 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.resource_mut(ann).unwrap().set_rate_table(0, &[row(Some("2026-01-08"), 1_500, 900), row(None, 1_000, 500)]).unwrap();
        p.assign(t, ann, Some(Units::Work(10_000))).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!((s.totals.cost, p.cost_by_task(Some(&s))[&t]), (48_500, 48_500));
        assert_eq!(p.cost_by_task(None)[&t], 40_500, "without dates, the first rates");

        // Four days done: 24 h at £10, 8 h at £15 and the £5.
        p.set_progress(t, &Progress { percent: Some(80), ..Progress::default() }).unwrap();
        assert_eq!(schedule(&p).unwrap().totals.actual_cost, 24_000 + 12_000 + 500);
        p.resource_mut(ann).unwrap().accrue_at = AccrueAt::End;
        assert_eq!(schedule(&p).unwrap().totals.actual_cost, 500);

        p.resource_mut(ann).unwrap().set_rate_table(1, &[row(None, 2_000, 0)]).unwrap();
        p.set_assignment_rate_table(t, ann, 1).unwrap();
        assert_eq!(schedule(&p).unwrap().totals.cost, 80_000);
        // A table never filled in costs nothing.
        p.set_assignment_rate_table(t, ann, 4).unwrap();
        assert_eq!(schedule(&p).unwrap().totals.cost, 0);
        assert!(p.set_assignment_rate_table(t, ann, 5).is_err());
    }

    #[test]
    fn tables_refuse_what_project_does() {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let r = p.resource_mut(ann).unwrap();
        for bad in [
            vec![],
            vec![row(Some("2026-01-08"), 1, 0)],
            vec![row(None, 1, 0), row(None, 2, 0)],
            vec![row(None, 1, 0), row(Some("2026-01-08"), 2, 0), row(Some("2026-01-08"), 3, 0)],
            vec![row(None, -1, 0)],
        ] {
            for table in [0, 2] {
                assert!(r.clone().set_rate_table(table, &bad).is_err(), "{table}: {bad:?}");
            }
        }
        let many: Vec<RateRow> =
            (0..26).map(|i| RateRow { from: (i > 0).then(|| d("2026-01-05").add_days(i).unwrap()), ..row(None, 1, 0) }).collect();
        assert!(r.clone().set_rate_table(3, &many).is_err());
        r.set_rate_table(3, &many[..25]).unwrap();
        assert_eq!((r.rate_table(3).len(), r.rate_table(4).len()), (25, 1));
        // Emptied again, nothing is kept.
        r.set_rate_table(3, &[row(None, 0, 0)]).unwrap();
        assert!(r.rates.is_empty());
    }
}
