#!/usr/bin/env bash
# Run one platform's backend lifecycle tests in a single CI job. A job per
# backend spent most of its time waiting for a runner and setting up, not
# testing. Each backend still gets its own log group and result, and every
# backend runs even after another fails, so one job reports all failures.
# Usage: scripts/tests/backends.sh native|dev <pkd> [musl pkd]
# Alpine (musl) and Void need the static musl pkd from the third argument.
set -uo pipefail
group=${1:?Usage: scripts/tests/backends.sh native|dev <pkd> [musl pkd]}
pkd=${2:?Usage: scripts/tests/backends.sh native|dev <pkd> [musl pkd]}
musl=${3:-$pkd}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
# Each lane runs its backends in order, and the lanes run side by side.
# Backends that share a lock or an installer stay in one lane.
case $group in
native)
    [[ $(uname -s) == Linux ]] || { echo 'Native managers are tested on Linux only' >&2; exit 2; }
    lanes=('dnf zypper apk xbps snap toolbox distrobox')
    # Arch's official container (Pacman and the AUR) is x86_64-only.
    [[ $(uname -m) == x86_64 ]] && lanes=('dnf pacman aur zypper apk xbps snap toolbox distrobox')
    ;;
dev)
    lanes=('cargo rustup go dotnet npm pnpm bun pip pipx uv mise pixi conda nix composer gem oh-my-zsh')
    # On a Mac, MacPorts, Nix and the Homebrew installs are most of the time
    # and wait on downloads. MacPorts lives in /opt/local and Nix in /nix.
    # Composer and Ruby both come from Homebrew, which locks what it installs.
    # pip, pipx and uv share uv's installer. The runner image has Node and
    # pipx, which the last lane would otherwise install from Homebrew too.
    if [[ $(uname -s) == Darwin ]]; then
        lanes=('macports'
            'composer gem cargo rustup go'
            'nix dotnet npm pnpm bun pip pipx uv mise pixi conda oh-my-zsh')
    fi
    ;;
*) echo "Expected native or dev, got $group" >&2; exit 2 ;;
esac

# Runner networks drop out for tens of seconds at a time, longer than curl's
# default backoff covers. Every curl the backends run, installer scripts
# included, reads this config and keeps retrying for about a minute. Any
# error counts: a TLS handshake cut short (exit 35) isn't one curl retries
# on its own.
if [[ -n ${GITHUB_ACTIONS:-} ]]; then
    export CURL_HOME=${RUNNER_TEMP:-/tmp}/pkgdeck-curl
    mkdir -p "$CURL_HOME"
    printf 'retry = 6\nretry-delay = 10\nretry-connrefused\nretry-all-errors\n' >"$CURL_HOME/.curlrc"
fi

run_backend() {
    case $1 in
    dnf | pacman | zypper) "$here/native-manager.sh" "$1" "$pkd" ;;
    apk | xbps) "$here/native-manager.sh" "$1" "$musl" ;;
    aur) "$here/aur-manager.sh" "$pkd" ;;
    snap) "$here/snap-manager.sh" "$pkd" ;;
    toolbox | distrobox) "$here/dev-containers.sh" "$1" "$pkd" ;;
    macports) "$here/macports-manager.sh" "$pkd" ;;
    *) "$here/dev-manager.sh" "$1" "$pkd" ;;
    esac
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# A log is printed whole when its backend ends, so lanes never mix lines. This
# prints the rest: how far a backend got when its lane or the job was stopped.
print_unfinished() {
    local log
    for log in "$work"/*.log; do
        [[ -e $log && ! -e ${log%.log}.result ]] || continue
        printf '::group::%s (unfinished)\n' "$(basename "$log" .log)"
        cat "$log"
        echo '::endgroup::'
    done
}
stop() {
    local lane
    # A second signal must not stop the commands that print the logs.
    trap '' INT TERM
    # Some may have ended.
    for lane in $(jobs -p); do kill "$lane" 2>/dev/null; done
    wait
    print_unfinished
    exit 1
}
trap stop INT TERM

summary=${GITHUB_STEP_SUMMARY:-/dev/null}
printf '| Backend | Result | Time |\n| --- | --- | --- |\n' >>"$summary"
# One lane prints at a time. macOS has no flock. With noclobber, Bash creates
# the file or fails, in one step. mkdir does not on Ubuntu 26.04: two that run
# at once can both succeed.
one_at_a_time() {
    until (set -o noclobber && : >"$work/printing") 2>/dev/null; do sleep 0.1; done
    "$@"
    rm "$work/printing"
}
report() {
    local backend=$1 status=$2 took=$3
    echo "::group::$backend"
    cat "$work/$backend.log"
    echo '::endgroup::'
    if ((status == 0)); then
        echo "PASS $backend (${took}s)"
        printf '| %s | ✅ pass | %ss |\n' "$backend" "$took" >>"$summary"
    else
        echo "::error title=$backend backend failed::$backend lifecycle test exited with $status after ${took}s"
        printf '| %s | ❌ fail | %ss |\n' "$backend" "$took" >>"$summary"
    fi
    echo "$status" >"$work/$backend.result"
}
run_lane() {
    local backend start status
    for backend in $1; do
        start=$SECONDS
        one_at_a_time echo "START $backend"
        run_backend "$backend" >"$work/$backend.log" 2>&1 </dev/null
        status=$?
        one_at_a_time report "$backend" "$status" $((SECONDS - start))
    done
}
for lane in "${lanes[@]}"; do run_lane "$lane" & done
wait
print_unfinished

# Judge by the results, so a lane that died before its last backend fails.
failed=()
read -ra backends <<<"${lanes[*]}"
for backend in "${backends[@]}"; do
    [[ $(cat "$work/$backend.result" 2>/dev/null) == 0 ]] || failed+=("$backend")
done
if ((${#failed[@]})); then
    echo "Failed backends: ${failed[*]}" >&2
    exit 1
fi
echo "All ${#backends[@]} backends passed"
