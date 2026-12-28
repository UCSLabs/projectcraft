//! The task sheet as printed pages: its columns, and beside them the Gantt Chart's bars, the rows
//! as the view arranges them, the headings on every page. Bars are fitted to one page's width.
//! A legend at the foot says what the bars mean.
//! lean: links are drawn between bars on the same page only.

use std::collections::HashMap;

use crate::csv_export::Cells;
use crate::model::{
    Align, BarText, Column, Date, DateFormat, Font, GroupTotals, MarkColour, Moment, Periods, Project, Schedule, ShownRow, TaskDates, TaskId,
};
use crate::page::{Page, Rgb, link_path, text_width};
use crate::report::PathShown;
use crate::table::{SheetColumn, TrackingColumn};

pub(crate) const INK: Rgb = Rgb(28, 28, 30);
pub(crate) const DIM: Rgb = Rgb(110, 110, 118);
pub(crate) const RULE: Rgb = Rgb(200, 200, 206);
pub(crate) const SHADE: Rgb = Rgb(238, 238, 241);
pub(crate) const HEADING: Rgb = Rgb(232, 235, 240);
pub(crate) const BAR: Rgb = Rgb(58, 118, 200);
pub(crate) const CRITICAL: Rgb = Rgb(200, 58, 58);
/// A critical chain's buffer.
const BUFFER: Rgb = Rgb(150, 178, 90);
const LATE: Rgb = Rgb(176, 90, 0);
pub(crate) const SUMMARY: Rgb = Rgb(60, 60, 66);
/// A task path's parts, in the order of `TaskPath::PARTS`.
const PATH: [Rgb; 4] = [Rgb(233, 179, 106), Rgb(184, 92, 0), Rgb(189, 163, 227), Rgb(106, 53, 181)];
pub(crate) const BASELINE: Rgb = Rgb(140, 140, 146);
pub(crate) const WHITE: Rgb = Rgb(255, 255, 255);

pub(crate) const SIZE: f32 = 8.0;
const ROW: f32 = 15.0;
/// The smallest a sheet is shrunk to so its columns fit.
const SMALLEST: f32 = 0.6;
/// The most days a chart covers, about 80 years.
const MAX_CHART_DAYS: i64 = 30_000;

/// How [`Printed::left_off`] says that the pages asked for were too few: nothing is missing.
pub(crate) const EVERYTHING_ON: &str = "everything on";

/// The pages, and the columns (or months) there was no room for.
pub struct Printed {
    pub pages: Vec<Page>,
    pub left_off: Vec<String>,
}

/// One line of the sheet.
struct Line {
    cells: Vec<String>,
    font: Font,
    indent: f32,
    task: Option<usize>,
    /// The whole project's own row.
    whole: bool,
}

/// A column: where it starts, its width, which side its text is on, and whether it holds amounts.
pub(crate) struct Place {
    pub x: f32,
    pub width: f32,
    pub align: Align,
    pub amount: bool,
}

pub(crate) fn amounts(c: SheetColumn) -> bool {
    match c {
        SheetColumn::Entry(c) => matches!(c, Column::Cost | Column::FixedCost),
        SheetColumn::Tracking(TrackingColumn::Earned(_)) => true,
        SheetColumn::Tracking(TrackingColumn::Figure(f)) => f.is_money(),
        SheetColumn::Tracking(c) => matches!(c, TrackingColumn::ActualCost | TrackingColumn::CostVariance),
    }
}

