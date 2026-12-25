#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/scripts" "$work/bin" "$work/build/AppDir" "$work/assets" "$work/packaging/snap" "$work/packaging/flatpak"
cp scripts/package.sh "$work/scripts/package.sh"
cp scripts/flatpak-release-manifest.sh "$work/scripts/flatpak-release-manifest.sh"
cp packaging/flatpak/io.github.astrovm.PkgDeck.yml "$work/packaging/flatpak/io.github.astrovm.PkgDeck.yml"
printf '[workspace.package]\nversion = "9.8.7"\n' > "$work/Cargo.toml"
printf '[Desktop Entry]\nIcon=synthetic\nExec=pkgdeck\n' > "$work/assets/io.github.astrovm.PkgDeck.desktop"
printf '<svg/>\n' > "$work/assets/io.github.astrovm.PkgDeck.svg"
cp packaging/snap/snap.yaml "$work/packaging/snap/snap.yaml"
cat > "$work/bin/uname" <<'EOF'
#!/bin/bash
[[ $1 == -m ]] || exit 2
printf '%s\n' "$PACKAGE_TEST_ARCH"
EOF
cat > "$work/bin/appimagetool" <<'EOF'
#!/bin/bash
[[ $# == 5 && $1 == --appimage-extract-and-run && $2 == -u ]] || exit 2
printf '%s\n' "$3" > "$TEST_CAPTURE"
: > "$5"
EOF
cat > "$work/bin/flatpak-builder" <<'EOF'
#!/bin/bash
[[ -z ${TEST_MANIFEST:-} ]] || cp "${!#}" "$TEST_MANIFEST"
EOF
cat > "$work/bin/flatpak" <<'EOF'
#!/bin/bash
[[ $1 == build-bundle ]] || exit 2
: > "$3"
EOF
cat > "$work/bin/snap" <<'EOF'
#!/bin/bash
[[ $1 == pack ]] || exit 2
version=$(sed -n "s/^version: '\([^']*\)'/\1/p" "$2/meta/snap.yaml")
arch=$(sed -n 's/^architectures: \[\([^]]*\)\]/\1/p' "$2/meta/snap.yaml")
: > "$3/pkgdeck_${version}_${arch}.snap"
EOF
cat > "$work/bin/curl" <<'EOF'
#!/bin/bash
while [[ $# -gt 0 ]]; do
    if [[ $1 == -o ]]; then
        printf 'synthetic archive\n' > "$2"
        exit 0
    fi
    shift
done
exit 2
EOF
chmod +x "$work/scripts/package.sh" "$work/bin/"*

# A CI release must use the portable build's libraries in both formats.
# Fail if staging tries to resolve any library on the newer runner.
cp scripts/bundle.sh "$work/scripts/"
mkdir -p "$work/release/runtime-libs" "$work/packaging/appimage" "$work/crates/pkgdeck/assets/fonts"
touch "$work/release/"{pkd,pkgdeck,pkgdeck-host-runner} "$work/release/runtime-libs/libxcb-xkb.so.1"
touch "$work/packaging/appimage/AppRun" "$work/assets/io.github.astrovm.PkgDeck.metainfo.xml" "$work/LICENSE"
touch "$work/crates/pkgdeck/assets/fonts/"{Inter,Selawik,W95FA}-LICENSE.txt
printf "GPUI license\n" > "$work/crates/pkgdeck/GPUI-LICENSE"
mkdir -p "$work/vendor/accesskit_unix"
cp vendor/accesskit_unix/LICENSE-MIT "$work/vendor/accesskit_unix/"
printf '#!/bin/sh\nexit 77\n' >"$work/scripts/bundle-libs.sh"
for stub in scripts/appimage-updater.sh scripts/bundle-apt.sh bin/rsvg-convert; do
    printf '#!/bin/sh\nexit 0\n' >"$work/$stub"
done
chmod +x "$work/scripts/"*.sh "$work/bin/rsvg-convert"
(cd "$work" && PATH="$work/bin:$PATH" PKGDECK_RELEASE_DIR=release scripts/bundle.sh)
test -f "$work/build/AppDir/usr/lib/libxcb-xkb.so.1"
cmp "$work/crates/pkgdeck/GPUI-LICENSE" "$work/build/AppDir/usr/share/licenses/pkgdeck/GPUI-APACHE-2.0"
cmp vendor/accesskit_unix/LICENSE-MIT "$work/build/AppDir/usr/share/licenses/pkgdeck/ACCESSKIT-UNIX-MIT"
grep -Fq 'install -Dm644 vendor/accesskit_unix/LICENSE-MIT /app/share/licenses/pkgdeck/ACCESSKIT-UNIX-MIT' \
    "$work/packaging/flatpak/io.github.astrovm.PkgDeck.yml"

for arch in x86_64 aarch64; do
    case "$arch" in x86_64) snap_arch=amd64 ;; aarch64) snap_arch=arm64 ;; esac
    for format in appimage flatpak snap; do
        (cd "$work" && PATH="$work/bin:$PATH" PACKAGE_TEST_ARCH="$arch" \
            APPIMAGETOOL="$work/bin/appimagetool" TEST_CAPTURE="$work/update-info" \
            scripts/package.sh "$format")
    done
    name="PkgDeck-v9.8.7-$arch"
    test -f "$work/build/artifacts/$name.AppImage"
    test -f "$work/build/artifacts/$name.flatpak"
    test -f "$work/build/artifacts/$name.snap"
    test -f "$work/build/snap/usr/lib/libxcb-xkb.so.1"
    grep -Fxq "gh-releases-zsync|astrovm|PkgDeck|latest|PkgDeck-v*-$arch.AppImage.zsync" "$work/update-info"
    grep -Fxq "version: '9.8.7'" "$work/build/snap/meta/snap.yaml"
    grep -Fxq "architectures: [$snap_arch]" "$work/build/snap/meta/snap.yaml"
done

# CI keeps Cargo's folders between Flatpak builds. Its manifest is the shipped
# one with two mounts, and the source as an absolute path.
(cd "$work" && PATH="$work/bin:$PATH" PACKAGE_TEST_ARCH=x86_64 TEST_MANIFEST="$work/plain.yml" scripts/package.sh flatpak)
cmp "$work/plain.yml" "$work/packaging/flatpak/io.github.astrovm.PkgDeck.yml"
(cd "$work" && PATH="$work/bin:$PATH" PACKAGE_TEST_ARCH=x86_64 TEST_MANIFEST="$work/cached.yml" \
    PKGDECK_FLATPAK_CARGO="$work/flatpak-cargo" scripts/package.sh flatpak)
test -d "$work/flatpak-cargo/cargo"
test -d "$work/flatpak-cargo/target"
sed -e '/^        - --bind-mount=/d' -e "s|^        path: $(cd "$work" && pwd)\$|        path: ../..|" "$work/cached.yml" |
    cmp - "$work/plain.yml"
for folder in cargo target; do
    [[ $(grep -Fxc "        - --bind-mount=/run/build/pkgdeck/$folder=$work/flatpak-cargo/$folder" "$work/cached.yml") == 1 ]]
done
grep -Fxq "        path: $(cd "$work" && pwd)" "$work/cached.yml"

# A native build has no precollected libraries. It must resolve every binary.
mv "$work/release/runtime-libs" "$work/portable-libs"
cat >"$work/scripts/bundle-libs.sh" <<'EOF'
#!/bin/bash
set -eu
[[ $* == 'build/AppDir/usr/lib window build/AppDir/usr/bin/pkd build/AppDir/usr/bin/pkgdeck build/AppDir/usr/libexec/pkgdeck-host-runner' ]] || exit 1
touch "$1/libnative.so"
EOF
(cd "$work" && PATH="$work/bin:$PATH" PKGDECK_RELEASE_DIR=release scripts/bundle.sh)
test -f "$work/build/AppDir/usr/lib/libnative.so"

(cd "$work" && PATH="$work/bin:$PATH" scripts/flatpak-release-manifest.sh v9.8.7 release.yml)
grep -Fq 'https://github.com/astrovm/PkgDeck/archive/refs/tags/v9.8.7.tar.gz' "$work/release.yml"
if grep -q 'cargo-sources' "$work/release.yml"; then
    echo 'Release manifest still references offline Cargo sources' >&2
    exit 1
fi
grep -Fq -- '--share=network' "$work/release.yml"
for permission in --socket=wayland --socket=fallback-x11 --device=dri; do
    grep -Fq -- "$permission" "$work/release.yml"
done
runtime=$(sed -n "s/^runtime-version: '\(.*\)'$/\1/p" "$work/release.yml")
[[ -n $runtime ]]
for extension in Platform Platform.GL.default Sdk; do
    grep -Fq "org.freedesktop.$extension//$runtime" .github/workflows/ci.yml
done
# The SDK's Rust extension can lag behind GPUI's minimum compiler.
toolchain=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
[[ -n $toolchain ]]
for arch in x86_64 aarch64; do
    grep -Fq "/rust-$toolchain-$arch-unknown-linux-gnu.tar.xz" "$work/release.yml"
done
grep -Fq 'prepend-path: /run/build/pkgdeck/toolchain/bin' "$work/release.yml"
grep -Fq -- '--prefix=/run/build/pkgdeck/toolchain' "$work/release.yml"
grep -Fq -- '--talk-name=org.kde.StatusNotifierWatcher' "$work/release.yml"
grep -Fq -- '--talk-name=org.freedesktop.Notifications' "$work/release.yml"
grep -Fq -- '--system-talk-name=org.freedesktop.PackageKit' "$work/release.yml"
grep -Fq 'cargo build --release --locked' "$work/release.yml"
grep -Fq "$(printf 'synthetic archive\n' | sha256sum | cut -d' ' -f1)" "$work/release.yml"

if (cd "$work" && PKGDECK_VERSION=invalid scripts/package.sh appimage) > /dev/null 2>&1; then
    echo 'Invalid package versions must fail' >&2
    exit 1
fi

# Every Linux build ships the same AppImage updater: the Flatpak manifest
# must pin exactly what scripts/appimage-updater.sh downloads.
manifest=packaging/flatpak/io.github.astrovm.PkgDeck.yml
pins=$(scripts/appimage-updater.sh --pins)
while read -r arch url sha256; do
    grep -Fq "url: $url" "$manifest" || { echo "Flatpak manifest lacks $url" >&2; exit 1; }
    grep -Fq "sha256: $sha256" "$manifest" || { echo "Flatpak manifest lacks $arch updater checksum" >&2; exit 1; }
done <<<"$pins"
# BSD wc pads its count with spaces and GNU does not: compare the digits.
[[ $(grep -c 'appimageupdatetool-.*\.AppImage$' "$manifest") == "$(printf '%s\n' "$pins" | wc -l | tr -d '[:space:]')" ]] \
    || { echo 'Flatpak manifest pins a different AppImage updater set' >&2; exit 1; }
grep -Fq 'scripts/appimage-updater.sh "$out/usr"' scripts/bundle.sh
grep -Fq 'scripts/appimage-updater.sh "$stage"' scripts/package-cli.sh
grep -Fq '(lib/"pkgdeck").install Dir["lib/pkgdeck/*"]' packaging/homebrew/pkd.rb
echo 'PASS versioned AppImage, Flatpak, and Snap names, update metadata, and one AppImage updater'
