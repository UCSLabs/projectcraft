//! File › Print…: the pages as they will print, beside how they are laid out (`file.setPage`).
//! What it shows is what the PDF holds: both are drawn from the same marks.

use egui::{RichText, Sense, Stroke, Vec2};
use projectcraft_engine::interchange::page::{Mark, Page};
use projectcraft_engine::interchange::{Format, Printout, report};
use projectcraft_engine::model::{Font, PageSetup, Paper, Project};
use serde_json::json;

use crate::files::FileRequest;
use crate::theme::{self, Tokens};
use crate::{App, i18n};

/// The dialog while it is open.
pub(crate) struct PrintDialog {
    /// The plan as it was laid out: undo, or an assistant, can change it meanwhile.
    of: Project,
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
            crate::View::Report => self.report_printout().unwrap_or_default(),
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
        let mut dialog = PrintDialog {
            of: self.session.project.clone(),
            pages: Vec::new(),
            left_off: Vec::new(),
            at: 0,
            from: day(page.from),
            to: day(page.to),
            error: String::new(),
            texts,
        };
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
        dialog.of = p.clone();
    }

    pub(crate) fn print_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.print_dialog.take() else { return };
        if d.of != self.session.project {
            // The same report, wherever it is among the plan's own now.
            if let Printout::Own(i) = self.printout {
                let at = d.of.reports.get(usize::from(i)).and_then(|r| self.session.project.report_at(&r.name).ok());
                let Some(at) = at.and_then(|i| u8::try_from(i).ok()) else {
                    self.status = tl!("The report isn't in the plan any more").to_owned();
                    return;
                };
                self.printout = Printout::Own(at);
            }
            self.lay_out(&mut d);
        }
        let t = Tokens::get(ctx);
        let page = self.session.project.page;
        let (mut change, mut texts, mut save, mut what) = (None, None, false, self.printout);
        let room = ctx.content_rect().size();
        let name = |p: Printout| if let Printout::Own(_) = p { p.title(&self.session.project) } else { tl!(p.name()).to_owned() };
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
                            .selected_text(name(what))
                            .show_ui(ui, |ui| {
                                let own = (0..self.session.project.reports.len()).filter_map(|i| u8::try_from(i).ok()).map(Printout::Own);
                                for p in Printout::ALL.into_iter().chain(own) {
                                    ui.selectable_value(&mut what, p, name(p));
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
    draw_marks(&p, &page.marks, sheet.min, scale);
}

/// A page's marks from `origin`, `scale` pixels a point: the print preview's and the report view's.
pub(crate) fn draw_marks(painter: &egui::Painter, marks: &[Mark], origin: egui::Pos2, scale: f32) {
    let at = |(x, y): (f32, f32)| origin + Vec2::new(x, y) * scale;
    let (mut p, mut solid) = (painter.clone(), 1.0);
    for mark in marks {
        match mark {
            Mark::Clip(area) => {
                let own = area.map(|(x0, y0, x1, y1)| egui::Rect::from_min_max(at((x0, y0)), at((x1, y1))));
                p = painter.with_clip_rect(own.map_or(painter.clip_rect(), |r| r.intersect(painter.clip_rect())));
                p.multiply_opacity(solid);
            }
            Mark::Picture { x, y, width, height, shot } => {
                let rect = egui::Rect::from_min_size(at((*x, *y)), Vec2::new(*width, *height) * scale);
                if !p.clip_rect().intersects(rect) {
                    continue;
                }
                let drawn = texture(p.ctx(), shot, rect.size().max_elem() * p.ctx().pixels_per_point());
                match drawn.as_ref().and_then(|d| d.made.as_ref()) {
                    Some(t) => _ = p.image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), theme::AS_IT_IS),
                    // As the PDF has one that can't be read.
                    None => {
                        use projectcraft_engine::interchange::page::Rgb;
                        p.rect_filled(rect, 0.0, theme::page_colour(Rgb(230, 230, 230)));
                        if drawn.is_some() {
                            let (font, ink) = (egui::FontId::proportional((8.0 * scale).max(6.0)), theme::page_colour(Rgb(60, 60, 60)));
                            let said = p.layout(tl!("The picture is damaged: add it again").into(), font, ink, rect.width());
                            p.with_clip_rect(rect.intersect(p.clip_rect())).galley(rect.min, said, ink);
                        }
                    }
                }
            }
            Mark::Solid(to) => {
                solid = f32::from(*to) / 100.0;
                let within = p.clip_rect();
                p = painter.with_clip_rect(within);
                p.multiply_opacity(solid);
            }
            Mark::Blend { points, ends: [a, b], colours } => {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let long = (dx * dx + dy * dy).max(0.001);
                let colour = |q: egui::Pos2| {
                    let q = (q - origin) / scale;
                    theme::between(colours.0, colours.1, (((q.x - a.0) * dx + (q.y - a.1) * dy) / long).clamp(0.0, 1.0))
                };
                let far = |q: &egui::Pos2| {
                    let q = (*q - origin) / scale;
                    ((q.x - a.0) * dx + (q.y - a.1) * dy) / long
                };
                let points: Vec<_> = points.iter().map(|q| at(*q)).collect();
                if egui::Rect::from_points(&points).intersects(p.clip_rect()) {
                    // What is past either end is of one colour: on its own, as a corner's colour runs to the next.
                    let past = [on_side(&points, |q| -far(q)), on_side(&points, |q| far(q) - 1.0)];
                    if past.iter().all(Vec::is_empty) {
                        filled(&p, &points, colour);
                    } else {
                        let between = on_side(&on_side(&points, far), |q| 1.0 - far(q));
                        past.iter().chain([&between]).filter(|part| part.len() > 2).for_each(|part| filled(&p, part, colour));
                    }
                }
            }
            Mark::Fill { points, colour } => fill(&p, points.iter().map(|q| at(*q)).collect(), theme::page_colour(*colour)),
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

/// The most bytes of pictures drawn at once; past it one is a grey box.
const MOST_DRAWN: usize = 256 * 1024 * 1024;

/// A picture drawn of late.
#[derive(Clone)]
struct Drawn {
    bytes: std::sync::Arc<[u8]>,
    /// The longest side it was decoded for, in pixels.
    most: u32,
    last: u64,
    /// None when it can't be read.
    made: Option<egui::TextureHandle>,
}

#[derive(Clone, Default)]
struct Textures {
    all: std::collections::HashMap<String, Drawn>,
    /// When one was last decoded.
    decoded: Option<u64>,
}

/// A picture ready to draw `side` pixels long: decoded when that is more than it was before, one a
/// frame, and kept while it is on the screen. None while it waits; one that `made` nothing is damaged.
fn texture(ctx: &egui::Context, shot: &projectcraft_engine::interchange::picture::Shot, side: f32) -> Option<Drawn> {
    let (key, now) = (egui::Id::unique("report-pictures"), ctx.cumulative_pass_nr());
    let most = (side as u32).clamp(64, 2_048).next_power_of_two();
    let mut t: Textures = ctx.data_mut(|d| d.remove_temp(key)).unwrap_or_default();
    // Another plan's may be called the same.
    let same = |d: &Drawn| std::sync::Arc::ptr_eq(&d.bytes, &shot.bytes) || d.bytes == shot.bytes;
    if t.all.get(&shot.id).is_some_and(|d| !same(d)) {
        t.all.remove(&shot.id);
    }
    if t.all.get(&shot.id).is_none_or(|d| d.made.is_some() && d.most < most) {
        if t.decoded == Some(now) {
            ctx.request_repaint();
        } else {
            t.all.retain(|_, d| now.saturating_sub(d.last) < 60);
            let others = t.all.iter().filter(|(id, _)| **id != shot.id).filter_map(|(_, d)| d.made.as_ref());
            if others.fold(0usize, |n, made| n.saturating_add(made.byte_size())) + 4 * (most as usize).pow(2) <= MOST_DRAWN {
                // lean: decoded where the window is drawn, so a very large one holds it up once; a thread when it is felt.
                let made = projectcraft_engine::interchange::picture::pixels(&shot.bytes, most).ok().map(|q| {
                    let size = [q.width as usize, q.height as usize];
                    ctx.load_texture(&shot.id, theme::picture(size, &q.rgba), egui::TextureOptions::LINEAR)
                });
                t.all.insert(shot.id.clone(), Drawn { bytes: shot.bytes.clone(), most, last: now, made });
                t.decoded = Some(now);
            }
        }
    }
    let made = t.all.get_mut(&shot.id).map(|d| {
        d.last = now;
        d.clone()
    });
    ctx.data_mut(|d| d.insert_temp(key, t));
    made
}

/// Which way round three points go: above nothing is one way, below it the other.
fn turn(a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

/// Fills a shape that may have hollows in its outline, such as a pie's largest slice.
fn fill(p: &egui::Painter, points: Vec<egui::Pos2>, colour: theme::Colour) {
    if !egui::Rect::from_points(&points).intersects(p.clip_rect()) {
        return;
    }
    let around = points.iter().zip(points.iter().cycle().skip(1)).zip(points.iter().cycle().skip(2));
    let turns = around.map(|((a, b), c)| turn(*a, *b, *c));
    let (left, right) = turns.fold((false, false), |(l, r), t| (l || t < -0.01, r || t > 0.01));
    if !(left && right) && goes_round_once(&points) {
        p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
        return;
    }
    filled(p, &points, |_| colour);
    let edge: Vec<_> = points.iter().chain(points.first()).copied().collect();
    p.add(egui::Shape::line(edge, Stroke::new(0.6, colour)));
}

/// The part of an outline where `side` is more than nothing; none when it is nowhere by more than a hair.
fn on_side(points: &[egui::Pos2], side: impl Fn(&egui::Pos2) -> f32) -> Vec<egui::Pos2> {
    if points.iter().all(|p| side(p) <= 0.001) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let (from, to) = (side(a), side(b));
        if from >= 0.0 {
            out.push(*a);
        }
        if (from >= 0.0) != (to >= 0.0) {
            out.push(*a + (*b - *a) * (from / (from - to)));
        }
    }
    out
}

/// Whether an outline turns once in all: a star drawn in one line turns one way too, but twice round.
fn goes_round_once(points: &[egui::Pos2]) -> bool {
    let around = points.iter().zip(points.iter().cycle().skip(1)).zip(points.iter().cycle().skip(2));
    around.map(|((a, b), c)| turn(*a, *b, *c).atan2((*b - *a).dot(*c - *b))).sum::<f32>().abs() < 7.0
}

/// The most corners a frame's filled shapes may have before the rest are left to their outlines.
// lean: worked out again each frame; kept by shape if plans come to need more.
const MOST_CORNERS: usize = 1_000_000;

/// Fills a shape while there is room for it in this frame.
fn filled(p: &egui::Painter, points: &[egui::Pos2], colour: impl Fn(egui::Pos2) -> theme::Colour) {
    let (key, now) = (egui::Id::unique("report-corners"), p.ctx().cumulative_pass_nr());
    let used = p.ctx().data(|d| d.get_temp::<(u64, usize)>(key)).filter(|(at, _)| *at == now).map_or(0, |(_, n)| n);
    if used < MOST_CORNERS {
        let mesh = inside(points, p.clip_rect(), colour);
        p.ctx().data_mut(|d| d.insert_temp(key, (now, used.saturating_add(mesh.vertices.len()))));
        p.add(egui::Shape::mesh(mesh));
    }
}

/// The inside of a shape, each corner of what it is cut into with its own colour.
fn inside(points: &[egui::Pos2], seen: egui::Rect, colour: impl Fn(egui::Pos2) -> theme::Colour) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    if let Some(cut) = Some(points).filter(|p| p.len() <= 120 && goes_round_once(p)).and_then(triangles) {
        points.iter().for_each(|q| mesh.colored_vertex(*q, colour(*q)));
        cut.into_iter().for_each(|[a, b, c]| mesh.add_triangle(a, b, c));
        return mesh;
    }
    // One whose sides cross, or with a great many: in rows, each filled where the outline goes round it,
    // as a PDF has it.
    let area = egui::Rect::from_points(points);
    let rows = area.height().clamp(1.0, 400.0).ceil();
    let step = area.height() / rows;
    let mut crossed: Vec<(f32, f32, f32, i32)> = Vec::new();
    for row in 0..rows as u16 {
        let (top, foot) = (area.top() + step * f32::from(row), area.top() + step * f32::from(row + 1));
        if foot < seen.top() || top > seen.bottom() {
            continue;
        }
        let middle = f32::midpoint(top, foot);
        crossed.clear();
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            if (a.y <= middle) != (b.y <= middle) {
                let at = |y: f32| a.x + (b.x - a.x) * ((y - a.y) / (b.y - a.y)).clamp(0.0, 1.0);
                crossed.push((at(middle), at(top), at(foot), if a.y < b.y { 1 } else { -1 }));
            }
        }
        crossed.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut round = 0;
        for (from, to) in crossed.iter().zip(crossed.iter().skip(1)) {
            round += from.3;
            if round != 0 {
                let first = u32::try_from(mesh.vertices.len()).unwrap_or(0);
                for (x, y) in [(from.1, top), (to.1, top), (to.2, foot), (from.2, foot)] {
                    mesh.colored_vertex(egui::pos2(x, y), colour(egui::pos2(x, y)));
                }
                mesh.add_triangle(first, first + 1, first + 2);
                mesh.add_triangle(first, first + 2, first + 3);
            }
        }
    }
    mesh
}

/// Cuts a shape into triangles, a corner at a time. None when its sides cross.
fn triangles(points: &[egui::Pos2]) -> Option<Vec<[u32; 3]>> {
    let get = |i: u32| points.get(i as usize).copied().unwrap_or_default();
    let area: f32 = points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum();
    let way = if area < 0.0 { -1.0 } else { 1.0 };
    let mut left: Vec<u32> = (0..u32::try_from(points.len()).unwrap_or(0)).collect();
    let mut out = Vec::new();
    let (mut at, mut since) = (0usize, 0usize);
    while left.len() > 3 && since <= left.len() {
        let n = left.len();
        let pick = |k: usize| left.get((at + k) % n).copied().unwrap_or(0);
        let (a, b, c) = (pick(0), pick(1), pick(2));
        let (pa, pb, pc) = (get(a), get(b), get(c));
        let out_there = |q: egui::Pos2| turn(pa, pb, q) * way < 0.0 || turn(pb, pc, q) * way < 0.0 || turn(pc, pa, q) * way < 0.0;
        let clear = turn(pa, pb, pc) * way >= 0.0
            && left.iter().filter(|i| **i != a && **i != b && **i != c).map(|i| get(*i)).all(|q| q == pa || q == pb || q == pc || out_there(q));
        if clear {
            out.push([a, b, c]);
            left.remove((at + 1) % n);
            since = 0;
            at %= left.len().max(1);
        } else {
            at = (at + 1) % n;
            since += 1;
        }
    }
    let [a, b, c] = left.as_slice() else { return None };
    out.push([*a, *b, *c]);
    // One that crosses itself can be cut to the end too, but not into all of it.
    let cut: f32 = out.iter().map(|[a, b, c]| turn(get(*a), get(*b), get(*c)).abs()).sum();
    ((cut - area.abs()).abs() <= area.abs() * 0.01 + 0.01).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One is decoded a frame, again when it is shown larger, and never taken for another plan's.
    #[test]
    fn pictures_are_decoded_one_a_frame() {
        use projectcraft_engine::interchange::picture::Shot;
        let png = include_bytes!("../tests/square.png");
        let shot = |id: &str, bytes: &[u8]| Shot { id: id.into(), bytes: bytes.into() };
        let ctx = egui::Context::default();
        let frame = |shots: &[(Shot, f32)]| {
            ctx.begin_pass(egui::RawInput::default());
            let made: Vec<_> = shots.iter().map(|(s, side)| texture(&ctx, s, *side).map(|d| d.made.map(|t| t.id()))).collect();
            ctx.end_pass().textures_delta.clear();
            made
        };
        let two = [(shot("a", png), 10.0), (shot("b", png), 10.0)];
        let first = frame(&two);
        assert!(first[0].flatten().is_some() && first[1].is_none(), "the other waits");
        let second = frame(&two);
        assert!(second[0] == first[0] && second[1].flatten().is_some());
        assert_ne!(frame(&[(shot("a", png), 900.0)])[0], first[0], "larger");
        assert_eq!(frame(&[(shot("a", b"not one"), 10.0)])[0], Some(None), "another of the same name, and damaged");
    }

    /// Cut where a blend of colours ends, the parts are the whole.
    #[test]
    fn an_outline_is_cut_at_a_blends_ends() {
        let shape = [(0.0, 0.0), (10.0, 0.0), (10.0, 30.0), (5.0, 40.0), (0.0, 30.0)].map(|(x, y)| egui::pos2(x, y));
        let far = |p: &egui::Pos2| p.y / 30.0;
        let area = |p: &[egui::Pos2]| p.iter().zip(p.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>().abs() / 2.0;
        let (before, after) = (on_side(&shape, |q| -far(q)), on_side(&shape, |q| far(q) - 1.0));
        let between = on_side(&on_side(&shape, far), |q| 1.0 - far(q));
        assert!(before.is_empty() && (area(&between) - 300.0).abs() < 0.1 && (area(&after) - 50.0).abs() < 0.1);
    }

    /// The triangles cover the shape and no more: their areas add up to its own.
    #[test]
    fn a_shape_with_hollows_is_cut_into_all_of_it() {
        let ring: Vec<egui::Pos2> = (0..=20)
            .map(|i| (i, 10.0))
            .chain((0..=20).rev().map(|i| (i, 5.0)))
            .map(|(i, r): (u8, f32)| {
                let a = f32::from(i) * 0.25;
                egui::pos2(r * a.sin(), r * a.cos())
            })
            .collect();
        let steps: Vec<egui::Pos2> = [(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (2.0, 1.0), (2.0, 3.0), (0.0, 3.0)].map(|(x, y)| egui::pos2(x, y)).to_vec();
        for shape in [ring, steps] {
            let whole: f32 = shape.iter().zip(shape.iter().cycle().skip(1)).map(|(a, b)| a.x * b.y - b.x * a.y).sum::<f32>().abs();
            let cut = triangles(&shape).unwrap();
            let sum: f32 = cut.iter().map(|[a, b, c]| turn(shape[*a as usize], shape[*b as usize], shape[*c as usize]).abs()).sum();
            assert!(cut.len() == shape.len() - 2 && (sum - whole).abs() < whole * 0.001, "{sum} {whole}");
        }
    }
    /// A shape that crosses itself is filled wherever its outline goes round, as a PDF fills it.
    #[test]
    fn a_shape_that_crosses_itself_is_filled_in_rows() {
        let at = |points: &[(f32, f32)]| points.iter().map(|(x, y)| egui::pos2(*x, *y)).collect::<Vec<_>>();
        let area = |points: &[egui::Pos2]| {
            let mesh = inside(points, egui::Rect::EVERYTHING, |_| Tokens::light().text);
            let corner = |i: &u32| mesh.vertices[*i as usize].pos;
            mesh.indices.chunks(3).map(|t| turn(corner(&t[0]), corner(&t[1]), corner(&t[2])).abs() / 2.0).sum::<f32>()
        };
        // Two triangles that meet at a point, half of the square.
        assert!((area(&at(&[(0.0, 0.0), (100.0, 100.0), (100.0, 0.0), (0.0, 100.0)])) - 5_000.0).abs() < 60.0);
        // Twice round a square covers it once.
        let square = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        assert!((area(&at(&[square, square].concat())) - 10_000.0).abs() < 1.0);
    }
}
