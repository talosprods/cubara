//! A live flight along a file of poses (`--tour FILE`). A local demonstration,
//! never merged.
//!
//! The file: the seconds between two rows on the first line, then
//! `x y z heading pitch bank` a row (heading: the angle of (x, z), radians).

use cubara_render::CameraPose;
use std::sync::OnceLock;

static PATH: OnceLock<Path> = OnceLock::new();

/// The path `--bench fly` flies instead of its straight line, if one was given.
pub fn path() -> Option<&'static Path> {
    PATH.get()
}

/// The time of the frame a film draws (`--film`), as bits of an `f64`;
/// `u64::MAX` when no film is made. The look is then the path's own at that
/// time, not the one of the row nearest the eye.
static FILM_T: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);

pub fn film_at(t: f64) {
    FILM_T.store(t.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

pub fn set_path(file: &str) {
    let _ = PATH.set(Path::load(file));
}

pub struct Path {
    dt: f64,
    rows: Vec<[f64; 6]>,
}

impl Path {
    pub fn load(file: &str) -> Self {
        let text = std::fs::read_to_string(file).expect("--tour: the file can be read");
        let mut lines = text.lines();
        let dt = lines
            .next()
            .and_then(|l| l.trim().parse().ok())
            .expect("--tour: seconds a row");
        let rows = lines
            .map(|l| {
                let v: Vec<f64> = l
                    .split_whitespace()
                    .map(|w| w.parse().expect("a number"))
                    .collect();
                [v[0], v[1], v[2], v[3], v[4], v[5]]
            })
            .collect();
        Self { dt, rows }
    }

    pub fn seconds(&self) -> f64 {
        (self.rows.len() - 1) as f64 * self.dt
    }

    /// The row at `t`, smooth through the ones beside it (Catmull-Rom).
    pub fn at(&self, t: f64) -> [f64; 6] {
        let last = self.rows.len() as i64 - 1;
        let at = (t / self.dt).clamp(0.0, last as f64);
        let (i, k) = (at.floor() as i64, at.fract());
        let row = |j: i64| &self.rows[j.clamp(0, last) as usize];
        std::array::from_fn(|c| {
            let (a, b, d, e) = (row(i - 1)[c], row(i)[c], row(i + 1)[c], row(i + 2)[c]);
            b + 0.5
                * k
                * (d - a + k * (2.0 * a - 5.0 * b + 4.0 * d - e + k * (3.0 * (b - d) + e - a)))
        })
    }

    pub fn eye(&self, t: f64) -> [f32; 3] {
        let r = self.at(t);
        [r[0] as f32, r[1] as f32, r[2] as f32]
    }

    /// The look and the bank at the row nearest `eye`.
    pub fn look_near(&self, eye: [f32; 3]) -> (glam::Vec3, f32) {
        let bits = FILM_T.load(std::sync::atomic::Ordering::Relaxed);
        if bits != u64::MAX {
            let r = self.at(f64::from_bits(bits));
            return (look(&r), r[5] as f32);
        }
        let far = |r: &[f64; 6]| (0..3).map(|c| (r[c] - eye[c] as f64).powi(2)).sum::<f64>();
        let r = self
            .rows
            .iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .expect("rows");
        (look(r), r[5] as f32)
    }
}

fn look(r: &[f64; 6]) -> glam::Vec3 {
    let (yaw, pitch) = (r[3], r[4]);
    glam::dvec3(
        yaw.cos() * pitch.cos(),
        pitch.sin(),
        yaw.sin() * pitch.cos(),
    )
    .as_vec3()
}

/// The bank the next frame is drawn with.
pub fn bank(angle: f32) {
    cubara_render::TOUR_BANK.store(angle.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

enum Phase {
    Spectate,
    Release,
    Load(f64),
    Fly(f64),
    /// Frames since the body was sent to where the flight ended.
    HandOver(u32),
    Done,
}

pub struct Tour {
    path: Path,
    phase: Phase,
    /// A steering key was pressed: the player takes over here.
    pub take_over: bool,
}

impl Tour {
    pub fn new(file: &str) -> Self {
        Self {
            path: Path::load(file),
            phase: Phase::Spectate,
            take_over: false,
        }
    }

    pub fn flying(&self) -> bool {
        matches!(self.phase, Phase::Load(_) | Phase::Fly(_))
    }

    /// Before a frame: where the camera is. `loaded`: nothing left to load.
    pub fn step(&mut self, game: &mut crate::game::Game, dt: f64, loaded: bool) {
        use winit::keyboard::KeyCode::F4;
        let mut t = 0.0;
        match &mut self.phase {
            Phase::Spectate => {
                game.key_input(F4, true);
                self.phase = Phase::Release;
            }
            Phase::Release => {
                if game.is_spectating() {
                    game.key_input(F4, false);
                    self.phase = Phase::Load(0.0);
                }
            }
            Phase::Load(waited) => {
                *waited += dt;
                if (*waited > 4.0 && loaded) || *waited > 25.0 {
                    log::info!("TOUR: loaded after {waited:.1} s, off we go");
                    self.phase = Phase::Fly(0.0);
                }
            }
            Phase::Fly(at) => {
                // A hitch is not flown through: the land goes on where it was.
                *at += dt.min(0.05);
                t = *at;
                if t >= self.path.seconds() || self.take_over {
                    let p = self.path.at(t);
                    log::info!(
                        "TOUR: over to the player at {:.0} {:.0} {:.0}",
                        p[0],
                        p[1],
                        p[2]
                    );
                    game.tour_command(&format!("tp {:.1} {:.1} {:.1}", p[0], p[1], p[2]));
                    game.tour_command("gamemode creative");
                    game.tour_command("gamemode spectator");
                    self.phase = Phase::HandOver(0);
                    self.path.rows = vec![p; 2];
                }
            }
            Phase::HandOver(frames) => {
                *frames += 1;
                let p = self.path.at(0.0);
                let there = game.tour_view(p[0], p[2]);
                if there || *frames > 600 {
                    game.tour_turn(p[3] as f32 + std::f32::consts::FRAC_PI_2, p[4] as f32);
                    game.tour_pose = None;
                    bank(0.0);
                    self.phase = Phase::Done;
                    return;
                }
            }
            Phase::Done => return,
        }
        let r = self.path.at(t);
        game.tour_pose = Some(CameraPose {
            eye: glam::dvec3(r[0], r[1], r[2]),
            look_dir: look(&r),
        });
        let ease = if matches!(self.phase, Phase::HandOver(_)) {
            0.0
        } else {
            1.0
        };
        bank(r[5] as f32 * ease);
    }
}
