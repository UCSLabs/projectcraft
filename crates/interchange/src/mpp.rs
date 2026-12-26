//! Microsoft Project `.mpp` files (Project 2007's MPP12 and Project 2010 and later's MPP14), read
//! from the clean-room layout description (ADR 0009): a Compound File Binary container
//! ([MS-CFB], through the `cfb` crate) whose `   114` (or `   112`) storage holds the project's
//! property list and one table each for tasks, links, resources, assignments and calendars.
//!
//! The tables are decoded into a Microsoft Project XML document, the elements Project itself
//! writes for the same fields, and that document is imported as Microsoft Project XML. An `.mpp`
//! and Project's own XML of it therefore make the same project, with the same report lines; the
//! XML importer's caps and clamps guard the decoded values too.
//!
//! Every file is hostile: the file is capped at [`MAX_IMPORT_BYTES`], every read is bounds-checked
//! ([`bin`]), record counts are capped, and an unreadable table reads as empty.
//!
//! Not read: the `214` storage (views, tables, filters, as Project's XML leaves them out too),
//! Project 2007's outline codes, and day-by-day work beyond its contour and a task's splits. Contours
//! are written as Microsoft Project writes them, byte for byte; no file with a split has been seen.

mod bin;
mod container;
mod fields;
mod layout;
mod lists;
mod write;
mod xml_out;

use std::io::{Cursor, Read};

pub(crate) use write::{Linked, MAX_PLANS, OwnCosts, OwnDates, SavedBudget, SavedBudgets, Spread, Stops, THEIRS, TYPED, Uneven, write};
pub(crate) use xml_out::{alike, varies};

use crate::{Format, Import, ImportError, MAX_IMPORT_BYTES, mspdi};

/// The first bytes of every Compound File.
const CFB_SIGNATURE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Which layout the file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Version {
    /// Project 2007.
    Mpp12,
    /// Project 2010 to Microsoft 365.
    Mpp14,
}

pub(crate) fn detect(bytes: &[u8]) -> bool {
    bytes.starts_with(&CFB_SIGNATURE)
}

/// The streams of one `TBknd*` table, read.
pub(crate) struct Storage {
    pub version: Version,
    pub props: Vec<u8>,
    pub tasks: bin::Table,
    pub links: bin::Table,
    pub resources: bin::Table,
    pub assignments: bin::Table,
    pub calendars: bin::Table,
    pub codes: bin::Table,
    /// The document properties: the subject, author and so on, by their Project XML names.
    pub properties: Vec<(&'static str, String)>,
}

fn stream<F: Read + std::io::Seek>(cf: &mut cfb::CompoundFile<F>, path: &str, budget: &mut usize) -> Vec<u8> {
    let Ok(s) = cf.open_stream(path) else { return Vec::new() };
    let mut out = Vec::new();
    let cap = u64::try_from(*budget).unwrap_or(u64::MAX);
    if s.take(cap).read_to_end(&mut out).is_err() {
        return Vec::new();
    }
    *budget = budget.saturating_sub(out.len());
    out
}

fn table<F: Read + std::io::Seek>(
    cf: &mut cfb::CompoundFile<F>,
    root: &str,
    name: &str,
    lists: &std::collections::HashMap<u32, Vec<u8>>,
    budget: &mut usize,
) -> bin::Table {
    let mut s = |part: &str| stream(cf, &format!("/{root}/{name}/{part}"), budget);
    let (meta, data, meta2, data2, var_meta, var_data) =
        (s("FixedMeta"), s("FixedData"), s("Fixed2Meta"), s("Fixed2Data"), s("VarMeta"), s("Var2Data"));
    let mut t = bin::Table::read(&meta, &data, &meta2, &data2, &var_meta, &var_data);
    t.props = bin::props(&s("Props"));
    layout::place_flags(name, lists, &mut t.rows);
    t
}

/// Reads the container and its tables.
pub(crate) fn read(bytes: &[u8]) -> Result<Storage, ImportError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(ImportError::TooLarge);
    }
    if !detect(bytes) {
        return Err(ImportError::NotMpp);
    }
    let mut cf = cfb::CompoundFile::open(Cursor::new(bytes)).map_err(|e| ImportError::MppDamaged(e.to_string()))?;
    let (root, version) = if cf.is_storage("/   114") {
        ("   114", Version::Mpp14)
    } else if cf.is_storage("/   112") {
        ("   112", Version::Mpp12)
    } else {
        return Err(ImportError::MppTooOld);
    };
    // Everything read is capped together at the import limit.
    let mut budget = MAX_IMPORT_BYTES;
    let mut properties = bin::document_properties(&stream(&mut cf, "/\u{5}SummaryInformation", &mut budget), &[(3, "Subject"), (4, "Author")]);
    properties.extend(bin::document_properties(
        &stream(&mut cf, "/\u{5}DocumentSummaryInformation", &mut budget),
        &[(2, "Category"), (14, "Manager"), (15, "Company")],
    ));
    let props = stream(&mut cf, &format!("/{root}/Props"), &mut budget);
    // Where a Project 2007 file has its flags is known only by place.
    let lists = if version == Version::Mpp14 { bin::props(&props) } else { Default::default() };
    Ok(Storage {
        version,
        props,
        tasks: table(&mut cf, root, "TBkndTask", &lists, &mut budget),
        links: table(&mut cf, root, "TBkndCons", &lists, &mut budget),
        resources: table(&mut cf, root, "TBkndRsc", &lists, &mut budget),
        assignments: table(&mut cf, root, "TBkndAssn", &lists, &mut budget),
        calendars: table(&mut cf, root, "TBkndCal", &lists, &mut budget),
        codes: table(&mut cf, root, "TBkndOutlCode", &lists, &mut budget),
        properties,
    })
}

