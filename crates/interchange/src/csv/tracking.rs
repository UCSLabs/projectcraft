//! The Tracking and Variance columns of a CSV ([`crate::table`]), and Milestone: `Actual Start`
//! and `Actual Finish` (dates, the day's first and last working minute on the project calendar),
//! `% Complete` (`45%`), `Actual Duration` and `Remaining Duration` (the Duration column's
//! parser) made into progress as Microsoft Project XML's are ([`crate::progress`]); `Baseline
//! Start` and `Baseline Finish` made into Baseline (slot 0), its duration the project calendar's
//! working time between them (a task with no duration and both on one day: a milestone at the
//! day's end) and its work and cost the current ones less `Work Variance` and
//! `Cost Variance` (the current ones when the file has no such column); `Milestone` (Yes or No)
//! as the mark. Actual Cost, Actual Work, Start, Finish and Duration Variance are worked out by
//! ProjectCraft, so the file's are not read. A summary's progress is rolled up from its
//! subtasks, so its cells are passed over.

use crate::model::{self, Baseline, Calendar, Date, MAX_MINUTES, MAX_MONEY, MAX_WORK, MINUTES_IN_DAY, Moment, Outline, Project, duration_text};
use crate::progress::{self, FileProgress};
use crate::{Outcome, ReportLine};

use super::{Field, Row, date_cell, decimal_point, line, named, yes_no};

/// Something about a row's tracking cells that the report mentions. The order is the report's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Note {
    BadDate,
    BadPercent,
    BadDuration,
    BadMilestone,
    SummaryMilestone,
    BadBaseline,
    BaselineAmounts,
}

impl Note {
    const ALL: [Note; 7] =
        [Note::BadDate, Note::BadPercent, Note::BadDuration, Note::BadMilestone, Note::SummaryMilestone, Note::BadBaseline, Note::BaselineAmounts];

    fn bit(self) -> u32 {
        1 << (self as u8)
    }

    fn line(self) -> (Outcome, &'static str, &'static str) {
        use Outcome::*;
        match self {
            Note::BadDate => (Dropped, "Actual Start or Actual Finish", "unreadable (dates are read as YYYY-MM-DD); left out"),
            Note::BadPercent => (Dropped, "% Complete", "unreadable (a whole number, such as 45%); not used"),
            Note::BadDuration => (Dropped, "Actual or Remaining Duration", "unreadable (a duration such as 2d); not used"),
            Note::BadMilestone => (Converted, "Milestone", "unreadable (Yes or No); a milestone when its duration is 0"),
            Note::SummaryMilestone => (Dropped, "Milestone", "a summary task can't be a milestone; the mark is dropped"),
            Note::BadBaseline => {
                (Dropped, "Baseline Start and Baseline Finish", "both are needed, readable (YYYY-MM-DD) and in order; the task has no baseline")
            }
            Note::BaselineAmounts => (
                Converted,
                "Baseline work and cost",
                "the current work or cost less its variance is unreadable, negative or larger than ProjectCraft holds; brought within range",
            ),
        }
    }
}

/// The first working minute of a day on `cal` (midnight on a day off).
fn day_start(cal: &Calendar, d: Date) -> Moment {
    Moment { date: d, minute: cal.times_on(d).first().map_or(0, |t| t.from) }
}

/// The end of the last working minute of a day on `cal` (midnight after a day off).
fn day_end(cal: &Calendar, d: Date) -> Moment {
    Moment { date: d, minute: cal.times_on(d).last().map_or(MINUTES_IN_DAY, |t| t.to) }
}

/// `45%`, `45`, `45.5 %` as a whole number, a half rounded up; `None` when unreadable.
fn percent(text: &str) -> Option<i64> {
    let t = text.trim().trim_end_matches('%').trim();
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty() || whole.len() > 12 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: i64 = whole.parse().ok()?;
    let up = frac.bytes().next().is_some_and(|b| b >= b'5');
    Some(if up && !whole.starts_with('-') { n.saturating_add(1) } else { n })
}

