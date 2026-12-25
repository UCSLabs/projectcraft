//! The part of a Microsoft Project XML file that is ProjectCraft's own: a processing instruction
//! after the root element, holding the whole plan as ProjectCraft's own file does, so that a plan
//! kept as XML loses nothing. Other programs skip it. It counts only while the rest of the file is
//! as ProjectCraft wrote it: one changed since is read for what it says now.

use crate::MAX_IMPORT_BYTES;

const OPENS: &str = "<?projectcraft ";
const CLOSES: &str = "?>";

/// What a file has of ProjectCraft's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnPart<'a> {
    None,
    /// It has some, and was changed by another program since.
    Changed,
    /// The plan, as JSON.
    Kept(&'a str),
}

/// Tells a changed file from an unchanged one; it proves nothing about who wrote it (FNV-1a).
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// `xml` with the plan's own `json` after it; none when that is more than ProjectCraft reads.
pub fn with_own_part(mut xml: String, json: &str) -> Option<String> {
    if !xml.ends_with('\n') {
        xml.push('\n');
    }
    let hash = hash(&xml);
    // Inside JSON's strings only, where an escape says the same.
    let json = json.replace(CLOSES, "?\\u003e").replace('\u{fffe}', "\\ufffe").replace('\u{ffff}', "\\uffff");
    xml.push_str(&format!("{OPENS}{hash:016x} {json}{CLOSES}\n"));
    (xml.len() <= MAX_IMPORT_BYTES).then_some(xml)
}

/// ProjectCraft's own part of the file `bytes`.
pub fn own_part(bytes: &[u8]) -> OwnPart<'_> {
    // The first: no text of the XML before it can hold a `<`.
    let Some((xml, rest)) = std::str::from_utf8(bytes).ok().and_then(|t| t.find(OPENS).and_then(|at| t.split_at_checked(at))) else {
        return OwnPart::None;
    };
    let part = rest.strip_prefix(OPENS).and_then(|r| r.trim_end().strip_suffix(CLOSES)).and_then(|r| r.split_once(' '));
    match part {
        Some((was, json)) if !json.contains(CLOSES) && u64::from_str_radix(was, 16) == Ok(hash(xml)) => OwnPart::Kept(json),
        _ => OwnPart::Changed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_read_back_until_the_file_is_changed() {
        let json = "{\"name\":\"a ?> b <?projectcraft 0 {}?> \u{ffff}\"}";
        let file = with_own_part("<Project>\n</Project>".into(), json).unwrap();
        let OwnPart::Kept(back) = own_part(file.as_bytes()) else { panic!("{file}") };
        let value = |t: &str| serde_json::from_str::<serde_json::Value>(t).unwrap();
        assert_eq!(value(back), value(json));
        for changed in [file.replace("<Project>", "<Project >"), file.replace('\n', "\r\n"), format!("{file}<!-- -->"), file.replace(CLOSES, "")] {
            assert_eq!(own_part(changed.as_bytes()), OwnPart::Changed, "{changed}");
        }
        assert_eq!(own_part(b"<Project/>"), OwnPart::None);
        assert_eq!(own_part(b"\xff<?projectcraft "), OwnPart::None);
        assert_eq!(own_part(OPENS.as_bytes()), OwnPart::Changed);
    }
}
