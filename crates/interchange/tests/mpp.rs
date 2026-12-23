//! `.mpp` import. The fixtures are invented plans saved by Microsoft Project, each with Project's
//! own XML of the same file; they live outside the repository (the owner's handover, copied to
//! `plan/handover/`), so the test that reads them is ignored by default:
//! `cargo test -p projectcraft-interchange --test mpp -- --ignored`.

use std::io::{Cursor, Write};
use std::path::PathBuf;

use projectcraft_interchange::{Format, ImportError, Outcome, detect, export, import};
use projectcraft_model as model;
use proptest::prelude::*;

fn fixtures() -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plan/handover/2_MPP-Format-Spec-and-Tool/fixtures");
    dir.is_dir().then_some(dir)
}

/// The differences between two JSON values, as `path: a != b` lines.
fn diff(path: &str, a: &serde_json::Value, b: &serde_json::Value, out: &mut Vec<String>) {
    use serde_json::Value::*;
    match (a, b) {
        (Object(x), Object(y)) => {
            for (k, v) in x {
                diff(&format!("{path}.{k}"), v, y.get(k).unwrap_or(&Null), out);
            }
            for (k, v) in y {
                if !x.contains_key(k) {
                    diff(&format!("{path}.{k}"), &Null, v, out);
                }
            }
        }
        (Array(x), Array(y)) if x.len() == y.len() => {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                diff(&format!("{path}[{i}]"), v, w, out);
            }
        }
        _ if a != b => out.push(format!("{path}: {a} != {b}")),
        _ => {}
    }
}

/// Project's XML with the resource calendars the `.mpp` doesn't hold taken off their resources.
/// The generated fixtures' resource calendars (UIDs 101 up) were saved as empty stubs, which
/// Project replaces with the project calendar when it opens the file; its XML, written before the
/// file was closed, still has them.
fn without_stub_calendars(xml: &str) -> String {
    let Some((head, rest)) = xml.split_once("<Resources>") else { return xml.to_string() };
    let Some((resources, tail)) = rest.split_once("</Resources>") else { return xml.to_string() };
    let kept: Vec<&str> = resources.lines().filter(|l| !l.trim().starts_with("<CalendarUID>10")).collect();
    format!("{head}<Resources>{}</Resources>{tail}", kept.join("\n"))
}

/// Differences with a known cause; anything else fails.
fn explained(name: &str, line: &str) -> bool {
    // Day-by-day work is dropped from both; Project's XML writes it out for more assignments than
    // the file stores it for.
    line.contains("imephased data (")
        // Where the file keeps an assignment's delay isn't known, so an `.mpp`'s isn't reported.
        || line.contains("Dropped: Assignment delay (")
        // The generated fixtures' stub resource calendars: see `without_stub_calendars`.
        || line.contains("Converted: Resource calendar (") || line.contains("Resource calendars (Unassigned (UID 10")
        // Project 2007's layout is known for its core fields only: not the actual start of a task
        // started at 0%, some actual costs, flags, or assignment baselines.
        || (name == "FixtureA_2007"
            && [".actual_start: null", "Actual cost (", "Assignment actual cost (", "Custom fields (", "Assignment baselines (", "Dates differ: "]
                .iter()
                .any(|k| line.contains(k)))
}

