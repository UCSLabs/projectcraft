//! A report's charts as marks on a page: columns, bars, lines, areas, pies and doughnuts, with a
//! side for each of up to two kinds of amount, a key and the values.

use crate::model::{ChartKind, DateFormat, Project, ReportTheme};
use crate::page::{Mark, Page, Rgb, text_width};
use crate::print::{DIM, INK, RULE, WHITE};
use crate::report_data::{Measure, Plot, Series};

const SIZE: f32 = 7.0;
/// Most slices of a pie; the rest are one, Other.
const SLICES: usize = 12;

/// How a chart is drawn.
pub(crate) struct Look<'a> {
    pub kind: ChartKind,
    pub theme: ReportTheme,
    pub legend: bool,
    pub labels: bool,
    pub p: &'a Project,
    pub dates: DateFormat,
}

/// The theme's colours, then paler ones of them.
pub(crate) fn colour(theme: ReportTheme, i: usize) -> Rgb {
    let list = theme.colours();
    let (r, g, b) = list.get(i % list.len()).copied().unwrap_or((90, 90, 90));
    let pale = |c: u8| {
        let by = u32::try_from((i / list.len()) % 3).unwrap_or(0) * 30;
        u8::try_from((u32::from(c) * (100 - by) + 255 * by) / 100).unwrap_or(c)
    };
    Rgb(pale(r), pale(g), pale(b))
}

/// The amounts up one side.
struct Axis {
    measure: Measure,
    from: i64,
    step: i64,
    steps: i64,
}

impl Axis {
    /// Round steps from the least to the most, nothing among them unless they are dates.
    fn over(measure: Measure, values: impl Iterator<Item = i64>, whole: i64) -> Axis {
        let (mut low, mut high) = values.fold((i64::MAX, i64::MIN), |(l, h), n| (l.min(n), h.max(n)));
        if low > high {
            (low, high) = (0, 0);
        }
        if measure != Measure::Date {
            (low, high) = (low.min(0), high.max(0));
        }
        let step = crate::report::step(high.saturating_sub(low).max(1), whole);
        let from = low.div_euclid(step).saturating_mul(step);
        let steps = (1..=7).find(|n| from.saturating_add(step.saturating_mul(*n)) >= high).unwrap_or(7);
        Axis { measure, from, step, steps }
    }

    /// 0 at its foot, 1 at its head.
    fn at(&self, n: i64) -> f32 {
        let all = self.step as f64 * self.steps as f64;
        (((n as f64 - self.from as f64) / all) as f32).clamp(0.0, 1.0)
    }

    fn marks(&self) -> impl Iterator<Item = i64> + '_ {
        (0..=self.steps).map(|i| self.from.saturating_add(self.step.saturating_mul(i)))
    }
}

/// What it says when there is nothing to draw.
pub(crate) fn nothing(plot: &Plot) -> &str {
    if plot.series.is_empty() && plot.warnings.is_empty() {
        "Choose a field to show"
    } else if plot.series.is_empty() {
        "None of its fields can be drawn"
    } else if !plot.labels.is_empty() {
        "Its fields have no amounts yet"
    } else {
        "No task, resource or day passes its filter"
    }
}

