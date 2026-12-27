//! A printed page as a list of marks: what the PDF writer writes and the print preview draws, so
//! the two can't differ. Points (1/72 inch), from the top left corner, y down. Text is in
//! Helvetica, which every PDF reader has, in the characters of Windows-1252.

use crate::model::{Font, LinkKind};
use crate::picture::Shot;

/// A colour as red, green and blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Debug, Clone, PartialEq)]
pub enum Mark {
    /// A filled shape.
    Fill { points: Vec<(f32, f32)>, colour: Rgb },
    /// A line through its points.
    Line { points: Vec<(f32, f32)>, width: f32, dashed: bool, colour: Rgb },
    /// One line of text starting at `x`, standing on `y`.
    Text { x: f32, y: f32, size: f32, bold: bool, italic: bool, colour: Rgb, text: String },
    /// A picture, over all of its box.
    Picture { x: f32, y: f32, width: f32, height: f32, shot: Shot },
    /// What follows shows only between these: left, top, right and bottom. None: anywhere again.
    Clip(Option<(f32, f32, f32, f32)>),
    /// A shape filled from one colour, at the first of the ends, to another at the second.
    Blend { points: Vec<(f32, f32)>, ends: [(f32, f32); 2], colours: (Rgb, Rgb) },
    /// How solid what follows is, in hundredths: 100 until it is said.
    Solid(u8),
}

impl Mark {
    /// Moves it right and down.
    pub fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            Mark::Fill { points, .. } | Mark::Line { points, .. } => points.iter_mut().for_each(|p| *p = (p.0 + dx, p.1 + dy)),
            Mark::Blend { points, ends, .. } => points.iter_mut().chain(ends).for_each(|p| *p = (p.0 + dx, p.1 + dy)),
            Mark::Solid(_) => {}
            Mark::Text { x, y, .. } | Mark::Picture { x, y, .. } => (*x, *y) = (*x + dx, *y + dy),
            Mark::Clip(area) => *area = area.map(|(a, b, c, d)| (a + dx, b + dy, c + dx, d + dy)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub marks: Vec<Mark>,
}

impl Page {
    pub fn new(width: f32, height: f32) -> Page {
        Page { width, height, marks: Vec::new() }
    }

    /// Everything on it, and it, `k` times as large.
    pub fn scale(&mut self, k: f32) {
        (self.width, self.height) = (self.width * k, self.height * k);
        for mark in &mut self.marks {
            match mark {
                Mark::Fill { points, .. } => points.iter_mut().for_each(|p| *p = (p.0 * k, p.1 * k)),
                Mark::Blend { points, ends, .. } => points.iter_mut().chain(ends).for_each(|p| *p = (p.0 * k, p.1 * k)),
                Mark::Solid(_) => {}
                Mark::Line { points, width, .. } => {
                    points.iter_mut().for_each(|p| *p = (p.0 * k, p.1 * k));
                    *width *= k;
                }
                Mark::Text { x, y, size, .. } => (*x, *y, *size) = (*x * k, *y * k, *size * k),
                Mark::Picture { x, y, width, height, .. } => (*x, *y, *width, *height) = (*x * k, *y * k, *width * k, *height * k),
                Mark::Clip(area) => *area = area.map(|(a, b, c, d)| (a * k, b * k, c * k, d * k)),
            }
        }
    }

    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, colour: Rgb) {
        self.marks.push(Mark::Fill { points: vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)], colour });
    }

    pub fn line(&mut self, points: Vec<(f32, f32)>, width: f32, colour: Rgb) {
        self.marks.push(Mark::Line { points, width, dashed: false, colour });
    }

    /// Text cut to `width`, with dots where it was.
    pub fn text(&mut self, at: (f32, f32), width: f32, size: f32, bold: bool, colour: Rgb, text: &str) {
        self.written(at, width, size, Font { bold, ..Font::default() }, colour, text);
    }

    /// [`Page::text`] in a font.
    pub fn written(&mut self, (x, y): (f32, f32), width: f32, size: f32, font: Font, colour: Rgb, text: &str) {
        let Font { bold, italic, underline } = font;
        let text = fit(text, size, bold, width);
        if underline && !text.is_empty() {
            self.line(vec![(x, y + size * 0.12), (x + text_width(&text, size, bold), y + size * 0.12)], size * 0.06, colour);
        }
        if !text.is_empty() {
            self.marks.push(Mark::Text { x, y, size, bold, italic, colour, text });
        }
    }
}

/// A link's line between two bars, each its left end, right end and middle, and its arrow head:
/// from the end of the first its kind leaves by to the end of the second it arrives at, straight
/// down on to the bar when there is room, else round by the gap between rows `row_h` high.
pub fn link_path(from: (f32, f32, f32), to: (f32, f32, f32), kind: LinkKind, row_h: f32) -> (Vec<(f32, f32)>, [(f32, f32); 3]) {
    let (leaves_finish, reaches_start) = (matches!(kind, LinkKind::FS | LinkKind::FF), matches!(kind, LinkKind::FS | LinkKind::SS));
    let (ax, out) = if leaves_finish { (from.1, 1.0) } else { (from.0, -1.0) };
    let (bx, side) = if reaches_start { (to.0, -1.0) } else { (to.1, 1.0) };
    let down = if to.2 >= from.2 { 1.0 } else { -1.0 };
    let gap = to.2 - down * row_h * 0.55;
    let (path, tip, head) = if kind == LinkKind::FS && bx >= ax - 0.5 {
        let (x, y) = (bx + 3.0, to.2 - down * row_h * 0.27);
        let path = if x <= ax + 6.0 {
            vec![(ax, from.2), (x, from.2), (x, y)]
        } else {
            // Down first, then across between the rows: clear of the text beside the first bar.
            vec![(ax, from.2), (ax + 4.0, from.2), (ax + 4.0, gap), (x, gap), (x, y)]
        };
        (path, (x, y), (0.0, down))
    } else {
        let (step, turn) = (ax + out * 6.0, bx + side * 9.0);
        (vec![(ax, from.2), (step, from.2), (step, gap), (turn, gap), (turn, to.2), (bx, to.2)], (bx, to.2), (-side, 0.0))
    };
    let (back, across) = ((tip.0 - head.0 * 5.0, tip.1 - head.1 * 5.0), (-head.1 * 3.0, head.0 * 3.0));
    (path, [tip, (back.0 + across.0, back.1 + across.1), (back.0 - across.0, back.1 - across.1)])
}

