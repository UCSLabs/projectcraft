//! What an `.mpp` file says about its own tables. Beside the settings, the project's property list
//! has for each table its counts and a list of the fields in its records: the field, its kind of
//! value and its place. Project won't open a file whose lists are missing or whose counts disagree
//! with them. The lists here are of the records [`super::write`] makes, no more.

use std::collections::{BTreeSet, HashMap};

use super::write::{props, u32s, utf16};
use crate::model::FieldKind;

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
    /// Kept as bits of the row's index item.
    flags: &'static [Flag],
    /// Where in the first list the flag of an empty record is.
    empty_at: usize,
    /// The first field of the second record's half of the list.
    second_from: u32,
}

/// The values of the outline codes, for a project with any.
const CODES: Layout = Layout {
    table: 8,
    list: 0x19,
    name: "TBkndOutlCode",
    prefix: 0x1640_0000,
    fixed: &[(0x00, Long), (0x01, Long), (0x0B, Short), (0x0D, Long)],
    second: &[(0x13, Guid), (0x15, Short), (0x19, Guid)],
    // Whether others are under it, and whether it is a value and not the table's own first row.
    flags: &[
        flag(0x02, UNLESS, 0x1020, 0, Empty),
        flag(0x03, IF, 0x1020, 2, First(0x08, 3)),
        flag(0x04, UNLESS, 0x1020, 0, Always),
        flag(0x06, IF, 0x1028, 3, First(0x08, 6)),
    ],
    empty_at: 2,
    second_from: 0x13,
};

/// When a flag of a row's index item is on.
#[derive(Clone, Copy)]
enum When {
    /// What the row says, at this byte and bit of the first half as the format's description has it.
    First(usize, u8),
    /// The same of the second half.
    Second(usize, u8),
    /// For every row in use.
    Always,
    /// Only for an empty record.
    Empty,
    /// For none.
    Never,
}
use When::{Always, Empty, First, Never, Second};

/// A flag: its field, its kind and attributes in the list, and its number among the flags.
struct Flag {
    field: u32,
    kind: u32,
    attributes: u32,
    number: u32,
    when: When,
}
const IF: u32 = 0x12;
const UNLESS: u32 = 0x13;
/// Flag1 and so on, which the user names.
const CUSTOM: u32 = 0x16;

const fn flag(field: u32, kind: u32, attributes: u32, number: u32, when: When) -> Flag {
    Flag { field, kind, attributes, number, when }
}

/// A flag nothing of ours is said in. Project closes when another plan links to a file whose lists
/// leave these out.
const fn off(field: u32, attributes: u32, number: u32) -> Flag {
    flag(field, IF, attributes, number, Never)
}

