#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
scripts/tests/release-packages.sh
scripts/tests/homebrew-style.sh
scripts/tests/verify-flow.sh
# Both Mac jobs must run on Intel without building GNU coreutils from source.
# The terminal fixtures enforce their own deadline.
if sed -n '/^  test-macos:$/,/^  [a-z-]*:$/p; /^  package-macos:$/,/^  [a-z-]*:$/p' .github/workflows/ci.yml |
    grep -E 'coreutils|/libexec/gnubin'; then
    echo 'The macOS jobs must not depend on Homebrew coreutils.' >&2
    exit 1
fi
# KDE opens links and package files with the highest InitialPreference
# when nobody picked an app. Discover's Flatpak link handler has 5.
preference=$(sed -n 's/^InitialPreference=//p' assets/io.github.astrovm.PkgDeck.desktop)
(( ${preference:-0} > 5 )) || { echo "InitialPreference must beat Discover's 5"; exit 1; }
# Flatpak shows the version of the newest AppStream release, so each
# version bump adds one.
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
release=$(grep -o '<release version="[^"]*"' assets/io.github.astrovm.PkgDeck.metainfo.xml | head -1)
[[ $release == "<release version=\"$version\"" ]] || {
    echo "The newest AppStream release must be $version, found ${release:-none}"
    exit 1
}
# cargo install inside this checkout names the pinned toolchain or runs from
# elsewhere: otherwise rust-toolchain.toml picks it and cargo warns.
bare=$(grep -rnE 'cargo install( |$)' scripts containers .github \
    | grep -vE ':[0-9]+:[[:space:]]*#|cargo "\+[$]toolchain" install|cd / && cargo install|install --list' || true)
[[ -z $bare ]] || { printf 'Name the pinned toolchain (cargo +TOOLCHAIN install) or install from outside the checkout:\n%s\n' "$bare"; exit 1; }
# A failure report from an ERR trap skips subshells: bash 3.2, the macOS one,
# runs it for every expected failure inside $(...) || true.
unguarded=$(grep -rnE "trap [^-].* ERR" scripts | grep -v BASH_SUBSHELL || true)
[[ -z $unguarded ]] || { printf 'Guard ERR traps with (( BASH_SUBSHELL )):\n%s\n' "$unguarded"; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Most checks below print nothing when they fail.
trap '(( BASH_SUBSHELL )) || echo "infrastructure.sh failed at line $LINENO: $BASH_COMMAND" >&2' ERR
# cargo-mutants leaves test code alone only under a plain #[cfg(test)]. It
# does not read cfg(all(test, ...)), so test-only code under one is mutated
# like app code and comes back as missed or timed out. The check finds
# `test` as one of the conditions of an attribute's all(...), wherever it
# stands, also in an attribute that rustfmt wrapped over several lines. A
# comment may name the form.
mixed_cfg() {
    local nested='\(([^()]|\([^()]*\))*\)'
    grep -rnE --include='*.rs' "#!?\[cfg\(all\((([^()]|$nested)*, *)?test *[,)]" "$@" \
        | grep -vE '^[^:]+:[0-9]+:[[:space:]]*//' || true
    # A wrapped attribute: `test,` on its own line before the attribute ends.
    find "$@" -name '*.rs' -exec awk '
        FNR == 1 { wrapped = 0 }
        /#!?\[cfg\(all\($/ { wrapped = 1; next }
        wrapped && /^[[:space:]]*\)\)\]/ { wrapped = 0 }
        wrapped && /^[[:space:]]*test,?$/ { print FILENAME ":" FNR ":" $0 }
    ' {} +
}
cfg_fixture="$work/cfg"
mkdir -p "$cfg_fixture/stopped" "$cfg_fixture/allowed"
cat >"$cfg_fixture/stopped/forms.rs" <<'RUST'
#[cfg(all(test, target_os = "linux"))]
#[cfg(all(unix, test))]
#[cfg(all(unix, test, debug_assertions))]
#[cfg(all(any(a, b), test))]
#[cfg(all(not(any(target_os = "linux", target_os = "macos")), test))]
#![cfg(all(test, unix))]
#[cfg(all(
    target_os = "linux",
    test,
))]
RUST
cat >"$cfg_fixture/allowed/forms.rs" <<'RUST'
#[cfg(test)]
#[cfg(any(test, target_os = "macos"))]
#[cfg(all(not(test), unix))]
#[cfg(not(all(test, target_os = "linux")))]
#[cfg(all(feature = "test", unix))]
#[cfg(all(test_support, unix))]
// Not #[cfg(all(test, unix))]: cargo-mutants would mutate it.
#[cfg(all(
    target_os = "linux",
    not(test),
))]
fn f() {
    let x = 1; // as cfg(all(test, unix)) would
    Config {
        name,
        test,
    }
}
RUST
stopped=$(mixed_cfg "$cfg_fixture/stopped" | wc -l)
(( stopped == 7 )) || { echo "The cfg(all(test)) check finds $stopped of 7 forms"; exit 1; }
allowed=$(mixed_cfg "$cfg_fixture/allowed")
[[ -z $allowed ]] || { printf 'The cfg(all(test)) check stops a form that is fine:\n%s\n' "$allowed"; exit 1; }
mixed=$(mixed_cfg crates)
[[ -z $mixed ]] || { printf 'Write #[cfg(test)] on its own line and the other condition on the next:\n%s\n' "$mixed"; exit 1; }
expect_code() {
    local expected=$1
    shift
    local actual=0
    "$@" >"$work/output" 2>&1 || actual=$?
    [[ $actual == "$expected" ]] || {
        cat "$work/output"
        echo "Expected $expected, got $actual"
        exit 1
    }
}
(
    source scripts/ci/cask-receipt.sh
    # Homebrew can refuse to load an untrusted tap's recipe after uninstall.
    # Verify both the installed list and the receipt on disk.
    mkdir "$work/brew-bin"
    cat >"$work/brew-bin/brew" <<'BREW'
#!/bin/sh
if [ "$*" = '--caskroom' ]; then
    printf '%s\n' "$PKGDECK_CASKROOM"
    exit 0
fi
[ "$*" = 'info --json=v2 --cask --installed' ] || exit 2
cat
exit "${PKGDECK_BREW_STATUS:-0}"
BREW
    chmod +x "$work/brew-bin/brew"
    expect_receipt() {
        local status=$1
        shift
        PATH="$work/brew-bin:$PATH" expect_code "$status" check_cask_receipt "$@"
    }
    export PKGDECK_CASKROOM="$work/Caskroom"
    mkdir -p "$PKGDECK_CASKROOM/app/.metadata"
    installed="$PKGDECK_CASKROOM/app/.metadata/INSTALL_RECEIPT.json"
    printf '%s\n' '{"source":{"tap":"pkgdeck/fixtures"}}' >"$installed"
    receipt='{"casks":[{"full_token":"pkgdeck/fixtures/app","installed":"1.2.3"}]}'
    expect_receipt 0 pkgdeck/fixtures/app true "$work/receipt" <<<"$receipt"
    [[ $(cat "$work/receipt") == "$receipt" ]]
    expect_receipt 1 pkgdeck/fixtures/app false <<<"$receipt"
    expect_receipt 1 other/tap/app true <<<"$receipt"
    # An unreadable receipt can be missing from a successful inventory.
    printf 'broken' >"$installed"
    expect_receipt 1 pkgdeck/fixtures/app false <<<'{"casks":[]}'
    (
        trap 'chmod 700 "$PKGDECK_CASKROOM/app/.metadata"' EXIT
        chmod 000 "$PKGDECK_CASKROOM/app/.metadata"
        expect_receipt 1 pkgdeck/fixtures/app false <<<'{"casks":[]}'
    )
    rm "$installed"
    expect_receipt 1 pkgdeck/fixtures/app true <<<"$receipt"
    expect_receipt 0 pkgdeck/fixtures/app false <<<'{"casks":[]}'
    PKGDECK_CASKROOM='' expect_receipt 1 pkgdeck/fixtures/app false <<<'{"casks":[]}'
    expect_receipt 1 pkgdeck/fixtures/app true <<<'{"casks":[]}'
    for invalid in '' '{}' '{"casks":[{}]}' '{"casks":[{"full_token":"app"}]}' '{"casks":[]} {"casks":[]}'; do
        expect_receipt 1 pkgdeck/fixtures/app false <<<"$invalid"
    done
    PKGDECK_BREW_STATUS=28 expect_receipt 28 pkgdeck/fixtures/app false <<<'{"casks":[]}'
    # Homebrew can remove the metadata folder or the entire cask directory.
    for folder in "$PKGDECK_CASKROOM/app/.metadata" "$PKGDECK_CASKROOM/app"; do
        rmdir "$folder"
        expect_receipt 0 pkgdeck/fixtures/app false <<<'{"casks":[]}'
        expect_receipt 1 pkgdeck/fixtures/app true <<<"$receipt"
    done
)
(
    source scripts/ci/snap-store-retry.sh
    mkdir "$work/snap-bin"
    printf '#!/bin/sh\nexit 0\n' >"$work/snap-bin/sleep"
    cat >"$work/snap-bin/snap-fixture" <<'SNAP'
#!/usr/bin/env bash
printf '%s\n' attempt >>"$PKGDECK_SNAP_ATTEMPTS"
attempt=$(wc -l <"$PKGDECK_SNAP_ATTEMPTS")
if [[ $1 == recovered || $1 == reset ]] && (( attempt == 2 )); then
    exit 0
fi
if [[ $1 == mixed ]] && (( attempt == 3 )); then
    exit 0
fi
if [[ $1 == mixed ]] && (( attempt == 2 )); then
    echo 'Post "https://api.snapcraft.io/v2/snaps/refresh": dial tcp: connect: connection refused' >&2
    exit 42
fi
case $1 in
    permanent) echo 'error: cannot install snap: invalid package' >&2; exit 23 ;;
    reset) echo 'Get "https://api.snapcraft.io/api/v1/snaps/download/snapd.snap": read: connection reset by peer' >&2 ;;
    other-host) echo 'Get "https://example.invalid/snapd.snap": read: connection reset by peer' >&2 ;;
    *) echo 'Post "https://api.snapcraft.io/v2/snaps/refresh": Client.Timeout exceeded while awaiting headers' >&2 ;;
