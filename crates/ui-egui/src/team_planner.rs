//! The Team Planner view, as Microsoft Project's: a row for each work resource with their
//! assignments as bars on the timescale, days over their Max Units marked, and the tasks nobody
//! is assigned to at the bottom. Dragging a bar sideways moves the task's start, as typing one
//! does; dragging it to another row gives the work to that resource. Each is one command.

use egui::{Rect, RichText, Sense, Stroke, Vec2, pos2};
use projectcraft_engine::interchange::views::lanes;
use projectcraft_engine::model::{ResourceId, ResourceType, TaskId};
use serde_json::json;

use crate::theme::Tokens;
use crate::timeline::bar_text;
use crate::{App, Field, timescale};

const NAME_W: f32 = 180.0;
const LANE_H: f32 = 22.0;

/// A bar: its task, whose row it is on, and where it runs.
struct Work {
    task: TaskId,
    from: f32,
    to: f32,
}

/// What dropping a bar asks for: so many days later, and on to another row.
#[derive(Debug, PartialEq, Eq)]
struct Drop {
    task: TaskId,
    from: Option<ResourceId>,
    to: Option<ResourceId>,
    days: i64,
}

impl App {
    pub(crate) fn team_planner(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let p = &self.session.project;
        let Ok(schedule) = &self.session.schedule else {
            ui.label(RichText::new(tl!("Nothing to show: the plan can't be scheduled.")).color(t.text_dim));
            return;
        };
        let scale = timescale::Scale::for_project(p.start, self.usage_day_w, p.options.periods);
        let chart_w = timescale::chart_width(scale, schedule.finish, ui.clip_rect().right() - ui.min_rect().left() - NAME_W);
        let outline = projectcraft_engine::model::Outline::of(p);
        let x = |m| timescale::moment_x(scale, &p.calendar, m);
        let mut assigned = std::collections::BTreeSet::new();
        let mut rows: Vec<(Option<ResourceId>, &str, Vec<Work>)> = Vec::new();
        for r in p.resources.iter().filter(|r| r.kind == ResourceType::Work) {
            let mine = p.assignments.iter().filter(|a| a.resource == r.id).filter_map(|a| {
                assigned.insert(a.task);
                let d = schedule.tasks.get(&a.task)?;
                let (from, to) = schedule.assignments.get(&(a.task, a.resource)).copied().unwrap_or((d.start_at, d.finish_at));
                Some(Work { task: a.task, from: x(from), to: x(to) })
            });
            rows.push((Some(r.id), &r.name, mine.collect()));
        }
        let left = p.tasks.iter().enumerate().filter(|(i, task)| !assigned.contains(&task.id) && !outline.is_summary(*i));
        let left = left.filter_map(|(_, task)| schedule.tasks.get(&task.id).map(|d| Work { task: task.id, from: x(d.start_at), to: x(d.finish_at) }));
        rows.push((None, tl!("Unassigned Tasks"), left.collect()));

        let (head, _) = ui.allocate_exact_size(Vec2::new(NAME_W + chart_w, timescale::TIER_H * 2.0), Sense::hover());
        timescale::header(ui, Rect::from_min_max(pos2(head.left() + NAME_W, head.top()), head.max), scale);
        ui.spacing_mut().item_spacing.y = 0.0;
        let body = egui::TextStyle::Body.resolve(ui.style());
        let usage = self.session.usage().ok();
        let mut clicked = None;
        // How far the bar held has been dragged: egui forgets where a drag began as it ends.
        let mut pulled = self.team_pull;
        let mut held: Option<(TaskId, Option<ResourceId>, Rect, bool)> = None;
        // Each row's place, to find the one a bar is dropped on.
        let mut places: Vec<(Option<ResourceId>, egui::Rangef)> = Vec::new();
        for (who, name, mut work) in rows {
            work.sort_by(|a, b| a.from.total_cmp(&b.from).then(a.task.cmp(&b.task)));
            let on = lanes(&work.iter().map(|w| (w.from, w.to.max(w.from + 6.0))).collect::<Vec<_>>());
            let lines = on.iter().max().map_or(1, |n| n.saturating_add(1));
            let (row, _) = ui.allocate_exact_size(Vec2::new(NAME_W + chart_w, lines as f32 * LANE_H + 6.0), Sense::hover());
            places.push((who, row.y_range()));
            if !ui.is_rect_visible(row) {
                continue;
            }
            let chart = Rect::from_min_max(pos2(row.left() + NAME_W, row.top()), row.max);
            if scale.day_w >= 4.0 {
                timescale::shade(ui, chart, scale, &p.calendar);
            }
            let used = who.and_then(|id| usage.and_then(|u| u.resource(id)));
            for d in used.iter().flat_map(|u| &u.over).filter(|d| timescale::in_range(scale, **d)) {
                let x = chart.left() + scale.x(*d);
                ui.painter().rect_filled(Rect::from_x_y_ranges(x..=x + scale.day_w, row.y_range()), 0.0, t.overallocated_fill);
            }
            ui.painter().hline(row.x_range(), row.bottom(), Stroke::new(1.0, t.border));
            let colour = if used.is_some_and(|u| u.is_overallocated()) { t.overallocated } else { t.text };
            let text = egui::WidgetText::from(RichText::new(name)).into_galley(ui, Some(egui::TextWrapMode::Truncate), NAME_W - 12.0, body.clone());
            ui.painter().galley_with_override_text_color(row.left_top() + Vec2::new(6.0, 5.0), text, colour);
            for (w, lane) in work.iter().zip(on) {
                let y = row.top() + 3.0 + lane as f32 * LANE_H;
                let bar = Rect::from_min_max(pos2(chart.left() + w.from, y), pos2(chart.left() + w.to.max(w.from + 6.0), y + LANE_H - 3.0));
                let (Ok(task), Some(d)) = (p.task(w.task), schedule.tasks.get(&w.task)) else { continue };
                let r = ui.interact(bar, ui.scope_id().with(("team", who.map(|r| r.0), w.task.0)), Sense::click_and_drag());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}: {}", task.name)));
                if r.clicked() || r.double_clicked() {
                    clicked = Some((w.task, r.double_clicked()));
                }
                if r.dragged() || r.drag_stopped() {
                    held = Some((w.task, who, bar, r.drag_stopped()));
                    pulled = if r.drag_started() { Vec2::ZERO } else { pulled } + r.drag_delta();
                } else {
                    r.on_hover_text(format!("{}\n{}", task.name, crate::dates::span(d.start, d.finish)));
                }
                let colour = if d.inactive {
                    t.text_disabled
                } else if d.critical {
                    t.bar_critical
                } else {
                    t.bar
                };
                ui.painter().rect_filled(bar, 3.0, colour);
                if self.sel.is_selected(w.task) {
                    ui.painter().rect_stroke(bar, 3.0, Stroke::new(2.0, t.text), egui::StrokeKind::Outside);
                }
                bar_text(ui, ui.painter(), bar, &task.name, t.surface);
            }
        }
        ui.add_space(16.0);
        let mut drop = None;
        if let Some((task, from, bar, done)) = held {
            // Whole days, and the row it is over.
            let days = (pulled.x / scale.day_w).round();
            let ghost = bar.translate(Vec2::new(days * scale.day_w, pulled.y));
            let over = places.iter().find(|(_, y)| y.contains(ghost.center().y));
            ui.painter().rect(ghost, 3.0, t.row_selected, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
            if done {
                drop = Some(Drop { task, from, to: over.map_or(from, |(who, _)| *who), days: days as i64 });
            }
        }
        self.team_pull = pulled;
        self.pick_task(clicked);
        if let Some(d) = drop {
            self.drop_work(&d);
        }
    }

    /// Runs what a dropped bar asks for: the row first, then the start.
    fn drop_work(&mut self, d: &Drop) {
        self.sel.select_only(d.task);
        let start = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&d.task)).map(|x| x.start);
        let moved = match (d.from, d.to) {
            (from, to) if from == to => true,
            (Some(from), Some(to)) => self.run("assignment.move", json!({"task": d.task.0, "resource": from.0, "to": to.0})),
            (None, Some(to)) => self.run("assignment.add", json!({"task": d.task.0, "resource": to.0})),
            (Some(from), None) => self.run("assignment.remove", json!({"task": d.task.0, "resource": from.0})),
            (None, None) => true,
        };
        if let Some(start) = start.filter(|_| moved && d.days != 0).and_then(|s| s.add_days(d.days)) {
            self.commit(d.task, Field::Start, start.to_string());
        }
    }
}
