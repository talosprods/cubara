//! **Steep land is bare rock** (`docs/BIOMES.md` §7.2, rule 3; issue #359): no grass, no
//! soil and no tree where the ground climbs too fast to hold them.
//!
//! The answer is a field of the column record ([`Cover::Steep`]), so a block, a coarse
//! cell, a far quad and a tree all read the one. A giant canyon's walls and benches have
//! a rule of their own ([`Cover::Bare`], [`Cover::Bench`]) and keep it.

use super::{Cover, Ground, WorldGen, APRON, GROUND_DIRECTIONS, SEA_LEVEL, SOIL_DEPTH};
use crate::worldgen::map::land::SteepLand;
use cubara_voxel::Chunk;

/// The step to a column beside it that bares the ground, in blocks ([`SteepLand::Steps`]).
const STEP: i64 = 3;
/// How far the ground climbs over one block where [`SteepLand::Climbs`] bares it, 1/256
/// block. PROVISIONAL.
const CLIMB: i64 = 640;

impl Ground {
    /// How high the column stands to the eye, 1/256 block above the sea: as high as its
    /// water, where it holds some.
    fn stands(&self) -> i64 {
        let water = self.water.map(|top| i64::from(top - SEA_LEVEL) * 256 + 128);
        water.map_or(i64::from(self.height), |w| w.max(i64::from(self.height)))
    }

    /// **This ground as the land beside it leaves it**: bare rock where that is steep.
    /// `beside(d)` are the four grounds round it ([`GROUND_DIRECTIONS`]).
    pub(super) fn among(self, rule: SteepLand, beside: impl Fn(usize) -> Ground) -> Self {
        if self.cover != Cover::Land || self.water.is_some() {
            return self;
        }
        let own = self.stands();
        let steep = match rule {
            SteepLand::Grown => false,
            SteepLand::Steps => (0..4).any(|d| {
                let step = beside(d).stands().div_euclid(256) - own.div_euclid(256);
                step.abs() >= STEP
            }),
            SteepLand::Climbs => {
                // Along each axis the steeper of its two sides: a crest falls both ways.
                let climb = |d: usize| (beside(d).stands() - own).abs();
                let [x, z] = [climb(0).max(climb(1)), climb(2).max(climb(3))];
                x * x + z * z >= CLIMB * CLIMB
            }
        };
        if steep {
            Self {
                cover: Cover::Steep,
                ..self
            }
        } else {
            self
        }
    }
}

impl WorldGen {
    /// What steep land wears in this world.
    #[inline]
    pub(super) fn steep_rule(&self) -> SteepLand {
        if self.on_test_land() {
            SteepLand::Grown
        } else {
            self.maps.steep_rule()
        }
    }

