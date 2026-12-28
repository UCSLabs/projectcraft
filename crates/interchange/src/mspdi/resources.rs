//! Resources, assignments and their costs from Microsoft Project XML, by Microsoft's published
//! schema documentation: `Resource`
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/xml-schema-for-the-resources-element>)
//! and `Assignment`
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/xml-schema-for-the-assignments-element>).
//!
//! - A resource's `Type` is 0 material, 1 work, 2 cost (newer files also mark a cost resource with
//!   `IsCostResource`). `MaxUnits` is a share of full time (`1` is 100%). `StandardRate`,
//!   and `OvertimeRate` are decimal amounts of the project currency, but `CostPerUse` and every
//!   `Cost` are in hundredths of it (as files Project wrote have them: 25000 is £250.00); a work
//!   resource's rates are per hour, as Microsoft's Project Server reference has the same fields
//!   ("the rate of pay per hour", `RES_STD_RATE`), `StandardRateFormat` being only the unit they
//!   are shown in. A material's rate is per unit of its `MaterialLabel`. `AccrueAt` is 1 start,
//!   2 end, 3 prorated. A resource's `CalendarUID` names its own calendar.
//! - `Rates` holds the cost rate tables, `RateTable` 0 to 4 (A to E). ProjectCraft holds one rate
//!   per resource, the resource's own fields: a table B to E with any amount in it is dropped, a
//!   report line a table, and so are rates that change over time in table A.
//! - An assignment's `Units` are a share of full time for a work resource (`0.5` is 50%) and a
//!   quantity of its label for a material; its `Work` is an `xs:duration`; a cost resource's
//!   amount is its `Cost`. `WorkContour` 0 is flat; any other contour (1 back loaded, 2 front
//!   loaded, 3 double peak, 4 early peak, 5 late peak, 6 bell, 7 turtle, 8 contoured) is made flat,
//!   a report line each.
//!
//! Every value is hostile: counts are capped at the model's ([`MAX_RESOURCES`],
//! [`MAX_ASSIGNMENTS`], [`MAX_TASK_ASSIGNMENTS`]), amounts, units and work are clamped to what the
//! model holds, money is read exactly ([`number`]), and unknown codes are report lines.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::custom::FileValue;
use crate::model::{
    AccrueAt, Assignment, Available, CalendarId, FULL_TIME, MAX_ASSIGNMENTS, MAX_AVAILABILITY, MAX_EXCEPTIONS, MAX_MINUTES, MAX_MONEY, MAX_QUANTITY,
    MAX_RESOURCE_TEXT, MAX_RESOURCES, MAX_TABLE_RATES, MAX_TASK_ASSIGNMENTS, MAX_UNITS, MAX_WORK, Moment, Outline, Project, RATE_TABLES, RateRow,
    Resource, ResourceCalendar, ResourceDetails, ResourceId, ResourceType, Split, TaskId, Units, check_name, clean,
};
use crate::{Outcome, ReportLine};

use super::number::{self, Read};
use super::tracking::AssignmentActuals;
use super::{child, duration_minutes, int, is, line, named_list, plural, truthy};

const RESOURCE: &[&str] = &["Project", "Resources", "Resource"];
const RESOURCE_CODE: &[&str] = &["Project", "Resources", "Resource", "OutlineCode"];
const RESOURCE_CUSTOM: &[&str] = &["Project", "Resources", "Resource", "ExtendedAttribute"];
const RATE: &[&str] = &["Project", "Resources", "Resource", "Rates", "Rate"];
const AVAILABILITY: &[&str] = &["Project", "Resources", "Resource", "AvailabilityPeriods", "AvailabilityPeriod"];
const ASSIGNMENT: &[&str] = &["Project", "Assignments", "Assignment"];
const ASSIGNMENT_CUSTOM: &[&str] = &["Project", "Assignments", "Assignment", "ExtendedAttribute"];
/// Where Microsoft Project writes an assignment's custom fields, its own or not.
const ASSIGNMENT_ENTERPRISE: &[&str] = &["Project", "Assignments", "Assignment", "EnterpriseExtendedAttribute"];
const ASSIGNMENT_BASELINE: &[&str] = &["Project", "Assignments", "Assignment", "Baseline"];

/// Rates kept of one resource: five full tables.
const MAX_RATES: usize = MAX_TABLE_RATES * RATE_TABLES.len();
/// Longest text kept of a number or code field.
const MAX_FIELD: usize = 64;
/// Exception days given to resources across the project; past it a resource's own exceptions are
/// dropped (a file sharing one big calendar among many resources can't multiply it).
const MAX_RESOURCE_EXCEPTION_DAYS: usize = 2 * MAX_EXCEPTIONS;

fn kept(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.chars().take(MAX_FIELD).collect())
}

/// Longer than a name or label is kept, but cut so a hostile one costs nothing.
fn text_kept(text: &str) -> String {
    text.trim().chars().take(MAX_RESOURCE_TEXT.saturating_mul(2)).collect()
}

/// One `Rate` of a resource's `Rates`.
#[derive(Debug, Default)]
struct FileRate {
    table: Option<i64>,
    from: Option<crate::model::Date>,
    standard: Option<String>,
    overtime: Option<String>,
    per_use: Option<String>,
}

/// A resource as the file has it.
#[derive(Debug, Default)]
struct FileResource {
    uid: Option<i64>,
    id: Option<i64>,
    name: String,
    kind: Option<String>,
    cost: bool,
    null: bool,
    /// `None` when the file has no `Initials`: the resource gets the first letter of its name.
    initials: Option<String>,
    group: String,
    material_label: String,
    max_units: Option<String>,
    standard_rate: Option<String>,
    overtime_rate: Option<String>,
    cost_per_use: Option<String>,
    accrue_at: Option<String>,
    calendar: Option<i64>,
    rates: Vec<FileRate>,
    /// Its availability periods, as far as [`MAX_AVAILABILITY`]: from, to and units.
    availability: Vec<[Option<String>; 3]>,
    /// A pronunciation, which ProjectCraft doesn't hold.
    phonetics: bool,
    /// Its custom field values, the one open last, and whether there were more than a resource has.
    custom: Vec<FileValue>,
    custom_over: bool,
    details: ResourceDetails,
}

/// An assignment as the file has it.
#[derive(Debug, Default)]
struct FileAssignment {
    task: Option<i64>,
    resource: Option<i64>,
    units: Option<String>,
    /// `None` if absent, `Some(None)` if unreadable.
    work: Option<Option<i64>>,
    cost: Option<String>,
    contour: Option<i64>,
    table: Option<i64>,
    fixed_material: Option<bool>,
    /// Its overtime work, and whether some is unreadable or said to be done.
    overtime: i64,
    odd_overtime: bool,
    /// How much of it is done.
    overtime_done: Option<i64>,
    /// When it was done, as told, and whether any of that is unreadable.
    overtime_told: Vec<(Moment, Moment, i64)>,
    odd_told: bool,
    /// How many of `worked` are work done.
    done_count: usize,
    hyperlink: crate::model::Hyperlink,
    /// Its custom field values, the one open last, and whether there were more than it can have.
    custom: Vec<FileValue>,
    custom_over: bool,
    /// Its `Delay`, and its `LevelingDelay` with the unit it shows in, in tenths of a minute.
    delay: Option<String>,
    start: Option<Moment>,
    finish: Option<Moment>,
    leveling_delay: Option<String>,
    leveling_delay_format: Option<i64>,
    notes: String,
    /// `BudgetWork` and `BudgetCost`, when they aren't nothing.
    budget: [Option<String>; 2],
    /// The same as each baseline saved it, from a `.mpp` ([`crate::mpp::SAVED_BUDGET`]).
    saved: Vec<String>,
    timephased: bool,
    /// The periods with work in them, as far as [`MAX_PERIODS`]; and the one being read, with
    /// whether it has any.
    periods: Vec<(Moment, Moment)>,
    /// The same, with their work.
    worked: Vec<(Moment, Moment, i64)>,
    /// How many of them, from the first, were done.
    done: usize,
    period: Period,
    /// Actual cost by day, as far as [`MAX_PERIODS`]: the day, none for a period of several, and
    /// the amount.
    cost_days: Vec<(Option<crate::model::Date>, String)>,
    /// `ActualWork` and `ActualCost`, compared with ProjectCraft's ([`super::tracking`]).
    actual_work: Option<String>,
    actual_cost: Option<String>,
    baselines: super::tracking::Baselines,
}

/// A `TimephasedData` element as it is read.
#[derive(Debug, Default)]
struct Period {
    kind: Option<i64>,
    start: Option<Moment>,
    finish: Option<Moment>,
    /// Working minutes.
    work: i64,
    /// As the file has it.
    value: String,
}

