use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui;
use projectcraft_engine::disk::memory::{self, Change};
use projectcraft_engine::model::Project;
use projectcraft_engine::time::Date;
use projectcraft_engine::{Session, sample};
use projectcraft_ui_egui::{App, EXTENSION, FileRequest, RECOVERY_SUFFIX, UNTITLED_RECOVERY};
use wasm_bindgen::prelude::{Closure, JsCast as _, JsValue};
use web_sys::{HtmlAnchorElement, HtmlCanvasElement, Storage};

/// Where recovery copies are in the browser's storage: each page's own, by when it was opened.
const RECOVERY: &str = "projectcraft.recovery.";
const RIBBON: &str = "projectcraft.ribbon-folded";
const START_SCREEN: &str = "projectcraft.start-screen";

thread_local! {
    /// Whether leaving the page would lose changes.
    static UNSAVED: Cell<bool> = const { Cell::new(false) };
}

struct Shell {
    app: App,
    /// Where this page's recovery copy is kept.
    recovery: String,
    /// A file picker is open.
    picking: bool,
    answers: (Sender<Answer>, Receiver<Answer>),
    /// A dropped file, until the person has said what becomes of the open plan. Only then does it go
    /// to the page's files, where it may have that plan's name.
    dropped: Option<(String, Result<Vec<u8>, String>)>,
}

/// A file has been read, or none was picked.
struct Answer {
    /// None: it was dropped on the page.
    asked: Option<FileRequest>,
    file: Option<(String, Result<Vec<u8>, String>)>,
}

fn storage() -> Option<Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn setting(key: &str) -> Option<bool> {
    Some(storage()?.get_item(key).ok()?? == "true")
}

/// The browser's locks: a page holds the one named as its recovery copy for as long as it is there.
/// None where the browser has them for `https` pages only, or not at all.
// lean: through `js_sys::Reflect`, as web-sys has the Web Locks API only behind an unstable flag.
fn locks() -> Option<JsValue> {
    let navigator = js_sys::Reflect::get(&web_sys::window()?.into(), &"navigator".into()).ok()?;
    js_sys::Reflect::get(&navigator, &"locks".into()).ok().filter(|l| l.is_object())
}

fn method(of: &JsValue, name: &str) -> Option<js_sys::Function> {
    js_sys::Reflect::get(of, &name.into()).ok()?.dyn_into().ok()
}

/// Takes the lock `key` until this page is gone. False if another page has it; true where there are
/// no locks to ask for.
async fn claim(key: &str) -> bool {
    let Some((locks, request)) = locks().and_then(|l| method(&l, "request").map(|r| (l, r))) else { return true };
    let only_if_free = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&only_if_free, &"ifAvailable".into(), &true.into());
    let answered = js_sys::Promise::new(&mut |answer, _| {
        let told = answer.clone();
        // Given the lock or null; it is kept while the promise returned is open.
        let given = Closure::once_into_js(move |lock: JsValue| {
            let _ = told.call1(&JsValue::NULL, &(!lock.is_null()).into());
            if lock.is_null() { JsValue::NULL } else { js_sys::Promise::new(&mut |_, _| {}).into() }
        });
        // A browser that keeps nothing for the page refuses, without a word to `given`.
        let refused = Closure::once_into_js(move |_: JsValue| {
            let _ = answer.call1(&JsValue::NULL, &false.into());
        });
        match request.call3(&locks, &key.into(), &only_if_free, &given).map(|p| p.dyn_into::<js_sys::Promise>()) {
            Ok(Ok(asked)) => {
                let _ = method(&asked, "catch").map(|catch| catch.call1(&asked, &refused));
            }
            _ => {
                let _ = refused.unchecked_into::<js_sys::Function>().call0(&JsValue::NULL);
            }
        }
    });
    wasm_bindgen_futures::JsFuture::from(answered).await.is_ok_and(|x| x.is_truthy())
}

fn new_place() -> String {
    format!("{RECOVERY}{}-{}", js_sys::Date::now(), js_sys::Math::random())
}

/// This page's place for its recovery copy, and the copy in it if one was left there by a page that
/// is gone: the last one opened first. No other open page has the same place.
async fn recovery_place() -> (String, Option<String>) {
    if let Some(s) = storage() {
        let mut keys: Vec<String> = (0..s.length().unwrap_or(0)).filter_map(|i| s.key(i).ok()?).filter(|k| k.starts_with(RECOVERY)).collect();
        keys.sort();
        while let Some(key) = keys.pop() {
            if claim(&key).await
                && let Ok(Some(kept)) = s.get_item(&key)
            {
                return (key, Some(kept));
            }
        }
    }
    let key = new_place();
    claim(&key).await;
    (key, None)
}

