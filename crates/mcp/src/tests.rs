use serde_json::{Value, json};

use super::*;

/// A new folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("projectcraft-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn sample(policy: Policy) -> Server {
    Server::new(Plan::new(projectcraft_engine::sample(), policy))
}

/// What a tool answered, or why it didn't.
fn call(s: &mut Server, tool: &str, args: Value) -> Result<Value, String> {
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string();
    let answer = s.line(line.as_bytes()).unwrap();
    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    if answer["result"]["isError"] == json!(true) { Err(text.into()) } else { Ok(serde_json::from_str(text).unwrap()) }
}

fn run(s: &mut Server, id: &str, params: Value) -> Result<Value, String> {
    call(s, "run_command", json!({"command": id, "params": params}))
}

#[test]
fn a_session_from_the_start_to_an_edit_and_back() {
    let mut s = sample(Policy::default());
    let ping = json!({"jsonrpc": "2.0", "id": 4, "method": "ping"}).to_string();
    let lines = [
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}).to_string(),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        String::new(),
        json!({"jsonrpc": "2.0", "id": "a", "method": "tools/list"}).to_string(),
        "not json".into(),
        "x".repeat(MAX_LINE + 5),
        json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}).to_string(),
        json!({"id": 3, "method": "ping"}).to_string(),
        // The most there may be, not counting the end of the line.
        ping.clone() + &" ".repeat(MAX_LINE - ping.len()),
        String::new(),
    ];
    let mut out = Vec::new();
    s.serve(lines.join("\n").as_bytes(), &mut out).unwrap();
    let answers: Vec<Value> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(answers.len(), 7, "none to the notification or the blank line");
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(answers[1]["result"]["tools"].as_array().unwrap().len(), 7);
    assert!(answers[2]["error"]["code"] == -32700 && answers[3]["error"]["code"] == -32600);
    assert_eq!(answers[4], json!({"jsonrpc": "2.0", "id": 2, "result": {}}), "and it goes on after a long line");
    assert_eq!((&answers[5]["error"]["code"], &answers[6]["id"]), (&json!(-32600), &json!(4)));

    let before = call(&mut s, "get_tasks", json!({"count": 2})).unwrap();
    assert_eq!((before["tasks"].as_array().unwrap().len(), &before["next"]), (2, &json!(2)));
    run(&mut s, "task.setDuration", json!({"id": before["tasks"][0]["id"], "duration": 9})).unwrap();
    let after = call(&mut s, "get_tasks", json!({"count": 2})).unwrap();
    assert!(after["tasks"][0]["duration"] == "9d" && after["tasks"][0]["finish"] != before["tasks"][0]["finish"]);
    run(&mut s, "edit.undo", json!({})).unwrap();
    assert_eq!(call(&mut s, "get_tasks", json!({"count": 2})).unwrap(), before);
    assert!(call(&mut s, "get_resources", json!({})).unwrap()["resources"][0]["name"].is_string());
    assert!(call(&mut s, "get_project", json!({})).unwrap()["finish"].is_string());
    run(&mut s, "report.create", json!({"name": "Weekly", "template": "Table"})).unwrap();
    let report = call(&mut s, "get_report", json!({"name": "weekly", "fields": true})).unwrap();
    assert!(report["objects"][0]["object"]["type"] == "Table" && report["objects"][0]["drawn"]["warnings"] == json!([]), "{report}");
    assert!(report["fields"]["Tasks"].as_array().unwrap().contains(&json!("Work")));
    assert!(call(&mut s, "get_report", json!({"name": "x"})).is_err());
    let found = call(&mut s, "list_commands", json!({"find": "baseline"})).unwrap();
    assert!(found["commands"].as_array().unwrap().iter().any(|c| c["id"] == "baseline.set" && c["params"].is_object()));
}

