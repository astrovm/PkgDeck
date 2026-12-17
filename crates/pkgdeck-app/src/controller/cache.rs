use super::*;

/// Cache key for one view snapshot: view, search text, checked sources,
/// and elevation. The Installed filter is client-side, so it stays out of
/// the key and shares the loaded rows while typing.
pub(super) fn prefetch_views() -> Vec<String> {
    ["Installed", "Updates", "Clean", "Sources"]
        .into_iter()
        .rev()
        .map(str::to_owned)
        .collect()
}
pub(super) const VIEW_TTL: Duration = Duration::from_secs(60);
/// Visible snapshots and the workers that make them share a freshness limit.
pub(super) fn recent_view(age: Duration) -> bool {
    age < VIEW_TTL
}
/// Preloaded sections older than this are loaded again in the background
/// while the app is open, so switching stays instant.
pub(super) const REWARM_AFTER: Duration = Duration::from_secs(300);
pub(super) fn cache_key(view: &str, query: &str, sources: &[String], sudo: bool) -> String {
    // Sources always lists every manager, whatever the filter.
    let sources = if view == "Sources" {
        String::new()
    } else {
        sources.join(",")
    };
    format!("{view}\0{query}\0{sources}\0{sudo}")
}
/// Per-view snapshots so switching sections is instant after the first
/// visit. Small Vec, oldest evicted: views are few and searches share keys
/// only when repeated exactly.
pub(super) struct ViewCache {
    pub(super) entries: Vec<(String, CachedView)>,
}
#[derive(Clone)]
pub(super) struct CachedView {
    pub(super) loaded: Instant,
    /// A reload or write made this snapshot out of date. It still shows at
    /// once, marked stale, while the section loads again.
    pub(super) expired: bool,
    pub(super) cleanup: Vec<CleanupItem>,
    pub(super) packages: Vec<Package>,
    pub(super) failures: Vec<BackendFailure>,
    pub(super) sources: Vec<Source>,
    pub(super) rows: String,
    pub(super) status: String,
    pub(super) report_state: String,
    pub(super) updates_view: bool,
}
impl ViewCache {
    pub(super) const CAPACITY: usize = 32;
    pub(super) fn get(&self, key: &str) -> Option<&CachedView> {
        self.entries
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, view)| view)
    }
    pub(super) fn insert(&mut self, key: String, view: CachedView) {
        self.entries.retain(|(candidate, _)| candidate != &key);
        if self.entries.len() >= Self::CAPACITY {
            // Typing a search creates many entries; evict those first so
            // they never push out a preloaded section.
            let oldest = self
                .entries
                .iter()
                .position(|(candidate, _)| candidate.starts_with("Search\0"))
                .unwrap_or(0);
            self.entries.remove(oldest);
        }
        self.entries.push((key, view));
    }
    /// Mark every snapshot out of date without dropping it, so switching
    /// sections keeps showing the last rows while they load again.
    pub(super) fn expire(&mut self) {
        for (_, view) in &mut self.entries {
            view.expired = true;
        }
    }
}
impl CachedView {
    pub(super) fn stale(&self) -> bool {
        self.expired || !recent_view(self.loaded.elapsed())
    }
}
/// The slow sections' last snapshots, kept between runs so the next launch
/// shows them at once, marked stale, while they load again.
/// The kept sections live only in the file: the cache holds what shows,
/// and a second copy here would double the memory they take.
pub(super) struct ViewStore {
    pub(super) path: PathBuf,
    /// Writes run on their own threads; for each section the newest wins.
    pub(super) written: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, u64>>>,
    pub(super) generation: u64,
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(super) struct StoredView {
    pub(super) key: String,
    pub(super) packages: Vec<Package>,
    pub(super) cleanup: Vec<CleanupItem>,
    pub(super) rows: String,
    pub(super) status: String,
    pub(super) report_state: String,
    pub(super) updates_view: bool,
}
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct StoredViews {
    /// Rows from another version may not read the same way.
    pub(super) version: String,
    pub(super) views: Vec<StoredView>,
}

#[cfg(test)]
thread_local! {
    pub(super) static USE_TEST_VIEW_CACHE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl ViewStore {
    /// Searches are too many and Sources is quick; the rest is worth keeping.
    pub(super) fn keeps(key: &str) -> bool {
        ["Installed\0", "Updates\0", "Clean\0"]
            .iter()
            .any(|view| key.starts_with(view))
    }
    /// `views.json` in PkgDeck's user cache folder, which also decides
    /// when there is none (no home, `PKGDECK_NO_CACHE`, or root).
    pub(super) fn default_path() -> Option<PathBuf> {
        #[cfg(test)]
        if !USE_TEST_VIEW_CACHE.get() {
            return None;
        }
        pkgdeck_core::cache::Store::user().map(|store| store.dir().join("views.json"))
    }
    pub(super) fn open(path: PathBuf) -> Self {
        Self {
            path,
            written: Default::default(),
            generation: 0,
        }
    }
    /// The kept snapshots, out of date until they load again.
    pub(super) fn cached(&self) -> Vec<(String, CachedView)> {
        let loaded = Instant::now()
            .checked_sub(VIEW_TTL)
            .unwrap_or_else(Instant::now);
        stored_views(&self.path)
            .iter()
            .map(|view| {
                (
                    view.key.clone(),
                    CachedView {
                        loaded,
                        expired: true,
                        cleanup: view.cleanup.clone(),
                        packages: view.packages.clone(),
                        failures: vec![],
                        sources: vec![],
                        rows: view.rows.clone(),
                        status: view.status.clone(),
                        report_state: view.report_state.clone(),
                        updates_view: view.updates_view,
                    },
                )
            })
            .collect()
    }
    pub(super) fn keep(&mut self, view: StoredView) {
        self.generation += 1;
        let (generation, written) = (self.generation, self.written.clone());
        let path = self.path.clone();
        thread::spawn(move || write_view(&path, view, generation, &written));
    }
}
/// What the last run kept at `path`. A missing, damaged or older file is
/// the same as none.
pub(super) fn stored_views(path: &std::path::Path) -> Vec<StoredView> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<StoredViews>(&bytes).ok())
        .filter(|stored| stored.version == pkgdeck_core::VERSION)
        .map(|stored| stored.views)
        .unwrap_or_default()
}
/// Puts `view` in the file at `path` in place of its older snapshot, unless
/// a newer one of the same section was written already: writes run on
/// their own threads and may finish out of order. Whole, then renamed, so
/// a crash never leaves half a file.
pub(super) fn write_view(
    path: &std::path::Path,
    view: StoredView,
    generation: u64,
    written: &std::sync::Mutex<std::collections::HashMap<String, u64>>,
) -> bool {
    // A writer that panicked left generations that are still worth comparing.
    let mut last = written
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let newest = last.entry(view.key.clone()).or_default();
    if *newest > generation {
        return false;
    }
    *newest = generation;
    let mut views = stored_views(path);
    views.retain(|old| old.key != view.key);
    views.push(view);
    let stored = StoredViews {
        version: pkgdeck_core::VERSION.into(),
        views,
    };
    let temporary = path.with_extension("json.tmp");
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    serde_json::to_vec(&stored)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            std::fs::create_dir_all(dir)?;
            std::fs::write(&temporary, bytes)?;
            std::fs::rename(&temporary, path)
        })
        .is_ok()
}

