//! Arranging the task sheet's rows: View ▸ Filter, Sort, Group and Outline, the menu of a column's
//! heading, and the Arrange Rows dialog, where they are set in full. Each runs a `view.*` command.

use egui::RichText;
use projectcraft_engine::model::{Align, Column, Compare, Figure, Filter, MAX_KEYS, MAX_TESTS, Project, RowField, RowKey, SheetText, TaskId};
use serde_json::{Value, json};

use crate::ribbon::{button, menu};
use crate::theme::Tokens;
use crate::{App, Field, icons};

/// Most values a heading's menu lists to filter by.
const MAX_VALUES: usize = 40;

/// Every field rows can be arranged by here: the built-in ones, and the custom fields in use.
fn fields(p: &Project) -> Vec<RowField> {
    let used: std::collections::BTreeSet<_> = p.tasks.iter().flat_map(|t| t.details.custom.keys()).chain(p.task_fields.keys()).copied().collect();
    RowField::all().chain(used.into_iter().map(|f| RowField::Column(Column::Custom(f)))).collect()
}

/// The field a sheet column arranges rows by.
pub(crate) fn row_field(field: Field) -> Option<RowField> {
    match field {
        Field::Name => Some(RowField::Name),
        Field::PercentComplete => Some(RowField::PercentComplete),
        Field::ActualStart => Some(RowField::ActualStart),
        Field::ActualFinish => Some(RowField::ActualFinish),
        Field::Milestone => Some(RowField::Milestone),
        Field::Figure(Figure::TotalSlack) => Some(RowField::TotalSlack),
        f => f.hideable().map(RowField::Column),
    }
}

fn keys(list: &[RowKey]) -> Value {
    list.iter().map(|k| json!({"field": k.field.name(), "descending": k.descending})).collect()
}

/// One test of the dialog's filter; the first of a new list starts with Or.
struct TestRow {
    or: bool,
    field: RowField,
    compare: Compare,
    value: String,
}

pub(crate) struct ArrangeForm {
    tests: Vec<TestRow>,
    /// The filter's name while its tests are as they were.
    name: String,
    highlight: bool,
    summaries: bool,
    sort: Vec<RowKey>,
    keep_outline: bool,
    group: Vec<RowKey>,
}

/// A test's value for the command: a date as it takes them, or both of a range's.
fn typed_value(t: &TestRow) -> String {
    match Compare::ends(&t.value).filter(|_| t.compare.is_range()) {
        _ if !t.field.is_date() => t.value.clone(),
        Some((from, to)) => format!("{}; {}", crate::dates::typed(from), crate::dates::typed(to)),
        None => crate::dates::typed(&t.value),
    }
}

impl ArrangeForm {
    fn new(p: &Project) -> ArrangeForm {
        let a = &p.arrangement;
        let lists = a.filter.iter().flat_map(|f| &f.any).enumerate();
        let tests = lists.flat_map(|(i, l)| {
            l.iter().enumerate().map(move |(k, t)| TestRow {
                or: i > 0 && k == 0,
                field: t.field,
                compare: t.compare,
                value: match Compare::ends(&t.value).filter(|_| t.compare.is_range()) {
                    Some((from, to)) => [from, to].map(|v| crate::dates::row_field(t.field, v.to_owned())).join("; "),
                    None => crate::dates::row_field(t.field, t.value.clone()),
                },
            })
        });
        ArrangeForm {
            tests: tests.collect(),
            name: a.filter.as_ref().map(|f| f.name.clone()).unwrap_or_default(),
            highlight: a.highlight,
            summaries: !a.without_summaries,
            sort: a.sort.clone(),
            keep_outline: !a.flat,
            group: a.group.clone(),
        }
    }