/// Every command, however it is called: what isn't allowed never runs, and no path outside goes through.
#[test]
fn nothing_goes_past_what_the_owner_allowed() {
    let dir = folder("gate");
    let outside = folder("outside").join("theirs.projectcraft");
    projectcraft_engine::sample().save_to(&outside).unwrap();
    let files = Some(FilesDir::new(&dir).unwrap());
    for c in projectcraft_engine::commands() {
        let takes_path = (c.schema)().pointer("/properties/path").is_some();
        for (policy, given) in [(Policy::default(), "a.xml"), (Policy { files: files.clone(), ..Policy::default() }, outside.to_str().unwrap())] {
            let mut s = sample(policy);
            let was = s.plan.session.project.clone();
            let mut params = json!({"ids": [1], "id": 1, "name": "x", "format": "mspdi", "predecessor": 1});
            let wants = (c.schema)()["properties"].as_object().unwrap().clone();
            params.as_object_mut().unwrap().retain(|k, _| wants.contains_key(k));
            if takes_path {
                params["path"] = json!(given);
            }
            let got = run(&mut s, c.id, params);
            if takes_path || c.effect == projectcraft_engine::Effect::File {
                let why = got.unwrap_err();
                assert!(why.contains("owner"), "{}: {why}", c.id);
                assert_eq!(s.plan.session.project, was, "{}", c.id);
            } else if c.effect == projectcraft_engine::Effect::Destructive && c.id != "baseline.set" {
                assert!(got.unwrap_err().contains("--allow destructive"), "{}", c.id);
                assert_eq!(s.plan.session.project, was, "{}", c.id);
            }
        }
    }
    let mut s = sample(Policy::default());
    let budget = json!({"resource": 1, "date": "2026-11-02", "amount": "", "baseline": 0});
    assert!(run(&mut s, "resource.setDayBudget", budget).unwrap_err().contains("--allow destructive"));
    assert_eq!(call(&mut s, "get_resources", json!({})).unwrap()["resources"][0]["maxUnitsPercent"], 100.0);
    // Without a path a command would look where the plan itself says.
    let mut s = sample(Policy { allow: Allow::ALL.to_vec(), files });
    assert!(run(&mut s, "project.saveInserted", json!({"name": "x"})).unwrap_err().contains("path"));
    run(&mut s, "task.delete", json!({"ids": [1]})).unwrap();
}

#[test]
fn files_stay_in_the_folder_and_none_is_written_over() {
    let dir = folder("files");
    let mut s = sample(Policy { files: Some(FilesDir::new(&dir).unwrap()), ..Policy::default() });
    let export = |s: &mut Server, path: &str| run(s, "file.export", json!({"format": "csv", "path": path}));
    assert!(export(&mut s, "sheet.csv").unwrap()["report"].is_string());
    let held = std::fs::read(dir.join("sheet.csv")).unwrap();
    assert!(export(&mut s, "sheet.csv").unwrap_err().contains("already there"));
    assert_eq!(std::fs::read(dir.join("sheet.csv")).unwrap(), held);
    for bad in ["../up.csv", "/etc/x.csv", "", "no/such/x.csv", ".hidden.csv", "a/../../b.csv", "nul\0.csv"] {
        assert!(export(&mut s, bad).unwrap_err().contains("only files inside"), "{bad:?}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc", dir.join("away")).unwrap();
        std::os::unix::fs::symlink("/tmp/not-there.csv", dir.join("link.csv")).unwrap();
        assert!(export(&mut s, "away/x.csv").unwrap_err().contains("only files inside"));
        assert!(export(&mut s, "link.csv").unwrap_err().contains("already there"));
        let read = |s: &mut Server, path: &str| run(s, "file.compare", json!({"path": path})).unwrap_err();
        assert_eq!(read(&mut s, "away/passwd").replace("passwd", "x"), read(&mut s, "away/x"), "it can't be asked what is outside");
    }
    assert!(call(&mut s, "save", json!({"copy": "copy.projectcraft"})).is_ok());
    assert!(call(&mut s, "save", json!({"copy": "copy.xml"})).is_err());
    // A name taken for what then fails is given back, and a check makes no file.
    assert!(run(&mut s, "file.export", json!({"format": "none", "path": "none.csv"})).is_err());
    run(&mut s, "file.exportCheck", json!({"format": "csv", "path": "check.csv"})).unwrap();
    assert!(!dir.join("none.csv").exists() && !dir.join("check.csv").exists() && !dir.join("copy.projectcraft.bak").exists());
    // Another program's file that turns up after the first look is not written over either.
    let files = FilesDir::new(&dir).unwrap();
    files
        .new_file("race.csv", |to| {
            assert!(files.new_file("race.csv", |_| Ok(())).unwrap_err().contains("already there"));
            std::fs::write(to, "first").map_err(|e| e.to_string())
        })
        .unwrap();
    assert_eq!(std::fs::read(dir.join("race.csv")).unwrap(), b"first");
    assert!(run(&mut s, "file.compare", json!({"path": "copy.projectcraft"})).unwrap()["report"].is_string());
}

