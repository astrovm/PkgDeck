use super::*;

/// Most search results the list shows. A short query can match tens of
/// thousands of packages, and laying them all out froze the window.
pub(super) const SEARCH_ROW_LIMIT: usize = 500;
/// Keep only the best [`SEARCH_ROW_LIMIT`] matches, ranked like the list
/// ranks them, and return how many there were.
pub(super) fn keep_best_matches(report: &mut PackageReport, query: &str) -> usize {
    let total = report.packages.len();
    if total > SEARCH_ROW_LIMIT {
        rank_search_matches(&mut report.packages, query);
        report.packages.truncate(SEARCH_ROW_LIMIT);
    }
    total
}

pub(super) fn local_input_path(input: &str) -> Result<PathBuf, String> {
    let input = input.trim();
    let path = if let Some(encoded) = input.strip_prefix("file://") {
        let encoded = encoded
            .strip_prefix("localhost/")
            .map_or(encoded, |rest| rest);
        let encoded = if input.starts_with("file://localhost/") {
            format!("/{encoded}")
        } else {
            encoded.to_owned()
        };
        if !encoded.starts_with('/') {
            return Err("Only local file URLs are supported.".into());
        }
        let mut bytes = Vec::with_capacity(encoded.len());
        let mut chars = encoded.as_bytes().iter().copied();
        while let Some(byte) = chars.next() {
            if byte == b'%' {
                let high = chars.next().and_then(|value| (value as char).to_digit(16));
                let low = chars.next().and_then(|value| (value as char).to_digit(16));
                let (Some(high), Some(low)) = (high, low) else {
                    return Err("This file link is not encoded correctly.".into());
                };
                let decoded = ((high << 4) | low) as u8;
                if decoded == 0 {
                    return Err("This file link contains invalid characters.".into());
                }
                bytes.push(decoded);
            } else {
                bytes.push(byte);
            }
        }
        String::from_utf8(bytes)
            .map_err(|_| "This file link contains invalid characters.".to_owned())?
    } else if input.contains("://") {
        return Err("Unsupported link. Use an HTTPS package or repository link.".into());
    } else {
        input.to_owned()
    };
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err("Choose an absolute local file path.".into());
    }
    Ok(path)
}

/// Extract a local filesystem path from a `file://` URL or an absolute path.
pub(super) fn local_file_url(url: &str) -> Option<PathBuf> {
    if let Some(path) = url.strip_prefix("file://") {
        path.starts_with('/').then(|| PathBuf::from(path))
    } else if !url.contains("://") && url.starts_with('/') {
        Some(PathBuf::from(url))
    } else {
        None
    }
}

