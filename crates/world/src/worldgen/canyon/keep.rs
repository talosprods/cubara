//! What the maps keep of the canyons, and [`light`](crate::light) of the land: a
//! value per key, made once by the first that asks (the others wait for that
//! one), and the least recently asked forgotten once there are too many. An
//! accelerator (§3): an answer is the same whether it was kept or made again.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};

/// A value made once, by whoever asks first.
type Slot<V> = Arc<OnceLock<Arc<V>>>;

/// Of how many values one goes, once there are too many: a small store loses
/// one at a time, and a large one a few, so that it does not look through all
/// it has for every new one.
const GO_TOGETHER: usize = 512;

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
                let (_, &mut oldest, _) = stamps.select_nth_unstable(self.cap / GO_TOGETHER);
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

    /// The value of `key` if it is made: never makes one and never waits.
    pub(crate) fn peek(&self, key: K) -> Option<Arc<V>> {
        let inner = self.inner.lock().expect("keep");
        inner.map.get(&key).and_then(|(_, s)| s.get().cloned())
    }
}
