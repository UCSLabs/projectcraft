//! Duration and lag entry: the text typed into the Duration and Predecessors columns (or given to
//! a command), turned into working minutes, and the unit it was typed in, kept for display.
//!
//! As Microsoft Project (its DurationFormat values m, h, d, w and mo:
//! <https://learn.microsoft.com/en-us/office-project/xml-data-interchange/durationformat-element>),
//! a duration is a number with a unit: `30m`, `4h`, `1.5d`, `2w`, `1mo`; a bare number is days.
//! Days, weeks and months turn into minutes through the project options (hours per day, hours per
//! week, days per month), never through the calendar. A duration is stored in whole minutes, as
//! Project's Task.Duration is a count of minutes
//! (<https://learn.microsoft.com/en-us/office/vba/api/project.task.duration>), together with the
//! unit it was typed in, so `4h` shows as `4h` and `1.5d` as `1.5d`.
//!
//! Rounding: an amount that is not a whole number of minutes (`0.3h` at 8 hours a day is 18 minutes,
//! `1.33d` is 638.4) is rounded to the nearest minute, a half minute away from zero (`2.5m` is 3,
//! `-2.5m` is -3). Integer arithmetic on the decimal digits as typed (the first nine decimals; any
//! after are ignored), so the same text always gives the same minutes. Elapsed units (`ed`, `eh`,
//! …) count calendar time, 24 hours a day and 30 days a month. A percent lag (`50%`) is kept in
//! tenths of a percent and worked out from the predecessor's duration at each schedule.

use serde::{Deserialize, Serialize};

use crate::{MAX_MINUTES, ModelError, Options, days_text};

/// The unit a duration or lag was typed in, kept to show it the same way. Written to the file as
/// Microsoft's short form: `"m"`, `"h"`, `"d"`, `"w"`, `"mo"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum DurationUnit {
    #[serde(rename = "m")]
    Minutes,
    #[serde(rename = "h")]
    Hours,
    /// The default: a bare number, and every duration from before units were kept.
    #[default]
    #[serde(rename = "d")]
    Days,
    #[serde(rename = "w")]
    Weeks,
    #[serde(rename = "mo")]
    Months,
    #[serde(rename = "em")]
    ElapsedMinutes,
    #[serde(rename = "eh")]
    ElapsedHours,
    #[serde(rename = "ed")]
    ElapsedDays,
    #[serde(rename = "ew")]
    ElapsedWeeks,
    #[serde(rename = "emo")]
    ElapsedMonths,
    /// A lag only: a share of the predecessor's duration, in tenths of a percent.
    #[serde(rename = "%")]
    Percent,
    /// The same, counted in calendar time.
    #[serde(rename = "e%")]
    ElapsedPercent,
}

impl DurationUnit {
    /// Those a project's durations and work can be entered in, by name.
    pub const ENTRY: [(DurationUnit, &'static str); 5] = [
        (DurationUnit::Minutes, "Minutes"),
        (DurationUnit::Hours, "Hours"),
        (DurationUnit::Days, "Days"),
        (DurationUnit::Weeks, "Weeks"),
        (DurationUnit::Months, "Months"),
    ];

    /// The name of one of those.
    pub fn entry_name(self) -> &'static str {
        DurationUnit::ENTRY.iter().find(|(u, _)| *u == self).map_or("", |(_, n)| n)
    }

    pub fn from_entry_name(name: &str) -> Result<DurationUnit, ModelError> {
        let found = DurationUnit::ENTRY.iter().find(|(_, n)| n.eq_ignore_ascii_case(name.trim())).map(|(u, _)| *u);
        found.ok_or_else(|| ModelError::Invalid(format!("{:?} is not Minutes, Hours, Days, Weeks or Months", short(name))))
    }