/// A Type 2 AppImage, whatever its file is called.
pub(super) fn is_appimage(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut header = [0_u8; 11];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|()| header.starts_with(b"\x7fELF") && &header[8..11] == b"AI\x02")
}
/// An opened package that has nothing more to say than its own fields.
pub(super) fn opened_payload(package: Package) -> Payload {
    Payload::OpenPackage(Box::new(PackageDetails {
        description: String::new(),
        homepage: package.homepages.first().cloned(),
        dependencies: vec![],
        package,
        data: None,
    }))
}
/// An opened file or link, with the copy already installed, if any, so its
/// page can offer an update or a reinstall instead of an install.
pub(super) fn inspect_open_input(
    input: &str,
    cancel: &Cancellation,
) -> Result<Payload, EngineError> {
    inspect_open_input_with(input, cancel, pkgdeck_core::installed_copy::locate)
}
pub(super) fn inspect_open_input_with(
    input: &str,
    cancel: &Cancellation,
    locate: impl FnOnce(&mut PackageId, &Cancellation) -> Option<String>,
) -> Result<Payload, EngineError> {
    let mut payload = inspect_open_file(input, cancel)?;
    if let Payload::OpenPackage(details) = &mut payload {
        let package = &mut details.package;
        if package.id.backend != "appimage" && package.installed_version.is_none() {
            package.installed_version = locate(&mut package.id, cancel);
        }
    }
    Ok(payload)
}
pub(super) fn inspect_open_file(
    input: &str,
    cancel: &Cancellation,
) -> Result<Payload, EngineError> {
    if let Some(url) = input.strip_prefix("flatpak+") {
        return pkgdeck_core::flatpak_ref::inspect(url, cancel).map(opened_payload);
    }
    if input.starts_with("https://") {
        if repository_input::supported(input) {
            return repository_input::inspect(input, cancel).map(Payload::OpenRepository);
        }
        if input
            .split(['?', '#'])
            .next()
            .is_some_and(|url| url.ends_with(".flatpakref"))
        {
            return pkgdeck_core::flatpak_ref::inspect(input, cancel).map(opened_payload);
        }
        return pkgdeck_core::artifact::inspect(input, cancel).map(opened_payload);
    }
    let path = local_input_path(input).map_err(|reason| EngineError::InvalidResponse {
        backend: "open".into(),
        reason,
    })?;
    if repository_input::supported(&path.to_string_lossy()) {
        return repository_input::inspect(&path.to_string_lossy(), cancel)
            .map(Payload::OpenRepository);
    }
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let package = match extension {
        _ if extension.eq_ignore_ascii_case("appimage") || is_appimage(&path) => {
            use pkgdeck_core::engine::Backend;
            AppImage::native()
                .search(&path.to_string_lossy(), cancel)
                .and_then(|mut packages| packages.pop().ok_or(EngineError::NotFound))
        }
        "deb" => {
            return pkgdeck_core::local_deb::inspect_details(&path, cancel)
                .map(|details| Payload::OpenPackage(Box::new(details)));
        }
        "flatpakref" => pkgdeck_core::flatpak_ref::inspect(&path.to_string_lossy(), cancel),
        _ => pkgdeck_core::artifact::inspect(&path.to_string_lossy(), cancel),
    };
    package.map(opened_payload)
}
/// Resolve the cask a macOS app row names through the real Homebrew Casks
/// source, as `pkd install --from homebrew-cask` does, and preview installing
/// it. Only a plan that adopts this very copy is offered: an installed cask,
/// or an install that would add a second copy elsewhere, is refused.
pub(super) fn plan_adoption(
    engine: &mut Engine,
    app: &Package,
    cancel: &Cancellation,
) -> Result<Payload, EngineError> {
    if app.id.backend == "appimage" {
        return plan_appimage_adoption(engine, app, cancel);
    }
    const CASK: &str = "homebrew-cask";
    let refuse = |reason: String| EngineError::Refused {
        backend: CASK.into(),
        refusal: Refusal::Explained(format!("{reason} Nothing was changed.")),
    };
    let token = app
        .adopt_with
        .as_deref()
        .filter(|_| app.id.backend == "macos-apps")
        .ok_or(EngineError::NotFound)?;
    let report = engine.lookup_for_mutation(token, cancel);
    if cancel.requested() {
        return Err(EngineError::Cancelled);
    }
    let id = report.select(&Selector {
        name: token.into(),
        backend: Some(CASK.into()),
        architecture: None,
        scope: None,
    })?;
    let cask = report
        .packages
        .into_iter()
        .find(|package| package.id == id)
        .ok_or(EngineError::NotFound)?;
    let name = if app.display_name.is_empty() {
        token
    } else {
        app.display_name.as_str()
    };
    if cask.installed_version.is_some() {
        return Err(refuse(format!(
            "Homebrew already has the {token} cask installed, so it can't take over this copy of {name}."
        )));
    }
    let operation = Operation::Install(cask.id.clone());
    let plan = engine.plan_operation(&operation, cancel)?;
    let same = |a: &std::path::Path, b: &std::path::Path| {
        a == b
            || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
    };
    match plan {
        Some(plan)
            if plan
                .adopts
                .as_deref()
                .is_some_and(|adopted| same(adopted, std::path::Path::new(&app.id.name))) =>
        {
            Ok(Payload::AdoptionPreview(
                Box::new(cask),
                operation,
                Box::new(plan),
            ))
        }
        _ => Err(refuse(format!(
            "The {token} cask would install another copy instead of managing {}.",
            app.id.name
        ))),
    }
}
/// Preview PkgDeck taking over an AppImage installed some other way: the
/// file moves into PkgDeck's folder and gets PkgDeck's own menu entry. The
/// AppImage source plans the move, and checks it again before it happens.
pub(super) fn plan_appimage_adoption(
    engine: &mut Engine,
    app: &Package,
    cancel: &Cancellation,
) -> Result<Payload, EngineError> {
    if app.adopt_with.as_deref() != Some("appimage") {
        return Err(EngineError::NotFound);
    }
    let mut report = engine.lookup_for_mutation(&app.id.name, cancel);
    if let Some(failure) = report.failures.pop() {
        return Err(failure.error);
    }
    let mut package = report
        .packages
        .into_iter()
        .find(|package| package.id.backend == "appimage" && package.id.name == app.id.name)
        .ok_or(EngineError::NotFound)?;
    // The lookup supplies the install identity. Keep the name the person
    // saw when choosing Manage, even if that page is already closed.
    if !app.display_name.is_empty() {
        package.display_name.clone_from(&app.display_name);
    }
    let operation = Operation::Install(package.id.clone());
    match engine.plan_operation(&operation, cancel)? {
        Some(plan) if plan.adopts.is_some() => Ok(Payload::AdoptionPreview(
            Box::new(package),
            operation,
            Box::new(plan),
        )),
        _ => Err(EngineError::Refused {
            backend: "appimage".into(),
            refusal: Refusal::Explained(format!(
                "{} isn't installed some other way anymore. Nothing was changed.",
                app.id.name
            )),
        }),
    }
}
pub(super) fn is_update_row(package: &Package) -> bool {
    matches!(
        package.update,
        UpdateAvailability::Available | UpdateAvailability::KeptBack
    )
}

