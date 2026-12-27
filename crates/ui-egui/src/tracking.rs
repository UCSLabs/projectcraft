//! Tracking in the task sheet: the Entry, Tracking and Variance tables (View › Table), the
//! tracking cells and what typing in them runs, and Task Information's Milestone mark. Every
//! change is a command (`task.setProgress`, `task.setMilestone`), so each is one undo step and a
//! refused one changes nothing.

use egui::RichText;
use projectcraft_engine::model::{AccrueAt, CalendarId, Details, DurationUnit, Moment, Project, Schedule, SheetText, TaskId, duration_text};
use projectcraft_engine::time::Date;
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, Field, i18n, typed_yes_no};

pub use projectcraft_engine::interchange::Table;

/// A table's columns, left to right; the cursor moves across these.
pub(crate) fn fields(table: Table, p: &Project) -> Vec<Field> {
    let mark = (table == Table::Tracking).then_some(Field::Milestone);
    std::iter::once(Field::Name).chain(table.columns(p).into_iter().map(Field::shows)).chain(mark).collect()
}

/// A Tracking or Variance table cell of a row (0-based), and whether it can be typed in. A date
/// not set shows NA, as Microsoft Project; a variance without a baseline is blank, so it is never
/// read as "on plan". A summary's progress is rolled up, so it can't be typed in.
pub(crate) fn cell(sheet: &SheetText, p: &Project, s: Option<&Schedule>, row: usize, field: Field) -> (String, bool) {
    let Some(t) = p.tasks.get(row) else { return (String::new(), false) };
    let summary = sheet.is_summary(row);
    let d = s.and_then(|s| s.tasks.get(&t.id));
    let day = |m: Option<Moment>| m.map_or_else(|| tl!("NA").to_owned(), |m| m.date.to_string());
    let unit = if summary { DurationUnit::Days } else { t.duration_unit };
    let base = t.baselines.iter().find(|b| b.slot == 0);
    let var = d.and_then(|d| d.variance);
    let amounts = d.map(|d| d.amounts).unwrap_or_default();
    let days = |m: i64| duration_text(m, DurationUnit::Days, &p.options);
    // As the Work column.
    let work_text = |m: i64, p: &Project| duration_text(m, p.options.work_unit, &p.options);
    let text = match field {
        Field::ActualStart => day(d.map_or(t.actual_start, |d| d.actual_start)),
        Field::ActualFinish => day(d.map_or(t.actual_finish, |d| d.actual_finish)),
        Field::PercentComplete => format!("{}%", d.map_or(0, |d| d.percent_complete)),
        Field::ActualDuration => duration_text(d.map_or(t.actual_duration, |d| d.actual_duration), unit, &p.options),
        Field::RemainingDuration => duration_text(d.map_or(0, |d| d.remaining_duration), unit, &p.options),
        Field::ActualCost => p.currency.format(amounts.actual_cost),
        Field::ActualWork => work_text(amounts.actual_work, p),
        Field::Focused => t.chain.focused.map(|n| duration_text(n, unit.working(), &p.options)).unwrap_or_default(),
        Field::Safe => t.chain.safe.map(|n| duration_text(n, unit.working(), &p.options)).unwrap_or_default(),
        Field::Milestone => tl!(if !summary && t.milestone.unwrap_or(t.duration == 0) { "Yes" } else { "No" }).to_owned(),
        Field::BaselineStart => day(base.map(|b| b.start)),
        Field::BaselineFinish => day(base.map(|b| b.finish)),
        Field::StartVariance => var.map(|v| days(v.start)).unwrap_or_default(),
        Field::FinishVariance => var.map(|v| days(v.finish)).unwrap_or_default(),
        Field::DurationVariance => var.map(|v| duration_text(v.duration, unit, &p.options)).unwrap_or_default(),
        Field::WorkVariance => var.map(|v| work_text(v.work, p)).unwrap_or_default(),
        Field::CostVariance => var.map(|v| p.currency.format(v.cost)).unwrap_or_default(),
        Field::Earned(c) => sheet.earned_cell(Some(row), c),
        Field::Figure(f) => sheet.figure(Some(row), f),
        _ => return (String::new(), false),
    };
    let costed = field == Field::ActualCost && (t.is_complete() || p.options.actual_costs.by_hand);
    let estimated = matches!(field, Field::Focused | Field::Safe) && t.chain.buffer.is_none();
    (text, !summary && (typed_in(field) || costed || estimated))
}

/// The project summary task's text in `field`; empty where the project has none.
pub(crate) fn project_cell(p: &Project, d: &projectcraft_engine::model::TaskDates, field: Field) -> String {
    let days = |m: i64| duration_text(m, DurationUnit::Days, &p.options);
    let work = |m: i64| duration_text(m, p.options.work_unit, &p.options);
    let day = |m: Option<Moment>| m.map_or_else(|| tl!("NA").to_owned(), |m| m.date.to_string());
    match field {
        Field::Name => p.name.clone(),
        Field::Duration => days(d.actual_duration.saturating_add(d.remaining_duration)),
        Field::Start => d.start.to_string(),
        Field::Finish => d.finish.to_string(),
        Field::Work => work(d.amounts.work),
        Field::Cost => p.currency.format(d.amounts.cost),
        Field::ActualStart => day(d.actual_start),
        Field::ActualFinish => day(d.actual_finish),
        Field::PercentComplete => format!("{}%", d.percent_complete),
        Field::ActualDuration => days(d.actual_duration),
        Field::RemainingDuration => days(d.remaining_duration),
        Field::ActualCost => p.currency.format(d.amounts.actual_cost),
        Field::ActualWork => work(d.amounts.actual_work),
        _ => String::new(),
    }
}

