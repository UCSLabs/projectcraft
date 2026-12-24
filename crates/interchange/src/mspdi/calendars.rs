//! The file's calendars: its base calendars (the project calendar is the one it names), each
//! with its working week, exceptions and work weeks, and the resources' own on top of them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use projectcraft_model::{
    self as model, BaseCalendar, CalendarException, CalendarId, Date, DayItem, Nth, Project, Recurrence, ResourceCalendar, WorkWeek, WorkingTime,
};

use super::resources::BuiltCalendar;
use super::{
    FileCalendar, FileException, FileProject, MAX_STORED_EXCEPTIONS, NAMED_IN_LINE, WEEKDAY_NAMES, capped, clock, day_times, line, named_list,
    plural, rows_named, thousands, week, weekday_index,
};
use crate::{Outcome, ReportLine};

/// What a calendar's exceptions and work weeks come to: single days, and rules.
#[derive(Default)]
struct Built {
    days: BTreeMap<Date, Vec<WorkingTime>>,
    rules: Vec<CalendarException>,
    weeks: Vec<WorkWeek>,
}

impl FileProject {
    /// The index of the project calendar among the calendars read.
    fn project_calendar(&self) -> Option<usize> {
        let uid = self.fields.calendar_uid;
        self.calendars.iter().position(|c| c.uid.is_some() && c.uid == uid)
    }

    /// Sets the project's base calendars and returns their IDs by the file's UIDs. `steps` is the
    /// days looked at so far for the whole file's exceptions.
    pub(super) fn base_calendars(&self, p: &mut Project, steps: &mut u64, lines: &mut Vec<ReportLine>) -> HashMap<i64, CalendarId> {
        let project = self.project_calendar();
        let mut ids: HashMap<i64, CalendarId> = HashMap::new();
        let mut taken: HashSet<CalendarId> = HashSet::new();
        let mut names: HashSet<String> = HashSet::new();
        let largest = self.calendars.iter().filter(|c| c.base).filter_map(|c| usable(c.uid)).map(|c| c.0).max().unwrap_or(0);
        let mut next = largest.saturating_add(1).max(1);
        let mut left_out = 0usize;
        if project.is_none() {
            lines.push(line(
                Outcome::Converted,
                "Project calendar",
                "Project",
                "the file names no project calendar it holds; the Standard week is used (Monday to Friday, 8:00–12:00 and 13:00–17:00)",
            ));
            p.calendar_id = CalendarId(next);
            next = next.saturating_add(1);
            taken.insert(p.calendar_id);
        }
        // The project calendar first, so it keeps its ID and name.
        let order = project.into_iter().chain((0..self.calendars.len()).filter(|i| Some(*i) != project));
        for i in order {
            let Some(cal) = self.calendars.get(i).filter(|c| c.base || Some(i) == project) else { continue };
            if cal.uid.is_some_and(|u| ids.contains_key(&u)) {
                continue;
            }
            if Some(i) != project && p.calendars.len() >= model::MAX_CALENDARS {
                left_out += 1;
                continue;
            }
            let id = usable(cal.uid).filter(|id| !taken.contains(id)).unwrap_or_else(|| {
                next = next.saturating_add(1);
                CalendarId(next.saturating_sub(1))
            });
            taken.insert(id);
            if let Some(uid) = cal.uid {
                ids.insert(uid, id);
            }
            let name = free_name(cal.name.as_deref().unwrap_or("Calendar"), &mut names);
            let is_project = Some(i) == project;
            let mut found = Vec::new();
            let mut c = week(cal, &mut found);
            let built = self.rules_of(cal, steps, &mut found);
            for (d, t) in built.days {
                // Checked and counted already.
                let _ = c.set_exception(d, t);
            }
            if c.set_rules(built.rules, built.weeks, None).is_err() {
                found.push(too_long());
            }
            // Another base calendar's lines say whose they are.
            lines
                .extend(found.into_iter().map(|l| if is_project { l } else { line(l.outcome, &l.feature, &format!("{name}: {}", l.place), &l.why) }));
            if is_project {
                (p.calendar, p.calendar_name, p.calendar_id) = (c, name, id);
            } else {
                p.calendars.push(BaseCalendar { id, name, calendar: c, from: None });
            }
        }
        if project.is_none() {
            p.calendar_name = free_name(&p.calendar_name, &mut names);
        }
        if left_out > 0 {
            let why = format!("a project holds at most {} calendars besides its own", thousands(model::MAX_CALENDARS));
            lines.push(line(Outcome::Dropped, "Base calendars", &plural(left_out, "calendar"), &why));
        }
        ids
    }