/// Draws `plot` between the corners. Returns what it had to leave out.
pub(crate) fn draw(page: &mut Page, (x0, y0, x1, y1): (f32, f32, f32, f32), plot: &Plot, look: &Look) -> Option<String> {
    let empty = plot.labels.is_empty() || plot.series.iter().all(|s| s.points.iter().all(Option::is_none));
    if x1 - x0 < 30.0 || y1 - y0 < 30.0 {
        return None;
    }
    if empty {
        page.text((x0 + 3.0, f32::midpoint(y0, y1)), x1 - x0 - 6.0, 9.0, false, DIM, nothing(plot));
        return None;
    }
    if look.kind.is_round() {
        return round(page, (x0, y0, x1, y1), plot, look);
    }
    // A side for the first kind of amount and one for the next.
    let mut measures: Vec<Measure> = Vec::new();
    for s in &plot.series {
        if !measures.contains(&s.measure) {
            measures.push(s.measure);
        }
    }
    let left_out: Vec<&str> =
        plot.series.iter().filter(|s| measures.iter().position(|m| *m == s.measure).is_some_and(|i| i > 1)).map(|s| s.name.as_str()).collect();
    measures.truncate(2);
    let shown: Vec<(usize, &Series)> = plot.series.iter().enumerate().filter(|(_, s)| measures.contains(&s.measure)).collect();
    let axes: Vec<Axis> = measures
        .iter()
        .map(|m| {
            let own: Vec<&Series> = shown.iter().map(|(_, s)| *s).filter(|s| s.measure == *m).collect();
            let whole = m.whole(look.p);
            if look.kind.is_stacked() {
                // Those above nothing and those below are stacked apart.
                let ends = (0..plot.labels.len()).flat_map(|i| {
                    let each = own.iter().filter_map(|s| s.points.get(i).copied().flatten());
                    let (down, up) = each.fold((0i64, 0i64), |(d, u), n| if n < 0 { (d.saturating_add(n), u) } else { (d, u.saturating_add(n)) });
                    [down, up]
                });
                Axis::over(*m, ends, whole)
            } else {
                Axis::over(*m, own.iter().flat_map(|s| s.points.iter().flatten().copied()), whole)
            }
        })
        .collect();
    let y1 = if look.legend { y1 - key(page, (x0, x1, y1), &shown, look) } else { y1 };
    let across = matches!(look.kind, ChartKind::Bar | ChartKind::StackedBar);
    let plan = if across { bars(page, (x0, y0, x1, y1), &axes, plot, look) } else { upright(page, (x0, y0, x1, y1), &axes, plot, look) };
    let frame = plan?;
    match look.kind {
        ChartKind::Line => lines(page, &frame, &axes, &shown, look),
        ChartKind::Area | ChartKind::StackedArea => areas(page, &frame, &axes, &shown, look),
        _ => blocks(page, &frame, &axes, &shown, look, across),
    }
    (!left_out.is_empty()).then(|| format!("{} left out: a chart has room for two kinds of amount", left_out.join(", ")))
}

/// Where the amounts and the labels go.
struct Frame {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    /// How much of the way along each label has.
    each: f32,
}

/// The names of the fields with their colours, at the foot. Returns its height.
fn key(page: &mut Page, (x0, x1, foot): (f32, f32, f32), shown: &[(usize, &Series)], look: &Look) -> f32 {
    let wide = |s: &Series| (text_width(&s.name, SIZE, false) + 22.0).min(x1 - x0);
    let mut rows: Vec<Vec<(usize, &Series)>> = vec![Vec::new()];
    let mut x = 0.0;
    for (i, s) in shown {
        if x + wide(s) > x1 - x0 && x > 0.0 {
            if rows.len() == 3 {
                break;
            }
            rows.push(Vec::new());
            x = 0.0;
        }
        x += wide(s);
        if let Some(row) = rows.last_mut() {
            row.push((*i, s));
        }
    }
    let tall = 11.0 * rows.len() as f32;
    for (n, row) in rows.iter().enumerate() {
        let (mut x, y) = (x0, foot - tall + 11.0 * n as f32 + 8.0);
        for (i, s) in row {
            page.rect(x, y - 6.0, x + 7.0, y + 1.0, colour(look.theme, *i));
            page.text((x + 10.0, y), wide(s) - 12.0, SIZE, false, DIM, &s.name);
            x += wide(s);
        }
    }
    tall + 4.0
}

