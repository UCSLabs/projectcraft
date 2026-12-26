//! File › Print…: the pages as they will print, beside how they are laid out (`file.setPage`).
//! What it shows is what the PDF holds: both are drawn from the same marks.

use egui::{RichText, Sense, Stroke, Vec2};
use projectcraft_engine::interchange::page::{Mark, Page};
use projectcraft_engine::interchange::{Format, Printout, report};
use projectcraft_engine::model::{Font, PageSetup, Paper};
use serde_json::json;

use crate::files::FileRequest;
use crate::theme::{self, Tokens};
use crate::{App, i18n};

/// The dialog while it is open.
pub(crate) struct PrintDialog {
    pages: Vec<Page>,
    left_off: Vec<String>,
    /// The page shown (0-based).
    at: usize,
    /// The dates as typed.
    from: String,
    to: String,
    error: String,
    /// The headers and footers as typed, in the order of [`PARTS`].
    texts: Vec<String>,
}

impl App {
    /// What the view showing prints as.
    pub(crate) fn view_printout(&self) -> Printout {
        match self.view {
            crate::View::ResourceSheet => Printout::Resources,
            crate::View::ResourceUsage => Printout::ResourceUsage,
            crate::View::TaskUsage => Printout::TaskUsage,
            crate::View::ResourceGraph => Printout::ResourceGraph,
            crate::View::TeamPlanner => Printout::TeamPlanner,
            // lean: the plain diagram of the whole plan; boxes with more in them when printing them is asked for.
            crate::View::Network | crate::View::DescriptiveNetwork | crate::View::Relationships => Printout::NetworkDiagram,
            crate::View::Calendar => Printout::Calendar,
            _ => Printout::Tasks,
        }
    }

    pub(crate) fn open_print(&mut self, what: Printout) {
        self.printout = what;
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        let page = self.session.project.page;
        let day = |d: Option<projectcraft_engine::time::Date>| d.map_or_else(String::new, crate::dates::show);
        let text = &self.session.project.page_text;
        let texts = text.header.iter().chain(&text.footer).cloned().collect();
        let mut dialog =
            PrintDialog { pages: Vec::new(), left_off: Vec::new(), at: 0, from: day(page.from), to: day(page.to), error: String::new(), texts };
        self.lay_out(&mut dialog);
        self.print_dialog = Some(dialog);
    }

    fn lay_out(&self, dialog: &mut PrintDialog) {
        let p = &self.session.project;
        let path = self.path_of().and_then(|id| self.session.task_path(id));
        let path = path.as_ref().map(|path| (path.as_ref(), self.task_path));
        let columns = self.table.columns(p);
        let printed = report::pages(p, self.session.schedule.as_ref().ok(), self.printout, &columns, &self.usage_figures, self.dates.0, path);
        dialog.at = dialog.at.min(printed.pages.len().saturating_sub(1));
        (dialog.pages, dialog.left_off) = (printed.pages, printed.left_off);
    }

