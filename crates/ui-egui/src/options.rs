//! The Project Options dialog (Project › Options…): the calendar options as a list of rows, each
//! typed as text, the schedule options new tasks start with (the default task type, and whether
//! new tasks are effort-driven), and whether assignment units show as a percentage or a decimal.
//! Apply checks every row, then sends the changed options as
//! one `project.setOptions` command, so it is one undo step; a value that doesn't parse or is out
//! of range says why and changes nothing. A new typed option is a new row in [`ROWS`].

use egui::RichText;
use projectcraft_engine::WEEKDAYS;
use projectcraft_engine::model::{
    AccrueAt, DurationUnit, Periods, PlanSpelling, Project, StatusMoves, SymbolPosition, TaskType, UnitLabels, UnitsFormat,
};
use serde_json::{Map, Value, json};

use crate::App;
use crate::theme::Tokens;

/// One option the dialog shows: its label, the unit after the field, the `project.setOptions`
/// parameter it sets, its current value as text, and the typed text as a parameter value (or why
/// it can't be one).
pub(crate) struct OptionRow {
    pub label: &'static str,
    pub unit: &'static str,
    pub param: &'static str,
    pub read: fn(&Project) -> String,
    pub parse: fn(&str) -> Result<Value, &'static str>,
}

/// The rows, top to bottom.
pub(crate) const ROWS: [OptionRow; 7] = [
    OptionRow {
        label: "Hours per day",
        unit: "hours",
        param: "hoursPerDay",
        read: |p| hours_text(p.options.minutes_per_day),
        parse: |s| hours(s, 24).ok_or(tl!("Hours per day must be 1 to 24, in whole minutes (such as 7.5).")),
    },
    OptionRow {
        label: "Hours per week",
        unit: "hours",
        param: "hoursPerWeek",
        read: |p| hours_text(p.options.minutes_per_week),
        parse: |s| hours(s, 168).ok_or(tl!("Hours per week must be 1 to 168, in whole minutes (such as 37.5).")),
    },
    OptionRow {
        label: "Days per month",
        unit: "days",
        param: "daysPerMonth",
        read: |p| p.options.days_per_month.to_string(),
        parse: |s| match s.trim().parse::<u32>() {
            Ok(d) if (1..=31).contains(&d) => Ok(json!(d)),
            _ => Err(tl!("Days per month must be a whole number from 1 to 31.")),
        },
    },
    // One currency per project; a new code brings its own symbol and decimal places unless those
    // rows are changed too. Amounts keep their value: there are no exchange rates.
    OptionRow {
        label: "Currency",
        unit: "ISO code",
        param: "currency",
        read: |p| p.currency.code.clone(),
        parse: |s| {
            let code = s.trim().to_ascii_uppercase();
            if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
                Ok(json!(code))
            } else {
                Err(tl!("Currency must be a three-letter ISO code, such as GBP, EUR or USD."))
            }
        },
    },
    OptionRow { label: "Currency symbol", unit: "", param: "currencySymbol", read: |p| p.currency.symbol.clone(), parse: |s| Ok(json!(s.trim())) },
    OptionRow {
        label: "Decimal places",
        unit: "in amounts",
        param: "currencyDigits",
        read: |p| p.currency.digits.to_string(),
        parse: |s| match s.trim().parse::<u32>() {
            Ok(d) if d <= projectcraft_engine::model::MAX_CURRENCY_DIGITS => Ok(json!(d)),
            _ => Err(tl!("Decimal places must be a whole number from 0 to 4.")),
        },
    },
    OptionRow {
        label: "Critical if slack is at most",
        unit: "days",
        param: "criticalSlack",
        read: |p| p.options.critical_slack.to_string(),
        parse: |s| match s.trim().parse::<u32>() {
            Ok(d) if d <= projectcraft_engine::model::MAX_CRITICAL_SLACK => Ok(json!(d)),
            _ => Err(tl!("The critical slack limit must be a whole number of days from 0 to 9999.")),
        },
    },
];

