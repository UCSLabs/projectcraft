//! Sharing a resource pool, from file to file.

use std::path::{Path, PathBuf};

use projectcraft_engine::model::{Kept, ResourceId};
use projectcraft_engine::{Session, locks};
use serde_json::json;

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("projectcraft-pool-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new(name: &str) -> Session {
    Session::new(projectcraft_engine::model::Project::new(name, "2026-01-05".parse().unwrap()))
}

/// A plan in `dir` giving Ann this many days.
fn plan(dir: &Path, name: &str, days: i64) -> Session {
    let mut s = new(name);
    s.run("task.add", &json!({"name": "Dig", "duration": days})).unwrap();
    s.run("task.setResourceNames", &json!({"id": 1, "text": "Ann"})).unwrap();
    s.save_to(&dir.join(format!("{name}.projectcraft"))).unwrap();
    Session::open(&dir.join(format!("{name}.projectcraft"))).unwrap()
}

fn elsewhere(s: &Session) -> i64 {
    s.project.work_elsewhere(ResourceId(1)).values().sum()
}

fn shared(path: &Path) -> Vec<(String, i64)> {
    let pool = Session::open(path).unwrap().project;
    pool.other_plans.iter().map(|o| (o.name.clone(), o.work.values().flatten().map(|(_, w)| w).sum())).collect()
}

