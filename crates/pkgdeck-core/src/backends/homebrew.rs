//! Homebrew formulae and casks.
use super::*;

pub struct Homebrew<T = NativeTransport> {
    pub transport: T,
    prefix: Option<PathBuf>,
    /// Set for an update check so formulae and casks share one `brew update`.
    update_check: Option<u64>,
    /// Search details already read, while this engine is reused.
    found: BrewFound,
}
pub struct HomebrewCask<T = NativeTransport> {
    pub transport: T,
    pub(super) prefix: Option<PathBuf>,
    /// Checks and backs up an app already in the cask's place before
    /// Homebrew adopts it; `None` never adopts (fixture transports).
    pub(super) adoption: Option<Box<dyn adopt::AdoptIo>>,
    /// Set for an update check so formulae and casks share one `brew update`.
    update_check: Option<u64>,
    /// Search details already read, while this engine is reused.
    found: BrewFound,
    /// Reads the icon of an installed app bundle. Only a Mac has them;
    /// tests answer in its place.
    icon: fn(&std::path::Path, &Cancellation) -> Option<PathBuf>,
}

fn brew_call(
    transport: &(impl Transport + ?Sized),
    args: &[&str],
    cancel: &Cancellation,
    write: bool,
) -> Result<Completion, EngineError> {
    Ok(transport.brew(&os_args(args), cancel, write)?)
}

fn detect_brew_prefix(
    transport: &(impl Transport + ?Sized),
    backend: &str,
    cancel: &Cancellation,
) -> Result<Result<PathBuf, Availability>, EngineError> {
    match transport.brew(&["--prefix".into()], cancel, false) {
        Ok(result) => {
            let value = utf8(backend, result)?;
            let path = PathBuf::from(value.trim());
            if !path.is_absolute() {
                return Err(invalid(backend, "prefix must be absolute"));
            }
            Ok(Ok(path))
        }
        Err(ExecutionError::Disabled(reason)) => Ok(Err(Availability::Unavailable(reason))),
        Err(error) => Err(error.into()),
    }
}

fn brew_target<'a>(
    backend: &str,
    prefix: Option<&PathBuf>,
    valid_name: fn(&str) -> bool,
    reason: &str,
    id: &'a PackageId,
) -> Result<&'a str, EngineError> {
    if id.backend != backend
        || id.architecture != std::env::consts::ARCH
        || !valid_name(&id.name)
        || prefix.is_none_or(|p| id.scope != (Scope::Environment { path: p.clone() }))
    {
        return Err(invalid(backend, reason));
    }
    Ok(&id.name)
}

/// One `brew update` at a time across checks. Callers that share a token
/// already share one fetch; this only keeps a second check, or an explicit
/// refresh, from taking Homebrew's git lock at the same moment. The next
/// check still fetches. It does not reuse a finished result.
fn brew_update_turn() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
/// How long `brew update` waits for another process's update to finish, and
/// how often it looks again.
pub(super) const BREW_UPDATE_PATIENCE: Duration =
    Duration::from_secs(if cfg!(test) { 1 } else { 180 });
const BREW_UPDATE_POLL: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 2000 });
/// Runs `brew update` in its turn. When another process, such as a terminal
/// or a second PkgDeck, is already updating Homebrew, brew refuses at once;
/// this waits for that update to finish and runs again, instead of reporting
/// the source as broken.
pub(super) fn brew_update(
    cancel: &Cancellation,
    mut run: impl FnMut() -> Result<Completion, EngineError>,
) -> Result<Completion, EngineError> {
    let _turn = brew_update_turn();
    let deadline = std::time::Instant::now() + BREW_UPDATE_PATIENCE;
    loop {
        let outcome = run();
        let Err(EngineError::Execution(ExecutionError::Failed(failure))) = &outcome else {
            return outcome;
        };
        if !brew_update_locked(failure) {
            return outcome;
        }
        // Whether this error can be retried does not extend the retry window.
        if std::time::Instant::now()
            .checked_duration_since(deadline)
            .is_some()
        {
            return outcome;
        }
        let wake = std::time::Instant::now() + BREW_UPDATE_POLL;
        wait_before_retry(wake, cancel, std::time::Instant::now, std::thread::sleep)?;
    }
}

/// Wait for the next retry without sleeping on or beyond its wake time.
fn wait_before_retry(
    wake: std::time::Instant,
    cancel: &Cancellation,
    mut now: impl FnMut() -> std::time::Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<(), EngineError> {
    while now() < wake {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        sleep(Duration::from_millis(10).min(BREW_UPDATE_POLL));
    }
    Ok(())
}
pub(super) fn brew_update_locked(result: &Completion) -> bool {
    String::from_utf8_lossy(&result.stderr)
        .contains("Another `brew update` process is already running")
}
/// Homebrew (7.0.11 on) won't load a package from a tap no one trusted yet,
/// and exits 1 as for a name that isn't there. The package is there: say
/// how to trust its tap instead of calling it missing.
pub(super) fn untrusted_tap(backend: &str, result: &Completion) -> Option<EngineError> {
    let stderr = String::from_utf8_lossy(&result.stderr);
    let tap = stderr
        .split(" from untrusted tap ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .trim_end_matches('.');
    let mut parts = tap.split('/');
    let valid = |part: Option<&str>| {
        part.is_some_and(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
    };
    if !(valid(parts.next()) && valid(parts.next()) && parts.next().is_none()) {
        return None;
    }
    Some(EngineError::Refused {
        backend: backend.into(),
        refusal: Refusal::Explained(format!(
            "Homebrew doesn't trust the tap {tap} yet. If you trust it, run `brew trust --tap {tap}`, then try again."
        )),
    })
}
impl<T: Transport> Homebrew<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            prefix: None,
            update_check: None,
            found: BrewFound::default(),
        }
    }
}
impl<T: Transport> HomebrewCask<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            prefix: None,
            adoption: None,
            update_check: None,
            found: BrewFound::default(),
            icon: super::mac_apps::app_icon,
        }
    }
    /// Casks can take over apps someone installed themselves (macOS only).
    pub fn with_adoption(self) -> Self {
        #[cfg(target_os = "macos")]
        return self.adopting(Box::new(adopt::NativeAdopt(Host::current())));
        #[cfg(not(target_os = "macos"))]
        self
    }
    /// These casks take over apps with `adoption`.
    #[cfg(any(target_os = "macos", test))]
    fn adopting(self, adoption: Box<dyn adopt::AdoptIo>) -> Self {
        Self {
            adoption: Some(adoption),
            ..self
        }
    }
}

