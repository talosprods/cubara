//! The rock a patch of the far terrain shows: the colours of the beds that lie behind
//! each of its walls and under each of its tops (`docs/ROCK_LAYERS.md` §3;
//! `docs/PHASE3_ARCHITECTURE.md` §12.21.9).

use crate::far::{shows_stone, standing, PatchKey, QuadGround, PATCH_QUADS, TOPS_SIDE};
use crate::worldgen::canyon::calm::Calms;
use crate::worldgen::layers::{self, Band, Layers};
use crate::worldgen::map::maps::reads_walls;
use crate::worldgen::map::rock::Stack;
use crate::worldgen::{rock_height, WorldGen, GROUND_DIRECTIONS};
use crate::SEA_LEVEL;

/// [`Face::mean`](crate::far::Face::mean) of a face that shows the mean of all rock and
/// nothing of its own.
pub const MEAN_WHOLE: u8 = layers::MEAN_WHOLE;

/// Blocks of height that one band of winding rock has at least: the lattice the
/// winding is worked out on.
const STEP: i32 = 8;

/// From this width on, in blocks, a quad's winding rock shows the mean of all rock and
/// nothing is asked: its walls cover so many beds that little else is left of them.
/// PROVISIONAL.
const ALL_ROCK: i32 = 256;

/// The rock of the patch that is meshed ([`mesh_rock`](crate::far::mesh_rock)).
#[derive(Clone, Copy, Debug)]
pub enum Rock<'a> {
    /// The giant canyons', and plain stone everywhere else: the stack whose layers
    /// colour it, and the tilt under every quad and the ring round them
    /// ([`PatchHeights::tilts`](crate::far::PatchHeights::tilts)).
    Canyons {
        stack: &'a Stack,
        tilts: &'a [Option<i32>],
    },
    /// Of a world whose rock lies in layers.
    Layers(&'a Beds),
}

/// What a face shows of its rock: [`Face::rock`](crate::far::Face::rock) and
/// [`Face::mean`](crate::far::Face::mean).
pub(crate) type Shown = (u8, u8);

/// The rock behind one wall.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Behind<'a> {
    /// A canyon's, of this tilt.
    Tilted(&'a Stack, i32),
    /// The highest band first; it goes on up, and the lowest down.
    Bands(&'a [Band]),
}

impl<'a> Rock<'a> {
    /// What the top of the patch's own quad `[i, j]` shows, its top block at `y`; `None`
    /// where nothing is known of its rock.
    pub(crate) fn top(&self, quad: [i32; 2], y: i32) -> Option<Shown> {
        let behind = match self {
            Self::Canyons { stack, tilts } => Behind::Tilted(stack, tilts[around(quad)]?),
            Self::Layers(beds) => beds.behind(top_place(quad))?,
        };
        Some(behind.band(y).0)
    }

    /// The rock behind the wall between the quad `own`, whose wall it is, and the quad
    /// `other` beside it, -1 and [`PATCH_QUADS`] being the ring round the patch. **A
    /// canyon's is that of the lower quad**, where that is known: the land the wall
    /// stands on. The middle of the higher one can lie behind the rim, where no piece of
    /// the canyon reaches and the tilt is 0 (`Walls::tilt`), while the wall itself is
    /// tilted.
    pub(crate) fn wall(&self, own: [i32; 2], other: [i32; 2], lower: bool) -> Option<Behind<'a>> {
        match self {
            Self::Canyons { stack, tilts } => {
                let tilt = tilts[around(own)]?;
                let beside = tilts[around(other)].filter(|_| lower);
                Some(Behind::Tilted(stack, beside.unwrap_or(tilt)))
            }
            Self::Layers(beds) => beds.behind(wall_place(own, other)),
        }
    }
}

