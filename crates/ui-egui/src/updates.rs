//! Telling of a new version, and installing it where that is safe. The shell asks GitHub, downloads and installs
//! ([`App::take_update_ask`]); what it may do by itself is decided here, by what the owner said. An assistant can
//! ask for a check while the daily one is on, and for nothing else.

use egui::{RichText, Ui};
use projectcraft_engine::model::update::{Release, Version};

use crate::theme::Tokens;
use crate::{App, i18n};

const A_DAY: u64 = 86_400;
/// After a check that came to nothing.
const AN_HOUR: u64 = 3_600;
/// In how many runs the daily check is asked about, until it is answered.
const ASKED_MOST: u32 = 3;

/// What the shell knows of this copy.
#[derive(Clone, Debug)]
pub struct UpdateCopy {
    pub running: Version,
    /// It can be replaced by a new one from here; the others are told of it only.
    pub installs: bool,
    /// The organisation switched updates off.
    pub off: bool,
    /// Never asks or checks by itself.
    pub development: bool,
    /// The version before this one, if it is kept.
    pub kept: Option<Version>,
    /// What was to be installed, or gone back to, when ProjectCraft last closed, and wasn't.
    pub not_installed: Option<Version>,
}

/// What the owner said, as the shell keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateSettings {
    /// Whether to check each day; `None` until answered.
    pub check: Option<bool>,
    pub automatic: bool,
    /// When it was last checked, in seconds since 1970.
    pub checked: u64,
    /// How many runs have asked.
    pub asked: u32,
    /// A version gone back from, or that couldn't be installed: never installed by itself again.
    pub skipped: Option<Version>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        UpdateSettings { check: None, automatic: true, checked: 0, asked: 0, skipped: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateSetting {
    Check(bool),
    Automatic(bool),
    Checked(u64),
    Asked(u32),
}

/// What to do once the window has closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// Install what is ready, and start again.
    Restart,
    GoBack,
}

/// Something for the shell to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateAsk {
    Keep(UpdateSetting),
    /// Ask for the newest release, and call [`App::update_checked`].
    Check,
    /// Download it, and call [`App::update_downloaded`]. What is downloaded is installed when the last window closes.
    Download(Release),
    /// Delete what was downloaded.
    Forget,
    /// Say whether this is the only window ([`App::leave`]).
    Leave(Leave),
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    /// Whether somebody asked for it, who is told whatever comes of it.
    Checking(bool),
    Downloading(Version),
    Ready(Version),
}

#[derive(Default)]
pub(crate) struct Updates {
    /// None where there are no updates (the browser version).
    copy: Option<UpdateCopy>,
    settings: UpdateSettings,
    now: u64,
    not_before: u64,
    stage: Stage,
    /// Newer than this one.
    found: Option<Release>,
    /// Said until it is closed.
    note: String,
    /// The bar was closed on what is ready.
    later: bool,
    asking: bool,
    going_back: bool,
    leaving: Option<Leave>,
    asks: Vec<UpdateAsk>,
}

/// What going back means for plans, for both places it is asked.
pub fn going_back_text(running: &Version, kept: &Version) -> String {
    i18n::fmt(
        tl!(
            "Plans saved by version {running} may not open in {kept}, or may lose settings it doesn't know when they are saved there. No copies of them are made."
        ),
        &[("running", &running.to_string()), ("kept", &kept.to_string())],
    )
}

impl Updates {
    fn keep(&mut self, setting: UpdateSetting) {
        match setting {
            UpdateSetting::Check(on) => self.settings.check = Some(on),
            UpdateSetting::Automatic(on) => self.settings.automatic = on,
            UpdateSetting::Checked(at) => self.settings.checked = at,
            UpdateSetting::Asked(n) => self.settings.asked = n,
        }
        self.asks.push(UpdateAsk::Keep(setting));
    }

    fn daily(&self) -> bool {
        self.settings.check == Some(true) && self.copy.as_ref().is_some_and(|c| !c.off)
    }

    fn check(&mut self, asked_for: bool) {
        if !matches!(self.stage, Stage::Checking(_) | Stage::Downloading(_)) {
            self.stage = Stage::Checking(asked_for);
            self.asks.push(UpdateAsk::Check);
        }
    }

