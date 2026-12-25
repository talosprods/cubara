//! A film of water let out of a river: a tool for one evening, not for main.
//!
//! `cubara --clip DIR [--place N] [--eye-back F] [--eye-side F] [--eye-up F] [--seconds S]
//! [--fps F] [--size WxH] [--stills]`: finds the river banks with the longest way down
//! behind them, digs through the N-th, and writes a picture a frame.

use std::sync::Arc;

use cubara_server::Server;
use cubara_voxel::{BlockId, ChunkCoord, FixedVec3};
use cubara_world::{TerrainBlocks, World, WorldGen, SEA_LEVEL};

type Cell = [i32; 3];

/// A bank with lower land behind it.
#[derive(Clone, Copy, Debug)]
struct Bank {
    river: [i32; 2],
    side: [i32; 2],
    top: i32,
    /// Blocks of bank from the river to the open.
    wide: i32,
    drop: i32,
}

impl Bank {
    fn at(&self, steps: i32) -> [i32; 2] {
        [
            self.river[0] + self.side[0] * steps,
            self.river[1] + self.side[1] * steps,
        ]
    }
}

fn rings(step: i32, rings: i32) -> impl Iterator<Item = (i32, i32)> {
    let ring = |r: i32| (-r..=r).flat_map(move |k| [[k, -r], [k, r], [-r, k], [r, k]]);
    (0..=rings)
        .flat_map(ring)
        .map(move |[i, j]| (i * step, j * step))
}

fn banks(gen: &WorldGen, reach: i32) -> Vec<Bank> {
    let mut found: Vec<Bank> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (x, z) in rings(6, reach / 6) {
        if !seen.insert((x, z)) {
            continue;
        }
        let Some(_) = gen.column(x, z).water_top.filter(|&t| t > SEA_LEVEL) else {
            continue;
        };
        for side in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let at = |k: i32| [x + side[0] * k, z + side[1] * k];
            let water = |k: i32| gen.column(at(k)[0], at(k)[1]).water_top;
            let Some(last) = (0..24).find(|&k| water(k + 1).is_none()) else {
                continue;
            };
            let top = water(last).expect("still in the river");
            if top <= SEA_LEVEL {
                continue;
            }
            let ground = |k: i32| {
                let [x, z] = at(last + k);
                let c = gen.column(x, z);
                c.water_top.is_none().then_some(c.surface)
            };
            let Some(wide) = (1..=4).find(|&k| ground(k + 1).is_some_and(|s| s < top)) else {
                continue;
            };
            if (1..=wide).any(|k| ground(k).is_none_or(|s| s < top || s > top + 4)) {
                continue;
            }
            let open = ground(wide + 1).expect("found above");
            found.push(Bank {
                river: at(last),
                side,
                top,
                wide,
                drop: top - open,
            });
        }
    }
    found.sort_by_key(|b| (-b.drop.min(6), b.wide, b.river));
    let mut apart: Vec<Bank> = Vec::new();
    for b in found {
        let far = |o: &Bank| {
            (o.river[0] - b.river[0])
                .abs()
                .max((o.river[1] - b.river[1]).abs())
                > 20
        };
        if apart.iter().all(far) {
            apart.push(b);
        }
    }
    apart
}

/// Banks of a full river with flat ground behind them, for a hole beside it: the last block
/// of the bank stays until the hole is dug.
fn flat_banks(gen: &WorldGen, reach: i32) -> Vec<Bank> {
    let mut found: Vec<Bank> = Vec::new();
    for (x, z) in rings(6, reach / 6) {
        let river = gen.column(x, z);
        if river.water_top.is_none_or(|t| t <= SEA_LEVEL) {
            continue;
        }
        for side in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let at = |k: i32, aside: i32| {
                [
                    x + side[0] * k + side[1] * aside,
                    z + side[1] * k + side[0] * aside,
                ]
            };
            let column = |k: i32, aside: i32| gen.column(at(k, aside)[0], at(k, aside)[1]);
            let Some(last) = (0..24).find(|&k| column(k + 1, 0).water_top.is_none()) else {
                continue;
            };
            let own = column(last, 0);
            let Some(top) = own.water_top.filter(|&t| t > SEA_LEVEL) else {
                continue;
            };
            let flat = (1..=8).all(|k| {
                (-4..=4).all(|aside| {
                    let c = column(last + k, aside);
                    c.water_top.is_none() && (top..=top + 1).contains(&c.surface)
                })
            });
            if own.fill16 < 14 || !flat {
                continue;
            }
            let bank = Bank {
                river: at(last, 0),
                side,
                top,
                wide: 1,
                drop: last,
            };
            let far = |o: &Bank| {
                (o.river[0] - bank.river[0])
                    .abs()
                    .max((o.river[1] - bank.river[1]).abs())
                    > 48
            };
            if found.iter().all(far) {
                found.push(bank);
            }
        }
    }
    found.sort_by_key(|b| -b.drop);
    found
}

