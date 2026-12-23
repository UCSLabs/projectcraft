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
fn an_empty_plan_is_a_workbook_and_a_workbook_isn_t_a_plan() {
    let p = model::Project::new("Empty", "2026-01-05".parse().unwrap());
    let e = export(Format::Xlsx, &p, None).unwrap();
    assert_eq!(parts(&e.bytes).len(), 8);
    assert!(e.report.has_loss());
    assert_eq!(e.bytes, export(Format::Xlsx, &p, None).unwrap().bytes, "the same plan, the same bytes");
    assert_eq!(import(Format::Xlsx, &e.bytes).unwrap_err(), ImportError::Workbook);
}
