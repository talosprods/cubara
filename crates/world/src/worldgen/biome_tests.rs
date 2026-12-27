//! The biomes of step 2 (`docs/BIOMES.md` §15).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cubara_voxel::biome::{BiomePoint, BiomeRegistry};
use cubara_voxel::{BlockRegistry, StructureRegistry};

use super::biome::{
    bend_at, bend_node, patch_over, Air, Bend, BiomeId, Biomes, Surfaces, BEND_SEA, BEND_T,
    BEND_WET, FINE, NODE,
};
use super::canyon::floor::{FloorKind, Floors};
use super::climate::{at_point, Climate, ClimateRules, ClimateView, KeptClimate, KEPT_SIDE, LAPSE};
use super::flats::FLAT;
use super::map::maps::Maps;
use super::map::water::runoff;
use super::soak::WHOLE;
use super::{maps_seed, places, WorldGen, SEA_LEVEL};

const SEEDS: [u64; 8] = [1000, 2000, 3000, 4000, 5000, 6000, 7000, 8000];

fn assets() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets")
}

fn registry(dir: &Path) -> BiomeRegistry {
    let blocks = BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks");
    let trees = StructureRegistry::load(&assets().join("structures")).expect("assets/structures");
    BiomeRegistry::load(dir, &blocks, &trees).expect("biomes")
}

fn games() -> (BiomeRegistry, Biomes) {
    let registry = registry(&assets().join("biomes"));
    let biomes = Biomes::new(&registry);
    (registry, biomes)
}

fn surfaces() -> Surfaces {
    let blocks = BlockRegistry::load(&assets().join("blocks")).expect("assets/blocks");
    Surfaces::load(&assets(), &blocks).expect("surfaces")
}

fn name(registry: &BiomeRegistry, id: BiomeId) -> &str {
    &registry.all()[id.0 as usize].name
}

/// A climate that says the given things, inland of nothing.
fn climate(t_sl: i32, amp: i32, wet: i32) -> Climate {
    Climate {
        t_sl,
        amp,
        wet,
        wet_amp: 0,
        inland: 0,
        lapse: LAPSE,
    }
}

/// **Beside the green everything is as dry as everywhere** (§8.1): where water makes no other
/// land of a place its trees are those of its own air, however soaked it is. Where it does,
/// they know which dry land that was, how close the water is and whether it is a pond's.
#[test]
fn where_water_makes_no_other_land_the_trees_are_those_of_the_air() {
    let (_, biomes) = games();
    let (mut the_same, mut another) = (0, 0);
    for (t, wet) in (-10..34).flat_map(|t| (0..=20).map(move |wet| (t * 100, wet * 50))) {
        let air = Air::at_height(&climate(t, 300, wet), SEA_LEVEL);
        let dry = biomes.pick(&air);
        for soak in (0..=1000).step_by(50) {
            let ground = air.soaked(soak * (WHOLE / 1000), || FLAT);
            let trees = biomes.among_by_water(&air, &ground, soak, soak % 100 == 0);
            if biomes.pick(&ground) == dry {
                assert_eq!(trees, biomes.among(&air), "{soak} soaked at {air:?}");
                the_same += 1;
                continue;
            }
            assert_eq!(trees.own, biomes.pick(&ground), "{soak} soaked at {air:?}");
            let by = trees.by_water.expect("water has made it another land");
            assert_eq!((by.land, by.soak, by.lake), (dry, soak, soak % 100 == 0));
            another += 1;
        }
    }
    println!("{the_same} as dry as before, {another} another land");
    assert!(the_same > 1000 && another > 1000);
}

/// The biome of a column of the game's land with the switch on, `None` at sea:
/// its own climate, the ground of map level 1 and the bend.
struct Land {
    maps: Arc<Maps>,
    biomes: Biomes,
}

impl Land {
    fn new(seed: u64) -> Self {
        Self {
            maps: Maps::for_the_game(seed).with_biomes(),
            biomes: games().1,
        }
    }

