//! Project ▸ WBS Codes…: the prefix and code mask WBS codes are made from, with the first codes
//! they give, and numbering typed codes again. OK runs `project.setWbsCodes`; the Renumber buttons
//! then run `task.renumberWbs`.

use egui::RichText;
use projectcraft_engine::model::{MAX_WBS_PREFIX, Project};
use serde_json::{Value, json};

use crate::App;
use crate::field_list::MaskForm;
use crate::theme::Tokens;

pub(crate) struct WbsForm {
    prefix: String,
    mask: MaskForm,
    unique: bool,
}

/// Rows whose codes the dialog shows.
const PREVIEW: usize = 4;

impl WbsForm {
    fn new(p: &Project) -> WbsForm {
        WbsForm { prefix: p.wbs.prefix.clone(), mask: MaskForm::new(&p.wbs.mask), unique: p.wbs.unique }
    }

    fn params(&self) -> Result<Value, String> {
        Ok(json!({"prefix": self.prefix, "mask": self.mask.params()?, "unique": self.unique}))
    }
}

impl App {
    pub fn open_wbs_codes(&mut self) {
        self.wbs_codes = Some(WbsForm::new(&self.session.project));
        self.status.clear();
    }

    pub(crate) fn wbs_codes_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut form) = self.wbs_codes.take() else { return };
        let t = Tokens::get(ctx);
        let (mut ok, mut cancel) = (false, false);
        // The tasks to number again: some, or every one.
        let mut renumber: Option<Value> = None;
        let selected: Vec<u32> = self.sel.ids(&self.order()).iter().map(|id| id.0).collect();
        let p = &self.session.project;
        let typed = |only: Option<&[u32]>| p.tasks.iter().any(|t| !t.details.wbs.is_empty() && only.is_none_or(|l| l.contains(&t.id.0)));
        let (some, any) = (typed(Some(&selected)), typed(None));
        let modal = egui::Modal::new(egui::Id::unique("wbs_codes")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(tl!("WBS Codes"));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let l = ui.label(tl!("Prefix"));
                ui.add(egui::TextEdit::singleline(&mut form.prefix).char_limit(MAX_WBS_PREFIX).desired_width(160.0)).labelled_by(l.id);
            });
            ui.add_space(6.0);
            form.mask.show(ui, tl!("Numbers, with a full stop between levels"), t.text_dim);
            ui.add_space(6.0);
            ui.checkbox(&mut form.unique, tl!("Refuse a typed code another task has"));
            ui.add_space(6.0);
            ui.label(RichText::new(tl!("Now")).strong());
            for (code, task) in p.wbs_codes().iter().zip(&p.tasks).take(PREVIEW) {
                ui.add(egui::Label::new(RichText::new(format!("{code}  {}", task.name)).color(t.text_dim)).truncate());
            }
            ui.add_space(8.0);
            let tip = tl!("Takes away the codes typed over these");
            ui.horizontal(|ui| {
                if ui.add_enabled(some, egui::Button::new(tl!("Renumber Selected"))).on_hover_text(tip).clicked() {
                    renumber = Some(json!({"tasks": selected}));
                }
                if ui.add_enabled(any, egui::Button::new(tl!("Renumber All"))).on_hover_text(tip).clicked() {
                    renumber = Some(json!({}));
                }
            });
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
        if ok || renumber.is_some() {
            self.status.clear();
            match form.params() {
                Ok(v) => {
                    let same = WbsForm::new(&self.session.project).params().is_ok_and(|now| now == v);
                    let done = (same || self.run("project.setWbsCodes", v)) && renumber.is_none_or(|v| self.run("task.renumberWbs", v));
                    if done {
                        return;
                    }
                }
                Err(e) => self.status = e,
            }
        }
        self.wbs_codes = Some(form);
    }
}
