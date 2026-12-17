//! What the controller's properties say, read into plain Rust, and the
//! rules that turn them into what the window shows: which rows, in what
//! order, with what words. Nothing here draws, so all of it is tested
//! directly.

use pkgdeck_core::backends;
use pkgdeck_core::package::{is_rebuild, known_version, FLATPAK_NEW_REMOTE};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// The sections of the window.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Page {
    Search,
    Installed,
    Updates,
    Clean,
    Settings,
}
impl Page {
    pub const ALL: [Page; 5] = [
        Page::Search,
        Page::Installed,
        Page::Updates,
        Page::Clean,
        Page::Settings,
    ];
    /// The name the controller and the sidebar use.
    pub fn name(self) -> &'static str {
        match self {
            Page::Search => "Search",
            Page::Installed => "Installed",
            Page::Updates => "Updates",
            Page::Clean => "Clean",
            Page::Settings => "Settings",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Page::Search => "search",
            Page::Installed => "installed",
            Page::Updates => "updates",
            Page::Clean => "remove",
            Page::Settings => "settings",
        }
    }
    /// Whether this page shows a list of rows.
    pub fn lists(self) -> bool {
        self != Page::Settings
    }
    /// What a source must be able to do to take part in this page.
    pub fn capability(self) -> Option<&'static str> {
        match self {
            Page::Search => Some("search"),
            Page::Installed => Some("installed"),
            Page::Updates => Some("upgrade"),
            Page::Clean => Some("clean"),
            _ => None,
        }
    }
    /// Pages with a source filter.
    pub fn filters_sources(self) -> bool {
        self.capability().is_some()
    }
}

/// One row of the controller's `rows`: a package, a source, a cleanup task
/// or a source that failed.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Row {
    pub kind: String,
    pub name: String,
    pub display_name: String,
    pub source: String,
    pub architecture: String,
    pub remote: Option<String>,
    pub reference: Option<String>,
    pub scope: Value,
    pub scope_label: String,
    pub summary: String,
    /// Installed version; `Some("")` still means installed.
    pub installed: Option<String>,
    pub candidate: Option<String>,
    pub update: String,
    pub icon: Option<String>,
    pub same_app_from: Vec<String>,
    pub same_app_group: Option<String>,
    pub adopt_with: Option<String>,
    /// When a release too new to install yet stops waiting, in seconds
    /// since 1970.
    pub waiting_until: Option<u64>,
    pub failure_kind: String,
    pub cleanup_key: String,
    pub cleanup_kind: String,
    /// Whether the task waits to be checked the first time it shows up.
    pub cleanup_opt_in: bool,
    pub preview: String,
    /// About how much disk space a cleanup task frees, when it can tell.
    pub bytes: Option<u64>,
    pub available: Option<bool>,
    pub availability_kind: String,
    pub check_failed: bool,
    pub capabilities: Vec<String>,
    #[serde(skip)]
    search: SearchText,
    #[serde(skip)]
    cached_identity: CachedIdentity,
}

/// A row's searchable text, lowercased the first time a filter needs it so
/// each keystroke doesn't build it again for every row.
#[derive(Clone, Debug, Default)]
struct SearchText(std::sync::OnceLock<String>);

/// A cache, not part of what a row is.
impl PartialEq for SearchText {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Cached `Row::identity()` keyed by a fast hash of the identity fields so
/// repeated frame-time lookups skip JSON serialization while in-place field
/// edits still recompute automatically.
#[derive(Debug, Default)]
struct CachedIdentity(std::sync::Mutex<Option<(u64, String)>>);

impl Clone for CachedIdentity {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for CachedIdentity {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Row {
    pub fn is_package(&self) -> bool {
        self.kind == "package"
    }
    pub fn is_installed(&self) -> bool {
        self.installed.is_some()
    }
    pub fn has_update(&self) -> bool {
        self.update == "available"
    }
    pub fn kept_back(&self) -> bool {
        self.update == "kept_back"
    }
    pub fn selectable_update(&self) -> bool {
        self.selectable_update_at(pkgdeck_core::release_wait::now())
    }
    pub(crate) fn selectable_update_at(&self, now: u64) -> bool {
        self.is_package() && !self.kept_back() && self.waiting_until_at(now).is_none()
    }
    /// When this update stops waiting, if it's still too new.
    pub fn waiting_until(&self) -> Option<u64> {
        self.waiting_until_at(pkgdeck_core::release_wait::now())
    }

    pub(crate) fn waiting_until_at(&self, now: u64) -> Option<u64> {
        self.waiting_until
            .filter(|until| self.has_update() && *until > now)
    }
    /// The name people know it by.
    pub fn title(&self) -> &str {
        if self.display_name.trim().is_empty() {
            &self.name
        } else {
            &self.display_name
        }
    }
    /// Cleanup tasks, which the checked ones clean together.
    pub fn batch_cleanable(&self) -> bool {
        self.kind == "cleanup"
    }
    pub(crate) fn cleanup_id(&self) -> pkgdeck_core::package::CleanupId {
        pkgdeck_core::package::CleanupId {
            backend: self.source.clone(),
            key: self.cleanup_key.clone(),
        }
    }
    /// Cleanup titles can repeat across projects. Use the controller's task
    /// key for selection, progress, review and failed changes alike.
    pub fn identity(&self) -> String {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        let cleanup = self.batch_cleanable() && !self.cleanup_key.is_empty();
        cleanup.hash(&mut hasher);
        if cleanup {
            self.source.hash(&mut hasher);
            self.cleanup_key.hash(&mut hasher);
        } else {
            self.package_identity().hash(&mut hasher);
        }
        let key = hasher.finish();
        let mut guard = self.cached_identity.0.lock().expect("identity cache");
        if let Some((cached_key, cached)) = guard.as_ref() {
            if *cached_key == key {
                return cached.clone();
            }
        }
        let value = if cleanup {
            cleanup_row_key(&self.source, &self.cleanup_key)
        } else {
            serde_json::to_string(&self.package_identity()).unwrap_or_default()
        };
        *guard = Some((key, value.clone()));
        value
    }
    /// Compare against `other` without cloning the cached identity string.
    pub fn has_identity(&self, other: &str) -> bool {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        let cleanup = self.batch_cleanable() && !self.cleanup_key.is_empty();
        cleanup.hash(&mut hasher);
        if cleanup {
            self.source.hash(&mut hasher);
            self.cleanup_key.hash(&mut hasher);
        } else {
            self.package_identity().hash(&mut hasher);
        }
        let key = hasher.finish();
        let mut guard = self.cached_identity.0.lock().expect("identity cache");
        if let Some((cached_key, cached)) = guard.as_ref() {
            if *cached_key == key {
                return cached == other;
            }
        }
        let value = if cleanup {
            cleanup_row_key(&self.source, &self.cleanup_key)
        } else {
            serde_json::to_string(&self.package_identity()).unwrap_or_default()
        };
        let matches = value == other;
        *guard = Some((key, value));
        matches
    }
    /// Batch controls hash the same fields as `identity` without building
    /// a JSON string for every package.
    pub(crate) fn package_identity(&self) -> impl serde::Serialize + std::hash::Hash + '_ {
        fn text(text: &Option<String>) -> Option<&str> {
            text.as_deref().filter(|text| !text.is_empty())
        }
        (
            &self.source,
            &self.name,
            &self.architecture,
            text(&self.remote),
            &self.scope,
            text(&self.reference),
        )
    }
    pub fn identity_value(&self) -> Value {
        json!([
            self.source,
            self.name,
            self.architecture,
            self.remote,
            self.scope,
            self.reference
        ])
    }
    /// A row that only a search found, with no version either way.
    pub fn fabricated(&self) -> bool {
        self.is_package() && self.installed.is_none() && self.candidate.is_none()
    }
    pub fn is_flatpak_system(&self) -> bool {
        self.scope == "system"
    }
}

/// The identity of an id-shaped object (a notice's `target`, a progress
/// row), which carries the same fields as a row.
pub fn identity_of_row_value(value: &Value) -> String {
    if let Some(key) = value
        .get("cleanup_key")
        .and_then(Value::as_str)
        .filter(|key| !key.is_empty())
    {
        return cleanup_row_key(
            value
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            key,
        );
    }
    let field = |key: &str| value.get(key).cloned().unwrap_or(Value::Null);
    let text = |key: &str| match field(key) {
        // identity_of normalizes the two optional strings, including
        // literal empty strings from older clients.
        Value::String(text) => Value::String(text),
        _ => Value::Null,
    };
    identity_of(&json!([
        field("source"),
        field("name"),
        field("architecture"),
        text("remote"),
        field("scope"),
        text("reference")
    ]))
}

fn identity_of(value: &Value) -> String {
    // Empty remotes and references count as none, as they do in the QML.
    let mut value = value.clone();
    for index in [3, 5] {
        if value.get(index).and_then(Value::as_str) == Some("") {
            value[index] = Value::Null;
        }
    }
    value.to_string()
}

/// An update the Updates page marks: one that failed last time, which
/// Update all skips, or a cask that needs the password.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Held {
    pub reason: String,
    pub source: String,
    pub name: String,
    /// The exact package; casks are known by name alone.
    pub identity: Option<Value>,
}

impl Held {
    pub fn matches(&self, row: &Row) -> bool {
        row.source == self.source
            && row.name == self.name
            && self
                .identity
                .as_ref()
                .is_none_or(|identity| *identity == row.identity_value())
    }
    pub fn needs_password(&self) -> bool {
        self.reason == "password"
    }
    pub fn icon(&self) -> &'static str {
        if self.needs_password() {
            "lock"
        } else {
            "warning"
        }
    }
    pub fn tip(&self) -> &'static str {
        if self.needs_password() {
            "Needs your password. Automatic updates skip it."
        } else {
            "Failed last time. Skipped until a newer version."
        }
    }
}