/// Whether a tracking column takes typing (on a task that isn't a summary).
fn typed_in(field: Field) -> bool {
    matches!(
        field,
        Field::ActualStart | Field::ActualFinish | Field::PercentComplete | Field::ActualDuration | Field::RemainingDuration | Field::Milestone
    )
}

/// Why a tracking cell can't be typed in, for its tooltip.
pub(crate) fn read_only_reason(field: Field) -> Option<&'static str> {
    match field {
        Field::ActualWork => Some(tl!("Worked out from % complete")),
        Field::ActualCost => Some(tl!("Worked out until the task is complete, unless Project Options say you type actual costs")),
        Field::Focused | Field::Safe => Some(tl!("Tasks have them; summary tasks and buffers don't")),
        Field::Milestone => Some(tl!("A summary task is never a milestone")),
        Field::BaselineStart
        | Field::BaselineFinish
        | Field::StartVariance
        | Field::FinishVariance
        | Field::DurationVariance
        | Field::WorkVariance
        | Field::CostVariance => Some(tl!("From the baseline: Project › Set Baseline… saves one; blank without it")),
        Field::Earned(c) => Some(tl!(c.about())),
        Field::Figure(f) => Some(tl!(f.about())),
        f if typed_in(f) => Some(tl!("A summary task's progress is rolled up from its subtasks")),
        _ => None,
    }
}

/// Typed % complete: a whole number from 0 to 100, with or without `%`.
fn typed_percent(text: &str) -> Option<i64> {
    text.trim().trim_end_matches('%').trim().parse::<i64>().ok().filter(|n| (0..=100).contains(n))
}

/// Typed Milestone text: yes, no or auto (or the start of one), any case.
fn typed_mark(text: &str) -> Option<&'static str> {
    let t = text.trim().to_lowercase();
    if !t.is_empty() && "auto".starts_with(&t) {
        return Some("auto");
    }
    typed_yes_no(&t).map(|on| if on { "yes" } else { "no" })
}

/// The command typing `text` into a tracking cell runs, or what to tell the owner instead.
/// Actual dates and durations go as typed: the command reads them and says what it can't.
fn typed(field: Field, id: TaskId, text: &str) -> Result<(&'static str, serde_json::Value), &'static str> {
    let text = text.trim();
    let key = match field {
        Field::PercentComplete => {
            let n = typed_percent(text).ok_or(tl!("Type a % complete from 0 to 100."))?;
            return Ok(("task.setProgress", json!({"id": id.0, "percent": n})));
        }
        Field::Milestone => {
            let value = typed_mark(text).ok_or(tl!("Type Yes, No or Auto."))?;
            return Ok(("task.setMilestone", json!({"id": id.0, "value": value})));
        }
        // No actual start: no progress, as % complete 0.
        Field::ActualStart if text.is_empty() || text.eq_ignore_ascii_case("NA") => {
            return Ok(("task.setProgress", json!({"id": id.0, "percent": 0})));
        }
        Field::ActualStart => "actualStart",
        Field::ActualFinish if text.is_empty() || text.eq_ignore_ascii_case("NA") => {
            return Err(tl!("To take the actual finish away, type a % complete below 100."));
        }
        Field::ActualFinish => "actualFinish",
        Field::ActualDuration => "actualDuration",
        Field::Focused => return Ok(("task.setEstimates", json!({"id": id.0, "focused": text}))),
        Field::Safe => return Ok(("task.setEstimates", json!({"id": id.0, "safe": text}))),
        Field::RemainingDuration => "remainingDuration",
        _ => return Err(""),
    };
    Ok(("task.setProgress", json!({"id": id.0, key: text})))
}

/// Task Information's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum InfoTab {
    #[default]
    General,
    Predecessors,
    Resources,
    Advanced,
    Notes,
    Custom,
}

/// The Task Information dialog's own state: the task it shows, the tab, and General's fields as
/// typed (`None`: not editable, as a summary's duration).
pub(crate) struct InfoForm {
    pub task: TaskId,
    pub tab: InfoTab,
    pub general: Vec<(Field, Option<String>)>,
    /// Kept but not counted.
    pub inactive: bool,
    /// The task calendar, if any, and whether it is used alone, without the resources' own.
    pub calendar: (Option<CalendarId>, bool),
    /// Notes, hyperlink and WBS code (the outline number shown when there is none), as typed.
    pub details: Details,
    pub custom: crate::custom_fields::FieldRows,
    pub planned: crate::task_info::Planned,
}

/// General's editable fields, in order; each runs its command as the sheet's cell does.
const GENERAL: [(Field, &str); 6] = [
    (Field::Name, "Name"),
    (Field::Duration, "Duration"),
    (Field::Focused, "Focused Duration"),
    (Field::Safe, "Safe Duration"),
    (Field::PercentComplete, "% Complete"),
    (Field::Priority, "Priority"),
];

impl App {
    /// The columns of the table showing, left to right.
    pub(crate) fn fields(&self) -> Vec<Field> {
        fields(self.table, &self.session.project)
    }

    /// Switches the task sheet's table. An edit in progress is committed first, as its column may go.
    pub fn set_table(&mut self, table: Table) {
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        self.table = table;
    }

    /// The table showing.
    pub fn table(&self) -> Table {
        self.table
    }

    /// Issues the command for a tracking cell's new text.
    pub(crate) fn commit_tracking(&mut self, id: TaskId, field: Field, text: &str) {
        match typed(field, id, text) {
            Ok((cmd, params)) => {
                self.run(cmd, params);
            }
            Err(why) => self.status = why.to_owned(),
        }
    }

