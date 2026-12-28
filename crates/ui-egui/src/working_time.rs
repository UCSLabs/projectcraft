//! Change Working Time: the base calendars and each work resource's own. A month shows which
//! days are worked and why; three tabs set the working week, the exceptions and the work weeks.
//! Every change is one `calendar.*` command, so each is one undo step and a refused one changes
//! nothing.

use std::collections::BTreeSet;

use egui::{Key, RichText, Sense, Stroke, Vec2};
use projectcraft_engine::WEEKDAYS;
use projectcraft_engine::model::{
    CalendarException, CalendarId, CalendarOf, DayItem, DaySource, MAX_WORKING_TIMES, Nth, Periods, Project, Recurrence, Resource, ResourceType,
    Rules, WorkingTime, check_working_times, clock, parse_clock,
};
use projectcraft_engine::time::Date;
use serde_json::{Value, json};

use crate::theme::{self, Tokens};
use crate::{App, dates};

/// Weekday names for the working-times picker, Monday first.
const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// Month 1 to 12 by name.
pub(crate) fn month_name(m: u32) -> &'static str {
    tl!(usize::try_from(m).ok().and_then(|m| MONTHS.get(m.checked_sub(1)?)).copied().unwrap_or(""))
}
/// As the `calendar.addException` command takes them, and as shown.
const NTHS: [(&str, &str, Nth); 5] = [
    ("first", "First", Nth::First),
    ("second", "Second", Nth::Second),
    ("third", "Third", Nth::Third),
    ("fourth", "Fourth", Nth::Fourth),
    ("last", "Last", Nth::Last),
];
const ITEMS: [(&str, &str, DayItem); 10] = [
    ("day", "day", DayItem::Day),
    ("weekday", "weekday", DayItem::Weekday),
    ("weekendDay", "weekend day", DayItem::WeekendDay),
    ("Mon", "Monday", DayItem::Monday),
    ("Tue", "Tuesday", DayItem::Tuesday),
    ("Wed", "Wednesday", DayItem::Wednesday),
    ("Thu", "Thursday", DayItem::Thursday),
    ("Fri", "Friday", DayItem::Friday),
    ("Sat", "Saturday", DayItem::Saturday),
    ("Sun", "Sunday", DayItem::Sunday),
];
const PRESETS: [&str; 3] = ["Standard", "24 Hours", "Night Shift"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Week,
    Exceptions,
    WorkWeeks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Repeat {
    #[default]
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

pub(crate) const REPEATS: [(Repeat, &str); 4] =
    [(Repeat::Daily, "Every day"), (Repeat::Weekly, "Weekly"), (Repeat::Monthly, "Monthly"), (Repeat::Yearly, "Yearly")];

/// An exception being typed.
#[derive(Clone, PartialEq)]
pub(crate) struct ExceptionForm {
    /// The named exception being changed; `None` adds one.
    index: Option<usize>,
    pub(crate) name: String,
    pub(crate) date: String,
    pub(crate) finish: String,
    working: bool,
    /// Its own hours; blank for the default.
    times: String,
    pub(crate) repeat: Repeat,
    pub(crate) every: u32,
    pub(crate) days: [bool; 7],
    /// On a day of the month, not an nth weekday.
    by_day: bool,
    day: u32,
    month: u32,
    nth: usize,
    item: usize,
    /// Ends after this many; blank for none.
    pub(crate) occurrences: String,
    /// The dates are the days picked in the month, and these are the other runs of them.
    from_month: bool,
    more: Vec<(Date, Date)>,
}

impl Default for ExceptionForm {
    fn default() -> Self {
        ExceptionForm {
            index: None,
            name: String::new(),
            date: String::new(),
            finish: String::new(),
            working: false,
            times: String::new(),
            repeat: Repeat::Daily,
            every: 1,
            days: [false; 7],
            by_day: true,
            day: 1,
            month: 1,
            nth: 0,
            item: 3,
            occurrences: String::new(),
            from_month: false,
            more: Vec::new(),
        }
    }
}

impl ExceptionForm {
    /// The form for changing exception `index`.
    fn of(index: usize, e: &CalendarException) -> ExceptionForm {
        let mut f = ExceptionForm {
            index: Some(index),
            name: e.name.clone(),
            date: dates::show(e.start),
            finish: dates::show(e.finish),
            working: !e.times.is_empty(),
            times: times_text(&e.times),
            occurrences: e.occurrences.map(|n| n.to_string()).unwrap_or_default(),
            ..ExceptionForm::default()
        };
        let nth_of = |n: Nth| NTHS.iter().position(|(_, _, x)| *x == n).unwrap_or(0);
        let item_of = |i: DayItem| ITEMS.iter().position(|(_, _, x)| *x == i).unwrap_or(0);
        match e.recurrence {
            Recurrence::Daily { every } => f.every = every,
            Recurrence::Weekly { every, days, .. } => (f.repeat, f.every, f.days) = (Repeat::Weekly, every, days),
            Recurrence::MonthlyDay { every, day } => (f.repeat, f.every, f.day) = (Repeat::Monthly, every, day),
            Recurrence::MonthlyNth { every, nth, item } => {
                (f.repeat, f.every, f.by_day, f.nth, f.item) = (Repeat::Monthly, every, false, nth_of(nth), item_of(item));
            }
            Recurrence::YearlyDay { month, day } => (f.repeat, f.month, f.day) = (Repeat::Yearly, month, day),
            Recurrence::YearlyNth { month, nth, item } => {
                (f.repeat, f.month, f.by_day, f.nth, f.item) = (Repeat::Yearly, month, false, nth_of(nth), item_of(item));
            }
        }
        f
    }

    /// The days picked in the month, as the dates of a new exception.
    fn pick(&mut self, days: &BTreeSet<Date>) {
        if self.index.is_some() {
            return;
        }
        let mut runs = runs(days).into_iter();
        let Some((from, to)) = runs.next() else {
            (self.date, self.finish, self.more, self.from_month) = (String::new(), String::new(), Vec::new(), false);
            return;
        };
        self.date = dates::show(from);
        self.finish = if to == from { String::new() } else { dates::show(to) };
        (self.more, self.from_month) = (runs.collect(), true);
        if !self.more.is_empty() {
            // Several runs of days don't repeat: nothing of how is left to save.
            let now = std::mem::take(self);
            let ExceptionForm { name, date, finish, working, times, from_month, more, .. } = now;
            *self = ExceptionForm { name, date, finish, working, times, from_month, more, ..Default::default() };
        }
    }

    /// Whether anything is typed that the calendar doesn't have: days picked alone are not.
    fn waits(&self, rules: &Rules) -> bool {
        let had = self.index.and_then(|i| Some(ExceptionForm::of(i, rules.exceptions().get(i)?))).unwrap_or_default();
        let mut now = self.clone();
        if now.from_month {
            (now.date, now.finish, now.more, now.from_month) = (String::new(), String::new(), Vec::new(), false);
        }
        now != had
    }

    /// The command's params, or why they can't be made.
    pub(crate) fn params(&self) -> Result<Value, &'static str> {
        let mut p = json!({"date": dates::typed(&self.date), "working": self.working});
        let times = if self.working { listed_times(&self.times)? } else { Vec::new() };
        if !times.is_empty() {
            p["times"] = json!(times);
        }
        if !self.name.trim().is_empty() {
            p["name"] = json!(self.name.trim());
        }
        if !self.finish.trim().is_empty() {
            p["finish"] = json!(dates::typed(&self.finish));
        }
        if !self.occurrences.trim().is_empty() {
            let n: u32 = self.occurrences.trim().parse().map_err(|_| tl!("Enter the number of occurrences as a whole number."))?;
            p["occurrences"] = json!(n);
        }
        if let Some(i) = self.index {
            p["index"] = json!(i.saturating_add(1));
        }
        if !self.more.is_empty() {
            let days = |(from, to): &(Date, Date)| {
                if from == to { json!({"date": from.to_string()}) } else { json!({"date": from.to_string(), "finish": to.to_string()}) }
            };
            p["more"] = self.more.iter().map(days).collect();
        }
        let nth = || {
            let (nth, item) = (NTHS.get(self.nth).map_or("first", |n| n.0), ITEMS.get(self.item).map_or("day", |n| n.0));
            json!({"every": self.every, "nth": nth, "item": item})
        };
        let mut r = match self.repeat {
            Repeat::Daily if self.every == 1 => return Ok(p),
            Repeat::Daily => json!({"type": "daily", "every": self.every}),
            Repeat::Weekly => {
                let days: Vec<&str> = WEEKDAYS.iter().zip(self.days).filter(|(_, on)| *on).map(|(n, _)| *n).collect();
                json!({"every": self.every, "days": days, "type": "weekly"})
            }
            Repeat::Monthly | Repeat::Yearly if self.by_day => json!({"every": self.every, "day": self.day}),
            Repeat::Monthly | Repeat::Yearly => nth(),
        };
        match self.repeat {
            Repeat::Monthly => r["type"] = json!("monthly"),
            Repeat::Yearly => {
                r["type"] = json!("yearly");
                r["month"] = json!(self.month);
            }
            Repeat::Daily | Repeat::Weekly => {}
        }
        p["recurrence"] = r;
        Ok(p)
    }
}

/// A weekday of a work week being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum DayChoice {
    /// The calendar's default week.
    #[default]
    Default,
    Off,
    Times,
}

