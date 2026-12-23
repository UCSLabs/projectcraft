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
//! Project 2007's outline codes, and day-by-day work beyond its contour and a task's splits.

mod bin;
mod container;
mod layout;
mod lists;
mod write;
mod xml_out;

use std::io::{Cursor, Read};

pub(crate) use write::write;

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

fn table<F: Read + std::io::Seek>(cf: &mut cfb::CompoundFile<F>, root: &str, name: &str, budget: &mut usize) -> bin::Table {
    let mut s = |part: &str| stream(cf, &format!("/{root}/{name}/{part}"), budget);
    let (meta, data, meta2, data2, var_meta, var_data) =
        (s("FixedMeta"), s("FixedData"), s("Fixed2Meta"), s("Fixed2Data"), s("VarMeta"), s("Var2Data"));
    let mut t = bin::Table::read(&meta, &data, &meta2, &data2, &var_meta, &var_data);
    t.props = bin::props(&s("Props"));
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
    Ok(Storage {
        version,
        props: stream(&mut cf, &format!("/{root}/Props"), &mut budget),
        tasks: table(&mut cf, root, "TBkndTask", &mut budget),
        links: table(&mut cf, root, "TBkndCons", &mut budget),
        resources: table(&mut cf, root, "TBkndRsc", &mut budget),
        assignments: table(&mut cf, root, "TBkndAssn", &mut budget),
        calendars: table(&mut cf, root, "TBkndCal", &mut budget),
        codes: table(&mut cf, root, "TBkndOutlCode", &mut budget),
        properties,
    })
}

pub(crate) fn import(bytes: &[u8]) -> Result<Import, ImportError> {
    let storage = read(bytes)?;
    let xml = xml_out::write(&storage);
    let mut import = mspdi::import_with(xml.as_bytes(), xml_out::splits(&storage))?;
    import.report.format = Format::Mpp;
    // lean: where these are kept isn't known, so whether there are any can't be told.
    let named = import.project.resource_fields.keys().any(|f| f.kind() == crate::model::FieldKind::Flag);
    for (unread, feature, why) in [
        (storage.version == Version::Mpp12, "Flag fields", "Flag1 to Flag20 aren't read from a Project 2007 file; check any the plan uses"),
        (
            lists::unclaimed(&storage),
            "Lookup tables",
            "a list whose field can't be told, as no task or resource uses it as a code; the values chosen from it are kept",
        ),
        (named, "Resource flags", "a resource's Flag1 to Flag20 aren't read from this kind of file; Microsoft Project XML has them"),
    ] {
        if unread {
            import.report.lines.push(mspdi::line(crate::Outcome::Dropped, feature, "Project", why));
        }
    }
    Ok(import)
}
