//! Spelling: the words of a text, whether they are known, and what may have been meant.

use std::collections::BTreeSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::{CustomField, FieldKind, FieldTable, FieldValue, Project, ResourceId, TaskId};

/// Longer words are passed over: no name is one, and looking for others like it takes long.
const MAX_LETTERS: usize = 64;
/// Words longer than this are compared only with those a letter or two away: against the whole list it takes too long.
const MAX_COMPARED: usize = 20;
/// The most words suggested.
const MAX_SUGGESTED: usize = 8;

/// Whose English a plan is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum English {
    #[default]
    British,
    American,
}

/// The spelling a plan is checked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlanSpelling {
    /// That of the program's own language.
    #[default]
    Automatic,
    British,
    American,
    /// None: the plan is in another language.
    Off,
}

impl PlanSpelling {
    pub const ALL: [PlanSpelling; 4] = [PlanSpelling::Automatic, PlanSpelling::British, PlanSpelling::American, PlanSpelling::Off];
    pub const NAMES: [&str; 4] = ["Automatic", "British English", "American English", "Off"];

    pub fn name(self) -> &'static str {
        match self {
            PlanSpelling::Automatic => "Automatic",
            PlanSpelling::British => "British English",
            PlanSpelling::American => "American English",
            PlanSpelling::Off => "Off",
        }
    }

    pub fn from_name(name: &str) -> Option<PlanSpelling> {
        PlanSpelling::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn is_automatic(&self) -> bool {
        *self == PlanSpelling::Automatic
    }

    /// None when the plan isn't checked.
    /// lean: the program is in British English only; ask its language here when it has others.
    pub fn english(self) -> Option<English> {
        match self {
            PlanSpelling::Automatic | PlanSpelling::British => Some(English::British),
            PlanSpelling::American => Some(English::American),
            PlanSpelling::Off => None,
        }
    }
}

/// Whose text it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeltRow {
    Task(TaskId),
    Resource(ResourceId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeltPart {
    Name,
    Notes,
    Field(CustomField),
}

/// A text of the plan's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeltText {
    pub row: SpeltRow,
    pub part: SpeltPart,
}

/// Which texts are checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeltParts {
    pub tasks: bool,
    pub resources: bool,
    pub notes: bool,
    pub fields: bool,
}

impl Default for SpeltParts {
    fn default() -> Self {
        SpeltParts { tasks: true, resources: true, notes: true, fields: true }
    }
}

/// A word the lists don't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspelt {
    pub at: SpeltText,
    /// Where it is in the text.
    pub range: Range<usize>,
    pub word: String,
    /// It can't be changed here: it is another plan's, or worked out or chosen from a list.
    pub read_only: bool,
}

impl Project {
    /// The texts of these parts, in the plan's order, and whether each can only be read here.
    fn spelt_texts(&self, parts: SpeltParts) -> impl Iterator<Item = (SpeltText, &str, bool)> {
        let of = move |row: SpeltRow, name: bool, custom: &std::collections::BTreeMap<CustomField, FieldValue>, theirs: bool| {
            let table = if matches!(row, SpeltRow::Task(_)) { FieldTable::Task } else { FieldTable::Resource };
            // Worked out, or chosen from a list.
            let given = |f: &CustomField| self.fields(table).get(f).is_some_and(|s| !s.formula.is_empty() || !s.lookup.is_empty());
            let mut out = Vec::new();
            if name {
                out.push((SpeltText { row, part: SpeltPart::Name }, theirs));
            }
            if parts.notes {
                out.push((SpeltText { row, part: SpeltPart::Notes }, theirs));
            }
            if parts.fields {
                let texts = custom.keys().filter(|f| f.kind() == FieldKind::Text);
                out.extend(texts.map(|f| (SpeltText { row, part: SpeltPart::Field(*f) }, theirs || given(f))));
            }
            out
        };
        let tasks = self.tasks.iter().flat_map(move |t| of(SpeltRow::Task(t.id), parts.tasks, &t.details.custom, t.details.external.is_some()));
        let people =
            self.resources.iter().flat_map(move |r| of(SpeltRow::Resource(r.id), parts.resources, &r.details.custom, r.details.from.is_some()));
        tasks.chain(people).filter_map(|(at, theirs)| Some((at, self.spelt_text(at)?, theirs)))
    }

