//! What the trees do (`docs/SEASONS.md` §8): leaves that lose their trunk fall
//! and sometimes leave a sapling, and a sapling is planted on the ground its
//! species grows on. And what else comes off when its block goes: a sapling,
//! and a torch (`docs/LIGHT.md` §9.6).
//!
//! Everything here runs from one place, [`Server::after_edit`], which every
//! block change passes through, and from one line of [`Server::tick_world`]. No
//! block asks "am I held?" when its moment comes: the flood below decides when
//! a block changes beside it, and the list ([`cubara_world::due::DueList`])
//! carries the answer until then.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cubara_voxel::{BlockId, BlockRegistry, DropRule, FixedVec3, Wood, TORCH_FACES};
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
    /// What a block change at `pos` (`old` to `new`) sets going. Called by
    /// [`Server::set_block`], so a break, a placement and a fall all pass here.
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
    /// leaves near it still hold (`SEASONS.md` §8.4): a leaf holds when a path
    /// of at most `leaf_reach` leaves joins it to a log. Each leaf that does
    /// not gets a moment; each that does has its moment taken off.
    fn reflood(&mut self, pos: [i32; 3], registry: &BlockRegistry) {
        let Some(terrain) = self.terrain else {
            return;
        };
        let reach = terrain
            .oak
            .map_or(cubara_voxel::DEFAULT_LEAF_REACH, |o| o.leaf_reach);
        let now = self.sim.tick;
        let wood_at =
            |s: &Server, p: [i32; 3]| registry.wood(s.world.block_at(p[0], p[1], p[2], terrain));

        // The crown that touches the change: every leaf joined to it by leaves,
        // at most twice the reach away. Logs are found on its edge.
        let mut crown: BTreeMap<[i32; 3], Wood> = BTreeMap::new();
        let mut depth: VecDeque<([i32; 3], u32)> = VecDeque::new();
        // The change itself, if it is a leaf now, and every leaf beside it.
        for d in std::iter::once([0, 0, 0]).chain(NEIGHBOURS) {
            let p = step(pos, d);
            let w = wood_at(self, p);
            if matches!(w, Wood::Leaves | Wood::PlacedLeaves) && crown.insert(p, w).is_none() {
                depth.push_back((p, 1));
            }
        }
        let mut sources: BTreeSet<[i32; 3]> = BTreeSet::new();
        while let Some((p, n)) = depth.pop_front() {
            for d in NEIGHBOURS {
                let q = step(p, d);
                match wood_at(self, q) {
                    Wood::Log => {
                        sources.insert(p);
                    }
                    w @ (Wood::Leaves | Wood::PlacedLeaves) => {
                        if n < 2 * reach && crown.insert(q, w).is_none() {
                            depth.push_back((q, n + 1));
                        }
                    }
                    Wood::None => {}
                }
            }
        }

        // From the logs outward, through the crown.
        let mut held: BTreeSet<[i32; 3]> = sources.iter().copied().collect();
        let mut wave: Vec<[i32; 3]> = sources.into_iter().collect();
        for _ in 1..reach {
            let mut next = Vec::new();
            for p in wave {
                for d in NEIGHBOURS {
                    let q = step(p, d);
                    if crown.contains_key(&q) && held.insert(q) {
                        next.push(q);
                    }
                }
            }
            wave = next;
        }

        let world = std::sync::Arc::make_mut(&mut self.world);
        let mut falling = Vec::new();
        for (&p, &w) in &crown {
            if w != Wood::Leaves {
                continue; // a placed leaf holds nothing and falls never
            }
            if held.contains(&p) {
                world.due_mut().remove(p);
            } else if world.due().get(p).is_none() {
                falling.push(p);
            }
        }
        for p in falling {
            let moment = fall_moment(world.seed(), p, now);
            world.due_mut().insert(p, moment, What::Fall);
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
                    self.set_block(pos, BlockId::AIR);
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