#[derive(Default, PartialEq)]
struct WorkWeekForm {
    index: Option<usize>,
    name: String,
    start: String,
    finish: String,
    days: [(DayChoice, String); 7],
}

impl WorkWeekForm {
    fn of(index: usize, w: &projectcraft_engine::model::WorkWeek) -> WorkWeekForm {
        WorkWeekForm {
            index: Some(index),
            name: w.name.clone(),
            start: dates::show(w.start),
            finish: dates::show(w.finish),
            days: std::array::from_fn(|d| match w.week.get(d).and_then(Option::as_ref) {
                None => (DayChoice::Default, String::new()),
                Some(t) if t.is_empty() => (DayChoice::Off, String::new()),
                Some(t) => (DayChoice::Times, times_text(t)),
            }),
        }
    }

    fn waits(&self, rules: &Rules) -> bool {
        *self != self.index.and_then(|i| Some(WorkWeekForm::of(i, rules.work_weeks().get(i)?))).unwrap_or_default()
    }

    /// Every work week of the calendar with this one in its place, as `calendar.setWorkWeeks` takes them.
    fn weeks(&self, rules: &Rules) -> Result<Value, &'static str> {
        let week = typed_week(self)?;
        let mut weeks = weeks_json(rules);
        match self.index.and_then(|i| weeks.get_mut(i)) {
            Some(w) => *w = week,
            None => weeks.push(week),
        }
        Ok(json!({ "weeks": weeks }))
    }
}

/// Days in order, as runs of days next to each other.
fn runs(days: &BTreeSet<Date>) -> Vec<(Date, Date)> {
    let mut out: Vec<(Date, Date)> = Vec::new();
    for d in days {
        match out.last_mut() {
            Some((_, to)) if to.add_days(1) == Some(*d) => *to = *d,
            _ => out.push((*d, *d)),
        }
    }
    out
}

/// Where the owner was going when something typed was found not applied.
#[derive(Clone, Copy, PartialEq)]
enum Leaving {
    Close,
    To(Option<CalendarOf>),
}

/// The dialog's own state: the calendar picked and what is being typed. Everything else it shows
/// is that calendar.
#[derive(Default)]
pub(crate) struct WorkingTimeForm {
    /// The calendar shown; `None` for the project calendar.
    pub(crate) shown: Option<CalendarOf>,
    tab: Tab,
    /// The month shown, its first day, the days picked, and the last one clicked.
    month: Option<Date>,
    days: BTreeSet<Date>,
    picked: Option<Date>,
    /// The weekday whose working times are shown (0 is Monday), and its from/to rows as typed.
    pub(crate) day: usize,
    pub(crate) rows: Vec<(String, String)>,
    /// The other weekdays to be given the same.
    also: [bool; 7],
    leaving: Option<Leaving>,
    /// The weekday and calendar `rows` were read from; `None` reads them again.
    loaded: Option<(usize, Option<CalendarOf>)>,
    exception: ExceptionForm,
    work_week: WorkWeekForm,
    /// The name being typed for a new calendar or a rename, and what the new one starts as: an
    /// index into [`PRESETS`], past them a copy of the one shown.
    naming: Option<(bool, String, usize)>,
}

/// From/to rows as typed, blank rows skipped, as working times for a command (`8:00-12:00`); or
/// why they can't be.
fn typed_times(rows: &[(String, String)]) -> Result<Vec<String>, &'static str> {
    let mut times = Vec::new();
    for (from, to) in rows.iter().filter(|(f, t)| !(f.trim().is_empty() && t.trim().is_empty())) {
        let (Ok(f), Ok(t)) = (parse_clock(from), parse_clock(to)) else {
            return Err(tl!("Enter times as H:MM, such as 8:00 or 17:30."));
        };
        times.push(WorkingTime::new(f, t).map_err(|_| tl!("Each working time must end after it starts."))?);
    }
    check_working_times(&times).map_err(|_| tl!("Working times must be in order and must not overlap."))?;
    Ok(times.iter().map(ToString::to_string).collect())
}

/// Times typed on one line, `8:00-12:00, 13:00-17:00`, for a command.
fn listed_times(text: &str) -> Result<Vec<String>, &'static str> {
    let rows: Vec<(String, String)> = text
        .split(',')
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.split_once(['-', '–']).map_or((t.to_owned(), String::new()), |(a, b)| (a.to_owned(), b.to_owned())))
        .collect();
    typed_times(&rows)
}

/// Working times as the dialog lists them: `9:00–13:00, 14:00–16:00`.
fn times_text(times: &[WorkingTime]) -> String {
    times.iter().map(|w| format!("{}–{}", clock(w.from), clock(w.to))).collect::<Vec<_>>().join(", ")
}

/// How an exception repeats, in words.
fn recurrence_text(e: &CalendarException) -> String {
    let every = |n: u32, one: &str, many: &str| if n == 1 { tl!(one).to_owned() } else { tl!(many).replace("{n}", &n.to_string()) };
    let nth = |n: Nth, i: DayItem| {
        let (n, i) = (NTHS.iter().find(|x| x.2 == n).map_or("", |x| x.1), ITEMS.iter().find(|x| x.2 == i).map_or("", |x| x.1));
        format!("{} {}", tl!(n).to_lowercase(), tl!(i))
    };
    let month = month_name;
    match e.recurrence {
        Recurrence::Daily { every: 1 } => String::new(),
        Recurrence::Daily { every: n } => every(n, "", "every {n} days"),
        Recurrence::Weekly { every: n, days, .. } => {
            let days: Vec<&str> = WEEKDAYS.iter().zip(days).filter(|(_, on)| *on).map(|(d, _)| tl!(*d)).collect();
            format!("{}: {}", every(n, "weekly", "every {n} weeks"), days.join(", "))
        }
        Recurrence::MonthlyDay { every: n, day } => format!("{}: {day}", every(n, "monthly", "every {n} months")),
        Recurrence::MonthlyNth { every: n, nth: k, item } => format!("{}: {}", every(n, "monthly", "every {n} months"), nth(k, item)),
        Recurrence::YearlyDay { month: m, day } => format!("{}: {day} {}", tl!("yearly"), month(m)),
        Recurrence::YearlyNth { month: m, nth: k, item } => format!("{}: {} {}", tl!("yearly"), nth(k, item), month(m)),
    }
}

/// How a day of the month view is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Working,
    Nonworking,
    /// Worked, at other times than the default ones.
    OwnHours,
    Exception,
    WorkWeek,
}

/// What a day is on the calendar shown, and which rule makes it so.
struct Day<'a> {
    times: &'a [WorkingTime],
    look: Look,
    based_on: String,
}

