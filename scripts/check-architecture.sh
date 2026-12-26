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

# The same holds for the rest of libm: exp, ln, powf and friends are not
# rounded identically across platforms either. Worldgen's floats are accepted
# only because they are plain IEEE + - * /, `sqrt` and `floor`
# (`docs/PHASE1_ARCHITECTURE.md` §8.5); `sqrt`, `powi` (repeated
# multiplication), `floor` and `abs` stay allowed. Issue #349.
# `morph.rs` is the one file left out: its `hypot` is the render-side morph
# metric (a distance for a blend, never a block or a decision the simulation
# makes), added after #349 was written; rewriting it as `sqrt` would move the
# metric by an ulp, a change to the look that is the owner's to make.
for d in $SIM_CRATES; do [ -d "$d" ] || continue
    grep -rn --include='*.rs' --exclude='angle.rs' --exclude='morph.rs' -E "\.(exp|exp2|exp_m1|ln|ln_1p|log|log2|log10|powf|cbrt|hypot|sinh|cosh|tanh)\(" "$d"
done | report "Rule 1" "a non-portable float function (exp, ln, powf, ...) in a simulation crate — IEEE + - * /, sqrt and floor only (PHASE1 §8.5)"

# Every player's machine makes the land itself, so a recorded result of the world
# is a promise about every system. Windows and the Mac run the tests of
# `crates/world` that say so in their name (`.github/workflows/ci.yml`, "The
# generated world, on this system"); the rest runs on Linux only. Held per file:
# where a `PIN` constant stands, a test with such a name stands too.
PIN_CONST='const ([A-Z0-9]+_)*(PIN|PINS|PINNED)(_[A-Z0-9]+)*:'
for d in crates/world; do [ -d "$d" ] || continue
    grep -rlE --include='*.rs' "$PIN_CONST" "$d" | while IFS= read -r f; do
        grep -qE 'fn [a-z0-9_]*(every_system|pinned|bit_identical)[a-z0-9_]*\(\)' "$f" ||
            grep -nE "$PIN_CONST" "$f" | sed "s|^|$f:|"
    done
done | report "Rule 1" "a recorded result of the world that only Linux checks — put every_system, pinned or bit_identical in its test's name"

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

# The old land of the picture tests and its caves (`worldgen/test_land.rs` and
# `test_caves.rs`, frozen) are in no build of the game: the modules stand behind
# their feature, and only a `[dev-dependencies]` switches that on. (Cargo's resolver 2 keeps a
# dev-dependency's features out of every build without a test, example or
# bench target.)
WORLDGEN=crates/world/src/worldgen/mod.rs
[ -f "$WORLDGEN" ] && awk -v want='#[cfg(feature = "test-land")]' '
    /mod +test_(land|caves) *;/ && above != want { print FILENAME ":" FNR ":" $0 }
    { above = $0 }
' "$WORLDGEN" | report "Rule 2" "the picture tests' old land compiled into the game — keep the module behind its feature"
for manifest in Cargo.toml crates/*/Cargo.toml; do [ -f "$manifest" ] || continue
    awk '
        /^\[/ { table = $0 }
        /^ *#/ { next }
        /test-land/ && table != "[dev-dependencies]" \
            && !(table == "[features]" && /^test-land = \[\]$/) {
            print FILENAME ":" FNR ":" $0
        }
    ' "$manifest"
done | report "Rule 2" "the picture tests' old land switched on outside the tests — [dev-dependencies] only"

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

# ── Rule 3 — the climate reads only what is made before it (#361) ───────────
# `worldgen/climate.rs` reads the land field and the heights of map level 0 and
# nothing else of the maps: the rivers' water (#353) is made *from* the climate,
# so a climate that read a river, a lake or the network would be a loop between
# the two. Comment lines are left out, because the file says in words what it does
# not read.
if [ -f crates/world/src/worldgen/climate.rs ]; then
    grep -n -v -E '^[[:space:]]*//' crates/world/src/worldgen/climate.rs \
        | grep -E "river_line|map::(edges|basin|climb|region|node|level)|\bRegion(Builder)?\b|\.region\(|\.made\(|\bBasin\b|NodeGrid|MapNode|[Ll]ake|[Nn]etwork" \
        | sed 's|^|crates/world/src/worldgen/climate.rs:|' \
        | report "Rule 3" "the climate reads a river, lake or the network -- they are made from the climate (#361 decision 2, #353); read the land field and map level 0 heights only"
