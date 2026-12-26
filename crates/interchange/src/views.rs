//! The Network Diagram and the Team Planner: where their boxes and bars go, for the screen and for
//! paper, and their printed pages.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap};

use crate::csv_export::Cells;
use crate::model::{Column, DateFormat, Font, LinkKind, Moment, Outline, Project, ResourceId, ResourceType, Schedule, TaskId};
use crate::page::{Mark, Page, Rgb, text_width};
use crate::print::{BAR, Bars, CRITICAL, DIM, HEADING, INK, Printed, RULE, SIZE, SUMMARY, WHITE, own};
use crate::report::frame;

/// The most pages either prints.
const MAX_PAGES: usize = 300;
/// The most pieces of links drawn: a plan whose links all cross every page is no use on paper.
const MAX_PIECES: usize = 1_000_000;

/// Where a task's box goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub column: usize,
    pub line: usize,
}

/// A box for each of `rows`, one column right of the furthest task that leads to it (a subtask's
/// summary counts as one), on its first predecessor's line when that is free. Tasks nothing leads
/// to start a line of their own.
pub fn layout(p: &Project, rows: &[usize]) -> Vec<Place> {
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

/// A box's left, top, right and bottom.
pub type Edges = (f32, f32, f32, f32);

/// A link's line between two boxes `gap` apart, from the side of the first its kind leaves by to
/// the side of the second it arrives at, every part level or upright, and its arrow head.
pub fn network_path(from: Edges, to: Edges, kind: LinkKind, gap: (f32, f32), head: f32) -> (Vec<(f32, f32)>, [(f32, f32); 3]) {
    let (leaves_finish, reaches_start) = (matches!(kind, LinkKind::FS | LinkKind::FF), matches!(kind, LinkKind::FS | LinkKind::SS));
    let out = if leaves_finish { 1.0 } else { -1.0 };
    let side = if reaches_start { -1.0 } else { 1.0 };
    let a = (if leaves_finish { from.2 } else { from.0 }, (from.1 + from.3) / 2.0);
    let b = (if reaches_start { to.0 } else { to.2 }, (to.1 + to.3) / 2.0);
    // Turns just before the second box, in the gap between columns.
    let turn = b.0 + side * gap.0 / 2.0;
    let mut points = vec![a];
    if (turn - a.0) * out < 0.0 || (turn - a.0).abs() > gap.0 {
        // Past other columns: along the gap under the first box's line, clear of the boxes.
        let (lane, step) = (from.3 + gap.1 / 2.0, a.0 + out * gap.0 / 4.0);
        points.extend([(step, a.1), (step, lane), (turn, lane)]);
    } else {
        points.push((turn, a.1));
    }
    points.extend([(turn, b.1), b]);
    let back = b.0 + side * head;
    (points, [b, (back, b.1 - head * 0.57), (back, b.1 + head * 0.57)])
}

/// The line each stretch goes on, the first with room; `stretches` run left to right by start.
pub fn lanes(stretches: &[(f32, f32)]) -> Vec<usize> {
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

const BOX: (f32, f32) = (128.0, 42.0);
const GAP: (f32, f32) = (30.0, 18.0);

/// The part of a level or upright line inside `width` by `height`.
fn clip(a: (f32, f32), b: (f32, f32), width: f32, height: f32) -> Option<[(f32, f32); 2]> {
    let apart = |a: f32, b: f32, most: f32| a.max(b) < 0.0 || a.min(b) > most;
    let within = |p: (f32, f32)| (p.0.clamp(0.0, width), p.1.clamp(0.0, height));
    (!apart(a.0, b.0, width) && !apart(a.1, b.1, height)).then(|| [within(a), within(b)])
}

/// A box for the task at `row`, those it follows on its left and those that follow it on its right.
pub fn related(p: &Project, row: usize) -> Vec<Place> {
    let Some(task) = p.tasks.get(row) else { return Vec::new() };
    let follows = |id: TaskId, t: &crate::model::Task| t.preds.iter().any(|l| l.pred == id);
    let rows =
        |keep: &dyn Fn(&crate::model::Task) -> bool| -> Vec<usize> { p.tasks.iter().enumerate().filter(|(_, t)| keep(t)).map(|(r, _)| r).collect() };
    let before = rows(&|t| follows(t.id, task));
    let after = rows(&|t| follows(task.id, t));
    // Each side is level with the middle of the longest.
    let most = before.len().max(after.len()).max(1);
    let side = |column: usize, rows: Vec<usize>| {
        let first = most.saturating_sub(rows.len()) / 2;
        rows.into_iter().enumerate().map(move |(i, row)| Place { row, column, line: first.saturating_add(i) })
    };
    side(0, before).chain(side(1, vec![row])).chain(side(2, after)).collect()
}

/// The Network Diagram, across as many pages as it takes: the pages down, then those to the right.
pub(crate) fn network(p: &Project, s: &Schedule, dates: DateFormat) -> Printed {
    let cells = Cells::new(p, Some(s));
    let rows: Vec<usize> = cells.sheet.rows().tasks().collect();
    let places = layout(p, &rows);
    let (width, height, margin) = p.page.points();
    let (left, top) = (margin, margin + 20.0);
    let pitch = (BOX.0 + GAP.0, BOX.1 + GAP.1);
    let fits = |room: f32, one: f32| ((room / one).floor() as usize).max(1);
    let (across, down) = (fits(width - margin * 2.0, pitch.0), fits(height - margin * 2.0 - 34.0, pitch.1));
    let (tile_w, tile_h) = (across as f32 * pitch.0, down as f32 * pitch.1);
    let tile_of = |a: &Place| (a.column / across, a.line / down);
    let mut tiles: BTreeSet<(usize, usize)> = places.iter().map(tile_of).collect();
    let mut left_off = match tiles.iter().nth(MAX_PAGES).copied() {
        Some(at) => {
            tiles.split_off(&at);
            vec![format!("The pages after the first {MAX_PAGES}")]
        }
        None => Vec::new(),
    };
    let count = tiles.len().max(1);
    let mut pages: Vec<Page> = (0..count).map(|_| Page::new(width, height)).collect();
    let number: HashMap<(usize, usize), usize> = tiles.iter().enumerate().map(|(i, t)| (*t, i)).collect();
    let edges = |a: &Place| {
        let (x, y) = (a.column as f32 * pitch.0 + GAP.0 / 2.0, a.line as f32 * pitch.1 + GAP.1 / 2.0);
        (x, y, x + BOX.0, y + BOX.1)
    };
    let boxes: HashMap<TaskId, &Place> = places.iter().filter_map(|a| p.tasks.get(a.row).map(|t| (t.id, a))).collect();
    let critical = |id: TaskId| p.gantt.critical && s.tasks.get(&id).is_some_and(|d| d.critical);
    // The links first, under the boxes, each on every page it crosses.
    let mut pieces = 0usize;
    for (a, task) in places.iter().filter_map(|a| Some((a, p.tasks.get(a.row)?))) {
        for (from, l) in task.preds.iter().filter_map(|l| Some((boxes.get(&l.pred)?, l))) {
            let (path, head) = network_path(edges(from), edges(a), l.kind, GAP, 5.0);
            let colour = if critical(l.pred) && critical(task.id) { CRITICAL } else { DIM };
            let reach = |v: f32, size: f32| (v / size).floor().max(0.0) as usize;
            let (first, last) = (path.iter().map(|q| q.0).fold(f32::MAX, f32::min), path.iter().map(|q| q.0).fold(0.0, f32::max));
            if pieces >= MAX_PIECES {
                break;
            }
            for tile in tiles.range((reach(first, tile_w), 0)..=(reach(last, tile_w), usize::MAX)) {
                let Some(page) = number.get(tile).and_then(|n| pages.get_mut(*n)) else { continue };
                let (dx, dy) = (tile.0 as f32 * tile_w, tile.1 as f32 * tile_h);
                for w in path.windows(2) {
                    let [q, r] = w else { continue };
                    if let Some(part) = clip((q.0 - dx, q.1 - dy), (r.0 - dx, r.1 - dy), tile_w, tile_h) {
                        pieces += 1;
                        page.line(part.iter().map(|(x, y)| (left + x, top + y)).collect(), 0.8, colour);
                    }
                }
                if *tile == tile_of(a) {
                    let points = head.iter().map(|(x, y)| (left + x - dx, top + y - dy)).collect();
                    page.marks.push(Mark::Fill { points, colour });
                }
            }
        }
    }
    if pieces >= MAX_PIECES {
        left_off.push("Some links".to_owned());
    }
    for (a, task) in places.iter().filter_map(|a| Some((a, p.tasks.get(a.row)?))) {
        let tile = tile_of(a);
        let Some(page) = number.get(&tile).and_then(|n| pages.get_mut(*n)) else { continue };
        let (dx, dy) = (left - tile.0 as f32 * tile_w, top - tile.1 as f32 * tile_h);
        let (x0, y0, x1, y1) = edges(a);
        let (x0, y0, x1, y1) = (x0 + dx, y0 + dy, x1 + dx, y1 + dy);
        let summary = cells.sheet.is_summary(a.row);
        let edge = match () {
            () if critical(task.id) => CRITICAL,
            () if summary => SUMMARY,
            () => BAR,
        };
        page.rect(x0, y0, x1, y1, if summary { HEADING } else { WHITE });
        page.line(vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1), (x0, y0)], if summary { 1.6 } else { 1.0 }, edge);
        let d = s.tasks.get(&task.id);
        if d.is_some_and(|d| d.milestone) {
            let (x, y, r) = (x1 - 9.0, y1 - 9.0, 4.0);
            page.marks.push(Mark::Fill { points: vec![(x, y - r), (x + r, y), (x, y + r), (x - r, y)], colour: edge });
        }
        let room = x1 - x0 - 12.0;
        let font = Font { bold: true, ..p.text_font(task, d, summary) };
        page.written((x0 + 6.0, y0 + 13.0), room, 8.5, font, p.text_colour(task, d, summary).map_or(INK, own), &task.name);
        let id = format!("ID {} · {}", a.row.saturating_add(1), cells.sheet.cell(a.row, Column::Duration));
        page.text((x0 + 6.0, y0 + 24.5), room, 7.0, false, DIM, &id);
        if let Some(d) = d {
            page.text((x0 + 6.0, y0 + 35.0), room - 8.0, 7.0, false, DIM, &format!("{} – {}", dates.text(d.start), dates.text(d.finish)));
        }
    }
    for (i, page) in pages.iter_mut().enumerate() {
        frame(page, p, "Network Diagram", i + 1, count);
    }
    Printed { pages, left_off }
}

