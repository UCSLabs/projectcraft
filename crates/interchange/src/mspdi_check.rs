//! The Microsoft Project XML export check: measured, not listed. The exported file is imported
//! again ([`crate::mspdi`]) and the project it gives is compared with the one exported, field by
//! field. A difference that a rule below explains is that rule's line; any other is a "Changed
//! on export" line naming the field and the tasks, never hidden: each one is a new rule or a bug.
//!
//! The rules, each a worked example in the tests:
//! - names lose spaces at their ends (the importer trims every name): Converted;
//! - a project without a name imports as "Imported project": Converted;
//! - an assignment's duration is worked out again from its work and units, and can be a minute
//!   off when its work was rounded to the minute: Converted;
//! - a material used at a rate (2 tons/day) is written as the quantity used over the task, as
//!   the schema has no field for a rate: Converted;
//! - a resource weekday with the project's own times reads back as following the project: same
//!   time, so no line;
//! - a Milestone mark that says what the duration does already reads back as unset (no line);
//!   a summary's mark is left out (MSPDI's flag on a summary isn't a mark): Dropped;
//! - the task sheet's columns and how units show ride on the tasks in ProjectCraft's own field:
//!   a plan without tasks drops them when not the defaults: Dropped;
//! - the date a baseline was saved is kept only while some task holds that baseline: Converted;
//! - the next free IDs are counters, not plan data: no line.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::model::{
    AssignmentWork, CalendarException, Columns, CustomField, Date, DaySource, FieldSetup, FieldTable, FieldValues, Moment, Options, Outline, Project,
    Recurrence, Resource, ResourceType, Rules, Task, Units, assignment_work,
};
use crate::mpp::Spread;
use crate::mspdi::{named_list, plural, rows_named};
use crate::{Format, Outcome, ReportLine};

/// The lines of what a Microsoft Project XML `text` of `p` loses or changes, measured by
/// importing it again.
pub(crate) fn check(p: &Project, text: &str) -> Vec<ReportLine> {
    let mut p = std::borrow::Cow::Borrowed(p);
    let mut lines = Vec::new();
    // The file has the breaks, not who made them.
    let made = p.tasks.iter().filter(|t| t.splits.iter().any(|s| s.leveling != 0)).count();
    if made > 0 {
        lines.push(line(
            Outcome::Converted,
            "Splits made by leveling",
            &plural(made, "task"),
            "written as any other split: Clear Leveling won't take them away",
        ));
        p.to_mut().tasks.iter_mut().flat_map(|t| &mut t.splits).for_each(|s| s.leveling = 0);
    }
    own_cost_days(&mut p, &mut lines, false);
    // The published format has no timephased budget.
    let by_day: Vec<String> = p.resources.iter().filter(|r| !r.details.budget_days.is_empty()).map(|r| r.name.clone()).collect();
    if !by_day.is_empty() {
        let place = named_list(by_day.iter().take(crate::mspdi::NAMED_IN_LINE).cloned().collect(), by_day.len(), "more resource");
        lines.push(line(Outcome::Dropped, "Budgets by day", &place, "only the whole budget is written, which is spread evenly over the project"));
        p.to_mut().resources.iter_mut().for_each(|r| r.details.budget_days.clear());
    }
    budget_baselines(&mut p, &mut lines);
    lines.extend(check_as(Format::Mspdi, &p, text.as_bytes()));
    lines.extend(outside_dates(&p));
    lines
}

/// Whether an `.mpp` has this assignment's work as it is spread: a contour, breaks, days typed or
/// none of them. Days typed have their task's breaks in them ([`crate::breaks`]).
fn spread_kept(p: &Project, a: &crate::model::Assignment) -> bool {
    // Overtime is beside it, of days that weren't typed.
    let whole = (a.overtime == 0 || a.shape.is_none()) && a.work > 0 && a.duration > 0;
    let on = |t: &Task| match t.actual_start {
        None => a.shape.as_ref().is_none_or(varies),
        // lean: not one who starts late, till Project's own file of one is seen.
        Some(_) if a.shape.is_some() && a.offset() > 0 => false,
        Some(_) if a.shape.is_some() => {
            let mut settled = a.clone();
            settled.settle_shape();
            settled.shape.is_some_and(|s| crate::mpp::varies(s.parts()))
        }
        // One done before its task is has no work left to spread.
        Some(_) => {
            a.actual_work.is_none_or(|w| w == crate::model::work_gone(a, t))
                && done_of(t) > 0
                && (t.is_complete() || done_of(t).saturating_sub(a.offset()) < a.duration)
        }
    };
    // Each is counted from its own start: a break before that isn't in its work.
    let on = |t: &Task| on(t) && (a.offset() == 0 || t.splits.iter().all(|s| s.after > a.offset()));
    whole && matches!(a.units, Units::Work(u) if u > 0) && p.task(a.task).is_ok_and(on)
}

/// Whether an `.mpp` has this assignment's overtime and delay: of even work on a task without breaks.
fn extra_kept(p: &Project, a: &crate::model::Assignment) -> bool {
    let plain = a.is_even() && a.work > 0 && a.duration > 0;
    plain && matches!(a.units, Units::Work(u) if u > 0) && p.task(a.task).is_ok_and(|t| t.splits.is_empty())
}

/// When each work assignment finishes, and starts if it is delayed.
pub(crate) fn own_dates(p: &Project, s: Option<&crate::model::Schedule>) -> crate::mpp::OwnDates {
    let Some(s) = s else { return Default::default() };
    let own = |a: &crate::model::Assignment| {
        let (start, finish) = p.assignment_span(s, a).ok()?;
        let late = a.offset() > 0 && (extra_kept(p, a) || spread_kept(p, a));
        Some(((a.task.0, a.resource.0), (late.then_some(start), finish)))
    };
    p.assignments.iter().filter(|a| matches!(a.units, Units::Work(_))).filter_map(own).collect()
}

/// Whether days typed aren't all alike: those are an even stretch to an `.mpp`.
fn varies(s: &crate::model::Shape) -> bool {
    let Some(&(length, work)) = s.parts().first() else { return false };
    s.parts().iter().any(|&(l, w)| i128::from(w) * i128::from(length) != i128::from(work) * i128::from(l))
}

/// The working minutes done of a task.
fn done_of(t: &Task) -> i64 {
    if t.is_complete() { t.duration } else { t.actual_duration.min(t.duration) }
}

/// Whether an `.mpp` has a task's breaks: they are kept with the work of the resources on it.
fn splits_kept(p: &Project, t: &Task) -> bool {
    let mut crew = p.assignments_of(t.id).filter(|a| matches!(a.units, Units::Work(_))).peekable();
    crew.peek().is_some() && crew.all(|a| spread_kept(p, a))
}

/// What an `.mpp` needs told of the assignments whose work isn't an even stretch, in tenths of a
/// minute.
pub(crate) fn uneven(p: &Project, s: Option<&crate::model::Schedule>) -> crate::mpp::Uneven {
    let tasks: std::collections::HashMap<_, _> = p.tasks.iter().map(|t| (t.id, t)).collect();
    let mut out = crate::mpp::Uneven::new();
    for a in p.assignments.iter().filter(|a| spread_kept(p, a)) {
        let Some(t) = tasks.get(&a.task) else { continue };
        if a.is_even() && t.splits.is_empty() {
            continue;
        }
        let under_way = t.actual_start.is_some() && (a.shape.is_some() || done_of(t) > a.offset());
        if under_way && a.shape.is_none() && s.and_then(|s| s.tasks.get(&a.task)).is_none_or(|d| d.complete_through.is_none()) {
            continue;
        }
        let mut settled = a.clone();
        settled.settle_shape();
        let spread = match (&settled.shape, a.units) {
            (Some(shape), Units::Work(units)) => {
                // At what share of its units each stretch is worked.
                let full = f64::from(crate::model::FULL_TIME) * 100.0 / f64::from(units.max(1));
                let part = |(length, work): &(i64, i64)| (length.saturating_mul(10), *work as f64 / (*length).max(1) as f64 * full);
                let worked = s.and_then(|s| s.assignment_amounts.get(&(a.task, a.resource))).map_or(0, |x| x.actual_work);
                let (done, left) = parted(shape.parts(), if under_way { worked } else { 0 });
                let of = |parts: Vec<(i64, i64)>| parts.iter().map(part).collect();
                Spread { contour: crate::mpp::TYPED, under_way: worked > 0, done: of(done), left: of(left) }
            }
            _ if a.shape.is_some() => continue,
            _ => contoured(t, a, under_way),
        };
        out.insert((a.task.0, a.resource.0), spread);
    }
    out
}

/// The stretches of an assignment's typed days, with those next to each other at one rate as one: an
/// `.mpp` has none apart where the work done ends.
fn joined(a: &crate::model::Assignment) -> Option<Vec<(i64, i64)>> {
    a.shape.as_ref().map(|s| one_rate(s.parts()))
}

