//! The Network Diagram view, as Microsoft Project's: a box for each task the sheet shows, placed
//! left to right by its links, and a line for each link. A click selects a task, a double click
//! opens Task Information. The Descriptive Network Diagram says more in each box, and the
//! Relationship Diagram shows the selected task between those it follows and those that follow it.

use std::collections::HashMap;

use egui::{Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use projectcraft_engine::interchange::views::{Place, layout, network_path, related};
use projectcraft_engine::model::{Column, SheetText, TaskId};

use crate::theme::Tokens;
use crate::{App, View};

const BOX: Vec2 = Vec2::new(168.0, 58.0);
/// A box with every line of the Descriptive Network Diagram.
const DESCRIBED: Vec2 = Vec2::new(230.0, 92.0);
const GAP: Vec2 = Vec2::new(44.0, 22.0);

impl App {
    pub(crate) fn network_diagram(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let p = &self.session.project;
        let Ok(schedule) = &self.session.schedule else {
            ui.label(RichText::new(tl!("Nothing to show: the plan can't be scheduled.")).color(t.text_dim));
            return;
        };
        // lean: laid out anew each frame, one pass over the tasks and links; keep it with the
        // session's rows if a very large plan slows.
        let rows: Vec<usize> = self.session.rows().tasks().collect();
        let described = self.view == View::DescriptiveNetwork;
        let size_of = if described { DESCRIBED } else { BOX };
        // The task selected, or the first.
        let of = self.sel.cursor.and_then(|id| p.row_of(id)?.checked_sub(1)).or(rows.first().copied()).filter(|_| self.view == View::Relationships);
        let places = of.map_or_else(|| layout(p, &rows), |row| related(p, row));
        let middle = of.and_then(|row| p.tasks.get(row)).map(|t| t.id);
        let across = places.iter().map(|a| a.column).max().unwrap_or(0).saturating_add(1);
        let down = places.iter().map(|a| a.line).max().unwrap_or(0).saturating_add(1);
        let pitch = size_of + GAP;
        let size = Vec2::new(across as f32 * pitch.x + 16.0, down as f32 * pitch.y + 16.0);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let spot = |a: &Place| Rect::from_min_size(area.min + Vec2::new(8.0 + a.column as f32 * pitch.x, 8.0 + a.line as f32 * pitch.y), size_of);
        let clip = ui.clip_rect();
        let boxes: HashMap<TaskId, Rect> = places.iter().filter_map(|a| p.tasks.get(a.row).map(|t| (t.id, spot(a)))).collect();
        let critical = |id: TaskId| schedule.tasks.get(&id).is_some_and(|d| d.critical);
        // The links first, under the boxes.
        for task in places.iter().filter_map(|a| p.tasks.get(a.row)) {
            let Some(to) = boxes.get(&task.id) else { continue };
            for l in task.preds.iter().filter(|l| middle.is_none_or(|m| m == l.pred || m == task.id)) {
                let Some(from) = boxes.get(&l.pred).filter(|from| from.union(*to).expand(GAP.x).intersects(clip)) else { continue };
                let colour = if critical(l.pred) && critical(task.id) { t.bar_critical } else { t.text_dim };
                let edges = |r: &Rect| (r.left(), r.top(), r.right(), r.bottom());
                let (path, head) = network_path(edges(from), edges(to), l.kind, (GAP.x, GAP.y), 7.0);
                let points = |list: &[(f32, f32)]| list.iter().map(|(x, y)| pos2(*x, *y)).collect::<Vec<_>>();
                ui.painter().add(Shape::line(points(&path), Stroke::new(1.25, colour)));
                ui.painter().add(Shape::convex_polygon(points(&head), colour, Stroke::NONE));
            }
        }
        let sheet = SheetText::new(p, Some(schedule));
        let mut clicked = None;
        for a in &places {
            let r = spot(a);
            let Some(task) = p.tasks.get(a.row).filter(|_| r.intersects(clip)) else { continue };
            let summary = sheet.is_summary(a.row);
            let response = ui.interact(r, ui.scope_id().with(("network", task.id.0)), Sense::click());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &task.name));
            if response.clicked() || response.double_clicked() {
                clicked = Some((task.id, response.double_clicked()));
            }
            let picked = self.sel.is_selected(task.id);
            let d = schedule.tasks.get(&task.id);
            let round = if d.is_some_and(|d| d.milestone) { 14.0 } else { 3.0 };
            let edge = if critical(task.id) {
                t.bar_critical
            } else if summary {
                t.bar_summary
            } else {
                t.bar
            };
            let ground = if picked {
                t.row_selected
            } else if summary {
                t.pressed
            } else {
                t.window
            };
            ui.painter().rect(r, round, ground, Stroke::new(if summary { 2.0 } else { 1.5 }, edge), egui::StrokeKind::Inside);
            let mut y = r.top() + 6.0;
            let dates = d.map_or_else(String::new, |d| crate::dates::span(d.start, d.finish));
            let id = format!("{} {}  ·  {}", tl!("ID"), a.row.saturating_add(1), sheet.cell(a.row, Column::Duration));
            let mut lines = vec![(task.name.clone(), t.text, egui::TextStyle::Body), (id, t.text_dim, egui::TextStyle::Small)];
            lines.push((dates, t.text_dim, egui::TextStyle::Small));
            if described {
                let done = d.map_or_else(String::new, |d| format!("{}%", d.percent_complete));
                let more =
                    [(tl!("% Complete"), done), (tl!("Resource Names"), p.resource_names(task.id)), (tl!("Cost"), sheet.cell(a.row, Column::Cost))];
                lines.extend(more.map(|(name, value)| (format!("{name}: {value}"), t.text_dim, egui::TextStyle::Small)));
            }
            for (text, colour, style) in lines {
                let galley = egui::WidgetText::from(RichText::new(text)).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 16.0, style);
                let h = galley.size().y;
                ui.painter().galley_with_override_text_color(pos2(r.left() + 8.0, y), galley, colour);
                y += h + 1.0;
            }
        }
        self.pick_task(clicked);
    }
}
