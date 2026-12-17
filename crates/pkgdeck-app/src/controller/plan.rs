use super::*;

/// Update all: one command for each source that can update everything at
/// once, and one update per package for sources that can't (rustup, Nix,
/// firmware, ...). Progress still names each package: sources report which
/// one they are on (see `Progress::Package`).
pub(super) fn upgrade_plan(packages: &[Package]) -> Vec<Operation> {
    // A source with a release still waiting updates the others one by one,
    // since updating the whole source would bring that release along.
    let waiting: std::collections::BTreeSet<&str> = packages
        .iter()
        .filter(|p| p.installed_version.is_some() && p.update == UpdateAvailability::Available)
        .filter(|p| p.waiting())
        .map(|p| p.id.backend.as_str())
        .collect();
    let (each, whole): (Vec<_>, Vec<_>) =
        packages.iter().filter(|p| p.update_ready()).partition(|p| {
            pkgdeck_core::backends::per_package_upgrades(&p.id.backend)
                || waiting.contains(p.id.backend.as_str())
        });
    let backends: std::collections::BTreeSet<_> =
        whole.iter().map(|p| p.id.backend.clone()).collect();
    // A package listed twice is still updated once, in list order.
    let mut seen = std::collections::BTreeSet::new();
    backends
        .into_iter()
        .map(|backend| Operation::UpgradeAll { backend })
        .chain(
            each.into_iter()
                .filter(|p| seen.insert(&p.id))
                .map(|p| Operation::Upgrade(p.id.clone())),
        )
        .collect()
}
/// Whether this is an update that already failed at the version it would
/// go to now.
pub(super) fn failed_before(
    operation: &Operation,
    packages: &[Package],
    failed: &FailedUpdates,
) -> bool {
    failed_at_its_version(operation, packages, |id, version| failed.skips(id, version))
}
/// Whether `failed` says so of the version this update would go to now.
pub(super) fn failed_at_its_version(
    operation: &Operation,
    packages: &[Package],
    failed: impl Fn(&PackageId, &str) -> bool,
) -> bool {
    let Operation::Upgrade(id) = operation else {
        return false;
    };
    packages
        .iter()
        .find(|package| package.id == *id)
        .is_some_and(|package| failed(id, cask_version(package)))
}
/// Update all leaves out updates that failed before, so one broken update
/// doesn't fail every run. When nothing else is left it tries them again:
/// that's what the person asked for.
pub(super) fn without_failed(
    operations: Vec<Operation>,
    packages: &[Package],
    failed: &FailedUpdates,
) -> Vec<Operation> {
    let kept: Vec<Operation> = operations
        .iter()
        .filter(|operation| !failed_before(operation, packages, failed))
        .cloned()
        .collect();
    if kept.is_empty() {
        operations
    } else {
        kept
    }
}
/// Update selected leaves out releases still waiting. When nothing else is
/// selected it goes ahead: that's what the person asked for.
pub(super) fn without_waiting(operations: Vec<Operation>, packages: &[Package]) -> Vec<Operation> {
    let waiting = |operation: &Operation| {
        package_target(operation).is_some_and(|id| {
            packages
                .iter()
                .any(|package| package.id == *id && package.waiting())
        })
    };
    if operations.iter().all(waiting) {
        operations
    } else {
        operations
            .into_iter()
            .filter(|operation| !waiting(operation))
            .collect()
    }
}
/// [`upgrade_plan`] for an automatic run, which only downloads macOS
/// updates, with the one command the saved approval names. Casks update
/// one at a time, so one that needs the password stops only itself, and
/// those that needed it before wait for a newer version, like any update
/// that failed twice.
pub(super) fn automatic_plan(
    packages: &[Package],
    needs_password: &NeedsPassword,
    failed: &FailedUpdates,
) -> Vec<Operation> {
    let mut seen = std::collections::BTreeSet::new();
    let casks: Vec<Operation> = packages
        .iter()
        .filter(|p| p.id.backend == "homebrew-cask")
        .filter(|p| p.update_ready())
        .filter(|p| !needs_password.skips(&p.id.name, cask_version(p)))
        .filter(|p| seen.insert(&p.id))
        .map(|p| Operation::Upgrade(p.id.clone()))
        .collect();
    let mut operations: Vec<Operation> = upgrade_plan(packages)
        .into_iter()
        .flat_map(|operation| match operation {
            Operation::UpgradeAll { backend } if backend == "homebrew-cask" => casks.clone(),
            operation => vec![operation],
        })
        .filter(|operation| {
            !failed_at_its_version(operation, packages, |id, version| {
                failed.keeps_failing(id, version)
            })
        })
        // An update the helper won't run unattended waits for someone to
        // start it, instead of failing every run.
        .filter(|operation| {
            !matches!(operation, Operation::Upgrade(_))
                || pkgdeck_core::batch::upgrade_only_allows(operation)
        })
        .collect();
    if operations
        .iter()
        .any(|operation| operation.backend() == "macos-updates")
    {
        operations.retain(|operation| operation.backend() != "macos-updates");
        operations.push(Operation::UpgradeAll {
            backend: "macos-updates".into(),
        });
    }
    operations
}
/// The version a cask update goes to, which an automatic run remembers
/// when the update needs the password.
pub(super) fn cask_version(package: &Package) -> &str {
    package.candidate_version.as_deref().unwrap_or_default()
}
/// Passes on the lines of output that name a package one of `backends` is
/// updating; everything else a manager prints stays in the worker.
/// The sources whose output says which package `job` is on: Update all runs
/// one command per source, and checked casks one between them.
pub(super) fn followed_sources(job: &Job) -> Vec<String> {
    job.operations()
        .into_iter()
        .filter_map(|operation| match operation {
            Operation::UpgradeAll { backend } => Some(backend),
            Operation::Upgrade(id) if id.backend == "homebrew-cask" => Some(id.backend),
            _ => None,
        })
        .collect()
}
pub(super) fn output_follower(
    backends: Vec<String>,
    sender: crate::wake::Sender<Reply>,
) -> pkgdeck_core::process::OutputObserver {
    std::sync::Arc::new(move |line: &str| {
        if backends
            .iter()
            .any(|backend| pkgdeck_core::backends::output_package(backend, line).is_some())
        {
            let _ = sender.send(Reply::Output(line.to_owned()));
        }
    })
}
pub(super) fn epoch_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
/// Wall-clock seconds at a monotonic instant in the past.
pub(super) fn epoch_seconds_at(instant: Instant) -> u64 {
    epoch_seconds().saturating_sub(instant.elapsed().as_secs())
}
/// The sources a streamed report heard from, as a success or a failure.
pub(super) fn answered(report: &PackageReport) -> Vec<String> {
    let failed = report.failures.iter().map(|f| f.backend.clone());
    report
        .successful_sources
        .iter()
        .cloned()
        .chain(failed)
        .collect()
}
pub(super) fn cleanup_answered(report: &CleanupReport) -> Vec<String> {
    let mut ids: Vec<String> = report
        .items
        .iter()
        .map(|item| item.id.backend.clone())
        .chain(report.failures.iter().map(|f| f.backend.clone()))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}
