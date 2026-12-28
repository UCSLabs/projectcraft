//! Import Field (Custom Fields › Import Field…): sets a custom field up as it is in another plan,
//! through `project.importField`. The other plan is only read, and none of its values come.

use std::path::PathBuf;

use egui::{self, RichText};
use projectcraft_engine::Session;
use projectcraft_engine::model::{CustomField, FieldKind, FieldTable};
use serde_json::json;

use crate::custom_fields::{FieldNames, whose};
use crate::theme::Tokens;
use crate::{App, i18n};

/// The fields another plan has set up, and which of them goes where.
pub(crate) struct ImportForm {
    path: PathBuf,
    fields: Vec<(FieldTable, CustomField, String)>,
    from: usize,
    to: CustomField,
    replace: bool,
}

fn text(table: FieldTable, field: CustomField, name: &str) -> String {
    let whose = if table == FieldTable::Task { tl!("Task") } else { tl!("Resource") };
    if name.is_empty() { format!("{whose}: {field}") } else { format!("{whose}: {name} ({field})") }
}

impl App {
    /// The plan at `path` was picked to import a field from.
    pub(crate) fn fields_of(&mut self, path: PathBuf) {
        let Some(form) = &mut self.field_names else { return };
        let other = match Session::open_any(&path) {
            Ok(s) => s.project,
            Err(e) => {
                self.status = i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &e.to_string())]);
                return;
            }
        };
        let all = [FieldTable::Task, FieldTable::Resource].into_iter();
        let fields: Vec<_> = all.flat_map(|t| other.fields(t).iter().map(move |(f, s)| (t, *f, s.name.clone()))).collect();
        // One like those showing, or the first.
        let shown: (FieldTable, FieldKind) = form.shows();
        let from = fields.iter().position(|(t, f, _)| (*t, f.kind()) == shown).unwrap_or(0);
        match fields.get(from).map(|(_, f, _)| *f) {
            Some(to) => form.import = Some(ImportForm { path, fields, from, to, replace: false }),
            None => self.status = tl!("That plan has no custom fields set up").to_owned(),
        }
    }

    /// The dialog, over Custom Fields until OK or Cancel.
    pub(crate) fn import_field_dialog(&mut self, ctx: &egui::Context, names: &mut FieldNames, mut form: ImportForm) {
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("import_field")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(tl!("Import Field"));
            ui.label(RichText::new(tl!("Its name, formula, list and marks come, and none of its values")).color(t.text_dim));
            ui.add_space(6.0);
            let had = form.from;
            egui::Grid::new("import_field").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let l = ui.label(tl!("Field there"));
                let now = form.fields.get(form.from).map(|(t, f, n)| text(*t, *f, n)).unwrap_or_default();
                let combo = egui::ComboBox::from_id_salt("import_from").width(300.0).selected_text(now).show_ui(ui, |ui| {
                    for (i, (t, f, n)) in form.fields.iter().enumerate() {
                        ui.selectable_value(&mut form.from, i, text(*t, *f, n));
                    }
                });
                combo.response.labelled_by(l.id);
                ui.end_row();
                let Some((table, from, _)) = form.fields.get(form.from) else { return };
                if form.from != had {
                    (form.to, form.replace) = (*from, false);
                }
                let p = &self.session.project;
                let name = |f: CustomField| text(*table, f, p.fields(*table).get(&f).map_or("", |s| s.name.as_str()));
                let l = ui.label(tl!("Field here"));
                let was = form.to;
                let combo = egui::ComboBox::from_id_salt("import_to").width(300.0).selected_text(name(form.to)).show_ui(ui, |ui| {
                    for f in CustomField::all().filter(|f| f.kind() == from.kind()) {
                        ui.selectable_value(&mut form.to, f, name(f));
                    }
                });
                combo.response.labelled_by(l.id);
                ui.end_row();
                form.replace &= form.to == was;
            });
            let used = form.fields.get(form.from).is_some_and(|(table, ..)| self.session.project.field_in_use(*table, form.to));
            if used {
                ui.checkbox(&mut form.replace, tl!("Replace the one in use here"))
                    .on_hover_text(tl!("Its values stay, unless a formula works them out from now on"));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.add_enabled(!used || form.replace, egui::Button::new(tl!("Import"))).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            self.status.clear();
            return;
        }
        if ok && let Some((table, from, _)) = form.fields.get(form.from) {
            let params = json!({
                "path": form.path.display().to_string(), "table": whose(*table), "from": from.name(), "field": form.to.name(), "replace": form.replace,
            });
            self.status.clear();
            if self.run("project.importField", params) {
                names.read_again(&self.session.project, *table, form.to);
                return;
            }
        }
        names.import = Some(form);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::FileRequest;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn a_field_comes_from_another_plan_and_what_else_is_typed_stays() {
        let mut other = projectcraft_engine::sample();
        other.run("project.setFieldName", &json!({"field": "Text2", "name": "Area"})).unwrap();
        let path = std::env::temp_dir().join(format!("projectcraft-ui-field-{}.projectcraft", std::process::id()));
        std::fs::write(&path, other.save_json().unwrap()).unwrap();
        let mut s = projectcraft_engine::sample();
        s.run("project.setFieldName", &json!({"field": "Text2", "name": "Old"})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(s, None));
        h.state_mut().open_custom_fields();
        h.run_steps(3);
        h.get_by_label("Text1").focus();
        h.run_steps(1);
        h.get_by_label("Text1").type_text("Mine");
        h.run_steps(2);
        h.get_by_label("Import Field…").click();
        h.run_steps(3);
        assert_eq!(h.state_mut().take_file_request(), Some(FileRequest::FieldsOf));
        h.state_mut().file_picked(FileRequest::FieldsOf, Some(path.clone()));
        h.run_steps(3);
        // The one here is in use: only when told to.
        h.get_by_label("Import").click();
        h.run_steps(3);
        let name = |h: &Harness<App>, f: &str| h.state().session.project.field_name(FieldTable::Task, CustomField::from_name(f).unwrap());
        assert_eq!(name(&h, "Text2"), "Old");
        h.get_by_label("Replace the one in use here").click();
        h.run_steps(3);
        h.get_by_label("Import").click();
        h.run_steps(3);
        assert_eq!(name(&h, "Text2"), "Area", "{}", h.state().status);
        h.get_by_label("OK").click();
        h.run_steps(3);
        assert_eq!((name(&h, "Text1").as_str(), name(&h, "Text2").as_str()), ("Mine", "Area"));
        std::fs::remove_file(path).unwrap();
    }
}
