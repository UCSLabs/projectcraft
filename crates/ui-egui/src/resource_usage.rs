//! The Resource Usage and Task Usage views, as Microsoft Project's. Resource Usage: each resource with its assignments under it,
//! their total work, and their work on the timescale, day by day (or week by week, month by month
//! as the timescale is zoomed out). A work resource's cells are red where its work is over its
//! Max Units on its calendar, and its name is red when that happens on any day. Materials and
//! cost resources are listed with what their assignments use, with nothing on the timescale.
//!
//! Task Usage: each task the sheet shows with its assignments under it, a summary's work the sum of
//! its subtasks'.
//!
//! They only show: the usage comes from the scheduler ([`projectcraft_engine::Session::usage`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use egui::{RichText, Sense, Stroke, Vec2};
use projectcraft_engine::model::{
    Assignment, Column, Date, Outline, Project, ResourceId, ResourceType, Schedule, SheetText, ShownRow, ShownRows, TaskId, Usage,
};

use crate::theme::Tokens;
use crate::{App, ID_W, INDENT_W, ROW_H, assign, timescale};

const NAME_W: f32 = 220.0;
const WORK_W: f32 = 80.0;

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

/// Each resource in Resource Sheet order, then its assignments in the project's order.
fn by_resource<'a>(p: &'a Project, usage: Option<&'a Usage>) -> Vec<Row<'a>> {
    let mut out = Vec::new();
    for (i, r) in p.resources.iter().enumerate() {
        let u = usage.and_then(|u| u.resource(r.id));
        out.push(Row {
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
fn by_task<'a>(p: &'a Project, s: Option<&'a Schedule>, usage: Option<&'a Usage>, shown: &'a ShownRows) -> Vec<Row<'a>> {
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
    let mut out = Vec::new();
    for row in &shown.rows {
        let i = match row {
            ShownRow::Task(i) => *i,
            ShownRow::Group { level, title, .. } => {
                let name = Cow::Borrowed(title.as_str());
                out.push(Row {
                    id: None,
                    name,
                    strong: true,
                    indent: *level,
                    work: String::new(),
                    over_anywhere: false,
                    days: Vec::new(),
                    over: None,
                });
                continue;
            }
        };
        let Some(t) = p.tasks.get(i) else { continue };
        let indent = if grouped { 0 } else { usize::try_from(sheet.level(i).saturating_sub(1).min(20)).unwrap_or(0) };
        let under = p.tasks.get(i..outline.subtree_end(i)).unwrap_or_default();
        out.push(Row {
            id: Some(i.saturating_add(1)),
            name: Cow::Borrowed(&t.name),
            strong: sheet.is_summary(i),
            indent,
            work: sheet.cell(i, Column::Work),
            over_anywhere: false,
            days: under.iter().filter_map(|t| worked.get(&t.id)).flatten().map(|(_, d)| *d).collect(),
            over: None,
        });
        for a in assigned.get(&t.id).into_iter().flatten() {
            let days = worked.get(&t.id).and_then(|w| w.iter().find(|(r, _)| *r == a.resource)).map(|(_, d)| *d);
            out.push(assignment(p, a, names.get(&a.resource).copied().unwrap_or_default(), indent.saturating_add(1), days));
        }
    }
    out
}

impl App {
    /// Resource Usage, or Task Usage with `tasks`.
    pub(crate) fn usage_view(&mut self, ui: &mut egui::Ui, tasks: bool) {
        let t = Tokens::get(ui.ctx());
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
        let rows = if tasks { by_task(p, self.session.schedule.as_ref().ok(), usage.ok(), self.session.rows()) } else { by_resource(p, usage.ok()) };
        let scale = timescale::Scale::for_project(p.start, self.usage_day_w, p.options.periods);
        let finish = self.session.schedule.as_ref().map_or(p.start, |s| s.finish);
        let chart_w = timescale::chart_width(scale, finish, ui.clip_rect().width());
        egui::Grid::new(("usage", tasks)).striped(true).min_row_height(ROW_H).min_col_width(0.0).show(ui, |ui| {
            ui.add_sized([ID_W, ROW_H], egui::Label::new(RichText::new(tl!("ID")).strong()));
            ui.add_sized([NAME_W, ROW_H], egui::Label::new(RichText::new(if tasks { tl!("Task Name") } else { tl!("Resource Name") }).strong()));
            let (rect, r) = ui.allocate_exact_size(Vec2::new(WORK_W, ROW_H), Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tl!("Work")));
            let font = egui::TextStyle::Body.resolve(ui.style());
            ui.painter().text(
                rect.right_center() - Vec2::new(6.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                tl!("Work"),
                font,
                ui.visuals().strong_text_color(),
            );
            let (header, _) = ui.allocate_exact_size(Vec2::new(chart_w, timescale::TIER_H * 2.0), Sense::hover());
            timescale::header(ui, header, scale);
            ui.end_row();
            for row in &rows {
                let colour = if row.over_anywhere { t.overallocated } else { t.text };
                let font = egui::TextStyle::Body.resolve(ui.style());
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ID_W, ROW_H), Sense::hover());
                if let Some(n) = row.id {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n.to_string(), font.clone(), colour);
                }
                let (rect, r) = ui.allocate_exact_size(Vec2::new(NAME_W, ROW_H), Sense::hover());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &row.name));
                let lead = 4.0 + INDENT_W * row.indent as f32;
                let name = RichText::new(row.name.as_ref());
                let name = if row.strong { name.strong() } else { name };
                let galley = egui::WidgetText::from(name.color(colour)).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    NAME_W - lead,
                    egui::TextStyle::Body,
                );
                ui.painter().galley(rect.left_center() + Vec2::new(lead, -galley.size().y / 2.0), galley, colour);
                if row.over_anywhere {
                    r.on_hover_text(tl!("Overallocated: red days have more work than Max Units allow on this resource's calendar"));
                }
                let (rect, _) = ui.allocate_exact_size(Vec2::new(WORK_W, ROW_H), Sense::hover());
                ui.painter().with_clip_rect(rect).text(
                    rect.right_center() - Vec2::new(6.0, 0.0),
                    egui::Align2::RIGHT_CENTER,
                    &row.work,
                    font,
                    colour,
                );
                cells(ui, p, scale, chart_w, row, &t);
                ui.end_row();
            }
        });
    }
}

