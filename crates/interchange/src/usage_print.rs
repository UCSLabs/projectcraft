//! Resource Usage, Task Usage and the Resource Graph on paper: work, and its costs, by day, week, month, quarter
//! or year, the smallest that puts the dates printed on one page across.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use crate::csv_export::Cells;
use crate::model::{Date, DayAmounts, DayFigure, Outline, Project, ResourceId, ResourceType, Schedule, ShownRow, Task, TaskId, Usage, duration_text};
use crate::page::{Page, text_width};
use crate::print::{BAR, CRITICAL, DIM, HEADING, INK, Printed, RULE, SIZE, Unit};
use crate::report::frame;
use crate::views::OVER;

const MAX_PAGES: usize = 300;
const NAME_W: f32 = 150.0;
const WORK_W: f32 = 44.0;
const DETAIL_W: f32 = 62.0;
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

/// The periods the plan's dates, or those chosen to print, are in: the shortest there are no more
/// than `most` of, and `until` when it is later than the plan; and whether there are more years than that, left off the end.
pub(crate) fn periods(p: &Project, s: &Schedule, most: usize, until: Option<Date>) -> (Unit, Vec<(Date, Date)>, bool) {
    let c = Columns::new(p, s, 0.0, most as f32, 1.0, until);
    (c.unit, c.spans, c.left_off)
}

