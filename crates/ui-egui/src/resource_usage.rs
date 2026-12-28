//! The Resource Usage and Task Usage views, as Microsoft Project's. Resource Usage: each resource with its assignments under it,
//! their total work, and their work on the timescale, day by day (or week by week, month by month
//! as the timescale is zoomed out). A work resource's cells are red where its work is over its
//! Max Units on its calendar, and its name is red when that happens on any day. Materials and
//! cost resources are listed with what their assignments use, with nothing on the timescale.
//!
//! Task Usage: each task the sheet shows with its assignments under it, a summary's work the sum of
//! its subtasks'.
//!
//! Either shows the work, the work done, and the costs of each day ([`DayFigure`]), as many of
//! them as are chosen, a line for each.
//!
//! An assignment's work on a day can be typed into its cell, day by day on the timescale
//! (`assignment.setDayWork`). All else only shows: the figures come from the engine ([`projectcraft_engine::Session::usage`] and
//! [`projectcraft_engine::Session::day_amounts`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use egui::{RichText, Sense, Stroke, Vec2};
use projectcraft_engine::model::{
    Assignment, Column, Date, DayAmounts, DayFigure, GroupTotals, Outline, Project, ResourceId, ResourceType, Schedule, SheetText, ShownRow,
    ShownRows, Task, TaskId, Usage,
};

use crate::theme::Tokens;
use crate::{App, ID_W, INDENT_W, ROW_H, assign, timescale};

const NAME_W: f32 = 220.0;
const WORK_W: f32 = 110.0;
const DETAIL_W: f32 = 110.0;

/// The timescale presets' day widths in this view: wide enough for "7.5h" in a day.
pub(crate) fn day_w(preset: timescale::Preset) -> f32 {
    match preset {
        timescale::Preset::Days => 36.0,
        timescale::Preset::Weeks => 9.0,
        timescale::Preset::Months => 3.0,
    }
}

/// One row: a resource (with its overallocated days), a task, a group's heading, or one of the
/// assignments under them.
struct Row<'a> {
    /// The assignment it is, whose work can be typed by day; [`THE_TASK`]'s is a task's own line.
    of: Option<(TaskId, ResourceId)>,
    /// The budget resource whose budget its days are.
    budget: Option<&'a projectcraft_engine::model::Resource>,
    /// It is a work resource's: its work is typed by day, as well as its actual cost.
    works: bool,
    /// The row number, for a resource or a task.
    id: Option<usize>,
    name: Cow<'a, str>,
    strong: bool,
    indent: usize,
    work: String,
    over_anywhere: bool,
    /// Work by day, to add up: a task's from its assignments, a summary's from its subtasks'.
    days: Vec<&'a BTreeMap<Date, i64>>,
    over: Option<&'a BTreeSet<Date>>,
}

/// A row's total of the figure shown: its days', added up; a budget is only a budget resource's.
fn total(p: &Project, figure: DayFigure, days: &[&BTreeMap<Date, i64>]) -> String {
    if figure.is_budget() {
        return String::new();
    }
    let sum = days.iter().flat_map(|d| d.values()).fold(0i64, |a, n| a.saturating_add(*n));
    if figure == DayFigure::ActualWork { assign::work_text(sum, p) } else { p.currency.format(sum) }
}

/// Another figure than the work, and its days.
struct Other<'a> {
    figure: DayFigure,
    days: &'a DayAmounts,
}

impl<'a> Other<'a> {
    fn assignment(&self, task: TaskId, r: ResourceId) -> Option<&'a BTreeMap<Date, i64>> {
        self.days.assignments.get(&(task, r)).and_then(|d| d.of(self.figure))
    }

    /// A task's own and its assignments'.
    fn task(&self, task: TaskId) -> impl Iterator<Item = &'a BTreeMap<Date, i64>> {
        let assigned = self.days.assignments.range((task, ResourceId(0))..=(task, ResourceId(u32::MAX))).map(|(_, d)| d);
        assigned.chain(self.days.fixed.get(&task)).filter_map(|d| d.of(self.figure))
    }
}