/// Reads the `Resources` and `Assignments` collections as the file is walked.
#[derive(Debug, Default)]
pub(super) struct Reader {
    resources: Vec<FileResource>,
    resource: Option<FileResource>,
    rate: Option<FileRate>,
    /// Resources past [`MAX_RESOURCES`], only counted.
    resource_overflow: usize,
    /// Null resources (`IsNull`), blank rows of the sheet.
    blank: usize,
    assignments: Vec<FileAssignment>,
    assignment: Option<FileAssignment>,
    /// Assignments past [`MAX_ASSIGNMENTS`], only counted.
    assignment_overflow: usize,
    /// By resource UID: its budget work and cost on the project as a whole.
    budgets: HashMap<i64, [Option<String>; 2]>,
    /// The same, for those of its baselines.
    saved: HashMap<i64, Vec<String>>,
    /// Those with budget work or cost on a task.
    budgeted: HashSet<i64>,
    /// The work periods of tasks with no resource, by the task's UID.
    pub(super) alone: Vec<(i64, Vec<(Moment, Moment)>)>,
    /// What those cost by day, by the task's UID.
    own_costs: Vec<(i64, Vec<(Option<crate::model::Date>, String)>)>,
    /// Splits read from elsewhere than the periods, by the task's UID.
    pub(super) splits: BTreeMap<i64, Vec<Split>>,
    /// Work typed by day read from elsewhere.
    pub(super) shapes: Shapes,
}

/// By the task's and the resource's UID: working minutes and the work in them, one after the other.
pub(crate) type Shapes = BTreeMap<(i64, i64), Vec<(i64, i64)>>;

/// The most timephased periods kept for one assignment: over ten years of days.
const MAX_PERIODS: usize = 4_000;
/// The kind of a period of actual cost, and the most characters of its amount kept.
const ACTUAL_COST: i64 = 6;
const MAX_AMOUNT: usize = 64;

/// Whether `path` is inside `Resources` or `Assignments`.
fn ours(path: &[String]) -> bool {
    matches!(path, [p, c, ..] if p == "Project" && (c == "Resources" || c == "Assignments"))
}

impl Reader {
    /// An element opened; whether it was one of these collections'.
    pub(super) fn open(&mut self, path: &[String]) -> bool {
        if !ours(path) {
            return false;
        }
        if is(path, RESOURCE) {
            self.resource = Some(FileResource::default());
        } else if is(path, RESOURCE_CUSTOM) || is(path, RESOURCE_CODE) {
            if let Some(r) = self.resource.as_mut() {
                r.custom_over |= r.custom.len() >= super::MAX_CUSTOM;
                if !r.custom_over {
                    r.custom.push(FileValue::default());
                }
            }
        } else if is(path, ASSIGNMENT_CUSTOM) || is(path, ASSIGNMENT_ENTERPRISE) {
            if let Some(a) = self.assignment.as_mut() {
                a.custom_over |= a.custom.len() >= super::MAX_CUSTOM;
                if !a.custom_over {
                    a.custom.push(FileValue::default());
                }
            }
        } else if is(path, RATE) {
            self.rate = Some(FileRate::default());
        } else if is(path, AVAILABILITY) {
            if let Some(r) = self.resource.as_mut() {
                // One past the most, to say some are left out.
                if r.availability.len() <= MAX_AVAILABILITY {
                    r.availability.push([None, None, None]);
                }
            }
        } else if is(path, ASSIGNMENT) {
            self.assignment = Some(FileAssignment::default());
        } else if child(path, ASSIGNMENT) == Some("TimephasedData")
            && let Some(a) = self.assignment.as_mut()
        {
            a.period = Period::default();
        } else if let Some(a) = self.assignment.as_mut() {
            if is(path, ASSIGNMENT_BASELINE) {
                a.baselines.open();
            } else if child(path, ASSIGNMENT_BASELINE) == Some("TimephasedData")
                && let Some(b) = a.baselines.current()
            {
                b.timephased();
            }
        }
        true
    }

    /// An element closed with its text; whether it was one of these collections'.
    pub(super) fn close(&mut self, path: &[String], text: &str) -> bool {
        if !ours(path) {
            return false;
        }
        if is(path, RESOURCE) {
            if let Some(r) = self.resource.take() {
                self.keep_resource(r);
            }
        } else if is(path, RATE) {
            if let (Some(rate), Some(r)) = (self.rate.take(), self.resource.as_mut())
                && r.rates.len() < MAX_RATES
            {
                r.rates.push(rate);
            }
        } else if let Some(name) = child(path, RATE) {
            if let Some(rate) = self.rate.as_mut() {
                match name {
                    "RateTable" => rate.table = int(text),
                    "RatesFrom" => rate.from = super::tracking::moment(text).map(|m| m.date),
                    "StandardRate" => rate.standard = kept(text),
                    "OvertimeRate" => rate.overtime = kept(text),
                    "CostPerUse" => rate.per_use = kept(text),
                    _ => {}
                }
            }
        } else if let Some(name) = child(path, AVAILABILITY) {
            let at = ["AvailableFrom", "AvailableTo", "AvailableUnits"].iter().position(|n| *n == name);
            let period = self.resource.as_mut().and_then(|r| r.availability.last_mut());
            if let Some(slot) = period.zip(at).and_then(|(p, i)| p.get_mut(i)) {
                *slot = kept(text);
            }
        } else if let Some(name) = child(path, RESOURCE_CUSTOM).or_else(|| child(path, RESOURCE_CODE)) {
            if let Some(v) = self.resource.as_mut().filter(|r| !r.custom_over).and_then(|r| r.custom.last_mut()) {
                v.read(name, text);
            }
        } else if let Some(name) = child(path, ASSIGNMENT_CUSTOM).or_else(|| child(path, ASSIGNMENT_ENTERPRISE)) {
            if let Some(v) = self.assignment.as_mut().filter(|a| !a.custom_over).and_then(|a| a.custom.last_mut()) {
                v.read(name, text);
            }
        } else if let Some(name) = child(path, RESOURCE) {
            if let Some(r) = self.resource.as_mut() {
                resource_field(r, name, text);
            }
        } else if is(path, ASSIGNMENT) {
            if let Some(a) = self.assignment.take() {
                self.keep_assignment(a);
            }
        } else if let [.., parent, name] = path
            && parent == "TimephasedData"
            && path.len() == ASSIGNMENT.len() + 2
        {
            if let Some(a) = self.assignment.as_mut() {
                match name.as_str() {
                    "Type" => a.period.kind = int(text),
                    "Start" => a.period.start = super::tracking::moment(text),
                    "Finish" => a.period.finish = super::tracking::moment(text),
                    "Value" => {
                        a.period.work = super::duration_minutes(text).unwrap_or(0);
                        a.period.value = text.trim().chars().take(MAX_AMOUNT).collect();
                    }
                    _ => {}
                }
            }
        } else if child(path, ASSIGNMENT) == Some("TimephasedData") {
            if let Some(a) = self.assignment.as_mut() {
                if a.period.kind != Some(ACTUAL_COST) {
                    a.timephased = true;
                } else if a.cost_days.len() < MAX_PERIODS && !a.period.value.trim_matches(['0', '.']).is_empty() {
                    let day = a.period.start.zip(a.period.finish).filter(|(s, f)| s.date == f.date).map(|(s, _)| s.date);
                    a.cost_days.push((day, std::mem::take(&mut a.period.value)));
                }
            }
            if let Some(a) = self.assignment.as_mut().filter(|a| a.period.kind == Some(3)) {
                match (a.period.start, a.period.finish, a.period.work) {
                    (Some(from), Some(to), work) if a.overtime_told.len() < MAX_PERIODS => a.overtime_told.push((from, to, work)),
                    _ => a.odd_told = true,
                }
            }
            if let Some(a) = self.assignment.as_mut()
                // Remaining and actual work; the rest are overtime, costs and baselines.
                && let Period { kind: Some(1 | 2), start: Some(s), finish: Some(f), work, .. } = a.period
                && work > 0
                && s < f
                && a.periods.len() < MAX_PERIODS
            {
                if a.period.kind == Some(2) {
                    a.done = a.worked.len() + 1;
                    a.done_count += 1;
                }
                a.periods.push((s, f));
                a.worked.push((s, f, work));
            }
        } else if is(path, ASSIGNMENT_BASELINE) {
            if let Some(a) = self.assignment.as_mut() {
                a.baselines.close();
            }
        } else if let Some(name) = child(path, ASSIGNMENT_BASELINE) {
            if let Some(b) = self.assignment.as_mut().and_then(|a| a.baselines.current()) {
                b.read(name, text);
            }
        } else if let Some(name) = child(path, ASSIGNMENT)
            && let Some(a) = self.assignment.as_mut()
        {
            assignment_field(a, name, text);
        }
        true
    }

