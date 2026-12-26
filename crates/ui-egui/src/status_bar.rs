//! The status bar's right end, as in Microsoft Project: how new tasks are scheduled, a button for
//! each of the views used most, and the zoom.

use egui::{Button, Ui};
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, View, icons, timescale};

const VIEWS: [(View, &str, icons::Icon); 4] = [
    (View::GanttChart, "Show Gantt Chart", icons::GANTT),
    (View::TaskUsage, "Show Task Usage", icons::USAGE),
    (View::TeamPlanner, "Show Team Planner", icons::TEAM),
    (View::ResourceSheet, "Show Resource Sheet", icons::PEOPLE_SHEET),
];

impl App {
    /// Laid out from the right: in, the slider, out.
    fn zoom_slider(&mut self, ui: &mut Ui) {
        let mut w = self.timescale_w();
        let step = |ui: &mut Ui, on: bool, sign: &str, label: &'static str| {
            let r = ui.add_enabled(on, Button::new(sign).frame_when_inactive(false)).on_hover_text(label);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, label));
            r.clicked()
        };
        if step(ui, w < timescale::MAX_DAY_W, "+", tl!("Widen the Days")) {
            self.zoom(true);
        }
        ui.spacing_mut().slider_width = 90.0;
        // The track, which is hard to see in the fill of a button.
        ui.visuals_mut().widgets.inactive.bg_fill = Tokens::get(ui.ctx()).text_disabled;
        let slider = egui::Slider::new(&mut w, timescale::MIN_DAY_W..=timescale::MAX_DAY_W).logarithmic(true).show_value(false);
        let r = ui.add(slider).on_hover_text(tl!("Zoom"));
        r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(w), tl!("Zoom")));
        if r.changed() {
            self.set_day_w(w);
        }
        if step(ui, w > timescale::MIN_DAY_W, "−", tl!("Narrow the Days")) {
            self.zoom(false);
        }
    }

    /// Laid out from the right.
    pub(crate) fn status_tools(&mut self, ui: &mut Ui) {
        // A narrow window's bar is for what it says; all of this is in the ribbon and Options too.
        if ui.available_width() < 460.0 {
            return;
        }
        if self.view.is_timed() {
            self.zoom_slider(ui);
            ui.separator();
        }
        for (view, label, icon) in VIEWS.into_iter().rev() {
            let r = ui.add(Button::selectable(self.view == view, icons::atom(icon))).on_hover_text(tl!(label));
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.view == view, tl!(label)));
            if r.clicked() {
                self.set_view(view);
            }
        }
        ui.separator();
        let manual = self.session.project.options.manual;
        let name = if manual { tl!("New Tasks: Manually Scheduled") } else { tl!("New Tasks: Auto Scheduled") };
        ui.menu_button(name, |ui| {
            for (to, label) in [
                (false, tl!("Auto Scheduled: links, calendars and constraints set their dates")),
                (true, tl!("Manually Scheduled: they stay at the dates you give them")),
            ] {
                if ui.radio(manual == to, label).clicked() {
                    if manual != to {
                        self.run("project.setOptions", json!({"newTasksManual": to}));
                    }
                    ui.close();
                }
            }
        });
    }
}
