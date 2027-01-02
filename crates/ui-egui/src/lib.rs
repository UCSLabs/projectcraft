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
use projectcraft_engine::interchange::{SheetColumn, TrackingColumn};
use projectcraft_engine::model::{
    Align, BarText, Column, Columns, EarnedColumn, GanttFormat, LinkKind, Moment, Outline, Project, Schedule, SheetText, ShownRow, TaskId, TaskType,
};
use projectcraft_engine::model::{CustomField, FieldKind, FieldTable, Figure};
use projectcraft_engine::{Session, time::Date};
use serde_json::{Value, json};

/// An English UI string in the current interface language ([`i18n::t`]).
#[macro_export]
macro_rules! tl {
    ($s:expr) => {
        $crate::i18n::t($s)
    };
}

pub mod i18n;
pub mod theme;
pub mod timescale;

use theme::Tokens;
mod arrange;
mod assign;
mod bar_styles;
mod browser;
mod calendar_view;
mod compare;
mod custom_fields;
mod dates;
mod details;
mod direct;
mod edit;
mod external;
mod field_import;
mod field_list;
mod files;
mod find;
mod formula;
mod help;
mod icons;
mod import_report;
mod indicator;
mod network;
mod options;
mod pool;
mod print;
mod recurring;
mod spelling_view;
mod start;
mod status_bar;
mod task_info;
mod team_planner;
mod timeline;
pub mod updates;
mod wbs_codes;
mod windows;
pub use files::{EXTENSION, FileRequest, IMPORT_EXTENSIONS, MAX_RECENT, is_import, parse_recent, push_recent, recent_text};
mod critical_chain;
mod level_options;
mod library_view;
mod records;
mod recovery;
mod report_view;
mod resource_graph;
mod resource_info;
mod resource_sheet;
mod resource_usage;
mod ribbon;
mod saved;
mod selection;
mod tracking;
mod working_time;
pub use recovery::{AUTOSAVE_EVERY, RECOVERY_EVERY, RECOVERY_SUFFIX, UNTITLED_RECOVERY, recovery_path};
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
    Wbs,
    Mode,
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
    // The Critical Chain table's: typed, `task.setEstimates`.
    Focused,
    Safe,
    // The Variance table's: Baseline (slot 0) and current less it, read-only.
    BaselineStart,
    BaselineFinish,
    StartVariance,
    FinishVariance,
    DurationVariance,
    WorkVariance,
    CostVariance,
    Earned(EarnedColumn),
    Figure(Figure),
    Custom(CustomField),
}

/// The columns, left to right: each field, its heading and its width.
const COLUMNS: [(Field, &str, f32); 33] = [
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
    (Field::Wbs, "WBS", 90.0),
    (Field::Mode, "Task Mode", 44.0),
    (Field::ActualStart, "Actual Start", 90.0),
    (Field::ActualFinish, "Actual Finish", 90.0),
    (Field::PercentComplete, "% Complete", 84.0),
    (Field::ActualDuration, "Actual Duration", 110.0),
    (Field::RemainingDuration, "Remaining Duration", 136.0),
    (Field::ActualCost, "Actual Cost", 90.0),
    (Field::ActualWork, "Actual Work", 90.0),
    (Field::Milestone, "Milestone", 76.0),
    (Field::Focused, "Focused Duration", 120.0),
    (Field::Safe, "Safe Duration", 100.0),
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
            Column::Wbs => Field::Wbs,
            Column::Mode => Field::Mode,
            Column::Custom(f) => Field::Custom(f),
        }
    }

    /// The cell field a table's column shows.
    fn shows(c: SheetColumn) -> Field {
        match c {
            SheetColumn::Entry(c) => Field::of(c),
            SheetColumn::Tracking(c) => match c {
                TrackingColumn::ActualStart => Field::ActualStart,
                TrackingColumn::ActualFinish => Field::ActualFinish,
                TrackingColumn::PercentComplete => Field::PercentComplete,
                TrackingColumn::ActualDuration => Field::ActualDuration,
                TrackingColumn::RemainingDuration => Field::RemainingDuration,
                TrackingColumn::ActualCost => Field::ActualCost,
                TrackingColumn::ActualWork => Field::ActualWork,
                TrackingColumn::BaselineStart => Field::BaselineStart,
                TrackingColumn::BaselineFinish => Field::BaselineFinish,
                TrackingColumn::StartVariance => Field::StartVariance,
                TrackingColumn::FinishVariance => Field::FinishVariance,
                TrackingColumn::DurationVariance => Field::DurationVariance,
                TrackingColumn::WorkVariance => Field::WorkVariance,
                TrackingColumn::CostVariance => Field::CostVariance,
                TrackingColumn::Milestone => Field::Milestone,
                TrackingColumn::Focused => Field::Focused,
                TrackingColumn::Safe => Field::Safe,
                TrackingColumn::Earned(c) => Field::Earned(c),
                TrackingColumn::Figure(f) => Field::Figure(f),
            },
        }
    }

    /// The hideable column it shows; `None` for Task Name.
    fn hideable(self) -> Option<Column> {
        match self {
            Field::Custom(f) => Some(Column::Custom(f)),
            _ => Column::ALL.into_iter().find(|c| Field::of(*c) == self),
        }
    }

    /// Whether its cells are dates.
    fn is_date(self) -> bool {
        match self {
            Field::Custom(f) => f.kind().is_date(),
            Field::Figure(f) => matches!(f, Figure::LateStart | Figure::LateFinish),
            Field::Start | Field::Finish | Field::Deadline => true,
            _ => matches!(self, Field::ActualStart | Field::ActualFinish | Field::BaselineStart | Field::BaselineFinish),
        }
    }

    /// What its column is called, by [`projectcraft_engine::model::ColumnLooks`] too.
    pub(crate) fn heading(self) -> &'static str {
        self.usual_column().0
    }

    /// Its heading and width.
    fn column(self) -> (&'static str, f32) {
        let (name, width) = self.usual_column();
        let width = match self {
            _ if self.is_date() => dates::column_width(width),
            Field::Duration | Field::Work => width + dates::label_room(),
            _ => width,
        };
        (name, width)
    }

    fn usual_column(self) -> (&'static str, f32) {
        if let Field::Custom(f) = self {
            return (f.name(), 100.0);
        }
        if let Field::Earned(c) = self {
            let wide = matches!(c, EarnedColumn::Planned | EarnedColumn::Earned);
            return (c.name(), if wide { 100.0 } else { 84.0 });
        }
        if let Field::Figure(f) = self {
            return (f.name(), 116.0);
        }
        COLUMNS.iter().find(|c| c.0 == self).map_or(("", 80.0), |c| (c.1, c.2))
    }

    /// An amount of money: shown on the right, so the digits line up.
    fn amount(self) -> bool {
        let custom = matches!(self, Field::Custom(f) if matches!(f.kind(), FieldKind::Cost | FieldKind::Number));
        let figure = matches!(self, Field::Figure(f) if f.is_money());
        custom || figure || matches!(self, Field::Cost | Field::FixedCost | Field::ActualCost | Field::CostVariance | Field::Earned(_))
    }
}

/// A cell of a row (0-based) as the sheet shows it, from the project's own sheet text
/// ([`SheetText`], which a CSV export writes too) in the interface language, and whether it can be
/// typed in. The tracking columns come from the project and `schedule` ([`tracking::cell`]).
pub(crate) fn shown_cell(sheet: &SheetText, project: &Project, schedule: Option<&Schedule>, row: usize, field: Field) -> (String, bool) {
    let (text, editable) = match field.hideable() {
        None if field == Field::Name => (sheet.name(row).to_owned(), true),
        None => tracking::cell(sheet, project, schedule, row, field),
        Some(c) => {
            let text = sheet.cell(row, c);
            let text =
                if matches!(c, Column::Type | Column::EffortDriven | Column::Mode) || matches!(c, Column::Custom(f) if f.kind() == FieldKind::Flag) {
                    tl!(text.as_str()).to_owned()
                } else {
                    text
                };
            (text, sheet.editable(row, c))
        }
    };
    (if field.is_date() { dates::restyle(text) } else { text }, editable)
}

/// Typed Effort Driven text: yes or no (or the start of either, or true, false, 1, 0), any case.
fn typed_yes_no(text: &str) -> Option<bool> {
    let t = text.trim().to_lowercase();
    match t.as_str() {
        "" => None,
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ if "yes".starts_with(&t) => Some(true),
        _ if "no".starts_with(&t) => Some(false),
        _ => None,
    }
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
    /// The task sheet with each bar over where it would be without levelling.
    LevelingGantt,
    /// The task sheet with each bar over its first three baselines.
    MultipleBaselines,
    /// The task sheet by itself.
    TaskSheet,
    ResourceSheet,
    /// Resources with their assignments and their work on the timescale.
    ResourceUsage,
    /// Tasks with their assignments and their work on the timescale.
    TaskUsage,
    /// One resource's units on the timescale.
    ResourceGraph,
    /// Tasks on a month of weeks.
    Calendar,
    /// Tasks as boxes joined by their links.
    Network,
    /// The same with more about each task in its box.
    DescriptiveNetwork,
    /// One task between those it follows and those that follow it.
    Relationships,
    /// Each work resource's assignments as bars, to drag.
    TeamPlanner,
    /// A critical chain's buffers: what is used of them against what is done.
    FeverChart,
    /// A report, built in or the plan's own.
    Report,
}

impl View {
    /// The Gantt Chart or another of its kind: the task sheet with its bars.
    pub fn is_gantt(self) -> bool {
        matches!(self, View::GanttChart | View::TrackingGantt | View::LevelingGantt | View::MultipleBaselines | View::TaskSheet)
    }

    /// Whether it shows tasks as the task sheet arranges them.
    pub(crate) fn shows_tasks(self) -> bool {
        self.is_gantt() || matches!(self, View::TaskUsage | View::Calendar) || self.is_network()
    }

    fn is_network(self) -> bool {
        matches!(self, View::Network | View::DescriptiveNetwork | View::Relationships)
    }

    /// Whether it has a timescale to zoom.
    fn is_timed(self) -> bool {
        (self.is_gantt() && self != View::TaskSheet) || self.is_usage()
    }

    /// Work over time: it has a timescale of its own, and no cells.
    fn is_usage(self) -> bool {
        matches!(self, View::ResourceUsage | View::TaskUsage | View::ResourceGraph | View::TeamPlanner)
    }
}

/// What to tell the owner about a project just opened: work resources whose calendar leaves them
/// no working weekday (a file can hold that, the commands can't make it), which are scheduled on
/// the project calendar instead, and tasks whose calendar shares no time with their resources'.
fn calendar_notice(project: &projectcraft_engine::model::Project) -> Option<String> {
    let resources = match project.resources_on_the_project_calendar().as_slice() {
        [] => None,
        names => Some(i18n::fmt(
            tl!("{names}: no working weekday on their own calendar, so scheduled on the project calendar"),
            &[("names", &names.join(", "))],
        )),
    };
    let all: Vec<String> = resources.into_iter().chain(common_time_notice(project)).collect();
    (!all.is_empty()).then(|| all.join(". "))
}

