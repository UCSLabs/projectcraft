//! Progress read from a file, as Microsoft Project's tracking fields
//! (<https://support.microsoft.com/en-US/project/percent-complete-fields>): actual start and
//! finish, actual and remaining duration and % complete, made into the task's own fields so
//! imported actuals pin the schedule as typed ones do. Shared by the MSPDI and CSV imports.
//!
//! The durations are trusted: the actual duration is what is done (else the % complete of the
//! duration, else the duration less the remaining duration), and a % complete or remaining
//! duration that says otherwise is a report line. A task is complete with an actual finish, at
//! 100%, or with all of its duration done; a started or complete task without an actual start
//! (or a complete one without an actual finish) takes the scheduled one, as entering the same
//! progress by hand does. A summary's progress is rolled up from its subtasks, so the file's is
//! not read.
//!
//! Every value is hostile: an actual date more than [`MAX_ACTUAL_DAYS`] from the project start, a
//! finish before the start, a % outside 0 to 100 and an actual duration longer than the duration
//! are each a report line, never an error.

use crate::model::{self, MAX_ACTUAL_DAYS, MAX_MINUTES, Moment, Outline, Project};
use crate::{Outcome, ReportLine};

/// One task's progress as the file gives it; `None` where it gives nothing readable.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileProgress {
    pub(crate) actual_start: Option<Moment>,
    pub(crate) actual_finish: Option<Moment>,
    /// Working minutes.
    pub(crate) actual_duration: Option<i64>,
    pub(crate) remaining: Option<i64>,
    pub(crate) percent: Option<i64>,
}

impl FileProgress {
    fn is_empty(&self) -> bool {
        *self == FileProgress::default()
    }
}

/// Something about a task's progress that the report mentions. The order is the report's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Note {
    FarDate,
    FinishBeforeStart,
    LongActual,
    BadPercent,
    PercentDiffers,
    RemainingDiffers,
    Unscheduled,
}

impl Note {
    const ALL: [Note; 7] =
        [Note::FarDate, Note::FinishBeforeStart, Note::LongActual, Note::BadPercent, Note::PercentDiffers, Note::RemainingDiffers, Note::Unscheduled];

    fn bit(self) -> u32 {
        1 << (self as u8)
    }

    fn line(self) -> (Outcome, &'static str, &'static str) {
        use Outcome::*;
        match self {
            Note::FarDate => (Dropped, "Actual dates", "more than a century from the project start; left out"),
            Note::FinishBeforeStart => (Dropped, "Actual finish", "before the actual start; left out"),
            Note::LongActual => (Converted, "Actual duration", "longer than the duration; cut to the duration (the task is complete)"),
            Note::BadPercent => (Dropped, "% complete", "unreadable or outside 0 to 100; not used"),
            Note::PercentDiffers => {
                (Converted, "% complete", "the file's isn't what the actual duration and the duration give; ProjectCraft works it out from them")
            }
            Note::RemainingDiffers => {
                (Converted, "Remaining duration", "the file's isn't the duration less the actual duration; ProjectCraft works it out from them")
            }
            Note::Unscheduled => (
                Dropped,
                "Progress",
                "the task started or finished without a date and the project couldn't be scheduled to find the scheduled one; its progress is left out",
            ),
        }
    }
}

/// What a row still needs from the schedule.
#[derive(Clone, Copy)]
struct Need {
    row: usize,
    start: bool,
    finish: bool,
    /// The actual finish the file gave, waiting for a start.
    given: Option<Moment>,
}