    /// The text at `at`; none when there is none there now.
    pub fn spelt_text(&self, at: SpeltText) -> Option<&str> {
        let (name, notes, custom) = match at.row {
            SpeltRow::Task(id) => self.task(id).ok().map(|t| (&t.name, &t.details.notes, &t.details.custom))?,
            SpeltRow::Resource(id) => self.resource(id).ok().map(|r| (&r.name, &r.details.notes, &r.details.custom))?,
        };
        match at.part {
            SpeltPart::Name => Some(name),
            SpeltPart::Notes => Some(notes),
            SpeltPart::Field(f) => match custom.get(&f)? {
                FieldValue::Text(t) => Some(t),
                _ => None,
            },
        }
    }

    /// The words of these parts that `speller` doesn't know and aren't in `ignored`, in the plan's
    /// order; from the letter `from` of one text on, where one is given.
    pub fn misspelt<'a>(
        &'a self,
        speller: &'a Speller,
        parts: SpeltParts,
        ignored: &'a BTreeSet<String>,
        from: Option<(SpeltText, usize)>,
    ) -> impl Iterator<Item = Misspelt> + 'a {
        // One that has gone is no place to start from.
        let from = from.filter(|(at, _)| self.spelt_texts(parts).any(|(text, _, _)| text == *at));
        let rest = self.spelt_texts(parts).skip_while(move |(at, _, _)| from.is_some_and(|(first, _)| first != *at));
        rest.flat_map(move |(at, text, read_only)| {
            let start = from.filter(|(first, _)| *first == at).map_or(0, |(_, n)| n);
            let word = move |r: Range<usize>| Some((r.clone(), text.get(r)?));
            let new = words(text).into_iter().filter(move |r| r.start >= start).filter_map(word);
            new.filter(|(_, w)| !ignored.contains(&spelling_key(w)) && !speller.knows(w)).map(move |(range, word)| Misspelt {
                at,
                range,
                word: word.to_owned(),
                read_only,
            })
        })
    }
}

/// `with` in place of the word at `range` of `text`, with its capital where that has one.
pub fn respelt(text: &str, range: &Range<usize>, with: &str) -> Option<String> {
    let word = text.get(range.clone())?;
    let capital = word.chars().next().is_some_and(char::is_uppercase);
    let mut letters = with.chars();
    let with = match letters.next() {
        Some(first) if capital && first.is_lowercase() => first.to_uppercase().chain(letters).collect(),
        _ => with.to_owned(),
    };
    Some(format!("{}{with}{}", text.get(..range.start)?, text.get(range.end..)?))
}

/// The words of `text` to look up, where they are in it: letters with the apostrophes between them. Passed
/// over: words with digits, in capitals throughout, of one letter, longer than any name, in letters
/// other than Latin ones, and web, mail and file addresses.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for piece in text.split_inclusive(char::is_whitespace) {
        if !is_address(piece.trim()) {
            words_in(piece, from, &mut out);
        }
        from += piece.len();
    }
    out
}

fn is_address(s: &str) -> bool {
    let s = s.trim_start_matches(|c: char| !c.is_alphanumeric() && c != '/' && c != '\\');
    let drive = s.get(1..3).is_some_and(|r| r == ":\\" || r == ":/");
    let file = s.rsplit_once('.').is_some_and(|(name, ext)| {
        let ext = ext.trim_end_matches(|c: char| !c.is_alphanumeric());
        !name.is_empty() && (2..=12).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    });
    s.contains("://") || s.contains('@') || s.contains('\\') || s.to_ascii_lowercase().starts_with("www.") || s.starts_with('/') || drive || file
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}')
}

