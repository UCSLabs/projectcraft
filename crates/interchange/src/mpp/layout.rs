//! What an `.mpp` file says about its own tables. Beside the settings, the project's property list
//! has for each table its counts and a list of the fields in its records: the field, its kind of
//! value and its place. Project won't open a file whose lists are missing or whose counts disagree
//! with them. The lists here are of the records [`super::write`] makes, no more.

use super::write::{props, u32s, utf16};

/// A kind of value: its code in the list. Its size follows ([`Kind::size`]).
#[derive(Clone, Copy)]
enum Kind {
    /// A code, a percentage or a flag.
    Short = 0x0002_0002,
    /// A Unique ID, a duration or a count.
    Long = 0x0004_0003,
    Date = 0x0004_0013,
    /// Work or money.
    Amount = 0x0008_0065,
    Units = 0x0008_0066,
    /// A rate, or a row's place.
    Number = 0x0008_0005,
    Guid = 0x0010_0048,
    /// Two shorts Project keeps together.
    Pair = 0x0004_001D,
}

impl Kind {
    fn size(self) -> u32 {
        self as u32 >> 16
    }
}
use Kind::{Amount, Date, Guid, Long, Number, Pair, Short, Units};

/// A table: its number in the property list, the number of its field lists, its name, and the
/// fields of its first and second records in order, then those kept by name in its variable data.
struct Layout {
    table: u32,
    list: u32,
    name: &'static str,
    prefix: u32,
    fixed: &'static [(u32, Kind)],
    second: &'static [(u32, Kind)],
    /// Each with its number in the variable data's own list.
    text: &'static [(u32, u32)],
    /// A calendar's working times: a block of data, not text.
    block: Option<u32>,
}

/// The values of the outline codes, for a project with any.
const CODES: Layout = Layout {
    table: 8,
    list: 0x19,
    name: "TBkndOutlCode",
    prefix: 0x1640_0000,
    fixed: &[(0x00, Long), (0x01, Long), (0x0B, Short), (0x0D, Long)],
    second: &[(0x13, Guid), (0x15, Short), (0x19, Guid)],
    text: &[(0x08, 1)],
    block: None,
};
/// What only its full list has: a value's place among the others, and its text, which can be of any
/// kind.
const CODE_VALUES: [[u32; 7]; 2] =
    [[0, 0x0202_FFFF, 0x06, 0x1640_0017, 0x10A8, Number as u32, 0], [0, 0x0203_FFFF, 0x04, 0x1640_0016, 0x10CA, ANY_TEXT, 0]];
const ANY_TEXT: u32 = 0x1D;

/// The row of a task's or resource's outline code (the field its value's GUID is in).
fn code_row(field: u32) -> Vec<u8> {
    let number = match field & 0xFFFF {
        n if field >> 16 == 0x0B40 => 0x98 + n.saturating_sub(0x1A1) / 2,
        n => 0x84 + n.saturating_sub(0x117) / 2,
    };
    u32s(&[0, 0x0200_FFFF | (number << 16), 0x04, field, 0x20CA, ANY_TEXT, 0])
}

