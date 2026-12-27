//! What a report's charts and tables show, worked out from the plan: its fields by name, each
//! value as shown and to compare or draw, filtered, sorted and grouped as the object says, and
//! figures over time. The text is the sheets' own, so a report says what they do.
//!
//! A group's figure adds up its rows'. One that can't be added up (a %, an index, a date) has none,
//! and a chart of groups leaves such a field out and says so.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::csv_export::Cells;
use crate::model::{
    Column, Compare, CustomField, Date, DateFormat, DurationUnit, EarnedColumn, EarnedValue, FieldTable, FieldValue, Figure, Project, ReportBy,
    ReportData, ReportKey, ReportPeriod, ReportTest, Resource, ResourceFigure, ResourceTotals, ResourceType, RowField, Schedule, ShownFields, TaskId,
    Usage, duration_text, parse_duration, parse_work, percent_of, units_text,
};
use crate::print::Unit as Period;
use crate::table::{SheetColumn, TrackingColumn};

/// Most bars, points or slices of a chart.
pub const MAX_POINTS: usize = 1_000;
/// Most rows of a table.
pub const MAX_ROWS: usize = 10_000;
/// Most periods of a chart whose period was chosen; one left to fit has [`FIT`].
const MAX_PERIODS: usize = 400;
const FIT: usize = 24;

/// What a number counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Measure {
    /// Whole ones.
    Count,
    Percent,
    /// Working minutes, as durations are shown.
    Duration,
    /// Working minutes, as work is shown.
    Work,
    /// Minor units.
    Money,
    /// Hundredths.
    Index,
    /// Ten-thousandths.
    Number,
    /// Hundredths of a percent.
    Units,
    /// Days since 1 January 1970.
    Date,
}

impl Measure {
    /// Whether several come to one.
    pub fn adds_up(self) -> bool {
        matches!(self, Measure::Count | Measure::Duration | Measure::Work | Measure::Money | Measure::Number)
    }

    /// What a step up the side of a chart is whole ones of.
    pub fn whole(self, p: &Project) -> i64 {
        match self {
            Measure::Count | Measure::Percent | Measure::Date => 1,
            Measure::Duration => p.options.day().max(1),
            Measure::Work => 60,
            Measure::Money => 10i64.saturating_pow(p.currency.digits),
            Measure::Index => 10,
            Measure::Number => 10_000,
            Measure::Units => 100,
        }
    }

    pub fn text(self, n: i64, p: &Project, dates: DateFormat) -> String {
        match self {
            Measure::Count => n.to_string(),
            Measure::Percent => format!("{n}%"),
            Measure::Duration => duration_text(n, DurationUnit::Days, &p.options),
            Measure::Work => duration_text(n, p.options.work_unit, &p.options),
            Measure::Money => p.currency.format(n),
            Measure::Index => decimal(n, 2),
            Measure::Number => p.field_text(&FieldValue::Number(n)),
            Measure::Units => u32::try_from(n).map(units_text).unwrap_or_default(),
            Measure::Date => Date::EPOCH.add_days(n).map(|d| dates.text(d)).unwrap_or_default(),
        }
    }
}

fn decimal(n: i64, digits: u32) -> String {
    let unit = 10u64.saturating_pow(digits).max(1);
    let (whole, part) = (n.unsigned_abs() / unit, n.unsigned_abs() % unit);
    format!("{}{whole}.{part:0width$}", if n < 0 { "-" } else { "" }, width = usize::try_from(digits).unwrap_or(0))
}

fn days(d: Date) -> i64 {
    d.days_since(Date::EPOCH)
}

/// A field of a task, a resource or the whole plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Id,
    /// A task's or a resource's name.
    Name,
    Level,
    Sheet(SheetColumn),
    /// One only a filter has: Critical, Summary, Active, Estimated.
    Row(RowField),
    Resource(ResourceField),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResourceField {
    Type,
    Initials,
    Group,
    MaterialLabel,
    MaxUnits,
    StandardRate,
    OvertimeRate,
    CostPerUse,
    /// The most units it works at once.
    Peak,
    Overallocated,
    Figure(ResourceFigure),
    Custom(CustomField),
}

const RESOURCE_FIELDS: [(ResourceField, &str); 10] = [
    (ResourceField::Type, "Type"),
    (ResourceField::Initials, "Initials"),
    (ResourceField::Group, "Group"),
    (ResourceField::MaterialLabel, "Material Label"),
    (ResourceField::MaxUnits, "Max. Units"),
    (ResourceField::StandardRate, "Std. Rate"),
    (ResourceField::OvertimeRate, "Ovt. Rate"),
    (ResourceField::CostPerUse, "Cost/Use"),
    (ResourceField::Peak, "Peak"),
    (ResourceField::Overallocated, "Overallocated"),
];

/// Fields only tasks have that a filter tests.
const ROW_FIELDS: [RowField; 4] = [RowField::Critical, RowField::Summary, RowField::Active, RowField::Estimated];

/// What a chart over time can draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    /// In each period.
    Work,
    ActualWork,
    Cost,
    ActualCost,
    /// By the end of each.
    CumulativeWork,
    CumulativeActualWork,
    CumulativeCost,
    CumulativeActualCost,
    BaselineCumulativeWork,
    BaselineCumulativeCost,
    RemainingWork,
    RemainingActualWork,
    BaselineRemainingWork,
    RemainingTasks,
    RemainingActualTasks,
    BaselineRemainingTasks,
    PercentComplete,
    /// The finish the plan had: from the progress records only.
    Finish,
    Earned(EarnedColumn),
}

const OVER: [(Over, &str); 24] = [
    (Over::Work, "Work"),
    (Over::ActualWork, "Actual Work"),
    (Over::Cost, "Cost"),
    (Over::ActualCost, "Actual Cost"),
    (Over::CumulativeWork, "Cumulative Work"),
    (Over::CumulativeActualWork, "Cumulative Actual Work"),
    (Over::CumulativeCost, "Cumulative Cost"),
    (Over::CumulativeActualCost, "Cumulative Actual Cost"),
    (Over::BaselineCumulativeWork, "Baseline Cumulative Work"),
    (Over::BaselineCumulativeCost, "Baseline Cumulative Cost"),
    (Over::RemainingWork, "Remaining Work"),
    (Over::RemainingActualWork, "Remaining Actual Work"),
    (Over::BaselineRemainingWork, "Baseline Remaining Work"),
    (Over::RemainingTasks, "Remaining Tasks"),
    (Over::RemainingActualTasks, "Remaining Actual Tasks"),
    (Over::BaselineRemainingTasks, "Baseline Remaining Tasks"),
    (Over::PercentComplete, "% Complete"),
    (Over::Finish, "Finish"),
    (Over::Earned(EarnedColumn::Planned), "Planned Value"),
    (Over::Earned(EarnedColumn::Earned), "Earned Value"),
    (Over::Earned(EarnedColumn::ScheduleVariance), "SV"),
    (Over::Earned(EarnedColumn::CostVariance), "CV"),
    (Over::Earned(EarnedColumn::ScheduleIndex), "SPI"),
    (Over::Earned(EarnedColumn::CostIndex), "CPI"),
];

