//! The report view: a built-in report's pages, or one of the plan's own on its canvas, where its
//! objects are picked, moved, sized and set. Every change is a `report.` command; a drag is one.

use std::collections::BTreeSet;
use std::rc::Rc;

use egui::{Key, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};
use projectcraft_engine::interchange::canvas::{self, Drawn};
use projectcraft_engine::interchange::page::{Page, Rgb};
use projectcraft_engine::interchange::{Printout, builtin, report_data};
use projectcraft_engine::model::{
    ChartKind, Compare, CustomField, CustomReport, FieldTable, MAX_PICTURES_BYTES, ObjectKind, Project, ReportAlign, ReportBy, ReportColour,
    ReportData, ReportEdge, ReportKey, ReportObject, ReportOrder, ReportPeriod, ReportTest, ReportTheme, ShapeKind,
};
use projectcraft_engine::reports::TEMPLATES;
use serde_json::{Map, Value, json};

use crate::files::FileRequest;
use crate::theme::{self, Tokens};
use crate::{App, View, i18n};

/// What the report view shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    BuiltIn(Printout),
    /// One of the plan's own, by its name.
    Own(String),
}

#[derive(Clone, Copy)]
enum Drag {
    Move,
    /// By a handle: which way it is from the middle, across and down.
    Size(f32, f32),
}

#[derive(Default)]
pub(crate) struct ReportView {
    pub shown: Option<Shown>,
    /// The last few shown, the latest first.
    recent: Vec<Shown>,
    pub picked: BTreeSet<u32>,
    /// What is dragged, and how far in points.
    drag: Option<(Drag, Vec2)>,
    /// The object whose settings are being typed: as it was, and as they are so far.
    draft: Option<(ReportObject, ReportObject)>,
    pub form: Option<Form>,
    /// What the library, or the report files, ask.
    pub ask: Option<crate::library_view::Ask>,
    /// Scroll to what was just added.
    reveal: bool,
}

pub(crate) enum Form {
    New {
        name: String,
        template: &'static str,
        /// The library's reports, and the one picked in place of a template.
        library: Vec<String>,
        from: Option<String>,
    },
    /// The name typed for a copy of the first, and whether that is a built-in one.
    Copy(String, String, bool),
    Rename(String, String),
    Delete(String),
    /// Whether to read these linked pictures, from outside the plan's folder.
    Allow(Vec<String>),
    /// What becomes of the linked pictures in the plan saved here.
    SaveLinks(std::path::PathBuf),
}

/// How much of the paper's edge shows round the canvas, in points.
const EDGE: f32 = 24.0;

impl App {
    pub(crate) fn show_report(&mut self, shown: Shown) {
        self.set_view(View::Report);
        self.reports.recent.retain(|r| *r != shown);
        self.reports.recent.insert(0, shown.clone());
        self.reports.recent.truncate(8);
        self.reports.picked.clear();
        self.reports.draft = None;
        self.reports.shown = Some(shown);
    }

    /// What there is to print of the report view.
    pub(crate) fn report_printout(&self) -> Option<Printout> {
        match self.reports.shown.as_ref()? {
            Shown::BuiltIn(p) => Some(*p),
            Shown::Own(name) => u8::try_from(self.session.project.report_at(name).ok()?).ok().map(Printout::Own),
        }
    }

