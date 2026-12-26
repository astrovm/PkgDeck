# Development

## Quick start

Run from the repository root with Bash, coreutils and rootless Podman.
The first run builds the image. These checks publish nothing.

```sh
scripts/verify.sh fast --engine podman               # formatting, scripts and CLI
scripts/verify.sh full --only tests --engine podman  # workspace tests
scripts/verify.sh full --engine podman               # lint, tests, coverage and builds
scripts/verify.sh containers --engine podman         # real APT and Homebrew changes
```

See `build/verification/latest` for logs. Verification stops at the first
failure and returns its exit code. Each stage has a 20-minute limit.
Set `PKGDECK_STAGE_TIMEOUT` in GNU `timeout` format to change it.

Run a [focused flow](../.agents/skills/verify-pkgdeck/SKILL.md) or open a shell in the same image.
The flow check fails if the expected tests did not run or were skipped.

```sh
scripts/container.sh development --exec scripts/verify-flow.sh install
scripts/container.sh development --shell
```

## SDK and prerequisites

For native builds, install rustup, Cargo and C/C++ compilers.
[`rust-toolchain.toml`](../rust-toolchain.toml) pins Rust. Cargo builds GPUI.

### Linux

Install `libapt-pkg-dev`, jq, pkg-config, LLD and the
[desktop libraries](../.github/actions/setup-desktop/action.yml).
GPUI uses wgpu on X11 or Wayland. Mesa supplies software Vulkan for Xvfb.

```sh
scripts/setup-dev.sh
source scripts/dev-env.sh
cargo run --locked -p pkgdeck
```

Setup checks prerequisites and installs the pinned `cargo-llvm-cov`, over any
other version of it. It leaves system packages and permissions alone. The
environment script locates Ubuntu's LLD. Omit `--engine podman` for native
verification. Use `CARGO_TARGET_DIR` for a separate build cache.

### macOS

