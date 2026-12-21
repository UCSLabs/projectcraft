//! Writes a Compound File Binary container, version 3, by Microsoft's published [MS-CFB]: 512-byte
//! sectors, streams under 4,096 bytes in the mini stream. Deterministic: no times are written.
//! (The `cfb` crate reads them; it stamps the clock into what it writes.)

const SECTOR: usize = 512;
const MINI: usize = 64;
const CUTOFF: usize = 4096;
const END: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;
const FAT: u32 = 0xFFFF_FFFD;
const DIFAT: u32 = 0xFFFF_FFFC;
/// FAT sectors the header lists itself; the rest go in DIFAT sectors of 127 each.
const IN_HEADER: usize = 109;

struct Entry {
    name: String,
    kind: u8,
    data: Vec<u8>,
    children: Vec<usize>,
    left: u32,
    right: u32,
    child: u32,
    red: bool,
    start: u32,
}

impl Entry {
    fn new(name: &str, kind: u8, data: Vec<u8>) -> Entry {
        Entry { name: name.into(), kind, data, children: Vec::new(), left: FREE, right: FREE, child: FREE, red: false, start: END }
    }
}

fn id(i: usize) -> u32 {
    u32::try_from(i).unwrap_or(FREE)
}

/// Siblings sort by the length of their name, then by its upper case.
fn order(name: &str) -> (usize, Vec<u16>) {
    let upper: Vec<u16> = name.to_uppercase().encode_utf16().collect();
    (name.encode_utf16().count(), upper)
}

/// Links sorted siblings into a balanced tree: black, but for a last level that isn't full.
fn tree(entries: &mut [Entry], sorted: &[usize], depth: u32, black: u32) -> u32 {
    let mid = sorted.len() / 2;
    let Some(&i) = sorted.get(mid) else { return FREE };
    let left = tree(entries, sorted.get(..mid).unwrap_or_default(), depth + 1, black);
    let right = tree(entries, sorted.get(mid + 1..).unwrap_or_default(), depth + 1, black);
    if let Some(e) = entries.get_mut(i) {
        (e.left, e.right, e.red) = (left, right, depth >= black);
    }
    id(i)
}

/// `bytes` padded to whole sectors.
fn sectors(mut bytes: Vec<u8>, size: usize, fill: u8) -> Vec<u8> {
    bytes.resize(bytes.len().next_multiple_of(size), fill);
    bytes
}

/// Appends a chain of `n` sectors from `first` to an allocation table.
fn chain(table: &mut Vec<u32>, n: usize) -> u32 {
    if n == 0 {
        return END;
    }
    let first = table.len();
    table.extend((1..n).map(|k| id(first + k)));
    table.push(END);
    id(first)
}

