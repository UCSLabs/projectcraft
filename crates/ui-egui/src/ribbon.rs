//! The ribbon: a strip of tabs, and under it the groups of the tab chosen. A group is one function
//! that draws its buttons: in the ribbon in columns, or, when the window is too narrow for all of
//! them, in a menu its name opens. So nothing is ever cut off, and nothing is written twice.

use egui::{Button, Key, KeyboardShortcut, Modifiers, RichText, Ui, Vec2};
use serde_json::json;

use crate::icons::{self, Icon};
use crate::theme::Tokens;
use crate::{App, View, external, files, i18n, timescale, tracking};

/// Folds the ribbon to its tabs, as in Microsoft Project.
const FOLD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F1);
/// Buttons in a column of a group.
const ROWS: usize = 3;
const ROW_H: f32 = 22.0;
const LINK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F2);
const UNLINK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F2);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Task,
    Resource,
    Report,
    Project,
    View,
    Help,
    Format,
}

type Group = (&'static str, fn(&mut App, &mut Ui));

impl Tab {
    pub(crate) const ALL: [Tab; 7] = [Tab::Task, Tab::Resource, Tab::Report, Tab::Project, Tab::View, Tab::Help, Tab::Format];

    fn name(self) -> &'static str {
        match self {
            Tab::Task => "Task",
            Tab::Resource => "Resource",
            Tab::Report => "Report",
            Tab::Project => "Project",
            Tab::View => "View",
            Tab::Help => "Help",
            Tab::Format => "Format",
        }
    }

    fn groups(self) -> &'static [Group] {
        match self {
            Tab::Task => &[
                ("Clipboard", App::clipboard_group),
                ("Insert", App::insert_group),
                ("Text and Bars", App::colours_group),
                ("Schedule", App::schedule_group),
                ("Tasks", App::tasks_group),
                ("Details", App::task_group),
                ("Progress", App::progress_group),
                ("Find", App::find_group),
            ],
            Tab::Resource => &[("Resources", App::resources_group), ("Other Plans", App::pool_group), ("Leveling", App::leveling_group)],
            Tab::Report => &[("Reports", App::reports_group), ("This Plan", App::plan_report_group)],
            Tab::Project => &[
                ("Properties", App::properties_group),
                ("Proofing", App::proofing_group),
                ("Working Time", App::working_time_group),
                ("Fields", App::fields_group),
                ("Baselines", App::baseline_group),
                ("Status", App::status_group),
                ("Critical Chain", App::chain_group),
            ],
            Tab::View => &[
                ("Task Views", App::task_views_group),
                ("Resource Views", App::resource_views_group),
                ("Rows", App::rows_group),
                ("Columns", App::columns_group),
                ("Zoom", App::zoom_group),
                ("Show", App::show_group),
            ],
            Tab::Help => &[("Help", App::help_group)],
            Tab::Format => &[("Bars", App::bars_group), ("Styles", App::styles_group), ("Path", App::path_group)],
        }
    }
}

#[cfg(test)]
impl Tab {
    pub(crate) fn group_names(self) -> impl Iterator<Item = &'static str> {
        self.groups().iter().map(|(name, _)| *name)
    }
}

/// What the ribbon keeps between frames.
#[derive(Default)]
pub(crate) struct Ribbon {
    pub tab: Tab,
    /// Only the tabs show; a click on one opens the ribbon again.
    pub folded: bool,
    /// `folded` as the shell last had it.
    kept: bool,
    /// Alt is down, and nothing else has been since.
    alt: bool,
    /// Alt, Ctrl or Shift is down.
    held: bool,
}

/// Where the key letters are: Alt shows them on the tabs, and a tab's letter then shows them on its
/// buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Letters {
    Tabs,
    Buttons,
}

#[derive(Clone, Default)]
struct Keys {
    on: Option<Letters>,
    typed: Option<char>,
    /// Those given out this frame.
    used: Vec<char>,
}

fn keys_id() -> egui::Id {
    egui::Id::unique("ribbon key letters")
}

/// Shows `name`'s key letter on `r` while those of `of` show, and says whether it was typed. A
/// letter of the name's own that isn't taken, or the first free one: the same each time, as every
/// button takes one whether it can be used or not.
fn lettered(ui: &Ui, r: &egui::Response, name: &str, of: Letters, icon: bool) -> bool {
    let mut keys: Keys = ui.data(|d| d.get_temp(keys_id())).unwrap_or_default();
    if keys.on != Some(of) {
        return false;
    }
    let own = name.chars().flat_map(char::to_uppercase).filter(char::is_ascii_alphanumeric);
    let Some(letter) = own.chain('1'..='9').chain('A'..='Z').find(|c| !keys.used.contains(c)) else { return false };
    keys.used.push(letter);
    let typed = r.enabled() && keys.typed == Some(letter);
    if typed {
        keys = Keys::default();
    }
    ui.data_mut(|d| d.insert_temp(keys_id(), keys));
    if r.enabled() && !typed {
        let t = Tokens::get(ui.ctx());
        let painter = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, keys_id()));
        let text = painter.layout_no_wrap(letter.to_string(), egui::FontId::proportional(12.0), t.surface);
        // Over a button's icon; under a name without one.
        let at = if icon { r.rect.left_center() + Vec2::new(16.0, 0.0) } else { r.rect.center_bottom() + Vec2::new(0.0, 6.0) };
        let rect = egui::Rect::from_center_size(at, text.size() + Vec2::new(8.0, 2.0));
        painter.rect_filled(rect, 3.0, t.text);
        painter.galley(rect.center() - text.size() / 2.0, text, t.surface);
    }
    typed
}