    /// Opens Task Information on the focused row.
    pub fn open_task_information(&mut self) {
        if let Some(task) = self.sel.cursor {
            if let Some((id, field, text)) = self.editing.take() {
                self.commit(id, field, text);
            }
            let general = GENERAL.iter().map(|(f, _)| (*f, self.cell_text(task, *f))).collect();
            let calendar = self.session.project.task(task).map_or((None, false), |t| (t.calendar, t.ignore_resource_calendar));
            let row = self.session.project.row_of(task).and_then(|r| r.checked_sub(1));
            let mut details = self.session.project.task(task).map(|t| t.details.clone()).unwrap_or_default();
            details.wbs = row.and_then(|r| self.session.project.wbs_codes().into_iter().nth(r)).unwrap_or_default();
            let inactive = self.is_inactive(task);
            let custom =
                crate::custom_fields::FieldRows::of_task(&self.session.project, self.session.schedule.as_ref().ok(), row.unwrap_or(usize::MAX));
            let Some(planned) = crate::task_info::Planned::of(&self.session.project, task) else { return };
            self.info = Some(InfoForm { planned, task, tab: InfoTab::General, general, inactive, calendar, details, custom });
            self.status.clear();
        }
    }

    /// Task Information. General: name, duration, % complete and priority, typed and run on OK
    /// (each changed field its own command and undo step, as typing it in the sheet; the first
    /// refused keeps the dialog open and says why), start and finish shown, never typed (dates
    /// come from the scheduler). Advanced: the Milestone mark, each choice runs
    /// `task.setMilestone` at once; a summary can't be marked. The task calendar is set on OK.
    pub(crate) fn task_information(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.info.take() else { return };
        let Ok(task) = self.session.project.task(form.task) else { return };
        let t = Tokens::get(ctx);
        let (name, mark, row) = (task.name.clone(), task.milestone, self.session.project.row_of(form.task));
        let fixed = task.task_type == projectcraft_engine::model::TaskType::FixedDuration;
        let summary = row.is_some_and(|r| projectcraft_engine::model::Outline::of(&self.session.project).is_summary(r.saturating_sub(1)));
        let dates: Vec<(&str, String)> = row
            .map(|r| {
                let p = &self.session.project;
                let sched = self.session.schedule.as_ref().ok();
                let sheet = SheetText::new(p, sched);
                [(Field::Start, "Start"), (Field::Finish, "Finish")]
                    .into_iter()
                    .map(|(f, label)| (label, crate::shown_cell(&sheet, p, sched, r.saturating_sub(1), f).0))
                    .collect()
            })
            .unwrap_or_default();
        let mut chosen: Option<&str> = None;
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("task_information")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(tl!("Task Information"));
            ui.label(RichText::new(name.as_str()).strong());
            ui.horizontal(|ui| {
                ui.selectable_value(&mut form.tab, InfoTab::General, tl!("General"));
                ui.selectable_value(&mut form.tab, InfoTab::Predecessors, tl!("Predecessors"));
                ui.selectable_value(&mut form.tab, InfoTab::Resources, tl!("Resources"));
                ui.selectable_value(&mut form.tab, InfoTab::Advanced, tl!("Advanced"));
                ui.selectable_value(&mut form.tab, InfoTab::Notes, tl!("Notes"));
                ui.selectable_value(&mut form.tab, InfoTab::Custom, tl!("Custom Fields"));
            });
            ui.separator();
            if form.tab == InfoTab::Custom {
                form.custom.show(ui, &self.session.project, t.text_dim);
            } else if form.tab == InfoTab::Predecessors {
                form.planned.predecessors(ui, &self.session.project, t.text_dim);
            } else if form.tab == InfoTab::Resources {
                let (p, s) = (&self.session.project, self.session.schedule.as_ref().ok());
                let cost = |r| s.and_then(|s| s.assignment_amounts.get(&(form.task, r))).map_or_else(String::new, |x| p.currency.format(x.cost));
                form.planned.resources(ui, p, cost, t.text_dim);
            } else if form.tab == InfoTab::Notes {
                let label = ui.label(tl!("Notes"));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut form.details.notes).desired_rows(8).desired_width(f32::INFINITY)).labelled_by(label.id);
                });
                ui.add_space(6.0);
                link_fields(ui, &mut form.details.hyperlink, t.text_dim);
            } else if form.tab == InfoTab::Advanced {
                form.planned.advanced(ui, summary);
                ui.separator();
                ui.label(tl!("Milestone"));
                ui.add_enabled_ui(!summary, |ui| {
                    for (value, now, label) in [
                        ("auto", mark.is_none(), "Automatic: a milestone when its duration is 0"),
                        ("yes", mark == Some(true), "Yes: shown as a milestone whatever its duration"),
                        ("no", mark == Some(false), "No: shown as a task, even with no duration"),
                    ] {
                        if ui.radio(now, tl!(label)).clicked() && !now {
                            chosen = Some(value);
                        }
                    }
                });
                if summary {
                    ui.label(RichText::new(tl!("A summary task is never a milestone")).color(t.text_dim));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let label = ui.label(tl!("Calendar"));
                    let names: Vec<(CalendarId, &str)> = self.session.project.calendar_names().collect();
                    let shown = form.calendar.0.and_then(|c| names.iter().find(|(id, _)| *id == c)).map_or(tl!("None"), |(_, n)| *n);
                    egui::ComboBox::from_id_salt("task_calendar")
                        .selected_text(shown)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut form.calendar.0, None, tl!("None"));
                            for (id, name) in names {
                                ui.selectable_value(&mut form.calendar.0, Some(id), name);
                            }
                        })
                        .response
                        .labelled_by(label.id);
                });
                ui.add_enabled_ui(form.calendar.0.is_some(), |ui| {
                    ui.checkbox(&mut form.calendar.1, tl!("Scheduling ignores resource calendars"));
                });
                ui.horizontal(|ui| {
                    let label = ui.label(tl!("WBS code"));
                    ui.add(egui::TextEdit::singleline(&mut form.details.wbs).desired_width(160.0)).labelled_by(label.id);
                    ui.label(RichText::new(tl!("blank: the outline number")).color(t.text_dim));
                });
                ui.horizontal(|ui| {
                    let label = ui.label(tl!("Fixed cost accrues"));
                    let now = &mut form.details.fixed_cost_accrual;
                    egui::ComboBox::from_id_salt("fixed_cost_accrual")
                        .selected_text(tl!(now.name()))
                        .show_ui(ui, |ui| {
                            for a in AccrueAt::ALL {
                                ui.selectable_value(now, a, tl!(a.name()));
                            }
                        })
                        .response
                        .labelled_by(label.id)
                        .on_hover_text(tl!("When the task's fixed cost counts as spent"));
                });
                ui.checkbox(&mut form.details.hide_bar, tl!("Hide bar")).on_hover_text(tl!("Leaves it out of the Gantt Chart and the Calendar"));
                let (split, single) = (&mut form.details.no_level_split, &mut form.details.no_level_assignments);
                for (off, able, text) in [(split, true, tl!("Leveling can split")), (single, !fixed, tl!("Level assignments one by one"))] {
                    let mut on = able && !*off;
                    if ui.add_enabled(able, egui::Checkbox::new(&mut on, text)).changed() {
                        *off = !on;
                    }
                }
                ui.horizontal(|ui| {
                    let label = ui.label(tl!("Physical % complete"));
                    let by = &mut form.details.earned_by;
                    ui.add(egui::DragValue::new(&mut by.percent).range(0..=100).suffix("%")).labelled_by(label.id);
                    ui.checkbox(&mut by.physical, tl!("Use it for earned value"))
                        .on_hover_text(tl!("How much of the work is really there, in place of % complete"));
                });
            } else {
                egui::Grid::new("task_information_general").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    for ((_, label), (field, text)) in GENERAL.iter().zip(form.general.iter_mut()) {
                        if text.is_none() && matches!(field, Field::Focused | Field::Safe) {
                            continue;
                        }
                        let l = ui.label(tl!(label));
                        match text {
                            Some(text) => {
                                ui.add(egui::TextEdit::singleline(text).desired_width(220.0)).labelled_by(l.id);
                            }
                            None => {
                                ui.label(RichText::new(tl!("Rolled up from its subtasks")).color(t.text_dim));
                            }
                        }
                        ui.end_row();
                    }
                    let l = ui.label(tl!("Contact"));
                    ui.add(egui::TextEdit::singleline(&mut form.details.contact).desired_width(220.0)).labelled_by(l.id);
                    ui.end_row();
                    for (label, text) in &dates {
                        let l = ui.label(tl!(label));
                        ui.label(text.as_str()).labelled_by(l.id);
                        ui.end_row();
                    }
                });
                form.planned.general(ui);
                ui.checkbox(&mut form.inactive, tl!("Inactive"))
                    .on_hover_text(tl!("Kept in the plan but not counted: the tasks after it follow what it follows, and it adds no work or cost"));
                ui.label(RichText::new(tl!("Dates come from the schedule: set them with links, constraints or actual dates")).color(t.text_dim));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if let Some(value) = chosen {
            self.run("task.setMilestone", json!({"id": form.task.0, "value": value}));
        }
        if cancel || modal.should_close() {
            return;
        }
        if ok {
            self.status.clear();
            // Together, as each is checked against the other.
            let mut estimates = json!({"id": form.task.0});
            for (field, key) in [(Field::Focused, "focused"), (Field::Safe, "safe")] {
                let typed = form.general.iter().find(|(f, _)| *f == field).and_then(|(_, t)| t.as_deref());
                if let Some(text) = typed.filter(|t| self.cell_text(form.task, field).as_deref() != Some(*t)) {
                    estimates[key] = json!(text.trim());
                }
            }
            for (field, text) in form.general.iter().filter(|(f, _)| !matches!(f, Field::Focused | Field::Safe)) {
                if let Some(text) = text {
                    self.commit(form.task, *field, text.clone());
                    if !self.status.is_empty() {
                        break;
                    }
                }
            }
            // After the rest: with the critical chain on they set the duration too.
            if self.status.is_empty() && estimates.as_object().is_some_and(|e| e.len() > 1) {
                self.run("task.setEstimates", estimates);
            }
            if self.status.is_empty() {
                self.plan_task(form.task, &form.planned);
            }
            let id = form.task.0;
            if self.status.is_empty() && self.is_inactive(form.task) != form.inactive {
                self.run("task.setActive", json!({"ids": [id], "active": !form.inactive}));
            }
            if self.status.is_empty()
                && let Ok(had) = self.session.project.task(form.task).map(|t| t.details.clone())
            {
                let (d, link) = (&form.details, &form.details.hyperlink);
                let shown = self.session.project.row_of(form.task).and_then(|r| self.session.project.wbs_codes().into_iter().nth(r.checked_sub(1)?));
                let mut changes = Vec::new();
                if d.notes != had.notes {
                    changes.push(("task.setNotes", json!({"id": id, "notes": d.notes})));
                }
                if *link != had.hyperlink {
                    let params = json!({"id": id, "address": link.address, "display": link.text, "subAddress": link.sub_address});
                    changes.push(("task.setHyperlink", params));
                }
                if (&d.contact, d.hide_bar, d.fixed_cost_accrual) != (&had.contact, had.hide_bar, had.fixed_cost_accrual) {
                    let params = json!({"ids": [id], "contact": d.contact, "hideBar": d.hide_bar, "fixedCostAccrual": d.fixed_cost_accrual.name()});
                    changes.push(("task.setDetails", params));
                }
                if (d.no_level_split, d.no_level_assignments) != (had.no_level_split, had.no_level_assignments) {
                    let params = json!({"ids": [id], "levelingCanSplit": !d.no_level_split, "levelAssignments": !d.no_level_assignments});
                    changes.push(("task.setDetails", params));
                }
                if d.earned_by != had.earned_by {
                    let by = d.earned_by;
                    changes.push(("task.setEarnedValue", json!({"ids": [id], "physicalPercent": by.percent, "byPhysicalPercent": by.physical})));
                }
                if shown.as_ref() != Some(&d.wbs) {
                    changes.push(("task.setWbs", json!({"id": id, "code": d.wbs})));
                }
                changes.extend(form.custom.changes().map(|(f, v)| ("task.setField", json!({"ids": [id], "field": f.name(), "value": v}))));
                for (cmd, params) in changes {
                    if !self.run(cmd, params) {
                        break;
                    }
                }
            }
            let (calendar, ignore) = (form.calendar.0, form.calendar.0.is_some() && form.calendar.1);
            let set = self.session.project.task(form.task).map(|t| (t.calendar, t.ignore_resource_calendar));
            if self.status.is_empty() && set.is_ok_and(|now| now != (calendar, ignore)) {
                let mut params = json!({"id": form.task.0, "ignoreResourceCalendars": ignore});
                if let Some(c) = calendar {
                    params["calendar"] = json!(c.0);
                }
                if self.run("task.setCalendar", params) {
                    self.status = crate::common_time_notice(&self.session.project).unwrap_or_default();
                    return;
                }
            }
            if self.status.is_empty() {
                return;
            }
        }
        self.info = Some(form);
    }
}