#[derive(Deserialize)]
struct FormulaReport {
    formulae: Vec<Formula>,
}
#[derive(Deserialize)]
struct Formula {
    full_name: String,
    desc: Option<String>,
    /// A tap's formula doesn't have to declare one.
    homepage: Option<String>,
    versions: Versions,
    revision: u64,
    installed: Vec<Installed>,
    linked_keg: Option<String>,
    outdated: bool,
    dependencies: Vec<String>,
}
#[derive(Deserialize)]
struct Versions {
    stable: Option<String>,
}
#[derive(Deserialize)]
struct Installed {
    version: String,
}
fn formula_name(name: &str) -> bool {
    let segments: Vec<_> = name.split('/').collect();
    (segments.len() == 1 || segments.len() == 3)
        && segments.iter().all(|s| {
            !s.is_empty()
                && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"@+_.-".contains(&b))
                && *s != "."
                && *s != ".."
        })
}
/// Cask tokens share the formula policy: bare tokens and tap-qualified full
/// tokens, including versioned `@` tokens (for example `firefox@esr`).
pub(super) fn cask_token(name: &str) -> bool {
    formula_name(name)
}
/// Names per `brew info` call. Each call starts Homebrew again, which is
/// most of its time, so a few big calls beat many small ones. Output stays
/// well under the read limit (about 3 MB per 1,000 casks).
const BREW_INFO_BATCH: usize = 1000;
/// Packages a search already read from `brew info`, by name. `None` marks a
/// name with no row here, such as a cask this system can't install. Typing
/// one more letter only narrows a search, so most of it is answered from
/// here. Changes and update checks clear it. With a [`BrewDisk`], they are
/// also kept between runs, so the first search after a start is fast too.
#[derive(Default)]
struct BrewFound {
    packages: std::collections::HashMap<String, Option<Package>>,
    /// The fingerprint `packages` were read under, when kept on disk.
    key: Option<String>,
    /// Looked up on the first search.
    disk: Option<Option<BrewDisk>>,
}
impl BrewFound {
    /// `names` in order, reading the ones not seen yet with `read`.
    fn search(
        &mut self,
        names: &[&str],
        source: &str,
        find: impl FnOnce() -> Option<BrewDisk>,
        mut read: impl FnMut(&[&str]) -> Result<Vec<Package>, EngineError>,
    ) -> Result<Vec<Package>, EngineError> {
        let disk = self.disk.get_or_insert_with(find).as_ref();
        let key = disk.and_then(BrewDisk::fingerprint);
        if key != self.key {
            // The first search of this run, or Homebrew changed since.
            self.packages = disk
                .zip(key.as_deref())
                .and_then(|(disk, key)| disk.load(source, key))
                .unwrap_or_default();
            self.key = key;
        }
        let missing: Vec<_> = names
            .iter()
            .copied()
            .filter(|name| !self.packages.contains_key(*name))
            .collect();
        for chunk in missing.chunks(BREW_INFO_BATCH) {
            let mut read = read_around_broken(chunk, &mut read)?
                .into_iter()
                .map(|package| (package.id.name.clone(), package))
                .collect::<std::collections::HashMap<_, _>>();
            for name in chunk {
                self.packages.insert((*name).to_owned(), read.remove(*name));
            }
        }
        let found = names
            .iter()
            .filter_map(|name| self.packages.get(*name).cloned().flatten())
            .collect();
        if let (Some(disk), Some(key), false) = (disk, &self.key, missing.is_empty()) {
            // Homebrew changed while brew read: keep none of it.
            if disk.fingerprint().as_ref() == Some(key) {
                disk.save(source, key, &self.packages);
            } else {
                self.packages.clear();
                self.key = None;
            }
        }
        Ok(found)
    }
    fn clear(&mut self) {
        self.packages.clear();
        self.key = None;
    }
}
/// Extra `brew info` calls one batch may make to find the names it fails on.
pub(super) const BREW_INFO_RETRIES: usize = 64;
/// `read` all of `names`. `brew info` stops at the first name it can't load,
/// such as a macOS-only cask on Linux, and returns nothing. Then each half
/// is read again, down to the names that fail alone, which are left out.
/// When no read works at all, or the retries run out, the first failure
/// stands: Homebrew itself is broken, not one of its packages.
pub(super) fn read_around_broken(
    names: &[&str],
    read: &mut impl FnMut(&[&str]) -> Result<Vec<Package>, EngineError>,
) -> Result<Vec<Package>, EngineError> {
    fn halves(
        names: &[&str],
        read: &mut impl FnMut(&[&str]) -> Result<Vec<Package>, EngineError>,
        budget: &mut usize,
        worked: &mut bool,
    ) -> Result<Vec<Package>, Option<EngineError>> {
        match read(names) {
            Ok(packages) => {
                *worked = true;
                Ok(packages)
            }
            Err(EngineError::Execution(ExecutionError::Failed(_))) if names.len() == 1 => {
                Ok(vec![])
            }
            Err(EngineError::Execution(ExecutionError::Failed(_))) if *budget >= 2 => {
                *budget -= 2;
                let (first, second) = names.split_at(names.len() / 2);
                let mut packages = halves(first, read, budget, worked)?;
                packages.extend(halves(second, read, budget, worked)?);
                Ok(packages)
            }
            // Out of retries: report the batch's own failure.
            Err(EngineError::Execution(ExecutionError::Failed(_))) => Err(None),
            Err(error) => Err(Some(error)),
        }
    }
    let first = match read(names) {
        Err(error @ EngineError::Execution(ExecutionError::Failed(_))) if names.len() > 1 => error,
        result => return result,
    };
    let (mut budget, mut worked) = (BREW_INFO_RETRIES, false);
    let (first_half, second_half) = names.split_at(names.len() / 2);
    let packages = halves(first_half, read, &mut budget, &mut worked).and_then(|mut packages| {
        packages.extend(halves(second_half, read, &mut budget, &mut worked)?);
        Ok(packages)
    });
    match packages {
        Ok(packages) if worked => Ok(packages),
        Ok(_) | Err(None) => Err(first),
        Err(Some(error)) => Err(error),
    }
}
/// Where Homebrew search details are kept between runs, and everything
/// they depend on (see [`Transport::brew_cache`]).
pub(super) struct BrewDisk {
    pub(super) store: crate::cache::Store,
    pub(super) watches: Vec<crate::cache::Watch>,
    /// What else the details depend on: the architecture this program reads
    /// them for, and the OS release brew picks variations for.
    pub(super) system: [String; 2],
}
impl BrewDisk {
    fn find(transport: &impl Transport) -> Option<Self> {
        let (store, watches) = transport.brew_cache()?;
        let release = rustix::system::uname()
            .release()
            .to_string_lossy()
            .into_owned();
        Some(Self {
            store,
            watches,
            system: [std::env::consts::ARCH.into(), release],
        })
    }
    pub(super) fn fingerprint(&self) -> Option<String> {
        let [arch, release] = &self.system;
        crate::cache::fingerprint(&self.watches, &[arch, release])
    }
    pub(super) fn load(
        &self,
        source: &str,
        key: &str,
    ) -> Option<std::collections::HashMap<String, Option<Package>>> {
        serde_json::from_slice(&self.store.get(source, "found", &[], key)?).ok()
    }
    pub(super) fn save(
        &self,
        source: &str,
        key: &str,
        packages: &std::collections::HashMap<String, Option<Package>>,
    ) {
        let value = serde_json::to_vec(packages).unwrap_or_default();
        self.store.put(source, "found", &[], key, &value);
    }
}
#[derive(Deserialize)]
struct CaskReport {
    casks: Vec<Cask>,
}
#[derive(Deserialize)]
pub(super) struct Cask {
    full_token: String,
    name: Vec<String>,
    desc: Option<String>,
    /// `null` for an installed cask Homebrew no longer has a definition for,
    /// such as one whose tap was removed.
    homepage: Option<String>,
    /// `null` when the cask has no version for this system, such as
    /// `discord` on Linux, which only has a macOS download.
    version: Option<String>,
    installed: Option<String>,
    outdated: bool,
    #[serde(default)]
    depends_on: serde_json::Value,
    #[serde(default)]
    artifacts: Vec<serde_json::Value>,
}
/// Artifacts only macOS can install. On Linux, `brew info` describes each cask
/// for the running system: a Mac-only cask declares `depends_on: macos` or keeps
/// one of these artifacts, while a Linux cask ships AppImages, binaries or fonts.
const MACOS_ONLY_ARTIFACTS: &[&str] = &[
    "app",
    "pkg",
    "suite",
    "installer",
    "prefpane",
    "qlplugin",
    "mdimporter",
    "dictionary",
    "colorpicker",
    "input_method",
    "internet_plugin",
    "keyboard_layout",
    "screen_saver",
    "service",
    "audio_unit_plugin",
    "vst_plugin",
    "vst3_plugin",
];
/// What a cask's app is called once installed: its target when it renames it,
/// or the app's own file name, wherever in the download that is.
pub(super) fn cask_app(artifacts: &[serde_json::Value]) -> Option<PathBuf> {
    let app = artifacts
        .iter()
        .find_map(|artifact| artifact.get("app")?.as_array())?;
    let target = app
        .iter()
        .find_map(|part| part.get("target")?.as_str())
        .map(PathBuf::from);
    target.or_else(|| {
        std::path::Path::new(app.first()?.as_str()?)
            .file_name()
            .map(PathBuf::from)
    })
}
/// What a cask's app may be called. An installer package doesn't say, but
/// names its app after the cask: Google Drive, RealVNC Connect Viewer, Tailscale.
pub(super) fn cask_apps(artifacts: &[serde_json::Value], names: &[String]) -> Vec<PathBuf> {
    if let Some(app) = cask_app(artifacts) {
        return vec![app];
    }
    if !artifacts
        .iter()
        .any(|artifact| artifact.get("pkg").is_some())
    {
        return vec![];
    }
    names
        .iter()
        // A name is only ever one file name, inside the folder it's looked up in.
        .filter(|name| std::path::Path::new(name).file_name() == Some(name.as_ref()))
        .map(|name| format!("{name}.app").into())
        .collect()
}
/// The app bundle of a cask in the first of `folders` that holds one.
pub(super) fn cask_bundle_in(
    artifacts: &[serde_json::Value],
    names: &[String],
    folders: &[PathBuf],
) -> Option<PathBuf> {
    cask_apps(artifacts, names).iter().find_map(|app| {
        folders
            .iter()
            .map(|folder| folder.join(app))
            .find(|bundle| bundle.is_dir())
    })
}
pub(super) fn cask_installs_here(cask: &Cask) -> bool {
    cfg!(target_os = "macos")
        || (cask.depends_on.get("macos").is_none()
            && !cask.artifacts.iter().any(|artifact| {
                artifact.as_object().is_some_and(|kinds| {
                    kinds
                        .keys()
                        .any(|kind| MACOS_ONLY_ARTIFACTS.contains(&kind.as_str()))
                })
            }))
}
/// Homebrew 6.0 added AppImage artifacts and Linux variations to casks; earlier
/// releases only had preliminary Linux cask support.
pub(super) fn linux_casks_supported(version: &str) -> bool {
    version
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Homebrew "))
        .and_then(|version| version.split(['.', '-']).next())
        .and_then(|major| major.parse::<u32>().ok())
        .is_some_and(|major| major >= 6)
}
impl<T: Transport> Homebrew<T> {
    /// What the formulae `brew autoremove --dry-run` lists take in the Cellar.
    fn cellar_usage(&self, preview: &str, cancel: &Cancellation) -> Option<u64> {
        let cellar = self.prefix.as_ref()?.join("Cellar");
        Some(
            preview
                .lines()
                .map(str::trim)
                .filter(|name| formula_name(name) && !name.contains('/'))
                .map(|name| crate::disk::usage(&cellar.join(name), cancel))
                .sum(),
        )
    }
    fn call(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, EngineError> {
        brew_call(&self.transport, args, cancel, write)
    }
    fn parse(&self, result: Completion) -> Result<Vec<PackageDetails>, EngineError> {
        let report: FormulaReport = json("homebrew", result)?;
        let prefix = self
            .prefix
            .as_ref()
            .ok_or_else(|| invalid("homebrew", "prefix not detected"))?;
        report
            .formulae
            .into_iter()
            .map(|f| {
                if !formula_name(&f.full_name) {
                    return Err(invalid("homebrew", "invalid formula name"));
                }
                let candidate = f.versions.stable.map(|v| {
                    if f.revision == 0 {
                        v
                    } else {
                        format!("{v}_{}", f.revision)
                    }
                });
                let installed = f.linked_keg.or_else(|| {
                    f.installed
                        .iter()
                        .find(|i| Some(&i.version) == candidate.as_ref())
                        .or_else(|| f.installed.last())
                        .map(|i| i.version.clone())
                });
                let homepage = f.homepage.filter(|home| !home.is_empty());
                Ok(PackageDetails {
                    package: Package {
                        id: PackageId {
                            backend: "homebrew".into(),
                            name: f.full_name.clone(),
                            architecture: std::env::consts::ARCH.into(),
                            scope: Scope::Environment {
                                path: prefix.clone(),
                            },
                            remote: None,
                            reference: None,
                        },
                        display_name: f.full_name,
                        summary: f.desc.clone().unwrap_or_default(),
                        update: if f.outdated {
                            UpdateAvailability::Available
                        } else if installed.is_some() {
                            UpdateAvailability::Current
                        } else {
                            UpdateAvailability::Unknown
                        },
                        installed_version: installed,
                        candidate_version: candidate,
                        icon: None,
                        component_ids: vec![],
                        homepages: homepage.iter().cloned().collect(),
                        adopt_with: None,
                        waiting_until: None,
                    },
                    description: f.desc.unwrap_or_default(),
                    homepage,
                    dependencies: f.dependencies,
                    data: None,
                })
            })
            .collect()
    }
    fn target<'a>(&self, id: &'a PackageId) -> Result<&'a str, EngineError> {
        brew_target(
            "homebrew",
            self.prefix.as_ref(),
            formula_name,
            "foreign identity or invalid formula name",
            id,
        )
    }
}
impl<T: Transport> Backend for Homebrew<T> {
    fn id(&self) -> &str {
        "homebrew"
    }
    /// brew cleanup lists each file with its size, which grows with a
    /// download, and the total it frees. Neither changes what it removes,
    /// and a list that only got shorter removes less.
    fn cleanup_still_reviewed(&self, reviewed: &CleanupItem, current: &CleanupItem) -> bool {
        fn removes(preview: &str) -> Vec<&str> {
            preview
                .lines()
                .filter(|line| !line.starts_with("==> This operation would free approximately"))
                .map(|line| match line.strip_prefix("Would remove: ") {
                    Some(rest) => rest.rsplit_once(" (").map_or(rest, |(path, _)| path),
                    None => line,
                })
                .collect()
        }
        if reviewed == current {
            return true;
        }
        current.id.key == "cleanup"
            && reviewed.summary == current.summary
            && only_fewer(reviewed, current, removes)
    }
    fn has_update_index(&self) -> bool {
        true
    }
    fn arm_update_check(&mut self, token: Option<u64>) {
        self.update_check = token;
    }
    fn refresh_update_index(&mut self, cancel: &Cancellation) -> Result<(), EngineError> {
        let Some(token) = self.update_check else {
            return Ok(());
        };
        self.found.clear();
        // Formulae and casks both enter here. The first `brew update` wins;
        // the other waits and reuses its result. A different check waits its
        // turn, then fetches again.
        // It runs as a read: only fetched data changes, so a cancel or a quit
        // stops it at once and a stalled fetch times out. As a write, quitting
        // waited for it to end.
        crate::engine::once_per_check(token, || {
            brew_update(cancel, || self.call(&["update"], cancel, false))?;
            Ok(())
        })
    }
    fn capabilities(&self) -> &[Capability] {
        CLEAN_CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        match detect_brew_prefix(&self.transport, "homebrew", cancel)? {
            Ok(path) => {
                self.prefix = Some(path);
                Ok(Availability::Available)
            }
            Err(unavailable) => Ok(unavailable),
        }
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let names = utf8("homebrew", self.call(&["formulae"], cancel, false)?)?;
        let matches: Vec<_> = names.lines().filter(|n| search_matches(n, query)).collect();
        if matches.iter().any(|n| !formula_name(n)) {
            return Err(invalid("homebrew", "invalid formula name"));
        }
        let mut found = std::mem::take(&mut self.found);
        let packages = found.search(
            &matches,
            "homebrew",
            || BrewDisk::find(&self.transport),
            |chunk| {
                let mut args = vec!["info", "--json=v2", "--formula", "--"];
                args.extend(chunk);
                Ok(self
                    .parse(self.call(&args, cancel, false)?)?
                    .into_iter()
                    .map(|d| d.package)
                    .collect())
            },
        );
        self.found = found;
        packages
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(self
            .parse(self.call(
                &["info", "--json=v2", "--formula", "--installed"],
                cancel,
                false,
            )?)?
            .into_iter()
            .map(|d| d.package)
            .collect())
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        let name = self.target(id)?;
        self.parse(self.call(
            &["info", "--json=v2", "--formula", "--", name],
            cancel,
            false,
        )?)?
        .into_iter()
        .find(|d| d.package.id == *id)
        .ok_or(EngineError::NotFound)
    }
    fn cleanup(&mut self, cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        /// "==> This operation would free approximately 18.2GB of disk space."
        fn brew_frees(preview: &str) -> Option<u64> {
            preview.lines().find_map(|line| {
                let size = line.split("would free approximately ").nth(1)?;
                crate::disk::parse_size(size.split_whitespace().next()?)
            })
        }
        fn plan(result: Completion) -> Result<Option<String>, EngineError> {
            let output = String::from_utf8(bytes("homebrew", result)?)
                .map_err(|error| invalid("homebrew", error))?;
            let output = output.trim();
            Ok((!output.is_empty()).then(|| output.to_owned()))
        }
        let (autoremove, cleanup) = std::thread::scope(|scope| {
            let cleanup = scope.spawn(|| self.call(&["cleanup", "--dry-run"], cancel, false));
            let autoremove = self.call(&["autoremove", "--dry-run"], cancel, false);
            (
                autoremove,
                cleanup.join().expect("brew cleanup preview panicked"),
            )
        });
        let mut items = Vec::new();
        if let Some(preview) = plan(autoremove?)? {
            items.push(CleanupItem {
                id: CleanupId {
                    backend: "homebrew".into(),
                    key: "autoremove".into(),
                },
                kind: CleanupKind::OrphanDependencies,
                title: "Unused Homebrew dependencies".into(),
                summary: "Formulae that no installed package needs anymore".into(),
                bytes: self.cellar_usage(&preview, cancel),
                preview,
                restorable: false,
            });
        }
        if let Some(preview) = plan(cleanup?)? {
            items.push(CleanupItem {
                id: CleanupId {
                    backend: "homebrew".into(),
                    key: "cleanup".into(),
                },
                kind: CleanupKind::PackageCache,
                title: "Old Homebrew downloads and versions".into(),
                summary: "Old files that brew cleanup would remove".into(),
                bytes: brew_frees(&preview),
                preview,
                restorable: false,
            });
        }
        Ok(items)
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        // A change can make what searches read out of date.
        self.found.clear();
        let args = match operation {
            Operation::Refresh { backend } if backend == "homebrew" => vec!["update"],
            Operation::Install(id) => vec!["install", "--formula", "--", self.target(id)?],
            Operation::Remove(id) => {
                vec!["uninstall", "--formula", "--force", "--", self.target(id)?]
            }
            Operation::Upgrade(id) => vec!["upgrade", "--formula", "--", self.target(id)?],
            Operation::UpgradeAll { backend } if backend == "homebrew" => {
                vec!["upgrade", "--formula"]
            }
            Operation::Clean(id) if id.backend == "homebrew" && id.key == "autoremove" => {
                vec!["autoremove"]
            }
            Operation::Clean(id) if id.backend == "homebrew" && id.key == "cleanup" => {
                vec!["cleanup"]
            }
            _ => return Err(invalid("homebrew", "foreign operation")),
        };
        progress(Progress::Message(
            "Running brew. If you cancel, PkgDeck waits for it to finish.".into(),
        ));
        let result = if args == ["update"] {
            brew_update(cancel, || self.call(&args, cancel, true))?
        } else {
            self.call(&args, cancel, true)?
        };
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }
}