impl Behind<'_> {
    /// What the block at `y` shows, and the lowest block of its band, never above `y`.
    pub(crate) fn band(&self, y: i32) -> (Shown, i32) {
        match self {
            Self::Tilted(stack, tilt) => {
                let (rock, lowest) = rock_band(stack, *tilt, y);
                ((rock, 0), lowest)
            }
            Self::Bands(bands) => {
                let (last, above) = bands.split_last().expect("a wall's rock");
                match above.iter().find(|band| band.lowest <= y) {
                    Some(band) => ((band.rock + 1, band.mean), band.lowest),
                    None => ((last.rock + 1, last.mean), i32::MIN),
                }
            }
        }
    }

    /// Whether two walls show the same between the blocks `lo` and `hi`, both included:
    /// one face can stand for both.
    pub(crate) fn is_alike(&self, other: &Self, [lo, hi]: [i32; 2]) -> bool {
        if let (Self::Tilted(_, a), Self::Tilted(_, b)) = (self, other) {
            return a == b;
        }
        let mut y = hi;
        loop {
            let [one, two] = [self, other].map(|rock| {
                let (shown, lowest) = rock.band(y);
                (shown, lowest.max(lo))
            });
            if one != two {
                return false;
            }
            if one.1 == lo {
                return true;
            }
            y = one.1 - 1;
        }
    }
}

/// The colour code ([`Face::rock`](crate::far::Face::rock)) of the block at `y` in
/// rock of tilt `tilt`, and the lowest block of its layer (never above `y`): one band
/// of a wall, from its top block down.
pub(crate) fn rock_band(stack: &Stack, tilt: i32, y: i32) -> (u8, i32) {
    let tilt = i64::from(tilt);
    let (from, _, colour) = stack.band_at(rock_height(y) - tilt);
    // The lowest block whose middle is in the layer: its `rock_height` is at
    // least `from + tilt`.
    let lowest = i64::from(SEA_LEVEL) + (from + tilt - 128 + 255).div_euclid(256);
    (colour as u8 + 1, lowest.min(i64::from(y)) as i32)
}

const N: i32 = PATCH_QUADS as i32;
/// The tops of a patch and the lines its walls can stand on, along both axes.
const PLACES: usize = (N * N + 2 * (N + 1) * N) as usize;

/// The place of a quad in [`PatchHeights::tops`](crate::far::PatchHeights::tops).
fn around([i, j]: [i32; 2]) -> usize {
    (j + 1) as usize * TOPS_SIDE + (i + 1) as usize
}

/// The place of the patch's own quad's top in [`Beds::places`].
fn top_place([i, j]: [i32; 2]) -> usize {
    (j * N + i) as usize
}

/// The place there of the wall between two quads side by side.
fn wall_place(own: [i32; 2], other: [i32; 2]) -> usize {
    let across = usize::from(own[0] == other[0]);
    let line = own[across].max(other[across]);
    (N * N + across as i32 * (N + 1) * N + line * N + own[1 - across]) as usize
}

/// **The beds that show in a patch**, in a world whose rock lies in layers.
#[derive(Clone, Debug, PartialEq)]
pub struct Beds {
    /// Of each top and then of each wall, as [`top_place`] and [`wall_place`] say; empty
    /// where none shows rock, as in most of the world: a patch keeps this as long as it
    /// is drawn.
    places: Vec<Place>,
    bands: Vec<Band>,
}

/// The bands of one top or wall, the highest first: from which of [`Beds::bands`] on,
/// and how many. None where it shows no rock.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Place {
    first: u32,
    bands: u16,
}

impl Beds {
    /// Of a patch that shows no rock.
    pub(crate) fn none() -> Self {
        Self {
            places: Vec::new(),
            bands: Vec::new(),
        }
    }

    /// The beds that the faces of the patch `key` show, standing on `tops` and in
    /// `water` or on its envelope; `None` in a world without layers. `gen` is the
    /// patch's own.
    pub(crate) fn of(
        gen: &WorldGen,
        key: PatchKey,
        tops: &[i32],
        water: &[i32],
        ground: &[QuadGround],
    ) -> Option<Self> {
        let layers = gen.maps().rock_layers()?;
        let mut beds = Self::none();
        let bare = |g: &QuadGround| shows_stone(g.top) || g.sides.into_iter().any(shows_stone);
        if !ground.iter().any(bare) {
            return Some(beds);
        }
        let ask = Ask::new(gen, layers, key);
        let q = ask.q;
        let [ox, oz] = key.origin().map(|v| v as i32);
        // The block that a quad's top shows.
        let top_of = |quad: [i32; 2]| {
            let at = around(quad);
            standing(tops[at], water[at]).0 - 1
        };
        for (k, ground) in ground.iter().enumerate() {
            let own = [k as i32 % N, k as i32 / N];
            let corner = [ox + own[0] * q, oz + own[1] * q];
            let top = top_of(own);
            if shows_stone(ground.top) {
                // A quad that stands in stands higher: by half its width where the land
                // climbs a block a block.
                let beside = |dx: i32, dz: i32| top_of([own[0] + dx, own[1] + dz]);
                let climbs = [
                    climb(beside(-1, 0), top, beside(1, 0)),
                    climb(beside(0, -1), top, beside(0, 1)),
                ];
                beds.put(top_place(own), |bands| {
                    ask.top(corner, climbs, [top, top + q / 2], bands);
                });
            }
            for ([dx, dz], side) in GROUND_DIRECTIONS.into_iter().zip(ground.sides) {
                let other = [own[0] + dx, own[1] + dz];
                let at = wall_place(own, other);
                if !shows_stone(side) || beds.behind(at).is_some() {
                    continue;
                }
                let beside = top_of(other);
                // From the block under its foot, which a wall of no height shows, to as
                // high as either stands in.
                let blocks = [top.min(beside), top.max(beside) + q / 2];
                let from = [corner[0] + dx.max(0) * q, corner[1] + dz.max(0) * q];
                beds.put(at, |bands| {
                    ask.wall(from, [dz.abs(), dx.abs()], blocks, bands);
                });
            }
        }
        Some(beds)
    }

