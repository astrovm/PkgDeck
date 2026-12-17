//! macOS bundle inventory. It lists apps and removes them (to the Trash, or
//! through Homebrew for casks); it never installs or updates. A cask
//! suggestion never authorizes a write.
use super::*;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

const ID: &str = "macos-apps";
const MAX_ENTRIES: usize = 4096;

/// A folder's entries, each read as the listing goes.
type Entries = Box<dyn Iterator<Item = std::io::Result<PathBuf>>>;

trait AppIo: Send {
    fn read_dir(&self, path: &Path) -> std::io::Result<Entries> {
        Ok(Box::new(
            fs::read_dir(path)?.map(|entry| entry.map(|entry| entry.path())),
        ))
    }
    fn symlink_metadata(&self, path: &Path) -> std::io::Result<fs::Metadata> {
        fs::symlink_metadata(path)
    }
    fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
        fs::canonicalize(path)
    }
    fn plist(&self, path: &Path, cancel: &Cancellation) -> Result<Value, EngineError>;
    fn ownership(
        &self,
        cancel: &Cancellation,
    ) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError>;
}

/// plutil, pkgutil and Homebrew's Caskroom. Only a Mac has them. Tests
/// build this everywhere and answer its commands.
#[cfg(any(target_os = "macos", test))]
struct NativeApps<R = Host>(R);

/// The commands [`NativeApps`] runs; tests answer them instead.
#[cfg(any(target_os = "macos", test))]
trait Commands: Send {
    fn read(
        &self,
        executable: &Path,
        args: &[OsString],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError>;
    fn brew(&self, args: &[OsString], cancel: &Cancellation) -> Result<Completion, ExecutionError>;
}

#[cfg(any(target_os = "macos", test))]
impl Commands for Host {
    fn read(
        &self,
        executable: &Path,
        args: &[OsString],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        Host::read(self, executable, args, limits, cancel)
    }
    fn brew(&self, args: &[OsString], cancel: &Cancellation) -> Result<Completion, ExecutionError> {
        Host::brew(self, args, cancel, false)
    }
}

/// Elsewhere there are no app bundles to read and no casks that own them.
#[cfg(not(target_os = "macos"))]
struct NoApps;

#[cfg(not(target_os = "macos"))]
impl AppIo for NoApps {
    fn plist(&self, _: &Path, _: &Cancellation) -> Result<Value, EngineError> {
        Err(macos_only())
    }
    fn ownership(&self, _: &Cancellation) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
        Err(macos_only())
    }
}

#[cfg(not(target_os = "macos"))]
fn macos_only() -> EngineError {
    EngineError::Unavailable {
        backend: ID.into(),
        reason: "Application bundle discovery requires macOS".into(),
    }
}

/// The icon of the installed app at `bundle`, for sources that know where it
/// is but haven't read it. Only a Mac has them.
#[cfg(target_os = "macos")]
pub(super) fn app_icon(bundle: &Path, cancel: &Cancellation) -> Option<PathBuf> {
    let plist = NativeApps(Host::current())
        .plist(&bundle.join("Contents/Info.plist"), cancel)
        .ok()?;
    super::mac_icons::user_bundle_icon(bundle, &plist, cancel)
}
#[cfg(not(target_os = "macos"))]
pub(super) fn app_icon(_: &Path, _: &Cancellation) -> Option<PathBuf> {
    None
}

#[cfg(any(target_os = "macos", test))]
impl<R: Commands> AppIo for NativeApps<R> {
    fn plist(&self, path: &Path, cancel: &Cancellation) -> Result<Value, EngineError> {
        let metadata = fs::metadata(path).map_err(ExecutionError::from)?;
        if !metadata.is_file() || metadata.len() > 1024 * 1024 {
            return Err(invalid(ID, "app metadata is not a bounded regular file"));
        }
        // plutil handles both binary and XML plists; it never launches the app.
        let result = self.0.read(
            Path::new("/usr/bin/plutil"),
            &[
                "-convert".into(),
                "json".into(),
                "-o".into(),
                "-".into(),
                "--".into(),
                path.into(),
            ],
            Limits {
                timeout: Duration::from_secs(5),
                output_bytes: 1024 * 1024,
            },
            cancel,
        )?;
        serde_json::from_slice(&bytes(ID, result)?).map_err(|e| invalid(ID, e))
    }

    fn ownership(
        &self,
        cancel: &Cancellation,
    ) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
        let root = bytes(ID, self.0.brew(&["--caskroom".into()], cancel)?)?;
        let root = PathBuf::from(
            std::str::from_utf8(&root)
                .map_err(|e| invalid(ID, e))?
                .trim(),
        );
        if !root.is_absolute() {
            return Err(invalid(ID, "Homebrew returned a relative Caskroom"));
        }
        let installed = bytes(
            ID,
            self.0.brew(
                &[
                    "info".into(),
                    "--json=v2".into(),
                    "--cask".into(),
                    "--installed".into(),
                ],
                cancel,
            )?,
        )?;
        let mut owners = cask_owners(&root, &installed)?;
        for (cask, patterns) in receipt_patterns(&installed)? {
            for id in patterns
                .iter()
                .flat_map(|pattern| self.receipts(pattern, cancel))
                .collect::<BTreeSet<_>>()
            {
                for bundle in self.receipt_bundles(&id, cancel)? {
                    if let Ok(target) = fs::canonicalize(&bundle) {
                        owners.entry(target).or_default().push(cask.clone());
                    }
                }
            }
        }
        for names in owners.values_mut() {
            names.sort();
            names.dedup();
        }
        Ok(owners)
    }
}