#[test]
fn a_plan_is_saved_only_when_allowed_and_not_over_someone_else_s_change() {
    let path = folder("save").join("plan.projectcraft");
    projectcraft_engine::sample().save_to(&path).unwrap();
    let open = |allow| Server::new(Plan::open(&path, Policy { allow, files: None }).unwrap());
    let name = |s: &mut Server, name: &str| run(s, "project.rename", json!({"name": name})).unwrap();
    let mut s = open(vec![]);
    name(&mut s, "No");
    assert!(call(&mut s, "save", json!({})).unwrap_err().contains("--allow save"));
    let mut s = open(vec![Allow::Save]);
    for n in ["One", "Two"] {
        name(&mut s, n);
        call(&mut s, "save", json!({})).unwrap();
        assert_eq!(Session::open(&path).unwrap().project.name, n);
    }
    // A copy meant, but said wrongly.
    let held = std::fs::read(&path).unwrap();
    name(&mut s, "Copy");
    for bad in [json!({"copy": 5}), json!({"copy": null}), json!({"copyy": "x.projectcraft"}), json!([1])] {
        assert!(call(&mut s, "save", bad).unwrap_err().contains("save"));
    }
    assert_eq!(std::fs::read(&path).unwrap(), held);
    projectcraft_engine::sample().save_to(&path).unwrap();
    name(&mut s, "Three");
    assert!(call(&mut s, "save", json!({})).unwrap_err().contains("changed by someone else"));
    assert_ne!(Session::open(&path).unwrap().project.name, "Three");
    assert!(call(&mut sample(Policy { allow: Allow::ALL.to_vec(), files: None }), "save", json!({})).unwrap_err().contains("no file yet"));
}

/// A plan inserted in this one is read from its own file when a task of it is changed, though the
/// command names no file.
#[test]
fn an_inserted_plan_s_file_is_read_and_written_only_when_allowed() {
    let dir = folder("inserted");
    let frame = dir.join("Frame.projectcraft");
    projectcraft_engine::sample().save_to(&frame).unwrap();
    let main = dir.join("main.projectcraft");
    let mut s = projectcraft_engine::sample();
    s.run("project.insertProject", &json!({"path": frame})).unwrap();
    s.save_to(&main).unwrap();
    let there = s.project.tasks.last().unwrap().id.0;
    let rename = |s: &mut Server| run(s, "task.rename", json!({"id": there, "name": "Theirs"}));
    let open =
        |files: Option<&Path>, allow| Server::new(Plan::open(&main, Policy { files: files.map(|f| FilesDir::new(f).unwrap()), allow }).unwrap());
    assert!(rename(&mut open(None, Allow::ALL.to_vec())).unwrap_err().contains("--files"));
    assert!(rename(&mut open(Some(&folder("elsewhere")), Allow::ALL.to_vec())).unwrap_err().contains("isn't in a folder"));
    let held = std::fs::read(&frame).unwrap();
    let save = |s: &mut Server| run(s, "project.saveInserted", json!({"name": "Frame.projectcraft", "path": "Frame.projectcraft"}));
    let mut s = open(Some(&dir), vec![Allow::Destructive]);
    rename(&mut s).unwrap();
    assert!(save(&mut s).unwrap_err().contains("--allow save"));
    assert_eq!(std::fs::read(&frame).unwrap(), held);
    let mut s = open(Some(&dir), vec![Allow::Save]);
    rename(&mut s).unwrap();
    save(&mut s).unwrap();
    assert_ne!(std::fs::read(&frame).unwrap(), held);
    // Nor through a plan inserted in the inserted one, which a link takes out of the folder.
    #[cfg(unix)]
    {
        let outside = folder("inserted-outside").join("Deep.projectcraft");
        projectcraft_engine::sample().save_to(&outside).unwrap();
        let deep = dir.join("Deep.projectcraft");
        std::os::unix::fs::symlink(&outside, &deep).unwrap();
        let mut middle = projectcraft_engine::sample();
        middle.run("project.insertProject", &json!({"path": deep})).unwrap();
        middle.save_to(&dir.join("Middle.projectcraft")).unwrap();
        let mut top = projectcraft_engine::sample();
        top.run("project.insertProject", &json!({"path": dir.join("Middle.projectcraft")})).unwrap();
        let last = top.project.tasks.last().unwrap().id.0;
        top.save_to(&main).unwrap();
        let rename = |s: &mut Server| run(s, "task.rename", json!({"id": last, "name": "Deepest"}));
        assert!(rename(&mut open(Some(&dir), vec![])).unwrap_err().contains("isn't in a folder"));
        std::fs::remove_file(&deep).unwrap();
        std::fs::copy(&outside, &deep).unwrap();
        rename(&mut open(Some(&dir), vec![])).unwrap();
    }
}

