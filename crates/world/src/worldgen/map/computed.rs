//! **The regions a test process has computed, read by the tests after**
//! (feature `shared-test-maps`, and this crate's own tests; the game is built
//! without this file).
//!
//! Nearly every test makes a world, nearly all of them of the same seed, and
//! each computed the same maps again before its first column. A region is a pure
//! function of what [`Recipe`] holds and of its [`RegionKey`], so here it is
//! computed once.
//!
//! **Only the computing is shared, never what a world knows.** Every [`Maps`]
//! (super::maps::Maps) keeps its own cache: a region is *made* there, and its
//! parents before it, exactly as without this -- it is only found here instead
//! of worked out. So a test that asks what is not known yet
//! (`surface_bound_known`, a stand-in over regions not made), what was made by
//! whom, or what is thrown out sees what it would see alone, whichever tests
//! ran before it.
//!
//! **A test of whether the computing itself is the same every time computes it
//! itself** ([`WorldGen::unshared`](crate::WorldGen::unshared),
//! [`World::unshared`](crate::World::unshared)): the pinned hashes, and every
//! "twice the same". Every `Maps::new` does; only
//! [`Maps::for_a_world`](super::maps::Maps::for_a_world) reads here.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::cache::{Cache, Lookup, MakerGuard, RegionKey};
use super::ground::Made;
use super::LEVELS;

/// Everything a region depends on besides its key: the seed of the maps. The
/// worlds that read here all have the game's own steepness and reach
/// ([`Maps::for_a_world`](super::maps::Maps::for_a_world)); a switch a world
/// can be made with (rock, lakes) belongs in here as soon as one is.
type Recipe = u64;

/// How many regions of each map level are kept for one recipe, the last used.
/// Chosen, not derived; what they take is held to [`MOST_BYTES`].
const KEEP: [usize; LEVELS] = [6, 24, 48, 192];
/// What one recipe's regions may take together.
#[cfg(test)]
const MOST_BYTES: usize = 64 << 20;
/// How many recipes are kept: the default seed, which nearly every test reads,
/// and the last few a test goes through. A test of two hundred seeds fills the
/// memory with neither its own nor instead of the default one's.
const RECIPES: usize = 4;

/// What has been computed, by recipe.
static COMPUTED: Mutex<Tables> = Mutex::new(Tables::NONE);

/// The tables there are, and for each how often it was asked for and when last,
/// in asks.
struct Tables {
    asks: u64,
    of: BTreeMap<Recipe, (u64, u64, Computed)>,
}

impl Tables {
    const NONE: Self = Self {
        asks: 0,
        of: BTreeMap::new(),
    };

    /// The table of `recipe`: the one there is, or a new one, for which of the
    /// others the least asked for goes (the longest ago of those).
    fn table(&mut self, recipe: Recipe) -> Computed {
        self.asks += 1;
        let new = || (0, 0, Computed(Arc::new(Cache::new(KEEP))));
        let (times, last, table) = self.of.entry(recipe).or_insert_with(new);
        (*times, *last) = (*times + 1, self.asks);
        let table = table.clone();
        if self.of.len() > RECIPES {
            let others = self.of.iter().filter(|(of, _)| **of != recipe);
            let least = others.min_by_key(|(_, (times, last, _))| (*times, *last));
            let least = *least.expect("more than one").0;
            self.of.remove(&least);
        }
        table
    }
}

/// The regions computed for one recipe.
#[derive(Clone)]
pub struct Computed(Arc<Cache>);

impl Computed {
    /// What this process has computed for `recipe`.
    pub fn of(recipe: Recipe) -> Self {
        let tables = COMPUTED.lock();
        tables.expect("no test panics in here").table(recipe)
    }

