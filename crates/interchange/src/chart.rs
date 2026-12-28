//! A report's charts as marks on a page: columns, bars, lines, areas, pies and doughnuts, with a
//! side for each of up to two kinds of amount, a key and the values.

use crate::model::{ChartKind, DateFormat, Project, ReportTheme};
use crate::page::{Mark, Page, Rgb, text_width};
use crate::print::{DIM, INK, RULE, WHITE};
use crate::report_data::{Measure, Plot, Series};

const SIZE: f32 = 7.0;
/// The most a chart with depth goes back, up and to the right.
const DEPTH: f32 = 9.0;
/// Most slices of a pie; the rest are one, Other.
const SLICES: usize = 12;

/// How a chart is drawn.
pub(crate) struct Look<'a> {
    pub kind: ChartKind,
    pub theme: ReportTheme,
    pub legend: bool,
    pub labels: bool,
    /// With depth.
    pub solid: bool,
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
    if matches!(look.kind, ChartKind::Radar | ChartKind::FilledRadar) {
        return radar(page, (x0, y0, x1, y1), plot, look);
    }
    if look.kind == ChartKind::Surface {
        return surface(page, (x0, y0, x1, y1), plot, look);
    }
    let stock = look.kind == ChartKind::Stock;
    if stock && (plot.series.len() < 4 || plot.series.iter().take(4).any(|s| plot.series.first().is_some_and(|f| f.measure != s.measure))) {
        let text = "Choose four fields of one kind: open, high, low and close";
        page.text((x0 + 3.0, f32::midpoint(y0, y1)), x1 - x0 - 6.0, 9.0, false, DIM, text);
        return None;
    }
    // A side for the first kind of amount and one for the next.
    let mut measures: Vec<Measure> = Vec::new();
    for s in &plot.series {
        if !measures.contains(&s.measure) {
            measures.push(s.measure);
        }
    }
    // Of a stock chart, all but its four.
    let most = if stock { 4 } else { usize::MAX };
    let past = |(i, s): &(usize, &Series)| *i >= most || measures.iter().position(|m| *m == s.measure).is_some_and(|i| i > 1);
    let left_out: Vec<&str> = plot.series.iter().enumerate().filter(past).map(|(_, s)| s.name.as_str()).collect();
    if stock {
        measures.truncate(1);
    }
    measures.truncate(2);
    let shown: Vec<(usize, &Series)> = plot.series.iter().enumerate().take(most).filter(|(_, s)| measures.contains(&s.measure)).collect();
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
    let y1 = if look.legend && !stock { y1 - key(page, (x0, x1, y1), &shown, look) } else { y1 };
    let across = matches!(look.kind, ChartKind::Bar | ChartKind::StackedBar);
    // Depth goes up and to the right.
    let (y0, x1) = if look.solid { (y0 + DEPTH, x1 - DEPTH) } else { (y0, x1) };
    let plan = if across { bars(page, (x0, y0, x1, y1), &axes, plot, look) } else { upright(page, (x0, y0, x1, y1), &axes, plot, look) };
    let frame = plan?;
    match look.kind {
        ChartKind::Stock => candles(page, &frame, &axes, &shown, look),
        ChartKind::Line => lines(page, &frame, &axes, &shown, look),
        ChartKind::Area | ChartKind::StackedArea => areas(page, &frame, &axes, &shown, look),
        _ => blocks(page, &frame, &axes, &shown, look, across),
    }
    let why = if stock { "a stock chart shows four fields" } else { "a chart has room for two kinds of amount" };
    (!left_out.is_empty()).then(|| format!("{} left out: {why}", left_out.join(", ")))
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
fn blocks(under: &mut Page, f: &Frame, axes: &[Axis], shown: &[(usize, &Series)], look: &Look, across: bool) {
    let stacked = look.kind.is_stacked();
    // The values go over every block.
    let page = &mut Page::new(0.0, 0.0);
    let room = f.each * 0.76;
    // Stacks side by side when there are two kinds of amount.
    let slots = if stacked { axes.len() } else { shown.len() }.max(1);
    let wide = room / slots as f32;
    let count = shown.iter().map(|(_, s)| s.points.len()).max().unwrap_or(0);
    let deep = if look.solid { (f.each * 0.2).min(DEPTH) } else { 0.0 };
    // With depth, those behind go first: by row, then along it.
    let mut solids: Vec<(f32, f32, [f32; 4], Rgb)> = Vec::new();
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
                if look.solid {
                    solids.push((-y, from.min(to), [from.min(to), y, from.max(to), y + thin], colour(look.theme, *which)));
                } else {
                    page.rect(from.min(to), y, from.max(to), y + thin, colour(look.theme, *which));
                }
                if look.labels && thin >= 6.5 && n != 0 {
                    if stacked && (to - from).abs() > text + 4.0 {
                        page.text((f32::midpoint(from, to) - text / 2.0, y + thin / 2.0 + 2.5), text + 1.0, SIZE, false, WHITE, &t);
                    } else if !stacked {
                        let x = if n < 0 { to - text - 2.0 } else { (to + 2.0 + deep).min(f.x1 - text) };
                        page.text((x, y + thin / 2.0 + 2.5), text + 1.0, SIZE, false, INK, &t);
                    }
                }
            } else {
                let y = |v: f32| f.y1 - (f.y1 - f.y0) * v;
                let (from, to, x) = (y(a0), y(a1), f.x0 + along);
                if look.solid {
                    solids.push((x, -from.max(to), [x, from.min(to), x + thin, from.max(to)], colour(look.theme, *which)));
                } else {
                    page.rect(x, from.min(to), x + thin, from.max(to), colour(look.theme, *which));
                }
                if look.labels && text <= wide + 4.0 && n != 0 {
                    let x = x + (thin - text) / 2.0;
                    if stacked && (to - from).abs() > 9.0 {
                        page.text((x, f32::midpoint(from, to) + 2.5), text + 1.0, SIZE, false, WHITE, &t);
                    } else if !stacked {
                        page.text((x, if n < 0 { to + 8.0 } else { to - 2.0 - deep }), text + 1.0, SIZE, false, INK, &t);
                    }
                }
            }
        }
    }
    solids.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    for (_, _, [x0, y0, x1, y1], ink) in solids {
        let fill = |points: &[(f32, f32)], colour| Mark::Fill { points: points.to_vec(), colour };
        under.marks.push(fill(&[(x0, y0), (x0 + deep, y0 - deep), (x1 + deep, y0 - deep), (x1, y0)], mixed(ink, WHITE, 30)));
        under.marks.push(fill(&[(x1, y0), (x1 + deep, y0 - deep), (x1 + deep, y1 - deep), (x1, y1)], mixed(ink, INK, 35)));
        under.rect(x0, y0, x1, y1, ink);
    }
    under.marks.append(&mut page.marks);
}

