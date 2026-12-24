//! Gradient noise and the small float helpers the maps use.
//!
//! Only `+ - * /`, `sqrt` and `floor` (plus min/max, which are exact): no
//! trigonometry, no `exp`, no `pow`. A table of sixteen unit gradients and an
//! integer hash replace what `sin` and `cos` would have done, so two platforms
//! can only differ by a float operation the standard fixes exactly
//! (`docs/PHASE3_ARCHITECTURE.md` §12.3, item 5).

use super::hashing::hash;

/// Sixteen unit gradients, evenly spaced around the circle, written out as
/// literals so no `sin`/`cos` is ever called.
// The literals are the prototype's, to ten digits; `FRAC_1_SQRT_2` would change
// the last bits of every map and so every pinned fingerprint.
#[allow(clippy::approx_constant)]
const GRADIENTS: [(f64, f64); 16] = [
    (1.0, 0.0),
    (0.9238795325, 0.3826834324),
    (0.7071067812, 0.7071067812),
    (0.3826834324, 0.9238795325),
    (0.0, 1.0),
    (-0.3826834324, 0.9238795325),
    (-0.7071067812, 0.7071067812),
    (-0.9238795325, 0.3826834324),
    (-1.0, 0.0),
    (-0.9238795325, -0.3826834324),
    (-0.7071067812, -0.7071067812),
    (-0.3826834324, -0.9238795325),
    (0.0, -1.0),
    (0.3826834324, -0.9238795325),
    (0.7071067812, -0.7071067812),
    (0.9238795325, -0.3826834324),
];

/// Smooth 2D gradient noise, roughly in `[-1, 1]`, one lattice cell per unit.
///
/// `salt` picks the field: two salts give two unrelated fields.
pub fn gradient_noise(salt: u64, x: f64, z: f64) -> f64 {
    let (xf, zf) = (x.floor(), z.floor());
    let (xi, zi, fx, fz) = (xf as i64, zf as i64, x - xf, z - zf);
    let corner = |i: i64, j: i64, dx: f64, dz: f64| {
        let g = GRADIENTS[(hash(salt, i, j) >> 17) as usize & 15];
        g.0 * dx + g.1 * dz
    };
    let (u, v) = (fade(fx), fade(fz));
    let a = corner(xi, zi, fx, fz);
    let b = corner(xi + 1, zi, fx - 1.0, fz);
    let c = corner(xi, zi + 1, fx, fz - 1.0);
    let d = corner(xi + 1, zi + 1, fx - 1.0, fz - 1.0);
    let p = a + u * (b - a);
    1.41 * (p + v * (c + u * (d - c) - p))
}

/// The quintic fade: continuous in the first and second derivative.
#[inline]
pub(crate) fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Clamp to `[0, 1]`.
#[inline]
// `max` then `min`, not `clamp`: a NaN becomes 0 rather than staying NaN, as the
// prototype's did.
#[allow(clippy::manual_clamp)]
pub fn clamp01(x: f64) -> f64 {
    x.max(0.0).min(1.0)
}

/// `a^-0.406`, the exponent of the stream-power law (a river's slope falls with
/// the land it drains), built from `sqrt` alone so it is exact on every
/// platform: `a^-(1/4 + 1/8 + 1/32) = a^-0.40625`.
#[inline]
pub fn pow_m04(a: f64) -> f64 {
    let s2 = a.sqrt().sqrt(); // a^(1/4)
    let s3 = s2.sqrt(); // a^(1/8)
    1.0 / (s2 * s3 * s3.sqrt().sqrt()) // a^(1/4) * a^(1/8) * a^(1/32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_and_pure() {
        let mut max = 0.0f64;
        for i in 0..2000 {
            let (x, z) = (i as f64 * 0.37, i as f64 * -0.21 + 3.3);
            let v = gradient_noise(7, x, z);
            assert_eq!(v, gradient_noise(7, x, z));
            max = max.max(v.abs());
        }
        assert!(max < 1.2 && max > 0.3, "{max}");
    }

    #[test]
    fn pow_m04_is_the_exponent_of_the_stream_power_law() {
        // The exponent is 0.40625 (13/32) on purpose: it needs sqrt alone.
        for a in [1.0f64, 2.0, 16.0, 4096.0, 262_144.0] {
            // (a^-13/32)^32 * a^13 is 1, with no exp or ln (not allowed here).
            let one = pow_m04(a).powi(32) * a.powi(13);
            assert!((one - 1.0).abs() < 1e-10, "{a}: {one}");
        }
    }
}