esac
exit 42
SNAP
    chmod +x "$work/snap-bin/"{sleep,snap-fixture}
    for test_case in 'recovered 0 2' 'reset 0 2' 'mixed 0 3' 'timeout 42 3' 'permanent 23 1' 'other-host 42 1'; do
        read -r kind status attempts <<<"$test_case"
        : >"$work/snap-attempts"
        PATH="$work/snap-bin:$PATH" PKGDECK_SNAP_ATTEMPTS="$work/snap-attempts" \
            expect_code "$status" snap_store_retry snap-fixture "$kind"
        (( $(wc -l <"$work/snap-attempts") == attempts ))
    done
)
for args in --help unknown 'fast --unknown'; do
    expected=2
    [[ $args != --help ]] || expected=0
    read -ra words <<<"$args"
    expect_code "$expected" scripts/verify.sh "${words[@]}"
    grep -q Usage: "$work/output"
done
mkdir "$work/bin"
printf '#!/bin/sh\necho synthetic-format-error\nexit 23\n' >"$work/bin/cargo"
chmod +x "$work/bin/cargo"
expect_code 23 env PATH="$work/bin:$PATH" PKGDECK_LOG_ROOT="$work/logs" scripts/verify.sh fast
grep -q 'FAIL format' "$work/output"
grep -q synthetic-format-error "$work/logs/latest/format.log"
[[ ! -e $work/logs/latest/test-terminal.log ]]
printf '#!/bin/sh\necho synthetic-slow-stage\nexec sleep 30\n' >"$work/bin/cargo"
expect_code 124 env PATH="$work/bin:$PATH" PKGDECK_LOG_ROOT="$work/slow" PKGDECK_STAGE_TIMEOUT=1s scripts/verify.sh fast
grep -q synthetic-slow-stage "$work/slow/latest/format.log"
# Exercise the real container wrapper with a synthetic engine: no image or
# desktop is needed to check forwarding, mounts, and failure propagation.
cat >"$work/bin/podman" <<'EOF'
#!/bin/bash
case "$1" in
    info) [[ $* == *CPUs* ]] && echo '8 1000' || echo true ;;
    image) exit 0 ;;
    run) printf '%s\n' "$@" >"$PODMAN_ARGS"; exit "${PODMAN_STATUS:-0}" ;;
    *) exit 2 ;;
esac
EOF
chmod +x "$work/bin/podman"
expect_code 23 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PODMAN_STATUS=23 PKGDECK_CONTAINER_CACHE="$work/cache" PKGDECK_LOG_ROOT="$work/container-logs" scripts/verify.sh full --only tests --engine podman
grep -Fxq -- '--only' "$work/args"
grep -Fxq tests "$work/args"
grep -Fxq "$work/cache/cargo:/cache/cargo:rw" "$work/args"
grep -Fxq "$work/cache/target:/workspace/target:rw" "$work/args"
grep -q 'CARGO_HOME=/cache/cargo' containers/development.Containerfile
# The container times each of its own stages, so a long container run as a
# whole must not hit the stage limit. Observe the wrapper's actual command
# arguments instead of racing the fake image check against a short clock.
mkdir "$work/deadline-bin"
cat >"$work/deadline-bin/timeout" <<'EOF'
#!/bin/bash
printf '%s\t%s\n' "$2" "${*:3}" >>"$PKGDECK_TEST_DEADLINES"
shift 2
exec "$@"
EOF
chmod +x "$work/deadline-bin/timeout"
expect_code 0 env PATH="$work/deadline-bin:$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_TEST_DEADLINES="$work/deadlines" PKGDECK_STAGE_TIMEOUT=0.1s PKGDECK_CONTAINER_CACHE="$work/cache" PKGDECK_LOG_ROOT="$work/container-logs" scripts/verify.sh full --only tests --engine podman
grep -Fxq $'0.1s\tscripts/container.sh development --build-only' "$work/deadlines"
grep -Fxq $'0\tscripts/container.sh development full --only tests' "$work/deadlines"
# The image build keeps the stage limit, so a stalled download ends.
mkdir -p "$work/stall"
cat >"$work/stall/podman" <<'EOF'
#!/bin/bash
case "$1" in
    info) echo true ;;
    image) exit 1 ;;
    build) echo synthetic-stalled-image; exec sleep 30 ;;
    *) exit 2 ;;
