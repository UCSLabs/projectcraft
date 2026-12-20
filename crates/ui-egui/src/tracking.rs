//! Tracking in the task sheet: the Entry, Tracking and Variance tables (View › Table), the
//! tracking cells and what typing in them runs, and Task Information's Milestone mark. Every
//! change is a command (`task.setProgress`, `task.setMilestone`), so each is one undo step and a
//! refused one changes nothing.

use egui::RichText;
use projectcraft_engine::model::{Columns, DurationUnit, Moment, Project, Schedule, SheetText, TaskId, duration_text};
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, Field, shown_fields, typed_yes_no};

/// The task sheet's table, as Microsoft Project's View › Tables: view state, not saved.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Table {
    /// The project's own columns (the Columns dialog chooses them).
    #[default]
    Entry,
    /// Progress: actual dates, % complete, actual and remaining duration, actual cost and work.
    Tracking,
    /// The current dates against Baseline, and the variances.
    Variance,
}

impl Table {
    pub const ALL: [Table; 3] = [Table::Entry, Table::Tracking, Table::Variance];

    pub fn label(self) -> &'static str {
        match self {
            Table::Entry => "Entry",
            Table::Tracking => "Tracking",
            Table::Variance => "Variance",
        }
    }

    /// Its columns, left to right; the cursor moves across these.
    pub(crate) fn fields(self, columns: &Columns) -> Vec<Field> {
        match self {
            Table::Entry => shown_fields(columns),
            Table::Tracking => vec![
                Field::Name,
                Field::ActualStart,
                Field::ActualFinish,
                Field::PercentComplete,
                Field::ActualDuration,
                Field::RemainingDuration,
                Field::ActualCost,
                Field::ActualWork,
                Field::Milestone,
            ],
            Table::Variance => vec![
                Field::Name,
                Field::Start,
                Field::Finish,
                Field::BaselineStart,
                Field::BaselineFinish,
                Field::StartVariance,
                Field::FinishVariance,
                Field::WorkVariance,
                Field::CostVariance,
            ],
        }
    }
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
    // As the Work column: hours.
    let work_text = |m: i64, p: &Project| duration_text(m, DurationUnit::Hours, &p.options);
    let text = match field {
        Field::ActualStart => day(d.map_or(t.actual_start, |d| d.actual_start)),
        Field::ActualFinish => day(d.map_or(t.actual_finish, |d| d.actual_finish)),
        Field::PercentComplete => format!("{}%", d.map_or(0, |d| d.percent_complete)),
        Field::ActualDuration => duration_text(d.map_or(t.actual_duration, |d| d.actual_duration), unit, &p.options),
        Field::RemainingDuration => duration_text(d.map_or(0, |d| d.remaining_duration), unit, &p.options),
        Field::ActualCost => p.currency.format(amounts.actual_cost),
        Field::ActualWork => work_text(amounts.actual_work, p),
        Field::Milestone => tl!(if !summary && t.milestone.unwrap_or(t.duration == 0) { "Yes" } else { "No" }).to_owned(),
        Field::BaselineStart => day(base.map(|b| b.start)),
        Field::BaselineFinish => day(base.map(|b| b.finish)),
        Field::StartVariance => var.map(|v| days(v.start)).unwrap_or_default(),
        Field::FinishVariance => var.map(|v| days(v.finish)).unwrap_or_default(),
        Field::WorkVariance => var.map(|v| work_text(v.work, p)).unwrap_or_default(),
        Field::CostVariance => var.map(|v| p.currency.format(v.cost)).unwrap_or_default(),
        _ => return (String::new(), false),
    };
    (text, !summary && typed_in(field))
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
        Field::ActualCost | Field::ActualWork => Some(tl!("Worked out from % complete and the resources' rates")),
        Field::Milestone => Some(tl!("A summary task is never a milestone")),
        Field::BaselineStart | Field::BaselineFinish | Field::StartVariance | Field::FinishVariance | Field::WorkVariance | Field::CostVariance => {
            Some(tl!("From the baseline: Project › Set Baseline… saves one; blank without it"))
        }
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
        Field::RemainingDuration => "remainingDuration",
        _ => return Err(""),
    };
    Ok(("task.setProgress", json!({"id": id.0, key: text})))
}

/// The Task Information dialog's own state: the task it shows.
pub(crate) struct InfoForm {
    pub task: TaskId,
}

impl App {
    /// The columns of the table showing, left to right.
    pub(crate) fn fields(&self) -> Vec<Field> {
        self.table.fields(&self.session.project.columns)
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
            self.info = Some(InfoForm { task });
            self.status.clear();
        }
    }

    /// Task Information: the task's name and its Milestone mark. Each choice runs
    /// `task.setMilestone` at once (one undo step); a summary can't be marked.
    pub(crate) fn task_information(&mut self, ctx: &egui::Context) {
        let Some(form) = self.info.take() else { return };
        let Ok(task) = self.session.project.task(form.task) else { return };
        let t = Tokens::get(ctx);
        let (name, mark, row) = (task.name.clone(), task.milestone, self.session.project.row_of(form.task));
        let summary = row.is_some_and(|r| projectcraft_engine::model::Outline::of(&self.session.project).is_summary(r.saturating_sub(1)));
        let mut chosen: Option<&str> = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("task_information")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(tl!("Task Information"));
            ui.label(RichText::new(name.as_str()).strong());
            ui.add_space(8.0);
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
            if ui.button(tl!("Close")).clicked() {
                close = true;
            }
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if let Some(value) = chosen {
            self.run("task.setMilestone", json!({"id": form.task.0, "value": value}));
        }
        if !(close || modal.should_close()) {
            self.info = Some(form);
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
