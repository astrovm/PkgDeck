//! Frontend-independent package identities and metadata. Versions are backend-defined.
use std::path::PathBuf;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    System,
    User { uid: u32 },
    Environment { path: PathBuf },
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PackageId {
    pub backend: String,
    pub name: String,
    pub architecture: String,
    pub scope: Scope,
    /// Source-specific repository identity, such as a Flatpak remote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    /// Native ref: installed Flatpaks include kind/name/architecture/branch;
    /// remote search offers omit the kind, which search metadata does not report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum UpdateAvailability {
    Unknown,
    Current,
    Available,
    /// The package manager has a newer candidate but keeps it out of its upgrade plan.
    KeptBack,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct Package {
    pub id: PackageId,
    pub display_name: String,
    pub summary: String,
    pub installed_version: Option<String>,
    pub candidate_version: Option<String>,
    /// Backends decide upgrade availability using their own version semantics.
    pub update: UpdateAvailability,
    /// Local icon file for installed packages, resolved without network
    /// access where the backend can provide one. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<PathBuf>,
    /// AppStream component ids (desktop-id stems) identifying the same
    /// application across managers, e.g. `org.mozilla.firefox` for the APT,
    /// Flatpak, and Snap Firefox builds. Display-only grouping key: writes
    /// always address exact backend identities. Empty when unknown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub component_ids: Vec<String>,
    /// Upstream homepages (raw URLs) identifying the same application
    /// across managers where AppStream has no entry, e.g. a CLI tool
    /// installed from both APT and Homebrew. Same display-only contract
    /// as component ids; normalized only while grouping. Empty when unknown.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub homepages: Vec<String>,
    /// Homebrew cask token that can take over this exact app copy
    /// (`brew install --cask --adopt`), set only by the macOS application
    /// inventory for allowlisted apps with no App Store receipt and no
    /// Homebrew owner. Installing that cask re-checks everything first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopt_with: Option<String>,
    /// When a release too new to install yet stops waiting, in seconds since
    /// 1970, under Wait for new releases (see [`crate::release_wait`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_until: Option<u64>,
}
impl Package {
    /// Whether this update is still too new. Read at the moment of asking,
    /// so a list kept from an earlier check doesn't hold it back for longer.
    pub fn waiting(&self) -> bool {
        self.waiting_with(crate::release_wait::now)
    }

    fn waiting_with(&self, now: impl FnOnce() -> u64) -> bool {
        self.waiting_until.is_some_and(|until| until > now())
    }
    /// Whether Update all and automatic updates may install this now.
    pub fn update_ready(&self) -> bool {
        self.installed_version.is_some()
            && self.update == UpdateAvailability::Available
            && !self.waiting()
    }
}
/// Search text matching shared by the sources that filter names
/// themselves: case-insensitive, and spaces, dashes, underscores and dots
/// are ignored, so `kde connect` finds `kde-connect` and `KDE Connect`.
pub fn search_matches(text: &str, query: &str) -> bool {
    fold_search_text(text).contains(&fold_search_text(query))
}
fn fold_search_text(text: &str) -> String {
    text.chars()
        .filter(|c| !SEARCH_SEPARATORS.contains(c))
        .flat_map(char::to_lowercase)
        .collect()
}
/// Characters that only split words in package names and search text.
pub const SEARCH_SEPARATORS: [char; 4] = [' ', '-', '_', '.'];
/// Normalize a homepage for grouping: case-insensitive, no scheme, no
/// `www.` prefix, no query/fragment, no trailing slash. Empty or
/// unparseable values are `None` so they never join unrelated rows.
pub fn normalize_homepage(url: &str) -> Option<String> {
    let url = url.trim().to_lowercase();
    let url = url.split(['?', '#']).next().unwrap_or("");
    let url = url.split("://").last().unwrap_or("");
    let url = url.trim_end_matches('/');
    let url = url.strip_prefix("www.").unwrap_or(url);
    (!url.is_empty()).then(|| url.to_owned())
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct PackageDetails {
    pub package: Package,
    pub description: String,
    pub homepage: Option<String>,
    pub dependencies: Vec<String>,
    /// The folder the app keeps its settings and files in, when it has one.
    #[serde(default)]
    pub data: Option<AppData>,
}

/// An app's own folder of settings and files, such as `~/.var/app/<id>`.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct AppData {
    pub folder: std::path::PathBuf,
    /// The folder with the home folder written as `~`.
    pub shown: String,
    /// How much it takes on disk.
    pub bytes: u64,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Search,
    Details,
    Installed,
    Install,
    Remove,
    Refresh,
    Upgrade,
    /// Discover and execute manager-native maintenance plans.
    Clean,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum CleanupKind {
    OrphanDependencies,
    PackageCache,
    /// A second copy of an app that's already installed.
    DuplicateCopy,
    /// Containers, images or devices nothing uses, which come back with a
    /// pull, a build or a download.
    Unused,
    /// What a build or an install made in a project: build folders and
    /// installed dependencies.
    BuildFiles,
    /// A Git worktree that is merged, clean, or already gone.
    Worktree,
    /// Data nothing uses right now but that may be the only copy, such as a
    /// container volume.
    Data,
}

impl CleanupKind {
    /// Whether `pkd clean --all` includes tasks of this kind. Data only
    /// goes by name there.
    pub fn in_clean_all(&self) -> bool {
        *self != Self::Data
    }
}

impl CleanupItem {
    /// Whether the task waits to be checked the first time it shows up:
    /// what may hold work or data, or doesn't come back on its own. Once
    /// checked, it's cleaned like any other.
    pub fn opt_in(&self) -> bool {
        matches!(
            self.kind,
            CleanupKind::Data | CleanupKind::OrphanDependencies | CleanupKind::DuplicateCopy
        ) || self.id.key == "stopped-containers"
    }
    /// Whether automatic cleaning can run this with nobody watching: a
    /// source that runs as the user, so it never asks for a password.
    /// Worktrees have their own switch.
    pub fn automatic(&self) -> bool {
        self.kind != CleanupKind::Worktree
            && crate::unattended::unattended(&self.id.backend)
                == crate::unattended::Unattended::User
    }
}

/// Remembered choices for batch and automatic cleanup. Individual cleanup
/// actions remain available for an explicit one-time removal.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct CleanupPreferences {
    pub excluded: Vec<CleanupId>,
    /// Opt-in tasks that were checked (see [`CleanupItem::opt_in`]).
    pub chosen: Vec<CleanupId>,
}
impl Default for CleanupPreferences {
    fn default() -> Self {
        Self {
            excluded: vec![CleanupId {
                backend: "dev-caches".into(),
                key: "sccache".into(),
            }],
            chosen: Vec::new(),
        }
    }
}
impl CleanupPreferences {
    /// Whether the task starts unchecked the first time it shows up: an
    /// opt-in one, or one left out by default, such as sccache.
    pub fn starts_unchecked(id: &CleanupId, opt_in: bool) -> bool {
        opt_in || Self::default().excluded.contains(id)
    }
    /// Whether the task is checked. An opt-in one only once it was.
    pub fn includes(&self, id: &CleanupId, opt_in: bool) -> bool {
        if opt_in {
            self.chosen.contains(id)
        } else {
            !self.excluded.contains(id)
        }
    }
    pub fn includes_item(&self, item: &CleanupItem) -> bool {
        self.includes(&item.id, item.opt_in())
    }
    pub fn set_included(&mut self, id: CleanupId, included: bool) {
        self.excluded.retain(|excluded| excluded != &id);
        self.chosen.retain(|chosen| chosen != &id);
        if included {
            self.chosen.push(id);
        } else {
            self.excluded.push(id);
        }
    }
}

/// One manager-native cleanup plan. `key` is a backend-defined fixed token,
/// never command text supplied by a frontend.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct CleanupId {
    pub backend: String,
    pub key: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq)]
