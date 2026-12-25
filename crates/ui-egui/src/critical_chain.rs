//! The critical chain (Project ▸ Critical Chain): turning it on and off, how its buffers are sized,
//! the simulation of when the project may finish, and the Fever Chart view. It only shows and asks:
//! the buffers, zones and readings are the model's.

use egui::{Align2, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use projectcraft_engine::model::{
    BufferKind, ChainSettings, Date, DurationUnit, MAX_RUNS, Outcome, Outline, Simulation, Sizing, Spread, TaskId, Zone, duration_text,
};
use serde_json::json;

use crate::theme::{Colour, Tokens};
use crate::{App, dates, i18n};

/// How the critical chain is set up, as chosen.
pub(crate) struct ChainForm {
    settings: ChainSettings,
    minimum: String,
}

/// The simulation: what it draws, and what it found.
pub(crate) struct SimForm {
    settings: ChainSettings,
    running: Option<Simulation>,
    outcome: Option<Outcome>,
}

/// A zone's fill on the fever chart and its line, or a buffer's bar and its edge.
pub(crate) fn zone_colours(t: &Tokens, zone: Zone) -> (Colour, Colour) {
    match zone {
        Zone::Green => (t.zone_green, t.zone_green_line),
        Zone::Yellow => (t.zone_yellow, t.zone_yellow_line),
        Zone::Red => (t.zone_red, t.zone_red_line),
    }
}

fn percent(ui: &mut egui::Ui, value: &mut u8, range: std::ops::RangeInclusive<u8>, name: &str) {
    let r = ui.add(egui::DragValue::new(value).range(range).suffix("%"));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::SpinButton, true, name));
}

/// The runs of a simulation: how durations fall, how many and from which seed.
fn runs(ui: &mut egui::Ui, s: &mut ChainSettings) {
    let l = ui.label(tl!("Durations fall as"));
    let combo = egui::ComboBox::from_id_salt("chain_spread").width(170.0).selected_text(tl!(s.spread.name()));
    combo.show_ui(ui, |ui| Spread::ALL.map(|v| ui.selectable_value(&mut s.spread, v, tl!(v.name())))).response.labelled_by(l.id);
    ui.end_row();
    let l = ui.label(tl!("Runs"));
    ui.add(egui::DragValue::new(&mut s.runs).range(100..=MAX_RUNS)).labelled_by(l.id);
    ui.end_row();
    let l = ui.label(tl!("Seed"));
    let seed = ui.add(egui::DragValue::new(&mut s.seed).range(0..=u64::from(u32::MAX))).labelled_by(l.id);
    seed.on_hover_text(tl!("The same seed gives the same answer"));
    ui.end_row();
}

impl App {
    /// What is open here is about the plan that was open.
    pub(crate) fn forget_chain(&mut self) {
        (self.chain_form, self.sim_form, self.fever_of) = (None, None, None);
    }

    fn chain_settings(&self) -> ChainSettings {
        self.session.project.chain.as_ref().map(|c| c.settings.clone()).unwrap_or_default()
    }

    /// Turns the critical chain on as it was last set up, or off.
    pub(crate) fn toggle_chain(&mut self) {
        self.commit_editing();
        let on = self.session.project.chain_plan().is_some();
        if self.run(if on { "chain.stop" } else { "chain.start" }, json!({})) {
            self.tell_chain();
        }
    }

    fn tell_chain(&mut self) {
        self.status = self.session.chain_text().lines().next().unwrap_or_default().to_owned();
    }

    pub(crate) fn open_chain_options(&mut self) {
        self.commit_editing();
        let settings = self.chain_settings();
        let minimum = duration_text(settings.minimum, DurationUnit::Days, &self.session.project.options);
        self.chain_form = Some(ChainForm { settings, minimum });
        self.status.clear();
    }

    pub(crate) fn open_simulation(&mut self) {
        self.commit_editing();
        self.sim_form = Some(SimForm { settings: self.chain_settings(), running: None, outcome: None });
        self.status.clear();
    }

