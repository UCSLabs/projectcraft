//! The task sheet's text: each cell as the Gantt Chart's sheet shows it, in English. The sheet
//! draws these and a CSV export writes them, so the two never differ. Worked out for the whole
//! project at once (rows, summaries, rolled-up work and cost, each task's assignments), so a
//! sheet of any size is read in one pass rather than a search per cell.

use std::collections::{BTreeMap, HashMap};

use crate::{Assignment, Column, Date, DurationUnit, Outline, Project, Schedule, Task, TaskId, TaskType, Units, duration_text};

/// The task sheet's cells for one project and its schedule.
pub struct SheetText<'a> {
    project: &'a Project,
    schedule: Option<&'a Schedule>,
    outline: Outline,
    /// Each task's 1-based row.
    rows: HashMap<TaskId, usize>,
    /// Each task's assignments, in the project's order.
    assignments: HashMap<TaskId, Vec<&'a Assignment>>,
    /// A summary's Work ([`Project::work_by_task`]).
    work: BTreeMap<TaskId, i64>,
    costs: BTreeMap<TaskId, i64>,
    /// The WBS codes, worked out when first shown.
    wbs: std::cell::OnceCell<Vec<String>>,
    /// The custom fields formulas and roll-ups work out, if the schedule doesn't have them.
    fields: std::cell::OnceCell<crate::ShownFields>,
    /// The date earned value is worked out to when the project has no status date.
    today: Option<Date>,
    inactive: std::cell::OnceCell<Vec<bool>>,
    buffers: std::cell::OnceCell<BTreeMap<TaskId, crate::BufferStatus>>,
    earned: std::cell::OnceCell<crate::EarnedValues>,
    /// The same, when the caller has it.
    known: Option<&'a crate::EarnedValues>,
}

/// What Task Mode says of a manually scheduled task, or of another.
pub fn mode_name(manual: bool) -> &'static str {
    if manual { "Manually Scheduled" } else { "Auto Scheduled" }
}

impl<'a> SheetText<'a> {
    /// The sheet of `project`; Start and Finish are empty without a `schedule`.
    pub fn new(project: &'a Project, schedule: Option<&'a Schedule>) -> Self {
        let rows = project.tasks.iter().enumerate().map(|(i, t)| (t.id, i.saturating_add(1))).collect();
        let mut assignments: HashMap<TaskId, Vec<&Assignment>> = HashMap::new();
        for a in &project.assignments {
            assignments.entry(a.task).or_default().push(a);
        }
        SheetText {
            project,
            schedule,
            outline: Outline::of(project),
            rows,
            assignments,
            work: project.work_by_task(),
            costs: project.cost_by_task(schedule),
            wbs: std::cell::OnceCell::new(),
            fields: std::cell::OnceCell::new(),
            inactive: std::cell::OnceCell::new(),
            today: None,
            buffers: std::cell::OnceCell::new(),
            earned: std::cell::OnceCell::new(),
            known: None,
        }
    }

    /// Works earned value out to `today` when the project has no status date.
    #[must_use]
    pub fn as_of(mut self, today: Option<Date>) -> Self {
        self.today = today;
        self
    }

    /// Uses earned value worked out before, not again for each sheet.
    #[must_use]
    pub fn with_earned(mut self, known: Option<&'a crate::EarnedValues>) -> Self {
        self.known = known;
        self
    }

    /// Every row's earned value; none without a schedule or a date to work it out to.
    pub fn earned_values(&self) -> Option<&crate::EarnedValues> {
        if self.known.is_some() {
            return self.known;
        }
        let (s, date) = (self.schedule?, self.project.status_date.or(self.today)?);
        Some(self.earned.get_or_init(|| self.project.earned_value(s, date)))
    }

    /// An Earned Value cell of a row (0-based), or of the whole project; empty without a schedule
    /// or a date to work it out to.
    pub fn earned_cell(&self, row: Option<usize>, column: crate::EarnedColumn) -> String {
        let value = self.earned_values().and_then(|(tasks, total)| match row {
            Some(row) => tasks.get(&self.project.tasks.get(row)?.id),
            None => Some(total),
        });
        value.map_or_else(String::new, |v| column.text(v, &self.project.currency))
    }

