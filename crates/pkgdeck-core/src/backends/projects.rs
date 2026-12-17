//! Old projects: what builds and installs made in projects nobody changed
//! for a while (Rust `target`, Gradle `build`, `node_modules` and the
//! like), and Git worktrees that are done with. Projects are found under the
//! folders in [`ProjectSettings`], the home folder unless changed.
use super::*;
use crate::{disk, hold::Toolchain, host::Host};
use dev_caches::{not_while_building, shown};
use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    time::{Duration, SystemTime},
};

const CAPABILITIES: &[Capability] = &[Capability::Clean];
/// How deep under a folder projects are looked for.
const MAX_DEPTH: usize = 12;
/// Files that make a folder a project even without Git.
const MARKERS: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "pom.xml",
    "CMakeLists.txt",
    "Package.swift",
    "pubspec.yaml",
    "build.zig",
    "go.mod",
    "pyproject.toml",
];
const GRADLE: &[&str] = &[
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
];

/// Which local files keep a finished worktree from being cleaned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeProtection {
    #[default]
    AnyLocalFiles,
    UncommittedChanges,
    EditedTrackedFiles,
}

impl WorktreeProtection {
    pub const ALL: [Self; 3] = [
        Self::AnyLocalFiles,
        Self::UncommittedChanges,
        Self::EditedTrackedFiles,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::AnyLocalFiles => "Always keep",
            Self::UncommittedChanges => "Keep if files are new or edited",
            Self::EditedTrackedFiles => "Keep only if files are edited",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Self::AnyLocalFiles => "Safest. Keeps everything",
            Self::UncommittedChanges => "Loses ignored files, like .env",
            Self::EditedTrackedFiles => "Loses new and ignored files, like .env",
        }
    }
    /// `git status` arguments that list what this choice keeps. Submodules
    /// are always looked at, whatever `.gitmodules` says.
    fn status_args(self) -> &'static [&'static str] {
        match self {
            Self::AnyLocalFiles => &[
                "status",
                "--porcelain",
                "--ignore-submodules=none",
                "--untracked-files=all",
                "--ignored",
            ],
            Self::UncommittedChanges => &[
                "status",
                "--porcelain",
                "--ignore-submodules=none",
                "--untracked-files=all",
            ],
            // New files in a submodule don't count either.
            Self::EditedTrackedFiles => &[
                "status",
                "--porcelain",
                "--ignore-submodules=untracked",
                "--untracked-files=no",
            ],
        }
    }
    /// What a worktree has that this choice keeps, as the end of a sentence.
    fn kept_files(self) -> &'static str {
        match self {
            Self::AnyLocalFiles => "local files",
            Self::UncommittedChanges => "new or edited files",
            Self::EditedTrackedFiles => "edited files",
        }
    }
}

/// A week, the time without changes that makes a project old by default.
pub const DEFAULT_HOURS: u32 = 7 * 24;

/// Where to look for old projects and which worktrees to keep.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "SavedSettings")]
pub struct ProjectSettings {
    pub folders: Vec<PathBuf>,
    /// How long without changes makes a project, or a model nobody used,
    /// old.
    pub hours: u32,
    pub worktree_protection: WorktreeProtection,
}

/// Settings as saved, by this version or one that counted in days.
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct SavedSettings {
    folders: Vec<PathBuf>,
    hours: Option<u32>,
    days: Option<u32>,
    worktree_protection: WorktreeProtection,
}
impl From<SavedSettings> for ProjectSettings {
    fn from(saved: SavedSettings) -> Self {
        Self {
            folders: saved.folders,
            hours: saved
                .hours
                .or_else(|| saved.days.map(|days| days.saturating_mul(24)))
                .unwrap_or(DEFAULT_HOURS),
            worktree_protection: saved.worktree_protection,
        }
    }
}

