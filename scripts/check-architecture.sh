#!/usr/bin/env bash
# Mechanical enforcement of ARCHITECTURE.md.
#
# Every check here corresponds to a numbered rule. A rule without a check is a
# defect in ARCHITECTURE.md; a check that is disabled to make a build pass is a
# defect in judgement.
#
# Runs in CI as a required check.
#
# `CUBARA_CHECK_ROOT` overrides the tree this scans, defaulting to this
# script's own repo as before -- what lets `check-architecture-selftest.sh`
# point it at a synthetic fixture tree without copying the script anywhere.
set -uo pipefail
cd "${CUBARA_CHECK_ROOT:-$(dirname "$0")/..}"

# A pipeline's last stage runs in a subshell, so a `fail=1` set inside `report`
# would be discarded. Record failures in a file instead.
failures=$(mktemp)
trap 'rm -f "$failures"' EXIT

report() { # report <rule> <message>; reads offenders on stdin
    local rule="$1" msg="$2" found
    found=$(cat)
    if [ -n "$found" ]; then
        echo "FAIL [$rule] $msg"
        echo "$found" | sed 's/^/       /'
        echo x >>"$failures"
    fi
}

# ── Rule 1 — deterministic simulation ────────────────────────────────────────
# The sim advances by tick, never by elapsed seconds. Wall-clock belongs to the
# renderer and the profiler. (SIM_CRATES grows as the sim lands.)
SIM_CRATES="crates/voxel/src crates/world/src crates/sim/src crates/server/src"
# `crates/server/src/clock.rs` is the dedicated server's wall-clock -> tick
# boundary -- the headless equivalent of the client's `main.rs`
# (docs/PHASE1_ARCHITECTURE.md §9). Something has to turn seconds into ticks or
# a server would run the world as fast as the CPU allows. It is excluded **by
# name**, so a second file reaching for the clock fails here rather than
# quietly becoming precedent.
for d in $SIM_CRATES; do [ -d "$d" ] || continue
    grep -rn --include='*.rs' --exclude='clock.rs' -E "Instant::now|SystemTime::now|UNIX_EPOCH" "$d"
done | report "Rule 1" "wall-clock time in a simulation crate — advance by tick instead"

for d in $SIM_CRATES; do [ -d "$d" ] || continue
    grep -rn --include='*.rs' -E "thread_rng|random\(\)" "$d"
done | report "Rule 1" "unseeded RNG in a simulation crate — RNG state belongs to the world"

# Transcendental functions are the least portable part of any standard library,
# and a simulation that calls one is a simulation two machines can disagree
# about -- `docs/RESEARCH_MULTIPLAYER.md` §3.5, which named this before the
# netcode block rather than during it. `crates/voxel/src/angle.rs` is the one
# file allowed them, and only in its tests, where it checks its own integer
# trigonometry against the platform's.
for d in $SIM_CRATES; do [ -d "$d" ] || continue
    grep -rn --include='*.rs' --exclude='angle.rs' -E "\.(sin|cos|tan|sin_cos|atan2|asin|acos)\(\)" "$d"
done | report "Rule 1" "floating-point trigonometry in a simulation crate — use cubara_voxel::Angle"

# ── Rule 2 — no ambient state ────────────────────────────────────────────────
# A system that cannot be instantiated twice cannot be tested in isolation.
# `tests/common/gpu_lifecycle.rs` is excluded by name: its `static
# GPU_LIFECYCLE: Mutex<()>` holds no world data (the rule's own wording --
# ARCHITECTURE.md Rule 2 -- is "no ... `static OnceLock<RwLock<T>>` holding
# *world data*"). It exists only to serialise a test binary's own `#[test]`
# threads around a thread-safety bug in the Khronos Vulkan Loader itself
# (issues #265 and #412), the same fix upstream used for the same class of
# loader bug; every GPU test binary includes that one file (`#[path]`), so
# there is one copy. A second `static` anywhere else still fails here.
grep -rn --include='*.rs' --exclude='gpu_lifecycle.rs' -E "static +[A-Z_]+ *: *(OnceLock|Mutex|RwLock|LazyLock)|static mut |lazy_static" crates \
    | report "Rule 2" "global mutable state — pass state in, do not reach for it"