fn set(key: &str, on: bool) {
    if let Some(s) = storage() {
        // One that can't be kept is asked for again.
        let _ = s.set_item(key, if on { "true" } else { "false" });
    }
}

fn today() -> Date {
    let now = js_sys::Date::new_0();
    // Local time, as the desktop's clock would show it, in days since 1970.
    let days = (now.get_time() / 60_000.0 - now.get_timezone_offset()) / 1_440.0;
    Date::EPOCH.add_days(days.floor() as i64).unwrap_or(Date::EPOCH)
}

/// Where a file of this name is in the page's memory.
fn path_of(name: &str) -> PathBuf {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    PathBuf::from(if name.is_empty() { "file" } else { name })
}

/// Hands a file to the browser as a download.
fn download(path: &Path, bytes: &[u8]) -> Result<(), JsValue> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let document = web_sys::window().and_then(|w| w.document()).ok_or("no page")?;
    let kind = web_sys::BlobPropertyBag::new();
    kind.set_type("application/octet-stream");
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let url = web_sys::Url::create_object_url_with_blob(&web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &kind)?)?;
    let link: HtmlAnchorElement = document.create_element("a")?.unchecked_into();
    link.set_href(&url);
    link.set_download(&name);
    link.click();
    // Let go only once the browser has begun with it.
    let done = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    web_sys::window().ok_or("no page")?.set_timeout_with_callback_and_timeout_and_arguments_0(done.unchecked_ref(), 60_000)?;
    Ok(())
}

fn is_recovery(path: &Path) -> bool {
    path.to_string_lossy().ends_with(RECOVERY_SUFFIX)
}

/// Whether `kept` is the recovery copy `copy` under its new name, and not a plan that is called so.
fn is_set_aside(copy: &Path, kept: &Path) -> bool {
    let kept = kept.to_string_lossy();
    is_recovery(copy) && kept.strip_prefix(&*copy.to_string_lossy()).is_some_and(|rest| rest.starts_with(".kept-"))
}

impl Shell {
    fn new(sampled: bool, (recovery, kept): (String, Option<String>)) -> Shell {
        let session = if sampled { sample() } else { Session::new(Project::new("New project", today())) };
        let mut app = App::new(session, None);
        app.today = Some(today());
        app.show_start_screen(setting(START_SCREEN).unwrap_or(true));
        app.fold_ribbon(setting(RIBBON).unwrap_or(false));
        if sampled {
            app.close_start_screen();
        } else {
            // One left by a page that was closed is offered back, and is this page's from then on.
            if let Some(kept) = kept {
                let _ = memory::put(&path_of(UNTITLED_RECOVERY), kept.into_bytes());
            }
            app.keep_recovery(Some(PathBuf::new()), false);
        }
        Shell { app, recovery, picking: false, answers: channel(), dropped: None }
    }