    pub(crate) fn project(&self) -> &Project {
        self.project
    }

    /// How the buffer that task `id` is stands.
    /// How a buffer task stands on the status date.
    pub fn buffer(&self, id: TaskId) -> Option<&crate::BufferStatus> {
        let s = self.schedule?;
        self.buffers.get_or_init(|| self.project.buffer_statuses(s)).get(&id)
    }

    pub(crate) fn dates(&self, id: TaskId) -> Option<&crate::TaskDates> {
        self.schedule.and_then(|s| s.tasks.get(&id))
    }

    /// The project summary task's dates.
    pub(crate) fn whole(&self) -> Option<&crate::TaskDates> {
        self.schedule.and_then(|s| s.project.as_ref())
    }

    pub(crate) fn is_inactive(&self, row: usize) -> bool {
        self.inactive.get_or_init(|| self.project.inactive_rows()).get(row).copied().unwrap_or(false)
    }

    /// A row's work, a summary's with its subtasks'.
    pub(crate) fn work_minutes(&self, row: usize) -> i64 {
        let Some(t) = self.project.tasks.get(row) else { return 0 };
        if self.is_summary(row) { self.work.get(&t.id).copied().unwrap_or(0) } else { self.own_work(t) }
    }

    pub(crate) fn cost_minor(&self, row: usize) -> i64 {
        self.project.tasks.get(row).and_then(|t| self.costs.get(&t.id)).copied().unwrap_or(0)
    }

    /// [`SheetText::new`] with the custom fields already worked out.
    pub(crate) fn with_fields(project: &'a Project, schedule: Option<&'a Schedule>, fields: crate::ShownFields) -> Self {
        SheetText { fields: std::cell::OnceCell::from(fields), ..SheetText::new(project, schedule) }
    }

    pub(crate) fn into_fields(self) -> crate::ShownFields {
        self.fields.into_inner().unwrap_or_default()
    }

    /// The mark beside a row's value in a custom field.
    pub fn mark(&self, row: usize, f: crate::CustomField) -> Option<(crate::Mark, crate::MarkColour)> {
        self.fields().marks.get(&(row, f)).copied()
    }

    fn fields(&self) -> &crate::ShownFields {
        let ready = self.fields.get().or_else(|| self.schedule.and_then(|s| s.fields.as_ref()));
        ready.unwrap_or_else(|| self.fields.get_or_init(|| self.project.shown_fields(self.schedule)))
    }

    /// The day it is, as the program was told.
    pub(crate) fn today(&self) -> Option<Date> {
        self.today.or(self.schedule?.today)
    }

    /// A row's custom field as shown: a formula or a roll-up may work it out.
    pub fn custom(&self, row: usize, f: crate::CustomField) -> Option<&crate::FieldValue> {
        let own = &self.project.tasks.get(row)?.details.custom;
        self.fields().rows.get(&row).unwrap_or(own).get(&f)
    }

    /// All of a row's custom fields as shown.
    pub(crate) fn shown_values(&self, row: usize) -> Option<crate::FieldValues> {
        let own = &self.project.tasks.get(row)?.details.custom;
        Some(self.fields().rows.get(&row).unwrap_or(own).clone())
    }

    /// Rows in the sheet.
    pub fn len(&self) -> usize {
        self.project.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.project.tasks.is_empty()
    }

    /// A row's (0-based) outline level, kept to the outline rule.
    pub fn level(&self, row: usize) -> u32 {
        self.outline.level(row)
    }

    /// The outline its rows are in.
    pub fn outline(&self) -> &Outline {
        &self.outline
    }

    /// Whether a row (0-based) is a summary task.
    pub fn is_summary(&self, row: usize) -> bool {
        self.outline.is_summary(row)
    }

    /// The Task Name cell of a row (0-based).
    pub fn name(&self, row: usize) -> &str {
        self.project.tasks.get(row).map_or("", |t| t.name.as_str())
    }