#[cfg(any(target_os = "macos", test))]
impl<R: Commands> NativeApps<R> {
    fn pkgutil(&self, args: &[&str], cancel: &Cancellation) -> Result<Completion, EngineError> {
        Ok(self.0.read(
            Path::new("/usr/sbin/pkgutil"),
            &args.iter().map(OsString::from).collect::<Vec<_>>(),
            Limits {
                timeout: Duration::from_secs(10),
                output_bytes: 8 * 1024 * 1024,
            },
            cancel,
        )?)
    }
    /// Installed receipt IDs matching a cask's `uninstall pkgutil:` pattern,
    /// which Homebrew treats as a regular expression. No match is not an error.
    fn receipts(&self, pattern: &str, cancel: &Cancellation) -> Vec<String> {
        match self.pkgutil(&[&format!("--pkgs={pattern}")], cancel) {
            Ok(result) if result.code == Some(0) && !result.truncated => {
                String::from_utf8_lossy(&result.stdout)
                    .lines()
                    .map(str::trim)
                    .filter(|id| receipt_id(id))
                    .map(str::to_owned)
                    .collect()
            }
            _ => vec![],
        }
    }
    fn receipt_bundles(
        &self,
        id: &str,
        cancel: &Cancellation,
    ) -> Result<Vec<PathBuf>, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let (Ok(info), Ok(files)) = (
            self.pkgutil(&["--pkg-info", id], cancel),
            self.pkgutil(&["--files", id], cancel),
        ) else {
            return Ok(vec![]);
        };
        if info.code != Some(0) || files.code != Some(0) || info.truncated || files.truncated {
            return Ok(vec![]);
        }
        Ok(receipt_bundles(
            &String::from_utf8_lossy(&info.stdout),
            &String::from_utf8_lossy(&files.stdout),
        ))
    }
}

#[cfg(any(target_os = "macos", test))]
fn receipt_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The receipt patterns each installed cask names in `uninstall pkgutil:`.
/// A cask that runs an installer package leaves no app link, but its uninstall
/// step names the receipts the package wrote.
#[cfg(any(target_os = "macos", test))]
fn receipt_patterns(data: &[u8]) -> Result<Vec<(String, Vec<String>)>, EngineError> {
    #[derive(Deserialize)]
    struct InstalledCask {
        full_token: String,
        installed: Option<String>,
        artifacts: Vec<Value>,
    }
    #[derive(Deserialize)]
    struct Report {
        casks: Vec<InstalledCask>,
    }
    let report: Report = serde_json::from_slice(data).map_err(|e| invalid(ID, e))?;
    Ok(report
        .casks
        .into_iter()
        .filter(|cask| cask.installed.is_some() && cask_token(&cask.full_token))
        .filter_map(|cask| {
            let patterns: Vec<String> = cask
                .artifacts
                .iter()
                .filter_map(|artifact| artifact.get("uninstall")?.as_array())
                .flatten()
                .filter_map(|step| step.get("pkgutil"))
                .flat_map(|value| match value {
                    Value::String(pattern) => vec![pattern.clone()],
                    Value::Array(patterns) => patterns
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect(),
                    _ => vec![],
                })
                .filter(|pattern| {
                    !pattern.is_empty()
                        && pattern.len() <= 255
                        && !pattern.chars().any(char::is_control)
                })
                .collect();
            (!patterns.is_empty()).then_some((cask.full_token, patterns))
        })
        .collect())
}

/// App bundles a receipt installed: its location when that is a bundle, or
/// each listed `.app` that is not inside another bundle.
#[cfg(any(target_os = "macos", test))]
fn receipt_bundles(info: &str, files: &str) -> Vec<PathBuf> {
    let field = |name: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(name))
            .map(str::trim)
    };
    let (Some(volume), Some(location)) = (field("volume:"), field("location:")) else {
        return vec![];
    };
    let volume = Path::new(volume);
    // Packages installed at the volume root report their location as `/`.
    let location = if location == "/" { "" } else { location };
    if !volume.is_absolute() || !(location.is_empty() || relative_artifact(Path::new(location))) {
        return vec![];
    }
    let base = volume.join(location);
    let is_bundle = |path: &Path| path.extension().is_some_and(|ext| ext == "app");
    if is_bundle(&base) {
        return vec![base];
    }
    files
        .lines()
        .map(Path::new)
        .filter(|path| relative_artifact(path) && is_bundle(path))
        .filter(|path| path.ancestors().skip(1).all(|parent| !is_bundle(parent)))
        .map(|path| base.join(path))
        .collect()
}

