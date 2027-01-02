//! Project ▸ Spelling… (F7): goes through the plan's texts and stops at each word it doesn't know.

use std::collections::BTreeSet;
use std::path::Path;

use egui::text::{CCursor, LayoutJob};
use egui::{Key, Modifiers, RichText, TextFormat};
use projectcraft_engine::model::{FieldTable, Misspelt, SpeltPart, SpeltParts, SpeltRow, SpeltText, spelling_key};
use serde_json::json;

use crate::theme::Tokens;
use crate::{App, i18n};

pub(crate) const SPELLING: egui::KeyboardShortcut = egui::KeyboardShortcut::new(Modifiers::NONE, Key::F7);
/// Letters shown on each side of the word in a long text.
const AROUND: usize = 60;

#[derive(Default)]
pub(crate) struct SpellForm {
    parts: SpeltParts,
    /// Those to pass over until it is closed.
    ignored: BTreeSet<String>,
    /// Where to go on from; none at the start.
    from: Option<(SpeltText, usize)>,
    /// The word it is at; none once all has been gone through.
    at: Option<Misspelt>,
    with: String,
    suggested: Vec<String>,
    message: String,
    /// The next frame puts the keyboard in the box.
    focus: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Do {
    Ignore,
    IgnoreAll,
    Change,
    ChangeAll,
    Add,
    /// What is checked was changed.
    Again,
}

/// Whether there is something to put in the word's place.
fn can_change(form: &SpellForm, at: &Misspelt) -> bool {
    !at.read_only && !form.with.trim().is_empty() && form.with.trim() != at.word
}

impl App {
    /// Where the owner's words are kept: for the plan open now, unless it is the sample, and those opened later.
    pub fn keep_words(&mut self, file: &Path, sample: bool) {
        self.words_file = Some(file.to_path_buf());
        self.session.set_words((!sample).then_some(file));
    }

    pub(crate) fn open_spelling(&mut self) {
        // What is still being typed in a cell is part of the plan.
        if !self.settle_editing() {
            return;
        }
        let read = self.session.load_words();
        if self.session.speller().is_none() {
            self.status = match self.session.project.options.spelling.english() {
                None => tl!("Spelling is off for this plan: choose a language in Options").to_owned(),
                Some(_) => read.err().map(|e| e.to_string()).unwrap_or_default(),
            };
            return;
        }
        let mut form = SpellForm::default();
        self.next_misspelt(&mut form);
        form.message = match read {
            Ok(None) => String::new(),
            Ok(Some(aside)) => i18n::fmt(
                tl!("Part of your dictionary couldn't be read. The rest is used, and the file is kept as {file}"),
                &[("file", &aside.display().to_string())],
            ),
            Err(e) => i18n::fmt(tl!("Your dictionary can't be read: {error}"), &[("error", &e.to_string())]),
        };
        self.spelling = Some(form);
    }

    /// Goes on to the next word, and shows its row.
    fn next_misspelt(&mut self, form: &mut SpellForm) {
        let Some(speller) = self.session.speller() else { return };
        form.at = self.session.project.misspelt(speller, form.parts, &form.ignored, form.from).next();
        form.message.clear();
        form.focus = true;
        let Some(at) = &form.at else { return };
        form.from = Some((at.at, at.range.start));
        form.suggested = if at.read_only { Vec::new() } else { speller.suggest(&at.word) };
        form.with = form.suggested.first().cloned().unwrap_or_else(|| at.word.clone());
        if let SpeltRow::Task(id) = at.at.row
            && self.order().contains(&id)
        {
            self.sel.select_only(id);
            self.reveal = Some(id);
        }
    }

