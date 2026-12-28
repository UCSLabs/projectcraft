//! Custom fields on screen: the Custom Fields tab of Task and Resource Information, and the Custom
//! Fields dialog (Project ▸ Custom Fields…), where each is given a name.

use egui::RichText;
use projectcraft_engine::model::{Assignment, CustomField, FORMULA_ERROR, FieldKind, FieldTable, FieldValues, Project, Rollup, Schedule};
use serde_json::json;
use std::collections::BTreeMap;

use crate::App;
use crate::field_list::ListForm;
use crate::formula::FormulaForm;
use crate::indicator::MarkForm;
use crate::theme::Tokens;

const NONE: &str = "";

/// The tab's fields with their values as typed: those with a value or a name, and any added.
pub(crate) struct FieldRows {
    table: FieldTable,
    had: Vec<(CustomField, String)>,
    rows: Vec<(CustomField, String)>,
    /// Those a summary task rolls up, which can't be typed in.
    rolled: Vec<CustomField>,
    /// Whether outline codes can be added.
    codes: bool,
    /// What an empty field shows: its task's value, rolled down.
    pub down: FieldValues,
}

/// A value as the tab and the sheet show it: a flag is always Yes or No.
fn text(p: &Project, values: &FieldValues, f: CustomField) -> String {
    values.get(&f).map_or_else(|| if f.kind() == FieldKind::Flag { "No" } else { NONE }.to_owned(), |v| crate::dates::field(f, p.field_text(v)))
}

/// A table's name, as commands take it.
pub(crate) fn whose(table: FieldTable) -> &'static str {
    if table == FieldTable::Task { "Task" } else { "Resource" }
}

/// A field's name, with its original one after it when it has another.
fn label(p: &Project, table: FieldTable, f: CustomField) -> String {
    let name = p.field_name(table, f);
    if name == f.name() { name } else { format!("{name} ({f})") }
}

impl FieldRows {
    pub fn new(p: &Project, table: FieldTable, values: &FieldValues) -> FieldRows {
        let named = |f: &CustomField| p.fields(table).contains_key(f);
        let rows: Vec<_> = CustomField::all().filter(|f| values.contains_key(f) || named(f)).map(|f| (f, text(p, values, f))).collect();
        FieldRows { table, had: rows.clone(), rows, rolled: Vec::new(), codes: true, down: FieldValues::new() }
    }

    /// The fields of the task in a row (0-based), a summary's roll-ups among them.
    pub fn of_task(p: &Project, schedule: Option<&Schedule>, row: usize) -> FieldRows {
        let none = FieldValues::new();
        let ready = schedule.and_then(|s| s.fields.clone());
        let shown = ready.unwrap_or_else(|| p.shown_fields(schedule));
        let own = p.tasks.get(row).map_or(&none, |t| &t.details.custom);
        let mut out = FieldRows::new(p, FieldTable::Task, shown.rows.get(&row).unwrap_or(own));
        let summary = projectcraft_engine::model::Outline::of(p).is_summary(row);
        out.rolled = p.task_fields.keys().copied().filter(|f| p.formula(*f).is_some() || (summary && p.rollup(*f).is_some())).collect();
        for (_, text) in out.rows.iter_mut().filter(|(f, _)| shown.errors.contains(&(row, *f))) {
            FORMULA_ERROR.clone_into(text);
        }
        out.had.clone_from(&out.rows);
        out
    }

    /// The tasks' fields an assignment has of its own; what formulas work out it can't.
    pub fn of_assignment(p: &Project, schedule: Option<&Schedule>, a: &Assignment) -> FieldRows {
        let mut out = FieldRows::new(p, FieldTable::Task, &a.custom);
        out.rows.retain(|(f, _)| f.kind() != FieldKind::OutlineCode && p.formula(*f).is_none());
        let none = Assignment { custom: FieldValues::new(), ..a.clone() };
        if let Some((row, t)) = p.tasks.iter().enumerate().find(|(_, t)| t.id == a.task) {
            let shown = schedule.and_then(|s| s.fields.clone()).unwrap_or_else(|| p.shown_fields(schedule));
            let task = shown.rows.get(&row).unwrap_or(&t.details.custom);
            out.down = task.keys().filter_map(|f| Some((*f, p.assignment_field(&none, *f, task)?.clone()))).collect();
        }
        out.had.clone_from(&out.rows);
        out.codes = false;
        out
    }

