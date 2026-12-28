//! Pages as a PDF file, by the published standard (ISO 32000-1): text stays text, so it can be
//! searched and copied, and the fonts are ones every reader has, so none is embedded.
//! lean: Western European characters only, the rest print as `?` and are counted; embed a font
//! when plans in other scripts are printed. Pages aren't compressed.

use std::fmt::Write as _;

use std::collections::BTreeMap;

use crate::page::{Mark, Page, Rgb, code};
use crate::picture::{Embedded, embedded};

/// A PDF and how many characters its font didn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdf {
    pub bytes: Vec<u8>,
    pub replaced: usize,
    /// How many pictures couldn't be read: each is an empty box.
    pub spoilt: usize,
}

/// A length as the file has it: finite, within any real page, to a hundredth of a point.
fn n(v: f32) -> String {
    let v = if v.is_finite() { v.clamp(-20_000.0, 20_000.0) } else { 0.0 };
    let text = format!("{v:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn colour(c: Rgb, operator: &str) -> String {
    let part = |v: u8| n(f32::from(v) / 255.0);
    format!("{} {} {} {operator}\n", part(c.0), part(c.1), part(c.2))
}

fn path(out: &mut String, points: &[(f32, f32)], height: f32) {
    for (i, (x, y)) in points.iter().enumerate() {
        let _ = writeln!(out, "{} {} {}", n(*x), n(height - y), if i == 0 { "m" } else { "l" });
    }
}

/// A page's drawing operators; ASCII, as text is written in hexadecimal and so can't end its string.
fn content(page: &Page, pictures: &BTreeMap<&str, Option<usize>>, replaced: &mut usize) -> (String, String) {
    let mut out = String::new();
    // Whether a clip is in force: the one before is put back first.
    let (mut clipped, mut solid, mut before) = (false, 100u8, 100u8);
    // The blends of colour it names.
    let (mut shades, mut count) = (String::new(), 0usize);
    for mark in &page.marks {
        match mark {
            Mark::Clip(area) => {
                if std::mem::replace(&mut clipped, area.is_some()) {
                    out.push_str("Q\n");
                    // That put back how solid it was before the clip.
                    if solid != before {
                        let _ = writeln!(out, "/G{solid} gs");
                    }
                }
                if let Some((x0, y0, x1, y1)) = area {
                    before = solid;
                    let _ = writeln!(out, "q {} {} {} {} re W n", n(*x0), n(page.height - y1), n(x1 - x0), n(y1 - y0));
                }
            }
            Mark::Picture { x, y, width, height, shot } => {
                let (x, foot, width, height) = (n(*x), n(page.height - y - height), n(*width), n(*height));
                if let Some(Some(object)) = pictures.get(shot.id.as_str()) {
                    let _ = writeln!(out, "q {width} 0 0 {height} {x} {foot} cm /P{object} Do Q");
                } else {
                    // Damaged past its header: an empty box, as on the screen.
                    let _ = writeln!(out, "0.9 0.9 0.9 rg {x} {foot} {width} {height} re f");
                }
            }
            Mark::Solid(to) => {
                solid = (*to).min(100);
                let _ = writeln!(out, "/G{solid} gs");
            }
            Mark::Fill { points, .. } | Mark::Line { points, .. } | Mark::Blend { points, .. } if points.len() < 2 => {}
            Mark::Blend { points, ends: [a, b], colours } => {
                count = count.saturating_add(1);
                let part = |c: Rgb| [c.0, c.1, c.2].map(|v| n(f32::from(v) / 255.0)).join(" ");
                let _ = write!(
                    shades,
                    "/S{count} << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [{} {} {} {}] /Extend [true true] /Function << /FunctionType 2 /Domain [0 1] /N 1 /C0 [{}] /C1 [{}] >> >> ",
                    n(a.0),
                    n(page.height - a.1),
                    n(b.0),
                    n(page.height - b.1),
                    part(colours.0),
                    part(colours.1)
                );
                out.push_str("q\n");
                path(&mut out, points, page.height);
                let _ = writeln!(out, "W n /S{count} sh Q");
            }
            Mark::Fill { points, colour: c } => {
                out.push_str(&colour(*c, "rg"));
                path(&mut out, points, page.height);
                out.push_str("f\n");
            }
            Mark::Line { points, width, dashed, colour: c } => {
                out.push_str(&colour(*c, "RG"));
                let _ = writeln!(out, "{} w {} 0 d", n(*width), if *dashed { "[2 3]" } else { "[]" });
                path(&mut out, points, page.height);
                out.push_str("S\n");
            }
            Mark::Text { x, y, size, bold, italic, colour: c, text } => {
                out.push_str(&colour(*c, "rg"));
                let _ = write!(out, "BT /F{} {} Tf {} {} Td <", 1 + u8::from(*bold) + 2 * u8::from(*italic), n(*size), n(*x), n(page.height - y));
                for c in text.chars() {
                    let byte = code(c).unwrap_or_else(|| {
                        *replaced = replaced.saturating_add(1);
                        b'?'
                    });
                    let _ = write!(out, "{byte:02X}");
                }
                out.push_str("> Tj ET\n");
            }
        }
    }
    if clipped {
        out.push_str("Q\n");
    }
    (out, shades)
}

/// The names a page gives each degree of solidity it uses.
fn solids(page: &Page) -> String {
    let used: std::collections::BTreeSet<u8> =
        page.marks.iter().filter_map(|m| if let Mark::Solid(n) = m { Some((*n).min(100)) } else { None }).collect();
    let all: String = std::iter::once(100).chain(used).collect::<std::collections::BTreeSet<u8>>().iter().fold(String::new(), |mut all, s| {
        let part = n(f32::from(*s) / 100.0);
        let _ = write!(all, "/G{s} << /ca {part} /CA {part} >> ");
        all
    });
    format!("/ExtGState << {all}>> ")
}

/// A picture's object, and its mask's: the number `mask` when it has one.
fn picture(p: &Embedded, mask: usize) -> Vec<Vec<u8>> {
    let object = |colours: &str, filter: &str, more: &str, data: &[u8]| {
        let head = format!(
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /{colours} /BitsPerComponent 8 /Filter /{filter} {more}/Length {} >>\nstream\n",
            p.width,
            p.height,
            data.len()
        );
        [head.as_bytes(), data, b"\nendstream"].concat()
    };
    let more = if p.mask.is_some() { format!("/SMask {mask} 0 R ") } else { String::new() };
    let own = object(if p.grey { "DeviceGray" } else { "DeviceRGB" }, if p.jpeg { "DCTDecode" } else { "FlateDecode" }, &more, &p.data);
    std::iter::once(own).chain(p.mask.as_ref().map(|m| object("DeviceGray", "FlateDecode", "", m))).collect()
}

/// The pages as a PDF named `title`. The same pages give the same bytes: no date is written.
pub fn write(pages: &[Page], title: &str) -> Pdf {
    // 1 catalogue, 2 page tree, 3 to 6 fonts, 7 information; then each page and its content, then the pictures.
    let mut objects: Vec<Vec<u8>> = Vec::with_capacity(pages.len().saturating_mul(2).saturating_add(7));
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 8 + 2 * i)).collect();
    objects.push("<< /Type /Catalog /Pages 2 0 R /ViewerPreferences << /DisplayDocTitle true >> >>".into());
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).into());
    for font in ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique"] {
        objects.push(format!("<< /Type /Font /Subtype /Type1 /BaseFont /{font} /Encoding /WinAnsiEncoding >>").into());
    }
    let mut name = String::from("FEFF");
    for unit in title.chars().take(500).collect::<String>().encode_utf16() {
        let _ = write!(name, "{unit:04X}");
    }
    objects.push(format!("<< /Title <{name}> /Producer (ProjectCraft) >>").into());
    // Each picture once, however often it shows: the number of its object, when it can be read.
    let (mut pictures, mut drawn): (BTreeMap<&str, Option<usize>>, Vec<Vec<u8>>) = (BTreeMap::new(), Vec::new());
    for shot in pages.iter().flat_map(|p| &p.marks).filter_map(|m| if let Mark::Picture { shot, .. } = m { Some(shot) } else { None }) {
        pictures.entry(&shot.id).or_insert_with(|| {
            let number = 8 + 2 * pages.len() + drawn.len();
            drawn.extend(picture(&embedded(&shot.bytes).ok()?, number + 1));
            Some(number)
        });
    }
    // lean: every page names them all; its own only when a report has hundreds.
    let named: String = pictures.values().flatten().map(|n| format!("/P{n} {n} 0 R ")).collect();
    let named = if named.is_empty() { named } else { format!("/XObject << {named}>> ") };
    let mut replaced = 0;
    for (i, page) in pages.iter().enumerate() {
        let (stream, shades) = content(page, &pictures, &mut replaced);
        let shades = if shades.is_empty() { shades } else { format!("/Shading << {shades}>> ") };
        let states = if stream.contains(" gs\n") { solids(page) } else { String::new() };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> {named}{shades}{states}>> /Contents {} 0 R >>",
            n(page.width),
            n(page.height),
            9 + 2 * i
        ).into());
        objects.push(format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()).into());
    }
    objects.extend(drawn);
    // The comment's bytes past ASCII tell a program that moves the file that it isn't text.
    let mut bytes = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, object) in objects.iter().enumerate() {
        let _ = writeln!(table, "{:010} 00000 n ", bytes.len());
        bytes.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        bytes.extend(object);
        bytes.extend(b"\nendobj\n");
    }
    let start = bytes.len();
    bytes.extend(table.into_bytes());
    bytes.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info 7 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1).into_bytes());
    Pdf { bytes, replaced, spoilt: pictures.values().filter(|n| n.is_none()).count() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: Rgb = Rgb(20, 20, 20);

    fn sample() -> Vec<Page> {
        let mut p = Page::new(595.0, 842.0);
        p.rect(50.0, 50.0, 200.0, 60.0, Rgb(0, 90, 200));
        p.line(vec![(50.0, 80.0), (200.0, 80.0), (200.0, 120.0)], 1.0, INK);
        p.text((50.0, 100.0), 400.0, 12.0, false, INK, "Fit-out) Tj ET (café £1,234 €5 任务");
        p.text((50.0, 140.0), 400.0, 12.0, true, INK, "Bold");
        vec![p, Page::new(842.0, 595.0)]
    }

    #[test]
    fn every_object_is_where_the_table_says() {
        let pdf = write(&sample(), "Office move 任务");
        assert_eq!(pdf.replaced, 2);
        let text = String::from_utf8_lossy(&pdf.bytes[15..]).into_owned();
        let table = text.split("xref\n").nth(1).unwrap();
        let offsets: Vec<usize> = table.lines().skip(2).take(11).map(|l| l[..10].parse().unwrap()).collect();
        for (i, at) in offsets.iter().enumerate() {
            assert!(pdf.bytes[*at..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()), "object {}", i + 1);
        }
        let start: usize = text.split("startxref\n").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
        assert!(pdf.bytes[start..].starts_with(b"xref\n0 12\n"));
        assert!(!text.contains("Fit-out"), "text is written in hexadecimal, so it can't end its string");
        assert_eq!(pdf, write(&sample(), "Office move 任务"));
        if let Ok(path) = std::env::var("PROJECTCRAFT_PDF_OUT") {
            std::fs::write(path, &pdf.bytes).unwrap();
        }
    }

    /// One picture on two pages is one object, with its mask; a damaged one is a box.
    #[test]
    fn a_picture_is_in_the_file_once() {
        use crate::picture::{Shot, tests};
        let mark = |id: &str, bytes: Vec<u8>| Mark::Picture {
            x: 50.0,
            y: 60.0,
            width: 90.0,
            height: 30.0,
            shot: Shot { id: id.into(), bytes: bytes.into() },
        };
        let mut pages = sample();
        pages[0].marks.extend([mark("a", tests::png()), mark("b", tests::jpeg()), mark("c", tests::png()[..40].to_vec())]);
        pages[1].marks.push(mark("a", tests::png()));
        let pdf = write(&pages, "t");
        assert_eq!(pdf.spoilt, 1);
        let pdf = pdf.bytes;
        let text = String::from_utf8_lossy(&pdf);
        let count = |t: &str| text.matches(t).count();
        assert_eq!((count("/Subtype /Image"), count("/P12 Do"), count("/P14 Do"), count("/SMask 13 0 R"), count("/DCTDecode")), (3, 2, 1, 1, 1));
        assert!(text.contains("q 90 0 0 30 50 752 cm") && text.contains("0.9 0.9 0.9 rg 50 752 90 30 re f") && text.contains("xref\n0 15\n"));
        if let Ok(path) = std::env::var("PROJECTCRAFT_PDF_OUT") {
            std::fs::write(path, &pdf).unwrap();
        }
    }

    #[test]
    fn a_blend_and_a_see_through_mark_are_named_on_their_page() {
        let mut pages = sample();
        let points = vec![(50.0, 200.0), (150.0, 200.0), (150.0, 260.0), (50.0, 260.0)];
        pages[0].marks.extend([
            Mark::Solid(40),
            Mark::Blend { points, ends: [(50.0, 200.0), (150.0, 200.0)], colours: (Rgb(255, 0, 0), Rgb(0, 0, 255)) },
            Mark::Clip(Some((0.0, 0.0, 9.0, 9.0))),
            Mark::Clip(None),
            Mark::Solid(100),
        ]);
        let bytes = write(&pages, "t").bytes;
        let text = String::from_utf8_lossy(&bytes);
        for want in ["/G40 << /ca 0.4 /CA 0.4 >>", "/G40 gs", "/Coords [50 642 150 642]", "/C0 [1 0 0] /C1 [0 0 1]", "W n /S1 sh Q", "Q\n/G100 gs"] {
            assert!(text.contains(want), "{want}");
        }
        assert_eq!(text.matches("/ExtGState").count(), 1, "only where it is used");
        if let Ok(path) = std::env::var("PROJECTCRAFT_PDF_OUT") {
            std::fs::write(path, &bytes).unwrap();
        }
    }

    /// The end of a clip puts back how solid things were at its start; what was said in it still holds.
    #[test]
    fn a_clip_doesnt_undo_how_solid_things_are() {
        let mut p = Page::new(100.0, 100.0);
        p.marks = vec![Mark::Solid(40), Mark::Clip(Some((0.0, 0.0, 50.0, 50.0))), Mark::Solid(100), Mark::Clip(None)];
        let text = String::from_utf8_lossy(&write(&[p], "t").bytes).into_owned();
        assert!(text.contains("/G100 gs\nQ\n/G100 gs"), "{text}");
    }

    #[test]
    fn numbers_stay_numbers() {
        for (v, want) in [(1.0, "1"), (0.5, "0.5"), (-3.456, "-3.46"), (100.0, "100"), (f32::NAN, "0"), (f32::INFINITY, "0"), (1e30, "20000")] {
            assert_eq!(n(v), want);
        }
    }
}