/// The Windows-1252 characters from 0x80 to 0x9F; the five codes it leaves out are `\0`.
const HIGH: [char; 32] = [
    '€', '\0', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\0', 'Ž', '\0', '\0', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›',
    'œ', '\0', 'ž', 'Ÿ',
];

/// A character's Windows-1252 code; none for one the page's font doesn't have. A line break or tab
/// is a space.
pub(crate) fn code(c: char) -> Option<u8> {
    match c {
        '\n' | '\r' | '\t' => Some(b' '),
        ' '..='~' | '\u{A0}'..='\u{FF}' => u8::try_from(u32::from(c)).ok(),
        '\0' => None,
        _ => HIGH.iter().position(|h| *h == c).and_then(|i| u8::try_from(i + 0x80).ok()),
    }
}

/// How wide a line of text prints. A character the font doesn't have prints as `?`.
pub fn text_width(text: &str, size: f32, bold: bool) -> f32 {
    let widths = if bold { &BOLD } else { &REGULAR };
    let units: f32 = text.chars().map(|c| f32::from(widths.get(usize::from(code(c).unwrap_or(b'?')).saturating_sub(32)).copied().unwrap_or(0))).sum();
    units * size / 1000.0
}

/// `text` as it is when it fits `width`, or as much of it as does with dots after.
fn fit(text: &str, size: f32, bold: bool, width: f32) -> String {
    // No line is wider than a page: past this many characters none can fit.
    let mut kept: String = text.chars().take(2_000).collect();
    if text_width(&kept, size, bold) <= width && kept.len() == text.len() {
        return kept;
    }
    let dots = text_width("…", size, bold);
    let mut used = dots;
    let mut end = 0;
    for (at, c) in kept.char_indices() {
        used += text_width(c.encode_utf8(&mut [0; 4]), size, bold);
        if used > width {
            break;
        }
        end = at + c.len_utf8();
    }
    if dots > width {
        return String::new();
    }
    kept.truncate(end);
    kept.push('…');
    kept
}

/// Helvetica's published advance widths, in thousandths of its size, by Windows-1252 code from 32.
#[rustfmt::skip]
const REGULAR: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584, 350,
    556, 350, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 350, 611, 350,
    350, 222, 222, 333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 350, 500, 667,
    278, 333, 556, 556, 556, 556, 260, 556, 333, 737, 370, 556, 584, 333, 737, 333,
    400, 584, 333, 333, 333, 556, 537, 278, 333, 333, 365, 556, 834, 834, 834, 611,
    667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
    556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];
/// The same for Helvetica Bold.
#[rustfmt::skip]
const BOLD: [u16; 224] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611,
    975, 722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 333, 278, 333, 584, 556,
    333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611,
    611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584, 350,
    556, 350, 278, 556, 500, 1000, 556, 556, 333, 1000, 667, 333, 1000, 350, 611, 350,
    350, 278, 278, 500, 500, 350, 556, 1000, 333, 1000, 556, 333, 944, 350, 500, 667,
    278, 333, 556, 556, 556, 556, 280, 556, 333, 737, 370, 556, 584, 333, 737, 333,
    400, 584, 333, 333, 333, 611, 556, 278, 333, 333, 365, 556, 834, 834, 834, 611,
    722, 722, 722, 722, 722, 722, 1000, 722, 667, 667, 667, 667, 278, 278, 278, 278,
    722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667, 611,
    556, 556, 556, 556, 556, 556, 889, 556, 556, 556, 556, 556, 278, 278, 278, 278,
    611, 611, 611, 611, 611, 611, 611, 584, 611, 611, 611, 611, 611, 556, 611, 556,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_measured_and_cut_to_fit() {
        // The published widths: H 722, e 556, l 222, o 556.
        assert_eq!(text_width("Hello", 10.0, false), 22.78);
        assert!(text_width("Hello", 10.0, true) > 22.78);
        assert_eq!(fit("Hello", 10.0, false, 22.8), "Hello");
        let cut = fit("Hello there", 10.0, false, 40.0);
        assert!(cut.ends_with('…') && cut.starts_with("Hell") && text_width(&cut, 10.0, false) <= 40.0, "{cut}");
        assert_eq!(fit("Hello", 10.0, false, 2.0), "");
    }

    #[test]
    fn characters_have_their_windows_codes() {
        for (c, want) in [('A', Some(65)), ('£', Some(0xA3)), ('€', Some(0x80)), ('…', Some(0x85)), ('Ÿ', Some(0x9F)), ('任', None), ('\u{81}', None)]
        {
            assert_eq!(code(c), want, "{c:?}");
        }
    }
}
