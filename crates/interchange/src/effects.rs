//! What is drawn round, over or in place of a report's object: a shadow, a glow, soft edges, a
//! reflection, a bevel, a turn in three dimensions. A PDF can't blur, so what is blurred is a picture
//! made here; the rest are marks.

use std::collections::BTreeMap;
use std::sync::Arc;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

use crate::model::{ObjectKind, ReportEffects, ReportObject, ReportTheme};
use crate::page::{Mark, Rgb};
use crate::picture::{Pixels, Shot, pixels};
use crate::print::{INK, WHITE};

/// The most dots one effect's picture has, and a report's all together; past that an object is drawn
/// without and says so.
// lean: made again at each change of the report; kept by object when a full report is felt to lag.
const MOST_ONE: f32 = 700_000.0;
const MOST_ALL: u32 = 6_000_000;
/// What a mark an effect adds counts for, in dots.
const PER_MARK: u32 = 400;
/// Dots a point, when there is room for that many.
const FINE: f32 = 2.0;

type Point = (f32, f32);

/// An object's marks with its effects, and whether they are there: those there is no room for are left out, and said.
pub(crate) fn apply(marks: Vec<Mark>, o: &ReportObject, theme: ReportTheme, room: &mut Room, warnings: &mut Vec<String>) -> (Vec<Mark>, bool) {
    let e = &o.effects;
    if *e == ReportEffects::default() || marks.is_empty() {
        return (marks, true);
    }
    let made = if matches!(o.kind, ObjectKind::Text(_)) { around_text(&marks, e, theme, room) } else { drawn(&marks, o, theme, room, warnings) };
    match made {
        Some(new) => (new, true),
        // What was worked out for it stays spent, or as much would be again for each that is left.
        None => {
            warnings.push("drawn without its effects: they are too large, or the report has too many".to_owned());
            (marks, false)
        }
    }
}

/// What a report's effects may still take, and the pictures read for them, each once.
#[derive(Clone)]
pub(crate) struct Room {
    dots: u32,
    /// Dots of the plan's own pictures still to be read.
    source: u64,
    read: BTreeMap<String, Option<Arc<Pixels>>>,
}

impl Room {
    pub(crate) fn new() -> Room {
        Room { dots: MOST_ALL, source: crate::picture::MAX_PIXELS, read: BTreeMap::new() }
    }

    /// Room for so many marks more than an object has without what makes them.
    pub(crate) fn marks(&mut self, count: usize) -> Option<()> {
        spend(self, u32::try_from(count).ok()?.checked_mul(PER_MARK)?)
    }

    /// A picture as dots: none past the room there is, and none in it when it can't be read.
    fn pixels(&mut self, shot: &Shot) -> Option<Option<Arc<Pixels>>> {
        if let Some(p) = self.read.get(&shot.id) {
            return Some(p.clone());
        }
        let Ok((w, h)) = crate::picture::size(&shot.bytes) else { return Some(None) };
        self.source = self.source.checked_sub(u64::from(w).saturating_mul(u64::from(h)))?;
        let p = pixels(&shot.bytes, 2_048).ok().map(Arc::new);
        self.read.insert(shot.id.clone(), p.clone());
        Some(p)
    }
}

fn spend(room: &mut Room, dots: u32) -> Option<()> {
    room.dots = room.dots.checked_sub(dots)?;
    Some(())
}

fn rgb((r, g, b): (u8, u8, u8)) -> Rgb {
    Rgb(r, g, b)
}

fn drawn(marks: &[Mark], o: &ReportObject, theme: ReportTheme, room: &mut Room, warnings: &mut Vec<String>) -> Option<Vec<Mark>> {
    let e = &o.effects;
    let mut own = marks.to_vec();
    let line = matches!(&o.kind, ObjectKind::Shape(s) if s.shape.is_line());
    if e.bevel > 0 && (line || outline(&own).is_none()) {
        warnings.push("a line has no bevel".to_owned());
    } else if e.bevel > 0 {
        bevel(&mut own, f32::from(e.bevel), room)?;
    }
    if let Some(t) = Turned::of(o) {
        turn(&mut own, &t, room)?;
    }
    if e.shadow.is_none() && e.glow.is_none() && e.soft == 0 && e.reflection == 0 {
        return Some(own);
    }
    let layer = Layer::of(&own, room)?;
    let mut out = Vec::new();
    let mut put = |l: &Layer, what: &str, solid: u8| -> Option<()> {
        let mark = l.mark(o.id, what)?;
        out.extend([Mark::Solid(solid), mark, Mark::Solid(100)]);
        Some(())
    };
    if let Some(s) = &e.shadow {
        let l = layer.halo(f32::from(s.blur), 1.0, rgb(s.colour.rgb(theme)), room)?;
        put(&l.moved(f32::from(s.right), f32::from(s.down)), "shadow", 100u8.saturating_sub(s.clear))?;
    }
    if e.reflection > 0 {
        put(&layer.reflection(f32::from(e.reflection) / 100.0, room)?, "reflection", 60)?;
    }
    if let Some(g) = &e.glow {
        // Solid at its edge, then gone by its size.
        put(&layer.halo(f32::from(g.size), 2.2, rgb(g.colour.rgb(theme)), room)?, "glow", 80)?;
    }
    if e.soft > 0 {
        put(&layer.soft(f32::from(e.soft), room)?, "soft", 100)?;
    } else {
        out.append(&mut own);
    }
    Some(out)
}

