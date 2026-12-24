//! Reading the `calendar.*` commands' params: which calendar they change, and the named
//! exceptions and work weeks they set. The commands themselves are in the registry.

use serde_json::{Value, json};

use crate::model::{self, CalendarException, CalendarId, CalendarOf, DayItem, Nth, Recurrence, WorkWeek};
use crate::{CmdError, WEEKDAYS, date, date_param, object, opt_resource_param, str_param, times, times_param, weekdays_param};

const NTH: [(&str, Nth); 5] = [("first", Nth::First), ("second", Nth::Second), ("third", Nth::Third), ("fourth", Nth::Fourth), ("last", Nth::Last)];
const ITEMS: [(&str, DayItem); 10] = [
    ("day", DayItem::Day),
    ("weekday", DayItem::Weekday),
    ("weekendDay", DayItem::WeekendDay),
    ("Mon", DayItem::Monday),
    ("Tue", DayItem::Tuesday),
    ("Wed", DayItem::Wednesday),
    ("Thu", DayItem::Thursday),
    ("Fri", DayItem::Friday),
    ("Sat", DayItem::Saturday),
    ("Sun", DayItem::Sunday),
];

pub(crate) fn calendar_id(what: &str) -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": format!("a base calendar's Unique ID{what}")})
}

pub(crate) fn opt_calendar_param(v: &Value, k: &str) -> Result<Option<CalendarId>, CmdError> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(|n| Some(CalendarId(n)))
            .ok_or_else(|| CmdError::Params(format!("`{k}` must be a calendar's Unique ID"))),
    }
}

pub(crate) fn calendar_param(v: &Value, k: &str) -> Result<CalendarId, CmdError> {
    opt_calendar_param(v, k)?.ok_or_else(|| CmdError::Params(format!("`{k}` (a calendar's Unique ID) is required")))
}

/// The calendar a command changes: `resource`'s, `calendar`, or the project calendar.
pub(crate) fn target(p: &model::Project, v: &Value) -> Result<CalendarOf, CmdError> {
    match (opt_resource_param(v, "resource")?, opt_calendar_param(v, "calendar")?) {
        (Some(_), Some(_)) => Err(CmdError::Params("give `resource` or `calendar`, not both".into())),
        (Some(r), None) => Ok(CalendarOf::Resource(r)),
        (None, c) => Ok(CalendarOf::Base(c.unwrap_or(p.calendar_id))),
    }
}

pub(crate) fn recurrence() -> Value {
    json!({
        "type": "object",
        "description": "how it repeats from `date` to `finish`: {\"type\": \"daily\"|\"weekly\"|\"monthly\"|\"yearly\", \"every\": n (days, weeks or months; 1 if absent), \"days\": [\"Mon\", …] (weekly), \"day\": 1-31, or \"nth\": \"first\"…\"fourth\"|\"last\" with \"item\": \"day\"|\"weekday\"|\"weekendDay\"|\"Mon\"… (monthly, yearly), \"month\": 1-12 (yearly)}. Absent: every day",
    })
}

/// A whole number of 1 or more; `default` when absent.
fn count(v: &Value, k: &str, default: Option<u32>) -> Result<u32, CmdError> {
    match (v.get(k), default) {
        (None, Some(d)) => Ok(d),
        (n, _) => n
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| CmdError::Params(format!("`{k}` must be a whole number of 1 or more"))),
    }
}

fn one_of<T: Copy>(v: &Value, k: &str, all: &[(&str, T)]) -> Result<T, CmdError> {
    let text = str_param(v, k)?;
    all.iter().find(|(n, _)| *n == text).map(|(_, t)| *t).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|(n, _)| *n).collect();
        CmdError::Params(format!("`{k}` must be one of {}", names.join(", ")))
    })
}

fn recurrence_param(v: &Value) -> Result<Recurrence, CmdError> {
    let Some(r) = v.get("recurrence").filter(|r| !r.is_null()) else { return Ok(Recurrence::default()) };
    let known = ["type", "every", "days", "day", "nth", "item", "month"];
    if let Some(k) = r.as_object().into_iter().flatten().map(|(k, _)| k).find(|k| !known.contains(&k.as_str())) {
        let k: String = k.chars().take(60).collect();
        return Err(CmdError::Params(format!("unknown `recurrence` param `{k}`; expected {}", known.join(", "))));
    }
    let by_day = r.get("day").is_some();
    Ok(match str_param(r, "type")? {
        "daily" => Recurrence::Daily { every: count(r, "every", Some(1))? },
        "weekly" => {
            let days = weekdays_param(&json!({"weekdays": r.get("days").cloned().unwrap_or(Value::Null)}))?;
            // Weeks run from Sunday, as in Microsoft Project unless set otherwise.
            Recurrence::Weekly { every: count(r, "every", Some(1))?, days, week_start: 6 }
        }
        "monthly" if by_day => Recurrence::MonthlyDay { every: count(r, "every", Some(1))?, day: count(r, "day", None)? },
        "monthly" => Recurrence::MonthlyNth { every: count(r, "every", Some(1))?, nth: one_of(r, "nth", &NTH)?, item: one_of(r, "item", &ITEMS)? },
        "yearly" if by_day => Recurrence::YearlyDay { month: count(r, "month", None)?, day: count(r, "day", None)? },
        "yearly" => Recurrence::YearlyNth { month: count(r, "month", None)?, nth: one_of(r, "nth", &NTH)?, item: one_of(r, "item", &ITEMS)? },
        _ => return Err(CmdError::Params("`recurrence.type` must be one of daily, weekly, monthly, yearly".into())),
    })
}

