//! ProjectCraft engine: the session and its commands.
//!
//! **Everything is a command.** Each user-visible action is a [`CommandSpec`] with a stable id
//! (`task.add`, `task.setPredecessors`), a label, a JSON Schema for its params, an [`Effect`] and a
//! `run` function. The toolbar, the task sheet, the CLI (and later the control channel and MCP
//! server) all call [`Session::run`], which checks params against the schema first.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(not(target_arch = "wasm32"))]
mod atomic;
mod calendars;
pub mod diagnostics;
pub mod disk;
mod export;
pub mod faults;
mod file;
mod import;
mod inserted;
pub mod library;
pub mod locks;
pub mod pictures;
mod pool;
pub mod reports;
pub mod spelling;
mod templates;

use std::cell::{OnceCell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use serde_json::{Value, json};

pub use projectcraft_interchange as interchange;
pub use projectcraft_model as model;
pub use projectcraft_time as time;

pub use export::check_export_path;
pub use file::{FORMAT_VERSION, MAX_FILE_BYTES, TempSweep, create_private_dir_all, file_mark, is_anothers, is_xml, sweep_stale_temps, write_private};
pub use inserted::Others;
pub use pool::PoolChange;
pub use templates::{TEMPLATES, Template};

use model::{CalendarOf, Date, FieldTable, ModelError, Project, ResourceField, ResourceId, Schedule, TaskId, Usage};

#[derive(Debug, thiserror::Error)]
pub enum CmdError {
    #[error("unknown command `{0}`")]
    Unknown(String),
    #[error("bad params: {0}")]
    Params(String),
    #[error(transparent)]
    Model(#[from] ModelError),
    #[error("{0}")]
    Io(String),
}

/// What a command does to the world, so callers (MCP, `--read-only`, confirmations) can gate it.
/// A command's [`CommandSpec::effect`] is the most it can do; [`Session::effect`] says what it
/// does with given params (setting a baseline is destructive only over a slot already in use).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Looks only.
    Read,
    /// Changes the open project; undoable.
    Edit,
    /// Removes the owner's work (deleting tasks, overwriting or clearing a baseline); undoable,
    /// but needs confirmation from agents.
    Destructive,
    /// Touches files outside the open project.
    File,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Read => "read",
            Effect::Edit => "edit",
            Effect::Destructive => "destructive",
            Effect::File => "file",
        }
    }
}

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub effect: Effect,
    /// JSON Schema for the params: an object with `properties`, `required` and
    /// `additionalProperties: false`. Only what [`check_params`] understands.
    pub schema: fn() -> Value,
    pub run: fn(&mut Project, &Value) -> Result<(), CmdError>,
}

/// The report last drawn: its name, how it shows dates, its linked files then, and what was drawn.
type Canvas = (String, model::DateFormat, Vec<pictures::Look>, Rc<Vec<interchange::canvas::Drawn>>);

/// One project, its undo history, and the schedule computed from it.
pub struct Session {
    pub project: Project,
    pub schedule: Result<Schedule, ModelError>,
    /// Each work resource's usage over the schedule, worked out when first asked for after a
    /// change ([`Session::usage`]).
    usage: OnceCell<Result<Usage, ModelError>>,
    /// The costs and work done by day, worked out as `usage` is ([`Session::day_amounts`]).
    day_amounts: OnceCell<Result<model::DayAmounts, ModelError>>,
    /// The rows the task sheet shows, worked out as `usage` is ([`Session::rows`]).
    rows: OnceCell<model::ShownRows>,
    /// What its groups add up to.
    groups: OnceCell<Option<model::GroupTotals>>,
    /// The path of the task last asked about ([`Session::task_path`]).
    path: RefCell<Option<(TaskId, Rc<model::TaskPath>)>>,
    /// What the import that made this project converted or dropped ([`Session::import_report`]).
    import_report: Option<interchange::Report>,
    read_mark: Option<u64>,
    /// What the last Level All did ([`Session::level_report`]).
    level_report: Option<model::LevelReport>,
    /// The last command was followed by levelling ([`Session::auto_levelled`]).
    levelled: bool,
    /// What the last `chain.simulate` found ([`Session::simulated`]).
    simulated: Option<model::Outcome>,
    buffers: OnceCell<std::collections::BTreeMap<TaskId, model::BufferStatus>>,
    /// The report last drawn, and in which dates.
    canvas: RefCell<Option<Canvas>>,
    pages: RefCell<Option<(interchange::Printout, model::DateFormat, Rc<Vec<interchange::page::Page>>)>>,
    /// Earned value, and the date it is to.
    earned: OnceCell<(model::Date, model::EarnedValues)>,
    /// When each task would be without levelling, once asked for.
    unlevelled: OnceCell<std::collections::BTreeMap<TaskId, (model::Moment, model::Moment)>>,
    /// What the last export or export check found the file loses ([`Session::export_report`]).
    export_report: Option<interchange::Report>,
    /// What the last comparison found ([`Session::comparison`]).
    comparison: Option<Vec<model::Difference>>,
    /// The tasks last copied or cut, and the text they were given to the system's clipboard as.
    clipboard: Option<(String, model::Clip)>,
    /// The plan before each step, and what the step was.
    undo: Vec<Step>,
    redo: Vec<Step>,
    today: Option<model::Date>,
    /// This plan's folder, and where the other plans looked at are, by file name ([`Session::plan_path`]).
    folder: Option<std::path::PathBuf>,
    locks: Option<std::path::PathBuf>,
    pool_refresh: Option<model::PoolRefresh>,
    pool_change: Option<pool::PoolChange>,
    own_file: Option<(std::path::PathBuf, u64)>,
    found: std::collections::BTreeMap<String, std::path::PathBuf>,
    others: Others,
    links: pictures::Links,
    words: Option<spelling::OwnWords>,
    speller: Option<spelling::Loaded>,
    misspelt: Vec<model::Misspelt>,
    /// Where that check put a damaged file of the owner's words.
    words_aside: Option<std::path::PathBuf>,
    /// Whether a check for updates may be asked for here (none: there is no window), and whether one was.
    update_check: (Option<bool>, bool),
    library: Option<library::Library>,
    brought: Option<library::Brought>,
    left_linked: Vec<String>,
}

/// The plan and its undo history as they were when a group of commands started
/// ([`Session::begin_group`]).
#[must_use = "the undo history is kept here until the group ends"]
pub struct Group {
    before: Project,
    undo: Vec<Step>,
}

/// A command's label, and the plan on its other side.
type Step = (&'static str, Project);

/// The tasks a command's params name.
fn named_tasks(params: &Value) -> Vec<TaskId> {
    let given = ["id", "ids", "task", "tasks"].into_iter().filter_map(|k| params.get(k));
    let each = given.flat_map(|v| v.as_array().map_or(std::slice::from_ref(v), Vec::as_slice));
    each.filter_map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok())).map(TaskId).collect()
}

/// ponytail: whole-project snapshots for undo; switch to edit records when projects get big.
const UNDO_DEPTH: usize = 200;
/// Times a critical chain's buffers are fitted to one schedule: a milestone's buffer, then those after it.
const MOST_SETTLES: usize = 6;

impl Session {
    pub fn new(project: Project) -> Self {
        let schedule = model::schedule(&project);
        let mut s = Session {
            project,
            schedule,
            usage: OnceCell::new(),
            day_amounts: OnceCell::new(),
            rows: OnceCell::new(),
            groups: OnceCell::new(),
            path: RefCell::new(None),
            import_report: None,
            read_mark: None,
            level_report: None,
            levelled: false,
            simulated: None,
            buffers: OnceCell::new(),
            canvas: RefCell::new(None),
            pages: RefCell::new(None),
            earned: OnceCell::new(),
            unlevelled: OnceCell::new(),
            export_report: None,
            comparison: None,
            clipboard: None,
            undo: Vec::new(),
            redo: Vec::new(),
            today: None,
            folder: None,
            locks: None,
            pool_refresh: None,
            pool_change: None,
            own_file: None,
            others: Others::Any,
            links: pictures::Links::default(),
            words: None,
            speller: None,
            misspelt: Vec::new(),
            words_aside: None,
            update_check: (None, false),
            library: None,
            brought: None,
            left_linked: Vec::new(),
            found: std::collections::BTreeMap::new(),
        };
        s.reschedule();
        s
    }

    /// Schedules the project, after keeping its outline to the rule. Each summary task stores its
    /// rolled-up duration (working minutes), so one that stops being a summary keeps its last rolled-up duration
    /// (worked example 13); the scheduler never reads a summary's own duration. A summary's work
    /// assignments work that duration.
    fn reschedule(&mut self) {
        self.project.normalize_outline();
        self.project.normalize_progress();
        self.project.normalize_actual_costs();
        self.project.normalize_splits();
        self.redate();
        // A buffer shrinks as its chain slips; that can only move what is after it.
        for _ in 0..MOST_SETTLES {
            if !self.schedule.as_ref().is_ok_and(|s| self.project.settle_buffers(s)) {
                break;
            }
            self.redate();
        }
        if let Ok(s) = &self.schedule {
            self.project.set_rolled_up(&s.rolled_up);
        }
        self.work_out_fields();
    }

    /// The day it is, as the program's clock has it: what formulas' `Now()` gives. No date of the
    /// schedule depends on it.
    pub fn set_today(&mut self, today: Option<model::Date>) {
        if self.today != today {
            self.today = today;
            self.rows = OnceCell::new();
            self.work_out_fields();
        }
    }

    /// The custom fields' formulas and roll-ups, once per change rather than each time they show.
    fn work_out_fields(&mut self) {
        self.forget_reports();
        self.groups = OnceCell::new();
        if let Ok(s) = &mut self.schedule {
            (s.today, s.fields) = (self.today, None);
            s.fields = Some(self.project.shown_fields(Some(s)));
            s.resource_fields = Some(self.project.shown_resource_fields(Some(s)));
        }
    }

    /// Schedules the project as it is, and forgets the usage worked out from the last schedule.
    fn rescheduled(&mut self) {
        self.redate();
        self.work_out_fields();
    }

    /// [`Session::rescheduled`], with the fields still to be worked out.
    fn redate(&mut self) {
        self.schedule = model::schedule_own(&mut self.project);
        self.usage = OnceCell::new();
        self.day_amounts = OnceCell::new();
        self.rows = OnceCell::new();
        self.buffers = OnceCell::new();
        self.earned = OnceCell::new();
        self.unlevelled = OnceCell::new();
        self.path = RefCell::new(None);
    }

    fn forget_reports(&mut self) {
        (self.canvas, self.pages) = (RefCell::new(None), RefCell::new(None));
    }

    /// One of the plan's own reports on its canvas; worked out once a change for the one last asked
    /// about. None when there is no such report, or no schedule.
    pub fn report_canvas(&self, name: &str, dates: model::DateFormat) -> Option<Rc<Vec<interchange::canvas::Drawn>>> {
        let (report, schedule) = (self.project.report(name).ok()?, self.schedule.as_ref().ok()?);
        // A linked file may have changed since. lean: looked at each time; on a watch if a slow disk is felt.
        let looks = self.looks(report);
        let mut last = self.canvas.borrow_mut();
        if let Some((_, _, _, drawn)) = last.as_ref().filter(|(of, in_, was, _)| *of == report.name && *in_ == dates && *was == looks) {
            return Some(drawn.clone());
        }
        let p = self.with_links(Some(&report.name));
        let drawn = Rc::new(interchange::canvas::draw(p.report(&report.name).unwrap_or(report), &p, schedule, dates));
        *last = Some((report.name.clone(), dates, looks, drawn.clone()));
        Some(drawn)
    }

    /// The pages of a report that isn't the plan's own, worked out once a change.
    pub fn report_pages(&self, what: interchange::Printout, dates: model::DateFormat) -> Rc<Vec<interchange::page::Page>> {
        let mut last = self.pages.borrow_mut();
        if let Some((_, _, pages)) = last.as_ref().filter(|(of, in_, _)| *of == what && *in_ == dates) {
            return pages.clone();
        }
        let printed = interchange::report::pages(&self.project, self.schedule.as_ref().ok(), what, &[], &[], dates, None);
        let pages = Rc::new(printed.pages);
        *last = Some((what, dates, pages.clone()));
        pages
    }

    /// Each work resource's work day by day and the days it is overallocated, over the current
    /// schedule ([`model::usage`]); worked out once per change. An error when there is no schedule.
    pub fn usage(&self) -> Result<&Usage, ModelError> {
        let schedule = self.schedule.as_ref().map_err(Clone::clone);
        self.usage.get_or_init(|| model::usage(&self.project, schedule?)).as_ref().map_err(Clone::clone)
    }

    /// The costs and work done of each assignment and fixed cost, day by day ([`model::day_amounts`]).
    pub fn day_amounts(&self) -> Result<&model::DayAmounts, ModelError> {
        let schedule = self.schedule.as_ref().map_err(Clone::clone);
        self.day_amounts.get_or_init(|| model::day_amounts(&self.project, schedule?)).as_ref().map_err(Clone::clone)
    }

    /// The tasks before and after `id` through the links; worked out once for the task last asked
    /// about. None when there is no schedule.
    pub fn task_path(&self, id: TaskId) -> Option<Rc<model::TaskPath>> {
        let schedule = self.schedule.as_ref().ok()?;
        let mut last = self.path.borrow_mut();
        if let Some((_, path)) = last.as_ref().filter(|(of, _)| *of == id) {
            return Some(path.clone());
        }
        let path = Rc::new(self.project.task_path(schedule, id));
        *last = Some((id, path.clone()));
        Some(path)
    }

    /// The rows the task sheet shows: filtered, sorted, grouped and folded; worked out once per
    /// change.
    pub fn rows(&self) -> &model::ShownRows {
        self.rows.get_or_init(|| model::SheetText::new(&self.project, self.schedule.as_ref().ok()).rows())
    }

    /// What each group of [`Session::rows`] adds up to, worked out once a change; none when they aren't
    /// grouped or the plan can't be scheduled.
    pub fn group_totals(&self) -> Option<&model::GroupTotals> {
        self.groups.get_or_init(|| model::GroupTotals::new(&self.project, self.schedule.as_ref().ok()?, self.rows())).as_ref()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The commands Undo takes back, the last first; or the ones Redo does again, the next first.
    pub fn steps(&self, undo: bool) -> impl Iterator<Item = &'static str> + '_ {
        (if undo { &self.undo } else { &self.redo }).iter().rev().map(|(label, _)| *label)
    }

    /// Whether `app.checkForUpdates` may ask the window for a check; `None` where there is none.
    pub fn let_check_for_updates(&mut self, on: Option<bool>) {
        self.update_check.0 = on;
    }

    /// Whether one was asked for since this was last called.
    pub fn take_update_check(&mut self) -> bool {
        std::mem::take(&mut self.update_check.1)
    }

    /// Keeps `before` as the step `label` was.
    fn keep_step(&mut self, label: &'static str, before: Project) {
        self.undo.push((label, before));
        if self.undo.len() > UNDO_DEPTH {
            self.undo.remove(0);
        }
    }

    /// Runs a command. On error, or if it panics, the project is left exactly as it was.
    pub fn run(&mut self, id: &str, params: &Value) -> Result<(), CmdError> {
        let spec = COMMANDS.iter().find(|c| c.id == id).ok_or_else(|| CmdError::Unknown(id.chars().take(60).collect()))?;
        check_params(&(spec.schema)(), params)?;
        self.levelled = false;
        if let Some(done) = self.run_there(id, params) {
            return done;
        }
        match id {
            "project.saveInserted" => return self.save_inserted_command(params),
            "edit.undo" => return self.step(true),
            "edit.redo" => return self.step(false),
            "file.import" => return self.import_command(params),
            "project.level" => {
                let mut report = None;
                self.apply(id, |p| {
                    report = Some(p.level_with(&level_options(params, &p.leveling)?)?);
                    Ok(())
                })?;
                self.level_report = report;
                return Ok(());
            }
            "chain.simulate" => {
                let settings = chain_settings(&self.project, params)?;
                let runs = simulated_runs(&self.project, settings.runs)?;
                let mut sim = model::Simulation::new(&self.project, &settings)?;
                sim.run(runs);
                if sim.done().1 {
                    return Err(CmdError::Params("the plan can't be scheduled with other durations, so it can't be simulated".into()));
                }
                self.simulated = Some(sim.outcome());
                return Ok(());
            }
            "project.countPlan" => return self.count_plan_command(params),
            "project.shareResources" | "project.refreshPool" => return self.refresh_pool_command(id, params),
            "project.checkPool" | "project.updatePool" => return self.update_pool_command(id, params),
            "project.leavePool" => return self.leave_pool_command(params),
            "task.linkExternal" | "project.updateExternal" | "project.showFollowers" | "project.insertProject" => {
                return self.external_command(id, params);
            }
            "file.compare" => return self.compare_command(params),
            "project.takeResources" => return self.take_resources_command(params),
            "project.importField" => return self.import_field_command(params),
            "file.export" => return self.export_command(params, true),
            "file.exportCheck" => return self.export_command(params, false),
            "edit.copy" | "edit.cut" => return self.copy_command(id, params),
            "edit.paste" => return self.paste_command(params),
            "app.checkForUpdates" => {
                let refused = |why: &str| Err(CmdError::Params(why.into()));
                return match self.update_check.0 {
                    None => refused("only a ProjectCraft window checks for updates"),
                    Some(false) => refused("its owner hasn't switched the daily check for updates on"),
                    Some(true) => {
                        self.update_check.1 = true;
                        Ok(())
                    }
                };
            }
            "project.checkSpelling" | "spelling.addWord" => return self.spelling_command(id, params),
            _ if id.starts_with("library.") || matches!(id, "report.saveFile" | "report.openFile" | "report.copyFrom") => {
                return self.library_command(spec, params);
            }
            _ if id.starts_with("report.") => return self.report_command(spec, params),
            _ => {}
        }
        // One given its dates has them.
        let today = self.today.filter(|_| matches!(id, "task.add" | "task.insert") && params.get("start").is_none());
        self.apply_to(id, Some(&named_tasks(params)), |p| {
            // Unique IDs only count up.
            let first = p.next_id;
            (spec.run)(p, params)?;
            if let Some(day) = today.filter(|d| p.options.new_on_today && *d > p.start) {
                p.tasks.iter_mut().filter(|t| t.id.0 >= first).for_each(|t| t.constraint = model::Constraint::StartNoEarlierThan(day.into()));
            }
            Ok(())
        })
    }

    /// What command `id` would do to this project with `params`: its registry effect, except
    /// that setting a baseline into a slot none of its tasks holds yet is an ordinary edit, and
    /// typing over the budget a baseline saved is not.
    /// `None` for an unknown command.
    pub fn effect(&self, id: &str, params: &Value) -> Option<Effect> {
        let spec = COMMANDS.iter().find(|c| c.id == id)?;
        if id == "baseline.set"
            && let (Ok(slot), Ok(tasks)) = (baseline_slot(params), scope_param(params))
            && !self.project.baseline_used(slot, tasks.as_deref())
        {
            return Some(Effect::Edit);
        }
        let replaces = self.project.status_date.is_some_and(|d| self.project.has_record(d));
        if replaces && (id == "progress.record" || (id == "project.update" && records(params))) {
            return Some(Effect::Destructive);
        }
        // A report that goes for another, or from the library for good.
        let brings = |id: &str| id.starts_with("library.") || id == "report.openFile" || id == "report.copyFrom";
        if id == "library.delete" || (brings(id) && params.get("clash").is_some_and(|c| c == "Replace")) {
            return Some(Effect::Destructive);
        }
        // A field set up another way: a formula takes its values.
        if id == "project.importField" && params.get("replace").is_some_and(|r| r == true) {
            return Some(Effect::Destructive);
        }
        // What a baseline saved is typed over.
        if id == "resource.setDayBudget" && params.get("baseline").is_some() {
            return Some(Effect::Destructive);
        }
        // Undo and redo are as destructive as what they lose: a record, a decimal place, what a baseline
        // saved; and redo as the command it does again, but for saving a baseline where there was none.
        if let ("edit.undo", Some((label, then))) | ("edit.redo", Some((label, then))) =
            (id, if id == "edit.undo" { self.undo.last() } else { self.redo.last() })
        {
            // In the same money: more decimal places change every number and no amount.
            let mut now = std::borrow::Cow::Borrowed(&self.project);
            if then.currency.digits > now.currency.digits && now.to_mut().set_currency(then.currency.clone()).is_err() {
                return Some(Effect::Destructive);
            }
            // One after a record that came or went is kept in other words, but says the same.
            let same = |r: &model::ProgressRecord| {
                then.records().any(|x| (x.date, x.total) == (r.date, r.total)) && then.recorded(r.date) == now.recorded(r.date)
            };
            let records = now.progress_records.iter().all(|r| then.progress_records.contains(r) || same(r));
            let again = COMMANDS.iter().find(|c| c.label == *label && id == "edit.redo").filter(|c| c.effect == Effect::Destructive);
            // Undo takes away a baseline saved where there was none; redo takes away nothing saved.
            let destroys = again.is_some_and(|c| c.id != "baseline.set") || changes_baselines(&now, then, id == "edit.redo");
            // One of the plan's reports goes again for the one brought in.
            let brought = id == "edit.redo" && COMMANDS.iter().any(|c| c.label == *label && brings(c.id));
            let replaces = brought && now.reports.iter().any(|r| !then.reports.contains(r));
            // A field set up another way goes for the one imported.
            let field = |t: FieldTable| {
                now.fields(t).keys().chain(then.fields(t).keys()).any(|f| now.fields(t).get(f) != then.fields(t).get(f) && now.field_in_use(t, *f))
            };
            let imported = id == "edit.redo" && COMMANDS.iter().any(|c| c.label == *label && c.id == "project.importField");
            let replaces = replaces || (imported && [FieldTable::Task, FieldTable::Resource].into_iter().any(field));
            let loses = replaces || !records || then.currency.digits < now.currency.digits;
            return Some(if destroys || loses { Effect::Destructive } else { spec.effect });
        }
        // Fewer decimal places round every amount, saved ones too.
        if id == "project.setOptions" && (params.get("currency").is_some() || params.get("currencyDigits").is_some()) {
            let mut p = self.project.clone();
            if (spec.run)(&mut p, params).is_ok() && p.currency.digits < self.project.currency.digits {
                return Some(Effect::Destructive);
            }
        }
        Some(spec.effect)
    }

    /// What the last Level All did ([`model::LevelReport`]), until the next one.
    pub fn level_report(&self) -> Option<&model::LevelReport> {
        self.level_report.as_ref()
    }

    /// What levelling did after the last command, when the plan levels by itself and it had to.
    pub fn auto_levelled(&self) -> Option<&model::LevelReport> {
        self.level_report.as_ref().filter(|_| self.levelled)
    }

    /// Levels the plan after an edit since `before`, when its options say so and a resource has too
    /// much to do. The edit stands whatever comes of it.
    fn level_after(&mut self, before: &Project) {
        let p = &self.project;
        let options = &p.leveling;
        // How the plan is shown, printed or reported moves no work.
        let same = (&p.tasks, &p.assignments, &p.resources, &p.leveling) == (&before.tasks, &before.assignments, &before.resources, &before.leveling)
            && (&p.calendar, &p.calendars, &p.options, &p.other_plans) == (&before.calendar, &before.calendars, &before.options, &before.other_plans)
            && (p.start, p.finish) == (before.start, before.finish);
        let Some(s) = self.schedule.as_ref().ok().filter(|_| options.automatic && !same) else { return };
        let Some(over) = p.over(s, options).ok().filter(|over| !over.is_empty()) else { return };
        let mut tried = p.clone();
        let Ok(mut report) = tried.level_with(options) else { return };
        tried.settle_manual(p);
        // When it helps nobody, typed delays stay as they are; clearing them alone can help.
        let helps = !(report.delayed.is_empty() && report.split.is_empty()) || report.still_over.len() < over.len();
        if helps && tried.keep_external(p, &[]).is_ok() {
            let _ = tried.settle_start();
            self.project = tried;
            self.reschedule();
        } else {
            (report.delayed, report.split, report.still_over) = (Vec::new(), Vec::new(), over);
        }
        (self.level_report, self.levelled) = (Some(report), true);
    }

    /// What the last `chain.simulate` found.
    pub fn simulated(&self) -> Option<&model::Outcome> {
        self.simulated.as_ref()
    }

    /// Earned value to the status date, or `today` without one, worked out once a change; none without
    /// either, or a schedule, or for another day than it was worked out to.
    pub fn earned_values(&self, today: Option<model::Date>) -> Option<&model::EarnedValues> {
        let (s, date) = (self.schedule.as_ref().ok()?, self.project.status_date.or(today)?);
        let (to, values) = self.earned.get_or_init(|| (date, self.project.earned_value(s, date)));
        (*to == date).then_some(values)
    }

    /// How each of the critical chain's buffers stands, worked out once a change.
    pub fn buffers(&self) -> &std::collections::BTreeMap<TaskId, model::BufferStatus> {
        self.buffers.get_or_init(|| self.schedule.as_ref().map(|s| self.project.buffer_statuses(s)).unwrap_or_default())
    }

    /// When each task would start and finish with no levelling delays, worked out once a change;
    /// empty when nothing is levelled.
    pub fn unlevelled(&self) -> &std::collections::BTreeMap<TaskId, (model::Moment, model::Moment)> {
        self.unlevelled.get_or_init(|| {
            let mut p = self.project.clone();
            p.clear_leveling();
            if p == self.project {
                return Default::default();
            }
            // Without its delays a plan scheduled from its finish starts later.
            p.settle_start()
                .and_then(|()| model::schedule(&p))
                .map(|s| s.tasks.iter().map(|(id, d)| (*id, (d.start_at, d.finish_at))).collect())
                .unwrap_or_default()
        })
    }

    /// The critical chain and its buffers in words ([`Project::chain_text`]).
    pub fn chain_text(&self) -> String {
        self.schedule.as_ref().map_or_else(|e| e.to_string(), |s| self.project.chain_text(s))
    }

    /// Runs `edit` on the project as command `id`, then reschedules: one undo step when it
    /// changed anything. On error, or if it panics, the project is left exactly as it was.
    fn apply(&mut self, id: &str, edit: impl FnOnce(&mut Project) -> Result<(), CmdError>) -> Result<(), CmdError> {
        self.apply_to(id, Some(&[]), edit)
    }

    /// [`Session::apply`], for an edit that names these tasks; none for one that may change those of
    /// other plans.
    fn apply_to(&mut self, id: &str, named: Option<&[TaskId]>, edit: impl FnOnce(&mut Project) -> Result<(), CmdError>) -> Result<(), CmdError> {
        let before = self.project.clone();
        let result = catch_unwind(AssertUnwindSafe(|| {
            edit(&mut self.project)?;
            self.project.settle_manual(&before);
            if let Some(named) = named {
                self.project.keep_external(&before, named)?;
            }
            // One that can't be scheduled keeps its start; the schedule says why.
            let _ = self.project.settle_start();
            // Else the saved plan would be refused on opening.
            if file::rule_days(&self.project) > file::MAX_RULE_DAYS {
                return Err(CmdError::Params(format!(
                    "the calendars' exceptions and work weeks cover more than {} days together",
                    file::MAX_RULE_DAYS
                )));
            }
            self.reschedule();
            if id != "project.level" {
                self.level_after(&before);
            }
            Ok(())
        }))
        .unwrap_or_else(|_| Err(CmdError::Params(format!("{id} failed unexpectedly; nothing was changed"))));
        match result {
            Ok(()) if self.project != before => {
                self.keep_step(COMMANDS.iter().find(|c| c.id == id).map_or("", |c| c.label), before);
                self.redo.clear();
                Ok(())
            }
            Ok(()) => Ok(()),
            Err(e) => {
                self.project = before;
                self.rescheduled();
                Err(e)
            }
        }
    }

    /// `edit.copy` and `edit.cut`: the tasks go to the session's clipboard, and their text with
    /// them for the system's ([`Session::clipboard_text`]).
    fn copy_command(&mut self, id: &str, params: &Value) -> Result<(), CmdError> {
        let ids = ids_param(params)?;
        let cut = id == "edit.cut";
        let clip = self.project.copy_tasks(&ids, cut)?;
        if clip.is_empty() {
            return Err(CmdError::Params("no tasks to copy".into()));
        }
        let table = params.get("table").and_then(Value::as_str).and_then(|t| interchange::Table::named(t, &self.project)).unwrap_or_default();
        let rows: Vec<usize> = clip.rows(&self.project);
        let text = interchange::rows_text(&self.project, self.schedule.as_ref().ok(), &rows, &table.columns(&self.project));
        if cut {
            self.apply(id, |p| Ok(p.delete_tasks(&ids)?))?;
        }
        self.clipboard = Some((text, clip));
        Ok(())
    }

    /// `edit.paste`: the session's own tasks, whole, when the text given is theirs or there is
    /// none; else the tasks the text holds.
    fn paste_command(&mut self, params: &Value) -> Result<(), CmdError> {
        // A program may change the line ends of what it is given to keep.
        let same = |a: &str, b: &str| a.lines().eq(b.lines());
        let text = params.get("rows").and_then(Value::as_str);
        let clip = match (&self.clipboard, text) {
            (Some((_, clip)), None) => clip.clone(),
            (Some((own, clip)), Some(t)) if same(own, t) => clip.clone(),
            (_, Some(t)) => {
                let p = interchange::rows_from_text(t).map_err(|e| CmdError::Params(e.to_string()))?;
                p.copy_tasks(&p.tasks.iter().map(|t| t.id).collect::<Vec<_>>(), false)?
            }
            (None, None) => return Err(CmdError::Params("nothing has been copied".into())),
        };
        if clip.is_empty() {
            return Err(CmdError::Params("the clipboard holds no tasks".into()));
        }
        let before = opt_id_param(params, "before")?;
        self.apply("edit.paste", |p| {
            p.paste_tasks(&clip, before)?;
            // Text from anywhere is held to what a file is, or the plan saved with it wouldn't open.
            file::validate(p)
        })
    }

    /// What was last copied or cut, as text for the system's clipboard.
    pub fn clipboard_text(&self) -> Option<&str> {
        self.clipboard.as_ref().map(|(text, _)| text.as_str())
    }

    /// Keeps what was copied in `other`, the session this one replaces.
    pub fn take_clipboard(&mut self, other: &mut Session) {
        self.clipboard = other.clipboard.take();
    }

    /// Starts several commands that undo as one step, until [`Session::end_group`] is given what
    /// this gives.
    pub fn begin_group(&mut self) -> Group {
        Group { before: self.project.clone(), undo: std::mem::take(&mut self.undo) }
    }

    pub fn end_group(&mut self, group: Group) {
        let label = self.steps(true).next().unwrap_or("");
        self.undo = group.undo;
        if self.project != group.before {
            self.keep_step(label, group.before);
        }
    }

    /// Ends a group as if none of it had been done; Undo is as it was too.
    fn drop_group(&mut self, group: Group) {
        (self.project, self.undo) = (group.before, group.undo);
        self.rescheduled();
    }

    fn step(&mut self, undo: bool) -> Result<(), CmdError> {
        let (from, to) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some((label, p)) = from.pop() {
            to.push((label, std::mem::replace(&mut self.project, p)));
            self.rescheduled();
        }
        Ok(())
    }
}

pub fn commands() -> &'static [CommandSpec] {
    COMMANDS
}

pub fn describe() -> Value {
    COMMANDS.iter().map(|c| json!({"id": c.id, "label": c.label, "effect": c.effect.as_str(), "params": (c.schema)()})).collect()
}

/// A params schema: an object with these properties, these required, and nothing else.
fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn no_params() -> Value {
    object(json!({}), &[])
}

fn pool_path() -> Value {
    json!({"type": "string", "description": "where the pool's file is; absent, where it was last looked at, or beside this plan"})
}

fn own_file() -> Value {
    json!({"type": "string", "description": "this plan's own file name, which its work in the pool is shown under; save the plan first"})
}

fn known_as() -> Value {
    json!({"type": "string", "enum": ["renamed", "copy"], "description": "when the pool knows this plan by another file name: it was renamed, or it is a copy that is a plan of its own; absent, it is refused then"})
}

fn task_id() -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": "the task's Unique ID (not its row ID)"})
}

fn duration() -> Value {
    json!({
        "type": ["integer", "string"],
        "minimum": 0,
        "maximum": model::MAX_DAYS,
        "description": "working days as a whole number (3), or text with a unit: 30m, 4h, 1.5d, 2w, 1mo (d, w and mo at the project's hours per day, hours per week and days per month; rounded to the minute); em, eh, ed, ew and emo are elapsed: calendar time, nights and days off included. Shown in the unit given. A `?` after it (3d?) marks it as an estimate.",
    })
}

/// The `duration` param in working minutes, and the unit to show it in: a whole number of days,
/// or text such as `4h` or `1.5d`; `default_days` when absent.
fn duration_param(p: &Project, v: &Value, default_days: Option<i64>) -> Result<(i64, model::DurationUnit), CmdError> {
    match v.get("duration") {
        Some(_) => duration_at(p, v, "duration"),
        None => match default_days {
            Some(d) => Ok((p.days_to_minutes(d)?, model::DurationUnit::Days)),
            None => Err(CmdError::Params("`duration` is required".into())),
        },
    }
}

/// Whether the `duration` param is marked as an estimate (`3d?`).
fn estimate_param(v: &Value) -> bool {
    v.get("duration").and_then(Value::as_str).is_some_and(|t| model::split_estimate(t).1)
}

/// A new task's duration as typed: its unit, and whether it is an estimate; with none typed, the
/// project's option decides.
fn new_duration(p: &mut Project, id: model::TaskId, unit: model::DurationUnit, v: &Value) -> Result<(), CmdError> {
    let t = p.task_mut(id)?;
    t.duration_unit = unit;
    if v.get("duration").is_some() {
        t.estimated = estimate_param(v);
    }
    Ok(())
}

