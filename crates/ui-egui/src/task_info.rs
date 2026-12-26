//! What sets a task's dates, in Task Information: its predecessors, its resources, and on Advanced
//! its constraint, deadline and type. Kept as typed until OK, which runs a command for each that
//! was changed.

use egui::{RichText, Ui};
use projectcraft_engine::model::{Constraint, LinkKind, Project, ResourceId, TaskId, TaskType, lag_text};
use projectcraft_engine::time::Date;
use serde_json::json;

use crate::theme::Colour;
use crate::{App, Field, assign, dates};

const KINDS: [(LinkKind, &str, &str); 4] = [
    (LinkKind::FS, "Finish-to-Start (FS)", "FS"),
    (LinkKind::SS, "Start-to-Start (SS)", "SS"),
    (LinkKind::FF, "Finish-to-Finish (FF)", "FF"),
    (LinkKind::SF, "Start-to-Finish (SF)", "SF"),
];

/// A predecessor as typed: its row number, the kind of link (a place in [`KINDS`]) and its lag.
#[derive(Clone, PartialEq, Default)]
struct LinkRow {
    row: String,
    kind: usize,
    lag: String,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Planned {
    manual: bool,
    on_timeline: bool,
    links: Vec<LinkRow>,
    /// Its resources and the units of each, as typed.
    crew: Vec<(ResourceId, String)>,
    constraint: &'static str,
    /// The constraint's date and the deadline, as typed.
    date: String,
    deadline: String,
    kind: TaskType,
    effort_driven: bool,
}

/// `min_size`: a grid cell offers only last frame's width, which `desired_width` would shrink to.
fn boxed(text: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).desired_width(width).min_size(egui::Vec2::new(width, 0.0))
}

/// What a constraint is called, by its code.
fn constraint_name(code: &str) -> &'static str {
    Constraint::from_code(code, Some(Date::EPOCH.into())).map_or("", Constraint::name)
}

fn dateless(code: &str) -> bool {
    matches!(code, "ASAP" | "ALAP")
}

impl Planned {
    pub(crate) fn of(p: &Project, id: TaskId) -> Option<Planned> {
        let t = p.task(id).ok()?;
        let link = |l: &projectcraft_engine::model::Link| LinkRow {
            row: p.row_of(l.pred).map_or_else(String::new, |r| r.to_string()),
            kind: KINDS.iter().position(|(k, ..)| *k == l.kind).unwrap_or(0),
            lag: lag_text(l.lag, l.lag_unit, &p.options),
        };
        let code = t.constraint.code();
        Some(Planned {
            manual: t.manual.is_some(),
            on_timeline: t.details.on_timeline,
            links: t.preds.iter().map(link).collect(),
            crew: p.assignments_of(id).map(|a| (a.resource, p.units_text_full(a))).collect(),
            constraint: Constraint::CODES.into_iter().find(|c| *c == code).unwrap_or("ASAP"),
            date: t.constraint.at().map_or_else(String::new, dates::show_at),
            deadline: t.deadline.map_or_else(String::new, dates::show),
            kind: p.task_type_of(id),
            effort_driven: p.is_effort_driven(id),
        })
    }

