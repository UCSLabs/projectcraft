//! Formulas in custom fields, as Microsoft Project's: Visual Basic's operators and the functions
//! Project documents, over the task's or the resource's own fields (`[Finish Variance] / [Minutes Per Day]`).
//! Worked out from the schedule and never read by it, so no formula moves a date. A formula that
//! can't be worked out for one shows `#ERROR` there.
//!
//! Dates are Visual Basic's: days since 30 December 1899, the time as a fraction. Durations and
//! work are minutes, money is in whole units. Text compares without case.

use std::cell::Cell;
use std::cmp::Ordering;

use std::collections::BTreeMap;

use crate::custom::MAX_FIELD_NUMBER;
use crate::details::one_line;
use crate::{
    Calendar, Column, CustomField, Date, DurationUnit, FULL_TIME, FieldKind, FieldTable, FieldValue, FieldValues, MAX_FIELD_TEXT, MAX_MINUTES,
    MAX_MONEY, ModelError, Moment, Project, ResourceFigure, ResourceId, ResourceTotals, ResourceType, RowField, SheetText, duration_text,
    parse_duration,
};

/// Most characters of a formula.
pub const MAX_FORMULA: usize = 10_000;
/// What a cell shows when its formula can't be worked out.
pub const FORMULA_ERROR: &str = "#ERROR";
/// How deep a formula's operators, brackets and functions go.
const MAX_DEPTH: usize = 100;
/// Longest text a formula works with.
const MAX_TEXT: usize = 10_000;
/// Steps all of a project's formulas may take together: a bound for a hostile file.
const MAX_STEPS: u64 = 30_000_000;
/// Days a date is moved through looking for working time.
const MAX_SEARCH: usize = 20_000;
/// Project's date for no date, `ProjDateValue("NA")`: later than any.
const NA: f64 = 4_294_967_296.0;

#[derive(Debug, Clone, PartialEq)]
enum V {
    Num(f64),
    Date(f64),
    Bool(bool),
    Text(String),
}

/// Something of the task or the project a formula reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ref {
    Row(RowField),
    Custom(CustomField),
    Own(Own),
    /// Of a resource.
    Resource(Res),
    /// Of a baseline slot.
    Baseline(u8, Part),
    Variance(Part),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Start,
    Finish,
    Duration,
    Work,
    Cost,
}

const PARTS: [(&str, Part); 5] =
    [("Start", Part::Start), ("Finish", Part::Finish), ("Duration", Part::Duration), ("Work", Part::Work), ("Cost", Part::Cost)];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Own {
    Name,
    UniqueId,
    OutlineLevel,
    Notes,
    ActualCost,
    RemainingCost,
    ActualWork,
    RemainingWork,
    ActualDuration,
    RemainingDuration,
    FreeSlack,
    LateStart,
    LateFinish,
    PercentWork,
    CurrentDate,
    StatusDate,
    ProjectStart,
    ProjectFinish,
    MinutesPerDay,
    MinutesPerWeek,
    DaysPerMonth,
}

const OWN: [(&str, Own); 21] = [
    ("Name", Own::Name),
    ("Unique ID", Own::UniqueId),
    ("Outline Level", Own::OutlineLevel),
    ("Notes", Own::Notes),
    ("Actual Cost", Own::ActualCost),
    ("Remaining Cost", Own::RemainingCost),
    ("Actual Work", Own::ActualWork),
    ("Remaining Work", Own::RemainingWork),
    ("Actual Duration", Own::ActualDuration),
    ("Remaining Duration", Own::RemainingDuration),
    ("Free Slack", Own::FreeSlack),
    ("Late Start", Own::LateStart),
    ("Late Finish", Own::LateFinish),
    ("% Work Complete", Own::PercentWork),
    ("Current Date", Own::CurrentDate),
    ("Status Date", Own::StatusDate),
    ("Project Start", Own::ProjectStart),
    ("Project Finish", Own::ProjectFinish),
    ("Minutes Per Day", Own::MinutesPerDay),
    ("Minutes Per Week", Own::MinutesPerWeek),
    ("Days Per Month", Own::DaysPerMonth),
];

/// Something of a resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Res {
    Id,
    Name,
    UniqueId,
    Initials,
    Group,
    Type,
    MaterialLabel,
    Notes,
    MaxUnits,
    StandardRate,
    OvertimeRate,
    CostPerUse,
    Figure(ResourceFigure),
}

const RES: [(&str, Res); 28] = [
    ("ID", Res::Id),
    ("Name", Res::Name),
    ("Unique ID", Res::UniqueId),
    ("Initials", Res::Initials),
    ("Group", Res::Group),
    ("Type", Res::Type),
    ("Material Label", Res::MaterialLabel),
    ("Notes", Res::Notes),
    ("Max Units", Res::MaxUnits),
    ("Standard Rate", Res::StandardRate),
    ("Overtime Rate", Res::OvertimeRate),
    ("Cost Per Use", Res::CostPerUse),
    ("% Work Complete", Res::Figure(ResourceFigure::PercentWorkComplete)),
    ("Work", Res::Figure(ResourceFigure::Work)),
    ("Overtime Work", Res::Figure(ResourceFigure::OvertimeWork)),
    ("Baseline Work", Res::Figure(ResourceFigure::BaselineWork)),
    ("Work Variance", Res::Figure(ResourceFigure::WorkVariance)),
    ("Actual Work", Res::Figure(ResourceFigure::ActualWork)),
    ("Remaining Work", Res::Figure(ResourceFigure::RemainingWork)),
    ("Cost", Res::Figure(ResourceFigure::Cost)),
    ("Baseline Cost", Res::Figure(ResourceFigure::BaselineCost)),
    ("Cost Variance", Res::Figure(ResourceFigure::CostVariance)),
    ("Actual Cost", Res::Figure(ResourceFigure::ActualCost)),
    ("Remaining Cost", Res::Figure(ResourceFigure::RemainingCost)),
    ("Budget Work", Res::Figure(ResourceFigure::BudgetWork)),
    ("Budget Cost", Res::Figure(ResourceFigure::BudgetCost)),
    ("Baseline Budget Work", Res::Figure(ResourceFigure::BaselineBudgetWork)),
    ("Baseline Budget Cost", Res::Figure(ResourceFigure::BaselineBudgetCost)),
];

impl Own {
    /// Whether it is the project's, the same for a task and a resource.
    fn of_project(self) -> bool {
        matches!(
            self,
            Own::CurrentDate
                | Own::StatusDate
                | Own::ProjectStart
                | Own::ProjectFinish
                | Own::MinutesPerDay
                | Own::MinutesPerWeek
                | Own::DaysPerMonth
        )
    }
}

/// Every field a formula of `table`'s can read but the custom ones, by name.
pub fn formula_fields(table: FieldTable) -> Vec<String> {
    if table == FieldTable::Resource {
        let own = OWN.iter().filter(|(_, o)| o.of_project()).map(|(n, _)| (*n).to_owned());
        return RES.iter().map(|(n, _)| (*n).to_owned()).chain(own).collect();
    }
    let own = OWN.iter().map(|(n, _)| (*n).to_owned());
    let rows = RowField::all().filter(|f| *f != RowField::Name).map(|f| f.name().to_owned());
    let slots = (0..crate::BASELINE_SLOTS).flat_map(|s| {
        let slot = if s == 0 { String::new() } else { s.to_string() };
        PARTS.iter().map(move |(n, _)| format!("Baseline{slot} {n}"))
    });
    own.chain(rows).chain(PARTS.iter().map(|(n, _)| format!("{n} Variance"))).chain(slots).collect()
}

/// The functions: name, fewest and most arguments, and what they are.
pub const FUNCTIONS: [(&str, usize, usize, &str); 54] = [
    ("Abs", 1, 1, "number"),
    ("Asc", 1, 1, "text"),
    ("CBool", 1, 1, "value"),
    ("CDate", 1, 1, "value"),
    ("CDbl", 1, 1, "value"),
    ("CInt", 1, 1, "value"),
    ("CLng", 1, 1, "value"),
    ("CStr", 1, 1, "value"),
    ("Choose", 2, 50, "number, first, second, ..."),
    ("Chr", 1, 1, "code"),
    ("Date", 0, 0, ""),
    ("DateAdd", 3, 3, "\"d\", number, date"),
    ("DateDiff", 3, 3, "\"d\", from, to"),
    ("DatePart", 2, 2, "\"d\", date"),
    ("DateSerial", 3, 3, "year, month, day"),
    ("DateValue", 1, 1, "text"),
    ("Day", 1, 1, "date"),
    ("Exp", 1, 1, "number"),
    ("Fix", 1, 1, "number"),
    ("Format", 2, 2, "value, \"0.00\""),
    ("Hour", 1, 1, "date"),
    ("IIf", 3, 3, "test, if true, if false"),
    ("InStr", 2, 3, "text, find"),
    ("Int", 1, 1, "number"),
    ("IsDate", 1, 1, "value"),
    ("IsNumeric", 1, 1, "value"),
    ("LCase", 1, 1, "text"),
    ("LTrim", 1, 1, "text"),
    ("Left", 2, 2, "text, length"),
    ("Len", 1, 1, "text"),
    ("Log", 1, 1, "number"),
    ("Mid", 2, 3, "text, from, length"),
    ("Minute", 1, 1, "date"),
    ("Month", 1, 1, "date"),
    ("Now", 0, 0, ""),
    ("ProjDateAdd", 2, 3, "date, duration"),
    ("ProjDateConv", 1, 1, "date"),
    ("ProjDateDiff", 2, 3, "from, to"),
    ("ProjDateSub", 2, 3, "date, duration"),
    ("ProjDateValue", 1, 1, "\"NA\""),
    ("ProjDurConv", 1, 2, "minutes, pjDays"),
    ("ProjDurValue", 1, 1, "\"5d\""),
    ("RTrim", 1, 1, "text"),
    ("Right", 2, 2, "text, length"),
    ("Sgn", 1, 1, "number"),
    ("Space", 1, 1, "number"),
    ("Sqr", 1, 1, "number"),
    ("StrComp", 2, 3, "text, text"),
    ("Switch", 2, 50, "test, value, test, value, ..."),
    ("Trim", 1, 1, "text"),
    ("UCase", 1, 1, "text"),
    ("Val", 1, 1, "text"),
    ("Weekday", 1, 1, "date"),
    ("Year", 1, 1, "date"),
];