    fn keep_resource(&mut self, r: FileResource) {
        // UID 0 is Project's own placeholder, not a resource.
        if r.uid == Some(0) {
            return;
        }
        if r.null {
            self.blank = self.blank.saturating_add(1);
        } else if self.resources.len() < MAX_RESOURCES {
            self.resources.push(r);
        } else {
            self.resource_overflow = self.resource_overflow.saturating_add(1);
        }
    }

    fn keep_assignment(&mut self, mut a: FileAssignment) {
        // A task without resources has an assignment to resource -65535.
        if a.resource.is_some_and(|r| r < 0) {
            if let Some(t) = a.task.filter(|_| !a.cost_days.is_empty() && self.own_costs.len() < MAX_ASSIGNMENTS) {
                self.own_costs.push((t, std::mem::take(&mut a.cost_days)));
            }
            if let Some(t) = a.task.filter(|_| !a.periods.is_empty() && self.alone.len() < MAX_ASSIGNMENTS) {
                self.alone.push((t, a.periods));
            }
            return;
        }
        if self.assignments.len() < MAX_ASSIGNMENTS {
            if let Some(r) = a.resource.filter(|_| a.budget.iter().any(Option::is_some)) {
                if a.task == Some(0) {
                    self.budgets.insert(r, a.budget.clone());
                } else {
                    self.budgeted.insert(r);
                }
            }
            if let Some(r) = a.resource.filter(|_| a.task == Some(0) && !a.saved.is_empty()) {
                self.saved.insert(r, std::mem::take(&mut a.saved));
            }
            self.assignments.push(a);
        } else {
            self.assignment_overflow = self.assignment_overflow.saturating_add(1);
        }
    }

    /// The calendars the resources name, by UID.
    pub(super) fn calendar_uids(&self) -> BTreeSet<i64> {
        self.resources.iter().filter_map(|r| r.calendar).filter(|c| *c >= 0).collect()
    }
}

fn resource_field(r: &mut FileResource, name: &str, text: &str) {
    match name {
        "UID" => r.uid = int(text),
        "ID" => r.id = int(text),
        "Name" => r.name = text_kept(text),
        "Type" => r.kind = kept(text),
        "IsCostResource" => r.cost = truthy(text),
        "IsNull" => r.null = truthy(text),
        "Initials" => r.initials = Some(text_kept(text)),
        "Group" => r.group = text_kept(text),
        "MaterialLabel" => r.material_label = text_kept(text),
        "MaxUnits" => r.max_units = kept(text),
        "StandardRate" => r.standard_rate = kept(text),
        "OvertimeRate" => r.overtime_rate = kept(text),
        "CostPerUse" => r.cost_per_use = kept(text),
        "AccrueAt" => r.accrue_at = kept(text),
        "CalendarUID" => r.calendar = int(text),
        "EmailAddress" => text.clone_into(&mut r.details.email),
        "Code" => text.clone_into(&mut r.details.code),
        "Notes" => text.clone_into(&mut r.details.notes),
        "Hyperlink" => text.clone_into(&mut r.details.hyperlink.text),
        "HyperlinkAddress" => text.clone_into(&mut r.details.hyperlink.address),
        "HyperlinkSubAddress" => text.clone_into(&mut r.details.hyperlink.sub_address),
        "BookingType" => r.details.proposed = int(text) == Some(1),
        "IsGeneric" => r.details.generic = truthy(text),
        "IsInactive" => r.details.inactive = truthy(text),
        "IsBudget" => r.details.budget = truthy(text),
        "CanLevel" => r.details.no_leveling = !truthy(text),
        "NTAccount" => text.clone_into(&mut r.details.logon),
        "Phonetics" => r.phonetics |= !text.trim().is_empty(),
        _ => {}
    }
}

fn assignment_field(a: &mut FileAssignment, name: &str, text: &str) {
    let nonzero_work = || duration_minutes(text).is_some_and(|m| m != 0);
    let nonzero = || number::scaled(text, 4).is_some_and(|(v, _)| v != 0);
    match name {
        "TaskUID" => a.task = int(text),
        "ResourceUID" => a.resource = int(text),
        "Units" => a.units = kept(text),
        "Work" => a.work = Some(duration_minutes(text)),
        "Cost" => a.cost = kept(text),
        "WorkContour" => a.contour = int(text),
        "CostRateTable" => a.table = int(text),
        "FixedMaterial" => a.fixed_material = Some(truthy(text)),
        "OvertimeWork" => match duration_minutes(text) {
            Some(m) => a.overtime = m,
            None => a.odd_overtime |= kept(text).is_some(),
        },
        "Delay" => a.delay = kept(text),
        "Start" => a.start = super::tracking::moment(text),
        "Finish" => a.finish = super::tracking::moment(text),
        "LevelingDelay" => a.leveling_delay = kept(text),
        "LevelingDelayFormat" => a.leveling_delay_format = int(text),
        "Notes" => text.clone_into(&mut a.notes),
        "Hyperlink" => text.clone_into(&mut a.hyperlink.text),
        "HyperlinkAddress" => text.clone_into(&mut a.hyperlink.address),
        "HyperlinkSubAddress" => text.clone_into(&mut a.hyperlink.sub_address),
        "ActualOvertimeWork" => match duration_minutes(text) {
            Some(m) => a.overtime_done = Some(m).filter(|m| *m != 0),
            None => a.odd_overtime |= nonzero_work(),
        },
        "ActualOvertimeCost" => a.odd_overtime |= nonzero(),
        "ActualWork" => a.actual_work = kept(text),
        "ActualCost" => a.actual_cost = kept(text),
        "BudgetWork" if nonzero_work() => a.budget[0] = kept(text),
        "BudgetCost" if nonzero() => a.budget[1] = kept(text),
        crate::mpp::SAVED_BUDGET if a.saved.len() < usize::from(crate::model::BASELINE_SLOTS) => a.saved.push(text.to_owned()),
        _ => {}
    }
}

/// A budget as a baseline saved it ([`crate::mpp::SAVED_BUDGET`]), when it is one a resource of
/// `kind` can have.
fn saved_budget(p: &Project, kind: ResourceType, digits: u32, text: &str) -> Option<(u8, crate::model::BudgetBaseline)> {
    let amount = |text: &str| {
        let n = match kind {
            ResourceType::Work => duration_minutes(text)?,
            ResourceType::Material => super::tracking::quantity(text)?,
            ResourceType::Cost => number::cost_within(text, digits, MAX_MONEY).0,
        };
        (0..=crate::model::max_budget(kind)).contains(&n).then_some(n)
    };
    let mut parts = text.split_whitespace();
    let slot = parts.next()?.parse().ok().filter(|n| *n < crate::model::BASELINE_SLOTS)?;
    let amount_of_all = amount(parts.next()?).filter(|n| *n > 0)?;
    let mut days = std::collections::BTreeMap::new();
    for part in parts.take(2 * crate::model::MAX_COST_DAYS) {
        let (when, n) = part.split_once('=')?;
        let (from, to) = when.split_once('/')?;
        for (day, n) in p.spread_evenly(amount(n)?, super::tracking::moment(from)?, super::tracking::moment(to)?) {
            let e = days.entry(day).or_insert(0i64);
            *e = e.saturating_add(n);
        }
    }
    let days = Some(days);
    // Days that aren't the whole of it say nothing.
    let days = days.filter(|d| d.len() <= crate::model::MAX_COST_DAYS && d.values().try_fold(0i64, |a, n| a.checked_add(*n)) == Some(amount_of_all));
    Some((slot, crate::model::BudgetBaseline { amount: amount_of_all, days: days.unwrap_or_default() }))
}

/// Something about a resource that the report mentions. The order is the report's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum ResNote {
    Name,
    UnknownType,
    MaxUnits,
    Money,
    Rounded,
    Accrue,
    Budget,
    CalendarMissing,
    NoWorkingWeekday,
    CalendarFull,
    Rates,
    Availability,
    Details,
    CustomFields,
}

impl ResNote {
    const ALL: [ResNote; 14] = [
        ResNote::Name,
        ResNote::UnknownType,
        ResNote::MaxUnits,
        ResNote::Money,
        ResNote::Rounded,
        ResNote::Accrue,
        ResNote::Budget,
        ResNote::CalendarMissing,
        ResNote::NoWorkingWeekday,
        ResNote::CalendarFull,
        ResNote::Rates,
        ResNote::Availability,
        ResNote::Details,
        ResNote::CustomFields,
    ];

    fn bit(self) -> u32 {
        1 << (self as u8)
    }