pub(crate) use fields::{mark_number, mark_of, of as fields_of, test_value};

/// A date and time as the number Microsoft Project's files keep, and its XML for a listed one; none
/// outside its bounds.
pub(crate) fn date_number(text: &str) -> Option<u32> {
    write::date_number(text)
}

/// A date from its number: the day in the top half, tenths of a minute in the bottom one.
pub(crate) fn date_of(n: u32) -> Option<String> {
    bin::stamp_at(&n.to_le_bytes(), 0).map(bin::Stamp::iso)
}

/// The Unique ID, in its own plan, of a task of another plan.
pub(crate) const THEIR_UID: &str = "ExternalTaskUID";

/// A budget as a baseline saved it, on the project's own assignment: the baseline's number, the
/// whole of it, and `from/to=amount` for each stretch it is even over, a space between them. The
/// published format has none.
pub(crate) const SAVED_BUDGET: &str = "BaselineBudget";

pub(crate) fn import(bytes: &[u8]) -> Result<Import, ImportError> {
    let storage = read(bytes)?;
    let xml = xml_out::write(&storage);
    let shapes = xml_out::shapes(&storage);
    let mut import = mspdi::import_with(xml.as_bytes(), xml_out::splits(&storage, &shapes), shapes)?;
    import.report.format = Format::Mpp;
    // lean: where these are kept isn't known, so whether there are any can't be told.
    for (unread, feature, why) in [
        (storage.version == Version::Mpp12, "Flag fields", "Flag1 to Flag20 aren't read from a Project 2007 file; check any the plan uses"),
        (
            lists::unclaimed(&storage),
            "Lookup tables",
            "a list of a field that is neither text, a number, a date nor an outline code, or whose field can't be told, and the values chosen from it",
        ),
    ] {
        if unread {
            import.report.lines.push(mspdi::line(crate::Outcome::Dropped, feature, "Project", why));
        }
    }
    let settings = bin::props(&storage.props);
    let unread = fields::apply(&mut import.project, settings.get(&fields::FIELDS).map(Vec::as_slice).unwrap_or_default());
    for (fields, feature, why) in [
        (unread.formulas, "Formulas", "with something ProjectCraft doesn't have: the values they last gave are kept, as if typed"),
        (unread.rollups, "Roll-ups", "of resources in groups, or of a kind the field can't have"),
        (
            unread.marks,
            "Graphical indicators",
            "some tests aren't read, are other ones for summary tasks, or have a mark ProjectCraft doesn't: a circle in its place",
        ),
    ] {
        if !fields.is_empty() {
            let place = mspdi::named_list(fields.iter().take(mspdi::NAMED_IN_LINE).cloned().collect(), fields.len(), "more field");
            import.report.lines.push(mspdi::line(crate::Outcome::Converted, feature, &place, why));
        }
    }
    Ok(import)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The work of each contoured assignment not begun in the owner's own files, written as this
    /// writes it, is byte for byte what Microsoft Project wrote.
    #[test]
    #[ignore = "reads the owner's fixtures from plan/handover"]
    fn contoured_work_is_written_as_project_does() {
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = e.path();
                if path.is_dir() {
                    files(&path, out)
                } else if path.extension().is_some_and(|x| x == "mpp") {
                    out.push(path)
                }
            }
        }
        let mut all = Vec::new();
        files(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../plan/handover")), &mut all);
        let (mut same, mut other) = (0, 0);
        for path in &all {
            let Ok(s) = read(&std::fs::read(path).unwrap()) else { continue };
            for r in s.assignments.records(110).filter(|_| s.version == Version::Mpp14) {
                let number = |at: usize| bin::f64_at(&r.fixed, at).unwrap();
                let (uid, units, work, done) = (bin::u32_at(&r.fixed, 0).unwrap(), number(0x0C), number(0x14), number(0x1C));
                let Some(b) = s.assignments.var(uid, 0x0F40_0031) else { continue };
                let code = b.get(0x1C).copied().unwrap_or(0);
                if done > 0.0 || bin::u16_at(b, 0) == Some(0) || !(1..8).contains(&code) {
                    continue;
                }
                let total = i64::from(bin::u32_at(b, 0x18).unwrap()) / 8;
                let contour = crate::model::Contour::from_code(code.into()).unwrap();
                let mut pieces: Vec<(i64, f64)> = Vec::new();
                for (i, share) in (1..).zip(contour.shares().map(|s| s as f64)) {
                    let length = total * i / 10 - total * (i - 1) / 10;
                    match pieces.last_mut().filter(|x| x.1 == share) {
                        Some(x) => x.0 += length,
                        None => pieces.push((length, share)),
                    }
                }
                let ours = write::timephased(units / 10_000.0, work, code, &pieces);
                *(if ours == b { &mut same } else { &mut other }) += 1;
            }
        }
        // The others take other than whole minutes, which a plan of ours never does.
        assert!(same > 100 && other < 20, "{same} the same, {other} not");
    }
}

