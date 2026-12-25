//! `projectcraft-cli export SOURCE --format FORMAT OUT` writes a copy for another program.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_projectcraft-cli"))
}

fn tmp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("projectcraft-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn export_csv_writes_the_task_sheet_and_it_imports_again() {
    let dir = tmp_dir("export-csv");
    let out = dir.join("Office move.csv");
    let run = cli().args(["export", "--sample", "--format", "csv"]).arg(&out).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let bytes = fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"\xEF\xBB\xBFID,Task Name,Duration,"), "{}", String::from_utf8_lossy(&bytes));
    assert!(bytes.ends_with(b"\r\n"));
    let back = cli().args(["schedule", "--import"]).arg(&out).output().unwrap();
    assert!(back.status.success(), "{}", String::from_utf8_lossy(&back.stderr));
    assert!(String::from_utf8_lossy(&back.stdout).contains("Agree the brief"));
}

#[test]
fn export_refuses_a_wrong_name_or_format() {
    let dir = tmp_dir("export-bad");
    for (format, name) in [("csv", "plan.xml"), ("csv", "plan.projectcraft"), ("xer", "plan.csv")] {
        let run = cli().args(["export", "--sample", "--format", format]).arg(dir.join(name)).output().unwrap();
        assert!(!run.status.success(), "{format} {name}");
        assert!(!dir.join(name).exists(), "{name} was written");
    }
}

#[test]
fn export_prints_its_report_and_no_loss_refuses_a_lossy_one() {
    let dir = tmp_dir("export-loss");
    // The sample's CSV leaves out its resources' rates: a loss.
    let csv = dir.join("plan.csv");
    let run = cli().args(["export", "--sample", "--format", "csv"]).arg(&csv).arg("--no-loss").output().unwrap();
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{err}");
    assert!(!csv.exists(), "--no-loss wrote nothing");
    assert!(err.contains("Exported 8 tasks to CSV.") && err.contains("Dropped: "), "{err}");
    let run = cli().args(["export", "--sample", "--format", "csv"]).arg(&csv).output().unwrap();
    assert!(run.status.success() && csv.exists(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stderr).contains("Dropped: "));
    // Its Microsoft Project XML only converts: --no-loss writes it.
    let xml = dir.join("plan.xml");
    let run = cli().args(["export", "--sample", "--format", "mspdi", "--no-loss"]).arg(&xml).output().unwrap();
    assert!(run.status.success() && xml.exists(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stderr).contains("Converted: Material rates"));
}

/// `schedule --sample | head`: the reader goes away before the output does.
#[test]
fn an_output_closed_early_is_no_crash() {
    for args in [&["schedule", "--sample"][..], &["commands"][..]] {
        let mut run = cli().args(args).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
        drop(run.stdout.take());
        let out = run.wait_with_output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn save_leaves_another_programs_xml_alone_and_export_leaves_a_plan_kept_as_xml() {
    let dir = tmp_dir("save-xml");
    let path = dir.join("Plan.xml");
    let save = || cli().args(["run", "--sample", "--save"]).arg(&path).output().unwrap().status.success();
    let export = || cli().args(["export", "--sample", "--format", "mspdi"]).arg(&path).output().unwrap().status.success();
    assert!(export());
    assert!(!save(), "that file has nothing of ProjectCraft's own");
    fs::remove_file(&path).unwrap();
    assert!(save() && save());
    assert!(!export(), "it would leave out what only ProjectCraft holds");
}