const TASK_FLAGS: [Flag; 76] = {
    const fn custom(i: usize) -> Flag {
        let (field, byte, bit) = super::xml_out::FLAGS[i];
        flag(field, CUSTOM, 0xA8, i as u32 + 1, First(byte, bit))
    }
    [
        flag(0x9F, UNLESS, 0x1020, 0, Empty),
        flag(0x13, IF, 0x22, 1, First(0x09, 6)),
        flag(0x18, IF, 0x28, 0, First(0x0A, 1)),
        flag(0x5C, IF, 0x20, 5, First(0x0C, 3)),
        flag(0x6D, IF, 0x28, 0, First(0x0C, 7)),
        flag(0x84, IF, 0x28, 11, First(0x0D, 3)),
        flag(0xD2, UNLESS, 0x1020, 18, Always),
        // Of another plan.
        flag(0xE8, IF, 0x20, 9, First(0x0F, 6)),
        flag(0xFC, UNLESS, 0x28, 27, First(0x10, 1)),
        flag(0xFD, UNLESS, 0x28, 28, First(0x10, 2)),
        flag(0x18F, IF, 0x28, 20, First(0x11, 5)),
        // Its work stops and goes on again: as every split task of a plan made in Project has.
        flag(0x1C8, IF, 0x1028, 27, First(0x12, 5)),
        flag(0x1DF, IF, 0x1022, 4, Always),
        // Resources work on it, or on it or on tasks under it.
        flag(0x17C, IF, 0x1022, 30, First(0x10, 7)),
        flag(0x179, IF, 0x1022, 25, First(0x10, 4)),
        custom(0),
        custom(1),
        custom(2),
        custom(3),
        custom(4),
        custom(5),
        custom(6),
        custom(7),
        custom(8),
        custom(9),
        custom(10),
        custom(11),
        custom(12),
        custom(13),
        custom(14),
        custom(15),
        custom(16),
        custom(17),
        custom(18),
        custom(19),
        // Active, and manually scheduled.
        flag(0x4FF, UNLESS, 0x28, 0, Second(0x08, 6)),
        flag(0x500, IF, 0x28, 1, Second(0x08, 7)),
        flag(0x580, UNLESS, 0x28, 5, Always),
        flag(0x1C5, IF, 0x1028, 23, Always),
        off(0x22, 0x1028, 2),
        off(0x47, 0x28, 9),
        // Of an inserted project, whose tasks are in its own file: these four.
        flag(0x52, IF, 0x28, 26, First(0x0C, 2)),
        off(0x62, 0x20, 19),
        off(0x81, 0x20, 5),
        flag(0x83, IF, 0x20, 6, First(0x0D, 2)),
        off(0x85, 0x1028, 3),
        off(0x9E, 0x1028, 7),
        off(0xC2, 0x1028, 11),
        off(0xC7, 0x20, 22),
        off(0xCC, 0x28, 6),
        flag(0xD3, IF, 0x28, 19, First(0x0F, 1)),
        off(0xD4, 0x1028, 20),
        off(0xDE, 0x1028, 12),
        off(0xDF, 0x1028, 13),
        off(0xE7, 0x1020, 23),
        off(0xF6, 0x28, 24),
        off(0xF7, 0x1028, 18),
        off(0x178, 0x1022, 1),
        off(0x17A, 0x1022, 26),
        off(0x17B, 0x1022, 29),
        flag(0x17D, IF, 0x1022, 17, First(0x11, 0)),
        off(0x17E, 0x1022, 21),
        off(0x182, 0x1022, 10),
        off(0x184, 0x1022, 29),
        off(0x1B4, 0x20, 31),
        off(0x1C7, 0x1028, 8),
        off(0x50D, 0x28, 2),
        off(0x534, 0x28, 4),
        off(0x58B, 0x1028, 6),
        off(0x590, 0x1028, 7),
        off(0x591, 0x1028, 8),
        off(0x592, 0x1028, 9),
        off(0x597, 0x1028, 10),
        off(0x598, 0x1028, 11),
        off(0x59C, 0x20, 12),
        off(0x5A3, 0x1028, 13),
    ]
};

