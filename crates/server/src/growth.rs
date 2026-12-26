//! What the trees do (`docs/SEASONS.md` §8): leaves that lose their trunk fall
//! and sometimes leave a sapling, and a sapling is planted on the ground its
//! species grows on. And what else comes off when its block goes: a sapling,
//! and a torch (`docs/LIGHT.md` §9.6).
//!
//! Everything here runs from where a block changes ([`Server::set_block`]):
//! [`Server::after_edit`] for what hangs on it, [`Server::ask_the_leaves`] for
//! the leaves round it; and from one line of [`Server::tick_world`]. No
//! block asks "am I held?" when its moment comes: the flood below decides when
//! a block changes beside it, and the list ([`cubara_world::due::DueList`])
//! carries the answer until then.

use cubara_voxel::{
    BlockId, BlockRegistry, DropRule, FixedVec3, StructureRegistry, Wood, DEFAULT_LEAF_REACH,
    TORCH_FACES,
};
use cubara_world::due::What;

use crate::{drop_centre, Server};

/// The shortest and the longest a leaf without a trunk hangs on, in ticks
/// (60 a second): 5 and 45 seconds (`SEASONS.md` §8.4). Whether leaves fall
/// all at once or one by one is what a player sees of it; a spread is what
/// makes a felled crown come down like a tree rather than like a switch.
pub const FALL_AFTER_MIN: u64 = 5 * 60;
pub const FALL_AFTER_MAX: u64 = 45 * 60;

/// At most this many leaves go in one tick (`SEASONS.md` §8.1).
pub const FALLS_PER_TICK: usize = 8;

const NEIGHBOURS: [[i32; 3]; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];

fn step(p: [i32; 3], d: [i32; 3]) -> [i32; 3] {
    [p[0] + d[0], p[1] + d[1], p[2] + d[2]]
}

/// **How many leaves from a log a leaf may hang and still hold** (`SEASONS.md` §8.4), by its
/// block: what the file of its own kind of tree says. A jungle tree's crown is wider than a
/// birch's, and one number for both would let the one shed while it stands.
#[derive(Clone, Debug, Default)]
pub(crate) struct LeafReach {
    of: Vec<(BlockId, u32)>,
    /// The longest of them.
    most: u32,
}

impl LeafReach {
    /// Of every kind of tree that grows: those of the woods, or the one oak of a land without.
    pub(crate) fn new(structures: &StructureRegistry, registry: &BlockRegistry) -> Self {
        let mut of = Vec::new();
        let alone = structures.woods().is_none();
        let alone = structures.get("cubara:oak").filter(|_| alone);
        for def in structures.kinds().chain(alone) {
            let grown = &def.canopy.block;
            for name in [grown.clone(), format!("{grown}_placed")] {
                of.extend(registry.id_of(&name).map(|block| (block, def.leaf_reach)));
            }
        }
        let most = of.iter().map(|&(_, reach)| reach).max();
        let most = most.unwrap_or(0).max(DEFAULT_LEAF_REACH);
        Self { of, most }
    }

    fn get(&self, leaf: BlockId) -> u32 {
        let own = self.of.iter().find(|(block, _)| *block == leaf);
        own.map_or(DEFAULT_LEAF_REACH, |&(_, reach)| reach)
    }
}

/// What a flood knows of one block.
#[derive(Clone, Copy, Default)]
struct Met {
    /// What it is; `None` until somebody looked.
    wood: Option<Wood>,
    /// A leaf's own reach.
    reach: u32,
    /// How many leaves it is from the change, itself counted; 0 for one that is not joined
    /// to it.
    away: u32,
    holds: bool,
}

/// The blocks round a change, each looked at once: a cube of them.
struct Round {
    first: [i32; 3],
    side: i32,
    met: Vec<Met>,
}

impl Round {
    /// Those at most `far` from `pos` along each axis.
    fn new(pos: [i32; 3], far: i32) -> Self {
        let side = 2 * far + 1;
        Self {
            first: pos.map(|v| v - far),
            side,
            met: vec![Met::default(); (side * side * side) as usize],
        }
    }

    fn at(&mut self, p: [i32; 3]) -> &mut Met {
        let [x, y, z] = [0, 1, 2].map(|a| p[a] - self.first[a]);
        &mut self.met[((y * self.side + z) * self.side + x) as usize]
    }
}

/// The moment a leaf that lost its trunk at `now` goes.
fn fall_moment(seed: u64, pos: [i32; 3], now: u64) -> u64 {
    let span = FALL_AFTER_MAX - FALL_AFTER_MIN + 1;
    now + FALL_AFTER_MIN + scatter(seed, pos, now) % span
}

