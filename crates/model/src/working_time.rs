//! Working times (a from–to stretch of a day, in whole minutes since midnight) and the project
//! options that turn hours into days, weeks and months.
//!
//! The scheduler counts working time in minutes on the calendar's working times; the options only
//! convert days, weeks and months to minutes.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Date, ModelError, TaskType};

/// Minutes in a day: a working time ends at most here (24:00).
pub const MINUTES_IN_DAY: u16 = 1440;
/// Most working times one day holds. ponytail: a bound for hostile input, not a parity limit.
pub const MAX_WORKING_TIMES: usize = 10;

/// One stretch of working time in a day, `from` up to `to`, in minutes since midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct WorkingTime {
    pub from: u16,
    pub to: u16,
}

/// Microsoft Project's Standard calendar day: 8:00–12:00 and 13:00–17:00.
pub const DEFAULT_WORKING_TIMES: [WorkingTime; 2] = [WorkingTime { from: 8 * 60, to: 12 * 60 }, WorkingTime { from: 13 * 60, to: 17 * 60 }];

impl WorkingTime {
    /// A working time from `from` to `to` (minutes since midnight), refused unless `from < to <= 24:00`.
    pub fn new(from: u16, to: u16) -> Result<WorkingTime, ModelError> {
        let t = WorkingTime { from, to };
        t.check()?;
        Ok(t)
    }

    fn check(self) -> Result<(), ModelError> {
        if self.to > MINUTES_IN_DAY || self.from >= self.to {
            return Err(ModelError::Invalid(format!(
                "a working time runs from a time to a later one within the day (0:00 to 24:00); not {}–{}",
                clock(self.from),
                clock(self.to)
            )));
        }
        Ok(())
    }

    /// Its length in minutes.
    pub fn minutes(self) -> u32 {
        u32::from(self.to.saturating_sub(self.from))
    }
}

impl fmt::Display for WorkingTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", clock(self.from), clock(self.to))
    }
}

/// `minutes` since midnight as `H:MM` (`8:00`, `24:00`).
pub fn clock(minutes: u16) -> String {
    format!("{}:{:02}", minutes / 60, minutes % 60)
}

/// Reads a time of day: `8:00`, `08:30`, `17` or `24:00`, into minutes since midnight.
pub fn parse_clock(text: &str) -> Result<u16, ModelError> {
    let t = text.trim();
    let bad = || ModelError::Invalid(format!("not a time of day: {:?} (use H:MM, e.g. 8:00 or 17:30)", t.chars().take(20).collect::<String>()));
    let (h, m) = t.split_once(':').unwrap_or((t, "00"));
    let digits = |s: &str, max: usize| !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(h, 2) || !digits(m, 2) || m.len() != 2 {
        return Err(bad());
    }
    let (h, m) = (h.parse::<u16>().map_err(|_| bad())?, m.parse::<u16>().map_err(|_| bad())?);
    let total = h.checked_mul(60).and_then(|h| h.checked_add(m)).ok_or_else(bad)?;
    if m >= 60 || total > MINUTES_IN_DAY {
        return Err(bad());
    }
    Ok(total)
}

/// Reads one working time, `8:00-12:00` (an en dash works too).
pub fn parse_working_time(text: &str) -> Result<WorkingTime, ModelError> {
    let (from, to) = text.split_once(['-', '–']).ok_or_else(|| {
        ModelError::Invalid(format!("not a working time: {:?} (use from-to, e.g. 8:00-12:00)", text.trim().chars().take(30).collect::<String>()))
    })?;
    WorkingTime::new(parse_clock(from)?, parse_clock(to)?)
}

/// Checks a day's working times: each valid, in order, not overlapping, at most [`MAX_WORKING_TIMES`].
pub fn check_working_times(times: &[WorkingTime]) -> Result<(), ModelError> {
    if times.len() > MAX_WORKING_TIMES {
        return Err(ModelError::Invalid(format!("a day holds at most {MAX_WORKING_TIMES} working times")));
    }
    for t in times {
        t.check()?;
    }
    for pair in times.windows(2) {
        if let [a, b] = pair
            && b.from < a.to
        {
            return Err(ModelError::Invalid(format!("working times must be in order and not overlap: {a} then {b}")));
        }
    }
    Ok(())
}