    /// Shows the browser's file picker; a save or an export needs none, as the browser asks or
    /// has a folder for downloads.
    fn ask(&mut self, request: FileRequest, ctx: &egui::Context) {
        match request {
            FileRequest::SaveAs => return self.app.file_picked(request, Some(path_of(&self.app.save_as_name()))),
            FileRequest::Open if self.dropped.is_some() => {
                let path = self.dropped.take().and_then(|(name, bytes)| self.put(&name, bytes));
                return self.app.file_picked(request, path);
            }
            FileRequest::Export(f) => return self.app.file_picked(request, Some(path_of(&self.app.export_name(f)))),
            _ => {}
        }
        self.picking = true;
        let (answer, ctx) = (self.answers.0.clone(), ctx.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let kinds = [EXTENSION, "mpp", "mpt", "xml", "xlsx", "xlsm", "csv", "txt"];
            let file = match rfd::AsyncFileDialog::new().add_filter("Plans", &kinds).pick_file().await {
                Some(file) => Some((file.file_name(), Ok(file.read().await))),
                None => None,
            };
            let _ = answer.send(Answer { asked: Some(request), file });
            ctx.request_repaint();
        });
    }

    fn put(&mut self, name: &str, bytes: Result<Vec<u8>, String>) -> Option<PathBuf> {
        let path = path_of(name);
        match bytes.and_then(|b| memory::put(&path, b).map_err(|e| e.to_string())) {
            Ok(()) => Some(path),
            Err(e) => {
                self.app.say(format!("{name}: {e}"));
                None
            }
        }
    }

    /// What the program wrote: the recovery copy goes to the browser's storage, the rest to the person.
    fn hand_out(&mut self) {
        let mut set_aside = false;
        let changes = memory::take_changes();
        for (i, change) in changes.iter().enumerate() {
            let done = match change {
                Change::Written(path, bytes) if is_recovery(path) => {
                    let text = String::from_utf8_lossy(bytes);
                    storage()
                        .ok_or("this browser keeps nothing for the page".into())
                        .and_then(|s| s.set_item(&self.recovery, &text))
                        .map_err(|_| "The recovery copy is too large for this browser: save the plan often".to_owned())
                }
                // A copy that couldn't be read stays where it is, to be offered by another page; this
                // one's go to a place of their own from now on.
                Change::Written(path, _) if matches!(changes.get(i + 1), Some(Change::Removed(copy)) if is_set_aside(copy, path)) => {
                    set_aside = true;
                    self.recovery = new_place();
                    let key = self.recovery.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        claim(&key).await;
                    });
                    Ok(())
                }
                Change::Written(path, bytes) => download(path, bytes).map_err(|e| format!("The browser refused the download: {e:?}")),
                Change::Removed(path) if set_aside && is_recovery(path) => Ok(()),
                Change::Removed(path) => {
                    if is_recovery(path)
                        && let Some(s) = storage()
                    {
                        let _ = s.remove_item(&self.recovery);
                    }
                    Ok(())
                }
            };
            if let Err(why) = done {
                self.app.say(why);
            }
        }
    }
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(dropped) = ctx.input_mut(|i| i.raw.dropped_files.pop()) {
            let (answer, ctx) = (self.answers.0.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let name = dropped.path().to_string_lossy().into_owned();
                let _ = answer.send(Answer { asked: None, file: Some((name, dropped.bytes_async().await)) });
                ctx.request_repaint();
            });
        }
        if let Ok(Answer { asked, file }) = self.answers.1.try_recv() {
            if let Some(request) = asked {
                self.picking = false;
                let path = file.and_then(|(name, bytes)| self.put(&name, bytes));
                self.app.file_picked(request, path);
            } else if self.app.file_dropped() {
                self.dropped = file;
            }
        }
        self.app.tick(Duration::from_secs_f64(ctx.input(|i| i.time).max(0.0)));
        // Now and then, so that the recovery copy is written while nothing happens.
        ctx.request_repaint_after(Duration::from_secs(5));
        self.app.ui(ui);
        if !self.picking
            && let Some(request) = self.app.take_file_request()
        {
            self.ask(request, &ctx);
        } else if !self.app.is_asking() {
            // Cancelled.
            self.dropped = None;
        }
        self.hand_out();
        if let Some(folded) = self.app.take_ribbon_folded_changed() {
            set(RIBBON, folded);
        }
        if let Some(on) = self.app.take_start_screen_changed() {
            set(START_SCREEN, on);
        }
        UNSAVED.set(self.app.is_dirty());
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.app.logic(ctx);
    }
}

pub fn start() {
    wasm_bindgen_futures::spawn_local(async {
        let Some(window) = web_sys::window() else { return };
        let Some(document) = window.document() else { return };
        let Some(canvas) = document.get_element_by_id("projectcraft").and_then(|e| e.dyn_into::<HtmlCanvasElement>().ok()) else { return };
        // The browser asks before it leaves a page with changes that aren't saved.
        let leaving = Closure::<dyn Fn(web_sys::BeforeUnloadEvent)>::new(|e: web_sys::BeforeUnloadEvent| {
            if UNSAVED.get() {
                e.prevent_default();
            }
        });
        let _ = window.add_event_listener_with_callback("beforeunload", leaving.as_ref().unchecked_ref());
        leaving.forget();
        let sampled = window.location().search().is_ok_and(|q| q.contains("sample"));
        // The sample keeps no recovery copy, and leaves those there are for a page that does.
        let recovery = if sampled { Default::default() } else { recovery_place().await };
        let started = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), Box::new(move |_| Ok(Box::new(Shell::new(sampled, recovery)))))
            .await;
        if let Some(note) = document.get_element_by_id("note") {
            match started {
                Ok(()) => note.remove(),
                Err(_) => note.set_text_content(Some("ProjectCraft can't start: it needs a browser with WebGPU or WebGL 2.")),
            }
        }
    });
}
