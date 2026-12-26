---
name: verify-pkgdeck
description: Verify PkgDeck startup, package search and installation, update selection, transaction refusals and source failures with isolated fixtures.
---

# Verify PkgDeck

Choose the rows for the changed behavior. If a change affects both the engine and a client, test both.

On Linux with rootless Podman, run this example from the repository root. Replace `launch` with the flow from the selected row. The command checks each named pass and the final result, so a skipped test or an empty selection fails.

```sh
scripts/container.sh development --exec scripts/verify-flow.sh launch
```

| Behavior | Flow | What the test must establish |
| --- | --- | --- |
| Linux launch | `launch` | The window draws a frame on private Xvfb and signals `PKGDECK_GUI_READY`. An invalid display exits 1 with a display error and no panic or ready signal. |
| CLI search | `cli` | With a synthetic DNF inventory, only the player gets installed version 1.0 and candidate 2.0. Its plugin stays uninstalled. |
| Search and install | `install` | Search for `fire`, retry the source, then install the first result. Firefox ranks above ESR and the fake manager records version 132 without a dialog. |
| Changed install plan | `plan` | A changed native plan returns `PlanChanged` with zero writes. |
| Selective update | `update` | Refresh, uncheck Beta and confirm. Alpha reaches 2 while Beta stays on 1. |
| Partial update results | `partial` | The last streamed report keeps the installed package and the failing source and matches the synchronous query. |
| Failure details | `details` | Open Details for APT. Both messages appear with a single Retry action. |

On macOS, follow the [desktop setup](../../../docs/development.md#macos) and use `scripts/verify-flow.sh cocoa /path/to/pkgdeck` on a disposable test machine with the built app. The command requires all 15 Cocoa launches. An IconServices timeout leaves startup unverified even if the underlying probe exits successfully.

Record the revision, command, named passes, skips and unverified behavior. An exact filter must run one test. The Linux smoke target must run both. Controller fixtures prove package state transitions, and the headless UI checks controls. Neither proves a real system transaction. For actual APT or Homebrew CLI transactions, use `scripts/verify.sh containers --engine podman` in a disposable test environment. For other managers, check the [matching CI job](../../../docs/development.md#ci).

When a fixture or interaction changes, rerun that row and update its expected result from the test assertions. Keep the [workspace checks](../../../docs/development.md#quick-start) for broader regressions.