pub(crate) fn one_rate(parts: &[(i64, i64)]) -> Vec<(i64, i64)> {
    let mut out: Vec<(i64, i64)> = Vec::new();
    for &(length, work) in parts {
        match out.last_mut().filter(|l| crate::mpp::alike(**l, (l.0.saturating_add(length), l.1.saturating_add(work)))) {
            Some(last) => *last = (last.0.saturating_add(length), last.1.saturating_add(work)),
            None => out.push((length, work)),
        }
    }
    out
}

/// The minutes of a stretch of `length` in which `done` of its `work` is: some of them, and not all
/// while there is work left, when it has two.
pub(crate) fn done_part(length: i64, done: i64, work: i64) -> i64 {
    let share = crate::model::div_half_even(i128::from(length) * i128::from(done), i128::from(work.max(1)));
    i64::try_from(share).unwrap_or(length).clamp(1, length.saturating_sub(1).max(1))
}

/// Stretches of work, those in which the first `done` minutes of it are and those after.
pub(crate) fn parted(parts: &[(i64, i64)], done: i64) -> (Vec<(i64, i64)>, Vec<(i64, i64)>) {
    let (mut before, mut after, mut to_go) = (Vec::new(), Vec::new(), done.max(0));
    for &(length, work) in parts {
        if to_go == 0 {
            after.push((length, work));
        } else if to_go >= work {
            before.push((length, work));
            to_go -= work;
        } else {
            let share = done_part(length, to_go, work);
            before.push((share, to_go));
            // One worked within a minute has its rest in the next.
            after.push(((length - share).max(1), work - to_go));
            to_go = 0;
        }
    }
    (before, after)
}

/// The work of an assignment stretch by stretch, none in its task's breaks. `None` for typed days.
pub(crate) fn spread_out(t: &Task, a: &crate::model::Assignment, units: u32) -> Option<crate::model::Shape> {
    let pieces = Some(a).filter(|a| a.shape.is_none()).map(|a| contoured(t, a, false).left)?;
    // In tenths of a minute until here: each ends at a whole one, and what is lost goes to the next.
    let whole = pieces.iter().map(|(length, share)| i128::from(*length) * (*share as i128)).sum::<i128>().max(1);
    let (mut parts, mut at, mut worked, mut end, mut given) = (Vec::new(), 0i64, 0i128, 0i64, 0i64);
    for (length, share) in pieces {
        at = at.checked_add(length)?;
        worked += i128::from(length) * (share as i128);
        let (to, upto) = (at / 10, i64::try_from(i128::from(a.work) * worked / whole).ok()?);
        if to > end {
            parts.push((to - end, upto - given));
            (end, given) = (to, upto);
        }
    }
    crate::model::Shape::new(parts, units)
}

/// The stretches of a contoured or split assignment, those done and those left.
fn contoured(t: &Task, a: &crate::model::Assignment, under_way: bool) -> Spread {
    // From its own start.
    let own = t.splits.iter().map(|s| (s.after - a.offset(), s.gap));
    let mut breaks = own.filter(|&(after, gap)| after > 0 && after < a.duration && gap > 0).peekable();
    // Each tenth of it, one of the same share as the last with it, and broken by each split.
    let mut pieces: Vec<(i64, i64)> = Vec::new();
    let mut add = |length: i64, share: i64| match pieces.last_mut().filter(|x| x.1 == share) {
        Some(last) => last.0 += length,
        None if length > 0 => pieces.push((length, share)),
        None => {}
    };
    let mut done = 0;
    for (i, share) in (1..).zip(a.contour.shares()) {
        let end = a.duration.saturating_mul(i);
        while let Some((after, gap)) = breaks.next_if(|(after, _)| after * 10 <= end) {
            add(after * 10 - done, share);
            add(gap.saturating_mul(10), 0);
            done = after * 10;
        }
        add(end - done, share);
        done = end;
    }
    let mut out = Spread { contour: a.contour.code(), under_way, ..Spread::default() };
    let mut done = if under_way { done_of(t).saturating_sub(a.offset()).max(0).saturating_mul(10) } else { 0 };
    for (length, share) in pieces {
        let gone = if share > 0 { done.min(length) } else { 0 };
        if gone > 0 {
            out.done.push((gone, share as f64));
            done -= gone;
        }
        if share == 0 && done > 0 {
            out.done.push((length, 0.0));
        } else if length > gone && !(share == 0 && under_way && out.left.is_empty()) {
            // The break it stops for now is between when it stopped and resumes.
            out.left.push((length - gone, share as f64));
        }
    }
    out
}

/// The tasks of `p` that are other plans', by their Unique IDs there; those that have no place in an
/// `.mpp` are left out.
pub(crate) fn another_plans(p: &Project) -> crate::mpp::Linked {
    let mut out = crate::mpp::Linked::default();
    let path_of = |x: &crate::model::External| match x.plan.rsplit_once('.') {
        Some((stem, kind)) if !kind.contains(['/', '\\']) && !kind.eq_ignore_ascii_case("mpp") => format!("{stem}.mpp"),
        Some(_) => x.plan.clone(),
        None => format!("{}.mpp", x.plan),
    };
    for t in p.tasks.iter().filter(|t| !t.is_inserted()) {
        let Some(x) = &t.details.external else { continue };
        let path = path_of(x);
        let Some(theirs) = x.task.map(|id| id.0).filter(|id| (1..crate::mpp::THEIRS).contains(id)) else { continue };
        let known = out.plans.iter().position(|plan| *plan == path);
        if known.is_none() && out.plans.len() >= crate::mpp::MAX_PLANS {
            continue;
        }
        let Ok(plan) = u32::try_from(known.unwrap_or(out.plans.len())) else { continue };
        if known.is_none() {
            out.plans.push(path);
        }
        out.tasks.insert(t.id.0, (plan, theirs));
        out.before.extend(t.preds.iter().map(|l| l.pred.0));
    }
    // A plan inserted here whose tasks aren't: each has a place of its own, after those linked to.
    for (t, x) in p.tasks.iter().filter(|t| t.is_inserted_project() && t.manual.is_some()).filter_map(|t| Some((t, t.details.external.as_ref()?))) {
        let Some(plan) = u32::try_from(out.plans.len()).ok().filter(|_| out.plans.len() < crate::mpp::MAX_PLANS) else { break };
        out.plans.push(path_of(x));
        out.inserted.insert(t.id.0, plan);
    }
    out
}

/// Where what is done of each task under way stops and the rest starts.
pub(crate) fn stops(p: &Project, s: Option<&crate::model::Schedule>) -> crate::mpp::Stops {
    let Some(s) = s else { return Default::default() };
    let stop = |t: &Task| {
        let stop = s.tasks.get(&t.id)?.complete_through?;
        // At a break: from the end of the stretch before it to the next, on the calendar its breaks
        // are counted in.
        let at_break = t.splits.iter().position(|s| s.after == t.actual_duration);
        let parts = at_break.and_then(|k| s.segments.get(&t.id)?.get(k..k + 2));
        Some((t.id.0, if let Some([(_, stop), (resume, _)]) = parts { (*stop, *resume) } else { (stop, stop) }))
    };
    p.tasks.iter().filter_map(stop).collect()
}

/// Nor a budget as a baseline saved it.
fn budget_baselines(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>) {
    let saved: Vec<String> = p.resources.iter().filter(|r| !r.details.budget_baselines.is_empty()).map(|r| r.name.clone()).collect();
    if saved.is_empty() {
        return;
    }
    let place = crate::mspdi::named_list(saved.iter().take(crate::mspdi::NAMED_IN_LINE).cloned().collect(), saved.len(), "more resource");
    lines.push(line(Outcome::Dropped, "Baseline budgets", &place, "not written: only the budget as it is now can be"));
    p.to_mut().resources.iter_mut().for_each(|r| r.details.budget_baselines.clear());
}

/// The budgets baselines saved, in an `.mpp`'s units: thousandths of a minute, and hundredths.
pub(crate) fn saved_budgets(p: &Project) -> crate::mpp::SavedBudgets {
    let of = |r: &crate::model::Resource, (slot, b): (&u8, &crate::model::BudgetBaseline)| {
        let amount = |n: i64| match r.kind {
            ResourceType::Work => n as f64 * 1_000.0,
            // An hour for one.
            ResourceType::Material => n as f64 * 600.0,
            ResourceType::Cost => crate::mspdi_export::cost(n, p.currency.digits).parse().unwrap_or(0.0),
        };
        let all = (amount(b.amount), b.days.iter().map(|(d, n)| (*d, amount(*n))).collect());
        let (work, cost) = if r.kind == ResourceType::Cost { (Default::default(), all) } else { (all, Default::default()) };
        crate::mpp::SavedBudget { slot: *slot, work, cost }
    };
    let saved = p.resources.iter().filter(|r| r.details.budget && !r.details.budget_baselines.is_empty());
    saved.map(|r| (r.id.0, r.details.budget_baselines.iter().map(|b| of(r, b)).collect())).collect()
}