/// Text can't be made a picture without the font's outlines: its shadow and glow are copies of it.
fn around_text(marks: &[Mark], e: &ReportEffects, theme: ReportTheme, room: &mut Room) -> Option<Vec<Mark>> {
    let ring =
        |far: f32, n: u16| (0..n).map(move |i| (f32::from(i) / f32::from(n) * std::f32::consts::TAU).sin_cos()).map(move |(s, c)| (c * far, s * far));
    let once = letters(marks);
    let copies = |by: &[Point], colour: Rgb, solid: u8, out: &mut Vec<Mark>, room: &mut Room| -> Option<()> {
        spend(room, u32::try_from(by.len().checked_mul(once.len())?).ok()?.checked_mul(PER_MARK)?)?;
        for (dx, dy) in by {
            // Each on its own, for those over one another to add up.
            for m in &once {
                let mut m = (*m).clone();
                m.shift(*dx, *dy);
                if let Mark::Text { colour: c, .. } | Mark::Line { colour: c, .. } = &mut m {
                    *c = colour;
                }
                out.extend([Mark::Solid(solid), m]);
            }
        }
        out.push(Mark::Solid(100));
        Some(())
    };
    let mut out = Vec::new();
    if let Some(s) = &e.shadow {
        let (dx, dy, blur) = (f32::from(s.right), f32::from(s.down), f32::from(s.blur));
        let all: Vec<Point> = std::iter::once((0.0, 0.0)).chain(ring(blur * 0.35, 6)).chain(ring(blur * 0.7, 10)).collect();
        let by: Vec<Point> = all.iter().take(if s.blur == 0 { 1 } else { all.len() }).map(|(x, y)| (x + dx, y + dy)).collect();
        let solid = 100u8.saturating_sub(s.clear);
        // As solid as a shape's where all of them lie over one another.
        let each = (1.0 - (1.0 - f32::from(solid) / 100.0).max(0.0).powf(1.0 / by.len() as f32)) * 100.0;
        copies(&by, rgb(s.colour.rgb(theme)), each.ceil() as u8, &mut out, room)?;
    }
    if let Some(g) = &e.glow {
        let size = f32::from(g.size);
        let by: Vec<Point> = [0.25, 0.5, 0.75, 1.0].into_iter().flat_map(|part| ring(size * part, 12)).collect();
        copies(&by, rgb(g.colour.rgb(theme)), 8, &mut out, room)?;
    }
    out.extend(marks.iter().cloned());
    Some(out)
}

/// Each line of text once: not the copies that are its outline, nor the strips of its colours.
fn letters(marks: &[Mark]) -> Vec<&Mark> {
    let mut clipped = false;
    let mut out: Vec<&Mark> = Vec::new();
    for m in marks {
        match m {
            Mark::Clip(area) => clipped = area.is_some(),
            _ if clipped => {}
            Mark::Text { y, size, text, .. } => {
                // The one before, and the line under it, which is put before it: as many as were put before this one.
                let same = |l: &&Mark| matches!(l, Mark::Text { y: y0, text: t0, .. } if t0 == text && (y0 - y).abs() < size * 0.2);
                if let Some(at) = out.iter().rposition(|l| matches!(l, Mark::Text { .. })).filter(|at| out.get(*at).is_some_and(same)) {
                    let under = out.len().saturating_sub(at.saturating_add(1));
                    out.drain(at.saturating_sub(under)..=at);
                }
                out.push(m);
            }
            Mark::Line { .. } => out.push(m),
            _ => {}
        }
    }
    out
}

/// The corners of what an object fills: its shape's, or its picture's box.
fn outline(marks: &[Mark]) -> Option<(usize, Vec<Point>)> {
    marks.iter().enumerate().find_map(|(i, m)| match m {
        Mark::Fill { points, .. } | Mark::Blend { points, .. } if points.len() > 2 => Some((i, points.clone())),
        Mark::Picture { x, y, width, height, .. } => Some((i, vec![(*x, *y), (x + width, *y), (x + width, y + height), (*x, y + height)])),
        // One with no fill, whose line runs past its first corner to the second.
        Mark::Line { points, .. } if points.len() > 4 && points.get(..2) == points.get(points.len().saturating_sub(2)..) => {
            Some((i, points.iter().take(points.len().saturating_sub(2)).copied().collect()))
        }
        _ => None,
    })
}

