//! The chest (`docs/ORES_AND_TOOLS.md` section 13, step 3): what a click does,
//! who may click, and what breaking one does with what is in it.

use cubara_server::{Action, Server};
use cubara_sim::Player;
use cubara_sim::PlayerId;
use cubara_voxel::{Angle, ItemId, ItemStack, ItemState};
use cubara_world::{ChestStack, CHEST_PLACES};

/// A world with assets, its player, and an empty chest two blocks away (in
/// reach).
fn fixture() -> (Server, PlayerId, [i32; 3]) {
    let mut s = Server::new();
    s.open(std::path::Path::new("cubara-nonexistent-chest-fixture"));
    let who = s.local.expect("a local client");
    let p = s.sim.player(who).pos;
    let at = [p.x.floor_block() + 2, p.y.floor_block(), p.z.floor_block()];
    s.add_chest(at);
    (s, who, at)
}

fn item(s: &Server, name: &str) -> ItemId {
    s.items
        .as_ref()
        .expect("assets loaded")
        .id_of(name)
        .unwrap_or_else(|| panic!("no item {name}"))
}

fn click(s: &mut Server, who: PlayerId, at: [i32; 3], slot: u8, right: bool) {
    s.apply_as(
        who,
        Action::ClickChest {
            pos: at,
            slot,
            right,
        },
    );
}

fn held(s: &Server, who: PlayerId) -> Option<ItemStack> {
    s.sim.player(who).crafting.held()
}

fn put(s: &mut Server, at: [i32; 3], slot: usize, stack: ChestStack) {
    cubara_world::World::chest_at_mut(std::sync::Arc::make_mut(&mut s.world), at)
        .expect("a chest")
        .places[slot] = Some(stack);
}

fn stack(item: ItemId, count: u8) -> ChestStack {
    ChestStack {
        item,
        count,
        wear: None,
    }
}

/// Everything of the chest's places, as (place, item, count).
fn contents(s: &Server, at: [i32; 3]) -> Vec<(usize, ItemId, u8)> {
    s.world
        .chest_at(at)
        .expect("a chest")
        .stacks()
        .map(|(i, p)| (i, p.item, p.count))
        .collect()
}

/// Two players click one place in the same tick: one gets the stack and the
/// other gets nothing. The mistake: the place read before it is emptied, or
/// emptied after the second read, so both hold the stack.
#[test]
fn two_players_never_double_a_stack() {
    let (mut s, a, at) = fixture();
    let p = s.sim.player(a).pos;
    let b = s.sim.join(Player::new(p, Angle::ZERO, Angle::ZERO));
    s.open_view(b);
    let plank = item(&s, "cubara:plank");
    put(&mut s, at, 4, stack(plank, 64));

    click(&mut s, a, at, 4, false);
    click(&mut s, b, at, 4, false);
    s.tick_world();

    let (ha, hb) = (held(&s, a), held(&s, b));
    let total: u32 = [ha, hb].iter().flatten().map(|h| h.count() as u32).sum();
    assert_eq!(
        total, 64,
        "{ha:?} and {hb:?}: the stack was doubled or lost"
    );
    assert!(ha.is_some() != hb.is_some(), "one player has it, not both");
    assert!(contents(&s, at).is_empty(), "the place is empty");
}

/// A chest far from the player is not theirs to click, whether to empty it or
/// to fill it. The mistake: the new action skips `within_reach`.
#[test]
fn a_click_from_afar_is_refused() {
    let (mut s, who, _near) = fixture();
    let p = s.sim.player(who).pos;
    let far = [
        p.x.floor_block() + 100,
        p.y.floor_block(),
        p.z.floor_block(),
    ];
    s.add_chest(far);
    let plank = item(&s, "cubara:plank");
    put(&mut s, far, 0, stack(plank, 12));

    click(&mut s, who, far, 0, false);
    assert!(held(&s, who).is_none(), "took from a chest 100 blocks away");
    assert_eq!(contents(&s, far), vec![(0, plank, 12)]);

    let stone = item(&s, "cubara:stone");
    let stack_in_hand = s.items.as_ref().unwrap().new_stack(stone, 5).unwrap();
    s.sim.player_mut(who).crafting.set_held(Some(stack_in_hand));
    click(&mut s, who, far, 1, false);
    assert_eq!(
        held(&s, who).map(|h| h.count()),
        Some(5),
        "put into a far chest"
    );
    assert_eq!(contents(&s, far), vec![(0, plank, 12)]);

    // A place that does not exist is ignored, not wrapped round.
    let (mut s2, who2, at2) = fixture();
    let plank = item(&s2, "cubara:plank");
    put(&mut s2, at2, 0, stack(plank, 3));
    click(&mut s2, who2, at2, CHEST_PLACES as u8, false);
    click(&mut s2, who2, at2, 255, false);
    assert!(held(&s2, who2).is_none());
    assert_eq!(contents(&s2, at2), vec![(0, plank, 3)]);
}