fn relative_artifact(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// Homebrew leaves an app-artifact symlink in its installed version directory.
/// Match its canonical destination, never just the app name or bundle ID. Only
/// records from `brew info --installed` participate; stale staging directories
/// and a second copy of the same app do not establish ownership. A renamed
/// cask keeps its Caskroom folder under an old token, and its current
/// definition may no longer list the app it installed, so its installed
/// version folder is also searched for app links under each old token.
#[cfg(any(target_os = "macos", test))]
fn cask_owners(root: &Path, data: &[u8]) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
    #[derive(Deserialize)]
    struct InstalledCask {
        token: String,
        full_token: String,
        installed: Option<String>,
        artifacts: Vec<Value>,
        #[serde(default)]
        old_tokens: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Report {
        casks: Vec<InstalledCask>,
    }
    let report: Report = serde_json::from_slice(data).map_err(|e| invalid(ID, e))?;
    let mut owners: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for cask in report.casks {
        let Some(version) = cask.installed else {
            continue;
        };
        if !cask_token(&cask.token)
            || cask.token.contains('/')
            || !cask_token(&cask.full_token)
            || !relative_artifact(Path::new(&version))
            || Path::new(&version).components().count() != 1
        {
            return Err(invalid(ID, "invalid installed cask identity"));
        }
        let mut links = BTreeSet::new();
        for artifact in cask.artifacts {
            let Some(source) = artifact
                .get("app")
                .and_then(Value::as_array)
                .and_then(|app| app.first())
                .and_then(Value::as_str)
            else {
                continue;
            };
            if !relative_artifact(Path::new(source)) {
                return Err(invalid(ID, "invalid Homebrew app artifact"));
            }
            links.insert(root.join(&cask.token).join(&version).join(source));
        }
        for old in cask
            .old_tokens
            .iter()
            .filter(|old| cask_token(old) && !old.contains('/'))
        {
            let folder = root.join(old).join(&version);
            let Ok(entries) = fs::read_dir(&folder) else {
                continue;
            };
            links.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| path.extension().is_some_and(|ext| ext == "app")),
            );
        }
        for link in links {
            if fs::symlink_metadata(&link).is_ok_and(|m| m.file_type().is_symlink()) {
                if let Ok(target) = fs::canonicalize(&link) {
                    owners
                        .entry(target)
                        .or_default()
                        .push(cask.full_token.clone());
                }
            }
        }
    }
    for names in owners.values_mut() {
        names.sort();
        names.dedup();
    }
    Ok(owners)
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
}

fn cask_candidate(bundle_id: &str) -> Option<&'static str> {
    match bundle_id {
        "com.microsoft.VSCode" => Some("visual-studio-code"),
        "org.mozilla.firefox" => Some("firefox"),
        "md.obsidian" => Some("obsidian"),
        _ => None,
    }
}

/// How many "Name N.app" spellings the Trash is searched for a free name.
const TRASH_NAMES: usize = 100;

/// Why PkgDeck won't make a change, or can't finish one, in its own words.
pub(super) fn refused(backend: &str, reason: impl Into<String>) -> EngineError {
    EngineError::Refused {
        backend: backend.into(),
        refusal: Refusal::Explained(reason.into()),
    }
}

/// The path people see. mas reports App Store apps through the Data
/// volume's firmlink (`/System/Volumes/Data/Applications/…`).
pub(super) fn visible(path: &Path) -> PathBuf {
    path.strip_prefix("/System/Volumes/Data")
        .map_or_else(|_| path.to_owned(), |rest| Path::new("/").join(rest))
}

/// Apps that come with macOS live on the sealed system volume (Safari in its
/// Cryptex, reached through an alias in /Applications); System Integrity
/// Protection's restricted flag marks any other protected item.
fn part_of_macos(path: &Path) -> bool {
    let canonical = visible(&fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()));
    canonical.starts_with("/System") || restricted(&canonical)
}

/// Whether a file's flags have `SF_RESTRICTED` of `<sys/stat.h>`.
#[cfg(any(target_os = "macos", test))]
fn sip_restricted(flags: u32) -> bool {
    flags & 0x0008_0000 != 0
}

#[cfg(target_os = "macos")]
fn restricted(path: &Path) -> bool {
    use std::os::macos::fs::MetadataExt;
    fs::symlink_metadata(path).is_ok_and(|m| sip_restricted(m.st_flags()))
}

#[cfg(not(target_os = "macos"))]
fn restricted(_: &Path) -> bool {
    false
}

/// Takes an app bundle off the Mac by moving it to the Trash, where it can
/// be put back. The Mac App Store source and this inventory share it.
pub(super) struct Remover<'a> {
    pub(super) transport: &'a dyn Transport,
    /// The person PkgDeck runs for; their Trash receives the app.
    pub(super) uid: u32,
    pub(super) backend: &'static str,
}

