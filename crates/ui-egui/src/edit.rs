//! Editing: cut, copy and paste tasks, here or to and from another program, and Fill Down.

use projectcraft_engine::model::{Font, MarkColour, TaskId};
use serde_json::json;
use std::collections::BTreeSet;

use crate::bar_styles::PARTS;
use crate::find::{FIND, GO_TO};
use crate::ribbon::{button, menu};
use crate::{App, icons};

const FILL_DOWN: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::D);

impl App {
    fn selected(&self) -> Vec<TaskId> {
        self.sel.ids(&self.order())
    }

    pub(crate) fn clipboard_group(&mut self, ui: &mut egui::Ui) {
        let keys = |key| egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
        let (sheet, count) = (self.view.is_gantt(), self.selected().len());
        let ctx = ui.ctx().clone();
        ui.vertical(|ui| {
            if button(ui, icons::PASTE, sheet, tl!("Paste"), "", Some(&keys(egui::Key::V))) {
                // The text comes back as a paste, as Ctrl+V's does.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            if button(ui, icons::CUT, sheet && count > 0, tl!("Cut"), "", Some(&keys(egui::Key::X))) {
                self.copy_rows(&ctx, true);
            }
            if button(ui, icons::COPY, sheet && count > 0, tl!("Copy"), "", Some(&keys(egui::Key::C))) {
                self.copy_rows(&ctx, false);
            }
        });
        ui.vertical(|ui| {
            if button(ui, icons::FILL_DOWN, sheet && count > 1, tl!("Fill Down"), "", Some(&FILL_DOWN)) {
                self.fill(false);
            }
            if button(ui, icons::FILL_UP, sheet && count > 1, tl!("Fill Up"), tl!("The last selected row's cell into those above it"), None) {
                self.fill(true);
            }
            let tip = tl!("Give the next task you click this one's colours and font");
            if button(ui, icons::FORMAT_PAINTER, sheet && count > 0, tl!("Format Painter"), tip, None) {
                self.painter = self.selected().first().copied();
                self.status = tl!("Click the task to look the same").to_owned();
            }
        });
    }

    pub(crate) fn find_group(&mut self, ui: &mut egui::Ui) {
        let sheet = self.view.is_gantt();
        ui.vertical(|ui| {
            if button(ui, icons::FIND, sheet, tl!("Find and Replace…"), "", Some(&FIND)) {
                self.open_find();
            }
            if button(ui, icons::GO_TO, sheet, tl!("Go To…"), "", Some(&GO_TO)) {
                self.open_go_to();
            }
            let count = self.selected().len();
            if button(ui, icons::SCROLL_TO, sheet && count > 0, tl!("Scroll to Task"), tl!("Show the selected task's bar"), None) {
                self.scroll_to_task();
            }
        });
    }

    fn scroll_to_task(&mut self) {
        let first = self.selected().first().copied();
        let dates = first.and_then(|id| self.session.schedule.as_ref().ok()?.tasks.get(&id).copied());
        (self.reveal, self.reveal_date) = (first, dates.map(|d| d.start));
    }

    pub(crate) fn colours_group(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(self.view.is_gantt() && !self.selected().is_empty(), |ui| {
            ui.vertical(|ui| {
                menu(ui, icons::TEXT_COLOUR, tl!("Text Colour"), |ui| self.colour_menu(ui, "colour"));
                menu(ui, icons::HIGHLIGHT, tl!("Highlight"), |ui| self.colour_menu(ui, "highlight"));
                menu(ui, icons::BAR_COLOUR, tl!("Bar Colour"), |ui| self.colour_menu(ui, "bar"));
            });
            ui.vertical(|ui| {
                menu(ui, icons::FONT, tl!("Font"), |ui| self.font_menu(ui));
                menu(ui, icons::CLEAR, tl!("Clear"), |ui| {
                    for what in ["Formatting", "Notes", "Hyperlinks", "All"] {
                        if ui.button(tl!(what)).clicked() {
                            let ids: Vec<u32> = self.selected().iter().map(|id| id.0).collect();
                            self.run("task.clear", json!({"ids": ids, "what": what}));
                            ui.close();
                        }
                    }
                });
            });
        });
    }

    pub(crate) fn recurring_item(&mut self, ui: &mut egui::Ui) {
        if button(ui, icons::RECURRING, self.view.is_gantt(), tl!("Recurring Task…"), tl!("A summary with a task for each day it falls on"), None) {
            self.open_recurring();
        }
    }

