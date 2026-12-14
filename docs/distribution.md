# Packages and releases

[Install PkgDeck](../README.md#install) or download a
[release](https://github.com/astrovm/PkgDeck/releases/latest).
Each release provides x86_64 and aarch64 builds, SHA-256 checksums and build
provenance. Asset names start with `PkgDeck-v<version>-`.

## Choose a package

| Package | Requirements and updates |
| --- | --- |
| Linux Flatpak | The [signed repository](https://github.com/astrovm/flatpak) supplies updates through `flatpak update`. GitHub also offers standalone bundles. |
| Linux AppImage | glibc 2.35 or later. Users of v0.1.1 must download v0.1.2 or later once to enable automatic updates. |
| Linux classic Snap | glibc 2.35 or later. Download from GitHub. |
| macOS Homebrew cask | macOS 26 or later. Installs `/Applications/PkgDeck.app`, `pkgdeck` and `pkd`. |
| Linux Homebrew formula | Prebuilt `pkd` CLI only. |

All packages manage software on the host. Flatpak needs host file access and
a [command bridge](host-execution.md#flatpak). The same authorization rules
apply to native and packaged builds.

### Homebrew

The [installation commands](../README.md#macos-26-or-later) use the full
tap URL because the repository name lacks the `homebrew-` prefix.
Homebrew 6 and later skip untrusted taps during upgrades.

On Linux, tap and trust the same repository, then run
`brew install astrovm/pkgdeck/pkd`. To migrate from the pre-0.1.10
`pkgdeck` formula, run `brew uninstall --formula pkgdeck` once before
installing the current cask or formula.

## Publish a release

1. Bump the workspace version in a pull request. Wait for CI, including
   the Homebrew installation tests, then merge.
2. Tag the reviewed commit on `main` as `v<version>`. Never move or reuse
   a published tag. [CI](../.github/workflows/ci.yml) verifies the merge
   and reuses passing tests only for an identical tree.
3. Check **Publish / Release**. After packaging tests pass, it publishes
   the archives, AppImage update files, Flatpak manifest, checksums and
   provenance.
4. Check both [distribution jobs](../.github/workflows/publish.yml).

| Job | Result | Required secret |
| --- | --- | --- |
| **Publish / Homebrew** | Opens a PR with the [recipes](../packaging/homebrew) and new hashes. CI installs both packages. Passing checks trigger a squash merge. A failure leaves the PR open. | `HOMEBREW_REPO_TOKEN` with Contents and Pull requests write access to `astrovm/PkgDeck` |
| **Publish / Flatpak** | Sends the release to `astrovm/flatpak` for publication. | `FLATPAK_REPO_TOKEN` with Contents write access to `astrovm/flatpak` |

After the recipe merge, run `brew update`. To republish an existing Flatpak
release, run `publish.yml` in `astrovm/flatpak` with
`repository=astrovm/PkgDeck` and the release tag.

## macOS signing

[Build the bundle](../scripts/bundle-macos.sh) on macOS 26 with Xcode.
The script checks that the app loads no Homebrew libraries. Check Metal
with `xcrun -sdk macosx metal --version`. If missing, run
`xcodebuild -downloadComponent MetalToolchain`.

Reuse the same certificate across updates so macOS can recognize existing
privacy approvals. Replacing it or moving from ad-hoc signing can require
new approvals. A self-signed identity provides continuity without Apple
Developer ID trust or notarization. The cask verifies the checksum before
removing quarantine.

Create the identity once, outside the repository.

```sh
scripts/create-macos-signing.sh "$HOME/Library/Application Support/PkgDeck/release-signing"
```

Back up the directory securely. **Never commit or log the private key or
password.** Store base64-encoded `signing.p12` in `MACOS_SIGNING_P12` and
the contents of `password.txt` in `MACOS_SIGNING_PASSWORD`. Only
`certificate.pem` is public.

Main and tag builds sign the app and CLI in a temporary keychain and fail
if either secret is invalid. PR builds use test identities and ad-hoc bundles.

For local signing, import the certificate into your keychain and set
`PKGDECK_SIGNING_IDENTITY` to its SHA-1 fingerprint. Optionally set
`PKGDECK_SIGNING_KEYCHAIN`. Use `PKGDECK_REQUIRE_SIGNING=1` to reject
ad-hoc builds. Developer ID Application identities also work.

## Linux builds

Run `scripts/verify.sh full --engine podman` for local checks. See
[packaging](../scripts/package.sh) and [bundling](../scripts/bundle.sh)
for individual steps.

- **CLI**. [package-cli.sh](../scripts/package-cli.sh) builds static musl
  binaries for `pkd` and the host runner. The archive includes the
  [AppImage updater](../scripts/appimage-updater.sh).
- **AppImage and Snap**. The Ubuntu 22.04 portable image produces a shared
  bundle. [bundle-libs.sh](../scripts/bundle-libs.sh) collects X11 keyboard
  and cursor libraries. The desktop supplies XCB, Fontconfig, FreeType and
  graphics drivers. GPUI uses Vulkan or OpenGL ES on X11 or Wayland.
- **APT**. The CLI archive, AppImage and Snap ship an isolated reader,
  loader and libraries in `lib/pkgdeck/apt`. Other binaries target glibc 2.35.
- **Flatpak**. The Freedesktop SDK builds the app. Its matching Platform
  runtime supplies desktop libraries and Mesa through the GL extension.

CI tests the AppImage on Ubuntu 22.04, 24.04, 26.04 and Debian 13.
The [catalog check](../scripts/ci/appimage-catalog-test.sh) runs only on
disposable GitHub runners because it changes the host as root. It uses
software OpenGL ES to avoid a black Vulkan window under Xvfb. New warnings
fail the check. Known warnings cover the APT reader's glibc, the metadata
filename and the dark window.

Packages include PkgDeck's MIT license and notices for the APT reader,
GPUI, fonts and libraries.
