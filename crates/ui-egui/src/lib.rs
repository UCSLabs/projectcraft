//! ProjectCraft front end: the Gantt Chart view, a task sheet with its bars on the right.
//!
//! The UI is thin: it reads [`Session`] and changes it only through [`Session::run`].
//! Colours come from [`theme::Tokens`] and text goes through [`tl!`] ([`i18n`]).
//!
//! The sheet works like a spreadsheet: click, Shift-click and Ctrl-click select rows; the arrows
//! move the focused cell (Shift extends the selection); typing or F2 edits the focused cell and
//! Enter commits and moves down, Escape cancels; Insert inserts a task above, Delete deletes the
//! selected rows, Alt+Shift+→/← indent or outdent them.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use egui::{Key, Modifiers, RichText, Sense, Stroke, Vec2};
use projectcraft_engine::model::{
    Column, Columns, MAX_WORKING_TIMES, Moment, Outline, Project, ResourceId, ResourceType, Schedule, SheetText, TaskId, TaskType, WorkingTime,
    check_working_times, clock, parse_clock,
};
use projectcraft_engine::{Session, WEEKDAYS, time::Date};
use serde_json::{Value, json};

/// An English UI string in the current interface language ([`i18n::t`]).
#[macro_export]
macro_rules! tl {
    ($s:expr) => {
        $crate::i18n::t($s)
    };
}

/// An English UI string in the current interface language in logical text order
/// ([`i18n::t_logical`]), for [`i18n::wrapped_label`] and [`i18n::fmt_logical`].
#[macro_export]
macro_rules! tl_logical {
    ($s:expr) => {
        $crate::i18n::t_logical($s)
    };
}

pub mod i18n;
pub mod theme;
pub mod timescale;

use theme::Tokens;
mod assign;
mod browser;
mod files;
mod import_report;
mod options;
pub use files::{EXTENSION, FileRequest, IMPORT_EXTENSIONS, MAX_RECENT, is_import, parse_recent, push_recent, recent_text};
mod recovery;
mod resource_sheet;
mod resource_usage;
mod selection;
mod tracking;
pub use recovery::{AUTOSAVE_EVERY, RECOVERY_EVERY, UNTITLED_RECOVERY, recovery_path};
use selection::Selection;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Field {
    Name,
    Duration,
    /// The task's work, from its assignments; typed, it is shared among them (`task.setWork`).
    Work,
    Start,
    Finish,
    Preds,
    Resources,
    /// Read-only: the task's cost, its assignments' plus its fixed cost (and its subtasks').
    Cost,
    FixedCost,
    Deadline,
    /// Fixed Units, Fixed Duration or Fixed Work.
    Type,
    /// Yes or No.
    EffortDriven,
    /// 0 to 1000: how much levelling may move the task.
    Priority,
    /// Working time its start is put off by; Level All sets it.
    LevelingDelay,
    // The Tracking table's ([`tracking::Table`]): typed, each is one `task.setProgress`; a
    // summary's are rolled up, and Actual Cost and Actual Work are always worked out.
    ActualStart,
    ActualFinish,
    PercentComplete,
    ActualDuration,
    RemainingDuration,
    ActualCost,
    ActualWork,
    /// Yes or No, as shown; typed Yes, No or Auto sets the mark (`task.setMilestone`).
    Milestone,
    // The Variance table's: Baseline (slot 0) and current less it, read-only.
    BaselineStart,
    BaselineFinish,
    StartVariance,
    FinishVariance,
    DurationVariance,
    WorkVariance,
    CostVariance,
}

/// The columns, left to right: each field, its heading and its width.
const COLUMNS: [(Field, &str, f32); 29] = [
    (Field::Name, "Task Name", NAME_W),
    (Field::Duration, "Duration", 60.0),
    (Field::Work, "Work", 60.0),
    (Field::Start, "Start", 80.0),
    (Field::Finish, "Finish", 80.0),
    (Field::Preds, "Predecessors", 100.0),
    (Field::Resources, "Resource Names", 170.0),
    (Field::Cost, "Cost", 84.0),
    (Field::FixedCost, "Fixed Cost", 84.0),
    (Field::Deadline, "Deadline", 80.0),
    (Field::Type, "Type", 100.0),
    (Field::EffortDriven, "Effort Driven", 90.0),
    (Field::Priority, "Priority", 60.0),
    (Field::LevelingDelay, "Leveling Delay", 100.0),
    (Field::ActualStart, "Actual Start", 90.0),
    (Field::ActualFinish, "Actual Finish", 90.0),
    (Field::PercentComplete, "% Complete", 84.0),
    (Field::ActualDuration, "Actual Duration", 110.0),
    (Field::RemainingDuration, "Remaining Duration", 136.0),
    (Field::ActualCost, "Actual Cost", 90.0),
    (Field::ActualWork, "Actual Work", 90.0),
    (Field::Milestone, "Milestone", 76.0),
    (Field::BaselineStart, "Baseline Start", 104.0),
    (Field::BaselineFinish, "Baseline Finish", 110.0),
    (Field::StartVariance, "Start Variance", 104.0),
    (Field::FinishVariance, "Finish Variance", 110.0),
    (Field::DurationVariance, "Duration Variance", 128.0),
    (Field::WorkVariance, "Work Variance", 104.0),
    (Field::CostVariance, "Cost Variance", 104.0),
];

impl Field {
    /// The cell field a hideable column shows.
    fn of(c: Column) -> Field {
        match c {
            Column::Duration => Field::Duration,
            Column::Work => Field::Work,
            Column::Start => Field::Start,
            Column::Finish => Field::Finish,
            Column::Predecessors => Field::Preds,
            Column::ResourceNames => Field::Resources,
            Column::Cost => Field::Cost,
            Column::FixedCost => Field::FixedCost,
            Column::Deadline => Field::Deadline,
            Column::Type => Field::Type,
            Column::EffortDriven => Field::EffortDriven,
            Column::Priority => Field::Priority,
            Column::LevelingDelay => Field::LevelingDelay,
        }
    }

    /// The hideable column it shows; `None` for Task Name.
    fn hideable(self) -> Option<Column> {
        Column::ALL.into_iter().find(|c| Field::of(*c) == self)
    }

    /// Its heading and width.
    fn column(self) -> (&'static str, f32) {
        COLUMNS.iter().find(|c| c.0 == self).map_or(("", 80.0), |c| (c.1, c.2))
    }

    /// An amount of money: shown on the right, so the digits line up.
    fn amount(self) -> bool {
        matches!(self, Field::Cost | Field::FixedCost | Field::ActualCost | Field::CostVariance)
    }
}

/// The Entry table's columns, left to right: Task Name, then the project's columns.
fn shown_fields(columns: &Columns) -> Vec<Field> {
    std::iter::once(Field::Name).chain(columns.shown().iter().map(|c| Field::of(*c))).collect()
}

/// A cell of a row (0-based) as the sheet shows it, from the project's own sheet text
/// ([`SheetText`], which a CSV export writes too) in the interface language, and whether it can be
/// typed in. The tracking columns come from the project and `schedule` ([`tracking::cell`]).
pub(crate) fn shown_cell(sheet: &SheetText, project: &Project, schedule: Option<&Schedule>, row: usize, field: Field) -> (String, bool) {
    match field.hideable() {
        None if field == Field::Name => (sheet.name(row).to_owned(), true),
        None => tracking::cell(sheet, project, schedule, row, field),
        Some(c) => {
            let text = sheet.cell(row, c);
            let text = if matches!(c, Column::Type | Column::EffortDriven) { tl!(text.as_str()).to_owned() } else { text };
            (text, sheet.editable(row, c))
        }
    }
}

/// Typed Effort Driven text: yes or no (or the start of either, or true, false, 1, 0, כן, לא), any case.
fn typed_yes_no(text: &str) -> Option<bool> {
    let t = text.trim().to_lowercase();
    match t.as_str() {
        "" => None,
        "true" | "1" | "כן" => Some(true),
        "false" | "0" | "לא" => Some(false),
        _ if "yes".starts_with(&t) => Some(true),
        _ if "no".starts_with(&t) => Some(false),
        _ => None,
    }
}

/// Typed task type text: English names/prefixes (`TaskType::from_name`), Hebrew logical catalog
/// labels, or visually reordered Hebrew labels pre-filled from [`shown_cell`].
fn typed_task_type(text: &str) -> Option<TaskType> {
    let logical = i18n::logical_of_for(i18n::Lang::Hebrew, text.trim());
    TaskType::ALL.into_iter().find(|ty| i18n::t_logical_for(i18n::Lang::Hebrew, ty.name()) == logical).or_else(|| TaskType::from_name(text).ok())
}

/// The command a typed Start or Finish issues: Start No Earlier Than or Finish No Earlier Than
/// that date. The cell keeps showing the scheduler's date, as in Microsoft Project. A typed
/// Deadline sets the deadline; an empty one clears it.
fn typed_date(field: Field, id: TaskId, text: &str) -> Option<(&'static str, Value)> {
    let ty = match field {
        Field::Start => "SNET",
        Field::Finish => "FNET",
        Field::Deadline if text.trim().is_empty() => return Some(("task.setDeadline", json!({"id": id.0}))),
        Field::Deadline => return Some(("task.setDeadline", json!({"id": id.0, "date": text.trim()}))),
        _ => return None,
    };
    Some(("task.setConstraint", json!({"id": id.0, "type": ty, "date": text.trim()})))
}

/// The command Alt+Shift+→ (indent) or Alt+Shift+← (outdent) issues for the selected rows.
fn outline_key(ids: &[TaskId], indent: bool, outdent: bool) -> Option<(&'static str, Value)> {
    let cmd = match (indent, outdent) {
        _ if ids.is_empty() => return None,
        (true, false) => "task.indent",
        (false, true) => "task.outdent",
        _ => return None,
    };
    Some((cmd, json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>()})))
}

/// The sheet keys pressed this frame, when no cell is being edited.
#[derive(Default)]
struct SheetKeys {
    /// Rows to move the cursor (negative is up), and whether Shift extends the selection.
    rows: isize,
    extend: bool,
    /// Columns to move the cursor.
    cols: isize,
    edit: bool,
    insert: bool,
    delete: bool,
    /// Text typed into the focused cell, which starts editing it.
    typed: String,
}

/// Which view fills the window, as Microsoft Project's View menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum View {
    /// The task sheet with its bars.
    #[default]
    GanttChart,
    /// The task sheet with each bar over its Baseline, progress filled in.
    TrackingGantt,
    ResourceSheet,
    /// Resources with their assignments and their work on the timescale.
    ResourceUsage,
}

impl View {
    /// The Gantt Chart or the Tracking Gantt: the task sheet with its bars.
    pub fn is_gantt(self) -> bool {
        matches!(self, View::GanttChart | View::TrackingGantt)
    }
}

/// The Change Working Time dialog's own state: the calendar picked, the weekday's working times
/// and the exception being typed. Everything else it shows is that calendar, and every change it
/// makes is a `calendar.*` command.
#[derive(Default)]
struct WorkingTimeForm {
    /// The work resource whose calendar is shown; `None` for the project calendar.
    resource: Option<ResourceId>,
    date: String,
    working: bool,
    /// The exception's own hours; blank for the default.
    from: String,
    to: String,
    /// The weekday whose working times are shown (0 is Monday), and its from/to rows as typed.
    day: usize,
    rows: Vec<(String, String)>,
    /// The weekday (and calendar) `rows` were read from; `None` reads them again.
    loaded: Option<(usize, Option<ResourceId>)>,
}

/// Weekday names for the working-times picker, Monday first.
const DAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// From/to rows as typed, blank rows skipped, as working times for a command (`8:00-12:00`); or
/// why they can't be.
fn typed_times(rows: &[(String, String)]) -> Result<Vec<String>, &'static str> {
    let mut times = Vec::new();
    for (from, to) in rows.iter().filter(|(f, t)| !(f.trim().is_empty() && t.trim().is_empty())) {
        let (Ok(f), Ok(t)) = (parse_clock(from), parse_clock(to)) else {
            return Err(tl!("Enter times as H:MM, such as 8:00 or 17:30."));
        };
        times.push(WorkingTime::new(f, t).map_err(|_| tl!("Each working time must end after it starts."))?);
    }
    check_working_times(&times).map_err(|_| tl!("Working times must be in order and must not overlap."))?;
    Ok(times.iter().map(ToString::to_string).collect())
}

/// Working times as the dialog lists them: `9:00–13:00, 14:00–16:00`.
fn times_text(times: &[WorkingTime]) -> String {
    times.iter().map(|w| format!("{}–{}", clock(w.from), clock(w.to))).collect::<Vec<_>>().join(", ")
}

/// What to tell the owner about a project just opened: work resources whose calendar leaves them
/// no working weekday (a file can hold that, the commands can't make it), which are scheduled on
/// the project calendar instead.
fn calendar_notice(project: &projectcraft_engine::model::Project) -> Option<String> {
    match project.resources_on_the_project_calendar().as_slice() {
        [] => None,
        names => Some(i18n::fmt(
            tl!("{names}: no working weekday on their own calendar, so scheduled on the project calendar"),
            &[("names", &names.join(", "))],
        )),
    }
}

pub struct App {
    pub session: Session,
    /// Where Save writes, if anywhere.
    pub path: Option<std::path::PathBuf>,
    /// The cell being typed in and its text; committed as one command when editing ends.
    editing: Option<(TaskId, Field, String)>,
    /// The editor opened this frame and wants the keyboard focus.
    focus_editor: bool,
    /// Enter ended the edit: the cursor moves down once it's committed.
    down_after_edit: bool,
    /// The selected rows and the focused cell's row; `field` is its column.
    sel: Selection,
    field: Field,
    /// A click on a cell this frame: its row, its column (none for the ID column), the modifiers, and whether it was a double click.
    clicked: Option<(TaskId, Option<Field>, Modifiers, bool)>,
    status: String,
    /// Light, dark or the system's; put into egui on the next frame.
    pub appearance: egui::ThemePreference,
    themed: Option<egui::ThemePreference>,
    /// The project as last opened or saved; differing from it means unsaved changes.
    saved: projectcraft_engine::model::Project,
    /// Recently opened or saved files, newest first (the shell loads and persists it).
    pub recent: Vec<std::path::PathBuf>,
    recent_changed: bool,
    language_changed: bool,
    /// A dialog for the shell to show.
    file_request: Option<FileRequest>,
    /// The unsaved-changes prompt, and what follows it.
    prompt: Option<files::Then>,
    /// What follows a Save As started from the prompt.
    after_save: Option<files::Then>,
    /// The owner chose to close; the window closes.
    closing: bool,
    title: String,
    /// Autosave and the recovery copy; `None` keeps nothing (the sample, screenshots).
    keeper: Option<recovery::Keeper>,
    /// The Change Working Time dialog, while it is open.
    working_time: Option<WorkingTimeForm>,
    /// The Project Options dialog, while it is open.
    options: Option<options::OptionsForm>,
    /// The built-in file browser, while it is open (when the system dialog can't be shown).
    browser: Option<Box<browser::FileBrowser>>,
    /// The folder the built-in browser showed last; it opens there next time.
    browser_dir: Option<std::path::PathBuf>,
    /// The Gantt Chart's day width in points: view state, not saved and not undone.
    day_w: f32,
    /// The Resource Usage view's day width in points, likewise.
    usage_day_w: f32,
    /// The view showing: view state, not saved and not undone.
    pub view: View,
    /// The Resource Sheet's selection and editing.
    resources: resource_sheet::ResourceSheet,
    /// The Assign Resources dialog, while it is open.
    assign: Option<assign::AssignForm>,
    /// The Columns dialog is open.
    columns_open: bool,
    /// The project was imported and hasn't been saved as a `.projectcraft` yet.
    unsaved_import: bool,
    /// The import report, while it shows: the imported file's name and the report.
    import_report: Option<(String, projectcraft_engine::interchange::ImportReport)>,
    /// The task sheet's table: view state, not saved and not undone.
    table: tracking::Table,
    /// Task Information, while it is open.
    info: Option<tracking::InfoForm>,
    /// Set Baseline or Clear Baseline, Update Project and Status Date, while open.
    baseline: Option<tracking::BaselineForm>,
    update: Option<tracking::UpdateForm>,
    status_date: Option<tracking::StatusForm>,
    /// Today, from the shell's clock: where the Status Date picker starts and when a baseline is
    /// saved. The project itself never reads the clock; `None` (tests, screenshots) leaves both out.
    pub today: Option<Date>,
}