impl Over {
    fn measure(self) -> Measure {
        match self {
            Over::Work
            | Over::ActualWork
            | Over::CumulativeWork
            | Over::CumulativeActualWork
            | Over::BaselineCumulativeWork
            | Over::RemainingWork
            | Over::RemainingActualWork
            | Over::BaselineRemainingWork => Measure::Work,
            Over::RemainingTasks | Over::RemainingActualTasks | Over::BaselineRemainingTasks => Measure::Count,
            Over::PercentComplete => Measure::Percent,
            Over::Finish => Measure::Date,
            Over::Earned(EarnedColumn::ScheduleIndex | EarnedColumn::CostIndex) => Measure::Index,
            _ => Measure::Money,
        }
    }

    /// What a progress record says of it.
    fn recorded(self, r: &crate::model::Recorded) -> Option<i64> {
        let v = r.earned();
        match self {
            Over::CumulativeActualWork => Some(r.actual_work),
            Over::CumulativeActualCost => Some(r.actual_cost),
            // The forecast of the whole then.
            Over::Work | Over::CumulativeWork => Some(r.work),
            Over::Cost | Over::CumulativeCost => Some(r.cost),
            Over::RemainingActualWork | Over::RemainingWork => Some(r.work.saturating_sub(r.actual_work)),
            Over::PercentComplete => Some(i64::from(r.percent_complete)),
            Over::Finish => Some(days(r.finish.date)),
            Over::Earned(c) => earned_number(c, &v),
            _ => None,
        }
    }
}

fn earned_number(c: EarnedColumn, v: &EarnedValue) -> Option<i64> {
    match c {
        EarnedColumn::Planned => Some(v.planned),
        EarnedColumn::Earned => Some(v.earned),
        EarnedColumn::Actual => Some(v.actual),
        EarnedColumn::ScheduleVariance => Some(v.schedule_variance()),
        EarnedColumn::CostVariance => Some(v.cost_variance()),
        EarnedColumn::AtCompletion => Some(v.at_completion()),
        EarnedColumn::Budget => Some(v.budget),
        EarnedColumn::VarianceAtCompletion => Some(v.variance_at_completion()),
        EarnedColumn::ScheduleVariancePercent => v.schedule_variance_percent(),
        EarnedColumn::CostVariancePercent => v.cost_variance_percent(),
        EarnedColumn::ScheduleIndex => v.schedule_index(),
        EarnedColumn::CostIndex => v.cost_index(),
        EarnedColumn::ToCompleteIndex => v.to_complete_index(),
    }
}

fn earned_measure(c: EarnedColumn) -> Measure {
    match c {
        EarnedColumn::ScheduleVariancePercent | EarnedColumn::CostVariancePercent => Measure::Percent,
        EarnedColumn::ScheduleIndex | EarnedColumn::CostIndex | EarnedColumn::ToCompleteIndex => Measure::Index,
        _ => Measure::Money,
    }
}

fn found<T: Copy>(list: &[(T, &str)], name: &str) -> Option<T> {
    list.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(f, _)| *f)
}

impl Field {
    /// Whether it can be added up over a group: not a rate, a number or a place.
    fn adds_up(self) -> bool {
        use ResourceField::{CostPerUse, OvertimeRate, StandardRate};
        let not = matches!(
            self,
            Field::Id | Field::Level | Field::Sheet(SheetColumn::Entry(Column::Priority)) | Field::Resource(StandardRate | OvertimeRate | CostPerUse)
        );
        !not && self.measure().is_some_and(Measure::adds_up)
    }

    fn named(by: ReportBy, name: &str) -> Option<Field> {
        let name = name.trim();
        match by {
            ReportBy::Tasks | ReportBy::Project => match name {
                n if n.eq_ignore_ascii_case("ID") => Some(Field::Id),
                n if n.eq_ignore_ascii_case("Task Name") => Some(Field::Name),
                n if n.eq_ignore_ascii_case("Outline Level") => Some(Field::Level),
                n => ROW_FIELDS
                    .into_iter()
                    .find(|f| f.name().eq_ignore_ascii_case(n))
                    .map(Field::Row)
                    .or_else(|| SheetColumn::from_name(n).map(Field::Sheet))
                    .or_else(|| CustomField::from_name(n).map(|f| Field::Sheet(SheetColumn::Entry(Column::Custom(f))))),
            },
            ReportBy::Resources => match name {
                n if n.eq_ignore_ascii_case("ID") => Some(Field::Id),
                n if n.eq_ignore_ascii_case("Resource Name") => Some(Field::Name),
                n => found(&RESOURCE_FIELDS, n)
                    .or_else(|| ResourceFigure::ALL.into_iter().find(|f| f.name().eq_ignore_ascii_case(n)).map(ResourceField::Figure))
                    .or_else(|| CustomField::from_name(n).map(ResourceField::Custom))
                    .map(Field::Resource),
            },
            ReportBy::Time => None,
        }
    }

    fn custom(self) -> Option<CustomField> {
        match self {
            Field::Sheet(SheetColumn::Entry(Column::Custom(f))) | Field::Resource(ResourceField::Custom(f)) => Some(f),
            _ => None,
        }
    }

    /// What its number counts; none for text, Yes or No.
    fn measure(self) -> Option<Measure> {
        use crate::model::FieldKind as K;
        let custom = |f: CustomField| match f.kind() {
            K::Number => Some(Measure::Number),
            K::Cost => Some(Measure::Money),
            K::Duration => Some(Measure::Duration),
            k if k.is_date() => Some(Measure::Date),
            _ => None,
        };
        match self {
            Field::Id | Field::Level => Some(Measure::Count),
            Field::Name | Field::Row(_) => None,
            Field::Sheet(c) if c.is_date() => Some(Measure::Date),
            Field::Sheet(SheetColumn::Entry(c)) => match c {
                Column::Duration | Column::LevelingDelay => Some(Measure::Duration),
                Column::Work => Some(Measure::Work),
                Column::Cost | Column::FixedCost => Some(Measure::Money),
                Column::Priority => Some(Measure::Count),
                Column::Custom(f) => custom(f),
                _ => None,
            },
            Field::Sheet(SheetColumn::Tracking(c)) => match c {
                TrackingColumn::PercentComplete => Some(Measure::Percent),
                TrackingColumn::ActualCost | TrackingColumn::CostVariance => Some(Measure::Money),
                TrackingColumn::ActualWork | TrackingColumn::WorkVariance => Some(Measure::Work),
                TrackingColumn::Milestone => None,
                TrackingColumn::Earned(c) => Some(earned_measure(c)),
                TrackingColumn::Figure(f) => match f {
                    f if f.is_money() => Some(Measure::Money),
                    Figure::RemainingWork | Figure::BaselineWork | Figure::BudgetWork | Figure::BaselineBudgetWork => Some(Measure::Work),
                    Figure::PercentWorkComplete | Figure::BufferUsedPercent | Figure::ChainComplete => Some(Measure::Percent),
                    Figure::BufferZone => None,
                    _ => Some(Measure::Duration),
                },
                _ => Some(Measure::Duration),
            },
            Field::Resource(f) => match f {
                ResourceField::MaxUnits | ResourceField::Peak => Some(Measure::Units),
                ResourceField::StandardRate | ResourceField::OvertimeRate | ResourceField::CostPerUse => Some(Measure::Money),
                ResourceField::Figure(f) => Some(match f {
                    ResourceFigure::PercentWorkComplete => Measure::Percent,
                    ResourceFigure::Cost
                    | ResourceFigure::BaselineCost
                    | ResourceFigure::CostVariance
                    | ResourceFigure::ActualCost
                    | ResourceFigure::RemainingCost
                    | ResourceFigure::BudgetCost
                    | ResourceFigure::BaselineBudgetCost => Measure::Money,
                    _ => Measure::Work,
                }),
                ResourceField::Custom(f) => custom(f),
                _ => None,
            },
        }
    }
}

