//! Project ▸ Link to Another Plan's Task…, and Project ▸ Links Between Projects…: the tasks of
//! other plans here, and how they are there now, to take or leave.

use std::path::{Path, PathBuf};

use egui::RichText;
use projectcraft_engine::Session;
use projectcraft_engine::model::{ExternalChange, Manual, TaskId};
use serde_json::json;

use crate::files::FileRequest;
use crate::theme::Tokens;
use crate::{App, i18n};

/// The most tasks listed at once; the search finds the others.
const MAX_LISTED: usize = 200;
const NAME_WIDTH: f32 = 230.0;

pub(crate) enum ExternalForm {
    /// Choosing the task of the plan at `path` that `successor` follows.
    Link { path: PathBuf, successor: TaskId, tasks: Vec<(TaskId, String, String)>, find: String, chosen: Option<TaskId>, kind: usize, lag: String },
    /// The tasks of other plans, and how those of the plan at the path are there now.
    List(Option<(PathBuf, Vec<ExternalChange>)>),
    /// This plan is saved: whether to save those inserted in it and changed here too.
    Save,
}

const KINDS: [(&str, &str); 4] = [("FS", "Finish-to-Start"), ("SS", "Start-to-Start"), ("FF", "Finish-to-Finish"), ("SF", "Start-to-Finish")];

fn dates(m: &Manual) -> String {
    let day = |m: Option<projectcraft_engine::model::Moment>| m.map(|m| crate::dates::show(m.date)).unwrap_or_default();
    format!("{} – {}", day(m.start), day(m.finish))
}

fn name_cell(ui: &mut egui::Ui, name: &str) {
    ui.scope(|ui| {
        ui.set_width(NAME_WIDTH);
        ui.add(egui::Label::new(name).truncate());
    });
}

impl App {
    /// The plan to link to is picked: its tasks are listed to choose from.
    pub(crate) fn link_to_plan(&mut self, path: &Path) {
        let Some(successor) = self.sel.cursor else { return };
        if self.is_open_plan(path) {
            return;
        }
        match Session::open_any(path) {
            Ok(other) => {
                let s = other.schedule.as_ref().ok();
                let day = |id| s.and_then(|s| s.tasks.get(&id)).map_or_else(String::new, |d| crate::dates::span(d.start, d.finish));
                let tasks = other.project.tasks.iter().map(|t| (t.id, t.name.clone(), day(t.id))).collect();
                let (find, lag) = (String::new(), String::new());
                self.external = Some(ExternalForm::Link { path: path.to_owned(), successor, tasks, find, chosen: None, kind: 0, lag });
            }
            Err(e) => self.status = i18n::fmt(tl!("Couldn't open the other plan: {error}"), &[("error", &e.to_string())]),
        }
    }

    /// The plan to check the links against is picked.
    pub(crate) fn check_links_with(&mut self, path: &Path) {
        if self.is_open_plan(path) {
            return;
        }
        match self.session.external_changes(path) {
            Ok(list) => self.external = Some(ExternalForm::List(Some((path.to_owned(), list)))),
            Err(e) => self.status = i18n::fmt(tl!("Couldn't check the links: {error}"), &[("error", &e.to_string())]),
        }
    }

    /// The plan whose tasks follow this one's is picked: they get rows here.
    pub(crate) fn show_followers(&mut self, path: &Path) {
        let Some(name) = self.path.as_deref().map(crate::import_report::file_name) else { return };
        if self.is_open_plan(path) {
            return;
        }
        if self.run("project.showFollowers", json!({"path": path.display().to_string(), "name": name})) {
            self.check_links_with(path);
        } else {
            self.status = i18n::fmt(tl!("Couldn't show what follows: {error}"), &[("error", &self.status)]);
        }
    }

    /// The plan to insert is picked: it goes above the task at the cursor, or at the end.
    pub(crate) fn insert_project(&mut self, path: &Path) {
        if self.is_open_plan(path) {
            return;
        }
        let mut params = json!({"path": path.display().to_string()});
        if let (Some(o), Some(id)) = (params.as_object_mut(), self.sel.cursor) {
            o.insert("before".into(), json!(id.0));
        }
        let file = crate::import_report::file_name(path);
        self.status = if self.run("project.insertProject", params) {
            i18n::fmt(tl!("{file} inserted, as it is now"), &[("file", &file)])
        } else {
            i18n::fmt(tl!("Couldn't insert the project: {error}"), &[("error", &self.status)])
        };
    }

    /// After a save: asks about the inserted plans changed here, if any.
    pub(crate) fn offer_inserted(&mut self) {
        if !self.session.project.held_plans().is_empty() {
            self.external = Some(ExternalForm::Save);
        }
    }