/// Each resource in Resource Sheet order, then its assignments in the project's order.
fn by_resource<'a>(p: &'a Project, usage: Option<&'a Usage>, other: Option<&Other<'a>>) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    for (i, r) in p.resources.iter().enumerate() {
        let u = usage.and_then(|u| u.resource(r.id));
        if let Some(other) = other {
            let mine: Vec<&Assignment> = p.assignments.iter().filter(|a| a.resource == r.id).collect();
            let row = |id, name, strong, indent, days: Vec<&'a BTreeMap<Date, i64>>| {
                let work = total(p, other.figure, &days);
                Row {
                    of: None,
                    budget: None,
                    works: false,
                    id,
                    name: Cow::Borrowed(name),
                    strong,
                    indent,
                    work,
                    over_anywhere: false,
                    days,
                    over: None,
                }
            };
            let days = mine.iter().filter_map(|a| other.assignment(a.task, r.id)).collect();
            let mut whole = row(Some(i.saturating_add(1)), r.name.as_str(), true, 0, days);
            if let Some(days) = other.days.budget(r, other.figure) {
                (whole.budget, whole.days, whole.of) = (Some(r), vec![days], Some((THE_PROJECT, r.id)));
                whole.work = match r.details.budget_baselines.get(&0).filter(|_| other.figure.is_baseline_budget()) {
                    Some(b) => p.budget_part_text(r, b.amount),
                    None => p.budget_text(r),
                };
            }
            out.push(whole);
            // The same rows whatever the figure: what other plans cost isn't known.
            if u.is_some_and(|u| !u.elsewhere.is_empty()) {
                out.push(Row { work: String::new(), ..row(None, tl!("Other plans"), false, 1, Vec::new()) });
            }
            for a in mine {
                let name = p.task(a.task).map_or("", |t| t.name.as_str());
                out.push(row(None, name, false, 1, other.assignment(a.task, r.id).into_iter().collect()));
            }
            continue;
        }
        out.push(Row {
            of: None,
            budget: None,
            works: false,
            id: Some(i.saturating_add(1)),
            name: Cow::Borrowed(&r.name),
            strong: true,
            indent: 0,
            work: if r.kind == ResourceType::Work { assign::work_text(u.map_or(0, |u| u.work()), p) } else { String::new() },
            over_anywhere: u.is_some_and(|u| u.is_overallocated()),
            days: u.map(|u| &u.days).into_iter().collect(),
            over: u.map(|u| &u.over),
        });
        if let Some(u) = u.filter(|u| !u.elsewhere.is_empty()) {
            out.push(Row {
                of: None,
                budget: None,
                works: false,
                id: None,
                name: Cow::Borrowed(tl!("Other plans")),
                strong: false,
                indent: 1,
                work: assign::work_text(u.elsewhere.values().fold(0i64, |a, w| a.saturating_add(*w)), p),
                over_anywhere: false,
                days: vec![&u.elsewhere],
                over: None,
            });
        }
        for a in p.assignments.iter().filter(|a| a.resource == r.id) {
            let name = p.task(a.task).map_or("", |t| t.name.as_str());
            let days = u.and_then(|u| u.assignments.iter().find(|(t, _)| *t == a.task).map(|(_, d)| d));
            out.push(assignment(p, a, name, 1, days));
        }
    }
    out
}

fn assignment<'a>(p: &Project, a: &Assignment, name: &'a str, indent: usize, days: Option<&'a BTreeMap<Date, i64>>) -> Row<'a> {
    Row {
        of: Some((a.task, a.resource)),
        budget: None,
        works: matches!(a.units, projectcraft_engine::model::Units::Work(_)),
        id: None,
        name: Cow::Borrowed(name),
        strong: false,
        indent,
        work: assign::assignment_work_text(p, a),
        over_anywhere: false,
        days: days.into_iter().collect(),
        over: None,
    }
}

