# Development

## Quick start

The easiest way to build and test is with rootless Podman. It provides the
whole toolchain and runs GUI tests off-screen, away from your desktop. CI uses
the same scripts.

```sh
scripts/verify.sh fast --engine podman                # formatting, script tests, terminal lint/tests/build
scripts/verify.sh full --only tests --engine podman   # workspace tests only
scripts/verify.sh full --engine podman                # lint, tests, coverage report, release builds
scripts/verify.sh containers --engine podman          # real APT and Homebrew install/remove tests
```

You can run these from any directory. Nothing is ever published.

- Logs go to `build/verification/<UTC timestamp>-<mode>-<suffix>/`, and
  `build/verification/latest` points to the newest run. Output also streams to
  the terminal.
- The first failed stage stops the run and keeps its exit code.
- Each stage times out after 20 minutes. Set `PKGDECK_STAGE_TIMEOUT` to change
  it (GNU `timeout` format).

## Running single tests

Use the same container image and caches:

```sh
scripts/container.sh development --exec cargo test --locked -p pkgdeck --test app search_debounces_ranks_and_installs
scripts/container.sh development --shell
```

GUI tests that open a real window use a private Xvfb display with xdotool.
They never touch your display.

## Mutation testing

`scripts/mutants.sh` runs [cargo-mutants](https://mutants.rs): it changes the
code in small ways, such as flipping a comparison or emptying a function, and
runs that crate's tests for each change. A change no test notices is a missed
mutant, code whose behavior nothing checks.

```sh
scripts/container.sh development --exec scripts/mutants.sh diff origin/main       # what your branch changed
scripts/container.sh development --exec scripts/mutants.sh diff origin/main 0/4   # the first of 4 parts of it
scripts/container.sh development --exec scripts/mutants.sh shard 3/64             # one part of everything
```

Results land in `build/mutants/mutants.out` (`missed.txt`, `caught.txt` and a
log per mutant). Settings live in `.cargo/mutants.toml`.

It never blocks a merge. On a pull request that changes Rust, the `Mutants`
workflow mutates the changed lines and keeps one comment listing what no test
caught; the comment goes away once everything is. Each one is a lead for a
follow-up PR, unless the change doesn't alter behavior. Every week it runs a
quarter of all mutants and lists what survived in the open "Missed mutants"
issue. A pull request that changes this setup also runs part 0 of the 64, so
a broken setup shows before the weekly run.

### GUI tests

- `crates/pkgdeck/tests/app.rs` runs the window's logic against a fake
  package manager, with no window.
- `crates/pkgdeck/tests/ui.rs` drives GPUI with mouse and keyboard input
  and reads its accessibility tree. For optimized tests, use
  `cargo --config 'profile.release.package.gpui.debug-assertions=true' --config 'profile.release.package.gpui-macros.debug-assertions=true' test --locked --release -p pkgdeck`
  so the driver can locate controls.
- On Linux, `cargo test --locked -p pkgdeck --lib ui::scene_tests` compares
  layout and accessible names at each window size. Set
  `PKGDECK_UPDATE_LAYOUT=1` to record a reviewed layout change.
- Unit tests in `crates/pkgdeck/src` cover the list rules, settings, opening
  files and links, and the media cache.
- `crates/pkgdeck/tests/smoke.rs` opens the real window on Xvfb (Linux).
- On Linux, `scripts/tests/atspi-cache.sh target/debug/pkgdeck` checks the
  accessibility notifications on a private display and D-Bus session.
  It needs Xvfb, xauth, xdotool, at-spi2-core, dbus-bin and dbus-daemon.
- `scripts/tests/macos-gui.sh` runs `pkgdeck --smoke-test` on macOS and
  checks the menu bar menu.
- Run `cargo run --locked -p pkgdeck --example screenshots` to refresh
  the GUI guide. Add `-- --themes` for the nine full-size README previews
  or `-- --refresh` for the update check examples. These commands use
  sample data and write PNGs to `docs/screenshots/`.
- `cargo run -p pkgdeck --example gallery` draws every page to
  `target/gallery/*.png` with no display, so you can check the look by eye.
  The screenshot examples use reduced motion to show the final frame.
  Append `-- --check-overlays` to check that Activity and Repositories open
  fully before capture. This check writes no images.
- Append `-- --styles` to compare all nine styles in light and dark modes.
  The `rows` images show the scrollbar beside package actions at the largest
  text size. Use `-- --measure-lists --styles` to time redraws and filter
  changes with 100 and 10,000 rows. Omit `--styles` to time Modern alone.
  Compare the median and 95th percentile on the same machine with the same
  build profile. These timings cover GPUI frame preparation. They exclude
  display latency and package manager calls.

Coverage skips the drawing code (`crates/pkgdeck/src/ui/`, `platform.rs`,
`main.rs`) and `pkgdeck-tools`. Everything the window decides is measured.

To test without Podman, install the prerequisites below, run
`scripts/setup-dev.sh`, and drop `--engine podman`.

For the macOS app bundle and the Linux CLI-only Homebrew package, see
[distribution](distribution.md). The native `full` check targets Linux.

## SDK and prerequisites

Cargo builds GPUI with the app. Linux uses wgpu on X11 or Wayland.
macOS uses Metal. `setup-dev.sh` installs `cargo-llvm-cov`. Rust comes
from `rust-toolchain.toml`.

You need:

- rustup and Cargo
- a C and C++ compiler
- `libapt-pkg-dev`, jq, pkg-config, and LLD
- on Linux, Fontconfig, FreeType, XCB, xkbcommon, X11, Wayland and the
  graphics libraries in `.github/actions/setup-desktop/action.yml`. Mesa
  provides a software Vulkan driver for tests on Xvfb.
- on macOS, Xcode. Release packages compile the Metal shaders at build
  time. Check the separate shader compiler with `xcrun metal --version`.

`setup-dev.sh` tells you which commands are missing. It never installs system
packages or changes permissions.

To build and run the app:

```sh
source scripts/dev-env.sh
cargo run --locked -p pkgdeck
```

If Xcode lacks the Metal compiler, you can still run the app and its
tests on macOS. These commands ask GPUI to compile the shaders when the
app starts.

```sh
cargo run --locked -p pkgdeck --features gpui_platform/runtime_shaders
cargo test --locked -p pkgdeck --features gpui_platform/runtime_shaders
```

`dev-env.sh` only puts LLD on `PATH` when Ubuntu installs it in a versioned
LLVM folder.

### Notes

- Coverage is written to `coverage/lcov.info`. Set `CARGO_TARGET_DIR` to use a
  separate build cache.
- `scripts/coverage-reset.sh` runs before each coverage build. It removes the
  coverage build folder when another rustc built it: test binaries of an older
  toolchain would join the report with zero counts.
- `scripts/check-qt-free.sh` makes sure Qt never comes back: it checks the
  Cargo dependencies and what the final `pkd` binary links.
- Script tests use fake commands and temporary log folders. Real package
  changes only happen inside disposable containers.
- When changing setup scripts, test a fresh setup and a second, cached setup.
- CI runs on x86_64 and aarch64. Passing on x86_64 locally doesn't prove ARM
  works.
- Run `pinact run --verify` after changing GitHub workflows.

## CI

The workflow is called `CI`. Check names follow `Category / Scope (architecture)`:

| Check | What it does |
| --- | --- |
| `Audit / Known vulnerabilities` | Scans `Cargo.lock` with `osv-scanner`. A new advisory fails it; `osv-scanner.toml` lists the ones accepted for now and why |
| `Test / Linux (x86_64, aarch64)` | Everything on Linux once per architecture: format and infrastructure checks, the APT helper, and all workspace tests. x86_64 measures them for coverage, the slowest build, so aarch64 also runs clippy and the real sudo/polkit and APT lock tests |
| `Test / macOS (x86_64, aarch64)` | All core/CLI tests (measured for coverage on Apple Silicon), real app inventory, Homebrew cask ownership and adoption, including recovery from a failed adoption, then real lifecycle tests for every development manager and MacPorts (prebuilt archives only). Pull requests run the lifecycle tests on Apple Silicon only; the Intel runner takes over half an hour for them, and Linux covers the same managers. Release tags without PR proof run them on both. One job per Mac, since only 5 macOS runners run at once |
| `Mutants / Changed code` | The separate `Mutants` workflow tests changed Rust lines in groups of about 75 mutants, up to 64 groups. One PR comment lists what no test caught. The weekly run covers every mutant in 64 parts, a quarter each week, and reports in the open "Missed mutants" issue |
| `Coverage / Combined` | The 100% gate: merges the Linux and macOS reports; a line counts once and is covered when a test ran it on any platform |
| `Test / Podman (x86_64, aarch64)` | CLI build in the development container and CLI APT/Homebrew install/remove tests |
| `Test / Backends / native (linux-x86_64, linux-aarch64)` | Real DNF, Zypper, apk, XBPS, Snap, Toolbx and Distrobox lifecycle tests, plus Pacman and the AUR on x86_64. On main it only builds the CLI, to save the cache both backend groups restore |
| `Test / Backends / dev (linux-x86_64, linux-aarch64)` | Real lifecycle tests for every development manager on Linux; the job summary lists each backend's result |
| `Package / AppImage + Snap (x86_64, aarch64)` | Release build, packages, and GUI tests on the packaged app |
| `Package / AppImage catalog test` | Runs the AppImage catalog's own test (`code/worker.sh` from appimage.github.io, pinned) on the x86_64 AppImage on Ubuntu 22.04. It fails on a missing screenshot or a warning the script does not list as known |
| `Package / Flatpak (x86_64, aarch64)` | Flatpak build, installed GUI, and host bridge tests |
| `Package / macOS app (x86_64, aarch64)` | Self-contained `PkgDeck.app` build, bundle checks, window, controller, startup and media tests, then installs that app through a Homebrew cask and checks it starts |
| `Package / Linux CLI (x86_64, aarch64)` | Static `pkd` and host runner archive, tested on Alpine |
| `Test / Homebrew (Linux)` | Renders the tap from the Linux packages and installs and tests the formula; published recipes are checked on macOS too |
| `Release / Verify reviewed commit` | On `v*` tags: the tag must be on main and be the merge commit of a pull request that reached main, directly or as part of a stack merged bottom first. When that PR's successful CI tested the exact tree, its tests aren't run again |
| `Prune superseded caches` | On main only: keeps the newest copy of each build cache, whatever lockfile built it, so the 10 GB limit never evicts the ones pull requests restore |

The macOS job's native tests use real `plutil` with XML and binary bundles, system and
user application directories, a locally built cask installed by Homebrew, and
actual permission-denied folders. It checks exact-copy ownership, duplicate
copies, App Store receipts, malformed metadata, nested/helper apps, symlinks,
partial results, details, search, and rejection of writes. Fixtures have an
executable launch marker that must remain absent. JSON reports and lifecycle
logs are uploaded as `macos-native-<architecture>` artifacts. The script is
restricted to disposable GitHub-hosted runners because it creates bundles in
`/Applications` and installs a temporary cask. It does not validate signed vendor
apps, adoption, or migration; those writes remain unsupported.

The [platform test audit](platform-test-audit.md) records which checks use real
managers, which use fixtures, and which require hardware or a native desktop.

Naming rules:

- Job IDs and log stages use kebab-case: `test-workspace`, `lint-terminal`,
  `build-release`, `check-coverage`.
- Step names start with a verb: `Install`, `Build`, `Run`, or `Upload`.
- Artifacts use `<kind>-<scope>-<architecture>`, like `logs-podman-aarch64`.
- Rust tests use descriptive snake_case names.
- A test name is a short sentence about the behavior it checks, like
  `failed_update_check_keeps_known_updates`. Don't name tests after a list of
  topics, a development phase, or the toolkit that runs them.

Desktop jobs share `.github/actions/setup-desktop`. Packaging tools are only
installed for packaging jobs, and `cargo-llvm-cov` only for coverage. Release
builds happen in packaging jobs. The Podman job doesn't repeat lint, coverage,
workspace tests, or release builds.

Rust caches are split by architecture and purpose (terminal, lint, tests,
coverage, release, macOS native, Homebrew GUI tests). Cache keys include
dependencies, toolchain, and source revision, and fall back to the newest cache
for the same dependencies. Pull requests also fall back to any cache of that
purpose; main doesn't, so a cache never carries old dependency builds along.
Only pushes to main save caches; they rerun the cache-owning jobs, building
what pull requests build (coverage, clippy and test binaries included), so
every pull request starts from main's build outputs. Pull requests restore
without saving, because GitHub never shares one pull request's caches with
another. The native backend jobs save the terminal cache on main and both
backend groups restore it. Container caches are separate. CI builds keep line
tables only, not full debug info, and no incremental data, which keeps caches
well under the 10 GB limit.

## Podman details

On the host you only need Bash, coreutils, and rootless Podman:

```sh
scripts/verify.sh full --engine podman
scripts/verify.sh fast --engine podman
scripts/verify.sh containers --engine podman
```

`containers` builds the CLI in the development image, then runs real APT and
Homebrew install/remove tests in a separate throwaway container. Without
`--engine podman`, it builds the CLI with your local Cargo first.

The development image has the pinned Rust toolchain and the display
libraries the GUI tests need. It runs the same `setup-dev.sh` and `verify.sh` as native builds and
CI. Base images are pinned by digest and support x86_64 and aarch64. Tests use
your machine's architecture.

### Caches

Images are tagged by their inputs and architecture. Cargo
downloads and build output are kept in `$XDG_CACHE_HOME/pkgdeck/containers`
(or `~/.cache/pkgdeck/containers`), separated by checkout path and image. Set
`PKGDECK_CONTAINER_CACHE` to move them. Later runs reuse them. The first run
also builds the image and dependencies.

### Isolation

- Files are created with your user ID (`--userns=keep-id`).
- Your local `target/` is hidden inside the container, so the two builds never
  mix.
- The checkout is writable so builds can write config and logs.
- Your home folder, Cargo credentials, package databases, and daemon sockets
  are never mounted.
- GUI tests use off-screen rendering or a private Xvfb display.
- A local run gets half of Podman's CPUs and memory, so the rest of your
  computer stays usable. Set `PKGDECK_CONTAINER_CPUS` or
  `PKGDECK_CONTAINER_MEMORY` (bytes, or a size like `8g`) to change it, or `0`
  for no limit. CI runs have no limit.

The install/remove test container only mounts the checkout and the built
binaries, read-only. Root inside the container can create test users and
packages but has no root access on your machine. Homebrew runs as a normal
user at `/home/linuxbrew/.linuxbrew`. Each run starts fresh and is deleted
afterward.

### Reproducibility

Ubuntu and Rust base images and
Homebrew 7.0.6 are pinned. The Homebrew tarball has a committed SHA-256. OS
packages still come from the distro's current signed repositories, so a
rebuild can differ from a saved image. The exact OS package list is saved to
`/opt/pkgdeck-os-packages.txt` in each image. To rebuild an image, delete its
tag. The scripts never delete unrelated images or caches.

## Authorization tests in CI

CI runs `scripts/tests/host-authorization.sh` as root on a fresh GitHub-hosted
Ubuntu 26.04 x86_64 runner. The script refuses to run anywhere else. It
creates a test package and test users, then checks:

- that package managers are detected
- that unauthorized users are denied
- APT lock handling
- install and remove through both sudo and polkit

It cleans up afterward, and GitHub discards the runner.

APT and Homebrew install/remove tests also run in rootless Podman on both
architectures. These don't cover desktop password prompts, installed
Flatpak/Snap bridges, FUSE, or a real display.

## Tools

- `cargo xtask` runs the Rust acceptance tests: `gui`, `gui-failure`,
  `gui-lifecycle`, `gui-write`, and `apt-lock-probe`. Build it once with
  `cargo build -p pkgdeck-tools`; `scripts/xtask.sh` runs it for package
  checks. GUI tests drive the GPUI window on private Xvfb displays with
  xdotool, using temporary settings. These
  test tools don't count toward the 100% coverage gate.
- `scripts/build-apt.sh` builds the separate APT reader (GPL-2.0-or-later)
  from `libapt-pkg-dev`. It stays a separate program so APT isn't linked into
  the app. `scripts/bundle-apt.sh` bundles its libraries, glibc, loader and
  license notices for the CLI archive, AppImage and Snap, so users don't need
  development headers or a matching APT version. Package changes still use the
  system's own package manager and password prompt.
- `scripts/check-no-python.sh` rejects Python scripts and Python calls in
  this project. It doesn't apply to the OS, cloud-init, or package
  managers.