/// The names of the fields a chart or table by `by` can show, as they are saved; custom fields
/// apart. For a chart, only those with an amount to draw.
pub fn field_names(by: ReportBy, chart: bool) -> Vec<&'static str> {
    let names: Vec<&'static str> = match by {
        ReportBy::Tasks => {
            let rows = ROW_FIELDS.iter().map(|f| f.name());
            ["ID", "Task Name", "Outline Level"].into_iter().chain(SheetColumn::all().map(SheetColumn::name)).chain(rows).collect()
        }
        // The whole plan has no deadline or priority of its own, nor a baseline's dates here.
        ReportBy::Project => {
            let whole = |c: &SheetColumn| {
                use SheetColumn::{Entry, Tracking};
                Field::Sheet(*c).measure().is_some()
                    && !matches!(c, Entry(Column::Deadline | Column::Priority | Column::FixedCost | Column::LevelingDelay))
                    && !matches!(
                        c,
                        Tracking(
                            TrackingColumn::BaselineStart
                                | TrackingColumn::BaselineFinish
                                | TrackingColumn::StartVariance
                                | TrackingColumn::FinishVariance
                                | TrackingColumn::DurationVariance
                                | TrackingColumn::Focused
                                | TrackingColumn::Safe
                        )
                    )
            };
            SheetColumn::all().filter(whole).map(SheetColumn::name).collect()
        }
        ReportBy::Resources => ["ID", "Resource Name"]
            .into_iter()
            .chain(RESOURCE_FIELDS.iter().map(|(_, n)| *n))
            .chain(ResourceFigure::ALL.map(ResourceFigure::name))
            .collect(),
        ReportBy::Time => OVER.iter().map(|(_, n)| *n).collect(),
    };
    let mut seen = HashSet::new();
    let drawn = |n: &&str| !chart || by == ReportBy::Time || Field::named(by, n).and_then(Field::measure).is_some_and(|m| m != Measure::Date);
    names.into_iter().filter(drawn).filter(|n| seen.insert(*n)).collect()
}

/// A field as this plan calls it: a custom field by its own name.
pub fn field_title(p: &Project, by: ReportBy, name: &str) -> String {
    let table = if by == ReportBy::Resources { FieldTable::Resource } else { FieldTable::Task };
    Field::named(by, name).and_then(Field::custom).map_or_else(|| name.to_owned(), |f| p.field_name(table, f))
}

/// A row's value of a field: to show, and to compare, add up or draw.
#[derive(Debug, Clone, Default)]
struct Value {
    text: String,
    number: Option<i64>,
}

/// A line of a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A heading over the rows after it, `level` deep, with what they come to in each column.
    Group {
        level: usize,
        title: String,
        cells: Vec<String>,
    },
    Row {
        indent: u32,
        bold: bool,
        cells: Vec<String>,
    },
}

/// What a table shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grid {
    pub headings: Vec<String>,
    /// Which columns are amounts, at the right of theirs.
    pub amounts: Vec<bool>,
    pub lines: Vec<Line>,
    /// The column of names, set in by their outline level.
    pub names: usize,
    /// How many rows were too many.
    pub more: usize,
    /// What it couldn't show, and why.
    pub warnings: Vec<String>,
}

/// One field's bars, line or slices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    pub name: String,
    pub measure: Measure,
    /// One a label; none where there is no such figure.
    pub points: Vec<Option<i64>>,
}

/// What a chart shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plot {
    pub labels: Vec<String>,
    pub series: Vec<Series>,
    pub more: usize,
    pub warnings: Vec<String>,
}

/// The plan, and what every object on a report reads of it.
pub struct Source<'a> {
    pub p: &'a Project,
    pub s: &'a Schedule,
    pub dates: DateFormat,
    cells: Cells<'a>,
    earned: std::cell::OnceCell<crate::model::EarnedValues>,
    totals: std::cell::OnceCell<BTreeMap<crate::model::ResourceId, ResourceTotals>>,
    usage: std::cell::OnceCell<Option<Usage>>,
    resource_fields: std::cell::OnceCell<ShownFields>,
    amounts: std::cell::OnceCell<Option<crate::model::DayAmounts>>,
}

/// A test ready to put to rows.
struct Ready<'a> {
    field: Field,
    test: &'a ReportTest,
    from: Option<i64>,
    to: Option<i64>,
    text: String,
}

