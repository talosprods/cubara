#!/usr/bin/env bash
# The CI test jobs' parts add up to the suite.
#
# `.github/workflows/ci.yml` runs the suite as several jobs on a runner (its
# `check` job, one for each `part` of the matrix), because one runner took two
# to three hours over it; a runner there are too few of runs the one part `all`
# instead, the whole suite in one job. Which tests a part runs is decided in
# that file's Test step, by cargo's own package selection and one split by
# name, so the parts are the suite by construction -- as long as the file's own
# lists agree with each other. This holds them to each other. What it catches,
# each of which would lose tests with every job green:
#
#   1. a part with tests named for it in the Test step, and no job that runs it
#      (taken out of the matrix, or never put in);
#   2. a part of the matrix the Test step names no tests for (that one fails
#      at run time too; here it fails in ten seconds instead of an hour);
#   3. a step guarded by `matrix.part == '...'` naming a part that does not
#      exist (a typo there skips the step for good);
#   4. the `rest` part leaving out a package no other part runs, or another
#      part running a package `rest` does not leave out (run twice, not lost,
#      but then the parts are not what the comment says);
#   5. a part filtered by a name written into its own line (nothing would run
#      the tests the filter leaves out): the one split by name reads
#      `GAME_ALONE`, which the part that skips and the part that runs share;
#   6. `GAME_ALONE` empty, or read by only one of the two;
#   7. the radius-64 smoke test skipped with no step left that runs it;
#   8. the Test step no longer under `shell: bash`, which is what gives it
#      `pipefail`: cargo is piped into `tee`, and a failed test would pass;
#   9. a runner outside the list given a part that is only a piece of the
#      suite, or the `all` part leaving a package out;
#  10. a step that one kind of runner has and the other has lost: a guard that
#      names a part of the split and not `all`, or the other way round;
#  11. one of the three runners gone from the matrix.
#
#   ./scripts/check-ci-test-parts.sh             # the workflow in this tree
#   ./scripts/check-ci-test-parts.sh --selftest  # each of the above, injected
#
# The self-test is this check seen to fail: it writes the workflow sixteen
# times with one defect each and requires every one to be refused for that defect,
# then requires the real file to pass (CLAUDE.md, "A test that has never been
# seen to fail is not yet evidence"). It then runs the Test step's own script
# with a `cargo` that only prints, under the shell `shell: bash` is on a
# runner, which pins what each part hands cargo and the step's four refusals:
# a cargo that failed, a part that ran no test, a name in `GAME_ALONE` that no
# test has, and a part with no tests named for it.
set -uo pipefail
cd "$(dirname "$0")/.."

WORKFLOW=".github/workflows/ci.yml"

# Every finding of the workflow file `$1`, one a line; nothing if it is sound.
findings() {
    # Comments are not the workflow: this file's own explain these very lists.
    local wf
    wf=$(mktemp)
    grep -vE '^[[:space:]]*#' "$1" >"$wf"
    findings_of "$wf"
    rm -f "$wf"
}