const LAYOUTS: [Layout; 5] = [
    Layout {
        table: 1,
        list: 0x14,
        name: "TBkndTask",
        prefix: 0x0B40_0000,
        fixed: &[
            (0x17, Long),
            (0x56, Long),
            (0x00, Amount),
            (0x02, Amount),
            (0x04, Amount),
            (0x05, Amount),
            (0x07, Amount),
            (0x08, Amount),
            (0x0A, Amount),
            (0x11, Short),
            (0x12, Date),
            (0x14, Long),
            (0x15, Long),
            (0x19, Short),
            (0x1C, Long),
            (0x1D, Long),
            (0x1F, Long),
            (0x20, Short),
            (0x21, Short),
            (0x23, Date),
            (0x24, Date),
            (0x25, Date),
            (0x26, Date),
            (0x27, Date),
            (0x28, Date),
            (0x29, Date),
            (0x2A, Date),
            (0x5D, Date),
            (0x63, Date),
            (0x64, Date),
            (0x80, Short),
            (0xA0, Long),
            (0xAB, Amount),
            (0xAC, Amount),
            (0xB2, Short),
            (0xB5, Short),
            (0xC8, Short),
            (0xC9, Pair),
            (0xF9, Short),
            (0x183, Date),
            (0x191, Long),
            (0x1B5, Date),
            (0x1B6, Long),
            (0x1B7, Long),
            (0x1E0, Amount),
        ],
        second: &[
            (0x477, Guid),
            (0x479, Number),
            (0x47F, Guid),
            (0x495, Short),
            (0x4E2, Long),
            (0x4E7, Date),
            (0x503, Date),
            (0x504, Date),
            (0x508, Long),
            (0x509, Short),
        ],
        text: &[(0x0E, 0x0D), (0x10, 0x0E)],
        block: None,
    },
    Layout {
        table: 2,
        list: 0x15,
        name: "TBkndRsc",
        prefix: 0x0C40_0000,
        fixed: &[
            (0x00, Long),
            (0x1B, Long),
            (0x04, Units),
            (0x06, Number),
            (0x07, Number),
            (0x0B, Amount),
            (0x0C, Amount),
            (0x0D, Amount),
            (0x0E, Amount),
            (0x10, Amount),
            (0x12, Amount),
            (0x13, Short),
            (0x15, Amount),
            (0x16, Amount),
            (0x1A, Units),
            (0x26, Amount),
            (0x27, Amount),
            (0x28, Amount),
            (0x2F, Amount),
            (0x30, Amount),
            (0x31, Amount),
            (0x38, Long),
            (0x39, Date),
            (0x3A, Date),
            (0x46, Short),
            (0x47, Short),
            (0x110, Short),
        ],
        second: &[(0x2D8, Guid), (0x2DA, Number), (0x2D9, Guid)],
        text: &[(0x01, 1), (0x02, 2), (0x03, 3), (0x12B, 8)],
        block: None,
    },
    Layout {
        table: 3,
        list: 0x16,
        name: "TBkndCal",
        prefix: 0x0D40_0000,
        fixed: &[(0x06, Long), (0x07, Long), (0x09, Long)],
        second: &[(0x1B, Guid), (0x1C, Guid), (0x1D, Guid)],
        text: &[(0x01, 2)],
        block: Some(0x08),
    },
    Layout {
        table: 4,
        list: 0x17,
        name: "TBkndAssn",
        prefix: 0x0F40_0000,
        fixed: &[
            (0x00, Long),
            (0x01, Long),
            (0x02, Long),
            (0x07, Units),
            (0x08, Amount),
            (0x0A, Amount),
            (0x0B, Amount),
            (0x0C, Amount),
            (0x14, Date),
            (0x15, Date),
            (0x18, Date),
            (0x19, Long),
            (0x1A, Amount),
            (0x1C, Amount),
            (0x1D, Amount),
            (0x37, Short),
            (0x50, Short),
            (0x51, Pair),
            (0x91, Long),
            (0x108, Date),
            (0x10E, Short),
        ],
        second: &[(0x27C, Guid), (0x27D, Guid), (0x27E, Guid)],
        text: &[],
        block: None,
    },
    Layout {
        table: 5,
        list: 0x18,
        name: "TBkndCons",
        prefix: 0x0E40_0000,
        fixed: &[(0x00, Long), (0x02, Long), (0x05, Long), (0x07, Short), (0x09, Long), (0x0A, Short)],
        second: &[(0x15, Guid), (0x16, Guid), (0x17, Guid)],
        text: &[],
        block: None,
    },
];

/// The tables of parts of a project ProjectCraft has nothing to write in, by number and list.
const EMPTY_TABLES: [(u32, u32, &str); 6] = [
    (0x08, 0x19, "TBkndOutlCode"),
    (0x0E, 0xDD, "TBkndAttachment"),
    (0x0F, 0xDF, "TBkndChecklistItem"),
    (0x10, 0xE1, "TBkndConversation"),
    (0x11, 0xE3, "TBkndLabel"),
    (0x12, 0xE5, "TBkndLabelAssociation"),
];

/// The same for a file's views, tables, filters, reports, import maps and groups, which Project makes
/// again when there are none.
const VIEW_TABLES: [(u32, u32, &str); 9] = [
    (0x01, 0x23, "CV_iew"),
    (0x02, 0x26, "CFilter"),
    (0x03, 0x24, "CTable"),
    (0x04, 0x2A, "CReport"),
    (0x07, 0x40, "CEdl"),
    (0x09, 0x6B, "CMap"),
    // Macros: a folder, with counts and no list.
    (0x0A, NO_LIST, "CVba"),
    (0x0B, 0xA2, "CGrouping"),
    (0x0D, 0xD0, "CDrawing"),
];
const NO_LIST: u32 = 0;
/// The macros' folder.
pub(super) const MACROS: &str = "   214/CVba";

type Entry = (u32, bool, Vec<u8>);

