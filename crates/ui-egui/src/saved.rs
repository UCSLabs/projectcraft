//! Tables and views of one's own (View ▸ Table, View ▸ Saved Views): the dialogs that make them, and
//! showing them.

use egui::RichText;
use projectcraft_engine::interchange::{SheetColumn, Table};
use projectcraft_engine::model::{CustomField, FieldTable, Project, SavedView};
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, View, i18n};

/// The views, in the order of [`SavedView::KINDS`].
const VIEWS: [View; 15] = [
    View::GanttChart,
    View::TrackingGantt,
    View::Calendar,
    View::Network,
    View::TaskUsage,
    View::ResourceSheet,
    View::ResourceUsage,
    View::ResourceGraph,
    View::TeamPlanner,
    View::FeverChart,
    View::LevelingGantt,
    View::MultipleBaselines,
    View::TaskSheet,
    View::DescriptiveNetwork,
    View::Relationships,
];

fn kind(view: View) -> &'static str {
    VIEWS.iter().position(|v| *v == view).and_then(|i| SavedView::KINDS.get(i)).copied().unwrap_or("Gantt Chart")
}

pub(crate) enum SavedForm {
    Table { name: String, columns: Vec<String> },
    View { name: String },
}

/// A column's heading here: a custom field's own name.
fn heading(p: &Project, column: &str) -> String {
    CustomField::from_name(column).map_or_else(|| tl!(column).to_owned(), |f| p.field_name(FieldTable::Task, f))
}

/// The columns, each with buttons to move it and take it away, and a list to add one.
fn columns_list(ui: &mut egui::Ui, p: &Project, columns: &mut Vec<String>) {
    let mut change: Option<(usize, i8)> = None;
    let last = columns.len().saturating_sub(1);
    egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("saved_table_columns").num_columns(2).striped(true).spacing([16.0, 2.0]).show(ui, |ui| {
            for (i, c) in columns.iter().enumerate() {
                let name = heading(p, c);
                ui.label(&name);
                ui.horizontal(|ui| {
                    for (label, by, on) in [("Up", -1, i > 0), ("Down", 1, i < last), ("Remove", 0, true)] {
                        let r = ui.add_enabled(on, egui::Button::new(tl!(label)).small());
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, format!("{} {name}", tl!(label))));
                        if r.clicked() {
                            change = Some((i, by));
                        }
                    }
                });
                ui.end_row();
            }
        });
    });
    match change {
        Some((i, 0)) => {
            columns.remove(i);
        }
        Some((i, by)) => columns.swap(i, i.saturating_add_signed(by.into()).min(last)),
        None => {}
    }
    ui.add_space(4.0);
    let valued = p.tasks.iter().flat_map(|t| t.details.custom.keys().copied());
    let used: std::collections::BTreeSet<CustomField> = valued.chain(p.task_fields.keys().copied()).collect();
    let mut more: Vec<&str> = SheetColumn::all().map(SheetColumn::name).chain(used.iter().map(|f| f.name())).collect();
    more.retain(|c| !columns.iter().any(|x| x == c));
    more.sort_unstable();
    more.dedup();
    let combo = egui::ComboBox::from_id_salt("saved_table_add").selected_text(tl!("Add Column…")).width(200.0).height(280.0).show_ui(ui, |ui| {
        for c in more {
            if ui.selectable_label(false, heading(p, c)).clicked() {
                columns.push(c.to_owned());
            }
        }
    });
    combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tl!("Add Column…")));
}

impl App {
    /// The project's own tables, under the built-in ones in View ▸ Table.
    pub(crate) fn own_tables_menu(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        let names: Vec<String> = self.session.project.saved_tables.iter().map(|t| t.name.clone()).collect();
        // Undo can take away the table showing.
        if matches!(self.table(), Table::Own(i) if usize::from(i) >= names.len()) {
            self.set_table(Table::Entry);
        }
        for (i, name) in (0u8..).zip(&names) {
            if ui.radio(self.table() == Table::Own(i), name).clicked() {
                self.set_table(Table::Own(i));
                ui.close();
            }
        }
        let shown = matches!(self.table(), Table::Own(_)).then(|| self.table().title(&self.session.project).to_owned());
        if ui.button(tl!("New Table…")).on_hover_text(tl!("Starts with the columns showing now")).clicked() {
            self.open_table_form(None);
            ui.close();
        }
        if let Some(name) = shown {
            if ui.button(tl!("Edit Table…")).clicked() {
                self.open_table_form(Some(name.clone()));
                ui.close();
            }
            if ui.button(tl!("Delete Table")).clicked() {
                // The ones after it move up a place.
                self.set_table(Table::Entry);
                self.run("view.deleteTable", json!({"name": name}));
                ui.close();
            }
        }
    }