# An `AtomicU64`/`AtomicBool`/etc. held in a `static` is ambient mutable state
# just as much as a `Mutex` is -- the rule's wording ("no ... singletons")
# does not carve out lock-free ones. #393 (critical review 2026-11-10, F10):
# this gap is real, not hypothetical -- the check above only recognised the
# four lock-based shapes. Same `gpu_lifecycle.rs` exclusion as the check
# above, for the same reason (a second `static` anywhere else, including
# elsewhere in that file, still fails here).
grep -rn --include='*.rs' --exclude='gpu_lifecycle.rs' -E "static +[A-Z_]+ *: *(std::sync::atomic::)?Atomic[A-Za-z0-9]+" crates \
    | report "Rule 2" "a static Atomic* — ambient mutable state, pass it in instead"

# ── Rule 3 / 4 — dependency direction, and the sim runs without a GPU ────────
# Data and simulation crates must not know the GPU exists.
# `server` is in this list for the reason Rule 4 exists: a dedicated server on a
# headless host must not need a GPU stack installed for a process that will
# never draw a pixel. `cubara-server` linking `wgpu` would not fail to compile —
# it would fail to *run*, on someone else's machine, months later.
for c in voxel world sim server; do [ -f "crates/$c/Cargo.toml" ] || continue
    grep -n -E "^(wgpu|winit|pollster)" "crates/$c/Cargo.toml" | sed "s|^|crates/$c/Cargo.toml:|"
done | report "Rule 3/4" "GPU/windowing dependency in a data or simulation crate"

for c in voxel world sim server; do [ -d "crates/$c/src" ] || continue
    grep -rn --include='*.rs' -E "\bwgpu::|\bwinit::" "crates/$c/src"
done | report "Rule 3/4" "GPU/windowing types in a data or simulation crate"

# The renderer renders. It does not own input or gameplay.
grep -n -E "pub fn (key_input|mouse_look|set_cursor_captured|edit_block)" crates/render/src/render.rs \
    | report "Rule 3" "input/gameplay on the renderer — if it can place a block, the boundary is wrong"

