//! Sharing a resource pool: a plan takes the pool's resources and the other plans' work from it, and
//! puts its own there. The pool's file is read or written only by these commands, never on opening,
//! saving or scheduling.

use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{PoolLink, PoolRefresh, PoolUpdate, Project};
use crate::{CmdError, Session, str_param};

/// What `project.updatePool` would do, or did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolChange {
    pub path: PathBuf,
    /// Which version of the pool it is of; `project.updatePool` takes it as `seen`.
    pub version: String,
    pub update: PoolUpdate,
    /// The pool has this plan's work under another file name: it was renamed, or is a copy.
    pub other_name: Option<String>,
}

impl PoolChange {
    pub fn text(&self) -> String {
        let mut out = format!("{}\nversion {}\n{}", self.path.display(), self.version, self.update.text());
        if let Some(name) = &self.other_name {
            out.push_str(&format!("\nThe pool knows this plan as {name}: say whether it was renamed or is a copy"));
        }
        out
    }
}

/// A pool about to be written.
struct Ready {
    pool: Project,
    id: u64,
    change: PoolChange,
}

fn version(path: &Path) -> Result<String, CmdError> {
    let mark = crate::file_mark(path).ok_or_else(|| CmdError::Io(format!("{}: can't be read", path.display())))?;
    Ok(format!("{mark:016x}"))
}

/// A pool that can be written.
fn writable(path: &Path) -> Result<(), CmdError> {
    match path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(crate::file::EXTENSION)) {
        true => Ok(()),
        false => Err(CmdError::Params(format!(
            "{} can only be read: save the pool as a .{} file and share that to update it",
            crate::import::own_name(path),
            crate::file::EXTENSION
        ))),
    }
}

/// Writes the pool, unless it isn't the `version` that was read any more.
/// lean: a save by another program between this look and the write isn't seen, and is kept as the `.bak`.
fn write(pool: &Project, path: &Path, was: &str) -> Result<(), CmdError> {
    let text = Session::file_text(pool, crate::file::MAX_FILE_BYTES)?;
    // One that wouldn't open again would lose every plan's work.
    Session::load_json(&text)?;
    if version(path)? != was {
        return Err(changed(path));
    }
    crate::file::write_plan(path, &text)
}

fn changed(path: &Path) -> CmdError {
    CmdError::Params(format!(
        "{} has changed since it was read: nothing was written there. Look again at what would be",
        crate::import::own_name(path)
    ))
}

impl Session {
    /// Where the app keeps the locks of the plans open in its windows ([`crate::locks`]).
    pub fn set_locks(&mut self, dir: Option<PathBuf>) {
        self.locks = dir;
    }

    /// What the last refresh from the pool found.
    pub fn pool_refresh(&self) -> Option<&PoolRefresh> {
        self.pool_refresh.as_ref()
    }

    /// What the last `project.checkPool` or `project.updatePool` found.
    pub fn pool_change(&self) -> Option<&PoolChange> {
        self.pool_change.as_ref()
    }

    /// The pool's file: the one given, else where it was last looked at, or beside this plan.
    fn pool_path(&self, params: &Value) -> Result<PathBuf, CmdError> {
        if let Some(p) = params.get("path").and_then(Value::as_str) {
            return Ok(PathBuf::from(p));
        }
        let link = self.project.pool.as_ref().ok_or_else(|| CmdError::Params("this plan shares no resource pool".into()))?;
        self.plan_path(&link.file).ok_or_else(|| CmdError::Params(format!("{} isn't beside this plan: say where it is", link.file)))
    }

    /// A new ID for this plan: from the system's random numbers, and the plan itself where a browser
    /// gives none.
    fn new_plan_id(&self) -> Result<u64, CmdError> {
        let mut hash = std::hash::RandomState::new().build_hasher();
        hash.write(self.save_json()?.as_bytes());
        Ok(hash.finish())
    }

