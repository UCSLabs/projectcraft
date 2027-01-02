//! A resource pool: another plan whose resources this one takes (`project.takeResources`), and
//! the work other plans give the resources they share, as it was when it was last counted
//! (`project.countPlan`): kept in this plan, so its dates never depend on another file.
//!
//! A plan can also share a pool ([`PoolLink`]): the pool then keeps the work of each plan that shares
//! it, under that plan's ID, so one file tells a plan about all the others.

use std::collections::BTreeMap;

use crate::base_calendar::BaseCalendar;
use crate::{CalendarId, Date, MAX_CALENDARS, MAX_MINUTES, ModelError, Project, Resource, ResourceId, ResourceType, Usage};
use serde::{Deserialize, Serialize};

pub const MAX_OTHER_PLANS: usize = 50;
/// Most days of work kept over every other plan together.
pub const MAX_OTHER_DAYS: usize = 200_000;

/// The work another plan gives this plan's resources.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtherPlan {
    /// Its file's name.
    pub name: String,
    /// The ID it has as one that shares a pool ([`Project::plan_id`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Kept::is_counted")]
    pub kept: Kept,
    /// Regular work by day, in minutes, of this plan's resources; the days in order.
    pub work: BTreeMap<ResourceId, Vec<(Date, i64)>>,
    /// When in those days, for leveling by the minute or the hour: in order, none over another.
    /// Without it (an older file, or too much to keep) a day's work is spread over the day.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub times: BTreeMap<ResourceId, Vec<Busy>>,
}

/// How another plan's work came to be kept here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Kept {
    /// Counted from its own file, under its name.
    #[default]
    Counted,
    /// This plan is the pool, and that one put it here.
    Shared,
    /// Read from the pool this plan shares; without an ID, the pool's own work.
    FromPool,
}

impl Kept {
    fn is_counted(&self) -> bool {
        *self == Kept::Counted
    }
}

/// The pool a plan shares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolLink {
    /// Its file's name, never its folder.
    pub file: String,
    /// A resource both have stays as it is here; else it becomes the pool's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plan_wins: bool,
}

/// What bringing a plan up to date from its pool found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoolRefresh {
    /// Resources here that the pool lacks.
    pub missing: Vec<String>,
    /// The plans whose work is now counted.
    pub plans: Vec<String>,
    /// The file name this plan's own work is under there.
    pub known_as: Option<String>,
}

/// What writing a plan's part of its pool changes there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PoolUpdate {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    /// Minutes of this plan's work there, as it was and as it will be.
    pub work: (i64, i64),
    /// How many resources that work is of.
    pub people: usize,
    /// The file name this plan's own work was under there.
    pub known_as: Option<String>,
}

impl PoolRefresh {
    pub fn text(&self) -> String {
        let mut out = match self.plans.is_empty() {
            true => "No other plan has work in the pool".to_owned(),
            false => format!("Counted the work of {}", self.plans.join(", ")),
        };
        if !self.missing.is_empty() {
            out.push_str(&format!("\nHere but not in the pool: {}", self.missing.join(", ")));
        }
        out
    }
}

impl PoolUpdate {
    pub fn text(&self) -> String {
        let list = |what: &str, names: &[String]| match names.is_empty() {
            true => format!("{what}: none"),
            false => format!("{what}: {}", names.join(", ")),
        };
        let hours = |m: i64| m.div_euclid(60);
        let (was, now) = self.work;
        [
            list("Resources added to the pool", &self.added),
            list("Resources changed in the pool", &self.changed),
            format!("This plan's work there: {} h of {} resources (it was {} h)", hours(now), self.people, hours(was)),
        ]
        .join("\n")
    }
}

/// From when until when another plan has a resource, at how many units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Busy {
    pub from: crate::Moment,
    pub to: crate::Moment,
    pub units: u32,
}

/// Whether anything of it is an amount of money.
fn has_rates(r: &Resource) -> bool {
    r.standard_rate != 0 || r.overtime_rate != 0 || r.cost_per_use != 0 || !r.rates.is_empty()
}

/// The name of a plan's file, as it is kept in another plan.
fn check_file(name: &str) -> Result<String, ModelError> {
    let name = crate::resource::clean(name);
    if name.is_empty() { Err(ModelError::Invalid("the other plan's file has no name".into())) } else { Ok(name) }
}

/// Whether both are the work of one plan: by ID, or by name where one is from before it had an ID.
fn same_work(a: &OtherPlan, b: &OtherPlan) -> bool {
    if a.id.is_some() && b.id.is_some() { a.id == b.id } else { a.name == b.name }
}

/// The work of a plan's own people: those of plans inserted in it are those plans' to share.
fn own_usage(plan: &Project, usage: &Usage) -> Usage {
    let mut usage = usage.clone();
    usage.resources.retain(|u| plan.resource(u.id).is_ok_and(|r| r.details.from.is_none()));
    usage
}

