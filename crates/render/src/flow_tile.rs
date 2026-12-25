//! The tile water that runs is drawn with (`docs/WATER_FLOW.md` 7.3): not a
//! colour but four patterns, one in each channel, that `water.wgsl` holds
//! against how much foam there is at a point of a face. Where the pattern and
//! the foam together pass one, there is foam. So foam grows out of single
//! streaks into patches, and frays where it ends, wherever that is on a face.
//!
//! Each pattern is even: as many texels at any height as at any other. The
//! share of the water that foam covers is then the amount of foam itself. The
//! small copies of the tile are made even again, so that this holds from any
//! distance, and a river seen at a low angle is not a blur.
//!
//! Eight blocks each way, so that no eye finds the block it comes round at.
//! Made here and not drawn (`texture_art`): it is a function, and nobody
//! would paint noise.

/// How many texels the tile is along the stream, and across.
pub(crate) const SIZE: usize = 128;
/// How many blocks that is: its texels are as large as a block's own.
pub(crate) const BLOCKS: usize = SIZE / 16;

/// Scatters `key`: neighbouring keys give unrelated numbers.
fn scatter(key: [u32; 4]) -> u32 {
    key.into_iter().fold(0x811C_9DC5, |all, part| {
        let all = (all ^ part).wrapping_mul(0x0100_0193);
        let all = (all ^ (all >> 13)).wrapping_mul(0x5BD1_E995);
        all ^ (all >> 15)
    })
}

/// 0 to 1, by `key`.
fn unit(key: [u32; 4]) -> f32 {
    (scatter(key) >> 8) as f32 / (1u32 << 24) as f32
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// A value every `step` texels along the stream, smooth between them, in a
/// lane of its own `wide` texels across: strands, each with its own run.
fn strand(seed: u32, [s, c]: [usize; 2], step: usize, wide: usize) -> f32 {
    let lane = (c / wide) as u32;
    let at = (s + scatter([seed, lane, 0, 1]) as usize % SIZE) % SIZE;
    let knot = at / step;
    let [a, b] = [knot, (knot + 1) % (SIZE / step)].map(|k| unit([seed, lane, k as u32, 2]));
    a + (b - a) * smooth((at % step) as f32 / step as f32)
}

/// A value every `long` texels along the stream and `wide` across, smooth
/// between them both ways: patches.
fn patch(seed: u32, [s, c]: [usize; 2], [long, wide]: [usize; 2]) -> f32 {
    let (ks, kc) = (s / long, c / wide);
    let knot = |i: usize, j: usize| {
        let (i, j) = ((ks + i) % (SIZE / long), (kc + j) % (SIZE / wide));
        unit([seed, i as u32, j as u32, 3])
    };
    let t = smooth((s % long) as f32 / long as f32);
    let [near, far] = [0, 1].map(|j| knot(0, j) + (knot(1, j) - knot(0, j)) * t);
    near + (far - near) * smooth((c % wide) as f32 / wide as f32)
}

/// The four patterns at texel `at`, not yet even.
fn patterns(at: [usize; 2]) -> [f32; 4] {
    // The calm river's tones: thin and long.
    let tone =
        0.6 * strand(31, at, 16, 1) + 0.3 * strand(32, at, 16, 2) + 0.14 * strand(33, at, 4, 1);
    // Foam on a river: patches, combed along the stream.
    let foam = 0.31 * patch(41, at, [32, 8])
        + 0.25 * patch(42, at, [16, 4])
        + 0.26 * strand(43, at, 16, 1)
        + 0.18 * strand(44, at, 8, 2);
    // A fall's strands, of four widths and all lengths.
    let fall = 0.34 * strand(51, at, 32, 4)
        + 0.30 * strand(52, at, 32, 2)
        + 0.26 * strand(53, at, 16, 1)
        + 0.07 * strand(54, at, 8, 1);
    // The mist at its foot: round and soft.
    let mist =
        0.5 * patch(61, at, [16, 16]) + 0.3 * patch(62, at, [8, 8]) + 0.2 * patch(63, at, [4, 4]);
    [tone, foam, fall, mist]
}

/// `values` with each one's place among them all, 0 to 1, in its stead.
fn even(values: &[f32]) -> Vec<f32> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]).then(a.cmp(&b)));
    let mut places = vec![0.0; values.len()];
    for (place, i) in order.into_iter().enumerate() {
        places[i] = (place as f32 + 0.5) / values.len() as f32;
    }
    places
}

/// The next smaller copy of a pattern `size` texels wide: the mean of every
/// four, made even again.
fn smaller(pattern: &[f32], size: usize) -> Vec<f32> {
    let half = size / 2;
    let means: Vec<f32> = (0..half * half)
        .map(|i| {
            let (s, c) = (i % half * 2, i / half * 2);
            let row = |c: usize| pattern[c * size + s] + pattern[c * size + s + 1];
            (row(c) + row(c + 1)) / 4.0
        })
        .collect();
    even(&means)
}

/// The tile and its small copies, the largest first, each row by row across
/// the stream: what the texture is filled with.
pub(crate) fn levels() -> Vec<Vec<[u8; 4]>> {
    let mut channels: [Vec<f32>; 4] = Default::default();
    for c in 0..SIZE {
        for s in 0..SIZE {
            for (channel, value) in channels.iter_mut().zip(patterns([s, c])) {
                channel.push(value);
            }
        }
    }
    let mut channels = channels.map(|channel| even(&channel));
    let mut levels = Vec::new();
    let mut size = SIZE;
    loop {
        let texel = |i: usize| channels.each_ref().map(|c| (c[i] * 255.0 + 0.5) as u8);
        levels.push((0..size * size).map(texel).collect());
        if size == 1 {
            return levels;
        }
        channels = channels.map(|channel| smaller(&channel, size));
        size /= 2;
    }
}