/// Units as `ProjDurConv` takes them: Microsoft's published `PjFormatUnit`.
const UNITS: [(&str, f64, DurationUnit); 10] = [
    ("pjMinutes", 3.0, DurationUnit::Minutes),
    ("pjElapsedMinutes", 4.0, DurationUnit::ElapsedMinutes),
    ("pjHours", 5.0, DurationUnit::Hours),
    ("pjElapsedHours", 6.0, DurationUnit::ElapsedHours),
    ("pjDays", 7.0, DurationUnit::Days),
    ("pjElapsedDays", 8.0, DurationUnit::ElapsedDays),
    ("pjWeeks", 9.0, DurationUnit::Weeks),
    ("pjElapsedWeeks", 10.0, DurationUnit::ElapsedWeeks),
    ("pjMonths", 11.0, DurationUnit::Months),
    ("pjElapsedMonths", 12.0, DurationUnit::ElapsedMonths),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Xor,
    Or,
    And,
    Eq,
    Ne,
    Le,
    Ge,
    Lt,
    Gt,
    Join,
    Add,
    Sub,
    Mod,
    Whole,
    Mul,
    Div,
    Pow,
}

const COMPARES: u8 = 5;
const POWER: u8 = 12;

impl Op {
    /// How tightly it binds.
    fn level(self) -> u8 {
        match self {
            Op::Xor => 1,
            Op::Or => 2,
            Op::And => 3,
            Op::Eq | Op::Ne | Op::Le | Op::Ge | Op::Lt | Op::Gt => COMPARES,
            Op::Join => 6,
            Op::Add | Op::Sub => 7,
            Op::Mod => 8,
            Op::Whole => 9,
            Op::Mul | Op::Div => 10,
            Op::Pow => POWER,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Value(V),
    Field(Ref),
    Not(Box<Expr>),
    Minus(Box<Expr>),
    Two(Op, Box<(Expr, Expr)>),
    Call(&'static str, Vec<Expr>),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Value(V),
    Field(String),
    Word(String),
    Op(Op),
    Open,
    Close,
    Comma,
}

fn bad(why: impl std::fmt::Display) -> ModelError {
    ModelError::Invalid(format!("the formula {why}"))
}

fn short(text: &str) -> String {
    text.chars().take(40).collect()
}

/// The formula's parts, with where in the text each starts.
fn tokens(text: &str) -> Result<Vec<(usize, Token)>, ModelError> {
    if text.chars().count() > MAX_FORMULA {
        return Err(bad(format!("is longer than {MAX_FORMULA} characters")));
    }
    let mut out = Vec::new();
    let mut it = text.char_indices().peekable();
    while let Some((at, c)) = it.next() {
        // What comes up to `end`; a doubled one inside is one of it.
        let mut quoted = |end: char, doubled: bool| {
            let mut t = String::new();
            loop {
                match it.next() {
                    Some((_, c)) if c == end => {
                        if !doubled || it.next_if(|(_, c)| *c == end).is_none() {
                            return Ok(t);
                        }
                        t.push(end);
                    }
                    Some((_, c)) => t.push(c),
                    None => return Err(bad(format!("has no closing {end}"))),
                }
            }
        };
        let token = match c {
            c if c.is_whitespace() => continue,
            '"' => Token::Value(V::Text(quoted('"', true)?)),
            '[' => Token::Field(quoted(']', false)?),
            '#' => {
                let t = quoted('#', false)?;
                Token::Value(V::Date(read_date(&t).ok_or_else(|| bad(format!("has no date in #{}#", short(&t))))?))
            }
            '(' => Token::Open,
            ')' => Token::Close,
            ',' => Token::Comma,
            '&' => Token::Op(Op::Join),
            '+' => Token::Op(Op::Add),
            '-' => Token::Op(Op::Sub),
            '*' => Token::Op(Op::Mul),
            '/' => Token::Op(Op::Div),
            '\\' => Token::Op(Op::Whole),
            '^' => Token::Op(Op::Pow),
            '=' => Token::Op(Op::Eq),
            '<' if it.next_if(|(_, c)| *c == '=').is_some() => Token::Op(Op::Le),
            '<' if it.next_if(|(_, c)| *c == '>').is_some() => Token::Op(Op::Ne),
            '<' => Token::Op(Op::Lt),
            '>' if it.next_if(|(_, c)| *c == '=').is_some() => Token::Op(Op::Ge),
            '>' => Token::Op(Op::Gt),
            c if c.is_ascii_digit() || c == '.' => {
                let mut t = String::from(c);
                while let Some((_, c)) = it.next_if(|(_, c)| c.is_ascii_digit() || *c == '.') {
                    t.push(c);
                }
                Token::Value(V::Num(t.parse().map_err(|_| bad(format!("has no number in {:?}", short(&t))))?))
            }
            c if c.is_alphabetic() => {
                let mut t = String::from(c);
                while let Some((_, c)) = it.next_if(|(_, c)| c.is_alphanumeric() || *c == '_') {
                    t.push(c);
                }
                match t.to_ascii_lowercase().as_str() {
                    "and" => Token::Op(Op::And),
                    "or" => Token::Op(Op::Or),
                    "xor" => Token::Op(Op::Xor),
                    "mod" => Token::Op(Op::Mod),
                    "true" | "yes" => Token::Value(V::Bool(true)),
                    "false" | "no" => Token::Value(V::Bool(false)),
                    _ => Token::Word(t),
                }
            }
            c => return Err(bad(format!("can't have {c:?} there"))),
        };
        out.push((at, token));
    }
    Ok(out)
}

struct Parser<'a> {
    p: &'a Project,
    table: FieldTable,
    tokens: std::iter::Peekable<std::vec::IntoIter<(usize, Token)>>,
    nested: usize,
}

/// An expression and how deep it goes.
type Deep = (Expr, usize);

fn deeper(depth: usize) -> Result<usize, ModelError> {
    if depth >= MAX_DEPTH { Err(bad("has too many parts inside each other")) } else { Ok(depth.saturating_add(1)) }
}

/// A formula without the `=` it may be typed with.
fn bare(text: &str) -> &str {
    text.strip_prefix('=').unwrap_or(text).trim()
}

/// The field of the task, the resource or the project called `name`.
fn built_in(table: FieldTable, name: &str) -> Option<Ref> {
    let name = one_line(name);
    if table == FieldTable::Resource {
        let own = RES.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)).map(|(_, r)| Ref::Resource(*r));
        let shared = || OWN.iter().find(|(n, o)| o.of_project() && n.eq_ignore_ascii_case(&name)).map(|(_, o)| Ref::Own(*o));
        return own.or_else(shared);
    }
    if let Some((_, o)) = OWN.iter().find(|(n, _)| n.eq_ignore_ascii_case(&name)) {
        return Some(Ref::Own(*o));
    }
    let part = |t: &str| PARTS.iter().find(|(n, _)| n.eq_ignore_ascii_case(t.trim())).map(|(_, p)| *p);
    let lower = name.to_lowercase();
    if let Some(p) = lower.strip_suffix(" variance").and_then(part) {
        return Some(Ref::Variance(p));
    }
    if let Some((slot, p)) = lower.strip_prefix("baseline").and_then(|rest| rest.split_once(' '))
        && let Some(p) = part(p)
    {
        let slot = if slot.is_empty() { 0 } else { slot.parse().ok().filter(|s| (1..crate::BASELINE_SLOTS).contains(s))? };
        return Some(Ref::Baseline(slot, p));
    }
    RowField::from_name(&name).map(Ref::Row)
}

impl Parser<'_> {
    fn next(&mut self) -> Option<Token> {
        self.tokens.next().map(|t| t.1)
    }

    fn take(&mut self, want: &Token) -> bool {
        self.tokens.next_if(|t| t.1 == *want).is_some()
    }

    fn expr(&mut self, least: u8) -> Result<Deep, ModelError> {
        self.nested = deeper(self.nested)?;
        let mut left = self.one()?;
        while let Some(&(_, Token::Op(op))) = self.tokens.peek() {
            if op.level() < least {
                break;
            }
            self.next();
            let right = self.expr(op.level().saturating_add(1))?;
            left = (Expr::Two(op, Box::new((left.0, right.0))), deeper(left.1.max(right.1))?);
        }
        self.nested = self.nested.saturating_sub(1);
        Ok(left)
    }

    fn one(&mut self) -> Result<Deep, ModelError> {
        Ok(match self.next() {
            Some(Token::Value(v)) => (Expr::Value(v), 0),
            Some(Token::Field(name)) => {
                (Expr::Field(self.p.kept_ref(self.table, &name).ok_or_else(|| bad(format!("reads a field there isn't: [{}]", short(&name))))?), 0)
            }
            Some(Token::Op(Op::Sub)) => {
                let (e, d) = self.expr(POWER)?;
                (Expr::Minus(Box::new(e)), deeper(d)?)
            }
            Some(Token::Op(Op::Add)) => self.expr(POWER)?,
            Some(Token::Open) => {
                let e = self.expr(0)?;
                if !self.take(&Token::Close) {
                    return Err(bad("has a ( with no )"));
                }
                e
            }
            Some(Token::Word(w)) if w.eq_ignore_ascii_case("not") => {
                let (e, d) = self.expr(COMPARES)?;
                (Expr::Not(Box::new(e)), deeper(d)?)
            }
            Some(Token::Word(w)) => self.call(&w)?,
            Some(_) => return Err(bad("has an operator or a comma with nothing before it")),
            None => return Err(bad("ends too soon")),
        })
    }

    fn call(&mut self, word: &str) -> Result<Deep, ModelError> {
        if let Some((_, n, _)) = UNITS.iter().find(|u| u.0.eq_ignore_ascii_case(word)) {
            return Ok((Expr::Value(V::Num(*n)), 0));
        }
        let known = FUNCTIONS.iter().find(|f| f.0.eq_ignore_ascii_case(word));
        let (name, least, most, _) = known.ok_or_else(|| bad(format!("uses {:?}, which ProjectCraft doesn't have", short(word))))?;
        let (mut args, mut depth) = (Vec::new(), 0);
        if self.take(&Token::Open) && !self.take(&Token::Close) {
            loop {
                let (e, d) = self.expr(0)?;
                args.push(e);
                depth = depth.max(d);
                match self.next() {
                    Some(Token::Comma) => {}
                    Some(Token::Close) => break,
                    _ => return Err(bad(format!("has no ) after {name}("))),
                }
            }
        }
        if !(*least..=*most).contains(&args.len()) || (*name == "Switch" && args.len() % 2 == 1) {
            return Err(bad(format!(
                "gives {name} {} values, not {name}({})",
                args.len(),
                FUNCTIONS.iter().find(|f| f.0 == *name).map_or("", |f| f.3)
            )));
        }
        Ok((Expr::Call(name, args), deeper(depth)?))
    }
}

