//! Named calendar exceptions and work weeks: rules covering many days, as Microsoft Project's
//! Change Working Time dialog has them. An exception runs from a date to a date, every day or by
//! a recurrence (weekly, monthly, yearly); a work week gives some weekdays other working times
//! between two dates.
//!
//! A calendar keeps its rules and the days they work out to ([`Rules`]); everything that reads a
//! calendar reads only the days. On a day, a single day set by hand comes first, then the latest
//! exception covering it, then a work week, then the weekday.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Date, MAX_EXCEPTIONS, ModelError, WorkingTime, check_working_times};

/// Most named exceptions, and most work weeks, one calendar holds.
pub const MAX_RULES: usize = 1_000;
/// Most days looked at while working out one calendar's rules, so a hostile file ends quickly.
pub const MAX_RULE_STEPS: u64 = 2_000_000;
/// Longest exception or work week name, in characters.
const MAX_NAME: usize = 255;

/// The first and last dates a rule covers, Microsoft Project's own limits.
pub fn rule_dates() -> (Date, Date) {
    (Date::from_ymd(1984, 1, 1).unwrap_or(Date::EPOCH), Date::from_ymd(2149, 12, 31).unwrap_or(Date::EPOCH))
}

/// Which day of a month a "first Monday" or "last weekday" recurrence means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Nth {
    First,
    Second,
    Third,
    Fourth,
    Last,
}

/// What an [`Nth`] counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DayItem {
    Day,
    /// Monday to Friday.
    Weekday,
    /// Saturday and Sunday.
    WeekendDay,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl DayItem {
    fn is(self, d: Date) -> bool {
        let w = d.weekday();
        match self {
            DayItem::Day => true,
            DayItem::Weekday => w < 5,
            DayItem::WeekendDay => w >= 5,
            DayItem::Monday => w == 0,
            DayItem::Tuesday => w == 1,
            DayItem::Wednesday => w == 2,
            DayItem::Thursday => w == 3,
            DayItem::Friday => w == 4,
            DayItem::Saturday => w == 5,
            DayItem::Sunday => w == 6,
        }
    }
}

fn one() -> u32 {
    1
}

fn is_one(n: &u32) -> bool {
    *n == 1
}

/// How an exception repeats between its start and its finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Recurrence {
    /// Every `every` days.
    Daily {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        every: u32,
    },
    /// On these weekdays (Monday first) every `every` weeks. `week_start` is the day the weeks
    /// are counted from (0 Monday … 6 Sunday), which matters only when `every` is more than 1.
    Weekly {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        every: u32,
        days: [bool; 7],
        #[serde(default)]
        week_start: u8,
    },
    /// On a day of the month every `every` months. A month without it is skipped.
    MonthlyDay {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        every: u32,
        day: u32,
    },
    /// On, say, the last Friday, every `every` months.
    MonthlyNth {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        every: u32,
        nth: Nth,
        item: DayItem,
    },
    /// On a date each year (`month` 1 to 12).
    YearlyDay { month: u32, day: u32 },
    /// On, say, the first Monday of May each year (`month` 1 to 12).
    YearlyNth { month: u32, nth: Nth, item: DayItem },
}

impl Default for Recurrence {
    fn default() -> Self {
        Recurrence::Daily { every: 1 }
    }
}

impl Recurrence {
    fn is_every_day(&self) -> bool {
        *self == Recurrence::default()
    }

    fn check(&self) -> Result<(), ModelError> {
        let bad = |what: &str| Err(ModelError::Invalid(format!("an exception's recurrence needs {what}")));
        let (every, month, day) = match *self {
            Recurrence::Daily { every } | Recurrence::MonthlyNth { every, .. } => (every, 1, 1),
            Recurrence::Weekly { every, days, week_start } => {
                if !days.contains(&true) || week_start > 6 {
                    return bad("at least one weekday");
                }
                (every, 1, 1)
            }
            Recurrence::MonthlyDay { every, day } => (every, 1, day),
            Recurrence::YearlyDay { month, day } => (1, month, day),
            Recurrence::YearlyNth { month, .. } => (1, month, 1),
        };
        if every == 0 {
            return bad("to repeat every 1 or more");
        }
        if !(1..=12).contains(&month) {
            return bad("a month from 1 to 12");
        }
        if !(1..=31).contains(&day) {
            return bad("a day of the month from 1 to 31");
        }
        Ok(())
    }
}

