//! Days typed on a split task. A file has each resource's work by day, and the task's duration
//! without its breaks: the break goes out as time without work in every one's days, and comes in as
//! the task's where the duration tells it from a day one of them has off.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Assignment, FULL_TIME, Moment, Project, Schedule, Shape, Split, Task, TaskId, Units, div_half_even};
use crate::mspdi::{line, rows_named};
use crate::{Outcome, ReportLine};

type Parts = Vec<(i64, i64)>;

/// `parts` in two at `at` minutes, the work of the one it falls in shared by time.
fn cut(parts: &[(i64, i64)], at: i64) -> (Parts, Parts) {
    let (mut before, mut after, mut from) = (Vec::new(), Vec::new(), 0i64);
    for &(l, w) in parts {
        let first = (at - from).clamp(0, l);
        let done = i64::try_from(div_half_even(i128::from(w) * i128::from(first), i128::from(l.max(1)))).unwrap_or(w);
        if first > 0 {
            before.push((first, done));
        }
        if first < l {
            after.push((l - first, w - done));
        }
        from = from.saturating_add(l);
    }
    (before, after)
}

/// `parts` with a break at each of `splits` that comes before their end.
fn put_in(parts: &[(i64, i64)], splits: &[Split]) -> Parts {
    let (mut out, mut rest, mut from) = (Vec::new(), parts.to_vec(), 0);
    for s in splits {
        let (before, after) = cut(&rest, s.after - from);
        if after.is_empty() {
            break;
        }
        out.extend(before);
        out.push((s.gap, 0));
        (rest, from) = (after, s.after);
    }
    out.extend(rest);
    out
}

/// `parts` without the breaks of `splits`; `None` where there is work in one.
fn take_out(parts: &[(i64, i64)], splits: &[Split]) -> Option<Parts> {
    let mut parts = parts.to_vec();
    for s in splits {
        let (mut before, after) = cut(&parts, s.after);
        let (gap, mut after) = cut(&after, s.gap);
        if after.is_empty() {
            // It is done before the break.
            return gap.is_empty().then_some(before);
        }
        if gap.iter().any(|p| p.1 != 0) {
            return None;
        }
        // One stretch again, when the break fell within it.
        if let (Some(a), Some(b)) = (before.last_mut(), after.first().copied()) {
            let whole = (a.0.saturating_add(b.0), a.1.saturating_add(b.1));
            if cut(&[whole], a.0).0.first() == Some(a) {
                *a = whole;
                after.remove(0);
            }
        }
        before.extend(after);
        parts = before;
    }
    Some(parts)
}

/// The task's breaks as one who starts `lead` minutes after it has them, counted from their own
/// start; `None` where one is before that.
fn from_own(splits: &[Split], lead: i64) -> Option<Vec<Split>> {
    splits.iter().map(|s| (s.after > lead).then(|| Split::new(s.after - lead, s.gap))).collect()
}

/// The breaks every one of a task's `crew` has, each with when it starts after the task, when they
/// are all that makes the longest of them longer than the task's `duration`: with the time before
/// any of them starts, or, as Microsoft Project counts it, without.
fn shared(crew: &[(i64, &Shape)], duration: i64) -> Option<Vec<Split>> {
    let longest = crew.iter().map(|(lead, s)| lead.saturating_add(s.minutes())).max()?;
    let lead = crew.iter().map(|x| x.0).min()?;
    // Every one's time off, one after the other; after their last work too.
    let mut off: Option<Parts> = None;
    for (lead, s) in crew {
        let mut at = *lead;
        let mut own: Parts = if at > 0 { vec![(0, at)] } else { Vec::new() };
        for &(l, w) in s.parts() {
            if w == 0 {
                match own.last_mut().filter(|o| o.1 == at) {
                    Some(last) => last.1 = at.saturating_add(l),
                    None => own.push((at, at.saturating_add(l))),
                }
            }
            at = at.saturating_add(l);
        }
        own.push((at, longest));
        off = Some(match off {
            None => own,
            Some(all) => both(&all, &own),
        });
    }
    let mut gone = 0i64;
    let splits: Vec<Split> = off?
        .into_iter()
        .map(|(a, b)| (a.max(lead), b))
        .filter(|(a, b)| a < b)
        .map(|(a, b)| {
            let s = Split::new(a - gone, b - a);
            gone = gone.saturating_add(b - a);
            s
        })
        .collect();
    let whole = longest.checked_sub(gone).filter(|_| gone > 0)?;
    (whole == duration || whole - lead == duration).then_some(splits)
}