/// The plan's pages, its sheet with `columns` after ID and Task Name.
pub(crate) fn sheet(p: &Project, schedule: Option<&Schedule>, columns: &[SheetColumn], dates: DateFormat, path: PathShown) -> Printed {
    let (width, height, margin) = p.page.points();
    let (left, right) = (margin, width - margin);
    let format = dates;
    let cells = Cells::dated(p, schedule, format);
    let shown = cells.sheet.rows();
    let grouped = shown.rows.iter().any(|r| matches!(r, ShownRow::Group { .. }));
    let bold = Font { bold: true, ..Font::default() };
    let totals = schedule.and_then(|s| GroupTotals::new(p, s, &shown));
    let earning = columns.iter().any(|c| matches!(c, SheetColumn::Tracking(TrackingColumn::Earned(_))));
    let earned = totals.as_ref().zip(cells.sheet.earned_values().filter(|_| earning)).map(|(t, known)| t.earned(known));
    let heads = totals.as_ref().map(|t| {
        let mut c = Cells::dated(t.project(), Some(t.schedule()), format);
        c.sheet = c.sheet.with_earned(earned.as_ref());
        c
    });
    // A heading's cell; empty with nothing under it that counts.
    let head = |line: usize, c: SheetColumn| match (&totals, &heads) {
        (Some(t), Some(cells)) if c.is_totalled(p) && t.dates(line).is_some() => cells.text(line, c),
        _ => String::new(),
    };
    let mut lines: Vec<Line> = shown
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| match r {
            ShownRow::Task(row) => {
                let mut line = vec![row.saturating_add(1).to_string(), cells.sheet.name(*row).to_owned()];
                line.extend(columns.iter().map(|c| cells.text(*row, *c)));
                let level = if grouped { 0 } else { cells.sheet.level(*row).saturating_sub(1).min(12) };
                let summary = cells.sheet.is_summary(*row);
                let own = p.tasks.get(*row).map(|t| p.text_font(t, schedule.and_then(|s| s.tasks.get(&t.id)), summary)).unwrap_or_default();
                let font = Font { bold: summary || own.bold, ..own };
                Line { cells: line, font, indent: level as f32 * 8.0, task: Some(*row), whole: false }
            }
            ShownRow::Group { level, title, .. } => Line {
                cells: [String::new(), format.heading(title)].into_iter().chain(columns.iter().map(|c| head(i, *c))).collect(),
                font: bold,
                indent: (*level).min(12) as f32 * 8.0,
                task: None,
                whole: false,
            },
        })
        .collect();

    if p.show_summary && schedule.is_some_and(|s| s.project.is_some()) {
        let mut line = vec!["0".to_owned(), p.name.clone()];
        line.extend(columns.iter().map(|c| cells.project_text(*c)));
        lines.insert(0, Line { cells: line, font: bold, indent: 0.0, task: None, whole: true });
    }

    // Each column as wide as its widest cell, within reason.
    let mut headings = vec!["ID", "Task Name"];
    headings.extend(columns.iter().map(|c| c.name()));
    let wanted: Vec<f32> = headings
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let cell = |l: &Line| l.cells.get(i).map_or(0.0, |c| text_width(c, SIZE, l.font.bold) + if i == 1 { l.indent } else { 0.0 });
            let widest = lines.iter().map(cell).fold(text_width(h, SIZE, true), f32::max);
            (widest + 8.0).min(if i == 1 { 220.0 } else { 130.0 })
        })
        .collect();
    let chart = p.page.chart && schedule.is_some();
    let room = (right - left) * if chart { 0.45 } else { 1.0 };
    let total: f32 = wanted.iter().sum();
    let scale = if chart { 1.0 } else { (room / total.max(1.0)).clamp(SMALLEST, 1.0) };
    let (mut places, mut x) = (Vec::new(), left);
    for (i, w) in wanted.iter().map(|w| w * scale).enumerate() {
        // ID and Task Name always print; the rest as far as they fit.
        if i > 1 && x + w > left + room + 0.5 {
            break;
        }
        let column = i.checked_sub(2).and_then(|i| columns.get(i));
        let name = if i == 1 { Some("Task Name") } else { column.map(|c| c.name()) };
        let amount = column.is_some_and(|c| amounts(*c));
        let usual = if amount { Align::Right } else { Align::Left };
        let align = name.and_then(|n| p.column_looks.get(n)?.align).unwrap_or(usual);
        places.push(Place { x, width: w, align, amount });
        x += w;
    }
    let left_off = headings.iter().skip(places.len()).map(|h| (*h).to_owned()).collect();
    let (size, row_h) = (SIZE * scale, ROW * scale);

    let bars = schedule.filter(|_| chart).map(|s| Bars { path, ..Bars::new(p, s, x + 4.0, right, format) });
    let signs = if bars.is_some() && p.page.legend { signs(p, path, right - left) } else { Vec::new() };
    let (top, bottom) = (margin + 20.0, height - margin - 14.0 - SIGN_H * signs.len() as f32);
    let first = top + 26.0;
    let per_page = (((bottom - first) / row_h).floor() as usize).max(1);
    let count = lines.len().div_ceil(per_page).max(1);
    let mut chunks = lines.chunks(per_page);
    let mut pages = Vec::with_capacity(count);
    let dates =
        schedule.and_then(|s| s.project.as_ref()).map_or_else(String::new, |d| format!("{} – {}", format.text(d.start), format.text(d.finish)));
    for number in 1..=count {
        let lines = chunks.next().unwrap_or_default();
        let mut page = Page::new(width, height);
        crate::report::frame(&mut page, p, &dates, number, count);
        let end = first + row_h * lines.len() as f32;
        page.rect(left, top, right, first, HEADING);
        if let Some(b) = &bars {
            b.behind(&mut page, top, first, end);
        }
        for (h, at) in headings.iter().zip(&places) {
            cell(&mut page, at, first - 8.0, size, true, 0.0, h);
        }
        let mut ends = HashMap::new();
        for (i, line) in lines.iter().enumerate() {
            let y = first + row_h * i as f32;
            let base = y + row_h / 2.0 + size * 0.35;
            let task = line.task.and_then(|r| Some((p.tasks.get(r)?, cells.sheet.is_summary(r))));
            let behind = task.and_then(|(t, summary)| p.highlight(t, schedule.and_then(|s| s.tasks.get(&t.id)), summary));
            if let Some(c) = behind {
                // Beside the bars, not under them.
                page.rect(left, y, if bars.is_some() { x } else { right }, y + row_h, pale(own(c)));
            }
            let colour = task.and_then(|(t, summary)| p.text_colour(t, schedule.and_then(|s| s.tasks.get(&t.id)), summary)).map_or(INK, own);
            for (k, (text, at)) in line.cells.iter().zip(&places).enumerate() {
                let text = whole(at, size, line.font.bold, text);
                cell_in(&mut page, at, (base, size), line.font, if k == 1 { line.indent * scale } else { 0.0 }, colour, text);
            }
            page.line(vec![(left, y + row_h), (right, y + row_h)], 0.4, RULE);
            let drawn = bars.as_ref().zip(line.task).and_then(|(b, row)| Some((p.tasks.get(row)?.id, b.bar(&mut page, &cells, row, y)?)));
            ends.extend(drawn);
            if let Some(b) = bars.as_ref().filter(|_| line.whole) {
                b.whole(&mut page, y);
            }
        }
        if let Some(b) = bars.as_ref().filter(|_| p.gantt.links) {
            b.links(&mut page, lines, &ends);
        }
        if bars.is_some() {
            page.line(vec![(x, top), (x, end)], 0.6, RULE);
        }
        for (i, line) in signs.iter().enumerate() {
            legend(&mut page, line, left, bottom + 4.0 + SIGN_H * i as f32);
        }
        pages.push(page);
    }
    Printed { pages, left_off }
}