fn upright(page: &mut Page, (x0, y0, x1, y1): (f32, f32, f32, f32), axes: &[Axis], plot: &Plot, look: &Look) -> Option<Frame> {
    let texts: Vec<Vec<(f32, String)>> = axes.iter().map(|a| a.marks().map(|n| (a.at(n), a.measure.text(n, look.p, look.dates))).collect()).collect();
    let side = |i: usize| {
        let wide = texts.get(i).map_or(0.0, |t| t.iter().map(|(_, t)| text_width(t, SIZE, false)).fold(0.0, f32::max) + 6.0);
        wide.min((x1 - x0) / 4.0)
    };
    let (left, right) = (x0 + side(0), x1 - side(1));
    let (head, foot) = (y0 + 5.0, y1 - 13.0);
    if right - left < 10.0 || foot - head < 10.0 {
        return None;
    }
    let at = |f: f32| foot - (foot - head) * f;
    for (i, marks) in texts.iter().enumerate() {
        for (f, t) in marks {
            let wide = text_width(t, SIZE, false).min(side(i) - 4.0);
            if i == 0 {
                page.line(vec![(left, at(*f)), (right, at(*f))], 0.4, RULE);
                page.text((left - 4.0 - wide, at(*f) + 2.5), side(i) - 4.0, SIZE, false, DIM, t);
            } else {
                page.text((right + 4.0, at(*f) + 2.5), side(i) - 4.0, SIZE, false, DIM, t);
            }
        }
    }
    if let Some(a) = axes.first() {
        let y = at(a.at(0));
        page.line(vec![(left, y), (right, y)], 0.8, DIM);
    }
    let each = (right - left) / plot.labels.len().max(1) as f32;
    let widest = plot.labels.iter().map(|t| text_width(t, SIZE, false)).fold(0.0, f32::max).min(90.0) + 4.0;
    // One in so many has its name, when there isn't room for all.
    let every = ((widest.min((right - left) / 2.0) / each).ceil() as usize).max(1);
    for (i, t) in plot.labels.iter().enumerate().step_by(every) {
        let room = (each * every as f32 - 3.0).max(1.0);
        let wide = text_width(t, SIZE, false).min(room);
        let middle = left + each * (i as f32 + 0.5);
        page.text(((middle - wide / 2.0).min(x1 - wide).max(left), foot + 9.0), room, SIZE, false, DIM, t);
    }
    Some(Frame { x0: left, y0: head, x1: right, y1: foot, each })
}

/// The same lying down: the labels at the left, the first at the top.
fn bars(page: &mut Page, (x0, y0, x1, y1): (f32, f32, f32, f32), axes: &[Axis], plot: &Plot, look: &Look) -> Option<Frame> {
    let names = plot.labels.iter().map(|t| text_width(t, SIZE, false)).fold(0.0, f32::max).min((x1 - x0) * 0.35) + 6.0;
    let (left, right) = (x0 + names, x1 - 8.0);
    let (head, foot) = (y0 + if axes.len() > 1 { 11.0 } else { 3.0 }, y1 - 12.0);
    if right - left < 10.0 || foot - head < 10.0 {
        return None;
    }
    let at = |f: f32| left + (right - left) * f;
    for (i, a) in axes.iter().enumerate() {
        for n in a.marks() {
            let (x, t) = (at(a.at(n)), a.measure.text(n, look.p, look.dates));
            if i == 0 {
                page.line(vec![(x, head), (x, foot)], 0.4, RULE);
            }
            let room = (right - left) / a.steps.max(1) as f32 - 3.0;
            let wide = text_width(&t, SIZE, false).min(room.max(1.0));
            let y = if i == 0 { foot + 9.0 } else { head - 4.0 };
            page.text(((x - wide / 2.0).min(x1 - wide), y), room.max(1.0), SIZE, false, DIM, &t);
        }
    }
    if let Some(a) = axes.first() {
        let x = at(a.at(0));
        page.line(vec![(x, head), (x, foot)], 0.8, DIM);
    }
    let each = (foot - head) / plot.labels.len().max(1) as f32;
    let every = ((9.0 / each).ceil() as usize).max(1);
    for (i, t) in plot.labels.iter().enumerate().step_by(every) {
        let y = head + each * (i as f32 + 0.5) + 2.5;
        page.text((left - 4.0 - text_width(t, SIZE, false).min(names - 6.0), y), names - 5.0, SIZE, false, DIM, t);
    }
    Some(Frame { x0: left, y0: head, x1: right, y1: foot, each })
}

