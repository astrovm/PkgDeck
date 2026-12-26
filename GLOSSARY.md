# Glossary

Canonical terms for PkgDeck. Each row names the code item that defines the
term. A short file name such as `package.rs` is in `crates/pkgdeck-core/src/`.
`settings.rs` and `ui/` are in `crates/pkgdeck/src/`.

## Packages and sources

| Term | Meaning | Do not confuse with |
| --- | --- | --- |
| Source | One package manager or cleanup provider with a fixed ID, such as `apt` or `homebrew-cask`. The UI and `pkd --from` say "source". The code says backend (`Backend` in `crates/pkgdeck-core/src/engine.rs`). | A repository. Turning a source off does not turn a repository off. Homebrew is two sources: `homebrew` and `homebrew-cask`. |
| Repository, remote | A package list inside one source, such as an APT list or a Flatpak remote (`repositories.rs`, `PackageId.remote`). | Source. |
| Package identity | `PackageId`: backend, native name, architecture, scope, optional remote and reference. | Display name. Two packages can share a display name. |
| Scope | Where a package is installed: `system`, one user ID or an environment path (`Scope` in `package.rs`). | The set of sources in a query. That is `--from`. |
| Runtime | How PkgDeck itself is packaged: native, AppImage, Flatpak or Snap (`Runtime` in `host.rs`). [Host access](docs/host-execution.md#package-formats) calls it "package format". | The `appimage`, `flatpak` and `snap` sources that PkgDeck manages. |
| Inventory-only source | A source PkgDeck lists but never installs or upgrades. Only `macos-apps` (`inventory_only`). | A never-installs source, such as `fwupd` or `mas`. PkgDeck updates those (`never_installs`). |
| Standalone tool | A CLI installed by its own upstream installer, such as `codex` (`StandaloneTool`). | A package from a development manager such as `npm`. |
| Adopt | Let Homebrew manage an app the user installed (`backends/adopt.rs`). | Install. The app stays in place. |

## Actions

| Term | Meaning | Do not confuse with |
| --- | --- | --- |
| Refresh | Update a source's lists. It never changes packages (`Operation::Refresh`, `pkd refresh`). | `apt update` is a refresh. `pkd update` is not. |
| Upgrade | Install updates that are already known (`Operation::Upgrade`, `Operation::UpgradeAll`, `pkd upgrade`). | Refresh. Stale lists can hide updates. |
| Update | Refresh, then upgrade (`pkd update`, **Update all**). | Upgrade alone. |
| Plan | A dry-run result that the user reviews before a write (`TransactionPlan`, `AptUpgradePlan`). | Approval. A changed plan needs a new review. |
| Batch | One confirmed set of changes with one authorization (`batch.rs`). | A transaction. One batch can hold several. |
| Lane | Managers that share no lock run side by side, each in one lane (`lane` in `batch.rs`). | Thread per package. Order holds inside a lane. |
| Cleanup task | A backend plus a fixed key that maps to a reviewed command (`CleanupId`). | A path to delete. |

## Waiting

| Term | Meaning | Do not confuse with |
| --- | --- | --- |
| Wait for new releases | A minimum age before a new version is offered (`release_wait.rs`, `pkd release-wait`). | Hold. |
| Hold | Automatic updates wait on battery, on a metered connection or during a build (`hold.rs`). | A package manager hold, lock, mask or pin. PkgDeck only respects those. |
| Automatic updates | Updates with nobody watching (`unattended.rs`). **Skip the password** saves a narrow approval for them. | Manual changes. Those still need authorization. |

## Helper programs

| Term | Meaning | Do not confuse with |
| --- | --- | --- |
| Host runner | `pkgdeck-host-runner`. It runs the approved commands of one batch with administrator rights. Docs also say "the helper". | APT reader. |
| APT reader | `pkgdeck-apt-query`, built from `native/apt-query.cpp`. It reads APT metadata without privileges. Docs also say "APT helper". | Host runner. The APT reader never writes. |
| xtask | `cargo xtask`, an alias for `pkgdeck-tools`. It drives GUI acceptance runs. | A build step. |

## Appearance

The names in **Settings** → **Appearance** differ from the names in
`crates/pkgdeck/src/settings.rs`.

| UI name | Code name |
| --- | --- |
| **Theme** (System, Light, Dark) | `Appearance` |
| **Palette** | `DarkTheme`, `LightTheme` |
| **Style** | `Style` |
| Windows 98 | `Style::Retro` |
| Windows XP | `Style::Luna` |
| Windows 7 | `Style::Glass`, frame in `ui/aero.rs` |
| Windows 11 | `Style::Fluent` |
| Mac OS X Tiger | `Style::Aqua`, buttons in `ui/gel.rs` |
| macOS 27 | `Style::Liquid` |
| KDE Plasma 6 | `Style::Breeze` |
| GNOME 51 | `Style::Adwaita` |

## Testing

| Term | Meaning | Do not confuse with |
| --- | --- | --- |
| Fake | An in-memory backend for engine tests (`pkgdeck_core::fake::Fake`). | Transport fixture. |
| Transport | The seam between a backend's parsing and the real system (`Transport` in `backends/mod.rs`). `NativeTransport` is the real one. | Fake. A transport fixture tests one real backend. |
| Synthetic controller | A controller that never reaches the system (`Controller::synthetic`). | `Controller::new`, which reads the real machine. |
| Missed mutant | A code change from cargo-mutants that no test noticed. | A failed test. |
| Tested tree | The Git tree hash that a passing PR run recorded. `main` and tags reuse it and skip tests. | A tested commit SHA. A squash merge has a new SHA. Its tree matches only if the PR ran on current `main`. |