/// `resource`'s own calendar, or a base calendar by its name.
fn day<'a>(p: &'a Project, base: (&'a projectcraft_engine::model::Calendar, &str), resource: Option<&'a Resource>, d: Date) -> Day<'a> {
    let from_rule = |rules: &Rules, name: &str| match rules.source(d) {
        Some(DaySource::WorkWeek(i)) => {
            let week = rules.work_weeks().get(i).map_or("", |w| w.name.as_str());
            (Look::WorkWeek, tl!("Work week \"{rule}\" on calendar \"{name}\"").replace("{rule}", week).replace("{name}", name))
        }
        Some(DaySource::Exception(i)) => {
            let rule = rules.exceptions().get(i).map_or("", |e| e.name.as_str());
            (Look::Exception, tl!("Exception \"{rule}\" on calendar \"{name}\"").replace("{rule}", rule).replace("{name}", name))
        }
        None => (Look::Exception, tl!("Exception on calendar \"{name}\"").replace("{name}", name)),
    };
    let week = |times: &[WorkingTime], name: &str| {
        let look = match times {
            [] => Look::Nonworking,
            t if t == projectcraft_engine::model::DEFAULT_WORKING_TIMES => Look::Working,
            _ => Look::OwnHours,
        };
        (look, tl!("Default work week on calendar \"{name}\"").replace("{name}", name))
    };
    let (calendar, name) = base;
    let i = usize::from(d.weekday());
    let on_base = |times: &'a [WorkingTime]| {
        let (look, based_on) = if calendar.exceptions.contains_key(&d) { from_rule(calendar.rules(), name) } else { week(times, name) };
        Day { times, look, based_on }
    };
    let Some(r) = resource else { return on_base(calendar.times_on(d)) };
    // One left with no working weekday is scheduled on the project calendar.
    if !r.calendar.works_a_weekday(calendar) {
        let (look, based_on) = week(p.calendar.times_on(d), &p.calendar_name);
        return Day { times: p.calendar.times_on(d), look, based_on };
    }
    let times = r.calendar.times_on(calendar, d);
    if r.calendar.exceptions.contains_key(&d) {
        let (look, based_on) = from_rule(r.calendar.rules(), &r.name);
        return Day { times, look, based_on };
    }
    let own_week = r.calendar.week.get(i).is_some_and(Option::is_some);
    let base_exception = calendar.exceptions.contains_key(&d) && !matches!(calendar.rules().source(d), Some(DaySource::WorkWeek(_)));
    if own_week && !base_exception {
        let (look, based_on) = week(times, &r.name);
        return Day { times, look, based_on };
    }
    on_base(times)
}

fn first_of_month(d: Date) -> Date {
    let (y, m, _) = d.ymd();
    Date::from_ymd(y, m, 1).unwrap_or(d)
}

fn colours(t: &Tokens, look: Look) -> (theme::Colour, theme::Colour) {
    match look {
        Look::Working | Look::OwnHours => (t.surface, t.text),
        Look::Nonworking => (t.nonworking, t.text_dim),
        Look::Exception => (t.accent, t.surface),
        Look::WorkWeek => (t.row_selected, t.text),
    }
}

/// The month: its name with buttons either side, and a day a cell. Colour is never the only sign:
/// each day says what it is on hover and to a screen reader, and beside the month once picked.
fn month_view(ui: &mut egui::Ui, form: &mut WorkingTimeForm, (start, periods): (Date, Periods), of: impl Fn(Date) -> Look, t: &Tokens) {
    const CELL: Vec2 = Vec2::new(32.0, 26.0);
    let first = first_of_month(form.month.unwrap_or(start));
    let (y, m, _) = first.ymd();
    ui.horizontal(|ui| {
        if ui.button("<").on_hover_text(tl!("Previous Month")).clicked() {
            form.month = first.add_days(-1).map(first_of_month);
        }
        if ui.button(">").on_hover_text(tl!("Next Month")).clicked() {
            form.month = first.add_days(31).map(first_of_month);
        }
        let name = usize::try_from(m).ok().and_then(|m| MONTHS.get(m.checked_sub(1)?)).copied().unwrap_or("");
        ui.label(RichText::new(format!("{} {y}", tl!(name))).strong());
    });
    egui::Grid::new("month").spacing([2.0, 2.0]).min_col_width(CELL.x).show(ui, |ui| {
        for w in WEEKDAYS.iter().cycle().skip(usize::from(periods.week_start)).take(7) {
            ui.vertical_centered(|ui| ui.label(RichText::new(tl!(*w)).small().color(t.text_dim)));
        }
        ui.end_row();
        let lead = first.days_since(periods.week_of(first));
        for week in 0..6i64 {
            for wd in 0..7i64 {
                let d = first.add_days(week * 7 + wd - lead).filter(|d| d.ymd().1 == m);
                let (rect, response) = ui.allocate_exact_size(CELL, if d.is_some() { Sense::click() } else { Sense::hover() });
                let Some(d) = d else { continue };
                let look = of(d);
                let (fill, text) = colours(t, look);
                let picked = form.days.contains(&d);
                let edge = if picked || response.has_focus() { Stroke::new(2.0, t.accent) } else { Stroke::new(1.0, t.border) };
                ui.painter().rect(rect, 2.0, fill, edge, egui::StrokeKind::Inside);
                let n = d.ymd().2.to_string();
                let at = ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, n, egui::FontId::proportional(13.0), text);
                if look == Look::OwnHours {
                    ui.painter().hline(at.x_range(), at.bottom(), Stroke::new(1.0, text));
                }
                let what = match look {
                    Look::Working => tl!("Working"),
                    Look::Nonworking => tl!("Non-working"),
                    Look::OwnHours => tl!("Edited working hours"),
                    Look::Exception => tl!("Exception day"),
                    Look::WorkWeek => tl!("Work week of its own"),
                };
                let label = format!("{d}: {what}");
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, picked, &label));
                if response.on_hover_text(&label).clicked() {
                    form.pick(d, ui.input(|i| i.modifiers));
                }
            }
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    egui::Grid::new("month_legend").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
        for (i, (look, name)) in [
            (Look::Working, "Working"),
            (Look::Nonworking, "Non-working"),
            (Look::OwnHours, "Edited hours"),
            (Look::Exception, "Exception"),
            (Look::WorkWeek, "Work week"),
        ]
        .into_iter()
        .enumerate()
        {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                let (fill, text) = colours(t, look);
                ui.painter().rect(rect, 2.0, fill, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                if look == Look::OwnHours {
                    ui.painter().hline(rect.shrink(3.0).x_range(), rect.bottom() - 3.0, Stroke::new(1.0, text));
                }
                ui.label(RichText::new(tl!(name)).small().color(t.text_dim));
            });
            if i == 2 {
                ui.end_row();
            }
        }
    });
}

impl WorkingTimeForm {
    /// A day clicked in the month: alone, with Ctrl added or taken away, with Shift all the days
    /// from the last one clicked.
    fn pick(&mut self, day: Date, keys: egui::Modifiers) {
        match self.picked.filter(|_| keys.shift) {
            Some(from) => {
                let (from, to) = (from.min(day), from.max(day));
                if !keys.command {
                    self.days.clear();
                }
                self.days.extend(std::iter::successors(Some(from), |d| d.add_days(1)).take_while(|d| *d <= to));
            }
            None => {
                if !keys.command {
                    self.days = BTreeSet::from([day]);
                } else if !self.days.remove(&day) {
                    self.days.insert(day);
                }
                self.picked = Some(day);
            }
        }
        self.exception.pick(&self.days);
    }

