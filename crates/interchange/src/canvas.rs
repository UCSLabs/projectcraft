//! A custom report laid out: each object's marks on one canvas as long as it needs to be, which the
//! screen draws whole and the printer in pages, so the two can't differ.
//!
//! A table is as tall as its rows, and what lies below it moves down as far as it grew past the box
//! it was given. No row is cut by the end of a page: it starts the next, under the headings again.

use crate::chart::{self, Look};
use crate::model::{
    Align, CustomReport, DateFormat, Font, ObjectKind, Project, ReportAlign, ReportBy, ReportObject, ReportPicture, ReportShape, ReportTable,
    ReportText, Schedule, ShapeKind,
};
use crate::page::{Mark, Page, Rgb, text_width};
use crate::picture::Shot;
use crate::print::{DIM, HEADING, INK, Place, Printed, RULE, SHADE, cell, whole};
use crate::report_data::{Grid, Line, Source};

const ROW: f32 = 14.0;
const SIZE: f32 = 8.0;
const TITLE: f32 = 17.0;
const NOTE: f32 = 10.0;
const CARD: f32 = 38.0;
/// Most cells the tables of a report show together: a hundred thousand rows of ten.
const MAX_CELLS: usize = 1_000_000;
/// The most amounts drawn in all of a report's charts.
const MAX_AMOUNTS: usize = 200_000;
/// Most pages a report runs to.
pub const MAX_PAGES: usize = 1_000;

/// An object on the canvas, in points.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    pub id: u32,
    /// Where it is, and how large: a table's height is its rows'.
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub marks: Vec<Mark>,
    /// What it couldn't show, and why.
    pub warnings: Vec<String>,
    /// Whether the end of a page or the side of the paper cuts it.
    pub cut: bool,
}

/// What a page has room for inside its margins, header and footer.
pub fn paper(p: &Project) -> (f32, f32) {
    let (width, height, margin) = p.page.points();
    ((width - 2.0 * margin).max(50.0), (height - 2.0 * margin - 42.0).max(50.0))
}

/// Every object of `report`, from the back to the front.
pub fn draw(report: &CustomReport, p: &Project, s: &Schedule, dates: DateFormat) -> Vec<Drawn> {
    let source = Source::new(p, s, dates);
    let size = paper(p);
    let at = |n: i32| n as f32 / 10.0;
    // From the top down, for how far each moves.
    let mut order: Vec<(usize, &ReportObject)> = report.objects.iter().enumerate().collect();
    order.sort_by_key(|(_, o)| o.y);
    // Each table that grew: where its box ends, and how far what is below it moves.
    let mut grown: Vec<(i32, f32)> = Vec::new();
    let mut out: Vec<(usize, Drawn)> = Vec::with_capacity(order.len());
    let mut room = MAX_CELLS;
    let mut amounts = MAX_AMOUNTS;
    for (place, o) in order {
        let moved = grown.iter().filter(|(end, _)| *end <= o.y).map(|(_, by)| *by).fold(0.0, f32::max);
        let mut d = Drawn {
            id: o.id,
            x: at(o.x),
            y: at(o.y) + moved,
            width: at(o.width),
            height: at(o.height),
            marks: Vec::new(),
            warnings: Vec::new(),
            cut: false,
        };
        // Marks are gathered on a page of no size; only their places count.
        let mut page = Page::new(0.0, 0.0);
        match &o.kind {
            ObjectKind::Chart(c) => {
                let mut plot = if amounts > 0 { source.plot(&c.data) } else { Default::default() };
                let fit = amounts / plot.labels.len().max(1);
                if amounts == 0 || plot.series.len() > fit {
                    plot.series.truncate(fit);
                    plot.warnings.push("The report's charts have more amounts than are drawn: filter or group them".to_owned());
                }
                amounts = amounts.saturating_sub(plot.series.len().saturating_mul(plot.labels.len()));
                let look = Look { kind: c.chart, theme: report.theme, legend: c.legend, labels: c.labels, p, dates };
                let top = d.y + title(&mut page, &d, &o.title);
                let more = plot.more;
                let foot = d.y + d.height - if plot.warnings.is_empty() && more == 0 { 0.0 } else { NOTE };
                let left_out = chart::draw(&mut page, (d.x, top, d.x + d.width, foot), &plot, &look);
                d.warnings.append(&mut plot.warnings);
                d.warnings.extend(left_out);
                if more > 0 {
                    d.warnings.push(format!("{more} more don't fit a chart: filter or group them"));
                }
                note(&mut page, &d, d.y + d.height);
            }
            ObjectKind::Table(t) => {
                let bottom = table(&mut page, &mut d, t, o, &source, size.1, &mut room);
                let grew = bottom - (d.y + d.height);
                if grew > 0.0 {
                    d.height += grew;
                    grown.push((o.y.saturating_add(o.height), moved + grew));
                } else if moved > 0.0 {
                    grown.push((o.y.saturating_add(o.height), moved));
                }
            }
            ObjectKind::Text(t) => text_box(&mut page, &d, t, report, p, s, dates),
            ObjectKind::Shape(shape) => draw_shape(&mut page, &d, shape, report),
            ObjectKind::Picture(q) => picture(&mut page, &mut d, q, p),
        }
        d.marks = page.marks;
        let crosses = !matches!(o.kind, ObjectKind::Table(_)) && (d.y / size.1).floor() < ((d.y + d.height - 0.05) / size.1).floor();
        let past = d.y + d.height > size.1 * MAX_PAGES as f32 + 0.05;
        if past {
            d.warnings.push(format!("It goes past page {MAX_PAGES}, the last that is printed"));
        }
        d.cut = crosses || past || d.x + d.width > size.0 + 0.05;
        out.push((place, d));
    }
    out.sort_by_key(|(place, _)| *place);
    out.into_iter().map(|(_, d)| d).collect()
}

