//! Changing the plan where it is drawn: bars dragged on the Gantt Chart, the menu of the tasks
//! right-clicked, and under the last task the empty row a new one is typed into or drawn on. Each is a command, as from the ribbon.

use std::collections::HashMap;

use egui::{CursorIcon, Key, Pos2, Rect, Sense, Stroke, Vec2};
use projectcraft_engine::model::{Align, Calendar, Moment, TaskId, duration_text, parse_duration};
use projectcraft_engine::time::Date;
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, Bar, Chart, Ends, Field, ID_W, IND_W, ROW_H, RowBar, dates, gantt_bar, i18n, timescale};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    /// Its middle: along for its dates, on to another bar to link them.
    Whole,
    /// Its right end, for its duration.
    Finish,
    /// The end of its progress, for its % complete.
    Progress,
}

/// A bar being dragged, and how far it has come.
pub(crate) struct Pull {
    task: TaskId,
    part: Part,
    /// Where it was pressed: a drag is only known for one some points later.
    from: Pos2,
    by: Vec2,
    dropped: bool,
}

/// How near its end a bar is held by it.
const GRIP: f32 = 5.0;

/// What dropping a bar now would do: the command, it in words, and where the bar would be.
#[derive(Default)]
struct Outcome {
    bar: Option<(f32, f32)>,
    says: String,
    run: Option<(&'static str, serde_json::Value)>,
}

fn part_at(e: Ends, shape: Bar, x: f32) -> Part {
    // A short bar is all middle, so it can be moved at any zoom.
    if shape != Bar::Task || e.x1 - e.x0 < 3.0 * GRIP {
        Part::Whole
    } else if x > e.x1 {
        Part::Finish
    } else if (x - e.done).abs() < GRIP {
        // Before the end inside the bar: one all done has both there.
        Part::Progress
    } else if x > e.x1 - GRIP {
        Part::Finish
    } else {
        Part::Whole
    }
}

/// `d`, or the nearest working day `step` days at a time from it.
fn workday(calendar: &Calendar, d: Date, step: i64) -> Date {
    let near = (0..366).filter_map(|k| d.add_days(k * step)).find(|d| calendar.is_workday(*d));
    near.unwrap_or(d)
}

fn moment(chart: &Chart, m: Moment) -> f32 {
    timescale::moment_x(chart.scale, chart.calendar, m)
}

impl App {
    /// A task's bar, to click, right-click and drag. A summary's is its subtasks', so only clicked.
    pub(crate) fn hold_bar(&mut self, ui: &egui::Ui, id: TaskId, e: Ends, shape: Bar) {
        let half = if shape == Bar::Milestone { ROW_H * 0.3 } else { 0.0 };
        // Past its end too, where its finish is held.
        let past = if shape == Bar::Task { GRIP } else { half };
        let bar = Rect::from_x_y_ranges(e.x0 - half..=e.x1.max(e.x0 + 4.0) + past, e.y - ROW_H * 0.35..=e.y + ROW_H * 0.35);
        if !ui.is_rect_visible(bar) {
            // Dragged, and scrolled out of view: it can still be let go.
            if let Some(pull) = self.bar_pull.as_mut().filter(|p| p.task == id) {
                pull.by = ui.input(|i| i.pointer.latest_pos()).map_or(pull.by, |at| at - pull.from);
                pull.dropped = ui.input(|i| i.pointer.primary_released());
            }
            return;
        }
        let Ok(task) = self.session.project.task(id) else { return };
        let fixed = shape == Bar::Summary || task.is_external();
        let r = ui.interact(bar, ui.scope_id().with(("bar", id.0)), if fixed { Sense::click() } else { Sense::click_and_drag() });
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, i18n::fmt(tl!("Bar of {task}"), &[("task", &task.name)])));
        if r.hovered() && self.bar_pull.is_none() {
            let part = r.hover_pos().map_or(Part::Whole, |at| part_at(e, shape, at.x));
            ui.ctx().set_cursor_icon(match part {
                _ if fixed => CursorIcon::Default,
                Part::Whole => CursorIcon::Grab,
                Part::Finish => CursorIcon::ResizeEast,
                Part::Progress => CursorIcon::ResizeColumn,
            });
            if let Some(d) = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id)) {
                let text = format!("{}\n{}\n{}%", task.name, dates::span(d.start, d.finish), d.percent_complete);
                r.clone().on_hover_text(text);
            }
        }
        self.take_click(ui, &r, id, None);
        if r.double_clicked() {
            self.sel.select_only(id);
            self.open_task_information();
        }
        if r.drag_started()
            && let Some(from) = ui.input(|i| i.pointer.press_origin())
        {
            self.sel.select_only(id);
            self.bar_pull = Some(Pull { task: id, part: part_at(e, shape, from.x), from, by: Vec2::ZERO, dropped: false });
        }
        if let Some(pull) = self.bar_pull.as_mut().filter(|p| p.task == id) {
            pull.by = ui.input(|i| i.pointer.latest_pos()).map_or(pull.by, |at| at - pull.from);
            pull.dropped = r.drag_stopped();
        }
    }

    /// Shows what the dragged bar would do, and does it when it is let go. Escape lets it go as it was.
    pub(crate) fn pull_bar(&mut self, ui: &egui::Ui, chart: &Chart, ends: &HashMap<TaskId, Ends>) {
        let Some(pull) = self.bar_pull.take() else { return };
        let Some(e) = ends.get(&pull.task).copied() else { return };
        if ui.input(|i| i.key_pressed(Key::Escape)) || (!pull.dropped && !ui.input(|i| i.pointer.any_down())) {
            return;
        }
        let t = Tokens::get(ui.ctx());
        let line = Stroke::new(1.5, t.accent);
        let days = (pull.by.x / chart.scale.day_w).round();
        let band = e.y - ROW_H * 0.3..=e.y + ROW_H * 0.3;
        let linking = pull.part == Part::Whole && pull.by.y.abs() > ROW_H * 0.75;
        let outcome = if linking {
            let at = ui.input(|i| i.pointer.latest_pos()).unwrap_or(Pos2::new(e.x1, e.y + pull.by.y));
            let on = |o: &Ends| (at.y - o.y).abs() < ROW_H / 2.0 && (o.x0 - 8.0..=o.x1 + 8.0).contains(&at.x);
            // The first by ID, were two ever under it.
            let to = ends.iter().filter(|(id, o)| **id != pull.task && on(o)).min_by_key(|(id, _)| **id);
            ui.painter().line_segment([Pos2::new(e.x1, e.y), at], line);
            if let Some((_, o)) = to {
                let bar = Rect::from_x_y_ranges(o.x0..=o.x1.max(o.x0 + 4.0), o.y - ROW_H * 0.4..=o.y + ROW_H * 0.4);
                ui.painter().rect_stroke(bar, 3.0, line, egui::StrokeKind::Outside);
            }
            self.linked(pull.task, to.map(|(id, _)| *id))
        } else {
            let outcome = match pull.part {
                Part::Whole => self.moved(pull.task, chart, e, days as i64),
                Part::Finish => self.stretched(pull.task, chart, e, days as i64),
                Part::Progress => self.done_to(pull.task, chart, e, (e.done + pull.by.x).clamp(e.x0, e.x1)),
            };
            if let Some((from, to)) = outcome.bar {
                ui.painter().rect_stroke(Rect::from_x_y_ranges(from..=to.max(from + 2.0), band), 2.0, line, egui::StrokeKind::Outside);
            }
            outcome
        };
        if !pull.dropped {
            egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.scope_id().with("pull"), egui::PopupAnchor::Pointer)
                .show(|ui| ui.label(&outcome.says));
            self.bar_pull = Some(pull);
        } else if let Some((cmd, params)) = outcome.run {
            self.run(cmd, params);
        }
    }

    fn linked(&self, from: TaskId, to: Option<TaskId>) -> Outcome {
        let name = |id: TaskId| self.session.project.task(id).map_or("", |t| t.name.as_str());
        match to {
            Some(to) => Outcome {
                says: i18n::fmt(tl!("{task} starts when {before} finishes"), &[("task", name(to)), ("before", name(from))]),
                run: Some(("task.link", json!({"ids": [from.0, to.0]}))),
                bar: None,
            },
            None => Outcome { says: tl!("Drop on another task's bar to link them").to_owned(), ..Default::default() },
        }
    }

    fn moved(&self, id: TaskId, chart: &Chart, e: Ends, days: i64) -> Outcome {
        let calendar = chart.calendar;
        let Some(d) = self.session.schedule.as_ref().ok().and_then(|s| s.tasks.get(&id)) else { return Outcome::default() };
        let Some(to) = d.start.add_days(days) else { return Outcome::default() };
        // The command counts working days; one dropped on a day off goes to the next working day.
        let worked = |from: Date, n: i64| (0..n).filter_map(|k| from.add_days(k)).filter(|d| calendar.is_workday(*d)).count() as i64;
        let n = if days < 0 { -worked(to, -days) } else { worked(d.start, days) };
        let lands = workday(calendar, to, 1);
        // As many working days on from there as it has now.
        let mut finish = lands;
        for _ in 0..worked(d.start, d.finish.days_since(d.start).min(3_660)) {
            finish = finish.add_days(1).map_or(finish, |next| workday(calendar, next, 1));
        }
        let by = |from: Date, to: Date| chart.scale.x(to) - chart.scale.x(from);
        Outcome {
            says: i18n::fmt(tl!("Start: {date}"), &[("date", &dates::show(lands))]),
            run: (n != 0).then(|| ("task.shift", json!({"ids": [id.0], "days": n}))),
            bar: Some((e.x0 + by(d.start, lands), e.x1 + by(d.finish, finish))),
        }
    }

    fn stretched(&self, id: TaskId, chart: &Chart, e: Ends, days: i64) -> Outcome {
        let p = &self.session.project;
        let (Ok(s), Ok(t)) = (&self.session.schedule, p.task(id)) else { return Outcome::default() };
        let Some(d) = s.tasks.get(&id) else { return Outcome::default() };
        let Some(to) = d.finish.add_days(days).map(|to| to.max(d.start)) else { return Outcome::default() };
        // Elapsed time runs through days off, and can end on one.
        let to = if t.duration_unit.is_elapsed() { to } else { workday(chart.calendar, to, -1).max(d.start) };
        let bar = Some((e.x0, if days == 0 { e.x1 } else { e.x0 - moment(chart, d.start_at) + chart.scale.x(to) + chart.scale.day_w }));
        match p.duration_to(id, to, s) {
            Ok(n) => {
                let mut text = duration_text(n, t.duration_unit, &p.options);
                let says = i18n::fmt(tl!("Finish: {date}, duration {duration}"), &[("date", &dates::show(to)), ("duration", &text)]);
                // 2⅔ days, shown as 2.67, would end a minute into the next: in minutes it is exact.
                if parse_duration(&text, &p.options) != Ok((n, t.duration_unit)) {
                    text = format!("{n}{}", if t.duration_unit.is_elapsed() { "em" } else { "m" });
                }
                // One held only by its finish would start earlier instead.
                let run = if t.manual.is_some_and(|m| m.start.is_none()) {
                    let start = format!("{} {:02}:{:02}", d.start_at.date, d.start_at.minute / 60, d.start_at.minute % 60);
                    ("task.setDates", json!({"id": id.0, "start": start, "finish": to.to_string()}))
                } else {
                    ("task.setDuration", json!({"id": id.0, "duration": text}))
                };
                Outcome { says, run: (days != 0).then_some(run), bar }
            }
            Err(e) => Outcome { says: e.to_string(), run: None, bar },
        }
    }

    /// Progress to `x` on the chart.
    fn done_to(&self, id: TaskId, chart: &Chart, e: Ends, x: f32) -> Outcome {
        let Ok(s) = &self.session.schedule else { return Outcome::default() };
        let Some(d) = s.tasks.get(&id) else { return Outcome::default() };
        // Where the bar starts on the screen is where it starts on the chart.
        let on = moment(chart, d.start_at) + x - e.x0;
        let Some(day) = chart.scale.date_at(on) else { return Outcome::default() };
        let at = chart.calendar.moment_in(day, (on - chart.scale.x(day)) / chart.scale.day_w);
        let percent = if x >= e.x1 { 100 } else { self.session.project.percent_at(id, at, s).unwrap_or(0) };
        Outcome {
            says: i18n::fmt(tl!("{percent}% complete"), &[("percent", &percent.to_string())]),
            run: (i64::from(d.percent_complete) != percent).then(|| ("task.setPercent", json!({"ids": [id.0], "percent": percent}))),
            bar: Some((e.x0, x)),
        }
    }

    /// A row's number dragged: the selected rows go with it, or it alone if it isn't one of them.
    pub(crate) fn hold_row(&mut self, r: &egui::Response, id: TaskId) {
        if r.drag_started() {
            if !self.sel.is_selected(id) {
                self.sel.select_only(id);
            }
            self.row_pull = Some(false);
        }
        if r.drag_stopped() && self.row_pull.is_some() {
            self.row_pull = Some(true);
        }
    }

    /// A line where the dragged rows would go, and they go there when let go; Escape leaves them.
    pub(crate) fn pull_rows(&mut self, ui: &egui::Ui, rows: &[(TaskId, Rect)]) {
        let Some(dropped) = self.row_pull.take() else { return };
        let Some(at) = ui.input(|i| i.pointer.latest_pos()) else { return };
        if ui.input(|i| i.key_pressed(Key::Escape)) || (!dropped && !ui.input(|i| i.pointer.any_down())) {
            return;
        }
        let p = &self.session.project;
        if !p.arrangement.sort.is_empty() || !p.arrangement.group.is_empty() {
            self.status = tl!("The rows are sorted or grouped: show them in the plan's own order to move them").to_owned();
            return;
        }
        // Above the first row whose middle is under the pointer; past them all, at the end.
        let to = rows.iter().find(|(_, r)| r.center().y > at.y);
        if !dropped {
            let y = to.map(|(_, r)| r.top()).or(rows.last().map(|(_, r)| r.bottom())).unwrap_or(at.y);
            ui.painter().hline(ui.clip_rect().x_range(), y, Stroke::new(2.0, Tokens::get(ui.ctx()).accent));
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            self.row_pull = Some(false);
            return;
        }
        let ids = self.sel.ids(&self.order());
        // Where they are already, together: nothing, though a new place would take that place's level.
        let held = |(id, _): &(TaskId, Rect)| ids.contains(id);
        let (first, last) = (rows.iter().position(held), rows.iter().rposition(held));
        let together = first.zip(last).is_some_and(|(a, b)| b - a + 1 == ids.len());
        let next = last.and_then(|b| rows.get(b.saturating_add(1)));
        if to.is_some_and(held) || (together && next.map(|n| n.0) == to.map(|t| t.0)) {
            return;
        }
        let mut params = json!({"ids": ids.iter().map(|t| t.0).collect::<Vec<_>>()});
        if let (Some((id, _)), Some(o)) = (to, params.as_object_mut()) {
            o.insert("to".into(), id.0.into());
        }
        self.run("task.move", params);
    }

    /// A right-click: the menu is of the tasks selected, this one alone if it isn't one of them.
    pub(crate) fn ask_menu(&mut self, ui: &egui::Ui, id: TaskId) {
        if let Some((eid, field, text)) = self.editing.take() {
            self.commit(eid, field, text);
        }
        if !self.sel.is_selected(id) {
            self.sel.select_only(id);
        }
        self.row_menu = ui.input(|i| i.pointer.latest_pos());
    }

    /// The selected tasks' menu, where it was asked for.
    pub(crate) fn task_menu(&mut self, ui: &egui::Ui) {
        let id = ui.scope_id().with("task menu");
        let place = id.with("at");
        let asked = self.row_menu.take();
        if let Some(at) = asked {
            ui.data_mut(|d| d.insert_temp(place, at));
        }
        let Some(at) = ui.data(|d| d.get_temp::<Pos2>(place)) else { return };
        egui::Popup::new(id, ui.ctx().clone(), at, ui.layer_id())
            .kind(egui::PopupKind::Menu)
            .style(egui::containers::menu::menu_style)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .open_memory(asked.map(|_| egui::SetOpenCommand::Bool(true)))
            .show(|ui| {
                ui.set_min_width(180.0);
                self.menu_items(ui);
            });
    }

    fn menu_items(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.sel.cursor else { return };
        let ids: Vec<u32> = self.sel.ids(&self.order()).iter().map(|t| t.0).collect();
        let ctx = ui.ctx().clone();
        let item = |ui: &mut egui::Ui, on: bool, label: &str| ui.add_enabled(on, egui::Button::new(label)).clicked();
        if item(ui, true, tl!("Cut")) {
            self.copy_rows(&ctx, true);
        }
        if item(ui, true, tl!("Copy")) {
            self.copy_rows(&ctx, false);
        }
        if item(ui, true, tl!("Paste")) {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        ui.separator();
        if item(ui, true, tl!("Insert Task")) {
            self.insert_row();
        }
        if item(ui, true, tl!("Delete Task")) {
            self.delete_rows();
        }
        ui.separator();
        let (off, manual) = (self.is_inactive(id), self.is_manual(id));
        let timeline = self.session.project.task(id).is_ok_and(|t| t.details.on_timeline);
        let commands = [
            (true, tl!("Indent Task"), "task.indent", json!({"ids": ids})),
            (true, tl!("Outdent Task"), "task.outdent", json!({"ids": ids})),
            (ids.len() > 1, tl!("Link Tasks"), "task.link", json!({"ids": ids})),
            (true, tl!("Unlink Tasks"), "task.unlink", json!({"ids": ids})),
            (true, if manual { tl!("Auto Schedule") } else { tl!("Manually Schedule") }, "task.setMode", json!({"ids": ids, "manual": !manual})),
            (true, if off { tl!("Activate") } else { tl!("Inactivate") }, "task.setActive", json!({"ids": ids, "active": off})),
            (
                true,
                if timeline { tl!("Remove from Timeline") } else { tl!("Add to Timeline") },
                "task.setOnTimeline",
                json!({"ids": ids, "show": !timeline}),
            ),
        ];
        for (on, label, cmd, params) in commands {
            if item(ui, on, label) {
                self.run(cmd, params);
            }
        }
        ui.separator();
        if item(ui, true, tl!("Split Task…")) {
            self.open_split();
        }
        if item(ui, true, tl!("Assign Resources…")) {
            self.open_assign_resources();
        }
        if item(ui, true, tl!("Task Information…")) {
            self.open_task_information();
        }
    }

    /// The row under the last task: a name typed in it is a new task, and Enter goes on to the next.
    pub(crate) fn empty_row(&mut self, ui: &mut egui::Ui, fields: &[Field], looks: &[(f32, Align)], chart: &Chart) {
        for width in [ID_W, IND_W] {
            ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
        }
        let mut add = None;
        for (field, (width, _)) in fields.iter().zip(looks) {
            let size = Vec2::new(*width, ROW_H);
            if *field != Field::Name {
                ui.allocate_exact_size(size, Sense::hover());
                continue;
            }
            let Some(text) = &mut self.adding else {
                let (rect, r) = ui.allocate_exact_size(size, Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Type a new task")));
                if r.hovered() {
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let colour = Tokens::get(ui.ctx()).text_dim;
                    ui.painter().text(rect.left_center() + Vec2::new(4.0, 0.0), egui::Align2::LEFT_CENTER, tl!("Type a new task"), font, colour);
                }
                if r.clicked() {
                    self.adding = Some(String::new());
                    self.focus_editor = true;
                }
                continue;
            };
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(*width).min_size(Vec2::new(*width, 0.0)));
            if std::mem::take(&mut self.focus_editor) {
                r.request_focus();
                r.scroll_to_me(None);
                continue;
            }
            let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
            if enter || escape || !r.has_focus() {
                r.surrender_focus();
                let name = self.adding.take().filter(|n| !escape && !n.trim().is_empty());
                add = name.map(|n| (n, enter));
            }
        }
        let cell = ui.cursor().min;
        gantt_bar(ui, chart, &RowBar::default());
        self.draw_task(ui, chart, cell);
        ui.end_row();
        let Some((name, more)) = add else { return };
        if !self.add_named(&name) {
            // Refused, as in a full plan: still there to be read.
            self.adding = Some(name);
        } else if more {
            self.adding = Some(String::new());
            self.focus_editor = true;
        }
    }

    /// The chart under the last task, from `at` down: a bar drawn along it is a new task.
    fn draw_task(&mut self, ui: &egui::Ui, chart: &Chart, at: Pos2) {
        let area = Rect::from_min_max(at, Pos2::new(at.x + chart.w, f32::INFINITY)).intersect(ui.clip_rect());
        if chart.w <= 0.0 || !area.is_positive() {
            self.drawing = None;
            return;
        }
        let r = ui.interact(area, ui.scope_id().with("draw a task"), Sense::drag());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tl!("Drag to draw a new task")));
        if r.hovered() || r.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        if r.drag_started() {
            self.drawing = ui.input(|i| i.pointer.press_origin()).map(|p| p.x);
        }
        let (Some(from), Some(to)) = (self.drawing, ui.input(|i| i.pointer.latest_pos())) else { return };
        if ui.input(|i| i.key_pressed(Key::Escape)) || !(r.dragged() || r.drag_stopped()) {
            self.drawing = None;
            return;
        }
        let day = |x: f32| chart.scale.date_at((x - at.x).clamp(0.0, chart.w - 1.0));
        let Some((first, last)) = day(from.min(to.x)).zip(day(from.max(to.x))) else { return };
        // Its ends on working days: one drawn on days off alone is the working day after them.
        let start = workday(chart.calendar, first, 1);
        let finish = workday(chart.calendar, last, -1).max(start);
        if r.drag_stopped() {
            self.drawing = None;
            let next = TaskId(self.session.project.next_id.max(1));
            if self.run("task.add", json!({"start": start.to_string(), "finish": finish.to_string()})) && self.session.project.row_of(next).is_some()
            {
                self.sel.select_only(next);
                self.field = Field::Name;
            }
            return;
        }
        let y = at.y + ROW_H / 2.0;
        let bar =
            Rect::from_x_y_ranges(at.x + chart.scale.x(start)..=at.x + chart.scale.x(finish) + chart.scale.day_w, y - ROW_H * 0.3..=y + ROW_H * 0.3);
        ui.painter().rect_stroke(bar, 2.0, Stroke::new(1.5, Tokens::get(ui.ctx()).accent), egui::StrokeKind::Outside);
        let says = i18n::fmt(tl!("New task: {dates}"), &[("dates", &dates::span(start, finish))]);
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.scope_id().with("draw"), egui::PopupAnchor::Pointer).show(|ui| ui.label(says));
    }

    fn add_named(&mut self, name: &str) -> bool {
        self.run("task.add", json!({"name": name.trim()}))
    }

    /// Keeps the name being typed in the empty row: before a save, a close or another view.
    pub(crate) fn settle_added(&mut self) {
        if let Some(name) = self.adding.take().filter(|n| !n.trim().is_empty())
            && !self.add_named(&name)
        {
            self.adding = Some(name);
        }
    }
}
