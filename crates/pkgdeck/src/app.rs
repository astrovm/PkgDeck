//! The window's state and everything it does that isn't drawing: talking
//! to the controller, choosing rows, starting changes, background checks
//! and notifications. It runs with or without a window: while PkgDeck sits
//! in the tray, `tick` keeps checking for updates.

use crate::{
    model::{self, *},
    platform::{Event, Platform},
    settings::{Settings, Store},
};
use pkgdeck_app::{
    controller::ffi::PackageController,
    qt::{QString, QUrl, UniquePtr},
};
use serde_json::Value;
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    pin::Pin,
    rc::Rc,
    time::{Duration, Instant},
};

/// Which properties changed since the last look.
type Changed = Rc<RefCell<HashSet<&'static str>>>;

/// Where a change's review shows: on the open app page, or in a dialog.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ReviewOn {
    #[default]
    Dialog,
    Page(String),
}

/// A short message at the bottom of the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Toast {
    pub text: String,
    pub tone: Tone,
    pub action: Option<ToastAction>,
    pub shown: Instant,
    pub lasts: Duration,
    /// Which notice it shows, so hiding it dismisses that notice.
    pub from_notice: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToastAction {
    Undo,
    Restart,
    /// Opens Activity, where the failure waits with its Retry.
    Details,
}

/// How the window asked to be launched.
#[derive(Clone, Debug, Default)]
pub struct Launch {
    pub background: bool,
    pub sudo: bool,
    pub from: Vec<String>,
    pub input: String,
    pub smoke_test: bool,
}

/// What a frame asks of the window around it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WindowRequest {
    #[default]
    None,
    Show,
    Hide,
    Quit,
}

/// Why [`App::wait_in_tray`] returned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrayExit {
    /// A second launch or the tray asked for the window.
    Show,
    /// The person quit. The settings are saved.
    Quit,
}

/// How long the tray stays idle after the window closed before starting
/// fresh, so files being written in the background are finished.
pub const SETTLE: Duration = Duration::from_secs(2);

/// The Dock badge for `count` updates: none at zero.
fn badge(count: u64) -> String {
    if count > 0 {
        count.to_string()
    } else {
        String::new()
    }
}

/// True when a check or change has just finished: what it used can go back.
fn went_idle(idle: bool, was_idle: bool) -> bool {
    idle && !was_idle
}

/// State kept across wakeups while the window is closed. Both the light
/// Linux startup path and the running GPUI event loop use the same rules.
pub struct Tray {
    idle_since: Option<Instant>,
    was_idle: bool,
    fresh_due: bool,
}

impl Tray {
    /// Only a real Linux session replaces the renderer with a lightweight
    /// tray process after closing. Smoke tests reopen the same process.
    pub(crate) fn after_close(smoke_test: bool) -> Self {
        Self::new(cfg!(target_os = "linux") && !smoke_test)
    }

    pub fn new(fresh_due: bool) -> Self {
        Self {
            idle_since: None,
            was_idle: true,
            fresh_due,
        }
    }
}

/// All the Updates controls use the same rows, check marks and release time.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct UpdateSummary {
    as_of: u64,
    next_release: Option<u64>,
    waiting: usize,
    kept_back: usize,
    pub total: usize,
    pub selected: usize,
    pub bytes: u64,
    pub key: u64,
}

impl UpdateSummary {
    // A release can become ready without any change to the rows.
    // A clock adjustment can also put it back on hold.
    fn valid_at(&self, now: u64) -> bool {
        now >= self.as_of && self.next_release.is_none_or(|until| now < until)
    }
}

/// Any edit to the check marks invalidates the summary, including replacing
/// one unchecked package with another without changing the count.
#[derive(Debug, Default)]
pub struct UncheckedUpdates {
    ids: HashSet<String>,
    summary: Cell<Option<UpdateSummary>>,
}

impl UncheckedUpdates {
    fn set_checked(&mut self, row: &Row, checked: bool, now: u64) {
        if row.kept_back() || row.waiting_until_at(now).is_some() {
            return;
        }
        if checked {
            self.remove(&row.identity());
        } else {
            self.insert(row.identity());
        }
    }
}

impl std::ops::Deref for UncheckedUpdates {
    type Target = HashSet<String>;

    fn deref(&self) -> &Self::Target {
        &self.ids
    }
}

impl std::ops::DerefMut for UncheckedUpdates {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.summary.set(None);
        &mut self.ids
    }
}

impl FromIterator<String> for UncheckedUpdates {
    fn from_iter<T: IntoIterator<Item = String>>(iter: T) -> Self {
        Self {
            ids: iter.into_iter().collect(),
            ..Self::default()
        }
    }
}

impl PartialEq<HashSet<String>> for UncheckedUpdates {
    fn eq(&self, other: &HashSet<String>) -> bool {
        &self.ids == other
    }
}

pub struct App {
    pub ctl: UniquePtr<PackageController>,
    changed: Changed,
    pub settings: Settings,
    store: Store,
    /// Wait for new releases, shared with `pkd`.
    pub release_wait: pkgdeck_core::release_wait::ReleaseWait,
    /// Why the last change to it couldn't be saved.
    pub release_wait_error: Option<String>,
    /// A change waiting for the slider to let go, so a drag saves and checks
    /// once.
    release_wait_changed: bool,
    pub platform: Platform,
    pub launch: Launch,

    // What the controller says.
    pub rows: Vec<Row>,
    /// Fallback when the report does not list failures. These index the
    /// controller's current rows, even while the window retains older rows.
    failure_rows: OnceCell<Vec<usize>>,
    pub details: Details,
    pub notice: Notice,
    pub progress: Progress,
    /// What the last batch changed, read when `writing` goes false.
    pub batch: model::BatchResult,
    /// Rows a batch just finished, shown as Done until the reload confirms.
    pub done_rows: HashSet<String>,
    pub catalog: Vec<Source>,
    pub report: ReportState,
    pub pending: Vec<String>,
    pub activity: Vec<Activity>,
    pub background: BackgroundState,
    pub confirmation: Option<Confirmation>,
    pub opened: Option<Details>,
    pub repositories: Repositories,
    pub busy: bool,
    pub writing: bool,
    pub reading: bool,
    pub refreshing: bool,
    /// The explicit refresh-and-check flow owns its final reload.
    pub checking_updates: bool,

    // What the window shows.
    pub page: Page,
    pub page_changed: Instant,
    pub query: String,
    /// The query the rows are for.
    pub result_query: String,
    pub search_due: Option<Instant>,
    pub filter: String,
    pub duplicates_only: bool,
    /// Sources turned on in Settings; empty is all of them.
    pub enabled: HashSet<String>,
    /// Sources a page shows, when the person narrowed it.
    pub page_sources: HashMap<Page, HashSet<String>>,
    pub sort: Option<(Column, bool)>,
    pub items: Vec<Item>,
    items_stale: bool,
    installed_order: OnceCell<ListOrder>,
    /// Rows parsed lately, by their text. Going back to a page sends the
    /// same text again, and parsing thousands of rows took a frame or more.
    parsed: Vec<(u64, Vec<Row>)>,
    /// Rows still shown while a reload of the same list runs.
    pub retained: Option<Vec<Row>>,
    /// The page `rows` were loaded for. Another page never keeps them.
    pub rows_page: Option<Page>,
    pub selected: Option<String>,
    /// Where the selection was last found in `items`.
    selected_hint: Cell<usize>,
    /// A filtered selection is still valid when its row comes back. Avoid
    /// serializing every visible package's identity again on each redraw.
    hidden_selection: OnceCell<String>,
    /// The Flatpak group of the selected row, to find its other copy if
    /// this one goes away.
    selected_group: Option<String>,
    /// The selected package's page is open beside the list.
    pub page_open: bool,
    pub cursor_moved: bool,
    pub unchecked: UncheckedUpdates,
    pub active_rows: HashSet<String>,
    pub flashes: HashMap<String, Instant>,
    /// Updates that failed last time or need the password.
    pub held: Vec<model::Held>,
    snapshot: HashMap<String, (Option<String>, Option<String>, String)>,
    quick_change: bool,
    auto_confirm: Option<String>,
    pub review_on: ReviewOn,
    pub review_on_page: bool,
    pub confirm_open: bool,
    pub opening: bool,
    pub toast: Option<Toast>,
    pub restart_toast: Option<Toast>,
    pub drawer_open: bool,
    /// The last change that failed, as Activity shows it.
    pub failure: model::Notice,
    /// A failure Activity holds that nobody looked at yet.
    pub failure_unseen: bool,
    /// The page an urgent notice came from; only that page shows it.
    pub notice_page: Page,
    /// Why a change failed on a row, keyed by `Row::identity()`.
    pub failed_rows: HashMap<String, String>,
    pub expanded: HashSet<u64>,
    pub scope_choices: HashMap<String, String>,
    pub details_loaded: Instant,
    pub launch_error: String,
    /// What an installed AppImage's page shows: file, launch settings,
    /// update source. Read when its page opens and after each save.
    pub app_file: AppFile,
    pub launch_settings: LaunchSettings,
    pub update_source: UpdateSource,
    app_info_for: Option<String>,
    hover_warm: Option<(usize, Instant)>,
    warmed: Option<usize>,
    read_started: Option<Instant>,
    post_write_reload: bool,
    close_pending: bool,
    pub force_quit: bool,
    /// Set while something is being dragged, such as a column divider:
    /// settings wait for the drop instead of being written every frame.
    pub dragging: bool,
    /// Set while a [`crate::ui::Window`] is up. A copy started in the
    /// background never had one, so a restart keeps it hidden.
    pub window_visible: bool,
    pub window_request: WindowRequest,
    /// Second launches hand their input here.
    pub listener: Option<crate::opening::Listener>,
    pub ui: crate::ui::State,
    next_check: Instant,
    restart_at: Option<Instant>,
    last_poll: Instant,
}

