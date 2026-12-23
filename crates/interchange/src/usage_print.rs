//! Resource Usage, Task Usage and the Resource Graph on paper: work by day, week, month, quarter
//! or year, the smallest that puts the dates printed on one page across.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::csv_export::Cells;
use crate::model::{Column, Date, DurationUnit, Outline, Project, ResourceId, ResourceType, Schedule, ShownRow, TaskId, Usage, duration_text};
use crate::page::{Page, text_width};
use crate::print::{BAR, CRITICAL, DIM, HEADING, INK, Printed, RULE, SIZE, Unit};
use crate::report::frame;
use crate::views::OVER;

const MAX_PAGES: usize = 300;
const NAME_W: f32 = 150.0;
const WORK_W: f32 = 44.0;
/// The narrowest a column of hours is.
const CELL_W: f32 = 27.0;
const ROW: f32 = 13.0;
/// The two rows of the timescale.
const HEAD: f32 = 26.0;
const GRAPH_H: f32 = 110.0;

/// The columns of time: where each begins and ends (the day after its last).
struct Columns {
    unit: Unit,
    spans: Vec<(Date, Date)>,
    left: f32,
    width: f32,
    left_off: bool,
}

impl Columns {
    fn new(p: &Project, s: &Schedule, left: f32, right: f32) -> Columns {
        let whole = s.project.as_ref();
        let from = p.page.from.unwrap_or_else(|| whole.map_or(p.start, |d| d.start.min(p.start)));
        let to = p.page.to.unwrap_or_else(|| whole.map_or(from, |d| d.finish)).max(from);
        let end = to.add_days(1).unwrap_or(to);
        let room = (((right - left) / CELL_W).floor() as usize).max(1);
        // One more than there is room for tells that it doesn't fit.
        let spans = |unit: Unit| {
            let mut out = Vec::new();
            let mut at = Some(unit.start(from, p.options.periods));
            while let Some(d) = at.filter(|d| *d < end && out.len() <= room) {
                at = unit.next(d, 1).filter(|n| *n > d);
                out.push((d.max(from), at.map_or(end, |n| n.min(end))));
            }
            out
        };
        let (unit, mut spans) =
            Unit::ALL.into_iter().map(|u| (u, spans(u))).find(|(_, s)| s.len() <= room).unwrap_or_else(|| (Unit::Year, spans(Unit::Year)));
        let left_off = spans.len() > room;
        spans.truncate(room);
        let width = ((right - left) / spans.len().max(1) as f32).min(CELL_W * 2.0);
        Columns { unit, spans, left, width, left_off }
    }

    fn x(&self, i: usize) -> f32 {
        self.left + self.width * i as f32
    }

    fn right(&self) -> f32 {
        self.x(self.spans.len())
    }

    /// The headings, and a line down to `end` beside each column.
    fn head(&self, page: &mut Page, p: &Project, top: f32, end: f32) {
        let periods = p.options.periods;
        let mut last: Option<Date> = None;
        for (i, (from, _)) in self.spans.iter().enumerate() {
            let x = self.x(i);
            page.text((x + 2.0, top + HEAD - 4.0), self.width - 3.0, 7.0, false, DIM, &self.unit.label(*from, periods));
            let Some(over) = self.unit.over() else { continue };
            let start = over.start(*from, periods);
            if last != Some(start) {
                last = Some(start);
                let same = self.spans.iter().skip(i).take_while(|(d, _)| over.start(*d, periods) == start).count();
                let mut label = over.label(start, periods);
                if over != Unit::Year {
                    label = format!("{label} {}", start.ymd().0);
                }
                page.text((x + 2.0, top + HEAD / 2.0 - 4.0), self.width * same as f32 - 3.0, 7.0, false, DIM, &label);
                page.line(vec![(x, top), (x, top + HEAD)], 0.4, RULE);
            }
        }
        for i in 0..=self.spans.len() {
            page.line(vec![(self.x(i), top + HEAD / 2.0), (self.x(i), end)], 0.3, RULE);
        }
    }
}

/// One line of the table.
struct Line<'a> {
    name: Cow<'a, str>,
    bold: bool,
    indent: usize,
    work: String,
    days: Vec<&'a BTreeMap<Date, i64>>,
    over: Option<&'a BTreeSet<Date>>,
}

fn hours(p: &Project, minutes: i64) -> String {
    duration_text(minutes, DurationUnit::Hours, &p.options)
}

fn sum(days: &BTreeMap<Date, i64>) -> i64 {
    days.values().fold(0i64, |a, w| a.saturating_add(*w))
}