    /// Whether a cell can be typed in: never the Cost, which is worked out, nor a summary's
    /// Duration, Work, Type, Effort Driven, Leveling Delay or Task Mode, which follow its subtasks.
    pub fn editable(&self, row: usize, column: Column) -> bool {
        match column {
            Column::Cost => false,
            Column::Duration | Column::Work | Column::Type | Column::EffortDriven | Column::LevelingDelay | Column::Mode => !self.is_summary(row),
            Column::Custom(f) => self.project.formula(f).is_none() && (!self.is_summary(row) || self.project.rollup(f).is_none()),
            _ => true,
        }
    }

    /// A cell of a row (0-based) as the sheet shows it; empty past the last row.
    pub fn cell(&self, row: usize, column: Column) -> String {
        let Some(t) = self.project.tasks.get(row) else { return String::new() };
        let p = self.project;
        let summary = self.is_summary(row);
        let date = |d: Option<Date>| d.map_or_else(String::new, |d| d.to_string());
        let dates = self.schedule.and_then(|s| s.tasks.get(&t.id));
        match column {
            // A summary's duration is rolled up, and shown in days.
            Column::Duration if summary => duration_text(t.duration, DurationUnit::Days, &p.options),
            Column::Duration => duration_text(t.duration, t.duration_unit, &p.options) + if t.estimated { "?" } else { "" },
            Column::Work => work_text(self.work_minutes(row), p),
            Column::Start => date(dates.map(|d| d.start)),
            Column::Finish => date(dates.map(|d| d.finish)),
            Column::Predecessors => p.preds_text_by(&t.preds, |id| self.rows.get(&id).copied()),
            Column::ResourceNames => p.names_text(self.assignments.get(&t.id).into_iter().flatten().copied()),
            Column::Cost => p.currency.format(self.costs.get(&t.id).copied().unwrap_or(0)),
            Column::FixedCost => p.currency.format(t.fixed_cost),
            Column::Deadline => date(t.deadline),
            // A summary is scheduled as Fixed Duration and is never effort driven.
            Column::Type if summary => TaskType::FixedDuration.name().to_owned(),
            Column::Type => t.task_type.name().to_owned(),
            Column::EffortDriven => yes_no(!summary && (t.effort_driven || t.task_type == TaskType::FixedWork)).to_owned(),
            Column::Priority => t.priority.to_string(),
            Column::LevelingDelay if summary => String::new(),
            Column::LevelingDelay => crate::duration::leveling_delay_text(t, &p.options),
            Column::Wbs => self.wbs.get_or_init(|| p.wbs_codes()).get(row).cloned().unwrap_or_default(),
            Column::Mode => mode_name(t.manual.is_some()).to_owned(),
            Column::Custom(f) => match self.custom(row, f) {
                Some(v) => p.field_text(v),
                None if self.fields().errors.contains(&(row, f)) => crate::FORMULA_ERROR.to_owned(),
                None if f.kind() == crate::FieldKind::Flag => yes_no(false).to_owned(),
                None => String::new(),
            },
        }
    }

    /// A task's own work ([`Project::task_work`]) from its assignments.
    fn own_work(&self, t: &Task) -> i64 {
        let list = self.assignments.get(&t.id).map_or(&[][..], Vec::as_slice);
        list.iter().filter(|a| matches!(a.units, Units::Work(_))).fold(0i64, |sum, a| sum.saturating_add(a.work))
    }
}

/// Work as the Work column shows it: hours (`16h`), or the unit work is entered in.
pub fn work_text(minutes: i64, project: &Project) -> String {
    duration_text(minutes, project.options.work_unit, &project.options)
}