const POLL_BUSY: Duration = Duration::from_millis(40);
/// The longest the window sleeps with nothing due, so times like
/// "2 minutes ago" stay current.
const SLEEP: Duration = Duration::from_secs(15);
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(220);
const WARM_AFTER: Duration = Duration::from_millis(150);
pub const FLASH: Duration = Duration::from_secs(1);
const FIRST_CHECK: Duration = Duration::from_secs(30);
const CHECK_EVERY: Duration = Duration::from_secs(300);

impl App {
    /// An app around a controller: the real one, or a synthetic one in
    /// tests.
    pub fn with_controller(
        mut ctl: UniquePtr<PackageController>,
        settings: Settings,
        store: Store,
        platform: Platform,
        launch: Launch,
    ) -> Self {
        let changed: Changed = Rc::default();
        macro_rules! watch {
            ($($on:ident: $name:literal),* $(,)?) => {$(
                let flag = changed.clone();
                ctl.pin_mut().$on(move |_| { flag.borrow_mut().insert($name); }).release();
            )*};
        }
        watch!(
            on_rows_changed: "rows",
            on_details_changed: "details",
            on_notice_changed: "notice",
            on_failure_changed: "failure",
            on_failed_rows_changed: "failed_rows",
            on_progress_changed: "progress",
            on_batch_finished_changed: "batch_finished",
            on_repositories_changed: "repositories",
            on_source_catalog_changed: "source_catalog",
            on_report_state_changed: "report_state",
            on_pending_sources_changed: "pending_sources",
            on_activity_changed: "activity",
            on_background_state_changed: "background_state",
            on_notification_history_changed: "notification_history",
            on_system_approval_changed: "system_approval",
            on_auto_update_result_changed: "auto_update_result",
            on_held_updates_changed: "held_updates",
            on_self_update_changed: "self_update",
            on_confirmation_changed: "confirmation",
            on_confirmation_data_changed: "confirmation_data",
            on_opened_changed: "opened",
            on_busy_changed: "busy",
            on_writing_changed: "writing",
            on_reading_changed: "reading",
            on_refreshing_changed: "refreshing",
        );
        let enabled = if launch.from.is_empty() {
            csv(&settings.source_list)
        } else {
            launch.from.iter().cloned().collect()
        };
        let sort = Column::from_key(&settings.sort_column).map(|c| (c, settings.sort_ascending));
        let scope_choices =
            serde_json::from_str(&settings.flatpak_scope_choices).unwrap_or_default();
        let now = Instant::now();
        let release_wait = store
            .release_wait_path()
            .map(|path| pkgdeck_core::release_wait::ReleaseWait::load(&path))
            .unwrap_or_default();
        let mut app = Self {
            ctl,
            changed,
            settings,
            release_wait,
            release_wait_error: None,
            release_wait_changed: false,
            store,
            platform,
            launch,
            rows: vec![],
            failure_rows: OnceCell::new(),
            details: Details::default(),
            notice: Notice::default(),
            progress: Progress::default(),
            catalog: vec![],
            report: ReportState::default(),
            pending: vec![],
            activity: vec![],
            background: BackgroundState::default(),
            confirmation: None,
            opened: None,
            repositories: Repositories::default(),
            busy: false,
            writing: false,
            reading: false,
            refreshing: false,
            checking_updates: false,
            page: Page::Search,
            page_changed: now,
            query: String::new(),
            result_query: String::new(),
            search_due: None,
            filter: String::new(),
            duplicates_only: false,
            enabled,
            page_sources: HashMap::new(),
            sort,
            items: vec![],
            items_stale: true,
            installed_order: OnceCell::new(),
            parsed: vec![],
            retained: None,
            rows_page: None,
            selected: None,
            selected_hint: Default::default(),
            hidden_selection: OnceCell::new(),
            selected_group: None,
            page_open: false,
            cursor_moved: false,
            unchecked: UncheckedUpdates::default(),
            active_rows: HashSet::new(),
            done_rows: HashSet::new(),
            batch: model::BatchResult::default(),
            flashes: HashMap::new(),
            held: Vec::new(),
            snapshot: HashMap::new(),
            quick_change: false,
            auto_confirm: None,
            review_on: ReviewOn::Dialog,
            review_on_page: false,
            confirm_open: false,
            opening: false,
            toast: None,
            restart_toast: None,
            drawer_open: false,
            failure: model::Notice::default(),
            failure_unseen: false,
            notice_page: Page::Search,
            failed_rows: HashMap::new(),
            expanded: HashSet::new(),
            scope_choices,
            details_loaded: now,
            launch_error: String::new(),
            app_file: AppFile::default(),
            launch_settings: LaunchSettings::default(),
            update_source: UpdateSource::default(),
            app_info_for: None,
            hover_warm: None,
            warmed: None,
            read_started: None,
            post_write_reload: false,
            close_pending: false,
            force_quit: false,
            dragging: false,
            window_visible: false,
            window_request: WindowRequest::None,
            listener: None,
            ui: crate::ui::State::default(),
            next_check: now + FIRST_CHECK,
            restart_at: None,
            last_poll: now,
        };
        app.apply_settings();
        let saved = app.settings.last_background_state.clone();
        app.background = model::parse(&saved);
        app.ctl
            .pin_mut()
            .restore_system_approval(app.settings.system_approval.as_str().into());
        app.ctl
            .pin_mut()
            .restore_notification_history(app.settings.notification_history.as_str().into());
        app.ctl.pin_mut().check_sources();
        if !app.launch.input.is_empty() {
            let input = app.launch.input.clone();
            app.open_input(&input);
        }
        app
    }

    pub fn c(&mut self) -> Pin<&mut PackageController> {
        self.ctl.pin_mut()
    }

    /// Hands the settings that drive background work to the controller.
    pub fn apply_settings(&mut self) {
        let (interval, auto, removals) = (
            self.settings.check_interval,
            self.settings.auto_update,
            self.settings.allow_removals,
        );
        let (clean, cleaned_at) = (self.settings.auto_clean, self.settings.auto_cleaned_at);
        self.c().set_check_interval(interval);
        self.c().set_auto_update(auto);
        let manual = self.settings.manual_sources.clone();
        self.c().set_manual_sources(manual);
        self.apply_waits();
        self.c().set_allow_removals(removals);
        self.c().set_auto_clean(clean, cleaned_at);
        let worktrees = self.settings.auto_clean_worktrees;
        self.c().set_auto_clean_worktrees(worktrees);
        let system = self.settings.opened_flatpaks_for_system;
        self.c().set_opened_flatpaks_for_system(system);
        self.sync_cleanup_preferences();
    }

    /// Install an opened Flatpak file or link for the whole system or this
    /// user, and start the next one there too.
    pub fn choose_opened_flatpak_scope(&mut self, system: bool) {
        self.c().set_open_flatpak_scope(system);
        self.c().set_opened_flatpaks_for_system(system);
        self.settings.opened_flatpaks_for_system = system;
        self.save_settings();
        self.react();
    }

    /// What automatic updates and cleaning wait for, besides builds.
    pub fn apply_waits(&mut self) {
        let (battery, metered) = (
            self.settings.wait_for_charger,
            self.settings.wait_for_unmetered,
        );
        self.c().set_waits(battery, metered);
    }

    /// A new choice for Wait for new releases. The next tick that isn't in
    /// the middle of a drag applies it.
    pub fn set_release_wait(&mut self, wait: pkgdeck_core::release_wait::ReleaseWait) {
        self.release_wait = wait;
        self.release_wait_changed = true;
    }

    /// Write the policy shared with pkd. A final save must not start a check.
    fn save_release_wait(&mut self) {
        self.release_wait_changed = false;
        self.release_wait_error = self.store.release_wait_path().and_then(|path| {
            self.release_wait.save(&path).err().map(|error| {
                format!(
                    "Couldn't save this: {}",
                    pkgdeck_core::process::without_os_code(&error.to_string())
                )
            })
        });
    }

    pub(crate) fn save_on_exit(&mut self) {
        if self.release_wait_changed {
            self.save_release_wait();
        }
        self.save_settings();
    }

    pub fn save_settings(&mut self) {
        self.settings.sort_column = self
            .sort
            .map(|(c, _)| c.key().to_owned())
            .unwrap_or_default();
        self.settings.sort_ascending = self.sort.is_none_or(|(_, ascending)| ascending);
        self.settings.flatpak_scope_choices =
            serde_json::to_string(&self.scope_choices).unwrap_or_else(|_| "{}".into());
        self.store.save(&self.settings);
    }

    // -----------------------------------------------------------------------
    // Polling and reacting