const ROW_H: f32 = 22.0;
/// The ID column: room for five digits.
const ID_W: f32 = 40.0;
/// The indicators column: room for two indicators side by side.
const IND_W: f32 = 36.0;
/// How far each outline level indents a task name.
const INDENT_W: f32 = 16.0;
const NAME_W: f32 = 220.0;

impl App {
    pub fn new(session: Session, path: Option<std::path::PathBuf>) -> Self {
        let saved = session.project.clone();
        let status = calendar_notice(&session.project).unwrap_or_default();
        App {
            session,
            path,
            editing: None,
            focus_editor: false,
            down_after_edit: false,
            sel: Selection::default(),
            field: Field::Name,
            clicked: None,
            status,
            appearance: egui::ThemePreference::System,
            themed: None,
            saved,
            recent: Vec::new(),
            recent_changed: false,
            language_changed: false,
            file_request: None,
            prompt: None,
            after_save: None,
            closing: false,
            title: String::new(),
            keeper: None,
            working_time: None,
            options: None,
            browser: None,
            browser_dir: None,
            day_w: timescale::Preset::Days.day_w(),
            usage_day_w: resource_usage::day_w(timescale::Preset::Days),
            view: View::default(),
            resources: resource_sheet::ResourceSheet::default(),
            assign: None,
            columns_open: false,
            unsaved_import: false,
            import_report: None,
            table: tracking::Table::default(),
            info: None,
            baseline: None,
            update: None,
            status_date: None,
            today: None,
        }
    }

    /// The status bar's message, if any (the last error, or what Open or Save did).
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Switches the active interface language and marks it for the shell to persist.
    pub fn set_language(&mut self, lang: i18n::Lang) {
        i18n::set_current(lang);
        self.language_changed = true;
    }

    /// Returns the newly chosen language if the user changed it since the last call.
    pub fn take_language_changed(&mut self) -> Option<i18n::Lang> {
        std::mem::take(&mut self.language_changed).then(i18n::current)
    }

    /// Runs a command; an error goes to the status bar. True when it ran.
    fn run(&mut self, id: &str, params: Value) -> bool {
        self.status = match self.session.run(id, &params) {
            Ok(()) => String::new(),
            Err(e) => e.to_string(),
        };
        self.status.is_empty()
    }

    /// Every row's Unique ID, top to bottom.
    fn order(&self) -> Vec<TaskId> {
        self.session.project.tasks.iter().map(|t| t.id).collect()
    }

    /// The timescale preset (from the View menu) of the view showing: the Gantt Chart's or
    /// Resource Usage's.
    pub fn set_timescale(&mut self, preset: timescale::Preset) {
        if self.view == View::ResourceUsage {
            self.usage_day_w = resource_usage::day_w(preset);
        } else {
            self.day_w = preset.day_w();
        }
    }

    /// One zoom step in (wider days) or out, of the view showing.
    pub fn zoom(&mut self, zoom_in: bool) {
        let w = self.timescale_w();
        let w = if zoom_in { timescale::zoom_in(w) } else { timescale::zoom_out(w) };
        if self.view == View::ResourceUsage {
            self.usage_day_w = w;
        } else {
            self.day_w = w;
        }
    }

    /// The day width of the view showing.
    fn timescale_w(&self) -> f32 {
        if self.view == View::ResourceUsage { self.usage_day_w } else { self.day_w }
    }

    /// Opens the Change Working Time dialog on the project calendar.
    pub fn open_change_working_time(&mut self) {
        self.working_time = Some(WorkingTimeForm::default());
        self.status.clear();
    }

    /// Each frame before [`App::ui`], and also while the window is minimized or hidden, when `ui`
    /// does not run: the window's close request, held back while there are unsaved changes.
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.intercept_close(ctx);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.themed != Some(self.appearance) {
            theme::apply(&ctx, self.appearance);
            self.themed = Some(self.appearance);
        }
        if i18n::current() == i18n::Lang::Hebrew && !theme::hebrew_font_available(&ctx) {
            // Fall back to English for this session without marking `language_changed` so the
            // user's saved or locale-derived Hebrew preference is not overwritten.
            i18n::set_current(i18n::Lang::English);
        }
        self.file_keys(&ctx);
        let (undo, redo) = ctx.input_mut(|i| (i.consume_key(egui::Modifiers::COMMAND, Key::Z), i.consume_key(egui::Modifiers::COMMAND, Key::Y)));
        let (zoom_in, zoom_out) = ctx.input_mut(|i| {
            let zoom_in = i.consume_key(egui::Modifiers::COMMAND, Key::Equals) | i.consume_key(egui::Modifiers::COMMAND, Key::Plus);
            (zoom_in, i.consume_key(egui::Modifiers::COMMAND, Key::Minus))
        });
        if zoom_in {
            self.zoom(true);
        }
        if zoom_out {
            self.zoom(false);
        }
        if undo {
            self.run("edit.undo", json!({}));
        }
        if redo {
            self.run("edit.redo", json!({}));
        }
        // Shift+F2: Task Information, as in Microsoft Project.
        if self.view.is_gantt() && ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F2)) {
            self.open_task_information();
        }
        // Alt+F10: Assign Resources, as in Microsoft Project.
        if self.view.is_gantt() && ctx.input_mut(|i| i.consume_key(Modifiers::ALT, Key::F10)) {
            self.open_assign_resources();
        }
        if self.assign.as_ref().is_some_and(|f| self.session.project.task(f.task).is_err()) {
            self.assign = None;
        }
        // Undo, redo or a file opened can take rows away.
        let order = self.order();
        self.sel.prune(&order, None);
        let resource_order = self.resource_order();
        self.resources.sel.prune(&resource_order, None);
        if self.resources.editing.as_ref().is_some_and(|(id, _, _)| !resource_order.contains(id)) {
            self.resources.editing = None;
        }
        // Undo, redo or a file opened can hide the focused column.
        let fields = self.fields();
        if !fields.contains(&self.field) {
            self.field = Field::Name;
        }
        if self.editing.as_ref().is_some_and(|(_, f, _)| !fields.contains(f)) {
            self.editing = None;
        }
        self.sheet_keys(&ctx);

        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                self.file_menu(ui);
                i18n::menu_button(ui, "Project", false, |ui| {
                    if i18n::button(ui, "Change Working Time…").clicked() {
                        self.open_change_working_time();
                    }
                    if i18n::button(ui, "Options…").clicked() {
                        self.open_project_options();
                    }
                    ui.separator();
                    if i18n::button(ui, "Status Date…").on_hover_text(tl!("The date progress is reported as of")).clicked() {
                        self.open_status_date();
                        ui.close();
                    }
                    let tip = tl!("Mark the work scheduled up to the status date as done");
                    if i18n::button(ui, "Update Project…").on_hover_text(tip).clicked() {
                        self.open_update_project();
                        ui.close();
                    }
                    if i18n::button(ui, "Set Baseline…").on_hover_text(tl!("Save the current schedule to compare against")).clicked() {
                        self.open_baseline(false);
                        ui.close();
                    }
                    let any = self.session.project.tasks.iter().any(|t| !t.baselines.is_empty());
                    if i18n::add_button(ui, any, "Clear Baseline…", None).clicked() {
                        self.open_baseline(true);
                        ui.close();
                    }
                    ui.separator();
                    let can = self.view.is_gantt() && self.sel.cursor.is_some();
                    if i18n::add_button(ui, can, "Task Information…", Some("Shift+F2")).clicked() {
                        self.open_task_information();
                        ui.close();
                    }
                });
                self.view_menu(ui);
                self.resource_menu(ui);
                ui.separator();
                ui.heading(&self.session.project.name);
                ui.separator();
                if self.view == View::ResourceSheet {
                    if i18n::button(ui, "New Resource").clicked() {
                        self.insert_resource();
                    }
                } else {
                    if i18n::button(ui, "New Task").clicked() {
                        self.run("task.add", json!({}));
                    }
                    let can = self.sel.cursor.is_some();
                    if i18n::add_button(ui, can, "Assign Resources…", None)
                        .on_hover_text(tl!("Assign resources to the selected tasks (Alt+F10)"))
                        .clicked()
                    {
                        self.open_assign_resources();
                    }
                }
                if i18n::add_button(ui, self.session.can_undo(), "Undo", None).clicked() {
                    self.run("edit.undo", json!({}));
                }
                if i18n::add_button(ui, self.session.can_redo(), "Redo", None).clicked() {
                    self.run("edit.redo", json!({}));
                }
                if i18n::button(ui, "Open").clicked() {
                    self.request(files::Then::Open(None));
                }
                if i18n::button(ui, "Save").clicked() {
                    self.save();
                }
                // Zoom belongs to a view with a timescale.
                if self.view != View::ResourceSheet {
                    ui.separator();
                    self.zoom_control(ui);
                }
            });
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            let (visual, logical) = match &self.session.schedule {
                Err(e) => {
                    let err = e.to_string();
                    (
                        i18n::fmt(tl!("Can't schedule: {error}"), &[("error", &err)]),
                        i18n::fmt_logical(tl_logical!("Can't schedule: {error}"), &[("error", &err)]),
                    )
                }
                Ok(s) if self.status.is_empty() => {
                    let p = &self.session.project;
                    let start = p.start.to_string();
                    let finish = s.finish.to_string();
                    let cost = p.currency.format(p.total_cost());
                    let args = [("start", start.as_str()), ("finish", finish.as_str()), ("cost", cost.as_str())];
                    (
                        i18n::fmt(tl!("Start {start} · Finish {finish} · Cost {cost}"), &args),
                        i18n::fmt_logical(tl_logical!("Start {start} · Finish {finish} · Cost {cost}"), &args),
                    )
                }
                Ok(_) => (self.status.clone(), i18n::logical_of(&self.status).to_owned()),
            };
            i18n::a11y_label(ui.label(visual), egui::Role::Label, &logical);
        });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::both().show(ui, |ui| match self.view {
                View::GanttChart | View::TrackingGantt => self.sheet(ui),
                View::ResourceSheet => self.resource_sheet(ui),
                View::ResourceUsage => self.resource_usage(ui),
            });
        });
        self.change_working_time(&ctx);
        self.project_options(&ctx);
        self.assign_resources(&ctx);
        self.columns_dialog(&ctx);
        self.retype_prompt(&ctx);
        self.delete_resources_prompt(&ctx);
        self.unsaved_prompt(&ctx);
        self.import_report_dialog(&ctx);
        self.task_information(&ctx);
        self.baseline_dialog(&ctx);
        self.update_project_dialog(&ctx);
        self.status_date_dialog(&ctx);
        self.recovery_prompt(&ctx);
        self.file_browser(&ctx);
        self.update_title(&ctx);
    }

    /// The sheet's keyboard: Alt+Shift+→/← always; the rest only while no cell is being edited
    /// and no other text field has the keyboard.
    fn sheet_keys(&mut self, ctx: &egui::Context) {
        let order = self.order();
        let modal = self.prompt.is_some()
            || self.working_time.is_some()
            || self.options.is_some()
            || self.assign.is_some()
            || self.columns_open
            || self.resources.retype.is_some()
            || self.resources.delete.is_some()
            || self.browser.is_some()
            || self.import_report.is_some()
            || self.info.is_some()
            || self.baseline.is_some()
            || self.update.is_some()
            || self.status_date.is_some()
            || self.keeper.as_ref().is_some_and(|k| k.offer.is_some());
        if self.view == View::ResourceSheet {
            if self.resources.editing.is_some() || ctx.text_edit_focused() || modal {
                return;
            }
            let k = read_sheet_keys(ctx, self.resources.sel.cursor.is_some());
            self.resource_keys(k);
            return;
        }
        if self.view == View::ResourceUsage {
            return;
        }
        let alt_shift = Modifiers::ALT | Modifiers::SHIFT;
        let (indent, outdent) = ctx.input_mut(|i| (i.consume_key(alt_shift, Key::ArrowRight), i.consume_key(alt_shift, Key::ArrowLeft)));
        let ids = match &self.editing {
            Some((id, _, _)) => vec![*id],
            None => self.sel.ids(&order),
        };
        if let Some((cmd, params)) = outline_key(&ids, indent, outdent) {
            self.run(cmd, params);
        }
        if self.editing.is_some() || ctx.text_edit_focused() || modal {
            return;
        }
        let k = read_sheet_keys(ctx, self.sel.cursor.is_some());
        if k.rows != 0 {
            self.sel.step(&order, k.rows, k.extend);
        }
        if k.cols != 0 {
            let fields = self.fields();
            let at = fields.iter().position(|f| *f == self.field).unwrap_or(0);
            self.field = fields.get(at.saturating_add_signed(k.cols)).copied().unwrap_or(self.field);
            if self.sel.cursor.is_none() {
                self.sel.step(&order, 0, false);
            }
        }
        if k.edit || !k.typed.trim().is_empty() {
            self.begin_edit((!k.typed.is_empty()).then_some(k.typed));
        }
        if k.insert {
            self.insert_row();
        }
        if k.delete {
            self.delete_rows();
        }
    }

    /// Switches the view. An edit in progress is committed first, as a click elsewhere would.
    pub fn set_view(&mut self, view: View) {
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        if let Some((id, field, text)) = self.resources.editing.take() {
            self.commit_resource(id, field, text);
        }
        self.view = view;
    }
}