impl<'a> Source<'a> {
    pub fn new(p: &'a Project, s: &'a Schedule, dates: DateFormat) -> Source<'a> {
        Source {
            p,
            s,
            dates,
            cells: Cells::dated(p, Some(s), dates),
            earned: std::cell::OnceCell::new(),
            totals: std::cell::OnceCell::new(),
            usage: std::cell::OnceCell::new(),
            resource_fields: std::cell::OnceCell::new(),
            amounts: std::cell::OnceCell::new(),
        }
    }

    fn day_amounts(&self) -> Option<&crate::model::DayAmounts> {
        self.amounts.get_or_init(|| crate::model::day_amounts(self.p, self.s).ok()).as_ref()
    }

    fn earned(&self) -> Option<&crate::model::EarnedValues> {
        let day = self.p.status_date?;
        Some(self.earned.get_or_init(|| self.p.earned_value(self.s, day)))
    }

    fn totals(&self, r: &Resource) -> ResourceTotals {
        self.totals.get_or_init(|| self.p.resource_totals(self.s)).get(&r.id).copied().unwrap_or_default()
    }

    fn usage(&self) -> Option<&Usage> {
        self.usage.get_or_init(|| crate::model::usage(self.p, self.s).ok()).as_ref()
    }

    fn custom(&self, v: Option<&FieldValue>, f: CustomField) -> Value {
        let number = v.and_then(|v| match v {
            FieldValue::Number(n) | FieldValue::Cost(n) | FieldValue::Duration(n, _) => Some(*n),
            FieldValue::Date(d) => Some(days(*d)),
            FieldValue::Text(_) | FieldValue::Yes => None,
        });
        let none = if f.kind() == crate::model::FieldKind::Flag { "No" } else { "" };
        let text = match v {
            Some(FieldValue::Date(d)) => self.dates.text(*d),
            Some(v) => self.p.field_text(v),
            None => none.to_owned(),
        };
        Value { text, number }
    }

    /// The number behind a cell of a task's row.
    fn task_number(&self, row: usize, c: SheetColumn) -> Option<i64> {
        let t = self.p.tasks.get(row)?;
        let d = self.s.tasks.get(&t.id)?;
        let base = t.baselines.iter().find(|b| b.slot == 0);
        let stands = || t.chain.buffer.and_then(|_| self.cells.sheet.buffer(t.id));
        let date = |m: Option<crate::model::Moment>| m.map(|m| days(m.date));
        match c {
            SheetColumn::Entry(c) => match c {
                Column::Duration => Some(d.actual_duration.saturating_add(d.remaining_duration)),
                Column::Start => Some(days(d.start)),
                Column::Finish => Some(days(d.finish)),
                Column::Deadline => t.deadline.map(days),
                Column::Work => Some(d.amounts.work),
                Column::Cost => Some(d.amounts.cost),
                Column::FixedCost => Some(t.fixed_cost),
                Column::Priority => Some(i64::from(t.priority)),
                Column::LevelingDelay => Some(t.leveling_delay),
                Column::Custom(f) => self.custom(self.cells.sheet.custom(row, f), f).number,
                _ => None,
            },
            SheetColumn::Tracking(c) => match c {
                TrackingColumn::ActualStart => date(d.actual_start),
                TrackingColumn::ActualFinish => date(d.actual_finish),
                TrackingColumn::PercentComplete => Some(i64::from(d.percent_complete)),
                TrackingColumn::ActualDuration => Some(d.actual_duration),
                TrackingColumn::RemainingDuration => Some(d.remaining_duration),
                TrackingColumn::ActualCost => Some(d.amounts.actual_cost),
                TrackingColumn::ActualWork => Some(d.amounts.actual_work),
                TrackingColumn::BaselineStart => date(base.map(|b| b.start)),
                TrackingColumn::BaselineFinish => date(base.map(|b| b.finish)),
                TrackingColumn::StartVariance => d.variance.map(|v| v.start),
                TrackingColumn::FinishVariance => d.variance.map(|v| v.finish),
                TrackingColumn::DurationVariance => d.variance.map(|v| v.duration),
                TrackingColumn::WorkVariance => d.variance.map(|v| v.work),
                TrackingColumn::CostVariance => d.variance.map(|v| v.cost),
                TrackingColumn::Milestone => None,
                TrackingColumn::Focused => t.chain.focused,
                TrackingColumn::Safe => t.chain.safe,
                TrackingColumn::Earned(c) => self.earned().and_then(|(rows, _)| earned_number(c, rows.get(&t.id)?)),
                TrackingColumn::Figure(f) => match f {
                    Figure::LateStart => Some(days(d.late_start)),
                    Figure::LateFinish => Some(days(d.late_finish)),
                    Figure::FreeSlack => Some(d.free_slack),
                    Figure::TotalSlack => Some(d.slack),
                    Figure::RemainingWork => Some(d.amounts.remaining_work),
                    Figure::PercentWorkComplete => Some(percent_of(d.amounts.actual_work, d.amounts.work)),
                    Figure::RemainingCost => Some(d.amounts.remaining_cost),
                    Figure::BaselineDuration => base.map(|b| b.duration),
                    Figure::BaselineWork => base.map(|b| b.work),
                    Figure::BaselineCost => base.map(|b| b.cost),
                    Figure::BufferSize => t.chain.buffer.and_then(|_| self.p.buffer_of(t.id)).map(|b| b.size),
                    Figure::BufferUsed => stands().map(|b| b.minutes),
                    Figure::BufferUsedPercent => stands().map(|b| b.used),
                    Figure::ChainComplete => stands().map(|b| b.complete),
                    _ => None,
                },
            },
        }
    }

    fn task_value(&self, row: usize, f: Field) -> Value {
        let sheet = &self.cells.sheet;
        match f {
            Field::Id => Value { text: row.saturating_add(1).to_string(), number: i64::try_from(row).ok().map(|n| n.saturating_add(1)) },
            Field::Name => Value { text: sheet.name(row).to_owned(), number: None },
            Field::Level => Value { text: sheet.level(row).to_string(), number: Some(i64::from(sheet.level(row))) },
            Field::Row(f) => Value { text: sheet.row_text(row, f), number: None },
            Field::Sheet(c) => Value { text: self.cells.text(row, c), number: self.task_number(row, c) },
            Field::Resource(_) => Value::default(),
        }
    }

    fn resource_value(&self, row: usize, f: Field) -> Value {
        let Some(r) = self.p.resources.get(row) else { return Value::default() };
        let text = |t: &str| Value { text: t.to_owned(), number: None };
        let money = |n: i64, on: bool| if on { Value { text: self.p.currency.format(n), number: Some(n) } } else { Value::default() };
        let work = r.kind == ResourceType::Work;
        let units = |n: u32| Value { text: units_text(n), number: Some(i64::from(n)) };
        match f {
            Field::Id => Value { text: row.saturating_add(1).to_string(), number: i64::try_from(row).ok().map(|n| n.saturating_add(1)) },
            Field::Name => text(&r.name),
            Field::Resource(f) => match f {
                ResourceField::Type => text(r.kind.name()),
                ResourceField::Initials => text(&r.initials),
                ResourceField::Group => text(&r.group),
                ResourceField::MaterialLabel => text(&r.material_label),
                ResourceField::MaxUnits if work => units(self.p.max_units(r)),
                ResourceField::Peak if work => {
                    let peak = self.usage().and_then(|u| u.resource(r.id)).map_or(0, |u| u.peak());
                    units(u32::try_from(peak).unwrap_or(u32::MAX))
                }
                ResourceField::MaxUnits | ResourceField::Peak => Value::default(),
                ResourceField::StandardRate => money(r.standard_rate, r.kind != ResourceType::Cost),
                ResourceField::OvertimeRate => money(r.overtime_rate, work),
                ResourceField::CostPerUse => money(r.cost_per_use, r.kind != ResourceType::Cost),
                ResourceField::Overallocated => text(if self.usage().is_some_and(|u| u.is_overallocated(r.id)) { "Yes" } else { "No" }),
                ResourceField::Custom(f) => {
                    let shown = self.resource_fields.get_or_init(|| self.p.shown_resource_fields(Some(self.s)));
                    self.custom(shown.rows.get(&row).unwrap_or(&r.details.custom).get(&f), f)
                }
                ResourceField::Figure(f) => {
                    let t = self.totals(r);
                    let a = &t.amounts;
                    // A material's quantity isn't work, to add to anybody's.
                    let hours = |n: i64| work.then_some(n);
                    let number = match f {
                        ResourceFigure::PercentWorkComplete => (r.kind != ResourceType::Cost).then(|| percent_of(a.actual_work, a.work)),
                        ResourceFigure::Work => hours(a.work),
                        ResourceFigure::OvertimeWork => hours(t.overtime),
                        ResourceFigure::BaselineWork => t.baseline.and_then(|b| hours(b.0)),
                        ResourceFigure::WorkVariance => t.baseline.and_then(|b| hours(a.work.saturating_sub(b.0))),
                        ResourceFigure::ActualWork => hours(a.actual_work),
                        ResourceFigure::RemainingWork => hours(a.remaining_work),
                        ResourceFigure::Cost => Some(a.cost),
                        ResourceFigure::BaselineCost => t.baseline.map(|b| b.1),
                        ResourceFigure::CostVariance => t.baseline.map(|b| a.cost.saturating_sub(b.1)),
                        ResourceFigure::ActualCost => Some(a.actual_cost),
                        ResourceFigure::RemainingCost => Some(a.remaining_cost),
                        ResourceFigure::BudgetWork => hours(r.details.budget_amount).filter(|_| r.details.budget),
                        ResourceFigure::BudgetCost => (r.details.budget && r.kind == ResourceType::Cost).then_some(r.details.budget_amount),
                        ResourceFigure::BaselineBudgetWork => r.details.budget_baselines.get(&0).and_then(|b| hours(b.amount)),
                        ResourceFigure::BaselineBudgetCost => {
                            r.details.budget_baselines.get(&0).filter(|_| r.kind == ResourceType::Cost).map(|b| b.amount)
                        }
                    };
                    Value { text: t.text(self.p, r.id, f), number }
                }
            },
            Field::Level | Field::Row(_) | Field::Sheet(_) => Value::default(),
        }
    }

    fn value(&self, by: ReportBy, row: usize, f: Field) -> Value {
        if by == ReportBy::Resources { self.resource_value(row, f) } else { self.task_value(row, f) }
    }

    /// A value typed for a field; none for one that isn't a number.
    fn typed(&self, m: Measure, text: &str) -> Option<i64> {
        let t = text.trim();
        let (minus, bare) = t.strip_prefix('-').map_or((false, t), |r| (true, r.trim()));
        let n = match m {
            Measure::Count => bare.parse().ok(),
            Measure::Percent => bare.trim_end_matches('%').trim().parse().ok(),
            Measure::Duration => parse_duration(bare.trim_end_matches('?'), &self.p.options).ok().map(|(n, _)| n),
            Measure::Work => parse_work(bare, &self.p.options).ok(),
            Measure::Money => self.p.currency.parse(bare).ok(),
            Measure::Index | Measure::Number => {
                let field = CustomField::from_name("Number1")?;
                let n = match self.p.parse_field(field, bare).ok()?? {
                    FieldValue::Number(n) => n,
                    _ => return None,
                };
                Some(if m == Measure::Index { n / 100 } else { n })
            }
            Measure::Units => crate::model::parse_units(bare).ok().map(i64::from),
            Measure::Date => bare.parse::<Date>().ok().map(days),
        }?;
        Some(if minus { n.saturating_neg() } else { n })
    }

    fn ready<'t>(&self, by: ReportBy, test: &'t ReportTest) -> Result<Ready<'t>, String> {
        let field = Field::named(by, &test.field).ok_or_else(|| unknown(&test.field))?;
        let mut out = Ready { field, test, from: None, to: None, text: test.value.trim().to_lowercase() };
        let words = matches!(test.compare, Compare::Contains | Compare::DoesNotContain);
        if let Some(m) = field.measure().filter(|_| !words && !out.text.is_empty()) {
            let read = |text: &str| {
                let bad = || format!("the filter's value for {} can't be read: {:?}", test.field, text.chars().take(40).collect::<String>());
                self.typed(m, text).ok_or_else(bad)
            };
            if test.compare.is_range() {
                let (from, to) =
                    Compare::ends(&test.value).ok_or_else(|| format!("the filter's range for {} needs two values, such as 10; 20", test.field))?;
                let (from, to) = (read(from)?, read(to)?);
                (out.from, out.to) = (Some(from.min(to)), Some(from.max(to)));
            } else {
                out.from = Some(read(&test.value)?);
            }
        }
        Ok(out)
    }

    fn passes(&self, by: ReportBy, row: usize, t: &Ready) -> bool {
        let v = self.value(by, row, t.field);
        let text = v.text.to_lowercase();
        if t.field.measure().is_none() || matches!(t.test.compare, Compare::Contains | Compare::DoesNotContain) {
            return match t.test.compare {
                Compare::Equals => text == t.text,
                Compare::DoesNotEqual => text != t.text,
                Compare::Contains => text.contains(&t.text),
                Compare::DoesNotContain => !text.contains(&t.text),
                Compare::IsGreaterThan => text > t.text,
                Compare::IsAtLeast => text >= t.text,
                Compare::IsLessThan => text < t.text,
                Compare::IsAtMost => text <= t.text,
                Compare::IsWithin | Compare::IsNotWithin => Compare::ends(&t.text)
                    .is_some_and(|(a, b)| ((a.min(b)..=a.max(b)).contains(&text.as_str())) == (t.test.compare == Compare::IsWithin)),
            };
        }
        match (t.test.compare, v.number, t.from) {
            (Compare::Equals, n, from) => n == from,
            (Compare::DoesNotEqual, n, from) => n != from,
            // No value is neither more nor less than any.
            (_, None, _) | (_, _, None) => false,
            (Compare::IsGreaterThan, Some(n), Some(from)) => n > from,
            (Compare::IsAtLeast, Some(n), Some(from)) => n >= from,
            (Compare::IsLessThan, Some(n), Some(from)) => n < from,
            (Compare::IsAtMost, Some(n), Some(from)) => n <= from,
            (c, Some(n), Some(from)) => t.to.is_some_and(|to| (from..=to).contains(&n) == (c == Compare::IsWithin)),
        }
    }

    /// The rows (0-based) the filter passes; all of them without one. A list of tests that can't be
    /// read passes none, and is a warning.
    fn passing(&self, d: &ReportData, by: ReportBy, warnings: &mut Vec<String>) -> Vec<usize> {
        let count = if by == ReportBy::Resources { self.p.resources.len() } else { self.p.tasks.len() };
        let mut lists = Vec::new();
        for list in &d.filter {
            match list.iter().map(|t| self.ready(by, t)).collect::<Result<Vec<_>, _>>() {
                Ok(l) => lists.push(l),
                Err(e) => warnings.push(e),
            }
        }
        let on = |row: &usize| d.filter.is_empty() || lists.iter().any(|l| l.iter().all(|t| self.passes(by, *row, t)));
        (0..count).filter(on).collect()
    }

    /// The rows shown, in order. `whole` lists summaries above the level too, as a table does; a
    /// chart has each task's figures once.
    fn rows(&self, d: &ReportData, whole: bool, warnings: &mut Vec<String>) -> Vec<usize> {
        let mut rows = self.passing(d, d.by, warnings);
        if d.by == ReportBy::Tasks {
            let sheet = &self.cells.sheet;
            let grouped = !d.group.is_empty();
            rows.retain(|row| {
                let counted = self.p.tasks.get(*row).and_then(|t| self.s.tasks.get(&t.id)).is_some_and(|x| !x.inactive);
                let (level, summary) = (sheet.level(*row), sheet.is_summary(*row));
                counted
                    && match d.level.map(u32::from).filter(|_| !grouped) {
                        None => !summary,
                        Some(to) if whole => level <= to,
                        Some(to) => level == to || (level < to && !summary),
                    }
            });
        }
        let mut keys: Vec<(Field, bool)> = Vec::new();
        for k in d.group.iter().chain(&d.sort) {
            match Field::named(d.by, &k.field) {
                Some(f) => keys.push((f, k.descending)),
                None => warnings.push(unknown(&k.field)),
            }
        }
        if !keys.is_empty() {
            let mut with: Vec<(Vec<(Value, bool)>, usize)> =
                rows.into_iter().map(|row| (keys.iter().map(|(f, down)| (self.value(d.by, row, *f), *down)).collect(), row)).collect();
            with.sort_by(|(a, i), (b, j)| {
                a.iter().zip(b).map(|((x, down), (y, _))| order(x, y, *down)).find(|o| o.is_ne()).unwrap_or_else(|| i.cmp(j))
            });
            rows = with.into_iter().map(|(_, row)| row).collect();
        }
        rows
    }

    /// The fields asked for that there are, each with its title; the others are warnings.
    fn fields(&self, d: &ReportData, warnings: &mut Vec<String>) -> Vec<(Field, String)> {
        let mut out = Vec::new();
        for name in &d.fields {
            match Field::named(d.by, name) {
                Some(f) => {
                    let table = if d.by == ReportBy::Resources { FieldTable::Resource } else { FieldTable::Task };
                    out.push((f, f.custom().map_or_else(|| name.clone(), |c| self.p.field_name(table, c))));
                }
                None => warnings.push(unknown(name)),
            }
        }
        out
    }

    fn group_title(&self, by: ReportBy, key: &ReportKey, row: usize) -> Option<(String, String)> {
        let f = Field::named(by, &key.field)?;
        let text = self.value(by, row, f).text;
        Some((field_title(self.p, by, &key.field), if text.is_empty() { "No Value".to_owned() } else { text }))
    }

    pub fn table(&self, d: &ReportData) -> Grid {
        let mut out = Grid::default();
        let fields = self.fields(d, &mut out.warnings);
        if d.by == ReportBy::Project {
            let stats = self.p.statistics(self.s);
            // Work and cost as Project Statistics has them, with the whole plan's baseline.
            let figure = |c: SheetColumn| {
                let (kind, column) = match c.name() {
                    "% Work Complete" => return stats.as_ref().map(|s| format!("{}%", s.work_percent)),
                    "Work" => ("Work", 0),
                    "Cost" => ("Cost", 0),
                    name => {
                        let (which, kind) = name.split_once(' ')?;
                        let (kind, which) = if kind == "Variance" { (which, kind) } else { (kind, which) };
                        (kind, ["", "Baseline", "Variance", "Actual", "Remaining"].iter().position(|w| *w == which)?)
                    }
                };
                let rows = &stats.as_ref()?.rows;
                rows.iter().find(|(n, _)| *n == kind && matches!(kind, "Work" | "Cost")).and_then(|(_, cells)| cells.get(column)).cloned()
            };
            let cells = |f: Field| match f {
                Field::Sheet(c) => figure(c).unwrap_or_else(|| self.cells.project_text(c)),
                _ => String::new(),
            };
            out.lines = vec![Line::Row { indent: 0, bold: false, cells: fields.iter().map(|(f, _)| cells(*f)).collect() }];
        } else {
            let mut rows = self.rows(d, true, &mut out.warnings);
            out.more = rows.len().saturating_sub(MAX_ROWS);
            rows.truncate(MAX_ROWS);
            let groups: Vec<&ReportKey> = d.group.iter().filter(|k| Field::named(d.by, &k.field).is_some()).collect();
            self.grouped(d.by, &rows, &groups, 0, &fields, &mut out.lines);
        }
        out.amounts = fields.iter().map(|(f, _)| f.measure().is_some_and(|m| m != Measure::Date)).collect();
        out.names = fields.iter().position(|(f, _)| *f == Field::Name).unwrap_or(0);
        out.headings = fields.into_iter().map(|(_, title)| title).collect();
        out.warnings.dedup();
        out
    }

    fn grouped(&self, by: ReportBy, rows: &[usize], keys: &[&ReportKey], level: usize, fields: &[(Field, String)], out: &mut Vec<Line>) {
        let Some((key, rest)) = keys.split_first() else {
            let sheet = &self.cells.sheet;
            let least = rows.iter().map(|r| sheet.level(*r)).min().unwrap_or(1);
            out.extend(rows.iter().map(|row| {
                let tasks = by == ReportBy::Tasks && level == 0;
                Line::Row {
                    indent: if tasks { sheet.level(*row).saturating_sub(least) } else { 0 },
                    bold: tasks && sheet.is_summary(*row),
                    cells: fields.iter().map(|(f, _)| self.value(by, *row, *f).text).collect(),
                }
            }));
            return;
        };
        let title = |row: &usize| self.group_title(by, key, *row);
        for run in rows.chunk_by(|a, b| same(title(a), title(b))) {
            let (name, text) = run.first().and_then(title).unwrap_or_default();
            let cells = fields.iter().map(|(f, _)| self.sum(by, run, *f).map(|(m, n)| m.text(n, self.p, self.dates)).unwrap_or_default());
            out.push(Line::Group { level, title: format!("{name}: {text}"), cells: cells.collect() });
            self.grouped(by, run, rest, level.saturating_add(1), fields, out);
        }
    }

    /// What a field comes to over some rows; none when it can't be added up.
    fn sum(&self, by: ReportBy, rows: &[usize], f: Field) -> Option<(Measure, i64)> {
        let m = f.measure().filter(|_| f.adds_up())?;
        let each = rows.iter().filter_map(|row| self.value(by, *row, f).number);
        each.reduce(i64::saturating_add).map(|n| (m, n))
    }

    pub fn plot(&self, d: &ReportData) -> Plot {
        if d.by == ReportBy::Time {
            return if d.recorded { self.recorded(d) } else { self.over_time(d) };
        }
        let mut out = Plot::default();
        let fields = self.fields(d, &mut out.warnings);
        let rows = self.rows(d, false, &mut out.warnings);
        let key = d.group.first().filter(|k| Field::named(d.by, &k.field).is_some());
        let title = |row: &usize| key.and_then(|k| self.group_title(d.by, k, *row)).map(|(_, text)| text);
        let mut runs: Vec<(String, &[usize])> = match key {
            Some(_) => rows
                .chunk_by(|a, b| same(title(a).map(|t| (String::new(), t)), title(b).map(|t| (String::new(), t))))
                .map(|run| (run.first().and_then(title).unwrap_or_default(), run))
                .collect(),
            None => rows.chunks(1).map(|run| (run.first().map(|r| self.value(d.by, *r, Field::Name).text).unwrap_or_default(), run)).collect(),
        };
        out.more = runs.len().saturating_sub(MAX_POINTS);
        runs.truncate(MAX_POINTS);
        for (f, name) in fields {
            let Some(measure) = f.measure().filter(|m| *m != Measure::Date) else {
                out.warnings.push(format!("{name} isn't an amount, so a chart can't draw it"));
                continue;
            };
            if key.is_some() && !f.adds_up() {
                out.warnings.push(format!("{name} can't be added up over a group"));
                continue;
            }
            let point = |run: &[usize]| match (key, run) {
                (None, [row]) => self.value(d.by, *row, f).number,
                _ => self.sum(d.by, run, f).map(|(_, n)| n),
            };
            out.series.push(Series { name, measure, points: runs.iter().map(|(_, run)| point(run)).collect() });
        }
        out.labels = runs.into_iter().map(|(label, _)| label).collect();
        out.warnings.dedup();
        out
    }

    /// The periods of a chart over time, each its first day and the first after it; and whether some
    /// were left off the end.
    fn periods(&self, d: &ReportData) -> (Period, Vec<(Date, Date)>, bool) {
        let whole = self.s.project.as_ref();
        let from = d.from.or(self.p.page.from).unwrap_or_else(|| whole.map_or(self.p.start, |x| x.start.min(self.p.start)));
        // What is earned goes on to a status date after the finish.
        let earned = |f: &String| OVER.iter().any(|(o, name)| matches!(o, Over::Earned(_)) && name.eq_ignore_ascii_case(f));
        let until = self.p.status_date.filter(|_| d.fields.iter().any(earned)).unwrap_or(from);
        let to = d.to.or(self.p.page.to).unwrap_or_else(|| whole.map_or(from, |x| x.finish).max(until)).max(from);
        let end = to.add_days(1).unwrap_or(to);
        let options = self.p.options.periods;
        let spans = |unit: Period, most: usize| {
            let (mut out, mut at) = (Vec::new(), Some(unit.start(from, options)));
            while let Some(first) = at.filter(|x| *x < end && out.len() <= most) {
                at = unit.next(first, 1).filter(|n| *n > first);
                out.push((first.max(from), at.map_or(end, |n| n.min(end))));
            }
            out
        };
        let chosen = d.period.map(|p| match p {
            ReportPeriod::Days => Period::Day,
            ReportPeriod::Weeks => Period::Week,
            ReportPeriod::Months => Period::Month,
            ReportPeriod::Quarters => Period::Quarter,
            ReportPeriod::Years => Period::Year,
        });
        let most = if chosen.is_some() { MAX_PERIODS } else { FIT };
        let fitting = || Period::ALL.into_iter().find(|u| spans(*u, FIT).len() <= FIT).unwrap_or(Period::Year);
        let unit = chosen.unwrap_or_else(fitting);
        let mut out = spans(unit, most);
        let more = out.len() > most;
        out.truncate(most);
        (unit, out, more)
    }

    fn over_time(&self, d: &ReportData) -> Plot {
        let mut out = Plot::default();
        let (unit, spans, more) = self.periods(d);
        if more {
            out.warnings.push("The dates are more than fit: the last of them are left off".to_owned());
        }
        let before = |d: Date| d.add_days(-1).unwrap_or(d);
        let ends: Vec<Date> = spans.iter().map(|(_, to)| before(*to)).collect();
        let last = |x: &crate::model::TaskDates| x.actual_finish.into_iter().chain(x.complete_through).map(|m| m.date).max();
        let upto = self.p.status_date.or_else(|| self.s.tasks.values().filter(|x| !x.inactive).filter_map(last).max());
        // Up to the end of the period it is in.
        let reported = upto.map_or(0, |day| spans.iter().take_while(|(from, _)| *from <= day).count());
        let on: Option<BTreeSet<TaskId>> = (!d.filter.is_empty())
            .then(|| self.passing(d, ReportBy::Tasks, &mut out.warnings).into_iter().filter_map(|row| Some(self.p.tasks.get(row)?.id)).collect());
        let keep = |id: &TaskId| on.as_ref().is_none_or(|on| on.contains(id));
        let (Some(amounts), Some(usage)) = (self.day_amounts(), self.usage()) else {
            out.warnings.push("The plan spans more days than can be added up".to_owned());
            return out;
        };
        let add = |to: &mut BTreeMap<Date, i64>, from: &BTreeMap<Date, i64>| {
            for (d, n) in from {
                let e = to.entry(*d).or_insert(0);
                *e = e.saturating_add(*n);
            }
        };
        let [mut work, mut done, mut cost, mut spent] = [(); 4].map(|()| BTreeMap::new());
        usage.resources.iter().flat_map(|r| &r.assignments).filter(|(t, _)| keep(t)).for_each(|(_, days)| add(&mut work, days));
        let each = amounts.assignments.iter().map(|((t, _), x)| (t, x)).chain(&amounts.fixed);
        for (_, x) in each.filter(|(t, _)| keep(t)) {
            add(&mut done, &x.actual_work);
            add(&mut cost, &x.cost);
            add(&mut spent, &x.actual_cost);
        }
        let sums = |days: &BTreeMap<Date, i64>, running: bool| -> Vec<i64> {
            let through = |to: Date| days.range(..to).fold(0i64, |sum, (_, n)| sum.saturating_add(*n));
            spans.iter().map(|(from, to)| through(*to).saturating_sub(if running { 0 } else { through(*from) })).collect()
        };
        let all = |days: &BTreeMap<Date, i64>| days.values().fold(0i64, |sum, n| sum.saturating_add(*n));
        let left = |points: Vec<i64>, all: i64| -> Vec<i64> { points.into_iter().map(|n| all.saturating_sub(n).max(0)).collect() };
        // Tasks still to finish at the end of each period.
        let sheet = &self.cells.sheet;
        let leaves: Vec<_> = (self.p.tasks.iter().enumerate())
            .filter(|(row, t)| !sheet.is_summary(*row) && keep(&t.id))
            .filter_map(|(_, t)| Some((t, self.s.tasks.get(&t.id).filter(|x| !x.inactive)?)))
            .collect();
        let count = |of: &dyn Fn(&crate::model::Task, &crate::model::TaskDates) -> Option<Date>| {
            let finishes: Vec<Option<Date>> = leaves.iter().map(|(t, x)| of(t, x)).collect();
            ends.iter()
                .map(|end| i64::try_from(finishes.iter().filter(|f| f.is_none_or(|f| f > *end)).count()).unwrap_or(i64::MAX))
                .collect::<Vec<_>>()
        };
        let baseline = |of: fn(&crate::model::Baseline) -> i64| self.p.baseline_through(0, &ends, |id| keep(&id), of);
        let earned = std::cell::OnceCell::new();
        let earned = || -> &Option<Vec<EarnedValue>> {
            earned.get_or_init(|| {
                let status = self.p.status_date?;
                if on.is_none() {
                    return self.p.earned_through(self.s, &ends, status).ok();
                }
                // A row has its subtasks' in it: those kept count for what is their own, a summary's too.
                let children = crate::model::Outline::of(self.p).children();
                let mut times: BTreeMap<TaskId, i64> = BTreeMap::new();
                for (row, t) in self.p.tasks.iter().enumerate().filter(|(_, t)| keep(&t.id)) {
                    *times.entry(t.id).or_default() += 1;
                    for c in children.get(row).into_iter().flatten().filter_map(|c| self.p.tasks.get(*c)) {
                        *times.entry(c.id).or_default() -= 1;
                    }
                }
                let total = |(rows, _): crate::model::EarnedValues| {
                    let of = |amount: fn(&EarnedValue) -> i64| {
                        times.iter().filter_map(|(id, n)| Some(amount(rows.get(id)?).saturating_mul(*n))).fold(0, i64::saturating_add)
                    };
                    EarnedValue { planned: of(|v| v.planned), earned: of(|v| v.earned), actual: of(|v| v.actual), budget: of(|v| v.budget) }
                };
                self.p.earned_each_through(self.s, &ends, status, total).ok()
            })
        };
        for name in &d.fields {
            let Some(field) = found(&OVER, name) else {
                out.warnings.push(unknown(name));
                continue;
            };
            // What is done is known up to now only.
            let so_far =
                |points: Vec<i64>| -> Vec<Option<i64>> { points.into_iter().enumerate().map(|(i, n)| (i < reported).then_some(n)).collect() };
            let every = |points: Vec<i64>| -> Vec<Option<i64>> { points.into_iter().map(Some).collect() };
            let saved = |v: Option<Vec<i64>>, warnings: &mut Vec<String>| {
                if v.is_none() {
                    warnings.push(format!("{name}: save a baseline to compare with"));
                }
                v.map(every)
            };
            let points = match field {
                Over::Work => Some(every(sums(&work, false))),
                Over::CumulativeWork => Some(every(sums(&work, true))),
                Over::ActualWork => Some(so_far(sums(&done, false))),
                Over::CumulativeActualWork => Some(so_far(sums(&done, true))),
                Over::Cost => Some(every(sums(&cost, false))),
                Over::CumulativeCost => Some(every(sums(&cost, true))),
                Over::ActualCost => Some(so_far(sums(&spent, false))),
                Over::CumulativeActualCost => Some(so_far(sums(&spent, true))),
                Over::RemainingWork => Some(every(left(sums(&work, true), all(&work)))),
                Over::RemainingActualWork => Some(so_far(left(sums(&done, true), all(&work)))),
                Over::BaselineCumulativeWork => saved(baseline(|b| b.work).map(|(v, _)| v), &mut out.warnings),
                Over::BaselineCumulativeCost => saved(baseline(|b| b.cost).map(|(v, _)| v), &mut out.warnings),
                Over::BaselineRemainingWork => saved(baseline(|b| b.work).map(|(v, all)| left(v, all)), &mut out.warnings),
                Over::RemainingTasks => Some(every(count(&|_, x| Some(x.finish)))),
                Over::RemainingActualTasks => Some(so_far(count(&|_, x| x.actual_finish.map(|m| m.date)))),
                Over::BaselineRemainingTasks => {
                    let of = |t: &crate::model::Task| t.baselines.iter().find(|b| b.slot == 0).map(|b| b.finish.date);
                    let any = leaves.iter().any(|(t, _)| of(t).is_some());
                    saved(any.then(|| count(&|t, _| of(t).or(Some(Date::EPOCH)))), &mut out.warnings)
                }
                Over::PercentComplete => {
                    let done = crate::model::progress_by_day(self.p, self.s, amounts).unwrap_or_default();
                    let on: Vec<_> = leaves.iter().filter_map(|(t, _)| done.get(&t.id)).collect();
                    let all = on.iter().fold(0i64, |sum, x| sum.saturating_add(x.all));
                    let whole = !on.is_empty() && on.iter().all(|x| x.finished.is_some());
                    let last = on.iter().filter_map(|x| x.finished).max();
                    let at = |end: &Date| {
                        let sum = on.iter().fold(0i64, |sum, x| sum.saturating_add(x.through(*end)));
                        if whole && last.is_some_and(|l| l <= *end) { 100 } else { half_up(sum, all) }
                    };
                    Some(so_far(ends.iter().map(at).collect()))
                }
                Over::Finish => {
                    out.warnings.push(format!("{name} over time is what the progress records hold: choose As recorded"));
                    None
                }
                Over::Earned(c) => match earned() {
                    Some(values) => Some(values.iter().enumerate().map(|(i, v)| if i < reported { earned_number(c, v) } else { None }).collect()),
                    None => {
                        out.warnings.push(format!("{name}: set a status date to work it out to"));
                        None
                    }
                },
            };
            if let Some(points) = points {
                out.series.push(Series { name: name.clone(), measure: field.measure(), points });
            }
        }
        out.labels = spans.iter().map(|(from, _)| label(unit, *from, self.p)).collect();
        out.warnings.dedup();
        out
    }

    /// What the progress records say, a point for each.
    fn recorded(&self, d: &ReportData) -> Plot {
        let mut out = Plot::default();
        let within = |r: &&crate::model::ProgressRecord| d.from.is_none_or(|from| r.date >= from) && d.to.is_none_or(|to| r.date <= to);
        let records: Vec<_> = self.p.records().filter(within).collect();
        if records.is_empty() {
            out.warnings.push("Nothing is recorded yet: Project › Progress Records… keeps what the plan says on a status date".to_owned());
        }
        if !d.filter.is_empty() {
            out.warnings.push("A filter doesn't count with progress records: they are of the whole plan".to_owned());
        }
        for name in &d.fields {
            let Some(field) = found(&OVER, name) else {
                out.warnings.push(unknown(name));
                continue;
            };
            let points: Vec<Option<i64>> = records.iter().map(|r| field.recorded(&r.total)).collect();
            if !points.is_empty() && points.iter().all(Option::is_none) {
                out.warnings.push(format!("{name} isn't in the progress records"));
                continue;
            }
            out.series.push(Series { name: name.clone(), measure: field.measure(), points });
        }
        out.labels = records.iter().map(|r| self.dates.text(r.date)).collect();
        out
    }
}