impl<T: Transport> HomebrewCask<T> {
    fn call(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, EngineError> {
        brew_call(&self.transport, args, cancel, write)
    }
    /// The icon of the app an installed cask put in an Applications folder.
    fn cask_icon(&self, cask: &Cask, cancel: &Cancellation) -> Option<PathBuf> {
        let mut folders = vec![PathBuf::from("/Applications")];
        folders.extend(
            self.transport
                .env("HOME")
                .map(|home| PathBuf::from(home).join("Applications")),
        );
        let bundle = cask_bundle_in(&cask.artifacts, &cask.name, &folders)?;
        (self.icon)(&bundle, cancel)
    }
    /// `installable_only` drops casks this system cannot install; searches use
    /// it on Linux, while installed casks always stay listed.
    fn parse(
        &self,
        result: Completion,
        installable_only: bool,
        cancel: &Cancellation,
    ) -> Result<Vec<PackageDetails>, EngineError> {
        let report: CaskReport = json("homebrew-cask", result)?;
        let prefix = self
            .prefix
            .as_ref()
            .ok_or_else(|| invalid("homebrew-cask", "prefix not detected"))?;
        report
            .casks
            .into_iter()
            .filter(|c| !installable_only || cask_installs_here(c))
            .map(|c| {
                if !cask_token(&c.full_token) {
                    return Err(invalid("homebrew-cask", "invalid cask token"));
                }
                let installed = c.installed.clone().filter(|v| !v.is_empty());
                let icon = installed.as_ref().and_then(|_| self.cask_icon(&c, cancel));
                let display = c
                    .name
                    .iter()
                    .find(|n| !n.trim().is_empty())
                    .cloned()
                    .unwrap_or_else(|| c.full_token.clone());
                let homepage = c.homepage.filter(|home| !home.is_empty());
                Ok(PackageDetails {
                    package: Package {
                        id: PackageId {
                            backend: "homebrew-cask".into(),
                            name: c.full_token.clone(),
                            architecture: std::env::consts::ARCH.into(),
                            scope: Scope::Environment {
                                path: prefix.clone(),
                            },
                            remote: None,
                            reference: None,
                        },
                        display_name: display,
                        summary: c.desc.clone().unwrap_or_default(),
                        update: if c.outdated {
                            UpdateAvailability::Available
                        } else if installed.is_some() {
                            UpdateAvailability::Current
                        } else {
                            UpdateAvailability::Unknown
                        },
                        installed_version: installed,
                        candidate_version: c.version,
                        icon,
                        component_ids: vec![],
                        homepages: homepage.iter().cloned().collect(),
                        adopt_with: None,
                        waiting_until: None,
                    },
                    description: c.desc.unwrap_or_default(),
                    homepage,
                    dependencies: vec![],
                    data: None,
                })
            })
            .collect()
    }
    fn target<'a>(&self, id: &'a PackageId) -> Result<&'a str, EngineError> {
        brew_target(
            "homebrew-cask",
            self.prefix.as_ref(),
            cask_token,
            "foreign identity or invalid cask token",
            id,
        )
    }
}
/// What `brew upgrade` said about `token` before going on to the next cask:
/// its line, `Error: token: why`, and the lines of the reason after it. Lines
/// from `sudo` only belong to it when the reason says they're its output:
/// otherwise the next cask's `sudo` printed them.
fn cask_failure(stderr: &str, token: &str) -> Option<String> {
    let start = format!("Error: {token}: ");
    let mut lines = stderr.lines().skip_while(|line| !line.starts_with(&start));
    let first = lines.next()?;
    let has_output = first.ends_with("Here's the output:");
    let mut said = format!("{first}\n");
    for line in lines.take_while(|line| {
        !line.starts_with("Error: ")
            && !line.starts_with("Warning: ")
            && (has_output || !line.starts_with("sudo: "))
    }) {
        said.push_str(line);
        said.push('\n');
    }
    Some(said)
}
/// The line `brew upgrade` stopped on because of `token`, before updating
/// anything: `Error: Cask 'token' is not installed.`
fn cask_stopped_brew(stderr: &str, token: &str) -> Option<String> {
    let short = token.rsplit('/').next().unwrap_or(token);
    let line = stderr.lines().find(|line| {
        line.strip_prefix("Error: Cask '")
            .and_then(|rest| rest.split_once('\''))
            .is_some_and(|(name, _)| name == token || name == short)
    })?;
    Some(format!("{line}\n"))
}
/// Whether `casks` says `token` is at its latest version.
fn cask_is_current(casks: &[Cask], token: &str) -> bool {
    casks.iter().any(|cask| {
        cask.full_token == token && cask.installed.is_some() && cask.installed == cask.version
    })
}
/// Why `token` isn't updated in `casks`, when brew said all went well: it
/// skips some casks, such as disabled ones, and exits 0. None when `casks`
/// doesn't say otherwise.
fn left_behind(casks: &[Cask], token: &str) -> Option<EngineError> {
    let cask = casks.iter().find(|cask| cask.full_token == token)?;
    let installed = cask.installed.as_deref()?;
    (cask.version.as_deref() != Some(installed)).then(|| EngineError::Refused {
        backend: "homebrew-cask".into(),
        // Its row shows the version it's on. The refusal holds only PkgDeck's
        // words, so Activity can keep it.
        refusal: Refusal::Explained("Homebrew didn't update this cask or say why.".into()),
    })
}
impl<T: Transport> HomebrewCask<T> {
    /// What brew says about `tokens` now. Asked whatever the job's
    /// cancellation says: what happened has to be told either way. Empty when
    /// brew can't say, so nothing passes for updated or for left behind.
    fn cask_report(&self, tokens: &[&str]) -> Vec<Cask> {
        let mut args = vec!["info", "--json=v2", "--cask", "--"];
        args.extend(tokens);
        self.call(&args, &Cancellation::default(), false)
            .ok()
            .and_then(|read| serde_json::from_slice::<CaskReport>(&read.stdout).ok())
            .map_or_else(Vec::new, |report| report.casks)
    }
    /// A checked adoption when an app is already in the cask's place.
    fn adoption_plan(
        &self,
        token: &str,
        cancel: &Cancellation,
    ) -> Result<Option<adopt::Plan>, EngineError> {
        let Some(io) = &self.adoption else {
            return Ok(None);
        };
        let info: serde_json::Value = json(
            "homebrew-cask",
            self.call(&["info", "--json=v2", "--cask", "--", token], cancel, false)?,
        )?;
        adopt::plan(io.as_ref(), &info["casks"][0], cancel)
    }
}
impl<T: Transport> Backend for HomebrewCask<T> {
    /// Installing over an app already in place adopts it; the preview says
    /// so, and names the version and publisher that were checked.
    fn operation_plan(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        let Operation::Install(id) = operation else {
            return Ok(None);
        };
        let token = self.target(id)?;
        Ok(self
            .adoption_plan(token, cancel)?
            .map(|plan| TransactionPlan {
                operation: operation.clone(),
                native_preview: plan.preview(),
                changes: vec![PlannedChange {
                    action: PlannedAction::Install,
                    name: token.into(),
                    installed_version: Some(plan.version.clone()),
                    candidate_version: Some(plan.version.clone()),
                }],
                download_bytes: None,
                disk_bytes: None,
                restart_required: None,
                adopts: Some(plan.app.clone()),
            }))
    }
    fn id(&self) -> &str {
        "homebrew-cask"
    }
    fn has_update_index(&self) -> bool {
        true
    }
    fn arm_update_check(&mut self, token: Option<u64>) {
        self.update_check = token;
    }
    fn refresh_update_index(&mut self, cancel: &Cancellation) -> Result<(), EngineError> {
        let Some(token) = self.update_check else {
            return Ok(());
        };
        self.found.clear();
        crate::engine::once_per_check(token, || {
            brew_update(cancel, || self.call(&["update"], cancel, false))?;
            Ok(())
        })
    }
    fn capabilities(&self) -> &[Capability] {
        CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        let path = match detect_brew_prefix(&self.transport, "homebrew-cask", cancel)? {
            Ok(path) => path,
            Err(unavailable) => return Ok(unavailable),
        };
        self.prefix = Some(path);
        if !cfg!(target_os = "macos") {
            let version = bytes("homebrew-cask", self.call(&["--version"], cancel, false)?)?;
            if !linux_casks_supported(&String::from_utf8_lossy(&version)) {
                return Ok(Availability::Unavailable(
                    "Homebrew Casks on Linux need Homebrew 6.0 or later".into(),
                ));
            }
        }
        Ok(Availability::Available)
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let names = utf8("homebrew-cask", self.call(&["casks"], cancel, false)?)?;
        let matches: Vec<_> = names
            .lines()
            .filter(|n| !n.trim().is_empty() && search_matches(n, query))
            .collect();
        if matches.iter().any(|n| !cask_token(n)) {
            return Err(invalid("homebrew-cask", "invalid cask token"));
        }
        let mut found = std::mem::take(&mut self.found);
        let packages = found.search(
            &matches,
            "homebrew-cask",
            || BrewDisk::find(&self.transport),
            |chunk| {
                let mut args = vec!["info", "--json=v2", "--cask", "--"];
                args.extend(chunk);
                Ok(self
                    .parse(self.call(&args, cancel, false)?, true, cancel)?
                    .into_iter()
                    .map(|d| d.package)
                    .collect())
            },
        );
        self.found = found;
        packages
    }
    /// An exact name is looked up directly, which also finds casks in a tap
    /// that `brew casks` hasn't listed yet, and skips reading every cask.
    fn lookup(&mut self, name: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        if !cask_token(name) {
            return Ok(vec![]);
        }
        match self.call(&["info", "--json=v2", "--cask", "--", name], cancel, false) {
            Ok(result) => Ok(self
                .parse(result, true, cancel)?
                .into_iter()
                .map(|details| details.package)
                .collect()),
            // brew exits 1 for a name that is no cask, and for one it
            // won't read from an untrusted tap.
            Err(EngineError::Execution(ExecutionError::Failed(result)))
                if result.code == Some(1) =>
            {
                untrusted_tap("homebrew-cask", &result).map_or(Ok(vec![]), Err)
            }
            Err(error) => Err(error),
        }
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(self
            .parse(
                self.call(
                    &["info", "--json=v2", "--cask", "--installed"],
                    cancel,
                    false,
                )?,
                false,
                cancel,
            )?
            .into_iter()
            .map(|d| d.package)
            .collect())
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        let name = self.target(id)?;
        self.parse(
            self.call(&["info", "--json=v2", "--cask", "--", name], cancel, false)?,
            false,
            cancel,
        )?
        .into_iter()
        .find(|d| d.package.id == *id)
        .ok_or(EngineError::NotFound)
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        // A change can make what searches read out of date.
        self.found.clear();
        let args = match operation {
            // brew update refreshes formulae and casks together; both Homebrew
            // backends run it so each Refresh honestly refreshes its metadata.
            Operation::Refresh { backend } if backend == "homebrew-cask" => vec!["update"],
            Operation::Install(id) => {
                let token = self.target(id)?;
                if let (Some(io), Some(plan)) = (&self.adoption, self.adoption_plan(token, cancel)?)
                {
                    return adopt::run(
                        io.as_ref(),
                        &plan,
                        cancel,
                        progress,
                        &mut || {
                            self.call(&["install", "--cask", "--adopt", "--", token], cancel, true)
                        },
                        // brew list rejects a tap cask's full name; brew info
                        // takes both and reports the installed version.
                        &mut || {
                            self.call(
                                &["info", "--json=v2", "--cask", "--", token],
                                &Cancellation::default(),
                                false,
                            )
                            .ok()
                            .and_then(|done| {
                                serde_json::from_slice::<serde_json::Value>(&done.stdout).ok()
                            })
                            .is_some_and(|info| {
                                info["casks"][0]["installed"]
                                    .as_str()
                                    .is_some_and(|version| !version.is_empty())
                            })
                        },
                    );
                }
                vec!["install", "--cask", "--", token]
            }
            Operation::Remove(id) => {
                vec!["uninstall", "--cask", "--force", "--", self.target(id)?]
            }
            Operation::Upgrade(id) => vec!["upgrade", "--cask", "--", self.target(id)?],
            Operation::UpgradeAll { backend } if backend == "homebrew-cask" => {
                vec!["upgrade", "--cask"]
            }
            _ => return Err(invalid("homebrew-cask", "foreign operation")),
        };
        progress(Progress::Message(
            "Running brew. If you cancel, PkgDeck waits for it to finish.".into(),
        ));
        let result = if args == ["update"] {
            brew_update(cancel, || self.call(&args, cancel, true))?
        } else {
            self.call(&args, cancel, true)?
        };
        if let Operation::Upgrade(id) = operation {
            let token = self.target(id)?;
            if let Some(error) = left_behind(&self.cask_report(&[token]), token) {
                return Err(error);
            }
        }
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }
    /// Updates casks with one `brew`, so the password it asks for covers
    /// them all. It reports a cask that fails and goes on with the next, so
    /// each gets its own result. A cask it stops on, before it updates
    /// anything, is left out and the rest get another `brew` together. Only
    /// when brew's words name none of them do they run on their own.
    fn execute_joined(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Option<Vec<Result<OperationOutcome, EngineError>>> {
        let tokens = operations
            .iter()
            .map(|operation| match operation {
                Operation::Upgrade(id) => self.target(id),
                _ => Err(invalid("homebrew-cask", "foreign operation")),
            })
            .collect::<Result<Vec<&str>, EngineError>>();
        let tokens = match tokens {
            Ok(tokens) => tokens,
            Err(error) => return Some(vec![Err(error); operations.len()]),
        };
        self.found.clear();
        progress(Progress::Message(
            "Running brew. If you cancel, PkgDeck waits for it to finish.".into(),
        ));
        let mut results = vec![None; operations.len()];
        let mut pending: Vec<usize> = (0..operations.len()).collect();
        while !pending.is_empty() {
            let names: Vec<&str> = pending.iter().map(|at| tokens[*at]).collect();
            let mut args = vec!["upgrade", "--cask", "--"];
            args.extend(&names);
            let failed = match self.call(&args, cancel, true) {
                Ok(result) => {
                    let report = self.cask_report(&names);
                    for at in pending.drain(..) {
                        results[at] = Some(left_behind(&report, tokens[at]).map_or_else(
                            || {
                                Ok(OperationOutcome {
                                    cancellation_deferred: result.cancellation_deferred,
                                })
                            },
                            Err,
                        ));
                    }
                    continue;
                }
                Err(EngineError::Execution(ExecutionError::Failed(result))) => result,
                Err(error) => {
                    // Lost sight of it, not stopped: it may have finished some.
                    let lost = matches!(error, EngineError::Execution(ExecutionError::Io(_)));
                    let report = if lost {
                        self.cask_report(&names)
                    } else {
                        vec![]
                    };
                    for at in pending.drain(..) {
                        results[at] = Some(if cask_is_current(&report, tokens[at]) {
                            Ok(OperationOutcome::default())
                        } else {
                            Err(error.clone())
                        });
                    }
                    continue;
                }
            };
            let report = self.cask_report(&names);
            let stderr = String::from_utf8_lossy(&failed.stderr);
            let before = pending.len();
            pending.retain(|at| {
                let token = tokens[*at];
                let said =
                    cask_failure(&stderr, token).or_else(|| cask_stopped_brew(&stderr, token));
                results[*at] = if let Some(said) = said {
                    Some(Err(EngineError::Execution(ExecutionError::Failed(
                        Completion {
                            stdout: vec![],
                            stderr: said.into_bytes(),
                            ..failed.clone()
                        },
                    ))))
                } else if cask_is_current(&report, token) {
                    Some(Ok(OperationOutcome {
                        cancellation_deferred: failed.cancellation_deferred,
                    }))
                } else {
                    None
                };
                results[*at].is_none()
            });
            if pending.len() == before {
                for at in pending.drain(..) {
                    results[at] = Some(if before == 1 {
                        Err(EngineError::Execution(ExecutionError::Failed(
                            failed.clone(),
                        )))
                    } else {
                        self.execute(&operations[at], cancel, progress)
                    });
                }
            }
        }
        Some(results.into_iter().flatten().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers every `brew` command with what `answer` prints for it.
    struct Brew<F: Fn(&str) -> &'static [u8] + Send + Sync>(F);
    impl<F: Fn(&str) -> &'static [u8] + Send + Sync> Transport for Brew<F> {
        fn brew(
            &self,
            args: &[OsString],
            _: &Cancellation,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            let line: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
            Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: (self.0)(&line.join(" ")).to_vec(),
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })
        }
    }
    const PREFIX: &str = "/home/linuxbrew/.linuxbrew";

