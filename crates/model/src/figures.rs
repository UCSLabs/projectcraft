//! The columns of Microsoft Project's Cost, Schedule, Work and Baseline tables that are worked out
//! and never typed: a task's, and a resource's over all its assignments.

use std::collections::BTreeMap;

use crate::{Amounts, DurationUnit, Project, ResourceId, ResourceType, Schedule, SheetText, duration_text, quantity_text};

/// A worked-out column of the task sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Figure {
    LateStart,
    LateFinish,
    FreeSlack,
    TotalSlack,
    RemainingWork,
    PercentWorkComplete,
    RemainingCost,
    BaselineDuration,
    BaselineWork,
    BaselineCost,
    /// The whole project's only: its budget resources'.
    BudgetWork,
    BudgetCost,
    /// The same as Baseline (slot 0) saved them.
    BaselineBudgetWork,
    BaselineBudgetCost,
    /// A buffer's, while the critical chain is on.
    BufferSize,
    BufferUsed,
    BufferUsedPercent,
    ChainComplete,
    BufferZone,
}

impl Figure {
    pub const ALL: [Figure; 19] = [
        Figure::LateStart,
        Figure::LateFinish,
        Figure::FreeSlack,
        Figure::TotalSlack,
        Figure::RemainingWork,
        Figure::PercentWorkComplete,
        Figure::RemainingCost,
        Figure::BaselineDuration,
        Figure::BaselineWork,
        Figure::BaselineCost,
        Figure::BudgetWork,
        Figure::BudgetCost,
        Figure::BaselineBudgetWork,
        Figure::BaselineBudgetCost,
        Figure::BufferSize,
        Figure::BufferUsed,
        Figure::BufferUsedPercent,
        Figure::ChainComplete,
        Figure::BufferZone,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Figure::LateStart => "Late Start",
            Figure::LateFinish => "Late Finish",
            Figure::FreeSlack => "Free Slack",
            Figure::TotalSlack => "Total Slack",
            Figure::RemainingWork => "Remaining Work",
            Figure::PercentWorkComplete => "% Work Complete",
            Figure::RemainingCost => "Remaining Cost",
            Figure::BaselineDuration => "Baseline Duration",
            Figure::BaselineWork => "Baseline Work",
            Figure::BaselineCost => "Baseline Cost",
            Figure::BudgetWork => "Budget Work",
            Figure::BudgetCost => "Budget Cost",
            Figure::BaselineBudgetWork => "Baseline Budget Work",
            Figure::BaselineBudgetCost => "Baseline Budget Cost",
            Figure::BufferSize => "Buffer Size",
            Figure::BufferUsed => "Buffer Used",
            Figure::BufferUsedPercent => "Buffer Used %",
            Figure::ChainComplete => "Chain Complete %",
            Figure::BufferZone => "Buffer Zone",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Figure::LateStart => "The latest it can start without the project finishing late",
            Figure::LateFinish => "The latest it can finish without the project finishing late",
            Figure::FreeSlack => "How far it can slip before it moves another task",
            Figure::TotalSlack => "How far it can slip before the project finishes late",
            Figure::RemainingWork | Figure::PercentWorkComplete => "Worked out from the work and % complete",
            Figure::RemainingCost => "The cost less the actual cost",
            Figure::BudgetWork | Figure::BudgetCost => "The budget resources' amounts, on the project summary row",
            Figure::BaselineBudgetWork | Figure::BaselineBudgetCost => "The budgets as the baseline of the whole project saved them",
            Figure::BufferSize => "What the buffer was when the critical chain was turned on",
            Figure::BufferUsed | Figure::BufferUsedPercent => "How much of the buffer its chain has used",
            Figure::ChainComplete => "How much of the chain the buffer protects is done",
            Figure::BufferZone => "Green, yellow or red on the fever chart: the buffer used against the chain done",
            Figure::BaselineDuration | Figure::BaselineWork | Figure::BaselineCost => {
                "From the baseline: Project › Set Baseline… saves one; blank without it"
            }
        }
    }

    /// An amount of money.
    pub fn is_money(self) -> bool {
        matches!(self, Figure::RemainingCost | Figure::BaselineCost | Figure::BudgetCost | Figure::BaselineBudgetCost)
    }
}

/// Whole percent of `all` that is `done`; 100 only when all of it is.
pub fn percent_of(done: i64, all: i64) -> i64 {
    if all <= 0 {
        return 0;
    }
    let p = i64::try_from(crate::div_half_even(i128::from(done).saturating_mul(100), i128::from(all))).unwrap_or(0);
    if done < all { p.clamp(0, 99) } else { 100 }
}