/// Edges lit from the top left, `deep` points in from the outline.
fn bevel(marks: &mut Vec<Mark>, deep: f32, room: &mut Room) -> Option<()> {
    let Some((place, mut points)) = outline(marks) else { return Some(()) };
    points.dedup_by(|a, b| (a.0 - b.0).hypot(a.1 - b.1) < 0.05);
    spend(room, u32::try_from(points.len()).ok()?.checked_mul(PER_MARK * 2)?)?;
    let pairs = || points.iter().zip(points.iter().cycle().skip(1));
    // Which way round it goes: the inside is to the right of each edge, or to the left.
    let area: f32 = pairs().map(|(a, b)| a.0 * b.1 - b.0 * a.1).sum();
    let way = if area < 0.0 { -1.0 } else { 1.0 };
    // Each edge's way in.
    let into: Vec<Point> = pairs()
        .map(|(a, b)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let long = dx.hypot(dy).max(0.001);
            (-dy / long * way, dx / long * way)
        })
        .collect();
    let (left, right) = points.iter().fold((f32::MAX, f32::MIN), |(l, r), p| (l.min(p.0), r.max(p.0)));
    let (top, foot) = points.iter().fold((f32::MAX, f32::MIN), |(t, f), p| (t.min(p.1), f.max(p.1)));
    let deep = deep.min((right - left).min(foot - top) / 3.0);
    let before = into.iter().cycle().skip(into.len().saturating_sub(1));
    let inner: Vec<Point> = points
        .iter()
        .zip(before.zip(&into))
        .map(|(p, (a, b))| {
            // Where the edges either side meet once both are moved in, no further than twice as deep.
            let far = (1.0 + a.0 * b.0 + a.1 * b.1).max(0.5);
            (p.0 + (a.0 + b.0) / far * deep, p.1 + (a.1 + b.1) / far * deep)
        })
        .collect();
    let mut lit = Vec::with_capacity(points.len().saturating_mul(2));
    let sides = points.iter().zip(&inner);
    for (((a, a_in), (b, b_in)), way_in) in sides.clone().zip(sides.cycle().skip(1)).zip(&into) {
        let light = way_in.0 * 0.6 + way_in.1 * 0.8;
        lit.push(Mark::Solid((light.abs() * 55.0) as u8));
        lit.push(Mark::Fill { points: vec![*a, *b, *b_in, *a_in], colour: if light > 0.0 { WHITE } else { INK } });
    }
    lit.push(Mark::Solid(100));
    let after = place.saturating_add(1).min(marks.len());
    marks.splice(after..after, lit);
    Some(())
}

/// Turned about its middle: across an upright line, across a level one and round, seen from in front.
pub struct Turned {
    middle: Point,
    /// Where a step across goes, and a step down.
    across: [f32; 3],
    down: [f32; 3],
    /// How far off the eye is.
    eye: f32,
}

impl Turned {
    /// How an object is turned, seen from as far off as its box and its points need. None when it isn't.
    pub fn of(o: &ReportObject) -> Option<Turned> {
        if o.effects.turn == [0; 3] {
            return None;
        }
        let at = |n: i32| n as f32 / 10.0;
        let (wide, tall) = (at(o.width), at(o.height));
        let points: &[(i32, i32)] = if let ObjectKind::Shape(s) = &o.kind { &s.points } else { &[] };
        let over = |of: fn(&(i32, i32)) -> i32, long: f32| {
            let (low, high) = points.iter().map(of).fold((0, 1_000), |(l, h), n| (l.min(n), h.max(n)));
            high.saturating_sub(low) as f32 / 1_000.0 * long
        };
        let size = over(|p| p.0, wide).hypot(over(|p| p.1, tall));
        Some(Turned::new((at(o.x) + wide / 2.0, at(o.y) + tall / 2.0), o.effects.turn, size))
    }

    fn new(middle: Point, [x, y, z]: [i16; 3], size: f32) -> Turned {
        let part = |n: i16| f32::from(n).to_radians().sin_cos();
        let ((sx, cx), (sy, cy), (sz, cz)) = (part(x), part(y), part(z));
        let put = |a: f32, b: f32| {
            let (a, b) = (a * cz - b * sz, a * sz + b * cz);
            let (a, deep) = (a * cy, a * sy);
            [a, b * cx - deep * sx, b * sx + deep * cx]
        };
        // Never nearer than its own size.
        Turned { middle, across: put(1.0, 0.0), down: put(0.0, 1.0), eye: size.max(1.0) * 2.5 }
    }

    /// Where what is at `p` is seen.
    pub fn put(&self, p: Point) -> Point {
        let (x, y) = (p.0 - self.middle.0, p.1 - self.middle.1);
        let [a, b, deep] = [0, 1, 2].map(|i| x * self.across.get(i).copied().unwrap_or(0.0) + y * self.down.get(i).copied().unwrap_or(0.0));
        let k = self.eye / (self.eye + deep).max(self.eye * 0.2);
        (self.middle.0 + a * k, self.middle.1 + b * k)
    }

    /// What was at `p` before; none when it is seen edge on.
    pub fn back(&self, p: Point) -> Option<Point> {
        let (x, y, e) = (p.0 - self.middle.0, p.1 - self.middle.1, self.eye);
        let ([a0, a1, a2], [b0, b1, b2]) = (self.across, self.down);
        let (m00, m01, m10, m11) = (e * a0 - x * a2, e * b0 - x * b2, e * a1 - y * a2, e * b1 - y * b2);
        let whole = m00 * m11 - m01 * m10;
        if whole.abs() < 1e-3 {
            return None;
        }
        Some((self.middle.0 + (x * e * m11 - y * e * m01) / whole, self.middle.1 + (m00 * y * e - m10 * x * e) / whole))
    }
}