fn bytes_of(table: &[u32]) -> Vec<u8> {
    table.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A container of `streams` by path (`storage/stream`), with `empty` storages and the root's class ID.
pub(super) fn write(class: [u8; 16], streams: Vec<(String, Vec<u8>)>, empty: &[&str]) -> Vec<u8> {
    let mut entries = vec![Entry::new("Root Entry", 5, Vec::new())];
    let all = streams.into_iter().map(|(p, d)| (p, Some(d))).chain(empty.iter().map(|p| ((*p).to_string(), None)));
    for (path, data) in all {
        let (dirs, leaf) = match (&data, path.rsplit_once('/')) {
            (Some(_), Some((dirs, leaf))) => (dirs, Some(leaf)),
            (Some(_), None) => ("", Some(path.as_str())),
            (None, _) => (path.as_str(), None),
        };
        let mut at = 0;
        for part in dirs.split('/').filter(|p| !p.is_empty()) {
            let found = entries.get(at).and_then(|e| e.children.iter().copied().find(|&c| entries.get(c).is_some_and(|e| e.name == part)));
            at = found.unwrap_or_else(|| add(&mut entries, at, Entry::new(part, 1, Vec::new())));
        }
        if let (Some(leaf), Some(d)) = (leaf, data) {
            add(&mut entries, at, Entry::new(leaf, 2, d));
        }
    }
    for i in 0..entries.len() {
        let mut kids = entries.get(i).map(|e| e.children.clone()).unwrap_or_default();
        kids.sort_by_cached_key(|&k| entries.get(k).map(|e| order(&e.name)));
        // Levels that are full: the tree's black height.
        let black = (kids.len() + 1).ilog2();
        let child = tree(&mut entries, &kids, 0, black);
        if let Some(e) = entries.get_mut(i) {
            e.child = child;
        }
    }

    let (mut fat, mut minifat): (Vec<u32>, Vec<u32>) = (Vec::new(), Vec::new());
    let (mut body, mut mini): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    for e in entries.iter_mut().filter(|e| e.kind == 2) {
        let data = std::mem::take(&mut e.data);
        let (table, out, size) = if data.len() < CUTOFF { (&mut minifat, &mut mini, MINI) } else { (&mut fat, &mut body, SECTOR) };
        e.start = chain(table, data.len().div_ceil(size));
        out.extend(sectors(data.clone(), size, 0));
        e.data = data;
    }
    let mini_start = chain(&mut fat, mini.len().div_ceil(SECTOR));
    if let Some(root) = entries.first_mut() {
        root.start = mini_start;
        root.data = mini.clone();
    }
    body.extend(sectors(mini, SECTOR, 0));
    let minifat_bytes = sectors(bytes_of(&minifat), SECTOR, 0xFF);
    let minifat_sectors = minifat_bytes.len() / SECTOR;
    let minifat_start = chain(&mut fat, minifat_sectors);
    body.extend(minifat_bytes);

    let mut dir = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let mut b = vec![0u8; 128];
        let name: Vec<u8> = e.name.encode_utf16().take(31).flat_map(u16::to_le_bytes).collect();
        let mut put = |at: usize, v: &[u8]| b.iter_mut().skip(at).zip(v).for_each(|(b, v)| *b = *v);
        put(0, &name);
        put(64, &u16::try_from(name.len() + 2).unwrap_or(64).to_le_bytes());
        put(66, &[e.kind, u8::from(!e.red)]);
        put(68, &bytes_of(&[e.left, e.right, e.child]));
        if i == 0 {
            put(80, &class);
        }
        put(116, &(if e.kind == 1 { 0 } else { e.start }).to_le_bytes());
        put(120, &u32::try_from(e.data.len()).unwrap_or(0).to_le_bytes());
        dir.extend(b);
    }
    // Unused entries name no siblings and no child.
    while !dir.len().is_multiple_of(SECTOR) {
        dir.extend([[0u8; 68].as_slice(), &[0xFF; 12], &[0; 48]].concat());
    }
    let dir_start = chain(&mut fat, dir.len() / SECTOR);
    body.extend(dir);

    let used = fat.len();
    let (mut fats, mut difats) = (0usize, 0usize);
    while fats * (SECTOR / 4) < used + fats + difats {
        fats += 1;
        difats = fats.saturating_sub(IN_HEADER).div_ceil(127);
    }
    fat.extend(std::iter::repeat_n(FAT, fats));
    fat.extend(std::iter::repeat_n(DIFAT, difats));
    body.extend(sectors(bytes_of(&fat), SECTOR, 0xFF));
    let places: Vec<u32> = (used..used + fats).map(id).collect();
    let first_difat = used + fats;
    let more = places.get(IN_HEADER..).unwrap_or_default();
    for (k, part) in more.chunks(127).enumerate() {
        let mut sector = part.to_vec();
        sector.resize(127, FREE);
        sector.push(if k + 1 < difats { id(first_difat + k + 1) } else { END });
        body.extend(bytes_of(&sector));
    }

    let mut head = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    head.extend([0u8; 16]);
    // Minor and major version, byte order, sector and mini sector sizes (powers of two).
    head.extend([0x3Eu16, 3, 0xFFFE, 9, 6].iter().flat_map(|v| v.to_le_bytes()));
    head.extend([0u8; 6]);
    let cutoff = 4096;
    head.extend(bytes_of(&[
        0,
        id(fats),
        dir_start,
        0,
        cutoff,
        minifat_start,
        id(minifat_sectors),
        if difats > 0 { id(first_difat) } else { END },
        id(difats),
    ]));
    let mut listed: Vec<u32> = places.into_iter().take(IN_HEADER).collect();
    listed.resize(IN_HEADER, FREE);
    head.extend(bytes_of(&listed));
    head.extend(body);
    head
}

fn add(entries: &mut Vec<Entry>, parent: usize, e: Entry) -> usize {
    let i = entries.len();
    entries.push(e);
    if let Some(p) = entries.get_mut(parent) {
        p.children.push(i);
    }
    i
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::*;

    /// Small, large, empty and exactly-at-the-cutoff streams, past the header's FAT list, read
    /// back by an independent reader that checks the tree and the chains.
    #[test]
    fn containers_read_back_strictly() {
        let big = 8_000_000;
        let sizes = [0, 1, 64, 4095, 4096, 4097, 70_000, big];
        let streams: Vec<(String, Vec<u8>)> = sizes
            .iter()
            .enumerate()
            .map(|(i, &n)| (format!("   114/Table{}/Stream{i}", i % 3), (0..n).map(|b| (b % 251) as u8).collect()))
            .chain([("Props14".to_string(), vec![1, 2, 3])])
            .collect();
        let file = write([7; 16], streams.clone(), &["   214"]);
        assert_eq!(file, write([7; 16], streams.clone(), &["   214"]));
        let mut cf = cfb::CompoundFile::open_strict(Cursor::new(&file)).unwrap();
        assert!(cf.is_storage("/   214"));
        assert_eq!(cf.root_entry().clsid().to_bytes_le(), [7; 16]);
        for (path, data) in streams {
            let mut back = Vec::new();
            cf.open_stream(format!("/{path}")).unwrap().read_to_end(&mut back).unwrap();
            assert!(back == data, "{path}");
        }
    }
}
