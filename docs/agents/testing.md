# Testing

[Development](../development.md) is the reference for commands, prerequisites,
Podman and CI. This page adds what a pass does and does not prove.

## Fast check and full check

| Check | Command | Covers |
| --- | --- | --- |
| Fast | `scripts/verify.sh fast --engine podman` | Format, repository scripts, the APT reader, then lint, tests and build of `pkgdeck-core` and `pkd` only |
| Workspace tests | `scripts/verify.sh full --only tests --engine podman` | Tests of the whole workspace |
| Full | `scripts/verify.sh full --engine podman` | Format, repository scripts, the APT reader, workspace lint, coverage, release build, workspace tests |
| Real package changes | `scripts/verify.sh containers --engine podman` | APT and Homebrew install and removal |

Neither check contains the other.

- The fast check does not test `pkgdeck-app`, `pkgdeck` or `pkgdeck-tools`.
  After a change to the window or its controller, run the workspace tests
  or [one test](../development.md#quick-start).
- The full check does not run `scripts/check-qt-free.sh`. Only the fast
  check does.

## Host or container

`--engine` defaults to `native`. Without `--engine podman` the stages run
on the host. With it, they run through
[scripts/container.sh](../../scripts/container.sh).

| Command | Where it must run | Reason |
| --- | --- | --- |
| `scripts/verify.sh fast`, `full` | Development container. The host works only with the [Linux prerequisites](../development.md#linux). | The checks build `native/apt-query.cpp`, which needs `libapt-pkg-dev`. |
| `scripts/verify.sh containers` | Lifecycle container, always. It needs rootless Podman. | It installs and removes real packages. `scripts/vm/guest.sh` refuses to start outside that container. |
| `scripts/mutants.sh` | `scripts/container.sh development --exec` for a local run | On the host it installs cargo-mutants from a Git revision into your Cargo home. |
| `scripts/tests/host-authorization.sh`, `macos-inventory.sh`, `macos-adoption.sh`, `macports-manager.sh`, `homebrew-cask.sh` | GitHub-hosted runners only | They change users, packages, sudoers or polkit. A guard exits 1 elsewhere. |
| `scripts/ci/appimage-catalog-test.sh` | GitHub Actions only | It changes the host as root. A guard exits 2. Do not set `ALLOW_HOST_CHANGES=1` on a machine you keep. |
| `scripts/tests/backends.sh`, `dev-manager.sh`, `snap-manager.sh` | CI runners only | No runner guard. They install real tools for the current user. `snap-manager.sh` also creates a test user with sudo. |

A local container run uses half the CPUs and memory by default. See
[Podman details](../development.md#podman-details).

## How to tell a skip from a pass

- `scripts/verify.sh` prints `PASS <stage>` for each stage that ran and
  stops at the first `FAIL`. A stage with no `PASS` line did not run. Logs
  are in `build/verification/latest`.
- Cargo prints `running N tests` for each test program. Read N.
  `running 0 tests` means a filter matched nothing or this platform does not
  build those tests.
- The lifecycle container prints `PKGDECK_CONTAINER_PASS` as its last line.
- `scripts/mutants.sh` exits 2 for a missed mutant and 3 for a timeout.
  `No Rust changes to mutate.` means that it tested nothing.
- A missing prerequisite is visible. `scripts/verify.sh` prints
  `Missing prerequisite: <tool>` and `scripts/container.sh` prints
  `Podman is required for --engine podman.` Both exit 1.

## Passes that do not exercise the behavior

| Trap | What it hides | What to do |
| --- | --- | --- |
| Bare `cargo test` | It runs only the default members, `pkgdeck-core` and `pkd`. | Pass `--workspace` or `-p`. |
| `--only` in full mode | Only the named stages run. | Check the `PASS` lines. |
| `cfg(target_os)` tests | `crates/pkgdeck/tests/smoke.rs` is Linux only. Many unit tests are macOS only. Linux reports them as absent, not as skipped. | For macOS code, wait for `Test / macOS` in CI. |
| `crates/pkgdeck/tests/macos_lifecycle.rs` | `#[ignore]`. On a Mac, Cargo prints `1 ignored` and passes. On Linux the program has 0 tests. No CI job passes `--ignored`. | On a Mac with Accessibility access, add `-- --ignored`. Without access the helper exits 77 and the test fails. |
| `scripts/tests/macos-gui.sh` | It exits 0 before the Cocoa startup check when IconServices does not answer. | Search the log for `::warning::IconServices did not answer`. |
| `PKGDECK_UPDATE_LAYOUT` is set | `ui::scene_tests` write the fixtures and return without a comparison. | Unset it for a real run. Review the fixture diff. |
| Tests that start themselves again | Some tests call their own program with `--exact <test name>` and a `PKGDECK_*` variable (36 call sites). After a rename the child runs 0 tests and exits 0. | Change the name string with the function. Assert on the child's output. |
| Local coverage summary | It is shown, not gated. | The 100% gate is `Coverage / Combined` in CI, for Linux and macOS together. |
| Mutation results | `Mutants` never blocks a merge. `diff` mode skips the baseline run. Linux jobs do not build macOS code. | Read the PR comment. Replay with `scripts/mutants.sh replay`. |
| Line-pinned exclusions in `.cargo/mutants.toml` | A pin goes stale when code above it moves. | `scripts/check-mutant-exclusions.sh` fails on a stale pin. |
| `cfg(all(test, ...))` | cargo-mutants mutates that code as app code. | Use plain `#[cfg(test)]`. `scripts/tests/infrastructure.sh` rejects the other form. |
| Docs-only PR | A PR that changes only `docs/` or `*.md` files skips every test and package job. `CI / Required` still passes. | Expected for docs. Do not put a code change in such a PR and trust the green check. |
| Green run on `main` | When the merged tree matches a tested PR, `main` only builds to save caches. Test steps are skipped. | Tests ran only if the log has `Running the full test suite on main.` |
| CI matrix gaps | macOS backend lifecycle tests run on PRs on Apple silicon only. Pacman and AUR tests need x86_64. | Read the job list, not only the summary. |

`continue-on-error` is set only on six artifact upload steps in
[ci.yml](../../.github/workflows/ci.yml). No test step uses it.

## Retries

Retries wrap downloads and service calls. They do not wrap assertions.

| Place | What is retried |
| --- | --- |
| `scripts/ci/appimage-catalog-test.sh` | wget downloads of the catalog's test files, up to 10 tries on a refused connection, 429, 500, 502, 503 or 504. A 404 fails at once. |
| `scripts/tests/backends.sh` | Every curl call on GitHub Actions, through a `.curlrc` file |
| `scripts/tests/pull-image.sh` | Container image pulls, 3 tries |
| `scripts/ci/snap-store-retry.sh` | Snap Store calls |

A job that passed after a retry did run its test. The catalog test still
fails on a failed test, a missing screenshot or a warning that is not in
its `known` list. A search of the Rust test files found no retried
assertion.

## Fixtures

- Engine tests use `pkgdeck_core::fake::Fake`. Backend tests replace
  `Transport`. Window tests use `Controller::synthetic`. None of them reach
  the real package managers.
- Write a test executable with `pkgdeck_core::test_support::write_executable`.
  A direct write can fail with "Text file busy" when another test forks.
- Commands that run at the same time have no fixed order. Assert the set of
  calls, not the sequence.
- For test names, see [contributor checks](../development.md#contributor-checks).

## Device-only scenarios

CI does not cover these. See
[host access testing](../host-execution.md#testing) and the
[platform audit](../platform-test-audit.md#remaining-validation-boundaries).

- Native password prompts and cancellation on a real desktop.
- The installed Flatpak bridge and FUSE-mounted AppImages on a real desktop.
- The macOS menu bar lifecycle test, which needs a graphical session with
  Accessibility access.

## Status of each command

No command on this page was run for this guide, except the usage text.

| Command | Status |
| --- | --- |
| `scripts/verify.sh --help` | Executed. It printed the usage line and exited 0. |
| `scripts/verify.sh fast`, `full`, `containers`, with `--only` and `--engine` | Inspected in `scripts/verify.sh` |
| `scripts/container.sh development --exec`, `lifecycle` | Inspected in `scripts/container.sh` |
| `scripts/mutants.sh diff`, `replay` and its exit codes | Inspected in `scripts/mutants.sh` |
| `scripts/check-mutant-exclusions.sh`, `scripts/tests/infrastructure.sh` | Inspected |
| Guards in the scripts under `scripts/tests/` and `scripts/ci/` | Inspected |
| CI jobs, skips and `continue-on-error` | Inspected in `.github/workflows/ci.yml` and `.github/workflows/mutants.yml` |
| `cargo test ... -- --ignored` for the macOS lifecycle test | Inspected. Not run on a Mac. |