    pub(crate) fn print_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.print_dialog.take() else { return };
        let t = Tokens::get(ctx);
        let page = self.session.project.page;
        let (mut change, mut texts, mut save, mut what) = (None, None, false, self.printout);
        let room = ctx.content_rect().size();
        let modal = egui::Modal::new(egui::Id::unique("print")).show(ctx, |ui| {
            ui.set_width((room.x - 80.0).clamp(420.0, 1100.0));
            ui.heading(tl!("Print"));
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(210.0);
                    ui.horizontal(|ui| {
                        let label = ui.label(tl!("Print"));
                        egui::ComboBox::from_id_salt("printout")
                            .selected_text(tl!(what.name()))
                            .show_ui(ui, |ui| {
                                for p in Printout::ALL {
                                    ui.selectable_value(&mut what, p, tl!(p.name()));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                    });
                    change = setup(ui, &page, what, &mut d);
                    texts = page_texts(ui, &mut d);
                    if !d.error.is_empty() {
                        ui.label(RichText::new(&d.error).color(t.warning));
                    }
                    if !d.left_off.is_empty() {
                        ui.add_space(6.0);
                        let columns = d.left_off.join(", ");
                        ui.label(RichText::new(i18n::fmt(tl!("No room for {columns}"), &[("columns", &columns)])).color(t.text_dim));
                    }
                });
                ui.vertical(|ui| {
                    let size = Vec2::new(ui.available_width(), (room.y - 190.0).clamp(160.0, 900.0));
                    preview(ui, d.pages.get(d.at), size);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(d.at > 0, egui::Button::new(tl!("Previous"))).clicked() {
                            d.at = d.at.saturating_sub(1);
                        }
                        let of = [("n", (d.at + 1).to_string()), ("count", d.pages.len().to_string())];
                        ui.label(i18n::fmt(tl!("Page {n} of {count}"), &[(of[0].0, &of[0].1), (of[1].0, &of[1].1)]));
                        if ui.add_enabled(d.at + 1 < d.pages.len(), egui::Button::new(tl!("Next"))).clicked() {
                            d.at += 1;
                        }
                    });
                });
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let hint = tl!("Write these pages to a file; print it from any PDF reader");
                save = ui.button(tl!("Save as PDF…")).on_hover_text(hint).clicked();
                ui.button(tl!("Close")).clicked()
            })
            .inner
        });
        if what != self.printout {
            self.printout = what;
            self.lay_out(&mut d);
        }
        let change = change.map(|c| ("file.setPage", c)).or(texts.map(|t| ("file.setPageText", t)));
        if let Some((command, params)) = change {
            let ok = self.run(command, params);
            d.error = if ok { String::new() } else { std::mem::take(&mut self.status) };
            if ok {
                self.lay_out(&mut d);
            }
        }
        if save {
            self.file_request = Some(FileRequest::Export(Format::Pdf));
        } else if !modal.inner && !modal.should_close() {
            self.print_dialog = Some(d);
        }
    }
}

/// `file.setPageText`'s parameters and what each part is called.
const PARTS: [(&str, &str); 6] = [
    ("headerLeft", "Header, left"),
    ("headerCentre", "Header, centre"),
    ("headerRight", "Header, right"),
    ("footerLeft", "Footer, left"),
    ("footerCentre", "Footer, centre"),
    ("footerRight", "Footer, right"),
];

/// The headers and footers: what changed, as `file.setPageText` takes it.
fn page_texts(ui: &mut egui::Ui, d: &mut PrintDialog) -> Option<serde_json::Value> {
    let mut change = None;
    ui.collapsing(tl!("Headers and Footers"), |ui| {
        egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
            for ((key, name), text) in PARTS.into_iter().zip(&mut d.texts) {
                let label = ui.label(tl!(name));
                if ui.add(egui::TextEdit::singleline(text).desired_width(165.0)).labelled_by(label.id).lost_focus() {
                    change = Some(json!({key: text.trim()}));
                }
            }
        });
        let codes = projectcraft_engine::model::PageText::CODES.join(" ");
        ui.label(RichText::new(i18n::fmt(tl!("Filled in on each page: {codes}"), &[("codes", &codes)])).small());
    });
    change
}

