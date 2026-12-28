//! Microsoft Project XML (MSPDI) import, from Microsoft's published schema documentation
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/project-element>).
//!
//! Imported so far: the project's name and start date, hours per day and week and days per month,
//! its default task type and whether new tasks are effort-driven,
//! the project calendar's working week (its `WeekDays` with `DayType` 1 to 7 and their
//! `WorkingTimes`) and its exceptions (each `Exception`, recurring ones worked out to their days,
//! with its own working times; or, in older files, `DayType` 0 weekdays), and each task's name,
//! outline level and duration (in the unit its `DurationFormat` gives), constraint, deadline, task
//! type, effort-driven setting and fixed cost ([`fields`]), priority and leveling delay; the currency (`CurrencyCode`,
//! `CurrencySymbol`, `CurrencyDigits`); and the resources, their calendars, the assignments and
//! their costs ([`resources`]); the status date, and each task's progress, Milestone flag and
//! baselines and each assignment's baselines ([`tracking`]). Other base calendars and task
//! calendars are dropped, a report line each. The project summary task (UID 0) is skipped:
//! ProjectCraft rolls the project up itself. Everything else that the file holds and the project
//! can't is a report line.
//!
//! Durations are `xs:duration` values; Project writes them in hours, minutes and seconds
//! (`PT16H0M0S` is two 8-hour days). A day component (`P1D`) is 24 hours, as `xs:duration` has
//! it; years and months are refused as unreadable, having no fixed length.

use std::collections::{BTreeMap, HashSet};

use crate::custom::{self, FileValue, field_of};
use crate::lookup::{FileTable, Listed, Tables};
use crate::model::FieldTable;
use crate::model::{
    self, Calendar, Constraint, Currency, DEFAULT_CURRENCY_CODE, Date, DurationUnit, MAX_CURRENCY_DIGITS, MAX_MINUTES, MAX_OUTLINE_LEVEL, MAX_TASKS,
    MINUTES_IN_DAY, Options, Outline, Project, Task, TaskId, TaskType, WorkingTime,
};
use crate::mspdi_links::{self, FileRow};
use crate::xml::{self, Visitor};
use crate::{Direction, Format, Import, ImportError, Outcome, Report, ReportLine};

mod calendars;
mod fields;
pub(crate) mod number;
pub(crate) mod own;
mod resources;
mod tracking;

pub(crate) use calendars::ITEMS;

#[cfg(test)]
pub(crate) use tracking::quantity as quantity_of;

/// The MSPDI namespace Microsoft Project writes on its root `Project` element.
pub(crate) const NAMESPACE: &str = "http://schemas.microsoft.com/project";
/// Calendars kept for reading; more are only counted.
const MAX_CALENDARS: usize = 10_000;
/// Exceptions kept for reading across the file's calendars; more are only counted.
const MAX_STORED_EXCEPTIONS: usize = 2 * model::MAX_EXCEPTIONS;
/// Calendars named one to a report line before the rest share a line.
const NAMED_CALENDARS: usize = 50;
/// Tasks named in one report line before "and n more".
pub(crate) const NAMED_IN_LINE: usize = 3;

/// Whether the root element is MSPDI's: `Project`, in the MSPDI namespace or none.
fn root_is_mspdi(name: &str, ns: Option<&str>) -> Result<(), ImportError> {
    match (name, ns) {
        ("Project", None) => Ok(()),
        ("Project", Some(ns)) if ns == NAMESPACE => Ok(()),
        ("Project", Some(ns)) => Err(ImportError::NotMspdi(format!("Project in the namespace {}", ns.chars().take(80).collect::<String>()))),
        (other, _) => Err(ImportError::NotMspdi(other.chars().take(40).collect())),
    }
}

pub(crate) fn detect(bytes: &[u8]) -> bool {
    xml::text_of(bytes).and_then(xml::root).is_ok_and(|(name, ns)| root_is_mspdi(&name, ns.as_deref()).is_ok())
}

pub(crate) fn import(bytes: &[u8]) -> Result<Import, ImportError> {
    import_with(bytes, BTreeMap::new(), BTreeMap::new())
}

/// With splits read from elsewhere, by the task's Unique ID in the file, and work typed by day, by the
/// task's and the resource's.
pub(crate) fn import_with(bytes: &[u8], splits: BTreeMap<i64, Vec<model::Split>>, shapes: resources::Shapes) -> Result<Import, ImportError> {
    let text = xml::text_of(bytes)?;
    let (name, ns) = xml::root(text)?;
    root_is_mspdi(&name, ns.as_deref())?;
    let mut file = FileProject::default();
    file.res.splits = splits;
    file.res.shapes = shapes;
    xml::walk(text, &mut file)?;
    file.into_import()
}

/// Something about a task that the report mentions. The order is the report's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Note {
    NoDuration,
    BadDuration,
    NegativeDuration,
    LongDuration,
    Outline,
    Manual,
    Recurring,
    Details,
    CustomFields,
    Priority,
    LevelingDelay,
    Timephased,
    Subproject,
}

impl Note {
    const ALL: [Note; 13] = [
        Note::NoDuration,
        Note::BadDuration,
        Note::NegativeDuration,
        Note::LongDuration,
        Note::Outline,
        Note::Manual,
        Note::Recurring,
        Note::Details,
        Note::CustomFields,
        Note::Priority,
        Note::LevelingDelay,
        Note::Timephased,
        Note::Subproject,
    ];

    fn bit(self) -> u32 {
        1 << (self as u8)
    }

    /// Outcome, feature and why.
    fn line(self) -> (Outcome, &'static str, &'static str) {
        use Outcome::*;
        match self {
            Note::NoDuration => (Converted, "Duration", "the file gives none; 1 day used"),
            Note::BadDuration => (Converted, "Duration", "unreadable; 1 day used"),
            Note::NegativeDuration => (Converted, "Duration", "negative; read as 0 (a milestone)"),
            Note::LongDuration => (Converted, "Duration", "longer than ProjectCraft holds; cut to 100,000 days"),
            Note::Outline => (Converted, "Outline level", "deeper than the row above allows; moved up to fit the outline"),
            Note::Manual => (Converted, "Manually scheduled", "its dates are out of order or over a century from the project start; auto-scheduled"),
            Note::Recurring => {
                (Dropped, "Recurring task", "the recurrence is dropped; its occurrences are imported as ordinary tasks under a summary task")
            }
            Note::Details => (Converted, "Notes, hyperlink, WBS or contact", "longer than ProjectCraft holds; cut to fit"),
            Note::CustomFields => (Dropped, "Custom fields", custom::DROPPED),
            Note::Priority => (Converted, "Priority", "unreadable or outside 0 to 1,000; brought within it (500 if unreadable)"),
            Note::LevelingDelay => (
                Converted,
                "Leveling delay",
                "a percentage, negative, unreadable or longer than ProjectCraft holds; brought within 0 to 100,000 days (a percentage or an unreadable one is none)",
            ),
            Note::Timephased => (Dropped, "Timephased data", "ProjectCraft works out each day's work, actual and remaining, itself"),
            Note::Subproject => (Dropped, "Inserted project", "inserted projects are imported as ordinary tasks"),
        }
    }
}

/// A task as the file has it, with the fields read so far.
#[derive(Debug, Default)]
struct FileTask {
    uid: Option<i64>,
    id: Option<i64>,
    name: String,
    level: Option<i64>,
    duration: Option<String>,
    format: Option<i64>,
    null: bool,
    /// Its own calendar's UID (`-1`, none, is left out).
    calendar: Option<i64>,
    /// `IgnoreResourceCalendar`.
    ignore_resources: bool,
    /// [`Note`] bits.
    notes: u32,
    /// Constraint, deadline, task type and the like ([`fields`]).
    fields: fields::TaskFields,
    /// Its links and the file's dates for it.
    row: FileRow,
    /// `Priority`, 0 to 1,000, as the file writes it.
    priority: Option<String>,
    /// `LevelingDelay`, in tenths of a minute, and `LevelingDelayFormat`, the unit it shows in.
    leveling_delay: Option<String>,
    leveling_delay_format: Option<i64>,
    /// Progress, the Milestone flag and baselines ([`tracking`]).
    tracking: tracking::TaskTracking,
    /// Its custom field values, the one open last, ProjectCraft's own ([`own`]) among them.
    custom: Vec<FileValue>,
    /// `Active` is 0.
    inactive: bool,
    /// `Manual` is 1, with its `Start` and `Finish`, then `ManualStart` and `ManualFinish`; and
    /// whether the file has any of the latter's fields.
    manual: bool,
    dates: [Option<model::Moment>; 4],
    own_dates: bool,
    /// Notes, hyperlink and `WBS`, as the file writes them.
    details: model::Details,
}