    /// Critical Chain Options: runs `chain.start` with all of them, or `chain.stop`.
    pub(crate) fn chain_options(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.chain_form.take() else { return };
        let t = Tokens::get(ctx);
        let on = self.session.project.chain_plan().is_some();
        let (mut start, mut stop, mut close) = (false, false, false);
        let modal = egui::Modal::new(egui::Id::unique("chain_options")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(tl!("Critical Chain Options"));
            let about =
                tl!("Shortens tasks to their focused durations, orders those that share a resource, and puts the time taken out of them in buffers");
            ui.label(RichText::new(about).color(t.text_dim));
            ui.add_space(6.0);
            let s = &mut form.settings;
            egui::Grid::new("chain_options_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                let l = ui.label(tl!("Buffers are sized by"));
                let combo = egui::ComboBox::from_id_salt("chain_sizing").width(170.0).selected_text(tl!(s.sizing.name()));
                combo.show_ui(ui, |ui| Sizing::ALL.map(|v| ui.selectable_value(&mut s.sizing, v, tl!(v.name())))).response.labelled_by(l.id);
                ui.end_row();
                if s.sizing == Sizing::Percent {
                    ui.label(tl!("Share of the chain"));
                    percent(ui, &mut s.percent, 1..=100, tl!("Share of the chain"));
                    ui.end_row();
                }
                if s.sizing == Sizing::MonteCarlo {
                    ui.label(tl!("How sure of the finish"));
                    percent(ui, &mut s.target, 50..=99, tl!("How sure of the finish"));
                    ui.end_row();
                    runs(ui, s);
                }
                ui.label(tl!("Focused duration, if not typed"));
                ui.horizontal(|ui| {
                    percent(ui, &mut s.focus, 1..=100, tl!("Focused duration, if not typed"));
                    ui.label(tl!("of the safe one"));
                });
                ui.end_row();
                let l = ui.label(tl!("Smallest buffer"));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut form.minimum).desired_width(70.0)).labelled_by(l.id);
                    ui.checkbox(&mut s.whole_days, tl!("Round up to whole days"));
                });
                ui.end_row();
                for (name, [from, to]) in [(tl!("Yellow begins at"), &mut s.yellow), (tl!("Red begins at"), &mut s.red)] {
                    ui.label(name);
                    ui.horizontal(|ui| {
                        percent(ui, from, 0..=100, &format!("{name} {}", tl!("used, rising to")));
                        ui.label(tl!("used, rising to"));
                        percent(ui, to, 0..=100, &format!("{name} {}", tl!("as the chain gets done")));
                        ui.label(tl!("as the chain gets done"));
                    });
                    ui.end_row();
                }
            });
            let p = &self.session.project;
            let outline = Outline::of(p);
            let marks: Vec<_> = p
                .tasks
                .iter()
                .enumerate()
                .filter(|(row, t)| !outline.is_summary(*row) && t.chain.buffer.is_none() && t.milestone.unwrap_or(t.duration == 0))
                .map(|(_, t)| (t.id, t.name.as_str()))
                .collect();
            if !marks.is_empty() {
                ui.add_space(4.0);
                ui.label(tl!("Buffers before these milestones, when they are on the critical chain"));
                egui::ScrollArea::vertical().id_salt("chain_milestones").max_height(76.0).show(ui, |ui| {
                    for (id, name) in marks {
                        let mut has = s.milestones.contains(&id);
                        if ui.checkbox(&mut has, name).changed() {
                            if has {
                                s.milestones.insert(id)
                            } else {
                                s.milestones.remove(&id)
                            };
                        }
                    }
                });
            }
            if on {
                ui.separator();
                egui::ScrollArea::vertical().id_salt("chain_text").max_height(120.0).show(ui, |ui| {
                    for line in self.session.chain_text().lines() {
                        ui.label(line);
                    }
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                start = ui.button(if on { tl!("Work Out Again") } else { tl!("Turn On") }).clicked();
                stop = on && ui.button(tl!("Turn Off")).clicked();
                close = ui.button(tl!("Close")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if close || modal.should_close() {
            return;
        }
        if stop && self.run("chain.stop", json!({})) {
            self.tell_chain();
            return;
        }
        if start {
            let s = &form.settings;
            let params = json!({
                "sizing": s.sizing.name(), "percent": s.percent, "target": s.target, "runs": s.runs, "seed": s.seed,
                "distribution": s.spread.name(), "focus": s.focus, "minimum": form.minimum.trim(), "wholeDays": s.whole_days,
                "milestones": s.milestones.iter().filter(|id| self.session.project.task(**id).is_ok()).map(|id| id.0).collect::<Vec<_>>(),
                "yellow": s.yellow, "red": s.red,
            });
            if self.run("chain.start", params) {
                self.tell_chain();
                return;
            }
        }
        self.chain_form = Some(form);
    }

    /// Simulate Finish: some runs a frame, so the window stays live, then how often each day was the finish.
    pub(crate) fn simulation_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.sim_form.take() else { return };
        if let Some(sim) = &mut form.running {
            let p = &self.session.project;
            let size = p.tasks.len().saturating_add(p.assignments.len()).max(1);
            let each = u32::try_from(10_000 / size).unwrap_or(1).clamp(1, 200);
            sim.run(each.min(form.settings.runs.saturating_sub(sim.done().0)));
            let (done, failed) = sim.done();
            if failed {
                self.status = tl!("The plan can't be scheduled with other durations, so it can't be simulated.").to_owned();
                form.running = None;
            } else if done >= form.settings.runs {
                form.outcome = Some(sim.outcome());
                form.running = None;
            }
            ctx.request_repaint();
        }
        let t = Tokens::get(ctx);
        let (mut run, mut close) = (false, false);
        let modal = egui::Modal::new(egui::Id::unique("simulation")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.heading(tl!("Simulate Finish"));
            let about = tl!("Works the plan out many times, each task taking between its focused and its safe duration, with no buffers");
            ui.label(RichText::new(about).color(t.text_dim));
            ui.add_space(6.0);
            ui.add_enabled_ui(form.running.is_none(), |ui| {
                egui::Grid::new("simulation_grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| runs(ui, &mut form.settings));
            });
            ui.add_space(6.0);
            if let Some(o) = &form.outcome {
                let committed = self.session.project.chain_plan().map(|c| c.committed.date);
                histogram(ui, &t, o, committed);
                ui.add_space(4.0);
                egui::ScrollArea::vertical().id_salt("simulation_text").max_height(120.0).show(ui, |ui| {
                    for line in o.text(&self.session.project).lines() {
                        ui.label(line);
                    }
                });
            }
            if let Some(sim) = &form.running {
                ui.add(egui::ProgressBar::new(sim.done().0 as f32 / form.settings.runs.max(1) as f32).show_percentage());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                run = ui.add_enabled(form.running.is_none(), egui::Button::new(tl!("Run"))).clicked();
                close = ui.button(if form.running.is_some() { tl!("Stop") } else { tl!("Close") }).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if close || modal.should_close() {
            return;
        }
        if run {
            self.status.clear();
            match Simulation::new(&self.session.project, &form.settings) {
                Ok(sim) => (form.running, form.outcome) = (Some(sim), None),
                Err(e) => self.status = e.to_string(),
            }
        }
        self.sim_form = Some(form);
    }

    /// The Fever Chart: how much of a buffer is used against how much of its chain is done, on each
    /// status date and now, over the green, yellow and red zones.
    pub(crate) fn fever_chart(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::get(ui.ctx());
        ui.add_space(6.0);
        let p = &self.session.project;
        let stands = self.session.buffers();
        let Some(plan) = p.chain_plan().filter(|_| !stands.is_empty()) else {
            ui.label(RichText::new(tl!("The critical chain is off: turn it on to follow its buffers here.")).color(t.text_dim));
            ui.add_space(4.0);
            if ui.button(tl!("Critical Chain Options…")).clicked() {
                self.open_chain_options();
            }
            return;
        };
        let named = |id: TaskId| p.task(id).map_or("?", |t| t.name.as_str());
        let whole = plan.buffers.iter().find(|b| b.kind == BufferKind::Project).or(plan.buffers.first());
        let Some(shown) = self.fever_of.and_then(|id| p.buffer_of(id)).or(whole) else { return };
        let now: Vec<_> = plan.buffers.iter().filter_map(|b| Some((b, stands.get(&b.task)?))).collect();
        let mut chosen = None;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(270.0);
                ui.label(RichText::new(tl!("Buffers")).strong());
                for (b, s) in &now {
                    let text = i18n::fmt(
                        tl!("{name}\n{zone}: {used}% used, {done}% of the chain done"),
                        &[("name", named(b.task)), ("zone", tl!(s.zone.name())), ("used", &s.used.to_string()), ("done", &s.complete.to_string())],
                    );
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                        let (fill, line) = zone_colours(&t, s.zone);
                        ui.painter().rect(dot.shrink(1.0), 2.0, fill, Stroke::new(1.5, line), egui::StrokeKind::Inside);
                        if ui.selectable_label(b.task == shown.task, text).clicked() {
                            chosen = Some(b.task);
                        }
                    });
                }
                if p.status_date.is_none() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(tl!("Set a status date as work goes on: each leaves a point on the chart.")).color(t.text_dim));
                }
            });
            let mut trail: Vec<(Option<Date>, i64, i64)> = shown.readings.iter().map(|r| (Some(r.date), r.complete, r.used)).collect();
            if let Some((_, s)) = now.iter().find(|(b, _)| b.task == shown.task) {
                trail.retain(|(d, ..)| p.status_date.is_none() || *d != p.status_date);
                trail.push((p.status_date, s.complete, s.used));
            }
            let settings = self.chain_settings();
            zones(ui, &t, named(shown.task), &trail, [settings.yellow, settings.red]);
        });
        if chosen.is_some() {
            self.fever_of = chosen;
        }
    }
}