impl Remover<'_> {
    /// Refuses what must stay: parts of macOS, aliases, and open apps. Also
    /// refuses to start as root, whose Trash is not the person's.
    pub(super) fn check(
        &self,
        name: &str,
        path: &Path,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        if self.uid == 0 {
            return Err(ExecutionError::RunsAsRoot.into());
        }
        if part_of_macos(path) {
            return Err(refused(
                self.backend,
                format!("{name} is part of macOS, so PkgDeck won't remove it."),
            ));
        }
        let metadata = fs::symlink_metadata(path).map_err(|_| EngineError::NotFound)?;
        if metadata.file_type().is_symlink() {
            return Err(refused(
                self.backend,
                // The path can come from mas: name only the app.
                format!("{name} is an alias, not the app itself. Remove the app it points to."),
            ));
        }
        let output = self
            .transport
            .macos_tool(
                Path::new("/bin/ps"),
                &["-axww".into(), "-o".into(), "comm=".into()],
                cancel,
                false,
            )
            .map_err(EngineError::from)
            .and_then(|result| bytes(self.backend, result))?;
        let open = String::from_utf8_lossy(&output)
            .lines()
            .any(|line| visible(Path::new(line.trim())).starts_with(path));
        if open {
            return Err(refused(
                self.backend,
                format!("{name} is open. Quit it, then remove it again."),
            ));
        }
        Ok(())
    }

    /// Moves the bundle to the Trash and checks that it left. An app the
    /// person owns in a folder they can change goes through `/usr/bin/trash`
    /// with no prompt; anything else (App Store apps belong to root) is moved
    /// by the system's `mv` after the administrator password prompt.
    pub(super) fn trash(
        &self,
        name: &str,
        path: &Path,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        use std::os::unix::fs::MetadataExt;
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let metadata = fs::symlink_metadata(path).map_err(|_| EngineError::NotFound)?;
        let owned = metadata.uid() == self.uid
            && path.parent().is_some_and(|parent| {
                rustix::fs::access(parent, rustix::fs::Access::WRITE_OK).is_ok()
            });
        let result = if owned {
            progress(Progress::Message(format!("Moving {name} to the Trash…")));
            self.transport.macos_tool(
                Path::new("/usr/bin/trash"),
                &["-s".into(), path.into()],
                cancel,
                true,
            )
        } else {
            let destination = self.destination(path)?;
            progress(Progress::Message(format!(
                "Moving {name} to the Trash. It belongs to the system, so macOS asks for an administrator password."
            )));
            self.transport.system_manager(
                "mv",
                &["-n".into(), "--".into(), path.into(), destination.into()],
                cancel,
                true,
            )
        }?;
        if result.code != Some(0) {
            if String::from_utf8_lossy(&result.stderr).contains("sudo:") {
                return Err(ExecutionError::AuthorizationDenied.into());
            }
            return Err(ExecutionError::Failed(result).into());
        }
        if fs::symlink_metadata(path).is_ok() {
            return Err(refused(
                self.backend,
                format!("{name} is still in its folder after moving it to the Trash."),
            ));
        }
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }

    /// A free name in the person's Trash, the way Finder numbers copies.
    fn destination(&self, path: &Path) -> Result<PathBuf, EngineError> {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let home = self
            .transport
            .env("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or_else(|| {
                refused(
                    self.backend,
                    "PkgDeck can't find your home folder, so it has no Trash to use.",
                )
            })?;
        let trash = home.join(".Trash");
        if fs::symlink_metadata(&trash).is_err() {
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&trash)
                .map_err(ExecutionError::from)?;
        }
        // The Trash must be the home owner's own folder, never an alias
        // that sends the app somewhere else.
        let home_owner = fs::metadata(&home).map_err(ExecutionError::from)?.uid();
        if !fs::symlink_metadata(&trash).is_ok_and(|m| m.is_dir() && m.uid() == home_owner) {
            return Err(refused(
                self.backend,
                // Activity keeps this sentence: no home path in it.
                "Your Trash isn't a folder you own, so PkgDeck won't move apps into it.",
            ));
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        (1..=TRASH_NAMES)
            .map(|n| match n {
                1 => trash.join(format!("{stem}.app")),
                n => trash.join(format!("{stem} {n}.app")),
            })
            .find(|candidate| fs::symlink_metadata(candidate).is_err())
            .ok_or_else(|| {
                refused(self.backend, format!(
                    "The Trash already holds {TRASH_NAMES} apps named {stem}. Empty it, then try again."
                ))
            })
    }
}

/// One listed bundle and the identity its removal is checked against.
#[derive(Clone)]
struct Listed {
    details: PackageDetails,
    bundle_id: Option<String>,
    canonical: PathBuf,
}

pub struct MacApps {
    roots: Vec<(PathBuf, Scope)>,
    io: Box<dyn AppIo>,
    snapshot: Option<Vec<Listed>>,
    scan_errors: Vec<EngineError>,
    exact_query: bool,
    selected: Option<Listed>,
    /// Runs Homebrew, the Trash and the password prompt for removals.
    transport: Box<dyn Transport>,
    uid: u32,
}

/// What one walk through the application folders has gathered so far.
struct Walk<'a> {
    /// How many more entries it may read.
    budget: usize,
    /// Bundles already listed, by their real path.
    seen: BTreeSet<PathBuf>,
    apps: Vec<Listed>,
    /// Folders and entries it had to skip.
    errors: Vec<EngineError>,
    ownership: &'a Result<BTreeMap<PathBuf, Vec<String>>, EngineError>,
    cancel: &'a Cancellation,
}

