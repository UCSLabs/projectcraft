//! Resource ▸ Share Resources…, Refresh from Pool, Update Pool… and Stop Sharing…. The pool's file is
//! read or written only here, when asked; the plan keeps its name, and this computer where it is.

use std::path::{Path, PathBuf};

use egui::RichText;
use projectcraft_engine::{PoolChange, Session};
use serde_json::json;

use crate::files::FileRequest;
use crate::import_report::file_name;
use crate::theme::Tokens;
use crate::{App, i18n};

/// The most names listed before the rest are counted.
const MAX_LISTED: usize = 200;

/// What the pool is wanted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Share,
    Refresh,
    Update,
    Stop,
}

pub(crate) enum PoolForm {
    Share {
        path: Option<PathBuf>,
        plan_wins: bool,
    },
    /// What updating would write, and whether this plan is a copy of the one the pool knows.
    Update {
        change: PoolChange,
        copy: Option<bool>,
    },
    /// Where the pool is if it was found, the name this plan's work is under there or why it can't be
    /// read, and whether to take that work out.
    Stop {
        path: Option<PathBuf>,
        known: Result<Option<String>, String>,
        take_out: bool,
    },
    /// Resources here that the pool lacks.
    Missing(Vec<String>),
}

fn names(ui: &mut egui::Ui, title: &str, names: &[String], t: &Tokens) {
    if names.is_empty() {
        return;
    }
    ui.label(RichText::new(title).strong());
    for name in names.iter().take(MAX_LISTED) {
        ui.add(egui::Label::new(name).truncate());
    }
    if let Some(more) = names.len().checked_sub(MAX_LISTED).filter(|n| *n > 0) {
        ui.label(RichText::new(i18n::fmt(tl!("and {n} more"), &[("n", &more.to_string())])).color(t.text_dim));
    }
    ui.add_space(6.0);
}

impl App {
    /// The list of pools, if it changed since the last call (for the shell to persist).
    pub fn take_pools_changed(&mut self) -> Option<&[PathBuf]> {
        std::mem::take(&mut self.pools_changed).then_some(self.pools.as_slice())
    }

    /// Where the pool this plan shares is: where it was last looked at, beside the plan, or where
    /// this computer last knew one of its name.
    fn pool_place(&mut self) -> Option<PathBuf> {
        let file = self.session.project.pool.as_ref()?.file.clone();
        self.session.set_folder(self.path.as_deref().and_then(Path::parent));
        let kept = || self.pools.iter().find(|p| file_name(p).eq_ignore_ascii_case(&file) && projectcraft_engine::disk::is_file(p)).cloned();
        self.session.plan_path(&file).or_else(kept)
    }

    fn remember_pool(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        crate::push_recent(&mut self.pools, &path);
        self.pools_changed = true;
    }

    pub(crate) fn open_share(&mut self) {
        let plan_wins = self.session.project.pool.as_ref().is_some_and(|l| l.plan_wins);
        self.pool_form = Some(PoolForm::Share { path: self.pool_place(), plan_wins });
    }

    /// Does `step` with the pool where it was found, or asks where it is.
    pub(crate) fn pool_step(&mut self, step: Step) {
        // What is still being typed in a cell is part of the plan.
        if !self.settle_editing() {
            return;
        }
        match self.pool_place() {
            Some(path) => self.pool_picked(step, path),
            None if step == Step::Stop => self.pool_form = Some(PoolForm::Stop { path: None, known: Ok(None), take_out: false }),
            None => self.file_request = Some(FileRequest::SharedPool(step)),
        }
    }

    pub(crate) fn pool_picked(&mut self, step: Step, path: PathBuf) {
        if self.is_open_plan(&path) {
            return;
        }
        match step {
            Step::Share => {
                let wins = matches!(self.pool_form, Some(PoolForm::Share { plan_wins: true, .. }));
                self.pool_form = Some(PoolForm::Share { path: Some(path), plan_wins: wins });
            }
            Step::Refresh => _ = self.refresh_pool("project.refreshPool", json!({"path": path.display().to_string()}), &path),
            Step::Update => self.look_at_pool(&path, None),
            Step::Stop => {
                let known = Session::open_any(&path).map(|pool| self.session.project.known_as(&pool.project)).map_err(|e| e.to_string());
                self.pool_form = Some(PoolForm::Stop { path: Some(path), known, take_out: false });
            }
        }
    }