/// Set Baseline or Clear Baseline's own state: the slot, whether only the selected tasks, and
/// (Set Baseline) whether the owner is being asked before a used slot is overwritten.
pub(crate) struct BaselineForm {
    pub clear: bool,
    pub slot: u8,
    pub selected: bool,
    pub confirm: bool,
}

/// Update Project's own state: whether only the selected tasks.
pub(crate) struct UpdateForm {
    pub selected: bool,
    pub how: UpdateHow,
    /// Keep a progress record too.
    pub record: bool,
    /// Asking whether to replace the one there is.
    pub asked: Option<std::sync::Arc<projectcraft_engine::model::ProgressRecord>>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum UpdateHow {
    Progress,
    /// Only tasks finished by then.
    Whole,
    /// Unfinished work starts after the status date.
    Reschedule,
}

/// A hyperlink's three fields, and the link itself when it is safe to open.
pub(crate) fn link_fields(ui: &mut egui::Ui, link: &mut projectcraft_engine::model::Hyperlink, dim: crate::theme::Colour) {
    egui::Grid::new("link_fields").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
        for (label, text) in [("Hyperlink address", &mut link.address), ("Place in it", &mut link.sub_address), ("Text to show", &mut link.text)] {
            let l = ui.label(tl!(label));
            ui.add(egui::TextEdit::singleline(text).desired_width(230.0)).labelled_by(l.id);
            ui.end_row();
        }
    });
    if let Some(url) = link.url() {
        ui.hyperlink_to(if link.text.is_empty() { &link.address } else { &link.text }, &url).on_hover_text(&url);
    } else if !link.address.is_empty() {
        ui.label(RichText::new(tl!("Only web and e-mail addresses open from here")).color(dim));
    }
}