/// The tasks whose own cost an `.mpp` has by day, and that: those with no resource and no fixed cost.
pub(crate) fn own_costs(p: &Project) -> crate::mpp::OwnCosts {
    let crewed: std::collections::HashSet<_> = p.assignments.iter().map(|a| a.task).collect();
    let outline = crate::model::Outline::of(p);
    let has = |row: usize, t: &crate::model::Task| {
        let sum = t.details.actual_fixed_days.values().fold(0i64, |a, c| a.saturating_add(*c));
        let plain = t.fixed_cost == 0 && t.details.external.is_none() && !crewed.contains(&t.id) && !outline.is_summary(row);
        plain && !t.details.actual_fixed_days.is_empty() && t.details.actual_fixed_cost == Some(sum)
    };
    let cost = |n: i64| crate::mspdi_export::cost(n, p.currency.digits).parse().unwrap_or(0.0);
    let kept = p.tasks.iter().enumerate().filter(|(row, t)| has(*row, t));
    kept.map(|(_, t)| (t.id.0, t.details.actual_fixed_days.iter().map(|(d, c)| (*d, cost(*c))).collect())).collect()
}

/// The published format isn't known to hold what a task cost by day apart from its resources, nor
/// `.mpp` that of every task: the total goes.
fn own_cost_days(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>, mpp: bool) {
    let kept = if mpp { own_costs(p) } else { Default::default() };
    let lost = |t: &crate::model::Task| !t.details.actual_fixed_days.is_empty() && !kept.contains_key(&t.id.0);
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| lost(t)).map(|(i, _)| i).collect();
    if rows.is_empty() {
        return;
    }
    let why = "what a task cost by day apart from its resources is written as a total, which is spread evenly";
    lines.push(line(Outcome::Dropped, "Task costs by day", &rows_named(&p.tasks, &rows), why));
    let all = p.to_mut();
    all.tasks.iter_mut().filter(|t| !kept.contains_key(&t.id.0)).for_each(|t| t.details.actual_fixed_days.clear());
    if all.options.actual_costs.by_hand {
        return;
    }
    // A total the same as is worked out isn't typed, once it is all there is.
    let mut plain = all.clone();
    for i in &rows {
        if let Some(t) = plain.tasks.get_mut(*i) {
            t.details.actual_fixed_cost = None;
        }
    }
    let Ok(s) = crate::model::schedule(&plain) else { return };
    for i in &rows {
        if let Some(t) = all.tasks.get_mut(*i) {
            t.details.actual_fixed_cost = t.details.actual_fixed_cost.filter(|c| s.own_actual_costs.get(&t.id) != Some(c));
        }
    }
}

/// The formulas an `.mpp` can have, and the tests and marks of its fields' values.
/// lean: Microsoft Project knows no Days Per Month in a formula, though this does.
fn field_settings(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>) {
    use crate::model::{CustomField, FieldSetup, FieldTable};
    let all = |p: &Project| -> Vec<(FieldTable, CustomField, FieldSetup)> {
        [FieldTable::Task, FieldTable::Resource].iter().flat_map(|t| p.fields(*t).iter().map(|(f, s)| (*t, *f, s.clone()))).collect()
    };
    let (mut formulas, mut tests, mut marks) = (false, false, false);
    for (table, field, mut s) in all(p) {
        let before = s.clone();
        if !s.formula.is_empty() && !crate::formula::numbered(p, table, &s.formula) {
            formulas = true;
            (s.formula, s.formula_on_summaries) = (String::new(), false);
        }
        let count = s.all_indicators().count();
        s.indicators.retain(|i| crate::mpp::test_value(p, field, i).is_some());
        s.summary_indicators.iter_mut().for_each(|l| l.retain(|i| crate::mpp::test_value(p, field, i).is_some()));
        tests |= s.all_indicators().count() < count;
        // The same as the other tasks' is kept as theirs.
        s.summary_indicators.take_if(|l| *l == s.indicators);
        for i in s.indicators.iter_mut().chain(s.summary_indicators.iter_mut().flatten()) {
            if let Some((_, value)) = crate::mpp::test_value(p, field, i) {
                i.value = value;
            }
            let (n, same) = crate::mpp::mark_number(i);
            if !same {
                marks = true;
                i.colour = crate::mpp::mark_of(n).1;
            }
        }
        if s != before {
            let p = p.to_mut();
            let fields = if table == FieldTable::Task { &mut p.task_fields } else { &mut p.resource_fields };
            if s == FieldSetup::default() { drop(fields.remove(&field)) } else { drop(fields.insert(field, s)) }
        }
    }
    for (some, outcome, feature, why) in [
        (
            formulas,
            Outcome::Converted,
            "Formulas",
            "one that reads Days Per Month is left out, and the values it gives now are kept; Microsoft Project XML keeps the formula",
        ),
        (
            tests,
            Outcome::Dropped,
            "Graphical indicators",
            "tests of outline codes, for no value, or for a part of what a field but a text shows aren't written",
        ),
        (marks, Outcome::Converted, "Graphical indicators", "a mark Microsoft Project doesn't have in its colour is written in another"),
    ] {
        if some {
            lines.push(line(outcome, feature, "Project", why));
        }
    }
}

/// `p` as an `.mpp` can hold its calendars, with a line about what that changes: the format has
/// no exception every few days, so each such day is written by itself.
/// lean: where the file keeps the unit a custom duration shows in isn't known.
fn custom_fields(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>) {
    use crate::model::{DurationUnit, FieldValue, FieldValues};
    let odd = |v: &FieldValue| matches!(v, FieldValue::Duration(_, u) if *u != DurationUnit::Days);
    let any = |on: &dyn Fn(&FieldValues) -> bool| p.tasks.iter().any(|t| on(&t.details.custom)) || p.resources.iter().any(|r| on(&r.details.custom));
    let units = any(&|c| c.values().any(odd));
    if units {
        lines.push(line(Outcome::Converted, "Custom durations", "Project", "the same time, shown in days"));
    }
    code_lists(p, lines);
    if p.assignments.iter().any(|a| !a.custom.is_empty()) || p.task_fields.values().any(|s| s.roll_down) {
        let why = "where the file has them isn't known; Microsoft Project XML keeps them";
        lines.push(line(Outcome::Dropped, "Assignment custom fields", "Project", why));
        let p = p.to_mut();
        p.assignments.iter_mut().for_each(|a| a.custom.clear());
        p.task_fields.values_mut().for_each(|s| s.roll_down = false);
    }
    if p.resources.iter().any(|r| !r.details.logon.is_empty()) {
        let why = "logon accounts aren't written to it yet; Microsoft Project XML keeps them";
        lines.push(line(Outcome::Dropped, "Logon Account", "Project", why));
        p.to_mut().resources.iter_mut().for_each(|r| r.details.logon.clear());
    }
    if units {
        let p = p.to_mut();
        let all = p.tasks.iter_mut().map(|t| &mut t.details.custom).chain(p.resources.iter_mut().map(|r| &mut r.details.custom));
        for v in all.flat_map(|c| c.values_mut()) {
            if let FieldValue::Duration(_, u) = v {
                *u = DurationUnit::Days;
            }
        }
    }
}

/// Outline codes go into an `.mpp` with the values listed for them.
/// lean: a separator of more than one character has no room there.
fn code_lists(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>) {
    use crate::model::{FieldKind, FieldSetup, FieldTable, MaskLevel};
    let one = |m: &MaskLevel| m.separator.encode_utf16().count() == 1;
    let mut long = Vec::new();
    for (table, fields) in [(FieldTable::Task, &p.task_fields), (FieldTable::Resource, &p.resource_fields)] {
        let codes = fields.iter().filter(|(f, s)| f.kind() == FieldKind::OutlineCode && !s.lookup.mask.iter().all(one));
        long.extend(codes.map(|(f, _)| (table, *f)));
    }
    if long.is_empty() {
        return;
    }
    lines.push(line(
        Outcome::Dropped,
        "Outline codes",
        "Project",
        "not written where levels are parted by more than one character; Microsoft Project XML keeps them",
    ));
    let all = p.to_mut();
    all.tasks.iter_mut().for_each(|t| t.details.custom.retain(|f, _| !long.contains(&(FieldTable::Task, *f))));
    all.resources.iter_mut().for_each(|r| r.details.custom.retain(|f, _| !long.contains(&(FieldTable::Resource, *f))));
    for (table, fields) in [(FieldTable::Task, &mut all.task_fields), (FieldTable::Resource, &mut all.resource_fields)] {
        for (f, FieldSetup { lookup, .. }) in fields.iter_mut() {
            if long.contains(&(table, *f)) {
                *lookup = Default::default();
            }
        }
        fields.retain(|_, s| *s != Default::default());
    }
}

