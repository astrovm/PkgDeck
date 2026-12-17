use super::*;

impl Controller {
    pub(super) fn apply(&mut self, result: Result<Payload, EngineError>) {
        // A newer view or query owns the next visible report. A cancelled
        // worker can still race one final partial into the channel, so none
        // of its successful payloads may replace the new query's empty state.
        // Details still warm the cache: the lookup already ran, and choosing
        // that package again must not start another one.
        if matches!(self.queued, Some(Job::Load(..)))
            && result.is_ok()
            && !matches!(result, Ok(Payload::Details(_)))
        {
            return;
        }
        match result {
            Ok(Payload::BackgroundUpdates(report)) => self.finish_background_check(report),
            // Settled where the retry's reply arrives, behind everything.
            Ok(Payload::RetriedCleans(..)) => {}
            Ok(Payload::AutoCleaned {
                cleaned,
                failed,
                bytes,
                tasks,
                started_at,
            }) => {
                let now = epoch_seconds();
                self.auto_cleaned_at = now;
                self.record_auto_clean(tasks, started_at);
                if cleaned > 0 {
                    // Cleaning may remove packages, images and caches lists show.
                    self.apply(Ok(Payload::Written(OperationOutcome::default())));
                }
                let mut state: Value =
                    serde_json::from_str(&self.background_state().to_string()).unwrap_or_default();
                if !state.is_object() {
                    state = json!({});
                }
                state["cleaned_at"] = json!(now);
                state["cleaned"] = json!({"tasks": cleaned, "failed": failed, "bytes": bytes});
                state["notify"] = json!(false);
                self.set_background_state(encoded(state));
            }
            Err(e) => {
                if let Some(entry) = self.revalidating.take() {
                    self.fail_revalidation(entry);
                }
                // A superseded Details job ends cancelled once its replacement
                // is queued; that abort carries no news worth flashing.
                let superseded = matches!(e, EngineError::Cancelled) && self.queued.is_some();
                if !superseded {
                    let sudo = self.sudo;
                    self.set_status(plain_error(&e, None, sudo));
                }
            }
            // An opened file or link gets its own app page; Install there
            // previews the change.
            Ok(Payload::OpenPackage(mut details)) => {
                if self.opened_flatpaks_for_system
                    && details.package.installed_version.is_none()
                    && !opened_flatpak_scope(&details.package.id).is_empty()
                {
                    details.package.id.scope = Scope::System;
                }
                let action = if details.package.adopt_with.as_deref() == Some("appimage") {
                    "Manage"
                } else {
                    pkgdeck_core::installed_copy::action(&details.package)
                };
                let data = opened_page(&details, action);
                // Only the published rows may be addressed by a list index.
                self.opened_package = Some(details.package);
                self.set_opened(encoded(data));
            }
            Ok(Payload::OpenRepository(import)) => {
                let action = if import.suffix == "ymp" {
                    "Open native installer".to_owned()
                } else {
                    format!("Add {}", import.name)
                };
                let scope = if import.backend == "flatpak" {
                    "User"
                } else {
                    "System"
                };
                let summary = format!(
                    "{action}\n{}, {scope}",
                    source_display_name(&import.backend)
                );
                let details = format!("{}\n{}", import.description, import.source);
                self.set_confirmation_data(encoded(json!({"action": action, "body": summary, "summary": summary, "details": details})));
                self.set_confirmation(summary);
                self.pending = Some(Job::ImportRepository(import));
            }
            Ok(Payload::UpgradePreview(operations, count, apt_plan, rows)) => {
                if let Some(entry) = self.revalidating.take() {
                    if matches!(&entry.job, Job::UpgradeAll(previous, plan) if previous == &operations && plan == &apt_plan)
                    {
                        self.validated_confirmed = Some(entry);
                        return;
                    }
                    self.fail_revalidation(entry);
                }
                // With removals turned off in Settings, APT is left out when
                // its plan removes anything.
                let apt_all = |op: &Operation| matches!(op, Operation::UpgradeAll { backend } if backend == "apt");
                let apt_omission = apt_plan.as_ref().and_then(|plan| {
                    if plan.has_downgrades() {
                        Some("\nAPT is left out because it would downgrade installed packages.".into())
                    } else if !self.allow_removals && !plan.removals.is_empty() {
                        Some(format!(
                            "\nAPT is left out: it would remove {}. Turn on Allow removals in Settings to include it.",
                            plan.removals.join(", ")
                        ))
                    } else if plan.upgrades.is_empty() && plan.installs.is_empty() && plan.removals.is_empty() {
                        Some("\nAPT has no updates ready.".into())
                    } else {
                        None
                    }
                });
                let (operations, apt_plan, left_out) = match apt_omission {
                    Some(note) => {
                        let rest: Vec<_> =
                            operations.into_iter().filter(|op| !apt_all(op)).collect();
                        (rest, None, note)
                    }
                    None => (operations, apt_plan, String::new()),
                };
                if operations.is_empty() {
                    self.set_status(left_out.trim());
                    return;
                }
                let packages = rows.as_deref().unwrap_or(&self.packages);
                let labels = operations
                    .iter()
                    .map(|operation| confirmation_label(operation, packages))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let apt = apt_plan.as_ref().map_or_else(String::new, apt_extra);
                let removals = apt_plan.as_ref().map_or_else(String::new, |plan| {
                    if plan.removals.is_empty() {
                        String::new()
                    } else {
                        format!("\nRemoves: {}", plan.removals.join(", "))
                    }
                });
                let displayed_apt_plan =
                    apt_plan.as_ref().filter(|_| operations.iter().any(apt_all));
                let (items, count) = if let Some(plan) = displayed_apt_plan {
                    let other_operations: Vec<_> = operations
                        .iter()
                        .filter(|op| !apt_all(op))
                        .cloned()
                        .collect();
                    let mut items = update_items(&other_operations, packages);
                    items.extend(apt_update_items(plan));
                    let count = items.len();
                    (items, count)
                } else {
                    let items = update_items(&operations, packages);
                    let count = if left_out.is_empty() {
                        count
                    } else {
                        items.len()
                    };
                    (items, count)
                };
                let noun = if count == 1 { "package" } else { "packages" };
                let warning = if count > 1 {
                    "\nIf one update fails, the others can still finish."
                } else {
                    ""
                };
                let failed_sources = self
                    .failures
                    .iter()
                    .filter(|failure| read_failed(failure))
                    .count();
                let incomplete = if failed_sources == 0 {
                    String::new()
                } else {
                    let (noun, them) = if failed_sources == 1 {
                        ("source", "it")
                    } else {
                        ("sources", "them")
                    };
                    format!("\n{failed_sources} {noun} could not be checked. Updates from {them} are not included.")
                };
                self.set_confirmation_data(encoded(json!({"action":"Update", "body": format!("{count} listed {noun}{incomplete}{left_out}{apt}\n\n{labels}"), "summary": format!("Update {count} {noun}{removals}{warning}{incomplete}{left_out}"), "details": format!("{incomplete}{left_out}{apt}").trim(), "items": items})));
                self.set_confirmation(
                    format!("Update all {count} listed {noun}?{incomplete}{left_out}{apt}\n\n{labels}\n\nContinue?"),
                );
                self.pending = Some(Job::UpgradeAll(operations, apt_plan));
            }
            Ok(Payload::OperationPreview(operation, plan, opened)) => {
                if let Some(entry) = self.revalidating.take() {
                    if matches!(&entry.job, Job::Write(previous, reviewed, file) if previous == &operation && reviewed == &plan && file == &opened)
                    {
                        self.validated_confirmed = Some(entry);
                        return;
                    }
                    self.fail_revalidation(entry);
                }
                let data = confirmation_preview(
                    &operation,
                    opened
                        .as_deref()
                        .map(std::slice::from_ref)
                        .unwrap_or(&self.packages),
                    &self.cleanup,
                    plan.as_deref(),
                );
                let body = data["body"].as_str().unwrap_or_default().to_owned();
                self.set_confirmation_data(encoded(data));
                self.set_confirmation(body);
                self.review_one(Job::Write(operation, plan, opened));
            }
            Ok(Payload::AdoptionPreview(cask, operation, plan)) => {
                let mut data = confirmation_preview(
                    &operation,
                    std::slice::from_ref(&*cask),
                    &[],
                    Some(&plan),
                );
                // Say what happens in people's words: Homebrew takes over the
                // checked copy where it is; PkgDeck moves an AppImage in.
                let (manager, app) = if cask.id.backend == "appimage" {
                    ("PkgDeck", cask.display_name.clone())
                } else {
                    let app = self
                        .packages
                        .iter()
                        .find(|row| {
                            row.id.backend == "macos-apps"
                                && plan.adopts.as_deref()
                                    == Some(std::path::Path::new(&row.id.name))
                        })
                        .map(|row| row.display_name.clone())
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| cask.display_name.clone());
                    ("Homebrew", app)
                };
                data["action"] = json!(format!("Manage with {manager}"));
                data["notes"] = json!([plan.native_preview]);
                data["body"] = json!(format!(
                    "{}\n\n{}",
                    plan.native_preview,
                    data["body"].as_str().unwrap_or_default()
                ));
                data["summary"] = json!(format!(
                    "Manage {app} with {manager}\n{}\n{}",
                    source_display_name(&cask.id.backend),
                    plan.native_preview
                ));
                let body = data["body"].as_str().unwrap_or_default().to_owned();
                self.names.insert(cask.id.clone(), app);
                self.set_confirmation_data(encoded(data));
                self.set_confirmation(body);
                self.review_one(Job::Write(operation, Some(plan), None));
            }
            Ok(Payload::AdoptAllPreview(mut plans, skipped)) => {
                if plans.len() == 1 && skipped.is_empty() {
                    let (package, operation, plan) = plans.remove(0);
                    return self.apply(Ok(Payload::AdoptionPreview(
                        Box::new(package),
                        operation,
                        plan,
                    )));
                }
                if plans.is_empty() {
                    self.set_status("No AppImage installed some other way can be moved in now.");
                    return;
                }
                let count = plans.len();
                let moves: Vec<String> = plans
                    .iter()
                    .map(|(package, _, plan)| {
                        let version = plan
                            .changes
                            .first()
                            .and_then(|change| change.candidate_version.as_deref())
                            .map(|version| format!(" {version}"))
                            .unwrap_or_default();
                        format!("Move {}{version} into PkgDeck", package.display_name)
                    })
                    .collect();
                let mut notes = vec![
                    "Moves them into PkgDeck's folder and replaces their menu entries.".to_owned(),
                ];
                if !skipped.is_empty() {
                    notes.push(format!("Left as they are: {}", skipped.join(", ")));
                }
                let noun = if count == 1 { "AppImage" } else { "AppImages" };
                let summary = format!("Manage {count} {noun} with PkgDeck\n{}", notes.join("\n"));
                let body = format!("{}\n\n{}", notes.join("\n"), moves.join("\n"));
                // Each move installs its own row (`plan_appimage_adoption`),
                // so the row's name is the move's name too.
                for (package, _, _) in &plans {
                    let name = package.display_name.clone();
                    self.names.insert(package.id.clone(), name);
                }
                let mut writes = plans
                    .into_iter()
                    .map(|(_, operation, plan)| Job::Write(operation, Some(plan), None));
                let first = writes.next();
                let owner = first.as_ref().map(Job::operations).unwrap_or_default();
                self.pending_more = (owner, writes.collect());
                self.set_confirmation_data(encoded(json!({
                    "action": "Manage all", "review": true, "summary": summary,
                    "body": body, "notes": notes, "changes": moves, "details": moves.join("\n")
                })));
                self.set_confirmation(body);
                self.pending = first;
            }
            Ok(Payload::CleanupPlan(item)) => {
                let confirmation = clean_confirmation(&[&item]);
                let body = confirmation["body"].as_str().unwrap_or_default().to_owned();
                let action = confirmation["action"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                self.set_confirmation_data(encoded(confirmation));
                self.set_confirmation(format!("{action}?\n\n{body}"));
                self.pending = Some(Job::CleanAll(vec![Operation::Clean(item.id.clone())]));
                self.page_cleanup = vec![item];
            }
            Ok(Payload::ManifestExport(count)) => {
                self.set_status(format!("Exported {count} packages."));
            }
            Ok(Payload::ManifestPreview(preview)) => {
                self.set_manifest_preview(encoded(preview));
                self.set_status("Inventory preview ready.");
            }
            Ok(Payload::CleanPreview(operations, mut fresh)) => {
                if let Some(entry) = self.revalidating.take() {
                    let selected: Vec<_> = fresh
                        .iter()
                        .filter(|item| operations.contains(&Operation::Clean(item.id.clone())))
                        .cloned()
                        .collect();
                    let page: Vec<_> = self
                        .page_cleanup
                        .iter()
                        .map(|item| item.id.clone())
                        .collect();
                    fresh.retain(|item| !page.contains(&item.id));
                    if selected == entry.cleanup_preview {
                        self.cleanup = fresh;
                        self.validated_confirmed = Some(entry);
                        return;
                    }
                    self.fail_revalidation(entry);
                    self.cleanup = fresh;
                    if selected.is_empty() {
                        self.set_status("Queued cleanup is no longer available.");
                        return;
                    }
                    let operations: Vec<_> = selected
                        .iter()
                        .map(|item| Operation::Clean(item.id.clone()))
                        .collect();
                    let mut confirmation = clean_confirmation(&selected.iter().collect::<Vec<_>>());
                    let body = confirmation["labels"].clone();
                    confirmation["body"] = body.clone();
                    self.set_confirmation_data(encoded(confirmation));
                    self.set_confirmation(body.as_str().unwrap_or_default());
                    self.pending = Some(Job::CleanAll(operations));
                }
            }
            Ok(Payload::RetryPackages(source, retry)) => {
                self.view_cache.expire();
                self.invalidate_prefetch();
                let report = merge_retried_packages(
                    &self.packages,
                    &self.failures,
                    self.successful_sources(),
                    std::slice::from_ref(&source),
                    retry,
                );
                self.retrying_sources = Some(vec![source]);
                self.apply(Ok(Payload::Packages(report)));
                self.retrying_sources = None;
            }
            Ok(Payload::RetryFailedUpdates(sources, retry)) => {
                self.view_cache.expire();
                self.invalidate_prefetch();
                let report = merge_retried_packages(
                    &self.packages,
                    &self.failures,
                    self.successful_sources(),
                    &sources,
                    retry,
                );
                self.retrying_sources = Some(sources);
                self.apply(Ok(Payload::Packages(report)));
                self.retrying_sources = None;
            }
            Ok(Payload::RetryCleanup(source, retry)) => {
                self.view_cache.expire();
                self.invalidate_prefetch();
                let mut items = self.cleanup.clone();
                items.retain(|item| item.id.backend != source);
                items.extend(retry.items);
                items.sort_by(|a, b| a.id.cmp(&b.id));
                let mut failures = self.failures.clone();
                failures.retain(|failure| failure.backend != source);
                failures.extend(retry.failures);
                self.apply(Ok(Payload::Cleanup(CleanupReport { items, failures })));
            }
            Ok(Payload::RetrySources(source, retry)) => {
                self.view_cache.expire();
                self.invalidate_prefetch();
                let mut sources = self.sources.clone();
                sources.retain(|row| row.backend != source);
                sources.extend(retry);
                sources.sort_by(|a, b| a.backend.cmp(&b.backend));
                self.apply(Ok(Payload::Sources(sources)));
            }
            Ok(Payload::Packages(report)) => {
                let sudo = self.sudo;
                let loading = self.worker.is_some();
                self.set_package_report_state(&report, loading);
                let failure_rows: Vec<_> = report.failures.iter().map(|failure| {
                    json!({"kind": "failure", "name": failure.backend, "source": failure.backend,
                        "display_name": source_display_name(&failure.backend),
                        "summary": plain_error(&failure.error, Some(&failure.backend), sudo), "failure_kind": failure_kind(&failure.error), "available": false})
                }).collect();
                let rows = append_rows(self.prepared_rows.json(&report.packages), &failure_rows);
                let failed: Vec<_> = report
                    .failures
                    .iter()
                    .filter(|failure| read_failed(failure))
                    .collect();
                let status = if failed.is_empty() {
                    format!("{} packages", report.packages.len())
                } else {
                    format!(
                        "{} packages\n{}",
                        report.packages.len(),
                        failed
                            .iter()
                            .map(|f| about_source(
                                &source_display_name(&f.backend),
                                &plain_error(&f.error, Some(&f.backend), sudo)
                            ))
                            .collect::<Vec<_>>()
                            .join("\n")
                    )
                };
                self.packages = report.packages;
                self.failures = report.failures;
                self.set_rows(rows);
                self.set_status(status);
                self.publish_held_updates();
                if self.worker.is_none() {
                    self.settle_failures(None);
                }
            }
            Ok(Payload::Cleanup(mut report)) => {
                // The biggest first; tasks that can't tell keep their order
                // at the end.
                report
                    .items
                    .sort_by_key(|item| std::cmp::Reverse(item.bytes.unwrap_or(0)));
                let sudo = self.sudo;
                let empty = report.items.is_empty();
                let mut rows: Vec<_> = report
                    .items
                    .iter()
                    .map(|item| {
                        json!({
                            "kind": "cleanup", "name": item.title, "display_name": item.title,
                            "source": item.id.backend, "summary": item.summary,
                            "cleanup_key": item.id.key, "cleanup_kind": item.kind,
                            "cleanup_opt_in": item.opt_in(),
                            "preview": item.preview, "bytes": item.bytes
                        })
                    })
                    .collect();
                rows.extend(report.failures.iter().map(|failure| {
                    json!({
                        "kind": "failure", "name": failure.backend, "source": failure.backend,
                        "display_name": source_display_name(&failure.backend),
                        "summary": plain_error(&failure.error, Some(&failure.backend), sudo),
                        "available": false
                    })
                }));
                let loading = self.worker.is_some();
                let incomplete = !report.failures.is_empty();
                let failures: Vec<_> = report
                    .failures
                    .iter()
                    .map(|failure| failure_entry(failure, sudo))
                    .collect();
                let last_success = self.last_success.clone();
                let phase = if loading {
                    "loading"
                } else if incomplete {
                    if empty {
                        "failed"
                    } else {
                        "partial"
                    }
                } else {
                    "complete"
                };
                let mut state =
                    json!({"phase": phase, "failures": failures, "last_success": last_success});
                if !loading {
                    state["checked_at"] = json!(epoch_seconds());
                }
                self.set_report_state(encoded(state));
                let frees: u64 = report.items.iter().filter_map(|item| item.bytes).sum();
                self.failures = report.failures.clone();
                self.settle_failures(Some(&report));
                self.cleanup = report.items;
                self.failures = report.failures;
                self.set_rows(encoded(rows));
                let status = if incomplete {
                    "Some cleanup sources could not be checked.".to_owned()
                } else if empty {
                    "Nothing to clean.".to_owned()
                } else if frees > 0 {
                    format!(
                        "About {} can be freed. Review a cleanup task before running it.",
                        pkgdeck_core::disk::size(frees)
                    )
                } else {
                    "Review a cleanup task before running it.".to_owned()
                };
                self.set_status(status);
            }
            Ok(Payload::Repositories(report)) => {
                self.view_cache.expire();
                self.invalidate_prefetch();
                self.invalidate_details();
                crate::metadata::invalidate();
                self.set_repositories(repositories_json(&report));
                self.set_status("Repositories loaded.");
            }
            Ok(Payload::Sources(sources)) => {
                let rows: Vec<_> = sources.iter().map(source_row).collect();
                let failures: Vec<_> = rows
                    .iter()
                    .filter(|row| row["check_failed"] == true)
                    .map(|row| json!({"source": row["source"], "kind": row["availability_kind"]}))
                    .collect();
                let last_success = self.last_success.clone();
                let phase = if failures.is_empty() {
                    "complete"
                } else if failures.len() == rows.len() {
                    "failed"
                } else {
                    "partial"
                };
                self.set_report_state(encoded(json!({
                    "phase": phase, "failures": failures, "last_success": last_success,
                    "checked_at": epoch_seconds()
                })));
                self.adopt_source_catalog(&rows);
                self.sources = sources;
                self.set_rows(encoded(rows));
                self.set_status("Source availability checked. Select a source for details.");
            }
            Ok(Payload::Details(details)) => {
                // A queued load is about to replace the rows. Keep the lookup
                // in the cache, and leave the panel until that load lands.
                let superseded = matches!(self.queued, Some(Job::Load(..)));
                // Provider metadata may improve a name after opening details.
                // Preserve inventory state and only update presentation fields.
                let rows = self.rows().to_string();
                if !superseded {
                    if let Some(rows) =
                        update_detail_name(&mut self.packages, &rows, &details.package)
                    {
                        self.set_rows(encoded(rows));
                        // Patch the name in cached sections instead of dropping
                        // them, so opening details never makes sections reload.
                        for (_, cached) in &mut self.view_cache.entries {
                            if let Some(rows) = update_detail_name(
                                &mut cached.packages,
                                &cached.rows.to_string(),
                                &details.package,
                            ) {
                                cached.rows = encoded(rows);
                            }
                        }
                    }
                }
                let info = crate::metadata::cached_info(&details.package);
                // A first look whose provider is still being asked online.
                let more = self.details_preview && crate::metadata::will_fetch(&details.package);
                let data = encoded(
                    json!({"package": package_row(&details.package, &same_app_sources(&self.packages, &details.package.id), None), "description": info.as_ref().filter(|i| !i.description.is_empty()).map(|i| &i.description).unwrap_or(&details.description), "homepage": details.homepage.as_ref().or_else(|| info.as_ref().and_then(|i| i.homepage.as_ref())), "publisher": info.as_ref().and_then(|i| i.publisher.as_ref()), "license": info.as_ref().and_then(|i| i.license.as_ref()), "dependencies": details.dependencies, "screenshots": info.as_ref().map(|i| &i.screenshots), "more": more, "data": details.data.as_ref().map(app_data_json)}),
                );
                // Bound memory use for large searches; reload and writes invalidate this snapshot.
                if self.detail_cache.len() >= 128 {
                    self.detail_cache.clear();
                }
                // Only complete details are reused when the row opens again.
                if !more {
                    self.detail_cache
                        .insert(details.package.id.clone(), data.clone());
                }
                // A superseded reply still warms the cache, but only the
                // current selection may take over the details panel.
                if !superseded && details_fresh(self.selected.as_ref(), &details) {
                    self.set_details(data);
                    self.set_status("Package details loaded.");
                }
            }
            Ok(Payload::Batch(ran)) => {
                // Native writes may change dependencies in other rows.
                self.apply(Ok(Payload::Written(OperationOutcome::default())));
                let sudo = self.sudo;
                self.set_status(ran.text(sudo));
            }
            Ok(Payload::CheckedUpdates(report, _)) => {
                self.apply(Ok(Payload::Packages(*report)));
            }
            Ok(Payload::Written(outcome)) => {
                crate::metadata::invalidate();
                self.invalidate_prefetch();
                self.engine_scope = None;
                self.invalidate_details();
                self.set_phase("stale");
                self.set_status(if outcome.cancellation_deferred {
                    "Finished before it could be cancelled. Changes were kept."
                } else {
                    "Done. Refreshing the package list."
                });
            }
        }
    }
}
