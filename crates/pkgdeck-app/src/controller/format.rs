use super::*;

/// The name people know a package source by, as the source list shows it.
/// A CLI's own updater says "(standalone)", apart from that CLI from npm
/// or Homebrew, unless its name already says how it was installed.
pub(super) fn source_display_name(id: &str) -> String {
    let name = pkgdeck_core::backends::display_name(id);
    let standalone = pkgdeck_core::backends::StandaloneTool::ALL
        .iter()
        .any(|tool| tool.id() == id);
    if standalone && !name.ends_with(')') {
        format!("{name} (standalone)")
    } else {
        name.to_owned()
    }
}
/// A cleanup task for a confirmation: what, where, how much, then exactly
/// what it does.
pub(super) fn cleanup_label(item: &CleanupItem) -> String {
    let mut label = format!("{} ({})", item.title, source_display_name(&item.id.backend));
    if let Some(bytes) = item.bytes.filter(|bytes| *bytes > 0) {
        label.push_str(&format!(", about {}", pkgdeck_core::disk::size(bytes)));
    }
    format!("{label}\n{}", item.preview)
}
/// "Frees about 4.2 GB.", counting the tasks that can tell.
pub(super) fn cleanup_frees(items: &[&CleanupItem]) -> Option<String> {
    let bytes: u64 = items.iter().filter_map(|item| item.bytes).sum();
    (bytes > 0).then(|| format!("Frees about {}.", pkgdeck_core::disk::size(bytes)))
}
/// An app's own folder on its page: where it is and how much it takes.
pub(super) fn app_data_json(data: &pkgdeck_core::package::AppData) -> Value {
    json!({
        "folder": data.folder,
        "shown": data.shown,
        "size": pkgdeck_core::disk::size(data.bytes),
    })
}
/// The confirmation for running `items` together.
pub(super) fn clean_confirmation(items: &[&CleanupItem]) -> Value {
    let count = items.len();
    let noun = if count == 1 { "task" } else { "tasks" };
    // Folders go to the Trash; everything else is gone for good.
    let restorable = items.iter().filter(|item| item.restorable).count();
    let undo = if restorable == count {
        "Moved folders can be restored from the Trash."
    } else if restorable == 0 {
        "Finished tasks cannot be undone."
    } else {
        "Folders go to the Trash. Other finished tasks cannot be undone."
    };
    let action = if restorable == count {
        "Move to Trash".to_owned()
    } else {
        format!("Clean {count} {noun}")
    };
    let labels = items
        .iter()
        .map(|item| cleanup_label(item))
        .collect::<Vec<_>>()
        .join("\n\n");
    let frees = cleanup_frees(items)
        .map(|frees| format!("\n{frees}"))
        .unwrap_or_default();
    json!({
        "body": format!("{labels}\n\nTasks run in order. {undo}"),
        "summary": format!("{action}{frees}\n{undo}"),
        "action": action,
        "labels": labels,
        "items": items.iter().map(|item| json!({
            "group": source_display_name(&item.id.backend),
            "icon_name": item.id.backend,
            "title": item.title,
            "size": item.bytes.filter(|bytes| *bytes > 0).map(pkgdeck_core::disk::size),
            "preview": item.preview,
        })).collect::<Vec<_>>(),
    })
}
/// "System" or "User" for people; an environment shows its location.
pub(super) fn scope_word(scope: &Scope) -> String {
    match scope {
        Scope::System => "System".into(),
        Scope::User { .. } => "User".into(),
        Scope::Environment { path } => path.display().to_string(),
    }
}
/// "APT, System": where a change happens, in people's words.
pub(super) fn source_and_scope(backend: &str, scope: &Scope) -> String {
    format!("{}, {}", source_display_name(backend), scope_word(scope))
}
/// A repository change in people's words, such as
/// "Remove repository\nflathub, Flatpak, System".
pub(super) fn repository_label(action: &RepositoryAction) -> String {
    let change = match &action.change {
        repositories::Change::Add { url } => format!("Add repository from {url}"),
        repositories::Change::Remove => "Remove repository".into(),
        repositories::Change::SetEnabled { enabled: true } => "Enable repository".into(),
        repositories::Change::SetEnabled { enabled: false } => "Disable repository".into(),
        repositories::Change::SetPriority { priority } => {
            format!("Set repository priority to {priority}")
        }
        repositories::Change::OpenEditor => "Open Software Sources".into(),
    };
    format!(
        "{change}\n{}, {}",
        action.name,
        source_and_scope(&action.backend, &action.scope)
    )
}
/// A source or a file PkgDeck couldn't list repositories from, as one
/// sentence that names where first: "Flatpak, User: No remote refs."
pub(super) fn repository_error(problem: &repositories::Problem) -> String {
    let place = match &problem.file {
        Some(file) => format!(
            "{}, {}",
            source_display_name(&problem.backend),
            file.display()
        ),
        None => source_and_scope(&problem.backend, &problem.scope),
    };
    match &problem.error {
        // Parser text says nothing people can act on.
        EngineError::InvalidResponse { .. } => {
            format!("{place}: PkgDeck couldn't read its list of repositories.")
        }
        error => format!("{place}: {}", plain_error(error, None, false)),
    }
}
/// The repositories report, with each repository's source and scope in
/// people's words ("where": "Flatpak, System") and errors as sentences.
/// Every original field stays for the frontend's own logic.
pub(super) fn repositories_json(report: &repositories::Report) -> String {
    let mut value = serde_json::to_value(report).unwrap_or_else(|_| json!({}));
    let rows = value["repositories"].as_array_mut().into_iter().flatten();
    for (row, repository) in rows.zip(&report.repositories) {
        // The window and `change_repository` name scopes as plain words.
        row["scope"] = json!(match repository.scope {
            Scope::System => "system",
            _ => "user",
        });
        row["source_name"] = json!(source_display_name(&repository.backend));
        row["where"] = json!(source_and_scope(&repository.backend, &repository.scope));
    }
    value["errors"] = json!(report
        .errors
        .iter()
        .map(repository_error)
        .collect::<Vec<_>>());
    encoded(value)
}
pub(super) fn scope_label(scope: &Scope) -> String {
    match scope {
        Scope::System => "System".into(),
        Scope::User { uid } => format!("User {uid}"),
        Scope::Environment { path } => path.display().to_string(),
    }
}
pub(super) fn source_status(source: &Source) -> String {
    match &source.availability {
        Ok(Availability::Available) => "Available".into(),
        Ok(Availability::Unavailable(reason)) => format!("Unavailable: {reason}"),
        Err(error) => plain_error(error, Some(&source.backend), false),
    }
}
pub(super) fn source_row(source: &Source) -> Value {
    let state = match &source.availability {
        Ok(Availability::Available) => "available",
        Ok(Availability::Unavailable(reason))
            if reason.contains("restricted") || reason.contains("disabled by") =>
        {
            "restricted"
        }
        Ok(Availability::Unavailable(_)) => "unavailable",
        Err(error) => failure_kind(error),
    };
    json!({"kind": "source", "name": source.backend, "source": source.backend,
        "summary": source_status(source), "available": state == "available",
        "availability_kind": state, "check_failed": source.availability.is_err(), "capabilities": source.capabilities})
}
pub(super) fn failure_kind(error: &EngineError) -> &'static str {
    failure_kind_for(error, None)
}
pub(super) fn failure_kind_for(error: &EngineError, backend: Option<&str>) -> &'static str {
    match error {
        EngineError::Unsupported { .. } => "unsupported",
        EngineError::Unavailable { .. } => "unavailable",
        EngineError::Cancelled
        | EngineError::Execution(pkgdeck_core::process::ExecutionError::Cancelled) => "cancelled",
        EngineError::Execution(
            pkgdeck_core::process::ExecutionError::AuthorizationCancelled
            | pkgdeck_core::process::ExecutionError::AuthorizationDenied,
        ) => "authorization",
        EngineError::Execution(pkgdeck_core::process::ExecutionError::LockBusy) => "locked",
        EngineError::Execution(pkgdeck_core::process::ExecutionError::TimedOut) => "timeout",
        _ if is_offline_error(error, backend) => "offline",
        _ if skipped_app_entry(error).is_some() => "partial",
        _ => "failed",
    }
}
pub(super) fn failure_entry(failure: &BackendFailure, sudo: bool) -> serde_json::Value {
    let mut entry = json!({
        "source": failure.backend,
        "kind": failure_kind_for(&failure.error, Some(&failure.backend)),
        "detail": plain_error(&failure.error, Some(&failure.backend), sudo)
    });
    if let Some(guide) = remediation(&failure.error, Some(&failure.backend)) {
        entry["hint"] = json!(guide.hint);
        if let Some(command) = guide.command {
            entry["command"] = json!(command);
        }
    }
    if let Some(output) = raw_failure_output(&failure.error) {
        entry["output"] = json!(output);
    }
    entry
}
pub(super) fn read_failed(failure: &BackendFailure) -> bool {
    !matches!(failure.error, EngineError::Unsupported { .. })
}
pub(super) fn merge_retried_packages(
    current: &[Package],
    failures: &[BackendFailure],
    successful_sources: Vec<String>,
    retried: &[String],
    retry: PackageReport,
) -> PackageReport {
    let mut packages: Vec<_> = current
        .iter()
        .filter(|package| !retried.contains(&package.id.backend))
        .cloned()
        .collect();
    packages.extend(retry.packages);
    packages.sort_by(|a, b| a.id.cmp(&b.id));
    let mut failures: Vec<_> = failures
        .iter()
        .filter(|failure| !retried.contains(&failure.backend))
        .cloned()
        .collect();
    failures.extend(retry.failures);
    let mut successful_sources: Vec<_> = successful_sources
        .into_iter()
        .filter(|source| !retried.contains(source))
        .collect();
    successful_sources.extend(retry.successful_sources);
    successful_sources.sort();
    successful_sources.dedup();
    PackageReport {
        packages,
        failures,
        successful_sources,
    }
}
/// A plain-language reason a change failed, with what to do next.
pub(super) fn write_error_text(error: &EngineError, backend: Option<&str>, sudo: bool) -> String {
    plain_error(error, backend, sudo)
}
/// What people call what a change targets, remembered when the change is
/// confirmed so its progress and result can name it: packages by display
/// name (the map itself), cleanup tasks by their row's title.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Names {
    pub(super) packages: BTreeMap<PackageId, String>,
    pub(super) cleanup: BTreeMap<CleanupId, String>,
}
impl Names {
    pub(super) fn new() -> Self {
        Self::default()
    }
    pub(super) fn len(&self) -> usize {
        self.packages.len() + self.cleanup.len()
    }
    pub(super) fn clear(&mut self) {
        self.packages.clear();
        self.cleanup.clear();
    }
    pub(super) fn extend(&mut self, other: Names) {
        self.packages.extend(other.packages);
        self.cleanup.extend(other.cleanup);
    }
    /// The name of what each change targets, as Activity keeps them.
    pub(super) fn of(&self, operations: &[Operation]) -> Vec<Option<String>> {
        operations
            .iter()
            .map(|operation| match operation {
                Operation::Clean(id) => self.cleanup.get(id).cloned(),
                operation => {
                    package_target(operation).and_then(|id| self.packages.get(id).cloned())
                }
            })
            .collect()
    }
    /// Learn the names Activity kept, leaving the ones known now.
    pub(super) fn keep(&mut self, operations: &[Operation], names: &[Option<String>]) {
        for (operation, name) in operations.iter().zip(names) {
            let Some(name) = name.clone() else {
                continue;
            };
            match operation {
                Operation::Clean(id) => {
                    self.cleanup.entry(id.clone()).or_insert(name);
                }
                operation => {
                    if let Some(id) = package_target(operation) {
                        self.packages.entry(id.clone()).or_insert(name);
                    }
                }
            }
        }
    }
}
impl std::ops::Deref for Names {
    type Target = BTreeMap<PackageId, String>;
    fn deref(&self) -> &Self::Target {
        &self.packages
    }
}
impl std::ops::DerefMut for Names {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.packages
    }
}
impl<const N: usize> From<[(PackageId, String); N]> for Names {
    fn from(packages: [(PackageId, String); N]) -> Self {
        Self {
            packages: BTreeMap::from(packages),
            ..Self::default()
        }
    }
}
pub(super) fn is_denied(error: &EngineError) -> bool {
    matches!(
        error,
        EngineError::Execution(pkgdeck_core::process::ExecutionError::AuthorizationDenied)
    )
}
/// The one source a job changes, when it changes only one.
pub(super) fn job_backend(operations: &[Operation]) -> Option<&str> {
    let first = operations.first()?.backend();
    operations
        .iter()
        .all(|operation| operation.backend() == first)
        .then_some(first)
}
/// What the notice says when a change can't be prepared, for example when
/// APT's dry run fails before the confirmation opens.
pub(super) fn preflight_notice(
    job: &Job,
    error: &EngineError,
    sudo: bool,
    names: &Names,
) -> Option<Value> {
    let (title, operations) = match job {
        Job::PlanOperation(operation, _) => (
            operation_title_named(operation, names),
            vec![operation.clone()],
        ),
        Job::PlanUpgrade(operations, ..) => ("The update".to_owned(), operations.clone()),
        Job::PlanAdoption(app) => (
            format!(
                "Managing {} with {}",
                app.display_name,
                if app.id.backend == "appimage" {
                    "PkgDeck"
                } else {
                    "Homebrew"
                }
            ),
            vec![],
        ),
        Job::PlanCleanAll(operations) => ("The cleanup".to_owned(), operations.clone()),
        Job::PlanAdoptAll(_) => ("Managing your AppImages with PkgDeck".to_owned(), vec![]),
        _ => return None,
    };
    if matches!(
        error,
        EngineError::Cancelled
            | EngineError::Execution(pkgdeck_core::process::ExecutionError::Cancelled)
    ) {
        return None;
    }
    Some(json!({
        "kind": "error",
        "title": format!("{title} couldn't be prepared"),
        "detail": write_error_text(error, job_backend(&operations), sudo),
        "urgent": is_denied(error),
    }))
}
/// The inverse change a toast may offer as Undo. Only an install and a
/// removal undo each other; updates and cleanups cannot be reversed, and
/// a package removed from a local file or a direct download can't be
/// installed again without that file. Nor can one removed from a source
/// PkgDeck never installs from, such as the macOS Applications inventory.
pub(super) fn undo_action(operation: &Operation) -> Option<&'static str> {
    match operation {
        // Removing the app wouldn't remove the repository it added.
        Operation::Install(id) if adds_flatpak_remote(id) => None,
        Operation::Install(id) if !pkgdeck_core::backends::never_installs(&id.backend) => {
            Some("remove")
        }
        Operation::Remove(id)
            if !pkgdeck_core::backends::never_installs(&id.backend)
                && !pkgdeck_core::backends::inventory_only(&id.backend)
                && id.backend != "appimage"
                && !id.reference.as_deref().is_some_and(|reference| {
                    ["local-deb:", "artifact:", "flatpakref:"]
                        .iter()
                        .any(|prefix| reference.starts_with(prefix))
                }) =>
        {
            Some("install")
        }
        _ => None,
    }
}
pub(super) fn adds_flatpak_remote(id: &PackageId) -> bool {
    id.reference
        .as_deref()
        .is_some_and(|reference| reference.starts_with(pkgdeck_core::package::FLATPAK_NEW_REMOTE))
}
/// Whether a row of `backend` may offer removal. Sources PkgDeck never
/// installs from, and inventories, remove only when the source catalog
/// (the page's list of sources and what each can do) says they can; the
/// engine still refuses anything a backend doesn't support.
pub(super) fn removable(catalog: &str, backend: &str) -> bool {
    if !pkgdeck_core::backends::never_installs(backend)
        && !pkgdeck_core::backends::inventory_only(backend)
    {
        return true;
    }
    serde_json::from_str::<Vec<Value>>(catalog).is_ok_and(|rows| {
        rows.iter().any(|row| {
            row["source"] == backend
                && row["capabilities"]
                    .as_array()
                    .is_some_and(|capabilities| capabilities.contains(&json!(Capability::Remove)))
        })
    })
}
/// A machine-readable name for what a change does, for the frontend.
pub(super) fn operation_kind(operation: &Operation) -> &'static str {
    match operation {
        Operation::Install(_) => "install",
        Operation::Remove(_) => "remove",
        Operation::Upgrade(_) => "update",
        Operation::UpgradeAll { .. } => "update_all",
        Operation::Refresh { .. } => "refresh",
        Operation::Clean(_) => "clean",
    }
}
/// The row a package change targets, with the same fields as a package
/// row so the frontend can compute its row identity from it.
pub(super) fn target_row(id: &PackageId) -> Value {
    json!({"source": id.backend, "name": id.name, "architecture": id.architecture,
        "remote": id.remote, "scope": id.scope, "reference": id.reference})
}
/// Whether `operation` updates `package`.
pub(super) fn covers_update(operation: &Operation, package: &PackageId) -> bool {
    match operation {
        Operation::Upgrade(id) => id == package,
        Operation::UpgradeAll { backend } => *backend == package.backend,
        _ => false,
    }
}
pub(super) fn cask_update(operation: &Operation) -> bool {
    matches!(operation, Operation::Upgrade(id) if id.backend == "homebrew-cask")
}
pub(super) fn package_target(operation: &Operation) -> Option<&PackageId> {
    match operation {
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id) => Some(id),
        _ => None,
    }
}
/// What a notice says about the change itself, for a toast: the action,
/// the package and source in people's words, and whether Undo is safe.
pub(super) fn notice_subject(operations: &[Operation], names: &Names, allow_undo: bool) -> Value {
    let [operation] = operations else {
        return json!({"operation": if operations.is_empty() { "" } else { "batch" }, "undo": false, "undo_action": ""});
    };
    let undo = undo_action(operation).filter(|_| allow_undo);
    let mut subject = json!({
        "operation": operation_kind(operation),
        "source": operation.backend(),
        "source_name": source_display_name(operation.backend()),
        "undo": undo.is_some(),
        "undo_action": undo.unwrap_or_default(),
    });
    if let Some(id) = package_target(operation) {
        subject["package"] = json!(display_name_for(id, names));
        subject["target"] = target_row(id);
    }
    subject
}
/// Both are JSON objects: `notice` and `notice_subject` build them so.
pub(super) fn with_subject(mut notice: Value, subject: Value) -> Value {
    let subject = subject
        .as_object()
        .expect("a notice subject is a JSON object")
        .clone();
    notice
        .as_object_mut()
        .expect("a notice is a JSON object")
        .extend(subject);
    notice
}
/// What Retry runs again after a failure: the one change, or only the
/// steps of a batch that failed. A plan reviewed for the whole batch no
/// longer fits a part of it.
pub(super) fn retry_job(job: &Job, result: &Result<Payload, EngineError>) -> Option<Job> {
    let failed: Vec<bool> = match result {
        Err(EngineError::Cancelled)
        | Err(EngineError::Execution(pkgdeck_core::process::ExecutionError::Cancelled)) => {
            return None
        }
        Err(_) => job.operations().iter().map(|_| true).collect(),
        Ok(Payload::Batch(ran)) => ran.outcomes().map(|o| o == Outcome::Failed).collect(),
        Ok(_) => return None,
    };
    let keep = |operations: &[Operation]| -> Vec<Operation> {
        operations
            .iter()
            .zip(&failed)
            .filter(|(_, failed)| **failed)
            .map(|(operation, _)| operation.clone())
            .collect()
    };
    match job {
        Job::Write(..) if failed.iter().any(|f| *f) => Some(job.clone()),
        Job::UpgradeAll(operations, plan) => {
            let retry = keep(operations);
            let all = retry.len() == operations.len();
            (!retry.is_empty())
                .then(|| Job::UpgradeAll(retry, if all { plan.clone() } else { None }))
        }
        Job::CleanAll(operations) => {
            let retry = keep(operations);
            (!retry.is_empty()).then_some(Job::CleanAll(retry))
        }
        Job::CheckUpdates {
            operations,
            sources,
            view_key,
        } => {
            let retry = keep(operations);
            (!retry.is_empty()).then(|| Job::CheckUpdates {
                operations: retry,
                sources: sources.clone(),
                view_key: view_key.clone(),
            })
        }
        _ => None,
    }
}

