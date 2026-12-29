//! ProjectCraft command line.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::io::Write as _;
use std::process::ExitCode;

use projectcraft_engine::Session;
use projectcraft_engine::model::{days_text, duration_text, preds_text};
use serde_json::Value;

const USAGE: &str = "\
usage:
  projectcraft-cli commands [--json]                         list every command, its effect and params
  projectcraft-cli run SOURCE [--cmd ID[=JSON]]... [--save OUT]
  projectcraft-cli schedule SOURCE                           print the task sheet with its dates and % complete
  projectcraft-cli compare OLD SOURCE                        list the tasks added, removed and changed since OLD, a file
  projectcraft-cli export SOURCE --format mspdi OUT.xml      write a copy as Microsoft Project XML
  projectcraft-cli export SOURCE --format csv OUT.csv        write the task sheet's shown columns as CSV
  projectcraft-cli export SOURCE --format mpp OUT.mpp        write a Microsoft Project file (experimental)
      [--no-loss]                                            refuse (write nothing) if the file would lose anything
  projectcraft-cli mcp FILE|--sample [--files FOLDER] [--allow destructive|save]...
                                                             an MCP server on stdin and stdout, for an AI assistant (docs/mcp.md)
  projectcraft-cli mcp --connect PORT                        the same, on the plan open in a window started with --control=PORT
  projectcraft-cli --version                                 print the version

SOURCE is --sample, a .projectcraft or Microsoft Project XML FILE, or --import FILE: Microsoft Project .mpp or XML, an .xlsx or a .csv
(Task Name column required), imported as a new project (its import report goes to stderr; --save
writes a .projectcraft or .xml plan, never the import). An export's report, of what the file loses or changes,
goes to stderr.
";

/// What came of writing to the output: one closed early (`| head`) has all it wanted. `println!` would panic.
fn written(r: std::io::Result<()>) -> Result<(), String> {
    match r {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(format!("couldn't write the output: {e}")),
        _ => Ok(()),
    }
}

macro_rules! say {
    ($($t:tt)*) => { written(write!(std::io::stdout(), $($t)*))? };
}
macro_rules! sayln {
    ($($t:tt)*) => { written(writeln!(std::io::stdout(), $($t)*))? };
}
/// Reports and warnings: with nowhere to say them, the work goes on.
macro_rules! note {
    ($($t:tt)*) => {{ let _ = write!(std::io::stderr(), $($t)*); }};
}
macro_rules! noteln {
    ($($t:tt)*) => {{ let _ = writeln!(std::io::stderr(), $($t)*); }};
}

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            noteln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The session `args` name, and how many of them that took.
fn open(args: &[String]) -> Result<(Session, usize), String> {
    match args.first().map(String::as_str) {
        Some("--import") => {
            let f = args.get(1).ok_or_else(|| format!("--import needs a file\n\n{USAGE}"))?;
            let mut s = Session::import_file(std::path::Path::new(f), None).map_err(|e| e.to_string())?;
            if let Some(report) = s.import_report() {
                note!("{}", report.text());
            }
            s.set_library(library());
            s.set_words(projectcraft_mcp::words_file().as_deref());
            s.set_locks(projectcraft_mcp::recovery_dir());
            Ok((s, 2))
        }
        source => Ok((open_one(source)?, 1)),
    }
}

fn open_one(source: Option<&str>) -> Result<Session, String> {
    let mut s = open_plan(source)?;
    s.set_library(library());
    s.set_words(projectcraft_mcp::words_file().as_deref());
    s.set_locks(projectcraft_mcp::recovery_dir());
    Ok(s)
}

/// The owner's report library: the window's.
fn library() -> Option<projectcraft_engine::library::Library> {
    projectcraft_mcp::library_dir().map(projectcraft_engine::library::Library::new)
}

fn open_plan(source: Option<&str>) -> Result<Session, String> {
    match source {
        Some("--sample") => Ok(projectcraft_engine::sample()),
        Some(f) => {
            let path = std::path::Path::new(f);
            let s = Session::open(path).map_err(|e| e.to_string())?;
            sweep(path);
            Ok(s)
        }
        None => Err(USAGE.into()),
    }
}