impl Controller {
    /// An inventory warms Installed. It warms Updates only when it was read
    /// after refreshing update indexes; otherwise Updates would show the
    /// stale Homebrew tap and skip its own `brew update`. A refreshed read
    /// with failures may carry a failed fetch, which a plain Installed read
    /// would not hit, so Installed loads on its own then.
    pub(super) fn warm_inventory(&mut self, mut report: PackageReport, refreshed: bool) {
        // Without a window nobody switches sections; keep nothing.
        if !self.window_open {
            return;
        }
        let sources = self.source_filter.clone();
        let sudo = self.sudo;
        if !refreshed || report.failures.is_empty() {
            let key = cache_key("Installed", "", &sources, sudo);
            self.prefetched
                .insert(key, (Instant::now(), Payload::Packages(report.clone())));
        }
        if !refreshed {
            return;
        }
        report.packages.retain(is_update_row);
        let key = cache_key("Updates", "", &sources, sudo);
        self.prefetched
            .insert(key, (Instant::now(), Payload::Packages(report)));
    }
    pub fn check_sources(&mut self) {
        let engine = self.natives.engine;
        self.begin_catalog_check(move |token| {
            engine(&[], true, Authorization::Polkit, token)
                .map(|mut engine| engine.discover(token))
                .unwrap_or_default()
        });
    }
    /// Checks every source again, such as after one failed its check.
    pub fn recheck_sources(&mut self) {
        self.forget_catalog();
        self.check_sources();
    }
    /// Shows sources read by a load or a preload, and counts them as
    /// checked. Not while a check runs: it was asked for after they were
    /// read, so its answer is the newer one and must not be dropped.
    pub(super) fn adopt_source_catalog(&mut self, rows: &[Value]) {
        if self.catalog_worker.is_some() {
            return;
        }
        self.set_source_catalog(encoded(rows));
        self.catalog_checked = true;
    }
    /// Lets the next check run. One running already stays the only one.
    pub(super) fn forget_catalog(&mut self) {
        self.catalog_checked = false;
    }
    pub(super) fn begin_catalog_check(
        &mut self,
        discover: impl FnOnce(&Cancellation) -> Vec<Source> + Send + 'static,
    ) {
        if self.shutting_down || self.catalog_checked || self.catalog_worker.is_some() {
            return;
        }
        // Source availability uses a separate worker only when requested, so
        // startup discovery cannot slow the first search.
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let (sender, receiver) = crate::wake::channel();
        let handle = thread::spawn(move || {
            let _ = sender.send(discover(&token));
        });
        self.catalog_worker = Some(CatalogWorker {
            handle,
            receiver,
            cancel,
        });
        self.sync_needs_poll();
    }
    pub(super) fn start_details(&mut self, id: PackageId) {
        if self.shutting_down {
            return;
        }
        if let Some(worker) = self.details_worker.take() {
            // Its reply is for an older selection; let it finish unread.
            worker.cancel.cancel();
        }
        let authorization = if self.sudo {
            Authorization::SudoNonInteractive
        } else {
            Authorization::Polkit
        };
        let job = Job::Details(id.clone());
        let scope = engine_source(&job, &self.source_filter);
        let natives = self.natives;
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let (sender, receiver) = crate::wake::channel();
        let handle = thread::spawn(move || {
            let mut send = |mut reply| {
                if let Reply::Done(Ok(Payload::Details(details))) = &mut reply {
                    crate::metadata::enrich(&mut details.package, natives.metadata);
                    let _ = sender.send(Reply::DetailsPreview(details.clone()));
                    crate::metadata::details(&mut details.package, &token, natives.metadata);
                }
                // A details job replies only `Done` (see `execute`).
                let _ = sender.send(reply);
            };
            match natives.job_engine(&scope, false, authorization, &token) {
                Ok(mut engine) => execute(&mut engine, job, &token, &mut send),
                Err(error) => send(Reply::Done(Err(error))),
            }
        });
        self.details_worker = Some(DetailsWorker {
            handle,
            receiver,
            cancel,
            id,
        });
        self.sync_needs_poll();
    }
    pub(super) fn poll_details(&mut self) {
        let Some(worker) = &self.details_worker else {
            return;
        };
        let id = worker.id.clone();
        let finished = worker.handle.is_finished();
        let mut replies: Vec<_> = worker.receiver.try_iter().collect();
        if finished {
            let worker = self.details_worker.take().unwrap();
            let _ = worker.handle.join();
            replies.extend(worker.receiver.try_iter());
        }
        for reply in replies {
            // Only the current selection may fill the details pane (see
            // apply). A failure replaces the row preview with the reason,
            // unless the user already cancelled or a newer load is waiting.
            match reply {
                Reply::DetailsPreview(details) => {
                    self.details_preview = true;
                    self.apply(Ok(Payload::Details(details)));
                    self.details_preview = false;
                }
                Reply::Done(Ok(Payload::Details(details))) => {
                    self.apply(Ok(Payload::Details(details)));
                }
                Reply::Done(Err(error)) => self.show_details_error(&id, &error),
                _ => {}
            }
        }
    }
    /// The parallel details lookup failed. Keep the open package selected
    /// and say why the rest of its details are missing. Do not cache the
    /// failure: choosing the package again tries the lookup once more.
    pub(super) fn show_details_error(&mut self, id: &PackageId, error: &EngineError) {
        if failure_kind(error) == "cancelled"
            || matches!(self.queued, Some(Job::Load(..)))
            || self.selected.as_ref() != Some(id)
        {
            return;
        }
        let Some(package) = self
            .packages
            .iter()
            .find(|package| package.id == *id)
            .cloned()
        else {
            return;
        };
        let message = write_error_text(error, Some(&id.backend), self.sudo);
        let same = same_app_sources(&self.packages, id);
        self.set_details(encoded(json!({
            "package": package_row(&package, &same, None),
            "description": format!("Details couldn't be loaded. {message}"),
        })));
        self.set_status(message);
    }
    pub(super) fn start_prefetch(&mut self, view: String, key: String) {
        let sources = self.source_filter.clone();
        let authorization = if self.sudo {
            Authorization::SudoNonInteractive
        } else {
            Authorization::Polkit
        };
        let job = Job::Load(view.clone(), String::new());
        let scope = engine_source(&job, &sources);
        let scope_for_worker = scope.clone();
        let sources_view = view == "Sources";
        let natives = self.natives;
        let sudo = self.sudo;
        // Installed, Updates and Clean read the same sources: the engine the
        // last preload (or search) checked is reused for a minute, instead
        // of checking every package manager again for each section.
        let warm = !sources_view
            && self
                .engine_scope
                .as_ref()
                .is_some_and(|(sources, was_sudo, born)| {
                    *sources == scope && *was_sudo == sudo && recent_view(born.elapsed())
                });
        let (cached, born) = if warm {
            let born = self.engine_scope.take().map(|s| s.2);
            (self.engine.take(), born)
        } else {
            (None, None)
        };
        let born = born.unwrap_or_else(Instant::now);
        let cancel = Cancellation::default();
        let token = cancel.clone();
        let (sender, receiver) = crate::wake::channel();
        let handle = thread::spawn(move || {
            let mut send = |mut reply| {
                if let Reply::Done(Ok(Payload::Packages(report))) = &mut reply {
                    for package in &mut report.packages {
                        crate::metadata::enrich_cached(package);
                    }
                    let _ = sender.send(Reply::Rows(PreparedRows::new(&report.packages)));
                }
                // Rows stream only for a visible load; a section waiting
                // on this preload only needs who answered.
                let reply = match reply {
                    Reply::Partial(report) => Reply::Answered(answered(&report)),
                    reply => reply,
                };
                let _ = sender.send(reply);
            };
            let engine = match cached {
                Some(engine) => Ok(engine),
                None => natives.job_engine(&scope_for_worker, sources_view, authorization, &token),
            };
            match engine {
                Ok(mut engine) => {
                    execute(&mut engine, job, &token, &mut send);
                    // Sources checks every manager, even unused ones.
                    if !sources_view {
                        send(Reply::Engine(Box::new(engine)));
                    }
                }
                Err(error) => send(Reply::Done(Err(error))),
            }
        });
        self.prefetch_worker = Some(PrefetchWorker {
            handle,
            receiver,
            cancel,
            view,
            key,
            stale: false,
            asked: vec![],
            answered: vec![],
            scope: (scope, sudo, born),
        });
        self.sync_needs_poll();
    }
    pub(super) fn poll_prefetch(&mut self) {
        if let Some(worker) = &self.prefetch_worker {
            let finished = worker.handle.is_finished();
            let replies: Vec<_> = worker.receiver.try_iter().collect();
            let (stale, key, view) = (worker.stale, worker.key.clone(), worker.view.clone());
            let scope = worker.scope.clone();
            let replies = if finished {
                let worker = self.prefetch_worker.take().unwrap();
                let _ = worker.handle.join();
                replies
                    .into_iter()
                    .chain(worker.receiver.try_iter())
                    .collect()
            } else {
                replies
            };
            if !stale {
                for reply in replies {
                    match reply {
                        Reply::Inventory(report, refreshed) => {
                            self.warm_inventory(report, refreshed)
                        }
                        Reply::Done(Ok(payload)) => {
                            if let Payload::Sources(sources) = &payload {
                                let rows: Vec<_> = sources.iter().map(source_row).collect();
                                self.adopt_source_catalog(&rows);
                            }
                            self.prefetched
                                .insert(key.clone(), (Instant::now(), payload));
                        }
                        // Kept for the next preload or search, unless a
                        // running job will leave its own.
                        Reply::Engine(engine) if self.worker.is_none() => {
                            self.engine = Some(*engine);
                            self.engine_scope = Some(scope.clone());
                        }
                        Reply::Asked(sources) => {
                            if let Some(worker) = &mut self.prefetch_worker {
                                worker.asked = sources;
                            }
                        }
                        Reply::Answered(sources) => {
                            if let Some(worker) = &mut self.prefetch_worker {
                                worker.answered = sources;
                            }
                        }
                        Reply::Rows(rows) => self.prepared_rows.insert(*rows),
                        _ => {}
                    }
                }
            }
            // Show the result if the visible section was waiting for it,
            // or load it directly if the preload failed.
            if finished && !stale && self.awaiting_prefetch && self.active_view == view {
                self.awaiting_prefetch = false;
                let busy = self.worker.is_some();
                self.set_busy(busy);
                self.load_active_section();
            }
            if !finished {
                return;
            }
        }
        // Drain any previous preload, but don't start another while closing.
        if !self.window_open || self.shutting_down {
            return;
        }
        self.rewarm_if_due();
        if self.write_pending() || self.pending.is_some() {
            return;
        }
        while let Some(view) = self.prefetch.pop() {
            let key = cache_key(&view, "", &self.source_filter, self.sudo);
            let fresh = self.view_cache.get(&key).is_some_and(|v| !v.stale())
                || self
                    .prefetched
                    .get(&key)
                    .is_some_and(|(loaded, _)| recent_view(loaded.elapsed()));
            if !fresh {
                self.start_prefetch(view, key);
                break;
            }
        }
    }
    /// Only sections without a search query are preloaded.
    pub(super) fn load_active_section(&mut self) {
        let view = self.active_view.clone();
        let sources = self.source_filter.join(",");
        let sudo = self.sudo;
        self.load(&view, "", &sources, sudo, false);
    }
    /// Keep sections warm while the app stays open: queue preloads of
    /// sections read long ago. poll() runs them. When nothing else is
    /// outstanding the page stops polling, so opening a section checks too.
    pub(super) fn rewarm_if_due(&mut self) {
        if self.prefetch.is_empty() && self.last_rewarm.elapsed() >= Duration::from_secs(30) {
            self.last_rewarm = Instant::now();
            let (sources, sudo) = (self.source_filter.clone(), self.sudo);
            // Updates runs `brew update` first, so it refreshes no more often
            // than background checks do.
            let updates_after =
                REWARM_AFTER.max(Duration::from_secs(self.background_schedule.interval()));
            // prefetch_views() is in pop order, so Installed still loads first.
            let old: Vec<String> = prefetch_views()
                .into_iter()
                .filter(|view| {
                    let key = cache_key(view, "", &sources, sudo);
                    let cached = self.view_cache.get(&key).map(|v| v.loaded);
                    let preloaded = self.prefetched.get(&key).map(|(loaded, _)| *loaded);
                    let after = if view == "Updates" {
                        updates_after
                    } else {
                        REWARM_AFTER
                    };
                    cached
                        .max(preloaded)
                        .is_none_or(|loaded| loaded.elapsed() >= after)
                })
                .collect();
            self.prefetch = old;
        }
    }
}
