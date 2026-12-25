//! Throwaway: the summits near the default world's start, drawn by the game itself.
//! cargo run --release -p cubara-server --example shots -- <dir> <which: 0 1 2 from afar, 3 foot>...
use cubara_server::Server;
use cubara_world::map::summits::Summit;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut srv = Server::new();
    srv.open(std::path::Path::new("cubara-nonexistent-spawn-fixture"));
    srv.new_world(cubara_world::DEFAULT_SEED);
    let at = srv.world_spawn().expect("a start");
    let (sx, sz) = (at.x.to_f32() as f64, at.z.to_f32() as f64);
    let maps = srv.world.maps();
    let steep = maps.steepness();
    let off = |s: &Summit| (s.x - sx).hypot(s.z - sz);
    let mut all: Vec<Summit> = (-3..3)
        .flat_map(|j| (-3..3).map(move |i| (i, j)))
        .filter_map(|(i, j)| steep.summit(i, j))
        .collect();
    all.sort_by(|a, b| off(a).total_cmp(&off(b)));
    println!("the start {sx:.0},{sz:.0}");
    // The best eye on `s` out at `away`: degrees its top stands over what is in front of it.
    let best = |s: &Summit, away: &[f64]| {
        let r = away.iter().fold(0.0f64, |a, b| a.max(*b)) + 600.0;
        let far = maps.view_lod(
            512,
            [(s.x - r) as i32, (s.z - r) as i32],
            [(s.x + r) as i32, (s.z + r) as i32],
        );
        let g = |x: f64, z: f64| (far.ground_lod(x as i32, z as i32) as f64 / 256.0).max(0.0);
        let top = {
            let v = maps.view_lod(
                1,
                [s.x as i32 - 40, s.z as i32 - 40],
                [s.x as i32 + 40, s.z as i32 + 40],
            );
            v.ground(s.x as i32, s.z as i32) as f64 / 256.0
        };
        let mut eyes = vec![];
        for &d in away {
            for k in 0..36 {
                let (sn, c) = (k as f64 / 36.0 * std::f64::consts::TAU).sin_cos();
                let (x, z) = (s.x + d * c, s.z + d * sn);
                let eye = g(x, z) + 3.0;
                if eye < 12.0 {
                    continue;
                }
                let mut front = -90.0f64;
                for turn in [-0.1f64, 0.0, 0.1] {
                    let (st, ct) = turn.sin_cos();
                    let (dx, dz) = (-(c * ct - sn * st), -(sn * ct + c * st));
                    let mut q = 100.0;
                    while q < d - 1.05 * s.foot {
                        front = front.max((g(x + q * dx, z + q * dz) - eye).atan2(q).to_degrees());
                        q += 60.0;
                    }
                }
                let up = (top - eye).atan2(d).to_degrees();
                eyes.push((up - front.max(0.0), x, z, d));
            }
        }
        eyes.sort_by(|a, b| b.0.total_cmp(&a.0));
        // On the highest ground within 200 blocks, and open there on the fine map too.
        eyes.iter()
            .take(5)
            .map(|&(_, x, z, d)| {
                let v = maps.view_lod(
                    1,
                    [x as i32 - 2400, z as i32 - 2400],
                    [x as i32 + 2400, z as i32 + 2400],
                );
                let f = |x: f64, z: f64| v.ground_lod(x as i32, z as i32) as f64 / 256.0;
                let (mut ex, mut ez) = (x, z);
                for a in -5..=5 {
                    for b in -5..=5 {
                        let (px, pz) = (x + 40.0 * a as f64, z + 40.0 * b as f64);
                        if f(px, pz) > f(ex, ez) {
                            (ex, ez) = (px, pz);
                        }
                    }
                }
                let eye = f(ex, ez) + 3.0;
                let (dx, dz) = ((s.x - ex) / d, (s.z - ez) / d);
                let front = (1..60).fold(-90.0f64, |m, k| {
                    let q = 30.0 * k as f64;
                    if q > d - 1.05 * s.foot {
                        m
                    } else {
                        m.max((f(ex + q * dx, ez + q * dz) - eye).atan2(q).to_degrees())
                    }
                });
                let up = (top - eye).atan2((s.x - ex).hypot(s.z - ez)).to_degrees();
                (up - front.max(0.0), ex, ez, eye, top)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    };
    let mut shots: Vec<(String, String)> = vec![];
    let mut kinds: Vec<usize> = vec![];
    for s in all.iter().take(14) {
        if kinds.contains(&s.kind) || shots.len() == 3 {
            continue;
        }
        let Some((open, x, z, eye, top)) = best(s, &[6500.0, 7500.0, 8500.0]) else {
            continue;
        };
        println!("kind {} {:.1} km off the start, form {:.0}, top {top:.0} at {:.0},{:.0}: eye {x:.0},{z:.0} at {eye:.0}, open by {open:.1}", s.kind, off(s) / 1e3, s.high, s.x, s.z);
        if open < 4.0 {
            continue;
        }
        kinds.push(s.kind);
        let d = (s.x - x).hypot(s.z - z);
        shots.push((
            format!("{x:.0},{z:.0}"),
            format!(
                "{:.3},{:.3},{:.3}",
                (s.x - x) / d,
                0.35 * (top - eye) / d,
                (s.z - z) / d
            ),
        ));
    }
    if let Some((s, (open, x, z, eye, top))) = all
        .iter()
        .take(4)
        .filter_map(|s| Some((s, best(s, &[1.15 * s.foot])?)))
        .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
    {
        println!("foot of kind {} at {:.0},{:.0}, top {top:.0}: eye {x:.0},{z:.0} at {eye:.0}, open by {open:.1}", s.kind, s.x, s.z);
        let d = (s.x - x).hypot(s.z - z);
        while shots.len() < 3 {
            shots.push(shots[0].clone());
        }
        shots.push((
            format!("{x:.0},{z:.0}"),
            format!(
                "{:.3},{:.3},{:.3}",
                (s.x - x) / d,
                0.45 * (top - eye) / d,
                (s.z - z) / d
            ),
        ));
    }
    for (k, (stand, look)) in shots.iter().enumerate() {
        println!("picture {k}: --stand {stand} --look {look}");
    }
    for k in args[1..].iter().map(|k| k.parse::<usize>().unwrap()) {
        let Some((stand, look)) = shots.get(k) else {
            continue;
        };
        let file = format!("{}/peak-{k}.png", args[0]);
        let done = std::process::Command::new("cargo")
            .args([
                "run",
                "--release",
                "-p",
                "cubara",
                "--",
                "--size",
                "1280x720",
                "--time",
                "10:30",
                "--screenshot",
                &file,
                "--stand",
                stand,
                "--look",
                look,
            ])
            .status();
        println!("{file}: {done:?}");
    }
}
