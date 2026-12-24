//! Edit ▸ Find and Replace…, a window that stays open over the sheet, and Edit ▸ Go To….

use egui::{Key, KeyboardShortcut, Modifiers};
use projectcraft_engine::model::{CustomField, Date, FieldKind, FieldTable, Project, SheetText, TaskId, find_text};
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, Field, i18n, shown_cell};

pub(crate) const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
pub(crate) const GO_TO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::G);

/// Where to look.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Place {
    /// Any column showing.
    #[default]
    Any,
    Name,
    Resources,
    Notes,
    Custom(CustomField),
}

impl Place {
    /// The field `edit.replace` takes; none for a place that can't be replaced in.
    fn field(self) -> Option<&'static str> {
        match self {
            Place::Any => None,
            Place::Name => Some("Task Name"),
            Place::Resources => Some("Resource Names"),
            Place::Notes => Some("Notes"),
            Place::Custom(f) => Some(f.name()),
        }
    }

    fn name(self, p: &Project) -> String {
        match self {
            Place::Any => tl!("Any column").to_owned(),
            Place::Custom(f) => p.field_name(FieldTable::Task, f),
            _ => tl!(self.field().unwrap_or("")).to_owned(),
        }
    }

    /// Every place, with the text fields the plan uses.
    fn all(p: &Project) -> Vec<Place> {
        let used: std::collections::BTreeSet<CustomField> =
            p.tasks.iter().flat_map(|t| t.details.custom.keys()).filter(|f| f.kind() == FieldKind::Text).copied().collect();
        [Place::Any, Place::Name, Place::Resources, Place::Notes].into_iter().chain(used.into_iter().map(Place::Custom)).collect()
    }
}

#[derive(Default)]
pub(crate) struct FindForm {
    find: String,
    with: String,
    place: Place,
    case: bool,
    message: String,
    /// The next frame puts the keyboard in the Find box.
    focus: bool,
}

#[derive(Default)]
pub(crate) struct GoTo {
    text: String,
    error: String,
}

impl App {
    pub(crate) fn open_find(&mut self) {
        let mut form = self.find.take().unwrap_or_default();
        form.focus = true;
        self.find = Some(form);
    }

    pub(crate) fn open_go_to(&mut self) {
        self.go_to = Some(GoTo::default());
    }

    /// The shown tasks with a match, top to bottom, each with the column it is in.
    fn found(&self, form: &FindForm) -> Vec<(TaskId, Option<Field>)> {
        let (p, s) = (&self.session.project, self.session.schedule.as_ref().ok());
        let sheet = SheetText::new(p, s);
        let hit = |text: &str| !find_text(text, &form.find, form.case).is_empty();
        let fields = match form.place {
            Place::Any => self.fields(),
            Place::Name => vec![Field::Name],
            Place::Resources => vec![Field::Resources],
            Place::Custom(f) => vec![Field::Custom(f)],
            Place::Notes => Vec::new(),
        };
        let look = |row: usize| {
            let t = p.tasks.get(row)?;
            if form.place == Place::Notes {
                return hit(&t.details.notes).then_some((t.id, None));
            }
            fields.iter().find(|f| hit(&shown_cell(&sheet, p, s, row, **f).0)).map(|f| (t.id, Some(*f)))
        };
        self.session.rows().tasks().filter_map(look).collect()
    }

    /// Selects the next match under the focused row, or above it, round from the end.
    fn find_next(&mut self, form: &mut FindForm, back: bool) {
        let (found, order) = (self.found(form), self.order());
        let row = |id: TaskId| order.iter().position(|t| *t == id);
        let here = self.sel.cursor.and_then(row);
        let next = if back {
            found.iter().rev().find(|(id, _)| here.is_none_or(|h| row(*id).is_some_and(|r| r < h))).or(found.last())
        } else {
            found.iter().find(|(id, _)| here.is_none_or(|h| row(*id).is_some_and(|r| r > h))).or(found.first())
        };
        let Some((id, field)) = next.copied() else {
            form.message = tl!("Not found").to_owned();
            return;
        };
        let n = found.iter().position(|(t, _)| *t == id).map_or(0, |i| i + 1);
        form.message = i18n::fmt(tl!("{n} of {count}"), &[("n", &n.to_string()), ("count", &found.len().to_string())]);
        self.sel.select_only(id);
        // A column the table doesn't show leaves the cursor where it was.
        if let Some(f) = field.filter(|f| self.fields().contains(f)) {
            self.field = f;
        }
        self.reveal = Some(id);
    }

    fn replace(&mut self, form: &mut FindForm, all: bool) {
        let Some(field) = form.place.field() else { return };
        let found = self.found(form);
        let one = self.sel.cursor.filter(|c| found.iter().any(|(id, _)| id == c));
        // The first Replace goes to a match, so what is replaced is seen first.
        if !all && one.is_none() {
            return self.find_next(form, false);
        }
        // Only what the sheet shows: a filter keeps the rest as it is.
        let ids: Vec<u32> = if all { found.iter().map(|(id, _)| id.0).collect() } else { one.iter().map(|id| id.0).collect() };
        if ids.is_empty() {
            form.message = tl!("Not found").to_owned();
            return;
        }
        let params = json!({"ids": ids, "field": field, "find": form.find, "with": form.with, "matchCase": form.case});
        if !self.run("edit.replace", params) {
            form.message = std::mem::take(&mut self.status);
        } else if all {
            form.message = i18n::fmt(tl!("Replaced in {n} tasks"), &[("n", &ids.len().to_string())]);
        } else {
            self.find_next(form, false);
        }
    }

