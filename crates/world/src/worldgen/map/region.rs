//! A region: 64 x 64 nodes of one map level, a pure value of `(seed, map level,
//! region x, region z)` and the regions of the level above around it.
//!
//! A region is the middle of a window: the window carries a margin of nodes on
//! every side so that the climb inside sees the land it needs to see to decide
//! the same heights, receivers and areas as any other window would (§12.3,
//! item 4). [`RegionBuilder`] makes regions from regions: it asks for the parent
//! regions it needs, and keeps them for the length of the builder only. It is a
//! working value of one caller, not a cache shared between callers (that is the
//! next part).

use std::collections::BTreeMap;
use std::sync::Arc;

use super::basin::Basin;
use super::land::{LandField, LandRules, LandSampler, NearSeas};
use super::level::compute_window;
use super::node::{wet_state, MapNode, NodeGrid, NodeWater};
use super::river_line::LineEnv;
use super::rivers::RiverList;
use super::steepness::Steepness;
use super::water::{ground0_area, ground_of_nodes, prototype_climate, ClimateSource, WaterEnv};
use super::{Window, MARGIN, REGION_NODES, SPACING};

/// A region of one map level.
#[derive(Clone, Debug)]
pub struct Region {
    pub level: usize,
    pub rx: i64,
    pub rz: i64,
    /// The 64 x 64 nodes, row by row from the lowest `z`, and the basins they
    /// refer to.
    pub grid: NodeGrid,
    /// The nodes that carry water, beside the region's own bytes (§12.17).
    pub water: Arc<RiverList>,
}

impl Region {
    /// The node at node index `(x, z)` of its level, if the region holds it.
    pub fn node(&self, x: i64, z: i64) -> Option<&MapNode> {
        self.grid.get(x, z)
    }

    /// The region as bytes, in a fixed order and byte order: what is compared
    /// with the prototype and what is hashed for the pinned fingerprints.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.bytes(true)
    }

    /// [`to_bytes`](Self::to_bytes) without the rock's tilts: what a region of the
    /// plain world would be, whatever the rock did to the tilt (§12.15).
    pub fn to_bytes_without_tilt(&self) -> Vec<u8> {
        self.bytes(false)
    }

    fn bytes(&self, with_tilt: bool) -> Vec<u8> {
        let mut o = Vec::with_capacity(self.grid.nodes.len() * 64 + 4);
        for n in &self.grid.nodes {
            o.extend_from_slice(&n.x.to_le_bytes());
            o.extend_from_slice(&n.z.to_le_bytes());
            o.extend_from_slice(&n.key.to_le_bytes());
            o.extend_from_slice(&n.mid.to_le_bytes());
            o.extend_from_slice(&n.area.to_le_bytes());
            for f in [n.mx, n.mz, n.tx, n.tz, n.amp] {
                o.extend_from_slice(&f.to_le_bytes());
            }
            o.extend_from_slice(&n.basin.to_le_bytes());
            o.push(n.down);
            o.push(n.flags);
        }
        // The tilts of the rock, only where there is some: the plain world's bytes
        // are the same as before the rock.
        if with_tilt && self.grid.nodes.iter().any(|n| n.tilt != 0) {
            for n in &self.grid.nodes {
                o.extend_from_slice(&n.tilt.to_le_bytes());
            }
        }
        o.extend_from_slice(&(self.grid.basins.len() as u32).to_le_bytes());
        for b in &self.grid.basins {
            for v in [b.id as i64, b.base, b.rim, b.floor] {
                o.extend_from_slice(&v.to_le_bytes());
            }
        }
        o
    }

    /// FNV-1a over [`to_bytes`](Self::to_bytes): the same on every platform, so a
    /// constant in a test proves three systems agree bit for bit.
    pub fn fingerprint(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self.to_bytes() {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
}

/// Join `basin` into `list` if it is not there yet; the index plus one.
fn join_basin(list: &mut Vec<Basin>, basin: &Basin) -> u16 {
    if let Some(k) = list.iter().position(|q| q.id == basin.id) {
        return k as u16 + 1;
    }
    list.push(*basin);
    list.len() as u16
}

/// Makes regions of one seed, parents first, remembering the ones it made.
pub struct RegionBuilder<S: Steepness> {
    seed: u64,
    land: LandField,
    steep: S,
    made: BTreeMap<(usize, i64, i64), Arc<Region>>,
    /// Whether the windows make the water too (§12.17); on by default.
    water: bool,
    /// Whether the windows make lakes (§12.18); off by default.
    lakes: bool,
    /// Where the water's humidity comes from.
    source: ClimateKind,
    lattice_nodes: Option<i64>,
    wet_shift: i32,
}

/// [`ClimateSource`] without the borrow, for a builder to hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ClimateKind {
    Lattice,
    Exact,
    /// The prototype's own climate at every node ([`prototype_climate`]).
    Prototype,
}

