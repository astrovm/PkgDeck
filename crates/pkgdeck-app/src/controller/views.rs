use super::*;

impl Controller {
    pub fn open_input(&mut self, input: &str) {
        if input.to_string().trim().is_empty() {
            self.set_status("Choose an installation file.");
            return;
        }
        if self.foreground_worker() {
            self.queued = Some(Job::OpenInput(input.to_string()));
            self.set_status("The file will open when the current operation finishes.");
            return;
        }
        self.start(Job::OpenInput(input.to_string()));
    }
    /// The AppImage source: the person's own, or a test's data folder.
    pub(super) fn appimages(&self) -> AppImage {
        match &self.appimage_data {
            Some(data) => AppImage::with_data(data),
            None => AppImage::native(),
        }
    }
    /// The installed AppImage row at `index`.
    pub(super) fn installed_appimage(&self, index: i32) -> Option<Package> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.packages.get(i))
            .filter(|p| p.id.backend == "appimage" && p.installed_version.is_some())
            .cloned()
    }
    pub fn app_launch_settings(&mut self, index: i32) -> String {
        let Some(package) = self.installed_appimage(index) else {
            return "{}".into();
        };
        encoded(match self.appimages().launch_settings(&package.id) {
            Ok(settings) => json!({
                "arguments": settings.arguments,
                "environment": settings.environment.iter().map(|(name, value)| json!({"name": name, "value": value})).collect::<Vec<_>>(),
                "editable": settings.editable,
            }),
            Err(error) => json!({"error": plain_error(&error, None, false)}),
        })
    }
    pub fn save_app_launch_settings(
        &mut self,
        index: i32,
        arguments: &str,
        environment: &str,
    ) -> String {
        let Some(package) = self.installed_appimage(index) else {
            return "Nothing to change.".into();
        };
        let environment: Vec<(String, String)> = serde_json::from_str::<Vec<Value>>(environment)
            .unwrap_or_default()
            .iter()
            .map(|pair| {
                (
                    pair["name"].as_str().unwrap_or_default().trim().to_owned(),
                    pair["value"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .filter(|(name, _)| !name.is_empty())
            .collect();
        match self
            .appimages()
            .set_launch_settings(&package.id, arguments, &environment)
        {
            Ok(()) => String::new(),
            Err(error) => plain_error(&error, None, false),
        }
    }
    pub fn app_update_source(&mut self, index: i32) -> String {
        let Some(package) = self.installed_appimage(index) else {
            return "{}".into();
        };
        encoded(match self.appimages().update_source(&package.id) {
            Ok(source) => json!(source),
            Err(error) => json!({"error": plain_error(&error, None, false)}),
        })
    }
    pub fn save_app_update_source(&mut self, index: i32, github: &str) -> String {
        let Some(package) = self.installed_appimage(index) else {
            return "Nothing to change.".into();
        };
        match self.appimages().set_update_source(&package.id, github) {
            Ok(()) => {
                // Sections loaded before don't know about the new source.
                self.view_cache.expire();
                String::new()
            }
            Err(error) => plain_error(&error, None, false),
        }
    }
    pub fn app_file(&mut self, index: i32) -> String {
        let Some(package) = self.installed_appimage(index) else {
            return "{}".into();
        };
        encoded(match self.appimages().file(&package.id) {
            Ok(file) => {
                let folder = file
                    .path
                    .parent()
                    .map(|folder| folder.display().to_string());
                let mut value = json!(file);
                value["folder"] = json!(folder);
                value
            }
            Err(_) => json!({}),
        })
    }
    /// The installed AppImage an opened file became: PkgDeck keeps it under
    /// its digest, which the page's preview already has.
    pub(super) fn opened_appimage(&self) -> Option<PackageId> {
        let package = self.opened_package.as_ref()?;
        let digest = package.id.reference.as_deref()?;
        (package.id.backend == "appimage").then(|| {
            self.appimages()
                .installed_id(digest, &package.id.architecture)
        })
    }
    pub fn launch_opened(&mut self) -> String {
        let page: Value = serde_json::from_str(&self.opened().to_string()).unwrap_or_default();
        let file = self
            .opened_package
            .as_ref()
            .filter(|_| page["runnable"] == json!(true))
            .and_then(runnable_file);
        let started = if let Some(path) = file {
            self.appimages().run_file(path)
        } else if let Some(id) = self.opened_appimage() {
            self.appimages().launch(&id)
        } else {
            match self.opened_flatpak() {
                Some(id) => pkgdeck_core::backends::launch_flatpak(&id),
                None => return "Nothing to start.".into(),
            }
        };
        match started {
            Ok(()) => String::new(),
            Err(error) => plain_error(&error, None, false),
        }
    }
    /// The Flatpak app the open page shows, once its page says it's installed.
    pub(super) fn opened_flatpak(&self) -> Option<PackageId> {
        let package = self.opened_package.as_ref()?;
        let page: Value = serde_json::from_str(&self.opened().to_string()).ok()?;
        (launchable_flatpak(package) && page["launchable"] == json!(true))
            .then(|| package.id.clone())
    }
    pub fn launch_app(&mut self, index: i32) -> String {
        let Some(package) = self.installed_appimage(index) else {
            return "Nothing to start.".into();
        };
        match self.appimages().launch(&package.id) {
            Ok(()) => String::new(),
            Err(error) => plain_error(&error, None, false),
        }
    }
    /// Install (or Manage) what the open app page shows: preview the change
    /// as opening a file did before it had a page.
    pub fn install_opened(&mut self) {
        let Some(package) = self.opened_package.clone() else {
            return;
        };
        if package.adopt_with.as_deref() == Some("appimage") {
            self.start(Job::PlanAdoption(Box::new(package)));
            return;
        }
        let operation = Operation::Install(package.id.clone());
        if package.id.backend == "apt" {
            self.start(Job::PlanOperation(operation, Some(Box::new(package))));
        } else {
            self.apply(Ok(Payload::OperationPreview(
                operation,
                None,
                Some(Box::new(package)),
            )));
        }
    }
    /// Once the open page's own install finished, it shows the app as
    /// installed, with nothing left to press.
    pub(super) fn mark_opened_installed(
        &mut self,
        job: &Job,
        result: &Result<Payload, EngineError>,
    ) {
        let Some(mut package) = self.opened_package.clone() else {
            return;
        };
        // A row can have the same ID but offer a different version. An
        // adoption has a checked plan and the resolved install identity.
        let installed = match job {
            Job::Write(Operation::Install(_), _, Some(file)) => **file == package,
            Job::Write(Operation::Install(id), Some(plan), None) => {
                *id == package.id && plan.adopts.is_some()
            }
            _ => false,
        };
        if result.is_err() || !installed {
            return;
        }
        // The page was written from this same package just before.
        let mut data: Value = serde_json::from_str(&self.opened().to_string()).unwrap_or_default();
        data["action"] = json!("");
        // A reference names no version, but the app is installed all the same.
        package.installed_version = Some(package.candidate_version.clone().unwrap_or_default());
        data["package"]["installed"] = json!(package.installed_version);
        data["launchable"] = json!(launchable_flatpak(&package));
        data["flatpak_scope"] = json!("");
        // The installed copy starts instead.
        data["runnable"] = json!(false);
        self.opened_package = Some(package);
        self.set_opened(encoded(data));
    }
    pub fn close_opened(&mut self) {
        self.opened_package = None;
        self.set_opened(String::new());
    }
    /// Choose where the opened Flatpak installs: from its page, or from the
    /// review of its install, which then shows the new place.
    pub fn set_open_flatpak_scope(&mut self, system: bool) {
        let mut package = match (&self.pending, &self.opened_package) {
            (Some(Job::Write(Operation::Install(_), None, Some(file))), _) => (**file).clone(),
            (None, Some(file)) => file.clone(),
            _ => return,
        };
        if package.installed_version.is_some() || opened_flatpak_scope(&package.id).is_empty() {
            return;
        }
        let scope = if system {
            Scope::System
        } else {
            Scope::User {
                uid: rustix::process::getuid().as_raw(),
            }
        };
        if package.id.scope == scope {
            return;
        }
        // The review survives closing its page. Update that page only if
        // it still shows the file the review belongs to.
        let shown = self.opened_package.as_ref() == Some(&package);
        package.id.scope = scope;
        if shown {
            let mut data: Value =
                serde_json::from_str(&self.opened().to_string()).unwrap_or_default();
            data["package"]["scope"] = json!(package.id.scope);
            data["package"]["scope_label"] = json!(scope_label(&package.id.scope));
            data["flatpak_scope"] = json!(opened_flatpak_scope(&package.id));
            self.opened_package = Some(package.clone());
            self.set_opened(encoded(data));
        }
        if self.pending.is_some() {
            self.apply(Ok(Payload::OperationPreview(
                Operation::Install(package.id.clone()),
                None,
                Some(Box::new(package)),
            )));
        }
    }

    /// Show a view. Without force, rows loaded in the last minute publish
    /// before this returns and nothing reloads. Older rows also publish at
    /// once, and a quiet reload runs behind them with `refreshing` true and
    /// `busy` false.
    pub fn load(&mut self, view: &str, query: &str, sources: &str, sudo: bool, force: bool) {
        if self.shutting_down {
            return;
        }
        self.load_view(view, query, sources, sudo, force);
        self.rewarm_if_due();
        if self.natives.warm_catalog {
            crate::metadata::warm(self.natives.metadata);
        }
        self.sync_needs_poll();
    }
    pub(super) fn load_view(
        &mut self,
        view: &str,
        query: &str,
        sources: &str,
        sudo: bool,
        force: bool,
    ) {
        let writing = self.write_pending();
        let view = view.to_string();
        // Only Search takes a query. Sections ignore any leftover search
        // text, so it can never split their cache or miss a preload.
        let query = if view == "Search" {
            query.to_string()
        } else {
            String::new()
        };
        // Comma-joined checked source ids; empty means every available source.
        let sources: Vec<String> = sources
            .to_string()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !["Search", "Installed", "Updates", "Sources", "Clean"].contains(&view.as_str()) {
            return;
        }
        const KNOWN: &[&str] = pkgdeck_core::backends::BACKEND_IDS;
        if sources.iter().any(|s| !KNOWN.contains(&s.as_str())) {
            self.set_status("Unknown source.");
            return;
        }
        // Sources lists every manager; opening it must not reset the filter
        // the other sections and their preloads use.
        let sources = if view == "Sources" {
            self.source_filter.clone()
        } else {
            sources
        };
        // Reloading the section on screen keeps its rows until the new ones
        // are complete (see hold_partials). Reloading again while that
        // refresh runs finds no rows here, yet the page still shows them.
        let refreshing = force
            && view != "Search"
            && self.active_view == view
            && (self.rows.to_string() != "[]" || self.hold_partials && self.worker.is_some());
        let was_refreshing = self.refreshing;
        self.set_refreshing(false);
        self.active_view = view.clone();
        self.awaiting_prefetch = false;
        self.resume_preload = false;
        self.show_pending();
        self.hold_partials = refreshing;
        if view == "Search" && query.trim().is_empty() {
            // An empty search shows nothing, so a section still loading,
            // or waiting to, must not land here once it's done.
            self.deferred_load = None;
            let section = |job: &Job| {
                matches!(
                    job,
                    Job::Load(..)
                        | Job::RetrySource(..)
                        | Job::RetryFailedUpdates(..)
                        | Job::RefreshSources(..)
                )
            };
            if self.queued.as_ref().is_some_and(section) {
                self.queued = None;
            }
            if let Some(worker) = self.worker.as_ref().filter(|w| section(&w.job)) {
                worker.cancel.cancel();
                self.background = true;
            }
            // Busy only while something the person started still runs, not
            // for a section read or a preload the page waited on.
            let busy = self.foreground_worker();
            self.set_busy(busy);
            if self.rows().to_string() != "[]" {
                self.packages.clear();
                self.cleanup.clear();
                self.sources.clear();
                self.set_rows("[]");
            }
            // Seed the selected sources before the first query starts.
            if self.worker.is_none() {
                self.source_filter = sources;
                self.sudo = sudo;
            }
            return;
        }
        let key = cache_key(&view, &query, &sources, sudo);
        if writing {
            self.source_filter = sources;
            self.sudo = sudo;
            if let Some(cached) = self.view_cache.get(&key).cloned() {
                self.packages = cached.packages;
                self.cleanup = cached.cleanup;
                self.failures = cached.failures;
                self.sources = cached.sources;
                self.updates_view = cached.updates_view;
                self.set_rows(cached.rows);
                self.set_details("{}");
                self.set_report_state(cached.report_state);
                self.set_phase("stale");
            } else {
                self.packages.clear();
                self.cleanup.clear();
                self.sources.clear();
                self.set_rows("[]");
                self.set_details("{}");
                self.set_phase("loading");
            }
            self.deferred_load = Some(Job::Load(view, query));
            return;
        }
        if !force {
            if self.source_filter != sources || self.sudo != sudo {
                self.retarget_prefetch();
                self.engine_scope = None;
            }
            // A preloaded section shows at once. An old one still shows at
            // once and is refreshed below, like any stale snapshot.
            if let Some((loaded, payload)) = self.prefetched.remove(&key) {
                self.updates_view = view == "Updates";
                self.queued = None;
                self.packages.clear();
                self.cleanup.clear();
                self.sources.clear();
                self.failures.clear();
                self.apply(Ok(payload));
                // The rows were read when the preload finished, not now.
                self.set_checked_at(epoch_seconds_at(loaded));
                self.stash_current_at(key.clone(), loaded);
            }
            if let Some(cached) = self.view_cache.get(&key).cloned() {
                let stale = cached.stale();
                self.updates_view = cached.updates_view;
                self.source_filter = sources;
                self.sudo = sudo;
                self.packages = cached.packages;
                self.cleanup = cached.cleanup;
                self.failures = cached.failures;
                self.sources = cached.sources;
                self.pending = None;
                self.queued = None;
                self.selected = None;
                self.set_confirmation(String::new());
                self.set_rows(cached.rows);
                self.set_details("{}");
                self.set_status(cached.status);
                self.set_report_state(cached.report_state);
                self.set_phase(if stale { "stale" } else { "cached" });
                self.set_busy(false);
                // Asking again for the section already reloading behind
                // its snapshot keeps that reload.
                let same_reload = was_refreshing
                    && stale
                    && !self.background
                    && self.worker.as_ref().is_some_and(|worker| {
                        matches!(&worker.job, Job::Load(v, q) if *v == view && *q == query)
                    });
                if let Some(worker) = self.worker.as_ref().filter(|_| !same_reload) {
                    worker.cancel.cancel();
                    // Suppress every reply from the previous section.
                    self.background = true;
                }
                if stale {
                    // Keep the snapshot on screen until the whole section
                    // arrives; streamed partials would blank most of it.
                    // The reload is quiet: busy stays false and refreshing
                    // tells the page to show a small spinner.
                    self.hold_partials = true;
                    self.set_refreshing(true);
                    if same_reload {
                    } else if self.awaits_prefetch(&key) {
                        self.awaiting_prefetch = true;
                    } else {
                        self.start(Job::Load(view, query));
                    }
                }
                return;
            }
        }
        self.updates_view = view == "Updates";
        self.source_filter = sources;
        self.sudo = sudo;
        // Details survive view switches so re-selecting a package is
        // instant; only an explicit reload or a write may invalidate them.
        if force {
            crate::metadata::invalidate();
            self.view_cache.expire();
            self.invalidate_prefetch();
            self.engine_scope = None;
            self.invalidate_details();
        }
        self.packages.clear();
        self.cleanup.clear();
        self.failures.clear();
        self.sources.clear();
        self.pending = None;
        self.queued = None;
        self.selected = None;
        self.set_confirmation(String::new());
        self.set_rows("[]");
        self.set_details("{}");
        self.set_phase("loading");
        // The section is already preloading: wait for that result instead
        // of querying every manager a second time.
        if !force && self.awaits_prefetch(&key) {
            self.awaiting_prefetch = true;
            if let Some(worker) = &self.worker {
                worker.cancel.cancel();
                self.background = true;
            }
            self.set_busy(true);
            self.show_pending();
            return;
        }
        // Reads are preemptible: cancel the in-flight load or details
        // query and run this one next. Native writes keep the lock. Report
        // busy at once: the fresh rows are not on screen yet, and a silent
        // gap here reads as idle while the requested view is still pending.
        if self.worker.is_some() {
            self.worker.as_ref().unwrap().cancel.cancel();
            self.queued = Some(Job::Load(view, query));
            self.set_busy(true);
            return;
        }
        self.start(Job::Load(view, query));
    }
    pub fn retry_source(&mut self, view: &str, query: &str, source: &str) {
        if self.foreground_worker() || self.pending.is_some() {
            return;
        }
        let (view, source) = (view.to_string(), source.to_string());
        let query = if view == "Search" {
            query.to_string()
        } else {
            String::new()
        };
        if !["Search", "Installed", "Updates", "Clean", "Sources"].contains(&view.as_str())
            || !pkgdeck_core::backends::BACKEND_IDS.contains(&source.as_str())
            || !self.source_filter.is_empty() && !self.source_filter.contains(&source)
        {
            return;
        }
        self.set_phase("loading");
        self.start(Job::RetrySource(view, query, source));
    }
    /// Re-read the Updates rows of `sources` (a comma list) after a batch
    /// wrote to them. Unlike `retry_source`, it never plans upgrades.
    pub fn refresh_sources(&mut self, sources: &str) {
        if self.foreground_worker() || self.pending.is_some() {
            return;
        }
        let sources: Vec<String> = sources
            .to_string()
            .split(',')
            .filter(|source| {
                pkgdeck_core::backends::BACKEND_IDS.contains(source)
                    && (self.source_filter.is_empty()
                        || self.source_filter.iter().any(|f| f == source))
            })
            .map(str::to_owned)
            .collect();
        if sources.is_empty() {
            return;
        }
        self.set_phase("loading");
        self.start(Job::RefreshSources(sources));
    }
    /// One explicit update check: refreshes every selected source that has
    /// package lists, then checks them all, registries without lists
    /// included. Refreshes go without a password where the system allows
    /// (PackageKit, DNF's own cache); the rest ask for it once.
    pub fn check_for_updates(&mut self, sources: &str) {
        if self.shutting_down || self.foreground_worker() || self.pending.is_some() {
            return;
        }
        let mut sources: Vec<String> = sources
            .to_string()
            .split(',')
            .map(str::trim)
            .filter(|source| !source.is_empty())
            .map(str::to_owned)
            .collect();
        if sources.is_empty()
            || sources
                .iter()
                .any(|source| !pkgdeck_core::backends::BACKEND_IDS.contains(&source.as_str()))
        {
            return;
        }
        // An unfiltered page passes every backend to the worker, but its
        // snapshot key uses an empty filter. Preserve explicit filters in
        // display order, including sources unavailable on this host.
        let filter =
            if self.source_filter.is_empty() && sources == pkgdeck_core::backends::BACKEND_IDS {
                Vec::new()
            } else {
                sources.clone()
            };
        sources.sort();
        sources.dedup();
        let catalog: Vec<Value> = serde_json::from_str(self.source_catalog()).unwrap_or_default();
        // A source that can't run here, like a macOS one on Linux, is
        // skipped, as on any Updates load: it hasn't failed a check.
        sources.retain(|source| {
            !catalog.iter().any(|row| {
                row["source"].as_str() == Some(source.as_str()) && row["available"] == false
            })
        });
        if sources.is_empty() {
            return;
        }
        let operations = sources
            .iter()
            .filter(|source| {
                // A check never asks for a password: system managers refresh
                // through PackageKit or the user's own copy of their index
                // instead, as the check reads them.
                !pkgdeck_core::backends::refresh_needs_root(source)
                    && catalog.iter().any(|row| {
                        row["source"].as_str() == Some(source.as_str())
                            && row["available"] == true
                            && row["capabilities"]
                                .as_array()
                                .is_some_and(|caps| caps.contains(&json!("refresh")))
                    })
            })
            .map(|backend| Operation::Refresh {
                backend: backend.clone(),
            })
            .collect();
        // An explicit check supersedes a preload, even while a cancelled
        // search still owns the worker. Otherwise the preload can publish
        // its old snapshot and remove the queued check.
        self.invalidate_prefetch();
        self.background = self.worker.is_some();
        self.queued.take_if(|job| matches!(job, Job::Load(..)));
        self.active_view = "Updates".into();
        self.resume_preload = false;
        self.source_filter = filter;
        self.updates_view = true;
        let view_key = cache_key("Updates", "", &self.source_filter, self.sudo);
        self.set_refreshing(false);
        self.set_phase("loading");
        // Keep even a read-only check in the operation queue. Navigation
        // replaces queued reads, but must not replace a requested check.
        self.accept_confirmed(Job::CheckUpdates {
            operations,
            sources,
            view_key,
        });
    }
    pub fn checking_updates(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| matches!(worker.job, Job::CheckUpdates { .. }))
            || self
                .confirmed_queue
                .iter()
                .any(|entry| matches!(entry.job, Job::CheckUpdates { .. }))
    }
    /// Snapshot the current table under `key`. Called after a terminal view
    /// report lands; the caller guarantees no newer load superseded it.
    pub(super) fn stash_current(&mut self, key: String) {
        self.stash_current_at(key, Instant::now());
    }
    pub(super) fn stash_current_at(&mut self, key: String, loaded: Instant) {
        let view = CachedView {
            loaded,
            expired: false,
            cleanup: self.cleanup.clone(),
            packages: self.packages.clone(),
            failures: self.failures.clone(),
            sources: self.sources.clone(),
            rows: self.rows.clone(),
            status: self.status.clone(),
            report_state: self.report_state.clone(),
            updates_view: self.updates_view,
        }; // Failures aren't kept; the reload behind the snapshot reports them.
        if ViewStore::keeps(&key) {
            if let Some(store) = self.view_store.as_mut() {
                store.keep(StoredView {
                    key: key.clone(),
                    packages: view.packages.clone(),
                    cleanup: view.cleanup.clone(),
                    rows: view.rows.to_string(),
                    status: view.status.to_string(),
                    report_state: view.report_state.to_string(),
                    updates_view: view.updates_view,
                });
            }
        }
        self.view_cache.insert(key, view);
    }
    /// Look up the details of the row at `index` in the background, as the
    /// pointer rests on it, so opening it a moment later is instant. Never
    /// replaces the lookup for the open package or delays other work.
    pub fn warm_details(&mut self, index: i32) {
        let Some(package) = usize::try_from(index)
            .ok()
            .and_then(|i| self.packages.get(i))
            .cloned()
        else {
            return;
        };
        let busy = self.details_worker.as_ref().is_some_and(|worker| {
            worker.id == package.id || self.warming.as_ref() != Some(&worker.id)
        });
        if busy
            || self.detail_cache.contains_key(&package.id)
            || self.selected.as_ref() == Some(&package.id)
            || self.worker.as_ref().is_some_and(|w| w.job.writes())
        {
            return;
        }
        self.warming = Some(package.id.clone());
        self.start_details(package.id);
    }
    pub fn select(&mut self, index: i32) {
        if let Some(package) = usize::try_from(index)
            .ok()
            .and_then(|i| self.packages.get(i))
            .cloned()
        {
            self.selected = Some(package.id.clone());
            if let Some(details) = self.detail_cache.get(&package.id).cloned() {
                self.set_details(details);
                self.set_status("Package details loaded.");
                return;
            }
            // The open package is already loading, perhaps since the pointer
            // rested on its row. Arrowing onto it again must not start a
            // second native query.
            if self
                .details_worker
                .as_ref()
                .is_some_and(|worker| worker.id == package.id)
            {
                if self.warming.as_ref() == Some(&package.id) {
                    self.warming = None;
                    let same = same_app_sources(&self.packages, &package.id);
                    self.set_details(encoded(json!({"package": package_row(&package, &same, None), "description": package.summary, "more": true})));
                }
                return;
            }
            self.warming = None;
            // A running Details job is stale the moment the selection moves:
            // cancel it and queue the new identity. A selection that lands
            // while rows stream in queues behind the load instead. Writes
            // are never preempted; selections made mid-write highlight
            // without loading details until the write finishes.
            if let Some(worker) = &self.worker {
                if let Job::Details(id) = &worker.job {
                    if *id == package.id {
                        return;
                    }
                    worker.cancel.cancel();
                    self.queued = Some(Job::Details(package.id.clone()));
                    return;
                }
                if matches!(worker.job, Job::Load(..)) {
                    // Rows are still streaming or refreshing: load details
                    // alongside instead of stopping that read.
                    let same = same_app_sources(&self.packages, &package.id);
                    self.set_details(encoded(json!({"package": package_row(&package, &same, None), "description": package.summary, "more": true})));
                    self.start_details(package.id);
                    return;
                }
                // A write owns the worker: nothing more loads until it ends.
                let same = same_app_sources(&self.packages, &package.id);
                self.set_details(encoded(json!({"package": package_row(&package, &same, None), "description": package.summary})));
                return;
            }
            let same = same_app_sources(&self.packages, &package.id);
            // What the row already says, until its details arrive.
            self.set_details(encoded(
                json!({"package": package_row(&package, &same, None), "description": package.summary, "more": true}),
            ));
            // Details load on their own worker, so opening a package never
            // makes the page busy or disables its actions.
            self.start_details(package.id);
        } else if let Some(item) = usize::try_from(index)
            .ok()
            .and_then(|i| self.cleanup.get(i))
            .cloned()
        {
            self.set_details(encoded(json!({"cleanup": item})));
            self.set_status("Cleanup preview loaded.");
        } else if let Some(failure) = usize::try_from(index)
            .ok()
            .and_then(|i| {
                i.checked_sub(self.packages.len() + self.cleanup.len())
                    .and_then(|j| self.failures.get(j))
            })
            .cloned()
        {
            let sudo = self.sudo;
            self.set_details(failure_details(&failure, sudo));
            self.set_status("Source failure details.");
        } else if let Some(source) = usize::try_from(index)
            .ok()
            .and_then(|i| self.sources.get(i))
        {
            let detail = json!({"source": source.backend, "availability": source_status(source), "capabilities": source.capabilities});
            self.set_details(encoded(detail));
        }
    }
    pub fn load_repositories(&mut self) {
        if !self.foreground_worker() {
            self.start(Job::Repositories(None));
        }
    }
    pub fn export_inventory(&mut self, url: &str, identities: &str) {
        if self.foreground_worker() {
            return;
        }
        let Some(path) = local_file_url(url) else {
            self.set_status("Choose a local inventory file.");
            return;
        };
        let selected: Vec<PackageId> = match serde_json::from_str(&identities.to_string()) {
            Ok(selected) => selected,
            Err(_) => {
                self.set_status("Invalid package selection.");
                return;
            }
        };
        self.start(Job::ManifestExport(path, selected));
    }
    pub fn preview_inventory(&mut self, url: &str) {
        if self.foreground_worker() {
            return;
        }
        let Some(path) = local_file_url(url) else {
            self.set_status("Choose a local inventory file.");
            return;
        };
        self.set_manifest_preview("{}");
        self.start(Job::ManifestPreview(path));
    }
    pub fn change_repository(&mut self, action: &str) {
        let action = match repositories::parse_action(&action.to_string()) {
            Ok(action) => action,
            Err(error) => {
                self.set_status(format!(
                    "This repository change isn't valid: {}",
                    sentence_tail(&plain_text(&error.to_string(), None))
                ));
                return;
            }
        };
        if let Err(error) = action.validate() {
            let sudo = self.sudo;
            self.set_status(plain_error(&error, None, sudo));
            return;
        }
        if matches!(action.change, repositories::Change::OpenEditor) {
            self.start(Job::Repositories(Some(action)));
            return;
        }
        self.set_confirmation_data(encoded(
            json!({"action":"Apply", "body": repository_label(&action)}),
        ));
        self.set_confirmation(format!(
            "{}\n\nApply this repository change?",
            repository_label(&action)
        ));
        self.pending = Some(Job::Repositories(Some(action)));
    }
}