/// The Move Project dialog's own state: the new date, and whether deadlines move too.
pub(crate) struct MoveForm {
    pub date: jiff::civil::Date,
    pub deadlines: bool,
}

/// The Split Task dialog's own state: the task, and the days its work stops and resumes.
pub(crate) struct SplitForm {
    pub task: TaskId,
    pub stop: jiff::civil::Date,
    pub resume: jiff::civil::Date,
}

/// The Project Information dialog's own state: which end it is scheduled from, and that date.
pub(crate) struct ProjectDatesForm {
    pub from_finish: bool,
    pub date: jiff::civil::Date,
}

/// The Status Date dialog's own state: the date picked.
pub(crate) struct StatusForm {
    pub date: jiff::civil::Date,
}

/// `d` for the date picker (its first day if out of the picker's range, which never happens for a
/// date the model holds).
pub(crate) fn to_picker(d: Date) -> jiff::civil::Date {
    let (y, m, day) = d.ymd();
    let ymd = i16::try_from(y).ok().zip(i8::try_from(m).ok()).zip(i8::try_from(day).ok());
    ymd.and_then(|((y, m), day)| jiff::civil::Date::new(y, m, day).ok()).unwrap_or_default()
}

/// The date picked, as the model's date; `None` outside its range.
pub(crate) fn from_picker(d: jiff::civil::Date) -> Option<Date> {
    Date::from_ymd(d.year().into(), u32::try_from(d.month()).ok()?, u32::try_from(d.day()).ok()?)
}

/// A baseline slot's name: Baseline, Baseline 1 … Baseline 10.
pub(crate) fn slot_name(slot: u8) -> String {
    if slot == 0 { tl!("Baseline").to_owned() } else { i18n::fmt(tl!("Baseline {n}"), &[("n", &slot.to_string())]) }
}