impl<S: Steepness> RegionBuilder<S> {
    pub fn new(seed: u64, steep: S) -> Self {
        Self {
            seed,
            land: LandField::new(seed),
            steep,
            made: BTreeMap::new(),
            water: true,
            lakes: false,
            source: ClimateKind::Lattice,
            lattice_nodes: None,
            wet_shift: 0,
        }
    }

    /// The regions of the land of `rules` (`docs/LAND.md` §7). The steepness
    /// must have been given the same rules.
    pub fn with_rules(mut self, rules: LandRules) -> Self {
        assert!(
            self.made.is_empty(),
            "the rules come before the first region"
        );
        self.land = LandField::with_rules(self.seed, rules);
        self
    }

    /// The humidity raised by `per_mille` everywhere (see
    /// [`WaterEnv::wet_shift`](super::water::WaterEnv::wet_shift)).
    pub fn with_wet_shift(mut self, per_mille: i32) -> Self {
        self.wet_shift = per_mille;
        self
    }

    /// Corners of the climate lattice `nodes` apart instead of
    /// [`LATTICE_NODES`](super::water::LATTICE_NODES).
    pub fn with_lattice_nodes(mut self, nodes: i64) -> Self {
        self.lattice_nodes = Some(nodes);
        self
    }

    /// Windows that make lakes too (#353 part 2): the climb is cheaper across them.
    pub fn with_lakes(mut self) -> Self {
        self.lakes = true;
        self
    }

    /// Windows made with no water at all: the maps as they were before #353.
    pub fn without_water(mut self) -> Self {
        self.water = false;
        self
    }

    /// The prototype's climate at every node, for the comparison with it.
    pub fn with_prototype_climate(mut self) -> Self {
        self.source = ClimateKind::Prototype;
        self
    }

    /// The true climate at every node instead of the lattice's mix (slow: for the
    /// test that shows what the lattice changes).
    pub fn with_exact_climate(mut self) -> Self {
        self.source = ClimateKind::Exact;
        self
    }