/// An object's title over it. Returns the room it took.
fn title(page: &mut Page, d: &Drawn, text: &str) -> f32 {
    title_at(page, d, d.y, text)
}

fn title_at(page: &mut Page, d: &Drawn, y: f32, text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    page.text((d.x, y + 11.0), d.width, 10.0, true, INK, text);
    TITLE
}

/// The first of an object's warnings, along its foot.
fn note(page: &mut Page, d: &Drawn, foot: f32) {
    if let Some(first) = d.warnings.first() {
        let more = d.warnings.len().saturating_sub(1);
        let text = if more > 0 { format!("{first} (and {more} more)") } else { first.clone() };
        page.text((d.x, foot - 2.5), d.width, 7.0, false, DIM, &text);
    }
}

/// Down to the next page when `room` more from `y` would cross the end of one; and whether it did.
fn fits(y: f32, room: f32, tall: f32) -> (f32, bool) {
    let end = ((y / tall).floor() + 1.0) * tall;
    if room < tall && y + room > end + 0.05 { (end, true) } else { (y, false) }
}

/// Draws a table from its top; returns where it ends. `room` is how many cells the report has left.
fn table(page: &mut Page, d: &mut Drawn, t: &ReportTable, o: &ReportObject, source: &Source, tall: f32, room: &mut usize) -> f32 {
    let mut grid = if *room > 0 { source.table(&t.data) } else { Grid::default() };
    if *room == 0 {
        d.warnings.push("The report's other tables show as much as fits: filter them, or put this one on another report".to_owned());
    }
    let lines = *room / grid.headings.len().max(1);
    grid.more = grid.more.saturating_add(grid.lines.len().saturating_sub(lines));
    grid.lines.truncate(lines);
    *room = room.saturating_sub(grid.lines.len().saturating_mul(grid.headings.len()));
    // Its title stays with what is under it.
    let head = if o.title.is_empty() { 0.0 } else { TITLE };
    let (top, _) = fits(d.y, head + if t.cards { CARD } else { 2.0 * ROW }, tall);
    let mut y = top + title_at(page, d, top, &o.title);
    d.warnings.append(&mut grid.warnings);
    if grid.more > 0 {
        d.warnings.push(format!("{} more rows aren't shown: filter them", grid.more));
    }
    let why = match (grid.headings.is_empty(), grid.lines.is_empty()) {
        (true, _) if d.warnings.is_empty() => "Choose a field to show",
        (true, _) => "None of its fields are in this plan",
        (_, true) if t.data.by == ReportBy::Resources => "No resource passes its filter",
        (_, true) => "No task passes its filter",
        _ => "",
    };
    if !why.is_empty() {
        page.text((d.x + 3.0, y + 12.0), d.width - 6.0, 9.0, false, DIM, why);
        y += 2.0 * ROW;
    } else if t.cards && t.data.by == ReportBy::Project {
        y = cards(page, d, &grid, y, tall);
    } else {
        y = rows(page, d, &grid, y, tall);
    }
    if !d.warnings.is_empty() {
        y = fits(y, NOTE, tall).0 + NOTE;
        note(page, d, y);
    }
    y
}

