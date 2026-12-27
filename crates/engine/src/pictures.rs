//! The pictures on reports: stored in the plan, or linked to and read from their own files as they
//! are drawn. A plan comes from anywhere, so the links in it are read only from the folder it is in,
//! with every symbolic link followed; from elsewhere once the owner has agreed, which is never kept in the
//! plan; and never from the web or the network, whose addresses alone could tell somebody it was opened.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use serde_json::{Value, json};

use crate::interchange::picture;
use crate::model::{
    MAX_PICTURE_BYTES, MAX_PICTURE_LINK, MAX_PICTURES_BYTES, MAX_REPORT_SPAN, ObjectKind, Project, ReportObject, ReportPicture, is_picture,
};
use crate::{CmdError, CommandSpec, Others, Session, opt_str_param, str_param};

/// Why a linked picture isn't read yet: the owner is to say ([`Session::allow_links`]).
pub const ASK: &str = "it is outside the plan's folder, and isn't read until you allow it";
const NOT_GIVEN: &str = "it isn't in a folder the owner gave (`--files`)";

const NO_FOLDER: &str = "the plan isn't in a folder to look in";

type Read = Result<Arc<[u8]>, String>;

/// A linked file as it is on the disk, when it was last changed and how long it is; or why it isn't read.
pub(crate) type Look = Result<(PathBuf, Option<SystemTime>, u64), String>;

/// Links, each with where it leaves the plan's folder and the file it leads to in the end; none for one
/// that led nowhere it may be read from, which is asked about again when it does.
type Agreed = BTreeMap<String, (PathBuf, Option<PathBuf>)>;

/// What is known of the linked files.
#[derive(Default)]
pub(crate) struct Links {
    /// Those outside the plan's folder the owner agreed to.
    agreed: Agreed,
    /// Those read, and when each was last changed and how long it was then.
    read: RefCell<BTreeMap<PathBuf, (Option<SystemTime>, u64, Read)>>,
}

/// How the links were before [`Session::move_to`].
pub struct Moved {
    folder: Option<PathBuf>,
    links: Vec<String>,
    agreed: Agreed,
}

/// Why a path wasn't followed to its end.
enum Stop {
    /// Where the way leaves the folder.
    Out(PathBuf),
    /// It leads to the web or the network, or round and round.
    Never(&'static str),
}

const GONE: &str = "the file isn't there";
const NETWORK: &str = "pictures aren't read from the web or the network";

/// Whether text names something on the web or a server: `https:`, `file:` and the like, and `\\server`.
fn on_network(text: &str) -> bool {
    let plain = text.replace('\\', "/");
    let drive = plain.as_bytes().get(1) == Some(&b':');
    plain.starts_with("//") || !drive && plain.split('/').next().is_some_and(|first| first.contains(':'))
}

/// The file `path` with its symbolic links followed, each looked at before it is. Where the way to it leaves `folder`,
/// a real path, it stops: a look there can tell somebody too. Every step is taken in turn, as
/// `..` after a symbolic link isn't where its text says.
fn follow(path: &Path, folder: Option<&Path>) -> Result<PathBuf, Stop> {
    let mut path = path.to_path_buf();
    // As many links as systems follow.
    for _ in 0..40 {
        let (mut at, mut parts, mut next) = (PathBuf::new(), path.components(), None);
        while let Some(c) = parts.next() {
            match c {
                // Nothing is up from a folder that isn't there. Not every system says so.
                Component::ParentDir if !at.as_os_str().is_empty() && !at.is_dir() => return Err(Stop::Never(GONE)),
                Component::ParentDir => _ = at.pop(),
                Component::CurDir => {}
                _ => at.push(c),
            }
            // The folders the folder is in are real too.
            if folder.is_some_and(|f| f.starts_with(&at)) {
                continue;
            }
            if folder.is_some_and(|f| !at.starts_with(f)) {
                return Err(Stop::Out(at.join(parts.as_path())));
            }
            // A whole path takes the place of the folder the link is in.
            if let Ok(to) = std::fs::read_link(&at).map(plain) {
                if on_network(&to.to_string_lossy()) {
                    return Err(Stop::Never(NETWORK));
                }
                next = Some(at.parent().unwrap_or(Path::new("")).join(to).join(parts.as_path()));
                break;
            }
        }
        match next {
            None => return Ok(at),
            Some(to) => path = to,
        }
    }
    Err(Stop::Never(GONE))
}

/// Refuses to write a plan, or a report of one, with a link longer than opens again.
pub(crate) fn check_links(p: &Project) -> Result<(), CmdError> {
    if p.report_pictures().filter_map(|q| q.link.as_ref()).all(|l| l.len() <= MAX_PICTURE_LINK) {
        return Ok(());
    }
    Err(CmdError::Io("a linked picture's path from there is too long, so it wasn't saved: store the picture in the plan".into()))
}

/// Where the text of a link points, without a look at the disk.
enum Where {
    Inside(PathBuf),
    Outside(PathBuf),
    /// And why.
    Never(&'static str),
}

/// Windows gives a file's real path as `\\\\?\\C:\\…`, which looks like a server's.
fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path,
    }
}

/// The file or folder itself, with every symbolic link followed.
fn real(path: &Path) -> Option<PathBuf> {
    let path = if path.as_os_str().is_empty() { Path::new(".") } else { path };
    path.canonicalize().ok().map(plain)
}