    fn download(&mut self) {
        if let Some(found) = self.found.clone() {
            self.stage = Stage::Downloading(found.version.clone());
            self.asks.push(UpdateAsk::Download(found));
        }
    }

    /// Nothing more is installed by itself; what was downloaded for that goes.
    fn forget(&mut self) {
        if matches!(self.stage, Stage::Ready(_) | Stage::Downloading(_)) {
            self.stage = Stage::Idle;
        }
        self.asks.push(UpdateAsk::Forget);
    }

    fn answer(&mut self, yes: bool) {
        self.keep(UpdateSetting::Check(yes));
        self.note = match (yes, self.copy.as_ref().is_some_and(|c| c.installs)) {
            (true, true) => tl!("New versions are now installed when you close ProjectCraft. Help > About changes that.").to_owned(),
            (true, false) => tl!("You will be told of new versions. Help > About changes that.").to_owned(),
            (false, _) => String::new(),
        };
    }
}

impl App {
    /// This copy's updates are the shell's to do, from here on.
    pub fn set_updates(&mut self, copy: UpdateCopy, settings: UpdateSettings) {
        let u = &mut self.updates;
        if let Some(v) = &copy.not_installed {
            u.note = i18n::fmt(
                tl!("ProjectCraft {version} wasn't installed: this is still {running}."),
                &[("version", &v.to_string()), ("running", &copy.running.to_string())],
            );
        }
        u.asking = !copy.off && !copy.development && settings.check.is_none() && settings.asked < ASKED_MOST;
        (u.copy, u.settings) = (Some(copy), settings);
    }

    /// Each frame, with the time in seconds since 1970: starts the daily check when it is due.
    pub fn updates_tick(&mut self, now: u64) {
        let u = &mut self.updates;
        u.now = now;
        // (A clock set back counts as a day gone.)
        let due = now.checked_sub(u.settings.checked).is_none_or(|ago| ago >= A_DAY) && now >= u.not_before;
        if due && u.daily() && u.copy.as_ref().is_some_and(|c| !c.development) && matches!(u.stage, Stage::Idle) {
            u.check(false);
        }
        let on = u.copy.is_some().then(|| u.daily());
        self.session.let_check_for_updates(on);
        if self.session.take_update_check() {
            self.updates.check(true);
        }
    }

    pub fn take_update_ask(&mut self) -> Option<UpdateAsk> {
        if self.updates.asks.is_empty() { None } else { Some(self.updates.asks.remove(0)) }
    }

    /// Whether the check can be left out, as another window checked today, `at` that time. One asked for can't.
    pub fn update_checked_elsewhere(&mut self, at: u64) -> bool {
        let u = &mut self.updates;
        let today = u.now.checked_sub(at).is_some_and(|ago| ago < A_DAY);
        if today && matches!(u.stage, Stage::Checking(false)) {
            (u.stage, u.settings.checked) = (Stage::Idle, at);
            return true;
        }
        false
    }

    /// The newest release, if there is one, or why it couldn't be asked.
    pub fn update_checked(&mut self, answer: Result<Option<Release>, String>) {
        let u = &mut self.updates;
        let Some(copy) = &u.copy else { return };
        let asked_for = matches!(u.stage, Stage::Checking(true));
        u.stage = Stage::Idle;
        let said = match answer {
            Ok(Some(found)) if found.version.is_newer_than(&copy.running) => {
                let by_itself = copy.installs && u.daily() && u.settings.automatic && u.settings.skipped.as_ref() != Some(&found.version);
                (u.found, u.later) = (Some(found), false);
                if by_itself {
                    u.download();
                }
                None
            }
            Ok(_) => {
                u.found = None;
                Some(i18n::fmt(tl!("ProjectCraft {version} is the newest version"), &[("version", &copy.running.to_string())]))
            }
            Err(why) => {
                u.not_before = u.now.saturating_add(AN_HOUR);
                if asked_for {
                    self.status = i18n::fmt(tl!("Couldn't check for updates: {why}"), &[("why", &why)]);
                }
                return;
            }
        };
        u.keep(UpdateSetting::Checked(u.now));
        if let Some(said) = said.filter(|_| asked_for) {
            self.status = said;
        }
    }