fn count(key: u32, n: usize) -> Entry {
    (key, true, u32::try_from(n).unwrap_or(0).to_le_bytes().to_vec())
}

/// A table's counts: its records, the bytes of its variable data, and none of two more.
fn counts(table: u32, records: usize, variable: usize) -> [Entry; 4] {
    [count(0x0100_0000 | table, records), count(0x0200_0000 | table, 0), count(0x0080_0000 | table, 0), count(0x0001_0000 | table, variable)]
}

/// A table with nothing in it.
fn empty(table: u32, list: u32) -> Vec<Entry> {
    let mut out = counts(table, 0, 0).to_vec();
    out.extend([count(0x0400_0000 | table, 0), count(0x0040_0000 | table, 0)]);
    if list != NO_LIST {
        out.push((0x0300_0000 | list, false, Vec::new()));
    }
    out
}

/// A row of a field list. A field of a record: kind 0x0A and its place in it, in the high half for
/// a second record. One in the variable data has no place: a number of its own.
fn fields(prefix: u32, record: &[(u32, Kind)]) -> Vec<u8> {
    let mut at = 0;
    let mut out = Vec::new();
    for (field, kind) in record {
        out.extend(u32s(&[0, at, 0x0A, prefix | field, 0x28, *kind as u32, 0]));
        at += kind.size();
    }
    out
}

fn variable(l: &Layout) -> Vec<u8> {
    let place = |n: u32| 0x0200_FFFF | (n << 16);
    let block = l.block.map(|field| u32s(&[0, place(1), 0, l.prefix | field, 0x28, 0x1D, 0]));
    let text = l.text.iter().map(|(field, n)| u32s(&[0, place(*n), 0x04, l.prefix | field, 0xCA, 0x0200_0008, 0]));
    block.into_iter().chain(text).flatten().collect()
}

/// Every table's counts and field lists, for the project's property list, from the streams made.
/// `codes`: the outline code fields in use.
pub(super) fn entries(streams: &[(String, Vec<u8>)], codes: &[u32]) -> Vec<Entry> {
    let stream = |name: &str, part: &str| streams.iter().find(|(n, _)| *n == format!("   114/{name}/{part}")).map_or(&[][..], |(_, b)| b.as_slice());
    let mut out = vec![count(0x3540_0016, 14)];
    let coded = has_codes(streams);
    for l in LAYOUTS.iter().chain(coded.then_some(&CODES)) {
        let records = stream(l.name, "FixedMeta").get(8..12).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
        out.extend(counts(l.table, usize::try_from(records).unwrap_or(0), stream(l.name, "Var2Data").len()));
        let used: Vec<u8> = codes.iter().filter(|c| **c & 0xFFFF_0000 == l.prefix).flat_map(|c| code_row(*c)).collect();
        let (first, size) =
            ([fields(l.prefix, l.fixed), variable(l), used].concat(), |r: &[(u32, Kind)]| r.iter().map(|(_, k)| k.size() as usize).sum());
        let more = if l.table == CODES.table { u32s(CODE_VALUES.as_flattened()) } else { Vec::new() };
        let all = [first.clone(), fields(l.prefix, l.second), more].concat();
        out.extend([
            count(0x0400_0000 | l.table, first.len() / 28),
            count(0x0040_0000 | l.table, size(l.fixed)),
            (0x0300_0000 | l.list, false, first),
        ]);
        out.extend([count(0x0003_0000 | l.table, all.len() / 28), count(0x0004_0000 | l.table, size(l.second)), count(0x0005_0000 | l.table, 1)]);
        out.push((0x0002_0000 | l.list, false, all));
    }
    out.extend(empty_tables(coded).flat_map(|(table, list, _)| empty(*table, *list)));
    out
}

fn has_codes(streams: &[(String, Vec<u8>)]) -> bool {
    streams.iter().any(|(n, _)| n.contains(CODES.name))
}

fn empty_tables(coded: bool) -> impl Iterator<Item = &'static (u32, u32, &'static str)> {
    EMPTY_TABLES.iter().filter(move |t| !coded || t.0 != CODES.table)
}

