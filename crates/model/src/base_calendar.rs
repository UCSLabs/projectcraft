//! Base calendars: the project calendar and the others a plan holds, such as a night shift's. A
//! work resource's calendar can be based on any of them ([`crate::Resource::base`]), and a task can
//! have one as its own ([`crate::Task::calendar`]).
//!
//! The scheduler walks calendars given as differences from the project calendar
//! ([`ResourceCalendar`]), so whatever an assignment works on is turned into those once a schedule
//! ([`Worked`]): its resource's calendar, its task's, or the time both share.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::row_of::RowOf;
use crate::{
    Calendar, CalendarException, Date, DaySource, MINUTES_IN_DAY, ModelError, Project, Resource, ResourceCalendar, ResourceId, ResourceType, Rules,
    Task, TaskId, WorkWeek, WorkingTime, calendar_rules::Days,
};

/// Most base calendars one project holds besides the project calendar.
pub const MAX_CALENDARS: usize = 1_000;
/// Longest calendar name, in characters.
const MAX_NAME: usize = 255;
/// Most calendar days looked at while turning a plan's calendars into differences, so a hostile
/// file of many resources on a crowded calendar ends in an error, not in all the memory there is.
const MAX_WORKED_DAYS: usize = 20_000_000;

/// A base calendar's Unique ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CalendarId(pub u32);

impl fmt::Display for CalendarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A base calendar other than the project calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaseCalendar {
    pub id: CalendarId,
    pub name: String,
    #[serde(default)]
    pub calendar: Calendar,
    /// It came with an inserted plan: that plan, and its Unique ID there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<(String, CalendarId)>,
}

/// A calendar to change: a base calendar, or a work resource's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarOf {
    Base(CalendarId),
    Resource(ResourceId),
}

/// What a new base calendar starts as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewCalendar {
    /// Monday to Friday, 8:00–12:00 and 13:00–17:00.
    Standard,
    /// All day, every day.
    AllHours,
    /// Monday night to Saturday morning, 23:00–8:00 with an hour's break from 3:00.
    NightShift,
    /// The working week and work weeks of another, without its exceptions, as Microsoft Project
    /// copies a calendar.
    CopyOf(CalendarId),
}

pub(crate) fn standard_name() -> String {
    "Standard".into()
}

pub(crate) fn is_standard_name(name: &str) -> bool {
    name == "Standard"
}

pub(crate) fn first_calendar() -> CalendarId {
    CalendarId(1)
}

pub(crate) fn is_first_calendar(id: &CalendarId) -> bool {
    *id == first_calendar()
}

/// A calendar's name, trimmed; refused when empty, too long or holding control characters.
fn check_calendar_name(name: &str) -> Result<String, ModelError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ModelError::Invalid(format!("a calendar needs a name of up to {MAX_NAME} characters")));
    }
    Ok(name.into())
}

fn night_shift() -> Result<Calendar, ModelError> {
    let t = |from: u16, to: u16| WorkingTime { from: from * 60, to: to * 60 };
    let mut c = Calendar::default();
    c.set_weekday_times(5, vec![t(0, 3), t(4, 8)])?;
    for day in 1..5 {
        c.set_weekday_times(day, vec![t(0, 3), t(4, 8), t(23, 24)])?;
    }
    c.set_weekday_times(0, vec![t(23, 24)])?;
    Ok(c)
}

fn all_hours() -> Result<Calendar, ModelError> {
    let mut c = Calendar::default();
    for day in 0..7 {
        c.set_weekday_times(day, vec![WorkingTime { from: 0, to: MINUTES_IN_DAY }])?;
    }
    Ok(c)
}

impl Project {
    /// A base calendar by its ID: the project calendar or another.
    pub fn base_calendar(&self, id: CalendarId) -> Result<&Calendar, ModelError> {
        if id == self.calendar_id {
            return Ok(&self.calendar);
        }
        self.calendars.iter().find(|c| c.id == id).map(|c| &c.calendar).ok_or_else(|| no_calendar(id))
    }