/// So many hundredths of the way from one colour to another.
fn mixed(from: Rgb, to: Rgb, by: u32) -> Rgb {
    let part = |a: u8, b: u8| u8::try_from((u32::from(a) * (100 - by.min(100)) + u32::from(b) * by.min(100)) / 100).unwrap_or(a);
    Rgb(part(from.0, to.0), part(from.1, to.1), part(from.2, to.2))
}

/// The top of a line or an area with depth: a ribbon going back from it.
fn ribbon(page: &mut Page, front: &[(f32, f32)], ink: Rgb) {
    for (a, b) in front.iter().zip(front.iter().skip(1)) {
        let points = vec![*a, (a.0 + DEPTH, a.1 - DEPTH), (b.0 + DEPTH, b.1 - DEPTH), *b];
        // The steeper it rises the less light it has.
        let steep = ((a.1 - b.1) / (b.0 - a.0).abs().max(0.1)).clamp(-1.0, 1.0);
        page.marks.push(Mark::Fill { points, colour: if steep > 0.0 { mixed(ink, INK, (steep * 30.0) as u32) } else { mixed(ink, WHITE, 30) } });
    }
}

/// Stock figures: a line from the lowest to the highest, and a box from the opening to the closing one,
/// in the first colour when it rose and the second when it fell.
fn candles(page: &mut Page, f: &Frame, axes: &[Axis], shown: &[(usize, &Series)], look: &Look) {
    let [open, high, low, close] = [0, 1, 2, 3].map(|i| shown.get(i).map(|(_, s)| *s));
    let (Some(open), Some(high), Some(low), Some(close), Some(a)) = (open, high, low, close, axes.first()) else { return };
    let y = |n: i64| f.y1 - (f.y1 - f.y0) * a.at(n);
    let wide = (f.each * 0.6).clamp(0.6, 24.0);
    for (i, (((o, h), l), c)) in open.points.iter().zip(&high.points).zip(&low.points).zip(&close.points).enumerate() {
        let x = f.x0 + f.each * (i as f32 + 0.5);
        if let (Some(h), Some(l)) = (h, l) {
            page.line(vec![(x, y(*h)), (x, y(*l))], 0.8, INK);
        }
        if let (Some(o), Some(c)) = (o, c) {
            let (top, foot) = (y(*o.max(c)), y(*o.min(c)));
            page.rect(x - wide / 2.0, top, x + wide / 2.0, foot.max(top + 0.8), colour(look.theme, usize::from(c < o)));
        }
        if look.labels
            && let Some(c) = c
        {
            let t = close.measure.text(*c, look.p, look.dates);
            let room = text_width(&t, SIZE, false);
            if room < f.each {
                page.text((x - room / 2.0, y(h.unwrap_or(*c)) - 3.0), room + 1.0, SIZE, false, INK, &t);
            }
        }
    }
}