pub(crate) fn cell(page: &mut Page, at: &Place, y: f32, size: f32, bold: bool, indent: f32, text: &str) {
    cell_in(page, at, (y, size), Font { bold, ..Font::default() }, indent, INK, text);
}

/// An amount with no room for all of it is hidden: cut short, it would read as another.
pub(crate) fn whole<'a>(at: &Place, size: f32, bold: bool, text: &'a str) -> &'a str {
    if at.amount && text_width(text, size, bold) > at.width - 6.0 { "###" } else { text }
}

fn cell_in(page: &mut Page, at: &Place, (y, size): (f32, f32), font: Font, indent: f32, colour: Rgb, text: &str) {
    let room = at.width - 6.0 - indent;
    let spare = || at.width - 3.0 - text_width(text, size, font.bold);
    let x = match at.align {
        Align::Left => at.x + 3.0 + indent,
        Align::Centre => at.x + ((at.width - text_width(text, size, font.bold)) / 2.0).max(3.0 + indent),
        Align::Right => at.x + spare().max(3.0 + indent),
    };
    page.written((x, y), room, size, font, colour, text);
}

/// A task's own colour on paper.
pub(crate) fn own(colour: MarkColour) -> Rgb {
    match colour {
        MarkColour::Red => CRITICAL,
        MarkColour::Amber => LATE,
        MarkColour::Green => Rgb(46, 125, 50),
        MarkColour::Blue => BAR,
        MarkColour::Grey => DIM,
    }
}

