#!/usr/bin/env bash
# An exclusion in .cargo/mutants.toml that names a line and column goes
# stale when code above it moves: it then hides nothing, and the mutant it
# was written for comes back as missed. Each such pattern must still match
# a mutant cargo-mutants offers. A pattern with alternatives passes when
# any one of them matches, so pin one line per pattern.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
mutants=$(cargo mutants --workspace --list --no-config)
# Cargo reads arbitrary TOML values from workspace metadata. Use its parser
# so comments, quoting, and escapes have the same meaning as in the config.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
{
    echo '[workspace.metadata.mutants]'
    cat .cargo/mutants.toml
} >"$work/Cargo.toml"
cargo metadata --offline --no-deps --format-version 1 --manifest-path "$work/Cargo.toml" |
    jq -j '(.metadata.mutants.exclude_re // [])[] | ., "\u0000"' >"$work/patterns"
pin='\.rs:(\(\?:)?[0-9]'
status=0
while IFS= read -r -d '' pattern; do
    [[ $pattern =~ $pin ]] || continue
    if ! grep -qP -- "$pattern" <<<"$mutants"; then
        echo "Stale exclusion in .cargo/mutants.toml, no mutant matches: $pattern" >&2
        status=1
    fi
done <"$work/patterns"
exit "$status"
