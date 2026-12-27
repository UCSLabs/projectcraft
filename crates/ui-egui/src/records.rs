//! Progress Records: what the plan said on past status dates, a line each, with Record Now
//! (`progress.record`, which asks before it replaces one) and Delete (`progress.deleteRecord`).

use std::sync::Arc;

use egui::RichText;
use projectcraft_engine::model::{EarnedColumn, ProgressRecord, Project};
use projectcraft_engine::time::Date;
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, i18n};

/// The dialog while it is open.
pub(crate) struct RecordsForm {
    ask: Option<Ask>,
    /// The record it asks about, as it was then: undo, or an assistant, can change it meanwhile.
    about: Option<Arc<ProgressRecord>>,
}

/// The record of `date`.
pub(crate) fn record_of(p: &Project, date: Date) -> Option<Arc<ProgressRecord>> {
    p.progress_records.iter().find(|r| r.date == date).cloned()
}

/// What it is asking first.
#[derive(Clone, Copy)]
enum Ask {
    /// Whether to replace the status date's record.
    Replace(Date),
    Delete(Date),
}

/// Asks whether to delete the record of `date`: whether to, and whether not to.
fn ask_delete(ui: &mut egui::Ui, date: Date) -> (bool, bool) {
    ui.heading(tl!("Delete Progress Record"));
    ui.label(i18n::fmt(
        tl!("Delete the progress record for {date}? What the plan said then can't be worked out again."),
        &[("date", &crate::dates::show(date))],
    ));
    ui.add_space(8.0);
    ui.horizontal(|ui| (ui.button(tl!("Delete")).clicked(), ui.button(tl!("Cancel")).clicked())).inner
}

/// Asks whether to replace the record of `date`: whether to, and whether not to.
pub(crate) fn ask_replace(ui: &mut egui::Ui, date: Date) -> (bool, bool) {
    ui.heading(tl!("Record Progress"));
    ui.label(i18n::fmt(tl!("There is a progress record for {date}. Replace it with the plan as it is now?"), &[("date", &crate::dates::show(date))]));
    ui.add_space(8.0);
    ui.horizontal(|ui| (ui.button(tl!("Replace")).clicked(), ui.button(tl!("Cancel")).clicked())).inner
}

impl App {
    pub fn open_records(&mut self) {
        self.commit_editing();
        self.records = Some(RecordsForm { ask: None, about: None });
        self.status.clear();
    }

    pub(crate) fn records_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.records.take() else { return };
        let t = Tokens::get(ctx);
        let status = self.session.project.status_date;
        let (mut yes, mut no, mut close, mut set_date) = (false, false, false, false);
        let mut ask = None;
        let modal = egui::Modal::new(egui::Id::unique("records")).show(ctx, |ui| {
            if let Some(ask) = form.ask {
                ui.set_width(340.0);
                (yes, no) = match ask {
                    Ask::Replace(date) => ask_replace(ui, date),
                    Ask::Delete(date) => ask_delete(ui, date),
                };
                return;
            }
            ui.set_width(680.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.heading(tl!("Progress Records"));
            ui.label(
                RichText::new(tl!("What the plan said on each status date it was recorded for. A record never changes with the plan."))
                    .color(t.text_dim),
            );
            ui.add_space(6.0);
            let p = &self.session.project;
            if p.records().len() == 0 {
                ui.label(tl!("Nothing is recorded yet."));
            } else {
                egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 260.0).max(120.0)).show(ui, |ui| {
                    egui::Grid::new("records").num_columns(8).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                        for h in ["Status Date", "% Complete", "Finish", "Cost", "Actual Cost", "SPI", "CPI", ""] {
                            ui.label(RichText::new(if h.is_empty() { h } else { tl!(h) }).strong());
                        }
                        ui.end_row();
                        // The latest first.
                        for r in p.records().rev() {
                            let date = crate::dates::show(r.date);
                            let earned = r.total.earned();
                            ui.label(&date);
                            ui.label(format!("{}%", r.total.percent_complete));
                            ui.label(crate::dates::show(r.total.finish.date));
                            ui.label(p.currency.format(r.total.cost));
                            ui.label(p.currency.format(r.total.actual_cost));
                            ui.label(EarnedColumn::ScheduleIndex.text(&earned, &p.currency));
                            ui.label(EarnedColumn::CostIndex.text(&earned, &p.currency));
                            let name = i18n::fmt(tl!("Delete the record for {date}"), &[("date", &date)]);
                            let button = ui.button(tl!("Delete"));
                            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                            if button.clicked() {
                                ask = Some(Ask::Delete(r.date));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if let Some(d) = status {
                    if ui.button(i18n::fmt(tl!("Record Progress for {date}"), &[("date", &crate::dates::show(d))])).clicked() {
                        ask = Some(Ask::Replace(d));
                    }
                } else {
                    set_date = ui.button(tl!("Status Date…")).clicked();
                    ui.label(tl!("A record is for a status date. Set one first."));
                }
                close = ui.button(tl!("Close")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if set_date {
            self.open_status_date();
            return;
        }
        if form.ask.is_some() {
            // Escape goes back to the list, as Cancel does.
            if yes {
                self.answered(form.ask.take(), form.about.take());
            } else if no || modal.should_close() {
                form.ask = None;
            }
        } else if close || modal.should_close() {
            return;
        } else if matches!(ask, Some(Ask::Replace(d)) if !self.session.project.has_record(d)) {
            // Nothing to replace.
            self.answered(ask, None);
        } else {
            form.about = ask.and_then(|(Ask::Replace(d) | Ask::Delete(d))| record_of(&self.session.project, d));
            form.ask = ask;
        }
        self.records = Some(form);
    }

    fn answered(&mut self, ask: Option<Ask>, about: Option<Arc<ProgressRecord>>) {
        let p = &self.session.project;
        match ask {
            // Changed while it was asked: it isn't what the answer was about.
            Some(Ask::Replace(d) | Ask::Delete(d)) if record_of(p, d) != about => {
                self.status = tl!("The record has changed since: look at it again").to_owned();
                false
            }
            Some(Ask::Replace(d)) if p.status_date == Some(d) => self.run("progress.record", json!({})),
            // Undone while it was asked: another date's record isn't the one to replace.
            Some(Ask::Replace(_)) => {
                self.status = tl!("The status date has changed: nothing was recorded").to_owned();
                false
            }
            Some(Ask::Delete(date)) => self.run("progress.deleteRecord", json!({"date": date.to_string()})),
            None => false,
        };
    }
}