# The renderer's own dependency graph must not include the world -- its inputs
# are meshes, origins and a camera, never a `World` (§1 of the phase 1 design
# doc). `cubara-world` is a legitimate *dev*-dependency (golden-image tests
# build real scenes through it), so this scans only the `[dependencies]`
# table -- from that header to the next `[...]` one -- not the whole file,
# and prints real file line numbers (not the filtered stream's) via `NR`.
awk '
    /^\[dependencies\]/ { in_deps = 1; next }
    /^\[/ { in_deps = 0 }
    in_deps && /^cubara-world/ { print NR": "$0 }
' crates/render/Cargo.toml | sed 's|^|crates/render/Cargo.toml:|' \
    | report "Rule 3" "cubara-render depends on cubara-world — its inputs must stay meshes, origins and a camera"

# ── Rule 8 — no code assumes one `World` owns everything ────────────────
# A process may host several `Server`s, each owning its own `World`, and a shard
# may run in another process or on another machine entirely. Region sharding is
# the item docs/RESEARCH_MULTIPLAYER.md §3.2 says must be *designed for* early
# even if built late, and this is what makes that true rather than claimed: the
# day one machine's tick budget runs out, a global world turns sharding into a
# rewrite instead of a deployment change.
#
# Rule 2's check already catches `static WORLD: Mutex<..>`. These catch the two
# shapes that hide a single world behind something Rule 2 does not name.
grep -rn --include='*.rs' -E "static +[A-Za-z_]+ *: *[^=]*World|thread_local!.*World" crates | report "Rule 8" "a process-wide World — a process may host several, each owning its own"
grep -rn --include='*.rs' -E "fn +(the_world|current_world|global_world|world_instance)" crates | report "Rule 8" "an implicit 'the world' accessor — pass the World in"

# ── Rule 5 — one wgpu instance, one set of flags ────────────────────────────
# `crates/render/src/instance.rs` decides the instance flags: full validation in
# debug builds, and no indirect-call validation in release, which was 17% of
# CPU/frame (#275's upgrade). A second `Instance::new` would quietly run with
# wgpu's defaults again -- the regression back, with nothing going red.
grep -rn --include='*.rs' --exclude='instance.rs' -E "wgpu::Instance::new|Instance::new\(wgpu::" crates \
    | report "Rule 5" "a wgpu::Instance made outside cubara_render::new_instance -- use that, so every path runs with the same flags"

# Release builds run without indirect-call validation (instance.rs), and on
# D3D12 that makes an indirectly drawn shader's vertex_index ignore base_vertex
# and its instance_index ignore first_instance. (Direct draws are unaffected:
# wgpu-hal's D3D12 backend passes both to the shader itself on every direct
# draw -- `prepare_draw` -- and only rewrites indirect ones when validation is
# on.) So: indirect draws are issued in exactly one file, arena.rs, whose shader
# is mesh.wgsl, and mesh.wgsl reads neither. far.wgsl does read both -- its
# runs of faces find their patch by instance_index and their faces by
# vertex_index (issue #422) -- which is sound only while the far
# terrain's draw stays direct; the first check keeps it that way.
grep -rn --include='*.rs' --exclude='arena.rs' -E "\.(multi_)?draw(_indexed)?_indirect(_count)?\(" crates \
    | report "Rule 5" "an indirect draw outside arena.rs -- its shader must not read vertex_index/instance_index (D3D12, instance.rs); check it, then extend this rule to it"
grep -n -E "^[^/]*@builtin\((vertex_index|instance_index)\)" crates/render/src/shaders/mesh.wgsl \
    | sed 's|^|crates/render/src/shaders/mesh.wgsl:|' \
    | report "Rule 5" "an indirectly drawn shader reads vertex_index/instance_index -- wrong on D3D12 without indirect validation (instance.rs)"

# ── Rule 5 — one budget of threads ──────────────────────────────────────────
# The game's background pools -- the mesh pool, the far terrain's, the
# visibility search -- take their size from one budget of the machine's
# hardware threads, `crates/app/src/threads.rs` (issue #454). Sized each on
# its own guess they asked for 13 threads on an 8-thread M3 and 19 on a
# 12-thread laptop, and in a streaming burst the main thread waited for a
# core behind its own workers: frames of 20-47 ms whose work was 2-3 ms. A
# pool reading `available_parallelism` for itself is how that comes back.
# `crates/render/src/aggregate.rs` is excluded by path: its one read builds the
# masking table by hand on every core, with no game running
# (`MaskingTable::generate`, called only by the ignored `write_the_table`).
# Integration tests (`crates/*/tests/`) are not scanned.
grep -rn --include='*.rs' -E "available_parallelism" crates/*/src \
    | grep -v -E '^crates/app/src/threads\.rs:|^crates/render/src/aggregate\.rs:' \
    | report "Rule 5" "available_parallelism read outside crates/app/src/threads.rs -- size a pool from its ThreadBudget instead"

# ── Rule 5 — no resolution is special ───────────────────────────────────────
# Every screen-dependent decision -- the voxel rings, the far terrain's
# bounds, a test's pixels -- comes from the `Viewport` it is drawn for
# (`crates/render/src/viewport.rs`, issue #394), at runtime. One screen's
# rows written into the engine (the 1,080 the rings and the far terrain were
# tuned at) is the second answer to "how big is the screen" this rule
# forbids: it held the rings at the gate's radii on a 2,160-row display,
# where every step showed twice as many pixels. The benchmark's own
# `DEFAULT_SIZE` (one history of rows, decision 6) and test samples are the
# exceptions: integration tests (`crates/*/tests/`), the modules a crate
# declares `#[cfg(test)]`, and a file's own `#[cfg(test)] mod tests` at its
# end are not scanned.
test_only=$(for f in crates/*/src/main.rs crates/*/src/lib.rs; do [ -f "$f" ] || continue
    awk -v d="$(dirname "$f")" '
        /^#\[cfg\(test\)\]/ { t = 1; next }
        t && /^(pub(\(crate\))? )?mod [a-z_0-9]+;/ {
            m = $0; sub(/^(pub(\(crate\))? )?mod /, "", m); sub(/;.*/, "", m)
            print d "/" m ".rs"
        }
        { t = 0 }
    ' "$f"
done)
find crates -path '*/src/*' -name '*.rs' | sort | while read -r f; do
    case " $(echo $test_only) " in *" $f "*) continue ;; esac
    awk -v f="$f" '
        /^#\[cfg\(test\)\]/ { pending = 1; next }
        pending && /^(pub(\(crate\))? )?mod tests/ { exit }
        { pending = 0 }
        /(^|[^0-9A-Za-z_.])(1080|1920)([^0-9A-Za-z_]|$)/ { print f ":" NR ": " $0 }
    ' "$f"
done | grep -v -E '^crates/app/src/bench\.rs:[0-9]+: pub const DEFAULT_SIZE: \(u32, u32\) = \(1920, 1080\);$' \
    | report "Rule 5" "a screen size written into the engine -- derive it from the Viewport it is drawn for (issue #394); only bench.rs's DEFAULT_SIZE and test samples name one"

if [ -s "$failures" ]; then
    echo
    echo "$(wc -l <"$failures" | tr -d ' ') architecture rule(s) violated."
    exit 1
fi
echo "OK: architecture rules hold."