/// A named exception: the days from `start` to `finish` its recurrence picks have these working
/// times (none: non-working).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalendarException {
    pub name: String,
    pub start: Date,
    pub finish: Date,
    /// Ends after this many occurrences, if that is before `finish`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<u32>,
    #[serde(default, skip_serializing_if = "Recurrence::is_every_day")]
    pub recurrence: Recurrence,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<WorkingTime>,
}

/// A named work week: from `start` to `finish`, weekdays (Monday first) with times of their own
/// (empty: non-working); `None` keeps the calendar's default week.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkWeek {
    pub name: String,
    pub start: Date,
    pub finish: Date,
    pub week: [Option<Vec<WorkingTime>>; 7],
}

fn check_span(name: &str, start: Date, finish: Date) -> Result<(), ModelError> {
    if name.is_empty() || name.trim() != name || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ModelError::Invalid(format!("a named exception or work week needs a name of up to {MAX_NAME} characters")));
    }
    let (first, last) = rule_dates();
    if start < first || finish > last {
        return Err(ModelError::Invalid(format!("dates must be between {first} and {last}")));
    }
    if finish < start {
        return Err(ModelError::Invalid(format!("the finish ({finish}) is before the start ({start})")));
    }
    Ok(())
}

impl CalendarException {
    pub fn check(&self) -> Result<(), ModelError> {
        check_span(&self.name, self.start, self.finish)?;
        if self.occurrences == Some(0) {
            return Err(ModelError::Invalid("an exception occurs at least once".into()));
        }
        self.recurrence.check()?;
        check_working_times(&self.times)
    }

    /// At most how many days it covers, without working them out.
    pub fn most_days(&self) -> u64 {
        let every = match self.recurrence {
            Recurrence::Daily { every } => u64::from(every.max(1)),
            Recurrence::Weekly { .. } => 1,
            Recurrence::MonthlyDay { .. } | Recurrence::MonthlyNth { .. } => 28,
            Recurrence::YearlyDay { .. } | Recurrence::YearlyNth { .. } => 365,
        };
        let span = u64::try_from(self.finish.days_since(self.start)).unwrap_or(0) / every + 1;
        self.occurrences.map_or(span, |n| span.min(u64::from(n)))
    }

    /// Its days, in order. Every day looked at counts in `steps`, against [`MAX_RULE_STEPS`].
    pub fn days(&self, steps: &mut u64) -> Result<Vec<Date>, ModelError> {
        self.check()?;
        let limit = self.occurrences.and_then(|n| usize::try_from(n).ok()).unwrap_or(usize::MAX);
        let mut out = Vec::new();
        // Adds a day; false ends the walk.
        let mut add = |d: Date| {
            if d > self.finish || out.len() >= limit {
                return false;
            }
            if d >= self.start {
                out.push(d);
            }
            true
        };
        match self.recurrence {
            Recurrence::Daily { every } => {
                let mut next = Some(self.start);
                while let Some(d) = next {
                    step(steps, 1)?;
                    if !add(d) {
                        break;
                    }
                    next = d.add_days(i64::from(every));
                }
            }
            Recurrence::Weekly { every, days, week_start } => {
                let back = (i64::from(self.start.weekday()) - i64::from(week_start)).rem_euclid(7);
                let mut week = self.start.add_days(-back);
                'weeks: while let Some(w) = week.filter(|w| *w <= self.finish) {
                    step(steps, 7)?;
                    for d in (0..7).filter_map(|k| w.add_days(k)) {
                        if days.get(usize::from(d.weekday())) == Some(&true) && !add(d) {
                            break 'weeks;
                        }
                    }
                    week = w.add_days(i64::from(every) * 7);
                }
            }
            Recurrence::MonthlyDay { .. } | Recurrence::MonthlyNth { .. } | Recurrence::YearlyDay { .. } | Recurrence::YearlyNth { .. } => {
                let (y, m, _) = self.start.ymd();
                let year = i64::from(y) * 12;
                // Months are counted from year 0.
                let (mut index, every) = match self.recurrence {
                    Recurrence::MonthlyDay { every, .. } | Recurrence::MonthlyNth { every, .. } => (year + i64::from(m) - 1, i64::from(every)),
                    Recurrence::YearlyDay { month, .. } | Recurrence::YearlyNth { month, .. } => (year + i64::from(month) - 1, 12),
                    _ => return Ok(out),
                };
                // The series steps from its first occurrence on or after the start.
                let mut started = false;
                while let Some(first) = month_day(index, 1).filter(|d| *d <= self.finish) {
                    step(steps, 31)?;
                    let day = match self.recurrence {
                        Recurrence::MonthlyDay { day, .. } | Recurrence::YearlyDay { day, .. } => month_day(index, day),
                        Recurrence::MonthlyNth { nth, item, .. } | Recurrence::YearlyNth { nth, item, .. } => nth_day(first, nth, item),
                        _ => None,
                    };
                    if day.is_some_and(|d| !add(d)) {
                        break;
                    }
                    started |= day.is_some_and(|d| d >= self.start);
                    let monthly = matches!(self.recurrence, Recurrence::MonthlyDay { .. } | Recurrence::MonthlyNth { .. });
                    index += if monthly && !started { 1 } else { every };
                }
            }
        }
        Ok(out)
    }
}