    /// Outcome, feature and why.
    fn line(self) -> (Outcome, &'static str, &'static str) {
        use Outcome::*;
        match self {
            ResNote::Name => (
                Converted,
                "Resource names",
                "empty, used twice (in any case) or holding [ ] or a comma, which separate names in the Resource Names column; made unique, with ( ) and ; instead",
            ),
            ResNote::UnknownType => {
                (Converted, "Resource type", "the type code isn't one of Project's (0 material, 1 work, 2 cost); a work resource")
            }
            ResNote::MaxUnits => (Converted, "Max Units", "unreadable or outside 0% to 10,000%; brought within it (100% if unreadable)"),
            ResNote::Money => {
                (Converted, "Rates and costs", "negative, unreadable or larger than ProjectCraft holds; 0 or the largest amount (ten billion) used")
            }
            ResNote::Rounded => {
                (Converted, "Amounts finer than the currency", "rounded half to even to the currency's smallest unit (the penny for pounds)")
            }
            ResNote::Accrue => (Converted, "Accrue At", "the code isn't one of Project's (1 start, 2 end, 3 prorated); Prorated used"),
            ResNote::Budget => {
                (Dropped, "Budget work and cost", "a budget is held only for a budget resource on the whole project, in ProjectCraft's range")
            }
            ResNote::CalendarMissing => {
                (Converted, "Resource calendar", "the calendar the resource names isn't in the file; the resource follows the project calendar")
            }
            ResNote::NoWorkingWeekday => {
                (Converted, "Resource working week", "the resource's calendar has no working weekday; it is scheduled on the project calendar")
            }
            ResNote::CalendarFull => (
                Dropped,
                "Resource calendar exceptions",
                "the file's resource calendars hold more exception days than ProjectCraft takes in one import; these resources' own exceptions are dropped",
            ),
            ResNote::Rates => (Dropped, "Cost rates", "rates from the same date as another in their table, or past the 25 a table holds"),
            ResNote::Availability => (Dropped, "Resource availability", "periods that overlap, can't be read or are past the 100 a resource holds"),
            ResNote::CustomFields => (Dropped, "Resource custom fields", crate::custom::DROPPED),
            ResNote::Details => (Dropped, "Resource details", "pronunciations, or text longer than ProjectCraft holds"),
        }
    }
}

/// Something about an assignment that the report mentions. The order is the report's; the eight
/// contours other than flat come first, by code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AsgNote {
    Contour,
    Units,
    Work,
    Cost,
    Rounded,
    CostTable,
    VariableMaterial,
    Overtime,
    Delay,
    Baseline,
    Timephased,
    CustomFields,
    Hyperlink,
}

impl AsgNote {
    const ALL: [AsgNote; 13] = [
        AsgNote::Contour,
        AsgNote::Units,
        AsgNote::Work,
        AsgNote::Cost,
        AsgNote::Rounded,
        AsgNote::CostTable,
        AsgNote::VariableMaterial,
        AsgNote::Overtime,
        AsgNote::Delay,
        AsgNote::Baseline,
        AsgNote::Timephased,
        AsgNote::CustomFields,
        AsgNote::Hyperlink,
    ];

    fn bit(self) -> u32 {
        let i = AsgNote::ALL.iter().position(|n| *n == self).unwrap_or(0);
        1 << i
    }

    /// Outcome, feature and why.
    fn line(self) -> (Outcome, String, &'static str) {
        use Outcome::*;
        let (outcome, feature, why) = match self {
            AsgNote::Contour => (
                Converted,
                "Work contour: Contoured",
                "work edited by hand, day by day, is spread evenly over the time it takes at its units; its work and cost are kept",
            ),
            AsgNote::Units => (
                Converted,
                "Assignment units",
                "unreadable, negative or past what ProjectCraft holds (10,000% of a work resource, a million of a material); brought within it",
            ),
            AsgNote::Work => (Converted, "Assignment work", "unreadable, negative or longer than ProjectCraft holds; brought within it"),
            AsgNote::Cost => (Converted, "Assignment cost", "negative, unreadable or larger than ProjectCraft holds; 0 or the largest amount used"),
            AsgNote::Rounded => {
                (Converted, "Amounts finer than the currency", "rounded half to even to the currency's smallest unit (the penny for pounds)")
            }
            AsgNote::CostTable => (Converted, "Cost rate table on assignments", "the table isn't one of A to E; costed with table A"),
            AsgNote::VariableMaterial => (
                Converted,
                "Variable material consumption",
                "a material used at a rate over the task's duration; read as a fixed quantity of the file's units",
            ),
            AsgNote::Overtime => (
                Converted,
                "Overtime work",
                "overtime that is unreadable or all of the work is brought within it; how much of it is done follows the task's % complete",
            ),
            AsgNote::Delay => (
                Converted,
                "Assignment delay",
                "a delay in elapsed time is as many working units; one that is unreadable or out of range is brought within it",
            ),
            AsgNote::Baseline => (
                Dropped,
                "Assignment baselines",
                "a baseline numbered outside 0 to 10 or repeated, an interim plan, one without a start and finish that can be read in order (dropped), timephased values (dropped), or an amount out of range (brought within it)",
            ),
            AsgNote::CustomFields => (
                Dropped,
                "Assignment custom fields",
                "enterprise fields, outline codes, and values that can't be read or don't fit (a longer text is cut, a finer number rounded)",
            ),
            AsgNote::Hyperlink => (Converted, "Assignment hyperlinks", "longer than ProjectCraft holds; cut to fit"),
            AsgNote::Timephased => (Dropped, "Assignment timephased data", "ProjectCraft works out each day's work, actual and remaining, itself"),
        };
        (outcome, feature.to_owned(), why)
    }
}

/// Joins the period the work done ends in with the rest of it, when they are two of one: parted where
/// its rate has them.
fn join_done(p: &Project, task: &crate::model::Task, res: &Resource, worked: &mut Vec<(Moment, Moment, i64)>, done: usize) {
    let Some(&[(from, stop, before), (resume, to, after)]) = done.checked_sub(1).and_then(|i| worked.get(i..i.checked_add(2)?)) else { return };
    let (length, work) = (p.minutes_for(task, res, from, to), before.saturating_add(after));
    let parted = crate::mspdi_check::done_part(length, before, work);
    if p.minutes_for(task, res, stop, resume) == 0 && p.minutes_for(task, res, from, stop) == parted {
        worked.splice(done - 1..done + 1, [(from, to, work)]);
    }
}

/// A resource calendar as it is imported: its own week, exceptions and work weeks, the base
/// calendar it is based on when that isn't the project calendar, and lines about it.
#[derive(Debug, Clone, Default)]
pub(super) struct BuiltCalendar {
    pub(super) calendar: ResourceCalendar,
    pub(super) base: Option<CalendarId>,
    pub(super) lines: Vec<ReportLine>,
}

/// Why an assignment was left out. The order is the report's.
const LEFT_OUT: [&str; 6] = [
    "to the project summary task, which ProjectCraft rolls up itself",
    "its task isn't in the file, or was a blank row",
    "its resource isn't in the file, or was left out",
    "the resource is already assigned to that task",
    "a task takes at most 1,000 resources",
    "a project holds at most 1,000,000 assignments",
];

/// A rate or a cost of a resource, `read` into minor units (0 when absent), noting a rounding or a clamp.
fn money(read: Option<(i64, Read)>, notes: &mut u32) -> i64 {
    let Some((v, read)) = read else { return 0 };
    match read {
        Read::Exact => {}
        Read::Rounded => *notes |= ResNote::Rounded.bit(),
        Read::OutOfRange => *notes |= ResNote::Money.bit(),
    }
    v
}

/// `amount × num ÷ den`, rounded to the nearest (a half away from zero), as the model rounds
/// work and duration; saturates.
fn ratio(amount: i64, num: i64, den: i64) -> i64 {
    if den <= 0 {
        return 0;
    }
    let n = i128::from(amount).saturating_mul(i128::from(num));
    let d = i128::from(den);
    let q = (n.saturating_mul(2).saturating_add(d)).div_euclid(d.saturating_mul(2));
    i64::try_from(q).unwrap_or(i64::MAX)
}

/// Unique names for the resources, cleaned as the model holds them, with whether each changed.
fn names(file: &[FileResource], ids: &[ResourceId]) -> Vec<(String, bool)> {
    let mut taken: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(file.len());
    for (r, id) in file.iter().zip(ids) {
        let swapped: String = r
            .name
            .chars()
            .map(|c| match c {
                '[' => '(',
                ']' => ')',
                ',' => ';',
                c => c,
            })
            .collect();
        let base = check_name(&swapped).unwrap_or_else(|_| format!("Resource {id}"));
        let mut name = base.clone();
        let mut n = 2u64;
        // Bounded: each resource before it can take at most one suffix.
        while taken.contains(&name.to_lowercase()) && n <= u64::try_from(file.len()).unwrap_or(u64::MAX).saturating_add(2) {
            let suffix = format!(" ({n})");
            let room = MAX_RESOURCE_TEXT.saturating_sub(suffix.chars().count());
            name = format!("{}{suffix}", base.chars().take(room).collect::<String>().trim_end());
            n += 1;
        }
        taken.insert(name.to_lowercase());
        let changed = name != r.name;
        out.push((name, changed));
    }
    out
}