fn not_sharing() -> ModelError {
    ModelError::Invalid("this plan shares no resource pool: choose one in Resource > Share Resources first".into())
}

impl Project {
    /// Adds the resources of `pool` this plan lacks, by name (any case), with their rates,
    /// availability and calendars. One of the same name becomes the pool's unless `plan_wins`,
    /// keeping its Unique ID, assignments and custom fields. A base calendar of a name this plan
    /// has is this plan's. Refused where a resource's type or the currency differs; the project
    /// may then be part changed (a command puts it back).
    pub fn take_resources(&mut self, pool: &Project, plan_wins: bool) -> Result<(), ModelError> {
        if pool.resources.is_empty() {
            return Err(ModelError::Invalid("the pool has no resources".into()));
        }
        let mut own: BTreeMap<String, usize> = self.resources.iter().enumerate().map(|(i, r)| (r.name.to_lowercase(), i)).collect();
        let money = (&self.currency.code, self.currency.digits) != (&pool.currency.code, pool.currency.digits);
        let mut calendars: BTreeMap<CalendarId, CalendarId> = BTreeMap::new();
        // Those of a plan inserted there are that plan's to share.
        for theirs in pool.resources.iter().filter(|r| r.details.from.is_none()) {
            let key = theirs.name.to_lowercase();
            if let Some(r) = own.get(&key).and_then(|at| self.resources.get(*at)) {
                if r.kind != theirs.kind {
                    let (a, b) = (theirs.kind.name().to_lowercase(), r.kind.name().to_lowercase());
                    return Err(ModelError::Invalid(format!(
                        "{} is a {a} resource in one of the plans and a {b} one in the other: rename one of them first",
                        r.name
                    )));
                }
                if plan_wins || r.details.from.is_some() {
                    continue;
                }
            }
            let at = match own.get(&key) {
                Some(at) => *at,
                None => {
                    self.add_resource(Some(&theirs.name), theirs.kind, None)?;
                    let at = self.resources.len().saturating_sub(1);
                    own.insert(key, at);
                    at
                }
            };
            if money && has_rates(theirs) {
                let (a, b) = (&pool.currency.code, &self.currency.code);
                return Err(ModelError::Invalid(format!("one plan's rates are in {a} and the other's in {b}: give both the same currency first")));
            }
            let base = match theirs.kind {
                ResourceType::Work => Some(self.calendar_from(pool, theirs.base.unwrap_or(pool.calendar_id), &mut calendars)?),
                _ => None,
            };
            let base = base.filter(|b| *b != self.calendar_id);
            let Some(r) = self.resources.get_mut(at) else { continue };
            let mut new = theirs.clone();
            (new.id, new.base) = (r.id, base);
            new.details.custom = std::mem::take(&mut r.details.custom);
            // What each project budgets for it is its own.
            new.details.budget_amount = if theirs.details.budget { r.details.budget_amount } else { 0 };
            new.details.budget_days = if theirs.details.budget { std::mem::take(&mut r.details.budget_days) } else { BTreeMap::new() };
            new.details.budget_baselines = if theirs.details.budget { std::mem::take(&mut r.details.budget_baselines) } else { BTreeMap::new() };
            *r = new;
        }
        self.check_resource_weeks()
    }

    /// Keeps the work `other` gives resources of the same names as this plan's, as `name`, in
    /// place of what was kept as that before. Overtime isn't counted, as in this plan.
    pub fn count_plan(&mut self, name: &str, other: &Project, s: &crate::Schedule, usage: &Usage) -> Result<(), ModelError> {
        let new = self.work_of(name, other, s, usage)?;
        let is_pool = self.pool.as_ref().is_some_and(|l| l.file == new.name);
        if is_pool || self.other_plans.iter().any(|o| o.kept != Kept::Counted && same_work(o, &new)) {
            return Err(ModelError::Invalid(format!("the work of {} is counted already, through the resource pool", new.name)));
        }
        if new.work.is_empty() {
            return Err(ModelError::Invalid(format!("{} gives none of this plan's resources any work", new.name)));
        }
        let at = self.other_plans.iter().position(|o| o.kept == Kept::Counted && o.name == new.name);
        self.keep_plan(at, new)
    }

    /// The work `other` gives resources of the same names as this plan's.
    fn work_of(&self, name: &str, other: &Project, s: &crate::Schedule, usage: &Usage) -> Result<OtherPlan, ModelError> {
        let own = self.work_by_name();
        let (mut work, mut shared) = (BTreeMap::new(), BTreeMap::new());
        for u in &usage.resources {
            let Some(id) = other.resource(u.id).ok().and_then(|r| own.get(&r.name.to_lowercase())) else { continue };
            let mut days = u.days.clone();
            for ((d, _), extra) in &u.overtime {
                days.entry(*d).and_modify(|w| *w = w.saturating_sub(*extra));
            }
            let days: Vec<(Date, i64)> = days.into_iter().filter(|(_, w)| *w > 0).map(|(d, w)| (d, w.min(MAX_MINUTES))).collect();
            if !days.is_empty() {
                work.insert(*id, days);
                shared.insert(u.id, *id);
            }
        }
        let times = crate::level::busy_times(other, s, &shared);
        Ok(OtherPlan { name: check_file(name)?, id: other.plan_id, kept: Kept::Counted, work, times })
    }