fn step(steps: &mut u64, n: u64) -> Result<(), ModelError> {
    *steps = steps.saturating_add(n);
    if *steps > MAX_RULE_STEPS {
        return Err(ModelError::Invalid("the calendar's exceptions and work weeks cover too many days".into()));
    }
    Ok(())
}

/// Day `day` of month `index` (months since year 0), if the month has it.
fn month_day(index: i64, day: u32) -> Option<Date> {
    Date::from_ymd(i32::try_from(index.div_euclid(12)).ok()?, u32::try_from(index.rem_euclid(12) + 1).ok()?, day)
}

/// The `nth` day of the month starting on `first` that is an `item`.
fn nth_day(first: Date, nth: Nth, item: DayItem) -> Option<Date> {
    let (y, m, _) = first.ymd();
    let mut fits = (1..=31).filter_map(|n| Date::from_ymd(y, m, n)).filter(|d| item.is(*d));
    match nth {
        Nth::First => fits.next(),
        Nth::Second => fits.nth(1),
        Nth::Third => fits.nth(2),
        Nth::Fourth => fits.nth(3),
        Nth::Last => fits.next_back(),
    }
}

impl WorkWeek {
    /// At most how many days it covers.
    pub fn most_days(&self) -> u64 {
        u64::try_from(self.finish.days_since(self.start)).unwrap_or(0).saturating_add(1)
    }

    pub fn check(&self) -> Result<(), ModelError> {
        check_span(&self.name, self.start, self.finish)?;
        self.week.iter().flatten().try_for_each(|t| check_working_times(t))
    }

    /// Its days with times of their own.
    fn days(&self, steps: &mut u64) -> Result<Vec<(Date, &Vec<WorkingTime>)>, ModelError> {
        self.check()?;
        let mut out = Vec::new();
        for d in (0..=self.finish.days_since(self.start)).filter_map(|n| self.start.add_days(n)) {
            step(steps, 1)?;
            if let Some(Some(t)) = self.week.get(usize::from(d.weekday())) {
                out.push((d, t));
            }
        }
        Ok(out)
    }
}

/// Where a calendar's day comes from when it isn't a single day set by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaySource {
    /// `exceptions[i]`.
    Exception(usize),
    /// `work_weeks[i]`.
    WorkWeek(usize),
}

/// A calendar's named exceptions (in order: a later one wins) and work weeks, and the days they
/// decide.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rules {
    exceptions: Vec<CalendarException>,
    work_weeks: Vec<WorkWeek>,
    days: BTreeMap<Date, DaySource>,
}

/// A calendar's days that differ from its week: what [`Rules`] writes the days it decides to.
pub(crate) trait Days {
    fn has(&self, d: Date) -> bool;
    fn count(&self) -> usize;
    fn put(&mut self, d: Date, times: &[WorkingTime]);
    fn take(&mut self, d: Date);
}

