//! The outlines of a report's shapes, each drawn here from its corners.

use crate::model::{CALLOUT_TIP, ReportShape, ShapeKind};

type Point = (f32, f32);

/// Points round part of an ellipse, from one angle to another, in turns clockwise from the top.
fn arc(centre: Point, across: f32, down: f32, from: f32, to: f32, steps: u8) -> impl Iterator<Item = Point> {
    (0..=steps).map(move |i| {
        let angle = (from + (to - from) * f32::from(i) / f32::from(steps.max(1))) * std::f32::consts::TAU;
        (centre.0 + across * angle.sin(), centre.1 - down * angle.cos())
    })
}

/// The corners of a regular shape, the first at the top, stretched to fill the box.
fn regular(corners: u8, turned: f32) -> Vec<Point> {
    let round = (0..corners).map(|i| (f32::from(i) + turned) / f32::from(corners) * std::f32::consts::TAU);
    let all: Vec<Point> = round.map(|a| (a.sin(), -a.cos())).collect();
    let (left, right) = all.iter().fold((f32::MAX, f32::MIN), |(l, r), p| (l.min(p.0), r.max(p.0)));
    let (top, foot) = all.iter().fold((f32::MAX, f32::MIN), |(t, f), p| (t.min(p.1), f.max(p.1)));
    all.iter().map(|p| ((p.0 - left) / (right - left).max(0.01), (p.1 - top) / (foot - top).max(0.01))).collect()
}

/// A line that bends through every point (Catmull and Rom's), in up to eight steps from each to the next.
fn curve(points: &[Point], closed: bool) -> Vec<Point> {
    let n = points.len();
    // A thousand or so in all.
    let steps = u8::try_from(1_000 / n.max(1)).unwrap_or(8).clamp(2, 8);
    let at = |i: usize, by: isize| {
        let i = i as isize + by;
        let i = if closed { i.rem_euclid(n.max(1) as isize) } else { i.clamp(0, n.saturating_sub(1) as isize) };
        points.get(i as usize).copied().unwrap_or_default()
    };
    let spans = if closed { n } else { n.saturating_sub(1) };
    let mut out: Vec<Point> = points.first().copied().into_iter().collect();
    for i in 0..spans {
        let (a, b, c, d) = (at(i, -1), at(i, 0), at(i, 1), at(i, 2));
        for step in 1..=steps {
            let t = f32::from(step) / f32::from(steps);
            let one = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t)
            };
            out.push((one(a.0, b.0, c.0, d.0), one(a.1, b.1, c.1, d.1)));
        }
    }
    if closed {
        out.pop();
    }
    out
}

