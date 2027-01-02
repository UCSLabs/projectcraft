//! Spelling: checking the plan's texts, and the words the owner added, which are kept on this computer
//! and never in a plan.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::model::{English, Misspelt, Speller, SpeltPart, SpeltParts, SpeltRow, SpeltText, respelt, spelling_key};
use crate::{CmdError, Session, create_private_dir_all, object, str_param, write_private};

/// The most words the owner can add.
pub const MAX_ADDED: usize = 10_000;
const MAX_WORDS_FILE: u64 = 1024 * 1024;
const MAX_WORD: usize = 64;
/// The most words `project.checkSpelling` tells of.
const MAX_FOUND: usize = 1_000;

/// The owner's words: a file of theirs, a word a line.
#[derive(Debug, Clone)]
pub struct OwnWords {
    file: PathBuf,
}

/// A word that can be one: letters, with apostrophes between them.
fn is_word(w: &str) -> bool {
    let parts = || w.split('\'');
    (2..=MAX_WORD).contains(&w.chars().count()) && parts().all(|p| !p.is_empty() && p.chars().all(char::is_alphabetic))
}

impl OwnWords {
    pub fn new(file: PathBuf) -> OwnWords {
        OwnWords { file }
    }

    fn damaged(&self) -> PathBuf {
        self.file.with_extension("damaged.txt")
    }

    /// The words, and whether part of the file couldn't be read: that file is then kept beside, as it was.
    pub fn read(&self) -> Result<(BTreeSet<String>, Option<PathBuf>), CmdError> {
        let bad = |e: std::io::Error| CmdError::Io(format!("{}: {e}", self.file.display()));
        if !crate::disk::is_file(&self.file) {
            return Ok((BTreeSet::new(), None));
        }
        let bytes = crate::disk::read(&self.file, MAX_WORDS_FILE).map_err(bad)?;
        let whole = bytes.len() as u64 <= MAX_WORDS_FILE;
        let text = String::from_utf8_lossy(&bytes);
        let lines = || text.lines().map(str::trim).filter(|l| !l.is_empty());
        let words: BTreeSet<String> = lines().filter(|l| is_word(l)).take(MAX_ADDED).map(str::to_owned).collect();
        if whole && lines().count() <= MAX_ADDED && lines().all(is_word) {
            return Ok((words, None));
        }
        write_private(&self.damaged(), &bytes).map_err(bad)?;
        self.write(&words)?;
        Ok((words, Some(self.damaged())))
    }

    fn write(&self, words: &BTreeSet<String>) -> Result<(), CmdError> {
        let bad = |e: std::io::Error| CmdError::Io(format!("{}: {e}", self.file.display()));
        self.file.parent().map_or(Ok(()), create_private_dir_all).map_err(bad)?;
        let text: String = words.iter().map(|w| format!("{w}\n")).collect();
        write_private(&self.file, text.as_bytes()).map_err(bad)
    }

    /// Adds a word to those there now, which another window may have added to.
    /// lean: two windows adding in the same moment may lose one; the word is asked about again then.
    fn add(&self, word: &str) -> Result<BTreeSet<String>, CmdError> {
        let word = word.trim().replace('\u{2019}', "'");
        if !is_word(&word) {
            return Err(CmdError::Params(format!("{:?} isn't a word to add", word.chars().take(60).collect::<String>())));
        }
        let (mut words, _) = self.read()?;
        words.insert(word);
        if words.len() > MAX_ADDED {
            return Err(CmdError::Params(format!("at most {MAX_ADDED} words can be added")));
        }
        self.write(&words)?;
        Ok(words)
    }
}

/// The lists of one kind of English, with the owner's words, kept once made.
pub(crate) struct Loaded {
    english: English,
    speller: Speller,
}

pub(crate) fn check_schema() -> Value {
    let part = |what: &str| json!({"type": "boolean", "description": format!("whether {what} are checked; default true")});
    object(
        json!({"tasks": part("task names"), "resources": part("resource names"), "notes": part("notes"), "fields": part("custom text fields")}),
        &[],
    )
}

pub(crate) fn add_schema() -> Value {
    object(json!({"word": {"type": "string", "description": "the word, for every plan on this computer"}}), &["word"])
}

impl Session {
    /// Where the owner's words are; none until the program says.
    pub fn set_words(&mut self, file: Option<&Path>) {
        self.words = file.map(|f| OwnWords::new(f.to_path_buf()));
        self.speller = None;
    }

    /// The owner's words are where `other` has them.
    pub fn keep_words_of(&mut self, other: &Session) {
        self.words = other.words.clone();
    }

    pub fn words(&self) -> Option<&OwnWords> {
        self.words.as_ref()
    }