    /// The menu of the plan's own reports, those shown lately, and what makes one.
    pub(crate) fn custom_reports_menu(&mut self, ui: &mut egui::Ui) {
        if ui.button(tl!("New Report…")).clicked() {
            let name = self.session.project.free_report_name("Report");
            self.reports.form = Some(Form::New { name, template: "Blank", library: self.library_names(), from: None });
            self.status.clear();
        }
        self.library_menu(ui);
        let own: Vec<String> = self.session.project.reports.iter().map(|r| r.name.clone()).collect();
        let mut show = None;
        if !own.is_empty() {
            ui.separator();
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for name in own {
                    if ui.button(&name).clicked() {
                        show = Some(Shown::Own(name));
                    }
                }
            });
        }
        self.reports.recent.retain(|r| if let Shown::Own(n) = r { self.session.project.report_at(n).is_ok() } else { true });
        if !self.reports.recent.is_empty() {
            ui.separator();
            ui.menu_button(tl!("Recent"), |ui| {
                for r in &self.reports.recent {
                    let name = match r {
                        Shown::BuiltIn(p) => tl!(p.name()),
                        Shown::Own(n) => n.as_str(),
                    };
                    if ui.button(name).clicked() {
                        show = Some(r.clone());
                    }
                }
            });
        }
        if let Some(show) = show {
            self.show_report(show);
            ui.close();
        }
    }

    pub(crate) fn report_view(&mut self, ui: &mut egui::Ui) {
        // Undo, or a file opened, can take it away.
        if let Some(Shown::Own(name)) = &self.reports.shown
            && self.session.project.report_at(name).is_err()
        {
            self.reports.shown = None;
        }
        match self.reports.shown.clone() {
            None => {
                ui.add_space(8.0);
                ui.label(tl!("No report is open: choose one on the Report tab, or make a new one."));
                if ui.button(tl!("New Report…")).clicked() {
                    let name = self.session.project.free_report_name("Report");
                    self.reports.form = Some(Form::New { name, template: "Blank", library: self.library_names(), from: None });
                }
            }
            Some(Shown::BuiltIn(what)) => {
                let pages = self.session.report_pages(what, self.dates.0);
                ui.horizontal(|ui| {
                    ui.heading(tl!(what.name()));
                    if ui.button(tl!("Print…")).clicked() {
                        self.open_print(what);
                    }
                    if builtin::definition(what, &self.session.project).is_some()
                        && ui.button(tl!("Copy of This Report…")).on_hover_text(tl!("A report of the plan's own like this one, to change")).clicked()
                    {
                        let name = self.session.project.free_report_name(what.name());
                        self.reports.form = Some(Form::Copy(what.name().to_owned(), name, true));
                    }
                });
                show_pages(ui, tl!(what.name()), &pages);
            }
            Some(Shown::Own(name)) => self.designer(ui, &name),
        }
    }

    fn designer(&mut self, ui: &mut egui::Ui, name: &str) {
        let Ok(report) = self.session.project.report(name).cloned() else { return };
        self.reports.picked.retain(|id| report.object(*id).is_ok());
        self.report_keys(ui.ctx(), &report);
        self.report_tools(ui, &report);
        ui.separator();
        egui::Panel::right("report_settings").resizable(true).default_size(290.0).min_size(240.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| self.settings(ui, &report));
        });
        self.session.set_folder(self.path.as_deref().and_then(std::path::Path::parent));
        let Some(drawn) = self.session.report_canvas(name, self.dates.0) else {
            ui.label(tl!("The plan can't be scheduled, so there are no dates or totals to show."));
            return;
        };
        if drawn.iter().flat_map(|d| &d.warnings).any(|w| w.ends_with(projectcraft_engine::pictures::ASK)) {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(tl!("Some linked pictures are outside the plan's folder, and aren't shown.")).color(Tokens::get(ui.ctx()).warning),
                );
                if ui.button(tl!("Show Them…")).clicked() {
                    self.reports.form = Some(Form::Allow(self.session.links_to_allow()));
                }
            });
        }
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| self.canvas(ui, &report, &drawn));
    }

    fn report_tools(&mut self, ui: &mut egui::Ui, report: &CustomReport) {
        let picked: Vec<u32> = self.reports.picked.iter().copied().collect();
        let (some, several) = (!picked.is_empty(), picked.len() > 1);
        let mut run: Option<(&str, Value)> = None;
        ui.horizontal_wrapped(|ui| {
            ui.heading(&report.name);
            ui.separator();
            for (label, kind) in [("Chart", "Chart"), ("Table", "Table"), ("Text", "Text")] {
                if ui.button(tl!(label)).on_hover_text(tl!("Add one to the report")).clicked() {
                    self.add_object(report, kind, None);
                }
            }
            ui.menu_button(tl!("Shape"), |ui| {
                for shape in ShapeKind::NAMES {
                    if ui.button(tl!(shape)).clicked() {
                        self.add_object(report, "Shape", Some(shape));
                    }
                }
            });
            ui.menu_button(tl!("Picture"), |ui| {
                if ui.button(tl!("From File…")).on_hover_text(tl!("A PNG or JPEG file, stored in the plan")).clicked() {
                    self.file_request = Some(FileRequest::Picture);
                }
                // A page in a browser can't read a file again.
                if !cfg!(target_arch = "wasm32") {
                    let hint = tl!("Read from its file each time: it is lost when the plan or the file goes elsewhere");
                    if ui.button(tl!("Link to File…")).on_hover_text(hint).clicked() {
                        self.file_request = Some(FileRequest::LinkPicture);
                    }
                    let linked = self.session.project.report_pictures().any(|q| q.link.is_some());
                    if ui.add_enabled(linked, egui::Button::new(tl!("Include Linked Pictures"))).clicked() {
                        run = Some(("report.includeLinks", json!({})));
                    }
                }
            });
            ui.separator();
            ui.add_enabled_ui(some, |ui| {
                ui.menu_button(tl!("Align"), |ui| {
                    for edge in ReportEdge::NAMES {
                        if ui.add_enabled(several, egui::Button::new(tl!(edge))).clicked() {
                            run = Some(("report.arrange", json!({"report": report.name, "objects": picked, "align": edge})));
                        }
                    }
                });
                ui.menu_button(tl!("Order"), |ui| {
                    let names = ["Bring to Front", "Bring Forward", "Send Backward", "Send to Back"];
                    for (label, to) in names.into_iter().zip(ReportOrder::NAMES) {
                        if ui.button(tl!(label)).clicked() {
                            run = Some(("report.arrange", json!({"report": report.name, "objects": picked, "order": to})));
                        }
                    }
                });
                if ui.button(tl!("Copy")).clicked() {
                    copy(ui.ctx(), &self.session, report, &self.reports.picked);
                }
            });
            if ui.button(tl!("Paste")).clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            if ui.add_enabled(some, egui::Button::new(tl!("Delete"))).clicked() {
                run = Some(("report.deleteObjects", json!({"report": report.name, "objects": picked})));
            }
            ui.separator();
            ui.menu_button(tl!("Report"), |ui| {
                if ui.button(tl!("Rename…")).clicked() {
                    self.reports.form = Some(Form::Rename(report.name.clone(), report.name.clone()));
                }
                if ui.button(tl!("Copy of This Report…")).clicked() {
                    self.reports.form = Some(Form::Copy(report.name.clone(), self.session.project.free_report_name(&report.name), false));
                }
                self.share_menu(ui, report);
                if ui.button(tl!("Delete Report…")).clicked() {
                    self.reports.form = Some(Form::Delete(report.name.clone()));
                }
            });
            if ui.button(tl!("Print…")).clicked()
                && let Some(what) = self.report_printout()
            {
                self.open_print(what);
            }
        });
        if let Some((id, params)) = run {
            self.run(id, params);
        }
    }

    /// Puts a new object under those there are, and picks it.
    fn add_object(&mut self, report: &CustomReport, kind: &str, shape: Option<&str>) {
        let foot = report.objects.iter().map(|o| o.y.saturating_add(o.height)).max().map_or(0, |y| y.saturating_add(100));
        let wide = (canvas::paper(&self.session.project).0 * 10.0) as i32;
        let mut object = json!({"type": kind, "x": 0, "y": foot});
        let more = match kind {
            "Chart" => json!({"width": wide, "height": 2_200, "title": "Work", "by": "Tasks", "fields": ["Work"], "level": 1, "legend": true}),
            "Table" => json!({"width": wide, "height": 1_000, "title": "Tasks", "by": "Tasks", "fields": ["Task Name", "Start", "Finish", "Work"]}),
            "Text" => json!({"width": 3_000.min(wide), "height": 300, "text": "[Project]"}),
            _ if shape.is_some_and(|s| s == "Line" || s == "Arrow") => json!({"shape": shape, "width": 1_500, "height": 0}),
            _ => json!({"shape": shape, "width": 1_500, "height": 800}),
        };
        if let (Some(o), Value::Object(more)) = (object.as_object_mut(), more) {
            o.extend(more);
        }
        self.add_objects(&report.name, vec![object], json!([]));
    }

    /// Puts the picture in a file, stored or linked, under what is there, and picks it.
    pub(crate) fn add_picture(&mut self, path: &std::path::Path, link: bool) {
        let Some(Shown::Own(name)) = self.reports.shown.clone() else { return };
        let Ok(report) = self.session.project.report(&name) else { return };
        let foot = report.objects.iter().map(|o| o.y.saturating_add(o.height)).max().map_or(0, |y| y.saturating_add(100));
        let id = report.next_id.max(1);
        if self.run("report.addPicture", json!({"report": name, "path": path.display().to_string(), "link": link, "y": foot})) {
            self.reports.picked = [id].into();
            self.reports.reveal = true;
            if link {
                self.status =
                    tl!("Linked: somebody given only the plan won't see it. Picture › Include Linked Pictures stores it in the plan").to_owned();
            }
        } else {
            self.status = i18n::fmt(tl!("Couldn't add the picture: {error}"), &[("error", &self.status)]);
        }
    }

    fn add_objects(&mut self, name: &str, objects: Vec<Value>, pictures: Value) {
        let first = self.session.project.report(name).map_or(0, |r| r.next_id);
        if self.run("report.addObjects", json!({"report": name, "objects": objects, "pictures": pictures})) {
            let added = self.session.project.report(name).map(|r| r.objects.iter().map(|o| o.id).filter(|id| *id >= first).collect());
            self.reports.picked = added.unwrap_or_default();
            self.reports.reveal = true;
        }
    }

    /// The designer's keys, while nothing is being typed.
    fn report_keys(&mut self, ctx: &egui::Context, report: &CustomReport) {
        if self.modal() || ctx.text_edit_focused() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let (mut paste, mut copied, mut cut) = (None, false, false);
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Paste(text) => {
                    paste = Some(text.clone());
                    false
                }
                egui::Event::Copy => {
                    copied = true;
                    false
                }
                egui::Event::Cut => {
                    cut = true;
                    false
                }
                _ => true,
            });
        });
        if let Some((mut objects, pictures, folder)) = paste.as_deref().and_then(pasted) {
            for link in objects.iter_mut().filter_map(|o| o.get_mut("link")) {
                if let (Some(text), Some(folder)) = (link.as_str(), &folder) {
                    *link = json!(self.session.link_here(text, folder));
                }
            }
            self.add_objects(&report.name, objects, pictures);
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.reports.picked = report.objects.iter().map(|o| o.id).collect();
        }
        if self.reports.picked.is_empty() {
            return;
        }
        if copied || cut {
            copy(ctx, &self.session, report, &self.reports.picked);
        }
        let picked: Vec<u32> = self.reports.picked.iter().copied().collect();
        if cut || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace)) {
            self.run("report.deleteObjects", json!({"report": report.name, "objects": picked}));
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.reports.picked.clear();
            return;
        }
        // A point at a time, or ten with Shift; with Ctrl, its size.
        for (key, dx, dy) in [(Key::ArrowLeft, -10, 0), (Key::ArrowRight, 10, 0), (Key::ArrowUp, 0, -10), (Key::ArrowDown, 0, 10)] {
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, key)) {
                if let [id] = picked.as_slice()
                    && let Ok(o) = report.object(*id)
                {
                    let set = json!({"width": o.width.saturating_add(dx), "height": o.height.saturating_add(dy)});
                    self.run("report.setObject", json!({"report": report.name, "object": id, "set": set}));
                }
                continue;
            }
            let by = if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, key)) {
                10
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                1
            } else {
                continue;
            };
            self.run("report.arrange", json!({"report": report.name, "objects": picked, "dx": dx * by, "dy": dy * by}));
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui, report: &CustomReport, drawn: &[Drawn]) {
        let t = Tokens::get(ui.ctx());
        let (wide, tall) = canvas::paper(&self.session.project);
        // lean: as wide as there is room for; a zoom of its own when it is asked for.
        let scale = ((ui.available_width() - 14.0) / (wide + 2.0 * EDGE)).clamp(0.4, 1.8);
        let foot = drawn.iter().map(|d| d.y + d.height).fold(0.0, f32::max);
        let pages = ((foot + 1.0) / tall).ceil().max(1.0);
        let size = Vec2::new(wide + 2.0 * EDGE, tall * pages + 2.0 * EDGE) * scale;
        let (paper, back) = ui.allocate_exact_size(size, Sense::click());
        if back.clicked() {
            self.reports.picked.clear();
        }
        let origin = paper.min + Vec2::splat(EDGE * scale);
        let white = theme::page_colour(Rgb(255, 255, 255));
        ui.painter().rect_filled(paper, 0.0, white);
        ui.painter().rect_stroke(paper, 0.0, Stroke::new(1.0, t.border), StrokeKind::Outside);
        let grey = Stroke::new(1.0, theme::page_colour(Rgb(170, 170, 178)));
        for n in 1..(pages as u32) {
            let y = origin.y + tall * scale * n as f32;
            ui.painter().extend(egui::Shape::dashed_line(&[egui::pos2(paper.left(), y), egui::pos2(paper.right(), y)], grey, 6.0, 4.0));
        }
        if drawn.is_empty() {
            let (at, font) = (paper.center_top() + Vec2::new(0.0, 60.0 * scale), egui::FontId::proportional(14.0));
            let hint = tl!("Add a chart, a table, text, a shape or a picture from the buttons above");
            ui.painter().text(at, egui::Align2::CENTER_TOP, hint, font, theme::page_colour(Rgb(110, 110, 118)));
        }
        let drag = self.reports.drag;
        let mut done = None;
        for d in drawn {
            let picked = self.reports.picked.contains(&d.id);
            let moved = if let Some((Drag::Move, by)) = drag.filter(|_| picked) { by } else { Vec2::ZERO };
            let at = origin + moved * scale;
            crate::print::draw_marks(ui.painter(), &d.marks, at, scale);
            let rect = Rect::from_min_size(at + Vec2::new(d.x, d.y) * scale, Vec2::new(d.width, d.height) * scale);
            if self.reports.reveal && self.reports.picked.first() == Some(&d.id) {
                self.reports.reveal = false;
                ui.scroll_to_rect(rect, None);
            }
            let name = report.object(d.id).map(ReportObject::described).unwrap_or_default();
            let name = if d.cut { format!("{name}. {}", tl!("The end of a page cuts it")) } else { name };
            // A line has little to take hold of.
            let hold = rect.expand2(Vec2::new(if rect.width() < 8.0 { 4.0 } else { 0.0 }, if rect.height() < 8.0 { 4.0 } else { 0.0 }));
            let r = ui.interact(hold, ui.scope_id().with(("object", d.id)), Sense::click_and_drag());
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, picked, &name));
            if r.has_focus() {
                // The arrows move the object, not the focus.
                let keep = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
                ui.memory_mut(|m| m.set_focus_lock_filter(r.id, keep));
            }
            if r.clicked() || (r.drag_started() && !picked) {
                r.request_focus();
                let more = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                if !more {
                    self.reports.picked.clear();
                }
                if !(more && self.reports.picked.remove(&d.id)) {
                    self.reports.picked.insert(d.id);
                }
            }
            if r.dragged_by(egui::PointerButton::Primary) {
                let so_far = if let Some((Drag::Move, by)) = self.reports.drag { by } else { Vec2::ZERO };
                self.reports.drag = Some((Drag::Move, so_far + r.drag_delta() / scale));
            }
            if r.drag_stopped() {
                done = self.reports.drag.take();
            }
            if picked {
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.5, t.accent), StrokeKind::Outside);
            } else if r.has_focus() || r.hovered() {
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, t.accent), StrokeKind::Outside);
            }
            if d.cut {
                let warn = Stroke::new(1.0, theme::page_colour(Rgb(200, 90, 20)));
                let corners = [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom(), rect.left_top()];
                ui.painter().extend(egui::Shape::dashed_line(&corners, warn, 4.0, 3.0));
                r.on_hover_text(tl!("The end of a page or the side of the paper cuts this in print"));
            }
        }
        // The handles last, over everything.
        if let Some(id) = self.reports.picked.first().copied().filter(|_| self.reports.picked.len() == 1)
            && let (Some(d), Ok(o)) = (drawn.iter().find(|d| d.id == id), report.object(id))
        {
            done = self.handles(ui, d, o, origin, scale).or(done);
        }
        if let Some((what, by)) = done {
            self.dropped(report, what, by);
        }
    }

    /// The eight squares an object is sized by. Returns the drag that ended.
    fn handles(&mut self, ui: &mut egui::Ui, d: &Drawn, o: &ReportObject, origin: egui::Pos2, scale: f32) -> Option<(Drag, Vec2)> {
        if matches!(self.reports.drag, Some((Drag::Move, _))) {
            return None;
        }
        let t = Tokens::get(ui.ctx());
        // The box it was given: a table's rows can go on below it.
        let given = Vec2::new(o.width as f32, o.height as f32) / 10.0;
        let mut rect = Rect::from_min_size(origin + Vec2::new(d.x, d.y) * scale, given * scale);
        if let Some((Drag::Size(across, down), by)) = self.reports.drag {
            rect = sized(rect, across, down, by * scale);
            ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.5, t.accent), StrokeKind::Outside);
        }
        let mut done = None;
        for (across, down) in [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)] {
            let at = rect.center() + Vec2::new(across * rect.width(), down * rect.height()) / 2.0;
            let square = Rect::from_center_size(at, Vec2::splat(8.0));
            let id = ui.scope_id().with(("handle", (across + 1.0) as u8, (down + 1.0) as u8));
            // By the keyboard it is sized with Ctrl and the arrows, so these take no focus.
            let r = ui.interact(square.expand(2.0), id, Sense::drag());
            let icon = match (across as i8, down as i8) {
                (0, _) => egui::CursorIcon::ResizeVertical,
                (_, 0) => egui::CursorIcon::ResizeHorizontal,
                (a, b) if a == b => egui::CursorIcon::ResizeNwSe,
                _ => egui::CursorIcon::ResizeNeSw,
            };
            let r = r.on_hover_cursor(icon);
            ui.painter().rect(square, 0.0, theme::page_colour(Rgb(255, 255, 255)), Stroke::new(1.5, t.accent), StrokeKind::Inside);
            if r.dragged_by(egui::PointerButton::Primary) {
                let so_far = if let Some((Drag::Size(..), by)) = self.reports.drag { by } else { Vec2::ZERO };
                self.reports.drag = Some((Drag::Size(across, down), so_far + r.drag_delta() / scale));
            }
            if r.drag_stopped() {
                done = self.reports.drag.take();
            }
        }
        done
    }

    fn dropped(&mut self, report: &CustomReport, what: Drag, by: Vec2) {
        let tenths = |v: f32| (v * 10.0).round() as i32;
        let picked: Vec<u32> = self.reports.picked.iter().copied().collect();
        match what {
            Drag::Move if tenths(by.x) != 0 || tenths(by.y) != 0 => {
                self.run("report.arrange", json!({"report": report.name, "objects": picked, "dx": tenths(by.x), "dy": tenths(by.y)}));
            }
            Drag::Size(across, down) => {
                let Some(o) = picked.first().and_then(|id| report.object(*id).ok()) else { return };
                let from = Rect::from_min_size(egui::pos2(o.x as f32, o.y as f32), Vec2::new(o.width as f32, o.height as f32));
                let to = sized(from, across, down, by * 10.0);
                let whole = |v: f32| v.round().max(0.0) as i32;
                let set = json!({"x": whole(to.left()), "y": whole(to.top()), "width": whole(to.width()), "height": whole(to.height())});
                self.run("report.setObject", json!({"report": report.name, "object": o.id, "set": set}));
            }
            Drag::Move => {}
        }
    }

    /// The settings of the picked object, or of the report.
    fn settings(&mut self, ui: &mut egui::Ui, report: &CustomReport) {
        let t = Tokens::get(ui.ctx());
        let one = self.reports.picked.first().copied().filter(|_| self.reports.picked.len() == 1);
        let Some(now) = one.and_then(|id| report.object(id).ok()) else {
            self.keep_report_draft();
            ui.label(RichText::new(tl!("Report")).strong());
            let mut theme = report.theme;
            row(ui, tl!("Colours"), |ui| choose(ui, "theme", &mut theme, &ReportTheme::ALL, |c| tl!(c.name()).to_owned()));
            if theme != report.theme {
                self.run("report.set", json!({"report": report.name, "theme": theme.name()}));
            }
            ui.add_space(6.0);
            let text = if self.reports.picked.len() > 1 {
                i18n::fmt(tl!("{n} objects are picked"), &[("n", &self.reports.picked.len().to_string())])
            } else {
                tl!("Pick an object to change it. Shift+click picks more; drag to move; the arrows move by a point, with Shift by ten.").to_owned()
            };
            ui.label(RichText::new(text).color(t.text_dim));
            return;
        };
        if self.reports.draft.as_ref().is_some_and(|(was, _)| was.id != now.id) {
            // Another was picked before the box was left.
            self.keep_report_draft();
        }
        let (was, mut draft) = self.reports.draft.take().unwrap_or_else(|| (now.clone(), now.clone()));
        let mut edit = Edit::default();
        ui.push_id(now.id, |ui| object_settings(ui, &self.session.project, &mut draft, &mut edit));
        if !self.status.is_empty() {
            ui.label(RichText::new(self.status.as_str()).color(t.warning));
        }
        if edit.done && draft != was {
            // When it is refused it is as it was, and the status says why.
            self.run("report.setObject", json!({"report": report.name, "object": now.id, "set": difference(&was, &draft)}));
            return;
        }
        if edit.typing {
            self.reports.draft = Some((was, draft));
        }
    }

    /// Whether settings are typed that the plan doesn't have yet.
    pub(crate) fn report_draft_waits(&self) -> bool {
        self.reports.draft.as_ref().is_some_and(|(was, draft)| was != draft)
    }

    /// Gives the plan the settings still being typed. False when it refuses them.
    pub(crate) fn keep_report_draft(&mut self) -> bool {
        let Some((was, draft)) = self.reports.draft.take().filter(|(was, draft)| was != draft) else { return true };
        let Some(Shown::Own(name)) = self.reports.shown.clone() else { return true };
        self.run("report.setObject", json!({"report": name, "object": was.id, "set": difference(&was, &draft)}))
    }

    pub(crate) fn report_dialog_form(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.reports.form.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut close, mut keep) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("report_form")).show(ctx, |ui| {
            ui.set_width(340.0);
            let (heading, button) = match &form {
                Form::New { .. } => (tl!("New Report"), tl!("Create")),
                Form::Copy(..) => (tl!("Copy Report"), tl!("Copy")),
                Form::Rename(..) => (tl!("Rename Report"), tl!("Rename")),
                Form::Delete(_) => (tl!("Delete Report"), tl!("Delete")),
                Form::Allow(_) => (tl!("Show Linked Pictures"), tl!("Show Them")),
                Form::SaveLinks(_) => (tl!("Linked Pictures"), tl!("Include Them")),
            };
            ui.heading(heading);
            match &mut form {
                // One of the library's comes with its name.
                Form::New { from: Some(_), .. } => {}
                Form::New { name, .. } | Form::Copy(_, name, _) | Form::Rename(_, name) => {
                    ui.horizontal(|ui| {
                        let label = ui.label(tl!("Name"));
                        let r = ui.add(egui::TextEdit::singleline(name).char_limit(60).desired_width(240.0)).labelled_by(label.id);
                        ok |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    });
                }
                Form::Delete(name) => {
                    ui.label(i18n::fmt(tl!("Delete the report {name}? Undo brings it back."), &[("name", name)]));
                }
                Form::Allow(links) => {
                    ui.label(tl!("This plan shows pictures from these files, which aren't in its folder. Show them only if you know the plan and trust who made it. You are asked again each time it is opened."));
                    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                        for l in links.iter() {
                            ui.monospace(self.session.leads_to(l).map_or_else(|| l.clone(), |to| format!("{l} → {}", to.display())));
                        }
                    });
                }
                Form::SaveLinks(_) => {
                    ui.label(tl!("The plan has linked pictures: somebody given only its file won't see them. Include them in the plan, or keep the links?"));
                }
            }
            if let Form::New { template, library, from, .. } = &mut form {
                for (each, about) in TEMPLATES.into_iter().zip(["An empty page", "One chart", "One table", "Two charts side by side"]) {
                    if ui.radio(from.is_none() && *template == each, format!("{}: {}", tl!(each), tl!(about))).clicked() {
                        (*template, *from) = (each, None);
                    }
                }
                if !library.is_empty() {
                    ui.separator();
                    ui.label(tl!("From your library"));
                    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                        for each in library.iter() {
                            if ui.radio(from.as_ref() == Some(each), each).clicked() {
                                *from = Some(each.clone());
                            }
                        }
                    });
                }
            }
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok |= ui.button(button).clicked();
                keep = matches!(form, Form::SaveLinks(_)) && ui.button(tl!("Keep Links")).clicked();
                close = ui.button(tl!("Cancel")).clicked();
            });
        });
        if let (Form::SaveLinks(path), true) = (&form, ok || keep) {
            // One that can't be read stays a link; the canvas says so.
            let why = (ok && !self.run("report.includeLinks", json!({}))).then(|| self.status.clone());
            self.save_as(path.clone());
            if let Some(why) = why {
                self.status = format!("{}. {why}", self.status);
            }
            return;
        }
        if ok {
            if let Form::Allow(links) = form {
                return self.session.allow_links(links);
            }
            if let Form::New { from: Some(name), .. } = &form {
                return self.use_library_report(name);
            }
            let (command, params) = match &form {
                Form::New { name, template, .. } => ("report.create", json!({"name": name, "template": template})),
                Form::Copy(of, name, built_in) => ("report.copy", json!({"report": of, "name": name, "builtIn": built_in})),
                Form::Rename(of, name) => ("report.set", json!({"report": of, "name": name})),
                Form::Delete(name) => ("report.delete", json!({"report": name})),
                Form::Allow(_) | Form::SaveLinks(_) => return,
            };
            if self.run(command, params) {
                match form {
                    Form::Delete(_) => self.reports.shown = None,
                    Form::Allow(_) | Form::SaveLinks(_) => {}
                    Form::New { .. } | Form::Copy(..) => {
                        if let Some(name) = self.session.project.reports.last().map(|r| r.name.clone()) {
                            self.show_report(Shown::Own(name));
                        }
                    }
                    Form::Rename(_, name) => {
                        if let Ok(r) = self.session.project.report(&name) {
                            self.show_report(Shown::Own(r.name.clone()));
                        }
                    }
                }
                return;
            }
        }
        if !close && !modal.should_close() {
            self.reports.form = Some(form);
        } else if matches!(form, Form::SaveLinks(_)) {
            self.after_save = None;
        }
    }
}