fn home(folder: &Path) -> PathBuf {
    real(folder).unwrap_or_else(|| folder.to_path_buf())
}

/// A path with its `..`s worked out, by its text alone.
fn flat(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut p, c| {
        match c {
            Component::ParentDir => _ = p.pop(),
            Component::CurDir => {}
            _ => p.push(c),
        }
        p
    })
}

/// `folder` is the plan's [`home`].
fn place(link: &str, folder: Option<&Path>) -> Where {
    if on_network(link) {
        return Where::Never(NETWORK);
    }
    let plain = link.replace('\\', "/");
    let drive = plain.as_bytes().get(1) == Some(&b':');
    let path = Path::new(link);
    let whole = path.is_absolute();
    match folder {
        _ if !whole && (drive || plain.starts_with('/')) => Where::Outside(path.to_path_buf()),
        None if whole => Where::Outside(path.to_path_buf()),
        None => Where::Never(NO_FOLDER),
        // Joined to a whole path, the folder is dropped.
        Some(f) if flat(&f.join(path)).starts_with(f) => Where::Inside(f.join(path)),
        Some(f) => Where::Outside(f.join(path)),
    }
}

/// Whether a link says where its file is by itself, or is one never read.
pub(crate) fn is_whole(link: &str) -> bool {
    !matches!(place(link, None), Where::Never(why) if why == NO_FOLDER)
}

/// `link`, in a plan in `was`, as it is written in one in `to`. The way back out of a folder is worked
/// out for one that may be looked at. None when it stays as it is.
fn moved(link: &str, was: Option<&Path>, to: Option<&Path>, allowed: bool) -> Option<String> {
    let (Where::Inside(path) | Where::Outside(path)) = place(link, was) else { return None };
    let back = allowed && path.components().any(|c| c == Component::ParentDir);
    let short = if back { path.parent().and_then(real).zip(path.file_name()).map(|(p, name)| p.join(name)) } else { None };
    link_text(&short.unwrap_or(path), to).ok()
}

/// How a link to `path` is written in a plan in `folder`: from there, with `/`, when it lies in it.
fn link_text(path: &Path, folder: Option<&Path>) -> Result<String, CmdError> {
    let odd = || CmdError::Params("the picture's path isn't plain text, so it can't be linked to".into());
    let Some(rest) = folder.and_then(|f| path.strip_prefix(f).ok()) else { return path.to_str().map(str::to_owned).ok_or_else(odd) };
    let parts: Option<Vec<&str>> = rest.iter().map(|p| p.to_str()).collect();
    Ok(parts.ok_or_else(odd)?.join("/"))
}

fn picture_file(path: &Path) -> Read {
    let bytes = crate::disk::read(path, MAX_PICTURE_BYTES as u64).map_err(|_| "the file isn't there, or can't be read".to_owned())?;
    if bytes.len() > MAX_PICTURE_BYTES {
        return Err(format!("it is larger than {} MB", MAX_PICTURE_BYTES / 1024 / 1024));
    }
    if !is_picture(&bytes) {
        return Err("it isn't a PNG or a JPEG file".into());
    }
    // All of it once, so that a damaged one is said here and not found on the page.
    picture::pixels(&bytes, 1).map(|_| bytes.into())
}

impl Session {
    /// The file of a linked picture, unread, or why it isn't to be.
    fn look(&self, link: &str) -> Look {
        if cfg!(target_arch = "wasm32") {
            return Err("the web version doesn't read linked pictures".into());
        }
        let own = self.folder.as_deref().map(home);
        let (path, inside) = match place(link, own.as_deref()) {
            Where::Never(why) => return Err(why.into()),
            Where::Inside(p) => (p, true),
            Where::Outside(p) => (p, false),
        };
        let path = match &self.others {
            Others::None => return Err(NOT_GIVEN.into()),
            Others::In(folder) => {
                let folder = real(folder).ok_or(NOT_GIVEN)?;
                follow(&path, Some(&folder)).ok().and_then(|p| real(&p)).filter(|p| p.starts_with(&folder)).ok_or(NOT_GIVEN)?
            }
            Others::Any => {
                let held = own.as_deref().filter(|_| inside).map_or_else(|| Err(Stop::Out(path.clone())), |f| follow(&path, Some(f)));
                let found = match held {
                    Ok(found) => found,
                    Err(Stop::Never(why)) => return Err(why.into()),
                    // Asked before the disk is: a look there can tell somebody too. What was agreed to is a
                    // file, whatever the link has been made to lead to since.
                    Err(Stop::Out(out)) => {
                        let (_, end) = self.links.agreed.get(link).filter(|(was, _)| *was == out).ok_or(ASK)?;
                        let found = follow(&path, None).map_err(|stop| if let Stop::Never(why) = stop { why } else { ASK })?;
                        if end.as_ref() != Some(&found) {
                            // Agreed to while nothing was there: asked about again once something is.
                            return Err(if end.is_none() && !found.is_file() { GONE } else { ASK }.into());
                        }
                        found
                    }
                };
                real(&found).ok_or(GONE)?
            }
        };
        let meta = std::fs::metadata(&path).ok().filter(std::fs::Metadata::is_file).ok_or(GONE)?;
        Ok((path, meta.modified().ok(), meta.len()))
    }