fn turn(marks: &mut [Mark], t: &Turned, room: &mut Room) -> Option<()> {
    for m in marks {
        match m {
            Mark::Fill { points, .. } | Mark::Line { points, .. } => points.iter_mut().for_each(|p| *p = t.put(*p)),
            Mark::Blend { points, ends, .. } => points.iter_mut().chain(ends).for_each(|p| *p = t.put(*p)),
            Mark::Picture { x, y, width, height, shot } => {
                let (x0, y0, w, h) = (*x, *y, *width, *height);
                let corners = [(x0, y0), (x0 + w, y0), (x0 + w, y0 + h), (x0, y0 + h)].map(|p| t.put(p));
                let mut l = Layer::over(ends(corners.into_iter())?, 1.0, room)?;
                // One that can't be read stays a grey box where it was.
                let Some(from) = room.pixels(shot)? else { continue };
                l.each(|p, dot| {
                    if let Some(q) = t.back(p) {
                        *dot = sample(&from, (q.0 - x0) / w.max(0.01), (q.1 - y0) / h.max(0.01));
                    }
                });
                *m = l.mark(0, "turned")?;
            }
            Mark::Text { .. } | Mark::Clip(_) | Mark::Solid(_) => {}
        }
    }
    Some(())
}

/// A picture's colour so far across and down it, from 0 to 1; nothing outside, and fading at its edge.
fn sample(from: &Pixels, u: f32, v: f32) -> [f32; 4] {
    let (x, y) = (u * from.width as f32 - 0.5, v * from.height as f32 - 0.5);
    let dot = |x: f32, y: f32| {
        if x < 0.0 || y < 0.0 || x >= from.width as f32 || y >= from.height as f32 {
            return [0.0; 4];
        }
        let at = (y as usize).saturating_mul(from.width as usize).saturating_add(x as usize).saturating_mul(4);
        let Some([r, g, b, a]) = from.rgba.get(at..at.saturating_add(4)).and_then(|d| <[u8; 4]>::try_from(d).ok()) else { return [0.0; 4] };
        let solid = f32::from(a) / 255.0;
        [f32::from(r) * solid, f32::from(g) * solid, f32::from(b) * solid, solid]
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let mut sum = [0.0; 4];
    for (dx, dy, part) in [(0.0, 0.0, (1.0 - fx) * (1.0 - fy)), (1.0, 0.0, fx * (1.0 - fy)), (0.0, 1.0, (1.0 - fx) * fy), (1.0, 1.0, fx * fy)] {
        sum.iter_mut().zip(dot(x0 + dx, y0 + dy)).for_each(|(s, d)| *s += d * part);
    }
    sum
}

fn ends(points: impl Iterator<Item = Point>) -> Option<(f32, f32, f32, f32)> {
    let start = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let all = points.fold(start, |(l, t, r, f), (x, y)| (l.min(x), t.min(y), r.max(x), f.max(y)));
    (all.0 <= all.2 && all.1 <= all.3).then_some(all)
}

fn bounds(marks: &[Mark]) -> Option<(f32, f32, f32, f32)> {
    ends(marks.iter().flat_map(|m| match m {
        Mark::Fill { points, .. } | Mark::Blend { points, .. } => points.clone(),
        Mark::Line { points, width, .. } => {
            let w = width / 2.0;
            points.iter().flat_map(|(x, y)| [(x - w, y - w), (x + w, y + w)]).collect()
        }
        Mark::Picture { x, y, width, height, .. } => vec![(*x, *y), (x + width, y + height)],
        Mark::Text { .. } | Mark::Clip(_) | Mark::Solid(_) => Vec::new(),
    }))
}

/// A picture being made: each dot's red, green and blue as far as it is solid, and how solid.
struct Layer {
    left: f32,
    top: f32,
    wide: usize,
    tall: usize,
    /// Dots a point.
    fine: f32,
    dots: Vec<[f32; 4]>,
}

impl Layer {
    /// An empty one over an area, with a dot or so to spare round it.
    fn over((left, top, right, foot): (f32, f32, f32, f32), least: f32, room: &mut Room) -> Option<Layer> {
        let (w, h) = (right - left + 2.0, foot - top + 2.0);
        let fine = (MOST_ONE / (w * h)).sqrt().min(FINE);
        // So coarse that it would be blocks.
        if !fine.is_finite() || fine < 0.25 * least {
            return None;
        }
        let (wide, tall) = ((w * fine).ceil() as usize, (h * fine).ceil() as usize);
        let count = wide.checked_mul(tall)?;
        spend(room, u32::try_from(count).ok()?)?;
        Some(Layer { left: left - 1.0, top: top - 1.0, wide, tall, fine, dots: vec![[0.0; 4]; count] })
    }

    fn each(&mut self, mut set: impl FnMut(Point, &mut [f32; 4])) {
        for (y, row) in self.dots.chunks_mut(self.wide.max(1)).enumerate() {
            for (x, dot) in row.iter_mut().enumerate() {
                set((self.left + (x as f32 + 0.5) / self.fine, self.top + (y as f32 + 0.5) / self.fine), dot);
            }
        }
    }

    /// The marks as they look.
    fn of(marks: &[Mark], room: &mut Room) -> Option<Layer> {
        let mut l = Layer::over(bounds(marks)?, 1.0, room)?;
        let mut solid = 1.0;
        for m in marks {
            match m {
                Mark::Solid(n) => solid = f32::from(*n) / 100.0,
                Mark::Fill { points, colour } => l.fill(std::slice::from_ref(points), solid, |_| *colour, room)?,
                Mark::Blend { points, ends: [a, b], colours } => {
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let long = (dx * dx + dy * dy).max(0.001);
                    l.fill(
                        std::slice::from_ref(points),
                        solid,
                        |p| {
                            let part = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / long).clamp(0.0, 1.0);
                            let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * part).round() as u8;
                            Rgb(mix(colours.0.0, colours.1.0), mix(colours.0.1, colours.1.1), mix(colours.0.2, colours.1.2))
                        },
                        room,
                    )?;
                }
                Mark::Line { points, width, colour, .. } => l.fill(&stroke(points, *width), solid, |_| *colour, room)?,
                Mark::Picture { x, y, width, height, shot } => {
                    let Some(from) = room.pixels(shot)? else {
                        // The grey box a page has for one that can't be read.
                        let round = vec![(*x, *y), (x + width, *y), (x + width, y + height), (*x, y + height)];
                        l.fill(&[round], solid, |_| Rgb(230, 230, 230), room)?;
                        continue;
                    };
                    let (x, y, w, h) = (*x, *y, width.max(0.01), height.max(0.01));
                    l.each(|p, dot| over(dot, sample(&from, (p.0 - x) / w, (p.1 - y) / h).map(|v| v * solid)));
                }
                Mark::Text { .. } | Mark::Clip(_) => {}
            }
        }
        Some(l)
    }

    /// Fills wherever any of the outlines goes round, its edges smooth. None when they cross more rows
    /// than there is room for.
    fn fill(&mut self, shapes: &[Vec<Point>], solid: f32, colour: impl Fn(Point) -> Rgb, room: &mut Room) -> Option<()> {
        const ROWS: usize = 4;
        let down = self.fine * ROWS as f32;
        // Only the dots it may touch are gone through: a bevel is hundreds of small ones.
        let Some((left, top, right, foot)) = ends(shapes.iter().flatten().copied()) else { return Some(()) };
        let dot = |v: f32, from: f32, most: usize| (((v - from) * self.fine).max(0.0) as usize).min(most);
        let (x0, x1) = (dot(left, self.left, self.wide), dot(right, self.left, self.wide).saturating_add(1).min(self.wide));
        let (y0, y1) = (dot(top, self.top, self.tall), dot(foot, self.top, self.tall).saturating_add(1).min(self.tall));
        let lines = y1.saturating_sub(y0).saturating_mul(ROWS);
        let area = x1.saturating_sub(x0).saturating_mul(y1.saturating_sub(y0));
        // Going through a dot costs a part of what keeping one does.
        spend(room, u32::try_from(area / 8).ok()?)?;
        // Counted before any is kept: a line that goes up and down a tall shape many times has thousands of millions.
        let edges = shapes.iter().flat_map(|points| points.iter().zip(points.iter().cycle().skip(1)));
        let crossings: f32 = edges.map(|(a, b)| ((a.1 - b.1).abs() * down).min(lines as f32)).sum();
        spend(room, crossings.ceil() as u32)?;
        let mut crossed: Vec<Vec<(f32, i32)>> = vec![Vec::new(); lines];
        for points in shapes {
            let to = |p: &Point| ((p.0 - self.left) * self.fine, (p.1 - self.top) * down - (y0 * ROWS) as f32);
            for (a, b) in points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| (to(a), to(b))) {
                let (from, till, way) = if a.1 < b.1 { (a, b, 1) } else { (b, a, -1) };
                // The rows whose middles are between its ends.
                let (first, last) = ((from.1 - 0.5).ceil().max(0.0) as usize, (till.1 - 0.5).ceil().max(0.0) as usize);
                for (n, row) in crossed.iter_mut().enumerate().take(last).skip(first) {
                    let part = (n as f32 + 0.5 - from.1) / (till.1 - from.1);
                    row.push((from.0 + (till.0 - from.0) * part, way));
                }
            }
        }
        let mut cover = vec![0.0f32; self.wide];
        for (y, rows) in (y0..).zip(crossed.chunks_mut(ROWS)) {
            cover.iter_mut().take(x1).skip(x0).for_each(|c| *c = 0.0);
            for row in rows {
                row.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut round = 0;
                for (a, b) in row.iter().zip(row.iter().skip(1)) {
                    round += a.1;
                    if round != 0 {
                        let (from, till) = (a.0.max(0.0), b.0.min(self.wide as f32));
                        let first = from as usize;
                        for (x, c) in cover.iter_mut().enumerate().take(till.max(0.0).ceil() as usize).skip(first) {
                            *c += (till.min(x as f32 + 1.0) - from.max(x as f32)).max(0.0) / ROWS as f32;
                        }
                    }
                }
            }
            let start = y.saturating_mul(self.wide);
            let line = self.dots.iter_mut().skip(start).take(self.wide);
            for (x, (dot, c)) in line.zip(&cover).enumerate().take(x1).skip(x0).filter(|(_, (_, c))| **c > 0.0) {
                let Rgb(r, g, b) = colour((self.left + (x as f32 + 0.5) / self.fine, self.top + (y as f32 + 0.5) / self.fine));
                let a = c.min(1.0) * solid;
                over(dot, [f32::from(r) * a, f32::from(g) * a, f32::from(b) * a, a]);
            }
        }
        Some(())
    }

    /// How solid each dot is, blurred as far as `far` points, on a layer that much larger.
    fn blurred(&self, far: f32, room: &mut Room) -> Option<Layer> {
        let pad = (far * self.fine).ceil() as usize + 1;
        let (wide, tall) = (self.wide.checked_add(pad.checked_mul(2)?)?, self.tall.checked_add(pad.checked_mul(2)?)?);
        let count = wide.checked_mul(tall)?;
        spend(room, u32::try_from(count).ok()?)?;
        let mut solid = vec![0.0f32; count];
        for (row, from) in solid.chunks_mut(wide).skip(pad).zip(self.dots.chunks(self.wide.max(1))) {
            row.iter_mut().skip(pad).zip(from).for_each(|(s, d)| *s = d[3]);
        }
        blur(&mut solid, wide, (far * self.fine / 3.0).round() as usize);
        let (left, top) = (self.left - pad as f32 / self.fine, self.top - pad as f32 / self.fine);
        Some(Layer { left, top, wide, tall, fine: self.fine, dots: solid.into_iter().map(|s| [0.0, 0.0, 0.0, s]).collect() })
    }

    /// Its shape in one colour, blurred, and so much more solid.
    fn halo(&self, far: f32, gain: f32, Rgb(r, g, b): Rgb, room: &mut Room) -> Option<Layer> {
        let mut l = self.blurred(far, room)?;
        for dot in &mut l.dots {
            let a = (dot[3] * gain).min(1.0);
            *dot = [f32::from(r) * a, f32::from(g) * a, f32::from(b) * a, a];
        }
        Some(l)
    }

    /// The same, fading over `far` points in from its edges.
    fn soft(&self, far: f32, room: &mut Room) -> Option<Layer> {
        spend(room, u32::try_from(self.dots.len()).ok()?)?;
        // Where there is anything: what is see-through inside stays as it is.
        let mut solid: Vec<f32> = self.dots.iter().map(|d| if d[3] > 0.004 { 1.0 } else { 0.0 }).collect();
        // Nothing is outside: a dot at the side of it is at an edge.
        blur(&mut solid, self.wide, (far * self.fine / 3.0).round() as usize);
        let dots = self.dots.iter().zip(solid).map(|(d, s)| d.map(|v| v * (s * 2.0 - 1.0).clamp(0.0, 1.0))).collect();
        Some(Layer { dots, ..*self })
    }

    /// Upside down under it, fading out by `part` of the way up.
    fn reflection(&self, part: f32, room: &mut Room) -> Option<Layer> {
        let filled = |row: &[[f32; 4]]| row.iter().any(|d| d[3] > 0.02);
        let rows: Vec<&[[f32; 4]]> = self.dots.chunks(self.wide.max(1)).collect();
        let foot = rows.iter().rposition(|r| filled(r)).map_or(0, |n| n.saturating_add(1));
        let keep = ((foot as f32 * part).ceil() as usize).clamp(1, foot.max(1));
        spend(room, u32::try_from(keep.saturating_mul(self.wide)).ok()?)?;
        let mut dots = Vec::with_capacity(keep.saturating_mul(self.wide));
        for (n, row) in rows.iter().take(foot).rev().take(keep).enumerate() {
            let left = 1.0 - n as f32 / keep as f32;
            dots.extend(row.iter().map(|d| d.map(|v| v * left)));
        }
        let tall = dots.len() / self.wide.max(1);
        Some(Layer { top: self.top + foot as f32 / self.fine + 0.5, tall, dots, ..*self })
    }

    fn moved(self, right: f32, down: f32) -> Layer {
        Layer { left: self.left + right, top: self.top + down, ..self }
    }

    fn mark(&self, id: u32, what: &str) -> Option<Mark> {
        let mut rgba = Vec::with_capacity(self.dots.len().saturating_mul(4));
        for [r, g, b, a] in &self.dots {
            let whole = |v: f32| (v / a.max(0.001)).round().clamp(0.0, 255.0) as u8;
            rgba.extend([whole(*r), whole(*g), whole(*b), (a * 255.0).round().clamp(0.0, 255.0) as u8]);
        }
        let mut bytes = Vec::new();
        let (w, h) = (u32::try_from(self.wide).ok()?, u32::try_from(self.tall).ok()?);
        let writer = PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Sub);
        writer.write_image(&rgba, w, h, ExtendedColorType::Rgba8).ok()?;
        // Told from every other of its report by what it is.
        let number = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |n, b| (n ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
        let shot = Shot { id: format!("effect {id} {what} {number:016x}"), bytes: Arc::from(bytes) };
        let (width, height) = (self.wide as f32 / self.fine, self.tall as f32 / self.fine);
        Some(Mark::Picture { x: self.left, y: self.top, width, height, shot })
    }
}