    /// Gives each task the calendar the file does. `on` is each task's calendar and whether it
    /// ignores its resources', by row.
    pub(super) fn task_calendars(p: &mut Project, on: &[(Option<i64>, bool)], ids: &HashMap<i64, CalendarId>, lines: &mut Vec<ReportLine>) {
        let mut missing: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for (row, (t, (uid, ignore))) in p.tasks.iter_mut().zip(on).enumerate() {
            let Some(uid) = uid else { continue };
            match ids.get(uid) {
                Some(id) => (t.calendar, t.ignore_resource_calendar) = (Some(*id), *ignore),
                // By UID; only the first few are named.
                None => missing.entry(*uid).or_default().push(row),
            }
        }
        let each = missing.iter().map(|(uid, rows)| {
            line(
                Outcome::Dropped,
                "Task calendar",
                &format!("UID {uid}, not in the file: {}", rows_named(&p.tasks, rows)),
                "these tasks are scheduled without a calendar of their own",
            )
        });
        lines.extend(capped(each.collect(), "Task calendar"));
    }

    /// A line for each resource calendar no resource uses.
    pub(super) fn unused_calendars(&self, resources: &BTreeSet<i64>) -> Vec<ReportLine> {
        let project = self.project_calendar();
        let unused = self.calendars.iter().enumerate().filter(|(i, c)| Some(*i) != project && !c.base);
        let unused = unused.filter(|(_, c)| !c.uid.is_some_and(|u| resources.contains(&u))).map(|(_, c)| {
            let label = match c.uid {
                Some(uid) => format!("{} (UID {uid})", c.name.as_deref().unwrap_or("Calendar")),
                None => c.name.clone().unwrap_or_else(|| "A calendar".into()),
            };
            line(Outcome::Dropped, "Resource calendars", &label, "no resource uses this calendar")
        });
        capped(unused.collect(), "Resource calendars")
    }

    /// Each calendar the resources name, by UID: the resource's own on the base calendar it names.
    pub(super) fn resource_calendars(
        &self,
        p: &Project,
        wanted: &BTreeSet<i64>,
        ids: &HashMap<i64, CalendarId>,
        steps: &mut u64,
    ) -> BTreeMap<i64, BuiltCalendar> {
        let mut out = BTreeMap::new();
        // A resource may name a base calendar itself.
        for uid in wanted {
            if let Some(id) = ids.get(uid) {
                out.insert(*uid, BuiltCalendar { base: Some(*id).filter(|b| *b != p.calendar_id), ..BuiltCalendar::default() });
            }
        }
        for c in self.calendars.iter().filter(|c| !c.base && c.uid.is_some_and(|u| wanted.contains(&u))) {
            let Some(uid) = c.uid else { continue };
            if out.contains_key(&uid) {
                continue;
            }
            let base_id = c.base_uid.and_then(|b| ids.get(&b)).copied().filter(|b| *b != p.calendar_id);
            let base = base_id.and_then(|b| p.base_calendar(b).ok()).unwrap_or(&p.calendar);
            let mut built = BuiltCalendar { base: base_id, ..BuiltCalendar::default() };
            let mut week: [Option<Vec<WorkingTime>>; 7] = Default::default();
            for d in &c.week {
                let Some(i) = weekday_index(d) else { continue };
                match (day_times(d), week.get_mut(i)) {
                    (Some(times), Some(slot)) => *slot = Some(times),
                    _ => built.lines.push(line(
                        Outcome::Converted,
                        "Working times",
                        WEEKDAY_NAMES.get(i).copied().unwrap_or("A weekday"),
                        "unreadable, overlapping or out of order; the day follows the base calendar",
                    )),
                }
            }
            // A weekday the same as the base's follows it, so a later change there reaches it.
            for (i, day) in week.iter_mut().enumerate() {
                if day.as_deref().is_some_and(|t| t == base.weekday_times(i)) {
                    *day = None;
                }
            }
            let rules = self.rules_of(c, steps, &mut built.lines);
            let mut calendar = ResourceCalendar::new(week, rules.days);
            if calendar.set_rules(rules.rules, rules.weeks, None).is_err() {
                built.lines.push(too_long());
            }
            built.calendar = calendar;
            out.insert(uid, built);
        }
        out
    }

