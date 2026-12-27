//! Pages as a PDF file, by the published standard (ISO 32000-1): text stays text, so it can be
//! searched and copied, and the fonts are ones every reader has, so none is embedded.
//! lean: Western European characters only, the rest print as `?` and are counted; embed a font
//! when plans in other scripts are printed. Pages aren't compressed.

use std::fmt::Write as _;

use crate::page::{Mark, Page, Rgb, code};

/// A PDF and how many characters its font didn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdf {
    pub bytes: Vec<u8>,
    pub replaced: usize,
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
fn content(page: &Page, replaced: &mut usize) -> String {
    let mut out = String::new();
    // Whether a clip is in force: the one before is put back first.
    let mut clipped = false;
    for mark in &page.marks {
        match mark {
            Mark::Clip(area) => {
                if std::mem::replace(&mut clipped, area.is_some()) {
                    out.push_str("Q\n");
                }
                if let Some((x0, y0, x1, y1)) = area {
                    let _ = writeln!(out, "q {} {} {} {} re W n", n(*x0), n(page.height - y1), n(x1 - x0), n(y1 - y0));
                }
            }
            Mark::Fill { points, .. } | Mark::Line { points, .. } if points.len() < 2 => {}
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
    out
}

/// The pages as a PDF named `title`. The same pages give the same bytes: no date is written.
pub fn write(pages: &[Page], title: &str) -> Pdf {
    // 1 catalogue, 2 page tree, 3 to 6 fonts, 7 information; then each page and its content.
    let mut objects: Vec<String> = Vec::with_capacity(pages.len().saturating_mul(2).saturating_add(7));
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", 8 + 2 * i)).collect();
    objects.push("<< /Type /Catalog /Pages 2 0 R /ViewerPreferences << /DisplayDocTitle true >> >>".to_owned());
    objects.push(format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()));
    for font in ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique"] {
        objects.push(format!("<< /Type /Font /Subtype /Type1 /BaseFont /{font} /Encoding /WinAnsiEncoding >>"));
    }
    let mut name = String::from("FEFF");
    for unit in title.chars().take(500).collect::<String>().encode_utf16() {
        let _ = write!(name, "{unit:04X}");
    }
    objects.push(format!("<< /Title <{name}> /Producer (ProjectCraft) >>"));
    let mut replaced = 0;
    for (i, page) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R /F2 4 0 R /F3 5 0 R /F4 6 0 R >> >> /Contents {} 0 R >>",
            n(page.width),
            n(page.height),
            9 + 2 * i
        ));
        let stream = content(page, &mut replaced);
        objects.push(format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()));
    }
    // The comment's bytes past ASCII tell a program that moves the file that it isn't text.
    let mut bytes = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (i, object) in objects.iter().enumerate() {
        let _ = writeln!(table, "{:010} 00000 n ", bytes.len());
        bytes.extend(format!("{} 0 obj\n{object}\nendobj\n", i + 1).into_bytes());
    }
    let start = bytes.len();
    bytes.extend(table.into_bytes());
    bytes.extend(format!("trailer\n<< /Size {} /Root 1 0 R /Info 7 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1).into_bytes());
    Pdf { bytes, replaced }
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

    #[test]
    fn numbers_stay_numbers() {
        for (v, want) in [(1.0, "1"), (0.5, "0.5"), (-3.456, "-3.46"), (100.0, "100"), (f32::NAN, "0"), (f32::INFINITY, "0"), (1e30, "20000")] {
            assert_eq!(n(v), want);
        }
    }
}