/// Parse a JSON property, or the default when it's empty or broken. A
/// field that is `null` reads as missing, so it takes its default.
pub fn parse<T: for<'de> Deserialize<'de> + Default>(text: &str) -> T {
    fn without_nulls(value: &mut Value) {
        match value {
            Value::Object(map) => {
                map.retain(|_, field| !field.is_null());
                map.values_mut().for_each(without_nulls);
            }
            Value::Array(items) => items.iter_mut().for_each(without_nulls),
            _ => {}
        }
    }
    // Straight to the type first: going through a `Value` tree took a frame
    // or more for thousands of rows. Only text with a `null` where a field
    // can't take one needs the slow way, and it reads the same either way.
    if let Ok(parsed) = serde_json::from_str::<T>(text) {
        return parsed;
    }
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        return T::default();
    };
    without_nulls(&mut value);
    serde_json::from_value(value).unwrap_or_default()
}

/// A source as `source_catalog` describes it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Source {
    pub source: String,
    pub name: String,
    pub summary: String,
    pub available: bool,
    pub availability_kind: String,
    pub check_failed: bool,
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Failure {
    pub source: String,
    pub kind: String,
    pub detail: Option<String>,
    /// Concrete guidance for resolving the problem.
    pub hint: Option<String>,
    /// Optional terminal command that fixes the configuration.
    pub command: Option<String>,
    /// Truncated raw stdout/stderr from the failing command.
    pub output: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ReportState {
    pub phase: String,
    pub failures: Vec<Failure>,
    pub successful_sources: Vec<String>,
    pub last_success: HashMap<String, i64>,
    pub checked_at: Option<i64>,
    pub matches: Option<u64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Screenshot {
    pub url: String,
    pub caption: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Cleanup {
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub preview: String,
}

/// An installed app's own folder of settings and files.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppData {
    pub folder: String,
    /// The folder with the home folder written as `~`.
    pub shown: String,
    pub size: String,
}

/// `details`, and the `opened` page, which has the same fields.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Details {
    pub package: Option<Row>,
    pub description: String,
    pub homepage: String,
    pub publisher: String,
    pub license: String,
    pub dependencies: Vec<String>,
    pub screenshots: Option<Vec<Screenshot>>,
    pub more: bool,
    pub location: String,
    pub action: String,
    /// An opened Flatpak app that's installed, so it can start.
    pub launchable: bool,
    /// An opened AppImage file that isn't installed, which can start where
    /// it is.
    pub runnable: bool,
    /// An opened Flatpak that isn't installed yet can choose where it
    /// installs: "user" or "system" is where it would go now.
    pub flatpak_scope: String,
    /// The app's own folder, for sources that keep one per app.
    pub data: Option<AppData>,
    pub cleanup: Option<Cleanup>,
    pub failure: Option<Value>,
    pub hint: String,
    pub source: Option<String>,
    pub availability: String,
}
impl Details {
    /// The text the panel shows for a source, failure or cleanup.
    pub fn panel_text(&self, report: &ReportState) -> String {
        if let Some(cleanup) = &self.cleanup {
            return format!("{}\n\n{}", cleanup.summary, cleanup.preview)
                .trim()
                .to_owned();
        }
        if let Some(failure) = &self.failure {
            let error = failure.get("error").and_then(Value::as_str).unwrap_or("");
            return format!("{error}\n{}", self.hint).trim().to_owned();
        }
        if let Some(source) = &self.source {
            let when = report
                .last_success
                .get(source)
                .map(|epoch| short_datetime(*epoch))
                .unwrap_or_else(|| "No successful check yet".into());
            return format!("{}\nLast successful check: {when}", self.availability);
        }
        String::new()
    }
}

/// `notice`: what a change left to say.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Notice {
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub output: String,
    pub retry: bool,
    pub operation: String,
    pub target: Option<Value>,
    pub undo: bool,
    pub undo_action: String,
    /// It needs the person now, such as a password refused: a banner,
    /// not a toast.
    pub urgent: bool,
}
/// `failed_rows`: a row a change failed on, and why.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct FailedRow {
    pub target: Value,
    pub reason: String,
}
impl FailedRow {
    /// What it matches a row by: the package, or the cleanup task.
    pub fn key(&self) -> String {
        identity_of_row_value(&self.target)
    }
}
pub fn cleanup_row_key(source: &str, key: &str) -> String {
    format!("cleanup\n{source}\n{key}")
}
impl Notice {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.kind.is_empty()
    }
    /// Only what needs the person now is a banner; the rest is a toast.
    pub fn is_toast(&self) -> bool {
        !self.urgent
    }
    pub fn can_undo(&self) -> bool {
        self.undo
            && matches!(self.undo_action.as_str(), "install" | "remove")
            && self.target.is_some()
    }
}

/// `batch_finished`: what the last batch changed, read when `writing` goes false.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct BatchResult {
    pub sources: Vec<String>,
    pub finished: Vec<Value>,
}

/// `progress`: the running change.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Progress {
    pub activity_id: Option<u64>,
    pub label: String,
    pub done: u64,
    pub total: u64,
    pub transferred: u64,
    pub transfer_total: Option<u64>,
    pub fraction: Option<f64>,
    pub targets: Vec<Value>,
    pub sources: Vec<String>,
    pub action: String,
    pub current: Option<Value>,
    /// Every step running now: steps of different sources run at once.
    pub running: Vec<RunningStep>,
    pub finished: Vec<Value>,
    /// Rows it has moved past, or that failed: no result worth a check mark.
    pub passed: Vec<Value>,
    pub current_source: Option<String>,
    #[serde(skip)]
    index: CachedProgressIndex,
}

#[derive(Debug, Default)]
struct CachedProgressIndex(std::sync::Mutex<Option<(ProgressKey, ProgressIndex)>>);