findings_of() {
    local wf="$1"

    # The parts a runner of the list is split into, and the part each runner
    # outside the list runs (`include:` entries, `part: <name>`).
    local split included parts
    split=$(sed -nE 's/^[[:space:]]*part:[[:space:]]*\[(.*)\][[:space:]]*$/\1/p' "$wf" |
        tr ',' '\n' | tr -d ' ' | sed '/^$/d' | sort)
    if [ "$(grep -cE '^[[:space:]]*part:[[:space:]]*\[' "$wf")" != 1 ] || [ -z "$split" ]; then
        echo "expected one 'part: [...]' line with the parts of the matrix"
        return
    fi
    included=$(sed -nE 's/^[[:space:]]*part:[[:space:]]*([a-z0-9_-]+)[[:space:]]*$/\1/p' "$wf" | sort -u)
    parts=$(printf '%s\n%s\n' "$split" "$included" | sed '/^$/d' | sort -u)

    local p
    for p in $included; do
        [ "$p" = all ] ||
            echo "a runner outside the list runs only the part '$p': the one job of such a runner is 'all', the whole suite"
    done
    if echo "$split" | grep -qx all; then
        echo "'all' is the whole suite in one job, and here it is one of the parts a runner is split into"
    fi

    # The three runners, each in the list or outside it.
    local runners
    runners=$({
        sed -nE 's/^[[:space:]]*os:[[:space:]]*\[(.*)\][[:space:]]*$/\1/p' "$wf" | tr ',' '\n' | tr -d ' '
        sed -nE 's/^[[:space:]]*-[[:space:]]*os:[[:space:]]*([a-z0-9_.-]+)[[:space:]]*$/\1/p' "$wf"
    } | sed '/^$/d' | sort -u)
    for p in macos-latest windows-latest ubuntu-latest; do
        echo "$runners" | grep -qx "$p" ||
            echo "the matrix runs nothing on '$p'"
    done

    # The arms of the Test step's `case`: `name)  set -- <cargo's arguments> ;;`.
    local block arms
    block=$(awk '/case "[$][{][{] matrix[.]part [}][}]" in/ {on = 1; next} /^[[:space:]]*esac/ {on = 0} on' "$wf")
    arms=$(echo "$block" | sed -nE 's/^[[:space:]]*([a-z0-9_-]+)\)[[:space:]]+set -- .*/\1/p' | sort)
    if [ -z "$arms" ]; then
        echo "the Test step's 'case \"\${{ matrix.part }}\" in' names no part"
        return
    fi

    for p in $arms; do
        echo "$parts" | grep -qx "$p" ||
            echo "the Test step names tests for the part '$p', and the matrix has no such part: no job runs them"
    done
    for p in $parts; do
        echo "$arms" | grep -qx "$p" ||
            echo "the matrix has the part '$p', and the Test step names no tests for it"
    done

    # Every part a step is guarded by exists.
    local named
    named=$({
        grep -oE "matrix\.part [!=]= '[^']*'" "$wf" | sed -E "s/.*'([^']*)'/\1/"
        grep -oE '[{][{] matrix[.]part [}][}]" = [a-z0-9_-]+' "$wf" | sed -E 's/.* = //'
    } | sort -u)
    for p in $named; do
        echo "$parts" | grep -qx "$p" ||
            echo "a step is guarded by the part '$p', which the matrix does not have: it never runs"
    done

    # A step both kinds of runner have: a guard on a part of the split and no
    # runner (`matrix.os`) has to name `all` too, and the other way round, or
    # the step is lost on one kind with every job green.
    local guard has_split
    if [ -n "$included" ]; then
        while IFS= read -r guard; do
            case "$guard" in *matrix.os*) continue ;; esac
            has_split=no
            for p in $split; do
                case "$guard" in *"matrix.part == '$p'"*) has_split=yes ;; esac
            done
            case "$guard" in
            *"matrix.part == 'all'"*)
                [ "$has_split" = yes ] ||
                    echo "a step runs in the part 'all' and in no part of the split: $(echo "$guard" | sed -E 's/^[[:space:]]*//')"
                ;;
            *)
                [ "$has_split" = no ] ||
                    echo "a step runs in a part of the split and not in the part 'all': $(echo "$guard" | sed -E 's/^[[:space:]]*//')"
                ;;
            esac
        done < <(grep -E '^[[:space:]]*if:.*matrix\.part' "$wf")
    fi

    # The packages: `all` is the workspace, and `rest` is the workspace less
    # exactly the packages the other parts run.
    local all_line
    all_line=$(echo "$block" | grep -E '^[[:space:]]*all\)')
    if [ -n "$all_line" ]; then
        echo "$all_line" | grep -q -- '--workspace' ||
            echo "the 'all' part does not run the workspace"
        for p in $(echo "$all_line" | grep -oE -- '(--exclude|-p) [a-z0-9_-]+' | sed -E 's/^(--exclude|-p) //'); do
            echo "the 'all' part is not the whole workspace: it names the package '$p'"
        done
    fi
    local rest_line excluded selected
    rest_line=$(echo "$block" | grep -E '^[[:space:]]*rest\)')
    if ! echo "$rest_line" | grep -q -- '--workspace'; then
        echo "the 'rest' part does not run the workspace"
    fi
    excluded=$(echo "$rest_line" | grep -oE -- '--exclude [a-z0-9_-]+' | sed 's/--exclude //' | sort -u)
    selected=$(echo "$block" | grep -vE '^[[:space:]]*(rest|all)\)' | grep -oE -- '-p [a-z0-9_-]+' | sed 's/-p //' | sort -u)
    for p in $excluded; do
        echo "$selected" | grep -qx "$p" ||
            echo "the 'rest' part leaves out the package '$p', and no other part runs it"
    done
    for p in $selected; do
        echo "$excluded" | grep -qx "$p" ||
            echo "a part runs the package '$p', which the 'rest' part does not leave out"
    done

    # What each part hands the test binaries (after `--`): nothing, the
    # radius-64 skip, or one of the two halves of GAME_ALONE.
    local line name args rest_of
    while IFS= read -r line; do
        name=$(echo "$line" | sed -nE 's/^[[:space:]]*([a-z0-9_-]+)\).*/\1/p')
        [ -n "$name" ] || continue
        # Cargo's arguments, then what follows their lone `--`.
        args=$(echo "$line" |
            sed -E 's/^[[:space:]]*[a-z0-9_-]+\)[[:space:]]+set -- //; s/[[:space:]]*;;[[:space:]]*$//' |
            awk '{ seen = 0; out = ""; for (i = 1; i <= NF; i++) { if (seen) out = out " " $i; else if ($i == "--") seen = 1 } print out }')
        rest_of=$(echo "$args" |
            sed -e 's/"[$][{]skip_alone\[@\][}]"//' -e 's/"[$][{]alone\[@\][}]"//' \
                -e 's/--skip radius_64_world_load_settles_within_budget//' | tr -d ' ')
        [ -z "$rest_of" ] ||
            echo "the part '$name' filters its tests by '$rest_of', written into its own line: nothing runs what that leaves out"
    done <<<"$block"

    local runs skips
    runs=$(echo "$block" | grep -cF '"${alone[@]}"')
    skips=$(echo "$block" | grep -cF '"${skip_alone[@]}"')
    if [ "$runs" != 1 ] || [ "$skips" != 1 ]; then
        echo "GAME_ALONE must be run by one part and skipped by one ($runs run it, $skips skip it)"
    elif [ "$(echo "$block" | grep -F '"${alone[@]}"' | grep -oE -- '-p [a-z0-9_-]+')" != \
        "$(echo "$block" | grep -F '"${skip_alone[@]}"' | grep -oE -- '-p [a-z0-9_-]+')" ]; then
        echo "the part that runs GAME_ALONE and the part that skips it are of different packages"
    fi
    if ! grep -qE '^[[:space:]]*GAME_ALONE:[[:space:]]*"[^" ][^"]*"' "$wf"; then
        echo "GAME_ALONE is empty or not set: the two parts of the game would each run all of it"
    fi

    # The step pipes cargo into `tee`. Only `shell: bash` gives the step
    # `pipefail` on every runner; without it a failed test fails nothing.
    if [ "$(awk '/^      - name: Test$/ { getline; print; exit }' "$wf" | tr -d ' ')" != "shell:bash" ]; then
        echo "the Test step does not run under 'shell: bash': a failed cargo test would not fail it through the pipe"
    fi

    # The radius-64 smoke test: a part that skips it in the Test step runs the
    # step that is its own.
    local smoke_guard
    if echo "$block" | grep -q -- '--skip radius_64_world_load_settles_within_budget'; then
        if ! grep -qE '^[[:space:]]*run: cargo test -p cubara-world --test radius_64_smoke' "$wf"; then
            echo "the radius-64 smoke test is skipped, and no step runs it"
        else
            smoke_guard=$(grep -B1 -E '^[[:space:]]*run: cargo test -p cubara-world --test radius_64_smoke' "$wf" | grep -E '^[[:space:]]*if:' || true)
            if [ -n "$smoke_guard" ]; then
                for p in $(echo "$block" | grep -- '--skip radius_64_world_load_settles_within_budget' |
                    sed -nE 's/^[[:space:]]*([a-z0-9_-]+)\).*/\1/p'); do
                    case "$smoke_guard" in
                    *"matrix.part == '$p'"*) ;;
                    *) echo "the part '$p' skips the radius-64 smoke test, and the step that runs it leaves that part out" ;;
                    esac
                done
            fi
        fi
    fi
}

