//! Move Project: the whole plan to another date, with the dates typed on its tasks, which would
//! otherwise stay behind.

use crate::{Constraint, ConstraintDate, Date, ModelError, Moment, Project};

impl Project {
    /// Moves the project to start on `date`, or to finish on it when it is scheduled from its
    /// finish. Constraint dates, manually scheduled dates and budgets typed by day move by as many
    /// calendar days, and deadlines too when asked. Actual dates and baselines stay: they are what happened, and what
    /// was agreed.
    pub fn move_to(&mut self, date: Date, deadlines: bool) -> Result<(), ModelError> {
        let days = date.days_since(self.finish.unwrap_or(self.start));
        let by = |d: Date| d.add_days(days).ok_or_else(|| ModelError::Invalid(format!("moving {d} by {days} days leaves the calendar")));
        let on = |d: ConstraintDate| Ok::<_, ModelError>(ConstraintDate { date: by(d.date)?, ..d });
        let at = |m: Option<Moment>| m.map(|m| Ok(Moment { date: by(m.date)?, ..m })).transpose();
        // A task of another plan is where that plan has it.
        for t in self.tasks.iter_mut().filter(|t| !t.is_external()) {
            t.constraint = match t.constraint {
                c @ (Constraint::Asap | Constraint::AsLateAsPossible) => c,
                Constraint::StartNoEarlierThan(d) => Constraint::StartNoEarlierThan(on(d)?),
                Constraint::FinishNoEarlierThan(d) => Constraint::FinishNoEarlierThan(on(d)?),
                Constraint::StartNoLaterThan(d) => Constraint::StartNoLaterThan(on(d)?),
                Constraint::FinishNoLaterThan(d) => Constraint::FinishNoLaterThan(on(d)?),
                Constraint::MustStartOn(d) => Constraint::MustStartOn(on(d)?),
                Constraint::MustFinishOn(d) => Constraint::MustFinishOn(on(d)?),
            };
            if let Some(m) = t.manual.as_mut() {
                (m.start, m.finish) = (at(m.start)?, at(m.finish)?);
            }
            if deadlines {
                t.deadline = t.deadline.map(by).transpose()?;
            }
        }
        for r in self.resources.iter_mut().filter(|r| !r.details.budget_days.is_empty()) {
            r.details.budget_days = r.details.budget_days.iter().map(|(d, n)| Ok((by(*d)?, *n))).collect::<Result<_, ModelError>>()?;
        }
        match self.finish.as_mut() {
            Some(f) => *f = date,
            None => self.start = date,
        }
        self.settle_start()
    }