/// Each task the sheet shows, as it is filtered, sorted and grouped, then its assignments.
fn by_task<'a>(
    p: &'a Project,
    s: Option<&'a Schedule>,
    usage: Option<&'a Usage>,
    (shown, totals): (&'a ShownRows, Option<&GroupTotals>),
    other: Option<&Other<'a>>,
) -> Vec<Row<'a>> {
    let sheet = SheetText::new(p, s);
    let outline = Outline::of(p);
    let mut assigned: HashMap<TaskId, Vec<&Assignment>> = HashMap::new();
    for a in &p.assignments {
        assigned.entry(a.task).or_default().push(a);
    }
    let mut worked: HashMap<TaskId, Vec<(ResourceId, &BTreeMap<Date, i64>)>> = HashMap::new();
    for u in usage.iter().flat_map(|u| &u.resources) {
        for (t, days) in &u.assignments {
            worked.entry(*t).or_default().push((u.id, days));
        }
    }
    let names: HashMap<ResourceId, &str> = p.resources.iter().map(|r| (r.id, r.name.as_str())).collect();
    let grouped = !p.arrangement.group.is_empty();
    let days_of = |t: &Task| -> Vec<&'a BTreeMap<Date, i64>> {
        match other {
            Some(o) => o.task(t.id).collect(),
            None => worked.get(&t.id).into_iter().flatten().map(|(_, d)| *d).collect(),
        }
    };
    let mut out = Vec::new();
    for (line, row) in shown.rows.iter().enumerate() {
        let i = match row {
            ShownRow::Task(i) => *i,
            ShownRow::Group { level, title, .. } => {
                let name = Cow::Borrowed(title.as_str());
                let days: Vec<_> = shown.under(line).filter_map(|row| p.tasks.get(row)).flat_map(days_of).collect();
                let work = || totals.and_then(|g| g.dates(line)).map(|d| assign::work_text(d.amounts.work, p)).unwrap_or_default();
                out.push(Row {
                    of: None,
                    budget: None,
                    works: false,
                    id: None,
                    name,
                    strong: true,
                    indent: *level,
                    work: other.map_or_else(work, |o| total(p, o.figure, &days)),
                    over_anywhere: false,
                    days,
                    over: None,
                });
                continue;
            }
        };
        let Some(t) = p.tasks.get(i) else { continue };
        let indent = if grouped { 0 } else { usize::try_from(sheet.level(i).saturating_sub(1).min(20)).unwrap_or(0) };
        let under = p.tasks.get(i..outline.subtree_end(i)).unwrap_or_default();
        let days: Vec<_> = under.iter().flat_map(days_of).collect();
        out.push(Row {
            of: (other.is_some_and(|o| o.figure == DayFigure::ActualCost) && !sheet.is_summary(i)).then_some((t.id, THE_TASK)),
            budget: None,
            works: false,
            id: Some(i.saturating_add(1)),
            name: Cow::Borrowed(&t.name),
            strong: sheet.is_summary(i),
            indent,
            work: other.map_or_else(|| sheet.cell(i, Column::Work), |o| total(p, o.figure, &days)),
            over_anywhere: false,
            days,
            over: None,
        });
        for a in assigned.get(&t.id).into_iter().flatten() {
            let name = names.get(&a.resource).copied().unwrap_or_default();
            let days = match other {
                Some(o) => o.assignment(t.id, a.resource),
                None => worked.get(&t.id).and_then(|w| w.iter().find(|(r, _)| *r == a.resource)).map(|(_, d)| *d),
            };
            let mut row = assignment(p, a, name, indent.saturating_add(1), days);
            if let Some(o) = other {
                row.work = total(p, o.figure, &row.days);
            }
            out.push(row);
        }
    }
    out
}

/// The project as a whole, which budgets are on.
const THE_PROJECT: TaskId = TaskId(0);

/// A task as a whole, whose actual cost is typed by day.
const THE_TASK: ResourceId = ResourceId(0);

/// A day's work being typed.
pub(crate) struct DayEdit {
    of: (TaskId, ResourceId),
    day: Date,
    /// The work, the work done or the actual cost.
    figure: DayFigure,
    text: String,
    /// It has yet to be given the keyboard.
    new: bool,
}

