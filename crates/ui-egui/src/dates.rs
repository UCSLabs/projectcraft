//! How the windows show dates, and read typed ones. Commands always get `YYYY-MM-DD`. And the room
//! that what is shown needs.

use std::cell::Cell;

use projectcraft_engine::model::{ConstraintDate, CustomField, Date, DateFormat, RowField};

use crate::App;

thread_local! {
    /// The app's choice, taken each frame, so that anything drawn can ask for it.
    static CURRENT: Cell<DateFormat> = const { Cell::new(DateFormat::Iso) };
    /// Whether the plan's durations and work have more than the short labels.
    static LONG_LABELS: Cell<bool> = const { Cell::new(false) };
}

fn current() -> DateFormat {
    CURRENT.get()
}

pub(crate) fn show(date: Date) -> String {
    current().text(date)
}

pub(crate) fn span(from: Date, to: Date) -> String {
    format!("{} – {}", show(from), show(to))
}

/// `text` as shown, where it is a date as commands and files write it.
pub(crate) fn restyle(text: String) -> String {
    current().restyle(text)
}

/// A custom field's text as shown.
pub(crate) fn field(f: CustomField, text: String) -> String {
    if f.kind().is_date() { restyle(text) } else { text }
}

/// A value rows are filtered by, as shown.
pub(crate) fn row_field(f: RowField, text: String) -> String {
    if f.is_date() { restyle(text) } else { text }
}

/// A group's heading, `Finish: 2026-11-04`.
pub(crate) fn heading(title: &str) -> String {
    current().heading(title)
}

pub(crate) fn read(text: &str) -> Option<Date> {
    current().read(text)
}

/// A constraint's date, with its time if it has one.
pub(crate) fn show_at(at: ConstraintDate) -> String {
    at.minute.map_or_else(|| show(at.date), |m| format!("{} {:02}:{:02}", show(at.date), m / 60, m % 60))
}

/// Typed text for a command: a date (and a time after it) as it takes them, anything else as typed,
/// for it to refuse.
pub(crate) fn typed(text: &str) -> String {
    if let Some((date, time)) = text.trim().rsplit_once(' ').filter(|(_, time)| time.contains(':'))
        && let Some(date) = read(date)
    {
        return format!("{date} {time}");
    }
    read(text).map_or_else(|| text.trim().to_owned(), |d| d.to_string())
}

/// What to type, for a date box's hint and for errors.
pub(crate) fn hint() -> String {
    // The last day of a year: which number is the day is plain.
    let example = Date::from_ymd(2026, 12, 31).map(show);
    example.filter(|_| current() != DateFormat::Iso).unwrap_or_else(|| "YYYY-MM-DD".to_owned())
}

/// The width a date column needs, from what it has for `YYYY-MM-DD`.
pub(crate) fn column_width(width: f32) -> f32 {
    let widest = Date::from_ymd(2026, 9, 30).map_or(0, |d| show(d).len());
    width.max(widest as f32 * 6.6 + 14.0)
}

/// What the Duration and Work columns need on top of their room for `1.25mo`.
pub(crate) fn label_room() -> f32 {
    if LONG_LABELS.get() { 28.0 } else { 0.0 }
}

/// The date as the date pickers are told to write it.
pub(crate) fn pattern() -> &'static str {
    match current() {
        DateFormat::Iso => "%Y-%m-%d",
        DateFormat::Day => "%d/%m/%Y",
        DateFormat::DayShort => "%d/%m/%y",
        DateFormat::WeekdayDay => "%a %d/%m/%y",
        DateFormat::DayMonth => "%-d %b %Y",
        DateFormat::WeekdayDayMonth => "%a %-d %b %Y",
        DateFormat::DayLongMonth => "%-d %B %Y",
        DateFormat::Month => "%m/%d/%Y",
        DateFormat::MonthShort => "%m/%d/%y",
        DateFormat::WeekdayMonth => "%a %m/%d/%y",
        DateFormat::MonthDay => "%b %-d, %Y",
        DateFormat::WeekdayMonthDay => "%a %b %-d, %Y",
        DateFormat::LongMonthDay => "%B %-d, %Y",
    }
}

impl App {
    /// For the shell, when it starts: dates as last chosen.
    pub fn show_dates_as(&mut self, format: DateFormat) {
        self.dates = (format, false);
    }

    /// The format, if it changed since the last call (for the shell to keep).
    pub fn take_date_format_changed(&mut self) -> Option<DateFormat> {
        std::mem::take(&mut self.dates.1).then_some(self.dates.0)
    }

    pub(crate) fn use_date_format(&self) {
        CURRENT.set(self.dates.0);
        LONG_LABELS.set(!self.session.project.options.labels.is_short());
    }

    /// Each format, as it shows the project's start.
    pub(crate) fn dates_menu(&mut self, ui: &mut egui::Ui) {
        for (format, _) in DateFormat::ALL {
            if ui.radio(self.dates.0 == format, format.text(self.session.project.start)).clicked() {
                self.dates = (format, true);
                ui.close();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickers_write_dates_as_the_sheet_does() {
        for (format, _) in DateFormat::ALL {
            CURRENT.set(format);
            for (y, m, d) in [(2026, 11, 4), (2026, 5, 31), (1999, 1, 1)] {
                let day = jiff::civil::date(y, m, d);
                let ours = Date::from_ymd(y.into(), m.unsigned_abs().into(), d.unsigned_abs().into()).unwrap();
                assert_eq!(day.strftime(pattern()).to_string(), show(ours));
            }
            assert_eq!(read(&hint()).is_some(), format != DateFormat::Iso);
        }
        CURRENT.set(DateFormat::Day);
        assert_eq!((typed(" 4/11/2026 ").as_str(), typed("soon").as_str()), ("2026-11-04", "soon"));
        assert_eq!((heading("Finish: 2026-11-04").as_str(), heading("Type: Fixed Work").as_str()), ("Finish: 04/11/2026", "Type: Fixed Work"));
    }
}