impl SheetText<'_> {
    /// A worked-out cell of a row (0-based), or of the whole project; empty where there is none.
    pub fn figure(&self, row: Option<usize>, figure: Figure) -> String {
        let p = self.project();
        let task = row.and_then(|row| p.tasks.get(row));
        let d = match row {
            Some(_) => task.and_then(|t| self.dates(t.id)),
            None => self.whole(),
        };
        let base = task.and_then(|t| t.baselines.iter().find(|b| b.slot == 0));
        let own = match (row, task) {
            (Some(row), Some(t)) if !self.is_summary(row) => t.duration_unit,
            _ => DurationUnit::Days,
        };
        let span = |n: i64, unit| duration_text(n, unit, &p.options);
        let buffer = || task.filter(|t| t.chain.buffer.is_some()).map(|t| t.id);
        let stands = || self.buffer(buffer()?);
        let text = match figure {
            Figure::LateStart => d.map(|d| d.late_start.to_string()),
            Figure::LateFinish => d.map(|d| d.late_finish.to_string()),
            Figure::FreeSlack => d.map(|d| span(d.free_slack, own)),
            Figure::TotalSlack => d.map(|d| span(d.slack, own)),
            Figure::RemainingWork => d.map(|d| span(d.amounts.remaining_work, p.options.work_unit)),
            Figure::PercentWorkComplete => d.map(|d| format!("{}%", percent_of(d.amounts.actual_work, d.amounts.work))),
            Figure::RemainingCost => d.map(|d| p.currency.format(d.amounts.remaining_cost)),
            Figure::BaselineDuration => base.map(|b| span(b.duration, own)),
            Figure::BaselineWork => base.map(|b| span(b.work, p.options.work_unit)),
            Figure::BaselineCost => base.map(|b| p.currency.format(b.cost)),
            Figure::BudgetWork => p.budget(ResourceType::Work).filter(|_| row.is_none()).map(|n| span(n, p.options.work_unit)),
            Figure::BudgetCost => p.budget(ResourceType::Cost).filter(|_| row.is_none()).map(|n| p.currency.format(n)),
            Figure::BaselineBudgetWork => p.baseline_budget(ResourceType::Work).filter(|_| row.is_none()).map(|n| span(n, p.options.work_unit)),
            Figure::BaselineBudgetCost => p.baseline_budget(ResourceType::Cost).filter(|_| row.is_none()).map(|n| p.currency.format(n)),
            Figure::BufferSize => buffer().and_then(|id| p.buffer_of(id)).map(|b| span(b.size, own)),
            Figure::BufferUsed => stands().map(|b| span(b.minutes, own)),
            Figure::BufferUsedPercent => stands().map(|b| format!("{}%", b.used)),
            Figure::ChainComplete => stands().map(|b| format!("{}%", b.complete)),
            Figure::BufferZone => stands().map(|b| b.zone.name().to_owned()),
        };
        text.unwrap_or_default()
    }
}

/// A worked-out column of the Resource Sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceFigure {
    PercentWorkComplete,
    Work,
    OvertimeWork,
    BaselineWork,
    WorkVariance,
    ActualWork,
    RemainingWork,
    Cost,
    BaselineCost,
    CostVariance,
    ActualCost,
    RemainingCost,
    BudgetWork,
    BudgetCost,
    /// The same as Baseline (slot 0) saved them.
    BaselineBudgetWork,
    BaselineBudgetCost,
}

impl ResourceFigure {
    pub const ALL: [ResourceFigure; 16] = [
        ResourceFigure::PercentWorkComplete,
        ResourceFigure::Work,
        ResourceFigure::OvertimeWork,
        ResourceFigure::BaselineWork,
        ResourceFigure::WorkVariance,
        ResourceFigure::ActualWork,
        ResourceFigure::RemainingWork,
        ResourceFigure::Cost,
        ResourceFigure::BaselineCost,
        ResourceFigure::CostVariance,
        ResourceFigure::ActualCost,
        ResourceFigure::RemainingCost,
        ResourceFigure::BudgetWork,
        ResourceFigure::BudgetCost,
        ResourceFigure::BaselineBudgetWork,
        ResourceFigure::BaselineBudgetCost,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ResourceFigure::PercentWorkComplete => "% Complete",
            ResourceFigure::Work => "Work",
            ResourceFigure::OvertimeWork => "Overtime",
            ResourceFigure::BaselineWork => "Baseline Work",
            ResourceFigure::WorkVariance => "Work Variance",
            ResourceFigure::ActualWork => "Actual Work",
            ResourceFigure::RemainingWork => "Remaining Work",
            ResourceFigure::Cost => "Cost",
            ResourceFigure::BaselineCost => "Baseline Cost",
            ResourceFigure::CostVariance => "Cost Variance",
            ResourceFigure::ActualCost => "Actual Cost",
            ResourceFigure::RemainingCost => "Remaining Cost",
            ResourceFigure::BudgetWork => "Budget Work",
            ResourceFigure::BudgetCost => "Budget Cost",
            ResourceFigure::BaselineBudgetWork => "Baseline Budget Work",
            ResourceFigure::BaselineBudgetCost => "Baseline Budget Cost",
        }
    }
}