/// A box with an edge or corner moved, no smaller than a point.
fn sized(r: Rect, across: f32, down: f32, by: Vec2) -> Rect {
    let mut r = r;
    if across < 0.0 {
        r.min.x = (r.min.x + by.x).min(r.max.x - 10.0);
    } else if across > 0.0 {
        r.max.x = (r.max.x + by.x).max(r.min.x + 10.0);
    }
    if down < 0.0 {
        r.min.y = (r.min.y + by.y).min(r.max.y - 10.0);
    } else if down > 0.0 {
        r.max.y = (r.max.y + by.y).max(r.min.y + 10.0);
    }
    r
}

/// A built-in report's pages, one under another.
fn show_pages(ui: &mut egui::Ui, name: &str, pages: &Rc<Vec<Page>>) {
    let t = Tokens::get(ui.ctx());
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        let count = pages.len();
        for (i, page) in pages.iter().enumerate() {
            let scale = ((ui.available_width() - 14.0) / page.width.max(1.0)).clamp(0.4, 1.6);
            let (rect, r) = ui.allocate_exact_size(Vec2::new(page.width, page.height) * scale, Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{name}, {} / {count}", i + 1)));
            if ui.is_rect_visible(rect) {
                ui.painter().rect_filled(rect, 0.0, theme::page_colour(Rgb(255, 255, 255)));
                ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, t.border), StrokeKind::Outside);
                crate::print::draw_marks(&ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())), &page.marks, rect.min, scale);
            }
            ui.add_space(12.0);
        }
    });
}

