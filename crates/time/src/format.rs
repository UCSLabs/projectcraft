//! How a date is shown to a person, and read back. Files and commands keep `YYYY-MM-DD`.

use crate::Date;

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// The ways a date is shown, each with its year, so that what is shown can be typed back.
// lean: no years left out and no week numbers, as Project also has; they need the year guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateFormat {
    /// `2026-11-04`
    #[default]
    Iso,
    /// `04/11/2026`
    Day,
    /// `04/11/26`
    DayShort,
    /// `Wed 04/11/26`
    WeekdayDay,
    /// `4 Nov 2026`
    DayMonth,
    /// `Wed 4 Nov 2026`
    WeekdayDayMonth,
    /// `4 November 2026`
    DayLongMonth,
    /// `11/04/2026`
    Month,
    /// `11/04/26`
    MonthShort,
    /// `Wed 11/04/26`
    WeekdayMonth,
    /// `Nov 4, 2026`
    MonthDay,
    /// `Wed Nov 4, 2026`
    WeekdayMonthDay,
    /// `November 4, 2026`
    LongMonthDay,
}

impl DateFormat {
    /// Each with the name it is saved under.
    pub const ALL: [(DateFormat, &'static str); 13] = [
        (DateFormat::Iso, "iso"),
        (DateFormat::Day, "day"),
        (DateFormat::DayShort, "day-short"),
        (DateFormat::WeekdayDay, "weekday-day"),
        (DateFormat::DayMonth, "day-month"),
        (DateFormat::WeekdayDayMonth, "weekday-day-month"),
        (DateFormat::DayLongMonth, "day-long-month"),
        (DateFormat::Month, "month"),
        (DateFormat::MonthShort, "month-short"),
        (DateFormat::WeekdayMonth, "weekday-month"),
        (DateFormat::MonthDay, "month-day"),
        (DateFormat::WeekdayMonthDay, "weekday-month-day"),
        (DateFormat::LongMonthDay, "long-month-day"),
    ];

    pub fn key(self) -> &'static str {
        DateFormat::ALL.iter().find(|(f, _)| *f == self).map_or("iso", |(_, k)| k)
    }

    pub fn from_key(key: &str) -> Option<DateFormat> {
        DateFormat::ALL.iter().find(|(_, k)| *k == key.trim()).map(|(f, _)| *f)
    }

    fn month_first(self) -> bool {
        use DateFormat::*;
        matches!(self, Month | MonthShort | WeekdayMonth | MonthDay | WeekdayMonthDay | LongMonthDay)
    }

    /// `date` as this shows it.
    pub fn text(self, date: Date) -> String {
        let (y, m, d) = date.ymd();
        let long = MONTHS.get(m.saturating_sub(1) as usize).copied().unwrap_or_default();
        let (month, weekday) = (cut(long), cut(DAYS.get(usize::from(date.weekday())).copied().unwrap_or_default()));
        // Two digits only where they read back as the same year.
        let short = if (1950..2050).contains(&y) { format!("{:02}", y % 100) } else { format!("{y:04}") };
        match self {
            DateFormat::Iso => date.to_string(),
            DateFormat::Day => format!("{d:02}/{m:02}/{y:04}"),
            DateFormat::DayShort => format!("{d:02}/{m:02}/{short}"),
            DateFormat::WeekdayDay => format!("{weekday} {d:02}/{m:02}/{short}"),
            DateFormat::DayMonth => format!("{d} {month} {y:04}"),
            DateFormat::WeekdayDayMonth => format!("{weekday} {d} {month} {y:04}"),
            DateFormat::DayLongMonth => format!("{d} {long} {y:04}"),
            DateFormat::Month => format!("{m:02}/{d:02}/{y:04}"),
            DateFormat::MonthShort => format!("{m:02}/{d:02}/{short}"),
            DateFormat::WeekdayMonth => format!("{weekday} {m:02}/{d:02}/{short}"),
            DateFormat::MonthDay => format!("{month} {d}, {y:04}"),
            DateFormat::WeekdayMonthDay => format!("{weekday} {month} {d}, {y:04}"),
            DateFormat::LongMonthDay => format!("{long} {d}, {y:04}"),
        }
    }