Install Xcode. [Release builds](distribution.md#macos-signing) require the
Metal compiler. Check it with `xcrun -sdk macosx metal --version`.
For development without the compiler, load shaders at startup.

```sh
cargo run --locked -p pkgdeck --features gpui_platform/runtime_shaders
cargo test --locked -p pkgdeck --features gpui_platform/runtime_shaders
```

## GUI tests

| Test | What it checks |
| --- | --- |
| `crates/pkgdeck/tests/app.rs` | Controller behavior with a fake package manager |
| `crates/pkgdeck/tests/ui.rs` | Mouse, keyboard and GPUI accessibility tree |
| `crates/pkgdeck/tests/smoke.rs` | Real window on a private Linux Xvfb display |
| `scripts/tests/atspi-cache.sh target/debug/pkgdeck` | Linux accessibility notifications on private Xvfb and D-Bus sessions |
| `scripts/tests/macos-gui.sh` | macOS launch, window and menu bar |

The accessibility script needs Xvfb, xauth, xdotool, at-spi2-core, dbus-bin
and dbus-daemon. On Linux, compare layout and accessible names with
`cargo test --locked -p pkgdeck --lib ui::scene_tests`. Set
`PKGDECK_UPDATE_LAYOUT=1` only to record a reviewed change.

For optimized tests, keep GPUI debug assertions so the driver can find controls.

```sh
cargo --config 'profile.release.package.gpui.debug-assertions=true' \
      --config 'profile.release.package.gpui-macros.debug-assertions=true' \
      test --locked --release -p pkgdeck
```

### Screenshots

The examples use sample data and reduced motion. They need no display.

```sh
cargo run --locked -p pkgdeck --example screenshots              # GUI guide
cargo run --locked -p pkgdeck --example screenshots -- --themes   # nine README styles
cargo run --locked -p pkgdeck --example screenshots -- --refresh  # update states
```

These commands write to `docs/screenshots/`. For development previews,
run `cargo run --locked -p pkgdeck --example gallery`. It writes to
`target/gallery/`. Append one of these argument sets.

| Arguments | Result |
| --- | --- |
| `-- --check-overlays` | Check that Activity and Repositories open fully without writing images. |
| `-- --styles` | Compare all styles in both modes. Inspect `rows` for scrollbar overlap at maximum text size. |
| `-- --measure-lists --styles` | Time redraws and filtering with 100 and 10,000 rows. Omit `--styles` for Modern only. |

Compare median and 95th percentile on the same machine and build profile.
Timings cover GPUI frame preparation only.

## Coverage and mutation testing

CI combines Linux and macOS coverage. Each measured line must run on at least
one platform. See `coverage/lcov.info` and the exclusions in
[verify.sh](../scripts/verify.sh). The reset script drops coverage artifacts
from incompatible Rust versions.

```sh
scripts/container.sh development --exec scripts/mutants.sh diff origin/main
scripts/container.sh development --exec scripts/mutants.sh diff origin/main 0/4
scripts/container.sh development --exec scripts/mutants.sh shard 3/64
```

The commands check the branch diff, its first quarter and one repository
shard respectively. [cargo-mutants](https://mutants.rs) changes code and
runs the affected tests. Inspect `missed.txt`, `caught.txt` and logs in
`build/mutants/mutants.out`. Configure it in `.cargo/mutants.toml`.

The [Mutants workflow](../.github/workflows/mutants.yml) reports surviving
changes on Rust PRs without blocking merge. Check whether each survivor
changes behavior. Weekly runs cover a quarter of the repository and update
the **Missed mutants** issue.

## Podman details

- **Files**. The development container writes to the checkout as your user.
  Its `target/` is separate. Your home, credentials, package databases and
  daemon sockets stay outside.
- **Isolation**. Real package tests use fresh containers with read-only
  inputs. Container root creates test accounts and packages. Homebrew runs
  as a regular user. Without Podman as the build engine, `containers`
  builds the CLI locally first.
- **Resources**. Local runs default to half the CPUs and memory. Override
  `PKGDECK_CONTAINER_CPUS` or `PKGDECK_CONTAINER_MEMORY` (for example
  `8g`). Zero removes the limit. CI sets no limit.
- **Caches**. Images vary by inputs and architecture. Cargo caches vary
  by checkout and image under `$XDG_CACHE_HOME/pkgdeck/containers`
  (default `~/.cache/pkgdeck/containers`). Override with
  `PKGDECK_CONTAINER_CACHE`.
- **Rebuilds**. Remove the image tag to rebuild. Base images and Homebrew
  are pinned. Signed distribution repositories can change. Check
  `/opt/pkgdeck-os-packages.txt` inside the image.

## CI

[CI](../.github/workflows/ci.yml) tests x86_64 and aarch64. A local run
covers only the host architecture. See the [platform audit](platform-test-audit.md)
for historical results and [distribution](distribution.md) for packaging.

| Job | Scope |
| --- | --- |
| Audit | OSV checks `Cargo.lock`. Accepted advisories are documented in `osv-scanner.toml`. |
| Linux | Workspace tests and APT reader. x86_64 measures coverage. ARM64 runs Clippy and real [authorization tests](host-execution.md#testing). |
| macOS | Core, CLI, app inventory, permissions and cask adoption. Apple Silicon measures coverage and runs manager lifecycle tests on PRs. |
| Podman | CLI installation and removal with APT and Homebrew |
| Backends | Native and development managers. Pacman and AUR tests require x86_64. |
| Packages | Installed apps, CLI archives, host bridges, Homebrew recipes and startup checks |
| [CodeQL](../.github/workflows/codeql.yml) | Security scans. PRs that change code get a scan of every language, without tests, once they are ready for review. Main gets a full scan every day. |

Run host authorization and macOS inventory scripts only on disposable
GitHub runners. They create users, packages or application bundles.
macOS inventory logs and JSON reports are in `macos-native-<architecture>`.
Main saves build caches by architecture, toolchain and purpose. PRs restore
them without saving. Every run rebuilds the workspace's own crates, so
`scripts/ci/trim-target.sh` removes those from each cache first.

`scripts/tests/backends.sh dev` runs independent managers side by side on
macOS. Managers that share Homebrew stay in one lane. Each manager's log is
printed whole when it ends.

### Contributor checks

- Name tests for behavior, such as `failed_update_check_keeps_known_updates`.
  Use kebab-case job IDs, verb-first step names and
  `<kind>-<scope>-<architecture>` artifact names.
- Test setup changes with fresh and warm caches. Run `pinact run --verify`
  after workflow edits.
- `scripts/check-qt-free.sh` checks dependencies and CLI linkage.
  `scripts/check-no-python.sh` checks project scripts and calls.
- `cargo xtask` runs `gui`, `gui-failure`, `gui-lifecycle`, `gui-write` and
  `apt-lock-probe`. Package checks use `scripts/xtask.sh` after
  `cargo build -p pkgdeck-tools`.
- `scripts/build-apt.sh` builds the GPL-2.0-or-later APT reader separately.
  `scripts/bundle-apt.sh` packages its libraries, loader and licenses.
  Writes use the system package manager.