    /// This plan's people, by name in small letters.
    fn work_by_name(&self) -> BTreeMap<String, ResourceId> {
        self.resources.iter().filter(|r| r.kind == ResourceType::Work).map(|r| (r.name.to_lowercase(), r.id)).collect()
    }

    /// Keeps `new`, in place of the one `at`. When the times are too much to keep, the days are kept without them.
    fn keep_plan(&mut self, at: Option<usize>, mut new: OtherPlan) -> Result<(), ModelError> {
        let others = self.other_plans.iter().enumerate().filter(|(i, _)| Some(*i) != at).flat_map(|(_, o)| o.times.values());
        if others.chain(new.times.values()).map(Vec::len).fold(0usize, usize::saturating_add) > MAX_OTHER_DAYS {
            new.times.clear();
        }
        match at.and_then(|at| self.other_plans.get_mut(at)) {
            Some(o) => *o = new,
            None => self.other_plans.push(new),
        }
        self.check_other_plans()
    }

    /// Whether plans share this one as their pool.
    pub fn is_pool(&self) -> bool {
        self.other_plans.iter().any(|o| o.kept == Kept::Shared)
    }

    /// The name this plan's work is under in `pool`.
    pub fn known_as(&self, pool: &Project) -> Option<String> {
        let own = |o: &&OtherPlan| o.kept == Kept::Shared && o.id == self.plan_id;
        self.plan_id.and_then(|_| pool.other_plans.iter().find(own)).map(|o| o.name.clone())
    }

    /// Refuses a pool this plan can't share, whatever is wanted of it.
    fn check_pool(&self, pool: &Project) -> Result<(), ModelError> {
        let bad = |why: &str| Err(ModelError::Invalid(why.into()));
        if pool == self || (self.plan_id.is_some() && pool.plan_id == self.plan_id) {
            return bad("that is this plan, or a copy of it: choose another for the pool");
        }
        if pool.pool.is_some() {
            return bad("that plan shares another plan's resources, so it can't be a pool: share that one instead");
        }
        if self.is_pool() {
            return bad("other plans share this one as their pool, so it can't share another");
        }
        Ok(())
    }

    /// Shares `pool`, the plan in the file `file`, as the plan of this ID, and brings it up to date from it.
    pub fn share_pool(&mut self, link: PoolLink, id: u64, pool: &Project, s: &crate::Schedule, usage: &Usage) -> Result<PoolRefresh, ModelError> {
        let file = link.file.clone();
        self.check_pool(pool)?;
        self.plan_id.get_or_insert(id);
        self.pool = Some(link);
        self.refresh_pool(&file, pool, s, usage)
    }

    /// Takes the resources of the pool this plan shares, now in the file `file`, and the work of
    /// every other plan that shares it, with the pool's own. Deletes nothing.
    pub fn refresh_pool(&mut self, file: &str, pool: &Project, s: &crate::Schedule, usage: &Usage) -> Result<PoolRefresh, ModelError> {
        self.check_pool(pool)?;
        let file = check_file(file)?;
        let link = self.pool.as_mut().ok_or_else(not_sharing)?;
        link.file.clone_from(&file);
        let plan_wins = link.plan_wins;
        // One just made has none yet.
        if !pool.resources.is_empty() {
            self.take_resources(pool, plan_wins)?;
        }
        let mut new = vec![OtherPlan { id: None, kept: Kept::FromPool, ..self.work_of(&file, pool, s, &own_usage(pool, usage))? }];
        new.extend(self.shared_in(pool, |id| id != self.plan_id));
        self.other_plans.retain(|o| o.kept != Kept::FromPool);
        self.keep_from_pool(new)?;
        let plans = self.other_plans.iter().filter(|o| o.kept == Kept::FromPool).map(|o| o.name.clone()).collect();
        let there: std::collections::BTreeSet<String> = pool.resources.iter().map(|r| r.name.to_lowercase()).collect();
        let lacks = |r: &&Resource| r.details.from.is_none() && !there.contains(&r.name.to_lowercase());
        let missing = self.resources.iter().filter(lacks).map(|r| r.name.clone()).collect();
        Ok(PoolRefresh { missing, plans, known_as: self.known_as(pool) })
    }