/// An automatic run whose only failures are casks that need the password:
/// nothing is broken, the person just updates them by hand.
pub(super) fn password_notice(
    job: &Job,
    result: &Result<Payload, EngineError>,
    password_casks: &[PackageId],
    names: &Names,
) -> Option<Value> {
    let (Job::AutoUpgrade(operations, _), Ok(Payload::Batch(ran))) = (job, result) else {
        return None;
    };
    let failed: Vec<&PackageId> = operations
        .iter()
        .zip(ran.outcomes())
        .filter(|(_, outcome)| *outcome != Outcome::Finished)
        .map(|(operation, _)| match operation {
            Operation::Upgrade(id) if password_casks.contains(id) => Some(id),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let (title, it) = match failed.as_slice() {
        [] => return None,
        [one] => (
            format!(
                "{} needs your password to update",
                display_name_for(one, names)
            ),
            "it",
        ),
        many => (
            format!("{} apps need your password to update", many.len()),
            "them",
        ),
    };
    Some(json!({
        "kind": "info",
        "title": title,
        "detail": format!("Update {it} here and enter your password when asked. Automatic updates skip {it} until there's a newer version."),
    }))
}
/// The name a failure line starts with: the package, or the source for a
/// whole-source step.
pub(super) fn short_name(operation: &Operation, names: &Names) -> String {
    match operation {
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id) => {
            display_name_for(id, names)
        }
        Operation::UpgradeAll { backend } => source_display_name(backend),
        Operation::Clean(id) => names
            .cleanup
            .get(id)
            .cloned()
            .unwrap_or_else(|| operation_title_named(operation, names)),
        _ => operation_title_named(operation, names),
    }
}
/// The notice title for one change that failed, such as "Firefox didn't
/// update".
pub(super) fn failed_title(operation: &Operation, names: &Names) -> String {
    match operation {
        Operation::Upgrade(_) | Operation::UpgradeAll { .. } => {
            format!("{} didn't update", short_name(operation, names))
        }
        _ => format!("{} failed", operation_title_named(operation, names)),
    }
}
/// What the notice says once a change finishes.
pub(super) fn write_notice(
    job: &Job,
    result: &Result<Payload, EngineError>,
    sudo: bool,
    names: &Names,
) -> Value {
    let operations = job.operations();
    let title = match operations.as_slice() {
        [one] => operation_title_named(one, names),
        [] => "The change".to_owned(),
        many => format!("{} changes", many.len()),
    };
    // Only a completed single write can offer Undo. Removing an adopted
    // cask would delete the app the user already had.
    let allow_undo = matches!(result, Ok(Payload::Written(_)))
        && !matches!(job, Job::Write(_, Some(plan), _) if plan.adopts.is_some());
    let subject = notice_subject(&operations, names, allow_undo);
    let notice = match result {
        Err(
            EngineError::Cancelled
            | EngineError::Execution(pkgdeck_core::process::ExecutionError::Cancelled),
        ) => {
            json!({"kind": "info", "title": "Cancelled. Nothing else was changed."})
        }
        Err(EngineError::Refused {
            refusal: Refusal::Building,
            ..
        }) => json!({
            "kind": "info",
            "title": format!("{title} waits for a build"),
            "detail": WAITS_FOR_BUILD,
        }),
        Err(error) => json!({
            "kind": "error",
            "title": match operations.as_slice() {
                [one] => failed_title(one, names),
                _ => format!("{title} failed"),
            },
            "detail": write_error_text(error, job_backend(&operations), sudo),
        }),
        Ok(Payload::Batch(ran))
            if !ran.outcomes().any(|o| o == Outcome::Failed)
                && ran.outcomes().any(|o| o == Outcome::Cancelled) =>
        {
            let done = ran.outcomes().filter(|o| *o == Outcome::Finished).count();
            json!({
                "kind": "info",
                "title": format!("{done} of {} changes finished. The rest were cancelled.", ran.steps.len()),
            })
        }
        Ok(Payload::Batch(ran)) if ran.outcomes().any(|o| o == Outcome::Failed) => {
            // One line per reason, naming the changes it stopped the way
            // people know them.
            let failed: Vec<(&Operation, String)> = operations
                .iter()
                .zip(&ran.steps)
                .filter(|(_, step)| step.outcome == Outcome::Failed)
                .map(|(operation, step)| (operation, step.said.text(sudo)))
                .collect();
            let mut reasons: Vec<(Vec<String>, &str)> = vec![];
            for (operation, reason) in &failed {
                let reason = reason.as_str();
                let name = short_name(operation, names);
                if reason.starts_with(&name) {
                    reasons.push((vec![], reason));
                } else if let Some((named, _)) = reasons
                    .iter_mut()
                    .find(|(named, same)| !named.is_empty() && *same == reason)
                {
                    named.push(name);
                } else {
                    reasons.push((vec![name], reason));
                }
            }
            let detail = reasons
                .iter()
                .map(|(named, reason)| match named.as_slice() {
                    [] => (*reason).to_owned(),
                    [one] => format!("{one}: {reason}"),
                    [first, second] => format!("{first} and {second}: {reason}"),
                    [first, second, third] => {
                        format!("{first}, {second} and {third}: {reason}")
                    }
                    [first, second, rest @ ..] => {
                        format!("{first}, {second} and {} more: {reason}", rest.len())
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            let title = match failed.as_slice() {
                [(one, _)] => failed_title(one, names),
                many => format!("{} of {} changes failed", many.len(), ran.steps.len()),
            };
            // Then what waits or was left alone, which needs nothing now.
            let detail = std::iter::once(detail)
                .chain(ran.left_alone(sudo))
                .collect::<Vec<_>>()
                .join("\n");
            json!({"kind": "error", "title": title, "detail": detail})
        }
        Ok(payload) => {
            // Keep what the user must still do or know, such as a firmware
            // restart or a cancellation that came too late.
            let detail = match payload {
                Payload::Batch(ran) => ran
                    .steps
                    .iter()
                    .filter(|step| step.said != Said::Completed)
                    .map(|step| format!("{}: {}", step.title, step.said.text(sudo)))
                    .chain(ran.note.map(str::to_owned))
                    .collect::<Vec<_>>()
                    .join("\n"),
                Payload::Written(outcome) if outcome.cancellation_deferred => {
                    "Finished before it could be cancelled. Changes were kept.".into()
                }
                _ => String::new(),
            };
            match payload {
                // Some wait for a build or were left alone: not done yet,
                // but nothing went wrong.
                Payload::Batch(ran) if ran.left_alone(sudo).next().is_some() => {
                    let done = ran.outcomes().filter(|o| *o == Outcome::Finished).count();
                    json!({
                        "kind": "info",
                        "title": format!("{done} of {} {} finished", ran.steps.len(), ran.noun),
                        "detail": detail,
                    })
                }
                _ if detail.is_empty() => {
                    json!({"kind": "success", "title": format!("{title} finished")})
                }
                _ => {
                    json!({"kind": "success", "title": format!("{title} finished"), "detail": detail})
                }
            }
        }
    };
    with_subject(notice, subject)
}
pub(super) fn failure_details(failure: &BackendFailure, sudo: bool) -> String {
    encoded(json!({
        "failure": {"backend": failure.backend, "error": plain_error(&failure.error, Some(&failure.backend), sudo)},
        "hint": format!("Check {} in the Sources view, or run it directly in a terminal for complete output.", source_display_name(&failure.backend)),
    }))
}
/// Upgrade operations for checked identities that still resolve to an
/// installed package with an available update. Stale identities (rows that
/// moved on or vanished) are skipped, never guessed.
pub(super) fn checked_upgrades(packages: &[Package], identities: &str) -> Vec<Operation> {
    let Ok(raw) = serde_json::from_str::<Vec<Vec<serde_json::Value>>>(identities) else {
        return vec![];
    };
    raw.into_iter()
        .filter_map(|parts| {
            let [backend, name, architecture, remote, scope, rest @ ..] = parts.as_slice() else {
                return None;
            };
            let id = PackageId {
                backend: backend.as_str()?.to_owned(),
                name: name.as_str()?.to_owned(),
                architecture: architecture.as_str()?.to_owned(),
                scope: serde_json::from_value(scope.clone()).ok()?,
                remote: remote.as_str().map(str::to_owned),
                reference: match rest {
                    [] | [Value::Null] => None,
                    [Value::String(reference)] => Some(reference.clone()),
                    _ => return None,
                },
            };
            packages
                .iter()
                .find(|package| package.id == id)
                .filter(|package| {
                    package.installed_version.is_some()
                        && package.update == UpdateAvailability::Available
                })
                .map(|package| Operation::Upgrade(package.id.clone()))
        })
        .collect()
}
/// The resolved outcome of an Upgrade-selected request: the operations to
/// queue plus the exact confirmation and status text to show. Pure so the
/// resolution rules stay covered without a Qt object.
pub(super) struct CheckedPlan {
    pub(super) operations: Vec<Operation>,
    pub(super) confirmation: String,
    pub(super) items: Vec<Value>,
    pub(super) status: Option<String>,
}
pub(super) fn plan_checked_upgrade(
    packages: &[Package],
    identities: &str,
    failed: &FailedUpdates,
) -> CheckedPlan {
    let operations = without_waiting(
        without_failed(checked_upgrades(packages, identities), packages, failed),
        packages,
    );
    if operations.is_empty() {
        return CheckedPlan {
            operations: vec![],
            confirmation: String::new(),
            items: vec![],
            status: Some("No selected packages can be updated.".into()),
        };
    }
    let count = operations.len();
    let labels = operations
        .iter()
        .map(|operation| confirmation_label(operation, packages))
        .collect::<Vec<_>>()
        .join("\n\n");
    CheckedPlan {
        confirmation: format!("Update {count} selected {}?\n\n{labels}\n\nOther packages may also change. If one update fails, the others can still finish.", if count == 1 { "package" } else { "packages" }),
        items: update_items(&operations, packages),
        operations,
        status: None,
    }
}

pub(super) fn confirmation_label(operation: &Operation, packages: &[Package]) -> String {
    let mut label = operation_label(operation);
    if operation.backend() == "fwupd" {
        for package in packages.iter().filter(|package| {
            package.id.backend == "fwupd" && package.update == UpdateAvailability::Available
        }) {
            if matches!(operation, Operation::Upgrade(id) if *id != package.id) {
                continue;
            }
            label.push_str(&format!("\n{}: {}", package.display_name, package.summary));
        }
    }
    label
}
/// The name a confirmation row shows for `package`.
pub(super) fn confirm_title(package: &Package) -> &str {
    if package.display_name.is_empty() {
        package_name(&package.id)
    } else {
        &package.display_name
    }
}
/// One row of a confirmation's list: grouped by source, with the version
/// change and a note when known.
pub(super) fn confirm_item(package: &Package) -> Value {
    json!({
        "group": source_display_name(&package.id.backend),
        "icon_name": package.id.backend,
        "title": confirm_title(package),
        "from": known_version(package.installed_version.as_deref()),
        "to": known_version(package.candidate_version.as_deref()),
        "icon": package.icon,
        "note": if package.id.backend == "fwupd" { package.summary.as_str() } else { "" },
    })
}
/// What an APT plan changes beyond the updates the dialog's rows already
/// name: extra installs and removals, or nothing.
pub(super) fn apt_extra(plan: &AptUpgradePlan) -> String {
    let extra = [("Install", &plan.installs), ("Remove", &plan.removals)]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(label, names)| format!("{label} ({}): {}", names.len(), names.join(", ")))
        .collect::<Vec<_>>()
        .join("\n");
    if extra.is_empty() {
        extra
    } else {
        format!("\n\n{extra}")
    }
}
/// The packages `operations` update, one row each. A name that appears
/// more than once (such as an i386 build next to the native one) gets its
/// architecture so the rows can be told apart.
pub(super) fn update_items(operations: &[Operation], packages: &[Package]) -> Vec<Value> {
    let mut chosen: Vec<&Package> = Vec::new();
    for operation in operations {
        match operation {
            Operation::Upgrade(id) => chosen.extend(packages.iter().filter(|p| p.id == *id)),
            Operation::UpgradeAll { backend } => {
                chosen.extend(packages.iter().filter(|p| {
                    p.id.backend == *backend && p.update == UpdateAvailability::Available
                }))
            }
            _ => {}
        }
    }
    let mut seen: std::collections::HashMap<(&str, &str), usize> = std::collections::HashMap::new();
    for package in &chosen {
        *seen
            .entry((package.id.backend.as_str(), confirm_title(package)))
            .or_default() += 1;
    }
    chosen
        .iter()
        .map(|package| {
            let mut item = confirm_item(package);
            let title = confirm_title(package);
            let repeated = seen[&(package.id.backend.as_str(), title)] > 1;
            if repeated && !package.id.architecture.is_empty() {
                item["title"] = json!(format!("{title} ({})", package.id.architecture));
            }
            item
        })
        .collect()
}

pub(super) fn apt_update_items(plan: &AptUpgradePlan) -> impl Iterator<Item = Value> + '_ {
    let changes: std::collections::HashMap<_, _> = plan
        .upgrade_changes()
        .map(|change| (change.name.clone(), change))
        .collect();
    plan.upgrades.iter().map(move |name| {
        let change = changes.get(name);
        json!({"group": source_display_name("apt"), "icon_name": "apt", "title": name,
            "from": change.and_then(|change| change.installed_version.as_deref()),
            "to": change.and_then(|change| change.candidate_version.as_deref())})
    })
}
/// One line for progress and results, such as "Install htop (APT)".
/// A change's title as it runs: "Update Beta App" reads "Updating Beta
/// App…" on its progress card.
pub(super) fn running_label(title: &str) -> String {
    if title.is_empty() {
        return String::new();
    }
    let (verb, rest) = title.split_once(' ').unwrap_or((title, ""));
    let running = match verb {
        "Install" => "Installing",
        "Remove" => "Removing",
        "Update" => "Updating",
        "Refresh" => "Refreshing",
        "Clean" => "Cleaning",
        "Add" => "Adding",
        "Enable" => "Enabling",
        "Disable" => "Disabling",
        "Change" => "Changing",
        "Open" => "Opening",
        _ => return format!("{title}…"),
    };
    if rest.is_empty() {
        format!("{running}…")
    } else {
        format!("{running} {rest}…")
    }
}
pub(super) fn operation_title(operation: &Operation) -> String {
    operation_title_named(operation, &Names::new())
}
/// The name people know a package by: its display name when the change
/// was confirmed from a row, otherwise the name in its identity.
pub(super) fn display_name_for(id: &PackageId, names: &Names) -> String {
    names
        .get(id)
        .filter(|name| !name.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| package_name(id).to_owned())
}
/// Like `operation_title`, with the package's display name when known.
pub(super) fn operation_title_named(operation: &Operation, names: &Names) -> String {
    match operation {
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id) => {
            let action = action_name(operation);
            let name = display_name_for(id, names);
            // A tool that is its own source doesn't need naming twice.
            if name == pkgdeck_core::backends::display_name(&id.backend) {
                format!("{action} {name}")
            } else {
                format!("{action} {name} ({})", source_display_name(&id.backend))
            }
        }
        // The row's title already names what it cleans.
        Operation::Clean(id) if names.cleanup.contains_key(id) => {
            format!("Clean {}", names.cleanup[id])
        }
        _ => operation_label(operation)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned(),
    }
}
/// The package name shown for an identity. A downloaded AppImage shows its
/// file name, and a reference such as a Flatpak ref wins over the name
/// (except an App Store ID).
pub(super) fn package_name(id: &PackageId) -> &str {
    match id.reference.as_deref() {
        // The App Store ID only selects the app; people know it by name.
        Some(_) if id.backend == "mas" => &id.name,
        // A local AppImage's reference is its checksum; show the file.
        Some(_) if id.backend == "appimage" => id
            .name
            .split(['?', '#'])
            .next()
            .unwrap_or(&id.name)
            .rsplit('/')
            .next()
            .unwrap_or(&id.name),
        Some(reference) if !reference.starts_with("artifact:") => reference,
        _ => &id.name,
    }
}
pub(super) fn operation_label(operation: &Operation) -> String {
    let (action, id) = match operation {
        Operation::Install(id) => ("Install", id),
        Operation::Remove(id) => ("Remove", id),
        Operation::Upgrade(id) => ("Update", id),
        Operation::Refresh { backend } => {
            return format!("Refresh {} package lists", source_display_name(backend))
        }
        Operation::UpgradeAll { backend } => {
            return format!("Update all {} packages", source_display_name(backend))
        }
        Operation::Clean(id) => {
            return format!("Clean {} ({})", id.key, source_display_name(&id.backend))
        }
    };
    format!(
        "{action} {}\nSource: {}\nArchitecture: {}\nScope: {}",
        package_name(id),
        source_display_name(&id.backend),
        id.architecture,
        scope_word(&id.scope)
    )
}
pub(super) fn action_name(operation: &Operation) -> &'static str {
    match operation {
        Operation::Install(_) => "Install",
        Operation::Remove(_) => "Remove",
        Operation::Upgrade(_) | Operation::UpgradeAll { .. } => "Update",
        Operation::Refresh { .. } => "Refresh",
        Operation::Clean(_) => "Clean",
    }
}
pub(super) fn confirmation_preview(
    operation: &Operation,
    packages: &[Package],
    cleanup: &[CleanupItem],
    plan: Option<&TransactionPlan>,
) -> Value {
    let mut lines = vec![operation_label(operation)];
    let mut summary = vec![operation_label(operation)];
    let mut title = action_name(operation).to_owned();
    let mut icon = None;
    // Installing or updating one app needs no second look. Anything that
    // removes, changes more than that app, or moves files is reviewed.
    let mut review = !matches!(operation, Operation::Install(_) | Operation::Upgrade(_));
    if let Some(package) = packages.iter().find(|package| match operation {
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id) => {
            package.id == *id
        }
        _ => false,
    }) {
        if let Some(word) = replacing_action(operation, package) {
            title = word.to_owned();
            lines[0] = lines[0].replacen("Install", word, 1);
        }
        title = format!(
            "{} {}",
            title,
            if package.display_name.is_empty() {
                &package.id.name
            } else {
                &package.display_name
            }
        );
        let source = source_display_name(&package.id.backend);
        let place = match &package.id.scope {
            Scope::System | Scope::User { .. } => {
                source_and_scope(&package.id.backend, &package.id.scope)
            }
            Scope::Environment { path } => {
                lines.push(format!("Location: {}", path.display()));
                source
            }
        };
        summary[0] = format!("{title}\n{place}");
        if !package.display_name.is_empty() && package.display_name != package.id.name {
            lines.insert(1, package.display_name.clone());
        }
        let installed = known_version(package.installed_version.as_deref());
        let candidate = known_version(package.candidate_version.as_deref());
        // An up-to-date package can report the same version twice, as APT
        // does: only an update is a new build.
        let rebuild =
            package.update == UpdateAvailability::Available && is_rebuild(installed, candidate);
        if let Some(version) = installed {
            lines.push(format!("Installed: {version}"));
        }
        match candidate {
            Some(_) if rebuild => lines.push("Available: new build".into()),
            Some(version) => lines.push(format!("Available: {version}")),
            None => {}
        }
        // The version line says what changes: old → new for an update, the
        // version that goes for a removal, the one that arrives for an install.
        match (operation, installed, candidate) {
            (Operation::Remove(_), Some(old), _) => summary.push(old.into()),
            // The source rebuilt the same version.
            (Operation::Upgrade(_), Some(old), _) if rebuild => {
                summary.push(format!("{old} (new build)"))
            }
            (_, Some(old), Some(new)) if old != new => summary.push(format!("{old} → {new}")),
            (_, Some(version), _) | (_, None, Some(version)) => summary.push(version.into()),
            _ => {}
        }
        if package.id.backend == "fwupd" {
            lines.push(package.summary.clone());
            summary.push(package.summary.clone());
        }
        // An AppImage being installed shows what it is, like a store page.
        if package.id.backend == "appimage" && matches!(operation, Operation::Install(_)) {
            if !package.summary.is_empty() {
                summary.push(package.summary.clone());
            }
            icon.clone_from(&package.icon);
        }
        if (package.id.backend == "appimage"
            || package.id.reference.as_deref().is_some_and(|value| {
                value.starts_with("local-deb:")
                    || value.starts_with("flatpakref:")
                    || value.starts_with("artifact:")
            }))
            && matches!(operation, Operation::Install(_))
        {
            lines.push(package.summary.clone());
        }
    }
    if let Operation::Clean(id) = operation {
        if let Some(item) = cleanup.iter().find(|item| item.id == *id) {
            title = format!("Clean {}", item.title);
            lines.push(item.preview.clone());
            summary.push(item.preview.clone());
            lines.extend(cleanup_frees(&[item]));
            summary.extend(cleanup_frees(&[item]));
        }
    }
    if let Operation::Refresh { backend } = operation {
        title = format!("Refresh {}", source_display_name(backend));
    }
    if !matches!(
        operation,
        Operation::Install(_) | Operation::Remove(_) | Operation::Upgrade(_)
    ) {
        summary[0] = title.clone();
    }
    // What follows the name, source and version is worth saying on an app
    // page too, which already shows those.
    let notes_from = summary.len();
    // A new repository is worth a second look, whatever the app.
    if let Operation::Install(id) = operation {
        if adds_flatpak_remote(id) {
            review = true;
            let note = format!(
                "Also adds the {} repository to {}.",
                id.remote.as_deref().unwrap_or_default(),
                if id.scope == Scope::System {
                    "System"
                } else {
                    "User"
                }
            );
            lines.push(note.clone());
            summary.push(note);
        }
    }
    let mut other_changes = Vec::new();
    if let Some(plan) = plan {
        let requested_name = match operation {
            Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id) => {
                Some(id.name.as_str())
            }
            _ => None,
        };
        let requested_action = match operation {
            Operation::Install(_) => Some(PlannedAction::Install),
            Operation::Remove(_) => Some(PlannedAction::Remove),
            Operation::Upgrade(_) => Some(PlannedAction::Upgrade),
            _ => None,
        };
        // Managing an AppImage moves the very file in; nothing is downloaded.
        let moving = plan.adopts.is_some() && operation.backend() == "appimage";
        let describe = |change: &PlannedChange| {
            let action = match change.action {
                PlannedAction::Install => "Install",
                PlannedAction::Remove => "Remove",
                PlannedAction::Upgrade => "Update",
            };
            let (installed, candidate) = (
                known_version(change.installed_version.as_deref()),
                known_version(change.candidate_version.as_deref()),
            );
            let version = match (installed, candidate) {
                // The source rebuilt the same version.
                (Some(old), Some(new)) if old == new && change.action == PlannedAction::Upgrade => {
                    format!(" ({old}, new build)")
                }
                (Some(old), Some(new)) if old == new || change.action == PlannedAction::Remove => {
                    format!(" ({old})")
                }
                (Some(old), Some(new)) => format!(" ({old} → {new})"),
                (Some(old), None) => format!(" ({old})"),
                (None, Some(new)) => format!(" ({new})"),
                (None, None) => String::new(),
            };
            if moving && change.action == PlannedAction::Install {
                let version = candidate
                    .map(|version| format!(" {version}"))
                    .unwrap_or_default();
                return format!("Move {}{version} into PkgDeck", change.name);
            }
            format!("{action} {}{version}", change.name)
        };
        let requested = plan
            .changes
            .iter()
            .filter(|change| {
                Some(change.name.as_str()) == requested_name
                    && Some(change.action) == requested_action
            })
            .map(describe)
            .collect::<Vec<_>>();
        if !requested.is_empty() {
            lines.push(format!("Selected: {}", requested.join(", ")));
        }
        let changes = plan
            .changes
            .iter()
            .filter(|change| {
                Some(change.name.as_str()) != requested_name
                    || Some(change.action) != requested_action
            })
            .map(describe)
            .collect::<Vec<_>>();
        review |= !changes.is_empty() || plan.adopts.is_some();
        other_changes.clone_from(&changes);
        if !changes.is_empty() {
            let removals = plan
                .changes
                .iter()
                .filter(|change| {
                    change.action == PlannedAction::Remove
                        && (Some(change.name.as_str()) != requested_name
                            || Some(change.action) != requested_action)
                })
                .map(|change| change.name.as_str())
                .collect::<Vec<_>>();
            summary.push(format!(
                "{} other {} will change",
                changes.len(),
                if changes.len() == 1 {
                    "package"
                } else {
                    "packages"
                }
            ));
            if !removals.is_empty() {
                summary.push(format!("Removes: {}", removals.join(", ")));
            }
        }
        if plan.restart_required == Some(true) {
            summary.push("Restart required".into());
        }
        if !changes.is_empty() {
            lines.push(format!("Other changes:\n{}", changes.join("\n")));
        }
        let mut impact = Vec::new();
        if let Some(bytes) = plan.download_bytes {
            impact.push(format!("Download: {}", pkgdeck_core::disk::size(bytes)));
        }
        if let Some(bytes) = plan.disk_bytes {
            impact.push(format!(
                "Disk: {}{}",
                if bytes < 0 { "-" } else { "+" },
                pkgdeck_core::disk::size(bytes.unsigned_abs())
            ));
        }
        if !impact.is_empty() {
            lines.push(impact.join(", "));
        }
    } else if matches!(
        operation,
        Operation::Install(_) | Operation::Remove(_) | Operation::Upgrade(_)
    ) && operation.backend() != "appimage"
    {
        // AppImages carry everything they need.
        summary.push("Other changes may be required.".into());
    }
    if matches!(operation, Operation::Remove(_)) {
        summary.push("App data may remain after removal.".into());
    }
    if title.chars().count() > 36 {
        title = format!("{}…", title.chars().take(35).collect::<String>());
    }
    let flatpak_scope = match operation {
        // An installed copy stays where it is.
        Operation::Install(id)
            if !packages
                .iter()
                .any(|package| package.id == *id && package.installed_version.is_some()) =>
        {
            opened_flatpak_scope(id)
        }
        _ => "",
    };
    json!({"action": title, "body": lines.join("\n\n"), "summary": summary.join("\n"), "details": lines.iter().skip(1).filter(|line| !summary.contains(line)).cloned().collect::<Vec<_>>().join("\n\n"), "flatpak_scope": flatpak_scope, "icon": icon, "review": review || !flatpak_scope.is_empty(), "notes": summary.get(notes_from..).unwrap_or_default(), "changes": other_changes})
}
/// What installing `package` really does when a copy of it is already
/// there, as an opened file or link can: **Update**, **Reinstall** or
/// **Downgrade**.
pub(super) fn replacing_action(operation: &Operation, package: &Package) -> Option<&'static str> {
    package.installed_version.as_ref()?;
    matches!(operation, Operation::Install(id) if *id == package.id)
        .then(|| pkgdeck_core::installed_copy::action(package))
        .filter(|word| !word.is_empty())
}
/// A finished install that replaced the opened app's copy says what it did.
/// It has no Undo: removing the app wouldn't bring the old version back.
pub(super) fn note_replaced_copy(notice: &mut Value, job: &Job, opened: Option<&Package>) {
    let Some(package) = opened else {
        return;
    };
    let word = job
        .operations()
        .iter()
        .find_map(|operation| replacing_action(operation, package));
    let Some(word) = word.filter(|_| notice["kind"] == "success") else {
        return;
    };
    notice["undo"] = json!(false);
    notice["undo_action"] = json!("");
    // `write_notice` gives every success notice a title.
    let title = notice["title"]
        .as_str()
        .expect("a success notice has a title")
        .replacen("Install", word, 1);
    notice["title"] = json!(title);
}
/// Where a Flatpak opened from a file or link installs, as the word its
/// **User** / **System** choice shows. Empty for anything else, and for
/// a scope Flatpak can't be told to install into.
pub(super) fn opened_flatpak_scope(id: &PackageId) -> &'static str {
    let opened = id.backend == "flatpak"
        && id.reference.as_deref().is_some_and(|value| {
            value.starts_with("flatpakref:") || value.starts_with("artifact:flatpak:")
        });
    match &id.scope {
        Scope::System if opened => "system",
        Scope::User { .. } if opened => "user",
        _ => "",
    }
}
/// The app page of an opened file or link: the `details` shape, plus where
/// it came from and what its button does.
pub(super) fn opened_page(details: &PackageDetails, action: &str) -> Value {
    opened_page_with(details, action, crate::metadata::cached_info)
}
pub(super) fn opened_page_with(
    details: &PackageDetails,
    action: &str,
    cached_info: impl FnOnce(&Package) -> Option<crate::metadata::AppInfo>,
) -> Value {
    let package = &details.package;
    let info = cached_info(package);
    // A reference with no comment starts with where it came from, which
    // the page already shows.
    let summary = package
        .summary
        .lines()
        .next()
        .filter(|line| !line.starts_with("Reference: "))
        .unwrap_or_default();
    let description = info
        .as_ref()
        .map(|info| info.description.clone())
        .filter(|description| !description.is_empty())
        .unwrap_or_else(|| details.description.clone());
    let location = match package.id.reference.as_deref() {
        // After its hash, the file or link it came from.
        Some(reference)
            if reference.starts_with("local-deb:") || reference.starts_with("flatpakref:") =>
        {
            reference
                .splitn(3, ':')
                .nth(2)
                .unwrap_or_default()
                .to_owned()
        }
        _ => package.id.name.clone(),
    };
    let mut row = package_row(package, &[], None);
    row["summary"] = json!(summary);
    json!({
        "package": row,
        "description": description,
        "homepage": details.homepage.clone().or_else(|| info.as_ref().and_then(|i| i.homepage.clone())),
        "publisher": info.as_ref().and_then(|i| i.publisher.clone()),
        "license": info.as_ref().and_then(|i| i.license.clone()),
        "dependencies": details.dependencies,
        "screenshots": info.as_ref().map(|i| i.screenshots.clone()).unwrap_or_default(),
        "location": location,
        "action": action,
        "launchable": package.installed_version.is_some() && launchable_flatpak(package),
        "runnable": runnable_file(package).is_some(),
        "flatpak_scope": if package.installed_version.is_none() {
            opened_flatpak_scope(&package.id)
        } else {
            ""
        },
    })
}
/// An AppImage file that isn't installed yet, which can still start from
/// where it is.
pub(super) fn runnable_file(package: &Package) -> Option<&std::path::Path> {
    let path = std::path::Path::new(&package.id.name);
    (package.id.backend == "appimage" && package.installed_version.is_none() && path.is_absolute())
        .then_some(path)
}
/// A Flatpak app an opened file or link names, not a runtime: it can start
/// once it's installed.
pub(super) fn launchable_flatpak(package: &Package) -> bool {
    package.id.backend == "flatpak"
        && !package
            .summary
            .lines()
            .any(|line| line.starts_with("Runtime: "))
}
/// The list rows for `packages`, in order, with the apps each one shares.
pub(super) fn package_rows(packages: &[Package]) -> Vec<Value> {
    let same = same_app_sources_all(packages);
    let groups = same_app_group_keys_all(packages);
    packages
        .iter()
        .zip(same.into_iter().zip(groups))
        .map(|(p, (from, group))| package_row(p, &from, group.as_deref()))
        .collect()
}
/// Encoded rows for exactly these packages.
pub(super) struct PreparedRows {
    pub(super) packages: Vec<Package>,
    pub(super) json: String,
}
impl PreparedRows {
    pub(super) fn new(packages: &[Package]) -> Box<Self> {
        Box::new(Self {
            packages: packages.to_vec(),
            json: serde_json::to_string(&package_rows(packages)).expect("serializable rows"),
        })
    }
}
/// Rows made on a worker, newest last. A few are kept: a preload's rows are
/// used when its section opens, which may be after other loads. The cache
/// saves the window the work of encoding rows, so it holds only a few of them
/// and never more than its budget: a list of tens of thousands of packages
/// must not be kept four times over.
#[derive(Default)]
pub(super) struct RowsCache(pub(super) Vec<PreparedRows>);
impl RowsCache {
    pub(super) const CAPACITY: usize = 4;
    /// What every snapshot kept here may add up to. The packages count by
    /// their own size, which leaves out the strings behind them, so this
    /// bounds the order of a few large lists rather than an exact figure.
    pub(super) const BUDGET: usize = 64 * 1024 * 1024;
    pub(super) fn size(rows: &PreparedRows) -> usize {
        rows.json.len() + rows.packages.len() * std::mem::size_of::<Package>()
    }
    pub(super) fn insert(&mut self, rows: PreparedRows) {
        self.0.retain(|kept| kept.packages != rows.packages);
        while !self.0.is_empty()
            && (self.0.len() >= Self::CAPACITY
                || Self::size(&rows) + self.0.iter().map(Self::size).sum::<usize>() > Self::BUDGET)
        {
            self.0.remove(0);
        }
        self.0.push(rows);
    }
    /// The encoded rows for `packages`, made on a worker or here.
    pub(super) fn json(&self, packages: &[Package]) -> String {
        self.0
            .iter()
            .rev()
            .find(|kept| kept.packages == packages)
            .map(|kept| kept.json.clone())
            .unwrap_or_else(|| {
                serde_json::to_string(&package_rows(packages)).expect("serializable rows")
            })
    }
}
/// `rows`, an encoded array, with `more` rows appended.
pub(super) fn append_rows(mut rows: String, more: &[Value]) -> String {
    if more.is_empty() {
        return rows;
    }
    let more = serde_json::to_string(more).expect("serializable rows");
    rows.pop();
    if rows.len() > 1 {
        rows.push(',');
    }
    rows.push_str(&more[1..]);
    rows
}
pub(super) fn package_row(p: &Package, same_from: &[String], same_group: Option<&str>) -> Value {
    json!({"name": p.id.name, "display_name": p.display_name, "source": p.id.backend, "architecture": p.id.architecture,
        "remote": p.id.remote, "reference": p.id.reference, "scope": p.id.scope, "scope_label": scope_label(&p.id.scope), "summary": p.summary, "installed": p.installed_version,
        "candidate": p.candidate_version, "update": p.update, "kind": "package", "icon": p.icon,
        "same_app_from": same_from, "same_app_group": same_group, "adopt_with": p.adopt_with, "waiting_until": p.waiting_until})
}
pub(super) fn update_detail_name(
    packages: &mut [Package],
    rows: &str,
    detail: &Package,
) -> Option<Vec<Value>> {
    if detail.display_name.is_empty() {
        return None;
    }
    let index = packages.iter().position(|package| {
        package.id == detail.id && package.display_name != detail.display_name
    })?;
    let mut rows: Vec<Value> = serde_json::from_str(rows).ok()?;
    rows.get_mut(index)?
        .as_object_mut()?
        .insert("display_name".into(), json!(detail.display_name));
    packages[index]
        .display_name
        .clone_from(&detail.display_name);
    Some(rows)
}