const RESOURCE_FLAGS: [Flag; 43] = {
    const fn custom(i: usize) -> Flag {
        let (field, byte, bit) = super::xml_out::RESOURCE_FLAGS[i];
        flag(
            field,
            CUSTOM,
            0xA8,
            if i == 9 {
                1
            } else if i < 9 {
                i as u32 + 2
            } else {
                i as u32 + 1
            },
            First(byte, bit),
        )
    }
    [
        flag(0x51, IF, 0x1020, 0, Empty),
        // A work resource has both of these; and whether leveling may delay its work.
        flag(0xA3, UNLESS, 0x28, 19, First(0x0C, 2)),
        flag(0x12A, IF, 0x28, 15, First(0x0C, 4)),
        flag(0x13C, IF, 0x1028, 20, First(0x0C, 6)),
        custom(9),
        custom(0),
        custom(1),
        custom(2),
        custom(3),
        custom(4),
        custom(5),
        custom(6),
        custom(7),
        custom(8),
        custom(10),
        custom(11),
        custom(12),
        custom(13),
        custom(14),
        custom(15),
        custom(16),
        custom(17),
        custom(18),
        custom(19),
        flag(0x2DF, IF, 0x28, 23, Second(0x08, 4)),
        flag(0x2F0, IF, 0x28, 24, Second(0x08, 6)),
        flag(0x2AE, CUSTOM, 0x80EA, 0, Second(0x23, 7)),
        flag(0x2B8, CUSTOM, 0xA8, 0, Second(0x31, 7)),
        flag(0x153, UNLESS, 0x1028, 22, Never),
        off(0x2B3, 0x22, 14),
        flag(0x2E0, IF, 0x1028, 1, Always),
        off(0x36D, 0x1028, 2),
        off(0x371, 0x1028, 4),
        off(0x372, 0x1028, 8),
        off(0x19, 0x20, 2),
        off(0x22, 0x20, 19),
        off(0x52, 0x1028, 3),
        off(0x54, 0x20, 16),
        off(0x5D, 0x1028, 4),
        off(0x95, 0x1020, 17),
        off(0x9E, 0x1028, 18),
        off(0x13B, 0x1028, 5),
        off(0x151, 0x1028, 21),
    ]
};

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
        flags: &TASK_FLAGS,
        empty_at: 3,
        second_from: 0x1E1,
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
        flags: &RESOURCE_FLAGS,
        empty_at: 3,
        second_from: 0x155,
    },
    Layout {
        table: 3,
        list: 0x16,
        name: "TBkndCal",
        prefix: 0x0D40_0000,
        fixed: &[(0x06, Long), (0x07, Long), (0x09, Long)],
        second: &[(0x1B, Guid), (0x1C, Guid), (0x1D, Guid)],
        // Whether it is a base calendar.
        flags: &[flag(0x00, IF, 0x20, 0, First(0x08, 0)), flag(0x0B, IF, 0x1020, 0, Empty), off(0x17, 0x1028, 1), off(0x19, 0x20, 2)],
        empty_at: 4,
        second_from: 0x19,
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
        flags: &[
            flag(0x44, UNLESS, 0x1020, 0, Empty),
            flag(0x53, UNLESS, 0x1020, 10, Always),
            flag(0x54, UNLESS, 0x1020, 11, Always),
            flag(0x10D, IF, 0x1028, 10, Always),
            flag(0x118, IF, 0x1028, 12, Always),
            // It has a hyperlink; leveling delays it.
            flag(0x9D, IF, 0x1020, 28, First(0x0C, 1)),
            flag(0x102, IF, 0x1028, 25, First(0x0C, 2)),
            // It is even but split; work is done; it has a resource; that is a cost resource.
            flag(0x28, IF, 0x1028, 0, First(0x0A, 2)),
            flag(0x29, IF, 0x1028, 1, First(0x0A, 3)),
            flag(0x2A, IF, 0x1028, 2, First(0x0A, 4)),
            flag(0x305, IF, 0x1028, 11, Second(0x09, 3)),
            flag(0x284, IF, 0x1028, 16, Second(0x08, 4)),
            flag(0x283, IF, 0x1028, 3, Always),
            flag(0x298, UNLESS, 0x1020, 18, Always),
            off(0x46, 0x20, 23),
            off(0x48, 0x28, 4),
            off(0x49, 0x28, 5),
            off(0x4B, 0x28, 26),
            off(0x4C, 0x1028, 7),
            off(0x4E, 0x1028, 8),
            off(0x84, 0x20, 19),
            off(0x8D, 0x1028, 18),
            off(0x109, 0x1028, 31),
            off(0x115, 0x1028, 6),
            off(0x11D, 0x1028, 12),
            off(0x28B, 0x1028, 17),
            off(0x2D5, 0x1028, 20),
            off(0x2D6, 0x1022, 21),
            off(0x302, 0x1028, 22),
            off(0x303, 0x1020, 23),
        ],
        empty_at: 1,
        second_from: 0x11F,
    },
    Layout {
        table: 5,
        list: 0x18,
        name: "TBkndCons",
        prefix: 0x0E40_0000,
        fixed: &[(0x00, Long), (0x02, Long), (0x05, Long), (0x07, Short), (0x09, Long), (0x0A, Short)],
        second: &[(0x15, Guid), (0x16, Guid), (0x17, Guid)],
        flags: &[flag(0x10, UNLESS, 0x1020, 0, Empty), off(0x08, 0x20, 1)],
        empty_at: 1,
        second_from: 0x15,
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

/// What a bit of a row's index item stands for: the field at that place in the table's list.
enum Bit {
    /// A field of the record: every row in use has it.
    Fixed,
    Flag(When),
    /// A field in the variable data, by its whole number: some rows have it.
    Variable(u32),
}

/// A table's field list, in two halves: of its first record and of its second. Project works the
/// size of an index item out from these, and reads its bits by them.
pub(super) struct List([Vec<([u32; 7], Bit)>; 2]);

impl List {
    /// Of the table `name`, whose variable data has the fields `used`.
    pub fn of(name: &str, used: &BTreeSet<u32>) -> Option<List> {
        let l = layout(name)?;
        let mut unnumbered = 0x0E;
        let mut half = |record: &[(u32, Kind)], second: bool| {
            let here = |field: u32| (field >= l.second_from) == second;
            let mut at = 0;
            let mut rows: Vec<([u32; 7], Bit)> = Vec::new();
            for (field, kind) in record {
                rows.push(([0, at, 0x0A, l.prefix | field, attributes(l.prefix | field), *kind as u32, 0], Bit::Fixed));
                at += kind.size();
            }
            for f in l.flags.iter().filter(|f| here(f.field)) {
                let kind = if f.kind == CUSTOM { 0x0002_000B } else { 0x0002_0064 };
                let row = ([1 << f.number, 0xFFFF, f.kind, l.prefix | f.field, f.attributes, kind, f.number], Bit::Flag(f.when));
                let place = if matches!(f.when, Empty) { l.empty_at.min(rows.len()) } else { rows.len() };
                rows.insert(place, row);
            }
            for field in used.iter().filter(|f| **f & 0xFFFF_0000 == l.prefix && here(**f & 0xFFFF)) {
                // A number of its own, in place of a place in a record.
                let number = number(*field).unwrap_or_else(|| {
                    unnumbered = (unnumbered + 1) & 0xFF;
                    unnumbered
                });
                let [kind, attributes, value] = variable(*field);
                rows.push(([0, 0x0200_FFFF | (number << 16), kind, *field, attributes, value, 0], Bit::Variable(*field)));
            }
            rows
        };
        let first = half(l.fixed, false);
        Some(List([first, half(l.second, true)]))
    }

    /// The halves of a row's index item after its first 8 bytes. `said`: the row's own flags, at the
    /// places the format's description gives; `has`: whether the row has a variable field.
    pub fn bits(&self, empty: bool, said: [&[u8]; 2], has: &dyn Fn(u32) -> bool) -> [Vec<u8>; 2] {
        let [first, second] = said;
        self.0.each_ref().map(|half| {
            let mut out = vec![0u8; half.len() / 8 + 1];
            for (i, (_, bit)) in half.iter().enumerate() {
                let on = match bit {
                    Bit::Flag(Empty) => empty,
                    _ if empty => false,
                    Bit::Flag(Never) => false,
                    Bit::Fixed | Bit::Flag(Always) => true,
                    Bit::Flag(First(byte, bit)) => super::bin::bit(first, *byte, *bit),
                    Bit::Flag(Second(byte, bit)) => super::bin::bit(second, *byte, *bit),
                    Bit::Variable(field) => has(*field),
                };
                if on && let Some(b) = out.get_mut(i / 8) {
                    *b |= 1 << (i % 8);
                }
            }
            out
        })
    }
}

fn layout(name: &str) -> Option<&'static Layout> {
    LAYOUTS.iter().chain([&CODES]).find(|l| l.name == name)
}