/// Where two lists of stretches in order, each `(from, to)`, overlap.
fn both(a: &[(i64, i64)], b: &[(i64, i64)]) -> Parts {
    let (mut a, mut b, mut out) = (a.iter().peekable(), b.iter().peekable(), Vec::new());
    while let (Some(x), Some(y)) = (a.peek(), b.peek()) {
        let (from, to) = (x.0.max(y.0), x.1.min(y.1));
        if from < to {
            out.push((from, to));
        }
        if x.1 < y.1 {
            a.next()
        } else {
            b.next()
        };
    }
    out
}

fn works(a: &Assignment) -> bool {
    matches!(a.units, Units::Work(u) if u > 0) && a.work > 0
}

/// The breaks of a task whose work was imported by day, and each typed one's days without them:
/// the breaks it has, else those its resources share. `None` when their days don't have them.
fn told(t: &Task, crew: &[&Assignment], duration: i64) -> Option<(Vec<Split>, Vec<Shape>)> {
    let shapes: Vec<(i64, &Shape)> = crew.iter().filter_map(|a| Some((a.offset(), a.shape.as_ref()?))).collect();
    let splits = if t.splits.is_empty() {
        // One who works through shows the task has none.
        shared(&shapes, duration).filter(|_| crew.iter().all(|a| a.shape.is_some() || !works(a)))?
    } else {
        t.splits.clone()
    };
    let out = crew.iter().filter_map(|a| Some((a, a.shape.as_ref()?))).map(|(a, s)| {
        let Units::Work(u) = a.units else { return None };
        Shape::new(take_out(s.parts(), &from_own(&splits, a.offset())?)?, u)
    });
    Some((splits.clone(), out.collect::<Option<_>>()?))
}

/// Takes the breaks of the tasks out of the days typed on them, `durations` being the tasks' in the
/// file and `begun` those with work done, whose own days off stay theirs. How many assignments' days don't have their task's break, and are spread evenly instead.
pub(crate) fn settle(p: &mut Project, durations: &[i64], begun: &BTreeSet<TaskId>) -> usize {
    // Each task's assignments, by where they are: once through, for a plan with many.
    let mut crews: BTreeMap<TaskId, Vec<usize>> = BTreeMap::new();
    p.assignments.iter().enumerate().for_each(|(i, a)| crews.entry(a.task).or_default().push(i));
    let mut evened = 0;
    for (t, duration) in p.tasks.iter_mut().zip(durations) {
        let Some(at) = crews.get(&t.id) else { continue };
        let crew: Vec<&Assignment> = at.iter().filter_map(|i| p.assignments.get(*i)).collect();
        if crew.iter().all(|a| a.shape.is_none()) {
            continue;
        }
        let found = if t.splits.is_empty() && begun.contains(&t.id) { None } else { told(t, &crew, *duration) };
        let whole = t.splits.is_empty();
        let mut shapes = found.map(|(splits, shapes)| {
            t.splits = splits;
            shapes.into_iter()
        });
        for i in at {
            let Some(a) = p.assignments.get_mut(*i).filter(|a| a.shape.is_some()) else { continue };
            if let Some(s) = shapes.as_mut().and_then(Iterator::next) {
                a.duration = s.minutes();
                a.shape = Some(s);
                // One who works evenly but for the break wasn't typed.
                let even = matches!(a.units, Units::Work(u) if (a.regular_work() * i64::from(FULL_TIME) - a.duration * i64::from(u)).abs() <= i64::from(FULL_TIME.max(u)));
                if even && a.shape.as_ref().is_some_and(|s| crate::mspdi_check::one_rate(s.parts()).len() == 1) {
                    a.shape = None;
                }
            } else if !whole {
                a.even_out();
                evened += 1;
            }
        }
    }
    evened
}