/// The picked objects as text for the clipboard, which [`pasted`] reads in this plan or another.
fn copy(ctx: &egui::Context, session: &projectcraft_engine::Session, report: &CustomReport, picked: &BTreeSet<u32>) {
    let list: Vec<&ReportObject> = report.objects.iter().filter(|o| picked.contains(&o.id)).collect();
    let shows = |id: &str| list.iter().any(|o| matches!(&o.kind, ObjectKind::Picture(q) if q.picture.as_deref() == Some(id)));
    let pictures: Vec<_> = session.project.pictures.iter().filter(|q| shows(&q.id)).collect();
    // The objects first: that is how a paste is known.
    let texts = (serde_json::to_string(&list), serde_json::to_string(&pictures), serde_json::to_string(&session.links_from()));
    if let (Ok(list), Ok(pictures), Ok(folder)) = texts {
        ctx.copy_text(format!("{{\"projectcraftReportObjects\":{list},\"pictures\":{pictures},\"folder\":{folder}}}"));
    }
}

/// Objects copied from a report, the pictures they show and the folder their links are from, ten points down and across; none for any other text. The command
/// checks them, as they come from outside.
fn pasted(text: &str) -> Option<(Vec<Value>, Value, Option<std::path::PathBuf>)> {
    // All the pictures a plan can hold, as text, and as much again as the objects may be.
    if text.len() > 5_000_000 + MAX_PICTURES_BYTES / 3 * 4 || !text.starts_with("{\"projectcraftReportObjects\"") {
        return None;
    }
    let Value::Object(mut all) = serde_json::from_str(text).ok()? else { return None };
    let Value::Array(mut list) = all.remove("projectcraftReportObjects")? else { return None };
    for o in list.iter_mut().filter_map(Value::as_object_mut) {
        o.remove("id");
        for k in ["x", "y"] {
            let at = o.get(k).and_then(Value::as_i64).unwrap_or(0);
            o.insert(k.to_owned(), json!(at.saturating_add(100)));
        }
    }
    let folder = all.get("folder").and_then(Value::as_str).map(Into::into);
    Some((list, all.remove("pictures").unwrap_or_else(|| json!([])), folder))
}

