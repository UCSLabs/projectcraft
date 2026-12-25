//! Leveling Options (Resource ▸ Leveling Options…): how Level All looks for overallocations and what
//! it may delay. The choices stay for the session; Level All in the menu uses them.

use egui::{self, RichText};
use projectcraft_engine::model::{Date, LevelBasis, LevelOrder, ResourceId, ResourceType};
use serde_json::{Value, json};

use crate::App;
use crate::theme::Tokens;

/// The options as chosen, and the dates as typed.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct LevelForm {
    pub open: bool,
    basis: LevelBasis,
    order: LevelOrder,
    range: bool,
    from: String,
    to: String,
    within_slack: bool,
    proposed: bool,
    manual: bool,
    keep: bool,
    whole_tasks: bool,
    no_splits: bool,
    resource: Option<ResourceId>,
}

impl LevelForm {
    /// The options as `project.level` takes them: only what differs from its defaults.
    fn params(&self) -> Result<Value, String> {
        let mut v = json!({});
        if self.basis != LevelBasis::default() {
            v["basis"] = json!(self.basis.name());
        }
        if self.order != LevelOrder::default() {
            v["order"] = json!(self.order.name());
        }
        if self.range {
            for (key, text) in [("start", self.from.trim()), ("finish", self.to.trim())] {
                if !text.is_empty() {
                    let day: Date = crate::dates::read(text).ok_or_else(|| format!("{text}: type the date as {}", crate::dates::hint()))?;
                    v[key] = json!(day.to_string());
                }
            }
        }
        for (key, on) in [("withinSlack", self.within_slack), ("proposed", self.proposed), ("manualTasks", self.manual), ("keepDelays", self.keep)] {
            if on {
                v[key] = json!(true);
            }
        }
        for (key, off) in [("individualAssignments", self.whole_tasks), ("split", self.no_splits)] {
            if off {
                v[key] = json!(false);
            }
        }
        if let Some(r) = self.resource {
            v["resources"] = json!([r.0]);
        }
        Ok(v)
    }
}

impl App {
    /// Level All as the options say, with what it did in the status bar. Whether it ran.
    pub fn level_all(&mut self) -> bool {
        self.level_only(None)
    }

    /// Level Selection or Level Resource: as Level All, with `only` these `tasks` or `resources`.
    pub(crate) fn level_only(&mut self, only: Option<(&str, Vec<u32>)>) -> bool {
        // A resource deleted since it was chosen: all of them again.
        let gone = self.level_form.resource.is_some_and(|r| self.session.project.resource(r).is_err());
        if gone {
            self.level_form.resource = None;
        }
        let mut params = match self.level_form.params() {
            Ok(v) => v,
            Err(e) => {
                self.status = e;
                return false;
            }
        };
        if let Some((key, ids)) = only {
            params[key] = json!(ids);
        }
        let ran = self.run("project.level", params);
        if ran {
            self.status = self.session.level_report().map(|r| r.text(&self.session.project)).unwrap_or_default();
        }
        ran
    }

    pub(crate) fn leveling_options(&mut self, ctx: &egui::Context) {
        if !self.level_form.open {
            return;
        }
        let t = Tokens::get(ctx);
        let p = self.session.project.clone();
        let form = &mut self.level_form;
        let status = self.status.clone();
        let (mut run, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("leveling_options")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tl!("Leveling Options"));
            ui.add_space(6.0);
            egui::Grid::new("leveling_options_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let l = ui.label(tl!("Look for overallocations"));
                let combo = egui::ComboBox::from_id_salt("level_basis").width(160.0).selected_text(tl!(form.basis.name()));
                combo.show_ui(ui, |ui| LevelBasis::ALL.map(|b| ui.selectable_value(&mut form.basis, b, tl!(b.name())))).response.labelled_by(l.id);
                ui.end_row();
                let l = ui.label(tl!("Leveling order"));
                let combo = egui::ComboBox::from_id_salt("level_order").width(160.0).selected_text(tl!(form.order.name()));
                combo.show_ui(ui, |ui| LevelOrder::ALL.map(|o| ui.selectable_value(&mut form.order, o, tl!(o.name())))).response.labelled_by(l.id);
                ui.end_row();
                let l = ui.label(tl!("Resources"));
                let name = form.resource.and_then(|id| p.resource(id).ok()).map_or(tl!("All"), |r| r.name.as_str());
                let combo = egui::ComboBox::from_id_salt("level_resource").width(160.0).selected_text(name);
                let shown = combo.show_ui(ui, |ui| {
                    ui.selectable_value(&mut form.resource, None, tl!("All"));
                    for r in p.resources.iter().filter(|r| r.kind == ResourceType::Work) {
                        ui.selectable_value(&mut form.resource, Some(r.id), r.name.as_str());
                    }
                });
                shown.response.labelled_by(l.id);
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.radio_value(&mut form.range, false, tl!("Level the entire project"));
            ui.horizontal(|ui| {
                ui.radio_value(&mut form.range, true, tl!("Level from"));
                for (text, name) in [(&mut form.from, "Level from"), (&mut form.to, "Level to")] {
                    if name == "Level to" {
                        ui.label(tl!("to"));
                    }
                    let e = ui.add_enabled(form.range, egui::TextEdit::singleline(text).hint_text(crate::dates::hint()).desired_width(110.0));
                    e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!(name)));
                }
            });
            ui.add_space(4.0);
            ui.checkbox(&mut form.within_slack, tl!("Level only within available slack")).on_hover_text(tl!("The project's finish stays"));
            ui.checkbox(&mut form.proposed, tl!("Level resources with the Proposed booking type"));
            ui.checkbox(&mut form.manual, tl!("Level manually scheduled tasks"))
                .on_hover_text(tl!("Moves the dates typed; Clear Leveling doesn't put them back"));
            for (off, text) in [
                (&mut form.whole_tasks, tl!("Leveling can adjust individual assignments on a task")),
                (&mut form.no_splits, tl!("Leveling can create splits in remaining work")),
                (&mut form.keep, tl!("Clear leveling values before leveling")),
            ] {
                let mut on = !*off;
                ui.checkbox(&mut on, text);
                *off = !on;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                run = ui.button(tl!("Level Now")).clicked();
                close = ui.button(tl!("Close")).clicked();
            });
            if !status.is_empty() {
                ui.label(RichText::new(status.as_str()).color(t.text_dim));
            }
        });
        if close || modal.should_close() {
            self.level_form.open = false;
        } else if run {
            self.level_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_differs_from_level_all_is_sent() {
        assert_eq!(LevelForm::default().params().unwrap(), json!({}));
        let form = LevelForm {
            basis: LevelBasis::Week,
            range: true,
            from: " 2026-05-04 ".into(),
            within_slack: true,
            no_splits: true,
            resource: Some(ResourceId(3)),
            ..LevelForm::default()
        };
        assert_eq!(
            form.params().unwrap(),
            json!({"basis": "Week by Week", "start": "2026-05-04", "withinSlack": true, "split": false, "resources": [3]})
        );
        assert!(LevelForm { to: "May".into(), ..form }.params().is_err());
    }
}
