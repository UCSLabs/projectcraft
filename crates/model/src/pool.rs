//! A resource pool: another plan whose resources this one takes (`project.takeResources`), and
//! the work other plans give the resources they share, as it was when it was last counted
//! (`project.countPlan`): kept in this plan, so its dates never depend on another file.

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
    /// Regular work by day, in minutes, of this plan's resources; the days in order.
    pub work: BTreeMap<ResourceId, Vec<(Date, i64)>>,
    /// When in those days, for leveling by the minute or the hour: in order, none over another.
    /// Without it (an older file, or too much to keep) a day's work is spread over the day.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub times: BTreeMap<ResourceId, Vec<Busy>>,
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
        for theirs in &pool.resources {
            let key = theirs.name.to_lowercase();
            let at = match own.get(&key) {
                Some(_) if plan_wins => continue,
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
                return Err(ModelError::Invalid(format!("the pool's rates are in {a} and this plan's in {b}: give both the same currency first")));
            }
            let base = match theirs.kind {
                ResourceType::Work => Some(self.calendar_from(pool, theirs.base.unwrap_or(pool.calendar_id), &mut calendars)?),
                _ => None,
            };
            let base = base.filter(|b| *b != self.calendar_id);
            let Some(r) = self.resources.get_mut(at) else { continue };
            if r.kind != theirs.kind {
                let (a, b) = (theirs.kind.name().to_lowercase(), r.kind.name().to_lowercase());
                return Err(ModelError::Invalid(format!("{} is a {a} resource in the pool and a {b} one here: rename one of them first", r.name)));
            }
            let mut new = theirs.clone();
            (new.id, new.base) = (r.id, base);
            new.details.custom = std::mem::take(&mut r.details.custom);
            *r = new;
        }
        self.check_resource_weeks()
    }

    /// Keeps the work `other` gives resources of the same names as this plan's, as `name`, in
    /// place of what was kept as that before. Overtime isn't counted, as in this plan.
    pub fn count_plan(&mut self, name: &str, other: &Project, s: &crate::Schedule, usage: &Usage) -> Result<(), ModelError> {
        let name = crate::check_name(name)?;
        let own: BTreeMap<String, ResourceId> =
            self.resources.iter().filter(|r| r.kind == ResourceType::Work).map(|r| (r.name.to_lowercase(), r.id)).collect();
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
        if work.is_empty() {
            return Err(ModelError::Invalid(format!("{name} gives none of this plan's resources any work")));
        }
        let mut times = crate::level::busy_times(other, s, &shared);
        let kept = self.other_plans.iter().filter(|o| o.name != name).flat_map(|o| o.times.values()).chain(times.values());
        if kept.map(Vec::len).fold(0usize, usize::saturating_add) > MAX_OTHER_DAYS {
            times.clear();
        }
        let new = OtherPlan { name, work, times };
        match self.other_plans.iter_mut().find(|o| o.name == new.name) {
            Some(o) => *o = new,
            None => self.other_plans.push(new),
        }
        self.check_other_plans()
    }

    /// Stops counting the work of the plan kept as `name`.
    pub fn forget_plan(&mut self, name: &str) -> Result<(), ModelError> {
        let before = self.other_plans.len();
        self.other_plans.retain(|o| o.name != name);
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
        let mut names = std::collections::BTreeSet::new();
        for o in &self.other_plans {
            if crate::check_name(&o.name)? != o.name || !names.insert(&o.name) {
                return bad(format!("the other plan {} is named wrongly or twice", o.name));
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
}
