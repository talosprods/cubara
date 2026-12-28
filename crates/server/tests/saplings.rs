//! Step 5 of `docs/SEASONS.md`: leaves leave saplings, the player plants them,
//! and a felled tree loses its crown. On the real shipped assets.

use std::sync::Arc;

use cubara_server::{Action, Server};
use cubara_sim::{Player, PlayerId};
use cubara_voxel::{tree_part_at, Angle, BlockId, Fixed, FixedVec3, TreePart};

const SKY: i32 = 400;

struct Rig {
    s: Server,
    who: PlayerId,
}

impl Rig {
    fn new() -> Rig {
        let mut s = Server::new();
        s.open(std::path::Path::new("cubara-nonexistent-saplings-fixture"));
        let who = s.local.expect("a local client");
        *s.sim.player_mut(who) =
            Player::new(FixedVec3::from_blocks(0, SKY, 0), Angle::ZERO, Angle::ZERO);
        Rig { s, who }
    }

    fn block(&self, name: &str) -> BlockId {
        self.s
            .blocks_registry
            .as_deref()
            .and_then(|r| r.id_of(name))
            .unwrap_or_else(|| panic!("no block {name}"))
    }

    fn at(&self, p: [i32; 3]) -> BlockId {
        self.s.world.block_at(p[0], p[1], p[2], self.s.terrain())
    }

    /// Every item on the ground that is a sapling.
    fn saplings_on_the_ground(&self) -> usize {
        let id = self
            .s
            .items
            .as_ref()
            .unwrap()
            .id_of("cubara:oak_sapling")
            .unwrap();
        self.s
            .sim
            .entities
            .sorted()
            .iter()
            .filter(|(_, d)| d.stack.item() == id)
            .map(|(_, d)| d.stack.count() as usize)
            .sum()
    }

    /// The blocks of one oak standing on `base` (the trunk's first block):
    /// `(position, is_log)`.
    fn oak(base: [i32; 3], height: i32, radius: i32) -> Vec<([i32; 3], bool)> {
        let mut out = Vec::new();
        for dy in -radius..=height + 1 {
            for dz in -radius..=radius {
                for dx in -radius..=radius {
                    let part = tree_part_at(dx.abs(), dz.abs(), dy, height, radius);
                    let p = [base[0] + dx, base[1] + dy, base[2] + dz];
                    match part {
                        Some(TreePart::Trunk | TreePart::Bough) => out.push((p, true)),
                        Some(TreePart::Canopy) => out.push((p, false)),
                        None => {}
                    }
                }
            }
        }
        out
    }

    /// Stand a tree up through the server, so the list sees it grow.
    fn plant_oak(&mut self, base: [i32; 3], height: i32, radius: i32) {
        let (log, leaves) = (
            self.block("cubara:oak_log"),
            self.block("cubara:oak_leaves"),
        );
        for (p, is_log) in Rig::oak(base, height, radius) {
            self.s.set_block(p, if is_log { log } else { leaves });
        }
    }

    /// Stand a tree up beneath the server's notice (no list entries): a whole
    /// forest of them cheaply.
    fn plant_oak_quietly(&mut self, base: [i32; 3], height: i32, radius: i32) {
        let (log, leaves) = (
            self.block("cubara:oak_log"),
            self.block("cubara:oak_leaves"),
        );
        let world = Arc::make_mut(&mut self.s.world);
        for (p, is_log) in Rig::oak(base, height, radius) {
            world.set_block(p[0], p[1], p[2], if is_log { log } else { leaves });
        }
    }

    fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.s.sim.tick += 1;
            self.s.tick_world();
        }
    }
}

fn shipped_oak() -> cubara_voxel::StructureDef {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/structures");
    cubara_voxel::StructureRegistry::load(&dir)
        .expect("the shipped structures load")
        .get("cubara:oak")
        .expect("an oak")
        .clone()
}

/// Every position of the tree that is leaf.
fn leaves_of(tree: &[([i32; 3], bool)]) -> Vec<[i32; 3]> {
    tree.iter()
        .filter(|(_, log)| !log)
        .map(|(p, _)| *p)
        .collect()
}