/// What `report.setObject` needs to make `from` into `to`.
fn difference(from: &ReportObject, to: &ReportObject) -> Value {
    let read = |o: &ReportObject| match serde_json::to_value(o) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    let (from, to) = (read(from), read(to));
    // Gone from the new one: back to none.
    let gone = from.keys().filter(|k| !to.contains_key(*k)).map(|k| (k.clone(), Value::Null));
    let new = to.iter().filter(|(k, v)| from.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone()));
    Value::Object(gone.chain(new).collect())
}

/// What the settings came to this frame.
#[derive(Default)]
struct Edit {
    /// Something was chosen, or typed and left.
    done: bool,
    /// Something is being typed.
    typing: bool,
}

impl Edit {
    fn typed(&mut self, r: &egui::Response) {
        self.typing |= r.has_focus() || r.dragged();
        self.done |= r.lost_focus() || r.drag_stopped();
    }

    fn chose(&mut self, changed: bool) {
        self.done |= changed;
    }
}

fn row<R>(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.horizontal(|ui| {
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(Vec2::new(76.0, 18.0), left, |ui| {
            ui.set_min_width(76.0);
            ui.label(label);
        });
        ui.scope_builder(egui::UiBuilder::new(), add).inner
    })
    .inner
}

/// A list to choose from. Returns whether another was chosen.
fn choose<T: PartialEq + Clone>(ui: &mut egui::Ui, id: &str, now: &mut T, all: &[T], name: impl Fn(&T) -> String) -> bool {
    let before = now.clone();
    let r = egui::ComboBox::from_id_salt(id).width(150.0).selected_text(name(now)).show_ui(ui, |ui| {
        for each in all {
            ui.selectable_value(now, each.clone(), name(each));
        }
    });
    let text = format!("{}: {}", tl!(id), name(now));
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &text));
    before != *now
}