/// The attributes a list gives a field of a record: 0x28 but for some.
fn attributes(field: u32) -> u32 {
    match (field >> 16, field & 0xFFFF) {
        (0x0B40, 0x0A | 0x17 | 0x56 | 0x5D | 0xF9 | 0x191 | 0x4E2) => 0x20,
        (0x0B40, 0x15 | 0x25..=0x28 | 0x4E7) => 0x22,
        (0x0B40, 0x63 | 0x64) => 0x2A,
        (0x0B40, 0x29 | 0x2A | 0x1B5) | (0x0C40, 0x39 | 0x3A) => 0x68,
        (0x0B40, 0xA0 | 0xAB | 0xAC | 0x477) => 0x1020,
        (0x0B40, 0x1B6 | 0x1B7) => 0x1022,
        (0x0B40, 0x183 | 0x1E0) | (0x0F40, 0x18 | 0x108 | 0x27E) => 0x1028,
        (0x0B40, 0xC9) | (0x0F40, 0x51) => 0x1060,
        (0x0C40, 0x1B) => 0x420,
        (0x0C40, 0x00 | 0x0D | 0x0E | 0x10 | 0x16 | 0x1A | 0x26..=0x28 | 0x38 | 0x2D9) => 0x20,
        (0x0C40, 0x0B | 0x0C | 0x15 | 0x2F..=0x31) => 0x30,
        (0x0C40, 0x06 | 0x07 | 0x12 | 0x47) => 0x38,
        (0x0D40, 0x07 | 0x09 | 0x1C | 0x1D) | (0x0F40, 0x00 | 0x1D) | (0x0E40, 0x00) | (0x1640, 0x01 | 0x0D | 0x13) => 0x20,
        (0x0C40, 0x2D8) | (0x0D40, 0x1B) | (0x0F40, 0x27C) | (0x0E40, 0x15) | (0x1640, 0x00) => 0x1020,
        (0x1640, 0x0B | 0x15) => 0x1028,
        _ => 0x28,
    }
}

