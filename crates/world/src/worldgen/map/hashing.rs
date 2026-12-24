//! The map's hash: one `u64` mixed from a salt and two coordinates, and the
//! two unit fractions read from it.
//!
//! Every random choice of the maps (where a node sits, which diagonal a square
//! gets, how much an edge's cost is jittered, whether a basin starts here) is
//! this hash of a salt that names the choice and the integer coordinates of the
//! place. Nothing is drawn from a generator whose state moves: the same place
//! asks the same question and gets the same answer, in whatever order a region
//! is made, which is what makes a region a pure value (§3).

/// Mix `salt` and the lattice position `(x, z)` into 64 well-spread bits.
///
/// Integer arithmetic only (wrapping multiplies, xors, shifts), so the result is
/// the same on every platform. This is the prototype's `hash`, kept bit for bit.
#[inline]
pub fn hash(salt: u64, x: i64, z: i64) -> u64 {
    #[cfg(test)]
    ASKED.with(|c| c.set(c.get() + 1));
    spread(keyed(salt, x, z))
}

/// [`hash`] with a height in it: the same mix, for a lattice in space.
#[inline]
pub fn hash3(salt: u64, x: i64, y: i64, z: i64) -> u64 {
    #[cfg(test)]
    ASKED.with(|c| c.set(c.get() + 1));
    let height = (y as u64).wrapping_mul(0xE703_7ED1_A0B4_28DB);
    spread(keyed(salt, x, z) ^ height.rotate_left(17))
}

/// A salt and a place as one number, before its bits are spread.
#[inline]
fn keyed(salt: u64, x: i64, z: i64) -> u64 {
    salt.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (x as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93)
        ^ (z as u64)
            .wrapping_mul(0xA076_1D64_78BD_642F)
            .rotate_left(32)
}

/// Every bit of `h` into every bit of the answer.
#[inline]
fn spread(mut h: u64) -> u64 {
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^= h >> 32;
    h = h.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    h ^ (h >> 32)
}

#[cfg(test)]
thread_local! {
    /// How often this thread asked the maps' hash, which every noise and every
    /// random choice of the maps is made of: what `a_canyon_asks_no_noise`
    /// counts.
    pub(crate) static ASKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The low 32 bits of a hash as a fraction in `[0, 1)`.
#[inline]
pub fn lo01(h: u64) -> f64 {
    (h & 0xffff_ffff) as f64 / 4_294_967_296.0
}

/// The high 32 bits of a hash as a fraction in `[0, 1)`: independent of
/// [`lo01`] of the same hash, so one hash gives a point's two jitters.
#[inline]
pub fn hi01(h: u64) -> f64 {
    (h >> 32) as f64 / 4_294_967_296.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_pinned() {
        // Pinned values: a change here changes every map of every seed.
        assert_eq!(hash(1000, 0, 0), 0x396c7856a308117);
        assert_eq!(hash(2000, -7, 31), 0x5028c2e67df4c33a);
        assert_eq!(hash(1900, 123456, -98765), 0x84ab1d714315b8e8);
        assert_ne!(hash(1000, 1, 0), hash(1000, 0, 1));
        assert_ne!(hash(1000, 0, 0), hash(1001, 0, 0));
        // At height 0 the height adds nothing; elsewhere each axis is its own.
        assert_eq!(hash3(2000, -7, 0, 31), hash(2000, -7, 31));
        assert_eq!(hash3(1000, 1, 2, 3), 0x34c1170c3c950393);
        assert_eq!(hash3(1700, 123456, -20000, -98765), 0xcbfce79c470c46bc);
        assert_ne!(hash3(1000, 1, 2, 3), hash3(1000, 2, 1, 3));
        assert_ne!(hash3(1000, 1, 2, 3), hash3(1000, 1, 3, 2));
        let h = hash(2000, -7, 31);
        assert!((0.0..1.0).contains(&lo01(h)) && (0.0..1.0).contains(&hi01(h)));
    }
}