    /// The bytes of a linked picture, or why they aren't read.
    fn read_link(&self, link: &str) -> Read {
        let (path, when, long) = self.look(link)?;
        if let Some((_, _, read)) = self.links.read.borrow().get(&path).filter(|(w, l, _)| (*w, *l) == (when, long)) {
            return read.clone();
        }
        let read = picture_file(&path);
        // Led elsewhere while it was read. lean: one swapped and swapped back again isn't seen; opening each
        // folder from the one before would, with a crate for it.
        if self.look(link).as_ref() != Ok(&(path.clone(), when, long)) {
            return Err("the file was changed while it was read".into());
        }
        let mut all = self.links.read.borrow_mut();
        // What two askings may use, and one picture more, so that neither drops what the other needs.
        let kept = all.values().filter_map(|(_, _, r)| r.as_ref().ok()).fold(0usize, |n, b| n.saturating_add(b.len()));
        if kept.saturating_add(MAX_PICTURE_BYTES) > 3 * MAX_PICTURES_BYTES {
            all.clear();
        }
        all.insert(path, (when, long, read.clone()));
        read
    }

    /// The linked files of a report as they are now: what was drawn of them holds while these do.
    pub(crate) fn looks(&self, report: &crate::model::CustomReport) -> Vec<Look> {
        let link = |o: &ReportObject| if let ObjectKind::Picture(q) = &o.kind { q.link.as_ref().map(|l| self.look(l)) } else { None };
        report.objects.iter().filter_map(link).collect()
    }

