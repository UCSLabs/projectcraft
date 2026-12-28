//! The task sheet's tables, as Microsoft Project's View › Tables: Entry (the column chooser's
//! columns), Tracking and Variance. A CSV export writes one table's columns
//! ([`crate::export_csv`]), and the CSV import reads every column of all three.
//!
//! The Tracking table is Project's: Actual Start, Actual Finish, % Complete, Actual Duration,
//! Remaining Duration, Actual Cost and Actual Work. The Variance table: Start, Finish, Baseline
//! Start, Baseline Finish, Start Variance and Finish Variance, with Duration Variance, Work
//! Variance and Cost Variance. Milestone (the mark) is a column of neither, written when asked for.

use crate::model::{Column, EarnedColumn, FieldTable, Figure, Project, ResourceType};

/// A column of the Tracking or Variance table, or the Milestone column: the ones the Entry
/// table's columns ([`Column`]) don't have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrackingColumn {
    ActualStart,
    ActualFinish,
    PercentComplete,
    ActualDuration,
    RemainingDuration,
    ActualCost,
    ActualWork,
    BaselineStart,
    BaselineFinish,
    StartVariance,
    FinishVariance,
    DurationVariance,
    WorkVariance,
    CostVariance,
    Milestone,
    /// The Critical Chain table's.
    Focused,
    Safe,
    /// The Earned Value table's.
    Earned(EarnedColumn),
    /// The Cost, Schedule, Work and Baseline tables'.
    Figure(Figure),
}

impl TrackingColumn {
    pub const ALL: [TrackingColumn; 30] = [
        TrackingColumn::ActualStart,
        TrackingColumn::ActualFinish,
        TrackingColumn::PercentComplete,
        TrackingColumn::ActualDuration,
        TrackingColumn::RemainingDuration,
        TrackingColumn::ActualCost,
        TrackingColumn::ActualWork,
        TrackingColumn::BaselineStart,
        TrackingColumn::BaselineFinish,
        TrackingColumn::StartVariance,
        TrackingColumn::FinishVariance,
        TrackingColumn::DurationVariance,
        TrackingColumn::WorkVariance,
        TrackingColumn::CostVariance,
        TrackingColumn::Milestone,
        TrackingColumn::Focused,
        TrackingColumn::Safe,
        TrackingColumn::Earned(EarnedColumn::Planned),
        TrackingColumn::Earned(EarnedColumn::Earned),
        TrackingColumn::Earned(EarnedColumn::Actual),
        TrackingColumn::Earned(EarnedColumn::ScheduleVariance),
        TrackingColumn::Earned(EarnedColumn::CostVariance),
        TrackingColumn::Earned(EarnedColumn::AtCompletion),
        TrackingColumn::Earned(EarnedColumn::Budget),
        TrackingColumn::Earned(EarnedColumn::VarianceAtCompletion),
        TrackingColumn::Earned(EarnedColumn::ScheduleVariancePercent),
        TrackingColumn::Earned(EarnedColumn::CostVariancePercent),
        TrackingColumn::Earned(EarnedColumn::ScheduleIndex),
        TrackingColumn::Earned(EarnedColumn::CostIndex),
        TrackingColumn::Earned(EarnedColumn::ToCompleteIndex),
    ];

    /// Its heading, as Microsoft Project names the field.
    pub fn name(self) -> &'static str {
        match self {
            TrackingColumn::ActualStart => "Actual Start",
            TrackingColumn::ActualFinish => "Actual Finish",
            TrackingColumn::PercentComplete => "% Complete",
            TrackingColumn::ActualDuration => "Actual Duration",
            TrackingColumn::RemainingDuration => "Remaining Duration",
            TrackingColumn::ActualCost => "Actual Cost",
            TrackingColumn::ActualWork => "Actual Work",
            TrackingColumn::BaselineStart => "Baseline Start",
            TrackingColumn::BaselineFinish => "Baseline Finish",
            TrackingColumn::StartVariance => "Start Variance",
            TrackingColumn::FinishVariance => "Finish Variance",
            TrackingColumn::DurationVariance => "Duration Variance",
            TrackingColumn::WorkVariance => "Work Variance",
            TrackingColumn::CostVariance => "Cost Variance",
            TrackingColumn::Milestone => "Milestone",
            TrackingColumn::Focused => "Focused Duration",
            TrackingColumn::Safe => "Safe Duration",
            TrackingColumn::Earned(c) => c.name(),
            TrackingColumn::Figure(f) => f.name(),
        }
    }

    /// From its heading, any case.
    pub fn from_name(text: &str) -> Option<TrackingColumn> {
        let t = text.trim();
        TrackingColumn::ALL.into_iter().chain(Figure::ALL.map(TrackingColumn::Figure)).find(|c| c.name().eq_ignore_ascii_case(t))
    }
}

