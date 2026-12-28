//! What comes down when a tree of the game's own woods is felled (`docs/SEASONS.md` §8.4):
//! the leaves that no log holds any more, by the reach their own kind's file gives, and no
//! others.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cubara_server::{assets, Server};
use cubara_voxel::{BlockId, StructureRegistry, TreePart, Wood};
use cubara_world::TreeSite;

type Block = [i32; 3];

const BESIDE: [Block; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

/// The longest a leaf without a log hangs on, and some.
const ALL_DOWN: u64 = 45 * 60 + 200;

fn step(p: Block, d: Block) -> Block {
    [0, 1, 2].map(|a| p[a] + d[a])
}

/// The logs and the leaves of a place, each leaf with how far from a log it may hang.
#[derive(Clone, Default, PartialEq)]
struct Trees {
    logs: BTreeSet<Block>,
    leaves: BTreeMap<Block, u32>,
}

impl Trees {
    /// The leaves that hold, by how many leaves they are from a log. **The rule, said
    /// plainly**: from every log there is, leaf by leaf, each as far as its own kind hangs.
    fn held(&self) -> BTreeMap<Block, u32> {
        let mut held = BTreeMap::new();
        let mut wave: Vec<Block> = self.logs.iter().copied().collect();
        for n in 1.. {
            let mut next = Vec::new();
            for q in wave.iter().flat_map(|&p| BESIDE.map(|d| step(p, d))) {
                let hangs = self.leaves.get(&q).is_some_and(|&reach| n <= reach);
                if hangs && !held.contains_key(&q) {
                    held.insert(q, n);
                    next.push(q);
                }
            }
            if next.is_empty() {
                break;
            }
            wave = next;
        }
        held
    }

    /// Those that nothing holds.
    fn loose(&self) -> BTreeSet<Block> {
        let held = self.held();
        let all = self.leaves.keys().filter(|p| !held.contains_key(*p));
        all.copied().collect()
    }
}

/// A server with the game's world and nobody near what is asked.
struct Game {
    s: Server,
    structures: StructureRegistry,
}

impl Game {
    fn new() -> Self {
        let mut s = Server::new();
        s.open(std::path::Path::new("cubara-nonexistent-felling-fixture"));
        Self {
            s,
            structures: assets::load_structure_registry(),
        }
    }

    fn block(&self, name: &str) -> BlockId {
        let registry = self.s.blocks_registry.as_deref().expect("the blocks");
        registry.id_of(name).unwrap_or_else(|| panic!("no {name}"))
    }

    /// What stands in the box, both ends in it, of logs and leaves.
    fn trees(&self, min: Block, max: Block) -> Trees {
        let registry = self.s.blocks_registry.as_deref().expect("the blocks");
        let kinds = self.structures.kinds();
        let reach: Vec<_> = kinds
            .map(|def| (self.block(&def.canopy.block), def.leaf_reach))
            .collect();
        let world = &self.s.world;
        let land = world.worldgen().tiled([min[0], min[2]], [max[0], max[2]]);
        let (land, terrain) = (land.remembering(), self.s.terrain());
        let mut out = Trees::default();
        for z in min[2]..=max[2] {
            for x in min[0]..=max[0] {
                for y in min[1]..=max[1] {
                    let block = world.block_by(&land, [x, y, z], terrain);
                    match registry.wood(block) {
                        Wood::Log => {
                            out.logs.insert([x, y, z]);
                        }
                        Wood::Leaves => {
                            let own = reach.iter().find(|(leaf, _)| *leaf == block);
                            out.leaves.insert([x, y, z], own.expect("a kind").1);
                        }
                        _ => {}
                    }
                }
            }
        }
        out
    }

    /// The leaves with a moment to fall at.
    fn due(&self) -> BTreeSet<Block> {
        self.s.world.due().iter().map(|(p, ..)| p).collect()
    }

    /// So many ticks of the world, and the longest of them.
    fn run(&mut self, ticks: u64) -> Duration {
        let mut longest = Duration::ZERO;
        for _ in 0..ticks {
            let from = Instant::now();
            self.s.sim.tick += 1;
            self.s.tick_world();
            longest = longest.max(from.elapsed());
        }
        longest
    }
}

/// **Every kind of tree holds its whole crown by its own reach**, each shape of it: the leaf
/// furthest from a log goes and no other does; and when its logs go, all of it comes down.
/// With one reach for them all, the oak's, a jungle tree shed as soon as somebody touched it.
#[test]
fn every_kind_of_tree_holds_its_own_crown() {
    let mut w = Game::new();
    let structures = assets::load_structure_registry();
    let crowns = structures.woods().expect("the woods' crowns");
    let mut furthest = vec![0; structures.kinds().count()];
    for (n, crown) in (0..).zip(crowns.forms()) {
        let def = structures.kinds().nth(crown.kind()).expect("its kind");
        let log = w.block(&def.trunk.block);
        let bough = def.trunk.bough.as_ref().map_or(log, |name| w.block(name));
        let leaves = w.block(&def.canopy.block);
        // (In the sky, each alone.)
        let base = [40 + 64 * n, 400, 40];
        let world = Arc::make_mut(&mut w.s.world);
        for (at, part) in crown.parts(0, crown.trunk().0) {
            let [x, y, z] = step(base, at);
            let block = match part {
                TreePart::Trunk => log,
                TreePart::Bough => bough,
                TreePart::Canopy => leaves,
            };
            world.set_block(x, y, z, block);
        }
        let around = [-24, 24].map(|by| step(base, [by, if by < 0 { -2 } else { 90 }, by]));
        let tree = w.trees(around[0], around[1]);
        assert_eq!(tree.loose(), BTreeSet::new(), "{} {n}", def.name);
        let held = tree.held();
        let (&tip, &steps) = held.iter().max_by_key(|&(_, &n)| n).expect("a leaf");
        furthest[crown.kind()] = furthest[crown.kind()].max(steps);

        w.s.set_block(tip, BlockId::AIR);
        let due = w.due();
        assert!(
            due.is_empty(),
            "{} {n}: {} leaves let go",
            def.name,
            due.len()
        );

        for &log in &tree.logs {
            w.s.set_block(log, BlockId::AIR);
        }
        let mut all: BTreeSet<Block> = tree.leaves.keys().copied().collect();
        all.remove(&tip);
        assert!(w.due() == all, "{} {n}: not its whole crown", def.name);
        w.run(ALL_DOWN);
        let left = w.trees(around[0], around[1]);
        assert!(
            left == Trees::default(),
            "{} {n}: some of it stays",
            def.name
        );
    }
    // (Else one reach for them all would do.)
    println!("the furthest leaf of each kind: {furthest:?} from a log");
    assert!(furthest.iter().any(|&n| n > furthest[0]), "{furthest:?}");
}

/// **Only what hung by a log is asked when it goes**, where crown touches crown: a leaf
/// further off keeps still, though the log that holds it stands further than the flood
/// looks. And whoever puts the log back before they fall has the leaves back.
#[test]
fn a_row_of_crowns_loses_only_what_hung_by_the_log() {
    let mut w = Game::new();
    let structures = assets::load_structure_registry();
    let oak = structures.kinds().next().expect("the oak");
    let [log, leaf] = [&oak.trunk.block, &oak.canopy.block].map(|name| w.block(name));
    let reach = oak.leaf_reach as i32;
    // Five logs in the sky with leaves between them, each leaf as near to one as it must be.
    let apart = 2 * reach + 1;
    let at = |x: i32| [x, 400, 8];
    let world = Arc::make_mut(&mut w.s.world);
    for x in 0..=4 * apart {
        let [x, y, z] = at(x);
        world.set_block(x, y, z, if x % apart == 0 { log } else { leaf });
    }
    let row = w.trees(at(0), at(4 * apart));
    assert_eq!(row.loose(), BTreeSet::new(), "a row that holds");

    let middle = 2 * apart;
    let own: BTreeSet<Block> = (1..=reach)
        .flat_map(|by| [at(middle - by), at(middle + by)])
        .collect();
    w.s.set_block(at(middle), BlockId::AIR);
    assert_eq!(w.due(), own, "the leaves that hung by it");
    w.s.set_block(at(middle), log);
    assert_eq!(w.due(), BTreeSet::new(), "the log is back");
    w.run(ALL_DOWN);
    assert!(w.trees(at(0), at(4 * apart)) == row, "nothing falls");

    w.s.set_block(at(middle), BlockId::AIR);
    w.run(ALL_DOWN);
    let left = w.trees(at(0), at(4 * apart));
    let gone = row.leaves.keys().copied();
    let gone: BTreeSet<Block> = gone.filter(|p| !left.leaves.contains_key(p)).collect();
    assert_eq!(gone, own, "what fell");
}

/// A tree of a closed wood of each kind, by rule: going outward from the middle of the world,
/// the first of the kind with a dozen others round it.
fn in_closed_woods(w: &Game) -> Vec<(String, TreeSite)> {
    const APART: i32 = 24;
    let (gen, terrain) = (w.s.world.worldgen(), w.s.terrain());
    let trunks: Vec<_> = w
        .structures
        .kinds()
        .map(|def| w.block(&def.trunk.block))
        .collect();
    let mut found: Vec<Option<TreeSite>> = vec![None; trunks.len()];
    let stands = |chunk: [i32; 2]| {
        let mut out = Vec::new();
        gen.trees_of_column(chunk, terrain, |_, _| true, |site| out.push(site));
        out
    };
    for ring in 0..130_i32 {
        let along = -ring..=ring;
        let square = along
            .clone()
            .flat_map(|i| along.clone().map(move |j| [i, j]));
        for [i, j] in square.filter(|[i, j]| i.abs().max(j.abs()) == ring) {
            let chunk = [i * APART, j * APART];
            if !gen.is_wooded(chunk[0] * 16 + 8, chunk[1] * 16 + 8) {
                continue;
            }
            let Some(&site) = stands(chunk).first() else {
                continue;
            };
            let trunk = w.s.world.block_at(site.x, site.base, site.z, terrain);
            let kind = trunks.iter().position(|&log| log == trunk);
            let Some(kind) = kind.filter(|&kind| found[kind].is_none()) else {
                continue;
            };
            let round = [-1, 0, 1].map(|di| [-1, 0, 1].map(|dj| [chunk[0] + di, chunk[1] + dj]));
            if round
                .concat()
                .into_iter()
                .map(|c| stands(c).len())
                .sum::<usize>()
                > 12
            {
                found[kind] = Some(site);
            }
        }
        if found.iter().all(Option::is_some) {
            break;
        }
    }
    let names = w.structures.kinds().map(|def| def.name.clone());
    names
        .zip(found)
        .filter_map(|(name, site)| Some((name, site?)))
        .collect()
}

/// **A felled tree takes none of its neighbours' leaves**, in a closed wood of each kind, as
/// it grew: at once only those leaves get a moment that no log holds any more, and when all
/// is down everything else hangs where it hung. The trees that stood too far off to be looked
/// at once lost theirs too, one leaf after another, through the whole wood.
#[test]
fn a_felled_tree_takes_nothing_from_the_wood_round_it() {
    let mut w = Game::new();
    let woods = in_closed_woods(&w);
    let names: Vec<_> = woods.iter().map(|(name, _)| name.as_str()).collect();
    println!("closed woods of {names:?}");
    assert!(woods.len() >= 3 && names[0] == "cubara:oak", "{names:?}");
    let structures = assets::load_structure_registry();
    let crowns = structures.woods().expect("the woods' crowns");
    for (name, site) in woods {
        // Wide enough for what may fall, for the leaves twice a reach further on that must
        // not, and for the logs that hold those.
        let corner = |by: i32, up: i32| [site.x + by, site.base + up, site.z + by];
        let (min, max) = (corner(-60, -24), corner(60, 90));
        let before = w.trees(min, max);
        let inside = |p: &Block| (p[0] - site.x).abs().max((p[2] - site.z).abs()) <= 45;

        // From the ground up, trunk and boughs.
        let parts = crowns.get(site.look).parts(site.look.turn, site.height);
        let own = parts
            .iter()
            .map(|(at, _)| step([site.x, site.base, site.z], *at));
        let mut logs: Vec<Block> = own.filter(|p| before.logs.contains(p)).collect();
        logs.sort_by_key(|p| (p[1], p[0], p[2]));
        assert!(logs.len() >= 4, "{name}: {} logs", logs.len());
        let (mut longest, mut all) = (Duration::ZERO, Duration::ZERO);
        for &log in &logs {
            let from = Instant::now();
            w.s.set_block(log, BlockId::AIR);
            longest = longest.max(from.elapsed());
            all += from.elapsed();
        }
        let mut after = before.clone();
        after.logs.retain(|p| !logs.contains(p));
        // (A leaf that nothing held when the land was made goes when somebody comes near.)
        let loose = after.loose();
        let due = w.due();
        let wrong = due.difference(&loose).count();
        println!(
            "{name} at ({}, {}): {} logs, {longest:.1?} for one at most and {all:.1?} for all; \
             {} of {} leaves let go, {wrong} of them held",
            site.x,
            site.z,
            logs.len(),
            due.len(),
            before.leaves.len()
        );
        assert_eq!(wrong, 0, "{name}: leaves of the trees that stand");
        let new = loose
            .difference(&before.loose())
            .copied()
            .collect::<BTreeSet<_>>();
        assert!(
            !new.is_empty() && new.is_subset(&due),
            "{name}: some of its own stay"
        );

        let tick = w.run(ALL_DOWN);
        println!("{name}: {tick:.1?} for a tick at most while they fall");
        assert!(w.due().is_empty(), "{name}: some are still to fall");
        let left = w.trees(min, max);
        let held = |trees: &Trees| -> BTreeSet<Block> {
            let there = trees
                .leaves
                .keys()
                .filter(|p| inside(p) && !due.contains(*p));
            there.copied().collect()
        };
        assert!(
            held(&left) == held(&after),
            "{name}: the wood is not as it was"
        );
    }
}
