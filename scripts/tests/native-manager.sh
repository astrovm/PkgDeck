#!/usr/bin/env bash
# Real install/remove lifecycle through a distro package manager in a container.
# apk (musl) and xbps need a static musl pkd; the others take the glibc build.
set -euo pipefail
failed=''
trap 'failed="line $LINENO: $BASH_COMMAND"; (( BASH_SUBSHELL )) || echo "native-manager FAILED at $failed" >&2' ERR
pull_image="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/pull-image.sh"

backend=${1:?Expected dnf, pacman, zypper, apk, or xbps}
binary=${2:?Expected absolute pkd binary path}
engine=${PKGDECK_CONTAINER_ENGINE:-podman}
adduser='useradd -m pkgdeck-test'
fallback=true
case "$backend" in
    dnf) image=registry.fedoraproject.org/fedora:45; bootstrap='dnf -y install sudo'; query='rpm -q jq'; writers=/usr/bin/dnf ;;
    # Arch base-20261206.0.635019 has systemd 262.2. Moving to 263 breaks
    # systemd-sysvcompat's pin, while a rebuild like 263-1 to 263-2 does not.
    # Install sudo alone to keep that upgrade for pkd unless a library
    # transition requires a full system upgrade during setup.
    pacman) image=docker.io/library/archlinux@sha256:7ce4d7b3fadf988721f261c0905557907eaa30f6edc3ada279b0515cdfe567bc
        bootstrap='pacman -Sy --noconfirm sudo || pacman -Su --noconfirm sudo'; query='pacman -Q jq'; writers=/usr/bin/pacman ;;
    zypper) image=registry.opensuse.org/opensuse/tumbleweed:latest; bootstrap='sed -i "s|http://|https://|g" /etc/zypp/repos.d/*.repo; zypper --non-interactive install sudo'; query='rpm -q jq'; writers=/usr/bin/zypper
        # download.opensuse.org's redirector can time out for minutes, or
        # send a file to a mirror that doesn't have it yet while a snapshot
        # is published. The first retry reads from openSUSE's own server,
        # which serves every file its index lists; the second from another
        # mirror, in case that server is the one down.
        # shellcheck disable=SC2016 # expands in the container
        fallback='host=$(echo downloadcontent.opensuse.org mirrorcache-eu.opensuse.org | cut -d" " -f"$attempt"); sed -i -E "s#://(download|downloadcontent|mirrorcache[a-z-]*)[.]opensuse[.]org/#://$host/#" /etc/zypp/repos.d/*.repo' ;;
    apk) image=docker.io/library/alpine:latest; bootstrap='apk add bash sudo'; query='apk info -e jq'; writers=/sbin/apk; adduser='adduser -D pkgdeck-test' ;;
    # XBPS must update itself before it installs anything else. The image has
    # no /etc/shadow, which sudo's PAM account check needs.
    xbps) image=ghcr.io/void-linux/void-glibc:latest; bootstrap='xbps-install -Syu xbps && xbps-install -yu && xbps-install -y bash sudo shadow'; query='xbps-query jq >/dev/null'; writers='/usr/bin/xbps-install, /usr/bin/xbps-remove'; adduser='pwconv && useradd -m pkgdeck-test'
        # repo-default.voidlinux.org can time out for minutes; each retry
        # uses another mirror of the same repository.
        # shellcheck disable=SC2016 # expands in the container
        fallback='host=$(echo repo-de.voidlinux.org repo-fastly.voidlinux.org | cut -d" " -f"$attempt"); mkdir -p /etc/xbps.d && sed "s|repo-default.voidlinux.org|$host|g" /usr/share/xbps.d/00-repository-main.conf >/etc/xbps.d/00-repository-main.conf' ;;
    *) echo "Expected dnf, pacman, zypper, apk, or xbps" >&2; exit 2 ;;
esac

script="
    set -Eeuo pipefail
    trap 'failed=\"line \$LINENO: \$BASH_COMMAND\"; (( BASH_SUBSHELL )) || echo \"real $backend lifecycle FAILED at \$failed\" >&2' ERR
    $adduser
    printf 'pkgdeck-test ALL=(root) NOPASSWD: $writers\\n' >/etc/sudoers.d/pkgdeck
    pkd() { sudo -u pkgdeck-test /opt/pkd --json --yes --auth sudo --from $backend \"\$@\"; }
    run() { pkd --arch \$(uname -m) \"\$@\"; }
    # Print pkd's report when a step fails; grep -q alone would hide it.
    report() { local out; out=\$(\"\$@\") || true; grep -q '\"exit_code\":0' <<<\"\$out\" || { printf '%s\\n' \"\$out\" >&2; return 1; }; }
    success() { report run \"\$@\"; }
    success sources
    success search jq
    success info jq
    # pacman alone won't update what needs the exact version an update
    # replaces (systemd-sysvcompat needs systemd=262), so pkd adds it.
    if [ $backend = pacman ] && pacman -Qu systemd >/dev/null 2>&1; then
        success upgrade systemd
        if pacman -Qu systemd systemd-libs systemd-sysvcompat; then echo 'systemd left behind' >&2; exit 1; fi
    fi
    # With an architecture, the packages it picks; pacman updates them in
    # one transaction, since packages can move in lockstep (systemd and
    # systemd-libs). Then without one, a full update.
    success update
    report pkd update
    success install jq
    $query
    run list | grep -q '\"name\":\"jq\"'
    success remove jq
    if $query; then echo 'Package still installed after removal' >&2; exit 1; fi
    echo 'PASS real $backend lifecycle'
"
# Alpine and Void ship without bash, so the bootstrap runs in POSIX sh; it is
# single-quoted on purpose so it expands inside the container.
"$pull_image" "$engine" "$image"
# shellcheck disable=SC2016
"$engine" run --rm -v "$binary:/opt/pkd:ro" "$image" sh -c '
    # Distro mirrors time out now and then; setup is not what this tests.
    for attempt in 1 2 3; do
        if (eval "$1"); then break; fi
        [ "$attempt" = 3 ] && exit 1
        # The fallback reads $attempt (1 or 2) to pick its next mirror.
        eval "$3"
        sleep 15
    done
    exec bash -lc "$2"
' sh "$bootstrap" "$script" "$fallback"