/// Whatever it was started with: its owner saves a plan open in a window, and those inserted in it.
#[test]
fn nothing_is_saved_from_a_window_but_a_copy() {
    let dir = folder("window");
    let mut s = Server::new(Plan::in_window(Policy { files: Some(FilesDir::new(&dir).unwrap()), allow: Allow::ALL.to_vec() }));
    assert!(call(&mut s, "save", json!({})).unwrap_err().contains("they save it there"));
    assert!(run(&mut s, "project.saveInserted", json!({"name": "x", "path": "x.projectcraft"})).unwrap_err().contains("owner's window"));
    call(&mut s, "save", json!({"copy": "copy.projectcraft"})).unwrap();
}

/// The pool is another file, out of undo's reach: written only where files are allowed, with both
/// kinds of leave, and never for a plan open in a window.
#[test]
fn a_resource_pool_is_updated_only_with_the_owners_leave() {
    let dir = folder("pool");
    let pool = dir.join("People.projectcraft");
    projectcraft_engine::sample().save_to(&pool).unwrap();
    let main = dir.join("main.projectcraft");
    let mut own = projectcraft_engine::sample();
    own.project.name = "Main".into();
    own.save_to(&main).unwrap();
    let before = std::fs::read(&pool).unwrap();
    let files = || Some(FilesDir::new(&dir).unwrap());
    let path = json!({"path": "People.projectcraft"});
    let update = json!({"path": "People.projectcraft", "name": "main.projectcraft"});
    for (allow, wants) in [(vec![], "--allow destructive"), (vec![Allow::Destructive], "--allow save"), (vec![Allow::Save], "--allow destructive")] {
        let mut s = Server::new(Plan::open(&main, Policy { files: files(), allow }).unwrap());
        // Sharing, refreshing and looking are ordinary.
        assert!(run(&mut s, "project.shareResources", path.clone()).unwrap()["report"].is_string());
        run(&mut s, "project.refreshPool", path.clone()).unwrap();
        assert!(run(&mut s, "project.checkPool", update.clone()).unwrap()["report"].as_str().unwrap().contains("version"));
        for id in ["project.updatePool", "project.leavePool"] {
            assert!(run(&mut s, id, update.clone()).unwrap_err().contains(wants), "{id}");
        }
    }
    assert_eq!(std::fs::read(&pool).unwrap(), before);
    let mut s = Server::new(Plan::open(&main, Policy { files: files(), allow: Allow::ALL.to_vec() }).unwrap());
    run(&mut s, "project.shareResources", path).unwrap();
    // Its ID must be in its file before the pool has work under it.
    assert!(run(&mut s, "project.updatePool", update.clone()).unwrap_err().contains("save the plan first"));
    assert_eq!(std::fs::read(&pool).unwrap(), before);
    call(&mut s, "save", json!({})).unwrap();
    // Without a path it would look where the plan says.
    assert!(run(&mut s, "project.updatePool", json!({"name": "main.projectcraft"})).unwrap_err().contains("path"));
    run(&mut s, "project.updatePool", update.clone()).unwrap();
    assert_ne!(std::fs::read(&pool).unwrap(), before);
    // A copy is saved with an ID of its own.
    let id = |path: &Path| Session::open(path).unwrap().project.plan_id;
    let copy = dir.join("copy.projectcraft");
    std::fs::copy(&main, &copy).unwrap();
    let mut s = Server::new(Plan::open(&copy, Policy { files: files(), allow: Allow::ALL.to_vec() }).unwrap());
    run(&mut s, "project.updatePool", json!({"path": "People.projectcraft", "name": "copy.projectcraft", "as": "copy"})).unwrap();
    assert!(id(&copy).is_some() && id(&copy) != id(&main));
    assert_eq!(Session::open(&pool).unwrap().project.other_plans.len(), 2);
    let mut s = Server::new(Plan::in_window(Policy { files: files(), allow: Allow::ALL.to_vec() }));
    assert!(run(&mut s, "project.updatePool", update).unwrap_err().contains("owner's window"));
}

