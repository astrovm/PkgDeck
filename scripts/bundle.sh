#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
out=build/AppDir
rm -rf -- "$out"
mkdir -p "$out/usr/"{bin,lib,libexec}
# CI builds these in `scripts/container.sh portable` and passes its release
# folder, so they work with glibc 2.35 (docs/distribution.md).
release=${PKGDECK_RELEASE_DIR:-${CARGO_TARGET_DIR:-target}/release}
scripts/appimage-updater.sh "$out/usr"
cp "$release/"{pkd,pkgdeck} "$out/usr/bin/"
cp "$release/pkgdeck-host-runner" "$out/usr/libexec/"
# The APT reader brings its own libraries, glibc and loader, like the CLI
# archive. So it can use a newer APT than the oldest supported system has.
scripts/bundle-apt.sh "$out/usr"
cp packaging/appimage/AppRun "$out/AppRun"
chmod +x "$out/AppRun"
for pair in desktop:applications metainfo.xml:metainfo svg:icons/hicolor/scalable/apps; do
    suffix=${pair%%:*}
    directory=${pair#*:}
    name=io.github.astrovm.PkgDeck.$suffix
    mkdir -p "$out/usr/share/$directory"
    cp "assets/$name" "$out/usr/share/$directory/"
    if [[ $suffix != metainfo.xml ]]; then cp "assets/$name" "$out/"; fi
done
# The portable build already resolved the full library tree on Ubuntu 22.04.
# Only a native build should collect libraries from this system.
if [[ -d $release/runtime-libs ]]; then
    cp -a "$release/runtime-libs/." "$out/usr/lib/"
else
    scripts/bundle-libs.sh "$out/usr/lib" window "$out/usr/bin/pkd" "$out/usr/bin/pkgdeck" "$out/usr/libexec/pkgdeck-host-runner"
fi
# File managers and the AppImage catalog show .DirIcon as the thumbnail, and
# the catalog wants a PNG. appimagetool links it to the SVG, unless it exists.
icon=usr/share/icons/hicolor/256x256/apps/io.github.astrovm.PkgDeck.png
mkdir -p "$out/${icon%/*}"
rsvg-convert -w 256 -h 256 -o "$out/$icon" assets/io.github.astrovm.PkgDeck.svg
ln -sfn "$icon" "$out/.DirIcon"
mkdir -p "$out/usr/share/licenses/pkgdeck"
cp LICENSE "$out/usr/share/licenses/pkgdeck/"
cp crates/pkgdeck/GPUI-LICENSE "$out/usr/share/licenses/pkgdeck/GPUI-APACHE-2.0"
cp vendor/accesskit_unix/LICENSE-MIT "$out/usr/share/licenses/pkgdeck/ACCESSKIT-UNIX-MIT"
cp crates/pkgdeck/assets/fonts/Inter-LICENSE.txt "$out/usr/share/licenses/pkgdeck/INTER-OFL"
cp crates/pkgdeck/assets/fonts/Selawik-LICENSE.txt "$out/usr/share/licenses/pkgdeck/SELAWIK-OFL"
cp crates/pkgdeck/assets/fonts/W95FA-LICENSE.txt "$out/usr/share/licenses/pkgdeck/W95FA-OFL"