fn line(ui: &mut egui::Ui, label: &str, text: &mut String, edit: &mut Edit) {
    row(ui, tl!(label), |ui| {
        let r = ui.add(egui::TextEdit::singleline(text).char_limit(255).desired_width(170.0));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!(label)));
        edit.typed(&r);
    });
}

fn colour(ui: &mut egui::Ui, id: &str, now: &mut Option<ReportColour>, none: &str, edit: &mut Edit) {
    let themed: Vec<Option<ReportColour>> = std::iter::once(None).chain((0..6).map(|n| Some(ReportColour::Theme(n)))).collect();
    let name = |c: &Option<ReportColour>| match c {
        None => none.to_owned(),
        Some(ReportColour::Theme(n)) => format!("{} {}", tl!("Theme colour"), n.saturating_add(1)),
        Some(c) => String::from(*c),
    };
    row(ui, tl!(id), |ui| {
        edit.chose(choose(ui, id, now, &themed, name));
        let mut own = now.map_or([0, 0, 0], |c| {
            let (r, g, b) = c.rgb(ReportTheme::default());
            [r, g, b]
        });
        // Its popup's, as the button names it.
        let popup = ui.auto_id_with("popup");
        let was = egui::Popup::is_id_open(ui.ctx(), popup);
        let r = ui.color_edit_button_srgb(&mut own).on_hover_text(tl!("A colour of your own"));
        if r.changed() {
            *now = Some(ReportColour::Rgb(own[0], own[1], own[2]));
            edit.typing = true;
            edit.done |= !was;
        }
        // The picker is open while its popup is: the colour is kept when it closes.
        let open = egui::Popup::is_id_open(ui.ctx(), popup);
        edit.typing |= open;
        edit.done |= was && !open;
    });
}

fn object_settings(ui: &mut egui::Ui, p: &Project, o: &mut ReportObject, edit: &mut Edit) {
    ui.label(RichText::new(tl!(o.kind.name())).strong());
    line(ui, "Title", &mut o.title, edit);
    line(ui, "Description", &mut o.alt, edit);
    match &mut o.kind {
        ObjectKind::Chart(c) => {
            row(ui, tl!("Kind"), |ui| edit.chose(choose(ui, "Kind", &mut c.chart, &ChartKind::ALL, |k| tl!(k.name()).to_owned())));
            data_settings(ui, p, &mut c.data, true, edit);
            edit.chose(ui.checkbox(&mut c.legend, tl!("Legend")).changed());
            edit.chose(ui.checkbox(&mut c.labels, tl!("Values")).changed());
        }
        ObjectKind::Table(t) => {
            data_settings(ui, p, &mut t.data, false, edit);
            if t.data.by == ReportBy::Project {
                edit.chose(ui.checkbox(&mut t.cards, tl!("Large figures")).changed());
            }
        }
        ObjectKind::Text(t) => {
            let r = ui.add(egui::TextEdit::multiline(&mut t.text).desired_width(f32::INFINITY).desired_rows(4));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Text")));
            edit.typed(&r);
            ui.label(RichText::new(tl!("Filled in: [Project] [Report] [Start] [Finish] [Status Date]")).small());
            row(ui, tl!("Size"), |ui| edit.typed(&ui.add(egui::DragValue::new(&mut t.size).range(4..=200).suffix(" pt"))));
            ui.horizontal(|ui| {
                edit.chose(ui.checkbox(&mut t.bold, tl!("Bold")).changed());
                edit.chose(ui.checkbox(&mut t.italic, tl!("Italic")).changed());
                edit.chose(ui.checkbox(&mut t.underline, tl!("Underline")).changed());
            });
            let all = [ReportAlign::Left, ReportAlign::Centre, ReportAlign::Right];
            row(ui, tl!("Align"), |ui| {
                edit.chose(choose(ui, "Align", &mut t.align, &all, |a| tl!(named(*a as usize, &ReportAlign::NAMES)).to_owned()))
            });
            colour(ui, "Colour", &mut t.colour, tl!("Black"), edit);
        }
        ObjectKind::Picture(q) => {
            if let Some(link) = &q.link {
                ui.label(RichText::new(i18n::fmt(tl!("Linked to {file}"), &[("file", link)])).small());
            }
            edit.chose(ui.checkbox(&mut q.stretch, tl!("Fill the box")).on_hover_text(tl!("Whatever that does to its shape")).changed());
        }
        ObjectKind::Shape(s) => {
            // A line has a size of nothing, which a box can't.
            let all: &[ShapeKind] =
                if s.shape.is_line() { &[ShapeKind::Line, ShapeKind::Arrow] } else { &[ShapeKind::Rectangle, ShapeKind::Ellipse] };
            row(ui, tl!("Kind"), |ui| edit.chose(choose(ui, "Kind", &mut s.shape, all, |k| tl!(named(*k as usize, &ShapeKind::NAMES)).to_owned())));
            if s.shape.is_line() {
                edit.chose(ui.checkbox(&mut s.up, tl!("From the bottom")).changed());
                edit.chose(ui.checkbox(&mut s.back, tl!("From the right")).changed());
            } else {
                colour(ui, "Fill", &mut s.fill, tl!("None"), edit);
            }
            colour(ui, "Line", &mut s.outline, tl!("None"), edit);
            row(ui, tl!("Width"), |ui| {
                let mut points = f32::from(s.weight) / 10.0;
                edit.typed(&ui.add(egui::DragValue::new(&mut points).range(0.0..=100.0).speed(0.1).suffix(" pt")));
                s.weight = (points * 10.0).round() as u16;
            });
        }
    }
    ui.collapsing(tl!("Place and Size"), |ui| {
        for (label, n, least) in [("Left", &mut o.x, 0.0), ("Top", &mut o.y, 0.0), ("Width", &mut o.width, 0.0), ("Height", &mut o.height, 0.0)] {
            row(ui, tl!(label), |ui| {
                let mut points = *n as f32 / 10.0;
                let r = ui.add(egui::DragValue::new(&mut points).range(least..=160_000.0).max_decimals(1).suffix(" pt"));
                edit.typed(&r);
                if r.changed() {
                    *n = (points * 10.0).round() as i32;
                }
            });
        }
    });
}

fn named<'a>(at: usize, names: &[&'a str]) -> &'a str {
    names.get(at).copied().unwrap_or("")
}

/// The fields there are: the plan's, then the custom ones it has named or used.
fn fields_for(p: &Project, by: ReportBy, chart: bool) -> Vec<String> {
    let mut out: Vec<String> = report_data::field_names(by, chart).into_iter().map(str::to_owned).collect();
    let mut custom: BTreeSet<CustomField> = BTreeSet::new();
    match by {
        ReportBy::Tasks => {
            custom.extend(p.task_fields.keys());
            custom.extend(p.tasks.iter().flat_map(|t| t.details.custom.keys()));
        }
        ReportBy::Resources => {
            custom.extend(p.resource_fields.keys());
            custom.extend(p.resources.iter().flat_map(|r| r.details.custom.keys()));
        }
        ReportBy::Time | ReportBy::Project => {}
    }
    out.extend(custom.iter().map(ToString::to_string));
    out
}