/// One row's timescale: the non-working days shaded, a line between units, and the work in each
/// unit on screen; a resource's units over Max Units on a red ground in red.
fn cells(ui: &mut egui::Ui, p: &Project, scale: timescale::Scale, chart_w: f32, row: &Row<'_>, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(chart_w, ROW_H), Sense::hover());
    let full = rect.expand2(Vec2::new(0.0, ui.spacing().item_spacing.y / 2.0));
    if scale.day_w >= 4.0 {
        timescale::shade(ui, full, scale, &p.calendar);
    }
    let clip = ui.clip_rect().intersect(rect);
    if !clip.is_positive() {
        return;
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
        let work = row.days.iter().flat_map(|d| d.range(from..to)).fold(0i64, |a, (_, w)| a.saturating_add(*w));
        if work <= 0 {
            continue;
        }
        let over = row.over.is_some_and(|o| o.range(from..to).next().is_some());
        if over {
            painter.rect_filled(cell.shrink2(Vec2::new(1.0, 1.5)), 2.0, t.overallocated_fill);
        }
        let text = assign::work_text(work, p);
        let colour = if over { t.overallocated } else { t.text };
        let galley = painter.layout_no_wrap(text, font.clone(), colour);
        // A number too wide for its unit is left out rather than overlapping the next.
        if galley.size().x <= cell.width() - 4.0 {
            painter.galley(egui::pos2(cell.right() - 3.0 - galley.size().x, cell.center().y - galley.size().y / 2.0), galley, colour);
        }
    }
}
