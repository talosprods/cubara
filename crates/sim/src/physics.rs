//! Walking physics: gravity, jump, and collision (`docs/PHASE1_ARCHITECTURE.md`
//! §10, issue #53).
//!
//! An axis-aligned box swept against solid voxels and resolved **axis by axis
//! in a fixed Y, X, Z order**, so the result never depends on iteration or
//! scheduling (`ARCHITECTURE.md` Rule 1). Swept, not discrete: each axis's
//! move walks every integer voxel layer the box's leading face crosses and
//! stops at the first solid one, so it can't tunnel through a thin wall or
//! floor at any velocity -- a "move then push out" test would tunnel exactly
//! there.
//!
//! `is_solid` is a closure, not a `cubara_world::World` reference, mirroring
//! `cubara_world::raycast`'s own convention -- it's what lets this module's
//! tests build a trivial synthetic floor instead of a real generated world.
//! `is_water` is the same, for the same reason (issue #343).
//!
//! # In water (block 3.1e, issue #343: the owner's answer, option (c))
//!
//! A player whose box overlaps a water cell is **in water**, and for that
//! tick: gravity is a quarter, sinking is capped at 2 blocks/s, horizontal
//! speed is halved, and holding jump rises at 2 blocks/s. A fall that ends in
//! water at least 2 blocks deep does no damage. A player whose eye's cell is
//! water is **under water**, which is what breath runs down on
//! ([`eye_under_water`], `Player::tick_breath`). All of it runs inside
//! [`step`], so the server's tick and a client's prediction -- both
//! `Sim::tick` -- cannot disagree about any of it.
//!
//! **Climbing out.** A swimmer who pushes against a solid block is lifted onto
//! the bank, when the bank is at most [`CLIMB_BANK`] = 1 block over the water's
//! surface and the space over it is free. In this engine's terms: the water's
//! surface is the top of the swimmer's feet's block when that is the top block
//! of its water column (so the feet are less than a block under it). If the
//! horizontal move is blocked, the box is lifted to stand exactly one block
//! over that surface and the same move is made again; the lift stands only if
//! it, and the move after it, are blocked by nothing. So a bank whose top is a
//! block over the surface is climbed, a bank two blocks over is a wall, and
//! so is a one-block bank with a block on top of it (the box needs the room).
//! A swimmer more than a block under the surface has to rise first. Walking on
//! land never steps up: only water lifts.

use glam::Vec3;

use cubara_voxel::fixed::ONE;
use cubara_voxel::{Fixed, FixedVec3};

use crate::input::InputFrame;
use crate::player::Player;

// Every distance below is [`Fixed`] -- an integer count of 1/65536ths of a
// block. Written as exact rationals of `ONE` rather than as `from_f32`, so the
// value in the binary is the value in the comment and does not depend on how a
// literal was rounded.
//
// Velocities are sub-units **per second**; a tick's displacement is
// `velocity / TICKS_PER_SECOND`, an integer division that rounds the same way
// in both directions (see `Fixed::div_floor`).

/// Half the player's horizontal footprint, blocks (full width 0.6).
pub const HALF_WIDTH: Fixed = Fixed::from_raw(3 * ONE / 10);
/// Collision-box height, feet to head, blocks.
pub const HEIGHT: Fixed = Fixed::from_raw(18 * ONE / 10);
/// How far above the feet [`Player::pos`] (the eye) sits -- the box is
/// derived from `pos` by subtracting this, so `pos` keeps meaning "the
/// camera" in both movement modes.
///
/// **The round trip is now exact**, which is why [`EPS`] is gone: subtracting
/// and re-adding an integer returns the number you started with, so a box
/// resting on a boundary arrives on the boundary rather than a few ULPs below
/// it.
pub const EYE_HEIGHT: Fixed = Fixed::from_raw(162 * ONE / 100);
/// Ticks per second -- what a per-second velocity is divided by.
const TICKS_PER_SECOND: i64 = 60;
/// Downward acceleration, in sub-units per second **added per tick**:
/// 32 blocks/second² over one tick.
const GRAVITY_PER_TICK: Fixed = Fixed::from_raw(32 * ONE / TICKS_PER_SECOND);
/// Upward speed a jump starts at, blocks/second -- a little over one block
/// of height against gravity.
const JUMP_SPEED: Fixed = Fixed::from_raw(9 * ONE);
/// Horizontal walking speed, blocks/second.
const WALK_SPEED: Fixed = Fixed::from_raw(5 * ONE);

// In water (issue #343). The four numbers are the owner's, by his answer
// "(c)": a quarter, 2 blocks/s down, a half, 2 blocks/s up. Each is written
// from the constant it is a part of, so retuning walking retunes wading.

/// Downward acceleration in water, per tick: a quarter of
/// [`GRAVITY_PER_TICK`].
const WATER_GRAVITY_PER_TICK: Fixed = Fixed::from_raw(GRAVITY_PER_TICK.raw() / 4);
/// The fastest a player sinks in water, blocks/second.
const SINK_SPEED: Fixed = Fixed::from_raw(2 * ONE);
/// How fast holding jump rises in water, blocks/second.
const SWIM_UP_SPEED: Fixed = Fixed::from_raw(2 * ONE);
/// Horizontal speed in water, blocks/second: half of [`WALK_SPEED`].
const WADE_SPEED: Fixed = Fixed::from_raw(WALK_SPEED.raw() / 2);
/// How many blocks of water, one on the other, a fall must end in to do no
/// damage.
const DEEP_WATER: i32 = 2;
/// How far over the water's surface a bank's top may be for a swimmer to
/// climb out onto it, blocks. The swimmer is lifted to exactly this height.
const CLIMB_BANK: i32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Aabb {
    min: FixedVec3,
    max: FixedVec3,
}

impl Aabb {
    /// A box `half` wide and `half` tall in every direction, centred on
    /// `centre` -- what a dropped item is (§10.4).
    fn cube(centre: FixedVec3, half: Fixed) -> Self {
        let corner = FixedVec3::new(half, half, half);
        Self {
            min: centre - corner,
            max: centre + corner,
        }
    }

    fn centre(&self) -> FixedVec3 {
        FixedVec3::new(
            (self.min.x + self.max.x).div_floor(2),
            (self.min.y + self.max.y).div_floor(2),
            (self.min.z + self.max.z).div_floor(2),
        )
    }

    fn from_feet(feet: FixedVec3) -> Self {
        Self {
            min: FixedVec3::new(feet.x - HALF_WIDTH, feet.y, feet.z - HALF_WIDTH),
            max: FixedVec3::new(feet.x + HALF_WIDTH, feet.y + HEIGHT, feet.z + HALF_WIDTH),
        }
    }