/// The sheet keys pressed this frame (either sheet). `typing`: a cell has the focus, so typed
/// text starts editing it and is taken out of the input.
fn read_sheet_keys(ctx: &egui::Context, typing: bool) -> SheetKeys {
    ctx.input_mut(|i| {
        let mut k = SheetKeys::default();
        // Shift+arrow first: a plain-arrow shortcut would match it too.
        for (key, by) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
            if i.consume_key(Modifiers::SHIFT, key) {
                (k.rows, k.extend) = (by, true);
            } else if i.consume_key(Modifiers::NONE, key) {
                k.rows = by;
            }
        }
        if i.consume_key(Modifiers::NONE, Key::Enter) {
            k.rows = 1;
        }
        for (key, by) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1), (Key::Tab, 1)] {
            if i.consume_key(Modifiers::NONE, key) {
                k.cols = by;
            }
        }
        k.edit = i.consume_key(Modifiers::NONE, Key::F2);
        k.insert = i.consume_key(Modifiers::NONE, Key::Insert);
        k.delete = i.consume_key(Modifiers::NONE, Key::Delete);
        if typing && !i.modifiers.command && !i.modifiers.alt {
            // Taken out of the input, so the editor this starts doesn't type it a second time.
            i.events.retain(|e| match e {
                egui::Event::Text(t) => {
                    k.typed.push_str(t);
                    false
                }
                _ => true,
            });
        }
        k
    })
}

impl App {
    /// Starts editing the focused cell, with `typed` replacing its text, or (F2) its text as it is.
    fn begin_edit(&mut self, typed: Option<String>) {
        let Some(id) = self.sel.cursor else { return };
        let Some(text) = self.cell_text(id, self.field) else { return };
        self.editing = Some((id, self.field, typed.unwrap_or(text)));
        self.focus_editor = true;
    }

    /// Insert: a new task above the focused row (at the end with none), which takes the focus.
    fn insert_row(&mut self) {
        let next = TaskId(self.session.project.next_id.max(1));
        let params = match self.sel.cursor {
            Some(c) => json!({"before": c.0}),
            None => json!({}),
        };
        if self.run("task.insert", params) && self.session.project.row_of(next).is_some() {
            self.sel.select_only(next);
            self.field = Field::Name;
        }
    }