    /// Which file this plan is in, and the [`crate::file_mark`] it had when read or saved: `project.updatePool`
    /// writes nothing when it has changed since, and saves a copy there under its new ID before the
    /// pool has work under it.
    pub fn set_own_file(&mut self, own: Option<(PathBuf, u64)>) {
        self.own_file = own;
    }

    /// The file of [`Session::set_own_file`], as it was last saved.
    pub fn own_file(&self) -> Option<&(PathBuf, u64)> {
        self.own_file.as_ref()
    }

    /// Gives this plan, a copy of the one of ID `old`, the ID `id`, and counts that one's work in
    /// `pool` as another plan's; then saves it. On an error it is as it was. Nothing is levelled: the
    /// pool is given the dates as they are.
    fn become_copy(&mut self, pool: &Project, old: u64, id: u64) -> Result<(), CmdError> {
        let mut new = self.project.clone();
        new.plan_id = Some(id);
        new.count_original(pool, old)?;
        let was = std::mem::replace(&mut self.project, new);
        if let Some((path, _)) = self.own_file.clone() {
            match self.save_marked(&path) {
                Ok((_, mark)) => self.own_file = Some((path, mark)),
                Err(e) => {
                    self.project = was;
                    return Err(e);
                }
            }
        }
        self.set_plan_id(id);
        // Another pool's work, before this one was shared, is as it was.
        for p in self.undo.iter_mut().chain(&mut self.redo).map(|(_, p)| p).filter(|p| p.pool == self.project.pool) {
            let kept = p.other_plans.clone();
            if p.count_original(pool, old).is_err() {
                p.other_plans = kept;
            }
        }
        self.rescheduled();
        Ok(())
    }

    /// Gives this plan an ID, wherever undo goes: the pool may have its work under it by then.
    fn set_plan_id(&mut self, id: u64) {
        for p in self.undo.iter_mut().chain(&mut self.redo).map(|(_, p)| p).chain([&mut self.project]) {
            p.plan_id = Some(id);
        }
    }

    /// `project.shareResources` and `project.refreshPool`: one undo step; the pool is only read.
    pub(crate) fn refresh_pool_command(&mut self, id: &str, params: &Value) -> Result<(), CmdError> {
        let share = id == "project.shareResources";
        let path = self.pool_path(params)?;
        let pool = Session::open_any(&path)?;
        let usage = pool.usage().map_err(|e| CmdError::Params(e.to_string()))?;
        let s = pool.schedule.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
        let file = crate::import::own_name(&path);
        let (plan_id, mut found) = (self.project.plan_id.map_or_else(|| self.new_plan_id(), Ok)?, None);
        self.apply(id, |p| {
            found = Some(match share {
                true => {
                    let plan_wins = params.get("planWins").and_then(Value::as_bool).unwrap_or(false);
                    p.share_pool(PoolLink { file, plan_wins }, plan_id, &pool.project, s, usage)?
                }
                false => p.refresh_pool(&file, &pool.project, s, usage)?,
            });
            // Held to what a file is, or the plan saved with it wouldn't open.
            crate::file::validate(p)
        })?;
        self.set_plan_id(plan_id);
        self.pool_refresh = found;
        self.found(&path);
        Ok(())
    }

    /// The pool as this plan's part of it would make it.
    fn pool_ready(&self, params: &Value) -> Result<Ready, CmdError> {
        let path = self.pool_path(params)?;
        writable(&path)?;
        let version = version(&path)?;
        let mut pool = Session::open(&path)?.project;
        let name = str_param(params, "name")?;
        let usage = self.usage().map_err(|e| CmdError::Params(e.to_string()))?;
        let s = self.schedule.as_ref().map_err(|e| CmdError::Params(e.to_string()))?;
        let old = self.project.plan_id.ok_or_else(|| CmdError::Params("this plan shares no resource pool".into()))?;
        // One the pool knows by its name is no copy, whatever is said: its work would be there twice.
        let other_name = self.project.known_as(&pool).filter(|known| known != name);
        let copy = other_name.is_some() && params.get("as").is_some_and(|a| a == "copy");
        let id = if copy { self.new_plan_id()? } else { old };
        let update = pool.update_from(&self.project, name, id, s, usage)?;
        Ok(Ready { pool, id, change: PoolChange { path, version, update, other_name } })
    }