/// Day 0 of Visual Basic's dates.
fn zero() -> Date {
    Date::from_ymd(1899, 12, 30).unwrap_or(Date::EPOCH)
}

fn serial(m: Moment) -> f64 {
    // Days in years 1 to 9999: exact.
    m.date.days_since(zero()) as f64 + f64::from(m.minute) / 1440.0
}

fn moment(n: f64) -> Option<Moment> {
    if !n.is_finite() || n.abs() > 4_000_000.0 {
        return None;
    }
    let minutes = (n * 1440.0).round() as i64;
    let date = zero().add_days(minutes.div_euclid(1440))?;
    Some(Moment { date, minute: u16::try_from(minutes.rem_euclid(1440)).ok()? })
}

/// `2026-11-02`, or as Visual Basic always writes one, month first; a time may follow.
fn read_date(text: &str) -> Option<f64> {
    let t = text.trim();
    let (day, time) = t.split_once(' ').unwrap_or((t, ""));
    let date: Date = day.parse().ok().or_else(|| {
        let mut n = day.split('/').map(|n| n.parse::<u32>().ok());
        let (m, d, y) = (n.next()??, n.next()??, n.next()??);
        if n.next().is_some() || y < 100 {
            return None;
        }
        Date::from_ymd(i32::try_from(y).ok()?, m, d)
    })?;
    let minute = if time.is_empty() { 0 } else { crate::parse_clock(time).ok()? };
    Some(serial(Moment { date, minute }))
}

fn number_text(n: f64) -> String {
    if n.abs() >= 1e15 {
        return format!("{n}");
    }
    let t = format!("{n:.10}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".to_owned() } else { t.to_owned() }
}

fn date_text(n: f64) -> Option<String> {
    if n >= NA { Some("NA".to_owned()) } else { moment(n).map(|m| m.date.to_string()) }
}

/// A flag as text says it.
fn read_flag(t: &str) -> Option<bool> {
    match t.trim().to_lowercase().as_str() {
        "yes" | "true" => Some(true),
        "no" | "false" => Some(false),
        _ => None,
    }
}

impl V {
    fn num(&self) -> Option<f64> {
        match self {
            V::Num(n) | V::Date(n) => Some(*n),
            V::Bool(b) => Some(if *b { -1.0 } else { 0.0 }),
            V::Text(t) => t.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
        }
    }

    fn date(&self) -> Option<f64> {
        match self {
            V::Text(t) if t.trim().eq_ignore_ascii_case("na") => Some(NA),
            V::Text(t) => read_date(t),
            _ => self.num(),
        }
    }

    fn flag(&self) -> Option<bool> {
        match self {
            V::Bool(b) => Some(*b),
            V::Text(t) => read_flag(t).or_else(|| Some(self.num()? != 0.0)),
            _ => Some(self.num()? != 0.0),
        }
    }

    fn text(&self) -> Option<String> {
        Some(match self {
            V::Num(n) => number_text(*n),
            V::Date(n) => date_text(*n)?,
            V::Bool(b) => crate::sheet::yes_no(*b).to_owned(),
            V::Text(t) => t.clone(),
        })
    }

    fn compare(&self, o: &V) -> Option<Ordering> {
        match (self, o) {
            (V::Text(a), V::Text(b)) => Some(a.to_lowercase().cmp(&b.to_lowercase())),
            (V::Bool(b), V::Text(t)) => Some(b.cmp(&read_flag(t)?)),
            (V::Text(t), V::Bool(b)) => Some(read_flag(t)?.cmp(b)),
            (V::Date(_), V::Text(_)) | (V::Text(_), V::Date(_)) => near(self.date()?, o.date()?),
            _ => near(self.num()?, o.num()?),
        }
    }
}

/// Numbers in order; two that differ by less than a rounding are the same.
fn near(a: f64, b: f64) -> Option<Ordering> {
    if (a - b).abs() <= 1e-9 * a.abs().max(1.0) { Some(Ordering::Equal) } else { a.partial_cmp(&b) }
}

/// Working minutes of `d` before minute `m`.
fn worked(c: &Calendar, d: Date, m: u16) -> i64 {
    c.times_on(d).iter().map(|t| i64::from(t.to.min(m).saturating_sub(t.from))).sum()
}

fn between(c: &Calendar, a: Moment, b: Moment) -> i64 {
    if b < a {
        return between(c, b, a).saturating_neg();
    }
    c.minutes_between(a.date, b.date).saturating_add(worked(c, b.date, b.minute)).saturating_sub(worked(c, a.date, a.minute))
}

/// What a formula is worked out with: the row, and every row's custom fields so far.
struct Row<'a> {
    sheet: &'a SheetText<'a>,
    values: &'a [FieldValues],
    row: usize,
    /// Every resource's totals, when the rows are resources.
    totals: Option<&'a BTreeMap<ResourceId, ResourceTotals>>,
    steps: &'a Cell<u64>,
}