/// A colour light enough to read text on.
fn pale(Rgb(r, g, b): Rgb) -> Rgb {
    let part = |c: u8| 255 - (255 - c) / 4;
    Rgb(part(r), part(g), part(b))
}

/// The colour of a kind of bar: the plan's own, or the usual one.
fn styled(colour: Option<MarkColour>, usual: Rgb) -> Rgb {
    colour.map_or(usual, own)
}

/// A summary's bar: thin, with a point down at each end.
fn diamond(page: &mut Page, x: f32, middle: f32, r: f32, colour: Rgb) {
    let points = vec![(x, middle - r), (x + r, middle), (x, middle + r), (x - r, middle)];
    page.marks.push(crate::page::Mark::Fill { points, colour });
}

fn summary_bar(page: &mut Page, x0: f32, x1: f32, middle: f32, colour: Rgb) {
    page.rect(x0, middle - 3.0, x1, middle, colour);
    let point = 3.0_f32.min((x1 - x0) / 2.0);
    for (outer, inner) in [(x0, x0 + point), (x1, x1 - point)] {
        let points = vec![(outer, middle), (inner, middle), (outer, middle + 3.0)];
        page.marks.push(crate::page::Mark::Fill { points, colour });
    }
}

/// What the legend explains, drawn as the bars draw it.
#[derive(Clone, Copy, PartialEq)]
enum Sign {
    Bar(Rgb),
    Progress(Rgb),
    Milestone(Rgb),
    Summary(Rgb),
    Baseline(Rgb),
    /// A thin line: slack, slippage.
    Line(Rgb),
    Deadline,
    Status,
}

const SIGN_H: f32 = 12.0;
const SIGN_W: f32 = 18.0;

