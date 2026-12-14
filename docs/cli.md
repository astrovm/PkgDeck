# Command line (`pkd`)

[Commands](#quick-reference) · [Options and sources](#global-options) ·
[Updates](#updating) · [Cleanup](#cleaning-up) · [JSON](#json-output) · [Exit codes](#exit-codes)

Run `pkd` for help or `pkd COMMAND --help` for command options.
The [desktop app](gui.md) uses the same engine.
In Flatpak, replace `pkd` with `flatpak run --command=pkd io.github.astrovm.PkgDeck`.

## Quickstart

Find a package in APT, check its details and review the install plan.

```sh
pkd sources
pkd search ripgrep --from apt
pkd info ripgrep --from apt
pkd install ripgrep --from apt
pkd list --from apt
```

![pkd search ripgrep --from apt showing three matching packages](screenshots/cli-search.png)

### Quick reference

| To | Run |
| --- | --- |
| Check for updates without installing | `pkd refresh` |
| Install known updates | `pkd upgrade` |
| Check and install in one step | `pkd update` |
| Update one package | `pkd update ripgrep --from apt` |
| Remove it | `pkd remove ripgrep --from apt` |
| Preview cleanup | `pkd clean` |
| Check access to package managers | `pkd doctor` |
| List installed packages for a script | `pkd list --json` |

See [permissions](#confirmation-and-passwords) and [standalone tools](#standalone-cli-tools).

## Global options

| Option | Effect |
| --- | --- |
| `--from SOURCE` | Limit sources. Repeat to combine them. |
| `--arch ARCH` | Select an architecture, such as APT `amd64` or `i386`. |
| `--scope user`, `--scope system` | Select an installation or repository scope. |
| `--yes`, `-y` | Approve changes without asking. |
| `--auth sudo`, `--auth polkit` | Request admin rights through sudo (default) or the desktop prompt. |
| `--json` | Print machine-readable results. |
| `--help`, `-h` | Show help. |
| `--version`, `-V` | Show the version. |

By default, `pkd` uses all available sources and reports failures.
`pkd sources` lists capabilities and reasons for unavailability.

| Source type | IDs for `--from` |
| --- | --- |
| System | `apt`, `dnf`, `pacman`, `aur`, `zypper`, `apk`, `xbps`, `system-image`, `fwupd` |
| Apps | `flatpak`, `snap`, `appimage`, `homebrew`, `homebrew-cask`, `macos-apps`, `macos-updates`, `mas`, `macports` |
| Containers | `docker`, `podman`, `toolbox`, `distrobox` |
| Development | `cargo`, `rustup`, `go`, `dotnet`, `npm`, `pnpm`, `bun`, `pip`, `pipx`, `uv`, `mise`, `pixi`, `conda`, `nix`, `composer`, `gem`, `oh-my-zsh` |
| Standalone | `codex`, `claude`, `grok`, `opencode`, `cursor`, `copilot`, `kiro`, `antigravity`, `amp`, `droid`, `solana`, `anchor`, `foundry`, `cua`, `cua-driver` |
| Cleanup | `dev-caches`, `projects`, `steam`, `system-files` |

![pkd sources listing available and unavailable package managers](screenshots/cli-sources.png)

## Choosing packages

### Searching

`pkd search QUERY` ignores case. Exact names rank first, then prefixes,
other name matches and descriptions. Use the exact name for `info`,
`install`, `remove`, `upgrade` and `update`. Resolve ambiguity or a failed
lookup with `--from`. For two Flatpak copies, specify the scope.
The CLI needs the repository configured in that scope.

```sh
pkd --from flatpak --scope system install org.videolan.VLC
```

![pkd info showing ripgrep from APT](screenshots/cli-info.png)

### Registry names

**Verify registry names.** npm has an unrelated `ripgrep` package.
npm, pnpm, Bun, Cargo, RubyGems, Composer, pip, pipx and uv confirm only
installed names during exact lookup. A confirmed match wins. Otherwise
`install` tries a sole offer or suggests sources to select with `--from`.

Registry search needs a connection. Cargo, RubyGems and Composer search
their registries. pnpm and Bun use npm if available. Offline and for
PyPI, search covers installed packages. Some AI tools also have explicit
matches, such as `copilot` → `@github/copilot` and `aider` → `aider-chat`.

npm and pnpm use the default Node from fnm, Volta or nvm. If pnpm 11+
is unavailable, run `pnpm setup` and check its bin folder is on `PATH`.

### Development tools

| Source | Scope and limits |
| --- | --- |
| mise | Global tools only (`mise use --global`). Search includes aliases. Installs use `latest`. Upgrades follow global constraints. Removal deletes unused versions. Project `mise.toml` and `.tool-versions` stay untouched. |
| pixi | Each exact conda-forge install creates a `pixi global` environment. Upgrades follow its manifest. Removal deletes that environment. Project workspaces stay untouched. |
| conda | Uses conda, mamba or micromamba in that order. Lists requested packages in base and named `envs` environments. Upgrades simulate first. Removal keeps environments. Install directly with the manager. |
| rustup | Install uses the minimal profile. Updates stay within `stable`, `beta` or `nightly`. Pins never update. Toolchains use `--no-self-update`. Only the rustup row runs `rustup self update`. Switch defaults with `rustup default` before removal. |
| Nix | User `nix profile` v3 only. Search and install target `nixpkgs#NAME`. Versions are informational. Use `pkd upgrade NAME --from nix` for flake entries. Bulk upgrades skip Nix. Store paths cannot upgrade. |

## Confirmation and passwords

Run as your normal user. PkgDeck refuses changes as root. Review the plan
before approval. Commands that change packages accept several names.
PkgDeck resolves names and checks support first. Different sources can
run in parallel. **Successful changes stay if another fails.**

With `--json` or redirected input or output, pass **`--yes`** for `install`,
`remove`, `upgrade`, `update`, repository changes and cleanup tasks.
Otherwise `pkd` exits with 2 before starting.

Approval does not grant admin rights. PkgDeck never reads your password.
For protected operations, sudo prompts in an interactive terminal unless
already authenticated. Scripts and `--json` need a cached sudo login or
password-free rule. Use `--auth polkit` for a desktop prompt. The app
always uses system prompts.

### Cancelling

**Ctrl+C** cancels reads and pending changes. Active changes finish first
(`cancellation_deferred`). Check each result.

### APT

Installs and named upgrades cannot remove other packages. A full upgrade
simulates and rechecks all installs, upgrades and removals. Review removals
before adding **`--allow-removals`** to `upgrade` or `update`. `--yes` alone
cannot approve these removals. PkgDeck rejects downgrades.
`pkd remove` uses normal APT removal.

## Updating

`pkd refresh` needs no confirmation but may need admin rights. It refreshes
indexes once per source, scans macOS updates and runs `git fetch` for Oh My Zsh.
Managers like npm and Cargo check when listing packages.

`pkd upgrade [NAME...]` uses existing update information. Stale lists can
miss releases. Without names, it installs all known eligible updates.
Narrow with `--from`, `--arch` or `--scope`. PkgDeck respects manager holds,
locks, masks and pins. APT candidates omitted from its plan appear separately
as `kept_back` in JSON. Even named upgrades cannot install them.

`pkd update [NAME...]` refreshes first and asks once before upgrading.
If a refresh fails, `pkd update` stops before installation. With names,
it stops only if a named package needs the failed source.

### Waiting for new releases

**Wait for new releases** defaults to off in both interfaces.
Set 1 hour to 365 days (`12h`, `3d`, `2w`). Bare numbers mean days.

```sh
pkd release-wait                     # show settings
pkd release-wait 3d                  # enable
pkd release-wait --skip claude       # exempt a source
pkd release-wait --no-skip claude    # restore its wait
pkd release-wait off                 # pause
pkd release-wait on                  # restore the duration
```

`refresh` separates waiting releases. Bulk and automatic updates skip them
and update other packages from that source individually.

| Sources | How the wait works |
| --- | --- |
| npm 11.10+, pnpm 10.16+, pip 26.0+, uv 0.13+, mise 2026.11+ | Managers enforce age limits even for dependencies and named upgrades. |
| APT, DNF, Pacman, Zypper, apk, XBPS, MacPorts, firmware, system images, macOS updates, App Store, Toolbx, Distrobox | Never wait, to avoid delaying security fixes. |
| Other sources | Each version waits from first detection. Frequent releases can restart the wait indefinitely. `pkd upgrade NAME` bypasses this timer. |
| Bun and pipx | Also enforce age at install, including dependencies. A named upgrade may install an older eligible release. |

## Cleaning up

```sh
pkd clean                     # preview tasks and total, largest first
pkd clean apt:autoremove      # run one or more keys
pkd clean --all               # run all except data tasks
```

Use `pkd clean --json` for individual previews.
PkgDeck rechecks tasks before execution. Retry skipped tasks after builds finish.

**`--all` includes stopped containers and finished worktrees.** Unused volumes,
unclaimed Steam game folders and app data require explicit keys. Previews
include removed apps' data. For installed apps, check **Data** in `pkd info`, then use
`pkd clean flatpak:data:org.example.App` or `pkd clean snap:data:firefox`.
Both installed and removed apps' data goes to Trash.

| Source | Other tasks |
| --- | --- |
| APT, Homebrew | Unused dependencies and downloads. APT clears its entire cache. |
| Snap, `system-files` | Old snap versions, Linux logs over a week old, crash dumps and reports. As with APT, previews need no password. |
| Docker, Podman | Unused or untagged images, stopped containers and Docker Buildx cache. |
| npm, pip, uv, rustup | Downloads and unused pinned Rust toolchains. pip needs a virtual environment. |
| `dev-caches` | Cargo, Go, Gradle, Maven, Yarn, Bun, sccache, Linux thumbnails, CocoaPods, Xcode, old Hugging Face models, unused Android images and broken emulators. |
| `projects` | Old build folders and finished Git worktrees. Branches stay. |

No exact preview is available for pnpm, Podman build cache or unused Flatpak
runtimes, so cleanup excludes them.

**Settings** → **Clean** uses `~/.config/pkgdeck/clean.json` or
`$XDG_CONFIG_HOME/pkgdeck/clean.json`. Projects default to your home folder
and one week. On macOS, add Desktop, Documents or Downloads explicitly.
Scans exclude app bundles.

**Worktrees with uncommitted files** sets `worktree_protection`.

| Value | Files cleanup can delete |
| --- | --- |
| `any_local_files` (default) | None. Even ignored files block removal. |
| `uncommitted_changes` | Ignored files, including `.env` |
| `edited_tracked_files` | Ignored and untracked files |

Locked worktrees, tracked edits and submodules with unpushed commits or
stashes always block removal.

## Inspecting your system

`pkd inspect git` checks a command or path without running it. It follows
`PATH` order, reports alternatives and symlinks, and checks ownership records
and install folders (APT, RPM, Pacman, Homebrew, Cargo, pipx, uv and mise).
It distinguishes unclaimed files from owners missing in the installed list.
`--json` includes full package IDs.

`pkd audit` groups duplicates by AppStream ID or homepage, without comparing
versions across managers. It lists only leftovers recorded by dpkg and
never scans your home folder. Filter with `--from` and `--scope`.

## Exporting your software list

```sh
pkd inventory export software.json
pkd --from apt inventory export apt.json bash
pkd inventory preview software.json
```

Export never overwrites files. Its versioned JSON includes package names,
sources, architectures and scopes (8 MiB, 20,000 packages maximum).
It omits passwords, scripts, user IDs and environment paths. Package names
can include app paths. Versions are informational. Preview reports installed,
installable, unavailable, unsupported or ambiguous entries without changes.
You cannot install from an inventory.

## Repositories

```sh
pkd repos
pkd repos list --from flatpak --scope system
pkd repos add example https://example.org/example.flatpakrepo --from flatpak
pkd repos priority example 10 --from flatpak
pkd repos disable example --from flatpak
pkd repos enable lvfs --from fwupd
pkd repos remove example --from flatpak
pkd repos edit --from apt
```

Changes require one `--from`. Flatpak defaults to user scope, accepts HTTPS
`.flatpakrepo` URLs and prefers higher priorities (0 to 9999). Removing a
repository keeps its apps. Signature checks stay enabled. Flatpak and
firmware support enable and disable. APT opens **Software Sources**.

## Docker and Podman

```sh
pkd install registry.example/team/image:tag --from docker
pkd upgrade IMAGE_ID --from docker
pkd remove IMAGE_ID --from docker
```

Select one container source for registry results. Docker images are system-wide.
Podman images belong to your user. Upgrades pull the tag again. Update status requires
a registry check. Image removal leaves volumes and in-use images intact.

## Toolbx and Distrobox containers

`pkd list --from toolbox` shows images and running state. Each container
appears under its creator. Distrobox details include host exports.
Update status is unknown, so name the container to update its packages.

```sh
pkd upgrade fedora-toolbox-43 --from toolbox
pkd remove old-box --from distrobox
```

`distrobox upgrade` or the guest manager via `toolbox run` can start stopped
containers. Toolbx supports dnf, apt, pacman, zypper, apk and XBPS.
If sudo asks for a password, run `toolbox enter` and update inside.

**Removal runs `toolbox rm --force` or `distrobox rm --force`**, even while
running. Container contents and Distrobox exports are lost. Shared home files
stay. Creation is unsupported.

## Firmware

With `fwupdmgr`, `pkd upgrade` includes firmware. For one device, use its ID
from `pkd list --from fwupd --json`. Check power, restart and shutdown
requirements before confirming.
PkgDeck never forces updates, downgrades firmware or restarts your computer.

## Image-based Linux systems

`pkd info system --from system-image` reads `bootc status`, then
`rpm-ostree status` as fallback. It shows running, pending and rollback
deployments. `pkd upgrade --from system-image` runs `bootc upgrade` or
`rpm-ostree upgrade` unless a restart is pending. Restart to apply changes.
Layered packages reflect the next boot and upgrade with the OS.
`pkd remove htop --from system-image` stages
`rpm-ostree uninstall`. The system itself cannot be removed.

## Arch User Repository (AUR)

`pkd list --from aur` and search cover only installed foreign packages
(`pacman -Qm`). Pacman omits duplicates. `pkd info yay --from aur` shows
the AUR version, maintainer and out-of-date flag. Missing entries may be
local builds. Offline updates are unknown. For unsynced databases, run
`pkd refresh --from pacman`.

**Review the PKGBUILD history on the AUR package page before approving.**
The app preview links to that history. Upgrades use paru, then yay as a
fallback. The helper runs the build script without another review. PkgDeck
never builds or installs AUR packages directly. Removal uses `pacman -Rns`
with normal authorization and no helper.

## apk, XBPS, and MacPorts

All three support standard package commands except local file installs.
Changes require admin rights and fixed executable paths.

| Source | Update check | Executable location |
| --- | --- | --- |
| Alpine | `apk upgrade --simulate` | `/sbin` or `/usr/sbin` |
| Void | `xbps-install -Mun` | `/usr/bin` |
| MacPorts | `port outdated` | `/opt/local/bin/port` |

apk can list partial results when a repository is unreachable but cannot
upgrade. An unsolvable `/etc/apk/world` gives unknown status.
MacPorts lists active ports, preserves variants and refreshes with `port selfupdate`.
The Mac app adds `/opt/local/bin` to `PATH`.

## Homebrew

Use full tap names (`owner/tap/formula`). Search matches names only.
Linux casks require Homebrew 6.0+ and exclude macOS-only apps.
PkgDeck runs `brew` from `PATH` as you, retaining locks, tap rules and
dependency checks. Automatic updates and cleanup are off during changes.
`brew uninstall --force --formula` removes
[all installed versions](https://docs.brew.sh/FAQ#how-do-i-uninstall-a-formula).

## macOS updates

`pkd list --from macos-updates` reads cached `softwareupdate --list`
results (`--no-scan`). Only `refresh` and `update` scan Apple servers.
`pkd upgrade Safari --from macos-updates` runs `/usr/sbin/softwareupdate`
as root. Major OS upgrades are excluded. Finish downloaded updates that
need a restart in **System Settings** → **General** → **Software Update**.

MacPorts, system updates, App Store updates and cask installers can reuse
the terminal's sudo login.

## Mac App Store apps

Install [mas](https://github.com/mas-cli/mas) 7+ with `brew install mas`.
`pkd list --from mas` compares installed versions with the catalog without
downloading. Use names or IDs. Sign in to the App Store and run
`pkd upgrade Keynote --from mas` in Terminal. `mas update` needs sudo.
PkgDeck verifies version changes and cannot install apps from this source.

`pkd remove Keynote --from mas` checks the receipt and refuses open apps.
It moves the root-owned bundle to `~/.Trash` with elevated `/bin/mv`,
using `sudo -n` in the CLI. It preserves ownership, then checks the path
and `mas list`. PkgDeck avoids `mas uninstall`, which needs a terminal prompt.

## macOS application inventory

`pkd list --from macos-apps` scans `/Applications` and `~/Applications`.
Use exact paths. Details include version, build and ownership evidence.
Unreadable metadata leaves versions unknown. Skipped folders appear in
`failures`. Architecture and update status are unknown. See [scan limits](gui.md#macos-application-inventory).

### Letting Homebrew manage an app you installed

`pkd install --from homebrew-cask visual-studio-code` can adopt an existing
copy in `/Applications`. Only VS Code, Firefox and Obsidian qualify.
Suggestions use bundle IDs. Before `brew install --cask --adopt`, PkgDeck
verifies the signature from Microsoft, Mozilla or Dynalist. The app must
be stable, native, free of App Store receipts and at least as new as the
cask. Destinations must be free or already linked to this app. Failed checks
stop adoption. If Homebrew deletes the app on failure, PkgDeck restores
an APFS copy.

### Removing an app

```sh
pkd remove '/Applications/Visual Studio Code.app' --from macos-apps
```

PkgDeck checks cask symlinks and installer receipts in the active Homebrew
prefix. **For a matching cask, `brew uninstall --cask --force` deletes the app.**
Otherwise, apps you own in writable folders go to Trash via
`/usr/bin/trash`. Other bundles require root via `sudo -n` or the app's
administrator dialog and `/bin/mv`. Name collisions get numbers.

PkgDeck rejects protected system apps, aliases, open apps, failed ownership
checks, conflicting casks and changed bundle identities. It verifies removal.
Missing records leave ownership unknown. This source cannot install or upgrade.

## Standalone CLI tools

```sh
pkd list --from codex --json
pkd upgrade --from claude --from grok --from opencode
pkd remove codex --from codex
```

PkgDeck only updates and removes official user-owned installs. npm and
Homebrew manage their own copies. PkgDeck skips Node versions installed by nvm.

### Locations and updates

Arrows show link targets. Copilot, Kiro and Cua must identify themselves
in `--version` output.

| Tool | Location and overrides | Check and update |
| --- | --- | --- |
| [Codex](https://learn.chatgpt.com/docs/codex/cli) | `~/.local/bin/codex` → `~/.codex/packages/standalone/releases`. `CODEX_HOME`, `CODEX_INSTALL_DIR` | Stable installer |
| [Claude Code](https://code.claude.com/docs/en/setup) | `~/.local/bin/claude` → `~/.local/share/claude/versions`. `XDG_DATA_HOME`, `CLAUDE_CONFIG_DIR` | Configured channel, `claude update` |
| [Grok](https://docs.x.ai/build/enterprise) | `~/.grok/bin/grok` → `~/.grok/downloads`. `GROK_BIN_DIR` | `grok update --check --json`, built-in updater |
| [OpenCode](https://opencode.ai/docs/cli/#upgrade) | `~/.opencode/bin/opencode` | Stable, `opencode upgrade VERSION --method curl` |
| Cursor CLI | `~/.local/bin/agent` or `~/.local/bin/cursor-agent` → `~/.local/share/cursor-agent/versions` | Installer version, `agent update` |
| GitHub Copilot CLI | `~/.local/bin/copilot` | Stable, `copilot update` |
| Kiro CLI | `~/.local/bin/kiro-cli` (Linux) | Stable, `kiro-cli update --non-interactive` |
| Antigravity CLI | `~/.local/bin/agy` | Platform manifest, `agy update` |
| Amp | `~/.amp/bin/amp`. `AMP_HOME` | Published version, `amp update` |
| Factory Droid | `~/.local/bin/droid` | Installer version, `droid update` |
| Solana (Agave) | `~/.local/share/solana/install/active_release/bin/agave-install` → releases | Channel (stable, beta or edge) in `~/.config/solana/install/config.yml`, `agave-install update`. Pins (`agave-install init VERSION`) stay. |
| [Anchor](https://www.anchor-lang.com/docs/installation) (AVM) | `~/.avm/bin/avm`, `~/.avm/.version`, `~/.avm/bin/anchor-VERSION`. `AVM_HOME` | Stable, `avm install --force VERSION` switches versions and rebuilds `solana-verify` with Cargo (`PATH`, `~/.cargo/bin`, `CARGO_HOME`). |
| [Foundry](https://getfoundry.sh/introduction/installation) | `~/.foundry/bin/forge` → `~/.foundry/versions`, beside `foundryup`. `FOUNDRY_DIR` | `foundryup --install stable`. Nightlies excluded. |
| Cua | `~/.local/bin/cua`. `CUA_HOME` | Manifest installer `--cli-only`, then `cua connect update` for skills and MCP entries |
| Cua Driver | `~/.local/bin/cua-driver` → `~/.cua-driver/packages/releases` or `/Applications/CuaDriver.app`. `CUA_DRIVER_RS_HOME` | `cua-driver check-update` caches stable or nightly results for up to 20 hours. Installer then `cua-driver skills update` for installed skills. |

Checks need `curl`. Failures appear as errors. Codex and Cua installers use
private temporary folders. Updates require approval, avoid downgrades and
verify versions. Restart open sessions.

**Cua Driver updates stop all running instances**, including agents' MCP
servers. Restart affected agents. Only automatic app updates wait for idle.
Cua updates set `DO_NOT_TRACK=1` and leave Cua Spaces separate
(`--from appimage` on Linux).

### Removal

Updates and removals need no admin rights. PkgDeck verifies removal.
Linux deletes files. macOS uses Trash except for Cua Driver, whose
uninstaller deletes files. PkgDeck preserves reassigned links
and refuses linked folders, other owners' folders and folders containing
your home directory. Overrides apply. PkgDeck removes empty folders too.

Settings, credentials, keys and shell edits (`~/.zshrc`, `~/.bashrc`) stay.
Removal includes the launchers above.

| Tool | Also removed | Kept |
| --- | --- | --- |
| Codex | `codex-code-mode-host`, `~/.codex/packages/standalone` | Remaining `~/.codex` |
| Claude | `~/.local/share/claude` | `~/.claude`, `~/.claude.json` |
| Grok | Downloads and `grok`/`agent` links in `~/.grok/bin` and `~/.local/bin` | `/usr/local/bin` links and remaining `~/.grok` |
| OpenCode | `~/.opencode/bin` | Plugins in `~/.opencode` and `~/.config/opencode` |
| Cursor | `~/.local/share/cursor-agent` | `~/.cursor` |
| Copilot, Antigravity, Droid | Nothing else | `~/.copilot`, Antigravity settings, `~/.factory` |
| Kiro | `kiro-cli-chat` | Settings |
| Amp | `~/.amp/bin`, download checks in `~/.amp` and `~/.local/bin/amp` | `~/.config/amp` |
| Solana | `~/.local/share/solana/install`, all releases | `~/.config/solana` |
| Anchor | Under `~/.avm`, all of `bin`, `.version`, `.crates.toml`, `.crates2.json` | Projects |
| Foundry | `~/.foundry/bin`, `~/.foundry/versions`, `~/.foundry/share/man` | `~/.foundry/keystores`, `~/.foundry/cache` |
| Cua | `cua-microvm-init`, `cua-spacesd-linux-*`, `cua-vz`, `cua-netgw`, skills and MCP entries (`cua connect remove`). Daemon stops. | `~/.cua`, Spaces and Driver |
| Cua Driver | Releases, skill, agent links and Mac app | `~/.cua-driver` settings and MCP entries outside Claude Code |

Remote access blocks Cua removal. `cua host remove` ends that access.
`cua connect remove --include-cua-driver` removes remaining Driver entries.

## Shell completion

Choose one. Create its parent directory first. For zsh include `~/.zfunc` in `fpath`.

```sh
pkd completions bash > ~/.local/share/bash-completion/completions/pkd
pkd completions zsh > ~/.zfunc/_pkd
pkd completions fish > ~/.config/fish/completions/pkd.fish
```

## Cache

The app and CLI share `$XDG_CACHE_HOME/pkgdeck` (default `~/.cache/pkgdeck`).
This cache stores APT results and DEP-11 metadata, Flatpak and Pacman searches,
Homebrew listings and details, standalone versions and the app's blurred
wallpaper for **Windows 7**. Only complete, successful reads are cached
privately. Source changes invalidate results. Set `PKGDECK_NO_CACHE=1` to
disable caching. Root never uses it.

`release-wait.json` sits beside `clean.json`. First sightings go in
`release-wait-seen.json` beside `activity.json` in `$XDG_STATE_HOME/pkgdeck`
(default `~/.local/state/pkgdeck`).

## Output

**SOURCE** uses IDs. Flatpak shows names with app IDs. Narrow terminals
shorten scopes (`flatpak·sys`) and wrap source details. APT repositories
show hosts and suites. Terminal progress goes to stderr with ✓ for success,
✗ for failure and – for skipped tasks. Errors summarize manager output.
Run the manager directly for full details.

## JSON output

`--json` writes one document to stdout without a spinner. Help, version,
argument parsing errors and completion scripts stay plain text.
`doctor --json` exits with 2.

```json
{"schema_version":1,"exit_code":0,"data":{"packages":[],"failures":[]}}
```

| Command | Fields in `data` |
| --- | --- |
| `search`, `list` | `packages`, `failures` |
| `info`, `sources` | Package details or `sources` |
| `inspect`, `audit`, cleanup preview | `inspection`, `audit` or `items`, plus `failures` |
| `inventory` | `manifest_export` (path and count) or `manifest_preview` |
| `repos` | `repositories`, `errors` or a change `message` |
| Package and cleanup changes | `operations` with `operation`, `result` (`{"Ok":...}` or `{"Err":...}`), optional `message` and `"skipped":true` |
| `refresh` | `operations`, `updates`, `waiting`, `kept_back`, `failures` |
| `upgrade`, `update` | `operations`, optional `waiting` count. `update` adds `refresh` with `operations` and `failures`. |
| `release-wait` | `release_wait` with `enabled`, `hours`, `skipped` |
| Errors | `error`, optional `message`, possible `offers` for missing names. `apt_removals_require_consent` includes `plan`. |

Package IDs include `backend`, `name`, `architecture`, `scope` and optional
`remote` and `reference`. Versions retain manager strings. `update` is
`unknown`, `current`, `available` or `kept_back`. `waiting_until` uses Unix seconds.

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success, including empty results and skipped tasks |
| 1 | Manager or other error |
| 2 | Invalid usage or missing approval flag |
| 3 | No exact match |
| 4 | Ambiguous or incomplete lookup |
| 5 | Permission unavailable or denied |
| 6 | APT locked |
| 7 | Cancelled or declined |
| 8 | Partial results or mixed success |

If all changes fail, the first failure sets the code. `sources` returns 1
for detection errors. Unavailable managers are normal results.