    fn put(&mut self, at: usize, make: impl FnOnce(&mut Vec<Band>)) {
        if self.places.is_empty() {
            self.places.resize(PLACES, Place::default());
        }
        let first = self.bands.len();
        make(&mut self.bands);
        self.places[at] = Place {
            first: first as u32,
            bands: (self.bands.len() - first) as u16,
        };
    }

    /// The rock at one of the places; `None` where nobody asked for it.
    fn behind(&self, at: usize) -> Option<Behind<'_>> {
        let place = self.places.get(at).filter(|place| place.bands > 0)?;
        let first = place.first as usize;
        let bands = &self.bands[first..first + place.bands as usize];
        Some(Behind::Bands(bands))
    }
}

/// How much the ground climbs over a quad along one axis, by how high it stands, and the
/// quads before and behind it: the gentler of the two slopes, and none where they lead
/// opposite ways. A quad on the edge of a cliff is level.
fn climb(before: i32, own: i32, behind: i32) -> i32 {
    let (a, b) = (own - before, behind - own);
    if a.signum() != b.signum() {
        0
    } else if a.abs() < b.abs() {
        a
    } else {
        b
    }
}

/// Four places of a quad `q` wide whose lowest corner is `[x, z]`, on ground that
/// `climbs` so much over it along x and z: each `[x, up, z]`, read as far above or below
/// the quad's block as the slope is there, in whole [`STEP`]s.
fn top_places([x, z]: [i32; 2], q: i32, climbs: [i32; 2]) -> [[i32; 3]; 4] {
    let part = |far: i32| q / 4 / STEP * STEP + far * q / 2;
    [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[a, b]| {
        let up = ((2 * a - 1) * climbs[0] + (2 * b - 1) * climbs[1]) / 4;
        let up = (up + STEP / 2).div_euclid(STEP) * STEP;
        [x + part(a), up, z + part(b)]
    })
}

/// What the rock of one patch is asked with.
struct Ask<'a> {
    gen: &'a WorldGen,
    layers: &'a Layers,
    calms: Calms<'a>,
    /// Blocks along a side of a quad.
    q: i32,
}

impl<'a> Ask<'a> {
    fn new(gen: &'a WorldGen, layers: &'a Layers, key: PatchKey) -> Self {
        let q = key.quad() as i32;
        let low = key.origin().map(|v| v as i32);
        // A quad too wide to read a canyon's walls asks the canyon alone.
        let calms = if reads_walls(q) {
            gen.maps().calms(low, low.map(|v| v + N * q))
        } else {
            Calms::default()
        };
        Self {
            gen,
            layers,
            calms,
            q,
        }
    }

    /// The tilt of the rock at a place where it lies still; `None` where it winds.
    fn still(&self, [x, y, z]: [i32; 3]) -> Option<i64> {
        if reads_walls(self.q) {
            let wind = self.calms.wind([x, y, z]);
            wind.is_calm().then_some(wind.tilt)
        } else {
            self.gen.rock_tilt(x, z)
        }
    }

