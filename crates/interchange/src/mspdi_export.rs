//! Microsoft Project XML (MSPDI) export, by Microsoft's published schema documentation
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/project-element>), in the order
//! its schema (`mspdi_pj12.xsd`) gives each element's children.
//!
//! Everything the project holds is written, in exactly the conventions the importer reads
//! ([`crate::mspdi`]), so a file exported and imported again is the same project and exports
//! byte for byte the same:
//!
//! - The project's name (`Title`), start, hours per day and week, days per month, default task
//!   type, whether new tasks are effort-driven, and its currency (`CurrencyCode`,
//!   `CurrencySymbol`, `CurrencyDigits`).
//! - The base calendars, the project calendar first: their seven weekdays (`DayType` 1 Sunday …
//!   7 Saturday) with their working times, their work weeks, and their exceptions: each named
//!   one with its recurrence, and single days as a run of days with the same times to an
//!   `Exception` (daily, `Type` 1). A `ToTime` of midnight is the end of the day.
//! - Each task with its Unique ID as `UID` and its row as `ID`: name, outline level, duration
//!   (an `xs:duration` of working time, `PT16H0M0S`) in its unit (`DurationFormat` 3 m, 5 h,
//!   7 d, 9 w, 11 mo), task type, effort-driven, fixed cost (every cost is in hundredths of the currency, every rate a plain amount),
//!   constraint and its date, deadline, priority (0 to 1,000), leveling delay (`LevelingDelay`
//!   in tenths of a minute, as MSPDI's other spans and Project Server's `ASSN_LEVELING_DELAY`,
//!   shown in days), and its links (`PredecessorLink`: `Type` 0 FF, 1 FS,
//!   2 SF, 3 SS; `LinkLag` in tenths of a minute; `LagFormat` the lag's unit). ProjectCraft's own
//!   computed Start, Finish, total slack (tenths of a minute), critical, summary and cost are
//!   written too, for the program that reads the file; the importer recomputes them.
//! - Tracking: the project's `StatusDate`; each task's `Milestone` (its mark, or a duration of 0),
//!   `ActualStart`, `ActualFinish`, `ActualDuration` and `RemainingDuration` as entered (a
//!   summary's rolled up), its `PercentComplete`, `ActualCost` and `ActualWork` as worked out,
//!   and its `Baseline`s (`Number` 0 to 10, start, finish, duration, work, cost). A Milestone
//!   mark and when each baseline was saved, which the schema has no field for, go in a task
//!   custom field of ProjectCraft's own (the last text field not in use, aliased `ProjectCraft`: [`crate::mspdi::own`]),
//!   defined only when some task has a value.
//! - Each resource with its Unique ID and row: name, type (`Type` 0 material, 1 work; a cost
//!   resource is `IsCostResource`), initials, group, material label, Max Units (`1` is 100%),
//!   rates per hour (per unit of a material's label) and cost per use as decimal amounts, Accrue
//!   At (1 start, 2 end, 3 prorated), and a work resource's own calendar (based on the project
//!   calendar; only the weekdays that differ from it, and its own exceptions).
//! - Each assignment: units (`0.5` is 50%; a material's quantity of its label), work, a cost
//!   resource's amount as its `Cost`, its actual cost and work as worked out, and its baselines.
//!   A material's work is its quantity written as hours (`PT2H0M0S` is 2 of its label).
//!
//! A material used at a rate (`2 tons/d`) has no field in the published schema: it is written as
//! the quantity it uses over its task, which is how it imports. The task sheet's columns and the
//! assignment units format are views, not part of the plan, and are not written.
//!
//! Nothing comes from the clock: the same project and schedule give the same bytes.

use std::fmt::Write as _;

use crate::custom;
use crate::model::{
    AccrueAt, CalendarException, Constraint, ConstraintDate, DayItem, DurationUnit, LinkKind, MINUTES_IN_DAY, Moment, Nth, Outline, Project,
    Recurrence, Resource, ResourceCalendar, ResourceType, Rules, Schedule, TaskDates, TaskType, Units, WorkWeek, WorkingTime, assignment_work,
};
use crate::model::{CustomField, FieldKind, FieldTable, FieldValue, FieldValues};
use crate::mspdi::{NAMESPACE, own};

/// The schema version written: Project 2007's, the one Microsoft documents.
const SAVE_VERSION: u32 = 12;
/// What the importer names a project whose file gives no title.
const UNNAMED: &str = "Imported project";
/// A day's start and end when it has no working time to take them from: 8:00 and 17:00.
const DAY_START: u16 = 8 * 60;
const DAY_END: u16 = 17 * 60;

/// The project as Microsoft Project XML, with `schedule`'s dates when there is one.
pub(crate) fn export(p: &Project, schedule: Option<&Schedule>) -> String {
    let mut w = Writer::default();
    w.out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    let _ = writeln!(w.out, "<Project xmlns=\"{NAMESPACE}\">");
    w.depth = 1;
    project_fields(&mut w, p, schedule);
    let own = own_values(p);
    definitions(&mut w, p, &own);
    calendars(&mut w, p);
    tasks(&mut w, p, schedule, &own);
    resources(&mut w, p, schedule);
    assignments(&mut w, p, schedule);
    w.out.push_str("</Project>\n");
    w.out
}

/// Builds the file a line an element, two spaces an indent.
#[derive(Default)]
struct Writer {
    out: String,
    depth: usize,
}

impl Writer {
    fn indent(&mut self) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
    }

    fn open(&mut self, name: &str) {
        self.indent();
        let _ = writeln!(self.out, "<{name}>");
        self.depth += 1;
    }

    fn close(&mut self, name: &str) {
        self.depth = self.depth.saturating_sub(1);
        self.indent();
        let _ = writeln!(self.out, "</{name}>");
    }

    /// An element holding `value`, escaped.
    fn field(&mut self, name: &str, value: impl std::fmt::Display) {
        self.indent();
        let _ = write!(self.out, "<{name}>");
        let _ = write!(Escaped(&mut self.out), "{value}");
        let _ = writeln!(self.out, "</{name}>");
    }

    fn flag(&mut self, name: &str, on: bool) {
        self.field(name, u8::from(on));
    }
}

/// Escapes what is written through it as XML text: `&`, `<`, `>`, quotes, and a carriage return
/// (which a reader would otherwise fold into a line feed); characters XML 1.0 can't hold at all
/// (most control characters, U+FFFE and U+FFFF) are left out.
pub(crate) struct Escaped<'a>(pub &'a mut String);

impl std::fmt::Write for Escaped<'_> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for c in s.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                '\'' => self.0.push_str("&apos;"),
                '\r' => self.0.push_str("&#13;"),
                '\t' | '\n' => self.0.push(c),
                c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
                c => self.0.push(c),
            }
        }
        Ok(())
    }
}