    /// A calendar's exceptions and work weeks, with report lines for those dropped. In file
    /// order, a later exception wins on a shared day. An exception without a name on consecutive
    /// days is kept as those days.
    fn rules_of(&self, cal: &FileCalendar, steps: &mut u64, lines: &mut Vec<ReportLine>) -> Built {
        let week_start = self.fields.week_start.filter(|d| (0..7).contains(d)).unwrap_or(0);
        // Newer files write each exception twice, as an Exception and as a DayType 0 WeekDay.
        let each = if cal.exceptions.is_empty() { &cal.old_exceptions } else { &cal.exceptions };
        let mut out = Built::default();
        let mut ruled: BTreeSet<Date> = BTreeSet::new();
        let (mut unreadable, mut unreadable_count, mut unnamed) = (Vec::new(), 0usize, 0usize);
        let mut stopped = None;
        for (n, e) in each.iter().enumerate() {
            let Some(times) = exception_times(e) else {
                note(&mut unreadable, &mut unreadable_count, e, n);
                continue;
            };
            let single = e.name.is_empty() && matches!(e.kind, None | Some(1 | 7 | 9)) && e.period.unwrap_or(1) <= 1;
            let found =
                if single { plain_days(e, steps) } else { rule(e, times.clone(), week_start).and_then(|r| r.days(steps).ok().map(|d| (d, Some(r)))) };
            let Some((days, rule)) = found else {
                if *steps > MAX_STEPS {
                    stopped = Some((false, each.len() - n));
                    break;
                }
                note(&mut unreadable, &mut unreadable_count, e, n);
                continue;
            };
            let room = model::MAX_EXCEPTIONS.saturating_sub(out.days.len()).saturating_sub(ruled.len());
            let rule = rule.filter(|_| {
                let named = out.rules.len() < model::MAX_RULES;
                unnamed += usize::from(!named);
                named
            });
            let new = days.iter().filter(|d| !out.days.contains_key(d) && !ruled.contains(d)).count();
            match rule {
                Some(r) if new <= room => {
                    for d in &days {
                        out.days.remove(d);
                    }
                    ruled.extend(days);
                    out.rules.push(r);
                }
                // The days that fit.
                _ => {
                    let mut left = room;
                    for d in days {
                        if !out.days.contains_key(&d) && !ruled.contains(&d) {
                            if left == 0 {
                                break;
                            }
                            left -= 1;
                        }
                        out.days.insert(d, times.clone());
                    }
                    if new > room {
                        stopped = Some((true, each.len() - n));
                        break;
                    }
                }
            }
        }
        if unreadable_count > 0 {
            lines.push(line(
                Outcome::Dropped,
                "Calendar exceptions",
                &named_list(unreadable, unreadable_count, "more exception"),
                "their dates, recurrence or working times can't be read; those days follow the working week",
            ));
        }
        if unnamed > 0 {
            let why =
                format!("a calendar holds at most {} named exceptions; the days of the rest are kept, not their names", thousands(model::MAX_RULES));
            lines.push(line(Outcome::Converted, "Calendar exceptions", &plural(unnamed, "exception"), &why));
        }
        match stopped {
            Some((true, left)) => lines.push(line(
                Outcome::Dropped,
                "Calendar exceptions",
                &plural(left, "exception"),
                &format!(
                    "a calendar holds at most {} exception days; the days after that are dropped and follow the working week",
                    thousands(model::MAX_EXCEPTIONS)
                ),
            )),
            Some((false, left)) => lines.push(line(
                Outcome::Dropped,
                "Calendar exceptions",
                &plural(left, "exception"),
                "these recurring exceptions run too long to work out; their days follow the working week",
            )),
            None => {}
        }
        if cal.overflow > 0 {
            lines.push(line(
                Outcome::Dropped,
                "Calendar exceptions",
                &plural(cal.overflow, "exception"),
                &format!("the file holds more than {} exceptions; the rest are dropped", thousands(MAX_STORED_EXCEPTIONS)),
            ));
        }
        self.work_weeks_of(cal, &mut out, steps, lines);
        out
    }