/// Param `k`, a duration: a whole number of days or text such as `4h`, in working minutes.
fn duration_at(p: &Project, v: &Value, k: &str) -> Result<(i64, model::DurationUnit), CmdError> {
    match v.get(k) {
        Some(Value::String(text)) => {
            let text = if k == "duration" { model::split_estimate(text).0 } else { text };
            // Progress on a task with an elapsed duration is elapsed too; on others, working time.
            let elapsed = k == "duration" || opt_id_param(v, "id")?.and_then(|id| p.task(id).ok()).is_some_and(|t| t.duration_unit.is_elapsed());
            Ok(if elapsed { model::parse_duration(text, &p.options)? } else { model::parse_working_duration(text, &p.options)? })
        }
        Some(n) => {
            let days = n.as_i64().ok_or_else(|| CmdError::Params(format!("`{k}` must be a whole number of days or text such as 4h")))?;
            Ok((p.days_to_minutes(days)?, model::DurationUnit::Days))
        }
        None => Err(CmdError::Params(format!("`{k}` is required"))),
    }
}

/// Param `k`, an actual date: `YYYY-MM-DD HH:MM` (or with a `T`), or a date alone, which is the
/// start of that day's working time on the project calendar for a start (`finish` false) and
/// its end for a finish (midnight either side on a day off).
fn moment_param(p: &Project, v: &Value, k: &str, finish: bool) -> Result<Option<model::Moment>, CmdError> {
    let Some(text) = v.get(k) else { return Ok(None) };
    let text = text.as_str().ok_or_else(|| CmdError::Params(format!("`{k}` must be text: YYYY-MM-DD or YYYY-MM-DD HH:MM")))?.trim();
    let (day, time) = text.split_once([' ', 'T']).map_or((text, None), |(d, t)| (d, Some(t)));
    let date = in_limits(day.parse::<Date>().map_err(|e| CmdError::Params(format!("`{k}`: {e}")))?)?;
    let minute = match time {
        Some(t) => model::parse_clock(t)?,
        None => {
            let times = p.calendar.times_on(date);
            let edge = if finish { times.last().map(|w| w.to) } else { times.first().map(|w| w.from) };
            edge.unwrap_or(if finish { model::MINUTES_IN_DAY } else { 0 })
        }
    };
    Ok(Some(model::Moment { date, minute }))
}

/// Checks params against a command schema. Supports the subset our schemas use: an object with
/// `properties`, `required` and `additionalProperties: false`; property `type` integer, number,
/// string, boolean, array or object, or a list of them (any one will do); `minimum`/`maximum`; `enum` of strings. `null` params count as `{}`.
pub fn check_params(schema: &Value, params: &Value) -> Result<(), CmdError> {
    let empty = serde_json::Map::new();
    let given = match params {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return Err(CmdError::Params("params must be a JSON object".into())),
    };
    let props = schema.get("properties").and_then(Value::as_object).unwrap_or(&empty);
    for (k, v) in given {
        let p = props.get(k).ok_or_else(|| {
            let known: Vec<&str> = props.keys().map(String::as_str).collect();
            let k: String = k.chars().take(60).collect();
            CmdError::Params(if known.is_empty() {
                format!("unknown param `{k}`; this command takes none")
            } else {
                format!("unknown param `{k}`; expected {}", known.join(", "))
            })
        })?;
        check_value(k, p, v)?;
    }
    for r in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        if !given.contains_key(r) {
            return Err(CmdError::Params(format!("`{r}` is required")));
        }
    }
    Ok(())
}

fn check_value(k: &str, p: &Value, v: &Value) -> Result<(), CmdError> {
    let types: Vec<&str> = match p.get("type") {
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        Some(t) => t.as_str().into_iter().collect(),
        None => Vec::new(),
    };
    let fits = |ty: &str| match ty {
        "integer" => v.as_i64().is_some(),
        "number" => v.is_number(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => true,
    };
    if !types.is_empty() && !types.iter().any(|t| fits(t)) {
        let what: Vec<&str> = types
            .iter()
            .map(|ty| match *ty {
                "integer" => "a whole number",
                "string" => "text",
                t => t,
            })
            .collect();
        return Err(CmdError::Params(format!("`{k}` must be {}", what.join(" or "))));
    }
    if let Some(allowed) = p.get("enum").and_then(Value::as_array)
        && !allowed.contains(v)
    {
        let names: Vec<&str> = allowed.iter().filter_map(Value::as_str).collect();
        return Err(CmdError::Params(format!("`{k}` must be one of {}", names.join(", "))));
    }
    if let Some(n) = v.as_f64() {
        let min = p.get("minimum").and_then(Value::as_f64);
        let max = p.get("maximum").and_then(Value::as_f64);
        if min.is_some_and(|m| n < m) || max.is_some_and(|m| n > m) {
            let range = |o: Option<f64>| o.map_or_else(String::new, |m| m.to_string());
            return Err(CmdError::Params(format!("`{k}` must be between {} and {}", range(min), range(max))));
        }
    }
    Ok(())
}

fn str_param<'a>(v: &'a Value, k: &str) -> Result<&'a str, CmdError> {
    v.get(k).and_then(Value::as_str).ok_or_else(|| CmdError::Params(format!("`{k}` (text) is required")))
}

fn opt_str_param<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn int_param(v: &Value, k: &str) -> Result<i64, CmdError> {
    v.get(k).and_then(Value::as_i64).ok_or_else(|| CmdError::Params(format!("`{k}` (whole number) is required")))
}

/// The `ids` param: a list of Unique IDs.
fn ids_param(v: &Value) -> Result<Vec<TaskId>, CmdError> {
    ids_at(v, "ids")
}

/// Param `k`: a list of task Unique IDs.
fn ids_at(v: &Value, k: &str) -> Result<Vec<TaskId>, CmdError> {
    let list = v.get(k).and_then(Value::as_array).ok_or_else(|| CmdError::Params(format!("`{k}` (a list of Unique IDs) is required")))?;
    if list.len() > model::MAX_TASKS {
        return Err(CmdError::Params(format!("`{k}` lists more than {} tasks", model::MAX_TASKS)));
    }
    list.iter()
        .map(|n| {
            n.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(TaskId)
                .ok_or_else(|| CmdError::Params(format!("`{k}` must be Unique IDs (whole numbers)")))
        })
        .collect()
}

/// The `tasks` param of a `baseline.*` command: the selected tasks, or `None` for the whole project.
fn scope_param(v: &Value) -> Result<Option<Vec<TaskId>>, CmdError> {
    match v.get("tasks") {
        None => Ok(None),
        Some(_) => ids_at(v, "tasks").map(Some),
    }
}

/// The `slot` param of a `baseline.*` command.
fn baseline_slot(v: &Value) -> Result<u8, CmdError> {
    let n = int_param(v, "slot")?;
    u8::try_from(n).ok().filter(|s| *s < model::BASELINE_SLOTS).ok_or_else(|| CmdError::Params("`slot` must be 0 to 10".into()))
}

/// The params of a `baseline.*` command, with these other properties.
fn baseline_schema(what: &str, more: Value) -> Value {
    let mut props = json!({
        "slot": {"type": "integer", "minimum": 0, "maximum": model::BASELINE_SLOTS - 1, "description": "0 is Baseline, 1 to 10 Baseline1 to Baseline10"},
        "tasks": ids_for(&format!("the selected tasks; absent, the whole project. {what}")),
    });
    if let (Some(props), Some(more)) = (props.as_object_mut(), more.as_object()) {
        props.extend(more.clone());
    }
    object(props, &["slot"])
}

fn ids() -> Value {
    json!({"type": "array", "items": task_id(), "description": "the tasks' Unique IDs (not their row IDs); each moves with its subtasks"})
}

/// A list of Unique IDs, described for one command.
fn ids_for(what: &str) -> Value {
    json!({"type": "array", "items": task_id(), "description": format!("the tasks' Unique IDs (not their row IDs); {what}")})
}

/// An optional Unique ID param naming the row to go above; absent means the end.
fn above(what: &str) -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": format!("the Unique ID (not the row ID) of the task to {what} above; the end if absent")})
}

fn opt_id_param(v: &Value, k: &str) -> Result<Option<TaskId>, CmdError> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(|n| Some(TaskId(n)))
            .ok_or_else(|| CmdError::Params(format!("`{k}` must be a Unique ID"))),
    }
}

fn id_param(v: &Value) -> Result<TaskId, CmdError> {
    let n = int_param(v, "id")?;
    u32::try_from(n).map(TaskId).map_err(|_| CmdError::Params(format!("no task {n}")))
}

fn date_param(v: &Value, k: &str) -> Result<Date, CmdError> {
    in_limits(any_date_param(v, k)?)
}

/// A date that names something the plan has, to take it out: a plan from before the limits may
/// have one outside them.
fn any_date_param(v: &Value, k: &str) -> Result<Date, CmdError> {
    str_param(v, k)?.parse::<Date>().map_err(|e| CmdError::Params(e.to_string()))
}

/// A date a command is given, refused outside Microsoft Project's own first and last.
fn in_limits(date: Date) -> Result<Date, CmdError> {
    let (first, last) = model::rule_dates();
    if (first..=last).contains(&date) { Ok(date) } else { Err(CmdError::Params(format!("{date}: dates run from {first} to {last}"))) }
}

/// A date in a list sent whole: one the plan `held` already may be outside the limits.
fn kept_date_param(v: &Value, k: &str, mut held: impl Iterator<Item = Option<Date>>) -> Result<Option<Date>, CmdError> {
    if v.get(k).is_none() {
        return Ok(None);
    }
    let date = any_date_param(v, k)?;
    if held.any(|d| d == Some(date)) { Ok(Some(date)) } else { in_limits(date).map(Some) }
}

/// The day something is typed on; one it is only cleared from may be outside the limits.
fn typed_day_param(v: &Value, clears: bool) -> Result<Date, CmdError> {
    if clears { any_date_param(v, "date") } else { date_param(v, "date") }
}

fn date() -> Value {
    json!({"type": "string", "format": "date", "description": "YYYY-MM-DD"})
}

/// Weekday names as `calendar.setWorking` takes them, Monday first.
pub const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const WEEKDAY_NAMES: [&str; 7] = ["monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday"];

/// Working weekdays (Monday first) from a list of names: `Mon` or `Monday`, any case.
fn weekdays_param(v: &Value) -> Result<[bool; 7], CmdError> {
    let list = v.get("weekdays").and_then(Value::as_array).ok_or_else(|| CmdError::Params("`weekdays` (a list) is required".into()))?;
    let mut working = [false; 7];
    for item in list {
        let text = item.as_str().ok_or_else(|| CmdError::Params("`weekdays` holds weekday names, e.g. \"Mon\"".into()))?;
        let lower = text.trim().to_lowercase();
        let i = (0..7)
            .find(|&i| WEEKDAYS.get(i).is_some_and(|w| w.to_lowercase() == lower) || WEEKDAY_NAMES.get(i).is_some_and(|w| *w == lower))
            .ok_or_else(|| {
                let text: String = text.chars().take(20).collect();
                CmdError::Params(format!("`{text}` is not a weekday; expected one of {}", WEEKDAYS.join(", ")))
            })?;
        if let Some(w) = working.get_mut(i) {
            *w = true;
        }
    }
    Ok(working)
}

/// Working times as commands take them: `["8:00-12:00", "13:00-17:00"]`; none is a day off.
fn times_param(v: &Value) -> Result<Vec<model::WorkingTime>, CmdError> {
    let list = v.get("times").and_then(Value::as_array).ok_or_else(|| CmdError::Params("`times` (a list) is required".into()))?;
    if list.len() > model::MAX_WORKING_TIMES {
        return Err(CmdError::Params(format!("a day holds at most {} working times", model::MAX_WORKING_TIMES)));
    }
    let times = list
        .iter()
        .map(|t| {
            let text = t.as_str().ok_or_else(|| CmdError::Params("`times` holds working times, e.g. \"8:00-12:00\"".into()))?;
            Ok(model::parse_working_time(text)?)
        })
        .collect::<Result<Vec<_>, CmdError>>()?;
    model::check_working_times(&times)?;
    Ok(times)
}

fn times(what: &str) -> Value {
    json!({
        "type": "array",
        "items": {"type": "string", "description": "from-to in 24-hour time, e.g. 8:00-12:00"},
        "maxItems": model::MAX_WORKING_TIMES,
        "description": format!("{what}: in order and not overlapping, whole minutes, within 0:00-24:00"),
    })
}

/// Hours as a param, in whole minutes: `7.5` is 450.
fn hours_param(v: &Value, k: &str) -> Result<Option<u32>, CmdError> {
    let Some(h) = v.get(k).and_then(Value::as_f64) else { return Ok(None) };
    let m = h * 60.0;
    if !m.is_finite() || !(0.0..=f64::from(u32::MAX)).contains(&m) || (m - m.round()).abs() > 1e-6 {
        return Err(CmdError::Params(format!("`{k}` must be whole minutes of an hour, e.g. 7.5")));
    }
    Ok(Some(m.round() as u32))
}

/// Names are one line and of a sensible length.
fn name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(255).collect()
}

fn resource_id(what: &str) -> Value {
    json!({"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": format!("the resource's Unique ID (not its row ID){what}")})
}

fn resource_ids(what: &str) -> Value {
    json!({"type": "array", "items": resource_id(""), "description": format!("the resources' Unique IDs (not their row IDs); {what}")})
}

/// The `resource` param of a `calendar.*` command: which calendar it changes.
fn calendar_resource() -> Value {
    resource_id(
        ": a work resource whose own calendar to change (based on the project calendar: leave, part-time working); absent, the project calendar",
    )
}

fn money(what: &str) -> Value {
    json!({"type": "integer", "minimum": 0, "maximum": model::MAX_MONEY, "description": format!("{what}, in whole minor units of the project currency (pence: 1250 is £12.50)")})
}

/// An optional resource Unique ID param; absent (or null) is `None`.
fn opt_resource_param(v: &Value, k: &str) -> Result<Option<ResourceId>, CmdError> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(n) => n
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .map(|n| Some(ResourceId(n)))
            .ok_or_else(|| CmdError::Params(format!("`{k}` must be a resource's Unique ID"))),
    }
}

fn resource_param(v: &Value) -> Result<ResourceId, CmdError> {
    opt_resource_param(v, "id")?.ok_or_else(|| CmdError::Params("`id` (a resource's Unique ID) is required".into()))
}

/// The `ids` param as resource Unique IDs.
fn resource_ids_param(v: &Value) -> Result<Vec<ResourceId>, CmdError> {
    let list = v.get("ids").and_then(Value::as_array).ok_or_else(|| CmdError::Params("`ids` (a list of Unique IDs) is required".into()))?;
    if list.len() > model::MAX_RESOURCES {
        return Err(CmdError::Params(format!("`ids` lists more than {} resources", model::MAX_RESOURCES)));
    }
    list.iter()
        .map(|n| {
            n.as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(ResourceId)
                .ok_or_else(|| CmdError::Params("`ids` must be Unique IDs (whole numbers)".into()))
        })
        .collect()
}

fn colour_schema(what: &str) -> Value {
    let names: Vec<&str> = std::iter::once("Automatic").chain(model::MarkColour::NAMES).collect();
    json!({"type": "string", "enum": names, "description": format!("{what}; Automatic: the usual one; absent: as it is")})
}

/// The colour given as `key`, if one is: `Some(None)` for the usual one.
fn colour_param(v: &Value, key: &str) -> Result<Option<Option<model::MarkColour>>, CmdError> {
    if v.get(key).is_none() {
        return Ok(None);
    }
    let name = str_param(v, key)?;
    Ok(Some(if name.trim().eq_ignore_ascii_case("Automatic") { None } else { Some(model::MarkColour::from_name(name)?) }))
}

/// `work`: hours, or text with a unit; in minutes.
fn work_param(p: &Project, v: &Value) -> Result<i64, CmdError> {
    let text = match v.get("work") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => format!("{n}h"),
        _ => return Err(CmdError::Params("`work` (hours, or text such as 20h) is required".into())),
    };
    Ok(model::parse_work(&text, &p.options)?)
}

/// Whose field a command is about: `table`, Task unless given.
fn table_param(v: &Value) -> Result<FieldTable, CmdError> {
    Ok(v.get("table").map(|_| str_param(v, "table")).transpose()?.map(FieldTable::from_name).transpose()?.unwrap_or(FieldTable::Task))
}

fn field_name() -> Value {
    json!({"type": "string", "description": "a custom field: Text1 to Text30, Number1 to Number20, Flag1 to Flag20, or Cost, Duration, Date, Start, Finish and Outline Code 1 to 10; or the name it was given"})
}

fn field_value() -> Value {
    json!({"type": ["string", "number", "boolean"], "description": "of the field's type: a line of text, a number, true or false, an amount of money, a duration (3d) or a date (YYYY-MM-DD); absent or empty clears it"})
}

/// The value given for `field`, read as if typed, whatever its date.
fn any_field_param(p: &Project, field: model::CustomField, v: &Value) -> Result<Option<model::FieldValue>, CmdError> {
    let text = v.get("value").map_or_else(String::new, |x| x.as_str().map_or_else(|| x.to_string(), str::to_owned));
    Ok(p.parse_field(field, &text)?)
}

/// The value given for `field`, read as if typed.
fn field_param(p: &Project, field: model::CustomField, v: &Value) -> Result<Option<model::FieldValue>, CmdError> {
    let value = any_field_param(p, field, v)?;
    if let Some(model::FieldValue::Date(d)) = value {
        in_limits(d)?;
    }
    Ok(value)
}

/// Up to three fields to sort or group by, for a schema.
fn row_keys(what: &str) -> Value {
    let key = object(
        json!({
            "field": {"type": "string", "description": "as in view.setFilter"},
            "descending": {"type": "boolean", "description": "default false"},
        }),
        &["field"],
    );
    json!({"type": "array", "items": key, "maxItems": model::MAX_KEYS, "description": what})
}

/// Param `by`: the fields to sort or group by.
fn keys_param(p: &Project, v: &Value) -> Result<Vec<model::RowKey>, CmdError> {
    let list = v.get("by").and_then(Value::as_array).into_iter().flatten().take(model::MAX_KEYS.saturating_add(1));
    let key = |k: &Value| {
        Ok(model::RowKey {
            field: p.row_field_named(str_param(k, "field")?)?,
            descending: k.get("descending").and_then(Value::as_bool).unwrap_or(false),
        })
    };
    list.map(key).collect()
}

/// One level of a code mask, for a schema.
fn mask_level() -> Value {
    object(
        json!({
            "type": {"type": "string", "enum": model::CodeKind::NAMES},
            "length": {"type": "integer", "minimum": 0, "maximum": 255, "description": "its characters; 0, or absent, for any number"},
            "separator": {"type": "string", "description": "between it and the next level; a full stop unless given"},
        }),
        &["type"],
    )
}

/// Param `mask`: a code mask's levels.
fn mask_param(v: &Value) -> Result<Vec<model::MaskLevel>, CmdError> {
    let list = v.get("mask").and_then(Value::as_array).into_iter().flatten();
    let level = |x: &Value| {
        let separator = x.get("separator").and_then(Value::as_str).unwrap_or(".").to_owned();
        let length = x.get("length").map_or(0, |n| n.as_u64().and_then(|n| u8::try_from(n).ok()).unwrap_or(u8::MAX));
        Ok(model::MaskLevel { kind: model::CodeKind::from_name(str_param(x, "type")?)?, length, separator })
    };
    list.take(model::MAX_CODE_LEVELS.saturating_add(1)).map(level).collect()
}

/// A field's list as `project.setFieldList` has it.
fn lookup_param(p: &Project, table: FieldTable, field: model::CustomField, v: &Value) -> Result<model::Lookup, CmdError> {
    let list = |k: &str| v.get(k).and_then(Value::as_array).into_iter().flatten();
    let on = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
    let number = |x: &Value, k: &str, none: u8| x.get(k).map_or(none, |n| n.as_u64().and_then(|n| u8::try_from(n).ok()).unwrap_or(u8::MAX));
    let mut lookup = model::Lookup { only_listed: on("onlyListed"), leaf_only: on("leafOnly"), ..Default::default() };
    for x in list("values").take(model::MAX_LOOKUP.saturating_add(1)) {
        // One listed already may have a date from before the limits.
        let listed = |value: &model::FieldValue| p.fields(table).get(&field).is_some_and(|s| s.lookup.values.iter().any(|l| l.value == *value));
        let value = match any_field_param(p, field, x)? {
            Some(value) if listed(&value) => Some(value),
            _ => field_param(p, field, x)?,
        };
        let value = value.ok_or_else(|| CmdError::Params("a listed value is empty".into()))?;
        let description = x.get("description").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        lookup.values.push(model::LookupValue { value, description, level: number(x, "level", 1) });
    }
    lookup.mask = mask_param(v)?;
    Ok(lookup)
}

/// Where a fever chart zone begins.
fn lines(which: &str) -> Value {
    json!({"type": "array", "items": {"type": "integer", "minimum": 0, "maximum": 100}, "minItems": 2, "maxItems": 2, "description": format!("the percent of a buffer used where {which} begins on the fever chart: with none of the chain done, and with all of it")})
}

/// The params of a simulation.
fn simulation() -> Value {
    json!({
        "runs": {"type": "integer", "minimum": 100, "maximum": model::MAX_RUNS, "description": "how many times to work the plan out"},
        "seed": {"type": "integer", "minimum": 0, "maximum": u32::MAX, "description": "the same seed gives the same answer"},
        "distribution": {"type": "string", "enum": model::Spread::NAMES, "description": "how a task's durations fall between focused and safe"},
    })
}

/// Whether `project.update` is to keep a progress record too.
fn records(v: &Value) -> bool {
    v.get("record").and_then(Value::as_bool).unwrap_or(false)
}

/// The critical chain's settings: the project's own, with those given in place.
fn chain_settings(p: &Project, v: &Value) -> Result<model::ChainSettings, CmdError> {
    let mut s = p.chain.as_ref().map(|c| c.settings.clone()).unwrap_or_default();
    if v.get("sizing").is_some() {
        s.sizing = model::Sizing::from_name(str_param(v, "sizing")?)?;
    }
    if v.get("distribution").is_some() {
        s.spread = model::Spread::from_name(str_param(v, "distribution")?)?;
    }
    for (k, to) in [("percent", &mut s.percent), ("target", &mut s.target), ("focus", &mut s.focus)] {
        if v.get(k).is_some() {
            *to = u8::try_from(int_param(v, k)?).map_err(|_| CmdError::Params(format!("`{k}` is a percent")))?;
        }
    }
    if v.get("runs").is_some() {
        s.runs = u32::try_from(int_param(v, "runs")?).map_err(|_| CmdError::Params("`runs` is out of range".into()))?;
    }
    if v.get("seed").is_some() {
        s.seed = u64::try_from(int_param(v, "seed")?).map_err(|_| CmdError::Params("`seed` is out of range".into()))?;
    }
    if v.get("minimum").is_some() {
        s.minimum = duration_at(p, v, "minimum")?.0;
    }
    if let Some(on) = v.get("wholeDays").and_then(Value::as_bool) {
        s.whole_days = on;
    }
    if v.get("milestones").is_some() {
        s.milestones = ids_at(v, "milestones")?.into_iter().collect();
    }
    for (k, to) in [("yellow", &mut s.yellow), ("red", &mut s.red)] {
        if let Some(list) = v.get(k).and_then(Value::as_array) {
            let two: Vec<u8> = list.iter().filter_map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok())).collect();
            *to = two.try_into().map_err(|_| CmdError::Params(format!("`{k}` is two percents")))?;
        }
    }
    s.check()?;
    Ok(s)
}

/// `runs`, refused when a plan this size would take minutes over them.
fn simulated_runs(p: &Project, runs: u32) -> Result<u32, CmdError> {
    let size = p.tasks.len().saturating_add(p.assignments.len()).max(1);
    let most = 20_000_000 / size;
    if usize::try_from(runs).unwrap_or(usize::MAX) > most.max(100) {
        return Err(CmdError::Params(format!("a plan this size takes at most {} runs", most.max(100))));
    }
    Ok(runs)
}

/// Leveling Options, those not given as `kept` has them.
fn level_options(v: &Value, kept: &model::LevelOptions) -> Result<model::LevelOptions, CmdError> {
    let day = |k: &str, kept| if v.get(k).is_some() { date_param(v, k).map(Some) } else { Ok(kept) };
    let on = |k: &str, kept| v.get(k).and_then(Value::as_bool).unwrap_or(kept);
    let name = |k: &str| v.get(k).map(|_| str_param(v, k)).transpose();
    let id = |n: &Value| {
        let n = n.as_u64().and_then(|n| u32::try_from(n).ok());
        n.map(model::ResourceId).ok_or_else(|| CmdError::Params("`resources` takes resource numbers".into()))
    };
    Ok(model::LevelOptions {
        automatic: on("automatic", kept.automatic),
        basis: name("basis")?.map(model::LevelBasis::from_name).transpose()?.unwrap_or(kept.basis),
        order: name("order")?.map(model::LevelOrder::from_name).transpose()?.unwrap_or(kept.order),
        from: day("start", kept.from)?,
        to: day("finish", kept.to)?,
        within_slack: on("withinSlack", kept.within_slack),
        resources: match v.get("resources").and_then(Value::as_array) {
            Some(ids) => ids.iter().map(id).collect::<Result<_, _>>()?,
            None => kept.resources.clone(),
        },
        // None named is not every task.
        tasks: match v.get("tasks").map(|_| ids_at(v, "tasks")).transpose()? {
            Some(ids) if ids.is_empty() => return Err(CmdError::Params("`tasks` names none: leave it out to level them all".into())),
            ids => ids.unwrap_or_default(),
        },
        proposed: on("proposed", kept.proposed),
        keep_delays: on("keepDelays", kept.keep_delays),
        whole_tasks: !on("individualAssignments", !kept.whole_tasks),
        no_splits: !on("split", !kept.no_splits),
        manual: on("manualTasks", kept.manual),
    })
}

/// The params both levelling commands take; `unless` says what one not given is.
fn level_params(unless: &str) -> Value {
    let on = |what: &str| json!({"type": "boolean", "description": format!("{what}; {unless}")});
    json!({
        "basis": {"type": "string", "enum": model::LevelBasis::NAMES, "description": format!("how much of a resource's time is looked at together; {unless}")},
        "order": {"type": "string", "enum": model::LevelOrder::NAMES, "description": format!("which of the tasks that clash is delayed; {unless}")},
        "start": {"type": "string", "format": "date", "description": format!("YYYY-MM-DD: only overallocations from this day; {unless}")},
        "finish": {"type": "string", "format": "date", "description": format!("YYYY-MM-DD: only overallocations up to this day; {unless}")},
        "withinSlack": on("delay no task past its slack, so the project's finish stays"),
        "resources": {"type": "array", "items": resource_id(" to level; none in the list for all of them"), "maxItems": 1000},
        "proposed": on("level resources with the Proposed booking type too"),
        "keepDelays": on("add to the levelling delays there are instead of clearing them first"),
        "individualAssignments": on("false to move tasks whole, not one resource's work on them"),
        "split": on("false to delay tasks and never split them"),
        "manualTasks": on("move manually scheduled tasks too: the dates typed on them, which Clear Leveling doesn't put back"),
    })
}

/// A percentage as units: the number exactly as written (`37.5`), never through a float.
fn percent_param(v: &Value, k: &str) -> Result<u32, CmdError> {
    let n = v.get(k).and_then(Value::as_number).ok_or_else(|| CmdError::Params(format!("`{k}` must be a number")))?;
    Ok(model::parse_units(&n.to_string())?)
}

/// What `task.clear` clears.
const CLEARED: [&str; 4] = ["Formatting", "Notes", "Hyperlinks", "All"];

/// The fields `resource.set` was given, in the order it applies them: the type first, so the
/// others are checked against the new type.
fn resource_fields(v: &Value) -> Result<Vec<ResourceField>, CmdError> {
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let amount = |k: &str| v.get(k).and_then(Value::as_i64);
    let mut out = Vec::new();
    if let Some(t) = text("type") {
        out.push(ResourceField::Type(model::ResourceType::from_name(t)?));
    }
    if let Some(s) = text("initials") {
        out.push(ResourceField::Initials(s.into()));
    }
    if let Some(s) = text("group") {
        out.push(ResourceField::Group(s.into()));
    }
    if v.get("maxUnits").is_some() {
        out.push(ResourceField::MaxUnits(percent_param(v, "maxUnits")?));
    }
    if let Some(s) = text("materialLabel") {
        out.push(ResourceField::MaterialLabel(s.into()));
    }
    if let Some(n) = amount("standardRate") {
        out.push(ResourceField::StandardRate(n));
    }
    if let Some(n) = amount("overtimeRate") {
        out.push(ResourceField::OvertimeRate(n));
    }
    if let Some(n) = amount("costPerUse") {
        out.push(ResourceField::CostPerUse(n));
    }
    if let Some(a) = text("accrueAt") {
        out.push(ResourceField::AccrueAt(model::AccrueAt::from_name(a)?));
    }
    if let Some(s) = text("email") {
        out.push(ResourceField::Email(s.into()));
    }
    if let Some(s) = text("logon") {
        out.push(ResourceField::Logon(s.into()));
    }
    if let Some(s) = text("code") {
        out.push(ResourceField::Code(s.into()));
    }
    if let Some(b) = text("booking") {
        out.push(ResourceField::Proposed(b == "Proposed"));
    }
    type Mark = fn(bool) -> ResourceField;
    for (k, f) in [
        ("generic", ResourceField::Generic as Mark),
        ("inactive", ResourceField::Inactive),
        ("budget", ResourceField::Budget),
        ("canLevel", ResourceField::CanLevel),
    ] {
        out.extend(v.get(k).and_then(Value::as_bool).map(f));
    }
    if let Some(s) = text("budgetAmount") {
        out.push(ResourceField::BudgetAmount(s.into()));
    }
    if let Some(s) = text("notes") {
        out.push(ResourceField::Notes(s.into()));
    }
    if let Some(h) = v.get("hyperlink") {
        out.push(ResourceField::Hyperlink(link_param(h)));
    }
    Ok(out)
}

/// A hyperlink given as an object.
fn link_param(h: &Value) -> model::Hyperlink {
    let part = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    model::Hyperlink { text: part("display"), address: part("address"), sub_address: part("subAddress") }
}

/// The tasks and resource of an `assignment.*` command: `task` (one Unique ID) or `tasks` (a
/// list, as the Assign Resources dialog sends a selection), never both; each task must exist.
/// A task listed twice counts once.
fn assignment_params(p: &Project, v: &Value) -> Result<(Vec<TaskId>, ResourceId), CmdError> {
    let resource = opt_resource_param(v, "resource")?.ok_or_else(|| CmdError::Params("`resource` (a resource's Unique ID) is required".into()))?;
    let tasks = match (opt_id_param(v, "task")?, v.get("tasks")) {
        (Some(_), Some(_)) => return Err(CmdError::Params("give `task` or `tasks`, not both".into())),
        (Some(t), None) => vec![t],
        (None, Some(list)) => {
            let list = list.as_array().ok_or_else(|| CmdError::Params("`tasks` must be a list of Unique IDs".into()))?;
            if list.len() > model::MAX_TASKS {
                return Err(CmdError::Params(format!("`tasks` lists more than {} tasks", model::MAX_TASKS)));
            }
            let mut out: Vec<TaskId> = Vec::with_capacity(list.len());
            for n in list {
                let t = n
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .map(TaskId)
                    .ok_or_else(|| CmdError::Params("`tasks` must be Unique IDs (whole numbers)".into()))?;
                if !out.contains(&t) {
                    out.push(t);
                }
            }
            out
        }
        (None, None) => return Err(CmdError::Params("`task` (a task's Unique ID) or `tasks` (a list of them) is required".into())),
    };
    if tasks.is_empty() {
        return Err(CmdError::Params("`tasks` lists no task".into()));
    }
    for t in &tasks {
        p.task(*t)?;
    }
    Ok((tasks, resource))
}

/// Of `tasks`, those the resource is (`true`) or isn't (`false`) assigned to.
fn holding(p: &Project, tasks: &[TaskId], resource: ResourceId, assigned: bool) -> Vec<TaskId> {
    tasks.iter().copied().filter(|t| p.assignments_of(*t).any(|a| a.resource == resource) == assigned).collect()
}

/// The `task`/`tasks` pair of an `assignment.*` command's schema.
fn assignment_tasks(what: &str) -> Value {
    json!({
        "task": task_id(),
        "tasks": {"type": "array", "items": task_id(), "description": format!("instead of `task`: the selected tasks' Unique IDs, changed together as one undo step; {what}")},
    })
}

/// An `assignment.*` schema: `task` or `tasks`, `resource`, and these other properties.
fn assignment_schema(what: &str, more: Value, required: &[&str]) -> Value {
    let mut props = assignment_tasks(what);
    if let (Some(props), Some(more)) = (props.as_object_mut(), more.as_object()) {
        props.insert("resource".into(), resource_id(""));
        props.extend(more.clone());
    }
    object(props, required)
}

/// The `units` param read for the resource's type; `None` when absent.
fn units_param(p: &Project, resource: ResourceId, v: &Value) -> Result<Option<model::Units>, CmdError> {
    let Some(text) = v.get("units").and_then(Value::as_str) else { return Ok(None) };
    Ok(Some(model::parse_assignment_units(p.resource(resource)?.kind, text, &p.currency, p.options.units_format)?))
}

fn units(what: &str) -> Value {
    json!({"type": "string", "description": format!("{what}; as the Resource Names column writes them: a work resource's share of its working time (50%; a bare number is a percent, or a decimal such as 0.5 when the project shows assignment units as decimals), a material's quantity, fixed (5 tons) or per time (2 tons/d, with m, h, d, w or mo), or a cost resource's amount in the project currency (£200)")})
}

/// Most headings `view.setColumns` reads: every column and Task Name and ID, with room for repeats.
const MAX_COLUMN_NAMES: usize = 200;

const COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        id: "project.rename",
        label: "Rename Project",
        effect: Effect::Edit,
        schema: || object(json!({"name": {"type": "string"}}), &["name"]),
        run: |p, v| {
            p.name = name(str_param(v, "name")?);
            Ok(())
        },
    },
    CommandSpec {
        id: "project.setStart",
        label: "Project Start Date",
        effect: Effect::Edit,
        schema: || object(json!({"date": date()}), &["date"]),
        run: |p, v| {
            let start = date_param(v, "date")?;
            p.schedule_from_finish(None)?;
            p.start = start;
            Ok(())
        },
    },
    CommandSpec {
        id: "project.setFinish",
        label: "Project Finish Date",
        effect: Effect::Edit,
        schema: || object(json!({"date": date()}), &["date"]),
        run: |p, v| {
            let finish = date_param(v, "date")?;
            Ok(p.schedule_from_finish(Some(finish))?)
        },
    },
    CommandSpec {
        id: "project.move",
        label: "Move Project",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "date": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the project's new start (its new finish, when it is scheduled from its finish). Constraint dates and manually scheduled dates move by as many days; actual dates and baselines stay"},
                    "deadlines": {"type": "boolean", "description": "whether deadlines move too; default false"},
                }),
                &["date"],
            )
        },
        run: |p, v| Ok(p.move_to(date_param(v, "date")?, v.get("deadlines").and_then(Value::as_bool).unwrap_or(false))?),
    },
    CommandSpec {
        id: "project.startOver",
        label: "Start Over",
        effect: Effect::Destructive,
        schema: || {
            object(
                json!({"date": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the project's new start (its new finish, when it is scheduled from its finish). Every task's progress and baselines go, and constraints, deadlines and manually scheduled dates move with it: a new plan from an old one"}}),
                &["date"],
            )
        },
        run: |p, v| {
            let date = any_date_param(v, "date")?;
            // Its own is no new date: a plan from before the limits starts over where it was.
            let own = date == p.start || Some(date) == p.finish;
            Ok(p.start_over(if own { date } else { in_limits(date)? })?)
        },
    },
    CommandSpec {
        id: "project.setStatusDate",
        label: "Status Date",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"date": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the date progress is reported as of; leave out to clear"}}),
                &[],
            )
        },
        run: |p, v| {
            let day = v.get("date").map(|_| date_param(v, "date")).transpose()?;
            if day != p.status_date {
                // How the critical chain's buffers stood on the date it leaves.
                p.keep_readings()?;
            }
            p.status_date = day;
            Ok(())
        },
    },
    CommandSpec {
        id: "project.update",
        label: "Update Project",
        // Destructive when it records over a progress record: [`Session::effect`].
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "record": {"type": "boolean", "description": "keep a progress record of the plan as it then is, for the status date (as progress.record), in place of the one it has; not with rescheduleAfter; default false"},
                    "wholeOnly": {"type": "boolean", "description": "set only the tasks that finish by the status date, to 100%, and none part done; default false"},
                    "rescheduleAfter": {"type": "string", "format": "date", "description": "YYYY-MM-DD: instead, starts the work not done yet after this day: a task in progress is split there, and one not started gets a Start No Earlier Than of the day after unless it has another kind of constraint. Needs no status date"},
                    "tasks": ids_for("the selected tasks (a summary stands for its subtasks); absent, the whole project. Each gets the % complete scheduled through the end of the status date: complete if it finishes by then, the working time up to it done if it starts before; progress already entered is never lowered")}),
                &[],
            )
        },
        run: |p, v| {
            let tasks = scope_param(v)?;
            let schedule = model::schedule(p)?;
            if v.get("rescheduleAfter").is_some() {
                if records(v) {
                    return Err(CmdError::Params("give `rescheduleAfter` or `record`, not both".into()));
                }
                return Ok(p.reschedule_after(&schedule, tasks.as_deref(), date_param(v, "rescheduleAfter")?)?);
            }
            let whole = v.get("wholeOnly").and_then(Value::as_bool).unwrap_or(false);
            p.update_progress(&schedule, tasks.as_deref(), whole)?;
            if records(v) {
                p.record_progress()?;
            }
            Ok(())
        },
    },
    CommandSpec { id: "report.create", label: "New Report", effect: Effect::Edit, schema: reports::create_schema, run: reports::create },
    CommandSpec { id: "report.copy", label: "Copy Report", effect: Effect::Edit, schema: reports::copy_schema, run: reports::copy },
    CommandSpec { id: "report.set", label: "Report Settings", effect: Effect::Edit, schema: reports::set_schema, run: reports::set },
    CommandSpec { id: "report.delete", label: "Delete Report", effect: Effect::Destructive, schema: reports::delete_schema, run: reports::delete },
    CommandSpec { id: "report.addObjects", label: "Add to Report", effect: Effect::Edit, schema: reports::add_schema, run: reports::add },
    CommandSpec {
        id: "app.checkForUpdates",
        label: "Check for Updates",
        effect: Effect::Read,
        schema: || object(json!({}), &[]),
        run: |_, _| Ok(()),
    },
    CommandSpec { id: "project.checkSpelling", label: "Spelling", effect: Effect::Read, schema: spelling::check_schema, run: |_, _| Ok(()) },
    CommandSpec { id: "spelling.addWord", label: "Add to Dictionary", effect: Effect::File, schema: spelling::add_schema, run: |_, _| Ok(()) },
    CommandSpec { id: "library.save", label: "Save to Library", effect: Effect::File, schema: library::save_schema, run: |_, _| Ok(()) },
    CommandSpec { id: "library.use", label: "Use Library Report", effect: Effect::Edit, schema: library::use_schema, run: |_, _| Ok(()) },
    CommandSpec { id: "library.rename", label: "Rename Library Report", effect: Effect::File, schema: library::rename_schema, run: |_, _| Ok(()) },
    CommandSpec { id: "library.delete", label: "Delete Library Report", effect: Effect::File, schema: library::name_schema, run: |_, _| Ok(()) },
    CommandSpec {
        id: "report.saveFile",
        label: "Save Report to a File",
        effect: Effect::File,
        schema: library::save_file_schema,
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "report.openFile",
        label: "Open Report from a File",
        effect: Effect::Edit,
        schema: library::open_file_schema,
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "report.copyFrom",
        label: "Copy Report from Another Plan",
        effect: Effect::Edit,
        schema: library::copy_schema,
        run: |_, _| Ok(()),
    },
    CommandSpec { id: "report.addPicture", label: "Add Picture to Report", effect: Effect::Edit, schema: pictures::add_schema, run: |_, _| Ok(()) },
    // The linked pictures of every report become the plan's own.
    CommandSpec { id: "report.includeLinks", label: "Include Linked Pictures", effect: Effect::Edit, schema: no_params, run: |_, _| Ok(()) },
    CommandSpec { id: "report.setObject", label: "Change Report Object", effect: Effect::Edit, schema: reports::change_schema, run: reports::change },
    CommandSpec {
        id: "report.arrange",
        label: "Arrange Report Objects",
        effect: Effect::Edit,
        schema: reports::arrange_schema,
        run: reports::arrange,
    },
    CommandSpec {
        id: "report.deleteObjects",
        label: "Delete Report Objects",
        effect: Effect::Destructive,
        schema: reports::remove_schema,
        run: reports::remove,
    },
    CommandSpec {
        id: "progress.record",
        label: "Record Progress",
        // Destructive over a record the status date has: [`Session::effect`].
        effect: Effect::Edit,
        schema: no_params,
        run: |p, _| Ok(p.record_progress()?),
    },
    CommandSpec {
        id: "progress.deleteRecord",
        label: "Delete Progress Record",
        effect: Effect::Destructive,
        schema: || {
            object(
                json!({"date": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the status date the record is for; the others stay as they are"}}),
                &["date"],
            )
        },
        run: |p, v| Ok(p.delete_record(any_date_param(v, "date")?)?),
    },
    CommandSpec {
        id: "project.setOptions",
        label: "Project Options",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "hoursPerDay": {"type": "number", "minimum": 1, "maximum": 24, "description": "working hours in a day (d); default 8; whole minutes, e.g. 7.5"},
                    "hoursPerWeek": {"type": "number", "minimum": 1, "maximum": 168, "description": "working hours in a week (w); default 40; whole minutes"},
                    "daysPerMonth": {"type": "integer", "minimum": 1, "maximum": 31, "description": "working days in a month (mo); default 20"},
                    "currency": {"type": "string", "description": "the project's one currency, as its ISO 4217 code (GBP, the default; EUR, USD, JPY, BHD…). No exchange rates: amounts keep their value, rounded half to even when the new currency has fewer decimal places. A known code brings its symbol and decimal places"},
                    "currencySymbol": {"type": "string", "description": "the symbol amounts show with (£, €, $, CHF); at most 8 characters, no digits, signs, commas or full stops. Absent: the currency's own"},
                    "currencyDigits": {"type": "integer", "minimum": 0, "maximum": model::MAX_CURRENCY_DIGITS, "description": "decimal places of the currency's minor unit (2 for pence, 0 for yen, 3 for fils). Absent: the currency's own"},
                    "currencySymbolPosition": {"type": "string", "enum": model::SymbolPosition::NAMES, "description": "where the symbol goes: £5, 5£, £ 5 or 5 £; default Before"},
                    "defaultStandardRate": {"type": "integer", "minimum": 0, "description": "what a new work resource costs an hour, in minor units of the currency the plan has before any change made here; default 0"},
                    "defaultOvertimeRate": {"type": "integer", "minimum": 0, "description": "what a new work resource's hour of overtime costs, in the same units; default 0"},
                    "defaultFixedCostAccrual": {"type": "string", "enum": model::AccrueAt::NAMES, "description": "when a new task's fixed cost is spent; default Prorated"},
                    "moveCompletedBack": {"type": "boolean", "description": "entering progress on work planned after the status date moves the done part back to end there; default false"},
                    "moveRemainingBack": {"type": "boolean", "description": "with moveCompletedBack: the rest then starts there too; default false"},
                    "moveRemainingForward": {"type": "boolean", "description": "entering progress on work planned before the status date moves the rest forward to start there; default false"},
                    "moveCompletedForward": {"type": "boolean", "description": "with moveRemainingForward: the done part then ends there too; default false"},
                    "splitInProgress": {"type": "boolean", "description": "a task in progress may be split to move the rest of it; default true"},
                    "calculateActualCosts": {"type": "boolean", "description": "actual costs are worked out from the work done, and typed only on complete tasks; false: they are always typed. True clears those typed. Default true"},
                    "spreadActualCosts": {"type": "boolean", "description": "day by day, a typed actual cost is spread up to the status date, not just over the days work is done; default false"},
                    "spreadPercentComplete": {"type": "boolean", "description": "day by day, the work done is spread up to the status date, not taken as the first planned; default false"},
                    "defaultTaskType": {"type": "string", "enum": model::TaskType::NAMES, "description": "the type new tasks get; default Fixed Units"},
                    "newTasksEffortDriven": {"type": "boolean", "description": "whether new tasks are effort-driven; default false (new Fixed Work tasks always are)"},
                    "newTasksManual": {"type": "boolean", "description": "whether new tasks are manually scheduled; default false"},
                    "newTasksEstimated": {"type": "boolean", "description": "whether a new task's duration is marked as an estimate (1d?) until one is typed; default false"},
                    "earnedValueBaseline": {"type": "integer", "minimum": 0, "maximum": 10, "description": "the baseline earned value is measured against; default 0"},
                    "criticalSlack": {"type": "integer", "minimum": 0, "maximum": model::MAX_CRITICAL_SLACK, "description": "tasks with this many days of total slack or fewer are critical; default 0"},
                    "multipleCriticalPaths": {"type": "boolean", "description": "every chain of tasks has a critical path of its own; default false, only the one to the project's finish"},
                    "honourConstraints": {"type": "boolean", "description": "a task's constraint date wins over its links; default true. False: links win, and a date missed shows as negative slack"},
                    "autolink": {"type": "boolean", "description": "a task inserted or moved between two tasks linked Finish-to-Start joins the chain, and one moved or deleted leaves it joined up; default false"},
                    "newTasksStartToday": {"type": "boolean", "description": "new tasks start no earlier than today, where the program knows the date, not at the project's start; default false"},
                    "spelling": {"type": "string", "enum": model::PlanSpelling::NAMES, "description": "the spelling its texts are checked for; Automatic, the default, is the program's own language, and Off is for a plan in another one"},
                    "weekStartsOn": {"type": "string", "enum": WEEKDAYS, "description": "the first day of the week in the views; default Mon"},
                    "fiscalYearStarts": {"type": "integer", "minimum": 1, "maximum": 12, "description": "the fiscal year's first month; default 1, January"},
                    "fiscalYearByStart": {"type": "boolean", "description": "a fiscal year is named after the year it starts in, not the one it ends in; default false"},
                    "newTasksPhysicalPercent": {"type": "boolean", "description": "whether a new task's earned value is by its physical % complete; default false (its % complete)"},
                    "durationsIn": {"type": "string", "enum": model::DurationUnit::ENTRY.map(|(_, n)| n), "description": "the unit of durations and lags typed as text without one, and of new tasks' durations; default Days. A duration given as a number is days whatever this is"},
                    "workIn": {"type": "string", "enum": model::DurationUnit::ENTRY.map(|(_, n)| n), "description": "the unit work shows in, and of work typed as text without one; default Hours. Work given as a number is hours whatever this is"},
                    "unitLabels": unit_labels_schema(),
                    "assignmentUnitsAs": {"type": "string", "enum": model::UnitsFormat::NAMES, "description": "how work assignment units and Max Units show: Percentage (50%, the default) or Decimal (0.5); a bare number typed for units reads the same way, a number with % is always a percentage"},
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut o = p.options;
            if let Some(m) = hours_param(v, "hoursPerDay")? {
                o.minutes_per_day = m;
            }
            if let Some(m) = hours_param(v, "hoursPerWeek")? {
                o.minutes_per_week = m;
            }
            if let Some(d) = v.get("daysPerMonth").and_then(Value::as_i64) {
                o.days_per_month = u32::try_from(d).map_err(|_| CmdError::Params("`daysPerMonth` must be between 1 and 31".into()))?;
            }
            if let Some(t) = v.get("defaultTaskType").and_then(Value::as_str) {
                o.task_type = model::TaskType::from_name(t)?;
            }
            if let Some(e) = v.get("newTasksEffortDriven").and_then(Value::as_bool) {
                o.effort_driven = e;
            }
            if let Some(m) = v.get("newTasksManual").and_then(Value::as_bool) {
                o.manual = m;
            }
            if let Some(e) = v.get("newTasksEstimated").and_then(Value::as_bool) {
                o.estimated = e;
            }
            if let Some(f) = v.get("assignmentUnitsAs").and_then(Value::as_str) {
                o.units_format = model::UnitsFormat::from_name(f)?;
            }
            for (key, unit) in [("durationsIn", &mut o.duration_unit), ("workIn", &mut o.work_unit)] {
                if v.get(key).is_some() {
                    *unit = model::DurationUnit::from_entry_name(str_param(v, key)?)?;
                }
            }
            if let Some(labels) = v.get("unitLabels") {
                for (i, (unit, words)) in o.labels.each().into_iter().zip(model::UnitLabels::WORDS) {
                    let Some(typed) = labels.get(unit.entry_name()) else { continue };
                    let at = words.iter().position(|w| typed == w).and_then(|i| u8::try_from(i).ok());
                    *i = at.ok_or_else(|| CmdError::Params(format!("the label for {} is {}", unit.entry_name(), words.join(", "))))?;
                }
                if let Some(space) = labels.get("Space").and_then(Value::as_bool) {
                    o.labels.space = space;
                }
            }
            if let Some(s) = v.get("spelling").and_then(Value::as_str).and_then(model::PlanSpelling::from_name) {
                o.spelling = s;
            }
            if let Some(b) = v.get("earnedValueBaseline").and_then(Value::as_i64) {
                o.earned_baseline = u8::try_from(b).map_err(|_| CmdError::Params("`earnedValueBaseline` must be between 0 and 10".into()))?;
            }
            if v.get("criticalSlack").is_some() {
                o.critical_slack = u32::try_from(int_param(v, "criticalSlack")?).unwrap_or(u32::MAX);
            }
            if let Some(b) = v.get("multipleCriticalPaths").and_then(Value::as_bool) {
                o.multiple_critical = b;
            }
            let on = |key: &str, was: bool| v.get(key).and_then(Value::as_bool).unwrap_or(was);
            o.soft_constraints = !on("honourConstraints", !o.soft_constraints);
            o.autolink = on("autolink", o.autolink);
            o.new_on_today = on("newTasksStartToday", o.new_on_today);
            let m = &mut o.status_moves;
            m.completed_back = on("moveCompletedBack", m.completed_back);
            m.remaining_back = on("moveRemainingBack", m.remaining_back);
            m.remaining_forward = on("moveRemainingForward", m.remaining_forward);
            m.completed_forward = on("moveCompletedForward", m.completed_forward);
            o.whole_in_progress = !on("splitInProgress", !o.whole_in_progress);
            o.actual_costs.spread_cost = on("spreadActualCosts", o.actual_costs.spread_cost);
            o.actual_costs.spread_percent = on("spreadPercentComplete", o.actual_costs.spread_percent);
            if v.get("defaultStandardRate").is_some() {
                o.standard_rate = int_param(v, "defaultStandardRate")?;
            }
            if v.get("defaultOvertimeRate").is_some() {
                o.overtime_rate = int_param(v, "defaultOvertimeRate")?;
            }
            if let Some(a) = v.get("defaultFixedCostAccrual").and_then(Value::as_str) {
                o.fixed_cost_accrual = model::AccrueAt::from_name(a)?;
            }
            if v.get("weekStartsOn").is_some() {
                let day = str_param(v, "weekStartsOn")?;
                let at = WEEKDAYS.iter().position(|d| *d == day).and_then(|i| u8::try_from(i).ok());
                o.periods.week_start = at.ok_or_else(|| CmdError::Params("`weekStartsOn` must be Mon to Sun".into()))?;
            }
            if v.get("fiscalYearStarts").is_some() {
                o.periods.fiscal_month = u8::try_from(int_param(v, "fiscalYearStarts")?).unwrap_or(0);
            }
            if let Some(b) = v.get("fiscalYearByStart").and_then(Value::as_bool) {
                o.periods.fiscal_by_start = b;
            }
            if let Some(b) = v.get("newTasksPhysicalPercent").and_then(Value::as_bool) {
                o.earned_physical = b;
            }
            o.check()?;
            p.options = o;
            if let Some(on) = v.get("calculateActualCosts").and_then(Value::as_bool) {
                p.set_actual_costs_by_hand(!on)?;
            }
            let symbol = v.get("currencySymbol").and_then(Value::as_str);
            let digits = match v.get("currencyDigits").and_then(Value::as_i64) {
                Some(d) => Some(
                    u32::try_from(d)
                        .map_err(|_| CmdError::Params(format!("`currencyDigits` must be between 0 and {}", model::MAX_CURRENCY_DIGITS)))?,
                ),
                None => None,
            };
            let position = v.get("currencySymbolPosition").and_then(Value::as_str).map(model::SymbolPosition::from_name).transpose()?;
            if v.get("currency").is_some() || symbol.is_some() || digits.is_some() || position.is_some() {
                // A symbol or places alone keep the code; a new code alone brings its own.
                let code = v.get("currency").and_then(Value::as_str);
                let same = code.is_none_or(|c| c.trim().eq_ignore_ascii_case(&p.currency.code));
                let (symbol, digits) =
                    if same { (symbol.or(Some(p.currency.symbol.as_str())), digits.or(Some(p.currency.digits))) } else { (symbol, digits) };
                let mut c = model::Currency::new(code.unwrap_or(&p.currency.code), symbol, digits)?;
                c.position = position.unwrap_or(p.currency.position);
                p.set_currency(c)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "project.level",
        label: "Level All",
        effect: Effect::Edit,
        schema: || {
            let mut params = level_params("as the plan's Leveling Options have it unless given");
            params["tasks"] = ids_for("the only ones to delay; all of them unless given");
            object(params, &[])
        },
        run: |p, v| {
            p.level_with(&level_options(v, &p.leveling)?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "project.setLeveling",
        label: "Leveling Options",
        effect: Effect::Edit,
        schema: || {
            let mut params = level_params("Level All's usual unless given");
            params["automatic"] = json!({"type": "boolean", "description": "level after each edit that leaves an overallocation, in the same undo step, which slows a large plan; off unless given"});
            object(params, &[])
        },
        run: |p, v| Ok(p.set_leveling(level_options(v, &model::LevelOptions::default())?)?),
    },
    CommandSpec {
        id: "project.clearLeveling",
        label: "Clear Leveling",
        effect: Effect::Edit,
        schema: no_params,
        run: |p, _| {
            p.clear_leveling();
            Ok(())
        },
    },
    CommandSpec {
        id: "task.add",
        label: "New Task",
        effect: Effect::Edit,
        schema: || {
            let day = |what: &str| json!({"type": "string", "format": "date", "description": format!("YYYY-MM-DD: the {what} day it is worked; both together set its duration, whatever `duration` says")});
            object(json!({"name": {"type": "string"}, "duration": duration(), "start": day("first"), "finish": day("last")}), &[])
        },
        run: |p, v| {
            if v.get("start").or(v.get("finish")).is_some() {
                let n = v.get("name").and_then(Value::as_str).map_or_else(|| "New task".to_owned(), name);
                p.add_task_on(n, date_param(v, "start")?, date_param(v, "finish")?)?;
                return Ok(());
            }
            let n = v.get("name").and_then(Value::as_str).map_or_else(|| "New task".to_owned(), name);
            let (duration, unit) = duration_param(p, v, Some(1))?;
            let id = p.add_task(n, duration)?;
            new_duration(p, id, unit, v)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.insert",
        label: "Insert Task",
        effect: Effect::Edit,
        schema: || object(json!({"before": above("insert"), "name": {"type": "string"}, "duration": duration()}), &[]),
        run: |p, v| {
            let n = v.get("name").and_then(Value::as_str).map_or_else(|| "New task".to_owned(), name);
            let (duration, unit) = duration_param(p, v, Some(1))?;
            let id = p.insert_task(opt_id_param(v, "before")?, n, duration)?;
            new_duration(p, id, unit, v)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.insertSummary",
        label: "Insert Summary",
        effect: Effect::Edit,
        schema: || {
            let name = json!({"type": "string", "description": "the summary's; New summary unless given"});
            object(json!({"ids": ids_for("to put under a new summary task, with those between them"), "name": name}), &["ids"])
        },
        run: |p, v| {
            let n = v.get("name").and_then(Value::as_str).map_or_else(|| "New summary".to_owned(), name);
            p.insert_summary(&ids_param(v)?, n)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.insertRecurring",
        label: "Recurring Task",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "the summary's; its tasks are numbered after it"},
                    "duration": duration(),
                    "date": {"type": "string", "format": "date", "description": "YYYY-MM-DD: the first day it can fall on"},
                    "finish": {"type": "string", "format": "date", "description": "YYYY-MM-DD: the last day it can fall on; absent, as far as `occurrences` go, or the project's finish"},
                    "occurrences": {"type": "integer", "minimum": 1, "maximum": model::MAX_TASKS, "description": "ends after this many"},
                    "recurrence": calendars::recurrence(),
                    "before": above("insert"),
                }),
                &["name", "date", "recurrence"],
            )
        },
        run: |p, v| {
            let mut rule = v.clone();
            rule["name"] = json!(name(str_param(v, "name")?).trim());
            if v.get("finish").is_none() && v.get("occurrences").is_none() {
                rule["finish"] = json!(model::schedule(p)?.finish.to_string());
            }
            let rule = calendars::rule_param(&rule, Vec::new())?.ok_or_else(|| CmdError::Params("a recurring task needs a name".into()))?;
            let (duration, unit) = duration_param(p, v, Some(1))?;
            for id in p.insert_recurring(&rule, duration, opt_id_param(v, "before")?)? {
                new_duration(p, id, unit, v)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.move",
        label: "Move Task",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids_for("each moves with its subtasks"), "to": above("move")}), &["ids"]),
        run: |p, v| {
            p.move_tasks(&ids_param(v)?, opt_id_param(v, "to")?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.rename",
        label: "Task Name",
        effect: Effect::Edit,
        schema: || object(json!({"id": task_id(), "name": {"type": "string"}}), &["id", "name"]),
        run: |p, v| {
            p.task_mut(id_param(v)?)?.name = name(str_param(v, "name")?);
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setDuration",
        label: "Duration",
        effect: Effect::Edit,
        schema: || object(json!({"id": task_id(), "duration": duration()}), &["id", "duration"]),
        run: |p, v| {
            let id = id_param(v)?;
            if p.is_summary(id) {
                return Err(CmdError::Params("a summary task's duration is rolled up from its subtasks and can't be set".into()));
            }
            let (duration, unit) = duration_param(p, v, None)?;
            p.set_duration(id, duration, unit)?;
            p.task_mut(id)?.estimated = estimate_param(v);
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setProgress",
        label: "Update Task",
        effect: Effect::Edit,
        schema: || {
            let actual = |what: &str| json!({"type": "string", "description": format!("YYYY-MM-DD HH:MM, or YYYY-MM-DD alone for the {what} of that day's working time; within a century of the project start")});
            let mut done = duration();
            if let Some(d) = done.as_object_mut() {
                d.insert(
                    "description".into(),
                    json!(
                        "working time done, as `duration`; starts the task; at least the duration completes it (a longer one becomes the duration)"
                    ),
                );
            }
            let mut left = duration();
            if let Some(d) = left.as_object_mut() {
                d.insert(
                    "description".into(),
                    json!(
                        "working time still to do, as `duration`: the duration becomes actual + remaining; none left on a started task completes it"
                    ),
                );
            }
            object(
                json!({
                    "id": task_id(),
                    "percent": {"type": "integer", "minimum": 0, "maximum": 100, "description": "% complete: the share of the duration done. Above 0 sets the actual start to the scheduled start if it has none; 100 sets the actual finish to the scheduled finish; 0 clears the progress. Only 0 or 100 on a task with no duration"},
                    "actualStart": actual("start"),
                    "actualFinish": actual("end"),
                    "actualDuration": done,
                    "remainingDuration": left,
                }),
                &["id"],
            )
        },
        // The fields apply in a fixed order, each on what the one before left: actual start, %
        // complete, actual duration, remaining duration, actual finish (see `model::Progress`).
        run: |p, v| {
            let id = id_param(v)?;
            let percent = match v.get("percent") {
                Some(_) => Some(int_param(v, "percent")?),
                None => None,
            };
            let minutes =
                |k: &str| -> Result<Option<i64>, CmdError> { if v.get(k).is_some() { Ok(Some(duration_at(p, v, k)?.0)) } else { Ok(None) } };
            let progress = model::Progress {
                percent,
                actual_start: moment_param(p, v, "actualStart", false)?,
                actual_finish: moment_param(p, v, "actualFinish", true)?,
                actual_duration: minutes("actualDuration")?,
                remaining_duration: minutes("remainingDuration")?,
            };
            p.set_progress(id, &progress)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setMilestone",
        label: "Milestone",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "value": {"type": "string", "enum": ["yes", "no", "auto"], "description": "yes: shown as a milestone whatever its duration; no: shown as a task even with no duration; auto: a milestone when its duration is 0. Only how it is shown: it schedules as the task it is. Not on a summary"},
                }),
                &["id", "value"],
            )
        },
        run: |p, v| {
            let mark = match str_param(v, "value")? {
                "yes" => Some(true),
                "no" => Some(false),
                "auto" => None,
                other => return Err(CmdError::Params(format!("`value` is yes, no or auto, not `{}`", other.chars().take(20).collect::<String>()))),
            };
            p.set_milestone(id_param(v)?, mark)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setEstimates",
        label: "Focused and Safe Durations",
        effect: Effect::Edit,
        schema: || {
            let span = |what: &str| json!({"type": ["integer", "string"], "minimum": 0, "maximum": model::MAX_DAYS, "description": format!("{what}: working days as a whole number, or text such as 4h or 1.5d; empty text clears it")});
            object(
                json!({
                    "id": task_id(),
                    "focused": span("how long it takes worked on without interruption, about as likely as not"),
                    "safe": span("how long with the usual allowance, about 90% sure; never less than focused"),
                }),
                &["id"],
            )
        },
        run: |p, v| {
            let one = |p: &Project, k: &str| match v.get(k) {
                None => Ok(None),
                Some(Value::String(t)) if t.trim().is_empty() => Ok(Some(None)),
                Some(Value::String(t)) => Ok(Some(Some(model::parse_working_duration(t, &p.options)?.0))),
                Some(_) => duration_at(p, v, k).map(|(n, _)| Some(Some(n))),
            };
            let (focused, safe) = (one(p, "focused")?, one(p, "safe")?);
            Ok(p.set_estimates(id_param(v)?, focused, safe)?)
        },
    },
    CommandSpec {
        id: "chain.start",
        label: "Critical Chain",
        effect: Effect::Edit,
        schema: || {
            let mut own = json!({
                "sizing": {"type": "string", "enum": model::Sizing::NAMES, "description": "how buffers are sized: half the safety taken out of the chain, the square root of the sum of its squares, a percent of the chain, or by simulation (the project buffer; the others as Root Square Error)"},
                "percent": {"type": "integer", "minimum": 1, "maximum": 100, "description": "of the chain's length, for Percent of Chain"},
                "target": {"type": "integer", "minimum": 50, "maximum": 99, "description": "how sure the project buffer makes the finish, for Monte Carlo"},
                "focus": {"type": "integer", "minimum": 1, "maximum": 100, "description": "the focused duration of a task without one, as a percent of its safe one (its duration when it has neither)"},
                "minimum": {"type": ["integer", "string"], "minimum": 0, "maximum": model::MAX_DAYS, "description": "no buffer is smaller: working days, or text such as 4h"},
                "wholeDays": {"type": "boolean", "description": "round buffers up to whole days"},
                "milestones": {"type": "array", "items": task_id(), "maxItems": model::MAX_BUFFERS, "description": "milestones on the critical chain to put a buffer before"},
                "yellow": lines("yellow"),
                "red": lines("red"),
            });
            if let (Some(o), Some(more)) = (own.as_object_mut(), simulation().as_object()) {
                o.extend(more.clone());
            }
            object(own, &[])
        },
        run: |p, v| {
            let settings = chain_settings(p, v)?;
            if settings.sizing == model::Sizing::MonteCarlo {
                simulated_runs(p, settings.runs)?;
            }
            Ok(p.start_chain(settings)?)
        },
    },
    CommandSpec { id: "chain.stop", label: "Critical Chain Off", effect: Effect::Edit, schema: no_params, run: |p, _| Ok(p.stop_chain()?) },
    CommandSpec {
        id: "chain.simulate",
        label: "Simulate",
        effect: Effect::Read,
        schema: || object(simulation(), &[]),
        // Worked out by the session, which keeps what it found.
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "task.setWork",
        label: "Work",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "work": {"type": ["number", "string"], "minimum": 0, "description": "the task's work: hours as a number (20, 7.5), or text with a unit (30m, 20h, 2d, 1w). Shared among its work resources in proportion to their work; Fixed Units and Fixed Work tasks change duration, Fixed Duration tasks change units. Needs a work resource."},
                }),
                &["id", "work"],
            )
        },
        run: |p, v| {
            let work = work_param(p, v)?;
            p.set_task_work(id_param(v)?, work)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setType",
        label: "Task Type",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "type": {"type": "string", "enum": model::TaskType::NAMES, "description": "which of duration, units and work stays when another changes: Fixed Units (the default), Fixed Duration or Fixed Work. Nothing is recalculated when it changes."},
                    "effortDriven": {"type": "boolean", "description": "keep the task's work as work resources are added or removed; always on for Fixed Work. Not for a summary."},
                }),
                &["id"],
            )
        },
        run: |p, v| {
            let ty = v.get("type").and_then(Value::as_str).map(model::TaskType::from_name).transpose()?;
            let effort = v.get("effortDriven").and_then(Value::as_bool);
            if ty.is_none() && effort.is_none() {
                return Err(CmdError::Params("give `type`, `effortDriven` or both".into()));
            }
            p.set_task_type(id_param(v)?, ty, effort)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setPredecessors",
        label: "Predecessors",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"id": task_id(), "text": {"type": "string", "description": "predecessors by Unique ID, e.g. 3, 5SS+2, 7FS+4h; a lag is a number with an optional sign and unit (m, h, d, w, mo; days when none; decimals allowed: 7FF-1.5d), an elapsed one for calendar time (2FS+2ed) or % of the predecessor's duration (2SS+50%)."}}),
                &["id", "text"],
            )
        },
        run: |p, v| {
            let links = model::parse_preds(str_param(v, "text")?, &p.options)?;
            p.set_preds(id_param(v)?, links)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.link",
        label: "Link Tasks",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"ids": ids_for("each to start when the one before it in this list finishes; those linked already stay as they are")}),
                &["ids"],
            )
        },
        run: |p, v| Ok(p.link_tasks(&ids_param(v)?)?),
    },
    CommandSpec {
        id: "task.unlink",
        label: "Unlink Tasks",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids_for("the links between them go; for one alone, every link to and from it")}), &["ids"]),
        run: |p, v| Ok(p.unlink_tasks(&ids_param(v)?)?),
    },
    CommandSpec {
        id: "task.shift",
        label: "Move Task",
        effect: Effect::Edit,
        schema: || {
            let by = |what: &str| json!({"type": "integer", "minimum": -model::MAX_MOVE, "maximum": model::MAX_MOVE, "description": format!("{what} later, or earlier when negative")});
            object(
                json!({
                    "ids": ids_for("to start later or earlier: they take a Start No Earlier Than constraint, or, manually scheduled, new dates. Summaries and tasks already begun stay"),
                    "days": by("working days"),
                    "weeks": by("weeks"),
                }),
                &["ids"],
            )
        },
        run: |p, v| {
            let by = |k: &str| if v.get(k).is_some() { int_param(v, k) } else { Ok(0) };
            let (days, weeks) = (by("days")?, by("weeks")?);
            if (days, weeks) == (0, 0) {
                return Err(CmdError::Params("give `days` or `weeks`".into()));
            }
            let s = model::schedule(p)?;
            Ok(p.move_dates(&ids_param(v)?, days, weeks, &s)?)
        },
    },
    CommandSpec {
        id: "task.setPercent",
        label: "Percent Complete",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("a summary's are its subtasks; a task of no duration takes only 0 and 100"),
                    "percent": {"type": "integer", "minimum": 0, "maximum": 100, "description": "as `task.setProgress` takes it"},
                }),
                &["ids", "percent"],
            )
        },
        run: |p, v| Ok(p.set_percent(&ids_param(v)?, int_param(v, "percent")?)?),
    },
    CommandSpec {
        id: "task.setConstraint",
        label: "Constraint",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "type": {"type": "string", "enum": model::Constraint::CODES, "description": "ASAP clears; ALAP As Late As Possible (no date); SNET/FNET Start/Finish No Earlier Than; SNLT/FNLT Start/Finish No Later Than; MSO Must Start On; MFO Must Finish On. Constraints win over links."},
                    "date": {"type": "string", "description": "YYYY-MM-DD, or YYYY-MM-DD HH:MM; required except for ASAP and ALAP. A day alone is the start of its working time for a start type, the end of it for a finish type"},
                }),
                &["id", "type"],
            )
        },
        run: |p, v| {
            let date = match v.get("date").and_then(Value::as_str) {
                Some(d) => Some(d.parse::<model::ConstraintDate>().map_err(|e| CmdError::Params(e.to_string()))?),
                None => None,
            };
            if let Some(d) = date {
                in_limits(d.date)?;
            }
            let kind = str_param(v, "type")?;
            let start = !kind.trim().to_ascii_uppercase().contains('F');
            // The time it would have anyway is the day alone.
            let date = date.map(|d| match d.minute {
                Some(minute) => model::ConstraintDate::of(model::Moment { date: d.date, minute }, start, &p.calendar),
                None => d,
            });
            let c = model::Constraint::from_code(kind, date)?;
            let id = id_param(v)?;
            p.task_mut(id)?.constraint = c;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setDeadline",
        label: "Deadline",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "date": {"type": "string", "format": "date", "description": "YYYY-MM-DD; leave out to clear. A deadline never moves the task; finishing after it gives negative slack."},
                }),
                &["id"],
            )
        },
        run: |p, v| {
            let date = v.get("date").map(|_| date_param(v, "date")).transpose()?;
            p.task_mut(id_param(v)?)?.deadline = date;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setActive",
        label: "Inactivate",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks, a summary with its subtasks"),
                    "active": {"type": "boolean", "description": "false keeps the tasks in the plan but counts them for nothing: tasks after them follow what they follow, and they add no work, cost or time; true counts them again"},
                }),
                &["ids", "active"],
            )
        },
        run: |p, v| {
            let active = v.get("active").and_then(Value::as_bool).ok_or_else(|| CmdError::Params("`active` is required".into()))?;
            Ok(p.set_active(&ids_param(v)?, active)?)
        },
    },
    CommandSpec {
        id: "task.setMode",
        label: "Task Mode",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks to change"),
                    "manual": {"type": "boolean", "description": "true: manually scheduled, held at the dates they have now whatever their links and calendars; false: automatically scheduled"},
                }),
                &["ids", "manual"],
            )
        },
        run: |p, v| {
            let manual = v.get("manual").and_then(Value::as_bool).ok_or_else(|| CmdError::Params("`manual` is required".into()))?;
            let schedule = model::schedule(p)?;
            Ok(p.set_manual(&ids_param(v)?, manual, &schedule)?)
        },
    },
    CommandSpec {
        id: "task.setDates",
        label: "Manual Dates",
        effect: Effect::Edit,
        schema: || {
            let day = |what: &str| json!({"type": "string", "description": format!("YYYY-MM-DD HH:MM, or YYYY-MM-DD alone for the {what} of that day's working time")});
            object(json!({"id": task_id(), "start": day("start"), "finish": day("end")}), &["id"])
        },
        run: |p, v| {
            let (start, finish) = (moment_param(p, v, "start", false)?, moment_param(p, v, "finish", true)?);
            if start.or(finish).is_none() {
                return Err(CmdError::Params("give `start`, `finish` or both".into()));
            }
            Ok(p.set_manual_dates(id_param(v)?, start, finish)?)
        },
    },
    CommandSpec {
        id: "task.respectLinks",
        label: "Respect Links",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids_for("manually scheduled tasks to move to where their links put them; others are left")}), &["ids"]),
        run: |p, v| Ok(p.respect_links(&ids_param(v)?)?),
    },
    CommandSpec {
        id: "task.split",
        label: "Split Task",
        effect: Effect::Edit,
        schema: || {
            let day = |what: &str| json!({"type": "string", "description": format!("when the work {what}: YYYY-MM-DD HH:MM, or YYYY-MM-DD alone for the start of that day's working time")});
            object(json!({"id": task_id(), "stop": day("stops"), "resume": day("goes on, later than it stops")}), &["id", "stop", "resume"])
        },
        run: |p, v| {
            let at = |k: &str| moment_param(p, v, k, false)?.ok_or_else(|| CmdError::Params(format!("`{k}` is required")));
            let (stop, resume) = (at("stop")?, at("resume")?);
            Ok(p.split_task(id_param(v)?, stop, resume)?)
        },
    },
    CommandSpec {
        id: "task.removeSplits",
        label: "Remove Splits",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids_for("the tasks to work without a break again")}), &["ids"]),
        run: |p, v| Ok(p.remove_splits(&ids_param(v)?)?),
    },
    CommandSpec {
        id: "task.setNotes",
        label: "Task Notes",
        effect: Effect::Edit,
        schema: || {
            let text = json!({"type": "string", "description": format!("plain text, up to {} characters; empty clears it", model::MAX_NOTES)});
            object(json!({"id": task_id(), "notes": text}), &["id", "notes"])
        },
        run: |p, v| Ok(p.set_notes(id_param(v)?, str_param(v, "notes")?)?),
    },
    CommandSpec {
        id: "task.setHyperlink",
        label: "Hyperlink",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "address": {"type": "string", "description": "such as https://example.org/plan; only web and e-mail addresses open when clicked. Absent, with no display text, clears the hyperlink"},
                    "display": {"type": "string", "description": "shown in place of the address"},
                    "subAddress": {"type": "string", "description": "a place inside the address"},
                }),
                &["id"],
            )
        },
        run: |p, v| {
            let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
            Ok(p.set_hyperlink(id_param(v)?, &model::Hyperlink { text: text("display"), address: text("address"), sub_address: text("subAddress") })?)
        },
    },
    CommandSpec {
        id: "task.setField",
        label: "Custom Fields",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids_for("the tasks to set it on"), "field": field_name(), "value": field_value()}), &["ids", "field"]),
        run: |p, v| {
            let field = p.field_named(FieldTable::Task, str_param(v, "field")?)?;
            let value = field_param(p, field, v)?;
            let ids = ids_param(v)?;
            p.check_not_rolled_up(&ids, field)?;
            for id in ids {
                p.set_task_field(id, field, value.clone())?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "resource.setField",
        label: "Custom Fields",
        effect: Effect::Edit,
        schema: || object(json!({"id": resource_id(""), "field": field_name(), "value": field_value()}), &["id", "field"]),
        run: |p, v| {
            let field = p.field_named(FieldTable::Resource, str_param(v, "field")?)?;
            let value = field_param(p, field, v)?;
            Ok(p.set_resource_field(resource_param(v)?, field, value)?)
        },
    },
    CommandSpec {
        id: "project.setFieldName",
        label: "Rename Field",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "table": {"type": "string", "enum": FieldTable::NAMES, "description": "whose field; Task unless given"},
                    "field": field_name(),
                    "name": {"type": "string", "description": format!("up to {} characters, not another field's; absent or empty takes its own name away", model::MAX_FIELD_NAME)},
                }),
                &["field"],
            )
        },
        run: |p, v| {
            let table = table_param(v)?;
            let field = p.field_named(table, str_param(v, "field")?)?;
            Ok(p.set_field_name(table, field, v.get("name").and_then(Value::as_str).unwrap_or(""))?)
        },
    },
    CommandSpec {
        id: "project.importField",
        label: "Import Field",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "the plan to take it from: a .projectcraft file, or one file.import takes; it is only read"},
                    "table": {"type": "string", "enum": FieldTable::NAMES, "description": "whose field; Task unless given"},
                    "from": {"type": "string", "description": "the field there: Text1, or its own name"},
                    "field": {"type": "string", "description": "the field here, of the same kind; absent, the same one"},
                    "replace": {"type": "boolean", "description": "takes the place of one set up or holding values here; without it that is refused"},
                }),
                &["path", "from"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.setFieldRollup",
        label: "Summary Tasks",
        effect: Effect::Edit,
        schema: || {
            let names: Vec<&str> = std::iter::once("None").chain(model::Rollup::NAMES).collect();
            object(
                json!({
                    "field": field_name(),
                    "rollup": {"type": "string", "enum": names, "description": "what summary tasks show: Maximum and Minimum for numbers, costs, durations, dates and flags (any, all); Sum and the averages for the first three; the counts for numbers. None: their own values"},
                }),
                &["field", "rollup"],
            )
        },
        run: |p, v| {
            let field = p.field_named(FieldTable::Task, str_param(v, "field")?)?;
            let name = str_param(v, "rollup")?;
            let rollup = if name.trim().eq_ignore_ascii_case("None") { None } else { Some(model::Rollup::from_name(name)?) };
            Ok(p.set_rollup(field, rollup)?)
        },
    },
    CommandSpec {
        id: "project.setFieldRollDown",
        label: "Assignments",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "field": field_name(),
                    "on": {"type": "boolean", "description": "whether an assignment with no value of its own shows its task's"},
                }),
                &["field", "on"],
            )
        },
        run: |p, v| {
            let field = p.field_named(FieldTable::Task, str_param(v, "field")?)?;
            let on = v.get("on").and_then(Value::as_bool).ok_or_else(|| CmdError::Params("give `on`".into()))?;
            Ok(p.set_roll_down(field, on)?)
        },
    },
    CommandSpec {
        id: "project.setFieldFormula",
        label: "Formula",
        effect: Effect::Destructive,
        schema: || {
            object(
                json!({
                    "table": {"type": "string", "enum": FieldTable::NAMES, "description": "whose field; Task unless given"},
                    "field": field_name(),
                    "formula": {"type": "string", "maxLength": model::MAX_FORMULA, "description": "works out every task's or resource's value, as in Microsoft Project: [Field] names, Visual Basic's operators and functions, ProjDateDiff and the like. Durations and work are minutes. Replaces what was typed in the field and its list; absent or empty takes the formula away"},
                    "onSummaries": {"type": "boolean", "description": "summary tasks use it too, in place of a roll-up; default false"},
                }),
                &["field"],
            )
        },
        run: |p, v| {
            let table = table_param(v)?;
            let field = p.field_named(table, str_param(v, "field")?)?;
            let on = v.get("onSummaries").and_then(Value::as_bool).unwrap_or(false);
            Ok(p.set_formula_in(table, field, v.get("formula").and_then(Value::as_str).unwrap_or(""), on)?)
        },
    },
    CommandSpec {
        id: "project.setFieldIndicators",
        label: "Graphical Indicators",
        effect: Effect::Edit,
        schema: || {
            let rule = object(
                json!({
                    "test": {"type": "string", "enum": model::Compare::NAMES},
                    "value": {"type": "string", "description": "as typed in the field; empty for a task with no value; for a range, both ends: 10; 20"},
                    "mark": {"type": "string", "enum": model::Mark::NAMES},
                    "colour": {"type": "string", "enum": model::MarkColour::NAMES},
                }),
                &["test", "mark", "colour"],
            );
            object(
                json!({
                    "table": {"type": "string", "enum": FieldTable::NAMES, "description": "whose field; Task unless given"},
                    "field": field_name(),
                    "tests": {"type": "array", "items": rule, "maxItems": model::MAX_INDICATORS, "description": "a value gets the mark of the first test it passes; absent or empty for no marks"},
                    "summaryTests": {"type": "array", "items": rule, "maxItems": model::MAX_INDICATORS, "description": "summary tasks' own, empty for no marks on them; absent for the same as other tasks. A task's field only"},
                }),
                &["field"],
            )
        },
        run: |p, v| {
            let table = table_param(v)?;
            let field = p.field_named(table, str_param(v, "field")?)?;
            let rule = |x: &Value| {
                Ok::<_, CmdError>(model::Indicator {
                    compare: model::Compare::from_name(str_param(x, "test")?)?,
                    value: x.get("value").and_then(Value::as_str).unwrap_or("").trim().to_owned(),
                    mark: model::Mark::from_name(str_param(x, "mark")?)?,
                    colour: model::MarkColour::from_name(str_param(x, "colour")?)?,
                })
            };
            let list = |name: &str| {
                let all = v.get(name).and_then(Value::as_array);
                all.map(|l| l.iter().take(model::MAX_INDICATORS.saturating_add(1)).map(rule).collect::<Result<Vec<_>, _>>()).transpose()
            };
            let (tests, summaries) = (list("tests")?.unwrap_or_default(), list("summaryTests")?);
            if table == FieldTable::Task {
                p.set_summary_indicators(field, summaries)?;
            } else if summaries.is_some() {
                return Err(CmdError::Params("resources have no summary tasks: leave out `summaryTests`".into()));
            }
            Ok(p.set_indicators_in(table, field, tests)?)
        },
    },
    CommandSpec {
        id: "project.setFieldList",
        label: "Lookup Table",
        effect: Effect::Edit,
        schema: || {
            let value = object(
                json!({
                    "value": field_value(),
                    "description": {"type": "string", "maxLength": model::MAX_FIELD_TEXT},
                    "level": {"type": "integer", "minimum": 1, "maximum": model::MAX_CODE_LEVELS, "description": "an outline code's: 1 unless given, at most one more than the value above"},
                }),
                &["value"],
            );
            object(
                json!({
                    "table": {"type": "string", "enum": FieldTable::NAMES, "description": "whose field; Task unless given"},
                    "field": field_name(),
                    "values": {"type": "array", "items": value, "maxItems": model::MAX_LOOKUP, "description": "every value the field can be given, in order; an outline code's as a tree, each value one level's part"},
                    "onlyListed": {"type": "boolean", "description": "the field takes no other value"},
                    "leafOnly": {"type": "boolean", "description": "an outline code must go down to a value with none under it"},
                    "mask": {"type": "array", "items": mask_level(), "maxItems": model::MAX_CODE_LEVELS, "description": "an outline code's levels, from the top"},
                }),
                &["field", "values"],
            )
        },
        run: |p, v| {
            let table =
                v.get("table").map(|_| str_param(v, "table")).transpose()?.map(FieldTable::from_name).transpose()?.unwrap_or(FieldTable::Task);
            let field = p.field_named(table, str_param(v, "field")?)?;
            Ok(p.set_lookup(table, field, lookup_param(p, table, field, v)?)?)
        },
    },
    CommandSpec {
        id: "task.setEarnedValue",
        label: "Earned Value",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks to set"),
                    "physicalPercent": {"type": "integer", "minimum": 0, "maximum": 100, "description": "physical % complete: how much of the work is really there, whatever time it took"},
                    "byPhysicalPercent": {"type": "boolean", "description": "whether earned value is by the physical % complete, not the % complete"},
                }),
                &["ids"],
            )
        },
        run: |p, v| {
            for id in ids_param(v)? {
                if let Some(n) = v.get("physicalPercent").and_then(Value::as_i64) {
                    p.set_physical_percent(id, n)?;
                }
                if let Some(on) = v.get("byPhysicalPercent").and_then(Value::as_bool) {
                    p.set_earned_by_physical(id, on)?;
                }
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.moveToStatusDate",
        label: "Move Parts to Status Date",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks to move (a summary stands for its subtasks)"),
                    "part": {"type": "string", "enum": ["Completed", "Incomplete"], "description": "Completed: the part done ends at the status date, and the rest never starts before it. Incomplete: the rest starts after it; a task not started gets a Start No Earlier Than of the next day, unless it has another kind of constraint"},
                }),
                &["ids", "part"],
            )
        },
        run: |p, v| Ok(p.move_to_status(&ids_param(v)?, str_param(v, "part")? == "Completed")?),
    },
    CommandSpec {
        id: "task.setDetails",
        label: "Task Details",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks to set"),
                    "contact": {"type": "string", "maxLength": model::MAX_PROPERTY, "description": "who to ask about the task; empty clears it"},
                    "hideBar": {"type": "boolean", "description": "leaves its bar out of the Gantt Chart and the Calendar"},
                    "levelingCanSplit": {"type": "boolean", "description": "whether leveling may split the task. Default true"},
                    "levelAssignments": {"type": "boolean", "description": "whether leveling may delay its assignments one by one; never for a Fixed Duration task. Default true"},
                    "fixedCostAccrual": {"type": "string", "enum": model::AccrueAt::NAMES, "description": "when its fixed cost is spent: when it starts, when it ends, or with the share of it done (Prorated)"},
                }),
                &["ids"],
            )
        },
        run: |p, v| {
            let accrual = v.get("fixedCostAccrual").and_then(Value::as_str).map(model::AccrueAt::from_name).transpose()?;
            for id in ids_param(v)? {
                if let Some(text) = v.get("contact").and_then(Value::as_str) {
                    p.set_contact(id, text)?;
                }
                let d = &mut p.task_mut(id)?.details;
                d.hide_bar = v.get("hideBar").and_then(Value::as_bool).unwrap_or(d.hide_bar);
                d.fixed_cost_accrual = accrual.unwrap_or(d.fixed_cost_accrual);
                let off = |k: &str, was: bool| v.get(k).and_then(Value::as_bool).map_or(was, |on| !on);
                d.no_level_split = off("levelingCanSplit", d.no_level_split);
                d.no_level_assignments = off("levelAssignments", d.no_level_assignments);
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "project.setProperties",
        label: "Project Properties",
        effect: Effect::Edit,
        schema: || {
            let line = |what: &str| json!({"type": "string", "maxLength": model::MAX_PROPERTY, "description": format!("{what}; empty clears it, absent: as it is")});
            object(
                json!({
                    "subject": line("what the plan is about"),
                    "author": line("who made it"),
                    "manager": line("who runs it"),
                    "company": line("whose it is"),
                    "category": line("any word to sort plans by"),
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut all = p.properties.clone();
            for (name, text) in all.parts() {
                if let Some(t) = v.get(name.to_lowercase()).and_then(Value::as_str) {
                    *text = t.split_whitespace().collect::<Vec<_>>().join(" ");
                }
            }
            all.check()?;
            p.properties = all;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setOnTimeline",
        label: "Display on Timeline",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"ids": ids_for("the tasks"), "show": {"type": "boolean", "description": "show them on the Timeline, or take them off it"}}),
                &["ids", "show"],
            )
        },
        run: |p, v| {
            let show = v.get("show").and_then(Value::as_bool).ok_or_else(|| CmdError::Params("`show` (true or false) is required".into()))?;
            for id in ids_param(v)? {
                p.task_mut(id)?.details.on_timeline = show;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setColours",
        label: "Task Colours",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks"),
                    "colour": colour_schema("the colour of their text in the sheet"),
                    "bar": colour_schema("the colour of their bars, over the critical and late ones"),
                    "highlight": colour_schema("the colour behind their text in the sheet"),
                    "font": font_schema("how their text is written in the sheet, instead of their kind's way (view.setBarStyles); null: as their kind"),
                }),
                &["ids"],
            )
        },
        run: |p, v| {
            let (text, bar, highlight) = (colour_param(v, "colour")?, colour_param(v, "bar")?, colour_param(v, "highlight")?);
            let font = v.get("font").filter(|f| f.is_object());
            // What a font leaves out stays as it shows, which its kind may decide.
            let schedule = font.filter(|_| !p.gantt.text_fonts.is_default()).and_then(|_| model::schedule(p).ok());
            let outline = model::Outline::of(p);
            for id in ids_param(v)? {
                let row = p.row_of(id).and_then(|r| r.checked_sub(1)).unwrap_or(usize::MAX);
                let mut shown = p.text_font(p.task(id)?, schedule.as_ref().and_then(|s| s.tasks.get(&id)), outline.is_summary(row));
                let d = &mut p.task_mut(id)?.details;
                d.text_colour = text.unwrap_or(d.text_colour);
                d.bar_colour = bar.unwrap_or(d.bar_colour);
                d.highlight = highlight.unwrap_or(d.highlight);
                if let Some(font) = font {
                    set_font(&mut shown, font);
                    d.text_font = Some(shown);
                } else if v.get("font").is_some_and(Value::is_null) {
                    d.text_font = None;
                }
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.copyFormat",
        label: "Format Painter",
        effect: Effect::Edit,
        schema: || {
            object(json!({"from": task_id(), "ids": ids_for("to look as it does: their text, what is behind it and their bars")}), &["from", "ids"])
        },
        run: |p, v| {
            let from = opt_id_param(v, "from")?.ok_or_else(|| CmdError::Params("`from` is required".into()))?;
            let of = p.task(from)?.details.clone();
            for id in ids_param(v)? {
                let d = &mut p.task_mut(id)?.details;
                (d.text_colour, d.bar_colour, d.highlight, d.text_font) = (of.text_colour, of.bar_colour, of.highlight, of.text_font);
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.clear",
        label: "Clear",
        effect: Effect::Destructive,
        schema: || {
            let what = json!({"type": "string", "enum": CLEARED, "description": "All is the three of them; the tasks stay"});
            object(json!({"ids": ids_for("to clear"), "what": what}), &["ids", "what"])
        },
        run: |p, v| {
            let what = str_param(v, "what")?;
            if !CLEARED.contains(&what) {
                return Err(CmdError::Params(format!("`what` is one of {}", CLEARED.join(", "))));
            }
            let is = |x: &str| what == x || what == "All";
            for id in ids_param(v)? {
                let d = &mut p.task_mut(id)?.details;
                if is("Formatting") {
                    (d.text_colour, d.bar_colour, d.highlight, d.text_font) = (None, None, None, None);
                }
                if is("Notes") {
                    d.notes.clear();
                }
                if is("Hyperlinks") {
                    d.hyperlink = Default::default();
                }
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setWbs",
        label: "WBS",
        effect: Effect::Edit,
        schema: || {
            object(json!({"id": task_id(), "code": {"type": "string", "description": "absent or empty: the outline number (1.2.3)"}}), &["id"])
        },
        run: |p, v| Ok(p.set_wbs(id_param(v)?, v.get("code").and_then(Value::as_str).unwrap_or(""))?),
    },
    CommandSpec {
        id: "project.setWbsCodes",
        label: "WBS Codes",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "prefix": {"type": "string", "maxLength": model::MAX_WBS_PREFIX, "description": "starts every code"},
                    "mask": {"type": "array", "items": mask_level(), "maxItems": model::MAX_CODE_LEVELS, "description": "each outline level's part, from the top; numbers after them. Absent, with no prefix: the outline numbers"},
                    "unique": {"type": "boolean", "description": "a code typed can't be another task's"},
                }),
                &[],
            )
        },
        run: |p, v| {
            let prefix = v.get("prefix").and_then(Value::as_str).unwrap_or("").trim().to_owned();
            let unique = v.get("unique").and_then(Value::as_bool).unwrap_or(false);
            Ok(p.set_wbs_codes(model::WbsCodes { prefix, mask: mask_param(v)?, unique })?)
        },
    },
    CommandSpec {
        id: "task.renumberWbs",
        label: "Renumber WBS",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"tasks": ids_for("the tasks whose typed codes go back to the ones their places give them; absent, the whole project")}),
                &[],
            )
        },
        run: |p, v| Ok(p.renumber_wbs(scope_param(v)?.as_deref())?),
    },
    CommandSpec {
        id: "task.setPriority",
        label: "Priority",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "priority": {"type": "integer", "minimum": 0, "maximum": model::MAX_PRIORITY, "description": "how much levelling may move the task: a lower priority is delayed first; 1000 is never delayed. Default 500"},
                }),
                &["id", "priority"],
            )
        },
        run: |p, v| {
            let priority = model::check_priority(int_param(v, "priority")?)?;
            p.task_mut(id_param(v)?)?.priority = priority;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setLevelingDelay",
        label: "Leveling Delay",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "delay": {"type": ["integer", "string"], "minimum": 0, "maximum": model::MAX_DAYS, "description": "how long the task's start is put off by, after its links and constraint: whole days (2) or text with a unit (4h, 1.5d, 1w) of the project calendar's working time, or with an e of calendar time (2ed); 0 clears it. Level All sets it, Clear Leveling clears it"},
                }),
                &["id", "delay"],
            )
        },
        run: |p, v| {
            let id = id_param(v)?;
            if p.is_summary(id) {
                return Err(CmdError::Params("a summary task is never delayed itself; delay its subtasks".into()));
            }
            let (delay, unit) = match v.get("delay") {
                Some(Value::String(text)) => model::parse_duration(text, &p.options)?,
                Some(n) => {
                    let days = n.as_i64().ok_or_else(|| CmdError::Params("`delay` must be a whole number of days or text such as 4h".into()))?;
                    (p.days_to_minutes(days)?, model::DurationUnit::Days)
                }
                None => return Err(CmdError::Params("`delay` is required".into())),
            };
            let t = p.task_mut(id)?;
            (t.leveling_delay, t.leveling_elapsed) = (delay, delay != 0 && unit.is_elapsed());
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setFixedCost",
        label: "Fixed Cost",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"id": task_id(), "amount": money("the task's own cost, not a resource's; 0 clears it. Summary tasks take one too")}),
                &["id", "amount"],
            )
        },
        run: |p, v| {
            p.set_fixed_cost(id_param(v)?, int_param(v, "amount")?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setActualCost",
        label: "Actual Cost",
        effect: Effect::Edit,
        schema: || {
            let mut amount = money("what was really spent on the task; null works it out again (or is nothing, where actual costs are always typed)");
            amount["type"] = json!(["integer", "null"]);
            object(json!({"id": task_id(), "amount": amount}), &["id", "amount"])
        },
        run: |p, v| {
            let amount = if v.get("amount").is_some_and(Value::is_null) { None } else { Some(int_param(v, "amount")?) };
            p.set_actual_cost(id_param(v)?, amount)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.indent",
        label: "Indent Task",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids()}), &["ids"]),
        run: |p, v| {
            p.indent(&ids_param(v)?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.outdent",
        label: "Outdent Task",
        effect: Effect::Edit,
        schema: || object(json!({"ids": ids()}), &["ids"]),
        run: |p, v| {
            p.outdent(&ids_param(v)?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "task.delete",
        label: "Delete Task",
        effect: Effect::Destructive,
        schema: || object(json!({"ids": ids_for("each is deleted with its subtasks")}), &["ids"]),
        run: |p, v| {
            p.delete_tasks(&ids_param(v)?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "calendar.setWorking",
        label: "Working Days",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "weekdays": {
                        "type": "array",
                        "items": {"type": "string", "enum": WEEKDAYS},
                        "description": "the weekdays worked, e.g. [\"Mon\", \"Tue\", \"Wed\", \"Thu\", \"Fri\"]; at least one (a week with none is refused)",
                    },
                    "resource": calendar_resource(),
                    "calendar": calendars::calendar_id(" to change; absent, the project calendar"),
                }),
                &["weekdays"],
            )
        },
        run: |p, v| {
            match calendars::target(p, v)? {
                CalendarOf::Resource(r) => p.set_resource_working(r, weekdays_param(v)?)?,
                CalendarOf::Base(c) => {
                    p.base_calendar_mut(c)?.set_working(weekdays_param(v)?)?;
                    p.check_resource_weeks()?;
                }
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "calendar.setWorkingTimes",
        label: "Working Times",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "weekday": {"type": "string", "enum": WEEKDAYS},
                    "also": {"type": "array", "items": {"type": "string", "enum": WEEKDAYS}, "description": "other weekdays given the same"},
                    "times": times("the weekday's working times, e.g. [\"8:00-12:00\", \"13:00-17:00\"]; none makes it non-working (a week with no working day is refused). Required unless `fromProject`"),
                    "resource": calendar_resource(),
                    "calendar": calendars::calendar_id(" to change; absent, the project calendar"),
                    "fromProject": {"type": "boolean", "description": "with `resource` and without `times`: the weekday follows its base calendar's working times again"},
                }),
                &["weekday"],
            )
        },
        run: |p, v| {
            let mut days = vec![str_param(v, "weekday")?];
            for day in v.get("also").and_then(Value::as_array).into_iter().flatten() {
                days.push(day.as_str().ok_or_else(|| CmdError::Params("`also` holds weekday names, e.g. \"Mon\"".into()))?);
            }
            let from_project = v.get("fromProject").and_then(Value::as_bool).unwrap_or(false);
            let on = calendars::target(p, v)?;
            let times = match (on, from_project, v.get("times").is_some()) {
                (_, true, true) => return Err(CmdError::Params("give `times` or `fromProject`, not both".into())),
                (CalendarOf::Base(_), true, false) => return Err(CmdError::Params("`fromProject` is for a resource's calendar".into())),
                (CalendarOf::Resource(_), true, false) => None,
                (_, false, _) => Some(times_param(v)?),
            };
            let index = |day: &str| WEEKDAYS.iter().position(|w| *w == day);
            let days = days
                .into_iter()
                .map(|d| index(d).ok_or_else(|| CmdError::Params(format!("a weekday must be one of {}", WEEKDAYS.join(", ")))))
                .collect::<Result<Vec<_>, _>>()?;
            match on {
                CalendarOf::Resource(r) => p.set_resource_weekdays_times(r, &days, times)?,
                CalendarOf::Base(c) => {
                    for i in days {
                        p.base_calendar_mut(c)?.set_weekday_times(i, times.clone().unwrap_or_default())?;
                    }
                    p.check_resource_weeks()?;
                }
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "calendar.addException",
        label: "Add Exception",
        effect: Effect::Edit,
        schema: || calendars::exception_schema(calendar_resource()),
        run: calendars::add_exceptions,
    },
    CommandSpec {
        id: "calendar.removeException",
        label: "Remove Exception",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "date": {"type": "string", "format": "date", "description": "YYYY-MM-DD: a single day's exception; give this or `index`"},
                    "index": {"type": "integer", "minimum": 1, "maximum": model::MAX_RULES, "description": "the position of a named exception, 1 first"},
                    "resource": calendar_resource(),
                    "calendar": calendars::calendar_id(" to change; absent, the project calendar"),
                }),
                &[],
            )
        },
        run: |p, v| {
            let on = calendars::target(p, v)?;
            match (calendars::index_param(v)?, v.get("date"), on) {
                (Some(_), Some(_), _) => return Err(CmdError::Params("give `date` or `index`, not both".into())),
                (Some(i), None, _) => p.remove_named_exception(on, i)?,
                (None, _, CalendarOf::Resource(r)) => p.remove_resource_exception(r, any_date_param(v, "date")?)?,
                (None, _, CalendarOf::Base(c)) => p.base_calendar_mut(c)?.remove_exception(any_date_param(v, "date")?)?,
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "calendar.setWorkWeeks",
        label: "Work Weeks",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "weeks": calendars::work_weeks(),
                    "resource": calendar_resource(),
                    "calendar": calendars::calendar_id(" to change; absent, the project calendar"),
                }),
                &["weeks"],
            )
        },
        run: |p, v| Ok(p.set_work_weeks(calendars::target(p, v)?, calendars::work_weeks_param(v)?)?),
    },
    CommandSpec {
        id: "calendar.add",
        label: "New Calendar",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "unique (any case)"},
                    "preset": {"type": "string", "enum": ["Standard", "24 Hours", "Night Shift"], "description": "what it starts as: Standard (the default) is Monday to Friday, 8:00-12:00 and 13:00-17:00"},
                    "copyOf": calendars::calendar_id(" to copy instead: its working week and work weeks, not its exceptions"),
                }),
                &["name"],
            )
        },
        run: |p, v| {
            let new = match (opt_str_param(v, "preset"), calendars::opt_calendar_param(v, "copyOf")?) {
                (Some(_), Some(_)) => return Err(CmdError::Params("give `preset` or `copyOf`, not both".into())),
                (_, Some(id)) => model::NewCalendar::CopyOf(id),
                (Some("24 Hours"), _) => model::NewCalendar::AllHours,
                (Some("Night Shift"), _) => model::NewCalendar::NightShift,
                _ => model::NewCalendar::Standard,
            };
            p.add_calendar(str_param(v, "name")?, new)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "calendar.rename",
        label: "Rename Calendar",
        effect: Effect::Edit,
        schema: || {
            let name = json!({"type": "string", "description": "unique (any case)"});
            object(json!({"calendar": calendars::calendar_id(""), "name": name}), &["calendar", "name"])
        },
        run: |p, v| Ok(p.rename_calendar(calendars::calendar_param(v, "calendar")?, str_param(v, "name")?)?),
    },
    CommandSpec {
        id: "calendar.delete",
        label: "Delete Calendar",
        effect: Effect::Destructive,
        schema: || object(json!({"calendar": calendars::calendar_id(": not the project calendar, nor one a task or resource uses")}), &["calendar"]),
        run: |p, v| Ok(p.delete_calendar(calendars::calendar_param(v, "calendar")?)?),
    },
    CommandSpec {
        id: "calendar.setProject",
        label: "Project Calendar",
        effect: Effect::Edit,
        schema: || {
            let what = " to make the project calendar. Resources that followed the old one stay on it";
            object(json!({"calendar": calendars::calendar_id(what)}), &["calendar"])
        },
        run: |p, v| Ok(p.set_project_calendar(calendars::calendar_param(v, "calendar")?)?),
    },
    CommandSpec {
        id: "task.setCalendar",
        label: "Task Calendar",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "calendar": calendars::calendar_id(" the task is worked on; absent, none: its resources' calendars, or the project calendar"),
                    "ignoreResourceCalendars": {"type": "boolean", "description": "with a calendar: true schedules on it alone; false (the default) only in time the task's calendar and each resource's share"},
                }),
                &["id"],
            )
        },
        run: |p, v| {
            let ignore = v.get("ignoreResourceCalendars").and_then(Value::as_bool).unwrap_or(false);
            Ok(p.set_task_calendar(id_param(v)?, calendars::opt_calendar_param(v, "calendar")?, ignore)?)
        },
    },
    CommandSpec {
        id: "resource.setBaseCalendar",
        label: "Base Calendar",
        effect: Effect::Edit,
        schema: || {
            object(json!({"id": resource_id(": a work resource"), "calendar": calendars::calendar_id(" its own is based on")}), &["id", "calendar"])
        },
        run: |p, v| Ok(p.set_resource_base(resource_param(v)?, calendars::calendar_param(v, "calendar")?)?),
    },
    CommandSpec {
        id: "resource.add",
        label: "New Resource",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "unique (any case); no [ ] or commas. Absent: `Resource n`"},
                    "type": {"type": "string", "enum": model::ResourceType::NAMES, "description": "Work (the default): people and equipment; Material: consumables; Cost: costs that don't depend on work"},
                    "before": resource_id(" to insert above; the end if absent"),
                }),
                &[],
            )
        },
        run: |p, v| {
            let kind = match v.get("type").and_then(Value::as_str) {
                Some(t) => model::ResourceType::from_name(t)?,
                None => model::ResourceType::Work,
            };
            p.add_resource(v.get("name").and_then(Value::as_str), kind, opt_resource_param(v, "before")?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "resource.rename",
        label: "Resource Name",
        effect: Effect::Edit,
        schema: || {
            object(json!({"id": resource_id(""), "name": {"type": "string", "description": "unique (any case); no [ ] or commas"}}), &["id", "name"])
        },
        run: |p, v| {
            p.rename_resource(resource_param(v)?, str_param(v, "name")?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "resource.set",
        label: "Resource Information",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": resource_id(""),
                    "type": {"type": "string", "enum": model::ResourceType::NAMES, "description": "applied first; the other fields given must suit the new type"},
                    "initials": {"type": "string"},
                    "group": {"type": "string"},
                    "maxUnits": {"type": "number", "minimum": 0, "maximum": model::MAX_UNITS / model::UNITS_PER_PERCENT, "description": "work resources: percent of full time, up to two decimal places (100 is full time, 50 half time)"},
                    "materialLabel": {"type": "string", "description": "material resources: the unit it is counted in, e.g. tons"},
                    "standardRate": money("work resources: per hour; materials: per unit of the material label"),
                    "overtimeRate": money("work resources: per hour of overtime"),
                    "costPerUse": money("work and material resources: charged once per assignment"),
                    "accrueAt": {"type": "string", "enum": model::AccrueAt::NAMES, "description": "when the cost is incurred; Prorated (the default) spreads it over the work"},
                    "email": {"type": "string", "description": "work and cost resources"},
                    "logon": {"type": "string", "description": "work resources: the account they sign in with at work, kept as text and never used to sign in"},
                    "code": {"type": "string", "description": "any code you use: a cost centre, a payroll number"},
                    "booking": {"type": "string", "enum": ["Committed", "Proposed"]},
                    "generic": {"type": "boolean", "description": "a role, not a person"},
                    "inactive": {"type": "boolean", "description": "keeps its assignments and can't be given new ones"},
                    "budget": {"type": "boolean", "description": "a budget resource, for the whole project and never on a task"},
                    "budgetAmount": {"type": "string", "description": "budget resources: the project's budget for it, as typed: work (100h), a quantity (5 tons) or money (£500), by its type; empty clears it"},
                    "canLevel": {"type": "boolean", "description": "work resources: whether leveling may delay its work; true unless set"},
                    "notes": {"type": "string", "maxLength": model::MAX_NOTES},
                    "hyperlink": object(json!({"address": {"type": "string"}, "display": {"type": "string"}, "subAddress": {"type": "string"}}), &["address"]),
                }),
                &["id"],
            )
        },
        run: |p, v| {
            p.set_resource(resource_param(v)?, &resource_fields(v)?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "resource.setAvailability",
        label: "Resource Availability",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": resource_id(": a work resource"),
                    "periods": {
                        "type": "array", "maxItems": model::MAX_AVAILABILITY,
                        "description": "every period it is available in, none overlapping; outside them it isn't. Empty: its Max Units all the time",
                        "items": object(json!({
                            "from": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the first day; absent for no beginning"},
                            "to": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the last day; absent for no end"},
                            "units": {"type": "number", "minimum": 0, "maximum": model::MAX_UNITS / model::UNITS_PER_PERCENT, "description": "percent of full time, up to two decimal places"},
                        }), &["units"]),
                    },
                }),
                &["id", "periods"],
            )
        },
        run: |p, v| {
            let mut periods = Vec::new();
            let id = resource_param(v)?;
            let held = &p.resource(id)?.availability;
            for a in v.get("periods").and_then(Value::as_array).into_iter().flatten().take(model::MAX_AVAILABILITY.saturating_add(1)) {
                let day = |k: &str| kept_date_param(a, k, held.iter().flat_map(|h| [h.from, h.to]));
                periods.push(model::Available { from: day("from")?, to: day("to")?, units: percent_param(a, "units")? });
            }
            Ok(p.set_availability(id, &periods)?)
        },
    },
    CommandSpec {
        id: "resource.setRates",
        label: "Cost Rate Table",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": resource_id(": a work or material resource"),
                    "table": {"type": "string", "enum": model::RATE_TABLES, "description": "the cost rate table replaced; A is the one assignments use unless changed"},
                    "rates": {
                        "type": "array", "minItems": 1, "maxItems": model::MAX_TABLE_RATES,
                        "description": "every rate the table has; one without `from` is in force first",
                        "items": object(json!({
                            "from": {"type": "string", "format": "date", "description": "YYYY-MM-DD, the first day these are in force; no two the same"},
                            "standardRate": money("work resources: per hour; materials: per unit of the material label"),
                            "overtimeRate": money("work resources: per hour of overtime"),
                            "costPerUse": money("charged once per assignment starting while in force"),
                        }), &[]),
                    },
                }),
                &["id", "table", "rates"],
            )
        },
        run: |p, v| {
            let table = model::rate_table_from_name(str_param(v, "table")?)?;
            let mut rows = Vec::new();
            let id = resource_param(v)?;
            let held = &p.resource(id)?.rates;
            for r in v.get("rates").and_then(Value::as_array).into_iter().flatten().take(model::MAX_TABLE_RATES.saturating_add(1)) {
                let amount = |k: &str| r.get(k).and_then(Value::as_i64).unwrap_or(0);
                rows.push(model::RateRow {
                    table,
                    from: kept_date_param(r, "from", held.iter().filter(|h| h.table == table).map(|h| h.from))?,
                    standard_rate: amount("standardRate"),
                    overtime_rate: amount("overtimeRate"),
                    cost_per_use: amount("costPerUse"),
                });
            }
            Ok(p.set_rate_table(id, table, &rows)?)
        },
    },
    CommandSpec {
        id: "resource.move",
        label: "Move Resource",
        effect: Effect::Edit,
        schema: || object(json!({"ids": resource_ids("kept in their order"), "to": resource_id(" to move above; the end if absent")}), &["ids"]),
        run: |p, v| {
            p.move_resources(&resource_ids_param(v)?, opt_resource_param(v, "to")?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "resource.delete",
        label: "Delete Resource",
        effect: Effect::Destructive,
        schema: || object(json!({"ids": resource_ids("each is deleted with its assignments")}), &["ids"]),
        run: |p, v| {
            p.delete_resources(&resource_ids_param(v)?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.add",
        label: "Assign Resource",
        effect: Effect::Edit,
        schema: || {
            assignment_schema(
                "those it is already assigned to keep their units",
                json!({"units": units("absent: 100% (or the resource's Max Units if lower), one of a material's label, no cost")}),
                &["resource"],
            )
        },
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let units = units_param(p, resource, v)?;
            // Refused (as already assigned) only when every task has it.
            let todo = holding(p, &tasks, resource, false);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.assign(task, resource, units)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.set",
        label: "Assignment Information",
        effect: Effect::Edit,
        schema: || {
            assignment_schema(
                "those it isn't assigned to are left alone",
                json!({
                    "delay": {"type": "string", "description": "how long a work resource waits after the task starts, as a working duration (`2d`, `4h`); its work stays, so the task can finish later"},
                    "levelingDelay": {"type": "string", "description": "the same, added by levelling: Clear Leveling removes it"},
                    "overtime": {"type": ["number", "string"], "minimum": 0, "description": "how much of its work is overtime, less than all of it: hours as a number, or text with a unit (`8h`). The work stays, and the task gets shorter or a Fixed Duration task's units come down"},
                    "notes": {"type": "string", "maxLength": model::MAX_NOTES},
                    "hyperlink": object(json!({"address": {"type": "string"}, "display": {"type": "string"}, "subAddress": {"type": "string"}}), &["address"]),
                    "actualCost": {"type": ["integer", "null"], "minimum": 0, "maximum": model::MAX_MONEY, "description": "what was really spent on it, in whole minor units of the project currency; null takes it away. For a complete task, or where actual costs are always typed"},
                }),
                &["resource"],
            )
        },
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let wait = |k: &str| match v.get(k) {
                Some(_) => Ok::<_, CmdError>(Some(model::parse_working_duration(str_param(v, k)?, &p.options)?.0)),
                None => Ok(None),
            };
            let (delay, leveling) = (wait("delay")?, wait("levelingDelay")?);
            let notes = v.get("notes").map(|_| str_param(v, "notes")).transpose()?;
            let overtime = v.get("overtime").map(|n| n.as_str().map_or_else(|| format!("{n}h"), str::to_owned));
            let overtime = overtime.map(|t| model::parse_work(&t, &p.options)).transpose()?;
            let spent = match v.get("actualCost") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(_) => Some(Some(int_param(v, "actualCost")?)),
            };
            let link = v.get("hyperlink").map(link_param);
            if delay.is_none() && leveling.is_none() && overtime.is_none() && notes.is_none() && link.is_none() && spent.is_none() {
                return Err(CmdError::Params("give `delay`, `levelingDelay`, `overtime`, `actualCost`, `notes` or `hyperlink`".into()));
            }
            // Refused (as not assigned) only when no task has it.
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                if delay.is_some() || leveling.is_some() {
                    p.set_assignment_delay(task, resource, delay, leveling)?;
                }
                if let Some(o) = overtime {
                    p.set_overtime(task, resource, o)?;
                }
                if let Some(n) = notes {
                    p.set_assignment_notes(task, resource, n)?;
                }
                if let Some(link) = &link {
                    p.set_assignment_hyperlink(task, resource, link)?;
                }
                if let Some(c) = spent {
                    p.set_assignment_actual_cost(task, resource, c)?;
                }
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.setField",
        label: "Custom Fields",
        effect: Effect::Edit,
        schema: || {
            assignment_schema(
                "those it isn't assigned to are left alone",
                json!({"field": field_name(), "value": field_value()}),
                &["resource", "field"],
            )
        },
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let field = p.field_named(FieldTable::Task, str_param(v, "field")?)?;
            let value = field_param(p, field, v)?;
            // Refused (as not assigned) only when no task has it.
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.set_assignment_field(task, resource, field, value.clone())?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.move",
        label: "Reassign Work",
        effect: Effect::Edit,
        schema: || {
            assignment_schema(
                "each of which `resource` is on and `to` isn't",
                json!({
                    "resource": resource_id("who has the work now; "),
                    "to": resource_id("the work resource that takes it over, with the same units and work; "),
                }),
                &["resource", "to"],
            )
        },
        run: |p, v| {
            let (tasks, from) = assignment_params(p, v)?;
            let to = opt_resource_param(v, "to")?.ok_or_else(|| CmdError::Params("`to` (a resource's Unique ID) is required".into()))?;
            for task in tasks {
                p.reassign(task, from, to)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.setContour",
        label: "Work Contour",
        effect: Effect::Edit,
        schema: || {
            assignment_schema(
                "those it isn't assigned to are left alone",
                json!({"contour": {"type": "string", "enum": model::Contour::NAMES, "description": "how a work resource's work is spread over the task: the work stays and the task's duration changes, or a Fixed Duration task's units"}}),
                &["resource", "contour"],
            )
        },
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let contour = model::Contour::from_name(str_param(v, "contour")?)?;
            // Refused (as not assigned) only when no task has it.
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.set_contour(task, resource, contour)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.setRateTable",
        label: "Cost Rate Table of an Assignment",
        effect: Effect::Edit,
        schema: || {
            assignment_schema(
                "those it isn't assigned to are left alone",
                json!({"table": {"type": "string", "enum": model::RATE_TABLES, "description": "which of the resource's cost rate tables its cost comes from"}}),
                &["resource", "table"],
            )
        },
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let table = model::rate_table_from_name(str_param(v, "table")?)?;
            // Refused (as not assigned) only when no task has it.
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.set_assignment_rate_table(task, resource, table)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.setUnits",
        label: "Assignment Units",
        effect: Effect::Edit,
        schema: || assignment_schema("those it isn't assigned to are left alone", json!({"units": units("the new units")}), &["resource", "units"]),
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let units = units_param(p, resource, v)?.ok_or_else(|| CmdError::Params("`units` (text) is required".into()))?;
            // Refused (as not assigned) only when no task has it.
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.set_assignment_units(task, resource, units)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.setWork",
        label: "Assignment Work",
        effect: Effect::Edit,
        schema: || {
            let work = json!({"type": ["number", "string"], "minimum": 0, "description": "the work resource's work on each: hours as a number (20, 7.5), or text with a unit (30m, 20h, 2d, 1w). Fixed Units and Fixed Work tasks change duration, Fixed Duration tasks its units; the other resources' work stays."});
            assignment_schema("those it isn't assigned to are left alone", json!({"work": work}), &["resource", "work"])
        },
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let work = work_param(p, v)?;
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.set_assignment_work(task, resource, work)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "assignment.setDayActualWork",
        label: "Actual Work on a Day",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "task": {"type": "integer", "description": "the task's Unique ID; the others' work done on it stays as it is"},
                    "resource": {"type": "integer", "description": "the work resource's Unique ID"},
                    "date": {"type": "string", "format": "date", "description": "a working day of the assignment, YYYY-MM-DD, with the days before it typed already"},
                    "work": {"type": ["number", "string"], "minimum": 0, "description": "the work done that day: hours as a number, or text with a unit (`90m`). What it leaves of the day's work is still to do, after the rest"},
                }),
                &["task", "resource", "date", "work"],
            )
        },
        run: |p, v| {
            let s = model::schedule(p)?;
            let (task, resource) = day_of(v)?;
            let work = work_param(p, v)?;
            Ok(p.set_day_actual_work(&s, task, resource, typed_day_param(v, work == 0)?, work)?)
        },
    },
    CommandSpec {
        id: "resource.setDayBudget",
        label: "Budget on a Day",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "resource": {"type": "integer", "description": "the budget resource's Unique ID"},
                    "date": {"type": "string", "format": "date", "description": "any day, YYYY-MM-DD"},
                    "amount": {"type": "string", "description": "the project's budget for it that day, as `budgetAmount` of `resource.set` is typed (100h, 5 tons, £500); empty is none. The other days keep theirs, and its budget is all of them"},
                    "baseline": {"type": "integer", "minimum": 0, "maximum": 10, "description": "types over the budget as this baseline saved it (0 is Baseline, 1 to 10 are Baseline 1 to 10); absent, the budget as it is now"},
                }),
                &["resource", "date", "amount"],
            )
        },
        run: |p, v| {
            let s = model::schedule(p)?;
            let resource =
                opt_resource_param(v, "resource")?.ok_or_else(|| CmdError::Params("`resource` (a resource's Unique ID) is required".into()))?;
            let amount = str_param(v, "amount")?;
            let day = typed_day_param(v, amount.trim().is_empty())?;
            if v.get("baseline").is_some() {
                let slot = u8::try_from(int_param(v, "baseline")?).unwrap_or(u8::MAX);
                return Ok(p.set_day_baseline_budget(resource, slot, day, amount)?);
            }
            Ok(p.set_day_budget(&s, resource, day, amount)?)
        },
    },
    CommandSpec {
        id: "task.setDayActualCost",
        label: "Actual Cost on a Day",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "date": {"type": "string", "format": "date", "description": "any day, YYYY-MM-DD"},
                    "cost": money("what the task cost that day, its resources and its fixed cost together, shared among them; the other days keep theirs. The task is complete, or in a plan whose actual costs are typed (`project.setOptions`)"),
                }),
                &["id", "date", "cost"],
            )
        },
        run: |p, v| {
            let s = model::schedule(p)?;
            let cost = int_param(v, "cost")?;
            Ok(p.set_task_day_actual_cost(&s, id_param(v)?, typed_day_param(v, cost == 0)?, cost)?)
        },
    },
    CommandSpec {
        id: "assignment.setDayActualCost",
        label: "Actual Cost on a Day",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "task": {"type": "integer", "description": "the task's Unique ID: complete, or in a plan whose actual costs are typed (`project.setOptions`)"},
                    "resource": {"type": "integer", "description": "the resource's Unique ID"},
                    "date": {"type": "string", "format": "date", "description": "any day, YYYY-MM-DD"},
                    "cost": money("what the resource's part in the task cost that day; the other days keep theirs, and the assignment's actual cost is all of them"),
                }),
                &["task", "resource", "date", "cost"],
            )
        },
        run: |p, v| {
            let s = model::schedule(p)?;
            let (task, resource) = day_of(v)?;
            let cost = int_param(v, "cost")?;
            Ok(p.set_day_actual_cost(&s, task, resource, typed_day_param(v, cost == 0)?, cost)?)
        },
    },
    CommandSpec {
        id: "assignment.setDayWork",
        label: "Work on a Day",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "task": {"type": "integer", "description": "the task's Unique ID"},
                    "resource": {"type": "integer", "description": "the work resource's Unique ID"},
                    "date": {"type": "string", "format": "date", "description": "a working day of the assignment, YYYY-MM-DD; one after its end makes it longer"},
                    "work": {"type": ["number", "string"], "minimum": 0, "description": "that day's work: hours as a number, or text with a unit (`90m`); 0 splits this resource's work there. The other days keep theirs"},
                }),
                &["task", "resource", "date", "work"],
            )
        },
        run: |p, v| {
            let s = model::schedule(p)?;
            let (task, resource) = day_of(v)?;
            Ok(p.set_day_work(&s, task, resource, date_param(v, "date")?, work_param(p, v)?)?)
        },
    },
    CommandSpec {
        id: "assignment.remove",
        label: "Remove Assignment",
        effect: Effect::Edit,
        schema: || assignment_schema("those it isn't assigned to are left alone", json!({}), &["resource"]),
        run: |p, v| {
            let (tasks, resource) = assignment_params(p, v)?;
            let todo = holding(p, &tasks, resource, true);
            for task in if todo.is_empty() { tasks } else { todo } {
                p.unassign(task, resource)?;
            }
            Ok(())
        },
    },
    CommandSpec {
        id: "task.setResourceNames",
        label: "Resource Names",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"id": task_id(), "text": {"type": "string", "description": "the task's resources by name (not by Unique ID), as Microsoft Project's Resource Names column: Ann[50%], Bob, Concrete[2 tons/d], Travel[£200]; units as `assignment.add` takes them, absent the default. Replaces the task's assignments; empty removes them. A name that isn't a resource yet becomes a new work resource with 100% Max Units."}}),
                &["id", "text"],
            )
        },
        run: |p, v| {
            p.set_resource_names(id_param(v)?, str_param(v, "text")?)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "view.setColumns",
        label: "Columns",
        effect: Effect::Edit,
        schema: || {
            let names: Vec<&str> = model::Column::ALL.iter().map(|c| c.name()).chain(model::CustomField::all().map(|f| f.name())).collect();
            object(
                json!({"columns": {
                    "type": "array",
                    "items": {"type": "string", "enum": names},
                    "maxItems": MAX_COLUMN_NAMES,
                    "description": "the task sheet's columns to show after ID and Task Name, left to right, by heading (any case); the rest are hidden. ID and Task Name always show (listing them changes nothing); a repeat counts once. Saved with the project",
                }}),
                &["columns"],
            )
        },
        run: |p, v| {
            let list =
                v.get("columns").and_then(Value::as_array).ok_or_else(|| CmdError::Params("`columns` (a list of headings) is required".into()))?;
            if list.len() > MAX_COLUMN_NAMES {
                return Err(CmdError::Params(format!("`columns` lists more than {MAX_COLUMN_NAMES} headings")));
            }
            let names = list
                .iter()
                .map(|n| n.as_str().ok_or_else(|| CmdError::Params("`columns` holds headings, e.g. \"Duration\"".into())))
                .collect::<Result<Vec<_>, _>>()?;
            p.columns = model::Columns::from_names(names)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "view.setColumnLook",
        label: "Column Width and Side",
        effect: Effect::Edit,
        schema: || {
            let (least, most) = (model::ColumnLook::MIN_WIDTH, model::ColumnLook::MAX_WIDTH);
            object(
                json!({
                    "column": {"type": "string", "description": "a task sheet column's heading, \"Task Name\" or a custom field's own name (Text1)"},
                    "width": {"type": "integer", "minimum": least, "maximum": most, "description": "in points; absent: as it is"},
                    "align": {"type": "string", "enum": model::Align::NAMES, "description": "the side its text is on; absent: as it is"},
                    "usual": {"type": "boolean", "description": "first put its width and side back to the usual ones"},
                }),
                &["column"],
            )
        },
        run: |p, v| {
            let heading = str_param(v, "column")?.trim();
            let name = if heading.eq_ignore_ascii_case("Task Name") {
                "Task Name"
            } else {
                let known = interchange::SheetColumn::from_name(heading).map(interchange::SheetColumn::name);
                known.ok_or_else(|| CmdError::Params(format!("the task sheet has no column {:?}", heading.chars().take(60).collect::<String>())))?
            };
            let usual = v.get("usual").and_then(Value::as_bool).unwrap_or(false);
            let mut look = p.column_looks.get(name).filter(|_| !usual).copied().unwrap_or_default();
            if v.get("width").is_some() {
                look.width = Some(u16::try_from(int_param(v, "width")?).unwrap_or(0));
            }
            if v.get("align").is_some() {
                let side = str_param(v, "align")?;
                look.align = Some(model::Align::from_name(side).ok_or_else(|| CmdError::Params("`align` is left, centre or right".into()))?);
            }
            Ok(p.set_column_look(name, look)?)
        },
    },
    CommandSpec {
        id: "view.setResourceColumnWidth",
        label: "Resource Sheet Column Width",
        effect: Effect::Edit,
        schema: || {
            let (least, most) = (model::ColumnLook::MIN_WIDTH, model::ColumnLook::MAX_WIDTH);
            object(
                json!({
                    "column": {"type": "string", "description": "a Resource Sheet column's heading, \"Std. Rate\" or a custom field's own name (Text1)"},
                    "width": {"type": "integer", "minimum": least, "maximum": most, "description": "in points; absent: back to the usual one"},
                }),
                &["column"],
            )
        },
        run: |p, v| {
            let width = if v.get("width").is_some() { Some(u16::try_from(int_param(v, "width")?).unwrap_or(0)) } else { None };
            Ok(p.set_resource_width(str_param(v, "column")?, width)?)
        },
    },
    CommandSpec {
        id: "view.setResourceColumns",
        label: "Resource Sheet Columns",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"columns": {
                    "type": "array",
                    "items": field_name(),
                    "maxItems": MAX_COLUMN_NAMES,
                    "description": "the resources' custom fields the Resource Sheet shows after its own columns; the rest are hidden. Saved with the project",
                }}),
                &["columns"],
            )
        },
        run: |p, v| {
            let names = v.get("columns").and_then(Value::as_array).into_iter().flatten().take(MAX_COLUMN_NAMES);
            let field = |c: &Value| -> Result<model::CustomField, CmdError> { Ok(p.field_named(FieldTable::Resource, c.as_str().unwrap_or(""))?) };
            p.resource_columns = names.map(field).collect::<Result<_, _>>()?;
            Ok(())
        },
    },
    CommandSpec {
        id: "view.setGanttFormat",
        label: "Gantt Bars",
        effect: Effect::Edit,
        schema: || {
            let on = |what: &str| json!({"type": "boolean", "description": format!("{what}; absent: as it is")});
            object(
                json!({
                    "critical": on("critical tasks in their own colour"),
                    "slack": on("a line after each bar for its total slack"),
                    "late": on("tasks behind at the status date in their own colour"),
                    "baseline": on("Baseline under each bar"),
                    "links": on("lines for the links"),
                    "slippage": on("a line from where the baseline shown starts to where the task does"),
                    "rollUp": on("the bars and milestones of a folded summary's subtasks on its own bar"),
                    "baselineShown": {"type": "integer", "minimum": 0, "maximum": model::BASELINE_SLOTS - 1, "description": "which baseline the bars and the Tracking Gantt show: 0 is Baseline; absent: as it is"},
                    "barText": {"type": "string", "enum": model::BarText::NAMES, "description": "what to write beside each bar; absent: as it is"},
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut g = p.gantt;
            for (key, part) in [
                ("critical", &mut g.critical),
                ("slack", &mut g.slack),
                ("late", &mut g.late),
                ("baseline", &mut g.baseline),
                ("links", &mut g.links),
                ("slippage", &mut g.slippage),
                ("rollUp", &mut g.roll_up),
            ] {
                *part = v.get(key).and_then(Value::as_bool).unwrap_or(*part);
            }
            if v.get("barText").is_some() {
                g.text = model::BarText::from_name(str_param(v, "barText")?)?;
            }
            if v.get("baselineShown").is_some() {
                g.baseline_shown = u8::try_from(int_param(v, "baselineShown")?).unwrap_or(0);
            }
            p.gantt = g;
            Ok(())
        },
    },
    CommandSpec {
        id: "view.setBarStyles",
        label: "Bar and Text Styles",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ordinary": colour_schema("the colour of tasks' bars"),
                    "critical": colour_schema("of critical tasks', where they have their own"),
                    "late": colour_schema("of late tasks', where they have their own"),
                    "milestone": colour_schema("of every milestone"),
                    "summary": colour_schema("of summary tasks' bars"),
                    "baseline": colour_schema("of the baseline and slippage"),
                    "criticalText": colour_schema("the text of critical tasks"),
                    "lateText": colour_schema("the text of tasks behind at the status date"),
                    "milestoneText": colour_schema("the text of milestones"),
                    "summaryText": colour_schema("the text of summary tasks"),
                    "criticalHighlight": colour_schema("the colour behind the text of critical tasks"),
                    "lateHighlight": colour_schema("of tasks behind at the status date"),
                    "milestoneHighlight": colour_schema("of milestones"),
                    "summaryHighlight": colour_schema("of summary tasks"),
                    "criticalFont": font_schema("how the text of critical tasks is written"),
                    "lateFont": font_schema("of tasks behind at the status date"),
                    "milestoneFont": font_schema("of milestones"),
                    "summaryFont": font_schema("of summary tasks"),
                    "rowLines": {"type": "boolean", "description": "a line under each row of the chart; absent: as it is"},
                    "shadeDaysOff": {"type": "boolean", "description": "days off shaded; absent: as it is"},
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut g = p.gantt;
            let (c, text, behind) = (&mut g.colours, &mut g.text_colours, &mut g.highlights);
            for (key, part) in [
                ("ordinary", &mut c.task),
                ("critical", &mut c.critical),
                ("late", &mut c.late),
                ("milestone", &mut c.milestone),
                ("summary", &mut c.summary),
                ("baseline", &mut c.baseline),
                ("criticalText", &mut text.critical),
                ("lateText", &mut text.late),
                ("milestoneText", &mut text.milestone),
                ("summaryText", &mut text.summary),
                ("criticalHighlight", &mut behind.critical),
                ("lateHighlight", &mut behind.late),
                ("milestoneHighlight", &mut behind.milestone),
                ("summaryHighlight", &mut behind.summary),
            ] {
                *part = colour_param(v, key)?.unwrap_or(*part);
            }
            let f = &mut g.text_fonts;
            let fonts =
                [("criticalFont", &mut f.critical), ("lateFont", &mut f.late), ("milestoneFont", &mut f.milestone), ("summaryFont", &mut f.summary)];
            for (key, font) in fonts {
                set_font(font, v.get(key).unwrap_or(&Value::Null));
            }
            g.row_lines = v.get("rowLines").and_then(Value::as_bool).unwrap_or(g.row_lines);
            g.shade_days_off = v.get("shadeDaysOff").and_then(Value::as_bool).unwrap_or(g.shade_days_off);
            p.gantt = g;
            Ok(())
        },
    },
    CommandSpec {
        id: "file.setPage",
        label: "Page Setup",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "paper": {"type": "string", "enum": model::Paper::NAMES, "description": "absent: as it is"},
                    "landscape": {"type": "boolean", "description": "true: wider than tall; absent: as it is"},
                    "margin": {"type": "integer", "minimum": 0, "maximum": model::PageSetup::MAX_MARGIN, "description": "every margin, in millimetres; absent: as it is"},
                    "chart": {"type": "boolean", "description": "Gantt bars beside the sheet; absent: as it is"},
                    "legend": {"type": "boolean", "description": "what the bars mean, at the foot of each page; absent: as it is"},
                    "scale": {"type": "integer", "minimum": model::PageSetup::MIN_SCALE, "maximum": model::PageSetup::MAX_SCALE, "description": "how large everything is, in percent; absent: as it is"},
                    "fitPages": {"type": "integer", "minimum": 0, "maximum": model::PageSetup::MAX_FIT, "description": "shrink to at most this many pages, whatever the scale; 0: don't; absent: as it is"},
                    "firstDay": {"type": "string", "description": "the first day the bars show (YYYY-MM-DD), empty for the plan's; absent: as it is"},
                    "lastDay": {"type": "string", "description": "the last day the bars show (YYYY-MM-DD), empty for the plan's; absent: as it is"},
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut page = p.page;
            if v.get("paper").is_some() {
                page.paper = model::Paper::from_name(str_param(v, "paper")?)?;
            }
            page.landscape = v.get("landscape").and_then(Value::as_bool).unwrap_or(page.landscape);
            page.legend = v.get("legend").and_then(Value::as_bool).unwrap_or(page.legend);
            page.chart = v.get("chart").and_then(Value::as_bool).unwrap_or(page.chart);
            if v.get("margin").is_some() {
                page.margin = u8::try_from(int_param(v, "margin")?).unwrap_or(u8::MAX);
            }
            if v.get("scale").is_some() {
                page.scale = u8::try_from(int_param(v, "scale")?).unwrap_or(0);
            }
            if v.get("fitPages").is_some() {
                page.fit = Some(u16::try_from(int_param(v, "fitPages")?).unwrap_or(u16::MAX)).filter(|n| *n > 0);
            }
            for (key, day) in [("firstDay", &mut page.from), ("lastDay", &mut page.to)] {
                if v.get(key).is_some() {
                    *day = if str_param(v, key)?.trim().is_empty() { None } else { Some(date_param(v, key)?) };
                }
            }
            page.check()?;
            p.page = page;
            Ok(())
        },
    },
    CommandSpec {
        id: "file.setPageText",
        label: "Headers and Footers",
        effect: Effect::Edit,
        schema: || {
            let part = |where_: &str| json!({"type": "string", "maxLength": model::MAX_PAGE_TEXT, "description": format!("{where_}, with {} for what differs; absent: as it is", model::PageText::CODES.join(", "))});
            object(
                json!({
                    "headerLeft": part("the head of each page, on the left"),
                    "headerCentre": part("in the middle"),
                    "headerRight": part("on the right"),
                    "footerLeft": part("the foot of each page, on the left"),
                    "footerCentre": part("in the middle"),
                    "footerRight": part("on the right"),
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut text = p.page_text.clone();
            let keys = ["headerLeft", "headerCentre", "headerRight", "footerLeft", "footerCentre", "footerRight"];
            for (key, part) in keys.into_iter().zip(text.header.iter_mut().chain(&mut text.footer)) {
                if v.get(key).is_some() {
                    *part = str_param(v, key)?.trim().to_owned();
                }
            }
            text.check()?;
            p.page_text = text;
            Ok(())
        },
    },
    CommandSpec {
        id: "view.setFilter",
        label: "Filter",
        effect: Effect::Edit,
        schema: || {
            let test = object(
                json!({
                    "field": {"type": "string", "description": "a task sheet heading, a custom field, ID, Task Name, % Complete, Total Slack, Actual Start, Actual Finish, Critical, Milestone, Summary, Active or Estimated"},
                    "test": {"type": "string", "enum": model::Compare::NAMES},
                    "value": {"type": "string", "maxLength": model::MAX_FIELD_TEXT, "description": "as typed in the sheet; empty, or absent, for a task with none; for a range, both ends: 10; 20"},
                }),
                &["field", "test"],
            );
            let names: Vec<String> = model::Filter::built_in().into_iter().map(|f| f.name).collect();
            object(
                json!({
                    "name": {"type": "string", "maxLength": model::MAX_FIELD_NAME, "description": format!("without `any`, a ready-made filter: {}. With it, what to call this one", names.join(", "))},
                    "any": {"type": "array", "maxItems": model::MAX_TESTS, "items": {"type": "array", "items": test, "maxItems": model::MAX_TESTS}, "description": "lists of tests: a task shows when it passes every test of any one list. Absent, with no name: every task"},
                    "highlight": {"type": "boolean", "description": "colour the tasks that pass, and hide none; default false"},
                    "summaries": {"type": "boolean", "description": "show the summaries above a task that passes; default true"},
                }),
                &[],
            )
        },
        run: |p, v| {
            let name = v.get("name").and_then(Value::as_str).unwrap_or("").trim();
            let filter = match v.get("any").and_then(Value::as_array) {
                Some(lists) => {
                    let test = |t: &Value| -> Result<model::RowTest, CmdError> {
                        let value = t.get("value").and_then(Value::as_str).unwrap_or("").trim().to_owned();
                        Ok(model::RowTest {
                            field: p.row_field_named(str_param(t, "field")?)?,
                            compare: model::Compare::from_name(str_param(t, "test")?)?,
                            value,
                        })
                    };
                    let most = model::MAX_TESTS.saturating_add(1);
                    let list = |l: &Value| l.as_array().into_iter().flatten().take(most).map(test).collect::<Result<Vec<_>, _>>();
                    Some(model::Filter { name: name.to_owned(), any: lists.iter().take(most).map(list).collect::<Result<_, _>>()? })
                }
                None if name.is_empty() => None,
                None => {
                    let found = model::Filter::built_in().into_iter().find(|f| f.name.eq_ignore_ascii_case(name));
                    Some(found.ok_or_else(|| CmdError::Params(format!("no ready-made filter {:?}", name.chars().take(40).collect::<String>())))?)
                }
            };
            let highlight = v.get("highlight").and_then(Value::as_bool).unwrap_or(false);
            let without_summaries = !v.get("summaries").and_then(Value::as_bool).unwrap_or(true);
            Ok(p.set_arrangement(model::Arrangement { filter, highlight, without_summaries, ..p.arrangement.clone() })?)
        },
    },
    CommandSpec {
        id: "view.setSort",
        label: "Sort",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "by": row_keys("the fields to sort by, the first first; none for ID order"),
                    "keepOutline": {"type": "boolean", "description": "sort each summary's subtasks among themselves; default true"},
                }),
                &["by"],
            )
        },
        run: |p, v| {
            let (sort, flat) = (keys_param(p, v)?, !v.get("keepOutline").and_then(Value::as_bool).unwrap_or(true));
            Ok(p.set_arrangement(model::Arrangement { sort, flat, ..p.arrangement.clone() })?)
        },
    },
    CommandSpec {
        id: "view.setGroup",
        label: "Group",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"by": row_keys("the fields to group by, the outermost first; none for no groups. Summaries don't show while grouped")}),
                &["by"],
            )
        },
        run: |p, v| Ok(p.set_arrangement(model::Arrangement { group: keys_param(p, v)?, ..p.arrangement.clone() })?),
    },
    CommandSpec {
        id: "view.setOutline",
        label: "Outline",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "level": {"type": "integer", "minimum": 1, "maximum": model::MAX_OUTLINE_LEVEL, "description": "show the outline down to this level and hide the rest"},
                    "collapse": ids_for("summaries to hide the subtasks of"),
                    "expand": ids_for("summaries to show the subtasks of"),
                }),
                &[],
            )
        },
        run: |p, v| {
            let mut collapsed = p.arrangement.collapsed.clone();
            if let Some(level) = v.get("level").and_then(Value::as_u64) {
                let outline = model::Outline::of(p);
                let deep = |row: usize| outline.is_summary(row) && u64::from(outline.level(row)) >= level;
                collapsed = p.tasks.iter().enumerate().filter(|(row, _)| deep(*row)).map(|(_, t)| t.id).collect();
            }
            if v.get("collapse").is_some() {
                collapsed.extend(ids_at(v, "collapse")?);
            }
            if v.get("expand").is_some() {
                ids_at(v, "expand")?.iter().for_each(|id| {
                    collapsed.remove(id);
                });
            }
            Ok(p.set_arrangement(model::Arrangement { collapsed, ..p.arrangement.clone() })?)
        },
    },
    CommandSpec {
        id: "view.saveTable",
        label: "Save Table",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "the table's name; one of that name, in any case, is replaced"},
                    "columns": {
                        "type": "array",
                        "items": {"type": "string"},
                        "maxItems": model::MAX_TABLE_COLUMNS,
                        "description": "its columns after ID and Task Name, left to right, by heading: any the built-in tables have (Duration, Baseline Cost, Total Slack, …) or a custom field such as Text1; a repeat counts once",
                    },
                }),
                &["name", "columns"],
            )
        },
        run: |p, v| {
            let name = str_param(v, "name")?;
            if interchange::Table::from_name(name).is_some() {
                return Err(CmdError::Params(format!("{} is a built-in table: use another name", name.trim())));
            }
            let list =
                v.get("columns").and_then(Value::as_array).ok_or_else(|| CmdError::Params("`columns` (a list of headings) is required".into()))?;
            let mut columns: Vec<String> = Vec::new();
            for c in list.iter().take(model::MAX_TABLE_COLUMNS.saturating_add(1)) {
                let text = c.as_str().unwrap_or_default();
                if ["id", "task name", "name"].contains(&text.trim().to_lowercase().as_str()) {
                    continue;
                }
                let c = interchange::SheetColumn::from_name(text)
                    .ok_or_else(|| CmdError::Params(format!("`{}` is not a column of any table", text.chars().take(30).collect::<String>())))?;
                if !columns.iter().any(|x| x == c.name()) {
                    columns.push(c.name().to_owned());
                }
            }
            Ok(p.save_table(model::SavedTable { name: name.to_owned(), columns })?)
        },
    },
    CommandSpec {
        id: "view.deleteTable",
        label: "Delete Table",
        effect: Effect::Edit,
        schema: || object(saved_name("the saved table's name"), &["name"]),
        run: |p, v| Ok(p.delete_table(str_param(v, "name")?)?),
    },
    CommandSpec {
        id: "view.saveView",
        label: "Save View",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "the view's name; one of that name, in any case, is replaced. It keeps the project's filter, sort, group and bar styles as they are now"},
                    "view": {"type": "string", "enum": model::SavedView::KINDS, "description": "which view it is; default Gantt Chart"},
                    "table": table_schema("the table it shows; Entry if absent"),
                }),
                &["name"],
            )
        },
        run: |p, v| {
            let table = v.get("table").map_or(Ok("Entry"), |_| str_param(v, "table"))?;
            let known = interchange::Table::named(table, p).ok_or_else(|| CmdError::Params("`table` isn't a table's name".into()))?;
            let table = known.title(p).to_owned();
            let view = v.get("view").map_or(Ok("Gantt Chart"), |_| str_param(v, "view"))?;
            Ok(p.save_view(str_param(v, "name")?, view, &table)?)
        },
    },
    CommandSpec {
        id: "view.useView",
        label: "Show Saved View",
        effect: Effect::Edit,
        schema: || object(saved_name("the saved view whose filter, sort, group and bar styles the project takes"), &["name"]),
        run: |p, v| Ok(p.use_view(str_param(v, "name")?)?),
    },
    CommandSpec {
        id: "view.deleteView",
        label: "Delete View",
        effect: Effect::Edit,
        schema: || object(saved_name("the saved view's name"), &["name"]),
        run: |p, v| Ok(p.delete_view(str_param(v, "name")?)?),
    },
    CommandSpec {
        id: "view.setProjectSummary",
        label: "Project Summary Task",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"show": {"type": "boolean", "description": "whether the task sheet shows the whole project as row 0. Saved with the project"}}),
                &["show"],
            )
        },
        run: |p, v| {
            p.show_summary = v.get("show").and_then(Value::as_bool).ok_or_else(|| CmdError::Params("`show` (true or false) is required".into()))?;
            Ok(())
        },
    },
    CommandSpec {
        id: "baseline.set",
        label: "Set Baseline",
        // Destructive over a slot in use: [`Session::effect`].
        effect: Effect::Destructive,
        schema: || {
            baseline_schema(
                "Each task's and assignment's scheduled start, finish, duration, work and cost are copied into the slot, replacing what it held for them; the summaries above selected tasks are recalculated from their subtasks. With every task, the budgets are saved too. Never recomputed later",
                json!({"saved": {"type": "string", "format": "date", "description": "YYYY-MM-DD, when the baseline was saved, shown beside the slot (the project never reads the clock); absent, none is recorded"}}),
            )
        },
        run: |p, v| {
            let (slot, tasks) = (baseline_slot(v)?, scope_param(v)?);
            let saved = match v.get("saved") {
                Some(_) => Some(date_param(v, "saved")?),
                None => None,
            };
            let schedule = model::schedule(p)?;
            p.set_baseline(&schedule, slot, tasks.as_deref(), saved)?;
            Ok(())
        },
    },
    CommandSpec {
        id: "baseline.setInterim",
        label: "Set Interim Plan",
        effect: Effect::Destructive,
        schema: || {
            object(
                json!({
                    "plan": {"type": "integer", "minimum": 1, "maximum": 10, "description": "1 to 10: the dates go into the custom fields Start1 and Finish1 to Start10 and Finish10, replacing what they held"},
                    "fromBaseline": {"type": "integer", "minimum": 0, "maximum": model::BASELINE_SLOTS - 1, "description": "copy a baseline's dates; absent, the scheduled ones"},
                    "fromPlan": {"type": "integer", "minimum": 1, "maximum": 10, "description": "copy another interim plan's dates"},
                    "tasks": ids_for("the selected tasks; absent, the whole project"),
                }),
                &["plan"],
            )
        },
        run: |p, v| {
            let small = |k: &str| v.get(k).map(|_| int_param(v, k).map(|n| u8::try_from(n).unwrap_or(u8::MAX))).transpose();
            let from = match (small("fromBaseline")?, small("fromPlan")?) {
                (Some(_), Some(_)) => return Err(CmdError::Params("give `fromBaseline` or `fromPlan`, not both".into())),
                (Some(b), None) => model::InterimFrom::Baseline(b),
                (None, Some(n)) => model::InterimFrom::Interim(n),
                (None, None) => model::InterimFrom::Scheduled,
            };
            let schedule = model::schedule(p)?;
            Ok(p.set_interim(&schedule, from, small("plan")?.unwrap_or(0), scope_param(v)?.as_deref())?)
        },
    },
    CommandSpec {
        id: "baseline.clear",
        label: "Clear Baseline",
        effect: Effect::Destructive,
        schema: || baseline_schema("Their assignments' baselines go with them; summaries are not recalculated", json!({})),
        run: |p, v| {
            p.clear_baseline(baseline_slot(v)?, scope_param(v)?.as_deref())?;
            Ok(())
        },
    },
    // Undo, redo, import and export are handled by `Session::run`; they're here for their metadata.
    CommandSpec { id: "edit.copy", label: "Copy", effect: Effect::Read, schema: || copy_schema("copy; each with its subtasks"), run: |_, _| Ok(()) },
    CommandSpec {
        id: "edit.cut",
        label: "Cut",
        effect: Effect::Destructive,
        schema: || copy_schema("cut; each with its subtasks"),
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "edit.paste",
        label: "Paste",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "rows": {"type": "string", "description": "tasks as lines: tab-separated under a row of headings with Task Name among them, or a name on each line; absent, or as edit.copy gave it: what was last copied, with its links, assignments and notes"},
                    "before": above("paste"),
                }),
                &[],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "edit.replace",
        label: "Replace",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "ids": ids_for("the tasks to replace in; every task if absent"),
                    "field": {"type": "string", "description": "Task Name, Resource Names, Notes, or a custom text field by its name"},
                    "find": {"type": "string", "description": "the words to find, as they are: no patterns"},
                    "with": {"type": "string", "description": "what to put in their place"},
                    "matchCase": {"type": "boolean", "description": "whether capitals must match; absent: no"},
                }),
                &["field", "find", "with"],
            )
        },
        run: |p, v| {
            let ids = if v.get("ids").is_some() { ids_param(v)? } else { p.tasks.iter().map(|t| t.id).collect() };
            let (field, find, with) = (str_param(v, "field")?.trim(), str_param(v, "find")?, str_param(v, "with")?);
            let case = v.get("matchCase").and_then(Value::as_bool).unwrap_or(false);
            let new = |text: &str| model::replace_text(text, find, with, case);
            let is = |n: &str| field.eq_ignore_ascii_case(n);
            let custom = if is("Task Name") || is("Resource Names") || is("Notes") { None } else { Some(p.field_named(FieldTable::Task, field)?) };
            if let Some(f) = custom {
                if f.kind() != model::FieldKind::Text {
                    return Err(CmdError::Params(format!("{} isn't text to replace in", f.name())));
                }
                p.check_not_rolled_up(&ids, f)?;
            }
            for id in ids {
                let task = p.task_mut(id)?;
                if let Some(f) = custom {
                    let text = match task.details.custom.get(&f) {
                        Some(model::FieldValue::Text(t)) => new(t),
                        _ => None,
                    };
                    if let Some(t) = text {
                        let value = field_param(p, f, &json!({"value": t}))?;
                        p.set_task_field(id, f, value)?;
                    }
                } else if is("Task Name") {
                    if let Some(t) = new(&task.name) {
                        task.name = name(&t);
                    }
                } else if is("Notes") {
                    if let Some(t) = new(&task.details.notes) {
                        p.set_notes(id, &t)?;
                    }
                } else if let Some(t) = new(&p.resource_names(id)) {
                    p.set_resource_names(id, &t)?;
                }
            }
            Ok(())
        },
    },
    CommandSpec { id: "edit.undo", label: "Undo", effect: Effect::Edit, schema: no_params, run: |_, _| Ok(()) },
    CommandSpec { id: "edit.redo", label: "Redo", effect: Effect::Edit, schema: no_params, run: |_, _| Ok(()) },
    CommandSpec {
        id: "file.import",
        label: "Import",
        effect: Effect::File,
        schema: || {
            let formats: Vec<&str> = interchange::Format::IMPORTS.iter().map(|f| f.code()).collect();
            object(
                json!({
                    "format": {"type": "string", "enum": formats, "description": "mspdi: Microsoft Project XML; csv: comma- or semicolon-separated values, UTF-8, whose first row names the columns (Task Name required; Duration, Predecessors by row, Resource Names, Outline Level, Constraint Type, Constraint Date and Deadline read); txt: the same with tabs between the cells; mpp: a Microsoft Project file, Project 2007 and later"},
                    "path": {"type": "string", "description": "the file to import; it becomes a new, untitled project in place of the open one (never merged into it), with an import report"},
                }),
                &["format", "path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.takeResources",
        label: "Take Resources from a Pool",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "the plan whose resources to take: a .projectcraft file, or one file.import takes; it is only read"},
                    "planWins": {"type": "boolean", "description": "a resource both have stays this plan's; absent: it becomes the pool's"},
                }),
                &["path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "task.linkExternal",
        label: "Link to Another Plan's Task",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "id": task_id(),
                    "path": {"type": "string", "description": "the other plan: a .projectcraft file, or one file.import takes; it is only read"},
                    "predecessor": {"type": "integer", "description": "the Unique ID there of the task this one follows; it gets a row here, held at its dates there"},
                    "type": {"type": "string", "enum": ["FS", "SS", "FF", "SF"], "description": "default FS"},
                    "lag": {"type": "string", "description": "as in task.setPredecessors, such as 2d or -4h; default none"},
                }),
                &["id", "path", "predecessor"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.insertProject",
        label: "Insert Project",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "the plan to insert: a .projectcraft file, or one file.import takes; it is only read. Its tasks go under a summary task of its name, as they are there now, until project.updateExternal. Commands that change its tasks change the project itself, held here until project.saveInserted"},
                    "before": {"type": "integer", "description": "the Unique ID of the task to insert it above; at the end if absent"},
                }),
                &["path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.updateExternal",
        label: "Update Links Between Projects",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "the plan, of the same file name as when linked, whose tasks here to bring up to date: name, duration and dates; it is only read"},
                    "dropChanges": {"type": "boolean", "description": "drop what was changed here of an inserted project and not saved to its file; absent, it is refused then"},
                }),
                &["path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.saveInserted",
        label: "Save Inserted Project",
        effect: Effect::File,
        schema: || {
            object(
                json!({
                    "name": {"type": "string", "description": "the file name of an inserted project whose tasks were changed here: they are written to its own file, unless that has been changed since. Not undone by edit.undo"},
                    "path": {"type": "string", "description": "where the file is; absent, where it was last looked at, or beside this plan"},
                }),
                &["name"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.showFollowers",
        label: "Show What Follows in Another Plan",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "a plan with tasks that follow this one's: each gets a row here, held at its dates there; it is only read"},
                    "name": {"type": "string", "description": "this plan's file name, as the other plan was linked to it"},
                }),
                &["path", "name"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.countPlan",
        label: "Count Another Plan's Work",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({"path": {"type": "string", "description": "a plan that shares resources with this one, by name: a .projectcraft file, or one file.import takes; it is only read, and its work as it is now is kept under its file name"}}),
                &["path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.forgetPlan",
        label: "Stop Counting a Plan's Work",
        effect: Effect::Edit,
        schema: || object(json!({"name": {"type": "string", "description": "the file name project.countPlan kept it under"}}), &["name"]),
        run: |p, v| Ok(p.forget_plan(str_param(v, "name")?)?),
    },
    CommandSpec {
        id: "project.shareResources",
        label: "Share Resources",
        effect: Effect::Edit,
        schema: || {
            object(
                json!({
                    "path": {"type": "string", "description": "the resource pool: a plan whose resources this one shares. They come in, with the work of the other plans that share it; it is only read. A .projectcraft file, or one file.import takes, which can't be updated from here"},
                    "planWins": {"type": "boolean", "description": "a resource both have stays this plan's; absent: it becomes the pool's"},
                }),
                &["path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.refreshPool",
        label: "Refresh Resource Pool",
        effect: Effect::Edit,
        schema: || object(json!({"path": pool_path()}), &[]),
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.checkPool",
        label: "Look at What Updating the Pool Would Change",
        effect: Effect::Read,
        schema: || object(json!({"path": pool_path(), "name": own_file(), "as": known_as()}), &["name"]),
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.updatePool",
        label: "Update Resource Pool",
        effect: Effect::Destructive,
        schema: || {
            object(
                json!({
                    "path": pool_path(),
                    "name": own_file(),
                    "as": known_as(),
                    "seen": {"type": "string", "description": "the version project.checkPool said: refused if the pool isn't that one any more"},
                }),
                &["name"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.leavePool",
        label: "Take This Plan's Work out of the Pool",
        effect: Effect::Destructive,
        schema: || {
            object(
                json!({
                    "path": pool_path(),
                    "name": own_file(),
                    "as": {"type": "string", "enum": ["renamed"], "description": "when the pool knows this plan by another file name: the work is this plan's all the same; absent, it is refused then"},
                }),
                &["name"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec {
        id: "project.stopSharing",
        label: "Stop Sharing Resources",
        effect: Effect::Edit,
        schema: no_params,
        run: |p, _| Ok(p.stop_sharing()?),
    },
    CommandSpec {
        id: "file.compare",
        label: "Compare Projects",
        effect: Effect::Read,
        schema: || {
            object(
                json!({"path": {"type": "string", "description": "an earlier version of the open plan: a .projectcraft file, or one file.import takes; it is only read"}}),
                &["path"],
            )
        },
        run: |_, _| Ok(()),
    },
    CommandSpec { id: "file.export", label: "Export", effect: Effect::File, schema: export_schema, run: |_, _| Ok(()) },
    CommandSpec { id: "file.exportCheck", label: "Export check", effect: Effect::Read, schema: export_schema, run: |_, _| Ok(()) },
];

/// Whether what a baseline saved in `now` is something else in `then`; or, if `gone`, not there.
fn changes_baselines(now: &Project, then: &Project, gone: bool) -> bool {
    use std::collections::BTreeMap;
    let tasks: BTreeMap<_, _> = then.tasks.iter().map(|t| (t.id, &t.baselines)).collect();
    let assignments: BTreeMap<_, _> = then.assignments.iter().map(|a| ((a.task, a.resource), &a.baselines)).collect();
    let budgets: BTreeMap<_, _> = then.resources.iter().map(|r| (r.id, &r.details.budget_baselines)).collect();
    now.tasks.iter().any(|t| t.baselines.iter().any(|b| tasks.get(&t.id).and_then(|x| x.iter().find(|x| x.slot == b.slot)).map_or(gone, |x| x != b)))
        || now.assignments.iter().any(|a| {
            let there = assignments.get(&(a.task, a.resource));
            a.baselines.iter().any(|b| there.and_then(|x| x.iter().find(|x| x.slot == b.slot)).map_or(gone, |x| x != b))
        })
        || now
            .resources
            .iter()
            .any(|r| r.details.budget_baselines.iter().any(|(slot, b)| budgets.get(&r.id).and_then(|x| x.get(slot)).map_or(gone, |x| x != b)))
}

/// The assignment whose day is typed.
fn day_of(v: &Value) -> Result<(TaskId, ResourceId), CmdError> {
    let id = |k: &str| {
        let id = v.get(k).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok());
        id.ok_or_else(|| CmdError::Params(format!("`{k}` is a Unique ID")))
    };
    Ok((TaskId(id("task")?), ResourceId(id("resource")?)))
}

/// A task table by name.
fn table_schema(what: &str) -> Value {
    let names = interchange::Table::ALL.map(interchange::Table::name).join(", ");
    json!({"type": "string", "description": format!("{what}. One of {names}, or a table saved with the project (view.saveTable)")})
}

fn saved_name(what: &str) -> Value {
    json!({"name": {"type": "string", "description": what}})
}

/// Text's font: what is left out stays as it is.
fn font_schema(what: &str) -> Value {
    let on = json!({"type": "boolean"});
    json!({"type": ["object", "null"], "properties": {"bold": on, "italic": on, "underline": on}, "description": format!("{what}; what is left out stays as it is")})
}

fn set_font(font: &mut model::Font, v: &Value) {
    for (key, part) in font.parts() {
        *part = v.get(key).and_then(Value::as_bool).unwrap_or(*part);
    }
}

/// `project.setOptions`'s `unitLabels`: a label for each unit by its name, and `Space`.
fn unit_labels_schema() -> Value {
    let each = model::UnitLabels::WORDS.iter().map(|(u, words)| (u.entry_name().to_owned(), json!({"type": "string", "enum": words})));
    let mut units: serde_json::Map<String, Value> = each.collect();
    units.insert("Space".to_owned(), json!({"type": "boolean"}));
    json!({"type": "object", "properties": units, "description": "how units are labelled where durations and work show, such as {\"Hours\": \"hr\", \"Space\": true} for 40 hrs: one of three for each unit, the short form by default, the longer ones with an s after any amount but 1; Space puts a space before it. All of them can be typed. Units left out keep theirs"})
}

/// `file.export`'s params, and `file.exportCheck`'s: the check works out the export's report
/// (what the file loses or changes) and writes nothing.
fn export_schema() -> Value {
    let formats: Vec<&str> = interchange::Format::EXPORTS.iter().map(|f| f.code()).collect();
    object(
        json!({
            "format": {"type": "string", "enum": formats, "description": "mspdi: Microsoft Project XML, with every task, link, calendar, resource and assignment, and ProjectCraft's computed Start, Finish and slack; csv: the task sheet's shown columns (ID, Task Name and the column chooser's), each cell as the sheet shows it, UTF-8 with a byte order mark, CRLF line ends; txt: the same with tabs between the cells; xlsx: an Excel workbook of the tasks, resources and assignments, with dates, money, hours and percentages as numbers; pdf: the task sheet and its Gantt bars as pages, laid out as file.setPage has them"},
            "path": {"type": "string", "description": "the file to write, named with the format's extension (.xml, .csv, .txt, .xlsx or .pdf); a copy, written atomically: the open project and its undo history are unchanged, and a .projectcraft file is never written"},
            "print": {"type": "string", "enum": interchange::Printout::NAMES, "description": "pdf only: what to print; absent: the Task Sheet with its bars"},
            "report": {"type": "string", "description": "pdf only, in place of print: one of the plan's own reports, by its name"},
            "figures": {"type": "string", "description": "Task Usage and Resource Usage only: what to print of each day, some of Work, Actual Work, Cost, Actual Cost, Cumulative Cost, with commas between; Work if absent"},
            "dates": {"type": "string", "enum": model::DateFormat::ALL.map(|(_, k)| k), "description": "pdf only: how dates are written, such as iso (2026-11-04), day (04/11/2026), month (11/04/2026) or day-month (4 Nov 2026); iso if absent"},
            "pathOf": {"type": "integer", "minimum": 1, "maximum": u32::MAX, "description": "pdf of the Task Sheet only: a task's Unique ID (not its row ID), to colour the bars on its path; absent: the usual colours"},
            "pathShows": {"type": "string", "description": "with pathOf: which tasks on its path, some of Predecessors, Driving Predecessors, Successors, Driven Successors, with commas between; Predecessors, Successors if absent"},
            "table": table_schema("csv, txt, xlsx and pdf only: the task sheet table whose columns are written after ID and Task Name; Entry, the default, is the shown columns; in a file other than a PDF, with Work, costs, Deadline, Type and Effort Driven too if the columns were never changed"),
        }),
        &["format", "path"],
    )
}

/// `edit.copy`'s params, and `edit.cut`'s.
fn copy_schema(what: &str) -> Value {
    object(
        json!({
            "ids": ids_for(what),
            "table": table_schema("the columns of the text for other programs; Entry if absent"),
        }),
        &["ids"],
    )
}

/// A small invented project to try things on.
pub fn sample() -> Session {
    let mut s = Session::new(Project::new("Office move", Date::from_ymd(2026, 11, 2).unwrap_or(Date::EPOCH)));
    let rows: &[(&str, i64, &str)] = &[
        ("Agree the brief", 2, ""),
        ("Survey the new floor", 3, "1"),
        ("Order furniture", 1, "1"),
        ("Furniture delivered", 10, "3"),
        ("Network cabling", 5, "2"),
        ("Pack the old office", 2, "4FS-1, 5"),
        ("Move day", 1, "6"),
        ("Settled in", 0, "7"),
    ];
    for (n, d, preds) in rows {
        let _ = s.run("task.add", &json!({"name": n, "duration": d}));
        let id = s.project.tasks.last().map_or(0, |t| t.id.0);
        let _ = s.run("task.setPredecessors", &json!({"id": id, "text": preds}));
    }
    // Invented people and things.
    let resources = [
        json!({"name": "Priya Shah", "group": "Facilities", "standardRate": 4500, "overtimeRate": 6000}),
        json!({"name": "Tom Okafor", "group": "IT", "maxUnits": 50, "standardRate": 5250}),
        json!({"name": "Removals crew", "group": "Contractors", "maxUnits": 300, "standardRate": 3800, "costPerUse": 15000, "accrueAt": "End"}),
        json!({"name": "Packing boxes", "type": "Material", "materialLabel": "boxes", "standardRate": 250, "accrueAt": "Start"}),
        json!({"name": "Travel", "type": "Cost"}),
    ];
    for mut r in resources {
        let _ = s.run("resource.add", &json!({"name": r["name"]}));
        let id = s.project.resources.last().map_or(0, |r| r.id.0);
        if let Some(m) = r.as_object_mut() {
            m.remove("name");
            m.insert("id".into(), id.into());
        }
        let _ = s.run("resource.set", &r);
    }
    // Who does what: task Unique IDs 1–8 as added above.
    let assigned = [
        (1, "Priya Shah"),
        (2, "Priya Shah[50%], Tom Okafor"),
        (3, "Priya Shah"),
        (5, "Tom Okafor"),
        (6, "Removals crew[200%], Packing boxes[2 boxes/h]"),
        (7, "Removals crew[300%], Priya Shah, Travel[£150.00]"),
    ];
    for (id, text) in assigned {
        let _ = s.run("task.setResourceNames", &json!({"id": id, "text": text}));
    }
    // Costs of the tasks themselves: the furniture, and the cabling contractor's quote.
    for (id, amount) in [(3, 480_000), (5, 125_000)] {
        let _ = s.run("task.setFixedCost", &json!({"id": id, "amount": amount}));
    }
    // The sample opens with nothing to undo.
    s.undo.clear();
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_tasks_start_today_when_asked_and_today_is_known() {
        let mut s = Session::new(Project::new("t", "2026-01-05".parse().unwrap()));
        s.run("project.setOptions", &json!({"newTasksStartToday": true})).unwrap();
        s.run("task.add", &json!({"name": "No clock"})).unwrap();
        s.set_today("2026-01-14".parse().ok());
        s.run("task.add", &json!({"name": "Today"})).unwrap();
        let starts: Vec<_> = s.project.tasks.iter().map(|t| s.schedule.as_ref().unwrap().tasks[&t.id].start.to_string()).collect();
        assert_eq!(starts, ["2026-01-05", "2026-01-14"]);
    }

    #[test]
    fn commands_undo_and_failed_commands_change_nothing() {
        let mut s = sample();
        assert!(s.schedule.is_ok());
        assert!(!s.can_undo());
        let before = s.project.clone();
        s.run("task.setDuration", &json!({"id": 1, "duration": 5})).unwrap();
        assert_ne!(s.project, before);
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, before);
        s.run("edit.redo", &json!({})).unwrap();
        assert!(s.run("task.setPredecessors", &json!({"id": 1, "text": "8"})).is_err());
        assert!(s.run("nope", &json!({})).is_err());
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
    }

    #[test]
    fn columns_are_one_undo_step_and_saved_with_the_project() {
        use model::Column;
        let mut s = sample();
        let before = s.project.clone();
        assert!(s.project.columns.is_default());
        // Older files have no columns: every column shows, and a default project writes none.
        let text = s.save_json().unwrap();
        assert!(!text.contains("\"columns\""), "{text}");
        s.run("view.setColumns", &json!({"columns": ["ID", "Task Name", "start", "Finish", "Resource Names"]})).unwrap();
        assert_eq!(s.project.columns.shown(), &[Column::Start, Column::Finish, Column::ResourceNames]);
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project.columns, s.project.columns);
        assert_eq!((s.steps(true).next(), s.steps(false).count()), (Some("Columns"), 0));
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!((s.steps(true).count(), s.steps(false).next()), (0, Some("Columns")));
        assert_eq!(s.project, before, "one undo step");
        let err = s.run("view.setColumns", &json!({"columns": ["Start", "Colour"]})).unwrap_err().to_string();
        assert!(err.contains("not a column"), "{err}");
        assert_eq!(s.project, before);
        // A column a newer version added is dropped, not refused.
        let mut v: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
        v["columns"] = json!(["Finish", "Sparkle", 7, "Finish", "Cost"]);
        let newer = Session::load_json(&v.to_string()).unwrap();
        assert_eq!(newer.project.columns.shown(), &[Column::Finish, Column::Cost]);
    }

    #[test]
    fn a_saved_table_s_columns_are_exported_by_its_name() {
        let mut s = sample();
        s.run("view.saveTable", &json!({"name": "Money", "columns": ["cost", "ID", "Total Slack", "Cost"]})).unwrap();
        assert_eq!(s.project.saved_tables[0].columns, ["Cost", "Total Slack"]);
        for (name, columns) in [("Entry", json!(["Cost"])), ("Mine", json!(["Colour"])), ("Mine", json!([7])), ("", json!(["Cost"]))] {
            assert!(s.run("view.saveTable", &json!({"name": name, "columns": columns})).is_err(), "{name} {columns}");
        }
        let path = std::env::temp_dir().join(format!("projectcraft-own-table-{}.csv", std::process::id()));
        let to = |table: &str| json!({"format": "csv", "path": path, "table": table});
        s.run("file.export", &to("money")).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(text.lines().next().unwrap().ends_with("Name,Cost,Total Slack"), "{text}");
        assert!(s.run("file.export", &to("Moneys")).is_err());
    }

    #[test]
    fn every_command_has_a_closed_schema_and_unknown_params_are_refused() {
        for c in commands() {
            let schema = (c.schema)();
            assert_eq!(schema["type"], "object", "{}", c.id);
            assert_eq!(schema["additionalProperties"], false, "{}", c.id);
            assert!(schema["properties"].is_object(), "{}", c.id);
        }
        let listed = describe();
        let ids: Vec<&str> = listed.as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert!(ids.contains(&"edit.undo") && ids.contains(&"task.delete"));
        assert_eq!(describe()[0]["effect"], "edit");
        assert_eq!(commands().iter().find(|c| c.id == "task.delete").unwrap().effect, Effect::Destructive);

        let mut s = sample();
        let before = s.project.clone();
        let e = s.run("task.add", &json!({"name": "x", "durration": 3})).unwrap_err().to_string();
        assert!(e.contains("durration"), "{e}");
        assert!(s.run("edit.undo", &json!({"steps": 2})).is_err());
        assert!(s.run("task.setDuration", &json!({"id": 1})).unwrap_err().to_string().contains("`duration` is required"));
        assert!(s.run("task.setDuration", &json!({"id": 1, "duration": "5x"})).is_err());
        assert!(s.run("task.setDuration", &json!({"id": 1, "duration": 1.5})).unwrap_err().to_string().contains("whole number or text"));
        assert!(s.run("task.setDuration", &json!({"id": 1, "duration": "50%"})).unwrap_err().to_string().contains("not a duration"));
        assert!(s.run("task.setDuration", &json!({"id": 1, "duration": model::MAX_DAYS + 1})).is_err());
        let e = s.run("task.setConstraint", &json!({"id": 1, "type": "SOON"})).unwrap_err().to_string();
        assert!(e.contains("must be one of ASAP, SNET"), "{e}");
        assert_eq!(s.project, before);
        s.run("task.add", &json!(null)).unwrap();
        s.run("task.add", &json!({"name": "Snag list", "duration": 3})).unwrap();
    }

    /// Shown, saved and exported under its own field name; text that a spreadsheet would run is
    /// written as text.
    #[test]
    fn a_custom_field_can_be_a_column() {
        let mut s = sample();
        s.run("task.setField", &json!({"ids": [1], "field": "Text3", "value": "=1+1"})).unwrap();
        s.run("task.setField", &json!({"ids": [2], "field": "Flag1", "value": true})).unwrap();
        s.run("view.setColumns", &json!({"columns": ["Duration", "Text3", "Flag1"]})).unwrap();
        let back = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(back.project.columns, s.project.columns);
        let csv = s.export(interchange::Format::Csv).unwrap();
        let rows: Vec<&str> = csv.lines().map(|l| l.trim_start_matches('\u{feff}')).collect();
        assert!(rows[0].starts_with("ID,Task Name,Duration,Text3,Flag1"), "{}", rows[0]);
        assert!(rows[1].contains(",'=1+1,No") && rows[2].contains(",,Yes"), "{csv}");
    }

    #[test]
    fn commands_take_unique_ids_that_survive_deletes_and_save() {
        for c in commands() {
            for (k, p) in (c.schema)()["properties"].as_object().unwrap() {
                if ["id", "ids", "text", "before", "to", "task", "resource", "calendar"].contains(&k.as_str()) {
                    assert!(p["description"].as_str().unwrap().contains("Unique ID"), "{}.{k}", c.id);
                }
            }
        }
        let mut s = sample();
        s.run("task.delete", &json!({"ids": [1]})).unwrap();
        // Task 3 is now on row 2; commands still name it 3, and links name Unique IDs.
        assert_eq!(s.project.row_of(TaskId(3)), Some(2));
        s.run("task.setPredecessors", &json!({"id": 4, "text": "3SS+1"})).unwrap();
        assert_eq!(s.project.preds_text_rows(&s.project.task(TaskId(4)).unwrap().preds), "2SS+1");
        s.run("task.add", &json!({})).unwrap();
        assert_eq!(s.project.tasks.last().unwrap().id, TaskId(9), "a deleted Unique ID is never reused");
        let mut round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
        round.run("task.add", &json!({})).unwrap();
        assert_eq!(round.project.tasks.last().unwrap().id, TaskId(10));
    }

    #[test]
    fn dates_outside_microsoft_projects_are_refused_and_an_old_plans_still_open() {
        let mut s = sample();
        for d in ["1984-01-01", "2149-12-31"] {
            s.run("task.setDeadline", &json!({"id": 2, "date": d})).unwrap();
        }
        let before = s.project.clone();
        for d in ["1983-12-31", "2150-01-01"] {
            for (id, params) in [
                ("task.setDeadline", json!({"id": 2, "date": d})),
                ("task.setConstraint", json!({"id": 2, "type": "SNET", "date": d})),
                ("task.setConstraint", json!({"id": 2, "type": "SNET", "date": format!("{d} 09:00")})),
                ("task.setProgress", json!({"id": 2, "actualStart": d})),
                ("task.setField", json!({"ids": [2], "field": "Date1", "value": d})),
                ("project.setStart", json!({"date": d})),
                ("calendar.addException", json!({"date": d})),
                ("calendar.addException", json!({"date": "2026-11-04", "more": [{"date": d}]})),
            ] {
                let e = s.run(id, &params).unwrap_err().to_string();
                assert!(e.contains("dates run from 1984-01-01 to 2149-12-31"), "{id} {params}: {e}");
            }
        }
        assert_eq!(s.project, before);
        // One from before the limits opens, and what it holds can be taken out.
        s.project.calendar.set_exception("1970-01-01".parse().unwrap(), Vec::new()).unwrap();
        let mut old = Session::load_json(&s.save_json().unwrap()).unwrap();
        old.run("calendar.removeException", &json!({"date": "1970-01-01"})).unwrap();
        assert_eq!(old.project, before);
        // In a list sent whole, those it held may stay; no new one may come.
        let day = |t: &str| Some(t.parse::<model::Date>().unwrap());
        let (one, two) = (("1970-01-01", "1970-01-31"), ("1971-01-01", "1971-01-31"));
        let period = |(from, to): (&str, &str)| model::Available { from: day(from), to: day(to), units: 10_000 };
        old.project.set_availability(ResourceId(1), &[period(one), period(two)]).unwrap();
        let rate = |from: Option<&str>| model::RateRow { from: from.and_then(day), standard_rate: 100, ..Default::default() };
        old.project.set_rate_table(ResourceId(1), 0, &[rate(None), rate(Some("1970-01-01")), rate(Some("1971-01-01"))]).unwrap();
        let field = model::CustomField::from_name("Date1").unwrap();
        let listed = |t: &str| model::LookupValue { value: model::FieldValue::Date(day(t).unwrap()), description: String::new(), level: 1 };
        let lookup = model::Lookup { values: vec![listed("1970-01-01"), listed("1971-01-01")], ..Default::default() };
        old.project.set_lookup(FieldTable::Task, field, lookup).unwrap();
        for (d, fits) in [("1970-01-01", true), ("1972-01-01", false)] {
            let periods = json!([{"from": d, "to": "1970-01-31", "units": 100}]);
            let rates = json!([{"standardRate": 100}, {"from": d, "standardRate": 100}]);
            for (id, params) in [
                ("resource.setAvailability", json!({"id": 1, "periods": periods})),
                ("resource.setRates", json!({"id": 1, "table": "A", "rates": rates})),
                ("project.setFieldList", json!({"field": "Date1", "values": [{"value": d}]})),
            ] {
                let ran = old.run(id, &params);
                assert_eq!(ran.is_ok(), fits, "{id} {params}: {ran:?}");
            }
        }
        // A day's amount typed then is cleared, and none is typed.
        old.run("resource.add", &json!({"name": "Fees", "type": "Cost"})).unwrap();
        let fees = old.project.resources.last().unwrap().id;
        old.run("resource.set", &json!({"id": fees.0, "budget": true})).unwrap();
        let s = model::schedule(&old.project).unwrap();
        old.project.set_day_budget(&s, fees, day("1970-01-05").unwrap(), "£5").unwrap();
        let mut budget = |amount: &str| old.run("resource.setDayBudget", &json!({"resource": fees.0, "date": "1970-01-05", "amount": amount}));
        assert!(budget("£6").is_err());
        budget("").unwrap();
        assert!(old.project.resource(fees).unwrap().details.budget_days.is_empty());
    }

    /// The week is judged once every weekday is reset, whatever their order.
    #[test]
    fn weekdays_reset_together_may_pass_through_an_empty_week() {
        let mut s = sample();
        s.run("calendar.setWorkingTimes", &json!({"resource": 1, "weekday": "Sat", "times": ["8:00-12:00"]})).unwrap();
        s.run("calendar.setWorkingTimes", &json!({"resource": 1, "weekday": "Mon", "also": ["Tue", "Wed", "Thu", "Fri"], "times": []})).unwrap();
        let before = s.project.clone();
        s.run("calendar.setWorkingTimes", &json!({"resource": 1, "weekday": "Sat", "fromProject": true})).unwrap_err();
        assert_eq!(s.project, before);
        s.run("calendar.setWorkingTimes", &json!({"resource": 1, "weekday": "Sat", "also": ["Mon"], "fromProject": true})).unwrap();
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, before);
    }

    #[test]
    fn several_days_and_weekdays_change_in_one_step() {
        let mut s = sample();
        let before = s.project.clone();
        let more = json!([{"date": "2026-11-10"}, {"date": "2026-11-17", "finish": "2026-11-18"}]);
        s.run("calendar.addException", &json!({"date": "2026-11-04", "name": "Fair", "more": more})).unwrap();
        let days: Vec<String> = s.project.calendar.rules().exceptions().iter().map(|e| format!("{} {} {}", e.name, e.start, e.finish)).collect();
        assert_eq!(days, ["Fair 2026-11-04 2026-11-04", "Fair 2026-11-10 2026-11-10", "Fair 2026-11-17 2026-11-18"]);
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, before);
        // One that can't be is none of them.
        for bad in [json!([{"date": "2026-11-10"}, {"date": "soon"}]), json!([{"day": 1}]), json!([3])] {
            s.run("calendar.addException", &json!({"date": "2026-11-04", "more": bad})).unwrap_err();
        }
        let repeats = json!({"date": "2026-11-04", "occurrences": 2, "more": [{"date": "2026-11-10"}]});
        s.run("calendar.addException", &repeats).unwrap_err();
        assert_eq!(s.project, before);
        s.run("calendar.setWorkingTimes", &json!({"weekday": "Mon", "also": ["Tue", "Fri"], "times": ["7:00-11:00"]})).unwrap();
        let hours = |s: &Session| (0..5).map(|i| s.project.calendar.weekday_times(i).len()).collect::<Vec<_>>();
        assert_eq!(hours(&s), [1, 1, 2, 2, 1]);
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, before);
    }

    #[test]
    fn a_logon_account_is_a_persons_text() {
        let mut s = sample();
        s.run("resource.set", &json!({"id": 1, "logon": " SITE\\priya "})).unwrap();
        assert_eq!(s.project.resource(ResourceId(1)).unwrap().details.logon, "SITE\\priya");
        assert_eq!(Session::load_json(&s.save_json().unwrap()).unwrap().project, s.project);
        assert!(s.run("resource.set", &json!({"id": 4, "logon": "x"})).is_err(), "a material has none");
        let there = std::env::temp_dir().join(format!("projectcraft-logon-{}.xml", std::process::id()));
        let path = there.display().to_string();
        s.run("file.export", &json!({"format": "mspdi", "path": path})).unwrap();
        let back = Session::import_file(&there, None).unwrap();
        assert_eq!(back.project.resource(ResourceId(1)).unwrap().details.logon, "SITE\\priya");
        std::fs::remove_file(there).unwrap();
    }

    #[test]
    fn calendar_commands_set_weekdays_and_exceptions_and_refuse_a_week_with_none() {
        let mut s = sample();
        let before = s.project.clone();
        s.run("calendar.setWorking", &json!({"weekdays": ["Mon", "tuesday", "WED", "Thu", "Fri", "Sat"]})).unwrap();
        assert_eq!(s.project.calendar.working, [true, true, true, true, true, true, false]);
        for bad in [json!([]), json!(["Funday"]), json!([1]), json!("Mon")] {
            assert!(s.run("calendar.setWorking", &json!({"weekdays": bad})).is_err(), "{bad}");
        }
        let e = s.run("calendar.setWorking", &json!({"weekdays": []})).unwrap_err().to_string();
        assert!(e.contains("at least one working weekday"), "{e}");
        s.run("calendar.addException", &json!({"date": "2026-11-04"})).unwrap();
        s.run("calendar.addException", &json!({"date": "2026-11-08", "working": true})).unwrap();
        assert_eq!(s.project.calendar.exceptions.len(), 2);
        assert!(s.run("calendar.addException", &json!({"date": "2026-02-30"})).is_err());
        s.run("calendar.removeException", &json!({"date": "2026-11-04"})).unwrap();
        assert!(s.run("calendar.removeException", &json!({"date": "2026-11-04"})).unwrap_err().to_string().contains("no exception"));
        for _ in 0..4 {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.project, before);
    }

    #[test]
    fn resource_commands_add_set_move_and_delete_by_unique_id() {
        let mut s = sample();
        assert_eq!(s.project.resources.len(), 5, "the sample has invented resources");
        assert!(s.project.resources.iter().all(|r| r.check().is_ok()));
        let tom = s.project.resource(ResourceId(2)).unwrap();
        assert_eq!((tom.max_units, tom.standard_rate, tom.initials.as_str()), (5_000, 5_250, "T"));
        let boxes = s.project.resource(ResourceId(4)).unwrap();
        assert_eq!((boxes.kind, boxes.material_label.as_str(), boxes.accrue_at), (model::ResourceType::Material, "boxes", model::AccrueAt::Start));
        let before = s.project.clone();

        s.run("resource.add", &json!({"name": "Sam Reid", "before": 1})).unwrap();
        assert_eq!(s.project.resources[0].id, ResourceId(6));
        s.run("resource.set", &json!({"id": 6, "maxUnits": 37.5, "standardRate": 1250, "group": " Site "})).unwrap();
        let sam = s.project.resource(ResourceId(6)).unwrap();
        assert_eq!((sam.max_units, sam.standard_rate, sam.group.as_str()), (3_750, 1_250, "Site"));
        assert!(s.run("resource.set", &json!({"id": 6, "materialLabel": "tons"})).is_err(), "a work resource has no material label");
        s.run("resource.set", &json!({"id": 6, "type": "Material", "materialLabel": "tons"})).unwrap();
        assert!(s.run("resource.set", &json!({"id": 6, "maxUnits": 100.001})).is_err());
        assert!(s.run("resource.set", &json!({"id": 99, "group": "x"})).is_err());
        assert!(s.run("resource.rename", &json!({"id": 6, "name": "priya shah"})).unwrap_err().to_string().contains("already"));
        s.run("resource.rename", &json!({"id": 6, "name": "Sand"})).unwrap();
        s.run("resource.move", &json!({"ids": [6], "to": 5})).unwrap();
        assert_eq!(s.project.resource_row_of(ResourceId(6)), Some(5));
        s.run("resource.delete", &json!({"ids": [6, 1]})).unwrap();
        s.run("resource.add", &json!({})).unwrap();
        assert_eq!(s.project.resources.last().unwrap().id, ResourceId(7), "a deleted Unique ID is never reused");
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
        assert_eq!(commands().iter().find(|c| c.id == "resource.delete").unwrap().effect, Effect::Destructive);
        while s.can_undo() {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.project, before, "each resource command is one undo step");
    }

    #[test]
    fn working_times_and_project_options_are_commands() {
        let mut s = sample();
        let before = s.project.clone();
        let dates = s.schedule.as_ref().unwrap().finish;
        s.run("calendar.setWorkingTimes", &json!({"weekday": "Fri", "times": ["8:00-12:00"]})).unwrap();
        assert_eq!(s.project.calendar.weekday_times(4), &[model::parse_working_time("8:00-12:00").unwrap()]);
        // The scheduler counts working time: a 4-hour Friday takes the plan past its old finish.
        assert!(s.schedule.as_ref().unwrap().finish > dates);
        s.run("calendar.setWorkingTimes", &json!({"weekday": "Sat", "times": ["9:00-13:00"]})).unwrap();
        assert!(s.project.calendar.working[5]);
        s.run("calendar.setWorkingTimes", &json!({"weekday": "Sat", "times": []})).unwrap();
        assert!(!s.project.calendar.working[5]);
        for bad in
            [json!(["13:00-17:00", "8:00-12:00"]), json!(["8:00-13:00", "12:00-17:00"]), json!(["17:00-8:00"]), json!(["25:00-26:00"]), json!([480])]
        {
            let after = s.project.clone();
            assert!(s.run("calendar.setWorkingTimes", &json!({"weekday": "Mon", "times": bad})).is_err(), "{bad}");
            assert_eq!(s.project, after);
        }
        // A worked Saturday with its own hours; a holiday has none.
        s.run("calendar.addException", &json!({"date": "2026-11-07", "times": ["9:00-13:00"]})).unwrap();
        let sat = Date::from_ymd(2026, 11, 7).unwrap();
        assert_eq!(s.project.calendar.exceptions.get(&sat), Some(&true));
        assert_eq!(s.project.calendar.times_on(sat), &[model::parse_working_time("9:00-13:00").unwrap()]);
        let e = s.run("calendar.addException", &json!({"date": "2026-11-04", "working": false, "times": ["9:00-13:00"]})).unwrap_err().to_string();
        assert!(e.contains("non-working exception has no working times"), "{e}");
        assert!(s.run("calendar.addException", &json!({"date": "2026-11-04", "working": true, "times": []})).is_err());
        // Options: defaults 8/40/20, whole minutes, bounded.
        assert_eq!(s.project.options, model::Options::default());
        s.run("project.setOptions", &json!({"hoursPerDay": 7.5, "daysPerMonth": 21})).unwrap();
        assert_eq!((s.project.options.minutes_per_day, s.project.options.minutes_per_week, s.project.options.days_per_month), (450, 2400, 21));
        for bad in [json!({"hoursPerDay": 7.501}), json!({"hoursPerDay": 0}), json!({"hoursPerWeek": 200}), json!({"daysPerMonth": 1.5})] {
            assert!(s.run("project.setOptions", &bad).is_err(), "{bad}");
        }
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
        while s.can_undo() {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.project, before);
    }

    /// `tasks` in place of `task`: the Assign Resources dialog's selection, changed by one command
    /// (one undo step). Tasks that already have the resource keep their units; Remove and new
    /// units leave the tasks without it alone.
    #[test]
    fn assignment_commands_take_a_list_of_tasks_as_one_step() {
        let mut s = sample();
        let before = s.project.clone();
        s.run("assignment.add", &json!({"tasks": [2, 4, 5], "resource": 1})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(2)), "Priya Shah[50%], Tom Okafor[50%]", "already assigned: kept as it was");
        assert_eq!(s.project.resource_names(TaskId(4)), "Priya Shah");
        assert_eq!(s.project.resource_names(TaskId(5)), "Tom Okafor[50%], Priya Shah");
        s.run("assignment.setUnits", &json!({"tasks": [2, 4, 8], "resource": 1, "units": "25%"})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(2)), "Priya Shah[25%], Tom Okafor[50%]");
        assert_eq!(s.project.resource_names(TaskId(4)), "Priya Shah[25%]");
        assert_eq!(s.project.resource_names(TaskId(8)), "");
        s.run("assignment.remove", &json!({"tasks": [2, 4, 8], "resource": 1})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(2)), "Tom Okafor[50%]");
        assert_eq!(s.project.resource_names(TaskId(4)), "");
        let now = s.project.clone();
        for bad in [
            ("assignment.add", json!({"task": 4, "tasks": [4], "resource": 1})),
            ("assignment.add", json!({"tasks": [], "resource": 1})),
            ("assignment.add", json!({"tasks": [4, 99], "resource": 1})),
            ("assignment.add", json!({"tasks": [4, 2], "resource": 4, "units": "lots"})),
            ("assignment.add", json!({"tasks": [5, 5], "resource": 2})),
            ("assignment.remove", json!({"tasks": [4, 8], "resource": 1})),
            ("assignment.setUnits", json!({"tasks": [4, 8], "resource": 1, "units": "50%"})),
        ] {
            assert!(s.run(bad.0, &bad.1).is_err(), "{bad:?}");
            assert_eq!(s.project, now, "{bad:?}");
        }
        for _ in 0..3 {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.project, before, "three commands, three undo steps");
    }

    #[test]
    fn assignment_commands_assign_change_and_remove_by_unique_id() {
        let mut s = sample();
        assert_eq!(s.project.resource_names(TaskId(7)), "Removals crew[300%], Priya Shah, Travel[£150.00]");
        assert_eq!(s.project.resource_names(TaskId(5)), "Tom Okafor[50%]", "Tom's Max Units is 50%, so that is his default");
        let before = s.project.clone();
        s.run("assignment.add", &json!({"task": 4, "resource": 4, "units": "5 boxes"})).unwrap();
        s.run("assignment.add", &json!({"task": 4, "resource": 1})).unwrap();
        s.run("assignment.setUnits", &json!({"task": 4, "resource": 1, "units": "25%"})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(4)), "Packing boxes[5 boxes], Priya Shah[25%]");
        for bad in [
            json!({"task": 4, "resource": 1}),
            json!({"task": 4, "resource": 2, "units": "5 boxes"}),
            json!({"task": 4, "resource": 99}),
            json!({"task": 99, "resource": 1}),
        ] {
            assert!(s.run("assignment.add", &bad).is_err(), "{bad}");
        }
        assert!(s.run("assignment.setUnits", &json!({"task": 4, "resource": 2, "units": "50%"})).is_err(), "not assigned");
        assert!(s.run("assignment.setUnits", &json!({"task": 4, "resource": 1, "units": "lots"})).is_err());
        s.run("assignment.remove", &json!({"task": 4, "resource": 4})).unwrap();
        assert!(s.run("assignment.remove", &json!({"task": 4, "resource": 4})).is_err());
        assert_eq!(s.project.resource_names(TaskId(4)), "Priya Shah[25%]");
        // Fixed Units, the default: Priya's 80 hours of work stay, so at 25% the task takes four
        // times as long; the material takes no part.
        assert_eq!(before.task(TaskId(4)).unwrap().duration, 10 * 480);
        assert_eq!(s.project.task(TaskId(4)).unwrap().duration, 40 * 480);
        assert_eq!(s.project.task_work(TaskId(4)), 80 * 60);
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
        for _ in 0..4 {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.project, before, "each command is one undo step");
    }

    /// Project's "Show assignment units as a" option (<https://support.microsoft.com/en-us/office/change-the-default-unit-format-for-assignments-d1490024-3ce2-4552-8327-6c1cb6e7ca07>):
    /// Percentage by default, Decimal on request; a bare number reads as the option says, `%`
    /// always as a percentage. A file without it loads as Percentage and saves without it.
    #[test]
    fn assignment_units_show_as_decimals_on_request() {
        let mut s = sample();
        let plain = s.save_json().unwrap();
        assert!(!plain.contains("units_format"), "older files are unchanged");
        s.run("project.setOptions", &json!({"assignmentUnitsAs": "Decimal"})).unwrap();
        assert_eq!(s.project.options.units_format, model::UnitsFormat::Decimal);
        assert_eq!(s.project.resource_names(TaskId(7)), "Removals crew[3], Priya Shah, Travel[£150.00]");
        s.run("assignment.setUnits", &json!({"task": 7, "resource": 3, "units": "2.5"})).unwrap();
        s.run("assignment.setUnits", &json!({"task": 5, "resource": 2, "units": "25%"})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(7)), "Removals crew[2.5], Priya Shah, Travel[£150.00]");
        assert_eq!(s.project.resource_names(TaskId(5)), "Tom Okafor[0.25]");
        assert!(s.run("project.setOptions", &json!({"assignmentUnitsAs": "fraction"})).is_err());
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
        s.run("project.setOptions", &json!({"assignmentUnitsAs": "Percentage"})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(7)), "Removals crew[250%], Priya Shah, Travel[£150.00]");
    }

    /// The sample's costs to the penny, worked by hand: Priya £45.00/hr, Tom £52.50/hr, the
    /// removals crew £38.00/hr and £150.00 a use, packing boxes £2.50 each, travel £150.00.
    #[test]
    fn sample_costs_to_the_penny_and_cost_commands() {
        let mut s = sample();
        let cost = |s: &Session, id: u32| s.project.cost_by_task(s.schedule.as_ref().ok())[&TaskId(id)];
        // 16h × £45 = £720; 12h × £45 + 12h × £52.50 = £1,170; 8h × £45 + £4,800 fixed.
        assert_eq!((cost(&s, 1), cost(&s, 2), cost(&s, 3)), (72_000, 117_000, 516_000));
        // 20h × £52.50 + £1,250 fixed; 32h × £38 + 2 × £150 + 32 boxes × £2.50; 24h × £38 + 3 × £150 + 8h × £45 + £150.
        // Microsoft Project makes the same of the crew: £1,516 and £1,362.
        assert_eq!((cost(&s, 5), cost(&s, 6), cost(&s, 7)), (230_000, 159_600, 187_200));
        assert_eq!(s.project.total_cost(None), 1_281_800);
        let before = s.project.clone();
        s.run("task.setFixedCost", &json!({"id": 4, "amount": 99})).unwrap();
        assert_eq!(cost(&s, 4), 99);
        for bad in [
            json!({"id": 4, "amount": -1}),
            json!({"id": 4, "amount": model::MAX_MONEY + 1}),
            json!({"id": 99, "amount": 1}),
            json!({"id": 4, "amount": 1.5}),
        ] {
            assert!(s.run("task.setFixedCost", &bad).is_err(), "{bad}");
        }
        // Currency: a known code brings its symbol and places; amounts keep their value.
        s.run("project.setOptions", &json!({"currency": "eur"})).unwrap();
        assert_eq!(s.project.currency.format(s.project.total_cost(None)), "€12,818.99");
        assert_eq!(s.project.resource_names(TaskId(7)), "Removals crew[300%], Priya Shah, Travel[€150.00]");
        s.run("project.setOptions", &json!({"currencySymbol": "E"})).unwrap();
        assert_eq!((s.project.currency.code.as_str(), s.project.currency.symbol.as_str()), ("EUR", "E"));
        s.run("project.setOptions", &json!({"currency": "JPY"})).unwrap();
        // Rates round half to even to whole yen (£52.50 → ¥52, £2.50 → ¥2, £0.99 → ¥1), so the
        // total is recosted from them: 720 + 1,164 + 5,160 + 1 + 2,290 + 1,580 + 1,872.
        assert_eq!(s.project.currency.format(s.project.total_cost(None)), "¥12,787");
        s.run("assignment.setUnits", &json!({"task": 7, "resource": 5, "units": "¥2,000"})).unwrap();
        assert!(s.run("assignment.setUnits", &json!({"task": 7, "resource": 5, "units": "¥1.50"})).is_err());
        s.run("project.setOptions", &json!({"currency": "BHD", "currencyDigits": 3})).unwrap();
        assert_eq!(s.project.currency.format(s.project.resource(ResourceId(1)).unwrap().standard_rate), "BD45.000");
        for bad in [
            json!({"currency": "POUNDS"}),
            json!({"currencyDigits": 5}),
            json!({"currencySymbol": "1"}),
            json!({"currency": "GBP", "hoursPerDay": 0}),
        ] {
            let after = s.project.clone();
            assert!(s.run("project.setOptions", &bad).is_err(), "{bad}");
            assert_eq!(s.project, after);
        }
        let round = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(round.project, s.project);
        while s.can_undo() {
            s.run("edit.undo", &json!({})).unwrap();
        }
        assert_eq!(s.project, before, "each command is one undo step");
        // A file with a damaged currency or fixed cost is refused.
        let mut v: Value = serde_json::from_str(&round.save_json().unwrap()).unwrap();
        v["currency"]["digits"] = json!(9);
        assert!(Session::load_json(&v.to_string()).is_err());
        let mut v: Value = serde_json::from_str(&round.save_json().unwrap()).unwrap();
        v["tasks"][0]["fixed_cost"] = json!(-5);
        assert!(Session::load_json(&v.to_string()).is_err());
    }

    /// Typing an unknown name in Resource Names makes a work resource and assigns it: one command,
    /// so one undo step takes both away.
    #[test]
    fn auto_create_is_one_undo_step() {
        let mut s = sample();
        let before = s.project.clone();
        s.run("task.setResourceNames", &json!({"id": 4, "text": "Sam Reid[50%], Priya Shah"})).unwrap();
        let sam = s.project.resources.last().unwrap();
        assert_eq!((sam.name.as_str(), sam.kind, sam.max_units), ("Sam Reid", model::ResourceType::Work, model::FULL_TIME));
        assert_eq!(s.project.resource_names(TaskId(4)), "Sam Reid[50%], Priya Shah");
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, before);
        // A refused text makes nothing, not even the new resource.
        assert!(s.run("task.setResourceNames", &json!({"id": 4, "text": "Sam Reid, Priya Shah[lots]"})).is_err());
        assert_eq!(s.project, before);
    }

    #[test]
    fn deleting_or_retyping_a_resource_drops_its_assignments_and_loads_are_checked() {
        let mut s = sample();
        s.run("resource.delete", &json!({"ids": [1]})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(2)), "Tom Okafor[50%]");
        s.run("resource.set", &json!({"id": 2, "type": "Material"})).unwrap();
        assert_eq!(s.project.resource_names(TaskId(2)), "");
        s.run("task.delete", &json!({"ids": [7]})).unwrap();
        assert!(s.project.assignments.iter().all(|a| a.task != TaskId(7)));
        // A file whose assignments name a missing resource, or carry units of another type, is refused.
        let mut v: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
        assert!(v["assignments"].is_array());
        v["assignments"][0]["resource"] = json!(99);
        assert!(Session::load_json(&v.to_string()).err().unwrap().to_string().contains("missing resource 99"));
        let mut v: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
        v["assignments"][0]["units"] = json!({"cost": 5});
        assert!(Session::load_json(&v.to_string()).is_err());
        // A file without assignments (from before them) loads with none.
        let mut v: Value = serde_json::from_str(&s.save_json().unwrap()).unwrap();
        v.as_object_mut().unwrap().remove("assignments");
        assert!(Session::load_json(&v.to_string()).unwrap().project.assignments.is_empty());
    }

    /// Valid params from a schema: each property a value of its type.
    fn valid_from(schema: &Value) -> serde_json::Map<String, Value> {
        let props = schema["properties"].as_object().cloned().unwrap_or_default();
        let good = |p: &Value| match p["type"].as_str() {
            _ if p["enum"].is_array() && p["enum"][1].is_null() => p["enum"][0].clone(),
            _ if p["enum"].is_array() => p["enum"][1].clone(),
            Some("integer") | Some("number") => p["minimum"].clone(),
            Some("string") if p["format"] == "date" => json!("2026-11-02"),
            Some("array") if p["items"]["enum"].is_array() => json!([p["items"]["enum"][0].clone()]),
            Some("array") => json!([2]),
            Some("boolean") => json!(true),
            _ => json!("1"),
        };
        props.iter().map(|(k, p)| (k.clone(), good(p))).collect()
    }

    /// Params that succeed on [`hostile_base`] for each command: those built from its schema,
    /// or, where those are refused (a currency code, params that exclude each other, a change
    /// the plan can't take), ones chosen by hand, one for each way the command is used. Every
    /// command's junk is built from these, so it reaches past the first check.
    fn baselines(c: &CommandSpec) -> Vec<Value> {
        let picked = match c.id {
            "project.setOptions" => vec![
                json!({"hoursPerDay": 7.5, "hoursPerWeek": 37.5, "daysPerMonth": 20, "currency": "USD", "currencySymbol": "US$", "currencyDigits": 2,
                "defaultTaskType": "Fixed Work", "newTasksEffortDriven": true, "assignmentUnitsAs": "Decimal", "durationsIn": "Hours", "workIn": "Days", "unitLabels": {"Days": "day", "Space": true}}),
                json!({"currencySymbolPosition": "After with space", "defaultStandardRate": 1250, "defaultOvertimeRate": 1875, "defaultFixedCostAccrual": "End"}),
                json!({"moveCompletedBack": true, "moveRemainingBack": true, "moveRemainingForward": true, "moveCompletedForward": true, "splitInProgress": false}),
                json!({"calculateActualCosts": false, "spreadActualCosts": true, "spreadPercentComplete": true}),
            ],
            "project.setStart" => vec![json!({"date": "2026-11-09"})],
            "project.setFinish" => vec![json!({"date": "2026-12-18"})],
            "project.setStatusDate" => vec![json!({"date": "2026-11-09"})],
            "project.move" => vec![json!({"date": "2026-12-01"}), json!({"date": "2026-10-05", "deadlines": true})],
            "view.setColumnLook" => vec![
                json!({"column": "Task Name", "width": 300}),
                json!({"column": "cost", "align": "centre"}),
                json!({"column": "Text1", "usual": true, "width": 90}),
            ],
            "view.setResourceColumnWidth" => vec![json!({"column": "std. rate", "width": 120})],
            "view.setResourceColumns" => vec![json!({"columns": ["Text1", "cost2"]})],
            "view.setBarStyles" => vec![
                json!({"ordinary": "Green", "summary": "Grey"}),
                json!({"rowLines": true, "shadeDaysOff": false}),
                json!({"criticalText": "Red"}),
                json!({"summaryHighlight": "Amber"}),
            ],
            "project.startOver" => vec![json!({"date": "2027-01-04"})],
            "view.setGanttFormat" => vec![
                json!({"baselineShown": 3, "slippage": true, "rollUp": true}),
                json!({"critical": false, "slack": true, "barText": "Task Name"}),
                json!({"links": false}),
            ],
            "task.insertRecurring" => vec![
                json!({"name": "Site meeting", "duration": "1h", "date": "2026-11-02", "occurrences": 4, "recurrence": {"type": "weekly", "days": ["Mon"]}}),
                json!({"name": "Report", "date": "2026-11-02", "finish": "2027-02-28", "recurrence": {"type": "monthly", "nth": "last", "item": "Fri"}, "before": 2}),
            ],
            "baseline.setInterim" => vec![json!({"plan": 1}), json!({"plan": 2, "tasks": [2]})],
            "edit.replace" => vec![
                json!({"field": "Task Name", "find": "E", "with": "xy"}),
                json!({"ids": [1], "field": "task name", "find": "e", "with": "", "matchCase": true}),
            ],
            "edit.copy" => vec![json!({"ids": [2]})],
            "edit.cut" => vec![json!({"ids": [2]}), json!({"ids": [4], "table": "Cost"})],
            "edit.paste" => vec![json!({"rows": "Task Name\tDuration\nPaint\t2d"}), json!({"rows": "Dig\nPour", "before": 2})],
            "file.setPageText" => vec![json!({"headerCentre": "Draft", "footerRight": "[Page]"})],
            "file.setPage" => {
                vec![
                    json!({"paper": "A3", "landscape": false, "margin": 20}),
                    json!({"chart": false, "firstDay": "2026-11-02", "lastDay": "2026-11-30"}),
                    json!({"scale": 80, "fitPages": 2}),
                ]
            }
            "view.setFilter" => vec![
                json!({"name": "Critical", "highlight": true}),
                json!({"any": [[{"field": "Task Name", "test": "contains", "value": "move"}, {"field": "Duration", "test": "is less than", "value": "2d"}]], "summaries": false}),
            ],
            "view.saveTable" => vec![json!({"name": "Mine", "columns": ["Cost", "total slack", "Text1"]})],
            "view.deleteTable" => vec![json!({"name": "costs"})],
            "view.saveView" => vec![json!({"name": "Mine", "table": "costs"}), json!({"name": "Mine", "view": "Calendar"})],
            "view.useView" | "view.deleteView" => vec![json!({"name": "weekly"})],
            "view.setSort" => vec![json!({"by": [{"field": "Finish", "descending": true}], "keepOutline": false})],
            "view.setGroup" => vec![json!({"by": [{"field": "Resource Names"}]})],
            "project.setLeveling" => {
                vec![json!({"automatic": true, "basis": "Week by Week", "start": "2026-11-02", "split": false, "resources": [1]})]
            }
            "view.setOutline" => vec![json!({"collapse": [2]}), json!({"level": 1})],
            "view.setProjectSummary" => vec![json!({"show": true})],
            "project.update" => vec![
                json!({}),
                json!({"tasks": [2, 4]}),
                json!({"wholeOnly": true}),
                json!({"rescheduleAfter": "2026-11-05"}),
                json!({"record": true}),
            ],
            "report.create" => reports::TEMPLATES.iter().map(|t| json!({"name": format!("A {t}"), "template": t})).collect(),
            "report.copy" => vec![json!({"report": "weekly"}), json!({"report": "Weekly", "name": "Monthly"})],
            "report.set" => vec![json!({"report": "Weekly", "name": "Monthly", "theme": "Ember"})],
            "report.delete" => vec![json!({"report": "Weekly"})],
            "report.addObjects" => vec![json!({"report": "Weekly", "objects": [
                {"type": "Chart", "chart": "Line", "by": "Time", "fields": ["Work"], "period": "Weeks", "from": "2026-11-02", "to": "2026-12-01"},
                {"type": "Table", "by": "Resources", "fields": ["Resource Name", "Work"], "filter": [[{"field": "Type", "compare": "equals", "value": "Work"}]], "sort": [{"field": "Work", "descending": true}]},
                {"type": "Text", "text": "[Project]", "colour": "Theme 2"},
                {"type": "Shape", "shape": "Ellipse", "fill": "#102030", "x": 10, "y": 20, "width": 100, "height": 50},
            ]})],
            "report.addPicture" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-{}.png", std::process::id()));
                std::fs::write(&path, crate::pictures::tests::PNG).unwrap();
                let path = path.display().to_string();
                vec![
                    json!({"report": "Weekly", "path": path, "title": "Site"}),
                    json!({"report": "Weekly", "path": path, "link": true, "width": 900}),
                ]
            }
            "report.includeLinks" => vec![json!({})],
            "report.setObject" => {
                vec![json!({"report": "Weekly", "object": 1, "set": {"chart": "Pie", "title": "Share", "width": 2000, "level": null}})]
            }
            "report.arrange" => vec![json!({"report": "Weekly", "objects": [1, 2], "dx": 5, "dy": -5, "align": "Left", "order": "Backward"})],
            "report.deleteObjects" => vec![json!({"report": "Weekly", "objects": [1]})],
            "progress.record" => vec![json!({})],
            "progress.deleteRecord" => vec![json!({"date": "2026-11-06"})],
            "baseline.set" => vec![json!({"slot": 0, "tasks": [2], "saved": "2026-11-02"}), json!({"slot": 10}), json!({"slot": 3, "tasks": [3, 4]})],
            "baseline.clear" => vec![json!({"slot": 0}), json!({"slot": 0, "tasks": [2, 3]})],
            "task.setProgress" => vec![
                json!({"id": 4, "percent": 50}),
                json!({"id": 5, "actualStart": "2026-11-03", "actualFinish": "2026-11-05 12:00"}),
                json!({"id": 4, "actualDuration": "1d", "remainingDuration": 2}),
            ],
            "task.setEstimates" => vec![json!({"id": 4, "focused": "2d", "safe": 4}), json!({"id": 4, "focused": "4h"})],
            "chain.start" => vec![
                json!({}),
                json!({"sizing": "Percent of Chain", "percent": 40, "wholeDays": true, "minimum": "4h", "milestones": [8], "yellow": [10, 60], "red": [40, 95]}),
                json!({"sizing": "Monte Carlo", "runs": 100, "seed": 3, "target": 80, "focus": 60, "distribution": "Beta-PERT"}),
            ],
            "chain.simulate" => vec![json!({"runs": 100})],
            "task.setMilestone" => vec![json!({"id": 4, "value": "yes"}), json!({"id": 8, "value": "no"}), json!({"id": 4, "value": "no"})],
            "task.setPredecessors" => vec![json!({"id": 5, "text": "1FS+2d, 2SS-4h"})],
            "task.indent" => vec![json!({"ids": [5]})],
            "task.outdent" => vec![json!({"ids": [3]})],
            "task.setFixedCost" => vec![json!({"id": 1, "amount": 2500})],
            "task.setActualCost" => vec![json!({"id": 8, "amount": 2500})],
            "task.setConstraint" => vec![json!({"id": 4, "type": "ALAP"}), json!({"id": 5, "type": "SNET", "date": "2026-11-09"})],
            "calendar.setWorking" => vec![json!({"weekdays": ["Mon"], "resource": 1}), json!({"weekdays": ["Mon", "Sat"], "calendar": 2})],
            "calendar.setWorkingTimes" => vec![
                json!({"weekday": "Tue", "times": ["9:00-12:00", "13:00-16:00"]}),
                json!({"weekday": "Fri", "times": [], "resource": 2}),
                json!({"weekday": "Mon", "fromProject": true, "resource": 1}),
                json!({"weekday": "Mon", "also": ["Tue", "Wed"], "times": ["7:00-15:00"]}),
            ],
            "calendar.addException" => vec![
                json!({"date": "2026-11-07", "working": true, "times": ["9:00-13:00"]}),
                json!({"date": "2026-11-10", "resource": 2}),
                json!({"date": "2026-11-10", "finish": "2026-11-12", "more": [{"date": "2026-11-17"}, {"date": "2026-11-24", "finish": "2026-11-25"}]}),
                json!({"date": "2026-11-14", "working": true, "times": ["9:00-13:00"], "resource": 1}),
                json!({"date": "2026-12-24", "finish": "2027-01-01", "name": "Shutdown", "calendar": 2}),
                json!({"date": "2026-11-02", "occurrences": 6, "recurrence": {"type": "weekly", "every": 2, "days": ["Tue", "Fri"]}, "resource": 2}),
                json!({"date": "2026-11-02", "finish": "2028-12-31", "index": 1, "recurrence": {"type": "yearly", "month": 5, "nth": "first", "item": "Mon"}}),
            ],
            "calendar.removeException" => vec![json!({"date": "2026-11-05"}), json!({"date": "2026-11-04", "resource": 1}), json!({"index": 1})],
            "calendar.setWorkWeeks" => vec![
                json!({"weeks": [{"name": "Summer", "start": "2026-07-01", "finish": "2026-08-31", "days": {"Mon": ["7:00-13:00"], "Fri": []}}]}),
                json!({"weeks": [{"start": "2026-11-09", "finish": "2026-11-15", "days": {"Mon": []}}], "resource": 1}),
            ],
            "calendar.add" => vec![json!({"name": "Nights", "preset": "Night Shift"}), json!({"name": "Copy", "copyOf": 1})],
            "calendar.rename" => vec![json!({"calendar": 1, "name": "Office"}), json!({"calendar": 3, "name": "Vans"})],
            "calendar.delete" => vec![json!({"calendar": 3})],
            "calendar.setProject" => vec![json!({"calendar": 2})],
            "task.setActive" => vec![json!({"ids": [4, 5], "active": false})],
            "task.setMode" => vec![json!({"ids": [4], "manual": true})],
            "task.setDates" => vec![json!({"id": 6, "start": "2026-11-10"}), json!({"id": 6, "finish": "2026-11-12 12:00"})],
            "task.respectLinks" => vec![json!({"ids": [6]})],
            "task.split" => vec![json!({"id": 5, "stop": "2026-11-11", "resume": "2026-11-12 10:00"})],
            "task.removeSplits" => vec![json!({"ids": [4]})],
            "task.setNotes" => vec![json!({"id": 4, "notes": "Ring first\nAsk for Jo"})],
            "task.setHyperlink" => vec![json!({"id": 4, "address": "https://example.org", "display": "Supplier", "subAddress": "top"})],
            "project.setWbsCodes" => {
                vec![json!({"prefix": "P-", "mask": [{"type": "Uppercase Letters", "length": 2, "separator": "-"}], "unique": true})]
            }
            "task.setEarnedValue" => vec![json!({"ids": [2, 4], "physicalPercent": 40, "byPhysicalPercent": true})],
            "task.setColours" => {
                vec![
                    json!({"ids": [2, 4], "colour": "Blue"}),
                    json!({"ids": [2], "bar": "Amber"}),
                    json!({"ids": [2], "font": {"bold": true}}),
                    json!({"ids": [2], "highlight": "Red"}),
                ]
            }
            "task.moveToStatusDate" => vec![json!({"ids": [4], "part": "Incomplete"})],
            "task.setDetails" => vec![json!({"ids": [2, 4], "contact": "Cy", "hideBar": true, "fixedCostAccrual": "End"})],
            "project.setProperties" => vec![json!({"author": "Ann", "company": "Sheds Ltd"})],
            "task.setOnTimeline" => vec![json!({"ids": [2, 4], "show": true})],
            "task.insertSummary" => vec![json!({"ids": [2, 3]}), json!({"ids": [4], "name": "Phase"})],
            "task.copyFormat" => vec![json!({"from": 2, "ids": [4, 5]})],
            "task.clear" => vec![json!({"ids": [2], "what": "Notes"}), json!({"ids": [2, 4], "what": "All"})],
            "task.link" => vec![json!({"ids": [2, 4]})],
            "task.unlink" => vec![json!({"ids": [2]}), json!({"ids": [4, 5, 6, 7]})],
            "task.shift" => vec![json!({"ids": [2, 6], "days": 3}), json!({"ids": [5], "weeks": -1})],
            "task.setPercent" => vec![json!({"ids": [2, 4], "percent": 25}), json!({"ids": [4], "percent": 100})],
            "task.setWbs" => vec![json!({"id": 4, "code": "FIT-1"})],
            "task.setCalendar" => vec![json!({"id": 4, "calendar": 2}), json!({"id": 5, "calendar": 1, "ignoreResourceCalendars": true})],
            "resource.setBaseCalendar" => vec![json!({"id": 2, "calendar": 2})],
            "resource.set" => vec![
                json!({"id": 1, "type": "Work", "initials": "PS", "group": "Ops", "logon": "SITE\\priya", "maxUnits": 50, "standardRate": 5000, "overtimeRate": 7000, "costPerUse": 100, "accrueAt": "Start"}),
                json!({"id": 4, "type": "Material", "materialLabel": "crates", "standardRate": 300, "costPerUse": 0, "accrueAt": "End"}),
                json!({"id": 1, "type": "Cost"}),
                json!({"id": 1, "type": "Cost", "budget": true, "budgetAmount": "£500"}),
            ],
            "assignment.add" => vec![json!({"task": 4, "resource": 4, "units": "5 boxes"}), json!({"tasks": [4, 5], "resource": 1, "units": "50%"})],
            "project.level" => {
                vec![json!({}), json!({"order": "Priority, Standard", "start": "2026-11-02", "resources": [1]}), json!({"tasks": [3]})]
            }
            "task.setField" => vec![
                json!({"ids": [2, 5], "field": "Text1", "value": "North"}),
                json!({"ids": [2], "field": "number20", "value": -1.25}),
                json!({"ids": [2], "field": "Flag1", "value": true}),
            ],
            "resource.setField" => vec![json!({"id": 1, "field": "Cost1", "value": "12.50"})],
            "project.setFieldIndicators" => {
                vec![
                    json!({"field": "Number7", "tests": [{"test": "is greater than", "value": "3", "mark": "Flag", "colour": "Red"}], "summaryTests": [{"test": "is within", "value": "1; 3", "mark": "Tick", "colour": "Green"}]}),
                    json!({"table": "Resource", "field": "Number7", "tests": [{"test": "equals", "mark": "Circle", "colour": "Blue"}]}),
                ]
            }
            "project.setFieldFormula" => vec![
                json!({"field": "Number7", "formula": "[Duration] / [Minutes Per Day]", "onSummaries": true}),
                json!({"field": "Text9", "formula": "IIf([Critical], \"!\", \"\")"}),
                json!({"table": "Resource", "field": "Cost9", "formula": "[Standard Rate] * 2"}),
            ],
            "project.setFieldRollup" => vec![json!({"field": "Cost1", "rollup": "Sum"}), json!({"field": "Number3", "rollup": "Count All"})],
            "project.setFieldList" => vec![
                json!({"field": "Text1", "values": [{"value": "North", "description": "Yard"}, {"value": "South"}], "onlyListed": true}),
                json!({"table": "Resource", "field": "Outline Code1", "values": [{"value": "CIV"}, {"value": "1", "level": 2}], "leafOnly": true,
                    "mask": [{"type": "Uppercase Letters", "length": 3, "separator": "-"}, {"type": "Numbers"}]}),
            ],
            "project.setFieldName" => {
                vec![json!({"table": "Resource", "field": "Text1", "name": "Team"}), json!({"field": "Date2", "name": "Signed off"})]
            }
            "resource.setAvailability" => vec![
                json!({"id": 2, "periods": [{"to": "2026-11-06", "units": 50}, {"from": "2026-11-09", "units": 37.5}]}),
                json!({"id": 2, "periods": [{"units": 50}]}),
            ],
            "resource.setRates" => vec![
                json!({"id": 1, "table": "A", "rates": [{"standardRate": 4500}, {"from": "2026-11-05", "standardRate": 5000, "costPerUse": 100}]}),
            ],
            "assignment.set" => vec![
                json!({"task": 1, "resource": 1, "delay": "1d", "notes": "After the fitters", "hyperlink": {"address": "https://example.org/fit"}}),
                json!({"tasks": [2, 5], "resource": 2, "levelingDelay": "4h", "overtime": 1}),
            ],
            "assignment.setField" => vec![
                json!({"task": 1, "resource": 1, "field": "Text1", "value": "Keys held"}),
                json!({"tasks": [2, 5], "resource": 2, "field": "Number2", "value": "1.5"}),
            ],
            "project.setFieldRollDown" => vec![json!({"field": "Text1", "on": true})],
            "assignment.setContour" => {
                vec![json!({"task": 1, "resource": 1, "contour": "Back Loaded"}), json!({"tasks": [2, 5], "resource": 2, "contour": "Bell"})]
            }
            "assignment.setRateTable" => vec![json!({"task": 1, "resource": 1, "table": "B"}), json!({"tasks": [2, 5], "resource": 2, "table": "E"})],
            "assignment.setUnits" => vec![json!({"task": 1, "resource": 1, "units": "50%"}), json!({"tasks": [2, 5], "resource": 2, "units": "25%"})],
            "assignment.setWork" => vec![json!({"task": 1, "resource": 1, "work": 20}), json!({"tasks": [2, 5], "resource": 2, "work": "3d"})],
            "resource.setDayBudget" => vec![
                json!({"resource": BUDGET, "date": "2026-11-09", "amount": "£50"}),
                json!({"resource": BUDGET, "date": "2026-11-09", "amount": "£50", "baseline": 0}),
            ],
            "task.setDayActualCost" => vec![json!({"id": 8, "date": "2026-11-20", "cost": 2500})],
            "assignment.setDayActualCost" => vec![json!({"task": 8, "resource": 1, "date": "2026-11-20", "cost": 2500})],
            "assignment.setDayActualWork" => vec![json!({"task": 5, "resource": 2, "date": "2026-11-09", "work": 3})],
            "assignment.setDayWork" => vec![
                json!({"task": 5, "resource": 2, "date": "2026-11-12", "work": 0}),
                json!({"task": 5, "resource": 2, "date": "2026-11-18", "work": "90m"}),
            ],
            "assignment.move" => vec![json!({"task": 1, "resource": 1, "to": 2}), json!({"tasks": [1, 3], "resource": 1, "to": 2})],
            "assignment.remove" => vec![json!({"task": 1, "resource": 1}), json!({"tasks": [1, 2, 3], "resource": 1})],
            "task.setResourceNames" => vec![json!({"id": 4, "text": "Priya Shah[50%], Packing boxes[2 boxes/d], Travel[£20], New person"})],
            "project.takeResources" => {
                let pool = concat!(env!("CARGO_MANIFEST_DIR"), "/../interchange/tests/fixtures/garden-studio.xml");
                vec![json!({"path": pool}), json!({"path": pool, "planWins": true})]
            }
            "project.importField" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-field-{}.projectcraft", std::process::id()));
                let mut other = sample();
                other.run("project.setFieldName", &json!({"field": "Number3", "name": "Risk"})).unwrap();
                std::fs::write(&path, other.save_json().unwrap()).unwrap();
                let path = path.display().to_string();
                vec![json!({"path": path, "from": "Risk"}), json!({"path": path, "from": "Number3", "field": "Number4", "replace": true})]
            }
            "project.countPlan" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-other-{}.projectcraft", std::process::id()));
                std::fs::write(&path, sample().save_json().unwrap()).unwrap();
                vec![json!({"path": path.display().to_string()})]
            }
            "project.insertProject" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-inserted-{}.projectcraft", std::process::id()));
                std::fs::write(&path, sample().save_json().unwrap()).unwrap();
                vec![json!({"path": path.display().to_string()}), json!({"path": path.display().to_string(), "before": 1})]
            }
            "task.linkExternal" | "project.updateExternal" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-linked-{}.projectcraft", std::process::id()));
                std::fs::write(&path, sample().save_json().unwrap()).unwrap();
                let path = path.display().to_string();
                if c.id == "project.updateExternal" {
                    vec![json!({"path": path})]
                } else {
                    vec![
                        json!({"id": 5, "path": path, "predecessor": 1}),
                        json!({"id": 5, "path": path, "predecessor": 2, "type": "SS", "lag": "2d"}),
                    ]
                }
            }
            "project.showFollowers" => {
                let dir = std::env::temp_dir();
                let own = dir.join(format!("projectcraft-hostile-own-{}.projectcraft", std::process::id()));
                std::fs::write(&own, hostile_base().save_json().unwrap()).unwrap();
                let mut other = sample();
                other.run("task.linkExternal", &json!({"id": 5, "path": own.display().to_string(), "predecessor": 1})).unwrap();
                let path = dir.join(format!("projectcraft-hostile-follows-{}.projectcraft", std::process::id()));
                std::fs::write(&path, other.save_json().unwrap()).unwrap();
                vec![json!({"path": path.display().to_string(), "name": own.file_name().unwrap().to_string_lossy()})]
            }
            "project.saveInserted" => {
                let path = hostile_held_path();
                let name = path.file_name().unwrap().to_string_lossy();
                vec![json!({"name": name}), json!({"name": name, "path": path.display().to_string()})]
            }
            "project.shareResources" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-share-{}.projectcraft", std::process::id()));
                std::fs::write(&path, sample().save_json().unwrap()).unwrap();
                vec![json!({"path": path}), json!({"path": path, "planWins": true})]
            }
            "project.refreshPool" => {
                // It has one more than when it was shared.
                hostile_base();
                let mut pool = Session::open(&hostile_pool_path()).unwrap();
                if pool.run("resource.add", &json!({"name": "Crane"})).is_ok() {
                    pool.save_to(&hostile_pool_path()).unwrap();
                }
                vec![json!({"path": hostile_pool_path()})]
            }
            "project.checkPool" | "project.updatePool" => {
                vec![
                    json!({"path": hostile_pool_path(), "name": "Own.projectcraft"}),
                    json!({"path": hostile_pool_path(), "name": "Own.projectcraft", "as": "copy"}),
                ]
            }
            "project.leavePool" => vec![json!({"path": hostile_pool_path(), "name": "Own.projectcraft"})],
            "project.stopSharing" => vec![json!({})],
            "project.forgetPlan" => vec![json!({"name": "Other.projectcraft"})],
            "file.compare" => vec![json!({"path": concat!(env!("CARGO_MANIFEST_DIR"), "/../interchange/tests/fixtures/garden-studio.xml")})],
            "file.import" => {
                vec![
                    json!({"format": "mspdi", "path": concat!(env!("CARGO_MANIFEST_DIR"), "/../interchange/tests/fixtures/garden-studio.xml")}),
                    json!({"format": "csv", "path": concat!(env!("CARGO_MANIFEST_DIR"), "/../interchange/tests/fixtures/kitchen-refit.csv")}),
                ]
            }
            "spelling.addWord" => vec![json!({"word": "Storytold"})],
            "library.save" => vec![json!({"report": "Weekly"}), json!({"report": "Weekly", "clash": "Replace", "includeLinks": true})],
            "library.use" => vec![json!({"name": "monthly"}), json!({"name": "Monthly", "clash": "Keep Both"})],
            "library.rename" => vec![json!({"name": "Monthly", "newName": "Yearly"})],
            "library.delete" => vec![json!({"name": "Monthly"})],
            "report.saveFile" | "report.openFile" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-{}.{}", std::process::id(), library::REPORT_EXTENSION));
                hostile_report().save(&path).unwrap();
                let path = path.display().to_string();
                vec![if c.id == "report.openFile" { json!({"path": path}) } else { json!({"report": "Weekly", "path": path}) }]
            }
            "report.copyFrom" => {
                let path = std::env::temp_dir().join(format!("projectcraft-hostile-reports-{}.projectcraft", std::process::id()));
                let mut other = sample();
                other.run("report.create", &json!({"name": "Monthly"})).unwrap();
                std::fs::write(&path, other.save_json().unwrap()).unwrap();
                vec![json!({"path": path.display().to_string(), "report": "Monthly"})]
            }
            "file.export" | "file.exportCheck" => {
                interchange::Format::EXPORTS.iter().map(|f| json!({"format": f.code(), "path": hostile_export_path(*f).to_string_lossy()})).collect()
            }
            _ => vec![],
        };
        if picked.is_empty() { vec![Value::Object(valid_from(&(c.schema)()))] } else { picked }
    }

    /// Where the hostile tests' exports in `format` go: a file of their own in the temporary
    /// folder. Junk paths never get written, having no `.xml` or `.csv`.
    fn hostile_export_path(format: interchange::Format) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("projectcraft-hostile-export-{}.{}", std::process::id(), format.extension()))
    }

    /// The sample with what some commands need to succeed: task 3 indented under task 2 (to
    /// outdent), a project holiday on Thursday 5 November and a day's leave for Priya Shah on
    /// Wednesday 4 November (to remove), Priya working Monday mornings only (to follow the
    /// project calendar again), a levelling delay on task 4 (to clear), and a baseline in slot 0
    /// (to clear and overwrite), and a status date (to update the project through).
    /// The budget resource of [`hostile_base`].
    const BUDGET: u32 = 6;

    /// A library with the one report "Monthly".
    fn hostile_library() -> library::Library {
        let dir = std::env::temp_dir().join(format!("projectcraft-hostile-library-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = library::Library::new(dir);
        library.save(&mut hostile_report(), true, false).unwrap();
        library
    }

    fn hostile_report() -> library::ReportFile {
        let mut s = sample();
        s.run("report.create", &json!({"name": "Monthly", "template": "Table"})).unwrap();
        library::ReportFile::of(&s.project, "Monthly").unwrap()
    }

    fn hostile_base() -> Session {
        thread_local!(static BASE: OnceCell<(Project, String)> = const { OnceCell::new() });
        BASE.with(|b| {
            let (project, held) = b.get_or_init(hostile_plan);
            // As it was, whatever a command wrote there.
            std::fs::write(hostile_held_path(), held).unwrap();
            let mut s = Session::new(project.clone());
            s.found(&hostile_held_path());
            s
        })
    }

    /// The plan `id` has something to do on.
    fn ready(id: &str) -> Session {
        let mut s = hostile_base();
        if id == "spelling.addWord" {
            s.let_check_for_updates(Some(true));
            s.set_words(Some(&std::env::temp_dir().join(format!("projectcraft-hostile-words-{}.txt", std::process::id()))));
        }
        if id == "chain.stop" {
            s.run("chain.start", &json!({})).unwrap();
        }
        if id.starts_with("report.") {
            s.run("report.create", &json!({"name": "Weekly", "template": "Comparison"})).unwrap();
        }
        if id.starts_with("library.") {
            s.run("report.create", &json!({"name": "Weekly", "template": "Comparison"})).unwrap();
            s.set_library(Some(hostile_library()));
        }
        if id == "report.includeLinks" {
            let path = std::env::temp_dir().join(format!("projectcraft-hostile-link-{}.png", std::process::id()));
            std::fs::write(&path, crate::pictures::tests::PNG).unwrap();
            s.run("report.addPicture", &json!({"report": "Weekly", "path": path.display().to_string(), "link": true})).unwrap();
        }
        if id == "progress.deleteRecord" {
            s.run("progress.record", &json!({})).unwrap();
        }
        if matches!(id, "task.clear" | "task.copyFormat") {
            s.run("task.setNotes", &json!({"id": 2, "notes": "Ring first"})).unwrap();
            s.run("task.setColours", &json!({"ids": [2], "colour": "Blue"})).unwrap();
        }
        s
    }

    /// Every command on a plan whose critical chain is on: no panic, and what is left saves, opens
    /// again as it was, and can be turned off.
    #[test]
    fn commands_and_the_critical_chain_go_together() {
        for c in commands().iter().filter(|c| !c.id.starts_with("file.")) {
            for valid in baselines(c) {
                let mut s = ready("chain.stop");
                let _ = s.run(c.id, &valid);
                let again = Session::load_json(&s.save_json().unwrap()).unwrap_or_else(|e| panic!("{} {valid}: {e}", c.id));
                assert!(again.project == s.project, "{} {valid} opens changed", c.id);
                let _ = s.chain_text();
                s.run("chain.stop", &json!({})).unwrap_or_else(|e| panic!("{} {valid}: {e}", c.id));
                assert!(s.project.tasks.iter().all(|t| t.chain.buffer.is_none()), "{} {valid}", c.id);
            }
        }
    }

    /// The plan, and the text of the one inserted in it.
    fn hostile_plan() -> (Project, String) {
        let mut s = sample();
        for (id, params) in [
            ("task.indent", json!({"ids": [3]})),
            ("calendar.addException", json!({"date": "2026-11-05"})),
            ("calendar.addException", json!({"date": "2026-11-04", "resource": 1})),
            ("calendar.addException", json!({"date": "2026-12-25", "name": "Christmas"})),
            ("calendar.add", json!({"name": "All hours", "preset": "24 Hours"})),
            ("calendar.add", json!({"name": "Spare"})),
            ("calendar.setWorkingTimes", json!({"weekday": "Mon", "times": ["8:00-12:00"], "resource": 1})),
            ("task.setLevelingDelay", json!({"id": 4, "delay": "4h"})),
            ("task.setMode", json!({"ids": [6], "manual": true})),
            ("task.setDates", json!({"id": 6, "start": "2026-11-04"})),
            ("task.split", json!({"id": 4, "stop": "2026-11-12", "resume": "2026-11-13"})),
            ("baseline.set", json!({"slot": 0})),
            ("project.setStatusDate", json!({"date": "2026-11-06"})),
            ("assignment.add", json!({"task": 8, "resource": 1})),
            ("task.setProgress", json!({"id": 8, "percent": 100})),
            ("resource.add", json!({"name": "Hire budget", "type": "Cost"})),
            ("resource.set", json!({"id": BUDGET, "budget": true, "budgetAmount": "£500"})),
        ] {
            assert!(s.run(id, &params).is_ok(), "{id} {params}");
        }
        s.run("task.setWbs", &json!({"id": 2, "code": "B-2"})).unwrap();
        let day = Date::from_ymd(2026, 11, 3).unwrap();
        // A task of another plan, which has moved there since.
        let mut other = sample();
        other.run("task.setDuration", &json!({"id": 1, "duration": 9})).unwrap();
        let name = format!("projectcraft-hostile-linked-{}.projectcraft", std::process::id());
        let link = (model::LinkKind::FS, 0, model::DurationUnit::Days);
        s.project.link_external(&name, (&other.project, other.schedule.as_ref().unwrap()), TaskId(1), TaskId(8), link).unwrap();
        s.project.gantt.slack = true;
        s.project.save_view("Weekly", "Gantt Chart", "Entry").unwrap();
        s.project.gantt.slack = false;
        s.project.save_table(model::SavedTable { name: "Costs".into(), columns: vec!["Cost".into()] }).unwrap();
        // A pool that has this plan's work already.
        let pool = Session::new(Project::new("Pool", s.project.start));
        pool.save_to(&hostile_pool_path()).unwrap();
        s.run("project.shareResources", &json!({"path": hostile_pool_path()})).unwrap();
        s.run("project.updatePool", &json!({"name": "Own.projectcraft"})).unwrap();
        s.project.other_plans.push(model::OtherPlan {
            name: "Other.projectcraft".into(),
            id: None,
            kept: Default::default(),
            work: [(ResourceId(1), vec![(day, 60)])].into(),
            times: Default::default(),
        });
        // Another plan inserted last, and changed here.
        let path = hostile_held_path();
        let mut held = Session::new(Project::new("Held", s.project.start));
        for name in ["Dig", "Pour", "Cure"] {
            held.run("task.add", &json!({"name": name})).unwrap();
        }
        let held = held.save_json().unwrap();
        std::fs::write(&path, &held).unwrap();
        s.run("project.insertProject", &json!({"path": path.display().to_string()})).unwrap();
        let dig = s.project.tasks.iter().find(|t| t.name == "Dig").unwrap().id.0;
        s.run("task.rename", &json!({"id": dig, "name": "Dig out"})).unwrap();
        (s.project, held)
    }

    fn hostile_pool_path() -> std::path::PathBuf {
        hostile_held_path().with_extension("pool.projectcraft")
    }

    /// A file of its own for each test running at once.
    fn hostile_held_path() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("projectcraft-hostile-held-{}-{:?}.projectcraft", std::process::id(), std::thread::current().id()))
    }

    /// Junk built from valid params and the schema: each property wrong-typed, out of range or
    /// huge, each one given missing, an unknown one added, and non-object params.
    fn junk_from(schema: &Value, valid: &Value) -> Vec<Value> {
        let props = schema["properties"].as_object().cloned().unwrap_or_default();
        let valid = valid.as_object().cloned().unwrap_or_default();
        let mut out = vec![json!(null), json!([]), json!("x"), json!(7), Value::Object(valid.clone())];
        let wrong = [
            json!(null),
            json!("x"),
            json!(1.5),
            json!(true),
            json!([1]),
            json!({}),
            json!(-1),
            json!(i64::MIN),
            json!(i64::MAX),
            json!(u64::MAX),
            json!(1e308),
            json!("0000-00-00"),
            json!("1,,x"),
            json!("9999SS+999999"),
            json!([0, -1, 1.5, "1", null]),
            json!([u32::MAX, 1, 1, 2]),
            Value::Array(vec![json!("Mon"); 10_000]),
            json!([[], {}, null]),
            json!("9999-12-31"),
            json!("0001-01-01"),
        ];
        for (k, p) in &props {
            let mut edge = wrong.to_vec();
            for b in ["minimum", "maximum"] {
                if let Some(n) = p[b].as_i64() {
                    edge.extend([json!(n.saturating_sub(1)), json!(n), json!(n.saturating_add(1))]);
                }
            }
            for w in edge {
                let mut m = valid.clone();
                m.insert(k.clone(), w);
                out.push(Value::Object(m));
            }
            if valid.contains_key(k) {
                let mut m = valid.clone();
                m.remove(k);
                out.push(Value::Object(m));
            }
        }
        let mut m = valid;
        m.insert("durration".into(), json!(3));
        out.push(Value::Object(m));
        out
    }

    #[test]
    fn hostile_params_never_panic() {
        for c in commands() {
            for j in baselines(c).iter().flat_map(|valid| junk_from(&(c.schema)(), valid)) {
                let mut s = ready(c.id);
                let before = s.project.clone();
                if s.run(c.id, &j).is_err() {
                    assert_eq!(s.project, before, "{} changed the project on error with {j}", c.id);
                }
                // Whatever the command left, the usage is worked out or refused, never a panic.
                let _ = s.usage();
                let _ = s.day_amounts();
                let _ = s.rows();
            }
        }
        assert!(Session::load_json("{").is_err());
    }

    /// The audit behind `hostile_params_never_panic`: every command in the registry, a new one
    /// included, has params that succeed (and change the project, or for undo and redo, run),
    /// so the junk built from them reaches past the first check. A new command whose
    /// schema-built params are refused needs its own in `baselines`.
    #[test]
    fn every_command_has_params_that_succeed_for_the_hostile_test() {
        let mut ids: Vec<&str> = Vec::new();
        let mut shallow = Vec::new();
        for c in commands() {
            for valid in baselines(c) {
                let mut s = ready(c.id);
                let mut before = s.project.clone();
                match s.run(c.id, &valid) {
                    Err(e) => shallow.push(format!("{} {valid}: {e}", c.id)),
                    // An export changes no project: it writes its file instead.
                    Ok(()) if c.id == "file.export" => {
                        let format = valid["format"].as_str().and_then(interchange::Format::from_code).unwrap_or(interchange::Format::Mspdi);
                        let written = std::fs::read(hostile_export_path(format)).unwrap_or_default();
                        if s.project != before || written != s.exported(format, None).unwrap().bytes {
                            shallow.push(format!("{} {valid} didn't write the export, or changed the project", c.id));
                        }
                    }
                    // These change the library, or a report's file.
                    Ok(()) if c.id.starts_with("library.") && c.effect == Effect::File => {
                        let there: Vec<String> = s.library().unwrap().list().reports.into_iter().map(|(n, _)| n).collect();
                        if s.project != before || there == ["Monthly"] {
                            shallow.push(format!("{} {valid} left the library as it was, or changed the project", c.id));
                        }
                    }
                    Ok(()) if matches!(c.id, "project.checkSpelling" | "spelling.addWord" | "app.checkForUpdates") => {
                        if s.project != before {
                            shallow.push(format!("{} {valid} changed the project", c.id));
                        }
                    }
                    Ok(()) if c.id == "report.saveFile" => {
                        let saved = library::ReportFile::open(std::path::Path::new(valid["path"].as_str().unwrap())).unwrap();
                        if s.project != before || saved.report.name != "Weekly" {
                            shallow.push(format!("{} {valid} didn't write the report, or changed the project", c.id));
                        }
                    }
                    // Nor does a comparison: it leaves what it found.
                    Ok(()) if c.id == "file.compare" => {
                        if s.project != before || s.comparison().is_none_or(<[_]>::is_empty) {
                            shallow.push(format!("{} {valid} found nothing, or changed the project", c.id));
                        }
                    }
                    Ok(()) if c.id == "chain.simulate" => {
                        if s.project != before || s.simulated().is_none() {
                            shallow.push(format!("{} {valid} found nothing, or changed the project", c.id));
                        }
                    }
                    // The check changes nothing either: it leaves its report.
                    Ok(()) if c.id == "file.exportCheck" => {
                        if s.project != before || s.export_report().is_none() {
                            shallow.push(format!("{} {valid} left no report, or changed the project", c.id));
                        }
                    }
                    // The pool is another file: only a copy's ID changes here.
                    Ok(()) if matches!(c.id, "project.checkPool" | "project.updatePool" | "project.leavePool") => {
                        before.plan_id = s.project.plan_id;
                        if s.project != before || (s.pool_change().is_none() && c.id != "project.leavePool") {
                            shallow.push(format!("{} {valid} left no report, or changed the project", c.id));
                        }
                    }
                    Ok(()) if s.project == before && !c.id.starts_with("edit.") => shallow.push(format!("{} {valid} changed nothing", c.id)),
                    Ok(()) => {}
                }
            }
            ids.push(c.id);
        }
        assert!(shallow.is_empty(), "{}", shallow.join("\n"));
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), ids.len(), "a command id is registered twice");
    }
}