/// Text as the importer reads it back: trimmed, without characters XML can't hold.
pub(crate) fn text(s: &str) -> String {
    s.chars()
        .filter(|c| !((*c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r')) && *c != '\u{FFFE}' && *c != '\u{FFFF}')
        .collect::<String>()
        .trim()
        .to_owned()
}

/// `2026-11-02T08:00:00`; minute 1440 is the end of the day, `T24:00:00`.
pub(crate) fn date_time(m: Moment) -> String {
    format!("{}T{:02}:{:02}:00", m.date, m.minute / 60, m.minute % 60)
}

/// `08:00:00`; the end of the day is midnight, `00:00:00`, as Project writes it.
fn clock(minute: u16) -> String {
    let m = if minute >= MINUTES_IN_DAY { 0 } else { minute };
    format!("{:02}:{:02}:00", m / 60, m % 60)
}

/// Working minutes as an `xs:duration` in hours and minutes: `PT16H0M0S`, `-PT1H30M0S`.
pub(crate) fn duration(minutes: i64) -> String {
    let sign = if minutes < 0 { "-" } else { "" };
    let m = minutes.unsigned_abs();
    format!("{sign}PT{}H{}M0S", m / 60, m % 60)
}

/// `value` in units of `10^-places` as a decimal: `4237` at 2 places is `42.37`. Trailing zeros
/// of the fraction are kept when `keep`, else dropped with the point (`1.5`, `1`).
fn decimal(value: i64, places: u32, keep: bool) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let v = value.unsigned_abs();
    let scale = 10u64.checked_pow(places).unwrap_or(1);
    let (whole, frac) = (v / scale, v % scale);
    if places == 0 || scale == 1 {
        return format!("{sign}{v}");
    }
    let mut f = format!("{frac:0width$}", width = places as usize);
    if !keep {
        f = f.trim_end_matches('0').to_owned();
    }
    if f.is_empty() { format!("{sign}{whole}") } else { format!("{sign}{whole}.{f}") }
}

/// An amount of a currency with `digits` places as Project's XML writes a cost: in hundredths of
/// the currency (£250.00 is `25000`), whatever its places. Rates are plain amounts ([`decimal`]).
pub(crate) fn cost(value: i64, digits: u32) -> String {
    match digits.checked_sub(2) {
        Some(finer) => decimal(value, finer, false),
        None => decimal(value.saturating_mul(10i64.pow(2 - digits)), 0, false),
    }
}

/// The `DurationFormat` and `LagFormat` code of a unit.
pub(crate) fn format_code(unit: DurationUnit) -> u8 {
    match unit {
        DurationUnit::Minutes => 3,
        DurationUnit::Hours => 5,
        DurationUnit::Days => 7,
        DurationUnit::Weeks => 9,
        DurationUnit::Months => 11,
        DurationUnit::ElapsedMinutes => 4,
        DurationUnit::ElapsedHours => 6,
        DurationUnit::ElapsedDays => 8,
        DurationUnit::ElapsedWeeks => 10,
        DurationUnit::ElapsedMonths => 12,
        DurationUnit::Percent => 19,
        DurationUnit::ElapsedPercent => 20,
    }
}

fn task_type_code(t: TaskType) -> u8 {
    match t {
        TaskType::FixedUnits => 0,
        TaskType::FixedDuration => 1,
        TaskType::FixedWork => 2,
    }
}

/// The first and last working minute of a day of the project calendar (8:00 and 17:00 on a day
/// off), to give a constraint or deadline the time of day Project gives it.
fn day_bounds(p: &Project, d: crate::model::Date) -> (u16, u16) {
    let times = p.calendar.times_on(d);
    (times.first().map_or(DAY_START, |t| t.from), times.last().map_or(DAY_END, |t| t.to))
}

fn project_fields(w: &mut Writer, p: &Project, schedule: Option<&Schedule>) {
    // In Microsoft Project's own order, here and in every element: it reads them wrongly in another.
    w.field("SaveVersion", SAVE_VERSION);
    let name = text(&p.name);
    w.field("Title", if name.is_empty() { UNNAMED } else { name.as_str() });
    let d = &p.properties;
    for (name, value) in [("Subject", &d.subject), ("Category", &d.category), ("Company", &d.company), ("Manager", &d.manager), ("Author", &d.author)]
    {
        if !value.is_empty() {
            w.field(name, text(value));
        }
    }
    w.flag("ScheduleFromStart", p.finish.is_none());
    let (from, _) = day_bounds(p, p.start);
    w.field("StartDate", date_time(Moment { date: p.start, minute: from }));
    // Entered, when the project is scheduled from it.
    if let Some(finish) = p.finish.or(schedule.map(|s| s.finish)) {
        let (_, to) = day_bounds(p, finish);
        w.field("FinishDate", date_time(Moment { date: finish, minute: to }));
    }
    let periods = p.options.periods;
    if periods.fiscal_month != 1 {
        w.field("FYStartDate", periods.fiscal_month);
    }
    if p.options.critical_slack > 0 {
        w.field("CriticalSlackLimit", p.options.critical_slack);
    }
    w.field("CurrencyDigits", p.currency.digits);
    w.field("CurrencySymbol", &p.currency.symbol);
    w.field("CurrencyCode", &p.currency.code);
    let position = crate::model::SymbolPosition::ALL.iter().position(|x| *x == p.currency.position).unwrap_or(0);
    if position > 0 {
        w.field("CurrencySymbolPosition", position);
    }
    w.field("CalendarUID", p.calendar_id);
    w.field("MinutesPerDay", p.options.minutes_per_day);
    w.field("MinutesPerWeek", p.options.minutes_per_week);
    w.field("DaysPerMonth", p.options.days_per_month);
    w.field("DefaultTaskType", task_type_code(p.options.task_type));
    if p.options.fixed_cost_accrual != AccrueAt::Prorated {
        w.field("DefaultFixedCostAccrual", accrue_code(p.options.fixed_cost_accrual));
    }
    for (name, rate) in [("DefaultStandardRate", p.options.standard_rate), ("DefaultOvertimeRate", p.options.overtime_rate)] {
        if rate > 0 {
            w.field(name, decimal(rate, p.currency.digits, true));
        }
    }
    if !p.options.duration_unit.is_days() {
        w.field("DurationFormat", format_code(p.options.duration_unit));
    }
    // Minutes to months are 1 to 5; 2, hours, unless it says otherwise.
    if let Some(i) = DurationUnit::ENTRY.iter().position(|(u, _)| *u == p.options.work_unit).filter(|_| p.options.work_unit != DurationUnit::Hours) {
        w.field("WorkFormat", i + 1);
    }
    let c = p.options.actual_costs;
    if c.by_hand {
        w.flag("EditableActualCosts", true);
    }
    // The other way round from its name: 0 is Microsoft Project's own default, constraints honoured.
    w.flag("HonorConstraints", p.options.soft_constraints);
    if p.options.multiple_critical {
        w.flag("MultipleCriticalPaths", true);
    }
    w.flag("NewTasksEffortDriven", p.options.effort_driven);
    w.flag("NewTasksEstimated", p.options.estimated);
    if p.options.whole_in_progress {
        w.flag("SplitsInProgressTasks", false);
    }
    for (name, on) in [("SpreadActualCost", c.spread_cost), ("SpreadPercentComplete", c.spread_percent)] {
        if on {
            w.flag(name, true);
        }
    }
    if periods.fiscal_by_start {
        w.flag("FiscalYearStart", true);
    }
    if let Some(start) = week_start(p) {
        w.field("WeekStartDay", start);
    }
    let m = p.options.status_moves;
    for (name, on) in [
        ("MoveCompletedEndsBack", m.completed_back),
        ("MoveRemainingStartsBack", m.remaining_back),
        ("MoveRemainingStartsForward", m.remaining_forward),
        ("MoveCompletedEndsForward", m.completed_forward),
    ] {
        if on {
            w.flag(name, true);
        }
    }
    w.field("BaselineForEarnedValue", p.options.earned_baseline);
    if p.options.autolink {
        w.flag("Autolink", true);
    }
    if p.options.new_on_today {
        w.field("NewTaskStartDate", 1);
    }
    w.flag("NewTasksAreManual", p.options.manual);
    w.field("DefaultTaskEVMethod", u8::from(p.options.earned_physical));
    // Without this Microsoft Project works out the units, dates and days of work under way afresh.
    w.flag("ProjectExternallyEdited", false);
    if let Some(d) = p.status_date {
        let (_, to) = day_bounds(p, d);
        w.field("StatusDate", date_time(Moment { date: d, minute: to }));
    }
}

/// MSPDI's `DayType` of weekday `i` (0 Monday): 1 Sunday … 7 Saturday.
fn day_type(i: usize) -> usize {
    (i + 1) % 7 + 1
}

fn working_times(w: &mut Writer, times: &[WorkingTime]) {
    if times.is_empty() {
        return;
    }
    w.open("WorkingTimes");
    for t in times {
        w.open("WorkingTime");
        w.field("FromTime", clock(t.from));
        w.field("ToTime", clock(t.to));
        w.close("WorkingTime");
    }
    w.close("WorkingTimes");
}

fn weekday(w: &mut Writer, i: usize, times: &[WorkingTime]) {
    w.open("WeekDay");
    w.field("DayType", day_type(i));
    w.flag("DayWorking", !times.is_empty());
    working_times(w, times);
    w.close("WeekDay");
}

/// The project's first day of the week (0 Sunday), when an exception every few weeks needs one: the
/// file has one for them all.
fn week_start(p: &Project) -> Option<u8> {
    let base = std::iter::once(&p.calendar).chain(p.calendars.iter().map(|c| &c.calendar)).map(|c| c.rules());
    let all = base.chain(p.resources.iter().map(|r| r.calendar.rules()));
    { all }
        .flat_map(|r| r.exceptions())
        .find_map(|e| match e.recurrence {
            Recurrence::Weekly { every, week_start, .. } if every > 1 => Some((week_start + 1) % 7),
            _ => None,
        })
        // The file has one day for both: an exception's, as dates depend on it.
        .or_else(|| Some(p.options.periods.week_start).filter(|d| *d != 0).map(|d| (d + 1) % 7))
}

/// A calendar's exceptions: the named ones, in order, then the single days set by hand as runs
/// of consecutive days with the same times, each an `Exception` from its first day to its last. On
/// a shared day the later wins.
fn exceptions<'a>(w: &mut Writer, rules: &Rules, days: impl Iterator<Item = (crate::model::Date, &'a [WorkingTime])>) {
    let days = days.filter(|(d, _)| rules.source(*d).is_none());
    let mut runs: Vec<(crate::model::Date, crate::model::Date, u32, &[WorkingTime])> = Vec::new();
    for (d, times) in days {
        match runs.last_mut() {
            Some((_, to, n, t)) if *t == times && to.add_days(1) == Some(d) => {
                *to = d;
                *n = n.saturating_add(1);
            }
            _ => runs.push((d, d, 1, times)),
        }
    }
    if runs.is_empty() && rules.exceptions().is_empty() {
        return;
    }
    w.open("Exceptions");
    for e in rules.exceptions() {
        named_exception(w, e);
    }
    for (from, to, n, times) in runs {
        w.open("Exception");
        w.flag("EnteredByOccurrences", false);
        period(w, from, to);
        w.field("Occurrences", n);
        // Daily, every day of the period.
        w.field("Type", 1);
        w.flag("DayWorking", !times.is_empty());
        working_times(w, times);
        w.close("Exception");
    }
    w.close("Exceptions");
}