    fn feet(&self) -> FixedVec3 {
        FixedVec3::new(
            (self.min.x + self.max.x).div_floor(2),
            self.min.y,
            (self.min.z + self.max.z).div_floor(2),
        )
    }

    fn translated(&self, delta: FixedVec3) -> Self {
        Self {
            min: self.min + delta,
            max: self.max + delta,
        }
    }

    /// The cells this box occupies, as `(lowest, highest)` per axis: the
    /// half-open span `[min, max)` [`move_axis`] sweeps with (see its
    /// comment), so a box flush against a face is not in the cell beyond it.
    fn cells(&self) -> [(i32, i32); 3] {
        let last = |f: Fixed| (f - Fixed::from_raw(1)).floor_block();
        [0, 1, 2].map(|axis| (self.min[axis].floor_block(), last(self.max[axis])))
    }

    /// Whether any cell this box occupies is one `is` says yes to.
    fn overlaps(&self, is: &impl Fn(i32, i32, i32) -> bool) -> bool {
        let [x, y, z] = self.cells();
        (x.0..=x.1).any(|x| (y.0..=y.1).any(|y| (z.0..=z.1).any(|z| is(x, y, z))))
    }
}

/// Whether `player` is **in water**: its box overlaps a water cell (issue
/// #343 decision 1). What [`step`] asks at the start of a tick.
fn in_water(aabb: &Aabb, is_water: &impl Fn(i32, i32, i32) -> bool) -> bool {
    aabb.overlaps(is_water)
}

/// Whether the water `aabb` stands in is deep enough to end a fall
/// ([`DEEP_WATER`] blocks): in the column under the middle of the feet, a
/// water cell the box occupies with water on or under it. A box that came
/// down in a puddle, or with only an edge over the water, has not landed in
/// deep water.
fn in_deep_water(aabb: &Aabb, is_water: &impl Fn(i32, i32, i32) -> bool) -> bool {
    let feet = aabb.feet();
    let (x, z) = (feet.x.floor_block(), feet.z.floor_block());
    let [_, (y_lo, y_hi), _] = aabb.cells();
    (y_lo..=y_hi).any(|y| {
        is_water(x, y, z) && {
            // The water this cell is part of: counted up from it, then down,
            // and no further than the answer needs.
            let up = (1..DEEP_WATER)
                .take_while(|d| is_water(x, y + d, z))
                .count() as i32;
            let down = (1..DEEP_WATER - up)
                .take_while(|d| is_water(x, y - d, z))
                .count() as i32;
            1 + up + down >= DEEP_WATER
        }
    })
}

/// Whether `player` is **under water**: the cell its eye is in is water
/// (issue #343 decision 1). What breath runs down on.
pub(crate) fn eye_under_water(player: &Player, is_water: impl Fn(i32, i32, i32) -> bool) -> bool {
    let [x, y, z] = player.pos.floor_block();
    is_water(x, y, z)
}

/// Whether the player is holding jump: the vertical axis held up.
///
/// [`InputFrame::jump`] is a rising edge -- true for one tick -- so it cannot
/// say "held". The vertical axis is the held half of the same key, already in
/// every input frame and on the wire (it flies the Spectator camera up); in
/// water it swims up. A comparison against zero, never arithmetic: exact on
/// every machine.
fn holding_jump(input: &InputFrame) -> bool {
    input.move_axes[1] > 0.0
}

/// The block the swimmer's feet are in, if it is the top block of its water
/// column: the water's surface is then the top of that block, `y + 1`. `None`
/// when the feet are not in water or more than a block under the surface.
fn surface_at_feet(aabb: &Aabb, is_water: &impl Fn(i32, i32, i32) -> bool) -> Option<i32> {
    let feet = aabb.feet();
    let (x, y, z) = (
        feet.x.floor_block(),
        feet.y.floor_block(),
        feet.z.floor_block(),
    );
    (is_water(x, y, z) && !is_water(x, y + 1, z)).then_some(y + 1)
}

/// Where a swimmer pushed against a wall ends up, if the wall is a bank it
/// climbs out onto: `flat` (the box after the vertical move, before the
/// horizontal ones) lifted, no higher than it needs to be (to the surface's height, else
/// [`CLIMB_BANK`] block over it), then moved horizontally again. `None` when it does not
/// apply, or when the lifted box is blocked: by a ceiling, by a bank higher
/// than that, or by a block over the bank.
fn climb_out(
    flat: Aabb,
    swimming: bool,
    pushed_against_a_wall: bool,
    player: &Player,
    is_solid: &impl Fn(i32, i32, i32) -> bool,
    is_water: &impl Fn(i32, i32, i32) -> bool,
) -> Option<Aabb> {
    if !swimming || !pushed_against_a_wall {
        return None;
    }
    let surface = surface_at_feet(&flat, is_water)?;
    let per_tick = |v: Fixed| v.div_floor(TICKS_PER_SECOND);
    // The lowest lift that works: first onto the surface's own height (a bank
    // level with the water, which is then walked onto and not hopped), and
    // only if that is still blocked one block over it.
    (0..=CLIMB_BANK).find_map(|over| {
        let lift = Fixed::from_blocks(surface + over) - flat.feet().y;
        let (lifted, blocked, _) = move_axis(flat, 1, lift, is_solid);
        if blocked {
            return None;
        }
        let (lifted, x_blocked, _) = move_axis(lifted, 0, per_tick(player.velocity.x), is_solid);
        let (lifted, z_blocked, _) = move_axis(lifted, 2, per_tick(player.velocity.z), is_solid);
        (!x_blocked && !z_blocked).then_some(lifted)
    })
}