/// Working minutes in a day with these times.
pub fn minutes_of(times: &[WorkingTime]) -> u32 {
    times.iter().map(|t| t.minutes()).sum()
}

/// Project options that convert hours to days, weeks and months for entry and display, as
/// Microsoft Project's Calendar options (they never change the calendar), and what new tasks
/// start as, as its Schedule options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Working minutes in a day (`d`): 480 is 8 hours.
    pub minutes_per_day: u32,
    /// Working minutes in a week (`w`): 2400 is 40 hours.
    pub minutes_per_week: u32,
    /// Working days in a month (`mo`).
    pub days_per_month: u32,
    /// The type new tasks get, as Project's "Default task type" schedule option: Fixed Units
    /// unless changed.
    #[serde(skip_serializing_if = "TaskType::is_fixed_units")]
    pub task_type: TaskType,
    /// Whether new tasks are effort-driven, as Project's "New tasks are effort driven": off
    /// unless changed.
    #[serde(skip_serializing_if = "is_false")]
    pub effort_driven: bool,
    /// Whether new tasks are manually scheduled, as Project's "New tasks created" option: off
    /// unless changed.
    #[serde(skip_serializing_if = "is_false")]
    pub manual: bool,
    /// Whether new tasks' durations are marked as estimates, as Project's "New tasks have
    /// estimated durations": off unless changed.
    #[serde(skip_serializing_if = "is_false")]
    pub estimated: bool,
    /// How work assignment units and Max Units show, as Project's "Show assignment units as a"
    /// schedule option: a percentage (`50%`) unless changed. A file from before it has none.
    #[serde(skip_serializing_if = "UnitsFormat::is_percentage")]
    pub units_format: UnitsFormat,
    /// The unit of a duration or lag typed as a bare number, and of new tasks', as Project's
    /// "Duration is entered in": days unless changed.
    #[serde(skip_serializing_if = "crate::DurationUnit::is_days")]
    pub duration_unit: crate::DurationUnit,
    /// The unit work is shown in, and of work typed as a bare number: "Work is entered in".
    #[serde(skip_serializing_if = "is_hours")]
    pub work_unit: crate::DurationUnit,
    /// How the units of durations and work are written.
    #[serde(skip_serializing_if = "crate::UnitLabels::is_short")]
    pub labels: crate::UnitLabels,
    /// The baseline earned value is measured against, 0 to 10.
    #[serde(skip_serializing_if = "crate::earned::is_zero")]
    pub earned_baseline: u8,
    /// Whether new tasks' earned value is by physical % complete.
    #[serde(skip_serializing_if = "is_false")]
    pub earned_physical: bool,
    /// Tasks with this many days of total slack or fewer are critical, as Project's "Tasks are
    /// critical if slack is less than or equal to": 0 unless changed.
    #[serde(skip_serializing_if = "is_no_slack")]
    pub critical_slack: u32,
    /// Every chain of tasks has a critical path of its own, not only the one to the project's finish.
    #[serde(skip_serializing_if = "is_false")]
    pub multiple_critical: bool,
    /// Links win over constraint dates: Project's "Tasks will always honor their constraint
    /// dates" turned off.
    #[serde(skip_serializing_if = "is_false")]
    pub soft_constraints: bool,
    /// Inserted, moved and deleted tasks join and leave a Finish-to-Start chain (Autolink).
    #[serde(skip_serializing_if = "is_false")]
    pub autolink: bool,
    /// New tasks start no earlier than the day they are made on, not the project's start.
    #[serde(skip_serializing_if = "is_false")]
    pub new_on_today: bool,
    /// The spelling its texts are checked for.
    #[serde(skip_serializing_if = "crate::PlanSpelling::is_automatic")]
    pub spelling: crate::PlanSpelling,
    /// What a new work resource costs an hour, and an hour of overtime, in minor units.
    #[serde(skip_serializing_if = "is_no_money")]
    pub standard_rate: i64,
    #[serde(skip_serializing_if = "is_no_money")]
    pub overtime_rate: i64,
    /// When a new task's fixed cost is spent.
    #[serde(skip_serializing_if = "crate::AccrueAt::is_prorated")]
    pub fixed_cost_accrual: crate::AccrueAt,
    /// What entering progress moves to the status date.
    #[serde(skip_serializing_if = "crate::StatusMoves::is_none")]
    pub status_moves: crate::StatusMoves,
    /// A task in progress is never split to move the rest of it: Project's "Split in-progress
    /// tasks" turned off.
    #[serde(skip_serializing_if = "is_false")]
    pub whole_in_progress: bool,
    /// Whether actual costs are typed or worked out.
    #[serde(skip_serializing_if = "crate::ActualCosts::is_default")]
    pub actual_costs: crate::ActualCosts,
    /// Where weeks and fiscal years start, for the views and the timescale: no date depends on it.
    #[serde(skip_serializing_if = "Periods::is_default")]
    pub periods: Periods,
}

