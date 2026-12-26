//! The torch in the hands of a player (`docs/LIGHT.md` §9.6): where it goes,
//! what becomes of it when its block goes, and what it is made of. On the real
//! shipped assets.

use cubara_server::{Action, Server};
use cubara_sim::{Player, PlayerId};
use cubara_voxel::{
    Angle, BlockId, BlockRegistry, Face, Fixed, FixedVec3, ItemId, Station, TORCH_FACES,
};

/// The block that holds the torch, high in the open air.
const HOLDER: [i32; 3] = [0, 400, 0];

struct Rig {
    s: Server,
    who: PlayerId,
}

impl Rig {
    /// A block of stone in the air, and a player with three torches who looks at
    /// `face` of it from four blocks away: his feet are not where the torch goes.
    fn looking_at(face: Face) -> Rig {
        let mut s = Server::new();
        s.open(std::path::Path::new("cubara-nonexistent-torches-fixture"));
        let who = s.local.expect("a local client");
        let out = face.normal().map(|n| n as i32);
        let half = Fixed::from_raw(cubara_voxel::fixed::ONE / 2);
        let [x, y, z] = [0, 1, 2].map(|k| HOLDER[k] + 4 * out[k]);
        let eye = FixedVec3::from_blocks(x, y, z) + FixedVec3::new(half, half, half);
        // The turn that looks back at it: found, and not worked out, so that
        // nothing here knows which way a yaw goes round.
        let turns = [0.0, 0.5, 1.0, 1.5].map(|t| t * std::f32::consts::PI);
        let tilt = -1.55 * out[1] as f32;
        let looks_back = |p: &Player| {
            let (look, out) = (p.look_dir_f32().to_array(), face.normal());
            (0..3).map(|k| look[k] * out[k]).sum::<f32>() < -0.99
        };
        let mut players = turns.into_iter().map(|yaw| {
            let [yaw, tilt] = [yaw, tilt].map(Angle::from_radians);
            Player::new(eye, yaw, tilt)
        });
        *s.sim.player_mut(who) = players.find(looks_back).expect("one of the four");
        let mut rig = Rig { s, who };
        rig.put(HOLDER, "cubara:stone");
        rig.hold("cubara:torch");
        rig
    }

    /// Three of an item in the hand, and nothing else.
    fn hold(&mut self, name: &str) {
        let item = self.item(name);
        let stack = self.s.items.as_ref().unwrap().new_stack(item, 3).unwrap();
        let slot = self.slot();
        let inventory = &mut self.s.sim.player_mut(self.who).inventory;
        inventory.set_slot(slot, Some(stack));
    }

    fn slot(&self) -> usize {
        self.s.sim.player(self.who).inventory.selected_slot() as usize
    }

    fn held(&self) -> u8 {
        let inventory = &self.s.sim.player(self.who).inventory;
        inventory.slot(self.slot()).map_or(0, |s| s.count())
    }

    fn blocks(&self) -> &BlockRegistry {
        self.s.blocks_registry.as_deref().expect("the blocks")
    }

    fn item(&self, name: &str) -> ItemId {
        let items = self.s.items.as_ref().expect("the items");
        items.id_of(name).unwrap_or_else(|| panic!("no {name}"))
    }

    fn put(&mut self, at: [i32; 3], name: &str) {
        let block = match name {
            "" => BlockId::AIR,
            _ => self.blocks().id_of(name).expect(name),
        };
        self.s.set_block(at, block);
    }

    fn at(&self, [x, y, z]: [i32; 3]) -> BlockId {
        self.s.world.block_at(x, y, z, self.s.terrain())
    }

    /// The torch on `face` of a block.
    fn torch(&self, face: Face) -> BlockId {
        let floor = self.blocks().id_of("cubara:torch").expect("a torch");
        self.blocks().torch_on(floor, face).expect("a torch on it")
    }

    /// The torches that lie on the ground, as items.
    fn lying(&self) -> usize {
        let torch = self.item("cubara:torch");
        let all = self.s.sim.entities.sorted();
        let torches = all.iter().filter(|(_, d)| d.stack.item() == torch);
        torches.map(|(_, d)| d.stack.count() as usize).sum()
    }
}

/// The block before `face` of the one that holds the torch.
fn before(face: Face) -> [i32; 3] {
    let out = face.normal();
    std::array::from_fn(|k| HOLDER[k] + out[k] as i32)
}