/// The tasks whose calendar and resources share no working weekday, at most three by name.
fn common_time_notice(project: &projectcraft_engine::model::Project) -> Option<String> {
    let tasks = project.tasks_without_common_time();
    let mut names = tasks.iter().take(3).copied().collect::<Vec<_>>().join(", ");
    if tasks.len() > 3 {
        names.push('…');
    }
    (!tasks.is_empty()).then(|| {
        i18n::fmt(
            tl!("{names}: the task calendar and its resources share no working time, so scheduled on the task calendar alone"),
            &[("names", &names)],
        )
    })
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
    /// How dates are shown, and whether that changed since the shell last asked.
    dates: (projectcraft_engine::model::DateFormat, bool),
    themed: Option<egui::ThemePreference>,
    /// The project as last opened or saved; differing from it means unsaved changes.
    saved: projectcraft_engine::model::Project,
    /// Recently opened or saved files, newest first (the shell loads and persists it).
    pub recent: Vec<std::path::PathBuf>,
    recent_changed: bool,
    /// Where the resource pools shared lately are, newest first; plans keep only their names. The shell persists it.
    pub pools: Vec<std::path::PathBuf>,
    pools_changed: bool,
    pool_form: Option<pool::PoolForm>,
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
    held: Option<windows::Held>,
    /// Whether the shell can start another window.
    pub windows: bool,
    window_request: Option<Option<std::path::PathBuf>>,
    /// The Change Working Time dialog, while it is open.
    working_time: Option<working_time::WorkingTimeForm>,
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
    /// What the usage views show in each day.
    usage_figures: Vec<projectcraft_engine::model::DayFigure>,
    day_edit: Option<resource_usage::DayEdit>,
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
    /// Counts up each time another plan takes this one's place.
    plans_opened: u64,
    /// The import report, while it shows: the imported file's name and the report.
    report_dialog: Option<import_report::ReportDialog>,
    /// Asking before this XML file, another program's, is written over.
    overwrite: Option<std::path::PathBuf>,
    /// The version of the plan's XML file that ProjectCraft last wrote, or read as its own.
    own_mark: Option<u64>,
    /// What other programs won't see in the XML just saved, until the status line says so.
    unseen: Option<projectcraft_engine::interchange::Report>,
    /// The last export's report, with the status line that tells of it: opened from that line.
    last_export: Option<(String, import_report::ReportDialog)>,
    /// The task sheet's table: view state, not saved and not undone.
    table: tracking::Table,
    /// Task Information, while it is open.
    info: Option<tracking::InfoForm>,
    /// Set Baseline or Clear Baseline, Update Project and Status Date, while open.
    baseline: Option<tracking::BaselineForm>,
    update: Option<tracking::UpdateForm>,
    status_date: Option<tracking::StatusForm>,
    /// Resource Information, while open.
    level_form: level_options::LevelForm,
    chain_form: Option<critical_chain::ChainForm>,
    sim_form: Option<critical_chain::SimForm>,
    /// The buffer the Fever Chart shows; none for the project's.
    fever_of: Option<TaskId>,
    resource_info: Option<resource_info::ResourceInfo>,
    field_names: Option<custom_fields::FieldNames>,
    wbs_codes: Option<wbs_codes::WbsForm>,
    /// The table or view of one's own being saved.
    saved_form: Option<saved::SavedForm>,
    arrange: Option<arrange::ArrangeForm>,
    /// The resource the Resource Graph shows; none for the first.
    graph_of: Option<projectcraft_engine::model::ResourceId>,
    /// The month the Calendar shows, by its first day; none for the project's first.
    calendar_month: Option<Date>,
    /// Whether the Timeline shows above the view.
    timeline_open: bool,
    ribbon: ribbon::Ribbon,
    /// Whether the details pane shows under the view, and the box of it being typed in.
    details_open: bool,
    /// Which of the selected task's path is coloured: before it, driving it, after it, driven by it.
    /// lean: not kept in the file; it follows the selection, which isn't either.
    task_path: projectcraft_engine::model::PathParts,
    detail: Option<(TaskId, Field, String)>,
    typing: Option<details::Typing>,
    bar_styles: Option<GanttFormat>,
    statistics_open: bool,
    print_dialog: Option<print::PrintDialog>,
    find: Option<find::FindForm>,
    spelling: Option<spelling_view::SpellForm>,
    help: help::Help,
    updates: updates::Updates,
    /// The file of the owner's words, for every plan opened from here on.
    words_file: Option<std::path::PathBuf>,
    comparison: Option<compare::Comparison>,
    records: Option<records::RecordsForm>,
    reports: report_view::ReportView,
    external: Option<external::ExternalForm>,
    start: start::StartScreen,
    recurring: Option<recurring::RecurringForm>,
    interim: Option<recurring::InterimForm>,
    go_to: Option<find::GoTo>,
    /// A task, or a day of the chart, to scroll to when the sheet is next drawn.
    reveal: Option<TaskId>,
    reveal_date: Option<Date>,
    /// Days for the Gantt Chart to be zoomed to when next drawn, then to be scrolled to.
    zoom_to: Option<(Date, Date)>,
    reveal_days: Option<(Date, Date)>,
    /// The column whose edge is dragged, and its width so far.
    column_drag: Option<(Field, f32)>,
    /// The Gantt bar being dragged.
    bar_pull: Option<direct::Pull>,
    /// Where on the chart a new task's bar is being drawn from.
    drawing: Option<f32>,
    /// The selected rows are dragged by their numbers; true once let go.
    row_pull: Option<bool>,
    /// Where the selected tasks' menu was asked for.
    row_menu: Option<egui::Pos2>,
    /// The name being typed in the empty row under the tasks.
    adding: Option<String>,
    /// The plan as it was when a file to put in its place was asked for.
    asked_over: Option<Project>,
    /// Where Next Overallocation got to.
    overbooked: Option<(Date, TaskId, projectcraft_engine::model::ResourceId)>,
    /// What a PDF holds: chosen in the Print dialog, or the view showing.
    printout: projectcraft_engine::interchange::Printout,
    /// How far the Team Planner's bar being dragged has come.
    team_pull: Vec2,
    /// The Format Painter's task, until another is clicked.
    painter: Option<TaskId>,
    /// Move Project, while open.
    move_project: Option<tracking::MoveForm>,
    /// Split Task, while open.
    split: Option<tracking::SplitForm>,
    /// Project Information, while open.
    project_dates: Option<tracking::ProjectDatesForm>,
    /// Project Properties, while open.
    properties: Option<projectcraft_engine::model::Properties>,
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
        let mut app = App {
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
            dates: Default::default(),
            themed: None,
            saved,
            recent: Vec::new(),
            recent_changed: false,
            pools: Vec::new(),
            pools_changed: false,
            pool_form: None,
            file_request: None,
            prompt: None,
            after_save: None,
            closing: false,
            title: String::new(),
            keeper: None,
            held: None,
            windows: false,
            window_request: None,
            working_time: None,
            options: None,
            browser: None,
            browser_dir: None,
            day_w: timescale::Preset::Days.day_w(),
            usage_day_w: resource_usage::day_w(timescale::Preset::Days),
            usage_figures: vec![Default::default()],
            day_edit: None,
            view: View::default(),
            resources: resource_sheet::ResourceSheet::default(),
            assign: None,
            columns_open: false,
            unsaved_import: false,
            plans_opened: 0,
            report_dialog: None,
            overwrite: None,
            own_mark: None,
            unseen: None,
            last_export: None,
            table: tracking::Table::default(),
            info: None,
            baseline: None,
            update: None,
            status_date: None,
            project_dates: None,
            properties: None,
            split: None,
            painter: None,
            move_project: None,
            level_form: Default::default(),
            chain_form: None,
            sim_form: None,
            fever_of: None,
            resource_info: None,
            field_names: None,
            wbs_codes: None,
            saved_form: None,
            arrange: None,
            graph_of: None,
            calendar_month: None,
            timeline_open: false,
            ribbon: ribbon::Ribbon::default(),
            details_open: false,
            task_path: [false; 4],
            detail: None,
            typing: None,
            bar_styles: None,
            statistics_open: false,
            print_dialog: None,
            find: None,
            spelling: None,
            help: help::Help::default(),
            updates: updates::Updates::default(),
            words_file: None,
            comparison: None,
            records: None,
            reports: report_view::ReportView::default(),
            external: None,
            start: Default::default(),
            recurring: None,
            interim: None,
            go_to: None,
            reveal: None,
            reveal_date: None,
            zoom_to: None,
            reveal_days: None,
            column_drag: None,
            bar_pull: None,
            drawing: None,
            row_pull: None,
            row_menu: None,
            adding: None,
            asked_over: None,
            overbooked: None,
            printout: Default::default(),
            team_pull: Vec2::ZERO,
            today: None,
        };
        app.opened_xml();
        app
    }

    /// The status bar's message, if any (the last error, or what Open or Save did).
    pub fn status(&self) -> &str {
        &self.status
    }

    /// Says that the plan was changed from outside the window.
    pub fn assistant_changed_it(&mut self) {
        self.status = tl!("An assistant changed the plan").to_owned();
        self.forget_time_free();
    }

    /// Runs a command; an error goes to the status bar. True when it ran.
    fn run(&mut self, id: &str, params: Value) -> bool {
        self.session.set_folder(self.path.as_deref().and_then(std::path::Path::parent));
        let ran = self.session.run(id, &params);
        self.status = match &ran {
            Ok(()) => self.session.auto_levelled().map(|r| r.text(&self.session.project)).unwrap_or_default(),
            Err(e) => e.to_string(),
        };
        self.forget_time_free();
        ran.is_ok()
    }

    /// Every row's Unique ID, top to bottom.
    fn order(&self) -> Vec<TaskId> {
        self.shown_tasks()
    }

    /// The timescale preset (from the View menu) of the view showing: the Gantt Chart's or
    /// Resource Usage's.
    pub fn set_timescale(&mut self, preset: timescale::Preset) {
        if self.view.is_usage() {
            self.usage_day_w = resource_usage::day_w(preset);
        } else {
            self.day_w = preset.day_w();
        }
    }

    /// One zoom step in (wider days) or out, of the view showing.
    pub fn zoom(&mut self, zoom_in: bool) {
        let w = self.timescale_w();
        self.set_day_w(if zoom_in { timescale::zoom_in(w) } else { timescale::zoom_out(w) });
    }

    /// The day width of the view showing, as the zoom slider has it.
    fn set_day_w(&mut self, w: f32) {
        let w = timescale::clamp_day_w(w);
        if self.view.is_usage() {
            self.usage_day_w = w;
        } else {
            self.day_w = w;
        }
    }

    /// The first and last day of the tasks `ids`, or of the project: what View ▸ Zoom to … shows.
    fn days_of(&self, ids: Option<&[TaskId]>) -> Option<(Date, Date)> {
        let s = self.session.schedule.as_ref().ok()?;
        let Some(ids) = ids else { return s.project.map(|d| (d.start, d.finish)) };
        let days = || ids.iter().filter_map(|id| s.tasks.get(id));
        days().map(|d| d.start).min().zip(days().map(|d| d.finish).max())
    }

    /// The day width of the view showing.
    fn timescale_w(&self) -> f32 {
        if self.view.is_usage() { self.usage_day_w } else { self.day_w }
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
            icons::install(&ctx);
            self.themed = Some(self.appearance);
        }
        self.use_date_format();
        // Formulas may ask what day it is; a project just opened hasn't been told.
        self.session.set_today(self.today);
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
        // F7: Spelling, as in Microsoft Project.
        if !self.modal() && ctx.input_mut(|i| i.consume_shortcut(&spelling_view::SPELLING)) {
            self.open_spelling();
        }
        // Shift+F2: Task Information, as in Microsoft Project.
        if self.view.is_gantt() && ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F2)) {
            self.open_task_information();
        }
        if self.view == View::ResourceSheet && ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::F2)) {
            self.open_resource_information();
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
        self.column_drag.take_if(|(f, _)| !fields.contains(f));
        if self.view != View::ResourceSheet || resource_order.is_empty() {
            self.resources.column_drag = None;
        }
        if !fields.contains(&self.field) {
            self.field = Field::Name;
        }
        if self.editing.as_ref().is_some_and(|(_, f, _)| !fields.contains(f)) {
            self.editing = None;
        }
        // First the ribbon's letters, while they show: they are not typed into a cell.
        self.key_letters(ui);
        self.sheet_keys(&ctx);

        egui::Panel::top("ribbon").show(ui, |ui| self.ribbon(ui));
        self.updates_bar(ui);
        egui::Panel::bottom("status").show(ui, |ui| {
            let text = match &self.session.schedule {
                Err(e) => {
                    let (e, said) = (e.to_string(), self.status.as_str());
                    let why = i18n::fmt(tl!("Can't schedule: {error}"), &[("error", &e)]);
                    if said.is_empty() || said.contains(&e) { why } else { format!("{why} · {said}") }
                }
                Ok(s) if self.status.is_empty() => {
                    let p = &self.session.project;
                    i18n::fmt(
                        tl!("Start {start} · Finish {finish} · Cost {cost}"),
                        &[("start", &dates::show(p.start)), ("finish", &dates::show(s.finish)), ("cost", &p.currency.format(p.total_cost(Some(s))))],
                    )
                }
                Ok(_) => self.status.clone(),
            };
            ui.horizontal(|ui| {
                // No wider than leaves room for the tools at the right; pointed at, it shows whole.
                let room = ui.available_width() - 480.0;
                ui.scope(|ui| {
                    ui.set_max_width(if room > 200.0 { room } else { ui.available_width() });
                    ui.add(egui::Label::new(text).truncate());
                });
                if let Some(note) = self.filter_note() {
                    ui.separator();
                    ui.label(note);
                }
                if self.last_export.as_ref().is_some_and(|(status, _)| *status == self.status)
                    && ui.small_button(tl!("Export Report…")).on_hover_text(tl!("What the file holds differently")).clicked()
                {
                    self.open_export_report();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| self.status_tools(ui));
            });
        });
        if self.details_open {
            egui::Panel::bottom("details").resizable(true).default_size(190.0).min_size(80.0).show(ui, |ui| self.details_pane(ui));
        }
        if self.timeline_open {
            egui::Panel::top("timeline").show(ui, |ui| self.timeline(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if self.view == View::Report {
                return self.report_view(ui);
            }
            egui::ScrollArea::both().show(ui, |ui| match self.view {
                View::ResourceSheet => self.resource_sheet(ui),
                View::ResourceUsage => self.usage_view(ui, false),
                View::TaskUsage => self.usage_view(ui, true),
                View::ResourceGraph => self.resource_graph(ui),
                View::Calendar => self.calendar_view(ui),
                View::TeamPlanner => self.team_planner(ui),
                View::FeverChart => self.fever_chart(ui),
                view if view.is_network() => self.network_diagram(ui),
                _ => self.sheet(ui),
            });
        });
        self.change_working_time(&ctx);
        self.project_options(&ctx);
        self.assign_resources(&ctx);
        self.columns_dialog(&ctx);
        self.retype_prompt(&ctx);
        self.delete_resources_prompt(&ctx);
        self.unsaved_prompt(&ctx);
        self.overwrite_prompt(&ctx);
        self.import_report_dialog(&ctx);
        self.task_information(&ctx);
        self.baseline_dialog(&ctx);
        self.update_project_dialog(&ctx);
        self.status_date_dialog(&ctx);
        self.project_dates_dialog(&ctx);
        self.properties_dialog(&ctx);
        self.split_dialog(&ctx);
        self.move_project_dialog(&ctx);
        self.resource_information(&ctx);
        self.custom_fields_dialog(&ctx);
        self.wbs_codes_dialog(&ctx);
        self.saved_dialog(&ctx);
        self.arrange_dialog(&ctx);
        self.statistics_dialog(&ctx);
        self.bar_styles_dialog(&ctx);
        self.print_dialog(&ctx);
        self.find_window(&ctx);
        self.go_to_dialog(&ctx);
        self.comparison_dialog(&ctx);
        self.records_dialog(&ctx);
        self.report_dialog_form(&ctx);
        self.library_dialog(&ctx);
        self.external_dialog(&ctx);
        self.pool_dialog(&ctx);
        self.spelling_dialog(&ctx);
        self.problem_dialog(&ctx);
        self.about_dialog(&ctx);
        self.go_back_dialog(&ctx);
        self.start_screen(&ctx);
        self.recurring_dialog(&ctx);
        self.interim_dialog(&ctx);
        self.leveling_options(&ctx);
        self.chain_options(&ctx);
        self.simulation_dialog(&ctx);
        self.recovery_prompt(&ctx);
        self.file_browser(&ctx);
        self.update_title(&ctx);
    }

    /// Whether a dialog is open: the keys are its own.
    pub(crate) fn modal(&self) -> bool {
        self.prompt.is_some()
            || self.overwrite.is_some()
            || self.working_time.is_some()
            || self.options.is_some()
            || self.assign.is_some()
            || self.columns_open
            || self.resources.retype.is_some()
            || self.resources.delete.is_some()
            || self.browser.is_some()
            || self.report_dialog.is_some()
            || self.info.is_some()
            || self.baseline.is_some()
            || self.update.is_some()
            || self.status_date.is_some()
            || self.project_dates.is_some()
            || self.properties.is_some()
            || self.split.is_some()
            || self.move_project.is_some()
            || self.level_form.open
            || self.chain_form.is_some()
            || self.sim_form.is_some()
            || self.bar_styles.is_some()
            || self.resource_info.is_some()
            || self.field_names.is_some()
            || self.wbs_codes.is_some()
            || self.saved_form.is_some()
            || self.arrange.is_some()
            || self.statistics_open
            || self.print_dialog.is_some()
            || self.go_to.is_some()
            || self.comparison.is_some()
            || self.records.is_some()
            || self.reports.form.is_some()
            || self.reports.ask.is_some()
            || self.external.is_some()
            || self.pool_form.is_some()
            || self.spelling.is_some()
            || self.helping()
            || self.asks_to_go_back()
            || self.start.open
            || self.recurring.is_some()
            || self.interim.is_some()
            || self.keeper.as_ref().is_some_and(|k| k.offer.is_some())
    }

    /// The sheet's keyboard: Alt+Shift+→/← always; the rest only while no cell is being edited
    /// and no other text field has the keyboard.
    fn sheet_keys(&mut self, ctx: &egui::Context) {
        // A menu's keys are its own: Enter chooses in it.
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        let order = self.order();
        let modal = self.modal();
        if self.view == View::ResourceSheet {
            if self.resources.editing.is_some() || ctx.text_edit_focused() || modal {
                return;
            }
            let k = read_sheet_keys(ctx, self.resources.sel.cursor.is_some());
            self.resource_keys(k);
            return;
        }
        // Only the task sheet has cells to move in and type into.
        if !self.view.is_gantt() {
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
        self.clipboard_keys(ctx);
        let k = read_sheet_keys(ctx, self.sel.cursor.is_some());
        if k.rows != 0 {
            self.sel.step(&order, k.rows, k.extend);
            self.reveal = self.sel.cursor;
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
        self.stop_drawing();
        self.commit_editing();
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
        let text = if field.is_date() { dates::typed(&text) } else { text };
        match field {
            Field::Name => {
                self.run("task.rename", json!({"id": id.0, "name": text}));
            }
            Field::Duration => {
                // The text as typed: the command reads its unit, and keeps it for display.
                self.run("task.setDuration", json!({"id": id.0, "duration": text.trim()}));
            }
            Field::Start | Field::Finish if self.is_manual(id) => {
                let edge = if field == Field::Start { "start" } else { "finish" };
                self.run("task.setDates", json!({"id": id.0, edge: text.trim()}));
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
            // Blank: worked out again, or nothing spent.
            Field::ActualCost => {
                let amount = if text.trim().is_empty() { Ok(None) } else { self.session.project.currency.parse(&text).map(Some) };
                match amount {
                    Ok(amount) => {
                        self.run("task.setActualCost", json!({"id": id.0, "amount": amount}));
                    }
                    Err(e) => self.status = e.to_string(),
                }
            }
            Field::Cost => {}
            Field::Custom(f) => {
                self.run("task.setField", json!({"ids": [id.0], "field": f.name(), "value": text}));
            }
            // Hours when no unit is typed; shared among the work resources as the type says.
            Field::Work => {
                self.run("task.setWork", json!({"id": id.0, "work": text.trim()}));
            }
            Field::Type => match TaskType::from_name(&text) {
                Ok(ty) => {
                    self.run("task.setType", json!({"id": id.0, "type": ty.name()}));
                }
                Err(_) => self.status = tl!("Type Fixed Units, Fixed Duration or Fixed Work.").to_owned(),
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
            // Either name, or the start of it.
            Field::Mode => {
                let t = text.trim().to_lowercase();
                let is = |manual| projectcraft_engine::model::mode_name(manual).to_lowercase().starts_with(&t);
                if t.is_empty() || !(is(true) || is(false)) {
                    self.status = tl!("Type Manually Scheduled or Auto Scheduled").to_owned();
                } else {
                    self.run("task.setMode", json!({"ids": [id.0], "manual": is(true)}));
                }
            }
            Field::Wbs => {
                self.run("task.setWbs", json!({"id": id.0, "code": text}));
            }
            // As typed, in days when no unit is given; empty clears it.
            Field::LevelingDelay => {
                let text = if text.trim().is_empty() { "0" } else { text.trim() };
                self.run("task.setLevelingDelay", json!({"id": id.0, "delay": text}));
            }
            _ => self.commit_tracking(id, field, &text),
        }
    }

    /// Format ▸ Task Path: which of the tasks linked to the selected one are coloured.
    fn path_menu(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        let [before, driving, after, driven] = &mut self.task_path;
        for (on, label, tip, colour) in [
            (before, "Predecessors", "Every task the selected one comes after", t.path_before),
            (driving, "Driving Predecessors", "Those that set when it starts", t.path_driving),
            (after, "Successors", "Every task that comes after the selected one", t.path_after),
            (driven, "Driven Successors", "Those whose start it sets", t.path_driven),
        ] {
            ui.horizontal(|ui| {
                let (swatch, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                ui.painter().rect_filled(swatch, 2.0, colour);
                ui.checkbox(on, tl!(label)).on_hover_text(tl!(tip));
            });
        }
        if ui.button(tl!("Clear Task Path")).clicked() {
            self.task_path = [false; 4];
            ui.close();
        }
    }

    /// The colour of a bar on the selected task's path, when that is shown: what decides over the rest.
    fn path_colour(&self, t: &Tokens, path: Option<&projectcraft_engine::model::TaskPath>, id: TaskId) -> Option<theme::Colour> {
        [t.path_before, t.path_driving, t.path_after, t.path_driven].get(path?.part(self.task_path, id)?).copied()
    }

    /// The task whose path is shown, when any of it is.
    pub(crate) fn path_of(&self) -> Option<TaskId> {
        self.sel.cursor.filter(|_| self.task_path.contains(&true))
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
            ui.heading(tl!("Columns"));
            ui.label(RichText::new(tl!("The task sheet's columns; saved with the project")).color(t.text_dim));
            ui.add_space(8.0);
            for always in ["ID", "Task Name"] {
                ui.add_enabled(false, egui::Checkbox::new(&mut true, tl!(always))).on_disabled_hover_text(tl!("Always shown"));
            }
            for c in Column::ALL {
                let mut on = current.contains(c);
                if ui.checkbox(&mut on, tl!(c.name())).changed() {
                    chosen = Some(current.with(c, on));
                }
            }
            // The custom fields in use: named, shown, or with a value.
            let p = &self.session.project;
            let valued: std::collections::BTreeSet<CustomField> = p.tasks.iter().flat_map(|t| t.details.custom.keys().copied()).collect();
            let used = |f: &CustomField| valued.contains(f) || p.task_fields.contains_key(f) || current.contains(Column::Custom(*f));
            egui::ScrollArea::vertical().max_height(110.0).show(ui, |ui| {
                for f in CustomField::all().filter(used) {
                    let mut on = current.contains(Column::Custom(f));
                    if ui.checkbox(&mut on, p.field_name(FieldTable::Task, f)).on_hover_text(f.name()).changed() {
                        chosen = Some(current.with(Column::Custom(f), on));
                    }
                }
            });
            if let Some(f) = custom_fields::pick(ui, "add_column", tl!("Add Custom Field…"), |f| (!used(&f)).then(|| f.name().to_owned())) {
                chosen = Some(current.with(Column::Custom(f), true));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let custom = current.shown().iter().copied().filter(|c| matches!(c, Column::Custom(_)));
                let all = Columns::new(Column::ALL.into_iter().chain(custom));
                if ui.add_enabled(current != all, egui::Button::new(tl!("Show All"))).clicked() {
                    chosen = Some(all);
                }
                if ui.button(tl!("Close")).clicked() {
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
        if ui.add_enabled(w > timescale::MIN_DAY_W, egui::Button::new("−")).on_hover_text(tl!("Zoom Out")).clicked() {
            self.zoom(false);
        }
        let current = timescale::Preset::of(w);
        let combo = egui::ComboBox::from_id_salt("timescale").selected_text(tl!(current.label())).width(72.0).show_ui(ui, |ui| {
            for preset in timescale::Preset::ALL {
                if ui.selectable_label(current == preset, tl!(preset.label())).clicked() {
                    self.set_timescale(preset);
                }
            }
        });
        // No visible label beside it: the name screen readers announce.
        combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl!("Timescale")));
        if ui.add_enabled(w < timescale::MAX_DAY_W, egui::Button::new("+")).on_hover_text(tl!("Zoom In")).clicked() {
            self.zoom(true);
        }
    }

    fn sheet(&mut self, ui: &mut egui::Ui) {
        let scale = timescale::Scale::for_project(self.session.project.start, self.day_w, self.session.project.options.periods);
        let finish = self.session.schedule.as_ref().map_or(self.session.project.start, |s| s.finish);
        // The chart reaches past the last deadline it can draw, too.
        // And past the status date and every Baseline finish.
        let p = &self.session.project;
        let parts = self.session.schedule.as_ref().map(|s| s.segments.clone()).unwrap_or_default();
        let baselines = p.tasks.iter().flat_map(|t| t.baselines.iter().map(|b| b.finish.date));
        let reach = p.tasks.iter().filter_map(|t| t.deadline).chain(p.status_date).chain(baselines);
        let finish = reach.filter(|d| timescale::in_range(scale, *d)).fold(finish, Date::max);
        // At least as wide as the view, so the shading reaches its right edge.
        let sheet_only = self.view == View::TaskSheet;
        let chart_w = if sheet_only { 0.0 } else { timescale::chart_width(scale, finish, ui.clip_rect().width()) };
        let calendar = self.session.project.calendar.clone();
        let status = self.session.project.status_date;
        let chart = Chart {
            scale,
            w: chart_w,
            calendar: &calendar,
            status_x: status.and_then(|d| timescale::end_of_day_x(scale, d, chart_w)),
            today_x: self.today.filter(|d| timescale::in_range(scale, *d)).map(|d| scale.x(d)).filter(|x| *x <= chart_w),
            tracking: self.view != View::GanttChart,
            format: self.session.project.gantt,
            status,
        };
        let baselines: Vec<Option<(Moment, Moment)>> = self
            .session
            .project
            .tasks
            .iter()
            .map(|t| match self.view {
                View::LevelingGantt => self.session.unlevelled().get(&t.id).copied(),
                View::MultipleBaselines => None,
                _ => t.baselines.iter().find(|b| b.slot == chart.format.baseline_shown).map(|b| (b.start, b.finish)),
            })
            .collect();
        let shown = self.session.rows().clone();
        let ids: Vec<TaskId> = self.session.project.tasks.iter().map(|t| t.id).collect();
        // Each line's task; none for a group's heading.
        let line_ids: Vec<Option<TaskId>> =
            shown.rows.iter().map(|r| if let ShownRow::Task(row) = r { ids.get(*row).copied() } else { None }).collect();
        let mut arrange: Option<(&'static str, Value)> = None;
        let mut edits: Vec<(TaskId, Field, String)> = Vec::new();
        let t = Tokens::get(ui.ctx());
        // The whole project as a row of its own, ID 0, above the tasks.
        let project_row = self.session.schedule.as_ref().ok().and_then(|s| s.project).filter(|_| self.session.project.show_summary);
        // Grid row 0 is the header.
        let above = 1 + usize::from(project_row.is_some());
        let colour = |(r, id): (&ShownRow, &Option<TaskId>)| match r {
            _ if id.is_some_and(|id| self.sel.is_selected(id)) => Some(t.row_selected),
            ShownRow::Task(row) if shown.highlighted.contains(row) => Some(t.highlight),
            ShownRow::Group { .. } => Some(t.hover),
            ShownRow::Task(_) => None,
        };
        let colours: Vec<_> = shown.rows.iter().zip(&line_ids).map(colour).collect();
        let row_colour = move |row: usize, _: &egui::Style| match row.checked_sub(above).and_then(|r| colours.get(r).copied().flatten()) {
            Some(c) => Some(c),
            _ if row % 2 == 1 => Some(t.stripe),
            _ => None,
        };
        egui::Grid::new("sheet").with_row_color(row_colour).min_row_height(ROW_H).min_col_width(0.0).show(ui, |ui| {
            // The unnamed column after ID holds indicators, as Project's Indicators column.
            // ID and the indicators are narrow, fixed-width columns.
            ui.add_sized([ID_W, ROW_H], egui::Label::new(RichText::new(tl!("ID")).strong()));
            ui.add_sized([IND_W, ROW_H], egui::Label::new(""));
            let fields = self.fields();
            let looks: Vec<(f32, Align)> = fields.iter().map(|f| self.look_of(*f)).collect();
            let mut fit: Option<(Field, String)> = None;
            for (&field, &(width, align)) in fields.iter().zip(&looks) {
                let h = field.heading();
                // A custom field's own name, if it has one.
                let named = match field {
                    Field::Custom(f) => Some(self.session.project.field_name(FieldTable::Task, f)),
                    _ => None,
                };
                let text = named.as_deref().unwrap_or(tl!(h));
                // Over the cells, on their side.
                let (rect, r) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
                arrange = arrange.take().or(self.heading_menu(&r, field));
                let (at, side) = beside(rect, align);
                let brief = field == Field::Mode && width < 80.0;
                let short = egui::WidgetText::from(RichText::new(if brief { tl!("Mode") } else { text }).strong());
                let galley = short.into_galley(ui, Some(egui::TextWrapMode::Truncate), width - 8.0, egui::TextStyle::Body);
                let at = side.anchor_size(at, galley.size()).min;
                ui.painter().galley(at, galley, ui.visuals().strong_text_color());
                if named.is_some() || brief {
                    r.on_hover_text(tl!(h));
                }
                match self.resize(ui, rect, field, text) {
                    Some(Resized::To(w)) => arrange = Some(("view.setColumnLook", json!({"column": field.heading(), "width": w}))),
                    Some(Resized::Fit) => fit = Some((field, text.to_owned())),
                    None => {}
                }
            }
            let (header, _) = ui.allocate_exact_size(Vec2::new(chart_w, timescale::TIER_H * 2.0), Sense::hover());
            if sheet_only {
                (self.reveal_days, self.zoom_to, self.reveal_date) = (None, None, None);
            } else {
                timescale::header(ui, header, scale);
            }
            if let Some((from, to)) = self.reveal_days.take() {
                let x = header.left() + scale.x(from).clamp(0.0, chart_w)..=header.left() + (scale.x(to) + 2.0 * scale.day_w).clamp(0.0, chart_w);
                ui.scroll_to_rect(egui::Rect::from_x_y_ranges(x, ui.clip_rect().y_range()), None);
            }
            if let Some((from, to)) = self.zoom_to.take() {
                // Beside the table when there is room to and they are near the chart's start, else over the
                // whole view.
                let view = ui.clip_rect().width();
                let beside = view - (header.left() - ui.min_rect().left());
                let near = beside >= view / 3.0 && from.days_since(scale.origin) <= 14;
                self.day_w = if near { timescale::fit(scale.origin, to, beside) } else { timescale::fit(from, to, view) };
                self.reveal_days = Some((from, to));
                ui.ctx().request_repaint();
            }
            if let Some(d) = self.reveal_date.take() {
                // The nearest day on the chart, in the middle of the view.
                let x = header.left() + scale.x(d).clamp(0.0, chart_w);
                let y = ui.clip_rect().y_range();
                ui.scroll_to_rect(egui::Rect::from_x_y_ranges(x..=x, y), Some(egui::Align::Center));
            }
            ui.end_row();
            // Every row's cells, read in one pass over the project: what a CSV export writes too.
            let (cells, earned, heads): (Vec<Vec<(String, bool)>>, Vec<String>, Vec<Vec<String>>) = {
                let (p, s) = (&self.session.project, self.session.schedule.as_ref().ok());
                let earned = fields.iter().any(|f| matches!(f, Field::Earned(_)));
                let earned = if earned { self.session.earned_values(self.today) } else { None };
                let sheet = SheetText::new(p, s).as_of(self.today).with_earned(earned);
                let whole = fields
                    .iter()
                    .map(|f| match f {
                        Field::Earned(c) => sheet.earned_cell(None, *c),
                        Field::Figure(f) => sheet.figure(None, *f),
                        _ => String::new(),
                    })
                    .collect();
                let heads = self.session.group_totals().map(|g| heading_cells(g, p, &shown, &fields, earned)).unwrap_or_default();
                (shown.tasks().map(|i| fields.iter().map(|&f| shown_cell(&sheet, p, s, i, f)).collect()).collect(), whole, heads)
            };
            if let Some(d) = project_row {
                let columns: Vec<_> = fields.iter().copied().zip(looks.iter().copied()).collect();
                project_summary(ui, &self.session.project, &d, &columns, &earned, &chart);
                ui.end_row();
            }
            let outline = Outline::of(&self.session.project);
            let path = self.path_of().and_then(|id| self.session.task_path(id));
            let overallocated = self.session.usage().map(|u| u.overallocated_tasks()).unwrap_or_default();
            // The ID column is the row number; commands get Unique IDs.
            let gutter = if (0..ids.len()).any(|i| outline.is_summary(i)) { FOLD_W } else { 0.0 };
            let collapsed = self.session.project.arrangement.collapsed.clone();
            let grouped = !self.session.project.arrangement.group.is_empty();
            if let Some((field, heading)) = fit
                && let Some(k) = fields.iter().position(|f| *f == field)
            {
                // What is left of each cell's text: an indented name's fold button, or a mark.
                let lead = |row: usize| match field {
                    Field::Name if grouped => gutter,
                    Field::Name => outline.level(row).saturating_sub(1).min(20) as f32 * INDENT_W + gutter,
                    Field::Custom(_) => indicator::MARK_W,
                    _ => 0.0,
                };
                let whole = project_row.map(|d| (0.0, project_text(&self.session.project, &d, field, earned.get(k).map_or("", String::as_str))));
                let rows = shown.tasks().zip(&cells).filter_map(|(row, c)| Some((lead(row), c.get(k)?.0.as_str())));
                // A heading's title may be cut short.
                let heads = heads.iter().filter(|_| field != Field::Name).filter_map(|c| Some((0.0, c.get(k)?.as_str())));
                let width = fitting(ui, &heading, rows.chain(whole.iter().map(|(lead, text)| (*lead, text.as_str()))).chain(heads));
                arrange = Some(("view.setColumnLook", json!({"column": field.heading(), "width": width as u32})));
            }
            let (mut cells, mut heads) = (cells.into_iter(), heads.into_iter());
            let mut ends: std::collections::HashMap<TaskId, Ends> = std::collections::HashMap::new();
            let mut tops: Vec<(TaskId, egui::Rect)> = Vec::new();
            for r in &shown.rows {
                let i = match r {
                    ShownRow::Task(i) => *i,
                    ShownRow::Group { level, title, .. } => {
                        let columns: Vec<_> = fields.iter().copied().zip(looks.iter().copied()).collect();
                        group_heading(ui, &dates::heading(title), *level, &columns, &heads.next().unwrap_or_default());
                        continue;
                    }
                };
                let row_cells = cells.next().unwrap_or_default();
                let Some(id) = ids.get(i).copied() else { continue };
                let dates = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id).copied());
                let summary = outline.is_summary(i);
                let deadline = self.session.project.task(id).ok().and_then(|t| t.deadline);
                let row_id = i.saturating_add(1).to_string();
                // Laid out as the other cells are, so the row number sits on their baseline.
                let r = ui
                    .horizontal(|ui| {
                        let (rect, r) = ui.allocate_exact_size(Vec2::new(ID_W, ROW_H), Sense::click_and_drag());
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &row_id, egui::TextStyle::Body.resolve(ui.style()), t.text);
                        r
                    })
                    .inner;
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &row_id));
                self.take_click(ui, &r, id, None);
                self.hold_row(&r, id);
                tops.push((id, r.rect));
                if self.reveal == Some(id) {
                    self.reveal = None;
                    // Down or up only, as far as it takes.
                    let across = ui.clip_rect().x_range();
                    ui.scroll_to_rect(egui::Rect::from_x_y_ranges(across, r.rect.y_range()).expand2(Vec2::new(0.0, ROW_H)), None);
                }
                indicator(ui, dates, overallocated.contains(&id));
                let p = &self.session.project;
                if let Some(c) = p.task(id).ok().and_then(|task| p.highlight(task, dates.as_ref(), summary)) {
                    // All along the table: an indented name leaves no gap.
                    let gap = ui.spacing().item_spacing;
                    let wide: f32 = looks.iter().map(|(w, _)| w + gap.x).sum();
                    let from = ui.cursor().left() - gap.x / 2.0;
                    let rect = egui::Rect::from_x_y_ranges(from..=from + wide, r.rect.y_range().expand(gap.y / 2.0));
                    ui.painter().rect_filled(rect, 0.0, indicator::fill(&t, c).gamma_multiply(0.25));
                }
                let indent = if grouped { 0.0 } else { (outline.level(i).saturating_sub(1).min(20) as f32) * INDENT_W };
                for (k, (&field, &(width, align))) in fields.iter().zip(&looks).enumerate() {
                    let name = field == Field::Name;
                    let mark = match field {
                        Field::Custom(f) => self.session.schedule.as_ref().ok().and_then(|s| s.fields.as_ref()?.marks.get(&(i, f)).copied()),
                        _ => None,
                    };
                    // A narrow column keeps its width: the indent gives way.
                    let indent = indent.min((width - gutter - 4.0).max(0.0));
                    let lead = if name { indent + gutter } else { mark.map_or(0.0, |_| indicator::MARK_W) };
                    let (shown, editable) = row_cells.get(k).cloned().unwrap_or_default();
                    let inner = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if let Some((m, colour)) = mark {
                            indicator::mark(ui, m, colour);
                        }
                        if name && gutter > 0.0 {
                            ui.add_space(indent);
                            if fold_button(ui, summary && !grouped, collapsed.contains(&id), &shown) {
                                let key = if collapsed.contains(&id) { "expand" } else { "collapse" };
                                arrange = Some(("view.setOutline", json!({key: [id.0]})));
                            }
                        }
                        self.cell(ui, id, field, &shown, (width - lead).max(4.0), align, editable)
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
                let drawn = gantt_bar(
                    ui,
                    &chart,
                    &RowBar {
                        dates,
                        shape,
                        deadline,
                        name: self.session.project.task(id).map_or("", |t| t.name.as_str()),
                        names: &names,
                        colour: self.session.project.task(id).ok().and_then(|t| {
                            t.details.bar_colour.or((t.is_external() && !t.is_inserted()).then_some(projectcraft_engine::model::MarkColour::Grey))
                        }),
                        path: self.path_colour(&Tokens::get(ui.ctx()), path.as_deref(), id),
                        hidden: self.session.project.task(id).is_ok_and(|t| t.details.hide_bar),
                        buffer: self.session.buffers().get(&id).map(|b| b.zone),
                        baseline: baselines.get(i).copied().flatten(),
                        first_baselines: match self.session.project.task(id) {
                            Ok(t) if self.view == View::MultipleBaselines => {
                                [0, 1, 2].map(|slot| t.baselines.iter().find(|b| b.slot == slot).map(|b| (b.start, b.finish)))
                            }
                            _ => [None; 3],
                        },
                        parts: parts.get(&id).map_or(&[], Vec::as_slice),
                        rolled: match &self.session.schedule {
                            Ok(s) if summary => self.session.project.rolled_up_bars(&outline, i, s),
                            _ => Vec::new(),
                        },
                    },
                );
                if let Some(e) = drawn {
                    self.hold_bar(ui, id, e, shape);
                    ends.insert(id, e);
                }
                ui.end_row();
            }
            self.pull_rows(ui, &tops);
            self.empty_row(ui, &fields, &looks, &chart);
            // The links last, when every bar has its place.
            if chart.format.links && !sheet_only {
                let (clip, line) = (ui.clip_rect().y_range(), Tokens::get(ui.ctx()).text_dim);
                for (task, to) in self.session.project.tasks.iter().filter_map(|t| Some((t, *ends.get(&t.id)?))) {
                    for l in &task.preds {
                        let Some(from) = ends.get(&l.pred).copied() else { continue };
                        // Both ends above the view, or both below it: nothing to see.
                        if from.y.max(to.y) >= clip.min && from.y.min(to.y) <= clip.max {
                            link_line(ui.painter(), from, to, l.kind, line);
                        }
                    }
                }
            }
            self.pull_bar(ui, &chart, &ends);
        });
        self.task_menu(ui);
        for (id, field, text) in edits {
            self.commit(id, field, text);
        }
        if let Some((cmd, v)) = arrange {
            self.run(cmd, v);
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
            if let Some(from) = self.painter.take() {
                self.run("task.copyFormat", json!({"from": from.0, "ids": [id.0]}));
            }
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
        if r.secondary_clicked() {
            self.ask_menu(ui, id);
        }
        if r.clicked() || r.double_clicked() {
            self.clicked = Some((id, field, ui.input(|i| i.modifiers), r.double_clicked()));
        }
    }

    /// Whether the task is manually scheduled.
    fn is_manual(&self, id: TaskId) -> bool {
        self.session.project.task(id).is_ok_and(|t| t.manual.is_some())
    }

    /// Whether the task is inactive: kept, but not counted.
    fn is_inactive(&self, id: TaskId) -> bool {
        self.session.schedule.as_ref().is_ok_and(|s| s.tasks.get(&id).is_some_and(|d| d.inactive))
    }

    /// A cell: its text, outlined when it has the focus; an editor while it's being edited, which
    /// returns the new text once when editing ends (Escape cancels).
    #[allow(clippy::too_many_arguments)]
    fn cell(&mut self, ui: &mut egui::Ui, id: TaskId, field: Field, value: &str, width: f32, align: Align, editable: bool) -> Option<String> {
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
        let inactive = self.is_inactive(id);
        let p = &self.session.project;
        // Looked up only when a kind has a colour: this is done for every cell.
        let summary = (p.gantt.text_colours != Default::default() || !p.gantt.text_fonts.is_default()) && p.is_summary(id);
        let dates = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id));
        let own = p.task(id).ok().and_then(|task| p.text_colour(task, dates, summary));
        let style = p.task(id).map(|task| p.text_font(task, dates, summary)).unwrap_or_default();
        let other = p.task(id).ok().and_then(|task| task.details.external.as_ref()).map(|x| x.plan.clone());
        let colour = match own {
            _ if inactive || other.is_some() => t.text_dim,
            // The baseline's grey is too faint to read as text.
            Some(projectcraft_engine::model::MarkColour::Grey) => t.text_dim,
            Some(c) => indicator::fill(&t, c),
            None if editable => t.text,
            None => t.text_dim,
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
        // Amounts sit on the right, so their digits line up.
        let painter = ui.painter().with_clip_rect(rect);
        let (at, side) = beside(rect, align);
        // An amount cut short would read as another.
        let cut = field.amount() && too_wide(ui, value, &font, width);
        // With no room for its words, a mode is an icon.
        let sign = field == Field::Mode && !value.is_empty() && too_wide(ui, value, &font, width);
        if sign {
            let place = egui::Rect::from_center_size(rect.center(), Vec2::splat(16.0));
            icons::paint(&painter, place, if self.is_manual(id) { icons::MANUAL } else { icons::AUTO }, Stroke::new(1.3, colour));
        }
        let value = if cut { "###" } else { value };
        let drawn = bar_styles::write(&painter, at, side, if sign { "" } else { value }, font, colour, style);
        if inactive && !value.is_empty() {
            painter.hline(drawn.x_range(), drawn.center().y, Stroke::new(1.0, colour));
        }
        if self.sel.cursor == Some(id) && self.field == field {
            ui.painter().rect_stroke(rect.shrink(1.0), 2.0, Stroke::new(1.5, t.accent), egui::StrokeKind::Inside);
        }
        // The words its icon stands for, over whatever else there is to say.
        let r = if sign { r.on_hover_text(value) } else { r };
        let r = match field {
            _ if other.is_some() => r.on_hover_text(i18n::fmt(tl!("A task of {file}: change it there"), &[("file", &other.unwrap_or_default())])),
            Field::Work => r.on_hover_text(assign::work_lines(&self.session.project, id)),
            Field::Cost => r.on_hover_text(assign::cost_lines(&self.session.project, self.session.schedule.as_ref().ok(), id)),
            Field::Type | Field::EffortDriven if !editable => {
                r.on_hover_text(tl!("A summary task is scheduled as Fixed Duration and is never effort-driven"))
            }
            Field::Mode if !editable => r.on_hover_text(tl!("A summary task's dates come from its subtasks")),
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

/// The widest a column is.
const MOST_W: f32 = projectcraft_engine::model::ColumnLook::MAX_WIDTH as f32;

/// Where text is in a cell, and which part of it is there.
fn beside(rect: egui::Rect, align: Align) -> (egui::Pos2, egui::Align2) {
    match align {
        Align::Left => (rect.left_center() + Vec2::new(4.0, 0.0), egui::Align2::LEFT_CENTER),
        Align::Centre => (rect.center(), egui::Align2::CENTER_CENTER),
        Align::Right => (rect.right_center() - Vec2::new(4.0, 0.0), egui::Align2::RIGHT_CENTER),
    }
}

/// Whether a cell of `width` has no room for `text`.
fn too_wide(ui: &egui::Ui, text: &str, font: &egui::FontId, width: f32) -> bool {
    // No letter is wider than the font is high: most cells need no measuring.
    let most = font.size * text.chars().count() as f32;
    most > width - 6.0 && ui.painter().layout_no_wrap(text.to_owned(), font.clone(), theme::Colour::PLACEHOLDER).size().x > width - 6.0
}

/// The width that shows a column's heading and every cell whole; each cell with what is left of it.
fn fitting<'a>(ui: &egui::Ui, heading: &str, cells: impl Iterator<Item = (f32, &'a str)>) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let wide = |text: &str| ui.painter().layout_no_wrap(text.chars().take(400).collect(), font.clone(), theme::Colour::PLACEHOLDER).size().x;
    let widest = cells.fold(wide(heading), |most, (lead, text)| {
        // No letter is near twice as wide as the font is high: most of 100,000 rows need no measuring.
        let bound = lead + 2.0 * font.size * text.chars().count() as f32;
        if bound > most { most.max(lead + wide(text)) } else { most }
    });
    (widest + 10.0).ceil().clamp(f32::from(projectcraft_engine::model::ColumnLook::MIN_WIDTH), MOST_W)
}

/// What was done to the edge of a heading.
enum Resized {
    To(u32),
    Fit,
}

/// The right edge of a heading: dragged for the column's width, double-clicked for the one that fits.
fn resize<K: Copy + PartialEq>(ui: &egui::Ui, heading: egui::Rect, column: K, id: &str, name: &str, drag: &mut Option<(K, f32)>) -> Option<Resized> {
    let edge = egui::Rect::from_x_y_ranges(heading.right() - 3.0..=heading.right() + 4.0, heading.y_range());
    let r = ui.interact(edge, ui.scope_id().with(("width", id)), Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, i18n::fmt(tl!("Width of {column}"), &[("column", name)])));
    if r.hovered() || r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        ui.painter().vline(heading.right(), heading.y_range(), Stroke::new(1.5, Tokens::get(ui.ctx()).accent));
    }
    if r.double_clicked() {
        *drag = None;
        return Some(Resized::Fit);
    }
    let least = f32::from(projectcraft_engine::model::ColumnLook::MIN_WIDTH);
    if r.dragged()
        && let Some(at) = r.interact_pointer_pos()
    {
        *drag = Some((column, (at.x - heading.left()).clamp(least, MOST_W)));
    }
    // Kept as one step when it is let go.
    let (_, w) = drag.take_if(|(c, _)| *c == column && r.drag_stopped())?;
    Some(Resized::To(w.round() as u32))
}

