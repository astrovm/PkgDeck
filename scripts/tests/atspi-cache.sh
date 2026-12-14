#!/usr/bin/env bash
# On its private display, open Activity and inspect the actual AT-SPI signals.
set -euo pipefail
if [[ ${1:-} != --session ]]; then
    app=${1:?Usage: atspi-cache.sh /path/to/pkgdeck}
    home=$(mktemp -d)
    trap 'rm -rf "$home"' EXIT
    export HOME="$home" XDG_RUNTIME_DIR="$home" XDG_CONFIG_HOME="$home/config"
    export XDG_DATA_HOME="$home/data" XDG_CACHE_HOME="$home/cache" XDG_STATE_HOME="$home/state"
    unset WAYLAND_SOCKET WAYLAND_DISPLAY AT_SPI_BUS_ADDRESS
    timeout -k 5 90 xvfb-run -a -s '-screen 0 1280x900x24 -nolisten tcp' \
        dbus-run-session -- bash "$0" --session "$app"
    exit 0
fi

mkdir -p "$XDG_CONFIG_HOME/pkgdeck"
cat > "$XDG_CONFIG_HOME/pkgdeck/window.json" <<'JSON'
{"setupAsked":true,"autoUpdate":false,"autoClean":false,"backgroundMode":false,"reduceMotion":true,"checkInterval":0}
JSON

bus() {
    dbus-send --session --print-reply --dest=org.a11y.Bus /org/a11y/bus "$@"
}
bus org.freedesktop.DBus.Properties.Set string:org.a11y.Status string:IsEnabled variant:boolean:true
address=$(bus org.a11y.Bus.GetAddress | awk -F'"' '/string/ {print $2}')
[[ -n $address ]]
log="$HOME/signals"
stdbuf -oL dbus-monitor --address "$address" "type='signal',interface='org.a11y.atspi.Cache'" > "$log" &
monitor=$!
# An unknown source leaves the package filter empty, loading all backends.
"$2" --from apt &
pid=$!
cleanup() {
    kill "$@" 2>/dev/null || true
    wait "$@" || true
}
trap 'cleanup "$pid" "$monitor"' EXIT

# Each cache signal carries one structure. The first field in AddAccessible
# is itself a structure. The reference in RemoveAccessible starts with a string.
expect_signal() {
    local i fields
    for ((i=0; i<400; i++)); do
        # The monitor may still be writing the first signal. Wait until we
        # have both fields before deciding whether the structure is valid.
        fields=$(awk -v event="member=$1" '
            index($0, event) {
                if (getline <= 0) exit
                first = $1
                if (getline > 0) print first, $1
                exit
            }
        ' "$log")
        if [[ -n $fields ]]; then
            if [[ $fields == "struct $2" ]]; then return; fi
            echo "Invalid AT-SPI cache signal structure for $1 ($fields)" >&2
            exit 1
        fi
        kill -0 "$pid" "$monitor"
        sleep 0.05
    done
    echo "Missing AT-SPI signal $1" >&2
    exit 1
}
expect_signal AddAccessible struct
window=$(xdotool search --sync --onlyvisible --limit 1 --pid "$pid")
xdotool windowfocus --sync "$window"
xdotool key --clearmodifiers ctrl+j
expect_signal RemoveAccessible string

# Retry Quit because Activity intercepts shortcuts until the frame after Escape.
# Let GPUI cancel and reap package managers before HOME is removed.
xdotool key --clearmodifiers Escape
for ((i=0; i<100; i++)); do
    xdotool key --clearmodifiers ctrl+q
    sleep 0.1
    if ! kill -0 "$pid" 2>/dev/null; then
        trap - EXIT
        cleanup "$monitor"
        wait "$pid"
        exit 0
    fi
done
echo "PkgDeck did not exit after Ctrl+Q" >&2
exit 1
