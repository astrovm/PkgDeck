#!/usr/bin/env bash
# An exclusion in .cargo/mutants.toml that names a line and column goes
# stale when code above it moves: it then hides nothing, and the mutant it
# was written for comes back as missed. Each such pattern must still match
# a mutant cargo-mutants offers. A pattern with alternatives passes when
# any one of them matches, so pin one line per pattern.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
mutants=$(cargo mutants --workspace --list --no-config)
status=0
while IFS= read -r pattern; do
    if ! grep -qP -- "$pattern" <<<"$mutants"; then
        echo "Stale exclusion in .cargo/mutants.toml, no mutant matches: $pattern" >&2
        status=1
    fi
done < <(sed -n "s/^ *'\(\^crates\/[^']*\.rs:(\{0,1\}\(?:\)\{0,1\}[0-9][^']*\)',\{0,1\}$/\1/p" .cargo/mutants.toml)
exit "$status"