impl Row<'_> {
    fn spend(&self, n: usize) -> Option<()> {
        self.steps.set(self.steps.get().checked_sub(n as u64)?);
        Some(())
    }

    fn give(&self, text: String) -> Option<V> {
        self.spend(text.len() / 16)?;
        (text.len() <= MAX_TEXT).then_some(V::Text(text))
    }

    fn work(&self, e: &Expr) -> Option<V> {
        self.spend(1)?;
        match e {
            Expr::Value(V::Text(t)) => self.give(t.clone()),
            Expr::Value(v) => Some(v.clone()),
            Expr::Field(r) => match self.field(*r)? {
                V::Text(t) => self.give(t),
                v => Some(v),
            },
            Expr::Not(e) => match self.work(e)? {
                V::Num(n) => Some(V::Num(!bits(n)? as f64)),
                v => Some(V::Bool(!v.flag()?)),
            },
            Expr::Minus(e) => finite(-self.work(e)?.num()?),
            Expr::Two(op, both) => self.two(*op, &self.work(&both.0)?, &self.work(&both.1)?),
            Expr::Call(name, args) => self.call(name, args),
        }
    }

    fn two(&self, op: Op, a: &V, b: &V) -> Option<V> {
        let numbers = || Some((a.num()?, b.num()?));
        let compared = |want: &[Ordering]| Some(V::Bool(want.contains(&a.compare(b)?)));
        match op {
            Op::Eq => compared(&[Ordering::Equal]),
            Op::Ne => compared(&[Ordering::Less, Ordering::Greater]),
            Op::Lt => compared(&[Ordering::Less]),
            Op::Gt => compared(&[Ordering::Greater]),
            Op::Le => compared(&[Ordering::Less, Ordering::Equal]),
            Op::Ge => compared(&[Ordering::Greater, Ordering::Equal]),
            Op::Join => self.give(a.text()? + &b.text()?),
            Op::And | Op::Or | Op::Xor => {
                // Of two whole numbers, their bits.
                if let (V::Num(x), V::Num(y)) = (a, b) {
                    let (x, y) = (bits(*x)?, bits(*y)?);
                    let n = match op {
                        Op::And => x & y,
                        Op::Or => x | y,
                        _ => x ^ y,
                    };
                    return Some(V::Num(n as f64));
                }
                let (x, y) = (a.flag()?, b.flag()?);
                Some(V::Bool(match op {
                    Op::And => x && y,
                    Op::Or => x || y,
                    _ => x != y,
                }))
            }
            Op::Add | Op::Sub => {
                if let (Op::Add, V::Text(x), V::Text(y)) = (op, a, b) {
                    return self.give(format!("{x}{y}"));
                }
                let (x, y) = numbers()?;
                let n = if op == Op::Add { x + y } else { x - y };
                // A date and a number of days is a date; two dates' difference is days.
                match (a, b) {
                    (V::Date(_), V::Date(_)) if op == Op::Sub => finite(n),
                    (V::Date(_), _) | (_, V::Date(_)) => n.is_finite().then_some(V::Date(n)),
                    _ => finite(n),
                }
            }
            Op::Mul => numbers().and_then(|(x, y)| finite(x * y)),
            Op::Div => numbers().filter(|(_, y)| *y != 0.0).and_then(|(x, y)| finite(x / y)),
            Op::Pow => numbers().and_then(|(x, y)| finite(x.powf(y))),
            Op::Mod => Some(V::Num(bits(a.num()?)?.checked_rem(bits(b.num()?)?)? as f64)),
            Op::Whole => Some(V::Num(bits(a.num()?)?.checked_div(bits(b.num()?)?)? as f64)),
        }
    }

    fn calendar(&self, name: Option<&Expr>) -> Option<&Calendar> {
        let p = self.sheet.project();
        let Some(name) = name else { return Some(&p.calendar) };
        let name = self.work(name)?.text()?;
        let id = p.calendar_names().find(|(_, n)| n.eq_ignore_ascii_case(name.trim())).map(|(id, _)| id)?;
        p.base_calendar(id).ok()
    }

    /// `n` working minutes after `from`, or with a negative `n` before it.
    fn shift(&self, c: &Calendar, from: Moment, n: i64) -> Option<Moment> {
        let mut left = n.checked_abs()?;
        if left == 0 {
            return Some(from);
        }
        let mut day = from.date;
        for i in 0..MAX_SEARCH {
            self.spend(1)?;
            let edge = if i > 0 { None } else { Some(from.minute) };
            let times = c.times_on(day);
            if n > 0 {
                for t in times {
                    let start = t.from.max(edge.unwrap_or(0));
                    let have = i64::from(t.to.saturating_sub(start));
                    if have >= left {
                        return Some(Moment { date: day, minute: start.saturating_add(u16::try_from(left).ok()?) });
                    }
                    left -= have;
                }
                day = day.add_days(1)?;
            } else {
                for t in times.iter().rev() {
                    let end = t.to.min(edge.unwrap_or(1440));
                    let have = i64::from(end.saturating_sub(t.from));
                    if have >= left {
                        return Some(Moment { date: day, minute: end.saturating_sub(u16::try_from(left).ok()?) });
                    }
                    left -= have;
                }
                day = day.add_days(-1)?;
            }
        }
        None
    }

    fn call(&self, name: &str, args: &[Expr]) -> Option<V> {
        let arg = |i: usize| self.work(args.get(i)?);
        let num = |i: usize| arg(i)?.num();
        let text = |i: usize| arg(i)?.text();
        let date = |i: usize| moment(arg(i)?.date()?);
        // A count or a place, kept to what a text can have.
        let count = |i: usize| Some(num(i)?.round().clamp(-1.0, MAX_TEXT as f64)).filter(|n| *n >= 0.0).map(|n| n as usize);
        let today = || self.sheet.today().map(|d| V::Date(serial(Moment { date: d, minute: 0 })));
        let whole = |n: i64| Some(V::Num(n as f64));
        match name {
            "IIf" => arg(if arg(0)?.flag()? { 1 } else { 2 }),
            "Switch" => {
                for pair in args.chunks(2) {
                    if self.work(pair.first()?)?.flag()? {
                        return self.work(pair.get(1)?);
                    }
                }
                None
            }
            "Choose" => arg(count(0)?).filter(|_| count(0) != Some(0)),
            "Abs" => finite(num(0)?.abs()),
            "Sgn" => num(0).map(|n| {
                V::Num(if n > 0.0 {
                    1.0
                } else if n < 0.0 {
                    -1.0
                } else {
                    0.0
                })
            }),
            "Sqr" => finite(num(0)?.sqrt()),
            "Exp" => finite(num(0)?.exp()),
            "Log" => num(0).filter(|n| *n > 0.0).and_then(|n| finite(n.ln())),
            "Int" => finite(num(0)?.floor()),
            "Fix" => finite(num(0)?.trunc()),
            "CInt" | "CLng" => finite(num(0)?.round_ties_even()),
            "CDbl" => finite(num(0)?),
            "Val" => {
                let t: String = text(0)?.chars().filter(|c| !c.is_whitespace()).collect();
                let most = t.char_indices().map(|(i, c)| i.saturating_add(c.len_utf8())).take(40);
                let read = most.filter_map(|end| t.get(..end)?.parse::<f64>().ok()).filter(|n| n.is_finite()).last();
                Some(V::Num(read.unwrap_or(0.0)))
            }
            "CBool" => arg(0)?.flag().map(V::Bool),
            "CStr" => self.give(text(0)?),
            "ProjDateConv" => self.give(date_text(arg(0)?.date()?)?),
            "CDate" | "DateValue" | "ProjDateValue" => arg(0)?.date().map(V::Date),
            "IsDate" => arg(0).map(|v| V::Bool(matches!(v, V::Date(n) if n < NA) || matches!(&v, V::Text(t) if read_date(t).is_some()))),
            "IsNumeric" => arg(0).map(|v| V::Bool(matches!(v, V::Num(_)) || matches!(&v, V::Text(_)) && v.num().is_some())),
            "Date" | "Now" => today(),
            "Year" => whole(i64::from(date(0)?.date.ymd().0)),
            "Month" => whole(i64::from(date(0)?.date.ymd().1)),
            "Day" => whole(i64::from(date(0)?.date.ymd().2)),
            "Hour" => whole(i64::from(date(0)?.minute / 60)),
            "Minute" => whole(i64::from(date(0)?.minute % 60)),
            // Sunday is 1.
            "Weekday" => whole(weekday(date(0)?.date)),
            "DateSerial" => {
                let (y, m, d) = (bits(num(0)?)?, bits(num(1)?)?, bits(num(2)?)?);
                let first = months_on(Date::from_ymd(i32::try_from(y).ok()?, 1, 1)?, m.checked_sub(1)?)?;
                Some(V::Date(serial(Moment { date: first.add_days(d.checked_sub(1)?)?, minute: 0 })))
            }
            "DateAdd" => {
                let (n, from) = (bits(num(1)?)?, date(2)?);
                let days = |k: i64| from.date.add_days(n.checked_mul(k)?);
                let minutes = |k: i64| moment(serial(from) + n.checked_mul(k)? as f64 / 1440.0);
                let on = |date: Option<Date>| Some(Moment { date: date?, minute: from.minute });
                let to = match text(0)?.to_lowercase().as_str() {
                    "yyyy" => on(months_on(from.date, n.checked_mul(12)?)),
                    "q" => on(months_on(from.date, n.checked_mul(3)?)),
                    "m" => on(months_on(from.date, n)),
                    "d" | "y" | "w" => on(days(1)),
                    "ww" => on(days(7)),
                    "h" => minutes(60),
                    "n" => minutes(1),
                    _ => None,
                }?;
                Some(V::Date(serial(to)))
            }
            "DateDiff" => {
                let (a, b) = (date(1)?, date(2)?);
                let months = |d: Date| i64::from(d.ymd().0) * 12 + i64::from(d.ymd().1) - 1;
                let minutes = |m: Moment| m.date.days_since(zero()) * 1440 + i64::from(m.minute);
                let days = b.date.days_since(a.date);
                whole(match text(0)?.to_lowercase().as_str() {
                    "yyyy" => i64::from(b.date.ymd().0) - i64::from(a.date.ymd().0),
                    "q" => months(b.date).div_euclid(3) - months(a.date).div_euclid(3),
                    "m" => months(b.date) - months(a.date),
                    "d" | "y" => days,
                    "w" => days / 7,
                    // Sundays passed.
                    "ww" => (days + weekday(a.date) - 1).div_euclid(7),
                    "h" => minutes(b).div_euclid(60) - minutes(a).div_euclid(60),
                    "n" => minutes(b) - minutes(a),
                    _ => return None,
                })
            }
            "DatePart" => {
                let d = date(1)?;
                let (y, m, day) = d.date.ymd();
                whole(match text(0)?.to_lowercase().as_str() {
                    "yyyy" => i64::from(y),
                    "q" => i64::from(m.saturating_sub(1) / 3 + 1),
                    "m" => i64::from(m),
                    "d" => i64::from(day),
                    "y" => d.date.days_since(Date::from_ymd(y, 1, 1)?) + 1,
                    "w" => weekday(d.date),
                    "ww" => (d.date.days_since(Date::from_ymd(y, 1, 1)?) + weekday(Date::from_ymd(y, 1, 1)?) - 1) / 7 + 1,
                    "h" => i64::from(d.minute / 60),
                    "n" => i64::from(d.minute % 60),
                    _ => return None,
                })
            }
            "ProjDateDiff" => {
                let c = self.calendar(args.get(2))?;
                whole(between(c, date(0)?, date(1)?))
            }
            "ProjDateAdd" | "ProjDateSub" => {
                let c = self.calendar(args.get(2))?;
                let n = self.minutes(&arg(1)?)?;
                let to = self.shift(c, date(0)?, if name == "ProjDateSub" { n.checked_neg()? } else { n })?;
                Some(V::Date(serial(to)))
            }
            "ProjDurValue" => whole(self.minutes(&V::Text(text(0)?))?),
            "ProjDurConv" => {
                let unit = match args.get(1) {
                    None => DurationUnit::Days,
                    Some(_) => match arg(1)? {
                        V::Text(t) => UNITS.iter().find(|u| u.2.suffix().eq_ignore_ascii_case(t.trim()))?.2,
                        v => {
                            let n = v.num()?;
                            UNITS.iter().find(|u| near(u.1, n) == Some(Ordering::Equal))?.2
                        }
                    },
                };
                self.give(duration_text(bits(num(0)?)?, unit, &self.sheet.project().options))
            }
            "Format" => self.give(format_value(&arg(0)?, &text(1)?)?),
            "Asc" => whole(i64::from(u32::from(text(0)?.chars().next()?))),
            "Chr" => self.give(char::from_u32(u32::try_from(bits(num(0)?)?).ok()?).filter(|c| !c.is_control())?.to_string()),
            "Space" => self.give(" ".repeat(count(0)?)),
            "Len" => whole(i64::try_from(text(0)?.chars().count()).ok()?),
            "LCase" => self.give(text(0)?.to_lowercase()),
            "UCase" => self.give(text(0)?.to_uppercase()),
            "Trim" => self.give(text(0)?.trim_matches(' ').to_owned()),
            "LTrim" => self.give(text(0)?.trim_start_matches(' ').to_owned()),
            "RTrim" => self.give(text(0)?.trim_end_matches(' ').to_owned()),
            "Left" => self.give(text(0)?.chars().take(count(1)?).collect()),
            "Right" => {
                let t = text(0)?;
                let skip = t.chars().count().saturating_sub(count(1)?);
                self.give(t.chars().skip(skip).collect())
            }
            "Mid" => {
                let from = count(1)?.checked_sub(1)?;
                let most = if args.len() > 2 { count(2)? } else { usize::MAX };
                self.give(text(0)?.chars().skip(from).take(most).collect())
            }
            "InStr" => {
                // The place to start from comes first, when it is given.
                let (from, at) = if args.len() > 2 { (count(0)?.checked_sub(1)?, 1) } else { (0, 0) };
                let (t, find) = (text(at)?.to_lowercase(), text(at.saturating_add(1))?.to_lowercase());
                let start = t.char_indices().nth(from).map_or(t.len(), |(i, _)| i);
                let found = t.get(start..).and_then(|rest| rest.find(&find));
                let place = found.and_then(|i| t.get(..start.saturating_add(i))).map_or(0, |b| b.chars().count().saturating_add(1));
                whole(i64::try_from(place).ok()?)
            }
            "StrComp" => whole(V::Text(text(0)?).compare(&V::Text(text(1)?))? as i64),
            _ => None,
        }
    }

    /// Minutes, or a duration as text (`5d`).
    fn minutes(&self, v: &V) -> Option<i64> {
        match v {
            V::Text(t) if v.num().is_none() => {
                let (minus, t) = t.trim().strip_prefix('-').map_or((false, t.trim()), |t| (true, t));
                let m = parse_duration(t, &self.sheet.project().options).ok()?.0;
                Some(if minus { -m } else { m })
            }
            _ => bits(v.num()?),
        }
    }

    /// A resource's own field.
    fn resource_field(&self, r: Res) -> Option<V> {
        let p = self.sheet.project();
        let x = p.resources.get(self.row)?;
        let whole = |n: i64| Some(V::Num(n as f64));
        let money = |n: i64| finite(n as f64 / 10f64.powi(i32::try_from(p.currency.digits).ok()?));
        let text = |s: &str| Some(V::Text(s.to_owned()));
        let totals = self.totals.and_then(|t| t.get(&x.id)).copied().unwrap_or_default();
        let (a, base) = (totals.amounts, totals.baseline.unwrap_or_default());
        // Minutes, or how much of a material.
        let work = |n: i64| match x.kind {
            ResourceType::Work => whole(n),
            ResourceType::Material => finite(n as f64 / 100.0),
            ResourceType::Cost => whole(0),
        };
        let saved = || x.details.budget_baselines.get(&0).map_or(0, |b| b.amount);
        match r {
            Res::Id => whole(i64::try_from(self.row).ok()?.checked_add(1)?),
            Res::Name => text(&x.name),
            Res::UniqueId => whole(i64::from(x.id.0)),
            Res::Initials => text(&x.initials),
            Res::Group => text(&x.group),
            Res::Type => text(x.kind.name()),
            Res::MaterialLabel => text(&x.material_label),
            Res::Notes => text(&x.details.notes),
            // 1 is 100%.
            Res::MaxUnits if x.kind == ResourceType::Work => finite(f64::from(p.max_units(x)) / f64::from(FULL_TIME)),
            Res::MaxUnits => whole(0),
            Res::StandardRate => money(x.standard_rate),
            Res::OvertimeRate => money(x.overtime_rate),
            Res::CostPerUse => money(x.cost_per_use),
            Res::Figure(f) => match f {
                ResourceFigure::PercentWorkComplete => whole(a.actual_work.saturating_mul(100).checked_div(a.work).unwrap_or(0)),
                ResourceFigure::Work => work(a.work),
                ResourceFigure::OvertimeWork => work(totals.overtime),
                ResourceFigure::BaselineWork => work(base.0),
                ResourceFigure::WorkVariance => work(totals.baseline.map_or(0, |b| a.work.saturating_sub(b.0))),
                ResourceFigure::ActualWork => work(a.actual_work),
                ResourceFigure::RemainingWork => work(a.remaining_work),
                ResourceFigure::Cost => money(a.cost),
                ResourceFigure::BaselineCost => money(base.1),
                ResourceFigure::CostVariance => money(totals.baseline.map_or(0, |b| a.cost.saturating_sub(b.1))),
                ResourceFigure::ActualCost => money(a.actual_cost),
                ResourceFigure::RemainingCost => money(a.remaining_cost),
                ResourceFigure::BudgetWork => work(if x.kind == ResourceType::Cost { 0 } else { x.details.budget_amount }),
                ResourceFigure::BudgetCost => money(if x.kind == ResourceType::Cost { x.details.budget_amount } else { 0 }),
                ResourceFigure::BaselineBudgetWork => work(if x.kind == ResourceType::Cost { 0 } else { saved() }),
                ResourceFigure::BaselineBudgetCost => money(if x.kind == ResourceType::Cost { saved() } else { 0 }),
            },
        }
    }

    /// What is the same whatever the row: a custom field's value so far, or the project's own.
    fn shared_field(&self, r: Ref) -> Option<V> {
        let sheet = self.sheet;
        let p = sheet.project();
        let whole = |n: i64| Some(V::Num(n as f64));
        let money = |n: i64| finite(n as f64 / 10f64.powi(i32::try_from(p.currency.digits).ok()?));
        let text = |s: &str| Some(V::Text(s.to_owned()));
        let when = |m: Option<Moment>| Some(V::Date(m.map_or(NA, serial)));
        let on = |d: Option<Date>, end: bool| when(d.map(|d| p.edge_of(d, end)));
        match r {
            Ref::Custom(f) => match self.values.get(self.row)?.get(&f) {
                Some(FieldValue::Text(t)) => text(t),
                Some(FieldValue::Number(n)) => finite(*n as f64 / 10_000.0),
                Some(FieldValue::Yes) => Some(V::Bool(true)),
                Some(FieldValue::Cost(n)) => money(*n),
                Some(FieldValue::Duration(n, _)) => whole(*n),
                Some(FieldValue::Date(d)) => on(Some(*d), f.kind() == FieldKind::Finish),
                None => match f.kind() {
                    FieldKind::Text | FieldKind::OutlineCode => text(""),
                    FieldKind::Number | FieldKind::Cost | FieldKind::Duration => whole(0),
                    FieldKind::Flag => Some(V::Bool(false)),
                    FieldKind::Date | FieldKind::Start | FieldKind::Finish => when(None),
                },
            },
            Ref::Own(o) => match o {
                Own::CurrentDate => Some(V::Date(serial(p.edge_of(sheet.today()?, false)))),
                Own::StatusDate => on(p.status_date, true),
                Own::ProjectStart => on(Some(p.start), false),
                Own::ProjectFinish => when(Some(sheet.whole()?.finish_at)),
                Own::MinutesPerDay => whole(p.options.day()),
                Own::MinutesPerWeek => whole(i64::from(p.options.minutes_per_week)),
                Own::DaysPerMonth => whole(i64::from(p.options.days_per_month)),
                _ => None,
            },
            _ => None,
        }
    }

    fn field(&self, r: Ref) -> Option<V> {
        let sheet = self.sheet;
        let p = sheet.project();
        let t = match r {
            Ref::Resource(r) => return self.resource_field(r),
            Ref::Own(o) if o.of_project() => return self.shared_field(r),
            Ref::Custom(_) => return self.shared_field(r),
            _ => p.tasks.get(self.row)?,
        };
        let d = sheet.dates(t.id);
        let whole = |n: i64| Some(V::Num(n as f64));
        let money = |n: i64| finite(n as f64 / 10f64.powi(i32::try_from(p.currency.digits).ok()?));
        let text = |s: &str| Some(V::Text(s.to_owned()));
        let when = |m: Option<Moment>| Some(V::Date(m.map_or(NA, serial)));
        let on = |d: Option<Date>, end: bool| when(d.map(|d| p.edge_of(d, end)));
        match r {
            Ref::Custom(_) | Ref::Resource(_) => None,
            Ref::Row(f) => match f {
                RowField::Id => whole(i64::try_from(self.row).ok()?.checked_add(1)?),
                RowField::Name => text(&t.name),
                RowField::PercentComplete => whole(i64::from(d?.percent_complete)),
                RowField::TotalSlack => whole(d?.slack),
                RowField::ActualStart => when(d?.actual_start),
                RowField::ActualFinish => when(d?.actual_finish),
                RowField::Critical => Some(V::Bool(d?.critical)),
                RowField::Milestone => Some(V::Bool(d?.milestone)),
                RowField::Summary => Some(V::Bool(sheet.is_summary(self.row))),
                RowField::Active => Some(V::Bool(!sheet.is_inactive(self.row))),
                RowField::Estimated => Some(V::Bool(t.estimated)),
                RowField::Column(c) => match c {
                    Column::Duration => whole(t.duration),
                    Column::Work => whole(sheet.work_minutes(self.row)),
                    Column::Start => when(Some(d?.start_at)),
                    Column::Finish => when(Some(d?.finish_at)),
                    Column::Cost => money(sheet.cost_minor(self.row)),
                    Column::FixedCost => money(t.fixed_cost),
                    Column::Deadline => on(t.deadline, true),
                    Column::EffortDriven => read_flag(&sheet.cell(self.row, c)).map(V::Bool),
                    // Yes for a manually scheduled one, as the field is in Microsoft Project's list.
                    Column::Mode => Some(V::Bool(t.manual.is_some())),
                    Column::Priority => whole(i64::from(t.priority)),
                    Column::LevelingDelay => whole(t.leveling_delay),
                    Column::Predecessors | Column::ResourceNames | Column::Type | Column::Wbs => Some(V::Text(sheet.cell(self.row, c))),
                    Column::Custom(_) => None,
                },
            },
            Ref::Baseline(slot, part) => {
                let b = t.baselines.iter().find(|b| b.slot == slot);
                match part {
                    Part::Start => when(b.map(|b| b.start)),
                    Part::Finish => when(b.map(|b| b.finish)),
                    Part::Duration => whole(b.map_or(0, |b| b.duration)),
                    Part::Work => whole(b.map_or(0, |b| b.work)),
                    Part::Cost => money(b.map_or(0, |b| b.cost)),
                }
            }
            Ref::Variance(part) => {
                let v = d?.variance.unwrap_or_default();
                match part {
                    Part::Start => whole(v.start),
                    Part::Finish => whole(v.finish),
                    Part::Duration => whole(v.duration),
                    Part::Work => whole(v.work),
                    Part::Cost => money(v.cost),
                }
            }
            Ref::Own(o) => match o {
                Own::Name => text(&t.name),
                Own::UniqueId => whole(i64::from(t.id.0)),
                Own::OutlineLevel => whole(i64::from(sheet.level(self.row))),
                Own::Notes => text(&t.details.notes),
                Own::ActualCost => money(d?.amounts.actual_cost),
                Own::RemainingCost => money(d?.amounts.remaining_cost),
                Own::ActualWork => whole(d?.amounts.actual_work),
                Own::RemainingWork => whole(d?.amounts.remaining_work),
                Own::ActualDuration => whole(d?.actual_duration),
                Own::RemainingDuration => whole(d?.remaining_duration),
                Own::FreeSlack => whole(d?.free_slack),
                Own::LateStart => on(Some(d?.late_start), false),
                Own::LateFinish => on(Some(d?.late_finish), true),
                Own::PercentWork => {
                    let a = d?.amounts;
                    whole(a.actual_work.saturating_mul(100).checked_div(a.work).unwrap_or(0))
                }
                _ => None,
            },
        }
    }
}