fn period(w: &mut Writer, from: crate::model::Date, to: crate::model::Date) {
    w.open("TimePeriod");
    w.field("FromDate", date_time(Moment { date: from, minute: 0 }));
    w.field("ToDate", format!("{to}T23:59:00"));
    w.close("TimePeriod");
}

fn named_exception(w: &mut Writer, e: &CalendarException) {
    let position = |n: Nth| match n {
        Nth::First => 0,
        Nth::Second => 1,
        Nth::Third => 2,
        Nth::Fourth => 3,
        Nth::Last => 4,
    };
    let item = |i: DayItem| crate::mspdi::ITEMS.iter().position(|x| *x == i).unwrap_or(0);
    w.open("Exception");
    w.flag("EnteredByOccurrences", e.occurrences.is_some());
    period(w, e.start, e.finish);
    let days = e.days(&mut 0).map_or(1, |d| d.len());
    w.field("Occurrences", e.occurrences.map_or(days, |n| usize::try_from(n).unwrap_or(days)));
    w.field("Name", text(&e.name));
    let kind = match e.recurrence {
        Recurrence::Daily { .. } => 1,
        Recurrence::YearlyDay { .. } => 2,
        Recurrence::YearlyNth { .. } => 3,
        Recurrence::MonthlyDay { .. } => 4,
        Recurrence::MonthlyNth { .. } => 5,
        Recurrence::Weekly { .. } => 6,
    };
    w.field("Type", kind);
    match e.recurrence {
        Recurrence::Daily { every } => {
            if every > 1 {
                w.field("Period", every);
            }
        }
        Recurrence::Weekly { every, days, .. } => {
            w.field("Period", every);
            // Bit 0 is Sunday.
            let mask: u32 = days.iter().enumerate().filter(|(_, on)| **on).map(|(i, _)| 1 << ((i + 1) % 7)).sum();
            w.field("DaysOfWeek", mask);
        }
        Recurrence::MonthlyDay { every, day } => {
            w.field("Period", every);
            w.field("MonthDay", day);
        }
        Recurrence::MonthlyNth { every, nth, item: i } => {
            w.field("Period", every);
            w.field("MonthItem", item(i));
            w.field("MonthPosition", position(nth));
        }
        Recurrence::YearlyDay { month, day } => {
            w.field("Month", month.saturating_sub(1));
            w.field("MonthDay", day);
        }
        Recurrence::YearlyNth { month, nth, item: i } => {
            w.field("MonthItem", item(i));
            w.field("MonthPosition", position(nth));
            w.field("Month", month.saturating_sub(1));
        }
    }
    w.flag("DayWorking", !e.times.is_empty());
    working_times(w, &e.times);
    w.close("Exception");
}

/// Weekdays with times, Sunday first, as `DayType` counts.
fn weekdays<'a>(w: &mut Writer, times: impl Fn(usize) -> Option<&'a [WorkingTime]>) {
    let days: Vec<(usize, &[WorkingTime])> = [6, 0, 1, 2, 3, 4, 5].into_iter().filter_map(|i| times(i).map(|t| (i, t))).collect();
    if !days.is_empty() {
        w.open("WeekDays");
        for (i, t) in days {
            weekday(w, i, t);
        }
        w.close("WeekDays");
    }
}

fn work_weeks(w: &mut Writer, weeks: &[WorkWeek]) {
    if weeks.is_empty() {
        return;
    }
    w.open("WorkWeeks");
    for week in weeks {
        w.open("WorkWeek");
        period(w, week.start, week.finish);
        w.field("Name", text(&week.name));
        weekdays(w, |i| week.week.get(i).and_then(Option::as_deref));
        w.close("WorkWeek");
    }
    w.close("WorkWeeks");
}

/// The resources with a calendar of their own, or on another base calendar, each with the UID its calendar gets.
fn resource_calendars(p: &Project) -> Vec<(&Resource, u32)> {
    p.resources
        .iter()
        .filter(|r| r.kind == ResourceType::Work && (r.base.is_some() || !own_calendar(p, r).is_empty()))
        .zip(p.calendar_names().map(|(id, _)| id.0).max().unwrap_or(1).saturating_add(1)..)
        .collect()
}

/// A resource calendar as the importer builds it: a weekday with its base calendar's
/// own times follows it.
fn own_calendar(p: &Project, r: &Resource) -> ResourceCalendar {
    let mut c = r.calendar.clone();
    for (i, day) in c.week.iter_mut().enumerate() {
        if day.as_deref().is_some_and(|t| t == p.base_of(r).weekday_times(i)) {
            *day = None;
        }
    }
    c
}

fn calendars(w: &mut Writer, p: &Project) {
    w.open("Calendars");
    let others = p.calendars.iter().map(|c| (c.id, c.name.as_str(), &c.calendar));
    for (id, name, c) in std::iter::once((p.calendar_id, p.calendar_name.as_str(), &p.calendar)).chain(others) {
        w.open("Calendar");
        w.field("UID", id);
        w.field("Name", text(name));
        w.flag("IsBaseCalendar", true);
        weekdays(w, |i| Some(c.weekday_times(i)));
        exceptions(w, c.rules(), c.exceptions.keys().map(|d| (*d, c.times_on(*d))));
        work_weeks(w, c.rules().work_weeks());
        w.close("Calendar");
    }
    for (r, uid) in resource_calendars(p) {
        let c = own_calendar(p, r);
        w.open("Calendar");
        w.field("UID", uid);
        w.field("Name", text(&r.name));
        w.flag("IsBaseCalendar", false);
        w.field("BaseCalendarUID", r.base.unwrap_or(p.calendar_id));
        weekdays(w, |i| c.week.get(i).and_then(Option::as_deref));
        exceptions(w, c.rules(), c.exceptions.iter().map(|(d, t)| (*d, t.as_slice())));
        work_weeks(w, c.rules().work_weeks());
        w.close("Calendar");
    }
    w.close("Calendars");
}

fn link_code(kind: LinkKind) -> u8 {
    match kind {
        LinkKind::FF => 0,
        LinkKind::FS => 1,
        LinkKind::SF => 2,
        LinkKind::SS => 3,
    }
}

/// `ConstraintType` code and date, with its time of day: without one of its own, a start
/// constraint is at the day's first working minute and a finish constraint at its last.
pub(crate) fn constraint(p: &Project, c: Constraint) -> (u8, Option<Moment>) {
    let at = |d: ConstraintDate, start: bool| {
        let (from, to) = day_bounds(p, d.date);
        Some(Moment { date: d.date, minute: d.minute.unwrap_or(if start { from } else { to }) })
    };
    match c {
        Constraint::Asap => (0, None),
        Constraint::AsLateAsPossible => (1, None),
        Constraint::MustStartOn(d) => (2, at(d, true)),
        Constraint::MustFinishOn(d) => (3, at(d, false)),
        Constraint::StartNoEarlierThan(d) => (4, at(d, true)),
        Constraint::StartNoLaterThan(d) => (5, at(d, true)),
        Constraint::FinishNoEarlierThan(d) => (6, at(d, false)),
        Constraint::FinishNoLaterThan(d) => (7, at(d, false)),
    }
}