    /// Reads the owner's words again before a check. Where the file was damaged, where it was put.
    pub fn load_words(&mut self) -> Result<Option<PathBuf>, CmdError> {
        self.speller = None;
        let english = self
            .project
            .options
            .spelling
            .english()
            .ok_or_else(|| CmdError::Params("spelling is off for this plan: choose a language in Project \u{25b8} Options to check it".into()))?;
        let mut speller = Speller::new(english).ok_or_else(|| CmdError::Io("the word lists can't be read".into()))?;
        let read = self.words.as_ref().map(OwnWords::read);
        // Without them the plan can still be checked.
        let damaged = match read {
            Some(Ok((words, damaged))) => {
                words.iter().for_each(|w| speller.add(w));
                Ok(damaged)
            }
            Some(Err(e)) => Err(e),
            None => Ok(None),
        };
        self.speller = Some(Loaded { english, speller });
        damaged
    }

    /// The speller, as [`Session::load_words`] left it for the plan's language.
    pub fn speller(&self) -> Option<&Speller> {
        self.speller.as_ref().filter(|l| Some(l.english) == self.project.options.spelling.english()).map(|l| &l.speller)
    }

    /// What the last `project.checkSpelling` found, a line for each word.
    pub fn misspelt_text(&self) -> String {
        let all = &self.misspelt;
        if all.is_empty() {
            return "No word is unknown".into();
        }
        let mut lines: Vec<String> = all.iter().map(|m| format!("{}: {}", self.spelt_place(m.at), m.word)).collect();
        if all.len() >= MAX_FOUND {
            lines.push(format!("Only the first {MAX_FOUND} are listed"));
        }
        lines.join("\n")
    }

    /// Where a text is, in words.
    fn spelt_place(&self, at: SpeltText) -> String {
        let p = &self.project;
        let (row, table) = match at.row {
            SpeltRow::Task(id) => (format!("Task {}", id.0), crate::model::FieldTable::Task),
            SpeltRow::Resource(id) => (format!("Resource {}", id.0), crate::model::FieldTable::Resource),
        };
        match at.part {
            SpeltPart::Name => format!("{row}, name"),
            SpeltPart::Notes => format!("{row}, notes"),
            SpeltPart::Field(f) => format!("{row}, {}", p.field_name(table, f)),
        }
    }

    pub(crate) fn spelling_command(&mut self, id: &str, params: &Value) -> Result<(), CmdError> {
        if id == "spelling.addWord" {
            let words = self.words.clone().ok_or_else(|| CmdError::Params("there is no place for the owner's words here".into()))?;
            words.add(str_param(params, "word")?)?;
            if let Some(l) = &mut self.speller {
                l.speller.add(str_param(params, "word")?);
            }
            return Ok(());
        }
        let on = |key: &str| params.get(key).and_then(Value::as_bool).unwrap_or(true);
        let parts = SpeltParts { tasks: on("tasks"), resources: on("resources"), notes: on("notes"), fields: on("fields") };
        self.load_words()?;
        let Some(speller) = self.speller() else { return Ok(()) };
        self.misspelt = self.project.misspelt(speller, parts, &BTreeSet::new(), None).take(MAX_FOUND).collect();
        Ok(())
    }

    /// Puts `with` in place of a word [`Project::misspelt`](crate::model::Project::misspelt) found, by the
    /// ordinary commands: there, or with `all` wherever these parts have that word. One undo step.
    pub fn respell(&mut self, found: &Misspelt, with: &str, all: Option<SpeltParts>) -> Result<(), CmdError> {
        let mut places = vec![(found.at, found.range.clone())];
        if let (Some(parts), Some(speller)) = (all, self.speller()) {
            let key = spelling_key(&found.word);
            let none = BTreeSet::new();
            let same = self.project.misspelt(speller, parts, &none, None).filter(|m| !m.read_only && spelling_key(&m.word) == key);
            places = same.map(|m| (m.at, m.range)).collect();
        }
        // From the end, so that what is before stays where it is.
        places.reverse();
        let group = self.begin_group();
        let mut done = Ok(());
        for (at, range) in places {
            let new = self.project.spelt_text(at).and_then(|text| respelt(text, &range, with));
            done = match new {
                Some(new) => {
                    let (id, params) = change(at, &new);
                    self.run(id, &params)
                }
                None => Err(CmdError::Params("that text has changed since".into())),
            };
            if done.is_err() {
                break;
            }
        }
        let steps = self.steps(true).count();
        self.end_group(group);
        if done.is_err() && steps > 0 {
            // Not half of them.
            self.run("edit.undo", &json!({}))?;
        }
        done
    }
}