    /// `project.checkPool` and `project.updatePool`. The pool isn't this plan: no undo step. The
    /// work of the plan this was a copy of counts here from then on.
    pub(crate) fn update_pool_command(&mut self, id: &str, params: &Value) -> Result<(), CmdError> {
        if id == "project.checkPool" {
            self.pool_change = Some(self.pool_ready(params)?.change);
            return Ok(());
        }
        let path = self.pool_path(params)?;
        let _lock = self.lock_pool(&path)?;
        let ready = self.pool_ready(params)?;
        if params.get("seen").and_then(Value::as_str).is_some_and(|seen| seen != ready.change.version) {
            return Err(changed(&path));
        }
        if let Some(known) = ready.change.other_name.as_ref().filter(|_| params.get("as").is_none()) {
            return Err(CmdError::Params(format!("the pool knows this plan as {known}: say `as` renamed, or copy when both are plans of their own")));
        }
        if let Some((own, mark)) = &self.own_file
            && crate::file_mark(own) != Some(*mark)
        {
            return Err(CmdError::Io(format!("{} has been changed since it was read: nothing was written", crate::import::own_name(own))));
        }
        let copy_of = self.project.plan_id.filter(|old| *old != ready.id);
        if let Some(old) = copy_of {
            self.become_copy(&ready.pool, old, ready.id)?;
        }
        if let Err(e) = write(&ready.pool, &path, &ready.change.version) {
            // One with an ID the pool doesn't know is a plan that has yet to update it.
            return Err(match copy_of {
                Some(_) => CmdError::Io(format!("this plan is one of its own now, but the pool wasn't updated: {e}")),
                None => e,
            });
        }
        self.pool_change = Some(ready.change);
        self.found(&path);
        Ok(())
    }

    /// `project.leavePool`: takes this plan's work out of the pool. No undo step.
    pub(crate) fn leave_pool_command(&mut self, params: &Value) -> Result<(), CmdError> {
        let path = self.pool_path(params)?;
        let _lock = self.lock_pool(&path)?;
        writable(&path)?;
        let version = version(&path)?;
        let mut pool = Session::open(&path)?.project;
        let name = str_param(params, "name")?;
        let id = self.project.plan_id.ok_or_else(|| CmdError::Params("this plan shares no resource pool".into()))?;
        let known = self.project.known_as(&pool).ok_or_else(|| CmdError::Params("the pool has none of this plan's work".into()))?;
        if known != name && params.get("as").is_none_or(|a| a != "renamed") {
            return Err(CmdError::Params(format!(
                "the pool knows this plan as {known}: that work may be another plan's. Say `as` renamed if it is this one's"
            )));
        }
        pool.leave_pool(id);
        write(&pool, &path, &version)?;
        self.found(&path);
        Ok(())
    }

    /// The pool, for as long as it is being written; an error when a window has it open, or that can't
    /// be known.
    fn lock_pool(&self, path: &Path) -> Result<Option<std::fs::File>, CmdError> {
        let Some((dir, key)) = self.locks.as_ref().zip(crate::locks::whole(path)) else { return Ok(None) };
        let name = crate::import::own_name(path);
        let bad = |e: std::io::Error| CmdError::Io(format!("{name}: can't tell whether it is open in a window, so nothing was written: {e}"));
        crate::create_private_dir_all(dir).map_err(bad)?;
        match crate::locks::lock(&crate::locks::plan_lock(dir, &key)) {
            // lean: a settings folder without locks; no window there holds one either.
            Some(Err(e)) if e.kind() == std::io::ErrorKind::Unsupported => Ok(None),
            Some(held) => held.map(Some).map_err(bad),
            None => Err(CmdError::Params(format!("{name} is open in a window: close it there first"))),
        }
    }
}
