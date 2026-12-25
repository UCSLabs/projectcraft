//! `--control=PORT [--allow=destructive] [--files=FOLDER]`: an AI assistant works on the plan open in
//! this window, over `projectcraft-cli mcp --connect PORT`. Off unless asked for.

use std::sync::mpsc::Receiver;

use projectcraft_mcp::control::{Asked, listen};
use projectcraft_mcp::{Plan, Policy, Server, settings_dir};
use projectcraft_ui_egui::App;

pub struct Control {
    server: Server,
    asked: Receiver<Asked>,
}

/// The port and what the owner allows, if `--control` is among `args`.
pub fn options(args: &[String]) -> Result<Option<(u16, Policy)>, String> {
    let (mut port, mut policy, mut allowed) = (None, Policy::default(), false);
    for (name, value) in args.iter().filter_map(|a| a.split_once('=')) {
        match name {
            "--control" => port = Some(value.parse::<u16>().ok().filter(|p| *p > 0).ok_or("--control needs a port, such as --control=7992")?),
            "--allow" if value == "save" => return Err("--allow=save: a plan open in a window is saved there".into()),
            "--allow" | "--files" => {
                policy.option(name, value)?;
                allowed = true;
            }
            _ => {}
        }
    }
    if args.iter().any(|a| matches!(a.as_str(), "--control" | "--allow" | "--files")) || (allowed && port.is_none()) {
        return Err("an assistant is let in with --control=PORT, and with --allow=destructive and --files=FOLDER if it may do more".into());
    }
    Ok(port.map(|p| (p, policy)))
}

impl Control {
    pub fn start(port: u16, policy: Policy, ctx: &eframe::egui::Context) -> Result<Control, String> {
        let ctx = ctx.clone();
        let settings = settings_dir().ok_or("there is no settings folder for its key")?;
        let (_, asked) = listen(port, &settings, move || ctx.request_repaint())?;
        Ok(Control { server: Server::new(Plan::in_window(policy)), asked })
    }

    /// Answers what waits, on the plan open now.
    pub fn answer(&mut self, app: &mut App) {
        for a in self.asked.try_iter() {
            let (before, which) = (app.session.project.clone(), app.plans_opened());
            // Nobody waits for the answer once the assistant has gone.
            let _ = a.answer.send(self.server.lent(&mut app.session, which, &a.line));
            if app.session.project != before {
                app.assistant_changed_it();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_unless_asked_for() {
        let of = |args: &[&str]| options(&args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>());
        assert!(of(&["plan.projectcraft", "--sample"]).unwrap().is_none());
        assert_eq!(of(&["--control=7992", "--allow=destructive"]).unwrap().map(|(p, policy)| (p, policy.allow.len())), Some((7992, 1)));
        for bad in [
            &["--control"][..],
            &["--control=0"],
            &["--control=x"],
            &["--allow=destructive"],
            &["--control=1", "--allow=save"],
            &["--control=1", "--allow=all"],
        ] {
            assert!(of(bad).is_err(), "{bad:?}");
        }
    }
}