/// The chart itself: `trail`'s dates, percents of the chain done and of the buffer used.
fn zones(ui: &mut egui::Ui, t: &Tokens, name: &str, trail: &[(Option<Date>, i64, i64)], lines: [[u8; 2]; 2]) {
    let room = ui.clip_rect().right_bottom() - ui.cursor().min;
    let size = Vec2::new((room.x - 24.0).clamp(360.0, 900.0), (room.y - 24.0).clamp(280.0, 560.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let day = |d: Option<Date>| d.map_or_else(|| tl!("Now").to_owned(), dates::show);
    let said = trail.iter().map(|(d, x, y)| format!("{}: {x}%, {y}%", day(*d))).collect::<Vec<_>>().join("; ");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, format!("{name}: {} {said}", tl!("chain done and buffer used"))));
    let plot = Rect::from_min_max(rect.min + Vec2::new(56.0, 30.0), rect.max - Vec2::new(16.0, 44.0));
    // Whole steps of 20, and never past twice the buffer: more is drawn at the top, with its number.
    let highest = trail.iter().map(|p| p.2).max().unwrap_or(0).clamp(0, 200);
    let top = (highest.max(100) + 19) / 20 * 20;
    let at = |x: i64, y: i64| {
        let (x, y) = (x.clamp(0, 100) as f32 / 100.0, y.clamp(0, top) as f32 / top as f32);
        Pos2::new(plot.left() + x * plot.width(), plot.bottom() - y * plot.height())
    };
    let p = ui.painter();
    let [yellow, red] = lines.map(|[a, b]| [i64::from(a), i64::from(b)]);
    for (zone, low, high) in [(Zone::Green, [0, 0], yellow), (Zone::Yellow, yellow, red), (Zone::Red, red, [top, top])] {
        let area = vec![at(0, low[0]), at(0, high[0]), at(100, high[1]), at(100, low[1])];
        p.add(egui::Shape::convex_polygon(area, zone_colours(t, zone).0, Stroke::NONE));
    }
    for (zone, [a, b]) in [(Zone::Yellow, yellow), (Zone::Red, red)] {
        p.line_segment([at(0, a), at(100, b)], Stroke::new(1.0, zone_colours(t, zone).1));
    }
    let (body, small) = (egui::TextStyle::Body.resolve(ui.style()), egui::TextStyle::Small.resolve(ui.style()));
    p.text(Pos2::new(plot.left(), rect.top()), Align2::LEFT_TOP, name, body.clone(), t.text);
    for (zone, y) in [(Zone::Green, 2), (Zone::Yellow, (yellow[0] + red[0]) / 2), (Zone::Red, top - 6)] {
        p.text(at(1, y) + Vec2::new(0.0, -2.0), Align2::LEFT_CENTER, tl!(zone.name()), small.clone(), zone_colours(t, zone).1);
    }
    p.rect_stroke(plot, 0.0, Stroke::new(1.0, t.border_strong), egui::StrokeKind::Outside);
    for n in (0..=top).step_by(20) {
        p.text(at(0, n) - Vec2::new(6.0, 0.0), Align2::RIGHT_CENTER, format!("{n}%"), small.clone(), t.text_dim);
        if n <= 100 {
            p.text(at(n, 0) + Vec2::new(0.0, 4.0), Align2::CENTER_TOP, format!("{n}%"), small.clone(), t.text_dim);
        }
    }
    p.text(Pos2::new(plot.center().x, rect.bottom()), Align2::CENTER_BOTTOM, tl!("Chain done"), body.clone(), t.text);
    p.text(Pos2::new(plot.left() - 6.0, plot.top() - 4.0), Align2::RIGHT_BOTTOM, tl!("Used"), body.clone(), t.text);
    let points: Vec<Pos2> = trail.iter().map(|(_, x, y)| at(*x, *y)).collect();
    p.add(egui::Shape::line(points.clone(), Stroke::new(2.0, t.text)));
    let last = points.len().saturating_sub(1);
    for (i, c) in points.iter().enumerate() {
        p.circle(*c, if i == last { 6.0 } else { 4.0 }, if i == last { t.text } else { t.surface }, Stroke::new(2.0, t.text));
    }
    if let (Some((d, x, y)), Some(c)) = (trail.last(), points.last()) {
        // Inside the chart, whichever edge it is near.
        let right = *x > 70;
        let shift = Vec2::new(if right { -10.0 } else { 10.0 }, if *y > top - 10 { 12.0 } else { -12.0 });
        let align = if right { Align2::RIGHT_CENTER } else { Align2::LEFT_CENTER };
        p.text(*c + shift, align, format!("{}: {y}%", day(*d)), body, t.text);
    }
    let near = |c: Pos2| points.iter().position(|q| q.distance(c) < 9.0).and_then(|i| trail.get(i));
    if let Some((d, x, y)) = ui.ctx().pointer_hover_pos().filter(|c| rect.contains(*c)).and_then(near) {
        let text = i18n::fmt(
            tl!("{date}: {done}% of the chain done, {used}% of the buffer used"),
            &[("date", &day(*d)), ("done", &x.to_string()), ("used", &y.to_string())],
        );
        response.on_hover_text(text);
    }
}