/// Each figure of the one row large under its name.
fn cards(page: &mut Page, d: &Drawn, grid: &Grid, mut y: f32, tall: f32) -> f32 {
    let Some(Line::Row { cells, .. }) = grid.lines.first() else { return y };
    let along = ((d.width / 105.0) as usize).clamp(1, cells.len().max(1));
    let step = d.width / along as f32;
    let each: Vec<(&String, &String)> = grid.headings.iter().zip(cells).collect();
    for row in each.chunks(along) {
        (y, _) = fits(y, CARD, tall);
        for (i, (name, value)) in row.iter().enumerate() {
            let x = d.x + step * i as f32;
            page.rect(x, y, x + step - 6.0, y + CARD, HEADING);
            page.text((x + 6.0, y + 12.0), step - 18.0, 7.0, false, DIM, name);
            page.text((x + 6.0, y + 29.0), step - 18.0, 13.0, true, INK, if value.is_empty() { "–" } else { value });
        }
        y += CARD + 6.0;
    }
    y
}

fn rows(page: &mut Page, d: &mut Drawn, grid: &Grid, mut y: f32, tall: f32) -> f32 {
    let amounts: Vec<usize> = grid.amounts.iter().enumerate().filter(|(_, a)| **a).map(|(i, _)| i).collect();
    // The widest of a few hundred rows is near enough, and a long table's costs no more.
    let some: Vec<Vec<String>> = grid
        .lines
        .iter()
        .take(500)
        .map(|l| match l {
            Line::Group { cells, .. } | Line::Row { cells, .. } => cells.clone(),
        })
        .collect();
    let (places, _) = crate::report::columns(&grid.headings, &amounts, &some, d.x, d.x + d.width);
    let left_off: Vec<&str> = grid.headings.iter().skip(places.len()).map(String::as_str).collect();
    if !left_off.is_empty() {
        d.warnings.push(format!("No room for {}: make the table wider, or show fewer fields", left_off.join(", ")));
    }
    let right = d.x + d.width;
    let headings = |page: &mut Page, y: f32| {
        page.rect(d.x, y, right, y + ROW, HEADING);
        for (at, h) in places.iter().zip(&grid.headings) {
            cell(page, at, y + 10.0, SIZE, true, 0.0, h);
        }
        y + ROW
    };
    (y, _) = fits(y, 2.0 * ROW, tall);
    y = headings(page, y);
    for line in &grid.lines {
        let (at, next) = fits(y, ROW, tall);
        y = if next { headings(page, at) } else { at };
        let write = |page: &mut Page, cells: &[String], bold: bool, indent: f32, skip: usize| {
            for (i, (at, text)) in places.iter().zip(cells).enumerate().skip(skip) {
                cell(page, at, y + 10.0, SIZE, bold, if i == grid.names { indent } else { 0.0 }, whole(at, SIZE, bold, text));
            }
        };
        match line {
            Line::Group { level, title, cells } => {
                page.rect(d.x, y, right, y + ROW, SHADE);
                let indent = 8.0 * (*level).min(5) as f32;
                // As far as the first of its figures.
                let end = places.iter().zip(cells).find(|(_, c)| !c.is_empty()).map_or(right, |(at, _)| at.x);
                let room = if end > d.x + 1.0 { end - d.x } else { right - d.x };
                let at = Place { x: d.x, width: room, align: Align::Left, amount: false };
                cell(page, &at, y + 10.0, SIZE, true, indent, title);
                write(page, cells, true, 0.0, usize::from(end <= d.x + 1.0));
            }
            Line::Row { indent, bold, cells } => {
                write(page, cells, *bold, 8.0 * (*indent).min(10) as f32, 0);
                page.line(vec![(d.x, y + ROW), (right, y + ROW)], 0.3, RULE);
            }
        }
        y += ROW;
    }
    y
}