impl FileTask {
    /// Its typed dates when it is manually scheduled: `ManualStart` and `ManualFinish`, or in a
    /// file without them its start and finish.
    fn manual(&self) -> Option<model::Manual> {
        let [s, f, own_s, own_f] = self.dates;
        self.manual.then_some(if self.own_dates { model::Manual { start: own_s, finish: own_f } } else { model::Manual { start: s, finish: f } })
    }

    fn note(&mut self, n: Note) {
        self.notes |= n.bit();
    }
}

#[derive(Debug, Default)]
struct FileWeekDay {
    day_type: Option<i64>,
    working: Option<bool>,
    /// From and to, as the file writes them; more than a day holds are refused later.
    times: Vec<(String, String)>,
    /// An exception's days (`DayType` 0, as files before Project 2007 have exceptions).
    from: Option<Date>,
    to: Option<Date>,
}

/// One `Exception`, as the file has it
/// (<https://learn.microsoft.com/office-project/xml-data-interchange/exception-element>).
#[derive(Debug, Default)]
struct FileException {
    name: String,
    from: Option<Date>,
    to: Option<Date>,
    by_occurrences: bool,
    occurrences: Option<i64>,
    /// `Type`: 1 daily, 2 yearly on a day, 3 yearly by position, 4 monthly on a day, 5 monthly
    /// by position, 6 weekly, 7 by day count, 8 by weekday count, 9 none.
    kind: Option<i64>,
    period: Option<i64>,
    days_of_week: Option<i64>,
    month: Option<i64>,
    month_day: Option<i64>,
    month_item: Option<i64>,
    month_position: Option<i64>,
    working: Option<bool>,
    times: Vec<(String, String)>,
}

#[derive(Debug, Default)]
struct FileCalendar {
    uid: Option<i64>,
    name: Option<String>,
    base: bool,
    /// `BaseCalendarUID`: the base calendar a resource calendar is based on.
    base_uid: Option<i64>,
    week: Vec<FileWeekDay>,
    /// The `Exceptions` collection, in file order.
    exceptions: Vec<FileException>,
    /// `WeekDay`s with `DayType` 0: exceptions as older files write them.
    old_exceptions: Vec<FileException>,
    /// Exceptions past [`MAX_STORED_EXCEPTIONS`], only counted.
    overflow: usize,
    work_weeks: Vec<FileWorkWeek>,
}

/// One `WorkWeek`: a week of its own between two dates.
#[derive(Debug, Default)]
struct FileWorkWeek {
    name: String,
    from: Option<Date>,
    to: Option<Date>,
    week: Vec<FileWeekDay>,
}

impl FileCalendar {
    fn stored(&self) -> usize {
        self.exceptions.len().saturating_add(self.old_exceptions.len())
    }
}

/// The project-level fields read.
#[derive(Debug, Default)]
struct Fields {
    name: Option<String>,
    title: Option<String>,
    properties: model::Properties,
    start: Option<String>,
    calendar_uid: Option<i64>,
    minutes_per_day: Option<i64>,
    minutes_per_week: Option<i64>,
    days_per_month: Option<i64>,
    duration_format: Option<i64>,
    work_format: Option<i64>,
    finish: Option<String>,
    from_finish: bool,
    currency: Option<String>,
    currency_symbol: Option<String>,
    currency_digits: Option<i64>,
    currency_position: model::SymbolPosition,
    /// The type and effort-driven setting new tasks get ([`fields`]).
    defaults: fields::ProjectDefaults,
    /// `WeekStartDay`: 0 Sunday … 6 Saturday.
    week_start: Option<i64>,
    status_date: Option<String>,
}

#[derive(Debug, Default)]
struct FileProject {
    fields: Fields,
    tasks: Vec<FileTask>,
    task: Option<FileTask>,
    /// The earliest task start, for a file without a project start.
    first_start: Option<Date>,
    calendars: Vec<FileCalendar>,
    calendar: Option<FileCalendar>,
    weekday: Option<FileWeekDay>,
    exception: Option<FileException>,
    /// Exceptions held across every calendar, against [`MAX_STORED_EXCEPTIONS`].
    stored_exceptions: usize,
    time: Option<(String, String)>,
    /// The resources and assignments ([`resources`]).
    res: resources::Reader,
    custom_fields: usize,
    /// The custom field definition open, and those read.
    definition: Option<FileDefinition>,
    definitions: Vec<FileDefinition>,
    tables: Tables,
    /// Links kept, and links past [`mspdi_links::MAX_FILE_LINKS`], only counted.
    links: usize,
    links_overflow: usize,
}

fn is(path: &[String], pattern: &[&str]) -> bool {
    path.len() == pattern.len() && path.iter().zip(pattern).all(|(a, b)| a == b)
}

/// `path` is `pattern` and one more element; that element's name.
fn child<'a>(path: &'a [String], pattern: &[&str]) -> Option<&'a str> {
    match path.split_last() {
        Some((last, parent)) if is(parent, pattern) => Some(last),
        _ => None,
    }
}

/// A custom field's definition as the file has it.
#[derive(Debug, Default)]
struct FileDefinition {
    id: Option<i64>,
    alias: String,
    formula: String,
    /// Summaries use the formula.
    formula_on_summaries: bool,
    /// Its lookup table: one named by GUID, or a list of its own.
    table: String,
    list: FileTable,
    /// `RollupType`, and whether summaries show it.
    rollup: Option<i64>,
    rolls_up: bool,
    /// `AutoRollDown`.
    rolls_down: bool,
}

const TASK: &[&str] = &["Project", "Tasks", "Task"];
const LINK: &[&str] = &["Project", "Tasks", "Task", "PredecessorLink"];
const TASK_BASELINE: &[&str] = &["Project", "Tasks", "Task", "Baseline"];
const TASK_CODE: &[&str] = &["Project", "Tasks", "Task", "OutlineCode"];
const LISTED: &[&str] = &["Project", "ExtendedAttributes", "ExtendedAttribute", "ValueList", "Value"];
const TASK_CUSTOM: &[&str] = &["Project", "Tasks", "Task", "ExtendedAttribute"];
const DEFINITION: &[&str] = &["Project", "ExtendedAttributes", "ExtendedAttribute"];
/// Custom field values read from one task; a task with more has the rest reported dropped.
pub(super) const MAX_CUSTOM: usize = 160;
/// Custom field definitions read; a file has at most one a field.
const MAX_DEFINITIONS: usize = 1_000;
const CALENDAR: &[&str] = &["Project", "Calendars", "Calendar"];
const WEEKDAY: &[&str] = &["Project", "Calendars", "Calendar", "WeekDays", "WeekDay"];
const WORKING_TIME: &[&str] = &["Project", "Calendars", "Calendar", "WeekDays", "WeekDay", "WorkingTimes", "WorkingTime"];
const WEEKDAY_PERIOD: &[&str] = &["Project", "Calendars", "Calendar", "WeekDays", "WeekDay", "TimePeriod"];
const EXCEPTION: &[&str] = &["Project", "Calendars", "Calendar", "Exceptions", "Exception"];
const EXCEPTION_PERIOD: &[&str] = &["Project", "Calendars", "Calendar", "Exceptions", "Exception", "TimePeriod"];
const EXCEPTION_TIME: &[&str] = &["Project", "Calendars", "Calendar", "Exceptions", "Exception", "WorkingTimes", "WorkingTime"];
const WORK_WEEK: &[&str] = &["Project", "Calendars", "Calendar", "WorkWeeks", "WorkWeek"];
const WORK_WEEK_PERIOD: &[&str] = &["Project", "Calendars", "Calendar", "WorkWeeks", "WorkWeek", "TimePeriod"];
const WORK_WEEK_DAY: &[&str] = &["Project", "Calendars", "Calendar", "WorkWeeks", "WorkWeek", "WeekDays", "WeekDay"];
const WORK_WEEK_TIME: &[&str] = &["Project", "Calendars", "Calendar", "WorkWeeks", "WorkWeek", "WeekDays", "WeekDay", "WorkingTimes", "WorkingTime"];

fn int(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// An `xs:boolean`: `1` or `true`.
fn truthy(text: &str) -> bool {
    matches!(text.trim(), "1" | "true")
}

/// The date of an `xs:dateTime` (`2026-11-02T08:00:00`).
fn date_of(text: &str) -> Option<Date> {
    text.trim().get(..10)?.parse().ok()
}

fn text_field(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_owned())
}