/// A tick box of a group: whether it was changed.
fn tick(ui: &mut Ui, on: &mut bool, name: &str) -> bool {
    let r = ui.checkbox(on, name);
    let typed = !egui::containers::menu::is_in_menu(ui) && lettered(ui, &r, name, Letters::Buttons, true);
    if typed {
        *on = !*on;
    }
    r.changed() || typed
}

/// Opens the menu of the button `r`.
fn open(ui: &Ui, r: &egui::Response) {
    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(r));
    ui.ctx().request_repaint();
}

/// A button of a group that opens a menu.
pub(crate) fn menu(ui: &mut Ui, icon: Icon, name: &str, add: impl FnOnce(&mut Ui)) -> egui::Response {
    if egui::containers::menu::is_in_menu(ui) {
        return egui::containers::menu::SubMenuButton::new((icons::atom(icon), name)).ui(ui, add).0;
    }
    let button = Button::new((icons::atom(icon), name, icons::opens())).frame_when_inactive(false).min_size(Vec2::new(0.0, ROW_H));
    let r = egui::containers::menu::MenuButton::from_button(button).ui(ui, add).0;
    if lettered(ui, &r, name, Letters::Buttons, true) {
        open(ui, &r);
    }
    r
}

/// A button of a group: its icon, name, what it does, and its keys if it has any.
pub(crate) fn button(ui: &mut Ui, icon: Icon, on: bool, name: &str, tip: &str, keys: Option<&KeyboardShortcut>) -> bool {
    let keys = keys.map(|k| ui.ctx().format_shortcut(k)).unwrap_or_default();
    let tip = match (tip.is_empty(), keys.is_empty()) {
        (true, true) => String::new(),
        (true, false) => keys,
        (false, true) => tip.to_owned(),
        (false, false) => format!("{tip} ({keys})"),
    };
    let r = ui.add_enabled(on, Button::new((icons::atom(icon), name)).frame_when_inactive(false).min_size(Vec2::new(0.0, ROW_H)));
    let typed = !egui::containers::menu::is_in_menu(ui) && lettered(ui, &r, name, Letters::Buttons, true);
    let r = if tip.is_empty() { r } else { r.on_hover_text(&tip).on_disabled_hover_text(&tip) };
    r.clicked() || typed
}

impl App {
    fn ids(&self) -> Vec<u32> {
        self.sel.ids(&self.order()).iter().map(|id| id.0).collect()
    }

    /// Whether tasks are selected in a view that changes them.
    fn has_tasks(&self) -> bool {
        self.view.is_gantt() && self.sel.cursor.is_some()
    }

    /// Whether the ribbon is folded, if that changed since the last call (for the shell to keep).
    pub fn take_ribbon_folded_changed(&mut self) -> Option<bool> {
        let r = &mut self.ribbon;
        (r.folded != std::mem::replace(&mut r.kept, r.folded)).then_some(r.folded)
    }

    /// As it was left.
    pub fn fold_ribbon(&mut self, folded: bool) {
        (self.ribbon.folded, self.ribbon.kept) = (folded, folded);
    }

    /// Alt pressed and let go shows the key letters, or hides them; then a letter is the button's
    /// that has it, and Escape or a click hides them. Not on a Mac, where Option types letters.
    pub(crate) fn key_letters(&mut self, ui: &Ui) {
        if matches!(ui.ctx().os(), egui::os::OperatingSystem::Mac | egui::os::OperatingSystem::IOS) {
            return;
        }
        let mut keys: Keys = ui.data(|d| d.get_temp(keys_id())).unwrap_or_default();
        (keys.typed, keys.used) = (None, Vec::new());
        let (modal, shown) = (self.modal(), keys.on.is_some());
        ui.input_mut(|i| {
            for e in &i.events {
                self.ribbon.alt = match e {
                    egui::Event::ModifiersChanged(m) => {
                        if self.ribbon.alt && !m.any() {
                            keys.on = if keys.on.is_some() { None } else { Some(Letters::Tabs) };
                        }
                        let from_none = !std::mem::replace(&mut self.ribbon.held, m.any());
                        from_none && *m == Modifiers::ALT
                    }
                    // Its own key, before or after.
                    egui::Event::Key { key: Key::AltLeft | Key::AltRight, .. } => self.ribbon.alt,
                    egui::Event::Key { .. } | egui::Event::PointerButton { .. } | egui::Event::MouseWheel { .. } => false,
                    egui::Event::WindowFocused(_) => {
                        self.ribbon.held = false;
                        false
                    }
                    _ => self.ribbon.alt,
                };
            }
            if modal {
                keys.on = None;
            }
            if keys.on.is_none() {
                return;
            }
            if i.pointer.any_down() || !i.focused {
                keys.on = None;
            }
            // The letters are the ribbon's, not the cell's or the sheet's.
            i.events.retain(|e| match e {
                egui::Event::Text(text) => {
                    keys.typed = text.chars().next().map(|c| c.to_ascii_uppercase());
                    false
                }
                egui::Event::Key { key: Key::Escape, pressed: true, .. } => {
                    keys.on = None;
                    false
                }
                egui::Event::Key { modifiers, .. } => modifiers.any(),
                _ => true,
            });
        });
        // What is being typed in a cell is kept, as when the ribbon is clicked.
        if keys.on.is_some() && !shown {
            self.commit_editing();
        }
        ui.data_mut(|d| d.insert_temp(keys_id(), keys));
    }

