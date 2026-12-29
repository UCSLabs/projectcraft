//! The command line gives a pool only the work, and the ID, that a plan's file has.

use std::path::Path;
use std::process::{Command, Output};

use projectcraft_engine::Session;

#[test]
fn a_pool_is_updated_only_from_a_saved_plan() {
    let dir = std::env::temp_dir().join(format!("projectcraft-cli-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let run = |args: &[&str]| -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_projectcraft-cli"));
        c.current_dir(&dir).env("PROJECTCRAFT_PROFILE_DIR", dir.join("profile")).arg("run").args(args).output().unwrap()
    };
    let ok = |args: &[&str]| {
        let out = run(args);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    let id = |name: &str| Session::open(Path::new(&dir.join(name))).unwrap().project.plan_id;
    ok(&["--sample", "--save", "People.projectcraft"]);
    ok(&["--sample", "--save", "A.projectcraft"]);
    let pool = dir.join("People.projectcraft");
    let before = std::fs::read(&pool).unwrap();
    let share = r#"project.shareResources={"path":"People.projectcraft"}"#;
    // Another project than the pool, which is the sample too.
    let other = r#"task.rename={"id":1,"name":"Other"}"#;
    let update = r#"project.updatePool={"path":"People.projectcraft","name":"A.projectcraft"}"#;
    for save in [None, Some("A.xml")] {
        let mut args = vec!["A.projectcraft", "--cmd", other, "--cmd", share];
        args.extend(save.iter().flat_map(|to| ["--save", to]));
        args.extend(["--cmd", update]);
        let out = run(&args);
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("--save the plan"), "{out:?}");
    }
    assert_eq!(std::fs::read(&pool).unwrap(), before);
    ok(&["A.projectcraft", "--cmd", other, "--cmd", share, "--save", "A.projectcraft", "--cmd", update]);
    ok(&["A.projectcraft", "--cmd", update]);

    // A copy's file has the ID its work is under.
    std::fs::copy(dir.join("A.projectcraft"), dir.join("B.projectcraft")).unwrap();
    ok(&["B.projectcraft", "--cmd", r#"project.updatePool={"path":"People.projectcraft","name":"B.projectcraft","as":"copy"}"#]);
    assert!(id("B.projectcraft").is_some() && id("B.projectcraft") != id("A.projectcraft"));
    let there: Vec<_> = Session::open(&pool).unwrap().project.other_plans.iter().map(|o| o.id).collect();
    assert_eq!(there, [id("A.projectcraft"), id("B.projectcraft")]);
    std::fs::remove_dir_all(dir).unwrap();
}