fn axis_of<'a>(axes: &'a [Axis], s: &Series) -> Option<&'a Axis> {
    axes.iter().find(|a| a.measure == s.measure)
}

/// Columns, or bars lying down.
fn blocks(page: &mut Page, f: &Frame, axes: &[Axis], shown: &[(usize, &Series)], look: &Look, across: bool) {
    let stacked = look.kind.is_stacked();
    let room = f.each * 0.76;
    // Stacks side by side when there are two kinds of amount.
    let slots = if stacked { axes.len() } else { shown.len() }.max(1);
    let wide = room / slots as f32;
    let count = shown.iter().map(|(_, s)| s.points.len()).max().unwrap_or(0);
    for i in 0..count {
        let mut tops = vec![(0i64, 0i64); axes.len()];
        for (k, (which, s)) in shown.iter().enumerate() {
            let Some(place) = axes.iter().position(|a| a.measure == s.measure) else { continue };
            let (Some(a), Some(n)) = (axes.get(place), s.points.get(i).copied().flatten()) else { continue };
            let zero = if a.measure == Measure::Date { a.from } else { 0 };
            let (from, to, slot) = match tops.get_mut(place).filter(|_| stacked) {
                Some((down, up)) => {
                    let end = if n < 0 { down } else { up };
                    let from = *end;
                    *end = end.saturating_add(n);
                    (from, *end, place)
                }
                None => (zero, n, k),
            };
            if from == to {
                continue;
            }
            let along = f.each * i as f32 + (f.each - room) / 2.0 + wide * slot as f32;
            let (a0, a1) = (a.at(from), a.at(to));
            let thin = (wide * 0.94).max(0.2);
            let t = a.measure.text(n, look.p, look.dates);
            let text = text_width(&t, SIZE, false);
            if across {
                let x = |v: f32| f.x0 + (f.x1 - f.x0) * v;
                let (from, to, y) = (x(a0), x(a1), f.y0 + along);
                page.rect(from.min(to), y, from.max(to), y + thin, colour(look.theme, *which));
                if look.labels && thin >= 6.5 && n != 0 {
                    if stacked && (to - from).abs() > text + 4.0 {
                        page.text((f32::midpoint(from, to) - text / 2.0, y + thin / 2.0 + 2.5), text + 1.0, SIZE, false, WHITE, &t);
                    } else if !stacked {
                        let x = if n < 0 { to - text - 2.0 } else { (to + 2.0).min(f.x1 - text) };
                        page.text((x, y + thin / 2.0 + 2.5), text + 1.0, SIZE, false, INK, &t);
                    }
                }
            } else {
                let y = |v: f32| f.y1 - (f.y1 - f.y0) * v;
                let (from, to, x) = (y(a0), y(a1), f.x0 + along);
                page.rect(x, from.min(to), x + thin, from.max(to), colour(look.theme, *which));
                if look.labels && text <= wide + 4.0 && n != 0 {
                    let x = x + (thin - text) / 2.0;
                    if stacked && (to - from).abs() > 9.0 {
                        page.text((x, f32::midpoint(from, to) + 2.5), text + 1.0, SIZE, false, WHITE, &t);
                    } else if !stacked {
                        page.text((x, if n < 0 { to + 8.0 } else { to - 2.0 }), text + 1.0, SIZE, false, INK, &t);
                    }
                }
            }
        }
    }
}

/// The runs of points one after another with a value: where one is missing, the line stops.
fn runs(points: &[Option<(f32, f32)>]) -> impl Iterator<Item = Vec<(f32, f32)>> + '_ {
    points.split(Option::is_none).filter(|r| !r.is_empty()).map(|r| r.iter().flatten().copied().collect())
}

