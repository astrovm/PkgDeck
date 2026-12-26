# Architecture

All facts on this page were inspected in the source or the tracker. None
were executed.
Read [the package engine](../shared-engine.md) and
[host access](../host-execution.md) first. This page adds only what they
do not say.

## Crates and entry points

| Crate | Role | Entry point |
| --- | --- | --- |
| `crates/pkgdeck-core` | Engine, backends, host boundary. Also builds `pkgdeck-host-runner`. | `src/engine.rs`, `src/backends/mod.rs` (`native_engine`), `src/bin/host-runner.rs` |
| `crates/pkd` | CLI | `src/main.rs`, then `cli::run` |
| `crates/pkgdeck-app` | Window logic without a toolkit | `src/controller/mod.rs` (`Controller`) |
| `crates/pkgdeck` | GPUI window, tray and notifications | `src/main.rs`, `src/app.rs`, `src/ui/` |
| `crates/pkgdeck-tools` | `cargo xtask` driver for GUI acceptance runs | `src/main.rs` |
| `crates/pkgdeck-core/test-support` | Turns on the `test-support` feature for integration tests. It holds no tests. | `lib.rs` |

`default-members` in [Cargo.toml](../../Cargo.toml) are `pkgdeck-core` and
`pkd` only. A bare `cargo build`, `cargo test` or `cargo clippy` does not
touch the three app crates. Pass `--workspace` or `-p`.

## Who decides what

| Decision | Owner |
| --- | --- |
| Cancellation, registration, capabilities, availability, result validity | `Engine` |
| Version comparison, command lines, output parsing | Each backend |
| Access to the real system | `Transport` and `Host`. Tests replace `Transport` with fixtures. |
| Commands that run with administrator rights | `batch.rs`. The elevated process derives its own command list from typed operations. |
| What to load, show, review and run in the window | `Controller` in `pkgdeck-app` |
| Drawing and input | `crates/pkgdeck/src/ui/` |

## Cross-client impact

- A change in `pkgdeck-core` reaches both `pkd` and the app. Test both.
- Platform code sits behind `cfg(target_os)`. Linux does not compile the
  macOS code. A Linux pass says nothing about it.
- A version bump needs the same version as the newest release in
  `assets/io.github.astrovm.PkgDeck.metainfo.xml`.
  `scripts/tests/infrastructure.sh` checks it.
- The four package formats reach the host in different ways. See
  [package formats](../host-execution.md#package-formats) and
  [packages and releases](../distribution.md).

## Files not to edit by hand

| Path | Source of truth | How to update |
| --- | --- | --- |
| `vendor/accesskit_unix/` | Published `accesskit_unix` 0.22.1 plus one upstream fix in `src/atspi/bus.rs`. `[patch.crates-io]` in `Cargo.toml` selects it. | Follow [PATCH.md](../../vendor/accesskit_unix/PATCH.md). Keep the diff to upstream at that one fix. |
| `Formula/`, `Casks/` | Templates in `packaging/homebrew/` | The release job renders them with `scripts/homebrew-render.sh`. Edit the templates. |
| `crates/pkgdeck/tests/fixtures/scenes/*.txt` | Recorded by `ui::scene_tests` | See [GUI tests](../development.md#gui-tests). |
| `docs/screenshots/` | The GUI images are written by the `screenshots` example. The source of the `cli-*.png` images is unknown. | See [screenshots](../development.md#screenshots). |
| `.github/renovate.json` | Synced from outside the repository (PR #455). The source location is unknown. | Unknown. Ask the maintainer. |
| `Cargo.lock` | Cargo | Let Cargo or Renovate change it. |

`native/` is not vendored. `native/apt-query.cpp` and
`crates/pkgdeck/native/macos.m` are project code. Edit them as normal.

- `native/apt-query.cpp` is GPL-2.0-or-later. The rest is MIT. It is a
  separate executable so that `pkd` and `pkgdeck` stay portable. It only
  reads. `scripts/build-apt.sh` builds it with `-Werror`.
- `crates/pkgdeck-core/build.rs` builds it only on a native build with the
  `libapt-pkg` headers installed.

## Dependency policy

- CI job `Audit / Known vulnerabilities` scans `Cargo.lock` with OSV and
  [osv-scanner.toml](../../osv-scanner.toml). An advisory that is not listed
  fails the job.
- Each entry in `osv-scanner.toml` has an ID and a reason that says why the
  bug is not reached and what removes the entry. Remove an entry when its
  package is gone. A new entry needs the same evidence.
- Build, test and lint commands in `scripts/verify.sh` and CI pass
  `--locked`.
- Most dependencies use exact pins (`=x.y.z`). `flate2`, `roxmltree` and
  `yaml_serde` use ranges. Whether exact pins are a rule is unknown.
- [Renovate](../../.github/renovate.json) groups all updates and waits 3 days
  after a release.
- Pins repeat across files. The Rust version is in `rust-toolchain.toml`,
  two Containerfiles and the Flatpak manifest. `cargo-llvm-cov` is in four files, and
  `scripts/tests/infrastructure.sh` fails when they differ.
- GitHub Actions are pinned by commit SHA and container images by digest.
  Run `pinact run --verify` after a workflow edit.
- `scripts/check-no-python.sh` and `scripts/check-qt-free.sh` fail on a
  Python or Qt dependency.
