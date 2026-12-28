//! Assignments in the Gantt Chart: the Work column's text, the Resource Names column's status
//! message, and the Assign Resources dialog (Alt+F10, or the ribbon), as Microsoft Project's.
//!
//! The dialog acts on every selected task, as Microsoft Project's does, and lists every resource:
//! a tick where all of them have it, a dash where only some do. Assign adds it to the tasks
//! without it (with the units typed, or the default), Remove takes it off those with it, and
//! typing new units into a ticked row and pressing Enter changes them on all. The units and work
//! shown are the focused task's. Each is one `assignment.*` command over the whole selection, so
//! one undo step; a refused one (units that don't read) says why and changes nothing.

use std::collections::BTreeMap;

use egui::{Key, RichText};
use projectcraft_engine::model::{
    Assignment, AssignmentWork, DurationUnit, Project, RATE_TABLES, Resource, ResourceId, ResourceType, TaskId, UnitsFormat, assignment_work,
    material_rate_text, quantity_text,
};
use serde_json::{Value, json};

use crate::App;
use crate::theme::Tokens;
pub(crate) use projectcraft_engine::model::work_text;

/// What one assignment uses over its task: hours of work, a material's quantity with its label,
/// or a cost resource's amount.
pub(crate) fn assignment_work_text(project: &Project, a: &Assignment) -> String {
    let duration = project.task(a.task).map_or(0, |t| t.duration);
    let label = project.resource(a.resource).map(|r| r.material_label.clone()).unwrap_or_default();
    match assignment_work(a, duration, &project.options) {
        AssignmentWork::Minutes(m) => work_text(m, project),
        AssignmentWork::Quantity(q) if label.is_empty() => quantity_text(q),
        AssignmentWork::Quantity(q) => format!("{} {label}", quantity_text(q)),
        AssignmentWork::None => match a.units {
            projectcraft_engine::model::Units::Cost(m) => project.currency.format(m),
            _ => String::new(),
        },
    }
}

/// The Work cell's tooltip: each assignment's work, one per line (`Ann: 20h`).
pub(crate) fn work_lines(project: &Project, task: TaskId) -> String {
    let lines: Vec<String> = project
        .assignments_of(task)
        .map(|a| {
            let name = project.resource(a.resource).map(|r| r.name.clone()).unwrap_or_default();
            format!("{name}: {}", assignment_work_text(project, a))
        })
        .collect();
    if lines.is_empty() { tl!("No resources assigned").to_owned() } else { lines.join("\n") }
}

/// The Cost cell's tooltip: each assignment's cost, the fixed cost, and for a summary what its
/// subtasks add (`Ann: £1,000.00`).
pub(crate) fn cost_lines(project: &Project, s: Option<&projectcraft_engine::model::Schedule>, task: TaskId) -> String {
    let money = |m: i64| project.currency.format(m);
    let mut lines: Vec<String> = project
        .assignments_of(task)
        .map(|a| {
            let name = project.resource(a.resource).map(|r| r.name.clone()).unwrap_or_default();
            format!("{name}: {}", money(project.assignment_cost(a, s)))
        })
        .collect();
    let fixed = project.task(task).map_or(0, |t| t.fixed_cost);
    if fixed != 0 {
        lines.push(format!("{}: {}", tl!("Fixed cost"), money(fixed)));
    }
    let own = lines.len();
    let total = project.cost_by_task(s).get(&task).copied().unwrap_or(0);
    let mine = project.assignments_of(task).fold(fixed, |sum, a| sum.saturating_add(project.assignment_cost(a, s)));
    if total != mine {
        lines.push(format!("{}: {}", tl!("Subtasks"), money(total.saturating_sub(mine))));
    }
    if lines.is_empty() {
        return tl!("No costs").to_owned();
    }
    if own < lines.len() || lines.len() > 1 {
        lines.push(format!("{}: {}", tl!("Total"), money(total)));
    }
    lines.join("\n")
}

/// The status line after Resource Names made new resources: their names, or nothing.
pub(crate) fn created_message(before: &Project, after: &Project) -> Option<String> {
    let made: Vec<&str> = after.resources.iter().filter(|r| before.resource(r.id).is_err()).map(|r| r.name.as_str()).collect();
    match made.as_slice() {
        [] => None,
        [one] => Some(crate::i18n::fmt(tl!("Added {name} to the Resource Sheet as a work resource (100% Max Units)."), &[("name", one)])),
        many => {
            Some(crate::i18n::fmt(tl!("Added {names} to the Resource Sheet as work resources (100% Max Units)."), &[("names", &many.join(", "))]))
        }
    }
}