/// A slot as the picker lists it: its name and when it was saved, or that it is empty.
fn slot_text(p: &Project, slot: u8) -> String {
    let name = slot_name(slot);
    match p.baselines_saved.get(&slot) {
        Some(d) => i18n::fmt(tl!("{name} (last saved {date})"), &[("name", &name), ("date", &crate::dates::show(*d))]),
        None if p.baseline_used(slot, None) => i18n::fmt(tl!("{name} (saved)"), &[("name", &name)]),
        None => i18n::fmt(tl!("{name} (not set)"), &[("name", &name)]),
    }
}

/// "Entire project" or "Selected tasks", the second only with a selection.
pub(crate) fn scope_radios(ui: &mut egui::Ui, selected: &mut bool, any: bool) {
    if ui.radio(!*selected, tl!("Entire project")).clicked() {
        *selected = false;
    }
    if ui.add_enabled(any, egui::RadioButton::new(*selected, tl!("Selected tasks"))).clicked() {
        *selected = true;
    }
}

impl App {
    /// The selected rows' Unique IDs for a `tasks` param, when the scope is the selected tasks.
    pub(crate) fn scope(&self, selected: bool) -> Option<Vec<TaskId>> {
        selected.then(|| self.sel.ids(&self.order()))
    }

    /// Opens Set Baseline (`clear` false) or Clear Baseline on Baseline, for the whole project.
    pub fn open_baseline(&mut self, clear: bool) {
        self.commit_editing();
        self.baseline = Some(BaselineForm { clear, slot: 0, selected: false, confirm: false });
        self.status.clear();
    }

    /// Opens Update Project, for the whole project.
    pub fn open_update_project(&mut self) {
        self.commit_editing();
        self.update = Some(UpdateForm { selected: false, how: UpdateHow::Progress, record: false, asked: None });
        self.status.clear();
    }

    /// Opens Status Date on the project's status date, or today (the shell's clock) without one.
    pub fn open_status_date(&mut self) {
        self.commit_editing();
        let date = self.session.project.status_date.or(self.today).unwrap_or(self.session.project.start);
        self.status_date = Some(StatusForm { date: to_picker(date) });
        self.status.clear();
    }

    pub(crate) fn commit_editing(&mut self) {
        self.keep_report_draft();
        self.settle_added();
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        if let Some((id, field, text)) = self.resources.editing.take() {
            self.commit_resource(id, field, text);
        }
    }

