//! The decoded tables as a Microsoft Project XML document: the element names and encodings of
//! Microsoft's published schema, with the values Project itself writes for the same fields
//! (durations in hours, minutes and seconds; lags and slack in tenths of a minute; money as
//! Project's XML writes it).

use crate::model::{CustomField, FieldKind, FieldTable, Split};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use super::bin::{self, Row, Stamp, bit, f64_at, i32_at, list_rows, pt_tenths, pt_work, stamp_at, stamp32, u8_at, u16_at, u32_at, utf16};
use super::write::THEIRS;
use super::{Storage, Version};

/// Field ID prefixes (layout spec §5).
const TASK: u32 = 0x0B40_0000;
const RESOURCE: u32 = 0x0C40_0000;
const CALENDAR: u32 = 0x0D40_0000;
const ASSIGNMENT: u32 = 0x0F40_0000;

/// An assignment's work, cost, start and finish in Baseline and Baseline 1 to 10, nine fields apart.
pub(super) const ASSIGNMENT_BASELINES: [[u32; 4]; 11] = {
    let mut all = [[0x10, 0x20, 0x92, 0x93]; 11];
    let (mut n, mut first) = (1, 0x121);
    while n < 11 {
        all[n] = [first, first + 1, first + 6, first + 7];
        (n, first) = (n + 1, first + 9);
    }
    all
};

/// Where a version keeps a task's fields in its fixed record; `None` where it isn't known.
struct TaskLayout {
    size: usize,
    id: usize,
    uid: usize,
    work: usize,
    actual_work: Option<usize>,
    actual_cost: Option<usize>,
    fixed_cost: usize,
    constraint: usize,
    constraint_date: usize,
    leveling_delay: Option<usize>,
    priority: usize,
    actual_duration: usize,
    duration: usize,
    remaining_duration: usize,
    percent: usize,
    start: usize,
    finish: Finish,
    actual_start: Option<usize>,
    task_type: usize,
    format: usize,
    accrual: usize,
    level: usize,
    calendar: usize,
    deadline: usize,
    stop: Option<usize>,
    resume: Option<usize>,
    /// Flag bits in the FixedMeta item: (byte, bit).
    milestone: (usize, u8),
    summary: (usize, u8),
    effort_driven: (usize, u8),
    hide_bar: (usize, u8),
    ignore_calendars: (usize, u8),
    can_split: (usize, u8),
    level_assignments: (usize, u8),
}

/// How a version stores the finish.
enum Finish {
    /// One field.
    At(usize),
    /// MPP14: the scheduled finish at `scheduled` when the scheduled start (`scheduled_start`)
    /// equals the start, otherwise the early finish at `early`.
    Rule { scheduled_start: usize, scheduled: usize, early: usize },
}

const TASK14: TaskLayout = TaskLayout {
    size: 202,
    id: 0x00,
    uid: 0x04,
    work: 0x08,
    actual_work: Some(0x10),
    actual_cost: Some(0x28),
    fixed_cost: 0x30,
    constraint: 0x40,
    constraint_date: 0x42,
    leveling_delay: Some(0x46),
    priority: 0x4E,
    actual_duration: 0x50,
    duration: 0x54,
    remaining_duration: 0x58,
    percent: 0x5C,
    start: 0x68,
    finish: Finish::Rule { scheduled_start: 0x60, scheduled: 0x64, early: 0x6C },
    actual_start: Some(0x78),
    task_type: 0x8C,
    format: 0xA4,
    accrual: 0xA6,
    level: 0xAC,
    calendar: 0xB2,
    deadline: 0xB6,
    stop: Some(0x88),
    resume: Some(0x84),
    milestone: (0x0A, 1),
    summary: (0x0C, 3),
    effort_driven: (0x0D, 3),
    hide_bar: (0x0C, 7),
    ignore_calendars: (0x11, 5),
    can_split: (0x10, 1),
    level_assignments: (0x10, 2),
};

const TASK12: TaskLayout = TaskLayout {
    size: 264,
    id: 0x04,
    uid: 0x00,
    work: 0xA8,
    actual_work: Some(0xB8),
    actual_cost: Some(0xD8),
    fixed_cost: 0xD0,
    constraint: 0x50,
    constraint_date: 0x70,
    leveling_delay: None,
    priority: 0x78,
    actual_duration: 0x42,
    duration: 0x3C,
    remaining_duration: 0x46,
    percent: 0x7A,
    start: 0x58,
    finish: Finish::At(0x08),
    actual_start: None,
    task_type: 0x7E,
    format: 0x40,
    accrual: 0x80,
    level: 0x28,
    calendar: 0xA0,
    deadline: 0xA4,
    stop: None,
    resume: None,
    milestone: (0x08, 5),
    summary: (0x09, 2),
    effort_driven: (0x0B, 4),
    hide_bar: (0x0A, 7),
    ignore_calendars: (0x0A, 1),
    can_split: (0x0D, 1),
    level_assignments: (0x0D, 2),
};

struct ResourceLayout {
    size: usize,
    id: usize,
    uid: usize,
    max_units: usize,
    standard_rate: usize,
    overtime_rate: usize,
    cost_per_use: usize,
    accrue_at: usize,
    calendar: usize,
    rate_format: usize,
    /// Flags: work in block A; cost, generic, inactive in block B.
    work: (usize, u8),
    cost: (usize, u8),
    generic: (usize, u8),
    inactive: (usize, u8),
    budget: (usize, u8),
}

const RESOURCE14: ResourceLayout = ResourceLayout {
    size: 172,
    id: 0x00,
    uid: 0x04,
    max_units: 0x08,
    standard_rate: 0x10,
    overtime_rate: 0x18,
    cost_per_use: 0x48,
    accrue_at: 0x50,
    calendar: 0x9A,
    rate_format: 0xA6,
    work: (0x0C, 4),
    cost: (0x08, 4),
    generic: (0x23, 7),
    inactive: (0x31, 7),
    budget: (0x08, 6),
};

const RESOURCE12: ResourceLayout = ResourceLayout {
    size: 172,
    id: 0x00,
    uid: 0x00,
    max_units: 0x2C,
    standard_rate: 0x1C,
    overtime_rate: 0x24,
    cost_per_use: 0x4C,
    accrue_at: 0x0C,
    calendar: 0x10,
    rate_format: 0x08,
    work: (0x09, 1),
    cost: (0x08, 4),
    generic: (0x23, 2),
    inactive: (0x30, 6),
    budget: (0x08, 5),
};

struct AssignmentLayout {
    size: usize,
    units: usize,
    work: usize,
    actual_work: usize,
    remaining_work: usize,
    start: usize,
    finish: usize,
    stop: usize,
    resume: usize,
    cost: usize,
    rate_table: usize,
}

const ASSIGNMENT14: AssignmentLayout = AssignmentLayout {
    size: 110,
    units: 0x0C,
    work: 0x14,
    actual_work: 0x1C,
    remaining_work: 0x2C,
    start: 0x34,
    finish: 0x38,
    stop: 0x68,
    resume: 0x3C,
    cost: 0x44,
    rate_table: 0x5E,
};

const ASSIGNMENT12: AssignmentLayout = AssignmentLayout {
    size: 142,
    units: 0x36,
    work: 0x3E,
    actual_work: 0x46,
    remaining_work: 0x56,
    start: 0x0C,
    finish: 0x10,
    stop: 0x2C,
    resume: 0x14,
    cost: 0x66,
    rate_table: 0x22,
};

/// The resource UID of the "unassigned" placeholder every task without resources is given.
const UNASSIGNED: i32 = -65535;

/// XML text: the five escapes, and characters XML can't hold left out.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

pub(super) struct Out(String);

impl Out {
    pub(super) fn el(&mut self, name: &str, value: impl std::fmt::Display) {
        let _ = write!(self.0, "<{name}>{value}</{name}>");
    }
    pub(super) fn text(&mut self, name: &str, value: &str) {
        let v = esc(value);
        self.el(name, v);
    }
    pub(super) fn open(&mut self, name: &str) {
        let _ = write!(self.0, "<{name}>");
    }
    pub(super) fn close(&mut self, name: &str) {
        let _ = write!(self.0, "</{name}>");
    }
    pub(super) fn stamp(&mut self, name: &str, s: Option<Stamp>) {
        if let Some(s) = s {
            self.el(name, s.iso());
        }
    }
}

/// Money as Project's XML writes it.
fn money(v: f64) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

fn units(v: f64) -> String {
    format!("{}", (v / 10_000.0 * 1_000_000.0).round() / 1_000_000.0)
}