pub(crate) fn for_mpp<'a>(p: &'a Project, schedule: Option<&crate::model::Schedule>) -> (std::borrow::Cow<'a, Project>, Vec<ReportLine>) {
    let skips = |e: &CalendarException| matches!(e.recurrence, Recurrence::Daily { every } if every > 1);
    let bases = || std::iter::once(&p.calendar).chain(p.calendars.iter().map(|c| &c.calendar)).map(|c| c.rules());
    let all = bases().chain(p.resources.iter().map(|r| r.calendar.rules()));
    let names: Vec<String> = { all }.flat_map(|r| r.exceptions()).filter(|e| skips(e)).map(|e| e.name.clone()).collect();
    let mut lines = Vec::new();
    let mut p = std::borrow::Cow::Borrowed(p);
    // First, while every option its values can depend on is as the owner has it.
    let worked = |p: &Project| p.task_fields.values().chain(p.resource_fields.values()).any(|s| s.rollup.is_some() || !s.formula.is_empty());
    if worked(&p) {
        let schedule = crate::model::schedule(&p).ok();
        let mut rolled = p.shown_fields(schedule.as_ref()).rows;
        let mut worked = p.shown_resource_fields(schedule.as_ref()).rows;
        let all = p.to_mut();
        for (row, r) in all.resources.iter_mut().enumerate() {
            if let Some(mut values) = worked.remove(&row) {
                values.retain(|f, v| v.check(*f).is_ok());
                r.details.custom = values;
            }
        }
        for (row, t) in all.tasks.iter_mut().enumerate() {
            if let Some(mut values) = rolled.remove(&row) {
                values.retain(|f, v| v.check(*f).is_ok());
                t.details.custom = values;
            }
        }
    }
    lines.extend(crate::breaks::days_off(&mut p, false));
    field_settings(&mut p, &mut lines);
    let (mut p, unbroken) = crate::breaks::within(p, schedule, false);
    unused_fields(&mut p, &mut lines);
    midnights(&mut p, &mut lines);
    let by_day: Vec<String> = p.resources.iter().filter(|r| !r.details.budget_days.is_empty()).map(|r| r.name.clone()).collect();
    if !by_day.is_empty() {
        let place = crate::mspdi::named_list(by_day.iter().take(crate::mspdi::NAMED_IN_LINE).cloned().collect(), by_day.len(), "more resource");
        lines.push(line(Outcome::Dropped, "Budgets by day", &place, "only the whole budget is written, which is spread evenly over the project"));
        p.to_mut().resources.iter_mut().for_each(|r| r.details.budget_days.clear());
    }
    custom_fields(&mut p, &mut lines);
    let crate::mpp::Linked { tasks: linked, inserted, .. } = another_plans(&p);
    let bare = p.tasks.iter().enumerate().filter(|(_, t)| t.is_inserted_project() && t.manual.is_some() && !inserted.contains_key(&t.id.0));
    let bare: Vec<usize> = bare.map(|(i, _)| i).collect();
    if !bare.is_empty() {
        let why = "written as an ordinary task at the same dates, past the 100 plans a file has room for; Microsoft Project XML keeps it";
        lines.push(line(Outcome::Dropped, "Inserted projects", &rows_named(&p.tasks, &bare), why));
        let all = &mut p.to_mut().tasks;
        bare.iter().for_each(|i| all.get_mut(*i).into_iter().for_each(|t| t.details.external = None));
    }
    let others = p.tasks.iter().enumerate().filter(|(_, t)| t.is_external() && !t.is_inserted() && !linked.contains_key(&t.id.0));
    let others: Vec<usize> = others.map(|(i, _)| i).collect();
    if !others.is_empty() {
        let why = "written as this plan's own, at the same dates, where their Unique IDs there aren't known, or of more than 100 plans; Microsoft Project XML keeps them";
        lines.push(line(Outcome::Dropped, "Links to other plans", &rows_named(&p.tasks, &others), why));
        let all = &mut p.to_mut().tasks;
        others.iter().for_each(|i| all.get_mut(*i).into_iter().for_each(|t| t.details.external = None));
    }
    // lean: the file has room for one character after each level.
    if p.wbs.mask.iter().any(|m| m.separator.encode_utf16().count() != 1) {
        lines.push(line(
            Outcome::Dropped,
            "WBS code definition",
            "Project",
            "not written where levels are parted by more than one character, but the codes are; Microsoft Project XML keeps it",
        ));
        let codes = p.wbs_codes();
        let all = p.to_mut();
        all.wbs = Default::default();
        for (t, code) in all.tasks.iter_mut().zip(codes) {
            t.details.wbs = code;
        }
        all.settle_wbs();
    }
    let rows: Vec<usize> = p.wbs_parts().iter().enumerate().filter(|(_, part)| part.is_none()).map(|(i, _)| i).collect();
    if !rows.is_empty() && !(p.wbs.prefix.is_empty() && p.wbs.mask.is_empty()) {
        let why = "typed codes that don't begin with their summary task's code, or the prefix: Microsoft Project shows none, but ProjectCraft reads them back";
        lines.push(line(Outcome::Converted, "WBS codes", &rows_named(&p.tasks, &rows), why));
    }
    let rows: Vec<usize> = p
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.splits.is_empty() && (unbroken.contains(&t.id) || !splits_kept(&p, t)))
        .map(|(i, _)| i)
        .collect();
    if !rows.is_empty() {
        lines.push(line(
            Outcome::Dropped,
            "Split tasks",
            &rows_named(&p.tasks, &rows),
            "with no resource, broken before a delayed resource starts, or with work typed by day that has begun or stops elsewhere too: written without their breaks, so they finish sooner; Microsoft Project XML keeps them",
        ));
        let all = &mut p.to_mut().tasks;
        rows.iter().for_each(|i| all.get_mut(*i).into_iter().for_each(|t| t.splits.clear()));
    }
    let rows_of = |p: &Project, on: &dyn Fn(&crate::model::Assignment) -> bool| -> Vec<usize> {
        let ids: std::collections::BTreeSet<crate::model::TaskId> = p.assignments.iter().filter(|a| on(a)).map(|a| a.task).collect();
        p.tasks.iter().enumerate().filter(|(_, t)| ids.contains(&t.id)).map(|(i, _)| i).collect()
    };
    let plain = extra_kept;
    let extra = rows_of(&p, &|a| a.overtime > 0 && !plain(&p, a) && !spread_kept(&p, a));
    if !extra.is_empty() {
        lines.push(line(
            Outcome::Dropped,
            "Overtime work",
            &rows_named(&p.tasks, &extra),
            "on work typed by day: written as regular work over the same dates, so it costs the standard rate; Microsoft Project XML keeps it",
        ));
    }
    own_cost_days(&mut p, &mut lines, true);
    // One of a contour whose work has begun, too.
    let kept: std::collections::BTreeSet<_> =
        p.assignments.iter().filter(|a| spread_kept(&p, a) || plain(&p, a)).map(|a| (a.task, a.resource)).collect();
    let bent = |a: &crate::model::Assignment| (!a.is_even() || a.offset() > 0) && !kept.contains(&(a.task, a.resource));
    let spread = |a: &crate::model::Assignment| bent(a) || (a.overtime > 0 && !kept.contains(&(a.task, a.resource)));
    let shaped = rows_of(&p, &bent);
    if !shaped.is_empty() || !extra.is_empty() {
        if !shaped.is_empty() {
            lines.push(line(
                Outcome::Converted,
                "Work contours and assignment delays",
                &rows_named(&p.tasks, &shaped),
                "spread evenly from the task's start at their average units, with the same work and dates; Microsoft Project XML keeps them",
            ));
        }
        let outline = crate::model::Outline::of(&p);
        let whole: std::collections::BTreeMap<crate::model::TaskId, (i64, bool)> =
            p.tasks.iter().enumerate().map(|(i, t)| (t.id, (t.duration, outline.is_summary(i)))).collect();
        // What each has done stays, though it isn't what the even spread would have done by then.
        let bent: std::collections::BTreeSet<_> = p.assignments.iter().filter(|a| spread(a)).map(|a| a.task).collect();
        let done = |a: &crate::model::Assignment| Some(schedule?.assignment_amounts.get(&(a.task, a.resource))?.actual_work);
        let going = |id| p.task(id).is_ok_and(|t| t.actual_start.is_some() && !t.is_complete());
        let bent: std::collections::BTreeSet<_> = bent.into_iter().filter(|id| going(*id)).collect();
        for a in p.to_mut().assignments.iter_mut().filter(|a| bent.contains(&a.task) && matches!(a.units, Units::Work(_))) {
            a.actual_work = done(a);
        }
        for a in p.to_mut().assignments.iter_mut().filter(|a| spread(a)) {
            let (length, summary) = whole.get(&a.task).copied().unwrap_or((a.span(), false));
            let span = if summary || a.work == 0 { length } else { a.span() };
            let average = a.average();
            if let crate::model::Units::Work(u) = &mut a.units
                && *u > 0
                && span > 0
            {
                let even = if a.overtime > 0 || a.shape.is_some() {
                    crate::model::div_half_even(i128::from(a.work) * i128::from(crate::model::FULL_TIME), i128::from(span))
                } else {
                    let peak = i128::from(*u) * i128::from(average) * i128::from(a.duration);
                    crate::model::div_half_even(peak, i128::from(span) * 100)
                };
                *u = u32::try_from(even).unwrap_or(*u).clamp(1, crate::model::MAX_UNITS);
            }
            a.duration = span;
            (a.contour, a.shape) = (Default::default(), None);
            (a.delay, a.leveling_delay, a.overtime) = (0, 0, 0);
        }
        if !bent.is_empty()
            && let Ok(now) = crate::model::schedule(&p)
        {
            p.to_mut().settle_actual_work(&now);
        }
        // What was spent is written as it was: where an even spread would cost something else, as
        // at rates that change, it is read as typed.
        if let (Some(was), false) = (schedule, p.options.actual_costs.by_hand)
            && let Ok(now) = crate::model::schedule(&p)
        {
            let done: std::collections::BTreeSet<crate::model::TaskId> = p.tasks.iter().filter(|t| t.is_complete()).map(|t| t.id).collect();
            for a in p.to_mut().assignments.iter_mut().filter(|a| done.contains(&a.task) && a.actual_cost.is_none()) {
                let spent = |s: &crate::model::Schedule| s.assignment_amounts.get(&(a.task, a.resource)).map(|x| x.actual_cost);
                let before = spent(was);
                if before != spent(&now) {
                    a.spend(before, true);
                }
            }
        }
    }
    // With what is left out above, one scheduled from its finish would start on another day.
    if p.finish.is_some() {
        let mut again = p.clone().into_owned();
        if again.settle_start().is_err() || again.start != p.start {
            p.to_mut().finish = None;
            let why = "written as scheduled from its start, with the same dates; Microsoft Project XML keeps it";
            lines.push(line(Outcome::Converted, "Scheduled from the finish date", "Project", why));
        }
    }
    if names.is_empty() {
        return (p, lines);
    }
    let count = names.len();
    let mut p = p.into_owned();
    // Each day such a rule decides, set by hand; then the rule goes.
    let split = |rules: &Rules, dates: Vec<Date>| {
        let kept: Vec<CalendarException> = rules.exceptions().iter().filter(|e| !skips(e)).cloned().collect();
        let decided = |d: &Date| match rules.source(*d) {
            Some(DaySource::Exception(i)) => rules.exceptions().get(i).is_some_and(skips),
            _ => false,
        };
        (kept, dates.into_iter().filter(decided).collect::<Vec<_>>())
    };
    for c in std::iter::once(&mut p.calendar).chain(p.calendars.iter_mut().map(|c| &mut c.calendar)) {
        let (kept, days) = split(c.rules(), c.exceptions.keys().copied().collect());
        for d in days {
            let _ = c.set_exception(d, c.times_on(d).to_vec());
        }
        let weeks = c.rules().work_weeks().to_vec();
        let _ = c.set_rules(kept, weeks, None);
    }
    for r in &mut p.resources {
        let c = &mut r.calendar;
        let (kept, days) = split(c.rules(), c.exceptions.keys().copied().collect());
        for d in days {
            let _ = c.set_day(d, c.exceptions.get(&d).cloned().unwrap_or_default());
        }
        let weeks = c.rules().work_weeks().to_vec();
        let _ = c.set_rules(kept, weeks, None);
    }
    lines.push(line(
        Outcome::Converted,
        "Calendar exceptions",
        &named_list(names, count, "more exception"),
        "a Microsoft Project file has no exception every few days; written as single days, without the name",
    ));
    (std::borrow::Cow::Owned(p), lines)
}