    /// Does whatever is due: polls the controller, runs the search the
    /// person stopped typing, checks for updates in the background, and
    /// reacts to what changed. Returns how soon it wants to run again.
    pub fn tick(&mut self, now: Instant) -> Duration {
        for event in self.platform.events() {
            self.platform_event(event);
        }
        let polling = self.busy || *self.ctl.needs_poll();
        let since_poll = now.duration_since(self.last_poll);
        // While a change runs, its output comes line by line, so a poll
        // that comes too soon after the last waits its turn. Otherwise a
        // worker's reply shows the frame it wakes the window.
        let deferred = self.busy && since_poll < POLL_BUSY;
        if polling && !deferred && self.window_request != WindowRequest::Quit {
            self.last_poll = now;
            self.c().poll();
        }
        self.react();
        // Keep collecting the worker's final replies, without starting
        // another search, check, automatic confirmation or restart.
        if self.shutting_down() {
            return POLL_BUSY;
        }
        if self.search_due.is_some_and(|due| now >= due) {
            self.submit_search();
        }
        if let Some((raw, at)) = self.hover_warm {
            if now.duration_since(at) >= WARM_AFTER && self.retained.is_none() {
                self.hover_warm = None;
                if self.warmed != Some(raw) && raw < self.rows.len() {
                    self.warmed = Some(raw);
                    self.c().warm_details(raw as i32);
                }
            }
        }
        if self.settings.background_mode && now >= self.next_check {
            self.next_check = now + CHECK_EVERY;
            self.check_updates(false);
        }
        // Cleanup tasks that waited for a build run once it's over. The
        // controller tries at most once a minute.
        self.c().retry_waiting_cleans();
        if let Some(at) = self.restart_at {
            if now >= at {
                if self.writing {
                    self.restart_at = Some(now + Duration::from_secs(5));
                } else {
                    self.restart_at = None;
                    self.restart();
                }
            }
        }
        if let Some(text) = self.auto_confirm.take() {
            if self.confirmation_text() == text {
                self.c().confirm(true);
                self.react();
            }
        }
        self.flashes.retain(|_, at| now.duration_since(*at) < FLASH);
        self.expire_toasts(now);
        if !self.dragging {
            if self.release_wait_changed {
                self.save_release_wait();
                self.c().forget_update_list();
                self.check_updates(true);
                self.refresh_page();
            }
            self.save_settings();
        }
        // Workers wake the window when they reply, so it only has to come
        // back for a poll it put off and for its own timers.
        let mut wait = if deferred {
            POLL_BUSY - since_poll
        } else if self.busy || *self.ctl.needs_poll() {
            // In case a worker stops without a reply.
            Duration::from_secs(1)
        } else {
            SLEEP
        };
        let toasts = [&self.toast, &self.restart_toast];
        for toast in toasts.into_iter().flatten() {
            wait = wait.min((toast.shown + toast.lasts).saturating_duration_since(now));
        }
        if let Some(at) = self.restart_at {
            wait = wait.min(at.saturating_duration_since(now));
        }
        if let Some(due) = self.search_due {
            wait = wait.min(due.saturating_duration_since(now));
        }
        if self.hover_warm.is_some() {
            wait = wait.min(WARM_AFTER);
        }
        if self.settings.background_mode {
            wait.min(self.next_check.saturating_duration_since(now))
        } else {
            wait
        }
    }

    pub fn confirmation_text(&self) -> String {
        self.ctl.confirmation().to_string()
    }

    /// What a second launch sent: something to open, or "" to show the
    /// window.
    pub fn next_input(&mut self) -> Option<String> {
        self.listener.as_ref()?.inputs.try_recv().ok()
    }

    /// Opens what second launches sent; one that sent nothing only asks
    /// for the window. True when any launch asked for the window.
    pub fn take_inputs(&mut self) -> bool {
        let mut asked = false;
        while let Some(input) = self.next_input() {
            if self.shutting_down() {
                continue;
            }
            if !input.is_empty() {
                self.open_input(&input);
            }
            asked = true;
        }
        asked
    }

    pub fn handle(&mut self, event: Event) {
        self.platform_event(event);
    }

    fn platform_event(&mut self, event: Event) {
        // A queued Open or notification cannot undo an explicit Quit.
        if self.shutting_down() {
            return;
        }
        match event {
            Event::Open => self.window_request = WindowRequest::Show,
            Event::Toggle => {
                self.window_request = if self.window_visible {
                    WindowRequest::Hide
                } else {
                    WindowRequest::Show
                }
            }
            Event::Check => self.check_updates(true),
            Event::Quit => self.quit(),
            Event::NotificationClicked => {
                self.window_request = WindowRequest::Show;
                self.open_page(Page::Updates);
            }
            Event::Permission(_) => {}
        }
    }

    /// Reads what changed and does what each change calls for.
    pub fn react(&mut self) {
        loop {
            let changed: HashSet<&'static str> = std::mem::take(&mut *self.changed.borrow_mut());
            if changed.is_empty() {
                break;
            }
            self.react_to(&changed);
        }
        // A quiet read or background write can run without the busy
        // indicator. Keep close_pending set through the last reply so
        // finishing a write cannot trigger a reload.
        if self.close_pending
            && !self.busy
            && !self.writing
            && !self.reading
            && !self.ctl.approval_pending()
        {
            self.close_pending = false;
            self.window_request = WindowRequest::Quit;
        }
    }

    fn react_to(&mut self, changed: &HashSet<&'static str>) {
        let has = |name: &str| changed.contains(name);
        let was_busy = self.busy;
        let was_writing = self.writing;
        self.busy = *self.ctl.busy();
        self.writing = *self.ctl.writing();
        self.checking_updates |= self.ctl.checking_updates();
        self.reading = *self.ctl.reading();
        self.refreshing = *self.ctl.refreshing();
        if has("source_catalog") {
            self.catalog = model::parse(self.ctl.source_catalog().as_str());
            let hint = search_hint(
                &self.catalog,
                &self.enabled_sources(),
                &self.settings.search_hint,
            );
            self.settings.search_hint = hint;
            self.invalidate();
        }
        if has("report_state") {
            self.report = model::parse(self.ctl.report_state().as_str());
        }
        if has("pending_sources") {
            self.pending = model::parse(self.ctl.pending_sources().as_str());
        }
        // A worker may finish and a second one start in the same poll.
        // Keep the transition even when the final flags look unchanged.
        let previous_activity = self.progress.activity_id;
        if has("progress") {
            self.progress = model::parse(self.ctl.progress().as_str());
        }
        if has("busy")
            || has("reading")
            || has("writing")
            || previous_activity != self.progress.activity_id
        {
            self.ui.job_id = self.ui.job_id.wrapping_add(1);
        }
        if has("batch_finished") {
            self.batch = model::parse(self.ctl.batch_finished().as_str());
        }
        if has("activity") {
            let activity: Vec<model::Activity> = model::parse(self.ctl.activity().as_str());
            // Cancel also clears the queue. Protect work that arrived after the press.
            let queued = |entry: &&model::Activity| entry.state == "queued";
            if self
                .activity
                .iter()
                .filter(queued)
                .map(|entry| entry.id)
                .ne(activity.iter().filter(queued).map(|entry| entry.id))
            {
                self.ui.job_id = self.ui.job_id.wrapping_add(1);
            }
            self.activity = activity;
        }
        if has("repositories") {
            self.repositories = model::parse(self.ctl.repositories().as_str());
        }
        if has("rows") {
            let rows = self.parse_rows();
            let keep_old = rows.is_empty() && self.busy && self.retained.is_some();
            if !keep_old {
                let covered = self
                    .retained
                    .as_ref()
                    .is_none_or(|old| rows.len() >= old.len() || !self.busy);
                if covered {
                    self.retained = None;
                }
                self.rows = rows;
                self.rows_page = Some(self.page);
                if !self.writing {
                    self.flash_changed_rows();
                }
            }
            self.invalidate();
            self.restore_selection();
        }
        if has("details") {
            self.details = model::parse(self.ctl.details().as_str());
            self.details_loaded = Instant::now();
        }
        if has("opened") {
            let text = self.ctl.opened().to_string();
            self.opened = (!text.is_empty()).then(|| model::parse(&text));
            if self.opened.is_some() {
                self.opening = false;
                self.app_info_for = None;
            }
        }
        if has("notice") {
            self.notice = model::parse(self.ctl.notice().as_str());
            self.notice_page = self.page;
            self.show_notice();
        }
        if has("failure") {
            let failure: model::Notice = model::parse(self.ctl.failure().as_str());
            self.failure_unseen = !failure.is_empty() && !self.drawer_open;
            self.failure = failure;
        }
        if has("failed_rows") {
            let rows: Vec<model::FailedRow> = model::parse(self.ctl.failed_rows().as_str());
            self.failed_rows = rows
                .into_iter()
                .map(|row| (row.key(), row.reason))
                .collect();
        }
        // Every change of `busy` and `writing` is in `changed`, so their
        // last values tell what started or ended.
        if self.busy != was_busy {
            if self.busy {
                self.read_started = Some(Instant::now());
            } else {
                self.opening = self.opening && self.confirmation.is_some();
                // A finished read with nothing to show sends no rows, since they
                // were already empty, so nothing replaced the ones kept on screen.
                if self.retained.take().is_some()
                    && matches!(self.report.phase.as_str(), "complete" | "unsupported")
                {
                    self.rows = self.parse_rows();
                }
                self.invalidate();
                self.flash_changed_rows();
                self.restore_selection();
                self.done_rows.clear();
            }
        }
        if self.writing != was_writing {
            if self.writing {
                self.snapshot = self
                    .rows
                    .iter()
                    .filter(|row| row.is_package())
                    .map(|row| {
                        (
                            row.identity(),
                            (
                                row.installed.clone(),
                                row.candidate.clone(),
                                row.update.clone(),
                            ),
                        )
                    })
                    .collect();
                self.flashes.clear();
                self.done_rows.clear();
            } else {
                self.active_rows.clear();
                // The rows the batch finished stay Done until the reload
                // confirms them, which clears them when the job ends.
                self.done_rows = self
                    .batch
                    .finished
                    .iter()
                    .map(model::identity_of_row_value)
                    .collect();
                if self.page.lists() && !self.close_pending && !self.checking_updates {
                    // Updates only re-reads the sources the batch ran on.
                    let refresh = self.page == Page::Updates && !self.batch.sources.is_empty();
                    if refresh {
                        let sources = self.batch.sources.join(",");
                        self.c().refresh_sources(sources.into());
                    }
                    if !refresh || !*self.ctl.busy() {
                        self.post_write_reload = true;
                    }
                }
            }
        }
        if has("confirmation") || has("confirmation_data") {
            self.confirmation_changed(has("confirmation"));
        }
        if has("notification_history") {
            self.settings.notification_history = self.ctl.notification_history().to_string();
        }
        if has("system_approval") {
            self.settings.system_approval = self.ctl.system_approval().to_string();
        }
        if has("rows") || has("busy") || has("refreshing") {
            self.count_shown_updates();
        }
        if has("background_state") {
            self.background_changed();
        }
        if has("held_updates") {
            self.held = model::parse(self.ctl.held_updates().as_str());
        }
        if has("auto_update_result") {
            let result: AutoUpdateResult = model::parse(self.ctl.auto_update_result().as_str());
            if result.total > 0 && self.can_notify() {
                self.platform.notify("PkgDeck updates", &result.message());
            }
        }
        if has("self_update") {
            match self.ctl.self_update().as_str() {
                "automatic" => self.restart_at = Some(Instant::now() + Duration::from_secs(5)),
                "manual" => {
                    // Asking to restart already says it updated.
                    if self
                        .toast
                        .as_ref()
                        .is_some_and(|toast| toast.from_notice && toast.tone == Tone::Success)
                    {
                        self.toast = None;
                        self.c().dismiss_notice();
                    }
                    self.restart_toast = Some(Toast {
                        text: "Restart PkgDeck to use the new version.".into(),
                        tone: Tone::Success,
                        action: Some(ToastAction::Restart),
                        shown: Instant::now(),
                        lasts: Duration::from_secs(24 * 60 * 60),
                        from_notice: false,
                    })
                }
                _ => {}
            }
        }
        if self.post_write_reload && !self.busy && self.confirmation.is_none() {
            self.post_write_reload = false;
            self.reload(true, true);
        }
        if !self.busy {
            self.checking_updates = false;
        }
    }

