//! How many threads each of the game's background pools gets (issue #454):
//! one decision, for every pool, from the machine's hardware threads.
//!
//! **Why one place.** The pools used to size themselves, each on its own
//! guess: the mesh pool took every hardware thread but one ("leave the main
//! thread a core"), the far terrain's took half of them, and the visibility
//! search one more. Each guess was reasonable alone and together they asked
//! for more threads than exist -- 7 + 4 + 1 and the main thread on the M3's
//! 8, 11 + 6 + 1 and the main thread on a 12-thread laptop -- so in a
//! streaming burst the main thread can wait for a core behind its own
//! workers: the leading explanation of rare frames of 20-47 ms whose own
//! work, replayed without a GPU (#455), is 2-3 ms. A pool sized on its own
//! again would bring that back,
//! so the pools take their size from here, `std::thread::available_parallelism`
//! is read here and nowhere else in the game (`scripts/check-architecture.sh`,
//! Rule 5), and the tests below pin the invariant for 1 to 64 threads.
//!
//! **The main thread keeps a core.** Every pool together gets the machine's
//! hardware threads less one, and each at least one thread (a pool with
//! none would never finish a job): from four hardware threads up the
//! workers and the main thread are exactly as many as the hardware threads,
//! never more. Below four there are three workers whatever the machine.
//!
//! **What it costs.** A pool no longer takes another's cores while that one
//! is idle, so a burst of meshing has fewer workers than it had: 5 where it
//! had 7 on the M3, 9 where it had 11 on the laptop. In a burst where every
//! pool is busy nothing is lost: the machine has as many cores as it had,
//! and the main thread is no longer among those that wait for one. The
//! split between the two pools is chosen from their measured work
//! ([`FAR_SHARE`]); the replays that measure it, and model the swap lag and
//! the far terrain's patch latency at each pool size, are
//! `streaming::tests::node_burst_report` and
//! `far_streaming::tests::far_patch_latency_report`.

use std::fmt;

/// The visibility search's threads: one. It answers only the newest search
/// (`streaming::Searcher` skips any that queued behind it), so a second
/// thread would only race the first to an answer nobody waits for.
pub const SEARCH_THREADS: usize = 1;

/// The fewest pool threads a machine gets: one for each pool, however few
/// hardware threads it has.
const FEWEST: usize = 3;

/// The far terrain's share of the two pools' threads, as a fraction: the
/// rest is the mesh pool's. **Chosen from measurement, not derived**: over
/// the gate's four flights the far terrain's patch generation was 7.2-7.4%
/// of the work asked of the two pools in two runs (6.4-6.6 s against 83.4 s
/// of mesh jobs on one thread of the M3, #454: `far_patch_latency_report`,
/// `node_burst_report`), and a thirteenth is the nearest simple fraction.
/// Rounded, that is one far worker -- the fewest -- up to 23 hardware
/// threads, the mesh pool the rest. One keeps the far terrain's prefetch
/// ahead of the eye on all four flights: no patch was wanted before it had
/// arrived. Every thread more for the far terrain is one less mesh worker,
/// and the swap lag is the mesh pool's: modelled on the high flight, its
/// p99 was 383 ms with 7 mesh workers, 617 with this budget's 5 and 817
/// with 4.
///
/// What one far worker costs is the start: the horizon's first fill (365
/// patches, 5.3 s of one thread on the same busy M3, where the voxels' own
/// first load took 6-7 s of frames), and the same again after the far
/// quality changes.
pub const FAR_SHARE: (usize, usize) = (1, 13);

/// The machine's hardware threads: **the one place the game asks**
/// (`scripts/check-architecture.sh`, Rule 5). The game's pools take their
/// share through [`ThreadBudget::of_this_machine`]; a test tool that builds
/// on every core at once, with no frame to keep (`lod_probe`,
/// `arena_capacity`), reads it here too.
pub fn hardware_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// `pools` threads (at least two) split between the mesh pool and the far
/// terrain's, as `(mesh, far)`: the far terrain `share` of them, rounded to
/// the nearest, and each pool at least one whatever the share.
const fn split(pools: usize, share: (usize, usize)) -> (usize, usize) {
    let (num, den) = share;
    let mut far = (pools * num + den / 2) / den;
    if far < 1 {
        far = 1;
    }
    if far > pools - 1 {
        far = pools - 1;
    }
    (pools - far, far)
}

/// Every background pool's size for one machine -- see the module docs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThreadBudget {
    /// The hardware threads it was worked out for.
    pub cores: usize,
    /// The voxel mesh pool's workers (`cubara_world::mesh::MeshPool`).
    pub mesh: usize,
    /// The far terrain's patch generators (`far_streaming`'s pool).
    pub far: usize,
    /// The visibility search's thread ([`SEARCH_THREADS`]).
    pub search: usize,
    /// How many times each pool's job is worked out: 1 in the game. A test
    /// of a slow machine sets more (#454, the owner's rule of 2026-11-29:
    /// "er kan namelijk een pc zijn waarop dat proces te traag gaat") -- the
    /// work done again, not a clock, so a job takes `slow` times as long on
    /// any machine and nothing in a simulation crate reads the time.
    pub slow: u32,
}