    /// The plan with the linked pictures of the report `only`, or of every one, stored in it beside
    /// their links; one that couldn't be read says why.
    pub(crate) fn with_links(&self, only: Option<&str>) -> Cow<'_, Project> {
        let wanted = |name: &str| only.is_none_or(|o| o == name);
        let linked = |o: &ReportObject| matches!(&o.kind, ObjectKind::Picture(p) if p.link.is_some());
        if !self.project.reports.iter().any(|r| wanted(&r.name) && r.objects.iter().any(linked)) {
            return Cow::Borrowed(&self.project);
        }
        let mut p = self.project.clone();
        if only.is_some() {
            // The others' pictures take none of its room.
            let of = |r: &&crate::model::CustomReport| wanted(&r.name);
            let objects = self.project.reports.iter().filter(of).flat_map(|r| &r.objects);
            let used: BTreeSet<&String> =
                objects.filter_map(|o| if let ObjectKind::Picture(q) = &o.kind { q.picture.as_ref() } else { None }).collect();
            p.pictures.retain(|q| used.contains(&q.id));
        }
        let mut found: BTreeMap<String, Result<String, String>> = BTreeMap::new();
        // No more is read than a plan could store.
        let mut room = MAX_PICTURES_BYTES;
        for r in self.project.reports.iter().filter(|r| wanted(&r.name)) {
            for link in r.objects.iter().filter_map(|o| if let ObjectKind::Picture(q) = &o.kind { q.link.as_ref() } else { None }) {
                if !found.contains_key(link) {
                    let read = if room > 0 { self.read_link(link) } else { Err("the report's pictures are too large together".to_owned()) };
                    room = room.saturating_sub(read.as_ref().map_or(0, |b| b.len()));
                    let id = read.and_then(|b| p.add_picture(&b).map_err(|e| e.to_string()));
                    found.insert(link.clone(), id);
                }
            }
        }
        for q in p.report_pictures_mut() {
            match q.link.as_ref().and_then(|l| found.get(l)) {
                Some(Ok(id)) => q.picture = Some(id.clone()),
                Some(Err(why)) => q.missing = Some(why.clone()),
                None => {}
            }
        }
        Cow::Owned(p)
    }

    /// The plan with every linked picture that can be read stored in it instead; the others stay links.
    pub(crate) fn included(&self, only: Option<&str>) -> Project {
        let mut p = self.with_links(only).into_owned();
        for q in p.report_pictures_mut() {
            q.missing = None;
            if q.picture.is_some() {
                q.link = None;
            }
        }
        p
    }

    /// Each linked picture that can't be shown, and why.
    pub fn missing_links(&self) -> Vec<(String, String)> {
        let p = self.with_links(None);
        let all = p.report_pictures().filter_map(|q| Some((q.link.clone()?, q.missing.clone()?)));
        all.collect::<BTreeMap<_, _>>().into_iter().collect()
    }

    /// The linked pictures the owner is to be asked about before they are read.
    pub fn links_to_allow(&self) -> Vec<String> {
        self.missing_links().into_iter().filter(|(_, why)| why == ASK).map(|(link, _)| link).collect()
    }

    /// The file a link in the plan's folder leads out to by a symbolic link: the owner is told that too.
    pub fn leads_to(&self, link: &str) -> Option<PathBuf> {
        let own = self.folder.as_deref().map(home)?;
        let Where::Inside(path) = place(link, Some(&own)) else { return None };
        match follow(&path, Some(&own)) {
            Err(Stop::Out(to)) => Some(to),
            _ => None,
        }
    }

    /// The folder the plan's links are from.
    pub fn links_from(&self) -> Option<PathBuf> {
        self.folder.as_deref().map(home)
    }

    /// A link of a plan in `folder` as it is written in this one. The disk isn't asked.
    pub fn link_here(&self, link: &str, folder: &Path) -> String {
        moved(link, Some(folder), self.links_from().as_deref(), false).unwrap_or_else(|| link.to_owned())
    }

    fn agree(&mut self, link: String) {
        let own = self.links_from();
        let (path, out) = match place(&link, own.as_deref()) {
            Where::Outside(p) => (p.clone(), p),
            Where::Inside(p) => match follow(&p, own.as_deref()) {
                Err(Stop::Out(to)) => (p, to),
                // Read without asking, or never.
                _ => return,
            },
            Where::Never(_) => return,
        };
        self.links.agreed.insert(link, (out, follow(&path, None).ok().filter(|p| p.is_file())));
    }

    /// The owner agrees to these being read, until the plan is closed.
    pub fn allow_links(&mut self, links: Vec<String>) {
        links.into_iter().for_each(|l| self.agree(l));
        self.forget_reports();
    }

    /// Which of these links may be read as it stands: one that isn't there yet isn't agreed to.
    fn readable(&self, links: BTreeSet<String>) -> BTreeSet<String> {
        let may = |l: &str| self.look(l).map_or_else(|why| why == GONE && self.links.agreed.contains_key(l), |_| true);
        links.into_iter().filter(|l| may(l)).collect()
    }

    /// The links of the plan and of every step undo keeps, always in the same order.
    fn every_link(&mut self) -> impl Iterator<Item = &mut String> {
        let plans = self.undo.iter_mut().chain(&mut self.redo).map(|(_, p)| p).chain([&mut self.project]);
        plans.flat_map(Project::report_pictures_mut).filter_map(|q| q.link.as_mut())
    }

    /// The plan is saved in `folder` from now on: its links, in every step undo keeps too, are written
    /// from there. What it gives back is for [`Session::move_back`].
    pub fn move_to(&mut self, folder: Option<&Path>) -> Moved {
        let links: Vec<String> = self.every_link().map(|l| l.clone()).collect();
        let before = Moved { folder: self.folder.clone(), links, agreed: self.links.agreed.clone() };
        if self.folder.as_deref() != folder {
            let (was, to) = (self.folder.as_deref().map(home), folder.map(home));
            let may = self.readable(before.links.iter().cloned().collect());
            let mut agreed = BTreeSet::new();
            for link in self.every_link() {
                if let Some(text) = moved(link, was.as_deref(), to.as_deref(), may.contains(link)) {
                    agreed.extend(may.contains(link).then(|| text.clone()));
                    *link = text;
                }
            }
            self.set_folder(folder);
            agreed.into_iter().for_each(|l| self.agree(l));
            self.forget_reports();
        }
        before
    }

    /// It wasn't saved there after all.
    pub fn move_back(&mut self, before: Moved) {
        self.every_link().zip(before.links).for_each(|(link, was)| *link = was);
        self.links.agreed = before.agreed;
        self.folder = before.folder;
        self.forget_reports();
    }

    /// `p`, this plan or a copy of it, as it is written to a file at `path`: with its links from there,
    /// but for any longer than `most`, which stay as they are.
    pub(crate) fn written_for<'a>(&self, p: Cow<'a, Project>, path: &Path, most: usize) -> Cow<'a, Project> {
        self.placed(p, path.parent(), most)
    }

    /// The same for a file that will be in `folder`; none for one that may go anywhere.
    pub(crate) fn placed<'a>(&self, p: Cow<'a, Project>, folder: Option<&Path>, most: usize) -> Cow<'a, Project> {
        let (was, to) = (self.folder.as_deref().map(home), folder.map(home));
        if was == to || !p.report_pictures().any(|q| q.link.is_some()) {
            return p;
        }
        let may = self.readable(p.report_pictures().filter_map(|q| q.link.clone()).collect());
        let mut p = p.into_owned();
        for link in p.report_pictures_mut().filter_map(|q| q.link.as_mut()) {
            if let Some(text) = moved(link, was.as_deref(), to.as_deref(), may.contains(link))
                && text.len() <= most
            {
                *link = text;
            }
        }
        Cow::Owned(p)
    }

    /// Saves a copy as [`Session::save_copy_to`] does, with the linked pictures that can be read stored in it.
    pub fn save_copy_with_pictures(&self, path: &Path) -> Result<(), CmdError> {
        let p = self.written_for(Cow::Owned(self.included(None)), path, usize::MAX);
        check_links(&p)?;
        Session::write_copy(&p, path)
    }

    /// `report.addPicture`: stores the picture in the file, or links to it.
    pub(crate) fn add_picture_command(&mut self, spec: &CommandSpec, params: &Value) -> Result<(), CmdError> {
        let path = Path::new(str_param(params, "path")?);
        let bytes = picture_file(path).map_err(|why| CmdError::Params(format!("{}: {why}", path.display())))?;
        let (wide, tall) = picture::size(&bytes).map_err(CmdError::Params)?;
        let link = if params.get("link").and_then(Value::as_bool).unwrap_or(false) {
            if cfg!(target_arch = "wasm32") {
                return Err(CmdError::Params("the web version stores pictures: it can't link to them".into()));
            }
            let real = real(path).ok_or_else(|| CmdError::Params("the picture's file isn't there".into()))?;
            let folder = self.folder.as_deref().map(home);
            let text = link_text(&real, folder.as_deref())?;
            if matches!(place(&text, folder.as_deref()), Where::Never(_)) {
                return Err(CmdError::Params("a picture on the network can't be linked to: store it in the plan".into()));
            }
            Some(text)
        } else {
            None
        };
        // Whoever picks a file agrees to its being read; an assistant isn't the owner.
        if let Some(link) = link.as_ref().filter(|_| self.others == Others::Any) {
            self.agree(link.clone());
        }
        self.report_step(spec, |p| {
            let (across, _) = crate::interchange::canvas::paper(p);
            let of = |k: &str| params.get(k).and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok());
            // As large as at 96 pixels an inch, and no wider than the page.
            let k = (across * 10.0 / wide as f32).min(7.5);
            let sized = |n: u32| ((n as f32 * k) as i32).clamp(10, MAX_REPORT_SPAN / 2);
            let (width, height) = match (of("width"), of("height")) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, scaled(w, tall, wide)),
                (None, Some(h)) => (scaled(h, wide, tall), h),
                (None, None) => (sized(wide), sized(tall)),
            };
            let picture = if link.is_none() { Some(p.add_picture(&bytes)?) } else { None };
            let text = |k: &str| opt_str_param(params, k).unwrap_or_default().to_owned();
            let kind = ObjectKind::Picture(ReportPicture { picture, link, ..ReportPicture::default() });
            let (x, y) = (of("x").unwrap_or(0), of("y").unwrap_or(0));
            p.report_mut(str_param(params, "report")?)?.add(ReportObject {
                id: 0,
                x,
                y,
                width,
                height,
                clear: 0,
                effects: Default::default(),
                title: text("title"),
                alt: text("alt"),
                kind,
            })?;
            Ok(())
        })
    }

    /// `report.includeLinks`: the linked pictures that can be read become the plan's own; the others
    /// stay links ([`Session::missing_links`]). An error when none can.
    pub(crate) fn include_links_command(&mut self, spec: &CommandSpec) -> Result<(), CmdError> {
        let new = self.included(None);
        if new == self.project
            && let Some((link, why)) = self.missing_links().first()
        {
            return Err(CmdError::Params(format!("no linked picture can be read: {link}: {why}")));
        }
        self.report_step(spec, |p| {
            *p = new;
            Ok(())
        })
    }
}