    /// Saves the inserted plans changed here to their own files, then this one, which holds the
    /// changes until then.
    fn save_inserted(&mut self) {
        self.session.set_folder(self.path.as_deref().and_then(Path::parent));
        let plans: Vec<String> = self.session.project.held_plans().into_iter().map(str::to_owned).collect();
        let mut failed = Vec::new();
        for name in &plans {
            // Not under another window that has it open.
            let lock = self.session.plan_path(name).map(|p| self.hold(&p)).transpose();
            match lock {
                Err(why) => failed.push(why),
                Ok(_lock) => {
                    if !self.run("project.saveInserted", json!({"name": name})) {
                        failed.push(self.status.clone());
                    }
                }
            }
        }
        if failed.len() < plans.len()
            && let Some(own) = self.path.clone()
            && let Err(e) = self.write_file(&own)
        {
            failed.push(e.to_string());
        }
        self.status = match failed.is_empty() {
            true => tl!("Saved, with the inserted projects").to_owned(),
            false => i18n::fmt(tl!("Couldn't save every inserted project: {error}"), &[("error", &failed.join("; "))]),
        };
    }

    /// Whether it is done.
    fn save_form(&mut self, ui: &mut egui::Ui, t: &Tokens) -> bool {
        ui.heading(tl!("Save the inserted projects too?"));
        ui.label(tl!("Tasks of these projects were changed here. Until they are saved to their own files, the changes are only in this plan."));
        ui.add_space(6.0);
        for name in self.session.project.held_plans() {
            ui.label(RichText::new(projectcraft_engine::model::file_name(name)).color(t.text_dim));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let save = ui.button(tl!("Save to Their Files")).clicked();
            if save {
                self.save_inserted();
            }
            ui.button(tl!("Keep Them Here")).clicked() || save
        })
        .inner
    }

    pub(crate) fn external_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.external.take() else { return };
        let t = Tokens::get(ctx);
        let modal = egui::Modal::new(egui::Id::unique("external")).show(ctx, |ui| {
            ui.set_width(680.0_f32.min(ctx.content_rect().width() - 60.0));
            let height = (ctx.content_rect().height() - 280.0).max(140.0);
            match &mut form {
                ExternalForm::Link { .. } => self.link_form(ui, &t, height, &mut form),
                ExternalForm::List(checked) => self.link_list(ui, &t, height, checked),
                ExternalForm::Save => self.save_form(ui, &t),
            }
        });
        if !modal.inner && !modal.should_close() {
            self.external = Some(form);
        }
    }

    /// Whether it is done.
    fn link_form(&mut self, ui: &mut egui::Ui, t: &Tokens, height: f32, form: &mut ExternalForm) -> bool {
        let ExternalForm::Link { path, successor, tasks, find, chosen, kind, lag } = form else { return true };
        ui.heading(tl!("Link to Another Plan's Task"));
        let name = self.session.project.task(*successor).map_or("", |t| t.name.as_str());
        let file = crate::import_report::file_name(path);
        ui.label(RichText::new(i18n::fmt(tl!("What in {file} must {task} follow?"), &[("file", &file), ("task", name)])).color(t.text_dim));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let l = ui.label(tl!("Find"));
            ui.add(egui::TextEdit::singleline(find).desired_width(NAME_WIDTH)).labelled_by(l.id);
        });
        let wanted = find.trim().to_lowercase();
        let matching = tasks.iter().filter(|(_, name, _)| wanted.is_empty() || name.to_lowercase().contains(&wanted));
        egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(ui, |ui| {
            for (n, (id, name, dates)) in matching.enumerate() {
                if n >= MAX_LISTED {
                    ui.label(RichText::new(tl!("More: type part of a name to find it")).color(t.text_dim));
                    break;
                }
                ui.horizontal(|ui| {
                    ui.radio_value(chosen, Some(*id), name);
                    ui.label(RichText::new(dates).color(t.text_dim));
                });
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let l = ui.label(tl!("Type"));
            let shown = KINDS.get(*kind).map_or("", |k| k.1);
            let combo = egui::ComboBox::from_id_salt("external_kind").selected_text(tl!(shown)).show_ui(ui, |ui| {
                for (i, (_, name)) in KINDS.iter().enumerate() {
                    ui.selectable_value(kind, i, tl!(*name));
                }
            });
            combo.response.labelled_by(l.id);
            let l = ui.label(tl!("Lag"));
            ui.add(egui::TextEdit::singleline(lag).hint_text("0d").desired_width(60.0)).labelled_by(l.id);
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(chosen.is_some(), egui::Button::new(tl!("Link"))).clicked() {
                let mut params = json!({"id": successor.0, "path": path.display().to_string(), "type": KINDS.get(*kind).map_or("FS", |k| k.0)});
                if let (Some(o), Some(id)) = (params.as_object_mut(), *chosen) {
                    o.insert("predecessor".into(), json!(id.0));
                    if !lag.trim().is_empty() {
                        o.insert("lag".into(), json!(lag.trim()));
                    }
                }
                if self.run("task.linkExternal", params) {
                    self.status = i18n::fmt(tl!("Linked to {file}, at its dates now"), &[("file", &file)]);
                    return true;
                }
            }
            let cancel = ui.button(tl!("Cancel")).clicked();
            ui.label(RichText::new(&self.status).color(t.text_dim));
            cancel
        })
        .inner
    }

    /// Whether it is done.
    fn link_list(&mut self, ui: &mut egui::Ui, t: &Tokens, height: f32, checked: &mut Option<(PathBuf, Vec<ExternalChange>)>) -> bool {
        ui.heading(tl!("Links Between Projects"));
        let text = tl!("Tasks of other plans are held at the dates they had when last looked at. Choose their plan to see what has changed there.");
        ui.label(RichText::new(text).color(t.text_dim));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            egui::Grid::new("external").num_columns(4).striped(true).spacing([14.0, 4.0]).show(ui, |ui| {
                for h in ["Task Name", "Plan", "Here", "There now"] {
                    ui.label(RichText::new(tl!(h)).strong());
                }
                ui.end_row();
                for task in
                    self.session.project.tasks.iter().filter(|t| t.is_external() && (!t.is_inserted() || t.is_inserted_project())).take(MAX_LISTED)
                {
                    let Some(x) = &task.details.external else { continue };
                    name_cell(ui, &task.name);
                    ui.label(crate::import_report::file_name(Path::new(&x.plan.replace('\\', "/"))));
                    let here = if task.is_inserted_project() { Some(self.session.project.inserted_dates(task.id)) } else { task.manual };
                    ui.label(here.as_ref().map(dates).unwrap_or_default());
                    let change = checked.as_ref().and_then(|(_, list)| list.iter().find(|c| c.id == task.id));
                    match change {
                        _ if x.held.is_some() => ui.label(tl!("changed here, not saved there")),
                        None => ui.label(RichText::new(tl!("not checked")).color(t.text_dim)),
                        Some(c) if c.is_same() => ui.label(tl!("the same")),
                        Some(ExternalChange { now: None, .. }) => ui.label(RichText::new(tl!("no longer there")).color(t.warning)),
                        Some(ExternalChange { now: Some((name, there)), was, .. }) if *name == task.name && there == was => ui.label(tl!("changed")),
                        Some(ExternalChange { now: Some((name, there)), .. }) if *name == task.name => ui.label(dates(there)),
                        Some(ExternalChange { now: Some((name, there)), .. }) => ui.label(format!("{name}, {}", dates(there))),
                    };
                    ui.end_row();
                }
            });
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(tl!("Check a Plan…")).clicked() {
                self.file_request = Some(FileRequest::CheckLinks);
            }
            let tip =
                tl!("Give the tasks of another plan that follow this one's a row here. This plan must have been saved, and linked to from there");
            let saved = self.path.is_some();
            if ui.add_enabled(saved, egui::Button::new(tl!("Show What Follows…"))).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
                self.file_request = Some(FileRequest::Followers);
            }
            let changed = checked.as_ref().filter(|(_, list)| list.iter().any(|c| !c.is_same() && c.now.is_some()));
            let held = !self.session.project.held_plans().is_empty();
            let save = held && ui.button(tl!("Save to Their Files")).clicked();
            // Of the plan checked: what was changed here goes.
            let drops = checked.as_ref().is_some_and(|(_, list)| {
                let of = |c: &ExternalChange| self.session.project.task(c.id).ok()?.details.external.as_ref()?.held.as_ref();
                list.iter().any(|c| of(c).is_some())
            });
            let accept = if drops { tl!("Drop the Changes Made Here") } else { tl!("Accept Changes") };
            if ui.add_enabled(changed.is_some(), egui::Button::new(accept)).clicked()
                && let Some((path, _)) = changed
            {
                let path = path.clone();
                if self.run("project.updateExternal", json!({"path": path.display().to_string(), "dropChanges": drops})) {
                    self.check_links_with(&path);
                    // Shown again as it is now.
                    if let Some(ExternalForm::List(now)) = self.external.take() {
                        *checked = now;
                    }
                }
            }
            if save {
                self.save_inserted();
                *checked = None;
            }
            ui.button(tl!("Close")).clicked()
        })
        .inner
    }
}
