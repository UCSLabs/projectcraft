//! The start screen: a blank project, one from a template or another plan, or one worked on
//! lately. Shown when the program starts with no file, unless turned off, and by
//! File ▸ New from a Template….

use egui::RichText;
use projectcraft_engine::TEMPLATES;

use crate::App;
use crate::files::Then;
use crate::theme::Tokens;

/// Whether it shows at the start, and what has changed for the shell to keep.
#[derive(Default)]
pub(crate) struct StartScreen {
    pub open: bool,
    at_start: bool,
    changed: bool,
}

/// A wide button of a name over a line about it.
fn tile(ui: &mut egui::Ui, name: &str, about: &str, dim: crate::theme::Colour) -> bool {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::FontId::new(font.size - 1.5, font.family.clone());
    let mut text = egui::text::LayoutJob::default();
    text.append(name, 0.0, egui::TextFormat::simple(font, ui.visuals().text_color()));
    text.append(&format!("\n{about}"), 0.0, egui::TextFormat::simple(small, dim));
    let size = egui::vec2((ui.available_width() - 4.0).max(100.0), 44.0);
    let left = egui::Layout::left_to_right(egui::Align::Center).with_main_justify(true).with_main_align(egui::Align::Min);
    let r = ui.allocate_ui_with_layout(size, left, |ui| ui.add(egui::Button::new(text).min_size(size))).inner;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    r.clicked()
}

impl App {
    /// For the shell, when it starts: whether the start screen shows, as last chosen.
    pub fn show_start_screen(&mut self, on: bool) {
        self.start = StartScreen { open: on, at_start: on, changed: false };
    }

    /// For the shell, when it starts with a file.
    pub fn close_start_screen(&mut self) {
        self.start.open = false;
    }

    /// Whether it shows at the start, if that changed since the last call (for the shell to keep).
    pub fn take_start_screen_changed(&mut self) -> Option<bool> {
        std::mem::take(&mut self.start.changed).then_some(self.start.at_start)
    }

    /// A new project from the template at `index`, starting today.
    pub(crate) fn new_from_template(&mut self, index: usize) {
        let Some(t) = TEMPLATES.get(index) else { return };
        match t.start(self.today.unwrap_or(self.session.project.start)) {
            Ok(session) => {
                self.start_new(session);
                self.unsaved_import = true;
                self.status = crate::i18n::fmt(tl!("Started a new project from {file}; Save keeps it"), &[("file", tl!(t.name))]);
            }
            Err(e) => self.status = crate::i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &e.to_string())]),
        }
    }

    pub(crate) fn start_screen(&mut self, ctx: &egui::Context) {
        // An offer to recover work comes first.
        if !self.start.open || self.recovery_offered() {
            return;
        }
        let t = Tokens::get(ctx);
        let mut then = None;
        let modal = egui::Modal::new(egui::Id::unique("start")).show(ctx, |ui| {
            ui.set_width(640.0_f32.min(ctx.content_rect().width() - 40.0));
            ui.heading(tl!("Start a Project"));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 150.0).max(160.0)).show(ui, |ui| {
                let mut tiles = vec![
                    (tl!("Blank Project"), tl!("An empty plan, starting today"), Then::New),
                    (tl!("From Another Plan…"), tl!("Its tasks and resources, with no progress"), Then::NewFrom(None)),
                ];
                tiles.extend(TEMPLATES.iter().enumerate().map(|(i, t)| (tl!(t.name), tl!(t.about), Then::Template(i))));
                for pair in tiles.chunks(2) {
                    ui.columns(2, |sides| {
                        for (ui, (name, about, to)) in sides.iter_mut().zip(pair) {
                            if tile(ui, name, about, t.text_dim) {
                                then = Some(to.clone());
                            }
                        }
                    });
                }
                ui.add_space(10.0);
                ui.label(RichText::new(tl!("Recent")).strong());
                if self.recent.is_empty() {
                    ui.label(RichText::new(tl!("Plans you open or save are listed here")).color(t.text_dim));
                }
                for p in &self.recent {
                    let name = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
                    if ui.link(name).on_hover_text(p.display().to_string()).clicked() {
                        then = Some(Then::Open(Some(p.clone())));
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tl!("Open…")).clicked() {
                    then = Some(Then::Open(None));
                }
                let close = ui.button(tl!("Close")).clicked();
                if self.windows && ui.checkbox(&mut self.start.at_start, tl!("Show this when ProjectCraft starts")).changed() {
                    self.start.changed = true;
                }
                close
            })
            .inner
        });
        if modal.inner || then.is_some() || modal.should_close() {
            self.start.open = false;
        }
        if let Some(then) = then {
            self.request(then);
        }
    }
}
