//! Help ▸ Report a Problem and About. The shell sends a report ([`App::take_report`]); this window
//! shows all of it first, and only its owner's click on Send report lets it go: no command does. Open on
//! GitHub fills in the public new-issue page in the browser, without the diagnostics.

use egui::{Key, RichText};
use projectcraft_engine::diagnostics::About;
use projectcraft_engine::model::problem::{Field, MAX_TEXT, MAX_TITLE, NotSent, ProblemReport};

use crate::theme::Tokens;
use crate::{App, i18n};

const PROJECT: &str = env!("CARGO_PKG_REPOSITORY");
/// The longest address GitHub and the browsers take.
const MAX_URL: usize = 8_000;

#[derive(Default)]
pub(crate) struct Help {
    about: About,
    /// Whether the shell can send a report.
    sends: bool,
    about_open: bool,
    open: bool,
    /// Kept while the program runs, until it is sent.
    draft: Draft,
    /// To be sent, for the shell.
    report: Option<ProblemReport>,
    /// On its way.
    sending: bool,
    /// It wasn't taken: what is offered is to try again.
    failed: bool,
    message: String,
    /// A page for the shell to open in the browser.
    page: Option<String>,
}

struct Draft {
    title: String,
    text: String,
    username: String,
    diagnostics: bool,
}

impl Default for Draft {
    fn default() -> Self {
        Draft { title: String::new(), text: String::new(), username: String::new(), diagnostics: true }
    }
}

/// `text` as a part of an address.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(char::from(b)),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The new-issue page with the problem form filled in, and whether what happened was cut to fit.
fn issue_page(title: &str, text: &str, about: &About) -> (String, bool) {
    let title: String = title.chars().take(MAX_TITLE).collect();
    let mut page = format!("{PROJECT}/issues/new?template=problem.yml");
    for (field, value) in [("title", title.as_str()), ("version", &about.version), ("platform", &about.platform), ("what", "")] {
        page.push_str(&format!("&{field}={}", encode(value)));
    }
    for c in text.chars() {
        let c = encode(c.encode_utf8(&mut [0; 4]));
        if page.len() + c.len() > MAX_URL {
            return (page, true);
        }
        page.push_str(&c);
    }
    (page, false)
}

fn why(e: NotSent) -> &'static str {
    match e {
        NotSent::Refused(Field::Title) => tl!("Give it a title of up to 200 characters."),
        NotSent::Refused(Field::Text) => tl!("Say what happened, in up to 6,000 characters."),
        NotSent::Refused(Field::Username) => tl!("That isn't a GitHub username. Leave it empty if you don't have one."),
        NotSent::Refused(_) => tl!("The report wasn't accepted. You can open it on GitHub instead."),
        NotSent::RateLimited => tl!("Not sent: there have been too many reports for now. Try again tomorrow, or open it on GitHub."),
        NotSent::Disabled => tl!("Not sent: reports are switched off for now. You can open it on GitHub instead."),
        NotSent::Unavailable | NotSent::Failed => tl!("Not sent: the report service isn't working just now. Try again later, or open it on GitHub."),
        NotSent::Unreachable => tl!("Not sent: the report service couldn't be reached. Check your connection."),
        NotSent::TooSlow | NotSent::Garbled => tl!("No clear answer came back, so the report may have arrived. Sending it again may file it twice."),
    }
}

impl Help {
    pub(crate) fn open_page(&mut self, page: String) {
        self.page = Some(page);
    }
}

impl App {
    /// What the shell knows of the program, and whether it can send a problem report.
    pub fn set_about(&mut self, about: About, sends_reports: bool) {
        (self.help.about, self.help.sends) = (about, sends_reports);
    }

    /// A report whose owner pressed Send report; the shell sends it once and calls [`App::report_answered`].
    pub fn take_report(&mut self) -> Option<ProblemReport> {
        self.help.report.take()
    }

    /// The reference it was filed under, or why it wasn't.
    pub fn report_answered(&mut self, answer: Result<u64, NotSent>) {
        let h = &mut self.help;
        (h.sending, h.failed) = (false, answer.is_err());
        h.message = match answer {
            Ok(n) => {
                h.draft = Draft::default();
                i18n::fmt(tl!("Sent. Thank you. Its reference is {reference}."), &[("reference", &format!("R-{n}"))])
            }
            Err(e) => why(e).to_owned(),
        };
    }