    /// Set Baseline: a slot (each listed with when it was saved), the whole project or the
    /// selected tasks; `baseline.set` with today as when it was saved. A slot already holding a
    /// baseline for those tasks asks first. Clear Baseline: the same choices, `baseline.clear`.
    pub(crate) fn baseline_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.baseline.take() else { return };
        let t = Tokens::get(ctx);
        let any = self.sel.cursor.is_some();
        form.selected &= any;
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("baseline")).show(ctx, |ui| {
            ui.set_width(340.0);
            let p = &self.session.project;
            if form.confirm {
                ui.heading(tl!("Set Baseline"));
                let msg = i18n::fmt(tl!("{slot} is already saved. Overwrite it with the current schedule?"), &[("slot", &slot_name(form.slot))]);
                ui.label(msg);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ok = ui.button(tl!("Overwrite")).clicked();
                    cancel = ui.button(tl!("Cancel")).clicked();
                });
                return;
            }
            ui.heading(if form.clear { tl!("Clear Baseline") } else { tl!("Set Baseline") });
            ui.add_space(4.0);
            let combo = egui::ComboBox::from_id_salt("baseline_slot").selected_text(slot_text(p, form.slot)).width(300.0).show_ui(ui, |ui| {
                for slot in 0..projectcraft_engine::model::BASELINE_SLOTS {
                    ui.selectable_value(&mut form.slot, slot, slot_text(p, slot));
                }
            });
            combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl!("Baseline slot")));
            ui.add_space(4.0);
            ui.label(if form.clear { tl!("Clear for") } else { tl!("Save for") });
            scope_radios(ui, &mut form.selected, any);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        if ok {
            let tasks = self.scope(form.selected);
            let ids: Option<Vec<u32>> = tasks.as_ref().map(|v| v.iter().map(|t| t.0).collect());
            let mut params = json!({"slot": form.slot});
            if let Some(ids) = ids {
                params["tasks"] = json!(ids);
            }
            let ran = if form.clear {
                self.run("baseline.clear", params)
            } else if !form.confirm && self.session.project.baseline_used(form.slot, tasks.as_deref()) {
                form.confirm = true;
                false
            } else {
                if let Some(today) = self.today {
                    params["saved"] = json!(today.to_string());
                }
                form.confirm = false;
                self.run("baseline.set", params)
            };
            if ran {
                return;
            }
        }
        self.baseline = Some(form);
    }

    /// Update Project: shows the status date and runs `project.update` for the whole project or
    /// the selected tasks. Without a status date it says to set one, and offers Status Date….
    pub(crate) fn update_project_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.update.take() else { return };
        let t = Tokens::get(ctx);
        let any = self.sel.cursor.is_some();
        form.selected &= any;
        let status = self.session.project.status_date;
        let (mut ok, mut cancel, mut set_date, mut back) = (false, false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("update_project")).show(ctx, |ui| {
            ui.set_width(340.0);
            if let (Some(_), Some(d)) = (&form.asked, status) {
                (ok, back) = crate::records::ask_replace(ui, d);
                return;
            }
            ui.heading(tl!("Update Project"));
            ui.add_space(4.0);
            match status {
                Some(d) => {
                    ui.label(i18n::fmt(tl!("Update work as complete through {date}, the status date."), &[("date", &crate::dates::show(d))]));
                    ui.label(RichText::new(tl!("Progress already entered is never lowered.")).color(t.text_dim));
                    ui.add_space(4.0);
                    ui.radio_value(&mut form.how, UpdateHow::Progress, tl!("Set 0% to 100% complete"));
                    ui.radio_value(&mut form.how, UpdateHow::Whole, tl!("Set 0% or 100% complete only"));
                    ui.radio_value(&mut form.how, UpdateHow::Reschedule, tl!("Reschedule uncompleted work to start after it"));
                    ui.add_space(4.0);
                    scope_radios(ui, &mut form.selected, any);
                    ui.add_space(4.0);
                    let on = form.how != UpdateHow::Reschedule;
                    ui.add_enabled(on, egui::Checkbox::new(&mut form.record, tl!("Record progress for this status date")));
                }
                None => {
                    ui.label(tl!("There is no status date to update the project to. Set one first."));
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if status.is_some() {
                    ok = ui.button(tl!("OK")).clicked();
                } else {
                    set_date = ui.button(tl!("Status Date…")).clicked();
                }
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if set_date {
            self.open_status_date();
            return;
        }
        if cancel || modal.should_close() {
            return;
        }
        if back {
            form.asked = None;
        }
        let record = form.record && form.how != UpdateHow::Reschedule;
        // The record there is: asked about, and again when it isn't the one asked about.
        let there = status.filter(|_| record).and_then(|d| crate::records::record_of(&self.session.project, d));
        if ok && there.is_some() && form.asked != there {
            form.asked = there;
        } else if ok {
            form.asked = None;
            let mut params = json!({});
            if record {
                params["record"] = json!(true);
            }
            if let Some(ids) = self.scope(form.selected) {
                params["tasks"] = json!(ids.iter().map(|t| t.0).collect::<Vec<_>>());
            }
            match (form.how, status) {
                (UpdateHow::Whole, _) => params["wholeOnly"] = json!(true),
                (UpdateHow::Reschedule, Some(d)) => params["rescheduleAfter"] = json!(d.to_string()),
                _ => {}
            }
            if self.run("project.update", params) {
                return;
            }
        }
        self.update = Some(form);
    }

    /// Status Date: the date progress is reported as of, picked (it starts at the status date, or
    /// today); OK runs `project.setStatusDate`, No Status Date clears it.
    /// Opens Move Project on the date the project is scheduled from.
    pub fn open_move_project(&mut self) {
        self.commit_editing();
        let p = &self.session.project;
        self.move_project = Some(MoveForm { date: to_picker(p.finish.unwrap_or(p.start)), deadlines: true });
        self.status.clear();
    }

    /// Move Project: the new date, and whether deadlines go with it.
    pub(crate) fn move_project_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.move_project.take() else { return };
        let t = Tokens::get(ctx);
        let p = &self.session.project;
        let (from, label) = p.finish.map_or((p.start, tl!("New start date")), |f| (f, tl!("New finish date")));
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("move_project")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(tl!("Move Project"));
            ui.label(RichText::new(format!("{} {from}", tl!("Now:"))).color(t.text_dim));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = ui.label(label);
                let picker = egui_extras::DatePickerButton::new(&mut form.date)
                    .id_salt("move_project_date")
                    .calendar_week(false)
                    .highlight_weekends(false)
                    .format(crate::dates::pattern());
                ui.add(picker).labelled_by(label.id);
            });
            ui.checkbox(&mut form.deadlines, tl!("Move deadlines"));
            ui.label(RichText::new(tl!("Constraint dates and manually scheduled dates move too; actual dates and baselines stay")).color(t.text_dim));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        if ok {
            match from_picker(form.date) {
                Some(d) => {
                    if self.run("project.move", json!({"date": d.to_string(), "deadlines": form.deadlines})) {
                        return;
                    }
                }
                None => self.status = tl!("Pick a date from year 1 to 9999.").to_owned(),
            }
        }
        self.move_project = Some(form);
    }

    /// Opens Split Task on the focused row, with its second day to stop on.
    pub fn open_split(&mut self) {
        self.commit_editing();
        let Some(task) = self.sel.cursor else { return };
        let start = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&task)).map_or(self.session.project.start, |d| d.start);
        let day = |n: i64| to_picker(start.add_days(n).unwrap_or(start));
        self.split = Some(SplitForm { task, stop: day(1), resume: day(2) });
        self.status.clear();
    }

    /// Split Task: the day the work stops and the day it goes on.
    pub(crate) fn split_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.split.take() else { return };
        let Ok(name) = self.session.project.task(form.task).map(|t| t.name.clone()) else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("split_task")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(tl!("Split Task"));
            ui.label(RichText::new(name.as_str()).color(t.text_dim));
            ui.add_space(4.0);
            egui::Grid::new("split_task_days").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                for (label, id, date) in [("Work stops on", "split_stop", &mut form.stop), ("Work resumes on", "split_resume", &mut form.resume)] {
                    let label = ui.label(tl!(label));
                    let picker = egui_extras::DatePickerButton::new(date)
                        .id_salt(id)
                        .calendar_week(false)
                        .highlight_weekends(false)
                        .format(crate::dates::pattern());
                    ui.add(picker).labelled_by(label.id);
                    ui.end_row();
                }
            });
            ui.label(RichText::new(tl!("Each from the start of the working day; the work and its cost don't change")).color(t.text_dim));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        if ok {
            match (from_picker(form.stop), from_picker(form.resume)) {
                (Some(stop), Some(resume)) => {
                    if self.run("task.split", json!({"id": form.task.0, "stop": stop.to_string(), "resume": resume.to_string()})) {
                        return;
                    }
                }
                _ => self.status = tl!("Pick a date from year 1 to 9999.").to_owned(),
            }
        }
        self.split = Some(form);
    }

    /// Opens Project Information on the project's start, or the finish it is scheduled from.
    pub fn open_project_dates(&mut self) {
        self.commit_editing();
        let p = &self.session.project;
        self.project_dates = Some(ProjectDatesForm { from_finish: p.finish.is_some(), date: to_picker(p.finish.unwrap_or(p.start)) });
        self.status.clear();
    }

    /// Project Information: which end the project is scheduled from, and that date.
    pub(crate) fn project_dates_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.project_dates.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("project_dates")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(tl!("Project Information"));
            ui.add_space(4.0);
            ui.label(tl!("Schedule from"));
            let now = self.session.schedule.as_ref().map_or(self.session.project.start, |s| s.finish);
            if ui.radio(!form.from_finish, tl!("Project start date: tasks begin as soon as possible")).clicked() && form.from_finish {
                form = ProjectDatesForm { from_finish: false, date: to_picker(self.session.project.start) };
            }
            if ui.radio(form.from_finish, tl!("Project finish date: tasks begin as late as possible")).clicked() && !form.from_finish {
                form = ProjectDatesForm { from_finish: true, date: to_picker(now) };
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = ui.label(if form.from_finish { tl!("Finish date") } else { tl!("Start date") });
                let picker = egui_extras::DatePickerButton::new(&mut form.date)
                    .id_salt("project_date_picker")
                    .calendar_week(false)
                    .highlight_weekends(false)
                    .format(crate::dates::pattern());
                ui.add(picker).labelled_by(label.id);
            });
            if let Some(plan) = self.session.project.chain_plan() {
                ui.add_space(4.0);
                for (name, day) in [(tl!("Focused finish"), plan.focused.date), (tl!("Committed finish"), plan.committed.date)] {
                    ui.label(format!("{name}: {}", crate::dates::show(day)));
                }
                ui.label(RichText::new(tl!("As the critical chain was planned: with no buffer, and with the project buffer")).color(t.text_dim));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        if ok {
            match from_picker(form.date) {
                Some(d) => {
                    let cmd = if form.from_finish { "project.setFinish" } else { "project.setStart" };
                    if self.run(cmd, json!({"date": d.to_string()})) {
                        return;
                    }
                }
                None => self.status = tl!("Pick a date from year 1 to 9999.").to_owned(),
            }
        }
        self.project_dates = Some(form);
    }

    /// Project Properties: what the plan says about itself. OK runs `project.setProperties`.
    pub(crate) fn properties_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.properties.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("project_properties")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tl!("Project Properties"));
            ui.label(RichText::new(tl!("Kept with the plan; a header or footer can show the author, manager and company")).color(t.text_dim));
            ui.add_space(4.0);
            egui::Grid::new("project_properties").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                for (name, text) in form.parts() {
                    let label = ui.label(tl!(name));
                    ui.add(egui::TextEdit::singleline(text).desired_width(270.0)).labelled_by(label.id);
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        if ok {
            let params: serde_json::Map<_, _> = form.parts().into_iter().map(|(n, text)| (n.to_lowercase(), json!(text))).collect();
            if form == self.session.project.properties || self.run("project.setProperties", params.into()) {
                return;
            }
        }
        self.properties = Some(form);
    }

    pub(crate) fn status_date_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.status_date.take() else { return };
        let t = Tokens::get(ctx);
        let today = self.today;
        let (mut ok, mut none, mut cancel) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("status_date")).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.heading(tl!("Status Date"));
            ui.label(RichText::new(tl!("The date progress is reported as of; saved with the project")).color(t.text_dim));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = ui.label(tl!("Status date"));
                let picker = egui_extras::DatePickerButton::new(&mut form.date)
                    .id_salt("status_date_picker")
                    .calendar_week(false)
                    .highlight_weekends(false)
                    .format(crate::dates::pattern());
                ui.add(picker).labelled_by(label.id);
                if let Some(d) = today
                    && ui.button(tl!("Today")).clicked()
                {
                    form.date = to_picker(d);
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                none = ui.button(tl!("No Status Date")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        let ran = if none {
            self.run("project.setStatusDate", json!({}))
        } else if ok {
            match from_picker(form.date) {
                Some(d) => self.run("project.setStatusDate", json!({"date": d.to_string()})),
                None => {
                    self.status = tl!("Pick a date from year 1 to 9999.").to_owned();
                    false
                }
            }
        } else {
            false
        };
        if !ran {
            self.status_date = Some(form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_tracking_text_becomes_its_command() {
        let id = TaskId(3);
        assert_eq!(typed(Field::PercentComplete, id, " 50% ").unwrap(), ("task.setProgress", json!({"id": 3, "percent": 50})));
        assert_eq!(typed(Field::PercentComplete, id, "100").unwrap().1["percent"], 100);
        assert!(typed(Field::PercentComplete, id, "101").is_err());
        assert!(typed(Field::PercentComplete, id, "half").is_err());
        assert_eq!(typed(Field::ActualStart, id, "2026-11-04").unwrap().1, json!({"id": 3, "actualStart": "2026-11-04"}));
        assert_eq!(typed(Field::ActualStart, id, "NA").unwrap().1, json!({"id": 3, "percent": 0}));
        assert!(typed(Field::ActualFinish, id, "").is_err());
        assert_eq!(typed(Field::RemainingDuration, id, "4d").unwrap().1, json!({"id": 3, "remainingDuration": "4d"}));
        assert_eq!(typed(Field::Milestone, id, "y").unwrap(), ("task.setMilestone", json!({"id": 3, "value": "yes"})));
        assert_eq!(typed(Field::Milestone, id, "No").unwrap().1["value"], "no");
        assert_eq!(typed(Field::Milestone, id, "AUTO").unwrap().1["value"], "auto");
        assert!(typed(Field::Milestone, id, "maybe").is_err());
    }
}