/// **It goes on the face one looks at**: the floor and each of four walls, each
/// its own block; one of the three is spent, one walks through it, and dug it is
/// back in the hand. Under a ceiling, in water and against another torch the
/// click does nothing and spends nothing; nor does it put another block where a
/// torch stands.
#[test]
fn a_torch_goes_on_the_face_one_looks_at() {
    for (face, _) in TORCH_FACES {
        let mut rig = Rig::looking_at(face);
        rig.s.apply_as(rig.who, Action::Place);
        let at = before(face);
        assert_eq!(rig.at(at), rig.torch(face), "on {face:?}");
        assert_eq!(rig.held(), 2, "one is spent, on {face:?}");
        let [x, y, z] = at;
        let solid = rig.s.world.is_solid_at(x, y, z, rig.s.terrain());
        assert!(!solid, "one walks through it, on {face:?}");
        // The torch is what one looks at now.
        rig.s.apply_as(rig.who, Action::Place);
        assert_eq!(rig.held(), 2, "against a torch, on {face:?}");
        // Dug, it is the item again, whichever of the five it was.
        assert_eq!(rig.s.break_looked_at_as(rig.who), Some(at));
        let after = (rig.at(at), rig.held());
        assert_eq!(after, (BlockId::AIR, 3), "dug, on {face:?}");
        rig.s.apply_as(rig.who, Action::Place);

        // And past it at the block that holds it, with a stone in the hand,
        // which would go where the torch is.
        let aside = match face {
            Face::PosX | Face::NegX => [0, 0, 1],
            _ => [1, 0, 0],
        };
        let aside = aside.map(|v| Fixed::from_raw(v * cubara_voxel::fixed::ONE * 7 / 20));
        let eye = &mut rig.s.sim.player_mut(rig.who).pos;
        *eye += FixedVec3::new(aside[0], aside[1], aside[2]);
        rig.hold("cubara:cobble");
        rig.s.apply_as(rig.who, Action::Place);
        assert_eq!(rig.at(at), rig.torch(face), "a stone over it, on {face:?}");
        assert_eq!(rig.held(), 3, "and the stone is not spent, on {face:?}");
        rig.put(at, "");
        rig.s.apply_as(rig.who, Action::Place);
        assert_eq!(rig.held(), 2, "it was the torch that kept it out");
    }

    let mut rig = Rig::looking_at(Face::NegY);
    rig.s.apply_as(rig.who, Action::Place);
    assert_eq!(rig.at(before(Face::NegY)), BlockId::AIR, "under a ceiling");
    assert_eq!(rig.held(), 3, "under a ceiling");

    let mut rig = Rig::looking_at(Face::PosX);
    rig.put(before(Face::PosX), "cubara:water");
    rig.s.apply_as(rig.who, Action::Place);
    let water = rig.blocks().id_of("cubara:water").unwrap();
    assert_eq!(rig.at(before(Face::PosX)), water, "in water");
    assert_eq!(rig.held(), 3, "in water");
}

/// **It comes off as an item when its block goes**, on the floor and on each
/// wall, and only then: not when that block becomes another solid one (a furnace
/// that is lit), nor when any other block beside the torch goes.
#[test]
fn a_torch_comes_off_when_its_block_goes() {
    for (face, _) in TORCH_FACES {
        let mut rig = Rig::looking_at(face);
        let (at, torch) = (before(face), rig.torch(face));
        let sides = TORCH_FACES.map(|(side, _)| side);
        let around = sides.into_iter().chain([Face::NegY]).map(|side| {
            let out = side.normal();
            std::array::from_fn(|k| at[k] + out[k] as i32)
        });
        let around: Vec<[i32; 3]> = around.filter(|&p| p != HOLDER).collect();
        assert_eq!(around.len(), 5);
        for &p in &around {
            rig.put(p, "cubara:stone");
        }
        rig.s.set_block(at, torch);
        for &p in &around {
            rig.put(p, "");
        }
        rig.put(HOLDER, "cubara:cobble");
        assert_eq!(rig.at(at), torch, "it stays, on {face:?}");
        assert_eq!(rig.lying(), 0, "it stays, on {face:?}");

        rig.put(HOLDER, "");
        assert_eq!(rig.at(at), BlockId::AIR, "it came off, on {face:?}");
        assert_eq!(rig.lying(), 1, "as an item, on {face:?}");
    }

    // All five of one block, dug at once.
    let mut rig = Rig::looking_at(Face::PosY);
    for (face, _) in TORCH_FACES {
        rig.s.set_block(before(face), rig.torch(face));
    }
    rig.put(HOLDER, "");
    assert_eq!(rig.lying(), 5, "each side of it");
}

/// **What it is made of**: one coal or one charcoal over one stick gives four,
/// and not the other way up; charcoal is a log from the furnace, and burns as
/// long as coal.
#[test]
fn four_torches_from_coal_or_from_charcoal() {
    let rig = Rig::looking_at(Face::PosY);
    let (items, recipes) = (rig.s.items.as_ref(), rig.s.recipes.as_ref());
    let (items, recipes) = (items.expect("items"), recipes.expect("recipes"));
    let [coal, charcoal, stick, torch] =
        ["coal", "charcoal", "stick", "torch"].map(|name| rig.item(&format!("cubara:{name}")));
    let made = |top: ItemId, bottom: ItemId| {
        // In the bag's own grid, two by two.
        let recipe = recipes.find(&[Some(top), None, Some(bottom), None], 2);
        recipe.map(|r| (r.output.item, r.output.count))
    };
    for lump in [coal, charcoal] {
        assert_eq!(made(lump, stick), Some((torch, 4)));
        assert_eq!(made(stick, lump), None, "the stick on top");
    }
    let smelting = rig.s.smelting.as_ref().expect("smelting");
    let log = rig.item("cubara:oak_log");
    let burnt = smelting.for_input(Station::Furnace, log).expect("a recipe");
    assert_eq!((burnt.output, burnt.count), (charcoal, 1));
    assert!(items.burn_ticks(coal).is_some());
    assert_eq!(items.burn_ticks(charcoal), items.burn_ticks(coal));
}