pub(super) fn encoded(value: impl serde::Serialize) -> String {
    serde_json::to_string(&value).expect("serializable frontend data")
}
/// Engine scope for a job: Details jobs address one backend directly, so the
/// engine registers only that backend and skips every other backend's
/// detection roundtrip. All other jobs use the session source set, where an
/// empty filter means every available backend.
pub(super) fn engine_source(job: &Job, filter: &[String]) -> Vec<String> {
    match job {
        Job::OpenInput(_) | Job::ImportRepository(_) | Job::AutoClean { .. } => vec![],
        Job::RetrySource(_, _, source) => vec![source.clone()],
        Job::RetryFailedUpdates(sources) | Job::RefreshSources(sources) => sources.clone(),
        Job::PlanOperation(operation, _) => vec![operation.backend().to_owned()],
        // AppImages are taken over by the AppImage source itself.
        Job::PlanAdoption(app) if app.id.backend == "appimage" => vec!["appimage".into()],
        Job::PlanAdoptAll(_) => vec!["appimage".into()],
        Job::PlanAdoption(_) => vec!["homebrew-cask".into()],
        Job::Write(operation, ..) => vec![operation.backend().to_owned()],
        Job::BackgroundUpdates(sources) => sources.clone(),
        Job::CheckUpdates { sources, .. } => sources.clone(),
        Job::UpgradeAll(operations, _) | Job::AutoUpgrade(operations, _) | Job::CleanAll(operations) => operations.iter().map(|op| op.backend().to_owned()).collect(),
        Job::PlanCleanAll(operations) => operations.iter().map(|op| op.backend().to_owned()).collect(),
        Job::PlanCleanup(id) => vec![id.backend.clone()],
        Job::RetryCleans(items) => items.iter().map(|item| item.id.backend.clone()).collect(),
        // The picker needs to explain disabled and unavailable managers too.
        Job::Load(view, _) if view == "Sources" => vec![],
        Job::Details(id) => vec![id.backend.clone()],
        Job::ManifestPreview(_) => vec![],
        Job::PlanUpgrade(operations, ..)
            if operations.iter().any(|operation| {
                matches!(operation, Operation::UpgradeAll { backend } if backend == "apt")
            }) => vec!["apt".into()],
        _ => filter.to_owned(),
    }
}
pub(super) fn same_target(a: &Operation, b: &Operation) -> bool {
    match (a, b) {
        (
            Operation::Install(x) | Operation::Remove(x) | Operation::Upgrade(x),
            Operation::Install(y) | Operation::Remove(y) | Operation::Upgrade(y),
        ) => x == y,
        (Operation::Clean(x), Operation::Clean(y)) => x == y,
        (Operation::UpgradeAll { backend }, other) | (other, Operation::UpgradeAll { backend }) => {
            backend == other.backend()
        }
        _ => false,
    }
}
pub(super) fn queue_conflict(
    candidate: &Job,
    active: Option<&Job>,
    queued: &VecDeque<Confirmed>,
    revalidating: Option<&Confirmed>,
    validated: Option<&Confirmed>,
) -> Option<&'static str> {
    let operations = candidate.operations();
    for existing in active
        .into_iter()
        .chain(queued.iter().map(|entry| &entry.job))
        .chain(revalidating.map(|entry| &entry.job))
        .chain(validated.map(|entry| &entry.job))
    {
        for operation in &operations {
            for other in existing.operations() {
                if operation == &other {
                    return Some("This operation is already running or queued.");
                }
                if same_target(operation, &other) {
                    return Some("A conflicting operation is already running or queued.");
                }
            }
        }
    }
    None
}
pub(super) fn repreview_changed_plan(
    job: &Job,
    result: &Result<Payload, EngineError>,
    packages: &[Package],
) -> Option<Job> {
    if !matches!(
        result,
        Err(EngineError::Refused {
            refusal: Refusal::PlanChanged,
            ..
        })
    ) {
        return None;
    }
    match job {
        Job::Write(operation, Some(_), opened) => {
            Some(Job::PlanOperation(operation.clone(), opened.clone()))
        }
        Job::UpgradeAll(operations, Some(_)) => {
            let count = packages
                .iter()
                .filter(|package| package.update_ready())
                .count();
            Some(Job::PlanUpgrade(
                operations.clone(),
                count,
                Some(packages.to_vec()),
            ))
        }
        _ => None,
    }
}
/// A finished details reply is fresh only while its identity is still the
/// current selection; rapid navigation supersedes slower replies.
pub(super) fn details_fresh(selected: Option<&PackageId>, details: &PackageDetails) -> bool {
    selected.is_some_and(|id| *id == details.package.id)
}