/// `n` times one side over the other.
fn scaled(n: i32, by: u32, over: u32) -> i32 {
    let k = i64::from(n).saturating_mul(i64::from(by)) / i64::from(over.max(1));
    i32::try_from(k).unwrap_or(MAX_REPORT_SPAN).max(10)
}

pub(crate) fn add_schema() -> Value {
    let far =
        |what: &str| json!({"type": "integer", "minimum": 0, "maximum": MAX_REPORT_SPAN, "description": format!("{what}, in tenths of a point")});
    crate::reports::named(
        json!({
            "path": {"type": "string", "description": "a PNG or JPEG file, of at most 10 MB and 50 million pixels"},
            "link": {"type": "boolean", "description": "read it from its file each time and keep only where that is, so it is lost when the plan or the file goes elsewhere; default false: it is stored in the plan"},
            "x": far("how far right it is"),
            "y": far("how far down it is"),
            "width": far("how wide it is; from its height or its own size if absent"),
            "height": far("how high it is; from its width or its own size if absent"),
            "title": {"type": "string", "description": "what it is called: one line"},
            "alt": {"type": "string", "description": "what it shows, for somebody who can't see it: one line"},
        }),
        &["path"],
    )
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[allow(clippy::unwrap_used)] // the setup its tests share
pub(crate) mod tests {
    use super::*;

    /// A white pixel (made for this test).
    pub(crate) const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0, 58, 126, 155, 85, 0, 0, 0, 10, 73, 68,
        65, 84, 120, 156, 99, 248, 15, 0, 1, 1, 1, 0, 177, 56, 246, 20, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("projectcraft-pictures-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plan/site")).unwrap();
        for file in ["plan/a.png", "plan/site/b.png", "away.png"] {
            std::fs::write(dir.join(file), PNG).unwrap();
        }
        real(&dir).unwrap()
    }

    fn session(dir: &Path) -> Session {
        let mut s = crate::sample();
        s.set_folder(Some(&dir.join("plan")));
        s.run("report.create", &json!({"name": "R"})).unwrap();
        s
    }

    fn add(s: &mut Session, path: &Path, link: bool) -> Result<(), CmdError> {
        s.run("report.addPicture", &json!({"report": "R", "path": path.display().to_string(), "link": link}))
    }

    fn links(s: &Session) -> Vec<String> {
        s.project.report_pictures().filter_map(|q| q.link.clone()).collect()
    }

    /// A link that changes on the disk is drawn again; many are let go; one too long to open isn't saved.
    #[test]
    fn links_are_looked_at_again_bounded_and_checked() {
        let dir = folder("again");
        let mut s = session(&dir);
        add(&mut s, &dir.join("plan/a.png"), true).unwrap();
        let shown = |s: &Session| s.report_canvas("R", Default::default()).unwrap();
        let first = shown(&s);
        assert!(std::rc::Rc::ptr_eq(&first, &shown(&s)) && first[0].warnings.is_empty());
        std::fs::remove_file(dir.join("plan/a.png")).unwrap();
        assert!(!shown(&s)[0].warnings.is_empty());
        std::fs::write(dir.join("plan/a.png"), PNG).unwrap();
        assert!(shown(&s)[0].warnings.is_empty());
        // Saved as XML elsewhere, it is still found.
        let xml = dir.join("there.xml");
        s.save_to(&xml).unwrap();
        assert_eq!(links(&Session::open(&xml).unwrap()), ["plan/a.png"]);
        // Fourteen of nearly 10 MB: no more is read than a plan may hold, nor kept for ever.
        for n in 0..14u8 {
            let mut bytes = PNG.to_vec();
            bytes.resize(MAX_PICTURE_BYTES - 1, n);
            std::fs::write(dir.join(format!("plan/{n}.png")), bytes).unwrap();
            add(&mut s, &dir.join(format!("plan/{n}.png")), true).unwrap();
        }
        let kept = |s: &Session| s.links.read.borrow().values().filter_map(|(_, _, r)| r.as_ref().ok()).map(|b| b.len()).sum::<usize>();
        s.links.read.borrow_mut().clear();
        assert!(!s.missing_links().is_empty() && kept(&s) <= MAX_PICTURES_BYTES + MAX_PICTURE_BYTES);
        (0..14).for_each(|n| _ = s.read_link(&format!("{n}.png")).unwrap());
        assert!(kept(&s) <= 3 * MAX_PICTURES_BYTES);
        let long = format!("../{}.png", "x".repeat(MAX_PICTURE_LINK - 10));
        s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": long}]})).unwrap();
        s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": "a.png"}]})).unwrap();
        let away = dir.join("plan/site/p.projectcraft");
        s.allow_links(vec![long.clone()]);
        assert!(s.save_to(&away).unwrap_err().to_string().contains("too long") && !away.exists());
        assert!(s.save_copy_to(&away).is_err() && !away.exists());
        s.save_recovery_to(&away).unwrap();
        let there = links(&Session::open(&away).unwrap());
        assert!(there.contains(&long) && there.last() == Some(&dir.join("plan").join("a.png").display().to_string()), "{there:?}");
        // One brought from a plan in another folder is still the same file.
        assert_eq!((s.link_here("a.png", &dir), s.link_here("a.png", &dir.join("plan"))), (dir.join("a.png").display().to_string(), "a.png".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// `..` after a symbolic link is asked about, by itself or in a link in the folder; the plan's own way round isn't.
    #[cfg(unix)]
    #[test]
    fn a_way_round_by_a_symbolic_link_is_asked_about() {
        let dir = folder("round");
        std::fs::create_dir_all(dir.join("evil/sub")).unwrap();
        std::fs::create_dir_all(dir.join("evil/plan")).unwrap();
        std::fs::write(dir.join("evil/plan/a.png"), PNG).unwrap();
        std::os::unix::fs::symlink(dir.join("evil/sub"), dir.join("bridge")).unwrap();
        let round = dir.join("bridge/../plan/a.png").display().to_string();
        std::os::unix::fs::symlink(&round, dir.join("plan/in.png")).unwrap();
        std::os::unix::fs::symlink("site/../a.png", dir.join("plan/own.png")).unwrap();
        let mut s = session(&dir);
        let all = [round.as_str(), "in.png", "own.png", "../plan/a.png", "site/../a.png"];
        for link in all {
            s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": link}]})).unwrap();
        }
        assert_eq!(s.links_to_allow(), [round.clone(), "in.png".into()]);
        assert_eq!(s.leads_to("in.png"), Some(PathBuf::from(&round)));
        // Agreed to, each step on is still looked at: one to a server is never taken.
        std::os::unix::fs::symlink("\\\\server\\share\\a.png", dir.join("far.png")).unwrap();
        std::os::unix::fs::symlink(dir.join("far.png"), dir.join("plan/two.png")).unwrap();
        s.allow_links(vec!["two.png".into(), "in.png".into(), round.clone()]);
        assert!(s.read_link("two.png").unwrap_err() == NETWORK && s.read_link("in.png").is_ok() && s.read_link(&round).is_ok());
        assert!(s.read_link("gone/../a.png").is_err() && s.read_link("a.png/../a.png").is_err(), "up from nowhere");
        // What was agreed to is that file: led somewhere else, at the first step or after it, it is asked about again.
        let lead = |link: &str, to: &str| {
            std::fs::remove_file(dir.join(link)).unwrap();
            std::os::unix::fs::symlink(dir.join(to), dir.join(link)).unwrap();
        };
        lead("plan/two.png", "away.png");
        assert_eq!(s.read_link("two.png").unwrap_err(), ASK);
        std::os::unix::fs::symlink(dir.join("away.png"), dir.join("mid.png")).unwrap();
        lead("plan/two.png", "mid.png");
        s.allow_links(vec!["two.png".into()]);
        assert!(s.read_link("two.png").is_ok());
        lead("mid.png", "evil/plan/a.png");
        assert_eq!(s.read_link("two.png").unwrap_err(), ASK);
        // Nothing there when it was agreed to: said, not asked about, until something is.
        let later = dir.join("later.png").display().to_string();
        s.allow_links(vec![later.clone()]);
        assert_eq!(s.read_link(&later).unwrap_err(), GONE);
        std::fs::write(&later, PNG).unwrap();
        assert_eq!(s.read_link(&later).unwrap_err(), ASK);
        // Nor does agreeing to one that led to a server cover what it leads to later.
        std::fs::remove_file(dir.join("mid.png")).unwrap();
        std::os::unix::fs::symlink("\\\\server\\a.png", dir.join("mid.png")).unwrap();
        s.allow_links(vec!["two.png".into()]);
        assert_eq!(s.read_link("two.png").unwrap_err(), NETWORK);
        lead("mid.png", "away.png");
        assert_eq!(s.read_link("two.png").unwrap_err(), ASK);
        s.hold_to(Others::In(dir.join("plan")));
        assert_eq!(s.missing_links(), [(round, NOT_GIVEN.into()), ("in.png".into(), NOT_GIVEN.to_owned())]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Copied with its bytes, a picture goes into a plan that hasn't it, and back after the last was cut.
    #[test]
    fn objects_bring_their_pictures() {
        let mut s = crate::sample();
        s.run("report.create", &json!({"name": "R"})).unwrap();
        let given = |text: String| {
            json!({"report": "R", "objects": [{"type": "Picture", "picture": "0123456789abcdef"}],
                "pictures": [{"id": "0123456789abcdef", "bytes": text}, {"id": "unused", "bytes": text}]})
        };
        let id = s.project.clone().add_picture(PNG).unwrap();
        let bytes = serde_json::to_value(crate::model::Picture { id: id.clone(), bytes: PNG.into() }).unwrap()["bytes"].as_str().unwrap().to_owned();
        s.run("report.addObjects", &given(bytes)).unwrap();
        assert_eq!(s.project.pictures.iter().map(|p| &p.id).collect::<Vec<_>>(), [&id]);
        assert_eq!(s.project.report_pictures().next().unwrap().picture, Some(id));
        let was = s.project.clone();
        for bad in ["!!!!", "AAAA"] {
            assert!(s.run("report.addObjects", &given(bad.into())).is_err() && s.project == was);
        }
    }

    /// Damaged before its size or after it, or not there at all: the export says each is lost.
    #[test]
    fn a_damaged_picture_is_a_loss_in_the_export() {
        let mut s = crate::sample();
        s.run("report.create", &json!({"name": "R"})).unwrap();
        for bytes in [&PNG[..12], &PNG[..45]] {
            let id = s.project.add_picture(bytes).unwrap();
            s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "picture": id}]})).unwrap();
        }
        let export =
            |s: &Session| s.printed(crate::interchange::Printout::Own(0), crate::interchange::Table::Entry, &[], Default::default(), None).report;
        let said = |r: &crate::interchange::Report| r.lines.iter().find(|l| l.feature == "Pictures").map(|l| l.why.clone()).unwrap();
        assert!(export(&s).has_loss() && said(&export(&s)).starts_with("2 "));
        s.project.pictures.clear();
        assert!(said(&export(&s)).starts_with("2 "));
    }

    #[test]
    fn a_picture_is_stored_once_and_goes_with_its_last_report() {
        let dir = folder("stored");
        let mut s = session(&dir);
        add(&mut s, &dir.join("away.png"), false).unwrap();
        add(&mut s, &dir.join("plan/a.png"), false).unwrap();
        assert_eq!((s.project.pictures.len(), s.project.report_pictures().count()), (1, 2));
        let again = Session::load_json(&s.save_json().unwrap()).unwrap();
        assert_eq!(again.project, s.project);
        s.run("report.delete", &json!({"report": "R"})).unwrap();
        assert!(s.project.pictures.is_empty());
        s.run("edit.undo", &json!({})).unwrap();
        assert_eq!(s.project, again.project);
        std::fs::write(dir.join("bad.png"), &PNG[..50]).unwrap();
        assert!(add(&mut s, &dir.join("bad.png"), false).is_err() && add(&mut s, &dir.join("none.png"), true).is_err());
        let stored = json!({"report": "R", "objects": [{"type": "Picture", "picture": "0123456789abcdef"}]});
        assert!(s.run("report.addObjects", &stored).unwrap_err().to_string().contains("isn't in this plan"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn links_are_read_from_the_plans_folder_and_elsewhere_once_allowed() {
        let dir = folder("links");
        let mut s = session(&dir);
        add(&mut s, &dir.join("plan/site/b.png"), true).unwrap();
        assert_eq!((links(&s), s.missing_links().len(), s.project.pictures.len()), (vec!["site/b.png".to_owned()], 0, 0));
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("away.png"), dir.join("plan/in.png")).unwrap();
        let out = dir.join("away.png").display().to_string();
        let mut ask = vec![out.as_str(), "../away.png", "site/../../away.png"];
        ask.extend(cfg!(unix).then_some("in.png"));
        let never =
            ["https://example.com/a.png", "file:///etc/a.png", "\\\\server\\share\\a.png", "//server/a.png", "\\/server/a.png", "data:image/png,x"];
        for link in ask.iter().chain(&never).chain(&["gone.png", "site"]) {
            s.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": link}]})).unwrap();
        }
        ask.sort_unstable();
        assert_eq!(s.links_to_allow(), ask);
        assert_eq!(s.missing_links().len(), ask.len() + never.len() + 2);
        // The plan says nothing of what was allowed.
        let text = s.save_json().unwrap();
        s.allow_links(s.links_to_allow());
        assert!(s.links_to_allow().is_empty() && s.save_json().unwrap() == text);
        assert_eq!(s.missing_links().len(), never.len() + 2);
        // An assistant's are only from the folder it was given, whatever the owner allowed.
        s.hold_to(Others::In(dir.join("plan/site")));
        assert_eq!(s.missing_links().iter().filter(|(_, why)| why == NOT_GIVEN).count(), ask.len() + 1);
        s.hold_to(Others::None);
        assert_eq!(s.missing_links().len(), ask.len() + never.len() + 3);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A report is included, drawn and printed with room of its own, whatever the others store.
    #[test]
    fn another_reports_pictures_take_no_room_from_a_link() {
        let dir = folder("room");
        let mut s = session(&dir);
        let big = |n: u8| {
            let mut bytes = PNG.to_vec();
            bytes.resize(MAX_PICTURE_BYTES - 100, n);
            bytes
        };
        s.run("report.create", &json!({"name": "Full"})).unwrap();
        for n in 0..5 {
            let id = s.project.add_picture(&big(n)).unwrap();
            s.run("report.addObjects", &json!({"report": "Full", "objects": [{"type": "Picture", "picture": id}]})).unwrap();
        }
        std::fs::write(dir.join("plan/a.png"), big(9)).unwrap();
        add(&mut s, &dir.join("plan/a.png"), true).unwrap();
        let file = s.report_file("r", true).unwrap();
        assert!(file.links().next().is_none());
        assert!(s.report_canvas("R", Default::default()).unwrap()[0].warnings.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A link undo brings back after the plan was saved elsewhere is still agreed to.
    #[test]
    fn a_link_in_undo_stays_agreed_to_when_the_plan_moves() {
        let dir = folder("undone");
        let mut s = session(&dir);
        add(&mut s, &dir.join("away.png"), true).unwrap();
        s.run("report.deleteObjects", &json!({"report": "R", "objects": [1]})).unwrap();
        s.move_to(Some(&dir.join("plan/site")));
        s.run("edit.undo", &json!({})).unwrap();
        assert!(links(&s).len() == 1 && s.missing_links().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn links_are_included_in_a_copy_and_follow_a_plan_saved_elsewhere() {
        let dir = folder("moved");
        let mut s = session(&dir);
        add(&mut s, &dir.join("plan/a.png"), true).unwrap();
        add(&mut s, &dir.join("away.png"), true).unwrap();
        let copy = dir.join("copy.projectcraft");
        s.save_copy_with_pictures(&copy).unwrap();
        let there = Session::open(&copy).unwrap();
        assert!(links(&there).is_empty() && there.project.pictures.len() == 1 && links(&s).len() == 2);
        #[cfg(unix)]
        {
            // One not agreed to yet isn't by saving the plan elsewhere.
            std::os::unix::fs::symlink(dir.join("away.png"), dir.join("plan/in.png")).unwrap();
            let mut other = session(&dir);
            other.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": "in.png"}]})).unwrap();
            assert_eq!(other.leads_to("in.png"), Some(dir.join("away.png")));
            let (whole, link) = (other.save_json().unwrap(), "../plan/in.png");
            other.run("report.addObjects", &json!({"report": "R", "objects": [{"type": "Picture", "link": link}]})).unwrap();
            assert!(other.links_to_allow().contains(&link.to_owned()) && other.leads_to(link).is_some(), "however it is written");
            other.run("edit.undo", &json!({})).unwrap();
            let before = other.move_to(Some(&dir.join("plan/site")));
            other.move_back(before);
            assert_eq!((other.save_json().unwrap(), other.links_to_allow()), (whole, vec!["in.png".to_owned()]));
            other.move_to(Some(&dir.join("plan/site")));
            assert_eq!(other.links_to_allow(), [dir.join("plan/in.png").display().to_string()]);
        }
        // A copy elsewhere, with its links, finds them too; the plan is as it was.
        std::fs::create_dir(dir.join("other")).unwrap();
        let (copy, was) = (dir.join("other/copy.projectcraft"), links(&s));
        for save in [Session::save_copy_to, |s: &Session, p: &Path| s.save_to(p).map(drop)] {
            save(&s, &copy).unwrap();
            let mut there = Session::open(&copy).unwrap();
            there.allow_links(there.links_to_allow());
            assert!(there.missing_links().is_empty() && links(&there).len() == 2 && links(&s) == was);
        }
        s.move_to(Some(&dir));
        assert_eq!((links(&s), s.missing_links()), (vec!["plan/a.png".to_owned(), "away.png".to_owned()], vec![]));
        s.move_to(Some(&dir.join("plan/site")));
        assert!(s.missing_links().is_empty() && links(&s).iter().all(|l| Path::new(l).is_absolute()));
        s.run("report.includeLinks", &json!({})).unwrap();
        assert!(links(&s).is_empty() && s.project.pictures.len() == 1);
        s.run("edit.undo", &json!({})).unwrap();
        std::fs::remove_file(dir.join("away.png")).unwrap();
        s.run("report.includeLinks", &json!({})).unwrap();
        assert_eq!((links(&s).len(), s.missing_links().len()), (1, 1), "what could be is");
        assert!(s.run("report.includeLinks", &json!({})).unwrap_err().to_string().contains("no linked picture"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_windows_path_isnt_taken_for_a_server() {
        assert_eq!(plain(PathBuf::from(r"\\?\C:\plan\a.png")), Path::new(r"C:\plan\a.png"));
        let server = PathBuf::from(r"\\?\UNC\server\a.png");
        assert!(matches!(place(plain(server).to_str().unwrap(), None), Where::Never(_)));
    }
}