    /// The fields of a resource, what formulas work out among them.
    pub fn of_resource(p: &Project, schedule: Option<&Schedule>, row: usize) -> FieldRows {
        let none = FieldValues::new();
        let ready = schedule.and_then(|s| s.resource_fields.clone());
        let shown = ready.unwrap_or_else(|| p.shown_resource_fields(schedule));
        let own = p.resources.get(row).map_or(&none, |r| &r.details.custom);
        let mut out = FieldRows::new(p, FieldTable::Resource, shown.rows.get(&row).unwrap_or(own));
        out.rolled = p.resource_fields.keys().copied().filter(|f| p.formula_in(FieldTable::Resource, *f).is_some()).collect();
        for (_, text) in out.rows.iter_mut().filter(|(f, _)| shown.errors.contains(&(row, *f))) {
            FORMULA_ERROR.clone_into(text);
        }
        out.had.clone_from(&out.rows);
        out
    }

    pub fn show(&mut self, ui: &mut egui::Ui, p: &Project, dim: crate::theme::Colour) {
        if self.rows.is_empty() {
            ui.label(RichText::new(tl!("No custom field has a name or a value here yet")).color(dim));
        }
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            egui::Grid::new("custom_field_values").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                for (f, value) in &mut self.rows {
                    let l = ui.label(label(p, self.table, *f));
                    if self.rolled.contains(f) {
                        let shown = if value.is_empty() { tl!("None") } else { value.as_str() };
                        ui.label(RichText::new(shown).color(dim)).on_hover_text(if p.formula_in(self.table, *f).is_some() {
                            tl!("Worked out by the field's formula")
                        } else {
                            tl!("Rolled up from the subtasks")
                        });
                    } else if f.kind() == FieldKind::Flag {
                        let mut on = value == "Yes";
                        if ui.checkbox(&mut on, NONE).labelled_by(l.id).changed() {
                            *value = if on { "Yes" } else { "No" }.to_owned();
                        }
                    } else {
                        let hint = match f.kind() {
                            _ if self.down.contains_key(f) => text(p, &self.down, *f),
                            k if k.is_date() => crate::dates::hint(),
                            _ => String::new(),
                        };
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(200.0)).labelled_by(l.id);
                            choose(ui, p, self.table, *f, value);
                        });
                    }
                    ui.end_row();
                }
            });
        });
        ui.add_space(4.0);
        let have: Vec<CustomField> = self.rows.iter().map(|r| r.0).collect();
        if let Some(f) = pick(ui, "add_field", tl!("Add Field…"), |f| {
            (!have.contains(&f) && (self.codes || f.kind() != FieldKind::OutlineCode)).then(|| label(p, self.table, f))
        }) {
            self.rows.push((f, text(p, &FieldValues::new(), f)));
        }
    }

    /// The fields whose text changed.
    pub fn changes(&self) -> impl Iterator<Item = (CustomField, String)> {
        let blank = |f: CustomField| if f.kind() == FieldKind::Flag { "No" } else { NONE };
        self.rows.iter().filter_map(move |(f, now)| {
            let had = self.had.iter().find(|h| h.0 == *f).map_or(blank(*f), |h| h.1.as_str());
            (had != now).then(|| (*f, if f.kind().is_date() { crate::dates::typed(now) } else { now.clone() }))
        })
    }
}

fn rolled_down(p: &Project) -> std::collections::BTreeSet<CustomField> {
    p.task_fields.iter().filter(|(_, s)| s.roll_down).map(|(f, _)| *f).collect()
}

/// The values a field's list has, to pick one.
fn choose(ui: &mut egui::Ui, p: &Project, table: FieldTable, f: CustomField, value: &mut String) {
    let Some(l) = p.lookup(table, f).filter(|l| !l.values.is_empty()) else { return };
    ui.push_id(("choose", f.name()), |ui| {
        ui.menu_button(tl!("Choose…"), |ui| {
            ui.set_min_width(220.0);
            egui::ScrollArea::vertical().max_height(240.0).min_scrolled_height(160.0).show(ui, |ui| {
                for (whole, v) in l.whole(f).iter().zip(&l.values) {
                    let text = crate::dates::field(f, p.field_text(whole));
                    let shown = if v.description.is_empty() { text.clone() } else { format!("{text}: {}", v.description) };
                    if ui.button(shown).clicked() {
                        *value = text;
                        ui.close();
                    }
                }
            });
        });
    });
}