#[test]
fn two_plans_share_a_pool() {
    let dir = dir("two");
    let path = dir.join("People.projectcraft");
    new("People").save_to(&path).unwrap();
    let (mut a, mut b) = (plan(&dir, "A", 1), plan(&dir, "B", 2));
    for (s, name) in [(&mut a, "A.projectcraft"), (&mut b, "B.projectcraft")] {
        s.run("project.shareResources", &json!({"path": path})).unwrap();
        let before = std::fs::read(&path).unwrap();
        s.run("project.checkPool", &json!({"name": name})).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before, "only looked at");
        let seen = s.pool_change().unwrap().version.clone();
        s.run("project.updatePool", &json!({"name": name, "seen": seen})).unwrap();
        // The pool has moved on since.
        assert!(s.run("project.updatePool", &json!({"name": name, "seen": seen})).unwrap_err().to_string().contains("has changed"));
    }
    assert_eq!(shared(&path), [("A.projectcraft".to_owned(), 480), ("B.projectcraft".to_owned(), 960)]);
    // Known only once it is refreshed; one step to undo, and the ID stays.
    assert_eq!((elsewhere(&a), elsewhere(&b)), (0, 480));
    a.run("project.refreshPool", &json!({})).unwrap();
    assert_eq!((elsewhere(&a), a.pool_refresh().unwrap().plans.as_slice()), (960, ["B.projectcraft".to_owned()].as_slice()));
    let id = a.project.plan_id;
    a.run("edit.undo", &json!({})).unwrap();
    a.run("edit.undo", &json!({})).unwrap();
    assert!(a.project.pool.is_none() && a.project.plan_id == id && id.is_some());
    a.run("project.shareResources", &json!({"path": path})).unwrap();
    assert_eq!((elsewhere(&a), a.project.plan_id), (960, id), "not its own work, though it was undone");

    // Saved and opened, the dates and the link are the same, with no folder kept.
    let own = dir.join("A.projectcraft");
    a.save_to(&own).unwrap();
    assert!(!std::fs::read_to_string(&own).unwrap().contains(dir.file_name().unwrap().to_str().unwrap()));
    let mut a = Session::open(&own).unwrap();
    assert_eq!((elsewhere(&a), a.project.pool.clone().unwrap().file.as_str()), (960, "People.projectcraft"));
    // Beside the plan it is found; elsewhere the owner says where.
    a.run("project.refreshPool", &json!({})).unwrap();
    a = Session::load_json(&a.save_json().unwrap()).unwrap();
    assert!(a.run("project.refreshPool", &json!({})).unwrap_err().to_string().contains("say where it is"));

    // Its work comes out of the pool, and then it no longer shares.
    a.run("project.leavePool", &json!({"path": path, "name": "A.projectcraft"})).unwrap();
    assert!(a.run("project.leavePool", &json!({"path": path, "name": "A.projectcraft"})).is_err());
    a.run("project.stopSharing", &json!({})).unwrap();
    assert_eq!((elsewhere(&a), shared(&path).len(), a.project.resources.len()), (0, 1, 1));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_renamed_plan_and_a_copy_are_told_apart() {
    let dir = dir("copy");
    let path = dir.join("People.projectcraft");
    new("People").save_to(&path).unwrap();
    let mut a = plan(&dir, "A", 1);
    a.run("project.shareResources", &json!({"path": path})).unwrap();
    a.run("project.updatePool", &json!({"name": "A.projectcraft"})).unwrap();
    let before = std::fs::read(&path).unwrap();
    for command in ["project.updatePool", "project.leavePool"] {
        let e = a.run(command, &json!({"name": "B.projectcraft"})).unwrap_err().to_string();
        assert!(e.contains("A.projectcraft"), "{e}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let mut b = Session::load_json(&a.save_json().unwrap()).unwrap();
    b.run("project.setLeveling", &json!({"automatic": true})).unwrap();
    let finish = b.schedule.as_ref().unwrap().finish;
    b.run("project.updatePool", &json!({"path": path, "name": "B.projectcraft", "as": "copy"})).unwrap();
    assert_ne!(a.project.plan_id, b.project.plan_id);
    assert_eq!(elsewhere(&b), 480, "the one it is a copy of is another plan now");
    assert_eq!(b.schedule.as_ref().unwrap().finish, finish, "as the pool was told");
    b.run("edit.undo", &json!({})).unwrap();
    assert_eq!(elsewhere(&b), 480, "wherever undo goes");
    b.run("edit.redo", &json!({})).unwrap();
    // Said again, it is the same copy.
    b.run("project.updatePool", &json!({"path": path, "name": "B.projectcraft", "as": "copy"})).unwrap();
    a.run("project.updatePool", &json!({"name": "C.projectcraft", "as": "renamed"})).unwrap();
    assert_eq!(shared(&path), [("C.projectcraft".to_owned(), 480), ("B.projectcraft".to_owned(), 480)]);
    a.run("project.refreshPool", &json!({})).unwrap();
    assert_eq!(elsewhere(&a), 480);

    // It is saved with its ID before the pool has work under it: one that can't be saved changes neither.
    let own = dir.join("D.projectcraft");
    a.save_to(&own).unwrap();
    let mut d = Session::open(&own).unwrap();
    let copy = json!({"path": path, "name": "D.projectcraft", "as": "copy"});
    let (was, before) = (d.project.clone(), std::fs::read(&path).unwrap());
    d.set_own_file(Some((own.clone(), 1)));
    assert!(d.run("project.updatePool", &copy).unwrap_err().to_string().contains("changed since"));
    assert!(d.project == was && std::fs::read(&path).unwrap() == before);
    d.set_own_file(Some(own.clone()).zip(d.read_mark()));
    d.run("project.updatePool", &copy).unwrap();
    assert_eq!((Session::open(&own).unwrap().project, shared(&path).len()), (d.project.clone(), 3));
    assert_eq!(d.own_file().map(|(_, mark)| *mark), projectcraft_engine::file_mark(&own));

    // One that counts as many plans as it can is refused before anything is written.
    a.save_to(&own).unwrap();
    let mut full = Session::open(&own).unwrap();
    for i in full.project.other_plans.len()..projectcraft_engine::model::MAX_OTHER_PLANS {
        let mut o = full.project.other_plans[0].clone();
        (o.name, o.id, o.kept) = (format!("{i}.projectcraft"), None, Kept::Counted);
        full.project.other_plans.push(o);
    }
    let (was, before) = (full.project.clone(), std::fs::read(&path).unwrap());
    assert!(full.run("project.updatePool", &copy).unwrap_err().to_string().contains("at most"));
    assert!(full.project == was && std::fs::read(&path).unwrap() == before);

    // Undone to when it shared another pool, that one's work is as it was.
    let other = dir.join("Others.projectcraft");
    new("Others").save_to(&other).unwrap();
    let mut e = Session::open(&own).unwrap();
    e.run("project.shareResources", &json!({"path": other})).unwrap();
    let there = elsewhere(&e);
    e.run("project.shareResources", &json!({"path": path})).unwrap();
    e.run("project.updatePool", &json!({"path": path, "name": "E.projectcraft", "as": "copy"})).unwrap();
    e.run("edit.undo", &json!({})).unwrap();
    assert_eq!(elsewhere(&e), there);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pool_is_written_only_when_it_can_be() {
    let dir = dir("refused");
    let path = dir.join("People.projectcraft");
    new("People").save_to(&path).unwrap();
    let mut a = plan(&dir, "A", 1);
    assert!(a.run("project.updatePool", &json!({"path": path, "name": "A.projectcraft"})).is_err(), "it shares none");
    a.run("project.shareResources", &json!({"path": path})).unwrap();
    // Open in a window.
    let locked = dir.join("locks");
    a.set_locks(Some(locked.clone()));
    std::fs::create_dir_all(&locked).unwrap();
    let key = locks::whole(&path).unwrap();
    let held = locks::lock(&locks::plan_lock(&locked, &key)).unwrap().unwrap();
    let before = std::fs::read(&path).unwrap();
    for command in ["project.updatePool", "project.leavePool"] {
        let e = a.run(command, &json!({"name": "A.projectcraft"})).unwrap_err().to_string();
        assert!(e.contains("open in a window"), "{e}");
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    drop(held);
    // Nor when it can't be told whether it is open: the lock's place, or its folder, is something else.
    let lock = locks::plan_lock(&locked, &key);
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    for place in [locked.clone(), path.clone()] {
        a.set_locks(Some(place));
        for command in ["project.updatePool", "project.leavePool"] {
            let e = a.run(command, &json!({"name": "A.projectcraft"})).unwrap_err().to_string();
            assert!(e.contains("can't tell whether"), "{e}");
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), before);
    std::fs::remove_dir(&lock).unwrap();
    a.set_locks(Some(locked));
    a.run("project.updatePool", &json!({"name": "A.projectcraft"})).unwrap();

    // Another format is only read.
    let xml = dir.join("People.xml");
    Session::open(&path).unwrap().save_to(&xml).unwrap();
    let was = std::fs::read(&xml).unwrap();
    a.run("project.refreshPool", &json!({"path": xml})).unwrap();
    assert!(a.run("project.updatePool", &json!({"path": xml, "name": "A.projectcraft"})).unwrap_err().to_string().contains("only be read"));
    assert_eq!(std::fs::read(&xml).unwrap(), was);

    // Rates in another currency, or a resource of another type: nothing changes on either side.
    let mut b = plan(&dir, "B", 1);
    b.run("project.setOptions", &json!({"currency": "EUR"})).unwrap();
    b.run("resource.set", &json!({"id": 1, "standardRate": 2000})).unwrap();
    let mut other = new("Yard");
    other.run("resource.add", &json!({"name": "Ann", "type": "Material"})).unwrap();
    let yard = dir.join("Yard.projectcraft");
    other.save_to(&yard).unwrap();
    let was = b.project.clone();
    assert!(b.run("project.shareResources", &json!({"path": yard, "planWins": true})).is_err());
    assert!(b.project == was && b.project.plan_id.is_none());
    b.run("project.shareResources", &json!({"path": path, "planWins": true})).unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(b.run("project.updatePool", &json!({"name": "B.projectcraft"})).unwrap_err().to_string().contains("currency"));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(b.project.other_plans.iter().all(|o| o.kept == Kept::FromPool));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Levelled around other plans' work, a plan's assignments can start later than its tasks once lasted.
#[test]
fn the_critical_chain_can_be_turned_off_after_leveling_around_another_plan() {
    let dir = dir("chain");
    let path = dir.join("Other.projectcraft");
    projectcraft_engine::sample().save_to(&path).unwrap();
    let mut s = projectcraft_engine::sample();
    s.run("project.countPlan", &json!({"path": path})).unwrap();
    let work: Vec<_> = s.project.tasks.iter().map(|t| (t.id, t.duration)).collect();
    for id in ["chain.start", "project.level", "chain.stop"] {
        s.run(id, &json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    assert_eq!(s.project.tasks.iter().map(|t| (t.id, t.duration)).collect::<Vec<_>>(), work);
    std::fs::remove_dir_all(dir).unwrap();
}