/// One dot over another.
fn over(under: &mut [f32; 4], dot: [f32; 4]) {
    let left = 1.0 - dot[3];
    under.iter_mut().zip(dot).for_each(|(u, d)| *u = *u * left + d);
}

/// A line as shapes that all go round the same way: each part's four sides, and a corner where two meet.
fn stroke(points: &[Point], width: f32) -> Vec<Vec<Point>> {
    let half = (width / 2.0).max(0.1);
    let mut out = Vec::with_capacity(points.len().saturating_mul(2));
    for (a, b) in points.iter().zip(points.iter().skip(1)) {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let long = dx.hypot(dy);
        if long > 0.001 {
            let (nx, ny) = (-dy / long * half, dx / long * half);
            out.push(vec![(a.0 - nx, a.1 - ny), (b.0 - nx, b.1 - ny), (b.0 + nx, b.1 + ny), (a.0 + nx, a.1 + ny)]);
        }
    }
    let joins = points.iter().skip(1).take(points.len().saturating_sub(2));
    out.extend(
        joins.map(|p| {
            (0..8u8).map(|i| (f32::from(i) * std::f32::consts::FRAC_PI_4).sin_cos()).map(|(s, c)| (p.0 + c * half, p.1 + s * half)).collect()
        }),
    );
    out
}

