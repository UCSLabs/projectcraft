//! The binary layer of an `.mpp` file: primitive values and the tables every `TBknd*` storage
//! holds (fixed records with their flag blocks, a second fixed record, variable fields), and
//! property lists. Every read is bounds-checked: a short or damaged stream gives `None` or an
//! empty table, never a panic.

use std::collections::HashMap;

/// The magic number every Meta stream starts with.
const MAGIC: u32 = 0xFADF_ADBA;
/// Longest fixed record kept; the longest real one is under 300 bytes. Offsets may overlap in a
/// hostile file, so without this a small one could copy gigabytes.
const MAX_RECORD: usize = 4096;
/// Most records, var fields or property entries read from one stream.
pub(crate) const MAX_ITEMS: usize = 1_000_000;

pub(crate) fn u8_at(b: &[u8], at: usize) -> Option<u8> {
    b.get(at).copied()
}

pub(crate) fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

pub(crate) fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    u32_at(b, at).map(|v| v as i32)
}

pub(crate) fn f64_at(b: &[u8], at: usize) -> Option<f64> {
    let s = b.get(at..at.checked_add(8)?)?;
    let mut a = [0u8; 8];
    a.copy_from_slice(s);
    let v = f64::from_le_bytes(a);
    v.is_finite().then_some(v)
}

pub(crate) fn bit(b: &[u8], at: usize, n: u8) -> bool {
    b.get(at).is_some_and(|v| v & (1 << (n & 7)) != 0)
}

/// UTF-16LE up to the first NUL or the end.
pub(crate) fn utf16(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// A date-time: tenths of a minute since midnight, then the day number (day 1 = 1984-01-01).
/// `FFFFFFFF` (and day 0) is NA.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Stamp {
    pub day: u16,
    /// Tenths of a minute since midnight.
    pub time: u16,
}

pub(crate) fn stamp_at(b: &[u8], at: usize) -> Option<Stamp> {
    let time = u16_at(b, at)?;
    let day = u16_at(b, at.checked_add(2)?)?;
    (day != 0 && day != 0xFFFF && time <= 14_400).then_some(Stamp { day, time })
}

/// A rate-table or availability date: tenths of a minute since 1983-12-31 00:00; 0 is none.
pub(crate) fn stamp32(v: u32) -> Option<Stamp> {
    if v == 0 || v == u32::MAX {
        return None;
    }
    let day = u16::try_from(v / 14_400).ok()?;
    let time = u16::try_from(v % 14_400).ok()?;
    (day != 0).then_some(Stamp { day, time })
}

