//! The Network Diagram view, as Microsoft Project's: a box for each task the sheet shows, placed
//! left to right by its links, and a line for each link. A click selects a task, a double click
//! opens Task Information.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use egui::{Rect, RichText, Sense, Shape, Stroke, Vec2, pos2};
use projectcraft_engine::model::{LinkKind, Outline, Project, SheetText, TaskId};

use crate::App;
use crate::theme::Tokens;

const BOX: Vec2 = Vec2::new(168.0, 58.0);
const GAP: Vec2 = Vec2::new(44.0, 22.0);

/// Where a task's box goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    row: usize,
    column: usize,
    line: usize,
}

/// A box for each of `rows`, one column right of the furthest task that leads to it (a subtask's
/// summary counts as one), on its first predecessor's line when that is free. Tasks nothing leads
/// to start a line of their own.
fn layout(p: &Project, rows: &[usize]) -> Vec<Place> {
    let shown: HashMap<TaskId, usize> = rows.iter().enumerate().filter_map(|(k, r)| p.tasks.get(*r).map(|t| (t.id, k))).collect();
    let at: HashMap<usize, usize> = rows.iter().enumerate().map(|(k, r)| (*r, k)).collect();
    // What leads to each, and what each leads to.
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); rows.len()];
    let mut after: Vec<Vec<usize>> = vec![Vec::new(); rows.len()];
    let children = Outline::of(p).children();
    let parents = children.iter().enumerate().flat_map(|(s, kids)| kids.iter().map(move |c| (s, *c)));
    let parents = parents.filter_map(|(s, c)| Some((*at.get(&s)?, *at.get(&c)?)));
    let links = rows.iter().enumerate().filter_map(|(k, r)| Some((k, p.tasks.get(*r)?)));
    let links = links.flat_map(|(k, t)| t.preds.iter().filter_map(|l| shown.get(&l.pred)).map(move |j| (*j, k)));
    for (from, to) in links.chain(parents) {
        if let (Some(b), Some(a)) = (before.get_mut(to), after.get_mut(from)) {
            b.push(from);
            a.push(to);
        }
    }
    let mut waiting: Vec<usize> = before.iter().map(Vec::len).collect();
    let mut ready: BinaryHeap<Reverse<usize>> = waiting.iter().enumerate().filter(|(_, n)| **n == 0).map(|(k, _)| Reverse(k)).collect();
    let mut placed: Vec<Option<(usize, usize)>> = vec![None; rows.len()];
    // The first line free in each column, and below everything.
    let mut free: Vec<usize> = Vec::new();
    let mut bottom = 0usize;
    // A loop of links never gets ready, so it is left out: a plan with one has no schedule either.
    while let Some(Reverse(k)) = ready.pop() {
        let leads: Vec<(usize, usize)> = before.get(k).into_iter().flatten().filter_map(|b| placed.get(*b).copied().flatten()).collect();
        let column = leads.iter().map(|(c, _)| c.saturating_add(1)).max().unwrap_or(0);
        if free.len() <= column {
            free.resize(column.saturating_add(1), 0);
        }
        let wanted = leads.first().map_or(bottom, |(_, line)| *line);
        if let Some(next) = free.get_mut(column) {
            let line = wanted.max(*next);
            *next = line.saturating_add(1);
            bottom = bottom.max(*next);
            if let Some(x) = placed.get_mut(k) {
                *x = Some((column, line));
            }
        }
        for a in after.get(k).into_iter().flatten() {
            if let Some(n) = waiting.get_mut(*a) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    ready.push(Reverse(*a));
                }
            }
        }
    }
    let place = |(row, at): (&usize, Option<(usize, usize)>)| at.map(|(column, line)| Place { row: *row, column, line });
    rows.iter().zip(placed).filter_map(place).collect()
}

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
        let places = layout(p, &rows);
        let across = places.iter().map(|a| a.column).max().unwrap_or(0).saturating_add(1);
        let down = places.iter().map(|a| a.line).max().unwrap_or(0).saturating_add(1);
        let pitch = BOX + GAP;
        let size = Vec2::new(across as f32 * pitch.x + 16.0, down as f32 * pitch.y + 16.0);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let spot = |a: &Place| Rect::from_min_size(area.min + Vec2::new(8.0 + a.column as f32 * pitch.x, 8.0 + a.line as f32 * pitch.y), BOX);
        let clip = ui.clip_rect();
        let boxes: HashMap<TaskId, Rect> = places.iter().filter_map(|a| p.tasks.get(a.row).map(|t| (t.id, spot(a)))).collect();
        let critical = |id: TaskId| schedule.tasks.get(&id).is_some_and(|d| d.critical);
        // The links first, under the boxes.
        for task in places.iter().filter_map(|a| p.tasks.get(a.row)) {
            let Some(to) = boxes.get(&task.id) else { continue };
            for l in &task.preds {
                let Some(from) = boxes.get(&l.pred).filter(|from| from.union(*to).expand(GAP.x).intersects(clip)) else { continue };
                let colour = if critical(l.pred) && critical(task.id) { t.bar_critical } else { t.text_dim };
                link(ui.painter(), *from, *to, l.kind, Stroke::new(1.25, colour));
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
            let dates = d.map_or_else(String::new, |d| format!("{} – {}", d.start, d.finish));
            let id = format!("{} {}  ·  {}", tl!("ID"), a.row.saturating_add(1), sheet.cell(a.row, projectcraft_engine::model::Column::Duration));
            for (text, colour, style) in [
                (task.name.clone(), t.text, egui::TextStyle::Body),
                (id, t.text_dim, egui::TextStyle::Small),
                (dates, t.text_dim, egui::TextStyle::Small),
            ] {
                let galley = egui::WidgetText::from(RichText::new(text)).into_galley(ui, Some(egui::TextWrapMode::Truncate), r.width() - 16.0, style);
                let h = galley.size().y;
                ui.painter().galley_with_override_text_color(pos2(r.left() + 8.0, y), galley, colour);
                y += h + 1.0;
            }
        }
        self.pick_task(clicked);
    }
}

