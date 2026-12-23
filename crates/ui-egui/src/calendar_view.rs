//! The Calendar view, as Microsoft Project's: a month of weeks, Monday first, each task a bar over
//! the days it spans. It shows the tasks the sheet does, summaries left out. A click selects a
//! task, a double click opens Task Information; dates only ever come from the scheduler.

use egui::{Rect, RichText, Sense, Stroke, Vec2, pos2};
use projectcraft_engine::model::{Date, Outline, TaskId};

use crate::theme::Tokens;
use crate::timescale::{Unit, unit_start};
use crate::{App, working_time};

const DAY_W: f32 = 132.0;
const DAY_H: f32 = 104.0;
/// A bar's height, and the room above the first for the day's number.
const BAR_H: f32 = 17.0;
const TOP: f32 = 20.0;
/// Bars a day has room for; the last line then says how many more there are.
const LANES: usize = 4;
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// A task's bar in one week: which task, its line, and its first and last day (0 is Monday).
#[derive(Debug, PartialEq, Eq)]
struct Piece {
    task: usize,
    lane: usize,
    from: usize,
    to: usize,
}

/// The bars of the week starting on `monday`, each on the first line free for all its days.
/// Tasks are taken in order, as the sheet shows them.
fn week(spans: &[(Date, Date)], monday: Date) -> Vec<Piece> {
    let mut busy: Vec<[bool; 7]> = Vec::new();
    let mut out = Vec::new();
    for (task, (start, finish)) in spans.iter().enumerate() {
        let day = |d: Date| d.days_since(monday);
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

impl App {
    /// Moves the Calendar by whole months from the one showing.
    pub fn step_month(&mut self, by: i32) {
        let (y, m, _) = self.month().ymd();
        let n = i64::from(y) * 12 + i64::from(m) - 1 + i64::from(by);
        let month = u32::try_from(n.rem_euclid(12) + 1).unwrap_or(1);
        if let Some(d) = i32::try_from(n.div_euclid(12)).ok().and_then(|y| Date::from_ymd(y, month, 1)) {
            self.calendar_month = Some(d);
        }
    }

    /// The first day of the month showing: the project's first until another is chosen.
    fn month(&self) -> Date {
        self.calendar_month.unwrap_or_else(|| unit_start(Unit::Month, self.session.project.start))
    }

    pub(crate) fn calendar_view(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let month = self.month();
        let (year, number, _) = month.ymd();
        let mut step = 0;
        let mut home = false;
        ui.horizontal(|ui| {
            if ui.button(tl!("Previous Month")).clicked() {
                step = -1;
            }
            if ui.button(tl!("Next Month")).clicked() {
                step = 1;
            }
            home = ui.button(tl!("Project Start")).clicked();
            ui.add_space(8.0);
            ui.heading(format!("{} {year}", working_time::month_name(number)));
        });
        ui.add_space(4.0);
        let p = &self.session.project;
        let Ok(schedule) = &self.session.schedule else {
            ui.label(RichText::new(tl!("No dates to show: the plan can't be scheduled.")).color(t.text_dim));
            return;
        };
        let outline = Outline::of(p);
        let rows = self.session.rows().tasks().filter(|r| !outline.is_summary(*r)).filter_map(|r| p.tasks.get(r));
        let tasks: Vec<_> = rows.filter_map(|task| schedule.tasks.get(&task.id).map(|d| (task, d))).collect();
        let spans: Vec<(Date, Date)> = tasks.iter().map(|(_, d)| (d.start, d.finish)).collect();

        let (days, _) = ui.allocate_exact_size(Vec2::new(DAY_W * 7.0, 20.0), Sense::hover());
        let font = egui::TextStyle::Body.resolve(ui.style());
        for (i, name) in WEEKDAYS.iter().enumerate() {
            let at = pos2(days.left() + DAY_W * (i as f32 + 0.5), days.center().y);
            ui.painter().text(at, egui::Align2::CENTER_CENTER, tl!(name), font.clone(), t.text);
        }
        let mut clicked: Option<(TaskId, bool)> = None;
        let mut monday = unit_start(Unit::Week, month);
        ui.spacing_mut().item_spacing.y = 0.0;
        // Six weeks hold any month.
        for _ in 0..6 {
            let (grid, _) = ui.allocate_exact_size(Vec2::new(DAY_W * 7.0, DAY_H), Sense::hover());
            let painter = ui.painter_at(grid.expand(1.0));
            let cell = |day: usize| Rect::from_min_size(pos2(grid.left() + DAY_W * day as f32, grid.top()), Vec2::new(DAY_W, DAY_H));
            let mut hidden = [0usize; 7];
            for day in 0..7 {
                let Some(d) = monday.add_days(day as i64) else { continue };
                let (_, m, n) = d.ymd();
                if !p.calendar.is_workday(d) {
                    painter.rect_filled(cell(day), 0.0, t.nonworking);
                }
                painter.rect_stroke(cell(day), 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Middle);
                let colour = if m == number { t.text } else { t.text_disabled };
                let at = cell(day).right_top() + Vec2::new(-6.0, 3.0);
                painter.text(at, egui::Align2::RIGHT_TOP, n.to_string(), font.clone(), colour);
            }
            for piece in week(&spans, monday) {
                let Some((task, d)) = tasks.get(piece.task) else { continue };
                if piece.lane >= LANES {
                    hidden.iter_mut().skip(piece.from).take(piece.to - piece.from + 1).for_each(|n| *n += 1);
                    continue;
                }
                let y = grid.top() + TOP + piece.lane as f32 * BAR_H;
                let bar = Rect::from_min_max(pos2(cell(piece.from).left() + 3.0, y), pos2(cell(piece.to).right() - 3.0, y + BAR_H - 2.0));
                let r = ui.interact(bar, ui.scope_id().with((task.id.0, monday)), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &task.name));
                if r.clicked() || r.double_clicked() {
                    clicked = Some((task.id, r.double_clicked()));
                }
                r.on_hover_text(format!("{}\n{} – {}", task.name, d.start, d.finish));
                let ground = if d.inactive {
                    t.pressed
                } else if d.critical {
                    t.bar_critical
                } else {
                    t.bar
                };
                painter.rect_filled(bar, 3.0, ground);
                if self.sel.is_selected(task.id) {
                    painter.rect_stroke(bar, 3.0, Stroke::new(2.0, t.text), egui::StrokeKind::Outside);
                }
                let colour = if d.inactive { t.text_dim } else { t.surface };
                let text = egui::WidgetText::from(RichText::new(&task.name)).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Truncate),
                    bar.width() - 8.0,
                    egui::TextStyle::Small,
                );
                painter.galley_with_override_text_color(bar.left_center() + Vec2::new(4.0, -text.size().y / 2.0), text, colour);
            }
            for (day, n) in hidden.iter().enumerate().filter(|(_, n)| **n > 0) {
                let at = cell(day).left_bottom() + Vec2::new(5.0, -2.0);
                painter.text(at, egui::Align2::LEFT_BOTTOM, format!("+{n} {}", tl!("more")), egui::TextStyle::Small.resolve(ui.style()), t.text_dim);
            }
            let Some(next) = monday.add_days(7) else { break };
            monday = next;
        }
        ui.add_space(16.0);
        if home {
            self.calendar_month = None;
        }
        if step != 0 {
            self.step_month(step);
        }
        self.pick_task(clicked);
    }

    /// Selects the task clicked in a view without cells; a double click opens Task Information.
    pub(crate) fn pick_task(&mut self, clicked: Option<(TaskId, bool)>) {
        let Some((id, double)) = clicked else { return };
        self.sel.select_only(id);
        if double {
            self.open_task_information();
        }
    }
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