/// Year, month, day of a day number (day 1 = 1984-01-01).
pub(crate) fn civil(day: u16) -> (i64, u32, u32) {
    // Days since 1970-01-01, then Howard Hinnant's civil-from-days.
    let z = i64::from(day) + 5112 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

impl Stamp {
    /// As Project XML writes it: `2027-01-04T08:00:00`.
    pub fn iso(self) -> String {
        // 24:00 is the next day's midnight.
        let (day, seconds) = if self.time >= 14_400 { (self.day.saturating_add(1), 0) } else { (self.day, u32::from(self.time) * 6) };
        let (y, m, d) = civil(day);
        format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", seconds / 3600, (seconds / 60) % 60, seconds % 60)
    }

    /// The day alone, at a given time of day (`HH:MM:SS`).
    pub fn date_at(self, time: &str) -> String {
        let (y, m, d) = civil(self.day);
        format!("{y:04}-{m:02}-{d:02}T{time}")
    }
}

/// Seconds as Project XML's duration, `PT40H0M0S`; negative with a leading `-`.
pub(crate) fn pt_seconds(seconds: i64) -> String {
    let sign = if seconds < 0 { "-" } else { "" };
    let s = seconds.unsigned_abs();
    format!("{sign}PT{}H{}M{}S", s / 3600, (s / 60) % 60, s % 60)
}

/// Tenths of a minute as a Project XML duration.
pub(crate) fn pt_tenths(tenths: i64) -> String {
    pt_seconds(tenths.saturating_mul(6))
}

/// Work in thousandths of a minute as a Project XML duration, to the second.
pub(crate) fn pt_work(thousandths: f64) -> String {
    let seconds = (thousandths * 0.06).round();
    pt_seconds(if seconds.abs() < 9.0e15 { seconds as i64 } else { 0 })
}

/// One `TBknd*` table: fixed records with their flag blocks, the second fixed records, and the
/// variable fields by entity UID and field ID.
#[derive(Debug, Default)]
pub(crate) struct Table {
    /// Each FixedMeta item with its record, in index order.
    pub rows: Vec<Row>,
    pub var: HashMap<(u32, u32), Vec<u8>>,
    /// The table's own property list (custom field definitions).
    pub props: HashMap<u32, Vec<u8>>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Row {
    /// The FixedMeta item (flags block A from +8).
    pub meta: Vec<u8>,
    pub fixed: Vec<u8>,
    /// The Fixed2Meta item (flags block B from +8), when there is one.
    pub meta2: Vec<u8>,
    pub fixed2: Vec<u8>,
}

impl Row {
    /// A deleted row: its Fixed2 record exists and is all zeros.
    pub fn deleted(&self) -> bool {
        !self.fixed2.is_empty() && self.fixed2.iter().all(|&b| b == 0)
    }
}

/// The count and items of a Meta stream: `(itemCount, items)` after its 16-byte header.
fn meta_items(meta: &[u8]) -> Option<(usize, usize, &[u8])> {
    if u32_at(meta, 0)? != MAGIC {
        return None;
    }
    let count = usize::try_from(u32_at(meta, 8)?).ok()?.min(MAX_ITEMS);
    let items = meta.get(16..)?;
    if count == 0 {
        return Some((0, 0, items));
    }
    Some((count, items.len() / count, items))
}

impl Table {
    pub fn read(meta: &[u8], data: &[u8], meta2: &[u8], data2: &[u8], var_meta: &[u8], var_data: &[u8]) -> Table {
        let mut t = Table::default();
        if let Some((count, size, items)) = meta_items(meta)
            && size >= 8
        {
            let offsets: Vec<(usize, &[u8])> = items
                .chunks_exact(size)
                .take(count)
                .map(|item| (u32_at(item, 4).and_then(|o| usize::try_from(o).ok()).unwrap_or(usize::MAX), item))
                .collect();
            for (i, &(start, item)) in offsets.iter().enumerate() {
                let end = offsets.get(i + 1).map_or(data.len(), |n| n.0).min(data.len());
                let fixed = data.get(start..end).filter(|r| r.len() <= MAX_RECORD).unwrap_or_default().to_vec();
                t.rows.push(Row { meta: item.to_vec(), fixed, ..Row::default() });
            }
        }
        if let Some((count, size, items)) = meta_items(meta2)
            && count > 0
        {
            let rec = data2.len() / count;
            let rec = if rec <= MAX_RECORD { rec } else { 0 };
            for (i, row) in t.rows.iter_mut().enumerate().take(count) {
                if size > 0 {
                    row.meta2 = items.get(i * size..(i + 1) * size).unwrap_or_default().to_vec();
                }
                if rec > 0 {
                    row.fixed2 = data2.get(i * rec..(i + 1) * rec).unwrap_or_default().to_vec();
                }
            }
        }
        t.var = var_fields(var_meta, var_data);
        t
    }

    /// The real records: those of exactly `size` bytes that aren't deleted.
    pub fn records(&self, size: usize) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(move |r| r.fixed.len() == size && !r.deleted())
    }

    pub fn var(&self, uid: u32, field: u32) -> Option<&[u8]> {
        self.var.get(&(uid, field)).map(Vec::as_slice)
    }

    pub fn text(&self, uid: u32, field: u32) -> Option<String> {
        self.var(uid, field).map(utf16).filter(|s| !s.is_empty())
    }
}

fn var_fields(meta: &[u8], data: &[u8]) -> HashMap<(u32, u32), Vec<u8>> {
    let mut out = HashMap::new();
    if u32_at(meta, 0) != Some(MAGIC) {
        return out;
    }
    let count = u32_at(meta, 8).and_then(|c| usize::try_from(c).ok()).unwrap_or(0).min(MAX_ITEMS);
    // Project never shares a value between items, so together they fit the stream.
    let mut left = data.len();
    for item in meta.get(24..).unwrap_or_default().as_chunks::<12>().0.iter().take(count) {
        let (Some(uid), Some(offset), Some(field)) = (u32_at(item, 0), u32_at(item, 4), u32_at(item, 8)) else { continue };
        let Ok(offset) = usize::try_from(offset) else { continue };
        let Some(len) = u32_at(data, offset).and_then(|l| usize::try_from(l).ok()) else { continue };
        let Some(start) = offset.checked_add(4) else { continue };
        if let Some(value) = start.checked_add(len).and_then(|end| data.get(start..end)).filter(|v| v.len() <= left) {
            left -= value.len();
            out.insert((uid, field), value.to_vec());
        }
    }
    out
}

/// A property list: key to value bytes.
pub(crate) fn props(b: &[u8]) -> HashMap<u32, Vec<u8>> {
    let mut out = HashMap::new();
    let count = u32_at(b, 12).and_then(|c| usize::try_from(c).ok()).unwrap_or(0).min(MAX_ITEMS);
    let mut at = 16usize;
    for _ in 0..count {
        let (Some(len), Some(key)) = (u32_at(b, at), u32_at(b, at.saturating_add(4))) else { break };
        let Ok(len) = usize::try_from(len) else { break };
        let start = at.saturating_add(12);
        let Some(value) = start.checked_add(len).and_then(|end| b.get(start..end)) else { break };
        out.insert(key, value.to_vec());
        // Values pad to an even length.
        at = start.saturating_add(len).saturating_add(len % 2);
    }
    out
}

/// The texts of a document property set ([MS-OLEPS] 2.21, its first section), by property number.
pub(crate) fn document_properties(b: &[u8], wanted: &[(u32, &'static str)]) -> Vec<(&'static str, String)> {
    let long = |at: usize| u32_at(b, at).and_then(|v| usize::try_from(v).ok());
    let Some(section) = long(44) else { return Vec::new() };
    let at = |offset: usize| section.checked_add(offset);
    let count = at(4).and_then(long).unwrap_or(0).min(MAX_ITEMS);
    let mut out = Vec::new();
    for i in 0..count {
        let entry = at(8 + 8 * i);
        let Some((id, start)) = entry.and_then(|e| Some((u32_at(b, e)?, at(long(e.checked_add(4)?)?)?))) else { break };
        let Some((_, name)) = wanted.iter().find(|(n, _)| *n == id) else { continue };
        let Some(text) = start.checked_add(8).and_then(|from| b.get(from..)) else { continue };
        let length = start.checked_add(4).and_then(long).unwrap_or(0);
        let text = match u32_at(b, start) {
            // lean: read as UTF-8 whatever the code page says; what is shown is only that there is one.
            Some(30) => String::from_utf8_lossy(text.get(..length).unwrap_or_default()).trim_end_matches('\0').to_owned(),
            Some(31) => utf16(text.get(..length.saturating_mul(2)).unwrap_or_default()),
            _ => continue,
        };
        // A name given twice is no reason to grow without end.
        if !text.is_empty() && out.len() < wanted.len() {
            out.push((*name, text));
        }
    }
    out
}

/// The rows of a list blob (rate tables, availability): `rowCount` rows of `stride` bytes from +0x0C.
pub(crate) fn list_rows(b: &[u8], stride: usize) -> Vec<&[u8]> {
    let count = usize::from(u16_at(b, 0).unwrap_or(0));
    b.get(12..).unwrap_or_default().chunks_exact(stride).take(count).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_one_is_1984_01_01() {
        assert_eq!(civil(1), (1984, 1, 1));
        assert_eq!(civil(366), (1984, 12, 31));
        assert_eq!(Stamp { day: 15_710, time: 4800 }.iso(), "2027-01-04T08:00:00");
        assert_eq!(Stamp { day: 15_710, time: 6119 }.iso(), "2027-01-04T10:11:54");
        assert_eq!(stamp_at(&[0xFF; 4], 0), None);
        assert_eq!(stamp32(14_400 * 2 + 600), Some(Stamp { day: 2, time: 600 }));
    }

    #[test]
    fn durations_read_as_project_writes_them() {
        assert_eq!(pt_tenths(24_000), "PT40H0M0S");
        assert_eq!(pt_tenths(-4800), "-PT8H0M0S");
        assert_eq!(pt_work(2_400_000.0), "PT40H0M0S");
    }

    #[test]
    fn short_and_junk_streams_read_as_empty() {
        let t = Table::read(&[0xBA, 0xAD, 0xDF, 0xFA, 0, 0, 0, 0, 255, 255, 255, 255], &[], &[1, 2], &[], &[9; 30], &[1]);
        assert!(t.rows.is_empty() && t.var.is_empty());
        assert!(props(&[0xFF; 40]).is_empty());
        assert!(list_rows(&[5, 0], 20).is_empty());
    }

    /// Records and values whose offsets overlap can't multiply the file's size in memory.
    #[test]
    fn overlapping_offsets_are_not_copied_over_and_over() {
        let data = vec![7u8; 100_000];
        let mut meta: Vec<u8> = [MAGIC, 4, 1000, 100_000].iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut var = [MAGIC, 0, 1000, 0, 0, 100_000].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        let mut var_data = vec![0u8; 100_000];
        var_data[..4].copy_from_slice(&90_000u32.to_le_bytes());
        for i in 0..1000u32 {
            meta.extend([0, if i % 2 == 0 { 0 } else { 100_000 }].iter().flat_map(|v: &u32| v.to_le_bytes()));
            var.extend([i, 0, 1].iter().flat_map(|v: &u32| v.to_le_bytes()));
        }
        let t = Table::read(&meta, &data, &[], &[], &var, &var_data);
        assert!(t.rows.iter().map(|r| r.fixed.len()).sum::<usize>() <= data.len());
        assert!(t.var.values().map(Vec::len).sum::<usize>() <= var_data.len());
    }

    #[test]
    fn document_properties_are_read_and_bounded() {
        // One section at 48: its size, one property (4, the author) 16 bytes into it, as text of 4 bytes.
        let mut b = vec![0u8; 44];
        for v in [48u32, 28, 1, 4, 16, 30, 4] {
            b.extend(v.to_le_bytes());
        }
        b.extend(b"Bob\0");
        assert_eq!(document_properties(&b, &[(4, "Author")]), [("Author", "Bob".to_owned())]);
        assert!(document_properties(&b, &[(3, "Subject")]).is_empty());
        for cut in 0..b.len() {
            document_properties(b.get(..cut).unwrap(), &[(4, "Author")]);
        }
        for at in 44..b.len() {
            let mut junk = b.clone();
            junk[at] = 0xFF;
            document_properties(&junk, &[(4, "Author")]);
        }
    }
}
