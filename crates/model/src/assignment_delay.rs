//! An assignment's own delay, overtime and notes: a resource that starts after its task does, as Microsoft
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

    /// Sets how much of a work assignment's work is overtime, in working minutes.
    pub fn set_overtime(&mut self, task: TaskId, resource: ResourceId, overtime: i64) -> Result<(), ModelError> {
        let mut crew = self.crew(task)?;
        let i = Project::position_in(&crew, resource)?;
        if !matches!(crew.list.get(i).map(|a| a.units), Some(Units::Work(_))) {
            return Err(ModelError::Invalid("only a work resource does overtime".into()));
        }
        crew.set_overtime(i, overtime)?;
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

    /// Sets an assignment's hyperlink; an empty one clears it.
    pub fn set_assignment_hyperlink(&mut self, task: TaskId, resource: ResourceId, link: &crate::Hyperlink) -> Result<(), ModelError> {
        let link = link.cleaned()?;
        let a = self.assignments.iter_mut().find(|a| a.task == task && a.resource == resource);
        a.ok_or_else(|| ModelError::Invalid(format!("resource {resource} is not assigned to task {task}")))?.hyperlink = link;
        Ok(())
    }

    /// Takes away what levelling added to assignments; the tasks end as early as that lets them.
    pub(crate) fn clear_assignment_leveling(&mut self, only: &std::collections::BTreeSet<TaskId>) {
        let mut tasks = std::collections::BTreeSet::new();
        let kept: std::collections::BTreeSet<TaskId> = self.tasks.iter().filter(|t| t.priority >= crate::MAX_PRIORITY).map(|t| t.id).collect();
        for a in
            self.assignments.iter_mut().filter(|a| a.leveling_delay != 0 && !kept.contains(&a.task) && (only.is_empty() || only.contains(&a.task)))
        {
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

    /// As Microsoft Project has it: half of a task of four days, one of whose two people starts a day
    /// late, is two days of the first one's three and one of the other's.
    #[test]
    fn work_done_is_what_each_does_by_then() {
        let mut p = crate::Project::new("Fit-out", "2026-11-04".parse().unwrap());
        let id = p.add_task("Survey", 3 * 480).unwrap();
        let both = ["Priya", "Tom"].map(|n| {
            let r = p.add_resource(Some(n), crate::ResourceType::Work, None).unwrap();
            p.assign(id, r, Some(crate::Units::Work(5_000))).unwrap();
            r
        });
        p.set_assignment_delay(id, both[1], Some(480), None).unwrap();
        p.set_progress(id, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        let s = crate::schedule(&p).unwrap();
        assert_eq!(both.map(|r| s.assignment_amounts.get(&(id, r)).copied().unwrap().actual_work), [480, 240]);
        // Uneven work too: a back loaded task has little done at half time.
        let mut p = crate::Project::new("Fit-out", "2026-11-04".parse().unwrap());
        let id = p.add_task("Survey", 6 * 480).unwrap();
        let r = p.add_resource(Some("Ann"), crate::ResourceType::Work, None).unwrap();
        p.assign(id, r, None).unwrap();
        p.set_contour(id, r, crate::Contour::BackLoaded).unwrap();
        p.set_progress(id, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        let s = crate::schedule(&p).unwrap();
        // 10, 15, 25, 50 and 50% of its units, of 600 in all.
        assert_eq!(s.assignment_amounts.get(&(id, r)).copied().unwrap().actual_work, 6 * 480 * 150 / 600);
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

    /// 40 hours, 8 of them overtime: 4 days, 10 hours a day, not overallocated. 32 h x £20 + 8 h x £30.
    #[test]
    fn overtime_shortens_the_task_and_costs_its_own_rate() {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let t = p.add_task("Fit", 5 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        let r = p.resource_mut(ann).unwrap();
        (r.standard_rate, r.overtime_rate) = (2_000, 3_000);
        p.assign(t, ann, None).unwrap();
        p.set_overtime(t, ann, 480).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!((p.assignments[0].work, s.tasks[&t].finish), (2_400, d("2026-01-08")));
        let u = p.usage(&s).unwrap();
        assert_eq!(u.resources[0].days.values().copied().collect::<Vec<_>>(), [600; 4]);
        assert!(!u.resources[0].is_overallocated());
        assert_eq!((p.total_cost(Some(&s)), p.total_cost(None)), (88_000, 88_000));
        // Half done: half of each.
        p.set_progress(t, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        assert_eq!(schedule(&p).unwrap().tasks[&t].amounts.actual_cost, 44_000);
        // Rates that go up by half on Wednesday: two days at each.
        p.set_rate_table(
            ann,
            0,
            &[(None, 2_000, 3_000), (Some("2026-01-07"), 3_000, 4_500)].map(|(from, s, o)| crate::RateRow {
                table: 0,
                from: from.map(d),
                standard_rate: s,
                overtime_rate: o,
                cost_per_use: 0,
            }),
        )
        .unwrap();
        assert_eq!(p.total_cost(schedule(&p).ok().as_ref()), 44_000 + 66_000);
        // Two such tasks at once are too much, by their regular work.
        let other = p.add_task("Paint", 480).unwrap();
        p.assign(other, ann, None).unwrap();
        assert_eq!(p.usage(&schedule(&p).unwrap()).unwrap().resources[0].over.len(), 1);
        for bad in [-1, 2_400, i64::MAX] {
            assert!(p.set_overtime(t, ann, bad).is_err());
        }
        p.set_overtime(t, ann, 0).unwrap();
        assert_eq!(p.task(t).unwrap().duration, 5 * 480);
    }

    /// A Fixed Duration task's units come down instead; new units keep the overtime.
    #[test]
    fn overtime_follows_the_task_type() {
        let mut p = Project::new("Fit", d("2026-01-05"));
        let t = p.add_task("Fit", 5 * 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(t, ann, None).unwrap();
        p.set_task_type(t, Some(crate::TaskType::FixedDuration), None).unwrap();
        p.set_overtime(t, ann, 480).unwrap();
        assert_eq!((p.assignments[0].units, p.assignments[0].duration), (Units::Work(8_000), 2_400));
        p.set_assignment_units(t, ann, Units::Work(10_000)).unwrap();
        assert_eq!((p.assignments[0].work, p.assignments[0].overtime), (2_880, 480));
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
        p.task_mut(t).unwrap().splits = vec![crate::Split::new(480, 480)];
        assert_eq!(schedule(&p).unwrap().tasks[&t].finish, d("2026-01-08"));
        assert_eq!(days(&p, 1), [("2026-01-07".to_owned(), 480), ("2026-01-08".to_owned(), 480)]);
    }
}