impl Rules {
    pub fn exceptions(&self) -> &[CalendarException] {
        &self.exceptions
    }

    pub fn work_weeks(&self) -> &[WorkWeek] {
        &self.work_weeks
    }

    pub fn is_empty(&self) -> bool {
        self.exceptions.is_empty() && self.work_weeks.is_empty()
    }

    /// The rule deciding `d`; `None` for a single day set by hand and for a plain weekday.
    pub fn source(&self, d: Date) -> Option<DaySource> {
        self.days.get(&d).copied()
    }

    /// `d` was set, or cleared, by hand: no rule decides it now.
    pub(crate) fn release(&mut self, d: Date) {
        self.days.remove(&d);
    }

    /// Replaces the rules and works their days out again on `days`. An exception that is new or
    /// changed also takes the single days it covers (`taking`: its index), being the later one.
    /// On an error neither changes.
    pub(crate) fn set(
        &mut self,
        days: &mut impl Days,
        exceptions: Vec<CalendarException>,
        work_weeks: Vec<WorkWeek>,
        taking: Option<usize>,
    ) -> Result<(), ModelError> {
        if exceptions.len() > MAX_RULES || work_weeks.len() > MAX_RULES {
            return Err(ModelError::Invalid(format!("a calendar holds at most {MAX_RULES} named exceptions and {MAX_RULES} work weeks")));
        }
        let mut spans: Vec<(Date, Date)> = work_weeks.iter().map(|w| (w.start, w.finish)).collect();
        spans.sort();
        if let Some([_, b]) = spans.windows(2).find(|p| matches!(p, [a, b] if b.0 <= a.1)) {
            return Err(ModelError::Invalid(format!("work weeks can't overlap: two cover {}", b.0)));
        }
        let mut steps = 0;
        let mut now: BTreeMap<Date, (DaySource, &[WorkingTime])> = BTreeMap::new();
        for (i, w) in work_weeks.iter().enumerate() {
            now.extend(w.days(&mut steps)?.into_iter().map(|(d, t)| (d, (DaySource::WorkWeek(i), t.as_slice()))));
        }
        let mut taken = Vec::new();
        for (i, e) in exceptions.iter().enumerate() {
            let each = e.days(&mut steps)?;
            now.extend(each.iter().map(|d| (*d, (DaySource::Exception(i), e.times.as_slice()))));
            if taking == Some(i) {
                taken = each;
            }
        }
        let by_hand = |days: &_, d: Date| Days::has(days, d) && !self.days.contains_key(&d);
        let hand_taken = taken.iter().filter(|d| by_hand(days, **d)).count();
        let left: usize = now.keys().filter(|d| by_hand(days, **d)).count().saturating_sub(hand_taken);
        let total = days.count().saturating_sub(self.days.len()).saturating_sub(hand_taken).saturating_add(now.len()).saturating_sub(left);
        if total > MAX_EXCEPTIONS {
            return Err(ModelError::Invalid(format!("a calendar holds at most {MAX_EXCEPTIONS} exception days")));
        }
        for d in taken.iter().chain(self.days.keys()) {
            days.take(*d);
        }
        now.retain(|d, _| !days.has(*d));
        for (d, (_, t)) in &now {
            days.put(*d, t);
        }
        self.days = now.into_iter().map(|(d, (s, _))| (d, s)).collect();
        self.exceptions = exceptions;
        self.work_weeks = work_weeks;
        Ok(())
    }

    /// Works `d` out again from the rules, after the single day on it was removed.
    pub(crate) fn restore(&mut self, days: &mut impl Days, d: Date) -> Result<(), ModelError> {
        if self.is_empty() {
            return Ok(());
        }
        let (e, w) = (self.exceptions.clone(), self.work_weeks.clone());
        days.take(d);
        self.set(days, e, w, None)
    }

    /// Why a day can't be removed by itself, when a rule decides it.
    pub(crate) fn refuse_removing(&self, d: Date) -> Result<(), ModelError> {
        let (what, name) = match self.source(d) {
            None => return Ok(()),
            Some(DaySource::Exception(i)) => ("exception", self.exceptions.get(i).map(|e| e.name.as_str())),
            Some(DaySource::WorkWeek(i)) => ("work week", self.work_weeks.get(i).map(|w| w.name.as_str())),
        };
        Err(ModelError::Invalid(format!("{d} is part of the {what} \"{}\": change or remove that", name.unwrap_or_default())))
    }
}