impl Clone for CachedProgressIndex {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl PartialEq for CachedProgressIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, PartialEq)]
struct ProgressKey {
    targets: usize,
    finished: usize,
    passed: usize,
    running: usize,
    current: Option<Value>,
    current_source: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct ProgressIndex {
    targets: std::collections::HashSet<String>,
    finished: std::collections::HashSet<String>,
    passed: std::collections::HashSet<String>,
    running_ids: std::collections::HashSet<String>,
    running_sources: std::collections::HashSet<String>,
}
/// One step of the change that runs now: its package, or the source it
/// updates whole.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RunningStep {
    pub current: Option<Value>,
    pub source: String,
}
impl Progress {
    /// How far along, 0 to 1, when that's known.
    pub fn bar(&self) -> Option<f32> {
        match self.transfer_total {
            Some(total) if total > 0 => {
                return Some((self.transferred as f32 / total as f32).clamp(0.0, 1.0))
            }
            _ => {}
        }
        if self.total > 1 {
            return Some((self.done as f32 / self.total as f32).clamp(0.0, 1.0));
        }
        self.fraction
            .map(|fraction| fraction.clamp(0.0, 1.0) as f32)
    }
    /// "45%" or "2 of 5", the item under way included.
    pub fn count(&self) -> String {
        match self.transfer_total {
            Some(total) if total > 0 => format!(
                "{}%",
                (self.transferred as f64 * 100.0 / total as f64)
                    .round()
                    .min(100.0)
            ),
            // The ones being worked on count: "2 of 5" beside "Updating
            // ripgrep" when ripgrep is the second.
            _ if self.total > 1 => {
                let running = (self.running.len() as u64).max(u64::from(
                    self.current.is_some() || self.current_source.is_some(),
                ));
                format!(
                    "{} of {}",
                    (self.done + running).min(self.total),
                    self.total
                )
            }
            _ => String::new(),
        }
    }
    /// Where a row stands in the change: `None` when it isn't part of it.
    /// A lone change is just `Running`; only a batch tells rows apart.
    pub fn for_row(&self, identity: &str, source: &str) -> Option<RowState> {
        let key = ProgressKey {
            targets: self.targets.len(),
            finished: self.finished.len(),
            passed: self.passed.len(),
            running: self.running.len(),
            current: self.current.clone(),
            current_source: self.current_source.clone(),
        };
        let mut guard = self.index.0.lock().expect("progress index");
        if guard.as_ref().is_none_or(|(cached, _)| *cached != key) {
            let mut idx = ProgressIndex {
                targets: self.targets.iter().map(identity_of_row_value).collect(),
                finished: self.finished.iter().map(identity_of_row_value).collect(),
                passed: self.passed.iter().map(identity_of_row_value).collect(),
                ..Default::default()
            };
            match &self.current {
                Some(current) => {
                    idx.running_ids.insert(identity_of_row_value(current));
                }
                None => {
                    if let Some(src) = &self.current_source {
                        idx.running_sources.insert(src.clone());
                    }
                }
            }
            for step in &self.running {
                match &step.current {
                    Some(current) => {
                        idx.running_ids.insert(identity_of_row_value(current));
                    }
                    None => {
                        idx.running_sources.insert(step.source.clone());
                    }
                }
            }
            *guard = Some((key, idx));
        }
        let (_, index) = guard.as_ref().expect("progress index initialized");
        if !index.targets.contains(identity) {
            return None;
        }
        if self.total <= 1 {
            return Some(RowState::Running);
        }
        if index.finished.contains(identity) {
            return Some(RowState::Done);
        }
        if index.passed.contains(identity) {
            return Some(RowState::Passed);
        }
        let running =
            index.running_ids.contains(identity) || index.running_sources.contains(source);
        Some(if running {
            RowState::Running
        } else {
            RowState::Queued
        })
    }
}

/// A row's part in the running change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Queued,
    Running,
    /// The batch has moved past it, and it isn't known to have worked.
    Passed,
    Done,
}