/// The streams of the tables with nothing in them, and the views' property list.
pub(super) fn empty_streams(made: &[(String, Vec<u8>)]) -> Vec<(String, Vec<u8>)> {
    const MAGIC: u32 = 0xFADF_ADBA;
    let mut out = Vec::new();
    let project = empty_tables(has_codes(made)).map(|(_, _, n)| ("   114", *n));
    for (folder, name) in project.chain(VIEW_TABLES.iter().filter(|(_, list, _)| *list != NO_LIST).map(|(_, _, n)| ("   214", *n))) {
        for (part, bytes) in
            [("FixedMeta", u32s(&[MAGIC, 4, 0, 0])), ("FixedData", vec![]), ("VarMeta", u32s(&[MAGIC, 0, 0, 0, 0, 0])), ("Var2Data", vec![])]
        {
            out.push((format!("{folder}/{name}/{part}"), bytes));
        }
    }
    let names = VIEW_TABLES.iter().flat_map(|(_, _, n)| [*n, ","]).collect::<String>();
    let mut views = vec![(0x0240_03E8, false, utf16(names.trim_end_matches(',')))];
    views.extend(VIEW_TABLES.iter().flat_map(|(table, list, _)| empty(*table, *list)));
    out.push(("   214/Props".to_owned(), props(&views)));
    out
}

/// The stream that says which program's document this is, by the names Windows knows it by.
pub(super) fn document_type(class: [u8; 16]) -> Vec<u8> {
    let mut b = [u32s(&[0xFFFE_0001, 0x0A03, 0xFFFF_FFFF]), class.to_vec()].concat();
    for name in ["Microsoft.Project 16.0", "MSProject.MPP14", "MSProject.Project.9"] {
        b.extend(u32s(&[u32::try_from(name.len() + 1).unwrap_or(0)]));
        b.extend(name.as_bytes());
        b.push(0);
    }
    // Then the same names in Unicode: none.
    b.extend(u32s(&[0x71B2_39F4, 0, 0, 0]));
    b
}

/// The title, who made it and the program, which Windows shows for the file, as OLE property
/// sets; `text` gives a Project XML element's.
pub(super) fn summary<'a>(text: &dyn Fn(&str) -> &'a str) -> [(String, Vec<u8>); 2] {
    const SUMMARY: [u8; 16] = [0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10, 0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9];
    const DOCUMENT: [u8; 16] = [0x02, 0xD5, 0xCD, 0xD5, 0x9C, 0x2E, 0x1B, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9, 0xAE];
    let given =
        |all: &[(u32, &str)]| -> Vec<(u32, &'a str)> { all.iter().map(|(id, name)| (*id, text(name))).filter(|(_, t)| !t.is_empty()).collect() };
    let first = [vec![(2, text("Title"))], given(&[(3, "Subject"), (4, "Author")]), vec![(18, "ProjectCraft")]].concat();
    let second = [given(&[(2, "Category"), (14, "Manager")]), vec![(15, text("Company"))]].concat();
    [
        ("\u{5}SummaryInformation".to_owned(), property_set(SUMMARY, &first)),
        ("\u{5}DocumentSummaryInformation".to_owned(), property_set(DOCUMENT, &second)),
    ]
}

/// An OLE property set of UTF-8 strings ([MS-OLEPS]).
fn property_set(format: [u8; 16], strings: &[(u32, &str)]) -> Vec<u8> {
    let count = u32::try_from(strings.len() + 1).unwrap_or(0);
    let base = 8 + 8 * count;
    let mut index = u32s(&[1, base]);
    let mut values = u32s(&[2, 65_001]);
    for (id, text) in strings {
        index.extend(u32s(&[*id, base + u32::try_from(values.len()).unwrap_or(0)]));
        values.extend(u32s(&[30, u32::try_from(text.len() + 1).unwrap_or(0)]));
        values.extend(text.as_bytes());
        values.push(0);
        values.resize(values.len().next_multiple_of(4), 0);
    }
    let size = base + u32::try_from(values.len()).unwrap_or(0);
    [u32s(&[0x0000_FFFE, 0x0002_0006, 0, 0, 0, 0, 1]), format.to_vec(), u32s(&[48, size, count]), index, values].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lists describe the records [`super::super::write`] makes: 202, 172, 12, 110 and 20 bytes,
    /// and 64, 40 and 48.
    #[test]
    fn the_field_lists_add_up_to_the_records() {
        let size = |r: &[(u32, Kind)]| r.iter().map(|(_, k)| k.size()).sum::<u32>();
        let sizes: Vec<(u32, u32)> = LAYOUTS.iter().map(|l| (size(l.fixed), size(l.second))).collect();
        assert_eq!(sizes, [(202, 64), (172, 40), (12, 48), (110, 48), (20, 48)]);
    }

    #[test]
    fn the_document_type_is_well_formed() {
        assert_eq!(document_type([0; 16]).len(), 115);
    }
}