/// A cell that may start with a minus sign, read by `read`.
fn signed(text: &str, read: impl Fn(&str) -> Option<i64>) -> Option<i64> {
    let t = text.trim();
    match t.strip_prefix('-') {
        Some(rest) if !rest.starts_with('-') => read(rest).map(|v| v.saturating_neg()),
        Some(_) => None,
        None => read(t),
    }
}

/// Sets each task's progress, Milestone mark and Baseline from the rows' cells (by row; the
/// project's outline, links and resources in place); the report lines about them.
pub(super) fn apply(p: &mut Project, rows: &[Row]) -> Vec<ReportLine> {
    let outline = Outline::of(p);
    let options = p.options;
    let mut notes = vec![0u32; p.tasks.len()];
    let mut progress = vec![FileProgress::default(); p.tasks.len()];
    let mut given = vec![true; p.tasks.len()];
    for (i, r) in rows.iter().enumerate().take(p.tasks.len()) {
        if outline.is_summary(i) {
            continue;
        }
        let mut n = 0u32;
        let mut date = |f: Field, at: fn(&Calendar, Date) -> Moment| match date_cell(r.get(f)) {
            None => None,
            Some(Ok(d)) => Some(at(&p.calendar, d)),
            Some(Err(())) => {
                n |= Note::BadDate.bit();
                None
            }
        };
        let actual_start = date(Field::ActualStart, day_start);
        let actual_finish = date(Field::ActualFinish, day_end);
        let mut span = |f: Field| {
            let text = r.get(f)?;
            let read = model::parse_duration(&decimal_point(text), &options).ok().map(|(m, unit)| (m.clamp(0, MAX_MINUTES), unit));
            if read.is_none() {
                n |= Note::BadDuration.bit();
            }
            read
        };
        let (actual, remaining) = (span(Field::ActualDuration), span(Field::RemainingDuration).map(|(m, _)| m));
        let pc = r.get(Field::PercentComplete).and_then(|t| {
            let read = percent(t);
            if read.is_none() {
                n |= Note::BadPercent.bit();
            }
            read
        });
        let duration_given = r.get(Field::Duration).is_some();
        let actual_duration = match (actual, pc, p.tasks.get(i)) {
            (Some((a, unit)), Some(pc), Some(t)) if duration_given && (0..=100).contains(&pc) => {
                // Both are the sheet's rounded text of one amount done: % is the finer of the two
                // when the actual duration it gives shows as the file's.
                let dur = t.duration.max(0);
                let mut probe = t.clone();
                probe.actual_duration = a.clamp(0, dur);
                let shown = |m: i64| duration_text(m, unit, &options);
                // All of it done is complete, 100%: an actual duration that shows as the whole
                // duration beside a lower % is the rounding of a part, and the % says which.
                let unfinished = dur > 0 && a >= dur && pc < 100;
                let agree = i64::from(probe.percent_complete()) == pc && !unfinished;
                let finer = !agree && (unfinished || shown(progress::done_of(dur, pc)) == shown(a));
                // What the % gives as the sheet would show it, so that it reads back as itself.
                let mut settled = || {
                    let done = model::parse_working_duration(&shown(progress::done_of(dur, pc)), &options).ok()?.0;
                    probe.actual_duration = done;
                    (done < dur && i64::from(probe.percent_complete()) == pc).then_some(done)
                };
                if unfinished { settled() } else { (!finer).then_some(a) }
            }
            (a, ..) => a.map(|(m, _)| m),
        };
        // lean: a remaining duration beside an actual duration or % is the sheet's rounded
        // text of what they imply, so it's only read to set a missing duration or on its own.
        let remaining = remaining.filter(|_| !duration_given || (actual_duration.is_none() && pc.is_none()));
        if let Some(g) = progress.get_mut(i) {
            *g = FileProgress { actual_start, actual_finish, actual_duration, remaining, percent: pc };
        }
        if let Some(g) = given.get_mut(i) {
            *g = duration_given;
        }
        if let Some(x) = notes.get_mut(i) {
            *x = n;
        }
    }
    let progress_notes = progress::apply(p, &progress, &given);
    let work = p.work_by_task();
    let cost = p.cost_by_task(None);
    for (i, (t, r)) in p.tasks.iter_mut().zip(rows).enumerate() {
        let mut n = 0u32;
        match r.get(Field::Milestone).map(yes_no) {
            None => {}
            Some(None) => n |= Note::BadMilestone.bit(),
            Some(Some(true)) if outline.is_summary(i) => n |= Note::SummaryMilestone.bit(),
            Some(Some(_)) if outline.is_summary(i) => {}
            Some(Some(mark)) => t.milestone = (mark != (t.duration == 0)).then_some(mark),
        }
        let (bs, bf) = (date_cell(r.get(Field::BaselineStart)), date_cell(r.get(Field::BaselineFinish)));
        match (bs, bf) {
            (None, None) => {}
            (Some(Ok(s)), Some(Ok(f))) if f >= s => {
                // A task with no duration on one day was a milestone then too: at the day's end.
                let milestone = t.duration == 0 && s == f;
                let start = if milestone { day_end(&p.calendar, s) } else { day_start(&p.calendar, s) };
                let finish = day_end(&p.calendar, f);
                let duration = if milestone { 0 } else { f.add_days(1).map_or(0, |next| p.calendar.minutes_between(s, next)).clamp(0, MAX_MINUTES) };
                let mut amount = |now: i64, variance: Option<Option<i64>>, max: i64| {
                    let v = match variance {
                        None => now,
                        Some(Some(v)) => now.saturating_sub(v),
                        Some(None) => {
                            n |= Note::BaselineAmounts.bit();
                            now
                        }
                    };
                    if !(0..=max).contains(&v) {
                        n |= Note::BaselineAmounts.bit();
                    }
                    v.clamp(0, max)
                };
                let now_work = work.get(&t.id).copied().unwrap_or(0);
                let now_cost = cost.get(&t.id).copied().unwrap_or(0);
                let work_variance = r.get(Field::WorkVariance).map(|x| signed(x, |y| model::parse_work(&decimal_point(y), &options).ok()));
                let cost_variance = r.get(Field::CostVariance).map(|x| signed(x, |y| p.currency.parse(y).ok()));
                let b = Baseline {
                    slot: 0,
                    start,
                    finish,
                    duration,
                    work: amount(now_work, work_variance, MAX_WORK),
                    cost: amount(now_cost, cost_variance, MAX_MONEY),
                };
                t.baselines = vec![b].into();
            }
            _ => n |= Note::BadBaseline.bit(),
        }
        if let Some(x) = notes.get_mut(i) {
            *x |= n;
        }
    }
    let mut out = Vec::new();
    for note in Note::ALL {
        let with: Vec<usize> = notes.iter().enumerate().filter(|(_, b)| *b & note.bit() != 0).map(|(i, _)| i).collect();
        if !with.is_empty() {
            let (outcome, feature, why) = note.line();
            out.push(line(outcome, feature, &named(&p.tasks, rows, &with), why));
        }
    }
    out.extend(progress::lines(&progress_notes, |with| named(&p.tasks, rows, with)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percents_read_as_whole_numbers() {
        for (text, n) in
            [("45%", Some(45)), (" 45 % ", Some(45)), ("45", Some(45)), ("45.5%", Some(46)), ("45.4", Some(45)), ("0%", Some(0)), ("100%", Some(100))]
        {
            assert_eq!(percent(text), n, "{text}");
        }
        for text in ["", "%", "lots", "4 5%", "1e3", "99999999999999%"] {
            assert_eq!(percent(text), None, "{text}");
        }
        assert_eq!(percent("-5%"), Some(-5), "out of range is the caller's to report");
    }

    #[test]
    fn signed_cells_read_a_minus_sign() {
        let read = |t: &str| t.parse::<i64>().ok();
        assert_eq!(signed("-8", read), Some(-8));
        assert_eq!(signed(" 8 ", read), Some(8));
        assert_eq!(signed("--8", read), None);
    }
}