pub struct CleanupItem {
    pub id: CleanupId,
    pub kind: CleanupKind,
    pub title: String,
    pub summary: String,
    /// Exact native dry-run output, bounded by the process layer. Frontends
    /// show it so users can inspect the plan before authorizing the write.
    pub preview: String,
    /// About how much disk space the task frees, when it can be told.
    #[serde(default)]
    pub bytes: Option<u64>,
    /// What it removes goes to the Trash, where it can be restored from.
    #[serde(default)]
    pub restorable: bool,
}

/// The same plan, whatever it frees: a cache grows while it is reviewed,
/// and that must not make the reviewed plan stale.
impl PartialEq for CleanupItem {
    fn eq(&self, other: &Self) -> bool {
        (
            &self.id,
            &self.kind,
            &self.title,
            &self.summary,
            &self.preview,
        ) == (
            &other.id,
            &other.kind,
            &other.title,
            &other.summary,
            &other.preview,
        )
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    Available,
    Unavailable(String),
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Refresh metadata only; never upgrades installed packages.
    Refresh {
        backend: String,
    },
    Install(PackageId),
    Remove(PackageId),
    Upgrade(PackageId),
    /// Upgrade every package managed by one backend in a single transaction.
    UpgradeAll {
        backend: String,
    },
    Clean(CleanupId),
}

/// A read-only APT solver result. The preview is retained verbatim so a
/// second simulation can reject any change before the privileged write.
#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub struct AptUpgradePlan {
    pub preview: String,
    pub upgrades: Vec<String>,
    pub installs: Vec<String>,
    pub removals: Vec<String>,
}

