//! The Edit menu: cut, copy and paste tasks, here or to and from another program, and Fill Down.

use projectcraft_engine::model::{MarkColour, TaskId};
use serde_json::json;
use std::collections::BTreeSet;

use crate::App;
use crate::find::{FIND, GO_TO};

const FILL_DOWN: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::D);

impl App {
    fn selected(&self) -> Vec<TaskId> {
        self.sel.ids(&self.order())
    }

    pub(crate) fn edit_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tl!("Edit"), |ui| {
            let keys = |key| egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
            let sheet = self.view.is_gantt();
            let some = sheet && !self.selected().is_empty();
            let mut item = |on: bool, name: &str, key: egui::KeyboardShortcut| {
                let button = egui::Button::new(name).shortcut_text(ui.ctx().format_shortcut(&key));
                ui.add_enabled(on, button).clicked()
            };
            let (cut, copy) = (item(some, tl!("Cut"), keys(egui::Key::X)), item(some, tl!("Copy"), keys(egui::Key::C)));
            let paste = item(sheet, tl!("Paste"), keys(egui::Key::V));
            let fill = item(sheet && self.selected().len() > 1, tl!("Fill Down"), FILL_DOWN);
            let (find, go_to) = (item(sheet, tl!("Find and Replace…"), FIND), item(sheet, tl!("Go To…"), GO_TO));
            let ctx = ui.ctx().clone();
            if cut || copy {
                self.copy_rows(&ctx, cut);
            } else if paste {
                // The text comes back as a paste, as Ctrl+V's does.
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            } else if fill {
                self.fill_down();
            } else if find {
                self.open_find();
            } else if go_to {
                self.open_go_to();
            }
            ui.separator();
            ui.add_enabled_ui(some, |ui| {
                ui.menu_button(tl!("Text Colour"), |ui| self.colour_menu(ui, "colour"));
                ui.menu_button(tl!("Bar Colour"), |ui| self.colour_menu(ui, "bar"));
            });
            ui.separator();
            let why = tl!("A summary with a task for each day it falls on");
            if ui.add_enabled(sheet, egui::Button::new(tl!("Recurring Task…"))).on_hover_text(why).clicked() {
                self.open_recurring();
            }
        });
    }

    /// The selected tasks' colour, of their text or their bars.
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
            self.fill_down();
        }
    }

    fn copy_rows(&mut self, ctx: &egui::Context, cut: bool) {
        let ids = self.selected();
        if ids.is_empty() {
            return;
        }
        let order = self.order();
        let at = self.sel.cursor.and_then(|c| order.iter().position(|t| *t == c));
        let params = json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>(), "table": self.table.name()});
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

    /// The top selected row's cell into the selected rows under it: one undo step.
    fn fill_down(&mut self) {
        let ids = self.selected();
        let Some((first, rest)) = ids.split_first() else { return };
        let field = self.field;
        let Some(text) = self.cell_text(*first, field) else {
            self.status = tl!("This cell is worked out, so it can't be filled down").to_owned();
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