/// A closed shape's outline, or a freeform's line, in the box `(left, top, right, bottom)`.
pub(crate) fn outline(shape: &ReportShape, (x0, y0, x1, y1): (f32, f32, f32, f32)) -> Vec<Point> {
    let (wide, tall) = (x1 - x0, y1 - y0);
    let small = wide.min(tall);
    let whole = |points: &[Point]| points.to_vec();
    // A tenth and the like of the smaller side, as a part of each.
    let (part_x, part_y) = (small / wide.max(0.01), small / tall.max(0.01));
    let given = || shape.points.iter().map(|(x, y)| (*x as f32 / 1_000.0, *y as f32 / 1_000.0)).collect::<Vec<Point>>();
    let points: Vec<Point> = match shape.shape {
        ShapeKind::Rectangle | ShapeKind::Line | ShapeKind::Arrow => whole(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]),
        ShapeKind::Ellipse => arc((0.5, 0.5), 0.5, 0.5, 0.0, 1.0, 72).take(72).collect(),
        ShapeKind::Rounded => {
            let (rx, ry) = (0.16 * part_x, 0.16 * part_y);
            let corners = [(1.0 - rx, ry, 0.0), (1.0 - rx, 1.0 - ry, 0.25), (rx, 1.0 - ry, 0.5), (rx, ry, 0.75)];
            corners.into_iter().flat_map(|(x, y, from)| arc((x, y), rx, ry, from, from + 0.25, 8)).collect()
        }
        ShapeKind::Triangle => whole(&[(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)]),
        ShapeKind::RightTriangle => whole(&[(0.0, 0.0), (1.0, 1.0), (0.0, 1.0)]),
        ShapeKind::Diamond => whole(&[(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)]),
        ShapeKind::Parallelogram => {
            let lean = 0.3 * part_x;
            whole(&[(lean, 0.0), (1.0, 0.0), (1.0 - lean, 1.0), (0.0, 1.0)])
        }
        ShapeKind::Trapezoid => {
            let lean = 0.3 * part_x;
            whole(&[(lean, 0.0), (1.0 - lean, 0.0), (1.0, 1.0), (0.0, 1.0)])
        }
        ShapeKind::Pentagon => regular(5, 0.0),
        ShapeKind::Hexagon => regular(6, 0.5),
        ShapeKind::Octagon => regular(8, 0.5),
        ShapeKind::Star => {
            let on = |i: u8| {
                let (angle, far) = (f32::from(i) / 10.0 * std::f32::consts::TAU, if i % 2 == 0 { 1.0 } else { 0.42 });
                (0.5 + far * angle.sin() / 1.902, 0.5528 - far * angle.cos() * 0.5528)
            };
            (0..10).map(on).collect()
        }
        ShapeKind::Cross => {
            let (a, b) = (0.33, 0.67);
            whole(&[(a, 0.0), (b, 0.0), (b, a), (1.0, a), (1.0, b), (b, b), (b, 1.0), (a, 1.0), (a, b), (0.0, b), (0.0, a), (a, a)])
        }
        ShapeKind::Chevron => {
            let lean = 0.4 * part_x;
            whole(&[(0.0, 0.0), (1.0 - lean, 0.0), (1.0, 0.5), (1.0 - lean, 1.0), (0.0, 1.0), (lean, 0.5)])
        }
        ShapeKind::BlockArrow => {
            let neck = 1.0 - 0.5 * part_x;
            whole(&[(0.0, 0.25), (neck, 0.25), (neck, 0.0), (1.0, 0.5), (neck, 1.0), (neck, 0.75), (0.0, 0.75)])
        }
        ShapeKind::Callout => {
            let tip = shape.points.first().copied().unwrap_or(CALLOUT_TIP);
            let (x, y) = (tip.0 as f32 / 1_000.0, tip.1 as f32 / 1_000.0);
            // The tail leaves the side it points past most.
            let (over, under, left, right) = (-y, y - 1.0, -x, x - 1.0);
            let most = over.max(under).max(left).max(right);
            let (near_x, near_y) = (x.clamp(0.15, 0.7), y.clamp(0.15, 0.7));
            let (wide, tall) = (near_x + 0.15, near_y + 0.15);
            let mut box_ = vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
            let (after, tail) = match () {
                () if most <= 0.0 => (0, vec![]),
                () if most == under => (3, vec![(wide, 1.0), (x, y), (near_x, 1.0)]),
                () if most == over => (1, vec![(near_x, 0.0), (x, y), (wide, 0.0)]),
                () if most == right => (2, vec![(1.0, near_y), (x, y), (1.0, tall)]),
                () => (4, vec![(0.0, tall), (x, y), (0.0, near_y)]),
            };
            box_.splice(after..after, tail);
            box_
        }
        ShapeKind::Freeform if shape.curved => curve(&given(), shape.closed),
        ShapeKind::Freeform => given(),
    };
    // Turned over in its box; a line has its own way of that.
    let place = |(x, y): Point| {
        let (x, y) = (if shape.back { 1.0 - x } else { x }, if shape.up { 1.0 - y } else { y });
        (x0 + x * wide, y0 + y * tall)
    };
    points.into_iter().map(place).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(shape: ShapeKind, points: Vec<(i32, i32)>) -> ReportShape {
        ReportShape { shape, points, ..ReportShape::default() }
    }

    /// Each fills its box to its edges and goes nowhere else, however flat that is.
    #[test]
    fn every_shape_fills_its_box() {
        for (box_, kind) in
            [(10.0, 20.0, 110.0, 80.0), (0.0, 0.0, 1.0, 900.0), (0.0, 0.0, 900.0, 1.0)].into_iter().flat_map(|b| ShapeKind::ALL.map(|k| (b, k)))
        {
            let points = if kind == ShapeKind::Freeform { vec![(0, 0), (1_000, 500), (300, 1_000)] } else { vec![(500, 500)] };
            let out = outline(&of(kind, points), box_);
            let ends = |of: fn(&Point) -> f32| out.iter().map(of).fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
            let ((left, right), (top, foot)) = (ends(|p| p.0), ends(|p| p.1));
            for (is, want) in [(left, box_.0), (top, box_.1), (right, box_.2), (foot, box_.3)] {
                assert!((is - want).abs() < 0.01 * (box_.2 - box_.0).max(box_.3 - box_.1), "{kind:?} {is} {want}");
            }
        }
    }

    #[test]
    fn a_callout_points_and_a_curve_goes_through_its_points() {
        for tip in [(500, 1_600), (500, -600), (1_700, 400), (-700, 400)] {
            let out = outline(&of(ShapeKind::Callout, vec![tip]), (0.0, 0.0, 1_000.0, 1_000.0));
            assert!(out.len() == 7 && out.contains(&(tip.0 as f32, tip.1 as f32)), "{out:?}");
        }
        let corners = vec![(0, 0), (1_000, 0), (1_000, 1_000), (0, 1_000)];
        for closed in [false, true] {
            let s = ReportShape { curved: true, closed, ..of(ShapeKind::Freeform, corners.clone()) };
            let out = outline(&s, (0.0, 0.0, 1_000.0, 1_000.0));
            assert_eq!(out.len(), if closed { 32 } else { 25 });
            assert!(corners.iter().all(|c| out.iter().any(|p| (p.0 - c.0 as f32).hypot(p.1 - c.1 as f32) < 0.01)));
        }
        assert!(outline(&ReportShape { curved: true, closed: true, ..of(ShapeKind::Freeform, vec![]) }, (0.0, 0.0, 1.0, 1.0)).is_empty());
    }
}