    fn can_notify(&self) -> bool {
        self.settings.background_mode
            && self.platform.tray_available()
            && self.platform.notifications_available()
    }

    /// Only a complete Updates list can replace the saved count. Opening a
    /// cached section must not advance the background check schedule.
    fn count_shown_updates(&mut self) {
        if self.page != Page::Updates
            || self.busy
            || self.refreshing
            || !self.report.failures.is_empty()
            || self.retained.is_some()
            || self.page_sources.contains_key(&Page::Updates)
        {
            return;
        }
        let checked_at = match self.report.phase.as_str() {
            "complete" => model::now(),
            "cached" => {
                let read = self.report.checked_at.unwrap_or_default();
                if read <= self.background.last_check.unwrap_or_default() {
                    return;
                }
                read
            }
            _ => return,
        };
        let count = self
            .rows
            .iter()
            .filter(|row| row.has_update() && row.selectable_update())
            .count() as u64;
        if count == self.background.available && self.background.last_check.is_some() {
            return;
        }
        // What's waiting and why still holds: only the count and the time are new.
        let mut state: Value =
            serde_json::from_str(self.ctl.background_state().as_str()).unwrap_or_default();
        // A new run hasn't checked yet, so what it last saw is in the app.
        state["failures"] = self
            .background
            .failures
            .iter()
            .map(|f| serde_json::json!({"source": f.source, "kind": f.kind}))
            .collect();
        state["available"] = count.into();
        state["last_check"] = checked_at.into();
        state["notify"] = false.into();
        self.c().set_background_state(state.to_string().into());
    }

    fn background_changed(&mut self) {
        let text = self.ctl.background_state().to_string();
        if text == "{}" || text.is_empty() {
            return;
        }
        self.background = model::parse(&text);
        if let Some(last) = self.background.last_check {
            let failures: Vec<Value> = self
                .background
                .failures
                .iter()
                .map(|f| serde_json::json!({"source": f.source, "kind": f.kind}))
                .collect();
            self.settings.last_background_state = serde_json::json!({
                "last_check": last,
                "available": self.background.available,
                "failures": failures,
                "notify": false,
            })
            .to_string();
        }
        // Automatic cleaning just ran.
        if let Some(at) = self
            .background
            .cleaned_at
            .filter(|at| *at != self.settings.auto_cleaned_at)
        {
            self.settings.auto_cleaned_at = at;
            let message = self.background.cleaned.as_ref().and_then(|c| c.message());
            if let Some(message) = message.filter(|_| self.can_notify()) {
                self.platform.notify("PkgDeck cleanup", &message);
            }
        }
        let count = self.background.available;
        self.platform.set_badge(&badge(count));
        if self.background.notify && self.can_notify() {
            // Updates an automatic run leaves for you, or all of them.
            let count = self.background.manual.unwrap_or(count);
            let body = match count {
                1 => "1 update available".to_owned(),
                count => format!("{count} updates available"),
            };
            if self.settings.notify_updates {
                self.platform.notify("PkgDeck updates", &body);
            }
            self.c().acknowledge_notification();
        }
    }

    fn confirmation_changed(&mut self, text_changed: bool) {
        self.ui.confirmation_id = self.ui.confirmation_id.wrapping_add(1);
        let text = self.confirmation_text();
        if text.is_empty() {
            self.confirmation = None;
            self.review_on_page = false;
            self.confirm_open = false;
            return;
        }
        self.opening = false;
        let data: Confirmation = model::parse(self.ctl.confirmation_data().as_str());
        let quick = std::mem::take(&mut self.quick_change);
        self.confirmation = Some(data.clone());
        if !text_changed && (self.review_on_page || self.confirm_open) {
            return;
        }
        if quick && data.review == Some(false) {
            self.auto_confirm = Some(text);
            return;
        }
        let on_page = match &self.review_on {
            ReviewOn::Page(key) => self.page_key().as_ref() == Some(key),
            ReviewOn::Dialog => false,
        };
        if on_page && data.flatpak_scope.is_empty() {
            self.review_on_page = true;
        } else {
            self.confirm_open = true;
        }
    }

    pub fn confirm(&mut self, approved: bool) {
        let approved = approved && !self.shutting_down();
        if !approved {
            self.active_rows.clear();
        }
        self.review_on_page = false;
        self.confirm_open = false;
        self.c().confirm(approved);
        self.react();
    }

    fn show_notice(&mut self) {
        self.ui.notice_id = self.ui.notice_id.wrapping_add(1);
        self.ui.notice_output = false;
        if self.notice.is_empty() || !self.notice.is_toast() {
            if self.toast.as_ref().is_some_and(|t| t.from_notice) {
                self.toast = None;
            }
        } else {
            // A failure says so calmly, a little longer, and Details opens
            // Activity, which keeps it.
            let failed = self.notice.kind == "error";
            self.toast = Some(Toast {
                text: self.notice.title.clone(),
                tone: match self.notice.kind.as_str() {
                    "success" => Tone::Success,
                    "error" => Tone::Warning,
                    _ => Tone::Accent,
                },
                action: if failed {
                    Some(ToastAction::Details)
                } else {
                    self.notice.can_undo().then_some(ToastAction::Undo)
                },
                shown: Instant::now(),
                lasts: Duration::from_secs(if failed { 8 } else { 5 }),
                from_notice: true,
            });
        }
    }

    fn expire_toasts(&mut self, now: Instant) {
        if self
            .toast
            .as_ref()
            .is_some_and(|toast| now.duration_since(toast.shown) >= toast.lasts)
        {
            self.hide_toast();
        }
        if self
            .restart_toast
            .as_ref()
            .is_some_and(|toast| now.duration_since(toast.shown) >= toast.lasts)
        {
            self.restart_toast = None;
        }
    }

    /// Opens or closes Activity. Opening it shows any failure it holds.
    pub fn toggle_activity(&mut self) {
        self.drawer_open = !self.drawer_open;
        if self.drawer_open {
            self.failure_unseen = false;
            self.c().refresh_activity();
            self.react();
        }
    }

    /// Why the last change failed on this row, if it did.
    pub fn row_failure(&self, row: &Row) -> Option<&str> {
        if self.failed_rows.is_empty() {
            return None;
        }
        self.failed_rows.get(&row.identity()).map(String::as_str)
    }

    pub fn hide_toast(&mut self) {
        if let Some(toast) = self.toast.take() {
            if toast.from_notice && !self.notice.is_empty() {
                self.c().dismiss_notice();
                self.react();
            }
        }
    }

    pub fn toast_action(&mut self, action: ToastAction) {
        match action {
            ToastAction::Undo => {
                if self.confirmation.is_some() {
                    return;
                }
                let notice = self.notice.clone();
                self.hide_toast();
                let Some(target) = notice.target.as_ref() else {
                    return;
                };
                let identity = model::identity_of_row_value(target);
                if let Some(raw) = self.rows.iter().position(|row| row.identity() == identity) {
                    self.active_rows.insert(identity);
                    self.c()
                        .propose(notice.undo_action.as_str().into(), raw as i32);
                    self.react();
                }
            }
            ToastAction::Restart => {
                self.restart_toast = None;
                self.restart();
            }
            ToastAction::Details => {
                self.hide_toast();
                if !self.drawer_open {
                    self.toggle_activity();
                }
            }
        }
    }

    /// Once the window's first frame is up: offers the setup it may still
    /// need, and reads Activity so the drawer opens with it already there.
    pub fn window_shown(&mut self) {
        self.ask_about_setup();
        self.c().refresh_activity();
    }