esac
EOF
chmod +x "$work/stall/podman"
expect_code 124 env PATH="$work/stall:$PATH" PKGDECK_STAGE_TIMEOUT=1s PKGDECK_CONTAINER_CACHE="$work/cache" PKGDECK_LOG_ROOT="$work/stalled-logs" scripts/verify.sh full --only tests --engine podman
grep -q synthetic-stalled-image "$work/stalled-logs/latest/build-image.log"
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" scripts/container.sh development --exec cargo test --locked example
grep -Fxq example "$work/args"
expect_code 2 env PATH="$work/bin:$PATH" PKGDECK_CONTAINER_CACHE="$work/cache" scripts/container.sh development --exec
# A fresh checkout gets its target mount point from the script. Podman would
# create it as a mapped user, which keeps native builds out of the checkout.
fresh="$work/fresh"
mkdir -p "$fresh/scripts" "$fresh/containers"
cp scripts/container.sh scripts/setup-dev.sh scripts/dev-env.sh scripts/prune-container-caches.sh "$fresh/scripts/"
cp containers/development.Containerfile "$fresh/containers/"
cp rust-toolchain.toml "$fresh/"
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" "$fresh/scripts/container.sh" development --exec true
[[ -d $fresh/target ]]
# A worktree's .git file can hold a relative path, which the container can't
# follow. The run mounts the main git folder and an absolute .git file.
repo="$work/repo"
git init -q "$repo"
repo=$(cd "$repo" && pwd -P)
git -C "$repo" -c core.hooksPath=/dev/null -c user.name=test -c user.email=test@example.invalid commit -q --allow-empty -m init
git -C "$repo" worktree add -q --relative-paths --detach "$work/tree"
mkdir -p "$work/tree/scripts" "$work/tree/containers"
cp scripts/container.sh scripts/setup-dev.sh scripts/dev-env.sh scripts/prune-container-caches.sh "$work/tree/scripts/"
cp containers/development.Containerfile "$work/tree/containers/"
cp rust-toolchain.toml "$work/tree/"
[[ $(<"$work/tree/.git") == "gitdir: ../repo/.git/worktrees/tree" ]]
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" "$work/tree/scripts/container.sh" development --exec true
grep -Fxq "$repo/.git:$repo/.git:ro" "$work/args"
git_file=$(grep -x "$work/cache/git-file-.*:/workspace/.git:ro" "$work/args")
[[ $(<"${git_file%%:*}") == "gitdir: $repo/.git/worktrees/tree" ]]
# A plain clone mounts no git folder of its own.
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" "$fresh/scripts/container.sh" development --exec true
if grep -q ':/workspace/.git:ro$' "$work/args"; then
    echo 'A plain clone got a .git mount.' >&2
    exit 1
fi
# Size limit uses apparent bytes, so sparse files exercise the real boundary.
mkdir -p "$work/cache/target" "$work/cache/cargo"
touch "$work/cache/cargo/keep"
truncate -s 19999990000 "$work/cache/target/under"
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" scripts/container.sh development --exec true
[[ -f $work/cache/target/under ]]
truncate -s 20000000001 "$work/cache/target/over"
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" scripts/container.sh development --exec true
[[ ! -e $work/cache/target/over && -f $work/cache/cargo/keep ]]
grep -q 'Deleting oversized container target:' "$work/output"
# A live run holds the shared lock; a second run must leave its target alone.
truncate -s 20000000001 "$work/cache/target/busy"
exec 8>"$work/cache/.target-lock"
flock -s 8
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" scripts/container.sh development --exec true
[[ -f $work/cache/target/busy ]]
flock -u 8
exec 8>&-
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" scripts/container.sh development --exec true
[[ ! -e $work/cache/target/busy ]]
# Without a chosen cache, a run deletes the caches nobody uses any more: an
# older recipe's after a day, another checkout's once it's gone or after two
# weeks. What is in use, or was used lately, stays.
caches="$work/xdg/pkgdeck/containers"
workspace_key=$(printf '%s' "$PWD" | sha256sum | cut -c1-12)
mkdir -p "$caches/$workspace_key/old-recipe/target" "$caches/$workspace_key/recent-recipe/target" \
    "$caches/gone/x/target" "$caches/idle/x/target" "$caches/elsewhere/x/target" "$caches/unmarked/x"
touch -d '3 days ago' "$caches/$workspace_key/old-recipe/.last-used"
touch "$caches/$workspace_key/recent-recipe/.last-used"
printf '%s\n' "$work/no-such-checkout" >"$caches/gone/workspace"
printf '%s\n' "$work" >"$caches/idle/workspace" "$caches/elsewhere/workspace"
touch -d '20 days ago' "$caches/idle/x/.last-used"
touch "$caches/elsewhere/x/.last-used"
touch -d '20 days ago' "$caches/unmarked/x" "$caches/unmarked"
expect_code 0 env -u PKGDECK_CONTAINER_CACHE PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" XDG_CACHE_HOME="$work/xdg" \
    scripts/container.sh development --exec true
# The one recipe folder the run kept besides the recent one.
for entry in "$caches/$workspace_key"/*; do
    case ${entry##*/} in recent-recipe | workspace) ;; *) current=${entry##*/} ;; esac
done
[[ -f $caches/$workspace_key/$current/.last-used && -d $caches/$workspace_key/$current/target ]]
[[ $(<"$caches/$workspace_key/workspace") == "$PWD" ]]
[[ ! -e $caches/$workspace_key/old-recipe && -d $caches/$workspace_key/recent-recipe ]]
[[ ! -e $caches/gone && ! -e $caches/idle && ! -e $caches/unmarked && -d $caches/elsewhere ]]
grep -q "Deleting an old container cache: $caches/$workspace_key/old-recipe" "$work/output"
# A local run gets half the engine's CPUs and memory unless told otherwise.
for setting in local CI=true PKGDECK_CONTAINER_CPUS=0 'PKGDECK_CONTAINER_CPUS=3 PKGDECK_CONTAINER_MEMORY=4g'; do
    read -ra overrides <<<"${setting/local/}"
    expect_code 0 env -u CI PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/cache" \
        ${overrides[@]+"${overrides[@]}"} scripts/container.sh development --exec true
    grep -E -- '^--(cpus|memory)=' "$work/args" | tr '\n' ' ' >"$work/limits" || true
    case $setting in
        local) expected='--cpus=4 --memory=500 ' ;;
        CI=true) expected='' ;;
        PKGDECK_CONTAINER_CPUS=0) expected='--memory=500 ' ;;
        *) expected='--cpus=3 --memory=4g ' ;;
    esac
    [[ $(<"$work/limits") == "$expected" ]] || { echo "$setting: got '$(<"$work/limits")', expected '$expected'"; exit 1; }