/// The text field ProjectCraft's own values go in: the last one the project's tasks don't use;
/// none when they use all thirty.
pub(crate) fn own_field(p: &Project) -> Option<CustomField> {
    let used: std::collections::BTreeSet<CustomField> = p.custom_values(FieldTable::Task).flat_map(|c| c.keys().copied()).collect();
    let mut texts = (1..=FieldKind::Text.count()).rev().filter_map(|n| CustomField::new(FieldKind::Text, n));
    texts.find(|f| !used.contains(f) && !p.task_fields.contains_key(f))
}

/// The custom fields in use or given a name, and ProjectCraft's own: also when a field has been
/// given its name, or an import would take that one for it.
fn definitions(w: &mut Writer, p: &Project, own: &[Option<String>]) {
    let named_so = p.task_fields.values().filter_map(|s| own::number(&s.name)).max();
    let name = named_so.map_or_else(|| own::ALIAS.to_owned(), |n| format!("{} {}", own::ALIAS, n.saturating_add(1)));
    let own = own_field(p).filter(|_| named_so.is_some() || own.iter().any(Option::is_some));
    let mut rows: Vec<(FieldTable, CustomField, &str)> = own.map(|f| (FieldTable::Task, f, name.as_str())).into_iter().collect();
    for (table, custom) in [
        (FieldTable::Task, p.custom_values(FieldTable::Task).collect::<Vec<_>>()),
        (FieldTable::Resource, p.resources.iter().map(|r| &r.details.custom).collect()),
    ] {
        let named = p.fields(table);
        let used: std::collections::BTreeSet<CustomField> = custom.into_iter().flat_map(|c| c.keys().copied()).chain(named.keys().copied()).collect();
        rows.extend(used.into_iter().map(|f| (table, f, named.get(&f).map_or("", |s| s.name.as_str()))));
    }
    tables(w, p);
    wbs_masks(w, p);
    if rows.is_empty() {
        return;
    }
    w.open("ExtendedAttributes");
    for (table, field, name) in rows {
        w.open("ExtendedAttribute");
        w.field("FieldID", custom::field_id(table, field));
        w.field("FieldName", field);
        if !name.is_empty() {
            w.field("Alias", text(name));
        }
        let down = p.task_fields.get(&field).is_some_and(|s| s.roll_down);
        let on_assignments = table == FieldTable::Task && (down || p.assignments.iter().any(|a| a.custom.contains_key(&field)));
        if let Some(id) = custom::assignment_id(field).filter(|_| on_assignments) {
            w.field("SecondaryPID", id);
            if down {
                w.flag("AutoRollDown", true);
            }
        }
        if p.lookup(table, field).is_some() {
            w.field("Ltuid", list_guid(table, field, 0));
        }
        if let Some(r) = p.rollup(field).filter(|_| table == FieldTable::Task) {
            w.field("RollupType", r as u8);
            w.field("CalculationType", 1);
        }
        if let Some(s) = p.fields(table).get(&field).filter(|s| !s.formula.is_empty()) {
            if s.formula_on_summaries {
                w.field("CalculationType", 2);
            }
            w.field("Formula", text(&crate::formula::to_file(p, table, &s.formula)));
        }
        w.close("ExtendedAttribute");
    }
    w.close("ExtendedAttributes");
}

fn mask(w: &mut Writer, name: &'static str, level: usize, m: &crate::model::MaskLevel, kind: FieldKind) {
    w.open(name);
    w.field("Level", level);
    // As Microsoft Project writes a list of each kind.
    let of = match kind {
        FieldKind::Date | FieldKind::Start => 4,
        FieldKind::Cost => 5,
        FieldKind::Duration => 6,
        FieldKind::Number => 7,
        FieldKind::Finish => 9,
        FieldKind::Text | FieldKind::OutlineCode | FieldKind::Flag => m.kind as u8,
    };
    w.field("Type", of);
    w.field("Length", m.length);
    w.field("Separator", text(&m.separator));
    w.close(name);
}

/// How WBS codes are made.
fn wbs_masks(w: &mut Writer, p: &Project) {
    if p.wbs.is_default() {
        return;
    }
    w.open("WBSMasks");
    w.flag("VerifyUniqueCodes", p.wbs.unique);
    w.flag("GenerateCodes", true);
    if !p.wbs.prefix.is_empty() {
        w.field("Prefix", text(&p.wbs.prefix));
    }
    // In an element of their own, as Microsoft Project writes them, though not in the schema.
    if !p.wbs.mask.is_empty() {
        w.open("Masks");
        for (i, m) in p.wbs.mask.iter().enumerate() {
            mask(w, "WBSMask", i + 1, m, FieldKind::OutlineCode);
        }
        w.close("Masks");
    }
    w.close("WBSMasks");
}

/// The GUID of a field's list, or of its value at `place` from 1: the same for the same plan.
fn list_guid(table: FieldTable, field: CustomField, place: usize) -> String {
    format!("{:08X}-5043-8000-8000-{place:012X}", custom::field_id(table, field))
}

/// The fields' lists of values.
fn tables(w: &mut Writer, p: &Project) {
    let of = |t: FieldTable| p.fields(t).keys().filter_map(move |f| Some((t, *f, p.lookup(t, *f)?)));
    let all: Vec<_> = of(FieldTable::Task).chain(of(FieldTable::Resource)).collect();
    if all.is_empty() {
        return;
    }
    let mut id = 0u32;
    w.open("OutlineCodes");
    for (table, field, l) in all {
        w.open("OutlineCode");
        w.field("Guid", list_guid(table, field, 0));
        w.flag("Enterprise", false);
        w.flag("ResourceSubstitutionEnabled", false);
        w.flag("LeafOnly", l.leaf_only);
        w.flag("AllLevelsRequired", false);
        w.flag("OnlyTableValuesAllowed", l.only_listed);
        w.open("Masks");
        let levels = l.values.iter().map(|v| usize::from(v.level)).max().unwrap_or(1).max(l.mask.len());
        for i in 0..levels {
            let m = l.mask.get(i).cloned().unwrap_or_default();
            mask(w, "Mask", i + 1, &m, field.kind());
        }
        w.close("Masks");
        w.open("Values");
        // Each level's last value, for the ones under it.
        let mut path: Vec<u32> = Vec::new();
        for (i, v) in l.values.iter().enumerate() {
            id = id.saturating_add(1);
            path.truncate(usize::from(v.level).saturating_sub(1));
            w.open("Value");
            w.field("ValueID", id);
            w.field("FieldGUID", list_guid(table, field, i + 1));
            w.field("ParentValueID", path.last().copied().unwrap_or(0));
            path.push(id);
            let code = match field.kind() {
                FieldKind::Date | FieldKind::Start => 4,
                FieldKind::Duration => 6,
                FieldKind::Cost => 9,
                FieldKind::Number => 15,
                FieldKind::Flag => 17,
                FieldKind::Text | FieldKind::OutlineCode => 21,
                FieldKind::Finish => 27,
            };
            w.field("Type", code);
            let value = custom::value_text(p, field, &v.value, |d| day_bounds(p, d));
            // Microsoft Project has a listed date or duration as the number it is in its own files.
            let number = match &v.value {
                FieldValue::Date(_) => crate::mpp::date_number(&value).map(i64::from),
                FieldValue::Duration(minutes, _) => Some(minutes.saturating_mul(10)),
                _ => None,
            };
            w.field("Value", number.map_or_else(|| text(&value).to_string(), |n| n.to_string()));
            if !v.description.is_empty() {
                w.field("Description", text(&v.description));
            }
            w.close("Value");
        }
        w.close("Values");
        w.close("OutlineCode");
    }
    w.close("OutlineCodes");
}

/// Where each listed value is in its field's list, from 1, by its text.
type Places = std::collections::HashMap<(CustomField, String), usize>;

fn places(p: &Project, table: FieldTable) -> Places {
    let lists = p.fields(table).keys().filter_map(|f| Some((*f, p.lookup(table, *f)?)));
    lists.flat_map(|(f, l)| l.whole(f).into_iter().enumerate().map(move |(i, v)| ((f, p.field_text(&v)), i + 1))).collect()
}

