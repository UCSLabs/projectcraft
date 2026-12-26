//! The import and export report: shown after Open imports a Microsoft Project XML or CSV file, and
//! before File › Export writes a file that would lose something. It lists what was converted,
//! dropped or not carried yet, each with where and why, and each task whose dates differ from the
//! file's. Before a lossy export it asks: Save Anyway or Cancel (nothing written). An export that
//! only changes things writes straight away, and its report opens from the status line.

use std::path::{Path, PathBuf};

use egui::{Label, RichText};
use projectcraft_engine::interchange::{Format, Outcome, Report};

use crate::theme::Tokens;
use crate::{App, i18n};

/// The name a path shows as: its file name, else the whole path.
pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

const WHERE_W: f32 = 190.0;
const WHY_W: f32 = 300.0;

/// Why the report dialog is open.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReportKind {
    /// After Open imported a file.
    Imported,
    /// After Open read a plan's own XML file that another program saved.
    Opened,
    /// Before an export that would lose something: Save Anyway writes it to the path.
    Confirm(Format, PathBuf),
    /// A written export's report, opened from the status line.
    Exported,
    /// The same after the plan was saved as XML.
    Saved,
}

/// The report dialog's contents: the file's name, its report and why it shows.
#[derive(Debug, Clone)]
pub(crate) struct ReportDialog {
    pub(crate) file: String,
    pub(crate) report: Report,
    pub(crate) kind: ReportKind,
}

impl App {
    /// The import report that shows now, if any.
    pub fn shown_import_report(&self) -> Option<&Report> {
        self.report_dialog.as_ref().filter(|d| matches!(d.kind, ReportKind::Imported | ReportKind::Opened)).map(|d| &d.report)
    }

    /// The report that shows now, import or export, if any.
    pub fn shown_report(&self) -> Option<&Report> {
        self.report_dialog.as_ref().map(|d| &d.report)
    }

    /// Opens the last export's report again, while the status line still tells of that export.
    pub fn open_export_report(&mut self) {
        if let Some((status, d)) = &self.last_export
            && *status == self.status
        {
            self.report_dialog = Some(d.clone());
        }
    }

