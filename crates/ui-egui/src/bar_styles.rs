//! Bar Styles (View ▸ Gantt Bars ▸ Bar Styles…): the colour of each kind of bar, and the chart's
//! lines and shading.

use egui::RichText;
use projectcraft_engine::model::{GanttFormat, MarkColour};
use serde_json::{Map, Value, json};

use crate::App;
use crate::theme::Tokens;

/// What a colour is called; none is the usual one.
fn name(c: Option<MarkColour>) -> &'static str {
    c.map_or("Automatic", MarkColour::name)
}

impl App {
    pub(crate) fn bar_styles_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.bar_styles.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("bar_styles")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(tl!("Bar Styles"));
            ui.label(RichText::new(tl!("A task's own bar colour is used before these")).color(t.text_dim));
            ui.add_space(8.0);
            egui::Grid::new("bar_styles_rows").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                for (_, label, colour) in rows(&mut form) {
                    let l = ui.label(tl!(label));
                    let shown = |c: Option<MarkColour>| {
                        let text = RichText::new(tl!(name(c)));
                        if let Some(c) = c { text.color(crate::indicator::fill(&t, c)) } else { text }
                    };
                    egui::ComboBox::from_id_salt(("bar_style", label))
                        .height(300.0)
                        .selected_text(shown(*colour))
                        .show_ui(ui, |ui| {
                            for c in std::iter::once(None).chain(MarkColour::ALL.map(Some)) {
                                ui.selectable_value(colour, c, shown(c));
                            }
                        })
                        .response
                        .labelled_by(l.id);
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.checkbox(&mut form.row_lines, tl!("Lines between rows"));
            ui.checkbox(&mut form.shade_days_off, tl!("Shade days off"));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
        });
        if ok {
            let mut params: Map<String, Value> = rows(&mut form).into_iter().map(|(key, _, c)| (key.to_owned(), json!(name(*c)))).collect();
            params.insert("rowLines".into(), json!(form.row_lines));
            params.insert("shadeDaysOff".into(), json!(form.shade_days_off));
            self.run("view.setBarStyles", Value::Object(params));
        } else if !cancel && !modal.should_close() {
            self.bar_styles = Some(form);
        }
    }
}

/// Each kind of bar: `view.setBarStyles`' parameter, its label and its colour.
fn rows(form: &mut GanttFormat) -> [(&'static str, &'static str, &mut Option<MarkColour>); 6] {
    let c = &mut form.colours;
    [
        ("ordinary", "Tasks", &mut c.task),
        ("critical", "Critical Tasks", &mut c.critical),
        ("late", "Late Tasks", &mut c.late),
        ("milestone", "Milestones", &mut c.milestone),
        ("summary", "Summary Tasks", &mut c.summary),
        ("baseline", "Baseline", &mut c.baseline),
    ]
}