/// A resource's work and cost over all its assignments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResourceTotals {
    pub amounts: Amounts,
    pub overtime: i64,
    /// Work and cost of its assignments' Baseline (slot 0); none when none of them is in it.
    pub baseline: Option<(i64, i64)>,
}

impl ResourceTotals {
    /// A cell as shown: work in hours, or a material's quantity with its label; empty for a cost
    /// resource's work, and for a variance without a baseline.
    pub fn text(&self, p: &Project, id: ResourceId, figure: ResourceFigure) -> String {
        let Ok(r) = p.resource(id) else { return String::new() };
        let a = &self.amounts;
        let money = |n: i64| Some(p.currency.format(n));
        let work = |n: i64| match r.kind {
            ResourceType::Work => Some(duration_text(n, p.options.work_unit, &p.options)),
            ResourceType::Material => Some(format!("{} {}", quantity_text(n), r.material_label).trim_end().to_owned()),
            ResourceType::Cost => None,
        };
        let saved = r.details.budget_baselines.get(&0);
        let text = match figure {
            ResourceFigure::PercentWorkComplete => (r.kind != ResourceType::Cost).then(|| format!("{}%", percent_of(a.actual_work, a.work))),
            ResourceFigure::Work => work(a.work),
            ResourceFigure::OvertimeWork => work(self.overtime).filter(|_| r.kind == ResourceType::Work),
            ResourceFigure::BaselineWork => self.baseline.and_then(|b| work(b.0)),
            ResourceFigure::WorkVariance => self.baseline.and_then(|b| work(a.work.saturating_sub(b.0))),
            ResourceFigure::ActualWork => work(a.actual_work),
            ResourceFigure::RemainingWork => work(a.remaining_work),
            ResourceFigure::Cost => money(a.cost),
            ResourceFigure::BaselineCost => self.baseline.and_then(|b| money(b.1)),
            ResourceFigure::CostVariance => self.baseline.and_then(|b| money(a.cost.saturating_sub(b.1))),
            ResourceFigure::ActualCost => money(a.actual_cost),
            ResourceFigure::RemainingCost => money(a.remaining_cost),
            ResourceFigure::BudgetWork => work(r.details.budget_amount).filter(|_| r.details.budget),
            ResourceFigure::BudgetCost => money(r.details.budget_amount).filter(|_| r.details.budget && r.kind == ResourceType::Cost),
            ResourceFigure::BaselineBudgetWork => saved.and_then(|b| work(b.amount)),
            ResourceFigure::BaselineBudgetCost => saved.filter(|_| r.kind == ResourceType::Cost).and_then(|b| money(b.amount)),
        };
        text.unwrap_or_default()
    }
}

impl Project {
    /// A budget resource's amount as shown and typed: `100h`, `5 tons`, `£500.00`.
    pub fn budget_text(&self, r: &crate::Resource) -> String {
        let figure = if r.kind == ResourceType::Cost { ResourceFigure::BudgetCost } else { ResourceFigure::BudgetWork };
        ResourceTotals::default().text(self, r.id, figure)
    }

    /// Part of a budget resource's budget, in what it counts, as shown and typed.
    pub fn budget_part_text(&self, r: &crate::Resource, amount: i64) -> String {
        match r.kind {
            ResourceType::Work => duration_text(amount, self.options.work_unit, &self.options),
            ResourceType::Material => format!("{} {}", quantity_text(amount), r.material_label).trim_end().to_owned(),
            ResourceType::Cost => self.currency.format(amount),
        }
    }

    /// The budget of all its budget resources of `kind`; none when it has none of them.
    pub fn budget(&self, kind: ResourceType) -> Option<i64> {
        self.resources.iter().filter(|r| r.details.budget && r.kind == kind).map(|r| r.details.budget_amount).reduce(i64::saturating_add)
    }

    /// The same as Baseline (slot 0) saved it.
    pub fn baseline_budget(&self, kind: ResourceType) -> Option<i64> {
        let saved = self.resources.iter().filter(|r| r.kind == kind).filter_map(|r| r.details.budget_baselines.get(&0));
        saved.map(|b| b.amount).reduce(i64::saturating_add)
    }

