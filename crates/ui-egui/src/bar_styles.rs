//! Bar Styles (View ▸ Gantt Bars ▸ Bar Styles…): the colour of each kind of bar, and the chart's
//! lines and shading, and the colour and font of each kind of row's text.

use egui::RichText;
use projectcraft_engine::model::{Font, GanttFormat, MarkColour};
use serde_json::{Map, Value, json};

use crate::App;
use crate::theme::{self, Tokens};

/// What a colour is called; none is the usual one.
fn name(c: Option<MarkColour>) -> &'static str {
    c.map_or("Automatic", MarkColour::name)
}

/// Writes `text` in a font, and says where it went.
// lean: bold is the text twice, a little apart; a bold face when the app ships its own fonts.
pub(crate) fn write(
    p: &egui::Painter,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    id: egui::FontId,
    colour: theme::Colour,
    font: Font,
) -> egui::Rect {
    if font.is_plain() {
        return p.text(at, align, text, id, colour);
    }
    // Whole pixels, where letters are put: any other distance doubles some of them.
    let pixels = p.ctx().pixels_per_point();
    let apart = (id.size * 0.05 * pixels).round().max(1.0) / pixels;
    let underline = if font.underline { egui::Stroke::new(1.0, colour) } else { egui::Stroke::NONE };
    let format = egui::TextFormat { italics: font.italic, underline, ..egui::TextFormat::simple(id, colour) };
    let galley = p.layout_job(egui::text::LayoutJob::single_section(text.to_owned(), format));
    let rect = align.anchor_size(at, galley.size());
    if font.bold {
        p.galley(rect.min + egui::vec2(apart, 0.0), galley.clone(), colour);
    }
    p.galley(rect.min, galley, colour);
    rect
}

/// A font's parts, each a button to press in: its letter, its name, how it looks and its key.
pub(crate) const PARTS: [(&str, &str, egui::Key); 3] = [("B", "Bold", egui::Key::B), ("I", "Italic", egui::Key::I), ("U", "Underline", egui::Key::U)];

impl App {
    pub(crate) fn bar_styles_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.bar_styles.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("bar_styles")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(tl!("Bar and Text Styles"));
            ui.label(RichText::new(tl!("A task's own colours and font are used before these")).color(t.text_dim));
            ui.add_space(8.0);
            egui::Grid::new("bar_styles_rows").num_columns(4).spacing([16.0, 6.0]).show(ui, |ui| {
                ui.label("");
                let heads = ["Bars", "Text"].map(|h| ui.label(RichText::new(tl!(h)).strong()).id);
                ui.end_row();
                for (_, label, colour, text, font) in rows(&mut form) {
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
                    if let Some(font) = font {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for ((_, on), (letter, name, _)) in font.parts().into_iter().zip(PARTS) {
                                let r = ui.toggle_value(on, tl!(letter));
                                let said = format!("{} {}", tl!(label), tl!(name));
                                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, *on, &said));
                                r.on_hover_text(tl!(name));
                            }
                        });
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
            for (key, _, bar, text, font) in rows(&mut form) {
                params.insert(key.to_owned(), json!(name(*bar)));
                if let Some(text) = text {
                    params.insert(format!("{key}Text"), json!(name(*text)));
                }
                if let Some(f) = font {
                    params.insert(format!("{key}Font"), json!({"bold": f.bold, "italic": f.italic, "underline": f.underline}));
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

/// Each kind: `view.setBarStyles`' parameter, its label, its bars' and its text's colour, and its text's font.
type Kind<'a> = (&'static str, &'static str, &'a mut Option<MarkColour>, Option<&'a mut Option<MarkColour>>, Option<&'a mut Font>);

fn rows(form: &mut GanttFormat) -> [Kind<'_>; 6] {
    let (c, t, f) = (&mut form.colours, &mut form.text_colours, &mut form.text_fonts);
    [
        ("ordinary", "Tasks", &mut c.task, None, None),
        ("critical", "Critical Tasks", &mut c.critical, Some(&mut t.critical), Some(&mut f.critical)),
        ("late", "Late Tasks", &mut c.late, Some(&mut t.late), Some(&mut f.late)),
        ("milestone", "Milestones", &mut c.milestone, Some(&mut t.milestone), Some(&mut f.milestone)),
        ("summary", "Summary Tasks", &mut c.summary, Some(&mut t.summary), Some(&mut f.summary)),
        ("baseline", "Baseline", &mut c.baseline, None, None),
    ]
}