/// Each work resource, then its tasks, with its work in other plans.
fn by_resource<'a>(p: &'a Project, usage: &'a Usage) -> Vec<Line<'a>> {
    let names: HashMap<TaskId, &str> = p.tasks.iter().map(|t| (t.id, t.name.as_str())).collect();
    let mut out = Vec::new();
    for u in &usage.resources {
        let name = p.resource(u.id).map_or("", |r| r.name.as_str());
        out.push(Line { name: name.into(), bold: true, indent: 0, work: hours(p, u.work()), days: vec![&u.days], over: Some(&u.over) });
        let under = |name: &'a str, days: &'a BTreeMap<Date, i64>| Line {
            name: name.into(),
            bold: false,
            indent: 1,
            work: hours(p, sum(days)),
            days: vec![days],
            over: None,
        };
        if !u.elsewhere.is_empty() {
            out.push(under("Other plans", &u.elsewhere));
        }
        out.extend(u.assignments.iter().map(|(t, days)| under(names.get(t).copied().unwrap_or_default(), days)));
    }
    out
}

/// Each task the sheet shows, then its work resources.
fn by_task<'a>(p: &'a Project, usage: &'a Usage, cells: &Cells) -> Vec<Line<'a>> {
    let mut worked: HashMap<TaskId, Vec<(ResourceId, &BTreeMap<Date, i64>)>> = HashMap::new();
    for u in &usage.resources {
        for (t, days) in &u.assignments {
            worked.entry(*t).or_default().push((u.id, days));
        }
    }
    let names: HashMap<ResourceId, &str> = p.resources.iter().map(|r| (r.id, r.name.as_str())).collect();
    let outline = Outline::of(p);
    let mut out = Vec::new();
    for row in cells.sheet.rows().rows {
        let i = match row {
            ShownRow::Task(i) => i,
            ShownRow::Group { level, title, .. } => {
                out.push(Line { name: title.into(), bold: true, indent: level, work: String::new(), days: Vec::new(), over: None });
                continue;
            }
        };
        let Some(t) = p.tasks.get(i) else { continue };
        let indent = usize::try_from(cells.sheet.level(i).saturating_sub(1)).unwrap_or(0);
        let under = p.tasks.get(i..outline.subtree_end(i)).unwrap_or_default();
        let days = under.iter().filter_map(|t| worked.get(&t.id)).flatten().map(|(_, d)| *d).collect();
        let work = cells.sheet.cell(i, Column::Work);
        out.push(Line { name: t.name.as_str().into(), bold: cells.sheet.is_summary(i), indent, work, days, over: None });
        for (r, days) in worked.get(&t.id).into_iter().flatten() {
            let name = names.get(r).copied().unwrap_or_default();
            out.push(Line {
                name: name.into(),
                bold: false,
                indent: indent.saturating_add(1),
                work: hours(p, sum(days)),
                days: vec![days],
                over: None,
            });
        }
    }
    out
}

fn printed(pages: Vec<Page>, whole: usize, columns: &Columns) -> Printed {
    let mut left_off = Vec::new();
    if whole > MAX_PAGES {
        left_off.push(format!("The pages after the first {MAX_PAGES}"));
    }
    if columns.left_off {
        left_off.push("The later years".to_owned());
    }
    Printed { pages, left_off }
}

/// Resource Usage, or Task Usage with `tasks`.
pub(crate) fn usage(p: &Project, s: &Schedule, tasks: bool, title: &str) -> Printed {
    let (width, height, margin) = p.page.points();
    let (left, right, top) = (margin, width - margin, margin + 20.0);
    let used = match crate::model::usage(p, s) {
        Ok(u) => u,
        Err(e) => {
            let mut page = Page::new(width, height);
            frame(&mut page, p, title, 1, 1);
            page.text((left, top + 14.0), right - left, SIZE, false, INK, &e.to_string());
            return Printed { pages: vec![page], left_off: Vec::new() };
        }
    };
    let cells = Cells::new(p, Some(s));
    let lines = if tasks { by_task(p, &used, &cells) } else { by_resource(p, &used) };
    let columns = Columns::new(p, s, left + NAME_W + WORK_W, right);
    let first = top + HEAD;
    let per_page = (((height - margin - 14.0 - first) / ROW).floor() as usize).max(1);
    let whole = lines.len().div_ceil(per_page).max(1);
    let count = whole.min(MAX_PAGES);
    let mut pages = Vec::with_capacity(count);
    for n in 0..count {
        let lines = lines.get(n * per_page..).unwrap_or_default();
        let lines = lines.get(..per_page).unwrap_or(lines);
        let mut page = Page::new(width, height);
        frame(&mut page, p, title, n + 1, count);
        let end = first + ROW * lines.len() as f32;
        page.rect(left, top, columns.right(), first, HEADING);
        for (k, line) in lines.iter().enumerate() {
            let y = first + ROW * k as f32;
            for (i, (from, to)) in columns.spans.iter().enumerate() {
                let over = line.over.is_some_and(|o| o.range(*from..*to).next().is_some());
                if over {
                    page.rect(columns.x(i), y, columns.x(i + 1), y + ROW, OVER);
                }
                let work = line.days.iter().flat_map(|d| d.range(*from..*to)).fold(0i64, |a, (_, w)| a.saturating_add(*w));
                if work > 0 {
                    let text = hours(p, work);
                    let room = columns.width - 3.0;
                    let x = columns.x(i + 1) - 2.0 - text_width(&text, 6.5, false).min(room);
                    page.text((x, y + 9.0), room, 6.5, false, if over { CRITICAL } else { INK }, &text);
                }
            }
            let indent = (line.indent.min(10) * 8) as f32;
            let colour = if line.over.is_some_and(|o| !o.is_empty()) { CRITICAL } else { INK };
            page.text((left + 3.0 + indent, y + 9.0), NAME_W - indent - 6.0, SIZE, line.bold, colour, &line.name);
            let x = left + NAME_W + WORK_W - 3.0 - text_width(&line.work, SIZE, line.bold).min(WORK_W - 4.0);
            page.text((x, y + 9.0), WORK_W - 4.0, SIZE, line.bold, INK, &line.work);
            page.line(vec![(left, y + ROW), (columns.right(), y + ROW)], 0.3, RULE);
        }
        columns.head(&mut page, p, top, end);
        page.text((left + 3.0, first - 8.0), NAME_W - 6.0, SIZE, true, INK, if tasks { "Task Name" } else { "Resource Name" });
        page.text((left + NAME_W + 3.0, first - 8.0), WORK_W - 4.0, SIZE, true, INK, "Work");
        pages.push(page);
    }
    printed(pages, whole, &columns)
}

