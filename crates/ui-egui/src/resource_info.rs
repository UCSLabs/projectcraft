//! Resource Information. General holds the name and the Resource Sheet's other cells, the contact
//! details, marks and availability, Costs the five cost rate tables and when they are spent, Notes
//! the notes and hyperlink. OK runs what the sheet would for each cell changed, one `resource.set`
//! with the details that were and a `resource.setRates` for each table that was.

use egui::RichText;
use projectcraft_engine::model::{
    AccrueAt, Currency, Date, MAX_AVAILABILITY, MAX_TABLE_RATES, Project, RATE_TABLES, Resource, ResourceDetails, ResourceId, ResourceType,
    UnitsFormat, parse_units_as, units_text_as,
};
use serde_json::{Map, Value, json};

use crate::App;
use crate::resource_sheet::{RField, cell_text, typed};
use crate::theme::Tokens;

pub(crate) struct ResourceInfo {
    resource: ResourceId,
    tab: Tab,
    /// The Resource Sheet's cells it has, as typed.
    cells: Vec<(RField, String)>,
    kind: ResourceType,
    details: ResourceDetails,
    /// A budget resource's amount, as typed.
    budget: String,
    /// The rate table showing, and each table's rows as typed.
    table: usize,
    rates: Vec<Vec<RateText>>,
    /// Each availability period as typed: from, to and units.
    periods: Vec<[String; 3]>,
    custom: crate::custom_fields::FieldRows,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    General,
    Costs,
    Notes,
    Custom,
}

/// The Resource Sheet's cells shown here, in order; one a resource of its type hasn't is left out.
const CELLS: [(RField, &str); 7] = [
    (RField::Name, "Resource name"),
    (RField::Initials, "Initials"),
    (RField::Group, "Group"),
    (RField::Material, "Material label"),
    (RField::MaxUnits, "Max. Units"),
    (RField::BaseCalendar, "Base calendar"),
    (RField::AccrueAt, "Costs accrue"),
];

fn cells_of(p: &Project, r: &Resource) -> Vec<(RField, String)> {
    CELLS.into_iter().filter_map(|(f, _)| Some((f, cell_text(r, f, p)?))).collect()
}

/// One of `names` in place of `now`.
fn choice(ui: &mut egui::Ui, label: &str, now: &mut String, names: &[&str]) {
    let l = ui.label(tl!(label));
    let combo = egui::ComboBox::from_id_salt(("resource", label)).selected_text(now.as_str()).width(150.0).show_ui(ui, |ui| {
        for name in names {
            ui.selectable_value(now, (*name).to_owned(), *name);
        }
    });
    combo.response.labelled_by(l.id);
}

/// A rate row as typed: the date it takes effect (not the first's), then the rates.
#[derive(Clone, Default, PartialEq)]
struct RateText {
    from: String,
    standard: String,
    overtime: String,
    per_use: String,
}

/// Every table of a resource, as text.
fn rate_texts(r: &Resource, c: &Currency) -> Vec<Vec<RateText>> {
    (0u8..)
        .take(RATE_TABLES.len())
        .map(|t| {
            let row = |x: projectcraft_engine::model::RateRow| RateText {
                from: x.from.map(crate::dates::show).unwrap_or_default(),
                standard: c.format(x.standard_rate),
                overtime: c.format(x.overtime_rate),
                per_use: c.format(x.cost_per_use),
            };
            r.rate_table(t).into_iter().map(row).collect()
        })
        .collect()
}

/// An amount typed in a rate table: money, or a change on the rate above (`+10%`, `-20%`).
fn amount(text: &str, above: Option<i64>, c: &Currency) -> Result<i64, String> {
    let t = text.trim();
    if let (Some(above), Some(change)) = (above, t.strip_suffix('%')) {
        let percent: i64 = change.trim().parse().map_err(|_| format!("{t}: type a whole percentage, such as -20%"))?;
        let factor = i128::from(percent).saturating_add(100).max(0);
        let n = projectcraft_engine::model::div_half_even(i128::from(above).saturating_mul(factor), 100);
        return i64::try_from(n).map_err(|_| format!("{t}: too large"));
    }
    if t.is_empty() { Ok(0) } else { c.parse(t).map_err(|e| e.to_string()) }
}

