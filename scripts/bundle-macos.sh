#!/usr/bin/env bash
# Build a self-contained PkgDeck.app (GUI and pkd), then zip it for the
# Homebrew cask.
set -euo pipefail
[[ $(uname -s) == Darwin ]] || { echo 'bundle-macos.sh requires macOS' >&2; exit 1; }
cd "$(dirname "${BASH_SOURCE[0]}")/.."
version=${PKGDECK_VERSION:-$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -n1)}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Invalid PkgDeck version: $version" >&2; exit 1; }
case "$(uname -m)" in
    arm64) arch=aarch64 ;;
    x86_64) arch=x86_64 ;;
    *) echo "Unsupported macOS architecture: $(uname -m)" >&2; exit 1 ;;
esac
work=$PWD/build/macos
app=$work/PkgDeck.app
contents=$app/Contents
target=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$work" build/artifacts

cargo build --locked --release -p pkgdeck -p pkd

rm -rf "$app"
mkdir -p "$contents/MacOS" "$contents/Resources" "$contents/Resources/licenses"
cp "$target/pkgdeck" "$target/pkd" "$contents/MacOS/"
cp LICENSE "$contents/Resources/licenses/PkgDeck"
cp crates/pkgdeck/GPUI-LICENSE "$contents/Resources/licenses/GPUI-APACHE-2.0"
cp crates/pkgdeck/assets/fonts/Inter-LICENSE.txt "$contents/Resources/licenses/Inter"
cp crates/pkgdeck/assets/fonts/Selawik-LICENSE.txt "$contents/Resources/licenses/Selawik"
cp crates/pkgdeck/assets/fonts/W95FA-LICENSE.txt "$contents/Resources/licenses/W95FA"
# sudo's password prompt for Homebrew casks that need administrator access.
install -m 755 packaging/macos/pkgdeck-askpass "$contents/Resources/pkgdeck-askpass"
iconset=$work/PkgDeck.iconset
rm -rf "$iconset"
mkdir -p "$iconset"
# sips comes with macOS and draws the SVG at each size. Homebrew has no new
# bottles for Intel Macs: there librsvg needs 35 builds from source, LLVM and
# Rust among them, and the CI job did not get through them in an hour.
for pair in 16:16x16 32:16x16@2x 32:32x32 64:32x32@2x 128:128x128 256:128x128@2x \
    256:256x256 512:256x256@2x 512:512x512 1024:512x512@2x; do
    size=${pair%%:*}
    png=$iconset/icon_${pair#*:}.png
    sips -s format png -z "$size" "$size" assets/io.github.astrovm.PkgDeck.svg --out "$png" >/dev/null
    # sips reports success when it skips its source and writes nothing, and
    # an icon needs an alpha channel.
    drawn=$(sips -g pixelWidth -g pixelHeight -g hasAlpha "$png" | awk 'NR > 1 {printf "%s ", $2}')
    [[ $drawn == "$size $size yes " ]] ||
        { echo "sips drew $png as '$drawn', not as $size x $size with an alpha channel" >&2; exit 1; }
done
iconutil -c icns "$iconset" -o "$contents/Resources/PkgDeck.icns"

# Every Mach-O file must load only system libraries or bundled copies. One
# file(1) call finds them among the ~2000 files; running it per file is slow.
leaks=
minos=
while IFS= read -r -d '' file && IFS= read -r kind; do
    [[ $kind == *Mach-O* ]] || continue
    load=$(otool -l "$file")
    # Build-time rpaths would let a developer's Homebrew mask a missing copy.
    awk '/cmd LC_RPATH/ {getline; getline; print $2}' <<<"$load" | while IFS= read -r rpath; do
        [[ $rpath == @* ]] || install_name_tool -delete_rpath "$rpath" "$file"
    done
    # Older targets (x86_64 defaults to 10.12) record it as
    # LC_VERSION_MIN_MACOSX's version instead of LC_BUILD_VERSION's minos.
    minos+=$(awk '/minos/ {print $2} /cmd LC_VERSION_MIN_MACOSX/ {getline; getline; print $2}' <<<"$load")$'\n'
    # A copied library keeps its original install name as its ID; only the
    # libraries it loads matter.
    id=$(otool -D "$file" | sed -n 2p)
    if otool -L "$file" | tail -n +2 | awk '{print $1}' | grep -vxF "${id:-/}" |
        grep -Ev '^(/usr/lib/|/System/|@)'; then
        leaks+="$file"$'\n'
    fi
done < <(find "$app" -type f -exec file -0 {} +)
[[ -z $leaks ]] || { printf 'Unbundled library references in:\n%s' "$leaks" >&2; exit 1; }

# The newest minimum OS among bundled binaries is the app's minimum.
minimum=$(grep . <<<"$minos" | sort -t. -k1,1n -k2,2n | tail -n 1) ||
    { echo 'No bundled binary records a minimum macOS version' >&2; exit 1; }
cat > "$contents/Info.plist" <<XML
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>io.github.astrovm.PkgDeck</string>
  <key>CFBundleName</key><string>PkgDeck</string>
  <key>CFBundleDisplayName</key><string>PkgDeck</string>
  <key>CFBundleExecutable</key><string>pkgdeck</string>
  <key>CFBundleIconFile</key><string>PkgDeck</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$minimum</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
XML

scripts/sign-macos.sh "$app"
zip=build/artifacts/PkgDeck-v$version-macos-$arch.zip
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
echo "Built $zip (macOS $minimum or later)"