/// A menu of every custom field by kind, those `name` gives a name; the one picked.
pub(crate) fn pick(ui: &mut egui::Ui, id: &str, title: &str, name: impl Fn(CustomField) -> Option<String>) -> Option<CustomField> {
    let mut picked = None;
    ui.push_id(id, |ui| {
        ui.menu_button(title, |ui| {
            for kind in FieldKind::ALL {
                ui.menu_button(tl!(kind.name()), |ui| {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for f in CustomField::all().filter(|f| f.kind() == kind) {
                            if let Some(n) = name(f)
                                && ui.button(n).clicked()
                            {
                                picked = Some(f);
                                ui.close();
                            }
                        }
                    });
                });
            }
        });
    });
    picked
}

/// The Custom Fields dialog: whose fields and which kind show, and every field's own name as typed.
pub(crate) struct FieldNames {
    table: FieldTable,
    kind: FieldKind,
    names: Vec<(FieldTable, CustomField, String)>,
    /// What summary tasks show in each task field.
    rollups: BTreeMap<CustomField, Option<Rollup>>,
    /// The fields whose assignments show their task's value.
    down: std::collections::BTreeSet<CustomField>,
    /// The field whose list is being edited.
    pub list: Option<ListForm>,
    /// The field whose formula is.
    formula: Option<FormulaForm>,
    marks: Option<MarkForm>,
    /// The field being imported from another plan.
    pub(crate) import: Option<crate::field_import::ImportForm>,
}

impl FieldNames {
    /// Whose fields and which kind show.
    pub(crate) fn shows(&self) -> (FieldTable, FieldKind) {
        (self.table, self.kind)
    }

    /// Shows a field as it now is, whatever was typed for it; the others stay as typed.
    pub(crate) fn read_again(&mut self, p: &Project, table: FieldTable, f: CustomField) {
        (self.table, self.kind) = (table, f.kind());
        if let Some((_, _, name)) = self.names.iter_mut().find(|(t, x, _)| (*t, *x) == (table, f)) {
            own_name(p, table, f).clone_into(name);
        }
        if table == FieldTable::Task {
            self.rollups.insert(f, p.rollup(f));
            if rolled_down(p).contains(&f) {
                self.down.insert(f);
            } else {
                self.down.remove(&f);
            }
        }
    }
}

/// What summary tasks show in a field, to pick.
fn summary_tasks(ui: &mut egui::Ui, f: CustomField, label: egui::Id, r: &mut Option<Rollup>) {
    let name = |r: Option<Rollup>| match r {
        None => tl!("Own values"),
        Some(Rollup::Maximum) if f.kind() == FieldKind::Flag => tl!("Yes if any is"),
        Some(Rollup::Minimum) if f.kind() == FieldKind::Flag => tl!("Yes if all are"),
        Some(r) => tl!(r.name()),
    };
    egui::ComboBox::from_id_salt(("rollup", f.name()))
        .width(160.0)
        .height(300.0)
        .selected_text(name(*r))
        .show_ui(ui, |ui| {
            for choice in std::iter::once(None).chain(Rollup::of(f.kind()).iter().copied().map(Some)) {
                ui.selectable_value(r, choice, name(choice));
            }
        })
        .response
        .labelled_by(label);
}

fn own_name(p: &Project, table: FieldTable, f: CustomField) -> &str {
    p.fields(table).get(&f).map_or(NONE, |s| s.name.as_str())
}

#[cfg(test)]
impl FieldNames {
    pub fn show_kind(&mut self, kind: FieldKind) {
        self.kind = kind;
    }
}

impl App {
    pub fn open_custom_fields(&mut self) {
        let p = &self.session.project;
        let table = if self.view == crate::View::ResourceSheet { FieldTable::Resource } else { FieldTable::Task };
        let all = [FieldTable::Task, FieldTable::Resource].into_iter().flat_map(|t| CustomField::all().map(move |f| (t, f)));
        let names = all.map(|(t, f)| (t, f, own_name(p, t, f).to_owned())).collect();
        let rollups = CustomField::all().map(|f| (f, p.rollup(f))).collect();
        self.field_names = Some(FieldNames {
            table,
            kind: FieldKind::Text,
            names,
            rollups,
            down: rolled_down(&self.session.project),
            list: None,
            formula: None,
            marks: None,
            import: None,
        });
        self.status.clear();
    }

