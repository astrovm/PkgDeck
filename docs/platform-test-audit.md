# Platform test audit

**2026-09-26 to 2026-09-27.** [PR #114](https://github.com/astrovm/PkgDeck/pull/114)
added native Mac inventory and Rust tests. [PR #118](https://github.com/astrovm/PkgDeck/pull/118)
updated packaging checks. The initial Mac inventory and cask tests passed
on Intel and Apple silicon in [CI run 36280176056](https://github.com/astrovm/PkgDeck/actions/runs/36280176056).

The September findings cover Qt. The window checks below include the
October 9 update for egui ([PR #197](https://github.com/astrovm/PkgDeck/pull/197)).
PkgDeck now uses GPUI. See [Development](development.md) for the current
test setup and the checks on each commit for its results.

## Platform coverage

Linux and macOS each ran on `x86_64` and `aarch64`. Windows was outside
the supported matrix. All four targets ran core, CLI and applicable GUI
Rust tests, window logic with a fake manager, single-instance forwarding
and HTTPS media cache checks.

| Check | Linux | macOS |
| --- | --- | --- |
| Terminal confirmation | GNU `script` | Apple `script` |
| Window | Xvfb startup, keyboard input with xdotool, clean failure without a display | Cocoa startup and menu smoke test. No automated keyboard input. |
| System integration | Real sudo, polkit, APT locks and dpkg | XML and binary plists, application folders and Homebrew ownership |
| Packaging | AppImage, Snap and Flatpak host bridge, static Homebrew CLI formula and Alpine archive test | Homebrew cask with the app and CLI, launched through the `pkgdeck` link |

The egui smoke test ran `pkgdeck --smoke-test` 15 times. Each run had to
print `PKGDECK_GUI_READY` and `PKGDECK_TRAY_MENU Open|Check now|Quit`.
The first launch had 180 seconds and later launches had 60 seconds each.
Timeouts saved process samples. An unresponsive IconServices daemon caused
a warning and a skipped check. The Linux formula test allowed a nonzero
`pkd sources` exit when sandbox detection failed.

## Backend execution coverage

| Sources | What the audit established |
| --- | --- |
| APT, DNF, Zypper | Real lifecycle tests on both Linux architectures. APT also covered GUI authorization, cancellation and locks. |
| Pacman | Real lifecycle on Linux x86_64 only. The official Arch container lacked an arm64 image. Both CPUs ran parser and command tests. |
| Snap, Flatpak, AppImage | Both Linux architectures ran real packages. Snap and Flatpak needed network access. AppImage discovery and import used fixtures. |
| Homebrew formulae | Linux lifecycle containers, a real formula during Mac packaging and metadata tests on all four targets |
| Mac apps and casks | Both Mac architectures used real `plutil` and a local cask. Tests covered duplicate copies, receipts, bad metadata, permissions, symlinks, search, details and rejected writes. |
| Cargo, npm, pnpm, Bun, pip, pipx, uv, Composer, RubyGems | Isolated jobs on all four targets verified installed state with each manager. |
| Docker and Podman images | Transport fixtures on all four targets. Running test containers did not exercise image management against live daemons. |
| Codex, Claude Code, Grok, OpenCode | Compiled fixtures exercised real process calls and ownership checks on all four targets. No vendor logins or live updater downloads. |
| Firmware | fwupd fixtures only. Flashing required hardware. |

## Findings and fixes

| Area | Fixes in PR #114 |
| --- | --- |
| Process history | A portable process check replaced Linux `/proc` checks that marked active Mac operations as interrupted. |
| Portability | Terminal fixtures used native commands and paths. Symlink tests used each platform's error code. |
| Inventory | The GUI gained the missing `macos-apps` label. If a bundle disappeared, other results stayed visible. |
| Package selection | Only absolute `.app` paths triggered inventory lookups for details. Failed reads stayed out of plans to change packages. |
| GUI tests | Tests waited for the recorded outcome and kept the app user's settings. Qt tests used the shipped Mac style and checked that Linux authorization controls stayed hidden. |
| Removal tests | Checks failed explicitly if the package manager still listed a removed package. |

PR #118 fixed four packaging and detection issues.

1. Mac searches skipped AppImage after an availability check.
2. The cask cleared quarantine after checksum verification so Gatekeeper
   would allow the ad hoc signed app to launch.
3. The Qt binary relaunched inside the bundle to find plugins when started
   through Homebrew's link.
4. Static CLI checks accepted both `statically linked` on arm64 and
   `static-pie linked` on x86_64.

## Remaining validation boundaries

One manual Apple silicon check covered Finder launch, source detection and
search through accessibility controls. The matrix left Cocoa interaction,
GPU and Metal rendering, multiple Homebrew prefixes and signed vendor app
variants unverified.

The September inventory tests covered read-only discovery. Later
[adoption and recovery tests](support-expansion-report.md#moving-standalone-mac-apps-to-homebrew)
used a disposable cask. They did not establish general migration support.