/// Advance one fixed tick of walking physics. Turns by `input.look_delta`
/// like every mode does, applies gravity and a jump impulse, then resolves
/// movement against `is_solid` in the fixed Y, X, Z order.
/// `dt` is gone: the tick length is a constant now, and the per-tick
/// displacement is `velocity / TICKS_PER_SECOND`. Taking a float `dt` would be
/// offering a knob that must never be turned -- a variable timestep is exactly
/// what Rule 1 forbids.
pub(crate) fn step(
    player: &mut Player,
    input: &InputFrame,
    is_solid: impl Fn(i32, i32, i32) -> bool,
    is_water: impl Fn(i32, i32, i32) -> bool,
) {
    player.apply_look(input);

    let feet = FixedVec3::new(player.pos.x, player.pos.y - EYE_HEIGHT, player.pos.z);
    let aabb = Aabb::from_feet(feet);
    // Judged once, on the box as the tick finds it: every rule below reads
    // the same answer.
    let swimming = in_water(&aabb, &is_water);

    if swimming {
        // Holding jump rises at a fixed speed; letting go sinks under a
        // quarter of gravity, no faster than `SINK_SPEED` -- which is also
        // what stops a fall the moment it reaches the water. There is no
        // jump off the bed: in water the key swims.
        if holding_jump(input) {
            player.velocity.y = SWIM_UP_SPEED;
        } else {
            player.velocity.y = (player.velocity.y - WATER_GRAVITY_PER_TICK).max(-SINK_SPEED);
        }
    } else {
        if input.jump && player.on_ground {
            player.velocity.y = JUMP_SPEED;
            player.on_ground = false;
        }
        player.velocity.y -= GRAVITY_PER_TICK;
    }

    // **The one float left on this path, and it is deliberate.**
    //
    // The walk direction comes from `yaw` through `sin`/`cos`, which are not
    // portable across platforms and standard libraries. Quantising the result
    // to `Fixed` does not make it portable -- two machines that disagreed
    // before quantising can disagree after.
    //
    // It is still a large improvement, and the distinction matters: what was
    // removed is *accumulation*. A float velocity integrated into a float
    // position drifts without bound, and two machines end up in different
    // places. Here a difference in `wish` can perturb one tick's velocity by a
    // sub-unit and no more -- it cannot compound, because the position it feeds
    // is exact.
    //
    // Angles are the remaining half of the migration, named in
    // `docs/RESEARCH_MULTIPLAYER.md` §3.5 rather than left to be discovered
    // when netcode arrives.
    let (forward, right) = player.horizontal_axes();
    let wish = forward * input.move_axes[2] + right * input.move_axes[0];
    let wish = if wish != Vec3::ZERO {
        wish.normalize()
    } else {
        wish
    };
    let speed = if swimming { WADE_SPEED } else { WALK_SPEED };
    let walk = |component: f32| Fixed::from_raw((component * speed.raw() as f32) as i64);
    player.velocity.x = walk(wish.x);
    player.velocity.z = walk(wish.z);

    // A tick's displacement from a per-second velocity.
    let per_tick = |v: Fixed| v.div_floor(TICKS_PER_SECOND);

    let before_y = aabb.feet().y;
    let (aabb, y_blocked, y_negative) = move_axis(aabb, 1, per_tick(player.velocity.y), &is_solid);
    player.on_ground = y_blocked && y_negative;
    if y_blocked {
        player.velocity.y = Fixed::ZERO;
    }

    // Fall damage is measured in **distance fallen**, not impact speed
    // (`docs/PHASE2_ARCHITECTURE.md` §13.3): distance is what a player can
    // judge before jumping, speed is a number they cannot see. Accumulate
    // while descending and airborne; spend it on landing.
    let dropped = before_y - aabb.feet().y;
    // A rise takes it back: bobbing in water one block deep is no fall.
    if !player.on_ground {
        player.fall_distance = (player.fall_distance + dropped).max(Fixed::ZERO);
    }
    // **No step-up.** Walking into a one-block rise stops you, and you jump
    // onto it. It used to lift the player automatically; the owner asked for
    // that off, because it reads as the game jumping for you.
    let flat = aabb;
    let (aabb, x_blocked, _) = move_axis(aabb, 0, per_tick(player.velocity.x), &is_solid);
    let (aabb, z_blocked, _) = move_axis(aabb, 2, per_tick(player.velocity.z), &is_solid);

    // Climbing out of the water onto a bank (see the module's doc): a swimmer
    // pushed against a wall is lifted, and the same horizontal move is tried
    // again from there. It holds only if the lifted move is blocked on no
    // axis, which is the block above the bank being free and the bank being
    // no higher than one block over the surface.
    let aabb = match climb_out(
        flat,
        swimming,
        x_blocked || z_blocked,
        player,
        &is_solid,
        &is_water,
    ) {
        Some(climbed) => {
            player.velocity.y = Fixed::ZERO;
            climbed
        }
        None => aabb,
    };

    let feet = aabb.feet();
    player.pos = FixedVec3::new(feet.x, feet.y + EYE_HEIGHT, feet.z);

    // A fall that ends in deep water ends there (issue #343): nothing is
    // banked for the bed under it, and sinking to that bed is no fall. Judged
    // on where the tick left the box, so a fall fast enough to reach the bed
    // in the tick it met the water is cancelled too. In water one block deep
    // nothing is cancelled: the fall goes on to the ground and hurts.
    // (Asked only while a fall is banked: a player who is not falling pays
    // for no query here.)
    if player.fall_distance > Fixed::ZERO && in_deep_water(&aabb, &is_water) {
        player.fall_distance = Fixed::ZERO;
    }

    // **Fall damage is applied last, after the position write above.**
    //
    // `take_damage` can kill, and dying respawns -- which sets `pos` and
    // `velocity`. Anything that writes `player.pos` afterwards silently undoes
    // that, leaving a dead player standing at full health exactly where they
    // fell. This was a real bug: applying the damage during the Y phase, which
    // reads naturally, put it *before* the write and the respawn never took
    // effect. `a_lethal_fall_actually_moves_the_player_to_spawn` pins it.
    if player.on_ground {
        let damage = Player::fall_damage_for(player.fall_distance);
        player.fall_distance = Fixed::ZERO;
        // Creative is invulnerable (owner's call, `ROADMAP.md`'s phase 3
        // note) -- fall damage is the only thing that currently hurts
        // (block 2.9b deferred hostiles/hunger to phase 3), so this is the
        // whole of it today.
        if !player.creative {
            player.take_damage(damage);
        }
    }
}

/// Half-extent of a dropped item's collision box. Small enough to rest in a
/// one-block hole, big enough not to tunnel through a floor at terminal
/// velocity within one tick.
pub(crate) const ITEM_HALF: Fixed = Fixed::from_raw(ONE / 8);