pub(super) fn drop_missing_tool_failures(failures: &mut Vec<BackendFailure>, multi_source: bool) {
    if !multi_source {
        return;
    }
    failures.retain(|failure| {
        !matches!(
            &failure.error,
            EngineError::Unavailable { reason, .. }
                if pkgdeck_core::backends::is_missing_tool_reason(reason)
        )
    });
}

pub(super) fn execute(
    engine: &mut Engine,
    job: Job,
    cancel: &Cancellation,
    send: &mut dyn FnMut(Reply),
) {
    pub(super) fn filter_updates(report: &mut PackageReport) {
        report.packages.retain(is_update_row);
    }
    // The Installed view filters client-side by substring; other views
    // ignore the query so stale field text never narrows them. Failures
    // are preserved so partial results stay visible.
    pub(super) fn filter_installed(report: &mut PackageReport, query: &str) {
        if !query.trim().is_empty() {
            let needle = query.trim().to_lowercase();
            report.packages.retain(|p| {
                p.id.name.to_lowercase().contains(&needle)
                    || p.summary.to_lowercase().contains(&needle)
            });
        }
    }
    let result = match job {
        Job::OpenInput(input) => inspect_open_input(&input, cancel),
        Job::Repositories(_) | Job::ImportRepository(_) => Err(EngineError::NotFound),
        Job::ManifestExport(path, selected) => {
            let installed = engine.installed(cancel);
            if installed.failures.is_empty() {
                manifest::export(&installed.packages, &selected)
                    .and_then(|document| {
                        manifest::write_new(&path, &document)?;
                        Ok(Payload::ManifestExport(document.packages.len()))
                    })
                    .map_err(|error| {
                        EngineError::Execution(ExecutionError::Invalid(error.to_string()))
                    })
            } else {
                Err(EngineError::Execution(ExecutionError::Invalid(
                    "some package sources could not be read; retry the export".into(),
                )))
            }
        }
        Job::ManifestPreview(path) => manifest::read(&path)
            .and_then(|document| manifest::inspect(engine, &document, cancel))
            .map(Payload::ManifestPreview)
            .map_err(|error| EngineError::Execution(ExecutionError::Invalid(error.to_string()))),
        Job::BackgroundUpdates(_) => {
            let mut report = engine.installed_for_updates(cancel);
            drop_missing_tool_failures(&mut report.failures, true);
            filter_updates(&mut report);
            Ok(Payload::BackgroundUpdates(report))
        }
        Job::CheckUpdates { operations, .. } => {
            // Index-only sources still need a fresh check. Sources with a
            // refresh operation fetch below, so don't fetch them twice.
            let refreshing: Vec<_> = operations
                .iter()
                .map(|op| op.backend().to_owned())
                .collect();
            let mut failures = engine.refresh_update_indexes(&refreshing, cancel);
            let ran = batch(engine, &operations, vec![], cancel, &mut |reply| {
                if let Reply::ProgressEvent(Event::Finished {
                    operation,
                    result: Err(error),
                }) = &reply
                {
                    failures.push(BackendFailure {
                        backend: operation.backend().to_owned(),
                        error: error.clone(),
                    });
                }
                send(reply);
            });
            if cancel.requested() {
                Ok(Payload::Batch(ran))
            } else {
                send(Reply::Progress("Checking for updates…".into()));
                let mut report = engine.installed(cancel);
                if cancel.requested() {
                    Ok(Payload::Batch(ran))
                } else {
                    // A cached index can still be read after its refresh failed.
                    // Preserve that failure instead of claiming a fresh check.
                    report
                        .successful_sources
                        .retain(|source| !failures.iter().any(|f| &f.backend == source));
                    report
                        .failures
                        .retain(|failure| !failures.iter().any(|f| f.backend == failure.backend));
                    report.failures.extend(failures);
                    // A missing tool isn't a failed check. Broken installs and real errors stay.
                    report.failures.retain(|failure| {
                        !matches!(&failure.error, EngineError::Unavailable { reason, .. }
                            if pkgdeck_core::backends::is_missing_tool_reason(reason))
                    });
                    filter_updates(&mut report);
                    Ok(Payload::CheckedUpdates(Box::new(report), ran))
                }
            }
        }
        Job::Load(view, query) => {
            let multi_source = engine.source_ids().len() > 1;
            if view == "Sources" {
                Ok(Payload::Sources(engine.discover(cancel)))
            } else if view == "Clean" {
                send(Reply::Asked(engine.source_ids()));
                let mut send_partial = |mut partial: CleanupReport| {
                    drop_missing_tool_failures(&mut partial.failures, multi_source);
                    send(Reply::CleanupPartial(partial));
                };
                let mut report = engine.cleanup_stream(cancel, &mut send_partial);
                drop_missing_tool_failures(&mut report.failures, multi_source);
                Ok(Payload::Cleanup(report))
            } else if view == "Search" {
                // Stream cumulative partials so fast backends render while
                // slow ones still query; the terminal emission below carries
                // the same deterministic report as a synchronous query.
                send(Reply::Asked(engine.source_ids()));
                let mut send_partial = |mut partial: PackageReport| {
                    drop_missing_tool_failures(&mut partial.failures, multi_source);
                    partial.packages.retain(|p| !unverified_search_offer(p));
                    send(Reply::Matches(keep_best_matches(&mut partial, &query)));
                    send(Reply::Partial(partial));
                };
                let mut report = engine.search_stream(&query, cancel, &mut send_partial);
                drop_missing_tool_failures(&mut report.failures, multi_source);
                report.packages.retain(|p| !unverified_search_offer(p));
                send(Reply::Matches(keep_best_matches(&mut report, &query)));
                Ok(Payload::Packages(report))
            } else {
                // Installed and Updates stream like Search so rows appear
                // while slow backends still query. Every partial carries
                // the same view filter as the terminal report below.
                // Upgrade gating still waits for the terminal report with
                // complete failures (see apply); partials only fill rows.
                send(Reply::Asked(engine.source_ids()));
                let mut send_partial = |mut partial: PackageReport| {
                    drop_missing_tool_failures(&mut partial.failures, multi_source);
                    if view == "Updates" {
                        filter_updates(&mut partial);
                    } else {
                        filter_installed(&mut partial, &query);
                    }
                    send(Reply::Partial(partial))
                };
                let mut report = if view == "Updates" {
                    // Homebrew's outdated flag is the local tap. Fetch it
                    // before listing, or a new cask (including PkgDeck) never
                    // appears. Other sources still stream while that runs.
                    engine.installed_for_updates_stream(cancel, &mut send_partial)
                } else {
                    engine.installed_stream(cancel, &mut send_partial)
                };
                drop_missing_tool_failures(&mut report.failures, multi_source);
                send(Reply::Inventory(report.clone(), view == "Updates"));
                if view == "Updates" {
                    filter_updates(&mut report);
                } else {
                    filter_installed(&mut report, &query);
                }
                Ok(Payload::Packages(report))
            }
        }
        Job::RetrySource(view, query, source) => {
            if view == "Sources" {
                Ok(Payload::RetrySources(source, engine.discover(cancel)))
            } else if view == "Clean" {
                Ok(Payload::RetryCleanup(source, engine.cleanup(cancel)))
            } else {
                let mut report = if view == "Search" {
                    engine.search(&query, cancel)
                } else if view == "Updates" {
                    engine.installed_for_updates(cancel)
                } else {
                    engine.installed(cancel)
                };
                if view == "Updates" {
                    filter_updates(&mut report);
                } else if view == "Installed" {
                    filter_installed(&mut report, &query);
                } else {
                    report.packages.retain(|p| !unverified_search_offer(p));
                    keep_best_matches(&mut report, &query);
                }
                Ok(Payload::RetryPackages(source, report))
            }
        }
        Job::RetryFailedUpdates(sources) | Job::RefreshSources(sources) => {
            let mut report = engine.installed_for_updates(cancel);
            filter_updates(&mut report);
            Ok(Payload::RetryFailedUpdates(sources, report))
        }
        Job::Details(id) => engine
            .details(&id, cancel)
            .map(|d| Payload::Details(Box::new(d))),
        Job::PlanUpgrade(operations, count, rows) => {
            if operations.iter().any(|operation| {
                matches!(operation, Operation::UpgradeAll { backend } if backend == "apt")
            }) {
                engine
                    .plan_apt_upgrade(cancel)
                    .map(|plan| Payload::UpgradePreview(operations, count, Some(plan), rows))
            } else {
                Ok(Payload::UpgradePreview(operations, count, None, rows))
            }
        }
        Job::PlanOperation(operation, opened) => engine
            .plan_operation(&operation, cancel)
            .map(|plan| Payload::OperationPreview(operation, plan.map(Box::new), opened)),
        Job::PlanAdoption(app) => plan_adoption(engine, &app, cancel),
        Job::PlanAdoptAll(apps) => {
            let mut plans = Vec::new();
            let mut skipped = Vec::new();
            for app in apps {
                if cancel.requested() {
                    return send(Reply::Done(Err(EngineError::Cancelled)));
                }
                match plan_appimage_adoption(engine, &app, cancel) {
                    Ok(Payload::AdoptionPreview(package, operation, plan)) => {
                        plans.push((*package, operation, plan))
                    }
                    _ => skipped.push(app.display_name.clone()),
                }
            }
            Ok(Payload::AdoptAllPreview(plans, skipped))
        }
        Job::PlanCleanAll(operations) => {
            let mut items = engine.cleanup(cancel).items;
            // App data reviewed on its page isn't on the Clean page.
            for operation in &operations {
                if let Operation::Clean(id) = operation {
                    if is_data_key(&id.key) && !items.iter().any(|item| item.id == *id) {
                        if let Ok(item) = engine.cleanup_plan(id, cancel) {
                            items.push(item);
                        }
                    }
                }
            }
            Ok(Payload::CleanPreview(operations, items))
        }
        Job::PlanCleanup(id) => engine.cleanup_plan(&id, cancel).map(Payload::CleanupPlan),
        Job::UpgradeAll(operations, _) | Job::CleanAll(operations) => {
            Ok(run_batch(engine, &operations, Vec::new(), cancel, send))
        }
        Job::AutoClean {
            caches,
            worktrees,
            preferences,
        } => {
            let items: Vec<_> = engine
                .cleanup(cancel)
                .items
                .into_iter()
                .filter(|item| {
                    preferences.includes_item(item)
                        && ((caches && item.automatic())
                            || (worktrees
                                && item.kind == CleanupKind::Worktree
                                && item.id.backend == "projects"))
                })
                .collect();
            let operations: Vec<_> = items
                .iter()
                .map(|item| Operation::Clean(item.id.clone()))
                .collect();
            let started_at = epoch_seconds();
            let ended = match operations.is_empty() {
                true => vec![],
                false => batch(engine, &operations, Vec::new(), cancel, send).ended(),
            };
            let tasks: Vec<_> = items
                .into_iter()
                .zip(ended)
                .map(|(item, (outcome, kept))| (item, outcome, kept))
                .collect();
            let finished =
                |(_, outcome, _): &&(CleanupItem, Outcome, _)| *outcome == Outcome::Finished;
            Ok(Payload::AutoCleaned {
                cleaned: tasks.iter().filter(finished).count(),
                failed: tasks
                    .iter()
                    .filter(|(_, outcome, _)| *outcome == Outcome::Failed)
                    .count(),
                bytes: tasks
                    .iter()
                    .filter(finished)
                    .filter_map(|(item, ..)| item.bytes)
                    .sum(),
                tasks,
                started_at,
            })
        }
        Job::RetryCleans(items) => {
            // Each runs as it was reviewed, however long ago that was.
            for item in &items {
                engine.remember_cleanup_plan(item.clone());
            }
            let operations = Job::RetryCleans(items.clone()).operations();
            let ran = batch(engine, &operations, Vec::new(), cancel, send);
            Ok(Payload::RetriedCleans(items, ran))
        }
        Job::AutoUpgrade(operations, removals) => {
            // Nobody reviews this run. Unless removals are allowed, APT goes
            // ahead only when its dry run removes nothing; otherwise it waits
            // for Update all.
            let apt = |op: &Operation| matches!(op, Operation::UpgradeAll { backend } if backend == "apt");
            let held = if operations.iter().any(apt) {
                match engine.plan_apt_upgrade(cancel).and_then(|plan| {
                    plan.check_no_downgrades()?;
                    Ok(plan)
                }) {
                    Ok(plan) if removals || plan.removals.is_empty() => None,
                    Ok(plan) => Some(Held::said(format!(
                        "Not updated automatically: it would remove {} {}. Review it with Update all.",
                        plan.removals.len(),
                        if plan.removals.len() == 1 { "package" } else { "packages" }
                    ))),
                    Err(error) => Some(Held {
                        shown: plain_error(&error, Some("apt"), false),
                        kept: kept_reason(&error, "apt"),
                    }),
                }
            } else {
                None
            };
            let held: Vec<_> = held
                .map(|reason| {
                    operations
                        .iter()
                        .filter(|op| apt(op))
                        .map(|op| (op.clone(), reason.clone()))
                        .collect()
                })
                .unwrap_or_default();
            Ok(run_batch(engine, &operations, held, cancel, send))
        }
        Job::Write(op, ..) => engine
            .execute(&op, cancel, &mut |event| {
                if let Event::Progress { progress, .. } = &event {
                    send(Reply::Progress(match progress {
                        Progress::Message(message) => message.clone(),
                        Progress::Transfer { completed, total } => match total {
                            Some(total) => format!("Transferring {completed} of {total}…"),
                            None => format!("Transferring {completed}…"),
                        },
                        Progress::Package(name) => format!("Updating {name}…"),
                    }));
                }
                if !matches!(
                    &event,
                    Event::Progress {
                        progress: Progress::Message(_),
                        ..
                    }
                ) {
                    send(Reply::ProgressEvent(event));
                }
            })
            .map(|outcome| match firmware_note(std::slice::from_ref(&op)) {
                Some(note) => Payload::Batch(Batch {
                    noun: "updates",
                    steps: vec![Ended {
                        title: operation_title(&op),
                        outcome: Outcome::Finished,
                        said: if outcome.cancellation_deferred {
                            Said::KeptAfterCancel
                        } else {
                            Said::Completed
                        },
                        kept: None,
                        blamed: false,
                    }],
                    note: Some(note),
                }),
                None => Payload::Written(outcome),
            }),
    };
    send(Reply::Done(result));
}