/// Clears what a resource keeps, unshown, from when it was of another type: an `.mpp` holds only
/// the fields of its type.
fn unused_fields(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>) {
    let clean = |r: &Resource| {
        let new = Resource::new(r.id, r.name.clone(), r.kind);
        let mut c = r.clone();
        if r.kind != ResourceType::Work {
            (c.max_units, c.overtime_rate) = (new.max_units, new.overtime_rate);
        }
        if r.kind == ResourceType::Cost {
            (c.standard_rate, c.cost_per_use) = (new.standard_rate, new.cost_per_use);
        }
        c
    };
    let changed: Vec<usize> = p.resources.iter().enumerate().filter(|(_, r)| clean(r) != **r).map(|(i, _)| i).collect();
    if changed.is_empty() {
        return;
    }
    let names = changed.iter().filter_map(|&i| p.resources.get(i)).map(|r| r.name.clone()).collect();
    lines.push(line(
        Outcome::Dropped,
        "Fields of another resource type",
        &named_list(names, changed.len(), "more resource"),
        "a material or cost resource's Max Units and rates, kept from when it had another type; the file has only the fields of its type",
    ));
    let p = p.to_mut();
    for i in changed {
        if let Some(r) = p.resources.get_mut(i) {
            *r = clean(r);
        }
    }
}

/// Moves actual and baseline dates at the end of a day to the start of the next, the same moment, as
/// an `.mpp` has them.
fn midnights(p: &mut std::borrow::Cow<'_, Project>, lines: &mut Vec<ReportLine>) {
    let ends = |m: &Moment| m.minute >= crate::model::MINUTES_IN_DAY;
    let any = |t: &Task| t.actual_start.iter().chain(&t.actual_finish).any(ends) || t.baselines.iter().any(|b| ends(&b.start) || ends(&b.finish));
    let late = |a: &&crate::model::Assignment| a.baselines.iter().any(|b| ends(&b.start) || ends(&b.finish));
    let on: std::collections::BTreeSet<_> = p.assignments.iter().filter(late).map(|a| a.task).collect();
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| any(t) || on.contains(&t.id)).map(|(i, _)| i).collect();
    if rows.is_empty() {
        return;
    }
    lines.push(line(
        Outcome::Converted,
        "Dates at midnight",
        &rows_named(&p.tasks, &rows),
        "an actual or baseline date at the end of a day is written as the start of the next day, the same moment",
    ));
    let next = |m: &mut Moment| {
        if ends(m)
            && let Some(date) = m.date.add_days(1)
        {
            *m = Moment { date, minute: 0 };
        }
    };
    let all = p.to_mut();
    for t in &mut all.tasks {
        t.actual_start.iter_mut().chain(&mut t.actual_finish).for_each(next);
        for b in &mut t.baselines {
            next(&mut b.start);
            next(&mut b.finish);
        }
    }
    for b in all.assignments.iter_mut().flat_map(|a| &mut a.baselines) {
        next(&mut b.start);
        next(&mut b.finish);
    }
}

/// [`check`] of a Microsoft Project file, with the warning every one carries for now.
pub(crate) fn check_mpp(p: &Project, file: &[u8]) -> Vec<ReportLine> {
    let mut lines = vec![line(
        Outcome::Converted,
        "Microsoft Project file",
        "Project",
        "experimental: check its dates and costs in Microsoft Project, and keep a Microsoft Project XML copy too",
    )];
    // The project's own row is one Project needs and ProjectCraft works out.
    let known = ["Project summary task"];
    lines.extend(check_as(Format::Mpp, p, file).into_iter().filter(|l| !known.contains(&l.feature.as_str())));
    lines
}

/// A line naming the tasks with a date Microsoft Project can't hold.
fn outside_dates(p: &Project) -> Option<ReportLine> {
    let (first, last) = crate::model::rule_dates();
    let out = |d: Date| d < first || d > last;
    let s = crate::model::schedule(p).ok();
    let task = |t: &Task| {
        let dates = s.as_ref().and_then(|s| s.tasks.get(&t.id));
        dates.is_some_and(|d| out(d.start) || out(d.finish)) || t.deadline.is_some_and(out) || t.constraint.date().is_some_and(out)
    };
    let rows: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| task(t)).map(|(i, _)| i).collect();
    let place = if rows.is_empty() { "Project".to_owned() } else { rows_named(&p.tasks, &rows) };
    let why = format!("written as they are, but Microsoft Project holds dates from {first} to {last} only");
    (out(p.start) || !rows.is_empty()).then(|| line(Outcome::Dropped, "Dates Project can't hold", &place, &why))
}