    /// A web page to open in the browser.
    pub fn take_web_page(&mut self) -> Option<String> {
        self.help.page.take()
    }

    pub(crate) fn open_problem(&mut self) {
        self.commit_editing();
        self.help.open = true;
    }

    pub(crate) fn open_about(&mut self) {
        self.commit_editing();
        self.help.about_open = true;
    }

    pub(crate) fn close_about(&mut self) {
        self.help.about_open = false;
    }

    pub(crate) fn helping(&self) -> bool {
        self.help.open || self.help.about_open
    }

    /// Sends what the window shows. `diagnostics` is the text in it.
    fn send_report(&mut self, diagnostics: Option<&str>) {
        let h = &mut self.help;
        let d = &h.draft;
        let report = ProblemReport::new(&d.title, &d.text, &h.about.version, &h.about.platform, &d.username, diagnostics);
        match report.json() {
            Ok(_) => {
                (h.sending, h.failed, h.report) = (true, false, Some(report));
                h.message = tl!("Sending…").to_owned();
            }
            Err(field) => h.message = why(NotSent::Refused(field)).to_owned(),
        }
    }

    pub(crate) fn problem_dialog(&mut self, ctx: &egui::Context) {
        if !self.help.open {
            return;
        }
        let t = Tokens::get(ctx);
        let (mut send, mut github, mut close) = (false, false, false);
        let diagnostics = self.session.diagnostics(&self.help.about, ctx.global_style().visuals.dark_mode);
        let h = &mut self.help;
        let size = ctx.content_rect().size();
        let modal = egui::Modal::new(egui::Id::unique("problem")).show(ctx, |ui| {
            ui.set_width(540.0_f32.min(size.x - 60.0));
            ui.heading(tl!("Report a Problem"));
            ui.add_space(4.0);
            // The buttons stay in sight in a low window, and a bar says that there is more.
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical().max_height((size.y - 190.0).max(80.0)).show(ui, |ui| {
                ui.label(tl!("Describe it with a small invented example. Please leave out real names and costs."));
                ui.add_space(6.0);
                ui.add_enabled_ui(!h.sending, |ui| {
                    let label = ui.label(tl!("Title"));
                    ui.add(egui::TextEdit::singleline(&mut h.draft.title).char_limit(MAX_TITLE).desired_width(f32::INFINITY)).labelled_by(label.id);
                    let label = ui.label(tl!("What happened, and what did you expect?"));
                    let text = egui::TextEdit::multiline(&mut h.draft.text).char_limit(MAX_TEXT).desired_rows(6).desired_width(f32::INFINITY);
                    egui::ScrollArea::vertical().id_salt("what").max_height(130.0).show(ui, |ui| ui.add(text).labelled_by(label.id));
                    if h.sends {
                        let label = ui.label(tl!("GitHub username, if you want to be mentioned (optional)"));
                        ui.add(egui::TextEdit::singleline(&mut h.draft.username).char_limit(41).desired_width(200.0)).labelled_by(label.id);
                        ui.add_space(4.0);
                        ui.checkbox(&mut h.draft.diagnostics, tl!("Send the diagnostics too"));
                    }
                });
                ui.add_space(6.0);
                let dim = |text: String| RichText::new(text).color(t.text_dim);
                let parts = [("version", h.about.version.as_str()), ("platform", h.about.platform.as_str())];
                if h.sends {
                    ui.label(dim(i18n::fmt(tl!("Sent with it: ProjectCraft {version}, {platform}."), &parts)));
                    if h.draft.diagnostics {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(diagnostics.trim_end()).monospace());
                        });
                    }
                    ui.label(dim(tl!("Send report goes privately to the ProjectCraft team. Your plan is never sent.").to_owned()));
                }
                ui.label(dim(tl!("Open on GitHub starts a public issue in your browser. It needs a GitHub account, and nothing is posted until you submit it there.").to_owned()));
            });
            if !h.message.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(&h.message).color(if h.failed { t.warning } else { t.text }));
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if h.sends {
                    let name = if h.failed { tl!("Try again") } else { tl!("Send report") };
                    send = ui.add_enabled(!h.sending, egui::Button::new(name)).clicked();
                }
                github = ui.add_enabled(!h.sending, egui::Button::new(tl!("Open on GitHub"))).clicked();
                close = ui.button(tl!("Close")).clicked();
            });
        });
        if send {
            let with = self.help.draft.diagnostics.then_some(diagnostics.as_str());
            self.send_report(with);
        }
        if github {
            let h = &mut self.help;
            let (page, cut) = issue_page(h.draft.title.trim(), h.draft.text.trim(), &h.about);
            h.page = Some(page);
            h.message = if cut { tl!("The text was too long for the page's address: add the rest on GitHub.").to_owned() } else { String::new() };
        }
        // What is typed stays for the next time.
        if close || modal.should_close() {
            let h = &mut self.help;
            h.open = false;
            // Nor is it forgotten that it wasn't sent, or may have been; or what comes of one on its way.
            if !h.sending && !h.failed {
                h.message.clear();
            }
        }
    }

    pub(crate) fn about_dialog(&mut self, ctx: &egui::Context) {
        if !self.help.about_open || self.asks_to_go_back() {
            return;
        }
        let t = Tokens::get(ctx);
        let (mut close, mut page) = (false, None);
        let modal = egui::Modal::new(egui::Id::unique("about")).show(ctx, |ui| {
            ui.set_width(360.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.heading("ProjectCraft");
            ui.label(i18n::fmt(tl!("Version {version}"), &[("version", &self.help.about.version)]));
            ui.label(RichText::new(&self.help.about.platform).color(t.text_dim));
            ui.add_space(8.0);
            ui.label(tl!("Free and open source, under the MIT licence or the Apache licence 2.0, as you choose."));
            ui.add_space(8.0);
            for (name, address) in [(tl!("The project"), PROJECT.to_owned()), (tl!("Privacy"), format!("{PROJECT}/blob/main/PRIVACY.md"))] {
                if ui.link(name).on_hover_text(&address).clicked() {
                    page = Some(address);
                }
            }
            self.updates_in_about(ui);
            ui.add_space(8.0);
            close = ui.button(tl!("Close")).clicked() || ui.input(|i| i.key_pressed(Key::Enter));
        });
        if page.is_some() {
            self.help.page = page;
        } else if close || modal.should_close() {
            self.help.about_open = false;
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

    fn about() -> About {
        About { version: "1.2.3".into(), platform: "linux x86_64".into(), install: "AppImage".into(), graphics: "Vulkan".into() }
    }

    fn window(sends: bool) -> Harness<'static, App> {
        let mut s = Session::new(Project::new("Secret plan", "2026-01-05".parse().unwrap()));
        s.run("task.add", &json!({"name": "Secret task"})).unwrap();
        let mut app = App::new(s, None);
        app.set_about(about(), sends);
        let mut h = Harness::builder().with_size(egui::vec2(1280.0, 900.0)).build_ui_state(|ui, app: &mut App| app.ui(ui), app);
        h.run_steps(3);
        click(&mut h, "Help");
        click(&mut h, "Report a Problem…");
        // It comes to rest first: a click goes where the button was last.
        h.run_steps(6);
        h
    }

    fn click(h: &mut Harness<App>, label: &str) {
        h.get_all_by_label(label).last().unwrap().click();
        h.run_steps(4);
    }

    fn fill(h: &mut Harness<App>) {
        let d = &mut h.state_mut().help.draft;
        (d.title, d.text, d.username) = ("Bars vanish".into(), "I zoomed out & they went".into(), "@octocat".into());
        h.run_steps(2);
    }

    #[test]
    fn a_report_is_shown_whole_goes_once_and_clears_when_it_is_taken() {
        let mut h = window(true);
        assert!(h.state_mut().take_report().is_none());
        click(&mut h, "Send report");
        assert!(h.state_mut().take_report().is_none() && h.query_by_label_contains("Give it a title").is_some());
        fill(&mut h);
        assert!(h.query_by_label_contains("Tasks: 1\n").is_some() && h.query_by_label_contains("ProjectCraft 1.2.3, linux x86_64").is_some());
        click(&mut h, "Send report");
        let r = h.state_mut().take_report().unwrap();
        assert_eq!((r.title.as_str(), r.username.as_deref(), r.version.as_str()), ("Bars vanish", Some("octocat"), "1.2.3"));
        let sent = r.diagnostics.as_deref().unwrap();
        assert!(h.query_by_label_contains(sent.trim_end()).is_some(), "what goes is what shows");
        assert!(!r.json().unwrap().contains("Secret"));
        // Not again while it is on its way.
        click(&mut h, "Send report");
        assert!(h.state_mut().take_report().is_none());
        h.state_mut().report_answered(Ok(42));
        h.run_steps(2);
        assert!(h.query_by_label_contains("R-42").is_some() && h.state().help.draft.title.is_empty());
    }

    #[test]
    fn a_report_that_isnt_taken_says_why_and_is_kept() {
        let mut h = window(true);
        fill(&mut h);
        click(&mut h, "Send the diagnostics too");
        for e in [
            NotSent::Refused(Field::Title),
            NotSent::Refused(Field::Request),
            NotSent::RateLimited,
            NotSent::Disabled,
            NotSent::Unavailable,
            NotSent::Failed,
            NotSent::Unreachable,
            NotSent::TooSlow,
            NotSent::Garbled,
        ] {
            let button = if h.query_by_label("Try again").is_some() { "Try again" } else { "Send report" };
            click(&mut h, button);
            assert_eq!(h.state_mut().take_report().unwrap().diagnostics, None, "unticked");
            h.state_mut().report_answered(Err(e));
            h.run_steps(2);
            assert!(h.query_by_label(why(e)).is_some() && h.query_by_label("Try again").is_some(), "{e:?}");
            assert_eq!(why(e).contains("may have arrived"), matches!(e, NotSent::TooSlow | NotSent::Garbled));
            assert_eq!(h.state().help.draft.title, "Bars vanish");
        }
        // Closed and opened again, it is still there; nothing went meanwhile.
        click(&mut h, "Close");
        assert!(!h.state().modal());
        click(&mut h, "Report a Problem…");
        assert_eq!(h.state().help.draft.text, "I zoomed out & they went");
        assert!(h.state_mut().take_report().is_none());
        assert!(h.query_by_label(why(NotSent::Garbled)).is_some(), "that it may have arrived is still said");
        // An answer that comes while it is closed is there when it is opened, and once.
        click(&mut h, "Try again");
        click(&mut h, "Close");
        h.state_mut().report_answered(Ok(7));
        click(&mut h, "Report a Problem…");
        assert!(h.query_by_label_contains("R-7").is_some());
        click(&mut h, "Close");
        click(&mut h, "Report a Problem…");
        assert!(h.query_by_label_contains("R-7").is_none());
    }

    #[test]
    fn github_gets_what_was_typed_and_never_the_diagnostics() {
        let mut h = window(false);
        assert!(h.query_by_label("Send report").is_none() && h.query_by_label("Send the diagnostics too").is_none());
        fill(&mut h);
        click(&mut h, "Open on GitHub");
        let page = h.state_mut().take_web_page().unwrap();
        assert_eq!(
            page,
            "https://github.com/UCSLabs/projectcraft/issues/new?template=problem.yml&title=Bars%20vanish&version=1.2.3&platform=linux%20x86_64&what=I%20zoomed%20out%20%26%20they%20went"
        );
        let (page, cut) = issue_page(&"é".repeat(300), &"我".repeat(6_000), &about());
        assert!(cut && page.len() <= MAX_URL && page.ends_with("%E6%88%91"), "{}", page.len());
        h.state_mut().help.draft.text = "x".repeat(MAX_URL);
        h.run_steps(6);
        click(&mut h, "Open on GitHub");
        assert!(h.query_by_label_contains("add the rest on GitHub").is_some());
    }

    #[test]
    fn about_says_the_version_and_opens_the_pages() {
        let mut h = window(true);
        click(&mut h, "Close");
        click(&mut h, "About");
        assert!(h.query_by_label("Version 1.2.3").is_some() && h.state().modal());
        click(&mut h, "Privacy");
        assert_eq!(h.state_mut().take_web_page().as_deref(), Some("https://github.com/UCSLabs/projectcraft/blob/main/PRIVACY.md"));
        click(&mut h, "Close");
        assert!(!h.state().modal());
    }

    /// The buttons are in reach in the smallest window.
    #[test]
    fn the_window_fits_a_small_screen() {
        let mut h = window(true);
        h.set_size(egui::vec2(640.0, 420.0));
        h.run_steps(6);
        for name in ["Send report", "Open on GitHub", "Close"] {
            let r = h.get_by_label(name).rect();
            assert!(r.min.y >= 0.0 && r.max.y <= 420.0 && r.max.x <= 640.0, "{name} {r:?}");
        }
    }
}