/// Whether `job`'s cask updates run with one `brew`: someone started them and
/// can answer the one password dialog that lets them all finish. Automatic
/// updates and sudo mode have no dialog, and go on as they did.
pub(super) fn joins_cask_updates(job: &Job, authorization: Authorization) -> bool {
    matches!(job, Job::UpgradeAll(..)) && matches!(authorization, Authorization::Polkit)
}
/// Why a change in a batch is held back: what PkgDeck shows, and what
/// Activity keeps, which never holds what a tool printed.
#[derive(Clone, Debug)]
pub(super) struct Held {
    pub(super) shown: String,
    pub(super) kept: String,
}
impl Held {
    /// A reason in PkgDeck's own words, shown and kept the same.
    pub(super) fn said(reason: String) -> Self {
        Self {
            kept: reason.clone(),
            shown: reason,
        }
    }
}
/// Run a confirmed batch and summarize it. `held` changes are reported as
/// failed with their reason and never run.
pub(super) fn run_batch(
    engine: &mut Engine,
    operations: &[Operation],
    held: Vec<(Operation, Held)>,
    cancel: &Cancellation,
    send: &mut dyn FnMut(Reply),
) -> Payload {
    Payload::Batch(batch(engine, operations, held, cancel, send))
}
/// Run `operations` in order, skipping `held` ones with their reason.
pub(super) fn batch(
    engine: &mut Engine,
    operations: &[Operation],
    held: Vec<(Operation, Held)>,
    cancel: &Cancellation,
    send: &mut dyn FnMut(Reply),
) -> Batch {
    let runnable: Vec<_> = operations
        .iter()
        .filter(|op| !held.iter().any(|(held, _)| held == *op))
        .cloned()
        .collect();
    let ran = engine.execute_batch(&runnable, cancel, &mut |event| {
        if let Event::Progress {
            operation,
            progress: Progress::Message(message),
        } = &event
        {
            send(Reply::Progress(format!(
                "{}: {message}",
                operation_title(operation)
            )));
        }
        if !matches!(
            &event,
            Event::Progress {
                progress: Progress::Message(_),
                ..
            }
        ) {
            send(Reply::ProgressEvent(event));
        }
    });
    let mut ran = ran.into_iter();
    let results: Vec<Result<OperationOutcome, (EngineError, Option<Held>)>> = operations
        .iter()
        .map(|op| match held.iter().find(|(held, _)| held == op) {
            Some((_, reason)) => Err((EngineError::Cancelled, Some(reason.clone()))),
            None => ran
                .next()
                .unwrap_or(Err(EngineError::Cancelled))
                .map_err(|error| (error, None)),
        })
        .collect();
    let noun = if operations
        .iter()
        .all(|op| matches!(op, Operation::Clean(_)))
    {
        "cleanup tasks"
    } else if operations
        .iter()
        .all(|op| matches!(op, Operation::Refresh { .. }))
    {
        "source refreshes"
    } else {
        "updates"
    };
    let mut steps: Vec<Ended> = Vec::new();
    let mut failure_output = Vec::new();
    for (operation, result) in operations.iter().zip(results) {
        if let Err((error, None)) = &result {
            if let Some(output) = raw_failure_output(error) {
                failure_output.push(format!("{}\n{output}", operation_title(operation)));
            }
            if let Operation::Upgrade(id) = operation {
                if cask_needed_password(error, Some(&id.backend)) {
                    send(Reply::NeedsPassword(id.clone()));
                }
            }
        }
        let (outcome, kept) = match &result {
            Ok(_) => (Outcome::Finished, None),
            Err((_, Some(reason))) => (Outcome::Failed, Some(reason.kept.clone())),
            Err((error, None)) => ended_by(error, operation.backend()),
        };
        // A held change didn't run.
        let blamed = matches!(&result, Err((error, None)) if error.blames_change());
        let said = match result {
            Ok(outcome) if outcome.cancellation_deferred => Said::KeptAfterCancel,
            Ok(_) => Said::Completed,
            Err((_, Some(reason))) => Said::Because(reason.shown),
            Err((
                EngineError::Refused {
                    refusal: Refusal::Building,
                    ..
                },
                None,
            )) => Said::Because(WAITS_FOR_BUILD.into()),
            // The App Store explains a denial its own way, whatever the
            // permission option is.
            Err((error, None)) if is_denied(&error) && operation.backend() != "mas" => Said::Denied,
            Err((error, None)) => {
                Said::Because(plain_error(&error, Some(operation.backend()), false))
            }
        };
        steps.push(Ended {
            title: operation_title(operation),
            outcome,
            said,
            kept,
            blamed,
        });
    }
    if !failure_output.is_empty() {
        send(Reply::FailureOutput(failure_output.join("\n\n")));
    }
    Batch {
        noun,
        steps,
        note: firmware_note(operations),
    }
}
/// How a change `error` stopped ended, as Activity keeps it. A cleanup task
/// waiting for a build, or left alone because it changed since it was
/// reviewed, didn't fail.
pub(super) fn ended_by(error: &EngineError, backend: &str) -> (Outcome, Option<String>) {
    match error {
        EngineError::Cancelled => (Outcome::Cancelled, None),
        EngineError::Refused {
            refusal: Refusal::Building,
            ..
        } => (Outcome::Waiting, Some(WAITS_FOR_BUILD.into())),
        EngineError::Refused {
            refusal: refusal @ Refusal::CleanupChanged,
            ..
        } => (Outcome::Skipped, Some(refusal.to_string())),
        error => (Outcome::Failed, Some(kept_reason(error, backend))),
    }
}
/// A firmware update may need a restart before it takes effect.
pub(super) fn firmware_note(operations: &[Operation]) -> Option<&'static str> {
    operations
        .iter()
        .any(|op| matches!(op, Operation::Upgrade(id) if id.backend == "fwupd"))
        .then_some("Firmware: Restart or shut down the device if the update asked for it.")
}