    pub(crate) fn find_window(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.find.take() else { return };
        let t = Tokens::get(ctx);
        let mut open = true;
        let (mut next, mut back, mut one, mut all) = (false, false, false, false);
        egui::Window::new(tl!("Find and Replace"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .anchor(egui::Align2::RIGHT_TOP, [-16.0, 70.0])
            .show(ctx, |ui| {
                egui::Grid::new("find").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    let label = ui.label(tl!("Find"));
                    let r = ui.add(egui::TextEdit::singleline(&mut form.find).desired_width(220.0)).labelled_by(label.id);
                    if std::mem::take(&mut form.focus) {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        next = true;
                        form.focus = true;
                    }
                    if r.changed() {
                        form.message.clear();
                    }
                    ui.end_row();
                    let label = ui.label(tl!("Replace with"));
                    ui.add(egui::TextEdit::singleline(&mut form.with).desired_width(220.0)).labelled_by(label.id);
                    ui.end_row();
                    let label = ui.label(tl!("Look in"));
                    let p = &self.session.project;
                    egui::ComboBox::from_id_salt("find_in")
                        .width(180.0)
                        .selected_text(form.place.name(p))
                        .show_ui(ui, |ui| {
                            for place in Place::all(p) {
                                ui.selectable_value(&mut form.place, place, place.name(p));
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    ui.end_row();
                });
                ui.checkbox(&mut form.case, tl!("Match case"));
                let some = !form.find.is_empty();
                let into = some && form.place.field().is_some();
                ui.horizontal(|ui| {
                    next |= ui.add_enabled(some, egui::Button::new(tl!("Find Next"))).clicked();
                    back = ui.add_enabled(some, egui::Button::new(tl!("Find Previous"))).clicked();
                });
                ui.horizontal(|ui| {
                    let why = tl!("Choose the column to replace in");
                    one = ui.add_enabled(into, egui::Button::new(tl!("Replace"))).on_disabled_hover_text(why).clicked();
                    all = ui.add_enabled(into, egui::Button::new(tl!("Replace All"))).on_disabled_hover_text(why).clicked();
                });
                ui.label(egui::RichText::new(&form.message).color(t.text_dim));
            });
        if (next || back) && !form.find.is_empty() {
            self.find_next(&mut form, back);
        } else if one || all {
            self.replace(&mut form, all);
        }
        if open && !ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.find = Some(form);
        }
    }

    pub(crate) fn go_to_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.go_to.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("go_to")).show(ctx, |ui| {
            ui.set_width(300.0);
            ui.heading(tl!("Go To"));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = ui.label(tl!("Task ID or date"));
                let r = ui.add(egui::TextEdit::singleline(&mut form.text).hint_text("12, 2026-11-30").desired_width(140.0)).labelled_by(label.id);
                if !r.lost_focus() {
                    r.request_focus();
                }
                ok = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            if !form.error.is_empty() {
                ui.label(egui::RichText::new(&form.error).color(t.warning));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ok |= ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
        });
        if ok {
            match self.go_to(&form.text) {
                Ok(()) => return,
                Err(e) => form.error = e,
            }
        } else if cancel || modal.should_close() {
            return;
        }
        self.go_to = Some(form);
    }

    /// Shows the next task whose resource is overallocated, by the day it first is; then round again.
    pub(crate) fn next_overallocation(&mut self) {
        let all = self.session.usage().map(projectcraft_engine::model::Usage::overallocations).unwrap_or_default();
        let shown = self.order();
        let mut all = all.into_iter().filter(|(_, t, _)| shown.contains(t)).peekable();
        let first = all.peek().copied();
        let Some(next) = all.find(|x| self.overbooked.is_none_or(|last| *x > last)).or(first) else {
            self.overbooked = None;
            self.status = tl!("No resource has too much to do").to_owned();
            return;
        };
        self.overbooked = Some(next);
        let (date, task, resource) = next;
        self.sel.select_only(task);
        (self.reveal, self.reveal_date) = (Some(task), Some(date));
        let name = self.session.project.resource(resource).map_or_else(|_| String::new(), |r| r.name.clone());
        self.status = i18n::fmt(tl!("{name} has too much to do from {date}"), &[("name", &name), ("date", &crate::dates::show(date))]);
    }

    /// Shows a task by its row's ID, or the chart at a date.
    pub(crate) fn go_to(&mut self, text: &str) -> Result<(), String> {
        let text = text.trim();
        if let Ok(row) = text.parse::<u32>() {
            let Some(id) = self.session.project.task_at_row(row) else {
                return Err(i18n::fmt(tl!("There is no task {id}"), &[("id", text)]));
            };
            if !self.order().contains(&id) {
                return Err(i18n::fmt(tl!("Task {id} is hidden by a filter or a folded summary"), &[("id", text)]));
            }
            self.sel.select_only(id);
            self.reveal = Some(id);
            return Ok(());
        }
        let date: Date = crate::dates::read(text)
            .ok_or_else(|| i18n::fmt(tl!("Type a task's ID, or a date as {example}"), &[("example", &crate::dates::hint())]))?;
        self.reveal_date = Some(date);
        Ok(())
    }
}