impl ThreadBudget {
    /// The budget for a machine with `cores` hardware threads (0 is taken
    /// as 1).
    pub const fn for_cores(cores: usize) -> Self {
        let cores = if cores == 0 { 1 } else { cores };
        // The main thread keeps one; every pool gets at least one.
        let background = if cores - 1 > FEWEST {
            cores - 1
        } else {
            FEWEST
        };
        let (mesh, far) = split(background - SEARCH_THREADS, FAR_SHARE);
        Self {
            cores,
            mesh,
            far,
            search: SEARCH_THREADS,
            slow: 1,
        }
    }

    /// This machine's budget.
    pub fn of_this_machine() -> Self {
        Self::for_cores(hardware_threads())
    }

    /// Every background thread the budget hands out.
    pub const fn total(&self) -> usize {
        self.mesh + self.far + self.search
    }

    /// The slow machine #454's test flies: one mesh worker, one far worker,
    /// every job of the three worked out `slow` times.
    #[cfg(test)]
    pub const fn slow_machine(slow: u32) -> Self {
        Self {
            cores: 4,
            mesh: 1,
            far: 1,
            search: SEARCH_THREADS,
            slow,
        }
    }
}

impl fmt::Display for ThreadBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "THREADS: {} hardware threads: mesh {}, far {}, search {} ({} in all), and the \
             main thread",
            self.cores,
            self.mesh,
            self.far,
            self.search,
            self.total()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The main thread keeps a core, and no pool is left without a
    /// thread**, on every machine from 1 to 64 hardware threads: from four
    /// up the pools take exactly the hardware threads less one -- never
    /// more, which is the burst that preempted the main thread (#454), and
    /// never fewer, which would leave a core idle while there is streaming
    /// to do -- and below four, one thread each.
    #[test]
    fn the_pools_leave_the_main_thread_a_core_and_none_goes_without() {
        for cores in 1..=64 {
            let b = ThreadBudget::for_cores(cores);
            assert_eq!(b.cores, cores);
            assert!(
                b.mesh >= 1 && b.far >= 1 && b.search >= 1,
                "{cores} threads: a pool with none ({b:?})"
            );
            assert_eq!(b.search, SEARCH_THREADS, "{cores} threads: {b:?}");
            if cores > FEWEST {
                assert_eq!(b.total(), cores - 1, "{cores} threads: {b:?}");
            } else {
                assert_eq!(b.total(), FEWEST, "{cores} threads: {b:?}");
            }
        }
    }

    /// More hardware threads never shrink a pool, and the far terrain's
    /// share stays the measured one: within one thread of [`FAR_SHARE`] of
    /// the two pools' threads, the mesh pool the rest.
    #[test]
    fn more_threads_never_shrink_a_pool_and_the_split_is_the_measured_one() {
        let (num, den) = FAR_SHARE;
        for cores in 1..=64 {
            let (b, more) = (
                ThreadBudget::for_cores(cores),
                ThreadBudget::for_cores(cores + 1),
            );
            assert!(
                more.mesh >= b.mesh && more.far >= b.far && more.search >= b.search,
                "{cores} -> {} threads: {b:?} -> {more:?}",
                cores + 1
            );
            let pools = b.mesh + b.far;
            let exact = (pools * num) as f64 / den as f64;
            assert!(
                (b.far as f64 - exact).abs() <= 1.0,
                "{cores} threads: far {} of {pools}, the share asks {exact:.2}",
                b.far
            );
        }
    }

    /// The two machines #454 was measured on, spelled out: the M3's 8
    /// hardware threads and the Linux laptop's 12 -- and a big machine,
    /// where the far terrain's share is more than the fewest.
    #[test]
    fn the_m3_the_linux_laptop_and_a_big_machine_get_these_budgets() {
        let m3 = ThreadBudget::for_cores(8);
        assert_eq!((m3.mesh, m3.far, m3.search), (5, 1, 1));
        let linux = ThreadBudget::for_cores(12);
        assert_eq!((linux.mesh, linux.far, linux.search), (9, 1, 1));
        let big = ThreadBudget::for_cores(64);
        assert_eq!((big.mesh, big.far, big.search), (57, 5, 1));
    }

    /// A machine that says it has no threads is taken as one, not as a
    /// reason to underflow.
    #[test]
    fn zero_threads_is_taken_as_one() {
        assert_eq!(ThreadBudget::for_cores(0), ThreadBudget::for_cores(1));
    }

    /// **The split never leaves a pool without a thread, whatever the
    /// share** -- none, all, and the shares between -- and hands out every
    /// thread it is given: the clamps [`FAR_SHARE`]'s own value never
    /// reaches, tried where they matter.
    #[test]
    fn the_split_gives_each_pool_one_at_any_share() {
        for pools in 2..=63 {
            for share in [(0, 1), (1, 12), (1, 3), (1, 2), (11, 12), (1, 1)] {
                let (mesh, far) = split(pools, share);
                assert!(
                    mesh >= 1 && far >= 1,
                    "{pools} threads at {share:?}: mesh {mesh}, far {far}"
                );
                assert_eq!(mesh + far, pools, "{pools} threads at {share:?}");
                let exact = (pools * share.0) as f64 / share.1 as f64;
                assert!(
                    (far as f64 - exact).abs() <= 1.0,
                    "{pools} threads at {share:?}: far {far}, the share asks {exact:.2}"
                );
            }
        }
    }

    /// The game's budget is the one for this machine's hardware threads,
    /// and those are what the platform reports.
    #[test]
    fn this_machines_budget_is_the_one_for_its_threads() {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        assert_eq!(hardware_threads(), threads);
        assert_eq!(
            ThreadBudget::of_this_machine(),
            ThreadBudget::for_cores(threads)
        );
    }
}