    fn work_weeks_of(&self, cal: &FileCalendar, out: &mut Built, steps: &mut u64, lines: &mut Vec<ReportLine>) {
        let (_, last) = model::rule_dates();
        let mut dropped = Vec::new();
        for (n, w) in cal.work_weeks.iter().enumerate() {
            let name = rule_name(&w.name, "Work week");
            let mut days: [Option<Vec<WorkingTime>>; 7] = Default::default();
            let mut readable = true;
            for d in &w.week {
                if let Some(slot) = weekday_index(d).and_then(|i| days.get_mut(i)) {
                    *slot = day_times(d);
                    readable &= slot.is_some();
                }
            }
            let built = w.from.zip(w.to).map(|(start, finish)| WorkWeek { name: name.clone(), start, finish: finish.min(last), week: days });
            let fits = built.filter(|b| {
                *steps = steps.saturating_add(b.most_days());
                let apart = out.weeks.iter().all(|o| o.finish < b.start || b.finish < o.start);
                readable && b.check().is_ok() && apart && n < model::MAX_RULES && *steps <= MAX_STEPS
            });
            match fits {
                Some(b) => out.weeks.push(b),
                None => dropped.push(name),
            }
        }
        if !dropped.is_empty() {
            let count = dropped.len();
            lines.push(line(
                Outcome::Dropped,
                "Work weeks",
                &named_list(dropped, count, "more work week"),
                "their dates or working times can't be read, they overlap another, or there are too many; the default week is used then",
            ));
        }
    }
}

/// Days looked at while working out the whole file's exceptions and work weeks. Keeps a hostile
/// file quick.
const MAX_STEPS: u64 = 2_000_000;

fn too_long() -> ReportLine {
    line(
        Outcome::Dropped,
        "Calendar exceptions",
        "All named exceptions and work weeks",
        "they cover more days than a calendar holds; those days follow the working week",
    )
}

fn note(names: &mut Vec<String>, count: &mut usize, e: &FileException, n: usize) {
    *count += 1;
    if names.len() < NAMED_IN_LINE {
        names.push(if e.name.is_empty() { format!("Exception {}", n + 1) } else { e.name.clone() });
    }
}

fn usable(uid: Option<i64>) -> Option<CalendarId> {
    uid.and_then(|u| u32::try_from(u).ok()).filter(|u| *u >= 1 && *u < u32::MAX / 2).map(CalendarId)
}

/// A name of its own for a calendar, as the model holds them.
fn free_name(name: &str, taken: &mut HashSet<String>) -> String {
    let base = rule_name(name, "Calendar");
    let mut out = base.clone();
    let mut n = 2usize;
    // Bounded: each calendar before it can take at most one suffix.
    while !taken.insert(out.to_lowercase()) {
        let suffix = format!(" ({n})");
        let room = 255usize.saturating_sub(suffix.len());
        out = format!("{}{suffix}", base.chars().take(room).collect::<String>().trim_end());
        n += 1;
    }
    out
}

/// A name without control characters, `or` when that leaves none.
fn rule_name(name: &str, or: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(255).collect();
    let name = name.trim();
    if name.is_empty() { or.into() } else { name.into() }
}

/// The working times an exception gives its days (none: non-working), or `None` if unreadable.
/// `DayWorking` missing means working when the exception has working times.
fn exception_times(e: &FileException) -> Option<Vec<WorkingTime>> {
    if !e.working.unwrap_or(!e.times.is_empty()) {
        return Some(Vec::new());
    }
    if e.times.is_empty() {
        return Some(model::DEFAULT_WORKING_TIMES.to_vec());
    }
    e.times
        .iter()
        .map(|(from, to)| WorkingTime::new(clock(from, false)?, clock(to, true)?).ok())
        .collect::<Option<Vec<_>>>()
        .filter(|t| model::check_working_times(t).is_ok())
}

