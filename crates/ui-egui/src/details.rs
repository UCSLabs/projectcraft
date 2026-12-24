//! The details pane, as Microsoft Project's Details split: under the main view, the selected task
//! or, in a resource view, the selected resource as a form (each box one command, as typing in the
//! sheet is) with its assignments, whose units can be typed and which can be removed.

use egui::{RichText, Ui};
use projectcraft_engine::model::{Assignment, Driver, ResourceId, TaskId, Units};
use serde_json::json;

use crate::resource_sheet::{RField, cell_text};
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

/// The Resource Form's boxes, by line.
const RESOURCE_BOXES: [&[(RField, &str, f32)]; 2] = [
    &[
        (RField::Name, "Name", 260.0),
        (RField::Initials, "Initials", 50.0),
        (RField::Group, "Group", 120.0),
        (RField::BaseCalendar, "Base Calendar", 120.0),
    ],
    &[
        (RField::MaxUnits, "Max. Units", 60.0),
        (RField::StandardRate, "Std. Rate", 90.0),
        (RField::OvertimeRate, "Ovt. Rate", 90.0),
        (RField::CostPerUse, "Cost/Use", 90.0),
        (RField::AccrueAt, "Accrue At", 80.0),
    ],
];

/// A box being typed in, for the next frame.
#[derive(Clone, PartialEq)]
pub(crate) enum Typing {
    Resource(ResourceId, RField, String),
    Units(TaskId, ResourceId, String),
    Work(TaskId, ResourceId, String),
}

