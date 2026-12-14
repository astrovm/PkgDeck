# Package engine

[`pkgdeck-core`](../crates/pkgdeck-core/src/engine.rs) powers both the app
and [`pkd`](cli.md). The engine owns its `Send` backends and runs
synchronously. The app uses worker threads for queries, results and progress.

## Package identity

`PackageId` combines the backend ID, native package name, architecture,
scope and optional remote and native reference. Scope identifies the system,
a user ID or a canonical environment path. Display names never identify packages.

A `Package` carries a summary, optional installed and available version
strings and an update state (`unknown`, `current` or `available`). Each
backend compares its own versions. `PackageDetails` adds a description,
homepage and dependencies.

A `Selector` matches an exact native name. It can restrict backend,
architecture and scope.

| Matches | Result |
| --- | --- |
| A relevant source failed | `Incomplete`, even if another source matched. Selecting a working backend explicitly excludes unrelated failures. |
| None | `NotFound` |
| One distinct identity | That package |
| Several identities | `Ambiguous` with all candidates |

## Backends

Implement `Backend` using documented APIs, structured output and the
[host runner](host-execution.md). Return typed `EngineError` values.
Duplicate registration fails and leaves the original backend in place.

| Method | Contract |
| --- | --- |
| `id`, `capabilities`, `detect` | Identify the manager, supported operations and availability. |
| `search`, `installed` | Return distinct identities from this backend. Installed entries need a version. |
| `details` | Match the requested identity, including scope. |
| `cleanup` | Discover tasks without changing files. |
| `apt_upgrade_plan`, `operation_plan` | Preview an APT full upgrade or a single change. |
| `execute` | Run the approved action, pass cancellation to commands and report progress. |

The engine checks cancellation, registration, capabilities and availability.
A wrong backend, duplicate identity or missing installed version invalidates
that backend's result.

## Queries

- **Partial results**. `search` and `installed` return a sorted `PackageReport`
  with packages, successful sources and individual failures.
- **Streaming**. `search_stream` queries sources in parallel. Each reply
  updates the sorted list. The final result matches `search`. The engine
  reuses the backends afterward.
- **Detection**. With no source filter, `native_engine` detects each manager
  in its worker and omits missing ones. Explicit `--from` queries and the
  app's source list report missing managers. Only successes are cached.
  The GUI reuses an engine for up to a minute. Use `details_reuse` after
  a query and `details` on a fresh engine.
- **Homebrew**. `installed_for_updates`, `installed_for_updates_stream`
  and `installed_for_upgrade` trigger one `brew update` per check, shared
  across formulae and casks. Plain `installed` skips it. A failed fetch
  preserves known packages and reports both sources as incomplete.

## Running changes

`Operation::Refresh` updates a source's lists. `Operation::Upgrade` updates
one installed package.

### APT plans

`UpgradeAll` requires a reviewed dry run. Before `dist-upgrade`, a missing,
changed or incomplete plan stops execution. APT also previews individual
installs, removals and updates. If revalidation changes the plan, the app
asks again. Missing size and restart estimates remain unknown.

### Batches and events

`execute_batch` validates each request and saved plan before execution.
A failed check blocks that transaction. Independent changes continue.
The helper authorizes the batch once. Consecutive APT changes of the same
kind share a transaction.

Each request gets one result in request order. `Started` includes preflight
checks. Progress events carry messages and transfer counts when available.
Report percentages only with a known total. Emit exactly one `Finished`.

Cancellation skips pending requests and reports each as cancelled. A write
already underway finishes with its actual result. Earlier successes remain.

### Cleanup

A task pairs a backend with a fixed key. Map it to a reviewed command,
never arbitrary paths or shell code. Return `Unsupported` if a safe preview
is impossible.

Recheck the plan before running. Container tools can remove a smaller
subset if some items are now in use. Homebrew tolerates files that changed
size or disappeared. Other changes require a fresh review.

## Tests

```sh
cargo test --locked -p pkgdeck-core --test engine
```

In-memory backends exercise identity, selection, malformed responses,
failures, cancellation and event order without touching system packages.