/// The upgrade-only helper mode the saved approval covers, for automatic
/// runs only. Changes the person starts, Update all included, keep the
/// reviewed mode and its password prompt.
pub(super) fn batch_mode(job: &Job) -> Option<pkgdeck_core::batch::BatchMode> {
    match job {
        Job::AutoUpgrade(_, removals) => Some(pkgdeck_core::batch::BatchMode::UpgradeOnly {
            removals: *removals,
        }),
        _ => None,
    }
}
/// Why saving or removing the system update approval failed, in a sentence.
pub(super) fn approval_error(error: &ExecutionError) -> String {
    match error {
        ExecutionError::AuthorizationCancelled => "The password prompt was cancelled.".into(),
        ExecutionError::AuthorizationDenied => {
            "Your password wasn't accepted, so nothing changed.".into()
        }
        ExecutionError::Disabled(reason) | ExecutionError::Invalid(reason) => reason.clone(),
        ExecutionError::Failed(completion) => {
            let stderr = String::from_utf8_lossy(&completion.stderr);
            stderr
                .lines()
                .rev()
                .map(|line| line.trim().trim_start_matches("pkgdeck-host-runner: "))
                .find(|line| !line.is_empty())
                .map_or_else(
                    || "PkgDeck's helper could not save the setting.".into(),
                    str::to_owned,
                )
        }
        other => other.to_string(),
    }
}