impl ProjectSettings {
    /// The home folder, and a week.
    pub fn defaults(host: &Host) -> Self {
        Self {
            folders: home(host).into_iter().collect(),
            hours: DEFAULT_HOURS,
            worktree_protection: WorktreeProtection::default(),
        }
    }
    /// How long ago is too long ago.
    pub fn cutoff(&self) -> SystemTime {
        SystemTime::now() - Duration::from_secs(u64::from(self.hours) * 3600)
    }
    /// `~/.config/pkgdeck/clean.json`, or under `XDG_CONFIG_HOME`.
    pub fn path(host: &Host) -> Option<PathBuf> {
        let config = host
            .var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home(host).map(|home| home.join(".config")))?;
        Some(config.join("pkgdeck/clean.json"))
    }
    /// The saved settings, or the defaults when there are none or they
    /// can't be read. Relative folders and parent traversals are dropped.
    pub fn load(host: &Host) -> Self {
        let saved = Self::path(host)
            .and_then(|path| fs::read(path).ok())
            .and_then(|text| serde_json::from_slice::<Self>(&text).ok());
        match saved {
            Some(mut settings) => {
                settings.folders.retain(|folder| {
                    folder.is_absolute()
                        && !folder
                            .components()
                            .any(|part| matches!(part, std::path::Component::ParentDir))
                });
                settings
            }
            None => Self::defaults(host),
        }
    }
    /// Adds `folder` to look in, unless it is there already.
    pub fn add_folder(&mut self, folder: PathBuf) {
        if !self.folders.contains(&folder) {
            self.folders.push(folder);
        }
    }
    pub fn save(&self, host: &Host) -> std::io::Result<()> {
        let path = Self::path(host)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no home folder"))?;
        fs::create_dir_all(path.parent().unwrap_or(Path::new("/")))?;
        let text = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.new");
        fs::write(&temporary, text)?;
        fs::rename(temporary, path)
    }
}
impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            folders: vec![],
            hours: DEFAULT_HOURS,
            worktree_protection: WorktreeProtection::default(),
        }
    }
}

fn home(host: &Host) -> Option<PathBuf> {
    host.var("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
}

pub struct Projects {
    host: Host,
    settings: Option<ProjectSettings>,
    /// Whether the macOS privacy rules hold: app bundles are not projects,
    /// and `Desktop`, `Documents` and `Downloads` in the home folder are
    /// read only when the user selects them.
    mac: bool,
}

/// A project found on disk: its folder, the build folders in it, and when
/// one of its own files last changed.
#[derive(Debug)]
struct Project {
    root: PathBuf,
    /// Its own repository, with a `.git` folder (a worktree has a file).
    repository: bool,
    folders: Vec<PathBuf>,
    newest: SystemTime,
}

/// A linked worktree that can go: merged and unchanged, or already gone.
#[derive(Debug, PartialEq)]
struct Worktree {
    path: PathBuf,
    /// The folder is gone; `git worktree prune` forgets it.
    missing: bool,
    branch: Option<String>,
}

/// Whether files named `names` make their folder a project.
fn marked(names: &BTreeSet<String>) -> bool {
    MARKERS.iter().any(|marker| names.contains(*marker)) || names.iter().any(|name| dotnet(name))
}
fn dotnet(name: &str) -> bool {
    [".csproj", ".fsproj", ".vbproj"]
        .iter()
        .any(|end| name.ends_with(end))
}

/// Whether the folder `name`, next to `siblings`, is something a build or an
/// install made and makes again.
fn build_folder(name: &str, siblings: &BTreeSet<String>) -> bool {
    let has = |file: &str| siblings.contains(file);
    let gradle = GRADLE.iter().any(|file| has(file));
    match name {
        "target" => has("Cargo.toml") || has("pom.xml"),
        "node_modules" | ".next" | ".nuxt" | ".svelte-kit" | ".turbo" | ".parcel-cache"
        | ".angular" => has("package.json"),
        "build" => gradle || has("pubspec.yaml"),
        ".gradle" | ".cxx" => gradle,
        ".dart_tool" => has("pubspec.yaml"),
        ".build" => has("Package.swift"),
        "zig-cache" | ".zig-cache" | "zig-out" => has("build.zig"),
        "obj" | "bin" => siblings.iter().any(|file| dotnet(file)),
        _ => false,
    }
}

/// The builds that may use what is in `dirs`: the ones their project files
/// name, and native builds, which could be any project's.
fn builds_using<'a>(dirs: impl IntoIterator<Item = &'a Path>) -> Vec<Toolchain> {
    let mut builds = BTreeSet::from([Toolchain::Native]);
    for dir in dirs {
        let names: BTreeSet<String> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        let has = |file: &str| names.contains(file);
        let named: [(bool, &[Toolchain]); 7] = [
            (has("Cargo.toml"), &[Toolchain::Rust]),
            (GRADLE.iter().any(|file| has(file)), &[Toolchain::Gradle]),
            (has("pom.xml"), &[Toolchain::Maven]),
            (has("go.mod"), &[Toolchain::Go]),
            (has("Package.swift"), &[Toolchain::Apple]),
            // Flutter builds with Gradle for Android and Xcode for Apple.
            (has("pubspec.yaml"), &[Toolchain::Gradle, Toolchain::Apple]),
            (names.iter().any(|name| dotnet(name)), &[Toolchain::Dotnet]),
        ];
        for (_, toolchains) in named.into_iter().filter(|(found, _)| *found) {
            builds.extend(toolchains);
        }
    }
    builds.into_iter().collect()
}

/// Finds projects under one folder.
struct Walk<'a> {
    cancel: &'a Cancellation,
    /// The home folder, whose `Library` is never looked into. On macOS,
    /// protected home folders require selecting them as scan roots.
    home: Option<PathBuf>,
    /// Whether the macOS privacy rules hold.
    mac: bool,
    device: u64,
    projects: Vec<Project>,
}