    pub(crate) fn custom_fields_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.field_names.take() else { return };
        let t = Tokens::get(ctx);
        if let Some(list) = form.list.take() {
            form.list = self.field_list_dialog(ctx, list);
            self.field_names = Some(form);
            return;
        }
        if let Some(f) = form.formula.take() {
            form.formula = self.formula_dialog(ctx, f);
            if form.formula.is_none() {
                // Using it on summaries takes a roll-up away.
                form.rollups = CustomField::all().map(|f| (f, self.session.project.rollup(f))).collect();
                form.down = rolled_down(&self.session.project);
            }
            self.field_names = Some(form);
            return;
        }
        if let Some(m) = form.marks.take() {
            form.marks = self.marks_dialog(ctx, m);
            self.field_names = Some(form);
            return;
        }
        if let Some(i) = form.import.take() {
            self.import_field_dialog(ctx, &mut form, i);
            self.field_names = Some(form);
            return;
        }
        let (mut edit, mut formula, mut marks) = (None, None, None);
        let mut import = false;
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("custom_fields")).show(ctx, |ui| {
            ui.set_width(740.0);
            ui.heading(tl!("Custom Fields"));
            ui.label(RichText::new(tl!("Name the spare fields every task and resource has")).color(t.text_dim));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.radio_value(&mut form.table, FieldTable::Task, tl!("Task"));
                ui.radio_value(&mut form.table, FieldTable::Resource, tl!("Resource"));
                ui.add_space(16.0);
                let l = ui.label(tl!("Type"));
                egui::ComboBox::from_id_salt("field_kind")
                    .width(110.0)
                    .height(300.0)
                    .selected_text(tl!(form.kind.name()))
                    .show_ui(ui, |ui| {
                        for k in FieldKind::ALL {
                            ui.selectable_value(&mut form.kind, k, tl!(k.name()));
                        }
                    })
                    .response
                    .labelled_by(l.id);
            });
            ui.separator();
            let (table, kind) = (form.table, form.kind);
            egui::ScrollArea::vertical().max_height(260.0).min_scrolled_height(260.0).show(ui, |ui| {
                egui::Grid::new("field_names").num_columns(7).spacing([16.0, 6.0]).show(ui, |ui| {
                    let rolls = table == FieldTable::Task && !Rollup::of(kind).is_empty();
                    let downs = table == FieldTable::Task && kind != FieldKind::OutlineCode;
                    let heads = [if downs { "Assignments" } else { NONE }, if rolls { "Summary tasks" } else { NONE }];
                    for h in ["Field", "Name", "", "", ""].into_iter().chain(heads) {
                        ui.label(RichText::new(tl!(h)).strong());
                    }
                    ui.end_row();
                    for (_, f, name) in form.names.iter_mut().filter(|(t, f, _)| *t == table && f.kind() == kind) {
                        let l = ui.label(f.name());
                        ui.push_id((table == FieldTable::Task, f.name()), |ui| {
                            ui.add(egui::TextEdit::singleline(name).desired_width(200.0).min_size(egui::vec2(200.0, 0.0))).labelled_by(l.id);
                        });
                        if kind != FieldKind::Flag {
                            let has = self.session.project.lookup(table, *f).map_or(0, |l| l.values.len());
                            let b = if has == 0 { tl!("Lookup…").to_owned() } else { format!("{} ({has})", tl!("Lookup…")) };
                            if ui.button(b).on_hover_text(tl!("The values it can be given")).clicked() {
                                edit = Some(*f);
                            }
                        } else {
                            ui.label(NONE);
                        }
                        if kind != FieldKind::OutlineCode {
                            let has = self.session.project.formula_in(table, *f);
                            let b = if has.is_some() { format!("{} (1)", tl!("Formula…")) } else { tl!("Formula…").to_owned() };
                            if ui.button(b).on_hover_text(has.unwrap_or(tl!("What works out its values"))).clicked() {
                                formula = Some(*f);
                            }
                        } else {
                            ui.label(NONE);
                        }
                        let has = self.session.project.fields(table).get(f).map_or(0, |s| s.indicators.len());
                        let b = if has == 0 { tl!("Indicators…").to_owned() } else { format!("{} ({has})", tl!("Indicators…")) };
                        if ui.button(b).on_hover_text(tl!("Marks shown beside its values")).clicked() {
                            marks = Some(*f);
                        }
                        if downs {
                            let mut on = form.down.contains(f);
                            let tip = tl!("An assignment with no value of its own shows its task's");
                            if ui.checkbox(&mut on, tl!("Roll down")).on_hover_text(tip).changed() {
                                if on {
                                    form.down.insert(*f)
                                } else {
                                    form.down.remove(f)
                                };
                            }
                        } else {
                            ui.label(NONE);
                        }
                        if let Some(r) = form.rollups.get_mut(f).filter(|_| rolls) {
                            summary_tasks(ui, *f, l.id, r);
                        }
                        ui.end_row();
                    }
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
                ui.add_space(16.0);
                import = ui.button(tl!("Import Field…")).on_hover_text(tl!("Set a field up as it is in another plan")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            return;
        }
        if import {
            self.status.clear();
            self.file_request = Some(crate::files::FileRequest::FieldsOf);
        }
        if ok {
            self.status.clear();
            let done = form.names.iter().all(|(table, f, name)| {
                name.trim() == own_name(&self.session.project, *table, *f) || {
                    self.run("project.setFieldName", json!({"table": whose(*table), "field": f.name(), "name": name}))
                }
            });
            let done = done
                && form.rollups.iter().all(|(f, r)| {
                    let name = r.map_or("None", Rollup::name);
                    *r == self.session.project.rollup(*f) || self.run("project.setFieldRollup", json!({"field": f.name(), "rollup": name}))
                });
            let was = rolled_down(&self.session.project);
            let done = done
                && form
                    .down
                    .symmetric_difference(&was)
                    .all(|f| self.run("project.setFieldRollDown", json!({"field": f.name(), "on": form.down.contains(f)})));
            if done {
                return;
            }
        }
        if let Some(f) = edit {
            self.status.clear();
            form.list = Some(ListForm::new(&self.session.project, form.table, f));
        }
        if let Some(f) = marks {
            self.status.clear();
            form.marks = Some(MarkForm::new(&self.session.project, form.table, f));
        }
        if let Some(f) = formula {
            self.status.clear();
            form.formula = Some(FormulaForm::new(&self.session.project, form.table, f));
        }
        self.field_names = Some(form);
    }

    /// A field's list, over the names until OK or Cancel.
    fn field_list_dialog(&mut self, ctx: &egui::Context, mut form: ListForm) -> Option<ListForm> {
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("field_list_dialog")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.heading(tl!("Lookup Table"));
            ui.label(RichText::new(label(&self.session.project, form.table, form.field)).strong());
            ui.add_space(6.0);
            form.show(ui, t.text_dim);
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
            self.status.clear();
            return None;
        }
        if ok {
            match form.params() {
                Ok(v) if self.run("project.setFieldList", v.clone()) => return None,
                Ok(_) => {}
                Err(e) => self.status = e,
            }
        }
        Some(form)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tab_shows_fields_in_use_and_sends_only_what_changed() {
        let mut p = projectcraft_engine::sample().project;
        let f = |n: &str| CustomField::from_name(n).unwrap();
        p.set_field_name(FieldTable::Task, f("Flag2"), "Signed off").unwrap();
        let values: FieldValues = [(f("Text1"), p.parse_field(f("Text1"), "North").unwrap().unwrap())].into();
        let mut rows = FieldRows::new(&p, FieldTable::Task, &values);
        assert_eq!(rows.rows, [(f("Text1"), "North".to_owned()), (f("Flag2"), "No".to_owned())]);
        rows.rows.push((f("Number1"), String::new()));
        assert_eq!(rows.changes().count(), 0);
        rows.rows[0].1.clear();
        rows.rows[1].1 = "Yes".into();
        assert_eq!(rows.changes().collect::<Vec<_>>(), [(f("Text1"), String::new()), (f("Flag2"), "Yes".to_owned())]);
        assert_eq!(label(&p, FieldTable::Task, f("Flag2")), "Signed off (Flag2)");
    }
}
