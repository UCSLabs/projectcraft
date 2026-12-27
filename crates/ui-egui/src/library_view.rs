//! The owner's report library in the window: keeping a report there, using, renaming and deleting
//! one, and sharing one by its file or from another plan. Each is a command; what is asked before one
//! is here.

use std::path::{Path, PathBuf};

use egui::RichText;
use projectcraft_engine::Session;
use projectcraft_engine::library::{Library, REPORT_EXTENSION, ReportFile, Shelf};
use projectcraft_engine::model::CustomReport;
use serde_json::{Value, json};

use crate::files::FileRequest;
use crate::report_view::{Form, Shown};
use crate::theme::Tokens;
use crate::{App, i18n};

/// A command waiting for an answer.
#[derive(Debug, Clone)]
pub(crate) struct Waiting {
    command: &'static str,
    params: Value,
    /// What the report is called where it comes from.
    name: String,
}

pub(crate) enum Ask {
    /// The library itself: what is in it, which is picked, and the name typed for that one.
    Shelf { shelf: Shelf, picked: Option<String>, name: String, delete: bool },
    /// There is one of that name.
    Clash(Waiting),
    /// Whether the report's linked pictures go with it.
    Links(Waiting),
    /// Which of another plan's reports.
    From { path: PathBuf, names: Vec<String> },
    /// Fields called something else here.
    Fields(String),
}

fn has_links(r: &CustomReport) -> bool {
    r.objects.iter().any(|o| matches!(&o.kind, projectcraft_engine::model::ObjectKind::Picture(q) if q.link.is_some()))
}

impl App {
    /// Where the owner's reports for every plan are kept.
    pub fn keep_library(&mut self, folder: PathBuf) {
        self.session.set_library(Some(Library::new(folder)));
    }

    pub(crate) fn library_names(&self) -> Vec<String> {
        self.session.library().map(|l| l.list().reports.into_iter().map(|(name, _)| name).collect()).unwrap_or_default()
    }

    /// What the shelf shows, read again: another page of the browser changed it, or it couldn't be written.
    pub fn library_changed(&mut self) {
        let names = self.library_names();
        if let Some(Ask::Shelf { shelf, picked, delete, .. }) = &mut self.reports.ask {
            *shelf = self.session.library().map(|l| l.list()).unwrap_or_default();
            if picked.as_ref().is_some_and(|p| !names.contains(p)) {
                (*picked, *delete) = (None, false);
            }
        }
        if let Some(Form::New { library, from, .. }) = &mut self.reports.form {
            *from = from.take().filter(|f| names.contains(f));
            *library = names;
        }
    }

    /// The Custom menu's part.
    pub(crate) fn library_menu(&mut self, ui: &mut egui::Ui) {
        if self.session.library().is_some() && ui.button(tl!("Report Library…")).on_hover_text(tl!("Your reports for every plan")).clicked() {
            self.status.clear();
            self.open_shelf();
        }
        if ui.button(tl!("Open Report from a File…")).clicked() {
            self.file_request = Some(FileRequest::OpenReport);
        }
        if ui.button(tl!("Copy Report from Another Plan…")).clicked() {
            self.file_request = Some(FileRequest::ReportsOf);
        }
    }

    /// The Report menu's part, for the one shown.
    pub(crate) fn share_menu(&mut self, ui: &mut egui::Ui, report: &CustomReport) {
        if self.session.library().is_some() && ui.button(tl!("Save to Library…")).on_hover_text(tl!("Keeps a copy to use in every plan")).clicked()
        {
            self.send(Waiting { command: "library.save", params: json!({"report": report.name}), name: report.name.clone() }, has_links(report));
        }
        if ui.button(tl!("Save Report to a File…")).on_hover_text(tl!("A copy to give to somebody")).clicked() {
            self.file_request = Some(FileRequest::SaveReport);
        }
    }

    fn open_shelf(&mut self) {
        if let Some(l) = self.session.library() {
            self.reports.ask = Some(Ask::Shelf { shelf: l.list(), picked: None, name: String::new(), delete: false });
        }
    }