    /// Whether it was done; else the status says why.
    fn refresh_pool(&mut self, command: &str, params: serde_json::Value, path: &Path) -> bool {
        if !self.run(command, params) {
            self.status = i18n::fmt(tl!("Couldn't use the resource pool: {error}"), &[("error", &self.status)]);
            return false;
        }
        self.remember_pool(path);
        let (plans, missing) = self.session.pool_refresh().map(|f| (f.plans.len(), f.missing.clone())).unwrap_or_default();
        self.status = i18n::fmt(
            tl!("Up to date with {path}; work of other plans counted: {n}"),
            &[("path", &path.display().to_string()), ("n", &plans.to_string())],
        );
        self.pool_form = (!missing.is_empty()).then_some(PoolForm::Missing(missing));
        true
    }

    /// Shows what updating the pool would write. The plan is saved first, so that the pool never has
    /// work, or an ID, that no file does.
    fn look_at_pool(&mut self, path: &Path, copy: Option<bool>) {
        let own = self.path.as_deref().filter(|_| !self.is_dirty()).map(file_name);
        let Some(name) = own else {
            self.status = tl!("Save this plan first: the pool is given the work that is in its file").to_owned();
            return;
        };
        if self.path.as_deref().is_some_and(projectcraft_engine::is_xml) {
            self.status = tl!("Save this plan as a .projectcraft file first: Microsoft Project XML doesn't keep which pool it shares").to_owned();
            return;
        }
        let known_as = if copy == Some(true) { "copy" } else { "renamed" };
        if self.run("project.checkPool", json!({"path": path.display().to_string(), "name": name, "as": known_as})) {
            self.pool_form = self.session.pool_change().cloned().map(|change| PoolForm::Update { change, copy });
        } else {
            self.status = i18n::fmt(tl!("Couldn't use the resource pool: {error}"), &[("error", &self.status)]);
        }
    }

    /// Whether it was written.
    fn update_pool(&mut self, change: &PoolChange, copy: Option<bool>) -> bool {
        let Some(own) = self.path.clone() else { return false };
        // Undo works behind the form: what is written is what was shown, and is in the plan's file.
        self.look_at_pool(&change.path, copy);
        match &self.pool_form {
            Some(PoolForm::Update { change: now, .. }) if now == change => self.pool_form = None,
            Some(_) => {
                self.status = tl!("What would be written has changed: look again").to_owned();
                return false;
            }
            None => return false,
        }
        let mut params = json!({"path": change.path.display().to_string(), "name": file_name(&own), "seen": change.version});
        if let (Some(copy), Some(o)) = (copy, params.as_object_mut()) {
            o.insert("as".into(), json!(if copy { "copy" } else { "renamed" }));
        }
        let id = self.session.project.plan_id;
        self.session.set_locks(self.lock_dir().map(Path::to_path_buf));
        self.session.set_own_file(Some(own.clone()).zip(self.own_mark));
        let done = self.run("project.updatePool", params);
        // A copy was saved with an ID of its own, whatever became of the pool.
        if self.session.project.plan_id != id
            && let Some((_, mark)) = self.session.own_file().cloned()
        {
            self.written(&own, None, mark);
        }
        if !done {
            return false;
        }
        self.remember_pool(&change.path);
        self.status = i18n::fmt(tl!("{path} updated"), &[("path", &change.path.display().to_string())]);
        true
    }

    fn stop_sharing(&mut self, path: Option<&Path>) -> bool {
        if let Some(path) = path {
            let name = self.path.as_deref().map(file_name).unwrap_or_default();
            self.session.set_locks(self.lock_dir().map(Path::to_path_buf));
            // The form says which plan's work it is.
            if !self.run("project.leavePool", json!({"path": path.display().to_string(), "name": name, "as": "renamed"})) {
                return false;
            }
        }
        let done = self.run("project.stopSharing", json!({}));
        if done {
            self.status = tl!("No longer sharing a resource pool; the resources stay in this plan").to_owned();
        }
        done
    }

