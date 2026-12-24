//! WBS codes: the outline number, or with a definition a prefix and each level's part from its code
//! mask (`Test-AA.001`). A code is worked out from the task's place, so it follows a move or an
//! indent; one typed over it stays until it is renumbered.
//! lean: Microsoft Project keeps a masked code when a task above it is deleted, until a renumber.
//! Kept codes would have to be stored for every task and settled on every edit.

use serde::{Deserialize, Serialize};

use crate::details::{one_line, within};
use crate::lookup::{check_levels, mask_level};
use crate::{CodeKind, MAX_WBS, MaskLevel, ModelError, Outline, Project, TaskId};

/// Most characters of the prefix.
pub const MAX_WBS_PREFIX: usize = 50;

/// How the project's WBS codes are made.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WbsCodes {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// Each level's part, from the top; a number and a full stop after them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mask: Vec<MaskLevel>,
    /// A code typed can't be another task's.
    #[serde(skip_serializing_if = "crate::is_false")]
    pub unique: bool,
}

impl WbsCodes {
    pub fn is_default(&self) -> bool {
        *self == WbsCodes::default()
    }

    /// Whether codes are the plain outline numbers.
    fn plain(&self) -> bool {
        self.prefix.is_empty() && self.mask.is_empty()
    }

    fn level(&self, i: usize) -> MaskLevel {
        if i < self.mask.len() { mask_level(&self.mask, i) } else { MaskLevel { kind: CodeKind::Numbers, ..MaskLevel::default() } }
    }

    pub fn check(&self) -> Result<(), ModelError> {
        within(&self.prefix, MAX_WBS_PREFIX, "the WBS prefix")?;
        if one_line(&self.prefix) != self.prefix {
            return Err(ModelError::Invalid("the WBS prefix is one line, with no blank at its ends".into()));
        }
        check_levels(&self.mask).map_err(ModelError::Invalid)?;
        if self.mask.iter().any(|m| m.separator.chars().any(char::is_whitespace)) {
            return Err(ModelError::Invalid("a WBS separator can't be a blank".into()));
        }
        let long = self
            .mask
            .iter()
            .fold(self.prefix.chars().count(), |n, m| n.saturating_add(usize::from(m.length.max(1))).saturating_add(m.separator.chars().count()));
        if long > MAX_WBS {
            return Err(ModelError::Invalid(format!("the WBS code would be longer than {MAX_WBS} characters")));
        }
        Ok(())
    }
}

/// The `n`th part (from 1) of a level: `007`, `AB`, `aa`. Characters have no order, so stars stand
/// for what is to be typed. One past what the length holds is longer.
fn part(m: &MaskLevel, n: u32) -> String {
    let length = usize::from(m.length);
    let base = match m.kind {
        CodeKind::Numbers => return format!("{n:0>length$}"),
        CodeKind::Characters => return "*".repeat(length.max(1)),
        CodeKind::Uppercase => b'A',
        CodeKind::Lowercase => b'a',
    };
    let letter = |d: u32| char::from(base.saturating_add(u8::try_from(d % 26).unwrap_or(0)));
    let mut out = Vec::new();
    let mut left = n.saturating_sub(1);
    loop {
        out.push(letter(left));
        left /= 26;
        if left == 0 {
            break;
        }
        // Any length: A to Z, then AA. A set one counts from AA, so its next is BA.
        if length == 0 {
            left = left.saturating_sub(1);
            if left == 0 {
                out.push(letter(0));
                break;
            }
        }
    }
    while out.len() < length {
        out.push(letter(0));
    }
    out.iter().rev().collect()
}