/// A hole of five by five beside the river, and the block between the two last.
fn hole(server: &Server, blocks: TerrainBlocks, gen: &WorldGen, bank: Bank) -> Vec<Cell> {
    let mut cells: Vec<[i32; 2]> = Vec::new();
    for k in (2..=6).rev() {
        let row: Vec<i32> = if k % 2 == 0 {
            (-2..=2).collect()
        } else {
            (-2..=2).rev().collect()
        };
        cells.extend(row.into_iter().map(|aside| [k, aside]));
    }
    cells.push([1, 0]);
    let mut digs: Vec<Cell> = Vec::new();
    for [k, aside] in cells {
        let [x, z] = bank.at(k);
        let [x, z] = [x + bank.side[1] * aside, z + bank.side[0] * aside];
        let surface = gen.column(x, z).surface;
        digs.extend((bank.top..=surface + 1).rev().map(|y| [x, y, z]));
    }
    digs.retain(|&[x, y, z]| server.world.is_solid_at(x, y, z, blocks));
    digs
}

fn flag(args: &[String], name: &str) -> Option<String> {
    let at = args.iter().position(|a| a == name)?;
    args.get(at + 1).cloned()
}

pub fn run(args: &[String]) {
    let number = |name: &str, default: f32| {
        flag(args, name).map_or(default, |t| t.parse().expect("a number"))
    };
    let dir = flag(args, "--clip").expect("a folder");
    std::fs::create_dir_all(&dir).expect("the folder");
    let mut server = Server::new();
    server.open(std::path::Path::new("cubara-nonexistent-clip-fixture"));
    if let Some(seed) = flag(args, "--seed") {
        server.new_world(seed.parse().expect("a number"));
    }
    let who = server.local.expect("a local client");
    let blocks: TerrainBlocks = server.terrain();
    let gen = WorldGen::with_maps(server.world.seed(), Arc::clone(server.world.maps()));
    if let Some(at) = flag(args, "--columns") {
        let at: Vec<i32> = at.split(',').map(|n| n.parse().expect("x,z,r")).collect();
        let [x, z, r] = at[..] else { panic!("x,z,r") };
        println!("each column: its surface, or the top of its water, its sixteenths and its flow");
        for dz in -r..=r {
            let line: Vec<String> = (-r..=r)
                .map(|dx| {
                    let c = gen.column(x + dx, z + dz);
                    match c.water_top {
                        Some(t) => format!("[{t}:{:02}:{}:{}]", c.fill16, c.flow, t - c.surface),
                        None => format!(" {:^10} ", c.surface),
                    }
                })
                .collect();
            println!("{:>6} {}", z + dz, line.join(" "));
        }
        return;
    }
    let breach = number("--breach", 1.0) as i32;
    let reach = number("--reach", 2400.0) as i32;
    let a_hole = args.iter().any(|a| a == "--hole");
    let found: Vec<Bank> = if args.iter().any(|a| a == "--spring") {
        stairs(&server, blocks, &gen, reach, args.iter().any(|a| a == "--fall"))
    } else if a_hole {
        let found = flat_banks(&gen, reach);
        for (n, b) in found.iter().take(24).enumerate() {
            log::info!("BANK {n}: a river {} wide, {b:?}", b.drop + 1);
        }
        found
    } else {
        let mut tried: Vec<(Ran, Bank)> = banks(&gen, reach)
            .into_iter()
            .take(number("--tries", 600.0) as usize)
            .map(|b| (trial(&mut server, who, blocks, &gen, b, breach), b))
            .collect();
        log::info!("{} banks tried", tried.len());
        tried.sort_by_key(|(ran, b)| (-ran.down * ran.water.min(200) as i32, b.river));
        for (n, (ran, b)) in tried.iter().take(24).enumerate() {
            log::info!(
                "BANK {n}: {} blocks, {} down, {} s, {b:?}",
                ran.water,
                ran.down,
                ran.seconds
            );
        }
        tried.into_iter().map(|(_, b)| b).collect()
    };
    let stills = args.iter().any(|a| a == "--stills");
    let places: Vec<usize> = match flag(args, "--place") {
        Some(list) => list
            .split(',')
            .map(|n| n.parse().expect("a place"))
            .collect(),
        None => (0..6.min(found.len())).collect(),
    };
    for n in places {
        let Some(&bank) = found.get(n) else {
            break;
        };
        film(
            &mut server,
            who,
            blocks,
            &gen,
            bank,
            n,
            &dir,
            stills,
            breach,
            &number,
            args,
        );
        if !stills {
            break;
        }
    }
}