    /// Bares the steep ones among the own columns of the chunk whose lowest block is
    /// `origin`. `columns` are those and the ring of one round them, which is there
    /// already where the chunk is `ringed` and is made here where it is needed.
    pub(super) fn bare_the_steep(
        &self,
        origin: [i32; 3],
        columns: &mut [[Ground; APRON]; APRON],
        ringed: bool,
    ) {
        let rule = self.steep_rule();
        const LAST: usize = APRON - 1;
        // Only grass and soil give way: a chunk that holds neither asks nothing.
        let holds_soil = |g: &Ground| {
            g.surface >= origin[1] && g.surface - SOIL_DEPTH < origin[1] + Chunk::SIZE as i32
        };
        let mut own = columns[1..LAST].iter().flat_map(|row| &row[1..LAST]);
        if rule == SteepLand::Grown || !own.any(holds_soil) {
            return;
        }
        if !ringed {
            for k in 1..LAST {
                for (i, j) in [(k, 0), (k, LAST), (0, k), (LAST, k)] {
                    let [x, z] = [origin[0] + i as i32 - 1, origin[2] + j as i32 - 1];
                    columns[j][i] = self.ground_alone(x, z);
                }
            }
        }
        let alone = *columns;
        for (i, j) in (1..LAST).flat_map(|j| (1..LAST).map(move |i| (i, j))) {
            columns[j][i] = alone[j][i].among(rule, |d| {
                let [dx, dz] = GROUND_DIRECTIONS[d];
                alone[(j as i32 + dz) as usize][(i as i32 + dx) as usize]
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::map::maps::Maps;
    use super::super::{maps_seed, places, tests::tree_blocks, ChunkCells};
    use super::*;

    fn dry(surface: i32) -> Ground {
        Ground::dry_or_sea(surface, None, 0)
    }

    /// A world with cliffs, where steep land is bare.
    fn cliffs() -> WorldGen {
        const SEED: u64 = 42;
        WorldGen::with_maps(SEED, Maps::with_bare_rock(maps_seed(SEED)))
    }

    /// Dry ground `height` 1/256 blocks above the sea.
    fn at_height(height: i32) -> Ground {
        Ground {
            height,
            ..dry(SEA_LEVEL + height.div_euclid(256))
        }
    }

    /// The rule on ground made by hand: by any of the four sides, up as well as down.
    #[test]
    fn a_step_of_three_bares_the_ground() {
        let steps = [(0, false), (2, false), (-2, false), (3, true), (-3, true)];
        for (side, (step, bare)) in (0..4).flat_map(|d| steps.map(|s| (d, s))) {
            let beside = |d: usize| dry(if d == side { 90 + step } else { 90 });
            let wears = |rule| dry(90).among(rule, beside).cover;
            let at = format!("side {side}, a step of {step}");
            assert_eq!(wears(SteepLand::Steps) == Cover::Steep, bare, "{at}");
            assert_eq!(wears(SteepLand::Grown), Cover::Land, "{at}");
        }
        // Water counts as high as it stands, and what lies under it is not bared.
        let sea = Ground::dry_or_sea(70, Some(88), 0);
        let steps = |own: Ground, beside: Ground| own.among(SteepLand::Steps, |_| beside).cover;
        assert_eq!(steps(dry(90), sea), Cover::Land, "a low bank");
        assert_eq!(steps(dry(91), sea), Cover::Steep, "a cliff over the water");
        assert_eq!(steps(sea, dry(99)), Cover::Land, "a bed");
        // A canyon's rock keeps its own rule.
        for cover in [Cover::Bench, Cover::Bare] {
            let own = Ground { cover, ..dry(90) };
            assert_eq!(steps(own, dry(50)), cover);
        }
    }

    /// The climb is the same whatever way the slope faces, and is read before the ground
    /// is rounded to blocks.
    #[test]
    fn a_climb_bares_the_ground_whatever_way_it_faces() {
        // `along` and `across`: how far the ground climbs over a block each way.
        let wears = |[along, across]: [i32; 2]| {
            let own = 5000;
            let beside = |d: usize| {
                let [dx, dz] = GROUND_DIRECTIONS[d];
                at_height(own + dx * along + dz * across)
            };
            at_height(own).among(SteepLand::Climbs, beside).cover
        };
        for climb in [[639, 0], [0, -639], [450, 450]] {
            assert_eq!(wears(climb), Cover::Land, "{climb:?}");
        }
        for climb in [[640, 0], [0, -640], [455, 455]] {
            assert_eq!(wears(climb), Cover::Steep, "{climb:?}");
        }
    }

    /// **One answer**, round a cliff: a chunk's cells, what a job
    /// remembers of a column and the tree say what the ground does. And both bare rock and
    /// grown land are there.
    #[test]
    fn a_chunk_a_job_and_a_tree_say_what_the_ground_does() {
        const CHUNKS: i32 = 6;
        let size = Chunk::SIZE as i32;
        let gen = cliffs();
        let (x, z) = places::mountain(&gen);
        let [x0, z0] = [x, z].map(|v| (v.div_euclid(size) - CHUNKS / 2) * size);
        let last = CHUNKS * size - 1;
        let job = gen.tiled([x0, z0], [x0 + last, z0 + last]).remembering();
        let mut seen = [0; 4];
        for k in 0..CHUNKS * CHUNKS {
            let corner = [x0 + k % CHUNKS * size, z0 + k / CHUNKS * size];
            let own: Vec<([i32; 2], Ground)> = (0..size * size)
                .map(|k| [k % size, k / size])
                .map(|l| (l, gen.ground_at(corner[0] + l[0], corner[1] + l[1])))
                .collect();
            let row_of = |g: &Ground| g.surface.div_euclid(size);
            let mut rows: Vec<i32> = own.iter().map(|(_, g)| row_of(g)).collect();
            rows.sort_unstable();
            rows.dedup();
            for row in rows {
                let cells = ChunkCells::over(&gen, [corner[0], row * size, corner[1]]);
                for (l, ground) in own.iter().filter(|(_, g)| row_of(g) == row) {
                    let of_chunk = cells.columns[l[1] as usize + 1][l[0] as usize + 1];
                    assert_eq!(of_chunk, *ground, "{l:?} of {corner:?}, row {row}");
                }
            }
            for (l, ground) in own {
                let [x, z] = [corner[0] + l[0], corner[1] + l[1]];
                assert_eq!(job.column(x, z).cover, ground.cover, "({x}, {z})");
                if ground.cover == Cover::Steep {
                    let grows = gen.tree_may_grow([x, z], ground, false, tree_blocks());
                    assert!(!grows, "a tree at ({x}, {z})");
                }
                seen[ground.cover as usize] += 1;
            }
        }
        let [grown, .., steep] = seen;
        assert!(grown > 50 && steep > 50, "too little of either: {seen:?}");
    }

    /// **How ragged either rule is** round the same cliff: how much land it bares, and how
    /// much of both lies in patches of fewer than six blocks, single blocks to the eye.
    /// Printed, for the choice between them.
    #[test]
    fn small_patches_of_either_rule() {
        const SIDE: i32 = 256;
        const WIDE: i32 = SIDE + 2;
        let gen = cliffs();
        let (x, z) = places::mountain(&gen);
        let [x0, z0] = [x - WIDE / 2, z - WIDE / 2];
        let gen = gen.tiled([x0, z0], [x0 + WIDE - 1, z0 + WIDE - 1]);
        let grounds: Vec<Ground> = (0..WIDE * WIDE)
            .map(|k| gen.ground_alone(x0 + k % WIDE, z0 + k / WIDE))
            .collect();
        let inside = |k: usize| {
            [k as i32 % WIDE, k as i32 / WIDE]
                .iter()
                .all(|v| (1..=SIDE).contains(v))
        };
        let beside = |k: usize, d: usize| {
            let [dx, dz] = GROUND_DIRECTIONS[d];
            (k as i32 + dz * WIDE + dx) as usize
        };
        for rule in [SteepLand::Steps, SteepLand::Climbs] {
            let bare: Vec<bool> = (0..grounds.len())
                .map(|k| {
                    let around = |d: usize| grounds[beside(k, d)];
                    inside(k) && grounds[k].among(rule, around).cover == Cover::Steep
                })
                .collect();
            let mut seen: Vec<bool> = (0..bare.len()).map(|k| !inside(k)).collect();
            let (mut all, mut small) = ([0; 2], [0; 2]);
            for start in 0..bare.len() {
                if std::mem::replace(&mut seen[start], true) {
                    continue;
                }
                let mut patch = vec![start];
                let mut next = 0;
                while next < patch.len() {
                    for d in 0..4 {
                        let k = beside(patch[next], d);
                        if bare[k] == bare[start] && !std::mem::replace(&mut seen[k], true) {
                            patch.push(k);
                        }
                    }
                    next += 1;
                }
                let kind = usize::from(bare[start]);
                all[kind] += patch.len();
                small[kind] += if patch.len() < 6 { patch.len() } else { 0 };
            }
            println!(
                "{rule:?}: grown {} ({} in small patches), rock {} ({})",
                all[0], small[0], all[1], small[1]
            );
            assert!(all[1] > 100, "{rule:?} bares hardly any of it");
        }
    }
}