    fn filter(&self) -> Value {
        let mut any: Vec<Vec<Value>> = Vec::new();
        for t in &self.tests {
            let test = json!({"field": t.field.name(), "test": t.compare.name(), "value": typed_value(t)});
            match any.last_mut().filter(|_| !t.or) {
                Some(l) => l.push(test),
                None => any.push(vec![test]),
            }
        }
        let mut v = json!({"highlight": self.highlight, "summaries": self.summaries});
        if !any.is_empty() {
            v["any"] = json!(any);
            v["name"] = json!(self.name);
        }
        v
    }

    fn sorting(&self) -> Value {
        json!({"by": keys(&self.sort), "keepOutline": self.keep_outline})
    }

    fn grouping(&self) -> Value {
        json!({"by": keys(&self.group)})
    }
}

/// A list of up to three fields to go by, each up or down.
fn key_rows(ui: &mut egui::Ui, id: &str, list: &mut Vec<RowKey>, all: &[RowField], p: &Project) {
    let mut gone = None;
    for (i, k) in list.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            field_box(ui, (id, i), &mut k.field, all, p);
            ui.checkbox(&mut k.descending, tl!("Descending"));
            if ui.button(tl!("Remove")).clicked() {
                gone = Some(i);
            }
        });
    }
    if let Some(i) = gone {
        list.remove(i);
    }
    ui.push_id(id, |ui| {
        if ui.add_enabled(list.len() < MAX_KEYS, egui::Button::new(tl!("Add Field"))).clicked() {
            list.push(RowKey { field: RowField::Name, descending: false });
        }
    });
}

fn field_box(ui: &mut egui::Ui, id: impl egui::AsIdSalt, field: &mut RowField, all: &[RowField], p: &Project) {
    let name = |f: RowField| {
        let n = p.row_field_name(f);
        if n == f.name() { tl!(f.name()).to_owned() } else { n }
    };
    egui::ComboBox::from_id_salt(id).width(150.0).height(260.0).selected_text(name(*field)).show_ui(ui, |ui| {
        for f in all {
            ui.selectable_value(field, *f, name(*f));
        }
    });
}

impl App {
    /// The tasks the sheet shows, top to bottom.
    pub(crate) fn shown_tasks(&self) -> Vec<TaskId> {
        let tasks = &self.session.project.tasks;
        self.session.rows().tasks().filter_map(|row| tasks.get(row)).map(|t| t.id).collect()
    }

    /// What the status bar says while a filter hides tasks, so none seems lost.
    pub(crate) fn filter_note(&self) -> Option<String> {
        let a = &self.session.project.arrangement;
        let f = a.filter.as_ref().filter(|_| !a.highlight && self.view.shows_tasks())?;
        Some(if f.name.is_empty() { tl!("Filter on").to_owned() } else { format!("{}: {}", tl!("Filter on"), tl!(f.name.as_str())) })
    }