    /// A base calendar to change. Afterwards call [`Project::check_resource_weeks`].
    pub fn base_calendar_mut(&mut self, id: CalendarId) -> Result<&mut Calendar, ModelError> {
        if id == self.calendar_id {
            return Ok(&mut self.calendar);
        }
        self.calendars.iter_mut().find(|c| c.id == id).map(|c| &mut c.calendar).ok_or_else(|| no_calendar(id))
    }

    /// Adds a named exception to a calendar, or replaces the one at `at`.
    pub fn put_exception(&mut self, on: CalendarOf, at: Option<usize>, e: CalendarException) -> Result<(), ModelError> {
        match (on, at) {
            (CalendarOf::Base(id), None) => self.base_calendar_mut(id)?.add_rule(e),
            (CalendarOf::Base(id), Some(i)) => self.base_calendar_mut(id)?.change_rule(i, e),
            (CalendarOf::Resource(id), None) => self.edit_calendar(id, |c| c.add_rule(e)),
            (CalendarOf::Resource(id), Some(i)) => self.edit_calendar(id, |c| c.change_rule(i, e)),
        }
    }

    /// Removes a calendar's named exception at `i`.
    pub fn remove_named_exception(&mut self, on: CalendarOf, i: usize) -> Result<(), ModelError> {
        match on {
            CalendarOf::Base(id) => self.base_calendar_mut(id)?.remove_rule(i),
            CalendarOf::Resource(id) => self.edit_calendar(id, |c| c.remove_rule(i)),
        }
    }

    /// Replaces a calendar's work weeks.
    pub fn set_work_weeks(&mut self, on: CalendarOf, weeks: Vec<WorkWeek>) -> Result<(), ModelError> {
        match on {
            CalendarOf::Base(id) => self.base_calendar_mut(id)?.set_work_weeks(weeks),
            CalendarOf::Resource(id) => self.edit_calendar(id, |c| c.set_work_weeks(weeks)),
        }
    }

    /// Every base calendar's ID and name, the project calendar first.
    pub fn calendar_names(&self) -> impl Iterator<Item = (CalendarId, &str)> {
        std::iter::once((self.calendar_id, self.calendar_name.as_str())).chain(self.calendars.iter().map(|c| (c.id, c.name.as_str())))
    }

    /// The calendar a resource's own is based on: the one it names, else the project calendar.
    pub fn base_of(&self, r: &Resource) -> &Calendar {
        r.base.and_then(|id| self.base_calendar(id).ok()).unwrap_or(&self.calendar)
    }

    /// A new calendar's name: checked, and not another's (any case).
    fn free_calendar_name(&self, name: &str, except: Option<CalendarId>) -> Result<String, ModelError> {
        let name = check_calendar_name(name)?;
        let lower = name.to_lowercase();
        match self.calendar_names().find(|(id, n)| Some(*id) != except && n.to_lowercase() == lower) {
            Some(_) => Err(ModelError::Invalid(format!("there is already a calendar called {name}"))),
            None => Ok(name),
        }
    }