    /// Every resource's totals. An inactive task's assignments count for nothing.
    pub fn resource_totals(&self, s: &Schedule) -> BTreeMap<ResourceId, ResourceTotals> {
        let mut out: BTreeMap<ResourceId, ResourceTotals> = self.resources.iter().map(|r| (r.id, ResourceTotals::default())).collect();
        for a in &self.assignments {
            let Some(t) = out.get_mut(&a.resource) else { continue };
            if s.tasks.get(&a.task).is_some_and(|d| d.inactive) {
                continue;
            }
            if let Some(am) = s.assignment_amounts.get(&(a.task, a.resource)) {
                t.amounts.add(am);
            }
            t.overtime = t.overtime.saturating_add(a.overtime);
            if let Some(b) = a.baselines.iter().find(|b| b.slot == 0) {
                let (work, cost) = t.baseline.unwrap_or_default();
                t.baseline = Some((work.saturating_add(b.work), cost.saturating_add(b.cost)));
            }
        }
        out
    }
}

/// The project as a whole, as Microsoft Project's Project Statistics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statistics {
    /// Start, Finish, Duration, Work and Cost, each with its Current, Baseline, Variance, Actual and
    /// Remaining as shown; empty where there is none.
    pub rows: Vec<(&'static str, [String; 5])>,
    pub duration_percent: u8,
    pub work_percent: i64,
}