/// The command that makes the text at `at` this.
fn change(at: SpeltText, text: &str) -> (&'static str, Value) {
    match (at.row, at.part) {
        (SpeltRow::Task(id), SpeltPart::Name) => ("task.rename", json!({"id": id.0, "name": text})),
        (SpeltRow::Task(id), SpeltPart::Notes) => ("task.setNotes", json!({"id": id.0, "notes": text})),
        (SpeltRow::Task(id), SpeltPart::Field(f)) => ("task.setField", json!({"ids": [id.0], "field": f.name(), "value": text})),
        (SpeltRow::Resource(id), SpeltPart::Name) => ("resource.rename", json!({"id": id.0, "name": text})),
        (SpeltRow::Resource(id), SpeltPart::Notes) => ("resource.set", json!({"id": id.0, "notes": text})),
        (SpeltRow::Resource(id), SpeltPart::Field(f)) => ("resource.setField", json!({"id": id.0, "field": f.name(), "value": text})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Session {
        let mut s = Session::new(crate::model::Project::new("t", "2026-01-05".parse().unwrap()));
        s.run("task.add", &json!({"name": "Teh wals"})).unwrap();
        s.run("task.add", &json!({"name": "Paint teh door"})).unwrap();
        s.run("task.setNotes", &json!({"id": 1, "notes": "teh teh"})).unwrap();
        s.run("resource.add", &json!({"name": "Plasterrer"})).unwrap();
        s.run("resource.add", &json!({"name": "Plasterer"})).unwrap();
        s
    }

    #[test]
    fn a_word_is_changed_here_or_everywhere_in_one_step() {
        let mut s = plan();
        s.run("project.checkSpelling", &json!({})).unwrap();
        assert_eq!(s.misspelt_text().lines().collect::<Vec<_>>()[..3], ["Task 1, name: Teh", "Task 1, name: wals", "Task 1, notes: teh"]);
        let found = s.misspelt.clone();
        let before = s.project.clone();
        s.respell(&found[1], "walls", None).unwrap();
        assert_eq!(s.project.tasks[0].name, "Teh walls");
        s.run("edit.undo", &json!({})).unwrap();
        assert!(s.project == before);
        s.respell(&found[0], "the", Some(SpeltParts::default())).unwrap();
        assert_eq!((s.project.tasks[0].name.as_str(), s.project.tasks[1].name.as_str()), ("The wals", "Paint the door"));
        assert_eq!(s.project.tasks[0].details.notes, "the the");
        s.run("edit.undo", &json!({})).unwrap();
        assert!(s.project == before, "one step");
        // A name another resource has is refused, and nothing changes.
        let last = found.last().unwrap();
        assert!(s.respell(last, "Plasterer", Some(SpeltParts::default())).is_err() && s.project == before);
        s.run("task.rename", &json!({"id": 1, "name": "x"})).unwrap();
        assert!(s.respell(&found[1], "walls", None).is_err());
        s.run("project.setOptions", &json!({"spelling": "Off"})).unwrap();
        assert!(s.run("project.checkSpelling", &json!({})).unwrap_err().to_string().contains("off for this plan"));
        s.run("project.setOptions", &json!({"spelling": "American English"})).unwrap();
        s.run("task.rename", &json!({"id": 1, "name": "Color"})).unwrap();
        s.run("project.checkSpelling", &json!({"notes": false, "resources": false})).unwrap();
        assert_eq!(s.misspelt_text(), "Task 2, name: teh");
    }

    #[test]
    fn the_owners_words_are_kept_for_every_plan_and_a_damaged_file_is_put_aside() {
        let dir = std::env::temp_dir().join(format!("projectcraft-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("settings").join("words.txt");
        let mut s = plan();
        assert!(s.run("spelling.addWord", &json!({"word": "wals"})).is_err(), "nowhere to keep it");
        s.set_words(Some(&file));
        s.run("spelling.addWord", &json!({"word": "wals"})).unwrap();
        for bad in ["", "two words", "a\nb", "../x", "x1"] {
            assert!(s.run("spelling.addWord", &json!({"word": bad})).is_err(), "{bad:?}");
        }
        let mut other = plan();
        other.set_words(Some(&file));
        other.run("project.checkSpelling", &json!({})).unwrap();
        assert!(!other.misspelt_text().contains("wals") && !other.save_json().unwrap().contains("words"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let damaged = b"wals\n\xff\xfe\x00 {\nTeh\n".to_vec();
        std::fs::write(&file, &damaged).unwrap();
        let aside = other.load_words().unwrap().unwrap();
        assert_eq!(std::fs::read(&aside).unwrap(), damaged);
        assert!(other.speller().unwrap().knows("teh") && other.load_words().unwrap().is_none(), "the good words stay, and it is said once");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