impl App {
    /// A column's width, while its edge is dragged too, and the side its text is on.
    fn look_of(&self, field: Field) -> (f32, Align) {
        let look = self.session.project.column_looks.get(field.heading()).copied().unwrap_or_default();
        let width = self.column_drag.filter(|(f, _)| *f == field).map(|(_, w)| w).or(look.width.map(f32::from));
        // Amounts sit on the right, so their digits line up.
        let usual = if field.amount() { Align::Right } else { Align::Left };
        (width.unwrap_or(field.column().1), look.align.unwrap_or(usual))
    }

    fn resize(&mut self, ui: &egui::Ui, heading: egui::Rect, field: Field, name: &str) -> Option<Resized> {
        resize(ui, heading, field, field.heading(), name, &mut self.column_drag)
    }
}

/// The width of a summary's fold button, before every task's name when the plan has summaries.
const FOLD_W: f32 = 14.0;

/// A summary's button to hide or show its subtasks, or its room beside another task; whether it
/// was clicked.
fn fold_button(ui: &mut egui::Ui, summary: bool, folded: bool, name: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(FOLD_W, ROW_H), if summary { Sense::click() } else { Sense::hover() });
    if !summary {
        return false;
    }
    let label = format!("{} {name}", if folded { tl!("Show subtasks of") } else { tl!("Hide subtasks of") });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
    let t = Tokens::get(ui.ctx());
    let c = rect.center();
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let shape = if folded { vec![at(-2.5, -4.0), at(3.0, 0.0), at(-2.5, 4.0)] } else { vec![at(-4.0, -2.5), at(4.0, -2.5), at(0.0, 3.0)] };
    ui.painter().add(egui::Shape::convex_polygon(shape, if r.hovered() { t.accent } else { t.text_dim }, Stroke::NONE));
    r.clicked()
}

/// The cells of each group's heading, top to bottom: what its tasks add up to, empty where nothing does.
fn heading_cells(
    g: &projectcraft_engine::model::GroupTotals,
    p: &Project,
    shown: &projectcraft_engine::model::ShownRows,
    fields: &[Field],
    earned: Option<&projectcraft_engine::model::EarnedValues>,
) -> Vec<Vec<String>> {
    let earned = earned.map(|known| g.earned(known));
    let sheet = SheetText::new(g.project(), Some(g.schedule())).with_earned(earned.as_ref());
    let totalled: Vec<bool> = fields
        .iter()
        .map(|f| match f {
            Field::Earned(_) => true,
            _ => SheetColumn::from_name(f.heading()).is_some_and(|c| c.is_totalled(p)),
        })
        .collect();
    let cell = |line: usize, (f, on): (&Field, &bool)| {
        if *on && g.dates(line).is_some() { shown_cell(&sheet, g.project(), Some(g.schedule()), line, *f).0 } else { String::new() }
    };
    let heads = shown.rows.iter().enumerate().filter(|(_, r)| matches!(r, ShownRow::Group { .. }));
    heads.map(|(line, _)| fields.iter().zip(&totalled).map(|f| cell(line, f)).collect()).collect()
}

/// A group's heading: its title in the name column and its totals in the others, none of them typed here.
fn group_heading(ui: &mut egui::Ui, title: &str, level: usize, columns: &[(Field, (f32, Align))], cells: &[String]) {
    ui.label("");
    ui.label("");
    let font = egui::TextStyle::Body.resolve(ui.style());
    let colour = ui.visuals().strong_text_color();
    // With no totals beside it, the title may run on.
    let alone = cells.iter().all(String::is_empty);
    for (k, &(field, (width, align))) in columns.iter().enumerate() {
        let (rect, r) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
        if field == Field::Name {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, title));
            let lead = ((level as f32) * INDENT_W).min((width - 4.0).max(0.0));
            let wrap = if alone { egui::TextWrapMode::Extend } else { egui::TextWrapMode::Truncate };
            let galley = egui::WidgetText::from(RichText::new(title).strong()).into_galley(ui, Some(wrap), width - lead, egui::TextStyle::Body);
            let cut = galley.elided;
            ui.painter().galley(rect.left_center() + Vec2::new(lead, -galley.size().y / 2.0), galley, colour);
            if cut {
                r.on_hover_text(title);
            }
            continue;
        }
        let text = cells.get(k).map_or("", String::as_str);
        if text.is_empty() {
            continue;
        }
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
        let (at, side) = beside(rect, align);
        let text = if field.amount() && too_wide(ui, text, &font, width) { "###" } else { text };
        ui.painter().with_clip_rect(rect).text(at, side, text, font.clone(), colour);
        r.on_hover_text(tl!("Worked out from the tasks in the group"));
    }
    // The chart.
    ui.label("");
    ui.end_row();
}

/// A cell of the project summary task's row; `earned` is its earned value or other figure.
fn project_text(p: &Project, d: &projectcraft_engine::model::TaskDates, f: Field, earned: &str) -> String {
    let text = if matches!(f, Field::Earned(_) | Field::Figure(_)) { earned.to_owned() } else { tracking::project_cell(p, d, f) };
    if f.is_date() { dates::restyle(text) } else { text }
}

