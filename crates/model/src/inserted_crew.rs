//! The resources of an inserted plan ([`crate::inserted`]), as Microsoft Project has them without a
//! shared pool: each has a row of its own in the Resource Sheet, with its work and costs as
//! they are in its plan, and is changed there.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::base_calendar::BaseCalendar;
use crate::external::{file_name, plan_key, same_plan};
use crate::{
    Assignment, CalendarId, MAX_ASSIGNMENTS, MAX_CALENDARS, MAX_RESOURCES, ModelError, Project, Resource, ResourceId, Schedule, Task, TaskId,
    check_money, schedule,
};

/// Where a resource of an inserted plan is from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceFrom {
    /// Its plan's file, as inserted.
    pub plan: String,
    /// Its Unique ID there.
    pub id: ResourceId,
}

/// What this plan calls something of the plan in the file `plan`.
fn named_for(name: &str, plan: &str) -> String {
    let file = file_name(plan);
    format!("{name} ({})", file.rsplit_once('.').map_or(file, |(stem, _)| stem))
}

/// The first of `name`, `name 2`, … that isn't `taken`.
fn free(name: String, taken: impl Fn(&str) -> bool) -> String {
    if !taken(&name) {
        return name;
    }
    (2..=MAX_RESOURCES.saturating_add(2)).map(|n| format!("{name} {n}")).find(|n| !taken(n)).unwrap_or(name)
}

impl Resource {
    /// Whether it is of the plan inserted from the file `plan`.
    fn is_from(&self, plan: &str) -> bool {
        self.details.from.as_ref().is_some_and(|f| same_plan(&f.plan, plan))
    }
}

impl Project {
    /// The resource's plan and Unique ID there, if it is of an inserted one.
    pub fn inserted_resource(&self, id: ResourceId) -> Option<&ResourceFrom> {
        self.resource(id).ok()?.details.from.as_ref()
    }

    /// Resource names as typed for a task of an inserted plan, as `there`, that plan, has them: one here
    /// under another name (`Ann (Frame)`) by its own.
    pub fn names_there(&self, plan: &str, there: &Project, text: &str) -> String {
        let plain = |part: &str| {
            let (name, units) = part.find('[').and_then(|i| part.split_at_checked(i)).unwrap_or((part, ""));
            let here = self.resources.iter().find(|r| r.is_from(plan) && r.name.to_lowercase() == name.trim().to_lowercase());
            let own = here.and_then(|r| there.resource(r.details.from.as_ref()?.id).ok()).map_or(name, |r| r.name.as_str());
            format!("{own}{units}")
        };
        text.split(',').map(plain).collect::<Vec<_>>().join(",")
    }