#[test]
fn every_shipped_tree_holds_its_own_leaves() {
    // Whatever height the file allows, a standing tree has nothing due: every
    // leaf is within the reach of its own trunk (§8.4). A species with a wide
    // crown that forgot to name a longer `leaf_reach` fails here.
    let def = shipped_oak();
    let (lo, hi) = def.trunk.height;
    for height in lo..=hi {
        let mut rig = Rig::new();
        rig.plant_oak([40, SKY, 40], height, def.canopy.radius);
        assert_eq!(
            rig.s.world.due().len(),
            0,
            "a tree of height {height} has leaves that its own trunk does not hold"
        );
        // ...and takes the whole crown with it when the trunk goes, so the
        // test is not green merely because nothing was ever asked.
        let log = rig.block("cubara:oak_log");
        let leaves = leaves_of(&Rig::oak([40, SKY, 40], height, def.canopy.radius));
        for (p, is_log) in Rig::oak([40, SKY, 40], height, def.canopy.radius) {
            if is_log {
                rig.s.set_block(p, BlockId::AIR);
            }
        }
        let _ = log;
        assert_eq!(rig.s.world.due().len(), leaves.len(), "height {height}");
    }
}

#[test]
fn a_felled_tree_loses_its_crown_and_its_neighbour_keeps_his() {
    // Two crowns that touch, leaf against leaf, each held by its own trunk, and as wide as
    // a third of the reach of the game's oak: so the far side of the one is out of the
    // reach of the other's trunk. (Nearer by, his neighbour holds the crown of a felled
    // tree, as in a dense wood.)
    let trees = cubara_server::assets::load_structure_registry();
    let reach = trees.get("cubara:oak").expect("an oak").leaf_reach as i32;
    let (h, r) = (shipped_oak().trunk.height.0, reach / 3);
    let mut rig = Rig::new();
    let (a, b) = ([60, SKY, 60], [60 + 2 * r + 1, SKY, 60]);
    rig.plant_oak(a, h, r);
    rig.plant_oak(b, h, r);
    assert_eq!(rig.s.world.due().len(), 0);

    let mine = Rig::oak(a, h, r);
    let his = Rig::oak(b, h, r);
    for (p, is_log) in &mine {
        if *is_log {
            rig.s.set_block(*p, BlockId::AIR);
        }
    }
    assert!(!rig.s.world.due().is_empty(), "the crown was not marked");
    let leaf = rig.block("cubara:oak_leaves");
    for p in leaves_of(&his) {
        assert!(
            rig.s.world.due().get(p).is_none(),
            "a leaf of the standing tree was marked: {p:?}"
        );
    }
    // The far side of the felled crown is more than the reach from his trunk.
    let far = [a[0] - r, a[1] + h - 2, a[2]];
    assert_eq!(rig.at(far), leaf);
    assert!(
        rig.s.world.due().get(far).is_some(),
        "the far leaf was not marked"
    );

    // 45 seconds later: his tree is whole, and the far side of mine is gone.
    rig.run(45 * 60 + 10);
    for p in leaves_of(&his) {
        assert_eq!(rig.at(p), leaf, "a leaf of the standing tree fell: {p:?}");
    }
    assert_eq!(rig.at(far), BlockId::AIR, "a leaf without a trunk stayed");
    assert_eq!(
        rig.s.world.due().iter().count(),
        0,
        "every moment was kept or taken off"
    );
}

