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
        // The generated fixtures' stub resource calendars: see `without_stub_calendars`.
        || line.contains("Converted: Resource calendar (") || line.contains("Resource calendars (Unassigned (UID 10")
        // The days those calendars had off look like breaks in Project's day-by-day work.
        || (line.contains(".splits: null") && ["FixtureB", "FixtureD"].contains(&name))
        || (name == "FixtureB" && line.contains("Dates differ: Start and finish (ID 17 "))
        // Its XML leaves out the address of a material or a cost, and has an unnamed field of its own
        // (188744339) among the custom ones.
        || (line.contains(".details.email: ") && line.ends_with("!= null"))
        || line.contains("Dropped: Custom fields (")
        // Written without the author, which the file has.
        || (["V1", "Sample"].contains(&name) && line.starts_with(".properties: "))
        // Project 2007's layout is known for its core fields only: not the actual start of a task
        // started at 0%, some actual costs, flags, or assignment baselines.
        || (name == "FixtureA_2007"
            && [".actual_start: null", "Actual cost (", "Assignment actual cost (", ".details.custom", "Flag fields (", "Assignment baselines (", "Dates differ: "]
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
        // A task under way that stopped is written without the break, so it finishes sooner.
        let known = ["Dropped Assignment baselines", "ChangedOnExport assignments.duration", "Dropped Split tasks", "DatesDiffer Start and finish"];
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

/// Outline codes as Project keeps them, against the XML it made the file from.
#[test]
#[ignore = "reads the owner's fixtures from plan/handover"]
fn outline_codes_are_projects_own() {
    let Some(dir) = fixtures() else { return };
    let codes = |format, name: &str| {
        let p = import(format, &std::fs::read(dir.join(name)).unwrap()).unwrap().project;
        let values = |c: &model::FieldValues| {
            c.iter().filter(|(f, _)| f.kind() == model::FieldKind::OutlineCode).map(|(f, v)| (*f, p.field_text(v))).collect::<Vec<_>>()
        };
        let of: Vec<_> = p.tasks.iter().map(|t| (t.name.clone(), values(&t.details.custom))).collect();
        let lists: Vec<_> = p.task_fields.iter().map(|(f, s)| (*f, s.lookup.values.clone())).collect();
        (of, lists)
    };
    let (a, b) = (codes(Format::Mpp, "FixtureG3.mpp"), codes(Format::Mspdi, "FixtureG3_in.xml"));
    assert!(a.0.iter().any(|(_, v)| !v.is_empty()));
    assert_eq!(a, b);
}

/// The table of outline codes, the lists' rules and the codes' definitions, against Project's own
/// bytes; only the GUIDs, which are new in every file, and what isn't known differ.
#[test]
#[ignore = "reads the owner's fixtures from plan/handover"]
fn outline_codes_are_written_as_project_does() {
    let Some(dir) = fixtures() else { return };
    let project = std::fs::read(dir.join("FixtureG3.mpp")).unwrap();
    let ours = export(Format::Mpp, &import(Format::Mpp, &project).unwrap().project, None).unwrap().bytes;
    let read = |file: &[u8], name: &str| {
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut cfb::CompoundFile::open(Cursor::new(file)).unwrap().open_stream(format!("/   114/{name}")).unwrap(), &mut b)
            .unwrap();
        b
    };
    let number = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let both = |name: &str| (read(&project, name), read(&ours, name));
    let same = |name: &str| {
        let (a, b) = both(name);
        assert_eq!(a, b, "{name}");
    };
    same("TBkndOutlCode/FixedData");
    // Values by Unique ID and field, but the field whose use isn't known.
    let values = |file: &[u8]| {
        let (meta, data) = (read(file, "TBkndOutlCode/VarMeta"), read(file, "TBkndOutlCode/Var2Data"));
        let mut out: Vec<_> = meta[24..]
            .chunks(12)
            .map(|r| {
                let at = number(r, 4) as usize;
                (number(r, 0), number(r, 8), data[at + 4..at + 4 + number(&data, at) as usize].to_vec())
            })
            .filter(|(_, field, _)| *field != 0x1640_001F)
            .collect();
        out.sort();
        out
    };
    assert_eq!(values(&project), values(&ours));
    let (a, b) = both("TBkndOutlCode/Fixed2Data");
    let kinds = |b: &[u8]| b.chunks(34).map(|r| [r[16], r[17]]).collect::<Vec<_>>();
    assert_eq!((a.len(), kinds(&a), &a[a.len() - 154..a.len() - 136]), (b.len(), kinds(&b), &b[b.len() - 154..b.len() - 136]));
    let setting = |file: &[u8], key: u32| {
        let b = read(file, "Props");
        let mut at = 16;
        loop {
            let n = number(&b, at) as usize;
            if number(&b, at + 4) == key {
                return b[at + 12..at + 12 + n].to_vec();
            }
            at += 12 + n.next_multiple_of(2);
        }
    };
    let blank = |mut b: Vec<u8>, range: std::ops::Range<usize>| {
        b[range].fill(0);
        b
    };
    assert_eq!(blank(setting(&project, 0x0240_138C), 4..20), blank(setting(&ours, 0x0240_138C), 4..20));
    // The definition: after 12 bytes of the list's head and 8 of the entry's own.
    let definition = |file: &[u8]| {
        let b = read(file, "TBkndTask/Props");
        let at = b.windows(4).position(|w| w == 0x0440_0001u32.to_le_bytes()).unwrap() + 8;
        let r = b.len() - 88;
        assert_eq!(b.len() - at, 154);
        // Two bytes no one reads, the GUIDs, and four more unread.
        blank(blank(b[at..].to_vec(), r - at + 18..r - at + 52), 150..154)
    };
    assert_eq!(definition(&project), definition(&ours));
    // Every field said to be in the table is said as Project says it.
    for key in [0x0300_0019, 0x0002_0019, 0x0300_0014] {
        let all = setting(&project, key);
        for row in setting(&ours, key).chunks(28).filter(|r| key != 0x0300_0014 || number(r, 12) == 0x0B40_01A1) {
            let theirs = all.chunks(28).find(|r| number(r, 12) == number(row, 12)).unwrap();
            assert_eq!((&theirs[..16], &theirs[20..24]), (&row[..16], &row[20..24]), "{key:x}");
        }
    }
    println!("{:?}", String::from_utf8_lossy(&setting(&project, 0x0240_03E8)).replace('\0', ""));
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
    flags[4] = 0b1_0100; // work, and leveling delays it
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

/// Puts a table's streams in place of the plan's.
fn with(mut s: Vec<(String, Vec<u8>)>, table: &str, t: &Rows) -> Vec<(String, Vec<u8>)> {
    s.retain(|(n, _)| !n.starts_with(&format!("{table}/")));
    s.extend(streams(t).into_iter().map(|(n, b)| (format!("{table}/{n}"), b)));
    s
}

/// The plan's table with more values in it.
fn and_values(s: &[(String, Vec<u8>)], table: &str, more: &[(u32, u32, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
    let mut s = s.to_vec();
    let at = |s: &[(String, Vec<u8>)], part: &str| s.iter().position(|(n, _)| *n == format!("{table}/{part}")).unwrap();
    let (m, d) = (at(&s, "VarMeta"), at(&s, "Var2Data"));
    for (uid, field, value) in more {
        let start = s[d].1.len() as u32;
        s[m].1.extend(u32s(&[*uid, start, *field]));
        s[d].1.extend(u32s(&[value.len() as u32]));
        s[d].1.extend(value);
        let n = u32::from_le_bytes(s[m].1[8..12].try_into().unwrap());
        put(&mut s[m].1, 8, &(n + 1).to_le_bytes());
    }
    s
}

/// A list of places: North › Yard, North › Barn, South.
fn places(list: u8) -> Rows {
    let mut t = Rows::default();
    for (id, parent, level, text) in [(0u32, -1i32, 0u16, ""), (1, 0, 1, "North"), (2, 1, 2, "Yard"), (3, 1, 2, "Barn"), (4, 0, 1, "South")] {
        let mut f = u32s(&[id, id]);
        f.extend(level.to_le_bytes());
        f.extend(parent.to_le_bytes());
        let second = [vec![id as u8 + 0x10; 16], 21u16.to_le_bytes().to_vec(), vec![list; 16]].concat();
        t.fixed.push((f, vec![0; 4], second));
        if id > 0 {
            t.var.push((id, 0x1640_0016, utf16(text)));
        }
    }
    t.var.push((2, 0x1640_0008, utf16("Behind the shop")));
    t
}

fn choice(value: u8) -> Vec<u8> {
    [vec![1, 4, 0xFF, 0xFF, 0xFF, 0xFF], vec![value; 16], vec![0; 4]].concat()
}

#[test]
fn outline_codes_come_in_with_their_lists() {
    use model::{CustomField, FieldKind, FieldTable};
    let coded = with(plan(), "TBkndOutlCode", &places(0x77));
    let used = and_values(&coded, "TBkndTask", &[(5, 0x0B40_01A1, choice(0x12)), (3, 0x0B40_01A1, choice(0x14))]);
    let used = and_values(&used, "TBkndRsc", &[(1, 0x0C40_0117, choice(0x13))]);
    let i = import(Format::Mpp, &container("   114", &used)).unwrap();
    let p = &i.project;
    let code = CustomField::all().find(|f| f.kind() == FieldKind::OutlineCode && f.number() == 1).unwrap();
    let text = |v: &model::FieldValues| v.get(&code).map(|v| p.field_text(v));
    assert_eq!(p.tasks.iter().map(|t| text(&t.details.custom)).collect::<Vec<_>>(), [Some("North.Yard".into()), Some("South".into())]);
    assert_eq!(text(&p.resources[0].details.custom), Some("North.Barn".into()));
    let list = p.lookup(FieldTable::Task, code).unwrap();
    assert_eq!(
        list.values.iter().map(|v| (v.level, v.description.as_str())).collect::<Vec<_>>(),
        [(1, ""), (2, "Behind the shop"), (2, ""), (1, "")]
    );
    let about =
        |i: &projectcraft_interchange::Import| i.report.lines.iter().filter(|l| l.feature.contains("ookup") || l.feature.contains("ustom")).count();
    assert_eq!(about(&i), 0, "{:?}", i.report.lines);
    // A list no task uses can't be told to be any field's, and the report says so.
    assert_eq!(about(&import(Format::Mpp, &container("   114", &coded)).unwrap()), 1);
    // A value that isn't in a list, and a value that is its own parent.
    let odd = and_values(&coded, "TBkndTask", &[(5, 0x0B40_01A1, choice(0x55))]);
    assert_eq!(import(Format::Mpp, &container("   114", &odd)).unwrap().project.tasks[0].details.custom.len(), 0);
    let mut ring = places(0x77);
    put(&mut ring.fixed[1].0, 10, &1i32.to_le_bytes());
    let ring = and_values(&with(plan(), "TBkndOutlCode", &ring), "TBkndTask", &[(5, 0x0B40_01A1, choice(0x14))]);
    assert_eq!(import(Format::Mpp, &container("   114", &ring)).unwrap().project.tasks[0].details.custom.len(), 1);
}

/// The plan with one more project setting.
fn and_setting(s: &[(String, Vec<u8>)], key: u32, value: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut s = s.to_vec();
    let at = s.iter().position(|(n, _)| n == "Props").unwrap();
    let props = &mut s[at].1;
    props.extend(u32s(&[value.len() as u32, key, 0]));
    props.extend(value);
    let n = u32::from_le_bytes(props[12..16].try_into().unwrap());
    put(props, 12, &(n + 1).to_le_bytes());
    s
}

/// A value chosen from a text field's list is its text, and one of a number's isn't a number.
#[test]
fn a_value_chosen_from_a_list_is_its_text() {
    use model::CustomField;
    let coded = with(plan(), "TBkndOutlCode", &places(0x77));
    let used = and_values(&coded, "TBkndTask", &[(5, 0x0B40_0033, choice(0x14)), (5, 0x0B40_0057, choice(0x14)), (3, 0x0B40_0033, utf16("West"))]);
    let i = import(Format::Mpp, &container("   114", &used)).unwrap();
    let text = CustomField::from_name("Text1").unwrap();
    let held = |t: &model::Task| t.details.custom.iter().map(|(f, v)| (*f, i.project.field_text(v))).collect::<Vec<_>>();
    assert_eq!(i.project.tasks.iter().map(held).collect::<Vec<_>>(), [[(text, "South".into())], [(text, "West".into())]]);
    assert!(i.report.lines.iter().any(|l| l.feature == "Lookup tables"));
}

#[test]
fn a_wbs_definition_and_a_formula_come_in() {
    use model::{CodeKind, MaskLevel};
    // Numbers, a dash; then up to three capitals.
    let levels = [u32s(&[2, 0, '-' as u32, 0, 1 | 3 << 16, '.' as u32, 0, 7]), utf16("OM-")].concat();
    let coded = and_setting(&and_setting(&plan(), 0x0240_138B, &levels), 0x0240_13BE, &utf16("OM-"));
    let p = import(Format::Mpp, &container("   114", &coded)).unwrap().project;
    let level = |kind, length, separator: &str| MaskLevel { kind, length, separator: separator.into() };
    assert_eq!((p.wbs.prefix.as_str(), p.wbs.mask), ("OM-", vec![level(CodeKind::Numbers, 0, "-"), level(CodeKind::Uppercase, 3, ".")]));
    assert!(p.wbs.unique);
    // The same levels in an XML file, where Microsoft Project has them and where the schema does.
    let level = "<WBSMask><Level>1</Level><Type>1</Type><Length>3</Length><Separator>-</Separator></WBSMask>";
    for masks in [level.to_owned(), format!("<Masks>{level}</Masks>")] {
        let xml = format!(
            "<Project xmlns=\"http://schemas.microsoft.com/project\"><StartDate>2026-01-05T08:00:00</StartDate><WBSMasks><Prefix>A</Prefix>{masks}</WBSMasks>\
             <Tasks><Task><UID>1</UID><ID>1</ID><Name>Dig</Name></Task></Tasks></Project>"
        );
        let mask = import(Format::Mspdi, xml.as_bytes()).unwrap().project.wbs.mask;
        assert_eq!(mask, [MaskLevel { kind: CodeKind::Uppercase, length: 3, separator: "-".into() }]);
    }
    // Number1, whose one text ends after the ends of them all.
    let formula = [u32s(&[0, 1, 0x0B40_0057, 16, 0x5D, u32::MAX, 0x2C, 0x2C, 0x2C, 0x2C, 0x2C, 0x2C, 0x2C]), utf16("1+2")].concat();
    let i = import(Format::Mpp, &container("   114", &and_setting(&plan(), 0x0240_1390, &formula))).unwrap();
    let number1 = model::CustomField::from_name("Number1").unwrap();
    let s = &i.project.task_fields[&number1];
    assert_eq!((s.formula.as_str(), s.rollup), ("1+2", Some(model::Rollup::Maximum)));
    // One with something we don't have is said, and the rest kept.
    let odd = [u32s(&[0, 1, 0x0B40_0057, 16, 0x5D, u32::MAX, 0x2C, 0x2C, 0x2C, 0x2C, 0x2C, 0x2C, 0x2C]), utf16("1+*")].concat();
    let i = import(Format::Mpp, &container("   114", &and_setting(&plan(), 0x0240_1390, &odd))).unwrap();
    assert_eq!(i.report.lines.iter().find(|l| l.feature == "Formulas").unwrap().place, "Number1");
    for key in [0x0240_138B, 0x0240_1390, 0x0240_138C] {
        for size in [0, 3, 8, 30, 99] {
            import(Format::Mpp, &container("   114", &and_setting(&plan(), key, &vec![0xFF; size]))).unwrap();
        }
    }
}

/// The work left on an assignment: `(start, work done by its end)` in minutes, and the end.
fn work_left(rows: &[(u32, f64)], end: u32) -> Vec<u8> {
    let mut b = vec![0u8; 0x28];
    put(&mut b, 0, &(rows.len() as u16).to_le_bytes());
    put(&mut b, 0x18, &(end * 80).to_le_bytes());
    for (at, done) in rows {
        b.extend((at * 80).to_le_bytes());
        b.extend((done * 1000.0).to_le_bytes());
        b.extend([0; 16]);
    }
    b.extend((end * 80).to_le_bytes());
    b
}

#[test]
fn a_stop_in_the_work_is_a_split_and_a_note_comes_in() {
    let read = |blob: Vec<u8>| {
        let s = and_values(&plan(), "TBkndAssn", &[(1, 0x0F40_0031, blob), (1, 0x0F40_0047, b"{\\rtf1\\ansi Bring boots\0".to_vec())]);
        import(Format::Mpp, &container("   114", &s)).unwrap().project
    };
    // Pour: 480 minutes at half time; it stops after 120 for a day.
    let p = read(work_left(&[(0, 60.0), (120, 60.0), (600, 240.0)], 960));
    assert_eq!(p.tasks[1].splits, [model::Split::new(120, 480)]);
    assert_eq!((p.tasks[1].duration, p.assignments[0].notes.as_str()), (480, "Bring boots"));
    // Without a stop; a stop that doesn't leave the task's duration; one before any work.
    for (rows, end) in [(vec![(0, 60.0), (120, 240.0)], 480), (vec![(0, 60.0), (120, 60.0), (600, 240.0)], 900), (vec![(0, 0.0), (480, 240.0)], 960)]
    {
        assert!(read(work_left(&rows, end)).tasks[1].splits.is_empty(), "{rows:?}");
    }
    assert!(read(vec![0xFF; 50]).tasks[1].splits.is_empty());
    // The note goes out again.
    let e = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap();
    assert_eq!(import(Format::Mpp, &e.bytes).unwrap().project.assignments[0].notes, "Bring boots");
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
    for name in ["garden-studio.xml", "patio-costs.xml", "parity/village-hall-kitchen.xml", "parity/garden-drainage.xml"] {
        let p = import(Format::Mspdi, &std::fs::read(dir.join(name)).unwrap()).unwrap().project;
        assert_eq!(losses(&p), Vec::<String>::new(), "{name}");
    }
    let empty = model::Project { tasks: vec![], assignments: vec![], ..import(Format::Mpp, &container("   114", &plan())).unwrap().project };
    assert_eq!(losses(&empty), Vec::<String>::new());
}

/// What someone typed and ProjectCraft doesn't hold is said, as it is from Microsoft Project XML.
#[test]
fn settings_not_held_are_reported() {
    let mut s = plan();
    let i = s.iter().position(|(n, _)| n == "Props").unwrap();
    s[i].1.extend([u32s(&[2, 0x0240_0019, 0]), vec![0, 0]].concat());
    let n = u32::from_le_bytes(s[i].1[12..16].try_into().unwrap());
    put(&mut s[i].1, 12, &(n + 1).to_le_bytes());
    let said: Vec<String> = import(Format::Mpp, &container("   114", &s)).unwrap().report.lines.into_iter().map(|l| l.feature).collect();
    assert!(["Options for entering progress"].iter().all(|f| said.iter().any(|s| s == f)), "{said:?}");
}

#[test]
fn a_plan_s_and_a_task_s_details_survive_an_mpp() {
    let mut p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    p.properties =
        model::Properties {
            subject: "Sheds".into(), author: "Zoë".into(), manager: "Ann".into(), company: "Acme".into(), category: "Garden".into()
        };
    p.currency.position = model::SymbolPosition::AfterWithSpace;
    (p.options.standard_rate, p.options.overtime_rate, p.options.fixed_cost_accrual) = (1250, 1875, model::AccrueAt::End);
    p.options.status_moves = model::StatusMoves { completed_back: true, remaining_back: true, remaining_forward: true, completed_forward: true };
    p.options.whole_in_progress = true;
    p.options.actual_costs = model::ActualCosts { by_hand: true, spread_cost: true, spread_percent: true };
    p.tasks[0].details.no_level_split = true;
    let d = &mut p.tasks[0].details;
    (d.contact, d.hide_bar, d.fixed_cost_accrual) = ("Cy".into(), true, model::AccrueAt::End);
    assert_eq!(losses(&p), Vec::<String>::new());
    let back = import(Format::Mpp, &export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap().bytes).unwrap().project;
    assert_eq!((&back.properties, &back.tasks[0].details), (&p.properties, &p.tasks[0].details));
    assert_eq!((&back.currency, back.options), (&p.currency, p.options));
    // One that can't be leveled is a person still: it once came in as a material.
    p.resources[0].details.no_leveling = true;
    assert_eq!(losses(&p), Vec::<String>::new());
    let back = import(Format::Mpp, &export(Format::Mpp, &p, None).unwrap().bytes).unwrap().project;
    assert_eq!((back.resources[0].details.no_leveling, back.resources[0].kind), (true, model::ResourceType::Work));
    p.resources[0].details.no_leveling = false;
    let before = p.resources.len();
    for (name, kind, amount) in [
        ("Travel budget", model::ResourceType::Cost, "500"),
        ("Labour budget", model::ResourceType::Work, "100h"),
        ("Gravel budget", model::ResourceType::Material, "12.5"),
    ] {
        let id = p.add_resource(Some(name), kind, None).unwrap();
        p.set_resource(id, &[model::ResourceField::Budget(true), model::ResourceField::BudgetAmount(amount.into())]).unwrap();
    }
    assert_eq!(losses(&p), Vec::<String>::new());
    let back = import(Format::Mpp, &export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap().bytes).unwrap().project;
    let held = |p: &model::Project| p.resources[before..].iter().map(|r| (r.details.budget, r.details.budget_amount)).collect::<Vec<_>>();
    assert!(held(&p).iter().all(|b| b.0 && b.1 > 0));
    assert_eq!(held(&back), held(&p));
    p.resources.truncate(before);
    let a = &mut p.assignments[0];
    a.hyperlink.address = "https://example.org".into();
    assert_eq!(losses(&p), Vec::<String>::new());
}

#[test]
fn options_and_earned_value_settings_survive_an_mpp() {
    let mut p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let o = &mut p.options;
    (o.estimated, o.multiple_critical, o.soft_constraints, o.autolink, o.new_on_today) = (true, true, true, true, true);
    (o.critical_slack, o.periods.fiscal_month, o.earned_baseline, o.earned_physical) = (480, 4, 3, true);
    p.tasks[0].details.earned_by = model::EarnedBy { physical: true, percent: 40 };
    assert_eq!(losses(&p), Vec::<String>::new());
    let e = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap();
    let back = import(Format::Mpp, &e.bytes).unwrap().project;
    assert_eq!(back.options, p.options);
    assert_eq!(back.tasks.iter().map(|t| t.details.earned_by).collect::<Vec<_>>(), p.tasks.iter().map(|t| t.details.earned_by).collect::<Vec<_>>());
}

/// Every custom field of a task and a resource.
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
        p.set_resource_field(ann, f, Some(v)).unwrap();
    }
    let text1 = CustomField::from_name("Text1").unwrap();
    p.set_field_name(FieldTable::Task, text1, "Site").unwrap();
    p.set_field_name(FieldTable::Resource, text1, "Team").unwrap();
    let back = import(Format::Mpp, &export(Format::Mpp, &p, None).unwrap().bytes).unwrap().project;
    assert_eq!(back.tasks[0].details.custom, p.tasks[0].details.custom);
    assert_eq!(back.resources.last().unwrap().details.custom, p.resources.last().unwrap().details.custom);
    assert_eq!((&back.task_fields, &back.resource_fields), (&p.task_fields, &p.resource_fields));
    // A 2007 file says some may be there, unread.
    let says = |bytes: &[u8], what: &str| import(Format::Mpp, bytes).unwrap().report.lines.iter().any(|l| l.feature == what);
    assert!(says(&container("   112", &plan()), "Flag fields") && !says(&container("   114", &plan()), "Flag fields"));
    p.set_rollup(CustomField::from_name("Number1").unwrap(), Some(model::Rollup::Sum)).unwrap();
    assert!(!losses(&p).iter().any(|l| l.contains("Roll-ups")));
}

/// Outline codes of tasks and resources, with their lists: the first and the last of each, a name,
/// descriptions, separators, and a list no one uses.
#[test]
fn outline_codes_survive_an_mpp() {
    use model::{CustomField, FieldTable, FieldValue as V, Lookup, LookupValue, MaskLevel};
    let mut p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let ann = p.add_resource(Some("Zoe"), model::ResourceType::Work, None).unwrap();
    let ids: Vec<_> = p.tasks.iter().map(|t| t.id).collect();
    let code = |n: u8| CustomField::from_name(&format!("Outline Code{n}")).unwrap();
    let v = |level, text: &str, description: &str| LookupValue { value: V::Text(text.into()), description: description.into(), level };
    let dash = MaskLevel { separator: "-".into(), ..Default::default() };
    let values = vec![v(1, "EMEA", "Europe & more"), v(2, "UK", ""), v(3, "Hull £", "The yard"), v(2, "DE", ""), v(1, "APAC", "")];
    p.set_lookup(FieldTable::Task, code(1), Lookup { values, mask: vec![dash, MaskLevel::default(), MaskLevel::default()], ..Default::default() })
        .unwrap();
    p.set_lookup(FieldTable::Task, code(3), Lookup { values: vec![v(1, "Unused", "")], ..Default::default() }).unwrap();
    p.set_field_name(FieldTable::Task, code(1), "Region").unwrap();
    p.set_task_field(ids[0], code(1), Some(V::Text("EMEA-UK.Hull £".into()))).unwrap();
    p.set_task_field(ids[1], code(1), Some(V::Text("APAC".into()))).unwrap();
    p.set_task_field(ids[1], code(10), Some(V::Text("A.B.C".into()))).unwrap();
    p.set_resource_field(ann, code(1), Some(V::Text("Trades.Electrician".into()))).unwrap();
    p.set_resource_field(ann, code(10), Some(V::Text("Z".into()))).unwrap();
    assert!(!losses(&p).iter().any(|l| l.contains("utline") || l.contains("ookup")), "{:?}", losses(&p));
    let back = import(Format::Mpp, &export(Format::Mpp, &p, None).unwrap().bytes).unwrap();
    assert!(!back.report.lines.iter().any(|l| l.feature.contains("ookup")), "{:?}", back.report.lines);
    let back = back.project;
    assert_eq!((&back.task_fields, &back.resource_fields), (&p.task_fields, &p.resource_fields));
    assert_eq!(back.tasks.iter().map(|t| &t.details.custom).collect::<Vec<_>>(), p.tasks.iter().map(|t| &t.details.custom).collect::<Vec<_>>());
    assert_eq!(back.resources.last().unwrap().details.custom, p.resources.last().unwrap().details.custom);
    // A value goes as one picked in Project does, its number first (7); one kept only by its GUID (4)
    // reads the same. Project left the column empty when the last bytes were missing.
    let mut cf = cfb::CompoundFile::open(Cursor::new(export(Format::Mpp, &p, None).unwrap().bytes)).unwrap();
    let mut values = Vec::new();
    std::io::Read::read_to_end(&mut cf.open_stream("/   114/TBkndTask/Var2Data").unwrap(), &mut values).unwrap();
    let picked: Vec<usize> = (4..values.len()).filter(|&i| values[i - 4..].starts_with(&[26, 0, 0, 0, 1, 7])).collect();
    assert!(!picked.is_empty());
    for at in picked {
        assert_ne!(values[at + 2..at + 6], [0; 4]);
        values[at + 1] = 4;
        values[at + 2..at + 6].fill(0xFF);
    }
    cf.create_stream("/   114/TBkndTask/Var2Data").unwrap().write_all(&values).unwrap();
    let by_guid = import(Format::Mpp, &cf.into_inner().into_inner()).unwrap().project;
    assert_eq!((&by_guid.tasks, &by_guid.task_fields), (&back.tasks, &back.task_fields));
    // Its rules go too; what the file can't hold is said.
    let mut strict = p.clone();
    strict.task_fields.get_mut(&code(1)).unwrap().lookup.only_listed = true;
    assert_eq!(losses(&strict), losses(&p));
    let kept = import(Format::Mpp, &export(Format::Mpp, &strict, None).unwrap().bytes).unwrap().project;
    assert_eq!(kept.task_fields, strict.task_fields);
    p.task_fields.get_mut(&code(1)).unwrap().lookup.mask[0].separator = "--".into();
    assert!(losses(&p).contains(&"Dropped Outline codes".to_owned()));
    let cost = LookupValue { value: V::Cost(1_250), ..v(1, "", "") };
    p.set_lookup(FieldTable::Task, CustomField::from_name("Cost5").unwrap(), Lookup { values: vec![cost], ..Default::default() }).unwrap();
    assert_eq!(losses(&p).iter().filter(|l| l.contains("Lookup tables")).count(), 0);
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

/// Each index item says what its record is, an empty one a table starts with or a row, and how many
/// values of varying length the row has: Project goes by it, and shows nameless rows without it.
#[test]
fn the_index_says_what_each_row_holds() {
    let xml = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/garden-studio.xml");
    let p = import(Format::Mspdi, &std::fs::read(xml).unwrap()).unwrap().project;
    let bytes = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap().bytes;
    let mut cf = cfb::CompoundFile::open(Cursor::new(bytes)).unwrap();
    let mut read = |table: &str, part: &str| {
        let mut b = Vec::new();
        std::io::Read::read_to_end(
            &mut cf.open_stream(if table.is_empty() { "/   114/Props".to_string() } else { format!("/   114/TBknd{table}/{part}") }).unwrap(),
            &mut b,
        )
        .unwrap();
        b
    };
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let (settings, mut lists, mut at) = (read("", "Props"), std::collections::HashMap::new(), 16);
    while at < settings.len() {
        let len = word(&settings, at) as usize;
        lists.insert(word(&settings, at + 4), settings[at + 12..][..len].to_vec());
        at += 12 + len.next_multiple_of(2);
    }
    for (table, empty, uid_at, list) in [("Task", 3, 4, 0x14), ("Rsc", 3, 0, 0x15), ("Assn", 0, 0, 0x17), ("Cal", 4, 8, 0x16)] {
        let (meta, data, var) = (read(table, "FixedMeta"), read(table, "FixedData"), read(table, "VarMeta"));
        let count = word(&meta, 8) as usize;
        let size = (meta.len() - 16) / count;
        let owners: Vec<u32> = var[24..].chunks(12).map(|i| word(i, 0)).collect();
        // Project works an item's size out from the number of fields the file lists, and reads its
        // bits by them: with any other size, all but a few rows were blank.
        let half = lists[&(0x0300_0000 | list)].len() / 28;
        let fields: Vec<&[u8]> = lists[&(0x0002_0000 | list)].chunks(28).collect();
        assert_eq!(size, 8 + half / 8 + 1, "{table}");
        assert_eq!((read(table, "Fixed2Meta").len() - 16) / count, 8 + (fields.len() - half) / 8 + 1, "{table}");
        let listed: Vec<u32> = fields.iter().map(|f| word(f, 12)).collect();
        assert!(var[24..].chunks(12).all(|i| listed.contains(&word(i, 8))), "{table}: every value's field is listed");
        let has = |uid: u32, field: u32| var[24..].chunks(12).any(|i| (word(i, 0), word(i, 8)) == (uid, field));
        let mut counted = 0;
        for i in 0..count {
            let item = &meta[16 + i * size..][..size];
            let state = word(item, 0);
            if i < empty {
                assert_eq!(state, 4, "{table} {i}");
                assert_eq!(item[8..].iter().map(|b| b.count_ones()).sum::<u32>(), 1, "{table} {i}: only that it is empty");
                continue;
            }
            let uid = word(&data, word(item, 4) as usize + uid_at);
            assert_eq!((state & 0xFFFF, (state >> 16) as usize), (0, owners.iter().filter(|u| **u == uid).count()), "{table} {uid}");
            counted += (state >> 16) as usize;
            for (n, f) in fields.iter().take(half).enumerate() {
                let on = item[8 + n / 8] >> (n % 8) & 1 == 1;
                match word(f, 8) {
                    0x0A => assert!(on, "{table} {uid}: a field of the record"),
                    0 | 4 | 6 => assert_eq!(on, has(uid, word(f, 12)), "{table} {uid}: field {:x}", word(f, 12)),
                    _ => {}
                }
            }
        }
        assert_eq!(counted, owners.len(), "{table}: every value is some row's");
    }
}

/// Every assignment says how its work goes, an even one too, and where it stops and resumes; a task
/// nobody works on has one of nobody's, as long as it is. Microsoft Project showed no work on any
/// day, and a delivery of ten days as a milestone, without them.
#[test]
fn every_assignment_says_when_its_work_is() {
    let xml = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/garden-studio.xml");
    let p = import(Format::Mspdi, &std::fs::read(xml).unwrap()).unwrap().project;
    let bytes = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap().bytes;
    let mut cf = cfb::CompoundFile::open(Cursor::new(bytes)).unwrap();
    let mut read = |name: &str| {
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut cf.open_stream(format!("/   114/{name}")).unwrap(), &mut b).unwrap();
        b
    };
    let (tasks, rows) = (read("TBkndTask/FixedData"), read("TBkndAssn/FixedData"));
    let (index, values) = (read("TBkndAssn/VarMeta"), read("TBkndAssn/Var2Data"));
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let float = |b: &[u8], at: usize| f64::from_le_bytes(b[at..at + 8].try_into().unwrap());
    let durations: std::collections::HashMap<u32, (u32, u32)> =
        tasks[48..].chunks(202).map(|t| (word(t, 4), (word(t, 0x54), word(t, 0x58)))).collect();
    let mut nobody = 0;
    for a in rows.chunks(110) {
        let (uid, task, resource) = (word(a, 0), word(a, 4), word(a, 8) as i32);
        let at = index[24..].chunks(12).find(|i| (word(i, 0), word(i, 8)) == (uid, 0x0F40_0031)).unwrap_or_else(|| panic!("{uid} has no work"));
        let blob = &values[word(at, 4) as usize + 4..];
        assert!([0x3C, 0x68].iter().all(|at| word(a, *at) != u32::MAX), "{uid} stops and resumes");
        assert_eq!(float(blob, 0x10), float(a, 0x2C), "{uid}: what is left");
        if resource < 0 {
            nobody += 1;
            let (whole, left) = durations[&task];
            assert_eq!(float(a, 0x14), f64::from(whole) * 100.0, "task {task}");
            assert_eq!(word(blob, 0x18), left * 8, "task {task}");
        }
    }
    assert!(nobody > 0);
}

/// An even stretch with a break is flagged as split, and a cost resource's cost as typed: without
/// them Microsoft Project drew no gap and took the cost for nothing.
#[test]
fn a_split_and_a_typed_cost_are_marked() {
    let mut p = model::Project::new("Fit-out", "2026-01-05".parse().unwrap());
    let ann = p.add_resource(Some("Zoe"), model::ResourceType::Work, None).unwrap();
    let taxi = p.add_resource(Some("Taxi"), model::ResourceType::Cost, None).unwrap();
    let t = p.add_task("Wire", 4 * 480).unwrap();
    p.assign(t, ann, None).unwrap();
    p.assign(t, taxi, Some(model::Units::Cost(15_000))).unwrap();
    let assignments = |p: &model::Project| {
        let mut cf = cfb::CompoundFile::open(Cursor::new(export(Format::Mpp, p, model::schedule(p).ok().as_ref()).unwrap().bytes)).unwrap();
        ["FixedMeta", "FixedData", "Var2Data"].map(|name| {
            let mut b = Vec::new();
            std::io::Read::read_to_end(&mut cf.open_stream(format!("/   114/TBkndAssn/{name}")).unwrap(), &mut b).unwrap();
            b
        })
    };
    let whole = assignments(&p);
    let at = |day: &str| model::Moment { date: day.parse().unwrap(), minute: 480 };
    p.split_task(t, at("2026-01-06"), at("2026-01-09")).unwrap();
    let split = assignments(&p);
    // One bit of one row's index item: that it is split.
    assert_eq!(whole[0].len(), split[0].len());
    assert_eq!(whole[0].iter().zip(&split[0]).map(|(a, b)| (a ^ b).count_ones()).sum::<u32>(), 1);
    let typed: Vec<u8> = [0x0004_0001u32, 0x10, 0, 0, 0, 0, 2].iter().flat_map(|w| w.to_le_bytes()).collect();
    assert!(whole[2].windows(typed.len()).any(|w| w == typed));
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

/// A task with no resource and no fixed cost keeps what it cost by day in a `.mpp`, done or, where
/// costs are always typed, under way.
#[test]
fn a_task_without_resources_keeps_its_costs_by_day() {
    let start: model::Date = "2026-01-05".parse().unwrap();
    for (percent, by_hand) in [(100, false), (100, true), (50, true)] {
        let mut p = model::Project::new("t", start);
        p.options.actual_costs.by_hand = by_hand;
        let id = p.add_task("Hire", 960).unwrap();
        p.add_task("Plain", 960).unwrap();
        p.set_progress(id, &model::Progress { percent: Some(percent), ..Default::default() }).unwrap();
        for (day, cost) in [(0, 10_000), (1, 5_050)] {
            p.set_task_day_actual_cost(&model::schedule(&p).unwrap(), id, start.add_days(day).unwrap(), cost).unwrap();
        }
        let out = export(Format::Mpp, &p, model::schedule(&p).ok().as_ref()).unwrap();
        assert!(out.report.lines.iter().all(|l| l.feature != "Task costs by day" && l.outcome != Outcome::ChangedOnExport), "{}", out.report.text());
        let back = import(Format::Mpp, &out.bytes).unwrap().project;
        let own = |p: &model::Project| (p.tasks[0].details.actual_fixed_cost, p.tasks[0].details.actual_fixed_days.clone());
        assert_eq!(own(&p).0, Some(15_050));
        assert_eq!(own(&back), own(&p), "{percent} {by_hand}");
        assert!(back.tasks[1].details.actual_fixed_days.is_empty());
        let cost = |p: &model::Project| model::schedule(p).unwrap().project.unwrap().amounts;
        assert_eq!(cost(&back), cost(&p));
    }
}

/// What a task cost by day apart from its resources has no place in Microsoft Project XML, nor in a
/// `.mpp` beside a fixed cost: the total goes, and the report says so.
#[test]
fn a_task_s_own_costs_by_day_go_as_a_total() {
    let start: model::Date = "2026-01-05".parse().unwrap();
    let mut p = model::Project::new("t", start);
    let id = p.add_task("Dig", 960).unwrap();
    p.set_fixed_cost(id, 4_000).unwrap();
    p.set_progress(id, &model::Progress { percent: Some(100), ..Default::default() }).unwrap();
    let whole = p.clone();
    // The same 40.00, all on the first day; then 10.00 more.
    p.set_task_day_actual_cost(&model::schedule(&p).unwrap(), id, start, 4_000).unwrap();
    p.set_task_day_actual_cost(&model::schedule(&p).unwrap(), id, start.add_days(1).unwrap(), 0).unwrap();
    let mut more = p.clone();
    more.set_task_day_actual_cost(&model::schedule(&p).unwrap(), id, start, 5_000).unwrap();
    assert_eq!(p.tasks[0].details.actual_fixed_days.len(), 1);
    for format in [Format::Mpp, Format::Mspdi] {
        for (p, own) in [(&p, None), (&more, Some(5_000))] {
            let out = export(format, p, model::schedule(p).ok().as_ref()).unwrap();
            assert!(out.report.lines.iter().any(|l| l.feature == "Task costs by day"), "{}", out.report.text());
            assert!(out.report.lines.iter().all(|l| l.outcome != Outcome::ChangedOnExport), "{}", out.report.text());
            let back = import(format, &out.bytes).unwrap().project;
            assert_eq!((back.tasks[0].details.actual_fixed_cost, back.tasks[0].details.actual_fixed_days.len()), (own, 0), "{format:?}");
        }
        let out = export(format, &whole, model::schedule(&whole).ok().as_ref()).unwrap();
        assert!(out.report.lines.iter().all(|l| l.feature != "Task costs by day"));
    }
}

/// Pour: 480 minutes at half time, an hour of its work in overtime. Its mark as another plan's task
/// makes it that plan's, whose file isn't told here.
#[test]
fn overtime_and_a_task_of_another_plan_come_in() {
    let overtime = and_values(&plan(), "TBkndAssn", &[(1, 0x0F40_0009, 60_000f64.to_le_bytes().to_vec())]);
    let a = import(Format::Mpp, &container("   114", &overtime)).unwrap().project.assignments.remove(0);
    assert_eq!((a.work, a.overtime, a.duration), (240, 60, 360));
    // A row with no resource on it, which another plan's can't have, and nothing under it.
    let p = import(Format::Mpp, &container("   114", &plan())).unwrap().project;
    let outline = model::Outline::of(&p);
    let free = |i: &usize| !outline.is_summary(*i) && p.assignments.iter().all(|a| a.task != p.tasks[*i].id);
    let row = (0..p.tasks.len()).find(free).unwrap();
    let id = p.tasks[row].id.0;
    for (mark, theirs) in [(0x80_0007u32, Some(7)), (0, None)] {
        let linked = and_values(&plan(), "TBkndTask", &[(id, 0x0B40_00F2, mark.to_le_bytes().to_vec())]);
        let p = import(Format::Mpp, &container("   114", &linked)).unwrap().project;
        let from = p.tasks[row].details.external.clone();
        assert_eq!(from.and_then(|x| x.task).map(|t| t.0), theirs);
    }
}