/// A task's or resource's custom fields.
fn custom_values(w: &mut Writer, p: &Project, table: FieldTable, values: &FieldValues, places: &Places) {
    for (field, value) in values {
        w.open("ExtendedAttribute");
        w.field("FieldID", custom::field_id(table, *field));
        w.field("Value", text(&custom::value_text(p, *field, value, |d| day_bounds(p, d))));
        if let Some(place) = (!places.is_empty()).then(|| places.get(&(*field, p.field_text(value)))).flatten() {
            w.field("ValueGUID", list_guid(table, *field, *place));
        }
        if let FieldValue::Duration(_, unit) = value {
            w.field("DurationFormat", format_code(*unit));
        }
        w.close("ExtendedAttribute");
    }
}

/// Each task's value of ProjectCraft's own field ([`own`]): its Milestone mark (a summary has
/// none), then the project's entries (when each baseline slot was saved, the columns, the units
/// format) on the first tasks.
fn own_values(p: &Project) -> Vec<Option<String>> {
    let outline = Outline::of(p);
    let saved: Vec<(u8, crate::model::Date)> = p.baselines_saved.iter().map(|(s, d)| (*s, *d)).collect();
    let marks: Vec<Option<bool>> = p.tasks.iter().enumerate().map(|(row, t)| t.milestone.filter(|_| !outline.is_summary(row))).collect();
    own::values(&marks, own::project_entries(&saved, &p.columns, p.options.units_format))
}

fn has_budget(p: &Project) -> bool {
    p.resources.iter().any(|r| r.details.budget_amount > 0)
}

fn tasks(w: &mut Writer, p: &Project, schedule: Option<&Schedule>, own: &[Option<String>]) {
    if p.tasks.is_empty() && !has_budget(p) {
        return;
    }
    let outline = Outline::of(p);
    let own_field = own_field(p);
    let places = places(p, FieldTable::Task);
    let worked;
    let shown = match schedule.and_then(|s| s.fields.as_ref()) {
        Some(f) => f,
        None => {
            worked = p.shown_fields(schedule);
            &worked
        }
    };
    let costs = p.cost_by_task(schedule);
    let (codes, parts, numbers, inactive) = (p.wbs_codes(), p.wbs_parts(), outline.numbers(), p.inactive_rows());
    w.open("Tasks");
    if has_budget(p) {
        // The project itself, which the budgets are on.
        w.open("Task");
        w.field("UID", 0);
        w.field("ID", 0);
        w.field("Name", text(&p.name));
        w.field("OutlineNumber", 0);
        w.field("OutlineLevel", 0);
        if let Some(d) = schedule.and_then(|s| s.project) {
            w.field("Start", date_time(d.start_at));
            w.field("Finish", date_time(d.finish_at));
        }
        w.flag("Summary", true);
        w.close("Task");
    }
    for (row, t) in p.tasks.iter().enumerate() {
        let dates = schedule.and_then(|s| s.tasks.get(&t.id));
        let summary = outline.is_summary(row);
        w.open("Task");
        w.field("UID", t.id.0);
        w.field("ID", row.saturating_add(1));
        w.field("Name", text(&t.name));
        if inactive.get(row) == Some(&true) {
            w.flag("Active", false);
        }
        if t.manual.is_some() {
            w.flag("Manual", true);
        }
        w.field("Type", task_type_code(t.task_type));
        if !t.details.contact.is_empty() {
            w.field("Contact", text(&t.details.contact));
        }
        if let (Some(code), Some(number)) = (codes.get(row), numbers.get(row)) {
            w.field("WBS", text(code));
            if let Some(Some(part)) = parts.get(row) {
                w.field("WBSLevel", text(part));
            }
            w.field("OutlineNumber", number);
        }
        w.field("OutlineLevel", outline.level(row));
        w.field("Priority", t.priority);
        if let Some(d) = dates {
            w.field("Start", date_time(d.start_at));
            w.field("Finish", date_time(d.finish_at));
        }
        w.field("Duration", duration(t.duration));
        if let Some(m) = t.manual {
            for (name, at) in [("ManualStart", m.start), ("ManualFinish", m.finish)] {
                if let Some(at) = at {
                    w.field(name, date_time(at));
                }
            }
            w.field("ManualDuration", duration(t.duration));
        }
        w.field("DurationFormat", format_code(t.duration_unit) + if t.estimated { 32 } else { 0 });
        if let Some(d) = dates {
            w.field("Work", duration(d.amounts.work));
        }
        w.flag("EffortDriven", t.effort_driven);
        // Said, or Microsoft Project takes a manual task's duration for a guess.
        w.flag("Estimated", t.estimated);
        w.flag("Milestone", t.milestone.unwrap_or(t.duration == 0) && !summary);
        w.flag("Summary", summary);
        if let Some(d) = dates {
            w.flag("Critical", d.critical);
        }
        // One whose tasks aren't here; with them, they are written as this plan's own.
        if let Some(x) = t.details.external.as_ref().filter(|_| t.is_inserted_project() && !summary) {
            w.flag("IsSubproject", true);
            w.field("SubprojectName", text(&x.plan));
        }
        if let Some(x) = t.details.external.as_ref().filter(|x| !x.inserted) {
            w.flag("ExternalTask", true);
            w.field("ExternalTaskProject", &x.plan);
        }
        if let Some(d) = dates {
            w.field("TotalSlack", d.slack.saturating_mul(10));
        }
        w.field("FixedCost", cost(t.fixed_cost, p.currency.digits));
        w.field("FixedCostAccrual", accrue_code(t.details.fixed_cost_accrual));
        w.field("PercentComplete", dates.map_or_else(|| t.percent_complete(), |d| d.percent_complete));
        // Microsoft Project adds a manual task's to its resources' costs, as a fixed cost.
        if t.manual.is_none() {
            w.field("Cost", cost(costs.get(&t.id).copied().unwrap_or(0), p.currency.digits));
        }
        progress(w, p, t, dates);
        let (code, date) = constraint(p, t.constraint);
        w.field("ConstraintType", code);
        if let Some(c) = t.calendar {
            w.field("CalendarUID", c);
        }
        if let Some(m) = date {
            w.field("ConstraintDate", date_time(m));
        }
        if let Some(d) = t.deadline {
            let (_, to) = day_bounds(p, d);
            w.field("Deadline", date_time(Moment { date: d, minute: to }));
        }
        if t.details.no_level_assignments {
            w.flag("LevelAssignments", false);
        }
        if t.details.no_level_split {
            w.flag("LevelingCanSplit", false);
        }
        // Tenths of a minute, as MSPDI's other spans. Microsoft Project counts them as calendar
        // time whatever the unit says, so they are made that first ([`crate::export`]).
        w.field("LevelingDelay", t.leveling_delay.saturating_mul(10));
        w.field("LevelingDelayFormat", format_code(DurationUnit::ElapsedDays));
        links(w, &[], &t.details.hyperlink);
        if t.calendar.is_some() {
            w.flag("IgnoreResourceCalendar", t.ignore_resource_calendar);
        }
        if !t.details.notes.is_empty() {
            w.field("Notes", text(&t.details.notes));
        }
        if t.details.hide_bar {
            w.flag("HideBar", true);
        }
        w.field("PhysicalPercentComplete", t.details.earned_by.percent);
        w.field("EarnedValueMethod", u8::from(t.details.earned_by.physical));
        for l in &t.preds {
            w.open("PredecessorLink");
            w.field("PredecessorUID", l.pred.0);
            w.field("Type", link_code(l.kind));
            w.flag("CrossProject", false);
            // A percentage as a whole one; it is held in tenths.
            let percent = || crate::model::div_half_even(i128::from(l.lag), 10);
            w.field("LinkLag", if l.lag_unit.is_percent() { percent() } else { i128::from(l.lag).saturating_mul(10) });
            w.field("LagFormat", format_code(l.lag_unit));
            w.close("PredecessorLink");
        }
        custom_values(w, p, FieldTable::Task, shown.rows.get(&row).unwrap_or(&t.details.custom), &places);
        if let Some((v, field)) = own.get(row).cloned().flatten().zip(own_field) {
            w.open("ExtendedAttribute");
            w.field("FieldID", custom::field_id(FieldTable::Task, field));
            w.field("Value", v);
            w.close("ExtendedAttribute");
        }
        for b in &t.baselines {
            w.open("Baseline");
            w.field("Number", b.slot);
            w.field("Start", date_time(b.start));
            w.field("Finish", date_time(b.finish));
            w.field("Duration", duration(b.duration));
            w.field("DurationFormat", format_code(t.duration_unit));
            w.field("Work", duration(b.work));
            w.field("Cost", cost(b.cost, p.currency.digits));
            w.close("Baseline");
        }
        w.close("Task");
    }
    w.close("Tasks");
}