    fn spell(&mut self, form: &mut SpellForm, what: Do) {
        if what == Do::Again {
            form.from = None;
            return self.next_misspelt(form);
        }
        let Some(at) = form.at.clone() else { return };
        let mut after = at.range.end;
        match what {
            Do::IgnoreAll => _ = form.ignored.insert(spelling_key(&at.word)),
            Do::Add => {
                if !self.run("spelling.addWord", json!({"word": at.word})) {
                    form.message = std::mem::take(&mut self.status);
                    return;
                }
            }
            Do::Change | Do::ChangeAll => {
                let with = form.with.trim().to_owned();
                let all = (what == Do::ChangeAll).then_some(form.parts);
                match self.session.respell(&at, &with, all) {
                    // What was put there isn't asked about.
                    Ok(end) => after = end,
                    Err(e) => {
                        form.message = e.to_string();
                        return;
                    }
                }
            }
            Do::Ignore | Do::Again => {}
        }
        form.from = Some((at.at, after));
        self.next_misspelt(form);
    }

    /// Where a text is, as the person sees it.
    fn spelt_where(&self, at: SpeltText) -> String {
        let p = &self.session.project;
        let (row, table) = match at.row {
            SpeltRow::Task(id) => {
                let n = p.row_of(id).unwrap_or(0).to_string();
                (i18n::fmt(tl!("Task {id}"), &[("id", &n)]), FieldTable::Task)
            }
            SpeltRow::Resource(id) => {
                let name = p.resource(id).map(|r| r.name.clone()).unwrap_or_default();
                (i18n::fmt(tl!("Resource {name}"), &[("name", &name)]), FieldTable::Resource)
            }
        };
        let part = match at.part {
            SpeltPart::Name => tl!("Name").to_owned(),
            SpeltPart::Notes => tl!("Notes").to_owned(),
            SpeltPart::Field(f) => p.field_name(table, f),
        };
        format!("{row} · {part}")
    }

    /// The word in what is around it.
    fn spelt_around(&self, at: &Misspelt, t: &Tokens) -> LayoutJob {
        let text = self.session.project.spelt_text(at.at).unwrap_or("");
        let (before, after) = (text.get(..at.range.start).unwrap_or(""), text.get(at.range.end..).unwrap_or(""));
        let first = before.char_indices().rev().take(AROUND).last().map_or(0, |(i, _)| i);
        let last = after.char_indices().nth(AROUND).map_or(after.len(), |(i, _)| i);
        let line = |s: &str| s.replace(['\n', '\r'], " ");
        let mut job = LayoutJob::default();
        let font = egui::FontId::proportional(14.0);
        let plain = TextFormat { font_id: font.clone(), color: t.text, ..Default::default() };
        let marked = TextFormat { underline: egui::Stroke::new(1.5, t.warning), ..plain.clone() };
        job.append(&format!("{}{}", if first > 0 { "…" } else { "" }, line(before.get(first..).unwrap_or(""))), 0.0, plain.clone());
        job.append(&at.word, 0.0, marked);
        job.append(&format!("{}{}", line(after.get(..last).unwrap_or("")), if last < after.len() { "…" } else { "" }), 0.0, plain);
        job
    }