fn lines(page: &mut Page, f: &Frame, axes: &[Axis], shown: &[(usize, &Series)], look: &Look) {
    for (which, s) in shown {
        let Some(a) = axis_of(axes, s) else { continue };
        let ink = colour(look.theme, *which);
        let place = |(i, n): (usize, &Option<i64>)| n.map(|n| (f.x0 + f.each * (i as f32 + 0.5), f.y1 - (f.y1 - f.y0) * a.at(n)));
        let points: Vec<_> = s.points.iter().enumerate().map(place).collect();
        for run in runs(&points) {
            if let [(x, y)] = run.as_slice() {
                page.rect(x - 2.0, y - 2.0, x + 2.0, y + 2.0, ink);
            } else {
                page.line(run, 1.6, ink);
            }
        }
        if look.labels {
            label_points(page, f, &points, s, look);
        }
    }
}

/// Each value over its point, one in so many when there isn't room.
fn label_points(page: &mut Page, f: &Frame, points: &[Option<(f32, f32)>], s: &Series, look: &Look) {
    let mut free = f.x0;
    for (at, n) in points.iter().zip(&s.points) {
        let (Some((x, y)), Some(n)) = (at, n) else { continue };
        let t = s.measure.text(*n, look.p, look.dates);
        let wide = text_width(&t, SIZE, false);
        let from = (x - wide / 2.0).min(f.x1 - wide);
        if from >= free {
            page.text((from, y - 4.0), wide + 1.0, SIZE, false, INK, &t);
            free = from + wide + 3.0;
        }
    }
}

fn areas(page: &mut Page, f: &Frame, axes: &[Axis], shown: &[(usize, &Series)], look: &Look) {
    let stacked = look.kind.is_stacked();
    let count = shown.iter().map(|(_, s)| s.points.len()).max().unwrap_or(0);
    // Those above nothing and those below are stacked apart.
    let mut under: Vec<Vec<(i64, i64)>> = vec![vec![(0, 0); count]; axes.len()];
    for (which, s) in shown {
        let Some(place) = axes.iter().position(|a| a.measure == s.measure) else { continue };
        let (Some(a), Some(under)) = (axes.get(place), under.get_mut(place)) else { continue };
        let zero = if a.measure == Measure::Date { a.from } else { 0 };
        let y = |n: i64| f.y1 - (f.y1 - f.y0) * a.at(n);
        let mut both: Vec<Option<(f32, f32, f32)>> = Vec::with_capacity(count);
        for (i, (n, (down, up))) in s.points.iter().zip(under.iter_mut()).enumerate() {
            let x = f.x0 + f.each * (i as f32 + 0.5);
            both.push(n.map(|n| {
                let base = if n < 0 { down } else { up };
                let from = if stacked { *base } else { zero };
                let to = if stacked { from.saturating_add(n) } else { n };
                if stacked {
                    *base = to;
                }
                (x, y(to), y(from))
            }));
        }
        let ink = colour(look.theme, *which);
        for run in both.split(Option::is_none).filter(|r| !r.is_empty()) {
            let top: Vec<(f32, f32)> = run.iter().flatten().map(|(x, to, _)| (*x, *to)).collect();
            if let [(x, _)] = top.as_slice() {
                let (to, from) = run.iter().flatten().map(|(_, to, from)| (*to, *from)).next().unwrap_or_default();
                page.rect(x - 1.5, to.min(from), x + 1.5, to.max(from), ink);
                continue;
            }
            let mut points = top.clone();
            points.extend(run.iter().flatten().rev().map(|(x, _, from)| (*x, *from)));
            // Those behind show through where areas aren't stacked.
            let fill = if stacked { ink } else { tint(ink) };
            page.marks.push(Mark::Fill { points, colour: fill });
            page.line(top, 1.4, ink);
        }
        if look.labels {
            let tops: Vec<Option<(f32, f32)>> = both.iter().map(|p| p.map(|(x, to, _)| (x, to))).collect();
            label_points(page, f, &tops, s, look);
        }
    }
}

fn tint(c: Rgb) -> Rgb {
    let pale = |v: u8| u8::try_from((u32::from(v) * 35 + 255 * 65) / 100).unwrap_or(v);
    Rgb(pale(c.0), pale(c.1), pale(c.2))
}