#[test]
fn placed_leaves_stay() {
    let mut rig = Rig::new();
    let leaf_item = rig
        .s
        .items
        .as_ref()
        .unwrap()
        .id_of("cubara:oak_leaves")
        .unwrap();
    // The leaf item places a block that is not the tree's leaf.
    let slot = rig.s.sim.player_mut(rig.who).inventory.selected_slot() as usize;
    let stack = rig
        .s
        .items
        .as_ref()
        .unwrap()
        .new_stack(leaf_item, 4)
        .unwrap();
    rig.s
        .sim
        .player_mut(rig.who)
        .inventory
        .set_slot(slot, Some(stack));
    // A block to place against, in front of the player.
    let stone = rig.block("cubara:stone");
    rig.s.set_block([0, SKY, -3], stone);
    rig.s.apply_as(rig.who, Action::Place);
    let placed = rig.block("cubara:oak_leaves_placed");
    assert_eq!(
        rig.at([0, SKY, -2]),
        placed,
        "the leaf item places the placed leaf"
    );
    assert_eq!(rig.s.world.due().len(), 0);
    rig.run(50 * 60);
    assert_eq!(rig.at([0, SKY, -2]), placed, "a placed leaf fell");
    // The contrast: the same leaf of a tree, with no trunk, goes.
    let tree_leaf = rig.block("cubara:oak_leaves");
    rig.s.set_block([0, SKY + 10, -2], tree_leaf);
    rig.run(50 * 60);
    assert_eq!(rig.at([0, SKY + 10, -2]), BlockId::AIR);
}

#[test]
fn a_whole_tree_gives_about_three_saplings() {
    let def = shipped_oak();
    let (h, r) = (def.trunk.height.0, def.canopy.radius);
    let leaves = leaves_of(&Rig::oak([0, 0, 0], h, r)).len();
    let run = |trees: i32| -> usize {
        let mut rig = Rig::new();
        let log = rig.block("cubara:oak_log");
        for t in 0..trees {
            let base = [2000 + 12 * (t % 40), SKY, 2000 + 12 * (t / 40)];
            rig.plant_oak_quietly(base, h, r);
            // The trunk's base goes: the crown is marked and falls.
            rig.s.set_block(base, BlockId::AIR);
            let _ = log;
            // Fell the rest of the trunk too.
            for dy in 1..h {
                rig.s
                    .set_block([base[0], base[1] + dy, base[2]], BlockId::AIR);
            }
            // The whole span of moments at once, then the few ticks it takes
            // to let eight go at a time.
            rig.s.sim.tick += 45 * 60 + 20;
            rig.run(leaves as u64 / 8 + 2);
        }
        rig.saplings_on_the_ground()
    };
    let first = run(1000);
    let mean = first as f64 / 1000.0;
    assert!(
        (2.8..3.7).contains(&mean),
        "{first} saplings from 1000 trees of {leaves} leaves: {mean} a tree"
    );
    assert_eq!(first, run(1000), "a replay gives the same saplings");
}

#[test]
fn a_sapling_is_planted_on_every_turf_and_nowhere_else() {
    let mut rig = Rig::new();
    let sapling_block = rig.block("cubara:oak_sapling");
    let item = rig
        .s
        .items
        .as_ref()
        .unwrap()
        .id_of("cubara:oak_sapling")
        .unwrap();
    let half = Fixed::from_raw(cubara_voxel::fixed::ONE / 2);
    // Straight down over the middle of a block three below.
    *rig.s.sim.player_mut(rig.who) = Player::new(
        FixedVec3::from_blocks(0, SKY, -3) + FixedVec3::new(half, Fixed::ZERO, half),
        Angle::ZERO,
        Angle::from_radians(-1.55),
    );
    let stack = rig.s.items.as_ref().unwrap().new_stack(item, 16).unwrap();
    let slot = rig.s.sim.player_mut(rig.who).inventory.selected_slot() as usize;
    rig.s
        .sim
        .player_mut(rig.who)
        .inventory
        .set_slot(slot, Some(stack));
    let ground = [0, SKY - 3, -3];
    let above = [0, SKY - 2, -3];
    let held = |r: &Rig| {
        r.s.sim
            .player(r.who)
            .inventory
            .slot(slot)
            .map_or(0, |s| s.count())
    };

    // Rock, bare soil and what lies loose: nothing is planted and nothing is spent.
    for name in ["stone", "soil", "sand", "gravel", "mud"] {
        let block = rig.block(&format!("cubara:{name}"));
        rig.s.set_block(ground, block);
        rig.s.apply_as(rig.who, Action::Place);
        assert_eq!(rig.at(above), BlockId::AIR, "{name}");
        assert_eq!(held(&rig), 16, "a click on {name} plants nothing");
    }

    // The turf of every land: planted, one spent, and the body walks through it.
    let turfs = [
        "grass",
        "dry_grass",
        "savanna_grass",
        "jungle_grass",
        "forest_moss",
        "tundra_lichen",
        "tundra_heath",
        "alpine_grass",
        "alpine_flowers",
        "podzol",
    ];
    for (planted, name) in (1..).zip(turfs) {
        rig.s.set_block(above, BlockId::AIR);
        let block = rig.block(&format!("cubara:{name}"));
        rig.s.set_block(ground, block);
        rig.s.apply_as(rig.who, Action::Place);
        assert_eq!(rig.at(above), sapling_block, "{name}");
        assert_eq!(held(&rig), 16 - planted, "{name}");
    }
    assert!(
        !rig.s
            .world
            .is_solid_at(above[0], above[1], above[2], rig.s.terrain()),
        "a sapling is not solid"
    );

    // The ground goes and the sapling comes off as the item it is.
    assert_eq!(rig.saplings_on_the_ground(), 0);
    rig.s.set_block(ground, BlockId::AIR);
    assert_eq!(rig.at(above), BlockId::AIR);
    assert_eq!(rig.saplings_on_the_ground(), 1);
}