/// A column a CSV export can write after ID and Task Name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetColumn {
    Entry(Column),
    Tracking(TrackingColumn),
}

impl SheetColumn {
    /// From its heading, any case.
    pub fn from_name(text: &str) -> Option<SheetColumn> {
        Column::from_name(text).map(SheetColumn::Entry).or_else(|| TrackingColumn::from_name(text).map(SheetColumn::Tracking))
    }

    /// Every one but the custom fields.
    pub fn all() -> impl Iterator<Item = SheetColumn> {
        let more = TrackingColumn::ALL.into_iter().chain(Figure::ALL.map(TrackingColumn::Figure));
        Column::ALL.into_iter().map(SheetColumn::Entry).chain(more.map(SheetColumn::Tracking))
    }

    pub fn name(self) -> &'static str {
        match self {
            SheetColumn::Entry(c) => c.name(),
            SheetColumn::Tracking(c) => c.name(),
        }
    }

    /// Whether a group's heading shows its tasks' total in it. A custom field's is its roll-up, or its
    /// formula where summaries use it.
    pub fn is_totalled(self, p: &Project) -> bool {
        match self {
            SheetColumn::Entry(Column::Custom(f)) => {
                p.rollup(f).is_some() || p.fields(FieldTable::Task).get(&f).is_some_and(|s| s.formula_on_summaries && !s.formula.is_empty())
            }
            SheetColumn::Entry(c) => matches!(c, Column::Duration | Column::Start | Column::Finish | Column::Work | Column::Cost),
            SheetColumn::Tracking(TrackingColumn::Figure(f)) => matches!(
                f,
                Figure::RemainingWork
                    | Figure::PercentWorkComplete
                    | Figure::RemainingCost
                    | Figure::BaselineDuration
                    | Figure::BaselineWork
                    | Figure::BaselineCost
            ),
            SheetColumn::Tracking(c) => !matches!(c, TrackingColumn::Milestone | TrackingColumn::Focused | TrackingColumn::Safe),
        }
    }

    /// Whether its cells are dates.
    pub fn is_date(self) -> bool {
        match self {
            SheetColumn::Entry(Column::Custom(f)) => f.kind().is_date(),
            SheetColumn::Entry(c) => matches!(c, Column::Start | Column::Finish | Column::Deadline),
            SheetColumn::Tracking(c) => matches!(
                c,
                TrackingColumn::ActualStart
                    | TrackingColumn::ActualFinish
                    | TrackingColumn::BaselineStart
                    | TrackingColumn::BaselineFinish
                    | TrackingColumn::Figure(Figure::LateStart | Figure::LateFinish)
            ),
        }
    }
}

/// A table of the task sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Table {
    #[default]
    Entry,
    Cost,
    Schedule,
    Summary,
    Tracking,
    Usage,
    Variance,
    Work,
    Baseline,
    EarnedValue,
    CriticalChain,
    /// One of the project's own, by its place among them; Entry's columns where there is none.
    Own(u8),
}