impl Visitor for FileProject {
    fn open(&mut self, path: &[String]) -> Result<(), ImportError> {
        if self.res.open(path) || self.tables.open(path) {
            return Ok(());
        }
        if is(path, TASK) {
            self.task = Some(FileTask::default());
        } else if let (Some(name), Some(task)) = (child(path, TASK), self.task.as_mut()) {
            let note = match name {
                "PredecessorLink" => {
                    task.row.open_link();
                    None
                }
                "Baseline" => {
                    task.tracking.baselines.open();
                    None
                }
                "ExtendedAttribute" | "OutlineCode" if task.custom.len() < MAX_CUSTOM => {
                    task.custom.push(FileValue::default());
                    None
                }
                "ExtendedAttribute" | "OutlineCode" | "EnterpriseExtendedAttribute" => Some(Note::CustomFields),
                "TimephasedData" => Some(Note::Timephased),
                "Project" => Some(Note::Subproject),
                _ => None,
            };
            if let Some(n) = note {
                task.note(n);
            }
        } else if child(path, TASK_BASELINE) == Some("TimephasedData") {
            if let Some(b) = self.task.as_mut().and_then(|t| t.tracking.baselines.current()) {
                b.timephased();
            }
        } else if is(path, CALENDAR) {
            self.calendar = Some(FileCalendar::default());
        } else if is(path, WEEKDAY) || is(path, WORK_WEEK_DAY) {
            self.weekday = Some(FileWeekDay::default());
        } else if is(path, WORKING_TIME) || is(path, EXCEPTION_TIME) || is(path, WORK_WEEK_TIME) {
            self.time = Some(Default::default());
        } else if is(path, EXCEPTION) {
            self.exception = Some(FileException::default());
        } else if let Some(cal) = self.calendar.as_mut() {
            if is(path, WORK_WEEK) {
                // One past the limit, so the import can say some are left out.
                if cal.work_weeks.len() <= model::MAX_RULES {
                    cal.work_weeks.push(FileWorkWeek::default());
                }
            }
        } else if is(path, DEFINITION) {
            self.definition = Some(FileDefinition::default());
        } else if is(path, LISTED)
            && let Some(d) = self.definition.as_mut()
        {
            d.list.open_value();
        }
        Ok(())
    }

    fn close(&mut self, path: &[String], text: &str) -> Result<(), ImportError> {
        if self.res.close(path, text) || self.tables.close(path, text) {
            return Ok(());
        }
        if is(path, TASK) {
            if let Some(t) = self.task.take() {
                if self.tasks.len() >= MAX_TASKS.saturating_add(1) {
                    return Err(ImportError::TooManyTasks);
                }
                self.tasks.push(t);
            }
        } else if is(path, LINK) {
            if let Some(t) = self.task.as_mut() {
                t.row.close_link(&mut self.links, &mut self.links_overflow);
            }
        } else if let Some(name) = child(path, LINK) {
            if let Some(t) = self.task.as_mut() {
                t.row.link_field(name, text);
            }
        } else if is(path, TASK_BASELINE) {
            if let Some(t) = self.task.as_mut() {
                t.tracking.baselines.close();
            }
        } else if let Some(name) = child(path, TASK_BASELINE) {
            if let Some(b) = self.task.as_mut().and_then(|t| t.tracking.baselines.current()) {
                b.read(name, text);
            }
        } else if let Some(name) = child(path, TASK_CUSTOM).or_else(|| child(path, TASK_CODE)) {
            if let Some(v) = self.task.as_mut().and_then(|t| t.custom.last_mut()) {
                v.read(name, text);
            }
        } else if is(path, DEFINITION) {
            match self.definition.take() {
                Some(d) if d.id.and_then(field_of).is_some() && self.definitions.len() < MAX_DEFINITIONS => self.definitions.push(d),
                _ => self.custom_fields = self.custom_fields.saturating_add(1),
            }
        } else if let Some(name) = child(path, LISTED) {
            if let Some(d) = self.definition.as_mut() {
                d.list.value_field(name, text);
            }
        } else if let Some(name) = child(path, DEFINITION) {
            if let Some(d) = self.definition.as_mut() {
                match name {
                    "FieldID" => d.id = int(text),
                    "Alias" => text.trim().clone_into(&mut d.alias),
                    "Formula" => text.trim().clone_into(&mut d.formula),
                    "Ltuid" => d.table = text.trim().to_lowercase(),
                    "RollupType" => d.rollup = int(text),
                    "AutoRollDown" => d.rolls_down = matches!(text.trim(), "1" | "true"),
                    "CalculationType" => (d.rolls_up, d.formula_on_summaries) = (text.trim() == "1", text.trim() == "2"),
                    "RestrictValues" => d.list.restrict(text),
                    _ => {}
                }
            }
        } else if let Some(name) = child(path, TASK) {
            self.task_field(name, text);
        } else if is(path, WORKING_TIME) || is(path, WORK_WEEK_TIME) {
            if let (Some(t), Some(day)) = (self.time.take(), self.weekday.as_mut())
                && day.times.len() <= model::MAX_WORKING_TIMES
            {
                day.times.push(t);
            }
        } else if is(path, EXCEPTION_TIME) {
            if let (Some(t), Some(e)) = (self.time.take(), self.exception.as_mut())
                && e.times.len() <= model::MAX_WORKING_TIMES
            {
                e.times.push(t);
            }
        } else if let Some(name) = child(path, WORKING_TIME).or_else(|| child(path, EXCEPTION_TIME)).or_else(|| child(path, WORK_WEEK_TIME)) {
            if let Some(t) = self.time.as_mut() {
                match name {
                    "FromTime" => t.0 = text.trim().to_owned(),
                    "ToTime" => t.1 = text.trim().to_owned(),
                    _ => {}
                }
            }
        } else if let Some(name) = child(path, WEEKDAY_PERIOD) {
            if let Some(d) = self.weekday.as_mut() {
                match name {
                    "FromDate" => d.from = date_of(text),
                    "ToDate" => d.to = date_of(text),
                    _ => {}
                }
            }
        } else if is(path, WEEKDAY) {
            if let Some(d) = self.weekday.take() {
                self.close_weekday(d);
            }
        } else if is(path, WORK_WEEK_DAY) {
            if let (Some(d), Some(w)) = (self.weekday.take(), self.calendar.as_mut().and_then(|c| c.work_weeks.last_mut()))
                && w.week.len() < 14
            {
                w.week.push(d);
            }
        } else if let Some(name) = child(path, WORK_WEEK_PERIOD) {
            if let Some(w) = self.calendar.as_mut().and_then(|c| c.work_weeks.last_mut()) {
                match name {
                    "FromDate" => w.from = date_of(text),
                    "ToDate" => w.to = date_of(text),
                    _ => {}
                }
            }
        } else if let Some(name) = child(path, WORK_WEEK) {
            if name == "Name"
                && let Some(w) = self.calendar.as_mut().and_then(|c| c.work_weeks.last_mut())
            {
                w.name = text.trim().chars().take(255).collect();
            }
        } else if let Some(name) = child(path, WEEKDAY).or_else(|| child(path, WORK_WEEK_DAY)) {
            if let Some(d) = self.weekday.as_mut() {
                match name {
                    "DayType" => d.day_type = int(text),
                    "DayWorking" => d.working = Some(truthy(text)),
                    _ => {}
                }
            }
        } else if let Some(name) = child(path, EXCEPTION_PERIOD) {
            if let Some(e) = self.exception.as_mut() {
                match name {
                    "FromDate" => e.from = date_of(text),
                    "ToDate" => e.to = date_of(text),
                    _ => {}
                }
            }
        } else if is(path, EXCEPTION) {
            if let Some(e) = self.exception.take() {
                self.store_exception(e, false);
            }
        } else if let Some(name) = child(path, EXCEPTION) {
            if let Some(e) = self.exception.as_mut() {
                exception_field(e, name, text);
            }
        } else if is(path, CALENDAR) {
            if let Some(c) = self.calendar.take() {
                self.close_calendar(c);
            }
        } else if let Some(name) = child(path, CALENDAR) {
            if let Some(c) = self.calendar.as_mut() {
                match name {
                    "UID" => c.uid = int(text),
                    "Name" => c.name = text_field(text).map(|n| n.chars().take(255).collect()),
                    "IsBaseCalendar" => c.base = truthy(text),
                    "BaseCalendarUID" => c.base_uid = int(text),
                    _ => {}
                }
            }
        } else if let Some(name) = child(path, &["Project"]) {
            self.project_field(name, text);
        }
        Ok(())
    }
}

fn exception_field(e: &mut FileException, name: &str, text: &str) {
    match name {
        "Name" => e.name = text.trim().chars().take(255).collect(),
        "EnteredByOccurrences" => e.by_occurrences = truthy(text),
        "Occurrences" => e.occurrences = int(text),
        "Type" => e.kind = int(text),
        "Period" => e.period = int(text),
        "DaysOfWeek" => e.days_of_week = int(text),
        "Month" => e.month = int(text),
        "MonthDay" => e.month_day = int(text),
        "MonthItem" => e.month_item = int(text),
        "MonthPosition" => e.month_position = int(text),
        "DayWorking" => e.working = Some(truthy(text)),
        _ => {}
    }
}