/// A broken chest puts what is in it on the floor, every stack once, and a
/// worn tool as worn. The mistake: contents lost (no spill), or spilled twice
/// (the entity left in the world, or spilled and then dropped as the block).
#[test]
fn breaking_a_chest_spills_it_once() {
    let (mut s, who, at) = fixture();
    let plank = item(&s, "cubara:plank");
    let pick = item(&s, "cubara:stone_pick");
    put(&mut s, at, 0, stack(plank, 64));
    put(
        &mut s,
        at,
        13,
        ChestStack {
            item: pick,
            count: 1,
            wear: Some(3),
        },
    );
    put(&mut s, at, 26, stack(plank, 2));

    let floor = |s: &Server| -> Vec<(ItemId, u8, ItemState)> {
        let mut v: Vec<_> = s
            .sim
            .entities
            .sorted()
            .into_iter()
            .map(|(_, d)| (d.stack.item(), d.stack.count(), d.stack.state()))
            .collect();
        v.sort_by_key(|(i, c, _)| (i.0, *c));
        v
    };
    assert!(floor(&s).is_empty());

    s.break_at_as(who, at);
    let spilled = floor(&s);
    let planks: u32 = spilled
        .iter()
        .filter(|(i, ..)| *i == plank)
        .map(|(_, c, _)| *c as u32)
        .sum();
    assert_eq!(planks, 66, "{spilled:?}");
    assert_eq!(
        spilled
            .iter()
            .filter(|(i, ..)| *i == pick)
            .map(|(_, _, st)| *st)
            .collect::<Vec<_>>(),
        vec![ItemState::Durability { remaining: 3 }],
        "the pick did not spill, or spilled new"
    );
    assert_eq!(spilled.len(), 3);
    assert!(s.world.chest_at(at).is_none(), "the chest is still there");

    // Once: a second break of the same place finds nothing more to spill.
    s.break_at_as(who, at);
    assert_eq!(floor(&s), spilled, "the same chest spilled twice");
}

/// The click rules are the bag's (`Crafting::exchange`): the half-stack click,
/// merging, and swapping.
#[test]
fn a_chest_click_follows_the_bags_rules() {
    let (mut s, who, at) = fixture();
    let plank = item(&s, "cubara:plank");
    let stone = item(&s, "cubara:stone");
    put(&mut s, at, 2, stack(plank, 5));

    // Right click on a stack with an empty hand takes half, rounded up.
    click(&mut s, who, at, 2, true);
    assert_eq!(held(&s, who).map(|h| h.count()), Some(3));
    assert_eq!(contents(&s, at), vec![(2, plank, 2)]);
    // Left click with the same thing merges it back.
    click(&mut s, who, at, 2, false);
    assert!(held(&s, who).is_none());
    assert_eq!(contents(&s, at), vec![(2, plank, 5)]);
    // A different thing swaps.
    let stones = s.items.as_ref().unwrap().new_stack(stone, 9).unwrap();
    s.sim.player_mut(who).crafting.set_held(Some(stones));
    click(&mut s, who, at, 2, false);
    assert_eq!(
        held(&s, who).map(|h| (h.item(), h.count())),
        Some((plank, 5))
    );
    assert_eq!(contents(&s, at), vec![(2, stone, 9)]);
    // Right click with a held stack puts down exactly one, in an empty place.
    click(&mut s, who, at, 7, true);
    assert_eq!(contents(&s, at), vec![(2, stone, 9), (7, plank, 1)]);
    assert_eq!(held(&s, who).map(|h| h.count()), Some(4));
}