    /// The weekday's times as typed, and the others given the same.
    fn week_params(&self) -> Result<Value, &'static str> {
        let name = |i: usize| WEEKDAYS.get(i).copied().unwrap_or("Mon");
        let also: Vec<&str> = self.also.iter().enumerate().filter(|(i, on)| **on && *i != self.day).map(|(i, _)| name(i)).collect();
        let mut p = json!({"weekday": name(self.day), "times": typed_times(&self.rows)?});
        if !also.is_empty() {
            p["also"] = json!(also);
        }
        Ok(p)
    }

    /// What a name being typed does.
    fn name_command(&self, base: CalendarId) -> Option<(&'static str, Value)> {
        let (new, name, preset) = self.naming.as_ref()?;
        Some(match (*new, PRESETS.get(*preset)) {
            (true, Some(p)) => ("calendar.add", json!({"name": name, "preset": p})),
            (true, None) => ("calendar.add", json!({"name": name, "copyOf": base.0})),
            (false, _) => ("calendar.rename", json!({"calendar": base.0, "name": name})),
        })
    }

    /// Everything typed and not applied, as the commands that would apply it; `set` is the
    /// weekday's times as they are.
    #[allow(clippy::type_complexity)]
    fn waiting(
        &self,
        rules: &Rules,
        set: &[WorkingTime],
        (base, base_name): (CalendarId, &str),
        on: &dyn Fn(Value) -> Value,
    ) -> Vec<Result<(&'static str, Value), &'static str>> {
        let mut out = Vec::new();
        let also = self.also.iter().enumerate().any(|(i, on)| *on && i != self.day);
        if also || self.rows.iter().ne(rows_of(set).iter()) {
            out.push(self.week_params().map(|p| ("calendar.setWorkingTimes", on(p))));
        }
        if self.exception.waits(rules) {
            out.push(self.exception.params().map(|p| ("calendar.addException", on(p))));
        }
        if self.work_week.waits(rules) {
            out.push(self.work_week.weeks(rules).map(|p| ("calendar.setWorkWeeks", on(p))));
        }
        if self.naming.as_ref().is_some_and(|(new, name, _)| !name.trim().is_empty() && (*new || name != base_name)) {
            out.extend(self.name_command(base).map(Ok));
        }
        out
    }

    /// Drops what command `id` has saved.
    fn saved(&mut self, id: &str) {
        match id {
            "calendar.setWorkingTimes" => (self.loaded, self.also) = (None, [false; 7]),
            "calendar.addException" => self.exception = ExceptionForm::default(),
            "calendar.setWorkWeeks" => self.work_week = WorkWeekForm::default(),
            _ => self.naming = None,
        }
    }

    /// Drops what is typed.
    fn clear(&mut self) {
        (self.exception, self.work_week, self.naming) = (ExceptionForm::default(), WorkWeekForm::default(), None);
        (self.loaded, self.also) = (None, [false; 7]);
        self.days.clear();
    }
}

fn rows_of(times: &[WorkingTime]) -> Vec<(String, String)> {
    times.iter().map(|w| (clock(w.from), clock(w.to))).collect()
}

/// What a tab asks for: the commands to run, a reason not to, and whether to clear its form.
#[derive(Default)]
struct Asked {
    commands: Vec<(&'static str, Value)>,
    invalid: Option<&'static str>,
    clear: bool,
}

impl App {
    /// Opens the Change Working Time dialog on the project calendar.
    pub fn open_change_working_time(&mut self) {
        self.working_time = Some(WorkingTimeForm::default());
        self.status.clear();
    }

    /// The same, on a resource's own calendar.
    pub(crate) fn working_time_of(&mut self, resource: projectcraft_engine::model::ResourceId) {
        self.working_time = Some(WorkingTimeForm { shown: Some(CalendarOf::Resource(resource)), ..Default::default() });
    }

    pub(crate) fn change_working_time(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.working_time.take() else { return };
        let project = &self.session.project;
        // One deleted, or a resource made a material, since (by undo, say): the project calendar.
        let gone = match form.shown {
            Some(CalendarOf::Resource(r)) => project.resource(r).map_or(true, |r| r.kind != ResourceType::Work),
            Some(CalendarOf::Base(c)) => c == project.calendar_id || project.base_calendar(c).is_err(),
            None => false,
        };
        if gone {
            form.shown = None;
        }
        let resource = match form.shown {
            Some(CalendarOf::Resource(r)) => project.resource(r).ok(),
            _ => None,
        };
        let base_id = match form.shown {
            Some(CalendarOf::Base(c)) => c,
            _ => resource.and_then(|r| r.base).unwrap_or(project.calendar_id),
        };
        let base = project.base_calendar(base_id).unwrap_or(&project.calendar);
        let base_name = project.calendar_names().find(|(id, _)| *id == base_id).map_or("", |(_, n)| n);
        // Each weekday's times as set: a resource's own, or its base calendar's.
        let set_times = |i: usize| resource.map_or_else(|| base.weekday_times(i), |r| r.calendar.weekday_times(base, i));
        if form.loaded != Some((form.day, form.shown)) {
            form.rows = rows_of(set_times(form.day));
            form.loaded = Some((form.day, form.shown));
        }
        // Each command names the calendar it changes: the one shown as this frame began.
        let shown = form.shown;
        let on = |mut params: Value| {
            if let (Some(shown), Some(m)) = (shown, params.as_object_mut()) {
                match shown {
                    CalendarOf::Resource(r) => m.insert("resource".into(), json!(r.0)),
                    CalendarOf::Base(c) => m.insert("calendar".into(), json!(c.0)),
                };
            }
            params
        };
        let rules = resource.map_or(base.rules(), |r| r.calendar.rules());
        let error = self.status.clone();
        let t = Tokens::get(ctx);
        let mut asked = Asked::default();
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("change_working_time")).show(ctx, |ui| {
            ui.set_width(880.0);
            ui.heading(tl!("Change Working Time"));
            pick(ui, project, &mut form, resource, base_id, base_name, &mut asked, &t);
            ui.add_space(8.0);
            // A fixed height: a separator in a dialog sized to its content would stretch it.
            ui.allocate_ui_with_layout(Vec2::new(880.0, 450.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.set_min_height(450.0);
                ui.vertical(|ui| {
                    ui.set_width(256.0);
                    let look = |d: Date| day(project, (base, base_name), resource, d).look;
                    month_view(ui, &mut form, (project.start, project.options.periods), look, &t);
                    ui.add_space(6.0);
                    match form.days.first().copied() {
                        Some(_) if form.days.len() > 1 => {
                            ui.label(tl!("{count} days picked: an exception is for all of them.").replace("{count}", &form.days.len().to_string()));
                        }
                        Some(d) => {
                            let on = day(project, (base, base_name), resource, d);
                            let text = match on.times {
                                [] => tl!("{day} is non-working.").replace("{day}", &dates::show(d)),
                                times => {
                                    tl!("Working times for {day}: {times}").replace("{day}", &dates::show(d)).replace("{times}", &times_text(times))
                                }
                            };
                            ui.add(egui::Label::new(text).wrap());
                            let why = tl!("Based on: {what}").replace("{what}", &on.based_on);
                            ui.add(egui::Label::new(RichText::new(why).color(t.text_dim)).wrap());
                        }
                        None => {
                            ui.label(RichText::new(tl!("Click a day to see its working times; Shift or Ctrl picks several.")).color(t.text_dim));
                        }
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut form.tab, Tab::Week, tl!("Working Week"));
                        ui.selectable_value(&mut form.tab, Tab::Exceptions, tl!("Exceptions"));
                        ui.selectable_value(&mut form.tab, Tab::WorkWeeks, tl!("Work Weeks"));
                    });
                    ui.separator();
                    match form.tab {
                        Tab::Week => {
                            let set: [Vec<WorkingTime>; 7] = std::array::from_fn(|i| set_times(i).to_vec());
                            week_tab(ui, &mut form, &set, resource, &on, &mut asked, &t);
                        }
                        Tab::Exceptions => {
                            let days: &dyn Fn(usize, usize) -> Vec<(Date, Vec<WorkingTime>)> = &|skip, n| match resource {
                                Some(r) => {
                                    let single = r.calendar.exceptions.iter().filter(|(d, _)| rules.source(**d).is_none());
                                    single.skip(skip).take(n).map(|(d, t)| (*d, t.clone())).collect()
                                }
                                None => {
                                    let single = base.exceptions.keys().filter(|d| rules.source(**d).is_none());
                                    single.skip(skip).take(n).map(|d| (*d, base.times_on(*d).to_vec())).collect()
                                }
                            };
                            let single = match resource {
                                Some(r) => r.calendar.exceptions.keys().filter(|d| rules.source(**d).is_none()).count(),
                                None => base.exceptions.keys().filter(|d| rules.source(**d).is_none()).count(),
                            };
                            if resource.is_some() {
                                let why = tl!("The base calendar's exceptions apply too, except on a day with one here.");
                                ui.add(egui::Label::new(RichText::new(why).color(t.text_dim)).wrap());
                            }
                            exceptions_tab(ui, &mut form.exception, rules, (single, days), &on, &mut asked, &t);
                        }
                        Tab::WorkWeeks => work_weeks_tab(ui, &mut form.work_week, rules, &on, &mut asked, &t),
                    }
                });
            });
            if !error.is_empty() {
                ui.add_space(6.0);
                ui.label(error.as_str());
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close = ui.button(tl!("Close")).clicked();
            });
        });
        close |= modal.should_close();
        // Something typed and not applied: ask before it goes.
        let waiting = form.waiting(rules, set_times(form.day), (base_id, base_name), &on);
        if form.leaving.is_none() && asked.commands.is_empty() && !waiting.is_empty() && (close || form.shown != shown) {
            form.leaving = Some(if close { Leaving::Close } else { Leaving::To(form.shown) });
            (form.shown, close) = (shown, false);
        }
        let mut answer = None;
        if form.leaving.is_some() {
            let name = resource.map_or(base_name, |r| r.name.as_str());
            answer = ask_to_apply(ctx, name);
        }
        match answer {
            Some(Answer::Yes) => {
                for w in waiting {
                    match w {
                        Ok(command) => asked.commands.push(command),
                        Err(why) => asked.invalid = Some(why),
                    }
                }
                // All of it can be read, or none is applied.
                if asked.invalid.is_some() {
                    asked.commands.clear();
                }
            }
            Some(Answer::Cancel) => form.leaving = None,
            Some(Answer::No) | None => {}
        }
        // Hours typed, or weekdays ticked, wait for their own command.
        let hours = asked.commands.iter().any(|(id, _)| *id == "calendar.setWorkingTimes");
        let typed = form.rows != rows_of(set_times(form.day));
        let mut ran = true;
        let changed = !asked.commands.is_empty();
        let before: Vec<CalendarId> = self.session.project.calendar_names().map(|(id, _)| id).collect();
        for (id, params) in asked.commands {
            ran = ran && self.run(id, params);
            // Saved, so not again if a later one can't be.
            if ran && answer == Some(Answer::Yes) {
                form.saved(id);
            }
        }
        if matches!(answer, Some(Answer::Yes | Answer::No))
            && let Some(to) = form.leaving.take()
            && asked.invalid.is_none()
            && ran
        {
            self.status.clear();
            form.clear();
            if let Leaving::To(to) = to {
                form.shown = to;
                self.working_time = Some(form);
            }
            return;
        }
        if let Some(why) = asked.invalid {
            self.status = why.to_owned();
        } else if changed && ran {
            // Show the calendar as it now is; a new one, that one.
            if hours || !typed {
                form.loaded = None;
            }
            if let Some((id, _)) = self.session.project.calendar_names().find(|(id, _)| !before.contains(id)) {
                form.shown = Some(CalendarOf::Base(id));
            }
            if hours {
                form.also = [false; 7];
            }
            if asked.clear {
                form.clear();
            }
        }
        if form.shown != shown {
            form.clear();
        }
        if !close {
            self.working_time = Some(form);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Yes,
    No,
    Cancel,
}

