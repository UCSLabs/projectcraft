//! Open, Save, Save As, the recent-files list and the unsaved-changes prompt. A plan's own file is a
//! `.projectcraft` or Microsoft Project XML (`.xml`); an XML file another program wrote is asked about
//! before it is first written over. Open also imports Microsoft Project files, workbooks and CSV as a
//! new, untitled project, then shows the import report; Save never writes the imported file, it asks for a name.
//!
//! The UI never shows a native dialog itself: it asks for one with a [`FileRequest`] that the
//! desktop shell takes ([`App::take_file_request`]), shows with `rfd`, and answers through
//! [`App::file_picked`]. So this crate stays free of `rfd`, and nothing programmatic (the CLI,
//! tests, later the control channel) can ever open a dialog. When the shell can't show a system
//! dialog it calls [`App::file_unavailable`] and the built-in browser takes over.

use std::path::{Path, PathBuf};

use projectcraft_engine::interchange::{Format, Report};
use projectcraft_engine::{Session, file_mark, is_xml};

use crate::import_report::{ReportDialog, ReportKind};
use crate::{App, Selection, i18n, icons};

/// Longest the recent-files list gets.
pub const MAX_RECENT: usize = 10;
/// The extension of a ProjectCraft project.
pub const EXTENSION: &str = "projectcraft";
/// The extensions of the files Open imports.
pub const IMPORT_EXTENSIONS: &[&str] = &["csv", "txt", "mpp", "mpt", "xlsx", "xlsm"];

/// Whether Open imports `path` rather than opening it as a plan's own file.
pub fn is_import(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| IMPORT_EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A native dialog the UI wants shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileRequest {
    Open,
    SaveAs,
    /// File › New from Existing: a plan or a template to start a new one from.
    NewFrom,
    /// File › Open in New Window.
    NewWindow,
    /// Report › Compare Projects: an earlier version, only read.
    Compare,
    /// Resource › Take from a Pool: a plan whose resources to take, only read.
    Pool,
    /// Resource › Resource Pool: the pool this plan shares or is to share, for what comes next.
    SharedPool(crate::pool::Step),
    /// Resource › Count Another Plan's Work: a plan sharing resources with this one, only read.
    OtherPlan,
    /// Task › Link to Another Plan's Task: the plan it is in, only read.
    LinkTo,
    /// Project › Links Between Projects: a plan to check the links against, only read.
    CheckLinks,
    /// The same: a plan with tasks that follow this one's, only read.
    Followers,
    /// Task › Insert Project: the plan to insert, only read.
    Insert,
    /// Report › Picture: a PNG or JPEG file to store in the plan, or to link to.
    Picture,
    LinkPicture,
    /// Report › Custom and a report's own menu: a report in a file of its own, and a plan to copy one from.
    OpenReport,
    SaveReport,
    ReportsOf,
    /// Custom Fields › Import Field: a plan to copy a field's setup from, only read.
    FieldsOf,
    /// File › Export: a copy in another program's format, never the project's own file.
    Export(Format),
}

/// What to do once unsaved changes are saved or dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    /// Close the window.
    Close,
    /// Open this file, or ask which with the Open dialog.
    Open(Option<PathBuf>),
    /// Start an empty project, or one from this file, or from the one picked.
    New,
    NewFrom(Option<PathBuf>),
    /// Start one from the template at this place in the list.
    Template(usize),
}

/// `path` moved to the front of `list`, without duplicates, at most [`MAX_RECENT`] long.
pub fn push_recent(list: &mut Vec<PathBuf>, path: &Path) {
    list.retain(|p| p != path);
    list.insert(0, path.to_path_buf());
    list.truncate(MAX_RECENT);
}

/// The recent-files list from its settings file: one path a line; blank lines, duplicates and
/// lines past [`MAX_RECENT`] dropped.
pub fn parse_recent(text: &str) -> Vec<PathBuf> {
    let mut list: Vec<PathBuf> = Vec::new();
    for line in text.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
        let p = PathBuf::from(line);
        if !list.contains(&p) && list.len() < MAX_RECENT {
            list.push(p);
        }
    }
    list
}

/// The settings-file text for `list`. A path with a line break in it can't be written and is left out.
pub fn recent_text(list: &[PathBuf]) -> String {
    let mut text = String::new();
    for p in list.iter().filter_map(|p| p.to_str()).filter(|s| !s.contains(['\n', '\r'])) {
        text.push_str(p);
        text.push('\n');
    }
    text
}

impl App {
    /// True when the project differs from what was last opened or saved, or was imported and
    /// not saved yet.
    pub fn is_dirty(&self) -> bool {
        let typed = self.adding.as_ref().is_some_and(|n| !n.trim().is_empty());
        typed || self.is_changed() || self.report_draft_waits()
    }

    /// The same of the plan alone, without a name still being typed.
    pub(crate) fn is_changed(&self) -> bool {
        self.unsaved_import || self.session.project != self.saved
    }

    /// Whether the owner is being asked which file, or what becomes of this plan: an assistant's change
    /// now could be lost by an answer given before it.
    pub fn is_asking(&self) -> bool {
        self.prompt.is_some()
            || self.overwrite.is_some()
            || self.file_request.is_some()
            || self.browser.is_some()
            || self.recovery_offered()
            || matches!(self.reports.form, Some(crate::report_view::Form::SaveLinks(_)))
    }

    /// Tells the plan open now from those open here before.
    pub fn plans_opened(&self) -> u64 {
        self.plans_opened
    }

    /// The dialog the UI is waiting for, if any; the shell shows it and calls [`App::file_picked`].
    pub fn take_file_request(&mut self) -> Option<FileRequest> {
        self.file_request.take()
    }

    /// The recent-files list, if it changed since the last call (for the shell to persist).
    pub fn take_recent_changed(&mut self) -> Option<&[PathBuf]> {
        std::mem::take(&mut self.recent_changed).then_some(self.recent.as_slice())
    }