    /// The work `pool` keeps of the plans of these IDs, for this plan's people.
    fn shared_in(&self, pool: &Project, wanted: impl Fn(Option<u64>) -> bool) -> Vec<OtherPlan> {
        let own = self.work_by_name();
        let here: BTreeMap<ResourceId, ResourceId> =
            pool.work_by_name().into_iter().filter_map(|(name, there)| Some((there, *own.get(&name)?))).collect();
        let shared = pool.other_plans.iter().filter(|o| o.kept == Kept::Shared && wanted(o.id));
        let as_here = shared.map(|o| OtherPlan {
            name: o.name.clone(),
            id: o.id,
            kept: Kept::FromPool,
            work: o.work.iter().filter_map(|(r, days)| Some((*here.get(r)?, days.clone()))).collect(),
            times: o.times.iter().filter_map(|(r, times)| Some((*here.get(r)?, times.clone()))).collect(),
        });
        as_here.collect()
    }

    /// Keeps these from the pool, none twice where it was counted from its file before, or is a plan
    /// inserted here, whose people have that work already.
    fn keep_from_pool(&mut self, mut new: Vec<OtherPlan>) -> Result<(), ModelError> {
        for o in &mut new {
            let has = |id: &ResourceId| {
                self.resource(*id).is_ok_and(|r| r.details.from.as_ref().is_some_and(|f| crate::external::same_plan(&f.plan, &o.name)))
            };
            o.work.retain(|id, _| !has(id));
            o.times.retain(|id, _| !has(id));
        }
        new.retain(|o| !o.work.is_empty());
        self.other_plans.retain(|o| !new.iter().any(|n| same_work(o, n)));
        new.into_iter().try_for_each(|o| self.keep_plan(None, o))
    }

    /// This plan was a copy of the one of ID `id` and now has its own: that one's work in `pool`
    /// is another plan's from here on.
    pub fn count_original(&mut self, pool: &Project, id: u64) -> Result<(), ModelError> {
        self.keep_from_pool(self.shared_in(pool, |i| i == Some(id)))
    }

    /// This plan is the pool: takes from `plan`, in the file `name`, the resources this one lacks, those
    /// both have where that plan wins, and its work, under `id`.
    pub fn update_from(&mut self, plan: &Project, name: &str, id: u64, s: &crate::Schedule, usage: &Usage) -> Result<PoolUpdate, ModelError> {
        let link = plan.pool.as_ref().ok_or_else(not_sharing)?;
        plan.check_pool(self)?;
        let known_as = plan.known_as(self);
        let before = self.resources.clone();
        if plan.resources.iter().any(|r| r.details.from.is_none()) {
            self.take_resources(plan, !link.plan_wins)?;
        }
        let new = OtherPlan { id: Some(id), kept: Kept::Shared, ..self.work_of(name, plan, s, &own_usage(plan, usage))? };
        let sum = |o: &OtherPlan| o.work.values().flatten().fold(0i64, |a, (_, w)| a.saturating_add(*w));
        let is_it = |o: &OtherPlan| if o.kept == Kept::Counted { same_work(o, &new) } else { o.id == new.id };
        let was = self.other_plans.iter().filter(|o| is_it(o)).map(sum).fold(0, i64::saturating_add);
        // Counted by hand from its file before it shared: this is in place of that.
        self.other_plans.retain(|o| o.kept != Kept::Counted || !is_it(o));
        let at = self.other_plans.iter().position(is_it);
        let (work, people) = ((was, sum(&new)), new.work.len());
        match at {
            Some(at) if new.work.is_empty() => _ = self.other_plans.remove(at),
            None if new.work.is_empty() => {}
            at => self.keep_plan(at, new)?,
        }
        let names = |of: &mut dyn Iterator<Item = &Resource>| of.map(|r| r.name.clone()).collect::<Vec<_>>();
        let added = names(&mut self.resources.iter().skip(before.len()));
        let changed = names(&mut self.resources.iter().zip(&before).filter(|(now, was)| now != was).map(|(now, _)| now));
        Ok(PoolUpdate { added, changed, work, people, known_as })
    }

    /// This plan is the pool: takes the work of the plan of this ID out of it.
    pub fn leave_pool(&mut self, id: u64) {
        self.other_plans.retain(|o| !(o.kept == Kept::Shared && o.id == Some(id)));
    }

    /// Stops sharing the pool: the resources stay, the work that came from it goes. The plan keeps its
    /// ID, for when it shares again.
    pub fn stop_sharing(&mut self) -> Result<(), ModelError> {
        self.pool.take().ok_or_else(not_sharing)?;
        self.other_plans.retain(|o| o.kept != Kept::FromPool);
        Ok(())
    }

    /// Stops counting the work of the plan kept as `name`.
    pub fn forget_plan(&mut self, name: &str) -> Result<(), ModelError> {
        let before = self.other_plans.len();
        self.other_plans.retain(|o| o.kept != Kept::Counted || o.name != name);
        if self.other_plans.len() == before { Err(ModelError::Invalid(format!("no plan called {name} is counted"))) } else { Ok(()) }
    }