fi

# ── Rule 3 — the water is made before the biomes (docs/BIOMES.md §4.1) ──────
# Land makes the climate, land and climate make the water, all three make the
# biome. So nothing under `worldgen/map/` reads a biome or what the water beside
# a column gives it, and the climate reads no biome.
grep -rn --include='*.rs' -E "(worldgen|super)::(biome|soak)\b|\b(biome_at|wetted_by|Biomes|BiomeId|Soaks)\b" \
        crates/world/src/worldgen/map crates/world/src/worldgen/climate.rs 2>/dev/null \
    | grep -v -E ':[0-9]+:[[:space:]]*//' \
    | report "Rule 3" "the maps or the climate read a biome -- biomes are made from them (BIOMES.md §4.1)"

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
# on.) So: indirect draws are issued in exactly one file, arena.rs, whose
# shaders are mesh.wgsl (and dissolve.wgsl, which is mesh.wgsl edited) and,
# since issue #423, cover.wgsl -- the late nodes' covers are listed in the
# same indirect buffer -- and neither reads either. (cover.wgsl's first
# version did: three instances a face, told apart by instance_index, drawn
# directly; on macOS CI's virtualized Metal adapter one node's instanced draw
# came out as nothing, so its three faces are three pipelines now.) far.wgsl
# does read both -- its runs of faces find their patch by instance_index and
# their faces by vertex_index (issue #422) -- which is sound only while the
# far terrain's draw stays direct; the first check keeps it that way.
grep -rn --include='*.rs' --exclude='arena.rs' -E "\.(multi_)?draw(_indexed)?_indirect(_count)?\(" crates \
    | report "Rule 5" "an indirect draw outside arena.rs -- its shader must not read vertex_index/instance_index (D3D12, instance.rs); check it, then extend this rule to it"
for shader in crates/render/src/shaders/mesh.wgsl crates/render/src/shaders/cover.wgsl; do
    # A tree without the file has nothing to read (the self-test's skeleton
    # has no cover.wgsl unless a fixture is spliced into one).
    [ -f "$shader" ] || continue
    grep -n -E "^[^/]*@builtin\((vertex_index|instance_index)\)" "$shader" \
        | sed "s|^|$shader:|" \
        | report "Rule 5" "an indirectly drawn shader reads vertex_index/instance_index -- wrong on D3D12 without indirect validation (instance.rs)"
done

# One light for every scene shader: a face's brightness is `face.wgsl`'s
# `face_light` (`block_light` and `water_light` on a block's six faces), of the
# sun and the sky's light in the one `struct Frame` (`frame.wgsl`). A shader that
# reads them itself is lit by a formula of its own and drifts at the first hour
# that differs from noon; a second `struct Frame` is a second layout of the same
# buffer.
for shader in crates/render/src/shaders/*.wgsl; do
    [ -f "$shader" ] || continue
    case "$shader" in
        */face.wgsl | */frame.wgsl) continue ;;
    esac
    # A comment starts at `//`: a single slash is a division, and may stand
    # before the read.
    sed 's|//.*||' "$shader" \
        | grep -n -E "frame\.(sun_dir|sun_color|shade|faces|ambient\.([xyrg]|\[))" \
        | sed "s|^|$shader:|" \
        | report "Rule 5" "a scene shader works out a face's brightness without face_light"
    # The haze is the sky's colour behind what it covers: one function for both.
    case "$shader" in
        */sky_colour.wgsl) ;;
        *)
            sed 's|//.*||' "$shader" \
                | grep -n -E "frame\.(fog_color|zenith\.[xyrg]|sky_(sun|low|middle)|glow)" \
                | sed "s|^|$shader:|" \
                | report "Rule 5" "a scene shader works out the sky's or the haze's colour without sky_colour"
            ;;
    esac
    grep -n -E "^[^/]*struct +Frame\b" "$shader" \
        | sed "s|^|$shader:|" \
        | report "Rule 5" "a second struct Frame -- frame.wgsl declares it once"
    # One curve from a level of light to brightness (`docs/LIGHT.md` §6.3):
    # `light.wgsl`'s `sky_curve`, and its `seen_light` for where the dark comes
    # in. A shader with a curve or a dark of its own shows the same cave wall
    # brighter in one pass than in the next.
    case "$shader" in
        */light.wgsl) ;;
        *)
            sed 's|//.*||' "$shader" \
                | grep -n -E "fn +sky_curve\b|const +CAVE_FLOOR\b|0\.70823|frame\.dark\b" \
                | sed "s|^|$shader:|" \
                | report "Rule 5" "sky_curve or seen_light written twice -- light.wgsl holds the one curve and the dark"
            ;;
    esac