/// A task's actual dates and durations as entered (a summary's from the schedule, where there is
/// one), and its actual cost and work as worked out.
fn progress(w: &mut Writer, p: &Project, t: &crate::model::Task, dates: Option<&TaskDates>) {
    let (start, finish) = dates.map_or((t.actual_start, t.actual_finish), |d| (d.actual_start, d.actual_finish));
    if let Some(m) = start {
        w.field("ActualStart", date_time(m));
    }
    if let Some(m) = finish {
        w.field("ActualFinish", date_time(m));
    }
    let own = (t.actual_duration, t.remaining_duration());
    // A split task has its own, whatever the days off its schedule counted ([`crate::breaks`]).
    let (done, left) = dates.filter(|_| t.splits.is_empty() || t.actual_start.is_some()).map_or(own, |d| (d.actual_duration, d.remaining_duration));
    w.field("ActualDuration", duration(done));
    if let Some(d) = dates {
        w.field("ActualCost", cost(d.amounts.actual_cost, p.currency.digits));
        w.field("ActualWork", duration(d.amounts.actual_work));
    }
    w.field("RemainingDuration", duration(left));
    if let Some(d) = dates {
        w.field("RemainingCost", cost(d.amounts.remaining_cost, p.currency.digits));
        w.field("RemainingWork", duration(d.amounts.remaining_work));
    }
}

/// A material's quantity in hundredths of its label as a work duration in hours (`PT2H0M0S` is
/// 2): 36 seconds a hundredth, exact.
fn quantity_duration(q: i64) -> String {
    let sign = if q < 0 { "-" } else { "" };
    let s = q.unsigned_abs().saturating_mul(36);
    format!("{sign}PT{}H{}M{}S", s / 3600, s % 3600 / 60, s % 60)
}

fn accrue_code(a: AccrueAt) -> u8 {
    match a {
        AccrueAt::Start => 1,
        AccrueAt::End => 2,
        AccrueAt::Prorated => 3,
    }
}

/// `first`, then a hyperlink's parts: each that isn't empty.
fn links(w: &mut Writer, first: &[(&str, &String)], link: &crate::model::Hyperlink) {
    let parts = [("Hyperlink", &link.text), ("HyperlinkAddress", &link.address), ("HyperlinkSubAddress", &link.sub_address)];
    for (name, value) in first.iter().chain(&parts) {
        if !value.is_empty() {
            w.field(name, text(value));
        }
    }
}

fn resources(w: &mut Writer, p: &Project, schedule: Option<&Schedule>) {
    if p.resources.is_empty() {
        return;
    }
    let worked = schedule.and_then(|s| s.resource_fields.clone());
    let shown = worked.unwrap_or_else(|| p.shown_resource_fields(schedule));
    let calendars: std::collections::HashMap<_, _> = resource_calendars(p).into_iter().map(|(r, uid)| (r.id, uid)).collect();
    let digits = p.currency.digits;
    let places = places(p, FieldTable::Resource);
    w.open("Resources");
    for (row, r) in p.resources.iter().enumerate() {
        w.open("Resource");
        w.field("UID", r.id.0);
        w.field("ID", row.saturating_add(1));
        w.field("Name", text(&r.name));
        // A cost is told by its own mark below: with this it would be a person.
        w.field("Type", u8::from(r.kind == ResourceType::Work));
        w.field("Initials", text(&r.initials));
        // Kept whatever the type, as the resource keeps it, so switching back loses nothing.
        w.field("MaterialLabel", text(&r.material_label));
        let d = &r.details;
        if !d.code.is_empty() {
            w.field("Code", text(&d.code));
        }
        w.field("Group", text(&r.group));
        links(w, &[("EmailAddress", &d.email), ("NTAccount", &d.logon)], &d.hyperlink);
        w.field("MaxUnits", decimal(i64::from(p.max_units(r)), 4, false));
        if d.no_leveling {
            w.flag("CanLevel", false);
        }
        w.field("AccrueAt", accrue_code(r.accrue_at));
        w.field("StandardRate", decimal(r.standard_rate, digits, true));
        // Per hour, or per unit of a material's label.
        w.field("StandardRateFormat", if r.kind == ResourceType::Material { 8 } else { 2 });
        w.field("OvertimeRate", decimal(r.overtime_rate, digits, true));
        w.field("OvertimeRateFormat", 2);
        w.field("CostPerUse", cost(r.cost_per_use, digits));
        if let Some(uid) = calendars.get(&r.id) {
            w.field("CalendarUID", uid);
        }
        if !d.notes.is_empty() {
            w.field("Notes", text(&d.notes));
        }
        w.flag("IsGeneric", d.generic);
        w.flag("IsInactive", d.inactive);
        // Only when Proposed: Project reads any value here as Proposed.
        if d.proposed {
            w.field("BookingType", 1);
        }
        w.flag("IsCostResource", r.kind == ResourceType::Cost);
        w.flag("IsBudget", d.budget);
        custom_values(w, p, FieldTable::Resource, shown.rows.get(&row).unwrap_or(&d.custom), &places);
        if !r.availability.is_empty() {
            w.open("AvailabilityPeriods");
            for a in &r.availability {
                w.open("AvailabilityPeriod");
                w.field("AvailableFrom", a.from.map_or_else(|| "1984-01-01T00:00:00".to_owned(), |d| date_time(Moment { date: d, minute: 0 })));
                let to = a.to.map(|d| date_time(Moment { date: d, minute: 23 * 60 + 59 }));
                w.field("AvailableTo", to.unwrap_or_else(|| "2149-12-31T23:59:00".to_owned()));
                w.field("AvailableUnits", decimal(i64::from(a.units), 4, false));
                w.close("AvailabilityPeriod");
            }
            w.close("AvailabilityPeriods");
        }
        rates(w, p, r);
        w.close("Resource");
    }
    w.close("Resources");
}

/// The cost rate tables, each row in force until the next, when there is more than the resource's
/// own rates. A row starts with its day's working time, as Project's do.
fn rates(w: &mut Writer, p: &Project, r: &crate::model::Resource) {
    if r.rates.is_empty() {
        return;
    }
    let digits = p.currency.digits;
    let at = |d: crate::model::Date| date_time(Moment { date: d, minute: day_bounds(p, d).0 });
    w.open("Rates");
    for table in 0u8..5 {
        let rows = r.rate_table(table);
        if table > 0 && !r.rates.iter().any(|x| x.table == table) {
            continue;
        }
        for (i, row) in rows.iter().enumerate() {
            w.open("Rate");
            w.field("RatesFrom", row.from.map_or_else(|| "1984-01-01T00:00:00".to_owned(), at));
            w.field("RatesTo", rows.get(i + 1).and_then(|n| n.from).map_or_else(|| "2149-12-31T23:59:00".to_owned(), at));
            w.field("RateTable", table);
            w.field("StandardRate", decimal(row.standard_rate, digits, true));
            w.field("StandardRateFormat", if r.kind == ResourceType::Material { 8 } else { 2 });
            w.field("OvertimeRate", decimal(row.overtime_rate, digits, true));
            w.field("OvertimeRateFormat", 2);
            w.field("CostPerUse", cost(row.cost_per_use, digits));
            w.close("Rate");
        }
    }
    w.close("Rates");
}