#[cfg(test)]
impl DayEdit {
    pub(crate) fn is_done(&self) -> bool {
        self.figure == DayFigure::ActualWork
    }
}

impl App {
    /// Resource Usage, or Task Usage with `tasks`.
    pub(crate) fn usage_view(&mut self, ui: &mut egui::Ui, tasks: bool) {
        let t = Tokens::get(ui.ctx());
        ui.horizontal(|ui| {
            let l = ui.label(tl!("Show"));
            let names: Vec<&str> = self.usage_figures.iter().map(|f| tl!(f.name())).collect();
            let combo = egui::ComboBox::from_id_salt("usage_figure").width(180.0).height(ROW_H * 12.0).selected_text(names.join(", ")).truncate();
            let shown = combo.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show_ui(ui, |ui| {
                for f in DayFigure::ALL {
                    let mut on = self.usage_figures.contains(&f);
                    // The last one stays.
                    let last = on && self.usage_figures.len() == 1;
                    if ui.add_enabled(!last, egui::Checkbox::new(&mut on, tl!(f.name()))).changed() {
                        self.usage_figures =
                            DayFigure::ALL.into_iter().filter(|x| if *x == f { on } else { self.usage_figures.contains(x) }).collect();
                    }
                }
            });
            shown.response.labelled_by(l.id);
        });
        let figures = self.usage_figures.clone();
        let mut edit = self.day_edit.take();
        let mut typed = None;
        let p = &self.session.project;
        if p.resources.is_empty() && !tasks {
            ui.add_space(12.0);
            ui.label(RichText::new(tl!("No resources yet. Add them in the Resource Sheet.")).color(t.text_dim));
            return;
        }
        let usage = self.session.usage();
        if let Err(e) = &usage {
            ui.label(RichText::new(e.to_string()).color(t.text_dim));
        }
        let usage = usage.ok();
        let rows_of = |figure: DayFigure| {
            let other = if figure == DayFigure::Work { None } else { self.session.day_amounts().ok().map(|days| Other { figure, days }) };
            if tasks {
                by_task(p, self.session.schedule.as_ref().ok(), usage, (self.session.rows(), self.session.group_totals()), other.as_ref())
            } else {
                by_resource(p, usage, other.as_ref())
            }
        };
        // The same rows for each figure, a line of each in turn.
        let each: Vec<(DayFigure, Vec<Row<'_>>)> = figures.iter().map(|f| (*f, rows_of(*f))).collect();
        let several = each.len() > 1;
        let count = each.first().map_or(0, |(_, rows)| rows.len());
        let lines = (0..count).flat_map(|i| each.iter().enumerate().filter_map(move |(k, (figure, rows))| Some((k == 0, *figure, rows.get(i)?))));
        // Amounts of money take more room than hours.
        let money = figures.iter().any(|f| !matches!(f, DayFigure::Work | DayFigure::ActualWork));
        let heading = if several { "Total" } else { figures.first().map_or("", |f| f.name()) };
        let mut scale = timescale::Scale::for_project(p.start, self.usage_day_w, p.options.periods);
        scale.day_w *= if money { 1.8 } else { 1.0 };
        let finish = self.session.schedule.as_ref().map_or(p.start, |s| s.finish);
        let chart_w = timescale::chart_width(scale, finish, ui.clip_rect().width());
        egui::Grid::new(("usage", tasks, several)).striped(true).min_row_height(ROW_H).min_col_width(0.0).show(ui, |ui| {
            ui.add_sized([ID_W, ROW_H], egui::Label::new(RichText::new(tl!("ID")).strong()));
            ui.add_sized([NAME_W, ROW_H], egui::Label::new(RichText::new(if tasks { tl!("Task Name") } else { tl!("Resource Name") }).strong()));
            if several {
                ui.add_sized([DETAIL_W, ROW_H], egui::Label::new(RichText::new(tl!("Details")).strong()));
            }
            let (rect, r) = ui.allocate_exact_size(Vec2::new(WORK_W, ROW_H), Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tl!(heading)));
            let font = egui::TextStyle::Body.resolve(ui.style());
            ui.painter().text(
                rect.right_center() - Vec2::new(6.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                tl!(heading),
                font,
                ui.visuals().strong_text_color(),
            );
            let (header, _) = ui.allocate_exact_size(Vec2::new(chart_w, timescale::TIER_H * 2.0), Sense::hover());
            timescale::header(ui, header, scale);
            ui.end_row();
            for (first, figure, row) in lines {
                let colour = if row.over_anywhere { t.overallocated } else { t.text };
                let font = egui::TextStyle::Body.resolve(ui.style());
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ID_W, ROW_H), Sense::hover());
                if let Some(n) = row.id.filter(|_| first) {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n.to_string(), font.clone(), colour);
                }
                let (rect, r) = ui.allocate_exact_size(Vec2::new(NAME_W, ROW_H), Sense::hover());
                if first {
                    name_cell(ui, rect, r, row, colour);
                }
                if several {
                    ui.add_sized([DETAIL_W, ROW_H], egui::Label::new(RichText::new(tl!(figure.name())).color(t.text_dim)));
                }
                let (rect, _) = ui.allocate_exact_size(Vec2::new(WORK_W, ROW_H), Sense::hover());
                ui.painter().with_clip_rect(rect).text(
                    rect.right_center() - Vec2::new(6.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    &row.work,
                    font,
                    colour,
                );
                let rect = cells(ui, p, scale, chart_w, row, figure, &t);
                let can_type = |of: &(TaskId, ResourceId)| match figure {
                    DayFigure::Work | DayFigure::ActualWork => row.works,
                    DayFigure::ActualCost => p.options.actual_costs.by_hand || p.task(of.0).is_ok_and(|t| t.is_complete()),
                    DayFigure::Cost | DayFigure::CumulativeCost => false,
                    _ if figure.is_budget() => true,
                    _ => false,
                };
                if let Some(of) = row.of.filter(can_type) {
                    typed = typed.take().or(day_cell(ui, p, scale, rect, (of, figure), row, &mut edit));
                }
                ui.end_row();
            }
        });
        self.day_edit = edit;
        if let Some(DayEdit { of: (task, resource), day, figure, text, .. }) = typed {
            // Emptied is none.
            let work = if text.trim().is_empty() { "0" } else { text.trim() };
            if figure.is_budget() {
                let mut params = serde_json::json!({"resource": resource.0, "date": day.to_string(), "amount": text.trim()});
                if figure.is_baseline_budget() {
                    params["baseline"] = 0.into();
                }
                self.run("resource.setDayBudget", params);
                return;
            }
            if figure == DayFigure::ActualCost {
                let currency = &self.session.project.currency;
                match projectcraft_engine::model::parse_money(work, &currency.symbol, currency.digits) {
                    Ok(cost) => {
                        if resource == THE_TASK {
                            self.run("task.setDayActualCost", serde_json::json!({"id": task.0, "date": day.to_string(), "cost": cost}));
                            return;
                        }
                        let params = serde_json::json!({"task": task.0, "resource": resource.0, "date": day.to_string(), "cost": cost});
                        self.run("assignment.setDayActualCost", params);
                    }
                    Err(e) => self.status = e.to_string(),
                }
                return;
            }
            let command = if figure == DayFigure::ActualWork { "assignment.setDayActualWork" } else { "assignment.setDayWork" };
            self.run(command, serde_json::json!({"task": task.0, "resource": resource.0, "date": day.to_string(), "work": work}));
        }
    }
}

