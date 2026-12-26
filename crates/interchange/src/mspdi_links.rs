//! MSPDI links and lags, elapsed spans, and the comparison of the file's dates with ProjectCraft's,
//! from Microsoft's published schema documentation: `PredecessorLink`
//! (<https://learn.microsoft.com/office-project/xml-data-interchange/predecessorlink-element>)
//! with its `PredecessorUID`, `Type` (0 FF, 1 FS, 2 SF, 3 SS), `CrossProject`, `LinkLag` (in
//! tenths of a minute) and `LagFormat` (the duration formats of
//! <https://learn.microsoft.com/office-project/xml-data-interchange/durationformat-element>).
//!
//! A percent lag's `LinkLag` holds whole percents (`50` is 50%), as the dates in Microsoft Project's own files show.
//!
//! The file's Start and Finish of each task are never used for scheduling: once the project is
//! built it is scheduled, and each task whose dates differ from the file's is a report line.

use std::collections::{HashMap, HashSet};

use crate::links::Refused;
use crate::model::{self, Date, DurationUnit, Link, LinkKind, MAX_MINUTES, Options, Outline, Project};
use crate::mspdi::{line, plural, rows_named, unit_of};
use crate::{Outcome, ReportLine};

/// Links read from one file; more are only counted.
pub(crate) const MAX_FILE_LINKS: usize = 1_000_000;
/// Report lines naming one converted lag each, and lines naming one task whose dates differ,
/// before the rest share a line.
const MAX_EACH_LINES: usize = 1_000;

/// One `PredecessorLink`, as the file has it.
#[derive(Debug, Default, Clone)]
pub(crate) struct FileLink {
    pred: Option<i64>,
    kind: Option<i64>,
    cross: bool,
    /// `CrossProjectName`: the other plan's file, with the task's ID after a backslash.
    plan: Option<String>,
    /// `LinkLag`: `None` if absent, `Some(None)` if unreadable.
    lag: Option<Option<i64>>,
    format: Option<i64>,
}

/// What the file says about one task's links and dates, kept beside the task as it is read.
#[derive(Debug, Default)]
pub(crate) struct FileRow {
    /// The task's Unique ID in the file.
    pub(crate) uid: Option<i64>,
    /// Whether it is another plan's task.
    pub(crate) external: bool,
    /// Whether it is an inserted plan's row.
    pub(crate) inserted: bool,
    links: Vec<FileLink>,
    /// The link being read.
    link: Option<FileLink>,
    start: Option<Date>,
    finish: Option<Date>,
    /// The start with its time.
    pub(crate) start_at: Option<crate::model::Moment>,
    /// Whether each is at midnight, the start of its day.
    midnight: (bool, bool),
}

impl FileRow {
    pub(crate) fn open_link(&mut self) {
        self.link = Some(FileLink::default());
    }

    /// Keeps the link just read, while the file's `total` is under [`MAX_FILE_LINKS`]; a link past
    /// it is counted in `overflow`.
    pub(crate) fn close_link(&mut self, total: &mut usize, overflow: &mut usize) {
        let Some(l) = self.link.take() else { return };
        if *total >= MAX_FILE_LINKS {
            *overflow = overflow.saturating_add(1);
        } else {
            *total += 1;
            self.links.push(l);
        }
    }

    /// A field of the link being read.
    pub(crate) fn link_field(&mut self, name: &str, text: &str) {
        let Some(l) = self.link.as_mut() else { return };
        match name {
            "PredecessorUID" => l.pred = int(text),
            "Type" => l.kind = int(text),
            "CrossProject" => l.cross = matches!(text.trim(), "1" | "true"),
            "CrossProjectName" => l.plan = Some(text.trim().chars().take(1_000).collect()),
            "LinkLag" => l.lag = Some(lag_tenths(text)),
            "LagFormat" => l.format = int(text),
            _ => {}
        }
    }

    /// The task's `Start` or `Finish` in the file.
    pub(crate) fn date_field(&mut self, name: &str, text: &str) {
        let d = text.trim().get(..10).and_then(|d| d.parse().ok());
        let midnight = text.contains("T00:00");
        match name {
            "Start" => (self.start, self.midnight.0) = (d, midnight),
            "Finish" => (self.finish, self.midnight.1) = (d, midnight),
            _ => {}
        }
    }
}