impl MacApps {
    pub fn native(transport: NativeTransport) -> Self {
        let host = transport.host.clone();
        let mut roots = vec![(PathBuf::from("/Applications"), Scope::System)];
        if let Some(home) = host
            .var("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
        {
            roots.push((
                home.join("Applications"),
                Scope::User {
                    uid: rustix::process::getuid().as_raw(),
                },
            ));
        }
        Self {
            roots,
            #[cfg(target_os = "macos")]
            io: Box::new(NativeApps(host)),
            #[cfg(not(target_os = "macos"))]
            io: Box::new(NoApps),
            snapshot: None,
            scan_errors: vec![],
            exact_query: false,
            selected: None,
            transport: Box::new(transport),
            uid: rustix::process::getuid().as_raw(),
        }
    }

    fn inventory(&mut self, cancel: &Cancellation) -> Result<&[Listed], EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        if self.snapshot.is_none() {
            let ownership = self.io.ownership(cancel);
            if cancel.requested() || matches!(&ownership, Err(EngineError::Cancelled)) {
                return Err(EngineError::Cancelled);
            }
            let mut walk = Walk {
                budget: MAX_ENTRIES,
                seen: BTreeSet::new(),
                apps: Vec::new(),
                errors: Vec::new(),
                ownership: &ownership,
                cancel,
            };
            for (root, scope) in &self.roots {
                self.scan(root, scope, 0, &mut walk)?;
            }
            let Walk {
                mut apps, errors, ..
            } = walk;
            apps.sort_by(|a, b| a.details.package.id.cmp(&b.details.package.id));
            self.snapshot = Some(apps);
            self.scan_errors = errors;
        }
        Ok(self.snapshot.as_deref().unwrap_or_default())
    }