/// Minutes as hours for the dialog: `8`, `7.5`, `7.25`; minutes that aren't a neat decimal show
/// to two places.
fn hours_text(minutes: u32) -> String {
    let text = format!("{:.2}", f64::from(minutes) / 60.0);
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Typed hours from 1 to `max` that are whole minutes, as the command's number.
fn hours(s: &str, max: u32) -> Option<Value> {
    let h = s.trim().parse::<f64>().ok().filter(|h| h.is_finite())?;
    let m = h * 60.0;
    let whole = (m - m.round()).abs() < 1e-6;
    (whole && (60.0..=f64::from(max) * 60.0).contains(&m)).then(|| json!(h))
}

/// The dialog's own state: each row's text as typed, and the schedule options as picked, read
/// from the project when it opens.
pub(crate) struct OptionsForm {
    texts: Vec<String>,
    task_type: TaskType,
    effort_driven: bool,
    manual: bool,
    estimated: bool,
    units_format: UnitsFormat,
    duration_unit: DurationUnit,
    work_unit: DurationUnit,
    labels: UnitLabels,
    earned_baseline: u8,
    earned_physical: bool,
    multiple_critical: bool,
    soft_constraints: bool,
    autolink: bool,
    new_on_today: bool,
    spelling: PlanSpelling,
    periods: Periods,
    position: SymbolPosition,
    /// New people's standard and overtime rates, as typed.
    rates: [String; 2],
    fixed_cost_accrual: AccrueAt,
    status_moves: StatusMoves,
    whole_in_progress: bool,
    actual_costs: projectcraft_engine::model::ActualCosts,
}

/// The default rates: their labels and `project.setOptions` parameters.
const RATES: [(&str, &str); 2] = [("Default standard rate", "defaultStandardRate"), ("Default overtime rate", "defaultOvertimeRate")];

const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

impl OptionsForm {
    fn read(project: &Project) -> Self {
        OptionsForm {
            texts: ROWS.iter().map(|r| (r.read)(project)).collect(),
            task_type: project.options.task_type,
            effort_driven: project.options.effort_driven,
            manual: project.options.manual,
            estimated: project.options.estimated,
            units_format: project.options.units_format,
            duration_unit: project.options.duration_unit,
            work_unit: project.options.work_unit,
            labels: project.options.labels,
            earned_baseline: project.options.earned_baseline,
            earned_physical: project.options.earned_physical,
            multiple_critical: project.options.multiple_critical,
            soft_constraints: project.options.soft_constraints,
            autolink: project.options.autolink,
            new_on_today: project.options.new_on_today,
            spelling: project.options.spelling,
            periods: project.options.periods,
            position: project.currency.position,
            rates: Self::rates(project),
            fixed_cost_accrual: project.options.fixed_cost_accrual,
            status_moves: project.options.status_moves,
            whole_in_progress: project.options.whole_in_progress,
            actual_costs: project.options.actual_costs,
        }
    }

    fn rates(p: &Project) -> [String; 2] {
        [p.options.standard_rate, p.options.overtime_rate].map(|n| p.currency.format(n))
    }

    /// The changed rows as `project.setOptions` parameters; empty when nothing changed. Every row
    /// is checked first, so one bad value sends nothing.
    fn params(&self, project: &Project) -> Result<Map<String, Value>, &'static str> {
        let mut params = Map::new();
        for (row, text) in ROWS.iter().zip(&self.texts) {
            if text.trim() == (row.read)(project) {
                continue;
            }
            params.insert(row.param.to_owned(), (row.parse)(text)?);
        }
        if self.task_type != project.options.task_type {
            params.insert("defaultTaskType".to_owned(), json!(self.task_type.name()));
        }
        if self.manual != project.options.manual {
            params.insert("newTasksManual".to_owned(), json!(self.manual));
        }
        if self.estimated != project.options.estimated {
            params.insert("newTasksEstimated".to_owned(), json!(self.estimated));
        }
        if self.effort_driven != project.options.effort_driven {
            params.insert("newTasksEffortDriven".to_owned(), json!(self.effort_driven));
        }
        if self.units_format != project.options.units_format {
            params.insert("assignmentUnitsAs".to_owned(), json!(self.units_format.name()));
        }
        for (key, unit, had) in
            [("durationsIn", self.duration_unit, project.options.duration_unit), ("workIn", self.work_unit, project.options.work_unit)]
        {
            if unit != had {
                params.insert(key.to_owned(), json!(unit.entry_name()));
            }
        }
        if self.labels != project.options.labels {
            let mut now = self.labels;
            let word =
                |(i, (unit, words)): (&mut u8, (DurationUnit, [&str; 3]))| Some((unit.entry_name().to_owned(), json!(words.get(usize::from(*i))?)));
            let mut labels: Map<String, Value> = now.each().into_iter().zip(UnitLabels::WORDS).filter_map(word).collect();
            labels.insert("Space".to_owned(), json!(self.labels.space));
            params.insert("unitLabels".to_owned(), Value::Object(labels));
        }
        if self.spelling != project.options.spelling {
            params.insert("spelling".to_owned(), json!(self.spelling.name()));
        }
        if self.earned_baseline != project.options.earned_baseline {
            params.insert("earnedValueBaseline".to_owned(), json!(self.earned_baseline));
        }
        if self.earned_physical != project.options.earned_physical {
            params.insert("newTasksPhysicalPercent".to_owned(), json!(self.earned_physical));
        }
        if self.multiple_critical != project.options.multiple_critical {
            params.insert("multipleCriticalPaths".to_owned(), json!(self.multiple_critical));
        }
        let o = &project.options;
        for (key, on, was) in [
            ("honourConstraints", !self.soft_constraints, !o.soft_constraints),
            ("autolink", self.autolink, o.autolink),
            ("moveCompletedBack", self.status_moves.completed_back, o.status_moves.completed_back),
            ("moveRemainingBack", self.status_moves.remaining_back, o.status_moves.remaining_back),
            ("moveRemainingForward", self.status_moves.remaining_forward, o.status_moves.remaining_forward),
            ("moveCompletedForward", self.status_moves.completed_forward, o.status_moves.completed_forward),
            ("calculateActualCosts", !self.actual_costs.by_hand, !o.actual_costs.by_hand),
            ("spreadActualCosts", self.actual_costs.spread_cost, o.actual_costs.spread_cost),
            ("spreadPercentComplete", self.actual_costs.spread_percent, o.actual_costs.spread_percent),
            ("splitInProgress", !self.whole_in_progress, !o.whole_in_progress),
            ("newTasksStartToday", self.new_on_today, o.new_on_today),
        ] {
            if on != was {
                params.insert(key.to_owned(), json!(on));
            }
        }
        for (((_, param), text), had) in RATES.iter().zip(&self.rates).zip(Self::rates(project)) {
            if *text != had {
                let minor = project.currency.parse(text).map_err(|_| tl!("A default rate must be an amount an hour, such as 12.50."))?;
                params.insert((*param).to_owned(), json!(minor));
            }
        }
        if self.fixed_cost_accrual != o.fixed_cost_accrual {
            params.insert("defaultFixedCostAccrual".to_owned(), json!(self.fixed_cost_accrual.name()));
        }
        if self.position != project.currency.position {
            params.insert("currencySymbolPosition".to_owned(), json!(self.position.name()));
        }
        let had = project.options.periods;
        if self.periods.week_start != had.week_start {
            params.insert("weekStartsOn".to_owned(), json!(WEEKDAYS.get(usize::from(self.periods.week_start))));
        }
        if self.periods.fiscal_month != had.fiscal_month {
            params.insert("fiscalYearStarts".to_owned(), json!(self.periods.fiscal_month));
        }
        if self.periods.fiscal_by_start != had.fiscal_by_start {
            params.insert("fiscalYearByStart".to_owned(), json!(self.periods.fiscal_by_start));
        }
        Ok(params)
    }
}