fn check_as(format: Format, p: &Project, file: &[u8]) -> Vec<ReportLine> {
    let back = match crate::import(format, file) {
        Ok(i) => i,
        Err(e) => return vec![line(Outcome::ChangedOnExport, "The whole file", "Project", &format!("the file doesn't import again: {e}"))],
    };
    // Our own file imports without a line; any it has says what it couldn't read back.
    let mut lines = back.report.lines;
    let mut b = back.project;
    rules(p, &mut b, &mut lines);
    compare(p, &b, &mut lines);
    lines
}

/// What the report calls a percentage lag finer than the file holds.
pub(crate) const ROUNDED_LAGS: &str = "Percentage lags";

/// Brings `b` (the import) in line with `p` wherever a rule explains the difference, with the
/// rule's line.
fn rules(p: &Project, b: &mut Project, lines: &mut Vec<ReportLine>) {
    let trimmed: Vec<usize> = (0..p.tasks.len())
        .filter(|&r| match (p.tasks.get(r), b.tasks.get(r)) {
            (Some(t), Some(u)) => t.name != u.name && t.name.trim() == u.name,
            _ => false,
        })
        .collect();
    for &r in &trimmed {
        if let (Some(t), Some(u)) = (p.tasks.get(r), b.tasks.get_mut(r)) {
            u.name.clone_from(&t.name);
        }
    }
    if !trimmed.is_empty() {
        lines.push(line(Outcome::Converted, "Task names", &rows_named(&p.tasks, &trimmed), "spaces at the ends of a name are left out"));
    }
    let mut rounded = Vec::new();
    for (row, (u, t)) in b.tasks.iter_mut().zip(&p.tasks).enumerate() {
        // The time a day alone has, said or not.
        if crate::mspdi_export::constraint(p, u.constraint) == crate::mspdi_export::constraint(p, t.constraint) {
            u.constraint = t.constraint;
        }
        for (x, l) in u.preds.iter_mut().zip(&t.preds).filter(|(x, l)| l.lag_unit.is_percent() && x.lag_unit == l.lag_unit && x.lag != l.lag) {
            if (x.lag - l.lag).abs() <= 5 {
                x.lag = l.lag;
                rounded.push(row);
            }
        }
    }
    if !rounded.is_empty() {
        rounded.dedup();
        lines.push(line(
            Outcome::ChangedOnExport,
            ROUNDED_LAGS,
            &rows_named(&p.tasks, &rounded),
            "rounded to a whole percent: the file holds no finer one",
        ));
    }
    if p.name != b.name && (p.name.trim() == b.name || (p.name.trim().is_empty() && b.name == "Imported project")) {
        lines.push(line(Outcome::Converted, "Project name", "Project", &format!("written as {:?}", b.name)));
        b.name.clone_from(&p.name);
    }
    // Worked back from the finish, a delay in calendar time can need another start than the working
    // time it was: over a weekend, say.
    if p.finish.is_some() && p.start != b.start && p.tasks.iter().any(|t| t.leveling_elapsed) {
        let why =
            format!("worked back from the finish as {}: leveling delays are written as calendar time, as Microsoft Project counts them", b.start);
        lines.push(line(Outcome::Converted, "Project start", "Project", &why));
        b.start = p.start;
    }
    let mut evened = Vec::new();
    for (a, l) in b.assignments.iter_mut().zip(&p.assignments).filter(|(_, l)| l.shape.is_some()) {
        let mut kept = l.clone();
        kept.settle_shape();
        let split = p.task(l.task).is_ok_and(|t| !t.splits.is_empty());
        if (split && a.shape.is_none()) || kept.shape.is_none() {
            // Even in the file, so perhaps shorter, and the task with it.
            (a.shape, a.duration) = (l.shape.clone(), l.duration);
            if let Some(row) = p.tasks.iter().position(|t| t.id == l.task) {
                if let (Some(u), Some(t)) = (b.tasks.get_mut(row), p.tasks.get(row)) {
                    (u.duration, u.splits) = (t.duration, t.splits.clone());
                }
                evened.push(row);
            }
        } else if a.shape == kept.shape || joined(a) == joined(&kept) {
            a.shape.clone_from(&l.shape);
        }
    }
    if !evened.is_empty() {
        evened.dedup();
        let why = "spread evenly over the time it takes at its units, as the task is split too, or the work too little to shape; its amount is kept";
        lines.push(line(Outcome::Converted, "Work typed by day", &rows_named(&p.tasks, &evened), why));
    }
    // Work done of an assignment's own is every assignment's of the task in the file.
    if (!evened.is_empty() || p.assignments.iter().any(|a| a.actual_work.is_some()))
        && let Ok(s) = crate::model::schedule(p)
    {
        let mut kept = p.clone();
        kept.settle_actual_work(&s);
        for ((a, k), l) in b.assignments.iter_mut().zip(&kept.assignments).zip(&p.assignments) {
            // Or it is what is done here, said in so many words.
            let done = s.assignment_amounts.get(&(l.task, l.resource)).map(|x| x.actual_work);
            if a.actual_work == k.actual_work || (a.actual_work.is_some() && a.actual_work == done) {
                a.actual_work = l.actual_work;
            }
        }
    }
    let mut minute = 0;
    for (a, l) in b.assignments.iter_mut().zip(&p.assignments) {
        // A minute, or the time a minute of its work takes at its units: work is whole minutes.
        let most = if let Units::Work(u @ 1..) = l.units { u64::from(crate::model::FULL_TIME / u).max(1) } else { 1 };
        if a.units == l.units && a.work == l.work && a.duration != l.duration && a.duration.abs_diff(l.duration) <= most {
            a.duration = l.duration;
            minute += 1;
        }
    }
    if minute > 0 {
        lines.push(line(
            Outcome::Converted,
            "Assignment durations",
            &crate::mspdi::plural(minute, "assignment"),
            "worked out again from work and units, within a minute of work of what the project held",
        ));
    }
    let mut rated = Vec::new();
    for (a, l) in b.assignments.iter_mut().zip(&p.assignments) {
        // The file holds the quantity used over the task: converted only when it is that whole
        // quantity, not one the import clipped.
        let over_task = p.task(l.task).ok().map(|t| assignment_work(l, t.duration, &p.options));
        if matches!(l.units, Units::Rate { .. })
            && matches!(a.units, Units::Fixed(q) if over_task == Some(AssignmentWork::Quantity(q)))
            && a.work == l.work
        {
            a.units = l.units;
            rated.extend(p.tasks.iter().position(|t| t.id == l.task));
        }
    }
    if !rated.is_empty() {
        rated.sort_unstable();
        rated.dedup();
        lines.push(line(Outcome::Converted, "Material rates", &rows_named(&p.tasks, &rated), "written as the quantity used over the task"));
    }
    for (r, l) in b.resources.iter_mut().zip(&p.resources) {
        for (i, (day, want)) in r.calendar.week.iter_mut().zip(&l.calendar.week).enumerate() {
            if day.is_none() && want.as_deref() == Some(p.base_of(l).weekday_times(i)) {
                day.clone_from(want);
            }
        }
    }
    let outline = Outline::of(p);
    // A code that is the one the task's place gives it reads back as none: the same code.
    // A summary is inactive when its subtasks are: its own mark isn't read.
    for (row, ((u, t), number)) in b.tasks.iter_mut().zip(&p.tasks).zip(p.wbs_of_places()).enumerate() {
        if outline.is_summary(row) {
            u.inactive = t.inactive;
            // What a roll-up hides isn't written.
            let hidden = |f: &crate::model::CustomField| p.rollup(*f).is_some();
            u.details.custom.extend(t.details.custom.iter().filter(|(f, _)| hidden(f)).map(|(f, v)| (*f, v.clone())));
        }
        if u.details.wbs.is_empty() && t.details.wbs == number {
            u.details.wbs = number;
        }
    }
    let on: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| t.details.on_timeline).map(|(row, _)| row).collect();
    if !on.is_empty() {
        lines.push(line(Outcome::Dropped, "Timeline", &rows_named(&p.tasks, &on), "which tasks the Timeline shows isn't in the file"));
        b.tasks.iter_mut().zip(&p.tasks).for_each(|(u, t)| u.details.on_timeline = t.details.on_timeline);
    }
    let coloured: Vec<usize> = p
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| {
            t.details.text_colour.is_some() || t.details.bar_colour.is_some() || t.details.text_font.is_some() || t.details.highlight.is_some()
        })
        .map(|(row, _)| row)
        .collect();
    if !coloured.is_empty() {
        lines.push(line(Outcome::Dropped, "Task colours", &rows_named(&p.tasks, &coloured), "a task's own colours and font aren't in the file"));
        for (u, t) in b.tasks.iter_mut().zip(&p.tasks) {
            (u.details.text_colour, u.details.bar_colour) = (t.details.text_colour, t.details.bar_colour);
            (u.details.text_font, u.details.highlight) = (t.details.text_font, t.details.highlight);
        }
    }
    let inserted: Vec<usize> =
        p.tasks.iter().enumerate().filter(|(_, t)| t.is_inserted_project() && t.manual.is_none()).map(|(row, _)| row).collect();
    if !inserted.is_empty() {
        let why = "its tasks and resources are in the file as this plan's own";
        lines.push(line(Outcome::Converted, "Inserted projects", &rows_named(&p.tasks, &inserted), why));
        for (u, t) in b.tasks.iter_mut().zip(&p.tasks).filter(|(_, t)| t.is_inserted()) {
            u.details.external.clone_from(&t.details.external);
        }
        for (u, r) in b.resources.iter_mut().zip(&p.resources) {
            u.details.from.clone_from(&r.details.from);
        }
        for (u, c) in b.calendars.iter_mut().zip(&p.calendars) {
            u.from.clone_from(&c.from);
        }
    }
    let others: Vec<usize> = p.tasks.iter().enumerate().filter(|(_, t)| t.is_external() && !t.is_inserted()).map(|(row, _)| row).collect();
    if !others.is_empty() {
        let (mut by_name, mut renamed) = (false, false);
        for (u, t) in b.tasks.iter_mut().zip(&p.tasks) {
            if let (Some(u), Some(t)) = (u.details.external.as_mut(), &t.details.external) {
                by_name |= u.task.is_none();
                renamed |= u.plan != t.plan && crate::model::same_plan(&u.plan, &t.plan);
                if crate::model::same_plan(&u.plan, &t.plan) {
                    u.plan.clone_from(&t.plan);
                }
                u.task = u.task.or(t.task);
            }
        }
        for (on, why) in [
            (by_name, "updated by name after this, not by Unique ID"),
            (renamed, "linked to that plan as a .mpp file: export it as one too, to the same folder"),
        ] {
            if on {
                lines.push(line(Outcome::Converted, "Tasks of other plans", &rows_named(&p.tasks, &others), why));
            }
        }
    }
    if b.options.periods.week_start != p.options.periods.week_start {
        lines.push(line(
            Outcome::Converted,
            "Week start",
            "Project",
            "the file has one first day of the week, and a calendar's exception every few weeks needs another",
        ));
        b.options.periods.week_start = p.options.periods.week_start;
    }
    // A formula with its fields called otherwise is the same one, and works its values out again.
    for (table, all, own) in
        [(FieldTable::Task, &mut b.task_fields, &p.task_fields), (FieldTable::Resource, &mut b.resource_fields, &p.resource_fields)]
    {
        for (f, s) in own.iter().filter(|(_, s)| !s.formula.is_empty()) {
            if let Some(kept) = all.get_mut(f).filter(|k| k.formula == crate::formula::from_file(&crate::formula::to_file(p, table, &s.formula))) {
                kept.formula.clone_from(&s.formula);
            }
        }
    }
    let worked = |own: &BTreeMap<CustomField, FieldSetup>, was: &FieldValues, now: &mut FieldValues| {
        for (f, v) in was.iter().filter(|(f, _)| own.get(f).is_some_and(|s| !s.formula.is_empty())) {
            now.entry(*f).or_insert_with(|| v.clone());
        }
    };
    p.tasks.iter().zip(&mut b.tasks).for_each(|(t, u)| worked(&p.task_fields, &t.details.custom, &mut u.details.custom));
    p.resources.iter().zip(&mut b.resources).for_each(|(t, u)| worked(&p.resource_fields, &t.details.custom, &mut u.details.custom));
    let marked = |p: &Project| {
        [&p.task_fields, &p.resource_fields].map(|all| {
            all.iter()
                .map(|(f, s)| (*f, s.indicators.clone(), s.summary_indicators.clone()))
                .filter(|s| !s.1.is_empty() || s.2.is_some())
                .collect::<Vec<_>>()
        })
    };
    if marked(p) != marked(b) {
        lines.push(line(
            Outcome::Dropped,
            "Graphical indicators",
            "Project",
            "the marks beside a field's values have no place in the file; the values are in it",
        ));
        for (all, own) in [(&mut b.task_fields, &p.task_fields), (&mut b.resource_fields, &p.resource_fields)] {
            for (f, s) in own.iter().filter(|(_, s)| !s.indicators.is_empty() || s.summary_indicators.is_some()) {
                let to = all.entry(*f).or_default();
                to.indicators.clone_from(&s.indicators);
                to.summary_indicators.clone_from(&s.summary_indicators);
            }
        }
    }
    let mut summaries = Vec::new();
    for (row, (u, t)) in b.tasks.iter_mut().zip(&p.tasks).enumerate() {
        if u.milestone.is_none() && t.milestone.is_some() {
            if outline.is_summary(row) {
                summaries.push(row);
            } else if t.milestone != Some(t.duration == 0) {
                continue;
            }
            u.milestone = t.milestone;
        }
    }
    if !summaries.is_empty() {
        lines.push(line(Outcome::Dropped, "Milestone mark", &rows_named(&p.tasks, &summaries), "a summary task has no Milestone mark in the file"));
    }
    // They ride on the tasks, in ProjectCraft's own field: a plan without tasks drops them.
    let nowhere = p.tasks.is_empty() || crate::mspdi_export::own_field(p).is_none();
    if nowhere && b.columns != p.columns && b.columns == Columns::default() {
        lines.push(line(
            Outcome::Dropped,
            "Task sheet columns",
            "Project",
            "a plan without tasks, or using every text field, has nowhere in the file for them",
        ));
        b.columns = p.columns.clone();
    }
    if nowhere && b.options.units_format != p.options.units_format && b.options.units_format == Options::default().units_format {
        lines.push(line(
            Outcome::Dropped,
            "Units format",
            "Project",
            "a plan without tasks, or using every text field, has nowhere in the file for it",
        ));
        b.options.units_format = p.options.units_format;
    }
    if !p.options.labels.is_short() {
        lines.push(line(Outcome::Dropped, "Unit labels", "Project", "how the units of durations and work are written isn't in the file"));
        b.options.labels = p.options.labels;
    }
    if p.show_summary && !b.show_summary {
        lines.push(line(Outcome::Dropped, "Project summary task", "Project", "whether the sheet shows it isn't in the file"));
        b.show_summary = true;
    }
    if p.gantt != b.gantt {
        lines.push(line(Outcome::Dropped, "Gantt Chart format", "Project", "what the bars show isn't in the file"));
        b.gantt = p.gantt;
    }
    if p.other_plans != b.other_plans {
        lines.push(line(Outcome::Dropped, "Work in other plans", "Project", "the work counted from other plans isn't in the file"));
        b.other_plans.clone_from(&p.other_plans);
    }
    if p.pool != b.pool {
        lines.push(line(Outcome::Dropped, "Resource pool", "Project", "which pool the plan shares isn't in the file"));
        b.pool.clone_from(&p.pool);
    }
    // Says nothing by itself.
    b.plan_id = p.plan_id;
    if p.page != b.page || p.page_text != b.page_text {
        lines.push(line(Outcome::Dropped, "Page Setup", "Project", "how the plan prints isn't in the file"));
        b.page = p.page;
        b.page_text.clone_from(&p.page_text);
    }
    if (&p.column_looks, &p.resource_widths) != (&b.column_looks, &b.resource_widths) {
        lines.push(line(Outcome::Dropped, "Column widths", "Project", "how wide the sheets' columns are, and their sides, isn't in the file"));
        b.column_looks.clone_from(&p.column_looks);
        b.resource_widths.clone_from(&p.resource_widths);
    }
    if p.resource_columns != b.resource_columns {
        lines.push(line(
            Outcome::Dropped,
            "Resource Sheet columns",
            "Project",
            "which custom fields the Resource Sheet shows isn't in the file; their values are",
        ));
        b.resource_columns.clone_from(&p.resource_columns);
    }
    if p.leveling != b.leveling {
        lines.push(line(Outcome::Dropped, "Leveling options", "Project", "how the plan is levelled isn't in the file; the delays are"));
        b.leveling.clone_from(&p.leveling);
    }
    if p.arrangement != b.arrangement {
        lines.push(line(Outcome::Dropped, "Filter, sort and group", "Project", "how the sheet arranges its rows isn't in the file; every task is"));
        b.arrangement.clone_from(&p.arrangement);
    }
    if (&p.saved_tables, &p.saved_views) != (&b.saved_tables, &b.saved_views) {
        lines.push(line(Outcome::Dropped, "Your own tables and views", "Project", "they aren't in the file"));
        b.saved_tables.clone_from(&p.saved_tables);
        b.saved_views.clone_from(&p.saved_views);
    }
    if p.reports != b.reports {
        lines.push(line(Outcome::Dropped, "Your own reports", "Project", "they aren't in the file"));
        b.reports.clone_from(&p.reports);
    }
    if p.progress_records != b.progress_records {
        lines.push(line(Outcome::Dropped, "Progress records", "Project", "what the plan said on past status dates isn't in the file"));
        b.progress_records.clone_from(&p.progress_records);
    }
    let mut held = p.baselines_saved.clone();
    held.retain(|slot, _| p.tasks.iter().any(|t| t.baselines.iter().any(|x| x.slot == *slot)));
    if b.baselines_saved != p.baselines_saved && b.baselines_saved == held {
        lines.push(line(Outcome::Converted, "Baseline saved dates", "Project", "the dates of baselines no task holds are left out"));
        b.baselines_saved.clone_from(&p.baselines_saved);
    }
    let on = p.chain_plan().zip(b.chain_plan());
    let same = |(a, c): (&crate::model::ChainPlan, &crate::model::ChainPlan)| {
        a.buffers.len() == c.buffers.len() && a.buffers.iter().zip(&c.buffers).all(|(x, y)| (x.task, x.kind, x.size) == (y.task, y.kind, y.size))
    };
    if on.is_some_and(same) {
        lines.push(line(
            Outcome::Dropped,
            "Critical chain",
            "Project",
            "its buffers and the focused and safe durations are in the file; its settings, its past readings and exactly what turning it off puts back aren't",
        ));
        b.chain.clone_from(&p.chain);
    } else if p.chain_plan().is_none() && p.chain.is_some() && b.chain.is_none() {
        lines.push(line(Outcome::Dropped, "Critical chain settings", "Project", "it is off, and how it was set up isn't in the file"));
        b.chain.clone_from(&p.chain);
    }
    b.next_id = p.next_id;
    b.next_resource_id = p.next_resource_id;
}