    /// Validate an exact details target using the same traversal boundaries as
    /// discovery, without enumerating siblings or reading their metadata.
    fn details_path(&self, id: &PackageId) -> Result<PathBuf, EngineError> {
        let path = Path::new(&id.name);
        if id.backend != ID
            || id.architecture != "unknown"
            || id.remote.is_some()
            || id.reference.as_deref() != Some(id.name.as_str())
            || !path.is_absolute()
            || path.extension().is_none_or(|ext| ext != "app")
            || !path.is_dir()
        {
            return Err(EngineError::NotFound);
        }
        for (root, scope) in &self.roots {
            if &id.scope != scope {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            if !relative_artifact(relative) {
                continue;
            }
            let parts: Vec<_> = relative.components().collect();
            if !(1..=5).contains(&parts.len()) {
                continue;
            }
            let mut parent = root.clone();
            let valid = parts[..parts.len() - 1].iter().all(|part| {
                let name = part.as_os_str();
                parent.push(name);
                !name.as_encoded_bytes().starts_with(b".")
                    && parent.extension().is_none_or(|ext| ext != "app")
                    && fs::symlink_metadata(&parent).is_ok_and(|m| m.is_dir())
            });
            if valid {
                return fs::canonicalize(path).map_err(|e| ExecutionError::from(e).into());
            }
        }
        Err(EngineError::NotFound)
    }

    fn scan(
        &self,
        root: &Path,
        scope: &Scope,
        depth: usize,
        walk: &mut Walk,
    ) -> Result<(), EngineError> {
        let cancel = walk.cancel;
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let entries = match self.io.read_dir(root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) if depth > 0 => {
                walk.errors.push(invalid(
                    ID,
                    format!("skipped folder {}: {error}", root.display()),
                ));
                return Ok(());
            }
            Err(error) => return Err(ExecutionError::from(error).into()),
        };
        // Sorting makes the chosen path deterministic when aliases exist.
        let mut paths = Vec::new();
        for entry in entries {
            if cancel.requested() {
                return Err(EngineError::Cancelled);
            }
            walk.budget = walk
                .budget
                .checked_sub(1)
                .ok_or_else(|| invalid(ID, "application inventory exceeds 4096 entries"))?;
            match entry {
                Ok(path) => paths.push(path),
                Err(error) => walk.errors.push(invalid(
                    ID,
                    format!("skipped entry in {}: {error}", root.display()),
                )),
            }
        }
        paths.sort();
        for path in paths {
            if cancel.requested() {
                return Err(EngineError::Cancelled);
            }
            let metadata = match self.io.symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    walk.errors.push(invalid(
                        ID,
                        format!("skipped entry {}: {error}", path.display()),
                    ));
                    continue;
                }
            };
            if path.extension().is_some_and(|e| e == "app") && path.is_dir() {
                // Identities are strings; a lossy name would point elsewhere
                // and could collide with another bundle's identity.
                let Some(name) = path.to_str() else {
                    walk.errors.push(invalid(
                        ID,
                        format!("skipped entry {}: path is not valid UTF-8", path.display()),
                    ));
                    continue;
                };
                let canonical = match self.io.canonicalize(&path) {
                    Ok(canonical) => canonical,
                    Err(error) => {
                        walk.errors.push(invalid(
                            ID,
                            format!("skipped entry {}: {error}", path.display()),
                        ));
                        continue;
                    }
                };
                if walk.seen.insert(canonical.clone()) {
                    let app = self.describe(name, &canonical, scope, walk.ownership, cancel)?;
                    walk.apps.push(app);
                }
                // Never recurse into app bundles and list their helper apps.
            } else if metadata.is_dir()
                && depth < 4
                && !path
                    .file_name()
                    .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
            {
                self.scan(&path, scope, depth + 1, walk)?;
            }
        }
        Ok(())
    }

    /// The listing for the bundle at `name`, a path.
    fn describe(
        &self,
        name: &str,
        canonical: &Path,
        scope: &Scope,
        ownership: &Result<BTreeMap<PathBuf, Vec<String>>, EngineError>,
        cancel: &Cancellation,
    ) -> Result<Listed, EngineError> {
        let path = Path::new(name);
        let metadata = self.io.plist(&path.join("Contents/Info.plist"), cancel);
        if cancel.requested() || matches!(&metadata, Err(EngineError::Cancelled)) {
            return Err(EngineError::Cancelled);
        }
        let value = metadata.as_ref().ok().unwrap_or(&Value::Null);
        let bundle_id = text(value, "CFBundleIdentifier");
        let display = text(value, "CFBundleDisplayName")
            .or_else(|| text(value, "CFBundleName"))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                path.file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into()
            });
        let version =
            text(value, "CFBundleShortVersionString").or_else(|| text(value, "CFBundleVersion"));
        let owner = match ownership {
            Ok(records) => match records.get(canonical) {
                Some(names) if names.len() == 1 => format!("Managed by Homebrew ({})", names[0]),
                Some(names) => format!("Homebrew ownership is ambiguous ({})", names.join(", ")),
                // Casks that install a .pkg, renamed casks and broken
                // Caskroom records leave no app link, so this is unknown,
                // not proof that Homebrew did not install the app.
                None => "Homebrew ownership unknown: no cask app link points here".into(),
            },
            Err(_) => "Homebrew ownership could not be checked".into(),
        };
        let receipt = path.join("Contents/_MASReceipt/receipt").is_file();
        let has_owner = ownership
            .as_ref()
            .is_ok_and(|records| records.contains_key(canonical));
        let candidate = bundle_id
            .and_then(cask_candidate)
            .filter(|_| !receipt && !has_owner);
        let suggestion =
            candidate.map(|token| format!("Available through Homebrew: {token} (candidate)"));
        // Only casks PkgDeck can check an existing copy against may take it
        // over, and only once Homebrew's records were read: a failed check
        // could hide an owner. Installing the cask re-checks this copy first.
        let adopt_with =
            candidate.filter(|token| ownership.is_ok() && super::adopt::rule(token).is_some());
        let mut description = vec![format!("Location: {}", path.display()), owner.clone()];
        if let Some(id) = bundle_id {
            description.push(format!("Bundle identifier: {id}"));
        }
        if let Some(build) = text(value, "CFBundleVersion") {
            description.push(format!("Bundle build: {build}"));
        }
        if let Err(error) = &metadata {
            description.push(format!("Bundle metadata unavailable: {error}"));
        }
        if let Err(error) = ownership {
            description.push(format!("Homebrew check: {error}"));
        }
        if receipt {
            description.push("App Store receipt present. Keep App Store management (the Mac App Store source updates it through mas); no cask suggestion is offered.".into());
        } else if let Some(suggestion) = &suggestion {
            description.push(suggestion.clone());
            description.push("Matching evidence: the bundle identifier matches PkgDeck's curated cask catalog. Publisher signature, edition/channel, architecture, and artifact equality have not been verified here.".into());
            if let Some(token) = adopt_with {
                description.push(format!("To let Homebrew manage this copy, install the {token} cask. PkgDeck first checks the publisher signature, version, architecture, and every file the cask adds, and keeps a copy of the app until Homebrew finishes."));
            }
        }
        if part_of_macos(canonical) {
            description.push("Part of macOS, so PkgDeck won't remove it.".into());
        }
        description.push("PkgDeck can't install or update apps from this source. Removing an app moves it to the Trash; Homebrew uninstalls the apps it manages.".into());
        let summary = format!(
            "{owner}{} · {}",
            suggestion
                .as_ref()
                .map(|s| format!(" · {s}"))
                .unwrap_or_default(),
            path.display()
        );
        let details = PackageDetails {
            package: Package {
                id: PackageId {
                    backend: ID.into(),
                    name: name.into(),
                    architecture: "unknown".into(),
                    scope: scope.clone(),
                    remote: None,
                    reference: Some(name.into()),
                },
                display_name: display,
                summary,
                // The engine requires an installed marker. Unknown is explicit,
                // never inferred from a cask's version or the host architecture.
                installed_version: Some(version.unwrap_or("unknown").into()),
                candidate_version: None,
                update: UpdateAvailability::Unknown,
                icon: super::mac_icons::user_bundle_icon(path, value, cancel),
                component_ids: vec![],
                homepages: vec![],
                adopt_with: adopt_with.map(str::to_owned),
                waiting_until: None,
            },
            description: description.join("\n\n"),
            homepage: candidate.map(|token| format!("https://formulae.brew.sh/cask/{token}")),
            dependencies: vec![],
            data: None,
        };
        Ok(Listed {
            details,
            bundle_id: bundle_id.map(str::to_owned),
            canonical: canonical.to_owned(),
        })
    }

    /// Removes one listed app: Homebrew uninstalls a cask it manages, any
    /// other app goes to the Trash. The bundle must still be the one listed.
    fn remove(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let canonical = self.details_path(id)?;
        let listed = self
            .selected
            .iter()
            .chain(self.snapshot.iter().flatten())
            .find(|listed| listed.details.package.id == *id)
            .cloned();
        // Whatever happens next, the listing may no longer be true.
        self.snapshot = None;
        self.selected = None;
        let path = Path::new(&id.name);
        let ownership = self.io.ownership(cancel);
        if cancel.requested() || matches!(&ownership, Err(EngineError::Cancelled)) {
            return Err(EngineError::Cancelled);
        }
        let now = self.describe(&id.name, &canonical, &id.scope, &ownership, cancel)?;
        if let Some(listed) = listed
            .filter(|listed| listed.bundle_id != now.bundle_id || listed.canonical != now.canonical)
        {
            // The name the person picked, not the one now in its place.
            return Err(refused(
                ID,
                format!(
                    "{} changed since PkgDeck listed it. Reload, then try again.",
                    listed.details.package.display_name
                ),
            ));
        }
        let name = now.details.package.display_name;
        let remover = Remover {
            transport: &*self.transport,
            uid: self.uid,
            backend: ID,
        };
        remover.check(&name, path, cancel)?;
        let owners = match &ownership {
            Ok(records) => records.get(&canonical).cloned().unwrap_or_default(),
            // Without Homebrew nothing can manage the app.
            Err(EngineError::Execution(ExecutionError::Disabled(_))) => vec![],
            Err(_) => {
                return Err(refused(
                    ID,
                    format!(
                    "PkgDeck couldn't check whether Homebrew manages {name}, so it won't remove it."
                ),
                ))
            }
        };
        let token = match owners.as_slice() {
            [] => return remover.trash(&name, path, cancel, progress),
            [token] => token,
            _ => {
                return Err(refused(
                    ID,
                    format!(
                "Homebrew's records name more than one cask for {name} ({}). Remove it with brew.",
                owners.join(", ")
            ),
                ))
            }
        };
        progress(Progress::Message(format!(
            "Uninstalling {name} with Homebrew ({token})…"
        )));
        let result = self.transport.brew(
            &[
                "uninstall".into(),
                "--cask".into(),
                "--force".into(),
                "--".into(),
                token.into(),
            ],
            cancel,
            true,
        )?;
        if fs::symlink_metadata(path).is_ok() {
            return Err(refused(
                ID,
                format!("Homebrew finished, but {name} is still in its folder."),
            ));
        }
        Ok(OperationOutcome {
            cancellation_deferred: result.cancellation_deferred,
        })
    }
}

