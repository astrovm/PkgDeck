# PkgDeck support expansion report

**2026-09-26 to 2026-09-28.** PkgDeck went from 25 registered sources at
`67b85b4` to 47 at `7556923` ([PR #133](https://github.com/astrovm/PkgDeck/pull/133)).
The first review assessed code and product fit. The team rechecked vendor
documentation on September 27 and tested selected changes on Linux and macOS.

The decisions and limits below apply to those revisions. See the
[CLI guide](cli.md) for current support and the [platform test audit](platform-test-audit.md)
for the scope of the original tests.

## Scope and priorities

The starting registry covered four Linux system managers, five app sources
(including Homebrew formulae and casks), nine developer package managers,
Docker and Podman images, firmware, and four standalone AI tools.

The first priorities were Linux casks and global developer tools through
mise. Volta was no longer maintained and recommended mise. For AI tools,
the review favored existing package managers. These priorities reflected
engineering judgment. The review did not measure demand.

Three rules guided the work.

1. Cover system and user installations. Keep project manifests, lockfiles
   and pins outside the inventory. Preserve each environment's scope.
2. Use exact installation paths and manager records to establish ownership.
   Grouping copies for display gives no permission to change them.
3. Keep missing evidence visible. An unknown version or owner cannot prove
   that an app is current or safe to replace.

## What changed by September 28

P0 was the highest priority and P3 the lowest.

| Priority | Source | Scope at the end of the review |
| --- | --- | --- |
| P0 | [Mac apps](#validation-on-a-mac) | Read-only inventory, exact Homebrew ownership and cask suggestions |
| P0 | [Linux casks](#linux-casks) | Homebrew 6 or later, platform filtering and AppImage ownership |
| P0 | [mise](https://mise.jdx.dev/cli/upgrade.html) | Registry search and global tools only. Upgrades kept version constraints. Removal pruned unused versions. |
| P0 | [AI catalog](#ai-command-line-tools) | 13 products with exact npm or PyPI package IDs |
| P1 | Standalone AI tools | Six more official installers supported for discovery and updates |
| P1 | [Homebrew adoption](#moving-standalone-mac-apps-to-homebrew) | Three app families with identity checks and recovery |
| P1 | [Mac App Store](https://github.com/mas-cli/mas) | mas 7 or later. Catalog checks downloaded no apps. Updates required a terminal for authentication and a version check afterward. |
| P1 | [Conda](https://docs.conda.io/projects/conda/en/stable/commands/update.html), mamba, micromamba | Requested packages in base and named environments. PkgDeck previewed the dependency plan and verified each update. |
| P1 | [pixi](https://pixi.prefix.dev/latest/reference/cli/pixi/global/update/) | Install, update and remove global environments within manifest constraints |
| P2 | [Rustup](https://rust-lang.github.io/rustup/basics.html) | Toolchain updates left rustup itself and pinned versions unchanged. PkgDeck blocked removal of the default toolchain. |
| P2 | [MacPorts](https://guide.macports.org/#using.port), [apk](https://wiki.alpinelinux.org/wiki/Apk), [XBPS](https://docs.voidlinux.org/xbps/index.html) | Search, list, install, remove, upgrade and refresh. Writes used fixed system paths. MacPorts listed active ports and kept variants. |
| P2 | [Nix](https://nix.dev/manual/nix/2.34/command-ref/new-cli/nix3-profile-list.html) | Version 3 user profile only. Exact `nixpkgs#NAME` installs and explicit flake upgrades. Update status stayed unknown. PkgDeck refused upgrades for store paths. |
| P2 | [System images](https://github.com/coreos/rpm-ostree/blob/main/docs/administrator-handbook.md) | One `system` row used bootc first, then rpm-ostree. Updates staged a deployment without restarting. |
| P2 | [AUR](https://wiki.archlinux.org/title/AUR_helpers) | Compared `pacman -Qm` results with AUR versions using `vercmp`. Updates linked to PKGBUILD history before running paru or, if absent, yay. |
| P3 | Go and .NET | Go binaries with build metadata in `GOBIN` or `GOPATH/bin`. Global .NET tools used the user's NuGet feeds. |
| P3 | Toolbx and Distrobox | Each container had one owner. PkgDeck listed and updated existing containers only. |

Two exceptions affected update checks. Rustup 1.28.2 reported updates with
exit code 0, so PkgDeck accepted both 0 and 100. Unsynced Pacman databases
made every package look foreign. PkgDeck reported an error in that case
and otherwise kept AUR entries out of Pacman's list.

The review deferred Windows support, other runtime managers and tools with
no reliable global inventory.

The [source registry](../crates/pkgdeck-core/src/backends/mod.rs),
[inspection code](../crates/pkgdeck-core/src/inspection.rs) and
[shared engine](shared-engine.md) show how PkgDeck identifies installations.

## Validation on a Mac

[PR #114](https://github.com/astrovm/PkgDeck/pull/114) added `macos-apps` as
source 26. It scanned `/Applications` and `~/Applications` without launching
apps. A bundle ID could suggest a cask. Only evidence from the active Homebrew
prefix could establish ownership of that exact copy.

On September 27, `pkd --from macos-apps list` read 42 bundles in
`/Applications` in about 2 seconds on an Apple silicon Mac running macOS 26.6
and Homebrew 7.0.6. It matched 29 casks through app links, even when names
differed. The first scan reported six unmatched apps.
[PR #118](https://github.com/astrovm/PkgDeck/pull/118) extended
matching to receipts and renamed casks.

| Case | Evidence and result |
| --- | --- |
| Tailscale and Google Drive, including Docs, Sheets and Slides | The installed cask named the package receipt and `pkgutil` listed the bundle. A vendor receipt alone was insufficient. |
| VNC Viewer | Homebrew listed the old token for `realvnc-connect-viewer`. The old Caskroom link still pointed to the bundle. |
| LibreOffice and qBittorrent | Missing version folders left both apps out of `brew info --installed`. Ownership stayed unknown. |
| Second copy in the user's folder | Only the exact linked copy belonged to Homebrew. |
| Missing or invalid `Info.plist` | The app stayed visible with an unknown version. |
| Unreadable folder | The GUI named the skipped folder and kept the other results. |

### Scan times

| Date and sample | Observed time |
| --- | --- |
| September 27, 46 bundles including fixtures | 1.9 s first run, 1.3 s warm. Homebrew took 0.7 s of the warm scan. Receipt matching added about 0.2 s. |
| September 28, 43 apps, 53 minutes after restart | About 3.5 s total. A separate `brew info --installed` call took 3.8 s. No cold boot measurement. |

The September 28 release build used parallel detection. The measured ranges
overlapped. This comparison covered 45 sources, before Toolbx and Distrobox
brought the registry to 47.

| Command | 29 sources | 45 sources |
| --- | --- | --- |
| `pkd sources` | 1.7 to 2.6 s | 1.8 to 2.3 s |
| `pkd list` | 3.4 to 3.6 s | 3.1 to 4.1 s |

## Moving standalone Mac apps to Homebrew

The original inventory could only suggest casks. [PR #126](https://github.com/astrovm/PkgDeck/pull/126)
added adoption for VS Code and Firefox stable. [PR #132](https://github.com/astrovm/PkgDeck/pull/132)
added Obsidian. Installing the matching cask could transfer management of
an existing copy in `/Applications` to Homebrew.

The [Homebrew manual](https://docs.brew.sh/Manpage) described adoption of
identical files. [Homebrew 7.0.6](https://github.com/Homebrew/brew/blob/7.0.6/Library/Homebrew/cask/artifact/moved.rb)
skipped equality checks for self-updating casks, including all three.
A later [installer failure](https://github.com/Homebrew/brew/blob/7.0.6/Library/Homebrew/cask/installer.rb)
could delete the adopted app during rollback.

1. PkgDeck checked the publisher signature, stable bundle ID, absence of an
   App Store receipt, native architecture and every cask destination. It
   refused copies older than the cask and conflicting launchers.
2. It kept an APFS clone while running `brew install --cask --adopt TOKEN`.
   It then verified the bundle identity and Homebrew record. If rollback
   removed the bundle, PkgDeck tried to restore it. A failed restore left
   the backup in place and reported its path.
3. Once Homebrew managed the app, removing the cask also removed the app.
   The vendor's own updater could still run.

The [Mac test](../scripts/tests/macos-adoption.sh) used real Homebrew with
a disposable cask. It checked refusal of an unsigned copy and a conflicting
launcher, adoption in place, ownership and removal. A forced failure after
adoption tested restoration of the executable, permissions and extended
attributes. This fixture did not validate every signed vendor release.

## Linux casks

On September 27, 2,873 of 7,764 casks supported Linux. Of those, 2,592
were fonts, 214 were AppImages and 67 were binaries.
[Homebrew 6.0](https://brew.sh/2026/06/11/homebrew-6.0.0/) added AppImage
artifacts and Linux variations. The [7.0.6 cookbook](https://github.com/Homebrew/brew/blob/7.0.6/docs/Cask-Cookbook.md)
documented both.

PR #118 used `brew info --json=v2 --cask` to exclude Mac-only search results
while retaining installed casks. The AppImage source skipped files linked
from an installed cask's version folder. This prevented two managers from
offering to update or remove the same file.

A Linux arm64 container exercised search, details, installation, removal and
ownership with Obsidian and `1password-cli`. On both Linux architectures,
the CLI and GUI suites used a local cask to test the full lifecycle,
including updates.

## AI command-line tools

The [catalog](../crates/pkgdeck-core/src/backends/ai_catalog.rs) mapped
product names and aliases to exact packages. The selected manager handled
installation. A search result alone gave no evidence of a successful install.
Search also gained registry queries for npm, crates.io, RubyGems and Packagist.

| Route | September decision |
| --- | --- |
| npm | Claude Code, Codex CLI, GitHub Copilot CLI, Grok Build, OpenCode, Amp, Factory Droid, Qwen Code, Crush and Kilo CLI |
| PyPI | Kimi Code, Mistral Vibe and Aider |
| Homebrew | Homebrew's own search found casks such as `copilot-cli`. The `amp`, `goose` and `grok` formulae were unrelated products. |
| [Standalone installers](../crates/pkgdeck-core/src/backends/standalone.rs) | Antigravity, Cursor, Copilot, Kiro, Amp and Factory Droid joined Codex, Claude Code, Grok and OpenCode. These adapters only discovered and updated official installs. |

[Cursor](https://cursor.com/docs/cli/installation) and [Grok](https://docs.x.ai/build/overview)
could both provide `agent`. PkgDeck required Cursor's command to resolve
inside `~/.local/share/cursor-agent/versions/`.

[Antigravity CLI](https://antigravity.google/docs/cli/install/) (`agy`, cask
`antigravity-cli`) replaced [Gemini CLI for consumers](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/).
[Kiro](https://kiro.dev/docs/reference/cli-commands/) replaced Amazon Q
Developer CLI. [Copilot CLI](https://docs.github.com/en/copilot/how-tos/set-up/install-copilot-cli)
replaced the old `gh copilot` extension. The catalog excluded Cline after
the compromised 2.3.0 release because it offered unreviewed `latest` installs.

## Open work at the review cutoff

1. Test custom app directories, multiple Homebrew prefixes and real signed
   app variants. Check for changes between preview and execution.
2. Design and test recovery for replacement and CLI migration separately.
   Failed adoption must never trigger forced replacement or delete user data.
3. Keep [Ollama's Linux service](https://docs.ollama.com/linux), desktop
   app and downloaded models separate when planning migration.
4. Verify GUI builds on Alpine and Void.
5. Explain blocked third-party casks when Homebrew requires
   [tap trust](https://docs.brew.sh/Tap-Trust).
