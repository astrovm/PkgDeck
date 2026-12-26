# PkgDeck agent guide

PkgDeck searches, installs, updates and cleans up software with the host's
package managers. One Rust engine serves the GPUI app and the `pkd` CLI.
[README.md](README.md) links the user and contributor docs.

## Constraints

- Verify with `scripts/verify.sh`. Bare `cargo test` skips the app crates.
- Tests must not change the host. Real package changes run only in the Podman
  lifecycle container or on disposable CI runners.
- Never retry or roll back a package manager write. Never identify a package
  by its display name.
- Pass `--locked` to Cargo. Accept an advisory only in `osv-scanner.toml`,
  with a reason.
- Do not edit `vendor/accesskit_unix` by hand. `native/apt-query.cpp` is
  project code under GPL-2.0-or-later and stays a separate executable.
- Add no Python and no Qt.
- `main` accepts squash merges only, after `CI / Required` passes.

## Routes

| Need | Read |
| --- | --- |
| Terms | [GLOSSARY.md](GLOSSARY.md) |
| Rules the code must keep | [docs/agents/domain.md](docs/agents/domain.md) |
| Crates, vendored code, dependencies | [docs/agents/architecture.md](docs/agents/architecture.md) |
| Checks and skipped-test traps | [docs/agents/testing.md](docs/agents/testing.md) |
| Issues, PRs and labels | [docs/agents/issue-tracker.md](docs/agents/issue-tracker.md) |