impl Controller {
    pub fn propose(&mut self, action: &str, index: i32) {
        let writing = self
            .worker
            .as_ref()
            .is_some_and(|worker| worker.job.writes());
        let action = action.to_string();
        if action == "upgrade-all" {
            let operations = upgrade_plan(&self.packages);
            if !self.updates_view || operations.is_empty() {
                return;
            }
            let all = operations.len();
            let operations = without_failed(operations, &self.packages, &self.failed_updates);
            let skipped = all - operations.len();
            let mut failed_sources: Vec<_> = self
                .failures
                .iter()
                .filter(|failure| read_failed(failure))
                .map(|failure| failure.backend.clone())
                .collect();
            failed_sources.sort();
            failed_sources.dedup();
            if !failed_sources.is_empty() && !writing {
                self.set_status("Retrying failed source checks before updating…");
                self.start(Job::RetryFailedUpdates(failed_sources));
                return;
            }
            let count = self
                .packages
                .iter()
                .filter(|package| package.update_ready())
                .count()
                - skipped;
            if operations.iter().any(|operation| {
                matches!(operation, Operation::UpgradeAll { backend } if backend == "apt")
            }) {
                let job = Job::PlanUpgrade(operations, count, Some(self.packages.clone()));
                if writing {
                    self.queued = Some(job);
                    self.set_status("APT will check its plan after this operation.");
                    self.sync_needs_poll();
                } else {
                    self.start(job);
                }
            } else {
                self
                    .apply(Ok(Payload::UpgradePreview(operations, count, None, None)));
            }
            return;
        }
        if action == "adopt-all" {
            // Every AppImage installed some other way that PkgDeck can move in.
            let apps: Vec<_> = self
                .packages
                .iter()
                .filter(|p| {
                    p.id.backend == "appimage"
                        && p.adopt_with.as_deref() == Some("appimage")
                        && p.installed_version.is_some()
                })
                .cloned()
                .collect();
            if apps.is_empty() {
                return;
            }
            self.start(Job::PlanAdoptAll(apps));
            return;
        }
        if action == "trash-data" {
            // An installed app's own folder, from its page.
            let task = usize::try_from(index)
                .ok()
                .and_then(|i| self.packages.get(i))
                .filter(|p| p.installed_version.is_some())
                .and_then(|p| app_data_task(&p.id));
            match task {
                Some(id) => self.start(Job::PlanCleanup(id)),
                None => {
                    self.set_confirmation(String::new());
                    self.set_confirmation_data("{}");
                    self.pending = None;
                }
            }
            return;
        }
        if action == "adopt" {
            // A macOS app a curated cask can take over. The cask's exact
            // identity and the adoption check come from Homebrew itself.
            let app = usize::try_from(index)
                .ok()
                .and_then(|i| self.packages.get(i))
                // Only the macOS Applications inventory and AppImages
                // installed some other way produce such rows.
                .filter(|p| {
                    matches!(p.id.backend.as_str(), "macos-apps" | "appimage")
                        && p.adopt_with.is_some()
                })
                .cloned();
            match app {
                Some(app) => self.start(Job::PlanAdoption(Box::new(app))),
                None => {
                    self.set_confirmation(String::new());
                    self.set_confirmation_data("{}");
                    self.pending = None;
                }
            }
            return;
        }
        let operation = usize::try_from(index).ok().and_then(|i| {
            if action == "refresh" {
                self.sources
                    .get(i)
                    .filter(|s| {
                        s.availability == Ok(Availability::Available)
                            && s.capabilities.contains(&Capability::Refresh)
                    })
                    .map(|s| Operation::Refresh {
                        backend: s.backend.clone(),
                    })
            } else if action == "clean" {
                self.cleanup
                    .get(i)
                    .map(|item| Operation::Clean(item.id.clone()))
            } else {
                let catalog = self.source_catalog().to_string();
                self.packages
                    .get(i)
                    // Inventory rows are never installed or updated here.
                    .filter(|p| {
                        action == "remove" || !pkgdeck_core::backends::inventory_only(&p.id.backend)
                    })
                    .and_then(|p| match action.as_str() {
                        "install"
                            if !pkgdeck_core::backends::never_installs(&p.id.backend)
                                && p.installed_version.is_none() =>
                        {
                            Some(Operation::Install(p.id.clone()))
                        }
                        "remove"
                            if p.installed_version.is_some()
                                && removable(&catalog, &p.id.backend) =>
                        {
                            Some(Operation::Remove(p.id.clone()))
                        }
                        "upgrade"
                            if p.update == UpdateAvailability::Available
                                || (matches!(p.id.backend.as_str(), "docker" | "podman")
                                    && p.installed_version.is_some()
                                    && p.id.reference.is_some()) =>
                        {
                            Some(Operation::Upgrade(p.id.clone()))
                        }
                        _ => None,
                    })
            }
        });
        match operation {
            Some(op)
                if op.backend() == "apt"
                    && self.worker.is_none()
                    && matches!(
                        op,
                        Operation::Install(_) | Operation::Remove(_) | Operation::Upgrade(_)
                    ) =>
            {
                self.start(Job::PlanOperation(op, None));
            }
            Some(op) => self.apply(Ok(Payload::OperationPreview(op, None, None))),
            None => {
                self.set_confirmation(String::new());
                self.set_confirmation_data("{}");
                self.pending = None;
            }
        }
    }
    /// Queue an upgrade of the checked Updates rows. Identities are
    /// re-resolved against the current package list: stale rows (moved on
    /// or vanished while streaming) are skipped, never guessed. An empty
    /// resolution clears any pending confirmation and says so in status.
    pub fn propose_clean_checked(&mut self, identities: &str) {
        let wanted: Vec<CleanupId> =
            serde_json::from_str(&identities.to_string()).unwrap_or_default();
        let cleanup = self.cleanup.clone();
        let items: Vec<_> = cleanup
            .iter()
            .filter(|item| {
                wanted.contains(&item.id) && self.cleanup_preferences.includes_item(item)
            })
            .collect();
        if items.is_empty() {
            self.set_confirmation(String::new());
            self.set_confirmation_data("{}");
            self.pending = None;
            return;
        }
        let operations: Vec<_> = items
            .iter()
            .map(|item| Operation::Clean(item.id.clone()))
            .collect();
        let confirmation = clean_confirmation(&items);
        let count = operations.len();
        let noun = if count == 1 { "task" } else { "tasks" };
        let body = confirmation["body"].as_str().unwrap_or_default().to_owned();
        self.set_confirmation_data(encoded(confirmation));
        self.set_confirmation(format!("Run {count} cleanup {noun}?\n\n{body}"));
        self.pending = Some(Job::CleanAll(operations));
    }