#[test]
fn a_leaf_broken_by_hand_rolls_the_same_dice() {
    let mut rig = Rig::new();
    let leaf = rig.block("cubara:oak_leaves");
    // Survival: the default for a joined player.
    let mut total = 0;
    for i in 0..2000 {
        let p = [100 + i, SKY, 100];
        rig.s.set_block(p, leaf);
        rig.s.break_at_as(rig.who, p);
        total = {
            let id = rig
                .s
                .items
                .as_ref()
                .unwrap()
                .id_of("cubara:oak_sapling")
                .unwrap();
            let inv = &rig.s.sim.player(rig.who).inventory;
            (0..cubara_sim::SLOT_COUNT)
                .filter_map(|s| inv.slot(s))
                .filter(|st| st.item() == id)
                .map(|st| st.count() as u32)
                .sum::<u32>()
        };
    }
    // One in twenty: 100 of 2000, give or take.
    assert!(
        (60..=140).contains(&total),
        "{total} saplings from 2000 leaves"
    );
}

fn scratch_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("cubara-saplings-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_list_survives_a_save_and_the_leaves_of_an_old_world_are_placed_ones() {
    let dir = scratch_dir("save");
    let mut rig = Rig::new();
    let leaf = rig.block("cubara:oak_leaves");
    // A leaf with no trunk: due. And one on the list's far side of the world.
    rig.s.set_block([30, SKY, 30], leaf);
    rig.s.set_block([-500, SKY, 700], leaf);
    let due: Vec<_> = rig.s.world.due().iter().collect();
    assert_eq!(due.len(), 2);
    assert!(rig.s.save_to(&dir).is_some());

    // The list comes back exactly, and moves the hash with it.
    let mut back = Server::new();
    assert!(back.open(&dir), "the saved world loads");
    assert_eq!(back.world.due().iter().collect::<Vec<_>>(), due);
    assert_eq!(back.hash(), rig.s.hash());
    let mut without = Server::new();
    without.open(std::path::Path::new("cubara-nonexistent-saplings-fixture"));
    assert_ne!(
        back.world.due().len(),
        without.world.due().len(),
        "the list is part of the world"
    );

    // The same save as a world of before: format 6, no list. Every leaf that
    // is an edit was a player's, so it loads as the leaf that never falls.
    let level = dir.join("level.ron");
    let text = std::fs::read_to_string(&level).unwrap();
    // The number this build writes, not a literal: the chest raised it (the
    // saved list is what this test is about, and it is there from format 7).
    let now = format!("format_version: {}", cubara_sim::FORMAT_VERSION);
    assert!(text.contains(&now));
    let text = text.replace(&now, "format_version: 6");
    std::fs::write(&level, text).unwrap();
    let mut old = Server::new();
    assert!(old.open(&dir));
    let placed = old
        .blocks_registry
        .as_deref()
        .unwrap()
        .id_of("cubara:oak_leaves_placed")
        .unwrap();
    for p in [[30, SKY, 30], [-500, SKY, 700]] {
        assert_eq!(old.world.block_at(p[0], p[1], p[2], old.terrain()), placed);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