    pub fn update_downloaded(&mut self, answer: Result<(), String>) {
        let u = &mut self.updates;
        let Stage::Downloading(version) = std::mem::take(&mut u.stage) else {
            // Switched off meanwhile.
            u.asks.push(UpdateAsk::Forget);
            return;
        };
        match answer {
            Ok(()) => (u.stage, u.later) = (Stage::Ready(version), false),
            Err(why) => {
                let parts = [("version", version.to_string()), ("why", why)];
                self.status = i18n::fmt(tl!("Couldn't download ProjectCraft {version}: {why}"), &parts.each_ref().map(|(k, v)| (*k, v.as_str())));
            }
        }
    }

    /// `alone`: no other ProjectCraft window is open. Then this one closes, after the usual question.
    pub fn leave(&mut self, leave: Leave, alone: bool, ctx: &egui::Context) {
        if alone {
            self.updates.leaving = Some(leave);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.updates.note = match leave {
            Leave::Restart => tl!("Another ProjectCraft window is open: the update is installed when the last one closes."),
            Leave::GoBack => tl!("Another ProjectCraft window is open: close the others first."),
        }
        .to_owned();
    }

    /// What to do now that the window closes.
    pub fn leaving(&self) -> Option<Leave> {
        self.updates.leaving.filter(|_| self.closing)
    }

    /// The owner didn't close it after all.
    pub(crate) fn stay(&mut self) {
        self.updates.leaving = None;
    }

    pub(crate) fn has_updates(&self) -> bool {
        self.updates.copy.as_ref().is_some_and(|c| !c.off)
    }

    pub(crate) fn check_for_updates(&mut self) {
        self.updates.check(true);
        self.status = tl!("Checking for updates…").to_owned();
    }

    /// A line under the ribbon, while there is something to say.
    pub(crate) fn updates_bar(&mut self, ui: &mut Ui) {
        let u = &mut self.updates;
        let Some(copy) = u.copy.as_ref() else { return };
        let installs = copy.installs;
        let ready = matches!(u.stage, Stage::Ready(_));
        let tell = u.found.is_some() && matches!(u.stage, Stage::Idle);
        if !(u.asking || !u.note.is_empty() || ((ready || tell) && !u.later)) {
            return;
        }
        egui::Panel::top("updates").show(ui, |ui| {
            let t = Tokens::get(ui.ctx());
            ui.horizontal_wrapped(|ui| {
                if !u.note.is_empty() {
                    ui.label(&u.note);
                    if ui.button(tl!("OK")).clicked() {
                        u.note.clear();
                    }
                } else if u.asking {
                    if u.settings.asked < ASKED_MOST && !u.asks.iter().any(|a| matches!(a, UpdateAsk::Keep(UpdateSetting::Asked(_)))) && !u.later {
                        // Once a run, when it is first seen.
                        let n = u.settings.asked.saturating_add(1);
                        u.keep(UpdateSetting::Asked(n));
                        u.later = true;
                    }
                    ui.label(tl!("Look for a new version once a day? It asks GitHub, and says nothing about you or your plans."));
                    for (name, yes) in [(tl!("Yes"), true), (tl!("No"), false)] {
                        if ui.button(name).clicked() {
                            (u.asking, u.later) = (false, false);
                            u.answer(yes);
                        }
                    }
                } else if let (Stage::Ready(version), _) | (_, Some(Release { version, .. })) = (&u.stage, &u.found) {
                    let of = [("version", version.to_string())];
                    let of = of.each_ref().map(|(k, v)| (*k, v.as_str()));
                    let text = if ready {
                        tl!("ProjectCraft {version} is ready. It is installed when the last ProjectCraft window closes.")
                    } else {
                        tl!("ProjectCraft {version} is out.")
                    };
                    ui.label(i18n::fmt(text, &of));
                    if u.found.as_ref().is_some_and(|f| f.security) {
                        ui.label(RichText::new(tl!("It fixes a security problem.")).color(t.warning));
                    }
                    if ready && ui.button(tl!("Restart to update")).clicked() {
                        u.asks.push(UpdateAsk::Leave(Leave::Restart));
                    }
                    if !ready && installs && ui.button(tl!("Update")).clicked() {
                        u.download();
                    }
                    if let Some(found) = &u.found
                        && ui.link(tl!("What's new")).on_hover_text(&found.page).clicked()
                    {
                        self.help.open_page(found.page.clone());
                    }
                    if ui.button(tl!("Later")).clicked() {
                        u.later = true;
                    }
                }
            });
        });
    }

    /// In Help ▸ About.
    pub(crate) fn updates_in_about(&mut self, ui: &mut Ui) {
        let u = &mut self.updates;
        let Some(copy) = u.copy.as_ref() else { return };
        ui.add_space(8.0);
        if copy.off {
            ui.label(tl!("Your organisation has switched updates off."));
            return;
        }
        let (installs, kept) = (copy.installs, copy.kept.clone());
        let (mut daily, mut automatic) = (u.daily(), u.settings.automatic);
        if ui.checkbox(&mut daily, tl!("Look for a new version once a day")).changed() {
            u.asking = false;
            u.keep(UpdateSetting::Check(daily));
            if !daily {
                u.forget();
            }
        }
        if installs {
            let automatically = egui::Checkbox::new(&mut automatic, tl!("Install new versions when ProjectCraft closes"));
            if ui.add_enabled(daily, automatically).changed() {
                u.keep(UpdateSetting::Automatic(automatic));
                if !automatic {
                    u.forget();
                }
            }
        }
        if let Some(kept) = kept
            && ui.button(i18n::fmt(tl!("Go back to {version}…"), &[("version", &kept.to_string())])).clicked()
        {
            u.going_back = true;
        }
    }

    pub(crate) fn asks_to_go_back(&self) -> bool {
        self.updates.going_back
    }

    pub(crate) fn go_back_dialog(&mut self, ctx: &egui::Context) {
        let u = &mut self.updates;
        let Some((running, kept)) = u.copy.as_ref().filter(|_| u.going_back).and_then(|c| Some((&c.running, c.kept.as_ref()?))) else {
            return;
        };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("go-back")).show(ctx, |ui| {
            ui.set_max_width(420.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.heading(i18n::fmt(tl!("Go back to ProjectCraft {version}?"), &[("version", &kept.to_string())]));
            ui.label(going_back_text(running, kept));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(tl!("Go back")).clicked() {
                    answer = Some(true);
                }
                if ui.button(tl!("Cancel")).clicked() {
                    answer = Some(false);
                }
            });
        });
        if answer == Some(true) {
            u.asks.push(UpdateAsk::Leave(Leave::GoBack));
            self.close_about();
        }
        if answer.is_some() || modal.should_close() {
            self.updates.going_back = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};
    use projectcraft_engine::Session;
    use projectcraft_engine::model::Project;
    use serde_json::json;