    pub(crate) fn pool_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.pool_form.take() else { return };
        let t = Tokens::get(ctx);
        let modal = egui::Modal::new(egui::Id::unique("pool")).show(ctx, |ui| {
            ui.set_width(520.0_f32.min(ctx.content_rect().width() - 60.0));
            let height = (ctx.content_rect().height() - 320.0).max(120.0);
            match &mut form {
                PoolForm::Share { path, plan_wins } => self.share_form(ui, &t, path.as_deref(), plan_wins),
                PoolForm::Update { change, copy } => self.update_form(ui, &t, height, change, copy),
                PoolForm::Stop { path, known, take_out } => self.stop_form(ui, &t, path.as_deref(), known, take_out),
                PoolForm::Missing(missing) => {
                    ui.heading(tl!("Not in the Pool"));
                    ui.label(tl!("These resources of this plan aren't in the pool. Nothing was deleted; Update Pool adds them there."));
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| names(ui, "", missing, &t));
                    ui.button(tl!("Close")).clicked()
                }
            }
        });
        // One done may have left another in its place.
        if !modal.inner && !modal.should_close() && self.pool_form.is_none() {
            self.pool_form = Some(form);
        }
    }

    fn share_form(&mut self, ui: &mut egui::Ui, t: &Tokens, path: Option<&Path>, plan_wins: &mut bool) -> bool {
        ui.heading(tl!("Share Resources"));
        ui.label(tl!(
            "The pool is a plan that keeps the resources several plans share, and the work each gives them. It is read or written only when you ask."
        ));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(tl!("Pool")).strong());
            if ui.button(tl!("Choose…")).clicked() {
                self.file_request = Some(FileRequest::SharedPool(Step::Share));
            }
        });
        ui.label(path.map_or_else(|| RichText::new(tl!("None chosen")).color(t.text_dim), |p| RichText::new(p.display().to_string())));
        ui.add_space(8.0);
        ui.label(RichText::new(tl!("Where a resource differs")).strong());
        ui.radio_value(plan_wins, false, tl!("The pool wins"));
        ui.radio_value(plan_wins, true, tl!("This plan wins"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(path.is_some(), egui::Button::new(tl!("Share"))).clicked()
                && let Some(path) = path
                && self.refresh_pool("project.shareResources", json!({"path": path.display().to_string(), "planWins": *plan_wins}), path)
            {
                return true;
            }
            let cancel = ui.button(tl!("Cancel")).clicked();
            ui.label(RichText::new(&self.status).color(t.text_dim));
            cancel
        })
        .inner
    }

    fn update_form(&mut self, ui: &mut egui::Ui, t: &Tokens, height: f32, change: &PoolChange, copy: &mut Option<bool>) -> bool {
        ui.heading(tl!("Update Resource Pool"));
        ui.label(i18n::fmt(
            tl!("This will be written to {path}. It can't be undone from this plan."),
            &[("path", &change.path.display().to_string())],
        ));
        ui.add_space(8.0);
        let u = &change.update;
        let p = &self.session.project;
        let hours = |m: i64| crate::assign::work_text(m, p);
        ui.label(i18n::fmt(
            tl!("This plan's work there: {now}, of {n} resources (it was {was})"),
            &[("now", &hours(u.work.1)), ("n", &u.people.to_string()), ("was", &hours(u.work.0))],
        ));
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            names(ui, tl!("Resources added"), &u.added, t);
            names(ui, tl!("Resources changed to be as here"), &u.changed, t);
        });
        if let Some(known) = &change.other_name {
            ui.label(RichText::new(i18n::fmt(tl!("The pool knows this plan as {file}."), &[("file", known)])).strong());
            let renamed = ui.radio_value(copy, Some(false), tl!("It was renamed: replace the work kept there under that name"));
            let copied = ui.radio_value(copy, Some(true), tl!("It is a copy: both are plans of their own, and the work of both counts"));
            if renamed.changed() || copied.changed() {
                self.look_at_pool(&change.path, *copy);
            }
            ui.add_space(6.0);
        }
        ui.horizontal(|ui| {
            let ready = change.other_name.is_none() || copy.is_some();
            if ui.add_enabled(ready, egui::Button::new(tl!("Update the Pool"))).clicked() && self.update_pool(change, *copy) {
                return true;
            }
            let cancel = ui.button(tl!("Cancel")).clicked();
            ui.label(RichText::new(&self.status).color(t.text_dim));
            cancel
        })
        .inner
    }

    fn stop_form(&mut self, ui: &mut egui::Ui, t: &Tokens, path: Option<&Path>, known: &Result<Option<String>, String>, take_out: &mut bool) -> bool {
        ui.heading(tl!("Stop Sharing Resources"));
        ui.label(tl!("The resources stay in this plan. The work of the other plans is no longer counted."));
        ui.add_space(6.0);
        let own = self.path.as_deref().map(file_name).unwrap_or_default();
        match (path, known) {
            (None, _) => {
                ui.label(tl!("The pool wasn't found, so this plan's work stays in it."));
                if ui.button(tl!("Find the Pool…")).clicked() {
                    self.file_request = Some(FileRequest::SharedPool(Step::Stop));
                }
            }
            (Some(_), Err(e)) => {
                let text = i18n::fmt(tl!("The pool can't be read, so this plan's work stays in it: {error}"), &[("error", e)]);
                ui.label(RichText::new(text).color(t.warning));
            }
            (Some(_), Ok(None)) => _ = ui.label(RichText::new(tl!("The pool has none of this plan's work.")).color(t.text_dim)),
            (Some(p), Ok(Some(known))) => {
                ui.checkbox(take_out, tl!("Take this plan's work out of the pool too"));
                ui.label(RichText::new(p.display().to_string()).color(t.text_dim));
                if *known != own {
                    let text = tl!("It is kept there as {file}. Leave it if that is another plan, which this one is a copy of.");
                    ui.label(RichText::new(i18n::fmt(text, &[("file", known)])).color(t.warning));
                }
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button(tl!("Stop Sharing")).clicked() && self.stop_sharing(path.filter(|_| *take_out)) {
                return true;
            }
            let cancel = ui.button(tl!("Cancel")).clicked();
            ui.label(RichText::new(&self.status).color(t.text_dim));
            cancel
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use projectcraft_engine::sample;

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_all_by_label(label).last().unwrap().click();
        h.run_steps(4);
    }

    #[test]
    fn a_plan_shares_a_pool_updates_it_and_stops() {
        let dir = std::env::temp_dir().join(format!("projectcraft-pool-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pools")).unwrap();
        let (own, pool) = (dir.join("Move.projectcraft"), dir.join("pools").join("People.projectcraft"));
        let empty = Session::new(projectcraft_engine::model::Project::new("People", "2026-11-02".parse().unwrap()));
        empty.save_to(&pool).unwrap();
        sample().save_to(&own).unwrap();
        let app = App::new(Session::open(&own).unwrap(), Some(own.clone()));
        let mut h = Harness::builder().with_size(egui::vec2(1400.0, 800.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        for label in ["Resource", "Share Resources…", "Choose…"] {
            click(&mut h, label);
        }
        let ask = FileRequest::SharedPool(Step::Share);
        assert_eq!(h.state_mut().take_file_request(), Some(ask));
        h.state_mut().file_picked(ask, Some(own.clone()));
        assert!(h.state().status.contains("the open plan"));
        h.state_mut().file_picked(ask, Some(dir.join("none.projectcraft")));
        h.run_steps(3);
        click(&mut h, "Share");
        assert!(h.state().pool_form.is_some() && h.state().status.starts_with("Couldn't use"), "{}", h.state().status);
        h.state_mut().file_picked(ask, Some(pool.clone()));
        h.run_steps(3);
        click(&mut h, "Share");
        assert!(h.state().session.project.pool.is_some(), "{}", h.state().status);
        // It is empty: what it lacks is listed.
        assert!(matches!(&h.state().pool_form, Some(PoolForm::Missing(m)) if !m.is_empty()));
        click(&mut h, "Close");
        assert_eq!(h.state_mut().take_pools_changed().map(<[_]>::len), Some(1));

        // Not before it is saved; and found again where it was, in another session.
        h.state_mut().pool_step(Step::Update);
        assert!(h.state().status.starts_with("Save this plan first") && h.state().pool_form.is_none());
        h.state_mut().write_file(&own).unwrap();
        let before = std::fs::read(&pool).unwrap();
        h.state_mut().session = Session::open(&own).unwrap();
        h.state_mut().pool_step(Step::Update);
        h.run_steps(3);
        assert_eq!(std::fs::read(&pool).unwrap(), before, "shown first");
        assert!(h.query_by_label("Resources added").is_some());
        // Undone behind the form: not what was shown, nor in the plan's file.
        assert!(h.state_mut().run("task.rename", json!({"id": 1, "name": "Other"})));
        click(&mut h, "Update the Pool");
        assert!(h.state().status.starts_with("Save this plan first") && h.state().pool_form.is_some(), "{}", h.state().status);
        // Saved since, with other work: shown anew.
        assert!(h.state_mut().run("task.setDuration", json!({"id": 2, "duration": 30})));
        h.state_mut().write_file(&own).unwrap();
        click(&mut h, "Update the Pool");
        assert!(h.state().status.starts_with("What would be written") && h.state().pool_form.is_some(), "{}", h.state().status);
        assert_eq!(std::fs::read(&pool).unwrap(), before);
        // The pool has changed since: that is shown anew too, and can then be done.
        let mut other = Session::open(&pool).unwrap();
        other.run("task.add", &json!({"name": "Upkeep", "duration": 1})).unwrap();
        other.save_to(&pool).unwrap();
        click(&mut h, "Update the Pool");
        assert!(h.state().status.starts_with("What would be written") && h.state().pool_form.is_some(), "{}", h.state().status);
        click(&mut h, "Update the Pool");
        assert!(h.state().pool_form.is_none() && h.state().status.ends_with("updated"), "{}", h.state().status);
        assert!(!h.state().is_dirty() && Session::open(&pool).unwrap().project.is_pool());

        // A copy is asked about, and saved with an ID of its own.
        let copy = dir.join("Copy.projectcraft");
        std::fs::copy(&own, &copy).unwrap();
        let id = h.state().session.project.plan_id;
        h.state_mut().open_path(&copy);
        h.state_mut().pool_step(Step::Update);
        h.run_steps(3);
        click(&mut h, "Update the Pool");
        assert!(h.state().pool_form.is_some(), "it must be said which");
        let was = |h: &Harness<App>| matches!(&h.state().pool_form, Some(PoolForm::Update { change, .. }) if change.update.work.0 > 0);
        assert!(was(&h));
        click(&mut h, "It is a copy: both are plans of their own, and the work of both counts");
        assert!(!was(&h), "the other's work stays: this is beside it");
        // Its file changed by someone else meanwhile: neither is written over.
        let (mine, theirs, held) = (std::fs::read(&copy).unwrap(), b"theirs".to_vec(), std::fs::read(&pool).unwrap());
        std::fs::write(&copy, &theirs).unwrap();
        click(&mut h, "Update the Pool");
        assert!(h.state().status.contains("has been changed since"), "{}", h.state().status);
        assert_eq!((std::fs::read(&copy).unwrap(), std::fs::read(&pool).unwrap()), (theirs, held));
        std::fs::write(&copy, mine).unwrap();
        click(&mut h, "Update the Pool");
        assert!(h.state().pool_form.is_none(), "{}", h.state().status);
        let there = Session::open(&copy).unwrap().project.plan_id;
        assert!(there.is_some() && there != id && !h.state().is_dirty());
        assert_eq!(Session::open(&pool).unwrap().project.other_plans.len(), 2);

        h.state_mut().pool_step(Step::Refresh);
        assert!(!h.state().session.project.other_plans.is_empty(), "{}", h.state().status);
        // One that can't be read isn't one without this plan's work.
        let good = std::fs::read(&pool).unwrap();
        std::fs::write(&pool, "{").unwrap();
        h.state_mut().pool_step(Step::Stop);
        h.run_steps(3);
        assert!(h.query_by_label_contains("The pool can't be read").is_some() && h.query_by_label_contains("has none of").is_none());
        click(&mut h, "Cancel");
        std::fs::write(&pool, good).unwrap();
        h.state_mut().pool_step(Step::Stop);
        h.run_steps(3);
        click(&mut h, "Take this plan's work out of the pool too");
        click(&mut h, "Stop Sharing");
        assert!(h.state().session.project.pool.is_none() && h.state().pool_form.is_none(), "{}", h.state().status);
        assert_eq!(Session::open(&pool).unwrap().project.other_plans.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