/// The Resource Graph: a chart for each work resource with work, its busiest day in each column
/// against its Max Units that day.
pub(crate) fn graph(p: &Project, s: &Schedule, title: &str) -> Printed {
    let (width, height, margin) = p.page.points();
    let (left, right, top) = (margin, width - margin, margin + 20.0);
    let used = crate::model::usage(p, s).unwrap_or_default();
    let all: Vec<_> = used.resources.iter().filter(|u| u.peak() > 0).collect();
    let columns = Columns::new(p, s, left + NAME_W, right);
    let first = top + HEAD;
    let per_page = (((height - margin - 14.0 - first) / GRAPH_H).floor() as usize).max(1);
    let whole = all.len().div_ceil(per_page).max(1);
    let count = whole.min(MAX_PAGES);
    let mut pages = Vec::with_capacity(count);
    let text = |units: i64| crate::model::units_text_as(u32::try_from(units).unwrap_or(u32::MAX), p.options.units_format);
    for n in 0..count {
        let shown = all.get(n * per_page..).unwrap_or_default();
        let shown = shown.get(..per_page).unwrap_or(shown);
        let mut page = Page::new(width, height);
        frame(&mut page, p, title, n + 1, count);
        if shown.is_empty() {
            page.text((left, top + 14.0), right - left, SIZE, false, INK, "No resource has work.");
            pages.push(page);
            continue;
        }
        page.rect(left, top, columns.right(), first, HEADING);
        columns.head(&mut page, p, top, first + GRAPH_H * shown.len() as f32);
        for (k, u) in shown.iter().enumerate() {
            let Some(r) = p.resource(u.id).ok().filter(|r| r.kind == ResourceType::Work) else { continue };
            let (y0, floor) = (first + GRAPH_H * k as f32, first + GRAPH_H * (k + 1) as f32);
            // The busiest day of each column, with the resource's Max Units then.
            let busiest = columns.spans.iter().map(|(from, to)| {
                let day = u.units.range(*from..*to).max_by_key(|(_, units)| **units);
                (day.map_or(0, |(_, units)| *units), i64::from(r.units_on(day.map_or(*from, |(d, _)| *d))))
            });
            let busiest: Vec<(i64, i64)> = busiest.collect();
            let most = busiest.iter().map(|(a, b)| *a.max(b)).max().unwrap_or(0).max(1);
            let y = |units: i64| floor - (units as f32 / most as f32) * (GRAPH_H - 16.0);
            let colour = if u.is_overallocated() { CRITICAL } else { INK };
            page.text((left + 3.0, y0 + 12.0), NAME_W - 6.0, SIZE, true, colour, &r.name);
            page.text((left + 3.0, y0 + 24.0), NAME_W - 6.0, 7.0, false, DIM, &format!("Peak {}", text(u.peak())));
            for (i, (units, max)) in busiest.into_iter().enumerate() {
                let (x0, x1) = (columns.x(i), columns.x(i + 1));
                if units > 0 {
                    page.rect(x0 + 1.0, y(units.min(max)), x1 - 1.0, floor, BAR);
                    if units > max {
                        page.rect(x0 + 1.0, y(units), x1 - 1.0, y(max), CRITICAL);
                    }
                    page.text((x0 + 2.0, y(units) - 2.0), columns.width - 3.0, 6.5, false, INK, &text(units));
                }
                page.line(vec![(x0, y(max)), (x1, y(max))], 0.8, INK);
            }
            page.line(vec![(left, floor), (columns.right(), floor)], 0.6, RULE);
        }
        pages.push(page);
    }
    printed(pages, whole, &columns)
}