impl Columns {
    /// To the plan's finish, or `until` when that is later, unless the days to print are chosen.
    fn new(p: &Project, s: &Schedule, left: f32, right: f32, cell: f32, until: Option<Date>) -> Columns {
        let whole = s.project.as_ref();
        let from = p.page.from.unwrap_or_else(|| whole.map_or(p.start, |d| d.start.min(p.start)));
        let to = p.page.to.unwrap_or_else(|| whole.map_or(from, |d| d.finish).max(until.unwrap_or(from))).max(from);
        let end = to.add_days(1).unwrap_or(to);
        let room = (((right - left) / cell).floor() as usize).max(1);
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
        let width = ((right - left) / spans.len().max(1) as f32).min(cell * 2.0);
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

/// What a line is of.
enum Of<'a> {
    Resource(ResourceId),
    /// A resource's work in other plans.
    Elsewhere(&'a BTreeMap<Date, i64>),
    Assignment(TaskId, ResourceId),
    /// A task, with those under it.
    Tasks(&'a [Task]),
    /// The tasks under a group's heading.
    Group(Vec<&'a Task>),
}

/// One line of the table, for each figure printed.
struct Line<'a> {
    name: Cow<'a, str>,
    bold: bool,
    indent: usize,
    of: Of<'a>,
}

/// What the lines are filled from.
struct Figures<'a> {
    p: &'a Project,
    /// Each assignment's work by day, and each resource's.
    worked: BTreeMap<(TaskId, ResourceId), &'a BTreeMap<Date, i64>>,
    usage: &'a Usage,
    others: &'a DayAmounts,
}

type Days<'a> = Vec<&'a BTreeMap<Date, i64>>;

impl<'a> Figures<'a> {
    fn new(p: &'a Project, usage: &'a Usage, others: &'a DayAmounts) -> Figures<'a> {
        let worked = usage.resources.iter().flat_map(|u| u.assignments.iter().map(|(t, days)| ((*t, u.id), days))).collect();
        Figures { p, worked, usage, others }
    }

    /// A line's days of `figure`, to add up.
    fn days(&self, of: &Of<'a>, figure: DayFigure) -> Days<'a> {
        let every = (ResourceId(0), ResourceId(u32::MAX));
        let of_task = |t: &Task| -> Days<'a> {
            if figure == DayFigure::Work {
                return self.worked.range((t.id, every.0)..=(t.id, every.1)).map(|(_, days)| *days).collect();
            }
            let assigned = self.others.assignments.range((t.id, every.0)..=(t.id, every.1)).map(|(_, d)| d);
            assigned.chain(self.others.fixed.get(&t.id)).filter_map(|d| d.of(figure)).collect()
        };
        match (of, figure) {
            (Of::Elsewhere(days), DayFigure::Work) => vec![*days],
            (Of::Elsewhere(_), _) => Vec::new(),
            (Of::Resource(r), DayFigure::Work) => self.usage.resource(*r).map(|u| &u.days).into_iter().collect(),
            (Of::Resource(r), _) if figure.is_budget() => self.p.resource(*r).ok().and_then(|r| self.others.budget(r, figure)).into_iter().collect(),
            (Of::Resource(r), _) => {
                let theirs = self.p.assignments.iter().filter(|a| a.resource == *r);
                theirs.filter_map(|a| self.others.assignments.get(&(a.task, *r))?.of(figure)).collect()
            }
            (Of::Assignment(t, r), DayFigure::Work) => self.worked.get(&(*t, *r)).copied().into_iter().collect(),
            (Of::Assignment(t, r), _) => self.others.assignments.get(&(*t, *r)).and_then(|d| d.of(figure)).into_iter().collect(),
            (Of::Tasks(tasks), _) => tasks.iter().flat_map(of_task).collect(),
            (Of::Group(tasks), _) => tasks.iter().flat_map(|t| of_task(t)).collect(),
        }
    }
}

fn is_work(figure: DayFigure) -> bool {
    matches!(figure, DayFigure::Work | DayFigure::ActualWork)
}

/// `n` of `figure`, on a line of `of`.
fn amount(p: &Project, of: &Of<'_>, figure: DayFigure, n: i64) -> String {
    if let (true, Of::Resource(r)) = (figure.is_budget(), of) {
        return p.resource(*r).map_or_else(|_| String::new(), |r| p.budget_part_text(r, n));
    }
    if is_work(figure) { duration_text(n, p.options.work_unit, &p.options) } else { p.currency.format(n) }
}

/// Each work resource, then its tasks, with its work in other plans; with `all`, the others' too.
fn by_resource<'a>(p: &'a Project, usage: &'a Usage, all: bool) -> Vec<Line<'a>> {
    let names: HashMap<TaskId, &str> = p.tasks.iter().map(|t| (t.id, t.name.as_str())).collect();
    let mut assigned: HashMap<ResourceId, Vec<TaskId>> = HashMap::new();
    for a in &p.assignments {
        assigned.entry(a.resource).or_default().push(a.task);
    }
    let mut out = Vec::new();
    for r in p.resources.iter().filter(|r| all || r.kind == ResourceType::Work) {
        out.push(Line { name: r.name.as_str().into(), bold: true, indent: 0, of: Of::Resource(r.id) });
        if let Some(u) = usage.resource(r.id).filter(|u| !u.elsewhere.is_empty()) {
            out.push(Line { name: "Other plans".into(), bold: false, indent: 1, of: Of::Elsewhere(&u.elsewhere) });
        }
        for t in assigned.get(&r.id).into_iter().flatten() {
            out.push(Line { name: names.get(t).copied().unwrap_or_default().into(), bold: false, indent: 1, of: Of::Assignment(*t, r.id) });
        }
    }
    out
}

/// Each task the sheet shows, then its work resources; with `all`, its other resources too.
fn by_task<'a>(p: &'a Project, cells: &Cells, all: bool) -> Vec<Line<'a>> {
    let resources: HashMap<ResourceId, &crate::model::Resource> = p.resources.iter().map(|r| (r.id, r)).collect();
    let mut crews: HashMap<TaskId, Vec<&crate::model::Resource>> = HashMap::new();
    for a in &p.assignments {
        if let Some(r) = resources.get(&a.resource).filter(|r| all || r.kind == ResourceType::Work) {
            crews.entry(a.task).or_default().push(r);
        }
    }
    let outline = Outline::of(p);
    let mut out = Vec::new();
    let shown = cells.sheet.rows();
    for (line, row) in shown.rows.iter().enumerate() {
        let i = match row {
            ShownRow::Task(i) => *i,
            ShownRow::Group { level, title, .. } => {
                let under = shown.under(line).filter_map(|row| p.tasks.get(row)).collect();
                out.push(Line { name: title.clone().into(), bold: true, indent: *level, of: Of::Group(under) });
                continue;
            }
        };
        let Some(t) = p.tasks.get(i) else { continue };
        let indent = usize::try_from(cells.sheet.level(i).saturating_sub(1)).unwrap_or(0);
        let under = p.tasks.get(i..outline.subtree_end(i)).unwrap_or_default();
        out.push(Line { name: t.name.as_str().into(), bold: cells.sheet.is_summary(i), indent, of: Of::Tasks(under) });
        for r in crews.get(&t.id).into_iter().flatten() {
            out.push(Line { name: r.name.as_str().into(), bold: false, indent: indent.saturating_add(1), of: Of::Assignment(t.id, r.id) });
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

/// Resource Usage, or Task Usage with `tasks`: a line for each of `figures` ([`DayFigure::Work`] when none).
pub(crate) fn usage(p: &Project, s: &Schedule, tasks: bool, title: &str, figures: &[DayFigure]) -> Printed {
    let (width, height, margin) = p.page.points();
    let (left, right, top) = (margin, width - margin, margin + 20.0);
    let figures = if figures.is_empty() { &[DayFigure::Work] } else { figures };
    let others = if figures == [DayFigure::Work] { Ok(DayAmounts::default()) } else { crate::model::day_amounts(p, s) };
    let (used, others) = match crate::model::usage(p, s).and_then(|u| Ok((u, others?))) {
        Ok(u) => u,
        Err(e) => {
            let mut page = Page::new(width, height);
            frame(&mut page, p, title, 1, 1);
            page.text((left, top + 14.0), right - left, SIZE, false, INK, &e.to_string());
            return Printed { pages: vec![page], left_off: Vec::new() };
        }
    };
    let cells = Cells::new(p, Some(s));
    let all = figures != [DayFigure::Work];
    let rows = if tasks { by_task(p, &cells, all) } else { by_resource(p, &used, all) };
    let filled = Figures::new(p, &used, &others);
    // Money takes more room than hours; and with several figures, each line says which it is.
    let money = figures.iter().any(|f| !is_work(*f));
    let (total_w, cell_w) = if money { (62.0, 40.0) } else { (WORK_W, CELL_W) };
    let several = figures.len() > 1;
    let total_at = left + NAME_W + if several { DETAIL_W } else { 0.0 };
    let columns = Columns::new(p, s, total_at + total_w, right, cell_w, None);
    let first = top + HEAD;
    let per_page = (((height - margin - 14.0 - first) / ROW).floor() as usize).max(1);
    let lines = rows.len().saturating_mul(figures.len());
    let whole = lines.div_ceil(per_page).max(1);
    let count = whole.min(MAX_PAGES);
    let mut pages = Vec::with_capacity(count);
    for n in 0..count {
        let shown = (n * per_page..lines.min((n + 1) * per_page))
            .filter_map(|k| Some((k % figures.len() == 0, rows.get(k / figures.len())?, *figures.get(k % figures.len())?)));
        let shown: Vec<(bool, &Line<'_>, DayFigure)> = shown.collect();
        let mut page = Page::new(width, height);
        frame(&mut page, p, title, n + 1, count);
        let end = first + ROW * shown.len() as f32;
        page.rect(left, top, columns.right(), first, HEADING);
        for (k, (start, line, figure)) in shown.into_iter().enumerate() {
            let y = first + ROW * k as f32;
            let days = filled.days(&line.of, figure);
            let over = match line.of {
                Of::Resource(r) if figure == DayFigure::Work => used.resource(r).map(|u| &u.over),
                _ => None,
            };
            let running = figure == DayFigure::CumulativeCost;
            for (i, (from, to)) in columns.spans.iter().enumerate() {
                let over = over.is_some_and(|o| o.range(*from..*to).next().is_some());
                if over {
                    page.rect(columns.x(i), y, columns.x(i + 1), y + ROW, OVER);
                }
                // A running total goes on to the end of what it adds up.
                if running && !days.iter().any(|d| d.range(*from..).next().is_some()) {
                    continue;
                }
                let sum = |sum: i64, w: &i64| sum.saturating_add(*w);
                let of = |d: &BTreeMap<Date, i64>| {
                    if running { d.range(..*to).map(|x| x.1).fold(0, sum) } else { d.range(*from..*to).map(|x| x.1).fold(0, sum) }
                };
                let n = days.iter().fold(0i64, |a, d| a.saturating_add(of(d)));
                if n > 0 {
                    let text = amount(p, &line.of, figure, n);
                    let room = columns.width - 3.0;
                    let x = columns.x(i + 1) - 2.0 - text_width(&text, 6.5, false).min(room);
                    page.text((x, y + 9.0), room, 6.5, false, if over { CRITICAL } else { INK }, &text);
                }
            }
            if start || k == 0 {
                let indent = (line.indent.min(10) * 8) as f32;
                let colour = if over.is_some_and(|o| !o.is_empty()) { CRITICAL } else { INK };
                page.text((left + 3.0 + indent, y + 9.0), NAME_W - indent - 6.0, SIZE, line.bold, colour, &line.name);
            }
            if several {
                page.text((left + NAME_W + 3.0, y + 9.0), DETAIL_W - 6.0, 7.0, false, DIM, figure.name());
            }
            let total = days.iter().flat_map(|d| d.values()).fold(0i64, |a, w| a.saturating_add(*w));
            let total = amount(p, &line.of, figure, total);
            let x = total_at + total_w - 3.0 - text_width(&total, SIZE, line.bold).min(total_w - 4.0);
            page.text((x, y + 9.0), total_w - 4.0, SIZE, line.bold, INK, &total);
            page.line(vec![(left, y + ROW), (columns.right(), y + ROW)], 0.3, RULE);
        }
        columns.head(&mut page, p, top, end);
        page.text((left + 3.0, first - 8.0), NAME_W - 6.0, SIZE, true, INK, if tasks { "Task Name" } else { "Resource Name" });
        let heading = if several { "Total" } else { figures.first().map_or("", |f| f.name()) };
        page.text((total_at + 3.0, first - 8.0), total_w - 4.0, SIZE, true, INK, heading);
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
    let columns = Columns::new(p, s, left + NAME_W, right, CELL_W, None);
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
