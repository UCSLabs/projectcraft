//! A custom field's lookup table, edited from the Custom Fields dialog: its values and what they
//! mean, an outline code's as a tree with its mask. OK runs one `project.setFieldList`.

use egui::RichText;
use projectcraft_engine::model::{CodeKind, CustomField, FieldKind, FieldTable, MAX_CODE_LEVELS, MAX_LOOKUP, MaskLevel, Project};
use serde_json::{Value, json};

use crate::theme::Colour;

pub(crate) struct ListForm {
    pub table: FieldTable,
    pub field: CustomField,
    /// Each value as typed, its description and its level.
    rows: Vec<(String, String, u8)>,
    only_listed: bool,
    leaf_only: bool,
    /// Each level's kind, length (empty for any) and separator.
    mask: MaskForm,
}

/// What a row's buttons asked for.
enum Ask {
    Indent(usize),
    Outdent(usize),
    Remove(usize),
}

impl ListForm {
    pub fn new(p: &Project, table: FieldTable, field: CustomField) -> ListForm {
        let l = p.lookup(table, field).cloned().unwrap_or_default();
        ListForm {
            table,
            field,
            rows: l.values.iter().map(|v| (p.field_text(&v.value), v.description.clone(), v.level)).collect(),
            only_listed: l.only_listed,
            leaf_only: l.leaf_only,
            mask: MaskForm::new(&l.mask),
        }
    }

    fn is_code(&self) -> bool {
        self.field.kind() == FieldKind::OutlineCode
    }

    /// Keeps each value at most one level under the one above it.
    fn settle(&mut self) {
        let mut above = 0u8;
        for r in &mut self.rows {
            r.2 = r.2.clamp(1, above.saturating_add(1));
            above = r.2;
        }
    }

    fn ask(&mut self, ask: &Ask) {
        match *ask {
            Ask::Indent(i) => {
                if let Some(r) = self.rows.get_mut(i) {
                    r.2 = r.2.saturating_add(1).min(u8::try_from(MAX_CODE_LEVELS).unwrap_or(u8::MAX));
                }
            }
            Ask::Outdent(i) => {
                if let Some(r) = self.rows.get_mut(i) {
                    r.2 = r.2.saturating_sub(1);
                }
            }
            Ask::Remove(i) if i < self.rows.len() => {
                self.rows.remove(i);
            }
            Ask::Remove(_) => {}
        }
        self.settle();
    }

    /// The list as `project.setFieldList` takes it; rows with no value are passed over.
    pub fn params(&self) -> Result<Value, String> {
        let mut v = json!({"table": if self.table == FieldTable::Task { "Task" } else { "Resource" }, "field": self.field.name()});
        let rows = self.rows.iter().filter(|r| !r.0.trim().is_empty());
        v["values"] = rows.map(|(value, about, level)| json!({"value": value.trim(), "description": about.trim(), "level": level})).collect();
        v["onlyListed"] = json!(self.only_listed);
        if self.is_code() {
            v["leafOnly"] = json!(self.leaf_only);
            v["mask"] = self.mask.params()?;
        }
        Ok(v)
    }