/// A table's rows as `resource.setRates` takes them.
fn rate_params(rows: &[RateText], work: bool, c: &Currency) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut above: Option<[i64; 3]> = None;
    for r in rows {
        let at = |i: usize| above.and_then(|a| a.get(i).copied());
        let overtime = if work { amount(&r.overtime, at(1), c)? } else { 0 };
        let now = [amount(&r.standard, at(0), c)?, overtime, amount(&r.per_use, at(2), c)?];
        let [standard, overtime, per_use] = now;
        let mut v = json!({"standardRate": standard, "overtimeRate": overtime, "costPerUse": per_use});
        if above.is_some() {
            let from: Date =
                crate::dates::read(&r.from).ok_or_else(|| format!("{}: type the effective date as {}", r.from.trim(), crate::dates::hint()))?;
            v["from"] = json!(from.to_string());
        }
        above = Some(now);
        out.push(v);
    }
    Ok(out)
}

/// A resource's availability periods, as text.
fn period_texts(r: &Resource, f: UnitsFormat) -> Vec<[String; 3]> {
    let day = |d: Option<Date>| d.map(crate::dates::show).unwrap_or_default();
    r.availability.iter().map(|a| [day(a.from), day(a.to), units_text_as(a.units, f)]).collect()
}

/// The periods as `resource.setAvailability` takes them; no date is no beginning or no end.
fn period_params(rows: &[[String; 3]], f: UnitsFormat) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for [from, to, units] in rows {
        let u = parse_units_as(units, f).map_err(|e| e.to_string())?;
        let mut v = json!({"units": crate::resource_sheet::percent(u)?});
        for (key, text) in [("from", from.trim()), ("to", to.trim())] {
            if !text.is_empty() {
                let day: Date = crate::dates::read(text).ok_or_else(|| format!("{text}: type the date as {}", crate::dates::hint()))?;
                v[key] = json!(day.to_string());
            }
        }
        out.push(v);
    }
    Ok(out)
}

/// The changed details as `resource.set` parameters.
fn changes(had: &ResourceDetails, now: &ResourceDetails) -> Map<String, Value> {
    let mut m = Map::new();
    let mut put = |changed: bool, k: &str, v: Value| {
        if changed {
            m.insert(k.to_owned(), v);
        }
    };
    put(now.email != had.email, "email", json!(now.email));
    put(now.logon != had.logon, "logon", json!(now.logon));
    put(now.code != had.code, "code", json!(now.code));
    put(now.proposed != had.proposed, "booking", json!(if now.proposed { "Proposed" } else { "Committed" }));
    put(now.generic != had.generic, "generic", json!(now.generic));
    put(now.inactive != had.inactive, "inactive", json!(now.inactive));
    put(now.budget != had.budget, "budget", json!(now.budget));
    put(now.no_leveling != had.no_leveling, "canLevel", json!(!now.no_leveling));
    put(now.notes != had.notes, "notes", json!(now.notes));
    let link = &now.hyperlink;
    put(*link != had.hyperlink, "hyperlink", json!({"address": link.address, "display": link.text, "subAddress": link.sub_address}));
    m
}

impl App {
    /// Opens Resource Information on the Resource Sheet's focused row.
    pub fn open_resource_information(&mut self) {
        let Some(r) = self.resources.sel.cursor.and_then(|id| self.session.project.resource(id).ok()) else { return };
        let rates = rate_texts(r, &self.session.project.currency);
        let periods = period_texts(r, self.session.project.options.units_format);
        let row = self.session.project.resources.iter().position(|x| x.id == r.id).unwrap_or(usize::MAX);
        let custom = crate::custom_fields::FieldRows::of_resource(&self.session.project, self.session.schedule.as_ref().ok(), row);
        self.resource_info = Some(ResourceInfo {
            resource: r.id,
            tab: Tab::General,
            cells: cells_of(&self.session.project, r),
            kind: r.kind,
            details: r.details.clone(),
            budget: self.session.project.budget_text(r),
            table: 0,
            rates,
            periods,
            custom,
        });
        self.status.clear();
    }