    /// Its short form, as typed, and shown until the project has other labels: `m`, `h`, `d`, `w`, `mo`.
    pub fn suffix(self) -> &'static str {
        match self {
            DurationUnit::Minutes => "m",
            DurationUnit::Hours => "h",
            DurationUnit::Days => "d",
            DurationUnit::Weeks => "w",
            DurationUnit::Months => "mo",
            DurationUnit::ElapsedMinutes => "em",
            DurationUnit::ElapsedHours => "eh",
            DurationUnit::ElapsedDays => "ed",
            DurationUnit::ElapsedWeeks => "ew",
            DurationUnit::ElapsedMonths => "emo",
            DurationUnit::Percent => "%",
            DurationUnit::ElapsedPercent => "e%",
        }
    }

    /// Whether it counts calendar time, nights and days off included, not working time.
    pub fn is_elapsed(self) -> bool {
        self != self.working()
    }

    /// Whether it is a share of a duration, for lags only.
    pub fn is_percent(self) -> bool {
        self.working() == DurationUnit::Percent
    }

    /// The working-time unit of the same name.
    pub fn working(self) -> DurationUnit {
        match self {
            DurationUnit::ElapsedMinutes => DurationUnit::Minutes,
            DurationUnit::ElapsedHours => DurationUnit::Hours,
            DurationUnit::ElapsedDays => DurationUnit::Days,
            DurationUnit::ElapsedWeeks => DurationUnit::Weeks,
            DurationUnit::ElapsedMonths => DurationUnit::Months,
            DurationUnit::ElapsedPercent => DurationUnit::Percent,
            u => u,
        }
    }

    /// The elapsed unit of the same name.
    pub fn elapsed(self) -> DurationUnit {
        match self {
            DurationUnit::Minutes => DurationUnit::ElapsedMinutes,
            DurationUnit::Hours => DurationUnit::ElapsedHours,
            DurationUnit::Days => DurationUnit::ElapsedDays,
            DurationUnit::Weeks => DurationUnit::ElapsedWeeks,
            DurationUnit::Months => DurationUnit::ElapsedMonths,
            DurationUnit::Percent => DurationUnit::ElapsedPercent,
            u => u,
        }
    }

    pub fn is_days(&self) -> bool {
        *self == DurationUnit::Days
    }

    /// The unit a word names: the short form, or Project's longer ones (`hrs`, `days`, `wks`, `mons`).
    pub(crate) fn from_word(w: &str) -> Option<DurationUnit> {
        Some(match w {
            "m" | "min" | "mins" | "minute" | "minutes" => DurationUnit::Minutes,
            "h" | "hr" | "hrs" | "hour" | "hours" => DurationUnit::Hours,
            "" | "d" | "dy" | "dys" | "day" | "days" => DurationUnit::Days,
            "w" | "wk" | "wks" | "week" | "weeks" => DurationUnit::Weeks,
            "mo" | "mon" | "mons" | "month" | "months" => DurationUnit::Months,
            "%" => DurationUnit::Percent,
            // Elapsed: an `e` before the unit.
            _ => {
                return w
                    .strip_prefix('e')
                    .filter(|r| !r.is_empty() && !r.starts_with('e'))
                    .and_then(DurationUnit::from_word)
                    .map(DurationUnit::elapsed);
            }
        })
    }
}

/// How a project labels the units of the durations and work it shows, as Project's "Display options
/// for this project": which of [`UnitLabels::WORDS`] each has, and whether a space goes before it. The
/// longer ones take an `s` where there isn't one of them (`40 hrs`). Any can be typed, whatever these are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UnitLabels {
    pub minutes: u8,
    pub hours: u8,
    pub days: u8,
    pub weeks: u8,
    pub months: u8,
    pub space: bool,
}