    /// Opens the first-run dialog once: start at login, install updates
    /// and clean automatically, and updates without a password. All of them
    /// need background checks. Waits for the next start while a sticky
    /// toast shows, and skips it when everything is already on.
    pub fn ask_about_setup(&mut self) {
        let all_on = self.settings.auto_update
            && self.settings.auto_clean
            && !self.settings.system_approval.is_empty()
            && (self.settings.autostart || !self.platform.tray_available());
        if self.settings.setup_asked
            || !self.settings.background_mode
            || self.restart_toast.is_some()
            || all_on
        {
            return;
        }
        self.settings.setup_asked = true;
        self.ui.setup_open = true;
    }

    /// Whether to keep movement down: asked here, or by the desktop.
    pub fn reduce_motion(&self) -> bool {
        self.settings.reduce_motion || self.platform.reduce_motion()
    }

    pub fn restart(&mut self) {
        let hidden = !self.window_visible;
        let restarted = self.c().restart_app(hidden);
        self.restarted(restarted);
    }

    /// Once the new copy started, this one quits.
    fn restarted(&mut self, restarted: bool) {
        if restarted {
            self.force_quit = true;
            self.window_request = WindowRequest::Quit;
        }
    }

    fn flash_changed_rows(&mut self) {
        if self.snapshot.is_empty() {
            return;
        }
        let now = Instant::now();
        let changed: Vec<String> = self
            .rows
            .iter()
            .filter(|row| row.is_package())
            .filter(|row| {
                self.snapshot.get(&row.identity()).is_some_and(|before| {
                    *before
                        != (
                            row.installed.clone(),
                            row.candidate.clone(),
                            row.update.clone(),
                        )
                })
            })
            .map(Row::identity)
            .collect();
        for identity in changed {
            self.flashes.insert(identity, now);
        }
        if !self.busy {
            self.snapshot.clear();
        }
    }

    // -----------------------------------------------------------------------
    // Sources

    /// The sources turned on: the chosen ones, or all known ones.
    pub fn enabled_sources(&self) -> HashSet<String> {
        if self.enabled.is_empty() {
            all_sources(&self.catalog).into_iter().collect()
        } else {
            self.enabled.clone()
        }
    }

    /// Clean reads every source; its checkboxes choose what runs.
    pub fn enabled_cleanup_sources(&self) -> HashSet<String> {
        all_sources(&self.catalog).into_iter().collect()
    }
    pub fn sync_cleanup_preferences(&mut self) {
        let json = serde_json::to_string(&self.settings.cleanup).unwrap_or_default();
        self.c().set_cleanup_preferences(json.into());
    }
    pub fn row_checked(&self, row: &Row) -> bool {
        if row.batch_cleanable() {
            self.settings
                .cleanup
                .includes(&row.cleanup_id(), row.cleanup_opt_in)
        } else {
            // What's still waiting isn't updated with the others, so it's
            // never shown as selected.
            !row.kept_back() && row.waiting_until().is_none() && self.update_checked(row)
        }
    }

    /// The caller already checked the release wait and hold.
    fn update_checked(&self, row: &Row) -> bool {
        self.unchecked.is_empty() || !self.unchecked.contains(&row.identity())
    }

    pub fn set_row_checked(&mut self, row: &Row, checked: bool) {
        if row.batch_cleanable() {
            self.set_cleanup_checked(row.cleanup_id(), checked);
        } else {
            self.unchecked
                .set_checked(row, checked, pkgdeck_core::release_wait::now());
        }
    }

    fn set_cleanup_checked(&mut self, id: pkgdeck_core::package::CleanupId, checked: bool) {
        self.settings.cleanup.set_included(id, checked);
        self.sync_cleanup_preferences();
    }

    /// Whether Select all checks `row`. A cleanup that starts unchecked
    /// (one that may delete data, or sccache, see
    /// `CleanupPreferences::starts_unchecked`) is only ever checked on its own.
    pub fn select_all_checks(&self, row: &Row) -> bool {
        let waits = row.batch_cleanable()
            && pkgdeck_core::package::CleanupPreferences::starts_unchecked(
                &row.cleanup_id(),
                row.cleanup_opt_in,
            );
        !row.kept_back()
            && row.waiting_until().is_none()
            && (self.page != Page::Clean || row.batch_cleanable())
            && !(waits && !self.row_checked(row))
    }
    pub fn set_all_checked(&mut self, checked: bool) {
        let now = pkgdeck_core::release_wait::now();
        let rows = self.retained.as_deref().unwrap_or(&self.rows);
        // Only cleanup eligibility depends on the previous preferences.
        // Collect those keys before changing them. Updates can be set in place.
        let mut tasks = Vec::new();
        for row in self.items.iter().filter_map(|item| rows.get(item.raw)) {
            if row.batch_cleanable() {
                if !checked || self.select_all_checks(row) {
                    tasks.push(row.cleanup_id());
                }
            } else if self.page != Page::Clean {
                self.unchecked.set_checked(row, checked, now);
            }
        }
        for task in tasks {
            self.set_cleanup_checked(task, checked);
        }
    }

    /// The sources this page reads.
    pub fn effective_sources(&self, page: Page) -> HashSet<String> {
        let enabled = if page == Page::Clean {
            self.enabled_cleanup_sources()
        } else {
            self.enabled_sources()
        };
        match self.page_sources.get(&page) {
            Some(chosen) => chosen.intersection(&enabled).cloned().collect(),
            None => enabled,
        }
    }

    /// Whether a source should be queried when narrowing multi-source views.
    /// Once discovery has populated the catalog, uninstalled and wrong-OS
    /// sources are omitted so turning off one broken manager never floods the
    /// view with Unavailable errors from managers that aren't installed.
    fn queryable_in_catalog(&self, id: &str) -> bool {
        self.catalog.is_empty()
            || self
                .catalog
                .iter()
                .find(|entry| entry.source == id)
                .is_some_and(|entry| entry.available || entry.check_failed)
    }

    fn sources_csv(&self, page: Page) -> String {
        if (page == Page::Clean || self.enabled.is_empty())
            && !self.page_sources.contains_key(&page)
        {
            return String::new();
        }
        let explicit_page_filter = self.page_sources.contains_key(&page);
        let sources = self.effective_sources(page);
        let mut list: Vec<String> = all_sources(&self.catalog)
            .into_iter()
            .filter(|id| sources.contains(id))
            .filter(|id| {
                if page == Page::Clean {
                    self.usable(id, Page::Clean)
                } else if !explicit_page_filter {
                    self.queryable_in_catalog(id)
                } else {
                    true
                }
            })
            .collect();
        list.dedup();
        if list.is_empty() && (page == Page::Clean || !self.catalog.is_empty()) {
            pkgdeck_core::backends::NO_BACKENDS.into()
        } else {
            list.join(",")
        }
    }

    pub fn available(&self, id: &str) -> bool {
        catalog_entry(&self.catalog, id).available
    }

    /// Whether a source can take part in a page.
    pub fn usable(&self, id: &str, page: Page) -> bool {
        let entry = catalog_entry(&self.catalog, id);
        entry.available
            && page
                .capability()
                .is_none_or(|capability| entry.capabilities.iter().any(|c| c == capability))
    }

    pub fn set_source_enabled(&mut self, id: &str, on: bool) {
        let mut enabled = self.enabled_sources();
        if on {
            enabled.insert(id.to_owned());
        } else {
            enabled.remove(id);
        }
        let all: HashSet<String> = all_sources(&self.catalog).into_iter().collect();
        self.enabled = if enabled == all {
            HashSet::new()
        } else {
            enabled
        };
        let mut list: Vec<String> = all_sources(&self.catalog)
            .into_iter()
            .filter(|id| self.enabled.contains(id))
            .collect();
        list.dedup();
        self.settings.source_list = list.join(",");
        self.page_sources.retain(|page, _| *page == Page::Clean);
        self.settings.search_hint = search_hint(
            &self.catalog,
            &self.enabled_sources(),
            &self.settings.search_hint,
        );
        self.reload(false, false);
    }

    pub fn set_page_sources(&mut self, page: Page, sources: HashSet<String>) {
        let all: HashSet<String> = (if page == Page::Clean {
            self.enabled_cleanup_sources()
        } else {
            self.enabled_sources()
        })
        .into_iter()
        .filter(|id| self.usable(id, page))
        .collect();
        if sources == all || sources.is_empty() {
            self.page_sources.remove(&page);
        } else {
            self.page_sources.insert(page, sources);
        }
        self.reload(false, false);
        // Rows from sources just turned off leave at once instead of when
        // the reload ends.
        if page == self.page {
            let shown = self.effective_sources(page);
            if let Some(rows) = self.retained.as_mut().filter(|_| !shown.is_empty()) {
                rows.retain(|row| shown.contains(&row.source));
            }
        }
    }

    /// The header and Ctrl+R share one action. Updates fetches fresh indexes
    /// before listing; other pages only read their current contents again.
    pub fn refresh_page(&mut self) {
        if self.busy || self.confirmation.is_some() || !self.page.lists() {
            return;
        }
        if self.page != Page::Updates {
            self.reload(true, true);
            return;
        }
        let shown = self.effective_sources(Page::Updates);
        let sources: Vec<_> = all_sources(&self.catalog)
            .into_iter()
            .filter(|source| shown.contains(source))
            .collect();
        if sources.is_empty() {
            return;
        }
        if !self.rows.is_empty() {
            self.retained = Some(self.rows.clone());
        }
        self.checking_updates = true;
        self.c().check_for_updates(sources.join(",").into());
        self.react();
    }

    /// "Flatpak", "3 sources", or "All sources": what the filter shows.
    pub fn source_summary(&self, page: Page) -> String {
        match self.page_sources.get(&page) {
            Some(chosen) if chosen.len() == 1 => {
                source_name(chosen.iter().next().expect("one")).to_owned()
            }
            Some(chosen) => format!("{} sources", chosen.len()),
            None => "All sources".into(),
        }
    }