/// A pie or a doughnut of the first field's amounts.
fn round(page: &mut Page, (x0, y0, x1, y1): (f32, f32, f32, f32), plot: &Plot, look: &Look) -> Option<String> {
    let s = plot.series.first()?;
    let mut slices: Vec<(String, i64)> =
        plot.labels.iter().zip(&s.points).filter_map(|(l, n)| n.filter(|n| *n > 0).map(|n| (l.clone(), n))).collect();
    let below = s.points.iter().flatten().any(|n| *n < 0);
    if slices.is_empty() {
        page.text((x0 + 3.0, f32::midpoint(y0, y1)), x1 - x0 - 6.0, 9.0, false, DIM, "Nothing above zero to share out");
        return None;
    }
    if slices.len() > SLICES {
        let rest = slices.split_off(SLICES - 1).iter().fold(0i64, |sum, (_, n)| sum.saturating_add(*n));
        slices.push(("Other".to_owned(), rest));
    }
    let all = slices.iter().fold(0.0, |sum, (_, n)| sum + *n as f64);
    let key = if look.legend { ((x1 - x0) * 0.42).min(190.0) } else { 0.0 };
    let r = ((x1 - x0 - key).min(y1 - y0) / 2.0 - 4.0).max(5.0);
    let (cx, cy) = (x0 + (x1 - x0 - key) / 2.0, f32::midpoint(y0, y1));
    let hole = if look.kind == ChartKind::Doughnut { r * 0.55 } else { 0.0 };
    // From the top, clockwise.
    let on = |turn: f64, r: f32| {
        let angle = (turn * std::f64::consts::TAU) as f32;
        (cx + r * angle.sin(), cy - r * angle.cos())
    };
    let mut turn = 0.0;
    for (i, (_, n)) in slices.iter().enumerate() {
        let part = *n as f64 / all;
        let steps = ((part * 72.0).ceil() as usize).clamp(1, 72);
        let arc = |r: f32| (0..=steps).map(move |k| on(turn + part * k as f64 / steps as f64, r)).collect::<Vec<_>>();
        let mut points = arc(r);
        if hole > 0.0 {
            points.extend(arc(hole).into_iter().rev());
        } else if part < 1.0 {
            points.push((cx, cy));
        }
        page.marks.push(Mark::Fill { points, colour: colour(look.theme, i) });
        if part < 1.0 {
            page.line(vec![on(turn, hole), on(turn, r)], 0.8, WHITE);
        }
        turn += part;
    }
    let percent = |n: i64| format!("{:.0}%", n as f64 / all * 100.0);
    if look.labels {
        let mut turn = 0.0;
        for (_, n) in &slices {
            let part = *n as f64 / all;
            let (x, y) = on(turn + part / 2.0, if hole > 0.0 { f32::midpoint(hole, r) } else { r * 0.68 });
            let t = percent(*n);
            let wide = text_width(&t, SIZE, true);
            if part * f64::from(r) * std::f64::consts::TAU * 0.68 > f64::from(wide) {
                page.text((x - wide / 2.0, y + 2.5), wide + 1.0, SIZE, true, WHITE, &t);
            }
            turn += part;
        }
    }
    if look.legend {
        let x = x1 - key + 6.0;
        let fits = (((y1 - y0) / 11.0) as usize).max(1);
        let mut y = cy - 5.5 * slices.len().min(fits) as f32 + 8.0;
        for (i, (name, n)) in slices.iter().take(fits).enumerate() {
            let value = s.measure.text(*n, look.p, look.dates);
            let wide = text_width(&value, SIZE, false).min(key / 2.0);
            page.rect(x, y - 6.0, x + 7.0, y + 1.0, colour(look.theme, i));
            page.text((x + 10.0, y), (x1 - x - wide - 15.0).max(1.0), SIZE, false, DIM, name);
            page.text((x1 - wide - 1.0, y), wide + 1.0, SIZE, false, INK, &value);
            y += 11.0;
        }
    }
    let more = plot.series.len() > 1;
    match (more, below) {
        (true, _) => Some(format!("Only {} is drawn: slices are of one field", s.name)),
        (false, true) => Some("Amounts below zero have no slice".to_owned()),
        _ => None,
    }
}