impl UnitLabels {
    /// Each unit's labels, the short form first.
    pub const WORDS: [(DurationUnit, [&'static str; 3]); 5] = [
        (DurationUnit::Minutes, ["m", "min", "minute"]),
        (DurationUnit::Hours, ["h", "hr", "hour"]),
        (DurationUnit::Days, ["d", "dy", "day"]),
        (DurationUnit::Weeks, ["w", "wk", "week"]),
        (DurationUnit::Months, ["mo", "mon", "month"]),
    ];

    pub fn is_short(&self) -> bool {
        *self == UnitLabels::default()
    }

    /// Which label each unit has, in the order of [`UnitLabels::WORDS`].
    pub fn each(&mut self) -> [&mut u8; 5] {
        [&mut self.minutes, &mut self.hours, &mut self.days, &mut self.weeks, &mut self.months]
    }

    pub(crate) fn check(mut self) -> Result<(), ModelError> {
        if self.each().iter().any(|i| **i > 2) {
            return Err(ModelError::Invalid("a unit has three labels, 0 to 2".into()));
        }
        Ok(())
    }

    /// `n`, an amount as text, with its unit.
    fn text(mut self, n: &str, unit: DurationUnit) -> String {
        let of = self.each().into_iter().zip(UnitLabels::WORDS).find(|(_, (u, _))| *u == unit.working());
        let (i, word) = of.map_or((0, unit.working().suffix()), |(i, (_, words))| (*i, words.get(usize::from(*i)).copied().unwrap_or(words[0])));
        let e = if unit.is_elapsed() { "e" } else { "" };
        let space = if self.space && !unit.is_percent() { " " } else { "" };
        let s = if i == 0 || matches!(n.trim_start_matches(['+', '-']), "1") { "" } else { "s" };
        format!("{n}{space}{e}{word}{s}")
    }
}

impl Options {
    /// Working minutes in one `unit` at these options: a day is the hours per day, a week the
    /// hours per week, a month the days per month of days. Kept in the options' bounds whatever
    /// they hold, so it is always at least 1.
    pub fn minutes_in(&self, unit: DurationUnit) -> i64 {
        match unit {
            DurationUnit::Minutes | DurationUnit::ElapsedMinutes => 1,
            DurationUnit::Hours | DurationUnit::ElapsedHours => 60,
            DurationUnit::ElapsedDays => 1_440,
            DurationUnit::ElapsedWeeks => 7 * 1_440,
            DurationUnit::ElapsedMonths => 30 * 1_440,
            // Tenths of a percent.
            DurationUnit::Percent | DurationUnit::ElapsedPercent => 10,
            DurationUnit::Days => self.day(),
            DurationUnit::Weeks => i64::from(self.minutes_per_week.clamp(60, crate::working_time::MAX_MINUTES_PER_WEEK)),
            DurationUnit::Months => i64::from(self.days_per_month.clamp(1, crate::working_time::MAX_DAYS_PER_MONTH)) * self.day(),
        }
    }
}

/// Decimals of an amount that count; any after are ignored.
const DECIMALS: u32 = 9;
const SCALE: i128 = 1_000_000_000;

/// Reads `[+|-]number[unit]` (the sign only when `signed`) into working minutes, rounded to the
/// nearest minute (a half away from zero) and clamped to [`MAX_MINUTES`] either way, and its unit.
fn parse_amount(text: &str, options: &Options, signed: bool) -> Option<(i64, DurationUnit)> {
    let t = text.trim().to_ascii_lowercase();
    let (negative, rest) = match t.strip_prefix('-') {
        Some(r) if signed => (true, r),
        _ => (false, if signed { t.strip_prefix('+').unwrap_or(&t) } else { t.as_str() }),
    };
    let rest = rest.trim_start();
    let split = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    let (num, word) = (rest.get(..split).unwrap_or(""), rest.get(split..).unwrap_or("").trim());
    let unit = if word.is_empty() { options.duration_unit } else { DurationUnit::from_word(word)? };
    let (whole, frac) = num.split_once('.').unwrap_or((num, ""));
    if (whole.is_empty() && frac.is_empty()) || frac.contains('.') {
        return None;
    }
    // Past 15 digits the amount is far over the cap in any unit: clamp.
    let whole = if whole.len() > 15 { 1_000_000_000_000_000 } else { whole.parse::<i128>().unwrap_or(0) };
    let frac: i128 = frac.bytes().chain(std::iter::repeat(b'0')).take(DECIMALS as usize).fold(0, |n, b| n * 10 + i128::from(b - b'0'));
    let scaled = (whole * SCALE + frac) * i128::from(options.minutes_in(unit));
    let minutes = ((scaled + SCALE / 2) / SCALE).min(i128::from(MAX_MINUTES));
    let minutes = i64::try_from(minutes).unwrap_or(MAX_MINUTES);
    Some((if negative { -minutes } else { minutes }, unit))
}

/// Parses a duration such as `3`, `1.5d`, `4h`, `30m`, `2 w` or `1MO` into working minutes at the
/// project's `options` (rounded to the minute, clamped to [`MAX_MINUTES`]) and the unit it was
/// typed in. A bare number is in the unit durations are entered in, days unless changed. Negative ones and percentages are refused.
pub fn parse_duration(text: &str, options: &Options) -> Result<(i64, DurationUnit), ModelError> {
    parse_amount(text, options, false).filter(|(_, u)| !u.is_percent()).ok_or_else(|| {
        let why = "use a number with m, h, d, w or mo, such as 30m, 4h, 1.5d, 2w or 1mo; an e before the unit counts calendar time, such as 2ed";
        ModelError::Invalid(format!("not a duration: {:?} ({why})", short(text)))
    })
}

/// [`parse_duration`] for an amount that is always working time: elapsed units are refused.
pub fn parse_working_duration(text: &str, options: &Options) -> Result<(i64, DurationUnit), ModelError> {
    parse_duration(text, options).and_then(|(m, u)| {
        if u.is_elapsed() {
            return Err(ModelError::Invalid(format!("{:?} is elapsed time: use working time here, in m, h, d, w or mo", short(text))));
        }
        Ok((m, u))
    })
}

/// A duration's text without the `?` that marks it as an estimate (`3d?`), and whether it had one.
pub fn split_estimate(text: &str) -> (&str, bool) {
    let t = text.trim();
    t.strip_suffix('?').map_or((t, false), |t| (t.trim_end(), true))
}

/// Reads work as the Work column takes it, into working minutes: in the unit work is entered in, hours
/// unless changed, when none is given
/// (`20`, `7.5`), otherwise as a duration (`30m`, `2d`, `1w`). Clamped as a duration is.
pub fn parse_work(text: &str, options: &Options) -> Result<i64, ModelError> {
    let t = text.trim();
    let bare = !t.is_empty() && t.chars().all(|c| c.is_ascii_digit() || c == '.');
    let read = if bare { parse_amount(&format!("{t}{}", options.work_unit.suffix()), options, false) } else { parse_amount(t, options, false) };
    read.filter(|(_, u)| !u.is_elapsed() && !u.is_percent()).map(|(m, _)| m).ok_or_else(|| {
        ModelError::Invalid(format!("not an amount of work: {:?} (use hours, such as 20 or 7.5, or a unit: 30m, 4h, 2d, 1w)", short(text)))
    })
}

/// Parses a lag such as `+2`, `-1d`, `+4h`, `+1.5d` or `+30m` (a bare number as in [`parse_duration`]; the sign is
/// optional), into signed minutes and the unit typed; a percent lag (`+50%`) into tenths of a percent.
pub fn parse_lag(text: &str, options: &Options) -> Result<(i64, DurationUnit), ModelError> {
    parse_amount(text, options, true).ok_or_else(|| {
        let why = "a lag is a number with m, h, d, w, mo or %, such as +2, -1d, +4h, +2ed (elapsed) or +50% of the predecessor's duration";
        ModelError::Invalid(format!("not a lag: {:?} ({why})", short(text)))
    })
}

fn short(text: &str) -> String {
    text.trim().chars().take(40).collect()
}

/// A duration as the Duration column shows it: in the unit it was typed in, to at most two
/// decimals, with the project's label for it (`4h`, `1.5d`, `2w`, or `2 wks`).
pub fn duration_text(minutes: i64, unit: DurationUnit, options: &Options) -> String {
    options.labels.text(&days_text(minutes, options.minutes_in(unit)), unit)
}

/// A task's levelling delay, in days, elapsed ones if that is how it counts.
pub(crate) fn leveling_delay_text(t: &crate::Task, options: &Options) -> String {
    duration_text(t.leveling_delay, if t.leveling_elapsed { DurationUnit::ElapsedDays } else { DurationUnit::Days }, options)
}

/// A lag as the Predecessors column shows it: signed, in its unit, days without a suffix (`+2`,
/// `-1.5`, `+4h`); empty for none.
pub fn lag_text(minutes: i64, unit: DurationUnit, options: &Options) -> String {
    if minutes == 0 {
        return String::new();
    }
    let n = days_text(minutes, options.minutes_in(unit));
    let sign = if n.starts_with('-') { "" } else { "+" };
    // A bare number is only days where durations are entered in them.
    if unit.is_days() && options.duration_unit.is_days() && options.labels.is_short() {
        return format!("{sign}{n}");
    }
    options.labels.text(&format!("{sign}{n}"), unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_DAYS;

    const O: Options = Options {
        minutes_per_day: 480,
        minutes_per_week: 2400,
        days_per_month: 20,
        task_type: crate::TaskType::FixedUnits,
        effort_driven: false,
        manual: false,
        estimated: false,
        units_format: crate::UnitsFormat::Percentage,
        duration_unit: DurationUnit::Days,
        work_unit: DurationUnit::Hours,
        labels: UnitLabels { minutes: 0, hours: 0, days: 0, weeks: 0, months: 0, space: false },
        earned_baseline: 0,
        earned_physical: false,
        critical_slack: 0,
        multiple_critical: false,
        soft_constraints: false,
        autolink: false,
        new_on_today: false,
        spelling: crate::PlanSpelling::Automatic,
        standard_rate: 0,
        overtime_rate: 0,
        fixed_cost_accrual: crate::AccrueAt::Prorated,
        status_moves: crate::StatusMoves { completed_back: false, remaining_back: false, remaining_forward: false, completed_forward: false },
        whole_in_progress: false,
        actual_costs: crate::ActualCosts { by_hand: false, spread_cost: false, spread_percent: false },
        periods: crate::Periods { week_start: 0, fiscal_month: 1, fiscal_by_start: false },
    };
    use DurationUnit::*;

    #[test]
    fn a_bare_number_is_in_the_unit_the_project_enters() {
        let o = Options { duration_unit: DurationUnit::Hours, work_unit: DurationUnit::Days, ..O };
        assert_eq!(parse_duration("3", &o).unwrap(), (180, DurationUnit::Hours));
        assert_eq!(parse_duration("3d", &o).unwrap(), (1_440, DurationUnit::Days));
        assert_eq!((parse_work("2", &o).unwrap(), parse_work("2h", &o).unwrap()), (960, 120));
        // A lag reads back as it is written, whatever is entered.
        for (options, days, hours) in [(O, "+2", "+2h"), (o, "+2d", "+2h")] {
            for (text, unit) in [(days, DurationUnit::Days), (hours, DurationUnit::Hours)] {
                let (m, u) = parse_lag(text, &options).unwrap();
                assert_eq!((u, lag_text(m, u, &options).as_str()), (unit, text));
            }
        }
        assert_eq!(DurationUnit::from_entry_name(" weeks").unwrap().entry_name(), "Weeks");
        assert!(DurationUnit::from_entry_name("elapsed days").is_err());
        assert!(Options { work_unit: DurationUnit::ElapsedDays, ..O }.check().is_err());
    }

    /// Every label of every unit reads back as the amount it shows, one or many.
    #[test]
    fn units_are_labelled_as_the_project_says() {
        let long = UnitLabels { minutes: 1, hours: 1, days: 2, weeks: 1, months: 1, space: true };
        let o = Options { labels: long, ..O };
        let shown = |m, u| duration_text(m, u, &o);
        assert_eq!([shown(2_400, Hours), shown(480, Days), shown(720, Days), shown(0, Days)], ["40 hrs", "1 day", "1.5 days", "0 days"]);
        assert_eq!([shown(2_880, ElapsedDays), lag_text(-480, Days, &o), lag_text(500, Percent, &o)], ["2 edays", "-1 day", "+50%"]);
        for i in 0..3 {
            for space in [false, true] {
                let o = Options { labels: UnitLabels { minutes: i, hours: i, days: i, weeks: i, months: i, space }, ..O };
                for (unit, _) in DurationUnit::ENTRY {
                    for (n, unit) in [(1, unit), (3, unit), (2, unit.elapsed())] {
                        let m = n * o.minutes_in(unit);
                        assert_eq!(parse_duration(&duration_text(m, unit, &o), &o).unwrap(), (m, unit));
                        assert_eq!(parse_lag(&lag_text(-m, unit, &o), &o).unwrap(), (-m, unit));
                    }
                }
            }
        }
        let odd = Options { labels: UnitLabels { hours: 9, ..long }, ..O };
        assert!(odd.check().is_err());
        assert_eq!(duration_text(120, Hours, &odd), "2 hs", "a bad file is still shown");
    }

    #[test]
    fn units_become_working_minutes() {
        for (s, m, u) in [
            ("3", 3 * 480, Days),
            ("3d", 1440, Days),
            ("2w", 2 * 2400, Weeks),
            ("1mo", 20 * 480, Months),
            (" 4 D ", 4 * 480, Days),
            ("2 W", 4800, Weeks),
            ("0d", 0, Days),
            ("5 days", 2400, Days),
            ("1 week", 2400, Weeks),
            ("4h", 240, Hours),
            ("30m", 30, Minutes),
            ("1.5d", 720, Days),
            (".5d", 240, Days),
            ("2.25h", 135, Hours),
            ("90 mins", 90, Minutes),
            ("1.5", 720, Days),
            ("0.5mo", 10 * 480, Months),
        ] {
            assert_eq!(parse_duration(s, &O), Ok((m, u)), "{s}");
        }
    }

    #[test]
    fn days_weeks_and_months_follow_the_project_options() {
        let o = Options { minutes_per_day: 450, minutes_per_week: 37 * 60 + 30, days_per_month: 21, ..O };
        assert_eq!(parse_duration("1d", &o), Ok((450, Days)));
        assert_eq!(parse_duration("1w", &o), Ok((2250, Weeks)));
        assert_eq!(parse_duration("1mo", &o), Ok((21 * 450, Months)));
        assert_eq!(parse_duration("1h", &o), Ok((60, Hours)), "hours never change");
    }

    #[test]
    fn part_minutes_round_to_the_nearest_half_away_from_zero() {
        assert_eq!(parse_duration("2.5m", &O), Ok((3, Minutes)));
        assert_eq!(parse_duration("2.4999m", &O), Ok((2, Minutes)));
        assert_eq!(parse_duration("0.3h", &O), Ok((18, Hours)));
        assert_eq!(parse_duration("1.33d", &O), Ok((638, Days)), "638.4");
        assert_eq!(parse_duration("0.001h", &O), Ok((0, Hours)), "under half a minute is none");
        assert_eq!(parse_lag("-2.5m", &O), Ok((-3, Minutes)));
        assert_eq!(parse_duration("1.0000000001m", &O), Ok((1, Minutes)), "past nine decimals is ignored");
    }

    #[test]
    fn clamps_to_max_minutes() {
        assert_eq!(parse_duration("100000000w", &O).unwrap().0, MAX_MINUTES);
        assert_eq!(parse_duration("99999999999999999999999d", &O).unwrap().0, MAX_MINUTES);
        assert_eq!(parse_duration(&format!("{}mo", i64::MAX), &O).unwrap().0, MAX_MINUTES);
        assert_eq!(parse_lag(&format!("-{}.5h", u64::MAX), &O).unwrap().0, -MAX_MINUTES);
        assert_eq!(parse_duration(&format!("{MAX_DAYS}d"), &O).unwrap().0, MAX_DAYS * 480);
    }

    #[test]
    fn elapsed_and_percent_amounts() {
        for (s, m, u) in
            [("3ed", 3 * 1_440, ElapsedDays), ("1 ew", 10_080, ElapsedWeeks), ("2emo", 60 * 1_440, ElapsedMonths), ("4ehrs", 240, ElapsedHours)]
        {
            assert_eq!(parse_duration(s, &O).unwrap(), (m, u), "{s}");
            assert_eq!(parse_lag(s, &O).unwrap(), (m, u), "{s}");
            assert!(parse_work(s, &O).is_err() && parse_working_duration(s, &O).is_err(), "{s}");
        }
        assert_eq!(duration_text(4_320, ElapsedDays, &O), "3ed");
        assert_eq!((parse_lag("-12.5%", &O).unwrap(), lag_text(-125, Percent, &O)), ((-125, Percent), "-12.5%".to_owned()));
        assert!(parse_duration("50%", &O).is_err() && parse_work("50%", &O).is_err());
        for s in ["e", "3e", "3eed", "3e e d"] {
            assert!(parse_duration(s, &O).is_err(), "{s}");
        }
    }

    #[test]
    fn junk_is_refused() {
        for s in ["", "d", "w", "-3d", "+3d", "1.5.1d", ".d", "3x", "3 d d", "abc", "3d4", "1,5d", "1e3d", "--1"] {
            assert!(parse_duration(s, &O).is_err(), "{s}");
        }
        for s in ["", "+", "-", "x", "--1", "+-1", "1.2.3"] {
            assert!(parse_lag(s, &O).is_err(), "{s}");
        }
        assert_eq!(parse_lag("-1d", &O), Ok((-480, Days)));
        assert_eq!(parse_lag(" + 4h", &O), Ok((240, Hours)));
    }

    #[test]
    fn display_keeps_the_unit_typed() {
        for (s, shown) in
            [("4h", "4h"), ("1.5d", "1.5d"), ("30m", "30m"), ("2w", "2w"), ("1mo", "1mo"), ("3", "3d"), ("1.333d", "1.33d"), ("0.5h", "0.5h")]
        {
            let (m, u) = parse_duration(s, &O).unwrap();
            assert_eq!(duration_text(m, u, &O), shown, "{s}");
        }
        assert_eq!(lag_text(0, Hours, &O), "");
        assert_eq!(lag_text(960, Days, &O), "+2");
        assert_eq!(lag_text(-720, Days, &O), "-1.5");
        assert_eq!(lag_text(240, Hours, &O), "+4h");
        assert_eq!(lag_text(-30, Minutes, &O), "-30m");
        // Hours per day changed after entry: a day count shows at the new hours, hours stay hours.
        let six = Options { minutes_per_day: 360, ..O };
        assert_eq!(duration_text(720, Days, &six), "2d");
        assert_eq!(duration_text(240, Hours, &six), "4h");
    }

    proptest::proptest! {
        #[test]
        fn parsing_never_panics(s in "\\PC{0,40}", day in 0u32..2000, week in 0u32..20000, month in 0u32..40) {
            let o = Options { minutes_per_day: day, minutes_per_week: week, days_per_month: month, ..O };
            if let Ok((m, u)) = parse_duration(&s, &o) {
                proptest::prop_assert!((0..=MAX_MINUTES).contains(&m));
                let _ = duration_text(m, u, &o);
            }
            if let Ok((m, u)) = parse_lag(&s, &o) {
                proptest::prop_assert!((-MAX_MINUTES..=MAX_MINUTES).contains(&m));
                let _ = lag_text(m, u, &o);
            }
        }

        #[test]
        fn numbers_with_units_parse(n in 0i64..1_000_000, cents in 0i64..100, unit in "(m|h|d|w|mo|M|H|D|W|MO| d| h| mo)?") {
            let u = DurationUnit::from_word(unit.trim().to_ascii_lowercase().as_str()).unwrap();
            let per = O.minutes_in(u);
            // n.cents units, rounded half up, in integer arithmetic.
            let want = ((n * 100 + cents) * per * 2 + 100) / 200;
            proptest::prop_assert_eq!(parse_duration(&format!("{n}.{cents:02}{unit}"), &O), Ok((want.min(MAX_MINUTES), u)));
        }

        #[test]
        fn shown_text_reads_back_to_the_same_unit(m in 0i64..10_000_000, k in 0usize..5) {
            let u = [Minutes, Hours, Days, Weeks, Months][k];
            let (back, unit) = parse_duration(&duration_text(m, u, &O), &O).unwrap();
            proptest::prop_assert_eq!(unit, u);
            // Two decimals of the unit: within half a hundredth of it.
            proptest::prop_assert!((back - m).abs() * 200 <= O.minutes_in(u) + 200);
        }
    }
}