impl Project {
    /// Each row's WBS code as it would be with none typed over it, and as it is.
    fn wbs_pairs(&self) -> Vec<(String, String)> {
        let outline = Outline::of(self);
        let shown = |t: &crate::Task, code: String| {
            let typed = if t.details.wbs.is_empty() { code.clone() } else { t.details.wbs.clone() };
            (code, typed)
        };
        if self.wbs.plain() {
            return self.tasks.iter().zip(outline.numbers()).map(|(t, n)| shown(t, n)).collect();
        }
        let mut count: Vec<u32> = Vec::new();
        let mut above: Vec<String> = Vec::new();
        let mut out = Vec::with_capacity(self.tasks.len());
        for (row, t) in self.tasks.iter().enumerate() {
            let depth = usize::try_from(outline.level(row)).unwrap_or(1).max(1);
            let parent = depth.saturating_sub(1);
            count.resize(depth, 0);
            above.truncate(parent);
            let n = count.last_mut().map_or(1, |n| {
                *n = n.saturating_add(1);
                *n
            });
            let start = match above.last() {
                Some(code) => format!("{code}{}", self.wbs.level(parent.saturating_sub(1)).separator),
                None => self.wbs.prefix.clone(),
            };
            let code: String = start.chars().chain(part(&self.wbs.level(parent), n).chars()).take(MAX_WBS).collect();
            let pair = shown(t, code);
            above.push(pair.1.clone());
            out.push(pair);
        }
        out
    }

    /// Each row's WBS code: the one typed, else the one its place gives it.
    pub fn wbs_codes(&self) -> Vec<String> {
        self.wbs_pairs().into_iter().map(|(_, shown)| shown).collect()
    }

    /// Each row's own part of its WBS code, after its summary task's code and the separator, or
    /// after the prefix. None where codes are outline numbers, and for one typed that doesn't begin so.
    pub fn wbs_parts(&self) -> Vec<Option<String>> {
        if self.wbs.plain() {
            return vec![None; self.tasks.len()];
        }
        let outline = Outline::of(self);
        let mut above: Vec<String> = Vec::new();
        let part = |(row, code): (usize, String)| {
            let parent = usize::try_from(outline.level(row)).unwrap_or(1).saturating_sub(1);
            above.truncate(parent);
            let own = match above.last() {
                Some(up) => code.strip_prefix(up.as_str()).and_then(|c| c.strip_prefix(self.wbs.level(parent.saturating_sub(1)).separator.as_str())),
                None => code.strip_prefix(self.wbs.prefix.as_str()),
            };
            let own = own.filter(|c| !c.is_empty()).map(str::to_owned);
            above.push(code);
            own
        };
        self.wbs_codes().into_iter().enumerate().map(part).collect()
    }

    /// Each row's WBS code were none typed over it.
    pub fn wbs_of_places(&self) -> Vec<String> {
        self.wbs_pairs().into_iter().map(|(place, _)| place).collect()
    }

    /// Types a WBS code over a task's own; empty, or its own, goes back to it.
    pub fn set_wbs(&mut self, id: TaskId, code: &str) -> Result<(), ModelError> {
        let code = one_line(code);
        within(&code, MAX_WBS, "the WBS code")?;
        let row = self.tasks.iter().position(|t| t.id == id).ok_or(ModelError::NoTask(id))?;
        let pairs = self.wbs_pairs();
        let own = pairs.get(row).is_some_and(|(place, _)| *place == code);
        if self.wbs.unique && !own && !code.is_empty() && pairs.iter().enumerate().any(|(i, (_, shown))| i != row && *shown == code) {
            return Err(ModelError::Invalid(format!("another task has the WBS code {code:?}")));
        }
        self.task_mut(id)?.details.wbs = if own { String::new() } else { code };
        Ok(())
    }

    /// Defines how WBS codes are made; codes typed stay.
    pub fn set_wbs_codes(&mut self, codes: WbsCodes) -> Result<(), ModelError> {
        codes.check()?;
        self.wbs = codes;
        self.settle_wbs();
        Ok(())
    }

    /// Forgets a typed code that is the one the task's place gives it.
    pub fn settle_wbs(&mut self) {
        let places = self.wbs_of_places();
        for (t, place) in self.tasks.iter_mut().zip(places) {
            if t.details.wbs == place {
                t.details.wbs.clear();
            }
        }
    }