/// A resource's standard rate as its name's tooltip shows it: per hour of work (`£45.00/hr`), per
/// one of a material's label (`£2.50/ton`); none for a cost resource.
pub(crate) fn rate_text(project: &Project, r: &Resource) -> Option<String> {
    match r.kind {
        ResourceType::Work => Some(format!("{}{}", project.currency.format(r.standard_rate), tl!("/hr"))),
        ResourceType::Material => Some(material_rate_text(r.standard_rate, &r.material_label, &project.currency)),
        ResourceType::Cost => None,
    }
}

/// The dialog's own state: the focused task, every selected task it assigns to (the focused one
/// among them, in row order), and the units typed into each row.
pub(crate) struct AssignForm {
    pub task: TaskId,
    pub tasks: Vec<TaskId>,
    pub units: BTreeMap<ResourceId, String>,
    /// The assignment whose details are open, with its delay, overtime, notes and actual cost as typed.
    pub details: Option<(ResourceId, String, String, String, String, projectcraft_engine::model::Hyperlink)>,
    /// That assignment's own custom fields, as typed.
    fields: Option<crate::custom_fields::FieldRows>,
    /// Which resources are listed besides those on the tasks.
    show: Show,
    /// The least hours one has to have free while the task runs; 0 for any.
    hours: f64,
    /// Each work resource's working minutes free then, once asked for.
    free: Option<BTreeMap<ResourceId, i64>>,
}

/// Which resources Assign Resources lists.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Show {
    #[default]
    All,
    Type(ResourceType),
    Generic,
    Committed,
    Proposed,
    Overallocated,
    Group(String),
}

impl Show {
    fn text(&self) -> String {
        match self {
            Show::All => tl!("All resources").to_owned(),
            Show::Type(ResourceType::Work) => tl!("Work resources").to_owned(),
            Show::Type(ResourceType::Material) => tl!("Material resources").to_owned(),
            Show::Type(ResourceType::Cost) => tl!("Cost resources").to_owned(),
            Show::Generic => tl!("Generic").to_owned(),
            Show::Committed => tl!("Committed").to_owned(),
            Show::Proposed => tl!("Proposed").to_owned(),
            Show::Overallocated => tl!("Overallocated resources").to_owned(),
            Show::Group(g) => crate::i18n::fmt(tl!("Group: {name}"), &[("name", g)]),
        }
    }

    fn takes(&self, r: &Resource, over: bool) -> bool {
        match self {
            Show::All => true,
            Show::Type(k) => r.kind == *k,
            Show::Generic => r.details.generic,
            Show::Committed => !r.details.proposed,
            Show::Proposed => r.details.proposed,
            Show::Overallocated => over,
            Show::Group(g) => r.group == *g,
        }
    }
}

impl AssignForm {
    /// Each row the focused task has shows its units; the others start empty (the default).
    fn read(project: &Project, task: TaskId, tasks: Vec<TaskId>) -> AssignForm {
        let units = project.assignments_of(task).map(|a| (a.resource, project.units_text_full(a))).collect();
        AssignForm { task, tasks, units, details: None, fields: None, show: Show::All, hours: 0.0, free: None }
    }

    /// The params naming the tasks and the resource: `task` for one, `tasks` for a selection.
    fn target(&self, resource: ResourceId) -> Value {
        match self.tasks.as_slice() {
            [one] => json!({"task": one.0, "resource": resource.0}),
            many => json!({"tasks": many.iter().map(|t| t.0).collect::<Vec<_>>(), "resource": resource.0}),
        }
    }
}

/// A resource's default units, as the empty units field's hint: `100%`, `1 boxes`, `£0.00`.
pub(crate) fn default_hint(project: &Project, id: ResourceId) -> String {
    let Ok(r) = project.resource(id) else { return String::new() };
    let a = Assignment {
        task: TaskId(0),
        resource: id,
        units: project.default_units_of(r),
        work: 0,
        duration: 0,
        baselines: Vec::new(),
        rate_table: 0,
        contour: Default::default(),
        shape: None,
        delay: 0,
        leveling_delay: 0,
        overtime: 0,
        notes: String::new(),
        hyperlink: Default::default(),
        actual_cost: None,
        actual_work: None,
        custom: Default::default(),
        actual_cost_days: Default::default(),
    };
    project.units_text_full(&a)
}

/// How many of `tasks` the resource is assigned to.
fn held_by(project: &Project, tasks: &[TaskId], resource: ResourceId) -> usize {
    tasks.iter().filter(|t| project.assignments_of(**t).any(|a| a.resource == resource)).count()
}