/// A "Changed on export" line for each field still different, naming the tasks or resources.
fn compare(p: &Project, b: &Project, lines: &mut Vec<ReportLine>) {
    let (Ok(want), Ok(got)) = (serde_json::to_value(p), serde_json::to_value(b)) else {
        return lines.push(line(Outcome::ChangedOnExport, "The whole file", "Project", "the projects couldn't be compared"));
    };
    // Field → the rows (tasks, resources, assignments) it differs on; `None` for the project's own.
    let mut diffs: BTreeMap<String, Vec<Option<(&'static str, usize)>>> = BTreeMap::new();
    let (Value::Object(w), Value::Object(g)) = (&want, &got) else { return };
    for (key, wv) in w {
        let gv = g.get(key).unwrap_or(&Value::Null);
        match (key.as_str(), wv, gv) {
            (list @ ("tasks" | "resources" | "assignments"), Value::Array(wa), Value::Array(ga)) => {
                let kind: &'static str = match list {
                    "tasks" => "tasks",
                    "resources" => "resources",
                    _ => "assignments",
                };
                if wa.len() != ga.len() {
                    diffs.entry(format!("{kind} count")).or_default().push(None);
                }
                for (row, (a, c)) in wa.iter().zip(ga).enumerate() {
                    for field in fields_differing(a, c) {
                        diffs.entry(format!("{kind}.{field}")).or_default().push(Some((kind, row)));
                    }
                }
            }
            _ if wv != gv => diffs.entry(key.clone()).or_default().push(None),
            _ => {}
        }
    }
    for key in g.keys().filter(|k| !w.contains_key(*k)) {
        diffs.entry(key.clone()).or_default().push(None);
    }
    for (field, at) in diffs {
        let rows: Vec<usize> = at.iter().flatten().map(|&(_, r)| r).collect();
        let place = match at.iter().flatten().next() {
            Some(("tasks", _)) => rows_named(&p.tasks, &rows),
            Some((kind, _)) => crate::mspdi::plural(rows.len(), kind.trim_end_matches('s')),
            None => "Project".into(),
        };
        lines.push(line(Outcome::ChangedOnExport, &field, &place, "the file imports with a different value"));
    }
}