    const NOW: u64 = 1_800_000_000;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn copy() -> UpdateCopy {
        UpdateCopy { running: v("0.3.0"), installs: true, off: false, development: false, kept: None, not_installed: None }
    }

    fn release(version: &str) -> Release {
        Release { version: v(version), page: format!("https://example.com/{version}"), security: true, assets: vec![] }
    }

    fn window(copy: UpdateCopy, settings: UpdateSettings) -> Harness<'static, App> {
        let mut app = App::new(Session::new(Project::new("t", "2026-01-05".parse().unwrap())), None);
        app.set_updates(copy, settings);
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut App| {
                app.updates_tick(NOW);
                app.ui(ui);
            },
            app,
        );
        h.run_steps(3);
        h
    }

    fn on() -> UpdateSettings {
        UpdateSettings { check: Some(true), ..UpdateSettings::default() }
    }

    fn asks(h: &mut Harness<App>) -> Vec<UpdateAsk> {
        std::iter::from_fn(|| h.state_mut().take_update_ask()).collect()
    }

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_all_by_label(label).last().unwrap().click();
        h.run_steps(6);
    }

    #[test]
    fn nothing_is_checked_until_the_owner_says_yes() {
        let mut h = window(copy(), UpdateSettings::default());
        assert!(h.query_by_label_contains("once a day?").is_some());
        assert_eq!(asks(&mut h), [UpdateAsk::Keep(UpdateSetting::Asked(1))], "counted once, and nothing else");
        h.run_steps(3);
        assert!(asks(&mut h).is_empty());
        click(&mut h, "Yes");
        assert_eq!(asks(&mut h), [UpdateAsk::Keep(UpdateSetting::Check(true)), UpdateAsk::Check]);
        assert!(h.query_by_label_contains("are now installed").is_some());
        // No is final; so is not answering three times, and being told not to ask.
        let mut h = window(copy(), UpdateSettings::default());
        click(&mut h, "No");
        assert_eq!(asks(&mut h).last(), Some(&UpdateAsk::Keep(UpdateSetting::Check(false))));
        for (copy, settings) in [
            (copy(), UpdateSettings { check: Some(false), ..UpdateSettings::default() }),
            (copy(), UpdateSettings { asked: 3, ..UpdateSettings::default() }),
            (UpdateCopy { off: true, ..copy() }, on()),
            (UpdateCopy { development: true, ..copy() }, on()),
            (UpdateCopy { development: true, ..copy() }, UpdateSettings::default()),
            (copy(), UpdateSettings { checked: NOW - A_DAY + 1, ..on() }),
        ] {
            let mut h = window(copy, settings);
            assert!(asks(&mut h).is_empty() && h.query_by_label_contains("once a day?").is_none());
        }
        // Once a day for all windows together, but always when asked for.
        let mut h = window(copy(), on());
        assert!(!h.state_mut().update_checked_elsewhere(NOW - A_DAY) && !h.state_mut().update_checked_elsewhere(NOW + 5));
        assert!(h.state_mut().update_checked_elsewhere(NOW - 60));
        asks(&mut h);
        h.run_steps(2);
        assert!(asks(&mut h).is_empty());
        h.state_mut().check_for_updates();
        assert!(!h.state_mut().update_checked_elsewhere(NOW - 60));
        // Due after a day, or when the clock was set back.
        for checked in [NOW - A_DAY, NOW + 5] {
            assert_eq!(asks(&mut window(copy(), UpdateSettings { checked, ..on() })), [UpdateAsk::Check]);
        }
    }

    #[test]
    fn a_new_version_is_downloaded_and_waits_for_the_window_to_close() {
        let mut h = window(copy(), on());
        asks(&mut h);
        h.state_mut().update_checked(Ok(Some(release("0.4.0"))));
        assert_eq!(asks(&mut h), [UpdateAsk::Download(release("0.4.0")), UpdateAsk::Keep(UpdateSetting::Checked(NOW))]);
        h.state_mut().update_downloaded(Ok(()));
        h.run_steps(3);
        assert!(h.query_by_label_contains("0.4.0 is ready").is_some() && h.query_by_label_contains("security problem").is_some());
        click(&mut h, "Restart to update");
        assert_eq!(asks(&mut h), [UpdateAsk::Leave(Leave::Restart)]);
        let ctx = h.ctx.clone();
        h.state_mut().leave(Leave::Restart, false, &ctx);
        h.run_steps(3);
        assert!(h.query_by_label_contains("when the last one closes").is_some() && h.state().updates.leaving.is_none());
        click(&mut h, "OK");
        click(&mut h, "Later");
        assert!(h.query_by_label_contains("is ready").is_none());
        // Switched off: it isn't installed after all.
        click(&mut h, "Help");
        click(&mut h, "About");
        click(&mut h, "Install new versions when ProjectCraft closes");
        assert_eq!(asks(&mut h), [UpdateAsk::Keep(UpdateSetting::Automatic(false)), UpdateAsk::Forget]);
    }

    #[test]
    fn only_a_newer_version_is_told_of_and_some_are_never_installed_by_themselves() {
        for (copy, settings, button) in [
            (UpdateCopy { installs: false, ..copy() }, on(), false),
            (copy(), UpdateSettings { automatic: false, ..on() }, true),
            (copy(), UpdateSettings { skipped: Some(v("0.4.0")), ..on() }, true),
        ] {
            let mut h = window(copy, settings);
            h.state_mut().update_checked(Ok(Some(release("0.4.0"))));
            h.run_steps(3);
            assert!(!asks(&mut h).iter().any(|a| matches!(a, UpdateAsk::Download(_))));
            assert!(h.query_by_label_contains("0.4.0 is out").is_some());
            assert_eq!(h.query_by_label("Update").is_some(), button);
            click(&mut h, "What's new");
            assert_eq!(h.state_mut().take_web_page().as_deref(), Some("https://example.com/0.4.0"));
            if button {
                click(&mut h, "Update");
                assert_eq!(asks(&mut h), [UpdateAsk::Download(release("0.4.0"))]);
                h.state_mut().update_downloaded(Err("why".into()));
                h.run_steps(3);
                assert!(h.query_by_label_contains("Couldn't download ProjectCraft 0.4.0: why").is_some());
            }
        }
        for found in [Ok(Some(release("0.3.0"))), Ok(Some(release("0.2.9"))), Ok(None), Err("down".to_owned())] {
            let mut h = window(copy(), on());
            asks(&mut h);
            let failed = found.is_err();
            h.state_mut().update_checked(found);
            h.run_steps(3);
            assert!(h.query_by_label_contains("is out").is_none());
            // Silent, and a failed one isn't tried again at once.
            assert_eq!(asks(&mut h), if failed { vec![] } else { vec![UpdateAsk::Keep(UpdateSetting::Checked(NOW))] });
        }
    }

    #[test]
    fn a_check_asked_for_says_what_came_of_it() {
        let mut h = window(copy(), UpdateSettings { check: Some(false), ..UpdateSettings::default() });
        click(&mut h, "Help");
        for (found, said) in [(Err("down".to_owned()), "Couldn't check for updates: down"), (Ok(None), "0.3.0 is the newest version")] {
            click(&mut h, "Check for Updates");
            assert!(asks(&mut h).contains(&UpdateAsk::Check));
            h.state_mut().update_checked(found);
            h.run_steps(3);
            assert!(h.query_by_label_contains(said).is_some(), "{said}");
        }
    }

    #[test]
    fn an_assistant_can_ask_for_a_check_while_the_daily_one_is_on() {
        for (settings, lets) in [(UpdateSettings { checked: NOW, ..on() }, true), (UpdateSettings { asked: 3, ..UpdateSettings::default() }, false)] {
            let mut h = window(copy(), settings);
            assert_eq!(h.state_mut().session.run("app.checkForUpdates", &json!({})).is_ok(), lets);
            h.run_steps(2);
            assert_eq!(asks(&mut h), if lets { vec![UpdateAsk::Check] } else { vec![] });
        }
    }

    #[test]
    fn going_back_says_what_it_may_cost_and_not_closing_ends_it() {
        let mut h = window(UpdateCopy { kept: Some(v("0.2.0")), not_installed: Some(v("0.5.0")), ..copy() }, UpdateSettings { checked: NOW, ..on() });
        assert!(h.query_by_label_contains("0.5.0 wasn't installed: this is still 0.3.0").is_some());
        click(&mut h, "Help");
        click(&mut h, "About");
        click(&mut h, "Go back to 0.2.0…");
        assert!(h.query_by_label_contains("saved by version 0.3.0 may not open in 0.2.0").is_some());
        click(&mut h, "Go back");
        assert_eq!(asks(&mut h), [UpdateAsk::Leave(Leave::GoBack)]);
        assert!(!h.state().modal());
        let app = h.state_mut();
        app.session.run("task.add", &json!({"name": "Unsaved"})).unwrap();
        app.leave(Leave::GoBack, true, &egui::Context::default());
        app.prompt = Some(crate::files::Then::Close);
        assert_eq!(app.leaving(), None, "not before it closes");
        h.run_steps(4);
        click(&mut h, "Cancel");
        assert!(h.state().updates.leaving.is_none());
    }

    #[test]
    fn switched_off_by_the_organisation_there_is_nothing_to_press() {
        let mut h = window(UpdateCopy { off: true, ..copy() }, on());
        click(&mut h, "Help");
        assert!(h.query_by_label("Check for Updates").is_none());
        click(&mut h, "About");
        assert!(h.query_by_label_contains("organisation has switched updates off").is_some() && h.query_by_label_contains("once a day").is_none());
        assert!(h.state_mut().session.run("app.checkForUpdates", &json!({})).is_err() && asks(&mut h).is_empty());
    }
}