    /// The bands of the top whose lowest corner is `[x, z]`, of ground that `climbs` so
    /// much over it along x and z: at four places of it, each as high as the slope is
    /// there. At one height they would mostly be one bed, and not what the slope shows.
    fn top(&self, [x, z]: [i32; 2], climbs: [i32; 2], blocks: [i32; 2], bands: &mut Vec<Band>) {
        let q = self.q;
        let middle = [x + q / 2, z + q / 2];
        let four = top_places([x, z], q, climbs);
        let one = [[middle[0], 0, middle[1]]];
        let places: &[[i32; 3]] = if q < 2 * STEP { &one } else { &four };
        self.bands(middle, places, blocks, bands);
    }

    /// The bands of the wall on the line of one quad's width from `[x, z]` along `way`:
    /// at up to four places of it, so that what a wall shows is what lies in it, not
    /// somewhere in the quad behind.
    fn wall(&self, [x, z]: [i32; 2], way: [i32; 2], blocks: [i32; 2], bands: &mut Vec<Band>) {
        let q = self.q;
        let on = |at: i32| [x + way[0] * at, z + way[1] * at];
        let n = (q / STEP).clamp(1, 4);
        let apart = q / n;
        let places: [[i32; 3]; 4] = std::array::from_fn(|k| {
            let [x, z] = match n {
                1 => on(q / 2),
                _ => on(k as i32 * apart + apart / 2 / STEP * STEP),
            };
            [x, 0, z]
        });
        self.bands(on(q / 2), &places[..n as usize], blocks, bands);
    }

    fn bands(
        &self,
        middle: [i32; 2],
        places: &[[i32; 3]],
        blocks: [i32; 2],
        bands: &mut Vec<Band>,
    ) {
        if let Some(tilt) = self.still([middle[0], blocks[0], middle[1]]) {
            self.layers.still_bands(tilt, blocks, bands);
        } else if self.q >= ALL_ROCK {
            bands.push(Band {
                lowest: blocks[0],
                rock: 0,
                mean: MEAN_WHOLE,
            });
        } else {
            let step = (self.q / 4).max(STEP);
            self.layers
                .mixed_bands(&self.calms, places, blocks, step, bands);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{climb, top_places, Band, Behind};

    /// **A quad climbs as the gentler side of it**, and on the edge of a cliff, a ridge or
    /// in a hollow not at all.
    #[test]
    fn a_far_quad_climbs_as_its_gentler_side() {
        assert_eq!(climb(10, 20, 26), 6);
        assert_eq!(climb(26, 20, 10), -6);
        assert_eq!(climb(20, 20, 90), 0);
        assert_eq!(climb(10, 20, 10), 0);
    }

    /// **A far top reads the rock as high as the slope is at each of its places**: at one
    /// height they would mostly be one bed, and not what the slope shows.
    #[test]
    fn a_far_top_reads_its_rock_up_the_slope() {
        let places = top_places([96, -64], 32, [32, -64]);
        let want = [
            [104, 8, -56],
            [120, 24, -56],
            [104, -24, -40],
            [120, -8, -40],
        ];
        assert_eq!(places, want);
    }

    /// **One face stands for two walls only where both show the same beds**, from its
    /// highest block to its lowest, whatever lies above and under them.
    #[test]
    fn walls_are_alike_where_they_show_the_same_beds() {
        type Beds = [(u8, u8, i32); 3];
        let beds = |of: Beds| {
            let band = |(rock, mean, lowest)| Band { rock, mean, lowest };
            of.map(band).to_vec()
        };
        let own = [(3, 0, 40), (5, 7, 20), (1, 0, 0)];
        let alike = |other: Beds, blocks| {
            Behind::Bands(&beds(own)).is_alike(&Behind::Bands(&beds(other)), blocks)
        };
        assert!(alike(own, [0, 60]));
        for (other, what) in [
            (
                [(4, 0, 40), (5, 7, 20), (1, 0, 0)],
                "another rock at the top",
            ),
            (
                [(3, 0, 41), (5, 7, 20), (1, 0, 0)],
                "an edge a block higher",
            ),
            ([(3, 0, 40), (5, 8, 20), (1, 0, 0)], "more of the mean"),
            (
                [(3, 0, 40), (5, 7, 20), (2, 0, 0)],
                "another rock at the foot",
            ),
        ] {
            assert!(!alike(other, [0, 60]), "{what}");
        }
        // They differ above and under the face alone.
        assert!(alike([(4, 0, 40), (5, 7, 20), (2, 0, 0)], [20, 39]));
    }
}