impl FileProject {
    /// A weekday of the calendar being read; `DayType` 0 is an exception over its `TimePeriod`.
    fn close_weekday(&mut self, d: FileWeekDay) {
        if d.day_type == Some(0) {
            let e = FileException { from: d.from, to: d.to, working: d.working, times: d.times, ..FileException::default() };
            self.store_exception(e, true);
        } else if let Some(cal) = self.calendar.as_mut()
            && cal.week.len() < 14
        {
            cal.week.push(d);
        }
    }

    /// Keeps an exception of the calendar being read, while the file's total allows.
    fn store_exception(&mut self, e: FileException, old: bool) {
        let Some(cal) = self.calendar.as_mut() else { return };
        if self.stored_exceptions >= MAX_STORED_EXCEPTIONS {
            cal.overflow = cal.overflow.saturating_add(1);
            return;
        }
        self.stored_exceptions += 1;
        if old {
            cal.old_exceptions.push(e);
        } else {
            cal.exceptions.push(e);
        }
    }

    /// Keeps a calendar read.
    fn close_calendar(&mut self, c: FileCalendar) {
        if self.calendars.len() < MAX_CALENDARS {
            self.calendars.push(c);
        } else {
            self.stored_exceptions = self.stored_exceptions.saturating_sub(c.stored());
        }
    }

    fn project_field(&mut self, name: &str, text: &str) {
        let f = &mut self.fields;
        match name {
            "Name" => f.name = text_field(text),
            "Title" => f.title = text_field(text),
            "StartDate" => f.start = text_field(text),
            "FinishDate" => f.finish = text_field(text),
            "CalendarUID" => f.calendar_uid = int(text),
            "MinutesPerDay" => f.minutes_per_day = int(text),
            "MinutesPerWeek" => f.minutes_per_week = int(text),
            "DaysPerMonth" => f.days_per_month = int(text),
            "DurationFormat" => f.duration_format = int(text),
            "WorkFormat" => f.work_format = int(text),
            "ScheduleFromStart" => f.from_finish = !truthy(text),
            "CurrencyCode" => f.currency = text_field(text).map(|c| c.chars().take(20).collect()),
            "CurrencySymbol" => f.currency_symbol = text_field(text).map(|c| c.chars().take(20).collect()),
            "CurrencyDigits" => f.currency_digits = int(text),
            "CurrencySymbolPosition" => {
                let at = int(text).and_then(|n| usize::try_from(n).ok());
                f.currency_position = at.and_then(|i| model::SymbolPosition::ALL.get(i)).copied().unwrap_or_default();
            }
            "WeekStartDay" => {
                f.week_start = int(text);
                f.defaults.read(name, text);
            }
            "StatusDate" => f.status_date = text_field(text),
            _ => {
                if let Some((_, own)) = f.properties.parts().into_iter().find(|(n, _)| *n == name) {
                    text.clone_into(own);
                } else {
                    f.defaults.read(name, text);
                }
            }
        }
    }

    fn task_field(&mut self, name: &str, text: &str) {
        let Some(t) = self.task.as_mut() else { return };
        let note = match name {
            "UID" => {
                t.uid = int(text);
                None
            }
            "ID" => {
                t.id = int(text);
                None
            }
            "Name" => {
                t.name = text.trim().to_owned();
                None
            }
            "OutlineLevel" => {
                t.level = int(text);
                None
            }
            "Duration" => {
                t.duration = Some(text.trim().to_owned());
                None
            }
            "DurationFormat" => {
                t.format = int(text);
                None
            }
            "IsNull" => {
                t.null = truthy(text);
                None
            }
            "ExternalTaskProject" => {
                t.details.external = (!text.trim().is_empty()).then(|| model::External::new(text.trim(), None, false));
                None
            }
            // From a `.mpp`: the published format has no such element.
            crate::mpp::THEIR_UID => {
                if let (Some(x), Some(id)) = (t.details.external.as_mut(), text.trim().parse().ok().filter(|n| *n > 0)) {
                    x.task = Some(model::TaskId(id));
                }
                None
            }
            "ManualStart" | "ManualFinish" | "ManualDuration" => {
                t.own_dates = true;
                match name {
                    "ManualStart" => t.dates[2] = tracking::moment(text),
                    "ManualFinish" => t.dates[3] = tracking::moment(text),
                    _ => {}
                }
                None
            }
            "Manual" => {
                t.manual = truthy(text);
                None
            }
            "Start" | "Finish" => {
                t.dates[usize::from(name == "Finish")] = tracking::moment(text);
                t.row.start_at = t.dates[0];
                t.row.date_field(name, text);
                if let Some(d) = date_of(text).filter(|_| name == "Start") {
                    self.first_start = Some(self.first_start.map_or(d, |f| f.min(d)));
                }
                None
            }
            "Recurring" => truthy(text).then_some(Note::Recurring),
            "IsSubproject" => {
                t.row.inserted = truthy(text);
                None
            }
            "SubprojectName" => {
                if !text.trim().is_empty() {
                    t.details.external = Some(model::External::new(text.trim(), None, true));
                }
                None
            }
            "Active" => {
                t.inactive = matches!(text.trim(), "0" | "false");
                None
            }
            "IgnoreResourceCalendar" => {
                t.ignore_resources = truthy(text);
                None
            }
            "CalendarUID" => {
                t.calendar = int(text).filter(|c| *c != -1);
                None
            }
            "Notes" | "Hyperlink" | "HyperlinkAddress" | "HyperlinkSubAddress" | "WBS" => {
                let d = &mut t.details;
                *match name {
                    "Notes" => &mut d.notes,
                    "Hyperlink" => &mut d.hyperlink.text,
                    "HyperlinkAddress" => &mut d.hyperlink.address,
                    "HyperlinkSubAddress" => &mut d.hyperlink.sub_address,
                    _ => &mut d.wbs,
                } = text.to_owned();
                None
            }
            "Contact" => {
                text.clone_into(&mut t.details.contact);
                None
            }
            // On unless the file says otherwise.
            "LevelingCanSplit" => {
                t.details.no_level_split = !truthy(text);
                None
            }
            "LevelAssignments" => {
                t.details.no_level_assignments = !truthy(text);
                None
            }
            "HideBar" => {
                t.details.hide_bar = truthy(text);
                None
            }
            "FixedCostAccrual" => {
                t.details.fixed_cost_accrual = fields::accrual(int(text));
                None
            }
            "PhysicalPercentComplete" => {
                t.details.earned_by.percent = int(text).and_then(|n| u8::try_from(n.clamp(0, 100)).ok()).unwrap_or(0);
                None
            }
            "EarnedValueMethod" => {
                t.details.earned_by.physical = int(text) == Some(1);
                None
            }
            "Priority" => {
                t.priority = text_field(text).map(|p| p.chars().take(64).collect());
                None
            }
            "LevelingDelay" => {
                t.leveling_delay = text_field(text).map(|d| d.chars().take(64).collect());
                None
            }
            "LevelingDelayFormat" => {
                t.leveling_delay_format = int(text);
                None
            }
            _ => {
                if !t.tracking.read(name, text) {
                    t.fields.read(name, text);
                }
                None
            }
        };
        if let Some(n) = note {
            t.note(n);
        }
    }

    /// ProjectCraft's own field, taken out of the definitions. Of several called so it has the highest
    /// number: Microsoft Project keeps no order of ours. One that holds anything else is the plan's.
    fn take_own_field(&mut self) -> Option<i64> {
        let mut called: Vec<(u32, usize, i64)> = Vec::new();
        for (i, d) in self.definitions.iter().enumerate() {
            let text = d.id.and_then(field_of).is_some_and(|(t, f)| t == FieldTable::Task && f.kind() == crate::model::FieldKind::Text);
            if let (Some(n), Some(id)) = (own::number(&d.alias).filter(|_| text), d.id) {
                called.push((n, i, id));
            }
        }
        called.sort_unstable_by_key(|(n, i, _)| (std::cmp::Reverse(*n), *i));
        let ours = |(n, _, id): &&(u32, usize, i64)| {
            let held = |v: &&FileValue| v.id == Some(*id) && !(v.value.trim().is_empty() && v.guid.is_empty() && v.value_id.is_none());
            let mut values = self.tasks.iter().flat_map(|t| &t.custom).filter(held).peekable();
            // An empty one is only written beside the one whose number it follows.
            let told = values.peek().is_some() || *n == 1 || self.definitions.iter().any(|d| own::number(&d.alias) == Some(n - 1));
            told && values.all(|v| own::is_ours(&v.value))
        };
        let (_, i, id) = *called.iter().find(ours)?;
        self.definitions.remove(i);
        Some(id)
    }