/// A row's name, in the cell `rect` that `r` is.
fn name_cell(ui: &mut egui::Ui, rect: egui::Rect, r: egui::Response, row: &Row<'_>, colour: crate::theme::Colour) {
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &row.name));
    let lead = 4.0 + INDENT_W * row.indent as f32;
    let name = RichText::new(row.name.as_ref());
    let name = if row.strong { name.strong() } else { name };
    let galley = egui::WidgetText::from(name.color(colour)).into_galley(ui, Some(egui::TextWrapMode::Truncate), NAME_W - lead, egui::TextStyle::Body);
    ui.painter().galley(rect.left_center() + Vec2::new(lead, -galley.size().y / 2.0), galley, colour);
    if row.over_anywhere {
        r.on_hover_text(tl!("Overallocated: red days have more work than Max Units allow on this resource's calendar"));
    }
}

/// Typing an assignment's work on a day, or (`of`'s second) the work done or its actual cost: a click opens its cell, Enter or leaving it takes what
/// is typed and Escape doesn't. Only where the timescale shows days. What was typed, once done.
fn day_cell(
    ui: &mut egui::Ui,
    p: &Project,
    scale: timescale::Scale,
    rect: egui::Rect,
    (of, figure): ((TaskId, ResourceId), DayFigure),
    row: &Row<'_>,
    edit: &mut Option<DayEdit>,
) -> Option<DayEdit> {
    let clip = ui.clip_rect().intersect(rect);
    if timescale::tiers(scale.day_w).1 != timescale::Unit::Day || !clip.is_positive() {
        return None;
    }
    let days = timescale::spans(scale, timescale::Unit::Day, clip.left() - rect.left(), clip.right() - rect.left());
    let cell = |x0: f32, x1: f32| egui::Rect::from_min_max(egui::pos2(rect.left() + x0, rect.top()), egui::pos2(rect.left() + x1, rect.bottom()));
    let mut done = None;
    let r = ui.interact(clip, ui.scope_id().with(("day_work", of.0.0, of.1.0, figure.name())), Sense::click());
    let name = match figure {
        _ if figure.is_baseline_budget() => tl!("Baseline budget by day: {name}"),
        _ if figure.is_budget() => tl!("Budget by day: {name}"),
        DayFigure::ActualCost => tl!("Actual cost by day: {name}"),
        DayFigure::ActualWork => tl!("Actual work by day: {name}"),
        _ => tl!("Work by day: {name}"),
    };
    let name = crate::i18n::fmt(name, &[("name", &row.name)]);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    let r = r.on_hover_text(match figure {
        _ if figure.is_baseline_budget() => tl!("Click a day to change what the baseline saved for it; the budget now stays"),
        _ if figure.is_budget() => tl!("Click a day to type its budget; the other days keep theirs"),
        DayFigure::ActualCost => tl!("Click a day to type what it cost; the other days keep theirs"),
        DayFigure::ActualWork => tl!("Click a day to type the work done; what is left of the day comes after the rest"),
        _ => tl!("Click a day to type its work; none splits this work there"),
    });
    if r.clicked()
        && let Some(at) = r.interact_pointer_pos()
        && let Some((day, ..)) = days.iter().find(|(_, x0, x1)| cell(*x0, *x1).x_range().contains(at.x))
    {
        let work: i64 = row.days.iter().filter_map(|d| d.get(day)).fold(0, |a, w| a.saturating_add(*w));
        let text = match figure {
            _ if work <= 0 => String::new(),
            _ if figure.is_budget() => row.budget.map_or_else(String::new, |r| p.budget_part_text(r, work)),
            DayFigure::ActualCost => p.currency.format(work),
            _ => assign::work_text(work, p),
        };
        // One being typed elsewhere is taken as it is.
        done = done.or(edit.replace(DayEdit { of, day: *day, figure, text, new: true }));
    }
    if let Some(e) = edit.as_mut().filter(|e| e.of == of && e.figure == figure)
        && let Some((_, x0, x1)) = days.iter().find(|(d, ..)| *d == e.day)
    {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(cell(*x0, x1.max(x0 + 40.0))));
        let r = child.add_sized(child.max_rect().size(), egui::TextEdit::singleline(&mut e.text).margin(egui::Margin::symmetric(2, 0)));
        let name = match figure {
            _ if figure.is_baseline_budget() => tl!("Baseline budget on {date}"),
            _ if figure.is_budget() => tl!("Budget on {date}"),
            DayFigure::ActualCost => tl!("Actual cost on {date}"),
            _ => tl!("Work on {date}"),
        };
        let name = crate::i18n::fmt(name, &[("date", &crate::dates::show(e.day))]);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name));
        if std::mem::take(&mut e.new) {
            r.request_focus();
        } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            *edit = None;
        } else if r.lost_focus() {
            done = edit.take();
        }
    }
    done
}