impl Backend for MacApps {
    fn id(&self) -> &str {
        ID
    }
    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Search,
            Capability::Installed,
            Capability::Details,
            Capability::Remove,
        ]
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        Ok(if cfg!(target_os = "macos") {
            Availability::Available
        } else {
            Availability::Unavailable("Application bundle discovery requires macOS".into())
        })
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.exact_query = false;
        Ok(self
            .inventory(cancel)?
            .iter()
            .map(|d| d.details.package.clone())
            .collect())
    }
    fn query_errors(&self) -> Vec<EngineError> {
        if self.exact_query {
            vec![]
        } else {
            self.scan_errors.clone()
        }
    }
    fn may_have(&self, name: &str) -> bool {
        let path = Path::new(name);
        path.is_absolute() && path.extension().is_some_and(|ext| ext == "app")
    }
    fn lookup(&mut self, name: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.exact_query = true;
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let Some((_, scope)) = self
            .roots
            .iter()
            .find(|(root, _)| Path::new(name).starts_with(root))
        else {
            return Ok(vec![]);
        };
        let id = PackageId {
            backend: ID.into(),
            name: name.into(),
            architecture: "unknown".into(),
            scope: scope.clone(),
            remote: None,
            reference: Some(name.into()),
        };
        match self.listed(&id, cancel) {
            Ok(listed) => {
                let package = listed.details.package.clone();
                self.selected = Some(listed);
                Ok(vec![package])
            }
            Err(EngineError::NotFound) => Ok(vec![]),
            Err(error) => Err(error),
        }
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(self
            .installed(cancel)?
            .into_iter()
            .filter(|p| search_matches(&p.id.name, query) || search_matches(&p.display_name, query))
            .collect())
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        Ok(self.listed(id, cancel)?.details)
    }
    /// Only removal: this source never installs or updates an app.
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        let Operation::Remove(id) = operation else {
            return Err(self.unsupported(operation.capability()));
        };
        self.remove(id, cancel, progress)
    }
}