/// The number Project gives a field in the variable data. The others are given the next free one:
/// Project counts them in the order of its own list, and starts again after 255.
fn number(field: u32) -> Option<u32> {
    Some(match (field >> 16, field & 0xFFFF) {
        (0x0B40, 0x0E) => 0x0D,
        (0x0B40, 0x10) => 0x0E,
        (0x0C40, n @ 0x01..=0x03) => n,
        (0x0C40, 0x12B) => 8,
        (0x0D40, 0x08) | (0x1640, 0x08) => 1,
        (0x0D40, 0x01) | (0x1640, 0x17) => 2,
        (0x1640, 0x16) => 3,
        // The values chosen for the outline codes.
        (0x0B40, n @ 0x1A1..=0x1B3) => 0x98 + (n - 0x1A1) / 2,
        (0x0C40, n @ 0x117..=0x129) => 0x84 + (n - 0x117) / 2,
        _ => return None,
    })
}

/// How a list describes a field in the variable data: its kind (text or a block, 4; a plain value, 6;
/// a calendar's times, 0), its attributes and its kind of value.
fn variable(field: u32) -> [u32; 3] {
    const TEXT: u32 = 0x0200_0008;
    const BLOCK: u32 = 0x1D;
    let value = |attributes: u32, kind: Kind| [6, attributes, kind as u32];
    let saved_budget = |part: u32, cost: u32| match part {
        0 => value(0x90E8, Amount),
        1 => value(cost, Amount),
        _ => [4, 0x90CA, BLOCK],
    };
    let n = field & 0xFFFF;
    match (field >> 16, n) {
        (0x0B40, 0x0E) => return [4, 0xC8, TEXT],
        (0x0B40, 0x0F) | (0x0C40, 0x14) | (0x0F40, 0x47) => return [4, 0xCA, BLOCK],
        (0x0B40, 0xD7) | (0x0C40, 0x3D..=0x41 | 0x88 | 0x114) | (0x0F40, 0x31 | 0x32 | 0x90 | 0x28C) | (0x1640, 0x16) => return [4, 0x10CA, BLOCK],
        (0x0B40, 0x478) => return value(0xE0, Guid),
        (0x0B40, 0x45F | 0x462) => return value(0x80EA, Short),
        (0x0C40, 0x12B) => return [4, 0x8A, TEXT],
        (0x0C40, 0x2BB) => return value(0x80A8, Short),
        (0x0B40, 0xA4 | 0xA5 | 0xA8..=0xAA) => return value(0xE2, Amount),
        (0x0B40, 0x563 | 0x564) => return value(0x10E8, Date),
        (0x0F40, 0x299) => return value(0xE2, Guid),
        (0x0F40, 0x09 | 0x0D | 0x0E) => return value(0xEA, Amount),
        (0x0F40, 0x1E | 0x1F) => return value(0xE2, Amount),
        (0x0F40, 0x92 | 0x93 | 0x127 | 0x128) => return value(0xE8, Date),
        (0x0B40, 0xF2 | 0x1CA) => return value(0x10E0, Long),
        (0x0B40, 0x188 | 0x189) => return value(0x10E0, Date),
        // Of an inserted project: 12 and 24 bytes.
        (0x0B40, 0x7C) => return [6, 0x10A0, 0x000C_001D],
        (0x0B40, 0x175) => return [6, 0x10A8, 0x0018_001D],
        (0x0B40, 0xF4 | 0xFF) => return value(0x10EA, Long),
        (0x0B40, 0x493 | 0x494) | (0x0C40, 0x2F1) | (0x0F40, 0x29D | 0x29E) => return value(0x90A8, Amount),
        (0x0C40, 0x2F2) => return value(0x90B8, Amount),
        // Budgets as baselines saved them: work, cost, and each by day.
        (0x0B40, 0x498..=0x4E1) if (n - 0x498) % 7 < 4 => return saved_budget((n - 0x498) % 7, 0x90E8),
        (0x0C40, 0x2F4..=0x31F) => return saved_budget((n - 0x2F4) % 4, 0x90F8),
        (0x0F40, 0x2A1..=0x2CC) => return saved_budget((n - 0x2A1) % 4, 0x90F8),
        (0x0F40, _) => return value(0xE8, Amount),
        (0x0D40, 0x08) => return [0, 0x104A, BLOCK],
        (0x1640, 0x17) => return value(0x10A8, Number),
        _ => {}
    }
    if field >> 16 == 0x0B40 {
        let set = (0..=10).find_map(|b| Some((b, super::xml_out::baseline_fields(b).iter().position(|f| *f == n)?)));
        if let Some((b, which)) = set {
            return value(if b == 0 { 0xE8 } else { 0x80E8 }, [Date, Date, Amount, Amount, Long, Short].get(which).copied().unwrap_or(Long));
        }
    }
    let kind = |id: u32| crate::custom::field_of(i64::from(id)).map(|(_, f)| f.kind());
    match kind(field) {
        Some(FieldKind::Date | FieldKind::Start | FieldKind::Finish) => value(0xEA, Date),
        Some(FieldKind::Number) => value(0xEA, Number),
        Some(FieldKind::Cost) => value(0xEA, Amount),
        Some(FieldKind::Duration) => value(0xEA, Long),
        // The value chosen for an outline code, beside the code's own field.
        None if field.checked_sub(1).and_then(kind) == Some(FieldKind::OutlineCode) => [4, 0x20CA, BLOCK],
        _ => [4, 0xCA, TEXT],
    }
}

