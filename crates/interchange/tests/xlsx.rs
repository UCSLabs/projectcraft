//! Excel workbooks: whole zip files of well-formed parts, whatever a plan's text is.

use projectcraft_interchange::{Format, ImportError, Table, export, export_xlsx, import, model};

/// The parts of a stored zip, read by its directory as a spreadsheet does.
fn parts(zip: &[u8]) -> Vec<(String, String)> {
    let n = |at: usize, len: usize| zip[at..at + len].iter().rev().fold(0usize, |n, b| n << 8 | usize::from(*b));
    let end = zip.len() - 22;
    assert_eq!(&zip[end..end + 4], b"PK\x05\x06");
    let (mut at, mut out) = (n(end + 16, 4), Vec::new());
    for _ in 0..n(end + 10, 2) {
        assert_eq!(&zip[at..at + 4], b"PK\x01\x02");
        let (size, name_len, local) = (n(at + 24, 4), n(at + 28, 2), n(at + 42, 4));
        let name = String::from_utf8(zip[at + 46..at + 46 + name_len].to_vec()).unwrap();
        assert_eq!(&zip[local..local + 4], b"PK\x03\x04");
        assert_eq!(zip[local + 14..local + 26], zip[at + 16..at + 28], "the two headers agree");
        let start = local + 30 + n(local + 26, 2);
        out.push((name, String::from_utf8(zip[start..start + size].to_vec()).unwrap()));
        at += 46 + name_len;
    }
    assert_eq!(at, end);
    out
}

/// The text of every cell of a sheet, in order.
fn strings(xml: &str) -> Vec<String> {
    let texts = xml.split("<t xml:space=\"preserve\">").skip(1).map(|t| t.split("</t>").next().unwrap());
    texts.map(|t| t.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")).collect()
}

#[test]
fn hostile_text_stays_text_and_a_formula_never_runs() {
    let mut p = model::Project::new("t", "2026-01-05".parse().unwrap());
    let names = ["=HYPERLINK(\"http://x\")", "</t></is></c><c><f>1</f>", "a\u{1}b\u{FFFE}", "_x0041_", "+1", "  spaced  ", "naïve 任务 🏗"];
    for n in names {
        p.add_task(n, 480).unwrap();
    }
    p.add_resource(Some("=1+1"), model::ResourceType::Work, None).unwrap();
    p.set_currency(model::Currency::new("XXX", Some("\"<&"), Some(2)).unwrap()).unwrap();
    let s = model::schedule(&p).unwrap();
    for table in Table::ALL {
        let bytes = export_xlsx(&p, Some(&s), &table.columns(&p)).unwrap().bytes;
        let parts = parts(&bytes);
        assert_eq!(parts.len(), 8);
        for (name, xml) in &parts {
            assert!(!xml.contains("<f>"), "{name} holds a formula");
        }
        let got = strings(&parts[5].1);
        for (name, shown) in
            names.iter().zip(["=HYPERLINK(\"http://x\")", "</t></is></c><c><f>1</f>", "ab", "_x005F_x0041_", "+1", "  spaced  ", "naïve 任务 🏗"])
        {
            assert!(got.iter().any(|t| t == shown || t == name), "{name:?} in {got:?}");
        }
    }
}

#[test]
fn an_empty_plan_is_a_workbook() {
    let p = model::Project::new("Empty", "2026-01-05".parse().unwrap());
    let e = export(Format::Xlsx, &p, None).unwrap();
    assert_eq!(parts(&e.bytes).len(), 8);
    assert!(e.report.has_loss());
    assert_eq!(e.bytes, export(Format::Xlsx, &p, None).unwrap().bytes, "the same plan, the same bytes");
}

/// The plan's own workbook read back (a name is one line): the tasks, their outline, links, people, dates and money.
#[test]
fn an_exported_workbook_is_read_back() {
    let mut p = model::Project::new("Shed", "2026-11-02".parse().unwrap());
    let ids = [("Base", 480), ("Dig, \"deep\"", 960), ("Pour\nslowly", 240), ("'=1+1", 480)].map(|(n, d)| p.add_task(n, d).unwrap());
    p.indent(&ids[1..3]).unwrap();
    let after = |pred| vec![model::Link { pred, kind: model::LinkKind::FS, lag: 0, lag_unit: model::DurationUnit::Days }];
    p.set_preds(ids[2], after(ids[1])).unwrap();
    p.set_preds(ids[3], after(ids[0])).unwrap();
    p.set_fixed_cost(ids[1], 123_450).unwrap();
    let ann = p.add_resource(Some("Ann"), model::ResourceType::Work, None).unwrap();
    p.assign(ids[1], ann, Some(model::Units::Work(5_000))).unwrap();
    let s = model::schedule(&p).unwrap();
    let bytes = export(Format::Xlsx, &p, Some(&s)).unwrap().bytes;
    let i = import(Format::Xlsx, &bytes).unwrap();
    assert_eq!((i.report.format, i.report.tasks), (Format::Xlsx, 4));
    let q = i.project;
    let of =
        |p: &model::Project| p.tasks.iter().map(|t| (t.name.replace('\n', " "), t.outline_level, t.fixed_cost, t.preds.clone())).collect::<Vec<_>>();
    assert_eq!(of(&q), of(&p));
    assert_eq!((q.start, q.assignments.len(), q.assignments[0].units), (p.start, 1, model::Units::Work(5_000)));
    assert_eq!(model::schedule(&q).unwrap().finish, s.finish);
}

const NS: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";

/// A workbook of these parts, deflated as spreadsheets write them.
fn deflated(parts: &[(&str, &str)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, text) in parts {
        let packed = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
        let crc = !text.bytes().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(b), |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }));
        let mut common: Vec<u8> = [20u16, 0, 8, 0, 0x21].iter().flat_map(|n| n.to_le_bytes()).collect();
        common.extend([crc, packed.len() as u32, text.len() as u32].iter().flat_map(|n| n.to_le_bytes()));
        common.extend([name.len() as u16, 0].iter().flat_map(|n| n.to_le_bytes()));
        directory.extend([&b"PK\x01\x02\x14\0"[..], &common, &[0; 10], &(out.len() as u32).to_le_bytes(), name.as_bytes()].concat());
        out.extend([&b"PK\x03\x04"[..], &common, name.as_bytes(), &packed].concat());
    }
    let (at, count) = (out.len() as u32, parts.len() as u16);
    out.extend(&directory);
    out.extend(
        [&b"PK\x05\x06\0\0\0\0"[..], &count.to_le_bytes(), &count.to_le_bytes(), &(directory.len() as u32).to_le_bytes(), &at.to_le_bytes(), &[0, 0]]
            .concat(),
    );
    out
}