/// The Effort Driven column's text.
pub fn yes_no(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Link, LinkKind, ResourceType, schedule};

    /// A summary over two tasks, a milestone after them, resources and a fixed cost.
    fn plan() -> Project {
        let mut p = Project::new("Sheet", Date::from_ymd(2026, 3, 2).unwrap_or(Date::EPOCH));
        let sum = p.add_task("Build", 0).unwrap();
        let a = p.add_task("Dig", 960).unwrap();
        let b = p.add_task("Pour", 240).unwrap();
        let m = p.add_task("Done", 0).unwrap();
        for id in [a, b] {
            p.task_mut(id).unwrap().outline_level = 2;
        }
        p.task_mut(b).unwrap().duration_unit = DurationUnit::Hours;
        p.set_preds(b, vec![Link { pred: a, kind: LinkKind::SS, lag: 240, lag_unit: DurationUnit::Hours }]).unwrap();
        p.set_preds(m, vec![Link { pred: sum, kind: LinkKind::FS, lag: 0, lag_unit: DurationUnit::Days }]).unwrap();
        p.set_resource_names(a, "Ann[50%], Bob").unwrap();
        p.task_mut(a).unwrap().fixed_cost = 12_345;
        p.task_mut(a).unwrap().deadline = Date::from_ymd(2026, 3, 20);
        p.set_task_type(b, Some(TaskType::FixedWork), None).unwrap();
        let _ = p.add_resource(Some("Crane"), ResourceType::Cost, None);
        p
    }

    #[test]
    fn every_cell_is_what_the_project_s_own_text_functions_give() {
        let p = plan();
        let s = schedule(&p).unwrap();
        let sheet = SheetText::new(&p, Some(&s));
        assert_eq!(sheet.len(), 4);
        for (row, t) in p.tasks.iter().enumerate() {
            assert_eq!(sheet.name(row), t.name);
            assert_eq!(sheet.cell(row, Column::Predecessors), p.preds_text_rows(&t.preds));
            assert_eq!(sheet.cell(row, Column::ResourceNames), p.resource_names(t.id));
            assert_eq!(sheet.cell(row, Column::Type), p.task_type_of(t.id).name());
            assert_eq!(sheet.cell(row, Column::EffortDriven), yes_no(p.is_effort_driven(t.id)));
            if !sheet.is_summary(row) {
                assert_eq!(sheet.cell(row, Column::Work), work_text(p.task_work(t.id), &p));
            }
            let d = s.tasks.get(&t.id).unwrap();
            assert_eq!(sheet.cell(row, Column::Start), d.start.to_string());
            assert_eq!(sheet.cell(row, Column::Finish), d.finish.to_string());
        }
        assert_eq!(sheet.cell(1, Column::Duration), "2d");
        assert_eq!(sheet.cell(2, Column::Duration), "4h");
        assert_eq!(sheet.cell(2, Column::Predecessors), "2SS+4h");
        assert_eq!(sheet.cell(3, Column::Predecessors), "1");
        assert_eq!(sheet.cell(1, Column::ResourceNames), "Ann[50%], Bob");
        assert_eq!(sheet.cell(1, Column::FixedCost), "£123.45");
        assert_eq!(sheet.cell(1, Column::Deadline), "2026-03-20");
        assert_eq!(sheet.cell(2, Column::Type), "Fixed Work");
        assert_eq!(sheet.cell(2, Column::EffortDriven), "Yes");
        assert_eq!(sheet.cell(1, Column::Priority), "500");
        assert_eq!(sheet.cell(1, Column::LevelingDelay), "0d");
        // The summary's: rolled up, in days; Fixed Duration, not effort driven, no delay.
        assert!(sheet.is_summary(0) && sheet.level(1) == 2);
        assert_eq!(sheet.cell(0, Column::Type), "Fixed Duration");
        assert_eq!(sheet.cell(0, Column::EffortDriven), "No");
        assert_eq!(sheet.cell(0, Column::LevelingDelay), "");
        assert_eq!(sheet.cell(0, Column::Cost), p.currency.format(p.cost_by_task(None)[&p.tasks[0].id]));
        assert!(!sheet.editable(0, Column::Duration) && sheet.editable(1, Column::Duration) && !sheet.editable(1, Column::Cost));
        assert_eq!(sheet.cell(9, Column::Duration), "", "past the last row");
    }

    #[test]
    fn without_a_schedule_dates_are_empty() {
        let p = plan();
        let sheet = SheetText::new(&p, None);
        assert_eq!(sheet.cell(1, Column::Start), "");
        assert_eq!(sheet.cell(1, Column::Deadline), "2026-03-20");
    }
}