    /// Region `key`: as computed before, or computed now. A thread that asks
    /// for one another is computing waits for it; `compute` asks for none
    /// itself, so nobody waits in a circle.
    ///
    /// A copy: how many hold a `Made` is what a cache goes by to throw it out.
    pub fn region(&self, key: RegionKey, compute: impl FnOnce() -> Made) -> Made {
        loop {
            match self.0.lookup(key) {
                Lookup::Made(made) => return Made::clone(&made),
                Lookup::Making(pending) => pending.wait(),
                Lookup::Absent(pending) => {
                    let mut guard = MakerGuard {
                        cache: &self.0,
                        key,
                        pending,
                        finished: false,
                    };
                    let made = compute();
                    self.0
                        .finish(key, &guard.pending, Arc::new(Made::clone(&made)));
                    guard.finished = true;
                    return made;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::maps::Maps;
    use super::*;

    /// A seed no other test makes a world of.
    const OURS: u64 = 0x5A4E_D3A9;

    /// Everything a region holds, as bytes.
    fn bytes(made: &Made) -> Vec<u8> {
        let mut all = format!("{:?} {:?}", made.ground, made.water).into_bytes();
        all.extend(made.rivers.iter().flat_map(|r| r.to_bytes()));
        all
    }

    /// A region of every map level, the coarsest first.
    fn one_of_each() -> [RegionKey; LEVELS] {
        [(0, 0, 0), (1, 0, 1), (2, 3, 5), (3, 24, 41)]
            .map(|(level, x, z)| RegionKey::new(level, x, z))
    }

    /// **What another world computed is what this one would**: a region read
    /// here is, byte for byte, the one a world that reads nothing here makes --
    /// and it is read, not worked out again.
    #[test]
    fn a_region_another_world_computed_is_the_one_this_world_makes() {
        let (first, alone) = (Maps::for_a_world(OURS), Maps::new(OURS));
        let keys = one_of_each();
        let made = keys.map(|k| bytes(&first.made(k)));
        for (key, made) in keys.into_iter().zip(&made) {
            let read = Computed::of(OURS).region(key, || panic!("{key:?} worked out again"));
            assert!(*made == bytes(&read), "{key:?} changes in the table");
            let second = Maps::for_a_world(OURS).made(key);
            assert!(*made == bytes(&second), "{key:?} differs in a second world");
            assert!(*made == bytes(&alone.made(key)), "{key:?} is not its own");
        }
        let each = keys.map(|k| first.made(k).bytes());
        let all: usize = KEEP.iter().zip(each).map(|(n, bytes)| n * bytes).sum();
        println!("a region takes {each:?} bytes, all that are kept {all}");
        assert!(all <= MOST_BYTES, "{all} bytes for one recipe");
    }

    /// **What a world knows is its own**: with all of it computed before, a
    /// world starts knowing no region, finds each made by whoever asked for it,
    /// its parents before it, and throws out what it does not keep -- number
    /// for number as one that reads nothing here.
    #[test]
    fn a_world_knows_only_the_regions_it_has_asked_for_itself() {
        let seed = OURS + 1;
        let known = |maps: &Maps| {
            let keys = one_of_each();
            let made = keys.map(|k| maps.is_made(k));
            (made, maps.census().map(|(n, _)| n), maps.made_by_others())
        };
        let walk = |maps: &Maps| {
            let mut seen = vec![known(maps)];
            for key in one_of_each() {
                maps.made(key);
                seen.push(known(maps));
            }
            maps.clear_cache();
            seen.push(known(maps));
            seen
        };
        let alone = walk(&Maps::new(seed));
        assert_eq!(alone[0], ([false; LEVELS], [0; LEVELS], 0));
        assert_ne!(alone[1], alone[4]);
        for world in 0..2 {
            assert_eq!(walk(&Maps::for_a_world(seed)), alone, "world {world}");
        }
    }

    /// One thread computes a region and the others wait for it; and if it
    /// panics, the next one to ask computes it.
    #[test]
    fn a_region_is_computed_once_and_again_if_that_panicked() {
        use std::sync::atomic::{AtomicU32, Ordering};
        let seed = OURS + 2;
        let key = RegionKey::new(0, 0, 0);
        let (table, maps) = (Computed(Arc::new(Cache::new(KEEP))), Maps::new(seed));
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            table.region(key, || panic!("on purpose"));
        }));
        assert!(failed.is_err());
        let computed = AtomicU32::new(0);
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    table.region(key, || {
                        computed.fetch_add(1, Ordering::Relaxed);
                        Made::clone(&maps.made(key))
                    })
                });
            }
        });
        assert_eq!(computed.into_inner(), 1);
    }

    /// **A test of many seeds keeps only its last few**, and does not cost the
    /// tests beside it the seed they all read.
    #[test]
    fn the_seed_all_tests_read_stays_while_one_goes_through_many() {
        let mut tables = Tables::NONE;
        tables.table(0);
        let first = tables.table(0);
        for recipe in 1..40 {
            let new = tables.table(recipe);
            let again = tables.of[&recipe].2.clone();
            assert!(Arc::ptr_eq(&again.0, &new.0), "{recipe} was not kept");
        }
        let kept: Vec<Recipe> = tables.of.keys().copied().collect();
        assert_eq!(kept, [0, 37, 38, 39]);
        assert!(Arc::ptr_eq(&tables.table(0).0, &first.0));
    }

    /// **The table just asked for stays**, even when every other is asked for
    /// more often: it is the one a test is about to read from.
    #[test]
    fn the_table_just_asked_for_is_not_the_one_that_goes() {
        let mut tables = Tables::NONE;
        for recipe in 0..RECIPES as Recipe {
            tables.table(recipe);
            tables.table(recipe);
        }
        let new = tables.table(99);
        assert!(
            Arc::ptr_eq(&tables.of[&99].2 .0, &new.0),
            "the new table went"
        );
        assert_eq!(tables.of.len(), RECIPES);
    }
}
