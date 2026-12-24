//! A zip file of parts stored as they are, by PKWARE's published APPNOTE: all an `.xlsx` needs.
//! lean: not compressed, so a workbook is several times larger than it could be; deflate when size
//! matters.

use std::collections::HashMap;

use crate::{ImportError, MAX_IMPORT_BYTES};

/// CRC-32 (IEEE 802.3), a bit at a time through a table made on the way.
fn crc32(bytes: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in (0u32..).zip(table.iter_mut()) {
        *slot = (0..8).fold(i, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 });
    }
    !bytes.iter().fold(!0u32, |c, b| {
        let at = usize::from((c as u8) ^ *b);
        table.get(at).copied().unwrap_or(0) ^ (c >> 8)
    })
}

/// The parts as one zip file, or `None` when they are too large for one (4 GB). Every part is
/// dated 1980-01-01, the format's first day, so the same parts give the same bytes.
pub(crate) fn stored(parts: &[(&str, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(parts.iter().map(|p| p.1.len().saturating_add(200)).sum());
    let mut directory: Vec<u8> = Vec::new();
    for (name, bytes) in parts {
        let at = u32::try_from(out.len()).ok()?;
        let (size, name_len) = (u32::try_from(bytes.len()).ok()?, u16::try_from(name.len()).ok()?);
        // Version 2.0, no flags, stored, midnight, 1980-01-01.
        let mut common: Vec<u8> = Vec::new();
        for n in [20u16, 0, 0, 0, 0x0021] {
            common.extend(n.to_le_bytes());
        }
        for n in [crc32(bytes), size, size] {
            common.extend(n.to_le_bytes());
        }
        common.extend(name_len.to_le_bytes());
        common.extend(0u16.to_le_bytes());
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(bytes);
        directory.extend(b"PK\x01\x02");
        directory.extend(20u16.to_le_bytes());
        directory.extend(&common);
        // No comment, first disk, no attributes.
        directory.extend([0u8; 10]);
        directory.extend(at.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let (start, size, count) = (u32::try_from(out.len()).ok()?, u32::try_from(directory.len()).ok()?, u16::try_from(parts.len()).ok()?);
    out.extend(directory);
    out.extend(b"PK\x05\x06");
    out.extend([0u8; 4]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0u8; 2]);
    Some(out)
}

/// A part's place in a zip file.
struct Entry {
    deflated: bool,
    crc: u32,
    /// Its size as it is in the file.
    size: usize,
    at: usize,
}

/// A zip file being read, its parts stored or deflated.
/// lean: no zip64, which only a file past 4 GB or 65,535 parts needs.
pub(crate) struct Zip<'a> {
    bytes: &'a [u8],
    /// By name, in lower case: names that differ only in case are one part.
    parts: HashMap<String, Entry>,
    /// Bytes the parts may still unpack to: a small file can't fill the memory.
    left: usize,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(*b.get(at..)?.first_chunk()?).into())
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*b.get(at..)?.first_chunk()?))
}

impl<'a> Zip<'a> {
    /// None when it isn't one, is damaged or has a password.
    pub(crate) fn open(bytes: &'a [u8]) -> Option<Zip<'a>> {
        // The end record, before a comment of at most 65,535 bytes.
        let from = bytes.len().saturating_sub(22 + 65_535);
        let end = from.checked_add(bytes.get(from..)?.windows(4).rposition(|w| w == b"PK\x05\x06")?)?;
        let mut at = usize::try_from(u32_at(bytes, end.checked_add(16)?)?).ok()?;
        let mut parts = HashMap::new();
        for _ in 0..u16_at(bytes, end.checked_add(10)?)? {
            let e = bytes.get(at..)?;
            if !e.starts_with(b"PK\x01\x02") || u16_at(e, 8)? & 1 == 1 {
                return None;
            }
            let (name, extra, comment) = (u16_at(e, 28)?, u16_at(e, 30)?, u16_at(e, 32)?);
            let text = String::from_utf8_lossy(e.get(46..46 + name)?).replace('\\', "/").to_lowercase();
            let deflated = match u16_at(e, 10)? {
                0 => false,
                8 => true,
                _ => return None,
            };
            let (size, start) = (usize::try_from(u32_at(e, 20)?).ok()?, usize::try_from(u32_at(e, 42)?).ok()?);
            parts.insert(text, Entry { deflated, crc: u32_at(e, 16)?, size, at: start });
            at = at.checked_add(46 + name + extra + comment)?;
        }
        Some(Zip { bytes, parts, left: MAX_IMPORT_BYTES })
    }

    /// The text of the part of this name, if there is one.
    pub(crate) fn part(&mut self, name: &str) -> Result<Option<String>, ImportError> {
        let Some(e) = self.parts.get(&name.to_lowercase()) else { return Ok(None) };
        let data = || {
            let head = self.bytes.get(e.at..)?;
            let from = head.starts_with(b"PK\x03\x04").then_some(30 + u16_at(head, 26)? + u16_at(head, 28)?)?;
            head.get(from..from.checked_add(e.size)?)
        };
        let data = data().ok_or(ImportError::Workbook)?;
        let out = if e.deflated {
            miniz_oxide::inflate::decompress_to_vec_with_limit(data, self.left).map_err(|e| match e.status {
                miniz_oxide::inflate::TINFLStatus::HasMoreOutput => ImportError::TooLarge,
                _ => ImportError::Workbook,
            })?
        } else {
            data.to_vec()
        };
        self.left = self.left.checked_sub(out.len()).ok_or(ImportError::TooLarge)?;
        if crc32(&out) != e.crc {
            return Err(ImportError::Workbook);
        }
        Ok(Some(crate::xml::text_of(&out)?.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_stored_or_deflated_is_read_back() {
        let mut bytes = stored(&[("a.xml", b"one".to_vec()), ("B/c.xml", b"two".to_vec())]).unwrap();
        let mut z = Zip::open(&bytes).unwrap();
        assert_eq!((z.part("A.xml").unwrap().as_deref(), z.part("b/C.xml").unwrap().as_deref()), (Some("one"), Some("two")));
        assert_eq!(z.part("c.xml").unwrap(), None);
        z.left = 2;
        assert_eq!(z.part("a.xml"), Err(ImportError::TooLarge));
        // A changed byte is noticed.
        *bytes.iter_mut().find(|b| **b == b'o').unwrap() = b'x';
        assert_eq!(Zip::open(&bytes).unwrap().part("a.xml"), Err(ImportError::Workbook));

        // A megabyte of blanks, packed small: read whole, or refused where there is no room for it.
        let blanks = vec![b' '; 1 << 20];
        let packed = miniz_oxide::deflate::compress_to_vec(&blanks, 6);
        let mut bytes = stored(&[("a", packed)]).unwrap();
        let directory = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[directory + 10] = 8;
        bytes[directory + 16..directory + 20].copy_from_slice(&crc32(&blanks).to_le_bytes());
        let mut z = Zip::open(&bytes).unwrap();
        assert_eq!(z.part("a").unwrap().unwrap().len(), 1 << 20);
        z.left = 1000;
        assert_eq!(z.part("a"), Err(ImportError::TooLarge));
    }

    #[test]
    fn the_checksum_is_the_published_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }
}