    pub fn propose_checked(&mut self, identities: &str) {
        let plan = plan_checked_upgrade(
            &self.packages,
            &identities.to_string(),
            &self.failed_updates,
        );
        if plan.operations.is_empty() {
            self.clear_confirmation();
        } else {
            let count = plan.operations.len();
            let noun = if count == 1 { "package" } else { "packages" };
            let warning = if count > 1 {
                "\nIf one update fails, the others can still finish."
            } else {
                ""
            };
            self.set_confirmation_data(encoded(
                json!({"action":"Update", "body": plan.confirmation, "summary": format!("Update {count} selected {noun}{warning}"), "items": plan.items}),
            ));
            self.set_confirmation(plan.confirmation);
        }
        if let Some(status) = plan.status {
            self.set_status(status);
        }
        if !plan.operations.is_empty() {
            self.pending = Some(Job::UpgradeAll(plan.operations, None));
        }
    }
    pub fn confirm(&mut self, approved: bool) {
        let pending = self.pending.take();
        let (owner, more) = std::mem::take(&mut self.pending_more);
        // Only the review that listed them may run them.
        let more = if pending
            .as_ref()
            .is_some_and(|job| job.operations() == owner)
        {
            more
        } else {
            vec![]
        };
        self.set_confirmation(String::new());
        self.set_confirmation_data("{}");
        if approved {
            if let Some(op) = pending {
                self.accept_confirmed(op);
            }
            // The rest of one review that covers several changes.
            for job in more {
                self.accept_confirmed(job);
            }
        }
        // Declining lets held-back preloads run.
        self.sync_needs_poll();
    }
}