    fn into_import(mut self) -> Result<Import, ImportError> {
        let own_field = self.take_own_field();
        let mut lines = Vec::new();
        let f = &self.fields;
        let name = f.title.clone().or_else(|| f.name.as_deref().map(|n| n.strip_suffix(".xml").unwrap_or(n).to_owned()));
        let start = f.start.as_deref().and_then(date_of).or(self.first_start);
        if start.is_none() {
            lines.push(line(Outcome::Converted, "Project start", "Project", "the file gives no start date; 1970-01-01 used"));
        }
        let mut p = Project::new(name.unwrap_or_else(|| "Imported project".into()), start.unwrap_or(Date::EPOCH));
        p.status_date = f.status_date.as_deref().and_then(date_of);
        p.properties = f.properties.clone();
        if p.properties.fit() {
            lines.push(line(Outcome::Converted, "Project properties", "Project", "longer than ProjectCraft holds; cut to fit"));
        }
        p.options = options(f, &mut lines);
        p.finish = f.finish.as_deref().filter(|_| f.from_finish).and_then(date_of);
        if f.from_finish && p.finish.is_none() {
            lines.push(line(
                Outcome::Converted,
                "Scheduled from the finish date",
                "Project",
                "the file gives no finish date; scheduled from the start date instead",
            ));
        }
        p.currency = currency(f, &mut lines);
        p.currency.position = f.currency_position;
        f.defaults.apply(&mut p.options, p.currency.digits, &mut lines);
        let mut steps = 0;
        let bases = self.base_calendars(&mut p, &mut steps, &mut lines);
        let mut listed = self.field_names(&mut p, &mut lines);
        let mut saved = BTreeMap::new();
        let (mut columns, mut units) = (None, None);
        for t in &mut self.tasks {
            // A break between the work done and the rest, for a file without each day's work.
            if let (Some(uid), [Some(start), Some(finish), ..], Some((stop, resume))) = (t.uid, t.dates, t.fields.pause())
                && start < stop
                && resume < finish
            {
                self.res.alone.push((uid, vec![(start, stop), (resume, finish)]));
            }
            for v in std::mem::take(&mut t.custom) {
                match (v.id, own_field) {
                    (Some(id), Some(own_id)) if id == own_id => {
                        let o = own::parse(&v.value);
                        for (slot, d) in &o.saved {
                            saved.entry(*slot).or_insert(*d);
                        }
                        if let Some(c) = o.columns {
                            columns.get_or_insert(c);
                        }
                        if let Some(u) = o.units {
                            units.get_or_insert(u);
                        }
                        t.tracking.own_mark = Some(o.mark);
                    }
                    _ if listed.keep(&mut p, FieldTable::Task, &v, &mut t.details.custom) => {}
                    _ => t.note(Note::CustomFields),
                }
            }
        }
        let (tasks, task_lines, on, rows, tracked) = tasks(std::mem::take(&mut self.tasks), &p.options, p.start, p.currency.digits, &p.calendar)?;
        lines.extend(task_lines);
        let resource_calendars = self.res.calendar_uids();
        lines.extend(self.unused_calendars(&resource_calendars));
        let built = self.resource_calendars(&p, &resource_calendars, &bases, &mut steps);
        let count = tasks.len();
        p.next_id = tasks.iter().map(|t| t.id.0).max().unwrap_or(0).saturating_add(1);
        p.tasks = tasks;
        FileProject::task_calendars(&mut p, &on, &bases, &mut lines);
        lines.extend(self.collections());
        lines.extend(outline_lines(&mut p));
        lines.extend(mspdi_links::links(&mut p, &rows, self.links_overflow));
        let uids: Vec<_> = rows.iter().map(|r| (r.uid, r.start_at)).collect();
        let (resource_lines, actuals) = resources::apply(&mut p, std::mem::take(&mut self.res), &uids, &built, &mut listed);
        lines.extend(resource_lines);
        // One without a plan, dates or room for another's is an ordinary task.
        for (t, r) in p.tasks.iter_mut().zip(&rows) {
            t.details.external.take_if(|x| if x.inserted { !r.inserted } else { !r.external });
        }
        // An inserted plan's tasks, where the file has them, aren't known as its own.
        let outline = model::Outline::of(&p);
        for (_, t) in p.tasks.iter_mut().enumerate().filter(|(row, t)| t.is_inserted() && outline.is_summary(*row)) {
            // lean: one scheduled by hand is too, by its tasks; keep whose dates they were if it matters.
            (t.details.external, t.manual) = (None, None);
        }
        for id in p.bad_external() {
            if let Some(t) = p.tasks.iter_mut().find(|t| t.id == id) {
                t.details.external = None;
            }
        }
        let lost: Vec<usize> = p.tasks.iter().zip(&rows).enumerate().filter(|(_, (t, r))| r.external && !t.is_external()).map(|(i, _)| i).collect();
        if !lost.is_empty() {
            let why = "kept as an ordinary task, without its link to the other plan";
            lines.push(line(Outcome::Dropped, "Task of another plan", &rows_named(&p.tasks, &lost), why));
        }
        let (inserted, whole): (Vec<usize>, Vec<usize>) =
            rows.iter().enumerate().filter(|(_, r)| r.inserted).map(|(i, _)| i).partition(|i| p.tasks.get(*i).is_some_and(|t| t.is_inserted()));
        if !inserted.is_empty() {
            let why = "the file has its name and dates only: update the links between projects to bring its tasks";
            lines.push(line(Outcome::Converted, "Inserted project", &rows_named(&p.tasks, &inserted), why));
        }
        if !whole.is_empty() {
            let why = "inserted projects are imported as ordinary tasks";
            lines.push(line(Outcome::Dropped, "Inserted project", &rows_named(&p.tasks, &whole), why));
        }
        let digits = p.currency.digits;
        lines.extend(tracking::apply(&mut p, &tracked, digits));
        // Saved dates of the slots some task holds a baseline in.
        saved.retain(|slot, _| p.tasks.iter().any(|t| t.baselines.iter().any(|b| b.slot == *slot)));
        p.baselines_saved = saved;
        if let Some(c) = columns {
            p.columns = c;
        }
        if let Some(u) = units {
            p.options.units_format = u;
        }
        // One that can't be scheduled keeps the file's start: scheduling says why.
        let _ = p.settle_start();
        // Scheduled once, to compare the file's dates and actual amounts with ProjectCraft's.
        let compare_amounts = tracking::has_actual_amounts(&tracked, &actuals);
        if compare_amounts || mspdi_links::has_dates(&rows) {
            let mut s = model::schedule(&p);
            if let Ok(plain) = &s
                && compare_amounts
                && tracking::typed_work(&mut p, plain, &actuals)
            {
                s = model::schedule(&p);
            }
            if let Ok(plain) = &s
                && compare_amounts
                && tracking::typed_costs(&mut p, plain, &tracked, &actuals)
            {
                s = model::schedule(&p);
            }
            if let (true, Ok(s)) = (compare_amounts, &s) {
                lines.extend(tracking::compare(&p, s, &tracked, &actuals));
            }
            lines.extend(mspdi_links::date_lines(&p, &rows, &s));
        }
        // Days read that no cost was seen to be.
        p.normalize_actual_costs();
        lines.sort_by_key(|l| l.outcome);
        let buffers = crate::chain_fields::take(&mut p);
        p.recover_chain(&buffers);
        Ok(Import { project: p, report: Report { direction: Direction::Import, format: Format::Mspdi, tasks: count, lines } })
    }