/// Where weeks and fiscal years start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Periods {
    /// 0 Monday to 6 Sunday.
    pub week_start: u8,
    /// The fiscal year's first month, 1 to 12.
    pub fiscal_month: u8,
    /// A fiscal year is named after the year it starts in, not the one it ends in.
    pub fiscal_by_start: bool,
}

impl Default for Periods {
    fn default() -> Self {
        Periods { week_start: 0, fiscal_month: 1, fiscal_by_start: false }
    }
}

impl Periods {
    pub fn is_default(&self) -> bool {
        *self == Periods::default()
    }

    fn check(&self) -> Result<(), ModelError> {
        if self.week_start > 6 || !(1..=12).contains(&self.fiscal_month) {
            return Err(ModelError::Invalid("a week starts on one of its seven days, and a fiscal year in month 1 to 12".into()));
        }
        Ok(())
    }

    /// The first day of `d`'s week.
    pub fn week_of(self, d: Date) -> Date {
        let into = (i64::from(d.weekday()) - i64::from(self.week_start)).rem_euclid(7);
        d.add_days(-into).unwrap_or(d)
    }

    /// The first day of `d`'s fiscal year.
    pub fn year_of(self, d: Date) -> Date {
        let (y, m, _) = d.ymd();
        let month = u32::from(self.fiscal_month);
        Date::from_ymd(if m < month { y.saturating_sub(1) } else { y }, month, 1).unwrap_or(d)
    }

    /// The first day of `d`'s fiscal quarter, and which it is, from 1.
    pub fn quarter_of(self, d: Date) -> (Date, u32) {
        let (y, m, _) = d.ymd();
        let into = (m.saturating_add(12).saturating_sub(u32::from(self.fiscal_month))) % 12;
        let back = into % 3;
        let start = if m > back { Date::from_ymd(y, m - back, 1) } else { Date::from_ymd(y.saturating_sub(1), m + 12 - back, 1) };
        (start.unwrap_or(d), into / 3 + 1)
    }

    /// The name of the fiscal year `d` is in: `2026`, or `FY2027` for one that isn't a calendar year.
    pub fn year_name(self, d: Date) -> String {
        let y = self.year_of(d).ymd().0;
        match self.fiscal_month {
            1 => y.to_string(),
            _ => format!("FY{}", if self.fiscal_by_start { y } else { y.saturating_add(1) }),
        }
    }
}

/// The most days of slack a critical task may have.
pub const MAX_CRITICAL_SLACK: u32 = 9_999;

fn is_no_slack(n: &u32) -> bool {
    *n == 0
}

/// How a work resource's units show and how a bare number typed for them reads, as Microsoft
/// Project's "Show assignment units as a" option ("Change the default unit format for
/// assignments", <https://support.microsoft.com/en-us/office/change-the-default-unit-format-for-assignments-d1490024-3ce2-4552-8327-6c1cb6e7ca07>):
/// a percentage (`50%`, `100%`) or a decimal (`0.5`, `1`). A number typed with `%` is always a
/// percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum UnitsFormat {
    #[default]
    Percentage,
    Decimal,
}