impl App {
    /// Opens the Project Options dialog showing the project's options.
    pub fn open_project_options(&mut self) {
        self.options = Some(OptionsForm::read(&self.session.project));
        self.status.clear();
    }

    /// Project Options: Apply sends the changed options as one command and closes; a refused
    /// value leaves the dialog open with the reason. Cancel or Escape closes and changes nothing.
    pub(crate) fn project_options(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.options.take() else { return };
        let error = self.status.clone();
        let t = Tokens::get(ctx);
        let (mut apply, mut cancel) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("project_options")).show(ctx, |ui| {
            ui.set_width(720.0);
            ui.heading(tl!("Project Options"));
            ui.label(
                RichText::new(tl!("Converting durations between hours, days, weeks and months; the currency of every amount; how units show"))
                    .color(t.text_dim),
            );
            ui.add_space(10.0);
            // The buttons and any error stay in a short window; the rest scrolls.
            let room = (ctx.content_rect().height() - 170.0).max(120.0);
            ui.spacing_mut().scroll = egui::style::ScrollStyle { foreground_color: true, ..egui::style::ScrollStyle::solid() };
            egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
                ui.columns(2, |sides| {
                    let [left, right] = sides else { return };
                    let ui = left;
                    egui::Grid::new("project_options_rows").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                        for (row, text) in ROWS.iter().zip(form.texts.iter_mut()) {
                            let label = ui.label(tl!(row.label));
                            ui.add(egui::TextEdit::singleline(text).desired_width(72.0)).labelled_by(label.id);
                            ui.label(RichText::new(tl!(row.unit)).color(t.text_dim));
                            ui.end_row();
                        }
                        let label = ui.label(tl!("Symbol goes"));
                        egui::ComboBox::from_id_salt("symbol_position")
                            .selected_text(tl!(form.position.name()))
                            .show_ui(ui, |ui| {
                                for x in SymbolPosition::ALL {
                                    ui.selectable_value(&mut form.position, x, tl!(x.name()));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        ui.label(RichText::new(form.position.place(&self.session.project.currency.symbol, "5")).color(t.text_dim));
                        ui.end_row();
                    });
                    ui.checkbox(&mut form.multiple_critical, tl!("A critical path for each chain of tasks"));
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("New tasks")).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("project_options_schedule").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        let label = ui.label(tl!("Default task type"));
                        egui::ComboBox::from_id_salt("default_task_type")
                            .selected_text(tl!(form.task_type.name()))
                            .show_ui(ui, |ui| {
                                for ty in TaskType::ALL {
                                    ui.selectable_value(&mut form.task_type, ty, tl!(ty.name()));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        ui.end_row();
                    });
                    // A Fixed Work task is always effort-driven.
                    let fixed_work = form.task_type == TaskType::FixedWork;
                    let mut on = form.effort_driven || fixed_work;
                    ui.add_enabled(!fixed_work, egui::Checkbox::new(&mut on, tl!("New tasks are effort driven")))
                        .on_disabled_hover_text(tl!("Fixed Work tasks are always effort driven"));
                    if !fixed_work {
                        form.effort_driven = on;
                    }
                    ui.checkbox(&mut form.manual, tl!("New tasks are manually scheduled"));
                    ui.checkbox(&mut form.estimated, tl!("New tasks have estimated durations"));
                    ui.checkbox(&mut form.new_on_today, tl!("New tasks start today, not at the project's start"));
                    ui.checkbox(&mut form.autolink, tl!("Link tasks inserted or moved into a chain"))
                        .on_hover_text(tl!("Between two tasks linked Finish-to-Start; one moved or deleted leaves the chain joined up"));
                    let mut honour = !form.soft_constraints;
                    let why = tl!("Off: links win, and a constraint date missed shows as negative slack");
                    if ui.checkbox(&mut honour, tl!("Tasks always honour their constraint dates")).on_hover_text(why).changed() {
                        form.soft_constraints = !honour;
                    }
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("Actual costs")).strong());
                    ui.add_space(4.0);
                    let costs = &mut form.actual_costs;
                    let mut worked_out = !costs.by_hand;
                    let hint = tl!("From the work done. Turned off, you type them; turned on again, those typed are cleared");
                    if ui.checkbox(&mut worked_out, tl!("Actual costs are always calculated")).on_hover_text(hint).changed() {
                        costs.by_hand = !worked_out;
                    }
                    let hint = tl!("In the usage views: up to then, not just over the days work is done");
                    ui.checkbox(&mut costs.spread_cost, tl!("Spread typed actual costs to the status date")).on_hover_text(hint);
                    ui.checkbox(&mut costs.spread_percent, tl!("Spread % complete to the status date")).on_hover_text(hint);
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("Earned value")).strong());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let label = ui.label(tl!("Measured against"));
                        let name = |slot: u8| if slot == 0 { tl!("Baseline").to_owned() } else { format!("{} {slot}", tl!("Baseline")) };
                        egui::ComboBox::from_id_salt("earned_baseline")
                            .height(300.0)
                            .selected_text(name(form.earned_baseline))
                            .show_ui(ui, |ui| {
                                for slot in 0..projectcraft_engine::model::BASELINE_SLOTS {
                                    ui.selectable_value(&mut form.earned_baseline, slot, name(slot));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                    });
                    ui.checkbox(&mut form.earned_physical, tl!("New tasks use physical % complete"));
                    let ui = right;
                    ui.horizontal(|ui| {
                        let label = ui.label(tl!("Spelling"));
                        egui::ComboBox::from_id_salt("spelling")
                            .selected_text(tl!(form.spelling.name()))
                            .show_ui(ui, |ui| {
                                for s in PlanSpelling::ALL {
                                    ui.selectable_value(&mut form.spelling, s, tl!(s.name()));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                    });
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("Units")).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("project_options_units").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        let label = ui.label(tl!("Show assignment units as a"));
                        egui::ComboBox::from_id_salt("units_format")
                            .selected_text(tl!(form.units_format.name()))
                            .show_ui(ui, |ui| {
                                for f in UnitsFormat::ALL {
                                    ui.selectable_value(&mut form.units_format, f, tl!(f.name()));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        ui.end_row();
                    });
                    let example = match form.units_format {
                        UnitsFormat::Percentage => tl!("Half time shows as 50%, full time as 100%."),
                        UnitsFormat::Decimal => tl!("Half time shows as 0.5, full time as 1. Typing 50% still works."),
                    };
                    ui.label(RichText::new(example).color(t.text_dim));
                    egui::Grid::new("project_options_entry").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        for (label, unit) in
                            [("Durations are typed in", &mut form.duration_unit), ("Work is typed and shown in", &mut form.work_unit)]
                        {
                            let l = ui.label(tl!(label));
                            egui::ComboBox::from_id_salt(label)
                                .selected_text(tl!(unit.entry_name()))
                                .show_ui(ui, |ui| {
                                    for (u, name) in DurationUnit::ENTRY {
                                        ui.selectable_value(unit, u, tl!(name));
                                    }
                                })
                                .response
                                .labelled_by(l.id);
                            ui.end_row();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(tl!("Labels"));
                        for (i, ((unit, words), at)) in UnitLabels::WORDS.into_iter().zip(form.labels.each()).enumerate() {
                            let r = egui::ComboBox::from_id_salt(("unit_label", i))
                                .width(if i == 0 { 62.0 } else { 54.0 })
                                .selected_text(tl!(words.get(usize::from(*at)).copied().unwrap_or("")))
                                .show_ui(ui, |ui| {
                                    for (n, word) in (0u8..).zip(words) {
                                        ui.selectable_value(at, n, tl!(word));
                                    }
                                });
                            let name = crate::i18n::fmt(tl!("Label for {unit}"), &[("unit", tl!(unit.entry_name()))]);
                            r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
                            r.response.on_hover_text(name);
                        }
                    });
                    ui.checkbox(&mut form.labels.space, tl!("Add a space before the label")).on_hover_text(tl!("40 hrs, not 40hrs"));
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("New resources and costs")).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("project_options_rates").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                        for ((label, _), text) in RATES.iter().zip(&mut form.rates) {
                            let label = ui.label(tl!(*label));
                            ui.add(egui::TextEdit::singleline(text).desired_width(72.0)).labelled_by(label.id);
                            ui.label(RichText::new(tl!("an hour")).color(t.text_dim));
                            ui.end_row();
                        }
                        let label = ui.label(tl!("Fixed costs accrue"));
                        egui::ComboBox::from_id_salt("default_accrual")
                            .selected_text(tl!(form.fixed_cost_accrual.name()))
                            .show_ui(ui, |ui| {
                                for a in AccrueAt::ALL {
                                    ui.selectable_value(&mut form.fixed_cost_accrual, a, tl!(a.name()));
                                }
                            })
                            .response
                            .labelled_by(label.id);
                        ui.end_row();
                    });
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("Weeks and years")).strong());
                    ui.add_space(4.0);
                    egui::Grid::new("project_options_periods").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        let l = ui.label(tl!("Week starts on"));
                        let day = |d: u8| tl!(DAYS.get(usize::from(d)).copied().unwrap_or(""));
                        egui::ComboBox::from_id_salt("week_start")
                            .height(300.0)
                            .selected_text(day(form.periods.week_start))
                            .show_ui(ui, |ui| {
                                for d in 0..7 {
                                    ui.selectable_value(&mut form.periods.week_start, d, day(d));
                                }
                            })
                            .response
                            .labelled_by(l.id);
                        ui.end_row();
                        let l = ui.label(tl!("Fiscal year starts in"));
                        let month = |m: u8| crate::working_time::month_name(u32::from(m));
                        egui::ComboBox::from_id_salt("fiscal_month")
                            .height(300.0)
                            .selected_text(month(form.periods.fiscal_month))
                            .show_ui(ui, |ui| {
                                for m in 1..=12 {
                                    ui.selectable_value(&mut form.periods.fiscal_month, m, month(m));
                                }
                            })
                            .response
                            .labelled_by(l.id);
                        ui.end_row();
                    });
                    ui.add_enabled(
                        form.periods.fiscal_month != 1,
                        egui::Checkbox::new(&mut form.periods.fiscal_by_start, tl!("Name a fiscal year after the year it starts in")),
                    );
                    ui.add_space(10.0);
                    ui.label(RichText::new(tl!("Entering progress")).strong());
                    ui.add_space(4.0);
                    let m = &mut form.status_moves;
                    ui.checkbox(&mut m.completed_back, tl!("Move completed work back to the status date"))
                        .on_hover_text(tl!("Where it was planned for after it"));
                    ui.add_enabled(m.completed_back, egui::Checkbox::new(&mut m.remaining_back, tl!("And the rest of the task with it")));
                    ui.checkbox(&mut m.remaining_forward, tl!("Move remaining work forward to the status date"))
                        .on_hover_text(tl!("Where it was planned for before it"));
                    ui.add_enabled(m.remaining_forward, egui::Checkbox::new(&mut m.completed_forward, tl!("And the completed part with it")));
                    let mut split = !form.whole_in_progress;
                    if ui.checkbox(&mut split, tl!("Split tasks in progress")).on_hover_text(tl!("To move the rest of one")).changed() {
                        form.whole_in_progress = !split;
                    }
                })
            });
            if !error.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(error.as_str()).color(t.warning));
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cancel = ui.button(tl!("Cancel")).clicked();
                apply = ui.button(tl!("Apply")).clicked();
            });
        });
        let mut close = cancel || modal.should_close();
        if apply {
            match form.params(&self.session.project) {
                Err(why) => self.status = why.to_owned(),
                Ok(params) if params.is_empty() => close = true,
                Ok(params) => close = self.run("project.setOptions", Value::Object(params)),
            }
        }
        if close {
            self.status.clear();
        } else {
            self.options = Some(form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_show_and_parse_as_whole_minutes() {
        assert_eq!(hours_text(480), "8");
        assert_eq!(hours_text(450), "7.5");
        assert_eq!(hours_text(435), "7.25");
        assert_eq!(hours_text(470), "7.83");
        assert_eq!(hours(" 7.5 ", 24), Some(json!(7.5)));
        for bad in ["", "x", "0", "0.5", "24.5", "7.333", "NaN", "inf", "-8", "1e400"] {
            assert_eq!(hours(bad, 24), None, "{bad}");
        }
    }

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn opened() -> Harness<'static, App> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 720.0))
            .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.run_steps(3);
        h.get_by_label("Project").click();
        h.run_steps(3);
        h.get_by_label("Options…").click();
        // The window takes its size, then its place.
        h.run_steps(8);
        h
    }

    fn retype(h: &mut Harness<'static, App>, label: &str, text: &str) {
        if let Some(form) = h.state_mut().options.as_mut() {
            let i = ROWS.iter().position(|r| r.label == label).unwrap();
            form.texts[i].clear();
        }
        h.run_steps(1);
        h.get_by_label(label).focus();
        h.run_steps(1);
        h.get_by_label(label).type_text(text);
        h.run_steps(2);
    }

    fn texts(h: &Harness<'static, App>) -> Option<Vec<String>> {
        h.state().options.as_ref().map(|f| f.texts.clone())
    }

    /// Project › Options… shows the project's options; Apply sends the changed ones as one
    /// command, one undo step, and closes. Cancel changes nothing.
    #[test]
    fn apply_sets_the_options_in_one_undo_step() {
        let mut h = opened();
        assert_eq!(texts(&h), Some(["8", "40", "20", "GBP", "£", "2", "0"].map(String::from).to_vec()));
        retype(&mut h, "Hours per day", "7.5");
        retype(&mut h, "Days per month", "21");
        h.get_by_label("Apply").click();
        h.run_steps(3);
        let o = h.state().session.project.options;
        assert_eq!((o.minutes_per_day, o.minutes_per_week, o.days_per_month), (450, 2400, 21));
        assert_eq!((o.task_type, o.effort_driven), (TaskType::FixedUnits, false), "untouched");
        assert!(h.state().options.is_none());
        h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        assert_eq!(h.state().session.project.options, projectcraft_engine::model::Options::default());

        let mut h = opened();
        retype(&mut h, "Hours per week", "37.5");
        h.get_by_label("Cancel").click();
        h.run_steps(3);
        assert!(h.state().options.is_none());
        assert!(!h.state().session.can_undo());
    }

    /// A new currency code brings its symbol and places; amounts keep their value; one undo step.
    #[test]
    fn apply_changes_the_currency() {
        let mut h = opened();
        let total = h.state().session.project.total_cost(None);
        retype(&mut h, "Currency", "eur");
        h.get_by_label("Apply").click();
        h.run_steps(3);
        let p = &h.state().session.project;
        assert_eq!((p.currency.code.as_str(), p.currency.symbol.as_str(), p.currency.digits), ("EUR", "€", 2));
        assert_eq!(p.total_cost(None), total);
        let mut h = opened();
        retype(&mut h, "Decimal places", "5");
        h.get_by_label("Apply").click();
        h.run_steps(3);
        assert!(h.state().status.starts_with("Decimal places"), "{}", h.state().status);
        retype(&mut h, "Decimal places", "2");
        retype(&mut h, "Currency symbol", "1x");
        h.get_by_label("Apply").click();
        h.run_steps(3);
        assert!(h.state().status.contains("currency symbol"), "{}", h.state().status);
        assert!(!h.state().session.can_undo());
    }

    /// Default rates are typed as amounts; a bad one says why and sends nothing.
    #[test]
    fn default_rates_are_options() {
        let mut h = opened();
        h.state_mut().options.as_mut().unwrap().rates = ["12.50".into(), "x".into()];
        h.get_by_label("Apply").click();
        h.run_steps(3);
        assert!(h.state().status.starts_with("A default rate"), "{}", h.state().status);
        h.state_mut().options.as_mut().unwrap().rates[1] = "£18.75".into();
        h.get_by_label("Apply").click();
        h.run_steps(3);
        let o = h.state().session.project.options;
        assert_eq!((o.standard_rate, o.overtime_rate), (1250, 1875));
    }

    /// The schedule options: the default task type picked from its list and the effort-driven
    /// box, sent with the typed ones in one command.
    #[test]
    fn the_default_task_type_and_effort_driven_box_are_options() {
        let mut h = opened();
        h.get_by_label("New tasks are effort driven").click();
        h.run_steps(2);
        h.get_by_label("Default task type").click();
        h.run_steps(3);
        h.get_by_label("Fixed Duration").click();
        h.run_steps(3);
        retype(&mut h, "Days per month", "21");
        h.get_by_label("Apply").click();
        h.run_steps(3);
        let o = h.state().session.project.options;
        assert_eq!((o.task_type, o.effort_driven, o.days_per_month), (TaskType::FixedDuration, true, 21));
        h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        assert_eq!(h.state().session.project.options, projectcraft_engine::model::Options::default(), "one undo step");
        // A new task takes them.
        h.state_mut().session.run("project.setOptions", &json!({"defaultTaskType": "Fixed Duration", "newTasksEffortDriven": true})).unwrap();
        h.state_mut().session.run("task.add", &json!({})).unwrap();
        let t = h.state().session.project.tasks.last().unwrap().clone();
        assert_eq!((t.task_type, t.effort_driven), (TaskType::FixedDuration, true));
    }

    /// Labels are for show: the plan's dates and work are as they were, and what shows can be typed.
    #[test]
    fn units_can_have_longer_labels() {
        let mut h = opened();
        for label in ["Label for Days", "day", "Label for Hours", "hr", "Add a space before the label", "Apply"] {
            h.get_by_label(label).click();
            h.run_steps(3);
        }
        let shown = |h: &egui_kittest::Harness<App>, f| h.state().cell_text(projectcraft_engine::model::TaskId(2), f).unwrap();
        assert_eq!((shown(&h, crate::Field::Duration), shown(&h, crate::Field::Work)), ("3 days".into(), "24 hrs".into()));
        h.state_mut().commit(projectcraft_engine::model::TaskId(2), crate::Field::Duration, "4 days".to_owned());
        assert_eq!(h.state().session.project.tasks[1].duration, 4 * 480);
        assert_eq!(shown(&h, crate::Field::Duration), "4 days");
    }

    /// Show assignment units as a Decimal: one undo step, and the Resource Names column follows.
    #[test]
    fn assignment_units_can_show_as_decimals() {
        let mut h = opened();
        h.get_by_label("Show assignment units as a").click();
        h.run_steps(3);
        h.get_by_label("Decimal").click();
        h.run_steps(3);
        h.get_by_label("Apply").click();
        h.run_steps(3);
        let p = &h.state().session.project;
        assert_eq!(p.options.units_format, UnitsFormat::Decimal);
        assert_eq!(p.resource_names(projectcraft_engine::model::TaskId(2)), "Priya Shah[0.5], Tom Okafor[0.5]");
        h.state_mut().session.run("edit.undo", &json!({})).unwrap();
        assert_eq!(h.state().session.project.options, projectcraft_engine::model::Options::default(), "one undo step");
    }

    /// A value that isn't a number, or is out of range, says why, changes nothing (not even a
    /// valid value typed beside it) and keeps the dialog open.
    #[test]
    fn invalid_values_say_why_and_change_nothing() {
        for (label, bad) in [("Hours per day", "25"), ("Hours per week", "lots"), ("Days per month", "0"), ("Hours per day", "7.333")] {
            let mut h = opened();
            let before = h.state().session.project.clone();
            if label != "Hours per day" {
                retype(&mut h, "Hours per day", "6");
            }
            retype(&mut h, label, bad);
            h.get_by_label("Apply").click();
            h.run_steps(3);
            assert_eq!(h.state().session.project, before, "{label} {bad}");
            assert!(h.state().status.starts_with(label), "{}", h.state().status);
            assert!(h.state().options.is_some());
            assert!(!h.state().session.can_undo());
            // The dialog and the status bar both say why.
            assert_eq!(h.query_all_by_label(h.state().status.as_str()).count(), 2);
        }
    }
}