/// Removes the temporary files that unfinished saves left beside `path`, after an open or a save.
/// Never fatal: one that can't be removed is left where it is, with one line on stderr.
fn sweep(path: &std::path::Path) {
    if projectcraft_engine::sweep_stale_temps(path).failed {
        noteln!("warning: couldn't remove a temporary file left by an unfinished save beside {}", path.display());
    }
}

fn run(args: Vec<String>) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("projectcraft-cli {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("commands") if args.get(1).is_some_and(|a| a == "--json") => {
            sayln!("{}", serde_json::to_string_pretty(&projectcraft_engine::describe()).map_err(|e| e.to_string())?);
            Ok(())
        }
        Some("commands") => {
            for c in projectcraft_engine::describe().as_array().into_iter().flatten() {
                let s = |v: &Value| v.as_str().unwrap_or("").to_owned();
                sayln!("{:<22} {:<20} {:<12} {}", s(&c["id"]), s(&c["label"]), s(&c["effect"]), params_summary(&c["params"]));
            }
            Ok(())
        }
        Some("run") => {
            // Which version of the file the plan is in, marked before it is read, and the plan as it is there.
            let mark = |path: std::path::PathBuf| Some((projectcraft_engine::file_mark(&path)?, path));
            let changed = |(was, path): &(u64, std::path::PathBuf)| projectcraft_engine::file_mark(path) != Some(*was);
            let opened = args.get(1).filter(|a| !a.starts_with("--")).and_then(|a| mark(a.into()));
            let (mut s, used) = open(args.get(1..).unwrap_or_default())?;
            let mut own = opened.map(|file| (file, s.project.clone()));
            let mut it = args.iter().skip(1 + used);
            while let Some(a) = it.next() {
                let v = it.next().ok_or_else(|| format!("{a} needs a value"))?;
                match a.as_str() {
                    "--cmd" => {
                        let (id, params) = v.split_once('=').unwrap_or((v, "{}"));
                        let params = serde_json::from_str(params).map_err(|e| format!("{id}: params aren't JSON: {e}"))?;
                        let updates = id == "project.updatePool";
                        let saved = own.as_ref().filter(|((_, path), held)| updates && !projectcraft_engine::is_xml(path) && *held == s.project);
                        let saved = saved.map(|(file, _)| file.clone());
                        if updates && saved.is_none() {
                            return Err(format!(
                                "{id}: --save the plan to a .projectcraft file first: the pool is given the work that is in its file, under the ID there"
                            ));
                        }
                        if let Some((_, path)) = saved.as_ref().filter(|file| changed(file)) {
                            return Err(format!("{id}: {} has been changed since it was read: nothing was written", path.display()));
                        }
                        let plan_id = s.project.plan_id;
                        s.run(id, &params).map_err(|e| format!("{id}: {e}"))?;
                        // A copy has an ID of its own now, which its file must have too.
                        if let Some(file) = saved.filter(|_| s.project.plan_id != plan_id) {
                            let unsaved = |e: String| format!("the pool is updated, but this plan couldn't be saved under its new ID: {e}");
                            if changed(&file) {
                                return Err(unsaved(format!("{} has been changed since it was read", file.1.display())));
                            }
                            let path = file.1;
                            let (_, now) = s.save_marked(&path).map_err(|e| unsaved(e.to_string()))?;
                            noteln!("{} saved with an ID of its own", path.display());
                            own = Some(((now, path), s.project.clone()));
                        }
                        if let Some(report) = s.level_report().filter(|_| id == "project.level").or(s.auto_levelled()) {
                            noteln!("{}", report.text(&s.project));
                        }
                        let said = match id {
                            "project.shareResources" | "project.refreshPool" => s.pool_refresh().map(|r| r.text()),
                            "project.checkPool" | "project.updatePool" => s.pool_change().map(|c| c.text()),
                            "library.save" | "report.saveFile" => s.left_linked_text(),
                            "project.checkSpelling" => Some(s.misspelt_text()),
                            "library.use" | "report.openFile" | "report.copyFrom" => s.brought().map(projectcraft_engine::library::Brought::text),
                            _ => None,
                        };
                        if let Some(said) = said.filter(|t| !t.is_empty()) {
                            noteln!("{said}");
                        }
                        match (id, s.simulated()) {
                            ("chain.start", _) => noteln!("{}", s.chain_text()),
                            ("chain.simulate", Some(found)) => noteln!("{}", found.text(&s.project)),
                            _ => {}
                        }
                        if (id == "file.export" || id == "file.exportCheck")
                            && let Some(report) = s.export_report()
                        {
                            note!("{}", report.text());
                        }
                    }
                    "--save" => {
                        let path = std::path::Path::new(v);
                        // A project is never written over (or as) a Microsoft Project file, a workbook or a CSV.
                        if path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| ["csv", "txt", "mpp", "mpt", "xlsx", "xlsm"].iter().any(|x| e.eq_ignore_ascii_case(x)))
                        {
                            return Err(format!(
                                "--save {v}: ProjectCraft saves .projectcraft files and Microsoft Project XML, not Microsoft Project files, workbooks or CSV"
                            ));
                        }
                        if projectcraft_engine::is_anothers(path) {
                            return Err(format!(
                                "--save {v}: another program was the last to save that file, and what ProjectCraft can't read in it would go; save under another name, or delete it first"
                            ));
                        }
                        let (_, now) = s.save_marked(path).map_err(|e| e.to_string())?;
                        sweep(path);
                        own = Some(((now, path.to_path_buf()), s.project.clone()));
                    }
                    _ => return Err(format!("unknown option {a}\n\n{USAGE}")),
                }
            }
            Ok(())
        }
        Some("compare") => {
            let old = args.get(1).ok_or_else(|| format!("compare needs an earlier file\n\n{USAGE}"))?;
            let old = Session::open_any(std::path::Path::new(old)).map_err(|e| e.to_string())?;
            let (new, _) = open(args.get(2..).unwrap_or_default())?;
            say!("{}", projectcraft_engine::model::compare_text(&new.differences_from(&old)));
            Ok(())
        }
        Some("export") => {
            let (mut s, used) = open(args.get(1..).unwrap_or_default())?;
            let rest = args.get(1 + used..).unwrap_or_default();
            let no_loss = rest.iter().any(|a| a == "--no-loss");
            let rest: Vec<&String> = rest.iter().filter(|a| *a != "--no-loss").collect();
            let (format, out) = match rest.as_slice() {
                [flag, code, out] if *flag == "--format" => (code.as_str(), out.as_str()),
                _ => return Err(format!("export needs --format mspdi, csv, txt, xlsx, pdf or mpp and a file to write\n\n{USAGE}")),
            };
            let format = projectcraft_engine::interchange::Format::from_code(format)
                .filter(|f| f.exports())
                .ok_or_else(|| format!("--format {format}: ProjectCraft exports mspdi (Microsoft Project XML), csv or txt (the task sheet), xlsx (an Excel workbook), pdf (pages to print) or mpp (a Microsoft Project file, experimental)"))?;
            let params = serde_json::json!({"format": format.code(), "path": out});
            if no_loss {
                s.run("file.exportCheck", &params).map_err(|e| e.to_string())?;
                if let Some(report) = s.export_report().filter(|r| r.has_loss()) {
                    note!("{}", report.text());
                    return Err(format!("--no-loss: the export would lose what is listed above; {out} not written"));
                }
            }
            s.run("file.export", &params).map_err(|e| e.to_string())?;
            if let Some(report) = s.export_report() {
                note!("{}", report.text());
            }
            noteln!("wrote {out}");
            Ok(())
        }
        Some("schedule") => {
            let (s, _) = open(args.get(1..).unwrap_or_default())?;
            let sched = s.schedule.as_ref().map_err(|e| format!("can't schedule: {e}"))?;
            sayln!("{}  (start {}, finish {})", s.project.name, s.project.start, sched.finish);
            sayln!(
                "{:>4}  {:<28} {:>5}  {:<10}  {:<10}  {:>4}  {:>5}  {:<12} {:>12}  resources",
                "UID",
                "Task Name",
                "Dur",
                "Start",
                "Finish",
                "%",
                "Slack",
                "preds",
                "Cost"
            );
            let costs = s.project.cost_by_task(s.schedule.as_ref().ok());
            let levels = projectcraft_engine::model::Outline::of(&s.project).levels;
            // Durations and slack are working minutes; shown in days, as entered.
            let day = s.project.minutes_per_day();
            for (t, level) in s.project.tasks.iter().zip(levels) {
                let Some(d) = sched.tasks.get(&t.id) else { continue };
                let crit = if d.critical { "*" } else { " " };
                // `!`: a constraint overrides a link (constraint conflict); `>`: it finishes after its deadline.
                let warn = if d.constraint_conflict {
                    "!"
                } else if d.deadline_missed {
                    ">"
                } else {
                    " "
                };
                // Subtasks indent two spaces a level.
                let name = format!("{}{}", "  ".repeat(level.saturating_sub(1).min(20) as usize), t.name);
                let line = format!(
                    "{:>4}{crit} {:<28} {:>6}  {}  {}  {:>3}%  {:>5}{warn} {:<12} {:>12}  {}",
                    t.id,
                    name,
                    duration_text(t.duration, t.duration_unit, &s.project.options),
                    d.start,
                    d.finish,
                    d.percent_complete,
                    days_text(d.slack, day),
                    preds_text(&t.preds, &s.project.options),
                    s.project.currency.format(costs.get(&t.id).copied().unwrap_or(0)),
                    s.project.resource_names(t.id)
                );
                sayln!("{}", line.trim_end());
            }
            sayln!("Total cost {}", s.project.currency.format(s.project.total_cost(s.schedule.as_ref().ok())));
            Ok(())
        }
        Some("mcp") => serve_mcp(args.get(1..).unwrap_or_default()),
        _ => Err(USAGE.into()),
    }
}