/// Tasks are named by number, and another plan has the same ones.
#[test]
fn what_was_meant_for_one_plan_never_changes_the_next() {
    let mut s = Server::new(Plan::in_window(Policy::default()));
    let mut plan = projectcraft_engine::sample();
    let mut ask = |which: u64, tool: &str, args: Value| {
        let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string();
        let answer: Value = serde_json::from_str(&s.lent(&mut plan, which, line.as_bytes())).unwrap();
        (answer["result"]["isError"] == json!(false), plan.project.tasks[0].name.clone())
    };
    let rename = |name: &str| json!({"command": "task.rename", "params": {"id": 1, "name": name}});
    assert_eq!(ask(1, "run_command", rename("A")), (true, "A".into()));
    assert_eq!(ask(2, "run_command", rename("B")), (false, "A".into()));
    assert_eq!(ask(2, "run_command", rename("B")), (false, "A".into()), "nor when it is said again");
    assert!(!ask(2, "get_tasks", json!({})).0);
    assert!(ask(2, "get_project", json!({})).0);
    assert_eq!(ask(2, "run_command", rename("B")), (true, "B".into()));
}

proptest::proptest! {
    #[test]
    fn any_line_is_answered_or_passed_over(line in proptest::collection::vec(proptest::num::u8::ANY, 0..200), tool in "[a-z_]{0,14}", n in proptest::num::u64::ANY) {
        let mut s = sample(Policy::default());
        s.line(&line);
        for args in [json!(null), json!([n]), json!({"from": n, "count": n}), json!({"command": tool, "params": n}), json!({"find": tool, "copy": tool})] {
            for name in ["get_tasks", "get_resources", "run_command", "list_commands", "save", tool.as_str()] {
                s.line(json!({"jsonrpc": "2.0", "id": n, "method": "tools/call", "params": {"name": name, "arguments": args}}).to_string().as_bytes());
            }
        }
    }
}

/// Whether a linked file is there isn't an assistant's to find out.
#[test]
fn get_report_says_nothing_of_files_the_owner_didnt_give() {
    let dir = std::env::temp_dir().join(format!("projectcraft-mcp-links-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("there.png"), "no picture").unwrap();
    let mut session = projectcraft_engine::sample();
    session.set_folder(Some(&dir));
    session.run("report.create", &json!({"name": "R"})).unwrap();
    let objects = json!([{"type": "Picture", "link": "there.png"}, {"type": "Picture", "link": "gone.png"}]);
    session.run("report.addObjects", &json!({"report": "R", "objects": objects})).unwrap();
    // Drawn for the owner first.
    assert!(session.report_canvas("R", Default::default()).is_some());
    let mut s = Server::new(Plan::new(session, Policy::default()));
    let report = call(&mut s, "get_report", json!({"name": "R"})).unwrap();
    let said: Vec<String> = (0..2).map(|i| report["objects"][i]["drawn"]["warnings"].to_string().replace("there.png", "gone.png")).collect();
    assert!(said[0] == said[1] && said[0].contains("--files"), "{said:?}");
    std::fs::remove_dir_all(dir).unwrap();
}

/// A cut that is followed by levelling answers with both: what was cut, and who is still overallocated.
#[test]
fn what_levelling_left_is_said_beside_a_command_s_own_report() {
    let mut policy = Policy::default();
    policy.option("--allow", "destructive").unwrap();
    let mut s = sample(policy);
    for id in [2, 3] {
        run(&mut s, "task.setPriority", json!({"id": id, "priority": 1000})).unwrap();
    }
    run(&mut s, "project.setLeveling", json!({"automatic": true})).unwrap();
    let done = run(&mut s, "edit.cut", json!({"ids": [8]})).unwrap();
    let report = done["report"].as_str().unwrap();
    assert!(report.contains("Settled in") && report.contains("Still overallocated: Priya Shah"), "{report}");
}
