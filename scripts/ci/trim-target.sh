#!/usr/bin/env bash
# Drops what no later run reuses from a Cargo target folder, before main
# saves it as a cache.
#
# A checkout gives every file a new time, so each run builds the workspace's
# own crates again whatever the cache holds. Their outputs are most of a debug
# folder all the same: every test program links in GPUI. Together the caches
# went over the repository's 10 GB, GitHub then evicted some, and the jobs
# that needed those compiled every dependency again.
#
# Usage: scripts/ci/trim-target.sh [TARGET_FOLDER]
# Also trims the folders inside it that cargo llvm-cov, builds for another
# target (such as musl) and the portable container use.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
folder=${1:-${CARGO_TARGET_DIR:-target}}
[[ -d $folder ]] || { echo "No target folder: $folder" >&2; exit 1; }
trim() {
    local profile
    # Cargo marks a target folder it creates, and cleans no other. A folder
    # made for a container or a Flatpak mount has no mark, but Cargo's record
    # of the compiler shows that it built there. With neither, Cargo built
    # nothing there: cargo llvm-cov, for one, builds only in its own folder.
    if [[ ! -e $1/CACHEDIR.TAG ]]; then
        [[ -e $1/.rustc_info.json ]] || return 0
        echo 'Signature: 8a477f597d28d172789f06886806bc55' >"$1/CACHEDIR.TAG"
    fi
    for profile in dev release; do
        cargo clean --locked --workspace --profile "$profile" --target-dir "$@"
    done
}
before=$(du -sk "$folder" | cut -f1)
trim "$folder"
for nested in "$folder"/llvm-cov-target "$folder"/portable/target; do
    if [[ -d $nested ]]; then trim "$nested"; fi
done
for triple in "$folder"/*-*-linux-*; do
    if [[ -d $triple ]]; then trim "$folder" --target "${triple##*/}"; fi
done
after=$(du -sk "$folder" | cut -f1)
printf 'Trimmed %s from %s MB to %s MB\n' "$folder" $((before / 1024)) $((after / 1024))
