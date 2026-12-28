//! Leveling Options (Resource ▸ Leveling Options…): how Level All looks for overallocations and what
//! it may delay. The plan keeps the choices; Level All uses them, and so does each edit with Automatic on.

use egui::{self, RichText};
use projectcraft_engine::model::{Date, LevelBasis, LevelOptions, LevelOrder, LevelReport, ResourceType};
use serde_json::{Value, json};

use crate::App;
use crate::theme::Tokens;

/// The options as chosen, and the dates as typed.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct LevelForm {
    pub open: bool,
    /// All but the dates.
    options: LevelOptions,
    range: bool,
    from: String,
    to: String,
}

impl LevelForm {
    /// Opened on the plan's own.
    pub fn of(options: &LevelOptions) -> LevelForm {
        let day = |d: Option<Date>| d.map(crate::dates::show).unwrap_or_default();
        let range = options.from.or(options.to).is_some();
        LevelForm { open: true, range, from: day(options.from), to: day(options.to), options: options.clone() }
    }

    /// The options as `project.setLeveling` takes them: only what differs from its defaults.
    fn params(&self) -> Result<Value, String> {
        let (mut v, o) = (json!({}), &self.options);
        if o.basis != LevelBasis::default() {
            v["basis"] = json!(o.basis.name());
        }
        if o.order != LevelOrder::default() {
            v["order"] = json!(o.order.name());
        }
        if self.range {
            for (key, text) in [("start", self.from.trim()), ("finish", self.to.trim())] {
                if !text.is_empty() {
                    let day: Date = crate::dates::read(text).ok_or_else(|| format!("{text}: type the date as {}", crate::dates::hint()))?;
                    v[key] = json!(day.to_string());
                }
            }
        }
        for (key, on) in [
            ("automatic", o.automatic),
            ("withinSlack", o.within_slack),
            ("proposed", o.proposed),
            ("manualTasks", o.manual),
            ("keepDelays", o.keep_delays),
        ] {
            if on {
                v[key] = json!(true);
            }
        }
        for (key, off) in [("individualAssignments", o.whole_tasks), ("split", o.no_splits)] {
            if off {
                v[key] = json!(false);
            }
        }
        if !o.resources.is_empty() {
            v["resources"] = json!(o.resources);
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
        let mut params = json!({});
        if let Some((key, ids)) = only {
            params[key] = json!(ids);
        }
        let ran = self.run("project.level", params);
        if ran {
            self.status = self.session.level_report().map(|r| r.text(&self.session.project)).unwrap_or_default();
        }
        ran
    }

    /// Keeps the dialog's options in the plan. Whether they could be.
    fn keep_level_options(&mut self) -> bool {
        match self.level_form.params() {
            Ok(v) => self.run("project.setLeveling", v),
            Err(e) => {
                self.status = e;
                false
            }
        }
    }

    pub(crate) fn leveling_options(&mut self, ctx: &egui::Context) {
        if !self.level_form.open {
            return;
        }
        let t = Tokens::get(ctx);
        let p = self.session.project.clone();
        let form = &mut self.level_form;
        let status = self.status.clone();
        let (mut run, mut keep, mut close) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("leveling_options")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tl!("Leveling Options"));
            ui.add_space(6.0);
            ui.checkbox(&mut form.options.automatic, tl!("Level automatically after each edit"));
            ui.label(RichText::new(tl!("This slows work on a large plan.")).color(t.text_dim));
            ui.add_space(4.0);
            egui::Grid::new("leveling_options_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let l = ui.label(tl!("Look for overallocations"));
                let combo = egui::ComboBox::from_id_salt("level_basis").width(160.0).selected_text(tl!(form.options.basis.name()));
                combo
                    .show_ui(ui, |ui| LevelBasis::ALL.map(|b| ui.selectable_value(&mut form.options.basis, b, tl!(b.name()))))
                    .response
                    .labelled_by(l.id);
                ui.end_row();
                let l = ui.label(tl!("Leveling order"));
                let combo = egui::ComboBox::from_id_salt("level_order").width(160.0).selected_text(tl!(form.options.order.name()));
                combo
                    .show_ui(ui, |ui| LevelOrder::ALL.map(|o| ui.selectable_value(&mut form.options.order, o, tl!(o.name()))))
                    .response
                    .labelled_by(l.id);
                ui.end_row();
                let l = ui.label(tl!("Resources"));
                let name = match form.options.resources.as_slice() {
                    [] => tl!("All").to_owned(),
                    chosen => chosen.iter().filter_map(|id| Some(p.resource(*id).ok()?.name.as_str())).collect::<Vec<_>>().join(", "),
                };
                let combo = egui::ComboBox::from_id_salt("level_resource").width(160.0).selected_text(name).truncate();
                let shown = combo.show_ui(ui, |ui| {
                    ui.selectable_value(&mut form.options.resources, Vec::new(), tl!("All"));
                    for r in p.resources.iter().filter(|r| r.kind == ResourceType::Work) {
                        ui.selectable_value(&mut form.options.resources, vec![r.id], r.name.as_str());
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
            ui.checkbox(&mut form.options.within_slack, tl!("Level only within available slack")).on_hover_text(tl!("The project's finish stays"));
            ui.checkbox(&mut form.options.proposed, tl!("Level resources with the Proposed booking type"));
            ui.checkbox(&mut form.options.manual, tl!("Level manually scheduled tasks"))
                .on_hover_text(tl!("Moves the dates typed; Clear Leveling doesn't put them back"));
            for (off, text) in [
                (&mut form.options.whole_tasks, tl!("Leveling can adjust individual assignments on a task")),
                (&mut form.options.no_splits, tl!("Leveling can create splits in remaining work")),
                (&mut form.options.keep_delays, tl!("Clear leveling values before leveling")),
            ] {
                let mut on = !*off;
                ui.checkbox(&mut on, text);
                *off = !on;
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                run = ui.button(tl!("Level Now")).clicked();
                keep = ui.button(tl!("OK")).clicked();
                close = ui.button(tl!("Cancel")).clicked();
            });
            if !status.is_empty() {
                ui.label(RichText::new(status.as_str()).color(t.text_dim));
            }
        });
        if close || modal.should_close() {
            self.level_form.open = false;
        } else if run {
            // Kept and levelled in one step.
            let group = self.session.begin_group();
            if self.keep_level_options() {
                // Automatic may have done it all already.
                let moved = |r: &&LevelReport| !(r.delayed.is_empty() && r.split.is_empty());
                let first = self.session.auto_levelled().filter(moved).map(|r| r.text(&self.session.project));
                if self.level_all()
                    && self.session.level_report().filter(moved).is_none()
                    && let Some(first) = first
                {
                    self.status = first;
                }
            }
            self.session.end_group(group);
        } else if keep && self.keep_level_options() {
            self.level_form.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectcraft_engine::model::ResourceId;

    #[test]
    fn only_what_differs_from_level_all_is_sent() {
        assert_eq!(LevelForm::default().params().unwrap(), json!({}));
        let form = LevelForm {
            options: LevelOptions {
                automatic: true,
                basis: LevelBasis::Week,
                within_slack: true,
                no_splits: true,
                resources: vec![ResourceId(3)],
                ..Default::default()
            },
            range: true,
            from: " 2026-05-04 ".into(),
            ..LevelForm::default()
        };
        assert_eq!(
            form.params().unwrap(),
            json!({"automatic": true, "basis": "Week by Week", "start": "2026-05-04", "withinSlack": true, "split": false, "resources": [3]})
        );
        assert!(LevelForm { to: "May".into(), ..form }.params().is_err());
    }

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn click(h: &mut Harness<'static, App>, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(8);
    }

    fn opened() -> Harness<'static, App> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 720.0))
            .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.run_steps(3);
        click(&mut h, "Resource");
        click(&mut h, "Leveling Options…");
        h
    }

    /// OK keeps the options in the plan and, with Automatic on, levels at once, in one undo step;
    /// Cancel keeps nothing. Opened again it shows what the plan has.
    #[test]
    fn ok_keeps_the_options_in_the_plan_and_cancel_does_not() {
        let mut h = opened();
        let first = h.state().session.project.clone();
        assert!(h.query_by_label("This slows work on a large plan.").is_some());
        click(&mut h, "Level automatically after each edit");
        click(&mut h, "Cancel");
        assert!(!h.state().level_form.open && h.state().session.project == first);

        click(&mut h, "Leveling Options…");
        assert!(!h.state().level_form.options.automatic, "what was cancelled is gone");
        click(&mut h, "Level automatically after each edit");
        click(&mut h, "OK");
        assert!(!h.state().level_form.open && h.state().session.project.leveling.automatic);
        assert_eq!(h.state().status, "Levelling delayed 1 task.");
        click(&mut h, "Leveling Options…");
        assert!(h.state().level_form.options.automatic);
        h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        assert_eq!(h.state().session.project, first);
    }

    /// Level Now keeps the options and levels in one undo step, and stays open to say what it did.
    #[test]
    fn level_now_keeps_and_levels_in_one_undo_step() {
        let mut h = opened();
        let first = h.state().session.project.clone();
        click(&mut h, "Level only within available slack");
        // Automatic does it first, and with its delays kept there is nothing left to do.
        click(&mut h, "Level automatically after each edit");
        click(&mut h, "Clear leveling values before leveling");
        click(&mut h, "Level Now");
        let app = h.state();
        assert!(app.level_form.open && app.session.project.leveling.within_slack && app.status.starts_with("Levelling delayed 1"));
        h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        assert_eq!(h.state().session.project, first);
    }
}