fn in_app_bundle(path: &Path) -> bool {
    path.ancestors().any(|parent| {
        parent
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("app"))
    })
}

impl Walk<'_> {
    fn visit(&mut self, dir: &Path, depth: usize, owner: Option<usize>) {
        // App bundles can contain package.json and other project markers.
        // Their dependencies belong to the installed app, never to cleanup.
        if self.mac && in_app_bundle(dir) {
            return;
        }
        if self.cancel.requested() {
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let entries: Vec<_> = entries
            .flatten()
            .filter_map(|entry| {
                Some((
                    entry.file_name().into_string().ok()?,
                    entry.file_type().ok()?,
                ))
            })
            .collect();
        let names: BTreeSet<String> = entries.iter().map(|(name, _)| name.clone()).collect();
        // Folders that tools mark as theirs: Cargo's, CMake's.
        if let Some(owner) = owner {
            if names.contains("CACHEDIR.TAG") || names.contains("CMakeCache.txt") {
                self.projects[owner].folders.push(dir.to_owned());
                return;
            }
        }
        let owner = if names.contains(".git") || (owner.is_none() && marked(&names)) {
            self.projects.push(Project {
                root: dir.to_owned(),
                repository: dir.join(".git").is_dir(),
                folders: vec![],
                newest: SystemTime::UNIX_EPOCH,
            });
            Some(self.projects.len() - 1)
        } else {
            owner
        };
        for (name, kind) in entries {
            let path = dir.join(&name);
            if kind.is_file() {
                if let Some(owner) = owner {
                    // A missing file leaves the time alone. `newest` starts at
                    // the epoch and only moves forward, so the epoch is a no-op.
                    let changed = fs::symlink_metadata(&path)
                        .and_then(|metadata| metadata.modified())
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    let project = &mut self.projects[owner];
                    project.newest = project.newest.max(changed);
                }
                continue;
            }
            if !kind.is_dir() {
                continue;
            }
            if let Some(owner) = owner.filter(|_| build_folder(&name, &names)) {
                self.projects[owner].folders.push(path);
                continue;
            }
            let in_home = self.home.as_deref() == Some(dir);
            let library = in_home && name == "Library";
            // A broad scan must not trigger TCC dialogs just by visiting
            // the home folder. Explicitly selected roots still work.
            let protected = self.mac
                && in_home
                && matches!(name.as_str(), "Desktop" | "Documents" | "Downloads");
            if name.starts_with('.') || library || protected || depth >= MAX_DEPTH {
                continue;
            }
            // Other disks, such as network shares, stay out of it.
            if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.dev() == self.device) {
                self.visit(&path, depth + 1, owner);
            }
        }
    }
}

/// Projects under `folder`, and when each last changed.
fn projects_in(
    folder: &Path,
    home: Option<PathBuf>,
    mac: bool,
    cancel: &Cancellation,
) -> Vec<Project> {
    if folder
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return vec![];
    }
    let home = if mac {
        let Ok(resolved) = fs::canonicalize(folder) else {
            return vec![];
        };
        if in_app_bundle(&resolved) {
            return vec![];
        }
        // Map the real home back into the selected path spelling. This also
        // recognizes a symlink to the home folder without changing item keys.
        home.and_then(|home| fs::canonicalize(home).ok())
            .and_then(|home| {
                home.strip_prefix(&resolved)
                    .ok()
                    .map(|relative| folder.join(relative))
            })
    } else {
        home
    };
    let Ok(metadata) = fs::metadata(folder) else {
        return vec![];
    };
    let mut walk = Walk {
        cancel,
        home,
        mac,
        device: metadata.dev(),
        projects: vec![],
    };
    walk.visit(folder, 0, None);
    // The same order on every look, so a plan reads the same.
    for project in &mut walk.projects {
        project.folders.sort();
    }
    walk.projects
}

/// How long ago `newest` was, in words that stay the same for a while.
fn age(newest: SystemTime, now: SystemTime) -> String {
    format!("Unchanged for {}", how_long(newest, now))
}

/// The time since `then`, in rough steps: "a few hours", "3 weeks".
pub(super) fn how_long(then: SystemTime, now: SystemTime) -> String {
    let days = now.duration_since(then).unwrap_or_default().as_secs() / 86_400;
    let (count, unit) = match days {
        0 => return "a few hours".into(),
        1..=6 => return "a few days".into(),
        7..=59 => (days / 7, "week"),
        60..=729 => (days / 30, "month"),
        _ => (days / 365, "year"),
    };
    let plural = if count == 1 { "" } else { "s" };
    let count = if count == 1 {
        "a".to_owned()
    } else {
        count.to_string()
    };
    format!("{count} {unit}{plural}")
}

