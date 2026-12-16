//! The cache of regions: an accelerator and nothing else (§3, §12.3 item 6).
//!
//! A `Mutex<BTreeMap>` from region to entry. An entry is *being made* or *made*.
//! Computing happens outside the lock; a second thread that needs a region that
//! is being made waits for it instead of making it again. Eviction is per map
//! level: the entry used longest ago, by a counter inside the cache (no clock),
//! and never one somebody still holds an `Arc` of. **Nothing observable may
//! depend on what is in it**: a region is a pure value of its key, and
//! `a_cold_cache_and_one_warmed_from_far_away_agree` is the judge.

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex};

use super::ground::Made;
use super::LEVELS;

/// Which region: map level and region indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RegionKey {
    pub level: u8,
    pub rx: i64,
    pub rz: i64,
}

impl RegionKey {
    pub fn new(level: usize, rx: i64, rz: i64) -> Self {
        Self {
            level: level as u8,
            rx,
            rz,
        }
    }
}

/// How many regions of each map level the cache keeps before it evicts. Chosen,
/// not derived: map level 3 must hold a 30 km view (about 700 regions of 2 km),
/// the others hold their view and the parents of a move.
pub const KEEP: [usize; LEVELS] = [16, 64, 512, 1536];

/// A region that is being made: the threads that need it wait here.
pub struct Pending {
    done: Mutex<bool>,
    wake: Condvar,
}

enum Slot {
    Making(Arc<Pending>),
    Made(Arc<Made>, u64),
}

struct Inner {
    map: BTreeMap<RegionKey, Slot>,
    /// Counts uses; the entry with the lowest count of its level goes first.
    counter: u64,
    keep: [usize; LEVELS],
}

pub struct Cache {
    inner: Mutex<Inner>,
}

/// What a thread finds when it looks for a region.
pub enum Lookup {
    Made(Arc<Made>),
    /// Somebody else is making it.
    Making(Arc<Pending>),
    /// Nobody: the caller must make it and then [`Cache::finish`] (or
    /// [`Cache::abandon`]).
    Absent(Arc<Pending>),
}

impl Cache {
    pub fn new(keep: [usize; LEVELS]) -> Self {
        Self {
            inner: Mutex::new(Inner {
                map: BTreeMap::new(),
                counter: 0,
                keep,
            }),
        }
    }

    /// Look the region up; if nobody has it or is making it, mark it as being
    /// made by the caller.
    pub fn lookup(&self, key: RegionKey) -> Lookup {
        let mut c = self.inner.lock().unwrap();
        c.counter += 1;
        let stamp = c.counter;
        match c.map.get_mut(&key) {
            Some(Slot::Made(m, used)) => {
                *used = stamp;
                Lookup::Made(m.clone())
            }
            Some(Slot::Making(p)) => Lookup::Making(p.clone()),
            None => {
                let p = Arc::new(Pending {
                    done: Mutex::new(false),
                    wake: Condvar::new(),
                });
                c.map.insert(key, Slot::Making(p.clone()));
                Lookup::Absent(p)
            }
        }
    }

    /// The region if it is made; never starts to make it, never waits.
    pub fn peek(&self, key: RegionKey) -> Option<Arc<Made>> {
        let c = self.inner.lock().unwrap();
        match c.map.get(&key) {
            Some(Slot::Made(m, _)) => Some(m.clone()),
            _ => None,
        }
    }

    /// The state of a region without touching it: made, being made, or neither.
    pub fn state(&self, key: RegionKey) -> Option<bool> {
        let c = self.inner.lock().unwrap();
        c.map.get(&key).map(|s| matches!(s, Slot::Made(..)))
    }

    /// The caller made the region: keep it, wake the waiters, evict if over.
    pub fn finish(&self, key: RegionKey, p: &Pending, made: Arc<Made>) {
        {
            let mut c = self.inner.lock().unwrap();
            c.counter += 1;
            let stamp = c.counter;
            c.map.insert(key, Slot::Made(made, stamp));
            let level = key.level as usize;
            let keep = c.keep[level];
            let mut count = c
                .map
                .iter()
                .filter(|(k, s)| k.level as usize == level && matches!(s, Slot::Made(..)))
                .count();
            while count > keep {
                // The least recently used one that nobody holds.
                let victim = c
                    .map
                    .iter()
                    .filter_map(|(k, s)| match s {
                        Slot::Made(m, used)
                            if k.level as usize == level
                                && *k != key
                                && Arc::strong_count(m) == 1 =>
                        {
                            Some((*used, *k))
                        }
                        _ => None,
                    })
                    .min();
                match victim {
                    Some((_, k)) => {
                        c.map.remove(&k);
                        count -= 1;
                    }
                    // Everything left is held by somebody: go over rather than
                    // take a region from a holder.
                    None => break,
                }
            }
        }
        p.set_done();
    }

    /// The caller could not make the region (it panicked): forget it and wake the
    /// waiters, who will try themselves.
    pub fn abandon(&self, key: RegionKey, p: &Pending) {
        {
            let mut c = self.inner.lock().unwrap();
            if matches!(c.map.get(&key), Some(Slot::Making(_))) {
                c.map.remove(&key);
            }
        }
        p.set_done();
    }

    /// How many regions of each map level are made, and their bytes.
    pub fn census(&self) -> [(usize, usize); LEVELS] {
        let c = self.inner.lock().unwrap();
        let mut out = [(0, 0); LEVELS];
        for (k, s) in c.map.iter() {
            if let Slot::Made(m, _) = s {
                let o = &mut out[k.level as usize];
                o.0 += 1;
                o.1 += m.bytes();
            }
        }
        out
    }

    /// Drop every region nobody holds (a test, a settings change).
    pub fn clear(&self) {
        let mut c = self.inner.lock().unwrap();
        c.map
            .retain(|_, s| !matches!(s, Slot::Made(m, _) if Arc::strong_count(m) == 1));
    }
}

impl Pending {
    fn set_done(&self) {
        *self.done.lock().unwrap() = true;
        self.wake.notify_all();
    }

    /// Wait until the region is made (or abandoned).
    pub fn wait(&self) {
        let mut d = self.done.lock().unwrap();
        while !*d {
            d = self.wake.wait(d).unwrap();
        }
    }
}

/// Makes sure a region being made is abandoned if the maker panics.
pub struct MakerGuard<'a> {
    pub cache: &'a Cache,
    pub key: RegionKey,
    pub pending: Arc<Pending>,
    pub finished: bool,
}

impl Drop for MakerGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.cache.abandon(self.key, &self.pending);
        }
    }
}