    pub fn add_calendar(&mut self, name: &str, new: NewCalendar) -> Result<CalendarId, ModelError> {
        if self.calendars.len() >= MAX_CALENDARS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_CALENDARS} calendars")));
        }
        let name = self.free_calendar_name(name, None)?;
        let calendar = match new {
            NewCalendar::Standard => Calendar::default(),
            NewCalendar::AllHours => all_hours()?,
            NewCalendar::NightShift => night_shift()?,
            NewCalendar::CopyOf(id) => self.base_calendar(id)?.without_exceptions()?,
        };
        let max = self.calendar_names().map(|(id, _)| id.0).max().unwrap_or(0);
        let id = CalendarId(max.checked_add(1).ok_or_else(|| ModelError::Invalid("no calendar IDs are left".into()))?);
        self.calendars.push(BaseCalendar { id, name, calendar, from: None });
        Ok(id)
    }

    pub fn rename_calendar(&mut self, id: CalendarId, name: &str) -> Result<(), ModelError> {
        let name = self.free_calendar_name(name, Some(id))?;
        if id == self.calendar_id {
            self.calendar_name = name;
            return Ok(());
        }
        self.calendars.iter_mut().find(|c| c.id == id).map(|c| c.name = name).ok_or_else(|| no_calendar(id))
    }

    /// Deletes a base calendar; refused for the project calendar and for one a task or resource uses.
    pub fn delete_calendar(&mut self, id: CalendarId) -> Result<(), ModelError> {
        self.base_calendar(id)?;
        if id == self.calendar_id {
            return Err(ModelError::Invalid("the project calendar can't be deleted: choose another as the project calendar first".into()));
        }
        let tasks = self.tasks.iter().filter(|t| t.calendar == Some(id)).map(|t| t.name.as_str());
        let users: Vec<&str> = tasks.chain(self.resources.iter().filter(|r| r.base == Some(id)).map(|r| r.name.as_str())).collect();
        if let Some(first) = users.first() {
            let more = if users.len() > 1 { format!(" and {} more", users.len() - 1) } else { String::new() };
            return Err(ModelError::Invalid(format!("the calendar is used by {first}{more}: give them another first")));
        }
        self.calendars.retain(|c| c.id != id);
        Ok(())
    }

    /// Makes another base calendar the project calendar. The one it replaces stays, and the
    /// resources that followed it still do.
    pub fn set_project_calendar(&mut self, id: CalendarId) -> Result<(), ModelError> {
        if id == self.calendar_id {
            return Ok(());
        }
        let c = self.calendars.iter_mut().find(|c| c.id == id).ok_or_else(|| no_calendar(id))?;
        let old = self.calendar_id;
        std::mem::swap(&mut c.calendar, &mut self.calendar);
        std::mem::swap(&mut c.name, &mut self.calendar_name);
        std::mem::swap(&mut c.id, &mut self.calendar_id);
        for r in self.resources.iter_mut().filter(|r| r.kind == ResourceType::Work && r.base.is_none()) {
            r.base = Some(old);
        }
        Ok(())
    }

    /// Bases a work resource's calendar on another base calendar.
    pub fn set_resource_base(&mut self, id: ResourceId, base: CalendarId) -> Result<(), ModelError> {
        self.base_calendar(base)?;
        self.own_calendar(id)?;
        self.resource_mut(id)?.base = Some(base).filter(|b| *b != self.calendar_id);
        self.check_resource_weeks()
    }

    /// Gives a task a calendar of its own, or none, and says whether its resources' calendars
    /// are ignored while it has one.
    pub fn set_task_calendar(&mut self, id: TaskId, calendar: Option<CalendarId>, ignore_resources: bool) -> Result<(), ModelError> {
        if let Some(c) = calendar {
            self.base_calendar(c)?;
        }
        let t = self.task_mut(id)?;
        t.calendar = calendar;
        t.ignore_resource_calendar = ignore_resources && calendar.is_some();
        Ok(())
    }

    /// Refuses a file's calendars when an ID is zero, repeated or missing, or a name is repeated.
    pub fn check_calendars(&mut self) -> Result<(), ModelError> {
        if self.calendars.len() > MAX_CALENDARS {
            return Err(ModelError::Invalid(format!("more than {MAX_CALENDARS} calendars")));
        }
        let (mut ids, mut names) = (BTreeSet::new(), BTreeSet::new());
        for (id, name) in self.calendar_names() {
            check_calendar_name(name)?;
            if id.0 == 0 || !ids.insert(id) || !names.insert(name.to_lowercase()) {
                return Err(ModelError::Invalid(format!("calendar {id} ({name}): its ID or name is used twice, or its ID is zero")));
            }
        }
        let used = self.tasks.iter().filter_map(|t| t.calendar).chain(self.resources.iter().filter_map(|r| r.base));
        if let Some(id) = { used }.find(|id| !ids.contains(id)) {
            return Err(no_calendar(id));
        }
        for r in self.resources.iter_mut().filter(|r| r.kind != ResourceType::Work) {
            r.base = None;
        }
        Ok(())
    }

    /// The working time an assignment of `t` to `r` (none: the task's own) is scheduled in: the
    /// resource's calendar, the task's, or the time both share; every minute for an elapsed
    /// duration, which ignores calendars.
    pub(crate) fn working_time_for(&self, t: &Task, r: Option<&Resource>) -> Cow<'_, Calendar> {
        if t.duration_unit.is_elapsed()
            && let Ok(c) = all_hours()
        {
            return Cow::Owned(c);
        }
        let own = r.filter(|r| r.kind == ResourceType::Work && !(t.ignore_resource_calendar && t.calendar.is_some()));
        let own = own.map(|r| self.calendar_of(r));
        let task = t.calendar.and_then(|id| self.base_calendar(id).ok()).filter(|c| c.works_a_weekday());
        match (own, task) {
            (None, None) => Cow::Borrowed(&self.calendar),
            (Some(own), None) => own,
            (None, Some(task)) => Cow::Borrowed(task),
            // Two calendars that share no working weekday: the task's.
            (Some(own), Some(task)) => common(&own, task).map_or(Cow::Borrowed(task), Cow::Owned),
        }
    }

    /// A work resource's calendar in full; the project calendar when it has no working weekday.
    pub(crate) fn calendar_of(&self, r: &Resource) -> Cow<'_, Calendar> {
        let base = self.base_of(r);
        if r.kind != ResourceType::Work || !r.calendar.works_a_weekday(base) {
            Cow::Borrowed(&self.calendar)
        } else if r.calendar.is_empty() {
            Cow::Borrowed(base)
        } else {
            Cow::Owned(r.calendar.on(base))
        }
    }

    /// The tasks whose calendar shares no working weekday with an assigned resource's, by name:
    /// they are scheduled on the task's calendar alone.
    pub fn tasks_without_common_time(&self) -> Vec<&str> {
        let tasks: HashMap<TaskId, &Task> =
            self.tasks.iter().filter(|t| t.calendar.is_some() && !t.ignore_resource_calendar).map(|t| (t.id, t)).collect();
        if tasks.is_empty() {
            return Vec::new();
        }
        let resources: HashMap<ResourceId, &Resource> = self.resources.iter().filter(|r| r.kind == ResourceType::Work).map(|r| (r.id, r)).collect();
        let mut seen: HashMap<(ResourceId, CalendarId), bool> = HashMap::new();
        let mut out: BTreeMap<TaskId, &str> = BTreeMap::new();
        for a in self.assignments.iter().filter(|a| crate::schedule::works(a)) {
            let (Some(t), Some(r)) = (tasks.get(&a.task), resources.get(&a.resource)) else { continue };
            let Some(id) = t.calendar else { continue };
            let apart = *seen.entry((r.id, id)).or_insert_with(|| {
                self.base_calendar(id).is_ok_and(|c| {
                    let base = self.base_of(r);
                    !(0..7).any(|i| !shared(r.calendar.weekday_times(base, i), c.weekday_times(i)).is_empty())
                })
            });
            if apart {
                out.insert(t.id, &t.name);
            }
        }
        out.into_values().collect()
    }
}