/// How many times an exception occurs, when that is what ends it.
fn occurrences(e: &FileException) -> Option<u32> {
    e.occurrences.filter(|n| e.by_occurrences && *n >= 1).map(|n| u32::try_from(n).unwrap_or(u32::MAX))
}

/// The days of an exception on consecutive days, up to one more than a calendar holds.
fn plain_days(e: &FileException, steps: &mut u64) -> Option<(Vec<Date>, Option<CalendarException>)> {
    let from = e.from?;
    let most = occurrences(e).map_or(i64::MAX, i64::from);
    let span = match e.to {
        Some(to) => to.days_since(from).checked_add(1)?,
        None if most < i64::MAX => most,
        None => 1,
    };
    if span < 1 {
        return None;
    }
    let n = span.min(most).min(i64::try_from(model::MAX_EXCEPTIONS).unwrap_or(i64::MAX).saturating_add(1));
    *steps = steps.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    if *steps > MAX_STEPS {
        return None;
    }
    Some(((0..n).map_while(|k| from.add_days(k)).collect(), None))
}

/// An exception as a rule: daily (types 1, 7 and 9), weekly (6 and 8), monthly (4, 5) or yearly
/// (2, 3). `week_start` is the file's first day of the week (0 Sunday).
fn rule(e: &FileException, times: Vec<WorkingTime>, week_start: i64) -> Option<CalendarException> {
    let start = e.from?;
    let (_, last) = model::rule_dates();
    let occurrences = occurrences(e);
    let every = u32::try_from(e.period.filter(|p| *p >= 1).unwrap_or(1)).unwrap_or(u32::MAX);
    let small = |n: Option<i64>| n.and_then(|n| u32::try_from(n).ok());
    let day = small(e.month_day);
    let month = small(e.month).and_then(|m| m.checked_add(1));
    let nth = || {
        let all = [Nth::First, Nth::Second, Nth::Third, Nth::Fourth, Nth::Last];
        e.month_position.and_then(|p| usize::try_from(p).ok()).and_then(|p| all.get(p)).copied()
    };
    let item = || e.month_item.and_then(|i| usize::try_from(i).ok()).and_then(|i| ITEMS.get(i)).copied();
    let recurrence = match e.kind {
        None | Some(1 | 7 | 9) => Recurrence::Daily { every },
        Some(6 | 8) => {
            // Bit 0 is Sunday; `weekday` 0 is Monday.
            let mask = e.days_of_week.unwrap_or(1 << ((i64::from(start.weekday()) + 1) % 7));
            if !(1..=127).contains(&mask) {
                return None;
            }
            // Which day weeks start on matters only when some are skipped.
            let week_start = if every == 1 { 6 } else { u8::try_from((week_start + 6) % 7).ok()? };
            Recurrence::Weekly { every, days: std::array::from_fn(|i| mask & (1 << ((i + 1) % 7)) != 0), week_start }
        }
        Some(2) => Recurrence::YearlyDay { month: month?, day: day? },
        Some(3) => Recurrence::YearlyNth { month: month?, nth: nth()?, item: item()? },
        Some(4) => Recurrence::MonthlyDay { every, day: day? },
        Some(5) => Recurrence::MonthlyNth { every, nth: nth()?, item: item()? },
        Some(_) => return None,
    };
    // Entered by occurrences without an end: as far as they go.
    let finish = e.to.or(occurrences.map(|_| last)).unwrap_or(start);
    if finish < start {
        return None;
    }
    let e = CalendarException { name: rule_name(&e.name, "Exception"), start, finish: finish.min(last), occurrences, recurrence, times };
    e.check().is_ok().then_some(e)
}

/// `MonthItem` codes, in order.
pub(crate) const ITEMS: [DayItem; 10] = [
    DayItem::Day,
    DayItem::Weekday,
    DayItem::WeekendDay,
    DayItem::Sunday,
    DayItem::Monday,
    DayItem::Tuesday,
    DayItem::Wednesday,
    DayItem::Thursday,
    DayItem::Friday,
    DayItem::Saturday,
];
