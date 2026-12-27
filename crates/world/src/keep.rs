//! A store of what is dear to make and never changes: what the maps keep of the
//! canyons, and [`light`](crate::light) of the land. A value per key, made once
//! by the first that asks (the others wait for that one), and the least recently
//! asked forgotten once there are too many. An accelerator
//! (`docs/PHASE3_ARCHITECTURE.md` §3): an answer is the same whether it was kept
//! or made again.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// A value made once, by whoever asks first.
type Slot<V> = Arc<OnceLock<Arc<V>>>;

/// A full store forgets one in so many of its values together, and at least one:
/// it looks through all it has to find them, and a large one would do that for
/// every new value.
const FORGET_ONE_IN: usize = 512;

/// Up to `cap` values by key.
pub(crate) struct Keep<K, V> {
    cap: usize,
    inner: Mutex<Inner<K, V>>,
}

struct Inner<K, V> {
    stamp: u64,
    /// Each key asked, with the stamp of when it was last asked.
    map: BTreeMap<K, (u64, Slot<V>)>,
}

impl<K: Ord + Copy, V> Keep<K, V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            cap,
            inner: Mutex::new(Inner {
                stamp: 0,
                map: BTreeMap::new(),
            }),
        }
    }

    /// The value of `key`, made by `make` if nobody has made it; if another
    /// thread is making it, wait for that one. `made` is told whether this call
    /// made it.
    pub(crate) fn get(&self, key: K, make: impl FnOnce() -> V) -> (Arc<V>, bool) {
        let slot = {
            let mut inner = self.inner.lock().expect("keep");
            inner.stamp += 1;
            let stamp = inner.stamp;
            if !inner.map.contains_key(&key) && inner.map.len() >= self.cap {
                // No two values were asked at one stamp.
                let mut stamps: Vec<u64> = inner.map.values().map(|(s, _)| *s).collect();
                let (_, &mut oldest, _) = stamps.select_nth_unstable(self.cap / FORGET_ONE_IN);
                inner.map.retain(|_, (s, _)| *s > oldest);
            }
            let entry = inner
                .map
                .entry(key)
                .or_insert_with(|| (stamp, Arc::new(OnceLock::new())));
            entry.0 = stamp;
            entry.1.clone()
        };
        let mut made = false;
        let v = slot
            .get_or_init(|| {
                made = true;
                Arc::new(make())
            })
            .clone();
        (v, made)
    }

    /// The value of `key` if it is made, which is forgotten with this.
    pub(crate) fn take(&self, key: K) -> Option<Arc<V>> {
        let mut inner = self.inner.lock().expect("keep");
        let made = inner.map.get(&key)?.1.get().cloned()?;
        inner.map.remove(&key);
        Some(made)
    }

    /// The value of `key` if it is made: never makes one and never waits.
    pub(crate) fn peek(&self, key: K) -> Option<Arc<V>> {
        let inner = self.inner.lock().expect("keep");
        inner.map.get(&key).and_then(|(_, s)| s.get().cloned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A full store forgets what was asked for longest ago and nothing else, a
    /// few at a time where it is large, and makes it again when it is asked for.
    #[test]
    fn what_was_asked_longest_ago_is_forgotten_first() {
        for (cap, together) in [(1, 1), (4, 1), (2048, 5)] {
            let keep = Keep::new(cap);
            for key in 0..cap {
                assert!(keep.get(key, || key).1, "{key} was not made");
            }
            // The first is now the newest.
            assert!(!keep.get(0, || unreachable!("it is kept")).1);
            keep.get(cap, || cap);
            let gone: Vec<usize> = (0..cap).filter(|&key| keep.peek(key).is_none()).collect();
            let oldest = if cap == 1 { 0 } else { 1 };
            let expected: Vec<usize> = (oldest..oldest + together).collect();
            assert_eq!(gone, expected, "of a store of {cap}");
            assert_eq!(keep.get(gone[0], || 7), (Arc::new(7), true));
        }
    }
}
