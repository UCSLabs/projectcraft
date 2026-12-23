//! Project ▸ Compare with an Earlier Version…: how the open plan differs from a file.

use std::path::Path;

use egui::RichText;
use projectcraft_engine::model::{Difference, compare_text};
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, i18n};

/// The most lines shown; Copy gives every one.
const MAX_LINES: usize = 2_000;

const NAME_WIDTH: f32 = 230.0;

pub(crate) struct Comparison {
    file: String,
    list: Vec<Difference>,
}

impl App {
    /// Compares the open plan with the file picked.
    pub(crate) fn compare_with(&mut self, path: &Path) {
        if self.run("file.compare", json!({"path": path.display().to_string()})) {
            let list = self.session.comparison().unwrap_or_default().to_vec();
            self.comparison = Some(Comparison { file: crate::import_report::file_name(path), list });
        } else {
            self.status = i18n::fmt(tl!("Couldn't compare: {error}"), &[("error", &self.status)]);
        }
    }

    pub(crate) fn comparison_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = self.comparison.take() else { return };
        let t = Tokens::get(ctx);
        let modal = egui::Modal::new(egui::Id::unique("comparison")).show(ctx, |ui| {
            ui.set_width(760.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.heading(tl!("Compare Projects"));
            let of = |what: &str| c.list.iter().filter(|d| d.change.name() == what).count().to_string();
            let counts = [("file", c.file.clone()), ("added", of("Added")), ("removed", of("Removed")), ("changed", of("Changed"))];
            let counts: Vec<(&str, &str)> = counts.iter().map(|(k, v)| (*k, v.as_str())).collect();
            ui.label(RichText::new(i18n::fmt(tl!("Since {file}: {added} added, {removed} removed, {changed} changed"), &counts)).color(t.text_dim));
            ui.add_space(6.0);
            if c.list.is_empty() {
                ui.label(tl!("The plans are the same"));
            } else {
                egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 220.0).max(160.0)).show(ui, |ui| {
                    egui::Grid::new("comparison").num_columns(6).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                        for h in ["ID", "Task Name", "Change", "Field", "Was", "Now"] {
                            ui.label(RichText::new(tl!(h)).strong());
                        }
                        ui.end_row();
                        lines(ui, &c.list);
                    });
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tl!("Copy")).clicked() {
                    ctx.copy_text(compare_text(&c.list));
                }
                ui.button(tl!("Close")).clicked()
            })
            .inner
        });
        if !modal.inner && !modal.should_close() {
            self.comparison = Some(c);
        }
    }
}

fn lines(ui: &mut egui::Ui, list: &[Difference]) {
    let total: usize = list.iter().map(|d| d.fields.len().max(1)).sum();
    let mut shown = 0;
    for d in list {
        // One line for a task added or removed; one a field for one changed.
        let none = [("", String::new(), String::new())];
        let fields = if d.fields.is_empty() { &none[..] } else { &d.fields };
        for (i, (field, was, is)) in fields.iter().enumerate() {
            if shown >= MAX_LINES {
                ui.label("");
                ui.label(i18n::fmt(tl!("and {n} more"), &[("n", &(total - shown).to_string())]));
                ui.end_row();
                return;
            }
            shown += 1;
            if i == 0 {
                ui.label(d.row.to_string());
                ui.scope(|ui| {
                    ui.set_width(NAME_WIDTH);
                    ui.add(egui::Label::new(&d.name).truncate());
                });
                ui.label(tl!(d.change.name()));
            } else {
                (0..3).for_each(|_| {
                    ui.label("");
                });
            }
            ui.label(tl!(*field));
            ui.label(was);
            ui.label(is);
            ui.end_row();
        }
    }
}