/// Asks what becomes of what is typed.
fn ask_to_apply(ctx: &egui::Context, name: &str) -> Option<Answer> {
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::unique("working_time_waits")).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.label(tl!("Do you want to save the changes you typed for the calendar {name}?").replace("{name}", name));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            for (label, a) in [(tl!("Yes"), Answer::Yes), (tl!("No"), Answer::No), (tl!("Cancel"), Answer::Cancel)] {
                if ui.button(label).clicked() {
                    answer = Some(a);
                }
            }
        });
    });
    answer.or_else(|| modal.should_close().then_some(Answer::Cancel))
}

/// Which calendar is shown, and what can be done with it as a whole.
#[allow(clippy::too_many_arguments)]
fn pick(
    ui: &mut egui::Ui,
    project: &Project,
    form: &mut WorkingTimeForm,
    resource: Option<&Resource>,
    base_id: CalendarId,
    base_name: &str,
    asked: &mut Asked,
    t: &Tokens,
) {
    let of_project = tl!("{name} (Project calendar)").replace("{name}", &project.calendar_name);
    ui.horizontal(|ui| {
        let label = ui.label(tl!("For calendar"));
        let shown = match (resource, form.shown) {
            (Some(r), _) => r.name.as_str(),
            (None, Some(_)) => base_name,
            (None, None) => of_project.as_str(),
        };
        egui::ComboBox::from_id_salt("working_time_calendar")
            .selected_text(shown)
            .width(260.0)
            .show_ui(ui, |ui| {
                // Listed only while open, and only the rows in view drawn: a plan may have
                // thousands of people.
                let bases = project.calendars.iter().map(|c| (Some(CalendarOf::Base(c.id)), c.name.as_str()));
                let people = project.resources.iter().filter(|r| r.kind == ResourceType::Work);
                let people = people.map(|r| (Some(CalendarOf::Resource(r.id)), r.name.as_str()));
                let all: Vec<_> = std::iter::once((None, of_project.as_str())).chain(bases).chain(people).collect();
                let row_h = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical().max_height(row_h * 12.0).show_rows(ui, row_h, all.len(), |ui, range| {
                    for (id, name) in all.get(range).into_iter().flatten() {
                        ui.selectable_value(&mut form.shown, *id, *name);
                    }
                });
            })
            .response
            .labelled_by(label.id);
        if ui.button(tl!("New Calendar…")).clicked() {
            form.naming = Some((true, String::new(), 0));
        }
        if resource.is_none() {
            if ui.button(tl!("Rename…")).clicked() {
                form.naming = Some((false, base_name.to_owned(), 0));
            }
            if form.shown.is_some() {
                if ui.button(tl!("Set as Project Calendar")).clicked() {
                    asked.commands.push(("calendar.setProject", json!({"calendar": base_id.0})));
                }
                if ui.button(tl!("Delete Calendar")).clicked() {
                    asked.commands.push(("calendar.delete", json!({"calendar": base_id.0})));
                }
            }
        }
    });
    if let Some((new, name, preset)) = &mut form.naming {
        let (mut cancel, mut named) = (false, false);
        ui.horizontal(|ui| {
            let label = ui.label(tl!("Calendar name"));
            let r = ui.add(egui::TextEdit::singleline(name).desired_width(180.0)).labelled_by(label.id);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if *new {
                let label = ui.label(tl!("Starts as"));
                let copy = tl!("Copy of {name}").replace("{name}", base_name);
                egui::ComboBox::from_id_salt("new_calendar_from")
                    .selected_text(PRESETS.get(*preset).map_or(copy.as_str(), |n| tl!(*n)))
                    .show_ui(ui, |ui| {
                        for (i, n) in PRESETS.iter().enumerate() {
                            ui.selectable_value(preset, i, tl!(*n));
                        }
                        ui.selectable_value(preset, PRESETS.len(), copy.as_str());
                    })
                    .response
                    .labelled_by(label.id);
            }
            let ok = ui.add_enabled(!name.trim().is_empty(), egui::Button::new(if *new { tl!("Create") } else { tl!("Rename") })).clicked();
            named = ok || (enter && !name.trim().is_empty());
            cancel = ui.button(tl!("Cancel")).clicked();
        });
        if *new && *preset == PRESETS.len() {
            ui.label(RichText::new(tl!("A copy has the working week and work weeks, not the exceptions.")).color(t.text_dim));
        }
        if named {
            asked.commands.extend(form.name_command(base_id));
            asked.clear = true;
        }
        if cancel {
            form.naming = None;
        }
    }
    match resource {
        Some(r) => {
            ui.horizontal(|ui| {
                let label = ui.label(tl!("Base calendar"));
                let mut chosen = base_id;
                egui::ComboBox::from_id_salt("resource_base_calendar")
                    .selected_text(base_name)
                    .show_ui(ui, |ui| {
                        for (id, name) in project.calendar_names() {
                            ui.selectable_value(&mut chosen, id, name);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if chosen != base_id {
                    asked.commands.push(("resource.setBaseCalendar", json!({"id": r.id.0, "calendar": chosen.0})));
                }
                ui.label(RichText::new(tl!("Only what differs from it is the resource's own.")).color(t.text_dim));
            });
        }
        None => {
            let what = tl!("Calendar \"{name}\" is a base calendar.").replace("{name}", base_name);
            ui.label(RichText::new(what).color(t.text_dim));
        }
    }
}

fn week_tab(
    ui: &mut egui::Ui,
    form: &mut WorkingTimeForm,
    set: &[Vec<WorkingTime>; 7],
    resource: Option<&Resource>,
    on: &dyn Fn(Value) -> Value,
    asked: &mut Asked,
    t: &Tokens,
) {
    ui.label(RichText::new(tl!("Working days")).strong());
    let set_working: [bool; 7] = std::array::from_fn(|i| set.get(i).is_some_and(|t| !t.is_empty()));
    let mut working = set_working;
    ui.horizontal(|ui| {
        for (w, name) in working.iter_mut().zip(WEEKDAYS) {
            ui.checkbox(w, tl!(name));
        }
    });
    if working != set_working {
        let weekdays: Vec<&str> = WEEKDAYS.iter().zip(working).filter(|(_, w)| *w).map(|(n, _)| *n).collect();
        asked.commands.push(("calendar.setWorking", on(json!({ "weekdays": weekdays }))));
    }
    ui.add_space(10.0);
    let mine = resource.is_some_and(|r| r.calendar.week.get(form.day).is_some_and(Option::is_some));
    ui.horizontal(|ui| {
        let label = ui.label(RichText::new(tl!("Working times for")).strong());
        egui::ComboBox::from_id_salt("working_times_day")
            .selected_text(tl!(DAY_NAMES.get(form.day).copied().unwrap_or("")))
            .show_ui(ui, |ui| {
                for (i, name) in DAY_NAMES.iter().enumerate() {
                    ui.selectable_value(&mut form.day, i, tl!(name));
                }
            })
            .response
            .labelled_by(label.id);
        if resource.is_some() {
            ui.label(RichText::new(if mine { tl!("its own") } else { tl!("as the base calendar") }).color(t.text_dim));
        }
    });
    ui.horizontal(|ui| {
        ui.label(tl!("and the same for"));
        for (i, (on, name)) in form.also.iter_mut().zip(WEEKDAYS).enumerate() {
            if i != form.day && ui.add(egui::Button::selectable(*on, tl!(name)).frame_when_inactive(true)).clicked() {
                *on = !*on;
            }
        }
    });
    if form.rows.is_empty() {
        ui.label(RichText::new(tl!("Non-working: add working times to work this day.")).color(t.text_dim));
    }
    let mut remove = None;
    for (i, (from, to)) in form.rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label(tl!("From"));
            ui.add(egui::TextEdit::singleline(from).hint_text("8:00").desired_width(56.0));
            ui.label(tl!("To"));
            ui.add(egui::TextEdit::singleline(to).hint_text("12:00").desired_width(56.0));
            if ui.small_button(tl!("Delete")).on_hover_text(tl!("Delete these working times")).clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        form.rows.remove(i);
    }
    let weekday = WEEKDAYS.get(form.day).copied().unwrap_or("Mon");
    ui.horizontal(|ui| {
        if ui.add_enabled(form.rows.len() < MAX_WORKING_TIMES, egui::Button::new(tl!("Add Times"))).clicked() {
            form.rows.push((String::new(), String::new()));
        }
        if ui.button(tl!("Apply")).clicked() {
            match form.week_params() {
                Ok(params) => asked.commands.push(("calendar.setWorkingTimes", on(params))),
                Err(why) => asked.invalid = Some(why),
            }
        }
        if mine && ui.button(tl!("Use Base Times")).on_hover_text(tl!("This weekday follows the base calendar again")).clicked() {
            asked.commands.push(("calendar.setWorkingTimes", on(json!({"weekday": weekday, "fromProject": true}))));
        }
    });
}

/// Single days of the calendar: how many, and `n` of them after `skip`.
type SingleDays<'a> = (usize, &'a dyn Fn(usize, usize) -> Vec<(Date, Vec<WorkingTime>)>);

fn exceptions_tab(
    ui: &mut egui::Ui,
    form: &mut ExceptionForm,
    rules: &Rules,
    (single, days): SingleDays<'_>,
    on: &dyn Fn(Value) -> Value,
    asked: &mut Asked,
    t: &Tokens,
) {
    let named = rules.exceptions();
    let count = named.len().saturating_add(single);
    if count == 0 {
        ui.label(RichText::new(tl!("None: every day follows its working week.")).color(t.text_dim));
    } else {
        let row_h = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical().max_height(150.0).show_rows(ui, row_h, count, |ui, range| {
            egui::Grid::new("exceptions").striped(true).num_columns(5).spacing([12.0, 4.0]).show(ui, |ui| {
                for (i, e) in named.iter().enumerate().skip(range.start).take(range.len()) {
                    ui.horizontal(|ui| {
                        ui.set_width(130.0);
                        ui.add(egui::Label::new(e.name.as_str()).truncate()).on_hover_text(e.name.as_str());
                    });
                    ui.label(if e.start == e.finish { dates::show(e.start) } else { dates::span(e.start, e.finish) });
                    ui.label(RichText::new(recurrence_text(e)).color(t.text_dim));
                    ui.label(if e.times.is_empty() { tl!("Non-working").to_owned() } else { times_text(&e.times) });
                    ui.horizontal(|ui| {
                        if ui.small_button(tl!("Edit")).clicked() {
                            *form = ExceptionForm::of(i, e);
                        }
                        if ui.small_button(tl!("Remove")).clicked() {
                            asked.commands.push(("calendar.removeException", on(json!({"index": i.saturating_add(1)}))));
                            asked.clear = true;
                        }
                    });
                    ui.end_row();
                }
                let skip = range.start.saturating_sub(named.len());
                let shown = range.end.saturating_sub(named.len().max(range.start));
                for (date, set) in days(skip, shown) {
                    ui.label(RichText::new(tl!("(no name)")).color(t.text_dim));
                    ui.label(date.to_string());
                    ui.label(RichText::new(tl!(WEEKDAYS.get(usize::from(date.weekday())).copied().unwrap_or(""))).color(t.text_dim));
                    ui.label(if set.is_empty() { tl!("Non-working").to_owned() } else { times_text(&set) });
                    if ui.small_button(tl!("Remove")).clicked() {
                        asked.commands.push(("calendar.removeException", on(json!({"date": date.to_string()}))));
                    }
                    ui.end_row();
                }
            });
        });
    }
    ui.add_space(8.0);
    ui.label(RichText::new(if form.index.is_some() { tl!("Change exception") } else { tl!("New exception") }).strong());
    let mut enter = false;
    let mut text = |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str, width: f32| {
        let l = ui.label(tl!(label));
        let r = ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(width)).labelled_by(l.id);
        enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        r.changed()
    };
    ui.horizontal(|ui| {
        text(ui, "Name", &mut form.name, "", 130.0);
        let typed = text(ui, "Date", &mut form.date, &dates::hint(), 98.0) | text(ui, "Finish", &mut form.finish, tl!("same day"), 98.0);
        if typed {
            // No longer the month's.
            (form.from_month, form.more) = (false, Vec::new());
        }
    });
    if !form.more.is_empty() {
        let days: Vec<String> = form.more.iter().map(|(a, b)| if a == b { dates::show(*a) } else { dates::span(*a, *b) }).collect();
        let text = tl!("and {days}").replace("{days}", &days.join(", "));
        ui.add(egui::Label::new(RichText::new(text.as_str()).color(t.text_dim)).truncate()).on_hover_text(text);
    }
    ui.horizontal(|ui| {
        ui.radio_value(&mut form.working, false, tl!("Non-working"));
        ui.radio_value(&mut form.working, true, tl!("Working"));
        if form.working {
            text(ui, "Hours", &mut form.times, "8:00-12:00, 13:00-17:00", 190.0);
        }
    });
    ui.add_enabled_ui(form.more.is_empty(), |ui| {
        ui.horizontal(|ui| {
            ui.label(tl!("Repeats"));
            for (r, name) in REPEATS {
                ui.radio_value(&mut form.repeat, r, tl!(name));
            }
        });
        ui.horizontal(|ui| recurrence_row(ui, form));
        ui.horizontal(|ui| {
            text(ui, "End after", &mut form.occurrences, "", 40.0);
            ui.label(tl!("occurrences (blank: by the finish date)"));
        });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let typed = !form.date.trim().is_empty();
        let name = if form.index.is_some() { tl!("Save Exception") } else { tl!("Add Exception") };
        if (ui.add_enabled(typed, egui::Button::new(name)).clicked() || enter) && typed {
            match form.params() {
                Ok(params) => {
                    asked.commands.push(("calendar.addException", on(params)));
                    asked.clear = true;
                }
                Err(why) => asked.invalid = Some(why),
            }
        }
        if form.index.is_some() && ui.button(tl!("Cancel")).clicked() {
            *form = ExceptionForm::default();
        }
    });
}