/// Builds the project's resources and assignments from what was read, with their report lines.
/// `task_uids` is each task's Unique ID in the file and its start there, by row; `calendars` the resource calendars
/// the resources name, built; amounts are in the project's currency.
pub(super) fn apply(
    p: &mut Project,
    reader: Reader,
    task_uids: &[(Option<i64>, Option<Moment>)],
    calendars: &BTreeMap<i64, BuiltCalendar>,
    listed: &mut crate::lookup::Listed,
) -> (Vec<ReportLine>, Vec<AssignmentActuals>) {
    let mut lines = Vec::new();
    let Reader {
        resources: mut file,
        resource_overflow,
        blank,
        assignments,
        assignment_overflow,
        alone,
        own_costs,
        budgets,
        saved,
        budgeted,
        splits,
        shapes,
        ..
    } = reader;
    let outline = Outline::of(p);
    for (row, (uid, _)) in task_uids.iter().enumerate().filter(|(row, _)| !outline.is_summary(*row)) {
        if let Some((t, s)) = p.tasks.get_mut(row).zip(uid.as_ref().and_then(|u| splits.get(u))) {
            t.splits.clone_from(s);
        }
    }
    let digits = p.currency.digits;
    if blank > 0 {
        lines.push(line(Outcome::Dropped, "Blank resource rows", &plural(blank, "row"), "ProjectCraft has no blank rows"));
    }
    if resource_overflow > 0 {
        lines.push(line(
            Outcome::Dropped,
            "Resources",
            &plural(resource_overflow, "resource"),
            &format!("a project holds at most {} resources; the rest and their assignments are dropped", super::thousands(MAX_RESOURCES)),
        ));
    }
    if file.iter().all(|r| r.id.is_some()) {
        file.sort_by_key(|r| r.id);
    }
    // The file's Unique IDs when every one is usable: positive, unique, and leaving room to add.
    let room = u32::MAX - u32::try_from(MAX_RESOURCES).unwrap_or(u32::MAX / 2);
    let mut seen = HashSet::new();
    let keep_uids = file.iter().all(|r| r.uid.and_then(|u| u32::try_from(u).ok()).is_some_and(|u| u >= 1 && u < room && seen.insert(u)));
    if !keep_uids && !file.is_empty() {
        lines.push(line(
            Outcome::Converted,
            "Resource Unique IDs",
            "Resources",
            "missing, repeated or out of range in the file; the resources are numbered from 1",
        ));
    }
    let ids: Vec<ResourceId> = file
        .iter()
        .enumerate()
        .map(|(row, r)| match (keep_uids, r.uid.and_then(|u| u32::try_from(u).ok())) {
            (true, Some(u)) => ResourceId(u),
            _ => ResourceId(u32::try_from(row).unwrap_or(u32::MAX - 1).saturating_add(1)),
        })
        .collect();
    // File UID to resource, the first of any repeated.
    let mut by_uid: HashMap<i64, usize> = HashMap::new();
    for (i, r) in file.iter().enumerate() {
        if let Some(u) = r.uid {
            by_uid.entry(u).or_insert(i);
        }
    }
    let named = names(&file, &ids);
    let mut notes = vec![0u32; file.len()];
    let mut exception_days = 0usize;
    let mut out = Vec::with_capacity(file.len());
    for (i, (r, id)) in file.iter().zip(&ids).enumerate() {
        let mut n = 0u32;
        let kind = match r.kind.as_deref().map(int) {
            _ if r.cost => ResourceType::Cost,
            None | Some(Some(1)) => ResourceType::Work,
            Some(Some(0)) => ResourceType::Material,
            Some(Some(2)) => ResourceType::Cost,
            Some(_) => {
                n |= ResNote::UnknownType.bit();
                ResourceType::Work
            }
        };
        let (name, renamed) = named.get(i).cloned().unwrap_or_else(|| (format!("Resource {id}"), true));
        if renamed {
            n |= ResNote::Name.bit();
        }
        let mut res = Resource::new(*id, name, kind);
        // Empty initials in the file stay empty, as the resource had them.
        if let Some(initials) = r.initials.as_deref() {
            res.initials = clean(initials);
        }
        res.group = clean(&r.group);
        res.material_label = clean(&r.material_label);
        if let Some(text) = r.max_units.as_deref() {
            let (u, read) = number::within(text, 4, i64::from(MAX_UNITS), i64::from(FULL_TIME));
            if read == Read::OutOfRange {
                n |= ResNote::MaxUnits.bit();
            }
            res.max_units = u32::try_from(u).unwrap_or(FULL_TIME);
        }
        // The resource's own fields are its current rates; table A's first rate stands in for any
        // the file leaves out.
        let table_a = r.rates.iter().find(|x| x.table.unwrap_or(0) == 0);
        let standard = r.standard_rate.as_deref().or_else(|| table_a.and_then(|a| a.standard.as_deref()));
        let overtime = r.overtime_rate.as_deref().or_else(|| table_a.and_then(|a| a.overtime.as_deref()));
        let per_use = r.cost_per_use.as_deref().or_else(|| table_a.and_then(|a| a.per_use.as_deref()));
        let rate = |t: &str| number::within(t, digits, MAX_MONEY, 0);
        res.standard_rate = money(standard.map(rate), &mut n);
        res.overtime_rate = money(overtime.map(rate), &mut n);
        res.cost_per_use = money(per_use.map(|t| number::cost_within(t, digits, MAX_MONEY)), &mut n);
        res.accrue_at = match r.accrue_at.as_deref().map(int) {
            None | Some(Some(3)) => AccrueAt::Prorated,
            Some(Some(1)) => AccrueAt::Start,
            Some(Some(2)) => AccrueAt::End,
            Some(_) => {
                n |= ResNote::Accrue.bit();
                AccrueAt::Prorated
            }
        };
        rate_tables(&mut res, &r.rates, digits, &mut n);
        if res.kind == ResourceType::Work && !available(&mut res, &r.availability) {
            n |= ResNote::Availability.bit();
        }
        res.details = r.details.clone();
        // Project writes 0 for a material or a cost, which leveling never moves.
        res.details.no_leveling &= kind == ResourceType::Work;
        if res.details.fit() || r.phonetics {
            n |= ResNote::Details.bit();
        }
        let table = crate::model::FieldTable::Resource;
        let kept = r.custom.iter().fold(!r.custom_over, |all, v| listed.keep(p, table, v, &mut res.details.custom) && all);
        if !kept {
            n |= ResNote::CustomFields.bit();
        }
        let [work, spend] = r.uid.and_then(|u| budgets.get(&u)).cloned().unwrap_or_default();
        let amount = match kind {
            ResourceType::Work => work.as_deref().and_then(duration_minutes),
            ResourceType::Material => work.as_deref().and_then(super::tracking::quantity),
            ResourceType::Cost => spend.as_deref().map(|t| number::cost_within(t, digits, MAX_MONEY).0),
        };
        let held = amount.filter(|n| res.details.budget && (0..=crate::model::max_budget(kind)).contains(n));
        res.details.budget_amount = held.unwrap_or(0);
        for text in r.uid.and_then(|u| saved.get(&u)).into_iter().flatten().filter(|_| res.details.budget) {
            match saved_budget(p, kind, digits, text) {
                Some((slot, b)) => drop(res.details.budget_baselines.insert(slot, b)),
                None => n |= ResNote::Budget.bit(),
            }
        }
        if (work.is_some() || spend.is_some()) && held.is_none() || r.uid.is_some_and(|u| budgeted.contains(&u)) {
            n |= ResNote::Budget.bit();
        }
        if kind == ResourceType::Work
            && let Some(uid) = r.calendar.filter(|c| *c >= 0)
        {
            match calendars.get(&uid) {
                None => n |= ResNote::CalendarMissing.bit(),
                Some(built) => {
                    let mut cal = built.calendar.clone();
                    if exception_days.saturating_add(cal.exceptions.len()) > MAX_RESOURCE_EXCEPTION_DAYS {
                        cal = ResourceCalendar::new(cal.week, BTreeMap::new());
                        n |= ResNote::CalendarFull.bit();
                    }
                    exception_days = exception_days.saturating_add(cal.exceptions.len());
                    res.base = built.base;
                    let base = built.base.and_then(|b| p.base_calendar(b).ok()).unwrap_or(&p.calendar);
                    if !cal.works_a_weekday(base) {
                        n |= ResNote::NoWorkingWeekday.bit();
                    }
                    for l in &built.lines {
                        lines.push(line(l.outcome, &l.feature, &format!("{}: {}", res.name, l.place), &l.why));
                    }
                    res.calendar = cal;
                }
            }
        }
        if let Some(slot) = notes.get_mut(i) {
            *slot = n;
        }
        out.push(res);
    }
    let resource_names: Vec<String> = out.iter().map(|r| r.name.clone()).collect();
    for note in ResNote::ALL {
        let rows: Vec<String> =
            notes.iter().enumerate().filter(|(_, b)| *b & note.bit() != 0).filter_map(|(i, _)| resource_names.get(i).cloned()).collect();
        if rows.is_empty() {
            continue;
        }
        let (outcome, feature, why) = note.line();
        let total = rows.len();
        lines.push(line(outcome, feature, &named_list(rows, total, "more resource"), why));
    }
    p.next_resource_id = ids.iter().map(|r| r.0).max().unwrap_or(0).saturating_add(1);
    p.resources = out;
    let (assign_lines, actuals) = assign(p, assignments, &shapes, alone, assignment_overflow, task_uids, &by_uid, &ids);
    lines.extend(assign_lines);
    // Kept once the task's own cost is seen to be these ([`super::tracking::typed_costs`]).
    let row_of: HashMap<i64, usize> = task_uids.iter().enumerate().filter_map(|(row, (uid, _))| Some(((*uid)?, row))).collect();
    let crewed: HashSet<TaskId> = p.assignments.iter().map(|a| a.task).collect();
    for (uid, days) in own_costs {
        let task = row_of.get(&uid).and_then(|row| p.tasks.get_mut(*row));
        if let Some(t) = task.filter(|t| !crewed.contains(&t.id)) {
            t.details.actual_fixed_days = super::tracking::cost_days(&days, digits).unwrap_or_default();
        }
    }
    if let Err(e) = p.check_resources() {
        // Only a bug could get here: everything above is within the model's checks.
        p.resources.clear();
        p.assignments.clear();
        lines.push(line(Outcome::Dropped, "Resources", "All resources", &format!("they couldn't be imported: {e}")));
    }
    (lines, actuals)
}