/// The tile on the graphics card, for `water.wgsl`'s `flow_tile`.
pub(crate) fn upload(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let levels = levels();
    let extent = |size: usize| wgpu::Extent3d {
        width: size as u32,
        height: size as u32,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("flow-tile"),
        size: extent(SIZE),
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        // Numbers and no colour: read as they are.
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, texels) in levels.iter().enumerate() {
        let size = SIZE >> level;
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            texels.as_flattened(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size as u32 * 4),
                rows_per_image: None,
            },
            extent(size),
        );
    }
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How much of `values` lies under `height`.
    fn under(values: &[f32], height: f32) -> f32 {
        values.iter().filter(|v| **v < height).count() as f32 / values.len() as f32
    }

    const HEIGHTS: [f32; 5] = [0.125, 0.25, 0.5, 0.75, 0.875];

    /// As much of every pattern lies under any height as the height says, in
    /// the tile and in its small copies: the share of the water that foam
    /// covers is the amount of foam, however far off it is.
    #[test]
    fn every_pattern_is_even_in_every_copy() {
        let levels = levels();
        assert_eq!(levels.len(), 8);
        for (level, texels) in levels.iter().enumerate() {
            assert_eq!(texels.len(), (SIZE >> level).pow(2));
            for channel in 0..4 {
                let values: Vec<f32> = texels
                    .iter()
                    .map(|t| f32::from(t[channel]) / 255.0)
                    .collect();
                for height in HEIGHTS {
                    let share = under(&values, height);
                    let most = 0.01 + 1.0 / texels.len() as f32;
                    assert!(
                        (share - height).abs() < most || texels.len() < 16,
                        "copy {level}, channel {channel}: {share} under {height}"
                    );
                }
            }
        }
    }

    /// `water.wgsl` looks at the tile twice, the second time some way beside
    /// the first and ever further on, and takes the square of the higher: that
    /// is as even as one look.
    #[test]
    fn two_looks_at_the_tile_are_as_even_as_one() {
        let tile = &levels()[0];
        let height = |i: usize, channel: usize| f32::from(tile[i][channel]) / 255.0;
        let beside = [0.3125, 0.53125].map(|tiles: f32| (tiles * SIZE as f32) as usize);
        for channel in 0..4 {
            for on in (0..SIZE).step_by(16) {
                let pairs: Vec<f32> = (0..SIZE * SIZE)
                    .map(|i| {
                        let (s, c) = ((i + beside[0] + on) % SIZE, i / SIZE + beside[1]);
                        let two = c % SIZE * SIZE + s;
                        height(i, channel).max(height(two, channel)).powi(2)
                    })
                    .collect();
                for height in HEIGHTS {
                    let share = under(&pairs, height);
                    assert!(
                        (share - height).abs() < 0.08,
                        "channel {channel}, {on} on: {share} under {height}"
                    );
                }
            }
        }
    }

    /// No strand breaks off, also where it comes round. Each lane begins at a
    /// place of its own, so that is a seam in no row of the tile, and has to be
    /// asked of the lane: from texel to texel it goes no steeper than the
    /// steepest of its curve.
    #[test]
    fn no_strand_breaks_off() {
        for (step, wide) in [(32, 4), (32, 2), (16, 1), (8, 2), (4, 1)] {
            for c in (0..SIZE).step_by(wide) {
                let at = |s: usize| strand(7, [s % SIZE, c], step, wide);
                let steepest = (0..SIZE)
                    .map(|s| (at(s + 1) - at(s)).abs())
                    .fold(0.0, f32::max);
                let most = 1.5 / step as f32 + 1.0e-4;
                assert!(steepest < most, "a strand of {step} at {c}: {steepest}");
            }
        }
    }

    /// The tile comes round without a seam, and what is combed is combed
    /// along the stream.
    #[test]
    fn the_tile_comes_round_and_is_combed_along_the_stream() {
        let tile = &levels()[0];
        // How far row `at` across the stream, or along it, is from the next.
        let step = |channel: usize, along: bool, at: usize| {
            let height = |a: usize, i: usize| {
                let (s, c) = if along { (a % SIZE, i) } else { (i, a % SIZE) };
                f32::from(tile[c * SIZE + s][channel])
            };
            (0..SIZE)
                .map(|i| (height(at, i) - height(at + 1, i)).abs())
                .sum::<f32>()
                / SIZE as f32
        };
        let steps = |channel, along| (0..SIZE).map(move |at| step(channel, along, at));
        for (channel, along) in [(0, true), (1, true), (2, true), (3, true), (3, false)] {
            let inside = steps(channel, along).take(SIZE - 1).fold(0.0, f32::max);
            let seam = step(channel, along, SIZE - 1);
            assert!(seam <= inside, "channel {channel}: {seam}, not {inside}");
        }
        for channel in 0..3 {
            let [along, across] = [true, false].map(|way| steps(channel, way).sum::<f32>());
            assert!(along * 2.0 < across, "channel {channel}: {along}, {across}");
        }
    }
}