/// What a breach does.
#[derive(Clone, Copy, Debug)]
struct Ran {
    /// Blocks of water when it has come to rest, how far down the lowest lies, and when.
    water: usize,
    down: i32,
    seconds: u64,
}

/// The blocks to dig: out of the bank from the open side to the river, `breach` columns
/// beside each other where the river runs along them, each column from its top down.
fn digs(
    server: &Server,
    blocks: TerrainBlocks,
    gen: &WorldGen,
    bank: Bank,
    breach: i32,
) -> Vec<Cell> {
    let mut digs: Vec<Cell> = Vec::new();
    for row in 0..breach {
        let aside = if row % 2 == 0 {
            row / 2
        } else {
            -(row + 1) / 2
        };
        let beside = |k: i32| {
            let [x, z] = bank.at(k);
            [x + bank.side[1] * aside, z + bank.side[0] * aside]
        };
        let wet = |k: i32| {
            let [x, z] = beside(k);
            gen.column(x, z).water_top
        };
        let Some(first) = (-2..=2).find(|&k| wet(k).is_some() && wet(k + 1).is_none()) else {
            continue;
        };
        for k in (first + 1..=bank.wide).rev() {
            let [x, z] = beside(k);
            let surface = gen.column(x, z).surface;
            digs.extend((bank.top..=surface + 1).rev().map(|y| [x, y, z]));
        }
    }
    digs.retain(|&[x, y, z]| server.world.is_solid_at(x, y, z, blocks));
    digs
}

fn trial(
    server: &mut Server,
    who: cubara_sim::PlayerId,
    blocks: TerrainBlocks,
    gen: &WorldGen,
    bank: Bank,
    breach: i32,
) -> Ran {
    let [x, z] = bank.river;
    server.sim.player_mut(who).pos = FixedVec3::from_blocks(x, bank.top + 2, z);
    let digs = digs(server, blocks, gen, bank, breach);
    let was: Vec<_> = digs
        .iter()
        .map(|&[x, y, z]| server.world.block_at(x, y, z, blocks))
        .collect();
    let run = |server: &mut Server| {
        let mut ticks = 0;
        while server.world.fluids().next_due().is_some() && ticks < 3_600 {
            server.sim.tick += 1;
            server.tick_world();
            ticks += 1;
        }
        server.drain_effects_for(who);
        ticks
    };
    for &p in &digs {
        server.set_block(p, BlockId::AIR);
    }
    let ticks = run(server);
    let made = |p: &Cell| gen.column(p[0], p[2]).water_top.is_none_or(|t| p[1] > t);
    let water: Vec<Cell> = server
        .world
        .edits()
        .filter(|&(p, b)| blocks.is_water(b) && made(&p))
        .map(|(p, _)| p)
        .collect();
    let lowest = water.iter().map(|p| p[1]).min().unwrap_or(bank.top);
    for (&p, &b) in digs.iter().zip(&was) {
        server.set_block(p, b);
    }
    run(server);
    Ran {
        water: water.len(),
        down: bank.top - lowest,
        seconds: ticks / 60,
    }
}