/// What a calendar offers for its rules, the same for a base calendar and a resource's.
macro_rules! rule_edits {
    () => {
        /// The named exceptions and work weeks.
        pub fn rules(&self) -> &crate::calendar_rules::Rules {
            &self.rules
        }

        /// Adds an exception after the others, so it wins on the days it covers.
        pub fn add_rule(&mut self, e: crate::CalendarException) -> Result<(), ModelError> {
            let mut all = self.rules.exceptions().to_vec();
            all.push(e);
            let last = all.len() - 1;
            self.set_rules(all, self.rules.work_weeks().to_vec(), Some(last))
        }

        /// Replaces exception `i`, in its place.
        pub fn change_rule(&mut self, i: usize, e: crate::CalendarException) -> Result<(), ModelError> {
            let mut all = self.rules.exceptions().to_vec();
            *all.get_mut(i).ok_or_else(|| ModelError::Invalid(format!("there is no exception {}", i.saturating_add(1))))? = e;
            self.set_rules(all, self.rules.work_weeks().to_vec(), Some(i))
        }

        /// Removes exception `i`; its days follow what is left.
        pub fn remove_rule(&mut self, i: usize) -> Result<(), ModelError> {
            let mut all = self.rules.exceptions().to_vec();
            if i >= all.len() {
                return Err(ModelError::Invalid(format!("there is no exception {}", i.saturating_add(1))));
            }
            all.remove(i);
            self.set_rules(all, self.rules.work_weeks().to_vec(), None)
        }

        /// Sets the work weeks, refused when two overlap.
        pub fn set_work_weeks(&mut self, weeks: Vec<crate::WorkWeek>) -> Result<(), ModelError> {
            self.set_rules(self.rules.exceptions().to_vec(), weeks, None)
        }

        /// Sets the exceptions and work weeks together, as a file has them: single days set by
        /// hand still come first.
        pub fn set_rules(
            &mut self,
            exceptions: Vec<crate::CalendarException>,
            weeks: Vec<crate::WorkWeek>,
            taking: Option<usize>,
        ) -> Result<(), ModelError> {
            let mut rules = std::mem::take(&mut self.rules);
            let done = rules.set(self, exceptions, weeks, taking);
            self.rules = rules;
            done
        }
    };
}
pub(crate) use rule_edits;

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{Calendar, ResourceCalendar, parse_working_time};

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn rule(name: &str, start: &str, finish: &str, recurrence: Recurrence) -> CalendarException {
        CalendarException { name: name.into(), start: d(start), finish: d(finish), occurrences: None, recurrence, times: vec![] }
    }

    fn days(e: &CalendarException) -> Vec<String> {
        e.days(&mut 0).unwrap().iter().map(Date::to_string).collect()
    }

    #[test]
    fn each_recurrence_picks_its_days() {
        let pick = |start, finish, r| days(&rule("Rule", start, finish, r));
        assert_eq!(pick("2026-12-24", "2026-12-26", Recurrence::default()), ["2026-12-24", "2026-12-25", "2026-12-26"]);
        assert_eq!(pick("2026-03-02", "2026-03-07", Recurrence::Daily { every: 2 }), ["2026-03-02", "2026-03-04", "2026-03-06"]);
        // Tuesdays and Thursdays every second week, weeks from Sunday.
        let r = Recurrence::Weekly { every: 2, days: [false, true, false, true, false, false, false], week_start: 6 };
        assert_eq!(pick("2026-03-02", "2026-03-22", r), ["2026-03-03", "2026-03-05", "2026-03-17", "2026-03-19"]);
        // The 31st: months without one are skipped.
        assert_eq!(pick("2026-01-01", "2026-05-31", Recurrence::MonthlyDay { every: 1, day: 31 }), ["2026-01-31", "2026-03-31", "2026-05-31"]);
        // Every second month, from the first 15th on or after the start.
        assert_eq!(pick("2026-01-20", "2026-06-30", Recurrence::MonthlyDay { every: 2, day: 15 }), ["2026-02-15", "2026-04-15", "2026-06-15"]);
        let r = Recurrence::MonthlyNth { every: 1, nth: Nth::Last, item: DayItem::Friday };
        assert_eq!(pick("2026-03-01", "2026-04-30", r), ["2026-03-27", "2026-04-24"]);
        let r = Recurrence::MonthlyNth { every: 1, nth: Nth::First, item: DayItem::Weekday };
        assert_eq!(pick("2026-08-01", "2026-08-31", r), ["2026-08-03"], "1 August 2026 is a Saturday");
        assert_eq!(pick("2026-06-01", "2028-06-01", Recurrence::YearlyDay { month: 12, day: 25 }), ["2026-12-25", "2027-12-25"]);
        assert_eq!(pick("2026-01-01", "2032-12-31", Recurrence::YearlyDay { month: 2, day: 29 }), ["2028-02-29", "2032-02-29"]);
        let r = Recurrence::YearlyNth { month: 5, nth: Nth::First, item: DayItem::Monday };
        assert_eq!(pick("2026-01-01", "2027-12-31", r), ["2026-05-04", "2027-05-03"]);
        let e = CalendarException { occurrences: Some(2), ..rule("Rule", "2026-03-02", "2149-12-31", Recurrence::default()) };
        assert_eq!(days(&e), ["2026-03-02", "2026-03-03"]);
    }

    #[test]
    fn the_latest_exception_wins_then_a_work_week_then_the_weekday() {
        let mut c = Calendar::default();
        let early = vec![parse_working_time("6:00-14:00").unwrap()];
        let week = WorkWeek {
            name: "Early shift".into(),
            start: d("2026-03-02"),
            finish: d("2026-03-08"),
            week: [Some(early.clone()), Some(early.clone()), None, None, Some(vec![]), None, None],
        };
        c.set_work_weeks(vec![week.clone()]).unwrap();
        assert_eq!(c.times_on(d("2026-03-02")), early);
        assert_eq!(c.minutes_on(d("2026-03-04")), 480, "Wednesday keeps the default week");
        assert!(!c.is_workday(d("2026-03-06")));
        assert_eq!(c.minutes_on(d("2026-03-09")), 480);

        c.add_rule(rule("Shutdown", "2026-03-02", "2026-03-03", Recurrence::default())).unwrap();
        assert!(!c.is_workday(d("2026-03-02")));
        c.add_rule(CalendarException { times: early.clone(), ..rule("Catch up", "2026-03-03", "2026-03-03", Recurrence::default()) }).unwrap();
        assert!(c.is_workday(d("2026-03-03")), "the later exception wins");

        // A day set by hand wins, and removing it gives the rule back.
        c.add_exception(d("2026-03-02"), true).unwrap();
        assert!(c.is_workday(d("2026-03-02")));
        c.remove_exception(d("2026-03-02")).unwrap();
        assert!(!c.is_workday(d("2026-03-02")));
        let e = c.remove_exception(d("2026-03-02")).unwrap_err().to_string();
        assert!(e.contains("Shutdown"), "{e}");

        // Saved and loaded, it is the same calendar.
        assert_eq!(Calendar::try_from(crate::CalendarFile::from(c.clone())).unwrap(), c);

        c.remove_rule(0).unwrap();
        assert_eq!(c.times_on(d("2026-03-02")), early);
        c.remove_rule(0).unwrap();
        c.set_work_weeks(vec![]).unwrap();
        assert_eq!(c, Calendar::default());
        assert!(c.set_work_weeks(vec![week.clone(), week]).is_err(), "work weeks can't overlap");
        assert_eq!(c, Calendar::default(), "a refused edit changes nothing");
    }

    #[test]
    fn a_resource_calendar_has_rules_too() {
        let mut c = ResourceCalendar::default();
        c.add_rule(rule("Leave", "2026-03-02", "2026-03-06", Recurrence::default())).unwrap();
        assert_eq!(c.exceptions.len(), 5);
        let back = ResourceCalendar::try_from(crate::resource_calendar::ResourceCalendarFile::from(c.clone())).unwrap();
        assert_eq!(back, c);
        c.remove_rule(0).unwrap();
        assert!(c.is_empty());
    }

    #[test]
    fn hostile_rules_are_refused_quickly() {
        let mut c = Calendar::default();
        let long = |r| rule("Rule", "1984-01-01", "2149-12-31", r);
        for e in [
            rule("Rule", "2026-03-02", "2026-03-01", Recurrence::default()),
            rule("Rule", "1983-12-31", "2026-03-01", Recurrence::default()),
            rule("Rule", "2026-03-02", "2150-01-01", Recurrence::default()),
            rule("", "2026-03-02", "2026-03-02", Recurrence::default()),
            rule(&"x".repeat(300), "2026-03-02", "2026-03-02", Recurrence::default()),
            long(Recurrence::Daily { every: 0 }),
            long(Recurrence::Weekly { every: 1, days: [false; 7], week_start: 0 }),
            long(Recurrence::Weekly { every: 1, days: [true; 7], week_start: 7 }),
            long(Recurrence::MonthlyDay { every: 1, day: 32 }),
            long(Recurrence::YearlyDay { month: 13, day: 1 }),
            CalendarException { occurrences: Some(0), ..long(Recurrence::default()) },
        ] {
            assert!(c.add_rule(e.clone()).is_err(), "{e:?}");
        }
        for r in [
            Recurrence::Daily { every: u32::MAX },
            Recurrence::Weekly { every: u32::MAX, days: [true; 7], week_start: 6 },
            Recurrence::MonthlyDay { every: u32::MAX, day: 31 },
        ] {
            c.add_rule(long(r)).unwrap();
        }
        let many = vec![long(Recurrence::default()); MAX_RULES];
        assert!(c.set_rules(many, vec![], None).is_err(), "too many days to look at");
        assert_eq!(c.rules().exceptions().len(), 3);
    }

    fn any_rule() -> impl Strategy<Value = CalendarException> {
        let every = 1u32..5;
        let recurrence = prop_oneof![
            every.clone().prop_map(|every| Recurrence::Daily { every }),
            (every.clone(), 1u8..128, 0u8..7).prop_map(|(every, mask, week_start)| Recurrence::Weekly {
                every,
                days: std::array::from_fn(|i| mask & (1 << i) != 0),
                week_start
            }),
            (every, 1u32..32).prop_map(|(every, day)| Recurrence::MonthlyDay { every, day }),
        ];
        (0i64..300, 0i64..200, recurrence, any::<bool>()).prop_map(|(from, len, recurrence, works)| CalendarException {
            name: "Rule".into(),
            start: d("2026-01-01").add_days(from).unwrap(),
            finish: d("2026-01-01").add_days(from + len).unwrap(),
            occurrences: None,
            recurrence,
            times: if works { vec![parse_working_time("9:00-13:00").unwrap()] } else { vec![] },
        })
    }

    proptest! {
        /// The rules' days, worked out by layers here, are the calendar's; and the quick count of
        /// working minutes is the day-by-day one.
        #[test]
        fn a_calendar_with_rules_counts_as_it_does_day_by_day(rules in prop::collection::vec(any_rule(), 0..5), hand in prop::collection::vec(0i64..500, 0..5)) {
            let mut c = Calendar::default();
            let mut want: BTreeMap<Date, bool> = BTreeMap::new();
            for (i, e) in rules.iter().enumerate() {
                c.add_rule(e.clone()).unwrap();
                want.extend(e.days(&mut 0).unwrap().into_iter().map(|d| (d, !e.times.is_empty())));
                if let Some(n) = hand.get(i) {
                    let day = d("2026-01-01").add_days(*n).unwrap();
                    c.add_exception(day, true).unwrap();
                    want.insert(day, true);
                }
            }
            prop_assert_eq!(&c.exceptions, &want);
            let (from, to) = (d("2025-12-01"), d("2027-08-01"));
            let slow: i64 = (0..to.days_since(from)).map(|n| c.minutes_on(from.add_days(n).unwrap())).sum();
            prop_assert_eq!(c.minutes_between(from, to), slow);
            let back = Calendar::try_from(crate::CalendarFile::from(c.clone())).unwrap();
            prop_assert_eq!(back, c);
        }
    }
}