pub(crate) fn write(s: &Storage) -> String {
    let mut o = Out(String::from(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Project xmlns="http://schemas.microsoft.com/project">"#));
    let props = bin::props(&s.props);
    let calendars = calendar_rows(s);
    let project_calendar = props.get(&0x0240_000E).map(|v| utf16(v)).and_then(|name| {
        calendars.iter().find(|c| c.resource < 0 && s.calendars.text(c.uid, CALENDAR | 0x01).as_deref() == Some(name.as_str())).map(|c| c.uid)
    });
    for (name, text) in &s.properties {
        o.text(name, text);
    }
    project(&mut o, &props, project_calendar);
    super::lists::wbs(&mut o, &bin::props(&s.props));
    super::lists::tables(&mut o, s);
    let mut defs = definitions(&s.tasks);
    defs.extend(definitions(&s.resources));
    if !defs.is_empty() {
        o.open("ExtendedAttributes");
        for (field, alias) in defs {
            o.open("ExtendedAttribute");
            o.el("FieldID", field);
            o.text("Alias", &alias);
            o.close("ExtendedAttribute");
        }
        o.close("ExtendedAttributes");
    }
    o.open("Calendars");
    for c in &calendars {
        calendar(&mut o, s, c);
    }
    o.close("Calendars");
    tasks(&mut o, s);
    let start = props.get(&0x0240_0002).and_then(|v| stamp_at(v, 0));
    let kinds = resources(&mut o, s, start);
    assignments(&mut o, s, &kinds);
    o.close("Project");
    o.0
}

fn prop_u16(p: &HashMap<u32, Vec<u8>>, key: u32) -> Option<u16> {
    p.get(&key).and_then(|v| u16_at(v, 0))
}

fn prop_i32(p: &HashMap<u32, Vec<u8>>, key: u32) -> Option<i32> {
    p.get(&key).and_then(|v| i32_at(v, 0))
}

fn prop_text(p: &HashMap<u32, Vec<u8>>, key: u32) -> Option<String> {
    p.get(&key).map(|v| utf16(v)).filter(|t| !t.is_empty())
}

fn project(o: &mut Out, p: &HashMap<u32, Vec<u8>>, calendar: Option<u32>) {
    if let Some(title) = prop_text(p, 0x0240_0008) {
        o.text("Name", &title);
        o.text("Title", &title);
    }
    let from_finish = prop_u16(p, 0x0240_0004) == Some(0);
    o.el("ScheduleFromStart", u8::from(!from_finish));
    o.stamp("StartDate", p.get(&0x0240_0002).and_then(|v| stamp_at(v, 0)));
    if from_finish {
        o.stamp("FinishDate", p.get(&0x0240_0003).and_then(|v| stamp_at(v, 0)));
    }
    if prop_u16(p, 0x0240_0041) == Some(1) {
        o.el("FiscalYearStart", 1);
    }
    if let Some(c) = calendar {
        o.el("CalendarUID", c);
    }
    if let Some(v) = prop_i32(p, 0x0240_001D) {
        o.el("MinutesPerDay", v);
    }
    if let Some(v) = prop_i32(p, 0x0240_001E) {
        o.el("MinutesPerWeek", v);
    }
    if let Some(v) = prop_u16(p, 0x0240_138F) {
        o.el("DaysPerMonth", v);
    }
    if let Some(v) = prop_u16(p, 0x0240_0015) {
        o.el("DurationFormat", v);
    }
    if let Some(v) = prop_u16(p, 0x0240_0016) {
        o.el("WorkFormat", v);
    }
    if let Some(v) = prop_text(p, 0x0240_0010) {
        o.text("CurrencySymbol", &v);
    }
    if let Some(v) = prop_text(p, 0x0240_13BB) {
        o.text("CurrencyCode", &v);
    }
    if let Some(v) = prop_u16(p, 0x0240_0012) {
        o.el("CurrencyDigits", v);
    }
    if let Some(v) = prop_u16(p, 0x0240_0031) {
        o.el("DefaultTaskType", v);
    }
    if let Some(v) = prop_u16(p, 0x0240_0032) {
        o.el("NewTasksEffortDriven", u16::from(v != 0));
    }
    if let Some(v) = prop_u16(p, 0x0240_0025) {
        o.el("WeekStartDay", v);
    }
    if let Some(v) = prop_u16(p, 0x0240_13C8) {
        o.el("NewTasksAreManual", u16::from(v != 0));
    }
    for (key, name) in [
        (0x0240_0011, "CurrencySymbolPosition"),
        (0x0240_0017, "NewTaskStartDate"),
        (0x0240_0019, "TaskUpdatesResource"),
        (0x0240_001A, "SplitsInProgressTasks"),
        (0x0240_001B, "Autolink"),
        (0x0240_002C, "FYStartDate"),
        (0x0240_0039, "MultipleCriticalPaths"),
        (0x0240_003A, "HonorConstraints"),
        (0x0240_0042, "EditableActualCosts"),
        (0x0240_0043, "SpreadPercentComplete"),
        (0x0240_0044, "SpreadActualCost"),
        (0x0240_0047, "DefaultFixedCostAccrual"),
        (0x0240_138A, "NewTasksEstimated"),
        (0x0240_13A0, "MoveCompletedEndsBack"),
        (0x0240_13A1, "MoveRemainingStartsBack"),
        (0x0240_13A2, "MoveRemainingStartsForward"),
        (0x0240_13A3, "MoveCompletedEndsForward"),
        (0x0240_13A9, "DefaultTaskEVMethod"),
    ] {
        if let Some(v) = prop_u16(p, key) {
            o.el(name, v);
        }
    }
    for (key, name) in [(0x0240_001F, "DefaultStandardRate"), (0x0240_0020, "DefaultOvertimeRate")] {
        if let Some(v) = p.get(&key).and_then(|v| f64_at(v, 0)) {
            o.el(name, v);
        }
    }
    if let Some(v) = prop_i32(p, 0x0240_0014) {
        // In days.
        o.el("CriticalSlackLimit", v);
    }
    // Baseline is 1, and Baseline 1 to 10 are 12 to 21.
    if let Some(v) = prop_u16(p, 0x0240_13AE).and_then(|v| v.checked_sub(11)) {
        o.el("BaselineForEarnedValue", v);
    }
    o.stamp("StatusDate", p.get(&0x0240_0045).and_then(|v| stamp_at(v, 0)));
}

struct CalendarRow {
    uid: u32,
    base: i32,
    resource: i32,
}

fn calendar_rows(s: &Storage) -> Vec<CalendarRow> {
    s.calendars
        // A resource calendar Project never committed is a 16-byte stub (layout spec §11.1), not
        // read: its resource follows the project calendar, as in Project, with a report line.
        .records(12)
        .filter_map(|r| {
            let f = &r.fixed;
            Some(match s.version {
                Version::Mpp14 => CalendarRow { base: i32_at(f, 0)?, resource: i32_at(f, 4)?, uid: u32_at(f, 8)? },
                Version::Mpp12 => CalendarRow { uid: u32_at(f, 0)?, base: i32_at(f, 4)?, resource: i32_at(f, 8)? },
            })
        })
        // Resource 0 is Project's hidden placeholder; its calendar isn't written.
        .filter(|c| c.resource != 0)
        .collect()
}

/// A day block (60 bytes): `None` when it follows the default; otherwise its working periods,
/// each a start and a length in tenths of a minute (none: a non-working day).
fn day_block(b: &[u8]) -> Option<Vec<(u32, u32)>> {
    if u16_at(b, 0)? != 0 {
        return None;
    }
    let n = usize::from(u16_at(b, 2)?).min(5);
    Some((0..n).filter_map(|i| Some((u32::from(u16_at(b, 8 + 2 * i)?), u32_at(b, 0x14 + 4 * i)?))).collect())
}

fn clock(tenths: u32) -> String {
    let m = (tenths / 10) % 1440;
    format!("{:02}:{:02}:00", m / 60, m % 60)
}

fn working_times(o: &mut Out, periods: &[(u32, u32)]) {
    o.el("DayWorking", u8::from(!periods.is_empty()));
    if periods.is_empty() {
        return;
    }
    o.open("WorkingTimes");
    for &(start, len) in periods {
        o.open("WorkingTime");
        o.el("FromTime", clock(start));
        o.el("ToTime", clock(start.saturating_add(len)));
        o.close("WorkingTime");
    }
    o.close("WorkingTimes");
}

/// Project's default working day: 08:00–12:00 and 13:00–17:00.
const DEFAULT_DAY: [(u32, u32); 2] = [(4800, 2400), (7800, 2400)];

fn calendar(o: &mut Out, s: &Storage, c: &CalendarRow) {
    let is_base = c.resource < 0;
    o.open("Calendar");
    o.el("UID", c.uid);
    if let Some(name) = s.calendars.text(c.uid, CALENDAR | 0x01) {
        o.text("Name", &name);
    }
    o.el("IsBaseCalendar", u8::from(is_base));
    if !is_base && c.base > 0 {
        o.el("BaseCalendarUID", c.base);
    }
    let blob = s.calendars.var(c.uid, CALENDAR | 0x08).unwrap_or_default();
    o.open("WeekDays");
    for d in 0..7usize {
        let block = blob.get(d * 60..d * 60 + 60);
        let periods = match block.and_then(day_block) {
            Some(p) => p,
            // A base calendar's default day is Project's standard one; a derived calendar's
            // follows its base, so it is left out.
            None if is_base => {
                if (1..=5).contains(&d) {
                    DEFAULT_DAY.to_vec()
                } else {
                    Vec::new()
                }
            }
            None => continue,
        };
        o.open("WeekDay");
        o.el("DayType", d + 1);
        working_times(o, &periods);
        o.close("WeekDay");
    }
    o.close("WeekDays");
    let mut at = 420usize;
    let count = u32_at(blob, at).map_or(0, |n| n.min(10_000));
    at += 4;
    if count > 0 {
        o.open("Exceptions");
    }
    for _ in 0..count {
        let Some(e) = blob.get(at..) else { break };
        let (Some(from), Some(to)) = (u16_at(e, 0), u16_at(e, 2)) else { break };
        let name_len = u32_at(e, 0x58).and_then(|n| usize::try_from(n).ok()).unwrap_or(0).min(4096);
        let periods = e.get(0x0C..0x48).and_then(day_block).unwrap_or_default();
        let kind = u32_at(e, 0x48).unwrap_or(1);
        let (a, b, cc) = (u8_at(e, 0x4C).unwrap_or(0), u8_at(e, 0x4D).unwrap_or(0), u16_at(e, 0x4E).unwrap_or(0));
        o.open("Exception");
        o.el("EnteredByOccurrences", u8::from(u32_at(e, 8) == Some(1)));
        o.open("TimePeriod");
        o.el("FromDate", Stamp { day: from, time: 0 }.date_at("00:00:00"));
        o.el("ToDate", Stamp { day: to, time: 0 }.date_at("23:59:00"));
        o.close("TimePeriod");
        o.el("Occurrences", u32_at(e, 4).unwrap_or(1));
        o.text("Name", &utf16(e.get(0x5C..0x5C + name_len).unwrap_or_default()));
        o.el("Type", kind);
        match kind {
            6 => {
                o.el("Period", cc.max(1));
                o.el("DaysOfWeek", a);
            }
            4 => {
                o.el("Period", cc.max(1));
                o.el("MonthDay", a);
            }
            5 => {
                o.el("Period", cc.max(1));
                o.el("MonthPosition", a);
                o.el("MonthItem", b);
            }
            2 => {
                o.el("Month", a);
                o.el("MonthDay", b);
            }
            3 => {
                o.el("Month", a);
                o.el("MonthPosition", b);
                o.el("MonthItem", cc);
            }
            _ => {}
        }
        working_times(o, &periods);
        o.close("Exception");
        at = at.saturating_add((0x5C + name_len + 3) & !3);
    }
    if count > 0 {
        o.close("Exceptions");
    }
    let weeks = u32_at(blob, at).map_or(0, |n| n.min(10_000));
    at += 4;
    if weeks > 0 {
        o.open("WorkWeeks");
    }
    for _ in 0..weeks {
        let Some(w) = blob.get(at..) else { break };
        let (Some(from), Some(to)) = (u16_at(w, 420), u16_at(w, 422)) else { break };
        let name_len = u32_at(w, 432).and_then(|n| usize::try_from(n).ok()).unwrap_or(0).min(4096);
        o.open("WorkWeek");
        o.open("TimePeriod");
        o.el("FromDate", Stamp { day: from, time: 0 }.date_at("00:00:00"));
        o.el("ToDate", Stamp { day: to, time: 0 }.date_at("23:59:00"));
        o.close("TimePeriod");
        o.text("Name", &utf16(w.get(436..436 + name_len).unwrap_or_default()));
        o.open("WeekDays");
        for d in 0..7usize {
            if let Some(periods) = w.get(d * 60..d * 60 + 60).and_then(day_block) {
                o.open("WeekDay");
                o.el("DayType", d + 1);
                working_times(o, &periods);
                o.close("WeekDay");
            }
        }
        o.close("WeekDays");
        o.close("WorkWeek");
        at = at.saturating_add((436 + name_len + 3) & !3);
    }
    if weeks > 0 {
        o.close("WorkWeeks");
    }
    o.close("Calendar");
}

/// A task baseline's var field numbers: start, finish, cost, work, duration, duration format.
pub(super) fn baseline_fields(n: u32) -> [u32; 6] {
    match n {
        0 => [0x2B, 0x2C, 0x06, 0x01, 0x1B, 0xB3],
        n => {
            // Baselines 1–5 from 0x1E2 and 6–10 from 0x220, 11 numbers apart (found on a file
            // with all eleven set; the layout spec's single series is off for 6–9).
            let b = if n <= 5 { 0x1E2 + 11 * (n - 1) } else { 0x220 + 11 * (n - 6) };
            [b, b + 1, b + 2, b + 3, b + 5, b + 6]
        }
    }
}

/// A table's custom fields but the flags, by field number. A task's flags are bits, read apart
/// ([`FLAGS`]); where a resource's are isn't known.
fn custom_fields(table: FieldTable) -> impl Iterator<Item = (u32, FieldKind)> {
    let fields = CustomField::all().filter(|f| !matches!(f.kind(), FieldKind::Flag | FieldKind::OutlineCode));
    fields.filter_map(move |f| Some((u32::try_from(crate::custom::field_id(table, f)).ok()?, f.kind())))
}

/// Flag1–20: field number, and the bit in the FixedMeta item (byte, bit).
pub(super) const FLAGS: [(u32, usize, u8); 20] = {
    let mut out = [(0u32, 0usize, 0u8); 20];
    let mut i = 0;
    while i < 20 {
        // Flag1–10 from +0x18 bit 1, Flag11–20 from +0x21 bit 1, consecutive bits.
        let (number, base) = if i < 10 { (72 + i as u32, 0x18 * 8 + 1 + i) } else { (292 + (i - 10) as u32, 0x21 * 8 + 1 + (i - 10)) };
        out[i] = (number, base / 8, (base % 8) as u8);
        i += 1;
    }
    out
};

/// A resource's, in the same way: Flag10 is before Flag1.
pub(super) const RESOURCE_FLAGS: [(u32, usize, u8); 20] = {
    let mut out = [(0u32, 0usize, 0u8); 20];
    let mut i = 0;
    while i < 20 {
        let (number, base) = match i {
            0..9 => (0x7F + i as u32, 0x13 * 8 + 7 + i),
            9 => (0x7E, 0x13 * 8 + 6),
            _ => (0xC3 + (i - 10) as u32, 0x18 * 8 + 7 + (i - 10)),
        };
        out[i] = (number, base / 8, (base % 8) as u8);
        i += 1;
    }
    out
};

pub(super) fn custom_value(kind: FieldKind, v: &[u8], picks: &super::lists::Picks) -> Option<String> {
    // Chosen from the field's list: it names the row, which has it.
    let v = match super::lists::picked(v, picks) {
        // A row of another kind of list isn't the field's.
        Some(row)
            if match kind {
                FieldKind::Number | FieldKind::Cost => row.len() == 8,
                FieldKind::Date | FieldKind::Start | FieldKind::Finish => row.len() == 4,
                FieldKind::Duration => row.len() == 6,
                FieldKind::Text | FieldKind::OutlineCode => true,
                FieldKind::Flag => false,
            } =>
        {
            row
        }
        Some(_) => return None,
        None => v,
    };
    match kind {
        FieldKind::Text => Some(utf16(v)).filter(|t| !t.is_empty()),
        FieldKind::Number => f64_at(v, 0).map(|n| n.to_string()),
        FieldKind::Cost => f64_at(v, 0).map(money),
        FieldKind::Duration => u32_at(v, 0).filter(|&d| d != u32::MAX).map(|d| pt_tenths(i64::from(d))),
        FieldKind::Date | FieldKind::Start | FieldKind::Finish => stamp_at(v, 0).map(Stamp::iso),
        FieldKind::Flag | FieldKind::OutlineCode => None,
    }
}

/// A row's custom fields: field ID and value.
fn custom_values(o: &mut Out, values: impl Iterator<Item = (u32, String)>) {
    for (id, v) in values {
        o.open("ExtendedAttribute");
        o.el("FieldID", id);
        o.text("Value", &v);
        o.close("ExtendedAttribute");
    }
}

/// The custom field definitions with an alias (layout spec §12): field ID and alias.
fn definitions(t: &bin::Table) -> Vec<(u32, String)> {
    let Some(b) = t.props.get(&0x0440_0001) else { return Vec::new() };
    let n = u32_at(b, 8).and_then(|n| usize::try_from(n).ok()).unwrap_or(0).min(4096);
    (0..n)
        .filter_map(|i| {
            let field = u32_at(b, 12 + 8 * i)?;
            let at = usize::try_from(u32_at(b, 16 + 8 * i)?).ok()?.checked_add(4)?;
            Some((field, utf16(b.get(at..)?))).filter(|(_, a)| !a.is_empty())
        })
        .collect()
}

fn tasks(o: &mut Out, s: &Storage) {
    let l = match s.version {
        Version::Mpp14 => &TASK14,
        Version::Mpp12 => &TASK12,
    };
    let props = bin::props(&s.props);
    let method = props.get(&0x0240_13A9).and_then(|v| u16_at(v, 0));
    let picks = super::lists::picks(s);
    let plans = props.get(&0x0240_00A2).map(|b| linked_plans(b)).unwrap_or_default();
    // Successor UID → its links.
    let mut links: BTreeMap<u32, Vec<&Row>> = BTreeMap::new();
    for r in s.links.records(20) {
        let (Some(pred), Some(succ)) = (u32_at(&r.fixed, 4), u32_at(&r.fixed, 8)) else { continue };
        if pred == 0 && succ == 0 {
            continue;
        }
        links.entry(succ).or_default().push(r);
    }
    let mut rows: Vec<(u32, u32, &Row)> =
        s.tasks.records(l.size).filter_map(|r| Some((u32_at(&r.fixed, l.id)?, u32_at(&r.fixed, l.uid)?, r))).collect();
    rows.sort_by_key(|&(id, uid, _)| (id, uid));
    let mut wbs = super::lists::WbsParts::new(&props);
    o.open("Tasks");
    for (id, uid, r) in rows {
        let f = &r.fixed;
        o.open("Task");
        o.el("UID", uid);
        o.el("ID", id);
        if let Some(name) = s.tasks.text(uid, TASK | 0x0E) {
            o.text("Name", &name);
        }
        let active = s.version == Version::Mpp12 || bit(&r.meta2, 0x08, 6);
        let manual = s.version == Version::Mpp14 && bit(&r.meta2, 0x08, 7);
        o.el("Active", u8::from(active));
        o.el("Manual", u8::from(manual));
        o.el("Type", u16_at(f, l.task_type).unwrap_or(0));
        let level = u16_at(f, l.level).unwrap_or(1);
        let own = Some(id).filter(|id| *id > 0).and_then(|_| s.tasks.text(uid, super::lists::WBS_PART));
        if let Some(wbs) = wbs.code(level, own, s.tasks.text(uid, TASK | 0x10)) {
            o.text("WBS", &wbs);
        }
        o.el("OutlineLevel", u16_at(f, l.level).unwrap_or(1));
        o.el("Priority", u16_at(f, l.priority).unwrap_or(500));
        let start = stamp_at(f, l.start);
        let finish = match l.finish {
            Finish::At(at) => stamp_at(f, at),
            Finish::Rule { scheduled_start, scheduled, early } => {
                if stamp_at(f, scheduled_start) == start {
                    stamp_at(f, scheduled)
                } else {
                    stamp_at(f, early)
                }
            }
        };
        // A complete task's actual dates, whatever was typed on it.
        let real = (start, finish);
        let (start, finish) = if manual && r.fixed2.len() >= 0x3E {
            o.stamp("ManualStart", stamp_at(&r.fixed2, 0x32));
            o.stamp("ManualFinish", stamp_at(&r.fixed2, 0x36));
            if let Some(d) = u32_at(&r.fixed2, 0x3A).filter(|&v| v != u32::MAX) {
                o.el("ManualDuration", pt_tenths(i64::from(d)));
            }
            (stamp_at(&r.fixed2, 0x32).or(start), stamp_at(&r.fixed2, 0x36).or(finish))
        } else {
            (start, finish)
        };
        o.stamp("Start", start);
        o.stamp("Finish", finish);
        let tenths = |at: usize| u32_at(f, at).filter(|&v| v != u32::MAX).map(i64::from);
        let format = u16_at(f, l.format).unwrap_or(7);
        if let Some(d) = tenths(l.duration) {
            o.el("Duration", pt_tenths(d));
        }
        o.el("DurationFormat", format);
        o.el("Estimated", u8::from(format & 0x20 != 0));
        o.el("Work", pt_work(f64_at(f, l.work).unwrap_or(0.0)));
        o.el("Milestone", u8::from(bit(&r.meta, l.milestone.0, l.milestone.1)));
        o.el("Summary", u8::from(bit(&r.meta, l.summary.0, l.summary.1)));
        o.el("EffortDriven", u8::from(bit(&r.meta, l.effort_driven.0, l.effort_driven.1)));
        o.el("HideBar", u8::from(bit(&r.meta, l.hide_bar.0, l.hide_bar.1)));
        o.el("LevelingCanSplit", u8::from(bit(&r.meta, l.can_split.0, l.can_split.1)));
        o.el("LevelAssignments", u8::from(bit(&r.meta, l.level_assignments.0, l.level_assignments.1)));
        if let Some(contact) = s.tasks.text(uid, TASK | 0x70) {
            o.text("Contact", &contact);
        }
        // Of another plan: its Unique ID there, under a mark, and which of the plans linked to.
        if let Some(theirs) = s.tasks.var(uid, TASK | 0xF2).and_then(|b| u32_at(b, 0)).filter(|n| n % THEIRS > 0) {
            let nth = (theirs / THEIRS).checked_sub(2).and_then(|n| usize::try_from(n).ok());
            let plan = if let [only] = plans.as_slice() { Some(only) } else { nth.and_then(|n| plans.get(n)) };
            o.el("ExternalTask", 1);
            o.text("ExternalTaskProject", plan.map_or("another plan", String::as_str));
            // No element of the published format, which has only the name.
            o.el(super::THEIR_UID, theirs % THEIRS);
        }
        // An inserted project's place in the plan: this row is all the file has of it.
        if let Some(n) = s.tasks.var(uid, TASK | 0x1CA).and_then(|b| u32_at(b, 0)).filter(|_| !plans.is_empty()) {
            let nth = (n / THEIRS).checked_sub(2).and_then(|n| usize::try_from(n).ok());
            o.el("IsSubproject", 1);
            o.text("SubprojectName", nth.and_then(|n| plans.get(n)).map_or("", String::as_str));
        }
        o.el("IgnoreResourceCalendar", u8::from(bit(&r.meta, l.ignore_calendars.0, l.ignore_calendars.1)));
        o.el("FixedCost", money(f64_at(f, l.fixed_cost).unwrap_or(0.0)));
        o.el("FixedCostAccrual", u16_at(f, l.accrual).unwrap_or(3));
        let percent = u16_at(f, l.percent).unwrap_or(0).min(100);
        o.el("PercentComplete", percent);
        let actual_start = l.actual_start.and_then(|at| stamp_at(f, at)).or(if percent > 0 { real.0 } else { None });
        o.stamp("ActualStart", actual_start);
        if percent == 100 {
            o.stamp("ActualFinish", real.1);
        }
        if let Some(d) = tenths(l.actual_duration) {
            o.el("ActualDuration", pt_tenths(d));
        }
        if let Some(d) = tenths(l.remaining_duration) {
            o.el("RemainingDuration", pt_tenths(d));
        }
        if let Some(at) = l.actual_work {
            o.el("ActualWork", pt_work(f64_at(f, at).unwrap_or(0.0)));
        }
        if let Some(at) = l.actual_cost {
            o.el("ActualCost", money(f64_at(f, at).unwrap_or(0.0)));
        }
        if let (Some(stop), Some(resume)) = (l.stop.and_then(|a| stamp_at(f, a)), l.resume.and_then(|a| stamp_at(f, a))) {
            o.el("Stop", stop.iso());
            o.el("Resume", resume.iso());
        }
        let kind = u16_at(f, l.constraint).unwrap_or(0);
        o.el("ConstraintType", kind);
        if let Some(at) = stamp_at(f, l.constraint_date).map(|s| s.iso()) {
            // A finish in a day's last minute is at its end (see `write::Dates::on_day`).
            o.el("ConstraintDate", if matches!(kind, 3 | 6 | 7) { at.replace("T23:59", "T24:00") } else { at });
        }
        o.stamp("Deadline", stamp_at(f, l.deadline));
        if let Some(d) = l.leveling_delay.and_then(|at| i32_at(f, at)).filter(|&d| d > 0) {
            o.el("LevelingDelay", d);
            // The format isn't in the record; Project's default is elapsed days.
            o.el("LevelingDelayFormat", 8);
        }
        o.el("CalendarUID", i32_at(f, l.calendar).filter(|&c| c > 0).unwrap_or(-1));
        if let Some(notes) = s.tasks.var(uid, TASK | 0x0F).map(rtf_text).filter(|t| !t.is_empty()) {
            o.text("Notes", &notes);
        }
        if let Some(h) = s.tasks.var(uid, TASK | 0xD7) {
            hyperlink(o, h);
        }
        if let Some(v) = s.tasks.var(uid, TASK | 0x045F).and_then(|v| u16_at(v, 0)).filter(|&v| v > 0) {
            o.el("PhysicalPercentComplete", v.min(100));
        }
        // Absent on a summary: the project's.
        let summary = bit(&r.meta, l.summary.0, l.summary.1) && s.version == Version::Mpp14;
        let by = s.tasks.var(uid, TASK | 0x0462).and_then(|v| u16_at(v, 0)).or(if summary { method } else { None });
        if let Some(v) = by {
            o.el("EarnedValueMethod", v);
        }
        super::lists::codes(o, &s.tasks, FieldTable::Task, uid);
        custom_values(o, custom_fields(FieldTable::Task).filter_map(|(id, kind)| Some((id, custom_value(kind, s.tasks.var(uid, id)?, &picks)?))));
        if s.version == Version::Mpp14 {
            custom_values(o, FLAGS.iter().filter(|&&(_, byte, b)| bit(&r.meta, byte, b)).map(|&(n, _, _)| (TASK | n, "1".to_string())));
        }
        // Project 2007 keeps Baseline in the fixed record.
        let fixed_baseline = (s.version == Version::Mpp12).then_some(f.as_slice());
        task_baseline(o, s, uid, 0, fixed_baseline);
        for n in 1..=10 {
            task_baseline(o, s, uid, n, None);
        }
        for link in links.get(&uid).into_iter().flatten() {
            let lf = &link.fixed;
            let (lag, format) = match s.version {
                Version::Mpp14 => (i32_at(lf, 0x0E), u16_at(lf, 0x12)),
                Version::Mpp12 => (i32_at(lf, 0x10), u16_at(lf, 0x0E)),
            };
            o.open("PredecessorLink");
            o.el("PredecessorUID", u32_at(lf, 4).unwrap_or(0));
            o.el("Type", u16_at(lf, 0x0C).unwrap_or(1));
            o.el("CrossProject", 0);
            o.el("LinkLag", lag.unwrap_or(0));
            o.el("LagFormat", format.unwrap_or(7));
            o.close("PredecessorLink");
        }
        o.close("Task");
    }
    o.close("Tasks");
}

/// Whether an undated baseline was never set: plans made from Microsoft Project's templates hold
/// one of zeros on every task.
fn is_nothing(cost: Option<f64>, work: Option<f64>, duration: Option<u32>) -> bool {
    cost.unwrap_or(0.0) == 0.0 && work.unwrap_or(0.0) == 0.0 && duration.unwrap_or(0) == 0
}

fn task_baseline(o: &mut Out, s: &Storage, uid: u32, n: u32, fixed: Option<&[u8]>) {
    let [start, finish, cost, work, duration, format] = baseline_fields(n);
    let get = |field: u32| s.tasks.var(uid, TASK | field);
    let (start, finish, cost, work, duration) = match fixed {
        Some(f) => (stamp_at(f, 0x68), stamp_at(f, 0x6C), f64_at(f, 0xE8), f64_at(f, 0xB0), u32_at(f, 0x4A)),
        None => (
            get(start).and_then(|v| stamp_at(v, 0)),
            get(finish).and_then(|v| stamp_at(v, 0)),
            get(cost).and_then(|v| f64_at(v, 0)),
            get(work).and_then(|v| f64_at(v, 0)),
            get(duration).and_then(|v| u32_at(v, 0)),
        ),
    };
    let duration = duration.filter(|&d| d != u32::MAX);
    // Project 2007's fixed record has room for a baseline that was never set: all NA or zero.
    if fixed.is_some() && start.is_none() && finish.is_none() {
        return;
    }
    if start.is_none() && finish.is_none() && is_nothing(cost, work, duration) {
        return;
    }
    o.open("Baseline");
    o.el("Number", n);
    o.stamp("Start", start);
    o.stamp("Finish", finish);
    if let Some(d) = duration {
        o.el("Duration", pt_tenths(i64::from(d)));
        o.el("DurationFormat", get(format).and_then(|v| u16_at(v, 0)).unwrap_or(7));
    }
    if let Some(w) = work {
        o.el("Work", pt_work(w));
    }
    if let Some(c) = cost {
        o.el("Cost", money(c));
    }
    o.close("Baseline");
}

/// A hyperlink blob: from +0x0C, `{u32 length, u32 index, u32 0x0C, UTF-16}`; index 0 the text,
/// 1 the address, 2 the sub-address.
fn hyperlink(o: &mut Out, b: &[u8]) {
    let mut at = 0x0C;
    let mut parts: [Option<String>; 3] = [None, None, None];
    for _ in 0..3 {
        let (Some(len), Some(index)) = (u32_at(b, at).and_then(|l| usize::try_from(l).ok()), u32_at(b, at + 4)) else { break };
        let text = utf16(b.get(at + 12..at.saturating_add(12).saturating_add(len)).unwrap_or_default());
        if let Some(slot) = usize::try_from(index).ok().and_then(|i| parts.get_mut(i)) {
            *slot = Some(text).filter(|t| !t.is_empty());
        }
        at = at.saturating_add(12).saturating_add(len);
    }
    let [text, address, sub] = parts;
    if let Some(t) = text {
        o.text("Hyperlink", &t);
    }
    if let Some(a) = address {
        o.text("HyperlinkAddress", &a);
    }
    if let Some(s) = sub {
        o.text("HyperlinkSubAddress", &s);
    }
}

/// A Windows-1252 byte: Latin-1 but for 0x80 to 0x9F, the typographic characters.
fn windows_1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—',
        '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    b.checked_sub(0x80).and_then(|i| HIGH.get(usize::from(i))).copied().unwrap_or(char::from(b))
}

/// The text of a note stored as RTF: control words and destinations left out, `\par` a new
/// line, `\'hh` a Windows-1252 byte, `\uN` a character.
fn rtf_text(b: &[u8]) -> String {
    let src: &[u8] = b.split(|&c| c == 0).next().unwrap_or_default();
    if !src.starts_with(b"{\\rtf") {
        return String::from_utf8_lossy(src).trim().to_string();
    }
    let mut out = String::new();
    // Depth at which a skipped destination ({\* …}, {\fonttbl …}) started.
    let (mut depth, mut skip_from): (usize, Option<usize>) = (0, None);
    let mut high: Option<u16> = None;
    let mut i = 0;
    while let Some(&c) = src.get(i) {
        i += 1;
        match c {
            b'{' => depth += 1,
            b'}' => {
                if skip_from == Some(depth) {
                    skip_from = None;
                }
                depth = depth.saturating_sub(1);
            }
            b'\\' => {
                let word: Vec<u8> = src[i..].iter().take_while(|c| c.is_ascii_alphabetic()).copied().collect();
                if word.is_empty() {
                    match src.get(i) {
                        Some(b'\'') => {
                            let hex = src.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                            if let (Some(h), None) = (hex, skip_from) {
                                out.push(windows_1252(h));
                            }
                            i += 3;
                        }
                        Some(b'*') => {
                            skip_from = skip_from.or(Some(depth));
                            i += 1;
                        }
                        Some(&c) => {
                            if skip_from.is_none() && matches!(c, b'\\' | b'{' | b'}') {
                                out.push(char::from(c));
                            }
                            i += 1;
                        }
                        None => {}
                    }
                    continue;
                }
                i += word.len();
                let num: Vec<u8> = src[i..].iter().take_while(|c| c.is_ascii_digit() || **c == b'-').copied().collect();
                i += num.len();
                if src.get(i) == Some(&b' ') {
                    i += 1;
                }
                match word.as_slice() {
                    b"fonttbl" | b"colortbl" | b"stylesheet" | b"info" | b"pict" => skip_from = skip_from.or(Some(depth)),
                    b"par" | b"line" if skip_from.is_none() => out.push('\n'),
                    b"tab" if skip_from.is_none() => out.push('\t'),
                    b"endash" if skip_from.is_none() => out.push('–'),
                    b"emdash" if skip_from.is_none() => out.push('—'),
                    b"lquote" if skip_from.is_none() => out.push('‘'),
                    b"rquote" if skip_from.is_none() => out.push('’'),
                    b"ldblquote" if skip_from.is_none() => out.push('“'),
                    b"rdblquote" if skip_from.is_none() => out.push('”'),
                    b"bullet" if skip_from.is_none() => out.push('•'),
                    b"u" if skip_from.is_none() => {
                        let n = std::str::from_utf8(&num).ok().and_then(|n| n.parse::<i32>().ok()).unwrap_or(0);
                        // A UTF-16 unit, negative past 32,767; two make a character past U+FFFF.
                        let unit = (n & 0xFFFF) as u16;
                        let pair = high.take().map(|h| [h, unit]);
                        match pair.and_then(|p| char::decode_utf16(p).next()).and_then(Result::ok) {
                            Some(ch) => out.push(ch),
                            None if (0xD800..0xDC00).contains(&unit) => high = Some(unit),
                            None => out.extend(char::from_u32(u32::from(unit))),
                        }
                        // The fallback character after \uN.
                        if src.get(i).is_some_and(|&c| c != b'\\' && c != b'{' && c != b'}') {
                            i += 1;
                        }
                    }
                    _ => {}
                }
            }
            b'\r' | b'\n' => {}
            c if skip_from.is_none() => out.push(windows_1252(c)),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// Each resource's UID → its type code (0 material, 1 work, 2 cost).
fn resources(o: &mut Out, s: &Storage, start: Option<Stamp>) -> HashMap<u32, u8> {
    let l = match s.version {
        Version::Mpp14 => &RESOURCE14,
        Version::Mpp12 => &RESOURCE12,
    };
    let picks = super::lists::picks(s);
    let mut kinds = HashMap::new();
    let mut rows: Vec<(u32, u32, &Row)> =
        s.resources.records(l.size).filter_map(|r| Some((u32_at(&r.fixed, l.id)?, u32_at(&r.fixed, l.uid)?, r))).collect();
    rows.sort_by_key(|&(id, uid, _)| (id, uid));
    o.open("Resources");
    for (id, uid, r) in rows {
        if uid == 0 {
            continue;
        }
        let f = &r.fixed;
        let kind = if bit(&r.meta, l.work.0, l.work.1) {
            1
        } else if bit(&r.meta2, l.cost.0, l.cost.1) {
            2
        } else {
            0
        };
        kinds.insert(uid, kind);
        o.open("Resource");
        o.el("UID", uid);
        o.el("ID", id);
        let text = |field: u32| s.resources.text(uid, RESOURCE | field);
        if let Some(n) = text(0x01) {
            o.text("Name", &n);
        }
        o.el("Type", kind);
        o.el("IsCostResource", u8::from(kind == 2));
        if let Some(v) = s.resources.var(uid, RESOURCE | 0x02) {
            o.text("Initials", &utf16(v));
        }
        custom_values(
            o,
            custom_fields(FieldTable::Resource).filter_map(|(id, kind)| Some((id, custom_value(kind, s.resources.var(uid, id)?, &picks)?))),
        );
        for (field, name) in [(0x03, "Group"), (0x0A, "Code"), (0x23, "EmailAddress"), (0x12B, "MaterialLabel")] {
            if let Some(v) = text(field) {
                o.text(name, &v);
            }
        }
        if kind == 1 {
            o.el("MaxUnits", units(f64_at(f, l.max_units).unwrap_or(10_000.0)));
        }
        // The fixed record holds the first rates as entered; the rates in force are cost rate
        // table A's row for the project start (layout spec §14.8).
        let row_a = s.resources.var(uid, RESOURCE | 0x3D).and_then(|b| {
            list_rows(b, 44)
                .into_iter()
                .take_while(|row| u32_at(row, 0).and_then(stamp32).is_none_or(|from| start.is_none_or(|st| from <= st)))
                .last()
        });
        let (standard, overtime, per_use) = match row_a {
            Some(row) => (f64_at(row, 4), f64_at(row, 0x14), f64_at(row, 0x24)),
            None => (f64_at(f, l.standard_rate), f64_at(f, l.overtime_rate), f64_at(f, l.cost_per_use)),
        };
        if kind != 2 {
            o.el("StandardRate", standard.unwrap_or(0.0));
            o.el("StandardRateFormat", u16_at(f, l.rate_format).unwrap_or(2));
            o.el("CostPerUse", money(per_use.unwrap_or(0.0)));
        }
        if kind == 1 {
            o.el("OvertimeRate", overtime.unwrap_or(0.0));
        }
        o.el("AccrueAt", u16_at(f, l.accrue_at).unwrap_or(3));
        if let Some(c) = i32_at(f, l.calendar).filter(|&c| c > 0) {
            o.el("CalendarUID", c);
        }
        o.el("IsGeneric", u8::from(bit(&r.meta2, l.generic.0, l.generic.1)));
        o.el("IsInactive", u8::from(bit(&r.meta2, l.inactive.0, l.inactive.1)));
        o.el("IsBudget", u8::from(bit(&r.meta2, l.budget.0, l.budget.1)));
        if let Some(notes) = s.resources.var(uid, RESOURCE | 0x14).map(rtf_text).filter(|t| !t.is_empty()) {
            o.text("Notes", &notes);
        }
        super::lists::codes(o, &s.resources, FieldTable::Resource, uid);
        if s.version == Version::Mpp14 {
            for (n, _, _) in RESOURCE_FLAGS.iter().filter(|(_, byte, b)| bit(&r.meta, *byte, *b)) {
                o.open("ExtendedAttribute");
                o.el("FieldID", RESOURCE | n);
                o.el("Value", 1);
                o.close("ExtendedAttribute");
            }
            if kind == 1 && !bit(&r.meta, 0x0C, 2) {
                o.el("CanLevel", 0);
            }
        }
        if s.resources.var(uid, RESOURCE | 0x02BB).and_then(|v| u16_at(v, 0)) == Some(1) {
            o.el("BookingType", 1);
        }
        if let Some(h) = s.resources.var(uid, RESOURCE | 0x88) {
            hyperlink(o, h);
        }
        availability(o, s, uid);
        rates(o, s, uid);
        o.close("Resource");
    }
    o.close("Resources");
    kinds
}

/// Availability (var 0x114): rows of 20 bytes, each a boundary, its units and whether the
/// resource is available from it to the next boundary.
fn availability(o: &mut Out, s: &Storage, uid: u32) {
    let Some(blob) = s.resources.var(uid, RESOURCE | 0x114) else { return };
    let rows = list_rows(blob, 20);
    let periods: Vec<String> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| u8_at(row, 0x0C) == Some(0xFF))
        .map(|(i, row)| {
            let from = u32_at(row, 0).and_then(stamp32).map_or_else(|| "1984-01-01T00:00:00".to_string(), Stamp::iso);
            let to = rows.get(i + 1).and_then(|n| u32_at(n, 0)).and_then(stamp32).map_or_else(|| "2149-12-31T23:59:00".to_string(), Stamp::iso);
            format!(
                "<AvailabilityPeriod><AvailableFrom>{from}</AvailableFrom><AvailableTo>{to}</AvailableTo><AvailableUnits>{}</AvailableUnits></AvailabilityPeriod>",
                units(f64_at(row, 4).unwrap_or(10_000.0))
            )
        })
        .collect();
    if !periods.is_empty() {
        o.open("AvailabilityPeriods");
        o.0.push_str(&periods.concat());
        o.close("AvailabilityPeriods");
    }
}

/// Cost rate tables A–E (var 0x3D–0x41): rows of 44 bytes, each from its effective date to the
/// next row's.
fn rates(o: &mut Out, s: &Storage, uid: u32) {
    let mut any = false;
    for table in 0..5u32 {
        let Some(blob) = s.resources.var(uid, RESOURCE | (0x3D + table)) else { continue };
        let rows = list_rows(blob, 44);
        for (i, row) in rows.iter().enumerate() {
            if !any {
                o.open("Rates");
                any = true;
            }
            let from = u32_at(row, 0).and_then(stamp32);
            let to = rows.get(i + 1).and_then(|n| u32_at(n, 0)).and_then(stamp32);
            o.open("Rate");
            o.el("RatesFrom", from.map_or_else(|| "1984-01-01T00:00:00".to_string(), Stamp::iso));
            o.el("RatesTo", to.map_or_else(|| "2149-12-31T23:59:00".to_string(), Stamp::iso));
            o.el("RateTable", table);
            o.el("StandardRate", f64_at(row, 4).unwrap_or(0.0));
            o.el("StandardRateFormat", u16_at(row, 0x0C).unwrap_or(2));
            o.el("OvertimeRate", f64_at(row, 0x14).unwrap_or(0.0));
            o.el("OvertimeRateFormat", u16_at(row, 0x1C).unwrap_or(2));
            o.el("CostPerUse", money(f64_at(row, 0x24).unwrap_or(0.0)));
            o.close("Rate");
        }
    }
    if any {
        o.close("Rates");
    }
}

fn assignments(o: &mut Out, s: &Storage, kinds: &HashMap<u32, u8>) {
    let l = match s.version {
        Version::Mpp14 => &ASSIGNMENT14,
        Version::Mpp12 => &ASSIGNMENT12,
    };
    let of_task = if s.version == Version::Mpp14 { &TASK14 } else { &TASK12 };
    let durations = durations(s, of_task);
    let picks = super::lists::picks(s);
    o.open("Assignments");
    for r in s.assignments.records(l.size) {
        let f = &r.fixed;
        let (Some(uid), Some(task), Some(resource)) = (u32_at(f, 0), u32_at(f, 4), i32_at(f, 8)) else { continue };
        if resource == UNASSIGNED {
            // Nobody's, of a task without resources: what that cost by day.
            let days = s.assignments.var(uid, ASSIGNMENT | 0x90).filter(|b| s.version == Version::Mpp14 && !curve(b).is_empty());
            if let Some(days) = days {
                o.open("Assignment");
                o.el("TaskUID", task);
                o.el("ResourceUID", resource);
                costs_by_day(o, days);
                o.close("Assignment");
            }
            continue;
        }
        let kind = u32::try_from(resource).ok().and_then(|r| kinds.get(&r)).copied().unwrap_or(1);
        o.open("Assignment");
        o.el("UID", uid);
        o.el("TaskUID", task);
        o.el("ResourceUID", resource);
        if kind != 2 {
            o.el("Units", units(f64_at(f, l.units).unwrap_or(10_000.0)));
            o.el("Work", pt_work(f64_at(f, l.work).unwrap_or(0.0)));
            o.el("ActualWork", pt_work(f64_at(f, l.actual_work).unwrap_or(0.0)));
            o.el("RemainingWork", pt_work(f64_at(f, l.remaining_work).unwrap_or(0.0)));
        }
        if kind == 0 {
            o.el("FixedMaterial", 1);
        }
        if kind == 1 && s.version == Version::Mpp14 {
            if let Some(extra) = s.assignments.var(uid, ASSIGNMENT | 0x09).and_then(|b| f64_at(b, 0)).filter(|w| *w > 0.0) {
                o.el("OvertimeWork", pt_work(extra));
            }
            // In tenths of a minute.
            if let Some(delay) = u32_at(f, 0x40).filter(|d| *d > 0) {
                o.el("Delay", delay);
            }
            if let Some(delay) = u32_at(f, 0x64).filter(|d| *d > 0) {
                o.el("LevelingDelay", delay);
            }
        }
        o.stamp("Start", stamp_at(f, l.start));
        o.stamp("Finish", stamp_at(f, l.finish));
        o.el("Cost", money(f64_at(f, l.cost).unwrap_or(0.0)));
        o.el("ActualCost", money(f64_at(f, l.cost + 8).unwrap_or(0.0)));
        o.el("CostRateTable", u16_at(f, l.rate_table).unwrap_or(0));
        if let Some(notes) = s.assignments.var(uid, ASSIGNMENT | 0x47).map(rtf_text).filter(|t| !t.is_empty()) {
            o.text("Notes", &notes);
        }
        if let Some(h) = s.assignments.var(uid, ASSIGNMENT | 0x96) {
            hyperlink(o, h);
        }
        // Its own values of the tasks' fields, numbered as in the XML.
        // lean: no flags: which bits they are isn't known.
        for field in CustomField::all().filter(|f| f.kind() != FieldKind::Flag) {
            let id = crate::custom::assignment_id(field).and_then(|id| u32::try_from(id).ok());
            if let Some((id, v)) = id.and_then(|id| Some((id, custom_value(field.kind(), s.assignments.var(uid, id)?, &picks)?))) {
                o.open("EnterpriseExtendedAttribute");
                o.el("FieldID", id);
                o.text("Value", &v);
                o.close("EnterpriseExtendedAttribute");
            }
        }
        let timephased = s.assignments.var(uid, ASSIGNMENT | 0x31);
        // An even stretch with a break in it may be Contoured in the file; its break says it all.
        let contour = timephased.and_then(|b| u8_at(b, 0x1C)).unwrap_or(0);
        let even = timephased.is_some_and(is_even);
        let typed = typed_parts(s, r, l, &durations).is_some();
        o.el("WorkContour", if typed { 8 } else { contour % 8 });
        let amount = |field: u32| s.assignments.var(uid, ASSIGNMENT | field).and_then(|v| f64_at(v, 0)).filter(|&v| v != 0.0);
        for (number, [work, cost, start, finish]) in (0..).zip(ASSIGNMENT_BASELINES) {
            let date = |field: u32| s.assignments.var(uid, ASSIGNMENT | field).and_then(|v| stamp_at(v, 0));
            let (work, cost, start, finish) = (amount(work), amount(cost), date(start), date(finish));
            // One of nothing at all but its dates is one still, of a cost with none.
            if work.is_none() && cost.is_none() && start.is_none() {
                continue;
            }
            o.open("Baseline");
            o.el("Number", number);
            o.stamp("Start", start);
            o.stamp("Finish", finish);
            if let Some(w) = work {
                o.el("Work", pt_work(w));
            }
            if let Some(c) = cost {
                o.el("Cost", money(c));
            }
            o.close("Baseline");
        }
        if s.version == Version::Mpp14 {
            costs_by_day(o, s.assignments.var(uid, ASSIGNMENT | 0x90).unwrap_or_default());
        }
        if let Some(w) = amount(0x29D) {
            o.el("BudgetWork", pt_work(w));
        }
        if let Some(c) = amount(0x29E) {
            o.el("BudgetCost", money(c));
        }
        if task == 0 && s.version == Version::Mpp14 {
            saved_budgets(o, s, uid);
        }
        // The assignment's day-by-day work: ProjectCraft works it out itself, so only that the
        // file has it is said (the import report lists it as dropped).
        // Of one not begun, whose work goes as its contour does without a break, that says it all.
        let begun = f64_at(f, l.actual_work).is_some_and(|w| w > 0.0) && f64_at(f, l.remaining_work).is_some_and(|w| w > 0.0);
        // Of one under way too, when what is left is the rest of its contour and nothing waits.
        let rest = |b: &[u8]| {
            let waits = stamp_at(f, l.stop) < stamp_at(f, l.resume);
            !waits && (even || s.assignments.var(uid, ASSIGNMENT | 0x32).is_some_and(|did| is_rest_of_contour(did, b)))
        };
        let told = timephased.is_some_and(|b| (even || (1..8).contains(&contour)) && stops(b, true).is_none() && (!begun || rest(b)));
        if !told && timephased.and_then(|b| u16_at(b, 0)).is_some_and(|rows| rows > 0) {
            // For one under way, the periods it was and will be worked in: between them it stops.
            let at = |at: usize| stamp_at(f, at);
            match (at(l.start), at(l.stop), at(l.resume), at(l.finish)) {
                (Some(start), Some(stop), Some(resume), Some(finish)) if begun => {
                    for (kind, from, to) in [(2, start, stop), (1, resume, finish)] {
                        o.open("TimephasedData");
                        o.el("Type", kind);
                        o.stamp("Start", Some(from));
                        o.stamp("Finish", Some(to));
                        // How much isn't read, only that there is some.
                        o.el("Value", "PT1H0M0S");
                        o.close("TimephasedData");
                    }
                }
                _ => {
                    o.open("TimephasedData");
                    o.el("Type", 1);
                    o.close("TimephasedData");
                }
            }
        }
        o.close("Assignment");
    }
    o.close("Assignments");
}

/// The stretches of the work of an assignment, left (var 0x31) or done (0x32): where each starts, in
/// 1/80 of a working minute, and the work done by its end; the last is where it all ends.
fn stretches(b: &[u8], left: bool) -> Option<Vec<(i64, f64)>> {
    let (from, size) = if left { (0x28, 28) } else { (0x20, 20) };
    let rows = b.get(from..)?.chunks_exact(size).take(usize::from(u16_at(b, 0)?));
    let mut at: Vec<(i64, f64)> = rows.map(|r| Some((i64::from(u32_at(r, 0)?), f64_at(r, 4)?))).collect::<Option<_>>()?;
    at.push((i64::from(u32_at(b, 0x18)?), 0.0));
    Some(at)
}

/// The stops in such work, `(after, gap)` in minutes, and the minutes worked: a stretch in which the
/// work done so far doesn't grow is a stop. `None` when it has none.
fn stops(b: &[u8], left: bool) -> Option<(Vec<(i64, i64)>, i64)> {
    let at = stretches(b, left)?;
    // Added up before they are minutes: a tenth of the work can end within one.
    let (mut out, mut worked, mut done) = (Vec::new(), 0i64, 0.0f64);
    for (&(from, sum), &(to, _)) in at.iter().zip(at.get(1..)?) {
        let length = to.checked_sub(from).filter(|m| *m >= 0)?;
        if sum - done > 0.5 {
            worked = worked.checked_add(length)?;
        } else if length >= 80 {
            out.push(((worked + 40) / 80, length / 80));
        }
        done = sum;
    }
    (!out.is_empty()).then_some((out, (worked + 40) / 80))
}

/// Each task's duration and what is left of it, in minutes, by its Unique ID.
fn durations(s: &Storage, l: &TaskLayout) -> HashMap<u32, (i64, i64)> {
    let minutes = |r: &Row, at: usize| u32_at(&r.fixed, at).filter(|&d| d != u32::MAX).map(|d| i64::from(d) / 10);
    let of = |r: &Row| Some((u32_at(&r.fixed, l.uid)?, (minutes(r, l.duration)?, minutes(r, l.remaining_duration)?)));
    s.tasks.records(l.size).filter_map(of).collect()
}

/// What a file moniker begins with: its class.
pub(super) const FILE_MONIKER: [u8; 16] = [3, 3, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];

/// The files of the plans this one is linked to or has inserted, in order: each a Windows file moniker
/// ([MS-OSHARED] 2.3.7.8), the whole path's having no parent folders to go up.
fn linked_plans(blob: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = blob;
    while let Some(at) = rest.windows(FILE_MONIKER.len()).position(|w| w == FILE_MONIKER) {
        rest = rest.get(at + FILE_MONIKER.len()..).unwrap_or_default();
        let up = u16_at(rest, 0).unwrap_or(1);
        let Some(length) = u32_at(rest, 2).and_then(|n| usize::try_from(n).ok()) else { continue };
        let Some(end) = length.checked_add(6) else { continue };
        let Some(ansi) = rest.get(6..end) else { continue };
        // The path in Unicode, when it has one: after a mark and 20 bytes, its sizes and a number.
        let size = end.checked_add(28).and_then(|i| u32_at(rest, i)).and_then(|n| usize::try_from(n).ok());
        let wide = size.and_then(|n| rest.get(end + 34..(end + 34).checked_add(n)?)).map(utf16).filter(|t| !t.is_empty());
        let path = wide.unwrap_or_else(|| ansi.iter().take_while(|b| **b != 0).map(|b| char::from(*b)).collect());
        if up == 0 && !path.is_empty() {
            out.push(path);
        }
    }
    out
}

/// Whether the work of a remaining-work blob goes at one rate whenever it goes on.
fn is_even(b: &[u8]) -> bool {
    let count = usize::from(u16_at(b, 0).unwrap_or(0));
    let rows = b.get(0x28..).unwrap_or_default().as_chunks::<28>().0.iter().take(count);
    let mut rates = rows.map(|r| f64_at(r, 12).unwrap_or(0.0)).filter(|rate| *rate > 0.0);
    rates.next().is_none_or(|first| rates.all(|rate| (rate - first).abs() < first * 1e-6))
}

/// Whether a remaining-work blob stops where its task, `(duration, remaining)`, doesn't: a day typed
/// as none, for that resource alone, who starts `lead` minutes after the task.
fn has_own_gap(b: &[u8], task: Option<&(i64, i64)>, lead: i64) -> bool {
    stops(b, true).is_some_and(|(_, worked)| task.is_some_and(|&(_, left)| worked != left && worked.saturating_add(lead) != left))
}

/// How long after its task an assignment starts, in minutes: its own delay and leveling's.
fn lead(s: &Storage, r: &Row) -> i64 {
    // lean: where the 2007 layout has them isn't known.
    let late = |at: usize| u32_at(&r.fixed, at).map_or(0, |d| i64::from(d) / 10);
    if s.version == Version::Mpp14 { late(0x40).saturating_add(late(0x64)).min(crate::model::MAX_MINUTES) } else { 0 }
}

/// Whether the work of a remaining-work blob was typed by day: with no contour, or Contoured, and not
/// all at one rate, or with a gap of its own.
fn is_typed(b: &[u8], task: Option<&(i64, i64)>, lead: i64) -> bool {
    let rows = u16_at(b, 0).unwrap_or(0);
    matches!(u8_at(b, 0x1C), Some(0 | 8)) && rows > 0 && (!is_even(b) || has_own_gap(b, task, lead))
}

/// Whether the stretches of a remaining-work blob are what its contour leaves after those of the
/// work done, each to the minute: then the contour says it all.
fn is_rest_of_contour(did: &[u8], b: &[u8]) -> bool {
    let Some(contour) = u8_at(b, 0x1C).and_then(|c| crate::model::Contour::from_code(c.into())) else { return false };
    // In tenths of a minute, of the assignment's own time.
    let [Some(done), Some(left)] = [did, b].map(|b| u32_at(b, 0x18).map(|t| i64::from(t) / 8)) else { return false };
    let duration = done.saturating_add(left);
    let (mut starts, mut last) = (Vec::new(), None);
    for (i, share) in (0..).zip(contour.shares()) {
        if duration.saturating_mul(i + 1) / 10 > done && last.replace(share) != Some(share) {
            starts.push((duration.saturating_mul(i) / 10 - done).max(0));
        }
    }
    let rows = b.get(0x28..).unwrap_or_default().as_chunks::<28>().0.iter().take(u16_at(b, 0).map_or(0, usize::from));
    let rows: Vec<i64> = rows.filter_map(|r| u32_at(r, 0)).map(|t| i64::from(t) / 8).collect();
    rows.len() == starts.len() && rows.iter().zip(&starts).all(|(a, b)| (a - b).abs() <= 10)
}

/// Each split task's breaks, by the task's Unique ID: in the work done, and in what is left. A stop
/// is taken for a split only when the minutes worked are the task's done or remaining duration, so
/// nothing is moved on a misreading; the report says the day-by-day work of the others is dropped.
/// One resource's alone, in days typed, are kept with those (`typed`).
pub(super) fn splits(s: &Storage, typed: &BTreeMap<(i64, i64), Vec<(i64, i64)>>) -> BTreeMap<i64, Vec<Split>> {
    let (l, a) = match s.version {
        Version::Mpp14 => (&TASK14, &ASSIGNMENT14),
        Version::Mpp12 => (&TASK12, &ASSIGNMENT12),
    };
    let durations = durations(s, l);
    let mut out: BTreeMap<i64, Vec<Split>> = BTreeMap::new();
    // Those of days typed, till another resource stops too.
    let mut own = std::collections::BTreeSet::new();
    for r in s.assignments.records(a.size) {
        let found = || {
            let (uid, task) = (u32_at(&r.fixed, 0)?, u32_at(&r.fixed, 4)?);
            let &(duration, remaining) = durations.get(&task)?;
            let done = duration.checked_sub(remaining).filter(|d| *d >= 0)?;
            // One who starts after the task: the time till then may be in its duration, and in what
            // is done of it.
            let lead = lead(s, r);
            let own = s.assignments.var(uid, ASSIGNMENT | 0x32).filter(|_| lead > 0).and_then(|b| stretches(b, false)).unwrap_or_default();
            let gone = own
                .iter()
                .zip(own.get(1..).unwrap_or_default())
                .fold((0i64, 0.0f64), |(all, sum), (x, next)| (if x.1 - sum > 0.5 { all.saturating_add(next.0 - x.0) } else { all }, x.1));
            let gone = if lead > 0 { (gone.0 + 40) / 80 } else { done };
            let of = |field: u32, left: bool, whole: i64, before: i64| {
                let (stops, worked) = s.assignments.var(uid, ASSIGNMENT | field).and_then(|b| stops(b, left)).unwrap_or_default();
                // One before any work is a delay, and one after all of it nothing.
                // The task can be under way before they start.
                let late = lead > 0 && worked.saturating_add(lead) == if left { duration - before } else { whole };
                let sound = (worked == whole || late) && stops.iter().all(|(after, _)| *after > 0 && *after < worked);
                stops.into_iter().filter(move |_| sound).map(move |(after, gap)| Split::new(after.saturating_add(before).saturating_add(lead), gap))
            };
            let all: Vec<Split> = of(0x32, false, done, 0).chain(of(0x31, true, remaining, gone)).collect();
            (!all.is_empty()).then_some((i64::from(task), all))
        };
        if let Some((task, splits)) = found() {
            let mine = i32_at(&r.fixed, 8).is_some_and(|r| typed.contains_key(&(task, i64::from(r))));
            if out.contains_key(&task) || !mine {
                own.remove(&task);
            } else {
                own.insert(task);
            }
            out.entry(task).or_insert(splits);
        }
    }
    out.retain(|task, _| !own.contains(task));
    out
}

/// The budget each baseline saved, of an assignment on the project itself.
fn saved_budgets(o: &mut Out, s: &Storage, uid: u32) {
    for slot in 0..11 {
        let var = |part: u32| s.assignments.var(uid, ASSIGNMENT | (0x2A1 + 4 * slot + part));
        let amount = |part: u32| var(part).and_then(|v| f64_at(v, 0)).filter(|v| *v > 0.0);
        let Some(whole) = amount(0).map(pt_work).or_else(|| amount(1).map(money)) else { continue };
        let mut text = format!("{slot} {whole}");
        let (days, shown): (_, fn(f64) -> String) =
            if amount(0).is_some() { (work_curve(var(2).unwrap_or_default()), pt_work) } else { (curve(var(3).unwrap_or_default()), money) };
        days.iter().for_each(|(from, to, n)| text.push_str(&format!(" {}/{}={}", from.iso(), to.iso(), shown(*n))));
        o.el(super::SAVED_BUDGET, text);
    }
}

/// What an assignment cost by day, as typed.
fn costs_by_day(o: &mut Out, b: &[u8]) {
    for (from, to, cost) in curve(b) {
        o.open("TimephasedData");
        o.el("Type", 6);
        o.stamp("Start", Some(from));
        o.stamp("Finish", Some(to));
        o.el("Value", money(cost));
        o.close("TimephasedData");
    }
}

/// The stretches of a cost by day and what each has, from rows of when one starts and the cost up to
/// its end.
fn curve(b: &[u8]) -> Vec<(Stamp, Stamp, f64)> {
    let rows = b.get(0x20..).unwrap_or_default().as_chunks::<20>().0;
    let count = usize::from(u16_at(b, 0).unwrap_or(0)).saturating_sub(1);
    let rows: Vec<(Option<Stamp>, f64)> =
        rows.iter().take(count).map(|r| (u32_at(r, 0).and_then(stamp32), f64_at(r, 12).filter(|c| c.is_finite()).unwrap_or(0.0))).collect();
    shares(&rows)
}

/// The same of a baseline's work by day, whose rows are: when a stretch starts, the work up to its
/// end, its working time, and whether nothing is done in it.
fn work_curve(b: &[u8]) -> Vec<(Stamp, Stamp, f64)> {
    let rows = b.get(0x2C..).unwrap_or_default().as_chunks::<20>().0;
    let count = usize::from(u16_at(b, 0).unwrap_or(0)).saturating_sub(1);
    let row = |r: &[u8; 20]| (u32_at(r, 0).and_then(stamp32), f64_at(r, 4).filter(|w| w.is_finite()).unwrap_or(0.0));
    shares(&rows.iter().take(count).map(row).collect::<Vec<_>>())
}

/// What is in each stretch, of rows of when one starts and what there is up to its end.
fn shares(rows: &[(Option<Stamp>, f64)]) -> Vec<(Stamp, Stamp, f64)> {
    let mut out = Vec::new();
    let mut before = 0.0;
    for (i, (from, upto)) in rows.iter().enumerate() {
        let cost = upto - before;
        before = *upto;
        let (Some(from), Some(mut to)) = (*from, rows.get(i + 1).and_then(|r| r.0)) else { continue };
        if cost.abs() < 0.005 {
            continue;
        }
        // Up to midnight is that day still.
        if to.time == 0 && from.day.checked_add(1) == Some(to.day) {
            to = Stamp { day: from.day, time: 14_390 };
        }
        out.push((from, to, cost));
    }
    out
}

/// The working minutes and the work in them of a blob's stretches, one after the other.
fn parts(b: &[u8], left: bool) -> Option<Vec<(i64, i64)>> {
    // Added up before it is minutes.
    let minutes = |work: f64| Some((work / 1_000.0).round()).filter(|w| (0.0..1e12).contains(w)).map(|w| w as i64);
    let mut at = stretches(b, left)?;
    if let [(whole, _)] = *at.as_slice() {
        // An even one's row isn't counted.
        at = vec![(0, f64_at(b, 0x10)?), (whole, 0.0)];
    }
    let mut before = 0i64;
    let part = |(&(from, work), &(to, _)): (&(i64, f64), &(i64, f64))| {
        let upto = minutes(work)?;
        let part = ((to + 40) / 80 - (from + 40) / 80, upto.checked_sub(before)?.max(0));
        before = upto;
        Some(part)
    };
    let all = at.iter().zip(at.get(1..)?).map(part).collect::<Option<Vec<_>>>()?;
    Some(all.into_iter().filter(|(length, _)| *length > 0).collect())
}

/// The work of an assignment typed by day, one stretch after the other: what is done of it, and
/// then what is left. Of work begun, one with no contour that doesn't go at one rate, to the minute.
fn typed_parts(s: &Storage, r: &Row, l: &AssignmentLayout, durations: &HashMap<u32, (i64, i64)>) -> Option<Vec<(i64, i64)>> {
    let (uid, task) = (u32_at(&r.fixed, 0)?, u32_at(&r.fixed, 4)?);
    let left = s.assignments.var(uid, ASSIGNMENT | 0x31)?;
    if f64_at(&r.fixed, l.actual_work).is_none_or(|w| w <= 0.0) {
        return is_typed(left, durations.get(&task), lead(s, r)).then(|| parts(left, true))?;
    }
    if !matches!(u8_at(left, 0x1C), Some(0 | 8)) {
        return None;
    }
    let mut all = parts(s.assignments.var(uid, ASSIGNMENT | 0x32)?, false)?;
    if f64_at(&r.fixed, l.remaining_work).is_some_and(|w| w > 0.0) {
        let mut rest = parts(left, true)?;
        // The stretch it stopped in is one still.
        if let (Some(last), Some(first)) = (all.last_mut(), rest.first().copied())
            && alike(*last, (last.0.saturating_add(first.0), last.1.saturating_add(first.1)))
        {
            *last = (last.0.saturating_add(first.0), last.1.saturating_add(first.1));
            rest.remove(0);
        }
        all.extend(rest);
    }
    varies(&all).then_some(all)
}

/// Whether stretches of work, `(minutes, work)`, go at more than one rate, apart from any without.
pub(crate) fn varies(parts: &[(i64, i64)]) -> bool {
    let worked = || parts.iter().filter(|p| p.1 > 0);
    let whole = worked().fold((0i64, 0i64), |a, p| (a.0.saturating_add(p.0), a.1.saturating_add(p.1)));
    !worked().all(|p| alike(*p, whole))
}

/// Whether a part of a stretch, `(minutes, work)`, goes at the rate of all of it, but for a minute
/// of either.
pub(crate) fn alike(part: (i64, i64), whole: (i64, i64)) -> bool {
    let [l, w, length, work] = [part.0, part.1, whole.0, whole.1].map(i128::from);
    (w * length - l * work).abs() <= length + work
}

/// By the task's and the resource's Unique ID, the work of each assignment that was typed by day.
pub(super) fn shapes(s: &Storage) -> BTreeMap<(i64, i64), Vec<(i64, i64)>> {
    let l = match s.version {
        Version::Mpp14 => &ASSIGNMENT14,
        Version::Mpp12 => &ASSIGNMENT12,
    };
    let durations = durations(s, if s.version == Version::Mpp14 { &TASK14 } else { &TASK12 });
    let shape = |r: &Row| Some(((i64::from(u32_at(&r.fixed, 4)?), i64::from(i32_at(&r.fixed, 8)?)), typed_parts(s, r, l, &durations)?));
    s.assignments.records(l.size).filter_map(shape).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtf_notes_read_as_text() {
        let rtf = br"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator x;}\f0 NOTE for T003 \'e9t\'e9 \'96\endash\par line \u10003?.}";
        assert_eq!(rtf_text(rtf), "NOTE for T003 \u{e9}t\u{e9} ––\nline \u{2713}.");
        assert_eq!(rtf_text(b"plain"), "plain");
        assert_eq!(rtf_text(b"{\\rtf\\"), "");
    }

    #[test]
    fn linked_plans_are_read_from_their_monikers() {
        let moniker = |up: u16, ansi: &str, wide: &str| {
            let wide: Vec<u8> = wide.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let head = [3, 3, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
            let mut b =
                [&head[..], &up.to_le_bytes(), &(ansi.len() as u32 + 1).to_le_bytes(), ansi.as_bytes(), &[0], &[0xFF, 0xFF, 0xAD, 0xDE], &[0; 20]]
                    .concat();
            let size = if wide.is_empty() { 0 } else { wide.len() as u32 + 6 };
            b.extend(size.to_le_bytes());
            if size > 0 {
                b.extend([&(wide.len() as u32).to_le_bytes()[..], &[3, 0], &wide].concat());
            }
            b
        };
        let blob = [vec![9; 40], moniker(0, "C:\\a.mpp", "C:\\\u{e9}.mpp"), moniker(1, "a.mpp", ""), moniker(0, "D:\\b.mpp", "")].concat();
        assert_eq!(linked_plans(&blob), ["C:\\\u{e9}.mpp", "D:\\b.mpp"]);
        for cut in 0..blob.len() {
            linked_plans(&blob[..cut]);
        }
        assert!(linked_plans(&[0xFF; 90]).is_empty());
    }

    #[test]
    fn an_undated_baseline_of_zeros_was_never_set() {
        assert!(is_nothing(None, None, None) && is_nothing(Some(0.0), Some(0.0), Some(0)));
        assert!(!is_nothing(Some(5.0), None, None) && !is_nothing(None, Some(60.0), None) && !is_nothing(None, None, Some(4_800)));
    }

    #[test]
    fn baselines_follow_the_field_numbering() {
        assert_eq!(baseline_fields(1)[0], 0x1E2);
        assert_eq!(baseline_fields(2)[0], 0x1ED);
        assert_eq!(baseline_fields(6)[0], 0x220);
        assert_eq!(baseline_fields(10)[0], 0x24C);
    }

    #[test]
    fn text_is_escaped_and_cleaned() {
        assert_eq!(esc("a<b & \u{1}c"), "a&lt;b &amp; c");
    }
}