    pub fn check_updates(&mut self, force: bool) {
        let sources = if self.enabled.is_empty() {
            String::new()
        } else {
            let enabled = self.enabled_sources();
            all_sources(&self.catalog)
                .into_iter()
                .filter(|id| enabled.contains(id) && self.queryable_in_catalog(id))
                .collect::<Vec<_>>()
                .join(",")
        };
        let enabled = self.settings.background_mode;
        self.c()
            .check_updates(sources.into(), enabled, false, false, force);
        self.react();
    }

    // -----------------------------------------------------------------------
    // Pages and loading

    pub fn open_page(&mut self, page: Page) {
        if self.confirmation.is_some() {
            return;
        }
        self.drawer_open = false;
        // Going to a page leaves an opened file's page, as Back does.
        if self.opened.is_some() {
            self.close_page();
        }
        let changed = page != self.page;
        if changed {
            self.page = page;
            self.page_changed = Instant::now();
            self.retained = None;
            self.flashes.clear();
        }
        self.selected = None;
        self.page_open = false;
        self.unchecked.clear();
        self.search_due = None;
        // A focus asked for on the page being left must not land on this one,
        // for example once a list that was still loading draws.
        self.ui.focus_list = false;
        self.ui.focus_search = false;
        self.ui.focus_filter = false;
        match page {
            Page::Search if changed => self.reload(false, false),
            Page::Search | Page::Settings => {}
            _ => self.reload(false, false),
        }
        self.invalidate();
    }

    pub fn typed_query(&mut self) {
        if self.query.trim().is_empty() {
            self.submit_search();
        } else {
            self.search_due = Some(Instant::now() + SEARCH_DEBOUNCE);
        }
    }

    pub fn submit_search(&mut self) {
        self.search_due = None;
        if self.page != Page::Search {
            return;
        }
        self.sort = None;
        self.reload(false, false);
    }

    /// Reads the page's rows again. `force` skips the controller's cache;
    /// `keep_selection` keeps the open row selected.
    pub fn reload(&mut self, force: bool, keep_selection: bool) {
        let page = self.page;
        if !page.lists() || self.confirmation.is_some() {
            return;
        }
        let query = if page == Page::Search {
            self.query.trim().to_owned()
        } else {
            String::new()
        };
        // Only a reload of the list on screen keeps its rows meanwhile. A
        // search keeps them for any query, narrowed by what's typed.
        if !self.rows.is_empty() && self.rows_page == Some(page) {
            self.retained = Some(self.rows.clone());
        }
        if page == Page::Search && query.is_empty() {
            self.retained = None;
            self.result_query.clear();
            self.rows.clear();
            self.invalidate();
            self.c()
                .load("Search".into(), "".into(), "".into(), false, false);
            self.react();
            self.adopt_controller_rows(page);
            return;
        }
        self.result_query = query.clone();
        if !keep_selection {
            self.selected = None;
            self.page_open = false;
        }
        // Changing a source filter reloads this page. Keep the user's
        // exclusions, even for hidden rows. Navigation clears them in
        // open_page and a forced post-write reload starts a new batch.
        if force {
            self.unchecked.clear();
        }
        let sources = self.sources_csv(page);
        let sudo = self.launch.sudo;
        self.c().load(
            page.name().into(),
            query.into(),
            sources.into(),
            sudo,
            force,
        );
        self.react();
        self.adopt_controller_rows(page);
        if !self.busy {
            self.retained = None;
        }
        self.invalidate();
    }

    /// Takes the controller's rows as `page`'s when the ones held are
    /// another page's. Rows only arrive when they change, so a page whose
    /// rows read the same as the controller's last ones (both empty, say,
    /// while a refresh kept the old list on screen) would otherwise go on
    /// showing the page it left.
    fn adopt_controller_rows(&mut self, page: Page) {
        if self.rows_page == Some(page) {
            return;
        }
        self.rows = self.parse_rows();
        self.rows_page = Some(page);
        self.invalidate();
    }

    pub fn retry_source(&mut self, source: &str) {
        let query = if self.page == Page::Search {
            self.query.trim().to_owned()
        } else {
            String::new()
        };
        let page = self.page.name();
        self.c()
            .retry_source(page.into(), query.into(), source.into());
        self.react();
    }

    /// The rows on screen: the retained ones while a reload runs.
    pub fn shown_rows(&self) -> &[Row] {
        self.retained.as_deref().unwrap_or(&self.rows)
    }

    fn parse_rows(&mut self) -> Vec<Row> {
        const KEPT: usize = 4;
        let text = self.ctl.rows();
        let text = text.as_str();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(text, &mut hasher);
        let key = std::hash::Hasher::finish(&hasher);
        if let Some(at) = self.parsed.iter().position(|(seen, _)| *seen == key) {
            let entry = self.parsed.remove(at);
            let rows = entry.1.clone();
            self.parsed.push(entry);
            return rows;
        }
        let rows: Vec<Row> = model::parse(text);
        // Small lists are quick to parse; keep the big ones.
        if rows.len() >= 200 {
            if self.parsed.len() >= KEPT {
                self.parsed.remove(0);
            }
            self.parsed.push((key, rows.clone()));
        }
        rows
    }

    /// Rebuilds the visible rows when something they depend on changed.
    pub fn refresh_items(&mut self) {
        if !self.items_stale {
            return;
        }
        self.items_stale = false;
        let sources = Some(self.effective_sources(self.page));
        let narrowing = self.retained.is_some() && self.page == Page::Search;
        let rows = self.shown_rows();
        let options = ViewOptions {
            page: Some(self.page),
            query: if self.page == Page::Search {
                &self.result_query
            } else {
                ""
            },
            sources: sources.as_ref(),
            filter: &self.filter,
            duplicates_only: self.duplicates_only,
            sort: self.sort,
            scope_choices: Some(&self.scope_choices),
        };
        let mut items = if self.page == Page::Installed {
            self.installed_order
                .get_or_init(|| ListOrder::new(rows, &options))
                .filter(rows, &options)
        } else {
            visible(rows, &options)
        };
        if narrowing {
            let q = self.query.trim().to_lowercase();
            items.retain(|item| {
                let row = &rows[item.raw];
                format!("{} {} {}", row.name, row.display_name, row.summary)
                    .to_lowercase()
                    .contains(&q)
            });
        }
        self.items = items;
        // An old index may now belong to a different package. Only glide
        // between neighbours while the list order is unchanged.
        self.ui.last_selection = None;
        self.hidden_selection.take();
        self.unchecked.summary.set(None);
        // A filter can remove the reviewed item without a navigation event.
        // Cancel that proposal before its controls disappear.
        if self.review_on_page && self.opened.is_none() && self.selected_index().is_none() {
            self.deselect();
        }
    }

    /// Narrow the current list without repeating its source lookup and sort.
    pub fn set_filter(&mut self, text: &str) {
        self.filter.clear();
        self.filter.push_str(text);
        self.items_stale = true;
    }

    pub fn invalidate(&mut self) {
        self.items_stale = true;
        self.installed_order.take();
        self.failure_rows.take();
        self.unchecked.summary.set(None);
    }

    // -----------------------------------------------------------------------
    // Selection

    pub fn selected_item(&self) -> Option<&Item> {
        self.selected_index().map(|index| &self.items[index])
    }

    pub fn selected_row(&self) -> Option<&Row> {
        self.selected_item()
            .map(|item| &self.shown_rows()[item.raw])
    }

    /// Where the selected row is in the list. Each frame asks several
    /// times, so the last answer is checked first.
    pub fn selected_index(&self) -> Option<usize> {
        let identity = self.selected.as_ref()?;
        let rows = self.shown_rows();
        let is_selected = |index: usize| {
            self.items
                .get(index)
                .and_then(|item| rows.get(item.raw))
                .is_some_and(|row| row.has_identity(identity))
        };
        let last = self.selected_hint.get();
        if is_selected(last) {
            return Some(last);
        }
        if self.hidden_selection.get() == Some(identity) {
            return None;
        }
        // A filter can move the selection or hide it entirely. Decode the
        // package name once to narrow the search, then check the full key.
        // Cleanup keys are not package tuples, so compare them as before.
        let package = serde_json::from_str::<[Value; 6]>(identity).ok();
        let name = package.as_ref().and_then(|id| id[1].as_str());
        let Some(index) = self.items.iter().position(|item| {
            rows.get(item.raw)
                .is_some_and(|row| name.is_none_or(|n| row.name == n) && row.has_identity(identity))
        }) else {
            self.hidden_selection.get_or_init(|| identity.clone());
            return None;
        };
        self.selected_hint.set(index);
        Some(index)
    }

    /// The key of the open page: "opened", the open row's identity, or
    /// none.
    pub fn page_key(&self) -> Option<String> {
        if self.opened.is_some() {
            Some("opened".into())
        } else if self.page_open {
            self.selected.clone()
        } else {
            None
        }
    }

    /// Selects the visible row at `index`; `open` opens its page too.
    pub fn choose(&mut self, index: usize, open: bool) {
        if self.retained.is_some() {
            return;
        }
        let Some(item) = self.items.get(index) else {
            return;
        };
        let raw = item.raw;
        self.selected_hint.set(index);
        let identity = self.rows[raw].identity();
        let group = shown_flatpak_group(&self.rows, item);
        if let Some(group) = group.clone().filter(|_| !item.variants.is_empty()) {
            self.scope_choices.insert(group, identity.clone());
        }
        self.selected_group = group;
        if open {
            self.page_open = true;
        }
        self.cursor_moved = true;
        if self.selected.as_ref() != Some(&identity) {
            if self.review_on_page {
                self.confirm(false);
            }
            self.selected = Some(identity);
            self.launch_error.clear();
            self.c().select(raw as i32);
            self.react();
        }
    }

