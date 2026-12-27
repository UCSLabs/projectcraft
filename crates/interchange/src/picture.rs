//! Reading the PNG and JPEG pictures of reports. Their files come from anywhere: a picture's size is
//! read from its header and held to a limit before any of it is decoded.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use image::codecs::{jpeg::JpegDecoder, png::PngDecoder};
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageDecoder, ImageResult, Limits};

/// The most pixels one has.
pub const MAX_PIXELS: u64 = 50_000_000;
/// The longest side one is printed with, in pixels: about 500 an inch across a page.
const PRINTED: u32 = 4_000;

/// A picture on a page: its file, and what it is known by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    pub id: String,
    pub bytes: Arc<[u8]>,
}

/// A decoded picture: red, green, blue and how solid, a byte each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn unreadable() -> String {
    "the picture is damaged, or isn't a PNG or a JPEG".to_owned()
}

/// Runs `then` on the picture's decoder, once its header is read and its size allowed.
fn opened<T>(bytes: &[u8], then: impl FnOnce(&mut dyn ImageDecoderOf) -> Result<T, String>) -> Result<T, String> {
    let run = || {
        if bytes.starts_with(b"\x89PNG") {
            // The limit is on what the reader keeps for itself too: a comment can be a bomb.
            let mut limits = Limits::default();
            limits.max_alloc = Some(MAX_PIXELS * 8);
            then(&mut Some(PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(|_| unreadable())?))
        } else {
            then(&mut Some(JpegDecoder::new(Cursor::new(bytes)).map_err(|_| unreadable())?))
        }
    };
    // The decoders are others' code: one that gives up mustn't take the plan with it.
    catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| Err(unreadable()))
}

/// Either decoder, taken when it is used up.
trait ImageDecoderOf {
    fn header(&mut self) -> Result<Header, String>;
    fn read(&mut self) -> ImageResult<DynamicImage>;
}

struct Header {
    /// As stored, before it is turned.
    size: (u32, u32),
    turned: Orientation,
    colour: ExtendedColorType,
}

fn gone() -> image::ImageError {
    image::ImageError::IoError(std::io::ErrorKind::UnexpectedEof.into())
}

impl<D: ImageDecoder> ImageDecoderOf for Option<D> {
    fn header(&mut self) -> Result<Header, String> {
        let d = self.as_mut().ok_or_else(unreadable)?;
        let size = d.dimensions();
        if size.0 == 0 || size.1 == 0 {
            return Err(unreadable());
        }
        if u64::from(size.0).saturating_mul(u64::from(size.1)) > MAX_PIXELS {
            return Err(format!("the picture is {} by {} pixels: at most {} million are read", size.0, size.1, MAX_PIXELS / 1_000_000));
        }
        Ok(Header { size, turned: d.orientation().unwrap_or(Orientation::NoTransforms), colour: d.original_color_type() })
    }

    fn read(&mut self) -> ImageResult<DynamicImage> {
        DynamicImage::from_decoder(self.take().ok_or_else(gone)?)
    }
}

/// How wide and high a picture shows, from its header alone.
pub fn size(bytes: &[u8]) -> Result<(u32, u32), String> {
    let h = opened(bytes, |d| d.header())?;
    let (w, t) = h.size;
    use Orientation::{Rotate90, Rotate90FlipH, Rotate270, Rotate270FlipH};
    Ok(if matches!(h.turned, Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH) { (t, w) } else { (w, t) })
}

/// A picture the right way up, no longer than `most` pixels either way.
pub fn pixels(bytes: &[u8], most: u32) -> Result<Pixels, String> {
    opened(bytes, |d| {
        let turned = d.header()?.turned;
        let mut image = d.read().map_err(|_| unreadable())?;
        if image.width().max(image.height()) > most {
            image = image.thumbnail(most, most);
        }
        image.apply_orientation(turned);
        let rgba = image.into_rgba8();
        Ok(Pixels { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
    })
}

/// A picture as a PDF holds it.
pub(crate) struct Embedded {
    pub width: u32,
    pub height: u32,
    pub grey: bool,
    /// A JPEG's own bytes, or the colours deflated.
    pub jpeg: bool,
    pub data: Vec<u8>,
    /// How solid each pixel is, deflated, when some aren't.
    pub mask: Option<Vec<u8>>,
}

fn deflated(bytes: &[u8]) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6)
}

