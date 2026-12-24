//! Plants, as triangles (`docs/SEASONS.md` §8.2).
//!
//! A sapling is two crossed pictures: the block's own 16x16 tile stood up on two
//! diagonal planes through the middle of its cell. The terrain mesh draws only
//! what is solid and the pipelines have no cutout, so the picture is laid out
//! pixel by pixel instead -- one coloured quad for each run of equal opaque
//! pixels in a row -- and goes through the figure pipeline, as the cracks do:
//! depth-tested, built on the CPU, no new pipeline and no second path (Rule 5).
//! A sapling is a few hundred vertices, next to the ~900,000 the terrain draws.
//!
//! A pure function of the tile and where the plant is, so what is drawn is
//! testable with no GPU.

use crate::figure::FigureVertex;
use crate::materials::srgb_to_linear;

/// Pixels per tile edge.
const SIDE: usize = 16;

/// The two planes' shade, so the crossing reads as two surfaces and not one.
const SHADE: [f32; 2] = [1.0, 0.82];

/// Append the triangles of the plant standing in the block at `at` (the
/// block's offset from the render anchor), from its RGBA `tile`. Both faces of
/// each quad, so it is seen from either side whatever the pipeline culls.
pub fn prop_vertices(tile: &[u8], at: [i32; 3], out: &mut Vec<FigureVertex>) {
    assert_eq!(tile.len(), SIDE * SIDE * 4, "a 16x16 RGBA tile");
    let origin = [at[0] as f32, at[1] as f32, at[2] as f32];
    let px = |x: usize, y: usize| &tile[(y * SIDE + x) * 4..][..4];
    for y in 0..SIDE {
        let (y0, y1) = (
            1.0 - (y + 1) as f32 / SIDE as f32,
            1.0 - y as f32 / SIDE as f32,
        );
        let mut x = 0;
        while x < SIDE {
            let p = px(x, y);
            if p[3] < 128 {
                x += 1;
                continue;
            }
            // The run of this colour along the row.
            let mut end = x + 1;
            while end < SIDE && px(end, y) == p {
                end += 1;
            }
            let (u0, u1) = (x as f32 / SIDE as f32, end as f32 / SIDE as f32);
            for (plane, shade) in SHADE.iter().enumerate() {
                let colour = [
                    srgb_to_linear(p[0]) * shade,
                    srgb_to_linear(p[1]) * shade,
                    srgb_to_linear(p[2]) * shade,
                ];
                // Plane 0 runs from the (0,0) corner of the cell to (1,1);
                // plane 1 from (1,0) to (0,1).
                let at = |u: f32, v: f32| -> [f32; 3] {
                    let (px_, pz) = if plane == 0 { (u, u) } else { (1.0 - u, u) };
                    [origin[0] + px_, origin[1] + v, origin[2] + pz]
                };
                let quad = [at(u0, y0), at(u1, y0), at(u1, y1), at(u0, y1)];
                for tri in [[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]] {
                    for i in tri {
                        out.push(FigureVertex {
                            pos: quad[i],
                            color: colour,
                        });
                    }
                }
            }
            x = end;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_with_one_pixel_is_two_crossed_quads_seen_from_both_sides() {
        let mut tile = vec![0u8; SIDE * SIDE * 4];
        tile[(5 * SIDE + 7) * 4..][..4].copy_from_slice(&[200, 100, 50, 255]);
        let mut out = Vec::new();
        prop_vertices(&tile, [10, 20, 30], &mut out);
        assert_eq!(out.len(), 2 * 4 * 3, "two planes, four triangles each");
        for v in &out {
            assert!((10.0..=11.0).contains(&v.pos[0]));
            assert!((20.0..=21.0).contains(&v.pos[1]));
            assert!((30.0..=31.0).contains(&v.pos[2]));
        }
        assert!(
            out.iter().any(|v| v.pos[0] != v.pos[2] - 20.0),
            "the second plane runs the other diagonal"
        );
    }

    #[test]
    fn a_clear_tile_draws_nothing_and_a_run_is_one_quad() {
        let mut out = Vec::new();
        prop_vertices(&vec![0u8; SIDE * SIDE * 4], [0, 0, 0], &mut out);
        assert!(out.is_empty());
        let mut tile = vec![0u8; SIDE * SIDE * 4];
        for x in 3..9 {
            tile[(2 * SIDE + x) * 4..][..4].copy_from_slice(&[10, 200, 10, 255]);
        }
        prop_vertices(&tile, [0, 0, 0], &mut out);
        assert_eq!(out.len(), 2 * 4 * 3, "six equal pixels are one run");
    }
}