    pub(crate) fn arrange_menus(&mut self, ui: &mut egui::Ui) {
        let p = &self.session.project;
        let a = p.arrangement.clone();
        let filter = a.filter.as_ref().map_or("", |f| f.name.as_str()).to_owned();
        let mut run: Option<(&str, Value)> = None;
        ui.vertical(|ui| {
            menu(ui, icons::FILTER, tl!("Filter"), |ui| {
                if ui.radio(a.filter.is_none(), tl!("No Filter")).clicked() {
                    run = Some(("view.setFilter", json!({})));
                }
                for f in Filter::built_in() {
                    if ui.radio(filter == f.name, tl!(f.name.as_str())).clicked() {
                        run = Some(("view.setFilter", json!({"name": f.name, "highlight": a.highlight, "summaries": !a.without_summaries})));
                    }
                }
            });
            let sorted = |f: Option<RowField>| a.sort.first().map(|k| k.field) == f;
            menu(ui, icons::SORT, tl!("Sort"), |ui| {
                if ui.radio(a.sort.is_empty(), tl!("By ID")).clicked() {
                    run = Some(("view.setSort", json!({"by": []})));
                }
                for c in [Column::Start, Column::Finish, Column::Priority, Column::Cost] {
                    let f = RowField::Column(c);
                    if ui.radio(sorted(Some(f)), tl!(f.name())).clicked() {
                        run = Some(("view.setSort", json!({"by": [{"field": f.name()}], "keepOutline": !a.flat})));
                    }
                }
            });
            let grouped = |f: RowField| a.group.first().map(|k| k.field) == Some(f);
            menu(ui, icons::GROUP, tl!("Group"), |ui| {
                if ui.radio(a.group.is_empty(), tl!("No Group")).clicked() {
                    run = Some(("view.setGroup", json!({"by": []})));
                }
                let columns = [Column::ResourceNames, Column::Duration, Column::Priority].map(RowField::Column);
                for f in [RowField::Critical, RowField::Milestone, RowField::PercentComplete].into_iter().chain(columns) {
                    if ui.radio(grouped(f), tl!(f.name())).clicked() {
                        run = Some(("view.setGroup", json!({"by": [{"field": f.name()}]})));
                    }
                }
            });
        });
        let mut arrange = false;
        ui.vertical(|ui| {
            menu(ui, icons::OUTLINE, tl!("Outline"), |ui| {
                if ui.button(tl!("Show All Subtasks")).clicked() {
                    run = Some(("view.setOutline", json!({"level": projectcraft_engine::model::MAX_OUTLINE_LEVEL})));
                }
                for level in 1..=5 {
                    if ui.button(format!("{} {level}", tl!("Level"))).clicked() {
                        run = Some(("view.setOutline", json!({"level": level})));
                    }
                }
            });
            if button(ui, icons::OPTIONS, true, tl!("Arrange Rows…"), tl!("Filter, highlight, sort and group in full"), None) {
                arrange = true;
            }
        });
        if arrange {
            self.open_arrange();
        }
        if let Some((cmd, v)) = run {
            self.run(cmd, v);
        }
    }