/// The fields a table's variable data has, from its index.
fn used(index: &[u8]) -> BTreeSet<u32> {
    index.get(24..).unwrap_or_default().as_chunks::<12>().0.iter().filter_map(|i| i.last_chunk()).map(|b| u32::from_le_bytes(*b)).collect()
}

/// Every table's counts and field lists, for the project's property list, from the streams made.
pub(super) fn entries(streams: &[(String, Vec<u8>)]) -> Vec<Entry> {
    let stream = |name: &str, part: &str| streams.iter().find(|(n, _)| *n == format!("   114/{name}/{part}")).map_or(&[][..], |(_, b)| b.as_slice());
    let mut out = vec![count(0x3540_0016, 14)];
    let coded = has_codes(streams);
    for l in LAYOUTS.iter().chain(coded.then_some(&CODES)) {
        let Some(List(list)) = List::of(l.name, &used(stream(l.name, "VarMeta"))) else { continue };
        let records = stream(l.name, "FixedMeta").get(8..12).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
        out.extend(counts(l.table, usize::try_from(records).unwrap_or(0), stream(l.name, "Var2Data").len()));
        let size = |r: &[(u32, Kind)]| r.iter().map(|(_, k)| k.size() as usize).sum();
        let [first, second] = list.map(|half| half.iter().flat_map(|(row, _)| u32s(row)).collect::<Vec<u8>>());
        let all = [first.clone(), second].concat();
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

/// Puts the flags of a table read from a file at the places the format's description gives, which
/// are where Project's own list has them: a file says in its list where they are.
pub(super) fn place_flags(name: &str, props: &HashMap<u32, Vec<u8>>, rows: &mut [super::bin::Row]) {
    let Some(l) = layout(name) else { return };
    let word = |row: &[u8], at: usize| row.get(at..).and_then(|b| b.first_chunk()).map(|b| u32::from_le_bytes(*b)).unwrap_or(0);
    let list = |key: u32| props.get(&(key | l.list)).map_or(&[][..], Vec::as_slice).as_chunks::<28>().0;
    let (first, all) = (list(0x0300_0000).len(), list(0x0002_0000));
    if !all.iter().any(|row| matches!(word(row, 8), IF | UNLESS | CUSTOM)) {
        return;
    }
    let place: HashMap<u32, usize> = all.iter().enumerate().map(|(i, row)| (word(row, 12), i)).collect();
    let at = |f: &Flag| place.get(&(l.prefix | f.field)).copied();
    let flags: Vec<(&Flag, Option<usize>)> = l.flags.iter().map(|f| (f, at(f))).collect();
    for r in rows {
        let is = |i: Option<usize>| {
            i.is_some_and(|i| {
                let (item, i) = if i < first { (&r.meta, i) } else { (&r.meta2, i - first) };
                super::bin::bit(item, 8 + i / 8, (i % 8) as u8)
            })
        };
        let mut placed = [r.meta.clone(), r.meta2.clone()].map(|mut m| {
            m.truncate(8);
            m.resize(FLAG_BYTES, 0);
            m
        });
        for (f, i) in &flags {
            let (half, byte, bit) = match f.when {
                First(byte, bit) => (0, byte, bit),
                Second(byte, bit) => (1, byte, bit),
                Always | Empty | Never => continue,
            };
            if is(*i)
                && let Some(b) = placed.get_mut(half).and_then(|m| m.get_mut(byte))
            {
                *b |= 1 << bit;
            }
        }
        [r.meta, r.meta2] = placed;
    }
}
/// Past the last byte the format's description has a flag in.
pub(super) const FLAG_BYTES: usize = 0x32;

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

    /// Microsoft Project closes when a plan links to a file whose lists leave out its yes-or-no
    /// fields of these three tables.
    #[test]
    fn the_lists_have_the_flags_a_linked_plan_needs() {
        let task = &[0x1C5, 0x50D, 0x534, 0x58B, 0x590, 0x591, 0x592, 0x597, 0x598, 0x59C, 0x5A3][..];
        for (name, prefix, fields) in [
            ("TBkndTask", 0x0B40_0000, task),
            ("TBkndRsc", 0x0C40_0000, &[0x2B3, 0x2E0, 0x36D, 0x371, 0x372]),
            ("TBkndAssn", 0x0F40_0000, &[0x28B, 0x2D5, 0x2D6, 0x302, 0x303]),
        ] {
            let list = List::of(name, &BTreeSet::new()).unwrap();
            for field in fields {
                assert_eq!(list.0[1].iter().chain(&list.0[0]).filter(|(row, _)| row[3] == prefix | field).count(), 1, "{name} {field:x}");
            }
        }
        // No field twice.
        for l in &LAYOUTS {
            let fields: Vec<u32> = List::of(l.name, &BTreeSet::new()).unwrap().0.iter().flatten().map(|(row, _)| row[3]).collect();
            assert_eq!(fields.iter().collect::<BTreeSet<_>>().len(), fields.len(), "{}", l.name);
        }
    }

    #[test]
    fn the_document_type_is_well_formed() {
        assert_eq!(document_type([0; 16]).len(), 115);
    }
}