/// Sets when `res` is available; whether every period was kept. A single one with no beginning and no
/// end is its Max Units, which Project writes for every resource.
fn available(res: &mut Resource, file: &[[Option<String>; 3]]) -> bool {
    // The first and last dates Project has stand for none.
    let first = crate::model::Date::from_ymd(1984, 1, 1);
    let last = crate::model::Date::from_ymd(2049, 12, 31);
    let mut ok = file.len() <= MAX_AVAILABILITY;
    let mut out: Vec<Available> = Vec::new();
    for [from, to, units] in file {
        let day = |t: &Option<String>| t.as_deref().and_then(super::tracking::moment);
        let from = day(from).map(|m| m.date).filter(|d| Some(*d) > first);
        // Up to midnight at the start of a day is through the day before.
        let to = day(to).and_then(|m| if m.minute == 0 { m.date.add_days(-1) } else { Some(m.date) }).filter(|d| Some(*d) < last);
        let (units, read) = number::within(units.as_deref().unwrap_or("1"), 4, i64::from(MAX_UNITS), i64::from(FULL_TIME));
        ok &= read != Read::OutOfRange;
        out.push(Available { from, to, units: u32::try_from(units).unwrap_or(FULL_TIME) });
    }
    out.sort_by_key(|a| a.from);
    let mut kept: Vec<Available> = Vec::new();
    for a in out.into_iter().take(MAX_AVAILABILITY) {
        let after = kept.last().is_none_or(|k| k.to.zip(a.from).is_some_and(|(t, f)| t < f));
        if after && a.from.zip(a.to).is_none_or(|(f, t)| f <= t) {
            kept.push(a);
        } else {
            ok = false;
        }
    }
    if let [Available { from: None, to: None, units }] = kept.as_slice() {
        res.max_units = *units;
    } else if !kept.is_empty() {
        res.availability = kept;
        res.max_units = FULL_TIME;
    }
    ok
}

/// Sets `res`'s cost rate tables from the file's rates. A table's earliest rate is in force from the
/// beginning; table A's is the resource's own, which the file has as whichever is in force today.
fn rate_tables(res: &mut Resource, file: &[FileRate], digits: u32, n: &mut u32) {
    if res.kind == ResourceType::Cost {
        return;
    }
    for table in 0u8..5 {
        let mut rows: Vec<RateRow> = Vec::new();
        for f in file.iter().filter(|f| f.table.unwrap_or(0) == i64::from(table)) {
            let rate = |t: &str| number::within(t, digits, MAX_MONEY, 0);
            let overtime = f.overtime.as_deref().filter(|_| res.kind == ResourceType::Work);
            rows.push(RateRow {
                table,
                from: f.from,
                standard_rate: money(f.standard.as_deref().map(rate), n),
                overtime_rate: money(overtime.map(rate), n),
                cost_per_use: money(f.per_use.as_deref().map(|t| number::cost_within(t, digits, MAX_MONEY)), n),
            });
        }
        if rows.len() < 2 && table == 0 {
            continue;
        }
        rows.sort_by_key(|r| r.from);
        let had = rows.len();
        rows.dedup_by_key(|r| r.from);
        rows.truncate(MAX_TABLE_RATES);
        if rows.len() < had {
            *n |= ResNote::Rates.bit();
        }
        if let Some(first) = rows.first_mut() {
            first.from = None;
            if res.set_rate_table(table, &rows).is_err() {
                *n |= ResNote::Rates.bit();
            }
        }
    }
}