#[allow(clippy::too_many_arguments)]
fn film(
    server: &mut Server,
    who: cubara_sim::PlayerId,
    blocks: TerrainBlocks,
    gen: &WorldGen,
    bank: Bank,
    n: usize,
    dir: &str,
    stills: bool,
    breach: i32,
    number: &dyn Fn(&str, f32) -> f32,
    args: &[String],
) {
    if let Some(eyes) = flag(args, "--eyes") {
        return looks(
            server, who, blocks, gen, bank, n, dir, &eyes, breach, number, args,
        );
    }
    let [hx, hz] = bank.at(bank.wide);
    let hole = glam::Vec3::new(hx as f32 + 0.5, bank.top as f32 + 0.5, hz as f32 + 0.5);
    let ahead = glam::Vec3::new(bank.side[0] as f32, 0.0, bank.side[1] as f32);
    let across = glam::Vec3::new(-ahead.z, 0.0, ahead.x);
    let (back, up) = (number("--eye-back", 16.0), number("--eye-up", 6.0));
    let clear = |side: f32| {
        let eye = hole + ahead * back + across * side + glam::Vec3::Y * up;
        let ground = gen
            .column(eye.x.floor() as i32, eye.z.floor() as i32)
            .surface;
        let way = hole - eye;
        let hit = server
            .world
            .raycast(eye.to_array(), way.to_array(), way.length(), blocks);
        let free = hit.map_or(way.length(), |h| {
            (glam::Vec3::from(h.block.map(|v| v as f32 + 0.5)) - eye).length()
        });
        (eye.y > ground as f32 + 2.0, way.length() - free, eye)
    };
    let wanted = number("--eye-side", 9.0);
    let eye = [wanted, -wanted, wanted * 0.5, -wanted * 0.5, 0.0]
        .into_iter()
        .map(clear)
        .filter(|(open, ..)| *open)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((_, hidden, eye)) = eye else {
        log::warn!("BANK {n}: no eye in the open");
        return;
    };
    let aim = hole + ahead * number("--aim", 5.0) - glam::Vec3::Y * number("--aim-down", 2.0);
    let look = (aim - eye).normalize();
    log::info!("BANK {n}: {bank:?} from {eye:?} looking {look:?}, {hidden:.1} blocks hidden");
    let size = flag(args, "--size")
        .and_then(|s| crate::bench::parse_size(&s))
        .unwrap_or((1280, 720));
    let fps = number("--fps", 15.0) as u32;
    let flight = crate::flight::Flight {
        hour: crate::day::parse_time(&flag(args, "--time").unwrap_or("10:30".into())).map(
            |share| crate::day::Moment { days: f64::from(share), seed: server.world.seed(), sky: None },
        ),
        start: eye.to_array(),
        look: look.to_array(),
        speed: 0.0,
        seconds: 1.0,
        fps: 60,
        every: 0.0,
        size,
        quality: crate::far_streaming::FarQuality::High,
        far_quad_scale: 1.0,
        far_trees: true,
        morph: true,
        transition: cubara_render::Transition::Dither,
        swap_fade: cubara_render::FADE,
        rings: crate::ring_schedule::Rings::default(),
    };
    let Some(mut s) = crate::flight::Streamed::new(&flight, true) else {
        log::error!("no GPU");
        return;
    };
    server.sim.player_mut(who).pos = FixedVec3::from_f32([eye.x, eye.y, eye.z]);
    server.refresh_views();
    server.drain_effects_for(who);
    let digs = if args.iter().any(|a| a == "--hole") {
        self::hole(server, blocks, gen, bank)
    } else {
        digs(server, blocks, gen, bank, breach)
    };
    let settle_and_write = |s: &mut crate::flight::Streamed, server: &mut Server, name: String| {
        let mut changed = std::collections::BTreeSet::new();
        for told in server.drain_effects_for(who) {
            for (p, _) in told.edits() {
                changed.extend(cubara_world::mesh::chunks_affected_by_edit(p));
            }
        }
        s.world = Arc::new(World::clone(&server.world));
        let changed: Vec<ChunkCoord> = changed.into_iter().collect();
        s.nodes.invalidate(&s.world, &changed);
        s.settle(&flight, eye.to_array());
        let frame = s.renderer.read_frame().expect("a frame");
        image::save_buffer(
            format!("{dir}/{name}.png"),
            &frame.pixels,
            frame.width,
            frame.height,
            image::ExtendedColorType::Rgba8,
        )
        .expect("written");
    };
    if stills {
        settle_and_write(&mut s, server, format!("bank{n}-a"));
        for &[x, y, z] in &digs {
            server.set_block([x, y, z], BlockId::AIR);
        }
        for _ in 0..600 {
            server.sim.tick += 1;
            server.tick_world();
        }
        settle_and_write(&mut s, server, format!("bank{n}-b"));
        let water = server
            .world
            .edits()
            .filter(|&(_, b)| blocks.is_water(b))
            .count();
        log::info!("BANK {n}: {water} blocks of water after ten seconds");
        return;
    }
    let (still, dig_every) = (number("--still", 1.0), number("--dig-every", 0.45));
    let frames = (number("--seconds", 16.0) * fps as f32) as usize;
    let ticks = 60 / fps as u64;
    let mut dug = 0;
    for frame in 0..frames {
        let t = frame as f32 / fps as f32;
        while dug < digs.len() && t >= still + dug as f32 * dig_every {
            server.set_block(digs[dug], BlockId::AIR);
            dug += 1;
        }
        for _ in 0..if frame == 0 { 0 } else { ticks } {
            server.sim.tick += 1;
            server.tick_world();
        }
        settle_and_write(&mut s, server, format!("f{frame:04}"));
    }
    let water = server
        .world
        .edits()
        .filter(|&(_, b)| blocks.is_water(b))
        .count();
    log::info!(
        "BANK {n}: {water} blocks of water at the end, {} dug",
        digs.len()
    );
}