fn no_calendar(id: CalendarId) -> ModelError {
    ModelError::Invalid(format!("there is no calendar with ID {id}"))
}

/// The times in both lists.
fn shared(a: &[WorkingTime], b: &[WorkingTime]) -> Vec<WorkingTime> {
    let mut out: Vec<WorkingTime> =
        a.iter().flat_map(|x| b.iter().map(|y| WorkingTime { from: x.from.max(y.from), to: x.to.min(y.to) })).filter(|t| t.from < t.to).collect();
    out.sort();
    out
}

/// The time two calendars share; `None` when that is no weekday at all.
fn common(a: &Calendar, b: &Calendar) -> Option<Calendar> {
    let week: [Vec<WorkingTime>; 7] = std::array::from_fn(|i| shared(a.weekday_times(i), b.weekday_times(i)));
    if week.iter().all(Vec::is_empty) {
        return None;
    }
    let dates: BTreeSet<Date> = a.exceptions.keys().chain(b.exceptions.keys()).copied().collect();
    let mut c = Calendar::of_week(week);
    for d in dates {
        c.put(d, &shared(a.times_on(d), b.times_on(d)));
    }
    Some(c)
}

/// `c` as what differs from the project calendar, for the scheduler to walk.
fn differences(project: &Calendar, c: &Calendar) -> ResourceCalendar {
    let week: [Option<Vec<WorkingTime>>; 7] =
        std::array::from_fn(|i| Some(c.weekday_times(i)).filter(|t| *t != project.weekday_times(i)).map(<[_]>::to_vec));
    let mut exceptions = BTreeMap::new();
    for d in project.exceptions.keys().chain(c.exceptions.keys()) {
        let want = c.times_on(*d);
        // What the walk gives the day without an exception of its own.
        let now = if project.exceptions.contains_key(d) { project.times_on(*d) } else { c.weekday_times(usize::from(d.weekday())) };
        if want != now {
            exceptions.insert(*d, want.to_vec());
        }
    }
    ResourceCalendar::new(week, exceptions)
}

