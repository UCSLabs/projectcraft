//! When a work resource is available, and how much of it: periods with their units, as Microsoft
//! Project's Resource Availability. Outside every period it isn't available. A resource without
//! periods has its Max Units all the time; one with them has the project start's
//! ([`Project::max_units`]), and its own `max_units` isn't used.

use serde::{Deserialize, Serialize};

use crate::resource::check_units;
use crate::{Date, ModelError, Project, Resource, ResourceId, ResourceType};

/// The most periods one resource holds.
pub const MAX_AVAILABILITY: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Available {
    /// Its first and last days; none for no beginning or no end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Date>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Date>,
    /// As Max Units: 10,000 is 100%.
    pub units: u32,
}

impl Resource {
    /// The most of it there is on a day.
    pub fn units_on(&self, day: Date) -> u32 {
        if self.availability.is_empty() {
            return self.max_units;
        }
        // The last period to begin by then.
        let at = self.availability.partition_point(|a| a.from.is_none_or(|f| f <= day));
        let last = at.checked_sub(1).and_then(|i| self.availability.get(i));
        last.filter(|a| a.to.is_none_or(|t| day <= t)).map_or(0, |a| a.units)
    }

    pub(crate) fn check_availability(&self) -> Result<(), ModelError> {
        let bad = |why: &str| Err(ModelError::Invalid(format!("{}: {why}", self.name)));
        if self.availability.len() > MAX_AVAILABILITY {
            return bad("a resource holds at most 100 availability periods");
        }
        for a in &self.availability {
            check_units(a.units)?;
            if a.from.zip(a.to).is_some_and(|(f, t)| t < f) {
                return bad("an availability period ends before it begins");
            }
        }
        // Each begins after the one before ends.
        if self.availability.windows(2).any(|w| !matches!(w, [Available { to: Some(t), .. }, Available { from: Some(f), .. }] if t < f)) {
            return bad("availability periods overlap");
        }
        Ok(())
    }
}

impl Project {
    /// A resource's Max Units: those of the project's start.
    pub fn max_units(&self, r: &Resource) -> u32 {
        r.units_on(self.start)
    }

    /// The units a new assignment of a resource gets ([`crate::default_units`]).
    pub fn default_units_of(&self, r: &Resource) -> crate::Units {
        crate::default_units(r.kind, self.usual_units(r))
    }

    /// Its Max Units, or for one not there at the project's start those of its first period.
    fn usual_units(&self, r: &Resource) -> u32 {
        let first = r.availability.iter().map(|a| a.units).find(|u| *u > 0);
        Some(self.max_units(r)).filter(|u| *u > 0).or(first).unwrap_or(0)
    }

    /// Replaces when a work resource is available, in any order; none for its Max Units always.
    pub fn set_availability(&mut self, id: ResourceId, periods: &[Available]) -> Result<(), ModelError> {
        let mut r = self.resource(id)?.clone();
        if r.kind != ResourceType::Work && !periods.is_empty() {
            return Err(ModelError::Invalid("only a work resource has availability".into()));
        }
        let had = self.usual_units(&r);
        r.availability = periods.to_vec();
        r.availability.sort_by_key(|a| a.from);
        r.check_availability()?;
        // Without periods again, it keeps the Max Units it was showing.
        r.max_units = if r.availability.is_empty() { had } else { crate::FULL_TIME };
        *self.resource_mut(id)? = r;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Units, schedule};

    fn d(t: &str) -> Date {
        t.parse().unwrap()
    }

    fn period(from: Option<&str>, to: Option<&str>, percent: u32) -> Available {
        Available { from: from.map(d), to: to.map(d), units: percent * 100 }
    }

    /// Ann is full time to Tuesday 6 January 2026, half time on Wednesday and Thursday, and gone
    /// from then until Monday. A full-time task all week is over from Wednesday.
    #[test]
    fn a_day_has_the_units_of_its_period() {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let t = p.add_task("Fit", 5 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let periods =
            [period(Some("2026-01-12"), None, 100), period(None, Some("2026-01-06"), 100), period(Some("2026-01-07"), Some("2026-01-08"), 50)];
        p.set_availability(ann, &periods).unwrap();
        let r = p.resource(ann).unwrap();
        let units = ["2025-01-01", "2026-01-06", "2026-01-07", "2026-01-08", "2026-01-09", "2026-01-12"].map(|x| r.units_on(d(x)));
        assert_eq!((units, p.max_units(r)), ([10_000, 10_000, 5_000, 5_000, 0, 10_000], 10_000));
        p.assign(t, ann, Some(Units::Work(10_000))).unwrap();
        let u = p.usage(&schedule(&p).unwrap()).unwrap();
        assert_eq!(u.resources[0].over.iter().map(ToString::to_string).collect::<Vec<_>>(), ["2026-01-07", "2026-01-08", "2026-01-09"]);
        // One assignment over by itself isn't levelled, as with Max Units; the report says so.
        assert_eq!(p.level().unwrap().still_over.first(), Some(&(ann, d("2026-01-07"))));
        // The Max Units follow the project's start.
        p.start = d("2026-01-07");
        assert_eq!(p.max_units(p.resource(ann).unwrap()), 5_000);
        p.start = d("2026-01-09");
        assert_eq!(p.max_units(p.resource(ann).unwrap()), 0);
        assert_eq!(p.default_units_of(p.resource(ann).unwrap()), Units::Work(10_000));
        p.set_availability(ann, &[]).unwrap();
        assert_eq!(p.resource(ann).unwrap().units_on(d("2026-01-09")), 10_000);
    }

    #[test]
    fn periods_that_overlap_or_run_backwards_are_refused() {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let steel = p.add_resource(Some("Steel"), ResourceType::Material, None).unwrap();
        for bad in [
            vec![period(Some("2026-02-02"), Some("2026-02-01"), 100)],
            vec![period(None, None, 100), period(Some("2026-02-02"), None, 50)],
            vec![period(None, Some("2026-02-02"), 100), period(Some("2026-02-02"), None, 50)],
            vec![period(None, None, 10_000_000)],
        ] {
            assert!(p.set_availability(ann, &bad).is_err(), "{bad:?}");
        }
        assert!(p.set_availability(steel, &[period(None, None, 100)]).is_err());
        assert!(p.resource(ann).unwrap().availability.is_empty());
    }
}