    pub fn land(&self) -> &LandField {
        &self.land
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn steepness(&self) -> &S {
        &self.steep
    }

    /// The node at node index `(x, z)` of `level`.
    pub fn node(&mut self, level: usize, x: i64, z: i64) -> MapNode {
        let r = REGION_NODES as i64;
        let region = self.region(level, x.div_euclid(r), z.div_euclid(r));
        region.grid.nodes[(z.rem_euclid(r) * r + x.rem_euclid(r)) as usize]
    }

    /// Region `(rx, rz)` of `level`, made from its parents if not made yet.
    pub fn region(&mut self, level: usize, rx: i64, rz: i64) -> Arc<Region> {
        if let Some(r) = self.made.get(&(level, rx, rz)) {
            return r.clone();
        }
        let r = Arc::new(self.build(level, rx, rz, MARGIN[level]));
        self.made.insert((level, rx, rz), r.clone());
        r
    }

    /// Region `(rx, rz)` of `level` made from a window of `margin` nodes around
    /// it, whatever that is: the used margin gives [`region`](Self::region), a
    /// larger one proves the margin is enough, a smaller one shows it is needed.
    pub fn build(&mut self, level: usize, rx: i64, rz: i64, margin: usize) -> Region {
        let window = Window::of_region(level, rx, rz, margin);
        let g = self.window(&window);
        cut_region(level, rx, rz, margin, &g)
    }

    /// The nodes of one window, margin and all.
    pub fn window(&mut self, window: &Window) -> NodeGrid {
        let parent = if window.level == 0 {
            None
        } else {
            let (qx, qz, qw, qh) = window.parent_rect();
            Some(self.patch(window.level - 1, qx, qz, qw, qh))
        };
        // The ground of map level 0 round the window, for the rain shadow.
        let patch0 = (self.water && window.level > 0).then(|| {
            let (lo, hi) = ground0_area(window.level, window.blocks());
            let (i0, j0) = (
                (lo[0] as f64 / SPACING[0]).floor() as i64 - 3,
                (lo[1] as f64 / SPACING[0]).floor() as i64 - 3,
            );
            let (i1, j1) = (
                (hi[0] as f64 / SPACING[0]).floor() as i64 + 4,
                (hi[1] as f64 / SPACING[0]).floor() as i64 + 4,
            );
            self.patch(0, i0, j0, (i1 - i0 + 1) as usize, (j1 - j0 + 1) as usize)
        });
        // What the steepness remembers of the area this window and the lines of
        // its parents can reach: the window with two nodes to spare.
        let spacing = SPACING[window.level];
        let (lo, hi) = (
            [
                (window.x0 - 2) as f64 * spacing,
                (window.z0 - 2) as f64 * spacing,
            ],
            [
                (window.x0 + window.n as i64 + 2) as f64 * spacing,
                (window.z0 + window.n as i64 + 2) as f64 * spacing,
            ],
        );
        let near = self.steep.near(lo, hi);
        let (slo, shi) = window.blocks();
        let seas = NearSeas::over(slo, shi);
        let sampler = LandSampler::new(&self.land, &seas).for_level(window.level);
        let env = LineEnv {
            seed: self.seed,
            land: &sampler,
            steep: &self.steep,
            near: &near,
            water: None,
            lakes: self.lakes,
            lake_list: &[],
        };
        if !self.water {
            return compute_window(&env, window, parent.as_ref());
        }
        let env_ref = &env;
        let ground0 = patch0
            .as_ref()
            .map(|p| move |x: i32, z: i32| ground_of_nodes(env_ref, p, x, z));
        let seed = self.seed;
        let proto = move |x: f64, z: f64| prototype_climate(seed, x, z);
        let wenv = WaterEnv {
            rules: crate::worldgen::climate::ClimateRules::of(self.land.rules().climate),
            ground0: ground0
                .as_ref()
                .map(|f| f as &(dyn Fn(i32, i32) -> i32 + Sync)),
            source: match self.source {
                ClimateKind::Lattice => ClimateSource::Lattice,
                ClimateKind::Exact => ClimateSource::Exact,
                ClimateKind::Prototype => ClimateSource::Formula(&proto),
            },
            lattice_nodes: self.lattice_nodes,
            wet_shift: self.wet_shift,
        };
        let wenv_env = LineEnv {
            seed: self.seed,
            land: &sampler,
            steep: &self.steep,
            near: &near,
            water: Some(&wenv),
            lakes: self.lakes,
            lake_list: &[],
        };
        compute_window(&wenv_env, window, parent.as_ref())
    }

    /// A rectangle of nodes of `level`, assembled from the regions it touches.
    pub fn patch(&mut self, level: usize, x0: i64, z0: i64, w: usize, h: usize) -> NodeGrid {
        assemble_patch(level, x0, z0, w, h, &mut |rx, rz| {
            self.region(level, rx, rz)
        })
    }
}

/// The region in the middle of a window of `margin` nodes around it.
pub fn cut_region(level: usize, rx: i64, rz: i64, margin: usize, g: &NodeGrid) -> Region {
    let r = REGION_NODES;
    let mut nodes = Vec::with_capacity(r * r);
    for j in 0..r {
        let a = (j + margin) * g.w + margin;
        nodes.extend_from_slice(&g.nodes[a..a + r]);
    }
    let mut basins: Vec<Basin> = Vec::new();
    for q in nodes.iter_mut() {
        if q.basin > 0 {
            q.basin = join_basin(&mut basins, &g.basins[q.basin as usize - 1]);
        }
    }
    Region {
        level,
        rx,
        rz,
        grid: NodeGrid {
            x0: rx * r as i64,
            z0: rz * r as i64,
            w: r,
            h: r,
            nodes,
            basins,
            water: Vec::new(),
            lakes: {
                // The lakes of the window that this region lists: those of its own
                // level by their centre, those of the levels above by their reach.
                let size = r as f64 * SPACING[level];
                let (bx, bz) = (rx as f64 * size, rz as f64 * size);
                g.lakes
                    .iter()
                    .filter(|l| l.reaches(bx, bz, size, l.level as usize != level))
                    .copied()
                    .collect()
            },
        },
        water: Arc::new(RiverList::from_window(level, rx, rz, margin, g)),
    }
}

/// A rectangle of nodes of `level`, assembled from the regions it touches, each
/// asked of `region`.
pub fn assemble_patch(
    level: usize,
    x0: i64,
    z0: i64,
    w: usize,
    h: usize,
    region: &mut dyn FnMut(i64, i64) -> Arc<Region>,
) -> NodeGrid {
    let _ = level;
    let mut g = NodeGrid {
        x0,
        z0,
        w,
        h,
        nodes: vec![MapNode::default(); w * h],
        basins: Vec::new(),
        water: Vec::new(),
        lakes: Vec::new(),
    };
    let r = REGION_NODES as i64;
    for rz in z0.div_euclid(r)..=(z0 + h as i64 - 1).div_euclid(r) {
        for rx in x0.div_euclid(r)..=(x0 + w as i64 - 1).div_euclid(r) {
            let q = region(rx, rz);
            let (xa, xb) = (x0.max(rx * r), (x0 + w as i64).min(rx * r + r));
            for z in z0.max(rz * r)..(z0 + h as i64).min(rz * r + r) {
                let a = ((z - rz * r) * r + xa - rx * r) as usize;
                let b = ((z - z0) * w as i64 + xa - x0) as usize;
                let k = (xb - xa) as usize;
                g.nodes[b..b + k].copy_from_slice(&q.grid.nodes[a..a + k]);
                if !q.grid.basins.is_empty() {
                    for node in &mut g.nodes[b..b + k] {
                        if node.basin > 0 {
                            node.basin =
                                join_basin(&mut g.basins, &q.grid.basins[node.basin as usize - 1]);
                        }
                    }
                }
            }
            for l in &q.grid.lakes {
                if !g.lakes.iter().any(|m| m.id == l.id) {
                    g.lakes.push(*l);
                }
            }
            // The water of the nodes the region lists; the rest has none.
            if !q.water.nodes.is_empty() {
                if g.water.is_empty() {
                    g.water = vec![NodeWater::default(); w * h];
                }
                for n in &q.water.nodes {
                    let (x, z) = (rx * r + n.ix as i64, rz * r + n.iz as i64);
                    if n.state != wet_state::NEVER
                        && (x0..x0 + w as i64).contains(&x)
                        && (z0..z0 + h as i64).contains(&z)
                    {
                        g.water[((z - z0) * w as i64 + x - x0) as usize] = NodeWater {
                            q: n.q,
                            state: n.state,
                            evap: 0,
                            wet: 0,
                        };
                    }
                }
            }
        }
    }
    g.lakes.sort_by_key(|l| l.id);
    g
}