/// The water when it has run for a while, from several eyes: `--eyes
/// NAME:back/side/up/aim/aim_down,...`, each a still at `--clock` or, with
/// `--seconds`, as many frames of the clock alone.
#[allow(clippy::too_many_arguments)]
fn looks(
    server: &mut Server,
    who: cubara_sim::PlayerId,
    blocks: TerrainBlocks,
    gen: &WorldGen,
    bank: Bank,
    n: usize,
    dir: &str,
    eyes: &str,
    breach: i32,
    number: &dyn Fn(&str, f32) -> f32,
    args: &[String],
) {
    let [hx, hz] = bank.at(bank.wide);
    let hole = glam::Vec3::new(hx as f32 + 0.5, bank.top as f32 + 0.5, hz as f32 + 0.5);
    let ahead = glam::Vec3::new(bank.side[0] as f32, 0.0, bank.side[1] as f32);
    let across = glam::Vec3::new(-ahead.z, 0.0, ahead.x);
    server.sim.player_mut(who).pos = FixedVec3::from_f32((hole + glam::Vec3::Y * 4.0).to_array());
    server.refresh_views();
    let spring = args.iter().any(|a| a == "--spring");
    let digs = if spring {
        Vec::new()
    } else if args.iter().any(|a| a == "--hole") {
        self::hole(server, blocks, gen, bank)
    } else {
        digs(server, blocks, gen, bank, breach)
    };
    for &p in &digs {
        server.set_block(p, BlockId::AIR);
    }
    if spring {
        // Three springs beside each other on the top step: a stream.
        for aside in -1..=1 {
            let [x, z] = [
                bank.river[0] + bank.side[1] * aside,
                bank.river[1] + bank.side[0] * aside,
            ];
            server.set_block([x, gen.column(x, z).surface + 1, z], blocks.water);
        }
    }
    for _ in 0..number("--ran", 30.0) as usize * 60 {
        server.sim.tick += 1;
        server.tick_world();
    }
    server.drain_effects_for(who);
    let size = flag(args, "--size")
        .and_then(|s| crate::bench::parse_size(&s))
        .unwrap_or((1280, 720));
    let fps = number("--fps", 15.0);
    let frames = ((number("--seconds", 0.0) * fps) as usize).max(1);
    let look_of = flag(args, "--water-look").map(|t| cubara_voxel::WaterLook::parse(&t).unwrap());
    for eye in eyes.split(',') {
        let (name, at) = eye.split_once(':').expect("NAME:back/side/up/aim/aim_down");
        let at: Vec<f32> = at
            .split('/')
            .map(|v| v.parse().expect("a number"))
            .collect();
        let eye = hole + ahead * at[0] + across * at[1] + glam::Vec3::Y * at[2];
        let ground = gen
            .column(eye.x.floor() as i32, eye.z.floor() as i32)
            .surface as f32
            + 2.6;
        let eye = eye.with_y(eye.y.max(ground));
        let look = (hole + ahead * at[3] - glam::Vec3::Y * at[4] - eye).normalize();
        log::info!("BANK {n} {name}: {bank:?} from {eye:?} looking {look:?}");
        let flight = crate::flight::Flight {
            hour: crate::day::parse_time(&flag(args, "--time").unwrap_or("10:30".into())).map(
            |share| crate::day::Moment { days: f64::from(share), seed: server.world.seed(), sky: None },
        ),
            start: eye.to_array(),
            look: look.to_array(),
            speed: 0.0,
            seconds: 1.0,
            fps: 60,
            every: 0.0,
            size,
            quality: crate::far_streaming::FarQuality::High,
            far_quad_scale: 1.0,
            far_trees: true,
            morph: true,
            transition: cubara_render::Transition::Dither,
            swap_fade: cubara_render::FADE,
            rings: crate::ring_schedule::Rings::default(),
        };
        let Some(mut s) = crate::flight::Streamed::new(&flight, true) else {
            log::error!("no GPU");
            return;
        };
        if let Some(look) = look_of {
            s.renderer.set_water_look(look);
        }
        s.no_drops = args.iter().any(|a| a == "--no-drops");
        s.world = Arc::new(World::clone(&server.world));
        for frame in 0..frames {
            s.water_clock = f64::from(number("--clock", 1.0)) + frame as f64 / f64::from(fps);
            if frame == 0 {
                s.settle(&flight, eye.to_array());
            }
            for _ in 0..2 {
                s.frame(&flight, eye.to_array(), std::time::Duration::from_millis(16));
                s.finish_frame();
            }
            let shot = s.renderer.read_frame().expect("a frame");
            let path = if frames == 1 {
                format!("{dir}/{name}-{n}.png")
            } else {
                format!("{dir}/{name}-{n}-{frame:04}.png")
            };
            image::save_buffer(
                path,
                &shot.pixels,
                shot.width,
                shot.height,
                image::ExtendedColorType::Rgba8,
            )
            .expect("written");
        }
    }
}