    pub(crate) fn resource_information(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.resource_info.take() else { return };
        let Ok(r) = self.session.project.resource(form.resource) else { return };
        let had_budget = self.session.project.budget_text(r);
        let (name, kind, had) = (r.name.clone(), r.kind, r.details.clone());
        let currency = self.session.project.currency.clone();
        let had_cells = cells_of(&self.session.project, r);
        let had_rates = rate_texts(r, &currency);
        let format = self.session.project.options.units_format;
        let had_periods = period_texts(r, format);
        let max_units = units_text_as(self.session.project.max_units(r), format);
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel, mut calendar) = (false, false, false);
        let calendars: Vec<&str> = self.session.project.calendar_names().map(|(_, n)| n).collect();
        let modal = egui::Modal::new(egui::Id::unique("resource_information")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(tl!("Resource Information"));
            ui.label(RichText::new(name.as_str()).strong());
            ui.horizontal(|ui| {
                for (tab, label) in [(Tab::General, "General"), (Tab::Costs, "Costs"), (Tab::Notes, "Notes"), (Tab::Custom, "Custom Fields")] {
                    ui.selectable_value(&mut form.tab, tab, tl!(label));
                }
            });
            ui.separator();
            let d = &mut form.details;
            if form.tab == Tab::Custom {
                form.custom.show(ui, &self.session.project, t.text_dim);
            } else if form.tab == Tab::Costs {
                costs(ui, &mut form.table, &mut form.rates, kind, t.text_dim);
                if let Some((_, now)) = form.cells.iter_mut().find(|(f, _)| *f == RField::AccrueAt) {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| choice(ui, "Costs accrue", now, &AccrueAt::NAMES));
                }
            } else if form.tab == Tab::Notes {
                let label = ui.label(tl!("Notes"));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(&mut d.notes).desired_rows(8).desired_width(f32::INFINITY)).labelled_by(label.id);
                });
                ui.add_space(6.0);
                crate::tracking::link_fields(ui, &mut d.hyperlink, t.text_dim);
            } else {
                egui::Grid::new("resource_information_general").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    for (field, text) in form.cells.iter_mut().filter(|(f, _)| *f != RField::AccrueAt) {
                        let label = CELLS.iter().find(|(f, _)| f == field).map_or("", |c| c.1);
                        if *field == RField::BaseCalendar {
                            choice(ui, label, text, &calendars);
                        } else {
                            let l = ui.label(tl!(label));
                            ui.add(egui::TextEdit::singleline(text).desired_width(230.0)).labelled_by(l.id);
                        }
                        ui.end_row();
                        if *field == RField::Name {
                            let l = ui.label(tl!("Type"));
                            let combo = egui::ComboBox::from_id_salt("resource type").selected_text(tl!(form.kind.name())).show_ui(ui, |ui| {
                                for kind in [ResourceType::Work, ResourceType::Material, ResourceType::Cost] {
                                    ui.selectable_value(&mut form.kind, kind, tl!(kind.name()));
                                }
                            });
                            combo.response.labelled_by(l.id);
                            ui.end_row();
                        }
                    }
                    for (label, text, on) in [
                        ("Email", &mut d.email, kind != ResourceType::Material),
                        ("Logon Account", &mut d.logon, kind == ResourceType::Work),
                        ("Code", &mut d.code, true),
                    ] {
                        let l = ui.label(tl!(label));
                        ui.add_enabled(on, egui::TextEdit::singleline(text).desired_width(230.0)).labelled_by(l.id);
                        ui.end_row();
                    }
                    ui.label(tl!("Booking type"));
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut d.proposed, false, tl!("Committed"));
                        ui.radio_value(&mut d.proposed, true, tl!("Proposed"));
                    });
                    ui.end_row();
                });
                ui.add_space(4.0);
                ui.checkbox(&mut d.generic, tl!("Generic")).on_hover_text(tl!("A role, not a person"));
                ui.horizontal(|ui| {
                    ui.checkbox(&mut d.budget, tl!("Budget")).on_hover_text(tl!("For the whole project, never on a task"));
                    if d.budget {
                        let l = ui.label(tl!("Amount"));
                        ui.add(egui::TextEdit::singleline(&mut form.budget).desired_width(100.0)).labelled_by(l.id);
                        let eg = match kind {
                            ResourceType::Work => "100h",
                            ResourceType::Material => "5",
                            ResourceType::Cost => "1200",
                        };
                        ui.label(RichText::new(format!("{} {eg}", tl!("such as"))).color(t.text_dim));
                    }
                });
                ui.checkbox(&mut d.inactive, tl!("Inactive")).on_hover_text(tl!("Keeps its work and can't be given more"));
                if kind == ResourceType::Work {
                    let mut can = !d.no_leveling;
                    if ui.checkbox(&mut can, tl!("Can be leveled")).on_hover_text(tl!("Leveling may delay its work")).changed() {
                        d.no_leveling = !can;
                    }
                    availability(ui, &mut form.periods, &max_units, t.text_dim);
                    calendar = ui.button(tl!("Change Working Time…")).on_hover_text(tl!("Its own calendar; closes this first, as OK does")).clicked();
                }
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
        if cancel || modal.should_close() {
            return;
        }
        if ok || calendar {
            // Every table is read before anything is changed.
            let id = form.resource.0;
            let mut runs: Vec<(&str, Value)> = Vec::new();
            let mut bad = None;
            for ((field, now), _) in form.cells.iter().zip(&had_cells).filter(|(now, had)| now != had) {
                match typed(form.resource, *field, now, &self.session.project) {
                    Ok(run) => runs.push(run),
                    Err(e) => bad = Some(e),
                }
            }
            for ((rows, _), table) in form.rates.iter().zip(&had_rates).zip(RATE_TABLES).filter(|((now, had), _)| now != had) {
                match rate_params(rows, kind == ResourceType::Work, &currency) {
                    Ok(rates) => runs.push(("resource.setRates", json!({"id": id, "table": table, "rates": rates}))),
                    Err(e) => bad = Some(e),
                }
            }
            if form.periods != had_periods {
                match period_params(&form.periods, format) {
                    Ok(periods) => runs.push(("resource.setAvailability", json!({"id": id, "periods": periods}))),
                    Err(e) => bad = Some(e),
                }
            }
            let mut params = changes(&had, &form.details);
            if form.details.budget && form.budget != had_budget {
                params.insert("budgetAmount".to_owned(), json!(form.budget));
            }
            if !params.is_empty() {
                params.insert("id".to_owned(), json!(id));
                runs.push(("resource.set", Value::Object(params)));
            }
            runs.extend(form.custom.changes().map(|(f, v)| ("resource.setField", json!({"id": id, "field": f.name(), "value": v}))));
            if let Some(e) = bad {
                self.status = e;
            } else if runs.into_iter().all(|(cmd, v)| self.run(cmd, v)) {
                // Last, as the rest is for the type it had: it asks before it drops any assignments.
                if form.kind != kind {
                    self.commit_resource(form.resource, RField::Type, form.kind.name().to_owned());
                }
                if calendar {
                    self.working_time_of(form.resource);
                }
                return;
            }
        }
        self.resource_info = Some(form);
    }
}

