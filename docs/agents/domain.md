# Domain rules

Rules that a change must keep. Each rule links to the maintained text.
Terms are in the [glossary](../../GLOSSARY.md).

## Identity and lookup

- A package is its `PackageId`. Display names never identify packages. See
  [package identity](../shared-engine.md#package-identity).
- A lookup that hits a failed source is `Incomplete`, even if another source
  matched. Do not turn it into `NotFound` or pick the remaining match.
- PkgDeck never invents a value. An unknown version, size or restart need
  stays unknown. Report a percentage only with a known total.

## Reads and writes

| Rule | Counterexample to avoid |
| --- | --- |
| A write is never retried, rolled back or repaired. Only a dropped read can be retried. See [locks, cancelling and failures](../host-execution.md#locks-cancelling-and-failures). | Running `dpkg --configure -a` after a failed install. |
| A refresh never changes packages. The app's **Refresh** never asks for a password. See [sources](../gui.md#sources). | Running a root refresh from the app's update check. `pkd refresh` can need admin rights. |
| A reviewed change runs only against its reviewed plan. A missing, changed or incomplete plan stops the write. See [APT plans](../shared-engine.md#apt-plans). | Reusing a plan from before a refresh. |
| Cancel stops work that has not started. A write that is underway finishes and reports its real result. | Killing `apt-get` on cancel. |
| A cleanup task maps to a reviewed command. See [cleanup](../shared-engine.md#cleanup). | Deleting a path that a backend computed from output. |
| PkgDeck never deletes the APT lock and never restarts the machine. | Removing the lock when APT is busy. |

Not every change needs a review. A single install or update that changes
only that package starts at once. See
[before anything changes](../gui.md#before-anything-changes).

## Host boundary

- Commands run by absolute path with separate arguments and a cleared
  environment. Never build a shell string. See
  [environment](../host-execution.md#environment).
- The app and `pkd` run as the user. A write refuses to start when PkgDeck
  itself runs as root (`refuse_root` in `crates/pkgdeck-core/src/host.rs`).
- Only `pkgdeck-host-runner` gets administrator rights, once per batch, for
  the approved commands in order. See
  [one prompt per batch](../host-execution.md#one-prompt-per-batch).
- PkgDeck never stores a password. The saved approval for automatic updates
  covers only refresh and upgrade. See
  [automatic updates](../host-execution.md#automatic-updates).

## Source exclusions

- An inventory-only source never installs or upgrades. A never-installs
  source only updates what is there. The lists are `inventory_only` and
  `never_installs` in `crates/pkgdeck-core/src/backends/mod.rs`.
- Some sources never wait for new releases, so security fixes are not
  delayed. See [waiting for new releases](../cli.md#waiting-for-new-releases).
- A source ID is the machine vocabulary for `--from` and JSON. A rename
  changes the CLI and its output. Sentences use `display_name`.
- `pkd` [exit codes](../cli.md#exit-codes) and [JSON output](../cli.md#json-output)
  are documented for scripts. Change the docs with the code.

## Unknown

- Whether JSON output follows a versioning policy is unknown.
- Whether old settings keys must stay readable forever is unknown. `Style`
  in `crates/pkgdeck/src/settings.rs` keeps aliases for old names.