done

# The hour's light is the renderer's: a simulation crate that names it would
# make the world depend on how it is drawn.
for d in $SIM_CRATES; do [ -d "$d" ] || continue
    grep -rnw --include='*.rs' -E "Sky|Lighting" "$d" | grep -v -E '^[^:]+:[0-9]+:[[:space:]]*//'
done | report "Rule 3" "a simulation crate names the renderer's Sky or Lighting"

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

# ── GPU lifecycle lock — a test that makes a device holds it ────────────────
# Not one of ARCHITECTURE.md's numbered rules: it is the rule
# `crates/render/tests/common/gpu_lifecycle.rs` states for the test harness,
# checked here because it had no check. Cargo runs a binary's `#[test]` fns on
# several threads, and the Vulkan loader's instance/device bookkeeping is not
# thread-safe: two tests creating or destroying at once is an intermittent
# SIGSEGV with no test logic involved (issues #265, #412, #414, #475 -- that
# file has the history). The lock went in file by file, each time after a
# crash, and the tests nobody had seen crash yet kept running without it. So
# this is per `#[test]` fn, across every crate.
#
# What it reads, since this needs a call graph and a grep cannot see one:
#   - a fn MAKES A DEVICE if it calls `wgpu::Instance::new`,
#     `.request_adapter(` or `.request_device(`, or calls a fn that makes
#     one -- followed through the whole workspace by name: `Type::name(` to
#     the fn `name` in an `impl Type`, `Self::name(` to its own impl,
#     `.name(` to a fn of that name in any impl, and `name(` to a free fn
#     of that name -- its own file's first, another file's when the call
#     has a path (`headless::render(`) or the file imports the name;
#   - unless it takes `gpu_lifecycle::lock()` on a line before that call:
#     then it holds the lock around what it makes, and its callers need not;
#   - a `#[test]` fn that makes a device by that definition fails here.
# Names, not types: two fns of one name are one fn to this check, so it can
# ask for a lock a test does not need (it prints the call it followed), and
# it cannot follow a call through a macro, a turbofish, a closure handed in
# or a trait object. It finds a fn by rustfmt's layout -- the `fn` line and
# the `}` closing it at the same indent -- which the `rustfmt` check keeps
# true. Awk rather than grep, and POSIX awk only: this runs under macOS's,
# Git Bash's and Ubuntu's. An awk that cannot read the program prints no
# offender either, so the scan ends with a `#scanned` line and its absence
# is a failure: silence has to come from a scan that ran.
lock_scan=$(mktemp)
trap 'rm -f "$failures" "$lock_scan"' EXIT
for toml in crates/*/Cargo.toml; do
    # Only a crate that can name wgpu can make a device (Rules 3 and 4 keep
    # the others from it), and its fns are not confused with theirs.
    grep -q -E '^(wgpu|cubara-render)[ .=]' "$toml" && find "$(dirname "$toml")" -name '*.rs'
done | LC_ALL=C sort | awk '
function note_calls(id, s, n,    t, name, prefix, q, kind, k, dot) {
    if (lock_at[id] == 0 && index(s, "gpu_lifecycle::lock()")) lock_at[id] = n
    while (match(s, /[A-Za-z_][A-Za-z0-9_:.]*\(/)) {
        t = substr(s, RSTART, RLENGTH - 1)
        # A method called on what a call returns, `f(x).name(`: the match
        # starts at the letter after the dot, so the dot is read here, or it
        # is lost and `name(` reads as a call to a free fn of that name.
        dot = (RSTART > 1 && substr(s, RSTART - 1, 1) == ".")
        s = substr(s, RSTART + RLENGTH)
        name = t
        while (match(name, /[:.]/)) name = substr(name, RSTART + 1)
        if (name == "") continue
        prefix = substr(t, 1, length(t) - length(name))
        q = ""
        if (prefix == "") kind = dot ? "method" : "free"
        else if (substr(prefix, length(prefix)) == ".") kind = "method"
        else {
            q = substr(prefix, 1, length(prefix) - 2)
            while (match(q, /[:.]/)) q = substr(q, RSTART + 1)
            if (q == "Self") q = owner[id]
            kind = (q ~ /^[A-Z]/) ? "type" : "free"
        }
        k = ++calls[id]
        call_kind[id, k] = kind
        call_q[id, k] = q
        call_name[id, k] = name
        call_line[id, k] = n
    }
}
# Is this the name of a fn here -- `scope` a file, a module, or "" for the
# whole workspace -- and if so, does one of that name make a device? A name
# a narrower scope knows is not looked for in a wider one.
function known(scope, name) { return (scope SUBSEP name) in exists }
function makes(scope, name) { return (scope SUBSEP name) in maker }
function call_makes(id, k,    kind, q, name, f) {
    kind = call_kind[id, k]; q = call_q[id, k]; name = call_name[id, k]; f = fn_file[id]
    if (kind == "method") {
        if (name == "request_adapter" || name == "request_device") return 1
        if (known("M:" f, name)) return makes("M:" f, name)
        return makes("M:", name)
    }
    if (kind == "type") {
        if (q == "Instance" && name == "new") return 1
        if (known("T:" f, q "::" name)) return makes("T:" f, q "::" name)
        return makes("T:", q "::" name)
    }
    if (q != "" && known("S:" q, name)) return makes("S:" q, name)
    if (known("F:" f, name)) return makes("F:" f, name)
    # A free fn of another file: only by a path, or a name this file imports --
    # a bare `run()` is otherwise a local closure, not the bench.rs `run`.
    if (!makes("F:", name)) return 0
    return q != "" || globs[f] || uses[f] ~ ("(^|[^A-Za-z0-9_])" name "([^A-Za-z0-9_]|$)")
}
# What fn `id` is called as, in each scope it can be called from.
function each_name(id, into,    f, o, nm) {
    f = fn_file[id]; o = owner[id]; nm = fn_name[id]
    if (o != "") {
        into["T:" f, o "::" nm] = 1; into["T:", o "::" nm] = 1
        into["M:" f, nm] = 1; into["M:", nm] = 1
    } else {
        into["F:" f, nm] = 1; into["F:", nm] = 1; into["S:" fn_stem[id], nm] = 1
    }
}
# The first call in fn `id` that makes a device and is not under its lock.
function unlocked_maker(id,    k) {
    for (k = 1; k <= calls[id]; k++) {
        if (lock_at[id] != 0 && lock_at[id] <= call_line[id, k]) continue
        if (call_makes(id, k))
            return (call_kind[id, k] == "method" ? "." : (call_q[id, k] != "" ? call_q[id, k] "::" : "")) call_name[id, k]
    }
    return ""
}
{
    file = $0
    # The module a file is: its name, or the directory name for a mod.rs.
    stem = file
    sub(/\/mod\.rs$/, "", stem)
    sub(/\.rs$/, "", stem)
    sub(/^.*\//, "", stem)
    in_fn = 0; in_impl = 0; in_use = 0; pending_test = 0; n = 0
    while ((getline line < file) > 0) {
        n++
        sub(/\r$/, "", line)
        sub(/[ \t]*\/\/.*$/, "", line)
        if (line ~ /^[ \t]*$/) continue
        match(line, /^[ \t]*/)
        ind = RLENGTH
        if (in_use || line ~ /^[ \t]*(pub(\([a-z]+\))? +)?use /) {
            uses[file] = uses[file] " " line
            if (line ~ /::\*/ && line !~ /(super|self)::\*/) globs[file] = 1
            in_use = (line !~ /;$/)
            continue
        }
        if (in_fn) {
            note_calls(cur, line, n)
            if (line ~ /\{$/) sig_done = 1
            if ((ind == fn_indent && line ~ /^[ \t]*\}/) || (!sig_done && line ~ /;$/)) in_fn = 0
            continue
        }
        if (in_impl && ind == impl_indent && line ~ /^[ \t]*\}/) { in_impl = 0; continue }
        if (line ~ /^[ \t]*(unsafe +)?impl[ <]/) {
            s = line
            sub(/^[ \t]*(unsafe +)?impl/, "", s)
            sub(/^<[^>]*>/, "", s)
            i = index(s, " for ")
            if (i) s = substr(s, i + 5)
            sub(/^[ \t]*/, "", s)
            while (match(s, /^[A-Za-z_][A-Za-z0-9_]*::/)) s = substr(s, RLENGTH + 1)
            match(s, /^[A-Za-z_][A-Za-z0-9_]*/)
            impl_owner = substr(s, 1, RLENGTH)
            impl_indent = ind
            in_impl = (line !~ /\}$/)
            pending_test = 0
            continue
        }
        if (line ~ /^[ \t]*#\[/) {
            if (line ~ /^[ \t]*#\[([a-z_]+::)*test\]/) pending_test = 1
            continue
        }
        if (line ~ /^[ \t]*([a-z]+(\([a-z: ]*\))? +)*fn +[A-Za-z_]/) {
            s = line
            sub(/^[ \t]*([a-z]+(\([a-z: ]*\))? +)*fn +/, "", s)
            match(s, /^[A-Za-z_][A-Za-z0-9_]*/)
            cur = ++fns
            fn_name[cur] = substr(s, 1, RLENGTH)
            fn_at[cur] = file ":" n
            fn_file[cur] = file
            fn_stem[cur] = stem
            owner[cur] = (in_impl && ind > impl_indent) ? impl_owner : ""
            is_test[cur] = pending_test
            if (!pending_test) each_name(cur, exists)
            lock_at[cur] = 0
            calls[cur] = 0
            pending_test = 0
            fn_indent = ind
            note_calls(cur, substr(s, RLENGTH + 1), n)
            sig_done = (line ~ /\{$/)
            in_fn = (line !~ /[;}]$/)
            continue
        }
        pending_test = 0
    }
    close(file)
}
END {
    do {
        grew = 0
        for (id = 1; id <= fns; id++) {
            if (is_test[id] || made[id] || unlocked_maker(id) == "") continue
            made[id] = 1
            grew = 1
            each_name(id, maker)
        }
    } while (grew)
    for (id = 1; id <= fns; id++) {
        if (!is_test[id]) continue
        key = unlocked_maker(id)
        if (key != "") print fn_at[id] ": fn " fn_name[id] " -- makes a device through `" key "(`"
    }
    print "#scanned " fns " fns"
}' >"$lock_scan"
grep -v '^#scanned' "$lock_scan" \
    | report "GPU lifecycle lock" "a test makes a GPU device without gpu_lifecycle::lock() taken before it -- take it first, so it drops last (crates/render/tests/common/gpu_lifecycle.rs)"
grep -q '^#scanned [1-9]' "$lock_scan" || echo "(no '#scanned' line, or no fn read)" \
    | report "GPU lifecycle lock" "the scan for tests that make a device did not run to its end -- this awk could not run the program above"

if [ -s "$failures" ]; then
    echo
    echo "$(wc -l <"$failures" | tr -d ' ') architecture rule(s) violated."
    exit 1
fi
echo "OK: architecture rules hold."