    pub(crate) fn spelling_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.spelling.take() else { return };
        // An undo, or an assistant, may have changed the text: it is gone through again from its start.
        if let Some(at) = form.at.as_ref().filter(|at| !self.session.still_there(at)) {
            form.from = Some((at.at, 0));
            self.next_misspelt(&mut form);
        }
        let t = Tokens::get(ctx);
        let (mut what, mut close) = (None, false);
        let modal = egui::Modal::new(egui::Id::unique("spelling")).show(ctx, |ui| {
            ui.set_width(460.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.heading(tl!("Spelling"));
            ui.add_space(4.0);
            if let Some(at) = form.at.clone() {
                ui.label(RichText::new(self.spelt_where(at.at)).color(t.text_dim));
                ui.label(self.spelt_around(&at, &t));
                ui.add_space(8.0);
                if at.read_only {
                    ui.label(tl!("This text comes from another plan or a list, so it can't be changed here."));
                } else {
                    ui.horizontal(|ui| {
                        let label = ui.label(tl!("Change to"));
                        let r = ui.add(egui::TextEdit::singleline(&mut form.with).desired_width(260.0)).labelled_by(label.id);
                        if std::mem::take(&mut form.focus) {
                            r.request_focus();
                            // All of it, so that what is typed takes its place.
                            let mut state = egui::text_edit::TextEditState::load(ctx, r.id).unwrap_or_default();
                            let all = egui::text::CCursorRange::two(CCursor::new(0), CCursor::new(form.with.chars().count()));
                            state.cursor.set_char_range(Some(all));
                            state.store(ctx, r.id);
                        }
                        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            what = can_change(&form, &at).then_some(Do::Change);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        if form.suggested.is_empty() {
                            ui.label(RichText::new(tl!("No suggestions")).color(t.text_dim));
                        }
                        for s in &form.suggested {
                            if ui.selectable_label(*s == form.with, s).clicked() {
                                form.with.clone_from(s);
                            }
                        }
                    });
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let can = can_change(&form, &at);
                    for (name, on, does) in [
                        (tl!("Change"), can, Do::Change),
                        (tl!("Change All"), can, Do::ChangeAll),
                        (tl!("Ignore"), true, Do::Ignore),
                        (tl!("Ignore All"), true, Do::IgnoreAll),
                    ] {
                        if ui.add_enabled(on, egui::Button::new(name)).clicked() {
                            what = Some(does);
                        }
                    }
                    let keeps = self.session.words().is_some();
                    let tip = tl!("Your own words, for every plan on this computer");
                    if ui.add_enabled(keeps, egui::Button::new(tl!("Add to Dictionary"))).on_hover_text(tip).clicked() {
                        what = Some(Do::Add);
                    }
                });
            } else {
                ui.label(tl!("The spelling check is complete."));
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(tl!("Check"));
                let p = &mut form.parts;
                for (on, name) in [
                    (&mut p.tasks, tl!("Task names")),
                    (&mut p.resources, tl!("Resource names")),
                    (&mut p.notes, tl!("Notes")),
                    (&mut p.fields, tl!("Custom text fields")),
                ] {
                    if ui.checkbox(on, name).changed() {
                        what = Some(Do::Again);
                    }
                }
            });
            if !form.message.is_empty() {
                ui.label(RichText::new(&form.message).color(t.warning));
            }
            ui.add_space(6.0);
            close = ui.button(if form.at.is_some() { tl!("Cancel") } else { tl!("Close") }).clicked();
        });
        if let Some(what) = what {
            self.spell(&mut form, what);
        }
        if !close && !modal.should_close() {
            self.spelling = Some(form);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use projectcraft_engine::Session;
    use projectcraft_engine::model::Project;

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_all_by_label(label).last().unwrap().click();
        h.run_steps(4);
    }

    fn word(h: &Harness<App>) -> Option<String> {
        h.state().spelling.as_ref().and_then(|f| f.at.as_ref()).map(|m| m.word.clone())
    }

    #[test]
    fn a_shorter_or_longer_word_put_in_passes_over_nothing_after_it() {
        for (name, with, then) in [("Plasterrerrrr teh wals", "a", "teh"), ("Teh wals", "qqqqqqqq zzzz", "wals")] {
            let mut s = Session::new(Project::new("t", "2026-01-05".parse().unwrap()));
            s.run("task.add", &json!({"name": name})).unwrap();
            let mut app = App::new(s, None);
            app.open_spelling();
            let mut form = app.spelling.take().unwrap();
            form.with = with.into();
            app.spell(&mut form, Do::Change);
            assert_eq!(form.at.map(|m| m.word).as_deref(), Some(then), "{}", app.session.project.tasks[0].name);
        }
    }

    #[test]
    fn change_all_goes_on_after_the_word_where_one_before_it_changed_too() {
        let mut s = Session::new(Project::new("t", "2026-01-05".parse().unwrap()));
        s.run("task.add", &json!({"name": "Plasterrerrrr Plasterrerrrr teh"})).unwrap();
        let mut app = App::new(s, None);
        app.open_spelling();
        let mut form = app.spelling.take().unwrap();
        app.spell(&mut form, Do::Ignore);
        form.with = "a".into();
        app.spell(&mut form, Do::ChangeAll);
        assert_eq!((app.session.project.tasks[0].name.as_str(), form.at.map(|m| m.word).as_deref()), ("A A teh", Some("teh")));
    }