/// How deep in the cache folder Cargo's build output is looked for.
const CACHE_DEPTH: usize = 6;

/// The folder programs keep their caches in.
fn cache_root(host: &Host) -> Option<PathBuf> {
    let home = home(host)?;
    if cfg!(target_os = "macos") {
        return Some(home.join("Library/Caches"));
    }
    Some(
        host.var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".cache")),
    )
}

/// The cache tag in `dir`, which says which tool made it.
fn cache_tag(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join("CACHEDIR.TAG")).ok()
}

/// Whether Cargo made `dir` to build in.
fn cargo_output(dir: &Path) -> bool {
    cache_tag(dir).is_some_and(|tag| tag.contains("created by cargo"))
}

/// Folders Cargo builds in under `dir`, such as the build output a
/// container keeps between runs. A folder another tool tagged as its cache
/// isn't looked into.
fn cargo_outputs(dir: &Path, depth: usize, device: u64, cancel: &Cancellation) -> Vec<PathBuf> {
    if cancel.requested() {
        return vec![];
    }
    if depth > 0 {
        match cache_tag(dir) {
            Some(tag) if tag.contains("created by cargo") => return vec![dir.to_owned()],
            Some(_) => return vec![],
            None => {}
        }
    }
    if depth >= CACHE_DEPTH {
        return vec![];
    }
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|metadata| metadata.dev() == device))
        .flat_map(|path| cargo_outputs(&path, depth + 1, device, cancel))
        .collect()
}

/// When Cargo last built in `output`. A build replaces files in the
/// profile folders and the folders right under them, so those are enough
/// without reading every file.
fn last_build(output: &Path) -> SystemTime {
    let mut newest = SystemTime::UNIX_EPOCH;
    let mut pending = vec![(output.to_owned(), 0)];
    while let Some((path, depth)) = pending.pop() {
        // A file may go while it's read.
        let metadata = fs::symlink_metadata(&path).ok();
        if let Some(changed) = metadata
            .as_ref()
            .and_then(|metadata| metadata.modified().ok())
        {
            newest = newest.max(changed);
        }
        if metadata.is_some_and(|metadata| metadata.is_dir()) && depth < 3 {
            pending.extend(
                fs::read_dir(&path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|entry| (entry.path(), depth + 1)),
            );
        }
    }
    newest
}

impl Projects {
    pub fn new(host: Host) -> Self {
        Self {
            host,
            settings: None,
            mac: cfg!(target_os = "macos"),
        }
    }
    /// Look with the macOS privacy rules, or without them, on every system.
    #[cfg(test)]
    fn with_mac_rules(mut self, mac: bool) -> Self {
        self.mac = mac;
        self
    }
    /// Look with these settings rather than the saved ones.
    #[cfg(test)]
    pub fn with_settings(mut self, settings: ProjectSettings) -> Self {
        self.settings = Some(settings);
        self
    }
    fn settings(&self) -> ProjectSettings {
        self.settings
            .clone()
            .unwrap_or_else(|| ProjectSettings::load(&self.host))
    }
    fn cutoff(&self) -> SystemTime {
        self.settings().cutoff()
    }
    /// Whether `path` is in one of the folders projects are looked for in.
    fn looked_at(&self, path: &Path) -> bool {
        path.is_absolute()
            && !path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
            && self.settings().folders.iter().any(|folder| {
                if !path.starts_with(folder) {
                    return false;
                }
                // Old cleanup keys must respect the same privacy boundary
                // as a fresh scan. Selecting a protected root includes it.
                if let Some(home) = home(&self.host)
                    .filter(|_| self.mac)
                    .and_then(|home| fs::canonicalize(home).ok())
                {
                    let Ok(resolved_folder) = fs::canonicalize(folder) else {
                        return false;
                    };
                    let Ok(resolved_path) = fs::canonicalize(path) else {
                        return false;
                    };
                    for name in ["Desktop", "Documents", "Downloads"] {
                        let protected = home.join(name);
                        if resolved_path.starts_with(&protected)
                            && !resolved_folder.starts_with(&protected)
                        {
                            return false;
                        }
                    }
                }
                true
            })
    }

    /// The task for one project's build folders, when it is old enough.
    fn build_item(
        &self,
        project: &Project,
        cutoff: SystemTime,
        cancel: &Cancellation,
    ) -> Option<CleanupItem> {
        if project.folders.is_empty() || project.newest > cutoff {
            return None;
        }
        let bytes = project
            .folders
            .iter()
            .map(|folder| disk::usage(folder, cancel))
            .sum();
        let name = project
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| shown(&self.host, &project.root));
        Some(CleanupItem {
            id: CleanupId {
                backend: "projects".into(),
                key: format!("build:{}", project.root.display()),
            },
            kind: CleanupKind::BuildFiles,
            title: format!("{name} build files"),
            summary: age(project.newest, SystemTime::now()),
            preview: format!(
                "Deletes these folders. A build or an install makes them again.\n{}",
                project
                    .folders
                    .iter()
                    .map(|folder| shown(&self.host, folder))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            bytes: Some(bytes),
            restorable: false,
        })
    }