/// A period's name along the foot of a chart, with the year where it needs it.
fn label(unit: Period, from: Date, p: &Project) -> String {
    let (periods, year) = (p.options.periods, from.ymd().0);
    match unit {
        Period::Day => Period::Week.label(from, periods),
        Period::Week | Period::Year => unit.label(from, periods),
        Period::Month | Period::Quarter => format!("{} {year}", unit.label(from, periods)),
    }
}

fn unknown(name: &str) -> String {
    format!("there is no field {:?} here", name.chars().take(60).collect::<String>())
}

/// Whole percent of `all` that is `done`, short of 100, halves up as a task's percent complete is.
fn half_up(done: i64, all: i64) -> i64 {
    if all <= 0 {
        return 0;
    }
    let half_up = (i128::from(done) * 200 + i128::from(all)) / (i128::from(all) * 2);
    i64::try_from(half_up).unwrap_or(0).clamp(0, 99)
}

/// Whether what a filter compares a field with is a date.
pub fn is_date(by: ReportBy, field: &str) -> bool {
    Field::named(by, field).and_then(Field::measure) == Some(Measure::Date)
}

/// Whether two rows are in one group: as they are put in order, without case.
fn same(a: Option<(String, String)>, b: Option<(String, String)>) -> bool {
    a.map(|(_, t)| t.to_lowercase()) == b.map(|(_, t)| t.to_lowercase())
}

/// Which of two values is first: numbers by size, text without case, none last whichever way.
fn order(a: &Value, b: &Value, down: bool) -> std::cmp::Ordering {
    let none = |v: &Value| v.number.is_none() && v.text.is_empty();
    let by = match (a.number, b.number) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => a.text.to_lowercase().cmp(&b.text.to_lowercase()),
    };
    none(a).cmp(&none(b)).then(if down { by.reverse() } else { by })
}