fn title_of(p: &Project, by: ReportBy, field: &str) -> String {
    let table = if by == ReportBy::Resources { FieldTable::Resource } else { FieldTable::Task };
    CustomField::from_name(field).map_or_else(|| tl!(field).to_owned(), |f| p.field_name(table, f))
}

fn data_settings(ui: &mut egui::Ui, p: &Project, d: &mut ReportData, chart: bool, edit: &mut Edit) {
    let kinds =
        if chart { [ReportBy::Tasks, ReportBy::Resources, ReportBy::Time] } else { [ReportBy::Tasks, ReportBy::Resources, ReportBy::Project] };
    let name = |b: &ReportBy| tl!(named(*b as usize, &ReportBy::NAMES)).to_owned();
    if row(ui, tl!("Show by"), |ui| choose(ui, "Show by", &mut d.by, &kinds, name)) {
        // Another kind of row has other fields.
        let first = match (d.by, chart) {
            (ReportBy::Tasks, false) => vec!["Task Name", "Work"],
            (ReportBy::Resources, false) => vec!["Resource Name", "Work"],
            _ => vec!["Work"],
        };
        *d = ReportData { by: d.by, fields: first.into_iter().map(str::to_owned).collect(), ..ReportData::default() };
        edit.done = true;
    }
    let all = fields_for(p, d.by, chart);
    ui.add_space(4.0);
    ui.label(RichText::new(tl!("Fields")).strong());
    let mut change = None;
    let last = d.fields.len().saturating_sub(1);
    for (i, f) in d.fields.iter().enumerate() {
        let title = title_of(p, d.by, f);
        ui.horizontal(|ui| {
            for (sign, label, on) in [("⏶", "Move up", i > 0), ("⏷", "Move down", i < last), ("✖", "Remove", true)] {
                let r = ui.add_enabled(on, egui::Button::new(sign).small()).on_hover_text(tl!(label));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, format!("{} {title}", tl!(label))));
                if r.clicked() {
                    change = Some((i, label));
                }
            }
            ui.add(egui::Label::new(&title).truncate());
        });
    }
    if let Some((i, what)) = change {
        match what {
            "Move up" => d.fields.swap(i.saturating_sub(1), i),
            "Move down" if i < last => d.fields.swap(i, i.saturating_add(1)),
            _ => drop(d.fields.remove(i)),
        }
        edit.done = true;
    }
    let mut add = String::new();
    let label = |f: &String| if f.is_empty() { tl!("Add a field…").to_owned() } else { title_of(p, d.by, f) };
    if choose(ui, "Add a field", &mut add, &all, label) && !d.fields.contains(&add) {
        d.fields.push(add);
        edit.done = true;
    }
    if d.by == ReportBy::Project {
        return;
    }
    if d.by == ReportBy::Tasks {
        let levels: Vec<Option<u8>> = std::iter::once(None).chain((1..=9).map(Some)).collect();
        let name = |l: &Option<u8>| l.map_or_else(|| tl!("Every task").to_owned(), |n| i18n::fmt(tl!("Level {n}"), &[("n", &n.to_string())]));
        row(ui, tl!("Outline"), |ui| edit.chose(choose(ui, "Outline", &mut d.level, &levels, name)));
    }
    if d.by == ReportBy::Time {
        over_time(ui, d, edit);
    }
    // Any field sorts, groups and filters, drawn or not; time is filtered by task.
    let of = if d.by == ReportBy::Time { ReportBy::Tasks } else { d.by };
    let any = fields_for(p, of, false);
    filter(ui, p, of, &any, &mut d.filter, edit);
    if d.by != ReportBy::Time {
        keys(ui, p, of, "Group by", &any, &mut d.group, edit);
        keys(ui, p, of, "Sort by", &any, &mut d.sort, edit);
    }
}

fn over_time(ui: &mut egui::Ui, d: &mut ReportData, edit: &mut Edit) {
    let all = [
        None,
        Some(ReportPeriod::Days),
        Some(ReportPeriod::Weeks),
        Some(ReportPeriod::Months),
        Some(ReportPeriod::Quarters),
        Some(ReportPeriod::Years),
    ];
    let name = |x: &Option<ReportPeriod>| x.map_or_else(|| tl!("What fits").to_owned(), |x| tl!(named(x as usize, &ReportPeriod::NAMES)).to_owned());
    row(ui, tl!("Each"), |ui| edit.chose(choose(ui, "Each", &mut d.period, &all, name)));
    for (label, day) in [("From", &mut d.from), ("To", &mut d.to)] {
        row(ui, tl!(label), |ui| {
            // What is typed is kept here until it is left: half a date isn't one.
            let id = ui.scope_id().with(label);
            let shown = day.map(crate::dates::show).unwrap_or_default();
            let mut text = ui.data(|m| m.get_temp::<String>(id)).unwrap_or_else(|| shown.clone());
            let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(100.0).hint_text(tl!("The plan's")));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!(label)));
            if r.has_focus() {
                ui.data_mut(|m| m.insert_temp(id, text));
                edit.typing = true;
            } else if r.lost_focus() {
                ui.data_mut(|m| m.remove::<String>(id));
                match crate::dates::read(&text) {
                    _ if text.trim().is_empty() => *day = None,
                    Some(typed) => *day = Some(typed),
                    None => {}
                }
                edit.done = true;
            }
        });
    }
    let hint = tl!("From the progress records, not worked out from the plan as it is now");
    edit.chose(ui.checkbox(&mut d.recorded, tl!("As recorded")).on_hover_text(hint).changed());
}

fn keys(ui: &mut egui::Ui, p: &Project, by: ReportBy, label: &str, all: &[String], keys: &mut Vec<ReportKey>, edit: &mut Edit) {
    ui.add_space(4.0);
    ui.label(RichText::new(tl!(label)).strong());
    let choices: Vec<String> = std::iter::once(String::new()).chain(all.iter().cloned()).collect();
    let name = |f: &String| if f.is_empty() { tl!("None").to_owned() } else { title_of(p, by, f) };
    for i in 0..keys.len().saturating_add(1).min(3) {
        ui.push_id((label, i), |ui| {
            ui.horizontal(|ui| {
                let mut key = keys.get(i).cloned().unwrap_or(ReportKey { field: String::new(), descending: false });
                let mut changed = choose(ui, label, &mut key.field, &choices, name);
                if !key.field.is_empty() {
                    changed |= ui.checkbox(&mut key.descending, tl!("Descending")).changed();
                }
                if changed {
                    match (key.field.is_empty(), i < keys.len()) {
                        (true, true) => drop(keys.remove(i)),
                        (false, true) => {
                            if let Some(k) = keys.get_mut(i) {
                                *k = key;
                            }
                        }
                        (false, false) => keys.push(key),
                        (true, false) => {}
                    }
                    edit.done = true;
                }
            });
        });
    }
}