    /// The work every other plan together gives a resource, by day.
    pub fn work_elsewhere(&self, id: ResourceId) -> BTreeMap<Date, i64> {
        let mut out = BTreeMap::new();
        for (d, w) in self.other_plans.iter().filter_map(|o| o.work.get(&id)).flatten() {
            let e = out.entry(*d).or_insert(0i64);
            *e = e.saturating_add(*w);
        }
        out
    }

    /// Refuses other plans' work no command could have kept: for a loaded file.
    pub fn check_other_plans(&self) -> Result<(), ModelError> {
        let bad = |why: String| Err(ModelError::Invalid(why));
        if self.other_plans.len() > MAX_OTHER_PLANS {
            return bad(format!("at most {MAX_OTHER_PLANS} other plans' work is counted"));
        }
        if self.other_plans.iter().flat_map(|o| o.work.values()).map(Vec::len).fold(0usize, usize::saturating_add) > MAX_OTHER_DAYS {
            return bad(format!("the other plans' work covers more than {MAX_OTHER_DAYS} days"));
        }
        if self.other_plans.iter().flat_map(|o| o.times.values()).map(Vec::len).fold(0usize, usize::saturating_add) > MAX_OTHER_DAYS {
            return bad(format!("the other plans' work has more than {MAX_OTHER_DAYS} stretches"));
        }
        if let Some(link) = &self.pool
            && (check_file(&link.file)? != link.file || crate::file_name(&link.file) != link.file || self.plan_id.is_none())
        {
            return bad("the resource pool is named wrongly, or the plan has no ID to share it under".into());
        }
        // Those counted go by name, those that share a pool by ID; a plan is a pool or shares one, not both.
        let mut seen = std::collections::BTreeSet::new();
        for o in &self.other_plans {
            let key = if o.kept == Kept::Counted { (true, Some(&o.name), None) } else { (false, None, o.id) };
            if check_file(&o.name)? != o.name || !seen.insert(key) {
                return bad(format!("the other plan {} is named wrongly or twice", o.name));
            }
            let misplaced = match o.kept {
                Kept::Counted => false,
                Kept::Shared => o.id.is_none() || self.pool.is_some(),
                Kept::FromPool => self.pool.is_none() || (o.id.is_some() && o.id == self.plan_id),
            };
            if misplaced {
                return bad(format!("the work of {} isn't of a plan that shares this one's resources", o.name));
            }
            for days in o.work.values() {
                let ordered = days.iter().zip(days.iter().skip(1)).all(|(a, b)| a.0 < b.0);
                if !ordered || days.iter().any(|(_, w)| !(1..=MAX_MINUTES).contains(w)) {
                    return bad(format!("the work of {} is out of order or out of range", o.name));
                }
            }
            for (r, times) in &o.times {
                let ordered = times.iter().zip(times.iter().skip(1)).all(|(a, b)| a.to <= b.from);
                let sound = |b: &Busy| b.from < b.to && b.units > 0 && b.from.minute <= 1_440 && b.to.minute <= 1_440;
                if !ordered || !times.iter().all(sound) || !o.work.contains_key(r) {
                    return bad(format!("the times of {}'s work are out of order or out of range", o.name));
                }
            }
        }
        Ok(())
    }