    pub fn deselect(&mut self) {
        if self.review_on_page {
            self.confirm(false);
        }
        self.selected = None;
        self.page_open = false;
    }

    pub fn close_page(&mut self) {
        if self.opened.is_some() {
            self.c().close_opened();
            self.react();
            self.opened = None;
        } else if self.selected_row().is_some_and(|row| !row.is_package()) {
            self.deselect();
        } else {
            self.page_open = false;
        }
        if self.review_on_page {
            self.confirm(false);
        }
    }

    pub fn hovered_row(&mut self, raw: Option<usize>) {
        match raw {
            Some(raw) if self.rows.get(raw).is_some_and(Row::is_package) => {
                if self.hover_warm.map(|(r, _)| r) != Some(raw) {
                    self.hover_warm = Some((raw, Instant::now()));
                }
            }
            _ => self.hover_warm = None,
        }
    }

    fn restore_selection(&mut self) {
        self.refresh_items();
        let Some(identity) = self.selected.clone() else {
            return;
        };
        let rows = self.shown_rows();
        let found = self
            .items
            .iter()
            .find(|item| rows[item.raw].identity() == identity);
        if let Some(item) = found {
            let raw = item.raw;
            if self.retained.is_none() && *self.ctl.details() == QString::from("{}") && !self.busy {
                self.c().select(raw as i32);
            }
            return;
        }
        // The other copy of a Flatpak whose chosen copy went away.
        if let Some(group) = self.selected_group.clone() {
            let rows = self.shown_rows();
            if let Some(index) = self
                .items
                .iter()
                .position(|item| shown_flatpak_group(rows, item).as_ref() == Some(&group))
            {
                let open = self.page_open;
                self.selected = None;
                self.choose(index, open);
                return;
            }
        }
        if self.page == Page::Search && self.rows.iter().any(|row| row.identity() == identity) {
            return;
        }
        if self.retained.is_none() && !self.busy {
            self.selected = None;
            self.page_open = false;
        }
    }

    /// The details that belong to the selected row, if they arrived.
    pub fn details_for_selection(&self) -> Option<&Details> {
        let selected = self.selected.as_ref()?;
        let package = self.details.package.as_ref()?;
        (package.identity() == *selected).then_some(&self.details)
    }

    /// Picks the System or User copy of a Flatpak shown as one row.
    pub fn choose_scope(&mut self, variant: usize) {
        if !self.can_act() || self.retained.is_some() {
            return;
        }
        let Some(item) = self.selected_item().cloned() else {
            return;
        };
        let Some(&raw) = item.variants.get(variant) else {
            return;
        };
        let identity = self.rows[raw].identity();
        if let Some(group) = shown_flatpak_group(&self.rows, &item) {
            self.scope_choices.insert(group, identity.clone());
        }
        self.invalidate();
        self.refresh_items();
        self.selected = Some(identity);
        self.c().select(raw as i32);
        self.react();
        self.save_settings();
    }

    // -----------------------------------------------------------------------
    // Changes

    pub fn can_act(&self) -> bool {
        !self.shutting_down()
            && self.confirmation.is_none()
            && !self.checking_updates
            && (!self.busy || self.writing || self.reading)
    }

    /// A file preview obscures the selection. A pending review owns its operation
    /// until the user answers it, even when the list remains visible.
    pub fn can_propose(&self) -> bool {
        !self.shutting_down()
            && self.opened.is_none()
            && self.confirmation.is_none()
            && self.retained.is_none()
    }

    fn review_here(&mut self, identity: &str) {
        self.review_on = match self.page_key() {
            Some(key) if self.opened.is_none() && key == identity => ReviewOn::Page(key),
            _ => ReviewOn::Dialog,
        };
    }

    /// The button on a row, Enter, or the page's main button.
    pub fn run_row_action(&mut self, index: usize) {
        let Some(item) = self.items.get(index).cloned() else {
            return;
        };
        // Items point into the rows on screen: while a reload runs, those
        // are the kept ones, and the controller's may be fewer.
        let row = self.shown_rows()[item.raw].clone();
        let identity = row.identity();
        let Some(action) = row_action(&row, self.page, &self.catalog) else {
            return;
        };
        if self.retained.is_some() || !self.can_act() {
            return;
        }
        self.review_here(&identity);
        self.active_rows.insert(identity);
        self.quick_change = true;
        self.c().propose(action.key().into(), item.raw as i32);
        self.react();
    }

    /// Manage applies to the package currently visible on its details page.
    pub fn run_adopt(&mut self) {
        if self.can_act()
            && self
                .selected_row()
                .is_some_and(|row| can_adopt(row, &self.catalog))
        {
            self.propose("adopt");
        }
    }

    pub fn run_page_action(&mut self) {
        if self.opened.is_some() {
            if self.can_act() {
                self.review_on = ReviewOn::Page("opened".into());
                self.quick_change = true;
                self.c().install_opened();
                self.react();
            }
            return;
        }
        if let Some(index) = self.selected_index() {
            self.run_row_action(index);
        }
    }

    /// A change by name for the selection or the whole page: shortcuts,
    /// Update all and Manage all.
    pub fn propose(&mut self, action: &str) {
        if !self.can_propose() || self.checking_updates {
            return;
        }
        let index = match action {
            "upgrade-all" => {
                self.review_on = ReviewOn::Dialog;
                let rows = &self.rows;
                self.active_rows = self.items.iter().map(|i| rows[i.raw].identity()).collect();
                -1
            }
            "adopt-all" => {
                self.review_on = ReviewOn::Dialog;
                let (rows, catalog) = (&self.rows, &self.catalog);
                self.active_rows = rows
                    .iter()
                    .filter(|row| row.source == "appimage" && can_adopt(row, catalog))
                    .map(Row::identity)
                    .collect();
                -1
            }
            _ => {
                let Some(item) = self.selected_item() else {
                    return;
                };
                let raw = item.raw;
                let row = &self.rows[raw];
                if !row.is_package() {
                    return;
                }
                let identity = row.identity();
                self.review_here(&identity);
                self.active_rows.insert(identity);
                raw as i32
            }
        };
        self.c().propose(action.into(), index);
        self.react();
    }

    pub(crate) fn update_summary(&self) -> UpdateSummary {
        self.updates_at(pkgdeck_core::release_wait::now())
    }

    fn updates_at(&self, now: u64) -> UpdateSummary {
        if let Some(summary) = self.unchecked.summary.get().filter(|s| s.valid_at(now)) {
            return summary;
        }
        let mut summary = UpdateSummary {
            as_of: now,
            ..UpdateSummary::default()
        };
        let mut target = DefaultHasher::new();
        Page::Updates.hash(&mut target);
        let rows = self.shown_rows();
        for row in self.items.iter().filter_map(|item| rows.get(item.raw)) {
            if let Some(until) = row.waiting_until_at(now) {
                summary.waiting += 1;
                summary.next_release = Some(summary.next_release.map_or(until, |at| at.min(until)));
            } else if row.kept_back() {
                summary.kept_back += 1;
            } else if row.is_package() {
                summary.total += 1;
                let checked = self.update_checked(row);
                row.package_identity().hash(&mut target);
                checked.hash(&mut target);
                if checked {
                    summary.selected += 1;
                    summary.bytes = summary.bytes.saturating_add(row.bytes.unwrap_or(0));
                }
            }
        }
        summary.key = target.finish();
        self.unchecked.summary.set(Some(summary));
        summary
    }

    pub(crate) fn updates_heading(&self) -> String {
        let summary = self.update_summary();
        model::updates_heading(self.items.len(), summary.waiting, summary.kept_back)
    }

    /// How many updates the Updates button would run: the checked ones,
    /// which never include what's still waiting.
    pub fn updates_to_run(&self) -> usize {
        self.update_summary().selected
    }

    /// Update all, or the checked ones.
    pub fn upgrade_updates(&mut self) {
        if !self.can_propose() || self.checking_updates {
            return;
        }
        let summary = self.update_summary();
        if summary.selected == 0 {
            return;
        }
        if summary.selected == summary.total {
            self.propose("upgrade-all");
            return;
        }
        self.review_on = ReviewOn::Dialog;
        let mut identities = Vec::with_capacity(summary.selected);
        self.active_rows.clear();
        for row in self.items.iter().map(|item| &self.rows[item.raw]) {
            if row.selectable_update_at(summary.as_of) {
                let identity = row.identity();
                if !self.unchecked.contains(&identity) {
                    self.active_rows.insert(identity);
                    identities.push(row.identity_value());
                }
            }
        }
        let json = Value::Array(identities).to_string();
        self.c().propose_checked(json.into());
        self.react();
    }

    /// Review precisely the checked cleanup tasks shown on this page.
    pub fn clean_selected(&mut self) {
        if !self.can_propose() {
            return;
        }
        let rows = self.shown_rows();
        let checked: Vec<&Row> = self
            .items
            .iter()
            .filter_map(|item| rows.get(item.raw))
            .filter(|row| row.batch_cleanable() && self.row_checked(row))
            .collect();
        if checked.is_empty() {
            return;
        }
        let ids: Vec<_> = checked.iter().map(|row| row.cleanup_id()).collect();
        let active = checked.iter().map(|row| row.identity()).collect();
        let json = serde_json::to_string(&ids).unwrap_or_default();
        self.review_on = ReviewOn::Dialog;
        self.active_rows = active;
        self.c().propose_clean_checked(json.into());
        self.react();
    }

