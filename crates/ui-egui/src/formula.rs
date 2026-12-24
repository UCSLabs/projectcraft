//! The Formula dialog, over Project ▸ Custom Fields…: what works out a field's values.

use egui::RichText;
use projectcraft_engine::model::{CustomField, FUNCTIONS, FieldTable, MAX_FORMULA, Project, formula_fields};
use serde_json::json;

use crate::App;
use crate::theme::Tokens;

pub(crate) struct FormulaForm {
    table: FieldTable,
    field: CustomField,
    text: String,
    summaries: bool,
}

impl FormulaForm {
    pub fn new(p: &Project, table: FieldTable, field: CustomField) -> FormulaForm {
        let setup = p.fields(table).get(&field);
        FormulaForm {
            table,
            field,
            text: setup.map_or_else(String::new, |s| s.formula.clone()),
            summaries: setup.is_some_and(|s| s.formula_on_summaries),
        }
    }
}

/// A long menu of names; the one picked.
fn names(ui: &mut egui::Ui, title: &str, all: impl Iterator<Item = (String, String)>) -> Option<String> {
    let mut picked = None;
    ui.menu_button(title, |ui| {
        ui.set_min_width(280.0);
        egui::ScrollArea::vertical().max_height(280.0).min_scrolled_height(280.0).show(ui, |ui| {
            for (shown, text) in all {
                if ui.button(shown).clicked() {
                    picked = Some(text);
                    ui.close();
                }
            }
        });
    });
    picked
}

impl App {
    /// The formula being typed, until OK or Cancel.
    pub(crate) fn formula_dialog(&mut self, ctx: &egui::Context, mut form: FormulaForm) -> Option<FormulaForm> {
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("formula_dialog")).show(ctx, |ui| {
            ui.set_width(560.0);
            let p = &self.session.project;
            ui.heading(tl!("Formula"));
            let name = p.field_name(form.table, form.field);
            let l = ui.label(RichText::new(format!("{name} =")).strong());
            ui.add_space(4.0);
            let hint = match form.table {
                FieldTable::Task => "IIf([Finish Variance] > 0, \"Late\", \"On time\")",
                FieldTable::Resource => "[Standard Rate] * [Max Units]",
            };
            let edit = egui::TextEdit::multiline(&mut form.text).desired_rows(5).char_limit(MAX_FORMULA).desired_width(f32::INFINITY);
            ui.add(edit.hint_text(hint)).labelled_by(l.id);
            ui.horizontal(|ui| {
                let custom = p.fields(form.table).iter().filter(|(f, s)| **f != form.field && !s.name.is_empty()).map(|(_, s)| s.name.clone());
                let fields = custom.chain(formula_fields(form.table)).chain(CustomField::all().map(|f| f.name().to_owned()));
                let field = names(ui, tl!("Insert Field"), fields.map(|f| (f.clone(), format!("[{f}]"))));
                let functions = FUNCTIONS.iter().map(|(n, _, _, args)| (format!("{n}({args})"), format!("{n}({args})")));
                let function = names(ui, tl!("Insert Function"), functions);
                // lean: added at the end, at the cursor if anyone minds.
                form.text.extend(field.or(function));
            });
            ui.add_space(4.0);
            if form.table == FieldTable::Task {
                ui.checkbox(&mut form.summaries, tl!("Summary tasks use it too"));
            }
            ui.label(
                RichText::new(tl!("Durations and work are in minutes. A formula replaces the values typed in the field, and its list."))
                    .color(t.text_dim),
            );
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
        let params = json!({"table": crate::custom_fields::whose(form.table), "field": form.field.name(), "formula": form.text, "onSummaries": form.summaries});
        if ok && self.run("project.setFieldFormula", params) { None } else { Some(form) }
    }
}