/// The file's assignments as the project's, with the lines about them.
fn assign(
    p: &mut Project,
    file: Vec<FileAssignment>,
    shapes: &Shapes,
    alone: Vec<(i64, Vec<(Moment, Moment)>)>,
    overflow: usize,
    task_uids: &[(Option<i64>, Option<Moment>)],
    by_uid: &HashMap<i64, usize>,
    ids: &[ResourceId],
) -> (Vec<ReportLine>, Vec<AssignmentActuals>) {
    let mut lines = Vec::new();
    let mut actuals = Vec::new();
    let mut task_row: HashMap<i64, usize> = HashMap::new();
    for (row, (uid, _)) in task_uids.iter().enumerate() {
        if let Some(u) = uid {
            task_row.entry(*u).or_insert(row);
        }
    }
    let outline = Outline::of(p);
    let mut left_out = [0usize; LEFT_OUT.len()];
    left_out[5] = overflow;
    let mut pairs: HashSet<(TaskId, ResourceId)> = HashSet::new();
    let mut per_task: HashMap<TaskId, usize> = HashMap::new();
    let mut made: Vec<Assignment> = Vec::new();
    let mut notes: Vec<u32> = Vec::new();
    let mut labels: Vec<(usize, usize)> = Vec::new();
    // By row: the longest assignment's splits.
    let mut splits: HashMap<usize, (i64, Vec<Split>)> = HashMap::new();
    for (uid, mut periods) in alone {
        if let Some((row, t)) = task_row.get(&uid).and_then(|&row| Some((row, p.tasks.get(row)?))) {
            let own = p.splits_between(t.id, None, 0, &mut periods);
            if !own.is_empty() {
                splits.entry(row).or_insert((0, own));
            }
        }
    }
    for mut a in file {
        let Some(row) = a.task.and_then(|t| task_row.get(&t).copied()) else {
            let i = if a.task == Some(0) { 0 } else { 1 };
            let res = a.resource.and_then(|r| by_uid.get(&r)).and_then(|i| p.resources.get(*i));
            if i == 1 || !res.is_some_and(|r| r.details.budget) {
                left_out[i] += 1;
            }
            continue;
        };
        let Some(res_index) = a.resource.and_then(|r| by_uid.get(&r).copied()) else {
            left_out[2] += 1;
            continue;
        };
        let (Some(task), Some(&rid), Some(res)) = (p.tasks.get(row), ids.get(res_index), p.resources.get(res_index)) else {
            left_out[2] += 1;
            continue;
        };
        if !pairs.insert((task.id, rid)) {
            left_out[3] += 1;
            continue;
        }
        let count = per_task.entry(task.id).or_insert(0);
        if *count >= MAX_TASK_ASSIGNMENTS {
            left_out[4] += 1;
            continue;
        }
        *count += 1;
        let mut n = 0u32;
        let mut note = |x: AsgNote| n |= x.bit();
        // A cost has none, though Project writes a delay of 1 on it.
        let waits = res.kind == ResourceType::Work;
        let mut wait = |text: &Option<String>, format: Option<i64>| {
            let Some(text) = text.as_deref().filter(|_| waits) else { return 0 };
            let (delay, exact) = super::leveling_delay(text, format, &p.options);
            let kept = delay.min(MAX_MINUTES / 4);
            if !exact || kept != delay {
                note(AsgNote::Delay);
            }
            kept
        };
        let (delay, leveling_delay) = (wait(&a.delay, None), wait(&a.leveling_delay, a.leveling_delay_format));
        let offset = delay.saturating_add(leveling_delay);
        // Its own length: what is left of the task's after its delay.
        let whole = task.duration.clamp(0, MAX_MINUTES);
        let duration = if offset < whole { whole - offset } else { whole };
        let contour = crate::model::Contour::from_code(a.contour.unwrap_or(0)).filter(|_| res.kind == ResourceType::Work).unwrap_or_default();
        let (full, average) = (i64::from(FULL_TIME) * 100, contour.average());
        let mut overtime = 0i64;
        let (units, work, length) = match res.kind {
            ResourceType::Work => {
                let units = match a.units.as_deref() {
                    None => match p.default_units_of(res) {
                        Units::Work(u) => u,
                        _ => FULL_TIME,
                    },
                    Some(text) => {
                        let (u, read) = number::within(text, 4, i64::from(MAX_UNITS), i64::from(FULL_TIME));
                        if read == Read::OutOfRange {
                            note(AsgNote::Units);
                        }
                        u32::try_from(u).unwrap_or(FULL_TIME)
                    }
                };
                let from_duration = ratio(duration, i64::from(units) * average, full).clamp(0, MAX_WORK);
                let work = match a.work {
                    None => from_duration,
                    Some(None) => {
                        note(AsgNote::Work);
                        from_duration
                    }
                    Some(Some(m)) if !(0..=MAX_WORK).contains(&m) => {
                        note(AsgNote::Work);
                        m.clamp(0, MAX_WORK)
                    }
                    Some(Some(m)) => m,
                };
                // The file's work has the overtime in it; what is left is what the units and time make.
                overtime = a.overtime.min(work.saturating_sub(1)).max(0);
                // Its share of the work done is what is worked out here too.
                let done = a.actual_work.as_deref().and_then(duration_minutes).unwrap_or(0);
                let share = |m: i64| (i128::from(m) * i128::from(work) - i128::from(overtime) * i128::from(done)).abs() <= i128::from(work);
                if overtime != a.overtime || a.overtime_done.is_some_and(|m| !share(m)) {
                    note(AsgNote::Overtime);
                }
                let work = work.saturating_sub(overtime);
                // Work is whole minutes, so work ÷ units can miss the duration it came from by a
                // minute (53 minutes at 50% is 27 minutes' work, and 27 at 50% is 54; an
                // effort-driven task's work is shared out rounded): work within a minute of what
                // the task's duration gives at these units keeps that duration. So does what the
                // units' own rounding, to a hundredth of a percent, makes of a long task.
                let near = (i128::from(work) * i128::from(full) - i128::from(duration) * i128::from(units) * i128::from(average)).abs()
                    <= i128::from((i64::from(units) * average).max(full)) + i128::from(duration) * i128::from(average) / 2;
                let length = if outline.is_summary(row) || units == 0 {
                    whole.saturating_sub(offset).max(0)
                } else if near {
                    duration
                } else {
                    let l = ratio(work, full, i64::from(units) * average);
                    if l > MAX_MINUTES {
                        note(AsgNote::Work);
                    }
                    l.clamp(0, MAX_MINUTES)
                };
                // The minute the work's rounding leaves open is told by when it starts and finishes.
                let open = u64::from(FULL_TIME / units.max(1)).max(1);
                let length = match (a.start, a.finish) {
                    (Some(from), Some(to)) if units > 0 && units != FULL_TIME && from < to && length > 0 => {
                        Some(p.minutes_for(task, res, from, to)).filter(|m| *m > 0 && m.abs_diff(length) <= open).unwrap_or(length)
                    }
                    _ => length,
                };
                // The work that fits in that length at these units, when it was cut.
                let work = if length == MAX_MINUTES && units > 0 { work.min(ratio(length, i64::from(units) * average, full)) } else { work };
                (Units::Work(units), work.saturating_add(overtime), length)
            }
            ResourceType::Material => {
                let q = match a.units.as_deref() {
                    None => 100,
                    Some(text) => {
                        let (q, read) = number::within(text, 2, MAX_QUANTITY, 100);
                        match read {
                            Read::OutOfRange => note(AsgNote::Units),
                            Read::Rounded | Read::Exact => {}
                        }
                        q
                    }
                };
                if a.fixed_material == Some(false) {
                    note(AsgNote::VariableMaterial);
                }
                (Units::Fixed(q), 0, 0)
            }
            ResourceType::Cost => {
                let c = match a.cost.as_deref() {
                    None => 0,
                    Some(text) => {
                        let (c, read) = number::cost_within(text, p.currency.digits, MAX_MONEY);
                        match read {
                            Read::OutOfRange => note(AsgNote::Cost),
                            Read::Rounded => note(AsgNote::Rounded),
                            Read::Exact => {}
                        }
                        c
                    }
                };
                (Units::Cost(c), 0, 0)
            }
        };
        // What is left is told without its overtime, of which each stretch has an even share.
        let overtime_done = a.overtime_done.unwrap_or(0).clamp(0, overtime);
        let overtime_left = overtime - overtime_done;
        let all = a.worked.iter().fold(0i64, |n, x| n.saturating_add(x.2));
        if overtime_left > 0 && a.done == a.done_count && all.checked_add(overtime_left) == Some(work) {
            let left = a.worked.get_mut(a.done..).unwrap_or_default();
            let minutes: Vec<i64> = left.iter().map(|x| p.minutes_for(task, res, x.0, x.1)).collect();
            for (x, more) in left.iter_mut().zip(crate::mspdi_export::shared_out(&minutes, overtime_left)) {
                x.2 = x.2.saturating_add(more);
            }
        }
        // Its overtime done is the same share of each stretch done, or isn't told by when.
        let past: Vec<i64> = a.worked.iter().take(a.done).map(|x| x.2).collect();
        let shares = crate::mspdi_export::shared_out(&past, overtime_done);
        let due = a.worked.iter().zip(shares).filter(|x| x.1 > 0).map(|(x, more)| (x.0, x.1, more));
        let beside = !a.odd_told && (a.overtime_told.is_empty() || due.eq(a.overtime_told.iter().copied()));
        // Typed day by day: its gaps are its own, till all the task's are in.
        let shape = match units {
            Units::Work(u) if a.contour == Some(8) && u > 0 => {
                let read = a.task.zip(a.resource).and_then(|key| shapes.get(&key));
                join_done(p, task, res, &mut a.worked, a.done);
                read.and_then(|parts| crate::model::Shape::new(parts.clone(), u)).or_else(|| p.shape_of(task.id, rid, u, &mut a.worked))
            }
            _ => None,
        };
        if res.kind == ResourceType::Work && a.contour == Some(8) && shape.is_none() {
            note(AsgNote::Contour);
        }
        let length = shape.as_ref().map_or(length, crate::model::Shape::minutes);
        if shape.is_some() {
            a.periods.clear();
            // Overtime done otherwise isn't in its shape.
            a.timephased = !beside;
        }
        // Told by day, but as its length and work are: nothing of it is lost.
        let minutes = |x: &(Moment, Moment, i64)| p.minutes_for(task, res, x.0, x.1);
        let at = |all: i64, x: &(Moment, Moment, i64)| {
            (i128::from(x.2) * i128::from(length) - i128::from(all) * i128::from(minutes(x))).abs() <= i128::from(length)
        };
        if beside && overtime > 0 && length > 0 && a.worked.iter().map(minutes).sum::<i64>() == length && a.worked.iter().all(|x| at(work, x)) {
            a.timephased = false;
        }
        let rate_table = a.table.unwrap_or(0);
        if !(0..=4).contains(&rate_table) {
            note(AsgNote::CostTable);
        }
        let rate_table = u8::try_from(rate_table).ok().filter(|t| *t < 5).unwrap_or(0);
        // As it is scheduled: on the calendar of its longest working assignment, else its own.
        let drives = matches!(units, Units::Work(_)) && work > 0 && length > 0;
        let told = !a.periods.is_empty();
        // Counted from when it starts, unless they are the task's own ([`crate::mspdi_export`]'s, for a
        // break that has no place in them).
        let theirs = task_uids.get(row).and_then(|x| x.1);
        let late = a.start != theirs && a.start.zip(a.periods.iter().map(|x| x.0).min()).is_none_or(|(start, first)| first == start);
        let own = p.splits_between(task.id, drives.then_some(rid), if late { offset } else { 0 }, &mut a.periods);
        let rank = if drives { length.saturating_add(offset) } else { 0 };
        // One worked without a break has a say too: a material's periods don't follow the calendar.
        if ((drives && told) || !own.is_empty()) && splits.get(&row).is_none_or(|(l, _)| rank > *l) {
            splits.insert(row, (rank, own));
        }
        let mut custom = crate::model::FieldValues::new();
        let mut fields_kept = !a.custom_over;
        for v in &a.custom {
            // By the assignment's own number, or by the task's.
            let theirs = |id| crate::custom::field_of(id).filter(|(t, _)| *t == crate::model::FieldTable::Task).map(|(_, f)| f);
            let field = v.id.and_then(|id| crate::custom::assignment_field(id).or_else(|| theirs(id)));
            let Some(field) = field.filter(|f| f.kind() != crate::model::FieldKind::OutlineCode) else {
                fields_kept = false;
                continue;
            };
            // Worked out again, not read.
            if v.value.is_empty() || p.formula(field).is_some() {
                continue;
            }
            let (value, whole) = v.value_of(p, field);
            fields_kept &= whole;
            custom.extend(value.filter(|v| v.check(field).is_ok()).map(|v| (field, v)));
        }
        let (baselines, noted) = super::tracking::assignment_baselines(&a.baselines, res.kind, p.currency.digits);
        for (flag, x) in [
            (a.odd_overtime, AsgNote::Overtime),
            (!fields_kept, AsgNote::CustomFields),
            (noted, AsgNote::Baseline),
            (a.timephased, AsgNote::Timephased),
            (a.hyperlink.fit(), AsgNote::Hyperlink),
        ] {
            if flag {
                note(x);
            }
        }
        if a.actual_work.is_some() || a.actual_cost.is_some() {
            actuals.push(AssignmentActuals {
                task: task.id,
                resource: rid,
                kind: res.kind,
                work: a.actual_work,
                cost: a.actual_cost,
                cost_days: a.cost_days,
            });
        }
        made.push(Assignment {
            task: task.id,
            resource: rid,
            units,
            work,
            duration: length,
            baselines,
            rate_table,
            contour,
            shape,
            delay,
            leveling_delay,
            overtime,
            hyperlink: a.hyperlink,
            notes: crate::model::clean_notes(&a.notes).chars().take(crate::model::MAX_NOTES).collect(),
            actual_cost: None,
            actual_work: None,
            custom,
            actual_cost_days: Default::default(),
        });
        notes.push(n);
        labels.push((res_index, row));
    }
    // The breaks are what ProjectCraft keeps of a split task's, so nothing is said to be dropped.
    for (n, (_, row)) in notes.iter_mut().zip(&labels) {
        if splits.get(row).is_some_and(|(_, s)| !s.is_empty()) || p.tasks.get(*row).is_some_and(|t| !t.splits.is_empty()) {
            *n &= !AsgNote::Timephased.bit();
        }
    }
    for (i, why) in LEFT_OUT.iter().enumerate() {
        let count = left_out.get(i).copied().unwrap_or(0);
        if count > 0 {
            lines.push(line(Outcome::Dropped, "Assignments", &plural(count, "assignment"), why));
        }
    }
    let label = |(res, row): (usize, usize)| {
        let who = p.resources.get(res).map_or("?", |r| r.name.as_str());
        let task = p.tasks.get(row).map_or_else(String::new, |t| format!("ID {} {}", row + 1, t.name.chars().take(40).collect::<String>()));
        format!("{who} on {task}")
    };
    for note in AsgNote::ALL {
        let with: Vec<usize> = notes.iter().enumerate().filter(|(_, b)| *b & note.bit() != 0).map(|(i, _)| i).collect();
        if with.is_empty() {
            continue;
        }
        let shown: Vec<String> = with.iter().take(super::NAMED_IN_LINE).filter_map(|i| labels.get(*i).copied()).map(label).collect();
        let (outcome, feature, why) = note.line();
        lines.push(line(outcome, &feature, &named_list(shown, with.len(), "more assignment"), why));
    }
    // A task's duration is its longest work assignment's, as every edit keeps it.
    let before: Vec<i64> = p.tasks.iter().map(|t| t.duration).collect();
    p.assignments = made;
    for (row, (_, s)) in splits {
        if let Some(t) = p.tasks.get_mut(row).filter(|_| !outline.is_summary(row)) {
            // Beside those read elsewhere: a break in the work done, and those in what is left.
            t.splits.extend(s);
            t.splits.sort_by_key(|s| s.after);
            t.splits.dedup_by_key(|s| s.after);
        }
    }
    // Of a `.mpp`, whose durations leave their days off out.
    let begun = actuals
        .iter()
        .filter(|a| !shapes.is_empty() && a.work.as_deref().and_then(duration_minutes).is_some_and(|w| w > 0))
        .map(|a| a.task)
        .collect();
    let evened = crate::breaks::settle(p, &before, &begun);
    if evened > 0 {
        let (_, feature, why) = AsgNote::Contour.line();
        lines.push(line(Outcome::Converted, &feature, &plural(evened, "assignment"), why));
    }
    p.fill_assignment_work();
    p.normalize_splits();
    let changed: Vec<usize> = p.tasks.iter().zip(&before).enumerate().filter(|(_, (t, b))| t.duration != **b).map(|(i, _)| i).collect();
    if !changed.is_empty() {
        lines.push(line(
            Outcome::Converted,
            "Duration from assignments",
            &super::rows_named(&p.tasks, &changed),
            "ProjectCraft holds a task's duration as its longest assignment's (work ÷ units, worked on the resource's calendar); worked out from the file's work and units",
        ));
    }
    (lines, actuals)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Project's day-by-day work of a split task, invented: worked Monday and Thursday. The
    /// baseline's work on the days between is not work now.
    #[test]
    fn a_gap_in_the_work_is_a_split() {
        let period = |kind: u8, day: u8, value: &str| {
            format!(
                "<TimephasedData><Type>{kind}</Type><UID>1</UID><Start>2026-01-{day:02}T08:00:00</Start><Finish>2026-01-{:02}T08:00:00</Finish><Unit>2</Unit><Value>{value}</Value></TimephasedData>",
                day + 1
            )
        };
        let xml = |resource: &str, data: String| {
            format!(
                "<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-01-05T08:00:00</StartDate>\
                 <Tasks><Task><UID>1</UID><ID>1</ID><Name>Wire</Name><Duration>PT16H0M0S</Duration></Task></Tasks>\
                 <Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>{resource}</ResourceUID>{data}</Assignment></Assignments></Project>"
            )
        };
        let worked = [period(2, 5, "PT8H0M0S"), period(1, 6, "PT0H0M0S"), period(1, 8, "PT8H0M0S"), period(4, 6, "PT8H0M0S")].concat();
        let p = crate::import(crate::Format::Mspdi, xml("-65535", worked).as_bytes()).unwrap().project;
        assert_eq!(p.tasks[0].splits, [Split::new(480, 960)]);
        // Ann works all day and Tuesday; the glue's periods, of whole days, say nothing about it.
        let glued = |glue: &str| {
            format!(
                "<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-01-05T08:00:00</StartDate>\
                 <Tasks><Task><UID>1</UID><ID>1</ID><Name>Wire</Name><Duration>PT16H0M0S</Duration></Task></Tasks>\
                 <Resources><Resource><UID>1</UID><ID>1</ID><Name>Ann</Name><Type>1</Type></Resource>\
                 <Resource><UID>2</UID><ID>2</ID><Name>Glue</Name><Type>0</Type></Resource></Resources>\
                 <Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>2</ResourceUID><Units>1</Units>{glue}</Assignment>\
                 <Assignment><UID>2</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>1</Units><Work>PT16H0M0S</Work>{}</Assignment></Assignments></Project>",
                [period(1, 5, "PT8H0M0S"), period(1, 6, "PT8H0M0S")].concat()
            )
        };
        let gap = [period(1, 5, "PT1H0M0S"), period(1, 8, "PT1H0M0S")].concat();
        assert!(crate::import(crate::Format::Mspdi, glued(&gap).as_bytes()).unwrap().project.tasks[0].splits.is_empty());
        // Junk periods are no splits.
        let junk = "<TimephasedData><Type>1</Type><Start>x</Start><Finish/><Value>PT8H</Value></TimephasedData>".repeat(3);
        assert!(crate::import(crate::Format::Mspdi, xml("-65535", junk).as_bytes()).unwrap().project.tasks[0].splits.is_empty());
    }

    #[test]
    fn every_note_has_its_own_bit_and_line() {
        let bits: Vec<u32> = ResNote::ALL.iter().map(|n| n.bit()).collect();
        assert!(bits.iter().enumerate().all(|(i, b)| *b == 1 << i));
        let bits: Vec<u32> = AsgNote::ALL.iter().map(|n| n.bit()).collect();
        assert!(bits.iter().enumerate().all(|(i, b)| *b == 1 << i));
        assert!(AsgNote::ALL.iter().all(|n| !n.line().2.is_empty()));
    }

    #[test]
    fn work_and_duration_round_as_the_model_does() {
        assert_eq!(ratio(450, 10_000, 3_333), 1350);
        assert_eq!(ratio(1, 1, 2), 1, "a half away from zero");
        assert_eq!(ratio(i64::MAX, i64::MAX, 1), i64::MAX);
        assert_eq!(ratio(5, 1, 0), 0);
    }
}