/// The plan in a `CrossProjectName`: without the task's ID at its end.
fn plan_of(name: &str) -> &str {
    name.rsplit_once('\\').filter(|(_, id)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).map_or(name, |(plan, _)| plan)
}

fn int(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

/// A `LinkLag`: an integer, or a decimal some programs write, rounded (and saturated).
fn lag_tenths(text: &str) -> Option<i64> {
    let t = text.trim();
    t.parse::<i64>().ok().or_else(|| t.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f.round() as i64))
}

/// `n` divided by `d` (positive), rounded half away from zero.
fn div_round(n: i128, d: i128) -> i128 {
    let q = (n.abs() + d / 2) / d.max(1);
    if n < 0 { -q } else { q }
}

fn saturate(n: i128) -> i64 {
    i64::try_from(n).unwrap_or(if n < 0 { i64::MIN } else { i64::MAX })
}

/// An elapsed span of `minutes`, shown in `unit`, as the same number of working `unit`s at
/// `options` (`2ed` is `2d`), rounded to the minute. Not clamped.
pub(crate) fn elapsed_to_working(minutes: i64, unit: DurationUnit, options: &Options) -> i64 {
    saturate(div_round(i128::from(minutes) * i128::from(options.minutes_in(unit.working())), i128::from(options.minutes_in(unit))))
}

/// Something about a task's links that the report mentions, one line per kind. The order is the
/// report's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Note {
    Missing,
    SelfLink,
    Repeated,
    Summary,
    External,
    Loop,
    BadType,
    BadLag,
    LongLag,
}

impl Note {
    const ALL: [Note; 9] =
        [Note::Missing, Note::SelfLink, Note::Repeated, Note::Summary, Note::External, Note::Loop, Note::BadType, Note::BadLag, Note::LongLag];

    fn bit(self) -> u32 {
        1 << (self as u8)
    }

    fn line(self) -> (Outcome, &'static str, &'static str) {
        use Outcome::*;
        const LINKS: &str = "Links (predecessors)";
        match self {
            Note::Missing => (Dropped, LINKS, "a predecessor that isn't a task in the file; that link is dropped"),
            Note::SelfLink => (Dropped, LINKS, "a task can't be its own predecessor; that link is dropped"),
            Note::Repeated => (Dropped, LINKS, "the same predecessor twice; the first link is kept"),
            Note::Summary => (Dropped, LINKS, "a link between a summary task and its own subtask; that link is dropped"),
            Note::External => (Dropped, LINKS, "a predecessor in another project that the file has no row for; that link is dropped"),
            Note::Loop => (Dropped, LINKS, "a link that would close a loop of links; that link is dropped"),
            Note::BadType => (Converted, "Link type", "not one of FF, FS, SF and SS; finish-to-start used"),
            Note::BadLag => (Converted, "Lag", "unreadable; no lag used"),
            Note::LongLag => (Converted, "Lag", "longer than ProjectCraft holds; cut to 100,000 days"),
        }
    }
}

