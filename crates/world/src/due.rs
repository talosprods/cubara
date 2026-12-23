//! One list of the things that will happen (`docs/SEASONS.md` §8.1): the
//! world's, not a chunk's. Ordered, saved, hashed.
//!
//! A leaf that has lost its trunk goes at a moment of its own; later a sapling
//! becomes a tree and a hole in the ice closes. Each is a place, a moment and
//! what happens there. **Chunks that are not loaded do not matter**: what
//! stands at a place is a function of the seed and the edits, so a leaf ten
//! kilometres from everybody falls in the tick it would have fallen in with a
//! player beside it. Nothing sleeps and nothing is caught up.
//!
//! The moment is counted in calendar time (`tick + time_offset`), so that
//! `/time` can age a sapling too; this module only keeps the numbers it is
//! given and does not know what they count.

use std::collections::{BTreeMap, BTreeSet};

/// What happens at a place when its moment comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    /// A leaf without a trunk goes, and perhaps leaves a sapling (§8.4).
    Fall,
}

impl What {
    /// The name a save writes, so a save never holds a number whose meaning a
    /// later build changed.
    pub fn name(self) -> &'static str {
        match self {
            What::Fall => "fall",
        }
    }

    pub fn from_name(name: &str) -> Option<What> {
        match name {
            "fall" => Some(What::Fall),
            _ => None,
        }
    }
}

/// The list. One entry a place; an entry goes when the block it is about goes.
///
/// Two maps over the same entries: by place, for "is there something due
/// here", and by moment, for "what is due first". Both are ordered, so which
/// entry is next, and so what a save and a hash see, never depends on a hash
/// seed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DueList {
    at: BTreeMap<[i32; 3], (u64, What)>,
    order: BTreeSet<(u64, [i32; 3])>,
}

impl DueList {
    pub fn new() -> DueList {
        DueList::default()
    }

    pub fn len(&self) -> usize {
        self.at.len()
    }

    pub fn is_empty(&self) -> bool {
        self.at.is_empty()
    }

    /// What is due at `pos`, and when.
    pub fn get(&self, pos: [i32; 3]) -> Option<(u64, What)> {
        self.at.get(&pos).copied()
    }

    /// Put `what` due at `pos` at `moment`, in place of whatever was there.
    pub fn insert(&mut self, pos: [i32; 3], moment: u64, what: What) {
        self.remove(pos);
        self.at.insert(pos, (moment, what));
        self.order.insert((moment, pos));
    }

    /// Take the entry at `pos` off the list, reporting it.
    pub fn remove(&mut self, pos: [i32; 3]) -> Option<(u64, What)> {
        let old = self.at.remove(&pos)?;
        self.order.remove(&(old.0, pos));
        Some(old)
    }

    /// The first entry that is due at `now`: the one comparison a tick costs
    /// when nothing is.
    pub fn first_due(&self, now: u64) -> Option<([i32; 3], What)> {
        let &(moment, pos) = self.order.first()?;
        (moment <= now).then(|| (pos, self.at[&pos].1))
    }

    /// Every entry, in the order of their places: what a save and a hash fold.
    pub fn iter(&self) -> impl Iterator<Item = ([i32; 3], u64, What)> + '_ {
        self.at
            .iter()
            .map(|(&pos, &(moment, what))| (pos, moment, what))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_due_is_the_earliest_moment_then_the_lowest_place() {
        let mut list = DueList::new();
        list.insert([5, 0, 0], 100, What::Fall);
        list.insert([1, 0, 0], 100, What::Fall);
        list.insert([9, 0, 0], 50, What::Fall);
        assert_eq!(list.first_due(49), None, "nothing is due yet");
        assert_eq!(list.first_due(50), Some(([9, 0, 0], What::Fall)));
        list.remove([9, 0, 0]);
        assert_eq!(list.first_due(100), Some(([1, 0, 0], What::Fall)));
    }

    #[test]
    fn one_entry_a_place_and_both_views_agree() {
        let mut list = DueList::new();
        list.insert([0, 0, 0], 10, What::Fall);
        list.insert([0, 0, 0], 20, What::Fall);
        assert_eq!(list.len(), 1);
        assert_eq!(list.get([0, 0, 0]), Some((20, What::Fall)));
        assert_eq!(list.first_due(15), None, "the old moment must be gone");
        assert_eq!(list.remove([0, 0, 0]), Some((20, What::Fall)));
        assert!(list.is_empty());
        assert_eq!(list.first_due(u64::MAX), None);
    }

    #[test]
    fn what_has_names_that_come_back() {
        assert_eq!(What::from_name(What::Fall.name()), Some(What::Fall));
        assert_eq!(What::from_name("grow"), None);
    }
}
