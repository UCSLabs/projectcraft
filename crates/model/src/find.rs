//! Finding and replacing text, as Find and Replace does: the text as it is, no patterns.

use std::ops::Range;

/// Where `what` is in `text`, left to right, none over another; `case`: capitals must match.
pub fn find_text(text: &str, what: &str, case: bool) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    if what.is_empty() {
        return out;
    }
    let same = |a: char, b: char| a == b || (!case && a.to_lowercase().eq(b.to_lowercase()));
    let mut from = 0;
    for (at, _) in text.char_indices() {
        if at < from {
            continue;
        }
        let mut rest = text.get(at..).unwrap_or("").char_indices();
        // The end of the last character matched, when every one is.
        let end = what.chars().try_fold(at, |_, w| rest.next().filter(|(_, c)| same(*c, w)).map(|(i, c)| at + i + c.len_utf8()));
        if let Some(end) = end {
            out.push(at..end);
            from = end;
        }
    }
    out
}

/// `text` with every `what` as `with`; `None` when there is none.
pub fn replace_text(text: &str, what: &str, with: &str, case: bool) -> Option<String> {
    let found = find_text(text, what, case);
    if found.is_empty() {
        return None;
    }
    let (mut out, mut from) = (String::with_capacity(text.len()), 0);
    for r in found {
        out.push_str(text.get(from..r.start).unwrap_or(""));
        out.push_str(with);
        from = r.end;
    }
    out.push_str(text.get(from..).unwrap_or(""));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_found_and_replaced_whatever_its_letters() {
        for (text, what, case, want) in [
            ("Move the move", "move", false, Some("X the X")),
            ("Move the move", "move", true, Some("Move the X")),
            ("aaa", "aa", false, Some("Xa")),
            ("CAFÉ noir", "é n", false, Some("CAFXoir")),
            ("任务 one", "务", false, Some("任X one")),
            ("abc", "", false, None),
            ("ab", "abc", false, None),
            ("", "a", false, None),
        ] {
            assert_eq!(replace_text(text, what, "X", case).as_deref(), want, "{text} / {what}");
        }
    }
}