impl UnitsFormat {
    pub const ALL: [UnitsFormat; 2] = [UnitsFormat::Percentage, UnitsFormat::Decimal];
    /// The names, as the option's list shows them.
    pub const NAMES: [&'static str; 2] = ["Percentage", "Decimal"];

    pub fn name(self) -> &'static str {
        match self {
            UnitsFormat::Percentage => "Percentage",
            UnitsFormat::Decimal => "Decimal",
        }
    }

    /// Reads a format by name, any case, or a prefix of one (`dec`).
    pub fn from_name(text: &str) -> Result<UnitsFormat, ModelError> {
        crate::resource::pick(text, &UnitsFormat::ALL, UnitsFormat::name, "units format")
    }

    fn is_percentage(&self) -> bool {
        *self == UnitsFormat::Percentage
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Bounds on the options: a day of 1 to 24 hours, a week of 1 to 168, a month of 1 to 31 days.
pub const MAX_MINUTES_PER_DAY: u32 = 24 * 60;
pub const MAX_MINUTES_PER_WEEK: u32 = 168 * 60;
pub const MAX_DAYS_PER_MONTH: u32 = 31;

impl Default for Options {
    fn default() -> Self {
        Options {
            minutes_per_day: 8 * 60,
            minutes_per_week: 40 * 60,
            days_per_month: 20,
            task_type: TaskType::FixedUnits,
            effort_driven: false,
            estimated: false,
            manual: false,
            units_format: UnitsFormat::Percentage,
            duration_unit: crate::DurationUnit::Days,
            work_unit: crate::DurationUnit::Hours,
            labels: crate::UnitLabels::default(),
            earned_baseline: 0,
            earned_physical: false,
            critical_slack: 0,
            multiple_critical: false,
            soft_constraints: false,
            autolink: false,
            new_on_today: false,
            spelling: crate::PlanSpelling::Automatic,
            standard_rate: 0,
            overtime_rate: 0,
            fixed_cost_accrual: crate::AccrueAt::Prorated,
            status_moves: crate::StatusMoves::default(),
            whole_in_progress: false,
            actual_costs: crate::ActualCosts::default(),
            periods: Periods::default(),
        }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_hours(u: &crate::DurationUnit) -> bool {
    *u == crate::DurationUnit::Hours
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_no_money(n: &i64) -> bool {
    *n == 0
}

impl Options {
    /// A day of duration in working minutes, kept in its bounds (1 to 24 hours) whatever the
    /// options hold, so it is always safe to multiply and divide by.
    pub fn day(&self) -> i64 {
        i64::from(self.minutes_per_day.clamp(60, MAX_MINUTES_PER_DAY))
    }

    /// Refuses options outside their bounds (a day of 1 to 24 hours, a week of 1 to 168, a month of 1 to 31 days).
    pub fn check(&self) -> Result<(), ModelError> {
        let ok = (60..=MAX_MINUTES_PER_DAY).contains(&self.minutes_per_day)
            && (60..=MAX_MINUTES_PER_WEEK).contains(&self.minutes_per_week)
            && (1..=MAX_DAYS_PER_MONTH).contains(&self.days_per_month);
        if self.earned_baseline >= crate::BASELINE_SLOTS {
            return Err(ModelError::Invalid("the earned value baseline is 0 to 10".into()));
        }
        if [self.duration_unit, self.work_unit].iter().any(|u| !crate::DurationUnit::ENTRY.iter().any(|(x, _)| x == u)) {
            return Err(ModelError::Invalid("durations and work are entered in minutes, hours, days, weeks or months".into()));
        }
        self.labels.check()?;
        self.periods.check()?;
        crate::check_money(self.standard_rate)?;
        crate::check_money(self.overtime_rate)?;
        if self.critical_slack > MAX_CRITICAL_SLACK {
            return Err(ModelError::Invalid(format!("the critical slack limit is 0 to {MAX_CRITICAL_SLACK} days")));
        }
        if ok { Ok(()) } else { Err(ModelError::Invalid("hours per day are 1 to 24, hours per week 1 to 168, and days per month 1 to 31".into())) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weeks_and_fiscal_years_start_where_asked() {
        let d = |s: &str| s.parse::<Date>().unwrap();
        // 1 March 2026 is a Sunday.
        let p = Periods { week_start: 6, fiscal_month: 4, fiscal_by_start: false };
        assert_eq!((p.week_of(d("2026-03-01")), p.week_of(d("2026-03-07"))), (d("2026-03-01"), d("2026-03-01")));
        assert_eq!(Periods::default().week_of(d("2026-03-01")), d("2026-02-23"));
        assert_eq!((p.year_of(d("2026-03-31")), p.year_of(d("2026-04-01"))), (d("2025-04-01"), d("2026-04-01")));
        assert_eq!((p.year_name(d("2026-03-31")), p.year_name(d("2026-04-01"))), ("FY2026".into(), "FY2027".into()));
        assert_eq!(Periods { fiscal_by_start: true, ..p }.year_name(d("2026-04-01")), "FY2026");
        assert_eq!(p.quarter_of(d("2026-02-10")), (d("2026-01-01"), 4));
        assert_eq!(Periods { fiscal_month: 11, ..p }.quarter_of(d("2026-01-10")), (d("2025-11-01"), 1));
        assert_eq!(Periods::default().quarter_of(d("2026-12-31")), (d("2026-10-01"), 4));
        assert!(Periods { fiscal_month: 0, ..p }.check().is_err() && Periods { week_start: 7, ..p }.check().is_err());
    }

    #[test]
    fn clock_times_parse_and_print() {
        assert_eq!(parse_clock("8:00").unwrap(), 480);
        assert_eq!(parse_clock(" 08:30 ").unwrap(), 510);
        assert_eq!(parse_clock("17").unwrap(), 1020);
        assert_eq!(parse_clock("24:00").unwrap(), 1440);
        for bad in ["", "24:01", "8:60", "8:5", "-1:00", "8:00:00", "x", "999:00", "65535:00", "8 :00", "+8:00"] {
            assert!(parse_clock(bad).is_err(), "{bad}");
        }
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(1440), "24:00");
        let t = parse_working_time("13:00–17:00").unwrap();
        assert_eq!(t, WorkingTime { from: 780, to: 1020 });
        assert_eq!(t.to_string(), "13:00-17:00");
        assert_eq!(parse_working_time(&t.to_string()).unwrap(), t);
        assert!(parse_working_time("12:00-8:00").is_err());
        assert!(parse_working_time("8:00-8:00").is_err());
        assert!(parse_working_time("8:00").is_err());
    }

    #[test]
    fn a_day_s_working_times_are_in_order_without_overlap() {
        check_working_times(&DEFAULT_WORKING_TIMES).unwrap();
        assert_eq!(minutes_of(&DEFAULT_WORKING_TIMES), 480);
        check_working_times(&[]).unwrap();
        let t = |a, b| WorkingTime { from: a, to: b };
        // Touching is fine; overlapping, out of order, backwards or past midnight is not.
        check_working_times(&[t(0, 720), t(720, 1440)]).unwrap();
        assert!(check_working_times(&[t(480, 780), t(720, 1020)]).is_err());
        assert!(check_working_times(&[t(780, 1020), t(480, 720)]).is_err());
        assert!(check_working_times(&[t(720, 480)]).is_err());
        assert!(check_working_times(&[t(1000, 1500)]).is_err());
        let many: Vec<WorkingTime> = (0..=MAX_WORKING_TIMES as u16).map(|i| t(i * 10, i * 10 + 5)).collect();
        assert!(check_working_times(&many).is_err());
    }

    #[test]
    fn options_default_to_8_40_20_and_are_bounded() {
        let o = Options::default();
        assert_eq!((o.minutes_per_day, o.minutes_per_week, o.days_per_month), (480, 2400, 20));
        o.check().unwrap();
        assert!(Options { minutes_per_day: 0, ..o }.check().is_err());
        assert!(Options { minutes_per_week: MAX_MINUTES_PER_WEEK + 1, ..o }.check().is_err());
        assert!(Options { days_per_month: 0, ..o }.check().is_err());
    }

    proptest::proptest! {
        #[test]
        fn working_time_text_never_panics(s in "\\PC{0,30}") {
            if let Ok(t) = parse_working_time(&s) {
                proptest::prop_assert_eq!(parse_working_time(&t.to_string()).ok(), Some(t));
            }
        }
    }
}