/// Makes the contours of tasks under way typed days, with the report's line: Microsoft Project takes
/// the work done for evenly spread, and spreads what is left by the contour again.
/// lean: not with overtime beside a break or a late start: the breaks would have to be parted.
pub(crate) fn begun_contours(p: &mut Cow<'_, Project>, s: Option<&Schedule>) -> Option<ReportLine> {
    let shaped = |a: &Assignment| {
        let Units::Work(units) = a.units else { return None };
        let t = p.task(a.task).ok().filter(|t| !a.contour.is_flat() && t.actual_start.is_some())?;
        if a.overtime > 0 && (a.offset() > 0 || !t.splits.is_empty()) {
            return None;
        }
        // Its breaks are put in with everyone's.
        crate::mspdi_check::spread_out(&Task { splits: Vec::new(), ..t.clone() }, a, units)
    };
    let made: Vec<(usize, Shape)> = p.assignments.iter().enumerate().filter_map(|(i, a)| Some((i, shaped(a)?))).collect();
    let tasks: BTreeSet<TaskId> = made.iter().filter_map(|(i, _)| p.assignments.get(*i)).map(|a| a.task).collect();
    for (i, shape) in made {
        if let Some(a) = p.to_mut().assignments.get_mut(i) {
            (a.contour, a.shape) = (Default::default(), Some(shape));
        }
    }
    // The work done is what it was, where the days round to another minute.
    if let Some((s, now)) = s.filter(|_| !tasks.is_empty()).zip(crate::model::schedule(p).ok()) {
        let done = |s: &Schedule, a: &Assignment| s.assignment_amounts.get(&(a.task, a.resource)).map(|x| x.actual_work);
        for a in p.to_mut().assignments.iter_mut().filter(|a| tasks.contains(&a.task) && done(s, a) != done(&now, a)) {
            a.actual_work = done(s, a);
        }
    }
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| tasks.contains(&t.id)).map(|(i, _)| i).collect();
    let why = "written as each day's work now that it has begun: Microsoft Project would spread it over the days again";
    (!rows.is_empty()).then(|| line(Outcome::Converted, "Work contour", &rows_named(&p.tasks, &rows), why))
}

/// Makes a day typed as none on the only resource of a task a break of the task, with the report's
/// line: in a `.mpp` they are the same. With `split`, only of a task with a break already, which
/// the file couldn't tell from it. Not once work has begun: its share done, and what was spent by
/// it, would change with the duration.
pub(crate) fn days_off(p: &mut Cow<'_, Project>, split: bool) -> Option<ReportLine> {
    let mut crews: BTreeMap<TaskId, Vec<&Assignment>> = BTreeMap::new();
    p.assignments.iter().filter(|a| works(a)).for_each(|a| crews.entry(a.task).or_default().push(a));
    // A lag that is a share of its duration would change with it.
    let lags: BTreeSet<TaskId> = p.tasks.iter().flat_map(|t| &t.preds).filter(|l| l.lag_unit.is_percent()).map(|l| l.pred).collect();
    let alone = |t: &Task| {
        let [a] = crews.get(&t.id)?.as_slice() else { return None };
        let mut a = (*a).clone();
        a.settle_shape();
        let s = a.shape.as_ref().filter(|_| a.overtime == 0 && a.duration.saturating_add(a.offset()) == t.duration)?;
        let off: i64 = s.parts().iter().filter(|p| p.1 == 0).map(|p| p.0).sum();
        let left = t.duration.checked_sub(off).filter(|_| off > 0)?;
        let Units::Work(u) = a.units else { return None };
        let whole = Shape::new(put_in(s.parts(), &from_own(&t.splits, a.offset())?), u)?;
        let splits = shared(&[(a.offset(), &whole)], left)?;
        let shape = Shape::new(take_out(whole.parts(), &from_own(&splits, a.offset())?)?, u)?;
        a.duration = shape.minutes();
        a.shape = Some(shape);
        Some((splits, a))
    };
    let found: Vec<_> = (0..)
        .zip(&p.tasks)
        .filter(|(_, t)| !(split && t.splits.is_empty()) && t.actual_start.is_none() && !lags.contains(&t.id))
        .filter_map(|(row, t)| Some((row, alone(t)?)))
        .collect();
    let rows: Vec<usize> = found
        .into_iter()
        .filter_map(|(row, (splits, made))| {
            let p = p.to_mut();
            let t = p.tasks.get_mut(row)?;
            let length = made.duration.saturating_add(made.offset());
            let was = std::mem::replace(&mut t.duration, length);
            t.splits = splits;
            // One with no work to do is there as long as the task is.
            p.assignments.iter_mut().filter(|a| a.task == made.task && !works(a) && a.duration == was).for_each(|a| a.duration = length);
            let a = p.assignments.iter_mut().find(|a| (a.task, a.resource) == (made.task, made.resource))?;
            *a = made;
            Some(row)
        })
        .collect();
    let why = "typed on a task's only resource, a break of the task in the file, as Microsoft Project has it: the same days, with a duration that doesn't count it";
    (!rows.is_empty()).then(|| line(Outcome::Converted, "Days without work", &rows_named(&p.tasks, &rows), why))
}