/// A manager-authored, read-only transaction plan for one exact operation.
/// Missing sizes or restart information remain unknown rather than guessed.
#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub struct TransactionPlan {
    pub operation: Operation,
    pub native_preview: String,
    pub changes: Vec<PlannedChange>,
    pub download_bytes: Option<u64>,
    pub disk_bytes: Option<i64>,
    pub restart_required: Option<bool>,
    /// The app already in place that this install hands to the manager
    /// instead of installing another copy. `None` for ordinary installs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adopts: Option<PathBuf>,
}

#[derive(serde::Serialize, Clone, Copy, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PlannedAction {
    Install,
    Remove,
    Upgrade,
}

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub struct PlannedChange {
    pub action: PlannedAction,
    pub name: String,
    pub installed_version: Option<String>,
    pub candidate_version: Option<String>,
}

impl AptUpgradePlan {
    pub fn summary(&self) -> String {
        fn section(label: &str, names: &[String]) -> String {
            if names.is_empty() {
                format!("{label}: none")
            } else {
                format!("{label} ({}): {}", names.len(), names.join(", "))
            }
        }
        [
            section("Update", &self.upgrades),
            section("Install", &self.installs),
            section("Remove", &self.removals),
        ]
        .join("\n")
    }
}

impl Operation {
    pub fn backend(&self) -> &str {
        match self {
            Self::Refresh { backend } | Self::UpgradeAll { backend } => backend,
            Self::Install(id) | Self::Remove(id) | Self::Upgrade(id) => &id.backend,
            Self::Clean(id) => &id.backend,
        }
    }
    pub fn capability(&self) -> Capability {
        match self {
            Self::Refresh { .. } => Capability::Refresh,
            Self::Install(_) => Capability::Install,
            Self::Remove(_) => Capability::Remove,
            Self::Upgrade(_) | Self::UpgradeAll { .. } => Capability::Upgrade,
            Self::Clean(_) => Capability::Clean,
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Progress {
    Message(String),
    Transfer {
        completed: u64,
        total: Option<u64>,
    },
    /// A step that changes several packages moved on to this one, named as
    /// its source names it (Homebrew's "==> Upgrading <name>", for one).
    Package(String),
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, Eq, PartialEq)]
pub struct OperationOutcome {
    /// A native write completed after cancellation was requested; it was not rolled back.
    pub cancellation_deferred: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct Selector {
    /// Exact backend package identifier, not its display name or a fuzzy search term.
    pub name: String,
    pub backend: Option<String>,
    pub architecture: Option<String>,
    pub scope: Option<Scope>,
}

/// Grouping keys for one package: AppStream component ids plus normalized
/// homepages, each in its own namespace so a stem can never collide with a
/// URL. Empty values are ignored so they never join unrelated rows.
fn app_keys(components: &[String], homepages: &[String]) -> Vec<String> {
    let mut keys: Vec<String> = components
        .iter()
        .filter(|id| !id.is_empty())
        .map(|id| format!("c:{id}"))
        .collect();
    keys.extend(
        homepages
            .iter()
            .filter_map(|url| normalize_homepage(url))
            .map(|url| format!("h:{url}")),
    );
    keys
}
/// Installed backends keyed by grouping key (see [`app_keys`]).
fn installed_component_backends(
    packages: &[Package],
) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
    let mut index = std::collections::BTreeMap::new();
    for package in packages {
        if package.installed_version.is_none() {
            continue;
        }
        for key in app_keys(&package.component_ids, &package.homepages) {
            index
                .entry(key)
                .or_insert_with(std::collections::BTreeSet::new)
                .insert(package.id.backend.clone());
        }
    }
    index
}
fn backends_sharing(
    components: &[String],
    homepages: &[String],
    backend: &str,
    index: &std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
) -> Vec<String> {
    let mut backends = std::collections::BTreeSet::new();
    for key in app_keys(components, homepages) {
        if let Some(set) = index.get(&key) {
            for other in set {
                if other != backend {
                    backends.insert(other.clone());
                }
            }
        }
    }
    backends.into_iter().collect()
}
/// Best-match-first ordering for search results, shared by the terminal
/// frontends (the GUI ranks in QML for live keystrokes; same rule, see
/// Browser.qml relevanceScore): exact name, name prefix, name substring,
/// summary prefix, summary substring, then the rest. Display names and
/// Flatpak app-id suffixes count as exact matches. Unverifiable offers
/// (no version either way) sink below verified rows, and name/source
/// ties break deterministically. Display-only: engine order is untouched.
pub fn rank_search_matches(packages: &mut [Package], query: &str) {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return;
    }
    // Keys are built once per package: a short query can match tens of
    // thousands, and lower-casing inside every comparison dominated.
    packages.sort_by_cached_key(|package| {
        (
            unverified_search_offer(package),
            score(package, &query),
            package.id.name.clone(),
            package.id.backend.clone(),
        )
    });
}
/// Starts the reference of a Flatpak offered in an installation that doesn't
/// have its repository yet: installing it adds that repository there too.
pub const FLATPAK_NEW_REMOTE: &str = "new-remote:";
/// Explicit-install placeholders are not catalog matches and must not be
/// advertised by GUI/CLI search. An empty native version is still metadata.
pub fn unverified_search_offer(package: &Package) -> bool {
    package.installed_version.is_none() && package.candidate_version.is_none()
}
/// A version a source reported, or `None` when it is missing or empty.
pub fn known_version(version: Option<&str>) -> Option<&str> {
    version.filter(|version| !version.is_empty())
}
/// True when an update keeps the same known version: the source rebuilt
/// it, as Flathub does with a new build of an app.
pub fn is_rebuild(installed: Option<&str>, candidate: Option<&str>) -> bool {
    matches!(
        (known_version(installed), known_version(candidate)),
        (Some(old), Some(new)) if old == new
    )
}
fn score(package: &Package, query: &str) -> u8 {
    let name = package.id.name.to_lowercase();
    let summary = package.summary.to_lowercase();
    if name == query
        || package.display_name.to_lowercase() == query
        || (package.id.backend == "flatpak" && name.rsplit('.').next() == Some(query))
    {
        0
    } else if name.starts_with(query) {
        1
    } else if name.contains(query) {
        2
    } else if summary.starts_with(query) {
        3
    } else if summary.contains(query) {
        4
    } else {
        5
    }
}
/// Sorted backend ids, other than `id`'s own backend, with an installed
/// package sharing one of its AppStream component ids or normalized
/// homepages. Only installed packages group: remote catalog entries never
/// join, and a backend with several matching packages is listed once.
/// Display-only: selection and writes always address exact identities,
/// never groups.
pub fn same_app_sources(packages: &[Package], id: &PackageId) -> Vec<String> {
    let Some(package) = packages.iter().find(|package| package.id == *id) else {
        return vec![];
    };
    let index = installed_component_backends(packages);
    backends_sharing(
        &package.component_ids,
        &package.homepages,
        &id.backend,
        &index,
    )
}
/// Per-row `same_app_sources` for a whole report, sharing one inverted index.
pub fn same_app_sources_all(packages: &[Package]) -> Vec<Vec<String>> {
    let index = installed_component_backends(packages);
    packages
        .iter()
        .map(|package| {
            backends_sharing(
                &package.component_ids,
                &package.homepages,
                &package.id.backend,
                &index,
            )
        })
        .collect()
}

/// Stable display-group key for each package. A key is returned only when it
/// links installed packages from more than one backend; callers can therefore
/// group related rows without changing their exact package identities.
pub fn same_app_group_keys_all(packages: &[Package]) -> Vec<Option<String>> {
    same_app_group_keys_with(packages, std::mem::drop)
}

fn same_app_group_keys_with(
    packages: &[Package],
    mut on_pass: impl FnMut(usize),
) -> Vec<Option<String>> {
    let index = installed_component_backends(packages);
    let mut labels: std::collections::BTreeMap<String, String> = index
        .iter()
        .filter(|(_, backends)| backends.len() > 1)
        .map(|(key, _)| (key.clone(), key.clone()))
        .collect();
    // A package carrying both a component id and a homepage joins those
    // namespaces. Propagate the smallest key until transitive links settle.
    // A minimum can travel at least one link per pass. No path has as
    // many links as there are distinct keys, even with cycles.
    for pass in 0..labels.len() {
        on_pass(pass);
        let mut changed = false;
        for package in packages {
            let keys: Vec<_> = app_keys(&package.component_ids, &package.homepages)
                .into_iter()
                .filter(|key| labels.contains_key(key))
                .collect();
            let Some(label) = keys.iter().filter_map(|key| labels.get(key)).min().cloned() else {
                continue;
            };
            for key in keys {
                if labels.get(&key).is_some_and(|current| current > &label) {
                    labels.insert(key, label.clone());
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    packages
        .iter()
        .map(|package| {
            package.installed_version.as_ref()?;
            app_keys(&package.component_ids, &package.homepages)
                .into_iter()
                .filter_map(|key| labels.get(&key).cloned())
                .min()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn package(backend: &str, name: &str, installed: bool, components: &[&str]) -> Package {
        Package {
            id: PackageId {
                backend: backend.into(),
                name: name.into(),
                architecture: "amd64".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            },
            display_name: name.into(),
            summary: String::new(),
            installed_version: installed.then(|| "1".into()),
            candidate_version: Some("2".into()),
            update: UpdateAvailability::Available,
            icon: None,
            component_ids: components.iter().map(ToString::to_string).collect(),
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        }
    }
    #[test]
    fn a_rebuild_keeps_the_same_known_version() {
        assert_eq!(known_version(Some("")), None);
        assert_eq!(known_version(Some("1")), Some("1"));
        assert!(is_rebuild(Some("2.1.0"), Some("2.1.0")));
        for (installed, candidate) in [
            (Some("1"), Some("2")),
            (Some(""), Some("")),
            (None, None),
            (Some("1"), None),
            (None, Some("1")),
        ] {
            assert!(
                !is_rebuild(installed, candidate),
                "{installed:?} {candidate:?}"
            );
        }
    }
    fn firefox_id() -> PackageId {
        PackageId {
            backend: "apt".into(),
            name: "firefox".into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        }
    }
    #[test]
    fn same_app_groups_installed_packages_by_component() {
        let packages = vec![
            package("apt", "firefox", true, &["firefox"]),
            package(
                "flatpak",
                "org.mozilla.firefox",
                true,
                &["org.mozilla.firefox", "firefox"],
            ),
            package("snap", "firefox", true, &["firefox"]),
            package("apt", "unrelated", true, &["unrelated"]),
        ];
        assert_eq!(
            same_app_sources(&packages, &firefox_id()),
            vec!["flatpak".to_string(), "snap".to_string()]
        );
    }
    #[test]
    fn same_app_ignores_remote_same_backend_and_unknown() {
        let packages = vec![
            package("apt", "firefox", true, &["firefox"]),
            // Remote catalog entries never join a group.
            package("flatpak", "org.mozilla.firefox", false, &["firefox"]),
            // A second apt row is the same backend, not another source.
            package("apt", "firefox-esr", true, &["firefox"]),
            // No shared component id.
            package("snap", "chromium", true, &["chromium"]),
        ];
        assert!(same_app_sources(&packages, &firefox_id()).is_empty());
        // Unknown identities and component-less packages group with nothing.
        assert!(same_app_sources(
            &packages,
            &PackageId {
                backend: "apt".into(),
                name: "missing".into(),
                architecture: "amd64".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            }
        )
        .is_empty());
        assert!(same_app_sources(
            &packages,
            &PackageId {
                backend: "snap".into(),
                name: "chromium".into(),
                architecture: "amd64".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            }
        )
        .is_empty());
    }
    #[test]
    fn rank_search_matches_orders_exact_prefix_substring_summary() {
        fn row(name: &str, summary: &str) -> Package {
            let mut package = package("apt", name, false, &[]);
            package.summary = summary.into();
            package.candidate_version = Some("1".into());
            package
        }
        let mut packages = vec![
            row("unrelated", "nothing in common"),
            row("yyy", "a campfire tool"),
            row("zzz", "fire starter"),
            row("x-fire-helper", "helper"),
            row("firefox", "browser"),
            row("fire", "exact"),
        ];
        rank_search_matches(&mut packages, "fire");
        let names: Vec<_> = packages.iter().map(|p| p.id.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "fire",
                "firefox",
                "x-fire-helper",
                "zzz",
                "yyy",
                "unrelated"
            ]
        );
        // Empty queries keep engine order.
        let mut same = packages.clone();
        rank_search_matches(&mut same, "   ");
        assert_eq!(same, packages);
    }
    #[test]
    fn search_compares_app_sources_before_plugins() {
        let mut packages = vec![
            package("apt", "player-plugin", true, &[]),
            package("flatpak", "org.example.Player", true, &[]),
            package("apt", "player", true, &[]),
            package("snap", "player", true, &[]),
        ];
        rank_search_matches(&mut packages, "player");
        assert_eq!(packages[3].id.name, "player-plugin");
        assert_eq!(
            packages[..3]
                .iter()
                .map(|p| p.id.backend.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            ["apt", "flatpak", "snap"].into_iter().collect()
        );
    }

    #[test]
    fn only_flatpaks_use_the_last_part_of_the_id_as_an_exact_match() {
        let mut renamed = package("apt", "renamed-tool", true, &[]);
        renamed.display_name = "Player".into();
        let mut rows = [
            package("flatpak", "org.example.Animation", true, &[]),
            package("apt", "other.Player", true, &[]),
            package("apt", "player-editor", true, &[]),
            renamed,
            package("flatpak", "org.example.Player", true, &[]),
        ];
        rank_search_matches(&mut rows, "player");
        assert_eq!(
            rows.map(|row| row.id.name),
            [
                "org.example.Player",
                "renamed-tool",
                "player-editor",
                "other.Player",
                "org.example.Animation"
            ]
        );
    }

    #[test]
    fn rank_search_matches_sinks_unverified_guesses() {
        let mut guess = package("npm", "fire", false, &[]);
        guess.candidate_version = None;
        let mut real = package("apt", "zzz", false, &[]);
        real.summary = "fire starter".into();
        real.candidate_version = Some("1".into());
        let mut packages = vec![guess, real];
        rank_search_matches(&mut packages, "fire");
        assert_eq!(packages[0].id.backend, "apt");
        assert_eq!(packages[1].id.backend, "npm");
    }
    #[test]
    fn search_ignores_case_and_word_separators() {
        for query in [
            "kde connect",
            "KDE-Connect",
            "kde_connect",
            "kdeconnect",
            "de co",
        ] {
            assert!(search_matches("kde-connect", query), "{query}");
            assert!(search_matches("KDE Connect", query), "{query}");
        }
        assert!(search_matches("github.com/x/tool", "githubcom"));
        assert!(!search_matches("kde-connect", "kde connected"));
        assert!(search_matches("anything", ""));
    }
    #[test]
    fn normalize_homepage_strips_scheme_www_and_trailing_slash() {
        assert_eq!(
            normalize_homepage("https://github.com/sharkdp/bat/"),
            Some("github.com/sharkdp/bat".into())
        );
        assert_eq!(
            normalize_homepage("http://www.libreoffice.org/discover/writer/"),
            Some("libreoffice.org/discover/writer".into())
        );
        assert_eq!(
            normalize_homepage("https://gnu.org/software/libidn/#libidn2"),
            Some("gnu.org/software/libidn".into())
        );
        assert_eq!(normalize_homepage(""), None);
        assert_eq!(normalize_homepage("   "), None);
        assert_eq!(normalize_homepage("https://"), None);
    }
    #[test]
    fn same_app_groups_by_shared_homepage() {
        let mut apt = package("apt", "bat", true, &[]);
        apt.homepages = vec!["https://github.com/sharkdp/bat".into()];
        let mut brew = package("homebrew", "bat", true, &[]);
        brew.homepages = vec!["https://github.com/sharkdp/bat/".into()];
        let mut other = package("apt", "other", true, &[]);
        other.homepages = vec!["https://example.invalid/other".into()];
        let packages = vec![apt, brew, other];
        let apt_id = PackageId {
            backend: "apt".into(),
            name: "bat".into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        };
        // Trailing-slash variants still match after normalization.
        assert_eq!(
            same_app_sources(&packages, &apt_id),
            vec!["homebrew".to_string()]
        );
        // Components and homepages union: either key groups.
        let mut snap = package("snap", "bat", true, &["bat"]);
        snap.homepages = vec!["https://github.com/sharkdp/bat".into()];
        let mut packages = packages;
        packages.push(snap);
        assert_eq!(
            same_app_sources(&packages, &apt_id),
            vec!["homebrew".to_string(), "snap".to_string()]
        );
        let groups = same_app_group_keys_all(&packages);
        assert!(groups[0].is_some());
        assert_eq!(groups[0], groups[1]);
        assert_eq!(groups[0], groups[3]);
        assert_eq!(groups[2], None);
    }
    #[test]
    fn linked_groups_settle_on_their_smallest_key() {
        // "c:b" links apt and flatpak; "c:a" links snap and npm; one flatpak
        // row carries both, so every row ends up in the "c:a" group.
        let packages = vec![
            package("apt", "one", true, &["b"]),
            package("flatpak", "two", true, &["b", "a"]),
            package("snap", "three", true, &["a"]),
            package("npm", "four", true, &["a"]),
            package("cargo", "remote", false, &["unshared"]),
        ];
        let groups = same_app_group_keys_all(&packages);
        assert_eq!(&groups[..4], vec![Some("c:a".to_string()); 4]);
        assert_eq!(groups[4], None);
        assert!(same_app_sources_all(&packages)[4].is_empty());
    }

    #[test]
    fn app_grouping_reaches_across_a_chain_but_does_not_recheck_stable_groups() {
        assert!(same_app_group_keys_all(&[]).is_empty());
        let no_group = [
            package("apt", "standalone", true, &["id"]),
            package("flatpak", "not-installed", false, &["id"]),
        ];
        assert_eq!(same_app_group_keys_all(&no_group), [None, None]);
        let chain = [
            package("flatpak", "cd", true, &["org.example.C", "org.example.D"]),
            package("snap", "bc", true, &["org.example.B", "org.example.C"]),
            package("homebrew", "ab", true, &["org.example.A", "org.example.B"]),
            package("dnf", "a", true, &["org.example.A"]),
            package("cargo", "d", true, &["org.example.D"]),
        ];
        let group_keys = same_app_group_keys_all(&chain);
        let first = group_keys[0]
            .as_ref()
            .expect("the linked apps have one group");
        assert!(group_keys.iter().all(|key| key.as_ref() == Some(first)));
        let separate = [
            package("flatpak", "first", true, &["org.example.First"]),
            package("apt", "first", true, &["org.example.First"]),
            package("flatpak", "second", true, &["org.example.Second"]),
            package("apt", "second", true, &["org.example.Second"]),
        ];
        let mut passes = 0;
        let stable = same_app_group_keys_with(&separate, |_| passes += 1);
        assert_eq!(passes, 1, "stable independent groups need only one scan");
        assert!(stable.iter().all(Option::is_some));
        assert_eq!(stable[0], stable[1]);
        assert_eq!(stable[2], stable[3]);
        assert_ne!(stable[0], stable[2]);
    }

    #[test]
    fn an_update_is_no_longer_waiting_at_its_deadline() {
        let mut row = package("apt", "fixture", true, &[]);
        row.update = UpdateAvailability::Available;
        row.waiting_until = Some(100);
        assert!(row.waiting_with(|| 99));
        assert!(!row.waiting_with(|| 100));
        assert!(!row.waiting_with(|| 101));
        let reads = std::cell::Cell::new(0);
        let now = || {
            reads.set(reads.get() + 1);
            0
        };
        row.waiting_until = Some(0);
        assert!(!row.waiting_with(now));
        row.waiting_until = None;
        assert!(!row.waiting_with(now));
        assert_eq!(reads.get(), 1, "there is no deadline to check");
        assert!(row.update_ready());
    }
    #[test]
    fn empty_component_stems_never_group() {
        let packages = vec![
            package("apt", "one", true, &[""]),
            package("flatpak", "two", true, &[""]),
        ];
        assert!(same_app_sources(
            &packages,
            &PackageId {
                backend: "apt".into(),
                name: "one".into(),
                architecture: "amd64".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            }
        )
        .is_empty());
        assert!(same_app_sources_all(&packages).iter().all(Vec::is_empty));
    }

    #[test]
    fn what_may_hold_work_waits_to_be_checked_and_automatic_skips_the_password() {
        let item = |backend: &str, key: &str, kind: CleanupKind| CleanupItem {
            id: CleanupId {
                backend: backend.into(),
                key: key.into(),
            },
            kind,
            title: "Task".into(),
            summary: String::new(),
            preview: String::new(),
            bytes: Some(1),
            restorable: false,
        };
        let volumes = item("docker", "unused-volumes", CleanupKind::Data);
        let containers = item("docker", "stopped-containers", CleanupKind::Unused);
        let orphans = item("homebrew", "autoremove", CleanupKind::OrphanDependencies);
        let copy = item(
            "appimage",
            "/home/me/App.AppImage",
            CleanupKind::DuplicateCopy,
        );
        for unattended in [
            item("dev-caches", "cargo", CleanupKind::PackageCache),
            item("projects", "build:/home/me/app", CleanupKind::BuildFiles),
            item("docker", "unused-images", CleanupKind::Unused),
            item("homebrew", "cleanup", CleanupKind::PackageCache),
            volumes.clone(),
            containers.clone(),
            orphans.clone(),
            copy.clone(),
        ] {
            assert!(unattended.automatic(), "{unattended:?}");
        }
        for watched in [
            // Worktrees have their own switch.
            item("projects", "worktrees:/home/me/app", CleanupKind::Worktree),
            // System managers ask for a password.
            item("apt", "clean", CleanupKind::PackageCache),
            item("fwupd", "cache", CleanupKind::PackageCache),
        ] {
            assert!(!watched.automatic(), "{watched:?}");
        }
        for opt_in in [&volumes, &containers, &orphans, &copy] {
            assert!(opt_in.opt_in(), "{opt_in:?}");
        }
        assert!(!item("docker", "unused-images", CleanupKind::Unused).opt_in());
        assert!(!item("projects", "worktrees:/a", CleanupKind::Worktree).opt_in());
        let choices = CleanupPreferences::default();
        assert!(!choices.includes_item(&volumes));
        assert!(choices.includes_item(&item("docker", "unused-images", CleanupKind::Unused)));
        let sccache = item("dev-caches", "sccache", CleanupKind::PackageCache);
        let images = item("docker", "unused-images", CleanupKind::Unused);
        for (row, unchecked) in [(&volumes, true), (&sccache, true), (&images, false)] {
            assert_eq!(
                CleanupPreferences::starts_unchecked(&row.id, row.opt_in()),
                unchecked
            );
        }
        // The command line still takes data by name only.
        assert!(!CleanupKind::Data.in_clean_all());
        assert!(CleanupKind::Worktree.in_clean_all());
        // How much a plan frees may change; the plan itself doesn't.
        let mut grown = item("dev-caches", "cargo", CleanupKind::PackageCache);
        grown.bytes = Some(2);
        assert_eq!(
            grown,
            item("dev-caches", "cargo", CleanupKind::PackageCache)
        );
        grown.preview = "Other".into();
        assert_ne!(
            grown,
            item("dev-caches", "cargo", CleanupKind::PackageCache)
        );
    }
    #[test]
    fn cleanup_preferences_round_trip_and_preserve_other_task_choices() {
        for source in ["dev-caches", "projects"] {
            for key in ["sccache", "cargo", "worktrees:/fake/project"] {
                for enabled in [false, true] {
                    let mut choices = CleanupPreferences::default();
                    let target = CleanupId {
                        backend: source.into(),
                        key: key.into(),
                    };
                    let other = CleanupId {
                        backend: "fixture".into(),
                        key: "keep".into(),
                    };
                    choices.set_included(target.clone(), enabled);
                    choices.set_included(target.clone(), enabled);
                    for opt_in in [false, true] {
                        assert_eq!(choices.includes(&target, opt_in), enabled);
                    }
                    assert!(choices.includes(&other, false));
                    assert!(!choices.includes(&other, true));
                    assert_eq!(
                        choices.excluded.iter().filter(|id| *id == &target).count(),
                        usize::from(!enabled)
                    );
                    assert_eq!(
                        choices.chosen.iter().filter(|id| *id == &target).count(),
                        usize::from(enabled)
                    );
                    let read: CleanupPreferences =
                        serde_json::from_str(&serde_json::to_string(&choices).unwrap()).unwrap();
                    assert_eq!(read, choices);
                }
            }
        }
        let old: CleanupPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(old, CleanupPreferences::default());
        // Source switches are gone; a saved one is dropped, not an error.
        let saved: CleanupPreferences =
            serde_json::from_str(r#"{"excluded":[],"disabled_sources":["apt"]}"#).unwrap();
        let cache = CleanupId {
            backend: "apt".into(),
            key: "cache".into(),
        };
        assert!(saved.includes(&cache, false));
        // Settings from before opt-in tasks leave them unchecked.
        assert!(!saved.includes(&cache, true));
    }
}