/// Advance one fixed tick of a dropped item (`PHASE2_ARCHITECTURE.md` §10.4).
///
/// **Reuses [`move_axis`]**, the same swept resolution the player walks with,
/// rather than integrating separately -- Rule 5. An item is simply a smaller
/// box with no input and no step-up.
///
/// Returns whether it came to rest on the ground, which is what stops a
/// resting item from accumulating downward velocity forever.
pub(crate) fn step_item(
    pos: &mut FixedVec3,
    velocity: &mut FixedVec3,
    is_solid: impl Fn(i32, i32, i32) -> bool,
) -> bool {
    let per_tick = |v: Fixed| v.div_floor(TICKS_PER_SECOND);
    velocity.y -= GRAVITY_PER_TICK;
    let aabb = Aabb::cube(*pos, ITEM_HALF);

    let (aabb, y_blocked, y_negative) = move_axis(aabb, 1, per_tick(velocity.y), &is_solid);
    let on_ground = y_blocked && y_negative;
    if y_blocked {
        velocity.y = Fixed::ZERO;
    }
    // Horizontal drift, so an item pushed out of a broken block does not stack
    // exactly on its neighbour. No step-up: items do not climb stairs.
    let aabb = move_axis(aabb, 0, per_tick(velocity.x), &is_solid).0;
    let aabb = move_axis(aabb, 2, per_tick(velocity.z), &is_solid).0;

    if on_ground {
        // Friction, so a dropped stack settles instead of sliding forever.
        velocity.x = Fixed::ZERO;
        velocity.z = Fixed::ZERO;
    }
    *pos = aabb.centre();
    on_ground
}

/// The two axis indices other than `axis` (0 = x, 1 = y, 2 = z).
fn other_axes(axis: usize) -> [usize; 2] {
    match axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    }
}

fn axis_delta(axis: usize, d: Fixed) -> FixedVec3 {
    let mut v = FixedVec3::ZERO;
    v[axis] = d;
    v
}

fn voxel_coord(axis: usize, layer: i32, other: [(usize, i32); 2]) -> [i32; 3] {
    let mut c = [0i32; 3];
    c[axis] = layer;
    c[other[0].0] = other[0].1;
    c[other[1].0] = other[1].1;
    c
}

/// Sweep `aabb` by `delta` along `axis`, stopping at the first solid voxel
/// its leading face would enter. Returns the AABB after the allowed
/// (possibly clipped) displacement, whether it was clipped by a collision,
/// and whether `delta` was negative (so the caller can tell "hit a floor"
/// from "hit a ceiling").
fn move_axis(
    aabb: Aabb,
    axis: usize,
    delta: Fixed,
    is_solid: &impl Fn(i32, i32, i32) -> bool,
) -> (Aabb, bool, bool) {
    if delta == Fixed::ZERO {
        return (aabb, false, false);
    }
    let negative = delta < Fixed::ZERO;
    let [u, v] = other_axes(axis);
    // **The epsilon is gone, and so is the reason for it.**
    //
    // It existed because the bounds came from a `pos <-> feet` round trip
    // through `EYE_HEIGHT` in `f32`, so a box resting exactly on an integer
    // boundary could arrive a few ULPs below it and `floor()` would read solid
    // ground as open air. In integers that round trip is exact: subtract a
    // number and add it back and you have the number you started with.
    //
    // What is left is the honest rule, which the epsilon was approximating: the
    // box occupies the half-open span `[min, max)`, so the last cell it touches
    // is the one containing `max` minus one sub-unit. A box flush against a
    // face does not occupy the cell beyond it.
    let last = |f: Fixed| (f - Fixed::from_raw(1)).floor_block();
    let u_lo = aabb.min[u].floor_block();
    let u_hi = last(aabb.max[u]);
    let v_lo = aabb.min[v].floor_block();
    let v_hi = last(aabb.max[v]);

    let leading = if negative {
        aabb.min[axis]
    } else {
        aabb.max[axis]
    };
    let target = leading + delta;
    let (start_layer, end_layer, step) = if negative {
        // Moving down/left: the first cell that can stop us is the one *below*
        // the leading edge, which for an edge exactly on a boundary is one
        // lower -- `ceil - 1` says both cases at once.
        (leading.ceil_block() - 1, target.ceil_block() - 1, -1)
    } else {
        (leading.floor_block(), target.floor_block(), 1)
    };

    let mut layer = start_layer;
    while (step == 1 && layer <= end_layer) || (step == -1 && layer >= end_layer) {
        for a in u_lo..=u_hi {
            for b in v_lo..=v_hi {
                let coord = voxel_coord(axis, layer, [(u, a), (v, b)]);
                if is_solid(coord[0], coord[1], coord[2]) {
                    let contact = Fixed::from_blocks(if negative { layer + 1 } else { layer });
                    return (
                        aabb.translated(axis_delta(axis, contact - leading)),
                        true,
                        negative,
                    );
                }
            }
        }
        layer += step;
    }
    (aabb.translated(axis_delta(axis, delta)), false, negative)
}