    /// Delete: the selected rows (each with its subtasks). The focus stays on the same row number.
    fn delete_rows(&mut self) {
        let order = self.order();
        let ids = self.sel.ids(&order);
        if ids.is_empty() {
            return;
        }
        let at = self.sel.cursor.and_then(|c| order.iter().position(|t| *t == c));
        if self.run("task.delete", json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>()})) {
            self.sel.prune(&self.order(), at);
        }
    }

    /// A cell's text as the sheet shows it; `None` where it can't be edited: the cost, and a
    /// summary's duration, work, type and effort-driven setting, which follow its subtasks.
    pub(crate) fn cell_text(&self, id: TaskId, field: Field) -> Option<String> {
        let p = &self.session.project;
        let row = p.tasks.iter().position(|t| t.id == id)?;
        let sheet = SheetText::new(p, self.session.schedule.as_ref().ok());
        let (text, editable) = shown_cell(&sheet, p, self.session.schedule.as_ref().ok(), row, field);
        editable.then_some(text)
    }

    /// Issues the command for a cell's new text.
    pub(crate) fn commit(&mut self, id: TaskId, field: Field, text: String) {
        if self.cell_text(id, field).as_deref() == Some(text.as_str()) {
            return;
        }
        match field {
            Field::Name => {
                self.run("task.rename", json!({"id": id.0, "name": text}));
            }
            Field::Duration => {
                // The text as typed: the command reads its unit, and keeps it for display.
                self.run("task.setDuration", json!({"id": id.0, "duration": text.trim()}));
            }
            Field::Start | Field::Finish | Field::Deadline => {
                if let Some((cmd, params)) = typed_date(field, id, &text) {
                    self.run(cmd, params);
                }
            }
            // Row IDs become Unique IDs; each lag goes as typed, so it keeps its unit and value.
            Field::Preds => match self.session.project.preds_rows_to_ids(&text) {
                Ok(by_id) => {
                    self.run("task.setPredecessors", json!({"id": id.0, "text": by_id}));
                }
                Err(e) => self.status = e.to_string(),
            },
            // Names as typed; a new name makes a work resource, and the status line says so.
            Field::Resources => {
                let before = self.session.project.clone();
                if self.run("task.setResourceNames", json!({"id": id.0, "text": text})) {
                    self.status = assign::created_message(&before, &self.session.project).unwrap_or_default();
                }
            }
            // Read in the project currency; the command takes whole minor units.
            Field::FixedCost => match self.session.project.currency.parse(&text) {
                Ok(amount) => {
                    self.run("task.setFixedCost", json!({"id": id.0, "amount": amount}));
                }
                Err(e) => self.status = e.to_string(),
            },
            Field::Cost => {}
            // Hours when no unit is typed; shared among the work resources as the type says.
            Field::Work => {
                self.run("task.setWork", json!({"id": id.0, "work": text.trim()}));
            }
            Field::Type => match typed_task_type(&text) {
                Some(ty) => {
                    self.run("task.setType", json!({"id": id.0, "type": ty.name()}));
                }
                None => self.status = tl!("Type Fixed Units, Fixed Duration or Fixed Work.").to_owned(),
            },
            Field::EffortDriven => match typed_yes_no(&text) {
                Some(on) => {
                    self.run("task.setType", json!({"id": id.0, "effortDriven": on}));
                }
                None => self.status = tl!("Type Yes or No.").to_owned(),
            },
            Field::Priority => match text.trim().parse::<i64>() {
                Ok(n) => {
                    self.run("task.setPriority", json!({"id": id.0, "priority": n}));
                }
                Err(_) => self.status = tl!("Type a priority from 0 to 1000.").to_owned(),
            },
            // As typed, in days when no unit is given; empty clears it.
            Field::LevelingDelay => {
                let text = if text.trim().is_empty() { "0" } else { text.trim() };
                self.run("task.setLevelingDelay", json!({"id": id.0, "delay": text}));
            }
            _ => self.commit_tracking(id, field, &text),
        }
    }

    /// Resource: Assign Resources, and levelling: Level All delays tasks until no resource is
    /// overallocated (the status bar says what it did); Clear Leveling takes the delays away.
    /// Each is one undo step.
    fn resource_menu(&mut self, ui: &mut egui::Ui) {
        i18n::menu_button(ui, "Resource", false, |ui| {
            let can = self.view.is_gantt() && self.sel.cursor.is_some();
            if i18n::add_button(ui, can, "Assign Resources…", Some("Alt+F10")).clicked() {
                self.open_assign_resources();
                ui.close();
            }
            ui.separator();
            if i18n::button(ui, "Level All").on_hover_text(tl!("Delay tasks until no resource is overallocated, day by day")).clicked() {
                self.level_all();
                ui.close();
            }
            let levelled = self.session.project.tasks.iter().any(|t| t.leveling_delay > 0);
            if i18n::add_button(ui, levelled, "Clear Leveling", None).on_hover_text(tl!("Take away every levelling delay")).clicked() {
                self.run("project.clearLeveling", json!({}));
                ui.close();
            }
        });
    }

    /// Level All, with what it did in the status bar.
    pub fn level_all(&mut self) {
        if self.run("project.level", json!({})) {
            self.status = self.session.level_report().map(|r| r.text(&self.session.project)).unwrap_or_default();
        }
    }

    /// View: the timescale presets and zoom.
    fn view_menu(&mut self, ui: &mut egui::Ui) {
        i18n::menu_button(ui, "View", false, |ui| {
            for (view, label) in [
                (View::GanttChart, "Gantt Chart"),
                (View::TrackingGantt, "Tracking Gantt"),
                (View::ResourceSheet, "Resource Sheet"),
                (View::ResourceUsage, "Resource Usage"),
            ] {
                if i18n::radio(ui, self.view == view, label).clicked() {
                    self.set_view(view);
                    ui.close();
                }
            }
            ui.separator();
            let dim = Tokens::get(ui.ctx()).text_dim;
            i18n::rich_label(ui, "Table", |r| r.color(dim));
            for table in tracking::Table::ALL {
                if i18n::add_radio(ui, self.view.is_gantt(), self.table == table, table.label()).clicked() {
                    self.set_table(table);
                    ui.close();
                }
            }
            let entry = self.view.is_gantt() && self.table == tracking::Table::Entry;
            if i18n::add_button(ui, entry, "Columns…", None).on_hover_text(tl!("Show or hide the Entry table's columns")).clicked() {
                self.open_columns();
                ui.close();
            }
            ui.separator();
            let dim = Tokens::get(ui.ctx()).text_dim;
            i18n::rich_label(ui, "Timescale", |r| r.color(dim));
            let current = timescale::Preset::of(self.timescale_w());
            for preset in timescale::Preset::ALL {
                if i18n::radio(ui, current == preset, preset.label()).clicked() {
                    self.set_timescale(preset);
                    ui.close();
                }
            }
            ui.separator();
            // "Ctrl+=" rather than egui's "Ctrl+Equals".
            let shortcut = |key: Key, sign: &str| {
                ui.ctx().format_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key)).replace(key.name(), sign)
            };
            let (in_keys, out_keys) = (shortcut(Key::Equals, "="), shortcut(Key::Minus, "-"));
            let (w, timed) = (self.timescale_w(), self.view != View::ResourceSheet);
            if i18n::add_button(ui, timed && w < timescale::MAX_DAY_W, "Zoom In", Some(&in_keys)).clicked() {
                self.zoom(true);
            }
            if i18n::add_button(ui, timed && w > timescale::MIN_DAY_W, "Zoom Out", Some(&out_keys)).clicked() {
                self.zoom(false);
            }
            ui.separator();
            i18n::menu_button(ui, "Language", true, |ui| {
                let active = i18n::current();
                let hebrew_ok = theme::hebrew_font_available(ui.ctx());
                for lang in i18n::Lang::ALL {
                    if lang == i18n::Lang::Pseudo || (lang == i18n::Lang::Hebrew && !hebrew_ok) {
                        continue;
                    }
                    let r = ui.radio(active == lang, lang.name_visual());
                    let selected = active == lang || r.clicked();
                    if i18n::a11y_label_selected(r, egui::Role::RadioButton, selected, lang.name()).clicked() {
                        self.set_language(lang);
                        ui.close();
                    }
                }
            });
        });
    }

    /// Opens the Columns dialog. An edit in progress is committed first, as its column may go.
    pub fn open_columns(&mut self) {
        if let Some((id, field, text)) = self.editing.take() {
            self.commit(id, field, text);
        }
        self.columns_open = true;
    }

    /// The Columns dialog: a checkbox for each task sheet column. Each tick shows or hides its
    /// column at once (`view.setColumns`, one undo step); ID and Task Name always show.
    fn columns_dialog(&mut self, ctx: &egui::Context) {
        if !self.columns_open {
            return;
        }
        let t = Tokens::get(ctx);
        let current = self.session.project.columns.clone();
        let mut chosen: Option<Columns> = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("columns")).show(ctx, |ui| {
            ui.set_width(260.0);
            i18n::heading(ui, "Columns");
            i18n::rich_label(ui, "The task sheet's columns; saved with the project", |r| r.color(t.text_dim));
            ui.add_space(8.0);
            for always in ["ID", "Task Name"] {
                let mut always_on = true;
                i18n::enabled_checkbox(ui, false, &mut always_on, always).on_disabled_hover_text(tl!("Always shown"));
            }
            for c in Column::ALL {
                let mut on = current.contains(c);
                if i18n::checkbox(ui, &mut on, c.name()).changed() {
                    chosen = Some(current.with(c, on));
                }
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if i18n::add_button(ui, current != Columns::all(), "Show All", None).clicked() {
                    chosen = Some(Columns::all());
                }
                if i18n::button(ui, "Close").clicked() {
                    close = true;
                }
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if let Some(cols) = chosen {
            let names: Vec<&str> = cols.shown().iter().map(|c| c.name()).collect();
            self.run("view.setColumns", json!({"columns": names}));
        }
        if close || modal.should_close() {
            self.columns_open = false;
        }
    }

    /// The toolbar's zoom control: out, the preset showing, in.
    fn zoom_control(&mut self, ui: &mut egui::Ui) {
        let w = self.timescale_w();
        if i18n::a11y_label(ui.add_enabled(w > timescale::MIN_DAY_W, egui::Button::new("−")), egui::Role::Button, tl_logical!("Zoom Out"))
            .on_hover_text(tl!("Zoom Out"))
            .clicked()
        {
            self.zoom(false);
        }
        let current = timescale::Preset::of(w);
        let combo = egui::ComboBox::from_id_salt("timescale").selected_text(tl!(current.label())).width(72.0).show_ui(ui, |ui| {
            for preset in timescale::Preset::ALL {
                if i18n::selectable_label(ui, current == preset, preset.label()).clicked() {
                    self.set_timescale(preset);
                }
            }
        });
        // No visible label beside it: the name screen readers announce.
        combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl_logical!("Timescale")));
        if i18n::a11y_label(ui.add_enabled(w < timescale::MAX_DAY_W, egui::Button::new("+")), egui::Role::Button, tl_logical!("Zoom In"))
            .on_hover_text(tl!("Zoom In"))
            .clicked()
        {
            self.zoom(true);
        }
    }

    /// Change Working Time: tick the working weekdays, set each weekday's working times, add and
    /// remove exceptions (a working one with its own times). Every change is a command, so each is
    /// one undo step and a refused one (no working weekday, overlapping times) changes nothing.
    fn change_working_time(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.working_time.take() else { return };
        let project = &self.session.project;
        // A resource deleted or made a material since (by undo, say): back to the project calendar.
        if form.resource.is_some_and(|r| project.resource(r).map_or(true, |r| r.kind != ResourceType::Work)) {
            form.resource = None;
        }
        // Borrowed, never copied: the project calendar, and the resource's own days if one is shown.
        let base = &project.calendar;
        let picked = form.resource.and_then(|r| project.resource(r).ok());
        let own = picked.map(|r| &r.calendar);
        // Each weekday's times as set: a resource's own, or the project calendar's.
        let set_times = |i: usize| match own {
            Some(c) => c.weekday_times(base, i),
            None => base.weekday_times(i),
        };
        let set_working: [bool; 7] = std::array::from_fn(|i| !set_times(i).is_empty());
        if form.loaded != Some((form.day, form.resource)) {
            form.rows = set_times(form.day).iter().map(|w| (clock(w.from), clock(w.to))).collect();
            form.loaded = Some((form.day, form.resource));
        }
        // Each command names the calendar it changes: the one shown as this frame began.
        let shown_resource = form.resource;
        let on = |mut params: Value| {
            if let (Some(r), Some(m)) = (shown_resource, params.as_object_mut()) {
                m.insert("resource".into(), json!(r.0));
            }
            params
        };
        let error = self.status.clone();
        let t = Tokens::get(ctx);
        let mut commands: Vec<(&'static str, Value)> = Vec::new();
        let mut invalid: Option<&'static str> = None;
        let (mut add, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("change_working_time")).show(ctx, |ui| {
            ui.set_width(520.0);
            i18n::heading(ui, "Change Working Time");
            ui.horizontal(|ui| {
                let label = i18n::label(ui, "For calendar");
                let shown = picked.map_or_else(|| tl!("Project calendar").to_owned(), |r| r.name.clone());
                egui::ComboBox::from_id_salt("working_time_calendar")
                    .selected_text(shown)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        i18n::selectable_value(ui, &mut form.resource, None, "Project calendar");
                        // Listed only while open, and only the rows in view drawn: a plan may
                        // have thousands of people.
                        let people: Vec<(ResourceId, &str)> =
                            project.resources.iter().filter(|r| r.kind == ResourceType::Work).map(|r| (r.id, r.name.as_str())).collect();
                        let row_h = ui.spacing().interact_size.y;
                        egui::ScrollArea::vertical().max_height(row_h * 12.0).show_rows(ui, row_h, people.len(), |ui, range| {
                            for (id, name) in people.get(range).into_iter().flatten() {
                                ui.selectable_value(&mut form.resource, Some(*id), *name);
                            }
                        });
                    })
                    .response
                    .labelled_by(label.id);
            });
            if form.resource.is_some() {
                i18n::wrapped_label(ui, tl_logical!("Based on the project calendar: only what differs is its own."), |r| r.color(t.text_dim));
            }
            ui.add_space(10.0);

            i18n::rich_label(ui, "Working days", |r| r.strong());
            let mut working = set_working;
            ui.horizontal(|ui| {
                for (w, name) in working.iter_mut().zip(WEEKDAYS) {
                    i18n::checkbox(ui, w, name);
                }
            });
            if working != set_working {
                let weekdays: Vec<&str> = WEEKDAYS.iter().zip(working).filter(|(_, w)| *w).map(|(n, _)| *n).collect();
                commands.push(("calendar.setWorking", on(json!({ "weekdays": weekdays }))));
            }
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                let label = i18n::rich_label(ui, "Working times for", |r| r.strong());
                let shown = DAY_NAMES.get(form.day).copied().unwrap_or("");
                egui::ComboBox::from_id_salt("working_times_day")
                    .selected_text(tl!(shown))
                    .show_ui(ui, |ui| {
                        for (i, name) in DAY_NAMES.iter().enumerate() {
                            i18n::selectable_value(ui, &mut form.day, i, name);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if let Some(c) = &own {
                    let mine = c.week.get(form.day).is_some_and(Option::is_some);
                    i18n::rich_label(ui, if mine { "its own" } else { "as the project calendar" }, |r| r.color(t.text_dim));
                }
            });
            if form.rows.is_empty() {
                i18n::rich_label(ui, "Non-working: add working times to work this day.", |r| r.color(t.text_dim));
            }
            let mut remove = None;
            for (i, (from, to)) in form.rows.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    i18n::label(ui, "From");
                    ui.add(egui::TextEdit::singleline(from).hint_text("8:00").desired_width(56.0));
                    i18n::label(ui, "To");
                    ui.add(egui::TextEdit::singleline(to).hint_text("12:00").desired_width(56.0));
                    if i18n::small_button(ui, "Delete").on_hover_text(tl!("Delete these working times")).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                form.rows.remove(i);
            }
            ui.horizontal(|ui| {
                if i18n::add_button(ui, form.rows.len() < MAX_WORKING_TIMES, "Add Times", None).clicked() {
                    form.rows.push((String::new(), String::new()));
                }
                if i18n::button(ui, "Apply").clicked() {
                    match typed_times(&form.rows) {
                        Ok(times) => {
                            let weekday = WEEKDAYS.get(form.day).copied().unwrap_or("Mon");
                            commands.push(("calendar.setWorkingTimes", on(json!({"weekday": weekday, "times": times}))));
                        }
                        Err(why) => invalid = Some(why),
                    }
                }
                let mine = own.as_ref().is_some_and(|c| c.week.get(form.day).is_some_and(Option::is_some));
                if mine && i18n::button(ui, "Use Project Times").on_hover_text(tl!("This weekday follows the project calendar again")).clicked() {
                    let weekday = WEEKDAYS.get(form.day).copied().unwrap_or("Mon");
                    commands.push(("calendar.setWorkingTimes", on(json!({"weekday": weekday, "fromProject": true}))));
                }
            });
            ui.add_space(10.0);

            i18n::rich_label(ui, "Exceptions", |r| r.strong());
            // A resource lists its own; the project calendar's apply to it too. Only the rows in
            // view are drawn.
            if own.is_some() {
                i18n::wrapped_label(ui, tl_logical!("The project calendar's exceptions apply too, except on a day with one of its own."), |r| {
                    r.color(t.text_dim)
                });
            }
            let count = own.map_or(base.exceptions.len(), |c| c.exceptions.len());
            if count == 0 {
                i18n::rich_label(ui, "None: every day follows its weekday.", |r| r.color(t.text_dim));
            } else {
                let row_h = ui.spacing().interact_size.y;
                egui::ScrollArea::vertical().max_height(180.0).show_rows(ui, row_h, count, |ui, range| {
                    // Each row: its date and its working times.
                    let rows: Vec<(Date, Vec<WorkingTime>)> = match own {
                        Some(c) => c.exceptions.iter().skip(range.start).take(range.len()).map(|(d, set)| (*d, set.clone())).collect(),
                        None => base.exceptions.keys().skip(range.start).take(range.len()).map(|d| (*d, base.times_on(*d).to_vec())).collect(),
                    };
                    egui::Grid::new("exceptions").striped(true).num_columns(5).spacing([16.0, 4.0]).show(ui, |ui| {
                        for (date, set) in &rows {
                            ui.label(date.to_string());
                            let weekday = WEEKDAYS.get(usize::from(date.weekday())).copied().unwrap_or("");
                            i18n::rich_label(ui, weekday, |r| r.color(t.text_dim));
                            i18n::label(ui, if set.is_empty() { "Non-working" } else { "Working" });
                            ui.label(RichText::new(times_text(set)).color(t.text_dim));
                            if i18n::small_button(ui, "Remove").clicked() {
                                commands.push(("calendar.removeException", on(json!({"date": date.to_string()}))));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let label = i18n::label(ui, "Date");
                let r = ui.add(egui::TextEdit::singleline(&mut form.date).hint_text(tl!("YYYY-MM-DD")).desired_width(96.0)).labelled_by(label.id);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                i18n::radio_value(ui, &mut form.working, false, "Non-working");
                i18n::radio_value(ui, &mut form.working, true, "Working");
                let typed = !form.date.trim().is_empty();
                if (i18n::add_button(ui, typed, "Add Exception", None).clicked() || enter) && typed {
                    let mut params = json!({"date": form.date.trim(), "working": form.working});
                    let row = [(form.from.clone(), form.to.clone())];
                    match typed_times(if form.working { &row[..] } else { &[] }) {
                        Ok(times) if !times.is_empty() => params["times"] = json!(times),
                        Ok(_) => {}
                        Err(why) => invalid = Some(why),
                    }
                    if invalid.is_none() {
                        commands.push(("calendar.addException", on(params)));
                        add = true;
                    }
                }
            });
            if form.working {
                ui.horizontal(|ui| {
                    i18n::label(ui, "Exception hours");
                    i18n::label(ui, "From");
                    ui.add(egui::TextEdit::singleline(&mut form.from).hint_text("9:00").desired_width(56.0));
                    i18n::label(ui, "To");
                    ui.add(egui::TextEdit::singleline(&mut form.to).hint_text("13:00").desired_width(56.0));
                    i18n::rich_label(ui, "Blank: the default hours", |r| r.color(t.text_dim));
                });
            }

            if !error.is_empty() {
                ui.add_space(6.0);
                ui.label(error.as_str());
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if i18n::button(ui, "Close").clicked() {
                    close = true;
                }
            });
        });
        let mut ran = true;
        let changed = !commands.is_empty();
        for (id, params) in commands {
            ran &= self.run(id, params);
        }
        if let Some(why) = invalid {
            self.status = why.to_owned();
        } else if changed && ran {
            // Show the calendar as it now is.
            form.loaded = None;
            if add {
                form.date.clear();
                form.from.clear();
                form.to.clear();
            }
        }
        if !(close || modal.should_close()) {
            self.working_time = Some(form);
        }
    }

    fn sheet(&mut self, ui: &mut egui::Ui) {
        let scale = timescale::Scale::for_project(self.session.project.start, self.day_w);
        let finish = self.session.schedule.as_ref().map_or(self.session.project.start, |s| s.finish);
        // The chart reaches past the last deadline it can draw, too.
        // And past the status date and every Baseline finish.
        let p = &self.session.project;
        let baselines = p.tasks.iter().flat_map(|t| t.baselines.iter().map(|b| b.finish.date));
        let reach = p.tasks.iter().filter_map(|t| t.deadline).chain(p.status_date).chain(baselines);
        let finish = reach.filter(|d| timescale::in_range(scale, *d)).fold(finish, Date::max);
        // At least as wide as the view, so the shading reaches its right edge.
        let chart_w = timescale::chart_width(scale, finish, ui.clip_rect().width());
        let calendar = self.session.project.calendar.clone();
        let status = self.session.project.status_date;
        let chart = Chart {
            scale,
            w: chart_w,
            calendar: &calendar,
            status_x: status.and_then(|d| timescale::end_of_day_x(scale, d, chart_w)),
            tracking: self.view == View::TrackingGantt,
        };
        let baselines: Vec<Option<(Moment, Moment)>> =
            self.session.project.tasks.iter().map(|t| t.baselines.iter().find(|b| b.slot == 0).map(|b| (b.start, b.finish))).collect();
        let order = self.order();
        let mut edits: Vec<(TaskId, Field, String)> = Vec::new();
        let t = Tokens::get(ui.ctx());
        // Grid row 0 is the header.
        let picked: Vec<bool> = order.iter().map(|id| self.sel.is_selected(*id)).collect();
        let row_colour = move |row: usize, _: &egui::Style| match row.checked_sub(1).and_then(|r| picked.get(r)) {
            Some(true) => Some(t.row_selected),
            _ if row % 2 == 1 => Some(t.stripe),
            _ => None,
        };
        egui::Grid::new("sheet").with_row_color(row_colour).min_row_height(ROW_H).min_col_width(0.0).show(ui, |ui| {
            // The unnamed column after ID holds indicators, as Project's Indicators column.
            // ID and the indicators are narrow, fixed-width columns.
            i18n::sized_label(ui, [ID_W, ROW_H], "ID", |r| r.strong());
            ui.add_sized([IND_W, ROW_H], egui::Label::new(""));
            let fields = self.fields();
            for &field in &fields {
                let (h, width) = field.column();
                if field.amount() {
                    // Over the amounts, on the right as they are.
                    let text = tl!(h);
                    let (rect, r) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tl_logical!(h)));
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let colour = ui.visuals().strong_text_color();
                    ui.painter().with_clip_rect(rect).text(rect.right_center() - Vec2::new(4.0, 0.0), egui::Align2::RIGHT_CENTER, text, font, colour);
                } else {
                    i18n::rich_label(ui, h, |r| r.strong());
                }
            }
            let (header, _) = ui.allocate_exact_size(Vec2::new(chart_w, timescale::TIER_H * 2.0), Sense::hover());
            timescale::header(ui, header, scale);
            ui.end_row();
            let outline = Outline::of(&self.session.project);
            // Every row's cells, read in one pass over the project: what a CSV export writes too.
            let cells: Vec<Vec<(String, bool)>> = {
                let (p, s) = (&self.session.project, self.session.schedule.as_ref().ok());
                let sheet = SheetText::new(p, s);
                (0..order.len()).map(|i| fields.iter().map(|&f| shown_cell(&sheet, p, s, i, f)).collect()).collect()
            };
            let overallocated = self.session.usage().map(|u| u.overallocated_tasks()).unwrap_or_default();
            // The ID column is the row number; commands get Unique IDs.
            for (i, id) in order.iter().copied().enumerate() {
                let dates = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id).copied());
                let summary = outline.is_summary(i);
                let deadline = self.session.project.task(id).ok().and_then(|t| t.deadline);
                let row_id = i.saturating_add(1).to_string();
                // Laid out as the other cells are, so the row number sits on their baseline.
                let r = ui
                    .horizontal(|ui| {
                        let (rect, r) = ui.allocate_exact_size(Vec2::new(ID_W, ROW_H), Sense::click());
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &row_id, egui::TextStyle::Body.resolve(ui.style()), t.text);
                        r
                    })
                    .inner;
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &row_id));
                self.take_click(ui, &r, id, None);
                indicator(ui, dates, overallocated.contains(&id));
                let indent = (outline.level(i).saturating_sub(1).min(20) as f32) * INDENT_W;
                for (k, &field) in fields.iter().enumerate() {
                    let width = field.column().1;
                    let lead = if field == Field::Name { indent } else { 0.0 };
                    let (shown, editable) = cells.get(i).and_then(|r| r.get(k)).cloned().unwrap_or_default();
                    let inner = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.add_space(lead);
                        self.cell(ui, id, field, &shown, width - lead, editable)
                    });
                    if let Some(text) = inner.inner {
                        edits.push((id, field, text));
                    }
                }
                let shape = match dates {
                    _ if summary => Bar::Summary,
                    Some(d) if d.milestone => Bar::Milestone,
                    _ => Bar::Task,
                };
                let names = self.session.project.resource_names(id);
                gantt_bar(ui, &chart, &RowBar { dates, shape, deadline, names: &names, baseline: baselines.get(i).copied().flatten() });
                ui.end_row();
            }
        });
        for (id, field, text) in edits {
            self.commit(id, field, text);
        }
        if std::mem::take(&mut self.down_after_edit) {
            self.sel.step(&self.order(), 1, false);
        }
        if let Some((id, field, mods, double)) = self.clicked.take() {
            // A click elsewhere ends an edit: commit it first.
            if let Some((eid, efield, text)) = self.editing.take_if(|(e, f, _)| (*e, Some(*f)) != (id, field)) {
                self.commit(eid, efield, text);
            }
            self.sel.click(id, &self.order(), mods.shift, mods.command);
            if let Some(f) = field {
                self.field = f;
                if double {
                    self.begin_edit(None);
                }
            }
        }
    }

    /// Notes a click on a cell, for the sheet to act on once it's drawn. Cells never keep egui's
    /// keyboard focus, so the arrows, Enter and Space stay the sheet's.
    fn take_click(&mut self, ui: &egui::Ui, r: &egui::Response, id: TaskId, field: Option<Field>) {
        if r.has_focus() {
            r.surrender_focus();
        }
        if r.clicked() || r.double_clicked() {
            self.clicked = Some((id, field, ui.input(|i| i.modifiers), r.double_clicked()));
        }
    }

    /// A cell: its text, outlined when it has the focus; an editor while it's being edited, which
    /// returns the new text once when editing ends (Escape cancels).
    fn cell(&mut self, ui: &mut egui::Ui, id: TaskId, field: Field, value: &str, width: f32, editable: bool) -> Option<String> {
        if let Some((_, _, text)) = self.editing.as_mut().filter(|(i, f, _)| *i == id && *f == field) {
            // `min_size`: a grid cell offers only last frame's column width, which `desired_width` would shrink to.
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(width).min_size(Vec2::new(width, 0.0)));
            let text = text.clone();
            if std::mem::take(&mut self.focus_editor) {
                r.request_focus();
                return None;
            }
            let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if enter || escape || r.lost_focus() || !r.has_focus() {
                self.editing = None;
                r.surrender_focus();
                self.down_after_edit = enter;
                return (!escape).then_some(text);
            }
            return None;
        }
        let (rect, r) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, value));
        let t = Tokens::get(ui.ctx());
        let colour = if editable { t.text } else { t.text_dim };
        let font = egui::TextStyle::Body.resolve(ui.style());
        // Amounts sit on the right, so their digits line up.
        let painter = ui.painter().with_clip_rect(rect);
        if field.amount() {
            painter.text(rect.right_center() - Vec2::new(4.0, 0.0), egui::Align2::RIGHT_CENTER, value, font, colour);
        } else {
            painter.text(rect.left_center() + Vec2::new(4.0, 0.0), egui::Align2::LEFT_CENTER, value, font, colour);
        }
        if self.sel.cursor == Some(id) && self.field == field {
            ui.painter().rect_stroke(rect.shrink(1.0), 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        let r = match field {
            Field::Work => r.on_hover_text(assign::work_lines(&self.session.project, id)),
            Field::Cost => r.on_hover_text(assign::cost_lines(&self.session.project, id)),
            Field::Type | Field::EffortDriven if !editable => {
                r.on_hover_text(tl!("A summary task is scheduled as Fixed Duration and is never effort-driven"))
            }
            Field::LevelingDelay if !editable => r.on_hover_text(tl!("Levelling delays a summary task's subtasks, never the summary")),
            _ if !editable => {
                r.on_hover_text(tracking::read_only_reason(field).unwrap_or(tl!("A summary task's duration is rolled up from its subtasks")))
            }
            _ => r,
        };
        self.take_click(ui, &r, id, Some(field));
        None
    }
}