    /// Makes the plan one that hasn't begun, to start (or finish) on `date`: no progress, money spent,
    /// baselines, progress records or status date, and its typed dates moved with it. For a new plan made from an old one.
    pub fn start_over(&mut self, date: Date) -> Result<(), ModelError> {
        for t in &mut self.tasks {
            (t.actual_start, t.actual_finish, t.actual_duration) = (None, None, 0);
            t.baselines.clear();
            t.details.earned_by.percent = 0;
            t.details.actual_fixed_cost = None;
            t.details.actual_fixed_days.clear();
        }
        // Off first, while nothing has started: every task is then as it was.
        self.stop_chain()?;
        for a in &mut self.assignments {
            a.baselines.clear();
            a.actual_cost = None;
            a.actual_cost_days.clear();
        }
        self.resources.iter_mut().for_each(|r| r.details.budget_baselines.clear());
        self.baselines_saved.clear();
        self.progress_records.clear();
        self.other_plans.clear();
        (self.pool, self.plan_id) = (None, None);
        self.status_date = None;
        self.move_to(date, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule;

    /// Budgets typed by day go with the plan; a plan started over has spent nothing and has no
    /// baseline.
    #[test]
    fn money_moves_with_the_project_or_starts_again() {
        let d = |t: &str| t.parse::<Date>().unwrap();
        let mut p = Project::new("Fair", d("2026-01-05"));
        let id = p.add_task("Book", 480).unwrap();
        let hire = p.add_resource(Some("Hire"), crate::ResourceType::Cost, None).unwrap();
        p.set_resource(hire, &[crate::ResourceField::Budget(true)]).unwrap();
        p.set_day_budget(&schedule(&p).unwrap(), hire, d("2026-01-05"), "50").unwrap();
        p.set_baseline(&schedule(&p).unwrap(), 0, None, None).unwrap();
        p.set_actual_costs_by_hand(true).unwrap();
        p.set_task_day_actual_cost(&schedule(&p).unwrap(), id, d("2026-01-05"), 700).unwrap();
        let old = p.clone();
        p.move_to(d("2026-02-02"), true).unwrap();
        let days = |p: &Project| p.resources[0].details.budget_days.keys().copied().collect::<Vec<_>>();
        assert_eq!(days(&p), [d("2026-02-02")]);
        assert_eq!(p.resources[0].details.budget_baselines, old.resources[0].details.budget_baselines);
        p = old;
        p.start_over(d("2026-02-02")).unwrap();
        assert_eq!((days(&p), p.resources[0].details.budget_baselines.len()), (vec![d("2026-02-02")], 0));
        assert_eq!(schedule(&p).unwrap().totals.actual_cost, 0);
    }

    /// Monday 5 January 2026 to Monday 2 February: 28 days. The held task and its deadline go
    /// with the plan; work that has started doesn't.
    #[test]
    fn typed_dates_move_with_the_project() {
        let d = |t: &str| t.parse::<Date>().unwrap();
        let mut p = Project::new("Fair", d("2026-01-05"));
        let (a, b) = (p.add_task("Book", 480).unwrap(), p.add_task("Build", 960).unwrap());
        let started = Moment { date: d("2026-01-05"), minute: 480 };
        p.task_mut(a).unwrap().actual_start = Some(started);
        let t = p.task_mut(b).unwrap();
        (t.constraint, t.deadline) = (Constraint::StartNoEarlierThan(d("2026-01-14").into()), Some(d("2026-01-16")));
        let mut kept = p.clone();
        p.move_to(d("2026-02-02"), true).unwrap();
        let s = schedule(&p).unwrap();
        assert_eq!((s.tasks[&b].start, p.task(b).unwrap().deadline), (d("2026-02-11"), Some(d("2026-02-13"))));
        assert_eq!(p.task(a).unwrap().actual_start, Some(started));
        kept.move_to(d("2026-02-02"), false).unwrap();
        assert_eq!(kept.task(b).unwrap().deadline, Some(d("2026-01-16")));
        assert!(kept.move_to(d("9999-12-31"), true).is_err(), "off the calendar");
    }

    #[test]
    fn a_plan_started_over_has_no_history() {
        let d = |t: &str| t.parse::<Date>().unwrap();
        let mut p = Project::new("Fair", d("2026-01-05"));
        let a = p.add_task("Book", 480).unwrap();
        let fresh = p.clone();
        let s = schedule(&p).unwrap();
        p.set_baseline(&s, 3, None, Some(d("2026-01-05"))).unwrap();
        p.set_progress(a, &crate::Progress { percent: Some(50), ..Default::default() }).unwrap();
        p.status_date = Some(d("2026-01-06"));
        p.start_over(d("2026-02-02")).unwrap();
        assert_eq!(p, Project { start: d("2026-02-02"), ..fresh });
    }

    #[test]
    fn a_plan_scheduled_from_its_finish_moves_its_finish() {
        let d = |t: &str| t.parse::<Date>().unwrap();
        let mut p = Project::new("Fair", d("2026-01-05"));
        p.add_task("Build", 960).unwrap();
        p.schedule_from_finish(Some(d("2026-01-30"))).unwrap();
        p.move_to(d("2026-02-06"), false).unwrap();
        assert_eq!((p.start, p.finish), (d("2026-02-05"), Some(d("2026-02-06"))));
    }
}