/// Three passes of a mean over `by` dots either side, along the rows and then the columns: all but a
/// true blur.
fn blur(dots: &mut [f32], wide: usize, by: usize) {
    if by == 0 || wide == 0 {
        return;
    }
    let pass = |line: &mut Vec<f32>| {
        for _ in 0..3 {
            let mut sums = Vec::with_capacity(line.len().saturating_add(1));
            sums.push(0.0f64);
            let mut sum = 0.0f64;
            for v in line.iter() {
                sum += f64::from(*v);
                sums.push(sum);
            }
            let last = line.len();
            for (i, v) in line.iter_mut().enumerate() {
                let at = |n: usize| sums.get(n.min(last)).copied().unwrap_or(sum);
                *v = ((at(i.saturating_add(by).saturating_add(1)) - at(i.saturating_sub(by))) / (2 * by + 1) as f64) as f32;
            }
        }
    };
    let mut line = Vec::new();
    for row in dots.chunks_mut(wide) {
        line.clear();
        line.extend_from_slice(row);
        pass(&mut line);
        row.copy_from_slice(&line);
    }
    for x in 0..wide {
        line.clear();
        line.extend(dots.iter().skip(x).step_by(wide));
        pass(&mut line);
        dots.iter_mut().skip(x).step_by(wide).zip(&line).for_each(|(d, v)| *d = *v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgb = Rgb(200, 0, 0);

    fn square() -> Vec<Mark> {
        vec![Mark::Fill { points: vec![(10.0, 10.0), (60.0, 10.0), (60.0, 60.0), (10.0, 60.0)], colour: RED }]
    }

    fn at(l: &Layer, p: Point) -> [f32; 4] {
        let (x, y) = (((p.0 - l.left) * l.fine) as usize, ((p.1 - l.top) * l.fine) as usize);
        l.dots[y * l.wide + x]
    }

    #[test]
    fn a_layer_looks_as_its_marks_do() {
        let mut room = Room::new();
        let mut marks = square();
        marks.push(Mark::Solid(50));
        marks.push(Mark::Line { points: vec![(10.0, 35.0), (60.0, 35.0)], width: 4.0, dashed: false, colour: Rgb(0, 0, 200) });
        let l = Layer::of(&marks, &mut room).unwrap();
        assert_eq!(at(&l, (20.0, 20.0)), [200.0, 0.0, 0.0, 1.0]);
        assert_eq!(at(&l, (30.0, 35.0)), [100.0, 0.0, 100.0, 1.0]);
        assert_eq!(at(&l, (9.2, 20.0))[3], 0.0);
        assert!(room.dots < MOST_ALL);
        let shade = l.halo(10.0, 1.0, INK, &mut room).unwrap();
        let along: Vec<f32> = [35.0, 14.0, 10.0, 6.0, 1.0].map(|x| at(&shade, (x, 35.0))[3]).into();
        assert!(along[0] > 0.99 && (along[2] - 0.5).abs() < 0.08 && along[4] < 0.02 && along.is_sorted_by(|a, b| a >= b), "{along:?}");
        let soft = l.soft(10.0, &mut Room::new()).unwrap();
        let along: Vec<f32> = [10.2, 11.0, 15.0, 21.0, 35.0].map(|x| at(&soft, (x, 30.0))[3]).into();
        // Some 5% a dot at the edge itself, so a quarter a point in.
        assert!(along[0] < 0.12 && along[1] < 0.35 && along[4] > 0.95 && along.is_sorted(), "faded inside its edges: {along:?}");
        let under = l.reflection(0.5, &mut Room::new()).unwrap();
        assert!((under.top - 60.5).abs() < 1.1 && at(&under, (20.0, 62.0))[3] > 0.8 && at(&under, (20.0, 84.0))[3] < 0.1);
    }

    /// A bevel's many small fills take little of the budget; as many that each cross it all run out.
    #[test]
    fn a_fill_pays_for_where_it_is() {
        let fill = |x: f32, size: f32| Mark::Fill { points: vec![(x, 0.0), (x + size, 0.0), (x + size, size), (x, size)], colour: RED };
        let made = |marks: Vec<Mark>| Layer::of(&marks, &mut Room::new());
        let l = made((0..500).map(|n| fill(n as f32, 2.0)).collect()).unwrap();
        assert!(at(&l, (400.5, 1.0))[3] > 0.99 && at(&l, (400.5, 1.9))[3] > 0.99);
        assert!(made((0..500).map(|_| fill(0.0, 500.0)).collect()).is_none());
    }

    /// Nine that each fill a layer, and are made two more of: they run out, and those after cost next to nothing.
    #[test]
    fn every_layer_is_paid_for_and_none_is_given_back() {
        let square = Mark::Fill { points: vec![(0.0, 0.0), (400.0, 0.0), (400.0, 400.0), (0.0, 400.0)], colour: RED };
        let effects = ReportEffects { soft: 1, reflection: 100, ..Default::default() };
        let kind = ObjectKind::Shape(crate::model::ReportShape::default());
        let o = ReportObject { id: 1, x: 0, y: 0, width: 4_000, height: 4_000, title: String::new(), alt: String::new(), clear: 0, effects, kind };
        let mut room = Room::new();
        let made = (0..9).filter(|_| apply(vec![square.clone()], &o, ReportTheme::default(), &mut room, &mut Vec::new()).1).count();
        assert!((1..=3).contains(&made) && room.dots < 700_000, "{made} {}", room.dots);
    }

    #[test]
    fn soft_edges_leave_the_inside_as_see_through_as_it_was() {
        let mut room = Room::new();
        let square = Mark::Fill { points: vec![(0.0, 0.0), (60.0, 0.0), (60.0, 60.0), (0.0, 60.0)], colour: Rgb(200, 0, 0) };
        let soft = Layer::of(&[Mark::Solid(40), square], &mut room).unwrap().soft(3.0, &mut room).unwrap();
        let at = |x: usize, y: usize| soft.dots[y * soft.wide + x][3];
        assert!((at(soft.wide / 2, soft.tall / 2) - 0.4).abs() < 0.01 && at(1, soft.tall / 2) < 0.2);
    }

    #[test]
    fn a_turn_goes_there_and_back() {
        let t = Turned::new((50.0, 40.0), [35, -50, 20], 80.0);
        for p in [(50.0, 40.0), (10.0, 10.0), (90.0, 70.0)] {
            let q = t.back(t.put(p)).unwrap();
            assert!((q.0 - p.0).abs() < 0.01 && (q.1 - p.1).abs() < 0.01, "{p:?} {q:?}");
        }
        let flat = Turned::new((50.0, 40.0), [0, 0, 90], 80.0).put((60.0, 40.0));
        assert!((flat.0 - 50.0).abs() < 0.001 && (flat.1 - 50.0).abs() < 0.001, "a quarter round, clockwise");
        let away = Turned::new((0.0, 0.0), [0, 60, 0], 80.0);
        assert!((away.put((40.0, 0.0)).0 + away.put((-40.0, 0.0)).0).abs() > 1.0, "the far side is smaller");
    }

    #[test]
    fn a_bevel_is_light_at_the_top_and_dark_at_the_foot() {
        let mut marks = square();
        bevel(&mut marks, 5.0, &mut Room::new()).unwrap();
        let fills: Vec<_> =
            marks.iter().filter_map(|m| if let Mark::Fill { points, colour } = m { Some((points.clone(), *colour)) } else { None }).collect();
        assert_eq!(fills.iter().map(|f| f.1).collect::<Vec<_>>(), [RED, WHITE, INK, INK, WHITE]);
        assert_eq!(fills[1].0, [(10.0, 10.0), (60.0, 10.0), (55.0, 15.0), (15.0, 15.0)]);
        assert!(bevel(&mut square(), 5.0, &mut Room { dots: 100, ..Room::new() }).is_none(), "no room");
    }
    #[test]
    fn text_is_copied_once_a_line_for_its_shadow() {
        let text = |x: f32, y: f32, text: &str| Mark::Text { x, y, size: 20.0, bold: false, italic: false, colour: RED, text: text.into() };
        let marks = vec![
            text(1.0, 20.0, "Same"),
            text(0.0, 20.0, "Same"),
            Mark::Clip(Some((0.0, 0.0, 9.0, 9.0))),
            text(0.0, 20.0, "Same"),
            Mark::Clip(None),
            text(0.0, 45.0, "Same"),
        ];
        assert_eq!(letters(&marks).len(), 2);
        let e = ReportEffects { shadow: Some(crate::model::ReportShadow { blur: 0, ..Default::default() }), ..Default::default() };
        let all = around_text(&marks, &e, ReportTheme::default(), &mut Room::new()).unwrap();
        assert_eq!(all.len(), 2 * 2 + 1 + marks.len());
        // With a line under each, in the outline's copies too: one of either for each line of text.
        let under = |y: f32| Mark::Line { points: vec![(0.0, y + 2.0), (40.0, y + 2.0)], width: 1.0, dashed: false, colour: RED };
        let marks: Vec<Mark> = [19.0, 21.0, 20.0, 45.0].into_iter().flat_map(|y| [under(y), text(0.0, y, "Same")]).collect();
        assert_eq!(letters(&marks), [&marks[4], &marks[5], &marks[6], &marks[7]]);
    }
    #[test]
    fn a_picture_is_read_once_and_only_so_many_are() {
        let mut room = Room { source: 10_000, ..Room::new() };
        let png = |side: u32| {
            let mut bytes = Vec::new();
            PngEncoder::new(&mut bytes).write_image(&vec![9; (side * side * 4) as usize], side, side, ExtendedColorType::Rgba8).unwrap();
            Shot { id: side.to_string(), bytes: Arc::from(bytes) }
        };
        assert!(room.pixels(&png(80)).unwrap().is_some() && room.pixels(&png(80)).unwrap().is_some());
        assert_eq!(room.source, 3_600);
        assert!(room.pixels(&png(61)).is_none());
    }
}
