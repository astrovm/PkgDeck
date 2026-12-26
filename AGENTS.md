# PkgDeck

## Changing package operations

- Use [`PackageId`](docs/shared-engine.md#package-identity) for identity. If a
  relevant source fails, return `Incomplete` even when another source has a
  match. Picking the remaining match could change the wrong package.
- Stop if a [reviewed APT plan](docs/shared-engine.md#apt-plans) changes.
  Once a write starts, [cancellation](docs/host-execution.md#locks-cancelling-and-failures)
  must wait for its outcome. Never automatically retry or roll back a write.
- Keep real package changes off the development host. Use the
  [lifecycle containers](docs/development.md#quick-start) or
  [disposable runners](docs/development.md#ci).

## Checking a change

- At the repository root, bare `cargo test` covers [only the core and CLI](Cargo.toml).
  For the app, use the [workspace test command](docs/development.md#quick-start)
  or target the affected crate.
- Unset `PKGDECK_UPDATE_LAYOUT` before checking [GUI layouts](docs/development.md#gui-tests).
  Even `0` makes the [scene tests](crates/pkgdeck/src/ui/scene_tests.rs)
  overwrite the expected output and return before comparing it.
- When renaming a test that launches itself with `--exact`, update the child
  filter and confirm the child ran the test. Zero matches can exit successfully.
- Create executable fixtures with [`write_executable`](crates/pkgdeck-core/src/test_support.rs).
  Concurrent forks can otherwise keep the file open for writing and cause
  intermittent “Text file busy” failures.
- On macOS, an [IconServices timeout](scripts/tests/macos-iconservices.sh)
  skips the Cocoa startup check. The [menu bar lifecycle test](crates/pkgdeck/tests/macos_lifecycle.rs)
  separately requires `--ignored`, a graphical session and Accessibility access.

Keep the **Missed mutants** issue title intact. The [weekly report](scripts/mutants-post.sh)
searches by title and can open a duplicate if it loses the original.