    /// How the first selected task's text is written; the menu and the keys change that for all of them.
    fn font_shown(&self) -> Option<Font> {
        let (id, p) = (*self.selected().first()?, &self.session.project);
        let dates = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id));
        Some(p.text_font(p.task(id).ok()?, dates, p.is_summary(id)))
    }

    fn set_font(&mut self, font: serde_json::Value) {
        let ids: Vec<u32> = self.selected().iter().map(|id| id.0).collect();
        self.run("task.setColours", json!({"ids": ids, "font": font}));
    }

    fn font_menu(&mut self, ui: &mut egui::Ui) {
        let Some(mut font) = self.font_shown() else { return };
        if ui.button(tl!("Automatic")).on_hover_text(tl!("As this kind of task is written")).clicked() {
            self.set_font(serde_json::Value::Null);
            ui.close();
        }
        for ((part, on), (_, name, key)) in font.parts().into_iter().zip(PARTS) {
            let keys = ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key));
            if ui.checkbox(on, tl!(name)).on_hover_text(keys).changed() {
                self.set_font(json!({part: *on}));
                ui.close();
            }
        }
    }

    /// Ctrl+B, Ctrl+I and Ctrl+U.
    fn font_keys(&mut self, ctx: &egui::Context) {
        let Some(mut font) = self.font_shown() else { return };
        for ((part, on), (_, _, key)) in font.parts().into_iter().zip(PARTS) {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key)) {
                self.set_font(json!({part: !*on}));
            }
        }
    }

    /// The selected tasks' colour, of their text, behind it or of their bars.
    fn colour_menu(&mut self, ui: &mut egui::Ui, part: &str) {
        let t = crate::theme::Tokens::get(ui.ctx());
        let mut chosen = ui.button(tl!("Automatic")).clicked().then_some("Automatic");
        for c in MarkColour::ALL {
            if ui.button(egui::RichText::new(tl!(c.name())).color(crate::indicator::fill(&t, c))).clicked() {
                chosen = Some(c.name());
            }
        }
        if let Some(name) = chosen {
            let ids: Vec<u32> = self.selected().iter().map(|id| id.0).collect();
            self.run("task.setColours", json!({"ids": ids, part: name}));
            ui.close();
        }
    }

    /// Ctrl+C, Ctrl+X, Ctrl+V and Ctrl+D on the task sheet, with no cell being typed in.
    pub(crate) fn clipboard_keys(&mut self, ctx: &egui::Context) {
        self.font_keys(ctx);
        self.link_keys(ctx);
        let (mut copy, mut cut, mut paste) = (false, false, None);
        let fill = ctx.input_mut(|i| {
            i.events.retain(|e| {
                match e {
                    egui::Event::Copy => copy = true,
                    egui::Event::Cut => cut = true,
                    egui::Event::Paste(text) => paste = Some(text.clone()),
                    _ => return true,
                }
                false
            });
            i.consume_shortcut(&FILL_DOWN)
        });
        let (find, go_to) = ctx.input_mut(|i| (i.consume_shortcut(&FIND), i.consume_shortcut(&GO_TO)));
        if find {
            self.open_find();
        }
        if go_to {
            self.open_go_to();
        }
        if copy || cut {
            self.copy_rows(ctx, cut);
        }
        if let Some(text) = paste {
            self.paste_rows(&text);
        }
        if fill {
            self.fill(false);
        }
    }

    pub(crate) fn copy_rows(&mut self, ctx: &egui::Context, cut: bool) {
        let ids = self.selected();
        if ids.is_empty() {
            return;
        }
        let order = self.order();
        let at = self.sel.cursor.and_then(|c| order.iter().position(|t| *t == c));
        let params = json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>(), "table": self.table.title(&self.session.project)});
        if self.run(if cut { "edit.cut" } else { "edit.copy" }, params) {
            if let Some(text) = self.session.clipboard_text() {
                ctx.copy_text(text.to_owned());
            }
            if cut {
                self.sel.prune(&self.order(), at);
            }
        }
    }

    /// The tasks `text` holds, above the focused row, which are then the ones selected.
    fn paste_rows(&mut self, text: &str) {
        let before: BTreeSet<TaskId> = self.session.project.tasks.iter().map(|t| t.id).collect();
        let mut params = json!({"rows": text});
        if let (Some(c), Some(o)) = (self.sel.cursor, params.as_object_mut()) {
            o.insert("before".into(), c.0.into());
        }
        if self.run("edit.paste", params) {
            let new: Vec<TaskId> = self.session.project.tasks.iter().map(|t| t.id).filter(|id| !before.contains(id)).collect();
            self.sel.select_all(&new);
        }
    }

    /// The top selected row's cell into the selected rows under it, or the last one's into those
    /// above: one undo step.
    fn fill(&mut self, up: bool) {
        let mut ids = self.selected();
        if up {
            ids.reverse();
        }
        let Some((first, rest)) = ids.split_first() else { return };
        let field = self.field;
        let Some(text) = self.cell_text(*first, field) else {
            self.status = tl!("This cell is worked out, so it can't be filled into others").to_owned();
            return;
        };
        self.commit_all(rest.iter().map(|id| (*id, field, text.clone())).collect());
    }

    /// Several cells typed as one undo step; the ones that can't be typed in are passed over. The
    /// status line has the first that was refused.
    pub(crate) fn commit_all(&mut self, cells: Vec<(TaskId, crate::Field, String)>) {
        let mark = self.session.begin_group();
        let mut refused = None;
        for (id, field, text) in cells {
            if self.cell_text(id, field).is_some() {
                self.status.clear();
                self.commit(id, field, text);
                if refused.is_none() && !self.status.is_empty() {
                    refused = Some(std::mem::take(&mut self.status));
                }
            }
        }
        self.session.end_group(mark);
        self.status = refused.unwrap_or_default();
    }
}