    /// Brings in the resources of `other`, the plan in the file `plan` scheduled as `s`, that work on
    /// its tasks, whose rows here are `ids`: each row is then as its task there, in place of its whole
    /// cost as a fixed one. One whose figures would differ here stays as it was. `gone` are the rows
    /// the plan had.
    pub(crate) fn bring_crew(
        &mut self,
        plan: &str,
        (other, s): (&Project, &Schedule),
        ids: &BTreeMap<TaskId, TaskId>,
        gone: &BTreeSet<TaskId>,
    ) -> Result<(), ModelError> {
        let mut baselines: BTreeMap<(TaskId, ResourceId), Vec<crate::AssignmentBaseline>> = BTreeMap::new();
        for a in self.assignments.extract_if(.., |a| gone.contains(&a.task)) {
            baselines.insert((a.task, a.resource), a.baselines);
        }
        // Amounts of another currency would count as if they were of this one.
        if other.currency == self.currency {
            let budgets: BTreeSet<ResourceId> = other.resources.iter().filter(|r| r.details.budget).map(|r| r.id).collect();
            let crew: Vec<&Assignment> = other.assignments.iter().filter(|a| ids.contains_key(&a.task) && !budgets.contains(&a.resource)).collect();
            let people = self.people_of(plan, other, &crew.iter().map(|a| a.resource).collect())?;
            if self.assignments.len().saturating_add(crew.len()) > MAX_ASSIGNMENTS {
                return Err(ModelError::Invalid(format!("more than {MAX_ASSIGNMENTS} assignments")));
            }
            for a in crew {
                let Some((task, resource)) = ids.get(&a.task).copied().zip(people.get(&a.resource).copied()) else { continue };
                let baselines = baselines.remove(&(task, resource)).unwrap_or_default();
                self.assignments.push(Assignment { task, resource, baselines, ..a.clone() });
            }
            let theirs: BTreeMap<TaskId, &Task> = other.tasks.iter().filter_map(|t| Some((*ids.get(&t.id)?, t))).collect();
            let mut calendars: BTreeMap<TaskId, CalendarId> = BTreeMap::new();
            // One under way takes as long as there only on that plan's calendar, or its people's.
            let staffed: BTreeSet<TaskId> = self.assignments.iter().filter(|a| a.work > 0).map(|a| a.task).collect();
            for (id, t) in &theirs {
                let alone = t.actual_start.is_some() && !staffed.contains(id);
                if let Some(c) = t.calendar.or(alone.then_some(other.calendar_id)) {
                    calendars.insert(*id, self.calendar_there(plan, other, c)?);
                }
            }
            let mut before: BTreeMap<TaskId, Task> = BTreeMap::new();
            for mine in &mut self.tasks {
                let Some(t) = theirs.get(&mine.id) else { continue };
                before.insert(mine.id, mine.clone());
                mine.fixed_cost = t.fixed_cost;
                (mine.splits, mine.task_type, mine.effort_driven) = (s.waits.get(&t.id).unwrap_or(&t.splits).clone(), t.task_type, t.effort_driven);
                (mine.calendar, mine.ignore_resource_calendar) = (calendars.get(&mine.id).copied(), t.ignore_resource_calendar);
                mine.details.fixed_cost_accrual = t.details.fixed_cost_accrual;
                (mine.details.actual_fixed_cost, mine.details.actual_fixed_days) = (t.details.actual_fixed_cost, t.details.actual_fixed_days.clone());
            }
            self.as_there((other, s), ids, &people, before)?;
        }
        self.sweep_crew();
        self.check_resource_weeks()
    }

    /// Makes the resources here of the plan in the file `plan` those `working` of `other`: their
    /// Unique IDs here, by those there. One it had stays where it is in the Resource Sheet.
    fn people_of(&mut self, plan: &str, other: &Project, working: &BTreeSet<ResourceId>) -> Result<BTreeMap<ResourceId, ResourceId>, ModelError> {
        let mut own: BTreeMap<ResourceId, ResourceId> =
            self.resources.iter().filter(|r| r.is_from(plan)).filter_map(|r| Some((r.details.from.as_ref()?.id, r.id))).collect();
        own.retain(|id, _| working.contains(id));
        let mut taken: BTreeSet<String> = self.resources.iter().filter(|r| !r.is_from(plan)).map(|r| r.name.to_lowercase()).collect();
        let mut new: BTreeMap<ResourceId, Resource> = BTreeMap::new();
        for r in other.resources.iter().filter(|r| working.contains(&r.id)) {
            let id = match own.get(&r.id) {
                Some(id) => *id,
                None => {
                    let id = ResourceId(self.next_resource_id.max(1));
                    self.next_resource_id = id.0.checked_add(1).ok_or_else(|| ModelError::Invalid("no Unique IDs left for resources".into()))?;
                    own.insert(r.id, id);
                    id
                }
            };
            let mut mine = Resource { id, ..r.clone() };
            if taken.contains(&r.name.to_lowercase()) {
                mine.name = free(named_for(&r.name, plan), |n| taken.contains(&n.to_lowercase()));
            }
            taken.insert(mine.name.to_lowercase());
            if r.kind == crate::ResourceType::Work {
                mine.base = Some(self.calendar_there(plan, other, r.base.unwrap_or(other.calendar_id))?);
            }
            // Its custom fields are set up as that plan has them.
            mine.details.custom = Default::default();
            mine.details.from = Some(ResourceFrom { plan: plan.to_owned(), id: r.id });
            new.insert(id, mine);
        }
        self.resources.retain_mut(|r| match new.remove(&r.id) {
            Some(now) => {
                *r = now;
                true
            }
            None => !r.is_from(plan),
        });
        self.resources.extend(new.into_values());
        self.forget_unleveled();
        match self.resources.len() > MAX_RESOURCES {
            true => Err(ModelError::Invalid(format!("a project holds at most {MAX_RESOURCES} resources"))),
            false => Ok(own),
        }
    }