/// Whether a work resource's time differs from the project calendar.
fn differs(r: &Resource) -> bool {
    r.base.is_some() || !r.calendar.is_empty()
}

/// Whose time an assignment works in: its resource's, its task's calendar, or both; or every
/// minute (`true`), for a task with an elapsed duration.
type Key = (Option<ResourceId>, Option<CalendarId>, bool);

/// The calendars a plan's tasks and assignments work on that differ from the project calendar,
/// each once, as differences from it.
pub(crate) struct Worked<'a> {
    each: Vec<Cow<'a, ResourceCalendar>>,
    // Asked for every assignment, and few: quicker in order than hashed.
    by: BTreeMap<Key, Option<usize>>,
    resources: BTreeMap<ResourceId, &'a Resource>,
    /// The same for a task with no calendar of its own, as nearly all are, by the resource's row:
    /// asked for every assignment of the plan.
    plain: Vec<Option<usize>>,
    rows: RowOf<ResourceId>,
}

/// Whether a task works on the project calendar but for its resources.
fn is_plain(t: &Task) -> bool {
    t.calendar.is_none() && !t.duration_unit.is_elapsed()
}

impl<'a> Worked<'a> {
    /// `leaf` says whether a row is scheduled itself (not a summary).
    pub fn of(p: &'a Project, leaf: impl Fn(usize) -> bool) -> Result<Worked<'a>, ModelError> {
        let work = p.resources.iter().filter(|r| r.kind == ResourceType::Work);
        let mut w = Worked {
            each: Vec::new(),
            by: BTreeMap::new(),
            resources: work.map(|r| (r.id, r)).collect(),
            plain: vec![None; p.resources.len()],
            rows: RowOf::resources(&p.resources),
        };
        if p.tasks.iter().all(|t| t.calendar.is_none() && !t.duration_unit.is_elapsed()) && !w.resources.values().any(|r| differs(r)) {
            return Ok(w);
        }
        let rows = RowOf::new(&p.tasks);
        let mut days = 0usize;
        for (_, t) in p.tasks.iter().enumerate().filter(|(i, t)| (t.calendar.is_some() || t.duration_unit.is_elapsed()) && leaf(*i)) {
            w.add(p, t, None, &mut days)?;
        }
        // A task's assignments are mostly together.
        let mut last: Option<(TaskId, Option<&Task>)> = None;
        let mut seen = vec![false; p.resources.len()];
        for a in p.assignments.iter().filter(|a| crate::schedule::works(a)) {
            let t =
                last.filter(|(id, _)| *id == a.task).map_or_else(|| rows.get(a.task).filter(|i| leaf(*i)).and_then(|i| p.tasks.get(i)), |(_, t)| t);
            last = Some((a.task, t));
            let Some(t) = t else { continue };
            let row = w.rows.get(a.resource).filter(|_| is_plain(t));
            if row.and_then(|r| seen.get(r)) == Some(&true) {
                continue;
            }
            w.add(p, t, Some(a.resource), &mut days)?;
            if let Some(row) = row {
                let at = w.by.get(&w.key(t, Some(a.resource))).copied().flatten();
                w.plain.get_mut(row).into_iter().for_each(|x| *x = at);
                seen.get_mut(row).into_iter().for_each(|x| *x = true);
            }
        }
        Ok(w)
    }

    fn key(&self, t: &Task, r: Option<ResourceId>) -> Key {
        if t.duration_unit.is_elapsed() {
            return (None, None, true);
        }
        let counts = |r: &ResourceId| match self.resources.get(r) {
            None => false,
            Some(_) if t.calendar.is_some() => !t.ignore_resource_calendar,
            Some(r) => differs(r),
        };
        (r.filter(counts), t.calendar, false)
    }

    fn add(&mut self, p: &'a Project, t: &Task, r: Option<ResourceId>, days: &mut usize) -> Result<(), ModelError> {
        let key = self.key(t, r);
        if key == (None, None, false) || self.by.contains_key(&key) {
            return Ok(());
        }
        let r = key.0.and_then(|r| self.resources.get(&r).copied());
        // Differences from the project calendar already, as most resources' are.
        let plain = r.filter(|r| {
            t.calendar.is_none() && r.base.is_none() && (p.calendar.rules().work_weeks().is_empty() || r.calendar.week.iter().all(Option::is_none))
        });
        let c = match plain {
            Some(r) if r.calendar.works_a_weekday(&p.calendar) => Cow::Borrowed(&r.calendar),
            Some(_) => Cow::Owned(ResourceCalendar::default()),
            None => {
                let size = |c: &Calendar| c.exceptions.len();
                let task = t.calendar.and_then(|id| p.base_calendar(id).ok()).map_or(0, size);
                let own = r.map_or(0, |r| size(p.base_of(r)).saturating_add(r.calendar.exceptions.len()));
                *days = days.saturating_add(size(&p.calendar)).saturating_add(task).saturating_add(own);
                if *days > MAX_WORKED_DAYS {
                    return Err(ModelError::Invalid("the plan's calendars hold too many exceptions between them to schedule".into()));
                }
                Cow::Owned(differences(&p.calendar, &p.working_time_for(t, r)))
            }
        };
        let at = (!c.is_empty()).then(|| {
            self.each.push(c);
            self.each.len() - 1
        });
        self.by.insert(key, at);
        Ok(())
    }

    pub fn each(&self) -> &[Cow<'a, ResourceCalendar>] {
        &self.each
    }

    /// Which of [`Worked::each`] `t` works on with `r`; `None` for the project calendar.
    pub fn index(&self, t: &Task, r: Option<ResourceId>) -> Option<usize> {
        if let Some(r) = r.filter(|_| is_plain(t)) {
            return self.rows.get(r).and_then(|row| self.plain.get(row).copied().flatten());
        }
        self.by.get(&self.key(t, r)).copied().flatten()
    }
}

impl Calendar {
    /// A calendar of this week, Monday first, with no exceptions.
    pub(crate) fn of_week(week: [Vec<WorkingTime>; 7]) -> Calendar {
        let mut c = Calendar { working: std::array::from_fn(|i| week.get(i).is_some_and(|t| !t.is_empty())), ..Calendar::default() };
        for (slot, t) in c.week_times.iter_mut().zip(week) {
            *slot = crate::own_times(t);
        }
        c
    }