fn words_in(piece: &str, start: usize, out: &mut Vec<Range<usize>>) {
    let part = |c: char| c.is_alphanumeric() || is_apostrophe(c) || c == '_';
    let mut at = 0;
    for run in piece.split_inclusive(|c| !part(c)) {
        let word = run.trim_end_matches(|c| !part(c)).trim_end_matches(is_apostrophe);
        let trimmed = word.trim_start_matches(is_apostrophe);
        let first = at + word.len() - trimmed.len();
        at += run.len();
        let letters = trimmed.chars().filter(|c| !is_apostrophe(*c));
        let latin = |c: char| c.is_alphabetic() && (c as u32) < 0x250;
        let n = letters.clone().count();
        if (2..=MAX_LETTERS).contains(&n) && letters.clone().all(latin) && !letters.clone().all(char::is_uppercase) {
            out.push(start + first..start + first + trimmed.len());
        }
    }
}

/// A letter without its accent, as the word lists have it.
fn plain(c: char) -> char {
    match c {
        'à'..='å' => 'a',
        'À'..='Å' => 'A',
        'ç' => 'c',
        'Ç' => 'C',
        'è'..='ë' => 'e',
        'È'..='Ë' => 'E',
        'ì'..='ï' => 'i',
        'Ì'..='Ï' => 'I',
        'ñ' => 'n',
        'Ñ' => 'N',
        'ò'..='ö' => 'o',
        'Ò'..='Ö' => 'O',
        'ù'..='ü' => 'u',
        'Ù'..='Ü' => 'U',
        '\u{2019}' => '\'',
        _ => c,
    }
}

/// The words of one kind of English, with those the owner added.
pub struct Speller {
    list: spellbook::Dictionary,
    /// Those the lists mark as never to be suggested: the crate offers some all the same.
    unsaid: BTreeSet<&'static str>,
    /// In small letters, with plain apostrophes.
    added: BTreeSet<String>,
}

/// The same for a word however its letters and its apostrophe are.
pub fn spelling_key(word: &str) -> String {
    word.trim().to_lowercase().replace('\u{2019}', "'")
}

impl Speller {
    /// None only if the lists in the program were damaged.
    pub fn new(english: English) -> Option<Speller> {
        let own = match english {
            English::British => include_str!("../assets/spelling/en_GB.dic"),
            English::American => include_str!("../assets/spelling/en_US.dic"),
        };
        let both = include_str!("../assets/spelling/english.dic");
        let count = both.lines().count().saturating_add(own.lines().count());
        let list = spellbook::Dictionary::new(include_str!("../assets/spelling/english.aff"), &format!("{count}\n{both}{own}")).ok()?;
        let marked = both.lines().chain(own.lines()).filter_map(|l| l.split_once('/')).filter(|(_, flags)| flags.contains('!'));
        Some(Speller { list, unsaid: marked.map(|(word, _)| word).collect(), added: BTreeSet::new() })
    }

    /// Whether `word` is one the lists mark, or made from one.
    fn is_unsaid(&self, word: &str) -> bool {
        let low = word.to_lowercase();
        // "Kick off" is two words.
        low.split(|c: char| !c.is_alphabetic()).any(|w| {
            let ends = ["", "s", "es", "ed", "er", "ers", "ing", "ings", "y"];
            let stem =
                |m: &str| ends.iter().any(|end| w.strip_suffix(end).is_some_and(|w| w == m || (!end.is_empty() && m.strip_suffix('e') == Some(w))));
            self.unsaid.iter().any(|m| stem(&m.to_lowercase()))
        })
    }

    /// Knows `word` from here on, however its letters are.
    pub fn add(&mut self, word: &str) {
        self.added.insert(spelling_key(word));
    }

