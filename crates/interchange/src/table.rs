//! The task sheet's tables, as Microsoft Project's View › Tables: Entry (the column chooser's
//! columns), Tracking and Variance. A CSV export writes one table's columns
//! ([`crate::export_csv`]), and the CSV import reads every column of all three.
//!
//! The Tracking table is Project's: Actual Start, Actual Finish, % Complete, Actual Duration,
//! Remaining Duration, Actual Cost and Actual Work. The Variance table: Start, Finish, Baseline
//! Start, Baseline Finish, Start Variance and Finish Variance, with Duration Variance, Work
//! Variance and Cost Variance. Milestone (the mark) is a column of neither, written when asked for.

use crate::model::{Column, Project};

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
}

impl TrackingColumn {
    pub const ALL: [TrackingColumn; 15] = [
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
        }
    }

    /// From its heading, any case.
    pub fn from_name(text: &str) -> Option<TrackingColumn> {
        let t = text.trim();
        TrackingColumn::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(t))
    }
}

/// A column a CSV export can write after ID and Task Name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetColumn {
    Entry(Column),
    Tracking(TrackingColumn),
}

impl SheetColumn {
    pub fn name(self) -> &'static str {
        match self {
            SheetColumn::Entry(c) => c.name(),
            SheetColumn::Tracking(c) => c.name(),
        }
    }
}

/// A table of the task sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Table {
    #[default]
    Entry,
    Tracking,
    Variance,
}

impl Table {
    pub const ALL: [Table; 3] = [Table::Entry, Table::Tracking, Table::Variance];

    pub fn name(self) -> &'static str {
        match self {
            Table::Entry => "Entry",
            Table::Tracking => "Tracking",
            Table::Variance => "Variance",
        }
    }

    /// From its name, any case.
    pub fn from_name(text: &str) -> Option<Table> {
        Table::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(text.trim()))
    }

    /// Its columns after ID and Task Name, left to right: Entry's are the project's shown columns.
    pub fn columns(self, p: &Project) -> Vec<SheetColumn> {
        use TrackingColumn::*;
        match self {
            Table::Entry => p.columns.shown().iter().map(|c| SheetColumn::Entry(*c)).collect(),
            Table::Tracking => [ActualStart, ActualFinish, PercentComplete, ActualDuration, RemainingDuration, ActualCost, ActualWork]
                .into_iter()
                .map(SheetColumn::Tracking)
                .collect(),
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
