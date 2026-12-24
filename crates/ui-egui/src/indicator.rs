//! Graphical indicators: the marks beside a custom field's values, and the dialog that chooses
//! them, over Project ▸ Custom Fields….

use egui::{Pos2, RichText, Sense, Shape, Stroke, Vec2};
use projectcraft_engine::model::{Compare, CustomField, FieldTable, Indicator, MAX_INDICATORS, Mark, MarkColour, Project};
use serde_json::json;

use crate::App;
use crate::theme::Tokens;

/// The room a mark takes beside a value.
pub(crate) const MARK_W: f32 = 18.0;

pub(crate) fn fill(t: &Tokens, colour: MarkColour) -> crate::theme::Colour {
    match colour {
        MarkColour::Red => t.bar_critical,
        MarkColour::Amber => t.warning,
        MarkColour::Green => t.deadline,
        MarkColour::Blue => t.bar,
        MarkColour::Grey => t.bar_baseline,
    }
}

/// Draws a mark, named for a screen reader and on hover.
pub(crate) fn mark(ui: &mut egui::Ui, mark: Mark, colour: MarkColour) {
    let height = ui.spacing().interact_size.y;
    let (rect, r) = ui.allocate_exact_size(Vec2::new(MARK_W, height), Sense::hover());
    let name = format!("{} {}", tl!(colour.name()), tl!(mark.name()));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
    r.on_hover_text(name);
    let t = Tokens::get(ui.ctx());
    let fill = fill(&t, colour);
    let at = |x: f32, y: f32| -> Pos2 { rect.center() + Vec2::new(x - 1.0, y) };
    let p = ui.painter();
    let polygon = |points: Vec<Pos2>| {
        p.add(Shape::convex_polygon(points, fill, Stroke::NONE));
    };
    let line = |points: Vec<Pos2>| {
        p.add(Shape::line(points, Stroke::new(2.0, fill)));
    };
    match mark {
        Mark::Circle => {
            p.circle_filled(at(0.0, 0.0), 5.0, fill);
        }
        Mark::Square => polygon(vec![at(-4.5, -4.5), at(4.5, -4.5), at(4.5, 4.5), at(-4.5, 4.5)]),
        Mark::Diamond => polygon(vec![at(0.0, -6.0), at(6.0, 0.0), at(0.0, 6.0), at(-6.0, 0.0)]),
        Mark::Up => polygon(vec![at(0.0, -5.0), at(5.5, 4.5), at(-5.5, 4.5)]),
        Mark::Down => polygon(vec![at(-5.5, -4.5), at(5.5, -4.5), at(0.0, 5.0)]),
        Mark::Flag => {
            line(vec![at(-4.0, -6.0), at(-4.0, 6.0)]);
            polygon(vec![at(-3.0, -6.0), at(5.5, -2.5), at(-3.0, 1.0)]);
        }
        Mark::Tick => line(vec![at(-5.0, 0.5), at(-1.5, 4.0), at(5.0, -4.0)]),
        Mark::Cross => {
            line(vec![at(-4.0, -4.0), at(4.0, 4.0)]);
            line(vec![at(4.0, -4.0), at(-4.0, 4.0)]);
        }
    }
}

pub(crate) struct MarkForm {
    table: FieldTable,
    field: CustomField,
    list: Vec<Indicator>,
    /// Summary tasks' own, while they have any, and whether those are the ones shown.
    summaries: Option<Vec<Indicator>>,
    of_summaries: bool,
}

impl MarkForm {
    pub fn new(p: &Project, table: FieldTable, field: CustomField) -> MarkForm {
        let s = p.fields(table).get(&field).cloned().unwrap_or_default();
        MarkForm { table, field, list: s.indicators, summaries: s.summary_indicators, of_summaries: false }
    }
}

/// A drop-down of names, for test `row`; its first word names it for a screen reader.
fn choose<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    (what, row): (&str, usize),
    value: &mut T,
    all: &[T],
    text: impl Fn(T) -> &'static str,
    width: f32,
) {
    let shown = tl!(text(*value));
    let r = egui::ComboBox::from_id_salt((what, row)).width(width).height(300.0).selected_text(shown).show_ui(ui, |ui| {
        for x in all {
            ui.selectable_value(value, *x, tl!(text(*x)));
        }
    });
    let label = format!("{} {}: {shown}", tl!(what), row.saturating_add(1));
    r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &label));
}

impl App {
    /// The marks being chosen, until OK or Cancel.
    pub(crate) fn marks_dialog(&mut self, ctx: &egui::Context, mut form: MarkForm) -> Option<MarkForm> {
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel, mut remove) = (false, false, None);
        let modal = egui::Modal::new(egui::Id::unique("marks_dialog")).show(ctx, |ui| {
            ui.set_width(660.0);
            ui.heading(tl!("Graphical Indicators"));
            ui.label(RichText::new(self.session.project.field_name(form.table, form.field)).strong());
            ui.label(
                RichText::new(tl!(
                    "A value gets the mark of the first test it passes; leave a value empty for one with none, and type a range as 10; 20"
                ))
                .color(t.text_dim),
            );
            ui.add_space(6.0);
            if form.table == FieldTable::Task {
                let mut own = form.summaries.is_some();
                if ui.checkbox(&mut own, tl!("Summary tasks have tests of their own")).changed() {
                    // The same to begin with.
                    form.summaries = own.then(|| form.list.clone());
                    form.of_summaries = own;
                }
                if own {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut form.of_summaries, false, tl!("Other tasks"));
                        ui.radio_value(&mut form.of_summaries, true, tl!("Summary tasks"));
                    });
                }
                ui.add_space(6.0);
            }
            let list = form.summaries.as_mut().filter(|_| form.of_summaries).unwrap_or(&mut form.list);
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                egui::Grid::new("marks").num_columns(6).spacing([8.0, 6.0]).show(ui, |ui| {
                    for (i, x) in list.iter_mut().enumerate() {
                        choose(ui, ("Test", i), &mut x.compare, &Compare::ALL, Compare::name, 190.0);
                        crate::field_list::named(ui, &mut x.value, "Value", i, 120.0);
                        choose(ui, ("Mark", i), &mut x.mark, &Mark::ALL, Mark::name, 80.0);
                        choose(ui, ("Colour", i), &mut x.colour, &MarkColour::ALL, MarkColour::name, 70.0);
                        mark(ui, x.mark, x.colour);
                        if ui.button(tl!("Remove")).clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
            });
            if ui.add_enabled(list.len() < MAX_INDICATORS, egui::Button::new(tl!("Add Test"))).clicked() {
                list.push(Indicator { compare: Compare::Equals, value: String::new(), mark: Mark::Circle, colour: MarkColour::Green });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.button(tl!("OK")).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        let list = form.summaries.as_mut().filter(|_| form.of_summaries).unwrap_or(&mut form.list);
        if let Some(i) = remove.filter(|i| *i < list.len()) {
            list.remove(i);
        }
        if cancel || modal.should_close() {
            self.status.clear();
            return None;
        }
        let test = |x: &Indicator| json!({"test": x.compare.name(), "value": x.value, "mark": x.mark.name(), "colour": x.colour.name()});
        let all = |l: &Vec<Indicator>| l.iter().map(test).collect::<Vec<_>>();
        let mut params = json!({"table": crate::custom_fields::whose(form.table), "field": form.field.name(), "tests": all(&form.list)});
        if let Some(l) = &form.summaries {
            params["summaryTests"] = json!(all(l));
        }
        if ok && self.run("project.setFieldIndicators", params) { None } else { Some(form) }
    }
}