check() {
    local out
    out=$(findings "$1")
    if [ -n "$out" ]; then
        echo "$out" | sed 's/^/  ✗ /'
        return 1
    fi
    return 0
}

# One defect: `$1` its name, `$2` the sed script that makes it, `$3` what the
# finding must say. The mutated file must differ from the real one (or the sed
# no longer matches and the defect was never made), and must be refused for
# this defect: a file refused for something else proves nothing about it.
selftest_one() {
    local name="$1" script="$2" expect="$3" tmp out
    tmp=$(mktemp)
    sed -E "$script" "$WORKFLOW" >"$tmp"
    if cmp -s "$tmp" "$WORKFLOW"; then
        echo "  ✗ $name: the defect was not made (the workflow no longer has the line it edits)"
        rm -f "$tmp"
        return 1
    fi
    out=$(findings "$tmp")
    rm -f "$tmp"
    if ! echo "$out" | grep -qF -- "$expect"; then
        echo "  ✗ $name: not refused for it (expected: $expect)"
        [ -z "$out" ] || echo "$out" | sed 's/^/      said: /'
        return 1
    fi
    echo "  ✓ refused: $name"
    return 0
}

# The Test step's script as the runner gets it, for the part `$1`: the lines
# of its `run: |`, less their indent, with the one expression it holds filled in.
step_script() {
    awk '
        /^      - name: Test$/ { found = 1; next }
        found && /^        run: \|$/ { on = 1; next }
        on && /^          / { print substr($0, 11); next }
        on && /^$/ { print ""; next }
        on { exit }
    ' "$WORKFLOW" | sed "s/[$][{][{] matrix[.]part [}][}]/$1/g"
}