fn finite(n: f64) -> Option<V> {
    n.is_finite().then_some(V::Num(n))
}

/// To the nearest whole number, a half to the even one, as Visual Basic rounds.
fn bits(n: f64) -> Option<i64> {
    (n.abs() < 9e15).then(|| n.round_ties_even() as i64)
}

fn weekday(d: Date) -> i64 {
    (i64::from(d.weekday()) + 1) % 7 + 1
}

/// The same day `n` months on, or the month's last.
fn months_on(d: Date, n: i64) -> Option<Date> {
    let (y, m, day) = d.ymd();
    let months = (i64::from(y) * 12 + i64::from(m) - 1).checked_add(n)?;
    let (y, m) = (i32::try_from(months.div_euclid(12)).ok()?, u32::try_from(months.rem_euclid(12)).ok()?.checked_add(1)?);
    (28..=day.max(28)).rev().find_map(|last| Date::from_ymd(y, m, day.min(last)))
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// Visual Basic's `Format`, of what a plan needs: `d` to `dddd`, `m` to `mmmm`, `yy`, `yyyy`, `h`,
/// `hh`, `n` and `nn` for a date; `0`, `#`, `,`, `.` and `%` for a number.
fn format_value(v: &V, pattern: &str) -> Option<String> {
    if let V::Date(n) = v {
        if *n >= NA {
            return Some("NA".to_owned());
        }
        let m = moment(*n)?;
        let (y, month, day) = m.date.ymd();
        let name = |all: &[&str], i: usize, short: bool| all.get(i).and_then(|n| if short { n.get(..3) } else { Some(*n) }).map(str::to_owned);
        let mut out = String::new();
        let mut it = pattern.chars().peekable();
        while let Some(c) = it.next() {
            let lower = c.to_ascii_lowercase();
            if !matches!(lower, 'd' | 'm' | 'y' | 'h' | 'n') {
                out.push(c);
                continue;
            }
            let mut n = 1;
            while it.next_if(|x| x.to_ascii_lowercase() == lower).is_some() {
                n += 1;
            }
            let month_place = usize::try_from(month).ok()?.checked_sub(1)?;
            out += &match (lower, n) {
                ('d', 1) => day.to_string(),
                ('d', 2) => format!("{day:02}"),
                ('d', n) => name(&DAYS, usize::from(m.date.weekday()), n == 3)?,
                ('m', 1) => month.to_string(),
                ('m', 2) => format!("{month:02}"),
                ('m', n) => name(&MONTHS, month_place, n == 3)?,
                ('y', 1 | 2) => format!("{:02}", y.rem_euclid(100)),
                ('y', _) => format!("{y:04}"),
                ('h', 1) => (m.minute / 60).to_string(),
                ('h', _) => format!("{:02}", m.minute / 60),
                (_, 1) => (m.minute % 60).to_string(),
                _ => format!("{:02}", m.minute % 60),
            };
        }
        return Some(out);
    }
    let mut n = v.num()?;
    let digit = |c: char| matches!(c, '0' | '#');
    let (Some(first), Some(last)) = (pattern.find(digit), pattern.rfind(digit)) else { return v.text() };
    let (before, after) = (pattern.get(..first)?, pattern.get(last.saturating_add(1)..)?);
    let middle = pattern.get(first..last.saturating_add(1))?;
    if pattern.contains('%') {
        n *= 100.0;
    }
    let (left, right) = middle.split_once('.').unwrap_or((middle, ""));
    // More than ten decimal places would only show the rounding.
    let places = right.chars().filter(|c| digit(*c)).count().min(10);
    let kept = right.chars().filter(|c| digit(*c)).collect::<String>().rfind('0').map_or(0, |i| i.saturating_add(1)).min(places);
    let shown = format!("{:.places$}", n.abs());
    let (whole, part) = shown.split_once('.').unwrap_or((&shown, ""));
    let mut part = part.to_owned();
    while part.len() > kept && part.ends_with('0') {
        part.pop();
    }
    let least = left.chars().filter(|c| *c == '0').count().min(20);
    let whole = if least == 0 && whole == "0" { String::new() } else { format!("{whole:0>least$}") };
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if left.contains(',') && i > 0 && whole.len().saturating_sub(i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if n < 0.0 && shown.chars().any(|c| ('1'..='9').contains(&c)) { "-" } else { "" };
    let point = if part.is_empty() { "" } else { "." };
    Some(format!("{sign}{before}{grouped}{point}{part}{after}"))
}

/// Every row's custom fields as shown, those a formula or a roll-up works out among them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShownFields {
    /// By row (0-based): only the rows that don't just show their own.
    pub rows: std::collections::BTreeMap<usize, FieldValues>,
    /// Where a formula couldn't be worked out.
    pub errors: std::collections::BTreeSet<(usize, CustomField)>,
    /// The mark beside a value ([`Project::set_indicators`]).
    pub marks: std::collections::BTreeMap<(usize, CustomField), (crate::Mark, crate::MarkColour)>,
}

/// A formula ready to work out: its field, itself if it can be read, and if summaries use it.
struct Ready {
    field: CustomField,
    expr: Option<Expr>,
    reads: Vec<CustomField>,
    summaries: bool,
}

fn reads(e: &Expr, out: &mut Vec<CustomField>) {
    match e {
        Expr::Value(_) => {}
        Expr::Field(Ref::Custom(f)) => out.push(*f),
        Expr::Field(_) => {}
        Expr::Not(e) | Expr::Minus(e) => reads(e, out),
        Expr::Two(_, both) => {
            reads(&both.0, out);
            reads(&both.1, out);
        }
        Expr::Call(_, args) => args.iter().for_each(|a| reads(a, out)),
    }
}

impl Project {
    /// The day's first working minute, or the end of its last; 8:00 and 17:00 on a day off.
    fn edge_of(&self, date: Date, end: bool) -> Moment {
        let times = self.calendar.times_on(date);
        let minute = if end { times.last().map_or(17 * 60, |t| t.to) } else { times.first().map_or(8 * 60, |t| t.from) };
        Moment { date, minute }
    }

    /// What a name typed in a formula reads: a custom field by its own name, first.
    fn typed_ref(&self, table: FieldTable, name: &str) -> Option<Ref> {
        self.field_named(table, &one_line(name)).ok().map(Ref::Custom).or_else(|| built_in(table, name))
    }

    /// What a name in a formula as kept reads. Custom fields are kept by their original names, so
    /// any other is the task's, whatever a custom field is called since.
    fn kept_ref(&self, table: FieldTable, name: &str) -> Option<Ref> {
        let original = CustomField::from_name(&one_line(name)).map(Ref::Custom);
        original.or_else(|| built_in(table, name)).or_else(|| self.typed_ref(table, name))
    }

    fn parse_formula(&self, table: FieldTable, text: &str) -> Result<Expr, ModelError> {
        let mut parser = Parser { p: self, table, tokens: tokens(text)?.into_iter().peekable(), nested: 0 };
        let (e, _) = parser.expr(0)?;
        if parser.next().is_some() {
            return Err(bad("has something after its end"));
        }
        Ok(e)
    }

    /// A task field's formula.
    pub fn formula(&self, field: CustomField) -> Option<&str> {
        self.formula_in(FieldTable::Task, field)
    }

    pub fn formula_in(&self, table: FieldTable, field: CustomField) -> Option<&str> {
        self.fields(table).get(&field).map(|s| s.formula.as_str()).filter(|f| !f.is_empty())
    }

    /// Has every task's `field` worked out by `formula` (empty for none), and with `summaries`
    /// the summary tasks' too, which otherwise show their roll-up or nothing. What was typed in the
    /// field and its list of values go, as in Microsoft Project.
    pub fn set_formula(&mut self, field: CustomField, formula: &str, summaries: bool) -> Result<(), ModelError> {
        self.set_formula_in(FieldTable::Task, field, formula, summaries)
    }

    /// [`Project::set_formula`], of a task's or a resource's field.
    pub fn set_formula_in(&mut self, table: FieldTable, field: CustomField, formula: &str, summaries: bool) -> Result<(), ModelError> {
        // One not changed reads what it did.
        let same = self.formula_in(table, field) == Some(bare(&one_line(formula)));
        self.put_formula(table, field, formula, summaries, if same { Project::kept_ref } else { Project::typed_ref })
    }

    /// The same, with a formula from a plan or a file: its names are as they are kept.
    pub fn set_kept_formula(&mut self, table: FieldTable, field: CustomField, formula: &str, summaries: bool) -> Result<(), ModelError> {
        self.put_formula(table, field, formula, summaries, Project::kept_ref)
    }

    /// A formula with its custom fields by their original names, so a field can be renamed.
    fn by_original_names(&self, table: FieldTable, text: &str, read: fn(&Project, FieldTable, &str) -> Option<Ref>) -> Result<String, ModelError> {
        let mut kept = String::new();
        let mut from = 0;
        for (at, token) in tokens(text)? {
            let Token::Field(name) = token else { continue };
            let there = read(self, table, &name).ok_or_else(|| bad(format!("reads a field there isn't: [{}]", short(&name))))?;
            if let Ref::Custom(f) = there {
                kept += text.get(from..at).unwrap_or("");
                kept += &format!("[{f}]");
                from = at.saturating_add(name.len()).saturating_add(2);
            }
        }
        kept += text.get(from..).unwrap_or("");
        Ok(kept)
    }

    fn put_formula(
        &mut self,
        table: FieldTable,
        field: CustomField,
        formula: &str,
        summaries: bool,
        read: fn(&Project, FieldTable, &str) -> Option<Ref>,
    ) -> Result<(), ModelError> {
        let summaries = summaries && table == FieldTable::Task;
        let text = one_line(formula);
        let text = bare(&text);
        if text.is_empty() {
            self.setup(table, field, |s| (s.formula, s.formula_on_summaries) = (String::new(), false));
            return Ok(());
        }
        if field.kind() == FieldKind::OutlineCode {
            return Err(ModelError::Invalid("an outline code can't have a formula".into()));
        }
        let kept = self.by_original_names(table, text, read)?;
        self.parse_formula(table, &kept)?;
        let mut then = self.clone_fields();
        then.setup(table, field, |s| s.formula.clone_from(&kept));
        if then.formula_order(table).1.iter().any(|r| r.field == field) {
            return Err(bad(format!("reads {}, which it works out", self.field_name(table, field))));
        }
        self.setup(table, field, |s| {
            s.formula = kept;
            s.formula_on_summaries = summaries;
            s.lookup = Default::default();
            if summaries {
                s.rollup = None;
            }
        });
        match table {
            FieldTable::Task => {
                self.tasks.iter_mut().for_each(|t| drop(t.details.custom.remove(&field)));
                self.assignments.iter_mut().for_each(|a| drop(a.custom.remove(&field)));
            }
            FieldTable::Resource => self.resources.iter_mut().for_each(|r| drop(r.details.custom.remove(&field))),
        }
        Ok(())
    }

    /// Sets `field` up as `theirs` is in `other`: its name, formula, list, marks and what summary
    /// tasks and assignments show. No values come. One set up here or holding values is replaced
    /// only with `replace`. An error can leave it half done: for a command, which then undoes it.
    pub fn import_field(
        &mut self,
        table: FieldTable,
        field: CustomField,
        (other, theirs): (&Project, CustomField),
        replace: bool,
    ) -> Result<(), ModelError> {
        let no = |why: String| Err(ModelError::Invalid(why));
        if field.kind() != theirs.kind() {
            return no(format!("{theirs} can't be {field}: they hold different kinds of value"));
        }
        let Some(mut s) = other.fields(table).get(&theirs).cloned() else {
            return no(format!("{theirs} isn't set up in that plan"));
        };
        if !replace && self.field_in_use(table, field) {
            return no(format!("{} is in use here: say to replace it", self.field_name(table, field)));
        }
        let same_money = (&self.currency.code, self.currency.digits) == (&other.currency.code, other.currency.digits);
        if field.kind() == crate::FieldKind::Cost && !same_money && !s.lookup.is_empty() {
            return no(format!("its list is in {} and this plan is in {}", other.currency.code, self.currency.code));
        }
        // What it reads there, by original names: another field here may have the name one has there.
        s.formula = other.by_original_names(table, &s.formula, Project::kept_ref)?;
        for (_, token) in tokens(&s.formula)? {
            if let Token::Field(name) = token
                && let Some(read) = CustomField::from_name(&name)
                && other.fields(table).get(&read) != self.fields(table).get(&read)
            {
                return no(format!("its formula reads {}, which isn't set up the same here: import that first", other.field_name(table, read)));
            }
        }
        self.setup(table, field, |now| *now = crate::FieldSetup::default());
        self.set_field_name(table, field, &s.name)?;
        if s.formula.is_empty() {
            self.put_lookup(table, field, s.lookup)?;
        } else {
            self.set_kept_formula(table, field, &s.formula, s.formula_on_summaries)?;
        }
        self.set_indicators_in(table, field, s.indicators)?;
        if table == FieldTable::Task {
            self.set_summary_indicators(field, s.summary_indicators)?;
            if s.rollup.is_some() {
                self.set_rollup(field, s.rollup)?;
            }
            if s.roll_down {
                self.set_roll_down(field, true)?;
            }
        }
        Ok(())
    }

    /// Whether a field is set up or any row has a value in it.
    pub fn field_in_use(&self, table: FieldTable, field: CustomField) -> bool {
        self.fields(table).contains_key(&field) || self.custom_values(table).any(|v| v.contains_key(&field))
    }

    /// A project with this one's custom fields and no tasks.
    fn clone_fields(&self) -> Project {
        let mut p = Project::new("", self.start);
        p.task_fields.clone_from(&self.task_fields);
        p.resource_fields.clone_from(&self.resource_fields);
        p
    }

    /// The formulas, each after those it reads; then those that go round in a loop.
    fn formula_order(&self, table: FieldTable) -> (Vec<Ready>, Vec<Ready>) {
        let ready = |(field, s): (&CustomField, &crate::FieldSetup)| {
            let expr = self.parse_formula(table, &s.formula).ok();
            let mut list = Vec::new();
            if let Some(e) = &expr {
                reads(e, &mut list);
            }
            Ready { field: *field, expr, reads: list, summaries: s.formula_on_summaries }
        };
        let mut left: Vec<Ready> = self.fields(table).iter().filter(|(_, s)| !s.formula.is_empty()).map(ready).collect();
        let mut done = Vec::new();
        loop {
            let waiting: Vec<CustomField> = left.iter().map(|r| r.field).collect();
            let (now, later): (Vec<Ready>, Vec<Ready>) = left.into_iter().partition(|r| r.reads.iter().all(|f| !waiting.contains(f)));
            if now.is_empty() {
                return (done, later);
            }
            done.extend(now);
            left = later;
        }
    }

    /// Each row's custom fields as shown: what formulas and roll-ups work out, and their marks.
    /// Empty when no field has any, as then every row shows its own.
    pub fn shown_fields(&self, schedule: Option<&crate::Schedule>) -> ShownFields {
        self.mark_fields(schedule, self.worked_fields(schedule, None))
    }

    /// The same with only the summaries' worked out, over `values`, each task's as shown.
    pub(crate) fn shown_fields_above(&self, schedule: &crate::Schedule, values: Vec<FieldValues>) -> ShownFields {
        self.mark_fields(Some(schedule), self.worked_fields(Some(schedule), Some(values)))
    }

    /// The same for each resource, by its row in the Resource Sheet.
    pub fn shown_resource_fields(&self, schedule: Option<&crate::Schedule>) -> ShownFields {
        let mut out = ShownFields::default();
        if self.resource_fields.values().all(|s| s.formula.is_empty() && s.indicators.is_empty()) {
            return out;
        }
        let sheet = SheetText::new(self, schedule);
        let totals = schedule.map(|s| self.resource_totals(s)).unwrap_or_default();
        let steps = Cell::new(MAX_STEPS);
        let mut values: Vec<FieldValues> = self.resources.iter().map(|r| r.details.custom.clone()).collect();
        let (order, looped) = self.formula_order(FieldTable::Resource);
        for r in &order {
            for row in 0..self.resources.len() {
                let worked = r.expr.as_ref().and_then(|e| Row { sheet: &sheet, values: &values, row, totals: Some(&totals), steps: &steps }.work(e));
                match worked.and_then(|v| self.field_of(r.field, &v)) {
                    Some(Some(v)) => {
                        if let Some(x) = values.get_mut(row) {
                            x.insert(r.field, v);
                        }
                    }
                    Some(None) => {}
                    None => {
                        out.errors.insert((row, r.field));
                    }
                }
            }
        }
        for r in looped {
            out.errors.extend((0..self.resources.len()).map(|row| (row, r.field)));
        }
        out.marks = self.resource_marks(&values);
        out.rows = values.into_iter().enumerate().collect();
        out
    }

    /// With `known`, each task's fields as shown, only the summaries' are worked out.
    fn worked_fields(&self, schedule: Option<&crate::Schedule>, known: Option<Vec<FieldValues>>) -> ShownFields {
        let mut out = ShownFields::default();
        let formulas = self.task_fields.values().any(|s| !s.formula.is_empty());
        let rolled = |formula: bool| self.task_fields.iter().filter(move |(_, s)| s.rollup.is_some() && s.formula.is_empty() != formula);
        if !formulas && rolled(false).next().is_none() {
            return out;
        }
        let children = crate::Outline::of(self).children();
        let summary = |row: usize| children.get(row).is_some_and(|c| !c.is_empty());
        let settled = known.is_some();
        let mut values = known.unwrap_or_else(|| self.tasks.iter().map(|t| t.details.custom.clone()).collect());
        for (f, _) in rolled(false) {
            self.roll_up(*f, &children, &mut values);
        }
        if formulas {
            let sheet = SheetText::new(self, schedule);
            let steps = Cell::new(MAX_STEPS);
            let (order, looped) = self.formula_order(FieldTable::Task);
            for r in &order {
                for row in 0..self.tasks.len() {
                    if if summary(row) { !r.summaries } else { settled } {
                        continue;
                    }
                    let worked = r.expr.as_ref().and_then(|e| Row { sheet: &sheet, values: &values, row, totals: None, steps: &steps }.work(e));
                    match worked.and_then(|v| self.field_of(r.field, &v)) {
                        Some(Some(v)) => {
                            if let Some(x) = values.get_mut(row) {
                                x.insert(r.field, v);
                            }
                        }
                        Some(None) => {}
                        None => {
                            out.errors.insert((row, r.field));
                        }
                    }
                }
                if self.rollup(r.field).is_some() {
                    self.roll_up(r.field, &children, &mut values);
                }
            }
            for r in looped {
                out.errors.extend((0..self.tasks.len()).filter(|row| r.summaries || !summary(*row)).map(|row| (row, r.field)));
            }
        }
        out.rows = values.into_iter().enumerate().filter(|(row, _)| formulas || summary(*row)).collect();
        out
    }

    /// What a formula came to, as a value of its field's: none for an error, and an empty one for
    /// an empty text, No, or no date.
    fn field_of(&self, field: CustomField, v: &V) -> Option<Option<FieldValue>> {
        let scaled = |by: f64, most: i64| {
            let n = v.num()? * by;
            (n.abs() <= most as f64).then(|| n.round() as i64)
        };
        Some(match field.kind() {
            FieldKind::Text | FieldKind::OutlineCode => {
                let t: String = one_line(&v.text()?).chars().take(MAX_FIELD_TEXT).collect();
                Some(t.trim_end().to_owned()).filter(|t| !t.is_empty()).map(FieldValue::Text)
            }
            FieldKind::Number => Some(FieldValue::Number(scaled(10_000.0, MAX_FIELD_NUMBER)?)),
            FieldKind::Cost => Some(FieldValue::Cost(scaled(10f64.powi(i32::try_from(self.currency.digits).ok()?), MAX_MONEY)?)),
            // A variance may be negative, which no typed duration is.
            FieldKind::Duration => Some(FieldValue::Duration(scaled(1.0, MAX_MINUTES)?, DurationUnit::Days)),
            FieldKind::Flag => v.flag()?.then_some(FieldValue::Yes),
            FieldKind::Date | FieldKind::Start | FieldKind::Finish => match v.date()? {
                n if n >= NA => None,
                n => Some(FieldValue::Date(moment(n)?.date)),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Rollup, schedule};

    #[test]
    fn a_resource_s_formula_reads_the_resource() {
        let mut p = plan();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let sand = p.add_resource(Some("Sand"), ResourceType::Material, None).unwrap();
        p.resource_mut(ann).unwrap().standard_rate = 4_550;
        let task = p.tasks[1].id;
        p.assign(task, ann, None).unwrap();
        p.set_field_name(FieldTable::Resource, f("Number3"), "Grade").unwrap();
        p.set_resource_field(sand, f("Number3"), Some(FieldValue::Number(20_000))).unwrap();
        let s = schedule(&p).unwrap();
        for (field, formula, want) in [
            ("Text1", "[Name] & [ID]", ["Ann1", "Sand2"]),
            ("Cost1", "[Standard Rate] * [Max Units]", ["45.50", "0.00"]),
            ("Number1", "[Work] / [Minutes Per Day]", ["2", "0"]),
            ("Number2", "[Grade] + 1", ["1", "3"]),
            ("Cost2", "[Cost] - [Actual Cost]", ["728.00", "0.00"]),
        ] {
            p.set_formula_in(FieldTable::Resource, f(field), formula, true).unwrap_or_else(|e| panic!("{formula}: {e}"));
            let shown = p.shown_resource_fields(Some(&s));
            let got = [0, 1].map(|row| p.field_text(&shown.rows[&row][&f(field)]).trim_start_matches('£').to_owned());
            assert_eq!(got, want, "{formula}");
        }
        // A task's fields aren't a resource's, a loop is refused, and nothing can be typed over it.
        for bad in ["[Duration]", "[Baseline1 Work]", "[Critical]"] {
            assert!(p.set_formula_in(FieldTable::Resource, f("Number4"), bad, false).is_err(), "{bad}");
        }
        assert!(p.set_formula_in(FieldTable::Resource, f("Number3"), "[Number2]", false).is_err());
        assert!(p.set_resource_field(ann, f("Text1"), Some(FieldValue::Text("x".into()))).is_err());
        assert!(p.check_fields().is_ok() && p.shown_fields(Some(&s)).rows.is_empty());
        for name in formula_fields(FieldTable::Resource) {
            p.set_formula_in(FieldTable::Resource, f("Text9"), &format!("[{name}]"), false).unwrap_or_else(|e| panic!("{name}: {e}"));
            let errors = p.shown_resource_fields(Some(&s)).errors;
            assert!(errors.is_empty() || name == "Current Date", "{name}");
        }
    }

    fn f(name: &str) -> CustomField {
        CustomField::from_name(name).unwrap()
    }

    /// Phase (Dig 2 days from Monday 5 January 2026, Pour 3 days alongside), with a baseline a day shorter.
    fn plan() -> Project {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for (name, level, minutes) in [("Phase", 1, 480), ("Dig", 2, 480), ("Pour", 2, 960)] {
            let id = p.add_task(name, minutes).unwrap();
            p.task_mut(id).unwrap().outline_level = level;
        }
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 0, None, None).unwrap();
        for t in &mut p.tasks {
            t.duration += 480;
        }
        p
    }

    /// What `formula` shows in `field` for Dig.
    fn shown(field: &str, formula: &str) -> String {
        let mut p = plan();
        p.set_formula(f(field), formula, false).unwrap_or_else(|e| panic!("{formula}: {e}"));
        let mut s = schedule(&p).unwrap();
        s.today = Some("2026-01-20".parse().unwrap());
        SheetText::new(&p, Some(&s)).cell(1, Column::Custom(f(field)))
    }

    #[test]
    fn formulas_give_what_visual_basic_and_project_s_functions_do() {
        for (field, formula, want) in [
            ("Number1", "1 + 2 * 3 ^ 2 - 4 / 2", "17"),
            ("Number1", "-2 ^ 2 + 7 \\ 2 + 7 Mod 4", "2"),
            ("Number1", "2 - 3 - 4", "-5"),
            ("Text1", "\"a\" & 1 + 2 & \"\"\"\"", "a3\""),
            ("Text1", "0.1 + 0.2", "0.3"),
            ("Flag1", "Not 1 > 2 And \"abc\" = \"ABC\"", "Yes"),
            ("Flag1", "[Critical] = \"Yes\" Or [Summary]", "No"),
            ("Number1", "6 And 3", "2"),
            ("Duration1", "[Duration] * 3", "6d"),
            ("Duration1", "[Baseline Duration] - [Duration]", "-1d"),
            ("Number1", "[Finish Variance] / [Minutes Per Day]", "1"),
            ("Text1", "ProjDurConv([Duration], pjHours) & \" of \" & [Name]", "16h of Dig"),
            ("Text1", "ProjDurConv(\"960\", \"d\")", "2d"),
            ("Duration2", "ProjDateDiff([Start], [Finish])", "2d"),
            ("Number1", "ProjDateDiff(#2026-01-12#, #1/5/2026#)", "-2400"),
            ("Date1", "ProjDateAdd([Start], \"5d\")", "2026-01-09"),
            ("Date1", "ProjDateSub(#2026-01-12 12:00#, 480)", "2026-01-09"),
            ("Date1", "ProjDateAdd([Start], 2400 + 1)", "2026-01-12"),
            ("Text1", "IIf([Actual Finish] = ProjDateValue(\"NA\"), \"Open\", \"Done\")", "Open"),
            ("Text1", "[Actual Finish]", "NA"),
            ("Finish1", "[Actual Finish]", ""),
            ("Finish1", "[Finish]", "2026-01-06"),
            ("Number1", "DateDiff(\"d\", [Start], Now())", "15"),
            ("Number1", "Int([Current Date]) - Int([Start])", "15"),
            ("Number1", "DateDiff(\"ww\", #2026-01-05#, #2026-01-11#) * 10 + DateDiff(\"m\", #2025-12-31#, #2026-02-01#)", "12"),
            ("Date1", "DateAdd(\"m\", 1, #2026-01-31#)", "2026-02-28"),
            ("Date1", "DateSerial(2026, 14, 0)", "2027-01-31"),
            ("Number1", "Weekday([Start]) * 100 + DatePart(\"ww\", [Start])", "202"),
            ("Text1", "Format([Start], \"ddd d mmm yyyy hh:nn\")", "Mon 5 Jan 2026 08:00"),
            ("Text1", "Format(-1234567.891, \"£#,##0.00\") & Format(0.256, \" 0.#%\")", "-£1,234,567.89 25.6%"),
            ("Text1", "Switch([Duration] > 5000, \"Long\", [Duration] > 900, \"Middling\", True, \"Short\")", "Middling"),
            ("Text1", "Choose(2, \"a\", \"b\")", "b"),
            ("Text1", "UCase(Left([Name], 1)) & Mid(\"abcdef\", 2, 3) & Right(\"xyz\", 2) & Trim(\"  t \")", "Dbcdyzt"),
            ("Number1", "InStr(\"Digging\", \"g\") * 10 + InStr(4, \"Digging\", \"g\") + Len(\"né\") * 100", "234"),
            ("Number1", "Val(\"12.5 days\") + CInt(2.5) + Fix(-1.5) + Int(-1.5) + Sgn(-3) + Abs(-3)", "13.5"),
            ("Cost1", "[Duration] / 60 * 10.255", "£164.08"),
            ("Cost1", "[Cost] + 1", "£1.00"),
            ("Text1", "IIf([Baseline3 Finish] > [Finish], \"none\", 1 / 0)", "none"),
            ("Text1", "[Outline Level] & [ID] & [Predecessors]", "22"),
            // Can't be worked out.
            ("Text1", "1 / 0", FORMULA_ERROR),
            ("Number1", "\"abc\" * 2", FORMULA_ERROR),
            ("Number1", "10 ^ 300 * 10 ^ 300", FORMULA_ERROR),
        ] {
            assert_eq!(shown(field, formula), want, "{formula}");
        }
    }

    #[test]
    fn a_formula_that_can_t_be_read_says_why() {
        let mut p = plan();
        for (formula, why) in [
            ("1 +", "ends too soon"),
            ("(1", "( with no )"),
            ("[Nothing]", "[Nothing]"),
            ("Shell(\"x\")", "Shell"),
            ("Left(\"a\")", "Left(text, length)"),
            ("Switch(1, 2, 3)", "Switch"),
            ("\"a", "closing"),
            ("1 2", "after its end"),
            ("1; 2", "';'"),
            ("#nonsense#", "no date"),
            ("[Number1] + 1", "Number1"),
        ] {
            let e = p.set_formula(f("Number1"), formula, false).unwrap_err().to_string();
            assert!(e.contains(why), "{formula}: {e}");
        }
        assert!(p.set_formula(f("Outline Code1"), "1", false).is_err());
        for deep in ["(".repeat(5_000), "-".repeat(9_000), "Not ".repeat(2_000), format!("1{}", "+1".repeat(4_000)), "Abs(".repeat(2_000)] {
            assert!(p.set_formula(f("Number1"), &deep, false).unwrap_err().to_string().contains("too many"));
        }
        assert!(p.set_formula(f("Number1"), &"1".repeat(MAX_FORMULA + 1), false).is_err());
        assert!(p.task_fields.is_empty());
    }

    #[test]
    fn formulas_read_each_other_in_order_and_never_in_a_loop() {
        let mut p = plan();
        p.set_field_name(FieldTable::Task, f("Number9"), "Score").unwrap();
        p.set_formula(f("Number1"), "[score] * 2", false).unwrap();
        assert_eq!(p.formula(f("Number1")), Some("[Number9] * 2"));
        p.set_formula(f("Number9"), "=[ID] + 1", false).unwrap();
        // A field called as a built-in one since changes nothing kept, nor what is set again unchanged.
        p.set_field_name(FieldTable::Task, f("Number8"), "ID").unwrap();
        p.set_formula(f("Number9"), "= [ID] + 1", false).unwrap();
        assert_eq!(p.kept_ref(FieldTable::Task, "id"), built_in(FieldTable::Task, "ID"));
        assert_eq!(p.formula(f("Number9")), Some("[ID] + 1"));
        p.set_formula(f("Number7"), "[ID] + 1", false).unwrap();
        assert_eq!(p.formula(f("Number7")), Some("[Number8] + 1"), "typed, it is the custom field");
        p.set_formula(f("Number7"), "", false).unwrap();
        p.set_field_name(FieldTable::Task, f("Number8"), "").unwrap();
        assert!(p.set_formula(f("Number9"), "[Number1]", false).is_err());
        let all = p.shown_fields(None);
        assert_eq!(all.rows[&2][&f("Number1")], FieldValue::Number(80_000));
        // Summaries show nothing, the formula or a roll-up, as asked.
        assert!(!all.rows[&0].contains_key(&f("Number1")));
        p.set_formula(f("Number1"), "[score] * 2", true).unwrap();
        // Score shows nothing on the summary, so it counts as 0.
        assert_eq!(p.shown_fields(None).rows[&0][&f("Number1")], FieldValue::Number(0));
        p.set_rollup(f("Number1"), Some(Rollup::Sum)).unwrap();
        assert_eq!(p.shown_fields(None).rows[&0][&f("Number1")], FieldValue::Number(140_000));
        // Nothing is typed over one.
        let dig = p.tasks[1].id;
        assert!(p.set_task_field(dig, f("Number1"), Some(FieldValue::Number(1))).is_err());
        // A damaged file's loop and unknown words are errors, not hangs.
        p.setup(FieldTable::Task, f("Number9"), |s| s.formula = "[Number1]".into());
        p.setup(FieldTable::Task, f("Text1"), |s| s.formula = "Shell(1".into());
        let all = p.shown_fields(None);
        assert!([f("Number1"), f("Number9"), f("Text1")].iter().all(|x| all.errors.contains(&(1, *x))));
    }

    #[test]
    fn a_costly_formula_stops() {
        let mut p = plan();
        let one = p.tasks[1].clone();
        p.tasks.resize(20_000, one);
        for n in 1..=20 {
            p.set_formula(CustomField::new(FieldKind::Text, n).unwrap(), "Space(9000) & ProjDateAdd(#0001-01-01#, 9999999)", false).unwrap();
        }
        let start = std::time::Instant::now();
        assert!(!p.shown_fields(None).errors.is_empty());
        assert!(start.elapsed().as_secs() < 60);
    }

    proptest::proptest! {
        #[test]
        fn no_formula_panics(words in proptest::collection::vec(proptest::sample::select(vec![
            "1", "0", "9e9", "-", "+", "*", "/", "\\", "^", "Mod", "And", "Not", "&", "=", "<", ">", "(", ")", ",", "\"x\"", "\"-5d\"", "\"NA\"", "#2026-01-05#",
            "[Start]", "[Actual Start]", "[Duration]", "[Cost]", "[Flag1]", "99999999999999", ".5", "IIf(", "DateAdd(\"m\",", "DateAdd(\"h\",", "DateSerial(",
            "ProjDateAdd(", "ProjDateDiff(", "ProjDurConv(", "Format(", "\"#,##0.0#%\"", "\"dddd mmmm yy\"", "Mid(", "InStr(", "Chr(", "Space(", "CDate(", "Weekday(",
        ]), 0..14), any in ".{0,40}") {
            let mut p = plan();
            for (kind, text) in [("Text1", words.join(" ")), ("Date1", words.join(" ")), ("Number1", any)] {
                let _ = p.set_formula(f(kind), &text, true);
            }
            let s = schedule(&p).unwrap();
            let _ = p.shown_fields(Some(&s));
        }
    }
}