/// The fields of the first one's kind, which share a scale, and what is said of the others.
fn alike(plot: &Plot) -> (Vec<(usize, &Series)>, Option<String>) {
    let first = plot.series.first().map(|s| s.measure);
    let (own, others): (Vec<_>, Vec<_>) = plot.series.iter().enumerate().partition(|(_, s)| Some(s.measure) == first);
    let others: Vec<&str> = others.iter().map(|(_, s)| s.name.as_str()).collect();
    (own, (!others.is_empty()).then(|| format!("{} left out: this chart shows one kind of amount", others.join(", "))))
}

/// Each label a way out from the middle, and each field a line round it.
fn radar(page: &mut Page, (x0, y0, x1, y1): (f32, f32, f32, f32), plot: &Plot, look: &Look) -> Option<String> {
    let (shown, left_out) = alike(plot);
    let ways = plot.labels.len();
    if ways < 3 {
        page.text((x0 + 3.0, f32::midpoint(y0, y1)), x1 - x0 - 6.0, 9.0, false, DIM, "A radar chart needs three tasks, resources or days");
        return left_out;
    }
    let measure = shown.first()?.1.measure;
    let axis = Axis::over(measure, shown.iter().flat_map(|(_, s)| s.points.iter().flatten().copied()), measure.whole(look.p));
    let y1 = if look.legend { y1 - key(page, (x0, x1, y1), &shown, look) } else { y1 };
    let (cx, cy) = (f32::midpoint(x0, x1), f32::midpoint(y0, y1));
    let r = ((x1 - x0) / 2.0 - 40.0).min((y1 - y0) / 2.0 - 12.0);
    if r < 8.0 {
        page.text((x0 + 3.0, cy + 3.0), x1 - x0 - 6.0, 9.0, false, DIM, "Make the chart larger to show it");
        return left_out;
    }
    let on = |i: usize, far: f32| {
        let angle = i as f32 / ways as f32 * std::f32::consts::TAU;
        (cx + r * far * angle.sin(), cy - r * far * angle.cos())
    };
    for n in axis.marks() {
        let far = axis.at(n);
        page.line((0..=ways).map(|i| on(i % ways, far)).collect(), 0.4, RULE);
    }
    let every = (ways / 24).max(1);
    for (i, t) in plot.labels.iter().enumerate().step_by(every) {
        page.line(vec![(cx, cy), on(i, 1.0)], 0.4, RULE);
        let (x, y) = on(i, 1.0);
        let room = if (x - cx).abs() < 2.0 {
            (x1 - x0) / 2.0
        } else if x > cx {
            x1 - x - 4.0
        } else {
            x - x0 - 4.0
        };
        let wide = text_width(t, SIZE, false).min(room.max(1.0));
        let at = if (x - cx).abs() < 2.0 {
            x - wide / 2.0
        } else if x > cx {
            x + 4.0
        } else {
            x - 4.0 - wide
        };
        page.text(
            (
                at,
                if y < cy - r * 0.9 {
                    y - 3.0
                } else if y > cy + r * 0.9 {
                    y + 9.0
                } else {
                    y + 2.5
                },
            ),
            room.max(1.0),
            SIZE,
            false,
            DIM,
            t,
        );
    }
    for (which, s) in &shown {
        let ink = colour(look.theme, *which);
        let mut points: Vec<Option<(f32, f32)>> = (0..ways).map(|i| s.points.get(i).copied().flatten().map(|n| on(i, axis.at(n)))).collect();
        // Where one has no figure the line stops, and it starts again after it.
        let gap = points.iter().position(Option::is_none);
        points.rotate_left(gap.unwrap_or(0));
        for mut run in runs(&points) {
            if let [(x, y)] = run.as_slice() {
                page.rect(x - 2.0, y - 2.0, x + 2.0, y + 2.0, ink);
                continue;
            }
            if look.kind == ChartKind::FilledRadar {
                let points = run.iter().copied().chain(gap.map(|_| (cx, cy))).collect();
                page.marks.extend([Mark::Solid(45), Mark::Fill { points, colour: ink }, Mark::Solid(100)]);
            }
            if gap.is_none() {
                run.extend_from_within(..2);
            }
            page.line(run, 1.4, ink);
        }
        if look.labels {
            for (i, n) in s.points.iter().enumerate().filter_map(|(i, n)| Some((i, (*n)?))).take(24) {
                let (t, (x, y)) = (s.measure.text(n, look.p, look.dates), on(i, axis.at(n)));
                page.text((x + 2.0, y - 2.0), (x1 - x - 2.0).clamp(1.0, 60.0), SIZE, false, INK, &t);
            }
        }
    }
    for n in axis.marks().skip(1) {
        let t = axis.measure.text(n, look.p, look.dates);
        page.text((cx + 2.0, cy - r * axis.at(n) + 7.0), (x1 - cx - 2.0).clamp(1.0, 60.0), SIZE - 1.0, false, DIM, &t);
    }
    left_out
}

