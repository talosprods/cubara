//! A map of the heights as a picture: coast from the land field, ground from the
//! nodes of one map level, shaded from the side, and the drainage network (every
//! node's line to its receiver) in blue, wider where more land drains.
//!
//! With the plain steepness it shows plains: low, gently rolling land and the
//! trees of rivers; with the ranges (`map_ranges`) the mountains too.

use cubara_world::map::{flag, RegionBuilder, Steepness, REGION_NODES, SPACING};

pub struct View {
    /// Top left, in km.
    pub x: f64,
    pub z: f64,
    pub km: f64,
    pub w: usize,
    pub h: usize,
}

/// The map level whose nodes resolve the view: about two nodes a pixel is enough.
fn level_for(km: f64, w: usize) -> usize {
    let block = km * 1000.0 / w as f64;
    (0..4)
        .find(|&l| SPACING[l] <= block * 3.0)
        .map_or(3, |l| l.max(1))
        .min(3)
}

pub fn draw<S: Steepness>(b: &mut RegionBuilder<S>, v: &View, exaggeration: f64) -> Vec<u8> {
    let level = level_for(v.km, v.w);
    let mpp = v.km * 1000.0 / v.w as f64;
    let (bx, bz) = (v.x * 1000.0, v.z * 1000.0);
    let hkm = v.km * v.h as f64 / v.w as f64;
    let r = REGION_NODES as f64 * SPACING[level];
    let (r0x, r1x) = (
        (bx / r).floor() as i64,
        ((bx + v.km * 1000.0) / r).floor() as i64,
    );
    let (r0z, r1z) = (
        (bz / r).floor() as i64,
        ((bz + hkm * 1000.0) / r).floor() as i64,
    );
    let n = v.w * v.h;
    let (mut sum, mut cnt) = (vec![0f64; n], vec![0f64; n]);
    let mut lines: Vec<(f64, f64, f64, f64, i64)> = vec![];
    for rz in r0z - 1..=r1z + 1 {
        for rx in r0x - 1..=r1x + 1 {
            let region = b.region(level, rx, rz);
            let g = &region.grid;
            for (i, nd) in g.nodes.iter().enumerate() {
                if nd.flags & (flag::SEA | flag::BAD) != 0 {
                    continue;
                }
                let (px, pz) = ((nd.x - bx) / mpp, (nd.z - bz) / mpp);
                if nd.down < 8 && nd.flags & flag::END == 0 {
                    let (ox, oz) = (
                        cubara_world::map::node::DX[nd.down as usize],
                        cubara_world::map::node::DZ[nd.down as usize],
                    );
                    let t = b.node(
                        level,
                        g.x0 + (i % 64) as i64 + ox,
                        g.z0 + (i / 64) as i64 + oz,
                    );
                    lines.push((px, pz, (t.x - bx) / mpp, (t.z - bz) / mpp, nd.area));
                }
                if px < 0.0 || pz < 0.0 || px >= v.w as f64 || pz >= v.h as f64 {
                    continue;
                }
                let o = pz as usize * v.w + px as usize;
                sum[o] += nd.height_256() as f64 / 256.0;
                cnt[o] += 1.0;
            }
        }
    }
    // Height per pixel: the mean of the nodes in it, the gaps filled from their
    // neighbours a few times over.
    let mut height: Vec<f64> = (0..n)
        .map(|i| {
            if cnt[i] > 0.0 {
                sum[i] / cnt[i]
            } else {
                f64::NAN
            }
        })
        .collect();
    for _ in 0..6 {
        let prev = height.clone();
        for j in 0..v.h {
            for i in 0..v.w {
                if !prev[j * v.w + i].is_nan() {
                    continue;
                }
                let (mut s, mut c) = (0.0, 0.0);
                for (a, bb) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                    let (x, z) = (i as i64 + a, j as i64 + bb);
                    if x >= 0 && z >= 0 && x < v.w as i64 && z < v.h as i64 {
                        let p = prev[z as usize * v.w + x as usize];
                        if !p.is_nan() {
                            s += p;
                            c += 1.0;
                        }
                    }
                }
                if c > 0.0 {
                    height[j * v.w + i] = s / c;
                }
            }
        }
    }
    let mut rgb = vec![0u8; n * 3];
    for j in 0..v.h {
        for i in 0..v.w {
            let o = j * v.w + i;
            let (wx, wz) = (bx + (i as f64 + 0.5) * mpp, bz + (j as f64 + 0.5) * mpp);
            let (c, inland) = b.land().sample(wx, wz);
            let col = if c <= 0.0 {
                let depth = clamp((-c * 130.0) / 60.0);
                mix(
                    if inland {
                        [96.0, 158.0, 166.0]
                    } else {
                        [112.0, 165.0, 190.0]
                    },
                    [38.0, 78.0, 122.0],
                    depth.sqrt(),
                )
            } else {
                let h = |x: usize, z: usize| {
                    let p = height[z * v.w + x];
                    if p.is_nan() {
                        0.0
                    } else {
                        p
                    }
                };
                let (x1, x0, z1, z0) = (
                    (i + 1).min(v.w - 1),
                    i.max(1) - 1,
                    (j + 1).min(v.h - 1),
                    j.max(1) - 1,
                );
                let (gx, gz) = (
                    (h(x1, j) - h(x0, j)) / (2.0 * mpp),
                    (h(i, z1) - h(i, z0)) / (2.0 * mpp),
                );
                let (nx, nz) = (-gx * exaggeration, -gz * exaggeration);
                let l = (nx * -0.55 + nz * -0.55 + 0.63) / (nx * nx + nz * nz + 1.0).sqrt();
                let shade = 0.36 + 1.02 * l.max(0.0);
                let t = clamp(h(i, j) / 150.0);
                let base = mix(
                    mix([150.0, 168.0, 92.0], [103.0, 141.0, 70.0], clamp(t * 3.0)),
                    [196.0, 182.0, 122.0],
                    clamp((t - 0.5) * 2.0),
                );
                [base[0] * shade, base[1] * shade, base[2] * shade]
            };
            for k in 0..3 {
                rgb[o * 3 + k] = col[k].clamp(0.0, 255.0) as u8;
            }
        }
    }
    // The drainage network on top.
    let cell = |l: usize| [262_144.0f64, 4096.0, 64.0, 1.0][l];
    for (x0, z0, x1, z1, area) in lines {
        let drained = area as f64 / cell(level);
        if drained < 40.0 {
            continue;
        }
        let half = (0.4 + 0.18 * drained.sqrt() / (mpp / SPACING[level] * 10.0).max(1.0)).min(3.0);
        let steps = ((x1 - x0).abs().max((z1 - z0).abs()) * 2.0) as usize + 1;
        for s in 0..=steps {
            let t = s as f64 / steps as f64;
            let (x, z) = (x0 + t * (x1 - x0), z0 + t * (z1 - z0));
            for dz in -(half as i64)..=(half as i64) {
                for dx in -(half as i64)..=(half as i64) {
                    let (a, c) = (x as i64 + dx, z as i64 + dz);
                    if a >= 0 && c >= 0 && a < v.w as i64 && c < v.h as i64 {
                        let o = (c as usize * v.w + a as usize) * 3;
                        rgb[o..o + 3].copy_from_slice(&[56, 106, 156]);
                    }
                }
            }
        }
    }
    rgb
}

fn clamp(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = clamp(t);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
