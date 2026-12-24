//! Something for each assignment of a schedule, by its task and resource: worked out all at once
//! and then only read. So it is one list in order, not a tree: a plan at the assignment cap has a
//! million of them, and a tree is as much memory again to fill, every time it is scheduled.

use crate::{ResourceId, TaskId};

type Key = (TaskId, ResourceId);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PerAssignment<T>(Vec<(Key, T)>);

impl<T> Default for PerAssignment<T> {
    fn default() -> Self {
        PerAssignment(Vec::new())
    }
}

impl<T> PerAssignment<T> {
    /// Where `key` is, or would be.
    fn at(&self, key: &Key) -> usize {
        self.0.partition_point(|(k, _)| k < key)
    }

    pub fn get(&self, key: &Key) -> Option<&T> {
        self.0.get(self.at(key)).filter(|(k, _)| k == key).map(|(_, x)| x)
    }

    pub fn contains_key(&self, key: &Key) -> bool {
        self.get(key).is_some()
    }

    /// One task's, by resource.
    pub fn of(&self, task: TaskId) -> impl Iterator<Item = (ResourceId, &T)> {
        self.0.iter().skip(self.at(&(task, ResourceId(0)))).take_while(move |((t, _), _)| *t == task).map(|((_, r), x)| (*r, x))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Key, &T)> {
        self.0.iter().map(|(k, x)| (k, x))
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.0.iter().map(|(k, _)| k)
    }
}

/// As a map is made: of two with the same key, the last is kept.
impl<T> From<Vec<(Key, T)>> for PerAssignment<T> {
    fn from(mut all: Vec<(Key, T)>) -> Self {
        if !all.is_sorted_by(|a, b| a.0 < b.0) {
            all.sort_by_key(|(k, _)| *k);
            all.dedup_by(|later, kept| {
                let same = later.0 == kept.0;
                if same {
                    std::mem::swap(later, kept);
                }
                same
            });
        }
        PerAssignment(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_as_a_map_of_the_same_does() {
        let key = |t, r| (TaskId(t), ResourceId(r));
        for list in [vec![], vec![(key(1, 1), 'a')], vec![(key(2, 9), 'a'), (key(1, 2), 'b'), (key(2, 1), 'c'), (key(1, 2), 'd'), (key(1, 2), 'e')]] {
            let map: std::collections::BTreeMap<Key, char> = list.iter().copied().collect();
            let ours = PerAssignment::from(list);
            assert!(ours.iter().eq(map.iter()));
            assert!(ours.keys().eq(map.keys()));
            for t in 0..4 {
                assert!(ours.of(TaskId(t)).eq(map.iter().filter(|(k, _)| k.0 == TaskId(t)).map(|(k, x)| (k.1, x))));
                for r in 0..10 {
                    assert_eq!(ours.get(&key(t, r)), map.get(&key(t, r)));
                    assert_eq!(ours.contains_key(&key(t, r)), map.contains_key(&key(t, r)));
                }
            }
        }
    }
}
