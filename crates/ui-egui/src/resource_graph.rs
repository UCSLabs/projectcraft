//! The Resource Graph view, as Microsoft Project's: one work resource at a time, the most units it
//! works in each stretch of the timescale as a bar, the part over its Max Units in red, and a line
//! at its Max Units. It only shows: the units come from [`projectcraft_engine::Session::usage`].

use egui::{RichText, Sense, Stroke, Vec2};
use projectcraft_engine::model::{FULL_TIME, ResourceType, units_text_as};

use crate::theme::Tokens;
use crate::{App, timescale};

const NAME_W: f32 = 200.0;
/// The room left of the bars for the scale's percentages.
const AXIS_W: f32 = 52.0;
const CHART_H: f32 = 300.0;

impl App {
    pub(crate) fn resource_graph(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let p = &self.session.project;
        let work: Vec<_> = p.resources.iter().filter(|r| r.kind == ResourceType::Work).collect();
        // The one chosen, or the first.
        let Some(r) = self.graph_of.and_then(|id| work.iter().find(|r| r.id == id)).or(work.first()).copied() else {
            ui.add_space(12.0);
            ui.label(RichText::new(tl!("No work resources yet. Add them in the Resource Sheet.")).color(t.text_dim));
            return;
        };
        let usage = self.session.usage();
        if let Err(e) = &usage {
            ui.label(RichText::new(e.to_string()).color(t.text_dim));
        }
        let used = usage.as_ref().ok().and_then(|u| u.resource(r.id));
        let scale = timescale::Scale::for_project(p.start, self.usage_day_w, p.options.periods);
        let finish = self.session.schedule.as_ref().map_or(p.start, |s| s.finish);
        let mut chosen = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(NAME_W);
                ui.label(RichText::new(tl!("Resource Name")).strong());
                for other in &work {
                    let over = usage.as_ref().is_ok_and(|u| u.is_overallocated(other.id));
                    let name = RichText::new(other.name.as_str()).color(if over { t.overallocated } else { t.text });
                    if ui.selectable_label(other.id == r.id, name).clicked() {
                        chosen = Some(other.id);
                    }
                }
            });
            let (axis, _) = ui.allocate_exact_size(Vec2::new(AXIS_W, timescale::TIER_H * 2.0 + CHART_H), Sense::hover());
            let chart_w = timescale::chart_width(scale, finish, ui.clip_rect().right() - axis.right());
            let (rect, response) = ui.allocate_exact_size(Vec2::new(chart_w, axis.height()), Sense::hover());
            let peak = used.map_or(0, |u| u.peak());
            let about = format!("{}: {} {}", r.name, tl!("peak"), units_text(p, peak));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &about));
            let mut plot = rect;
            plot.set_top(rect.top() + timescale::TIER_H * 2.0);
            let header = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), plot.top()));
            timescale::header(ui, header, scale);
            if scale.day_w >= 4.0 {
                timescale::shade(ui, plot, scale, &p.calendar);
            }
            // Room above the tallest bar or the Max Units line, on a scale of whole steps.
            let full = i64::from(FULL_TIME);
            let limit: i64 = r.availability.iter().map(|a| a.units).fold(r.max_units, u32::max).into();
            let highest = peak.max(limit).max(full);
            let step =
                [1, 2, 5, 10, 20, 50, 100, 200, 500, 1_000, 10_000].into_iter().map(|n| n * full / 2).find(|s| highest / s < 7).unwrap_or(highest);
            let top = (highest / step + 1).saturating_mul(step);
            let y = |units: i64| plot.bottom() - (units as f64 / top.max(1) as f64) as f32 * plot.height();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let mut at = 0i64;
            while at <= top {
                ui.painter().text(egui::pos2(axis.right() - 6.0, y(at)), egui::Align2::RIGHT_CENTER, units_text(p, at), font.clone(), t.text_dim);
                ui.painter().hline(plot.x_range(), y(at), Stroke::new(1.0, t.border));
                at = at.saturating_add(step);
            }
            let clip = ui.clip_rect().intersect(plot);
            let Some(used) = used.filter(|_| clip.is_positive()) else { return };
            let painter = ui.painter_at(plot.expand(1.0));
            let unit = timescale::tiers(scale.day_w).1;
            for (from, x0, x1) in timescale::spans(scale, unit, clip.left() - plot.left(), clip.right() - plot.left()) {
                let days = ((x1 - x0) / scale.day_w).round().max(1.0) as i64;
                let Some(to) = from.add_days(days) else { continue };
                let (left, right) = (plot.left() + x0, plot.left() + x1);
                // Max Units is each day's own when it changes; the bar is held to its busiest day's.
                let busiest = used.units.range(from..to).max_by_key(|(_, u)| **u);
                let max = i64::from(r.units_on(busiest.map_or(from, |(d, _)| *d)));
                painter.hline(left..=right, y(max), Stroke::new(1.5, t.text));
                let Some((_, &units)) = busiest.filter(|(_, u)| **u > 0) else { continue };
                let bar = |a: i64, b: i64| egui::Rect::from_min_max(egui::pos2(left + 1.0, y(b)), egui::pos2(right - 1.0, y(a)));
                painter.rect_filled(bar(0, units.min(max)), 0.0, t.bar);
                if units > max {
                    painter.rect_filled(bar(max, units), 0.0, t.bar_critical);
                }
                let galley = painter.layout_no_wrap(units_text(p, units), font.clone(), t.text);
                // A number too wide for its unit is left out rather than overlapping the next.
                if galley.size().x <= right - left {
                    painter.galley(egui::pos2((left + right - galley.size().x) / 2.0, y(units) - galley.size().y - 2.0), galley, t.text);
                }
            }
        });
        // Clear of the scroll bar.
        ui.add_space(16.0);
        if chosen.is_some() {
            self.graph_of = chosen;
        }
    }
}

pub(crate) fn units_text(p: &projectcraft_engine::model::Project, units: i64) -> String {
    units_text_as(u32::try_from(units).unwrap_or(u32::MAX), p.options.units_format)
}