/// One entry of `activity`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Activity {
    pub id: u64,
    pub frontend: String,
    pub operations: Vec<Value>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub state: String,
    pub outcomes: Vec<Value>,
    /// Why each step ended as it did, when PkgDeck said why.
    pub reasons: Vec<Option<String>>,
    pub labels: Vec<String>,
    pub log: Value,
    pub output: Value,
}
impl Activity {
    /// What it changed, in people's words.
    pub fn title(&self) -> String {
        self.labels
            .first()
            .cloned()
            .or_else(|| self.operations.first().map(operation_text))
            .unwrap_or_else(|| "Change".into())
    }
    pub fn others(&self) -> Vec<String> {
        if self.labels.len() > 1 {
            return self.labels[1..].to_vec();
        }
        self.operations.iter().skip(1).map(operation_text).collect()
    }
    /// Completed, failed, cancelled, waiting and skipped steps.
    fn outcome_counts(&self) -> [usize; 5] {
        let mut counts = [0; 5];
        for outcome in &self.outcomes {
            let text = outcome.to_string().to_lowercase();
            let at = if text.contains("fail") || text.contains("error") {
                1
            } else if text.contains("cancel") {
                2
            } else if text.contains("wait") {
                3
            } else if text.contains("skip") {
                4
            } else {
                0
            };
            counts[at] += 1;
        }
        counts
    }
    pub fn result(&self) -> String {
        let [done, failed, cancelled, waiting, skipped] = self.outcome_counts();
        match self.outcomes.len() {
            0 => match self.state.as_str() {
                "queued" => "Queued",
                "running" | "authorizing" => "In progress",
                "finished" => "Completed",
                "failed" => "Failed",
                "cancelled" => "Cancelled",
                "interrupted" => "Interrupted",
                other => other,
            }
            .to_owned(),
            1 if failed == 1 => "Failed".into(),
            1 if cancelled == 1 => "Cancelled".into(),
            1 if waiting == 1 => "Waiting for a build".into(),
            1 if skipped == 1 => "Skipped".into(),
            1 => "Completed".into(),
            total if done == total => format!("All {total} completed"),
            _ => [
                (done, "completed"),
                (failed, "failed"),
                (cancelled, "cancelled"),
                (waiting, "waiting"),
                (skipped, "skipped"),
            ]
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, word)| format!("{count} {word}"))
            .collect::<Vec<_>>()
            .join(", "),
        }
    }
    pub fn tone(&self) -> Tone {
        let [_, failed, _, waiting, skipped] = self.outcome_counts();
        match self.state.as_str() {
            _ if failed > 0 || self.state == "failed" => Tone::Warning,
            _ if waiting + skipped > 0 => Tone::Muted,
            "cancelled" | "interrupted" | "queued" => Tone::Muted,
            "running" | "authorizing" => Tone::Accent,
            _ => Tone::Success,
        }
    }
    pub fn running(&self) -> bool {
        matches!(self.state.as_str(), "running" | "authorizing")
    }
    /// What the open card lists: why the first change didn't finish, when
    /// PkgDeck said, then each other change with its reason beside it, as
    /// in "Clean Gradle caches: Waits for a build…".
    pub fn detail_lines(&self) -> Vec<String> {
        let reason = |at: usize| self.reasons.get(at).cloned().flatten();
        let others = self
            .others()
            .into_iter()
            .enumerate()
            .map(|(at, step)| match reason(at + 1) {
                Some(reason) => format!("{step}: {reason}"),
                None => step,
            });
        reason(0).into_iter().chain(others).collect()
    }
    /// The line under the open card: when it finished and how long it
    /// took. One with a task still waiting for a build isn't done yet.
    pub fn timing(&self, now: i64) -> Option<String> {
        let finished = self.finished_at?;
        if self.outcome_counts()[3] > 0 {
            return Some(format!(
                "Waiting since {}",
                time_or_date(self.started_at, now)
            ));
        }
        Some(format!(
            "Finished {}, took {}",
            time_or_date(finished, now),
            duration(finished - self.started_at)
        ))
    }
    /// Whether [`Self::log_text`] has anything, without building it.
    pub fn has_log(&self) -> bool {
        let some = |value: &Value| match value {
            Value::String(text) => !text.is_empty(),
            Value::Array(lines) => !lines.is_empty(),
            _ => false,
        };
        some(&self.log) || some(&self.output)
    }
    pub fn log_text(&self) -> String {
        let text = |value: &Value| match value {
            Value::String(text) => text.clone(),
            Value::Array(lines) => lines
                .iter()
                .map(|line| {
                    line.as_str()
                        .map_or_else(|| line.to_string(), str::to_owned)
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        let log = text(&self.log);
        if log.is_empty() {
            text(&self.output)
        } else {
            log
        }
    }
}

/// "Install Firefox (Flatpak, System)": an operation as the drawer names it.
pub fn operation_text(operation: &Value) -> String {
    let Some((kind, id)) = operation.as_object().and_then(|map| map.iter().next()) else {
        return "Change".into();
    };
    let verb = match kind.as_str() {
        "install" => "Install",
        "remove" => "Remove",
        "upgrade" => "Update",
        "upgrade_all" => "Update all",
        "refresh" => "Refresh",
        "clean" => "Clean",
        _ => "Change",
    };
    let name = id
        .get("name")
        .or_else(|| id.get("key"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let backend = id.get("backend").and_then(Value::as_str).unwrap_or("");
    let mut place = vec![];
    if !backend.is_empty() {
        place.push(backends::display_name(backend).to_owned());
    }
    match id.get("scope") {
        Some(Value::String(scope)) if scope == "system" => place.push("System".into()),
        Some(Value::Object(scope)) if scope.contains_key("user") => place.push("User".into()),
        Some(Value::Object(scope)) => {
            if let Some(path) = scope
                .get("environment")
                .and_then(|env| env.get("path"))
                .and_then(Value::as_str)
            {
                place.push(path.into());
            }
        }
        _ => {}
    }
    let mut text = verb.to_owned();
    if !name.is_empty() {
        text = format!("{text} {name}");
    }
    if !place.is_empty() {
        text = format!("{text} ({})", place.join(", "));
    }
    text
}

/// `confirmation_data`: the change that waits for a yes.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Confirmation {
    pub action: String,
    pub body: String,
    pub summary: String,
    pub details: String,
    pub flatpak_scope: String,
    pub icon: Option<String>,
    pub review: Option<bool>,
    pub notes: Vec<String>,
    pub changes: Vec<String>,
    /// What the change touches, one row each. Shown as a list instead of
    /// `details` text when present.
    pub items: Vec<ConfirmItem>,
}
/// One row of a confirmation: a package, source or cleanup task.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ConfirmItem {
    /// The source it belongs to; rows without one are not grouped.
    pub group: String,
    /// The source's icon name.
    pub icon_name: String,
    pub title: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub size: Option<String>,
    pub note: String,
    /// Exact command output to inspect, drawn in monospace.
    pub preview: String,
    /// The package's own icon file.
    pub icon: Option<String>,
}
/// Lists this short open on their own.
pub const SHORT_LIST: usize = 5;
impl Confirmation {
    /// Whether the details start open: only short ones do.
    pub fn short(&self) -> bool {
        if self.items.is_empty() {
            self.details
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
                <= SHORT_LIST
        } else {
            self.items.len() <= SHORT_LIST
        }
    }
    pub fn has_details(&self) -> bool {
        !self.items.is_empty() || !self.details.trim().is_empty()
    }
}
impl Confirmation {
    /// The apply button's word: "Install", "Remove", "Update"…
    pub fn verb(&self) -> String {
        self.action
            .split_whitespace()
            .next()
            .unwrap_or("Apply")
            .trim_end_matches(['?', '…'])
            .to_owned()
    }
    pub fn removes(&self) -> bool {
        self.verb() == "Remove"
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Repository {
    pub backend: String,
    pub name: String,
    pub title: String,
    pub url: String,
    pub scope: String,
    pub enabled: bool,
    pub priority: Option<i64>,
    pub source_name: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RepositoryFeatures {
    pub flatpak_user: bool,
    pub flatpak_system: bool,
    pub apt_editor: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Repositories {
    pub repositories: Vec<Repository>,
    pub errors: Vec<String>,
    pub features: RepositoryFeatures,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct BackgroundState {
    pub last_check: Option<i64>,
    pub available: u64,
    pub failures: Vec<Failure>,
    pub notify: bool,
    /// How many updates an automatic run leaves for you, when one runs.
    pub manual: Option<u64>,
    /// What automatic updates wait for, "battery", "metered" or "build".
    pub waiting: Option<String>,
    /// The sources whose updates wait for builds, when `waiting` is "build".
    pub waiting_for: Vec<String>,
    /// Whether Cua Driver's update waits for it to go idle. The other
    /// updates may wait for something else as well.
    pub driver_in_use: bool,
    /// When automatic cleaning last ran, and what it did.
    pub cleaned_at: Option<u64>,
    pub cleaned: Option<AutoCleaned>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutoCleaned {
    pub tasks: u64,
    pub failed: u64,
    pub bytes: u64,
}
impl AutoCleaned {
    /// The notification, or nothing when there was nothing to tell.
    pub fn message(&self) -> Option<String> {
        let cleaned = match (self.tasks, self.bytes) {
            (0, _) => None,
            (_, 0) => Some("Finished automatic cleanup".to_owned()),
            (_, bytes) => Some(format!("Freed {}", size(bytes))),
        };
        match (cleaned, self.failed) {
            (None, 0) => None,
            (None, failed) => Some(format!("{failed} cleanup {} failed", tasks(failed))),
            (Some(cleaned), 0) => Some(cleaned),
            (Some(cleaned), failed) => {
                Some(format!("{cleaned}, {failed} {} failed", tasks(failed)))
            }
        }
    }
}
fn tasks(count: u64) -> &'static str {
    if count == 1 {
        "task"
    } else {
        "tasks"
    }
}
impl BackgroundState {
    /// What automatic updates wait for, as the Settings page says it.
    pub fn waiting_text(&self) -> Option<String> {
        let reason = self.waiting.as_deref().and_then(|waiting| {
            Some(match waiting {
                "battery" => "Updates wait for the charger".to_owned(),
                "metered" => "Updates wait for an unmetered connection".to_owned(),
                "build" => match self.waiting_for.as_slice() {
                    [] => "Updates wait for builds to finish".to_owned(),
                    [one] => format!("{one} updates wait for builds to finish"),
                    [rest @ .., last] => format!(
                        "{} and {last} updates wait for builds to finish",
                        rest.join(", ")
                    ),
                },
                _ => return None,
            })
        });
        let driver = self
            .driver_in_use
            .then(|| "Cua Driver updates wait until it's idle".to_owned());
        match (reason, driver) {
            (Some(reason), Some(driver)) => Some(format!("{reason}. {driver}")),
            (reason, driver) => reason.or(driver),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutoUpdateResult {
    pub updated: u64,
    pub failed: u64,
    pub total: u64,
}
impl AutoUpdateResult {
    pub fn message(&self) -> String {
        let installed = match self.updated {
            0 => "No updates installed".to_owned(),
            1 => "Installed 1 update".to_owned(),
            count => format!("Installed {count} updates"),
        };
        match self.failed {
            0 => installed,
            failed => format!("{installed}, {failed} need your attention"),
        }
    }
}

/// An installed AppImage's file, from `app_file`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppFile {
    pub path: String,
    pub bytes: Option<u64>,
    pub modified: Option<i64>,
    pub managed: bool,
    pub without_fuse: bool,
    pub folder: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct LaunchSettings {
    pub arguments: String,
    pub environment: Vec<Variable>,
    pub editable: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct UpdateSource {
    pub github: Option<String>,
    pub builtin: bool,
    pub editable: bool,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Words

pub fn source_name(id: &str) -> &str {
    backends::display_name(id)
}

/// The source as a row names it. Docker and Podman clean more than images:
/// their cleanup tasks say the tool's name alone.
pub fn row_source_name(row: &Row) -> &str {
    match (row.kind.as_str(), row.source.as_str()) {
        ("cleanup", "docker") => "Docker",
        ("cleanup", "podman") => "Podman",
        _ => source_name(&row.source),
    }
}

fn simplified(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Whether an APT architecture is another machine's, such as i386 on a
/// 64-bit PC, so two otherwise equal rows can be told apart.
pub fn foreign_apt_architecture(architecture: &str, machine: &str) -> bool {
    let native = match machine {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "i386",
        "arm" => "armhf",
        "powerpc64" => "ppc64el",
        other => other,
    };
    !architecture.is_empty()
        && architecture != "all"
        && architecture != native
        && architecture != machine
}

/// A scope as people read it: "~/.cargo" for a folder in their home, and
/// "User" for their own account rather than its number.
pub fn friendly_scope(label: &str, home: Option<&str>, uid: u32) -> String {
    if label == format!("User {uid}") {
        return "User".into();
    }
    match home.filter(|home| home.len() > 1) {
        Some(home) if label == home => "~".into(),
        Some(home) => match label.strip_prefix(home) {
            Some(rest) if rest.starts_with('/') => format!("~{rest}"),
            _ => label.to_owned(),
        },
        None => label.to_owned(),
    }
}

/// "Node 24.15.0" for global npm packages that belong to one Node install
/// from a version manager (fnm, nvm, mise, asdf), instead of its long path.
pub fn node_version(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    parts.iter().enumerate().find_map(|(at, part)| {
        let version = part.strip_prefix('v').unwrap_or(part);
        let numbers: Vec<&str> = version.split('.').collect();
        let looks_like_version = numbers.len() == 3
            && numbers
                .iter()
                .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        let under_node = parts[..at].iter().any(|p| p.contains("node"));
        (looks_like_version && under_node).then(|| format!("Node {version}"))
    })
}

/// "Flatpak, flathub, System": where a row comes from.
pub fn source_line(row: &Row, merged_scopes: bool) -> String {
    let mut parts: Vec<String> = vec![];
    let names_differ = !row.display_name.is_empty()
        && simplified(&row.display_name) != simplified(&row.name)
        && !matches!(
            row.source.as_str(),
            "flatpak" | "macos-apps" | "mas" | "appimage"
        )
        // A standalone tool is named after its source already.
        && source_name(&row.source) != row.display_name;
    if names_differ && row.is_package() {
        parts.push(row.name.clone());
    }
    // A standalone tool's row is named after its source already.
    if row_source_name(row) != row.title() {
        parts.push(row_source_name(row).to_owned());
    }
    if let Some(remote) = row.remote.as_deref().filter(|r| !r.is_empty()) {
        parts.push(remote.to_owned());
    }
    if merged_scopes {
        parts.push("User and system".into());
    } else if matches!(row.source.as_str(), "flatpak" | "docker" | "podman") {
        parts.push(
            if row.is_flatpak_system() {
                "System"
            } else {
                "User"
            }
            .into(),
        );
    } else if let Some(node) = (row.source == "npm")
        .then(|| node_version(&row.scope_label))
        .flatten()
    {
        parts.push(node);
    } else if !row.scope_label.is_empty() && row.kind == "package" {
        static HOME_DIR: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        static EUID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let home = HOME_DIR
            .get_or_init(|| std::env::var("HOME").ok())
            .as_deref();
        let euid = *EUID.get_or_init(|| rustix::process::geteuid().as_raw());
        parts.push(friendly_scope(&row.scope_label, home, euid));
    }
    if row.source == "flatpak" {
        if let Some(branch) = row
            .reference
            .as_deref()
            .and_then(|reference| reference.rsplit('/').next())
            .filter(|branch| !branch.is_empty() && *branch != "stable")
        {
            parts.push(branch.to_owned());
        }
    }
    if row.source == "apt" && foreign_apt_architecture(&row.architecture, std::env::consts::ARCH) {
        parts.push(row.architecture.clone());
    }
    if row.adopt_with.as_deref() == Some("appimage") && row.source == "appimage" {
        parts.push("not managed".into());
    }
    parts.dedup();
    parts.retain(|part| !part.is_empty());
    parts.join(", ")
}

/// A cleanup preview split into what it says and what it lists: backends
/// write a sentence ending in `.` or `:` and then one item per line.
pub fn cleanup_preview(preview: &str) -> (&str, Vec<&str>) {
    let mut lines = preview
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or("");
    if first.ends_with(['.', ':']) {
        (first, lines.collect())
    } else {
        (
            "",
            std::iter::once(first)
                .chain(lines)
                .filter(|line| !line.is_empty())
                .collect(),
        )
    }
}

pub fn cleanup_type(kind: &str) -> &'static str {
    match kind {
        "orphan_dependencies" => "Dependencies",
        "duplicate_copy" => "Extra copy",
        "unused" => "Unused",
        "build_files" => "Build files",
        "worktree" => "Worktree",
        "data" => "Data",
        _ => "Cache",
    }
}

/// The version an update brings. Flatpak reports an empty one for an app
/// whose AppStream data names no release.
pub fn new_version(row: &Row) -> String {
    row.candidate
        .clone()
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| "Unknown".into())
}

/// The version an update brings, when the row has one and the source named
/// its version.
pub fn update_version(row: &Row) -> Option<&str> {
    known_version(row.candidate.as_deref()).filter(|_| row.has_update())
}

/// A package page's update status: "Update 2.0 available", or "New build
/// of 2.1.0 available" when the source rebuilt the same version.
pub fn update_text(row: &Row) -> String {
    let (old, new) = (row.installed.as_deref(), row.candidate.as_deref());
    match known_version(new) {
        Some(version) if is_rebuild(old, new) => format!("New build of {version} available"),
        Some(version) => format!("Update {version} available"),
        None => "Update available".into(),
    }
}

/// The line under an update's new version: the version it replaces, or
/// "new build" when the source rebuilt the same version, as Flatpak does.
pub fn replaces_text(row: &Row) -> Option<String> {
    if !row.has_update() {
        return None;
    }
    let (old, new) = (row.installed.as_deref(), row.candidate.as_deref());
    let old = known_version(old)?;
    Some(if is_rebuild(Some(old), new) {
        "new build".into()
    } else {
        format!("from {old}")
    })
}

/// Why an update is left out for now, in the person's own time zone.
pub fn waiting_text(until: u64) -> String {
    let when = i64::try_from(until)
        .ok()
        .and_then(local)
        .map(|time| time.strftime("%b %-d, %H:%M").to_string())
        .unwrap_or_else(|| "later".into());
    format!("Waiting until {when}. Update all and automatic updates skip it for now.")
}

/// The version column's text.
pub fn version_text(row: &Row) -> String {
    let known = |value: &Option<String>| value.clone().filter(|v| !v.is_empty());
    match row.kind.as_str() {
        "cleanup" => match row.bytes.filter(|bytes| *bytes > 0) {
            Some(bytes) => size(bytes),
            None => cleanup_type(&row.cleanup_kind).into(),
        },
        "failure" => "Failed".into(),
        _ if row.has_update() => match (known(&row.installed), known(&row.candidate)) {
            (Some(old), Some(new)) if old == new => format!("{new} (new build)"),
            (Some(old), Some(new)) => format!("{new} from {old}"),
            (_, Some(new)) => new,
            (Some(old), None) => old,
            _ => "Unknown".into(),
        },
        _ if row.is_installed() => known(&row.installed).unwrap_or_else(|| "Unknown".into()),
        _ => known(&row.candidate).unwrap_or_else(|| "Unknown".into()),
    }
}

/// What the catalog says about a source; missing ones are still being
/// checked, or don't run here.
pub fn catalog_entry(catalog: &[Source], id: &str) -> Source {
    catalog
        .iter()
        .find(|source| source.source == id)
        .cloned()
        .unwrap_or_else(|| Source {
            source: id.into(),
            name: source_name(id).into(),
            summary: if catalog.is_empty() {
                "Checking availability…".into()
            } else {
                "Unsupported on this platform".into()
            },
            availability_kind: if catalog.is_empty() {
                "checking".into()
            } else {
                "platform".into()
            },
            ..Source::default()
        })
}

pub fn can_remove(row: &Row, catalog: &[Source]) -> bool {
    row.is_package()
        && row.is_installed()
        && ((row.source != "macos-apps" && !backends::never_installs(&row.source))
            || catalog_entry(catalog, &row.source)
                .capabilities
                .iter()
                .any(|capability| capability == "remove"))
}

pub fn can_adopt(row: &Row, catalog: &[Source]) -> bool {
    let Some(with) = row.adopt_with.as_deref() else {
        return false;
    };
    if !row.is_package() {
        return false;
    }
    match row.source.as_str() {
        "appimage" => with == "appimage",
        "macos-apps" => {
            cfg!(target_os = "macos") && catalog_entry(catalog, "homebrew-cask").available
        }
        _ => true,
    }
}

/// What a row's button does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Install,
    Remove,
    Upgrade,
    Clean,
    Adopt,
}
impl Action {
    /// The word `propose` takes.
    pub fn key(self) -> &'static str {
        match self {
            Action::Install => "install",
            Action::Remove => "remove",
            Action::Upgrade => "upgrade",
            Action::Clean => "clean",
            Action::Adopt => "adopt",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Action::Install => "Install",
            Action::Remove => "Remove",
            Action::Upgrade => "Update",
            Action::Clean => "Clean",
            Action::Adopt => "Manage",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Action::Upgrade => "updates",
            Action::Install | Action::Adopt => "install",
            Action::Remove | Action::Clean => "remove",
        }
    }
    pub fn tone(self) -> Tone {
        match self {
            Action::Upgrade | Action::Adopt => Tone::Accent,
            Action::Install => Tone::Success,
            Action::Remove | Action::Clean => Tone::Danger,
        }
    }
}

pub fn row_action(row: &Row, page: Page, catalog: &[Source]) -> Option<Action> {
    if row.kind == "cleanup" {
        return Some(Action::Clean);
    }
    if !row.is_package() {
        return None;
    }
    if row.source == "macos-apps" {
        return (can_adopt(row, catalog).then_some(Action::Adopt))
            .or_else(|| can_remove(row, catalog).then_some(Action::Remove));
    }
    if backends::never_installs(&row.source) {
        return if row.has_update() {
            Some(Action::Upgrade)
        } else if can_remove(row, catalog) {
            Some(Action::Remove)
        } else {
            None
        };
    }
    if page == Page::Updates {
        (!row.kept_back()).then_some(Action::Upgrade)
    } else if row.is_installed() {
        Some(Action::Remove)
    } else {
        Some(Action::Install)
    }
}

/// A colour role, which the theme turns into a colour.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tone {
    Accent,
    Success,
    Danger,
    Warning,
    Muted,
}

// ---------------------------------------------------------------------------
// Which rows, in what order

/// A visible row: where it is in `rows`, the other Flatpak copies it
/// stands for, and the heading of the same-app group it starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub raw: usize,
    /// Raw indexes of the System and User copies, System first, when this
    /// row stands for both.
    pub variants: Vec<usize>,
    pub group: Option<GroupHeading>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupHeading {
    pub title: String,
    pub sources: Vec<String>,
}

/// How the list is sorted, when the person chose a column.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Column {
    Name,
    Version,
    Summary,
}
impl Column {
    pub fn key(self) -> &'static str {
        match self {
            Column::Name => "name",
            Column::Version => "version",
            Column::Summary => "summary",
        }
    }
    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "name" => Some(Column::Name),
            "version" => Some(Column::Version),
            "summary" | "status" => Some(Column::Summary),
            _ => None,
        }
    }
}

/// Everything the visible rows depend on besides the rows themselves.
#[derive(Clone, Debug, Default)]
pub struct ViewOptions<'a> {
    pub page: Option<Page>,
    pub query: &'a str,
    pub sources: Option<&'a HashSet<String>>,
    pub filter: &'a str,
    pub duplicates_only: bool,
    pub sort: Option<(Column, bool)>,
    pub scope_choices: Option<&'a HashMap<String, String>>,
}

/// How well a row matches a search: lower is better.
pub fn relevance(row: &Row, query: &str) -> u32 {
    let q = query.trim().to_lowercase();
    let name = row.name.to_lowercase();
    let display = row.display_name.to_lowercase();
    let summary = row.summary.to_lowercase();
    let last_segment = name.rsplit('.').next().unwrap_or(&name);
    let score = if name == q || display == q || (row.source == "flatpak" && last_segment == q) {
        0
    } else if name.starts_with(&q) || display.starts_with(&q) {
        1
    } else if name.contains(&q) || display.contains(&q) {
        2
    } else if summary.starts_with(&q) {
        3
    } else if summary.contains(&q) {
        4
    } else {
        5
    };
    score + if row.fabricated() { 6 } else { 0 }
}

/// Whether `row` matches `filter`, already trimmed and lowercased.
fn filter_matches(row: &Row, filter: &str) -> bool {
    filter.is_empty()
        || row
            .search
            .0
            .get_or_init(|| {
                format!(
                    "{} {} {} {}",
                    row.name, row.display_name, row.summary, row.source
                )
                .to_lowercase()
            })
            .contains(filter)
}

fn sort_key(row: &Row, column: Column) -> String {
    match column {
        Column::Name => row.title().to_lowercase(),
        // Cleanup tasks by how much they free.
        Column::Version if row.kind == "cleanup" => format!("{:020}", row.bytes.unwrap_or(0)),
        Column::Version => row
            .installed
            .clone()
            .filter(|v| !v.is_empty())
            .or_else(|| row.candidate.clone())
            .unwrap_or_default()
            .to_lowercase(),
        Column::Summary => row.summary.to_lowercase(),
    }
}

/// Which app and branch a Flatpak row is, whatever its scope. An offer's
/// reference leaves out the `app/` an installed copy's has, and may say it
/// adds a repository.
fn flatpak_app(row: &Row) -> (&str, &str, &str) {
    let reference = row.reference.as_deref().unwrap_or_default();
    let reference = reference
        .strip_prefix(FLATPAK_NEW_REMOTE)
        .or_else(|| reference.strip_prefix("app/"))
        .or_else(|| reference.strip_prefix("runtime/"))
        .unwrap_or(reference);
    (row.name.as_str(), row.architecture.as_str(), reference)
}

/// The Flatpak group a row merges into: the same app from the same remote
/// and branch, in another scope.
pub fn flatpak_group(row: &Row) -> Option<String> {
    is_flatpak_package(row).then(|| flatpak_group_key(row))
}

fn is_flatpak_package(row: &Row) -> bool {
    row.source == "flatpak" && row.is_package()
}

fn flatpak_group_key(row: &Row) -> String {
    json!([
        row.name,
        row.architecture,
        row.remote.as_deref().unwrap_or_default(),
        row.reference
            .as_deref()
            .map(|reference| reference.trim_start_matches(FLATPAK_NEW_REMOTE))
            .unwrap_or_default()
    ])
    .to_string()
}

/// The group of a row as shown. Merged with an offer, an installed copy's is
/// the offer's, as [`flatpak_groups`] decides, and it's the same whichever
/// of them is chosen or goes away.
pub fn shown_flatpak_group(rows: &[Row], item: &Item) -> Option<String> {
    item.variants
        .iter()
        .filter(|&&raw| {
            rows[raw]
                .remote
                .as_deref()
                .is_some_and(|remote| !remote.is_empty())
        })
        .find_map(|&raw| flatpak_group(&rows[raw]))
        .or_else(|| flatpak_group(&rows[item.raw]))
}

/// The group each row of `items` merges into. An installed copy doesn't say
/// which repository it came from, so with nothing to merge with, it joins the
/// offer for the other scope, when there's just the one.
fn flatpak_groups(rows: &[Row], items: &[Item], pairs: &[bool]) -> HashMap<usize, String> {
    let mut groups: HashMap<usize, String> = HashMap::new();
    let mut apps: HashMap<(&str, &str, &str), Vec<usize>> = HashMap::new();
    for item in items.iter().filter(|item| pairs[item.raw]) {
        let row = &rows[item.raw];
        // Only Flatpak packages in both scopes pass possible_scope_pairs.
        groups.insert(item.raw, flatpak_group_key(row));
        apps.entry(flatpak_app(row)).or_default().push(item.raw);
    }
    for copies in apps.values() {
        let other_scope =
            |raw: usize, of: usize| rows[raw].is_flatpak_system() != rows[of].is_flatpak_system();
        let joins: Vec<(usize, String)> = copies
            .iter()
            .filter(|&&raw| rows[raw].remote.as_deref().unwrap_or_default().is_empty())
            .filter(|&&raw| {
                !copies
                    .iter()
                    .any(|&copy| other_scope(copy, raw) && groups[&copy] == groups[&raw])
            })
            .filter_map(|&raw| {
                let offers: HashSet<&String> = copies
                    .iter()
                    .filter(|&&copy| other_scope(copy, raw))
                    .map(|copy| &groups[copy])
                    .collect();
                let mut offers = offers.into_iter();
                match (offers.next(), offers.next()) {
                    (Some(offer), None) => Some((raw, offer.clone())),
                    _ => None,
                }
            })
            .collect();
        groups.extend(joins);
    }
    groups
}

/// Sorts `kept` by `key`, then by name and source. Each key is worked out
/// once, not on every comparison: long lists sort as people type.
fn sort_rows<K: Ord>(
    kept: &mut Vec<usize>,
    rows: &[Row],
    ascending: bool,
    key: impl Fn(&Row) -> K,
) {
    let mut keyed: Vec<_> = kept
        .iter()
        .map(|&index| {
            let row = &rows[index];
            ((key(row), row.title().to_lowercase(), &row.source), index)
        })
        .collect();
    keyed.sort_by(|a, b| {
        if ascending {
            a.0.cmp(&b.0)
        } else {
            b.0.cmp(&a.0)
        }
    });
    *kept = keyed.into_iter().map(|(_, index)| index).collect();
}

/// Row order and possible scope pairs depend on the results, sources
/// and sort column. Editing the Installed filter changes none of them.
pub(crate) struct ListOrder {
    indices: Vec<usize>,
    scope_pairs: Vec<bool>,
}

impl ListOrder {
    pub(crate) fn new(rows: &[Row], options: &ViewOptions) -> Self {
        let page = options.page;
        let mut kept: Vec<usize> = (0..rows.len())
            .filter(|&index| {
                let row = &rows[index];
                if row.kind == "failure" {
                    return false;
                }
                match page {
                    Some(Page::Search) => !row.fabricated(),
                    Some(Page::Clean) => row.kind == "cleanup",
                    _ => true,
                }
            })
            .filter(|&index| {
                options
                    .sources
                    .is_none_or(|sources| sources.contains(&rows[index].source))
            })
            .collect();
        if let Some((column, ascending)) = options.sort {
            sort_rows(&mut kept, rows, ascending, |row| sort_key(row, column));
        } else if page == Some(Page::Installed) {
            // A to Z across sources, so a package is where its name says.
            sort_rows(&mut kept, rows, true, |_| ());
        } else if page == Some(Page::Search) && !options.query.trim().is_empty() {
            sort_rows(&mut kept, rows, true, |row| relevance(row, options.query));
        }
        let scope_pairs = if matches!(page, Some(Page::Search | Page::Installed)) {
            possible_scope_pairs(rows, &kept)
        } else {
            Vec::new()
        };
        Self {
            indices: kept,
            scope_pairs,
        }
    }

    pub(crate) fn filter(&self, rows: &[Row], options: &ViewOptions) -> Vec<Item> {
        let page = options.page;
        let mut kept = self.indices.clone();
        if page == Some(Page::Installed) {
            let filter = options.filter.trim().to_lowercase();
            let matching: Vec<bool> = kept
                .iter()
                .map(|&index| filter_matches(&rows[index], &filter))
                .collect();
            let groups_matching: HashSet<&str> = kept
                .iter()
                .zip(&matching)
                .filter(|(_, &matches)| matches)
                .filter_map(|(&index, _)| rows[index].same_app_group.as_deref())
                .collect();
            let mut matching = matching.into_iter();
            kept.retain(|&index| {
                let row = &rows[index];
                (matching.next().unwrap_or(false)
                    || row
                        .same_app_group
                        .as_deref()
                        .is_some_and(|group| groups_matching.contains(group)))
                    && (!options.duplicates_only || !row.same_app_from.is_empty())
            });
        }
        let mut items: Vec<Item> = kept
            .into_iter()
            .map(|raw| Item {
                raw,
                ..Item::default()
            })
            .collect();
        if !self.scope_pairs.is_empty() {
            items = merge_flatpak_scopes(rows, items, &self.scope_pairs, options.scope_choices);
        }
        let group = page == Some(Page::Installed)
            || (page == Some(Page::Search)
                && !options.query.trim().is_empty()
                && options.sort.is_none());
        if group {
            items = group_same_apps(rows, items);
        }
        items
    }
}

/// The rows the list shows, in order.
pub fn visible(rows: &[Row], options: &ViewOptions) -> Vec<Item> {
    ListOrder::new(rows, options).filter(rows, options)
}

/// Only a name found in both scopes can merge. Keep the full repository
/// and branch decision in flatpak_groups, after filtering the visible offers.
fn possible_scope_pairs(rows: &[Row], kept: &[usize]) -> Vec<bool> {
    let flatpaks = || {
        kept.iter()
            .copied()
            .filter(|&i| is_flatpak_package(&rows[i]))
    };
    let mut scopes = flatpaks().map(|i| rows[i].is_flatpak_system());
    if !scopes
        .next()
        .is_some_and(|first| scopes.any(|s| s != first))
    {
        return Vec::new();
    }
    let installed: HashSet<_> = flatpaks()
        .map(|i| {
            let row = &rows[i];
            (row.name.as_str(), row.is_flatpak_system())
        })
        .collect();
    let mut pairs = Vec::new();
    for i in flatpaks() {
        let row = &rows[i];
        if installed.contains(&(row.name.as_str(), !row.is_flatpak_system())) {
            pairs.resize(rows.len(), false);
            pairs[i] = true;
        }
    }
    pairs
}

/// One row for a Flatpak installed both for the system and the user.
fn merge_flatpak_scopes(
    rows: &[Row],
    items: Vec<Item>,
    pairs: &[bool],
    choices: Option<&HashMap<String, String>>,
) -> Vec<Item> {
    let groups = flatpak_groups(rows, &items, pairs);
    let mut members: HashMap<&String, Vec<usize>> = HashMap::new();
    for item in &items {
        if let Some(group) = groups.get(&item.raw) {
            members.entry(group).or_default().push(item.raw);
        }
    }
    let mut done: HashSet<&String> = HashSet::new();
    let mut merged = vec![];
    for item in items {
        let Some(group) = groups.get(&item.raw) else {
            merged.push(item);
            continue;
        };
        let copies = &members[group];
        let mixed = copies.iter().any(|&raw| rows[raw].is_flatpak_system())
            && copies.iter().any(|&raw| !rows[raw].is_flatpak_system());
        if !mixed {
            merged.push(item);
            continue;
        }
        if !done.insert(group) {
            continue;
        }
        let mut variants = copies.clone();
        variants.sort_by_key(|&raw| !rows[raw].is_flatpak_system());
        let chosen = choices
            .and_then(|choices| choices.get(group))
            .and_then(|identity| {
                variants
                    .iter()
                    .find(|&&raw| rows[raw].identity() == *identity)
            })
            .or_else(|| variants.iter().find(|&&raw| rows[raw].is_installed()))
            // What's set up already before what needs a new repository.
            .or_else(|| {
                variants.iter().find(|&&raw| {
                    !rows[raw]
                        .reference
                        .as_deref()
                        .is_some_and(|reference| reference.starts_with(FLATPAK_NEW_REMOTE))
                })
            })
            .copied()
            .unwrap_or(variants[0]);
        merged.push(Item {
            raw: chosen,
            variants,
            group: None,
        });
    }
    merged
}

/// Rows of the same app from different sources, together, under a heading.
fn group_same_apps(rows: &[Row], items: Vec<Item>) -> Vec<Item> {
    let mut members: HashMap<&str, Vec<usize>> = HashMap::new();
    for (position, item) in items.iter().enumerate() {
        if let Some(group) = rows[item.raw].same_app_group.as_deref() {
            members.entry(group).or_default().push(position);
        }
    }
    if members.is_empty() {
        return items;
    }
    let mut placed = vec![false; items.len()];
    let mut grouped = Vec::with_capacity(items.len());
    for position in 0..items.len() {
        if placed[position] {
            continue;
        }
        let group = rows[items[position].raw].same_app_group.as_deref();
        match group
            .and_then(|group| members.get(group))
            .filter(|m| m.len() >= 2)
        {
            Some(positions) => {
                let first = &rows[items[positions[0]].raw];
                let title = if first.display_name.is_empty() {
                    positions
                        .iter()
                        .map(|&p| rows[items[p].raw].name.as_str())
                        .min_by_key(|name| name.len())
                        .unwrap_or_default()
                        .to_owned()
                } else {
                    first.display_name.clone()
                };
                let mut sources: Vec<String> = vec![];
                for &p in positions {
                    let name = source_name(&rows[items[p].raw].source).to_owned();
                    if !sources.contains(&name) {
                        sources.push(name);
                    }
                }
                for (n, &p) in positions.iter().enumerate() {
                    placed[p] = true;
                    let mut item = items[p].clone();
                    item.group = (n == 0).then(|| GroupHeading {
                        title: title.clone(),
                        sources: sources.clone(),
                    });
                    grouped.push(item);
                }
            }
            None => {
                placed[position] = true;
                grouped.push(items[position].clone());
            }
        }
    }
    grouped
}

// ---------------------------------------------------------------------------
// Sources

/// Every source id, the known ones first in their usual order.
pub fn all_sources(catalog: &[Source]) -> Vec<String> {
    let mut ids: Vec<String> = backends::BACKEND_IDS
        .iter()
        .map(|id| (*id).to_owned())
        .collect();
    for source in catalog {
        if !ids.contains(&source.source) {
            ids.push(source.source.clone());
        }
    }
    ids
}

pub fn category(id: &str) -> &'static str {
    match id {
        "apt" | "dnf" | "pacman" | "aur" | "zypper" | "apk" | "xbps" | "macports"
        | "macos-updates" | "system-image" | "fwupd" => "System",
        "snap" | "homebrew" | "homebrew-cask" | "macos-apps" | "mas" | "appimage" | "flatpak" => {
            "Applications"
        }
        "docker" | "podman" => "Containers",
        _ => "Developer tools",
    }
}
pub const CATEGORIES: [&str; 4] = ["System", "Applications", "Developer tools", "Containers"];

#[cfg(target_os = "linux")]
const AWAITING_CATALOG: &[&str] = &["AppImage", "appimage"];
#[cfg(not(target_os = "linux"))]
const AWAITING_CATALOG: &[&str] = &[];

/// File name patterns the open dialog offers, by the sources available.
pub fn file_patterns(catalog: &[Source]) -> Vec<&'static str> {
    if catalog.is_empty() {
        // Before the catalog arrives, Linux still offers AppImages.
        return AWAITING_CATALOG.to_vec();
    }
    let available = |id: &str| catalog.iter().any(|s| s.source == id && s.available);
    let mut patterns = vec![];
    if available("appimage") {
        patterns.extend(["AppImage", "appimage"]);
    }
    if available("apt") {
        patterns.extend(["deb", "sources", "list"]);
    }
    if available("dnf") || available("zypper") {
        patterns.extend(["rpm", "repo"]);
    }
    if available("pacman") {
        patterns.extend(["zst", "xz", "gz", "bz2", "lz4"]);
    }
    if available("flatpak") {
        patterns.extend(["flatpak", "flatpakref", "flatpakrepo"]);
    }
    if available("snap") {
        patterns.push("snap");
    }
    if available("zypper") {
        patterns.push("ymp");
    }
    patterns
}

/// The line under the empty Search page.
pub fn search_hint(catalog: &[Source], enabled: &HashSet<String>, saved: &str) -> String {
    if catalog.is_empty() {
        return if saved.is_empty() {
            "Searches your sources as you type.".into()
        } else {
            saved.into()
        };
    }
    let searchable: Vec<&Source> = catalog
        .iter()
        .filter(|s| {
            s.available
                && enabled.contains(&s.source)
                && s.capabilities.iter().any(|c| c == "search")
        })
        .collect();
    match searchable.as_slice() {
        [] => "No source can search. Turn one on in Settings.".into(),
        [one] => format!("Searches {} as you type.", source_name(&one.source)),
        many => format!("Searches {} sources as you type.", many.len()),
    }
}

/// "Couldn't check Snap", or several, or apps that couldn't be read.
pub fn failure_title(failures: &[Failure]) -> String {
    if !failures.is_empty() && failures.iter().all(|f| f.kind == "partial") {
        return "Some apps couldn't be read".into();
    }
    match failures {
        [one] => format!("Couldn't check {}", source_name(&one.source)),
        many => format!("Couldn't check {} sources", many.len()),
    }
}

// ---------------------------------------------------------------------------
// Time

fn local(epoch: i64) -> Option<jiff::ZonedDateTime> {
    let timestamp = jiff::Timestamp::from_second(epoch).ok()?;
    Some(timestamp.to_zoned_datetime(jiff::tz::TimeZone::system()))
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// "Oct 8, 14:05".
pub fn short_datetime(epoch: i64) -> String {
    local(epoch)
        .map(|time| time.strftime("%b %-d, %H:%M").to_string())
        .unwrap_or_default()
}

/// The time alone when it was today, else the date too.
pub fn time_or_date(epoch: i64, now: i64) -> String {
    match (local(epoch), local(now)) {
        (Some(time), Some(today)) if time.date() == today.date() => {
            time.strftime("%H:%M").to_string()
        }
        _ => short_datetime(epoch),
    }
}

/// "Checked just now", "Checked 5 minutes ago"…
pub fn checked_ago(epoch: i64, now: i64) -> String {
    let seconds = (now - epoch).max(0);
    match seconds {
        0..60 => "Checked just now".into(),
        60..3600 => {
            plural(seconds / 60, "minute").map_or_else(String::new, |t| format!("Checked {t} ago"))
        }
        3600..86400 => {
            plural(seconds / 3600, "hour").map_or_else(String::new, |t| format!("Checked {t} ago"))
        }
        _ => format!("Checked {}", short_datetime(epoch)),
    }
}

fn plural(count: i64, noun: &str) -> Option<String> {
    Some(match count {
        1 => format!("1 {noun}"),
        count => format!("{count} {noun}s"),
    })
}

/// The counts on the Updates page, including releases still held back.
pub fn updates_heading(total: usize, waiting: usize, kept_back: usize) -> String {
    let ready = total - waiting - kept_back;
    let mut parts = Vec::new();
    if ready > 0 || total == 0 {
        parts.extend(plural(ready as i64, "update"));
    }
    if waiting > 0 {
        parts.push(format!("{waiting} waiting"));
    }
    if kept_back > 0 {
        parts.push(format!("{kept_back} kept back"));
    }
    parts.join(", ")
}

/// "42 s", "3 min 5 s", "1 h 2 min".
pub fn duration(seconds: i64) -> String {
    let seconds = seconds.max(0);
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min {} s", seconds / 60, seconds % 60),
        _ => format!("{} h {} min", seconds / 3600, (seconds % 3600) / 60),
    }
}

pub use pkgdeck_core::disk::size;

/// How often background checks can run, in minutes: the slider's stops.
/// Any number of minutes in between can be typed.
pub const INTERVALS: [u32; 16] = [
    15, 30, 60, 120, 180, 240, 360, 480, 720, 1440, 2880, 4320, 5760, 7200, 8640, 10080,
];
/// The shortest and longest time between background checks.
pub const INTERVAL_RANGE: std::ops::RangeInclusive<u32> = 15..=10080;
pub fn nearest_interval(minutes: i32) -> usize {
    nearest(&INTERVALS, u32::try_from(minutes).unwrap_or(0))
}
/// The stop in `stops` nearest to `value`.
pub fn nearest(stops: &[u32], value: u32) -> usize {
    stops
        .iter()
        .enumerate()
        .min_by_key(|(_, step)| step.abs_diff(value))
        .map_or(0, |(index, _)| index)
}

/// A time in the largest unit it's a whole number of: "15 minutes",
/// "36 hours", "1 week", "9 months" (of 30 days), "1 year".
pub fn minutes_text(minutes: u32) -> String {
    const UNITS: [(u32, &str); 6] = [
        (525_600, "year"),
        (43_200, "month"),
        (10_080, "week"),
        (1440, "day"),
        (60, "hour"),
        (1, "minute"),
    ];
    let minutes = minutes.max(1);
    let (size, unit) = UNITS
        .iter()
        .find(|(size, _)| minutes.is_multiple_of(*size))
        .copied()
        .unwrap_or((1, "minute"));
    let count = minutes / size;
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