/// The `name` param, `or` when absent or blank.
fn name_param(v: &Value, or: &str) -> String {
    let name = v.get("name").and_then(Value::as_str).unwrap_or("").trim();
    if name.is_empty() { or.into() } else { name.into() }
}

/// The position param `index`, 1 first, as an index.
pub(crate) fn index_param(v: &Value) -> Result<Option<usize>, CmdError> {
    match v.get("index") {
        None => Ok(None),
        Some(_) => Ok(usize::try_from(count(v, "index", None)?).ok().and_then(|n| n.checked_sub(1))),
    }
}

/// `calendar.addException`'s params as a named exception; `None` when they describe a plain day.
pub(crate) fn rule_param(v: &Value, times: Vec<model::WorkingTime>) -> Result<Option<CalendarException>, CmdError> {
    if !["name", "finish", "occurrences", "recurrence", "index"].iter().any(|k| v.get(k).is_some()) {
        return Ok(None);
    }
    let start = date_param(v, "date")?;
    let occurrences = v.get("occurrences").map(|_| count(v, "occurrences", None)).transpose()?;
    let recurrence = recurrence_param(v)?;
    let finish = match (v.get("finish"), occurrences) {
        (Some(_), _) => date_param(v, "finish")?,
        (None, Some(_)) => {
            // Ended by its occurrences: the last one's day.
            let e = CalendarException { name: "Exception".into(), start, finish: model::rule_dates().1, occurrences, recurrence, times: Vec::new() };
            e.days(&mut 0)?.last().copied().unwrap_or(start)
        }
        (None, None) => start,
    };
    let name = name_param(v, "Exception");
    Ok(Some(CalendarException { name, start, finish, occurrences, recurrence, times }))
}

pub(crate) fn work_weeks() -> Value {
    json!({
        "type": "array",
        "description": "every work week of the calendar, replacing those it has: [{\"name\": \"Summer hours\", \"start\": \"2026-07-01\", \"finish\": \"2026-08-31\", \"days\": {\"Mon\": [\"7:00-13:00\"], \"Fri\": []}}]. A weekday not named keeps the default week; an empty list is a day off. They can't overlap",
    })
}

pub(crate) fn work_weeks_param(v: &Value) -> Result<Vec<WorkWeek>, CmdError> {
    let list = v.get("weeks").and_then(Value::as_array).ok_or_else(|| CmdError::Params("`weeks` (a list) is required".into()))?;
    if list.len() > model::MAX_RULES {
        return Err(CmdError::Params(format!("a calendar holds at most {} work weeks", model::MAX_RULES)));
    }
    let schema =
        object(json!({"name": {"type": "string"}, "start": date(), "finish": date(), "days": {"type": "object"}}), &["start", "finish", "days"]);
    list.iter()
        .map(|w| {
            crate::check_params(&schema, w)?;
            let mut week: [Option<Vec<model::WorkingTime>>; 7] = Default::default();
            for (day, t) in w.get("days").and_then(Value::as_object).into_iter().flatten() {
                let slot = WEEKDAYS.iter().position(|d| d == day).and_then(|i| week.get_mut(i));
                *slot.ok_or_else(|| CmdError::Params(format!("`days` is by weekday: {}", WEEKDAYS.join(", "))))? =
                    Some(times_param(&json!({"times": t}))?);
            }
            let name = name_param(w, "Work week");
            Ok(WorkWeek { name, start: date_param(w, "start")?, finish: date_param(w, "finish")?, week })
        })
        .collect()
}

/// `calendar.addException`'s params.
pub(crate) fn exception_schema(resource: Value) -> Value {
    object(
        json!({
            "date": date(),
            "working": {"type": "boolean", "description": "true makes the day worked (an overtime Saturday); false makes it non-working (a holiday); absent, the day is worked if it has times"},
            "times": times("a working day's times, e.g. [\"9:00-13:00\"]; absent, the default 8:00-12:00 and 13:00-17:00"),
            "name": {"type": "string", "description": "e.g. \"Summer shutdown\""},
            "finish": {"type": "string", "format": "date", "description": "YYYY-MM-DD: the last day it can cover; absent, `date` alone, or as far as `occurrences` go"},
            "occurrences": {"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": "ends after this many"},
            "recurrence": recurrence(),
            "index": {"type": "integer", "minimum": 1, "maximum": model::MAX_RULES, "description": "replaces the named exception at this position (1 first) instead of adding one"},
            "resource": resource,
            "calendar": calendar_id(" to change; absent, the project calendar"),
        }),
        &["date"],
    )
}