    /// The names the file gives its custom fields, and what else it says of them.
    fn field_names(&self, p: &mut Project, lines: &mut Vec<ReportLine>) -> Listed {
        let (mut unnamed, mut cut, mut unrolled) = (0usize, 0usize, 0usize);
        let mut listed = Listed::default();
        if p.set_wbs_codes(self.tables.wbs.clone()).is_err() {
            lines.push(line(
                Outcome::Dropped,
                "WBS code definition",
                "Project",
                "longer than a code can be, or a blank between levels; the tasks keep their codes",
            ));
        } else if self.tables.wbs_by_hand && !self.tables.wbs.mask.is_empty() {
            lines.push(line(Outcome::Converted, "WBS code definition", "Project", "new tasks are given codes, which the file has off"));
        }
        // An older file's tables, which name their field.
        for t in self.tables.by_field() {
            if let Some((table, field)) = t.id.and_then(field_of) {
                cut += usize::from(!listed.add(p, table, field, t));
                if !t.alias.is_empty() && p.set_field_name(table, field, &t.alias).is_err() {
                    unnamed += 1;
                }
            }
        }
        for d in &self.definitions {
            if let Some((table, field)) = d.id.and_then(field_of).filter(|_| d.rolls_up) {
                // A file that says no type means the first.
                let rollup = usize::try_from(d.rollup.unwrap_or(0)).ok().and_then(|n| model::Rollup::ALL.get(n).copied());
                if table == FieldTable::Resource || rollup.is_none() || p.set_rollup(field, rollup).is_err() {
                    unrolled += 1;
                }
            }
            if let Some((FieldTable::Task, field)) = d.id.and_then(field_of).filter(|_| d.rolls_down) {
                // An outline code's isn't held; no assignment here has one to lose.
                let _ = p.set_roll_down(field, true);
            }
            let list = self.tables.named(&d.table).or(Some(&d.list).filter(|l| !l.is_empty()));
            if let Some(((table, field), list)) = d.id.and_then(field_of).zip(list) {
                cut += usize::from(!listed.add(p, table, field, list));
            }
            if let Some((table, field)) = d.id.and_then(field_of)
                && !d.alias.is_empty()
                && p.set_field_name(table, field, &d.alias).is_err()
            {
                unnamed = unnamed.saturating_add(1);
            }
        }
        // Once every field they read has its name.
        let mut kept = 0usize;
        for d in self.definitions.iter().filter(|d| !d.formula.is_empty()) {
            let set = match d.id.and_then(field_of) {
                Some((table, field)) => p.set_kept_formula(table, field, &crate::formula::from_file(&d.formula), d.formula_on_summaries).is_ok(),
                None => false,
            };
            kept += usize::from(!set);
        }
        for (n, outcome, feature, why) in [
            (unnamed, Outcome::Dropped, "Custom field names", "another field's name, or too long; the field keeps its original name"),
            (kept, Outcome::Converted, "Formulas", "with something ProjectCraft doesn't have: the values they last gave are kept, as if typed"),
            (unrolled, Outcome::Dropped, "Roll-ups", "of resources in groups, or of a kind the field can't have"),
            (
                cut,
                Outcome::Dropped,
                "Lookup tables",
                "values listed twice, past the 1,000 a field's list holds, too deep or unreadable are left out of it",
            ),
        ] {
            if n > 0 {
                lines.push(line(outcome, feature, &plural(n, "field"), why));
            }
        }
        listed
    }

    /// The project's custom field definitions, as report lines.
    fn collections(&self) -> Vec<ReportLine> {
        let mut out = Vec::new();
        if self.custom_fields > 0 {
            out.push(line(
                Outcome::Dropped,
                "Custom field definitions",
                &plural(self.custom_fields, "field"),
                "enterprise or assignment fields, which ProjectCraft doesn't hold",
            ));
        }
        if self.tables.enterprise > 0 {
            out.push(line(
                Outcome::Dropped,
                "Enterprise lookup tables",
                &plural(self.tables.enterprise, "table"),
                "ProjectCraft holds a project's own tables only",
            ));
        }
        out
    }
}

pub(crate) fn line(outcome: Outcome, feature: &str, place: &str, why: &str) -> ReportLine {
    ReportLine { outcome, feature: feature.into(), place: place.into(), why: why.into() }
}

pub(crate) fn plural(n: usize, what: &str) -> String {
    if n == 1 { format!("1 {what}") } else { format!("{n} {what}s") }
}

/// The project's currency: the file's `CurrencyCode` with its `CurrencySymbol` and
/// `CurrencyDigits` (<https://learn.microsoft.com/office-project/xml-data-interchange/currencydigits-element>),
/// as far as they can be used; pounds sterling for a file without one.
fn currency(f: &Fields, lines: &mut Vec<ReportLine>) -> Currency {
    let mut report = |why: String| lines.push(line(Outcome::Converted, "Currency", "Project", &why));
    let digits = match f.currency_digits {
        None => None,
        Some(d) => match u32::try_from(d).ok().filter(|d| *d <= MAX_CURRENCY_DIGITS) {
            Some(d) => Some(d),
            None => {
                report(format!("{d} decimal places is more than a currency has; the currency's own are used"));
                None
            }
        },
    };
    let symbol = f.currency_symbol.as_deref();
    let code = match f.currency.as_deref() {
        Some(code) => code,
        None if symbol.is_none() && digits.is_none() => return Currency::default(),
        None => {
            report(format!("the file gives no currency code; {DEFAULT_CURRENCY_CODE} is used with the file's symbol and decimal places"));
            DEFAULT_CURRENCY_CODE
        }
    };
    if let Ok(c) = Currency::new(code, symbol, digits) {
        return c;
    }
    if let Ok(c) = Currency::new(code, None, digits) {
        report(format!("the symbol `{}` could be mistaken for part of an amount or is too long; {} used", symbol.unwrap_or(""), c.symbol));
        return c;
    }
    report(format!("`{code}` isn't a currency code (three letters, such as GBP); the project is in pounds sterling"));
    Currency::default()
}

/// Hours per day and week and days per month, when the file's are in range.
fn options(f: &Fields, lines: &mut Vec<ReportLine>) -> Options {
    let d = Options::default();
    let pick = |v: Option<i64>, default: u32| v.and_then(|v| u32::try_from(v).ok()).unwrap_or(default);
    let o = Options {
        minutes_per_day: pick(f.minutes_per_day, d.minutes_per_day),
        minutes_per_week: pick(f.minutes_per_week, d.minutes_per_week),
        days_per_month: pick(f.days_per_month, d.days_per_month),
        // An elapsed or unknown one is days or hours.
        duration_unit: Some(unit_of(f.duration_format).0).filter(|u| !u.entry_name().is_empty()).unwrap_or(d.duration_unit),
        // Minutes to months are 1 to 5
        // (<https://learn.microsoft.com/office-project/xml-data-interchange/workformat-element>).
        work_unit: f
            .work_format
            .and_then(|n| usize::try_from(n).ok()?.checked_sub(1))
            .and_then(|i| DurationUnit::ENTRY.get(i))
            .map_or(d.work_unit, |(u, _)| *u),
        ..d
    };
    if o.check().is_ok() {
        o
    } else {
        lines.push(line(
            Outcome::Converted,
            "Hours per day and week, days per month",
            "Project",
            "out of range (a day of 1 to 24 hours, a week of 1 to 168, a month of 1 to 31 days); 8, 40 and 20 used",
        ));
        d
    }
}