impl Project {
    /// The project's figures over `s`, its schedule; `None` with no tasks that count.
    pub fn statistics(&self, s: &Schedule) -> Option<Statistics> {
        let d = s.project?;
        let duration = d.actual_duration.saturating_add(d.remaining_duration);
        // Baseline (slot 0): the topmost task of each branch that has one, as its work and cost take
        // in its subtasks'.
        let outline = crate::Outline::of(self);
        let mut skip = 0usize;
        let mut base: Option<(crate::Moment, crate::Moment, i64, i64)> = None;
        for (row, t) in self.tasks.iter().enumerate() {
            let Some(b) = t.baselines.iter().find(|b| b.slot == 0).filter(|_| row >= skip) else { continue };
            skip = outline.subtree_end(row);
            let (from, to, work, cost) = base.unwrap_or((b.start, b.finish, 0, 0));
            base = Some((from.min(b.start), to.max(b.finish), work.saturating_add(b.work), cost.saturating_add(b.cost)));
        }
        let span = |from: crate::Moment, to: crate::Moment| {
            let count = |m| crate::resource_calendar::count_to(&self.calendar, from.date.min(to.date), m);
            count(to).saturating_sub(count(from))
        };
        let days = |n: i64| duration_text(n, DurationUnit::Days, &self.options);
        let hours = |n: i64| duration_text(n, self.options.work_unit, &self.options);
        let money = |n: i64| self.currency.format(n);
        let date = |m: Option<crate::Moment>| m.map_or_else(String::new, |m| m.date.to_string());
        let a = &d.amounts;
        let planned = |f: &dyn Fn((crate::Moment, crate::Moment, i64, i64)) -> String| base.map_or_else(String::new, f);
        let none = String::new;
        let rows = vec![
            ("Start", [d.start.to_string(), date(base.map(|b| b.0)), planned(&|b| days(span(b.0, d.start_at))), date(d.actual_start), none()]),
            ("Finish", [d.finish.to_string(), date(base.map(|b| b.1)), planned(&|b| days(span(b.1, d.finish_at))), date(d.actual_finish), none()]),
            (
                "Duration",
                [
                    days(duration),
                    planned(&|b| days(span(b.0, b.1))),
                    planned(&|b| days(duration.saturating_sub(span(b.0, b.1)))),
                    days(d.actual_duration),
                    days(d.remaining_duration),
                ],
            ),
            (
                "Work",
                [
                    hours(a.work),
                    planned(&|b| hours(b.2)),
                    planned(&|b| hours(a.work.saturating_sub(b.2))),
                    hours(a.actual_work),
                    hours(a.remaining_work),
                ],
            ),
            (
                "Cost",
                [
                    money(a.cost),
                    planned(&|b| money(b.3)),
                    planned(&|b| money(a.cost.saturating_sub(b.3))),
                    money(a.actual_cost),
                    money(a.remaining_cost),
                ],
            ),
        ];
        Some(Statistics { rows, duration_percent: d.percent_complete, work_percent: percent_of(a.actual_work, a.work) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LinkKind, TaskId, Units};

    const D: i64 = 480;

    fn plan(days: &[i64]) -> (Project, Vec<TaskId>) {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let ids = days.iter().enumerate().map(|(i, d)| p.add_task(format!("T{i}"), d * D).unwrap()).collect();
        (p, ids)
    }

    fn link(p: &mut Project, pred: TaskId, to: TaskId, kind: LinkKind, lag: i64) {
        p.task_mut(to).unwrap().preds.push(crate::Link { pred, kind, lag, lag_unit: DurationUnit::Days });
    }

    fn free(p: &Project, id: TaskId) -> (i64, i64) {
        let d = crate::schedule(p).unwrap().tasks[&id];
        (d.free_slack / D, d.slack / D)
    }

    #[test]
    fn free_slack_stops_at_the_next_task_and_total_slack_at_the_project_finish() {
        // T0 (1d) and T1 (3d) both lead to T2 (1d); T3 is 10 days long and stands alone.
        let (mut p, t) = plan(&[1, 3, 1, 10]);
        link(&mut p, t[0], t[2], LinkKind::FS, 0);
        link(&mut p, t[1], t[2], LinkKind::FS, 0);
        assert_eq!(t.iter().map(|id| free(&p, *id)).collect::<Vec<_>>(), [(2, 8), (0, 6), (6, 6), (0, 0)]);
    }

    #[test]
    fn free_slack_counts_a_lag_and_each_link_kind() {
        for (kind, lag, want) in [(LinkKind::FS, D, 1), (LinkKind::SS, 0, 3), (LinkKind::FF, 0, 3), (LinkKind::SF, 0, 4)] {
            // T1 (4d) holds T2 (1d) back; T0 (1d) leads to T2 by `kind`.
            let (mut p, t) = plan(&[1, 3, 1, 10]);
            link(&mut p, t[1], t[2], LinkKind::FS, 0);
            link(&mut p, t[0], t[2], kind, lag);
            assert_eq!(free(&p, t[0]).0, want, "{kind:?} + {lag}");
        }
    }

    #[test]
    fn a_link_from_a_summary_holds_its_subtasks_too() {
        let (mut p, t) = plan(&[1, 2, 1, 1, 10]);
        for id in &t[1..3] {
            p.task_mut(*id).unwrap().outline_level = 2;
        }
        link(&mut p, t[0], t[3], LinkKind::FS, 0);
        // T1 (2d) and T2 (1d) sit in T0, which T3 follows.
        assert_eq!((free(&p, t[1]).0, free(&p, t[2]).0, free(&p, t[0]).0), (0, 1, 0));
    }

    #[test]
    fn project_statistics_compare_the_plan_with_its_baseline() {
        let (mut p, t) = plan(&[2, 3]);
        assert_eq!(
            Project::new("t", "2026-01-05".parse().unwrap()).statistics(&crate::schedule(&Project::new("t", "2026-01-05".parse().unwrap())).unwrap()),
            None
        );
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t[1], ann, Some(Units::Work(10_000))).unwrap();
        let s = crate::schedule(&p).unwrap();
        assert_eq!(p.statistics(&s).unwrap().rows[2].1, ["3d", "", "", "0d", "3d"].map(String::from));
        p.set_baseline(&s, 0, None, None).unwrap();
        p.set_duration(t[1], 5 * D, DurationUnit::Days).unwrap();
        let st = p.statistics(&crate::schedule(&p).unwrap()).unwrap();
        assert_eq!(st.rows[1].1, ["2026-01-09", "2026-01-07", "2d", "", ""].map(String::from));
        assert_eq!(st.rows[2].1, ["5d", "3d", "2d", "0d", "5d"].map(String::from));
        assert_eq!(st.rows[3].1, ["40h", "24h", "16h", "0h", "40h"].map(String::from));
    }

    #[test]
    fn resource_totals_add_up_its_assignments() {
        let (mut p, t) = plan(&[2, 1]);
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let sand = p.add_resource(Some("Sand"), ResourceType::Material, None).unwrap();
        for id in &t {
            p.assign(*id, ann, Some(Units::Work(10_000))).unwrap();
        }
        p.assign(t[0], sand, Some(Units::Fixed(250))).unwrap();
        let text = |p: &Project, id, f| p.resource_totals(&crate::schedule(p).unwrap())[&id].text(p, id, f);
        assert_eq!(text(&p, ann, ResourceFigure::Work), "24h");
        assert_eq!(text(&p, sand, ResourceFigure::Work), "2.5");
        assert_eq!(text(&p, ann, ResourceFigure::BaselineWork), "");
        p.task_mut(t[1]).unwrap().inactive = true;
        assert_eq!(text(&p, ann, ResourceFigure::Work), "16h", "an inactive task's work isn't counted");
    }
}