/// Builds each task's links from the file's, by row of `p` (whose outline is settled), with a
/// report line per kind of link dropped or changed. `overflow`
/// links were past [`MAX_FILE_LINKS`] and never kept.
pub(crate) fn links(p: &mut Project, rows: &[FileRow], overflow: usize) -> Vec<ReportLine> {
    let outline = Outline::of(p);
    // The first row with each Unique ID in the file.
    let mut row_of: HashMap<i64, usize> = HashMap::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        if let Some(uid) = r.uid {
            row_of.entry(uid).or_insert(i);
        }
    }
    // The row of each other plan's task, by the plan, when it has only one.
    let mut others: HashMap<&str, Option<usize>> = HashMap::new();
    for (i, (t, _)) in p.tasks.iter().zip(rows).enumerate().filter(|(_, (_, r))| r.external) {
        if let Some(x) = &t.details.external {
            others.entry(&x.plan).and_modify(|row| *row = None).or_insert(Some(i));
        }
    }
    let mut notes = vec![0u32; p.tasks.len()];
    let mut all: Vec<Vec<Link>> = Vec::with_capacity(p.tasks.len());
    for (i, r) in rows.iter().enumerate().take(p.tasks.len()) {
        let mut n = 0u32;
        let mut preds = Vec::new();
        let mut kept = HashSet::new();
        for l in &r.links {
            let mut at = l.pred.and_then(|u| row_of.get(&u)).copied();
            // To another plan's task: its row here, if the file has it.
            if l.cross {
                let external = |j: &usize| rows.get(*j).is_some_and(|r| r.external);
                at = at.filter(external).or_else(|| others.get(plan_of(l.plan.as_deref()?)).copied().flatten());
                if at.is_none() {
                    n |= Note::External.bit();
                    continue;
                }
            }
            let Some((j, pred)) = at.and_then(|j| p.tasks.get(j).map(|t| (j, t.id))) else {
                n |= Note::Missing.bit();
                continue;
            };
            match crate::links::refused(&outline, &kept, j, i, pred) {
                Some(Refused::SelfLink) => n |= Note::SelfLink.bit(),
                Some(Refused::Repeated) => n |= Note::Repeated.bit(),
                Some(Refused::Summary) => n |= Note::Summary.bit(),
                None => {
                    let kind = match l.kind {
                        None | Some(1) => LinkKind::FS,
                        Some(0) => LinkKind::FF,
                        Some(2) => LinkKind::SF,
                        Some(3) => LinkKind::SS,
                        Some(_) => {
                            n |= Note::BadType.bit();
                            LinkKind::FS
                        }
                    };
                    let (lag, lag_unit) = lag(l, &mut n);
                    kept.insert(pred);
                    preds.push(Link { pred, kind, lag, lag_unit });
                }
            }
        }
        all.push(preds);
        if let Some(x) = notes.get_mut(i) {
            *x = n;
        }
    }
    for (t, preds) in p.tasks.iter_mut().zip(all) {
        t.preds = preds.into();
    }
    for i in crate::links::drop_loops(p) {
        if let Some(x) = notes.get_mut(i) {
            *x |= Note::Loop.bit();
        }
    }
    let mut out = Vec::new();
    if overflow > 0 {
        out.push(line(
            Outcome::Dropped,
            "Links (predecessors)",
            &plural(overflow, "link"),
            "the file holds more than 1,000,000 links; the rest are dropped",
        ));
    }
    for note in Note::ALL {
        let named: Vec<usize> = notes.iter().enumerate().filter(|(_, b)| *b & note.bit() != 0).map(|(i, _)| i).collect();
        if !named.is_empty() {
            let (outcome, feature, why) = note.line();
            out.push(line(outcome, feature, &rows_named(&p.tasks, &named), why));
        }
    }
    out
}

/// The lag of link `l` as its unit counts it (clamped), and its unit.
fn lag(l: &FileLink, n: &mut u32) -> (i64, DurationUnit) {
    let tenths = match l.lag {
        None => 0,
        Some(Some(t)) => t,
        Some(None) => {
            *n |= Note::BadLag.bit();
            0
        }
    };
    let (unit, _) = unit_of(l.format);
    // ProjectCraft holds a percentage in tenths.
    let lag = if unit.is_percent() { tenths.saturating_mul(10) } else { saturate(div_round(i128::from(tenths), 10)) };
    if !(-MAX_MINUTES..=MAX_MINUTES).contains(&lag) {
        *n |= Note::LongLag.bit();
    }
    (lag.clamp(-MAX_MINUTES, MAX_MINUTES), unit)
}

/// Whether the file gives any task's Start or Finish.
pub(crate) fn has_dates(rows: &[FileRow]) -> bool {
    rows.iter().any(|r| r.start.is_some() || r.finish.is_some())
}

