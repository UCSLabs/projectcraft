//! Bar Styles (View ▸ Gantt Bars ▸ Bar Styles…): the colour of each kind of bar, and the chart's
//! lines and shading, and the colour of each kind of row's text.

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
            ui.heading(tl!("Bar and Text Styles"));
            ui.label(RichText::new(tl!("A task's own colours are used before these")).color(t.text_dim));
            ui.add_space(8.0);
            egui::Grid::new("bar_styles_rows").num_columns(3).spacing([16.0, 6.0]).show(ui, |ui| {
                ui.label("");
                let heads = ["Bars", "Text"].map(|h| ui.label(RichText::new(tl!(h)).strong()).id);
                ui.end_row();
                for (_, label, colour, text) in rows(&mut form) {
                    let l = ui.label(tl!(label));
                    let shown = |c: Option<MarkColour>| {
                        let text = RichText::new(tl!(name(c)));
                        if let Some(c) = c { text.color(crate::indicator::fill(&t, c)) } else { text }
                    };
                    let parts = [Some(colour), text].into_iter().zip(heads);
                    for (colour, head) in parts.filter_map(|(c, h)| Some((c?, h))) {
                        egui::ComboBox::from_id_salt(("bar_style", label, head))
                            .height(300.0)
                            .selected_text(shown(*colour))
                            .show_ui(ui, |ui| {
                                for c in std::iter::once(None).chain(MarkColour::ALL.map(Some)) {
                                    ui.selectable_value(colour, c, shown(c));
                                }
                            })
                            .response
                            .labelled_by(l.id)
                            .labelled_by(head);
                    }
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
            let mut params = Map::new();
            for (key, _, bar, text) in rows(&mut form) {
                params.insert(key.to_owned(), json!(name(*bar)));
                if let Some(text) = text {
                    params.insert(format!("{key}Text"), json!(name(*text)));
                }
            }
            params.insert("rowLines".into(), json!(form.row_lines));
            params.insert("shadeDaysOff".into(), json!(form.shade_days_off));
            self.run("view.setBarStyles", Value::Object(params));
        } else if !cancel && !modal.should_close() {
            self.bar_styles = Some(form);
        }
    }
}

/// Each kind: `view.setBarStyles`' parameter, its label, and its bars' and its text's colour.
type Kind<'a> = (&'static str, &'static str, &'a mut Option<MarkColour>, Option<&'a mut Option<MarkColour>>);

fn rows(form: &mut GanttFormat) -> [Kind<'_>; 6] {
    let (c, t) = (&mut form.colours, &mut form.text_colours);
    [
        ("ordinary", "Tasks", &mut c.task, None),
        ("critical", "Critical Tasks", &mut c.critical, Some(&mut t.critical)),
        ("late", "Late Tasks", &mut c.late, Some(&mut t.late)),
        ("milestone", "Milestones", &mut c.milestone, Some(&mut t.milestone)),
        ("summary", "Summary Tasks", &mut c.summary, Some(&mut t.summary)),
        ("baseline", "Baseline", &mut c.baseline, None),
    ]
}