/// How often, and on which days.
pub(crate) fn recurrence_row(ui: &mut egui::Ui, form: &mut ExceptionForm) {
    let unit = match form.repeat {
        Repeat::Daily => "days",
        Repeat::Weekly => "weeks on",
        Repeat::Monthly => "months on",
        Repeat::Yearly => "",
    };
    if form.repeat != Repeat::Yearly {
        let l = ui.label(tl!("Every"));
        ui.add(egui::DragValue::new(&mut form.every).range(1..=999)).labelled_by(l.id);
        ui.label(tl!(unit));
    }
    match form.repeat {
        Repeat::Daily => {}
        Repeat::Weekly => {
            for (on, name) in form.days.iter_mut().zip(WEEKDAYS) {
                ui.toggle_value(on, tl!(name));
            }
        }
        Repeat::Monthly | Repeat::Yearly => {
            ui.radio_value(&mut form.by_day, true, tl!("Day"));
            ui.add_enabled(form.by_day, egui::DragValue::new(&mut form.day).range(1..=31));
            ui.radio_value(&mut form.by_day, false, tl!("The"));
            ui.add_enabled_ui(!form.by_day, |ui| {
                egui::ComboBox::from_id_salt("exception_nth").width(64.0).selected_text(tl!(NTHS.get(form.nth).map_or("", |n| n.1))).show_ui(
                    ui,
                    |ui| {
                        for (i, (_, name, _)) in NTHS.iter().enumerate() {
                            ui.selectable_value(&mut form.nth, i, tl!(name));
                        }
                    },
                );
                egui::ComboBox::from_id_salt("exception_item").width(88.0).selected_text(tl!(ITEMS.get(form.item).map_or("", |n| n.1))).show_ui(
                    ui,
                    |ui| {
                        for (i, (_, name, _)) in ITEMS.iter().enumerate() {
                            ui.selectable_value(&mut form.item, i, tl!(name));
                        }
                    },
                );
            });
            if form.repeat == Repeat::Yearly {
                let l = ui.label(tl!("of"));
                let shown = usize::try_from(form.month).ok().and_then(|m| MONTHS.get(m.checked_sub(1)?)).copied().unwrap_or("");
                egui::ComboBox::from_id_salt("exception_month")
                    .width(88.0)
                    .selected_text(tl!(shown))
                    .show_ui(ui, |ui| {
                        for (m, name) in (1u32..).zip(MONTHS) {
                            ui.selectable_value(&mut form.month, m, tl!(name));
                        }
                    })
                    .response
                    .labelled_by(l.id);
            }
        }
    }
}

