//! The Timeline, as Microsoft Project's: a band above any view with the whole project across the
//! window, and on it the tasks chosen to show there (`task.setOnTimeline`), saved with the project.

use egui::{Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use projectcraft_engine::model::{Date, TaskId};
use serde_json::json;

use crate::theme::Tokens;
use crate::timescale::{Scale, Unit, spans};
use crate::{App, working_time};

const LANE_H: f32 = 20.0;
/// Lines of tasks shown; more scroll.
const MAX_H: f32 = 150.0;

/// The line each stretch goes on, the first with room; `stretches` run left to right by start.
pub(crate) fn lanes(stretches: &[(f32, f32)]) -> Vec<usize> {
    let mut ends: Vec<f32> = Vec::new();
    let mut out = Vec::with_capacity(stretches.len());
    for (from, to) in stretches {
        // Half a point of slack: a bar ending where the next begins shares its line.
        let lane = ends.iter().position(|end| *end <= from + 0.5).unwrap_or(ends.len());
        match ends.get_mut(lane) {
            Some(end) => *end = *to,
            None => ends.push(*to),
        }
        out.push(lane);
    }
    out
}

impl App {
    /// View ▸ Timeline: the band on or off, and the selected tasks on or off it.
    pub(crate) fn timeline_menu(&mut self, ui: &mut egui::Ui) {
        if ui.checkbox(&mut self.timeline_open, tl!("Show Timeline")).changed() {
            ui.close();
        }
        let ids: Vec<u32> = self.sel.ids(&self.shown_tasks()).iter().map(|id| id.0).collect();
        for (label, show) in [("Add Selected Tasks", true), ("Remove Selected Tasks", false)] {
            if ui.add_enabled(!ids.is_empty(), egui::Button::new(tl!(label))).clicked() {
                if self.run("task.setOnTimeline", json!({"ids": ids, "show": show})) {
                    self.timeline_open = true;
                }
                ui.close();
            }
        }
    }

    pub(crate) fn timeline(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let p = &self.session.project;
        let Ok(schedule) = &self.session.schedule else { return };
        let shown = p.tasks.iter().filter(|task| task.details.on_timeline).filter_map(|task| schedule.tasks.get(&task.id).map(|d| (task, d)));
        let mut tasks: Vec<_> = shown.collect();
        tasks.sort_by_key(|(_, d)| (d.start_at, d.finish_at));
        let first = tasks.iter().map(|(_, d)| d.start).fold(p.start, Date::min);
        let last = tasks.iter().map(|(_, d)| d.finish).fold(schedule.finish, Date::max);
        let days = last.days_since(first).saturating_add(1).max(1);
        let w = (ui.available_width() - 24.0).max(200.0);
        let scale = Scale { origin: first, day_w: w / days as f32, periods: p.options.periods };
        // The finest unit whose dates have room to be read.
        let unit = [(Unit::Day, 1.0), (Unit::Week, 7.0), (Unit::Month, 30.0)]
            .into_iter()
            .find(|(_, n)| scale.day_w * n >= 100.0)
            .map_or(Unit::Year, |x| x.0);
        let mut clicked: Option<(TaskId, bool)> = None;
        egui::ScrollArea::vertical().max_height(MAX_H).show(ui, |ui| {
            let font = egui::TextStyle::Small.resolve(ui.style());
            // A bar over its days, or a milestone's diamond with its name beside it.
            let place: Vec<(f32, f32)> = tasks
                .iter()
                .map(|(task, d)| {
                    if d.milestone {
                        let name = ui.painter().layout_no_wrap(task.name.clone(), font.clone(), t.text).size().x;
                        let x = scale.x(d.finish) + scale.day_w;
                        // Held inside the window, to the left of the diamond when it would run off.
                        let x = if x + name + 16.0 > w { x - name - 16.0 } else { x - 6.0 };
                        (x, x + name + 22.0)
                    } else {
                        (scale.x(d.start), scale.x(d.finish) + scale.day_w)
                    }
                })
                .collect();
            let on = lanes(&place);
            let lines = on.iter().max().map_or(1, |n| n.saturating_add(1));
            let (area, _) = ui.allocate_exact_size(Vec2::new(w + 24.0, 22.0 + lines as f32 * LANE_H + 6.0), Sense::hover());
            let band = Rect::from_min_max(area.min + Vec2::new(8.0, 20.0), pos2(area.left() + 8.0 + w, area.bottom() - 4.0));
            let painter = ui.painter_at(area);
            painter.rect(band, 3.0, t.surface, Stroke::new(1.0, t.border_strong), egui::StrokeKind::Outside);
            for (d, x0, _) in spans(scale, unit, 0.0, w) {
                let x = band.left() + x0.max(0.0);
                let (year, month, day) = d.max(first).ymd();
                let label = match unit {
                    Unit::Year => year.to_string(),
                    Unit::Month => format!("{} {year}", working_time::month_name(month)),
                    _ => format!("{day} {}", working_time::month_name(month)),
                };
                painter.vline(x, band.y_range(), Stroke::new(1.0, t.border));
                painter.text(pos2(x, band.top() - 3.0), egui::Align2::LEFT_BOTTOM, label, font.clone(), t.text_dim);
            }
            if let Some(x) = p.status_date.map(|d| scale.x(d) + scale.day_w).filter(|x| (0.0..=w).contains(x)) {
                painter.vline(band.left() + x, band.y_range(), Stroke::new(1.5, t.accent));
            }
            if tasks.is_empty() {
                let text = tl!("Select tasks, then View, Timeline, Add Selected Tasks");
                painter.text(band.center(), egui::Align2::CENTER_CENTER, text, font.clone(), t.text_dim);
            }
            for (((task, d), (x0, x1)), lane) in tasks.iter().zip(&place).zip(&on) {
                let y = band.top() + 2.0 + *lane as f32 * LANE_H;
                let bar = Rect::from_min_max(pos2(band.left() + x0, y), pos2(band.left() + x1.max(x0 + 3.0), y + LANE_H - 3.0));
                let r = ui.interact(bar, ui.scope_id().with(("timeline", task.id.0)), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {}", tl!("Timeline"), task.name)));
                if r.clicked() || r.double_clicked() {
                    clicked = Some((task.id, r.double_clicked()));
                }
                r.on_hover_text(format!("{}\n{} – {}", task.name, d.start, d.finish));
                let colour = if d.critical { t.bar_critical } else { t.bar };
                if d.milestone {
                    let c = pos2((band.left() + scale.x(d.finish) + scale.day_w).clamp(band.left() + 6.0, band.right() - 6.0), bar.center().y);
                    let diamond = vec![c - Vec2::new(0.0, 6.0), c + Vec2::new(6.0, 0.0), c + Vec2::new(0.0, 6.0), c - Vec2::new(6.0, 0.0)];
                    painter.add(Shape::convex_polygon(diamond, colour, Stroke::NONE));
                    let (at, side) =
                        if bar.right() > c.x + 12.0 { (c.x + 10.0, egui::Align2::LEFT_CENTER) } else { (c.x - 10.0, egui::Align2::RIGHT_CENTER) };
                    painter.text(pos2(at, c.y), side, &task.name, font.clone(), t.text);
                    continue;
                }
                painter.rect_filled(bar.shrink2(Vec2::new(0.5, 0.0)), 2.0, colour);
                bar_text(ui, &painter, bar, &task.name, t.surface);
            }
        });
        self.pick_task(clicked);
    }
}

/// A name in a bar, cut to fit; left out of one too narrow to say anything.
pub(crate) fn bar_text(ui: &egui::Ui, painter: &egui::Painter, bar: Rect, name: &str, colour: egui::Color32) {
    if bar.width() < 24.0 {
        return;
    }
    let text = egui::WidgetText::from(RichText::new(name));
    let galley = text.into_galley(ui, Some(egui::TextWrapMode::Truncate), bar.width() - 8.0, egui::TextStyle::Small);
    painter.galley_with_override_text_color(bar.left_center() + Vec2::new(4.0, -galley.size().y / 2.0), galley, colour);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_takes_the_first_line_with_room() {
        assert_eq!(lanes(&[(0.0, 10.0), (5.0, 20.0), (10.0, 30.0), (12.0, 13.0), (20.0, 40.0)]), [0, 1, 0, 2, 1]);
        assert!(lanes(&[]).is_empty());
    }
}