done
# Releases need the pull request that brought a commit to main, directly or
# as part of a stack, found here through a synthetic GitHub API.
cat >"$work/bin/gh" <<'EOF'
#!/bin/bash
pull() { printf '[{"number":%s,"merged_at":%s,"merge_commit_sha":"%s","base":{"ref":"%s"},"head":{"sha":"head-%s","repo":{"full_name":"o/r"}}}]' "$@" "$3"; }
below() { printf '[{"merged_at":%s,"base":{"ref":"%s"}}]' "$@"; }
case "$*" in
    "api repos/o/r/commits/direct/pulls") pull 1 '"t"' direct main ;;
    "api repos/o/r/commits/stacked/pulls") pull 2 '"t"' stacked middle ;;
    "api repos/o/r/commits/stray/pulls") pull 3 '"t"' stray abandoned ;;
    "api repos/o/r/commits/looped/pulls") pull 4 '"t"' looped loop ;;
    "api repos/o/r/commits/unmerged/pulls") pull 5 null unmerged main ;;
    *head=o:middle*) below '"t"' bottom ;;
    *head=o:bottom*) below '"t"' main ;;
    *head=o:abandoned*) below null main ;;
    *head=o:loop*) below '"t"' loop ;;
    *) exit 1 ;;
esac
EOF
chmod +x "$work/bin/gh"
for sha in direct stacked stray looped unmerged; do
    expected=1
    [[ $sha == direct || $sha == stacked ]] && expected=0
    expect_code "$expected" env PATH="$work/bin:$PATH" GITHUB_REPOSITORY=o/r scripts/merged-pr.sh "$sha"
done
# The stacked pull request is the one named, not the one below it.
expect_code 0 env PATH="$work/bin:$PATH" GITHUB_REPOSITORY=o/r scripts/merged-pr.sh stacked
grep -Fxq $'2\thead-stacked\to/r' "$work/output"
# The mutation script against a cargo that only records how it was called.
limit_repo="$work/mutants-limit"
mkdir -p "$limit_repo/scripts" "$work/limit-bin"
cp scripts/mutants.sh "$limit_repo/scripts/"
: >"$limit_repo/scripts/dev-env.sh"
# The exclusion check lists real mutants; this tree has none.
printf '#!/bin/bash\n' >"$limit_repo/scripts/check-mutant-exclusions.sh"
chmod +x "$limit_repo/scripts/check-mutant-exclusions.sh"
printf '[toolchain]\nchannel = "1.0.0"\n' >"$limit_repo/rust-toolchain.toml"
cat >"$work/limit-bin/cargo" <<'CARGO'
#!/bin/bash
if [[ $1 == +* && $2 == install && $3 == --list ]]; then
    echo "cargo-mutants v27.1.0 (https://github.com/sourcefrog/cargo-mutants?rev=6c720ae82a1784b84cfa06066f7b0d59ed1798d0#6c720ae8):"
    exit 0
fi
if [[ " $* " == *' --list '* ]]; then
    cat "$RUNNER_LIST"
    exit 0
fi
env | grep -E '_RUNNER=|^COMPILER_PATH=' >"$RUNNER_ENV"
printf '%s\n' "$@" >"$RUNNER_ARGS"
CARGO
chmod +x "$work/limit-bin/cargo"
mutants() {
    env -u CI PATH="$work/limit-bin:$PATH" RUNNER_ENV="$work/runner-env" RUNNER_ARGS="$work/runner-args" \
        RUNNER_LIST="$work/runner-list" "$limit_repo/scripts/mutants.sh" "$@"
}
# A test that allocates forever must abort, not take the runner down with it.
if command -v prlimit >/dev/null; then
    mutants shard 0/64
    grep -q 'prlimit --as=8589934592$' "$work/runner-env"
fi
# Mutants build only what the tests run, and link it without debug information.
if [[ $(uname -s) == Linux ]]; then
    printf '#!/bin/bash\nprintf "%%s\\n" "$@" >"$RUNNER_ARGS"\n' >"$work/limit-bin/ld.lld"
    chmod +x "$work/limit-bin/ld.lld"
    mutants shard 0/64
    grep -Fxq -- --cargo-arg=--tests "$work/runner-args"
    linker=$(sed -n 's/^COMPILER_PATH=//p' "$work/runner-env")
    PATH="$work/limit-bin:$PATH" RUNNER_ARGS="$work/runner-args" "$linker/ld" -o 'a program'
    [[ $(<"$work/runner-args") == $'--strip-debug\n-o\na program' ]]
    rm "$work/limit-bin/ld.lld"
fi
# The unchanged code is tested first with the mutants' own flags and linker, as
# a test those break would make every mutant look caught. Only a pull request's
# changed lines skip that: CI's other jobs test the code there.
mutants shard 0/64
expect_code 1 grep -Fx -- --baseline "$work/runner-args"
for change in base changed; do
    echo "// $change" >"$limit_repo/a.rs"
    git -C "$limit_repo" init -q
    git -C "$limit_repo" add a.rs
    git -C "$limit_repo" -c core.hooksPath=/dev/null -c user.name=test -c user.email=test@example.invalid commit -q -m "$change"
done
mutants diff HEAD^
grep -Fx -A1 -- --baseline "$work/runner-args" | grep -Fxq skip
# A replay runs the named mutants and no others: each name becomes its file
# and a pattern that matches that whole name alone.
first='crates/a/src/b.rs:12:5: replace <impl T for S>::f -> Result<(), E> with Ok(())'
second='crates/a/src/c.rs:3:9: replace || with && in g'
# The list's last line has no line end, as a pasted list often has not.
printf '%s\n\n%s' "$first" "$second" >"$work/replay-list"
printf '%s\n' "$second" 'crates/a/src/d.rs:1:1: replace h with ()' "$first" >"$work/runner-list"
mutants replay "$work/replay-list"
[[ $(grep -Fxc -- --file "$work/runner-args") == 2 && $(grep -Fxc -- --re "$work/runner-args") == 2 ]]
grep -Fxq 'crates/a/src/b.rs' "$work/runner-args"
grep -Fxq 'crates/a/src/c.rs' "$work/runner-args"
for name in "$first" "$second"; do
    matched=0
    while IFS= read -r pattern; do
        if grep -qE -- "$pattern" <<<"$name"; then matched=$((matched + 1)); fi
        # Nothing but the whole name: not one a line later, nor a longer one.
        if grep -qE -- "$pattern" <<<"${name/:/:1}" || grep -qE -- "$pattern" <<<"$name::h"; then
            echo "Too wide a replay pattern: $pattern"
            exit 1
        fi
    done < <(grep -A1 -Fx -- --re "$work/runner-args" | grep '^\^')
    [[ $matched == 1 ]] || { echo "$matched replay patterns match: $name"; exit 1; }