const NAME_W: f32 = 120.0;
const LANE_H: f32 = 13.0;
pub(crate) const OVER: Rgb = Rgb(250, 218, 218);

/// One line of the Team Planner: whose it is, and the tasks on it with where they run.
struct Strip<'a> {
    who: Option<ResourceId>,
    name: &'a str,
    first: bool,
    work: Vec<(TaskId, f32, f32)>,
}

/// The Team Planner: a row for each work resource, its assignments over the days, and the tasks
/// nobody is assigned to.
pub(crate) fn team(p: &Project, s: &Schedule, dates: DateFormat) -> Printed {
    let (width, height, margin) = p.page.points();
    let (left, right, top) = (margin, width - margin, margin + 20.0);
    let bars = Bars::new(p, s, left + NAME_W, right, dates);
    let outline = Outline::of(p);
    let mut assigned = BTreeSet::new();
    let mut rows: Vec<(Option<ResourceId>, &str, Vec<(TaskId, Moment, Moment)>)> =
        p.resources.iter().filter(|r| r.kind == ResourceType::Work).map(|r| (Some(r.id), r.name.as_str(), Vec::new())).collect();
    let row_of: HashMap<ResourceId, usize> = rows.iter().enumerate().filter_map(|(i, r)| Some((r.0?, i))).collect();
    for a in &p.assignments {
        let Some(row) = row_of.get(&a.resource).and_then(|i| rows.get_mut(*i)) else { continue };
        assigned.insert(a.task);
        if let Some(d) = s.tasks.get(&a.task) {
            let (from, to) = s.assignments.get(&(a.task, a.resource)).copied().unwrap_or((d.start_at, d.finish_at));
            row.2.push((a.task, from, to));
        }
    }
    let left_over = p.tasks.iter().enumerate().filter(|(i, t)| !assigned.contains(&t.id) && !outline.is_summary(*i));
    rows.push((None, "Unassigned Tasks", left_over.filter_map(|(_, t)| s.tasks.get(&t.id).map(|d| (t.id, d.start_at, d.finish_at))).collect()));

    let mut strips: Vec<Strip> = Vec::new();
    for (who, name, mut work) in rows {
        work.retain(|(_, from, to)| bars.shows(from.date, to.date));
        work.sort_by_key(|(task, from, _)| (*from, *task));
        let placed: Vec<(TaskId, f32, f32)> = work.iter().map(|(t, from, to)| (*t, bars.at(*from), bars.at(*to).max(bars.at(*from) + 2.0))).collect();
        let on = lanes(&placed.iter().map(|(_, a, b)| (*a, *b)).collect::<Vec<_>>());
        let at = strips.len();
        let lines = on.iter().max().map_or(1, |n| n.saturating_add(1));
        strips.extend((0..lines).map(|n| Strip { who, name, first: n == 0, work: Vec::new() }));
        for (w, lane) in placed.into_iter().zip(on) {
            if let Some(strip) = strips.get_mut(at.saturating_add(lane)) {
                strip.work.push(w);
            }
        }
    }

    let usage = crate::model::usage(p, s).ok();
    let first = top + 26.0;
    let per_page = (((height - margin - 14.0 - first) / LANE_H).floor() as usize).max(1);
    let whole = strips.len().div_ceil(per_page).max(1);
    let count = whole.min(MAX_PAGES);
    let left_off = if whole > MAX_PAGES { vec![format!("The pages after the first {MAX_PAGES}")] } else { Vec::new() };
    let mut pages = Vec::with_capacity(count);
    for (i, strips) in strips.chunks(per_page).take(count).enumerate() {
        let mut page = Page::new(width, height);
        frame(&mut page, p, "Team Planner", i + 1, count);
        let end = first + LANE_H * strips.len() as f32;
        page.rect(left, top, right, first, HEADING);
        bars.behind(&mut page, top, first, end);
        page.text((left + 3.0, first - 8.0), NAME_W - 6.0, SIZE, true, INK, "Resource Name");
        for (k, strip) in strips.iter().enumerate() {
            let y = first + LANE_H * k as f32;
            let used = strip.who.and_then(|id| usage.as_ref()?.resource(id));
            for d in used.iter().flat_map(|u| &u.over).filter(|d| bars.shows(**d, **d)) {
                page.rect(bars.day(*d), y, (bars.day(*d) + bars.day_w).min(right), y + LANE_H, OVER);
            }
            if strip.first && k > 0 {
                page.line(vec![(left, y), (right, y)], 0.4, RULE);
            }
            if strip.first || k == 0 {
                let colour = if used.is_some_and(|u| u.is_overallocated()) { CRITICAL } else { INK };
                page.text((left + 3.0, y + 9.5), NAME_W - 6.0, SIZE, false, colour, strip.name);
            }
            for (n, (task, x0, x1)) in strip.work.iter().enumerate() {
                let (Ok(t), Some(d)) = (p.task(*task), s.tasks.get(task)) else { continue };
                let colour = match () {
                    () if d.inactive => RULE,
                    () if t.details.bar_colour.is_some() => t.details.bar_colour.map_or(BAR, own),
                    () if d.critical && p.gantt.critical => CRITICAL,
                    () => BAR,
                };
                page.rect(*x0, y + 1.5, *x1, y + LANE_H - 1.5, colour);
                // In the bar, or beside one too short for it, wherever more of it fits.
                let inside = x1 - x0 - 4.0;
                let beside = strip.work.get(n + 1).map_or(right, |w| w.1) - x1 - 4.0;
                if text_width(&t.name, 6.5, false) <= inside || inside >= beside {
                    page.text((x0 + 2.0, y + 8.8), inside, 6.5, false, WHITE, &t.name);
                } else {
                    page.text((x1 + 2.0, y + 8.8), beside, 6.5, false, INK, &t.name);
                }
            }
        }
        page.line(vec![(left, end), (right, end)], 0.4, RULE);
        page.line(vec![(left + NAME_W, top), (left + NAME_W, end)], 0.6, RULE);
        pages.push(page);
    }
    Printed { pages, left_off }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DurationUnit, Link};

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

    /// Three pages across: a link from the first to the last is drawn on each it crosses, and
    /// every box is on one page only.
    #[test]
    fn a_network_wider_than_a_page_runs_on() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let ids: Vec<TaskId> = (0..12).map(|i| p.add_task(format!("Box {i}"), 480).unwrap()).collect();
        let link = |pred| Link { pred, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days };
        for w in ids.windows(2) {
            p.task_mut(w[1]).unwrap().preds.push(link(w[0]));
        }
        let s = crate::model::schedule(&p).unwrap();
        let plain = network(&p, &s, crate::model::DateFormat::Iso).pages;
        p.task_mut(ids[11]).unwrap().preds.push(link(ids[0]));
        let joined = network(&p, &crate::model::schedule(&p).unwrap(), crate::model::DateFormat::Iso).pages;
        assert_eq!((plain.len(), joined.len()), (3, 3));
        let lines = |page: &Page| page.marks.iter().filter(|m| matches!(m, Mark::Line { .. })).count();
        assert!(plain.iter().zip(&joined).all(|(a, b)| lines(b) > lines(a)));
        for i in 0..12 {
            let name = format!("Box {i}");
            let on = joined.iter().filter(|page| page.marks.iter().any(|m| matches!(m, Mark::Text { text, .. } if *text == name))).count();
            assert_eq!(on, 1, "{name}");
        }
    }

    #[test]
    fn a_line_is_cut_at_the_page_s_edge() {
        assert_eq!(clip((-5.0, 3.0), (50.0, 3.0), 20.0, 10.0), Some([(0.0, 3.0), (20.0, 3.0)]));
        assert_eq!(clip((-5.0, 30.0), (50.0, 30.0), 20.0, 10.0), None);
        assert_eq!(clip((30.0, 0.0), (30.0, 9.0), 20.0, 10.0), None);
    }
}