    /// The Import Report or Export Report dialog, while it is open.
    pub(crate) fn import_report_dialog(&mut self, ctx: &egui::Context) {
        let Some(ReportDialog { file, report, kind }) = self.report_dialog.as_ref() else { return };
        let t = Tokens::get(ctx);
        let (mut close, mut save) = (false, false);
        let imported = matches!(kind, ReportKind::Imported | ReportKind::Opened);
        let modal = egui::Modal::new(egui::Id::unique("report-dialog")).show(ctx, |ui| {
            ui.set_width(760.0);
            ui.heading(if imported { tl!("Import Report") } else { tl!("Export Report") });
            let tasks = report.tasks.to_string();
            let args = [("file", file.as_str()), ("tasks", tasks.as_str()), ("format", report.format.name())];
            ui.label(i18n::fmt(
                match kind {
                    ReportKind::Imported => tl!(
                        "{file}: {tasks} tasks imported as a new, untitled project. ProjectCraft worked out every date; none were taken from the file."
                    ),
                    ReportKind::Opened => {
                        tl!("{file}: {tasks} tasks, last saved by another program. ProjectCraft worked out every date; none were taken from the file.")
                    }
                    ReportKind::Saved => {
                        tl!("{file}: saved whole. ProjectCraft opens it with nothing lost; other programs won't see all of it.")
                    }
                    ReportKind::Confirm(Format::Mpp, _) => tl!(
                        "{file}: writing Microsoft Project's own format is experimental, and may miss things that aren't listed here. Check the file in Microsoft Project, and keep a copy of the plan in another format. Save it anyway, or cancel and write nothing."
                    ),
                    ReportKind::Confirm(..) => {
                        tl!("{file}: the {format} file won't hold everything in the project. Save it anyway, or cancel and write nothing.")
                    }
                    ReportKind::Exported => tl!("{file}: {tasks} tasks exported as {format}."),
                },
                &args,
            ));
            ui.add_space(6.0);
            if report.lines.is_empty() {
                ui.label(if imported { tl!("Everything in the file was imported.") } else { tl!("The file holds everything in the project.") });
            } else {
                let caption = if imported {
                    tl!("Parts of the file converted, dropped or not imported yet, and tasks whose dates differ from the file's:")
                } else {
                    tl!("What the file leaves out, or holds differently, for other programs:")
                };
                ui.label(RichText::new(caption).color(t.text_dim));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(380.0).auto_shrink([false, true]).show(ui, |ui| {
                    egui::Grid::new("report-lines").striped(true).num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
                        for h in [tl!("Result"), tl!("Feature"), tl!("Where"), tl!("Why")] {
                            ui.label(RichText::new(h).strong());
                        }
                        ui.end_row();
                        for l in &report.lines {
                            let colour = match l.outcome {
                                Outcome::Converted => t.text,
                                Outcome::Dropped | Outcome::ChangedOnExport => t.warning,
                                Outcome::NotYetImported => t.text_dim,
                                Outcome::DatesDiffer => t.accent_text,
                            };
                            ui.label(RichText::new(tl!(l.outcome.label())).color(colour));
                            ui.label(l.feature.as_str());
                            ui.scope(|ui| {
                                ui.set_max_width(WHERE_W);
                                ui.add(Label::new(l.place.as_str()).wrap());
                            });
                            ui.scope(|ui| {
                                ui.set_max_width(WHY_W);
                                ui.add(Label::new(RichText::new(l.why.as_str()).color(t.text_dim)).wrap());
                            });
                            ui.end_row();
                        }
                    });
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tl!("Copy Report")).on_hover_text(tl!("Copy the report as text")).clicked() {
                    ui.ctx().copy_text(report.text());
                }
                if matches!(kind, ReportKind::Confirm(..)) {
                    save = ui.button(tl!("Save Anyway")).clicked();
                    close = ui.button(tl!("Cancel")).clicked();
                } else {
                    close = ui.button(tl!("Close")).clicked();
                }
            });
        });
        if !(save || close || modal.should_close()) {
            return;
        }
        if let Some(ReportDialog { file, report, kind: ReportKind::Confirm(format, path) }) = self.report_dialog.take() {
            if !save {
                self.status = tl!("Export cancelled: nothing written").to_owned();
                return;
            }
            // The project can change under the dialog (Undo and Redo still run): what is
            // written must be what the report shown says, so check again and ask again if not.
            if !self.run("file.exportCheck", serde_json::json!({"format": format.code(), "path": path.display().to_string()})) {
                self.status = i18n::fmt(tl!("Couldn't export: {error}"), &[("error", &self.status)]);
                return;
            }
            match self.session.export_report().filter(|r| r.has_loss() && **r != report).cloned() {
                Some(now) => {
                    self.status = tl!("The project changed: check the export report again").to_owned();
                    self.report_dialog = Some(ReportDialog { file, report: now, kind: ReportKind::Confirm(format, path) });
                }
                None => self.write_export(format, path),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use projectcraft_engine::Session;
    use projectcraft_engine::model::Project;

    use projectcraft_engine::interchange::Format;

    use crate::{App, FileRequest};

    const GARDEN: &str = include_str!("../../interchange/tests/fixtures/garden-studio.xml");
    const KITCHEN: &[u8] = include_bytes!("../../interchange/tests/fixtures/kitchen-refit.csv");

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("projectcraft-ui-import-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn harness() -> Harness<'static, App> {
        let app = App::new(Session::new(Project::new("Mine", projectcraft_engine::time::Date::EPOCH)), None);
        Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app)
    }

    /// File › Export › Microsoft Project… warns every time, whatever its check finds, and writes
    /// nothing until told to.
    #[test]
    fn an_mpp_is_written_only_after_its_warning() {
        let d = dir("mpp");
        let path = d.join("Office move.mpp");
        let app = App::new(projectcraft_engine::sample(), None);
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h.get_by_label("File").click();
        h.run_steps(3);
        h.get_by_label_contains("Export").click();
        h.run_steps(2);
        h.get_by_label("Microsoft Project…").click();
        h.run_steps(2);
        assert_eq!(h.state_mut().take_file_request(), Some(FileRequest::Export(Format::Mpp)));
        for (answer, written) in [("Cancel", false), ("Save Anyway", true)] {
            h.state_mut().file_picked(FileRequest::Export(Format::Mpp), Some(path.clone()));
            h.run_steps(3);
            assert!(!h.state().shown_report().unwrap().has_loss(), "it warns with nothing lost, too");
            h.get_by_label_contains("may miss things that aren't listed here");
            assert!(!path.exists());
            h.get_by_label(answer).click();
            h.run_steps(3);
            assert_eq!((path.exists(), h.state().shown_report().is_none()), (written, true));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Open of another program's `.xml` shows the report and keeps the file as the plan's own; Save asks
    /// once before it writes over it, and autosave never does.
    #[test]
    fn a_plan_opened_from_xml_is_saved_to_it_once_the_owner_says_so() {
        let d = dir("open");
        let xml = d.join("Garden studio.xml");
        std::fs::write(&xml, GARDEN).unwrap();
        let mut h = harness();
        h.state_mut().keep_recovery(None, true);
        h.state_mut().open_path(&xml);
        h.run_steps(6);
        assert_eq!(h.state().path.as_ref(), Some(&xml));
        assert!(!h.state().is_dirty());
        assert_eq!(h.state().recent.first(), Some(&xml));
        h.get_by_label("Import Report");
        h.get_by_label("Close").click();
        h.run_steps(3);
        assert!(h.state().shown_import_report().is_none());

        assert!(h.state_mut().run("task.add", serde_json::json!({"name": "Snag list"})));
        h.state_mut().tick(Duration::ZERO);
        h.state_mut().tick(crate::recovery::AUTOSAVE_EVERY);
        assert_eq!(std::fs::read_to_string(&xml).unwrap(), GARDEN);
        let save = |h: &mut Harness<'static, App>, answer: &str| {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
            h.run_steps(4);
            assert!(h.state().is_asking());
            h.get_by_label(answer).click();
            h.run_steps(3);
            assert!(h.query_by_label("Replace the file?").is_none());
        };
        save(&mut h, "Cancel");
        assert_eq!(std::fs::read_to_string(&xml).unwrap(), GARDEN);
        save(&mut h, "Replace");
        assert!(!h.state().is_dirty());
        assert_eq!(std::fs::read_to_string(d.join("Garden studio.xml.bak")).unwrap(), GARDEN);
        assert_eq!(Session::open(&xml).unwrap().project, h.state().session.project);

        // From now on it is ProjectCraft's own: no question, until another program changes it again.
        assert!(h.state_mut().run("task.add", serde_json::json!({"name": "Sweep up"})));
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        h.run_steps(3);
        assert!(!h.state().is_dirty() && !h.state().is_asking());
        h.state_mut().open_path(&xml);
        assert!(h.state().shown_import_report().is_none() && h.state().session.project.tasks.last().unwrap().name == "Sweep up");
        std::fs::write(&xml, GARDEN).unwrap();
        assert!(h.state_mut().run("task.add", serde_json::json!({"name": "Paint"})));
        // Closing saves too: asked, and then what was to follow does.
        h.state_mut().prompt = Some(crate::files::Then::New);
        h.run_steps(4);
        h.get_all_by_label("Save").last().unwrap().click();
        h.run_steps(4);
        assert_eq!(std::fs::read_to_string(&xml).unwrap(), GARDEN);
        h.get_by_label("Replace").click();
        h.run_steps(3);
        assert_eq!(Session::open(&xml).unwrap().project.tasks.last().unwrap().name, "Paint");
        assert_eq!(h.state().path, None, "a new plan, as asked");
    }

    /// Save As takes a `.xml` name; the status line says what other programs won't see, and lists it.
    #[test]
    fn save_as_xml_keeps_everything_and_says_what_others_won_t_see() {
        let d = dir("as-xml");
        let mut h = harness();
        h.state_mut().session = projectcraft_engine::sample();
        let table = serde_json::json!({"name": "Mine", "columns": ["Cost"]});
        assert!(h.state_mut().run("view.saveTable", table), "{}", h.state().status());
        let path = d.join("Plan.xml");
        h.state_mut().file_picked(FileRequest::SaveAs, Some(path.clone()));
        assert!(h.state().status().contains("other programs won't see"), "{}", h.state().status());
        assert_eq!(h.state().path.as_ref(), Some(&path));
        assert_eq!(Session::open(&path).unwrap().project, h.state().session.project);
        h.state_mut().open_export_report();
        h.run_steps(4);
        h.get_by_label("Export Report");
    }

    /// Open of a `.csv` imports it the same way: a new, untitled project named after the file,
    /// the report, and Save asking for a `.projectcraft` name (a `.csv` one is refused).
    #[test]
    fn opening_csv_imports_shows_the_report_and_save_never_writes_the_csv() {
        let d = dir("csv");
        let csv = d.join("Kitchen refit.csv");
        std::fs::write(&csv, KITCHEN).unwrap();
        let mut h = harness();
        h.state_mut().open_path(&csv);
        h.run_steps(3);
        assert_eq!(h.state().session.project.name, "Kitchen refit");
        assert_eq!(h.state().session.project.tasks.len(), 6);
        assert_eq!(h.state().path, None);
        assert!(h.state().is_dirty());
        h.get_by_label("Import Report");
        h.get_by_label("Notes column");
        h.run_steps(3);
        h.get_by_label("Close").click();
        h.run_steps(3);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        h.run_steps(2);
        assert_eq!(h.state_mut().take_file_request(), Some(FileRequest::SaveAs));
        assert_eq!(h.state().save_as_name(), "Kitchen refit.projectcraft");
        h.state_mut().file_picked(FileRequest::SaveAs, Some(csv.clone()));
        assert!(h.state().status().contains("saves .projectcraft files"), "{}", h.state().status());
        assert_eq!(std::fs::read(&csv).unwrap(), KITCHEN);
        // Without a Task Name column the import is refused and the project stays.
        let bad = d.join("bad.csv");
        std::fs::write(&bad, "Name of task,Duration\nA,1\n").unwrap();
        h.state_mut().open_path(&bad);
        assert!(h.state().status().contains("Task Name"), "{}", h.state().status());
        assert_eq!(h.state().session.project.name, "Kitchen refit");
    }

    #[test]
    fn a_file_that_cannot_be_imported_leaves_the_project_and_says_why() {
        let d = dir("bad");
        let xml = d.join("laughs.xml");
        std::fs::write(&xml, "<!DOCTYPE Project [<!ENTITY a \"a\">]><Project>&a;</Project>").unwrap();
        let mut h = harness();
        h.state_mut().open_path(&xml);
        h.run_steps(2);
        assert_eq!(h.state().session.project.name, "Mine");
        assert!(h.state().status().contains("Couldn't open"), "{}", h.state().status());
        assert!(h.state().shown_import_report().is_none());
        assert!(!h.state().is_dirty());
    }

    fn sample() -> Harness<'static, App> {
        let app = App::new(projectcraft_engine::sample(), None);
        Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app)
    }

    /// A lossy export asks first: Cancel writes nothing, Save Anyway writes it.
    #[test]
    fn a_lossy_export_asks_and_cancel_writes_nothing() {
        let d = dir("lossy");
        let csv = d.join("Office move.csv");
        let mut h = sample();
        h.state_mut().file_picked(FileRequest::Export(Format::Csv), Some(csv.clone()));
        h.run_steps(3);
        assert!(!csv.exists(), "nothing written before the owner answers");
        h.get_by_label("Export Report");
        h.get_by_label("Resource details");
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(!csv.exists(), "Cancel writes nothing");
        assert!(h.state().shown_report().is_none());
        assert!(h.state().status().contains("nothing written"), "{}", h.state().status());

        h.state_mut().file_picked(FileRequest::Export(Format::Csv), Some(csv.clone()));
        h.run_steps(3);
        h.get_by_label("Save Anyway").click();
        h.run_steps(3);
        assert!(csv.exists(), "Save Anyway writes it");
        assert!(h.state().shown_report().is_none());
        assert!(h.state().status().contains("Exported a copy"), "{}", h.state().status());
    }

    /// The project changes while the dialog asks (as Undo or Redo would): Save Anyway asks again
    /// with the new report instead of writing a file the report shown doesn't describe.
    #[test]
    fn a_change_under_the_dialog_asks_again() {
        let d = dir("changed");
        let csv = d.join("Office move.csv");
        let mut h = sample();
        h.state_mut().file_picked(FileRequest::Export(Format::Csv), Some(csv.clone()));
        h.run_steps(3);
        assert!(h.query_by_label("Priority").is_none());
        h.state_mut().session.project.tasks[1].priority = 900;
        h.get_by_label("Save Anyway").click();
        h.run_steps(3);
        assert!(!csv.exists(), "nothing written for a report not shown");
        h.get_by_label("Priority");
        assert!(h.state().status().contains("changed"), "{}", h.state().status());
        h.get_by_label("Save Anyway").click();
        h.run_steps(3);
        assert!(csv.exists(), "Save Anyway on the new report writes it");
    }

    /// An export that loses nothing writes with no dialog; its changes open from the status line.
    #[test]
    fn a_clean_export_writes_straight_away_and_its_changes_open_from_the_status_line() {
        let d = dir("clean");
        let xml = d.join("Office move.xml");
        let mut h = sample();
        h.state_mut().file_picked(FileRequest::Export(Format::Mspdi), Some(xml.clone()));
        h.run_steps(3);
        assert!(xml.exists(), "written with no dialog");
        assert!(h.state().shown_report().is_none());
        assert!(h.query_by_label("Export Report").is_none());
        assert!(h.state().status().ends_with(" · 1 change"), "{}", h.state().status());
        // The sample's material rate is converted: a change, listed from the status line.
        h.get_by_label("Export Report…").click();
        h.run_steps(3);
        h.get_by_label("Material rates");
        h.get_by_label("Close").click();
        h.run_steps(3);
        assert!(h.state().shown_report().is_none());
    }
}