    #[test]
    fn enter_puts_nothing_in_place_of_a_word_and_an_undo_finds_the_word_again() {
        let mut s = Session::new(Project::new("t", "2026-01-05".parse().unwrap()));
        s.run("task.add", &json!({"name": "cat wals"})).unwrap();
        s.run("task.rename", &json!({"id": 1, "name": "teh wals"})).unwrap();
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 800.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), App::new(s, None));
        h.run_steps(3);
        h.key_press(Key::F7);
        h.run_steps(4);
        assert_eq!(word(&h).as_deref(), Some("teh"));
        h.state_mut().spelling.as_mut().unwrap().with.clear();
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(4);
        assert_eq!((h.state().session.project.tasks[0].name.as_str(), word(&h).as_deref()), ("teh wals", Some("teh")));
        h.state_mut().run("edit.undo", json!({}));
        h.run_steps(4);
        assert_eq!(word(&h).as_deref(), Some("wals"));
        click(&mut h, "walls");
        click(&mut h, "Change");
        assert_eq!(h.state().session.project.tasks[0].name, "cat walls");
    }

    #[test]
    fn the_sample_has_no_words_of_the_owners_and_a_plan_opened_after_it_has() {
        let mut app = App::new(projectcraft_engine::sample(), None);
        app.keep_words(Path::new("words.txt"), true);
        assert!(app.session.words().is_none());
        app.start_new(Session::new(Project::new("t", "2026-01-05".parse().unwrap())));
        assert!(app.session.words().is_some());
    }

    #[test]
    fn the_plan_is_gone_through_word_by_word() {
        let mut s = Session::new(Project::new("t", "2026-01-05".parse().unwrap()));
        for name in ["Paint teh wals", "Clean teh floor", "Storytold", "Storytold visit"] {
            s.run("task.add", &json!({"name": name})).unwrap();
        }
        s.run("resource.add", &json!({"name": "Plasterrer"})).unwrap();
        let words = std::env::temp_dir().join(format!("projectcraft-spelling-ui-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&words);
        let mut app = App::new(s, None);
        app.keep_words(&words, false);
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 800.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        h.key_press(Key::F7);
        h.run_steps(4);
        assert_eq!(word(&h).as_deref(), Some("teh"));
        assert!(h.query_by_label_contains("Task 1").is_some());
        h.state_mut().spelling.as_mut().unwrap().with = "the".into();
        h.run_steps(2);
        click(&mut h, "Change All");
        assert_eq!((word(&h).as_deref(), h.state().session.project.tasks[1].name.as_str()), (Some("wals"), "Clean the floor"));
        h.event(egui::Event::Text("walls".into()));
        h.run_steps(2);
        assert_eq!(h.state().spelling.as_ref().unwrap().with, "walls", "typed in place of what was suggested");
        click(&mut h, "Ignore");
        assert_eq!(word(&h).as_deref(), Some("Storytold"));
        click(&mut h, "Add to Dictionary");
        assert_eq!(std::fs::read_to_string(&words).unwrap(), "Storytold\n");
        assert_eq!(word(&h).as_deref(), Some("Plasterrer"), "known in the next task too");
        click(&mut h, "Plasterer");
        click(&mut h, "Change");
        assert_eq!((word(&h), h.state().session.project.resources[0].name.as_str()), (None, "Plasterer"));
        assert!(h.query_by_label("The spelling check is complete.").is_some());
        // The one passed over once is asked about again in a new check, and not where it is left out.
        click(&mut h, "Close");
        assert!(h.state().spelling.is_none());
        h.key_press(Key::F7);
        h.run_steps(4);
        assert_eq!(word(&h).as_deref(), Some("wals"));
        click(&mut h, "Task names");
        assert_eq!(word(&h), None);
        click(&mut h, "Close");
        h.state_mut().run("project.setOptions", json!({"spelling": "Off"}));
        h.key_press(Key::F7);
        h.run_steps(4);
        assert!(h.state().spelling.is_none() && h.state().status.starts_with("Spelling is off"), "{}", h.state().status);
        std::fs::remove_file(words).unwrap();
    }
}
