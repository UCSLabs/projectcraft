//! What can be printed besides the task sheet: the Resource Sheet, the Calendar, and reports, each
//! a page or more of figures, bars and tables. Every figure is the one the program's own tables
//! show; nothing is worked out here but the length of a bar.

use crate::csv_export::Cells;
use crate::curves::{Curve, Curves};
use crate::model::{
    Align, Amounts, Column, Date, DateFormat, DayFigure, EarnedColumn, Figure, ModelError, Project, ResourceFigure, ResourceType, Schedule,
    duration_text,
};
use crate::page::{Page, Rgb, text_width};
use crate::print::{BAR, CRITICAL, DIM, HEADING, INK, Place, Printed, RULE, SHADE, SIZE, SUMMARY, WHITE, cell, sheet, whole};
use crate::table::{SheetColumn, TrackingColumn};

/// What to print.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Printout {
    /// The task sheet and its bars.
    #[default]
    Tasks,
    Resources,
    Calendar,
    NetworkDiagram,
    TeamPlanner,
    TaskUsage,
    ResourceUsage,
    ResourceGraph,
    ProjectOverview,
    Burndown,
    WorkOverview,
    CostOverview,
    UpcomingTasks,
    ResourceOverview,
    OverallocatedResources,
    CashFlow,
    CostOverruns,
    EarnedValue,
    ResourceCosts,
    TaskCosts,
    CriticalTasks,
    LateTasks,
    SlippingTasks,
    Milestones,
}

impl Printout {
    pub const ALL: [Printout; 24] = [
        Printout::Tasks,
        Printout::Resources,
        Printout::Calendar,
        Printout::NetworkDiagram,
        Printout::TeamPlanner,
        Printout::TaskUsage,
        Printout::ResourceUsage,
        Printout::ResourceGraph,
        Printout::ProjectOverview,
        Printout::Burndown,
        Printout::WorkOverview,
        Printout::CostOverview,
        Printout::UpcomingTasks,
        Printout::ResourceOverview,
        Printout::OverallocatedResources,
        Printout::CashFlow,
        Printout::CostOverruns,
        Printout::EarnedValue,
        Printout::ResourceCosts,
        Printout::TaskCosts,
        Printout::CriticalTasks,
        Printout::LateTasks,
        Printout::SlippingTasks,
        Printout::Milestones,
    ];
    pub const NAMES: [&'static str; 24] = [
        "Task Sheet",
        "Resource Sheet",
        "Calendar",
        "Network Diagram",
        "Team Planner",
        "Task Usage",
        "Resource Usage",
        "Resource Graph",
        "Project Overview",
        "Burndown",
        "Work Overview",
        "Cost Overview",
        "Upcoming Tasks",
        "Resource Overview",
        "Overallocated Resources",
        "Cash Flow",
        "Cost Overruns",
        "Earned Value",
        "Resource Cost Overview",
        "Task Cost Overview",
        "Critical Tasks",
        "Late Tasks",
        "Slipping Tasks",
        "Milestones",
    ];

    pub fn name(self) -> &'static str {
        Printout::ALL.iter().position(|t| *t == self).and_then(|i| Printout::NAMES.get(i)).copied().unwrap_or("Task Sheet")
    }

    pub fn from_name(text: &str) -> Result<Printout, ModelError> {
        let found = Printout::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(text.trim()));
        found.ok_or_else(|| ModelError::Invalid(format!("what to print is one of {}", Printout::NAMES.join(", "))))
    }

    /// Whether it is a report, not a view of the plan.
    pub fn is_report(self) -> bool {
        self.menu().is_some()
    }

    /// The reports' menus, as Microsoft Project groups its own.
    pub const MENUS: [&'static str; 4] = ["Dashboards", "Resources", "Costs", "In Progress"];

    /// The menu a report is on; none for a view of the plan.
    pub fn menu(self) -> Option<&'static str> {
        use Printout::*;
        match self {
            Tasks | Resources | Calendar | NetworkDiagram | TeamPlanner | TaskUsage | ResourceUsage | ResourceGraph => None,
            ProjectOverview | Burndown | WorkOverview | CostOverview | UpcomingTasks => Some("Dashboards"),
            ResourceOverview | OverallocatedResources => Some("Resources"),
            CashFlow | CostOverruns | EarnedValue | ResourceCosts | TaskCosts => Some("Costs"),
            CriticalTasks | LateTasks | SlippingTasks | Milestones => Some("In Progress"),
        }
    }
}

/// A task's path and the parts of it to colour the bars by; none for the usual colours.
pub type PathShown<'a> = Option<(&'a crate::model::TaskPath, crate::model::PathParts)>;

/// The pages of `what`, scaled or fitted as the page setup says; the task sheet's with `columns`,
/// its bars coloured by `path`.
pub fn pages(
    p: &Project,
    schedule: Option<&Schedule>,
    what: Printout,
    columns: &[SheetColumn],
    figures: &[DayFigure],
    format: DateFormat,
    path: PathShown,
) -> Printed {
    let mut p = std::borrow::Cow::Borrowed(p);
    let dates = schedule.and_then(|s| s.project.as_ref()).map_or((p.start, p.start), |d| (d.start, d.finish));
    let status = p.status_date.map_or_else(String::new, |d| format!("Status date {}", format.text(d)));
    let dates = [("[Start]", format.text(dates.0)), ("[Finish]", format.text(dates.1)), ("[Status Date]", status)];
    let dated = |t: &String| dates.iter().any(|(code, _)| t.contains(code));
    if p.page_text.header.iter().chain(&p.page_text.footer).any(dated) {
        // The same on every page, so once.
        let text = &mut p.to_mut().page_text;
        for t in text.header.iter_mut().chain(&mut text.footer) {
            for (code, date) in &dates {
                *t = t.replace(code, date);
            }
        }
    }
    let made_by = [("[Author]", &p.properties.author), ("[Manager]", &p.properties.manager), ("[Company]", &p.properties.company)];
    let made_by = made_by.map(|(code, text)| (code, text.clone()));
    if p.page_text.header.iter().chain(&p.page_text.footer).any(|t| made_by.iter().any(|(code, _)| t.contains(code))) {
        let text = &mut p.to_mut().page_text;
        for t in text.header.iter_mut().chain(&mut text.footer) {
            for (code, name) in &made_by {
                *t = t.replace(code, name);
            }
        }
    }
    let Some(most) = p.page.fit.map(usize::from) else { return scaled(&p, schedule, what, columns, figures, format, path) };
    let mut p = p.into_owned();
    p.page.fit = None;
    p.page.scale = 100;
    let whole = scaled(&p, schedule, what, columns, figures, format, path);
    if whole.pages.len() <= most {
        return whole;
    }
    // The largest that does it, halving what is left to try.
    let (mut low, mut high) = (crate::model::PageSetup::MIN_SCALE, 100u8);
    p.page.scale = low;
    let mut best = scaled(&p, schedule, what, columns, figures, format, path);
    if best.pages.len() > most {
        best.left_off.push(format!("everything on {most} pages"));
        return best;
    }
    while high.saturating_sub(low) > 1 {
        let middle = low.saturating_add(high.saturating_sub(low) / 2);
        p.page.scale = middle;
        let next = scaled(&p, schedule, what, columns, figures, format, path);
        if next.pages.len() <= most {
            (low, best) = (middle, next);
        } else {
            high = middle;
        }
    }
    best
}