    /// This plan's calendar of the same name as `pool`'s `id`, copied in when it has none.
    fn calendar_from(&mut self, pool: &Project, id: CalendarId, done: &mut BTreeMap<CalendarId, CalendarId>) -> Result<CalendarId, ModelError> {
        if let Some(own) = done.get(&id) {
            return Ok(*own);
        }
        let name = pool.calendar_names().find(|(c, _)| *c == id).map_or("", |(_, n)| n);
        let lower = name.to_lowercase();
        let same = self.calendar_names().find(|(_, n)| n.to_lowercase() == lower).map(|(c, _)| c);
        let own = match same {
            Some(own) => own,
            None => {
                if self.calendars.len() >= MAX_CALENDARS {
                    return Err(ModelError::Invalid(format!("a project holds at most {MAX_CALENDARS} calendars")));
                }
                let max = self.calendar_names().map(|(c, _)| c.0).max().unwrap_or(0);
                let own = CalendarId(max.checked_add(1).ok_or_else(|| ModelError::Invalid("no calendar IDs are left".into()))?);
                self.calendars.push(BaseCalendar { id: own, name: name.to_owned(), calendar: pool.base_calendar(id)?.clone(), from: None });
                own
            }
        };
        done.insert(id, own);
        Ok(own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, NewCalendar};

    fn plan() -> Project {
        Project::new("t", Date::from_ymd(2026, 1, 5).unwrap())
    }

    #[test]
    fn work_in_another_plan_counts_towards_overallocation_and_levelling() {
        // Each gives Ann all of her first days: 2 here, 3 there.
        let of = |name: &str, minutes: i64| {
            let mut p = plan();
            let task = p.add_task("A", minutes).unwrap();
            let id = p.add_resource(Some(name), ResourceType::Work, None).unwrap();
            p.assign(task, id, None).unwrap();
            (p, id)
        };
        let ((mut p, ann), (other, _)) = (of("Ann", 960), of("ann", 1_440));
        let when = crate::schedule(&other).unwrap();
        let theirs = other.usage(&when).unwrap();
        let over = |p: &Project| p.usage(&crate::schedule(p).unwrap()).unwrap().resource(ann).unwrap().over.len();
        assert_eq!(over(&p), 0);
        let before = p.clone();
        p.count_plan("other.projectcraft", &other, &when, &theirs).unwrap();
        let once = p.clone();
        p.count_plan("other.projectcraft", &other, &when, &theirs).unwrap();
        assert_eq!(p, once, "counted again, not twice");
        assert_eq!(over(&p), 2);
        let s = crate::schedule(&p).unwrap();
        let usage = p.usage(&s).unwrap();
        let u = usage.resource(ann).unwrap();
        assert_eq!((u.work(), u.peak(), u.elsewhere.len()), (960, 20_000, 3));
        assert_eq!(s.finish, crate::schedule(&before).unwrap().finish, "counting moves nothing");

        // Levelling goes after it: Monday to Wednesday there, Thursday here.
        let report = p.level().unwrap();
        assert_eq!((report.delayed.len(), report.still_over.len(), over(&p)), (1, 0, 0));
        assert_eq!(crate::schedule(&p).unwrap().tasks[&p.tasks[0].id].start.to_string(), "2026-01-08");
        // By the week it goes to the next one.
        let options = crate::LevelOptions { basis: crate::LevelBasis::Week, ..Default::default() };
        assert!(p.level_with(&options).unwrap().still_over.is_empty());

        // A task that is too much by itself isn't pushed past the other plan's work for ever.
        let mut big = once.clone();
        big.assignments[0].units = crate::Units::Work(20_000);
        big.assignments[0].work = 1_920;
        assert!(big.level().unwrap().delayed.is_empty());

        p.forget_plan("other.projectcraft").unwrap();
        assert!(p.forget_plan("other.projectcraft").is_err() && p.other_plans.is_empty());
        assert!(before.clone().count_plan("x", &plan(), &when, &Usage::default()).is_err(), "nothing shared");
        let mut bad = once;
        let mut late = bad.clone();
        late.other_plans[0].times.get_mut(&ann).unwrap()[0].to.minute = 1_441;
        assert!(late.check_other_plans().is_err());
        let day = bad.other_plans[0].work[&ann][0];
        bad.other_plans[0].work.get_mut(&ann).unwrap().push(day);
        assert!(bad.check_other_plans().is_err());
    }

    #[test]
    fn a_plan_takes_a_pool_s_resources_by_name() {
        let mut pool = plan();
        pool.add_resource(Some("Crane"), ResourceType::Work, None).unwrap();
        let ann = pool.add_resource(Some("ANN"), ResourceType::Work, None).unwrap();
        let nights = pool.add_calendar("Nights", NewCalendar::NightShift).unwrap();
        pool.set_resource_base(ann, nights).unwrap();
        pool.resource_mut(ann).unwrap().standard_rate = 5_000;

        let mut p = plan();
        p.add_calendar("Spare", NewCalendar::AllHours).unwrap();
        let task = p.add_task("A", 960).unwrap();
        let own = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(task, own, None).unwrap();
        let before = p.clone();

        p.take_resources(&pool, false).unwrap();
        let r = p.resource(own).unwrap();
        assert_eq!((r.name.as_str(), r.standard_rate, p.assignments.len(), p.resources.len()), ("ANN", 5_000, 1, 2));
        let base = r.base.unwrap();
        assert_eq!(p.calendar_names().find(|(c, _)| *c == base).unwrap().1, "Nights");
        assert_eq!(p.base_calendar(base).unwrap(), pool.base_calendar(nights).unwrap());
        assert_eq!(p.resources[1].base, None, "the pool's Standard is this plan's");
        assert!(p.check_resources().is_ok() && p.check_calendars().is_ok());
        // Again changes nothing.
        let once = p.clone();
        p.take_resources(&pool, false).unwrap();
        assert_eq!(p, once);

        // The plan's own stays when it wins, and only what it lacks comes in.
        let mut p = before.clone();
        p.take_resources(&pool, true).unwrap();
        assert_eq!((p.resource(own).unwrap(), p.resources.len(), p.calendars.len()), (before.resource(own).unwrap(), 2, 1));

        // Another currency, another type or an empty pool is refused.
        let mut p = before.clone();
        p.currency.code = "EUR".into();
        assert!(p.take_resources(&pool, false).unwrap_err().to_string().contains("currency"));
        let mut other = plan();
        other.add_resource(Some("ann"), ResourceType::Material, None).unwrap();
        assert!(before.clone().take_resources(&other, false).unwrap_err().to_string().contains("material"));
        assert!(before.clone().take_resources(&plan(), false).is_err());
    }

    /// What one's plan gives Ann, by the day, is told to every plan through the pool, once.
    #[test]
    fn plans_see_each_other_s_work_through_the_pool() {
        type Seen = (crate::Schedule, Usage);
        let seen = |p: &Project| -> Seen {
            let s = crate::schedule(p).unwrap();
            let u = p.usage(&s).unwrap();
            (s, u)
        };
        let plan_of = |minutes: i64| {
            let mut p = plan();
            let task = p.add_task("A", minutes).unwrap();
            let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
            p.assign(task, ann, None).unwrap();
            p
        };
        let there = |p: &Project| {
            let ann = p.resources.iter().find(|r| r.name.eq_ignore_ascii_case("ann")).unwrap().id;
            p.work_elsewhere(ann).values().sum::<i64>()
        };
        let mut pool = plan();
        pool.name = "People".into();
        let crane = pool.add_resource(Some("Crane"), ResourceType::Work, None).unwrap();
        let ann = pool.add_resource(Some("ANN"), ResourceType::Work, None).unwrap();
        pool.resource_mut(ann).unwrap().standard_rate = 5_000;
        let mut plans = [plan_of(480), plan_of(960), plan_of(1_440)];
        let link = |wins| PoolLink { file: "People.projectcraft".into(), plan_wins: wins };
        for (i, p) in (1u64..).zip(&mut plans) {
            let (s, u) = seen(&pool);
            let found = p.share_pool(link(i == 3), i, &pool, &s, &u).unwrap();
            assert!(found.missing.is_empty() && p.check_other_plans().is_ok());
            let (s, u) = seen(p);
            let done = pool.update_from(p, &format!("{i}.projectcraft"), i, &s, &u).unwrap();
            assert_eq!((done.work, done.people, done.known_as), ((0, 480 * i as i64), 1, None));
            assert!(pool.check_other_plans().is_ok() && pool.is_pool());
        }
        // The third wins: its own rate is the pool's now.
        assert_eq!((plans[0].resources[0].standard_rate, plans[2].resources[0].standard_rate), (5_000, 0));
        assert_eq!(pool.resource(ann).unwrap().standard_rate, 0);
        // Refreshed, however often: the others' work and not its own.
        let (s, u) = seen(&pool);
        for (p, others) in plans.iter_mut().zip([2_400, 1_920, 1_440]) {
            for _ in 0..2 {
                p.refresh_pool("People.projectcraft", &pool, &s, &u).unwrap();
                assert_eq!(there(p), others);
            }
        }
        // Updated again, renamed: in place of what was there.
        let (s1, u1) = seen(&plans[0]);
        let done = pool.update_from(&plans[0], "New.projectcraft", 1, &s1, &u1).unwrap();
        assert_eq!((done.work, done.known_as.as_deref()), ((480, 480), Some("1.projectcraft")));
        assert_eq!(there(&pool), 2_880);

        // Counted by hand before it was shared: not twice.
        let mut p = plan_of(480);
        let (s2, u2) = seen(&plans[1]);
        p.count_plan("2.projectcraft", &plans[1], &s2, &u2).unwrap();
        let (s, u) = seen(&pool);
        p.share_pool(link(false), 9, &pool, &s, &u).unwrap();
        assert_eq!(there(&p), 2_880);
        assert!(p.count_plan("2.projectcraft", &plans[1], &s2, &u2).unwrap_err().to_string().contains("through the resource pool"));

        // The pool's own work counts, and what it lacks is said.
        let task = pool.add_task("Upkeep", 480).unwrap();
        pool.assign(task, ann, None).unwrap();
        p.add_resource(Some("Bo"), ResourceType::Work, None).unwrap();
        let (s, u) = seen(&pool);
        let found = p.refresh_pool("Renamed.projectcraft", &pool, &s, &u).unwrap();
        assert_eq!((there(&p), found.missing, p.pool.clone().unwrap().file.as_str()), (3_360, vec!["Bo".to_owned()], "Renamed.projectcraft"));

        // Chains and circles are refused, and a plan can't share itself.
        let (s1, u1) = seen(&plans[0]);
        assert!(p.refresh_pool("1.projectcraft", &plans[0], &s1, &u1).is_err());
        assert!(pool.clone().share_pool(link(false), 5, &plan(), &s1, &u1).is_err());
        let mut own = p.clone();
        assert!(own.share_pool(link(false), 9, &p, &s1, &u1).is_err());

        // Out of the pool, and no longer sharing: the resources stay, the others' work goes.
        pool.leave_pool(1);
        assert_eq!(pool.other_plans.len(), 2);
        let kept = p.resources.clone();
        p.stop_sharing().unwrap();
        assert!(p.other_plans.is_empty() && p.resources == kept && p.plan_id == Some(9) && p.stop_sharing().is_err());
        assert!(pool.resource(crane).is_ok());

        // Files that say what no command could have.
        let mut bad = plans[0].clone();
        bad.pool = None;
        assert!(bad.check_other_plans().is_err(), "from a pool it doesn't share");
        let mut bad = plans[0].clone();
        bad.plan_id = None;
        assert!(bad.check_other_plans().is_err());
        for file in ["", "../People.projectcraft", "C:\\People.projectcraft"] {
            let mut bad = plans[0].clone();
            bad.pool.as_mut().unwrap().file = file.into();
            assert!(bad.check_other_plans().is_err(), "{file}");
        }
        let mut bad = pool.clone();
        bad.other_plans[1].id = bad.other_plans[0].id;
        assert!(bad.check_other_plans().is_err());
    }

    /// The pool's work, and that of a plan it counted by hand or has inserted in it, is there once.
    #[test]
    fn work_that_reaches_the_pool_two_ways_counts_once() {
        let seen = |p: &Project| {
            let s = crate::schedule(p).unwrap();
            let u = p.usage(&s).unwrap();
            (s, u)
        };
        let plan_of = |minutes: i64| {
            let mut p = plan();
            let task = p.add_task("A", minutes).unwrap();
            let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
            p.assign(task, ann, None).unwrap();
            p
        };
        let there = |p: &Project| p.work_elsewhere(p.resources[0].id).values().sum::<i64>();
        let link = || PoolLink { file: "People.projectcraft".into(), plan_wins: false };

        // The pool's own work, counted by hand too: refused, whether or not it has any or an ID.
        let (mut pool, mut p) = (plan_of(480), plan_of(960));
        let (s, u) = seen(&pool);
        p.share_pool(link(), 1, &pool, &s, &u).unwrap();
        assert_eq!(there(&p), 480);
        for id in [None, Some(7)] {
            pool.plan_id = id;
            assert!(p.clone().count_plan("People.projectcraft", &pool, &s, &u).unwrap_err().to_string().contains("through the resource pool"));
            let mut idle = p.clone();
            idle.other_plans.clear();
            assert!(idle.count_plan("People.projectcraft", &pool, &s, &u).is_err());
        }

        // Counted by the pool before the plan shared it, with an ID then or without.
        let (sp, up) = seen(&p);
        for (id, name) in [(None, "A.projectcraft"), (Some(1), "Old.projectcraft")] {
            let mut pool = plan_of(480);
            let was = Project { plan_id: id, pool: None, other_plans: Vec::new(), ..p.clone() };
            pool.count_plan(name, &was, &sp, &up).unwrap();
            let done = pool.update_from(&p, "A.projectcraft", 1, &sp, &up).unwrap();
            assert_eq!((done.work, pool.other_plans.len(), there(&pool)), ((960, 960), 1, 960));
            assert!(pool.count_plan(name, &was, &sp, &up).is_err());
        }

        // Inserted in the pool: its people's work is its own to share, not the pool's.
        let mut holds = plan_of(480);
        holds.resources[0].details.from = Some(crate::ResourceFrom { plan: "A.projectcraft".into(), id: ResourceId(1) });
        let (s, u) = seen(&holds);
        p.refresh_pool("People.projectcraft", &holds, &s, &u).unwrap();
        assert_eq!(there(&p), 0);

        // Inserted here: its person has its work already, but not that of the others.
        let mut pool = plan_of(480);
        pool.update_from(&p, "A.projectcraft", 1, &sp, &up).unwrap();
        let mut master = plan_of(960);
        master.resources[0].details.from = Some(crate::ResourceFrom { plan: "plans/A.projectcraft".into(), id: ResourceId(1) });
        let (s, u) = seen(&pool);
        let found = master.share_pool(link(), 2, &pool, &s, &u).unwrap();
        assert_eq!((there(&master), found.plans), (480, vec!["People.projectcraft".to_owned()]));
    }

    #[test]
    fn a_pool_leaves_a_plan_s_budget_alone_and_a_type_that_differs_is_refused_either_way() {
        let budget = |amount| {
            let mut p = plan();
            let id = p.add_resource(Some("Labour"), ResourceType::Work, None).unwrap();
            let d = &mut p.resource_mut(id).unwrap().details;
            (d.budget, d.budget_amount) = (true, amount);
            p
        };
        let (mut p, pool) = (budget(600), budget(6_000));
        p.take_resources(&pool, false).unwrap();
        assert_eq!(p.resources[0].details.budget_amount, 600);
        let mut empty = plan();
        empty.take_resources(&pool, false).unwrap();
        assert_eq!((empty.resources[0].details.budget, empty.resources[0].details.budget_amount), (true, 0));
        let mut other = plan();
        other.add_resource(Some("labour"), ResourceType::Material, None).unwrap();
        assert!(p.take_resources(&other, true).is_err());
    }
}