    /// The strip of tabs with what is always in reach, and the chosen tab's groups.
    pub(crate) fn ribbon(&mut self, ui: &mut Ui) {
        if ui.ctx().input_mut(|i| i.consume_shortcut(&FOLD)) {
            self.ribbon.folded = !self.ribbon.folded;
        }
        // Format is of the bars: only a view with bars has it.
        if self.ribbon.tab == Tab::Format && !self.view.is_gantt() {
            self.ribbon.tab = Tab::default();
        }
        ui.horizontal_wrapped(|ui| {
            let file = self.file_menu(ui);
            if lettered(ui, &file, tl!("File"), Letters::Tabs, false) {
                open(ui, &file);
            }
            for tab in Tab::ALL.into_iter().filter(|t| *t != Tab::Format || self.view.is_gantt()) {
                let shown = self.ribbon.tab == tab && !self.ribbon.folded;
                let r = ui.selectable_label(shown, tl!(tab.name()));
                let typed = lettered(ui, &r, tl!(tab.name()), Letters::Tabs, false);
                if typed {
                    ui.data_mut(|d| d.insert_temp(keys_id(), Keys { on: Some(Letters::Buttons), ..Keys::default() }));
                    ui.ctx().request_repaint();
                }
                if r.double_clicked() {
                    self.ribbon.folded = true;
                } else if r.clicked() || typed {
                    (self.ribbon.tab, self.ribbon.folded) = (tab, false);
                }
            }
            ui.separator();
            let press = |ui: &mut Ui, icon: Icon, on: bool, name: &str| {
                let r = ui.add_enabled(on, Button::new((icons::atom(icon), name)));
                lettered(ui, &r, name, Letters::Tabs, false) || r.clicked()
            };
            if press(ui, icons::UNDO, self.session.can_undo(), tl!("Undo")) {
                self.run("edit.undo", json!({}));
            }
            self.steps_menu(ui, true);
            if press(ui, icons::REDO, self.session.can_redo(), tl!("Redo")) {
                self.run("edit.redo", json!({}));
            }
            self.steps_menu(ui, false);
            if press(ui, icons::OPEN, true, tl!("Open")) {
                self.request(files::Then::Open(None));
            }
            if press(ui, icons::SAVE, true, tl!("Save")) {
                self.save();
            }
            ui.separator();
            let tip = if self.ribbon.folded { tl!("Show the ribbon") } else { tl!("Fold the ribbon to its tabs") };
            let sign = if self.ribbon.folded { icons::UNFOLD } else { icons::FOLD };
            let fold = ui.add(Button::new(icons::atom(sign)).small()).on_hover_text(format!("{tip} ({})", ui.ctx().format_shortcut(&FOLD)));
            fold.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if fold.clicked() {
                self.ribbon.folded = !self.ribbon.folded;
            }
            // The window's title has the name too, so it goes without when there is no room.
            if ui.available_size_before_wrap().x > 60.0 {
                ui.add(egui::Label::new(RichText::new(&self.session.project.name).heading()).truncate());
            }
        });
        if !self.ribbon.folded {
            ui.separator();
            self.groups(ui);
        }
    }