    /// The copy here of `other`'s calendar `id`: one of its own, so that a change to this plan's
    /// moves nobody there.
    fn calendar_there(&mut self, plan: &str, other: &Project, id: CalendarId) -> Result<CalendarId, ModelError> {
        let theirs = other.base_calendar(id)?;
        let from = (plan_key(plan), id);
        if let Some(c) = self.calendars.iter_mut().find(|c| c.from.as_ref() == Some(&from)) {
            if c.calendar != *theirs {
                c.calendar = theirs.clone();
            }
            return Ok(c.id);
        }
        if self.calendars.len() >= MAX_CALENDARS {
            return Err(ModelError::Invalid(format!("a project holds at most {MAX_CALENDARS} calendars")));
        }
        let name = other.calendar_names().find(|(c, _)| *c == id).map_or("", |(_, n)| n);
        let name = free(named_for(name, plan), |n| self.calendar_names().any(|(_, own)| own.to_lowercase() == n.to_lowercase()));
        let max = self.calendar_names().map(|(c, _)| c.0).max().unwrap_or(0);
        let new = CalendarId(max.checked_add(1).ok_or_else(|| ModelError::Invalid("no calendar IDs are left".into()))?);
        self.calendars.push(BaseCalendar { id: new, name, calendar: theirs.clone(), from: Some(from) });
        Ok(new)
    }

    /// This plan as a session keeps it after an edit.
    pub(crate) fn settled(&self) -> Project {
        let mut p = self.clone();
        p.normalize_outline();
        p.normalize_progress();
        p.normalize_actual_costs();
        p.normalize_splits();
        if let Ok(s) = schedule(&p) {
            p.set_rolled_up(&s.rolled_up);
        }
        p
    }

    /// Puts the rows whose work, costs or people's dates aren't those of their tasks there back as
    /// they were `before`, without people: a row here is held at its dates, and may spread its work
    /// otherwise.
    fn as_there(
        &mut self,
        (other, s): (&Project, &Schedule),
        ids: &BTreeMap<TaskId, TaskId>,
        people: &BTreeMap<ResourceId, ResourceId>,
        mut before: BTreeMap<TaskId, Task>,
    ) -> Result<(), ModelError> {
        let here = schedule(&self.settled());
        // Where the two plans don't both have actual costs worked out, what is spent is as this one says.
        let as_told = other.options.actual_costs == self.options.actual_costs;
        let figures = |a: crate::Amounts| (a.work, a.actual_work, a.cost, as_told.then_some(a.actual_cost));
        // The rows, and what each costs there apart from its subtasks.
        let own = |id: &TaskId| {
            let of = |costs: &BTreeMap<TaskId, i64>| costs.get(id).copied().unwrap_or(0);
            of(&s.own_actual_costs).saturating_add(of(&s.own_remaining_costs))
        };
        let mut wrong: BTreeMap<TaskId, i64> = BTreeMap::new();
        for t in &other.tasks {
            let Some(id) = ids.get(&t.id) else { continue };
            // A summary's are its subtasks' too: its people's are looked at below.
            let same = s.rolled_up.contains_key(&t.id)
                || here.as_ref().is_ok_and(|h| h.tasks.get(id).map(|d| figures(d.amounts)) == s.tasks.get(&t.id).map(|d| figures(d.amounts)));
            if !same {
                wrong.insert(*id, own(&t.id));
            }
        }
        let crew = || other.assignments.iter().filter_map(|a| Some((a, *ids.get(&a.task)?, *people.get(&a.resource)?)));
        for (a, task, who) in crew() {
            let same = here.as_ref().is_ok_and(|h| {
                let dates = h.assignments.get(&(task, who)).zip(s.assignments.get(&(a.task, a.resource)));
                dates.is_none_or(|(x, y)| x == y)
                    && h.assignment_amounts.get(&(task, who)).copied().map(figures)
                        == s.assignment_amounts.get(&(a.task, a.resource)).copied().map(figures)
            });
            if !same {
                wrong.entry(task).or_insert_with(|| own(&a.task));
            }
        }
        if wrong.is_empty() {
            return Ok(());
        }
        for (a, task, _) in crew() {
            if let Some(cost) = wrong.get_mut(&task) {
                *cost = cost.saturating_add(other.assignment_cost(a, Some(s)));
            }
        }
        self.assignments.retain(|a| !wrong.contains_key(&a.task));
        for t in &mut self.tasks {
            if let Some((cost, was)) = wrong.get(&t.id).zip(before.remove(&t.id)) {
                *t = Task { fixed_cost: check_money(*cost)?, ..was };
            }
        }
        Ok(())
    }

