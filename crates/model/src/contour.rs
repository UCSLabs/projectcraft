//! Work contours: how a work assignment's work is spread over its time, as Microsoft Project's
//! help describes them ("Work contours"). The assignment's time is cut into ten equal parts, each
//! worked at a share of the assignment's units, which are then its peak. The work stays, so an
//! assignment at 60% of its units on average takes 1 ÷ 0.6 as long.

use serde::{Deserialize, Serialize};

use crate::resource::pick;
use crate::{ModelError, Project, ResourceId, TaskId, Units};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Contour {
    #[default]
    Flat,
    BackLoaded,
    FrontLoaded,
    DoublePeak,
    EarlyPeak,
    LatePeak,
    Bell,
    Turtle,
}

impl Contour {
    /// In the order of Microsoft Project XML's `WorkContour` codes, from 0.
    pub const ALL: [Contour; 8] = [
        Contour::Flat,
        Contour::BackLoaded,
        Contour::FrontLoaded,
        Contour::DoublePeak,
        Contour::EarlyPeak,
        Contour::LatePeak,
        Contour::Bell,
        Contour::Turtle,
    ];
    pub const NAMES: [&'static str; 8] = ["Flat", "Back Loaded", "Front Loaded", "Double Peak", "Early Peak", "Late Peak", "Bell", "Turtle"];

    pub fn name(self) -> &'static str {
        Contour::NAMES.get(usize::from(self.code())).copied().unwrap_or("Flat")
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn from_code(code: i64) -> Option<Contour> {
        usize::try_from(code).ok().and_then(|i| Contour::ALL.get(i)).copied()
    }

    pub fn from_name(text: &str) -> Result<Contour, ModelError> {
        pick(text.trim(), &Contour::ALL, Contour::name, "work contour")
    }

    pub fn is_flat(&self) -> bool {
        *self == Contour::Flat
    }

    /// Each tenth's percentage of the units.
    pub fn shares(self) -> [i64; 10] {
        match self {
            Contour::Flat => [100; 10],
            Contour::BackLoaded => [10, 15, 25, 50, 50, 75, 75, 100, 100, 100],
            Contour::FrontLoaded => [100, 100, 100, 75, 75, 50, 50, 25, 15, 10],
            Contour::DoublePeak => [25, 50, 100, 50, 25, 25, 50, 100, 50, 25],
            Contour::EarlyPeak => [25, 50, 100, 100, 75, 50, 50, 25, 15, 10],
            Contour::LatePeak => [10, 15, 25, 50, 50, 75, 100, 100, 50, 25],
            Contour::Bell => [10, 20, 40, 80, 100, 100, 80, 40, 20, 10],
            Contour::Turtle => [25, 50, 75, 100, 100, 100, 100, 75, 50, 25],
        }
    }

    /// Its average percentage of the units; never 0.
    pub fn average(self) -> i64 {
        self.shares().iter().sum::<i64>() / 10
    }

    /// Of `work` spread over `total` minutes, how much is done after `done` of them. Rounded down.
    pub(crate) fn work_after(self, work: i64, done: i128, total: i128) -> i64 {
        if total <= 0 {
            return 0;
        }
        let work = i128::from(work.max(0));
        let part = if self.is_flat() {
            work * done / total
        } else {
            // In tenths of a minute, so each part is `total` of them.
            let at = done * 10;
            let area: i128 = (0i128..).zip(self.shares()).map(|(i, s)| i128::from(s) * (at - i * total).clamp(0, total)).sum();
            work * area / (total * i128::from(self.average() * 10))
        };
        i64::try_from(part).unwrap_or(i64::MAX)
    }
}

impl Project {
    /// Sets how a work assignment's work is spread. Its work stays: its duration changes with the
    /// shape's average, or a Fixed Duration task's peak units do.
    pub fn set_contour(&mut self, task: TaskId, resource: ResourceId, contour: Contour) -> Result<(), ModelError> {
        let mut crew = self.crew(task)?;
        let i = Project::position_in(&crew, resource)?;
        if !matches!(crew.list.get(i).map(|a| a.units), Some(Units::Work(_))) {
            return Err(ModelError::Invalid("only a work resource's assignment has a work contour".into()));
        }
        crew.set_contour(i, contour)?;
        self.put_crew(crew);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, ResourceType, TaskType, schedule};