    fn without_exceptions(&self) -> Result<Calendar, ModelError> {
        let mut c = Calendar { working: self.working, week_times: self.week_times.clone(), ..Calendar::default() };
        c.set_work_weeks(self.rules().work_weeks().to_vec())?;
        Ok(c)
    }

    /// Whether any weekday is worked.
    pub fn works_a_weekday(&self) -> bool {
        self.working.contains(&true)
    }

    /// Whether `d` is decided by a work week.
    pub(crate) fn in_work_week(&self, d: Date) -> bool {
        matches!(Rules::source(self.rules(), d), Some(DaySource::WorkWeek(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{parse_working_time, schedule};

    fn d(text: &str) -> Date {
        text.parse().unwrap()
    }

    fn holiday(on: &str) -> CalendarException {
        CalendarException { name: "Holiday".into(), start: d(on), finish: d(on), occurrences: None, recurrence: Default::default(), times: vec![] }
    }

    /// A plan of one ten-day task from Monday 11 January 2027, with Friday 15 a holiday.
    fn plan() -> (Project, TaskId) {
        let mut p = Project::new("t", d("2027-01-11"));
        p.calendar.add_rule(holiday("2027-01-15")).unwrap();
        let t = p.add_task("Walls", 10 * 480).unwrap();
        (p, t)
    }

    #[test]
    fn worked_example_two_resources_on_different_base_calendars() {
        let (mut p, t) = plan();
        let four = p.add_calendar("Four Day Week", NewCalendar::CopyOf(p.calendar_id)).unwrap();
        assert!(p.base_calendar(four).unwrap().is_workday(d("2027-01-15")), "a copy has no exceptions");
        p.base_calendar_mut(four).unwrap().set_weekday_times(4, vec![]).unwrap();
        let mo = p.add_resource(Some("Mo"), ResourceType::Work, None).unwrap();
        let bea = p.add_resource(Some("Bea"), ResourceType::Work, None).unwrap();
        p.set_resource_base(bea, four).unwrap();
        p.assign(t, mo, Some(crate::Units::Work(10_000))).unwrap();
        p.assign(t, bea, Some(crate::Units::Work(5_000))).unwrap();
        let s = schedule(&p).unwrap();
        // Mo skips the holiday; Bea works no Fridays.
        assert_eq!(s.assignments.get(&(t, mo)).copied().unwrap().1.date, d("2027-01-25"));
        assert_eq!(s.assignments.get(&(t, bea)).copied().unwrap().1.date, d("2027-01-26"));
        assert_eq!(s.tasks[&t].finish, d("2027-01-26"));
        let work: Vec<i64> = p.assignments.iter().map(|a| a.work).collect();
        assert_eq!(work, [80 * 60, 40 * 60]);
        let u = p.usage(&s).unwrap();
        assert!(!u.resources[1].days.contains_key(&d("2027-01-22")));
        assert!(p.delete_calendar(four).unwrap_err().to_string().contains("Bea"));
    }

    #[test]
    fn a_task_calendar_schedules_its_task_alone_and_shares_time_with_a_resource() {
        let (mut p, t) = plan();
        let all = p.add_calendar("Curing", NewCalendar::AllHours).unwrap();
        p.set_task_calendar(t, Some(all), false).unwrap();
        // 80 hours round the clock from 8:00, when the project's day starts, on Monday the 11th.
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&t].start_at.minute, s.tasks[&t].finish_at.date, s.tasks[&t].finish_at.minute), (480, d("2027-01-14"), 960));
        // With a resource, only the time both work: the resource's own.
        let mo = p.add_resource(Some("Mo"), ResourceType::Work, None).unwrap();
        p.assign(t, mo, Some(crate::Units::Work(10_000))).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish, d("2027-01-25"));
        // Ignoring the resource's calendar: the task's alone again.
        p.set_task_calendar(t, Some(all), true).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish, d("2027-01-14"));
        // Mornings only, shared with a resource who works Wednesdays to Fridays.
        let am = p.add_calendar("Mornings", NewCalendar::Standard).unwrap();
        for i in 0..5 {
            p.base_calendar_mut(am).unwrap().set_weekday_times(i, vec![parse_working_time("6:00-12:00").unwrap()]).unwrap();
        }
        p.set_resource_working(mo, [false, false, true, true, true, false, false]).unwrap();
        p.set_task_calendar(t, Some(am), false).unwrap();
        p.set_duration(t, 480, Default::default()).unwrap();
        let s = schedule(&p).unwrap();
        // Two four-hour mornings: Wednesday the 13th and Thursday the 14th.
        assert_eq!((s.tasks[&t].start, s.tasks[&t].finish), (d("2027-01-13"), d("2027-01-14")));
        assert_eq!((s.tasks[&t].start_at.minute, s.tasks[&t].finish_at.minute), (480, 720));
        assert!(p.tasks_without_common_time().is_empty());
        // No time in common: the task's calendar, and it is said.
        for i in 2..5 {
            p.base_calendar_mut(am).unwrap().set_weekday_times(i, vec![]).unwrap();
        }
        assert_eq!(p.tasks_without_common_time(), ["Walls"]);
        assert_eq!(schedule(&p).unwrap().tasks[&t].start, d("2027-01-11"));
    }