/// A calendar's work weeks as `calendar.setWorkWeeks` takes them.
fn weeks_json(rules: &Rules) -> Vec<Value> {
    rules
        .work_weeks()
        .iter()
        .map(|w| {
            let days: serde_json::Map<String, Value> = WEEKDAYS
                .iter()
                .zip(&w.week)
                .filter_map(|(d, t)| Some(((*d).to_owned(), json!(t.as_ref()?.iter().map(ToString::to_string).collect::<Vec<_>>()))))
                .collect();
            json!({"name": w.name, "start": w.start.to_string(), "finish": w.finish.to_string(), "days": days})
        })
        .collect()
}

fn work_weeks_tab(ui: &mut egui::Ui, form: &mut WorkWeekForm, rules: &Rules, on: &dyn Fn(Value) -> Value, asked: &mut Asked, t: &Tokens) {
    if rules.work_weeks().is_empty() {
        ui.label(RichText::new(tl!("None: the working week applies all year.")).color(t.text_dim));
    }
    egui::ScrollArea::vertical().max_height(100.0).show(ui, |ui| {
        egui::Grid::new("work_weeks").striped(true).num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
            for (i, w) in rules.work_weeks().iter().enumerate() {
                ui.label(w.name.as_str());
                ui.label(dates::span(w.start, w.finish));
                ui.horizontal(|ui| {
                    if ui.small_button(tl!("Edit")).clicked() {
                        *form = WorkWeekForm::of(i, w);
                    }
                    if ui.small_button(tl!("Remove")).clicked() {
                        let mut weeks = weeks_json(rules);
                        if i < weeks.len() {
                            weeks.remove(i);
                        }
                        asked.commands.push(("calendar.setWorkWeeks", on(json!({ "weeks": weeks }))));
                        asked.clear = true;
                    }
                });
                ui.end_row();
            }
        });
    });
    ui.add_space(8.0);
    ui.label(RichText::new(if form.index.is_some() { tl!("Change work week") } else { tl!("New work week") }).strong());
    let day = dates::hint();
    ui.horizontal(|ui| {
        for (label, value, hint, width) in
            [("Name", &mut form.name, "", 130.0), ("Start", &mut form.start, day.as_str(), 98.0), ("Finish", &mut form.finish, day.as_str(), 98.0)]
        {
            let l = ui.label(tl!(label));
            ui.add(egui::TextEdit::singleline(value).hint_text(tl!(hint)).desired_width(width)).labelled_by(l.id);
        }
    });
    egui::Grid::new("work_week_days").num_columns(3).spacing([12.0, 4.0]).show(ui, |ui| {
        for (name, (choice, times)) in DAY_NAMES.iter().zip(form.days.iter_mut()) {
            let l = ui.label(tl!(name));
            let label = |c: DayChoice| match c {
                DayChoice::Default => tl!("Default times"),
                DayChoice::Off => tl!("Non-working"),
                DayChoice::Times => tl!("These times"),
            };
            egui::ComboBox::from_id_salt(("work_week_day", *name))
                .selected_text(label(*choice))
                .show_ui(ui, |ui| {
                    for c in [DayChoice::Default, DayChoice::Off, DayChoice::Times] {
                        ui.selectable_value(choice, c, label(c));
                    }
                })
                .response
                .labelled_by(l.id);
            if *choice == DayChoice::Times {
                ui.add(egui::TextEdit::singleline(times).hint_text("8:00-12:00, 13:00-17:00").desired_width(190.0)).labelled_by(l.id);
            }
            ui.end_row();
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let typed = !form.start.trim().is_empty() && !form.finish.trim().is_empty();
        let name = if form.index.is_some() { tl!("Save Work Week") } else { tl!("Add Work Week") };
        if ui.add_enabled(typed, egui::Button::new(name)).clicked() {
            match form.weeks(rules) {
                Ok(params) => {
                    asked.commands.push(("calendar.setWorkWeeks", on(params)));
                    asked.clear = true;
                }
                Err(why) => asked.invalid = Some(why),
            }
        }
        if form.index.is_some() && ui.button(tl!("Cancel")).clicked() {
            *form = WorkWeekForm::default();
        }
    });
}