    pub fn cancel(&mut self) {
        self.c().cancel();
        self.react();
        self.opening = false;
    }

    pub fn open_input(&mut self, input: &str) {
        self.opening = true;
        self.c().open_input(input.into());
        self.react();
        if !self.busy && self.confirmation.is_none() {
            self.opening = false;
        }
    }

    pub fn open_file(&mut self, path: &std::path::Path) {
        let url = QUrl::from_local_file(&path.to_string_lossy().as_ref().into());
        if let Some(path) = url.to_local_file() {
            let input = path.to_string();
            self.open_input(&input);
        }
    }

    pub fn change_repository(&mut self, change: Value) {
        self.c().change_repository(change.to_string().into());
        self.react();
    }

    /// Reads an installed AppImage's file, launch settings and update source
    /// for the open page, once per row and again after a save.
    pub fn app_info(&mut self, raw: usize, identity: &str) {
        if self.app_info_for.as_deref() == Some(identity) {
            return;
        }
        self.app_info_for = Some(identity.to_owned());
        let index = raw as i32;
        self.app_file = model::parse(self.c().app_file(index).as_str());
        self.launch_settings = model::parse(self.c().app_launch_settings(index).as_str());
        self.update_source = model::parse(self.c().app_update_source(index).as_str());
    }

    pub fn reread_app_info(&mut self) {
        self.app_info_for = None;
    }

    // -----------------------------------------------------------------------
    // The window

    /// The window was asked to close: hide to the tray, wait for a running
    /// job, or quit. True when it may close now.
    pub fn close_requested(&mut self) -> bool {
        if self.stays_in_tray() {
            self.window_request = WindowRequest::Hide;
            return true;
        }
        self.begin_shutdown();
        !self.close_pending
    }

    /// Whether a closed window leaves PkgDeck running in the tray.
    pub fn stays_in_tray(&self) -> bool {
        !self.force_quit && self.settings.background_mode && self.platform.tray_available()
    }

    /// Runs the tray while the window is closed: keeps checking, opens what
    /// a second launch hands over, and answers the tray menu, until
    /// something asks for the window or the person quits. When `fresh_due`,
    /// PkgDeck starts fresh with `start_fresh` once it was idle for
    /// [`SETTLE`]. `start_fresh` returns only if that failed.
    pub fn wait_in_tray(
        &mut self,
        fresh_due: bool,
        mut start_fresh: impl FnMut(&mut App) -> std::io::Error,
    ) -> TrayExit {
        let mut tray = Tray::new(fresh_due);
        loop {
            let wait = match self.tray_step(&mut tray, &mut start_fresh) {
                Ok(wait) => wait,
                Err(exit) => return exit,
            };
            for event in self.platform.wait(wait) {
                self.handle(event);
            }
        }
    }

    /// Advances the tray without blocking the platform's event loop.
    pub fn tray_step(
        &mut self,
        tray: &mut Tray,
        mut start_fresh: impl FnMut(&mut App) -> std::io::Error,
    ) -> Result<Duration, TrayExit> {
        let now = Instant::now();
        let wait = self.tick(now).min(Duration::from_millis(500));
        let mut show = self.take_inputs();
        if self.close_pending {
            return Ok(wait);
        }
        match std::mem::take(&mut self.window_request) {
            WindowRequest::Show => show = true,
            WindowRequest::Quit => {
                self.save_settings();
                return Err(TrayExit::Quit);
            }
            WindowRequest::None | WindowRequest::Hide => {}
        }
        self.sync_tray();
        let idle = self.idle();
        if went_idle(idle, tray.was_idle) {
            crate::memory::release();
        }
        tray.was_idle = idle;
        if show {
            return Err(TrayExit::Show);
        }
        tray.idle_since = if idle {
            tray.idle_since.or(Some(now))
        } else {
            None
        };
        if tray.fresh_due && tray.idle_since.is_some_and(|at| now - at >= SETTLE) {
            self.save_settings();
            let error = start_fresh(self);
            eprintln!("pkgdeck: cannot start fresh in the tray: {error}");
            tray.fresh_due = false;
        }
        Ok(wait)
    }

    pub fn quit(&mut self) {
        self.force_quit = true;
        self.begin_shutdown();
    }

    pub(crate) fn shutting_down(&self) -> bool {
        self.force_quit || self.close_pending || self.window_request == WindowRequest::Quit
    }

    fn begin_shutdown(&mut self) {
        self.window_request = WindowRequest::None;
        self.close_pending = true;
        self.post_write_reload = false;
        // Freeze the queue before the next poll can start another job.
        self.c().shutdown();
        self.react();
        self.opening = false;
        self.save_on_exit();
    }

    /// Nothing running, queued, or waiting for an answer.
    pub fn idle(&self) -> bool {
        !self.busy
            && !*self.ctl.needs_poll()
            && self.confirmation.is_none()
            && self.ctl.confirmation().is_empty()
            && self.restart_at.is_none()
            && self.search_due.is_none()
    }

    /// The tray icon follows background checks.
    pub fn sync_tray(&mut self) {
        use crate::settings::TrayIcon;
        let visible = self.settings.background_mode
            && match self.settings.tray_icon {
                TrayIcon::Always => true,
                TrayIcon::Updates => self.background.available > 0,
                TrayIcon::Never => false,
            };
        self.sync_icon();
        self.platform.set_tray(visible);
    }

    /// The Dock and tray icons follow the accent.
    pub fn sync_icon(&mut self) {
        let custom = crate::ui::theme::parse_hex(&self.settings.custom_accent);
        let hue = crate::ui::theme::logo_tint(self.settings.accent, custom);
        self.platform.set_icon(hue);
    }

    /// The sources a read still waits for, as the "Waiting for …" line
    /// names them: none until it has run for a moment, and none that
    /// can't answer here.
    pub fn waiting_for(&self) -> Vec<String> {
        let shown = self.busy
            && !self.writing
            && self
                .read_started
                .is_some_and(|at| at.elapsed() >= Duration::from_millis(800));
        if !shown {
            return Vec::new();
        }
        self.pending
            .iter()
            .filter(|id| {
                let kind = model::catalog_entry(&self.catalog, id).availability_kind;
                kind != "unavailable" && kind != "platform"
            })
            .map(|id| model::source_name(id).to_owned())
            .collect()
    }

    /// Read failures for this page, as the list and banners show them.
    pub fn read_failures(&self) -> Vec<Failure> {
        let sources = self.effective_sources(self.page);
        let mut failures: Vec<Failure> = if self.report.failures.is_empty() {
            self.failure_rows
                .get_or_init(|| {
                    self.rows
                        .iter()
                        .enumerate()
                        .filter(|(_, row)| {
                            row.kind == "failure" && row.failure_kind != "unsupported"
                        })
                        .map(|(raw, _)| raw)
                        .collect()
                })
                .iter()
                .filter_map(|&raw| self.rows.get(raw))
                .map(|row| Failure {
                    source: row.source.clone(),
                    kind: row.failure_kind.clone(),
                    detail: Some(row.summary.clone()),
                    ..Default::default()
                })
                .collect()
        } else {
            self.report.failures.clone()
        };
        failures.retain(|f| f.kind != "cancelled" && sources.contains(&f.source));
        // One entry per source: a source can fail more than once (one
        // Flatpak remote after another), and each reason is kept.
        let mut merged: Vec<Failure> = Vec::new();
        for failure in failures {
            let Some(entry) = merged.iter_mut().find(|m| m.source == failure.source) else {
                merged.push(failure);
                continue;
            };
            match (&mut entry.detail, failure.detail.filter(|d| !d.is_empty())) {
                (Some(known), Some(detail)) if !known.lines().any(|line| line == detail) => {
                    known.push('\n');
                    known.push_str(&detail);
                }
                (known @ None, detail) => *known = detail,
                _ => {}
            }
            if entry.hint.is_none() {
                entry.hint = failure.hint;
            }
            if entry.command.is_none() {
                entry.command = failure.command;
            }
            if entry.output.is_none() {
                entry.output = failure.output;
            }
        }
        merged
    }

    pub fn failure_reason(&self, source: &str) -> String {
        self.rows
            .iter()
            .find(|row| row.kind == "failure" && row.source == source && !row.summary.is_empty())
            .map(|row| row.summary.clone())
            .or_else(|| {
                self.report
                    .failures
                    .iter()
                    .find(|f| f.source == source)
                    .and_then(|f| f.detail.clone())
            })
            .unwrap_or_else(|| "This source could not be checked.".into())
    }

    /// Whether `source` is on and another source that is here stays on.
    pub fn can_turn_off(&self, source: &str) -> bool {
        let enabled = self.enabled_sources();
        enabled.contains(source)
            && enabled
                .iter()
                .any(|other| other != source && self.available(other))
    }

    pub fn queued_count(&self) -> usize {
        self.activity.iter().filter(|a| a.state == "queued").count()
    }
}

fn csv(text: &str) -> HashSet<String> {
    text.split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect()
}

/// An app around an empty synthetic controller, for tests of what it
/// shows. Its menu bar icon stays off: macOS makes one only for a running
/// NSApplication, which tests don't have.
#[cfg(test)]
pub fn test_app(launch: Launch) -> App {
    let (store, mut settings) = Store::open(None, None);
    settings.tray_icon = crate::settings::TrayIcon::Never;
    App::with_controller(
        pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
            Ok(pkgdeck_core::engine::Engine::default())
        }),
        settings,
        store,
        Platform::start(|| {}),
        launch,
    )
}

#[cfg(test)]
#[path = "app_tests.rs"]
mod tests;