/// `mcp`: an AI assistant works on the plan until it closes the stream. Only its messages go to
/// stdout.
fn serve_mcp(args: &[String]) -> Result<(), String> {
    use projectcraft_mcp::{Plan, Policy, Server, control, settings_dir};
    let source = args.first().ok_or(USAGE)?;
    if source == "--connect" {
        let port = args.get(1).and_then(|p| p.parse().ok()).ok_or("--connect needs the port the window was started with")?;
        if args.len() > 2 {
            return Err("what the assistant may do is said when the window is started".into());
        }
        let settings = settings_dir().ok_or("there is no settings folder")?;
        return control::connect(port, &settings, std::io::stdin(), std::io::stdout().lock());
    }
    let mut policy = Policy::default();
    let mut rest = args.iter().skip(1);
    while let Some(a) = rest.next() {
        policy.option(a, rest.next().ok_or_else(|| format!("{a} needs a value"))?)?;
    }
    let mut plan = match source.as_str() {
        "--sample" => Plan::new(projectcraft_engine::sample(), policy),
        file => Plan::open(std::path::Path::new(file), policy)?,
    };
    plan.set_library(library());
    plan.set_words(projectcraft_mcp::words_file().as_deref());
    plan.session.set_locks(projectcraft_mcp::recovery_dir());
    written(Server::new(plan).serve(std::io::stdin().lock(), std::io::stdout().lock()))
}

/// `id: integer 1..4294967295, name?: string` from a params schema; `--json` gives the full schema.
fn params_summary(schema: &Value) -> String {
    let required: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let props = schema["properties"].as_object().into_iter().flatten();
    let parts: Vec<String> = props
        .map(|(k, p)| {
            let opt = if required.contains(&k.as_str()) { "" } else { "?" };
            let ty = p["description"].as_str().or(p["type"].as_str()).unwrap_or("any");
            let range = match (p["minimum"].as_i64(), p["maximum"].as_i64()) {
                (Some(a), Some(b)) => format!(" {a}..{b}"),
                _ => String::new(),
            };
            format!("{k}{opt}: {ty}{range}")
        })
        .collect();
    format!("{{{}}}", parts.join(", "))
}