/// A form's box showing `now`, or what is being typed in it: the text so far, and whether it is
/// done with (`Some(true)`) or given up (`Some(false)`, by Escape).
fn text_box(
    ui: &mut Ui,
    now: String,
    typed: Option<String>,
    width: f32,
    salt: impl egui::AsIdSalt,
    labels: &[egui::Id],
) -> (String, bool, Option<bool>) {
    let mut text = typed.unwrap_or(now);
    let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(width).min_size(egui::Vec2::new(width, 0.0)).id_salt(salt));
    let r = labels.iter().fold(r, |r, label| r.labelled_by(*label));
    let left = r.lost_focus().then(|| !ui.input(|i| i.key_pressed(egui::Key::Escape)));
    (text, r.has_focus(), left)
}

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
        let elsewhere = |typing: &mut Typing| match typing {
            Typing::Resource(id, ..) => Some(*id) != resource,
            Typing::Units(t, r, _) | Typing::Work(t, r, _) => Some(*t) != task && Some(*r) != resource,
        };
        if let Some(typing) = self.typing.take_if(elsewhere) {
            self.commit_typing(typing);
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

    fn commit_typing(&mut self, typing: Typing) {
        match typing {
            Typing::Resource(id, field, text) => self.commit_resource(id, field, text),
            Typing::Units(task, resource, text) => {
                let p = &self.session.project;
                let now = p.assignments_of(task).find(|a| a.resource == resource).map(|a| p.units_text_full(a));
                if now.is_some_and(|now| now != text.trim()) {
                    self.run("assignment.setUnits", json!({"task": task.0, "resource": resource.0, "units": text.trim()}));
                }
            }
            Typing::Work(task, resource, text) => {
                let p = &self.session.project;
                let now = p.assignments_of(task).find(|a| a.resource == resource).map(|a| assign::assignment_work_text(p, a));
                if now.is_some_and(|now| now != text.trim()) {
                    self.run("assignment.setWork", json!({"task": task.0, "resource": resource.0, "work": text.trim()}));
                }
            }
        }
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
        let rows: Vec<(String, Assignment)> =
            p.assignments_of(id).map(|a| (p.resource(a.resource).map(|r| r.name.clone()).unwrap_or_default(), a.clone())).collect();
        self.why_there(ui, id);
        self.assignments(ui, tl!("Resource Name"), &rows);
        if let Some((field, text)) = done {
            self.commit(id, field, text);
        }
    }

    /// What sets the task's start, and what is wrong with where it is: Microsoft Project's Task Inspector.
    fn why_there(&mut self, ui: &mut Ui, id: TaskId) {
        let Some(d) = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id)).copied() else { return };
        let t = Tokens::get(ui.ctx());
        let (text, by) = match d.driver {
            Driver::Link(by) => (tl!("Its start is set by its link to"), Some(by)),
            Driver::ParentSummary(by) => (tl!("Its start is set by the links or constraint of its summary"), Some(by)),
            Driver::ProjectStart => (tl!("Its start is set by the start of the project"), None),
            Driver::Constraint => (tl!("Its start is set by its constraint"), None),
            Driver::LevelingDelay => (tl!("Its start is set by its leveling delay"), None),
            Driver::ActualStart => (tl!("It has started: its actual start is kept"), None),
            Driver::Manual => (tl!("It is manually scheduled: its dates are as typed"), None),
        };
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(text);
            if let Some(by) = by
                && let Ok(name) = self.session.project.task(by).map(|t| t.name.clone())
                && ui.link(name).on_hover_text(tl!("Go to that task")).clicked()
            {
                self.sel.select_only(by);
                self.reveal = Some(by);
            }
        });
        let over = self.session.usage().is_ok_and(|u| u.overallocated_tasks().contains(&id));
        for (wrong, text) in [
            (d.constraint_conflict, tl!("Its constraint goes against its links")),
            (d.deadline_missed, tl!("It finishes after its deadline")),
            (over, tl!("A resource on it has too much to do while it runs")),
        ] {
            if wrong {
                ui.label(RichText::new(text).color(t.warning));
            }
        }
    }

    fn resource_form(&mut self, ui: &mut Ui, id: ResourceId) {
        let Ok(r) = self.session.project.resource(id).cloned() else { return };
        ui.label(RichText::new(r.name.as_str()).strong());
        let mut done = None;
        for line in RESOURCE_BOXES {
            ui.horizontal(|ui| {
                for (field, label, width) in line {
                    let label = ui.label(tl!(*label));
                    // A box its type of resource has no use for.
                    let Some(now) = cell_text(&r, *field, &self.session.project) else {
                        ui.add_enabled(false, egui::TextEdit::singleline(&mut String::new()).desired_width(*width)).labelled_by(label.id);
                        continue;
                    };
                    let typed = match &self.typing {
                        Some(Typing::Resource(_, f, t)) if f == field => Some(t.clone()),
                        _ => None,
                    };
                    let (text, focused, left) = text_box(ui, now, typed, *width, ("resource_form", id.0, label.id), &[label.id]);
                    let typing = Typing::Resource(id, *field, text);
                    match left {
                        Some(keep) => {
                            self.typing = None;
                            done = keep.then_some(typing);
                        }
                        None if focused => self.typing = Some(typing),
                        None => {}
                    }
                }
            });
        }
        let p = &self.session.project;
        let mine = p.assignments.iter().filter(|a| a.resource == id);
        let rows: Vec<(String, Assignment)> = mine.map(|a| (p.task(a.task).map(|t| t.name.clone()).unwrap_or_default(), a.clone())).collect();
        self.assignments(ui, tl!("Task Name"), &rows);
        if let Some(typing) = done {
            self.commit_typing(typing);
        }
    }

    /// Assignments with their units, work, dates and cost, each named by `heading`'s side of it.
    fn assignments(&mut self, ui: &mut Ui, heading: &str, rows: &[(String, Assignment)]) {
        let t = Tokens::get(ui.ctx());
        ui.add_space(4.0);
        if rows.is_empty() {
            ui.label(RichText::new(tl!("No assignments")).color(t.text_dim));
            return;
        }
        let p = &self.session.project;
        let s = self.session.schedule.as_ref().ok();
        let (mut typing, mut done, mut remove) = (self.typing.clone(), None, None);
        egui::Grid::new("detail_assignments").striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
            for h in [heading, tl!("Units")] {
                ui.label(RichText::new(h).strong());
            }
            let work_head = ui.label(RichText::new(tl!("Work")).strong()).id;
            for h in [tl!("Start"), tl!("Finish"), tl!("Cost"), ""] {
                ui.label(RichText::new(h).strong());
            }
            ui.end_row();
            for (name, a) in rows {
                let own = s.and_then(|s| s.assignments.get(&(a.task, a.resource))).map(|(f, l)| (f.date, l.date));
                let dates = own.or_else(|| s.and_then(|s| s.tasks.get(&a.task)).map(|d| (d.start, d.finish)));
                let label = ui.label(name);
                let typed = match &typing {
                    Some(Typing::Units(t, r, text)) if (*t, *r) == (a.task, a.resource) => Some(text.clone()),
                    _ => None,
                };
                let (text, focused, left) = text_box(ui, p.units_text_full(a), typed, 110.0, ("units", a.task.0, a.resource.0), &[label.id]);
                let now = Typing::Units(a.task, a.resource, text);
                match left {
                    Some(keep) => {
                        typing = None;
                        done = keep.then_some(now);
                    }
                    None if focused => typing = Some(now),
                    None => {}
                }
                let work = assign::assignment_work_text(p, a);
                if matches!(a.units, Units::Work(_)) {
                    let typed = match &typing {
                        Some(Typing::Work(t, r, text)) if (*t, *r) == (a.task, a.resource) => Some(text.clone()),
                        _ => None,
                    };
                    let (text, focused, left) = text_box(ui, work, typed, 70.0, ("work", a.task.0, a.resource.0), &[label.id, work_head]);
                    let now = Typing::Work(a.task, a.resource, text);
                    match left {
                        Some(keep) => {
                            typing = None;
                            done = keep.then_some(now);
                        }
                        None if focused => typing = Some(now),
                        None => {}
                    }
                } else {
                    ui.label(work);
                }
                ui.label(dates.map_or_else(String::new, |d| crate::dates::show(d.0)));
                ui.label(dates.map_or_else(String::new, |d| crate::dates::show(d.1)));
                ui.label(p.currency.format(p.assignment_cost(a, s)));
                let button = ui.small_button(tl!("Remove"));
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{}: {name}", tl!("Remove"))));
                if button.clicked() {
                    remove = Some(json!({"task": a.task.0, "resource": a.resource.0}));
                }
                ui.end_row();
            }
        });
        self.typing = typing;
        if let Some(done) = done {
            self.commit_typing(done);
        }
        if let Some(params) = remove {
            self.run("assignment.remove", params);
        }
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