/// The indicator cell, drawn in code, left to right: a warning triangle when a constraint
/// overrides one of the task's links, else a round "!" badge when the task finishes after its
/// deadline; then a red person when one of its resources is overallocated while working on it.
/// The tooltip names every indicator that applies.
fn indicator(ui: &mut egui::Ui, dates: Option<projectcraft_engine::model::TaskDates>, overallocated: bool) {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(IND_W, ROW_H), Sense::hover());
    let conflict = dates.is_some_and(|d| d.constraint_conflict);
    let missed = dates.is_some_and(|d| d.deadline_missed);
    if !(conflict || missed || overallocated) {
        return;
    }
    let t = Tokens::get(ui.ctx());
    let r = ROW_H * 0.34;
    let slot = IND_W / 2.0;
    let mut c = egui::pos2(rect.left() + slot / 2.0, rect.center().y);
    let p = ui.painter();
    let mut tips = Vec::new();
    if conflict {
        p.add(egui::Shape::convex_polygon(
            vec![c + Vec2::new(0.0, -r), c + Vec2::new(r, r * 0.8), c + Vec2::new(-r, r * 0.8)],
            t.warning,
            Stroke::NONE,
        ));
        p.text(c + Vec2::new(0.0, r * 0.2), egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(ROW_H * 0.42), t.surface);
        tips.push(tl!("Constraint conflict: a link can't be honoured, so this task keeps its constraint date and has negative slack."));
        c.x += slot;
    } else if missed {
        p.circle_filled(c, r * 0.85, t.deadline_missed);
        p.text(c, egui::Align2::CENTER_CENTER, "!", egui::FontId::proportional(ROW_H * 0.42), t.surface);
        c.x += slot;
    }
    if missed {
        tips.push(tl!("Missed deadline: this task finishes after its deadline, so it has negative slack."));
    }
    if overallocated {
        person(p, c, r, &t);
        tips.push(tl!("Overallocated: a resource on this task has more work than its Max Units allow on a day it works on it."));
    }
    response.on_hover_text(tips.join("\n"));
}

/// A person, drawn in code in the overallocated colour: a round head over rounded shoulders, `r`
/// tall either side of `c`.
fn person(p: &egui::Painter, c: egui::Pos2, r: f32, t: &Tokens) {
    let colour = t.overallocated;
    p.circle_filled(c + Vec2::new(0.0, -r * 0.45), r * 0.4, colour);
    // The shoulders: the top half of a flattened circle.
    let (centre, radius) = (c + Vec2::new(0.0, r), r * 0.8);
    let points: Vec<egui::Pos2> = (0..=12)
        .map(|k| {
            let a = std::f32::consts::PI * (1.0 + k as f32 / 12.0);
            centre + Vec2::new(a.cos() * radius, a.sin() * radius * 0.9)
        })
        .collect();
    p.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bar {
    Task,
    /// A diamond at its start: a task with no duration, or one marked a milestone.
    Milestone,
    /// A thin bar over its subtasks' span with a point down at each end.
    Summary,
}

/// What every row's chart cell shares: the timescale, the chart's width, the calendar, the status
/// date's line (its x, if on the chart) and which Gantt it is.
struct Chart<'a> {
    scale: timescale::Scale,
    w: f32,
    calendar: &'a projectcraft_engine::model::Calendar,
    status_x: Option<f32>,
    /// The Tracking Gantt: each bar over its Baseline, progress filled, % complete beside it.
    tracking: bool,
}

/// One row's bar: its dates, shape, deadline, resource names and Baseline (start, finish).
struct RowBar<'a> {
    dates: Option<projectcraft_engine::model::TaskDates>,
    shape: Bar,
    deadline: Option<Date>,
    names: &'a str,
    baseline: Option<(Moment, Moment)>,
}

/// A diamond centred on `c`, `r` from centre to each point.
fn diamond(p: &egui::Painter, c: egui::Pos2, r: f32, colour: theme::Colour, stroke: Stroke) {
    let points = vec![c + Vec2::new(0.0, -r), c + Vec2::new(r, 0.0), c + Vec2::new(0.0, r), c + Vec2::new(-r, 0.0)];
    p.add(egui::Shape::convex_polygon(points, colour, stroke));
}

/// A summary bar from `left` to `right` with its top at `top`: `h` thick, a point down at each end.
fn summary_bar(p: &egui::Painter, left: f32, right: f32, top: f32, h: f32, colour: theme::Colour) {
    let bottom = top + h;
    p.rect_filled(egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom)), 0.0, colour);
    let point = h + 1.0;
    for (outer, inner) in [(left, left + point), (right, right - point)] {
        let tip = egui::pos2(outer, bottom + point);
        p.add(egui::Shape::convex_polygon(vec![egui::pos2(outer, bottom), egui::pos2(inner, bottom), tip], colour, Stroke::NONE));
    }
}

/// One row's chart cell: the non-working days shaded, then the task's bar, and to the right of it
/// its resource names (as Microsoft Project's default bar style) or, on the Tracking Gantt, its %
/// complete; its deadline marker; the status-date line behind all of it.
///
/// The Gantt Chart draws a thin progress fill through a task bar. The Tracking Gantt draws the
/// bar in the top half of the row, done part filled and the rest outlined, over its Baseline
/// (bar, summary bar or diamond) in the bottom half; a task without a Baseline shows only its bar.
fn gantt_bar(ui: &mut egui::Ui, chart: &Chart, row: &RowBar) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(chart.w, ROW_H), Sense::hover());
    // Through the gaps between rows too, so the shading and the status line run top to bottom unbroken.
    let full = rect.expand2(Vec2::new(0.0, ui.spacing().item_spacing.y / 2.0));
    timescale::shade(ui, full, chart.scale, chart.calendar);
    let t = Tokens::get(ui.ctx());
    let p = ui.painter();
    // Behind the bars and their text, so both stay readable where it crosses them.
    if let Some(x) = chart.status_x {
        p.vline(rect.left() + x, full.y_range(), Stroke::new(1.5, t.status_date));
    }
    let Some(d) = row.dates else { return };
    // Calendar days, so weekends show as gaps; within a day, at the moment's share of its working
    // time (see `timescale::moment_x`). Kept within the chart, whatever a file's dates.
    let x = |m: Moment| rect.left() + timescale::moment_x(chart.scale, chart.calendar, m).clamp(0.0, chart.w);
    let (x0, x1) = (x(d.start_at), x(d.finish_at));
    // At least 2 points wide, so a task of minutes still shows at the coarsest zoom.
    let x1 = if row.shape == Bar::Milestone { x0 } else { x1.max(x0 + 2.0) };
    // Progress fills to the complete-through moment, so a done part crossing a weekend ends
    // where the work really got to.
    let done = d.complete_through.map_or(x0, |m| x(m).clamp(x0, x1));
    let colour = if d.critical { t.bar_critical } else { t.bar };
    let base = row.baseline.map(|(s, f)| (x(s), x(f).max(x(s) + 2.0)));
    let top = rect.top();
    match (row.shape, chart.tracking) {
        (Bar::Summary, false) => summary_bar(p, x0, x1.max(x0 + 1.0), top + 7.0, 5.0, t.bar_summary),
        (Bar::Milestone, false) => diamond(p, egui::pos2(x0, rect.center().y), ROW_H * 0.3, colour, Stroke::NONE),
        (Bar::Task, false) => {
            let bar = egui::Rect::from_x_y_ranges(x0..=x1, top + 5.0..=rect.bottom() - 5.0);
            p.rect_filled(bar, 2.0, colour);
            if done > x0 {
                p.rect_filled(egui::Rect::from_x_y_ranges(x0..=done, bar.center().y - 1.5..=bar.center().y + 1.5), 0.0, t.bar_progress);
            }
        }
        (Bar::Summary, true) => {
            if let Some((b0, b1)) = base {
                p.rect_filled(egui::Rect::from_x_y_ranges(b0..=b1, top + 14.0..=top + 18.0), 0.0, t.bar_baseline);
            }
            summary_bar(p, x0, x1.max(x0 + 1.0), top + 3.0, 5.0, t.bar_summary);
        }
        (Bar::Milestone, true) => {
            if let Some((b0, _)) = base {
                diamond(p, egui::pos2(b0, top + 15.0), 5.0, t.bar_baseline, Stroke::new(1.0, t.surface));
            }
            diamond(p, egui::pos2(x0, top + 8.0), 6.0, colour, Stroke::new(1.0, t.surface));
        }
        (Bar::Task, true) => {
            if let Some((b0, b1)) = base {
                p.rect_filled(egui::Rect::from_x_y_ranges(b0..=b1, top + 12.0..=top + 18.0), 1.0, t.bar_baseline);
            }
            let bar = egui::Rect::from_x_y_ranges(x0..=x1, top + 3.0..=top + 11.0);
            p.rect_filled(bar, 1.0, colour.linear_multiply(0.35));
            if done > x0 {
                p.rect_filled(egui::Rect::from_x_y_ranges(x0..=done, bar.y_range()), 1.0, colour);
            }
            p.rect_stroke(bar, 1.0, Stroke::new(1.0, colour), egui::StrokeKind::Inside);
        }
    }
    let label = if chart.tracking { format!("{}%", d.percent_complete) } else { row.names.to_owned() };
    if !label.is_empty() {
        let right = base.filter(|_| chart.tracking).map_or(x1, |(_, b1)| x1.max(b1));
        let gap = if row.shape == Bar::Milestone { ROW_H * 0.3 + 4.0 } else { 6.0 };
        let font = egui::TextStyle::Small.resolve(ui.style());
        p.with_clip_rect(rect).text(egui::pos2(right + gap, rect.center().y), egui::Align2::LEFT_CENTER, label, font, t.text);
    }
    if let Some(dx) = row.deadline.and_then(|dl| timescale::end_of_day_x(chart.scale, dl, chart.w)) {
        // The deadline marker sits at the end of its day, as a finish does; a date off the chart
        // (a hostile one in year 9999) isn't drawn.
        deadline_marker(p, egui::pos2(rect.left() + dx, rect.top()), &t, d.deadline_missed);
    }
}

