//! An assignment's own delay and notes: a resource that starts after its task does, as Microsoft
//! Project's Assignment Delay and Leveling Delay fields.

use crate::{ModelError, Project, ResourceId, TaskId, Units};

impl Project {
    /// Sets how long a work assignment waits after its task starts, in working minutes: by hand,
    /// and by levelling. The work stays, so the task can finish later.
    pub fn set_assignment_delay(&mut self, task: TaskId, resource: ResourceId, delay: Option<i64>, leveling: Option<i64>) -> Result<(), ModelError> {
        let mut crew = self.crew(task)?;
        let i = Project::position_in(&crew, resource)?;
        let Some(a) = crew.list.get(i) else { return Ok(()) };
        if !matches!(a.units, Units::Work(_)) {
            return Err(ModelError::Invalid("only a work resource's assignment can be delayed".into()));
        }
        let (delay, leveling) = (delay.unwrap_or(a.delay), leveling.unwrap_or(a.leveling_delay));
        crew.set_delay(i, delay, leveling)?;
        self.put_crew(crew);
        Ok(())
    }

    pub fn set_assignment_notes(&mut self, task: TaskId, resource: ResourceId, notes: &str) -> Result<(), ModelError> {
        let notes = crate::clean_notes(notes);
        crate::details::within(&notes, crate::MAX_NOTES, "the note")?;
        let a = self.assignments.iter_mut().find(|a| a.task == task && a.resource == resource);
        a.ok_or_else(|| ModelError::Invalid(format!("resource {resource} is not assigned to task {task}")))?.notes = notes;
        Ok(())
    }

    /// Takes away what levelling added to assignments; the tasks end as early as that lets them.
    pub(crate) fn clear_assignment_leveling(&mut self) {
        let mut tasks = std::collections::BTreeSet::new();
        for a in self.assignments.iter_mut().filter(|a| a.leveling_delay != 0) {
            a.leveling_delay = 0;
            tasks.insert(a.task);
        }
        if !tasks.is_empty() {
            self.settle_assigned(&tasks);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Date, ResourceType, schedule};

    fn d(t: &str) -> Date {
        t.parse().unwrap()
    }

    /// Ann works Monday and Tuesday; Bob, a day later, Tuesday and Wednesday.
    fn plan() -> (Project, TaskId, [ResourceId; 2]) {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let t = p.add_task("Fit", 2 * 480).unwrap();
        let who = ["Ann", "Bob"].map(|n| p.add_resource(Some(n), ResourceType::Work, None).unwrap());
        for r in who {
            p.assign(t, r, None).unwrap();
        }
        p.set_assignment_delay(t, who[1], Some(480), None).unwrap();
        (p, t, who)
    }

    fn days(p: &Project, r: usize) -> Vec<(String, i64)> {
        let u = p.usage(&schedule(p).unwrap()).unwrap();
        u.resources[r].days.iter().map(|(d, w)| (d.to_string(), *w)).collect()
    }

    #[test]
    fn a_delayed_resource_starts_later_and_the_task_ends_later() {
        let (mut p, t, [ann, bob]) = plan();
        assert_eq!(p.task(t).unwrap().duration, 3 * 480);
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish, d("2026-01-07"));
        let want = |a: &str, b: &str| vec![(a.to_owned(), 480), (b.to_owned(), 480)];
        assert_eq!((days(&p, 0), days(&p, 1)), (want("2026-01-05", "2026-01-06"), want("2026-01-06", "2026-01-07")));
        // The same when he has a calendar of his own: Tuesday off.
        p.resource_mut(bob).unwrap().calendar.set_day(d("2026-01-06"), vec![]).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish, d("2026-01-08"));
        assert_eq!(days(&p, 1), want("2026-01-07", "2026-01-08"));
        // A longer task gives each what is left after its delay.
        p.set_duration(t, 5 * 480, Default::default()).unwrap();
        assert_eq!(p.assignments.iter().map(|a| a.work).collect::<Vec<_>>(), [5 * 480, 4 * 480]);
        assert!(p.set_duration(t, 240, Default::default()).is_err());
        assert!(p.set_assignment_delay(t, ann, Some(-1), None).is_err());
        assert!(p.set_assignment_delay(t, ann, Some(i64::MAX), None).is_err());
    }

    /// Finishing by Friday, he starts on Thursday and the task the day before.
    #[test]
    fn slack_counts_the_delay() {
        let (mut p, t, [_, bob]) = plan();
        let last = p.add_task("Hand over", 5 * 480).unwrap();
        for own_calendar in [false, true] {
            if own_calendar {
                p.resource_mut(bob).unwrap().calendar.set_day(d("2026-03-02"), vec![]).unwrap();
            }
            let s = schedule(&p).unwrap();
            assert_eq!((s.tasks[&t].slack, s.tasks[&t].late_start), (2 * 480, d("2026-01-07")), "{own_calendar}");
            assert!(s.tasks[&last].critical);
        }
    }

    #[test]
    fn clearing_levelling_keeps_the_delay_typed() {
        let (mut p, t, [_, bob]) = plan();
        p.set_assignment_delay(t, bob, None, Some(960)).unwrap();
        assert_eq!(p.task(t).unwrap().duration, 5 * 480);
        p.clear_leveling();
        assert_eq!((p.task(t).unwrap().duration, p.assignments[1].delay), (3 * 480, 480));
    }

    /// Split after a day for a day: he works Wednesday, when it goes on, and Thursday.
    #[test]
    fn a_delay_waits_through_a_split() {
        let (mut p, t, _) = plan();
        p.task_mut(t).unwrap().splits = vec![crate::Split { after: 480, gap: 480 }];
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish, d("2026-01-08"));
        assert_eq!(days(&p, 1), [("2026-01-07".to_owned(), 480), ("2026-01-08".to_owned(), 480)]);
    }
}