/// The keys of two objects whose values differ (a missing key is null).
fn fields_differing<'a>(a: &'a Value, b: &'a Value) -> Vec<&'a str> {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))).filter(|k| a.get(*k) != b.get(*k)).map(String::as_str).collect()
        }
        _ if a != b => vec!["(whole)"],
        _ => Vec::new(),
    }
}

fn line(outcome: Outcome, feature: &str, place: &str, why: &str) -> ReportLine {
    ReportLine { outcome, feature: feature.into(), place: place.into(), why: why.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Date, ResourceType};

    fn plan() -> Project {
        let mut p = Project::new("Shed", Date::from_ymd(2026, 3, 2).unwrap());
        p.add_task("Base", 480).unwrap();
        let walls = p.add_task("Walls", 960).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(walls, ann, None).unwrap();
        p
    }

    fn checked(p: &Project, mut b: Project) -> Vec<String> {
        let mut lines = Vec::new();
        rules(p, &mut b, &mut lines);
        compare(p, &b, &mut lines);
        lines.iter().map(|l| format!("{} | {} | {}", l.outcome.label(), l.feature, l.place)).collect()
    }

    /// Formulas read the plan as it is, before the options an `.mpp` can't hold are left out.
    #[test]
    fn dates_project_cannot_hold_are_named() {
        let mut p = Project::new("Old", "1983-06-01".parse().unwrap());
        p.add_task("Survey", 480).unwrap();
        let found = |p: &Project| outside_dates(p).map(|l| l.place);
        assert!(found(&p).unwrap().contains("Survey"));
        p.start = "2026-01-05".parse().unwrap();
        assert_eq!(found(&p), None);
        p.tasks[0].deadline = Some("2150-01-01".parse().unwrap());
        assert!(found(&p).unwrap().contains("Survey"));
    }

    #[test]
    fn an_mpp_keeps_the_formula_values_the_plan_shows() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        p.options.critical_slack = 5;
        p.options.soft_constraints = true;
        let (_, b) = (p.add_task("A", 5 * 480).unwrap(), p.add_task("B", 480).unwrap());
        p.task_mut(b).unwrap().preds = p.parse_preds_rows("1").unwrap().into();
        p.task_mut(b).unwrap().constraint = crate::model::Constraint::MustStartOn("2026-01-07".parse().unwrap());
        let field = crate::model::CustomField::from_name("Text1").unwrap();
        p.task_fields.entry(field).or_default().formula = "[Start] & [Critical]".into();
        let shown = p.shown_fields(crate::model::schedule(&p).ok().as_ref()).rows;
        let written = for_mpp(&p, None).0.into_owned();
        assert!(written.options.soft_constraints);
        for (row, t) in written.tasks.iter().enumerate() {
            assert_eq!(t.details.custom.get(&field), shown[&row].get(&field));
        }
        assert!(format!("{:?}", written.tasks[1].details.custom).contains("2026-01-12"));
    }

    #[test]
    fn an_assignment_a_minute_off_is_converted_and_two_minutes_is_not() {
        let p = plan();
        let mut b = p.clone();
        b.assignments[0].duration += 1;
        assert_eq!(checked(&p, b.clone()), ["Converted | Assignment durations | 1 assignment"]);
        b.assignments[0].duration += 1;
        assert_eq!(checked(&p, b), ["Changed on export | assignments.duration | 1 assignment"]);
        // At a quarter of the time, a minute of work takes four.
        let mut p = p;
        p.assignments[0].units = Units::Work(2_500);
        let mut b = p.clone();
        b.assignments[0].duration += 4;
        assert_eq!(checked(&p, b.clone()), ["Converted | Assignment durations | 1 assignment"]);
        b.assignments[0].duration += 1;
        assert_eq!(checked(&p, b), ["Changed on export | assignments.duration | 1 assignment"]);
    }

    #[test]
    fn a_material_rate_is_converted_to_its_quantity() {
        let mut p = plan();
        p.assignments[0].units = Units::Rate { quantity: 200, per: crate::model::DurationUnit::Days };
        let mut b = p.clone();
        b.assignments[0].units = Units::Fixed(400);
        assert_eq!(checked(&p, b.clone()), ["Converted | Material rates | ID 2 Walls"]);
        // A quantity the import clipped is a change, not the rate written another way.
        b.assignments[0].units = Units::Fixed(399);
        assert_eq!(checked(&p, b), ["Changed on export | assignments.units | 1 assignment"]);
    }

    #[test]
    fn an_unexplained_difference_names_the_field_and_the_tasks() {
        let p = plan();
        let mut b = p.clone();
        b.tasks[1].deadline = Date::from_ymd(2026, 4, 1);
        b.tasks[0].priority = 1;
        b.tasks[1].priority = 1;
        b.status_date = Date::from_ymd(2026, 3, 9);
        b.tasks.pop();
        assert_eq!(
            checked(&p, b),
            [
                "Changed on export | status_date | Project",
                "Changed on export | tasks count | Project",
                "Changed on export | tasks.priority | ID 1 Base"
            ]
        );
        assert!(Outcome::ChangedOnExport.is_loss());
    }
}