    /// The name Save As suggests: the file's own, or the project's name made fit for a file name.
    pub fn save_as_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(|| format!("{}.{EXTENSION}", safe_name(&self.session.project.name)), |n| n.to_string_lossy().into_owned())
    }

    /// The answer to a [`FileRequest`]: the chosen path, or `None` when cancelled (or no dialog
    /// could be shown).
    pub fn file_picked(&mut self, request: FileRequest, path: Option<PathBuf>) {
        match (request, path) {
            (FileRequest::Open, Some(p)) => self.replace_with(Then::Open(Some(p))),
            (FileRequest::SaveAs, Some(p)) if is_import(&p) => {
                // Never write a project over (or as) another program's file.
                self.after_save = None;
                self.status = i18n::fmt(
                    tl!("Couldn't save: {path}: ProjectCraft saves .projectcraft files and Microsoft Project XML (.xml)"),
                    &[("path", &p.display().to_string())],
                );
            }
            // Somebody given the plan alone won't see them.
            (FileRequest::SaveAs, Some(p)) if self.session.project.report_pictures().any(|q| q.link.is_some()) => {
                self.reports.form = Some(crate::report_view::Form::SaveLinks(p));
            }
            (FileRequest::SaveAs, Some(p)) => self.save_as(p),
            (FileRequest::NewFrom, Some(p)) => self.replace_with(Then::NewFrom(Some(p))),
            (FileRequest::NewWindow, Some(p)) => self.open_in_new_window(&p),
            (FileRequest::Compare, Some(p)) => self.compare_with(&p),
            (FileRequest::Pool, Some(p)) => self.take_from_pool(&p),
            (FileRequest::SharedPool(step), Some(p)) => self.pool_picked(step, p),
            (FileRequest::OtherPlan, Some(p)) => self.count_plan(&p),
            (FileRequest::LinkTo, Some(p)) => self.link_to_plan(&p),
            (FileRequest::CheckLinks, Some(p)) => self.check_links_with(&p),
            (FileRequest::Insert, Some(p)) => self.insert_project(&p),
            (FileRequest::Followers, Some(p)) => self.show_followers(&p),
            (FileRequest::Picture, Some(p)) => self.add_picture(&p, false),
            (FileRequest::LinkPicture, Some(p)) => self.add_picture(&p, true),
            (FileRequest::OpenReport, Some(p)) => self.open_report_from(&p),
            (FileRequest::SaveReport, Some(p)) => self.save_report_to(p),
            (FileRequest::ReportsOf, Some(p)) => self.reports_of(&p),
            (FileRequest::FieldsOf, Some(p)) => self.fields_of(p),
            (FileRequest::Export(format), Some(p)) => self.export_to(format, p),
            (_, None) => self.after_save = None,
        }
    }

    /// Saves the plan at `p`, which is its file from then on.
    pub(crate) fn save_as(&mut self, p: PathBuf) {
        let p = with_extension(p);
        let held = match self.hold(&p) {
            Ok(held) => held,
            Err(why) => {
                self.after_save = None;
                self.status = i18n::fmt(tl!("Couldn't save: {error}"), &[("error", &why)]);
                return;
            }
        };
        if self.save_to(&p) {
            self.held = Some(held);
            self.path = Some(p);
            if let Some(then) = self.after_save.take() {
                self.proceed(then);
            }
        }
    }

    /// Takes a pool's resources; those both have become the pool's.
    fn take_from_pool(&mut self, path: &Path) {
        let file = crate::import_report::file_name(path);
        self.status = if self.run("project.takeResources", serde_json::json!({"path": path.display().to_string()})) {
            i18n::fmt(tl!("Resources taken from {file}"), &[("file", &file)])
        } else {
            i18n::fmt(tl!("Couldn't take the resources: {error}"), &[("error", &self.status)])
        };
    }

    /// Whether `path` is the open plan's own file, which the status bar then says.
    pub(crate) fn is_open_plan(&mut self, path: &Path) -> bool {
        let real = |p: &Path| p.canonicalize().ok();
        let own = self.path.as_deref().and_then(real).is_some_and(|own| real(path) == Some(own));
        if own {
            self.status = tl!("That is the open plan: choose another").to_owned();
        }
        own
    }

    /// Counts the work another plan gives this one's resources, as it is now.
    fn count_plan(&mut self, path: &Path) {
        if self.is_open_plan(path) {
            return;
        }
        let file = crate::import_report::file_name(path);
        self.status = if self.run("project.countPlan", serde_json::json!({"path": path.display().to_string()})) {
            i18n::fmt(tl!("The work in {file} is counted, as it is now"), &[("file", &file)])
        } else {
            i18n::fmt(tl!("Couldn't count the work: {error}"), &[("error", &self.status)])
        };
    }

    /// The name File › Export suggests: the project's file name (or name) with the format's
    /// extension.
    pub fn export_name(&self, format: Format) -> String {
        let name = self.save_as_name();
        let stem = Path::new(&name).file_stem().map_or_else(|| safe_name(&self.session.project.name), |s| s.to_string_lossy().into_owned());
        format!("{stem}.{}", format.extension())
    }

    /// Opens `session` in place of the one open; what was copied can be pasted into it.
    fn replace_session(&mut self, mut session: Session) {
        session.take_clipboard(&mut self.session);
        session.set_library(self.session.library().cloned());
        session.set_words(self.words_file.as_deref());
        // A table of the other plan's own.
        if matches!(self.table, crate::tracking::Table::Own(_)) {
            self.table = Default::default();
        }
        self.session = session;
        // What they ask is about the other plan.
        (self.records, self.update) = (None, None);
        self.reports = Default::default();
        (self.painter, self.column_drag, self.bar_pull, self.drawing, self.row_pull, self.adding) = (None, None, None, None, None, None);
        self.forget_chain();
        (self.pool_form, self.spelling) = (None, None);
        self.plans_opened += 1;
    }

    /// What `file.export` is given: a workbook and a PDF have the table shown.
    pub(crate) fn export_params(&self, format: Format, path: &Path) -> serde_json::Value {
        let mut params = serde_json::json!({"format": format.code(), "path": path.display().to_string()});
        if let (Format::Xlsx | Format::Pdf, Some(o)) = (format, params.as_object_mut()) {
            o.insert("table".into(), self.table.title(&self.session.project).into());
            if format == Format::Pdf {
                match self.printout {
                    projectcraft_engine::interchange::Printout::Own(i) => {
                        let name = self.session.project.reports.get(usize::from(i)).map(|r| r.name.as_str());
                        o.insert("report".into(), name.unwrap_or_default().into());
                    }
                    what => _ = o.insert("print".into(), what.name().into()),
                }
                let figures: Vec<&str> = self.usage_figures.iter().map(|f| f.name()).collect();
                o.insert("figures".into(), figures.join(", ").into());
                o.insert("dates".into(), self.dates.0.key().into());
                if let Some(id) = self.path_of() {
                    let parts = projectcraft_engine::model::TaskPath::PARTS.into_iter().zip(self.task_path).filter(|(_, on)| *on);
                    o.insert("pathOf".into(), id.0.into());
                    o.insert("pathShows".into(), parts.map(|(name, _)| name).collect::<Vec<_>>().join(", ").into());
                }
            }
        }
        params
    }

    /// Writes a copy of the project to `path` in `format` through `file.export`: a name without
    /// an extension gets the format's. The export check runs first: an export that would lose
    /// something, and any `.mpp`, opens the Export Report to ask (Save Anyway or Cancel). The project, its file and
    /// its undo history are unchanged; the project's own file is never written.
    fn export_to(&mut self, format: Format, path: PathBuf) {
        let path = if path.extension().is_some() { path } else { path.with_extension(format.extension()) };
        if self.path.as_deref() == Some(path.as_path()) {
            self.status = i18n::fmt(tl!("Couldn't export: {path} is the project's own file"), &[("path", &path.display().to_string())]);
            return;
        }
        if !self.run("file.exportCheck", self.export_params(format, &path)) {
            self.status = i18n::fmt(tl!("Couldn't export: {error}"), &[("error", &self.status)]);
            return;
        }
        // An `.mpp` always asks: the check can't know of all that Microsoft Project would miss.
        match self.session.export_report().filter(|r| format == Format::Mpp || r.has_loss()).cloned() {
            Some(report) => {
                let file = crate::import_report::file_name(&path);
                self.report_dialog =
                    Some(crate::import_report::ReportDialog { file, report, kind: crate::import_report::ReportKind::Confirm(format, path) });
            }
            None => self.write_export(format, path),
        }
    }

    /// Writes the export through `file.export`; when its report lists changes, the status line
    /// says how many and opens the report.
    pub(crate) fn write_export(&mut self, format: Format, path: PathBuf) {
        let shown = path.display().to_string();
        if !self.run("file.export", self.export_params(format, &path)) {
            self.status = i18n::fmt(tl!("Couldn't export: {error}"), &[("error", &self.status)]);
            return;
        }
        self.status = i18n::fmt(tl!("Exported a copy as {format}: {path}"), &[("format", format.name()), ("path", &shown)]);
        self.last_export = None;
        if let Some(report) = self.session.export_report().filter(|r| !r.lines.is_empty()).cloned() {
            let n = report.lines.len();
            let changes = if n == 1 { tl!("1 change").to_owned() } else { i18n::fmt(tl!("{n} changes"), &[("n", &n.to_string())]) };
            self.status = format!("{} · {changes}", self.status);
            let file = crate::import_report::file_name(&path);
            self.last_export =
                Some((self.status.clone(), crate::import_report::ReportDialog { file, report, kind: crate::import_report::ReportKind::Exported }));
        }
    }

    /// Opens `path` in place of the current project, or imports it when it isn't a plan's own file
    /// ([`App::import_path`]). A file that can't be read, or that a newer ProjectCraft wrote,
    /// leaves the current project as it was and says why.
    pub fn open_path(&mut self, path: &Path) {
        if is_import(path) {
            self.import_path(path);
            return;
        }
        let held = match self.hold(path) {
            Ok(held) => held,
            Err(why) => {
                self.status = i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &why)]);
                return;
            }
        };
        match Session::open(path) {
            Ok(session) => {
                self.held = Some(held);
                // The project being left was saved or its changes dropped: its recovery copy goes.
                self.drop_recovery();
                self.saved = session.project.clone();
                self.replace_session(session);
                self.path = Some(path.to_path_buf());
                self.editing = None;
                self.sel = Selection::default();
                self.resources = crate::resource_sheet::ResourceSheet::default();
                self.unsaved_import = false;
                self.opened_xml();
                self.status = i18n::fmt(tl!("Opened {path}"), &[("path", &path.display().to_string())]);
                if let Some(notice) = crate::calendar_notice(&self.session.project) {
                    self.status = format!("{} · {notice}", self.status);
                }
                self.sweep_temps(path);
                push_recent(&mut self.recent, path);
                self.recent_changed = true;
                self.check_recovery();
            }
            Err(e) => {
                self.status = i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &e.to_string())]);
                if !path.exists() && self.recent.iter().any(|p| p == path) {
                    self.recent.retain(|p| p != path);
                    self.recent_changed = true;
                }
            }
        }
    }

    /// `session` in place of the project open, as one with no file yet.
    pub(crate) fn start_new(&mut self, session: Session) {
        // The project being left was saved or its changes dropped: its recovery copy goes.
        self.drop_recovery();
        self.saved = session.project.clone();
        self.replace_session(session);
        self.path = None;
        self.held = None;
        self.unsaved_import = false;
        self.report_dialog = None;
        self.editing = None;
        self.sel = Selection::default();
        self.resources = crate::resource_sheet::ResourceSheet::default();
    }

    /// A new project from the one at `path`: its tasks, resources and settings, with none of its
    /// progress or baselines, starting today. The file is only read.
    pub(crate) fn new_from(&mut self, path: &Path) {
        let date = self.today;
        let made = Session::open_any(path).and_then(|mut s| {
            let from_finish = s.project.finish;
            let date = from_finish.or(date).unwrap_or(s.project.start);
            s.run("project.startOver", &serde_json::json!({"date": date.to_string()}))?;
            // Its pictures' files are where they were.
            s.move_to(None);
            Ok(Session::new(s.project))
        });
        match made {
            Ok(session) => {
                self.start_new(session);
                // Worth keeping, though nothing in it has been changed yet.
                self.unsaved_import = true;
                let file = crate::import_report::file_name(path);
                self.status = i18n::fmt(tl!("Started a new project from {file}; Save keeps it"), &[("file", &file)]);
            }
            Err(e) => self.status = i18n::fmt(tl!("Couldn't open: {error}"), &[("error", &e.to_string())]),
        }
    }

    /// Imports `path` as a new, untitled project in place of the current
    /// one, scheduled by ProjectCraft, and shows the import report. The file itself is never
    /// written: Save asks for a name. One that can't be imported leaves the current
    /// project as it was and says why.
    pub fn import_path(&mut self, path: &Path) {
        match Session::import_file(path, None) {
            Ok(session) => {
                self.drop_recovery();
                self.saved = session.project.clone();
                self.report_dialog = session.import_report().cloned().map(|report| crate::import_report::ReportDialog {
                    file: crate::import_report::file_name(path),
                    report,
                    kind: crate::import_report::ReportKind::Imported,
                });
                self.replace_session(session);
                self.path = None;
                self.held = None;
                self.unsaved_import = true;
                self.editing = None;
                self.sel = Selection::default();
                self.resources = crate::resource_sheet::ResourceSheet::default();
                self.status = i18n::fmt(
                    tl!("Imported {path} as a new project; Save keeps it as a ProjectCraft project"),
                    &[("path", &path.display().to_string())],
                );
                push_recent(&mut self.recent, path);
                self.recent_changed = true;
            }
            Err(e) => {
                self.status = i18n::fmt(tl!("Couldn't import: {error}"), &[("error", &e.to_string())]);
                if !path.exists() && self.recent.iter().any(|p| p == path) {
                    self.recent.retain(|p| p != path);
                    self.recent_changed = true;
                }
            }
        }
    }

    /// Writes the project to `path` (atomically) and marks it clean. Undo history is kept: saving,
    /// manual or auto, never clears it. A clean save deletes the recovery copy.
    pub(crate) fn write_file(&mut self, path: &Path) -> Result<(), projectcraft_engine::CmdError> {
        let (report, mark) = self.session.save_marked(path)?;
        self.written(path, report, mark);
        Ok(())
    }

    /// The plan is in the file `path` as it is now.
    pub(crate) fn written(&mut self, path: &Path, report: Option<Report>, mark: u64) {
        self.last_export = None;
        // What other programs won't see in it.
        self.unseen = report.filter(|r| !r.lines.is_empty());
        self.own_mark = Some(mark);
        self.saved = self.session.project.clone();
        self.unsaved_import = false;
        push_recent(&mut self.recent, path);
        self.recent_changed = true;
        self.drop_recovery();
    }

    /// Removes the temporary files that unfinished saves left beside `path`, after an open or a
    /// save; the status bar says so when one couldn't be removed.
    pub(crate) fn sweep_temps(&mut self, path: &Path) {
        if projectcraft_engine::sweep_stale_temps(path).failed {
            self.status = format!("{} · {}", self.status, tl!("Couldn't remove a temporary file left by an unfinished save"));
        }
    }

    /// Saves to `path`; true when it worked. Undo history is kept.
    fn save_to(&mut self, path: &Path) -> bool {
        // What is still being typed in a cell is part of it.
        if !self.settle_editing() {
            return false;
        }
        // Links are kept from the folder the plan is in.
        let was = self.path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
        self.session.set_folder(was.as_deref());
        let before = self.session.move_to(path.parent());
        let written = self.write_file(path);
        if written.is_err() {
            self.session.move_back(before);
        }
        match written {
            Ok(()) => {
                self.status = i18n::fmt(tl!("Saved {path}"), &[("path", &path.display().to_string())]);
                self.tell_unseen(path);
                self.sweep_temps(path);
                self.offer_inserted();
                true
            }
            Err(e) => {
                self.status = i18n::fmt(tl!("Couldn't save: {error}"), &[("error", &e.to_string())]);
                false
            }
        }
    }

    /// After opening a plan's own file: the report of one in XML that is not as ProjectCraft saved it.
    pub(crate) fn opened_xml(&mut self) {
        let Some(path) = self.path.as_deref().filter(|p| is_xml(p)) else {
            (self.report_dialog, self.own_mark) = (None, self.session.read_mark());
            return;
        };
        let report = self.session.import_report().cloned();
        self.own_mark = self.session.read_mark();
        let file = crate::import_report::file_name(path);
        self.report_dialog = report.map(|report| ReportDialog { file, report, kind: ReportKind::Opened });
    }

    /// Adds to the status line how much of the plan just saved as XML other programs won't see.
    pub(crate) fn tell_unseen(&mut self, path: &Path) {
        let Some(report) = self.unseen.take() else { return };
        let n = report.lines.len();
        let what = match n {
            1 => tl!("other programs won't see 1 thing in it").to_owned(),
            _ => i18n::fmt(tl!("other programs won't see {n} things in it"), &[("n", &n.to_string())]),
        };
        self.status = format!("{} · {what}", self.status);
        let file = crate::import_report::file_name(path);
        self.last_export = Some((self.status.clone(), ReportDialog { file, report, kind: ReportKind::Saved }));
    }

    /// Whether `path` is XML another program wrote, or anything changed since ProjectCraft read or
    /// wrote it: the owner is asked before it is written over.
    pub(crate) fn is_anothers(&self, path: &Path) -> bool {
        is_xml(path) && projectcraft_engine::disk::is_file(path) && (self.own_mark.is_none() || file_mark(path) != self.own_mark)
    }

    /// Asks before Save writes over another program's XML.
    pub(crate) fn overwrite_prompt(&mut self, ctx: &egui::Context) {
        let Some(path) = self.overwrite.clone() else { return };
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("overwrite-xml")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.heading(tl!("Replace the file?"));
            let file = crate::import_report::file_name(&path);
            ui.label(i18n::fmt(
                tl!(
                    "{file} was last saved by another program. Saving writes it anew from this plan: anything ProjectCraft couldn't read in it goes. The file as it is now is kept beside it as {file}.bak."
                ),
                &[("file", &file)],
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tl!("Replace")).clicked() {
                    answer = Some(Answer::Save);
                }
                if ui.button(tl!("Save As…")).clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button(tl!("Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        let Some(answer) = answer else { return };
        self.overwrite = None;
        match answer {
            Answer::Save => {
                if self.save_to(&path)
                    && let Some(then) = self.after_save.take()
                {
                    self.proceed(then);
                }
                self.after_save = None;
            }
            // What was to follow the save still does.
            Answer::Discard => self.file_request = Some(FileRequest::SaveAs),
            Answer::Cancel => self.after_save = None,
        }
    }

    /// Save: to the project's file, or through Save As when it has none.
    pub(crate) fn save(&mut self) -> bool {
        match self.path.clone() {
            Some(p) if self.is_anothers(&p) => {
                self.overwrite = Some(p);
                false
            }
            Some(p) => self.save_to(&p),
            None => {
                self.file_request = Some(FileRequest::SaveAs);
                false
            }
        }
    }

    /// Keeps what is being typed in a cell. False when that asks something first (a resource's new
    /// type), or a new task is refused: the owner answers, and saves or closes again.
    pub(crate) fn settle_editing(&mut self) -> bool {
        let kept = self.keep_report_draft();
        self.commit_editing();
        kept && self.resources.retype.is_none() && self.adding.is_none()
    }

    /// Opening another file or closing: asks first when there are unsaved changes.
    pub(crate) fn request(&mut self, then: Then) {
        if !self.settle_editing() {
            return;
        }
        if self.is_dirty() {
            self.prompt = Some(then);
        } else {
            self.proceed(then);
        }
    }

    /// A file was dropped on the window. What becomes of this plan is asked first, as for Open; then
    /// the shell is asked for the file ([`FileRequest::Open`]). Not while a dialog is open: what is
    /// filled in there is about this plan. Returns whether it was taken.
    pub fn file_dropped(&mut self) -> bool {
        // The start screen is no such dialog: it makes way.
        let start = std::mem::take(&mut self.start.open);
        let free = !self.modal();
        self.start.open = start && !free;
        if free {
            self.request(Then::Open(None));
        } else {
            self.status = tl!("Close the dialog first, then drop the file again").to_owned();
        }
        free
    }

    /// Something the shell has to tell, in the status bar.
    pub fn say(&mut self, what: String) {
        self.status = what;
    }

    fn proceed(&mut self, then: Then) {
        match then {
            Then::Close => self.closing = true,
            Then::Open(Some(p)) => self.open_path(&p),
            Then::NewFrom(Some(p)) => self.new_from(&p),
            Then::Open(None) => self.ask_over(FileRequest::Open),
            Then::NewFrom(None) => self.ask_over(FileRequest::NewFrom),
            Then::Template(i) => self.new_from_template(i),
            Then::New => {
                let start = self.today.unwrap_or(self.session.project.start);
                self.start_new(Session::new(projectcraft_engine::model::Project::new(tl!("New project"), start)));
                self.status = tl!("Started a new project").to_owned();
            }
        }
    }

    /// Asks for the file to put in place of this plan, whose changes are saved or given up as it is now.
    fn ask_over(&mut self, request: FileRequest) {
        self.asked_over = Some(self.session.project.clone());
        self.file_request = Some(request);
    }

    /// Puts the file picked in place of this plan; asks again when it was changed meanwhile, as it can
    /// be while a browser's file picker is open.
    fn replace_with(&mut self, then: Then) {
        let settled = self.settle_editing();
        let as_asked = self.asked_over.take().is_none_or(|p| p == self.session.project);
        if settled && as_asked { self.proceed(then) } else { self.request(then) }
    }

    /// The window's close button: held back while there are unsaved changes, until the owner answers.
    pub(crate) fn intercept_close(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            if !self.settle_editing() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            } else if self.is_dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.prompt = Some(Then::Close);
                // Closed while minimized: bring the window back so the prompt can be answered.
                if ctx.input(|i| i.viewport().minimized == Some(true)) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            } else {
                self.closing = true;
            }
        }
        if self.closing {
            // A clean close: saved, or the owner chose Don't Save.
            self.drop_recovery();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// The Save / Don't Save / Cancel prompt, while one is open.
    pub(crate) fn unsaved_prompt(&mut self, ctx: &egui::Context) {
        let Some(then) = self.prompt.clone() else {
            return;
        };
        let name =
            self.path.as_deref().and_then(Path::file_name).map_or_else(|| self.session.project.name.clone(), |n| n.to_string_lossy().into_owned());
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("unsaved-changes")).show(ctx, |ui| {
            ui.heading(tl!("Save changes?"));
            ui.label(i18n::fmt(tl!("Do you want to save the changes you made to {name}?"), &[("name", &name)]));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tl!("Save")).clicked() {
                    answer = Some(Answer::Save);
                }
                if ui.button(tl!("Don't Save")).clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button(tl!("Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        match answer {
            None => {}
            Some(Answer::Cancel) => {
                self.prompt = None;
                self.stay();
            }
            Some(Answer::Discard) => {
                self.prompt = None;
                self.proceed(then);
            }
            Some(Answer::Save) => {
                self.prompt = None;
                if self.path.is_some() {
                    if self.save() {
                        self.proceed(then);
                    } else if self.overwrite.is_some() {
                        self.after_save = Some(then);
                    }
                } else {
                    self.after_save = Some(then);
                    self.file_request = Some(FileRequest::SaveAs);
                }
            }
        }
    }

    /// The window title: the file's name, and its format when it is XML, with a `*` while there are
    /// unsaved changes.
    pub(crate) fn update_title(&mut self, ctx: &egui::Context) {
        let mut name =
            self.path.as_deref().and_then(Path::file_name).map_or_else(|| tl!("Untitled").to_owned(), |n| n.to_string_lossy().into_owned());
        if self.path.as_deref().is_some_and(is_xml) {
            name = format!("{name} ({})", Format::Mspdi.name());
        }
        let title = format!("{}{}", if self.is_dirty() { "*" } else { "" }, i18n::fmt(tl!("{name} - ProjectCraft"), &[("name", &name)]));
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// The File menu: New, Open, Open Recent, Save, Save As.
    pub(crate) fn file_menu(&mut self, ui: &mut egui::Ui) -> egui::Response {
        ui.menu_button(tl!("File"), |ui| {
            if ui.add(egui::Button::new((icons::atom(icons::NEW), tl!("New"))).shortcut_text(ui.ctx().format_shortcut(&NEW))).clicked() {
                self.request(Then::New);
            }
            if ui
                .button((icons::atom(icons::TEMPLATE), tl!("New from a Template…")))
                .on_hover_text(tl!("Plans to start from, and those opened lately"))
                .clicked()
            {
                self.start.open = true;
                ui.close();
            }
            let why = tl!("A new project with another's tasks and resources, or a template's: no progress, starting today");
            if ui.button((icons::atom(icons::FROM_EXISTING), tl!("New from Existing…"))).on_hover_text(why).clicked() {
                self.request(Then::NewFrom(None));
            }
            if ui.add(egui::Button::new((icons::atom(icons::OPEN), tl!("Open…"))).shortcut_text(ui.ctx().format_shortcut(&OPEN))).clicked() {
                self.request(Then::Open(None));
            }
            ui.add_enabled_ui(!self.recent.is_empty(), |ui| {
                ui.menu_button((icons::atom(icons::RECENT), tl!("Open Recent")), |ui| {
                    let mut chosen = None;
                    for p in &self.recent {
                        let label = p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
                        if ui.button(label).on_hover_text(p.display().to_string()).clicked() {
                            chosen = Some(p.clone());
                        }
                    }
                    if let Some(p) = chosen {
                        self.request(Then::Open(Some(p)));
                    }
                });
            });
            if self.windows {
                let why = tl!("Another plan beside this one");
                if ui
                    .add(egui::Button::new((icons::atom(icons::NEW_WINDOW), tl!("New Window"))).shortcut_text(ui.ctx().format_shortcut(&NEW_WINDOW)))
                    .on_hover_text(why)
                    .clicked()
                {
                    self.window_request = Some(None);
                }
                if ui.button((icons::atom(icons::NEW_WINDOW), tl!("Open in New Window…"))).clicked() {
                    self.file_request = Some(FileRequest::NewWindow);
                }
            }
            ui.separator();
            if ui.add(egui::Button::new((icons::atom(icons::SAVE), tl!("Save"))).shortcut_text(ui.ctx().format_shortcut(&SAVE))).clicked() {
                self.save();
            }
            if ui.add(egui::Button::new((icons::atom(icons::SAVE_AS), tl!("Save As…"))).shortcut_text(ui.ctx().format_shortcut(&SAVE_AS))).clicked()
            {
                self.file_request = Some(FileRequest::SaveAs);
            }
            ui.menu_button((icons::atom(icons::EXPORT), tl!("Export")), |ui| {
                for format in Format::EXPORTS {
                    let label = i18n::fmt(tl!("{format}…"), &[("format", format.name())]);
                    if ui.button(label).on_hover_text(tl!("Write a copy for another program; the project stays as it is")).clicked() {
                        self.printout = self.view_printout();
                        self.file_request = Some(FileRequest::Export(format));
                    }
                }
            });
            if ui.add(egui::Button::new((icons::atom(icons::PRINT), tl!("Print…"))).shortcut_text(ui.ctx().format_shortcut(&PRINT))).clicked() {
                self.open_print(self.view_printout());
            }
            ui.menu_button((icons::atom(icons::MONTH), tl!("Dates Shown As")), |ui| self.dates_menu(ui))
                .response
                .on_hover_text(tl!("For every plan opened here; files are the same whatever this is"));
            self.autosave_toggle(ui);
        })
        .response
    }

    /// Ctrl+N, Ctrl+O, Ctrl+S, Ctrl+Shift+S (Cmd on macOS). Ignored while the prompt is open.
    pub(crate) fn file_keys(&mut self, ctx: &egui::Context) {
        if self.start.open
            || self.external.is_some()
            || self.pool_form.is_some()
            || self.prompt.is_some()
            || self.overwrite.is_some()
            || self.recovery_offered()
            || self.browser.is_some()
            || self.report_dialog.is_some()
            || self.print_dialog.is_some()
        {
            return;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&PRINT)) {
            self.open_print(self.view_printout());
        }
        // First: Ctrl+N would match Ctrl+Shift+N too.
        if self.windows && ctx.input_mut(|i| i.consume_shortcut(&NEW_WINDOW)) {
            self.window_request = Some(None);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&NEW)) {
            self.request(Then::New);
        }
        // Save As first: Ctrl+S would match Ctrl+Shift+S too.
        let (open, save_as, save) = ctx.input_mut(|i| (i.consume_shortcut(&OPEN), i.consume_shortcut(&SAVE_AS), i.consume_shortcut(&SAVE)));
        if open {
            self.request(Then::Open(None));
        }
        if save_as {
            self.file_request = Some(FileRequest::SaveAs);
        } else if save {
            self.save();
        }
    }
}

enum Answer {
    Save,
    Discard,
    Cancel,
}

const NEW_WINDOW: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::N);
const NEW: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::N);
const OPEN: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);
const PRINT: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::P);
const SAVE: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::S);
const SAVE_AS: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND.plus(egui::Modifiers::SHIFT), egui::Key::S);