/// The plan with the breaks of split tasks in the days typed on them, and the tasks it can't be
/// done for: their days are left as they are.
/// Those whose work has begun only where the file can have them (`begun`).
/// lean: not with overtime, nor in a `.mpp` once work has begun; that needs the breaks
/// parted at where the work done ends.
pub(crate) fn within<'a>(mut p: Cow<'a, Project>, s: Option<&Schedule>, begun: bool) -> (Cow<'a, Project>, BTreeSet<TaskId>) {
    let typed: BTreeSet<TaskId> = p.assignments.iter().filter(|a| a.shape.is_some()).map(|a| a.task).collect();
    let made: Vec<(TaskId, Option<Vec<Assignment>>)> = p
        .tasks
        .iter()
        .filter(|t| !t.splits.is_empty() && typed.contains(&t.id))
        .map(|t| (t.id, s.filter(|_| begun || t.actual_start.is_none()).and_then(|s| with_breaks(&p, s, t))))
        .collect();
    let mut left = BTreeSet::new();
    let mut of: BTreeMap<TaskId, std::vec::IntoIter<Assignment>> = BTreeMap::new();
    for (id, crew) in made {
        match crew {
            Some(crew) => {
                of.insert(id, crew.into_iter());
            }
            None => {
                left.insert(id);
            }
        }
    }
    if !of.is_empty() {
        for a in &mut p.to_mut().assignments {
            if let Some(d) = of.get_mut(&a.task).and_then(Iterator::next) {
                *a = d;
            }
        }
    }
    (p, left)
}

/// Whether the task's breaks are as long, and come after as much time, on the hours of this resource
/// as they are on those they are counted in: its periods tell the file's reader of them.
fn on_their_hours(p: &Project, t: &Task, a: &Assignment, segments: Option<&Vec<(Moment, Moment)>>) -> bool {
    let (Some(parts), Ok(r)) = (segments, p.resource(a.resource)) else { return true };
    let mut worked = 0i64;
    parts.iter().zip(parts.iter().skip(1)).zip(&t.splits).all(|((this, next), s)| {
        worked = worked.saturating_add(p.minutes_for(t, r, this.0, this.1));
        (worked, p.minutes_for(t, r, this.1, next.0)) == (s.after, s.gap)
    })
}

/// A task's assignments with its breaks in the days typed, if that has the same work in the same
/// hours and tells the breaks again.
fn with_breaks(p: &Project, s: &Schedule, t: &Task) -> Option<Vec<Assignment>> {
    // None of one [`days_off`] made: its days are as they were. None of one done on dates typed,
    // either, and those can't be told from here.
    let segments = s.segments.get(&t.id);
    if segments.is_none() && t.actual_start.is_some() {
        return None;
    }
    let mut crew: Vec<Assignment> = p.assignments_of(t.id).cloned().collect();
    let mut before = Vec::new();
    for a in crew.iter_mut().filter(|a| matches!(a.units, Units::Work(_))) {
        if a.overtime != 0 {
            return None;
        }
        let (Some(_), Units::Work(u)) = (&a.shape, a.units) else {
            if (works(a) && (a.duration != t.duration || a.offset() != 0)) || !on_their_hours(p, t, a, segments) {
                return None;
            }
            continue;
        };
        a.settle_shape();
        let own = a.shape.take()?;
        a.shape = Some(Shape::new(put_in(own.parts(), &from_own(&t.splits, a.offset())?), u)?);
        a.duration = a.shape.as_ref()?.minutes();
        let periods = p.shape_periods(s, a)?;
        if !periods.iter().all(|(from, to, _)| segments.is_none_or(|s| s.iter().any(|(a, b)| a <= from && to <= b))) {
            return None;
        }
        before.push(own);
    }
    let mut blank = t.clone();
    if crew.iter().all(|a| a.shape.is_some() || !works(a)) {
        blank.splits.clear();
    }
    let (splits, shapes) = told(&blank, &crew.iter().collect::<Vec<_>>(), t.duration)?;
    let same = |a: &Split, b: &Split| (a.after, a.gap) == (b.after, b.gap);
    let alike = |a: &Shape, b: &Shape| crate::mspdi_check::one_rate(a.parts()) == crate::mspdi_check::one_rate(b.parts());
    let again = splits.len() == t.splits.len() && splits.iter().zip(&t.splits).all(|(a, b)| same(a, b));
    (again && shapes.iter().zip(&before).all(|(a, b)| alike(a, b))).then_some(crew)
}