fn assignments(w: &mut Writer, p: &Project, schedule: Option<&Schedule>) {
    // A split task no work resource is on has an assignment to no resource, as Project writes it.
    let staffed: std::collections::HashSet<crate::model::TaskId> =
        p.assignments.iter().filter(|a| matches!(a.units, Units::Work(_))).map(|a| a.task).collect();
    let split = |t: &&crate::model::Task| !t.splits.is_empty() && !staffed.contains(&t.id);
    let alone: Vec<&crate::model::Task> = p.tasks.iter().filter(split).collect();
    if p.assignments.is_empty() && alone.is_empty() && !has_budget(p) {
        return;
    }
    let (digits, split_alone) = (p.currency.digits, alone.len());
    w.open("Assignments");
    for (n, a) in p.assignments.iter().enumerate() {
        let duration = p.task(a.task).map_or(0, |t| t.duration);
        w.open("Assignment");
        w.field("UID", n.saturating_add(1));
        w.field("TaskUID", a.task.0);
        w.field("ResourceUID", a.resource.0);
        let kind = p.resources.iter().find(|r| r.id == a.resource).map(|r| r.kind);
        // In the order the published schema has them: Microsoft Project doesn't take them in another.
        let amounts = schedule.and_then(|s| s.assignment_amounts.get(&(a.task, a.resource)));
        let quantity = match assignment_work(a, duration, &p.options) {
            crate::model::AssignmentWork::Quantity(q) => q,
            _ => 0,
        };
        let shown: Option<fn(i64) -> String> = match kind {
            Some(ResourceType::Work) => Some(self::duration),
            Some(ResourceType::Material) => Some(quantity_duration),
            _ => None,
        };
        let days = schedule.filter(|_| matches!(a.units, Units::Work(_))).and_then(|s| periods(p, s, a));
        // lean: of one under way whose days can't be told, the overtime alone.
        let begun = p.task(a.task).is_ok_and(|t| t.actual_start.is_some());
        let (overtime_done, overtime_left) = match (&days, amounts) {
            (Some(_), Some(x)) => overtime_done(a, x.actual_work),
            _ if begun => (0, 0),
            _ => (0, a.overtime.max(0)),
        };
        if let Some(amounts) = amounts {
            w.field("ActualCost", cost(amounts.actual_cost, digits));
            if overtime_done > 0 {
                w.field("ActualOvertimeWork", self::duration(overtime_done));
            }
            if let Some(shown) = shown {
                w.field("ActualWork", shown(amounts.actual_work));
            }
        }
        let price = p.assignment_cost(a, schedule);
        w.field("Cost", cost(price, digits));
        w.field("CostRateTable", a.rate_table);
        if a.delay != 0 {
            w.field("Delay", a.delay.saturating_mul(10));
        }
        let span = schedule.and_then(|s| p.assignment_span(s, a).ok());
        if let Some((start, finish)) = span {
            // A cost is all at once: Microsoft Project takes one that lasts for no cost.
            w.field("Finish", date_time(if kind == Some(ResourceType::Cost) { start } else { finish }));
        }
        if kind == Some(ResourceType::Material) {
            // One quantity, however long the task is.
            w.flag("HasFixedRateUnits", true);
            w.flag("FixedMaterial", true);
        }
        links(w, &[], &a.hyperlink);
        if a.leveling_delay != 0 {
            w.field("LevelingDelay", a.leveling_delay.saturating_mul(10));
            w.field("LevelingDelayFormat", format_code(DurationUnit::Days));
        }
        if !a.notes.is_empty() {
            w.field("Notes", text(&a.notes));
        }
        if a.overtime > 0 {
            w.field("OvertimeWork", self::duration(a.overtime));
            w.field("RegularWork", self::duration(a.regular_work()));
        }
        w.field("RemainingCost", cost(price.saturating_sub(amounts.map_or(0, |x| x.actual_cost)), digits));
        if overtime_left > 0 {
            w.field("RemainingOvertimeWork", self::duration(overtime_left));
        }
        if let Some(shown) = shown {
            let whole = if kind == Some(ResourceType::Work) { a.work.max(0) } else { quantity };
            // Without it Microsoft Project takes none for left, and the assignment for no work.
            // Its own files have the overtime left in it, but it counts it twice when it reads them.
            let gone = amounts.map_or(0, |x| x.actual_work).saturating_add(overtime_left);
            w.field("RemainingWork", shown(whole.saturating_sub(gone).max(0)));
        } else {
            w.field("RemainingWork", self::duration(0));
        }
        if let Some((start, _)) = span {
            w.field("Start", date_time(start));
        }
        match a.units {
            Units::Work(u) => {
                w.field("Units", decimal(i64::from(u), 4, false));
                w.field("Work", self::duration(a.work.max(0)));
                if a.shape.is_some() {
                    w.field("WorkContour", 8);
                } else if !a.contour.is_flat() {
                    w.field("WorkContour", a.contour.code());
                }
            }
            Units::Fixed(_) | Units::Rate { .. } => {
                w.field("Units", decimal(quantity, 2, false));
                w.field("Work", quantity_duration(quantity));
            }
            // Said, or Microsoft Project takes it for a day's and prices that.
            Units::Cost(_) => w.field("Work", self::duration(0)),
        }
        // As Microsoft Project writes them: its own enterprise fields' way, under the assignment's numbers.
        for (field, value) in &a.custom {
            let Some(id) = custom::assignment_id(*field) else { continue };
            let (hex, value) = (format!("{id:x}"), custom::value_text(p, *field, value, |d| day_bounds(p, d)));
            w.field(&hex, text(&value));
            w.open("EnterpriseExtendedAttribute");
            w.field("FieldIDInHex", &hex);
            w.field("FieldID", id);
            w.field("Value", text(&value));
            if let Some(FieldValue::Duration(_, unit)) = a.custom.get(field) {
                w.field("DurationFormat", format_code(*unit));
            }
            w.close("EnterpriseExtendedAttribute");
        }
        for b in &a.baselines {
            w.open("Baseline");
            w.field("Number", b.slot);
            w.field("Start", date_time(b.start));
            w.field("Finish", date_time(b.finish));
            match kind {
                Some(ResourceType::Material) => w.field("Work", quantity_duration(b.work)),
                _ => w.field("Work", self::duration(b.work)),
            }
            w.field("Cost", cost(b.cost, digits));
            w.close("Baseline");
        }
        if let (Units::Work(_), Some(s)) = (a.units, schedule) {
            match days {
                Some(days) => {
                    let uid = n.saturating_add(1);
                    let mut done = amounts.map_or(0, |x| x.actual_work);
                    // Done, and then left.
                    let split = days.iter().take_while(|x| {
                        let whole = done >= x.2;
                        done = done.saturating_sub(x.2).max(0);
                        whole
                    });
                    let (past, left) = days.split_at_checked(split.count()).unwrap_or((&days, &[]));
                    let work = |x: &[(Moment, Moment, i64)]| x.iter().map(|x| x.2).collect::<Vec<i64>>();
                    // The overtime done is told beside all that is done; that left isn't in what is left.
                    for ((from, to, work), more) in past.iter().zip(shared_out(&work(past), overtime_done)) {
                        if more > 0 {
                            timephased(w, 3, uid, *from, *to, more);
                        }
                        timephased(w, 2, uid, *from, *to, *work);
                    }
                    let who = p.task(a.task).ok().zip(p.resource(a.resource).ok()).filter(|_| overtime_left > 0);
                    let minutes: Vec<i64> = left.iter().map(|x| who.map_or(0, |(t, r)| p.minutes_for(t, r, x.0, x.1))).collect();
                    let regular = if who.is_some() { without_overtime(&work(left), &minutes, overtime_left) } else { work(left) };
                    for ((from, to, _), work) in left.iter().zip(regular) {
                        timephased(w, 1, uid, *from, *to, work);
                    }
                }
                None => {
                    // lean: a break before it starts, or that falls elsewhere on its own hours, has no
                    // place in its own stretches: the task's are written, or it would be lost.
                    let first = s.segments.get(&a.task).and_then(|x| x.first()).map(|x| x.1);
                    let told = |start: &Moment| {
                        let (t, r) = (p.task(a.task).ok()?, p.resource(a.resource).ok()?);
                        let after = t.splits.first()?.after.checked_sub(a.offset()).filter(|n| *n > 0)?;
                        (p.minutes_for(t, r, *start, first?) == after).then_some(())
                    };
                    let from = span.map(|x| x.0).filter(|start| a.offset() > 0 && told(start).is_some());
                    stretches(w, s, (a.task, from), n.saturating_add(1), a.work.saturating_sub(overtime_left));
                }
            }
        }
        // Actual cost typed by day: type 6 (Assignment Actual Cost) of the published schema.
        for (day, spent) in &a.actual_cost_days {
            let at = |minute| date_time(Moment { date: *day, minute });
            w.open("TimephasedData");
            w.field("Type", 6);
            w.field("UID", n.saturating_add(1));
            w.field("Start", at(8 * 60));
            w.field("Finish", at(17 * 60));
            w.field("Unit", 2);
            w.field("Value", cost(*spent, digits));
            w.close("TimephasedData");
        }
        w.close("Assignment");
    }
    for (t, uid) in alone.into_iter().zip(p.assignments.len().saturating_add(1)..) {
        w.open("Assignment");
        w.field("UID", uid);
        w.field("TaskUID", t.id.0);
        w.field("ResourceUID", UNASSIGNED);
        if let Some(s) = schedule {
            stretches(w, s, (t.id, None), uid, t.duration);
        }
        w.close("Assignment");
    }
    let budgets = p.resources.iter().filter(|r| r.details.budget_amount > 0);
    for (r, uid) in budgets.zip(p.assignments.len().saturating_add(split_alone).saturating_add(1)..) {
        w.open("Assignment");
        w.field("UID", uid);
        w.field("TaskUID", 0);
        w.field("ResourceUID", r.id.0);
        let n = r.details.budget_amount;
        match r.kind {
            ResourceType::Work => w.field("BudgetWork", self::duration(n)),
            ResourceType::Material => w.field("BudgetWork", quantity_duration(n)),
            ResourceType::Cost => w.field("BudgetCost", cost(n, digits)),
        }
        w.close("Assignment");
    }
    w.close("Assignments");
}