/// A number from the seed, the place and the moment alone: the same in a
/// replay, and unlike the world's dice, it does not move when something else
/// rolls first.
fn scatter(seed: u64, pos: [i32; 3], now: u64) -> u64 {
    let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
    for v in [
        pos[0] as i64 as u64,
        pos[1] as i64 as u64,
        pos[2] as i64 as u64,
        now,
    ] {
        h = (h ^ v).wrapping_mul(0x0100_0000_01B3);
        h ^= h >> 29;
        h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    }
    h ^ (h >> 32)
}

impl Server {
    /// What a block change at `pos` (`old` to `new`) sets going at once. Called by
    /// [`Server::change_block`], so a break, a placement and a fall all pass here.
    pub(crate) fn after_edit(&mut self, pos: [i32; 3], old: BlockId, new: BlockId) {
        let Some(registry) = self.blocks_registry.clone() else {
            return;
        };
        let Some(terrain) = self.terrain else {
            return;
        };
        // Whatever was due here is about a block that is no longer there.
        if self.world.due().get(pos).is_some() {
            std::sync::Arc::make_mut(&mut self.world)
                .due_mut()
                .remove(pos);
        }
        // A sapling stands on ground. Take the ground away and it comes off.
        let above = [pos[0], pos[1] + 1, pos[2]];
        if new != old
            && terrain.is_plant(self.world.block_at(above[0], above[1], above[2], terrain))
            && !terrain.is_solid(new)
        {
            self.come_off(above, &registry);
        }
        // Nor does a torch hang on nothing: each that is on a face of this block
        // comes off with it, the one on its top and the ones against its sides.
        if new != old && !terrain.is_solid(new) {
            for (face, _) in TORCH_FACES {
                let beside = step(pos, face.normal().map(|n| n as i32));
                if self.world.torch_at(beside, terrain) == Some(face) {
                    self.come_off(beside, &registry);
                }
            }
        }
    }

    /// Where a log or a leaf came or went, which of the leaves near it still hold.
    pub(crate) fn ask_the_leaves(&mut self, pos: [i32; 3], old: BlockId, new: BlockId) {
        let Some(registry) = self.blocks_registry.clone() else {
            return;
        };
        let touches_tree = |b: BlockId| registry.wood(b) != Wood::None;
        if touches_tree(old) || touches_tree(new) {
            self.reflood(pos, &registry);
        }
    }

    /// What stands at `at` comes off what held it, as the item it is.
    fn come_off(&mut self, at: [i32; 3], registry: &BlockRegistry) {
        let Some(terrain) = self.terrain else {
            return;
        };
        let block = self.world.block_at(at[0], at[1], at[2], terrain);
        self.set_block(at, BlockId::AIR);
        let Some(items) = self.items.as_ref() else {
            return;
        };
        // A torch against a wall is another block than the one on the floor and
        // the same item, which its file names.
        let drops = registry.drops(block);
        let name = match &drops {
            DropRule::Item(drop) => Some(drop.item.as_str()),
            _ => registry.name_of(block),
        };
        let stack = name
            .and_then(|name| items.id_of(name))
            .and_then(|item| items.new_stack(item, 1).ok());
        if let Some(stack) = stack {
            self.sim
                .entities
                .spawn_item(stack, drop_centre(at), FixedVec3::ZERO);
        }
    }