/// One row's timescale: the non-working days shaded, a line between units, and the work in each
/// unit on screen; a resource's units over Max Units on a red ground in red.
fn cells(ui: &mut egui::Ui, p: &Project, scale: timescale::Scale, chart_w: f32, row: &Row<'_>, figure: DayFigure, t: &Tokens) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(chart_w, ROW_H), Sense::hover());
    let full = rect.expand2(Vec2::new(0.0, ui.spacing().item_spacing.y / 2.0));
    if scale.day_w >= 4.0 {
        timescale::shade(ui, full, scale, &p.calendar);
    }
    let clip = ui.clip_rect().intersect(rect);
    if !clip.is_positive() {
        return rect;
    }
    let unit = timescale::tiers(scale.day_w).1;
    let (left, right) = (clip.left() - rect.left(), clip.right() - rect.left());
    let painter = ui.painter_at(full);
    let font = egui::TextStyle::Body.resolve(ui.style());
    for (from, x0, x1) in timescale::spans(scale, unit, left, right) {
        let cell = egui::Rect::from_min_max(egui::pos2(rect.left() + x0, full.top()), egui::pos2(rect.left() + x1, full.bottom()));
        painter.line_segment([cell.left_top(), cell.left_bottom()], Stroke::new(1.0, t.border));
        let span = ((x1 - x0) / scale.day_w).round().max(1.0) as i64;
        let Some(to) = from.add_days(span) else { continue };
        // A running total goes on to the end of what it adds up.
        let running = figure == DayFigure::CumulativeCost;
        if running && !row.days.iter().any(|d| d.range(from..).next().is_some()) {
            continue;
        }
        let up_to = |d: &BTreeMap<Date, i64>| -> i64 {
            if running {
                d.range(..to).fold(0, |a, (_, w)| a.saturating_add(*w))
            } else {
                d.range(from..to).fold(0, |a, (_, w)| a.saturating_add(*w))
            }
        };
        let work = row.days.iter().fold(0i64, |a, d| a.saturating_add(up_to(d)));
        if work <= 0 {
            continue;
        }
        let over = row.over.is_some_and(|o| o.range(from..to).next().is_some());
        if over {
            painter.rect_filled(cell.shrink2(Vec2::new(1.0, 1.5)), 2.0, t.overallocated_fill);
        }
        let text = if matches!(figure, DayFigure::Work | DayFigure::ActualWork) {
            assign::work_text(work, p)
        } else if let Some(r) = row.budget.filter(|r| r.kind != ResourceType::Cost) {
            p.budget_part_text(r, work)
        } else {
            let text = p.currency.format(work);
            // Whole amounts without their zeros, to fit.
            let zeros = format!(".{}", "0".repeat(usize::try_from(p.currency.digits).unwrap_or(0)));
            text.replacen(&zeros, "", usize::from(p.currency.digits > 0))
        };
        let colour = if over { t.overallocated } else { t.text };
        let galley = painter.layout_no_wrap(text, font.clone(), colour);
        // A number too wide for its unit is dots rather than overlapping the next: there is one there.
        let fits = |g: &egui::Galley| g.size().x <= cell.width() - 4.0;
        let galley = if fits(&galley) { galley } else { painter.layout_no_wrap("…".to_owned(), font.clone(), colour) };
        if fits(&galley) {
            painter.galley(egui::pos2(cell.right() - 3.0 - galley.size().x, cell.center().y - galley.size().y / 2.0), galley, colour);
        }
    }
    rect
}