    #[test]
    fn choosing_another_project_calendar_leaves_resources_on_theirs() {
        let (mut p, t) = plan();
        let mo = p.add_resource(Some("Mo"), ResourceType::Work, None).unwrap();
        p.assign(t, mo, Some(crate::Units::Work(10_000))).unwrap();
        let before = schedule(&p).unwrap().tasks[&t].finish_at;
        let night = p.add_calendar("Night Shift", NewCalendar::NightShift).unwrap();
        assert_eq!((0..7).map(|i| p.base_calendar(night).unwrap().weekday_minutes(i)).sum::<i64>(), 2400);
        let standard = p.calendar_id;
        p.set_project_calendar(night).unwrap();
        assert_eq!((p.calendar_name.as_str(), p.resource(mo).unwrap().base), ("Night Shift", Some(standard)));
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish_at, before);
        assert!(p.delete_calendar(night).is_err() && p.add_calendar("standard", NewCalendar::Standard).is_err());
        p.set_project_calendar(standard).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish_at, before);
    }

    #[test]
    fn a_resources_own_weekday_beats_its_bases_work_week_but_not_its_exceptions() {
        let (mut p, t) = plan();
        let early = Some(vec![parse_working_time("6:00-14:00").unwrap()]);
        let week = WorkWeek {
            name: "Early".into(),
            start: d("2027-01-11"),
            finish: d("2027-01-17"),
            week: std::array::from_fn(|i| early.clone().filter(|_| i < 5)),
        };
        p.calendar.set_work_weeks(vec![week]).unwrap();
        let mo = p.add_resource(Some("Mo"), ResourceType::Work, None).unwrap();
        p.set_resource_weekday_times(mo, 1, Some(vec![parse_working_time("9:00-17:00").unwrap()])).unwrap();
        p.assign(t, mo, Some(crate::Units::Work(10_000))).unwrap();
        let c = p.resource_calendar(mo).unwrap();
        assert_eq!(c.times_on(d("2027-01-11"))[0].from, 360);
        assert_eq!(c.times_on(d("2027-01-12"))[0].from, 540);
        assert!(!c.is_workday(d("2027-01-15")));
        let r = p.resource(mo).unwrap();
        for n in 0..30 {
            let day = d("2027-01-04").add_days(n).unwrap();
            assert_eq!(r.calendar.times_on(&p.calendar, day), c.times_on(day), "{day}");
        }
        assert_eq!(schedule(&p).unwrap().tasks[&t].start_at.minute, 360);
    }

    #[test]
    fn many_resources_on_a_crowded_calendar_end_in_an_error() {
        let (mut p, t) = plan();
        let crowded = p.add_calendar("Crowded", NewCalendar::Standard).unwrap();
        let (start, finish) = crate::rule_dates();
        p.base_calendar_mut(crowded)
            .unwrap()
            .add_rule(CalendarException { start, finish: finish.min(d("2100-01-01")), ..holiday("2027-01-15") })
            .unwrap();
        for _ in 0..600 {
            let r = p.add_resource(None, ResourceType::Work, None).unwrap();
            p.set_resource_base(r, crowded).unwrap();
            let id = p.next_id;
            p.add_task(format!("T{id}"), 480).unwrap();
            p.assign(TaskId(id), r, Some(crate::Units::Work(10_000))).unwrap();
        }
        let _ = t;
        assert!(schedule(&p).unwrap_err().to_string().contains("too many exceptions"));
    }
}