/// As a spreadsheet keeps it: words in a shared list, parts named by relationships, a first sheet
/// that isn't the plan, a title over the headings, a blank row, dates and percentages by format.
fn typed_by_hand() -> Vec<u8> {
    let types = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rels = |list: &[(&str, &str, &str)]| {
        let all: String = list.iter().map(|(id, kind, to)| format!("<Relationship Id=\"{id}\" Type=\"{types}/{kind}\" Target=\"{to}\"/>")).collect();
        format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{all}</Relationships>")
    };
    let words = ["Shed plan", "Task Name", "Duration", "Start", "% Complete", "Dig", "Pour", "Predecessors", "Weather"];
    let shared: String = words.iter().map(|w| format!("<si><t>{w}</t></si>")).collect();
    let sheet = "<sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c></row>\
        <row r=\"3\"><c r=\"B3\" t=\"s\"><v>1</v></c><c r=\"C3\" t=\"s\"><v>2</v></c><c r=\"D3\" t=\"s\"><v>3</v></c><c r=\"E3\" t=\"s\"><v>4</v></c><c r=\"F3\" t=\"s\"><v>7</v></c><c r=\"G3\" t=\"s\"><v>8</v></c></row>\
        <row r=\"4\"><c r=\"B4\" t=\"s\"><v>5</v></c><c r=\"C4\" t=\"str\"><f>D9&amp;\"d\"</f><v>2d</v></c><c r=\"D4\" s=\"1\"><v>46328</v></c><c r=\"E4\" s=\"2\"><v>0.5</v></c><c r=\"G4\" t=\"e\"><v>#REF!</v></c></row>\
        <row r=\"6\"><c r=\"B6\" t=\"s\"><v>6</v></c><c r=\"C6\"><v>3</v></c><c r=\"F6\"><v>1</v></c></row></sheetData>";
    deflated(&[
        ("[Content_Types].xml", "<Types/>"),
        ("_rels/.rels", &rels(&[("rId1", "officeDocument", "/xl/book.xml")])),
        (
            "xl/book.xml",
            &format!(
                "<workbook {NS}><sheets><sheet name=\"Cover\" sheetId=\"1\" r:id=\"rId7\"/><sheet name=\"Plan\" sheetId=\"2\" r:id=\"rId8\"/></sheets></workbook>"
            ),
        ),
        (
            "xl/_rels/book.xml.rels",
            &rels(&[
                ("rId7", "worksheet", "worksheets/a.xml"),
                ("rId8", "worksheet", "/xl/worksheets/b.xml"),
                ("rId9", "sharedStrings", "shared.xml"),
                ("rId10", "styles", "styles.xml"),
            ]),
        ),
        ("xl/worksheets/a.xml", &format!("<worksheet {NS}><sheetData/></worksheet>")),
        ("xl/worksheets/b.xml", &format!("<worksheet {NS}>{sheet}</worksheet>")),
        ("xl/shared.xml", &format!("<sst {NS}>{shared}</sst>")),
        ("xl/styles.xml", &format!("<styleSheet {NS}><cellXfs><xf numFmtId=\"0\"/><xf numFmtId=\"14\"/><xf numFmtId=\"9\"/></cellXfs></styleSheet>")),
    ])
}