    struct InstalledCask {
        home: PathBuf,
        report: Vec<u8>,
    }
    impl Transport for InstalledCask {
        fn brew(
            &self,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: self.report.clone(),
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })
        }
        fn env(&self, name: &str) -> Option<OsString> {
            (name == "HOME").then(|| self.home.clone().into_os_string())
        }
    }

    #[test]
    fn cask_detect_reports_unavailable_when_brew_is_disabled() {
        struct MissingBrew;
        impl Transport for MissingBrew {
            fn brew(
                &self,
                _: &[OsString],
                _: &Cancellation,
                _: bool,
            ) -> Result<Completion, ExecutionError> {
                Err(ExecutionError::Disabled("brew not found".into()))
            }
        }
        assert_eq!(
            HomebrewCask::new(MissingBrew)
                .detect(&Cancellation::default())
                .unwrap(),
            Availability::Unavailable("brew not found".into())
        );
    }

    #[test]
    fn output_that_is_not_text_is_invalid() {
        let cancel = Cancellation::default();
        assert!(Homebrew::new(Brew(|_| b"\xff")).detect(&cancel).is_err());
        assert!(Homebrew::new(Brew(|_| b"\xff")).cleanup(&cancel).is_err());
    }

    #[test]
    fn nothing_to_clean_offers_no_cleanup() {
        let items = Homebrew::new(Brew(|_| b"\n"))
            .cleanup(&Cancellation::default())
            .unwrap();
        assert!(items.is_empty());
    }

    #[test]
    fn the_brew_retry_wait_does_not_sleep_at_the_wake_time() {
        let before = std::time::Instant::now();
        let wake = before + Duration::from_nanos(1);
        let mut ticks = [before, wake, wake + Duration::from_nanos(1)].into_iter();
        let mut sleeps = 0;
        wait_before_retry(
            wake,
            &Cancellation::default(),
            || ticks.next().expect("finish by the tick after wake"),
            |duration| {
                assert!(!duration.is_zero());
                sleeps += 1;
            },
        )
        .expect("wait for the next brew retry");
        assert_eq!(sleeps, 1);
    }

    #[test]
    fn the_autoremove_preview_counts_only_bare_formulae_in_the_cellar() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-brew-cellar-size-{}", std::process::id()));
        let cellar = root.join("Cellar");
        for (name, bytes) in [
            ("orphan", 8192),
            ("tap/home/other", 16384),
            ("!status", 32768),
        ] {
            let dir = cellar.join(name);
            std::fs::create_dir_all(&dir).expect("create the fixture keg");
            std::fs::write(dir.join("data"), vec![1; bytes]).expect("write the fixture keg");
        }
        let commands = std::sync::Mutex::new(Vec::new());
        let mut brew = Homebrew::new(Brew(|line| {
            commands
                .lock()
                .expect("record fixture commands")
                .push(line.to_owned());
            match line {
                "autoremove --dry-run" => b"orphan\ntap/home/other\n!status\n",
                _ => b"",
            }
        }));
        brew.prefix = Some(root.clone());
        let cancel = Cancellation::default();
        let items = brew.cleanup(&cancel).expect("read the cleanup preview");
        let orphan = crate::disk::usage(&cellar.join("orphan"), &cancel);
        std::fs::remove_dir_all(root).expect("remove the fixture cellar");

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id.key, "autoremove");
        // Both previews run at the same time, so either can come first.
        let mut commands = commands.into_inner().expect("read fixture commands");
        commands.sort();
        assert_eq!(commands, ["autoremove --dry-run", "cleanup --dry-run"]);
        assert!(orphan > 1, "the orphan uses real space");
        assert_eq!(items[0].bytes, Some(orphan));
    }

    #[test]
    fn casks_need_the_detected_prefix() {
        let error = HomebrewCask::new(Brew(|_| br#"{"casks":[]}"#))
            .installed(&Cancellation::default())
            .unwrap_err();
        assert!(error.to_string().contains("prefix not detected"));
    }

    #[test]
    fn installed_casks_without_a_home_folder_have_no_icon() {
        let mut casks = HomebrewCask::new(Brew(|_| {
            br#"{"casks":[{"full_token":"firefox","name":["Firefox"],"desc":"Web browser","homepage":null,"version":"2.0","installed":"2.0","outdated":false}]}"#
        }));
        casks.prefix = Some(PREFIX.into());
        let rows = casks.installed(&Cancellation::default()).unwrap();
        assert_eq!(rows[0].display_name, "Firefox");
        assert_eq!(rows[0].icon, None);
    }

    #[test]
    fn an_installed_cask_looks_in_the_home_applications_folder() {
        let home = std::env::temp_dir().join(format!("pkgdeck-cask-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("Applications")).unwrap();
        // A name that no /Applications folder holds: that folder is looked
        // in first.
        let app = format!("PkgDeck Fixture {}.app", std::process::id());
        let report = serde_json::json!({"casks": [{
            "full_token": "fixture-cask", "name": ["Fixture app"], "desc": "Fixture",
            "homepage": null, "version": "2.0", "installed": "2.0", "outdated": false,
            "artifacts": [{"app": [app]}]
        }]});
        let mut casks = HomebrewCask::new(InstalledCask {
            home: home.clone(),
            report: serde_json::to_vec(&report).unwrap(),
        });
        casks.prefix = Some(PREFIX.into());
        // The reader of icons says which bundle it was given.
        casks.icon = |bundle, _| Some(bundle.join("icon.png"));
        // The folder holds no app yet: nothing is read.
        let rows = casks.installed(&Cancellation::default()).unwrap();
        assert_eq!(rows[0].icon, None);
        let bundle = home.join("Applications").join(&app);
        std::fs::create_dir(&bundle).unwrap();
        let rows = casks.installed(&Cancellation::default()).unwrap();
        assert_eq!(rows[0].icon, Some(bundle.join("icon.png")));
        // An app whose icon can't be read has none.
        casks.icon = |_, _| None;
        let rows = casks.installed(&Cancellation::default()).unwrap();
        assert_eq!(rows[0].icon, None);
        std::fs::remove_dir_all(home).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_installed_cask_publishes_the_icon_from_its_app_bundle() {
        const FIXTURE: &str = "PKGDECK_TEST_BREW_ICON_HOME";
        const PREFIX: &str = "pkgdeck-brew-icon-";
        let Some(home) = std::env::var_os(FIXTURE).map(PathBuf::from) else {
            let home = std::env::temp_dir().join(format!("{PREFIX}{}", std::process::id()));
            std::fs::create_dir(&home).expect("create the temporary cask home");
            let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args(["--exact", "backends::homebrew::tests::the_installed_cask_publishes_the_icon_from_its_app_bundle"])
                .env(FIXTURE, &home)
                .env("XDG_CACHE_HOME", home.join("cache"))
                .env_remove("PKGDECK_NO_CACHE")
                .output()
                .expect("test the cask icon in a private cache");
            std::fs::remove_dir_all(home).expect("remove the private cask cache");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            return;
        };
        let bundle = home
            .file_name()
            .expect("fixture home name")
            .to_string_lossy();
        assert!(bundle.starts_with(PREFIX));
        assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
        assert_eq!(
            std::env::var_os("XDG_CACHE_HOME"),
            Some(home.join("cache").into_os_string())
        );
        let contents = home
            .join("Applications")
            .join(format!("{bundle}.app/Contents"));
        std::fs::create_dir_all(contents.join("Resources")).expect("create a fixture app bundle");
        std::fs::write(
            contents.join("Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIconFile</key><string>Icon</string></dict></plist>"#,
        ).expect("write the plist read by plutil");
        use base64::Engine as _;
        let png = base64::engine::general_purpose::STANDARD
            .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGMwrd75HwAEuwJpLzuvhgAAAABJRU5ErkJggg==")
            .expect("decode a real one-pixel PNG");
        let mut icns = b"icns".to_vec();
        icns.extend_from_slice(&(16 + png.len() as u32).to_be_bytes());
        icns.extend_from_slice(b"ic07");
        icns.extend_from_slice(&(8 + png.len() as u32).to_be_bytes());
        icns.extend_from_slice(&png);
        std::fs::write(contents.join("Resources/Icon.icns"), icns).expect("write the fixture icon");

        let report = serde_json::json!({"casks": [{
            "full_token": "fixture-cask", "name": ["Fixture app"], "installed": "1.0",
            "version": "1.0", "outdated": false, "artifacts": [{"app": [format!("{bundle}.app")]}]
        }]});
        let mut casks = HomebrewCask::new(InstalledCask {
            home: home.clone(),
            report: serde_json::to_vec(&report).expect("encode the installed cask"),
        });
        casks.prefix = Some(home.clone());
        let rows = casks
            .installed(&Cancellation::default())
            .expect("list the installed cask");
        assert_eq!(rows.len(), 1);
        let icon = rows[0]
            .icon
            .as_ref()
            .expect("publish an icon for the installed cask");
        assert!(icon.starts_with(home.join("cache/pkgdeck/app-icons")));
        assert_eq!(std::fs::read(icon).expect("read the published icon"), png);
    }

    #[test]
    fn cask_info_that_is_not_json_blocks_adoption() {
        let mut casks =
            HomebrewCask::new(Brew(|_| b"not json")).adopting(Box::new(adopt::tests::fake()));
        casks.prefix = Some(PREFIX.into());
        let id = PackageId {
            backend: "homebrew-cask".into(),
            name: "visual-studio-code".into(),
            architecture: std::env::consts::ARCH.into(),
            scope: Scope::Environment {
                path: PREFIX.into(),
            },
            remote: None,
            reference: None,
        };
        assert!(matches!(
            casks.operation_plan(&Operation::Install(id), &Cancellation::default()),
            Err(EngineError::InvalidResponse { .. })
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn enabling_native_adoption_checks_cask_metadata_before_offering_the_install() {
        let mut casks = HomebrewCask::new(Brew(|_| b"not json"));
        casks.prefix = Some(PREFIX.into());
        let operation = Operation::Install(PackageId {
            backend: "homebrew-cask".into(),
            name: "fixture-app".into(),
            architecture: std::env::consts::ARCH.into(),
            scope: Scope::Environment {
                path: PREFIX.into(),
            },
            remote: None,
            reference: None,
        });
        let cancel = Cancellation::default();
        assert!(casks
            .operation_plan(&operation, &cancel)
            .expect("without adoption, use the normal install")
            .is_none());
        assert!(matches!(
            casks.with_adoption().operation_plan(&operation, &cancel),
            Err(EngineError::InvalidResponse { .. })
        ));
    }
}