fn scaled(
    p: &Project,
    schedule: Option<&Schedule>,
    what: Printout,
    columns: &[SheetColumn],
    figures: &[DayFigure],
    format: DateFormat,
    path: PathShown,
) -> Printed {
    let mut out = laid_out(p, schedule, what, columns, figures, format, path);
    let k = p.page.factor();
    if p.page.scale != 100 {
        out.pages.iter_mut().for_each(|page| page.scale(k));
    }
    out
}

fn laid_out(
    p: &Project,
    schedule: Option<&Schedule>,
    what: Printout,
    columns: &[SheetColumn],
    figures: &[DayFigure],
    format: DateFormat,
    path: PathShown,
) -> Printed {
    let blocks = match (what, schedule) {
        (Printout::Tasks, _) => return sheet(p, schedule, columns, format, path),
        (Printout::Resources, _) => {
            let (headings, rows) = resources(p, schedule);
            vec![Block::table("", &headings, &[6, 7, 8, 9, 10, 11], rows)]
        }
        (_, None) => vec![Block::Note("The plan can't be scheduled, so there are no dates or totals to print.".to_owned())],
        (Printout::Calendar, Some(s)) => return calendar(p, s),
        (Printout::NetworkDiagram, Some(s)) => return crate::views::network(p, s, format),
        (Printout::TeamPlanner, Some(s)) => return crate::views::team(p, s, format),
        (Printout::TaskUsage | Printout::ResourceUsage, Some(s)) => {
            return crate::usage_print::usage(p, s, what == Printout::TaskUsage, what.name(), figures);
        }
        (Printout::ResourceGraph, Some(s)) => return crate::usage_print::graph(p, s, what.name()),
        (_, Some(s)) => Report { p, s, cells: Cells::dated(p, schedule, format) }.blocks(what),
    };
    flow(p, what.name(), &blocks)
}