    pub fn show(&mut self, ui: &mut egui::Ui, dim: Colour) {
        let code = self.is_code();
        if code {
            self.mask.show(ui, tl!("Any characters, with a full stop between levels"), dim);
            ui.add_space(6.0);
        }
        ui.label(RichText::new(tl!("Values")).strong());
        if self.rows.is_empty() {
            ui.label(RichText::new(tl!("None: the field takes anything of its type")).color(dim));
        }
        let mut ask = None;
        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
            egui::Grid::new("field_list").num_columns(3).spacing([8.0, 4.0]).show(ui, |ui| {
                for (i, (value, about, level)) in self.rows.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let indent = f32::from(level.saturating_sub(1)) * 14.0;
                        ui.add_space(indent.min(140.0));
                        named(ui, value, "Value", i, (170.0 - indent).max(60.0));
                    });
                    named(ui, about, "Description", i, 170.0);
                    ui.horizontal(|ui| {
                        if code {
                            if ui.add_enabled(*level > 1, egui::Button::new(tl!("Outdent"))).on_hover_text(tl!("Move up a level")).clicked() {
                                ask = Some(Ask::Outdent(i));
                            }
                            if ui.add_enabled(i > 0, egui::Button::new(tl!("Indent"))).on_hover_text(tl!("Move under the value above")).clicked() {
                                ask = Some(Ask::Indent(i));
                            }
                        }
                        if ui.button(tl!("Remove")).clicked() {
                            ask = Some(Ask::Remove(i));
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some(a) = ask {
            self.ask(&a);
        }
        if ui.add_enabled(self.rows.len() < MAX_LOOKUP, egui::Button::new(tl!("Add Value"))).clicked() {
            let level = self.rows.last().map_or(1, |r| r.2);
            self.rows.push((String::new(), String::new(), level));
        }
        ui.add_space(4.0);
        ui.checkbox(&mut self.only_listed, tl!("Take only values in this list"));
        if code {
            ui.checkbox(&mut self.leaf_only, tl!("Take only whole codes, down to the lowest level"));
        }
    }
}

/// A code mask as typed: each level's kind, length (empty for any) and separator.
pub(crate) struct MaskForm(pub Vec<(CodeKind, String, String)>);

impl MaskForm {
    pub fn new(mask: &[MaskLevel]) -> MaskForm {
        let length = |m: &MaskLevel| if m.length == 0 { String::new() } else { m.length.to_string() };
        MaskForm(mask.iter().map(|m| (m.kind, length(m), m.separator.clone())).collect())
    }

    /// As a command's `mask`.
    pub fn params(&self) -> Result<Value, String> {
        let level = |(kind, length, separator): &(CodeKind, String, String)| {
            let n: u8 = match length.trim() {
                "" => 0,
                t => t.parse().map_err(|_| format!("{t}: type a length from 1 to 255, or leave it empty for any"))?,
            };
            Ok(json!({"type": kind.name(), "length": n, "separator": separator}))
        };
        self.0.iter().map(level).collect()
    }

    /// The code mask: a line a level.
    pub fn show(&mut self, ui: &mut egui::Ui, none: &str, dim: Colour) {
        ui.label(RichText::new(tl!("Code mask")).strong());
        if self.0.is_empty() {
            ui.label(RichText::new(none).color(dim));
        } else {
            egui::Grid::new("code_mask").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
                for h in ["Level", "Characters", "Length", "Separator"] {
                    ui.label(RichText::new(tl!(h)).color(dim));
                }
                ui.end_row();
                for (i, (kind, length, separator)) in self.0.iter_mut().enumerate() {
                    ui.label((i + 1).to_string());
                    egui::ComboBox::from_id_salt(("mask_kind", i)).width(140.0).selected_text(tl!(kind.name())).show_ui(ui, |ui| {
                        for k in CodeKind::ALL {
                            ui.selectable_value(kind, k, tl!(k.name()));
                        }
                    });
                    named(ui, length, "Length", i, 50.0);
                    named(ui, separator, "Separator", i, 40.0);
                    ui.end_row();
                }
            });
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(self.0.len() < MAX_CODE_LEVELS, egui::Button::new(tl!("Add Level"))).clicked() {
                let m = MaskLevel::default();
                self.0.push((m.kind, String::new(), m.separator));
            }
            if ui.add_enabled(!self.0.is_empty(), egui::Button::new(tl!("Remove Level"))).clicked() {
                self.0.pop();
            }
        });
    }
}

/// A text box in a row, named by its column and row.
pub(crate) fn named(ui: &mut egui::Ui, text: &mut String, name: &str, row: usize, width: f32) {
    let e = ui.add(egui::TextEdit::singleline(text).desired_width(width).min_size(egui::vec2(width, 0.0)));
    let label = format!("{} {}", tl!(name), row + 1);
    e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_s_rows_stay_a_tree_and_go_as_typed() {
        let mut p = projectcraft_engine::sample().project;
        let code = CustomField::from_name("Outline Code1").unwrap();
        let mut l = ListForm::new(&p, FieldTable::Task, code);
        l.rows = ["EMEA", "UK", " ", "North"].map(|v| (v.to_owned(), String::new(), 1)).into();
        l.ask(&Ask::Indent(0));
        assert_eq!(l.rows[0].2, 1, "nothing above it");
        l.ask(&Ask::Indent(1));
        l.ask(&Ask::Remove(2));
        l.ask(&Ask::Indent(2));
        l.ask(&Ask::Indent(2));
        assert_eq!(l.rows.iter().map(|r| r.2).collect::<Vec<_>>(), [1, 2, 3]);
        l.ask(&Ask::Outdent(1));
        assert_eq!(l.rows.iter().map(|r| r.2).collect::<Vec<_>>(), [1, 1, 2]);
        l.mask.0 = vec![(CodeKind::Uppercase, "4".into(), "-".into())];
        l.rows.truncate(1);
        let v = l.params().unwrap();
        assert_eq!((&v["mask"][0]["length"], v["values"].as_array().unwrap().len()), (&json!(4), 1));
        let mut s = projectcraft_engine::Session::new(p.clone());
        s.run("project.setFieldList", &v).unwrap();
        p = s.project;
        assert_eq!(ListForm::new(&p, FieldTable::Task, code).params().unwrap(), v, "opens as it was saved");
        l.mask.0[0].1 = "many".into();
        assert!(l.params().is_err());
    }
}