    /// A typed date: `YYYY-MM-DD` always, a named month in any order, or numbers in this format's
    /// order (none in [`DateFormat::Iso`], where which is the month can't be told). A weekday in
    /// front is passed over. A two-digit year is 1950 to 2049.
    pub fn read(self, text: &str) -> Option<Date> {
        let text = text.trim();
        if let Ok(d) = text.parse() {
            return Some(d);
        }
        let mut parts: Vec<&str> = text.split(|c: char| c.is_whitespace() || "/.-,".contains(c)).filter(|p| !p.is_empty()).take(5).collect();
        if parts.len() == 4 && parts.first().is_some_and(|p| named(&DAYS, p).is_some()) {
            parts.remove(0);
        }
        let &[a, b, c] = parts.as_slice() else { return None };
        let year = |t: &str| -> Option<i32> {
            let n: i32 = t.parse().ok()?;
            match t.len() {
                2 if n < 50 => Some(2000 + n),
                2 => Some(1900 + n),
                4 => Some(n),
                _ => None,
            }
        };
        let (y, m, d) = match (named(&MONTHS, a), named(&MONTHS, b)) {
            (Some(m), _) => (year(c)?, m, b.parse().ok()?),
            (_, Some(m)) => (year(c)?, m, a.parse().ok()?),
            _ if self == DateFormat::Iso => return None,
            _ if self.month_first() => (year(c)?, a.parse().ok()?, b.parse().ok()?),
            _ => (year(c)?, b.parse().ok()?, a.parse().ok()?),
        };
        Date::from_ymd(y, m, d)
    }

    /// `text` with a date written `YYYY-MM-DD` as this shows it; any other text as it is.
    pub fn restyle(self, text: String) -> String {
        match text.parse() {
            Ok(d) if self != DateFormat::Iso => self.text(d),
            _ => text,
        }
    }

    /// [`DateFormat::restyle`] for the value of a group's heading, `Finish: 2026-11-04`.
    pub fn heading(self, title: &str) -> String {
        title.rsplit_once(": ").map_or_else(|| title.to_owned(), |(field, value)| format!("{field}: {}", self.restyle(value.to_owned())))
    }
}

fn cut(name: &str) -> &str {
    name.get(..3).unwrap_or(name)
}

/// The 1-based place of the name `text` is, or is the start of (three letters or more), in any case.
fn named(names: &[&str], text: &str) -> Option<u32> {
    let is = |n: &&str| text.len() >= 3 && n.get(..text.len()).is_some_and(|s| s.eq_ignore_ascii_case(text));
    names.iter().position(is).and_then(|i| u32::try_from(i + 1).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_shown_reads_back() {
        let ends = [(1, 1, 1), (1949, 12, 31), (1950, 1, 1), (2026, 11, 4), (2026, 5, 31), (2049, 12, 31), (2050, 1, 1), (9999, 12, 31)];
        for (f, key) in DateFormat::ALL {
            assert_eq!(DateFormat::from_key(key), Some(f));
            assert_eq!(f.key(), key);
            for d in ends.iter().map(|(y, m, d)| Date::from_ymd(*y, *m, *d).unwrap()) {
                assert_eq!(f.read(&f.text(d)), Some(d), "{key} {}", f.text(d));
                assert_eq!(f.read(&d.to_string()), Some(d));
                assert_eq!(f.restyle(d.to_string()), f.text(d));
            }
        }
        let shown: Vec<String> = DateFormat::ALL.iter().map(|(f, _)| f.text(Date::from_ymd(2026, 11, 4).unwrap())).collect();
        assert_eq!(shown[3..7], ["Wed 04/11/26", "4 Nov 2026", "Wed 4 Nov 2026", "4 November 2026"]);
        assert_eq!(shown[9..], ["Wed 11/04/26", "Nov 4, 2026", "Wed Nov 4, 2026", "November 4, 2026"]);
    }

    #[test]
    fn typed_dates_are_read_in_the_order_shown_or_refused() {
        let is = |f: DateFormat, t: &str| f.read(t).map(|d| d.to_string());
        assert_eq!(is(DateFormat::Day, "4.11.26").as_deref(), Some("2026-11-04"));
        assert_eq!(is(DateFormat::MonthShort, "4/11/26").as_deref(), Some("2026-04-11"));
        assert_eq!(is(DateFormat::Iso, "wed 4 nov 2026").as_deref(), Some("2026-11-04"));
        assert_eq!(is(DateFormat::Iso, "04/11/2026"), None, "which is the month?");
        for bad in ["", "soon", "4/11", "31/02/2026", "4/11/126", "Nov", "é/ß/2026", "日本語 4 2026", "1 2 3 4 5 6", "4/11/2026x"] {
            assert_eq!(is(DateFormat::Day, bad), None, "{bad}");
        }
        assert_eq!(DateFormat::Day.restyle("Phase 1".into()), "Phase 1");
    }
}