# The step run for the part `$1` with GAME_ALONE `$2`, by a `cargo` that prints
# the lines `$3`, ends with the status `$4` and does nothing else. Leaves the
# step's exit status in `step_status` and what cargo was given in `step_cargo`.
# The shell is the one GitHub runs a `shell: bash` step with.
run_step() {
    local dir
    dir=$(mktemp -d)
    printf '%s\n' "$3" >"$dir/canned"
    printf '#!/bin/sh\necho "$*" >"%s/args"\ncat "%s/canned"\nexit %s\n' "$dir" "$dir" "$4" >"$dir/cargo"
    chmod +x "$dir/cargo"
    step_script "$1" >"$dir/step.sh"
    (cd "$dir" && GAME_ALONE="$2" PATH="$dir:$PATH" bash --noprofile --norc -eo pipefail step.sh) >"$dir/out" 2>&1
    step_status=$?
    step_cargo=$(cat "$dir/args" 2>/dev/null || true)
    rm -rf "$dir"
}

# `$1` what is shown, `$2` the part, `$3` GAME_ALONE, `$4` cargo's lines, `$5`
# the status the step must end with (0, or "fails"), `$6` what cargo must have
# been given ("-" if it must not have been run at all), `$7` the status cargo
# itself ends with (0 if not given).
selftest_step() {
    run_step "$2" "$3" "$4" "${7:-0}"
    if [ "$5" = 0 ] && [ "$step_status" != 0 ]; then
        echo "  ✗ $1: the step failed ($step_status)"
        return 1
    fi
    if [ "$5" = fails ] && [ "$step_status" = 0 ]; then
        echo "  ✗ $1: the step passed"
        return 1
    fi
    if [ "$6" = "-" ] && [ -n "$step_cargo" ]; then
        echo "  ✗ $1: cargo was run ($step_cargo)"
        return 1
    fi
    if [ "$6" != "-" ] && [ "$step_cargo" != "$6" ]; then
        echo "  ✗ $1: cargo was given '$step_cargo', not '$6'"
        return 1
    fi
    echo "  ✓ $1"
    return 0
}