    /// The name a report's file is offered under.
    pub fn report_file_name(&self) -> String {
        let name = if let Some(Shown::Own(name)) = &self.reports.shown { name.as_str() } else { "Report" };
        format!("{}.{REPORT_EXTENSION}", crate::files::safe_name(name))
    }

    pub(crate) fn save_report_to(&mut self, path: PathBuf) {
        let Some(Shown::Own(name)) = self.reports.shown.clone() else { return };
        let path = if path.extension().is_some_and(|e| e == REPORT_EXTENSION) {
            path
        } else {
            let mut whole = path.into_os_string();
            whole.push(format!(".{REPORT_EXTENSION}"));
            // The dialog asked about the other name only.
            let whole = PathBuf::from(whole);
            if projectcraft_engine::disk::is_file(&whole) {
                self.status = i18n::fmt(tl!("Couldn't save: {path} is there already"), &[("path", &whole.display().to_string())]);
                return;
            }
            whole
        };
        let links = self.session.project.report(&name).is_ok_and(has_links);
        let params = json!({"report": name, "path": path.display().to_string()});
        self.send(Waiting { command: "report.saveFile", params, name }, links);
    }

    pub(crate) fn open_report_from(&mut self, path: &Path) {
        match ReportFile::open(path) {
            Ok(file) => {
                let params = json!({"path": path.display().to_string()});
                self.bring(Waiting { command: "report.openFile", params, name: file.report.name });
            }
            Err(e) => self.status = i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &e.to_string())]),
        }
    }

    /// The reports of the plan at `path`, to pick one of.
    pub(crate) fn reports_of(&mut self, path: &Path) {
        match Session::open(path) {
            Ok(s) if s.project.reports.is_empty() => self.status = tl!("That plan has no reports of its own").to_owned(),
            Ok(s) => {
                let names = s.project.reports.into_iter().map(|r| r.name).collect();
                self.reports.ask = Some(Ask::From { path: path.to_path_buf(), names });
            }
            Err(e) => self.status = i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &e.to_string())]),
        }
    }

    pub(crate) fn use_library_report(&mut self, name: &str) {
        self.bring(Waiting { command: "library.use", params: json!({"name": name}), name: name.to_owned() });
    }

    /// Runs what puts a report in the plan, once it is known what becomes of one there of its name.
    fn bring(&mut self, w: Waiting) {
        if w.params.get("clash").is_none() && self.session.project.report_at(&w.name).is_ok() {
            self.reports.ask = Some(Ask::Clash(w));
        } else if self.run(w.command, w.params)
            && let Some(b) = self.session.brought().cloned()
        {
            self.status = i18n::fmt(tl!("Added the report {name}"), &[("name", &b.name)]);
            let text = b.text();
            self.show_report(Shown::Own(b.name));
            self.reports.ask = (!text.is_empty()).then_some(Ask::Fields(text));
        }
    }

    /// Runs what takes a report out of the plan, once it is known what becomes of its links and of one
    /// in the library of its name.
    fn send(&mut self, w: Waiting, links: bool) {
        // A page in a browser reads no linked files.
        if links && !cfg!(target_arch = "wasm32") && w.params.get("includeLinks").is_none() {
            self.reports.ask = Some(Ask::Links(w));
        } else if w.command == "library.save" && w.params.get("clash").is_none() && self.session.library().is_some_and(|l| l.has(&w.name)) {
            self.reports.ask = Some(Ask::Clash(w));
        } else if self.run(w.command, w.params) {
            let said = if w.command == "library.save" { tl!("Saved {name} to the library") } else { tl!("Saved {name} to a file") };
            self.status = i18n::fmt(said, &[("name", &w.name)]);
            if !self.session.left_linked().is_empty() {
                let count = self.session.left_linked().len().to_string();
                self.status =
                    format!("{} · {}", self.status, i18n::fmt(tl!("{count} linked pictures show only where their files are"), &[("count", &count)]));
            }
        }
    }

    pub(crate) fn library_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut ask) = self.reports.ask.take() else { return };
        let t = Tokens::get(ctx);
        let mut close = false;
        // The answer: the key and what it is set to, or a name.
        let mut answer: Option<Value> = None;
        let mut go: Option<(&'static str, Value)> = None;
        let mut take = None;
        let modal = egui::Modal::new(egui::Id::unique("report_library")).show(ctx, |ui| {
            ui.set_width(380.0);
            match &mut ask {
                Ask::Shelf { shelf, picked, name, delete } => {
                    ui.heading(tl!("Report Library"));
                    if cfg!(target_arch = "wasm32") {
                        ui.label(tl!("Kept by this browser on this computer: clearing the browser's data clears it. Save a report to a file to keep it for certain."));
                    }
                    if shelf.reports.is_empty() {
                        ui.label(tl!("There are no reports in it yet: show one of the plan's own, then Report › Save to Library."));
                    }
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for (each, _) in &shelf.reports {
                            if ui.radio(picked.as_ref() == Some(each), each).clicked() {
                                (*picked, *name, *delete) = (Some(each.clone()), each.clone(), false);
                            }
                        }
                        for (file, why) in &shelf.damaged {
                            ui.label(RichText::new(format!("{file}: {why}")).color(t.warning));
                        }
                    });
                    if let Some(of) = picked {
                        ui.horizontal(|ui| {
                            let label = ui.label(tl!("Name"));
                            ui.add(egui::TextEdit::singleline(name).char_limit(60).desired_width(200.0)).labelled_by(label.id);
                            if ui.add_enabled(name != of && !name.trim().is_empty(), egui::Button::new(tl!("Rename"))).clicked() {
                                go = Some(("library.rename", json!({"name": of, "newName": name})));
                            }
                        });
                        if *delete {
                            ui.label(i18n::fmt(tl!("Delete {name} from the library? Undo doesn't bring it back."), &[("name", of)]));
                        }
                        ui.horizontal(|ui| {
                            if ui.button(tl!("Use in This Plan")).clicked() {
                                take = Some(of.clone());
                            }
                            let label = if *delete { tl!("Delete for Good") } else { tl!("Delete…") };
                            if ui.button(label).clicked() {
                                if *delete {
                                    go = Some(("library.delete", json!({"name": of})));
                                }
                                *delete = true;
                            }
                        });
                    }
                }
                Ask::Clash(w) => {
                    ui.heading(tl!("Same Name"));
                    let there =
                        if w.command == "library.save" { tl!("The library has a report {name} already.") } else { tl!("The plan has a report {name} already.") };
                    ui.label(i18n::fmt(there, &[("name", &w.name)]));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (label, value) in [(tl!("Replace"), "Replace"), (tl!("Keep Both"), "Keep Both")] {
                            if ui.button(label).clicked() {
                                answer = Some(json!(value));
                            }
                        }
                    });
                }
                Ask::Links(_) => {
                    ui.heading(tl!("Linked Pictures"));
                    ui.label(tl!("The report has linked pictures: on another computer, or if their files move, they won't show. Include them in it, or keep the links?"));
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        for (label, value) in [(tl!("Include Them"), true), (tl!("Keep Links"), false)] {
                            if ui.button(label).clicked() {
                                answer = Some(json!(value));
                            }
                        }
                    });
                }
                Ask::From { names, .. } => {
                    ui.heading(tl!("Copy Report from Another Plan"));
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for name in names {
                            if ui.button(name.as_str()).clicked() {
                                answer = Some(json!(name));
                            }
                        }
                    });
                }
                Ask::Fields(text) => {
                    ui.heading(tl!("Custom Fields Are Different Here"));
                    ui.label(tl!("The report was added as it was made. Check that these fields hold what it means to show:"));
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| ui.label(text.as_str()));
                }
            }
            if !self.status.is_empty() && matches!(ask, Ask::Shelf { .. }) {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
            ui.add_space(8.0);
            let label = if matches!(ask, Ask::Shelf { .. } | Ask::Fields(_)) { tl!("Close") } else { tl!("Cancel") };
            close = ui.button(label).clicked();
        });
        if let Some(name) = take {
            return self.use_library_report(&name);
        }
        if let Some((command, params)) = go {
            self.status.clear();
            // A refusal is said in it.
            if self.run(command, params) {
                self.status.clear();
            }
            return self.open_shelf();
        }
        match (ask, answer) {
            (Ask::Clash(mut w), Some(v)) => {
                w.params["clash"] = v;
                if w.command == "library.save" { self.send(w, false) } else { self.bring(w) }
            }
            (Ask::Links(mut w), Some(v)) => {
                w.params["includeLinks"] = v;
                self.send(w, false);
            }
            (Ask::From { path, .. }, Some(v)) => {
                let name = v.as_str().unwrap_or_default().to_owned();
                self.bring(Waiting { command: "report.copyFrom", params: json!({"path": path.display().to_string(), "report": name}), name });
            }
            (ask, _) if !close && !modal.should_close() => self.reports.ask = Some(ask),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn window(app: App) -> Harness<'static, App> {
        let mut h = Harness::builder().with_size(egui::vec2(1300.0, 1000.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(4);
        h
    }

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_by_role_and_label(egui::accesskit::Role::Button, label).click();
        h.run_steps(4);
    }

    fn own(h: &Harness<App>) -> Vec<String> {
        h.state().session.project.reports.iter().map(|r| r.name.clone()).collect()
    }

    #[test]
    fn a_report_is_kept_used_and_shared() {
        let dir = std::env::temp_dir().join(format!("projectcraft-ui-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = projectcraft_engine::sample();
        s.run("report.create", &json!({"name": "Weekly", "template": "Chart"})).unwrap();
        s.run("report.setObject", &json!({"report": "Weekly", "object": 1, "set": {"fields": ["Number1"]}})).unwrap();
        s.save_to(&dir.join("other.projectcraft")).unwrap();
        let mut app = App::new(s, None);
        app.keep_library(dir.join("library"));
        app.show_report(Shown::Own("Weekly".into()));
        let mut h = window(app);
        let menu = |h: &mut Harness<App>, item: &str| {
            // The tab and the report's own menu have the one name: this is the later.
            h.get_all_by_role_and_label(egui::accesskit::Role::Button, "Report").last().unwrap().click();
            h.run_steps(4);
            click(h, item);
        };
        menu(&mut h, "Save to Library…");
        assert_eq!(h.state().library_names(), ["Weekly"]);
        menu(&mut h, "Save to Library…");
        click(&mut h, "Keep Both");
        assert_eq!(h.state().library_names(), ["Weekly", "Weekly 2"]);
        menu(&mut h, "Save Report to a File…");
        assert_eq!(h.state_mut().take_file_request(), Some(FileRequest::SaveReport));
        assert_eq!(h.state().report_file_name(), format!("Weekly.{REPORT_EXTENSION}"));
        h.state_mut().file_picked(FileRequest::SaveReport, Some(dir.join("mine")));
        let file = dir.join(format!("mine.{REPORT_EXTENSION}"));
        assert!(file.exists(), "{}", h.state().status);
        // Another plan opened here has the same library; one where the field is something else is told.
        h.state_mut().file_picked(FileRequest::OpenReport, Some(file));
        h.run_steps(4);
        click(&mut h, "Replace");
        assert_eq!(own(&h), ["Weekly"]);
        h.state_mut().run("project.setFieldName", json!({"table": "Task", "field": "Number1", "name": "Risk"}));
        h.state_mut().open_shelf();
        h.run_steps(4);
        h.get_by_label("Weekly 2").click();
        h.run_steps(4);
        click(&mut h, "Use in This Plan");
        assert_eq!(own(&h), ["Weekly", "Weekly 2"]);
        h.get_by_label_contains("Number1 was called");
        click(&mut h, "Close");
        h.state_mut().file_picked(FileRequest::ReportsOf, Some(dir.join("other.projectcraft")));
        h.run_steps(4);
        click(&mut h, "Weekly");
        click(&mut h, "Keep Both");
        assert_eq!(own(&h), ["Weekly", "Weekly 2", "Weekly 3"]);
        click(&mut h, "Close");
        h.state_mut().open_shelf();
        h.run_steps(4);
        h.get_by_label("Weekly 2").click();
        h.run_steps(4);
        click(&mut h, "Delete…");
        assert_eq!(h.state().library_names().len(), 2, "asked first");
        click(&mut h, "Delete for Good");
        assert_eq!(h.state().library_names(), ["Weekly"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