/// `08:00:00` as minutes since midnight; a `ToTime` of midnight is the end of the day.
fn clock(text: &str, is_end: bool) -> Option<u16> {
    let mut parts = text.trim().split(':');
    let num = |p: Option<&str>| p.filter(|s| (1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).and_then(|s| s.parse::<u16>().ok());
    let (h, m) = (num(parts.next())?, num(parts.next())?);
    let _seconds = parts.next();
    if parts.next().is_some() || h > 24 || m > 59 {
        return None;
    }
    let total = h * 60 + m;
    match total {
        0 if is_end => Some(MINUTES_IN_DAY),
        t if t <= MINUTES_IN_DAY => Some(t),
        _ => None,
    }
}

const WEEKDAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// The working week of the file's project calendar. `DayType` 1 is Sunday, 2 Monday … 7 Saturday
/// (<https://learn.microsoft.com/office-project/xml-data-interchange/daytype-element>); a
/// weekday the file leaves out keeps the Standard calendar's day.
fn week(cal: &FileCalendar, lines: &mut Vec<ReportLine>) -> Calendar {
    let standard = Calendar::default();
    let mut times: [Vec<WorkingTime>; 7] = std::array::from_fn(|i| standard.weekday_times(i).to_vec());
    for d in &cal.week {
        let Some(i) = weekday_index(d) else { continue };
        match (day_times(d), times.get_mut(i)) {
            (Some(day), Some(slot)) => *slot = day,
            _ => lines.push(line(
                Outcome::Converted,
                "Working times",
                WEEKDAY_NAMES.get(i).copied().unwrap_or("A weekday"),
                "unreadable, overlapping or out of order; the Standard times are used",
            )),
        }
    }
    let mut c = Calendar::default();
    let working: [bool; 7] = std::array::from_fn(|i| times.get(i).is_some_and(|t| !t.is_empty()));
    if c.set_working(working).is_err() {
        lines.push(line(Outcome::Converted, "Project calendar", "Project", "no working weekday; the Standard week is used"));
        return Calendar::default();
    }
    for (i, t) in times.into_iter().enumerate() {
        if !t.is_empty() {
            // Checked above; a refusal leaves the Standard times.
            let _ = c.set_weekday_times(i, t);
        }
    }
    c
}

/// A weekday's index, Monday first, from its `DayType` (1 Sunday … 7 Saturday).
fn weekday_index(d: &FileWeekDay) -> Option<usize> {
    d.day_type.filter(|t| (1..=7).contains(t)).and_then(|t| usize::try_from((t + 5) % 7).ok())
}

/// A weekday's working times (none: non-working), or `None` if unreadable. A working day with no
/// times of its own has the default times.
fn day_times(d: &FileWeekDay) -> Option<Vec<WorkingTime>> {
    match d.working {
        Some(false) => Some(Vec::new()),
        _ if d.times.is_empty() => Some(model::DEFAULT_WORKING_TIMES.to_vec()),
        _ => d
            .times
            .iter()
            .map(|(from, to)| WorkingTime::new(clock(from, false)?, clock(to, true)?).ok())
            .collect::<Option<Vec<_>>>()
            .filter(|t| model::check_working_times(t).is_ok()),
    }
}

/// Minutes in an `xs:duration` (`PT16H0M0S`, `-PT1H30M`, `P1DT2H`, `PT0.5S`), rounded to the
/// nearest minute; `None` when unreadable, or when it has years or months (no fixed length).
pub(crate) fn duration_minutes(text: &str) -> Option<i64> {
    let ms = duration_ms(text)?;
    let minutes = (ms.abs() + 30_000) / 60_000;
    let minutes = i64::try_from(minutes).unwrap_or(i64::MAX);
    Some(if ms < 0 { -minutes } else { minutes })
}

/// Thousandths of a second in an `xs:duration`, signed; `None` as for [`duration_minutes`].
pub(crate) fn duration_ms(text: &str) -> Option<i128> {
    let t = text.trim();
    let (negative, t) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let t = t.strip_prefix('P')?;
    let (date, time) = match t.split_once('T') {
        Some((d, tm)) if !tm.is_empty() => (d, tm),
        Some(_) => return None,
        None => (t, ""),
    };
    if date.is_empty() && time.is_empty() {
        return None;
    }
    // Thousandths of a second.
    let mut ms: i128 = 0;
    for (part, units) in [(date, &[('Y', 0i128), ('M', 0), ('D', 86_400)][..]), (time, &[('H', 3_600), ('M', 60), ('S', 1)][..])] {
        let mut number = String::new();
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                if number.len() >= 20 {
                    return None;
                }
                number.push(c);
                continue;
            }
            let &(_, seconds) = units.iter().find(|(u, _)| *u == c)?;
            let value = thousandths(&number, c == 'S' && seconds == 1)?;
            if seconds == 0 && value != 0 {
                return None;
            }
            ms = ms.checked_add(value.checked_mul(seconds)?)?;
            number.clear();
        }
        if !number.is_empty() {
            return None;
        }
    }
    Some(if negative { -ms } else { ms })
}

/// `12` or `1.5` as thousandths (`12000`, `1500`); a fraction only where `fraction` allows.
fn thousandths(number: &str, fraction: bool) -> Option<i128> {
    let (whole, frac) = number.split_once('.').unwrap_or((number, ""));
    if whole.is_empty() || (!fraction && number.contains('.')) || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole: i128 = whole.parse().ok()?;
    let digits: String = frac.chars().chain("000".chars()).take(3).collect();
    whole.checked_mul(1000)?.checked_add(digits.parse::<i128>().ok()?)
}

/// The unit a `DurationFormat` or `LagFormat` shows, and whether it is an estimate; none or
/// unknown as days
/// (<https://learn.microsoft.com/office-project/xml-data-interchange/durationformat-element>).
pub(crate) fn unit_of(format: Option<i64>) -> (DurationUnit, bool) {
    let Some(f) = format else { return (DurationUnit::Days, false) };
    let estimated = (35..=52).contains(&f);
    let unit = match if estimated { f - 32 } else { f } {
        3 => DurationUnit::Minutes,
        4 => DurationUnit::ElapsedMinutes,
        5 => DurationUnit::Hours,
        6 => DurationUnit::ElapsedHours,
        8 => DurationUnit::ElapsedDays,
        9 => DurationUnit::Weeks,
        10 => DurationUnit::ElapsedWeeks,
        11 => DurationUnit::Months,
        12 => DurationUnit::ElapsedMonths,
        19 => DurationUnit::Percent,
        20 => DurationUnit::ElapsedPercent,
        _ => DurationUnit::Days,
    };
    (unit, estimated)
}

/// The project's tasks, the report lines about them, and by row each one's own calendar and its
/// links and dates in the file.
type Tasks = (Vec<Task>, Vec<ReportLine>, Vec<(Option<i64>, bool)>, Vec<FileRow>, Vec<tracking::TaskTracking>);

/// The file's tasks as the project's, in the file's ID order. An elapsed duration is read as the
/// same number of working units.
fn tasks(file: Vec<FileTask>, options: &Options, start: Date, digits: u32, calendar: &Calendar) -> Result<Tasks, ImportError> {
    let mut lines = Vec::new();
    let (mut summary, mut blank) = (false, 0usize);
    let mut kept: Vec<FileTask> = Vec::with_capacity(file.len());
    for t in file {
        if t.uid == Some(0) {
            summary = true;
        } else if t.null {
            blank += 1;
        } else {
            kept.push(t);
        }
    }
    if summary {
        lines.push(line(Outcome::Dropped, "Project summary task", "UID 0", "ProjectCraft rolls the whole project up itself"));
    }
    if blank > 0 {
        lines.push(line(Outcome::Dropped, "Blank rows", &plural(blank, "row"), "ProjectCraft has no blank rows"));
    }
    if kept.len() > MAX_TASKS {
        return Err(ImportError::TooManyTasks);
    }
    if kept.iter().all(|t| t.id.is_some()) {
        kept.sort_by_key(|t| t.id);
    }
    // The file's Unique IDs, when every one is usable: positive, unique, and leaving room to add.
    let room = u32::MAX - u32::try_from(MAX_TASKS).unwrap_or(u32::MAX / 2);
    let mut seen = HashSet::new();
    let keep_uids = kept.iter().all(|t| t.uid.and_then(|u| u32::try_from(u).ok()).is_some_and(|u| u >= 1 && u < room && seen.insert(u)));
    if !keep_uids && !kept.is_empty() {
        lines.push(line(Outcome::Converted, "Unique IDs", "Tasks", "missing, repeated or out of range in the file; the tasks are numbered from 1"));
    }
    let day = options.day();
    let mut out = Vec::with_capacity(kept.len());
    let mut notes = Vec::with_capacity(kept.len());
    let mut field_notes = Vec::with_capacity(kept.len());
    let mut on = Vec::with_capacity(kept.len());
    let mut rows = Vec::with_capacity(kept.len());
    let mut tracked = Vec::with_capacity(kept.len());
    for (row, mut t) in kept.into_iter().enumerate() {
        let (unit, estimated) = unit_of(t.format);
        // A duration is never a percentage.
        let unit = if unit.is_percent() { DurationUnit::Days } else { unit };
        let read = t.duration.as_deref().map(duration_minutes);
        let duration = match read {
            None => {
                t.note(Note::NoDuration);
                day
            }
            Some(None) => {
                t.note(Note::BadDuration);
                day
            }
            Some(Some(m)) if m < 0 => {
                t.note(Note::NegativeDuration);
                0
            }
            Some(Some(m)) if m > MAX_MINUTES => {
                t.note(Note::LongDuration);
                MAX_MINUTES
            }
            Some(Some(m)) => m,
        };
        if t.details.fit() {
            t.note(Note::Details);
        }
        let id = match (keep_uids, t.uid.and_then(|u| u32::try_from(u).ok())) {
            (true, Some(u)) => u,
            _ => u32::try_from(row).unwrap_or(u32::MAX - 1).saturating_add(1),
        };
        let level = t.level.unwrap_or(1).clamp(1, i64::from(MAX_OUTLINE_LEVEL));
        let mut task = Task {
            id: TaskId(id),
            name: std::mem::take(&mut t.name),
            duration,
            duration_unit: unit,
            preds: Default::default(),
            constraint: Constraint::Asap,
            outline_level: u32::try_from(level).unwrap_or(1),
            deadline: None,
            fixed_cost: 0,
            task_type: TaskType::FixedUnits,
            effort_driven: false,
            priority: model::DEFAULT_PRIORITY,
            leveling_delay: 0,
            leveling_elapsed: false,
            milestone: None,
            actual_start: None,
            actual_finish: None,
            actual_duration: 0,
            baselines: Default::default(),
            calendar: None,
            ignore_resource_calendar: false,
            estimated,
            inactive: t.inactive,
            // Another plan's is held where it is there.
            manual: t.manual().or_else(|| {
                ((t.fields.external || t.row.inserted) && t.details.external.is_some())
                    .then_some(model::Manual { start: t.dates[0], finish: t.dates[1] })
            }),
            splits: Vec::new(),
            details: std::mem::take(&mut t.details),
            chain: Default::default(),
        };
        if let Some(text) = t.priority.as_deref() {
            match int(text).map(|p| p.clamp(0, i64::from(model::MAX_PRIORITY))) {
                Some(p) => {
                    task.priority = u32::try_from(p).unwrap_or(model::DEFAULT_PRIORITY);
                    if int(text) != Some(p) {
                        t.note(Note::Priority);
                    }
                }
                None => t.note(Note::Priority),
            }
        }
        if let Some(text) = t.leveling_delay.as_deref() {
            // Microsoft Project counts a task's as calendar time, whatever unit the file says.
            let format = t.leveling_delay_format.filter(|f| matches!(f, 19 | 20 | 51 | 52));
            let (delay, exact) = leveling_delay(text, format, options);
            (task.leveling_delay, task.leveling_elapsed) = (delay, delay > 0);
            if !exact {
                t.note(Note::LevelingDelay);
            }
        }
        field_notes.push(fields::apply(&t.fields, &mut task, start, digits, calendar));
        out.push(task);
        notes.push(t.notes);
        on.push((t.calendar, t.ignore_resources));
        t.row.uid = t.uid;
        t.row.external = t.fields.external;
        rows.push(std::mem::take(&mut t.row));
        tracked.push(std::mem::take(&mut t.tracking));
    }
    lines.extend(task_lines(&out, &notes));
    lines.extend(fields::lines(&out, &field_notes));
    Ok((out, lines, on, rows, tracked))
}