done
# A name that is no mutant now stops the replay, which would skip it and
# report the others as if they were the whole list. Its line moved, or an
# exclusion covers it.
rm "$work/runner-args"
printf '%s\n' "$first" >"$work/runner-list"
expect_code 2 mutants replay "$work/replay-list"
grep -Fxq "$second" "$work/output"
if grep -Fxq "$first" "$work/output"; then
    echo "The replay names a mutant that is in the tree as absent: $first"
    exit 1
fi
[[ ! -e $work/runner-args ]]
: >"$work/replay-list"
expect_code 2 mutants replay "$work/replay-list"
[[ ! -e $work/runner-args ]]
# TOML literal and basic strings can both pin an exclusion to a line.
checker="$work/exclusion-fixture"
mkdir -p "$checker"/{scripts,.cargo,bin}
cp scripts/check-mutant-exclusions.sh "$checker/scripts/"
cat >"$checker/.cargo/mutants.toml" <<'TOML'
exclude_re = [
    '^crates/test\.rs:42:1: replace f#x$', # literal string
    "^crates/test\\.rs:43:2: replace Field<'a>::show$", # basic string
]
TOML
cat >"$checker/bin/cargo-mutants" <<'CARGO'
#!/bin/sh
cat "$MUTANT_INVENTORY"
CARGO
chmod +x "$checker/bin/cargo-mutants"
inventory="$checker/names"
(
    # Cargo checks CARGO_HOME/bin before PATH for subcommands. Keep an
    # installed cargo-mutants from taking precedence over this fixture.
    export CARGO_HOME="$checker" MUTANT_INVENTORY="$inventory"
    echo "crates/test.rs:42:1: replace f#x" >"$inventory"
    expect_code 1 "$checker/scripts/check-mutant-exclusions.sh"
    grep -Fq "Field<'a>::show" "$work/output"
    echo "crates/test.rs:43:2: replace Field<'a>::show" >>"$inventory"
    expect_code 0 "$checker/scripts/check-mutant-exclusions.sh"
    echo "crates/test.rs:43:2: replace Field<'a>::show" >"$inventory"
    expect_code 1 "$checker/scripts/check-mutant-exclusions.sh"
    grep -Fq 'replace f#x' "$work/output"
)
# Mutation results keep one comment on the pull request, gone once every
# mutant is caught, through a synthetic GitHub API.
cat >"$work/bin/gh" <<'GH'
#!/bin/bash
printf '%s\n' "$*" >>"$GH_CALLS"
for argument in "$@"; do [[ $argument == body=* ]] && printf '%s' "${argument#body=}" >"${GH_BODY:-/dev/null}"; done
[[ $* == *--paginate* ]] && cat "$GH_OLD"
exit 0
GH
chmod +x "$work/bin/gh"
results="$work/mutants"
mkdir -p "$results"
: >"$results/timeout.txt"
printf 'a.rs:1:1: replace f with g\n' >"$results/missed.txt"
printf 'a.rs:2:1: one\na.rs:3:1: two\n' >"$results/caught.txt"
comment() {
    : >"$work/calls"
    printf '%s' "$1" >"$work/old"
    env PATH="$work/bin:$PATH" GH_CALLS="$work/calls" GH_OLD="$work/old" GITHUB_REPOSITORY=o/r PR=7 RUN=https://run \
        FORK="${2:-false}" GITHUB_STEP_SUMMARY="$work/summary" scripts/mutants-comment.sh "$results"
}
comment ''
grep -q '^api repos/o/r/issues/7/comments -f body=<!-- mutants -->' "$work/calls"
grep -q '2 of 3 changes caught by a test' "$work/calls"
grep -q 'a.rs:1:1: replace f with g' "$work/calls"
comment 99
grep -q '^api -X PATCH repos/o/r/issues/comments/99 -f body=' "$work/calls"
comment '' true
[[ ! -s $work/calls ]]
# download-artifact extracts a single matched shard into the root.
env PATH="$work/bin:$PATH" GH_CALLS="$work/calls" GH_OLD=/dev/null GITHUB_REPOSITORY=o/r PR=7 RUN=https://run \
    GITHUB_STEP_SUMMARY="$work/summary" scripts/mutants-comment.sh "$results" 1
grep -q '2 of 3 changes caught by a test' "$work/calls"
: >"$results/missed.txt"
comment 99
grep -q '^api -X DELETE repos/o/r/issues/comments/99$' "$work/calls"
# A list too long for one comment is cut after a whole row, with the code fence
# closed and the rest left to the full report; the run page keeps all of it.
for n in $(seq 1 4000); do printf 'crates/pkgdeck-core/src/long.rs:%d:9: replace f with g\n' "$n"; done >"$results/missed.txt"
: >"$work/summary"
env PATH="$work/bin:$PATH" GH_CALLS="$work/calls" GH_OLD=/dev/null GH_BODY="$work/body" GITHUB_REPOSITORY=o/r PR=7 RUN=https://run \
    GITHUB_STEP_SUMMARY="$work/summary" scripts/mutants-comment.sh "$results" 2>"$work/comment-stderr"