/// Whether `player`'s collision box (derived from `pos` the same way
/// [`step`] does) overlaps any solid voxel -- the invariant every test in
/// this module and [`crate`]'s own tests check after each tick. `pub(crate)`
/// and test-only: shared with `crate::tests` so the 10,000-tick walk test
/// (issue #53's "Done when") doesn't duplicate this box math against a real
/// `World`.
#[cfg(test)]
pub(crate) fn player_intersects_solid(
    player: &Player,
    is_solid: &impl Fn(i32, i32, i32) -> bool,
) -> bool {
    let feet = FixedVec3::new(player.pos.x, player.pos.y - EYE_HEIGHT, player.pos.z);
    // The same half-open span `move_axis` uses (`Aabb::cells`).
    Aabb::from_feet(feet).overlaps(is_solid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubara_voxel::Angle;

    /// A flat floor: solid at and below `y = 0`, air above.
    fn flat_floor(x: i32, y: i32, _z: i32) -> bool {
        let _ = x;
        y <= 0
    }

    /// The same flat floor as [`flat_floor`] (solid at `y <= 0`, resting
    /// height `y = 1`), plus a single one-block-high ledge starting at
    /// `z <= -2` -- positioned along −Z, the default yaw-0 forward
    /// direction, so a test can walk into it with no input but `move_axes`.
    fn floor_with_one_block_step(x: i32, y: i32, z: i32) -> bool {
        let _ = x;
        y <= 0 || (z <= -2 && y == 1)
    }

    fn no_input() -> InputFrame {
        InputFrame::default()
    }

    /// A world with no water in it: what every test of walking is in.
    fn dry(_x: i32, _y: i32, _z: i32) -> bool {
        false
    }

    fn aabb_overlaps(player: &Player, is_solid: &impl Fn(i32, i32, i32) -> bool) -> bool {
        player_intersects_solid(player, is_solid)
    }

    #[test]
    fn gravity_pulls_a_falling_player_down() {
        let mut player = Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 50.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        );
        step(&mut player, &no_input(), flat_floor, dry);
        assert!(player.velocity.y < Fixed::ZERO);
        assert!(player.pos.y < Fixed::from_blocks(50));
    }

    #[test]
    fn a_player_falling_onto_a_floor_comes_to_rest_on_ground() {
        let mut player = Player::new(
            cubara_voxel::FixedVec3::from_f32([0.5, 10.0, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        );
        for _ in 0..600 {
            step(&mut player, &no_input(), flat_floor, dry);
            assert!(
                !aabb_overlaps(&player, &flat_floor),
                "tunnelled into the floor"
            );
        }
        assert!(player.on_ground);
        assert_eq!(player.velocity.y, Fixed::ZERO);
    }

    #[test]
    fn never_tunnels_through_the_floor_across_a_spread_of_velocities() {
        // Fifteen blocks up, not thirty. The subject here is the **sweep** --
        // that a fast-moving box never passes through the floor -- and speed is
        // what varies. Height only has to leave room to accelerate.
        //
        // Thirty was fine until block 2.9a made falling hurt: a 30-block drop
        // deals 26 damage against 20 health, so the player died on landing and
        // respawned back at the drop point, which is where `Player::new` put
        // their spawn. The test then looped forever without ever landing. That
        // was the test correctly objecting to something real -- see
        // `the_game_does_not_start_by_killing_the_player` -- but it is not what
        // *this* test is about.
        for speed in [1.0_f32, 10.0, 32.0, 60.0, 100.0, 250.0] {
            let mut player = Player::new(
                cubara_voxel::FixedVec3::from_f32([0.5, 15.0, 0.5]),
                Angle::ZERO,
                Angle::ZERO,
            );
            player.velocity.y = Fixed::from_f32(-speed);
            for _ in 0..600 {
                step(&mut player, &no_input(), flat_floor, dry);
                assert!(
                    !aabb_overlaps(&player, &flat_floor),
                    "tunnelled through the floor at {speed} blocks/s"
                );
                if player.on_ground {
                    break;
                }
            }
            assert!(player.on_ground, "never landed at {speed} blocks/s");
        }
    }

    #[test]
    fn jump_only_launches_from_the_ground() {
        let mut player = Player::new(
            FixedVec3::new(
                Fixed::from_raw(ONE / 2),
                Fixed::ONE + EYE_HEIGHT,
                Fixed::from_raw(ONE / 2),
            ),
            Angle::ZERO,
            Angle::ZERO,
        );
        // Settle onto the floor first.
        for _ in 0..60 {
            step(&mut player, &no_input(), flat_floor, dry);
        }
        assert!(player.on_ground);

        let jump = InputFrame {
            jump: true,
            ..InputFrame::default()
        };
        step(&mut player, &jump, flat_floor, dry);
        assert!(
            player.velocity.y > Fixed::ZERO,
            "jump applies an upward impulse from the ground"
        );
        assert!(!player.on_ground);

        // Airborne now -- a second jump edge this tick does nothing further.
        let v_after_first = player.velocity.y;
        step(&mut player, &jump, flat_floor, dry);
        assert!(
            player.velocity.y < v_after_first,
            "no double-jump: gravity alone should reduce velocity, not another impulse"
        );
    }

    #[test]
    fn walking_forward_moves_horizontally_at_walk_speed() {
        let mut player = Player::new(
            FixedVec3::new(
                Fixed::from_raw(ONE / 2),
                Fixed::ONE + EYE_HEIGHT,
                Fixed::from_raw(ONE / 2),
            ),
            Angle::ZERO,
            Angle::ZERO,
        );
        for _ in 0..60 {
            step(&mut player, &no_input(), flat_floor, dry);
        }
        let z_before = player.pos.z;
        let forward = InputFrame {
            move_axes: [0.0, 0.0, 1.0],
            ..InputFrame::default()
        };
        for _ in 0..60 {
            step(&mut player, &forward, flat_floor, dry);
        }
        // Yaw 0 looks toward −Z (matching `Player::look_dir`).
        assert!(player.pos.z < z_before, "moved toward −Z");
        assert!(
            (z_before - player.pos.z - WALK_SPEED).abs() < Fixed::from_raw(ONE / 10),
            "about one second at WALK_SPEED"
        );
    }

    #[test]
    fn walking_into_a_one_block_ledge_stops_and_a_jump_climbs_it() {
        // Yaw 0 faces −Z (`Player::look_dir`); the ledge sits at z <= −2,
        // so walking forward with no turn walks straight into it.
        let mut player = Player::new(
            FixedVec3::new(
                Fixed::from_raw(ONE / 2),
                Fixed::ONE + EYE_HEIGHT,
                Fixed::from_raw(ONE / 2),
            ),
            Angle::ZERO,
            Angle::ZERO,
        );
        for _ in 0..60 {
            step(&mut player, &no_input(), floor_with_one_block_step, dry);
        }
        assert!(player.on_ground);

        let forward = InputFrame {
            move_axes: [0.0, 0.0, 1.0],
            ..InputFrame::default()
        };
        for _ in 0..180 {
            step(&mut player, &forward, floor_with_one_block_step, dry);
            assert!(
                !aabb_overlaps(&player, &floor_with_one_block_step),
                "tunnelled into the step"
            );
        }
        // No autojump: stopped at the foot of the ledge, still on the floor.
        assert!(
            player.pos.z > Fixed::from_f32(-2.0),
            "walked onto the ledge without jumping: z = {:?}",
            player.pos.z
        );
        assert_eq!(player.pos.y, Fixed::ONE + EYE_HEIGHT, "was lifted");
        assert!(player.on_ground);

        // Jumping while pushing forward gets up there.
        let jump_forward = InputFrame {
            jump: true,
            ..forward
        };
        step(&mut player, &jump_forward, floor_with_one_block_step, dry);
        for _ in 0..120 {
            step(&mut player, &forward, floor_with_one_block_step, dry);
        }
        assert!(
            player.pos.z < Fixed::from_f32(-2.5),
            "a jump did not climb the ledge: z = {:?}",
            player.pos.z
        );
        assert_eq!(player.pos.y, Fixed::from_blocks(2) + EYE_HEIGHT);
        assert!(player.on_ground);
    }

    #[test]
    fn spectator_flight_ignores_collision() {
        // Not `step`'s job to test the camera's own movement (that's
        // `player::tests`) -- this pins that Spectator is genuinely a
        // separate path with no collision: the camera flies through the
        // floor that the walking body stands on.
        let mut cam = crate::SpectatorState::at(
            cubara_voxel::FixedVec3::from_f32([0.5, 0.5, 0.5]),
            Angle::ZERO,
            Angle::ZERO,
        );
        let down = InputFrame {
            move_axes: [0.0, -1.0, 0.0],
            ..InputFrame::default()
        };
        cam.fly(&down, 1.0);
        assert!(
            cam.pos.y < Fixed::from_blocks(-5),
            "the spectator camera did not fly through the floor"
        );
    }
}

/// Block 3.1e (issue #343): what water does to a player. Every rule the
/// owner's answer names has a test here that goes red with the rule taken
/// out (the PR's table).
#[cfg(test)]
mod water_tests {
    use super::*;
    use crate::player::MAX_HEALTH;
    use cubara_voxel::Angle;

    /// Solid at and below `y = 0`: the bed of every pool here, its top at
    /// `y = 1`.
    fn bed(_x: i32, y: i32, _z: i32) -> bool {
        y <= 0
    }

    /// Water `depth` blocks deep over that bed, everywhere: cells `1..=depth`.
    fn pool(depth: i32) -> impl Fn(i32, i32, i32) -> bool {
        move |_x, y, _z| (1..=depth).contains(&y)
    }

    fn dry(_x: i32, _y: i32, _z: i32) -> bool {
        false
    }

    /// A player whose feet are at height `feet` over the middle of a cell.
    fn player_with_feet_at(feet: Fixed) -> Player {
        Player::new(
            FixedVec3::new(
                Fixed::from_raw(ONE / 2),
                feet + EYE_HEIGHT,
                Fixed::from_raw(ONE / 2),
            ),
            Angle::ZERO,
            Angle::ZERO,
        )
    }

    fn feet_of(player: &Player) -> Fixed {
        player.pos.y - EYE_HEIGHT
    }

    fn idle() -> InputFrame {
        InputFrame::default()
    }

    /// Jump held: the vertical axis, which is the held half of the key.
    fn jump_held() -> InputFrame {
        InputFrame {
            move_axes: [0.0, 1.0, 0.0],
            ..InputFrame::default()
        }
    }

    fn forward() -> InputFrame {
        InputFrame {
            move_axes: [0.0, 0.0, 1.0],
            ..InputFrame::default()
        }
    }

    /// A speed in blocks/second as one tick's distance, to within the one
    /// sub-unit `div_floor` rounds by.
    fn is_per_tick(distance: Fixed, speed: Fixed) -> bool {
        (distance.raw() - speed.raw() / TICKS_PER_SECOND).abs() <= 1
    }

    /// A pool 3 deep (cells `1..=3`, surface at `y = 4`) for `z >= 0`, and
    /// for `z < 0` a bank of solid cells up to and including `y = top`.
    fn bank(top: i32) -> impl Fn(i32, i32, i32) -> bool {
        move |_x, y, z| y <= 0 || (z < 0 && y <= top)
    }

    fn pool_by_the_bank(_x: i32, y: i32, z: i32) -> bool {
        z >= 0 && (1..=3).contains(&y)
    }

    /// Ten ticks of pushing forward (towards the bank) from the top of the
    /// water, the feet half a block under its surface.
    fn push_against(top: i32, input: InputFrame) -> Player {
        let mut player = player_with_feet_at(Fixed::from_raw(7 * ONE / 2));
        let solid = bank(top);
        for _ in 0..10 {
            step(&mut player, &input, &solid, pool_by_the_bank);
        }
        player
    }

    /// **A bank one block over the surface is climbed**: the swimmer ends
    /// standing on it, its top at `y = 5`, in the bank's column.
    #[test]
    fn a_swimmer_climbs_out_onto_a_bank_one_block_over_the_water() {
        let player = push_against(4, forward());
        assert_eq!(feet_of(&player), Fixed::from_blocks(5), "not on the bank");
        assert!(player.pos.z < Fixed::ZERO, "still in the water's column");
        assert!(player.on_ground);
    }

    /// **A bank level with the water is walked onto, not hopped**: on no tick
    /// do the feet come more than a hair above its top (`y = 4`).
    #[test]
    fn a_swimmer_pushed_against_a_level_bank_is_not_lifted_over_it() {
        let mut player = player_with_feet_at(Fixed::from_raw(7 * ONE / 2));
        let solid = bank(3);
        let hair = Fixed::from_raw(ONE / 100);
        for tick in 0..40 {
            step(&mut player, &forward(), &solid, pool_by_the_bank);
            assert!(
                feet_of(&player) <= Fixed::from_blocks(4) + hair,
                "tick {tick}: feet at {:?}, over a bank topped at 4",
                feet_of(&player)
            );
        }
        assert!(player.pos.z < Fixed::ZERO, "never got onto the bank");
    }

    /// **A bank two blocks over it stays a wall**.
    #[test]
    fn a_bank_two_blocks_over_the_water_is_a_wall() {
        let player = push_against(5, forward());
        assert!(player.pos.z >= Fixed::ZERO, "went through the wall");
        assert!(feet_of(&player) < Fixed::from_blocks(5), "was lifted");
    }

    /// The room above the bank is needed: a block on it makes it a wall.
    #[test]
    fn a_block_over_the_bank_stops_the_climb() {
        let mut player = player_with_feet_at(Fixed::from_raw(7 * ONE / 2));
        let solid = |x: i32, y: i32, z: i32| bank(4)(x, y, z) || (z < 0 && y == 6);
        for _ in 0..10 {
            step(&mut player, &forward(), solid, pool_by_the_bank);
        }
        assert!(player.pos.z >= Fixed::ZERO);
    }

    /// Only water lifts: on dry land the same bank is a wall (there is no
    /// step-up there; the owner switched it off).
    #[test]
    fn on_land_a_one_block_rise_is_still_a_wall() {
        let mut player = player_with_feet_at(Fixed::from_blocks(4));
        let solid = bank(4);
        for _ in 0..30 {
            step(&mut player, &forward(), &solid, dry);
        }
        assert!(player.pos.z >= Fixed::ZERO);
    }

    /// The owner's number, written out here and not read from the constant
    /// under test: sinking and rising are both 2 blocks a second.
    const TWO_BLOCKS_A_SECOND: Fixed = Fixed::from_raw(2 * ONE);

    #[test]
    fn gravity_in_water_is_a_quarter() {
        let water = pool(40);
        let mut wet = player_with_feet_at(Fixed::from_blocks(20));
        let mut in_air = player_with_feet_at(Fixed::from_blocks(60));
        step(&mut wet, &idle(), bed, &water);
        step(&mut in_air, &idle(), bed, &water);
        assert_eq!(in_air.velocity.y, -GRAVITY_PER_TICK, "above the pool");
        assert_eq!(
            wet.velocity.y.raw(),
            in_air.velocity.y.raw() / 4,
            "one tick of sinking from rest"
        );
    }

    #[test]
    fn sinking_in_water_is_capped_at_two_blocks_per_second() {
        let water = pool(60);
        let mut player = player_with_feet_at(Fixed::from_blocks(50));
        // A quarter of gravity reaches 2 blocks/s in a quarter of a second;
        // from then on every tick sinks the same distance.
        for _ in 0..30 {
            step(&mut player, &idle(), bed, &water);
        }
        assert_eq!(player.velocity.y, -TWO_BLOCKS_A_SECOND);
        for _ in 0..120 {
            let before = player.pos.y;
            step(&mut player, &idle(), bed, &water);
            let sunk = before - player.pos.y;
            assert!(
                is_per_tick(sunk, TWO_BLOCKS_A_SECOND),
                "sank {} sub-units in a tick, 2 blocks/s is {}",
                sunk.raw(),
                TWO_BLOCKS_A_SECOND.raw() / TICKS_PER_SECOND
            );
        }
        assert!(!player.on_ground, "still sinking: the pool is deep enough");
    }

    /// The cap is what stops a fall, too: a player who meets the water at
    /// 60 blocks/s sinks at 2 from the next tick on.
    #[test]
    fn a_fast_fall_is_slowed_to_the_cap_by_the_water() {
        let water = pool(60);
        let mut player = player_with_feet_at(Fixed::from_blocks(59));
        player.velocity.y = Fixed::from_blocks(-60);
        step(&mut player, &idle(), bed, &water);
        assert_eq!(player.velocity.y, -SINK_SPEED);
    }

    #[test]
    fn holding_jump_rises_in_water() {
        let water = pool(60);
        let mut player = player_with_feet_at(Fixed::from_blocks(10));
        // Sinking first, so the rise has something to turn round.
        for _ in 0..30 {
            step(&mut player, &idle(), bed, &water);
        }
        for _ in 0..120 {
            let before = player.pos.y;
            step(&mut player, &jump_held(), bed, &water);
            let risen = player.pos.y - before;
            assert!(
                is_per_tick(risen, TWO_BLOCKS_A_SECOND),
                "rose {} sub-units in a tick, 2 blocks/s is {}",
                risen.raw(),
                TWO_BLOCKS_A_SECOND.raw() / TICKS_PER_SECOND
            );
        }
        // And letting go sinks again.
        for _ in 0..60 {
            step(&mut player, &idle(), bed, &water);
        }
        assert_eq!(player.velocity.y, -SINK_SPEED);
    }

    /// In water the key swims: pressed on the bed it rises at the swimming
    /// speed, it does not launch a jump through a quarter of gravity.
    #[test]
    fn the_jump_key_on_the_bed_swims_up_rather_than_jumping() {
        let water = pool(10);
        let mut player = player_with_feet_at(Fixed::ONE);
        for _ in 0..10 {
            step(&mut player, &idle(), bed, &water);
        }
        assert!(player.on_ground, "standing on the bed");
        // The tick the key goes down carries both halves: the edge and the
        // held axis.
        let pressed = InputFrame {
            jump: true,
            ..jump_held()
        };
        step(&mut player, &pressed, bed, &water);
        assert_eq!(player.velocity.y, SWIM_UP_SPEED);
        // The edge alone -- a tap already let go of -- does nothing in water.
        let mut tapped = player_with_feet_at(Fixed::ONE);
        for _ in 0..10 {
            step(&mut tapped, &idle(), bed, &water);
        }
        let edge = InputFrame {
            jump: true,
            ..InputFrame::default()
        };
        step(&mut tapped, &edge, bed, &water);
        assert_eq!(tapped.velocity.y, Fixed::ZERO, "no jump off the bed");
        assert!(tapped.on_ground);
    }

    #[test]
    fn horizontal_speed_is_halved_in_water() {
        let walk = |water: &dyn Fn(i32, i32, i32) -> bool| {
            let mut player = player_with_feet_at(Fixed::ONE);
            for _ in 0..30 {
                step(&mut player, &idle(), bed, water);
            }
            assert!(player.on_ground, "standing on the bed");
            let from = player.pos.z;
            for _ in 0..60 {
                step(&mut player, &forward(), bed, water);
            }
            from - player.pos.z
        };
        let on_land = walk(&dry);
        let under_water = walk(&pool(3));
        // One block of water is water enough: the box overlaps it, though the
        // eye is far above (issue #343 decision 1).
        let wading = walk(&pool(1));
        assert!(
            (on_land - WALK_SPEED).abs() < Fixed::from_raw(ONE / 10),
            "a second on land is about WALK_SPEED: {on_land:?}"
        );
        for (what, wet) in [("under water", under_water), ("wading", wading)] {
            // Half, to the sub-unit a tick rounds by, 60 ticks of it.
            assert!(
                (wet.raw() * 2 - on_land.raw()).abs() <= 2 * TICKS_PER_SECOND,
                "{what}: {wet:?} in a second, against {on_land:?} on land"
            );
        }
    }

    /// Falls from `height` blocks over the top of the bed into a pool
    /// `depth` deep, and comes to rest. Returns the health it rests with.
    fn fall_into(depth: i32, height: i32) -> u8 {
        let water = pool(depth);
        // Spawn on the bed: a fall that kills comes back there, and rests.
        let mut player = player_with_feet_at(Fixed::ONE);
        player.pos.y = Fixed::from_blocks(1 + height) + EYE_HEIGHT;
        let mut lowest = MAX_HEALTH;
        for _ in 0..3000 {
            step(&mut player, &idle(), bed, &water);
            lowest = lowest.min(player.health);
            if player.on_ground {
                return lowest;
            }
        }
        panic!("never came to rest in {depth} blocks of water from {height} up");
    }

    #[test]
    fn a_fall_into_deep_water_does_no_damage() {
        // 10 blocks hurts on land, 30 kills; into two blocks of water or
        // more, neither does anything.
        assert!(fall_into(0, 10) < MAX_HEALTH, "the fall hurts on land");
        for depth in [2, 3, 12] {
            for height in [10, 30, 120] {
                assert_eq!(
                    fall_into(depth, height),
                    MAX_HEALTH,
                    "{height} blocks into {depth} of water"
                );
            }
        }
    }

    /// And at any speed: a box that reaches the bed in the very tick it met
    /// the water has landed in deep water all the same.
    #[test]
    fn a_fall_that_crosses_the_water_in_one_tick_does_no_damage_either() {
        let water = pool(2);
        let mut player = player_with_feet_at(Fixed::from_blocks(4));
        player.velocity.y = Fixed::from_blocks(-250);
        player.fall_distance = Fixed::from_blocks(100);
        step(&mut player, &idle(), bed, &water);
        assert!(player.on_ground, "250 blocks/s crosses 3 blocks in a tick");
        assert_eq!(player.health, MAX_HEALTH);
    }

    #[test]
    fn a_fall_into_shallow_water_still_hurts() {
        let on_land = fall_into(0, 10);
        let one_deep = fall_into(1, 10);
        assert!(on_land < MAX_HEALTH, "the fall hurts on land");
        assert!(
            one_deep <= on_land,
            "one block of water softened the fall: {one_deep} against {on_land} on land"
        );
    }

    /// Sinking is not falling: a player who slips into a deep pool and goes
    /// down 30 blocks to its bed arrives unhurt, with no fall banked.
    #[test]
    fn sinking_to_the_bed_of_deep_water_is_no_fall() {
        let water = pool(32);
        let mut player = player_with_feet_at(Fixed::from_blocks(31));
        for _ in 0..2000 {
            step(&mut player, &idle(), bed, &water);
            if player.on_ground {
                break;
            }
        }
        assert!(player.on_ground, "reached the bed");
        assert_eq!(player.health, MAX_HEALTH);
        assert_eq!(player.fall_distance, Fixed::ZERO);
    }

    /// Deep is judged under the middle of the feet: a player who comes down
    /// on a dry floor with an edge of the box over a deep pool beside it has
    /// not landed in water.
    #[test]
    fn landing_beside_deep_water_still_hurts() {
        // The pool is the columns `x >= 1`; the floor's top is `y = 1` on
        // both sides, the pool's water in the cells above it.
        let water = |x: i32, y: i32, _z: i32| x >= 1 && (1..=3).contains(&y);
        // Feet at x = 0.8: the middle over the dry floor, the box reaching
        // into the pool's column.
        let mut player = player_with_feet_at(Fixed::ONE);
        player.pos.x = Fixed::from_raw(8 * ONE / 10);
        player.pos.y = Fixed::from_blocks(11) + EYE_HEIGHT;
        let mut lowest = MAX_HEALTH;
        for _ in 0..3000 {
            step(&mut player, &idle(), bed, water);
            lowest = lowest.min(player.health);
            if player.on_ground {
                break;
            }
        }
        assert!(player.on_ground);
        assert!(lowest < MAX_HEALTH, "ten blocks onto a floor beside a pool");
    }

    /// Under water is the eye's cell, in water is the box's: standing in a
    /// pool up to the waist is the second and not the first.
    #[test]
    fn under_water_is_the_eyes_cell_and_in_water_is_the_boxs() {
        let standing = player_with_feet_at(Fixed::ONE);
        let aabb =
            |p: &Player| Aabb::from_feet(FixedVec3::new(p.pos.x, p.pos.y - EYE_HEIGHT, p.pos.z));
        // Feet in cell 1, eye at 2.62 in cell 2, head at 2.8.
        assert!(in_water(&aabb(&standing), &pool(1)));
        assert!(!eye_under_water(&standing, pool(1)));
        assert!(eye_under_water(&standing, pool(2)));
        // Standing on the water's top is neither: the box is half-open.
        let on_top = player_with_feet_at(Fixed::from_blocks(2));
        assert!(!in_water(&aabb(&on_top), &pool(1)));
        // And the eye's cell is asked, not the one over or under it.
        let only_cell_2 = |_x: i32, y: i32, _z: i32| y == 2;
        let only_cell_3 = |_x: i32, y: i32, _z: i32| y == 3;
        assert!(eye_under_water(&standing, only_cell_2));
        assert!(!eye_under_water(&standing, only_cell_3));
    }

    /// The way out: a swimmer holding jump and pushing at a bank whose top
    /// is level with the water walks out onto it.
    #[test]
    fn a_swimmer_walks_out_onto_a_bank_level_with_the_water() {
        // A bank three blocks high at `z <= -2` (yaw 0 walks toward -z), a
        // pool three deep in front of it.
        let ground = |_x: i32, y: i32, z: i32| y <= 0 || (z <= -2 && y <= 3);
        let water = |_x: i32, y: i32, z: i32| z > -2 && (1..=3).contains(&y);
        let mut player = player_with_feet_at(Fixed::ONE);
        let out = InputFrame {
            move_axes: [0.0, 1.0, 1.0],
            ..InputFrame::default()
        };
        for _ in 0..600 {
            step(&mut player, &out, ground, water);
            assert!(!player_intersects_solid(&player, &ground));
        }
        assert!(player.on_ground, "standing on the bank");
        assert_eq!(feet_of(&player), Fixed::from_blocks(4), "on its top");
        assert!(
            player.pos.z < Fixed::from_blocks(-3),
            "and walked on along it: z = {:?}",
            player.pos.z
        );
    }
}

#[cfg(test)]
mod respawn_tests {
    use super::*;
    use crate::player::MAX_HEALTH;
    use crate::InputFrame;
    use cubara_voxel::Angle;

    /// Solid below y = 0.
    fn floor(_x: i32, y: i32, _z: i32) -> bool {
        y < 0
    }

    fn dry(_x: i32, _y: i32, _z: i32) -> bool {
        false
    }

    #[test]
    fn a_lethal_fall_actually_moves_the_player_to_spawn() {
        let spawn = FixedVec3::from_blocks(100, 50, 100);
        let mut p = Player::new(spawn, Angle::ZERO, Angle::ZERO);
        // Falling fast enough, far above the floor, with a killing fall banked.
        p.pos = FixedVec3::from_f32([0.0, 1.9, 0.0]);
        p.velocity = FixedVec3::from_f32([0.0, -60.0, 0.0]);
        p.fall_distance = Fixed::from_blocks(100);

        step(&mut p, &InputFrame::default(), floor, dry);

        assert_eq!(p.health, MAX_HEALTH, "died and respawned at full health");
        assert_eq!(
            p.pos, spawn,
            "but the position was left at the death site instead of spawn"
        );
    }

    #[test]
    fn creative_takes_no_fall_damage() {
        let spawn = FixedVec3::from_blocks(100, 50, 100);
        let mut p = Player::new(spawn, Angle::ZERO, Angle::ZERO);
        p.creative = true;
        // The same lethal setup as the test above -- would respawn a
        // survival player.
        p.pos = FixedVec3::from_f32([0.0, 1.9, 0.0]);
        p.velocity = FixedVec3::from_f32([0.0, -60.0, 0.0]);
        p.fall_distance = Fixed::from_blocks(100);

        step(&mut p, &InputFrame::default(), floor, dry);

        assert_eq!(p.health, MAX_HEALTH, "creative is invulnerable to falls");
        assert_ne!(
            p.pos, spawn,
            "and never respawned -- it landed where it fell, undamaged"
        );
    }
}