    /// What Undo, or Redo, has to go through, the first at the top: to do as many at once as chosen.
    fn steps_menu(&mut self, ui: &mut Ui, undo: bool) {
        let steps: Vec<&str> = self.session.steps(undo).collect();
        let name = if undo { tl!("Undo Several") } else { tl!("Redo Several") };
        ui.add_enabled_ui(!steps.is_empty(), |ui| {
            let r = ui.menu_button("⏷", |ui| {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (i, label) in steps.iter().enumerate() {
                        let r = ui.push_id(i, |ui| ui.button(tl!(*label))).inner;
                        let count = i.saturating_add(1);
                        let tip = if undo { tl!("Undo {count} steps") } else { tl!("Redo {count} steps") };
                        if r.on_hover_text(i18n::fmt(tip, &[("count", &count.to_string())])).clicked() {
                            for _ in 0..count {
                                self.run(if undo { "edit.undo" } else { "edit.redo" }, json!({}));
                            }
                            ui.close();
                        }
                    }
                });
            });
            r.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !steps.is_empty(), name));
            r.response.on_hover_text(name);
        });
    }

    /// The groups side by side; from the right, those there is no room for are menus instead.
    fn groups(&mut self, ui: &mut Ui) {
        let groups = self.ribbon.tab.groups();
        let gap = 2.0 * ui.spacing().item_spacing.x + 6.0;
        let id = |name: &str| egui::Id::unique(("ribbon", self.ribbon.tab as u8, name.to_owned()));
        let ids: Vec<egui::Id> = groups.iter().map(|(name, _)| id(name)).collect();
        // How wide each was when it was last drawn in full: a guess until then.
        let widths: Vec<f32> = ids.iter().map(|id| ui.data(|d| d.get_temp(*id)).unwrap_or(160.0)).collect();
        // How wide a folded one is, near enough.
        let folded = |name: &str| 9.0 * tl!(name).chars().count() as f32 + 24.0;
        let mut open = groups.len();
        let total = |open: usize| -> f32 {
            groups.iter().zip(&widths).enumerate().map(|(i, ((name, _), w))| gap + if i < open { *w } else { folded(name).min(*w) }).sum()
        };
        while open > 0 && total(open) > ui.available_width() {
            open -= 1;
        }
        let dim = Tokens::get(ui.ctx()).text_dim;
        // Only names left: as many rows of them as it takes.
        let (rows, layout) = if open == 0 {
            (1, egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true))
        } else {
            (ROWS + 1, egui::Layout::left_to_right(egui::Align::Min))
        };
        let size = Vec2::new(ui.available_width(), rows as f32 * (ROW_H + ui.spacing().item_spacing.y));
        ui.allocate_ui_with_layout(size, layout, |ui| {
            for (i, ((name, draw), id)) in groups.iter().zip(ids).enumerate() {
                if i > 0 && open > 0 {
                    ui.separator();
                }
                if i >= open {
                    let r = ui.menu_button(tl!(name), |ui| draw(self, ui)).response;
                    if lettered(ui, &r, tl!(name), Letters::Buttons, false) {
                        self::open(ui, &r);
                    }
                    continue;
                }
                ui.vertical(|ui| {
                    let r = ui.horizontal_top(|ui| {
                        ui.set_min_height(ROWS as f32 * (ROW_H + ui.spacing().item_spacing.y));
                        draw(self, ui);
                    });
                    ui.label(RichText::new(tl!(name)).small().color(dim));
                    ui.data_mut(|d| d.insert_temp(id, r.response.rect.width()));
                });
            }
        });
    }

    fn schedule_group(&mut self, ui: &mut Ui) {
        let (can, ids) = (self.has_tasks(), self.ids());
        ui.vertical(|ui| {
            let manual = self.sel.cursor.is_some_and(|id| self.is_manual(id));
            let (name, tip) = if manual {
                (tl!("Auto Schedule"), tl!("Links, calendars and constraints set the task's dates"))
            } else {
                (tl!("Manually Schedule"), tl!("Holds the task at its dates, whatever its links and calendars; type new ones in Start and Finish"))
            };
            if button(ui, icons::MODE, can, name, tip, None) {
                self.run("task.setMode", json!({"ids": ids, "manual": !manual}));
            }
            if button(
                ui,
                icons::LINKS,
                can && manual,
                tl!("Respect Links"),
                tl!("Moves manually scheduled tasks to where their links put them"),
                None,
            ) {
                self.run("task.respectLinks", json!({"ids": ids}));
            }
            let off = self.sel.cursor.is_some_and(|id| self.is_inactive(id));
            let name = if off { tl!("Activate") } else { tl!("Inactivate") };
            let tip =
                tl!("An inactive task stays in the plan but isn't counted: the tasks after it follow what it follows, and it adds no work or cost");
            if button(ui, icons::INACTIVE, can, name, tip, None) {
                self.run("task.setActive", json!({"ids": ids, "active": off}));
            }
        });
        ui.vertical(|ui| {
            if button(ui, icons::SPLIT, can, tl!("Split Task…"), tl!("Stop the work part way and resume it later"), None) {
                self.open_split();
            }
            let split = self.sel.cursor.and_then(|id| self.session.project.task(id).ok()).is_some_and(|t| !t.splits.is_empty());
            if button(ui, icons::JOIN, can && split, tl!("Remove Splits"), "", None) {
                self.run("task.removeSplits", json!({"ids": ids}));
            }
            let tip = tl!("Make the selected task follow one of another plan");
            if button(ui, icons::OTHER_PLAN, can, tl!("Link to Another Plan's Task…"), tip, None) {
                self.file_request = Some(files::FileRequest::LinkTo);
            }
        });
    }

    /// Indent, Outdent, Link, Unlink, and Move.
    fn tasks_group(&mut self, ui: &mut Ui) {
        let (can, ids) = (self.has_tasks(), self.ids());
        let several = can && ids.len() > 1;
        ui.vertical(|ui| {
            let keys = |key| KeyboardShortcut::new(Modifiers::ALT | Modifiers::SHIFT, key);
            if button(ui, icons::OUTDENT, can, tl!("Outdent"), tl!("Out from under its summary"), Some(&keys(Key::ArrowLeft))) {
                self.run("task.outdent", json!({"ids": ids}));
            }
            if button(ui, icons::INDENT, can, tl!("Indent"), tl!("Under the task above, which becomes a summary"), Some(&keys(Key::ArrowRight))) {
                self.run("task.indent", json!({"ids": ids}));
            }
            menu(ui, icons::MOVE_TASK, tl!("Move"), |ui| {
                ui.add_enabled_ui(can, |ui| self.move_menu(ui, &ids));
            });
        });
        ui.vertical(|ui| {
            if button(ui, icons::LINK, several, tl!("Link Tasks"), tl!("Each selected task starts when the one above it finishes"), Some(&LINK)) {
                self.run("task.link", json!({"ids": ids}));
            }
            let tip = tl!("Take away the links between the selected tasks, or every link of one alone");
            if button(ui, icons::UNLINK, can, tl!("Unlink Tasks"), tip, Some(&UNLINK)) {
                self.run("task.unlink", json!({"ids": ids}));
            }
        });
    }

    fn move_menu(&mut self, ui: &mut Ui, ids: &[u32]) {
        for (heading, sign) in [("Later by", 1), ("Earlier by", -1)] {
            ui.label(egui::RichText::new(tl!(heading)).strong());
            for (label, unit, n) in [("1 day", "days", 1), ("1 week", "weeks", 1), ("4 weeks", "weeks", 4)] {
                // Both headings have the same three: read aloud with theirs.
                let r = ui.button(tl!(label));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {}", tl!(heading), tl!(label))));
                if r.clicked() {
                    self.run("task.shift", json!({"ids": ids, unit: n * sign}));
                    ui.close();
                }
            }
        }
    }

    /// Ctrl+F2 links the selected tasks, and Ctrl+Shift+F2 unlinks them, as in Microsoft Project.
    pub(crate) fn link_keys(&mut self, ctx: &egui::Context) {
        // With Shift first: the plain one would match it too.
        let (unlink, link) = ctx.input_mut(|i| (i.consume_shortcut(&UNLINK), i.consume_shortcut(&LINK)));
        if let Some(command) = unlink.then_some("task.unlink").or(link.then_some("task.link")).filter(|_| self.has_tasks()) {
            self.run(command, json!({"ids": self.ids()}));
        }
    }

    fn progress_group(&mut self, ui: &mut Ui) {
        for some in [0, 25, 50, 75, 100].chunks(ROWS) {
            ui.vertical(|ui| {
                for percent in some {
                    let name = i18n::fmt(tl!("{percent}% complete"), &[("percent", &percent.to_string())]);
                    let r = ui.add_enabled(self.has_tasks(), Button::new(format!("{percent}%")).min_size(Vec2::new(0.0, ROW_H))).on_hover_text(&name);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), &name));
                    if r.clicked() {
                        self.run("task.setPercent", json!({"ids": self.ids(), "percent": percent}));
                    }
                }
            });
        }
        ui.vertical(|ui| {
            let ids = self.ids();
            let ready = self.session.project.status_date.is_some() && self.has_tasks();
            let first = tl!("Set a status date and select tasks first");
            let tip = |tip: &'static str| if ready { tip } else { first };
            let on_track = tl!("Mark the selected tasks' work scheduled up to the status date as done");
            if button(ui, icons::ON_TRACK, ready, tl!("Mark on Track"), tip(on_track), None) {
                self.run("project.update", json!({"tasks": ids}));
            }
            for (label, icon, part, why) in [
                ("Incomplete Parts to Status Date", icons::LATER, "Incomplete", "Start the selected tasks' remaining work after the status date"),
                ("Completed Parts to Status Date", icons::EARLIER, "Completed", "End the selected tasks' completed work at the status date"),
            ] {
                if button(ui, icon, ready, tl!(label), tip(tl!(why)), None) {
                    self.run("task.moveToStatusDate", json!({"ids": ids, "part": part}));
                }
            }
        });
    }

    fn insert_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::NEW_TASK, true, tl!("New Task"), "", None) {
                self.run("task.add", json!({}));
            }
            let above = self.sel.cursor.filter(|_| self.view.is_gantt());
            if button(ui, icons::MILESTONE, true, tl!("Milestone"), tl!("A task of no duration, above the selected one"), None) {
                let mut v = json!({"name": tl!("New milestone"), "duration": 0});
                if let Some(id) = above {
                    v["before"] = json!(id.0);
                }
                self.run("task.insert", v);
            }
            if button(ui, icons::SUMMARY, self.has_tasks(), tl!("Summary"), tl!("Put the selected tasks under a new summary task"), None) {
                self.run("task.insertSummary", json!({"ids": self.ids(), "name": tl!("New summary")}));
            }
        });
        ui.vertical(|ui| {
            self.recurring_item(ui);
            let tip = tl!("Show another plan's tasks in this one, above the selected task: a master project");
            if button(ui, icons::INSERT_PLAN, true, tl!("Insert Project…"), tip, None) {
                self.file_request = Some(files::FileRequest::Insert);
            }
        });
    }

    fn task_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            let can = self.has_tasks();
            if button(ui, icons::INFO, can, tl!("Task Information…"), "", Some(&KeyboardShortcut::new(Modifiers::SHIFT, Key::F2))) {
                self.open_task_information();
            }
            self.assign_item(ui);
        });
    }

    fn assign_item(&mut self, ui: &mut Ui) {
        let tip = tl!("Assign resources to the selected tasks");
        if button(ui, icons::ASSIGN, self.has_tasks(), tl!("Assign Resources…"), tip, Some(&KeyboardShortcut::new(Modifiers::ALT, Key::F10))) {
            self.open_assign_resources();
        }
    }

    fn resources_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::NEW_RESOURCE, self.view == View::ResourceSheet, tl!("New Resource"), tl!("In the Resource Sheet"), None) {
                self.insert_resource();
            }
            self.assign_item(ui);
            let on = self.view == View::ResourceSheet && self.resources.sel.cursor.is_some();
            if button(ui, icons::INFO, on, tl!("Resource Information…"), "", Some(&KeyboardShortcut::new(Modifiers::SHIFT, Key::F2))) {
                self.open_resource_information();
            }
        });
    }

    fn pool_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            let shares = self.session.project.pool.is_some();
            if button(
                ui,
                icons::BETWEEN,
                true,
                tl!("Share Resources…"),
                tl!("Use the resources of a pool, and see the work other plans give them"),
                None,
            ) {
                self.open_share();
            }
            let tip = tl!("Take the pool's resources and the other plans' work again, as they are now");
            if button(ui, icons::REFRESH_POOL, shares, tl!("Refresh from Pool"), tip, None) {
                self.pool_step(crate::pool::Step::Refresh);
            }
            menu(ui, icons::UPDATE_POOL, tl!("Resource Pool"), |ui| {
                let tip = tl!("Put this plan's work and new resources in the pool, for the other plans to see. It is shown first");
                if ui.add_enabled(shares, Button::new(tl!("Update Pool…"))).on_hover_text(tip).clicked() {
                    self.pool_step(crate::pool::Step::Update);
                }
                if ui.add_enabled(shares, Button::new(tl!("Stop Sharing…"))).clicked() {
                    self.pool_step(crate::pool::Step::Stop);
                }
            });
        });
        ui.vertical(|ui| {
            let tip = tl!("Add another plan's resources, and make those both have the same as there");
            if button(ui, icons::POOL, true, tl!("Take from a Pool…"), tip, None) {
                self.file_request = Some(files::FileRequest::Pool);
            }
            let tip = tl!("Overallocation and levelling allow for what another plan gives the same people; count it again when that plan changes");
            if button(ui, icons::COUNTED, true, tl!("Count Another Plan's Work…"), tip, None) {
                self.file_request = Some(files::FileRequest::OtherPlan);
            }
            let counted: Vec<String> = self
                .session
                .project
                .other_plans
                .iter()
                .filter(|o| o.kept == projectcraft_engine::model::Kept::Counted)
                .map(|o| o.name.clone())
                .collect();
            ui.add_enabled_ui(!counted.is_empty(), |ui| {
                menu(ui, icons::NOT_COUNTED, tl!("Stop Counting"), |ui| {
                    for name in counted {
                        if ui.button(i18n::fmt(tl!("Stop counting {file}"), &[("file", &name)])).clicked() {
                            self.run("project.forgetPlan", json!({"name": name}));
                        }
                    }
                });
            });
        });
    }

    /// Level All delays tasks until no resource is overallocated (the status bar says what it did),
    /// Level Selection only the selected tasks, and Level Resource for one resource;
    /// Clear Leveling takes the delays away. Each is one undo step.
    fn leveling_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::LEVEL, true, tl!("Level All"), tl!("Delay tasks until no resource is overallocated, day by day"), None) {
                self.level_all();
            }
            if button(ui, icons::OVERALLOCATED, true, tl!("Next Overallocation"), tl!("Go to the next task whose resource has too much to do"), None)
            {
                self.next_overallocation();
            }
        });
        ui.vertical(|ui| {
            let tip = tl!("Delay only the selected tasks; the others stay where they are");
            if button(ui, icons::LEVEL_SELECTION, self.has_tasks(), tl!("Level Selection"), tip, None) {
                self.level_only(Some(("tasks", self.ids())));
            }
            let work = projectcraft_engine::model::ResourceType::Work;
            let people: Vec<(u32, String)> =
                self.session.project.resources.iter().filter(|r| r.kind == work).map(|r| (r.id.0, r.name.clone())).collect();
            ui.add_enabled_ui(!people.is_empty(), |ui| {
                menu(ui, icons::LEVEL_RESOURCE, tl!("Level Resource"), |ui| {
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for (id, name) in people {
                            if ui.button(name).clicked() {
                                self.level_only(Some(("resources", vec![id])));
                                ui.close();
                            }
                        }
                    });
                });
            });
        });
        ui.vertical(|ui| {
            if button(ui, icons::OPTIONS, true, tl!("Leveling Options…"), "", None) {
                self.level_form = crate::level_options::LevelForm::of(&self.session.project.leveling);
                self.status.clear();
            }
            let p = &self.session.project;
            let levelled = p.tasks.iter().any(|t| t.leveling_delay > 0) || p.assignments.iter().any(|a| a.leveling_delay > 0);
            if button(ui, icons::CLEAR_LEVEL, levelled, tl!("Clear Leveling"), tl!("Take away every levelling delay"), None) {
                self.run("project.clearLeveling", json!({}));
            }
        });
    }

    fn reports_group(&mut self, ui: &mut Ui) {
        use projectcraft_engine::interchange::Printout;
        let icons = [icons::REPORT, icons::POOL, icons::COUNTED, icons::UPDATE];
        for some in Printout::MENUS.into_iter().zip(icons).collect::<Vec<_>>().chunks(2) {
            ui.vertical(|ui| {
                for (name, icon) in some {
                    menu(ui, *icon, tl!(*name), |ui| {
                        for report in Printout::ALL.into_iter().filter(|p| p.menu() == Some(*name)) {
                            if ui.button(tl!(report.name())).clicked() {
                                self.show_report(crate::report_view::Shown::BuiltIn(report));
                            }
                        }
                    });
                }
            });
        }
    }

    fn plan_report_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            menu(ui, icons::REPORT, tl!("Custom"), |ui| self.custom_reports_menu(ui));
            if button(
                ui,
                icons::STATISTICS,
                true,
                tl!("Project Statistics…"),
                tl!("Dates, duration, work and cost in all, against the baseline"),
                None,
            ) {
                self.statistics_open = true;
            }
            if button(ui, icons::COMPARE, true, tl!("Compare Projects…"), tl!("How this plan differs from an earlier version of it"), None) {
                self.file_request = Some(files::FileRequest::Compare);
            }
        });
    }

    fn properties_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::INFO, true, tl!("Project Information…"), tl!("The date the project is scheduled from"), None) {
                self.open_project_dates();
            }
            if button(ui, icons::PROPERTIES, true, tl!("Project Properties…"), tl!("Its subject, author, manager, company and category"), None) {
                self.commit_editing();
                self.status.clear();
                self.properties = Some(self.session.project.properties.clone());
            }
            if button(
                ui,
                icons::BETWEEN,
                true,
                tl!("Links Between Projects…"),
                tl!("See how the tasks of other plans are there now, and what follows this one there"),
                None,
            ) {
                self.external = Some(external::ExternalForm::List(None));
            }
        });
    }

    fn help_group(&mut self, ui: &mut Ui) {
        if button(ui, icons::PROBLEM, true, tl!("Report a Problem…"), tl!("Tell the ProjectCraft team what went wrong"), None) {
            self.open_problem();
        }
        if self.has_updates() && button(ui, icons::UPDATES, true, tl!("Check for Updates"), tl!("Ask whether a new version is out"), None) {
            self.check_for_updates();
        }
        if button(ui, icons::ABOUT, true, tl!("About"), tl!("The version, the licence and the project's pages"), None) {
            self.open_about();
        }
    }

    fn proofing_group(&mut self, ui: &mut Ui) {
        let tip = tl!("Find words that may be misspelt in names, notes and custom text fields");
        if button(ui, icons::SPELLING, true, tl!("Spelling…"), tip, Some(&crate::spelling_view::SPELLING)) {
            self.open_spelling();
        }
    }

    fn working_time_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::WORKING_TIME, true, tl!("Change Working Time…"), "", None) {
                self.open_change_working_time();
            }
            if button(ui, icons::SETTINGS, true, tl!("Options…"), "", None) {
                self.open_project_options();
            }
            if button(ui, icons::MOVE_PROJECT, true, tl!("Move Project…"), tl!("Move the plan and the dates typed on its tasks"), None) {
                self.open_move_project();
            }
        });
    }

    fn fields_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::FIELDS, true, tl!("Custom Fields…"), "", None) {
                self.open_custom_fields();
            }
            if button(ui, icons::CODES, true, tl!("WBS Codes…"), tl!("How tasks are numbered, and numbering them again"), None) {
                self.open_wbs_codes();
            }
        });
    }

    fn baseline_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::BASELINE, true, tl!("Set Baseline…"), tl!("Save the current schedule to compare against"), None) {
                self.open_baseline(false);
            }
            if button(ui, icons::INTERIM, true, tl!("Set Interim Plan…"), tl!("Keep dates in Start1 and Finish1 to Start10 and Finish10"), None) {
                self.open_interim();
            }
            let any = self.session.project.tasks.iter().any(|t| !t.baselines.is_empty());
            if button(ui, icons::CLEAR_BASELINE, any, tl!("Clear Baseline…"), "", None) {
                self.open_baseline(true);
            }
        });
    }

    fn status_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            if button(ui, icons::STATUS_DATE, true, tl!("Status Date…"), tl!("The date progress is reported as of"), None) {
                self.open_status_date();
            }
            if button(ui, icons::UPDATE, true, tl!("Update Project…"), tl!("Mark the work scheduled up to the status date as done"), None) {
                self.open_update_project();
            }
            if button(ui, icons::STATISTICS, true, tl!("Progress Records…"), tl!("Keep what the plan says on a status date, to compare later"), None)
            {
                self.open_records();
            }
        });
    }

    fn chain_group(&mut self, ui: &mut Ui) {
        let on = self.session.project.chain_plan().is_some();
        ui.vertical(|ui| {
            let tip = tl!("Shorten tasks to their focused durations and protect the finish with buffers");
            let (name, tip) = if on { (tl!("Critical Chain Off"), tl!("Put the tasks back as they were")) } else { (tl!("Critical Chain On"), tip) };
            if button(ui, icons::CHAIN, true, name, tip, None) {
                self.toggle_chain();
            }
            if button(ui, icons::OPTIONS, true, tl!("Critical Chain Options…"), tl!("How buffers are sized, and what they are"), None) {
                self.open_chain_options();
            }
        });
        ui.vertical(|ui| {
            if button(ui, icons::SIMULATE, true, tl!("Simulate Finish…"), tl!("How likely each finish date is"), None) {
                self.open_simulation();
            }
        });
    }

    fn views(&mut self, ui: &mut Ui, views: &[(View, &str, Icon)]) {
        for some in views.chunks(ROWS) {
            ui.vertical(|ui| {
                for (view, label, icon) in some {
                    let r = ui.add(Button::selectable(self.view == *view, (icons::atom(*icon), tl!(label))).min_size(Vec2::new(0.0, ROW_H)));
                    let typed = !egui::containers::menu::is_in_menu(ui) && lettered(ui, &r, tl!(label), Letters::Buttons, true);
                    if r.clicked() || typed {
                        self.set_view(*view);
                    }
                }
            });
        }
    }

    fn task_views_group(&mut self, ui: &mut Ui) {
        self.views(
            ui,
            &[
                (View::GanttChart, "Gantt Chart", icons::GANTT),
                (View::TrackingGantt, "Tracking Gantt", icons::TRACKING),
                (View::TaskUsage, "Task Usage", icons::USAGE),
                (View::Calendar, "Calendar", icons::MONTH),
                (View::Network, "Network Diagram", icons::NETWORK),
                (View::FeverChart, "Fever Chart", icons::FEVER),
            ],
        );
        ui.vertical(|ui| {
            menu(ui, icons::GANTT, tl!("Other Views"), |ui| {
                for (view, label, icon) in [
                    (View::TaskSheet, "Task Sheet", icons::TABLE),
                    (View::LevelingGantt, "Leveling Gantt", icons::LEVELING_GANTT),
                    (View::MultipleBaselines, "Multiple Baselines Gantt", icons::BASELINES),
                    (View::DescriptiveNetwork, "Descriptive Network Diagram", icons::NETWORK),
                    (View::Relationships, "Relationship Diagram", icons::LINK),
                ] {
                    if ui.add(Button::selectable(self.view == view, (icons::atom(icon), tl!(label)))).clicked() {
                        self.set_view(view);
                        ui.close();
                    }
                }
            });
        });
    }

    fn resource_views_group(&mut self, ui: &mut Ui) {
        self.views(
            ui,
            &[
                (View::ResourceSheet, "Resource Sheet", icons::PEOPLE_SHEET),
                (View::ResourceUsage, "Resource Usage", icons::USAGE),
                (View::ResourceGraph, "Resource Graph", icons::GRAPH),
                (View::TeamPlanner, "Team Planner", icons::TEAM),
            ],
        );
    }

    fn rows_group(&mut self, ui: &mut Ui) {
        ui.add_enabled_ui(self.view.shows_tasks(), |ui| self.arrange_menus(ui));
    }

    fn columns_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            ui.add_enabled_ui(self.view.is_gantt() || self.view == View::ResourceSheet, |ui| {
                menu(ui, icons::TABLE, tl!("Table"), |ui| self.table_menu(ui));
            });
            let entry = self.view.is_gantt() && self.table == tracking::Table::Entry;
            if button(ui, icons::COLUMNS, entry, tl!("Columns…"), tl!("Show or hide the Entry table's columns"), None) {
                self.open_columns();
            }
            menu(ui, icons::SAVED_VIEW, tl!("Saved Views"), |ui| self.saved_views_menu(ui));
        });
    }

    fn zoom_group(&mut self, ui: &mut Ui) {
        // "Ctrl+=" rather than egui's "Ctrl+Equals".
        let keys = |key: Key, sign: &str| ui.ctx().format_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, key)).replace(key.name(), sign);
        let (in_keys, out_keys) = (keys(Key::Equals, "="), keys(Key::Minus, "-"));
        let (w, timed) = (self.timescale_w(), self.view.is_timed());
        ui.vertical(|ui| {
            if button(ui, icons::ZOOM_IN, timed && w < timescale::MAX_DAY_W, tl!("Zoom In"), &in_keys, None) {
                self.zoom(true);
            }
            if button(ui, icons::ZOOM_OUT, timed && w > timescale::MIN_DAY_W, tl!("Zoom Out"), &out_keys, None) {
                self.zoom(false);
            }
            ui.add_enabled_ui(timed, |ui| menu(ui, icons::TIMESCALE, tl!("Timescale"), |ui| self.timescale_menu(ui)));
        });
        if timed {
            self.zoom_control(ui);
        }
    }

    fn timescale_menu(&mut self, ui: &mut Ui) {
        let current = timescale::Preset::of(self.timescale_w());
        for preset in timescale::Preset::ALL {
            if ui.radio(current == preset, tl!(preset.label())).clicked() {
                self.set_timescale(preset);
                ui.close();
            }
        }
        ui.separator();
        let ids = self.sel.ids(&self.order());
        for (label, days) in [("Zoom to Entire Project", self.days_of(None)), ("Zoom to Selected Tasks", self.days_of(Some(&ids)))] {
            if ui.add_enabled(self.view.is_gantt() && days.is_some(), Button::new(tl!(label))).clicked() {
                self.zoom_to = days;
                ui.close();
            }
        }
    }

    fn show_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            menu(ui, icons::TIMELINE, tl!("Timeline"), |ui| self.timeline_menu(ui));
            ui.checkbox(&mut self.details_open, tl!("Details")).on_hover_text(tl!("The selected task or resource, under the view"));
            let mut show = self.session.project.show_summary;
            let summary = egui::Checkbox::new(&mut show, tl!("Project Summary Task"));
            if ui.add_enabled(self.view.is_gantt(), summary).on_hover_text(tl!("Show the whole project as row 0")).changed() {
                self.run("view.setProjectSummary", json!({"show": show}));
            }
        });
    }

    /// What the bars show.
    fn bars_group(&mut self, ui: &mut Ui) {
        let g = self.session.project.gantt;
        let all = [
            ("critical", "Critical Tasks", g.critical),
            ("slack", "Slack", g.slack),
            ("late", "Late Tasks", g.late),
            ("baseline", "Baseline", g.baseline),
            ("slippage", "Slippage", g.slippage),
            ("links", "Links", g.links),
            ("rollUp", "Roll Up Folded Summaries", g.roll_up),
        ];
        for some in all.chunks(ROWS) {
            ui.vertical(|ui| {
                for &(key, label, mut on) in some {
                    if tick(ui, &mut on, tl!(label)) {
                        self.run("view.setGanttFormat", json!({key: on}));
                    }
                }
            });
        }
    }

    fn styles_group(&mut self, ui: &mut Ui) {
        ui.vertical(|ui| {
            let g = self.session.project.gantt;
            let mut run = None;
            menu(ui, icons::BASELINE, tl!("Baseline Shown"), |ui| {
                for slot in 0..projectcraft_engine::model::BASELINE_SLOTS {
                    let used = self.session.project.baseline_used(slot, None) || g.baseline_shown == slot;
                    if ui.add_enabled(used, egui::RadioButton::new(g.baseline_shown == slot, tracking::slot_name(slot))).clicked() {
                        run = Some(json!({"baselineShown": slot}));
                    }
                }
            });
            menu(ui, icons::BAR_TEXT, tl!("Text beside bars"), |ui| {
                for text in projectcraft_engine::model::BarText::ALL {
                    if ui.radio(g.text == text, tl!(text.name())).clicked() {
                        run = Some(json!({"barText": text.name()}));
                    }
                }
            });
            if button(ui, icons::BAR_STYLES, true, tl!("Bar and Text Styles…"), "", None) {
                self.bar_styles = Some(g);
            }
            if let Some(v) = run {
                self.run("view.setGanttFormat", v);
            }
        });
    }

    /// Which of the tasks linked to the selected one are coloured.
    fn path_group(&mut self, ui: &mut Ui) {
        menu(ui, icons::PATH, tl!("Task Path"), |ui| self.path_menu(ui)).on_hover_text(tl!("Colour the tasks linked to the selected one"));
    }
}