    fn git(&self, repository: &Path, args: &[&str], cancel: &Cancellation) -> Option<String> {
        self.git_run(repository, args, cancel).ok()
    }
    /// What Git printed, or what it said when it failed.
    fn git_run(
        &self,
        repository: &Path,
        args: &[&str],
        cancel: &Cancellation,
    ) -> Result<String, String> {
        let git = self
            .host
            .resolve("git")
            .ok()
            .flatten()
            .ok_or("Git isn't installed")?;
        let mut all: Vec<OsString> = vec!["-C".into(), repository.into()];
        all.extend(args.iter().map(OsString::from));
        let done = self
            .host
            .read(&git, &all, Limits::default(), cancel)
            .map_err(|error| error.to_string())?;
        if done.code == Some(0) {
            return Ok(String::from_utf8_lossy(&done.stdout).into_owned());
        }
        // Git's reason is its last "fatal:" or "error:" line. A hint, such
        // as one to force harder, may follow it.
        let said = String::from_utf8_lossy(&done.stderr);
        let lines: Vec<&str> = said
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect();
        let reason = ["fatal: ", "error: "]
            .into_iter()
            .find_map(|prefix| {
                lines
                    .iter()
                    .rev()
                    .find_map(|line| line.strip_prefix(prefix))
            })
            .or(lines.last().copied())
            .unwrap_or("Git kept it");
        Err(reason.to_owned())
    }

    /// Why the worktree at `path` stays under the chosen protection, if it
    /// does. Its submodules count too: their history lives in the worktree,
    /// so commits only they have would go with it.
    fn kept_because(&self, path: &Path, cancel: &Cancellation) -> Option<String> {
        let protection = self.settings().worktree_protection;
        let unchecked = || Some("Git couldn't check it".to_owned());
        let has = |dir: &Path, args: &[&str]| {
            self.git(dir, args, cancel)
                .map(|found| !found.trim().is_empty())
        };
        match has(path, protection.status_args()) {
            Some(false) => {}
            Some(true) => return Some(format!("it has {}", protection.kept_files())),
            None => return unchecked(),
        }
        let Some(submodules) = self.submodules(path, cancel) else {
            return unchecked();
        };
        for submodule in submodules {
            match has(&submodule, protection.status_args()) {
                Some(false) => {}
                Some(true) => return Some(format!("a submodule has {}", protection.kept_files())),
                None => return unchecked(),
            }
            let local = [
                "rev-list",
                "-n",
                "1",
                "HEAD",
                "--branches",
                "--not",
                "--remotes",
            ];
            match has(&submodule, &local) {
                Some(false) => {}
                Some(true) => return Some("a submodule has commits that aren't pushed".into()),
                None => return unchecked(),
            }
            // Every stash, not only the newest `refs/stash` names.
            match has(&submodule, &["stash", "list"]) {
                Some(false) => {}
                Some(true) => return Some("a submodule has stashed changes".into()),
                None => return unchecked(),
            }
        }
        None
    }

    /// The checked-out submodules under `path`, nested ones too. None when
    /// Git can't list them.
    fn submodules(&self, path: &Path, cancel: &Cancellation) -> Option<Vec<PathBuf>> {
        let mut found = vec![];
        let mut pending = vec![path.to_owned()];
        while let Some(dir) = pending.pop() {
            let list = self.git(&dir, &["ls-files", "-z", "--stage"], cancel)?;
            // "<mode> <object> <stage>\t<path>"; mode 160000 is a submodule.
            for entry in list.split('\0') {
                let Some(("160000", name)) = entry
                    .split_once('\t')
                    .map(|(meta, name)| (meta.split(' ').next().unwrap_or_default(), name))
                else {
                    continue;
                };
                // A name Git printed in another encoding can't be looked at.
                if name.contains(char::REPLACEMENT_CHARACTER) {
                    return None;
                }
                let submodule = dir.join(name);
                if submodule.join(".git").exists() {
                    pending.push(submodule.clone());
                    found.push(submodule);
                }
            }
        }
        Some(found)
    }