    pub(crate) fn general(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(tl!("Task Mode"));
            ui.radio_value(&mut self.manual, true, tl!("Manually Scheduled"));
            ui.radio_value(&mut self.manual, false, tl!("Auto Scheduled"));
        });
        ui.checkbox(&mut self.on_timeline, tl!("Display on Timeline"));
    }

    pub(crate) fn predecessors(&mut self, ui: &mut Ui, p: &Project, dim: Colour) {
        let mut gone = None;
        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
            egui::Grid::new("task_information_links").num_columns(5).spacing([8.0, 6.0]).show(ui, |ui| {
                let heads = ["ID", "Task Name", "Type", "Lag"].map(|h| ui.label(RichText::new(tl!(h)).strong()).id);
                let [id, _, kind, lag] = heads;
                ui.end_row();
                for (i, l) in self.links.iter_mut().enumerate() {
                    ui.add(boxed(&mut l.row, 36.0)).labelled_by(id);
                    let named = l.row.trim().parse().ok().and_then(|r| p.task_at_row(r)).and_then(|t| p.task(t).ok());
                    let name = named.map_or(tl!("No task has this ID"), |t| t.name.as_str());
                    ui.scope(|ui| {
                        ui.set_max_width(150.0);
                        ui.add(egui::Label::new(RichText::new(name).color(dim)).truncate());
                    });
                    let shown = KINDS.get(l.kind).map_or("", |k| k.1);
                    let combo = egui::ComboBox::from_id_salt(("link kind", i)).selected_text(tl!(shown)).width(150.0).show_ui(ui, |ui| {
                        for (k, (_, label, _)) in KINDS.iter().enumerate() {
                            ui.selectable_value(&mut l.kind, k, tl!(*label));
                        }
                    });
                    combo.response.labelled_by(kind);
                    ui.add(boxed(&mut l.lag, 64.0)).labelled_by(lag);
                    if ui.button(tl!("Remove")).clicked() {
                        gone = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = gone {
            self.links.remove(i);
        }
        if ui.button(tl!("Add Predecessor")).clicked() {
            self.links.push(LinkRow::default());
        }
        ui.label(RichText::new(tl!("A lag is a time such as 2d or 4h, a share such as 50%, or, below none, a lead: -1d")).color(dim));
    }

    pub(crate) fn resources(&mut self, ui: &mut Ui, p: &Project, costs: impl Fn(ResourceId) -> String, dim: Colour) {
        let mut gone = None;
        egui::ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
            egui::Grid::new("task_information_crew").num_columns(4).spacing([12.0, 6.0]).show(ui, |ui| {
                let heads = ["Resource Name", "Units", "Cost"].map(|h| ui.label(RichText::new(tl!(h)).strong()).id);
                let [_, units, _] = heads;
                ui.end_row();
                for (i, (id, text)) in self.crew.iter_mut().enumerate() {
                    ui.label(p.resource(*id).map_or("", |r| r.name.as_str()));
                    let hint = assign::default_hint(p, *id);
                    ui.add(boxed(text, 110.0).hint_text(hint)).labelled_by(units);
                    ui.label(costs(*id));
                    if ui.button(tl!("Remove")).clicked() {
                        gone = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = gone {
            self.crew.remove(i);
        }
        let free: Vec<(ResourceId, &str)> =
            p.resources.iter().filter(|r| !self.crew.iter().any(|(id, _)| *id == r.id)).map(|r| (r.id, r.name.as_str())).collect();
        ui.add_enabled_ui(!free.is_empty(), |ui| {
            ui.menu_button(tl!("Add Resource"), |ui| {
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for (id, name) in &free {
                        if ui.button(*name).clicked() {
                            self.crew.push((*id, String::new()));
                            ui.close();
                        }
                    }
                });
            });
        });
        ui.label(RichText::new(tl!("Units: a share of someone's time (50%), an amount of a material, or a cost resource's cost")).color(dim));
    }

    pub(crate) fn advanced(&mut self, ui: &mut Ui, summary: bool) {
        egui::Grid::new("task_information_planned").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            let l = ui.label(tl!("Constraint type"));
            let combo =
                egui::ComboBox::from_id_salt("constraint").selected_text(tl!(constraint_name(self.constraint))).width(200.0).show_ui(ui, |ui| {
                    for code in Constraint::CODES {
                        ui.selectable_value(&mut self.constraint, code, tl!(constraint_name(code)));
                    }
                });
            combo.response.labelled_by(l.id);
            ui.end_row();
            let l = ui.label(tl!("Constraint date"));
            let dated = !dateless(self.constraint);
            ui.add_enabled(dated, egui::TextEdit::singleline(&mut self.date).desired_width(120.0)).labelled_by(l.id);
            ui.end_row();
            let l = ui.label(tl!("Deadline"));
            ui.add(egui::TextEdit::singleline(&mut self.deadline).desired_width(120.0)).labelled_by(l.id);
            ui.end_row();
            let l = ui.label(tl!("Task type"));
            ui.add_enabled_ui(!summary, |ui| {
                let combo = egui::ComboBox::from_id_salt("task_type").selected_text(tl!(self.kind.name())).width(200.0).show_ui(ui, |ui| {
                    for name in TaskType::NAMES {
                        if let Ok(kind) = TaskType::from_name(name) {
                            ui.selectable_value(&mut self.kind, kind, tl!(name));
                        }
                    }
                });
                combo.response.labelled_by(l.id);
            });
            ui.end_row();
        });
        let fixed_work = self.kind == TaskType::FixedWork;
        let mut on = self.effort_driven || fixed_work;
        let r = ui.add_enabled(!summary && !fixed_work, egui::Checkbox::new(&mut on, tl!("Effort driven")));
        if r.on_hover_text(tl!("Adding people shares the same work among more of them")).changed() {
            self.effort_driven = on;
        }
    }

    /// The Predecessors cell these rows are, a row with no ID left out.
    fn links_text(&self) -> String {
        let one = |l: &LinkRow| {
            let kind = KINDS.get(l.kind).map_or("FS", |k| k.2);
            let lag = l.lag.trim();
            let sign = if lag.is_empty() || lag.starts_with(['+', '-']) { "" } else { "+" };
            format!("{}{}{sign}{lag}", l.row.trim(), kind)
        };
        let rows = self.links.iter().filter(|l| !l.row.trim().is_empty() || !l.lag.trim().is_empty());
        rows.map(one).collect::<Vec<_>>().join(",")
    }
}

impl App {
    /// Runs a command for each of these that isn't as the task has it. The first refused stops them:
    /// the status bar says why.
    pub(crate) fn plan_task(&mut self, id: TaskId, new: &Planned) {
        let Some(now) = Planned::of(&self.session.project, id) else { return };
        let n = id.0;
        if new.manual != now.manual && !self.run("task.setMode", json!({"ids": [n], "manual": new.manual})) {
            return;
        }
        if new.on_timeline != now.on_timeline && !self.run("task.setOnTimeline", json!({"ids": [n], "show": new.on_timeline})) {
            return;
        }
        if new.links != now.links {
            self.commit(id, Field::Preds, new.links_text());
            if !self.status.is_empty() {
                return;
            }
        }
        let date = |typed: &str| dates::typed(typed.trim());
        if (new.constraint, &new.date) != (now.constraint, &now.date) && !(dateless(new.constraint) && new.constraint == now.constraint) {
            let mut params = json!({"id": n, "type": new.constraint});
            if !dateless(new.constraint) {
                params["date"] = json!(date(&new.date));
            }
            if !self.run("task.setConstraint", params) {
                return;
            }
        }
        if new.deadline != now.deadline {
            let params = if new.deadline.trim().is_empty() { json!({"id": n}) } else { json!({"id": n, "date": date(&new.deadline)}) };
            if !self.run("task.setDeadline", params) {
                return;
            }
        }
        // Fixed Work is effort driven whatever the box says.
        let effort = new.effort_driven || new.kind == TaskType::FixedWork;
        if (new.kind, effort) != (now.kind, now.effort_driven)
            && !self.run("task.setType", json!({"id": n, "type": new.kind.name(), "effortDriven": effort}))
        {
            return;
        }
        for (r, _) in now.crew.iter().filter(|(r, _)| !new.crew.iter().any(|(x, _)| x == r)) {
            if !self.run("assignment.remove", json!({"task": n, "resource": r.0})) {
                return;
            }
        }
        for (r, units) in &new.crew {
            let units = units.trim();
            let mut params = json!({"task": n, "resource": r.0});
            if !units.is_empty() {
                params["units"] = json!(units);
            }
            let done = match now.crew.iter().find(|(x, _)| x == r) {
                None => self.run("assignment.add", params),
                Some((_, had)) if had != units && !units.is_empty() => self.run("assignment.setUnits", params),
                Some(_) => true,
            };
            if !done {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use projectcraft_engine::model::DurationUnit;

    fn planned(a: &App, id: u32) -> Planned {
        Planned::of(&a.session.project, TaskId(id)).unwrap()
    }

    #[test]
    fn nothing_changed_runs_nothing() {
        let mut a = App::new(projectcraft_engine::sample(), None);
        for id in 1..=8 {
            let now = planned(&a, id);
            a.plan_task(TaskId(id), &now);
        }
        assert!(!a.session.can_undo() && a.status.is_empty(), "{}", a.status);
    }

    #[test]
    fn every_field_runs_its_command() {
        let mut a = App::new(projectcraft_engine::sample(), None);
        let id = TaskId(5);
        let mut to = planned(&a, 5);
        to.links = vec![
            LinkRow { row: "3".into(), kind: 1, lag: "2d".into() },
            LinkRow { row: "2".into(), kind: 0, lag: "-4h".into() },
            LinkRow { row: "1".into(), kind: 0, lag: "50%".into() },
            LinkRow::default(),
        ];
        (to.constraint, to.date, to.deadline) = ("MSO", "2026-12-07 13:00".into(), "2026-12-24".into());
        (to.kind, to.effort_driven, to.on_timeline) = (TaskType::FixedDuration, true, true);
        let crew = a.session.project.resources.iter().map(|r| r.id).take(2).collect::<Vec<_>>();
        to.crew = crew.iter().zip(["50%", ""]).map(|(r, u)| (*r, u.to_owned())).collect();
        a.plan_task(id, &to);
        assert_eq!(a.status, "");
        let t = a.session.project.task(id).unwrap();
        let links: Vec<_> = t.preds.iter().map(|l| (l.pred.0, l.kind, l.lag, l.lag_unit)).collect();
        let want =
            [(3, LinkKind::SS, 960, DurationUnit::Days), (2, LinkKind::FS, -240, DurationUnit::Hours), (1, LinkKind::FS, 500, DurationUnit::Percent)];
        assert_eq!(links, want);
        assert_eq!((t.constraint.code(), t.deadline.map(|d| d.to_string())), ("MSO", Some("2026-12-24".into())));
        assert_eq!((t.constraint.at().unwrap().to_string(), planned(&a, 5).date), ("2026-12-07T13:00".into(), "2026-12-07 13:00".into()));
        assert_eq!((t.task_type, t.effort_driven, t.details.on_timeline), (TaskType::FixedDuration, true, true));
        let mut have: Vec<ResourceId> = a.session.project.assignments_of(id).map(|x| x.resource).collect();
        have.sort_unstable();
        assert_eq!(have, crew);
        // Every kind of constraint can be chosen, and all of it taken away again.
        for code in Constraint::CODES {
            let mut to = planned(&a, 5);
            (to.constraint, to.date) = (code, "2026-12-08".into());
            a.plan_task(id, &to);
            assert_eq!((a.session.project.task(id).unwrap().constraint.code(), a.status.as_str()), (code, ""));
        }
        let mut to = planned(&a, 5);
        (to.links, to.crew, to.manual) = (Vec::new(), Vec::new(), true);
        to.deadline.clear();
        a.plan_task(id, &to);
        let t = a.session.project.task(id).unwrap();
        assert!(t.preds.is_empty() && t.deadline.is_none() && t.manual.is_some());
        assert_eq!(a.session.project.assignments_of(id).count(), 0);
        // What can't be is said, and nothing after it runs.
        let mut to = planned(&a, 5);
        to.links = vec![LinkRow { row: "99".into(), ..Default::default() }];
        to.constraint = "ALAP";
        let before = a.session.project.clone();
        a.plan_task(id, &to);
        assert!(!a.status.is_empty() && a.session.project == before);
    }

    #[test]
    fn the_dialog_has_a_tab_for_each() {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 720.0))
            .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.run_steps(3);
        let click = |h: &mut Harness<App>, label: &str| {
            h.get_by_role_and_label(egui::accesskit::Role::Button, label).click();
            h.run_steps(3);
        };
        h.state_mut().sel.select_only(TaskId(5));
        h.state_mut().open_task_information();
        h.run_steps(3);
        click(&mut h, "Predecessors");
        assert_eq!(h.get_all_by_label("Survey the new floor").count(), 2, "in the sheet, and beside its ID");
        click(&mut h, "Remove");
        click(&mut h, "Resources");
        click(&mut h, "Add Resource");
        click(&mut h, "Priya Shah");
        click(&mut h, "Advanced");
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Constraint type").click();
        h.run_steps(3);
        click(&mut h, "As Late As Possible");
        // The dialog fits the smallest usual window.
        let ok = h.get_by_role_and_label(egui::accesskit::Role::Button, "OK").rect();
        assert!(ok.bottom() < 720.0, "{ok:?}");
        click(&mut h, "OK");
        let a = h.state();
        let t = a.session.project.task(TaskId(5)).unwrap();
        assert_eq!((t.preds.len(), t.constraint.code(), a.info.is_none()), (0, "ALAP", true), "{}", a.status);
        assert_eq!(a.session.project.assignments_of(TaskId(5)).count(), 2);
    }
}