/// The page setup's controls: what changed, as `file.setPage` takes it.
fn setup(ui: &mut egui::Ui, page: &PageSetup, what: Printout, d: &mut PrintDialog) -> Option<serde_json::Value> {
    let mut change = None;
    ui.horizontal(|ui| {
        let label = ui.label(tl!("Paper"));
        egui::ComboBox::from_id_salt("paper")
            .selected_text(page.paper.name())
            .show_ui(ui, |ui| {
                for paper in Paper::ALL {
                    if ui.selectable_label(paper == page.paper, paper.name()).clicked() {
                        change = Some(json!({"paper": paper.name()}));
                    }
                }
            })
            .response
            .labelled_by(label.id);
    });
    for (landscape, name) in [(true, tl!("Landscape")), (false, tl!("Portrait"))] {
        if ui.radio(page.landscape == landscape, name).clicked() {
            change = Some(json!({"landscape": landscape}));
        }
    }
    ui.horizontal(|ui| {
        let label = ui.label(tl!("Margins"));
        let mut margin = page.margin;
        let drag = egui::DragValue::new(&mut margin).range(0..=PageSetup::MAX_MARGIN).suffix(" mm").update_while_editing(false);
        if ui.add(drag).labelled_by(label.id).changed() {
            change = Some(json!({"margin": margin}));
        }
    });
    ui.horizontal(|ui| {
        let label = ui.label(tl!("Scale"));
        let mut scale = page.scale;
        let range = PageSetup::MIN_SCALE..=PageSetup::MAX_SCALE;
        let drag = egui::DragValue::new(&mut scale).range(range).suffix("%").update_while_editing(false);
        if ui.add_enabled(page.fit.is_none(), drag).labelled_by(label.id).changed() {
            change = Some(json!({"scale": scale}));
        }
    });
    ui.horizontal(|ui| {
        let mut on = page.fit.is_some();
        let r = ui.checkbox(&mut on, tl!("Fit to"));
        let mut pages = page.fit.unwrap_or(1);
        let drag = egui::DragValue::new(&mut pages).range(1..=PageSetup::MAX_FIT).update_while_editing(false);
        let typed = ui.add_enabled(on, drag);
        let label = ui.label(tl!("pages"));
        if typed.labelled_by(label.id).changed() || r.changed() {
            change = Some(json!({"fitPages": if on { pages } else { 0 }}));
        }
    });
    if what.is_report() || matches!(what, Printout::Resources | Printout::NetworkDiagram) {
        return change;
    }
    let mut chart = page.chart;
    if what == Printout::Tasks && ui.checkbox(&mut chart, tl!("Gantt bars")).changed() {
        change = Some(json!({"chart": chart}));
    }
    let mut legend = page.legend;
    if what == Printout::Tasks && ui.add_enabled(page.chart, egui::Checkbox::new(&mut legend, tl!("Legend"))).changed() {
        change = Some(json!({"legend": legend}));
    }
    ui.add_enabled_ui(page.chart || what != Printout::Tasks, |ui| {
        for (key, name, text) in [("firstDay", tl!("First day"), &mut d.from), ("lastDay", tl!("Last day"), &mut d.to)] {
            ui.horizontal(|ui| {
                let label = ui.label(name);
                let edit = egui::TextEdit::singleline(text).hint_text(tl!("Whole plan")).desired_width(100.0);
                if ui.add(edit).labelled_by(label.id).lost_focus() {
                    change = Some(json!({key: crate::dates::typed(text)}));
                }
            });
        }
    });
    change
}

/// The page, as large as fits `room`.
fn preview(ui: &mut egui::Ui, page: Option<&Page>, room: Vec2) {
    let (rect, _) = ui.allocate_exact_size(room, Sense::hover());
    let Some(page) = page else { return };
    let scale = (room.x / page.width.max(1.0)).min(room.y / page.height.max(1.0));
    let sheet = egui::Rect::from_center_size(rect.center(), Vec2::new(page.width, page.height) * scale);
    let t = Tokens::get(ui.ctx());
    ui.painter().rect_filled(sheet, 0.0, theme::page_colour(projectcraft_engine::interchange::page::Rgb(255, 255, 255)));
    ui.painter().rect_stroke(sheet, 0.0, Stroke::new(1.0, t.border), egui::StrokeKind::Outside);
    let p = ui.painter().with_clip_rect(sheet.intersect(ui.clip_rect()));
    let at = |(x, y): (f32, f32)| sheet.min + Vec2::new(x, y) * scale;
    for mark in &page.marks {
        match mark {
            Mark::Fill { points, colour } => {
                p.add(egui::Shape::convex_polygon(points.iter().map(|q| at(*q)).collect(), theme::page_colour(*colour), Stroke::NONE));
            }
            Mark::Line { points, width, dashed, colour } => {
                let (points, stroke) =
                    (points.iter().map(|q| at(*q)).collect::<Vec<_>>(), Stroke::new((width * scale).max(0.5), theme::page_colour(*colour)));
                if *dashed {
                    p.extend(egui::Shape::dashed_line(&points, stroke, 2.0 * scale, 3.0 * scale));
                } else {
                    p.add(egui::Shape::line(points, stroke));
                }
            }
            Mark::Text { x, y, size, bold, italic, colour, text } => {
                // The app's own font stands in for Helvetica, a little wider than it.
                let font = egui::FontId::proportional(size * scale * 0.92);
                let style = Font { bold: *bold, italic: *italic, underline: false };
                crate::bar_styles::write(&p, at((*x, y + size * 0.22)), egui::Align2::LEFT_BOTTOM, text, font, theme::page_colour(*colour), style);
            }
        }
    }
}
