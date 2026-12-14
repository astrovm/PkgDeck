# Host access and authorization

Run `pkd doctor` to see the package format, architecture and tools found on
your `PATH`. Run `pkd sources` to check supported actions.

## Package formats

PkgDeck manages the host's packages. The app and CLI run as your user.

| Format | How commands reach the host |
| --- | --- |
| Native | Directly |
| AppImage | Directly, excluding programs inside `$APPDIR`. AppRun sets this even after extraction. |
| Classic Snap | Directly, excluding programs inside `$SNAP` |
| Flatpak | Session bus through `org.freedesktop.Flatpak` |

Snap and Flatpak markers take priority over AppImage markers.
[Classic confinement](https://snapcraft.io/docs/explanation/security/snap-confinement/)
requires Snap Store approval for store distribution.

### Flatpak

PkgDeck shares one [host connection](https://docs.flatpak.org/en/latest/flatpak-command-reference.html#flatpak-spawn)
across sources to avoid exhausting the bus proxy. If a connection drops
during startup, it can retry a read. It never retries a change because it
might already have started. Missing host access stops the command.

The bundled APT reader runs in the sandbox. It reads the host's `/var` and
`/run/host/etc/apt`. Changes use the host's `apt-get`. Flatpak runtime
cleanup is unavailable in this format.

## Environment

Commands run from `/` by absolute path with separate arguments. PkgDeck
clears the environment and passes only selected user and session variables,
`PATH` and the C locale. Flatpak reads the host environment once.

- User tools keep your home and XDG directories. Empty and relative `PATH`
  entries are ignored.
- Privileged commands use a fixed system `PATH`.
- The runner excludes library injection variables, `APT_CONFIG`, Python
  paths, Node options and shell startup files.

## Asking for permission

System packages, system Flatpaks, repositories and firmware can require
administrator access. User-level commands bypass the privileged helper.

### One prompt per batch

1. PkgDeck checks each confirmed change against its preview.
2. It starts `pkgdeck-host-runner` once through polkit or sudo.
3. The helper accepts only the approved commands, in order, once each.
   It exits after the batch.

Native packages and classic Snap ship the helper with the executables.
Linux Homebrew uses `libexec`. AppImage starts it through AppRun and
Flatpak through the host portal.

Without the helper, each command needs separate authorization. For example,
PkgDeck runs `/usr/bin/apt-get` through one of these paths.

| Method | Behavior |
| --- | --- |
| `/usr/bin/pkexec --disable-internal-agent` | Desktop prompt. [Exit 126](https://polkit.pages.freedesktop.org/polkit/pkexec.1.html) means cancelled and 127 means denied. KDE can return 127 when you close the prompt. |
| `/usr/bin/sudo -n --` | Requires a current sudo session or a password-free rule. Cannot prompt. |

### Automatic updates

PkgDeck never stores passwords. **Skip the password** creates a rule for
[automatic updates](gui.md#automatic-updates) only. Turning it off removes
the rule. Manual changes still require authorization.

- **Linux**. The helper writes a polkit rule for the requesting user and
  its own root-owned path. It permits `pkgdeck-host-runner --upgrade-only`
  to refresh or update all APT, DNF, Pacman, Zypper, system Flatpak and
  Snap packages. APT uses `--no-remove` unless you allow removals.
- **macOS**. The sudoers entry permits `/usr/sbin/softwareupdate --download --all --no-scan`.
  A root-owned MacPorts installation also permits
  `/opt/local/bin/port -N selfupdate` and `/opt/local/bin/port -N upgrade outdated`.
  The rule allows no wildcards or user environment.

## Locks, cancelling, and failures

| Situation | What happens |
| --- | --- |
| APT is busy | `DPkg::Lock::Timeout=0` reports the lock immediately. PkgDeck never deletes it. |
| APT install or single upgrade | `--no-remove` prevents removals. |
| APT **Update all** | An unprivileged `dist-upgrade` dry run lists installs and removals. A second dry run stops the upgrade if the plan changed or is incomplete. |
| Read cancelled or timed out | The process group stops. Output is capped at 128 KiB per stream and marked if truncated. |
| Cancel before a change starts | The pending change stops. Closing the password prompt leaves the system untouched. |
| Cancel during a write | PkgDeck waits for the package manager, then reports the outcome and cancellation request. Completed changes remain. |

After an interruption or crash, inspect the package manager's state before
retrying. PkgDeck never automatically retries a write, rolls it back or runs
`dpkg --configure -a`.

## Testing

```sh
cargo test --locked -p pkgdeck-core -p pkd
cargo run --locked -p pkd -- doctor
```

Local tests use fake programs. [Podman](development.md#podman-details)
isolates real APT and Homebrew changes. Disposable Ubuntu CI runners test
root refusal, denied access, APT locks and installation through sudo and
polkit. They verify results with `dpkg-query`. Packages exclude `apt-probe`.

Before release, check native prompts and cancellation, the installed Flatpak
bridge and FUSE-mounted AppImages on a real desktop.