/// Resource Availability: the periods it is available in; none is its Max Units always.
fn availability(ui: &mut egui::Ui, rows: &mut Vec<[String; 3]>, max_units: &str, dim: crate::theme::Colour) {
    ui.add_space(6.0);
    ui.label(RichText::new(tl!("Resource Availability")).strong());
    let mut gone = None;
    if rows.is_empty() {
        ui.label(RichText::new(format!("{} {max_units}", tl!("Always available, Max. Units"))).color(dim));
    } else {
        egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
            egui::Grid::new("availability").num_columns(4).spacing([8.0, 4.0]).show(ui, |ui| {
                for h in ["Available From", "Available To", "Units", ""] {
                    ui.label(RichText::new(tl!(h)).strong());
                }
                ui.end_row();
                for (i, row) in rows.iter_mut().enumerate() {
                    for (text, (name, hint)) in row.iter_mut().zip([("Available From", "Any"), ("Available To", "Any"), ("Units", "100%")]) {
                        let e = ui.add(egui::TextEdit::singleline(text).hint_text(tl!(hint)).desired_width(86.0).min_size(egui::vec2(86.0, 0.0)));
                        let label = format!("{} {}", tl!(name), i + 1);
                        e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label));
                    }
                    if ui.button(tl!("Remove")).clicked() {
                        gone = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        ui.label(RichText::new(tl!("Outside these dates it isn't available")).color(dim));
    }
    if let Some(i) = gone.filter(|i| *i < rows.len()) {
        rows.remove(i);
    }
    if ui.add_enabled(rows.len() < MAX_AVAILABILITY, egui::Button::new(tl!("Add Period"))).clicked() {
        rows.push([String::new(), String::new(), max_units.to_owned()]);
    }
}

/// The Costs tab: a table's rates, the first in force from the beginning, each other from its date.
fn costs(ui: &mut egui::Ui, table: &mut usize, rates: &mut [Vec<RateText>], kind: ResourceType, dim: crate::theme::Colour) {
    if kind == ResourceType::Cost {
        ui.label(RichText::new(tl!("A cost resource has no rates: type its cost on each assignment")).color(dim));
        return;
    }
    ui.horizontal(|ui| {
        ui.label(tl!("Cost rate table"));
        for (i, name) in RATE_TABLES.iter().enumerate() {
            let label = if i == 0 { format!("{name} ({})", tl!("Default")) } else { (*name).to_owned() };
            ui.selectable_value(table, i, label);
        }
    });
    let Some(rows) = rates.get_mut(*table) else { return };
    let mut gone = None;
    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
        egui::Grid::new("rate_table").num_columns(5).spacing([8.0, 4.0]).show(ui, |ui| {
            for h in ["Effective Date", "Standard Rate", "Overtime Rate", "Cost/Use", ""] {
                ui.label(RichText::new(tl!(h)).strong());
            }
            ui.end_row();
            for (i, r) in rows.iter_mut().enumerate() {
                let cell = |ui: &mut egui::Ui, text: &mut String, name: &str, on: bool| {
                    let e = ui.add_enabled(on, egui::TextEdit::singleline(text).desired_width(86.0).min_size(egui::vec2(86.0, 0.0)));
                    let label = format!("{} {}", tl!(name), i + 1);
                    e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, on, &label));
                };
                if i == 0 {
                    ui.label(RichText::new("--").color(dim)).on_hover_text(tl!("From the beginning"));
                } else {
                    cell(ui, &mut r.from, "Effective Date", true);
                }
                cell(ui, &mut r.standard, "Standard Rate", true);
                cell(ui, &mut r.overtime, "Overtime Rate", kind == ResourceType::Work);
                cell(ui, &mut r.per_use, "Cost/Use", true);
                if i > 0 && ui.button(tl!("Remove")).clicked() {
                    gone = Some(i);
                }
                ui.end_row();
            }
        });
    });
    if let Some(i) = gone.filter(|i| *i < rows.len()) {
        rows.remove(i);
    }
    // A new row starts as a copy of the one above, as in Project.
    if ui.add_enabled(rows.len() < MAX_TABLE_RATES, egui::Button::new(tl!("Add Rate"))).clicked() {
        let mut next = rows.last().cloned().unwrap_or_default();
        next.from.clear();
        rows.push(next);
    }
    ui.label(RichText::new(tl!("A rate can be a change on the one above, such as -20%")).color(dim));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_rates_are_money_or_a_change_on_the_rate_above() {
        let c = Currency::default();
        let row = |from: &str, s: &str, u: &str| RateText { from: from.into(), standard: s.into(), overtime: String::new(), per_use: u.into() };
        let rows = [row("", "£45.00", "10"), row("2026-05-01", "+10%", "-20%"), row("2026-06-01", "50", "")];
        assert_eq!(
            Value::Array(rate_params(&rows, true, &c).unwrap()),
            json!([
                {"standardRate": 4500, "overtimeRate": 0, "costPerUse": 1000},
                {"from": "2026-05-01", "standardRate": 4950, "overtimeRate": 0, "costPerUse": 800},
                {"from": "2026-06-01", "standardRate": 5000, "overtimeRate": 0, "costPerUse": 0},
            ])
        );
        for bad in [row("May", "1", "1"), row("2026-05-01", "x%", "1"), row("2026-05-01", "x", "1")] {
            assert!(rate_params(&[row("", "1", "1"), bad], true, &c).is_err());
        }
    }

    #[test]
    fn typed_periods_keep_open_ends_and_refuse_bad_dates() {
        let row = |a: &str, b: &str, c: &str| [a.to_owned(), b.to_owned(), c.to_owned()];
        let f = UnitsFormat::default();
        let good = period_params(&[row("", "2026-05-01", "37.5%"), row("2026-05-04", " ", "100%")], f).unwrap();
        assert_eq!(good.len(), 2);
        assert_eq!((good[0].get("from"), good[0]["to"].as_str(), good[0]["units"].to_string()), (None, Some("2026-05-01"), "37.5".to_owned()));
        assert_eq!((good[1]["from"].as_str(), good[1].get("to")), (Some("2026-05-04"), None));
        assert!(period_params(&[row("May", "", "100%")], f).is_err());
        assert!(period_params(&[row("", "", "lots")], f).is_err());
    }

    #[test]
    fn only_what_changed_is_sent() {
        let had = ResourceDetails { code: "A".into(), ..ResourceDetails::default() };
        assert!(changes(&had, &had).is_empty());
        let now = ResourceDetails { email: "p@example.org".into(), proposed: true, ..had.clone() };
        assert_eq!(Value::Object(changes(&had, &now)), json!({"email": "p@example.org", "booking": "Proposed"}));
    }
}