/// The project summary task's row: the project's name, dates and totals, none of them typed here.
fn project_summary(
    ui: &mut egui::Ui,
    p: &Project,
    d: &projectcraft_engine::model::TaskDates,
    columns: &[(Field, (f32, Align))],
    earned: &[String],
    chart: &Chart,
) {
    let t = Tokens::get(ui.ctx());
    let mut label = |width: f32, text: &str, align: Align, amount: bool| {
        let (rect, r) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
        let (at, side) = beside(rect, align);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let text = if amount && too_wide(ui, text, &font, width) { "###" } else { text };
        ui.painter().with_clip_rect(rect).text(at, side, text, font, t.text);
        r.on_hover_text(tl!("The whole project, worked out from its tasks"));
    };
    label(ID_W, "0", Align::Centre, false);
    label(IND_W, "", Align::Centre, false);
    for (&(f, (width, align)), earned) in columns.iter().zip(earned) {
        label(width, &project_text(p, d, f, earned), align, f.amount());
    }
    let bar = RowBar {
        path: None,
        dates: Some(*d),
        shape: Bar::Summary,
        deadline: None,
        name: &p.name,
        names: "",
        colour: None,
        hidden: false,
        buffer: None,
        baseline: None,
        first_baselines: [None; 3],
        parts: &[],
        rolled: Vec::new(),
    };
    gantt_bar(ui, chart, &bar);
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
        tips.push(tl!("Constraint conflict: a link can't be honoured, so this task keeps its constraint date (or the dates typed on it)."));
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

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Bar {
    #[default]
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
    /// Where today begins.
    today_x: Option<f32>,
    /// The Tracking Gantt: each bar over its Baseline, progress filled, % complete beside it.
    tracking: bool,
    format: GanttFormat,
    status: Option<Date>,
}

/// Where a row's bar is drawn, for the links to and from it.
#[derive(Clone, Copy)]
struct Ends {
    x0: f32,
    x1: f32,
    y: f32,
    /// Where its progress ends.
    done: f32,
}

/// One row's bar: its dates, shape, deadline, resource names and Baseline (start, finish).
#[derive(Default)]
struct RowBar<'a> {
    dates: Option<projectcraft_engine::model::TaskDates>,
    shape: Bar,
    deadline: Option<Date>,
    name: &'a str,
    names: &'a str,
    baseline: Option<(Moment, Moment)>,
    /// Baseline, Baseline 1 and Baseline 2, each a strip under the bar: on Multiple Baselines Gantt.
    first_baselines: [Option<(Moment, Moment)>; 3],
    /// Its own colour, over any other.
    colour: Option<projectcraft_engine::model::MarkColour>,
    /// Its colour on the selected task's path, over that.
    path: Option<theme::Colour>,
    /// Left out, with its links.
    hidden: bool,
    /// The zone of a critical chain's buffer.
    buffer: Option<projectcraft_engine::model::Zone>,
    /// A split task's stretches; empty for a task worked straight through.
    parts: &'a [(Moment, Moment)],
    /// The tasks below a folded summary, to draw on its bar.
    rolled: Vec<(usize, &'a projectcraft_engine::model::TaskDates)>,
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
fn gantt_bar(ui: &mut egui::Ui, chart: &Chart, row: &RowBar) -> Option<Ends> {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(chart.w, ROW_H), Sense::hover());
    if chart.w <= 0.0 {
        return None;
    }
    // Through the gaps between rows too, so the shading and the status line run top to bottom unbroken.
    let full = rect.expand2(Vec2::new(0.0, ui.spacing().item_spacing.y / 2.0));
    if chart.format.shade_days_off {
        timescale::shade(ui, full, chart.scale, chart.calendar);
    }
    let t = Tokens::get(ui.ctx());
    if chart.format.row_lines {
        ui.painter().hline(full.x_range(), full.bottom(), Stroke::new(1.0, t.border));
    }
    let kinds = chart.format.colours;
    let styled = |c: Option<projectcraft_engine::model::MarkColour>, usual| c.map_or(usual, |c| indicator::fill(&t, c));
    let baseline = styled(kinds.baseline, t.bar_baseline);
    let p = ui.painter();
    // Behind the bars and their text, so both stay readable where it crosses them.
    if let Some(x) = chart.today_x {
        // Dashes, to tell it from the status date's line.
        let line = [egui::pos2(rect.left() + x, full.top()), egui::pos2(rect.left() + x, full.bottom())];
        p.extend(egui::Shape::dashed_line(&line, Stroke::new(1.0, t.text_dim), 3.0, 3.0));
    }
    if let Some(x) = chart.status_x {
        p.vline(rect.left() + x, full.y_range(), Stroke::new(1.5, t.status_date));
    }
    let d = row.dates.filter(|_| !row.hidden)?;
    // Calendar days, so weekends show as gaps; within a day, at the moment's share of its working
    // time (see `timescale::moment_x`). Kept within the chart, whatever a file's dates.
    let x = |m: Moment| rect.left() + timescale::moment_x(chart.scale, chart.calendar, m).clamp(0.0, chart.w);
    let (x0, x1) = (x(d.start_at), x(d.finish_at));
    // At least 2 points wide, so a task of minutes still shows at the coarsest zoom.
    let x1 = if row.shape == Bar::Milestone { x0 } else { x1.max(x0 + 2.0) };
    // Progress fills to the complete-through moment, so a done part crossing a weekend ends
    // where the work really got to.
    let done = d.complete_through.map_or(x0, |m| x(m).clamp(x0, x1));
    let late = chart.format.late && row.shape == Bar::Task && chart.status.is_some_and(|s| d.is_late(s));
    let own = row.path.or(row.colour.map(|c| indicator::fill(&t, c)));
    let summary = own.unwrap_or(styled(kinds.summary, t.bar_summary));
    let colour = match own {
        Some(c) => c,
        None if row.shape == Bar::Milestone && kinds.milestone.is_some() => styled(kinds.milestone, t.bar),
        None if late => styled(kinds.late, t.warning),
        None if d.critical && chart.format.critical => styled(kinds.critical, t.bar_critical),
        None => styled(kinds.task, t.bar),
    };
    // A split task's bar in pieces; any other's whole.
    let parts: Vec<(f32, f32)> =
        if row.parts.is_empty() { vec![(x0, x1)] } else { row.parts.iter().map(|(a, b)| (x(*a), x(*b).max(x(*a) + 1.0))).collect() };
    let base = row.baseline.map(|(s, f)| (x(s), x(f).max(x(s) + 2.0)));
    let top = rect.top();
    if chart.format.slack && !d.inactive && d.slack > 0 && row.shape != Bar::Summary {
        let end = (rect.left() + timescale::end_of_day_x(chart.scale, d.late_finish, chart.w).unwrap_or(chart.w)).max(x1);
        let y = if chart.tracking { top + 7.0 } else { rect.center().y };
        p.hline(x1..=end, y, Stroke::new(1.5, t.text_dim));
        p.vline(end, egui::Rangef::new(y - 3.0, y + 3.0), Stroke::new(1.5, t.text_dim));
    }
    if let Some((b0, _)) = base.filter(|(b0, _)| chart.format.slippage && !chart.tracking && *b0 != x0) {
        p.hline(b0.min(x0)..=b0.max(x0), rect.center().y, Stroke::new(1.5, baseline));
    }
    if let Some((b0, b1)) = base.filter(|_| chart.format.baseline && !chart.tracking) {
        p.rect_filled(egui::Rect::from_x_y_ranges(b0..=b1, rect.bottom() - 4.0..=rect.bottom() - 1.0), 0.0, baseline);
    }
    use projectcraft_engine::model::MarkColour;
    let marks = [None, Some(MarkColour::Green), Some(MarkColour::Amber)];
    for ((times, mark), y) in row.first_baselines.iter().zip(marks).zip([top + 12.0, top + 15.0, top + 18.0]) {
        if let Some((s, f)) = times {
            let (from, to) = (x(*s), x(*f).max(x(*s) + 3.0));
            p.rect_filled(egui::Rect::from_x_y_ranges(from..=to, y..=y + 2.0), 0.0, styled(mark, baseline));
        }
    }
    match (row.shape, chart.tracking) {
        // An inactive task: an outline, no progress.
        (Bar::Summary, _) if d.inactive => summary_bar(p, x0, x1.max(x0 + 1.0), top + 7.0, 5.0, t.text_dim),
        (Bar::Milestone, _) if d.inactive => diamond(p, egui::pos2(x0, rect.center().y), ROW_H * 0.3, t.surface, Stroke::new(1.0, t.text_dim)),
        (Bar::Task, _) if d.inactive => {
            let bar = egui::Rect::from_x_y_ranges(x0..=x1, top + 5.0..=rect.bottom() - 5.0);
            p.rect_stroke(bar, 2.0, Stroke::new(1.0, t.text_dim), egui::StrokeKind::Inside);
        }
        (Bar::Task, _) if row.buffer.is_some() => {
            if let Some((b0, b1)) = base.filter(|_| chart.tracking) {
                p.rect_filled(egui::Rect::from_x_y_ranges(b0..=b1, top + 12.0..=top + 18.0), 1.0, baseline);
            }
            let (y0, y1) = if chart.tracking { (top + 3.0, top + 11.0) } else { (top + 5.0, rect.bottom() - 5.0) };
            let zone = row.buffer.unwrap_or(projectcraft_engine::model::Zone::Green);
            critical_chain::buffer_bar(p, &t, egui::Rect::from_x_y_ranges(x0..=x1, y0..=y1), zone);
        }
        (Bar::Summary, false) => summary_bar(p, x0, x1.max(x0 + 1.0), top + 7.0, 5.0, summary),
        (Bar::Milestone, false) => diamond(p, egui::pos2(x0, rect.center().y), ROW_H * 0.3, colour, Stroke::NONE),
        (Bar::Task, false) => {
            let y = egui::Rangef::new(top + 5.0, rect.bottom() - 5.0);
            for &(a, b) in &parts {
                p.rect_filled(egui::Rect::from_x_y_ranges(a..=b, y), 2.0, colour);
                if done > a {
                    let c = y.center();
                    p.rect_filled(egui::Rect::from_x_y_ranges(a..=done.min(b), c - 1.5..=c + 1.5), 0.0, t.bar_progress);
                }
            }
            gaps(p, &parts, y.center(), colour);
        }
        (Bar::Summary, true) => {
            if let Some((b0, b1)) = base {
                p.rect_filled(egui::Rect::from_x_y_ranges(b0..=b1, top + 14.0..=top + 18.0), 0.0, baseline);
            }
            summary_bar(p, x0, x1.max(x0 + 1.0), top + 3.0, 5.0, summary);
        }
        (Bar::Milestone, true) => {
            if let Some((b0, _)) = base {
                diamond(p, egui::pos2(b0, top + 15.0), 5.0, baseline, Stroke::new(1.0, t.surface));
            }
            diamond(p, egui::pos2(x0, top + 8.0), 6.0, colour, Stroke::new(1.0, t.surface));
        }
        (Bar::Task, true) => {
            if let Some((b0, b1)) = base {
                p.rect_filled(egui::Rect::from_x_y_ranges(b0..=b1, top + 12.0..=top + 18.0), 1.0, baseline);
            }
            let bar = egui::Rect::from_x_y_ranges(x0..=x1, top + 3.0..=top + 11.0);
            for &(a, b) in &parts {
                let bar = egui::Rect::from_x_y_ranges(a..=b, bar.y_range());
                p.rect_filled(bar, 1.0, colour.linear_multiply(0.35));
                if done > a {
                    p.rect_filled(egui::Rect::from_x_y_ranges(a..=done.min(b), bar.y_range()), 1.0, colour);
                }
                p.rect_stroke(bar, 1.0, Stroke::new(1.0, colour), egui::StrokeKind::Inside);
            }
            gaps(p, &parts, bar.center().y, colour);
        }
    }
    let bar_y = if chart.tracking { top + 5.5 } else { top + 9.5 };
    for (_, d) in &row.rolled {
        let own = if d.critical && chart.format.critical { styled(kinds.critical, t.bar_critical) } else { styled(kinds.task, t.bar) };
        let (from, to) = (x(d.start_at), x(d.finish_at));
        if d.milestone {
            diamond(p, egui::pos2(from, bar_y), 5.0, own, Stroke::new(1.0, t.surface));
        } else {
            p.rect_filled(egui::Rect::from_x_y_ranges(from..=to.max(from + 1.5), bar_y - 3.5..=bar_y + 3.5), 1.0, own);
        }
    }
    // A manually scheduled task: a square bracket at each end of its bar.
    if d.driver == projectcraft_engine::model::Driver::Manual && !d.inactive && row.shape == Bar::Task {
        let y = if chart.tracking { top + 3.0..=top + 11.0 } else { top + 5.0..=rect.bottom() - 5.0 };
        for (at, inward) in [(x0, 3.0), (x1, -3.0)] {
            let y = egui::Rangef::new(y.start() - 2.0, y.end() + 2.0);
            p.vline(at, y, Stroke::new(1.5, t.text));
            for edge in [y.min, y.max] {
                p.hline(egui::Rangef::new(at.min(at + inward), at.max(at + inward)), edge, Stroke::new(1.5, t.text));
            }
        }
    }
    let label = match chart.format.text {
        BarText::ResourceNames | BarText::PercentComplete if chart.tracking => format!("{}%", d.percent_complete),
        BarText::ResourceNames => row.names.to_owned(),
        BarText::PercentComplete => format!("{}%", d.percent_complete),
        BarText::Name => row.name.to_owned(),
        BarText::Dates => dates::span(d.start, d.finish),
        BarText::None => String::new(),
    };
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
    Some(Ends { x0, x1, done, y: if chart.tracking { top + 7.0 } else { rect.center().y } })
}

/// A link's line between two bars, from the end of the first its kind leaves by to the end of the
/// second it arrives at, with an arrow head there: straight down on to the bar when there is
/// room, else round by the gap between the rows.
fn link_line(p: &egui::Painter, from: Ends, to: Ends, kind: LinkKind, colour: theme::Colour) {
    let of = |e: Ends| (e.x0, e.x1, e.y);
    let (path, head) = projectcraft_engine::interchange::page::link_path(of(from), of(to), kind, ROW_H);
    let points = |list: &[(f32, f32)]| list.iter().map(|(x, y)| egui::pos2(*x, *y)).collect::<Vec<_>>();
    p.add(egui::Shape::line(points(&path), Stroke::new(1.0, colour)));
    p.add(egui::Shape::convex_polygon(points(&head), colour, Stroke::NONE));
}

/// A dotted line across each gap between a split task's pieces.
fn gaps(p: &egui::Painter, parts: &[(f32, f32)], y: f32, colour: theme::Colour) {
    for w in parts.windows(2) {
        if let [(_, a), (b, _)] = w {
            p.extend(egui::Shape::dashed_line(&[egui::pos2(*a, y), egui::pos2(*b, y)], Stroke::new(1.5, colour), 2.0, 3.0));
        }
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
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src")).unwrap() {
            let path = file.unwrap().path();
            let file = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.extension().is_none_or(|e| e != "rs") || file == "theme.rs" {
                continue;
            }
            let src = std::fs::read_to_string(&path).unwrap();
            let code = src.split("#[cfg(test)]").next().unwrap_or(&src);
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
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Sat").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.calendar.working, [true, true, true, true, true, true, false]);

        h.get_by_label("Exceptions").click();
        h.run_steps(2);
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
        h.get_by_label("Working Week").click();
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Mon").click();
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
        use projectcraft_engine::model::{CalendarOf, ResourceId};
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
        assert_eq!(h.state().working_time.as_ref().unwrap().shown, Some(CalendarOf::Resource(priya)));
        assert!(h.query_by_label("Only what differs from it is the resource's own.").is_some());
        // Fridays off for Priya alone.
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Fri").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_calendar(priya).unwrap().working, [true, true, true, true, false, false, false]);
        assert_eq!(h.state().session.project.calendar, project_calendar);
        // Saturdays too, though the project doesn't work them: worked, with no note saying otherwise.
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Sat").click();
        h.run_steps(3);
        assert_eq!(h.state().session.project.resource_calendar(priya).unwrap().working, [true, true, true, true, false, true, false]);
        assert!(h.query_by_label("Not worked: the project calendar doesn't work then").is_none());
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Sat").click();
        h.run_steps(3);
        // Leave on Tuesday 3 November: Agree the brief (Priya, 2 days from Monday) finishes Wednesday.
        let finish = |h: &Harness<'static, App>| h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].finish;
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 3).unwrap());
        h.get_by_label("Exceptions").click();
        h.run_steps(2);
        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-03");
        h.run_steps(2);
        h.get_by_label("Add Exception").click();
        h.run_steps(3);
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 4).unwrap());
        assert!(h.state().session.project.calendar.exceptions.is_empty(), "the project calendar has none");
        // Friday back to the project's times, and the leave removed.
        h.get_by_label("Working Week").click();
        h.run_steps(2);
        h.state_mut().working_time.as_mut().unwrap().day = 4;
        h.run_steps(3);
        h.get_by_label("Use Base Times").click();
        h.run_steps(3);
        h.get_by_label("Exceptions").click();
        h.run_steps(2);
        h.get_by_label("Remove").click();
        h.run_steps(3);
        assert!(h.state().session.project.resource(priya).unwrap().calendar.is_empty());
        assert_eq!(finish(&h), Date::from_ymd(2026, 11, 3).unwrap());
        // Undo, step by step, back to where it started; back on the project calendar, no Use
        // Base Times.
        while h.state().session.can_undo() {
            h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        }
        h.state_mut().working_time.as_mut().unwrap().shown = None;
        h.run_steps(3);
        assert!(h.query_by_label("Use Base Times").is_none());
    }

    /// New Calendar shows the calendar it made; an exception and a work week typed there are its
    /// own; Task Information puts a task on it, and it can't be deleted while used.
    #[test]
    fn a_new_calendar_takes_exceptions_and_work_weeks_and_a_task() {
        use egui_kittest::kittest::{NodeT, Queryable};
        use projectcraft_engine::model::CalendarId;
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.open_change_working_time();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        let click = |h: &mut Harness<'static, App>, label: &str| {
            h.query_all_by_label(label).last().unwrap().click();
            h.run_steps(3);
        };
        let typed = |h: &mut Harness<'static, App>, label: &str, text: &str| {
            let field =
                |h: &Harness<'static, App>| h.query_all_by_label(label).position(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput);
            let at = field(h).unwrap();
            h.query_all_by_label(label).nth(at).unwrap().focus();
            h.run_steps(1);
            h.query_all_by_label(label).nth(at).unwrap().type_text(text);
            h.run_steps(2);
        };
        click(&mut h, "New Calendar…");
        typed(&mut h, "Calendar name", "Site");
        click(&mut h, "Create");
        let site = h.state().session.project.calendars.first().map(|c| c.id).unwrap();
        assert_eq!(h.state().working_time.as_ref().unwrap().shown, Some(projectcraft_engine::model::CalendarOf::Base(site)));
        click(&mut h, "Exceptions");
        typed(&mut h, "Name", "Road closed");
        typed(&mut h, "Date", "2026-11-03");
        typed(&mut h, "Finish", "2026-11-04");
        click(&mut h, "Add Exception");
        click(&mut h, "Work Weeks");
        typed(&mut h, "Name", "Late start");
        typed(&mut h, "Start", "2026-11-09");
        typed(&mut h, "Finish", "2026-11-13");
        click(&mut h, "Monday");
        click(&mut h, "Non-working");
        click(&mut h, "Add Work Week");
        let rules = h.state().session.project.base_calendar(site).unwrap().rules().clone();
        assert_eq!((rules.exceptions()[0].name.as_str(), rules.exceptions()[0].finish), ("Road closed", Date::from_ymd(2026, 11, 4).unwrap()));
        assert_eq!(
            (rules.work_weeks()[0].name.as_str(), rules.work_weeks()[0].week[0].as_deref()),
            ("Late start", Some(&[][..])),
            "{}",
            h.state().status
        );
        click(&mut h, "2026-11-03: Exception day");
        assert!(h.query_by_label("Based on: Exception \"Road closed\" on calendar \"Site\"").is_some());
        click(&mut h, "Close");

        h.state_mut().sel.select_only(TaskId(1));
        h.state_mut().open_task_information();
        h.run_steps(3);
        click(&mut h, "Advanced");
        click(&mut h, "Calendar");
        click(&mut h, "Site");
        click(&mut h, "OK");
        let task = |h: &Harness<'static, App>| h.state().session.project.task(TaskId(1)).unwrap().clone();
        assert_eq!((task(&h).calendar, task(&h).ignore_resource_calendar), (Some(CalendarId(site.0)), false));
        // Two days from Monday 2 November, the 3rd and 4th closed.
        assert_eq!(h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].finish, Date::from_ymd(2026, 11, 5).unwrap());
        assert!(h.state_mut().session.run("calendar.delete", &json!({"calendar": site.0})).is_err());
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
        h.get_by_label("Exceptions").click();
        h.run_steps(2);
        h.get_by_label("Date").focus();
        h.run_steps(1);
        h.get_by_label("Date").type_text("2026-11-07");
        h.get_by_role_and_label(egui::accesskit::Role::RadioButton, "Working").click();
        h.run_steps(2);
        h.get_by_label("Hours").focus();
        h.run_steps(1);
        h.get_by_label("Hours").type_text("9:00-13:00");
        h.run_steps(2);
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
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(2);
        for label in ["View", "Resource Usage"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
        assert_eq!(h.state().view, View::ResourceUsage);
        assert!(h.query_by_label("Network cabling").is_some(), "Tom Okafor's assignment is listed");
        assert!(h.state().session.usage().unwrap().is_overallocated(projectcraft_engine::model::ResourceId(1)));
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::Minus);
        h.run_steps(2);
        assert_eq!(h.state().usage_day_w, timescale::zoom_out(resource_usage::day_w(timescale::Preset::Days)));
        assert_eq!(h.state().day_w, timescale::Preset::Days.day_w(), "the Gantt Chart's zoom is its own");
        h.get_by_label("View").click();
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Timescale").click();
        h.run_steps(3);
        h.get_by_label("Weeks").click();
        h.run_steps(3);
        assert_eq!(timescale::Preset::of(h.state().usage_day_w), timescale::Preset::Weeks);
        assert_eq!(h.state().session.project, before);
    }

    /// File, Dates Shown As: the sheet shows and takes dates that way, the plan is as it was, and the
    /// shell is told once.
    #[test]
    fn dates_are_shown_and_typed_as_chosen() {
        use egui_kittest::kittest::Queryable;
        let app = App::new(projectcraft_engine::sample(), None);
        let before = app.session.project.clone();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(2);
        for label in ["File", "Dates Shown As", "Mon 02/11/26"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
        assert_eq!(h.state().session.project, before);
        let format = projectcraft_engine::model::DateFormat::WeekdayDay;
        assert_eq!((h.state_mut().take_date_format_changed(), h.state_mut().take_date_format_changed()), (Some(format), None));
        assert!(h.query_by_label_contains("Start Mon 02/11/26 · Finish Fri 20/11/26").is_some());
        h.state().use_date_format();
        assert_eq!(h.state().cell_text(TaskId(1), Field::Start).as_deref(), Some("Mon 02/11/26"));
        for (text, deadline) in [("4/12/26", Some("2026-12-04")), ("2026-12-07", Some("2026-12-07")), ("soon", Some("2026-12-07")), ("", None)] {
            h.state_mut().commit(TaskId(2), Field::Deadline, text.to_owned());
            assert_eq!(h.state().session.project.tasks[1].deadline.map(|d| d.to_string()).as_deref(), deadline, "{text}");
        }
    }

    #[test]
    fn zoom_and_timescale_presets_are_view_state() {
        use egui_kittest::kittest::Queryable;
        let app = App::new(projectcraft_engine::sample(), None);
        let before = app.session.project.clone();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1600.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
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
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Timescale").click();
        h.run_steps(3);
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
        let mut h = Harness::builder().with_size(egui::vec2(1600.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(session, None));
        h.run_steps(3);
        h
    }

    /// The sample with more columns than it opens with.
    fn wide() -> Session {
        use projectcraft_engine::model::{Column, Columns};
        let mut s = projectcraft_engine::sample();
        s.project.columns = Columns::new(Column::IN_FILES);
        s
    }

    fn press(h: &mut Harness<App>, pos: egui::Pos2, button: egui::PointerButton, pressed: bool) {
        h.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }

    fn drag(h: &mut Harness<App>, from: egui::Pos2, to: egui::Pos2) {
        h.hover_at(from);
        h.run_steps(1);
        press(h, from, egui::PointerButton::Primary, true);
        for step in 1..=5 {
            h.event(egui::Event::PointerMoved(from + (to - from) * (step as f32 / 5.0)));
            h.run_steps(1);
        }
        press(h, to, egui::PointerButton::Primary, false);
        h.run_steps(3);
    }

    /// A bar's middle moves the task, its end changes the duration, its progress the % complete,
    /// and dropped on another it links them: each one step to undo.
    #[test]
    fn bars_are_dragged() {
        let mut h = sheet(projectcraft_engine::sample());
        let bar = |h: &Harness<App>, name: &str| h.get_by_label(&format!("Bar of {name}")).rect();
        let day = h.state().day_w;
        let start = |h: &Harness<App>, id: u32| h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(id)].start.to_string();
        let before = h.state().session.project.clone();
        // Monday to Thursday.
        let r = bar(&h, "Agree the brief");
        let middle = egui::pos2(r.left() + day, r.center().y);
        drag(&mut h, middle, middle + Vec2::new(3.0 * day, 0.0));
        assert_eq!(start(&h, 1), "2026-11-05", "{}", h.state().status);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().session.project, before);
        // On to a Saturday: the Monday after, back over it again.
        drag(&mut h, middle, middle + Vec2::new(5.0 * day, 0.0));
        assert_eq!(start(&h, 1), "2026-11-09");
        let r = bar(&h, "Agree the brief");
        let at = egui::pos2(r.left() + day, r.center().y);
        drag(&mut h, at, at - Vec2::new(4.0 * day, 0.0));
        assert_eq!(start(&h, 1), "2026-11-05");
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        // The end of a two-day bar, two days on.
        let end = egui::pos2(bar(&h, "Agree the brief").right() - 2.0, middle.y);
        drag(&mut h, end, end + Vec2::new(2.0 * day, 0.0));
        assert_eq!(h.state().session.project.tasks[0].duration, 4 * 480, "{}", h.state().status);
        // Never to before it starts.
        let end = egui::pos2(bar(&h, "Agree the brief").right() - 2.0, middle.y);
        drag(&mut h, end, end - Vec2::new(30.0 * day, 0.0));
        assert_eq!(h.state().session.project.tasks[0].duration, 480);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        // From part way through a day to the end of another: exact, whatever the hours.
        for (duration, minutes) in [("2h", 480), ("160m", 480)] {
            h.state_mut().run("task.setDuration", json!({"id": 1, "duration": duration}));
            h.run_steps(3);
            assert_eq!(
                h.state().session.project.duration_to(TaskId(1), "2026-11-02".parse().unwrap(), h.state().session.schedule.as_ref().unwrap()),
                Ok(minutes)
            );
        }
        h.state_mut().run("task.setDuration", json!({"id": 1, "duration": "2d"}));
        h.run_steps(3);
        // Its progress, from none to half.
        let r = bar(&h, "Agree the brief");
        let none = egui::pos2(r.left() + 1.0, r.center().y);
        drag(&mut h, none, none + Vec2::new((r.width() - 5.0) / 2.0, 0.0));
        let done = h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].percent_complete;
        assert!((45..=55).contains(&done), "{done}");
        // One bar on to another; on to nothing, nothing.
        let project = h.state().session.project.clone();
        let (from, to) = (bar(&h, "Order furniture").center(), bar(&h, "Network cabling").center());
        drag(&mut h, from, egui::pos2(to.x + 40.0 * day, to.y));
        assert_eq!(h.state().session.project, project);
        drag(&mut h, from, to);
        assert!(h.state().session.project.task(TaskId(5)).unwrap().preds.iter().any(|l| l.pred == TaskId(3)));
        // All done, its progress is still held inside the bar and its finish outside it.
        h.state_mut().run("task.setPercent", json!({"ids": [2], "percent": 100}));
        h.run_steps(3);
        let r = bar(&h, "Survey the new floor");
        // The bar's rectangle has the grip past its end.
        let end = egui::pos2(r.right() - 5.0, r.center().y);
        drag(&mut h, end - Vec2::new(2.0, 0.0), end - Vec2::new(day + 2.0, 0.0));
        let done = h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(2)].percent_complete;
        assert!((60..=70).contains(&done), "{done}");
        // Held by its finish alone, it is its finish that moves.
        h.state_mut().run("task.setMode", json!({"ids": [7], "manual": true}));
        h.state_mut().session.project.task_mut(TaskId(7)).unwrap().manual.as_mut().unwrap().start = None;
        h.state_mut().run("task.setPriority", json!({"id": 7, "priority": 501}));
        h.run_steps(3);
        let (was, r) = (start(&h, 7), bar(&h, "Move day"));
        let end = egui::pos2(r.right() - 2.0, r.center().y);
        drag(&mut h, end, end + Vec2::new(3.0 * day, 0.0));
        let d = h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(7)];
        assert_eq!((d.start.to_string(), d.finish.to_string()), (was, "2026-11-23".to_owned()), "{}", h.state().status);
        // Escape part way leaves it be.
        let project = h.state().session.project.clone();
        let from = bar(&h, "Order furniture").center();
        h.hover_at(from);
        press(&mut h, from, egui::PointerButton::Primary, true);
        h.event(egui::Event::PointerMoved(from + Vec2::new(3.0 * day, 0.0)));
        h.run_steps(1);
        h.key_press(Key::Escape);
        h.run_steps(1);
        press(&mut h, from + Vec2::new(3.0 * day, 0.0), egui::PointerButton::Primary, false);
        h.run_steps(2);
        assert_eq!(h.state().session.project, project);
    }

    /// A bar drawn under the last task is a new one on those working days, in one step to undo.
    #[test]
    fn a_new_task_is_drawn_on_the_chart() {
        let mut h = sheet(projectcraft_engine::sample());
        let day = h.state().day_w;
        let before = h.state().session.project.clone();
        // "Agree the brief" starts on Monday 2 November.
        let monday = h.get_by_label("Bar of Agree the brief").rect().left();
        let y = h.get_by_label("Drag to draw a new task").rect().top() + 10.0;
        let on = |days: f32| egui::pos2(monday + days * day, y);
        let drawn = |h: &Harness<App>| {
            let t = h.state().session.project.tasks.last().unwrap();
            let d = h.state().session.schedule.as_ref().unwrap().tasks[&t.id];
            (t.duration, d.start.to_string(), d.finish.to_string())
        };
        // Wednesday to the Saturday after next, and the same from right to left.
        for (from, to) in [(2.5, 12.5), (12.5, 2.5)] {
            drag(&mut h, on(from), on(to));
            assert_eq!(h.state().session.project.tasks.len(), before.tasks.len() + 1, "{}", h.state().status);
            assert_eq!(drawn(&h), (8 * 480, "2026-11-04".to_owned(), "2026-11-13".to_owned()));
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.run_steps(3);
            assert_eq!(h.state().session.project, before);
        }
        // On a weekend alone: the Monday after.
        drag(&mut h, on(5.2), on(6.2));
        assert_eq!(drawn(&h), (480, "2026-11-09".to_owned(), "2026-11-09".to_owned()));
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        // Escape part way: nothing.
        h.hover_at(on(2.5));
        press(&mut h, on(2.5), egui::PointerButton::Primary, true);
        h.event(egui::Event::PointerMoved(on(6.5)));
        h.run_steps(1);
        h.key_press(Key::Escape);
        h.run_steps(1);
        press(&mut h, on(6.5), egui::PointerButton::Primary, false);
        h.run_steps(2);
        assert_eq!(h.state().session.project, before);
    }

    /// The Resource Sheet's columns have widths of their own, dragged and double-clicked the same way.
    #[test]
    fn resource_columns_are_resized_by_their_edges() {
        let build = Harness::builder().with_step_dt(0.02).with_size(egui::vec2(1600.0, 900.0));
        let mut h = build.build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.state_mut().view = View::ResourceSheet;
        h.run_steps(3);
        let before = h.state().session.project.clone();
        let next = |h: &Harness<App>| h.get_by_label("Initials").rect().left();
        let was = next(&h);
        let edge = h.get_by_label("Width of Material").rect().center();
        drag(&mut h, edge, edge + Vec2::new(40.0, 0.0));
        assert!((next(&h) - was - 40.0).abs() < 6.0, "{was} {}", next(&h));
        assert!(h.state().session.project.resource_widths.contains_key("Material"));
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().session.project, before);
        h.state_mut().run("resource.rename", json!({"id": 1, "name": "A person with a name a good deal longer than its column"}));
        h.run_steps(60);
        let edge = h.get_by_label("Width of Resource Name").rect().center();
        for _ in 0..2 {
            h.event(egui::Event::PointerMoved(edge));
            press(&mut h, edge, egui::PointerButton::Primary, true);
            press(&mut h, edge, egui::PointerButton::Primary, false);
        }
        h.run_steps(3);
        let fitted = h.state().session.project.resource_widths["Resource Name"];
        assert!(fitted > 250, "{fitted} {}", h.state().status);
        h.state_mut().run("view.setResourceColumnWidth", json!({"column": "resource name"}));
        assert_eq!(h.state().session.project.resource_widths, before.resource_widths);
    }

    /// Rows dragged by their numbers go where they are let go, in one step to undo.
    #[test]
    fn rows_are_dragged_by_their_numbers() {
        let mut h = sheet(projectcraft_engine::sample());
        let ids = |h: &Harness<App>| h.state().session.project.tasks.iter().map(|t| t.id.0).collect::<Vec<_>>();
        // The row's number, level with its name.
        let at = |h: &Harness<App>, name: &str| egui::pos2(h.get_by_label("ID").rect().center().x, h.get_by_label(name).rect().center().y);
        let (from, to) = (at(&h, "Order furniture"), at(&h, "Agree the brief"));
        drag(&mut h, from, to - Vec2::new(0.0, 6.0));
        assert_eq!(ids(&h), [3, 1, 2, 4, 5, 6, 7, 8]);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        // Two together, under the last.
        let (one, two) = (at(&h, "Agree the brief"), at(&h, "Survey the new floor"));
        click(&mut h, "Agree the brief", Modifiers::NONE);
        click(&mut h, "Survey the new floor", Modifiers::SHIFT);
        let last = at(&h, "Settled in");
        drag(&mut h, one, last + Vec2::new(0.0, 8.0));
        assert_eq!(ids(&h), [3, 4, 5, 6, 7, 8, 1, 2]);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        // Let go where it was, an indented row keeps its level.
        h.state_mut().run("task.indent", json!({"ids": [3]}));
        h.run_steps(3);
        let (level, here) = (h.state().session.project.tasks[2].outline_level, at(&h, "Order furniture"));
        drag(&mut h, here, here + Vec2::new(8.0, 8.0));
        assert_eq!((h.state().session.project.tasks[2].outline_level, level), (2, 2));
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        click(&mut h, "Agree the brief", Modifiers::NONE);
        click(&mut h, "Survey the new floor", Modifiers::SHIFT);
        // On to themselves, nothing; sorted rows aren't in the plan's order.
        drag(&mut h, one, two);
        assert_eq!(ids(&h), [1, 2, 3, 4, 5, 6, 7, 8]);
        h.state_mut().run("view.setSort", json!({"by": [{"field": "Finish", "descending": true}]}));
        h.run_steps(3);
        let (from, to) = (at(&h, "Settled in"), at(&h, "Agree the brief"));
        drag(&mut h, from, to);
        assert_eq!(ids(&h), [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(h.state().status.contains("sorted"), "{}", h.state().status);
    }

    /// The status bar's tools: how new tasks are scheduled, the views, and the zoom.
    #[test]
    fn the_status_bar_has_the_mode_the_views_and_the_zoom() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "New Tasks: Auto Scheduled", Modifiers::NONE);
        click(&mut h, "Manually Scheduled: they stay at the dates you give them", Modifiers::NONE);
        assert!(h.state().session.project.options.manual);
        h.state_mut().run("task.add", json!({"name": "By hand"}));
        assert!(h.state().session.project.tasks.last().unwrap().manual.is_some());
        h.get_by_label("New Tasks: Manually Scheduled");
        let was = h.state().day_w;
        click(&mut h, "Widen the Days", Modifiers::NONE);
        assert!(h.state().day_w > was);
        click(&mut h, "Narrow the Days", Modifiers::NONE);
        assert_eq!(h.state().day_w, was);
        // Each task's own, in its column.
        h.state_mut().run("view.setColumns", json!({"columns": ["Task Mode", "Start"]}));
        let mode = |h: &Harness<App>, id| h.state().cell_text(TaskId(id), Field::Mode).unwrap();
        assert_eq!((mode(&h, 1), mode(&h, 9)), ("Auto Scheduled".to_owned(), "Manually Scheduled".to_owned()));
        h.state_mut().commit(TaskId(1), Field::Mode, "man".into());
        assert!(h.state().session.project.tasks[0].manual.is_some());
        h.state_mut().commit(TaskId(1), Field::Mode, "Auto Scheduled".into());
        assert!(h.state().session.project.tasks[0].manual.is_none());
        h.state_mut().commit(TaskId(1), Field::Mode, "often".into());
        assert!(h.state().status.starts_with("Type Manually"));
        // The slider's ends are the zoom's.
        let r = h.get_by_label("Zoom").rect();
        drag(&mut h, r.center(), egui::pos2(r.right() + 50.0, r.center().y));
        assert_eq!(h.state().day_w, timescale::zoom_in(1e9));
        click(&mut h, "Show Resource Sheet", Modifiers::NONE);
        assert_eq!(h.state().view, View::ResourceSheet);
        assert!(h.query_by_label("Zoom").is_none(), "nothing there to zoom");
        click(&mut h, "Show Gantt Chart", Modifiers::NONE);
        assert_eq!(h.state().view, View::GanttChart);
    }

    /// The lists beside Undo and Redo go back, and on, as many steps as chosen.
    #[test]
    fn several_steps_are_undone_and_redone_at_once() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        h.state_mut().run("task.rename", json!({"id": 1, "name": "Agree it"}));
        h.state_mut().run("task.setPriority", json!({"id": 1, "priority": 700}));
        h.state_mut().run("task.setDuration", json!({"id": 1, "duration": "4d"}));
        let after = h.state().session.project.clone();
        h.run_steps(2);
        // In the list, over a column's heading of the same name.
        let choose = |h: &mut Harness<App>, label: &str| {
            h.get_by_role_and_label(egui::accesskit::Role::Button, label).click();
            h.run_steps(3);
        };
        click(&mut h, "Undo Several", Modifiers::NONE);
        choose(&mut h, "Task Name");
        assert_eq!(h.state().session.project, before);
        click(&mut h, "Redo Several", Modifiers::NONE);
        choose(&mut h, "Priority");
        assert_eq!(h.state().session.steps(true).collect::<Vec<_>>().len(), 2);
        click(&mut h, "Redo Several", Modifiers::NONE);
        choose(&mut h, "Duration");
        assert_eq!(h.state().session.project, after);
        // By keyboard: Enter is the list's, not the sheet's.
        click(&mut h, "Agree it", Modifiers::NONE);
        click(&mut h, "Undo Several", Modifiers::NONE);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Task Name").focus();
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert_eq!((h.state().session.project == before, h.state().sel.cursor), (true, Some(TaskId(1))));
    }

    #[test]
    fn tasks_have_a_menu_and_a_row_to_type_the_next_in() {
        let mut h = sheet(projectcraft_engine::sample());
        let ask = |h: &mut Harness<App>, label: &str| {
            let at = h.get_by_label(label).rect().center();
            h.hover_at(at);
            h.run_steps(1);
            press(h, at, egui::PointerButton::Secondary, true);
            press(h, at, egui::PointerButton::Secondary, false);
            h.run_steps(3);
        };
        ask(&mut h, "Bar of Order furniture");
        assert_eq!(h.state().sel.cursor, Some(TaskId(3)));
        click(&mut h, "Delete Task", Modifiers::NONE);
        assert!(h.state().session.project.task(TaskId(3)).is_err());
        assert!(h.query_by_label("Delete Task").is_none(), "the menu closes");
        ask(&mut h, "Agree the brief");
        click(&mut h, "Add to Timeline", Modifiers::NONE);
        assert!(h.state().session.project.tasks[0].details.on_timeline);
        // Typed one after another, until an empty name.
        let count = h.state().session.project.tasks.len();
        click(&mut h, "Type a new task", Modifiers::NONE);
        for name in ["Snag list", "Hand back the keys"] {
            h.event(egui::Event::Text(name.into()));
            h.run_steps(1);
            h.key_press(Key::Enter);
            h.run_steps(3);
        }
        h.key_press(Key::Enter);
        h.run_steps(2);
        let names: Vec<_> = h.state().session.project.tasks[count..].iter().map(|t| t.name.clone()).collect();
        assert_eq!(names, ["Snag list", "Hand back the keys"]);
        assert!(h.state().adding.is_none());
        // Half typed, it is a change to save, and saving or leaving the view keeps it.
        h.state_mut().adding = Some("Return the van".into());
        assert!(h.state().is_dirty());
        h.state_mut().set_view(View::Calendar);
        assert_eq!(h.state().session.project.tasks.last().unwrap().name, "Return the van");
        // Refused, it stays to be read, and the plan isn't closed over it.
        h.state_mut().set_view(View::GanttChart);
        let task = h.state().session.project.tasks[0].clone();
        let full = projectcraft_engine::model::MAX_TASKS;
        let kept = std::mem::replace(&mut h.state_mut().session.project.tasks, vec![task; full]);
        h.state_mut().adding = Some("One too many".into());
        h.state_mut().commit_editing();
        assert_eq!(h.state().adding.as_deref(), Some("One too many"));
        h.state_mut().session.project.tasks = kept;
        h.state_mut().adding = None;
        assert!(h.state().adding.is_none());
    }

    /// An edge dragged is one step to undo; a double click fits the column; the menu sets its side.
    #[test]
    fn columns_are_resized_by_their_edges_and_aligned() {
        // Steps short enough for two clicks to be a double one.
        let build = Harness::builder().with_step_dt(0.02).with_size(egui::vec2(1600.0, 900.0));
        let mut h = build.build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.run_steps(3);
        let width = |h: &Harness<App>| h.state().look_of(Field::Duration).0;
        let (usual, before) = (width(&h), h.state().session.project.clone());
        let next = h.get_by_label("Start").rect().left();
        let edge = h.get_by_label("Width of Duration").rect().center();
        h.hover_at(edge);
        h.run_steps(1);
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        h.event(button(edge, true));
        h.run_steps(1);
        for step in 1..=4 {
            h.event(egui::Event::PointerMoved(edge + Vec2::new(10.0 * step as f32, 0.0)));
            h.run_steps(1);
        }
        assert_eq!(h.state().session.project, before, "not a step until it is let go");
        h.event(button(edge + Vec2::new(40.0, 0.0), false));
        h.run_steps(3);
        assert!((width(&h) - usual - 40.0).abs() < 6.0, "{usual} {}", width(&h));
        assert!((h.get_by_label("Start").rect().left() - next - 40.0).abs() < 6.0, "the next column moves along");
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
        assert_eq!(h.state().session.project, before);
        // Task names, longer than the column.
        let long = "A task with a name a good deal longer than its column is wide at first";
        h.state_mut().run("task.rename", json!({"id": 1, "name": long}));
        h.run_steps(3);
        let edge = h.get_by_label("Width of Task Name").rect().center();
        for _ in 0..2 {
            h.event(egui::Event::PointerMoved(edge));
            h.event(button(edge, true));
            h.event(button(edge, false));
            h.run_steps(1);
        }
        h.run_steps(3);
        let fitted = h.state().session.project.column_looks["Task Name"].width.unwrap();
        assert!(fitted > 300, "{fitted}");
        // An indented name, and the project's own, count too.
        h.state_mut().run("task.indent", json!({"ids": [2]}));
        h.state_mut().session.project.name = "W".repeat(60);
        h.state_mut().run("view.setProjectSummary", json!({"show": true}));
        // Long enough for the next clicks not to count as a third and fourth.
        h.run_steps(60);
        let edge = h.get_by_label("Width of Task Name").rect().center();
        for _ in 0..2 {
            h.event(egui::Event::PointerMoved(edge));
            h.event(button(edge, true));
            h.event(button(edge, false));
            h.run_steps(1);
        }
        h.run_steps(3);
        assert!(h.state().session.project.column_looks["Task Name"].width.unwrap() > fitted + 100);
        // As narrow as it goes, an indented name doesn't widen it.
        for ids in [vec![3], vec![4], vec![4], vec![5], vec![5], vec![5]] {
            h.state_mut().run("task.indent", json!({"ids": ids}));
        }
        h.state_mut().run("view.setColumnLook", json!({"column": "Task Name", "width": 24}));
        h.run_steps(3);
        let gap = h.get_by_label("Task Mode").rect().left() - h.get_by_label("Task Name").rect().right();
        assert!(gap < 12.0, "{gap}");
        // Every heading there is, is one the command knows.
        for field in COLUMNS.iter().map(|c| c.0).chain(Figure::ALL.map(Field::Figure)) {
            let done = h.state_mut().session.run("view.setColumnLook", &json!({"column": field.heading(), "align": "centre"}));
            assert!(done.is_ok(), "{field:?}: {done:?}");
            assert_eq!(h.state().look_of(field).1, Align::Centre, "{field:?}");
        }
    }

    /// The Relationship Diagram has the selected task's own neighbours, and follows a click to
    /// another; the Task Sheet has cells and no bars.
    #[test]
    fn relationships_and_the_sheet_alone() {
        let mut h = sheet(projectcraft_engine::sample());
        let shown = |h: &Harness<App>| -> Vec<u32> {
            let p = &h.state().session.project;
            let boxes = p.tasks.iter().filter(|t| h.query_all_by_role_and_label(egui::accesskit::Role::Button, &t.name).count() > 0);
            boxes.map(|t| t.id.0).collect()
        };
        let p = h.state().session.project.clone();
        let near = |id: u32| -> Vec<u32> {
            let own = p.task(TaskId(id)).unwrap();
            let after = |t: &&projectcraft_engine::model::Task| t.preds.iter().any(|l| l.pred.0 == id);
            let is_near = |t: &&projectcraft_engine::model::Task| t.id.0 == id || own.preds.iter().any(|l| l.pred == t.id) || after(t);
            p.tasks.iter().filter(is_near).map(|t| t.id.0).collect()
        };
        h.state_mut().sel.select_only(TaskId(3));
        h.state_mut().set_view(View::Relationships);
        h.run_steps(3);
        assert_eq!(shown(&h), near(3));
        let next = near(3).into_iter().find(|id| *id > 3).unwrap();
        let name = p.task(TaskId(next)).unwrap().name.clone();
        h.get_by_role_and_label(egui::accesskit::Role::Button, &name).click();
        h.run_steps(3);
        assert_eq!(shown(&h), near(next));
        h.state_mut().set_view(View::DescriptiveNetwork);
        h.run_steps(3);
        assert_eq!(shown(&h).len(), p.tasks.len());
        h.state_mut().set_view(View::TaskSheet);
        h.run_steps(3);
        h.get_by_label(&name);
        assert!(h.state().view.is_gantt() && !h.state().view.is_timed());
    }

    /// The Gantt Chart opens with room for its bars, in a small window too.
    #[test]
    fn the_chart_has_room_beside_the_sheet() {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 720.0))
            .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.run_steps(3);
        let last = h.get_by_label("Resource Names").rect();
        assert!(h.query_by_label("Fixed Cost").is_none() && last.max.x < 900.0, "{last:?}");
    }

    fn click(h: &mut Harness<'static, App>, label: &str, mods: Modifiers) {
        h.get_by_label(label).click_modifiers(mods);
        h.run_steps(3);
    }

    fn key(h: &mut Harness<'static, App>, mods: Modifiers, k: Key) {
        h.key_press_modifiers(mods, k);
        h.run_steps(3);
    }

    /// Alt, a tab's letter and a button's work the ribbon; Escape and a shortcut with Alt don't.
    #[test]
    fn the_ribbon_works_by_key_letters() {
        let mut h = sheet(projectcraft_engine::sample());
        let press = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::ALT };
        let alt = |h: &mut Harness<'static, App>, with: Option<Key>| {
            h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
            h.event(press(Key::AltLeft));
            h.step();
            if let Some(key) = with {
                h.event(press(key));
            }
            h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
            h.run_steps(3);
        };
        alt(&mut h, None);
        typed(&mut h, "p");
        assert_eq!(h.state().ribbon.tab, ribbon::Tab::Project);
        typed(&mut h, "p");
        assert!(h.state().project_dates.is_some(), "Project Information, the first with a P");
        h.state_mut().project_dates = None;
        // With a cell selected they are still the ribbon's; one being typed in is kept first.
        let first = h.state().order()[0];
        (h.state_mut().sel.cursor, h.state_mut().field) = (Some(first), Field::Name);
        h.state_mut().begin_edit(Some("Typed".into()));
        h.run_steps(3);
        assert!(h.state().editing.is_some());
        alt(&mut h, None);
        typed(&mut h, "r");
        assert_eq!((h.state().ribbon.tab, h.state().editing.is_none()), (ribbon::Tab::Resource, true));
        assert_eq!(h.state().session.project.tasks[0].name, "Typed");
        h.state_mut().set_view(View::ResourceSheet);
        h.state_mut().resources.sel.cursor = Some(projectcraft_engine::model::ResourceId(1));
        // Off, and on again.
        alt(&mut h, None);
        alt(&mut h, None);
        typed(&mut h, "p");
        assert_eq!((h.state().ribbon.tab, h.state().resources.editing.is_none()), (ribbon::Tab::Project, true));
        // Not behind a dialog.
        h.state_mut().set_view(View::GanttChart);
        h.state_mut().open_project_dates();
        h.run_steps(2);
        let tasks = h.state().session.project.tasks.len();
        alt(&mut h, None);
        typed(&mut h, "t");
        typed(&mut h, "n");
        assert_eq!((h.state().ribbon.tab, h.state().session.project.tasks.len()), (ribbon::Tab::Project, tasks));
        h.state_mut().project_dates = None;
        h.state_mut().sel.cursor = None;
        // Letters that are not showing are typed as ever.
        for with in [None, Some(Key::F10)] {
            alt(&mut h, with);
            key(&mut h, Modifiers::NONE, Key::Escape);
            typed(&mut h, "v");
            assert_eq!(h.state().ribbon.tab, ribbon::Tab::Project);
        }
    }

    /// Every tab shows all its groups, in full or by name, however narrow the window.
    #[test]
    fn no_group_of_the_ribbon_is_cut_off() {
        for width in [500.0, 720.0, 1280.0, 1920.0] {
            let mut h = Harness::builder()
                .with_size(egui::vec2(width, 720.0))
                .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
            for tab in ribbon::Tab::ALL {
                h.state_mut().ribbon.tab = tab;
                h.run_steps(4);
                for name in tab.group_names() {
                    let seen = h.query_all_by_label(name).any(|n| n.rect().right() <= width + 1.0);
                    assert!(seen, "{name} of {tab:?} at {width}");
                }
            }
        }
    }

    /// Folded and opened with the keys, and the shell is told once each time.
    #[test]
    fn the_ribbon_is_folded_and_kept_so() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().fold_ribbon(false);
        assert_eq!(h.state_mut().take_ribbon_folded_changed(), None);
        key(&mut h, Modifiers::COMMAND, Key::F1);
        assert!(h.query_by_label("New Task").is_none());
        assert_eq!((h.state_mut().take_ribbon_folded_changed(), h.state_mut().take_ribbon_folded_changed()), (Some(true), None));
        click(&mut h, "Task", Modifiers::NONE);
        assert!(h.query_by_label("New Task").is_some());
        assert_eq!(h.state_mut().take_ribbon_folded_changed(), Some(false));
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
    fn the_resource_sheets_tables_add_up_and_a_custom_field_column_takes_typing() {
        let mut h = sheet(projectcraft_engine::sample());
        assert!(h.state_mut().run("project.setFieldName", json!({"table": "Resource", "field": "Text1", "name": "Office"})));
        assert!(h.state_mut().run("view.setResourceColumns", json!({"columns": ["Office"]})));
        h.state_mut().set_view(View::ResourceSheet);
        h.run_steps(3);
        h.get_by_label("Office");
        let office = CustomField::from_name("Text1").unwrap();
        h.state_mut().commit_resource(projectcraft_engine::model::ResourceId(1), resource_sheet::RField::Custom(office), "Leeds".into());
        h.run_steps(3);
        h.get_by_label("Leeds");
        for table in resource_sheet::ResourceTable::ALL {
            h.state_mut().set_resource_table(table);
            h.run_steps(3);
        }
        // The last, Work: no baseline yet, so no variance; Priya's work is every assignment's.
        h.get_by_label("% Complete");
        let s = &h.state().session;
        let work: i64 = s.usage().unwrap().resource(projectcraft_engine::model::ResourceId(1)).unwrap().work();
        h.get_all_by_label(&format!("{}h", work / 60)).next().unwrap();
    }

    #[test]
    fn the_team_planner_moves_work_to_another_day_and_person() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().set_view(View::TeamPlanner);
        h.run_steps(3);
        let day = h.state().usage_day_w;
        let drag = |h: &mut Harness<'static, App>, label: &str, by: Vec2| {
            let from = h.get_by_label(label).rect().center();
            h.drag_at(from);
            h.run_steps(2);
            h.hover_at(from + by * 0.5);
            h.run_steps(2);
            h.hover_at(from + by);
            h.run_steps(2);
            h.drop_at(from + by);
            h.run_steps(3);
        };
        let start = |h: &Harness<'static, App>| h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(5)].start.to_string();
        assert_eq!(start(&h), "2026-11-09");
        drag(&mut h, "Tom Okafor: Network cabling", Vec2::new(day * 2.0, 0.0));
        assert_eq!(start(&h), "2026-11-11");
        // On to the row of tasks nobody has, and from there to Priya.
        let gap = |h: &Harness<'static, App>, a: &str, b: &str| h.get_by_label(a).rect().center().y - h.get_by_label(b).rect().center().y;
        let up = gap(&h, "Priya Shah: Agree the brief", "Tom Okafor: Network cabling");
        drag(&mut h, "Tom Okafor: Network cabling", Vec2::new(0.0, up));
        h.get_by_label("Priya Shah: Network cabling");
        let down = gap(&h, "Unassigned Tasks: Furniture delivered", "Priya Shah: Network cabling");
        drag(&mut h, "Priya Shah: Network cabling", Vec2::new(0.0, down));
        h.get_by_label("Unassigned Tasks: Network cabling");
        assert_eq!(h.state().session.project.assignments_of(TaskId(5)).count(), 0);
        for _ in 0..3 {
            key(&mut h, Modifiers::COMMAND, Key::Z);
        }
        h.run_steps(2);
        h.get_by_label("Tom Okafor: Network cabling");
        assert_eq!(start(&h), "2026-11-09", "each drag is one undo step");
    }

    #[test]
    fn the_chart_zooms_to_the_project_and_to_the_selected_tasks() {
        let mut s = projectcraft_engine::sample();
        s.run("task.setDuration", &json!({"id": 4, "duration": 90})).unwrap();
        let mut h = sheet(s);
        // The toolbar has a Timescale of its own.
        let pick = |h: &mut Harness<'static, App>, label: &str| {
            click(h, "View", Modifiers::NONE);
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Timescale").click();
            h.run_steps(3);
            click(h, label, Modifiers::NONE);
        };
        let mut zoomed = |label: &str| {
            pick(&mut h, label);
            h.run_steps(3);
            assert!(h.state().zoom_to.is_none() && h.state().reveal_days.is_none());
            h.state().day_w
        };
        let all = zoomed("Zoom to Entire Project");
        let same = zoomed("Zoom to Entire Project");
        assert_eq!(all, same);
        // The table is scrolled away by now.
        h.state_mut().sel.select_only(TaskId(7));
        pick(&mut h, "Zoom to Selected Tasks");
        h.run_steps(3);
        assert_eq!(h.state().day_w, timescale::MAX_DAY_W, "one day fills the view");
        assert!(all < timescale::MAX_DAY_W);
    }

    /// Move day waits for Pack the old office, which waits for Furniture delivered rather than Network
    /// cabling; Details says so, and goes there.
    #[test]
    fn the_task_path_is_coloured_and_details_says_what_sets_a_start() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Move day", Modifiers::NONE);
        for label in ["Predecessors", "Driving Predecessors", "Driven Successors"] {
            for menu in ["Format", "Task Path"] {
                click(&mut h, menu, Modifiers::NONE);
            }
            h.get_by_role_and_label(egui::accesskit::Role::CheckBox, label).click();
            h.run_steps(2);
        }
        let t = Tokens::light();
        let colours = |h: &Harness<App>| {
            let app = h.state();
            let path = app.session.task_path(app.sel.cursor.unwrap()).unwrap();
            (1..=8).map(|id| app.path_colour(&t, Some(&path), TaskId(id))).collect::<Vec<_>>()
        };
        let (some, drives) = (Some(t.path_before), Some(t.path_driving));
        assert_eq!(colours(&h), [drives, some, drives, drives, some, drives, None, Some(t.path_driven)]);
        // Printed as shown.
        let params = h.state().export_params(projectcraft_engine::interchange::Format::Pdf, std::path::Path::new("x.pdf"));
        assert_eq!((&params["pathOf"], &params["pathShows"]), (&json!(7), &json!("Predecessors, Driving Predecessors, Driven Successors")));
        for label in ["Format", "Task Path", "Clear Task Path", "View", "Details"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state().task_path, [false; 4]);
        h.get_by_label("Its start is set by its link to");
        h.get_by_role_and_label(egui::accesskit::Role::Link, "Pack the old office").click();
        h.run_steps(3);
        assert_eq!(h.state().sel.cursor, Some(TaskId(6)));
        h.get_by_role_and_label(egui::accesskit::Role::Link, "Furniture delivered");
        // Worked out again when the plan changes.
        assert!(h.state_mut().run("task.setPredecessors", json!({"id": 6, "text": "5"})));
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Link, "Network cabling");
        assert_eq!(h.state().session.task_path(TaskId(6)).unwrap().driving.len(), 3);
    }

    #[test]
    fn the_details_pane_edits_the_selected_task_and_shows_a_resources_work() {
        let mut h = sheet(projectcraft_engine::sample());
        for label in ["View", "Details"] {
            click(&mut h, label, Modifiers::NONE);
        }
        click(&mut h, "Network cabling", Modifiers::NONE);
        let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Duration");
        field.click();
        h.run_steps(2);
        key(&mut h, Modifiers::COMMAND, Key::A);
        typed(&mut h, "8d");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert_eq!(h.state().session.project.tasks[4].duration, 8 * 480);
        // Picking another task commits what was being typed in the one before.
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Duration").click();
        h.run_steps(2);
        key(&mut h, Modifiers::COMMAND, Key::A);
        typed(&mut h, "6d");
        click(&mut h, "Move day", Modifiers::NONE);
        h.run_steps(2);
        assert_eq!(h.state().session.project.tasks[4].duration, 6 * 480);
        assert_eq!(h.state().session.project.tasks[6].duration, 480, "and not on the task picked");
        h.state_mut().set_view(View::ResourceSheet);
        h.run_steps(2);
        click(&mut h, "Tom Okafor", Modifiers::NONE);
        h.get_by_label("Network cabling");
    }

    #[test]
    fn a_plan_is_compared_with_an_earlier_file_of_it() {
        let mut h = sheet(projectcraft_engine::sample());
        let path = std::env::temp_dir().join(format!("projectcraft-compare-{}.projectcraft", std::process::id()));
        std::fs::write(&path, h.state().session.save_json().unwrap()).unwrap();
        h.state_mut().run("task.setDuration", json!({"id": 8, "duration": 1}));
        for label in ["Report", "Compare Projects…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::Compare));
        h.state_mut().file_picked(files::FileRequest::Compare, Some(path.clone()));
        std::fs::remove_file(path).unwrap();
        h.run();
        assert!(h.query_by_label_contains("0 added, 0 removed, 1 changed").is_some());
        assert!(h.query_by_label("0d").is_some() && h.state().session.can_undo(), "and the plan stays open");
        h.state_mut().file_picked(files::FileRequest::Compare, Some("/no/such/plan.projectcraft".into()));
        assert!(h.state().status.starts_with("Couldn't compare"));
    }

    #[test]
    fn a_pool_s_resources_are_taken_in_one_step() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        let mut pool = Session::new(before.clone());
        pool.run("resource.rename", &json!({"id": 3, "name": "Forklift"})).unwrap();
        let path = std::env::temp_dir().join(format!("projectcraft-pool-{}.projectcraft", std::process::id()));
        std::fs::write(&path, pool.save_json().unwrap()).unwrap();
        for label in ["Resource", "Take from a Pool…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::Pool));
        h.state_mut().file_picked(files::FileRequest::Pool, Some(path.clone()));
        std::fs::remove_file(path).unwrap();
        assert!(h.state().status.starts_with("Resources taken from"), "{}", h.state().status);
        assert_eq!(h.state().session.project.resources.last().unwrap().name, "Forklift");
        h.state_mut().run("edit.undo", json!({}));
        assert_eq!(h.state().session.project, before);
        h.state_mut().file_picked(files::FileRequest::Pool, Some("/no/such/plan.projectcraft".into()));
        assert!(h.state().status.starts_with("Couldn't take the resources"));
    }

    #[test]
    fn a_new_window_is_asked_of_the_shell() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "File", Modifiers::NONE);
        assert!(h.query_by_label_contains("New Window").is_none(), "a shell that can't start one");
        h.key_press(Key::Escape);
        h.state_mut().windows = true;
        h.run();
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::N);
        h.run();
        assert_eq!(h.state_mut().take_window_request(), Some(None));
        assert!(h.state_mut().take_window_request().is_none() && h.state().session.project.tasks.len() == 8, "this one's plan stays");
        for label in ["File", "Open in New Window…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::NewWindow));
    }

    #[test]
    fn another_plan_s_work_is_counted_and_forgotten() {
        let mut h = sheet(projectcraft_engine::sample());
        let name = format!("projectcraft-other-{}.projectcraft", std::process::id());
        let path = std::env::temp_dir().join(&name);
        std::fs::write(&path, h.state().session.save_json().unwrap()).unwrap();
        for label in ["Resource", "Count Another Plan's Work…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::OtherPlan));
        // Not the open plan itself.
        h.state_mut().path = Some(path.clone());
        h.state_mut().file_picked(files::FileRequest::OtherPlan, Some(path.clone()));
        assert!(h.state().status.contains("the open plan") && !h.state().session.can_undo());
        h.state_mut().path = None;
        h.state_mut().file_picked(files::FileRequest::OtherPlan, Some(path.clone()));
        std::fs::remove_file(path).unwrap();
        assert!(h.state().status.contains("is counted"), "{}", h.state().status);
        h.state_mut().set_view(View::ResourceUsage);
        h.run_steps(2);
        assert!(h.query_all_by_label("Other plans").count() > 0);
        for label in ["Stop Counting".to_owned(), format!("Stop counting {name}")] {
            click(&mut h, &label, Modifiers::NONE);
        }
        assert!(h.state().session.project.other_plans.is_empty());
    }

    #[test]
    fn a_plan_is_inserted_and_brought_up_to_date() {
        let mut h = sheet(projectcraft_engine::sample());
        let mut other = projectcraft_engine::sample();
        let path = std::env::temp_dir().join(format!("projectcraft-inserted-{}.projectcraft", std::process::id()));
        std::fs::write(&path, other.save_json().unwrap()).unwrap();
        for label in ["Order furniture", "Insert Project…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::Insert));
        h.state_mut().file_picked(files::FileRequest::Insert, Some(path.clone()));
        h.run_steps(3);
        assert!(h.state().status().contains("inserted"), "{}", h.state().status());
        assert!(h.state().session.project.tasks[2].is_inserted_project());
        // Its tasks are changed here, and saved to it when this plan is, if wanted.
        let first = h.state().session.project.tasks[3].id;
        let own = path.with_extension("own.projectcraft");
        let there = |path: &std::path::Path| Session::open(path).unwrap().project.tasks[0].name.clone();
        for (name, answer, saved) in [("Mine", "Keep Them Here", "Agree the brief"), ("Ours", "Save to Their Files", "Ours")] {
            assert!(h.state_mut().run("task.rename", json!({"id": first.0, "name": name})), "{}", h.state().status());
            h.state_mut().file_picked(files::FileRequest::SaveAs, Some(own.clone()));
            h.run_steps(3);
            click(&mut h, answer, Modifiers::NONE);
            assert_eq!(there(&path), saved, "{}", h.state().status());
            assert!(!h.state().is_dirty());
        }
        assert!(h.state().session.project.held_plans().is_empty());
        for file in [&own, &path].map(|p| std::path::PathBuf::from(format!("{}.bak", p.display()))) {
            std::fs::remove_file(file).unwrap();
        }
        std::fs::remove_file(&own).unwrap();

        // A name moves no date, and still counts as a change.
        other.run("task.rename", &json!({"id": 1, "name": "Agree it all"})).unwrap();
        std::fs::write(&path, other.save_json().unwrap()).unwrap();
        for label in ["Project", "Links Between Projects…", "Check a Plan…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        h.state_mut().file_picked(files::FileRequest::CheckLinks, Some(path.clone()));
        h.run_steps(3);
        assert!(h.query_by_label("changed").is_some());
        click(&mut h, "Accept Changes", Modifiers::NONE);
        std::fs::remove_file(&path).unwrap();
        assert!(h.query_by_label("the same").is_some());
        assert_eq!(h.state().session.project.task(first).unwrap().name, "Agree it all");
    }

    #[test]
    fn a_task_is_linked_to_another_plan_s_and_brought_up_to_date() {
        let mut h = sheet(projectcraft_engine::sample());
        let mut other = projectcraft_engine::sample();
        other.run("task.rename", &json!({"id": 5, "name": "Lay cables"})).unwrap();
        let path = std::env::temp_dir().join(format!("projectcraft-linked-{}.projectcraft", std::process::id()));
        std::fs::write(&path, other.save_json().unwrap()).unwrap();
        for label in ["Order furniture", "Link to Another Plan's Task…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::LinkTo));
        h.state_mut().file_picked(files::FileRequest::LinkTo, Some(path.clone()));
        h.run_steps(3);
        for label in ["Lay cables", "Link"] {
            click(&mut h, label, Modifiers::NONE);
        }
        let ghost = h.state().session.project.tasks.iter().find(|t| t.is_external()).unwrap().id;
        assert!(h.state().session.project.task(TaskId(3)).unwrap().preds.iter().any(|l| l.pred == ghost));

        other.run("task.setDuration", &json!({"id": 5, "duration": 9})).unwrap();
        std::fs::write(&path, other.save_json().unwrap()).unwrap();
        for label in ["Project", "Links Between Projects…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(h.query_by_label("not checked").is_some());
        click(&mut h, "Check a Plan…", Modifiers::NONE);
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::CheckLinks));
        h.state_mut().file_picked(files::FileRequest::CheckLinks, Some(path.clone()));
        h.run_steps(3);
        click(&mut h, "Accept Changes", Modifiers::NONE);
        std::fs::remove_file(&path).unwrap();
        assert!(h.query_by_label("the same").is_some());
        assert_eq!(h.state().session.project.task(ghost).unwrap().duration, 9 * 480);

        // The other way: Order furniture is shown in the plan it follows.
        let shell = std::env::temp_dir().join(format!("projectcraft-follows-{}.projectcraft", std::process::id()));
        std::fs::write(&shell, h.state().session.save_json().unwrap()).unwrap();
        let mut h = sheet(other);
        h.state_mut().path = Some(path);
        for label in ["Project", "Links Between Projects…", "Show What Follows…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::Followers));
        h.state_mut().file_picked(files::FileRequest::Followers, Some(shell.clone()));
        h.run_steps(3);
        std::fs::remove_file(shell).unwrap();
        let t = h.state().session.project.tasks.iter().find(|t| t.is_external()).unwrap();
        assert_eq!((t.name.as_str(), t.preds[0].pred), ("Order furniture", TaskId(5)));
        assert!(h.query_by_label("the same").is_some());
    }

    /// Keys meant for the start screen don't reach the sheet, and unsaved work is asked about.
    #[test]
    fn the_start_screen_starts_a_plan_from_a_template() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().windows = true;
        h.state_mut().show_start_screen(true);
        h.run_steps(3);
        h.key_press(Key::Delete);
        h.run_steps(2);
        assert_eq!(h.state().session.project.tasks.len(), 8);
        click(&mut h, "Show this when ProjectCraft starts", Modifiers::NONE);
        assert_eq!(h.state_mut().take_start_screen_changed(), Some(false));
        assert_eq!(h.state_mut().take_start_screen_changed(), None);
        click(&mut h, "House Extension", Modifiers::NONE);
        assert!(h.state().session.project.tasks.iter().any(|t| t.name == "Put on the roof"));
        assert!(h.state().is_dirty() && h.state().path.is_none());
        for label in ["File", "New from a Template…", "Conference"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(h.query_by_label("Save changes?").is_some());
        click(&mut h, "Don't Save", Modifiers::NONE);
        assert_eq!(h.state().session.project.name, "Conference");
    }

    /// Work and Cost together: a line of each under every task and resource, in both views.
    #[test]
    fn the_usage_views_show_several_figures_at_once() {
        let mut h = sheet(projectcraft_engine::sample());
        for view in [View::TaskUsage, View::ResourceUsage] {
            h.state_mut().set_view(view);
            h.state_mut().usage_figures = vec![Default::default()];
            h.run_steps(3);
            let names = h.query_all_by_label("Priya Shah").count();
            for label in ["Show", "Cost"] {
                click(&mut h, label, Modifiers::NONE);
            }
            h.key_press(Key::Escape);
            h.run_steps(3);
            assert_eq!(h.state().usage_figures.len(), 2);
            assert!(h.query_all_by_label("Details").count() == 2 && h.query_by_label("Total").is_some(), "the column, and the ribbon's tick");
            assert_eq!(h.query_all_by_label("Priya Shah").count(), names, "each named once");
            assert!(h.query_all_by_label("Cost").count() >= h.state().session.project.resources.len());
        }
    }

    /// A click in an assignment's days types that day's work; Escape leaves it.
    #[test]
    fn work_is_typed_by_day_in_task_usage() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().set_view(View::TaskUsage);
        h.run_steps(3);
        let cells = |h: &egui_kittest::Harness<'_, App>| h.query_all_by_label_contains("Work by day: Priya Shah").count();
        assert!(cells(&h) > 0);
        for (key, changed) in [(Key::Escape, false), (Key::Enter, true)] {
            h.query_all_by_label("Work by day: Priya Shah").next().unwrap().click();
            h.run_steps(3);
            let day = h.state().day_edit.is_some();
            assert!(day, "a cell opens");
            h.get_by_label_contains("Work on 2026-").type_text("5");
            h.run_steps(1);
            h.key_press(key);
            h.run_steps(3);
            assert!(h.state().day_edit.is_none());
            assert_eq!(h.state().session.can_undo(), changed, "{}", h.state().status);
        }
        assert!(h.state().session.project.assignments[0].shape.is_some());
        // Work done, on the line of its own.
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().set_view(View::TaskUsage);
        h.state_mut().usage_figures = vec![projectcraft_engine::model::DayFigure::Work, projectcraft_engine::model::DayFigure::ActualWork];
        assert!(h.state_mut().run("assignment.setDayActualWork", json!({"task": 1, "resource": 1, "date": "2026-11-02", "work": 6})));
        h.run_steps(3);
        h.query_all_by_label("Actual work by day: Priya Shah").next().unwrap().click();
        h.run_steps(3);
        assert!(h.state().day_edit.as_ref().is_some_and(resource_usage::DayEdit::is_done));
        h.key_press(Key::Escape);
        h.run_steps(2);
        // The first of its days has gone, 8 of its 18 hours now, though 6 were worked.
        assert_eq!(h.state().session.project.tasks[0].percent_complete(), 44);
    }

    /// A budget is typed by day on its resource's own line in Resource Usage.
    #[test]
    fn a_budget_is_typed_by_day_in_resource_usage() {
        let mut h = sheet(projectcraft_engine::sample());
        assert!(h.state_mut().run("resource.add", json!({"name": "Hire", "type": "Cost"})));
        let id = h.state().session.project.resources.last().unwrap().id;
        assert!(h.state_mut().run("resource.set", json!({"id": id.0, "budget": true, "budgetAmount": "£1500"})));
        h.state_mut().set_view(View::ResourceUsage);
        h.state_mut().usage_figures = vec![projectcraft_engine::model::DayFigure::BudgetCost];
        h.run_steps(3);
        assert_eq!(h.query_all_by_label_contains("Budget by day").count(), 1);
        // Its middle is a day without an amount yet.
        h.set_size(egui::vec2(1280.0, 720.0));
        h.run_steps(3);
        h.get_by_label("Budget by day: Hire").click();
        h.run_steps(3);
        h.get_by_label_contains("Budget on 2026-").type_text("£250");
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        let d = &h.state().session.project.resource(id).unwrap().details;
        assert!(d.budget_days.values().any(|n| *n == 25_000), "{} {:?}", h.state().status, d.budget_days);
        // And as the baseline saved it, which leaves that alone.
        let now = d.budget_amount;
        assert!(h.state_mut().run("baseline.set", json!({"slot": 0})));
        h.state_mut().usage_figures = vec![projectcraft_engine::model::DayFigure::BaselineBudgetCost];
        h.run_steps(3);
        h.get_by_label("Baseline budget by day: Hire").click();
        h.run_steps(3);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.get_by_label_contains("Baseline budget on 2026-").type_text("£75");
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        let d = &h.state().session.project.resource(id).unwrap().details;
        assert!(d.budget_baselines[&0].days.values().any(|n| *n == 7_500) && d.budget_amount == now, "{}", h.state().status);
    }

    /// Actual cost is typed by day only where it can be: here, once the plan's are typed.
    #[test]
    fn actual_cost_is_typed_by_day_in_task_usage() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().set_view(View::TaskUsage);
        h.state_mut().usage_figures = vec![projectcraft_engine::model::DayFigure::ActualCost];
        h.run_steps(3);
        assert_eq!(h.query_all_by_label_contains("Actual cost by day").count(), 0);
        assert!(h.state_mut().run("project.setOptions", json!({"calculateActualCosts": false})), "{}", h.state().status);
        h.run_steps(3);
        for (typed, held) in [("12.x", false), ("£12.50", true)] {
            h.query_all_by_label("Actual cost by day: Priya Shah").next().unwrap().click();
            h.run_steps(3);
            h.get_by_label_contains("Actual cost on 2026-").type_text(typed);
            h.run_steps(1);
            h.key_press(Key::Enter);
            h.run_steps(3);
            let a = &h.state().session.project.assignments[0];
            assert_eq!(a.actual_cost == Some(1_250) && a.actual_cost_days.len() == 1, held, "{}", h.state().status);
        }
        // On the task's own line, all of that day's: Priya's part is all it cost.
        h.get_by_label("Actual cost by day: Agree the brief").click();
        h.run_steps(3);
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.get_by_label_contains("Actual cost on 2026-").type_text("£40");
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.state().session.project.assignments[0].actual_cost_days.values().any(|c| *c == 4_000), "{}", h.state().status);
    }

    #[test]
    fn recurring_tasks_and_interim_plans_are_made_from_their_dialogs() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Recurring Task…", Modifiers::NONE);
        h.get_by_label("Name").type_text("Site meeting");
        h.run();
        click(&mut h, "OK", Modifiers::NONE);
        // Mondays from 2 to 20 November, as the plan starts on one and finishes then.
        let names: Vec<String> = h.state().session.project.tasks.iter().skip(8).map(|t| t.name.clone()).collect();
        assert_eq!(names, ["Site meeting", "Site meeting 1", "Site meeting 2", "Site meeting 3"]);
        for label in ["Project", "Set Interim Plan…", "OK"] {
            click(&mut h, label, Modifiers::NONE);
        }
        let start1 = projectcraft_engine::model::CustomField::from_name("Start1").unwrap();
        assert!(h.state().session.project.tasks.iter().all(|t| t.details.custom.contains_key(&start1)));
    }

    #[test]
    fn find_replace_and_go_to_move_the_cursor() {
        let mut h = sheet(projectcraft_engine::sample());
        let ids: Vec<TaskId> = h.state().session.project.tasks.iter().map(|t| t.id).collect();
        h.key_press_modifiers(Modifiers::COMMAND, Key::F);
        h.run();
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Find").type_text("office");
        h.run();
        click(&mut h, "Find Next", Modifiers::NONE);
        assert_eq!((h.state().sel.cursor, h.state().field), (Some(ids[5]), Field::Name));
        h.get_by_label("1 of 1");
        // Any column can't be replaced in.
        click(&mut h, "Replace All", Modifiers::NONE);
        assert!(!h.state().session.can_undo());
        assert!(h.state_mut().run("edit.replace", json!({"field": "Resource Names", "find": "priya shah", "with": "Tom Okafor", "ids": [ids[0].0]})));
        assert_eq!(h.state().session.project.resource_names(ids[0]), "Tom Okafor[50%]");
        h.key_press_modifiers(Modifiers::COMMAND, Key::G);
        h.run();
        for (text, error) in [("99", "There is no task 99"), ("soon", "Type a task's ID, or a date as YYYY-MM-DD")] {
            assert_eq!(h.state_mut().go_to(text).unwrap_err(), error);
        }
        h.get_by_label("Task ID or date").type_text("3");
        h.run();
        click(&mut h, "OK", Modifiers::NONE);
        assert_eq!(h.state().sel.cursor, Some(ids[2]));
    }

    #[test]
    fn rows_copy_paste_cut_and_fill_down() {
        let mut h = sheet(projectcraft_engine::sample());
        let names = |h: &Harness<App>| h.state().session.project.tasks.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        let ids: Vec<TaskId> = h.state().session.project.tasks.iter().map(|t| t.id).collect();
        h.state_mut().sel.select_all(&ids[..2]);
        h.state_mut().sel.cursor = Some(ids[1]);
        h.event(egui::Event::Copy);
        h.run();
        let text = h.state().session.clipboard_text().unwrap().to_owned();
        assert!(text.starts_with("ID\tTask Name\t"), "{text}");
        h.event(egui::Event::Paste(text.replace("\r\n", "\n")));
        h.run();
        assert_eq!(names(&h)[..4], ["Agree the brief", "Agree the brief", "Survey the new floor", "Survey the new floor"]);
        assert_eq!(h.state().session.project.assignments.iter().filter(|a| a.task.0 > 8).count(), 3, "with who does them");
        // The pasted rows are the ones selected: cut them again.
        h.event(egui::Event::Cut);
        h.run();
        assert_eq!(names(&h).len(), 8);
        // From another program, at the end.
        h.state_mut().sel = Selection::default();
        h.event(egui::Event::Paste("Paint\nClean".into()));
        h.run();
        assert_eq!(names(&h)[8..], ["Paint", "Clean"]);
        // The first task's duration down two more, and back in one step.
        h.state_mut().sel.select_all(&ids[..3]);
        h.state_mut().field = Field::Duration;
        h.key_press_modifiers(Modifiers::COMMAND, Key::D);
        h.run();
        let days = |h: &Harness<App>| ids[..3].iter().map(|id| h.state().session.project.task(*id).unwrap().duration / 480).collect::<Vec<_>>();
        assert_eq!(days(&h), [2, 2, 2]);
        h.state_mut().run("edit.undo", json!({}));
        assert_eq!(days(&h), [2, 3, 1]);
    }

    #[test]
    fn print_shows_the_pages_and_changes_how_they_are_laid_out() {
        let mut h = sheet(projectcraft_engine::sample());
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::P);
        h.run();
        h.get_by_label("Page 1 of 1");
        h.get_by_label("Portrait").click();
        h.run();
        assert!(!h.state().session.project.page.landscape);
        h.get_by_label("Gantt bars").click();
        h.run();
        assert!(!h.state().session.project.page.chart);
        h.get_by_label("Fit to").click();
        h.run();
        assert_eq!(h.state().session.project.page.fit, Some(1), "{}", h.state().status());
        h.get_by_label("Headers and Footers").click();
        h.run();
        h.get_by_label("Footer, centre").focus();
        h.run();
        h.get_by_label("Footer, centre").type_text("Draft [Page]");
        h.run();
        h.key_press(egui::Key::Tab);
        h.run();
        assert_eq!(h.state().session.project.page_text.footer[1], "Draft [Page]");
        h.get_by_label("Save as PDF…").click();
        h.run();
        assert!(h.query_by_label("Portrait").is_none(), "the file dialog takes over");
        let pdf = projectcraft_engine::interchange::Format::Pdf;
        assert_eq!(h.state_mut().take_file_request(), Some(files::FileRequest::Export(pdf)));
        let path = std::env::temp_dir().join(format!("projectcraft-print-{}.pdf", std::process::id()));
        h.state_mut().set_table(tracking::Table::Cost);
        h.state_mut().file_picked(files::FileRequest::Export(pdf), Some(path.clone()));
        let printed = |h: &Harness<App>, what| h.state().session.printed(what, tracking::Table::Cost, &[], Default::default(), None).bytes;
        use projectcraft_engine::interchange::Printout;
        assert_eq!(std::fs::read(&path).unwrap(), printed(&h, Printout::Tasks), "the table shown is printed");
        // A report opens in its view, and is what is printed from it.
        for label in ["Report", "Costs", "Cash Flow", "Print…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        h.get_by_label("Page 1 of 1");
        h.state_mut().file_picked(files::FileRequest::Export(pdf), Some(path.clone()));
        assert_eq!(std::fs::read(&path).unwrap(), printed(&h, Printout::CashFlow));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn project_statistics_and_every_bar_option_show() {
        let mut h = sheet(projectcraft_engine::sample());
        for label in ["Report", "Project Statistics…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        h.get_by_label("Current");
        click(&mut h, "Close", Modifiers::NONE);
        assert!(h.state_mut().run("baseline.set", json!({"slot": 0})));
        assert!(h.state_mut().run("project.setStatusDate", json!({"date": "2026-11-10"})));
        assert!(h.state_mut().run("view.setGanttFormat", json!({"slack": true, "late": true, "baseline": true})));
        for text in BarText::ALL {
            assert!(h.state_mut().run("view.setGanttFormat", json!({"barText": text.name()})));
            for view in [View::GanttChart, View::TrackingGantt] {
                h.state_mut().set_view(view);
                h.run_steps(2);
            }
        }
        for label in ["Format", "Links"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(!h.state().session.project.gantt.links);
    }

    #[test]
    fn the_timeline_shows_the_tasks_put_on_it() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Move day", Modifiers::NONE);
        click(&mut h, "Settled in", Modifiers::SHIFT);
        for label in ["View", "Timeline", "Add Selected Tasks"] {
            click(&mut h, label, Modifiers::NONE);
        }
        click(&mut h, "Timeline: Settled in", Modifiers::NONE);
        assert_eq!(picked(&h), [8]);
        for label in ["View", "Timeline", "Remove Selected Tasks"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(h.query_by_label("Timeline: Settled in").is_none() && h.query_by_label("Timeline: Move day").is_some());
    }

    #[test]
    fn the_calendar_and_network_diagram_select_and_open_tasks() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        for view in [View::Calendar, View::Network] {
            h.state_mut().set_view(view);
            h.run_steps(3);
            click(&mut h, "Network cabling", Modifiers::NONE);
            assert_eq!(picked(&h), [5], "{view:?}");
            // Nothing to type into: a stray key edits no hidden cell.
            key(&mut h, Modifiers::NONE, Key::Delete);
            assert_eq!(h.state().session.project, before);
        }
        h.state_mut().set_view(View::Calendar);
        h.run_steps(2);
        h.get_by_label("November 2026");
        click(&mut h, "Next Month", Modifiers::NONE);
        h.get_by_label("December 2026");
        click(&mut h, "Next Month", Modifiers::NONE);
        h.get_by_label("January 2027");
        click(&mut h, "Project Start", Modifiers::NONE);
        h.get_by_label("November 2026");
        // The very last month there is stays put.
        h.state_mut().calendar_month = Date::from_ymd(9999, 12, 1);
        h.state_mut().step_month(1);
        h.run_steps(2);
        h.get_by_label("December 9999");
    }

    /// Task Usage can show costs in place of work: the task's total is its Cost.
    #[test]
    fn task_usage_shows_the_figure_chosen() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().view = View::TaskUsage;
        h.run_steps(3);
        for f in projectcraft_engine::model::DayFigure::ALL {
            h.state_mut().usage_figures = vec![f];
            h.run_steps(3);
            // The box and the column's heading.
            assert!(h.query_all_by_label_contains(f.name()).count() >= 1, "{}", f.name());
        }
    }

    #[test]
    fn task_usage_and_the_resource_graph_show_the_work_and_change_nothing() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        h.state_mut().set_view(View::TaskUsage);
        h.run_steps(3);
        assert_eq!(h.query_all_by_label("Priya Shah").count(), 4, "under each of her tasks");
        h.state_mut().set_view(View::ResourceGraph);
        h.run_steps(3);
        h.get_by_label("Priya Shah: peak 150%");
        click(&mut h, "Removals crew", Modifiers::NONE);
        h.get_by_label("Removals crew: peak 300%");
        for preset in timescale::Preset::ALL {
            h.state_mut().set_timescale(preset);
            h.run_steps(2);
        }
        assert_eq!(h.state().session.project, before);
        // Task Usage follows the filter.
        assert!(h.state_mut().run("view.setFilter", json!({"any": [[{"field": "ID", "test": "equals", "value": "5"}]]})));
        h.state_mut().set_view(View::TaskUsage);
        h.run_steps(3);
        assert!(h.query_by_label("Agree the brief").is_none() && h.query_by_label("Network cabling").is_some());
        h.get_by_label("Filter on");
    }

    #[test]
    fn every_table_shows_its_columns_and_the_project_row() {
        let mut h = sheet(projectcraft_engine::sample());
        assert!(h.state_mut().run("baseline.set", json!({"slot": 0})));
        assert!(h.state_mut().run("view.setProjectSummary", json!({"show": true})));
        for table in tracking::Table::ALL {
            h.state_mut().set_table(table);
            h.run_steps(3);
            let headings: Vec<&str> = h.state().fields().iter().map(|f| f.column().0).collect();
            assert!(headings.len() > 4, "{table:?}");
            for heading in headings {
                assert!(h.query_all_by_label(heading).next().is_some(), "{table:?}: {heading}");
            }
        }
    }

    /// The critical chain from the ribbon: options, on, followed over status dates, simulated, off by one undo step.
    #[test]
    fn the_critical_chain_is_turned_on_followed_and_turned_off() {
        let mut h = sheet(projectcraft_engine::sample());
        let before = h.state().session.project.clone();
        h.state_mut().set_view(View::FeverChart);
        h.run_steps(3);
        click(&mut h, "Project", Modifiers::NONE);
        // The ribbon's, then the empty chart's own.
        h.get_all_by_label("Critical Chain Options…").next_back().unwrap().click();
        h.run_steps(3);
        click(&mut h, "Turn On", Modifiers::NONE);
        assert!(h.state().session.project.chain_plan().is_some(), "{}", h.state().status);
        assert!(h.state().status.starts_with("Focused finish"), "{}", h.state().status);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(h.state().session.project == before, "one undo step");
        click(&mut h, "Critical Chain On", Modifiers::NONE);
        let first = h.state().session.project.start;
        for days in [3, 7, 10] {
            let date = first.add_days(days).unwrap().to_string();
            assert!(h.state_mut().run("project.setStatusDate", json!({"date": date})));
        }
        h.run_steps(3);
        let plan = h.state().session.project.chain_plan().unwrap().clone();
        assert!(plan.buffers.iter().all(|b| b.readings.len() == 2), "the dates left; the third is today's");
        let label = format!("{}:", first.add_days(3).unwrap());
        h.get_by(|n| n.label().is_some_and(|l| l.starts_with("Project buffer: ") && l.contains(&label)));
        click(&mut h, "Simulate Finish…", Modifiers::NONE);
        click(&mut h, "Run", Modifiers::NONE);
        h.run_steps(20);
        h.get_by_label("How many runs finished on each day");
        click(&mut h, "Close", Modifiers::NONE);
        // Typed in the sheet; a buffer has no estimates.
        h.state_mut().set_view(View::GanttChart);
        h.state_mut().set_table(tracking::Table::CriticalChain);
        h.state_mut().commit(TaskId(1), Field::Safe, "9d".into());
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().chain.safe, Some(9 * 480), "{}", h.state().status);
        assert_eq!(h.state().cell_text(plan.buffers[0].task, Field::Safe), None);
        // Both at once in Task Information, though each alone would clash with the other's old value.
        h.run_steps(3);
        click(&mut h, "Agree the brief", Modifiers::NONE);
        h.state_mut().open_task_information();
        let form = h.state_mut().info.as_mut().unwrap();
        for (field, text) in &mut form.general {
            match field {
                Field::Focused => *text = Some("20d".into()),
                Field::Safe => *text = Some("30d".into()),
                _ => {}
            }
        }
        h.run_steps(3);
        click(&mut h, "OK", Modifiers::NONE);
        let now = h.state().session.project.task(TaskId(1)).unwrap().clone();
        assert_eq!((now.chain.focused, now.chain.safe), (Some(20 * 480), Some(30 * 480)), "{}", h.state().status);
        assert_eq!(now.duration, 20 * 480, "the critical chain is on");
        h.run_steps(3);
        // What is still being typed counts first.
        h.state_mut().editing = Some((TaskId(1), Field::Name, "Agree it".into()));
        h.state_mut().toggle_chain();
        assert_eq!(h.state().session.project.tasks.len(), before.tasks.len());
        assert_eq!(h.state().session.project.task(TaskId(1)).unwrap().name, "Agree it");
    }

    #[test]
    fn a_sorted_filtered_or_folded_sheet_edits_the_task_shown() {
        let mut h = sheet(projectcraft_engine::sample());
        let run = |h: &mut Harness<'static, App>, cmd: &str, v: Value| {
            assert!(h.state_mut().run(cmd, v), "{cmd}: {}", h.state().status);
            h.run_steps(3);
        };
        run(&mut h, "view.setSort", json!({"by": [{"field": "ID", "descending": true}]}));
        assert_eq!(order(&h), [8, 7, 6, 5, 4, 3, 2, 1]);
        click(&mut h, "Move day", Modifiers::NONE);
        click(&mut h, "Network cabling", Modifiers::SHIFT);
        assert_eq!(picked(&h), [7, 6, 5], "a range follows the rows as shown");
        run(&mut h, "view.setFilter", json!({"any": [[{"field": "Task Name", "test": "contains", "value": "move day"}]]}));
        assert_eq!((order(&h), picked(&h)), (vec![7], vec![]), "hiding the focused row clears the selection");
        click(&mut h, "Move day", Modifiers::NONE);
        h.get_by_label("Filter on");
        key(&mut h, Modifiers::NONE, Key::Delete);
        assert_eq!(h.state().session.project.tasks.len(), 7, "only the row that shows went");
        run(&mut h, "view.setFilter", json!({}));
        run(&mut h, "view.setSort", json!({"by": []}));
        run(&mut h, "task.add", json!({"name": "Handover"}));
        run(&mut h, "task.add", json!({"name": "Snag list"}));
        run(&mut h, "task.indent", json!({"ids": [10]}));
        click(&mut h, "Hide subtasks of Handover", Modifiers::NONE);
        assert_eq!(order(&h).last(), Some(&9));
        click(&mut h, "Show subtasks of Handover", Modifiers::NONE);
        assert_eq!(order(&h).last(), Some(&10));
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
        let mut h = sheet(wide());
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
        let mut h = sheet(wide());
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
        let mut h = sheet(wide());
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
        assert_eq!(p.cost_by_task(None)[&TaskId(4)], 109_950);
        assert_eq!(h.state().cell_text(TaskId(4), Field::FixedCost).as_deref(), Some("£1,099.50"));
        assert_eq!(assign::cost_lines(p, None, TaskId(4)), "Fixed cost: £1,099.50");
        assert_eq!(assign::cost_lines(p, None, TaskId(7)), "Removals crew: £1,362.00\nPriya Shah: £360.00\nTravel: £150.00\nTotal: £1,872.00");
        assert_eq!(assign::cost_lines(p, None, TaskId(8)), "No costs");
        assert!(h.query_all_by_label_contains("Cost £13,917.50").next().is_some(), "the project total in the status bar");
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
        let mut h = sheet(wide());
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
        // The Duration column, after Task Mode.
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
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
        typed(&mut h, "3x");
        key(&mut h, Modifiers::NONE, Key::Enter);
        assert!(h.state().status.contains("not a duration"), "{}", h.state().status);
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
        let mut h = sheet(wide());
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
        assert!(h.state().assign.is_none(), "{}", h.state().status);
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
        let mut h = sheet(wide());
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
        assert_eq!(h.state().session.project.columns, wide().project.columns);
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
        assert!(h.state().session.project.assignments.iter().any(|a| a.task == TaskId(2) && a.leveling_delay > 0));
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
        click(&mut h, "Table", Modifiers::NONE);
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
        click(&mut h, "Table", Modifiers::NONE);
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
        click(&mut h, "Table", Modifiers::NONE);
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

    /// Project ▸ Custom Fields… names a field; as a column it shows that name, and a cell sets it;
    /// Task Information's tab shows the value.
    #[test]
    fn selected_tasks_get_a_colour_from_the_edit_menu() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().sel.select_only(TaskId(2));
        h.run_steps(2);
        for label in ["Bar Colour", "Green"] {
            click(&mut h, label, Modifiers::NONE);
        }
        for label in ["Highlight", "Amber"] {
            click(&mut h, label, Modifiers::NONE);
        }
        let d = h.state().session.project.task(TaskId(2)).unwrap().details.clone();
        assert_eq!(d.highlight, Some(projectcraft_engine::model::MarkColour::Amber));
        assert_eq!((d.bar_colour, d.text_colour), (Some(projectcraft_engine::model::MarkColour::Green), None));
        for label in ["Bar Colour", "Automatic"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state().session.project.task(TaskId(2)).unwrap().details.bar_colour, None);
    }

    /// Ctrl+B, Ctrl+I and Ctrl+U on the selected tasks, on and off, over their kind's font.
    #[test]
    fn selected_tasks_are_written_in_bold_italics_or_underlined() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().run("view.setBarStyles", json!({"criticalFont": {"italic": true}}));
        h.state_mut().sel.select_only(TaskId(1));
        h.run_steps(2);
        let own = |h: &Harness<'static, App>, id| {
            h.state().session.project.task(TaskId(id)).unwrap().details.text_font.map(|f| (f.bold, f.italic, f.underline))
        };
        key(&mut h, Modifiers::COMMAND, Key::B);
        assert_eq!((own(&h, 1), own(&h, 2)), (Some((true, true, false)), None), "critical, so in italics already");
        key(&mut h, Modifiers::COMMAND, Key::I);
        key(&mut h, Modifiers::COMMAND, Key::U);
        key(&mut h, Modifiers::COMMAND, Key::B);
        assert_eq!(own(&h, 1), Some((false, false, true)));
        for label in ["Font", "Automatic"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(own(&h, 1), None);
    }

    #[test]
    fn the_resource_form_edits_the_resource_and_its_assignments() {
        let mut h = sheet(projectcraft_engine::sample());
        for label in ["View", "Resource Sheet", "View", "Details"] {
            click(&mut h, label, Modifiers::NONE);
        }
        let tom = h.state().session.project.resources.iter().find(|r| r.name == "Tom Okafor").unwrap().id;
        h.state_mut().resources.sel.select_only(tom);
        h.run_steps(3);
        let retype = |h: &mut Harness<App>, label: &str, text: &str| {
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, label).focus();
            h.run_steps(2);
            h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
            h.run_steps(2);
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, label).type_text(text);
            h.run_steps(2);
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
        };
        retype(&mut h, "Group", "Networks");
        assert_eq!(h.state().session.project.resource(tom).unwrap().group, "Networks");
        retype(&mut h, "Network cabling", "80%");
        let units = |h: &Harness<App>| {
            let p = &h.state().session.project;
            p.assignments_of(TaskId(5)).map(|a| p.units_text_full(a)).collect::<Vec<_>>()
        };
        assert_eq!(units(&h), ["80%"], "{}", h.state().status());
        let before = h.state().session.project.task_work(TaskId(5));
        retype(&mut h, "Network cabling Work", "50h");
        assert_eq!((h.state().session.project.task_work(TaskId(5)), units(&h)), (3_000, vec!["80%".to_owned()]), "was {before}");
        h.get_by_label("Remove: Network cabling").click();
        h.run_steps(3);
        assert!(units(&h).is_empty());
    }

    #[test]
    fn a_resource_field_s_formula_and_mark_show_in_the_resource_sheet() {
        let mut h = sheet(projectcraft_engine::sample());
        let app = h.state_mut();
        assert!(app.run("project.setFieldFormula", json!({"table": "Resource", "field": "Cost1", "formula": "[Standard Rate] * 2"})));
        let tests = json!([{"test": "is greater than", "value": "100", "mark": "Flag", "colour": "Red"}]);
        assert!(app.run("project.setFieldIndicators", json!({"table": "Resource", "field": "Cost1", "tests": tests})));
        assert!(app.run("view.setResourceColumns", json!({"columns": ["Cost1"]})));
        for label in ["View", "Resource Sheet"] {
            click(&mut h, label, Modifiers::NONE);
        }
        // Priya's £45 an hour, and Tom's £52.50, which is marked.
        h.get_by_label("£90.00");
        h.get_by_label("£105.00");
        h.get_by_label("Red Flag");
    }

    #[test]
    fn bar_styles_are_one_command() {
        let mut h = sheet(projectcraft_engine::sample());
        for label in ["Format", "Bar and Text Styles…", "Lines between rows", "Shade days off", "Milestones Bars", "Green", "OK"] {
            click(&mut h, label, Modifiers::NONE);
        }
        let g = h.state().session.project.gantt;
        assert_eq!((g.colours.milestone, g.row_lines, g.shade_days_off), (Some(projectcraft_engine::model::MarkColour::Green), true, false));
        h.state_mut().run("edit.undo", json!({}));
        assert!(h.state().session.project.gantt.is_default());
    }

    #[test]
    fn next_overallocation_goes_through_them_and_round_again() {
        let mut h = sheet(projectcraft_engine::sample());
        let mut seen = Vec::new();
        for _ in 0..3 {
            for label in ["Resource", "Next Overallocation"] {
                click(&mut h, label, Modifiers::NONE);
            }
            seen.push(h.state().sel.cursor.unwrap().0);
        }
        assert_eq!(seen, [2, 3, 2]);
        assert_eq!(h.state().status(), "Priya Shah has too much to do from 2026-11-04");
    }

    #[test]
    fn a_field_s_marks_are_chosen_and_drawn_beside_its_values() {
        let mut h = sheet(projectcraft_engine::sample());
        let f = projectcraft_engine::model::CustomField::from_name("Number1").unwrap();
        assert!(h.state_mut().run("task.setField", json!({"ids": [3], "field": "Number1", "value": 12})));
        assert!(h.state_mut().run("view.setColumns", json!({"columns": ["Number1"]})));
        h.state_mut().open_custom_fields();
        h.state_mut().field_names.as_mut().unwrap().show_kind(f.kind());
        h.run();
        h.get_all_by_label("Indicators…").next().unwrap().click();
        h.run();
        click(&mut h, "Add Test", Modifiers::NONE);
        h.get_by_label("Value 1").focus();
        h.run();
        h.get_by_label("Value 1").type_text("12");
        h.run();
        for label in ["OK", "OK"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert_eq!(h.state().session.project.task_fields[&f].indicators.len(), 1);
        assert!(h.query_by_label("Green Circle").is_some());
    }

    #[test]
    fn a_formula_is_typed_shown_and_never_typed_over() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().open_custom_fields();
        h.run();
        h.get_all_by_label("Formula…").next().unwrap().click();
        h.run();
        h.get_by_label("Text1 =").focus();
        h.run();
        h.get_by_label("Text1 =").type_text("ProjDurConv([Duration], pjHours) & Now(");
        h.run();
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().status.contains("ends too soon"), "{}", h.state().status);
        h.get_by_label("Text1 =").focus();
        h.run();
        h.get_by_label("Text1 =").type_text(")");
        h.run();
        for label in ["OK", "OK"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(h.state().field_names.is_none());
        let text1 = projectcraft_engine::model::CustomField::from_name("Text1").unwrap();
        let cell = |h: &Harness<App>, field| {
            let s = &h.state().session;
            shown_cell(&SheetText::new(&s.project, s.schedule.as_ref().ok()), &s.project, s.schedule.as_ref().ok(), 0, field)
        };
        assert_eq!(cell(&h, Field::Custom(text1)), ("#ERROR".to_owned(), false), "no clock yet");
        h.state_mut().today = "2026-11-10".parse().ok();
        h.run();
        assert_eq!(cell(&h, Field::Custom(text1)).0, "16h2026-11-10");
    }

    #[test]
    fn a_custom_field_is_named_shown_as_a_column_and_typed() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Custom Fields…", Modifiers::NONE);
        assert!(h.query_by_label("Text1").is_some());
        click(&mut h, "Cancel", Modifiers::NONE);
        h.state_mut().run("project.setFieldName", json!({"field": "Text1", "name": "Site"}));
        h.state_mut().run("view.setColumns", json!({"columns": ["Duration", "Text1", "Number1"]}));
        h.run_steps(3);
        assert!(h.query_by_label("Site").is_some() && h.query_by_label("Number1").is_some());
        let (site, number) = (CustomField::from_name("Text1").unwrap(), CustomField::from_name("Number1").unwrap());
        h.state_mut().commit(TaskId(7), Field::Custom(site), "North yard".into());
        h.state_mut().commit(TaskId(7), Field::Custom(number), "lots".into());
        assert!(h.state().status().contains("not a number"), "{}", h.state().status());
        h.run_steps(3);
        click(&mut h, "North yard", Modifiers::NONE);
        key(&mut h, Modifiers::SHIFT, Key::F2);
        click(&mut h, "Custom Fields", Modifiers::NONE);
        assert!(h.query_by_label("Site (Text1)").is_some());
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().info.is_none());
    }

    /// An outline code's list, opened from Custom Fields, drawn with every button it has, and saved.
    #[test]
    fn an_outline_code_s_list_is_edited_from_custom_fields() {
        let mut s = projectcraft_engine::sample();
        s.run("task.setField", &json!({"ids": [1], "field": "Outline Code1", "value": "EMEA.UK"})).unwrap();
        let mut h = sheet(s);
        h.state_mut().open_custom_fields();
        let field = CustomField::from_name("Outline Code1").unwrap();
        let list = field_list::ListForm::new(&h.state().session.project, FieldTable::Task, field);
        h.state_mut().field_names.as_mut().unwrap().list = Some(list);
        h.run_steps(3);
        assert!(h.query_by_label("Value 2").is_some() && h.query_all_by_label("Indent").count() == 3, "the ribbon's and one a value");
        click(&mut h, "Add Level", Modifiers::NONE);
        click(&mut h, "Take only values in this list", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        let l = h.state().session.project.lookup(FieldTable::Task, field).unwrap();
        assert!(l.only_listed && l.mask.len() == 1 && l.values.len() == 2);
        assert!(h.state().field_names.is_some(), "back to the names");
    }

    /// Resource Information: a budget resource has an amount, which its table then shows.
    #[test]
    fn a_budget_is_typed_in_resource_information() {
        let mut h = sheet(projectcraft_engine::sample());
        let app = h.state_mut();
        assert!(app.run("resource.add", json!({"name": "Hire budget", "type": "Cost"})));
        let id = app.session.project.resources.last().unwrap().id;
        app.view = View::ResourceSheet;
        app.set_resource_table(resource_sheet::ResourceTable::Cost);
        app.resources.sel.select_only(id);
        app.open_resource_information();
        h.run();
        assert!(h.query_by_label("Budget Cost").is_none(), "no budget in the plan yet");
        click(&mut h, "Budget", Modifiers::NONE);
        h.get_by_label("Amount").focus();
        h.run();
        h.get_by_label("Amount").type_text("1200");
        h.run();
        click(&mut h, "OK", Modifiers::NONE);
        assert_eq!(h.state().session.project.resource(id).unwrap().details.budget_amount, 120_000, "{}", h.state().status());
        assert!(h.query_by_label("Budget Cost").is_some());
    }

    /// Resource Information has the Resource Sheet's cells too; a new type asks before it drops the
    /// resource's assignments, and its calendar is a button away.
    #[test]
    fn resource_information_has_the_sheets_cells() {
        let mut h = sheet(projectcraft_engine::sample());
        let id = h.state().session.project.resources[0].id;
        let open = |h: &mut Harness<App>| {
            h.state_mut().view = View::ResourceSheet;
            h.state_mut().resources.sel.select_only(id);
            h.state_mut().open_resource_information();
            h.run_steps(3);
        };
        let typed = |h: &mut Harness<App>, label: &str, text: &str| {
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, label).focus();
            h.run_steps(2);
            h.key_press_modifiers(Modifiers::COMMAND, Key::A);
            h.event(egui::Event::Text(text.into()));
            h.run_steps(2);
        };
        // OK with nothing changed runs nothing.
        open(&mut h);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(!h.state().session.can_undo() && h.state().resource_info.is_none(), "{}", h.state().status());
        open(&mut h);
        typed(&mut h, "Resource name", "Priya S");
        typed(&mut h, "Group", "Office");
        typed(&mut h, "Max. Units", "lots");
        click(&mut h, "OK", Modifiers::NONE);
        assert!(!h.state().session.can_undo() && h.state().resource_info.is_some(), "read whole before any of it runs");
        typed(&mut h, "Max. Units", "50%");
        click(&mut h, "Costs", Modifiers::NONE);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Costs accrue").click();
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "End").click();
        h.run_steps(3);
        click(&mut h, "General", Modifiers::NONE);
        click(&mut h, "Change Working Time…", Modifiers::NONE);
        let p = &h.state().session.project;
        let r = p.resource(id).unwrap();
        assert_eq!((r.name.as_str(), r.group.as_str(), r.accrue_at.name()), ("Priya S", "Office", "End"));
        assert_eq!(resource_sheet::cell_text(r, resource_sheet::RField::MaxUnits, p).as_deref(), Some("50%"));
        assert!(h.state().working_time.is_some() && h.state().resource_info.is_none());
        h.state_mut().working_time = None;
        open(&mut h);
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Type").click();
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Material").click();
        h.run_steps(3);
        click(&mut h, "OK", Modifiers::NONE);
        assert_eq!(h.state().session.project.resource(id).unwrap().kind.name(), "Work", "asked first");
        click(&mut h, "Change Type", Modifiers::NONE);
        assert_eq!(h.state().session.project.resource(id).unwrap().kind.name(), "Material");
    }

    /// Project ▸ Incomplete Parts to Status Date moves the selected task's remaining work.
    #[test]
    fn incomplete_parts_move_to_the_status_date() {
        let mut h = sheet(projectcraft_engine::sample());
        assert!(h.state_mut().run("project.setStatusDate", json!({"date": "2026-11-06"})));
        h.state_mut().sel.select_only(TaskId(1));
        h.run();
        click(&mut h, "Progress", Modifiers::NONE);
        click(&mut h, "Incomplete Parts to Status Date", Modifiers::NONE);
        let s = h.state().session.schedule.as_ref().unwrap();
        assert_eq!(s.tasks[&TaskId(1)].start_at.date, Date::from_ymd(2026, 11, 9).unwrap());
    }

    /// Update Project can start unfinished work after the status date instead.
    #[test]
    fn update_project_reschedules_unfinished_work() {
        let mut h = sheet(projectcraft_engine::sample());
        assert!(h.state_mut().run("project.setStatusDate", json!({"date": "2026-11-06"})));
        for label in ["Project", "Update Project…", "Reschedule uncompleted work to start after it", "OK"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(h.state().update.is_none(), "{}", h.state().status());
        let s = h.state().session.schedule.as_ref().unwrap();
        assert_eq!(s.tasks[&TaskId(1)].start_at.date, Date::from_ymd(2026, 11, 9).unwrap());
    }

    /// Project ▸ Project Properties… keeps who made the plan; Task Information hides a bar.
    #[test]
    fn a_plan_says_who_made_it_and_a_task_hides_its_bar() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Project Properties…", Modifiers::NONE);
        h.get_by_label("Author").focus();
        h.run();
        h.get_by_label("Author").type_text("Ann Lee");
        h.run();
        click(&mut h, "OK", Modifiers::NONE);
        assert_eq!(h.state().session.project.properties.author, "Ann Lee");
        h.state_mut().sel.select_only(TaskId(2));
        h.state_mut().open_task_information();
        h.run();
        for label in ["Advanced", "Hide bar", "OK"] {
            click(&mut h, label, Modifiers::NONE);
        }
        assert!(h.state().session.project.task(TaskId(2)).unwrap().details.hide_bar);
    }

    /// Project ▸ Project Information… schedules from a finish date, and OK on the start goes back.
    #[test]
    fn project_information_schedules_from_the_finish() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Project Information…", Modifiers::NONE);
        click(&mut h, "Project finish date: tasks begin as late as possible", Modifiers::NONE);
        h.state_mut().project_dates.as_mut().unwrap().date = jiff::civil::date(2026, 12, 18);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.state().project_dates.is_none());
        let finish = Date::from_ymd(2026, 12, 18);
        assert_eq!((h.state().session.project.finish, h.state().session.schedule.as_ref().ok().map(|s| s.finish)), (finish, finish));
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(h.state().session.project.finish, None, "one undo step");
    }

    /// Project ▸ Inactivate leaves the task out of the finish; Activate counts it again.
    #[test]
    fn inactivate_and_activate_from_the_project_menu() {
        let mut h = sheet(projectcraft_engine::sample());
        let finish = |h: &Harness<'_, App>| h.state().session.schedule.as_ref().unwrap().finish;
        let before = finish(&h);
        click(&mut h, "Move day", Modifiers::NONE);
        click(&mut h, "Inactivate", Modifiers::NONE);
        assert!(h.state().is_inactive(TaskId(7)) && finish(&h) < before);
        click(&mut h, "Activate", Modifiers::NONE);
        assert!(!h.state().is_inactive(TaskId(7)) && finish(&h) == before);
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
        // The dialog's own, not the ribbon's.
        h.get_all_by_label("Status Date…").last().unwrap().click();
        h.run_steps(3);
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

    /// A report made, filled, moved, sized and changed by mouse and keyboard; one undo step each.
    #[test]
    fn a_report_is_designed_in_its_view() {
        let mut h = sheet(wide());
        h.set_size(egui::vec2(1300.0, 1400.0));
        for label in ["Report", "Custom", "New Report…"] {
            click(&mut h, label, Modifiers::NONE);
        }
        click(&mut h, "Chart: One chart", Modifiers::NONE);
        click(&mut h, "Create", Modifiers::NONE);
        let object = |h: &Harness<App>, i: usize| h.state().session.project.reports[0].objects[i].clone();
        assert_eq!((h.state().view, object(&h, 0).title.as_str()), (View::Report, "Work"));
        click(&mut h, "Table", Modifiers::NONE);
        assert_eq!(h.state().reports.picked.iter().copied().collect::<Vec<_>>(), [2]);
        let before = object(&h, 1);
        key(&mut h, Modifiers::NONE, Key::ArrowRight);
        key(&mut h, Modifiers::SHIFT, Key::ArrowDown);
        key(&mut h, Modifiers::COMMAND, Key::ArrowDown);
        let now = object(&h, 1);
        assert_eq!((now.x - before.x, now.y - before.y, now.height - before.height), (10, 100, 10));
        // A whole drag is one step back.
        let at = h.get_by_label("Table: Tasks. The end of a page cuts it").rect().left_top() + egui::vec2(60.0, 20.0);
        h.hover_at(at);
        h.drag_at(at);
        for n in 1..=5u8 {
            h.hover_at(at + egui::vec2(0.0, 12.0 * f32::from(n)));
            h.run();
        }
        h.drop_at(at + egui::vec2(0.0, 60.0));
        h.run();
        assert!(object(&h, 1).y > now.y + 200, "{} {}", object(&h, 1).y, now.y);
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert_eq!(object(&h, 1), now);
        h.event(egui::Event::Copy);
        h.run();
        let copied = json!({"projectcraftReportObjects": [object(&h, 1)]}).to_string();
        h.event(egui::Event::Paste(copied));
        h.run();
        assert_eq!((object(&h, 2).id, object(&h, 2).y - object(&h, 1).y), (3, 100));
        key(&mut h, Modifiers::NONE, Key::Delete);
        assert_eq!(h.state().session.project.reports[0].objects.len(), 2);
        // Its settings: a title typed and left, a box ticked.
        click(&mut h, "Chart: Work", Modifiers::NONE);
        click(&mut h, "Values", Modifiers::NONE);
        assert!(matches!(object(&h, 0).kind, projectcraft_engine::model::ObjectKind::Chart(c) if c.labels));
        key(&mut h, Modifiers::COMMAND, Key::Z);
        assert!(matches!(object(&h, 0).kind, projectcraft_engine::model::ObjectKind::Chart(c) if !c.labels));
        // One with a colour of its own: its title is kept when it is left, not at each letter.
        let title = json!([{"type": "Shape", "fill": "#102030", "title": "Box", "y": 4000, "width": 500, "height": 300}]);
        h.state_mut().run("report.addObjects", json!({"report": "Report", "objects": title}));
        let id = h.state().session.project.reports[0].objects.last().unwrap().id;
        h.state_mut().reports.picked = [id].into();
        h.run();
        let steps = h.state().session.steps(true).count();
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Title").focus();
        h.run();
        for t in [" of", " bricks"] {
            h.event(egui::Event::Text(t.into()));
            h.run();
        }
        assert_eq!(h.state().session.steps(true).count(), steps);
        key(&mut h, Modifiers::NONE, Key::Tab);
        assert_eq!((object(&h, 2).title.as_str(), h.state().session.steps(true).count()), ("Box of bricks", steps + 1));
        // Printed as shown, by its name; another plan has none of it picked.
        h.state_mut().printout = projectcraft_engine::interchange::Printout::Own(0);
        let pdf = std::env::temp_dir().join(format!("projectcraft-own-{}.pdf", std::process::id()));
        let params = h.state().export_params(projectcraft_engine::interchange::Format::Pdf, &pdf);
        assert!(h.state_mut().run("file.export", params), "{}", h.state().status);
        std::fs::remove_file(&pdf).unwrap();
        h.state_mut().start_new(projectcraft_engine::sample());
        assert!(h.state().reports.picked.is_empty() && h.state().reports.shown.is_none());
    }

    /// Update Project records when ticked; Progress Records lists it, asks before replacing it and
    /// deletes it.
    #[test]
    fn progress_is_recorded_listed_replaced_and_deleted() {
        let mut h = sheet(projectcraft_engine::sample());
        click(&mut h, "Project", Modifiers::NONE);
        click(&mut h, "Progress Records…", Modifiers::NONE);
        assert!(h.query_by_label_contains("Set one first").is_some() && h.query_by_label_contains("Record Progress for").is_none());
        click(&mut h, "Close", Modifiers::NONE);
        h.state_mut().run("project.setStatusDate", json!({"date": "2026-11-09"}));
        click(&mut h, "Update Project…", Modifiers::NONE);
        click(&mut h, "Record progress for this status date", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        let first = h.state().session.project.records().next().unwrap().total;
        assert!(first.percent_complete > 0);
        // Again: it asks, and Cancel leaves all as it is.
        click(&mut h, "Update Project…", Modifiers::NONE);
        click(&mut h, "Record progress for this status date", Modifiers::NONE);
        click(&mut h, "OK", Modifiers::NONE);
        assert!(h.query_by_label_contains("Replace it with").is_some());
        click(&mut h, "Cancel", Modifiers::NONE);
        click(&mut h, "Cancel", Modifiers::NONE);

        h.state_mut().run("task.setProgress", json!({"id": 1, "percent": 0}));
        click(&mut h, "Progress Records…", Modifiers::NONE);
        click(&mut h, "Record Progress for 2026-11-09", Modifiers::NONE);
        assert_eq!(h.state().session.project.records().next().unwrap().total, first, "not before it is said");
        click(&mut h, "Replace", Modifiers::NONE);
        assert_ne!(h.state().session.project.records().next().unwrap().total, first);
        // Escape goes back a step; so does Cancel.
        click(&mut h, "Record Progress for 2026-11-09", Modifiers::NONE);
        key(&mut h, Modifiers::NONE, Key::Escape);
        assert!(h.query_by_label_contains("Replace it with").is_none() && h.state().records.is_some());
        click(&mut h, "Delete the record for 2026-11-09", Modifiers::NONE);
        click(&mut h, "Cancel", Modifiers::NONE);
        assert_eq!(h.state().session.project.records().len(), 1);
        // Changed while it is asked: what is there now stays.
        click(&mut h, "Delete the record for 2026-11-09", Modifiers::NONE);
        h.state_mut().run("task.setProgress", json!({"id": 1, "percent": 30}));
        h.state_mut().run("progress.record", json!({}));
        click(&mut h, "Delete", Modifiers::NONE);
        assert!(h.state().session.project.records().len() == 1 && h.state().status.contains("has changed"));
        click(&mut h, "Delete the record for 2026-11-09", Modifiers::NONE);
        click(&mut h, "Delete", Modifiers::NONE);
        assert!(h.state().session.project.records().len() == 0 && h.query_by_label_contains("Nothing is recorded").is_some());
        key(&mut h, Modifiers::NONE, Key::Escape);
        assert!(h.state().records.is_none());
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

    /// Leveling Gantt has where a task was before it was levelled; both new views draw.
    #[test]
    fn the_other_gantts_show_the_plan_before_levelling_and_three_baselines() {
        let mut p = projectcraft_engine::model::Project::new("t", "2026-01-05".parse().unwrap());
        let ann = p.add_resource(Some("Ann"), projectcraft_engine::model::ResourceType::Work, None).unwrap();
        for name in ["A", "B"] {
            let t = p.add_task(name, 480).unwrap();
            p.assign(t, ann, None).unwrap();
        }
        let mut s = Session::new(p);
        assert!(s.unlevelled().is_empty(), "nothing is levelled");
        s.run("baseline.set", &json!({"slot": 0})).unwrap();
        s.run("baseline.set", &json!({"slot": 2})).unwrap();
        let mut h = sheet(s);
        h.state_mut().sel.select_only(TaskId(2));
        click(&mut h, "Resource", Modifiers::NONE);
        click(&mut h, "Level Selection", Modifiers::NONE);
        let app = h.state();
        assert_eq!(app.session.schedule.as_ref().unwrap().tasks[&TaskId(2)].start.to_string(), "2026-01-06", "{}", app.status);
        assert_eq!(app.session.unlevelled()[&TaskId(2)].0.date.to_string(), "2026-01-05");
        click(&mut h, "View", Modifiers::NONE);
        for (name, view) in [("Leveling Gantt", View::LevelingGantt), ("Multiple Baselines Gantt", View::MultipleBaselines)] {
            click(&mut h, "Other Views", Modifiers::NONE);
            click(&mut h, name, Modifiers::NONE);
            assert_eq!(h.state().view, view);
            assert!(h.query_by_label("B").is_some());
        }
    }

    #[test]
    fn selected_tasks_are_linked_moved_and_done_together() {
        let mut p = projectcraft_engine::model::Project::new("t", "2026-01-05".parse().unwrap());
        for name in ["A", "B", "C"] {
            p.add_task(name, 480).unwrap();
        }
        let mut h = sheet(Session::new(p));
        let start = |h: &Harness<'static, App>, id| h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(id)].start.to_string();
        h.state_mut().sel.select_all(&[1, 2, 3].map(TaskId));
        key(&mut h, Modifiers::COMMAND, Key::F2);
        assert_eq!(start(&h, 3), "2026-01-07");
        key(&mut h, Modifiers::COMMAND | Modifiers::SHIFT, Key::F2);
        assert!(h.state().session.project.tasks.iter().all(|t| t.preds.is_empty()));
        click(&mut h, "Link Tasks", Modifiers::NONE);
        assert_eq!(start(&h, 3), "2026-01-07");
        h.state_mut().sel.select_only(TaskId(3));
        click(&mut h, "Move", Modifiers::NONE);
        click(&mut h, "Later by 1 week", Modifiers::NONE);
        assert_eq!(start(&h, 3), "2026-01-14", "{}", h.state().status);
        click(&mut h, "Unlink Tasks", Modifiers::NONE);
        assert!(h.state().session.project.task(TaskId(3)).unwrap().preds.is_empty());
        assert_eq!(start(&h, 3), "2026-01-14", "held there by its constraint");
        click(&mut h, "Indent", Modifiers::NONE);
        assert!(h.state().session.project.is_summary(TaskId(2)));
        click(&mut h, "Outdent", Modifiers::NONE);
        assert!(!h.state().session.project.is_summary(TaskId(2)));
        if h.query_by_label("50% complete").is_none() {
            click(&mut h, "Progress", Modifiers::NONE);
        }
        click(&mut h, "50% complete", Modifiers::NONE);
        assert_eq!(h.state().session.project.task(TaskId(3)).unwrap().actual_duration, 240);
    }

    #[test]
    fn a_tasks_look_is_painted_on_and_cleared_and_cells_fill_up() {
        let mut h = sheet(projectcraft_engine::sample());
        h.state_mut().sel.select_only(TaskId(2));
        assert!(h.state_mut().run("task.setColours", json!({"ids": [2], "colour": "Blue"})));
        click(&mut h, "Format Painter", Modifiers::NONE);
        click(&mut h, "Agree the brief", Modifiers::NONE);
        h.state_mut().painter = Some(TaskId(2));
        h.state_mut().clicked = Some((TaskId(4), None, Modifiers::NONE, false));
        h.run_steps(3);
        let colour = |h: &Harness<'static, App>, id| h.state().session.project.task(TaskId(id)).unwrap().details.text_colour;
        assert_eq!(colour(&h, 4), Some(projectcraft_engine::model::MarkColour::Blue));
        assert!(h.state().painter.is_none(), "for one task only");
        assert!(h.state_mut().run("task.clear", json!({"ids": [4], "what": "Formatting"})));
        assert_eq!(colour(&h, 4), None);
        let order = h.state().order();
        h.state_mut().sel.select_all(&order[1..4]);
        h.state_mut().field = Field::Name;
        let last = h.state().session.project.task(order[3]).unwrap().name.clone();
        click(&mut h, "Fill Up", Modifiers::NONE);
        assert!(order[1..4].iter().all(|id| h.state().session.project.task(*id).unwrap().name == last));
        // The three under a summary, and a milestone above the first.
        let n = order.len();
        click(&mut h, "Summary", Modifiers::NONE);
        click(&mut h, "Milestone", Modifiers::NONE);
        assert_eq!(h.state().session.project.tasks.len(), n + 2, "{}", h.state().status);
    }
}