#[test]
fn a_sheet_typed_in_a_spreadsheet_is_read() {
    let p = import(Format::Xlsx, &typed_by_hand()).unwrap().project;
    let tasks: Vec<_> = p.tasks.iter().map(|t| (t.name.as_str(), t.duration, t.actual_duration, t.preds.len())).collect();
    // Pour is on the third row under the headings, and follows the first.
    assert_eq!(tasks, [("Dig", 960, 480, 0), ("Pour", 1440, 0, 1)]);
    assert_eq!(p.start.to_string(), "2026-11-02");
    assert_eq!(projectcraft_interchange::detect(&typed_by_hand()), Some(Format::Xlsx));
}

#[test]
fn what_isn_t_a_plan_s_workbook_is_refused() {
    let one = |sheet: &str| {
        let rels = "<Relationships><Relationship Id=\"r\" Type=\"x/worksheet\" Target=\"s.xml\"/></Relationships>";
        let book = format!("<workbook {NS}><sheets><sheet name=\"S\" r:id=\"r\"/></sheets></workbook>");
        import(Format::Xlsx, &deflated(&[("xl/workbook.xml", &book), ("xl/_rels/workbook.xml.rels", rels), ("xl/s.xml", sheet)])).unwrap_err()
    };
    assert_eq!(one("<worksheet><sheetData><row><c><v>1</v></c></row></sheetData></worksheet>"), ImportError::NoTaskName);
    assert_eq!(one("<!DOCTYPE x [<!ENTITY a \"b\">]><worksheet/>"), ImportError::Dtd);
    assert_eq!(one(""), ImportError::Workbook);
    assert_eq!(import(Format::Xlsx, &deflated(&[("word/document.xml", "<x/>")])).unwrap_err(), ImportError::Workbook);
    assert_eq!(import(Format::Xlsx, b"PK\x03\x04").unwrap_err(), ImportError::Workbook);
}

proptest::proptest! {
    /// Any bytes, and a real workbook with some changed or cut off, are read or refused.
    #[test]
    fn damaged_workbooks_never_panic(junk: Vec<u8>, at: Vec<(proptest::sample::Index, u8)>, cut: proptest::sample::Index, text in "[a-z<>/=\"&;0-9 ]{0,200}") {
        let _ = import(Format::Xlsx, &junk);
        let mut bytes = typed_by_hand();
        for (i, b) in at {
            let i = i.index(bytes.len());
            bytes[i] = b;
        }
        let _ = import(Format::Xlsx, &bytes);
        let _ = import(Format::Xlsx, bytes.get(..cut.index(bytes.len())).unwrap());
        // Past the checksums: a sheet of nonsense.
        let rels = "<Relationships><Relationship Id=\"r\" Type=\"x/worksheet\" Target=\"s.xml\"/></Relationships>";
        let book = format!("<workbook {NS}><sheets><sheet name=\"S\" r:id=\"r\"/></sheets></workbook>");
        let sheet = format!("<worksheet><sheetData><row><c t=\"str\"><v>Name</v></c></row><row r=\"9\" outlineLevel=\"9\"><c r=\"ZZZZ{text}</sheetData></worksheet>");
        let _ = import(Format::Xlsx, &deflated(&[("xl/workbook.xml", &book), ("xl/_rels/workbook.xml.rels", rels), ("xl/s.xml", &sheet)]));
    }
}