    /// Takes away the resources of plans no longer inserted here, or with no work left, and the
    /// calendars that came with them.
    pub(crate) fn sweep_crew(&mut self) {
        if self.resources.iter().all(|r| r.details.from.is_none()) && self.calendars.iter().all(|c| c.from.is_none()) {
            return;
        }
        let working: BTreeSet<ResourceId> = self.assignments.iter().map(|a| a.resource).collect();
        self.resources.retain(|r| r.details.from.is_none() || working.contains(&r.id));
        self.forget_unleveled();
        let used: BTreeSet<CalendarId> = self.tasks.iter().filter_map(|t| t.calendar).chain(self.resources.iter().filter_map(|r| r.base)).collect();
        self.calendars.retain(|c| c.from.is_none() || used.contains(&c.id) || c.id == self.calendar_id);
    }

    /// After an edit since `before`, the people of inserted plans are and work as they were: put back
    /// where the edit was of the whole plan, and refused where it was of one, or `named` a task of
    /// theirs. Only what is saved as their baselines is this plan's.
    pub(crate) fn keep_crew(&mut self, before: &Project, named: &[TaskId]) -> Result<(), ModelError> {
        self.sweep_crew();
        let refuse = |r: &Resource| {
            let plan = r.details.from.as_ref().map_or("", |f| file_name(&f.plan));
            Err(ModelError::Invalid(format!("{} is of {plan}: change it there, then update the links between projects", r.name)))
        };
        let rows: BTreeSet<TaskId> = self.tasks.iter().filter(|t| t.is_inserted()).map(|t| t.id).collect();
        let was: Vec<&Assignment> = before.assignments.iter().filter(|a| rows.contains(&a.task)).collect();
        let needed: BTreeSet<ResourceId> = was.iter().map(|a| a.resource).collect();
        let now: BTreeMap<ResourceId, &Resource> = self.resources.iter().filter(|r| r.details.from.is_some()).map(|r| (r.id, r)).collect();
        for r in before.resources.iter().filter(|r| needed.contains(&r.id)) {
            if now.get(&r.id) != Some(&r) {
                return refuse(r);
            }
        }
        let bare = |a: &Assignment| Assignment { baselines: Vec::new(), ..a.clone() };
        if self.assignments.iter().filter(|a| rows.contains(&a.task)).map(bare).eq(was.iter().map(|a| bare(a))) {
            return Ok(());
        }
        let mut now: BTreeMap<(TaskId, ResourceId), Assignment> =
            self.assignments.extract_if(.., |a| rows.contains(&a.task)).map(|a| ((a.task, a.resource), a)).collect();
        for old in was {
            let mut same = old.clone();
            let now = now.remove(&(old.task, old.resource));
            if let Some(now) = &now {
                same.baselines.clone_from(&now.baselines);
            }
            if now.as_ref() != Some(&same)
                && named.contains(&old.task)
                && let Ok(r) = before.resource(old.resource)
            {
                return refuse(r);
            }
            self.assignments.push(same);
        }
        Ok(())
    }

    /// The tasks with a resource that can't be there: one of an inserted plan works on its tasks only,
    /// and this plan's own on its own.
    pub(crate) fn misplaced_crew(&self) -> BTreeSet<TaskId> {
        let from: BTreeMap<ResourceId, String> =
            self.resources.iter().filter_map(|r| Some((r.id, plan_key(&r.details.from.as_ref()?.plan)))).collect();
        let of: BTreeMap<TaskId, (String, bool)> = self
            .tasks
            .iter()
            .filter_map(|t| t.details.external.as_ref().map(|x| (t.id, (plan_key(&x.plan), x.inserted && x.task.is_some()))))
            .collect();
        let bad = |a: &&Assignment| match (of.get(&a.task), from.get(&a.resource)) {
            (None, None) => false,
            (Some((plan, true)), Some(theirs)) => plan != theirs,
            _ => true,
        };
        self.assignments.iter().filter(bad).map(|a| a.task).collect()
    }
}
