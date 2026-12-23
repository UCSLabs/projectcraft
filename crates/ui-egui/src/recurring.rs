//! Edit ▸ Recurring Task… and Project ▸ Set Interim Plan….

use egui::RichText;
use projectcraft_engine::model::BASELINE_SLOTS;
use serde_json::json;

use crate::theme::Tokens;
use crate::tracking::{scope_radios, slot_name};
use crate::working_time::{ExceptionForm, REPEATS, Repeat, recurrence_row};
use crate::{App, i18n};

pub(crate) struct RecurringForm {
    /// Its name, dates and rule, as a calendar's exceptions have them.
    rule: ExceptionForm,
    duration: String,
    /// The next frame puts the keyboard in the Name box.
    focus: bool,
}

pub(crate) struct InterimForm {
    from: From,
    plan: u8,
    selected: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    Scheduled,
    Baseline(u8),
    Plan(u8),
}

fn plan_name(n: u8) -> String {
    i18n::fmt(tl!("Start{n} and Finish{n}"), &[("n", &n.to_string())])
}

fn from_name(f: From) -> String {
    match f {
        From::Scheduled => tl!("Scheduled start and finish").to_owned(),
        From::Baseline(n) => slot_name(n),
        From::Plan(n) => plan_name(n),
    }
}

impl App {
    /// Weekly on the project's first weekday, an hour long, until asked otherwise.
    pub(crate) fn open_recurring(&mut self) {
        self.commit_editing();
        let start = self.session.project.start;
        let mut rule = ExceptionForm::default();
        (rule.date, rule.repeat) = (crate::dates::show(start), Repeat::Weekly);
        if let Some(d) = rule.days.get_mut(usize::from(start.weekday())) {
            *d = true;
        }
        self.recurring = Some(RecurringForm { rule, duration: "1h".to_owned(), focus: true });
        self.status.clear();
    }

    pub(crate) fn recurring_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.recurring.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("recurring")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(tl!("Recurring Task"));
            ui.add_space(4.0);
            let rule = &mut form.rule;
            egui::Grid::new("recurring_fields").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let hint = crate::dates::hint();
                for (label, text, hint, width) in [
                    ("Name", &mut rule.name, "", 260.0),
                    ("Duration", &mut form.duration, "1h", 80.0),
                    ("From", &mut rule.date, hint.as_str(), 110.0),
                    ("To", &mut rule.finish, tl!("project finish"), 110.0),
                    ("End after", &mut rule.occurrences, tl!("no limit"), 80.0),
                ] {
                    let l = ui.label(tl!(label));
                    let r = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(width)).labelled_by(l.id);
                    // The first box is the name.
                    if std::mem::take(&mut form.focus) {
                        r.request_focus();
                    }
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                ui.label(tl!("Repeats"));
                for (r, name) in REPEATS {
                    ui.radio_value(&mut rule.repeat, r, tl!(name));
                }
            });
            ui.horizontal(|ui| recurrence_row(ui, rule));
            ui.label(RichText::new(tl!("One that falls on a day off starts on the next working day")).color(t.text_dim));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.add_enabled(!rule.name.trim().is_empty(), egui::Button::new(tl!("OK"))).clicked();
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
        if ok {
            match form.rule.params() {
                Ok(mut params) => {
                    if let Some(p) = params.as_object_mut() {
                        p.remove("working");
                        p.entry("recurrence").or_insert_with(|| json!({"type": "daily"}));
                        p.insert("duration".into(), form.duration.trim().into());
                        if let Some(c) = self.sel.cursor {
                            p.insert("before".into(), c.0.into());
                        }
                    }
                    if self.run("task.insertRecurring", params) {
                        return;
                    }
                }
                Err(why) => self.status = why.to_owned(),
            }
        }
        self.recurring = Some(form);
    }

    pub(crate) fn open_interim(&mut self) {
        self.commit_editing();
        self.interim = Some(InterimForm { from: From::Scheduled, plan: 1, selected: false });
        self.status.clear();
    }

    pub(crate) fn interim_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.interim.take() else { return };
        let t = Tokens::get(ctx);
        let any = self.sel.cursor.is_some();
        form.selected &= any;
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("interim")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(tl!("Set Interim Plan"));
            ui.add_space(4.0);
            egui::Grid::new("interim_fields").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let l = ui.label(tl!("Copy"));
                egui::ComboBox::from_id_salt("interim_from")
                    .width(220.0)
                    .height(300.0)
                    .selected_text(from_name(form.from))
                    .show_ui(ui, |ui| {
                        let all = std::iter::once(From::Scheduled).chain((0..BASELINE_SLOTS).map(From::Baseline)).chain((1..=10).map(From::Plan));
                        for f in all {
                            ui.selectable_value(&mut form.from, f, from_name(f));
                        }
                    })
                    .response
                    .labelled_by(l.id);
                ui.end_row();
                let l = ui.label(tl!("Into"));
                egui::ComboBox::from_id_salt("interim_into")
                    .width(220.0)
                    .height(300.0)
                    .selected_text(plan_name(form.plan))
                    .show_ui(ui, |ui| {
                        for n in 1..=10 {
                            ui.selectable_value(&mut form.plan, n, plan_name(n));
                        }
                    })
                    .response
                    .labelled_by(l.id);
                ui.end_row();
            });
            ui.label(RichText::new(tl!("Replaces the dates those fields hold")).color(t.text_dim));
            ui.add_space(4.0);
            scope_radios(ui, &mut form.selected, any);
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
            return;
        }
        if ok {
            let mut params = json!({"plan": form.plan});
            match form.from {
                From::Scheduled => {}
                From::Baseline(n) => params["fromBaseline"] = json!(n),
                From::Plan(n) => params["fromPlan"] = json!(n),
            }
            if let Some(ids) = self.scope(form.selected) {
                params["tasks"] = json!(ids.iter().map(|t| t.0).collect::<Vec<_>>());
            }
            if self.run("baseline.setInterim", params) {
                return;
            }
        }
        self.interim = Some(form);
    }
}