impl Table {
    pub const ALL: [Table; 11] = [
        Table::Entry,
        Table::Cost,
        Table::Schedule,
        Table::Summary,
        Table::Tracking,
        Table::Usage,
        Table::Variance,
        Table::Work,
        Table::Baseline,
        Table::EarnedValue,
        Table::CriticalChain,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Table::Entry => "Entry",
            Table::Cost => "Cost",
            Table::Schedule => "Schedule",
            Table::Summary => "Summary",
            Table::Usage => "Usage",
            Table::Work => "Work",
            Table::Baseline => "Baseline",
            Table::Tracking => "Tracking",
            Table::Variance => "Variance",
            Table::EarnedValue => "Earned Value",
            Table::CriticalChain => "Critical Chain",
            Table::Own(_) => "Own",
        }
    }

    /// Its name in `p`, whose own it may be.
    pub fn title(self, p: &Project) -> &str {
        match self {
            Table::Own(i) => p.saved_tables.get(usize::from(i)).map_or(Table::Entry.name(), |t| t.name.as_str()),
            t => t.name(),
        }
    }

    /// From its name in `p`, any case.
    pub fn named(text: &str, p: &Project) -> Option<Table> {
        let own = || p.saved_table(text).and_then(|i| u8::try_from(i).ok()).map(Table::Own);
        Table::from_name(text).or_else(own)
    }

    /// From its name, any case; never a project's own ([`Table::named`]).
    pub fn from_name(text: &str) -> Option<Table> {
        Table::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(text.trim()))
    }

    /// Its columns in a CSV, a text file or a workbook: those it shows, and all the usual ones
    /// ([`Column::IN_FILES`]) of the Entry table of a plan whose columns were never changed.
    pub fn file_columns(self, p: &Project) -> Vec<SheetColumn> {
        if self == Table::Entry && p.columns.is_default() {
            return Column::IN_FILES.into_iter().map(SheetColumn::Entry).collect();
        }
        self.columns(p)
    }

    /// Its columns after ID and Task Name, left to right: Entry's are the project's shown columns.
    pub fn columns(self, p: &Project) -> Vec<SheetColumn> {
        use TrackingColumn::{
            ActualCost, ActualDuration, ActualFinish, ActualStart, ActualWork, BaselineFinish, BaselineStart, CostVariance, DurationVariance,
            FinishVariance, PercentComplete, RemainingDuration, StartVariance, WorkVariance,
        };
        let entry = |list: &[Column]| list.iter().map(|c| SheetColumn::Entry(*c)).collect::<Vec<_>>();
        let more = |list: &[TrackingColumn]| list.iter().map(|c| SheetColumn::Tracking(*c)).collect::<Vec<_>>();
        let figures = |list: &[Figure]| list.iter().map(|f| SheetColumn::Tracking(TrackingColumn::Figure(*f))).collect::<Vec<_>>();
        // Only in a plan with one.
        let budget = |kind, f| if p.budget(kind).is_some() { figures(&[f]) } else { Vec::new() };
        let saved = |kind, f| if p.baseline_budget(kind).is_some() { figures(&[f]) } else { Vec::new() };
        match self {
            Table::Cost => [
                entry(&[Column::FixedCost, Column::Cost]),
                figures(&[Figure::BaselineCost]),
                more(&[CostVariance, ActualCost]),
                figures(&[Figure::RemainingCost]),
                budget(ResourceType::Cost, Figure::BudgetCost),
                saved(ResourceType::Cost, Figure::BaselineBudgetCost),
            ]
            .concat(),
            Table::Schedule => {
                [entry(&[Column::Start, Column::Finish]), figures(&[Figure::LateStart, Figure::LateFinish, Figure::FreeSlack, Figure::TotalSlack])]
                    .concat()
            }
            Table::Summary => {
                [entry(&[Column::Duration, Column::Start, Column::Finish]), more(&[PercentComplete]), entry(&[Column::Cost, Column::Work])].concat()
            }
            Table::Usage => entry(&[Column::Work, Column::Duration, Column::Start, Column::Finish]),
            Table::Work => [
                entry(&[Column::Work]),
                figures(&[Figure::BaselineWork]),
                more(&[WorkVariance, ActualWork]),
                figures(&[Figure::RemainingWork, Figure::PercentWorkComplete]),
                budget(ResourceType::Work, Figure::BudgetWork),
                saved(ResourceType::Work, Figure::BaselineBudgetWork),
            ]
            .concat(),
            Table::Baseline => {
                [figures(&[Figure::BaselineDuration]), more(&[BaselineStart, BaselineFinish]), figures(&[Figure::BaselineWork, Figure::BaselineCost])]
                    .concat()
            }
            Table::Entry => p.columns.shown().iter().map(|c| SheetColumn::Entry(*c)).collect(),
            Table::Own(i) => match p.saved_tables.get(usize::from(i)) {
                Some(t) => t.columns.iter().filter_map(|c| SheetColumn::from_name(c)).collect(),
                None => Table::Entry.columns(p),
            },
            Table::Tracking => [ActualStart, ActualFinish, PercentComplete, ActualDuration, RemainingDuration, ActualCost, ActualWork]
                .into_iter()
                .map(SheetColumn::Tracking)
                .collect(),
            Table::CriticalChain => [
                entry(&[Column::Duration]),
                more(&[TrackingColumn::Focused, TrackingColumn::Safe]),
                figures(&[Figure::BufferSize, Figure::BufferUsed, Figure::BufferUsedPercent, Figure::ChainComplete, Figure::BufferZone]),
            ]
            .concat(),
            Table::EarnedValue => EarnedColumn::ALL.map(|c| SheetColumn::Tracking(TrackingColumn::Earned(c))).to_vec(),
            Table::Variance => [SheetColumn::Entry(Column::Start), SheetColumn::Entry(Column::Finish)]
                .into_iter()
                .chain(
                    [BaselineStart, BaselineFinish, StartVariance, FinishVariance, DurationVariance, WorkVariance, CostVariance]
                        .into_iter()
                        .map(SheetColumn::Tracking),
                )
                .collect(),
        }
    }
}