#[test]
#[ignore = "reads the owner's fixtures from plan/handover"]
fn each_mpp_imports_as_projects_own_xml_of_it() {
    let Some(dir) = fixtures() else { return };
    let mut failed = Vec::new();
    for name in ["FixtureA", "FixtureB", "FixtureC", "FixtureD", "FixtureF", "FixtureA_2007", "V1", "Sample"] {
        let mpp = std::fs::read(dir.join(format!("{name}.mpp"))).unwrap();
        let xml_name = if dir.join(format!("{name}_out.xml")).exists() { format!("{name}_out.xml") } else { format!("{name}.xml") };
        let xml = std::fs::read(dir.join(xml_name)).unwrap();
        let a = import(Format::Mpp, &mpp).unwrap();
        let xml = String::from_utf8(xml).unwrap();
        let xml = if name.starts_with("Fixture") && name != "FixtureF" { without_stub_calendars(&xml) } else { xml };
        let b = import(Format::Mspdi, xml.as_bytes()).unwrap();
        // Written again as an `.mpp`, nothing changes that isn't known.
        let lost: Vec<String> = losses(&a.project).into_iter().filter(|l| !l.starts_with("Converted")).collect();
        // The Microsoft Project XML export of these plans has the same line about durations.
        let known = ["Dropped Assignment baselines", "ChangedOnExport assignments.duration"];
        assert!(lost.iter().all(|l| known.contains(&l.as_str())), "{name} written again: {lost:?}");
        assert_eq!(a.report.format, Format::Mpp);
        if name == "Sample" {
            // The total Microsoft Project shows for this plan: £9,850.00.
            assert_eq!(a.project.total_cost(None), 985_000);
        }
        let mut lines = Vec::new();
        diff("", &serde_json::to_value(&a.project).unwrap(), &serde_json::to_value(&b.project).unwrap(), &mut lines);
        lines.retain(|l| !l.starts_with(".name:"));
        let ra: Vec<_> = a.report.lines.iter().map(|l| (&l.feature, &l.place)).collect();
        let rb: Vec<_> = b.report.lines.iter().map(|l| (&l.feature, &l.place)).collect();
        for l in &a.report.lines {
            if !rb.contains(&(&l.feature, &l.place)) {
                lines.push(format!("report only from .mpp: {}: {} ({})", l.outcome.label(), l.feature, l.place));
            }
        }
        for l in &b.report.lines {
            if !ra.contains(&(&l.feature, &l.place)) {
                lines.push(format!("report only from XML: {}: {} ({})", l.outcome.label(), l.feature, l.place));
            }
        }
        lines.retain(|l| !explained(name, l));
        if !lines.is_empty() {
            failed.push(format!("{name}: {} differences\n  {}", lines.len(), lines.iter().take(25).cloned().collect::<Vec<_>>().join("\n  ")));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn not_an_mpp_is_refused() {
    assert_eq!(import(Format::Mpp, b"<Project/>").unwrap_err(), ImportError::NotMpp);
    let mut junk = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    junk.extend([0u8; 600]);
    assert!(matches!(import(Format::Mpp, &junk), Err(ImportError::MppDamaged(_))));
}

// A small plan written by hand from the layout description: no file of anyone else's.

const MAGIC: u32 = 0xFADF_ADBA;

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn put(b: &mut [u8], at: usize, v: &[u8]) {
    b[at..at + v.len()].copy_from_slice(v);
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

/// A stored date-time: 8:00 on day `day` (day 1 is 1984-01-01).
fn at_eight(day: u16) -> Vec<u8> {
    [4800u16, day].iter().flat_map(|v| v.to_le_bytes()).collect()
}

#[derive(Default)]
struct Rows {
    /// Fixed record, its flags item (from +8), the second record.
    fixed: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)>,
    /// UID, field ID, value.
    var: Vec<(u32, u32, Vec<u8>)>,
}

/// A table's streams, by name.
fn streams(t: &Rows) -> Vec<(&'static str, Vec<u8>)> {
    let n = t.fixed.len() as u32;
    let (mut meta, mut data, mut meta2, mut data2) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for (fixed, flags, second) in &t.fixed {
        meta.extend(u32s(&[0, data.len() as u32]));
        meta.extend(flags);
        meta2.extend(u32s(&[0, data2.len() as u32]));
        meta2.extend([0x40u8, 0, 0, 0]); // active
        data.extend(fixed);
        data2.extend(second);
    }
    let (mut vm, mut vd) = (Vec::new(), Vec::new());
    for (uid, field, value) in &t.var {
        vm.extend(u32s(&[*uid, vd.len() as u32, *field]));
        vd.extend(u32s(&[value.len() as u32]));
        vd.extend(value);
    }
    vec![
        ("FixedMeta", [u32s(&[MAGIC, 4, n, data.len() as u32]), meta].concat()),
        ("FixedData", data),
        ("Fixed2Meta", [u32s(&[MAGIC, 4, n, data2.len() as u32]), meta2].concat()),
        ("Fixed2Data", data2),
        ("VarMeta", [u32s(&[MAGIC, 0, t.var.len() as u32, 0, 0, vd.len() as u32]), vm].concat()),
        ("Var2Data", vd),
    ]
}

fn container(root: &str, streams: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut cf = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    cf.create_storage(format!("/{root}")).unwrap();
    for (path, bytes) in streams {
        let path = format!("/{root}/{path}");
        cf.create_storage_all(std::path::Path::new(&path).parent().unwrap()).unwrap();
        cf.create_stream(&path).unwrap().write_all(bytes).unwrap();
    }
    cf.flush().unwrap();
    cf.into_inner().into_inner()
}

const DAY: u16 = 15_710; // Monday 2027-01-04

/// Dig (2 days) then Pour (1 day, Ann at 50%), linked finish to start.
fn plan() -> Vec<(String, Vec<u8>)> {
    let mut props = Vec::new();
    let entries = [
        (0x0240_0002u32, at_eight(DAY)),
        (0x0240_0008, utf16("Shed")),
        (0x0240_000E, utf16("Standard")),
        (0x0240_001D, u32s(&[480])),
        (0x0240_001E, u32s(&[2400])),
        (0x0240_138F, 20u16.to_le_bytes().to_vec()),
    ];
    for (key, v) in &entries {
        props.extend(u32s(&[v.len() as u32, *key, 0]));
        props.extend(v);
    }
    let props = [u32s(&[0, 0, 0, entries.len() as u32]), props].concat();

    let mut tasks = Rows::default();
    tasks.fixed.push((vec![0; 16], vec![0; 39], vec![0; 64])); // placeholder
    for (id, uid, name, tenths, day) in [(1u32, 5u32, "Dig", 9600u32, DAY), (2, 3, "Pour", 4800, DAY + 2)] {
        let mut f = vec![0u8; 202];
        put(&mut f, 0, &u32s(&[id, uid]));
        put(&mut f, 0x4E, &500u16.to_le_bytes());
        put(&mut f, 0x54, &tenths.to_le_bytes());
        put(&mut f, 0x58, &tenths.to_le_bytes());
        put(&mut f, 0x60, &at_eight(day));
        put(&mut f, 0x68, &at_eight(day));
        for at in [0x42, 0x78, 0x84, 0x88, 0xB2, 0xB6] {
            put(&mut f, at, &[0xFF; 4]);
        }
        put(&mut f, 0xA4, &7u16.to_le_bytes());
        put(&mut f, 0xAC, &1u16.to_le_bytes());
        tasks.fixed.push((f, vec![0; 39], vec![uid as u8; 64]));
        tasks.var.push((uid, 0x0B40_000E, utf16(name)));
    }
    let mut gone = tasks.fixed[1].clone();
    gone.2 = vec![0; 64]; // a deleted row
    tasks.fixed.push(gone);

    let mut links = Rows::default();
    let mut l = u32s(&[1, 5, 3]);
    l.extend(1u16.to_le_bytes());
    l.extend(0i32.to_le_bytes());
    l.extend(7u16.to_le_bytes());
    links.fixed.push((l, vec![0; 4], vec![1; 48]));

    let mut resources = Rows::default();
    let mut f = vec![0u8; 172];
    put(&mut f, 0, &u32s(&[1, 1]));
    put(&mut f, 0x08, &10_000f64.to_le_bytes());
    put(&mut f, 0x10, &20f64.to_le_bytes());
    put(&mut f, 0x50, &3u16.to_le_bytes());
    let mut flags = vec![0u8; 29];
    flags[4] = 0b100; // work
    resources.fixed.push((f, flags, vec![1; 40]));
    resources.var.push((1, 0x0C40_0001, utf16("Ann")));

    let mut assignments = Rows::default();
    let mut f = vec![0u8; 110];
    put(&mut f, 0, &u32s(&[1, 3, 1]));
    put(&mut f, 0x0C, &5_000f64.to_le_bytes());
    put(&mut f, 0x14, &240_000f64.to_le_bytes());
    put(&mut f, 0x2C, &240_000f64.to_le_bytes());
    assignments.fixed.push((f, vec![0; 26], vec![1; 48]));

    let mut calendars = Rows::default();
    calendars.fixed.push((u32s(&[u32::MAX, u32::MAX, 1]), vec![0; 2], vec![1; 48]));
    calendars.var.push((1, 0x0D40_0001, utf16("Standard")));

    let mut out = vec![("Props".to_string(), props)];
    for (name, t) in [("TBkndTask", &tasks), ("TBkndCons", &links), ("TBkndRsc", &resources), ("TBkndAssn", &assignments), ("TBkndCal", &calendars)] {
        out.extend(streams(t).into_iter().map(|(s, b)| (format!("{name}/{s}"), b)));
    }
    out
}

#[test]
fn a_plan_written_from_the_layout_imports() {
    let file = container("   114", &plan());
    assert_eq!(detect(&file), Some(Format::Mpp));
    let i = import(Format::Mpp, &file).unwrap();
    let p = &i.project;
    assert_eq!(p.name, "Shed");
    // In row order, not Unique ID order; the deleted row is left out.
    assert_eq!(p.tasks.iter().map(|t| (t.name.as_str(), t.duration)).collect::<Vec<_>>(), [("Dig", 960), ("Pour", 480)]);
    assert_eq!(p.tasks[1].preds.len(), 1);
    assert_eq!(p.resources[0].name, "Ann");
    assert_eq!(p.resources[0].standard_rate, 2000);
    assert_eq!(p.assignments.len(), 1);
    assert!(!i.report.lines.iter().any(|l| l.outcome == Outcome::DatesDiffer && l.place.contains("Dig")), "{:?}", i.report.lines);
    assert!(p.tasks.len() <= model::MAX_TASKS);
}

#[test]
fn an_older_mpp_says_what_to_do() {
    assert_eq!(import(Format::Mpp, &container("   19", &[])).unwrap_err(), ImportError::MppTooOld);
}

/// The export's report, but for the warning each one has.
fn losses(p: &model::Project) -> Vec<String> {
    let e = export(Format::Mpp, p, model::schedule(p).ok().as_ref()).unwrap();
    assert_eq!(e.report.lines[0].feature, "Microsoft Project file");
    e.report.lines[1..].iter().map(|l| format!("{:?} {}", l.outcome, l.feature)).collect()
}

/// Plans with links, constraints, calendars, resources, costs and progress come back the same.
#[test]
fn an_exported_mpp_imports_as_the_same_project() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (name, want) in [
        ("garden-studio.xml", vec![]),
        ("patio-costs.xml", vec![]),
        ("parity/village-hall-kitchen.xml", vec![]),
        ("parity/garden-drainage.xml", vec!["Dropped Assignment baselines"]),
    ] {
        let p = import(Format::Mspdi, &std::fs::read(dir.join(name)).unwrap()).unwrap().project;
        assert_eq!(losses(&p), want, "{name}");
    }
    let empty = model::Project { tasks: vec![], assignments: vec![], ..import(Format::Mpp, &container("   114", &plan())).unwrap().project };
    assert_eq!(losses(&empty), Vec::<String>::new());
}

/// Every custom field of a task and a resource, but a resource's flags, which the report drops.
#[test]
fn custom_fields_survive_an_mpp() {
    use model::{CustomField, FieldKind, FieldTable, FieldValue as V};
    let mut p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let ann = p.add_resource(Some("Zoe"), model::ResourceType::Work, None).unwrap();
    let task = p.tasks[0].id;
    for f in CustomField::all().filter(|f| f.kind() != FieldKind::OutlineCode) {
        let n = i64::from(f.number());
        let v = match f.kind() {
            FieldKind::Text => V::Text(format!("Bay {n} £")),
            FieldKind::Number => V::Number(-12_345 * n),
            FieldKind::Flag => V::Yes,
            FieldKind::Cost => V::Cost(-101 * n),
            FieldKind::Duration => V::Duration(90 * n, model::DurationUnit::Days),
            _ => V::Date(p.start.add_days(n).unwrap()),
        };
        // One text field is left for ProjectCraft's own.
        if f.to_string() != "Text30" {
            p.set_task_field(task, f, Some(v.clone())).unwrap();
        }
        if f.kind() != FieldKind::Flag {
            p.set_resource_field(ann, f, Some(v)).unwrap();
        }
    }
    let text1 = CustomField::from_name("Text1").unwrap();
    p.set_field_name(FieldTable::Task, text1, "Site").unwrap();
    p.set_field_name(FieldTable::Resource, text1, "Team").unwrap();
    let back = import(Format::Mpp, &export(Format::Mpp, &p, None).unwrap().bytes).unwrap().project;
    assert_eq!(back.tasks[0].details.custom, p.tasks[0].details.custom);
    assert_eq!(back.resources.last().unwrap().details.custom, p.resources.last().unwrap().details.custom);
    assert_eq!((&back.task_fields, &back.resource_fields), (&p.task_fields, &p.resource_fields));
    // A named resource flag says some may be there, unread; a 2007 file always does for a task's.
    let flag = CustomField::from_name("Flag1").unwrap();
    p.set_field_name(FieldTable::Resource, flag, "Driver").unwrap();
    let says = |bytes: &[u8], what: &str| import(Format::Mpp, bytes).unwrap().report.lines.iter().any(|l| l.feature == what);
    assert!(says(&export(Format::Mpp, &p, None).unwrap().bytes, "Resource flags"));
    assert!(says(&container("   112", &plan()), "Flag fields") && !says(&container("   114", &plan()), "Flag fields"));
    p.set_resource_field(ann, CustomField::from_name("Flag1").unwrap(), Some(V::Yes)).unwrap();
    assert!(losses(&p).contains(&"Dropped Resource flags".to_owned()));
    p.set_rollup(CustomField::from_name("Number1").unwrap(), Some(model::Rollup::Sum)).unwrap();
    assert!(losses(&p).contains(&"Converted Roll-ups".to_owned()));
    // Outline codes and their tables aren't written.
    p.set_task_field(task, CustomField::from_name("Outline Code1").unwrap(), Some(V::Text("EMEA.UK".into()))).unwrap();
    let lost = losses(&p);
    assert!(["Dropped Outline codes", "Dropped Lookup tables"].iter().all(|l| lost.contains(&(*l).to_owned())), "{lost:?}");
}

/// Records name each other by GUID as well as by Unique ID: Microsoft Project opened a file without
/// them as an empty plan.
#[test]
fn tasks_links_and_assignments_name_each_other_in_the_file() {
    let p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let file = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap().bytes;
    let mut cf = cfb::CompoundFile::open(Cursor::new(file)).unwrap();
    let mut read = |table: &str| {
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut cf.open_stream(format!("/   114/{table}/Fixed2Data")).unwrap(), &mut b).unwrap();
        b
    };
    let (tasks, links, work, people) = (read("TBkndTask"), read("TBkndCons"), read("TBkndAssn"), read("TBkndRsc"));
    // Three empty records, then the project, Dig and Pour.
    let task = |row: usize, at: usize| &tasks[(3 + row) * 64 + at..][..16];
    let project = task(0, 0);
    assert_ne!(project, [0; 16]);
    assert_eq!((task(0, 0x18), task(1, 0x18), task(2, 0x18)), ([0; 16].as_slice(), project, project));
    assert_eq!((&links[0x10..0x20], &links[0x20..0x30]), (task(1, 0), task(2, 0)));
    // Ann is on Pour, the first assignment.
    assert_eq!((&work[0x10..0x20], &work[0x20..0x30]), (task(2, 0), &people[3 * 40..][..16]));
}

/// A date of zero is one in 1983: Microsoft Project showed a project whose tasks had it as their
/// actual finish as finishing on the day it starts.
#[test]
fn only_a_finished_task_has_an_actual_finish_in_the_file() {
    let mut p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let first = p.tasks[0].id;
    p.set_progress(first, &model::Progress { percent: Some(100), ..Default::default() }).unwrap();
    let s = model::schedule(&p).unwrap();
    let file = export(Format::Mpp, &p, Some(&s)).unwrap().bytes;
    let mut rows = Vec::new();
    let mut cf = cfb::CompoundFile::open(Cursor::new(file)).unwrap();
    std::io::Read::read_to_end(&mut cf.open_stream("/   114/TBkndTask/FixedData").unwrap(), &mut rows).unwrap();
    // Three empty records, then the project, Dig and Pour.
    let field = |row: usize, at: usize| &rows[48 + row * 202 + at..][..4];
    assert_eq!([field(0, 0x7C), field(2, 0x7C)], [[0xFF; 4]; 2]);
    assert_eq!(field(1, 0x7C), field(1, 0x64), "the finish, once finished");
    // The project is as long as from its first task to its last.
    let whole = s.project.as_ref().unwrap();
    assert_eq!(field(0, 0x54), u32::try_from((whole.actual_duration + whole.remaining_duration) * 10).unwrap().to_le_bytes());
}

#[test]
fn an_export_is_the_same_each_time_and_keeps_to_the_formats_dates() {
    let mut p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let s = model::schedule(&p).unwrap();
    let file = || export(Format::Mpp, &p, Some(&s)).unwrap().bytes;
    assert_eq!(file(), file());
    p.start = "1983-12-30".parse().unwrap();
    let e = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap_err();
    assert!(e.to_string().contains("1984-01-01"), "{e}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Damage anywhere in the container is an error or an import, never a panic.
    #[test]
    fn a_damaged_file_never_panics(hits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12), cut in prop::option::of(any::<prop::sample::Index>())) {
        let mut file = container("   114", &plan());
        for (at, v) in hits {
            let n = file.len();
            file[at.index(n)] = v;
        }
        if let Some(c) = cut {
            file.truncate(c.index(file.len()));
        }
        let _ = import(Format::Mpp, &file);
    }

    /// So is damage inside the tables, in a sound container, in either layout.
    #[test]
    fn damaged_tables_never_panic(which in any::<prop::sample::Index>(), at in any::<prop::sample::Index>(), junk in prop::collection::vec(any::<u8>(), 1..64), old in any::<bool>()) {
        let mut s = plan();
        let n = s.len();
        let bytes = &mut s[which.index(n)].1;
        if !bytes.is_empty() {
            let from = at.index(bytes.len());
            for (b, j) in bytes[from..].iter_mut().zip(junk) {
                *b = j;
            }
        }
        let _ = import(Format::Mpp, &container(if old { "   112" } else { "   114" }, &s));
    }

    /// And a calendar of any bytes at all.
    #[test]
    fn any_calendar_never_panics(blob in prop::collection::vec(any::<u8>(), 0..900)) {
        let mut cal = Rows::default();
        cal.fixed.push((u32s(&[u32::MAX, u32::MAX, 1]), vec![0; 2], vec![1; 48]));
        cal.var.push((1, 0x0D40_0008, blob));
        cal.var.push((1, 0x0D40_0001, utf16("Standard")));
        let mut s = plan();
        s.retain(|(n, _)| !n.starts_with("TBkndCal"));
        s.extend(streams(&cal).into_iter().map(|(n, b)| (format!("TBkndCal/{n}"), b)));
        let _ = import(Format::Mpp, &container("   114", &s));
    }
}
