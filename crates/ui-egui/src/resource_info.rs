//! Resource Information: what the Resource Sheet has no column for. General holds the contact
//! details and marks, Notes the notes and hyperlink. OK runs one `resource.set` with what changed.

use egui::RichText;
use projectcraft_engine::model::{ResourceDetails, ResourceId, ResourceType};
use serde_json::{Map, Value, json};

use crate::App;
use crate::theme::Tokens;

pub(crate) struct ResourceInfo {
    resource: ResourceId,
    notes_tab: bool,
    details: ResourceDetails,
}

/// The changed details as `resource.set` parameters.
fn changes(had: &ResourceDetails, now: &ResourceDetails) -> Map<String, Value> {
    let mut m = Map::new();
    let mut put = |changed: bool, k: &str, v: Value| {
        if changed {
            m.insert(k.to_owned(), v);
        }
    };
    put(now.email != had.email, "email", json!(now.email));
    put(now.code != had.code, "code", json!(now.code));
    put(now.proposed != had.proposed, "booking", json!(if now.proposed { "Proposed" } else { "Committed" }));
    put(now.generic != had.generic, "generic", json!(now.generic));
    put(now.inactive != had.inactive, "inactive", json!(now.inactive));
    put(now.budget != had.budget, "budget", json!(now.budget));
    put(now.notes != had.notes, "notes", json!(now.notes));
    let link = &now.hyperlink;
    put(*link != had.hyperlink, "hyperlink", json!({"address": link.address, "display": link.text, "subAddress": link.sub_address}));
    m
}

impl App {
    /// Opens Resource Information on the Resource Sheet's focused row.
    pub fn open_resource_information(&mut self) {
        let Some(r) = self.resources.sel.cursor.and_then(|id| self.session.project.resource(id).ok()) else { return };
        self.resource_info = Some(ResourceInfo { resource: r.id, notes_tab: false, details: r.details.clone() });
        self.status.clear();
    }

    pub(crate) fn resource_information(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.resource_info.take() else { return };
        let Ok(r) = self.session.project.resource(form.resource) else { return };
        let (name, kind, had) = (r.name.clone(), r.kind, r.details.clone());
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("resource_information")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tl!("Resource Information"));
            ui.label(RichText::new(name.as_str()).strong());
            ui.horizontal(|ui| {
                ui.selectable_value(&mut form.notes_tab, false, tl!("General"));
                ui.selectable_value(&mut form.notes_tab, true, tl!("Notes"));
            });
            ui.separator();
            let d = &mut form.details;
            if form.notes_tab {
                let label = ui.label(tl!("Notes"));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut d.notes).desired_rows(8).desired_width(f32::INFINITY)).labelled_by(label.id);
                });
                ui.add_space(6.0);
                crate::tracking::link_fields(ui, &mut d.hyperlink, t.text_dim);
            } else {
                egui::Grid::new("resource_information_general").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    for (label, text, on) in [("Email", &mut d.email, kind != ResourceType::Material), ("Code", &mut d.code, true)] {
                        let l = ui.label(tl!(label));
                        ui.add_enabled(on, egui::TextEdit::singleline(text).desired_width(230.0)).labelled_by(l.id);
                        ui.end_row();
                    }
                    ui.label(tl!("Booking type"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut d.proposed, false, tl!("Committed"));
                        ui.radio_value(&mut d.proposed, true, tl!("Proposed"));
                    });
                    ui.end_row();
                });
                ui.add_space(4.0);
                ui.checkbox(&mut d.generic, tl!("Generic")).on_hover_text(tl!("A role, not a person"));
                ui.checkbox(&mut d.budget, tl!("Budget"));
                ui.checkbox(&mut d.inactive, tl!("Inactive")).on_hover_text(tl!("Keeps its work and can't be given more"));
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
            let mut params = changes(&had, &form.details);
            if params.is_empty() {
                return;
            }
            params.insert("id".to_owned(), json!(form.resource.0));
            if self.run("resource.set", Value::Object(params)) {
                return;
            }
        }
        self.resource_info = Some(form);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_changed_is_sent() {
        let had = ResourceDetails { code: "A".into(), ..ResourceDetails::default() };
        assert!(changes(&had, &had).is_empty());
        let now = ResourceDetails { email: "p@example.org".into(), proposed: true, ..had.clone() };
        assert_eq!(Value::Object(changes(&had, &now)), json!({"email": "p@example.org", "booking": "Proposed"}));
    }
}