if [ "${1:-}" = "--selftest" ]; then
    echo "== the CI test parts' check, each defect injected =="
    bad=0
    selftest_one "a part taken out of the matrix" \
        's/^([[:space:]]*part: \[.*), game-alone\]/\1]/' \
        "names tests for the part 'game-alone', and the matrix has no such part" || bad=1
    selftest_one "a part in the matrix with no tests named for it" \
        's/^([[:space:]]*part: \[.*)\]/\1, extra]/' \
        "the matrix has the part 'extra', and the Test step names no tests for it" || bad=1
    selftest_one "a part's tests no longer named" \
        '/^[[:space:]]*world\)[[:space:]]+set -- /d' \
        "the matrix has the part 'world', and the Test step names no tests for it" || bad=1
    selftest_one "a step guarded by a part that does not exist" \
        "s/matrix\.part == 'world' && matrix\.os/matrix.part == 'wrold' \&\& matrix.os/" \
        "guarded by the part 'wrold', which the matrix does not have" || bad=1
    selftest_one "the one-job runner given a piece of the suite" \
        's/^([[:space:]]*part: )all$/\1rest/' \
        "a runner outside the list runs only the part 'rest'" || bad=1
    selftest_one "the 'all' part leaving a package out" \
        's/^([[:space:]]*all\)[[:space:]]+set -- --workspace )/\1--exclude cubara-sim /' \
        "the 'all' part is not the whole workspace: it names the package 'cubara-sim'" || bad=1
    selftest_one "Clippy lost on the one-job runner" \
        "/^      - name: Clippy\$/{n;s/ \|\| matrix\.part == 'all'//;}" \
        "a step runs in a part of the split and not in the part 'all': if: matrix.part == 'rest'" || bad=1
    selftest_one "the smoke test lost on the one-job runner" \
        "/^      - name: Radius-64 world-load smoke test\$/{n;s/ \|\| matrix\.part == 'all'//;}" \
        "the part 'all' skips the radius-64 smoke test, and the step that runs it leaves that part out" || bad=1
    selftest_one "a runner gone from the matrix" \
        '/^[[:space:]]*-[[:space:]]*os: macos-latest$/,/^[[:space:]]*part: all$/d' \
        "the matrix runs nothing on 'macos-latest'" || bad=1
    selftest_one "a package left out of 'rest' that no part runs" \
        's/--exclude cubara-world --exclude cubara /--exclude cubara-world --exclude cubara --exclude cubara-sim /' \
        "leaves out the package 'cubara-sim', and no other part runs it" || bad=1
    selftest_one "a part filtered by a name of its own" \
        's/^([[:space:]]*game\)[[:space:]]+set -- -p cubara -- )"[$][{]skip_alone\[@\][}]"/\1streaming::/' \
        "the part 'game' filters its tests by 'streaming::'" || bad=1
    selftest_one "a package run by a part and by 'rest' too" \
        's/--exclude cubara-world --exclude cubara /--exclude cubara /' \
        "runs the package 'cubara-world', which the 'rest' part does not leave out" || bad=1
    selftest_one "GAME_ALONE skipped by one part and run by none" \
        's/^([[:space:]]*game-alone\)[[:space:]]+set -- -p cubara -- )"[$][{]alone\[@\][}]"/\1/' \
        "GAME_ALONE must be run by one part and skipped by one (0 run it, 1 skip it)" || bad=1
    selftest_one "GAME_ALONE empty" \
        's/^([[:space:]]*GAME_ALONE:[[:space:]]*)"[^"]*"/\1""/' \
        "GAME_ALONE is empty or not set" || bad=1
    selftest_one "the Test step's shell no longer bash" \
        '/^      - name: Test$/{n;/^[[:space:]]*shell: bash$/d;}' \
        "the Test step does not run under 'shell: bash'" || bad=1
    selftest_one "the smoke test's step gone" \
        '/^[[:space:]]*run: cargo test -p cubara-world --test radius_64_smoke/d' \
        "the radius-64 smoke test is skipped, and no step runs it" || bad=1
    if ! check "$WORKFLOW"; then
        echo "  ✗ the real workflow is refused"
        bad=1
    else
        echo "  ✓ the real workflow passes"
    fi

    echo "== the Test step itself, with a cargo that only prints =="
    ran='test arena_capacity::tests::one ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 580 filtered out; finished in 1.00s'
    none='test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 581 filtered out; finished in 0.00s'
    selftest_step "all: the workspace, less the smoke test" all "arena_capacity::" "$ran" 0 \
        "test --no-fail-fast --workspace -- --skip radius_64_world_load_settles_within_budget --show-output" || bad=1
    selftest_step "rest: the workspace less the two packages with jobs of their own" rest "arena_capacity::" "$ran" 0 \
        "test --no-fail-fast --workspace --exclude cubara-world --exclude cubara -- --show-output" || bad=1
    selftest_step "world: its package, less the smoke test" world "arena_capacity::" "$ran" 0 \
        "test --no-fail-fast -p cubara-world -- --skip radius_64_world_load_settles_within_budget --show-output" || bad=1
    selftest_step "game: the game's package, skipping GAME_ALONE" game "arena_capacity::" "$ran" 0 \
        "test --no-fail-fast -p cubara -- --skip arena_capacity:: --show-output" || bad=1
    selftest_step "game-alone: the game's package, GAME_ALONE only" game-alone "arena_capacity::" "$ran" 0 \
        "test --no-fail-fast -p cubara -- arena_capacity:: --show-output" || bad=1
    selftest_step "two names in GAME_ALONE are both skipped" game "arena_capacity:: reload::" "$ran" 0 \
        "test --no-fail-fast -p cubara -- --skip arena_capacity:: --skip reload:: --show-output" || bad=1
    selftest_step "refused: a cargo test that failed, whatever it printed" world "arena_capacity::" "$ran" fails \
        "test --no-fail-fast -p cubara-world -- --skip radius_64_world_load_settles_within_budget --show-output" 101 || bad=1
    # (Not `game-alone` here: its names' refusal below would fail it as well,
    # and this line would then pass with the refusal it is about deleted.)
    selftest_step "refused: a part that ran no test" world "arena_capacity::" "$none" fails \
        "test --no-fail-fast -p cubara-world -- --skip radius_64_world_load_settles_within_budget --show-output" || bad=1
    selftest_step "refused: a name in GAME_ALONE that no test has" game-alone "arena_capacity:: gone::" "$ran" fails \
        "test --no-fail-fast -p cubara -- arena_capacity:: gone:: --show-output" || bad=1
    selftest_step "refused: a part the step names no tests for" extra "arena_capacity::" "$ran" fails "-" || bad=1
    [ "$bad" = 0 ] || {
        echo "CI test parts self-test FAILED."
        exit 1
    }
    echo "CI test parts self-test passed."
    exit 0
fi

echo "== the CI test jobs' parts add up to the suite (.github/workflows/ci.yml) =="
if ! check "${1:-$WORKFLOW}"; then
    echo "CI test parts check FAILED."
    exit 1
fi
echo "  ✓ every part has a job and tests named for it; 'rest' leaves out what the others run"
echo "CI test parts check passed."