/// How many runs finished in each stretch of days, with the days 50, 80 and 90 of 100 finish by.
fn histogram(ui: &mut egui::Ui, t: &Tokens, o: &Outcome, committed: Option<Date>) {
    let (Some(first), Some(last)) = (o.days.first().map(|d| d.0), o.days.last().map(|d| d.0)) else { return };
    let (first, last) = (committed.map_or(first, |c| c.min(first)), committed.map_or(last, |c| c.max(last)));
    let span = last.days_since(first).max(0) + 1;
    let each = (span + 39) / 40;
    let bins = usize::try_from((span + each - 1) / each).unwrap_or(1).clamp(1, 40);
    let mut counts = vec![0u32; bins];
    for (d, n) in &o.days {
        if let Some(c) = usize::try_from(d.days_since(first) / each).ok().and_then(|i| counts.get_mut(i)) {
            *c = c.saturating_add(*n);
        }
    }
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 170.0), Sense::hover());
    let marks = [("50%", o.finish[0]), ("80%", o.finish[1]), ("90%", o.finish[2])];
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tl!("How many runs finished on each day")));
    let plot = Rect::from_min_max(rect.min + Vec2::new(4.0, 40.0), rect.max - Vec2::new(4.0, 18.0));
    let p = ui.painter();
    let small = egui::TextStyle::Small.resolve(ui.style());
    let tallest = counts.iter().copied().max().unwrap_or(1).max(1);
    let w = plot.width() / bins as f32;
    for (i, n) in counts.iter().enumerate().filter(|(_, n)| **n > 0) {
        let left = plot.left() + i as f32 * w;
        let h = (*n as f32 / tallest as f32 * plot.height()).max(1.0);
        let bar = Rect::from_min_max(Pos2::new(left, plot.bottom() - h), Pos2::new((left + w - 1.0).max(left + 1.0), plot.bottom()));
        p.rect_filled(bar, 0.0, t.bar);
    }
    p.hline(plot.x_range(), plot.bottom(), Stroke::new(1.0, t.border_strong));
    // The end of the day a line stands for.
    let x = |d: Date| plot.left() + (d.days_since(first) as f32 + 1.0) / each as f32 * w;
    let mut taken = [f32::MIN; 3];
    let lines = marks.into_iter().map(|(name, d)| (name, d, t.text)).chain([(tl!("Committed"), committed, t.deadline)]);
    for (name, d, colour) in lines.filter_map(|(n, d, c)| Some((n, d?, c))) {
        let galley = p.layout_no_wrap(name.to_owned(), small.clone(), colour);
        let left = (x(d) - galley.size().x / 2.0).clamp(rect.left(), (rect.right() - galley.size().x).max(rect.left()));
        // The first of the rows above the bars with room for it.
        let row = taken.iter().position(|end| left > *end + 4.0).unwrap_or(0);
        if let Some(end) = taken.get_mut(row) {
            *end = left + galley.size().x;
        }
        let y = rect.top() + 26.0 - row as f32 * 13.0;
        p.vline(x(d), egui::Rangef::new(y + galley.size().y, plot.bottom()), Stroke::new(1.5, colour));
        p.galley(Pos2::new(left, y), galley, colour);
    }
    for (d, align, at) in [(first, Align2::LEFT_BOTTOM, rect.left()), (last, Align2::RIGHT_BOTTOM, rect.right())] {
        p.text(Pos2::new(at, rect.bottom()), align, dates::show(d), small.clone(), t.text_dim);
    }
}

/// A buffer's bar on the Gantt Chart: its zone's colour, striped, so it is never taken for a task.
pub(crate) fn buffer_bar(p: &egui::Painter, t: &Tokens, bar: Rect, zone: Zone) {
    let (fill, line) = zone_colours(t, zone);
    p.rect_filled(bar, 2.0, fill);
    let inside = p.with_clip_rect(bar.intersect(p.clip_rect()));
    let (h, shown) = (bar.height(), bar.intersect(p.clip_rect()));
    // From a stripe left of what is seen, so scrolling never moves them on the bar.
    let mut x = bar.left() + ((shown.left() - bar.left() - h) / 6.0).floor().max(-1.0) * 6.0;
    while x < shown.right() {
        inside.line_segment([Pos2::new(x, bar.bottom()), Pos2::new(x + h, bar.top())], Stroke::new(1.0, line));
        x += 6.0;
    }
    p.rect_stroke(bar, 2.0, Stroke::new(1.0, line), egui::StrokeKind::Inside);
}