/// The deadline marker, drawn in code: a short stem with a downward-pointing head whose tip
/// rests on the top edge of the bar, at the deadline's x. Missed, it takes the missed colour.
fn deadline_marker(p: &egui::Painter, top: egui::Pos2, t: &Tokens, missed: bool) {
    let colour = if missed { t.deadline_missed } else { t.deadline };
    // Stem from the row top, head from 4 to 14 pt down: over the bar's top edge, outlined in
    // the surface colour so it reads on a bar of any colour.
    let (x, half) = (top.x, 6.0);
    p.line_segment([egui::pos2(x, top.y), egui::pos2(x, top.y + 5.0)], Stroke::new(2.5, colour));
    p.add(egui::Shape::convex_polygon(
        vec![egui::pos2(x - half, top.y + 4.0), egui::pos2(x + half, top.y + 4.0), egui::pos2(x, top.y + 14.0)],
        colour,
        Stroke::new(1.0, t.surface),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Colours live in `theme.rs` only: every other source file takes them from `Tokens`.
    #[test]
    fn no_colours_outside_the_token_set() {
        for (file, src) in [
            ("lib.rs", include_str!("lib.rs")),
            ("i18n.rs", include_str!("i18n.rs")),
            ("files.rs", include_str!("files.rs")),
            ("recovery.rs", include_str!("recovery.rs")),
            ("timescale.rs", include_str!("timescale.rs")),
            ("selection.rs", include_str!("selection.rs")),
            ("resource_sheet.rs", include_str!("resource_sheet.rs")),
            ("resource_usage.rs", include_str!("resource_usage.rs")),
            ("options.rs", include_str!("options.rs")),
            ("assign.rs", include_str!("assign.rs")),
            ("tracking.rs", include_str!("tracking.rs")),
        ] {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            for needle in ["Color32", "from_rgb", "from_gray", "from_black_alpha", "from_white_alpha"] {
                assert!(!code.contains(needle), "{file} names a colour ({needle}); add a token in theme.rs");
            }
        }
    }

    /// The Change Working Time dialog changes the calendar only through commands: ticking a
    /// weekday, adding and removing an exception are each one undo step; unticking the last
    /// working weekday is refused, says why, and leaves the dialog open.
    #[test]
    fn change_working_time_edits_the_calendar_through_commands() {
        use egui_kittest::kittest::Queryable;
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h.get_by_label("Sat").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.calendar.working, [true, true, true, true, true, true, false]);

        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-04");
        h.run_steps(2);
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        let d = Date::from_ymd(2026, 11, 4).unwrap();
        assert_eq!(h.state().session.project.calendar.exceptions.get(&d), Some(&false));
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(h.state().session.project.calendar.exceptions.is_empty());

        h.state_mut().session.run("calendar.setWorking", &json!({"weekdays": ["Mon"]})).unwrap();
        h.run_steps(2);
        let before = h.state().session.project.clone();
        h.get_by_label("Mon").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project, before);
        assert!(h.state().status.contains("at least one working weekday"), "{}", h.state().status);
        assert!(h.state().working_time.is_some());
        h.get_by_label("Close").click();
        h.run_steps(2);
        assert!(h.state().working_time.is_none());
    }

    /// The calendar picker: a work resource's own calendar is edited through the same commands,
    /// naming the resource; the project calendar is left as it was, and the resource's tasks move.
    #[test]
    fn change_working_time_picks_a_resource_calendar() {
        use egui_kittest::kittest::Queryable;
        use projectcraft_engine::model::ResourceId;
        let priya = ResourceId(1);
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        let project_calendar = h.state().session.project.calendar.clone();
        h.get_by_label("For calendar").click();
        h.run_steps(3);
        assert!(h.query_by_label("Packing boxes").is_none() && h.query_by_label("Travel").is_none(), "only work resources have calendars");
        // The sheet behind shows her name too; the list is drawn last, on top.
        h.query_all_by_label("Priya Shah").last().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().working_time.as_ref().unwrap().resource, Some(priya));
        assert!(h.query_by_label("Based on the project calendar: only what differs is its own.").is_some());
        // Fridays off for Priya alone.
        h.get_by_label("Fri").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_calendar(priya).unwrap().working, [true, true, true, true, false, false, false]);
        assert_eq!(h.state().session.project.calendar, project_calendar);
        // Saturdays too, though the project doesn't work them: worked, with no note saying otherwise.
        h.get_by_label("Sat").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_calendar(priya).unwrap().working, [true, true, true, true, false, true, false]);
        assert!(h.query_by_label("Not worked: the project calendar doesn't work then").is_none());
        h.get_by_label("Sat").click();
        h.run_steps(3);
        // Leave on Tuesday 3 November: Agree the brief (Priya, 2 days from Monday) finishes Wednesday.
        let finish = |h: &Harness<'static, App>| h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].finish;
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 3).unwrap());
        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-03");
        h.run_steps(2);
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 4).unwrap());
        assert!(h.state().session.project.calendar.exceptions.is_empty(), "the project calendar has none");
        // Friday back to the project's times, and the leave removed.
        h.state_mut().working_time.as_mut().unwrap().day = 4;
        h.run_steps(3);
        h.get_by_label("Use Project Times").click();
        h.run_steps(3);
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(h.state().session.project.resource(priya).unwrap().calendar.is_empty());
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 3).unwrap());
        // Undo, step by step, back to where it started; back on the project calendar, no Use
        // Project Times.
        while h.state().session.can_undo() {
            h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        }
        h.state_mut().working_time.as_mut().unwrap().resource = None;
        h.run_steps(3);
        assert!(h.query_by_label("Use Project Times").is_none());
    }

    /// A file whose resource has no working weekday left (the commands refuse that) opens with
    /// that resource on the project calendar, and the status line says so, by name.
    #[test]
    fn a_resource_on_the_project_calendar_is_named_on_open() {
        let mut s = projectcraft_engine::sample();
        for day in ["Tue", "Wed", "Thu", "Fri"] {
            s.run("calendar.setWorkingTimes", &json!({"weekday": day, "times": [], "resource": 1})).unwrap();
        }
        assert!(calendar_notice(&s.project).is_none());
        let mut v: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
        v["calendar"]["times"] = json!([[], [{"from": 480, "to": 1020}], [{"from": 480, "to": 1020}], [], [], [], []]);
        let opened = Session::load_json(&v.to_string()).unwrap();
        assert!(opened.schedule.is_ok());
        let app = App::new(opened, None);
        assert_eq!(app.status, "Priya Shah: no working weekday on their own calendar, so scheduled on the project calendar");
    }

    /// Working times are edited as from/to rows: Apply sets the weekday's times in one command;
    /// times that aren't H:MM, run backwards or overlap are refused with a message and change
    /// nothing. A working exception takes its own hours.
    #[test]
    fn change_working_time_edits_working_times_and_exception_hours() {
        use egui_kittest::kittest::Queryable;
        use projectcraft_engine::model::parse_working_time;
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        // Monday shows the default rows.
        let form = h.state().working_time.as_ref().unwrap();
        assert_eq!(form.rows, vec![("8:00".into(), "12:00".into()), ("13:00".into(), "17:00".into())]);
        // A short Monday: delete the afternoon, apply.
        h.get_all_by_label("Delete").nth(1).unwrap().click();
        h.run_steps(2);
        h.get_by_label("Apply").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.calendar.weekday_times(0), &[parse_working_time("8:00-12:00").unwrap()]);
        assert!(h.state().session.can_undo());
        // Typed nonsense and overlaps are refused with a message; the calendar is unchanged.
        for rows in [
            vec![("8".into(), "noon".into())],
            vec![("13:00".into(), "9:00".into())],
            vec![("8:00".into(), "13:00".into()), ("12:00".into(), "17:00".into())],
        ] {
            let before = h.state().session.project.clone();
            h.state_mut().working_time.as_mut().unwrap().rows = rows;
            h.get_by_label("Apply").click();
            h.run_steps(3);
            assert_eq!(h.state().session.project, before);
            assert!(!h.state().status.is_empty());
        }
        // A worked Saturday, 9:00–13:00.
        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-07");
        h.get_by_label("Working").click();
        h.run_steps(2);
        let form = h.state_mut().working_time.as_mut().unwrap();
        (form.from, form.to) = ("9:00".into(), "13:00".into());
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        let sat = Date::from_ymd(2026, 11, 7).unwrap();
        assert_eq!(h.state().session.project.calendar.times_on(sat), &[parse_working_time("9:00-13:00").unwrap()], "{}", h.state().status);
        h.get_by_label("9:00–13:00");
    }

    /// Zoom is view state: Ctrl+= and Ctrl+- and the View menu change the timescale, never the
    /// project or its undo history.
    #[test]
    /// Resource Usage lists each resource with its assignments; an overallocated one's days over
    /// Max Units are red. Its timescale zooms on its own, leaving the Gantt Chart's alone, and
    /// at Weeks a week's cell adds up its days. Showing it changes nothing.
    fn resource_usage_shows_work_on_its_own_timescale() {
        use egui_kittest::kittest::Queryable;
        let app = App::new(projectcraft_engine::sample(), None);
        let before = app.session.project.clone();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(2);
        for label in ["View", "Resource Usage"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
        assert_eq!(h.state().view, View::ResourceUsage);
        assert!(h.query_by_label("Network cabling").is_some(), "Tom Okafor's assignment is listed");
        assert!(h.state().session.usage().unwrap().is_overallocated(ResourceId(1)));
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.run_steps(2);
        assert_eq!(h.state().usage_day_w, timescale::zoom_out(resource_usage::day_w(timescale::Preset::Days)));
        assert_eq!(h.state().day_w, timescale::Preset::Days.day_w(), "the Gantt Chart's zoom is its own");
        h.get_by_label("View").click();
        h.run_steps(2);
        h.get_by_label("Weeks").click();
        h.run_steps(3);
        assert_eq!(timescale::Preset::of(h.state().usage_day_w), timescale::Preset::Weeks);
        assert_eq!(h.state().session.project, before);
    }

    #[test]
    fn zoom_and_timescale_presets_are_view_state() {
        use egui_kittest::kittest::Queryable;
        let app = App::new(projectcraft_engine::sample(), None);
        let before = app.session.project.clone();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(2);
        assert_eq!(h.state().day_w, timescale::Preset::Days.day_w());
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Equals);
        h.run_steps(2);
        assert_eq!(h.state().day_w, timescale::zoom_in(timescale::Preset::Days.day_w()));
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.run_steps(2);
        assert_eq!(h.state().day_w, timescale::zoom_out(timescale::Preset::Days.day_w()));
        h.get_by_label("View").click();
        h.run_steps(2);
        h.get_by_label("Months").click();
        h.run_steps(2);
        assert_eq!(timescale::Preset::of(h.state().day_w), timescale::Preset::Months);
        assert_eq!(h.state().session.project, before);
        assert!(!h.state().session.can_undo());
    }

    /// Worked example 15 (sheet side): a typed Start sets SNET, a typed Finish FNET. The
    /// scheduling side is `crates/engine/tests/constraints.rs`.
    #[test]
    fn typing_a_start_or_finish_issues_snet_or_fnet() {
        let mut s = projectcraft_engine::sample();
        let (cmd, params) = typed_date(Field::Start, TaskId(5), " 2026-12-07 ").unwrap();
        assert_eq!(params, json!({"id": 5, "type": "SNET", "date": "2026-12-07"}));
        s.run(cmd, &params).unwrap();
        assert_eq!(s.schedule.as_ref().unwrap().tasks[&TaskId(5)].start.to_string(), "2026-12-07");
        let (_, params) = typed_date(Field::Finish, TaskId(5), "2026-12-18").unwrap();
        assert_eq!(params["type"], "FNET");
        assert!(typed_date(Field::Name, TaskId(5), "x").is_none());
        assert!(s.run(cmd, &typed_date(Field::Start, TaskId(5), "next week").unwrap().1).is_err());
    }

    /// A typed Deadline sets it; clearing the cell clears it. Nothing moves either way.
    #[test]
    fn typing_a_deadline_sets_or_clears_it() {
        let mut s = projectcraft_engine::sample();
        let before = s.schedule.as_ref().unwrap().tasks[&TaskId(4)];
        let (cmd, params) = typed_date(Field::Deadline, TaskId(4), " 2026-11-13 ").unwrap();
        assert_eq!((cmd, &params), ("task.setDeadline", &json!({"id": 4, "date": "2026-11-13"})));
        s.run(cmd, &params).unwrap();
        let after = s.schedule.as_ref().unwrap().tasks[&TaskId(4)];
        assert!(after.deadline_missed);
        assert_eq!((after.start, after.finish), (before.start, before.finish));
        let (cmd, params) = typed_date(Field::Deadline, TaskId(4), "  ").unwrap();
        assert_eq!(params, json!({"id": 4}));
        s.run(cmd, &params).unwrap();
        assert_eq!(s.project.task(TaskId(4)).unwrap().deadline, None);
    }

    /// Alt+Shift+→ / ← indent or outdent the selected rows; with none selected the keys do nothing.
    #[test]
    fn alt_shift_arrows_indent_and_outdent_the_selected_rows() {
        let ids = [TaskId(3), TaskId(4)];
        assert_eq!(outline_key(&ids, true, false), Some(("task.indent", json!({"ids": [3, 4]}))));
        assert_eq!(outline_key(&ids[..1], false, true), Some(("task.outdent", json!({"ids": [3]}))));
        assert_eq!(outline_key(&[], true, false), None);
        assert_eq!(outline_key(&ids, false, false), None);
        assert_eq!(outline_key(&ids, true, true), None);
    }

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn sheet(session: Session) -> Harness<'static, App> {
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(session, None));
        h.run_steps(3);
        h
    }

    fn click(h: &mut Harness<'static, App>, label: &str, mods: Modifiers) {
        h.get_by_label(label).click_modifiers(mods);
        h.run_steps(3);
    }

    fn key(h: &mut Harness<'static, App>, mods: Modifiers, k: Key) {
        h.key_press_modifiers(mods, k);
        h.run_steps(3);
    }

    fn typed(h: &mut Harness<'static, App>, text: &str) {
        h.event(egui::Event::Text(text.into()));
        h.run_steps(3);
    }

    fn order(h: &Harness<'static, App>) -> Vec<u32> {
        h.state().order().iter().map(|t| t.0).collect()
    }

    fn picked(h: &Harness<'static, App>) -> Vec<u32> {
        let app = h.state();
        app.sel.ids(&app.order()).iter().map(|t| t.0).collect()
    }

    #[test]
    fn click_shift_click_ctrl_click_and_delete_the_selection() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Survey the new floor", Modifiers::NONE);
        assert_eq!(picked(&h), [2]);
        click(&mut h, "Network cabling", Modifiers::SHIFT);
        assert_eq!(picked(&h), [2, 3, 4, 5]);
        click(&mut h, "Order furniture", Modifiers::COMMAND);
        assert_eq!(picked(&h), [2, 4, 5]);
        key(&mut h, Modifiers::NONE, Key::Delete);
        assert_eq!(order(&h), [1, 3, 6, 7, 8]);
        // The focus stays on row 2, now Order furniture.
        assert_eq!(picked(&h), [3]);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(order(&h), [1, 2, 3, 4, 5, 6, 7, 8], "one undo step brings all three back");
    }

    #[test]
    fn arrows_move_the_focus_and_shift_extends_the_selection() {
        let mut h = sheet(projectcraft_engine::sample());
        key(&mut h, Modifiers::NONE, Key::ArrowDown);
        assert_eq!(picked(&h), [1], "no focus yet: the first row");
        key(&mut h, Modifiers::NONE, Key::ArrowDown);
        key(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        key(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        assert_eq!(picked(&h), [2, 3, 4]);
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        assert_eq!(picked(&h), [3]);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        assert_eq!(h.state().field, Field::Start);
        key(&mut h, Modifiers::NONE, Key::ArrowLeft);
        assert_eq!(h.state().field, Field::Work);
        key(&mut h, Modifiers::NONE, Key::F2);
        assert!(h.state().editing.is_some(), "the work is typed into");
        key(&mut h, Modifiers::NONE, Key::Escape);
        assert!(h.state().editing.is_none());
        assert!(!h.state().session.can_undo(), "moving about changes nothing");
    }

    #[test]
    fn the_deadline_column_is_reached_by_the_arrows_and_typed_into() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Order furniture", Modifiers::NONE);
        for _ in 0..9 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::Deadline);
        typed(&mut h, "2026-11-13");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let d = h.state().session.project.task(TaskId(3)).unwrap().deadline;
        assert_eq!(d.map(|d| d.to_string()).as_deref(), Some("2026-11-13"));
        assert_eq!(picked(&h), [4]);
    }

    /// Fixed Cost is typed in the project currency; Cost is read-only and adds it to the
    /// assignments' costs; the status bar shows the project total.
    #[test]
    fn fixed_cost_is_typed_and_cost_rolls_it_up() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Furniture delivered", Modifiers::NONE);
        for _ in 0..7 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::Cost);
        assert_eq!(h.state().cell_text(TaskId(4), Field::Cost), None, "the cost is read-only");
        key(&mut h, Modifiers::NONE, Key::F2);
        assert!(h.state().editing.is_none());
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        typed(&mut h, "£1,099.50");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let p = &h.state().session.project;
        assert_eq!(p.task(TaskId(4)).unwrap().fixed_cost, 109_950);
        assert_eq!(p.cost_by_task()[&TaskId(4)], 109_950);
        assert_eq!(h.state().cell_text(TaskId(4), Field::FixedCost).as_deref(), Some("£1,099.50"));
        assert_eq!(assign::cost_lines(p, TaskId(4)), "Fixed cost: £1,099.50");
        assert_eq!(assign::cost_lines(p, TaskId(7)), "Removals crew: £1,062.00\nPriya Shah: £360.00\nTravel: £150.00\nTotal: £1,572.00");
        assert_eq!(assign::cost_lines(p, TaskId(8)), "No costs");
        assert!(h.query_all_by_label_contains("Cost £13,467.50").next().is_some(), "the project total in the status bar");
        // Back up to task 4 and type something that isn't money: nothing changes, the status says why.
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        let before = h.state().session.project.clone();
        typed(&mut h, "-5");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project, before);
        assert!(h.state().status.contains("not an amount of money"), "{}", h.state().status);
    }

    /// Type and Effort Driven are typed into like any cell (the start of a name will do), and
    /// typed Work, in hours, is shared as the task type says: Agree the brief, made Fixed Work,
    /// takes 3 days for 24 hours of Priya's time at 100%. A summary's are not its own.
    #[test]
    fn type_effort_driven_and_work_are_typed_into_the_sheet() {
        use projectcraft_engine::model::TaskType;
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        click(&mut h, "Agree the brief", Modifiers::NONE);
        for _ in 0..12 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::EffortDriven, "the last column, and no further");
        assert_eq!(h.state().cell_text(TaskId(1), Field::EffortDriven).as_deref(), Some("No"));
        typed(&mut h, "y");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().session.project.task(TaskId(1)).unwrap().effort_driven);
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        key(&mut h, Modifiers::NONE, Key::ArrowLeft);
        typed(&mut h, "fixed work");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().task_type, TaskType::FixedWork);
        assert_eq!(h.state().cell_text(TaskId(1), Field::Type).as_deref(), Some("Fixed Work"));
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        for _ in 0..8 {
            key(&mut h, Modifiers::NONE, Key::ArrowLeft);
        }
        assert_eq!(h.state().field, Field::Work);
        assert_eq!(h.state().cell_text(TaskId(1), Field::Work).as_deref(), Some("16h"));
        typed(&mut h, "24");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let p = &h.state().session.project;
        assert_eq!((p.task_work(TaskId(1)), p.task(TaskId(1)).unwrap().duration), (24 * 60, 3 * 480));
        // Text that doesn't read says why and changes nothing.
        let after = h.state().session.project.clone();
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        for (field, bad, why) in [(Field::Type, "Fixed Cost", "Type Fixed Units"), (Field::EffortDriven, "maybe", "Type Yes or No")] {
            h.state_mut().field = field;
            typed(&mut h, bad);
            key(&mut h, Modifiers::NONE, Key::Enter);
            assert!(h.state().status.contains(why), "{}", h.state().status);
            assert_eq!(h.state().session.project, after);
            key(&mut h, Modifiers::NONE, Key::ArrowUp);
        }
        // A summary's type, effort-driven setting and work can't be typed.
        for _ in 0..2 {
            h.state_mut().session.run("task.add", &json!({})).unwrap();
        }
        h.state_mut().session.run("task.indent", &json!({"ids": [10]})).unwrap();
        for field in [Field::Type, Field::EffortDriven, Field::Work] {
            assert_eq!(h.state().cell_text(TaskId(9), field), None);
        }
        while h.state().session.can_undo() {
            h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(h.state().session.project, before);
    }

    #[test]
    fn f2_or_typing_edits_the_focused_cell_enter_commits_and_moves_down_escape_cancels() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Agree the brief", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::F2);
        assert!(h.state().editing.is_some());
        typed(&mut h, " today");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[0].name, "Agree the brief today");
        assert_eq!(picked(&h), [2], "Enter moves down");
        // Typing replaces the cell's text.
        typed(&mut h, "Survey");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[1].name, "Survey");
        assert_eq!(picked(&h), [3]);
        typed(&mut h, "Nothing");
        key(&mut h, Modifiers::NONE, Key::Escape);
        assert!(h.state().editing.is_none());
        assert_eq!(h.state().session.project.tasks[2].name, "Order furniture");
        assert_eq!(picked(&h), [3]);
        // The Duration column.
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        typed(&mut h, "2w");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[2].duration, 10 * 480, "ten 8-hour days, in working minutes");
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("2w"), "shown in the unit typed");
        // Part-day durations and lags keep their unit.
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "1.5d");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[2].duration, 720);
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("1.5d"));
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "4h");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("4h"));
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "3ed");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("elapsed durations aren't supported yet"), "{}", h.state().status);
        assert_eq!(h.state().cell_text(TaskId(3), Field::Duration).as_deref(), Some("4h"));
        // Enter alone moves down too.
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(picked(&h), [5]);
    }

    #[test]
    fn insert_puts_a_task_above_the_focused_row() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Network cabling", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::Insert);
        assert_eq!(order(&h), [1, 2, 3, 4, 9, 5, 6, 7, 8]);
        assert_eq!(picked(&h), [9], "the new task takes the focus");
        assert_eq!(h.state().field, Field::Name);
        typed(&mut h, "Book the lift");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[4].name, "Book the lift");
    }

    #[test]
    fn alt_shift_arrows_indent_the_selection() {
        let mut s = Session::new(projectcraft_engine::model::Project::new("t", Date::EPOCH));
        for n in ["Phase", "A", "B"] {
            s.run("task.add", &json!({"name": n})).unwrap();
        }
        let mut h = sheet(s);
        click(&mut h, "A", Modifiers::NONE);
        click(&mut h, "B", Modifiers::SHIFT);
        key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowRight);
        let levels: Vec<u32> = h.state().session.project.tasks.iter().map(|t| t.outline_level).collect();
        assert_eq!(levels, [1, 2, 2]);
        key(&mut h, Modifiers::ALT | Modifiers::SHIFT, Key::ArrowLeft);
        let levels: Vec<u32> = h.state().session.project.tasks.iter().map(|t| t.outline_level).collect();
        assert_eq!(levels, [1, 1, 1]);
        assert_eq!(picked(&h), [2, 3], "the selection stays");
    }

    fn resource_ids(h: &Harness<'static, App>) -> Vec<u32> {
        h.state().session.project.resources.iter().map(|r| r.id.0).collect()
    }

    /// The Resource Sheet, from the View menu, edits like the task sheet: typing into the focused
    /// cell, Enter to commit and move down, Tab across, Insert and Delete; each change one undo
    /// step. Switching views changes nothing in the project.
    #[test]
    fn the_resource_sheet_edits_resources_through_commands() {
        use projectcraft_engine::model::ResourceId;
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Resource Sheet", Modifiers::NONE);
        assert_eq!(h.state().view, View::ResourceSheet);
        assert_eq!(h.state().session.project, before);
        assert!(h.query_by_label("£45.00/hr").is_some(), "rates show with the currency symbol");
        click(&mut h, "Tom Okafor", Modifiers::NONE);
        for _ in 0..5 {
            key(&mut h, Modifiers::NONE, Key::Tab);
        }
        typed(&mut h, "75%");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.resource(ResourceId(2)).unwrap().max_units, 7_500);
        assert_eq!(h.state().resources.sel.cursor, Some(ResourceId(3)), "Enter moves down");
        typed(&mut h, "lots");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("not a percentage"), "{}", h.state().status);
        key(&mut h, Modifiers::NONE, Key::Insert);
        assert_eq!(resource_ids(&h), [1, 2, 3, 6, 4, 5]);
        typed(&mut h, "Sam Reid");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.resource(ResourceId(6)).unwrap().name, "Sam Reid");
        click(&mut h, "Packing boxes", Modifiers::NONE);
        click(&mut h, "Travel", Modifiers::SHIFT);
        key(&mut h, Modifiers::NONE, Key::Delete);
        // Both are assigned: Delete in the question deletes them.
        click(&mut h, "Delete", Modifiers::NONE);
        assert_eq!(resource_ids(&h), [1, 2, 3, 6]);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(resource_ids(&h), [1, 2, 3, 6, 4, 5], "one undo step brings both back");
        assert_eq!(h.state().session.project.tasks, before.tasks, "the tasks are untouched");
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Gantt Chart", Modifiers::NONE);
        assert_eq!(h.state().view, View::GanttChart);
    }

    /// Typing in Resource Names assigns by name; an unknown name becomes a work resource, the
    /// status line says so, and one undo takes back both. The Work column shows duration × units.
    #[test]
    fn resource_names_are_typed_and_a_new_name_is_one_undo_step() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        assert_eq!(h.state().cell_text(TaskId(2), Field::Resources).as_deref(), Some("Priya Shah[50%], Tom Okafor[50%]"));
        // Survey: 3 days, Priya at 50% and Tom at 50%: 24 hours.
        assert!(h.query_by_label("24h").is_some());
        click(&mut h, "Furniture delivered", Modifiers::NONE);
        for _ in 0..6 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::Resources);
        typed(&mut h, "Sam Reid[50%], Tom Okafor");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let p = &h.state().session.project;
        assert_eq!(p.resource_names(TaskId(4)), "Sam Reid[50%], Tom Okafor[50%]");
        assert!(h.state().status.contains("Added Sam Reid to the Resource Sheet"), "{}", h.state().status);
        // 10 days × (50% + 50%) = 80 hours.
        assert!(h.query_by_label("80h").is_some());
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(h.state().session.project, before, "one undo step takes back the assignment and the new resource");
        // Text that doesn't read says why and changes nothing.
        key(&mut h, Modifiers::NONE, Key::ArrowUp);
        typed(&mut h, "Packing boxes[lots]");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("not a material quantity"), "{}", h.state().status);
        assert_eq!(h.state().session.project, before);
    }

    /// Assign Resources (Alt+F10) adds, changes the units of and removes assignments of the
    /// focused task, each one command.
    #[test]
    fn assign_resources_adds_removes_and_changes_units() {
        use projectcraft_engine::model::ResourceId;
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        click(&mut h, "Furniture delivered", Modifiers::NONE);
        key(&mut h, Modifiers::ALT, Key::F10);
        assert_eq!(h.state().assign.as_ref().map(|f| f.task), Some(TaskId(4)));
        // Nothing assigned yet: the first Assign is Priya, at the default 100%.
        h.get_all_by_label("Assign").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Priya Shah");
        // Packing boxes with typed units: the third unassigned row.
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(4), "12 boxes".into());
        h.run_steps(2);
        h.get_all_by_label("Assign").nth(2).unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Priya Shah, Packing boxes[12 boxes]");
        // Priya's units changed: typed into her row, then Enter.
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(1), "25%".into());
        h.run_steps(2);
        h.get_all_by_role(egui::accesskit::Role::TextInput).next().unwrap().focus();
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Priya Shah[25%], Packing boxes[12 boxes]");
        // Units that don't read: refused with the reason, nothing changes.
        let now = h.state().session.project.clone();
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(2), "lots".into());
        h.run_steps(2);
        h.get_all_by_label("Assign").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project, now);
        assert!(h.state().status.contains("not a percentage"), "{}", h.state().status);
        h.get_all_by_label("Remove").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_names(TaskId(4)), "Packing boxes[12 boxes]");
        h.get_by_label("Close").click();
        h.run_steps(2);
        assert!(h.state().assign.is_none());
        for _ in 0..4 {
            key(&mut h, Modifiers::COMMAND, Key::Z);
        }
        assert_eq!(h.state().session.project, before, "four commands, four undo steps");
    }

    /// Changing an assigned resource's type asks first: Cancel keeps everything, Change Type
    /// drops its assignments.
    /// View > Columns… hides and shows task sheet columns, one undo step each; the arrows skip a
    /// hidden column and a focused column that goes hidden hands the focus to Task Name.
    #[test]
    fn the_columns_dialog_hides_and_shows_columns() {
        use egui::accesskit::Role;
        use egui_kittest::kittest::NodeT;
        let mut h = sheet(projectcraft_engine::sample());
        let headings =
            |h: &Harness<'static, App>, label: &str| h.query_all_by_label(label).filter(|n| n.accesskit_node().role() != Role::CheckBox).count();
        assert_eq!(headings(&h, "Work"), 1, "every column shows at first");
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Columns…", Modifiers::NONE);
        assert!(h.state().columns_open);
        assert!(h.query_all_by_role(Role::CheckBox).count() >= 13, "ID, Task Name and every column");
        h.get_by_role_and_label(Role::CheckBox, "Work").click();
        h.run_steps(3);
        assert!(!h.state().session.project.columns.contains(Column::Work));
        assert_eq!(headings(&h, "Work"), 0, "the Work column is gone");
        h.get_by_role_and_label(Role::CheckBox, "Cost").click();
        h.run_steps(3);
        click(&mut h, "Close", Modifiers::NONE);
        assert!(!h.state().columns_open);

        // The arrows skip the hidden column.
        click(&mut h, "Order furniture", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        assert_eq!(h.state().field, Field::Start, "Duration, then Start: Work is hidden");

        // Each tick is one undo step.
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(h.state().session.project.columns.contains(Column::Cost));
        assert!(!h.state().session.project.columns.contains(Column::Work));
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(h.state().session.project.columns.is_default());
        assert_eq!(headings(&h, "Work"), 1);

        // A focused column hidden (here by a command) leaves the focus on Task Name.
        h.state_mut().field = Field::Deadline;
        h.state_mut().run("view.setColumns", json!({"columns": ["Duration", "Start"]}));
        h.run_steps(3);
        assert_eq!(h.state().field, Field::Name);
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Columns…", Modifiers::NONE);
        click(&mut h, "Show All", Modifiers::NONE);
        assert_eq!(h.state().session.project.columns, Columns::all(), "every column, the levelling ones too");
    }

    #[test]
    fn changing_an_assigned_resources_type_asks_first() {
        use projectcraft_engine::model::{ResourceId, ResourceType};
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Resource Sheet", Modifiers::NONE);
        let before = h.state().session.project.clone();
        h.state_mut().commit_resource(ResourceId(2), resource_sheet::RField::Type, "Material".into());
        h.run_steps(3);
        assert!(h.state().resources.retype.is_some());
        assert!(h.query_by_label_contains("removes those assignments").is_some());
        click(&mut h, "Cancel", Modifiers::NONE);
        assert_eq!(h.state().session.project, before);
        h.state_mut().commit_resource(ResourceId(2), resource_sheet::RField::Type, "Material".into());
        h.run_steps(3);
        click(&mut h, "Change Type", Modifiers::NONE);
        assert_eq!(h.state().session.project.resource(ResourceId(2)).unwrap().kind, ResourceType::Material);
        assert!(!h.state().session.project.is_assigned(ResourceId(2)));
        // A resource with no assignments changes type without a question.
        h.state_mut().commit_resource(ResourceId(2), resource_sheet::RField::Type, "Cost".into());
        h.run_steps(3);
        assert!(h.state().resources.retype.is_none());
        assert_eq!(h.state().session.project.resource(ResourceId(2)).unwrap().kind, ResourceType::Cost);
    }

    /// Resource ▸ Level All delays the survey (Priya Shah is over on Wednesday) and says so in the
    /// status bar; Resource ▸ Clear Leveling takes it back. Priority and Leveling Delay are
    /// hidden columns, shown from Columns…, and typed like any cell.
    #[test]
    fn level_all_and_clear_leveling_from_the_resource_menu() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        assert!(!h.state().session.project.columns.contains(Column::Priority));
        click(&mut h, "Resource", Modifiers::NONE);
        click(&mut h, "Level All", Modifiers::NONE);
        assert_eq!(h.state().status(), "Levelling delayed 1 task.");
        assert!(h.state().session.project.task(TaskId(2)).unwrap().leveling_delay > 0);
        click(&mut h, "Resource", Modifiers::NONE);
        click(&mut h, "Clear Leveling", Modifiers::NONE);
        assert_eq!(h.state().session.project, before);

        h.state_mut().run("view.setColumns", json!({"columns": ["Duration", "Priority", "Leveling Delay"]}));
        h.run_steps(3);
        assert_eq!(h.state().cell_text(TaskId(2), Field::Priority).as_deref(), Some("500"));
        h.state_mut().commit(TaskId(2), Field::Priority, "1000".into());
        assert_eq!(h.state().session.project.task(TaskId(2)).unwrap().priority, 1000);
        h.state_mut().commit(TaskId(2), Field::Priority, "high".into());
        assert_eq!(h.state().status(), "Type a priority from 0 to 1000.");
        h.state_mut().commit(TaskId(2), Field::Priority, "1001".into());
        assert!(h.state().status().contains("between"), "{}", h.state().status());
        h.state_mut().commit(TaskId(5), Field::LevelingDelay, "2".into());
        assert_eq!(h.state().session.project.task(TaskId(5)).unwrap().leveling_delay, 960);
        assert_eq!(h.state().cell_text(TaskId(5), Field::LevelingDelay).as_deref(), Some("2d"));
        h.state_mut().commit(TaskId(5), Field::LevelingDelay, "".into());
        assert_eq!(h.state().session.project.task(TaskId(5)).unwrap().leveling_delay, 0);
    }

    #[test]
    fn explicit_english_selection_marks_language_for_persistence() {
        let mut app = App::new(projectcraft_engine::sample(), None);
        assert_eq!(app.take_language_changed(), None);
        app.set_language(i18n::Lang::English);
        assert_eq!(app.take_language_changed(), Some(i18n::Lang::English));
    }

    #[test]
    fn typed_yes_no_and_task_type_accept_hebrew_and_english_inputs() {
        assert_eq!(typed_yes_no("כן"), Some(true));
        assert_eq!(typed_yes_no("לא"), Some(false));
        assert_eq!(typed_yes_no("yes"), Some(true));
        assert_eq!(typed_yes_no("no"), Some(false));
        assert_eq!(typed_yes_no("1"), Some(true));
        assert_eq!(typed_yes_no("0"), Some(false));
        assert_eq!(typed_yes_no("maybe"), None);

        assert_eq!(typed_task_type("יחידות קבועות"), Some(TaskType::FixedUnits));
        assert_eq!(typed_task_type("משך קבוע"), Some(TaskType::FixedDuration));
        assert_eq!(typed_task_type("עבודה קבועה"), Some(TaskType::FixedWork));
        assert_eq!(typed_task_type(i18n::t_for(i18n::Lang::Hebrew, "Fixed Units")), Some(TaskType::FixedUnits));
        assert_eq!(typed_task_type(i18n::t_for(i18n::Lang::Hebrew, "Fixed Duration")), Some(TaskType::FixedDuration));
        assert_eq!(typed_task_type(i18n::t_for(i18n::Lang::Hebrew, "Fixed Work")), Some(TaskType::FixedWork));
        assert_eq!(typed_task_type("Fixed Work"), Some(TaskType::FixedWork));
        assert_eq!(typed_task_type("Fixed Cost"), None);
    }

    /// A cell's text as the sheet shows it, editable or not.
    fn shown(h: &Harness<'static, App>, id: u32, field: Field) -> String {
        let (p, s) = (&h.state().session.project, h.state().session.schedule.as_ref().ok());
        let row = p.row_of(TaskId(id)).unwrap() - 1;
        shown_cell(&SheetText::new(p, s), p, s, row, field).0
    }

    /// View ▸ Table switches the sheet between Entry, Tracking and Variance; Columns… is the
    /// Entry table's. The variances are blank until a baseline is saved.
    #[test]
    fn the_table_switcher_shows_each_table_s_columns() {
        let mut h = sheet(projectcraft_engine::sample());
        assert!(h.query_by_label("Predecessors").is_some() && h.query_by_label("Actual Start").is_none());
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Tracking", Modifiers::NONE);
        assert_eq!(h.state().table(), tracking::Table::Tracking);
        for heading in
            ["Actual Start", "Actual Finish", "% Complete", "Actual Duration", "Remaining Duration", "Actual Cost", "Actual Work", "Milestone"]
        {
            assert!(h.query_by_label(heading).is_some(), "{heading}");
        }
        assert!(h.query_by_label("Predecessors").is_none());
        assert_eq!(shown(&h, 2, Field::ActualStart), "NA");
        assert_eq!(shown(&h, 2, Field::PercentComplete), "0%");
        assert_eq!(shown(&h, 8, Field::Milestone), "Yes");
        click(&mut h, "View", Modifiers::NONE);
        {
            use egui_kittest::kittest::NodeT;
            assert!(h.get_by_label("Columns…").accesskit_node().is_disabled(), "Columns… is the Entry table's");
        }
        click(&mut h, "Variance", Modifiers::NONE);
        for heading in [
            "Start",
            "Finish",
            "Baseline Start",
            "Baseline Finish",
            "Start Variance",
            "Finish Variance",
            "Duration Variance",
            "Work Variance",
            "Cost Variance",
        ] {
            assert!(h.query_by_label(heading).is_some(), "{heading}");
        }
        assert_eq!(shown(&h, 2, Field::BaselineStart), "NA");
        assert_eq!(shown(&h, 2, Field::StartVariance), "", "blank without a baseline");
        h.state_mut().run("baseline.set", json!({"slot": 0}));
        h.state_mut().run("task.setDuration", json!({"id": 2, "duration": 5}));
        h.run_steps(3);
        assert_eq!(shown(&h, 2, Field::BaselineStart), "2026-11-04");
        assert_eq!(shown(&h, 2, Field::StartVariance), "0d");
        assert_eq!(shown(&h, 2, Field::FinishVariance), "2d");
        assert_eq!(shown(&h, 2, Field::DurationVariance), "2d");
        assert_eq!(shown(&h, 2, Field::WorkVariance), "16h");
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Entry", Modifiers::NONE);
        assert!(h.query_by_label("Predecessors").is_some());
    }

    /// Typing in the Tracking table runs `task.setProgress` (one undo step); a bad % says why and
    /// changes nothing. The Milestone cell and Task Information set the mark.
    #[test]
    fn typing_progress_and_the_milestone_mark() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().set_table(tracking::Table::Tracking);
        h.run_steps(3);
        click(&mut h, "Order furniture", Modifiers::NONE);
        for _ in 0..3 {
            key(&mut h, Modifiers::NONE, Key::ArrowRight);
        }
        assert_eq!(h.state().field, Field::PercentComplete);
        typed(&mut h, "50");
        key(&mut h, Modifiers::NONE, Key::Enter);
        let t = h.state().session.project.task(TaskId(3)).unwrap().clone();
        assert!(t.actual_start.is_some() && t.actual_duration > 0, "50% starts it");
        assert_eq!(shown(&h, 3, Field::PercentComplete), "50%");
        assert_eq!(shown(&h, 3, Field::ActualStart), "2026-11-04");
        let before = h.state().session.project.clone();
        h.state_mut().commit(TaskId(3), Field::PercentComplete, "150".into());
        assert_eq!(h.state().status(), "Type a % complete from 0 to 100.");
        assert_eq!(h.state().session.project, before);
        h.state_mut().commit(TaskId(3), Field::RemainingDuration, "2d".into());
        assert_eq!(shown(&h, 3, Field::RemainingDuration), "2d");
        key(&mut h, Modifiers::COMMAND, Key::Z);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(h.state().session.project.task(TaskId(3)).unwrap().actual_start, None, "each entry one undo step");

        h.state_mut().commit(TaskId(7), Field::Milestone, "yes".into());
        assert_eq!(h.state().session.project.task(TaskId(7)).unwrap().milestone, Some(true));
        assert_eq!(shown(&h, 7, Field::Milestone), "Yes");
        click(&mut h, "Move day", Modifiers::NONE);
        key(&mut h, Modifiers::SHIFT, Key::F2);
        assert!(h.query_by_label("Task Information").is_some());
        click(&mut h, "Advanced", Modifiers::NONE);
        click(&mut h, "No: shown as a task, even with no duration", Modifiers::NONE);
        assert_eq!(h.state().session.project.task(TaskId(7)).unwrap().milestone, Some(false));
        click(&mut h, "Automatic: a milestone when its duration is 0", Modifiers::NONE);
        assert_eq!(h.state().session.project.task(TaskId(7)).unwrap().milestone, None);
        click(&mut h, "Cancel", Modifiers::NONE);
        assert!(h.state().info.is_none());
    }

    /// Task Information's General tab: OK runs each changed field's command (an unchanged one
    /// runs nothing); a refused one keeps the dialog open and says why; dates are shown only.
    #[test]
    fn task_information_general_tab_runs_the_changed_fields() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Move day", Modifiers::NONE);
        key(&mut h, Modifiers::SHIFT, Key::F2);
        assert!(h.query_by_label_contains("Dates come from the schedule").is_some());
        let set = |h: &mut Harness<'static, App>, field: Field, text: &str| {
            let form = h.state_mut().info.as_mut().unwrap();
            *form.general.iter_mut().find(|(f, _)| *f == field).unwrap().1.as_mut().unwrap() = text.into();
        };
        set(&mut h, Field::Name, "Moving day");
        set(&mut h, Field::Duration, "2d");
        set(&mut h, Field::Priority, "700");
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().info.is_none(), "{}", h.state().status());
        let t = h.state().session.project.task(TaskId(7)).unwrap().clone();
        assert_eq!((t.name.as_str(), t.duration, t.priority), ("Moving day", 960, 700));

        key(&mut h, Modifiers::SHIFT, Key::F2);
        set(&mut h, Field::PercentComplete, "50");
        set(&mut h, Field::Priority, "high");
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().info.is_some(), "a refused field keeps it open");
        assert!(!h.state().status().is_empty());
        assert_eq!(h.state().session.project.task(TaskId(7)).unwrap().percent_complete(), 50, "the fields before it ran");
        click(&mut h, "Cancel", Modifiers::NONE);
        assert!(h.state().info.is_none());
    }

    fn today() -> Date {
        Date::from_ymd(2026, 11, 10).unwrap()
    }

    /// Project ▸ Status Date… starts at today, OK sets it, No Status Date clears it, a bad date
    /// says why; Update Project without one says to set one and offers Status Date…; with one it
    /// runs `project.update`.
    #[test]
    fn status_date_and_update_project_dialogs_run_their_commands() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().today = Some(today());
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Update Project…", Modifiers::NONE);
        assert!(h.query_by_label_contains("no status date").is_some());
        assert!(h.query_by_label("OK").is_none(), "nothing to update to");
        click(&mut h, "Status Date…", Modifiers::NONE);
        assert!(h.state().update.is_none());
        assert_eq!(h.state().status_date.as_ref().unwrap().date, jiff::civil::date(2026, 11, 10), "starts at today");
        assert!(h.query_by_label("Status date").is_some(), "the picker is named by its label");
        h.state_mut().status_date.as_mut().unwrap().date = jiff::civil::date(0, 1, 1);
        click(&mut h, "OK", Modifiers::NONE);
        assert_eq!(h.state().status(), "Pick a date from year 1 to 9999.");
        assert_eq!(h.state().session.project.status_date, None);
        h.state_mut().status_date.as_mut().unwrap().date = jiff::civil::date(2026, 11, 9);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().status_date.is_none());
        assert_eq!(h.state().session.project.status_date, Date::from_ymd(2026, 11, 9));

        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Update Project…", Modifiers::NONE);
        assert!(h.query_by_label_contains("through 2026-11-09").is_some());
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().update.is_none());
        assert_eq!(h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].percent_complete, 100);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().actual_start, None, "one undo step");

        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Status Date…", Modifiers::NONE);
        assert_eq!(h.state().status_date.as_ref().unwrap().date, jiff::civil::date(2026, 11, 9), "starts at the status date");
        click(&mut h, "No Status Date", Modifiers::NONE);
        assert_eq!(h.state().session.project.status_date, None);
    }

    /// Set Baseline saves Baseline with today's date; setting it again asks first, and Cancel
    /// changes nothing; a slot and the selected tasks can be chosen; Clear Baseline clears it.
    #[test]
    fn set_and_clear_baseline_dialogs_ask_before_overwriting() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().today = Some(today());
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Set Baseline…", Modifiers::NONE);
        click(&mut h, "Baseline slot", Modifiers::NONE);
        click(&mut h, "Baseline (not set)", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().baseline.is_none());
        let p = &h.state().session.project;
        assert!(p.baseline_used(0, None) && p.baselines_saved.get(&0) == Some(&today()));

        h.state_mut().run("task.setDuration", json!({"id": 2, "duration": 5}));
        let before = h.state().session.project.clone();
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Set Baseline…", Modifiers::NONE);
        click(&mut h, "Baseline slot", Modifiers::NONE);
        click(&mut h, "Baseline (last saved 2026-11-10)", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.query_by_label_contains("already saved").is_some(), "asks first");
        click(&mut h, "Cancel", Modifiers::NONE);
        assert_eq!(h.state().session.project, before);
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Set Baseline…", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        click(&mut h, "Overwrite", Modifiers::NONE);
        assert!(h.state().baseline.is_none());
        assert_ne!(h.state().session.project, before, "overwritten with the longer survey");

        // Baseline 1 for the selected task only: no question, the slot is empty.
        click(&mut h, "Order furniture", Modifiers::NONE);
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Set Baseline…", Modifiers::NONE);
        h.state_mut().baseline.as_mut().unwrap().slot = 1;
        click(&mut h, "Selected tasks", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        let p = &h.state().session.project;
        assert!(p.baseline_used(1, Some(&[TaskId(3)])) && !p.baseline_used(1, Some(&[TaskId(2)])));

        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Clear Baseline…", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(!h.state().session.project.baseline_used(0, None));
        assert!(h.state().session.project.baseline_used(1, None));
    }

    /// View ▸ Tracking Gantt shows the sheet with the tracking bars; tasks without a baseline draw
    /// as before, and the sheet still edits.
    #[test]
    fn the_tracking_gantt_is_a_view_of_the_task_sheet() {
        let mut s = projectcraft_engine::sample();
        s.run("baseline.set", &json!({"slot": 0})).unwrap();
        s.run("task.setProgress", &json!({"id": 1, "percent": 50})).unwrap();
        s.run("project.setStatusDate", &json!({"date": "2026-11-03"})).unwrap();
        s.run("task.setMilestone", &json!({"id": 7, "value": "yes"})).unwrap();
        let mut h = sheet(s);
        click(&mut h, "View", Modifiers::NONE);
        click(&mut h, "Tracking Gantt", Modifiers::NONE);
        assert_eq!(h.state().view, View::TrackingGantt);
        assert!(h.query_by_label("Agree the brief").is_some());
        h.state_mut().commit(TaskId(2), Field::Name, "Survey".into());
        h.run_steps(3);
        assert!(h.query_by_label("Survey").is_some());
    }
}