    fn open_table_form(&mut self, name: Option<String>) {
        let mut columns: Vec<String> = Vec::new();
        for c in self.table().columns(&self.session.project) {
            if !columns.iter().any(|x| x == c.name()) {
                columns.push(c.name().to_owned());
            }
        }
        self.status.clear();
        self.saved_form = Some(SavedForm::Table { name: name.unwrap_or_default(), columns });
    }

    /// View ▸ Saved Views: show one, save this one, delete one.
    pub(crate) fn saved_views_menu(&mut self, ui: &mut egui::Ui) {
        let names: Vec<String> = self.session.project.saved_views.iter().map(|v| v.name.clone()).collect();
        for name in &names {
            if ui.button(name).clicked() {
                self.show_saved_view(name);
                ui.close();
            }
        }
        if !names.is_empty() {
            ui.separator();
        }
        // A report is kept already, by its name.
        let save = egui::Button::new(tl!("Save This View…"));
        if ui.add_enabled(self.view != View::Report, save).on_hover_text(tl!("The view, its table, filter, sort, groups and bar styles")).clicked() {
            self.status.clear();
            self.saved_form = Some(SavedForm::View { name: String::new() });
            ui.close();
        }
        ui.add_enabled_ui(!names.is_empty(), |ui| {
            ui.menu_button(tl!("Delete"), |ui| {
                for name in &names {
                    let r = ui.button(name);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {name}", tl!("Delete"))));
                    if r.clicked() {
                        self.run("view.deleteView", json!({"name": name}));
                        ui.close();
                    }
                }
            });
        });
    }

    pub(crate) fn show_saved_view(&mut self, name: &str) {
        let Some(v) = self.session.project.saved_views.iter().find(|v| v.name == name) else { return };
        let view = SavedView::KINDS.iter().position(|k| *k == v.view).and_then(|i| VIEWS.get(i)).copied().unwrap_or_default();
        // Its table may have been deleted since.
        let table = Table::named(&v.table, &self.session.project).unwrap_or_default();
        self.set_view(view);
        self.set_table(table);
        self.run("view.useView", json!({"name": name}));
    }

