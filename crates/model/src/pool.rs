//! A resource pool: another plan whose resources this one takes (`project.takeResources`).

use std::collections::BTreeMap;

use crate::base_calendar::BaseCalendar;
use crate::{CalendarId, MAX_CALENDARS, ModelError, Project, Resource, ResourceType};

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
                self.calendars.push(BaseCalendar { id: own, name: name.to_owned(), calendar: pool.base_calendar(id)?.clone() });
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