/// The legend's lines, each no wider than `room`: only what this plan's bars show.
fn signs(p: &Project, path: PathShown, room: f32) -> Vec<Vec<(Sign, &'static str, f32)>> {
    let (g, c) = (&p.gantt, &p.gantt.colours);
    let based = p.baseline_used(g.baseline_shown, None);
    let outline = crate::model::Outline::of(p);
    let parts = path.map(|(_, shown)| shown).unwrap_or_default();
    let parts = PATH.into_iter().zip(crate::model::TaskPath::PARTS).zip(parts).map(|((c, name), on)| (Sign::Bar(c), name, on));
    let list = [
        (Sign::Bar(styled(c.task, BAR)), "Task", true),
        (Sign::Bar(styled(c.critical, CRITICAL)), "Critical", g.critical),
        (Sign::Bar(styled(c.late, LATE)), "Late", g.late && p.status_date.is_some()),
        (Sign::Bar(BUFFER), "Buffer", p.chain_plan().is_some_and(|c| !c.buffers.is_empty())),
        (Sign::Progress(styled(c.task, BAR)), "Progress", p.tasks.iter().any(|t| t.actual_start.is_some())),
        (Sign::Milestone(styled(c.milestone.or(c.task), BAR)), "Milestone", p.tasks.iter().any(|t| t.milestone.unwrap_or(t.duration == 0))),
        (Sign::Summary(styled(c.summary, SUMMARY)), "Summary", p.show_summary || (0..p.tasks.len()).any(|r| outline.is_summary(r))),
        (Sign::Baseline(styled(c.baseline, BASELINE)), "Baseline", g.baseline && based),
        (Sign::Line(styled(c.baseline, BASELINE)), "Slippage", g.slippage && based),
        (Sign::Line(DIM), "Slack", g.slack),
        (Sign::Deadline, "Deadline", p.tasks.iter().any(|t| t.deadline.is_some())),
        (Sign::Status, "Status date", p.status_date.is_some()),
    ];
    let mut lines: Vec<Vec<(Sign, &'static str, f32)>> = Vec::new();
    let mut x = f32::MAX;
    for (sign, name, _) in list.into_iter().chain(parts).filter(|(.., on)| *on) {
        let width = SIGN_W + 4.0 + text_width(name, 7.0, false) + 14.0;
        if x + width > room {
            lines.push(Vec::new());
            x = 0.0;
        }
        if let Some(line) = lines.last_mut() {
            line.push((sign, name, x));
        }
        x += width;
    }
    lines
}

fn legend(page: &mut Page, line: &[(Sign, &'static str, f32)], left: f32, top: f32) {
    let y = top + SIGN_H / 2.0;
    for (sign, name, x) in line {
        let (x0, x1) = (left + x, left + x + SIGN_W);
        let middle = (x0 + x1) / 2.0;
        let mut fill = |points, colour| page.marks.push(crate::page::Mark::Fill { points, colour });
        match *sign {
            Sign::Bar(c) => page.rect(x0, y - 3.0, x1, y + 3.0, c),
            Sign::Progress(c) => {
                page.rect(x0, y - 3.0, x1, y + 3.0, c);
                page.rect(x0, y - 1.0, middle, y + 1.0, WHITE);
            }
            Sign::Milestone(c) => fill(vec![(middle, y - 3.5), (middle + 3.5, y), (middle, y + 3.5), (middle - 3.5, y)], c),
            Sign::Summary(c) => summary_bar(page, x0, x1, y + 1.0, c),
            Sign::Baseline(c) => page.rect(x0, y - 1.0, x1, y + 1.0, c),
            Sign::Line(c) => page.line(vec![(x0, y), (x1, y)], 1.0, c),
            Sign::Deadline => fill(vec![(middle - 3.0, y - 3.0), (middle + 3.0, y - 3.0), (middle, y + 2.5)], INK),
            Sign::Status => page.line(vec![(middle, y - 4.0), (middle, y + 4.0)], 1.0, LATE),
        }
        page.text((x1 + 4.0, y + 2.5), 100.0, 7.0, false, DIM, name);
    }
}

/// A bar's left and right ends and its middle.
type Ends = (f32, f32, f32);

/// The chart: the days from `origin`, `day_w` apart, between `left` and `right`.
pub(crate) struct Bars<'a> {
    p: &'a Project,
    s: &'a Schedule,
    origin: Date,
    days: i64,
    pub day_w: f32,
    left: f32,
    right: f32,
    dates: DateFormat,
    path: PathShown<'a>,
}

impl<'a> Bars<'a> {
    pub fn new(p: &'a Project, s: &'a Schedule, left: f32, right: f32, dates: DateFormat) -> Bars<'a> {
        let whole = s.project.as_ref();
        let origin = p.page.from.unwrap_or_else(|| whole.map_or(p.start, |d| d.start.min(p.start)));
        let last = p.page.to.unwrap_or_else(|| whole.map_or(origin, |d| d.finish));
        let days = last.days_since(origin).saturating_add(1).clamp(1, MAX_CHART_DAYS);
        // A chart of the whole plan keeps room after the last bar for its text.
        let days = if p.page.to.is_none() { days.saturating_add(days / 5).saturating_add(2) } else { days };
        Bars { p, s, origin, days, day_w: (right - left).max(1.0) / days as f32, left, right, dates, path: None }
    }

    /// Whether any day from `from` to `to` is on the chart.
    pub fn shows(&self, from: Date, to: Date) -> bool {
        to >= self.origin && from.days_since(self.origin) < self.days
    }

    /// A day's left edge, kept within the chart.
    pub fn day(&self, d: Date) -> f32 {
        (self.left + d.days_since(self.origin).clamp(-1, self.days.saturating_add(1)) as f32 * self.day_w).clamp(self.left, self.right)
    }

    pub fn at(&self, m: Moment) -> f32 {
        let day = d_plus(self.left, m.date.days_since(self.origin), self.day_w);
        (day + self.p.calendar.share_of_day(m) * self.day_w).clamp(self.left, self.right)
    }

    /// Days off shaded, the status date's line, and the two rows of the timescale.
    pub fn behind(&self, page: &mut Page, top: f32, first: f32, end: f32) {
        if self.day_w >= 2.0 && self.p.gantt.shade_days_off {
            for d in (0..self.days).filter_map(|n| self.origin.add_days(n)).filter(|d| self.p.calendar.times_on(*d).is_empty()) {
                page.rect(self.day(d), first, (self.day(d) + self.day_w).min(self.right), end, SHADE);
            }
        }
        // The smallest unit with room for its label, and the next one up over it.
        let minor = Unit::ALL.into_iter().find(|u| u.days() * self.day_w >= u.room()).unwrap_or(Unit::Year);
        let middle = (top + first) / 2.0;
        // The larger unit's lines run down the chart; the smaller one's would crowd it.
        self.scale(page, minor, middle, first, if minor.over().is_some() { first } else { end });
        if let Some(major) = minor.over() {
            self.scale(page, major, top, middle, end);
        }
        page.line(vec![(self.left, middle), (self.right, middle)], 0.4, RULE);
        if let Some(d) = self.p.status_date.filter(|d| (0..self.days).contains(&d.days_since(self.origin))) {
            let x = self.day(d) + self.day_w;
            page.line(vec![(x, first), (x, end)], 1.0, LATE);
        }
    }

    /// One row of the timescale: a tick and a label at each of `unit`'s starts.
    fn scale(&self, page: &mut Page, unit: Unit, top: f32, bottom: f32, end: f32) {
        // Years narrower than their label are labelled every so many.
        let step = if unit == Unit::Year { (unit.room() / (unit.days() * self.day_w)).ceil().clamp(1.0, 1_000.0) as i32 } else { 1 };
        let last = self.origin.add_days(self.days);
        let mut at = Some(unit.start(self.origin, self.p.options.periods));
        while let Some(d) = at.filter(|d| last.is_none_or(|l| *d < l)) {
            at = unit.next(d, step).filter(|n| *n > d);
            let (x0, x1) = (self.day(d), at.map_or(self.right, |n| self.day(n)));
            if d > self.origin {
                page.line(vec![(x0, top), (x0, end)], 0.4, RULE);
            }
            let label = if unit == Unit::Week && end > bottom {
                format!("{} {}", unit.label(d, self.p.options.periods), d.ymd().0)
            } else {
                unit.label(d, self.p.options.periods)
            };
            // A part of a unit at an edge has its label only when it fits.
            if text_width(&label, 7.0, false) + 3.0 <= x1 - x0 {
                page.text((x0 + 2.0, bottom - 4.0), x1 - x0, 7.0, false, DIM, &label);
            }
        }
    }

    /// The whole project's bar.
    fn whole(&self, page: &mut Page, top: f32) {
        if let Some(d) = self.s.project.as_ref().filter(|d| self.shows(d.start, d.finish)) {
            let x0 = self.at(d.start_at);
            summary_bar(page, x0, self.at(d.finish_at).max(x0 + 1.5), top + ROW / 2.0, styled(self.p.gantt.colours.summary, SUMMARY));
        }
    }

    /// A row's bar, from `top` down; none when it is outside the days shown.
    fn bar(&self, page: &mut Page, cells: &Cells, row: usize, top: f32) -> Option<Ends> {
        let task = self.p.tasks.get(row)?;
        let d: &TaskDates = self.s.tasks.get(&task.id)?;
        let format = &self.p.gantt;
        let middle = top + ROW / 2.0;
        let after = |d: Date| d.days_since(self.origin) >= self.days;
        if let Some(b) = task.baselines.iter().find(|b| b.slot == format.baseline_shown) {
            let (x0, x1) = (self.at(b.start), self.at(b.finish));
            if x1 > x0 && format.baseline {
                page.rect(x0, top + ROW - 3.5, x1, top + ROW - 1.5, styled(format.colours.baseline, BASELINE));
            }
            let start = self.at(d.start_at);
            if format.slippage && x0 != start {
                page.line(vec![(x0, middle), (start, middle)], 1.0, styled(format.colours.baseline, BASELINE));
            }
        }
        if task.details.hide_bar || d.finish < self.origin || after(d.start) {
            return None;
        }
        let summary = cells.sheet.is_summary(row);
        let (x0, x1) = (self.at(d.start_at), self.at(d.finish_at));
        let x1 = if d.milestone { x0 } else { x1.max(x0 + 1.5) };
        let late = format.late && !summary && self.p.status_date.is_some_and(|s| d.is_late(s));
        let on_path = self.path.and_then(|(path, shown)| PATH.get(path.part(shown, task.id)?).copied());
        let colour = match on_path {
            Some(colour) => colour,
            None if d.inactive => RULE,
            None if task.details.bar_colour.is_some() => task.details.bar_colour.map_or(BAR, own),
            None if summary => styled(format.colours.summary, SUMMARY),
            None if d.milestone && format.colours.milestone.is_some() => styled(format.colours.milestone, BAR),
            None if task.chain.buffer.is_some() => BUFFER,
            None if late => styled(format.colours.late, LATE),
            None if d.critical && format.critical => styled(format.colours.critical, CRITICAL),
            None => styled(format.colours.task, BAR),
        };
        if format.slack && !d.inactive && !summary && d.slack > 0 {
            let end = (self.day(d.late_finish) + self.day_w).min(self.right).max(x1);
            page.line(vec![(x1, middle), (end, middle), (end, middle - 2.5), (end, middle + 2.5)], 1.0, DIM);
        }
        if d.milestone {
            diamond(page, x0, middle, 4.0, colour);
        } else if summary {
            summary_bar(page, x0, x1, middle, colour);
            for (_, d) in self.p.rolled_up_bars(cells.sheet.outline(), row, self.s) {
                let own = if d.critical && format.critical { styled(format.colours.critical, CRITICAL) } else { styled(format.colours.task, BAR) };
                let (from, to) = (self.at(d.start_at), self.at(d.finish_at));
                if d.milestone {
                    diamond(page, from, middle, 3.0, own);
                } else {
                    page.rect(from, middle - 2.5, to.max(from + 1.0), middle + 2.5, own);
                }
            }
        } else {
            let whole = [(d.start_at, d.finish_at)];
            let parts = self.s.segments.get(&task.id).map_or(&whole[..], Vec::as_slice);
            let done = d.complete_through.map_or(x0, |m| self.at(m));
            let mut last: Option<f32> = None;
            for (a, b) in parts.iter().map(|(a, b)| (self.at(*a), self.at(*b).max(self.at(*a) + 1.0))) {
                if let Some(l) = last.filter(|l| *l < a) {
                    page.marks.push(crate::page::Mark::Line { points: vec![(l, middle), (a, middle)], width: 0.8, dashed: true, colour });
                }
                page.rect(a, middle - 3.5, b, middle + 3.5, colour);
                if done > a {
                    page.rect(a, middle - 1.0, done.min(b), middle + 1.0, WHITE);
                }
                last = Some(b);
            }
        }
        let label = match format.text {
            BarText::ResourceNames => self.p.resource_names(task.id),
            BarText::PercentComplete => format!("{}%", d.percent_complete),
            BarText::Name => task.name.clone(),
            BarText::Dates => format!("{} – {}", self.dates.text(d.start), self.dates.text(d.finish)),
            BarText::None => String::new(),
        };
        let x = x1 + 7.0;
        page.text((x, middle + 2.3), self.right - x, 6.5, false, INK, &label);
        if let Some(dl) = task.deadline.filter(|dl| *dl >= self.origin && !after(*dl)) {
            let (x, c) = ((self.day(dl) + self.day_w).min(self.right), if d.deadline_missed { CRITICAL } else { INK });
            page.marks.push(crate::page::Mark::Fill { points: vec![(x - 3.0, top + 1.0), (x + 3.0, top + 1.0), (x, top + 6.5)], colour: c });
        }
        Some((x0, x1, middle))
    }

    fn links(&self, page: &mut Page, lines: &[Line], ends: &HashMap<TaskId, Ends>) {
        for task in lines.iter().filter_map(|l| self.p.tasks.get(l.task?)) {
            let Some(to) = ends.get(&task.id) else { continue };
            for (from, kind) in task.preds.iter().filter_map(|l| Some((ends.get(&l.pred)?, l.kind))) {
                let (path, head) = link_path(*from, *to, kind, ROW);
                page.line(path, 0.6, DIM);
                page.marks.push(crate::page::Mark::Fill { points: head.to_vec(), colour: DIM });
            }
        }
    }
}

fn d_plus(left: f32, days: i64, day_w: f32) -> f32 {
    left + days.clamp(-4_000_000, 4_000_000) as f32 * day_w
}

/// A row of the timescale.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Unit {
    pub const ALL: [Unit; 5] = [Unit::Day, Unit::Week, Unit::Month, Unit::Quarter, Unit::Year];

    pub fn name(self) -> &'static str {
        match self {
            Unit::Day => "Day",
            Unit::Week => "Week",
            Unit::Month => "Month",
            Unit::Quarter => "Quarter",
            Unit::Year => "Year",
        }
    }

    /// Its days, at the least.
    fn days(self) -> f32 {
        match self {
            Unit::Day => 1.0,
            Unit::Week => 7.0,
            Unit::Month => 28.0,
            Unit::Quarter => 90.0,
            Unit::Year => 365.0,
        }
    }

    /// The width its label needs, in points.
    fn room(self) -> f32 {
        match self {
            Unit::Day => 11.0,
            Unit::Week => 26.0,
            Unit::Month | Unit::Quarter => 18.0,
            Unit::Year => 22.0,
        }
    }

    pub fn over(self) -> Option<Unit> {
        match self {
            Unit::Day => Some(Unit::Week),
            Unit::Week => Some(Unit::Month),
            Unit::Month | Unit::Quarter => Some(Unit::Year),
            Unit::Year => None,
        }
    }

    /// The start of the one `d` is in.
    pub fn start(self, d: Date, periods: Periods) -> Date {
        let (y, m, _) = d.ymd();
        match self {
            Unit::Day => d,
            Unit::Week => periods.week_of(d),
            Unit::Month => Date::from_ymd(y, m, 1).unwrap_or(d),
            Unit::Quarter => periods.quarter_of(d).0,
            Unit::Year => periods.year_of(d),
        }
    }

    pub fn next(self, d: Date, step: i32) -> Option<Date> {
        let (y, m, _) = d.ymd();
        let month = |more: u32| if m + more > 12 { Date::from_ymd(y + 1, m + more - 12, 1) } else { Date::from_ymd(y, m + more, 1) };
        match self {
            Unit::Day => d.add_days(1),
            Unit::Week => d.add_days(7),
            Unit::Month => month(1),
            Unit::Quarter => month(3),
            Unit::Year => Date::from_ymd(y.saturating_add(step), m, 1),
        }
    }

    pub fn label(self, d: Date, periods: Periods) -> String {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let (_, m, day) = d.ymd();
        let month = usize::try_from(m).ok().and_then(|m| MONTHS.get(m.checked_sub(1)?)).copied().unwrap_or("");
        match self {
            Unit::Day => day.to_string(),
            Unit::Week => format!("{day} {month}"),
            Unit::Month => month.to_owned(),
            Unit::Quarter => format!("Q{}", periods.quarter_of(d).1),
            Unit::Year => periods.year_name(d),
        }
    }
}

#[cfg(test)]
mod amount_tests {
    use super::*;

    #[test]
    fn an_amount_is_never_cut_short() {
        let mut at = Place { x: 0.0, width: 30.0, align: Align::Left, amount: true };
        assert_eq!((whole(&at, 8.0, false, "£12,500.00"), whole(&at, 8.0, false, "£5")), ("###", "£5"));
        at.amount = false;
        assert_eq!(whole(&at, 8.0, false, "A long name"), "A long name");
    }
}
