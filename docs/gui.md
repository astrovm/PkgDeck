# Using the app

[Search](#search) · [Installed](#installed) · [Updates](#updates) · [Clean](#clean) ·
[Sources](#sources) · [Settings](#settings) · [Shortcuts](#keyboard-shortcuts)

Open PkgDeck from your app menu or run `pkgdeck`. For Flatpak, run
`flatpak run io.github.astrovm.PkgDeck`. The **Updates** badge shows how
many updates are available.

- **Activity** (header button) lists running and finished work. Its badge
  counts queued changes.
- A failed change shows a message with **Details**, then waits in
  **Activity** with a dot, **Retry** and **Dismiss**.
- Drag the sidebar edge to resize it. A narrow sidebar shows only icons.
  Double-click to reset. In **macOS 27**, **Windows 11** and **GNOME 51** the
  edge runs through the title bar.

<img src="screenshots/narrow.png" width="280" alt="PkgDeck in a narrow window, with the sidebar as an icon rail">

## Search

Type a name. Exact matches come first. PkgDeck groups offers for the
same app. Check the source, architecture and scope before you install.

- The row button installs, removes or updates. Sources that only update what
  is installed (firmware, standalone tools) show **Remove** only if they can
  uninstall and no update waits.
- Click a row or press Space for the app page with the source's metadata.
  With an update waiting, **Update** sits next to **Remove**.
- **Back**, Esc, Alt+← or the mouse back button returns to the list as it
  was. Arrow keys only move the selection.
- Wide windows show the page beside a resizable list. Narrow windows slide
  it over the list.
- Very short searches show the best 500 matches and the total.

**Flatpak scope.** Choose **System** or **User** in the app details.
If you have one copy, PkgDeck shows that copy. Otherwise it defaults to
**System**. It remembers your choice for each app. If a scope lacks the
repository, PkgDeck can offer to add it during review. The repository
must be signed, use HTTPS and have no filters. `pkd` requires an existing
repository.

![Firefox from APT and Flatpak, with the Flatpak details open](screenshots/details.png)

## Open a package file or link

On Search, click **Install from file…**, drop a file on the window, or pass a
path or link to `pkgdeck` (an open window receives it). It opens on its own
app page. Nothing installs until you press **Install**. The file picker lists
only formats this computer can handle.

| Kind | Formats |
| --- | --- |
| Packages | `.AppImage` (any capitalization), `.deb`, `.rpm`, `.pkg.tar.zst` (also `.xz`, `.gz`, `.bz2`, `.lz4`), `.flatpak`, `.flatpakref`, `.snap` with its `.assert` file |
| Repositories | `.flatpakrepo`, `.repo`, `.sources`, `.list`, openSUSE `.ymp` |
| Links | HTTPS links to any of the files above, and `flatpak+https://` links |

| File | Notes |
| --- | --- |
| AppImage | Metadata read from inside, never by running it. The original file is kept. **Launch** runs it in place, first making it executable if needed. If installed another way (such as Gear Lever), the page offers **Manage** instead. |
| `.deb` | Full description, homepage, dependencies. **Install** checks APT's plan before the password prompt. |
| `.flatpakref` | Repository, signing key, extra repositories. Runtimes may still download. Installed apps get **Launch**. |
| `.flatpak` | Checked by Flatpak at install. May offer **Update**, **Reinstall** or **Downgrade**. |
| Any Flatpak | Pick **User** or **System**. The next one reuses it. Installed apps stay put. |
| RPM, Arch, Snap | Checked by their own package manager |
| Repository files | Checked again right before adding. `.ymp` opens the openSUSE installer. |

## Installed

All sources, A to Z. Filter by name, or tick **Only duplicates** in the
sources filter (**All sources**) while some app is installed twice. Grouping is
visual only.

On every package page:

- Click a column heading to sort or reverse. Drag dividers to resize.
- The sources filter applies to the current page only and lists unusable
  sources with the reason. **×** clears a filter.
- **Refresh** (Ctrl+R) gets fresh data. A failed source is retried once before
  its warning. Homebrew waits for a `brew update` running elsewhere.

**App data.** Flatpak and snap pages show the **Data** folder and size, with
**Open data folder** and **Move data to Trash** (after confirming, so the app
starts fresh). You can restore it from the Trash.

**Images.** Docker and Podman rows show tags, size, age and image ID. Pull a
tagged image again or remove it. Untagged ("dangling") images can only be
removed. To pull a new image, select only Docker or Podman and search for the
full name with its tag.

## Updates

Use the arrow to update one package. Check several rows for **Update selected**,
or check every row for **Update all**. Firmware updates use `fwupdmgr`.

![Updates for an APT package and three npm tools, all checked](screenshots/updates.png)

- **Update all** groups work by package manager. Rows show which packages
  are waiting, updating or done.
  Homebrew, APT, DNF, Zypper, Pacman, apk, XBPS, MacPorts, Flatpak, Snap,
  pipx, RubyGems and the Mac App Store report each package. PkgDeck updates
  Cargo, uv, pip, Composer, rustup, pixi, Nix and Conda one at a time. Others
  (such as npm) show all rows updating until done.
- Checked Homebrew casks update in one `brew` call with one password. On
  cancel, PkgDeck waits for all of them. A cask that needs a password shows a
  lock, and automatic updates skip it.
- Versions show new, then old. Some Flatpak runtimes report only a branch or
  commit. PkgDeck never invents a version.

| Row state | Behavior |
| --- | --- |
| Failed because of the update | Warning on the row. **Update all** and **Update selected** skip it until a newer version. Automatic updates skip it after two failures. The arrow retries it. **Update all** tries it when it is the only one left. |
| Stopped by cancel, password prompt, system helper, a manager that could not start, an unreachable Alpine repository, running as root or shutdown | Not skipped |
| APT or Pacman shared step | One failure skips the rest of that step |
| Too new (**Wait for new releases**) | Clock instead of checkbox, counted above the list, skipped and not notified until ready. The arrow installs it now (Bun and pipx: newest old-enough version). |

Manual and background update checks run `brew update` once
and query each Flatpak remote (bundles and local builds are left out).
**Installed** uses local data. Results appear as each source responds.

**Cargo and Bun** are checked against crates.io and the npm registry, except
tools from Git, a folder or a link. Bulk updates of Cargo, Bun, pnpm, pip, uv
or Composer touch only outdated tools and continue past failures. Cargo keeps
build features.

### Before anything changes

A single install or update starts immediately if it changes only that
package. PkgDeck asks you to review removals, cleanup, **Update all**,
extra packages, transfers to Homebrew and choices such as Flatpak scope.
The review appears on the app page or in a dialog. The dialog lists the
package, source, scope and extra changes. It selects **Cancel** by default.

- APT does a dry run and checks it again just before changing anything.
  **Update all** lists installs and removals first. A changed plan stops
  before the password prompt.
- Firmware lists power and restart needs. PkgDeck never restarts.
- **Update all** retries failed sources. Ones still failing are named,
  skipped and left with **Retry** in **Activity**.

### Cancelling

- Cancel stops work not yet started. A manager already changing things
  finishes first. Finished steps are not undone if a later one fails. Click
  **Refresh** to see the real state.
- A running change shows a card with progress and **Cancel**. A single
  change's row button also becomes **Cancel**.
- A finished single install or remove offers **Undo**, which asks first. No
  Undo for things PkgDeck cannot reinstall, such as standalone tools or macOS
  Applications.

## Clean

Tasks are listed biggest first with their size. Open one to see what it
removes. Each asks first and is rechecked just before it runs.

| Source | What it cleans |
| --- | --- |
| APT | Unused dependencies and the download cache |
| Homebrew | Unused dependencies and old downloads |
| Snap | Older versions each snap keeps after an update, and the data of snaps you removed (`~/snap`) |
| Flatpak | The data of apps you removed (`~/.var/app`) |
| Docker, Podman | Untagged images, unused images (an older pull that lost its tag included), stopped containers, unused volumes |
| Docker Buildx | Unused build cache |
| npm, pip, uv | Download caches |
| rustup | Toolchains of a pinned version that no project pins, no folder overrides and that aren't the default |
| Caches | Cargo, Go, Gradle, Maven, Yarn, Bun, sccache and pip caches, and file thumbnails on Linux. On macOS also CocoaPods and Xcode build data. Hugging Face models nobody used for your **Old after** time, Android system images no emulator uses, and emulators left without their settings |
| Old projects | Build folders (`target`, `node_modules`, `build`, `.gradle` and others) and finished Git worktrees of projects you haven't touched in a while, and Cargo build output in the cache folder no build used for that long |
| Steam | Game folders no installed game names as its own |
| System files | On Linux, system logs older than a week, crash dumps and crash reports |

- **Worktrees** are finished when the branch is merged or deleted on the
  remote and local files pass your rule. The branch is kept.
- **Builds**: Cargo cache waits for Rust builds, Gradle's for Gradle builds,
  project folders for that project type. Yarn and Bun never wait. Activity
  shows **Waiting for a build** and cleans when it ends, while PkgDeck runs.
- **Removed apps' data** goes to the Trash. It counts as removed only if no
  Flatpak installation or `snap list` lists it. If the list fails, nothing is
  offered.
- **Hugging Face** use is the last read time. Disks mounted `noatime` are
  never offered.
- **Passwords**. PkgDeck can estimate the size of system files, old Snap
  versions and APT tasks without a password. It asks before cleaning them
  and skips them during automatic cleaning. Clearing the APT cache means
  downloading packages again for reinstalls.

**Clean selected**, **Clean all** and automatic cleaning share one selection.
**Select all** skips sccache, unused volumes, stopped containers, unused
dependencies, extra app copies, removed apps' data and Steam leftovers
until you explicitly select them. If files disappear after review, PkgDeck
counts them as cleaned and removes only the remaining files.

**Failures.** **Activity** groups tasks by reason. It stores PkgDeck's own
words, never tool output (which can hold a private address or token).

### Clean settings

![Settings, Clean tab: automatic cleaning and old projects](screenshots/settings-clean.png)

**Settings** → **Clean**:

- **Clean automatically**: daily, cleans what is checked on Clean.
- **Clean finished worktrees**: off by default. Daily after a background
  check. Keeps branches. Independent of **Clean automatically**.
- Both need **Background checks**. If off, **Turn on Background checks**
  appears. **Choose what to clean** opens Clean.
- **Old after**: untouched time before a project counts. A week by default.
- **Folders**: where to look. Home by default, without hidden folders or
  macOS Library. **Add folder** adds more.
- **Worktrees with uncommitted files** (automatic and manual):

| Choice | Keeps worktrees with | Can delete |
| --- | --- | --- |
| **Always keep** (default) | edits, new or ignored files | nothing |
| **Keep if files are new or edited** | edits or new files | ignored files, like `.env` |
| **Keep only if files are edited** | edits | new and ignored files |

Locked worktrees, unfinished branches and submodules with unpushed commits or
stashes are always kept. Submodule files follow the same choice.

### Clean automatically

Runs at most daily when no check or update runs (it follows an automatic
update instead of waiting a day). It cleans every checked task, volumes
included, but only sources that run as you, so it never asks for a password.
It waits for the charger (**Wait for the charger**), other changes and
builds, but runs on metered connections. Each run shows in Activity as
**Automatic**, and a notification says how much it freed.

## Sources

**Settings** → **Sources** lists detected package managers. Turning one off
stops its checks. A failed one shows the reason in red with **Try again**.
Clean still lists every source. Neither this list nor the sources filter
turns repositories on or off.

**Refresh** in the **Updates** header (Ctrl+R) refreshes the selected
sources' lists, then checks for updates. It never asks for a password or
changes packages. Sources that cannot run here are skipped.

| Source | Refresh |
| --- | --- |
| Flatpak app data, firmware metadata, Snap, Homebrew | As you |
| APT, Pacman, Zypper | PackageKit, when installed and you are in your own local session |
| APT, Pacman, Zypper, apk (otherwise) | Per-user copy in `~/.cache/pkgdeck/indexes`, used while newer than the system's. APT's is about 80 MB. Pacman needs `fakeroot`. |
| DNF | Per-user copy |
| XBPS | Fresh each time |
| MacPorts | Not refreshed, since that can update MacPorts itself |

Updates refresh the system lists first under the same approval. APT checks
again against them and asks for a new review if the plan changed. The header shows the
last check or **Some sources couldn't be checked**.

### Repositories

**Settings** → **Sources** → **Repositories**.

![Repository management in PkgDeck](screenshots/repositories.png)

| Package manager | What you can do |
| --- | --- |
| Flatpak | Add, remove, enable, disable, and reorder repositories, for User and System separately |
| APT | View sources. **Edit APT sources** opens your distro's Software Sources tool when it's installed |
| DNF and Zypper | View repositories. Open `.repo` files to add them |
| Pacman | No repository editing. Open local package files |
| Firmware (Linux) | Enable or disable firmware repositories |
| Homebrew | No repository editing. Manage formulae and casks from the package pages |

Read-only Flatpak installations and controls that cannot work here are
hidden. Changes use normal signature checks and password prompts.

### Other sources

| Source | Notes |
| --- | --- |
| **pixi** | `pixi global` tools. Install, update (within the manifest's version), remove. |
| **Conda** | Requested packages in named conda, mamba or micromamba environments. Update and remove only. Environments stay. Project environments are never touched. |
| **rustup** | Install, update, remove toolchains. Channels update in place, pinned versions never. rustup has its own row. The default can't be removed. |
| **Nix** | Your `nix profile`, never NixOS or Home Manager. Add, upgrade, remove. No update list: run `pkd upgrade NAME --from nix` ([CLI guide](cli.md#choosing-packages)). |
| **Oh My Zsh** | `$ZSH` (usually `~/.oh-my-zsh`) and git clones in `$ZSH_CUSTOM` as `plugin/NAME` and `theme/NAME`. Fast-forward updates only (`git fetch` to check). Local changes fail safely. No install or remove. |
| **AUR** | Arch packages not in Pacman's repositories. Updates use paru or yay, and the review links PKGBUILD changes, which run at build. Remove uses Pacman. No installs. See the [CLI guide](cli.md#arch-user-repository-aur). |
| **Toolbx containers**, **Distrobox containers** | Updates packages inside each container. Removing deletes the container and its contents, even while running. Home stays. Never creates containers. |
| **System image** | bootc and rpm-ostree systems show the OS as one row. Updates apply on the next restart, which PkgDeck never triggers. Layered packages update with it, and removing one drops it from the next deployment. The image can't be removed. |
| **apk**, **XBPS**, **MacPorts** | Normal system managers. MacPorts keeps variants and lists only active ports. |

### Mac App Store

Needs [mas](https://github.com/mas-cli/mas) 7 or newer. Lists App Store apps
and updates. PkgDeck never installs them.

- Updates need your Mac password in a terminal. If PkgDeck cannot get it, run
  `pkd upgrade --from mas` or use the App Store. Automatic updates skip them.
- **Remove** moves a closed app to the Trash after macOS asks for your
  administrator password. PkgDeck then checks the App Store no longer lists
  it.

### macOS updates

**macOS Updates** lists pending Software Update items (point releases, Safari,
Command Line Tools). Checks contact Apple. Other pages use the last check.
Installs ask for your administrator password. If a restart is required, PkgDeck
only downloads the update. Finish it in **System Settings** → **General** →
**Software Update**. Automatic updates only download. Major upgrades are
excluded.

### macOS application inventory

**macOS Applications** lists bundles in `/Applications` and `~/Applications`,
with version, location and Homebrew ownership: a cask app artifact pointing at
that exact copy, cask installer receipts, or a renamed cask's old app link.
Unknown ownership and versions stay unknown. A missing record does not prove
an app is unmanaged.

Scan limits: four subfolder levels, no directory symlinks, no helper apps
inside bundles, one row per aliased bundle. Unreadable subfolders become
source errors, and readable apps still show.

**Manage with Homebrew.** VS Code, Firefox and Obsidian have curated cask
suggestions, shown as **Available through Homebrew (candidate)**. The
suggestion alone does not verify publisher, channel, architecture or artifact.
App Store copies get none. For unowned copies, **Manage with Homebrew** checks
signature, version, architecture and files, shows a review, and keeps a copy
until Homebrew finishes. It is offered only if the cask would manage this
exact copy. There is no Undo. See the
[CLI guide](cli.md#letting-homebrew-manage-an-app-you-installed).

**Remove** (this source never installs or updates):

- Cask-managed apps are uninstalled through Homebrew.
- Others go to the Trash. System-owned apps (such as App Store apps) ask for
  your administrator password first.
- Refused with a reason: built-in or System Integrity Protection apps
  (Safari), aliases, open apps, apps with uncheckable Homebrew records, and
  apps two casks claim.
- PkgDeck confirms the bundle is unchanged before removing and gone after.

### Standalone CLI tools

Codex, Claude Code, Grok, OpenCode, Cursor CLI, GitHub Copilot CLI, Kiro CLI,
Antigravity CLI, Amp, Factory Droid, the Solana CLI (Agave), Anchor through
AVM, Foundry, Cua and Cua Driver, from their official installers. PkgDeck
updates them with their own updaters and removes them without admin rights,
keeping settings, sign-ins and keys (macOS uses the Trash). It cannot install
them. npm or Homebrew copies belong to those managers. See
[install layouts and what removal keeps](cli.md#standalone-cli-tools).

## Update notifications

**Background checks** are on by default. **Set up PkgDeck** appears once on
first launch with **Start at login**, **Update automatically**, **Skip the
password** and **Clean automatically**, all off and applied at once.

- The first check runs about 30 seconds after launch, then at most once per
  **Check every** (15 minutes to a week, 6 hours by default). Checks wait for
  running package operations.
- **Start at login** (off by default) uses an autostart entry on Linux and
  `~/Library/LaunchAgents/io.github.astrovm.PkgDeck.plist` on macOS.
- **Tray icon** (**Menu bar icon** on macOS) has **Open**, **Check now** and
  **Quit**. Show it **Always**, **With updates** or **Never**. Checks work
  without it. On Linux, clicking it toggles the window.
- Closing the window really closes it. Checks continue, and the tray, a
  notification or the Dock (macOS) brings it back. The window stays closed at
  login and after a self-update restart. On Linux, PkgDeck restarts small in
  the tray when idle.
- One notification per new batch, remembered across restarts. Clicking it
  opens Updates.
- **Quit**, Ctrl+Q or Cmd+Q exits.

### Automatic updates

**Settings** → **Updates** → **When updates are found**:

1. **Notify me**: the default.
2. **Install them**: install, then notify once.
3. **Do nothing**: the badge and Updates page still count them.

With **Install them**, **Install from** turns sources on or off (off ones
still notify). System managers (APT, DNF, Flatpak, Snap and others) need
**Skip the password**.

- Runs show in Activity as **Automatic**. They wait for other changes and skip
  failed sources.
- They wait on battery (**Wait for the charger**), on metered connections
  (**Wait on metered connections**, Linux, per NetworkManager) and during
  builds. Both switches start on. Builds: Cargo, C, C++ or Swift compilers,
  Make, Ninja, CMake, Xcode, Gradle, Maven, Bazel, `go build`, `go test`,
  `dotnet build`.
- Builds hold only updates that could affect them. Flatpak, AppImages, Docker
  and Podman images, Oh My Zsh and coding assistants still update. Snap waits.
- Cua Driver waits until no `cua-driver` process has acted for about five
  minutes, since its installer stops open agents' MCP servers. **Settings**
  shows **Cua Driver updates wait until it's idle**. Restart an agent that
  loses its tools.
- Held updates still notify, and Settings names what they wait for. PkgDeck
  rechecks within 5 minutes of the condition clearing.
- User-level sources (Homebrew, Oh My Zsh, Cargo, npm and similar) update at
  once. Firmware, Mac App Store, apk, XBPS, AUR, Toolbx and Distrobox never
  update automatically.

#### Updating PkgDeck itself

After an automatic self-update, PkgDeck restarts a few seconds later when idle,
keeping a hidden window hidden. After a manual one, it offers **Restart**.

#### System packages

**Skip the password** asks for your password once. It covers only automatic
updates. **Update all** and anything you start still ask. Without it, system
updates only notify, and casks that need a password fail and stay in
**Updates**. Turning it off deletes the saved file. On Linux it needs the
system Flatpak, the Snap or a distro package, not AppImages, user Flatpaks or
Homebrew.

| Platform | Saved file and scope |
| --- | --- |
| Linux | `/etc/polkit-1/rules.d/49-pkgdeck-unattended-USER.rules`. The helper may refresh and update APT, DNF, Pacman, Zypper, system Flatpaks and Snaps, only in your active local session. Held Flatpak releases make it update others one by one. A held Snap release makes other Snaps wait. |
| macOS | `/private/etc/sudoers.d/pkgdeck-unattended-USER`, checked with `visudo`. Allows exactly `softwareupdate --download --all --no-scan` and, with MacPorts, `port -N selfupdate` and `port -N upgrade outdated`, without your environment. Homebrew casks and the App Store are excluded. |

#### Updates that remove packages

**Allow removals** (on by default) lets updates that replace packages, such as
an old kernel, run. **Update all** shows them first. Turn it off to skip APT
updates that remove packages.

## Performance

Saved results (up to 60 seconds old) show at once, marked as saved, until
fresh ones load. Pages preload after you leave Search. Changes mark saved
results stale.

## Settings

Use [Appearance](#appearance) to change the interface. Set up
[update notifications](#update-notifications), choose [sources](#sources)
or adjust [cleaning](#clean-settings). **About** shows the version,
repository and main shortcuts.

### Appearance

| Setting | Options |
| --- | --- |
| **Theme** | **System**, **Light**, **Dark** |
| **Style** | See the table below. Each has light and dark. |
| **Palette** (Modern) | Dark: **Charcoal** (default), **Black** (OLED), **Slate**. Light: **Classic** (default), **White**, **Paper**. Saved per mode. |
| **Accent** | Blue (default), purple, pink, red, orange, green, teal, graphite, navy, lavender or any colour (adjusted for contrast). Colours buttons, selection, links, the sidebar logo and the Linux tray. The macOS Dock and menu bar keep system styling. |
| **Tint backgrounds** | Off by default. Tints background, panels and buttons. |
| **Tint window bar** | **Windows 98**, **Windows XP** and **Windows 7** only. Off gives a grey bar. Saved per style. On by default except **Windows 7**. |
| **Roundness** | Square to twice the style's own (not Windows 98) |
| **Density** | **Compact**, **Normal**, **Roomy** |
| **Font** | **Style**, **Inter** or **System**. **Style** uses MS Sans Serif pixels (Windows 98), Tahoma or Inter (XP), Segoe UI (Windows 7 and 11), Lucida Grande (Tiger), Noto Sans (Plasma) or Inter (others). |
| **Text size** | **Small**, **Normal**, **Large**, **Larger** |
| **Animations** | Off and locked as **Off in system settings** when the system reduces motion |

[Preview all nine styles](../README.md#styles). Switching styles keeps
your accent and **Tint backgrounds** setting.

| Style | Look |
| --- | --- |
| **Automatic** (default) | **macOS 27** on Mac, **KDE Plasma 6** on Plasma, **GNOME 51** on GNOME, else **Modern**. Picked at each start. Older installs keep their style. |
| **Modern** | Flat and rounded |
| **Windows 98** | Grey bevels, square corners, accent title bar |
| **Windows XP** | Glossy blue bars, rounded buttons |
| **Windows 7** | Sky-blue glass |
| **Windows 11** | Mica-grey panels, side selection bar |
| **Mac OS X Tiger** | Aqua gel buttons, striped lists |
| **macOS 27** | Full-height sidebar, traffic lights, soft corners |
| **KDE Plasma 6** | Breeze, accent outlines on hover |
| **GNOME 51** | Adwaita header bar, close button only |

- **Modern** requests the system title bar. **KDE Plasma 6** on Plasma
  and **macOS 27** on Mac do the same. On Linux the window manager
  determines which decorations are available.
- **Windows 7** uses desktop blur where available, then a blurred copy of
  the wallpaper or painted glass. Set `PKGDECK_NO_BLUR=1` to disable
  desktop blur.
- Older KDE 3 and KDE 4 settings map to **KDE Plasma 6**. GNOME 2 maps
  to **GNOME 51**.

### Update settings

Use **Test notification** to check delivery. **Wait for new releases**
excludes recent versions from **Update all** and automatic updates.
It is off by default. Set the delay under **Wait** and choose exceptions under
**Wait for**. npm, pnpm, pip, uv and mise enforce the delay themselves.
System updates never wait. See [`pkd release-wait`](cli.md#waiting-for-new-releases).

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+1 to Ctrl+4 | Go to Search, Installed, Updates, or Clean |
| Ctrl+, or Ctrl+5 | Open Settings |
| Ctrl+J | Show or hide Activity |
| Ctrl+F | Focus the search field or package filter, or open the sources filter |
| Ctrl+L | Move to the results list |
| Up, Down, Page Up, Page Down, Home, End | Move through the list |
| Space | Open the selected row's app page |
| Enter | Install, remove, or update the selected row |
| Ctrl+I, Ctrl+D, Ctrl+U | Install, remove, or update the selected row |
| Ctrl+Shift+U | Update checked packages |
| Ctrl+R | Refresh the page, or check for updates on Updates |
| Ctrl+Enter | Apply the open confirmation (Alt plus the action's letter also works) |
| Alt+C | Cancel the open confirmation |
| Esc | Close Activity, clear the search, close the details, or go back from an app page |
| Alt+Left | Go back from an app page |
| Ctrl+Q | Quit (waits for any running package change to finish) |

On macOS, use Cmd for Ctrl. Cmd+M minimizes and Cmd+W closes. Tab moves
between controls, and icon buttons have screen reader labels.

## Platforms

Linux, and macOS through Homebrew. Sources depend on your system. AppImages
are hidden on macOS. With Homebrew 6.0 or later, Linux shows installable
Homebrew Casks (AppImages, command-line tools, fonts), and cask AppImages are
listed under Homebrew Casks.

### AppImages

**Installed** lists managed AppImages and ones found through menu entries
(such as Gear Lever), marked **not managed**.

- **Manage** moves the file into PkgDeck's folder and replaces its menu
  entries, keeping their arguments and variables. **Manage N AppImages**
  handles several after one review. **Clean** offers to remove a duplicate
  copy.
- Pages have **Launch**, a **Remove** icon, update method, file with **Show in
  folder**, size and last change. FUSE 2 (`libfuse2`) apps start unpacked
  when it is missing.
- Managed AppImages can set **Command line arguments** and **Environment
  variables**, then **Save**. The menu entry uses them.
- Menu entries and versions come from inside the AppImage (including flags
  such as `--no-sandbox`), never by running it.
- **Updates from GitHub** (`owner/name` or link, then **Save**) updates
  managed AppImages that cannot update themselves (Obsidian, Trezor Suite)
  from the newest matching release, verified by GitHub's checksum. Answers are
  cached for 15 minutes. Self-updating ones show **Updates itself**.
- Electron apps such as Cua Spaces publish `resources/app-update.yml`.
  PkgDeck checks it even for unmanaged AppImages and verifies SHA-512. An
  unreadable feed shows unknown, never up to date.

### Administrator access

Admin changes always use the system prompt: polkit on Linux, the standard
dialog on macOS. A terminal sudo login does not carry over. Some Homebrew
casks run `sudo` themselves (such as Docker Desktop removal), so macOS shows a
Homebrew password dialog. Cancel stops that change with a clear error. The
Flatpak and Snap builds manage system packages, not only sandboxed ones. See
[packages and releases](distribution.md) and
[host access and authorization](host-execution.md).
