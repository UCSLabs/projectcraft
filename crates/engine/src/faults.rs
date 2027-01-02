//! Where the last internal error was, for the diagnostics of a problem report: the source file and
//! line, and never what it said, which can hold a plan's words.

use std::panic::Location;
use std::sync::Mutex;

static LAST: Mutex<Option<String>> = Mutex::new(None);

/// From now on the place of each panic is kept; whatever was done with one before is still done.
pub fn watch() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(at) = info.location() {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(place(at));
        }
        before(info);
    }));
}

pub fn last() -> Option<String> {
    LAST.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn place(at: &Location<'_>) -> String {
    format!("{}:{}", source(at.file()), at.line())
}

/// A source file by its name in its crate: where the program was built is a path, and may name who built it.
fn source(file: &str) -> String {
    let parts: Vec<&str> = file.split(['/', '\\']).collect();
    let from = parts.iter().rposition(|p| *p == "src").unwrap_or(parts.len()).saturating_sub(1);
    parts.get(from..).unwrap_or_default().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_told_without_where_it_was_built() {
        for (file, told) in [
            ("crates/engine/src/file.rs", "engine/src/file.rs"),
            ("/home/someone/.cargo/registry/src/index.crates.io-1/egui-0.37.0/src/ui.rs", "egui-0.37.0/src/ui.rs"),
            (r"C:\Users\Someone\x\crates\model\src\a\b.rs", "model/src/a/b.rs"),
            ("/home/someone/build.rs", "build.rs"),
            ("src/main.rs", "src/main.rs"),
            ("", ""),
        ] {
            assert_eq!(source(file), told, "{file}");
        }
    }
}
