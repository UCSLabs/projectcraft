//! A zip file of parts stored as they are, by PKWARE's published APPNOTE: all an `.xlsx` needs.
//! lean: not compressed, so a workbook is several times larger than it could be; deflate when size
//! matters.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checksum_is_the_published_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }
}