impl App {
    /// Opens Assign Resources for the selected tasks, showing the focused one's units; says so
    /// when no task has the focus.
    pub fn open_assign_resources(&mut self) {
        let p = &self.session.project;
        match self.sel.cursor.filter(|id| p.task(*id).is_ok()) {
            Some(task) => {
                let mut tasks: Vec<TaskId> = self.sel.ids(&self.order()).into_iter().filter(|t| p.task(*t).is_ok()).collect();
                if !tasks.contains(&task) {
                    tasks = vec![task];
                }
                self.assign = Some(AssignForm::read(p, task, tasks));
                self.status.clear();
            }
            None => self.status = tl!("Select a task to assign resources to.").to_owned(),
        }
    }

    /// The plan changed, so the time free Assign Resources worked out may have.
    pub(crate) fn forget_time_free(&mut self) {
        if let Some(form) = &mut self.assign {
            form.free = None;
        }
    }

    pub(crate) fn assign_resources(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.assign.take() else { return };
        let p = self.session.project.clone();
        let Ok(task) = p.task(form.task) else { return };
        // Undo can take selected tasks away; the focused one is still there (or this closed).
        form.tasks.retain(|t| p.task(*t).is_ok());
        if !form.tasks.contains(&form.task) {
            form.tasks = vec![form.task];
        }
        let selected = form.tasks.len();
        let error = self.status.clone();
        let t = Tokens::get(ctx);
        let mut command: Option<(&'static str, Value)> = None;
        // Custom fields, each a command of its own.
        let mut more: Vec<(&'static str, Value)> = Vec::new();
        let mut close = false;
        let mut graph = None;
        let assigned: Vec<Assignment> = p.assignments_of(form.task).cloned().collect();
        // Who is on any of the selected tasks: none of them can take another's place.
        let chosen: std::collections::HashSet<TaskId> = form.tasks.iter().copied().collect();
        let taken: std::collections::HashSet<ResourceId> = p.assignments.iter().filter(|a| chosen.contains(&a.task)).map(|a| a.resource).collect();
        // The focused task's resources first, then those other selected tasks have, then the rest.
        let held: BTreeMap<ResourceId, usize> = p.resources.iter().map(|r| (r.id, held_by(&p, &form.tasks, r.id))).collect();
        let count_of = |id: ResourceId| held.get(&id).copied().unwrap_or(0);
        let others: Vec<ResourceId> = p.resources.iter().map(|r| r.id).filter(|id| !assigned.iter().any(|a| a.resource == *id)).collect();
        let usage = self.session.usage().ok();
        if form.hours > 0.0 && form.free.is_none() {
            let days = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&form.task)).map(|d| (d.start, d.finish));
            let free = |r: &Resource| Some((r.id, p.minutes_free(usage?, r.id, days?.0, days?.1)));
            form.free = Some(p.resources.iter().filter(|r| r.kind == ResourceType::Work).filter_map(free).collect());
        }
        let need = (form.hours * 60.0).round() as i64;
        let listed = |id: ResourceId| {
            let over = form.show == Show::Overallocated && usage.is_some_and(|u| u.is_overallocated(id));
            let free = need <= 0 || form.free.as_ref().and_then(|f| f.get(&id)).is_some_and(|f| *f >= need);
            free && p.resource(id).is_ok_and(|r| form.show.takes(r, over))
        };
        let rows: Vec<ResourceId> = assigned
            .iter()
            .map(|a| a.resource)
            .chain(others.iter().copied().filter(|id| count_of(*id) > 0))
            .chain(others.iter().copied().filter(|id| count_of(*id) == 0 && listed(*id)))
            .collect();
        // What one resource's part really cost, as shown, and whether it can be typed.
        let focused = form.task;
        let spent = |r: ResourceId| {
            let s = self.session.schedule.as_ref().ok();
            p.currency.format(s.and_then(|s| s.assignment_amounts.get(&(focused, r))).map_or(0, |x| x.actual_cost))
        };
        let can_spend = p.options.actual_costs.by_hand || form.tasks.iter().all(|t| p.task(*t).is_ok_and(|t| t.is_complete()));
        let modal = egui::Modal::new(egui::Id::unique("assign_resources")).show(ctx, |ui| {
            // Room for every button of a row, so that assigning one doesn't move the rest.
            ui.set_width(812.0);
            ui.heading(tl!("Assign Resources"));
            if selected > 1 {
                let count = selected.to_string();
                ui.label(crate::i18n::fmt(tl!("{count} tasks selected: Assign and Remove act on all of them."), &[("count", &count)]));
                ui.label(RichText::new(crate::i18n::fmt(tl!("Units and work shown are for {name}."), &[("name", &task.name)])).color(t.text_dim));
            } else {
                ui.label(RichText::new(crate::i18n::fmt(tl!("Task: {name}"), &[("name", &task.name)])).color(t.text_dim));
            }
            ui.add_space(6.0);
            if !p.resources.is_empty() {
                ui.horizontal(|ui| {
                    let l = ui.label(tl!("Show"));
                    let combo = egui::ComboBox::from_id_salt("assign_show").width(180.0).selected_text(form.show.text()).show_ui(ui, |ui| {
                        let kinds = [ResourceType::Work, ResourceType::Material, ResourceType::Cost].map(Show::Type);
                        let marks = [Show::Generic, Show::Committed, Show::Proposed, Show::Overallocated];
                        let groups: std::collections::BTreeSet<&str> =
                            p.resources.iter().map(|r| r.group.as_str()).filter(|g| !g.is_empty()).collect();
                        let groups = groups.into_iter().map(|g| Show::Group(g.to_owned()));
                        for s in std::iter::once(Show::All).chain(kinds).chain(marks).chain(groups) {
                            let text = s.text();
                            ui.selectable_value(&mut form.show, s, text);
                        }
                    });
                    combo.response.labelled_by(l.id);
                    ui.add_space(12.0);
                    let l = ui.label(tl!("With at least this free while the task runs"));
                    ui.add(egui::DragValue::new(&mut form.hours).range(0.0..=100_000.0).speed(1.0).max_decimals(1).suffix("h"))
                        .labelled_by(l.id)
                        .on_hover_text(tl!("Working hours not given to any task on those days; 0 for any"));
                });
            }
            ui.add_space(6.0);
            if rows.is_empty() && !p.resources.is_empty() {
                ui.label(RichText::new(tl!("No resource is like that.")).color(t.text_dim));
            } else if rows.is_empty() {
                ui.label(
                    RichText::new(tl!("No resources yet. Add them in the Resource Sheet, or type a name in the Resource Names column."))
                        .color(t.text_dim),
                );
            }
            let most = if form.details.is_some() { 200.0 } else { 360.0 };
            egui::ScrollArea::vertical().max_height(most).show(ui, |ui| {
                egui::Grid::new("assign_rows").striped(true).num_columns(9).spacing([12.0, 4.0]).show(ui, |ui| {
                    for h in ["", "Resource Name", "Type", "Units", "Work", "Contour", "Rates", "", ""] {
                        ui.label(RichText::new(tl!(h)).strong());
                    }
                    ui.end_row();
                    for id in &rows {
                        let Ok(r) = p.resource(*id) else { continue };
                        let a = assigned.iter().find(|a| a.resource == *id);
                        let count = count_of(*id);
                        let all = count == selected;
                        // Drawn: a tick where every selected task has the resource, a dash where
                        // only some do.
                        let (rect, mark) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        let pt = |x: f32, y: f32| rect.left_top() + egui::vec2(x, y);
                        let stroke = egui::Stroke::new(2.0, t.accent);
                        if all {
                            ui.painter().add(egui::Shape::line(vec![pt(2.0, 8.5), pt(6.5, 13.0), pt(14.0, 3.5)], stroke));
                        } else if count > 0 {
                            ui.painter().line_segment([pt(3.0, 8.0), pt(13.0, 8.0)], stroke);
                            let (n, total) = (count.to_string(), selected.to_string());
                            mark.on_hover_text(crate::i18n::fmt(
                                tl!("Assigned to {count} of the {total} selected tasks"),
                                &[("count", &n), ("total", &total)],
                            ));
                        }
                        let name = ui.label(&r.name);
                        if let Some(rate) = rate_text(&p, r) {
                            name.on_hover_text(crate::i18n::fmt(tl!("Standard rate: {rate}"), &[("rate", &rate)]));
                        }
                        ui.label(RichText::new(tl!(r.kind.name())).color(t.text_dim));
                        let text = form.units.entry(*id).or_default();
                        let hint = default_hint(&p, *id);
                        let edit = ui.add(egui::TextEdit::singleline(text).hint_text(hint).desired_width(110.0).min_size(egui::vec2(110.0, 0.0)));
                        let entered = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        ui.label(a.map(|a| assignment_work_text(&p, a)).unwrap_or_default());
                        let typed = text.trim().to_owned();
                        // How the work is spread, for work already assigned.
                        match a.filter(|a| all && matches!(a.units, projectcraft_engine::model::Units::Work(_))) {
                            Some(a) => {
                                // One typed day by day is none of these; choosing one replaces it.
                                let had = a.shape.is_none().then_some(a.contour);
                                let mut now = had;
                                egui::ComboBox::from_id_salt(("contour", id.0)).width(96.0).selected_text(tl!(a.contour_name())).show_ui(ui, |ui| {
                                    for c in projectcraft_engine::model::Contour::ALL {
                                        ui.selectable_value(&mut now, Some(c), tl!(c.name()));
                                    }
                                });
                                if let Some(now) = now.filter(|_| now != had) {
                                    let mut params = form.target(*id);
                                    params["contour"] = json!(now.name());
                                    command = Some(("assignment.setContour", params));
                                }
                            }
                            None => {
                                ui.label("");
                            }
                        }
                        // Which cost rate table: only for a resource with more than A.
                        match a.filter(|a| a.rate_table > 0 || r.rates.iter().any(|x| x.table > 0)) {
                            Some(a) => {
                                let mut table = usize::from(a.rate_table);
                                let name = |i: usize| RATE_TABLES.get(i).copied().unwrap_or("A");
                                let combo =
                                    egui::ComboBox::from_id_salt(("rate_table", id.0)).width(44.0).selected_text(name(table)).show_ui(ui, |ui| {
                                        for i in 0..RATE_TABLES.len() {
                                            ui.selectable_value(&mut table, i, name(i));
                                        }
                                    });
                                combo.response.on_hover_text(tl!("The resource's cost rate table this work is costed with"));
                                if table != usize::from(a.rate_table) {
                                    let mut params = form.target(*id);
                                    params["table"] = json!(name(table));
                                    command = Some(("assignment.setRateTable", params));
                                }
                            }
                            None => {
                                ui.label("");
                            }
                        }
                        ui.horizontal(|ui| match a.filter(|_| all) {
                            // On every selected task: new units go to all of them.
                            Some(a) => {
                                if (entered || edit.lost_focus()) && typed != p.units_text_full(a) && !typed.is_empty() {
                                    let mut params = form.target(*id);
                                    params["units"] = json!(typed);
                                    command = Some(("assignment.setUnits", params));
                                }
                                if ui.button(tl!("Remove")).clicked() {
                                    command = Some(("assignment.remove", form.target(*id)));
                                }
                                let others = p.resources.iter().filter(|o| {
                                    let works = o.kind == ResourceType::Work && !o.details.inactive && !o.details.budget;
                                    works && r.kind == ResourceType::Work && !taken.contains(&o.id)
                                });
                                let others: Vec<_> = others.collect();
                                ui.add_enabled_ui(!others.is_empty(), |ui| {
                                    ui.menu_button(tl!("Replace"), |ui| {
                                        for o in others {
                                            if ui.button(&o.name).clicked() {
                                                let mut params = form.target(*id);
                                                params["to"] = json!(o.id.0);
                                                command = Some(("assignment.move", params));
                                                ui.close();
                                            }
                                        }
                                    });
                                });
                                let open = form.details.as_ref().is_some_and(|(r, ..)| r == id);
                                if ui.selectable_label(open, tl!("Details")).clicked() {
                                    let delay = projectcraft_engine::model::duration_text(a.delay, DurationUnit::Days, &p.options);
                                    form.fields = Some(crate::custom_fields::FieldRows::of_assignment(&p, self.session.schedule.as_ref().ok(), a));
                                    form.details = (!open)
                                        .then(|| (*id, delay, work_text(a.overtime, &p), a.notes.clone(), spent(a.resource), a.hyperlink.clone()));
                                }
                            }
                            // On none or some: Assign gives it to the rest, Remove (when some
                            // have it) takes it off them.
                            None => {
                                if ui.button(tl!("Assign")).clicked() || entered {
                                    let mut params = form.target(*id);
                                    if !typed.is_empty() {
                                        params["units"] = json!(typed);
                                    }
                                    command = Some(("assignment.add", params));
                                }
                                if count > 0 && ui.button(tl!("Remove")).clicked() {
                                    command = Some(("assignment.remove", form.target(*id)));
                                }
                            }
                        });
                        if r.kind == ResourceType::Work {
                            let tip = tl!("Close this and show how much this resource has to do");
                            if ui.button(tl!("Graph")).on_hover_text(tip).clicked() {
                                graph = Some(*id);
                            }
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
            });
            let open = form.details.as_ref().and_then(|(r, ..)| assigned.iter().find(|a| a.resource == *r));
            if let (Some(a), Ok(r)) = (open, open.map_or(Err(()), |a| p.resource(a.resource).map_err(|_| ()))) {
                let target = form.target(a.resource);
                if let Some((_, delay, overtime, notes, cost, link)) = &mut form.details {
                    ui.separator();
                    ui.label(RichText::new(crate::i18n::fmt(tl!("{name} on this task"), &[("name", &r.name)])).strong());
                    egui::ScrollArea::vertical().id_salt("assignment").max_height(300.0).show(ui, |ui| {
                        egui::Grid::new("assignment_details").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                            let l = ui.label(tl!("Delay"));
                            ui.add_enabled(r.kind == ResourceType::Work, egui::TextEdit::singleline(delay).desired_width(90.0))
                                .labelled_by(l.id)
                                .on_hover_text(tl!("How long to wait after the task starts, such as 2d"));
                            ui.end_row();
                            let l = ui.label(tl!("Overtime Work"));
                            ui.add_enabled(r.kind == ResourceType::Work, egui::TextEdit::singleline(overtime).desired_width(90.0))
                                .labelled_by(l.id)
                                .on_hover_text(tl!("How much of the work is overtime, such as 8h"));
                            ui.end_row();
                            let l = ui.label(tl!("Actual Cost"));
                            ui.add_enabled(can_spend, egui::TextEdit::singleline(cost).desired_width(90.0))
                                .labelled_by(l.id)
                                .on_hover_text(tl!("What was really spent, once the task is complete or where you type actual costs"));
                            ui.end_row();
                            let l = ui.label(tl!("Notes"));
                            ui.add(egui::TextEdit::multiline(notes).desired_rows(2).desired_width(420.0)).labelled_by(l.id);
                            ui.end_row();
                        });
                        crate::tracking::link_fields(ui, link, t.text_dim);
                        if let Some(fields) = &mut form.fields {
                            ui.collapsing(tl!("Custom Fields"), |ui| fields.show(ui, &p, t.text_dim));
                        }
                    });
                    if ui.button(tl!("Apply")).clicked() {
                        for (f, value) in form.fields.iter().flat_map(|x| x.changes()) {
                            let mut params = target.clone();
                            (params["field"], params["value"]) = (json!(f.name()), json!(value));
                            more.push(("assignment.setField", params));
                        }
                        let mut params = target;
                        if r.kind == ResourceType::Work {
                            params["delay"] = json!(delay.trim());
                            params["overtime"] = json!(overtime.trim());
                        }
                        params["notes"] = json!(notes.as_str());
                        params["hyperlink"] = json!({"address": link.address, "display": link.text, "subAddress": link.sub_address});
                        match p.currency.parse(cost.trim()) {
                            Ok(n) if can_spend && *cost != spent(a.resource) => params["actualCost"] = json!(n),
                            Err(_) if can_spend && cost.trim().is_empty() => params["actualCost"] = Value::Null,
                            _ => {}
                        }
                        command = Some(("assignment.set", params));
                    }
                }
            }
            ui.add_space(6.0);
            let decimal = p.options.units_format == UnitsFormat::Decimal;
            let hint = match (p.resources.iter().any(|r| r.kind == ResourceType::Material), decimal) {
                (true, false) => tl!("Units: a percentage for people and equipment (50%); for materials a quantity (5 tons) or a rate (2 tons/d)."),
                (true, true) => {
                    tl!("Units: a decimal for people and equipment (0.5, or 50%); for materials a quantity (5 tons) or a rate (2 tons/d).")
                }
                (false, false) => tl!("Units: the share of each resource's working time (50% is half its day)."),
                (false, true) => tl!("Units: the share of each resource's working time (0.5 is half its day; 50% works too)."),
            };
            ui.label(RichText::new(hint).color(t.text_dim));
            if !error.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new(error.as_str()).color(t.warning));
            }
            ui.add_space(10.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(tl!("Close")).clicked() {
                    close = true;
                }
            });
        });
        if let Some((cmd, params)) = command
            && more.into_iter().all(|(cmd, params)| self.run(cmd, params))
            && self.run(cmd, params)
        {
            // Show the assignments as they now are.
            form = AssignForm { show: form.show, hours: form.hours, ..AssignForm::read(&self.session.project, form.task, form.tasks) };
        }
        if graph.is_some() {
            self.graph_of = graph;
            self.set_view(crate::View::ResourceGraph);
            return;
        }
        if !(close || modal.should_close()) {
            self.assign = Some(form);
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Key, Modifiers};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use projectcraft_engine::model::{ResourceId, TaskId};
    use serde_json::json;