    /// Removes one finished worktree if the chosen protection lets it go.
    /// Git refuses some that are safe, such as any with a submodule or new
    /// files the protection allows to lose. `--force` then skips only Git's
    /// own check, after the protection passes again: a file saved since the
    /// first check keeps the worktree.
    fn remove_worktree(
        &self,
        repository: &Path,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<(), String> {
        if let Some(reason) = self.kept_because(path, cancel) {
            return Err(reason);
        }
        let shown = path.to_string_lossy();
        if self
            .git_run(repository, &["worktree", "remove", &shown], cancel)
            .is_ok()
        {
            return Ok(());
        }
        if let Some(reason) = self.kept_because(path, cancel) {
            return Err(reason);
        }
        self.git_run(
            repository,
            &["worktree", "remove", "--force", &shown],
            cancel,
        )
        .map(drop)
    }

    /// The branch finished work lands on: the remote's default, or a local
    /// `main` or `master`.
    fn default_branch(&self, repository: &Path, cancel: &Cancellation) -> Option<String> {
        if let Some(remote) = self.git(
            repository,
            &[
                "symbolic-ref",
                "--quiet",
                "--short",
                "refs/remotes/origin/HEAD",
            ],
            cancel,
        ) {
            return Some(remote.trim().to_owned());
        }
        ["main", "master"].into_iter().find_map(|branch| {
            self.git(
                repository,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/heads/{branch}"),
                ],
                cancel,
            )
            .map(|_| branch.to_owned())
        })
    }

