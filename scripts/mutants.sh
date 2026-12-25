#!/usr/bin/env bash
# Mutation testing: cargo-mutants changes the code in small ways, such as
# flipping a comparison or emptying a function, and runs its crate's tests
# for each change. A change no test notices is a missed mutant: code whose
# behavior nothing checks.
# Usage: scripts/mutants.sh diff BASE [K/N]  mutants in the Rust lines changed
#                                           since BASE, or the Kth of N parts
#        scripts/mutants.sh count BASE      how many mutants `diff BASE` has
#        scripts/mutants.sh shard K/N       the Kth of N equal parts of every mutant
#        scripts/mutants.sh replay LIST     only the mutants named in the file LIST,
#                                           one a line, as a report prints them
# K counts from 0.
# Exits 2 when a mutant was missed and 3 when one timed out (cargo-mutants).
# Results land in build/mutants/mutants.out, or PKGDECK_MUTANTS_OUTPUT.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
source scripts/dev-env.sh
usage='Usage: scripts/mutants.sh diff BASE [K/N] | count BASE | shard K/N | replay LIST'
# Release 27.1.0 ignores exclude_re for mutants that delete a struct
# literal's field. Upstream fixed it at this revision, not released yet.
repository=https://github.com/sourcefrog/cargo-mutants
revision=6c720ae82a1784b84cfa06066f7b0d59ed1798d0
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
if ! cargo "+$toolchain" install --list 2>/dev/null | grep -qF "($repository?rev=$revision#"; then
    # Unlocked, so it builds with crossbeam-epoch 0.9.20 or later: its lock
    # file pins 0.9.18 (RUSTSEC-2026-0204).
    cargo "+$toolchain" install --git "$repository" --rev "$revision" cargo-mutants
fi
# An exclusion pinned to a line and column must still name a mutant.
scripts/check-mutant-exclusions.sh
output=${PKGDECK_MUTANTS_OUTPUT:-build/mutants}
mkdir -p "$output"
args=(--workspace --no-shuffle --output "$output"
    --timeout "${PKGDECK_MUTANTS_TIMEOUT:-300}"
    # Only what the tests run. Every mutant otherwise links the examples too,
    # and looks for documentation tests, which the workspace does not have.
    --cargo-arg=--tests)
# A CI checkout is disposable: mutate it in place, so the restored build
# cache serves every mutant. Elsewhere cargo-mutants works on a copy.
if [[ -n ${CI:-} ]]; then args+=(--in-place); fi
# Every mutant links its crate's tests again, and most of that is copying
# GPUI's debug information, which no test reads. GCC looks for its linker in
# COMPILER_PATH first.
if [[ $(uname -s) == Linux ]] && command -v ld.lld >/dev/null; then
    mkdir -p "$output/linker"
    printf '#!/bin/sh\nexec ld.lld --strip-debug "$@"\n' >"$output/linker/ld"
    chmod +x "$output/linker/ld"
    COMPILER_PATH=$(cd "$output/linker" && pwd)
    export COMPILER_PATH
fi
case "${1:-}" in
    diff | count)
        base=${2:?$usage}
        diff="$output/changes.diff"
        git diff "$(git merge-base "$base" HEAD)" HEAD -- '*.rs' > "$diff"
        if [[ $1 == count ]]; then
            listed=
            if [[ -s $diff ]]; then
                listed=$(cargo mutants --workspace --list --in-diff "$diff")
            fi
            grep -c . <<<"$listed" || true
            exit 0
        fi
        if [[ ! -s $diff ]]; then
            echo 'No Rust changes to mutate.'
            exit 0
        fi
        # CI tests the unchanged code in its own jobs. The other modes test it
        # first, with the flags and the linker the mutants get: if those broke
        # a test, every mutant would look caught.
        args+=(--in-diff "$diff" --baseline skip)
        if [[ -n ${3:-} ]]; then args+=(--shard "$3"); fi
        ;;
    shard)
        args+=(--shard "${2:?$usage}")
        ;;
    replay)
        # To check a fix for a missed mutant: the names from the report,
        # with the line and column the code has now. cargo-mutants takes
        # files and patterns, so each name becomes its file and a pattern
        # that matches that name alone.
        list=${2:?$usage}
        named="$output/replay-named.txt"
        : >"$named"
        select=()
        # The last line counts with or without its line end.
        while IFS= read -r mutant || [[ -n $mutant ]]; do
            [[ -n $mutant ]] || continue
            select+=(--file "${mutant%%:*}" --re "^$(sed 's/[][\\.*+?(){}|^$]/\\&/g' <<<"$mutant")\$")
            printf '%s\n' "$mutant" >>"$named"
        done <"$list"
        [[ -s $named ]] || { echo "No mutants named in $list." >&2; exit 2; }
        # cargo-mutants skips a name that is no mutant without a word, and
        # the run would look as if every listed mutant was caught.
        absent=$(LC_ALL=C comm -23 <(LC_ALL=C sort -u "$named") <(cargo mutants --workspace --list "${select[@]}" | LC_ALL=C sort -u))
        if [[ -n $absent ]]; then
            printf 'Not a mutant now (its line moved, or .cargo/mutants.toml excludes it):\n%s\n' "$absent" >&2
            exit 2
        fi
        args+=("${select[@]}")
        ;;
    *)
        echo "$usage" >&2
        exit 2
        ;;
esac
# A mutant can allocate forever. Without a limit it fills the runner's memory and
# GitHub shuts the runner down, which loses every mutant in the part. With one, the
# test aborts and the mutant counts as caught. Only test programs get the limit,
# not rustc. 8 GiB is half of a hosted runner.
if command -v prlimit >/dev/null; then
    export "CARGO_TARGET_$(uname -m | tr '[:lower:]' '[:upper:]')_UNKNOWN_LINUX_GNU_RUNNER=prlimit --as=$((8 << 30))"
fi
cargo mutants "${args[@]}"