    use super::rate_text;
    use crate::App;

    /// An assignment's own fields are typed in its details; one that rolls down shows the task's
    /// value until then.
    #[test]
    fn an_assignment_has_custom_fields_of_its_own() {
        let mut s = projectcraft_engine::sample();
        s.run("task.setField", &json!({"ids": [1], "field": "Text1", "value": "Task A"})).unwrap();
        s.run("project.setFieldRollDown", &json!({"field": "Text1", "on": true})).unwrap();
        let who = s.project.assignments_of(TaskId(1)).next().unwrap().clone();
        let rows = crate::custom_fields::FieldRows::of_assignment(&s.project, None, &who);
        assert_eq!(rows.down.values().collect::<Vec<_>>(), [&projectcraft_engine::model::FieldValue::Text("Task A".into())]);
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(s, None));
        h.state_mut().sel.select_only(TaskId(1));
        h.state_mut().open_assign_resources();
        h.run_steps(3);
        // The assigned one is the first row.
        h.get_all_by_label("Details").last().unwrap().click();
        h.run_steps(3);
        h.get_by_label("Custom Fields").click();
        h.run_steps(12);
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Text1").focus();
        h.run_steps(2);
        h.event(egui::Event::Text("Assigned A".into()));
        h.run_steps(2);
        h.get_by_label("Apply").click();
        h.run_steps(3);
        let p = &h.state().session.project;
        let mine = p.assignments.iter().find(|a| (a.task, a.resource) == (who.task, who.resource)).unwrap();
        let text: Vec<_> = mine.custom.iter().map(|(f, v)| (f.name(), p.field_text(v))).collect();
        assert_eq!(text, [("Text1", "Assigned A".to_owned())], "{}", h.state().status());
    }

    /// The list is narrowed to some resources, those on the task always among them; Graph shows
    /// one's work.
    #[test]
    fn resources_are_listed_by_type_group_and_time_free() {
        let mut s = projectcraft_engine::sample();
        s.run("resource.add", &json!({"name": "Una Busy"})).unwrap();
        s.run("resource.set", &json!({"id": 6, "group": "Night"})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(s, None));
        h.state_mut().sel.select_only(TaskId(1));
        h.state_mut().open_assign_resources();
        let shows = |h: &mut Harness<App>, show: super::Show, hours: f64| {
            let form = h.state_mut().assign.as_mut().unwrap();
            (form.show, form.hours) = (show, hours);
            h.run_steps(3);
            ["Priya Shah", "Tom Okafor", "Packing boxes", "Una Busy"].map(|n| h.query_all_by_label(n).count() > 0)
        };
        use super::{ResourceType, Show};
        assert_eq!(shows(&mut h, Show::All, 0.0), [true; 4]);
        // Priya is on the task.
        assert_eq!(shows(&mut h, Show::Type(ResourceType::Material), 0.0), [true, false, true, false]);
        assert_eq!(shows(&mut h, Show::Group("Night".into()), 0.0), [true, false, false, true]);
        // Two days: Tom works half time, and boxes have no hours.
        assert_eq!(shows(&mut h, Show::All, 16.0), [true, false, false, true]);
        assert_eq!(shows(&mut h, Show::All, 16.5), [true, false, false, false]);
        assert_eq!(shows(&mut h, Show::Group("Night".into()), 0.0), [true, false, false, true]);
        // Work given and undone while it is open counts at once.
        assert_eq!(shows(&mut h, Show::All, 16.0), [true, false, false, true]);
        let task = h.state().session.project.tasks.iter().map(|t| t.id).find(|t| *t != TaskId(1)).unwrap();
        let day = h.state().session.schedule.as_ref().unwrap().tasks[&TaskId(1)].start;
        h.state_mut().run("task.setConstraint", json!({"id": task.0, "type": "MSO", "date": day.to_string()}));
        assert!(h.state_mut().run("assignment.add", json!({"task": task.0, "resource": 6})), "{}", h.state().status);
        assert_eq!(shows(&mut h, Show::All, 16.0), [true, false, false, false]);
        assert!(h.state_mut().run("edit.undo", json!({})));
        assert_eq!(shows(&mut h, Show::All, 16.0), [true, false, false, true]);
        assert_eq!(shows(&mut h, Show::Group("Night".into()), 0.0), [true, false, false, true]);
        h.get_all_by_label("Graph").last().unwrap().click();
        h.run_steps(3);
        assert!(h.state().assign.is_none());
        assert_eq!((h.state().view, h.state().graph_of), (crate::View::ResourceGraph, Some(ResourceId(6))));
    }

    #[test]
    fn a_resource_is_replaced_on_every_selected_task() {
        let mut s = projectcraft_engine::sample();
        s.run("assignment.add", &json!({"task": 4, "resource": 1})).unwrap();
        s.run("resource.add", &json!({"name": "Hours held", "type": "Work"})).unwrap();
        let held = s.project.resources.last().unwrap().id;
        s.run("resource.set", &json!({"id": held.0, "budget": true})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(s, None));
        h.state_mut().sel.select_all(&[TaskId(3), TaskId(4)]);
        h.run_steps(3);
        h.key_press_modifiers(Modifiers::ALT, Key::F10);
        h.run_steps(3);
        let budget = h.query_all_by_label("Hours held").count();
        h.get_all_by_label("Replace").next().unwrap().click();
        h.run_steps(3);
        assert_eq!(h.query_all_by_label("Hours held").count(), budget, "a budget resource is on no task");
        h.get_by_role_and_label(egui::accesskit::Role::Button, "Tom Okafor").click();
        h.run_steps(3);
        let p = &h.state().session.project;
        assert_eq!([3, 4].map(|t| p.resource_names(TaskId(t))), ["Tom Okafor", "Tom Okafor"], "{}", h.state().status());
        assert!(h.state_mut().session.run("assignment.move", &json!({"task": 3, "resource": 2, "to": held.0})).is_err());
    }

    /// With several tasks selected, a summary among them, Assign, new units and Remove each act on
    /// all of them as one command, so one undo step each; the dialog says the selection is mixed.
    #[test]
    fn assign_resources_acts_on_every_selected_task() {
        let mut s = projectcraft_engine::sample();
        // Order furniture under Survey the new floor: the survey becomes a summary task.
        s.run("task.indent", &json!({"ids": [3]})).unwrap();
        let before = s.project.clone();
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 720.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(s, None));
        h.run_steps(3);
        h.get_by_label("Survey the new floor").click();
        h.run_steps(3);
        h.get_by_label("Furniture delivered").click_modifiers(Modifiers::SHIFT);
        h.run_steps(3);
        h.key_press_modifiers(Modifiers::ALT, Key::F10);
        h.run_steps(3);
        let form = h.state().assign.as_ref().unwrap();
        assert_eq!((form.task, form.tasks.clone()), (TaskId(4), vec![TaskId(2), TaskId(3), TaskId(4)]));
        assert!(h.query_by_label_contains("3 tasks selected").is_some());
        assert!(h.query_by_label_contains("shown are for Furniture delivered").is_some());
        // Priya is on the summary and Order furniture, not on Furniture delivered: Assign gives
        // her to the one without, the others keep their units.
        h.get_all_by_label("Assign").next().unwrap().click();
        h.run_steps(3);
        let p = &h.state().session.project;
        assert_eq!(p.resource_names(TaskId(2)), "Priya Shah[50%], Tom Okafor[50%]");
        assert_eq!(p.resource_names(TaskId(3)), "Priya Shah");
        assert_eq!(p.resource_names(TaskId(4)), "Priya Shah");
        // Now on all three: new units, typed into her row and entered, go to all of them.
        h.state_mut().assign.as_mut().unwrap().units.insert(ResourceId(1), "25%".into());
        h.run_steps(2);
        h.get_all_by_role(egui::accesskit::Role::TextInput).next().unwrap().focus();
        h.run_steps(1);
        h.key_press(Key::Enter);
        h.run_steps(3);
        for t in [2, 3, 4] {
            assert!(h.state().session.project.resource_names(TaskId(t)).starts_with("Priya Shah[25%]"), "task {t}");
        }
        h.get_all_by_label("Remove").next().unwrap().click();
        h.run_steps(3);
        let p = &h.state().session.project;
        let names: Vec<String> = [2, 3, 4].iter().map(|t| p.resource_names(TaskId(*t))).collect();
        assert_eq!(names, ["Tom Okafor[50%]", "", ""]);
        h.get_by_label("Close").click();
        h.run_steps(2);
        for _ in 0..3 {
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.run_steps(2);
        }
        assert_eq!(h.state().session.project, before, "three commands, three undo steps");
    }

    /// Assign Resources shows each resource's rate on its name: a material's per its label.
    #[test]
    fn rates_show_per_hour_or_per_material_label() {
        let p = projectcraft_engine::sample().project;
        let rate = |id| rate_text(&p, p.resource(ResourceId(id)).unwrap());
        assert_eq!(rate(1).as_deref(), Some("£45.00/hr"));
        assert_eq!(rate(4).as_deref(), Some("£2.50/boxes"));
        assert_eq!(rate(5), None, "a cost resource has no rate");
    }
}