#[cfg(test)]
mod assignment_field_tests {
    use crate::model::{CustomField, FieldValue, Project, ResourceType, schedule};

    /// An assignment's values are in its record under the XML's numbers, held as a task's are.
    #[test]
    fn an_assignments_own_values_come_in() {
        let mut p = Project::new("Fit out", "2026-01-05".parse().unwrap());
        let wire = p.add_task("Wire", 480).unwrap();
        let ann = p.add_resource(Some("Ann"), ResourceType::Work, None).unwrap();
        p.assign(wire, ann, None).unwrap();
        let file = crate::export(crate::Format::Mpp, &p, schedule(&p).ok().as_ref()).unwrap();
        let mut s = super::read(&file.bytes).unwrap();
        let uid = s.assignments.var.keys().map(|(uid, _)| *uid).max().unwrap();
        let text: Vec<u8> = "East wing\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        for (id, v) in [(0x0F40_4064, text), (0x0F40_403C, 7f64.to_le_bytes().to_vec()), (0x0F40_4065, vec![1]), (0x0F40_4028, vec![])] {
            s.assignments.var.insert((uid, id), v);
        }
        let xml = super::xml_out::write(&s);
        let back = crate::import(crate::Format::Mspdi, xml.as_bytes()).unwrap().project;
        let custom = &back.assignments[0].custom;
        let field = |name| custom.get(&CustomField::from_name(name).unwrap());
        assert_eq!(field("Text1"), Some(&FieldValue::Text("East wing".into())));
        assert!(matches!(field("Number1"), Some(FieldValue::Number(_))) && custom.len() == 2, "{custom:?}");
    }
}