/// `text` over as many lines as it needs, broken between words, and in a word only where it is
/// wider than the box.
fn wrapped(text: &str, size: f32, bold: bool, width: f32, most: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let (mut now, mut used) = (String::new(), 0.0);
        for word in line.split_inclusive(' ') {
            let bare = text_width(word.trim_end(), size, bold);
            if used + bare > width && !now.is_empty() {
                out.push(std::mem::take(&mut now));
                used = 0.0;
            }
            if bare > width {
                for c in word.chars() {
                    let wide = text_width(c.encode_utf8(&mut [0; 4]), size, bold);
                    if used + wide > width && !now.is_empty() {
                        out.push(std::mem::take(&mut now));
                        used = 0.0;
                    }
                    now.push(c);
                    used += wide;
                }
            } else {
                now.push_str(word);
                used += text_width(word, size, bold);
            }
            if out.len() >= most {
                return out;
            }
        }
        out.push(now);
        if out.len() >= most {
            return out;
        }
    }
    out
}

fn text_box(page: &mut Page, d: &Drawn, t: &ReportText, report: &CustomReport, p: &Project, s: &Schedule, dates: DateFormat) {
    let ends = s.project.as_ref().map_or((p.start, p.start), |x| (x.start, x.finish));
    let codes = [
        ("[Start]", dates.text(ends.0)),
        ("[Finish]", dates.text(ends.1)),
        ("[Status Date]", p.status_date.map(|x| dates.text(x)).unwrap_or_default()),
        ("[Report]", report.name.clone()),
        // Last, so that a plan's name isn't read for the others.
        ("[Project]", p.name.clone()),
    ];
    let text = codes.iter().fold(t.text.clone(), |text, (code, with)| text.replace(code, with));
    let (size, step) = (f32::from(t.size), f32::from(t.size) * 1.25);
    let most = ((d.height / step) as usize).max(1);
    let colour = t.colour.map_or(INK, |c| rgb(c.rgb(report.theme)));
    let font = Font { bold: t.bold, italic: t.italic, underline: t.underline };
    let room = (d.width - 4.0).max(1.0);
    for (i, line) in wrapped(&text, size, t.bold, room, most).iter().take(most).enumerate() {
        let line = line.trim_end();
        let spare = (room - text_width(line, size, t.bold)).max(0.0);
        let x = d.x
            + 2.0
            + match t.align {
                ReportAlign::Left => 0.0,
                ReportAlign::Centre => spare / 2.0,
                ReportAlign::Right => spare,
            };
        page.written((x, d.y + step * i as f32 + size), room + 1.0, size, font, colour, line);
    }
}

/// A picture in the middle of its box, as large as it goes there; or why there is none.
fn picture(page: &mut Page, d: &mut Drawn, q: &ReportPicture, p: &Project) {
    let file = q.link.as_deref().unwrap_or_default();
    let stored = q.picture.as_deref().and_then(|id| p.picture(id));
    let read = match (stored, &q.missing) {
        (Some(s), _) => crate::picture::size(&s.bytes).map(|size| (s, size)),
        (_, Some(why)) => Err(format!("{file}: {why}")),
        _ if q.link.is_some() => Err(format!("{file}: the linked picture isn't read here")),
        _ => Err("The picture isn't in this plan any more: add it again".to_owned()),
    };
    match read {
        Ok((s, (w, h))) => {
            let (w, h) = (w as f32, h as f32);
            let k = (d.width / w).min(d.height / h);
            let (width, height) = if q.stretch { (d.width, d.height) } else { (w * k, h * k) };
            let (x, y) = (d.x + (d.width - width) / 2.0, d.y + (d.height - height) / 2.0);
            page.marks.push(Mark::Picture { x, y, width, height, shot: Shot { id: s.id.clone(), bytes: s.bytes.clone() } });
        }
        Err(why) => {
            page.rect(d.x, d.y, d.x + d.width, d.y + d.height, HEADING);
            d.warnings.push(why);
            note(page, d, d.y + d.height);
        }
    }
}

fn rgb((r, g, b): (u8, u8, u8)) -> Rgb {
    Rgb(r, g, b)
}

