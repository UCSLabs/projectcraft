//! The pictures on reports, stored in the plan as the PNG or JPEG files they were. One used twice is
//! kept once: it is known by a number worked out from its bytes, the same in every plan.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{ModelError, ObjectKind, Project, ReportPicture};

/// The most bytes in one picture, and in all of a plan's.
pub const MAX_PICTURE_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_PICTURES_BYTES: usize = 50 * 1024 * 1024;

/// A picture's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub id: String,
    /// Shared between the steps undo keeps.
    #[serde(with = "base64")]
    pub bytes: Arc<[u8]>,
}

/// Whether a file begins as a PNG or a JPEG does.
pub fn is_picture(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
}

fn check(bytes: &[u8]) -> Result<(), ModelError> {
    if !is_picture(bytes) {
        Err(ModelError::Invalid("a picture is a PNG or a JPEG file".into()))
    } else if bytes.len() > MAX_PICTURE_BYTES {
        Err(ModelError::Invalid(format!("a picture is at most {} MB", MAX_PICTURE_BYTES / 1024 / 1024)))
    } else {
        Ok(())
    }
}

/// FNV-1a: to tell pictures apart, not to vouch for them.
fn number(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |n, b| (n ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

impl Project {
    pub fn picture(&self, id: &str) -> Option<&Picture> {
        self.pictures.iter().find(|p| p.id == id)
    }

    /// The pictures on every report.
    pub fn report_pictures(&self) -> impl Iterator<Item = &ReportPicture> {
        self.reports.iter().flat_map(|r| &r.objects).filter_map(|o| if let ObjectKind::Picture(p) = &o.kind { Some(p) } else { None })
    }

    pub fn report_pictures_mut(&mut self) -> impl Iterator<Item = &mut ReportPicture> {
        self.reports.iter_mut().flat_map(|r| &mut r.objects).filter_map(|o| if let ObjectKind::Picture(p) = &mut o.kind { Some(p) } else { None })
    }

    /// Stores a picture, unless it is there; returns what it is known by.
    pub fn add_picture(&mut self, bytes: &[u8]) -> Result<String, ModelError> {
        check(bytes)?;
        if let Some(p) = self.pictures.iter().find(|p| *p.bytes == *bytes) {
            return Ok(p.id.clone());
        }
        let all = self.pictures.iter().fold(bytes.len(), |n, p| n.saturating_add(p.bytes.len()));
        if all > MAX_PICTURES_BYTES {
            return Err(ModelError::Invalid(format!("a plan's pictures are at most {} MB together", MAX_PICTURES_BYTES / 1024 / 1024)));
        }
        let first = number(bytes);
        let taken = |id: &String| self.picture(id).is_some();
        // Another picture of the same number: the next free.
        let mut ids = (0..=u64::try_from(self.pictures.len()).unwrap_or(u64::MAX)).map(|n| format!("{:016x}", first.wrapping_add(n)));
        let id = ids.find(|id| !taken(id)).ok_or_else(|| ModelError::Invalid("the picture can't be told from the others".into()))?;
        self.pictures.push(Picture { id: id.clone(), bytes: bytes.into() });
        Ok(id)
    }

    /// Forgets the pictures no report shows.
    pub fn drop_unused_pictures(&mut self) {
        let used: std::collections::BTreeSet<String> = self.report_pictures().filter_map(|p| p.picture.clone()).collect();
        self.pictures.retain(|p| used.contains(&p.id));
    }

    /// Refuses pictures no command could have stored: for a loaded file. One a report names and the
    /// file doesn't have is let be: the report says so.
    pub(crate) fn check_pictures(&self) -> Result<(), ModelError> {
        let ids: std::collections::BTreeSet<&str> = self.pictures.iter().map(|p| p.id.as_str()).collect();
        let all = self.pictures.iter().fold(0usize, |n, p| n.saturating_add(p.bytes.len()));
        let named = |id: &str| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit());
        if ids.len() != self.pictures.len() || !ids.iter().all(|id| named(id)) || all > MAX_PICTURES_BYTES {
            return Err(ModelError::Invalid("the plan's pictures aren't as ProjectCraft stores them".into()));
        }
        self.pictures.iter().try_for_each(|p| check(&p.bytes))
    }
}

/// Bytes as text, in the plan's file and the release keys (RFC 4648).
pub mod base64 {
    use std::sync::Arc;

    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
        for three in bytes.chunks(3) {
            let at = |i: usize| u32::from(three.get(i).copied().unwrap_or(0));
            let n = at(0) << 16 | at(1) << 8 | at(2);
            for i in 0..4u32 {
                let letter = LETTERS.get((n >> (18 - 6 * i) & 63) as usize).copied().unwrap_or(b'A');
                out.push(if i as usize > three.len() { '=' } else { char::from(letter) });
            }
        }
        out
    }

    pub fn decode(text: &str) -> Option<Vec<u8>> {
        if text.len() % 4 != 0 {
            return None;
        }
        let bare = text.strip_suffix("==").or_else(|| text.strip_suffix('=')).unwrap_or(text);
        let mut out = Vec::with_capacity(bare.len() / 4 * 3 + 2);
        for four in bare.as_bytes().chunks(4) {
            let mut n = 0u32;
            for i in 0..4 {
                let six = match four.get(i) {
                    None => 0,
                    Some(c @ b'A'..=b'Z') => c - b'A',
                    Some(c @ b'a'..=b'z') => c - b'a' + 26,
                    Some(c @ b'0'..=b'9') => c - b'0' + 52,
                    Some(b'+') => 62,
                    Some(b'/') => 63,
                    Some(_) => return None,
                };
                n = n << 6 | u32::from(six);
            }
            let [_, a, b, c] = n.to_be_bytes();
            out.extend([a, b, c].into_iter().take(four.len().saturating_sub(1)));
        }
        Some(out)
    }

    pub(super) fn serialize<S: Serializer>(bytes: &Arc<[u8]>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(bytes))
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Arc<[u8]>, D::Error> {
        let text = String::deserialize(d)?;
        decode(&text).map(Arc::from).ok_or_else(|| D::Error::custom("a picture isn't base64"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CustomReport, ReportObject};

    fn png(n: u8) -> Vec<u8> {
        [b"\x89PNG\r\n\x1a\n".as_slice(), &[n]].concat()
    }

    #[test]
    fn bytes_are_the_same_through_text() {
        for (bytes, text) in
            [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")]
        {
            assert_eq!((base64::encode(bytes.as_bytes()).as_str(), base64::decode(text).as_deref()), (text, Some(bytes.as_bytes())));
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(base64::decode(&base64::encode(&all)), Some(all));
        assert!(["Zg", "Z===", "Zg==Zg==", "Z g=", "£££"].iter().all(|t| base64::decode(t).is_none()));
    }

    #[test]
    fn a_picture_is_stored_once_and_forgotten_when_unused() {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        let (a, b) = (p.add_picture(&png(1)).unwrap(), p.add_picture(&png(2)).unwrap());
        assert!(p.add_picture(&png(1)).unwrap() == a && a != b && p.pictures.len() == 2);
        assert!(p.add_picture(b"GIF89a").is_err() && p.add_picture(&[png(3), vec![0; MAX_PICTURE_BYTES]].concat()).is_err());
        let kind = ObjectKind::Picture(ReportPicture { picture: Some(b.clone()), ..Default::default() });
        let mut r = CustomReport::new("R");
        r.add(ReportObject {
            id: 0,
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            title: String::new(),
            alt: String::new(),
            clear: 0,
            effects: Default::default(),
            kind,
        })
        .unwrap();
        p.add_report(r).unwrap();
        p.drop_unused_pictures();
        assert!(p.picture(&a).is_none() && p.picture(&b).is_some() && p.check_pictures().is_ok());
        p.pictures.push(p.pictures[0].clone());
        assert!(p.check_pictures().is_err(), "twice");
        p.pictures.truncate(1);
        p.pictures[0].bytes = b"text".as_slice().into();
        assert!(p.check_pictures().is_err());
    }
}