/// A link's line, from the side of the first box its kind leaves by to the side of the second it
/// arrives at, with an arrow head there.
fn link(painter: &egui::Painter, from: Rect, to: Rect, kind: LinkKind, stroke: Stroke) {
    let (leaves_finish, reaches_start) = (matches!(kind, LinkKind::FS | LinkKind::FF), matches!(kind, LinkKind::FS | LinkKind::SS));
    let out = if leaves_finish { 1.0 } else { -1.0 };
    let side = if reaches_start { -1.0 } else { 1.0 };
    let a = if leaves_finish { from.right_center() } else { from.left_center() };
    let b = if reaches_start { to.left_center() } else { to.right_center() };
    // Turns just before the second box, in the gap between columns.
    let turn = b.x + side * GAP.x / 2.0;
    let mut points = vec![a];
    if (turn - a.x) * out < 0.0 || (turn - a.x).abs() > GAP.x {
        // Past other columns: along the gap under the first box's line, clear of the boxes.
        let (lane, step) = (from.bottom() + GAP.y / 2.0, a.x + out * GAP.x / 4.0);
        points.extend([pos2(step, a.y), pos2(step, lane), pos2(turn, lane)]);
    } else {
        points.push(pos2(turn, a.y));
    }
    points.extend([pos2(turn, b.y), b]);
    painter.add(Shape::line(points, stroke));
    let head = vec![b, b + Vec2::new(side * 7.0, -4.0), b + Vec2::new(side * 7.0, 4.0)];
    painter.add(Shape::convex_polygon(head, stroke.color, Stroke::NONE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectcraft_engine::model::{DurationUnit, Link};

    #[test]
    fn a_task_sits_right_of_what_leads_to_it_and_no_two_share_a_place() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let ids: Vec<TaskId> = (0..7).map(|i| p.add_task(format!("T{i}"), 480).unwrap()).collect();
        // T1 and T2 follow T0; T3 follows both; T4 holds T5 and T6.
        for (pred, to) in [(0, 1), (0, 2), (1, 3), (2, 3)] {
            p.task_mut(ids[to]).unwrap().preds.push(Link { pred: ids[pred], kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
        }
        for i in [5, 6] {
            p.task_mut(ids[i]).unwrap().outline_level = 2;
        }
        let all: Vec<usize> = (0..7).collect();
        let got: Vec<_> = layout(&p, &all).iter().map(|a| (a.column, a.line)).collect();
        assert_eq!(got, [(0, 0), (1, 0), (1, 1), (2, 0), (0, 2), (1, 2), (1, 3)]);
        // Hidden rows leave no gap: T3 alone starts the diagram.
        assert_eq!(layout(&p, &[3]), [Place { row: 3, column: 0, line: 0 }]);
        // A loop of links is left out, not walked for ever.
        p.task_mut(ids[0]).unwrap().preds.push(Link { pred: ids[3], kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days });
        assert_eq!(layout(&p, &all).len(), 3);
    }
}