impl MacApps {
    fn listed(&mut self, id: &PackageId, cancel: &Cancellation) -> Result<Listed, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        if let Some(selected) = self
            .selected
            .as_ref()
            .filter(|d| d.details.package.id == *id)
        {
            return Ok(selected.clone());
        }
        if let Some(snapshot) = &self.snapshot {
            return snapshot
                .iter()
                .find(|d| d.details.package.id == *id)
                .cloned()
                .ok_or(EngineError::NotFound);
        }
        let canonical = self.details_path(id)?;
        let ownership = self.io.ownership(cancel);
        if cancel.requested() || matches!(&ownership, Err(EngineError::Cancelled)) {
            return Err(EngineError::Cancelled);
        }
        self.describe(&id.name, &canonical, &id.scope, &ownership, cancel)
    }
}

/// A transport that moves fixture bundles the way the Trash, the password
/// prompt and Homebrew would, and records what ran.
#[cfg(test)]
pub(super) mod removal_fakes {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// What the administrator `mv` does.
    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum Privileged {
        Move,
        /// The person pressed Cancel in the password dialog.
        Cancel,
        /// `sudo -n` had no password to use.
        Denied,
        Fail,
        /// Reports success without moving anything.
        Ignore,
    }

    #[derive(Clone)]
    pub(crate) struct Mover {
        pub(crate) calls: Arc<Mutex<Vec<String>>>,
        pub(crate) home: Option<PathBuf>,
        /// What `ps` lists, one executable per line.
        pub(crate) ps: String,
        pub(crate) privileged: Privileged,
        /// The bundle `brew uninstall` takes away, if any.
        pub(crate) brew_removes: Option<PathBuf>,
        /// Cancel while PkgDeck checks for open apps.
        pub(crate) cancel_on_ps: bool,
        pub(crate) ps_fails: bool,
        /// stderr of a failing `brew uninstall`.
        pub(crate) brew_error: Option<&'static str>,
    }

    pub(crate) fn completion(code: i32, stderr: &str) -> Completion {
        Completion {
            code: Some(code),
            signal: None,
            stdout: vec![],
            stderr: stderr.as_bytes().to_vec(),
            truncated: false,
            cancellation_deferred: false,
        }
    }

    impl Mover {
        pub(crate) fn new(home: PathBuf) -> Self {
            Self {
                calls: Arc::default(),
                home: Some(home),
                ps: "/usr/libexec/launchd\n".into(),
                privileged: Privileged::Move,
                brew_removes: None,
                cancel_on_ps: false,
                ps_fails: false,
                brew_error: None,
            }
        }
        pub(crate) fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        fn record(&self, executable: &str, args: &[OsString]) -> Vec<String> {
            let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
            self.calls
                .lock()
                .unwrap()
                .push(format!("{executable} {}", args.join(" ")));
            args
        }
    }

    impl Transport for Mover {
        fn env(&self, name: &str) -> Option<OsString> {
            assert_eq!(name, "HOME");
            self.home.clone().map(Into::into)
        }
        fn macos_tool(
            &self,
            executable: &Path,
            args: &[OsString],
            cancel: &Cancellation,
            write: bool,
        ) -> Result<Completion, ExecutionError> {
            let args = self.record(&executable.to_string_lossy(), args);
            if executable == Path::new("/bin/ps") {
                assert!(!write);
                if self.cancel_on_ps {
                    cancel.cancel();
                }
                if self.ps_fails {
                    return Ok(completion(1, "ps: sysctl failed\n"));
                }
                let mut result = completion(0, "");
                result.stdout = self.ps.clone().into_bytes();
                return Ok(result);
            }
            assert_eq!(executable, Path::new("/usr/bin/trash"));
            assert!(write);
            assert_eq!(args[0], "-s");
            let source = Path::new(&args[1]);
            let trash = self.home.as_ref().unwrap().join(".Trash");
            fs::create_dir_all(&trash).unwrap();
            fs::rename(source, trash.join(source.file_name().unwrap())).unwrap();
            Ok(completion(0, ""))
        }
        fn system_manager(
            &self,
            executable: &str,
            args: &[OsString],
            _: &Cancellation,
            write: bool,
        ) -> Result<Completion, ExecutionError> {
            let args = self.record(executable, args);
            assert_eq!(executable, "mv");
            assert!(write);
            assert_eq!(args[..2], ["-n", "--"]);
            match self.privileged {
                Privileged::Move => {
                    fs::rename(&args[2], &args[3]).unwrap();
                    Ok(completion(0, ""))
                }
                Privileged::Cancel => Err(ExecutionError::AuthorizationCancelled),
                Privileged::Denied => Ok(completion(1, "sudo: a password is required\n")),
                Privileged::Fail => Ok(completion(1, "mv: rename failed\n")),
                Privileged::Ignore => Ok(completion(0, "")),
            }
        }
        fn brew(
            &self,
            args: &[OsString],
            _: &Cancellation,
            write: bool,
        ) -> Result<Completion, ExecutionError> {
            let args = self.record("brew", args);
            assert!(write);
            assert_eq!(args[..4], ["uninstall", "--cask", "--force", "--"]);
            if let Some(stderr) = self.brew_error {
                return Err(ExecutionError::Failed(completion(1, stderr)));
            }
            if let Some(app) = &self.brew_removes {
                fs::remove_dir_all(app).unwrap();
            }
            Ok(completion(0, ""))
        }
    }
}

#[cfg(test)]
#[path = "mac_apps_tests.rs"]
mod tests;