pub(crate) fn embedded(bytes: &[u8]) -> Result<Embedded, String> {
    let h = opened(bytes, |d| d.header())?;
    let grey = h.colour == ExtendedColorType::L8;
    if bytes.starts_with(&[0xFF, 0xD8])
        && h.turned == Orientation::NoTransforms
        && (grey || h.colour == ExtendedColorType::Rgb8)
        && h.size.0.max(h.size.1) <= PRINTED * 2
        // One of four colours, for a press, is said to be of three.
        && let Some((data, colours)) = bare_jpeg(bytes)
        && colours == if grey { 1 } else { 3 }
    {
        // Decoded once all the same: a damaged one is said, not printed.
        pixels(bytes, 1)?;
        return Ok(Embedded { width: h.size.0, height: h.size.1, grey, jpeg: true, data, mask: None });
    }
    let p = pixels(bytes, PRINTED)?;
    let (mut rgb, mut solid) = (Vec::with_capacity(p.rgba.len() / 4 * 3), Vec::with_capacity(p.rgba.len() / 4));
    for q in p.rgba.as_chunks::<4>().0 {
        rgb.extend(q.iter().take(3));
        solid.extend(q.iter().skip(3));
    }
    let mask = solid.iter().any(|a| *a != 255).then(|| deflated(&solid));
    Ok(Embedded { width: p.width, height: p.height, grey: false, jpeg: false, data: deflated(&rgb), mask })
}