/// Compares each task's Start and Finish in `s`, the schedule of `p`, with the file's (where the file gives
/// them), a line for each task whose dates differ, up to [`MAX_EACH_LINES`] and a line for the rest.
pub(crate) fn date_lines(p: &Project, rows: &[FileRow], s: &Result<model::Schedule, model::ModelError>) -> Vec<ReportLine> {
    const FEATURE: &str = "Start and finish";
    if !has_dates(rows) {
        return Vec::new();
    }
    let s = match s {
        Ok(s) => s,
        Err(e) => {
            return vec![line(
                Outcome::DatesDiffer,
                FEATURE,
                "Project",
                &format!("ProjectCraft couldn't schedule the project to compare its dates: {e}"),
            )];
        }
    };
    let mut out = Vec::new();
    let mut more = 0usize;
    for (row, (t, r)) in p.tasks.iter().zip(rows).enumerate() {
        let Some(ours) = s.tasks.get(&t.id) else { continue };
        // Project writes midnight as the start of the next day, so that is the end of ours.
        let same = |d: Date, midnight: bool, m: model::Moment| {
            d == m.date || (midnight && m.minute >= model::MINUTES_IN_DAY && m.date.add_days(1) == Some(d))
        };
        let differs =
            r.start.is_some_and(|d| !same(d, r.midnight.0, ours.start_at)) || r.finish.is_some_and(|d| !same(d, r.midnight.1, ours.finish_at));
        if !differs {
            continue;
        }
        if out.len() >= MAX_EACH_LINES {
            more += 1;
            continue;
        }
        let shown = |d: Option<Date>| d.map_or_else(|| "no date".to_owned(), |d| d.to_string());
        out.push(line(
            Outcome::DatesDiffer,
            FEATURE,
            &rows_named(&p.tasks, &[row]),
            &format!("the file has {} to {}; ProjectCraft works out {} to {}", shown(r.start), shown(r.finish), ours.start, ours.finish),
        ));
    }
    if more > 0 {
        out.push(line(Outcome::DatesDiffer, FEATURE, &plural(more, "more task"), "their dates differ from the file's too"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_spans_become_the_same_number_of_working_units() {
        let o = Options::default();
        assert_eq!(elapsed_to_working(2 * 1_440, DurationUnit::ElapsedDays, &o), 2 * 480);
        assert_eq!(elapsed_to_working(-1_440, DurationUnit::ElapsedDays, &o), -480);
        assert_eq!(elapsed_to_working(90, DurationUnit::ElapsedHours, &o), 90);
        assert_eq!(elapsed_to_working(10_080, DurationUnit::ElapsedWeeks, &o), 2_400);
        assert_eq!(elapsed_to_working(30 * 1_440, DurationUnit::ElapsedMonths, &o), 20 * 480);
        let huge = elapsed_to_working(i64::MAX, DurationUnit::ElapsedMonths, &o);
        assert!(huge > 0 && huge < i64::MAX, "no overflow: {huge}");
        assert_eq!(elapsed_to_working(i64::MIN, DurationUnit::ElapsedDays, &o), i64::MIN / 3 - 1, "a third (480 of 1,440), rounded away from zero");
    }

    #[test]
    fn lags_read_as_integers_or_decimals() {
        assert_eq!(lag_tenths(" 4800 "), Some(4800));
        assert_eq!(lag_tenths("4800.4"), Some(4800));
        assert_eq!(lag_tenths("1e400"), None);
        assert_eq!(lag_tenths("NaN"), None);
        assert_eq!(lag_tenths("soon"), None);
        assert_eq!(lag_tenths("-1e30"), Some(i64::MIN));
        assert_eq!(div_round(15, 10), 2);
        assert_eq!(div_round(-15, 10), -2);
        assert_eq!(div_round(14, 10), 1);
    }

    #[test]
    fn links_past_the_cap_are_only_counted() {
        let mut r = FileRow::default();
        let (mut total, mut overflow) = (MAX_FILE_LINKS - 1, 0);
        for _ in 0..3 {
            r.open_link();
            r.close_link(&mut total, &mut overflow);
        }
        assert_eq!((r.links.len(), total, overflow), (1, MAX_FILE_LINKS, 2));
        // A close without an open does nothing.
        r.close_link(&mut total, &mut overflow);
        assert_eq!(overflow, 2);
    }
}