/// Slopes for a stream from a spring on their top: down over twelve blocks in many steps, none
/// so high that it is a bare wall, and most of them low.
fn stairs(server: &Server, blocks: TerrainBlocks, gen: &WorldGen, reach: i32, fall: bool) -> Vec<Bank> {
    // The ground as it is built: a pit or a cave's mouth is not in the column.
    let real = |x: i32, z: i32, from: i32| {
        (from - 30..=from + 3)
            .rev()
            .find(|&y| server.world.is_solid_at(x, y, z, blocks))
    };
    let mut found: Vec<(i32, Bank, Vec<i32>)> = Vec::new();
    let mut most = 0;
    for (x, z) in rings(5, reach / 5) {
        let top = gen.column(x, z);
        if top.water_top.is_some() || top.surface < SEA_LEVEL + 12 {
            continue;
        }
        for side in [[1, 0], [-1, 0], [0, 1], [0, -1]] {
            let ground = |k: i32| {
                let c = gen.column(x + side[0] * k, z + side[1] * k);
                c.water_top.is_none().then_some(c.surface)
            };
            // Most of the land is flat: look at the far end first.
            if ground(12).is_none_or(|far| top.surface - far < 8) {
                continue;
            }
            let Some(line) = (0..=12).map(ground).collect::<Option<Vec<i32>>>() else {
                continue;
            };
            let steps: Vec<i32> = line.windows(2).map(|w| w[0] - w[1]).collect();
            if steps.iter().any(|s| !(0..=9).contains(s)) {
                continue;
            }
            // Three blocks wide and with room before it, as the column says.
            let as_built = (0..=12).all(|k| {
                (-2..=2).all(|aside| {
                    let (x, z) = (
                        x + side[0] * k + side[1] * aside,
                        z + side[1] * k + side[0] * aside,
                    );
                    real(x, z, gen.column(x, z).surface) == Some(gen.column(x, z).surface)
                })
            });
            if !as_built {
                continue;
            }
            let low = steps.iter().filter(|s| (1..=2).contains(*s)).count() as i32;
            let falls = steps.iter().filter(|s| **s > 2).count() as i32;
            most = most.max(low);
            let bank = Bank {
                river: [x, z],
                side,
                top: line[0],
                wide: 0,
                drop: line[0] - line[12],
            };
            let score = if fall {
                let high = steps.iter().max().copied().unwrap_or(0);
                20 * high.min(7) - 4 * falls - steps.iter().position(|s| *s == high).unwrap_or(0) as i32
            } else {
                3 * low + 2 * falls.min(3)
            };
            let near = |o: &(i32, Bank, Vec<i32>)| {
                (o.1.river[0] - x).abs().max((o.1.river[1] - z).abs()) <= 60
            };
            match found.iter().position(near) {
                Some(at) if found[at].0 < score => found[at] = (score, bank, steps),
                Some(_) => {}
                None => found.push((score, bank, steps)),
            }
        }
    }
    found.sort_by_key(|(score, b, _)| (-score, b.river));
    log::info!("BANK: {} slopes, at most {most} low steps", found.len());
    for (n, (score, b, steps)) in found.iter().take(6).enumerate() {
        log::info!("BANK {n}: stairs {score}, {steps:?}, {b:?}");
    }
    found.into_iter().map(|(_, b, _)| b).collect()
}
