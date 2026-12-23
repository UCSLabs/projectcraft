//! The details pane, as Microsoft Project's Details split: under the main view, the selected task
//! as a form (each box one command, as typing in the sheet is) with its assignments, or, in a
//! resource view, the selected resource's assignments.

use egui::{RichText, Ui};
use projectcraft_engine::model::{Assignment, ResourceId, TaskId};

use crate::theme::Tokens;
use crate::{App, Field, View, assign};

/// The form's boxes: label, field and width.
const BOXES: [(Field, &str, f32); 7] = [
    (Field::Name, "Name", 260.0),
    (Field::Duration, "Duration", 70.0),
    (Field::Start, "Start", 90.0),
    (Field::Finish, "Finish", 90.0),
    (Field::PercentComplete, "% Complete", 50.0),
    (Field::Preds, "Predecessors", 160.0),
    (Field::Resources, "Resource Names", 420.0),
];

impl App {
    pub(crate) fn details_pane(&mut self, ui: &mut Ui) {
        let resource = match self.view {
            View::ResourceSheet | View::ResourceUsage | View::TeamPlanner => self.resources.sel.cursor,
            View::ResourceGraph => self.graph_of,
            _ => None,
        };
        let task = self.sel.cursor.filter(|_| resource.is_none() && self.view != View::ResourceSheet);
        // Another task was picked while a box was being typed in: that edit first.
        if let Some((id, field, text)) = self.detail.take_if(|(id, _, _)| Some(*id) != task) {
            self.commit(id, field, text);
        }
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| match (task, resource) {
            (Some(id), _) => self.task_form(ui, id),
            (None, Some(id)) => self.resource_form(ui, id),
            (None, None) => {
                let t = Tokens::get(ui.ctx());
                ui.label(RichText::new(tl!("Select a task or a resource to see its details.")).color(t.text_dim));
            }
        });
    }

    fn task_form(&mut self, ui: &mut Ui, id: TaskId) {
        let Ok(task) = self.session.project.task(id) else { return };
        ui.label(RichText::new(task.name.clone()).strong());
        let mut done: Option<(Field, String)> = None;
        // Name to % complete on one line, the longer texts on the next.
        for line in [0..5, 5..BOXES.len()] {
            ui.horizontal(|ui| {
                for (field, label, width) in BOXES.get(line).unwrap_or_default() {
                    let label = ui.label(tl!(*label));
                    let Some(now) = self.cell_text(id, *field) else {
                        // Worked out from the subtasks.
                        ui.add_enabled(false, egui::TextEdit::singleline(&mut String::new()).desired_width(*width)).labelled_by(label.id);
                        continue;
                    };
                    let mut text = self.detail.as_ref().filter(|(_, f, _)| f == field).map_or(now, |(_, _, typed)| typed.clone());
                    let salt = ("details", id.0, *width as u32, label.id);
                    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(*width).id_salt(salt)).labelled_by(label.id);
                    if r.lost_focus() {
                        self.detail = None;
                        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            done = Some((*field, text));
                        }
                    } else if r.has_focus() {
                        self.detail = Some((id, *field, text));
                    }
                }
            });
        }
        let p = &self.session.project;
        let rows: Vec<(String, &Assignment)> =
            p.assignments_of(id).map(|a| (p.resource(a.resource).map(|r| r.name.clone()).unwrap_or_default(), a)).collect();
        self.assignments(ui, tl!("Resource Name"), &rows);
        if let Some((field, text)) = done {
            self.commit(id, field, text);
        }
    }

    fn resource_form(&self, ui: &mut Ui, id: ResourceId) {
        let p = &self.session.project;
        let Ok(r) = p.resource(id) else { return };
        ui.label(RichText::new(r.name.as_str()).strong());
        let mine = p.assignments.iter().filter(|a| a.resource == id);
        let rows: Vec<(String, &Assignment)> = mine.map(|a| (p.task(a.task).map(|t| t.name.clone()).unwrap_or_default(), a)).collect();
        self.assignments(ui, tl!("Task Name"), &rows);
    }

    /// Assignments with their units, work, dates and cost, each named by `heading`'s side of it.
    fn assignments(&self, ui: &mut Ui, heading: &str, rows: &[(String, &Assignment)]) {
        let t = Tokens::get(ui.ctx());
        ui.add_space(4.0);
        if rows.is_empty() {
            ui.label(RichText::new(tl!("No assignments")).color(t.text_dim));
            return;
        }
        let p = &self.session.project;
        let s = self.session.schedule.as_ref().ok();
        egui::Grid::new("detail_assignments").striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
            for h in [heading, tl!("Units"), tl!("Work"), tl!("Start"), tl!("Finish"), tl!("Cost")] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for (name, a) in rows {
                let own = s.and_then(|s| s.assignments.get(&(a.task, a.resource))).map(|(f, l)| (f.date, l.date));
                let dates = own.or_else(|| s.and_then(|s| s.tasks.get(&a.task)).map(|d| (d.start, d.finish)));
                ui.label(name);
                ui.label(p.units_text_full(a));
                ui.label(assign::assignment_work_text(p, a));
                ui.label(dates.map_or_else(String::new, |d| d.0.to_string()));
                ui.label(dates.map_or_else(String::new, |d| d.1.to_string()));
                ui.label(p.currency.format(p.assignment_cost(a, s)));
                ui.end_row();
            }
        });
    }

    /// Project ▸ Project Statistics: the whole project's dates, duration, work and cost, now,
    /// planned, done and to do.
    pub(crate) fn statistics_dialog(&mut self, ctx: &egui::Context) {
        if !self.statistics_open {
            return;
        }
        let t = Tokens::get(ctx);
        let modal = egui::Modal::new(egui::Id::unique("statistics")).show(ctx, |ui| {
            ui.heading(tl!("Project Statistics"));
            ui.label(RichText::new(self.session.project.name.as_str()).color(t.text_dim));
            ui.add_space(6.0);
            let stats = self.session.schedule.as_ref().ok().and_then(|s| self.session.project.statistics(s));
            let Some(stats) = stats else {
                ui.label(tl!("Nothing to add up yet: the plan has no tasks, or can't be scheduled."));
                return ui.button(tl!("Close")).clicked();
            };
            egui::Grid::new("statistics").striped(true).spacing([20.0, 6.0]).show(ui, |ui| {
                for h in ["", "Current", "Baseline", "Variance", "Actual", "Remaining"] {
                    ui.label(RichText::new(if h.is_empty() { h } else { tl!(h) }).strong());
                }
                ui.end_row();
                for (name, cells) in &stats.rows {
                    ui.label(RichText::new(tl!(*name)).strong());
                    for c in cells {
                        ui.label(c);
                    }
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.label(format!("{}: {}%   {}: {}%", tl!("Duration complete"), stats.duration_percent, tl!("Work complete"), stats.work_percent));
            ui.add_space(6.0);
            ui.button(tl!("Close")).clicked()
        });
        if modal.inner || modal.should_close() {
            self.statistics_open = false;
        }
    }
}