    /// Linked worktrees of `repository` that can go: their folder is gone,
    /// or they have nothing uncommitted, nobody changed them since
    /// `cutoff`, and their branch is merged or its remote branch was
    /// deleted. Locked ones always stay.
    fn worktrees(
        &self,
        repository: &Path,
        cutoff: SystemTime,
        cancel: &Cancellation,
    ) -> Vec<Worktree> {
        let Some(list) = self.git(repository, &["worktree", "list", "--porcelain"], cancel) else {
            return vec![];
        };
        let default = self.default_branch(repository, cancel);
        let mut found = vec![];
        // The first block is the main worktree.
        for block in list.split("\n\n").skip(1) {
            let mut path = None;
            let mut head = None;
            let mut branch = None;
            let (mut locked, mut prunable) = (false, false);
            for line in block.lines() {
                let (key, value) = line.split_once(' ').unwrap_or((line, ""));
                match key {
                    "worktree" => path = Some(PathBuf::from(value)),
                    "HEAD" => head = Some(value.to_owned()),
                    "branch" => branch = value.strip_prefix("refs/heads/").map(str::to_owned),
                    "locked" => locked = true,
                    "prunable" => prunable = true,
                    _ => {}
                }
            }
            let Some(path) = path.filter(|path| path.is_absolute()) else {
                continue;
            };
            if locked {
                continue;
            }
            if prunable || !path.exists() {
                found.push(Worktree {
                    path,
                    missing: true,
                    branch,
                });
                continue;
            }
            // Only a commit ID reaches Git's arguments.
            let head = head.filter(|head| head.bytes().all(|b| b.is_ascii_hexdigit()));
            let merged = head
                .as_deref()
                .zip(default.as_deref())
                .is_some_and(|(head, default)| {
                    self.git(
                        repository,
                        &["merge-base", "--is-ancestor", head, default],
                        cancel,
                    )
                    .is_some()
                });
            let gone = branch.as_deref().is_some_and(|branch| {
                self.git(
                    repository,
                    &[
                        "for-each-ref",
                        "--format=%(upstream:track)",
                        &format!("refs/heads/{branch}"),
                    ],
                    cancel,
                )
                .is_some_and(|track| track.trim() == "[gone]")
            });
            if !(merged || gone) {
                continue;
            }
            let newest = projects_in(&path, None, self.mac, cancel)
                .iter()
                .map(|project| project.newest)
                .max()
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if newest <= cutoff && self.kept_because(&path, cancel).is_none() {
                found.push(Worktree {
                    path,
                    missing: false,
                    branch,
                });
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        found
    }

    fn worktree_item(
        &self,
        repository: &Path,
        worktrees: &[Worktree],
        cancel: &Cancellation,
    ) -> Option<CleanupItem> {
        if worktrees.is_empty() {
            return None;
        }
        let name = repository
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| shown(&self.host, repository));
        let lines: Vec<_> = worktrees
            .iter()
            .map(|worktree| {
                let path = shown(&self.host, &worktree.path);
                match (&worktree.branch, worktree.missing) {
                    (_, true) => format!("{path} (folder already gone)"),
                    (Some(branch), false) => format!("{path} ({branch})"),
                    (None, false) => path,
                }
            })
            .collect();
        let count = worktrees.len();
        Some(CleanupItem {
            id: CleanupId {
                backend: "projects".into(),
                key: format!("worktrees:{}", repository.display()),
            },
            kind: CleanupKind::Worktree,
            title: format!("{name} worktrees"),
            summary: format!(
                "{count} finished {}",
                if count == 1 { "worktree" } else { "worktrees" }
            ),
            preview: format!(
                "Removes these worktrees. Their branches stay, so you can check them out again.\n{}",
                lines.join("\n")
            ),
            bytes: Some(
                worktrees
                    .iter()
                    .filter(|worktree| !worktree.missing)
                    .map(|worktree| disk::usage(&worktree.path, cancel))
                    .sum(),
            ),
            restorable: false,
        })
    }

    /// Whether `path` is Cargo's build output in the cache folder.
    fn cached_output(&self, path: &Path) -> bool {
        path.is_absolute()
            && !path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
            && cache_root(&self.host).is_some_and(|root| path.starts_with(&root) && path != root)
            && cargo_output(path)
    }

    /// The task for Cargo's build output at `output` in the cache folder,
    /// when no build used it for long enough.
    fn cached_output_item(
        &self,
        output: &Path,
        cutoff: SystemTime,
        cancel: &Cancellation,
    ) -> Option<CleanupItem> {
        let built = last_build(output);
        if built > cutoff {
            return None;
        }
        let name = output
            .parent()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        Some(CleanupItem {
            id: CleanupId {
                backend: "projects".into(),
                key: format!("cache-build:{}", output.display()),
            },
            kind: CleanupKind::BuildFiles,
            title: format!("{name} build output"),
            summary: format!("Not built in for {}", how_long(built, SystemTime::now())),
            preview: format!(
                "Deletes this folder Cargo builds in. The next build makes it again.\n{}",
                shown(&self.host, output)
            ),
            bytes: Some(disk::usage(output, cancel)),
            restorable: false,
        })
    }

    /// Tasks for Cargo's build output in the cache folder.
    fn cached_output_items(&self, cutoff: SystemTime, cancel: &Cancellation) -> Vec<CleanupItem> {
        let Some(root) = cache_root(&self.host) else {
            return vec![];
        };
        let Ok(metadata) = fs::metadata(&root) else {
            return vec![];
        };
        let outputs = cargo_outputs(&root, 0, metadata.dev(), cancel);
        std::thread::scope(|scope| {
            let workers: Vec<_> = outputs
                .iter()
                .map(|output| scope.spawn(move || self.cached_output_item(output, cutoff, cancel)))
                .collect();
            workers
                .into_iter()
                .filter_map(|worker| worker.join().expect("build output measuring panicked"))
                .collect()
        })
    }

    /// Every task for the projects under `folders`, measured side by side.
    fn items(&self, folders: &[PathBuf], cancel: &Cancellation) -> Vec<CleanupItem> {
        let home = home(&self.host);
        let cutoff = self.cutoff();
        let found: Vec<Project> = std::thread::scope(|scope| {
            let workers: Vec<_> = folders
                .iter()
                .map(|folder| {
                    let home = home.clone();
                    scope.spawn(move || projects_in(folder, home, self.mac, cancel))
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().expect("project scan panicked"))
                .collect()
        });
        let mut seen = BTreeSet::new();
        let projects: Vec<Project> = found
            .into_iter()
            // A folder inside another one is looked at once.
            .filter(|project| seen.insert(project.root.clone()))
            .collect();
        std::thread::scope(|scope| {
            let workers: Vec<_> = projects
                .iter()
                .map(|project| {
                    scope.spawn(move || {
                        let mut items = vec![];
                        if project.repository {
                            let worktrees = self.worktrees(&project.root, cutoff, cancel);
                            items.extend(self.worktree_item(&project.root, &worktrees, cancel));
                        }
                        items.extend(self.build_item(project, cutoff, cancel));
                        items
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().expect("project measuring panicked"))
                .collect()
        })
    }
}

impl Backend for Projects {
    fn id(&self) -> &str {
        "projects"
    }
    fn capabilities(&self) -> &[Capability] {
        CAPABILITIES
    }
    fn detect(&mut self, _cancel: &Cancellation) -> Result<Availability, EngineError> {
        Ok(if self.settings().folders.is_empty() {
            Availability::Unavailable("No folders to look for projects in.".into())
        } else {
            Availability::Available
        })
    }
    fn cleanup(&mut self, cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        // Read saved settings again so a choice applies to the next scan.
        let folders = self.settings().folders;
        let cutoff = self.cutoff();
        let (mut items, cached) = std::thread::scope(|scope| {
            let cached = scope.spawn(|| self.cached_output_items(cutoff, cancel));
            let items = self.items(&folders, cancel);
            (
                items,
                cached.join().expect("cached output measuring panicked"),
            )
        });
        items.extend(cached);
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        Ok(items)
    }
    /// Looks at the one project again, not every folder.
    fn cleanup_plan(
        &mut self,
        id: &CleanupId,
        cancel: &Cancellation,
    ) -> Result<CleanupItem, EngineError> {
        if let Some(output) = id.key.strip_prefix("cache-build:").map(Path::new) {
            return Some(output)
                .filter(|output| id.backend == "projects" && self.cached_output(output))
                .and_then(|output| self.cached_output_item(output, self.cutoff(), cancel))
                .ok_or(EngineError::NotFound);
        }
        let root = id
            .key
            .strip_prefix("build:")
            .or_else(|| id.key.strip_prefix("worktrees:"))
            .map(PathBuf::from)
            .filter(|root| id.backend == "projects" && self.looked_at(root))
            .ok_or(EngineError::NotFound)?;
        let cutoff = self.cutoff();
        let item = if id.key.starts_with("build:") {
            projects_in(&root, None, self.mac, cancel)
                .into_iter()
                .find(|project| project.root == root)
                .and_then(|project| self.build_item(&project, cutoff, cancel))
        } else {
            let worktrees = self.worktrees(&root, cutoff, cancel);
            self.worktree_item(&root, &worktrees, cancel)
        };
        item.filter(|item| item.id == *id)
            .ok_or(EngineError::NotFound)
    }
    /// A project offered no more may only have changed: it is done once
    /// every folder the review listed is gone.
    fn cleanup_gone(&self, reviewed: &CleanupItem) -> bool {
        let home = self.host.var("HOME").map(PathBuf::from);
        reviewed.preview.lines().skip(1).all(|line| {
            // A worktree line ends with its branch, which has no spaces, or
            // says the folder is gone.
            let shown = match reviewed.kind {
                CleanupKind::Worktree => line
                    .rsplit_once(" (")
                    .filter(|(_, said)| said.ends_with(')'))
                    .map_or(line, |(path, _)| path),
                _ => line,
            };
            let path = match (shown.strip_prefix("~/"), &home) {
                (Some(rest), Some(home)) => home.join(rest),
                _ => PathBuf::from(shown),
            };
            fs::symlink_metadata(path).is_err()
        })
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        let Operation::Clean(id) = operation else {
            return Err(self.unsupported(operation.capability()));
        };
        // What is removed is what a fresh look finds, never the key itself.
        let plan = self.cleanup_plan(id, cancel)?;
        let failed = |what: &Path, error: String| {
            EngineError::Execution(ExecutionError::Io(format!(
                "Couldn't remove {}: {error}",
                shown(&self.host, what)
            )))
        };
        if let Some(output) = id.key.strip_prefix("cache-build:").map(Path::new) {
            not_while_building(&self.host, self.id(), &[Toolchain::Rust])?;
            progress(Progress::Message(format!("Cleaning {}…", plan.title)));
            disk::remove(output).map_err(|error| failed(output, error.to_string()))?;
        } else if let Some(root) = id.key.strip_prefix("build:").map(Path::new) {
            let project = projects_in(root, None, self.mac, cancel)
                .into_iter()
                .find(|project| project.root == root)
                .ok_or(EngineError::NotFound)?;
            let parents = project.folders.iter().filter_map(|folder| folder.parent());
            let builds = builds_using(std::iter::once(root).chain(parents));
            not_while_building(&self.host, self.id(), &builds)?;
            progress(Progress::Message(format!("Cleaning {}…", plan.title)));
            // Real folders only: a link stays, wherever it leads.
            let folders = project.folders.iter().filter(|folder| {
                fs::symlink_metadata(folder).is_ok_and(|metadata| metadata.is_dir())
            });
            for folder in folders {
                if cancel.requested() {
                    return Err(EngineError::Cancelled);
                }
                disk::remove(folder).map_err(|error| failed(folder, error.to_string()))?;
            }
        } else {
            // `cleanup_plan` found the task, so it is one or the other.
            let repository = Path::new(id.key.strip_prefix("worktrees:").unwrap_or_default());
            let worktrees = self.worktrees(repository, self.cutoff(), cancel);
            let checkouts = worktrees.iter().map(|worktree| worktree.path.as_path());
            let builds = builds_using(std::iter::once(repository).chain(checkouts));
            not_while_building(&self.host, self.id(), &builds)?;
            progress(Progress::Message(format!("Cleaning {}…", plan.title)));
            if worktrees.iter().any(|worktree| worktree.missing) {
                self.git(repository, &["worktree", "prune"], cancel)
                    .ok_or_else(|| failed(repository, "git worktree prune failed".into()))?;
            }
            // One that stays doesn't stop the rest.
            let mut kept = vec![];
            for worktree in worktrees.iter().filter(|worktree| !worktree.missing) {
                if cancel.requested() {
                    return Err(EngineError::Cancelled);
                }
                if let Err(reason) = self.remove_worktree(repository, &worktree.path, cancel) {
                    kept.push(format!("{}: {reason}", shown(&self.host, &worktree.path)));
                }
            }
            if !kept.is_empty() {
                return Err(EngineError::Execution(ExecutionError::Io(format!(
                    "Couldn't remove {}",
                    kept.join("; ")
                ))));
            }
        }
        Ok(OperationOutcome {
            cancellation_deferred: false,
        })
    }
}

#[cfg(test)]
#[path = "projects_tests.rs"]
mod tests;