/// A project name made fit for a file name: path separators and other characters some systems
/// refuse become spaces; an empty result is "Untitled".
pub(crate) fn safe_name(name: &str) -> String {
    let s: String = name.chars().take(100).map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let s = s.trim().trim_matches('.').trim();
    if s.is_empty() { "Untitled".into() } else { s.to_owned() }
}

/// A Save As name without an extension gets `.projectcraft` (some dialogs don't add it).
fn with_extension(p: PathBuf) -> PathBuf {
    if p.extension().is_some() { p } else { p.with_extension(EXTENSION) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use projectcraft_engine::model::Project;
    use serde_json::json;

    use crate::Field;

    fn app() -> App {
        App::new(Session::new(Project::new("Test", projectcraft_engine::time::Date::EPOCH)), None)
    }

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("projectcraft-ui-files-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// File › Export › Microsoft Project XML… asks for a name, then writes a copy: the project,
    /// its file and its undo history stay as they are, and the project's own file is never
    /// written.
    #[test]
    fn a_new_project_is_empty_or_has_another_s_plan_without_its_history() {
        let dir = std::env::temp_dir().join(format!("projectcraft-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Fair.projectcraft");
        let mut s = projectcraft_engine::sample();
        s.run("baseline.set", &serde_json::json!({"slot": 0})).unwrap();
        s.run("task.setProgress", &serde_json::json!({"id": 1, "percent": 50})).unwrap();
        s.save_to(&file).unwrap();
        let mut a = App::new(projectcraft_engine::sample(), Some(dir.join("other.projectcraft")));
        a.today = "2027-01-04".parse().ok();
        a.request(Then::NewFrom(None));
        assert_eq!(a.take_file_request(), Some(FileRequest::NewFrom));
        a.file_picked(FileRequest::NewFrom, Some(file.clone()));
        let p = &a.session.project;
        assert_eq!((p.tasks.len(), p.start.to_string(), a.path.clone(), a.is_dirty()), (8, "2027-01-04".into(), None, true));
        assert!(p.tasks.iter().all(|t| t.actual_start.is_none() && t.baselines.is_empty()));
        assert!(!a.session.can_undo());
        // Unsaved, so New asks first.
        a.request(Then::New);
        assert_eq!(a.prompt.take(), Some(Then::New));
        a.proceed(Then::New);
        assert!(a.session.project.tasks.is_empty() && !a.is_dirty() && a.session.project.start.to_string() == "2027-01-04");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn file_export_writes_a_copy_and_never_the_project() {
        use egui_kittest::kittest::Queryable;
        let d = tmp("export");
        let mut a = App::new(projectcraft_engine::sample(), None);
        let own = d.join("Office move.projectcraft");
        a.file_picked(FileRequest::SaveAs, Some(own.clone()));
        a.run("task.add", json!({"name": "Mine"}));
        let saved = std::fs::read(&own).unwrap();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), a);
        h.run_steps(2);
        h.get_by_label("File").click();
        h.run_steps(3);
        assert!(h.query_by_label_contains("Save As").is_some(), "the File menu is open");
        h.get_by_label_contains("Export").click();
        h.run_steps(2);
        h.get_by_label("Microsoft Project XML…").click();
        h.run_steps(2);
        assert_eq!(h.state_mut().take_file_request(), Some(FileRequest::Export(Format::Mspdi)));
        assert_eq!(h.state().export_name(Format::Mspdi), "Office move.xml");
        let before = h.state().session.project.clone();
        let dirty = h.state().is_dirty();
        // A name without an extension gets .xml.
        h.state_mut().file_picked(FileRequest::Export(Format::Mspdi), Some(d.join("Office move")));
        let xml = d.join("Office move.xml");
        assert_eq!(std::fs::read_to_string(&xml).unwrap(), h.state().session.export(Format::Mspdi).unwrap());
        assert!(h.state().status().starts_with("Exported a copy as Microsoft Project XML"), "{}", h.state().status());
        assert_eq!(h.state().session.project, before);
        assert_eq!(h.state().path.as_deref(), Some(own.as_path()), "the project keeps its own file");
        assert_eq!(h.state().is_dirty(), dirty, "an export doesn't save the project");
        // The project's own file is refused, and so is any .projectcraft.
        for bad in [own.clone(), d.join("Other.projectcraft")] {
            h.state_mut().file_picked(FileRequest::Export(Format::Mspdi), Some(bad.clone()));
            assert!(h.state().status().starts_with("Couldn't export"), "{}", h.state().status());
        }
        assert_eq!(std::fs::read(&own).unwrap(), saved);
        assert!(!d.join("Other.projectcraft").exists());
        // Undo still undoes the task added before the export.
        h.state_mut().run("edit.undo", json!({}));
        assert!(!h.state().session.project.tasks.iter().any(|t| t.name == "Mine"));
    }

    /// File › Export › CSV… writes the task sheet as it shows: its shown columns, each cell as
    /// drawn. A column hidden with the column chooser isn't written.
    #[test]
    fn file_export_csv_writes_the_sheet_as_shown() {
        use egui_kittest::kittest::Queryable;
        let d = tmp("export-csv");
        let mut a = App::new(projectcraft_engine::sample(), None);
        a.run("view.setColumns", json!({"columns": ["Duration", "Resource Names"]}));
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), a);
        h.run_steps(2);
        h.get_by_label("File").click();
        h.run_steps(3);
        h.get_by_label_contains("Export").click();
        h.run_steps(2);
        h.get_by_label("CSV…").click();
        h.run_steps(2);
        assert_eq!(h.state_mut().take_file_request(), Some(FileRequest::Export(Format::Csv)));
        assert_eq!(h.state().export_name(Format::Csv), "Office move.csv");
        h.state_mut().file_picked(FileRequest::Export(Format::Csv), Some(d.join("Office move")));
        // Hidden columns are a loss: the export asks first.
        h.run_steps(3);
        assert!(!d.join("Office move.csv").exists());
        h.get_by_label("Save Anyway").click();
        h.run_steps(3);
        let text = std::fs::read_to_string(d.join("Office move.csv")).unwrap();
        assert!(h.state().status().starts_with("Exported a copy as CSV"), "{}", h.state().status());
        let mut lines = text.trim_start_matches('\u{FEFF}').split("\r\n");
        assert_eq!(lines.next(), Some("ID,Task Name,Duration,Resource Names"));
        // The second row as the sheet shows it.
        let id = h.state().session.project.tasks[1].id;
        let (name, duration, names) = (
            h.state().cell_text(id, Field::Name).unwrap(),
            h.state().cell_text(id, Field::Duration).unwrap(),
            h.state().cell_text(id, Field::Resources).unwrap(),
        );
        let quoted = if names.contains(',') { format!("\"{names}\"") } else { names };
        assert_eq!(lines.nth(1), Some(format!("2,{name},{duration},{quoted}").as_str()));
    }

    #[test]
    fn safe_name_strips_what_file_systems_refuse() {
        assert_eq!(safe_name("Office move"), "Office move");
        assert_eq!(safe_name("a/b\\c:d"), "a b c d");
        assert_eq!(safe_name("  ..  "), "Untitled");
        assert_eq!(safe_name(""), "Untitled");
        assert_eq!(safe_name(&"x".repeat(500)).len(), 100);
    }

    #[test]
    fn recent_list_moves_to_front_dedups_and_caps() {
        let mut list = Vec::new();
        for i in 0..12 {
            push_recent(&mut list, Path::new(&format!("/p/{i}.projectcraft")));
        }
        assert_eq!(list.len(), MAX_RECENT);
        assert_eq!(list[0], PathBuf::from("/p/11.projectcraft"));
        push_recent(&mut list, Path::new("/p/5.projectcraft"));
        assert_eq!(list[0], PathBuf::from("/p/5.projectcraft"));
        assert_eq!(list.iter().filter(|p| **p == Path::new("/p/5.projectcraft")).count(), 1);
    }

    #[test]
    fn recent_text_round_trips_and_parse_is_forgiving() {
        let list = vec![PathBuf::from("/a b/x.projectcraft"), PathBuf::from("C:\\y.projectcraft")];
        assert_eq!(parse_recent(&recent_text(&list)), list);
        let junk = "\n/a\n/a\n\r\n".to_owned() + &"/z\n".repeat(3) + &(0..20).map(|i| format!("/{i}\n")).collect::<String>();
        let parsed = parse_recent(&junk);
        assert!(parsed.len() <= MAX_RECENT);
        assert_eq!(parsed[0], PathBuf::from("/a"));
        assert_eq!(recent_text(&[PathBuf::from("/bad\nname")]), "");
    }

    #[test]
    fn edits_make_dirty_save_as_makes_clean_and_undo_back_is_clean() {
        let dir = tmp("dirty");
        let mut a = app();
        assert!(!a.is_dirty());
        a.run("task.add", json!({"name": "One"}));
        assert!(a.is_dirty());
        assert!(!a.save(), "no file yet: asks for Save As");
        assert_eq!(a.take_file_request(), Some(FileRequest::SaveAs));
        a.file_picked(FileRequest::SaveAs, Some(dir.join("plan")));
        assert_eq!(a.path.as_deref(), Some(dir.join("plan.projectcraft").as_path()));
        assert!(!a.is_dirty());
        assert!(a.session.can_undo(), "saving keeps undo");
        assert_eq!(a.take_recent_changed().map(<[PathBuf]>::to_vec), Some(vec![dir.join("plan.projectcraft")]));
        assert!(a.take_recent_changed().is_none());
        a.run("task.add", json!({}));
        a.run("edit.undo", json!({}));
        assert!(!a.is_dirty());
    }

    /// A change made while the file is picked, as in a browser, is asked about before the file
    /// takes its place; changes already given up aren't asked about twice.
    #[test]
    fn a_change_while_a_file_is_picked_is_asked_about() {
        let file = tmp("picked").join("other.projectcraft");
        let mut other = app();
        other.run("task.add", json!({"name": "Other"}));
        assert!(other.save_to(&file));
        let first = |a: &App| a.session.project.tasks.first().map(|t| t.name.clone());
        for request in [FileRequest::Open, FileRequest::NewFrom] {
            let then = |p| if request == FileRequest::Open { Then::Open(p) } else { Then::NewFrom(p) };
            let mut a = app();
            a.run("task.add", json!({"name": "Mine"}));
            // Don't Save, then the file: no second question.
            a.proceed(then(None));
            a.file_picked(request, Some(file.clone()));
            assert_eq!((first(&a).as_deref(), a.prompt.is_none()), (Some("Other"), true), "{}", a.status);
            // Typed in while the picker is open.
            let mut a = app();
            a.request(then(None));
            a.adding = Some("Mine".into());
            a.file_picked(request, Some(file.clone()));
            assert_eq!((first(&a).as_deref(), a.prompt.clone()), (Some("Mine"), Some(then(Some(file.clone())))));
        }
    }

    #[test]
    fn opening_with_unsaved_changes_prompts_and_dont_save_opens() {
        let dir = tmp("prompt");
        let file = dir.join("other.projectcraft");
        let mut other = Session::new(Project::new("Other", projectcraft_engine::time::Date::EPOCH));
        other.run("task.add", &json!({"name": "Theirs"})).unwrap();
        other.save_to(&file).unwrap();

        let mut a = app();
        a.run("task.add", json!({"name": "Mine"}));
        a.request(Then::Open(Some(file.clone())));
        assert_eq!(a.prompt, Some(Then::Open(Some(file.clone()))));
        assert_eq!(a.session.project.name, "Test", "nothing opened before the owner answers");
        // Don't Save.
        let then = a.prompt.take().unwrap();
        a.proceed(then);
        assert_eq!(a.session.project.name, "Other");
        assert!(!a.is_dirty());
        assert_eq!(a.recent.first(), Some(&file));
    }

    #[test]
    fn what_is_being_typed_in_a_cell_is_saved_and_asked_about() {
        let path = tmp("typing").join("plan.projectcraft");
        let mut app = app();
        app.run("task.add", json!({}));
        app.run("resource.add", json!({}));
        assert!(app.save_to(&path));
        app.path = Some(path.clone());
        let task = app.session.project.tasks[0].id;
        app.editing = Some((task, crate::Field::Name, "Typed task".into()));
        assert!(app.save());
        app.set_view(crate::View::ResourceSheet);
        app.resources.sel.cursor = Some(app.session.project.resources[0].id);
        app.begin_resource_edit(Some("Typed name".into()));
        assert!(app.save());
        let saved = Session::open(&path).unwrap().project;
        assert_eq!((saved.tasks[0].name.as_str(), saved.resources[0].name.as_str()), ("Typed task", "Typed name"));
        app.begin_resource_edit(Some("Another".into()));
        app.request(Then::New);
        assert!(app.prompt.is_some(), "asked, as it isn't saved");
        // A new type asks first: nothing is saved as if it had been answered.
        app.run("assignment.add", json!({"task": task.0, "resource": 1}));
        app.resources.field = crate::resource_sheet::RField::Type;
        app.begin_resource_edit(Some("Material".into()));
        assert!(!app.save() && app.resources.retype.is_some());
    }

    #[test]
    fn save_then_close_without_a_file_goes_through_save_as() {
        let dir = tmp("close");
        let mut a = app();
        a.run("task.add", json!({}));
        a.request(Then::Close);
        assert!(!a.closing);
        // Save, with no file yet: Save As, then close.
        a.prompt = None;
        a.after_save = Some(Then::Close);
        a.file_request = Some(FileRequest::SaveAs);
        assert_eq!(a.take_file_request(), Some(FileRequest::SaveAs));
        a.file_picked(FileRequest::SaveAs, None);
        assert!(!a.closing, "cancelled Save As cancels the close");
        assert!(a.after_save.is_none());
        a.after_save = Some(Then::Close);
        a.file_picked(FileRequest::SaveAs, Some(dir.join("c.projectcraft")));
        assert!(a.closing);
        assert!(dir.join("c.projectcraft").exists());
    }

    #[test]
    fn clean_project_opens_and_closes_without_asking() {
        let mut a = app();
        a.request(Then::Open(None));
        assert!(a.prompt.is_none());
        assert_eq!(a.take_file_request(), Some(FileRequest::Open));
        a.request(Then::Close);
        assert!(a.closing);
    }

    #[test]
    fn unreadable_newer_and_missing_files_leave_the_project_and_say_why() {
        let dir = tmp("bad");
        let newer = dir.join("newer.projectcraft");
        std::fs::write(&newer, r#"{"format_version": 999}"#).unwrap();
        let junk = dir.join("junk.projectcraft");
        std::fs::write(&junk, [0xff, 0xfe, 0x00]).unwrap();
        let missing = dir.join("gone.projectcraft");
        let mut a = app();
        a.recent = vec![missing.clone(), junk.clone()];
        a.run("task.add", json!({"name": "Keep"}));
        for (p, says) in [(&newer, "newer ProjectCraft"), (&junk, "not a ProjectCraft project"), (&missing, "Couldn't open")] {
            a.open_path(p);
            assert!(a.status.contains(says), "{}: {}", p.display(), a.status);
            assert_eq!(a.session.project.tasks.len(), 1);
        }
        assert_eq!(a.recent, vec![junk], "the missing file is pruned; the unreadable one stays");
    }

    #[test]
    fn a_dropped_file_waits_for_the_answer_and_never_comes_under_a_dialog() {
        let mut a = app();
        a.statistics_open = true;
        assert!(!a.file_dropped() && a.take_file_request().is_none() && a.status.contains("dialog"));
        a.statistics_open = false;
        a.run("task.add", json!({"name": "Not saved"}));
        assert!(a.file_dropped() && a.prompt.is_some() && a.take_file_request().is_none());
        a.prompt = None;
        assert!(!a.is_asking(), "cancelled: the shell lets the file go");
        let mut b = app();
        b.start.open = true;
        assert!(b.file_dropped() && !b.start.open);
        assert!(matches!(b.take_file_request(), Some(FileRequest::Open)));
    }

    #[cfg(unix)]
    #[test]
    fn a_leftover_temp_that_cannot_be_removed_is_noted_in_the_status_bar() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("sweep");
        let file = dir.join("plan.projectcraft");
        Session::new(Project::new("Plan", projectcraft_engine::time::Date::EPOCH)).save_to(&file).unwrap();
        let temp = std::fs::File::create(dir.join(".plan.projectcraft.4242-0.craft_tmp")).unwrap();
        temp.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 60 * 60)).unwrap();
        let mut a = app();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        let locked = std::fs::File::create(dir.join("probe")).is_err(); // root can write anyway
        a.open_path(&file);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(a.status.starts_with("Opened"), "{}", a.status);
        assert_eq!(a.status.contains("temporary file"), locked, "{}", a.status);
        a.open_path(&file);
        assert!(!a.status.contains("temporary file"), "removed once it can be: {}", a.status);
        assert!(!dir.join(".plan.projectcraft.4242-0.craft_tmp").exists());
    }
}
