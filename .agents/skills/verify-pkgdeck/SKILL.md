---
name: verify-pkgdeck
description: Verify PkgDeck startup, package search and installation, update selection, transaction refusals and source failures with isolated fixtures.
---

# Verify PkgDeck

Choose the rows for the changed behavior. If a change affects both the engine and a client, test both.

On Linux with rootless Podman, run this example from the repository root. Replace everything after `--locked` with the arguments from the selected row.

```sh
scripts/container.sh development --exec cargo test --locked -p pkgdeck --test smoke
```

| Behavior | Arguments after `cargo test --locked` | What the test must establish |
| --- | --- | --- |
| Linux launch | `-p pkgdeck --test smoke` | The window draws a frame on private Xvfb and signals `PKGDECK_GUI_READY`. An invalid display exits 1 with a display error and no panic or ready signal. |
| CLI search | `-p pkd --test commands native_search_uses_installed_inventory_for_package_actions -- --exact` | With a synthetic DNF inventory, only the player gets installed version 1.0 and candidate 2.0. Its plugin stays uninstalled. |
| Search and install | `-p pkgdeck --test app search_debounces_ranks_and_installs -- --exact` | Search for `fire`, retry the source, then install the first result. Firefox ranks above ESR and the fake manager records version 132 without a dialog. |
| Changed install plan | `-p pkgdeck-core --test engine_flows a_batch_rechecks_unreviewed_or_changed_plans_before_authorization -- --exact` | A changed native plan returns `PlanChanged` with zero writes. |
| Selective update | `-p pkgdeck --test app refresh_still_allows_checked_updates_after_checking -- --exact` | Refresh, uncheck Beta and confirm. Alpha reaches 2 while Beta stays on 1. |
| Partial update results | `-p pkgdeck-core --test engine an_update_check_stream_keeps_installed_rows_and_source_failures -- --exact` | The last streamed report keeps the installed package and the failing source and matches the synchronous query. |
| Failure details | `-p pkgdeck --test ui a_source_that_failed_twice_shows_once_with_both_reasons -- --exact` | Open Details for APT. Both messages appear with a single Retry action. |

On macOS, follow the [desktop setup](../../../docs/development.md#macos) and use `bash scripts/tests/macos-gui.sh /path/to/pkgdeck` on a disposable test machine with the built app. Require the final `Installed Cocoa startup passed` line. An IconServices timeout can exit successfully before launching the app.

Record the revision, command, named passes, skips and unverified behavior. An exact filter must run one test. The Linux smoke target must run both. Controller fixtures prove package state transitions, and the headless UI checks controls. Neither proves a real system transaction. For actual APT or Homebrew CLI transactions, use `scripts/verify.sh containers --engine podman` in a disposable test environment. For other managers, check the [matching CI job](../../../docs/development.md#ci).

When a fixture or interaction changes, rerun that row and update its expected result from the test assertions. Keep the [workspace checks](../../../docs/development.md#quick-start) for broader regressions.