/// The tests, one a line: And with the line above, or Or to begin another list.
fn filter(ui: &mut egui::Ui, p: &Project, by: ReportBy, all: &[String], lists: &mut Vec<Vec<ReportTest>>, edit: &mut Edit) {
    ui.add_space(4.0);
    ui.label(RichText::new(tl!("Filter")).strong());
    let mut rows: Vec<(bool, ReportTest)> = lists.iter().flat_map(|l| l.iter().enumerate().map(|(i, t)| (i == 0, t.clone()))).collect();
    let (mut changed, mut gone) = (false, None);
    for (i, (or, test)) in rows.iter_mut().enumerate() {
        ui.push_id(("test", i), |ui| {
            if i > 0 {
                changed |= choose(ui, "And, or", or, &[false, true], |or| if *or { tl!("Or") } else { tl!("And") }.to_owned());
            }
            changed |= choose(ui, "Test", &mut test.field, all, |f| title_of(p, by, f));
            ui.horizontal(|ui| {
                changed |= choose(ui, "Is", &mut test.compare, &Compare::ALL, |c| tl!(c.name()).to_owned());
                let r = ui.add(egui::TextEdit::singleline(&mut test.value).char_limit(255).desired_width(70.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, tl!("Value")));
                edit.typed(&r);
                if r.lost_focus() && report_data::is_date(by, &test.field) {
                    test.value = crate::dates::typed(&test.value);
                }
                let r = ui.small_button("✖").on_hover_text(tl!("Remove"));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Remove the test")));
                if r.clicked() {
                    gone = Some(i);
                }
            });
        });
    }
    if let Some(i) = gone {
        // What came after it goes on where it began.
        let first = rows.remove(i).0;
        if let Some(next) = rows.get_mut(i).filter(|_| first) {
            next.0 = true;
        }
        changed = true;
    }
    if ui.button(tl!("Add a Test")).clicked() {
        rows.push((rows.is_empty(), ReportTest { field: all.first().cloned().unwrap_or_default(), compare: Compare::Equals, value: String::new() }));
        changed = true;
    }
    let mut out: Vec<Vec<ReportTest>> = Vec::new();
    for (or, test) in rows {
        match out.last_mut().filter(|_| !or) {
            Some(list) => list.push(test),
            None => out.push(vec![test]),
        }
    }
    *lists = out;
    edit.done |= changed;
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    /// What is typed is asked about before closing, kept by Save, and takes back nothing else.
    #[test]
    fn settings_still_being_typed_are_part_of_the_plan() {
        let mut s = projectcraft_engine::sample();
        s.run("report.create", &json!({"name": "A"})).unwrap();
        s.run("report.create", &json!({"name": "R"})).unwrap();
        s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Shape", "shape": "Ellipse", "x": 0, "y": 0}]})).unwrap();
        s.run("report.arrange", &json!({"report": "R", "objects": [1], "dx": 500})).unwrap();
        let mut a = App::new(s, None);
        a.show_report(Shown::Own("R".into()));
        assert!(!a.is_dirty());
        let was = a.session.project.report("R").unwrap().object(1).unwrap().clone();
        a.reports.draft = Some((was.clone(), ReportObject { title: "Typed".into(), ..was }));
        assert!(a.is_dirty());
        a.run("edit.undo", json!({}));
        a.commit_editing();
        let now = a.session.project.report("R").unwrap().object(1).unwrap().clone();
        assert_eq!((now.x, now.title.as_str()), (0, "Typed"), "the undone move stays undone");
        // The report printed is the one shown, wherever it is in the list.
        a.run("report.delete", json!({"report": "A"}));
        a.open_print(Printout::Own(0));
        a.run("edit.undo", json!({}));
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        a.print_dialog(&ctx);
        ctx.end_pass().textures_delta.clear();
        assert_eq!(a.printout, Printout::Own(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// A red square (drawn for this test).
    const PNG: &[u8] = include_bytes!("../tests/square.png");

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_by_label(label).click();
        h.run_steps(4);
    }

    /// Stored and linked from the menu; one from elsewhere shows once allowed; a plan saved elsewhere asks.
    #[test]
    fn pictures_are_added_allowed_and_included() {
        let dir = std::env::temp_dir().join(format!("projectcraft-ui-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plan")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let (file, away) = (dir.join("plan/site.png"), dir.join("away.png"));
        std::fs::write(&file, PNG).unwrap();
        std::fs::write(&away, PNG).unwrap();
        let mut s = projectcraft_engine::sample();
        s.run("report.create", &json!({"name": "R"})).unwrap();
        s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": "../away.png"}]})).unwrap();
        let mut app = App::new(s, Some(dir.join("plan/p.projectcraft")));
        app.show_report(Shown::Own("R".into()));
        let mut h = Harness::builder().with_size(egui::vec2(1300.0, 1000.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(4);
        for (label, request) in [("From File…", FileRequest::Picture), ("Link to File…", FileRequest::LinkPicture)] {
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Picture").click();
            h.run_steps(4);
            click(&mut h, label);
            assert_eq!(h.state_mut().take_file_request(), Some(request));
            h.state_mut().file_picked(request, Some(file.clone()));
            h.run_steps(4);
        }
        let shown = |h: &Harness<App>| {
            let p = &h.state().session.project;
            p.report_pictures().map(|q| (q.picture.is_some(), q.link.clone())).collect::<Vec<_>>()
        };
        assert_eq!(shown(&h), [(false, Some("../away.png".into())), (true, None), (false, Some("site.png".into()))]);
        assert!(h.state().status.starts_with("Linked"), "{}", h.state().status);
        click(&mut h, "Show Them…");
        h.get_by_label("../away.png");
        click(&mut h, "Show Them");
        assert!(h.query_by_label("Show Them…").is_none() && h.state().session.missing_links().is_empty());
        // Cut and pasted, with its bytes.
        let id = h.state().session.project.pictures[0].id.clone();
        let p = &h.state().session.project;
        let stored: BTreeSet<u32> =
            p.reports[0].objects.iter().filter(|o| matches!(&o.kind, ObjectKind::Picture(q) if q.picture.is_some())).map(|o| o.id).collect();
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        copy(&ctx, &h.state().session, &p.reports[0], &stored);
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
        let Some(egui::OutputCommand::CopyText(text)) = out.platform_output.commands.pop() else { panic!("copied") };
        let list: Vec<u32> = stored.into_iter().collect();
        assert!(h.state_mut().run("report.deleteObjects", json!({"report": "R", "objects": list})) && h.state().session.project.pictures.is_empty());
        let (objects, pictures, folder) = pasted(&text).unwrap();
        assert_eq!(folder, h.state().session.links_from());
        h.state_mut().add_objects("R", objects, pictures);
        assert_eq!(h.state().session.project.pictures[0].id, id);
        h.state_mut().run("edit.undo", json!({}));
        h.state_mut().run("edit.undo", json!({}));
        // Saved elsewhere: asked first, and kept as links or stored.
        h.state_mut().file_picked(FileRequest::SaveAs, Some(dir.join("copy.projectcraft")));
        h.run_steps(4);
        assert!(h.state().is_asking() && !dir.join("copy.projectcraft").exists());
        click(&mut h, "Keep Links");
        assert_eq!(shown(&h).iter().filter_map(|(_, l)| l.as_deref()).collect::<Vec<_>>(), ["away.png", "plan/site.png"]);
        assert!(h.state().session.missing_links().is_empty() && !h.state().is_dirty());
        h.state_mut().file_picked(FileRequest::SaveAs, Some(dir.join("whole.projectcraft")));
        h.run_steps(4);
        click(&mut h, "Include Them");
        let whole = projectcraft_engine::Session::open(&dir.join("whole.projectcraft")).unwrap().project;
        assert!(whole.report_pictures().all(|q| q.link.is_none()) && whole.pictures.len() == 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