    /// One flood from the logs beside a change at `pos` says which of the
    /// leaves near it still hold (`SEASONS.md` §8.4): a leaf holds when leaves
    /// that hold join it to a log, no more of them than its own kind's reach.
    /// Each leaf that does not gets a moment; each that does has its moment
    /// taken off.
    ///
    /// **Only a leaf within its reach of the change is judged**: one further on
    /// never hung by what changed, and its own log may stand past what is
    /// looked at here. In a wood, where crown touches crown, giving that one a
    /// moment as well took leaves off the trees that stand, whose fall was a
    /// change again, and so on through the whole wood.
    fn reflood(&mut self, pos: [i32; 3], registry: &BlockRegistry) {
        let Some(terrain) = self.terrain else {
            return;
        };
        let most = self.leaf_reach.most;
        // A leaf at its reach from the change may hang by a log its reach further on.
        let far = 2 * most as i32 + 1;
        let mut round = Round::new(pos, far);
        let area = [-far, far].map(|by| [pos[0] + by, pos[2] + by]);
        let land = self.world.worldgen().tiled(area[0], area[1]).remembering();
        let (world, reach) = (&self.world, &self.leaf_reach);
        let look = |p: [i32; 3]| {
            let block = world.block_by(&land, p, terrain);
            Met {
                wood: Some(registry.wood(block)),
                reach: reach.get(block),
                ..Met::default()
            }
        };
        let wood_at = |round: &mut Round, p: [i32; 3]| {
            let met = round.at(p);
            if met.wood.is_none() {
                *met = look(p);
            }
            met.wood.unwrap_or_default()
        };
        // Whether `p` is a leaf nobody met yet; it is so many leaves away then.
        let meets = |round: &mut Round, p: [i32; 3], away: u32| {
            let leaf = matches!(wood_at(round, p), Wood::Leaves | Wood::PlacedLeaves);
            let met = round.at(p);
            let new = leaf && met.away == 0;
            if new {
                met.away = away;
            }
            new
        };

        // The leaves joined to the change by leaves, from it outward: the change itself, if
        // it is a leaf now, and every leaf beside it. As far as one that is judged can hang.
        let mut wave: Vec<[i32; 3]> = std::iter::once([0; 3])
            .chain(NEIGHBOURS)
            .map(|d| step(pos, d))
            .filter(|&p| meets(&mut round, p, 1))
            .collect();
        let (mut crown, mut by_a_log) = (Vec::new(), Vec::new());
        let (mut away, mut limit) = (1, most);
        while !wave.is_empty() {
            for &p in &wave {
                let reach = round.at(p).reach;
                if away <= reach {
                    limit = limit.max(away + reach);
                }
            }
            let mut next = Vec::new();
            for &p in &wave {
                let mut holds = false;
                for d in NEIGHBOURS {
                    let q = step(p, d);
                    if away < limit && meets(&mut round, q, away + 1) {
                        next.push(q);
                    }
                    holds |= round.at(q).wood == Some(Wood::Log);
                }
                if holds {
                    by_a_log.push(p);
                }
            }
            crown.append(&mut wave);
            wave = next;
            away += 1;
        }

        // From the logs outward, through the leaves that hold.
        let mut wave = by_a_log;
        for &p in &wave {
            round.at(p).holds = true;
        }
        let mut from_a_log = 1;
        while !wave.is_empty() {
            from_a_log += 1;
            let mut next = Vec::new();
            for p in wave {
                for d in NEIGHBOURS {
                    let q = step(p, d);
                    let met = round.at(q);
                    if met.away > 0 && !met.holds && from_a_log <= met.reach {
                        met.holds = true;
                        next.push(q);
                    }
                }
            }
            wave = next;
        }

        let now = self.sim.tick;
        let world = std::sync::Arc::make_mut(&mut self.world);
        for p in crown {
            let leaf = *round.at(p);
            if leaf.wood != Some(Wood::Leaves) {
                continue; // a placed leaf holds nothing and falls never
            }
            if leaf.holds {
                world.due_mut().remove(p);
            } else if leaf.away <= leaf.reach && world.due().get(p).is_none() {
                let moment = fall_moment(world.seed(), p, now);
                world.due_mut().insert(p, moment, What::Fall);
            }
        }
    }

    /// The leaves whose moment has come go: at most [`FALLS_PER_TICK`] a tick.
    pub(crate) fn tick_due(&mut self) {
        let now = self.sim.tick;
        let (Some(registry), Some(terrain)) = (self.blocks_registry.clone(), self.terrain) else {
            return;
        };
        for _ in 0..FALLS_PER_TICK {
            let Some((pos, what)) = self.world.due().first_due(now) else {
                break;
            };
            std::sync::Arc::make_mut(&mut self.world)
                .due_mut()
                .remove(pos);
            match what {
                What::Fall => {
                    let block = self.world.block_at(pos[0], pos[1], pos[2], terrain);
                    // Only a leaf of a tree is asked to go; if the place holds
                    // anything else the entry was stale.
                    if registry.wood(block) != Wood::Leaves {
                        continue;
                    }
                    // Nothing that holds hangs on it, so no leaf is asked.
                    self.change_block(pos, BlockId::AIR);
                    self.leave_what_it_leaves(block, pos, &registry);
                }
            }
        }
    }

    /// The chance a broken or fallen block has of leaving something, rolled
    /// with the world's own dice. Spawns it where the block was.
    fn leave_what_it_leaves(&mut self, block: BlockId, pos: [i32; 3], registry: &BlockRegistry) {
        let DropRule::Chance { item, one_in } = registry.drops(block).clone() else {
            return;
        };
        let one_in = one_in.max(1) as f32;
        if self.sim.roll() * one_in >= 1.0 {
            return;
        }
        let Some(items) = self.items.as_ref() else {
            return;
        };
        let stack = items
            .id_of(&item.item)
            .and_then(|id| items.new_stack(id, item.count).ok());
        if let Some(stack) = stack {
            self.sim
                .entities
                .spawn_item(stack, drop_centre(pos), FixedVec3::ZERO);
        }
    }
}