/// The resource of an assignment to none.
const UNASSIGNED: i32 = -65535;

/// A split task's work as timephased data, a period for each stretch: the time between is its
/// splits, the only place the published format has them.
fn stretches(w: &mut Writer, s: &Schedule, (task, from): (crate::model::TaskId, Option<Moment>), uid: usize, work: i64) {
    let Some(parts) = s.segments.get(&task) else { return };
    // Nothing is done in an empty one, nor before the resource starts.
    let parts = || parts.iter().map(|(a, b)| (from.map_or(*a, |f| f.max(*a)), *b)).filter(|(a, b)| a < b);
    let count = i64::try_from(parts().count()).unwrap_or(1).max(1);
    for (a, b) in parts() {
        // lean: an even share; by each stretch's length once Project is seen to use it.
        timephased(w, 1, uid, a, b, (work / count).max(1));
    }
}

/// How much of its overtime is done, and how much is left: less than all the work left.
pub(crate) fn overtime_done(a: &crate::model::Assignment, done: i64) -> (i64, i64) {
    let part = crate::model::div_half_even(i128::from(a.overtime) * i128::from(done), i128::from(a.work.max(1)));
    let left = a.work.saturating_sub(done);
    let least = if left > 0 { a.overtime.saturating_sub(left).saturating_add(1) } else { 0 };
    let part = i64::try_from(part).unwrap_or(0).max(least).clamp(0, a.overtime.max(0));
    (part, a.overtime.saturating_sub(part))
}

/// `whole` shared out by these sizes, in whole minutes.
pub(crate) fn shared_out(sizes: &[i64], whole: i64) -> Vec<i64> {
    let all = sizes.iter().map(|x| i128::from(*x)).sum::<i128>().max(1);
    let (mut upto, mut given) = (0i128, 0i64);
    let share = |x: &i64| {
        upto += i128::from(*x);
        let to = i64::try_from(crate::model::div_half_even(i128::from(whole).saturating_mul(upto), all)).unwrap_or(given);
        let part = to.saturating_sub(given);
        given = to;
        part
    };
    sizes.iter().map(share).collect()
}

/// The work of stretches as long as `minutes`, without the overtime left in them. Microsoft Project
/// shares that out evenly over the time left and adds it.
/// One with less work than its share can't be told and keeps a minute: [`crate::breaks::room_for_overtime`]
/// gives it the work first.
pub(crate) fn without_overtime(work: &[i64], minutes: &[i64], left: i64) -> Vec<i64> {
    let mut over = 0i64;
    let mut out: Vec<i64> = work
        .iter()
        .zip(shared_out(minutes, left))
        .map(|(w, x)| {
            let kept = w.saturating_sub(x).saturating_sub(over).max(1);
            over = over.saturating_add(x).saturating_sub(w.saturating_sub(kept));
            kept
        })
        .collect();
    for kept in out.iter_mut().rev() {
        let more = over.clamp(0, (*kept - 1).max(0));
        *kept -= more;
        over -= more;
    }
    out
}

/// When the work of days typed, of a split task, or of overtime under way is done, stretch by
/// stretch, the one the done work ends in as two. Microsoft Project works out any other's.
fn periods(p: &Project, s: &Schedule, a: &crate::model::Assignment) -> Option<Vec<(Moment, Moment, i64)>> {
    let Units::Work(units) = a.units else { return None };
    let mut a = a.clone();
    a.settle_shape();
    let t = p.task(a.task).ok()?;
    let spread = a.shape.is_none();
    let within = |x: &crate::model::Split| x.after > a.offset() && x.after < a.offset().saturating_add(a.duration);
    if spread && t.splits.iter().all(within) && (!t.splits.is_empty() || (a.overtime > 0 && a.contour.is_flat() && t.actual_start.is_some())) {
        a.shape = crate::mspdi_check::spread_out(t, &a, units);
        a.duration = a.shape.as_ref()?.minutes();
    }
    let done = s.assignment_amounts.get(&(a.task, a.resource)).map_or(0, |x| x.actual_work);
    let shape = a.shape.as_ref()?;
    let (mut parts, left) = crate::mspdi_check::parted(shape.parts(), done);
    parts.extend(left);
    // Not where the two would take a minute more.
    if parts.iter().map(|x| x.0).sum::<i64>() == shape.minutes() {
        a.shape = crate::model::Shape::new(parts, units).or(a.shape);
    } else if spread {
        return None;
    }
    // lean: with a break that falls elsewhere on its own hours, or outside them, it is an even share a stretch.
    let ends = |x: &Vec<(Moment, Moment, i64)>| Some((x.first()?.0, x.last()?.1));
    // One that isn't listed runs from its task's start.
    let own = s.assignments.get(&(a.task, a.resource)).copied();
    let fits = |x: &Vec<(Moment, Moment, i64)>| {
        own.map_or_else(|| ends(x).map(|e| e.0) == s.tasks.get(&a.task).map(|d| d.start_at), |own| ends(x) == Some(own))
    };
    p.shape_periods(s, &a).filter(|x| !spread || fits(x))
}

/// Work of an assignment between two moments: 1 is work left, 2 work done.
fn timephased(w: &mut Writer, kind: u8, uid: usize, from: Moment, to: Moment, work: i64) {
    w.open("TimephasedData");
    w.field("Type", kind);
    w.field("UID", uid);
    w.field("Start", date_time(from));
    w.field("Finish", date_time(to));
    w.field("Unit", 3);
    w.field("Value", duration(work));
    w.close("TimephasedData");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_are_exact() {
        assert_eq!(decimal(4237, 2, true), "42.37");
        assert_eq!(decimal(1500, 2, true), "15.00");
        assert_eq!(decimal(5, 2, true), "0.05");
        assert_eq!(decimal(-5, 2, true), "-0.05");
        assert_eq!(decimal(7, 0, true), "7");
        assert_eq!(decimal(10_000, 4, false), "1");
        assert_eq!(decimal(5_000, 4, false), "0.5");
        assert_eq!(decimal(12_345, 4, false), "1.2345");
        assert_eq!(decimal(i64::MIN, 2, true), "-92233720368547758.08");
    }

    #[test]
    fn costs_are_written_in_hundredths() {
        assert_eq!(cost(25_000, 2), "25000");
        assert_eq!(cost(250, 0), "25000");
        assert_eq!(cost(250_005, 3), "25000.5");
    }

    #[test]
    fn durations_and_times_are_written_as_the_importer_reads_them() {
        assert_eq!(duration(960), "PT16H0M0S");
        assert_eq!(duration(90), "PT1H30M0S");
        assert_eq!(duration(-90), "-PT1H30M0S");
        for m in [0, 1, 59, 960, 1_000_000_000] {
            assert_eq!(crate::mspdi::duration_minutes(&duration(m)), Some(m));
        }
        assert_eq!(quantity_duration(200), "PT2H0M0S");
        assert_eq!(quantity_duration(-150), "-PT1H30M0S");
        for q in [0, 1, 99, 12_345, 100_000_000] {
            assert_eq!(crate::mspdi::quantity_of(&quantity_duration(q)), Some(q));
        }
        assert_eq!(clock(480), "08:00:00");
        assert_eq!(clock(1440), "00:00:00");
        assert_eq!(day_type(0), 2, "Monday");
        assert_eq!(day_type(6), 1, "Sunday");
    }

    #[test]
    fn text_is_escaped_and_cleaned() {
        let mut s = String::new();
        let _ = write!(Escaped(&mut s), "a<b>&\"c'\r\n\t\u{1}\u{FFFF}é");
        assert_eq!(s, "a&lt;b&gt;&amp;&quot;c&apos;&#13;\n\té");
        assert_eq!(text("  Dig \u{7} "), "Dig");
    }
}