/// Sets each task's progress from `file` (by row; the project's outline settled, its links and
/// assignments in place). `duration_given` says, by row, whether the file gave the task's
/// duration: where it didn't, an actual and a remaining duration make it. The notes are by row,
/// for [`lines`].
pub(crate) fn apply(p: &mut Project, file: &[FileProgress], duration_given: &[bool]) -> Vec<u32> {
    let mut notes = vec![0u32; p.tasks.len()];
    let outline = Outline::of(p);
    let start = p.start;
    let mut needs: Vec<Need> = Vec::new();
    for (row, f) in file.iter().enumerate().take(p.tasks.len()) {
        if f.is_empty() || outline.is_summary(row) {
            continue;
        }
        let mut n = 0u32;
        let near = |m: Option<Moment>, n: &mut u32| {
            m.filter(|m| {
                let ok = m.date.days_since(start).abs() <= MAX_ACTUAL_DAYS;
                if !ok {
                    *n |= Note::FarDate.bit();
                }
                ok
            })
        };
        let actual_start = near(f.actual_start, &mut n);
        let mut actual_finish = near(f.actual_finish, &mut n);
        if let (Some(s), Some(fin)) = (actual_start, actual_finish)
            && fin < s
        {
            n |= Note::FinishBeforeStart.bit();
            actual_finish = None;
        }
        let percent = f.percent.filter(|pc| {
            let ok = (0..=100).contains(pc);
            if !ok {
                n |= Note::BadPercent.bit();
            }
            ok
        });
        let given = duration_given.get(row).copied().unwrap_or(true);
        let Some(t) = p.tasks.get(row) else { continue };
        let (id, unit) = (t.id, t.duration_unit);
        if !given && let Some(left) = f.remaining {
            let dur = f.actual_duration.unwrap_or(0).max(0).saturating_add(left.max(0)).min(MAX_MINUTES);
            // Refused only for a summary, which is passed over above.
            let _ = p.set_duration(id, dur, unit);
        }
        let Some(t) = p.tasks.get_mut(row) else { continue };
        let dur = t.duration.max(0);
        let done = match (f.actual_duration, percent, f.remaining) {
            (Some(a), _, _) => {
                if a > dur {
                    n |= Note::LongActual.bit();
                }
                a.clamp(0, dur)
            }
            (None, Some(pc), _) => done_of(dur, pc),
            (None, None, Some(left)) if given => dur.saturating_sub(left.max(0)).clamp(0, dur),
            _ => 0,
        };
        // The durations are trusted over a % that rounds up to 100.
        let complete = actual_finish.is_some() || (f.actual_duration.is_none() && percent == Some(100)) || (dur > 0 && done == dur);
        let started = actual_start.is_some() || done > 0 || complete;
        t.actual_start = actual_start;
        t.actual_finish = actual_finish.filter(|_| actual_start.is_some());
        t.actual_duration = if complete { dur } else { done };
        let (need_start, need_finish) = (started && actual_start.is_none(), complete && t.actual_finish.is_none());
        if need_start || need_finish {
            needs.push(Need { row, start: need_start, finish: need_finish, given: actual_finish });
        }
        if let Some(x) = notes.get_mut(row) {
            *x |= n;
        }
    }
    fill(p, &needs, &mut notes);
    // Compared once every date is in: what the durations give against what the file says.
    for (row, f) in file.iter().enumerate().take(p.tasks.len()) {
        if f.is_empty() || outline.is_summary(row) {
            continue;
        }
        let Some(t) = p.tasks.get(row) else { continue };
        let mut n = 0u32;
        if let Some(pc) = f.percent.filter(|pc| (0..=100).contains(pc))
            && i64::from(t.percent_complete()) != pc
        {
            n |= Note::PercentDiffers.bit();
        }
        if let Some(left) = f.remaining
            && duration_given.get(row).copied().unwrap_or(true)
            && t.remaining_duration() != left
        {
            n |= Note::RemainingDiffers.bit();
        }
        if let Some(x) = notes.get_mut(row) {
            *x |= n;
        }
    }
    notes
}

/// The working minutes done of `dur` at `pc` % (0 to 100): half up, to the minute, as a typed %
/// is; `dur` ≤ `MAX_MINUTES`, so no overflow.
pub(crate) fn done_of(dur: i64, pc: i64) -> i64 {
    (dur.saturating_mul(pc).saturating_mul(2).saturating_add(100)) / 200
}

/// Gives the rows in `needs` the scheduled start (never after an actual finish given) and, for a
/// complete one, the scheduled finish (never before its start). One schedule serves them all: a
/// task pinned at its own scheduled start moves nothing.
fn fill(p: &mut Project, needs: &[Need], notes: &mut [u32]) {
    if needs.is_empty() {
        return;
    }
    let s = model::schedule(p);
    for need in needs {
        let Some(t) = p.tasks.get_mut(need.row) else { continue };
        let dates = s.as_ref().ok().and_then(|s| s.tasks.get(&t.id)).copied();
        let Some(d) = dates else {
            (t.actual_start, t.actual_finish, t.actual_duration) = (None, None, 0);
            if let Some(x) = notes.get_mut(need.row) {
                *x |= Note::Unscheduled.bit();
            }
            continue;
        };
        if need.start {
            let at = need.given.map_or(d.start_at, |f| d.start_at.min(f));
            t.actual_start = Some(at);
        }
        if need.finish {
            let start = t.actual_start.unwrap_or(d.start_at);
            t.actual_finish = Some(need.given.unwrap_or(d.finish_at).max(start));
        }
    }
}

/// One line per note, each naming its rows by `named`.
pub(crate) fn lines(notes: &[u32], named: impl Fn(&[usize]) -> String) -> Vec<ReportLine> {
    let mut out = Vec::new();
    for n in Note::ALL {
        let rows: Vec<usize> = notes.iter().enumerate().filter(|(_, b)| *b & n.bit() != 0).map(|(i, _)| i).collect();
        if rows.is_empty() {
            continue;
        }
        let (outcome, feature, why) = n.line();
        out.push(ReportLine { outcome, feature: feature.into(), place: named(&rows), why: why.into() });
    }
    out
}