    /// The columns `from + i * step` for `i < n` along x.
    fn row(&self, from: i32, z: i32, step: i32, n: i32) -> Vec<Option<BiomeId>> {
        let heights = self.maps.view(1, [from, z], [from + (n - 1) * step, z]);
        (0..n)
            .map(|i| {
                let x = from + i * step;
                if self.maps.land_field(x as f64, z as f64).0 < 0.0 {
                    return None;
                }
                let y = SEA_LEVEL + heights.ground_lod(x, z).max(0) / 256;
                let climate = ClimateView::over(&self.maps, [x, z], [x, z]).at(x, z);
                let bend = bend_at(self.maps.seed(), x, z);
                Some(self.biomes.pick(&Air::at_height(&climate, y).bent(bend)))
            })
            .collect()
    }
}

#[test]
fn biomes_are_large() {
    // Walked west to east: half of all ground lies in stretches of one biome of
    // 15 km or more. The sea ends a stretch.
    const STEP: i32 = 500;
    const LEAST: i32 = 15_000 / STEP;
    // The stretches of land of each world, each on a thread of its own.
    let worlds = std::thread::scope(|s| {
        SEEDS[..4]
            .iter()
            .map(|&seed| {
                s.spawn(move || {
                    let land = Land::new(seed);
                    let mut lengths = Vec::new();
                    for z in [-300_000, -100_000, 100_000, 300_000] {
                        let row = land.row(-500_000, z, STEP, 2000);
                        let mut run = 0;
                        for (i, here) in row.iter().enumerate() {
                            run += 1;
                            if row.get(i + 1) != Some(here) {
                                if here.is_some() {
                                    lengths.push(run);
                                }
                                run = 0;
                            }
                        }
                    }
                    lengths
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|w| w.join().expect("a world"))
            .collect::<Vec<Vec<i32>>>()
    });
    let mut lengths = worlds.concat();
    let all: i32 = lengths.iter().sum();
    let long: i32 = lengths.iter().filter(|&&l| l >= LEAST).sum();
    // The stretch half of all ground lies in or above.
    lengths.sort_unstable_by(|a, b| b.cmp(a));
    let mut sum = 0;
    let middle = lengths.iter().find(|&&l| {
        sum += l;
        2 * sum >= all
    });
    eprintln!(
        "biomes: {long} of {all} samples in stretches of 15 km; the middle stretch {} m",
        middle.copied().unwrap_or(0) * STEP
    );
    assert!(all > 8_000, "only {all} samples of land");
    assert!(2 * long >= all, "{long} of {all}");
}

#[test]
fn every_biome_occurs() {
    // 0.5% of the land in each of eight worlds. The swamp comes with the water beside the
    // ground: every fourth place whose air is wet enough for one is asked with its rivers.
    const ASKED: i32 = 4;
    const N: i32 = 64;
    const STEP: i32 = 8_192;
    let (registry, _) = games();
    // Each world on a thread of its own, told in the order of the seeds.
    let worlds = std::thread::scope(|s| {
        SEEDS
            .iter()
            .map(|&seed| {
                let kinds = registry.all().len();
                s.spawn(move || {
                    let land = Land::new(seed);
                    let grounds = Arc::new(surfaces());
                    // (The world whose maps these are: its own seed is another number.)
                    let gen = WorldGen::with_maps(maps_seed(seed), land.maps.clone())
                        .with_biomes(grounds.clone());
                    let swamp = grounds.named("cubara:swamp").expect("a swamp");
                    let mut count = vec![0; kinds];
                    let mut wet = 0;
                    for j in 0..N {
                        let z = (j - N / 2) * STEP;
                        let row = land.row(-(N / 2) * STEP, z, STEP, N);
                        for (i, id) in (0..).zip(row).filter_map(|(i, id)| Some((i, id?))) {
                            count[id.0 as usize] += 1;
                            let x = (i - N / 2) * STEP;
                            if grounds.too_dry_for_pools(land.maps.climate_at(x, z).wet * FINE) {
                                continue;
                            }
                            wet += 1;
                            if wet % ASKED == 0 && gen.biome_at(x, z) == Some(swamp) {
                                count[id.0 as usize] -= ASKED;
                                count[swamp.0 as usize] += ASKED;
                            }
                        }
                    }
                    count
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|w| w.join().expect("a world"))
            .collect::<Vec<Vec<i32>>>()
    });
    let mut missing = Vec::new();
    for (seed, count) in SEEDS.iter().zip(worlds) {
        let all: i32 = count.iter().sum();
        let shares: Vec<String> = count
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                format!(
                    "{} {:.1}",
                    &registry.all()[i].name[7..],
                    100.0 * c as f64 / all as f64
                )
            })
            .collect();
        eprintln!("seed {seed}: {all} land, {}", shares.join(", "));
        let rare = (0..).zip(count).filter(|&(_, c)| c * 200 < all);
        missing.extend(rare.map(|(i, c): (usize, i32)| (seed, &registry.all()[i].name, c, all)));
    }
    assert!(missing.is_empty(), "too little of {missing:?}");
}

#[test]
fn the_lines_on_a_mountain() {
    // The table of §4.3: warmth at sea level, the half-swing inland and on a
    // coast, and where trees stop, where it is white all summer and where in
    // winter, in blocks above the sea (`None`: the line lies under the sea).
    type Lines = [Option<i32>; 3];
    #[rustfmt::skip]
    let table: [(i32, i32, Lines, i32, Lines); 8] = [
        (-500, 1845, [Some(230), Some(730), None], 525, [None, None, None]),
        (0, 1845, [Some(560), Some(1060), None], 525, [None, Some(180), None]),
        (500, 1845, [Some(890), Some(1390), None], 525, [Some(10), Some(510), None]),
        (1000, 1845, [Some(1230), Some(1730), None], 525, [Some(350), Some(850), Some(150)]),
        (1450, 1845, [Some(1530), Some(2030), None], 525, [Some(650), Some(1150), Some(450)]),
        (2000, 1624, [Some(1750), Some(2250), Some(90)], 462, [Some(970), Some(1470), Some(860)]),
        (2700, 738, [Some(1620), Some(2120), Some(1140)], 210, [Some(1270), Some(1770), Some(1500)]),
        (1450, 525, [Some(650), Some(1150), Some(450)], 525, [Some(650), Some(1150), Some(450)]),
    ];
    let (registry, biomes) = games();
    // The last block above the sea at which `holds`, if the sea's own does.
    let line = |holds: &dyn Fn(i32) -> bool| {
        holds(SEA_LEVEL).then(|| {
            (SEA_LEVEL..SEA_LEVEL + 5_000)
                .take_while(|&y| holds(y))
                .count() as i32
                - 1
        })
    };
    let close = |got: Option<i32>, want: Option<i32>| match (got, want) {
        (Some(g), Some(w)) => (g - w).abs() <= 10,
        (g, w) => g == w,
    };
    for (t_sl, inland, lines_in, coast, lines_coast) in table {
        for (amp, want) in [(inland, lines_in), (coast, lines_coast)] {
            let c = climate(t_sl, amp, 500);
            let bare = |y| {
                let biome = name(&registry, biomes.pick(&Air::at_height(&c, y)));
                biome == "cubara:alpine_meadow" || biome == "cubara:tundra"
            };
            let got = [
                line(&|y| !bare(y)),
                line(&|y| c.t_at(y) + c.amp >= 250),
                line(&|y| c.t_at(y) - c.amp >= 250),
            ];
            for k in 0..3 {
                assert!(
                    close(got[k], want[k]),
                    "{t_sl} with swing {amp}: line {k} at {:?}, not {:?}",
                    got[k],
                    want[k]
                );
            }
        }
    }
    // One swing at every height: the ground's height adds nothing, and on a dry
    // coast and inland it is the sum the table was worked out with.
    for (seed, c) in [(1000, 0.0), (2000, 0.5), (3000, 0.5)] {
        let low = at_point(ClimateRules::BIOMES, seed, 0, 0, c, 0, 0);
        let high = at_point(ClimateRules::BIOMES, seed, 0, 0, c, 3000 * 256, 0);
        assert_eq!(low, high, "seed {seed}: the swing grows with height");
    }
    // The water's evaporation falls with height as the climate does: a place at
    // 900 blocks loses what a place at the sea's level with its temperature
    // loses, under the same rain.
    for h in [300.0, 900.0, 1500.0] {
        let t = climate(2000, 0, 500).t_at(SEA_LEVEL + h as i32) as f64 / 100.0;
        let (a, b) = (runoff(0.3, 20.0, h, LAPSE), runoff(0.3, t, h, 0));
        assert!(
            (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9,
            "at {h}: {a:?} against {b:?}"
        );
    }
}

#[test]
fn the_nearest_biome_wins() {
    let games = registry(&assets().join("biomes"));
    // Two points of its own, named so that the order of the names is not the
    // order of the files.
    let dir = std::env::temp_dir().join(format!("cubara-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (file, biome, at) in [
        ("1", "b:warm", "Climate(t: 2000, wet: 400)"),
        ("2", "a:wet", "Climate(t: 1600, wet: 500)"),
        ("3", "c:above", "AboveTheTrees"),
        ("4", "d:cold", "TooColdForTrees"),
    ] {
        let text = format!(
            "Biome(name: \"{biome}\", at: {at}, ground: (top: \"cubara:grass\", sub: \
             \"cubara:soil\", sub_depth: 1), patch: None, bed: \"cubara:stone\", \
             trees: (share: 0, mix: []))"
        );
        std::fs::write(dir.join(format!("{file}.ron")), text).unwrap();
    }
    let two = registry(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    let biomes = Biomes::new(&two);
    let at = |t, wet, bend| {
        let air = Air::at_height(&climate(t, 500, wet), SEA_LEVEL).bent(bend);
        name(&two, biomes.pick(&air)).to_string()
    };
    let flat = Bend::default();
    // One degree weighs as much as 25 per-mille.
    assert_eq!(at(1650, 420, flat), "a:wet");
    assert_eq!(at(2000, 490, flat), "b:warm");
    // Equal: the first by name.
    assert_eq!(at(1800, 450, flat), "a:wet");
    // The bend decides where nothing else does.
    assert_eq!(at(1800, 450, Bend { t: 1, ..flat }), "b:warm");
    // Where trees end: meadow if they would grow here at the sea's level,
    // tundra if not.
    let cold = |t_sl, y| {
        let air = Air::at_height(&climate(t_sl, 500, 500), SEA_LEVEL + y);
        name(&two, biomes.pick(&air)).to_string()
    };
    assert_eq!(cold(1000, 400), "c:above");
    assert_eq!(cold(400, 0), "d:cold");
    // Under the sea's level the climate is the sea's.
    assert_eq!(cold(400, -1000), "d:cold");
    // Every biome with a climate wins at its own point.
    let biomes = Biomes::new(&games);
    for biome in games.all() {
        if let BiomePoint::Climate { t, wet } = biome.at {
            let won = biomes.pick(&Air::at_height(&climate(t, 2000, wet), SEA_LEVEL));
            assert_eq!(name(&games, won), biome.name);
        }
    }
}

#[test]
fn a_new_biome_is_one_file() {
    let dir = std::env::temp_dir().join(format!("cubara-biomes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for entry in std::fs::read_dir(assets().join("biomes")).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, dir.join(path.file_name().unwrap())).unwrap();
    }
    std::fs::write(
        dir.join("bamboo.ron"),
        "Biome(name: \"cubara:bamboo\", at: Climate(t: 2900, wet: 990), ground: (top: \
         \"cubara:grass\", sub: \"cubara:soil\", sub_depth: 2), patch: None, bed: \
         \"cubara:soil\", trees: (share: 900, mix: [(\"cubara:oak\", 1)]))",
    )
    .unwrap();
    let more = registry(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(more.all().len(), games().0.all().len() + 1);
    let biomes = Biomes::new(&more);
    let won = biomes.pick(&Air::at_height(&climate(2900, 500, 990), SEA_LEVEL));
    assert_eq!(name(&more, won), "cubara:bamboo");
}

#[test]
fn the_bend_is_small_and_without_steps() {
    let (mut most, mut step) = ([0; 2], [0; 3]);
    for seed in SEEDS {
        for z in [-90_001, 7, 40_000] {
            let mut last = bend_at(seed, -3_000, z);
            for x in -2_999..3_000 {
                let b = bend_at(seed, x, z);
                let by = [b.t - last.t, b.wet - last.wet, b.patch - last.patch];
                step = std::array::from_fn(|k| step[k].max(by[k].abs()));
                most = [most[0].max(b.t.abs()), most[1].max(b.wet.abs())];
                last = b;
            }
        }
    }
    let of = |v: i32| f64::from(v) / f64::from(FINE);
    eprintln!(
        "bend: at most {:.1} and {:.1}, from one column to the next {:.2}, {:.2} and {}",
        of(most[0]),
        of(most[1]),
        of(step[0]),
        of(step[1]),
        step[2]
    );
    // The points are 8 blocks apart and mixed: taken as they are, one column would stand
    // out of its row by eight times as much.
    assert!(
        of(step[0]) <= 0.5 && of(step[1]) <= 0.2 && step[2] <= 40,
        "a step of {step:?}"
    );
    assert!(most[0] <= BEND_T * FINE && most[1] <= BEND_WET * FINE);
    assert!(most[0] >= 8 * FINE, "a bend of {} is none", of(most[0]));
}

/// **The air over a column is that of the four points round it, mixed** (§6.3): the
/// climate at the height of the land before rivers and canyons cut it, and the bend. By
/// hand, with fractions, from the maps: nothing of it may come in whole degrees or whole
/// blocks, or the borders run along the steps, and nothing may be rounded after the mix, or
/// they fray.
#[test]
fn the_air_is_mixed_from_its_four_points() {
    let gen = WorldGen::new(7).with_biomes(Arc::new(surfaces()));
    let maps = gen.maps();
    let at = |i: i32, j: i32| -> [f64; 5] {
        let [x, z] = [i * NODE, j * NODE];
        let climate = maps.climate_square(x, z).row(x, z).fine(x);
        let [t_sl, swing, wet] = climate.map(|v| f64::from(v * FINE / 16));
        let land = f64::from(maps.ground(x, z) + maps.canyon_lift(x, z)) / 256.0;
        let bend = bend_node(maps.seed(), x, z);
        let [t, wet_by, patch] = [bend.t, bend.wet, bend.patch].map(f64::from);
        let colder = f64::from(LAPSE * FINE) * land.max(0.0) / 100.0;
        // At the sea's level the bend counts more, up to half of the cold of the height.
        let more = (f64::from(BEND_SEA - 1) * t).clamp(-colder / 2.0, colder / 2.0);
        [
            t_sl - colder + t,
            t_sl + t + more,
            swing,
            wet + wet_by,
            patch,
        ]
    };
    let (mut under_way, mut high, mut lifted, mut finer) = (0, 0, 0, 0);
    for k in 0..4_000i32 {
        let [x, z] = [k * 397 % 60_000 - 30_000, k * 1_013 % 60_000 - 30_000];
        let [i, j] = [x, z].map(|v| v.div_euclid(NODE));
        let [u, v] = [x - i * NODE, z - j * NODE].map(|v| f64::from(v) / f64::from(NODE));
        let near = [at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1)];
        let air = gen.air_at(x, z);
        let made = [air.t, air.t_sl, air.swing, air.wet, air.patch];
        for (f, made) in made.into_iter().enumerate() {
            let want = near[0][f] * (1.0 - u) * (1.0 - v)
                + near[1][f] * u * (1.0 - v)
                + near[2][f] * (1.0 - u) * v
                + near[3][f] * u * v;
            // The cold of the height and its half are rounded to a sixteenth at the points,
            // the patches' value to a whole after the mix, and nothing else.
            let sixteenth = f64::from(FINE / 16);
            let most = [sixteenth, sixteenth, 0.0, 0.0, 0.5][f];
            assert!(
                (f64::from(made) - want).abs() <= most + 1e-3,
                "field {f} at {x}, {z}: {made} for {want}"
            );
        }
        under_way += i32::from(u > 0.0 && v > 0.0);
        high += i32::from(air.t_sl - air.t > FINE * 100);
        lifted += i32::from(maps.canyon_lift(x, z) > 0);
        // The points are made of sixteenths of the climate's units: in whole units a border
        // would run along their steps.
        let climate = maps.climate_square(x, z).row(x, z).fine(x);
        finer += i32::from(climate.iter().any(|v| v % 16 != 0));
    }
    eprintln!("{under_way} between points, {high} high, {lifted} on a canyon's land");
    assert!(under_way > 2_000 && high > 100 && lifted > 20);
    assert!(finer > 2_000, "the climate comes in whole units: {finer}");
}

/// A patch of a land lies over the share of it its file says (§7.1), whatever the share.
#[test]
fn a_patch_has_its_share() {
    const COLUMNS: i32 = 60_000;
    let values: Vec<i32> = (0..COLUMNS)
        .map(|k| {
            // One column in each square of 512, each at another place in it.
            let [i, j] = [k % 245 - 122, k / 245 - 122];
            bend_at(77, i * 512 + k * 37 % 512, j * 512 + k * 101 % 512).patch
        })
        .collect();
    for share in [100, 180, 250, 333, 500, 700, 900] {
        let over = patch_over(share);
        let under = values.iter().filter(|&&v| v > over).count() as f64;
        let got = 1000.0 * under / f64::from(COLUMNS);
        eprintln!("a share of {share}: {got:.0}");
        assert!((got - f64::from(share)).abs() <= 20.0, "{share}: {got}");
    }
}

#[test]
fn a_biome_is_the_same_from_every_question() {
    let (_, biomes) = games();
    let plain = WorldGen::new(7);
    assert_eq!(plain.biome_at(0, 0), None, "biomes without a table of them");
    let gen = plain.clone().with_biomes(Arc::new(surfaces()));
    assert_eq!(gen.maps().seed(), maps_seed(7));
    // The game's maps have the lands' climate already, and are the same ones; the land as
    // it was before them has its own.
    assert_eq!(gen.maps().climate_rules(), ClimateRules::BIOMES);
    assert!(
        Arc::ptr_eq(plain.maps(), gen.maps()),
        "the game's maps made twice"
    );
    let before = gen.maps().before_the_lands();
    assert_eq!(before.climate_rules(), ClimateRules::AS_BUILT);
    // A chunk's generator, one column alone and a far patch's, over squares whose edge
    // lies across two kept squares of the climate, the second with a border in it.
    let (border, _) = places::border_of_two_lands(&gen).expect("a border");
    let mut met = std::collections::BTreeSet::new();
    for middle in [[KEPT_SIDE, 0], border] {
        let (min, max) = (middle.map(|v| v - 32), middle.map(|v| v + 31));
        let tiled = gen.tiled(min, max);
        let far = gen.lod(16, min, max);
        for x in (min[0]..=max[0]).step_by(3) {
            for z in (min[1]..=max[1]).step_by(3) {
                let air = gen.air_at(x, z);
                assert_eq!(tiled.air_at(x, z), air, "in a chunk at {x}, {z}");
                assert_eq!(far.air_at(x, z), air, "far at {x}, {z}");
                let want = biomes.pick(&air);
                met.insert(want);
                for (from, gen) in [("alone", &gen), ("in a chunk", &tiled), ("far", &far)] {
                    assert_eq!(gen.biome_at(x, z), Some(want), "{from} at {x}, {z}");
                }
            }
        }
    }
    assert!(met.len() > 1, "only {met:?}");
}

#[test]
fn the_kept_climate_is_the_climate() {
    let maps = Maps::new(5).with_biomes();
    let kept = KeptClimate::default();
    // More squares than are kept, and back to the first.
    let columns = (0..80).map(|k| (k * KEPT_SIDE + 17, -k * 3 - 1));
    for (x, z) in columns.clone().chain(columns) {
        let want = ClimateView::over(&maps, [x, z], [x, z]).at(x, z);
        assert_eq!(kept.at(&maps, x, z), want, "at {x}, {z}");
        assert_eq!(maps.climate_at(x, z), want, "at {x}, {z}");
    }
}

/// The switch of the biomes makes its generator anew, and its maps: the caves stay as they
/// were, and so do the canyons' floors.
#[test]
fn biomes_keep_the_caves_and_the_floors() {
    let surfaces = Arc::new(surfaces());
    let plain = WorldGen::new(7);
    let with = plain.clone().with_biomes(surfaces.clone());
    assert!(with.cracks.is_some(), "the game's caves are gone");
    let with = plain.without_caves().with_biomes(surfaces);
    assert!(with.cracks.is_none(), "caves where there were none");

    for floors in [Floors::Valley, Floors::Drawn, Floors::All(FloorKind::Dry)] {
        let before = Maps::with_canyon_floors(7, floors).before_the_lands();
        assert_eq!(before.floors(), floors);
        assert_eq!(before.with_biomes().floors(), floors);
    }
}

/// **A fresh generator is the same world's** (`WorldGen::fresh`): whatever the world is
/// switched to it has, and nothing of the job it was asked of. A client's copy of a
/// world and the far terrain are made by it; made over the maps alone they had caves
/// and grass where their world has none.
#[test]
fn a_fresh_generator_is_of_the_same_world() {
    let plain = WorldGen::new(7);
    let worlds = [
        ("the game's", plain.clone()),
        ("without caves", plain.without_caves()),
        ("with biomes", plain.with_biomes(Arc::new(surfaces()))),
        ("the old land", WorldGen::over_test_land(7)),
        ("the old land's", WorldGen::over_test_land(7).with_cracks()),
    ];
    for (name, world) in worlds {
        let (min, max) = ([0, 0], [63, 63]);
        for asked in [
            world.clone(),
            world.tiled(min, max).remembering(),
            world.lod(32, min, max),
        ] {
            let made = asked.fresh();
            assert_eq!(made.seed(), world.seed(), "{name}");
            assert!(Arc::ptr_eq(made.maps(), world.maps()), "{name}: its maps");
            assert_eq!(made.on_test_land(), world.on_test_land(), "{name}");
            assert_eq!(made.cracks.is_some(), world.cracks.is_some(), "{name}");
            let table = |gen: &WorldGen| gen.surfaces().map(Arc::as_ptr);
            assert_eq!(table(&made), table(&world), "{name}: its grounds");
            let views = [
                made.lod.is_some(),
                made.tile.is_some(),
                made.rivers.is_some(),
                made.canyon.is_some(),
                made.columns.is_some(),
                Arc::ptr_eq(&made.scratch, &world.scratch),
            ];
            assert_eq!(views, [false; 6], "{name}: a job's views");
        }
    }
}

/// **Where a box of climates is certain, no bend changes the answer** (§6.3): a
/// chunk that asks once rests on it. Asked close round every point and border of
/// the game's table, with the strongest bends.
#[test]
fn what_is_certain_holds_under_every_bend() {
    let biomes = games().1;
    let (t, wet) = (BEND_T * FINE, BEND_WET * FINE);
    let bends = [(-t, -wet), (-t, wet), (t, -wet), (t, wet)];
    let bends = bends.map(|(t, wet)| Bend { t, wet, patch: 0 });
    let mut certain = 0;
    let heights = [0, 40, 200].map(|up| SEA_LEVEL + up);
    for (t_sl, y) in (-2_000..3_000)
        .step_by(20)
        .flat_map(|t| heights.map(|y| (t, y)))
    {
        for wetness in (0..1_000).step_by(5) {
            let at = Air::at_height(&climate(t_sl, 800, wetness), y);
            let Some(one) = biomes.certain(&Air::whatever_the_bend([at; 2])) else {
                continue;
            };
            certain += 1;
            for bend in bends {
                assert_eq!(
                    biomes.pick(&at.bent(bend)),
                    one,
                    "{t_sl} and {wetness} at {y}, bent by {bend:?}"
                );
            }
        }
    }
    assert!(certain > 10_000, "{certain} boxes were certain");
}

/// **The belt of meadow between the last trees and the tundra** (§6.2, §6.3): no bend shuts
/// it on high land, and no bend lays one by the sea. How wide it is, in centi-degrees of the
/// warmth at the sea's level, is what the height makes colder and what the bend adds to it.
#[test]
fn no_meadow_lies_by_the_sea_and_no_belt_of_it_is_shut() {
    let (registry, biomes) = games();
    for up in [0, 40, 200] {
        let colder = LAPSE * up / 100;
        for t in [-BEND_T, -20, -5, 0, 5, 20, BEND_T] {
            let bend = Bend {
                t: t * FINE,
                ..Bend::default()
            };
            let wide = (-2_000..2_000)
                .map(|t_sl| Air::at_height(&climate(t_sl, 500, 500), SEA_LEVEL + up))
                .filter(|air| {
                    let land = biomes.pick(&air.bent(bend));
                    name(&registry, land) == "cubara:alpine_meadow"
                })
                .count() as i32;
            let more = ((BEND_SEA - 1) * t).clamp(-colder / 2, colder / 2);
            assert_eq!(wide, colder + more, "{up} blocks up, bent by {t}");
        }
    }
}