/// Heights over a floor: along it the labels, back from the front the fields, coloured by how high.
fn surface(page: &mut Page, (x0, y0, x1, y1): (f32, f32, f32, f32), plot: &Plot, look: &Look) -> Option<String> {
    let (shown, mut left_out) = alike(plot);
    let (across, back) = (plot.labels.len(), shown.len());
    if across < 2 || back < 2 {
        let text = "A surface needs two fields of one kind, and two tasks, resources or days";
        page.text((x0 + 3.0, f32::midpoint(y0, y1)), x1 - x0 - 6.0, 9.0, false, DIM, text);
        return left_out;
    }
    let measure = shown.first()?.1.measure;
    let axis = Axis::over(measure, shown.iter().flat_map(|(_, s)| s.points.iter().flatten().copied()), measure.whole(look.p));
    let marks: Vec<(i64, String)> = axis.marks().map(|n| (n, measure.text(n, look.p, look.dates))).collect();
    let side = (marks.iter().map(|(_, t)| text_width(t, SIZE, false)).fold(0.0, f32::max) + 6.0).min((x1 - x0) / 4.0);
    let names =
        if look.legend { (shown.iter().map(|(_, s)| text_width(&s.name, SIZE, false)).fold(0.0, f32::max) + 6.0).min((x1 - x0) / 4.0) } else { 0.0 };
    let (left, right, head, foot) = (x0 + side, x1 - names, y0 + 5.0, y1 - 13.0);
    let (wide, tall) = (right - left, foot - head);
    if wide < 20.0 || tall < 20.0 {
        return left_out;
    }
    // The back is up and to the right of the front.
    let (skew, rise) = (wide * 0.25, tall * 0.3);
    let place = |i: f32, k: f32, high: f32| {
        let (along, deep) = (i / (across - 1) as f32, k / (back - 1) as f32);
        (left + (wide - skew) * along + skew * deep, foot - rise * deep - (tall - rise) * high)
    };
    let (last_i, last_k) = ((across - 1) as f32, (back - 1) as f32);
    for (n, t) in &marks {
        let high = axis.at(*n);
        page.line(vec![place(0.0, 0.0, high), place(0.0, last_k, high), place(last_i, last_k, high)], 0.4, RULE);
        let (x, y) = place(0.0, 0.0, high);
        page.text((x - 4.0 - text_width(t, SIZE, false).min(side - 4.0), y + 2.5), side - 4.0, SIZE, false, DIM, t);
    }
    page.line([(0.0, 0.0), (last_i, 0.0), (last_i, last_k), (0.0, last_k), (0.0, 0.0)].map(|(i, k)| place(i, k, 0.0)).to_vec(), 0.8, DIM);
    // As many as can be told apart; the rest are passed over.
    let step = across.div_ceil(200).max(1);
    if step > 1 {
        let text = format!("only one in {step} along it is drawn: filter or group them");
        left_out = Some(left_out.map_or_else(|| text.clone(), |l| format!("{l}; {text}")));
    }
    let high = |i: usize, k: usize| shown.get(k).and_then(|(_, s)| s.points.get(i).copied().flatten()).map(|n| axis.at(n));
    let along: Vec<usize> = (0..across).step_by(step).chain((!(across - 1).is_multiple_of(step)).then_some(across - 1)).collect();
    for k in (0..back - 1).rev() {
        for (i, j) in along.iter().zip(along.iter().skip(1)) {
            let corners = [(*i, k), (*j, k), (*j, k + 1), (*i, k + 1)];
            // A hole where any of them has no figure.
            let Some(highs) = corners.iter().map(|(i, k)| high(*i, *k)).collect::<Option<Vec<f32>>>() else { continue };
            let mean = highs.iter().sum::<f32>() / 4.0;
            let band = ((mean * axis.steps as f32) as usize).min(axis.steps.max(1) as usize - 1);
            let points: Vec<(f32, f32)> = corners.iter().zip(&highs).map(|((i, k), high)| place(*i as f32, *k as f32, *high)).collect();
            page.marks.push(Mark::Fill { points: points.clone(), colour: colour(look.theme, band) });
            page.line(points.iter().chain(points.first()).copied().collect(), 0.3, WHITE);
        }
    }
    let each = (wide - skew) / last_i;
    let widest = plot.labels.iter().map(|t| text_width(t, SIZE, false)).fold(0.0, f32::max).min(90.0) + 4.0;
    for (i, t) in plot.labels.iter().enumerate().step_by(((widest / each).ceil() as usize).max(1)) {
        let text = text_width(t, SIZE, false).min(widest);
        let x = (place(i as f32, 0.0, 0.0).0 - text / 2.0).min(x1 - text).max(x0);
        page.text((x, foot + 9.0), widest, SIZE, false, DIM, t);
    }
    if look.legend {
        for (k, (_, s)) in shown.iter().enumerate() {
            let (x, y) = place(last_i, k as f32, 0.0);
            page.text((x + 4.0, y + 2.5), (x1 - x - 4.0).max(1.0), SIZE, false, DIM, &s.name);
        }
    }
    left_out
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
                if look.solid {
                    ribbon(page, &run, ink);
                }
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
            if look.solid {
                ribbon(page, &top, ink);
                if let Some((x, to, from)) = run.iter().flatten().last() {
                    let side = vec![(*x, *to), (x + DEPTH, to - DEPTH), (x + DEPTH, from - DEPTH), (*x, *from)];
                    page.marks.push(Mark::Fill { points: side, colour: mixed(ink, INK, 35) });
                }
            }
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
    // With depth it is seen from above its edge.
    let (flat, rim) = if look.solid { (0.6, r * 0.2) } else { (1.0, 0.0) };
    let cy = cy - rim / 2.0;
    // From the top, clockwise.
    let on = |turn: f64, r: f32| {
        let angle = (turn * std::f64::consts::TAU) as f32;
        (cx + r * angle.sin(), cy - r * flat * angle.cos())
    };
    if look.solid {
        let mut turn = 0.0f64;
        for (i, (_, n)) in slices.iter().enumerate() {
            let part = *n as f64 / all;
            // The part of its edge that faces the front.
            let (from, to) = (turn.max(0.25), (turn + part).min(0.75));
            if to > from {
                let steps = (((to - from) * 72.0).ceil() as usize).clamp(1, 72);
                let edge: Vec<(f32, f32)> = (0..=steps).map(|k| on(from + (to - from) * k as f64 / steps as f64, r)).collect();
                let points = edge.iter().copied().chain(edge.iter().rev().map(|(x, y)| (*x, y + rim))).collect();
                page.marks.push(Mark::Fill { points, colour: mixed(colour(look.theme, i), INK, 35) });
            }
            turn += part;
        }
    }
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