    /// Whether a word that [`words`] found is spelt as it should be.
    pub fn knows(&self, word: &str) -> bool {
        let low = spelling_key(word);
        let whose = low.strip_suffix("'s");
        if self.added.contains(&low) || whose.is_some_and(|w| self.added.contains(w)) {
            return true;
        }
        let ascii: String = word.chars().map(plain).collect();
        // "Kick-off" and a task's first word are the words they are without the capital.
        self.list.check(&ascii) || self.list.check(&ascii.to_lowercase())
    }

    /// What may have been meant, the likeliest first; with a capital where `word` has one.
    pub fn suggest(&self, word: &str) -> Vec<String> {
        let ascii: String = word.chars().map(plain).collect();
        let mut out = Vec::new();
        let letters = ascii.chars().count();
        if letters <= MAX_LETTERS {
            self.list.suggester().with_ngram_suggestions(letters <= MAX_COMPARED).suggest(&ascii, &mut out);
        }
        out.retain(|w| !self.is_unsaid(w));
        out.truncate(MAX_SUGGESTED);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn found(text: &str) -> Vec<&str> {
        words(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn words_are_found_and_addresses_codes_and_capitals_passed_over() {
        assert_eq!(found("Don\u{2019}t move 'the crane' (kick-off)."), ["Don\u{2019}t", "move", "the", "crane", "kick", "off"]);
        assert_eq!(found("RIBA stage3 B2 a I task_no 任务 été"), ["été"]);
        for text in ["https://example.com/pland", "www.exampel.com", "me@exampel.com", "C:\\plna\\x", "/home/plna", "(plna.docx)", "\\\\srv\\plna"] {
            assert!(found(text).is_empty(), "{text}");
        }
        assert_eq!(found("Paint. Dry."), ["Paint", "Dry"]);
        assert!(found(&"a".repeat(65)).is_empty() && found("").is_empty());
    }

    #[test]
    fn each_english_knows_its_own_words_and_suggests_none_that_offend() {
        let (gb, us) = (Speller::new(English::British).unwrap(), Speller::new(English::American).unwrap());
        for (word, in_gb, in_us) in [
            ("colour", true, false),
            ("color", false, true),
            ("Organise", true, false),
            ("Organize", false, true),
            ("don\u{2019}t", true, true),
            ("don't", true, true),
            ("café", true, true),
            ("Scaffolding", true, true),
            ("scafolding", false, false),
        ] {
            assert_eq!((gb.knows(word), us.knows(word)), (in_gb, in_us), "{word}");
        }
        assert_eq!(gb.suggest("scafolding").first().map(String::as_str), Some("scaffolding"));
        assert_eq!(gb.suggest("Plastring").first().map(String::as_str), Some("Plastering"));
        // Those the lists mark: known, and never offered.
        let marked = include_str!("../assets/spelling/english.dic").lines().filter(|l| l.split_once('/').is_some_and(|(_, f)| f.contains('!')));
        let marked: Vec<&str> = marked.filter_map(|l| l.split('/').next()).collect();
        assert!(marked.len() > 10);
        for w in &marked {
            for near in [w[1..].to_owned(), format!("{w}{}", &w[w.len() - 1..]), format!("x{w}")] {
                let offered = gb.suggest(&near);
                let bad = |s: &String| s.to_lowercase().split(' ').any(|p| marked.contains(&p) || marked.contains(&p.trim_end_matches('s')));
                assert!(!offered.iter().any(bad), "{near}: {offered:?}");
            }
        }
    }

    #[test]
    fn an_added_word_is_known_however_it_is_written() {
        let mut s = Speller::new(English::British).unwrap();
        assert!(!s.knows("Storytold"));
        s.add("storytold");
        assert!(s.knows("Storytold") && s.knows("Storytold\u{2019}s") && !s.knows("Storytolds"));
    }

    #[test]
    fn a_plan_is_gone_through_in_order_from_where_it_was_left() {
        let mut p = Project::new("t", crate::Date::from_ymd(2026, 1, 5).unwrap());
        let a = p.add_task("Pant the wals", 480).unwrap();
        let b = p.add_task("Paint teh wals", 480).unwrap();
        p.set_notes(a, "Use teh ladder").unwrap();
        let bo = p.add_resource(Some("Plasterrer"), crate::ResourceType::Work, None).unwrap();
        let text = CustomField::from_name("Text1").unwrap();
        p.set_task_field(b, text, Some(FieldValue::Text("Hieght".into()))).unwrap();
        let s = Speller::new(English::British).unwrap();
        let none = BTreeSet::new();
        let found = |p: &Project, parts, ignored: &BTreeSet<String>, from| p.misspelt(&s, parts, ignored, from).map(|m| m.word).collect::<Vec<_>>();
        let all = SpeltParts::default();
        assert_eq!(found(&p, all, &none, None), ["wals", "teh", "teh", "wals", "Hieght", "Plasterrer"]);
        assert_eq!(found(&p, SpeltParts { notes: false, fields: false, ..all }, &none, None), ["wals", "teh", "wals", "Plasterrer"]);
        assert_eq!(found(&p, SpeltParts { tasks: false, resources: false, notes: false, ..all }, &none, None), ["Hieght"]);
        let at = SpeltText { row: SpeltRow::Task(b), part: SpeltPart::Name };
        assert_eq!(found(&p, all, &["wals".to_owned()].into(), Some((at, 9))), ["Hieght", "Plasterrer"]);
        let gone = SpeltText { row: SpeltRow::Task(TaskId(99)), part: SpeltPart::Name };
        assert_eq!(found(&p, all, &none, Some((gone, 0))).len(), 6);
        // Another plan's is read only.
        p.resource_mut(bo).unwrap().details.from = Some(crate::ResourceFrom { plan: "Other.projectcraft".into(), id: bo });
        assert_eq!(p.misspelt(&s, all, &none, None).map(|m| m.read_only).collect::<Vec<_>>(), [false, false, false, false, false, true]);
        assert_eq!(respelt("Teh café teh", &(0..3), "the").as_deref(), Some("The café teh"));
        assert_eq!(respelt("Teh café teh", &(10..13), "the").as_deref(), Some("Teh café the"));
        assert_eq!(respelt("é", &(1..2), "x"), None);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        /// The checker has unsafe code of its own: any text goes through it.
        #[test]
        fn any_text_is_checked(text in "\\PC{0,30}|[a-zA-Z'\u{2019}àéßœ -]{0,30}") {
            thread_local!(static S: Speller = Speller::new(English::British).unwrap());
            S.with(|s| {
                for r in words(&text) {
                    let word = text.get(r).unwrap();
                    if !s.knows(word) {
                        prop_assert!(s.suggest(word).len() <= MAX_SUGGESTED);
                    }
                }
                // Whatever the splitting would have passed over.
                s.knows(&text);
                s.suggest(&text);
                Ok(())
            })?;
        }
    }

    /// `cargo test --release -p projectcraft-model spelling -- --ignored --nocapture`
    #[test]
    #[ignore = "a speed check, in release"]
    fn five_thousand_tasks_are_checked_quickly() {
        let from = std::time::Instant::now();
        let s = Speller::new(English::British).unwrap();
        let load = from.elapsed();
        let text = "Erect the scaffolding on the north side and plaster the kitchen ceiling, then paint it twice in the colour chosen";
        let from = std::time::Instant::now();
        let all = (0..5_000).all(|_| words(text).into_iter().all(|r| s.knows(&text[r])));
        let check = from.elapsed();
        let worst = ["a".repeat(64), "scafoldinng".repeat(5), "Antidisestablishmentarianismz".to_owned()].map(|w| {
            let from = std::time::Instant::now();
            s.suggest(&w);
            from.elapsed()
        });
        println!("load {load:?}, 5,000 texts {check:?}, suggestions {worst:?}");
        assert!(all && check.as_millis() < 1_000 && worst.iter().all(|t| t.as_millis() < 500));
    }
}