/// A JPEG's picture alone, and its number of colours: where and with what a photograph was taken, and
/// what a telephone puts after it, don't belong in a PDF. None if it isn't plainly all there.
fn bare_jpeg(bytes: &[u8]) -> Option<(Vec<u8>, u8)> {
    let mut out = bytes.get(..2)?.to_vec();
    let (mut at, mut colours) = (2usize, None);
    loop {
        let (0xFF, kind) = (*bytes.get(at)?, *bytes.get(at.checked_add(1)?)?) else { return None };
        match kind {
            // Filled up with these before a marker.
            0xFF => {
                at = at.checked_add(1)?;
                continue;
            }
            0xD9 => {
                out.extend([0xFF, 0xD9]);
                return Some((out, colours?));
            }
            0x00..=0x01 | 0xD0..=0xD8 => return None,
            _ => {}
        }
        let long = usize::from(u16::from_be_bytes([*bytes.get(at.checked_add(2)?)?, *bytes.get(at.checked_add(3)?)?]));
        let end = at.checked_add(2)?.checked_add(long)?;
        let body = bytes.get(at.checked_add(4)?..end)?;
        match kind {
            // The format's own, without the small picture it may hold.
            0xE0 if body.starts_with(b"JFIF\0") => {
                out.extend([0xFF, 0xE0, 0, 16]);
                out.extend(body.get(..12)?);
                out.extend([0, 0]);
            }
            // How the colours are kept.
            0xEE if body.starts_with(b"Adobe") && body.len() == 12 => out.extend(bytes.get(at..end)?),
            0xC0..=0xCF | 0xDA..=0xDD => {
                if !matches!(kind, 0xC4 | 0xC8 | 0xCC) && kind < 0xD0 {
                    colours = Some(*body.get(5)?);
                }
                out.extend(bytes.get(at..end)?);
            }
            _ => {}
        }
        at = end;
        // After a scan's header its data, to the next marker that isn't part of it.
        if kind == 0xDA {
            let rest = bytes.get(at..)?;
            let ends = |w: &[u8]| matches!(w, [0xFF, next] if !matches!(next, 0x00 | 0xD0..=0xD7));
            let data = rest.get(..rest.windows(2).position(ends)?)?;
            out.extend(data);
            at = at.checked_add(data.len())?;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};

    fn file(image: impl Into<DynamicImage>, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.into().write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    /// Red on the left, half see-through; blue on the right.
    pub(crate) fn png() -> Vec<u8> {
        file(RgbaImage::from_fn(6, 2, |x, _| if x < 3 { Rgba([255, 0, 0, 128]) } else { Rgba([0, 0, 255, 255]) }), ImageFormat::Png)
    }

    pub(crate) fn jpeg() -> Vec<u8> {
        file(RgbImage::from_fn(32, 16, |x, _| if x < 16 { Rgb([255, 0, 0]) } else { Rgb([0, 0, 255]) }), ImageFormat::Jpeg)
    }

    /// `jpeg` with a note that it is to be turned a quarter clockwise, as a telephone writes.
    fn turned() -> Vec<u8> {
        let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend(u16::try_from(exif.len() + 2).unwrap().to_be_bytes());
        out.extend(exif);
        out.extend(&jpeg()[2..]);
        out
    }

    #[test]
    fn pictures_are_read_the_right_way_up() {
        assert_eq!((size(&png()), size(&jpeg()), size(&turned())), (Ok((6, 2)), Ok((32, 16)), Ok((16, 32))));
        let p = pixels(&png(), 100).unwrap();
        assert_eq!((p.width, p.height, &p.rgba[..4]), (6, 2, [255, 0, 0, 128].as_slice()));
        // The red left becomes the top.
        let t = pixels(&turned(), 100).unwrap();
        assert!((t.width, t.height) == (16, 32) && t.rgba[0] > 200 && t.rgba[t.rgba.len() - 2] > 200);
        let small = pixels(&jpeg(), 8).unwrap();
        assert_eq!((small.width, small.height), (8, 4));
    }

    #[test]
    fn a_damaged_or_huge_picture_is_refused() {
        for whole in [png(), jpeg()] {
            for end in 0..whole.len() {
                let _ = (size(&whole[..end]), pixels(&whole[..end], 100), embedded(&whole[..end]));
            }
        }
        assert!(size(b"GIF89a").is_err() && size(&[]).is_err() && pixels(&png()[..40], 100).is_err());
        // A header that says 60,000 by 60,000, with its sum right: refused before it is decoded.
        let mut bomb = png();
        bomb[16..24].copy_from_slice(&[0, 0, 0xEA, 0x60, 0, 0, 0xEA, 0x60]);
        let sum =
            (bomb[12..29].iter()).fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }));
        bomb[29..33].copy_from_slice(&(!sum).to_be_bytes());
        assert!(size(&bomb).unwrap_err().contains("60000 by 60000"));
    }

    #[test]
    fn a_photograph_goes_into_a_pdf_without_its_notes() {
        let e = embedded(&jpeg()).unwrap();
        assert!(e.jpeg && (e.width, e.height) == (32, 16) && e.data.starts_with(&[0xFF, 0xD8]));
        let note = [&[0xFF, 0xD8, 0xFF, 0xFE, 0, 6], b"here".as_slice(), &jpeg()[2..]].concat();
        assert_eq!(embedded(&note).unwrap().data, e.data);
        // Another picture after it, and a note between its scans.
        let after = [jpeg(), note.clone(), b"here".to_vec()].concat();
        assert_eq!(embedded(&after).unwrap().data, e.data);
        let end = jpeg().len() - 2;
        let within = [&jpeg()[..end], &[0xFF, 0xE1, 0, 6], b"here", &[0xFF, 0xD9]].concat();
        assert_eq!(bare_jpeg(&within).unwrap().0, e.data);
        // Four colours, by its header, aren't passed off as three.
        let mut four = jpeg();
        let frame = four.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        four[frame + 9] = 4;
        assert!(embedded(&four).is_ok_and(|e| !e.jpeg) || embedded(&four).is_err());
        let t = embedded(&turned()).unwrap();
        assert!(!t.jpeg && (t.width, t.height) == (16, 32) && t.mask.is_none());
        assert!(embedded(&png()).unwrap().mask.is_some());
    }

    proptest::proptest! {
        #[test]
        fn any_bytes_are_read_or_refused(png_ in proptest::prelude::any::<bool>(), at in 0usize..200, with in proptest::collection::vec(0u8.., 0..40)) {
            let mut bytes = if png_ { png() } else { jpeg() };
            let at = at.min(bytes.len());
            let end = (at + with.len()).min(bytes.len());
            bytes.splice(at..end, with);
            let _ = (size(&bytes), pixels(&bytes, 50), embedded(&bytes));
        }
    }
}
