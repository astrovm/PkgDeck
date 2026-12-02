#!/usr/bin/env bash
# An exclusion in .cargo/mutants.toml that names a line and column goes
# stale when code above it moves: it then hides nothing, and the mutant it
# was written for comes back as missed. Each such pattern must still match
# a mutant cargo-mutants offers. A pattern with alternatives passes when
# any one of them matches, so pin one line per pattern.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
mutants=$(cargo mutants --workspace --list --no-config)
# The config lists one regex per line. TOML literal strings keep their
# backslashes. Basic strings here use JSON-compatible escapes.
patterns=$(jq -Rr --arg quote "'" '
    sub("^\\s+"; "") | select(startswith($quote + "^crates/") or startswith("\"^crates/")) |
    sub(",?\\s*$"; "") | if startswith($quote) then .[1:-1] else fromjson end
' .cargo/mutants.toml)
pin='\.rs:(\(\?:)?[0-9]'
status=0
while IFS= read -r pattern; do
    [[ $pattern =~ $pin ]] || continue
    if ! grep -qP -- "$pattern" <<<"$mutants"; then
        echo "Stale exclusion in .cargo/mutants.toml, no mutant matches: $pattern" >&2
        status=1
    fi
done <<<"$patterns"
exit "$status"