[[ ! -s $work/comment-stderr ]]
(( $(wc -c <"$work/body") <= 60000 ))
(( $(grep -c '^```$' "$work/body") == 2 ))
grep -q '^Showing [0-9]* of 4000\. The rest is in the \[full report\](https://run)\.$' "$work/body"
shown=$(grep -c 'long\.rs:' "$work/body")
(( shown > 1000 && shown < 4000 ))
# The last row shown is a whole one.
grep -B1 '^```$' "$work/body" | tail -n 2 | head -n 1 | grep -q '^crates/pkgdeck-core/src/long\.rs:[0-9]*:9: replace f with g$'
(( $(grep -c 'long\.rs:' "$work/summary") == 4000 ))
# The run page also stays readable when the report exceeds its own limit.
awk 'BEGIN { for (n=1; n<=30000; n++) printf "crates/pkgdeck-core/src/oversized.rs:%d:9: replace f with g\n", n }' >"$results/missed.txt"
: >"$work/summary"
comment '' true 2>"$work/comment-stderr"
[[ ! -s $work/comment-stderr ]]
(( $(wc -c <"$work/summary") <= 1000000 ))
(( $(grep -c '^```$' "$work/summary") == 2 ))
grep -q '^Showing [0-9]* of 30000\. The rest is in the \[full report\](https://run)\.$' "$work/summary"
grep -q '^Each one is a change to the code .*\[Full report\](https://run)$' "$work/summary"
# Only a complete set of empty results can clear the previous findings.
shards="$work/shards"
printf 99 >"$work/old"
mkdir -p "$shards/mutants-changed-code-0"
touch "$shards/mutants-changed-code-0/"{missed,timeout,caught}.txt
shard_comment() {
    : >"$work/calls"
    env PATH="$work/bin:$PATH" GH_CALLS="$work/calls" GH_OLD="$work/old" GITHUB_REPOSITORY=o/r PR=7 RUN=https://run \
        scripts/mutants-comment.sh "$shards" 2
}
if shard_comment 2>"$work/error"; then exit 1; fi
[[ ! -s $work/calls ]]
mkdir "$shards/mutants-changed-code-1"
touch "$shards/mutants-changed-code-1/"{missed,timeout}.txt
if shard_comment 2>"$work/error"; then exit 1; fi
[[ ! -s $work/calls ]]
touch "$shards/mutants-changed-code-1/caught.txt"
shard_comment
grep -q '^api -X DELETE repos/o/r/issues/comments/99$' "$work/calls"
echo 'b.rs:1:2: timeout' >"$shards/mutants-changed-code-1/timeout.txt"
shard_comment
grep -q 'b.rs:1:2: timeout' "$work/calls"
# Main trims every target folder before it saves it: both profiles, the
# folders inside it, and each target it was built for. Like Cargo, the fake
# one refuses a folder without the mark Cargo leaves.
trimmed="$work/trimmed"
mkdir -p "$trimmed/bin" "$trimmed/target/"{debug,release,llvm-cov-target,portable/target,aarch64-unknown-linux-musl}
cat >"$trimmed/bin/cargo" <<'CARGO'
#!/bin/sh
echo "$*" >>"$TRIM_CALLS"
while [ "$1" != --target-dir ]; do shift; done
grep -q '^Signature: 8a477f597d28d172789f06886806bc55$' "$2/CACHEDIR.TAG" && exit 0
echo "error: cannot clean $2" >&2
exit 101
CARGO
chmod +x "$trimmed/bin/cargo"
trims() {
    : >"$trimmed/calls"
    expect_code 0 env PATH="$trimmed/bin:$PATH" TRIM_CALLS="$trimmed/calls" scripts/ci/trim-target.sh "$trimmed/target"
    for profile in dev release; do
        for place in "$@"; do
            echo "clean --locked --workspace --profile $profile --target-dir $trimmed/target$place"
        done
    done | sort >"$trimmed/expected"
    sort "$trimmed/calls" | diff "$trimmed/expected" -
}
# The coverage job builds only in cargo llvm-cov's folder, so Cargo leaves no
# trace in the folder around it, and cleaning that one failed on main.
touch "$trimmed/target/llvm-cov-target/.rustc_info.json"
trims /llvm-cov-target
[[ ! -e $trimmed/target/CACHEDIR.TAG ]]
# Cargo's own mark stays as it is, and a folder it built in without one gets it.
printf 'Signature: 8a477f597d28d172789f06886806bc55\n# By cargo.\n' >"$trimmed/target/CACHEDIR.TAG"
touch "$trimmed/target/portable/target/.rustc_info.json"
trims "" /llvm-cov-target /portable/target ' --target aarch64-unknown-linux-musl'
grep -q "^Signature: 8a477f597d28d172789f06886806bc55$" "$trimmed/target/portable/target/CACHEDIR.TAG"
grep -q '^# By cargo\.$' "$trimmed/target/CACHEDIR.TAG"
expect_code 1 env PATH="$trimmed/bin:$PATH" scripts/ci/trim-target.sh "$trimmed/none"
grep -Fxq "No target folder: $trimmed/none" "$work/output"
# The coverage tool is pinned in four files, and one report joins Linux's and
# the Mac's, so they stay on one version.
pinned=$(sed -n 's/^ *tool: cargo-llvm-cov@\([0-9.]*\)$/\1/p' .github/workflows/ci.yml)
pins=$(grep -hoE 'cargo-llvm-cov (--version )?[0-9]+(\.[0-9]+)+' \
    containers/development.Containerfile scripts/setup-dev.sh scripts/verify.sh | grep -oE '[0-9.]+$')
[[ -n $pinned && $(wc -l <<<"$pins") -eq 5 && $(sort -u <<<"$pins") == "$pinned" ]] || {
    printf 'Every cargo-llvm-cov pin must be %s, found:\n%s\n' "${pinned:-one version in ci.yml}" "$pins"
    exit 1
}
# Setup installs that version over any other, and leaves it alone once it is
# there.
setup="$work/setup"
mkdir -p "$setup/bin"
for tool in rustup pkg-config c++ ld.lld; do
    printf '#!/bin/sh\n' >"$setup/bin/$tool"
done
cat >"$setup/bin/cargo" <<'CARGO'
#!/bin/sh
[ "$*" = 'llvm-cov --version' ] || { echo "$*" >>"$SETUP_CALLS"; exit 0; }
[ -n "$COVERAGE_TOOL" ] || { echo 'error: no such command: llvm-cov' >&2; exit 101; }
echo "cargo-llvm-cov $COVERAGE_TOOL"
CARGO
chmod +x "$setup/bin/"*
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
for installed in '' 0.9.1 "${pinned}0" "$pinned"; do
    : >"$setup/calls"
    expect_code 0 env PATH="$setup/bin:$PATH" SETUP_CALLS="$setup/calls" COVERAGE_TOOL="$installed" scripts/setup-dev.sh
    if [[ $installed == "$pinned" ]]; then
        [[ ! -s $setup/calls ]]
    else
        [[ $(<"$setup/calls") == "+$toolchain install cargo-llvm-cov --version $pinned --locked --force" ]]
    fi