    /// A column heading's menu: its side and usual width, sort and group by it, or show one of its values.
    pub(crate) fn heading_menu(&self, r: &egui::Response, field: Field) -> Option<(&'static str, Value)> {
        let mut run = None;
        egui::Popup::menu(r).show(|ui| {
            ui.set_min_width(180.0);
            let p = &self.session.project;
            ui.horizontal(|ui| {
                let (column, side) = (field.heading(), self.look_of(field).1);
                for (align, label) in Align::ALL.into_iter().zip(["Left", "Centre", "Right"]) {
                    if ui.selectable_label(side == align, tl!(label)).clicked() {
                        run = Some(("view.setColumnLook", json!({"column": column, "align": label.to_lowercase()})));
                    }
                }
                if ui.add_enabled(p.column_looks.contains_key(column), egui::Button::new(tl!("Usual"))).clicked() {
                    run = Some(("view.setColumnLook", json!({"column": column, "usual": true})));
                }
            });
            ui.separator();
            let Some(f) = row_field(field) else { return };
            let keep = !p.arrangement.flat;
            for (label, down) in [("Sort Ascending", false), ("Sort Descending", true)] {
                if ui.button(tl!(label)).clicked() {
                    run = Some(("view.setSort", json!({"by": [{"field": f.name(), "descending": down}], "keepOutline": keep})));
                }
            }
            if ui.button(tl!("Group by This Field")).clicked() {
                run = Some(("view.setGroup", json!({"by": [{"field": f.name()}]})));
            }
            ui.separator();
            if ui.add_enabled(p.arrangement.filter.is_some(), egui::Button::new(tl!("No Filter"))).clicked() {
                run = Some(("view.setFilter", json!({})));
            }
            let sheet = SheetText::new(p, self.session.schedule.as_ref().ok());
            let values = sheet.values(f);
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for v in values.iter().take(MAX_VALUES) {
                    let shown = if v.is_empty() { tl!("No Value").to_owned() } else { crate::dates::row_field(f, v.clone()) };
                    if ui.add(egui::Button::new(shown).truncate()).clicked() {
                        let tests = json!([[{"field": f.name(), "test": Compare::Equals.name(), "value": v}]]);
                        run = Some(("view.setFilter", json!({"any": tests})));
                    }
                }
                if values.len() > MAX_VALUES {
                    ui.label(RichText::new(tl!("More: use View, Arrange Rows…")).color(Tokens::get(ui.ctx()).text_dim));
                }
            });
        });
        run
    }

    pub fn open_arrange(&mut self) {
        self.arrange = Some(ArrangeForm::new(&self.session.project));
        self.status.clear();
    }

    pub(crate) fn arrange_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.arrange.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        let p = &self.session.project;
        let all = fields(p);
        let modal = egui::Modal::new(egui::Id::unique("arrange_rows")).show(ctx, |ui| {
            ui.set_width(600.0);
            ui.heading(tl!("Arrange Rows"));
            ui.label(RichText::new(tl!("Changes what the task sheet shows, never the plan")).color(t.text_dim));
            ui.add_space(6.0);
            ui.label(RichText::new(tl!("Show tasks where")).strong());
            if form.tests.is_empty() {
                ui.label(RichText::new(tl!("No test: every task shows")).color(t.text_dim));
            }
            let mut gone = None;
            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                for (i, test) in form.tests.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        if i == 0 {
                            ui.add_sized([56.0, 18.0], egui::Label::new(""));
                        } else {
                            let word = |or: bool| if or { tl!("Or") } else { tl!("And") };
                            egui::ComboBox::from_id_salt(("join", i)).width(48.0).selected_text(word(test.or)).show_ui(ui, |ui| {
                                ui.selectable_value(&mut test.or, false, word(false));
                                ui.selectable_value(&mut test.or, true, word(true));
                            });
                        }
                        field_box(ui, ("test", i), &mut test.field, &all, p);
                        egui::ComboBox::from_id_salt(("compare", i)).width(170.0).height(260.0).selected_text(tl!(test.compare.name())).show_ui(
                            ui,
                            |ui| {
                                for c in Compare::ALL {
                                    ui.selectable_value(&mut test.compare, c, tl!(c.name()));
                                }
                            },
                        );
                        let e = ui.add(egui::TextEdit::singleline(&mut test.value).desired_width(90.0).hint_text(if test.compare.is_range() {
                            tl!("10; 20")
                        } else {
                            tl!("no value")
                        }));
                        let label = format!("{} {}", tl!("Value"), i + 1);
                        e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &label));
                        if ui.button(tl!("Remove")).clicked() {
                            gone = Some(i);
                        }
                    });
                }
            });
            if let Some(i) = gone {
                form.tests.remove(i);
            }
            if ui.add_enabled(form.tests.len() < MAX_TESTS, egui::Button::new(tl!("Add Test"))).clicked() {
                form.tests.push(TestRow { or: false, field: RowField::Name, compare: Compare::Contains, value: String::new() });
            }
            ui.checkbox(&mut form.highlight, tl!("Highlight them, and show the rest too"));
            ui.checkbox(&mut form.summaries, tl!("Show their summary tasks"));
            ui.add_space(8.0);
            ui.label(RichText::new(tl!("Sort by")).strong());
            key_rows(ui, "sort", &mut form.sort, &all, p);
            ui.checkbox(&mut form.keep_outline, tl!("Keep subtasks under their summary"));
            ui.add_space(8.0);
            ui.label(RichText::new(tl!("Group by")).strong());
            key_rows(ui, "group", &mut form.group, &all, p);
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
            self.status.clear();
            return;
        }
        if ok {
            self.status.clear();
            let had = ArrangeForm::new(&self.session.project);
            if had.filter()["any"] != form.filter()["any"] {
                form.name.clear();
            }
            let steps = [
                ("view.setFilter", had.filter(), form.filter()),
                ("view.setSort", had.sorting(), form.sorting()),
                ("view.setGroup", had.grouping(), form.grouping()),
            ];
            if steps.into_iter().all(|(cmd, had, now)| had == now || self.run(cmd, now)) {
                return;
            }
        }
        self.arrange = Some(form);
    }
}