fn draw_shape(page: &mut Page, d: &Drawn, shape: &ReportShape, report: &CustomReport) {
    let (x0, y0, x1, y1) = (d.x, d.y, d.x + d.width, d.y + d.height);
    let weight = f32::from(shape.weight) / 10.0;
    let outline = shape.outline.map(|c| rgb(c.rgb(report.theme))).filter(|_| weight > 0.0);
    if shape.shape.is_line() {
        let (a, b) = if shape.back { (x1, x0) } else { (x0, x1) };
        let (from, to) = if shape.up { ((a, y1), (b, y0)) } else { ((a, y0), (b, y1)) };
        let Some(ink) = outline else { return };
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let long = dx.hypot(dy);
        if shape.shape == ShapeKind::Line || long < 0.1 {
            page.line(vec![from, to], weight, ink);
            return;
        }
        let head = (weight * 4.0).max(6.0).min(long);
        let (ux, uy) = (dx / long, dy / long);
        let back = (to.0 - ux * head, to.1 - uy * head);
        page.line(vec![from, back], weight, ink);
        let side = head * 0.45;
        page.marks
            .push(Mark::Fill { points: vec![to, (back.0 - uy * side, back.1 + ux * side), (back.0 + uy * side, back.1 - ux * side)], colour: ink });
        return;
    }
    let mut points = if shape.shape == ShapeKind::Ellipse {
        let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
        let on = |i: u8| {
            let angle = f32::from(i) / 72.0 * std::f32::consts::TAU;
            (cx + (x1 - x0) / 2.0 * angle.sin(), cy - (y1 - y0) / 2.0 * angle.cos())
        };
        (0..72).map(on).collect()
    } else {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    };
    if let Some(fill) = shape.fill {
        page.marks.push(Mark::Fill { points: points.clone(), colour: rgb(fill.rgb(report.theme)) });
    }
    if let Some(ink) = outline {
        // Round past the first corner, for a whole one there.
        let again: Vec<_> = points.iter().take(2).copied().collect();
        points.extend(again);
        page.line(points, weight, ink);
    }
}

/// How far down a mark reaches, and from where.
fn reach(mark: &Mark) -> (f32, f32) {
    let ends = |points: &[(f32, f32)], by: f32| points.iter().fold((f32::MAX, f32::MIN), |(top, foot), (_, y)| (top.min(y - by), foot.max(y + by)));
    match mark {
        Mark::Fill { points, .. } => ends(points, 0.0),
        Mark::Line { points, width, .. } => ends(points, width / 2.0),
        Mark::Text { y, size, .. } => (y - size, y + size * 0.25),
        Mark::Picture { y, height, .. } => (*y, y + height),
        Mark::Clip(_) => (f32::MIN, f32::MAX),
    }
}

/// The report in pages, each inside its margins; the header and footer aren't on them yet.
pub(crate) fn pages(report: &CustomReport, p: &Project, s: &Schedule, dates: DateFormat) -> Printed {
    let (width, height, margin) = p.page.points();
    let (wide, tall) = paper(p);
    let drawn = draw(report, p, s, dates);
    let end = drawn.iter().map(|d| d.y + d.height).fold(0.0, f32::max);
    let all = ((end - 0.05) / tall).ceil().max(1.0) as usize;
    let count = all.min(MAX_PAGES);
    let mut pages = vec![Page::new(width, height); count];
    let (left, top) = (margin, margin + 28.0);
    for d in drawn {
        // Whatever is cut is cut at the margins.
        let area = d.cut.then_some((left, top, left + wide, top + tall));
        let first = (d.y / tall).floor().max(0.0) as usize;
        let last = ((d.y + d.height) / tall).floor().max(0.0) as usize;
        for (i, page) in pages.iter_mut().enumerate().take(last.saturating_add(1)).skip(first) {
            let (from, to) = (tall * i as f32, tall * (i as f32 + 1.0));
            // More than a hair of it, or the middle of what is no more than that.
            let shows = |(a, b): (f32, f32)| (b > from + 0.1 && a < to - 0.1) || (from..to).contains(&f32::midpoint(a, b));
            let mut on = d.marks.iter().filter(|m| shows(reach(m))).peekable();
            if on.peek().is_none() {
                continue;
            }
            page.marks.extend(area.map(|a| Mark::Clip(Some(a))));
            for m in on {
                let mut m = m.clone();
                m.shift(left, top - from);
                page.marks.push(m);
            }
            page.marks.extend(area.map(|_| Mark::Clip(None)));
        }
    }
    let more = all.saturating_sub(count);
    if let Some(last) = pages.last_mut().filter(|_| more > 0) {
        let text = format!("{more} more pages aren't printed: filter its tables");
        last.rect(left, top + tall - NOTE, left + wide, top + tall, HEADING);
        last.text((left, top + tall - 2.5), wide, 7.0, false, DIM, &text);
    }
    Printed { pages, left_off: if more > 0 { vec![format!("{more} pages")] } else { Vec::new() } }
}