fn typed_week(form: &WorkWeekForm) -> Result<Value, &'static str> {
    let mut days = serde_json::Map::new();
    for (day, (choice, times)) in WEEKDAYS.iter().zip(&form.days) {
        let times = match choice {
            DayChoice::Default => continue,
            DayChoice::Off => Vec::new(),
            DayChoice::Times => listed_times(times)?,
        };
        days.insert((*day).to_owned(), json!(times));
    }
    Ok(json!({"name": form.name.trim(), "start": dates::typed(&form.start), "finish": dates::typed(&form.finish), "days": days}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn window() -> Harness<'static, App> {
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h
    }

    fn click(h: &mut Harness<App>, label: &str) {
        h.query_all_by_label(label).last().unwrap().click();
        h.run_steps(4);
    }

    fn day(h: &mut Harness<App>, n: u32, keys: Modifiers) {
        h.get_by_label_contains(&format!("2026-11-{n:02}: ")).click_modifiers(keys);
        h.run_steps(3);
    }

    fn type_in(h: &mut Harness<App>, label: &str, text: &str) {
        h.get_by_label(label).focus();
        h.run_steps(1);
        h.get_by_label(label).type_text(text);
        h.run_steps(2);
    }

    #[test]
    fn days_picked_together_become_exceptions_in_one_step() {
        let mut h = window();
        let before = h.state().session.project.clone();
        click(&mut h, "Exceptions");
        day(&mut h, 4, Modifiers::NONE);
        day(&mut h, 6, Modifiers::SHIFT);
        day(&mut h, 10, Modifiers::COMMAND);
        let rules = h.state().session.project.calendar.rules().clone();
        assert!(!h.state().working_time.as_ref().unwrap().exception.waits(&rules), "days picked alone are nothing typed");
        day(&mut h, 12, Modifiers::COMMAND);
        day(&mut h, 12, Modifiers::COMMAND);
        assert!(h.query_by_label_contains("4 days picked").is_some());
        // A repeat set before goes, as days apart have none.
        day(&mut h, 4, Modifiers::NONE);
        let form = h.state_mut().working_time.as_mut().unwrap();
        (form.exception.repeat, form.exception.every, form.exception.occurrences) = (super::Repeat::Weekly, 2, "3".into());
        form.exception.days[1] = true;
        h.run_steps(2);
        day(&mut h, 6, Modifiers::SHIFT);
        day(&mut h, 10, Modifiers::COMMAND);
        type_in(&mut h, "Name", "Fair");
        click(&mut h, "Add Exception");
        let rules = h.state().session.project.calendar.rules().clone();
        let days: Vec<String> = rules.exceptions().iter().map(|e| format!("{} {} {}", e.name, e.start, e.finish)).collect();
        assert_eq!(days, ["Fair 2026-11-04 2026-11-06", "Fair 2026-11-10 2026-11-10"], "{}", h.state().status);
        h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        assert_eq!(h.state().session.project, before);
    }

    #[test]
    fn several_weekdays_are_given_the_same_times() {
        let mut h = window();
        let form = h.state_mut().working_time.as_mut().unwrap();
        form.rows = vec![("7:00".into(), "11:00".into())];
        (form.also[1], form.also[4]) = (true, true);
        h.run_steps(2);
        click(&mut h, "Apply");
        let hours: Vec<usize> = (0..5).map(|i| h.state().session.project.calendar.weekday_times(i).len()).collect();
        assert_eq!(hours, [1, 1, 2, 2, 1]);
        assert_eq!(h.state().working_time.as_ref().unwrap().also, [false; 7]);
    }

    #[test]
    fn hours_waiting_outlast_another_change() {
        let mut h = window();
        let form = h.state_mut().working_time.as_mut().unwrap();
        form.rows = vec![("7:00".into(), "11:00".into())];
        form.also[5] = true;
        h.run_steps(2);
        // Thursday off, among Working days: the first is over the month.
        h.query_all_by_label("Thu").nth(1).unwrap().click();
        h.run_steps(4);
        assert!(h.state().session.project.calendar.weekday_times(3).is_empty());
        click(&mut h, "Close");
        click(&mut h, "Yes");
        let hours: Vec<usize> = (0..6).map(|i| h.state().session.project.calendar.weekday_times(i).len()).collect();
        assert_eq!(hours, [1, 2, 2, 0, 2, 1]);
    }

    #[test]
    fn the_one_day_left_picked_is_the_one_described() {
        let mut h = window();
        day(&mut h, 4, Modifiers::NONE);
        day(&mut h, 8, Modifiers::COMMAND);
        day(&mut h, 8, Modifiers::COMMAND);
        assert!(h.query_by_label_contains("Working times for 2026-11-04").is_some());
    }

    #[test]
    fn what_was_saved_isnt_saved_again_when_the_rest_is_put_right() {
        let mut h = window();
        let form = h.state_mut().working_time.as_mut().unwrap();
        // Another weekday ticked is something typed.
        form.also[5] = true;
        (form.exception.name, form.exception.date) = ("Fair".into(), "2026-11-04".into());
        (form.work_week.name, form.work_week.start, form.work_week.finish) = ("Rush".into(), "soon".into(), "2026-11-06".into());
        h.run_steps(2);
        click(&mut h, "Close");
        click(&mut h, "Yes");
        assert!(h.state().working_time.is_some() && !h.state().status.is_empty());
        h.state_mut().working_time.as_mut().unwrap().work_week.start = "2026-11-02".into();
        h.run_steps(2);
        click(&mut h, "Close");
        click(&mut h, "Yes");
        assert!(h.state().working_time.is_none(), "{}", h.state().status);
        let c = &h.state().session.project.calendar;
        assert_eq!((c.rules().exceptions().len(), c.rules().work_weeks().len(), c.weekday_times(5).len()), (1, 1, 2));
    }

    #[test]
    fn what_is_typed_is_asked_about_before_it_goes() {
        let asked = "Do you want to save the changes you typed for the calendar Standard?";
        let mut h = window();
        // Days picked alone are nothing typed.
        click(&mut h, "Exceptions");
        day(&mut h, 4, Modifiers::NONE);
        click(&mut h, "Close");
        assert!(h.state().working_time.is_none());

        h.state_mut().open_change_working_time();
        h.run_steps(3);
        click(&mut h, "Exceptions");
        type_in(&mut h, "Name", "Fair");
        type_in(&mut h, "Date", "soon");
        let before = h.state().session.project.clone();
        click(&mut h, "Close");
        assert!(h.query_by_label(asked).is_some());
        click(&mut h, "Cancel");
        assert!(h.query_by_label(asked).is_none() && h.state().working_time.is_some());
        // What can't be applied says why and stays.
        click(&mut h, "Close");
        click(&mut h, "Yes");
        assert!(h.state().working_time.is_some() && !h.state().status.is_empty());
        assert_eq!(h.state().session.project, before);
        // Another calendar: only once what was typed is applied.
        let priya = Some(CalendarOf::Resource(projectcraft_engine::model::ResourceId(1)));
        h.state_mut().working_time.as_mut().unwrap().exception.date = "2026-11-04".into();
        click(&mut h, "For calendar");
        click(&mut h, "Priya Shah");
        assert!(h.query_by_label(asked).is_some());
        assert_eq!(h.state().working_time.as_ref().unwrap().shown, None);
        click(&mut h, "Yes");
        assert_eq!(h.state().working_time.as_ref().unwrap().shown, priya);
        assert_eq!(h.state().session.project.calendar.rules().exceptions().len(), 1);
        // No drops it.
        let before = h.state().session.project.clone();
        type_in(&mut h, "Name", "Leave");
        click(&mut h, "Close");
        click(&mut h, "No");
        assert!(h.state().working_time.is_none());
        assert_eq!(h.state().session.project, before);
    }
}
