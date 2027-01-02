//! `cargo xtask words FOLDER`: makes the spelling checker's word lists from SCOWL's Hunspell dictionaries
//! `en_GB-ise` and `en_US` (https://wordlist.aspell.net/dicts), unpacked in FOLDER. The two share
//! nearly all their words, which are kept once. The same files give the same lists.

use std::collections::BTreeSet;
use std::path::Path;

/// The licence of the rules asks for it.
const MODIFIED: &str = "# Modified for ProjectCraft from SCOWL's en_GB-ise.aff and en_US.aff: their comments are left out.\n";
const TO: &str = "crates/model/assets/spelling";

/// The words both dictionaries have, those only the first has, and those only the second has.
fn split(first: &str, second: &str) -> [String; 3] {
    // The first line says how many there are.
    let words = |text: &str| -> BTreeSet<String> { text.lines().skip(1).map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect() };
    let (a, b) = (words(first), words(second));
    let list = |of: Vec<&String>| of.into_iter().map(|w| format!("{w}\n")).collect();
    [list(a.intersection(&b).collect()), list(a.difference(&b).collect()), list(b.difference(&a).collect())]
}

/// The rules without their comments, which say when and for which dictionary they were made.
fn rules(text: &str) -> String {
    text.lines().map(str::trim_end).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| format!("{l}\n")).collect()
}

pub fn run(root: &Path, from: &Path) -> Result<(), String> {
    let read = |name: &str| std::fs::read_to_string(from.join(name)).map_err(|e| format!("{}: {e}", from.join(name).display()));
    let (gb, us) = (rules(&read("en_GB-ise.aff")?), rules(&read("en_US.aff")?));
    if gb != us {
        return Err("the two dictionaries' rules differ, so their words can't be kept together".into());
    }
    let [both, only_gb, only_us] = split(&read("en_GB-ise.dic")?, &read("en_US.dic")?);
    let to = root.join(TO);
    std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
    for (name, text) in [
        ("english.aff", format!("{MODIFIED}{gb}")),
        ("english.dic", both),
        ("en_GB.dic", only_gb),
        ("en_US.dic", only_us),
        ("README_en_US.txt", read("README_en_US.txt")?),
    ] {
        std::fs::write(to.join(name), &text).map_err(|e| format!("{name}: {e}"))?;
        println!("{TO}/{name}: {} lines, {} bytes", text.lines().count(), text.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_both_have_are_kept_once() {
        let [both, a, b] = split("3\nmove/S\ncolour/M\nant\n", "3\nant\ncolor/M\nmove/S\n");
        assert_eq!((both.as_str(), a.as_str(), b.as_str()), ("ant\nmove/S\n", "colour/M\n", "color/M\n"));
        assert_eq!(rules("# made today\nSET UTF-8\n\nTRY a  \n"), "SET UTF-8\nTRY a\n");
    }
}