done
# The coverage build folder goes when another rustc built it, and stays when
# this rustc built it or nothing says which one did.
mkdir -p "$work/rustc-bin"
printf '#!/bin/sh\necho "rustc 1.100.0 (0ef1bc386 2026-11-09)"\n' >"$work/rustc-bin/rustc"
chmod +x "$work/rustc-bin/rustc"
reset_folder() {
    mkdir -p "$work/llvm-cov-target/debug/deps"
    : >"$work/llvm-cov-target/debug/deps/pkgdeck_core-0123456789abcdef"
    [[ -z $1 ]] || jq -n --arg out "$1" \
        '{rustc_fingerprint: 1, outputs: {"2": {success: true, status: "", code: 0, stdout: "___\nlib___.rlib\n", stderr: ""}, "1": {success: true, status: "", code: 0, stdout: $out, stderr: ""}}}' \
        >"$work/llvm-cov-target/.rustc_info.json"
}
reset_folder $'rustc 1.99.1 (58cf8f9c3 2026-10-13)\nbinary: rustc\nrelease: 1.99.1\n'
PATH="$work/rustc-bin:$PATH" scripts/coverage-reset.sh "$work/llvm-cov-target" >"$work/output"
[[ ! -e $work/llvm-cov-target ]]
grep -q 'rustc 1.99.1 (58cf8f9c3 2026-10-13) built it, and this build uses rustc 1.100.0' "$work/output"
reset_folder $'rustc 1.100.0 (0ef1bc386 2026-11-09)\nbinary: rustc\nrelease: 1.100.0\n'
PATH="$work/rustc-bin:$PATH" scripts/coverage-reset.sh "$work/llvm-cov-target" >"$work/output"
[[ -e $work/llvm-cov-target/debug/deps/pkgdeck_core-0123456789abcdef && ! -s $work/output ]]
rm -r "$work/llvm-cov-target"
reset_folder ''
PATH="$work/rustc-bin:$PATH" scripts/coverage-reset.sh "$work/llvm-cov-target" >"$work/output"
[[ -e $work/llvm-cov-target/debug/deps/pkgdeck_core-0123456789abcdef && ! -s $work/output ]]
rm -r "$work/llvm-cov-target"
# The portable container builds the release programs in its own cache.
expect_code 0 env PATH="$work/bin:$PATH" PODMAN_ARGS="$work/args" PKGDECK_CONTAINER_CACHE="$work/portable" scripts/container.sh portable
grep -Fxq "$work/portable/target:/workspace/target:rw" "$work/args"
tail -n 5 "$work/args" | tr '\n' ' ' | grep -Fq 'cargo build --workspace --release --locked'
# Resolve the complete dependency tree on the oldest supported Ubuntu.
grep -Fxq 'scripts/bundle-libs.sh target/release/runtime-libs window target/release/{pkd,pkgdeck,pkgdeck-host-runner}' "$work/args"
require_packages() {
    local recipe=$1 package
    shift
    for package in "$@"; do
        grep -Eq "(^|[[:space:]])$package([[:space:]]|$)" "$recipe" || {
            echo "Missing $package in $recipe"
            exit 1
        }
    done
}
for recipe in containers/{development,portable}.Containerfile .github/actions/setup-desktop/action.yml; do
    require_packages "$recipe" pkg-config libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libfontconfig-dev libfreetype-dev
done
for recipe in containers/{development,lifecycle}.Containerfile .github/actions/setup-desktop/action.yml; do
    require_packages "$recipe" libvulkan1 mesa-vulkan-drivers
done
require_packages scripts/ci/appimage-catalog-test.sh libegl1 libgl1-mesa-dri
# bundle-libs.sh copies the window libraries of this architecture and what they
# need, and leaves out the AppImage exclude list. Fake ldconfig, ldd, objdump and uname
# describe the system; each fake ldd answer is a file named after the library.
mkdir -p "$work/libs-bin" "$work/libs-sys" "$work/libs-ldd"
cat >"$work/libs-bin/ldconfig" <<'LDCONFIG'
#!/usr/bin/env bash
# Over 64 KiB of other libraries first, more than a pipe holds.
for i in $(seq 3000); do printf '\tlibfiller%s.so.1 (libc6,x86-64) => /usr/lib/libfiller%s.so.1\n' "$i" "$i"; done
for name in libxkbcommon.so.0 libxkbcommon-x11.so.0 libXcursor.so.1 libXi.so.6; do
    # The 32-bit copy comes first, as on a multiarch system.
    printf '\t%s (libc6) => %s/i386/%s\n' "$name" "$LIBS_SYS" "$name"
    [[ $name == "${LIBS_MISSING:-}" ]] || printf '\t%s (libc6,x86-64, OS ABI: Linux 3.2.0) => %s/%s\n' "$name" "$LIBS_SYS" "$name"