/// A `LevelingDelay` or an assignment's `Delay`, in tenths of a minute as MSPDI's other spans are (`LinkLag`,
/// `TotalSlack`), shown in its `LevelingDelayFormat`: working minutes, and whether it was read
/// as it is. An elapsed delay is the same number of working units, as an elapsed lag is; a
/// percentage, or an unreadable one, is none; all within 0 to [`MAX_MINUTES`].
fn leveling_delay(text: &str, format: Option<i64>, options: &Options) -> (i64, bool) {
    let Some(tenths) = int(text).or_else(|| text.trim().parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.round() as i64)) else {
        return (0, false);
    };
    let minutes = tenths.saturating_add(if tenths < 0 { -5 } else { 5 }) / 10;
    let base = format.map(|f| if (35..=52).contains(&f) { f - 32 } else { f });
    if matches!(base, Some(19 | 20)) {
        return (0, tenths == 0);
    }
    let (unit, _) = unit_of(base);
    let elapsed = unit.is_elapsed();
    let working = if elapsed { mspdi_links::elapsed_to_working(minutes, unit, options) } else { minutes };
    let kept = working.clamp(0, MAX_MINUTES);
    (kept, kept == working && (!elapsed || minutes == 0))
}

/// Rows whose level breaks the outline rule are moved up to fit, each with a report line.
fn outline_lines(p: &mut Project) -> Vec<ReportLine> {
    let legal = Outline::of(p).levels;
    let mut moved: Vec<u32> =
        p.tasks.iter().map(|t| if t.manual.is_some_and(|m| p.check_manual(&m).is_err()) { Note::Manual.bit() } else { 0 }).collect();
    for (t, _) in p.tasks.iter_mut().zip(&moved).filter(|(_, m)| **m != 0) {
        t.manual = None;
    }
    for ((t, l), m) in p.tasks.iter_mut().zip(legal).zip(moved.iter_mut()) {
        if t.outline_level != l {
            t.outline_level = l;
            *m |= Note::Outline.bit();
        }
    }
    // A code that is the one the task's place gives it is no code of its own.
    p.settle_wbs();
    // Nor does a summary keep `Active`: it is inactive when its subtasks are.
    let outline = Outline::of(p);
    for (row, t) in p.tasks.iter_mut().enumerate() {
        if outline.is_summary(row) {
            t.inactive = false;
            // Worked out again from the subtasks.
            t.details.custom.retain(|f, _| p.task_fields.get(f).is_none_or(|s| s.rollup.is_none()));
        }
    }
    task_lines(&p.tasks, &moved)
}

/// One line per note, naming the first few tasks that have it.
fn task_lines(tasks: &[Task], notes: &[u32]) -> Vec<ReportLine> {
    let mut out = Vec::new();
    for n in Note::ALL {
        let rows: Vec<usize> = notes.iter().enumerate().filter(|(_, bits)| *bits & n.bit() != 0).map(|(i, _)| i).collect();
        if rows.is_empty() {
            continue;
        }
        let (outcome, feature, why) = n.line();
        out.push(line(outcome, feature, &rows_named(tasks, &rows), why));
    }
    out
}

/// The first few of these rows' tasks by ID and name, and how many more.
pub(crate) fn rows_named(tasks: &[Task], rows: &[usize]) -> String {
    let named: Vec<String> =
        rows.iter().filter_map(|&r| tasks.get(r).map(|t| format!("ID {} {}", r + 1, t.name.chars().take(40).collect::<String>()))).collect();
    named_list(named, rows.len(), "more task")
}

/// The first [`NAMED_IN_LINE`] of `names`, then "and n more …" for the rest of `total`.
pub(crate) fn named_list(names: Vec<String>, total: usize, more: &str) -> String {
    let mut place = names.into_iter().take(NAMED_IN_LINE).collect::<Vec<_>>().join(", ");
    if total > NAMED_IN_LINE {
        place = format!("{place} and {}", plural(total - NAMED_IN_LINE, more));
    }
    place
}

/// The first [`NAMED_CALENDARS`] lines, and one more line for the rest.
fn capped(mut lines: Vec<ReportLine>, feature: &str) -> Vec<ReportLine> {
    if lines.len() > NAMED_CALENDARS {
        let rest = lines.len() - NAMED_CALENDARS;
        let why = lines.get(NAMED_CALENDARS).map(|l| l.why.clone()).unwrap_or_default();
        lines.truncate(NAMED_CALENDARS);
        lines.push(line(Outcome::Dropped, feature, &plural(rest, "more calendar"), &why));
    }
    lines
}

/// `100000` as `100,000`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_as_xs_duration_to_the_minute() {
        for (text, minutes) in [
            ("PT16H0M0S", Some(960)),
            ("PT8H", Some(480)),
            ("PT0H0M0S", Some(0)),
            ("PT1H30M", Some(90)),
            ("PT29S", Some(0)),
            ("PT30S", Some(1)),
            ("PT0.5S", Some(0)),
            ("PT90.5S", Some(2)),
            ("P1DT2H", Some(1560)),
            ("P0Y0M2D", Some(2880)),
            ("-PT1H", Some(-60)),
            (" PT8H0M0S ", Some(480)),
            ("P1Y", None),
            ("P1M", None),
            ("PT1.5H", None),
            ("PT", None),
            ("P", None),
            ("8h", None),
            ("PTH", None),
            ("PT8", None),
            ("PT99999999999999999999H", Some(i64::MAX)),
            ("PT999999999999999999999H", None),
            ("", None),
        ] {
            assert_eq!(duration_minutes(text), minutes, "{text}");
        }
    }

    #[test]
    fn duration_formats_give_the_unit_shown() {
        use DurationUnit::*;
        for (format, unit) in [
            (Some(7), (Days, false)),
            (Some(39), (Days, true)),
            (Some(5), (Hours, false)),
            (Some(8), (ElapsedDays, false)),
            (Some(44), (ElapsedMonths, true)),
            (Some(51), (Percent, true)),
            (Some(20), (ElapsedPercent, false)),
            (Some(53), (Days, false)),
            (None, (Days, false)),
            (Some(-4), (Days, false)),
        ] {
            assert_eq!(unit_of(format), unit, "{format:?}");
        }
    }

    #[test]
    fn counts_are_written_with_thousands_separators() {
        for (n, text) in [(0, "0"), (999, "999"), (1000, "1,000"), (100_000, "100,000"), (1_234_567, "1,234,567")] {
            assert_eq!(thousands(n), text);
        }
    }

    #[test]
    fn clock_times_read_with_midnight_ending_the_day() {
        assert_eq!(clock("08:00:00", false), Some(480));
        assert_eq!(clock("17:30:00", true), Some(1050));
        assert_eq!(clock("00:00:00", true), Some(1440));
        assert_eq!(clock("00:00:00", false), Some(0));
        assert_eq!(clock("24:00:00", true), Some(1440));
        for bad in ["", "8", "25:00:00", "08:60:00", "x:00", "08:00:00:00", "123:00"] {
            assert_eq!(clock(bad, true), None, "{bad}");
        }
    }
}
