//! The window's logic: native work runs on workers; properties change only
//! on the window's thread, when it polls.
use pkgdeck_core::activity::{History, Outcome, State};
use pkgdeck_core::backends::{app_data_task, is_data_key, AppImage};
use pkgdeck_core::background::Schedule;
use pkgdeck_core::hold::{waits_for_builds, waits_while_used, DriverIdle, DriverWork, Hold, Waits};
use pkgdeck_core::repositories::{self, Action as RepositoryAction};
use pkgdeck_core::repository_input::{self, Import as RepositoryImport};
use pkgdeck_core::{
    engine::*,
    failed_updates::FailedUpdates,
    host::Authorization,
    manifest,
    needs_password::NeedsPassword,
    package::*,
    process::{Cancellation, ExecutionError},
};
use serde_json::{json, Value};
mod apply;
mod background;
mod cache;
mod execute;
mod format;
mod plan;
mod progress;
mod types;
mod views;
mod wording;
use cache::*;
use execute::*;
use format::*;
use plan::*;
use progress::*;
use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use types::*;
use wording::*;

type ChangeHook = Box<dyn FnMut(&Controller, &'static str)>;

impl Controller {
    pub fn new() -> Self {
        let mut controller = Self::default();
        controller.open_view_store(ViewStore::default_path());
        controller
    }
    /// A controller that never reaches the running system, for a front
    /// end's tests: `engine` stands in for the package managers, and there
    /// is no activity log, login item, relaunch, password prompt or web
    /// lookup.
    pub fn synthetic(engine: EngineMaker) -> Self {
        let mut controller = Self::default();
        controller.natives = synthetic_natives(engine);
        controller.activity_store = None;
        controller.autostart_path = None;
        controller.install = None;
        controller.needs_password = NeedsPassword::default();
        controller.failed_updates = FailedUpdates::default();
        controller
    }
    /// [`Controller::synthetic`] with an Activity log at `path`, for
    /// a front end's tests of what Activity shows.
    pub fn synthetic_with_activity(engine: EngineMaker, path: PathBuf) -> Self {
        let mut controller = Self::synthetic(engine);
        controller.activity_store = Some(ActivityStore::at(path));
        controller
    }
    fn mark_changed(&mut self, property: &'static str) {
        self.dirty.insert(property);
        if let Some(mut hook) = self.on_change.take() {
            hook(self, property);
            self.on_change = Some(hook);
        }
    }
    /// Properties whose values changed since the last drain.
    pub fn take_changed(&mut self) -> HashSet<&'static str> {
        std::mem::take(&mut self.dirty)
    }
    /// Observe property changes as they happen (used by tests that react mid-poll).
    pub fn on_change(&mut self, hook: impl FnMut(&Controller, &'static str) + 'static) {
        self.on_change = Some(Box::new(hook));
    }
}

macro_rules! string_properties {
    ($($name:ident, $set:ident;)*) => {
        impl Controller {
            $(
                pub fn $name(&self) -> &str {
                    &self.$name
                }
                pub fn $set(&mut self, value: impl Into<String>) {
                    let value = value.into();
                    if self.$name != value {
                        self.$name = value;
                        self.mark_changed(stringify!($name));
                    }
                }
            )*
        }
    };
}

macro_rules! bool_properties {
    ($($name:ident, $set:ident;)*) => {
        impl Controller {
            $(
                pub fn $name(&self) -> bool {
                    self.$name
                }
                pub fn $set(&mut self, value: bool) {
                    if self.$name != value {
                        self.$name = value;
                        self.mark_changed(stringify!($name));
                    }
                }
            )*
        }
    };
}

string_properties! {
    rows, set_rows;
    details, set_details;
    status, set_status;
    notice, set_notice;
    failure, set_failure;
    failed_rows, set_failed_rows;
    progress, set_progress;
    batch_finished, set_batch_finished;
    repositories, set_repositories;
    source_catalog, set_source_catalog;
    report_state, set_report_state;
    pending_sources, set_pending_sources;
    manifest_preview, set_manifest_preview;
    activity, set_activity;
    background_state, set_background_state;
    notification_history, set_notification_history;
    system_approval, set_system_approval;
    approval_error, set_approval_error;
    auto_update_result, set_auto_update_result;
    held_updates, set_held_updates;
    self_update, set_self_update;
    confirmation, set_confirmation;
    confirmation_data, set_confirmation_data;
    opened, set_opened;
    version, set_version;
}

bool_properties! {
    busy, set_busy;
    writing, set_writing;
    reading, set_reading;
    needs_poll, set_needs_poll;
    refreshing, set_refreshing;
}

/// How workers reach the running system: its package managers, and the host
/// and root that source lists are read from. Tests substitute synthetic ones.
#[derive(Clone, Copy)]
struct Natives {
    engine: fn(&[String], bool, Authorization, &Cancellation) -> Result<Engine, EngineError>,
    host: fn() -> pkgdeck_core::host::Host,
    /// Saves or removes the system update approval, behind a password.
    approve: fn(&pkgdeck_core::host::Host, bool, &Cancellation) -> Result<String, ExecutionError>,
    /// Whether the current system helper still matches a saved approval.
    #[cfg(target_os = "macos")]
    approval_probe: fn() -> bool,
    #[cfg(not(target_os = "macos"))]
    approval_probe: fn(&pkgdeck_core::host::Host) -> Option<String>,
    root: &'static str,
    metadata: crate::metadata::Sources,
    /// Load the local app catalog in the background when sections load.
    warm_catalog: bool,
    /// Why automatic updates should wait right now, if they should.
    hold: fn(&pkgdeck_core::host::Host, Waits) -> Option<Hold>,
    /// What the running Cua Driver processes have done so far.
    driver_work: fn(&pkgdeck_core::host::Host) -> DriverWork,
    /// What Wait for new releases asks of each job's engine.
    release_watch: fn() -> Option<pkgdeck_core::release_wait::ReleaseWatch>,
}
impl Natives {
    /// An engine for a job: everything that reads or changes packages waits
    /// for new releases the same way.
    fn job_engine(
        &self,
        sources: &[String],
        sources_view: bool,
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Engine, EngineError> {
        let mut engine = (self.engine)(sources, sources_view, authorization, cancel)?;
        engine.offer_everywhere();
        if let Some(watch) = (self.release_watch)() {
            engine.set_release_watch(watch);
        }
        Ok(engine)
    }
}
/// Never on battery, metered or building.
fn never_hold(_: &pkgdeck_core::host::Host, _: Waits) -> Option<Hold> {
    None
}
/// Cua Driver isn't running.
fn no_driver(_: &pkgdeck_core::host::Host) -> DriverWork {
    DriverWork::default()
}
/// New releases don't wait, whatever this machine's settings say.
fn no_release_watch() -> Option<pkgdeck_core::release_wait::ReleaseWatch> {
    None
}
/// Builds an engine for some sources, as `native_engine` does.
pub type EngineMaker =
    fn(&[String], bool, Authorization, &Cancellation) -> Result<Engine, EngineError>;
/// A machine whose only package managers are `engine`'s.
fn synthetic_natives(engine: EngineMaker) -> Natives {
    fn bare_host() -> pkgdeck_core::host::Host {
        pkgdeck_core::host::Host::new(
            pkgdeck_core::host::Runtime::Native,
            BTreeMap::from([("PATH".into(), "/nonexistent/pkgdeck".into())]),
        )
    }
    fn no_approval(
        _: &pkgdeck_core::host::Host,
        _: bool,
        _: &Cancellation,
    ) -> Result<String, ExecutionError> {
        Err(ExecutionError::Disabled(
            "PkgDeck's system helper is not installed".into(),
        ))
    }
    fn no_catalog() -> crate::metadata::Catalog {
        crate::metadata::Catalog::default()
    }
    fn offline(_: &str, _: &Cancellation) -> String {
        String::new()
    }
    Natives {
        engine,
        host: bare_host,
        approve: no_approval,
        approval_probe: NATIVES.approval_probe,
        root: "/nonexistent/pkgdeck",
        metadata: crate::metadata::Sources {
            catalog: no_catalog,
            fetch: offline,
        },
        warm_catalog: false,
        hold: never_hold,
        driver_work: no_driver,
        release_watch: no_release_watch,
    }
}
const NATIVES: Natives = Natives {
    engine: pkgdeck_core::backends::native_engine,
    host: pkgdeck_core::host::Host::current,
    approve: pkgdeck_core::unattended::set_approval,
    #[cfg(target_os = "macos")]
    approval_probe: pkgdeck_core::unattended::macos::approved,
    #[cfg(not(target_os = "macos"))]
    approval_probe: pkgdeck_core::unattended::current_runner,
    root: "/",
    metadata: crate::metadata::SYSTEM,
    warm_catalog: true,
    hold: pkgdeck_core::hold::current,
    driver_work: pkgdeck_core::hold::driver_work,
    release_watch: pkgdeck_core::release_wait::ReleaseWatch::from_saved,
};
/// Unit tests never detect the machine's own package managers.
#[cfg(not(test))]
const DEFAULT_NATIVES: Natives = NATIVES;
#[cfg(test)]
const DEFAULT_NATIVES: Natives = tests::NO_MANAGERS;

/// The operation history and where it lives, so the GUI can read it with a
/// shared lock on its own thread while changes still use `History`.
#[derive(Clone)]
struct ActivityStore {
    history: History,
    path: PathBuf,
}
impl ActivityStore {
    fn at(path: PathBuf) -> Self {
        Self {
            history: History::new(path.clone()),
            path,
        }
    }
    fn default_store() -> Option<Self> {
        pkgdeck_core::activity::default_path().map(Self::at)
    }
    /// Read the history without writing it: a shared lock lets `pkd` and
    /// other readers go on, and nothing is synced to disk. Only when an
    /// entry's owner has died is the history rewritten to settle it, and
    /// then read again.
    fn load(&self) -> std::io::Result<Vec<pkgdeck_core::activity::Entry>> {
        let entries = read_activity(&self.path)?;
        if entries.iter().any(pkgdeck_core::activity::Entry::orphaned) {
            self.history.recover_dead()?;
            return read_activity(&self.path);
        }
        Ok(entries)
    }
}
impl std::ops::Deref for ActivityStore {
    type Target = History;
    fn deref(&self) -> &History {
        &self.history
    }
}
/// Read the activity file under a shared lock. A missing file or lock
/// means no history yet.
fn read_activity(path: &std::path::Path) -> std::io::Result<Vec<pkgdeck_core::activity::Entry>> {
    use rustix::fs::{flock, FlockOperation};
    use std::io::ErrorKind;
    let lock = match std::fs::File::open(path.with_extension("lock")) {
        Ok(lock) => Some(lock),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    if let Some(lock) = &lock {
        flock(lock, FlockOperation::LockShared)?;
    }
    match std::fs::read(path) {
        Ok(bytes) => Ok(pkgdeck_core::activity::parse(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(vec![]),
        Err(error) => Err(error),
    }
}
/// Activity entries as stored, plus "labels": one line per operation in
/// people's words ("Install Firefox (Flatpak)"), in operation order.
fn activity_rows(entries: &[pkgdeck_core::activity::Entry], names: &Names) -> String {
    // What Activity kept names a task that's gone, like a cleaned folder.
    let mut names = names.clone();
    for entry in entries {
        names.keep(&entry.operations, &entry.names);
    }
    let rows: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let mut row = serde_json::to_value(entry).unwrap_or_else(|_| json!({}));
            row["labels"] = json!(entry
                .operations
                .iter()
                .map(|operation| operation_title_named(operation, &names))
                .collect::<Vec<_>>());
            row
        })
        .collect();
    encoded(rows)
}
/// Reads the Activity history off the GUI thread.
struct ActivityWorker {
    handle: thread::JoinHandle<()>,
    receiver: mpsc::Receiver<std::io::Result<Vec<pkgdeck_core::activity::Entry>>>,
}
impl Drop for Controller {
    /// Stops every thread that runs commands and waits for them, so their
    /// commands get SIGTERM before PkgDeck exits. Left running, they lose
    /// their pipe when it does, and some tools (grok) crash on that. All are
    /// told first, so their grace periods run together.
    fn drop(&mut self) {
        let worker = self.worker.take();
        let prefetch = self.prefetch_worker.take();
        let details = self.details_worker.take();
        let catalog = self.catalog_worker.take();
        let cancels = [
            worker.as_ref().map(|w| &w.cancel),
            prefetch.as_ref().map(|w| &w.cancel),
            details.as_ref().map(|w| &w.cancel),
            catalog.as_ref().map(|w| &w.cancel),
        ];
        for cancel in cancels.into_iter().flatten() {
            cancel.cancel();
        }
        let handles = [
            self.activity_worker.take().map(|w| w.handle),
            self.approval_worker.take().map(|w| w.handle),
            worker.map(|w| w.handle),
            prefetch.map(|w| w.handle),
            details.map(|w| w.handle),
            catalog.map(|w| w.handle),
        ];
        for handle in handles.into_iter().flatten() {
            let _ = handle.join();
        }
    }
}
pub struct Controller {
    rows: String,
    details: String,
    status: String,
    notice: String,
    /// The last change that failed, as its notice said, until it is
    /// dismissed, retried, or a later look shows it fixed. Activity shows it.
    failure: String,
    /// The rows a change failed on, with why: `[{target, reason}]`.
    failed_rows: String,
    progress: String,
    /// What the last batch changed, read when `writing` goes false. See
    /// `ProgressState::batch_result`.
    batch_finished: String,
    confirmation: String,
    confirmation_data: String,
    opened: String,
    /// Where tests keep the AppImages launch settings read and change.
    appimage_data: Option<PathBuf>,
    /// The package `opened` shows.
    opened_package: Option<Package>,
    /// Flatpak links install for the whole system unless the app is
    /// already installed: the last choice in their review.
    opened_flatpaks_for_system: bool,
    repositories: String,
    source_catalog: String,
    report_state: String,
    pending_sources: String,
    /// Sources the visible load asked that have not answered yet.
    asked: Vec<String>,
    manifest_preview: String,
    activity: String,
    background_state: String,
    system_approval: String,
    approval_error: String,
    auto_update_result: String,
    held_updates: String,
    self_update: String,
    /// The running copy, to tell after a change whether it was replaced.
    install: Option<pkgdeck_core::relaunch::Install>,
    notification_history: String,
    version: String,
    busy: bool,
    writing: bool,
    reading: bool,
    shutting_down: bool,
    needs_poll: bool,
    refreshing: bool,
    updates_view: bool,
    packages: Vec<Package>,
    cleanup: Vec<CleanupItem>,
    /// Cleanup reviewed outside the Clean page, such as an app's own data
    /// from its page: kept for the confirmation, never listed there.
    page_cleanup: Vec<CleanupItem>,
    failures: Vec<BackendFailure>,
    last_success: BTreeMap<String, u64>,
    retrying_sources: Option<Vec<String>>,
    detail_cache: BTreeMap<PackageId, String>,
    sources: Vec<Source>,
    pending: Option<Job>,
    queued: Option<Job>,
    confirmed_queue: VecDeque<Confirmed>,
    active_activity_id: Option<u64>,
    progress_state: Option<ProgressState>,
    revalidating: Option<Confirmed>,
    discard_revalidation: bool,
    validated_confirmed: Option<Confirmed>,
    deferred_load: Option<Job>,
    activity_store: Option<ActivityStore>,
    activity_worker: Option<ActivityWorker>,
    /// Activity changed while it was being read; read it once more after.
    activity_again: bool,
    autostart_path: Option<PathBuf>,
    background_schedule: Schedule,
    selected: Option<PackageId>,
    engine: Option<Engine>,
    view_cache: ViewCache,
    view_store: Option<ViewStore>,
    prefetched: BTreeMap<String, (Instant, Payload)>,
    background: bool,
    prefetch: Vec<String>,
    prefetch_worker: Option<PrefetchWorker>,
    details_worker: Option<DetailsWorker>,
    /// The visible section is waiting for the prefetch already loading it.
    awaiting_prefetch: bool,
    /// Closing the window discarded the read that would fill this section.
    resume_preload: bool,
    /// Rows already on screen stay until the refresh finishes instead of
    /// being replaced by each streamed partial.
    hold_partials: bool,
    /// What the failed steps of the running batch printed, until its notice
    /// takes it.
    failure_output: String,
    /// Casks of the running batch that stopped for the password.
    password_casks: Vec<PackageId>,
    /// Casks automatic runs skip until a newer version.
    needs_password: NeedsPassword,
    /// Updates that failed, which automatic runs and Update all skip until
    /// a newer version.
    failed_updates: FailedUpdates,
    /// The version each cask of the queued automatic run updates to.
    cask_versions: BTreeMap<PackageId, String>,
    /// The change the failure's Retry runs again.
    retry_job: Option<Job>,
    /// Each step that failed on a row, with why, until it works or a later
    /// look shows it done anyway. See `failed_rows`.
    failed: Vec<(Operation, String)>,
    last_rewarm: Instant,
    /// Scope, elevation, and detection time of `engine`, so searches can
    /// reuse detected managers instead of rediscovering on every query.
    engine_scope: Option<(Vec<String>, bool, Instant)>,
    reused_engine_born: Option<Instant>,
    active_view: String,
    /// How many packages the running or last search matched; its rows
    /// carry only the best of them.
    search_matches: usize,
    prepared_rows: RowsCache,
    /// Set while a details preview is applied: the quick first look sent
    /// before slower lookups finish.
    details_preview: bool,
    /// More changes the review on screen covers, run after `pending`, with
    /// the operations of the `pending` they belong to.
    pending_more: (Vec<Operation>, Vec<Job>),
    /// The package whose details load because the pointer rests on its row.
    warming: Option<PackageId>,
    catalog_checked: bool,
    catalog_worker: Option<CatalogWorker>,
    approval_worker: Option<ApprovalWorker>,
    /// Install updates that background checks find.
    auto_update: bool,
    /// The sources automatic updates leave for you.
    manual_sources: Vec<String>,
    /// What automatic updates and cleaning wait for, besides builds.
    waits: Waits,
    /// Why the updates the last background check found wait, if they do.
    auto_held: Option<Hold>,
    /// The sources whose updates a build holds, by name.
    auto_held_sources: Vec<String>,
    /// The updates the queued automatic run covers, to take the ones it
    /// finishes off the count without another check.
    auto_run_updates: Vec<PackageId>,
    /// Whether Cua Driver's automatic update waits for it to go idle.
    driver_in_use: bool,
    /// How long Cua Driver has been idle.
    driver_idle: DriverIdle,
    /// Let Update all remove packages when APT's plan does.
    allow_removals: bool,
    /// Clean once a day after a background check.
    auto_clean: bool,
    auto_clean_worktrees: bool,
    cleanup_preferences: CleanupPreferences,
    /// When automatic cleaning last ran, in seconds since 1970.
    auto_cleaned_at: u64,
    /// Cleanup tasks waiting for a build, tried again until it's over.
    waiting_cleans: Vec<WaitingClean>,
    /// When waiting tasks were last tried, in seconds since 1970.
    cleans_tried_at: u64,
    /// A window shows the sections; see `set_window_open`.
    window_open: bool,
    source_filter: Vec<String>,
    sudo: bool,
    worker: Option<Worker>,
    /// Display names of confirmed changes' packages (see `Names`).
    names: Names,
    natives: Natives,
    dirty: HashSet<&'static str>,
    on_change: Option<ChangeHook>,
}
impl Controller {
    /// Keep the slow sections between runs at `path`, and show what the last
    /// run kept until they load again.
    pub(crate) fn open_view_store(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else { return };
        let store = ViewStore::open(path);
        for (key, view) in store.cached() {
            self.view_cache.insert(key, view);
        }
        self.view_store = Some(store);
    }
}
impl Default for Controller {
    fn default() -> Self {
        Self {
            rows: "[]".into(),
            details: "{}".into(),
            status: "Choose a view or search for a package.".into(),
            notice: "{}".into(),
            failure: "{}".into(),
            failed_rows: "[]".into(),
            progress: "{}".into(),
            batch_finished: "{}".into(),
            confirmation: String::new(),
            confirmation_data: "{}".into(),
            opened: String::new(),
            appimage_data: None,
            opened_package: None,
            opened_flatpaks_for_system: false,
            repositories: "{}".into(),
            source_catalog: "[]".into(),
            report_state: r#"{"phase":"idle"}"#.into(),
            pending_sources: "[]".into(),
            asked: vec![],
            manifest_preview: "{}".into(),
            activity: "[]".into(),
            background_state: "{}".into(),
            system_approval: String::new(),
            approval_error: String::new(),
            auto_update_result: "{}".into(),
            held_updates: "[]".into(),
            self_update: String::new(),
            notification_history: "{}".into(),
            version: pkgdeck_core::VERSION.into(),
            busy: false,
            writing: false,
            reading: false,
            shutting_down: false,
            // Sections preload from startup, which poll() starts.
            needs_poll: true,
            refreshing: false,
            updates_view: false,
            packages: vec![],
            cleanup: vec![],
            page_cleanup: vec![],
            failures: vec![],
            last_success: BTreeMap::new(),
            retrying_sources: None,
            detail_cache: BTreeMap::new(),
            sources: vec![],
            pending: None,
            queued: None,
            confirmed_queue: VecDeque::new(),
            active_activity_id: None,
            progress_state: None,
            revalidating: None,
            discard_revalidation: false,
            validated_confirmed: None,
            deferred_load: None,
            activity_store: if cfg!(test) {
                None
            } else {
                ActivityStore::default_store()
            },
            activity_worker: None,
            activity_again: false,
            autostart_path: if cfg!(test) {
                None
            } else {
                pkgdeck_core::background::autostart_path()
            },
            install: if cfg!(test) {
                None
            } else {
                pkgdeck_core::relaunch::Install::current()
            },
            background_schedule: Schedule::default(),
            selected: None,
            engine: None,
            view_cache: ViewCache { entries: vec![] },
            view_store: None,
            prefetched: BTreeMap::new(),
            background: false,
            prefetch: prefetch_views(),
            prefetch_worker: None,
            details_worker: None,
            awaiting_prefetch: false,
            resume_preload: false,
            hold_partials: false,
            failure_output: String::new(),
            password_casks: Vec::new(),
            needs_password: if cfg!(test) {
                NeedsPassword::default()
            } else {
                NeedsPassword::default_store()
            },
            failed_updates: if cfg!(test) {
                FailedUpdates::default()
            } else {
                FailedUpdates::default_store()
            },
            cask_versions: BTreeMap::new(),
            retry_job: None,
            failed: vec![],
            last_rewarm: Instant::now(),
            engine_scope: None,
            reused_engine_born: None,
            active_view: "Search".into(),
            search_matches: 0,
            prepared_rows: RowsCache::default(),
            details_preview: false,
            pending_more: (Vec::new(), Vec::new()),
            warming: None,
            catalog_checked: false,
            catalog_worker: None,
            approval_worker: None,
            auto_update: false,
            manual_sources: vec![],
            waits: Waits::default(),
            auto_held: None,
            auto_held_sources: Vec::new(),
            auto_run_updates: Vec::new(),
            driver_in_use: false,
            driver_idle: DriverIdle::default(),
            allow_removals: true,
            auto_clean: false,
            auto_clean_worktrees: false,
            cleanup_preferences: CleanupPreferences::default(),
            auto_cleaned_at: 0,
            waiting_cleans: Vec::new(),
            cleans_tried_at: 0,
            source_filter: Vec::new(),
            window_open: true,
            sudo: false,
            worker: None,
            names: Names::new(),
            natives: DEFAULT_NATIVES,
            dirty: HashSet::new(),
            on_change: None,
        }
    }
}
impl Controller {
    /// A single install can target the first file in an earlier Manage all
    /// review. Its confirmation must never include the other files.
    fn review_one(&mut self, job: Job) {
        self.pending_more = Default::default();
        self.pending = Some(job);
    }
    /// Forget cached details, and drop a details lookup still running so
    /// its older reply can't refill the cache after a reload or a write.
    fn invalidate_details(&mut self) {
        self.detail_cache.clear();
        if let Some(worker) = self.details_worker.take() {
            worker.cancel.cancel();
        }
    }
    /// A preload already loading this section, so a visible load can wait
    /// for it instead of querying every manager a second time.
    /// Installed does not stand in for Updates: Updates refreshes update
    /// indexes before listing.
    fn awaits_prefetch(&self, key: &str) -> bool {
        self.prefetch_worker
            .as_ref()
            .is_some_and(|worker| !worker.stale && worker.key == key)
    }
    /// Whether poll() may still deliver something or start queued work:
    /// any worker thread, a section waiting for its preload, or preloads
    /// that are due and not held back by a change awaiting confirmation.
    /// See the `reading` property.
    fn only_reading(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|worker| matches!(worker.job, Job::Load(..) | Job::Details(_)))
            && self.confirmed_queue.is_empty()
            && self.validated_confirmed.is_none()
            && !matches!(
                self.queued,
                Some(
                    Job::PlanOperation(..)
                        | Job::PlanAdoption(..)
                        | Job::PlanAdoptAll(..)
                        | Job::PlanUpgrade(..)
                )
            )
    }
    fn outstanding(&self) -> bool {
        let held = self.pending.is_some() || !self.confirmed_queue.is_empty();
        self.worker.is_some()
            || self.prefetch_worker.is_some()
            || self.details_worker.is_some()
            || self.catalog_worker.is_some()
            || self.approval_worker.is_some()
            || self.activity_worker.is_some()
            || self.awaiting_prefetch
            || self.window_open && !self.prefetch.is_empty() && !held
    }
    /// Keep `waiting` tasks waiting for a build. A task already waiting
    /// takes the newer review, and settles every run it waits in.
    fn keep_waiting(&mut self, waiting: Vec<WaitingClean>) {
        for mut new in waiting {
            if let Some(at) = self
                .waiting_cleans
                .iter()
                .position(|old| old.item.id == new.item.id)
            {
                let old = self.waiting_cleans.remove(at);
                new.activity.splice(0..0, old.activity);
            }
            self.waiting_cleans.push(new);
        }
    }
    /// The sources whose automatic updates wait for builds right now.
    fn held_for_builds(&self) -> &[String] {
        match self.auto_held {
            Some(Hold::Build) => &self.auto_held_sources,
            _ => &[],
        }
    }
    /// Whether the saved approval still covers the helper this app would
    /// start, so an unattended update can't stop at a password prompt.
    fn approval_current(&self) -> bool {
        let saved = self.system_approval.to_string();
        if saved.is_empty() {
            return false;
        }
        #[cfg(target_os = "macos")]
        {
            saved == pkgdeck_core::unattended::macos::KEY && (self.natives.approval_probe)()
        }
        #[cfg(not(target_os = "macos"))]
        {
            (self.natives.approval_probe)(&(self.natives.host)()).as_ref() == Some(&saved)
        }
    }
    /// An accepted change owns the next turn even if a cancelled read is
    /// still winding down. A quiet refresh alone gives way to a new request.
    fn foreground_worker(&self) -> bool {
        !self.confirmed_queue.is_empty()
            || self.worker.is_some() && !self.background && !self.refreshing
    }
    fn showing_updates(&self, key: &str) -> bool {
        self.active_view == "Updates"
            && cache_key("Updates", "", &self.source_filter, self.sudo) == key
    }
    fn write_pending(&self) -> bool {
        self.worker.as_ref().is_some_and(|w| w.job.writes()) || !self.confirmed_queue.is_empty()
    }
    fn job_names(&self, job: &Job) -> Names {
        match job.opened() {
            Some(package) => Names::from([(package.id.clone(), package.display_name.clone())]),
            None => self.names_for(&job.operations()),
        }
    }
    /// Names for what these operations change: remembered from
    /// confirmation, else from the rows on screen.
    fn names_for(&self, operations: &[Operation]) -> Names {
        let packages = operations
            .iter()
            .filter_map(package_target)
            .filter_map(|id| {
                self.names
                    .get(id)
                    .cloned()
                    .or_else(|| {
                        self.packages
                            .iter()
                            .find(|package| package.id == *id)
                            .map(|package| package.display_name.clone())
                    })
                    .filter(|name| !name.trim().is_empty())
                    .map(|name| (id.clone(), name))
            })
            .collect();
        let cleanup = operations
            .iter()
            .filter_map(|operation| match operation {
                Operation::Clean(id) => self
                    .names
                    .cleanup
                    .get(id)
                    .cloned()
                    .or_else(|| {
                        self.cleanup
                            .iter()
                            .chain(&self.page_cleanup)
                            .find(|item| item.id == *id)
                            .map(|item| item.title.clone())
                    })
                    .filter(|title| !title.trim().is_empty())
                    .map(|title| (id.clone(), title)),
                _ => None,
            })
            .collect();
        Names { packages, cleanup }
    }
    /// Forget preloaded sections and load them again from scratch.
    fn invalidate_prefetch(&mut self) {
        self.prefetched.clear();
        self.retarget_prefetch();
    }
    /// Changing sections may change the set of sources to warm. An explicit
    /// check owns its filter-specific key until it is read or invalidated.
    fn retarget_prefetch(&mut self) {
        self.prefetched
            .retain(|_, (_, payload)| matches!(payload, Payload::CheckedUpdates(..)));
        self.prefetch = prefetch_views();
        self.awaiting_prefetch = false;
        if let Some(worker) = &mut self.prefetch_worker {
            worker.cancel.cancel();
            worker.stale = true;
        }
    }
}

impl Controller {
    /// Hides the notice. A failure stays in Activity, with its Retry.
    pub fn dismiss_notice(&mut self) {
        self.set_notice("{}");
    }
    /// Forgets the last failure, its Retry, and the notice still showing it.
    pub fn dismiss_failure(&mut self) {
        self.retry_job = None;
        let notice: Value = serde_json::from_str(&self.notice().to_string()).unwrap_or_default();
        if notice["kind"] == "error" {
            self.set_notice("{}");
        }
        self.set_failure("{}");
    }
    /// Run again what the failure reports as failed. The change was already
    /// confirmed, and it is reviewed again before it runs, like any other.
    pub fn retry_change(&mut self) {
        let Some(job) = self.retry_job.take() else {
            return;
        };
        self.set_notice("{}");
        self.set_failure("{}");
        self.accept_confirmed(job);
        self.sync_needs_poll();
    }
    /// Read the Activity history on a worker; poll() publishes it. A read
    /// requested while one runs starts again after it, so the newest state
    /// always lands last.
    pub fn refresh_activity(&mut self) {
        if self.shutting_down {
            return;
        }
        let Some(store) = self.activity_store.clone() else {
            return;
        };
        if self.activity_worker.is_some() {
            self.activity_again = true;
            return;
        }
        let (sender, receiver) = crate::wake::channel();
        let handle = thread::spawn(move || {
            let _ = sender.send(store.load());
        });
        self.activity_worker = Some(ActivityWorker { handle, receiver });
        self.sync_needs_poll();
    }
    fn poll_activity(&mut self) {
        let Some(worker) = &self.activity_worker else {
            return;
        };
        // The reader wakes the window as it replies, a moment before its
        // thread ends: the reply counts then, not after the next wake.
        let reply = worker.receiver.try_recv().ok();
        if reply.is_none() && !worker.handle.is_finished() {
            return;
        }
        let worker = self.activity_worker.take().unwrap();
        let _ = worker.handle.join();
        // A reply sent between the look above and the thread ending.
        let reply = reply.or_else(|| worker.receiver.try_recv().ok());
        if let Some(Ok(entries)) = reply {
            let rows = activity_rows(&entries, &self.names);
            self.set_activity(rows);
        }
        if std::mem::take(&mut self.activity_again) {
            self.refresh_activity();
        }
    }
    /// Keep `needs_poll` true exactly while poll() has something to do.
    fn sync_needs_poll(&mut self) {
        let outstanding = self.outstanding();
        self.set_needs_poll(outstanding);
        let reading = self.only_reading();
        self.set_reading(reading);
    }
    fn start_confirmed(&mut self, entry: Confirmed) {
        if let (Some(store), Some(id)) = (self.activity_store.clone(), entry.activity_id) {
            let _ = store.state(id, State::Running);
        }
        self.active_activity_id = entry.activity_id;
        self.refresh_activity();
        self.start(entry.job);
    }
    fn accept_confirmed(&mut self, job: Job) {
        // A Retry delivered from the last frame must not create a new
        // activity record or join the queue behind the cancelled worker.
        if self.shutting_down {
            return;
        }
        let active = self.worker.as_ref().map(|worker| &worker.job);
        if let Some(message) = queue_conflict(
            &job,
            active,
            &self.confirmed_queue,
            self.revalidating.as_ref(),
            self.validated_confirmed.as_ref(),
        ) {
            self.set_status(message);
            return;
        }
        let operations = job.operations();
        let names = self.job_names(&job);
        let saved = names.of(&operations);
        // File jobs carry their own name. Putting it in the row cache
        // would rename later changes to a listed package with the same ID.
        if job.opened().is_none() {
            if self.names.len() > 256 {
                self.names.clear();
            }
            self.names.extend(names);
        }
        // Some managers refresh their indexes as part of the read. There
        // is no separate operation to show in Activity for those checks.
        let activity_id = self
            .activity_store
            .as_ref()
            .filter(|_| !operations.is_empty())
            .and_then(|store| store.begin("gui", operations, saved, State::Queued).ok());
        let cleanup_preview = if let Job::CleanAll(operations) = &job {
            self.cleanup
                .iter()
                .chain(&self.page_cleanup)
                .filter(|item| operations.contains(&Operation::Clean(item.id.clone())))
                .cloned()
                .collect()
        } else {
            vec![]
        };
        let entry = Confirmed {
            job,
            activity_id,
            cleanup_preview,
        };
        if self.worker.is_some() || !self.confirmed_queue.is_empty() {
            self.confirmed_queue.push_back(entry);
            self.refresh_activity();
            self.set_status("Operation queued.");
            self.set_busy(true);
            if let Some(worker) = &self.worker {
                if !worker.job.writes() {
                    worker.cancel.cancel();
                }
            }
        } else {
            self.start_confirmed(entry);
        }
    }
    fn validate_confirmed(&mut self, entry: Confirmed) {
        let plan = match &entry.job {
            Job::Write(operation, _, opened) => {
                Job::PlanOperation(operation.clone(), opened.clone())
            }
            Job::UpgradeAll(operations, _) => Job::PlanUpgrade(
                operations.clone(),
                operations.len(),
                Some(self.packages.clone()),
            ),
            Job::CleanAll(operations) => Job::PlanCleanAll(operations.clone()),
            _ => {
                self.start_confirmed(entry);
                return;
            }
        };
        self.revalidating = Some(entry);
        self.start(plan);
    }
    fn fail_revalidation(&mut self, entry: Confirmed) {
        if let (Some(store), Some(id)) = (self.activity_store.clone(), entry.activity_id) {
            let outcomes = entry
                .job
                .operations()
                .iter()
                .map(|_| (Outcome::Failed, None))
                .collect();
            let _ = store.finish(id, outcomes);
        }
        self.refresh_activity();
    }
    pub fn cancel_queued(&mut self) {
        let mut cancelled = Vec::new();
        while let Some(entry) = self.confirmed_queue.pop_front() {
            cancelled.push(entry);
        }
        if let Some(entry) = self.revalidating.take() {
            cancelled.push(entry);
            self.discard_revalidation = true;
            if let Some(worker) = &self.worker {
                worker.cancel.cancel();
            }
        }
        if let Some(entry) = self.validated_confirmed.take() {
            cancelled.push(entry);
        }
        for entry in cancelled {
            if let Job::CheckUpdates { view_key, .. } = &entry.job {
                if self.showing_updates(view_key) {
                    self.set_phase("cancelled");
                }
            }
            if let (Some(store), Some(id)) = (self.activity_store.clone(), entry.activity_id) {
                let outcomes = entry
                    .job
                    .operations()
                    .iter()
                    .map(|_| (Outcome::Cancelled, None))
                    .collect();
                let _ = store.finish(id, outcomes);
            }
        }
        self.refresh_activity();
        self.sync_needs_poll();
    }
    fn successful_sources(&self) -> Vec<String> {
        let state: Value =
            serde_json::from_str(&self.report_state().to_string()).unwrap_or_default();
        serde_json::from_value(state["successful_sources"].clone()).unwrap_or_default()
    }
    /// When the rows on screen were read, as `report_state.checked_at`.
    fn set_checked_at(&mut self, epoch: u64) {
        let mut state: Value =
            serde_json::from_str(&self.report_state().to_string()).unwrap_or_else(|_| json!({}));
        state["checked_at"] = json!(epoch);
        self.set_report_state(encoded(state));
    }
    fn set_phase(&mut self, phase: &str) {
        let mut state: Value =
            serde_json::from_str(&self.report_state().to_string()).unwrap_or_else(|_| json!({}));
        // Unsupported sources have no rows or reported failures. Keep the
        // reason so reopening the section cannot signal a successful check.
        if matches!(phase, "cached" | "stale") && state["phase"] == "unsupported" {
            return;
        }
        state["phase"] = json!(phase);
        self.set_report_state(encoded(state));
    }
    fn set_package_report_state(&mut self, report: &PackageReport, loading: bool) {
        let sudo = self.sudo;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let retried = self.retrying_sources.clone();
        for source in report
            .successful_sources
            .iter()
            .filter(|source| retried.as_ref().is_none_or(|ids| ids.contains(source)))
        {
            self.last_success.insert(source.clone(), now);
        }
        let failures: Vec<_> = report
            .failures
            .iter()
            .filter(|failure| read_failed(failure))
            .map(|failure| failure_entry(failure, sudo))
            .collect();
        let phase = if loading {
            "loading"
        } else if failures.is_empty()
            && report.successful_sources.is_empty()
            && !report.failures.is_empty()
        {
            "unsupported"
        } else if failures.is_empty() {
            "complete"
        } else if report.successful_sources.is_empty() && report.packages.is_empty() {
            "failed"
        } else {
            "partial"
        };
        let last_success = self.last_success.clone();
        let mut state = json!({
            "phase": phase, "failures": failures,
            "successful_sources": report.successful_sources,
            "last_success": last_success
        });
        if self.active_view == "Search" && self.search_matches > report.packages.len() {
            state["matches"] = json!(self.search_matches);
        }
        // Only a finished read says when the section was checked.
        if !loading {
            state["checked_at"] = json!(now);
        }
        self.set_report_state(encoded(state));
    }
    fn start(&mut self, job: Job) {
        self.start_job(job);
        self.sync_needs_poll();
    }
    fn start_job(&mut self, job: Job) {
        if self.shutting_down {
            return;
        }
        if matches!(&job, Job::Load(view, _) if view == "Search") {
            self.search_matches = 0;
        }
        // The quiet reload of the section on screen, behind its cached rows.
        let quiet =
            self.refreshing && matches!(&job, Job::Load(view, _) if *view == self.active_view);
        if let Some(worker) = &self.worker {
            if self.background || self.refreshing {
                worker.cancel.cancel();
                // The cancelled read's replies are dropped. A request of
                // the user's replaces a quiet reload; the cached rows
                // stay on screen, marked stale.
                self.background = true;
                if !quiet {
                    self.set_refreshing(false);
                }
                self.queued = Some(job);
                // A confirmed foreground request preempts background
                // loading: report busy at once so the UI waits for the
                // queued job instead of reading idle state while the
                // background worker winds down.
                if !quiet {
                    self.set_busy(true);
                }
            }
            return;
        }
        if matches!(job, Job::OpenInput(_)) {
            self.pending = None;
            self.set_confirmation(String::new());
            self.set_confirmation_data("{}");
        }
        let source_filter = self.source_filter.clone();
        let batch_mode = batch_mode(&job);
        // An automatic run never shows a password dialog: Linux uses the
        // polkit rule, macOS sudo -n, which works only under the sudoers
        // entry. Casks get no password dialog either, so without the entry
        // one that needs sudo fails at once instead of waiting.
        let authorization = if self.sudo || batch_mode.is_some() && cfg!(target_os = "macos") {
            Authorization::SudoNonInteractive
        } else {
            Authorization::Polkit
        };
        if job.writes() {
            // A write changes what a preload would show; load it again after.
            if let Some(worker) = &mut self.prefetch_worker {
                worker.cancel.cancel();
                worker.stale = true;
            }
            self.prefetch = prefetch_views();
        }
        let cancel = Cancellation::default();
        let (sender, receiver) = crate::wake::channel();
        let followed = followed_sources(&job);
        let token = if followed.is_empty() {
            cancel.clone()
        } else {
            cancel.with_output(output_follower(followed, sender.clone()))
        };
        let worker_job = job.clone();
        // Loads rebuild for fresh discovery; the previous engine is dropped.
        // Details can reuse a warm engine; mutation jobs always rediscover.
        // Searches reuse a recent engine with the same scope, so typing
        // does not detect every package manager again for each query.
        let mut cached = self.engine.take();
        let scope = self.engine_scope.take();
        let search_scope = engine_source(&job, &source_filter);
        let warm_search = matches!(&job, Job::Load(view, _) if view == "Search")
            && scope.as_ref().is_some_and(|(sources, sudo, born)| {
                *sources == search_scope && *sudo == self.sudo && recent_view(born.elapsed())
            });
        self.reused_engine_born = scope.filter(|_| warm_search).map(|(_, _, born)| born);
        let cleanup = self.cleanup.clone();
        let natives = self.natives;
        let hold_partials = self.hold_partials;
        // Keep read snapshots while a native write owns the worker. The UI
        // can browse them, clearly marked stale, until the queue drains.
        let handle = thread::spawn(move || {
            let sources_view = matches!(&job, Job::Load(view, _) | Job::RetrySource(view, ..) if view == "Sources");
            let mut send = |mut reply| {
                // When the UI holds older rows until the reload finishes,
                // skip enriching and JSON-encoding intermediate partials that
                // would be discarded, and only report which sources answered.
                if hold_partials {
                    if let Reply::Partial(report) = reply {
                        let _ = sender.send(Reply::Answered(answered(&report)));
                        return;
                    }
                    if let Reply::CleanupPartial(report) = reply {
                        let mut done: Vec<String> = report
                            .items
                            .iter()
                            .map(|item| item.id.backend.clone())
                            .chain(report.failures.iter().map(|f| f.backend.clone()))
                            .collect();
                        done.sort();
                        done.dedup();
                        let _ = sender.send(Reply::Answered(done));
                        return;
                    }
                }
                match &mut reply {
                    // Rows are made here, off the window's thread.
                    Reply::Partial(report) | Reply::Done(Ok(Payload::Packages(report))) => {
                        for package in &mut report.packages {
                            crate::metadata::enrich_cached(package);
                        }
                        let _ = sender.send(Reply::Rows(PreparedRows::new(&report.packages)));
                    }
                    Reply::Done(Ok(Payload::CheckedUpdates(report, _))) => {
                        for package in &mut report.packages {
                            crate::metadata::enrich_cached(package);
                        }
                        let _ = sender.send(Reply::Rows(PreparedRows::new(&report.packages)));
                    }
                    Reply::Done(Ok(
                        Payload::RetryPackages(_, report) | Payload::RetryFailedUpdates(_, report),
                    )) => {
                        for package in &mut report.packages {
                            crate::metadata::enrich_cached(package);
                        }
                    }
                    Reply::Done(Ok(Payload::Details(details))) => {
                        crate::metadata::enrich(&mut details.package, natives.metadata);
                        let _ = sender.send(Reply::DetailsPreview(details.clone()));
                        crate::metadata::details(&mut details.package, &token, natives.metadata)
                    }
                    _ => {}
                }
                let _ = sender.send(reply);
            };
            let root = std::path::Path::new(natives.root);
            if let Job::Repositories(action) = &job {
                let transport = pkgdeck_core::backends::NativeTransport {
                    host: (natives.host)(),
                    authorization,
                };
                let result = action
                    .as_ref()
                    .map(|action| repositories::apply(&transport, action, &token))
                    .transpose()
                    .map(|_| Payload::Repositories(repositories::list(&transport, root, &token)));
                send(Reply::Done(result));
                return;
            }
            if let Job::ImportRepository(import) = &job {
                let transport = pkgdeck_core::backends::NativeTransport {
                    host: (natives.host)(),
                    authorization,
                };
                let result = repository_input::apply(import, authorization, &token)
                    .map(|_| Payload::Repositories(repositories::list(&transport, root, &token)));
                send(Reply::Done(result));
                return;
            }
            if let Job::OpenInput(input) = &job {
                let mut result = inspect_open_input(input, &token);
                // The catalog names an opened app and gives its icon,
                // description and screenshots, as on a search result's page.
                if let Ok(Payload::OpenPackage(details)) = &mut result {
                    crate::metadata::enrich(&mut details.package, natives.metadata);
                    crate::metadata::details(&mut details.package, &token, natives.metadata);
                }
                send(Reply::Done(result));
                return;
            }
            // A warm search always has the engine its scope describes.
            if let Some(mut engine) = cached.take_if(|_| warm_search) {
                execute(&mut engine, job, &token, &mut send);
                send(Reply::Engine(Box::new(engine)));
                return;
            }
            // Fast path: Details against a warm engine reuse detected state
            // outright. A filter change since discovery surfaces as
            // UnknownBackend and falls through to the scoped rebuild below.
            if let (Job::Details(id), Some(mut engine)) = (&job, cached) {
                match engine.details_reuse(id, &token) {
                    Ok(details) => {
                        send(Reply::Done(Ok(Payload::Details(Box::new(details)))));
                        send(Reply::Engine(Box::new(engine)));
                        return;
                    }
                    Err(EngineError::UnknownBackend(_)) => {}
                    Err(error) => {
                        send(Reply::Done(Err(error)));
                        send(Reply::Engine(Box::new(engine)));
                        return;
                    }
                }
            }
            match natives.job_engine(
                &engine_source(&job, &source_filter),
                sources_view,
                authorization,
                &token,
            ) {
                Ok(mut engine) => {
                    for item in cleanup {
                        engine.remember_cleanup_plan(item);
                    }
                    if let Job::UpgradeAll(_, Some(plan)) = &job {
                        engine.remember_apt_upgrade_plan(plan.clone());
                    }
                    if let Some(mode) = batch_mode {
                        engine.set_batch_mode(mode);
                    }
                    engine.set_unattended(matches!(
                        job,
                        Job::AutoUpgrade(..) | Job::AutoClean { .. }
                    ));
                    engine.set_joins_cask_updates(joins_cask_updates(&job, authorization));
                    if let Job::Write(_, Some(plan), _) = &job {
                        engine.remember_operation_plan((**plan).clone());
                    }
                    execute(&mut engine, job, &token, &mut send);
                    send(Reply::Engine(Box::new(engine)));
                }
                Err(error) => send(Reply::Done(Err(error))),
            }
        });
        let writing = worker_job.writes();
        let progress = writing.then(|| {
            ProgressState::new(
                &worker_job,
                self.active_activity_id,
                &self.job_names(&worker_job),
            )
            .with_rows(&self.packages)
        });
        self.worker = Some(Worker {
            handle,
            receiver,
            cancel,
            job: worker_job,
        });
        if let Some(progress) = progress {
            self.set_progress(progress.snapshot());
            self.progress_state = Some(progress);
        }
        let foreground = !self.background && !quiet;
        self.set_busy(foreground);
        self.set_writing(writing);
    }
    /// Remember the sources a visible load still waits for and show them.
    fn set_asked(&mut self, sources: Vec<String>) {
        self.asked = sources;
        self.show_pending();
    }
    /// Show what the visible section still waits for: its preload's
    /// sources while it waits on one, else its own load's.
    fn show_pending(&mut self) {
        let pending: Vec<&String> = if self.awaiting_prefetch {
            self.prefetch_worker
                .iter()
                .filter(|worker| !worker.stale && worker.view == self.active_view)
                .flat_map(|worker| {
                    let answered = &worker.answered;
                    worker.asked.iter().filter(|id| !answered.contains(id))
                })
                .collect()
        } else {
            self.asked.iter().collect()
        };
        let pending = encoded(pending);
        self.set_pending_sources(pending);
    }
    fn follow_output(&mut self, line: &str) {
        if let Some(state) = self.progress_state.as_mut() {
            if state.observe(line) {
                let snapshot = state.snapshot();
                self.set_progress(snapshot);
            }
        }
    }
    fn update_progress(&mut self, event: &Event) {
        if let Some(state) = self.progress_state.as_mut() {
            state.apply(event);
            let snapshot = state.snapshot();
            self.set_progress(snapshot);
        }
    }

    /// Stop accepting work, then cancel. Poll still delivers the last
    /// worker reply and records the outcome of the active operation.
    pub fn shutdown(&mut self) {
        self.shutting_down = true;
        if let Some(worker) = &self.prefetch_worker {
            worker.cancel.cancel();
        }
        self.cancel();
    }

    pub fn cancel(&mut self) {
        self.prefetch.clear();
        self.cancel_queued();
        self.deferred_load = None;
        if self.worker.is_some() {
            // An explicit cancellation also drops any queued selection: the
            // user asked everything to stop, not to continue afterwards.
            self.queued = None;
        }
        // The details lookup runs beside the list load. Drop it here so a
        // reply already in its channel cannot refill the cache or replace
        // the cancellation status.
        let details = self.details_worker.take();
        if let Some(worker) = &details {
            worker.cancel.cancel();
        }
        if self.worker.is_some() || details.is_some() {
            if let Some(worker) = &self.worker {
                worker.cancel.cancel();
            }
            self.set_asked(vec![]);
            self.set_status("Cancelling once the package manager finishes safely…");
        }
        self.sync_needs_poll();
    }

    /// Publish what background threads delivered and start queued work.
    /// Afterwards `needs_poll` says whether anything is still outstanding.
    pub fn poll(&mut self) {
        self.poll_approval();
        self.poll_work();
        self.poll_activity();
        self.sync_needs_poll();
    }
    fn poll_work(&mut self) {
        if let Some(worker) = &self.catalog_worker {
            if let Ok(sources) = worker.receiver.try_recv() {
                let worker = self.catalog_worker.take().unwrap();
                let _ = worker.handle.join();
                if !self.catalog_checked {
                    let rows: Vec<_> = sources.iter().map(source_row).collect();
                    self.adopt_source_catalog(&rows);
                }
            }
        }
        self.poll_prefetch();
        self.show_pending();
        self.poll_details();
        let Some(worker) = &self.worker else {
            return;
        };
        let mut replies: Vec<_> = worker.receiver.try_iter().collect();
        let complete =
            replies.iter().any(|r| matches!(r, Reply::Done(_))) || worker.handle.is_finished();
        let cancelled = worker.cancel.requested();
        // A load another request replaced no longer waits on screen.
        if (cancelled || self.background) && !self.asked.is_empty() {
            self.set_asked(vec![]);
        }
        // A finished worker's thread may still have sent its last replies.
        let finished = complete.then(|| {
            let Worker {
                handle,
                receiver,
                cancel,
                job,
            } = self.worker.take().unwrap();
            let joined = handle.join();
            replies.extend(receiver.try_iter());
            (job, cancel, joined)
        });
        let replies: Vec<_> = replies
            .into_iter()
            .filter_map(|reply| match reply {
                Reply::Inventory(report, refreshed) => {
                    if !cancelled {
                        self.warm_inventory(report, refreshed);
                    }
                    None
                }
                // Only a visible load shows what it still waits for.
                Reply::Asked(sources) => {
                    if !cancelled && !self.background {
                        self.set_asked(sources);
                    }
                    None
                }
                Reply::Answered(done) => {
                    if !self.asked.is_empty() {
                        let mut pending = self.asked.clone();
                        pending.retain(|id| !done.contains(id));
                        self.set_asked(pending);
                    }
                    None
                }
                // Partials are cumulative: a source counts as answered once
                // it succeeded or failed.
                Reply::Partial(report) => {
                    if !self.asked.is_empty() {
                        let answered = answered(&report);
                        let mut pending = self.asked.clone();
                        pending.retain(|id| !answered.contains(id));
                        self.set_asked(pending);
                    }
                    Some(Reply::Partial(report))
                }
                Reply::CleanupPartial(report) => {
                    if !self.asked.is_empty() {
                        let done: Vec<&str> = report
                            .items
                            .iter()
                            .map(|item| item.id.backend.as_str())
                            .chain(report.failures.iter().map(|f| f.backend.as_str()))
                            .collect();
                        let mut pending = self.asked.clone();
                        pending.retain(|id| !done.contains(&id.as_str()));
                        self.set_asked(pending);
                    }
                    Some(Reply::CleanupPartial(report))
                }
                // Sent just before Done, which reads it, so it is kept
                // whether or not the worker has finished by now.
                Reply::FailureOutput(output) => {
                    self.failure_output = output;
                    None
                }
                Reply::NeedsPassword(id) => {
                    self.password_casks.push(id);
                    None
                }
                Reply::Matches(count) => {
                    self.search_matches = count;
                    None
                }
                Reply::Rows(rows) => {
                    if !cancelled {
                        self.prepared_rows.insert(*rows);
                    }
                    None
                }
                reply => Some(reply),
            })
            .collect();
        // Partials are cumulative: only the newest of a batch is shown.
        let newest = replies.iter().rposition(|reply| {
            matches!(
                reply,
                Reply::Partial(_)
                    | Reply::CleanupPartial(_)
                    | Reply::Done(Ok(Payload::Packages(_) | Payload::Cleanup(_)))
            )
        });
        let replies: Vec<_> = replies
            .into_iter()
            .enumerate()
            .filter(|(at, reply)| {
                !matches!(reply, Reply::Partial(_) | Reply::CleanupPartial(_))
                    || Some(*at) == newest
            })
            .map(|(_, reply)| reply)
            .collect();
        if let Some((job, cancel, joined)) = finished {
            // A source that never answered is not waited for any more.
            self.set_asked(vec![]);
            let password_casks = std::mem::take(&mut self.password_casks);
            let done = replies.iter().find_map(|reply| match reply {
                Reply::Done(result) => Some(result),
                _ => None,
            });
            if let Some(done) = done {
                self.remember_update_outcomes(&job, done, &password_casks);
            }
            if matches!(job, Job::AutoUpgrade(..)) && !password_casks.is_empty() {
                let needed: Vec<(String, String)> = password_casks
                    .iter()
                    .filter_map(|id| {
                        let version = self.cask_versions.get(id)?.clone();
                        Some((id.name.clone(), version))
                    })
                    .collect();
                let waiting: Vec<(String, String)> = self
                    .cask_versions
                    .iter()
                    .map(|(id, version)| (id.name.clone(), version.clone()))
                    .collect();
                self.needs_password.remember(&needed, &waiting);
            }
            if let Job::AutoUpgrade(operations, _) = &job {
                if let Some(Reply::Done(Ok(Payload::Batch(ran)))) =
                    replies.iter().find(|reply| matches!(reply, Reply::Done(_)))
                {
                    let count = |outcome: Outcome| ran.outcomes().filter(|o| *o == outcome).count();
                    self.set_auto_update_result(encoded(json!({
                        "updated": count(Outcome::Finished),
                        "failed": count(Outcome::Failed) + count(Outcome::Cancelled),
                        "total": operations.len(),
                    })));
                    self.forget_finished_updates(operations, ran);
                }
            }
            // A source that just refreshed was checked successfully, even
            // before any page has listed it.
            let finished: Vec<Operation> = match replies
                .iter()
                .find(|reply| matches!(reply, Reply::Done(_)))
            {
                Some(Reply::Done(Ok(Payload::Batch(ran) | Payload::CheckedUpdates(_, ran)))) => job
                    .operations()
                    .into_iter()
                    .zip(ran.outcomes())
                    .filter(|(_, outcome)| *outcome == Outcome::Finished)
                    .map(|(operation, _)| operation)
                    .collect(),
                Some(Reply::Done(Ok(_))) => job.operations(),
                _ => vec![],
            };
            let refreshed: Vec<String> = finished
                .iter()
                .filter(|operation| matches!(operation, Operation::Refresh { .. }))
                .map(|operation| operation.backend().to_string())
                .collect();
            if !refreshed.is_empty() {
                let now = epoch_seconds();
                for backend in refreshed {
                    self.last_success.insert(backend, now);
                }
                let mut state: Value = serde_json::from_str(&self.report_state().to_string())
                    .unwrap_or_else(|_| json!({}));
                state["last_success"] = json!(self.last_success);
                self.set_report_state(encoded(state));
            }
            // A change can replace PkgDeck itself; the new copy runs once
            // this one restarts.
            if job.writes()
                && self.self_update.is_empty()
                && replies
                    .iter()
                    .any(|reply| matches!(reply, Reply::Done(Ok(_))))
                && self
                    .install
                    .as_ref()
                    .is_some_and(pkgdeck_core::relaunch::Install::updated)
            {
                let how = if matches!(job, Job::AutoUpgrade(..)) {
                    "automatic"
                } else {
                    "manual"
                };
                self.set_self_update(how);
            }
            for reply in replies {
                if self.background {
                    if !cancel.requested() {
                        match reply {
                            Reply::Done(Ok(Payload::RetriedCleans(items, ran))) => {
                                self.finish_retried_cleans(&items, &ran)
                            }
                            // Tasks a retry couldn't start keep waiting.
                            Reply::Done(Err(_)) if matches!(job, Job::RetryCleans(_)) => {}
                            Reply::Done(Ok(Payload::BackgroundUpdates(report))) => {
                                self.finish_background_check(report)
                            }
                            Reply::Done(Err(error)) => self.finish_background_error(&error),
                            Reply::Done(Ok(payload)) => {
                                if let Job::Load(view, query) = &job {
                                    if let Payload::Sources(sources) = &payload {
                                        let rows: Vec<_> = sources.iter().map(source_row).collect();
                                        self.adopt_source_catalog(&rows);
                                    }
                                    let key =
                                        cache_key(view, query, &self.source_filter, self.sudo);
                                    self.prefetched.insert(key, (Instant::now(), payload));
                                }
                            }
                            _ => {}
                        }
                    }
                    continue;
                }
                match reply {
                    // The join above guarantees the thread finished sending.
                    Reply::Engine(engine) => {
                        // Remember what this engine detected so the next
                        // search can reuse it. Only reads leave a reusable one.
                        let born = self.reused_engine_born.take();
                        let scope = matches!(job, Job::Load(ref view, _) if view != "Sources")
                            .then(|| {
                                (
                                    engine_source(&job, &self.source_filter),
                                    self.sudo,
                                    born.unwrap_or_else(Instant::now),
                                )
                            });
                        self.engine_scope = scope;
                        self.engine = Some(*engine);
                    }
                    Reply::Partial(report) => {
                        if !self.hold_partials {
                            self.apply(Ok(Payload::Packages(report)));
                        }
                    }
                    Reply::DetailsPreview(details) => {
                        self.details_preview = true;
                        self.apply(Ok(Payload::Details(details)));
                        self.details_preview = false;
                    }
                    Reply::Done(result) => {
                        let (result, checked) = match result {
                            Ok(Payload::CheckedUpdates(report, ran)) => {
                                // Settle the operation now, even if another page
                                // has to keep the report for a later visit.
                                (
                                    Ok(Payload::Batch(ran.clone())),
                                    Some(Payload::CheckedUpdates(report, ran)),
                                )
                            }
                            result => (result, None),
                        };
                        if self.discard_revalidation && job.reviews() {
                            continue;
                        }
                        if let Err(error) = &result {
                            if let Some(notice) =
                                preflight_notice(&job, error, self.sudo, &self.job_names(&job))
                            {
                                self.retry_job = None;
                                self.set_failure(encoded(notice.clone()));
                                self.set_notice(encoded(notice));
                            }
                        }
                        if job.writes() {
                            self.mark_opened_installed(&job, &result);
                            // A changed plan is not a failure: the new plan
                            // opens for review right after this.
                            let mut notice = if repreview_changed_plan(
                                &job,
                                &result,
                                &self.packages,
                            )
                            .is_some()
                            {
                                json!({"kind": "info", "title": "The planned changes are different now. Review them again."})
                            } else {
                                let names = self.job_names(&job);
                                password_notice(&job, &result, &password_casks, &names)
                                    .unwrap_or_else(|| {
                                        write_notice(&job, &result, self.sudo, &names)
                                    })
                            };
                            note_replaced_copy(&mut notice, &job, job.opened());
                            let batch_output = std::mem::take(&mut self.failure_output);
                            let retry = if notice["kind"] == "error" {
                                let output = if batch_output.is_empty() {
                                    result
                                        .as_ref()
                                        .err()
                                        .and_then(raw_failure_output)
                                        .unwrap_or_default()
                                } else {
                                    batch_output
                                };
                                if !output.is_empty() {
                                    notice["output"] = json!(output);
                                }
                                retry_job(&job, &result)
                            } else {
                                None
                            };
                            notice["retry"] = json!(retry.is_some());
                            // Only a failure replaces the last one, and its Retry.
                            if notice["kind"] == "error" {
                                // Only a password refused needs the person now.
                                notice["urgent"] =
                                    json!(matches!(&result, Err(error) if is_denied(error)));
                                self.retry_job = retry;
                                self.set_failure(encoded(notice.clone()));
                            }
                            self.remember_failed_rows(&job, &result);
                            if !matches!(job, Job::CheckUpdates { .. })
                                || notice["kind"] != "success"
                            {
                                self.set_notice(encoded(notice));
                            }
                            let ended: Vec<_> = match &result {
                                Ok(Payload::Batch(ran)) => ran.ended(),
                                Ok(_) => job
                                    .operations()
                                    .iter()
                                    .map(|_| (Outcome::Finished, None))
                                    .collect(),
                                Err(error) => job
                                    .operations()
                                    .iter()
                                    .map(|operation| ended_by(error, operation.backend()))
                                    .collect(),
                            };
                            let activity = self.active_activity_id.take();
                            self.wait_for_builds(&job, &ended, activity);
                            if let Some(id) = activity {
                                if let Some(store) = self.activity_store.clone() {
                                    let _ = store.finish(id, ended);
                                }
                                self.refresh_activity();
                            }
                        }
                        // A reviewed native plan can change between review and write.
                        // Stop the write, compute the new plan, and ask again.
                        if let Some(next) = repreview_changed_plan(&job, &result, &self.packages) {
                            self.queued = Some(next);
                        }
                        // Snapshot terminal view reports for instant
                        // switching back, unless a newer load already
                        // superseded this one (its guard in apply skips it).
                        let key = match &job {
                            Job::Load(view, query) | Job::RetrySource(view, query, _)
                                if !matches!(self.queued, Some(Job::Load(..))) =>
                            {
                                Some(cache_key(
                                    view,
                                    query,
                                    &self.source_filter.clone(),
                                    self.sudo,
                                ))
                            }
                            // Update all retried failed sources; the merged
                            // report is the current Updates section.
                            Job::RetryFailedUpdates(_) | Job::RefreshSources(_)
                                if !matches!(self.queued, Some(Job::Load(..))) =>
                            {
                                Some(cache_key(
                                    "Updates",
                                    "",
                                    &self.source_filter.clone(),
                                    self.sudo,
                                ))
                            }
                            _ => None,
                        };
                        let stashable = matches!(
                            result,
                            Ok(Payload::Packages(_))
                                | Ok(Payload::Sources(_))
                                | Ok(Payload::Cleanup(_))
                                | Ok(Payload::RetryPackages(..))
                                | Ok(Payload::RetryFailedUpdates(..))
                                | Ok(Payload::RetryCleanup(..))
                                | Ok(Payload::RetrySources(..))
                        );
                        self.apply(result);
                        if let Job::CheckUpdates { view_key, .. } = &job {
                            let visible = self.showing_updates(view_key);
                            if let Some(report) = checked {
                                if visible {
                                    // Returning to the same section during a check
                                    // postpones a read that this report satisfies.
                                    self.deferred_load = None;
                                    self.updates_view = true;
                                    self.apply(Ok(report));
                                    self.stash_current(view_key.clone());
                                } else {
                                    // The page the user picked owns the visible rows.
                                    // Stage this report like a completed preload.
                                    self.view_cache.entries.retain(|(key, _)| key != view_key);
                                    if self.window_open {
                                        self.prefetched
                                            .insert(view_key.clone(), (Instant::now(), report));
                                    }
                                }
                            } else if visible && cancel.requested() {
                                self.set_phase("cancelled");
                            }
                        }
                        if stashable {
                            if let Some(key) = key {
                                self.stash_current(key);
                            }
                        }
                        if matches!(job, Job::RetryFailedUpdates(_))
                            && self.queued.is_none()
                            && !cancel.requested()
                            && self.active_view == "Updates"
                        {
                            let operations = upgrade_plan(&self.packages);
                            if operations.is_empty() {
                                self.set_status(
                                    "No available updates after retrying source checks.",
                                );
                            } else {
                                let count = self
                                    .packages
                                    .iter()
                                    .filter(|package| package.update_ready())
                                    .count();
                                let rows = self.packages.clone();
                                self.queued = Some(Job::PlanUpgrade(operations, count, Some(rows)));
                            }
                        }
                    }
                    Reply::CleanupPartial(_)
                    | Reply::Progress(_)
                    | Reply::ProgressEvent(_)
                    | Reply::Output(_)
                    | Reply::FailureOutput(_)
                    | Reply::NeedsPassword(_)
                    | Reply::Asked(_)
                    | Reply::Answered(_)
                    | Reply::Matches(_)
                    | Reply::Rows(_)
                    | Reply::Inventory(..) => {}
                }
            }
            if joined.is_err() && !self.background {
                self.set_status("A background task failed. Try again.");
            } else if joined.is_err() {
                self.finish_background_error(&EngineError::InvalidResponse {
                    backend: "check".into(),
                    reason: "Backend worker failed".into(),
                });
            }
            // The quiet reload of the section on screen has landed.
            if !self.background && matches!(&job, Job::Load(view, _) if *view == self.active_view) {
                self.set_refreshing(false);
            }
            self.background = false;
            self.discard_revalidation = false;
            let queued = self.queued.take();
            // Set before the progress clears, so the frontend can read what
            // the batch changed when `writing` goes false.
            let batch = self
                .progress_state
                .take()
                .map_or_else(|| "{}".into(), |state| state.batch_result());
            self.set_batch_finished(batch);
            self.set_progress("{}");
            self.set_writing(false);
            let awaiting = self.awaiting_prefetch && !self.refreshing;
            self.set_busy(awaiting);
            if let Some(entry) = self.validated_confirmed.take() {
                self.queued = queued;
                self.start_confirmed(entry);
            } else if let Some(entry) = self.confirmed_queue.pop_front() {
                self.queued = queued;
                self.validate_confirmed(entry);
            } else if matches!(
                &queued,
                Some(
                    Job::PlanOperation(..)
                        | Job::PlanAdoption(..)
                        | Job::PlanAdoptAll(..)
                        | Job::PlanUpgrade(..)
                )
            ) {
                self.start(queued.expect("review job"));
            } else if let Some(job) = self.deferred_load.take() {
                self.start(job);
            } else if let Some(job) = queued {
                self.start(job);
            }
        } else if !self.background {
            for reply in replies {
                match reply {
                    Reply::Partial(report) => {
                        if !self.hold_partials {
                            self.apply(Ok(Payload::Packages(report)));
                        }
                    }
                    Reply::CleanupPartial(report) => {
                        self.apply(Ok(Payload::Cleanup(report)));
                    }
                    Reply::DetailsPreview(details) => {
                        self.details_preview = true;
                        self.apply(Ok(Payload::Details(details)));
                        self.details_preview = false;
                    }
                    Reply::Progress(message) => {
                        self.set_status(message);
                    }
                    Reply::ProgressEvent(event) => self.update_progress(&event),
                    Reply::Output(line) => self.follow_output(&line),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