done
LDCONFIG
cat >"$work/libs-bin/ldd" <<'LDD'
#!/usr/bin/env bash
answer=$LIBS_LDD/${1##*/}
[[ -f $answer ]] || { echo "not a dynamic executable" >&2; exit 1; }
sed "s|SYS|$LIBS_SYS|g" "$answer"
LDD
cat >"$work/libs-bin/objdump" <<'OBJDUMP'
#!/usr/bin/env bash
# libpng is linked only by the system FreeType library.
[[ $1 == -p ]] || exit 1
echo "  SONAME               ${2##*/}"
awk '$2 == "=>" && $1 != "libpng16.so.16" {print "  NEEDED               " $1}' "$LIBS_LDD/${2##*/}"
OBJDUMP
printf '#!/bin/sh\necho x86_64\n' >"$work/libs-bin/uname"
chmod +x "$work/libs-bin/"*
for name in libxkbcommon.so.0 libxkbcommon-x11.so.0 libXcursor.so.1 libXi.so.6 libXrender.so.1 libxcb.so.1 libxcb-xkb.so.1 libc.so.6 libstdc++.so.6 ld-linux-x86-64.so.2 libfontconfig.so.1 libfreetype.so.6 libvulkan.so.1; do
    echo "$name" >"$work/libs-sys/$name"
done
for name in libfontconfig.so.1 libfreetype.so.6 libvulkan.so.1 libpng16.so.16; do
    printf '\t%s => SYS/%s (0x1)\n' "$name" "$name"
done >"$work/libs-ldd/pkgdeck"
touch "$work/libs-sys/libpng16.so.16" "$work/libs-ldd/libpng16.so.16"
printf '\tlibc.so.6 => SYS/libc.so.6 (0x1)\n\t/lib64/ld-linux-x86-64.so.2 (0x2)\n' >"$work/libs-ldd/libxkbcommon.so.0"
printf '\tlibxkbcommon.so.0 => SYS/libxkbcommon.so.0 (0x1)\n\tlibxcb.so.1 => SYS/libxcb.so.1 (0x2)\n\tlibxcb-xkb.so.1 => SYS/libxcb-xkb.so.1 (0x3)\n' >"$work/libs-ldd/libxkbcommon-x11.so.0"
printf '\tlibxcb.so.1 => SYS/libxcb.so.1 (0x1)\n' >"$work/libs-ldd/libxcb-xkb.so.1"
printf '\tlibXrender.so.1 => SYS/libXrender.so.1 (0x1)\n\tlibstdc++.so.6 => SYS/libstdc++.so.6 (0x2)\n' >"$work/libs-ldd/libXcursor.so.1"
printf '\tlibc.so.6 => SYS/libc.so.6 (0x1)\n' >"$work/libs-ldd/libXi.so.6"
printf '\tlibc.so.6 => SYS/libc.so.6 (0x1)\n' >"$work/libs-ldd/libXrender.so.1"
printf '\tlibmissing.so.1 => not found\n' >"$work/libs-ldd/broken"
touch "$work/broken" "$work/static"
bundle_libs() { env PATH="$work/libs-bin:$PATH" LIBS_SYS="$work/libs-sys" LIBS_LDD="$work/libs-ldd" "$@" scripts/bundle-libs.sh "$work/bundled" window "$work/pkgdeck"; }
expect_code 0 bundle_libs
[[ $(find "$work/bundled" -mindepth 1 -printf '%f\n' | LC_ALL=C sort | tr '\n' ' ') == 'libXcursor.so.1 libXi.so.6 libXrender.so.1 libxcb-xkb.so.1 libxkbcommon-x11.so.0 libxkbcommon.so.0 ' ]] || {
    find "$work/bundled" -mindepth 1 -printf "%f\n"
    echo 'bundle-libs.sh must copy the window libraries and their dependencies, excluding host libraries'
    exit 1
}
[[ $(cat "$work/bundled/libXi.so.6") == libXi.so.6 ]]
rm -r "$work/bundled"
expect_code 1 bundle_libs LIBS_MISSING=libXi.so.6
grep -Fxq 'Missing libXi.so.6 on this system' "$work/output"
expect_code 1 env PATH="$work/libs-bin:$PATH" LIBS_SYS="$work/libs-sys" LIBS_LDD="$work/libs-ldd" scripts/bundle-libs.sh "$work/bundled" "$work/broken"
grep -q "Unresolved dependency in $work/broken" "$work/output"
expect_code 1 env PATH="$work/libs-bin:$PATH" LIBS_SYS="$work/libs-sys" LIBS_LDD="$work/libs-ldd" scripts/bundle-libs.sh "$work/bundled" "$work/static"
grep -Fxq "Cannot inspect $work/static" "$work/output"
expect_code 2 scripts/bundle-libs.sh "$work/bundled"
rm -r "$work/bundled"
[[ $(PATH="$work/bin:$PATH" PKGDECK_CONTAINER_CACHE="$work/portable" scripts/container.sh portable --release-dir) == "$work/portable/target/release" ]]
grep -q 'ubuntu:22.04@' containers/portable.Containerfile
if grep -q 'libapt-pkg-dev' containers/portable.Containerfile; then echo 'The portable container must not build the APT reader'; exit 1; fi
# check-glibc.sh skips folders that ship their own glibc, and only those.
mkdir -p "$work/glibc/private"
printf '\177ELF' >"$work/glibc/stub"
libc=$(ldd /bin/sh | awk '/libc\.so/ {print $3}')
cp "$libc" "$work/glibc/private/libc.so.6"
expect_code 1 scripts/ci/check-glibc.sh "$work/glibc" 2.0
grep -Fq 'private/libc.so.6 needs glibc' "$work/output"
expect_code 0 scripts/ci/check-glibc.sh "$work/glibc" 2.0 private
expect_code 0 scripts/ci/check-glibc.sh "$work/glibc/" 2.0 private/
expect_code 2 scripts/ci/check-glibc.sh "$work/glibc" 2.0 missing
# A cancelled job signals only the step's own process. Without exec that is the
# step's shell, and the logs of the backends it stopped are lost.
if grep -nE '^ *(run: )?scripts/tests/backends\.sh' .github/workflows/ci.yml; then
    echo 'Run scripts/tests/backends.sh with exec.' >&2
    exit 1
fi
# The Mac's backend lanes run side by side, each log stays in one piece, and
# a failed backend fails the run without stopping the others. The first
# backend of each lane waits for the other two, so lanes run in turn would
# never finish.
lanes="$work/lanes"
mkdir -p "$lanes/bin" "$lanes/state"
cp scripts/tests/backends.sh "$lanes/"
printf '#!/bin/sh\ncase $1 in -m) echo arm64 ;; *) echo Darwin ;; esac\n' >"$lanes/bin/uname"
cat >"$lanes/dev-manager.sh" <<'EOF'
#!/bin/bash
[[ $2 == /synthetic/pkd ]] || exit 9
echo "$1 begins"
echo "$1" >>"$LANES_STATE/ran"
touch "$LANES_STATE/started-$1"
case $1 in macports | composer | nix)
    for other in macports composer nix; do
        for ((tries = 0; tries < 100; tries++)); do
            [[ ! -e $LANES_STATE/started-$other ]] || break
            sleep 0.1
        done
        [[ -e $LANES_STATE/started-$other ]] || { echo "$1 never saw $other start"; exit 8; }
    done ;;
esac
[[ $1 != "${LANES_HANG:-}" ]] || sleep 30
[[ $1 != "${LANES_KILL:-}" ]] || kill -KILL "$PPID"
echo "$1 ends"
[[ $1 != "${LANES_FAIL:-}" ]]
EOF
printf '#!/bin/bash\nexec "$(dirname "$0")/dev-manager.sh" macports "$1"\n' >"$lanes/macports-manager.sh"
chmod +x "$lanes/"*.sh "$lanes/bin/uname"
run_lanes() {
    rm -f "$lanes/state/"*
    : >"$work/summary"
    expect_code "$1" env -u GITHUB_ACTIONS PATH="$lanes/bin:$PATH" LANES_STATE="$lanes/state" \
        GITHUB_STEP_SUMMARY="$work/summary" "${@:2}" "$lanes/backends.sh" dev /synthetic/pkd
}
run_lanes 0
[[ $(sort "$lanes/state/ran" | uniq -d) == '' && $(wc -l <"$lanes/state/ran") == 18 ]]
grep -Fxq 'All 18 backends passed' "$work/output"
[[ $(grep -c '✅ pass' "$work/summary") == 18 ]]
# Between a group's marks there are only its own two lines.
awk '/^::group::/ { name = substr($0, 10); lines = 0; next }
    /^::endgroup::/ { if (lines != 2) exit 1; name = ""; next }
    name != "" { if ($0 != name " begins" && $0 != name " ends") exit 1; lines++ }' "$work/output"
run_lanes 1 LANES_FAIL=rustup
grep -Fxq 'Failed backends: rustup' "$work/output"
grep -q '^::error title=rustup backend failed::' "$work/output"
[[ $(wc -l <"$lanes/state/ran") == 18 && $(grep -c '❌ fail' "$work/summary") == 1 ]]
# A cancelled job shows how far the backend it stopped had got.
# Like the runner, --foreground signals the script and none of its lanes.
run_lanes 1 LANES_HANG=gem timeout --foreground --preserve-status 5
grep -Fxq '::group::gem (unfinished)' "$work/output"
grep -Fxq 'gem begins' "$work/output"
# It stops its lanes too.
expect_code 1 pgrep -f "$lanes/backends.sh"
# A lane that dies fails what it had left, and shows how far it had got.
run_lanes 1 LANES_KILL=gem
grep -Fxq 'Failed backends: gem cargo rustup go' "$work/output"
grep -Fxq '::group::gem (unfinished)' "$work/output"
[[ $(grep -c '✅ pass' "$work/summary") == 14 ]]
expect_code 1 scripts/tests/host-authorization.sh
grep -q 'disposable PkgDeck GitHub-hosted runner' "$work/output"
echo 'PASS verifier arguments, failure, timeout, portable build, glibc check, and hosted-runner guard'