    fn plan(days: i64) -> (Project, TaskId, ResourceId) {
        let mut p = Project::new("Fit", "2026-01-05".parse().unwrap());
        let t = p.add_task("Fit", days * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t, ann, Some(Units::Work(10_000))).unwrap();
        (p, t, ann)
    }

    /// Hours each day of 6 days' work at 100%, Back Loaded: 10 days, each a tenth.
    #[test]
    fn back_loaded_work_takes_longer_and_grows() {
        let (mut p, t, ann) = plan(6);
        p.set_contour(t, ann, Contour::BackLoaded).unwrap();
        assert_eq!((p.task(t).unwrap().duration, p.assignments[0].work), (10 * 480, 6 * 480));
        let s = schedule(&p).unwrap();
        assert_eq!(s.finish, "2026-01-16".parse::<Date>().unwrap());
        let u = p.usage(&s).unwrap();
        let minutes: Vec<i64> = u.resources[0].days.values().copied().collect();
        assert_eq!(minutes, [48, 72, 120, 240, 240, 360, 360, 480, 480, 480]);
        assert!(u.resources[0].over.is_empty());
        p.set_contour(t, ann, Contour::Flat).unwrap();
        assert_eq!(p.task(t).unwrap().duration, 6 * 480);
    }

    #[test]
    fn a_fixed_duration_task_keeps_its_length_and_raises_the_peak() {
        let (mut p, t, ann) = plan(10);
        p.set_task_type(t, Some(TaskType::FixedDuration), None).unwrap();
        p.set_contour(t, ann, Contour::Bell).unwrap();
        let a = &p.assignments[0];
        assert_eq!((a.units, a.work, a.duration), (Units::Work(20_000), 4800, 4800));
        // Twice as much as she has at the peak.
        let u = p.usage(&schedule(&p).unwrap()).unwrap();
        assert_eq!(u.resources[0].days.values().max(), Some(&960));
        assert_eq!(u.resources[0].over.len(), 4);
    }

    /// Every shape lasts 1 ÷ its average as long and loses no work, and changing the units or work
    /// afterwards keeps to it.
    #[test]
    fn each_shape_keeps_the_work_and_its_length() {
        for (c, average) in Contour::ALL.into_iter().zip([100, 60, 60, 50, 50, 50, 50, 70]) {
            assert_eq!(c.average(), average, "{}", c.name());
            let (mut p, t, ann) = plan(21);
            p.set_contour(t, ann, c).unwrap();
            assert_eq!(p.task(t).unwrap().duration, 21 * 480 * 100 / average, "{}", c.name());
            let u = p.usage(&schedule(&p).unwrap()).unwrap();
            assert_eq!(u.resources[0].days.values().sum::<i64>(), 21 * 480);
            assert!(u.resources[0].over.is_empty(), "{}", c.name());
            p.set_assignment_units(t, ann, Units::Work(5_000)).unwrap();
            assert_eq!((p.assignments[0].work, p.task(t).unwrap().duration), (21 * 480, 2 * 21 * 480 * 100 / average));
            p.set_duration(t, 480 * 10, Default::default()).unwrap();
            assert_eq!(p.assignments[0].work, 480 * 10 / 2 * average / 100);
            assert_eq!((Contour::from_name(c.name()).unwrap(), Contour::from_code(i64::from(c.code()))), (c, Some(c)));
        }
        assert_eq!(Contour::from_code(8), None);
    }

    /// Effort-driven: Bob joins Ann's 10 days, hers a Bell at half her units on average. He does two
    /// thirds of the 5 days' work in the time she does her third.
    #[test]
    fn effort_driven_work_is_shared_by_what_each_shape_does() {
        let (mut p, t, ann) = plan(5);
        p.set_contour(t, ann, Contour::Bell).unwrap();
        p.set_task_type(t, None, Some(true)).unwrap();
        let bob = p.add_resource(Some("Bob"), ResourceType::Work, None).unwrap();
        p.assign(t, bob, Some(Units::Work(10_000))).unwrap();
        let got: Vec<(i64, i64)> = p.assignments.iter().map(|a| (a.work, a.duration)).collect();
        assert_eq!(got, [(800, 1600), (1600, 1600)]);
    }

    #[test]
    fn only_work_has_a_contour() {
        let (mut p, t, _) = plan(1);
        let steel = p.add_resource(Some("Steel"), ResourceType::Material, None).unwrap();
        assert!(p.set_contour(t, steel, Contour::Bell).is_err());
        p.assign(t, steel, None).unwrap();
        assert!(p.set_contour(t, steel, Contour::Bell).is_err());
    }
}