/// The Resource Sheet's headings and rows, with each resource's work and cost.
pub(crate) fn resources(p: &Project, schedule: Option<&Schedule>) -> ([&'static str; 12], Vec<Vec<String>>) {
    let headings =
        ["ID", "Resource Name", "Type", "Material", "Initials", "Group", "Max. Units", "Std. Rate", "Ovt. Rate", "Cost/Use", "Work", "Cost"];
    let totals = schedule.map(|s| p.resource_totals(s)).unwrap_or_default();
    let row = |(i, r): (usize, &crate::model::Resource)| {
        let work = r.kind == ResourceType::Work;
        let amount = |n: i64, on: bool| if on { p.currency.format(n) } else { String::new() };
        let total = |f: ResourceFigure| totals.get(&r.id).map(|t| t.text(p, r.id, f)).unwrap_or_default();
        vec![
            i.saturating_add(1).to_string(),
            r.name.clone(),
            r.kind.name().to_owned(),
            r.material_label.clone(),
            r.initials.clone(),
            r.group.clone(),
            if work { crate::model::units_text(p.max_units(r)) } else { String::new() },
            amount(r.standard_rate, r.kind != ResourceType::Cost),
            amount(r.overtime_rate, work),
            amount(r.cost_per_use, r.kind != ResourceType::Cost),
            total(ResourceFigure::Work),
            total(ResourceFigure::Cost),
        ]
    };
    (headings, p.resources.iter().enumerate().map(row).collect())
}

/// A part of a report, down the page.
enum Block {
    Note(String),
    /// Names over large figures, side by side.
    Figures(Vec<(&'static str, String)>),
    Table {
        title: String,
        headings: Vec<String>,
        /// The columns whose text sits on the right.
        right: Vec<usize>,
        rows: Vec<Vec<String>>,
    },
    /// A bar each: its name, its length and how much of it is done (against the longest), and
    /// what to write after it.
    Bars {
        title: &'static str,
        rows: Vec<(String, i64, i64, String)>,
    },
    /// Lines over time, from where the first period begins to where each ends.
    Chart {
        title: String,
        labels: Vec<String>,
        curves: Vec<Curve>,
        /// What the figures count in: minutes to an hour, say. Steps up the side are whole ones.
        whole: i64,
        text: Box<dyn Fn(i64) -> String>,
    },
}

impl Block {
    fn table(title: &str, headings: &[&str], right: &[usize], rows: Vec<Vec<String>>) -> Block {
        Block::Table { title: title.to_owned(), headings: headings.iter().map(|h| (*h).to_owned()).collect(), right: right.to_vec(), rows }
    }
}

/// What a chart draws.
#[derive(Clone, Copy)]
enum Chart {
    Work,
    Tasks,
    Cost,
    /// Earned value up to this status date.
    Earned(Date),
}

struct Report<'a> {
    p: &'a Project,
    s: &'a Schedule,
    cells: Cells<'a>,
}

impl Report<'_> {
    fn blocks(&self, what: Printout) -> Vec<Block> {
        use SheetColumn::{Entry, Tracking};
        let stats = self.p.statistics(self.s);
        let figure = |row: &str, column: usize| {
            let rows = stats.iter().flat_map(|s| &s.rows);
            rows.clone().find(|(name, _)| *name == row).and_then(|(_, cells)| cells.get(column)).cloned().unwrap_or_default()
        };
        let (cost, duration, start, finish) = (Entry(Column::Cost), Entry(Column::Duration), Entry(Column::Start), Entry(Column::Finish));
        let (done, names) = (Tracking(TrackingColumn::PercentComplete), Entry(Column::ResourceNames));
        let money = |f: Figure| Tracking(TrackingColumn::Figure(f));
        let costs = vec![
            ("Cost", figure("Cost", 0)),
            ("Baseline Cost", figure("Cost", 1)),
            ("Variance", figure("Cost", 2)),
            ("Actual Cost", figure("Cost", 3)),
            ("Remaining Cost", figure("Cost", 4)),
        ];
        let spent = [
            cost,
            money(Figure::BaselineCost),
            Tracking(TrackingColumn::CostVariance),
            Tracking(TrackingColumn::ActualCost),
            money(Figure::RemainingCost),
        ];
        match what {
            Printout::ProjectOverview => {
                let Some(st) = &stats else { return vec![Block::Note("The plan has no tasks yet.".to_owned())] };
                let rows = st.rows.iter().map(|(n, cells)| std::iter::once((*n).to_owned()).chain(cells.iter().cloned()).collect()).collect();
                vec![
                    Block::Figures(vec![
                        ("Start", figure("Start", 0)),
                        ("Finish", figure("Finish", 0)),
                        ("Duration complete", format!("{}%", st.duration_percent)),
                        ("Work complete", format!("{}%", st.work_percent)),
                        ("Cost", figure("Cost", 0)),
                    ]),
                    Block::table(
                        "The plan against its baseline",
                        &["", "Current", "Baseline", "Variance", "Actual", "Remaining"],
                        &[1, 2, 3, 4, 5],
                        rows,
                    ),
                    self.bars("Work by task", |a| (a.work, a.actual_work), |row| self.cells.text(row, Entry(Column::Work))),
                    self.tasks("Milestones", &[finish, done], |row| self.milestone(row)),
                ]
            }
            Printout::Burndown => self.charts(&[Chart::Work, Chart::Tasks]),
            Printout::WorkOverview => {
                let done = stats.as_ref().map_or_else(String::new, |s| format!("{}%", s.work_percent));
                let mut out = vec![Block::Figures(vec![
                    ("Work", figure("Work", 0)),
                    ("Baseline Work", figure("Work", 1)),
                    ("Actual Work", figure("Work", 3)),
                    ("Remaining Work", figure("Work", 4)),
                    ("Work complete", done),
                ])];
                out.extend(self.charts(&[Chart::Work]));
                out.push(self.bars("Work by task", |a| (a.work, a.actual_work), |row| self.cells.text(row, Entry(Column::Work))));
                out.push(self.resource_bars("Work by resource", ResourceFigure::Work, |a| (a.work, a.actual_work)));
                out
            }
            Printout::CashFlow => {
                let mut out = vec![Block::Figures(costs)];
                out.extend(self.charts(&[Chart::Cost]));
                out
            }
            Printout::CostOverruns => {
                let over = |cost: i64, baseline: Option<i64>| baseline.is_some_and(|b| cost > b);
                let task = |row: usize| self.p.tasks.get(row)?.baselines.iter().find(|b| b.slot == 0).map(|b| b.cost);
                let totals = self.p.resource_totals(self.s);
                let resource = |r: &crate::model::Resource| totals.get(&r.id).is_some_and(|t| over(t.amounts.cost, t.baseline.map(|b| b.1)));
                let shown = [ResourceFigure::Cost, ResourceFigure::BaselineCost, ResourceFigure::CostVariance, ResourceFigure::ActualCost];
                if !(0..self.p.tasks.len()).any(|row| task(row).is_some()) {
                    return vec![Block::Note("Save a baseline to see what costs more than was planned.".to_owned())];
                }
                vec![
                    Block::Figures(costs),
                    self.tasks("Tasks that cost more than their baseline", &spent, |row| {
                        !self.cells.sheet.is_summary(row) && self.dates(row).is_some_and(|d| over(d.amounts.cost, task(row)))
                    }),
                    self.resources("Resources that cost more than their baseline", &shown, resource),
                ]
            }
            Printout::EarnedValue => {
                let Some(day) = self.p.status_date else {
                    return vec![Block::Note("Set a status date to see what the work done by then was worth.".to_owned())];
                };
                let slot = self.p.options.earned_baseline;
                if !self.p.tasks.iter().any(|t| t.baselines.iter().any(|b| b.slot == slot)) {
                    return vec![Block::Note("Save a baseline to see what the work done was worth against it.".to_owned())];
                }
                let (_, all) = self.p.earned_value(self.s, day);
                let of = |c: EarnedColumn| (c.name(), c.text(&all, &self.p.currency));
                let columns = [
                    EarnedColumn::Planned,
                    EarnedColumn::Earned,
                    EarnedColumn::Actual,
                    EarnedColumn::ScheduleVariance,
                    EarnedColumn::CostVariance,
                    EarnedColumn::AtCompletion,
                    EarnedColumn::Budget,
                    EarnedColumn::VarianceAtCompletion,
                ];
                let mut out = vec![
                    Block::Figures([EarnedColumn::Planned, EarnedColumn::Earned, EarnedColumn::Actual].map(of).to_vec()),
                    Block::Figures([EarnedColumn::ScheduleIndex, EarnedColumn::CostIndex, EarnedColumn::AtCompletion].map(of).to_vec()),
                ];
                out.extend(self.charts(&[Chart::Earned(day)]));
                out.push(self.tasks("Tasks", &columns.map(|c| Tracking(TrackingColumn::Earned(c))), |row| self.cells.sheet.level(row) == 1));
                out
            }
            Printout::ResourceCosts => vec![
                Block::Figures(costs),
                self.resource_bars("Cost by resource", ResourceFigure::Cost, |a| (a.cost, a.actual_cost)),
                self.resources(
                    "Resources",
                    &[
                        ResourceFigure::Work,
                        ResourceFigure::Cost,
                        ResourceFigure::BaselineCost,
                        ResourceFigure::CostVariance,
                        ResourceFigure::ActualCost,
                        ResourceFigure::RemainingCost,
                    ],
                    |_| true,
                ),
            ],
            Printout::TaskCosts => {
                let columns: Vec<_> = std::iter::once(Entry(Column::FixedCost)).chain(spent).collect();
                vec![
                    Block::Figures(costs),
                    self.bars("Cost by task", |a| (a.cost, a.actual_cost), |row| self.cells.text(row, cost)),
                    self.tasks("Every task", &columns, |_| true),
                ]
            }
            Printout::OverallocatedResources => self.overallocated(),
            Printout::SlippingTasks => {
                let late = |row: usize| {
                    let baseline = self.p.tasks.get(row).and_then(|t| t.baselines.iter().find(|b| b.slot == 0));
                    self.dates(row).zip(baseline).is_some_and(|(d, b)| d.percent_complete < 100 && d.finish_at > b.finish)
                        && !self.cells.sheet.is_summary(row)
                };
                let columns = [start, finish, Tracking(TrackingColumn::BaselineFinish), Tracking(TrackingColumn::FinishVariance), done, names];
                vec![self.tasks("Not done, and finishing later than the baseline", &columns, late)]
            }
            Printout::CostOverview => vec![
                Block::Figures(costs),
                self.bars("Cost by task", |a| (a.cost, a.actual_cost), |row| self.cells.text(row, cost)),
                self.tasks("Tasks", &spent, |row| self.cells.sheet.level(row) == 1),
                self.resources(
                    "Resources",
                    &[
                        ResourceFigure::Cost,
                        ResourceFigure::BaselineCost,
                        ResourceFigure::CostVariance,
                        ResourceFigure::ActualCost,
                        ResourceFigure::RemainingCost,
                    ],
                    |_| true,
                ),
            ],
            Printout::ResourceOverview => {
                vec![
                    self.resource_bars("Work by resource", ResourceFigure::Work, |a| (a.work, a.actual_work)),
                    self.resources(
                        "Resources",
                        &[
                            ResourceFigure::PercentWorkComplete,
                            ResourceFigure::Work,
                            ResourceFigure::OvertimeWork,
                            ResourceFigure::ActualWork,
                            ResourceFigure::RemainingWork,
                            ResourceFigure::Cost,
                        ],
                        |_| true,
                    ),
                ]
            }
            Printout::CriticalTasks => {
                let left = |row| self.dates(row).is_some_and(|d| d.critical && d.percent_complete < 100) && !self.cells.sheet.is_summary(row);
                vec![self.tasks("A delay to any of these delays the finish", &[duration, start, finish, done, names], left)]
            }
            Printout::LateTasks => match self.p.status_date {
                None => vec![Block::Note("Set a status date to see what is late: work due by then and not done.".to_owned())],
                Some(day) => {
                    let late = |row| self.dates(row).is_some_and(|d| d.is_late(day)) && !self.cells.sheet.is_summary(row);
                    let title = format!("Work due by {day} and not done");
                    vec![self.tasks(&title, &[start, finish, done, Tracking(TrackingColumn::FinishVariance), names], late)]
                }
            },
            Printout::UpcomingTasks => {
                let from = self.p.status_date.unwrap_or(self.p.start);
                let to = from.add_days(28).unwrap_or(from);
                let due = |row| {
                    let d = self.dates(row);
                    d.is_some_and(|d| d.actual_start.is_none() && d.percent_complete == 0 && (from..=to).contains(&d.start))
                        && !self.cells.sheet.is_summary(row)
                };
                vec![self.tasks(&format!("Starting from {from} to {to}"), &[duration, start, finish, names], due)]
            }
            Printout::Milestones => {
                vec![self.tasks("", &[finish, Entry(Column::Deadline), Tracking(TrackingColumn::FinishVariance), done], |row| self.milestone(row))]
            }
            // The views: printed by themselves.
            _ => Vec::new(),
        }
    }

    /// A row's dates, when its task counts.
    fn dates(&self, row: usize) -> Option<&crate::model::TaskDates> {
        self.s.tasks.get(&self.p.tasks.get(row)?.id).filter(|d| !d.inactive)
    }

    fn milestone(&self, row: usize) -> bool {
        self.dates(row).is_some_and(|d| d.milestone)
    }

    /// The tasks `keep` picks, in the plan's order.
    fn tasks(&self, title: &str, columns: &[SheetColumn], keep: impl Fn(usize) -> bool) -> Block {
        let mut headings = vec!["ID", "Task Name"];
        headings.extend(columns.iter().map(|c| c.name()));
        let row = |row: usize| {
            let own = [row.saturating_add(1).to_string(), self.cells.sheet.name(row).to_owned()];
            own.into_iter().chain(columns.iter().map(|c| self.cells.text(row, *c))).collect()
        };
        let rows = (0..self.p.tasks.len()).filter(|r| self.dates(*r).is_some() && keep(*r)).map(row).collect();
        let right: Vec<usize> = columns.iter().enumerate().filter(|(_, c)| crate::print::amounts(**c)).map(|(i, _)| i + 2).collect();
        Block::table(title, &headings, &right, rows)
    }

    /// Each chart, with its figures in a table.
    fn charts(&self, which: &[Chart]) -> Vec<Block> {
        let status = which.iter().find_map(|c| if let Chart::Earned(day) = c { Some(*day) } else { None });
        let curves = match Curves::new(self.p, self.s, status) {
            Ok(c) => c,
            Err(e) => return vec![Block::Note(e.to_string())],
        };
        let mut out = Vec::new();
        if curves.left_off {
            let last = curves.ends.last().map(|d| self.cells.dates.text(*d)).unwrap_or_default();
            out.push(Block::Note(format!("The plan is longer than fits: only what is up to {last} is shown.")));
        }
        for chart in which {
            let digits = self.p.currency.digits;
            let (title, lines, whole) = match chart {
                Chart::Work => ("Work left", curves.work_left(), 60),
                Chart::Tasks => ("Tasks left", curves.tasks_left(), 1),
                Chart::Cost => ("Cost so far", curves.cost(), 10i64.saturating_pow(digits)),
                Chart::Earned(status) => match curves.earned(*status) {
                    Ok(lines) => ("Earned value so far", lines, 10i64.saturating_pow(digits)),
                    Err(e) => {
                        out.push(Block::Note(e.to_string()));
                        continue;
                    }
                },
            };
            let (currency, options) = (self.p.currency.clone(), self.p.options);
            let text: Box<dyn Fn(i64) -> String> = match chart {
                Chart::Work => Box::new(move |n| duration_text(n, options.work_unit, &options)),
                Chart::Tasks => Box::new(|n| n.to_string()),
                Chart::Cost | Chart::Earned(_) => Box::new(move |n| currency.format(n)),
            };
            let headings: Vec<&str> = std::iter::once("Up to").chain(lines.iter().map(|c| c.name)).collect();
            let dates = self.cells.dates;
            let row = |(i, end): (usize, &Date)| {
                let cells = lines.iter().map(|c| c.points.get(i).map(|n| text(*n)).unwrap_or_default());
                std::iter::once(dates.text(*end)).chain(cells).collect()
            };
            let ends = if let Chart::Earned(status) = chart { curves.ends_by(*status) } else { curves.ends.clone() };
            let rows = ends.iter().enumerate().skip(1).map(row).collect();
            let right: Vec<usize> = (1..headings.len()).collect();
            let table = Block::table(&format!("{title} at the end of each {}", curves.period.to_lowercase()), &headings, &right, rows);
            out.push(Block::Chart {
                title: title.to_owned(),
                labels: curves.starts.iter().map(|d| dates.text(*d)).collect(),
                curves: lines,
                whole,
                text,
            });
            out.push(table);
        }
        out
    }

    /// Who has more work than time, and on what.
    fn overallocated(&self) -> Vec<Block> {
        let used = match crate::model::usage(self.p, self.s) {
            Ok(u) => u,
            Err(e) => return vec![Block::Note(e.to_string())],
        };
        let percent = |n: i64| crate::model::units_text(u32::try_from(n).unwrap_or(u32::MAX));
        let who = used.resources.iter().filter(|u| u.is_overallocated()).filter_map(|u| {
            let r = self.p.resource(u.id).ok()?;
            let day = |d: Option<&Date>| d.map(|d| self.cells.dates.text(*d)).unwrap_or_default();
            Some(vec![
                r.name.clone(),
                crate::model::units_text(self.p.max_units(r)),
                percent(u.peak()),
                u.over.len().to_string(),
                day(u.over.first()),
                day(u.over.last()),
            ])
        });
        let on = used.overallocated_tasks();
        let on = |row: usize| self.p.tasks.get(row).is_some_and(|t| on.contains(&t.id));
        let [start, finish, names] = [Column::Start, Column::Finish, Column::ResourceNames].map(SheetColumn::Entry);
        vec![
            Block::table(
                "Resources with too much to do",
                &["Resource Name", "Max. Units", "Peak", "Days over", "First", "Last"],
                &[1, 2, 3],
                who.collect(),
            ),
            self.tasks("The tasks they are on then", &[start, finish, names], on),
        ]
    }

    /// A bar for each work resource, or for each that costs something.
    fn resource_bars(&self, title: &'static str, figure: ResourceFigure, amount: impl Fn(&Amounts) -> (i64, i64)) -> Block {
        let totals = self.p.resource_totals(self.s);
        let work = figure == ResourceFigure::Work;
        let row = |r: &crate::model::Resource| {
            let t = totals.get(&r.id)?;
            let (all, done) = amount(&t.amounts);
            Some((r.name.clone(), all, done, t.text(self.p, r.id, figure)))
        };
        let rows = self.p.resources.iter().filter(|r| !work || r.kind == ResourceType::Work).filter_map(row);
        Block::Bars { title, rows: rows.filter(|r| work || r.1 > 0).collect() }
    }

    fn resources(&self, title: &str, figures: &[ResourceFigure], keep: impl Fn(&crate::model::Resource) -> bool) -> Block {
        let totals = self.p.resource_totals(self.s);
        let mut headings = vec!["Resource Name", "Type"];
        headings.extend(figures.iter().map(|f| f.name()));
        let row = |r: &crate::model::Resource| {
            let cells = figures.iter().map(|f| totals.get(&r.id).map(|t| t.text(self.p, r.id, *f)).unwrap_or_default());
            [r.name.clone(), r.kind.name().to_owned()].into_iter().chain(cells).collect()
        };
        let rows = self.p.resources.iter().filter(|r| keep(r)).map(row).collect();
        Block::table(title, &headings, &(2..headings.len()).collect::<Vec<_>>(), rows)
    }

    /// A bar for each task at the top of the outline, a summary's with its subtasks'.
    fn bars(&self, title: &'static str, amount: impl Fn(&Amounts) -> (i64, i64), text: impl Fn(usize) -> String) -> Block {
        let row = |row: usize| {
            let (all, done) = amount(&self.dates(row)?.amounts);
            Some((self.cells.sheet.name(row).to_owned(), all, done, text(row)))
        };
        let top = (0..self.p.tasks.len()).filter(|r| self.cells.sheet.level(*r) == 1);
        Block::Bars { title, rows: top.filter_map(row).filter(|r| r.1 > 0).collect() }
    }
}

const ROW: f32 = 15.0;

/// Pages being filled from the top down.
struct Flow {
    /// The pages filled, and the one being filled.
    full: Vec<Page>,
    page: Page,
    y: f32,
    size: (f32, f32, f32),
}

impl Flow {
    /// The page being filled, and the top of the next `height` of it: a new page when it is full.
    fn take(&mut self, height: f32) -> (&mut Page, f32) {
        let (width, tall, margin) = self.size;
        let top = margin + 28.0;
        if self.y + height > tall - margin - 14.0 && self.y > top {
            self.full.push(std::mem::replace(&mut self.page, Page::new(width, tall)));
            self.y = top;
        }
        let y = self.y;
        self.y += height;
        (&mut self.page, y)
    }
}

fn flow(p: &Project, title: &str, blocks: &[Block]) -> Printed {
    let size = p.page.points();
    let (left, right) = (size.2, size.0 - size.2);
    let mut left_off = Vec::new();
    let mut f = Flow { full: Vec::new(), page: Page::new(size.0, size.1), y: size.2 + 28.0, size };
    for block in blocks {
        match block {
            Block::Note(text) => {
                let (page, y) = f.take(ROW * 2.0);
                page.text((left, y + 12.0), right - left, 9.0, false, INK, text);
            }
            Block::Figures(figures) => {
                let (page, y) = f.take(50.0);
                let step = (right - left) / figures.len().max(1) as f32;
                for (i, (name, value)) in figures.iter().enumerate() {
                    let x = left + step * i as f32;
                    page.rect(x, y, x + step - 6.0, y + 38.0, HEADING);
                    page.text((x + 6.0, y + 12.0), step - 18.0, 7.0, false, DIM, name);
                    page.text((x + 6.0, y + 29.0), step - 18.0, 13.0, true, INK, if value.is_empty() { "–" } else { value });
                }
            }
            Block::Bars { title, rows } => {
                heading(&mut f, title, left, right);
                let most = rows.iter().map(|r| r.1).max().unwrap_or(0).max(1) as f32;
                let (from, room) = (left + (right - left) * 0.28, (right - left) * 0.55);
                for (name, all, done, text) in rows {
                    let (page, y) = f.take(ROW);
                    page.text((left + 3.0, y + 10.0), from - left - 9.0, SIZE, false, INK, name);
                    let length = |n: i64| room * (n.max(0) as f32 / most).min(1.0);
                    page.rect(from, y + 3.0, from + length(*all).max(1.0), y + 12.0, BAR);
                    if *done > 0 {
                        page.rect(from, y + 3.0, from + length((*done).min(*all)), y + 12.0, SUMMARY);
                    }
                    page.text((from + length(*all) + 5.0, y + 10.0), right - from - length(*all) - 5.0, SIZE, false, INK, text);
                }
                if rows.is_empty() {
                    none(&mut f, left, right);
                } else {
                    let (page, y) = f.take(ROW);
                    page.rect(from, y + 4.0, from + 8.0, y + 10.0, SUMMARY);
                    page.text((from + 12.0, y + 10.0), 60.0, 7.0, false, DIM, "Done");
                    page.rect(from + 60.0, y + 4.0, from + 68.0, y + 10.0, BAR);
                    page.text((from + 72.0, y + 10.0), 60.0, 7.0, false, DIM, "To do");
                }
                f.take(8.0);
            }
            Block::Chart { title, labels, curves, whole, text } => {
                // As tall as there is room for on a page, and kept whole: its heading isn't left on the
                // page before.
                let tall = (f.size.1 - f.size.2 * 2.0 - 28.0 - 14.0 - 18.0).clamp(70.0, CHART);
                f.take(tall + 18.0);
                f.y -= tall + 18.0;
                let (page, y) = f.take(18.0);
                page.text((left, y + 11.0), right - left, 9.5, true, INK, title);
                let (page, y) = f.take(tall);
                chart(page, (left, right, y, tall), labels, curves, *whole, text);
            }
            Block::Table { title, headings, right: rights, rows } => {
                heading(&mut f, title, left, right);
                if rows.is_empty() {
                    none(&mut f, left, right);
                    continue;
                }
                let (places, scale) = columns(headings, rights, rows, left, right);
                left_off.extend(headings.iter().skip(places.len()).cloned());
                let line = |f: &mut Flow, cells: &[String], head: bool| {
                    let (page, y) = f.take(ROW);
                    if head {
                        page.rect(left, y, right, y + ROW, HEADING);
                    }
                    for (text, at) in cells.iter().zip(&places) {
                        let text = if head { text } else { whole(at, SIZE * scale, false, text) };
                        cell(page, at, y + 10.0, SIZE * scale, head, 0.0, text);
                    }
                    page.line(vec![(left, y + ROW), (right, y + ROW)], 0.4, RULE);
                };
                line(&mut f, headings, true);
                for row in rows {
                    // A page about to be started has the headings again first.
                    if f.y + ROW > f.size.1 - f.size.2 - 14.0 {
                        line(&mut f, headings, true);
                    }
                    line(&mut f, row, false);
                }
                f.take(10.0);
            }
        }
    }
    let mut pages = f.full;
    pages.push(f.page);
    let count = pages.len();
    for (i, page) in pages.iter_mut().enumerate() {
        frame(page, p, title, i + 1, count);
    }
    Printed { pages, left_off }
}

/// A chart's height, with the names under it.
const CHART: f32 = 190.0;

/// The step up the side of a chart: 1, 2 or 5 and noughts of `whole`, five of them at least `most`.
fn step(most: i64, whole: i64) -> i64 {
    let mut n = whole.max(1);
    loop {
        for by in [1, 2, 5] {
            let step = n.saturating_mul(by);
            if step.saturating_mul(5) >= most {
                return step;
            }
        }
        n = n.saturating_mul(10);
    }
}

fn chart(
    page: &mut Page,
    (left, right, top, tall): (f32, f32, f32, f32),
    labels: &[String],
    curves: &[Curve],
    whole: i64,
    text: &dyn Fn(i64) -> String,
) {
    let most = curves.iter().flat_map(|c| &c.points).copied().max().unwrap_or(0).max(1);
    let step = step(most, whole);
    let lines = (1..5).find(|n| step.saturating_mul(*n) >= most).unwrap_or(5);
    let marks: Vec<(i64, String)> = (0..=lines).map(|i| (i, text(step.saturating_mul(i)))).collect();
    let side = marks.iter().map(|(_, t)| text_width(t, 7.0, false)).fold(0.0, f32::max).min((right - left) / 3.0);
    let (from, head, foot) = (left + side + 8.0, top + 6.0, top + tall - 44.0);
    let height = |n: f32| foot - (foot - head) * n.clamp(0.0, 1.0);
    for (i, t) in &marks {
        let y = height(*i as f32 / lines as f32);
        page.line(vec![(from, y), (right, y)], if *i == 0 { 0.8 } else { 0.4 }, RULE);
        page.text((left + side - text_width(t, 7.0, false).min(side), y + 2.5), side, 7.0, false, DIM, t);
    }
    let width = (right - from) / labels.len().max(1) as f32;
    let widest = labels.iter().map(|t| text_width(t, 7.0, false)).fold(0.0, f32::max) + 5.0;
    // One in so many has its name, when there isn't room for all.
    let every = ((widest / width).ceil() as usize).max(1);
    for (i, t) in labels.iter().enumerate().step_by(every) {
        page.text((from + width * i as f32 + 2.0, foot + 10.0), widest.min(right - from - width * i as f32), 7.0, false, DIM, t);
    }
    let top_of = step.saturating_mul(lines) as f64;
    // The key: a line and a name each, closer together when there is little room.
    let each = ((right - from) / curves.len().max(1) as f32).min(80.0);
    let mut x = from;
    for c in curves {
        let points: Vec<_> =
            c.points.iter().enumerate().map(|(i, n)| ((from + width * i as f32).min(right), height((*n as f64 / top_of) as f32))).collect();
        let key = foot + 26.0;
        let mut draw = |points, wide| {
            page.marks.push(crate::page::Mark::Line { points, width: wide, dashed: c.dashed, colour: c.colour });
        };
        if points.len() > 1 {
            draw(points, 1.6);
        }
        draw(vec![(x, key - 2.5), (x + 16.0, key - 2.5)], 1.6);
        page.text((x + 20.0, key), (each - 22.0).max(1.0), 7.0, false, DIM, c.name);
        x += each;
    }
}

fn heading(f: &mut Flow, title: &str, left: f32, right: f32) {
    if !title.is_empty() {
        // With room for a line or two after it, so it doesn't end a page.
        if f.y + ROW * 4.0 > f.size.1 - f.size.2 - 14.0 {
            f.take(ROW * 4.0);
            f.y -= ROW * 4.0;
        }
        let (page, y) = f.take(18.0);
        page.text((left, y + 11.0), right - left, 9.5, true, INK, title);
    }
}

fn none(f: &mut Flow, left: f32, right: f32) {
    let (page, y) = f.take(ROW + 6.0);
    page.text((left + 3.0, y + 10.0), right - left, SIZE, false, DIM, "None");
}

/// Each column as wide as its widest cell, within reason, shrunk to fit as far as text can still
/// be read; the columns past the page's edge are left out.
fn columns(headings: &[String], rights: &[usize], rows: &[Vec<String>], left: f32, right: f32) -> (Vec<Place>, f32) {
    let wanted: Vec<f32> = (headings.iter().enumerate())
        .map(|(i, h)| {
            let cells = rows.iter().filter_map(|r| r.get(i)).map(|c| text_width(c, SIZE, false));
            (cells.fold(text_width(h, SIZE, true), f32::max) + 10.0).min(230.0)
        })
        .collect();
    let total: f32 = wanted.iter().sum();
    let scale = ((right - left) / total.max(1.0)).clamp(0.6, 1.0);
    // Room to spare goes between the columns, not all at the end.
    let spare = ((right - left - total * scale) / wanted.len().max(1) as f32).clamp(0.0, 30.0);
    let (mut places, mut x) = (Vec::new(), left);
    for (i, w) in wanted.iter().map(|w| w * scale).enumerate() {
        if x + w > right + 0.5 {
            break;
        }
        let amount = rights.contains(&i);
        places.push(Place { x, width: w, align: if amount { Align::Right } else { Align::Left }, amount });
        x += w + spare;
    }
    (places, scale)
}

/// The project's name, what the page is, and its number.
pub(crate) fn frame(page: &mut Page, p: &Project, title: &str, number: usize, count: usize) {
    let (_, _, margin) = p.page.points();
    let (left, right) = (margin, page.width - margin);
    let y = page.height - margin;
    for (parts, y, size) in [(&p.page_text.header, margin + 10.0, 11.0), (&p.page_text.footer, y, SIZE)] {
        for (i, part) in parts.iter().enumerate() {
            let text = filled(p, part, title, number, count);
            let (bold, size, colour) = if i == 0 && size > SIZE { (true, size, INK) } else { (false, size.min(9.0), DIM) };
            // Each has a third of the page, or all that is left by the others that are empty.
            let alone = parts.iter().enumerate().all(|(k, t)| k == i || t.is_empty());
            let room = (right - left)
                * if alone {
                    1.0
                } else if parts.get(1).is_some_and(String::is_empty) {
                    0.5
                } else {
                    0.33
                };
            let wide = text_width(&text, size, bold).min(room);
            let x = match i {
                0 => left,
                1 => (left + right - wide) / 2.0,
                _ => right - wide,
            };
            page.text((x, y), room, size, bold, colour, &text);
        }
    }
}

/// A header's or footer's text with its codes filled in; brackets around anything else stay.
fn filled(p: &Project, text: &str, title: &str, number: usize, count: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('[') {
        out.push_str(before);
        let Some((code, next)) = after.split_once(']') else {
            out.push('[');
            rest = after;
            continue;
        };
        match code {
            "Project" => out.push_str(&p.name),
            "View" => out.push_str(title),
            "Page" => out.push_str(&number.to_string()),
            "Pages" => out.push_str(&count.to_string()),
            _ => {
                out.push('[');
                rest = after;
                continue;
            }
        }
        rest = next;
    }
    out + rest
}

/// A task's bar in one week: which task, its line, and its first and last day (0 is Monday).
#[derive(Debug, PartialEq, Eq)]
pub struct Piece {
    pub task: usize,
    pub lane: usize,
    pub from: usize,
    pub to: usize,
}

/// The bars of the week starting on `first_day`, each on the first line free for all its days.
/// Tasks are taken in order, as the sheet shows them.
pub fn week(spans: &[(Date, Date)], first_day: Date) -> Vec<Piece> {
    let mut busy: Vec<[bool; 7]> = Vec::new();
    let mut out = Vec::new();
    for (task, (start, finish)) in spans.iter().enumerate() {
        let day = |d: Date| d.days_since(first_day);
        if day(*finish) < 0 || day(*start) > 6 {
            continue;
        }
        let at = |d: Date| usize::try_from(day(d).clamp(0, 6)).unwrap_or(0);
        let (from, to) = (at(*start), at(*finish).max(at(*start)));
        let free = |days: &[bool; 7]| !days.iter().skip(from).take(to - from + 1).any(|b| *b);
        let lane = busy.iter().position(free).unwrap_or(busy.len());
        if lane == busy.len() {
            busy.push([false; 7]);
        }
        if let Some(days) = busy.get_mut(lane) {
            days.iter_mut().skip(from).take(to - from + 1).for_each(|b| *b = true);
        }
        out.push(Piece { task, lane, from, to });
    }
    out
}

/// The most months a calendar prints: ten years.
const MAX_MONTHS: usize = 120;

/// The Calendar, a month to a page: the plan's months, or those the page setup's days are in.
fn calendar(p: &Project, s: &Schedule) -> Printed {
    const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    const MONTHS: [&str; 12] =
        ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let cells = Cells::new(p, Some(s));
    let rows = cells.sheet.rows();
    let tasks: Vec<_> =
        (rows.tasks().filter(|r| !cells.sheet.is_summary(*r))).filter_map(|r| p.tasks.get(r).and_then(|t| Some((t, s.tasks.get(&t.id)?)))).collect();
    let spans: Vec<(Date, Date)> = tasks.iter().map(|(_, d)| (d.start, d.finish)).collect();
    let from = p.page.from.or_else(|| spans.iter().map(|s| s.0).min()).unwrap_or(p.start);
    let to = p.page.to.unwrap_or(s.finish).max(from);
    let mut months: Vec<Date> = Vec::new();
    let first = |y: i32, m: u32| Date::from_ymd(y, m, 1);
    let mut at = first(from.ymd().0, from.ymd().1);
    while let Some(d) = at.filter(|d| *d <= to && months.len() <= MAX_MONTHS) {
        months.push(d);
        let (y, m, _) = d.ymd();
        at = if m >= 12 { first(y.saturating_add(1), 1) } else { first(y, m + 1) };
    }
    let left_off = if months.len() > MAX_MONTHS { vec![format!("The months after the first {MAX_MONTHS}")] } else { Vec::new() };
    months.truncate(MAX_MONTHS);

    let (width, height, margin) = p.page.points();
    let (left, right, top) = (margin, width - margin, margin + 44.0);
    let (day_w, week_h) = ((right - left) / 7.0, (height - margin - 14.0 - top) / 6.0);
    let lanes = (((week_h - 15.0) / 10.0).floor() as usize).max(2);
    let mut pages = Vec::with_capacity(months.len());
    for (i, month) in months.iter().enumerate() {
        let (year, number, _) = month.ymd();
        let mut page = Page::new(width, height);
        let name = usize::try_from(number).ok().and_then(|n| MONTHS.get(n.checked_sub(1)?)).copied().unwrap_or("");
        frame(&mut page, p, &format!("{name} {year}"), i + 1, months.len());
        for (k, day) in DAYS.iter().cycle().skip(usize::from(p.options.periods.week_start)).take(7).enumerate() {
            page.text((left + day_w * k as f32 + 3.0, top - 5.0), day_w - 6.0, SIZE, true, INK, day);
        }
        let mut first_day = p.options.periods.week_of(*month);
        for w in 0..6 {
            let y = top + week_h * w as f32;
            let x = |day: usize| left + day_w * day as f32;
            for (k, d) in (0..7usize).filter_map(|k| Some((k, first_day.add_days(k as i64)?))) {
                if !p.calendar.is_workday(d) {
                    page.rect(x(k), y, x(k + 1), y + week_h, SHADE);
                }
                let day = d.ymd().2.to_string();
                let colour = if d.ymd().1 == number { INK } else { DIM };
                page.text((x(k + 1) - 3.0 - text_width(&day, SIZE, false), y + 9.0), 20.0, SIZE, false, colour, &day);
            }
            // Under the bars, which run on over the days.
            for k in 0..=7usize {
                page.line(vec![(x(k), y), (x(k), y + week_h)], 0.5, RULE);
            }
            let mut hidden = [0usize; 7];
            for piece in week(&spans, first_day) {
                let Some((task, d)) = tasks.get(piece.task) else { continue };
                // The last line says how many more there are.
                if piece.lane + 1 >= lanes {
                    hidden.iter_mut().skip(piece.from).take(piece.to - piece.from + 1).for_each(|n| *n += 1);
                    continue;
                }
                let (x0, x1, y0) = (x(piece.from) + 1.5, x(piece.to + 1) - 1.5, y + 12.0 + 10.0 * piece.lane as f32);
                let colour: Rgb = if d.critical && p.gantt.critical { CRITICAL } else { BAR };
                page.rect(x0, y0, x1, y0 + 9.0, colour);
                page.text((x0 + 3.0, y0 + 6.9), x1 - x0 - 6.0, 6.5, false, WHITE, &task.name);
            }
            for (k, n) in hidden.iter().enumerate().filter(|(_, n)| **n > 0) {
                page.text((x(k) + 3.0, y + week_h - 3.0), day_w - 6.0, 6.5, false, DIM, &format!("{n} more"));
            }
            page.line(vec![(left, y), (right, y)], 0.5, RULE);
            let Some(next) = first_day.add_days(7) else { break };
            first_day = next;
        }
        let bottom = top + week_h * 6.0;
        page.line(vec![(left, bottom), (right, bottom)], 0.5, RULE);
        pages.push(page);
    }
    Printed { pages, left_off }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weeks_bars_never_overlap_and_are_cut_to_the_week() {
        let d = |s: &str| s.parse::<Date>().unwrap();
        // Monday 2 to Sunday 8 November 2026.
        let spans = [
            (d("2026-10-28"), d("2026-11-03")),
            (d("2026-11-03"), d("2026-11-04")),
            (d("2026-11-04"), d("2026-11-20")),
            (d("2026-11-09"), d("2026-11-09")),
        ];
        let got: Vec<_> = week(&spans, d("2026-11-02")).iter().map(|p| (p.task, p.lane, p.from, p.to)).collect();
        assert_eq!(got, [(0, 0, 0, 1), (1, 1, 1, 2), (2, 0, 2, 6)]);
    }
}