    /// Takes away the codes typed over the given tasks', or every task's.
    pub fn renumber_wbs(&mut self, ids: Option<&[TaskId]>) -> Result<(), ModelError> {
        for id in ids.unwrap_or_default() {
            self.task(*id)?;
        }
        let chosen: Option<std::collections::HashSet<TaskId>> = ids.map(|l| l.iter().copied().collect());
        for t in self.tasks.iter_mut().filter(|t| chosen.as_ref().is_none_or(|c| c.contains(&t.id))) {
            t.details.wbs.clear();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MAX_CODE_LEVELS;

    fn level(kind: CodeKind, length: u8, separator: &str) -> MaskLevel {
        MaskLevel { kind, length, separator: separator.into() }
    }

    fn plan(levels: &[u32]) -> Project {
        let mut p = Project::new("t", "2026-01-05".parse().unwrap());
        for l in levels {
            let id = p.add_task("T", 480).unwrap();
            p.task_mut(id).unwrap().outline_level = *l;
        }
        p
    }

    /// The two examples in Microsoft's description of the WBS mask.
    #[test]
    fn the_published_examples_come_out_as_published() {
        let mut p = plan(&[1, 2, 2, 3, 3, 1]);
        let mask = vec![level(CodeKind::Numbers, 3, "."), level(CodeKind::Lowercase, 2, ".")];
        p.set_wbs_codes(WbsCodes { mask, ..WbsCodes::default() }).unwrap();
        assert_eq!(p.wbs_codes(), ["001", "001.aa", "001.ab", "001.ab.1", "001.ab.2", "002"]);

        let mut p = plan(&[1, 2, 2, 3, 1]);
        let mask = vec![level(CodeKind::Uppercase, 2, "."), level(CodeKind::Numbers, 3, "."), level(CodeKind::Characters, 0, ".")];
        p.set_wbs_codes(WbsCodes { prefix: "Test-".into(), mask, unique: true }).unwrap();
        assert_eq!(p.wbs_codes()[3], "Test-AA.002.*");
        p.set_wbs(p.tasks[3].id, "Test-AA.002.ThisIsATest").unwrap();
        assert_eq!(p.wbs_codes(), ["Test-AA", "Test-AA.001", "Test-AA.002", "Test-AA.002.ThisIsATest", "Test-AB"]);
        let parts = |p: &Project| p.wbs_parts().into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>();
        assert_eq!(parts(&p), ["AA", "001", "002", "ThisIsATest", "AB"]);
    }

    #[test]
    fn letters_and_numbers_count_on() {
        let up = |length, n| part(&level(CodeKind::Uppercase, length, "."), n);
        assert_eq!([1, 26, 27, 52, 53, 702, 703].map(|n| up(0, n)), ["A", "Z", "AA", "AZ", "BA", "ZZ", "AAA"]);
        assert_eq!([1, 26, 27, 676, 677].map(|n| up(2, n)), ["AA", "AZ", "BA", "ZZ", "BAA"]);
        assert_eq!(part(&level(CodeKind::Numbers, 2, "."), 100), "100");
        assert!(part(&level(CodeKind::Lowercase, 0, "."), u32::MAX).len() < 10);
    }

    #[test]
    fn typed_codes_stay_until_renumbered() {
        let mut p = plan(&[1, 2, 1]);
        let ids: Vec<TaskId> = p.tasks.iter().map(|t| t.id).collect();
        p.set_wbs(ids[0], "CIV").unwrap();
        assert_eq!(p.wbs_codes(), ["CIV", "1.1", "2"], "outline numbers don't follow a typed code");
        p.set_wbs_codes(WbsCodes { prefix: "P-".into(), unique: true, ..WbsCodes::default() }).unwrap();
        assert_eq!(p.wbs_codes(), ["CIV", "CIV.1", "P-2"]);
        assert!(p.set_wbs(ids[2], "CIV.1").is_err());
        p.set_wbs(ids[2], "X").unwrap();
        p.renumber_wbs(Some(&ids[..1])).unwrap();
        assert_eq!(p.wbs_codes(), ["P-1", "P-1.1", "X"]);
        p.renumber_wbs(None).unwrap();
        assert_eq!(p.wbs_codes()[2], "P-2");
        assert!(p.renumber_wbs(Some(&[TaskId(99)])).is_err());
        for bad in [
            WbsCodes { prefix: "x".repeat(MAX_WBS_PREFIX + 1), ..WbsCodes::default() },
            WbsCodes { mask: vec![level(CodeKind::Numbers, 255, ".")], ..WbsCodes::default() },
            WbsCodes { mask: vec![level(CodeKind::Numbers, 1, " ")], ..WbsCodes::default() },
            WbsCodes { mask: vec![MaskLevel::default(); MAX_CODE_LEVELS + 1], ..WbsCodes::default() },
        ] {
            assert!(p.set_wbs_codes(bad).is_err());
        }
    }
}