    pub(crate) fn saved_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.saved_form.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let p = &self.session.project;
        let modal = egui::Modal::new(egui::Id::unique("saved")).show(ctx, |ui| {
            ui.set_width(340.0);
            let (title, about) = match form {
                SavedForm::Table { .. } => (tl!("Table"), tl!("Its columns after ID and Task Name, in order; saved with the project")),
                SavedForm::View { .. } => (tl!("Save View"), tl!("Keeps this view, its table, filter, sort, groups and bar styles with the project")),
            };
            ui.heading(title);
            ui.label(RichText::new(about).color(t.text_dim));
            ui.add_space(6.0);
            let (SavedForm::Table { name, .. } | SavedForm::View { name }) = &mut form;
            ui.horizontal(|ui| {
                let l = ui.label(tl!("Name"));
                ui.add(egui::TextEdit::singleline(name).char_limit(60).desired_width(220.0)).labelled_by(l.id);
            });
            let typed = name.trim().to_lowercase();
            let mut taken = match form {
                SavedForm::Table { .. } => p.saved_tables.iter().map(|t| &t.name).collect::<Vec<_>>(),
                SavedForm::View { .. } => p.saved_views.iter().map(|v| &v.name).collect(),
            }
            .into_iter();
            if let Some(same) = taken.find(|n| n.to_lowercase() == typed) {
                ui.label(RichText::new(i18n::fmt(tl!("Replaces {name}"), &[("name", same)])).color(t.text_dim));
            }
            if let SavedForm::Table { columns, .. } = &mut form {
                ui.add_space(6.0);
                columns_list(ui, p, columns);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ok = ui.add_enabled(!typed.is_empty(), egui::Button::new(tl!("OK"))).clicked();
                cancel = ui.button(tl!("Cancel")).clicked();
            });
            if !self.status.is_empty() {
                ui.label(RichText::new(self.status.as_str()).color(t.warning));
            }
        });
        if cancel || modal.should_close() {
            self.status.clear();
            return;
        }
        let done = ok
            && match &form {
                SavedForm::Table { name, columns } => {
                    let done = self.run("view.saveTable", json!({"name": name, "columns": columns}));
                    if let Some(t) = Table::named(name, &self.session.project).filter(|_| done) {
                        self.set_table(t);
                    }
                    done
                }
                SavedForm::View { name } => {
                    let table = self.table().title(&self.session.project).to_owned();
                    self.run("view.saveView", json!({"name": name, "view": kind(self.view), "table": table}))
                }
            };
        if !done {
            self.saved_form = Some(form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Field;
    use egui_kittest::{Harness, kittest::Queryable};

    fn opened() -> Harness<'static, App> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1400.0, 800.0))
            .build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(projectcraft_engine::sample(), None));
        h.run_steps(3);
        h
    }

    fn click(h: &mut Harness<'static, App>, labels: &[&str]) {
        for l in labels {
            h.get_by_label(l).click();
            h.run_steps(4);
        }
    }

    fn name_it(h: &mut Harness<'static, App>, text: &str) {
        let (SavedForm::Table { name, .. } | SavedForm::View { name }) = h.state_mut().saved_form.as_mut().unwrap();
        *name = text.to_owned();
        h.run_steps(2);
    }

    #[test]
    fn a_table_of_one_s_own_is_made_shown_edited_and_deleted() {
        let mut h = opened();
        h.state_mut().set_table(Table::Usage);
        click(&mut h, &["View", "Table", "New Table…", "Remove Duration", "Up Finish"]);
        name_it(&mut h, "Mine");
        click(&mut h, &["OK"]);
        assert_eq!(h.state().table(), Table::Own(0));
        assert_eq!(h.state().fields(), [Field::Name, Field::Work, Field::Finish, Field::Start]);
        assert_eq!(h.state().session.project.saved_tables[0].columns, ["Work", "Finish", "Start"]);
        // Undone, the sheet is back at Entry, and there is no table to edit.
        h.state_mut().run("edit.undo", json!({}));
        click(&mut h, &["View", "Table"]);
        assert!(h.state().table() == Table::Entry && h.query_by_label("Edit Table…").is_none());
        h.state_mut().run("edit.redo", json!({}));
        h.state_mut().set_table(Table::Own(0));
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        // A built-in name is refused, and the dialog says so.
        click(&mut h, &["View", "Table", "Edit Table…"]);
        name_it(&mut h, "Cost");
        click(&mut h, &["OK"]);
        assert!(h.state().saved_form.is_some() && h.state().status().contains("built-in"), "{}", h.state().status());
        click(&mut h, &["Cancel", "View", "Table", "Delete Table"]);
        assert_eq!((h.state().table(), h.state().session.project.saved_tables.len()), (Table::Entry, 0));
    }

    #[test]
    fn a_saved_view_comes_back_as_it_was() {
        let mut h = opened();
        h.state_mut().set_table(Table::Cost);
        h.state_mut().set_view(View::TrackingGantt);
        h.state_mut().run("view.setGroup", json!({"by": [{"field": "Critical"}]}));
        h.run_steps(2);
        click(&mut h, &["View", "Saved Views", "Save This View…"]);
        name_it(&mut h, "Money by path");
        click(&mut h, &["OK"]);
        h.state_mut().run("view.setGroup", json!({"by": []}));
        h.state_mut().set_table(Table::Entry);
        h.state_mut().set_view(View::Calendar);
        h.run_steps(2);
        click(&mut h, &["View", "Saved Views", "Money by path"]);
        let a = h.state();
        assert_eq!((a.view, a.table(), a.session.project.arrangement.group.len()), (View::TrackingGantt, Table::Cost, 1));
        click(&mut h, &["View", "Saved Views", "Delete", "Delete Money by path"]);
        assert!(h.state().session.project.saved_views.is_empty());
    }
    /// Each heading shows what its tasks add up to, in the usage view too, and takes no typing.
    #[test]
    fn a_group_s_heading_shows_its_totals() {
        let mut h = opened();
        h.state_mut().run("view.setGroup", json!({"by": [{"field": "Critical"}]}));
        h.state_mut().set_table(Table::Cost);
        h.run_steps(2);
        let s = &h.state().session;
        let g = s.group_totals().unwrap();
        let heads: Vec<usize> = (0..s.rows().rows.len()).filter(|i| s.rows().under(*i).next().is_some()).collect();
        assert!(heads.len() == 2, "{heads:?}");
        for line in heads {
            let cost = s.project.currency.format(g.dates(line).unwrap().amounts.cost);
            assert!(h.query_all_by_label(&cost).next().is_some(), "{cost}");
        }
        let before = h.state().session.project.clone();
        let title = h.state().session.rows().rows.iter().find_map(|r| match r {
            projectcraft_engine::model::ShownRow::Group { title, .. } => Some(title.clone()),
            _ => None,
        });
        h.get_by_label(&title.unwrap()).click();
        h.run_steps(2);
        assert!(h.state().editing.is_none() && h.state().session.project == before);
        h.state_mut().set_view(View::TaskUsage);
        h.run_steps(2);
        h.state_mut().run("view.setGroup", json!({"by": []}));
        assert!(h.state().session.group_totals().is_none());
    }
}
