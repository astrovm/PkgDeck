//! Read-only command resolution and installed-copy audit. Neither service
//! executes the inspected command or derives ownership from similar names.
use crate::{
    host::{Host, Runtime},
    package::{same_app_group_keys_all, Package, PackageId, Scope},
    process::{Cancellation, ExecutionError, Limits},
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Component, Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateState {
    Executable,
    NotExecutable,
    BrokenLink,
    LinkLoop,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OwnerState {
    Known,
    Ambiguous,
    Unmatched,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Owner {
    pub path: PathBuf,
    pub manager: String,
    pub native_name: String,
    pub state: OwnerState,
    pub packages: Vec<PackageId>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ExecutableCandidate {
    pub path: PathBuf,
    pub target: Option<PathBuf>,
    pub state: CandidateState,
    pub owners: Vec<Owner>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ExecutableReport {
    pub command: String,
    pub environment: String,
    pub path: String,
    pub resolved: Option<PathBuf>,
    pub candidates: Vec<ExecutableCandidate>,
    pub ownership_note: String,
}

/// Authoritative ownership provider. Fixtures can supply manager records
/// without requiring a package manager on the test host.
pub trait OwnershipSource {
    fn owners(&self, path: &Path, cancel: &Cancellation) -> Vec<(String, String)>;
}

fn valid_command(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.contains('/')
        && name != "."
        && name != ".."
        && !name.chars().any(char::is_control)
}
pub fn validate_command(name: &str) -> Result<(), ExecutionError> {
    if valid_command(name) {
        Ok(())
    } else {
        Err(ExecutionError::Invalid(
            "expected a command name without a path".into(),
        ))
    }
}
fn host_path(host: &Host, inspected: &Path, mapped: &Path) -> PathBuf {
    if host.runtime == Runtime::Flatpak {
        mapped.strip_prefix("/run/host").map_or_else(
            |_| inspected.to_owned(),
            |relative| Path::new("/").join(relative),
        )
    } else {
        mapped.to_owned()
    }
}

pub fn inspect_with(
    host: &Host,
    command: &str,
    installed: &[Package],
    source: &impl OwnershipSource,
    cancel: &Cancellation,
) -> Result<ExecutableReport, ExecutionError> {
    inspect_with_access(host, command, installed, source, cancel, |path| {
        rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
    })
}

fn inspect_with_access(
    host: &Host,
    command: &str,
    installed: &[Package],
    source: &impl OwnershipSource,
    cancel: &Cancellation,
    can_execute: impl Fn(&Path) -> bool,
) -> Result<ExecutableReport, ExecutionError> {
    validate_command(command)?;
    let path = host.var("PATH").unwrap_or_default();
    let mut report = ExecutableReport {
        command: command.into(),
        environment: format!("{:?} host", host.runtime),
        path: path.to_string_lossy().into_owned(),
        resolved: None,
        candidates: Vec::new(),
        ownership_note:
            "Owners come from package manager databases. PkgDeck never guesses an owner for a file none of them claim."
                .into(),
    };
    for directory in std::env::split_paths(&path)
        .filter(|directory| directory.is_absolute())
        .take(256)
    {
        if cancel.requested() {
            return Err(ExecutionError::Cancelled);
        }
        let candidate = directory.join(command);
        let mapped = host.filesystem_path(&candidate);
        let Ok(link) = fs::symlink_metadata(&mapped) else {
            continue;
        };
        let (target, state) = match fs::canonicalize(&mapped) {
            Ok(canonical) => {
                let state = match fs::metadata(&canonical) {
                    Ok(info)
                        if info.is_file()
                            && info.permissions().mode() & 0o111 != 0
                            && can_execute(&canonical) =>
                    {
                        CandidateState::Executable
                    }
                    // A file that vanished after it resolved can't run either.
                    _ => CandidateState::NotExecutable,
                };
                (
                    link.file_type()
                        .is_symlink()
                        .then(|| host_path(host, &candidate, &canonical)),
                    state,
                )
            }
            Err(error) if error.raw_os_error() == Some(rustix::io::Errno::LOOP.raw_os_error()) => {
                (None, CandidateState::LinkLoop)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (None, CandidateState::BrokenLink)
            }
            Err(_) => (None, CandidateState::Unavailable),
        };
        if report.resolved.is_none() && state == CandidateState::Executable {
            report.resolved = Some(candidate.clone());
        }
        let mut records: Vec<_> = source
            .owners(&candidate, cancel)
            .into_iter()
            .map(|(manager, name)| (candidate.clone(), manager, name))
            .collect();
        if let Some(target) = &target {
            if target != &candidate {
                records.extend(
                    source
                        .owners(target, cancel)
                        .into_iter()
                        .map(|(manager, name)| (target.clone(), manager, name)),
                );
            }
        }
        records.sort();
        records.dedup();
        let mut owners = if records.is_empty() {
            vec![Owner {
                path: candidate.clone(),
                manager: String::new(),
                native_name: String::new(),
                state: OwnerState::Unknown,
                packages: vec![],
            }]
        } else {
            records
                .into_iter()
                .map(|(path, manager, native_name)| {
                    let packages = installed
                        .iter()
                        .filter(|package| {
                            package.installed_version.is_some()
                                && package.id.backend == manager
                                && (package.id.name == native_name
                                    || native_name
                                        .strip_prefix(&package.id.name)
                                        .and_then(|rest| rest.strip_prefix(':'))
                                        == Some(package.id.architecture.as_str()))
                        })
                        .map(|package| package.id.clone())
                        .collect::<Vec<_>>();
                    let state = match packages.len() {
                        0 => OwnerState::Unmatched,
                        1 => OwnerState::Known,
                        _ => OwnerState::Ambiguous,
                    };
                    Owner {
                        path,
                        manager,
                        native_name,
                        state,
                        packages,
                    }
                })
                .collect()
        };
        if owners
            .iter()
            .any(|owner| matches!(owner.state, OwnerState::Known | OwnerState::Ambiguous))
        {
            owners.retain(|owner| owner.state != OwnerState::Unmatched);
        }
        report.candidates.push(ExecutableCandidate {
            path: candidate,
            target,
            state,
            owners,
        });
    }
    Ok(report)
}

pub struct NativeOwnership<'a> {
    pub host: &'a Host,
    pub rpm_backend: String,
    pub layout: Layout,
}

/// Folders only one manager writes to. A file that really lives inside one
/// belongs to that manager's package named by the next folder, as reliably
/// as a package database says so.
#[derive(Default)]
pub struct Layout {
    roots: Vec<(PathBuf, &'static str)>,
    cargo_home: Option<PathBuf>,
}
impl Layout {
    pub fn native(host: &Host) -> Self {
        if host.runtime != Runtime::Native {
            return Self::default();
        }
        let var = |name: &str| host.abs_var(name);
        let home = var("HOME");
        let data = var("XDG_DATA_HOME").or_else(|| home.as_ref().map(|h| h.join(".local/share")));
        let mut roots = vec![];
        let prefixes: Vec<PathBuf> = match var("HOMEBREW_PREFIX") {
            Some(prefix) => vec![prefix],
            None => ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"]
                .into_iter()
                .map(PathBuf::from)
                .collect(),
        };
        for prefix in prefixes {
            roots.push((prefix.join("Cellar"), "homebrew"));
            roots.push((prefix.join("Caskroom"), "homebrew-cask"));
        }
        if let Some(pipx) = var("PIPX_HOME").or_else(|| data.as_ref().map(|d| d.join("pipx"))) {
            roots.push((pipx.join("venvs"), "pipx"));
        }
        if let Some(uv) = var("UV_TOOL_DIR").or_else(|| data.as_ref().map(|d| d.join("uv/tools"))) {
            roots.push((uv, "uv"));
        }
        if let Some(mise) = var("MISE_DATA_DIR").or_else(|| data.as_ref().map(|d| d.join("mise"))) {
            roots.push((mise.join("installs"), "mise"));
        }
        Self {
            // Compare real paths: /usr/local and Linuxbrew may be symlinks.
            roots: roots
                .into_iter()
                .map(|(root, manager)| (fs::canonicalize(&root).unwrap_or(root), manager))
                .collect(),
            cargo_home: var("CARGO_HOME").or_else(|| home.map(|h| h.join(".cargo"))),
        }
    }

    fn owners(&self, path: &Path) -> Vec<(String, String)> {
        let mut records = vec![];
        for (root, manager) in &self.roots {
            if let Some(Component::Normal(name)) = path
                .strip_prefix(root)
                .ok()
                .and_then(|rest| rest.components().next())
            {
                if let Some(name) = name.to_str().filter(|name| !name.starts_with('.')) {
                    records.push(((*manager).to_owned(), name.to_owned()));
                }
            }
        }
        // Cargo's own record of which crate installed which binary.
        if let (Some(cargo), Some(file)) = (&self.cargo_home, path.file_name()) {
            if path.parent() == Some(cargo.join("bin").as_path()) {
                let installs = fs::read(cargo.join(".crates2.json"))
                    .ok()
                    .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok());
                for (key, install) in installs
                    .as_ref()
                    .and_then(|value| value["installs"].as_object())
                    .into_iter()
                    .flatten()
                {
                    let bins = install["bins"].as_array().into_iter().flatten();
                    if bins
                        .filter_map(|bin| bin.as_str())
                        .any(|bin| Some(bin) == file.to_str())
                    {
                        let name = key.split(' ').next().expect("a split has a first piece");
                        records.push(("cargo".into(), name.to_owned()));
                    }
                }
            }
        }
        records
    }
}
impl NativeOwnership<'_> {
    fn query(&self, executable: &str, args: &[OsString], cancel: &Cancellation) -> Option<String> {
        let path = Path::new("/usr/bin").join(executable);
        let output = self
            .host
            .read(
                &path,
                args,
                Limits {
                    timeout: Duration::from_secs(5),
                    output_bytes: 64 * 1024,
                },
                cancel,
            )
            .ok()?;
        (output.code == Some(0) && !output.truncated)
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }
}
fn parse_owner_records(manager: &str, text: &str) -> Vec<(String, String)> {
    let mut records = Vec::new();
    for line in text.lines().take(32) {
        match manager {
            "apt" => {
                if let Some((names, _)) = line.split_once(": ") {
                    for name in names.split(", ").filter(|name| !name.is_empty()) {
                        records.push(("apt".into(), name.into()));
                    }
                }
            }
            "dnf" | "zypper" | "rpm" => {
                if let Some((name, arch)) = line.split_once('|') {
                    if !name.is_empty() && !arch.is_empty() {
                        records.push((manager.into(), format!("{name}:{arch}")));
                    }
                }
            }
            "pacman" if !line.is_empty() => records.push(("pacman".into(), line.into())),
            _ => {}
        }
    }
    records
}
impl OwnershipSource for NativeOwnership<'_> {
    fn owners(&self, path: &Path, cancel: &Cancellation) -> Vec<(String, String)> {
        let target = path.as_os_str().to_os_string();
        let mut records = Vec::new();
        if let Some(text) = self.query(
            "dpkg-query",
            &["-S".into(), "--".into(), target.clone()],
            cancel,
        ) {
            records.extend(parse_owner_records("apt", &text));
        }
        if let Some(text) = self.query(
            "rpm",
            &[
                "-qf".into(),
                "--qf".into(),
                "%{NAME}|%{ARCH}\\n".into(),
                "--".into(),
                target.clone(),
            ],
            cancel,
        ) {
            records.extend(parse_owner_records(&self.rpm_backend, &text));
        }
        if let Some(text) = self.query("pacman", &["-Qqo".into(), "--".into(), target], cancel) {
            records.extend(parse_owner_records("pacman", &text));
        }
        records.extend(self.layout.owners(path));
        records
    }
}

pub fn inspect_native(
    host: &Host,
    command: &str,
    installed: &[Package],
    cancel: &Cancellation,
) -> Result<ExecutableReport, ExecutionError> {
    let rpm_sources: BTreeSet<_> = installed
        .iter()
        .filter(|package| {
            package.installed_version.is_some()
                && matches!(package.id.backend.as_str(), "dnf" | "zypper")
        })
        .map(|package| package.id.backend.as_str())
        .collect();
    let rpm_backend = if rpm_sources.len() == 1 {
        rpm_sources.into_iter().next().unwrap()
    } else {
        "rpm"
    };
    inspect_with(
        host,
        command,
        installed,
        &NativeOwnership {
            host,
            rpm_backend: rpm_backend.into(),
            layout: Layout::native(host),
        },
        cancel,
    )
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct InstalledCopy {
    pub package: PackageId,
    pub display_name: String,
    pub installed_version: String,
    pub location: Option<PathBuf>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CopyGroup {
    pub key: String,
    pub copies: Vec<InstalledCopy>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct LeftoverData {
    pub manager: String,
    pub native_name: String,
    pub path: PathBuf,
    pub size_bytes: Option<u64>,
    pub kind: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct AuditReport {
    pub groups: Vec<CopyGroup>,
    pub installed_copies: Vec<InstalledCopy>,
    pub leftovers: Vec<LeftoverData>,
    pub data_note: String,
}

fn known_location(id: &PackageId) -> Option<PathBuf> {
    match (&*id.backend, &id.scope) {
        ("appimage", Scope::Environment { path })
            if id.name.starts_with("pkgdeck-")
                && id.name.ends_with(".AppImage")
                && !id.name.contains('/') =>
        {
            Some(path.join(&id.name))
        }
        ("appimage", _) if Path::new(&id.name).is_absolute() => Some(PathBuf::from(&id.name)),
        _ => None,
    }
}

pub fn audit(installed: &[Package], leftovers: Vec<LeftoverData>) -> AuditReport {
    let keys = same_app_group_keys_all(installed);
    let mut groups: BTreeMap<String, Vec<InstalledCopy>> = BTreeMap::new();
    let mut copies = Vec::new();
    for (package, key) in installed.iter().zip(keys) {
        let Some(version) = &package.installed_version else {
            continue;
        };
        let copy = InstalledCopy {
            package: package.id.clone(),
            display_name: package.display_name.clone(),
            installed_version: version.clone(),
            location: known_location(&package.id),
        };
        if let Some(key) = key {
            groups.entry(key).or_default().push(copy.clone());
        }
        copies.push(copy);
    }
    copies.sort_by(|a, b| a.package.cmp(&b.package));
    let groups = groups
        .into_iter()
        .map(|(key, mut copies)| {
            copies.sort_by(|a, b| a.package.cmp(&b.package));
            CopyGroup { key, copies }
        })
        .collect();
    AuditReport { groups, installed_copies: copies, leftovers,
        data_note: "Only leftover files recorded by the package manager are listed. Other app data is not scanned.".into() }
}

/// Parse only dpkg's explicit residual-config state and Conffiles ownership.
/// The caller decides whether paths still exist; no directory is searched.
pub fn dpkg_residuals(status: &str, root: &Path) -> Vec<LeftoverData> {
    let mut rows = Vec::new();
    let mut claims: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    for paragraph in status.split("\n\n") {
        let mut name = None;
        let mut residual = false;
        let mut conffiles = false;
        let mut paths = Vec::new();
        for line in paragraph.lines() {
            if let Some(value) = line.strip_prefix("Package: ") {
                name = Some(value.trim());
                conffiles = false;
            } else if let Some(value) = line.strip_prefix("Status: ") {
                residual = value.trim() == "deinstall ok config-files";
                conffiles = false;
            } else if line == "Conffiles:" {
                conffiles = true;
            } else if line.starts_with(' ') && conffiles {
                if let Some(path) = line.split_whitespace().next() {
                    paths.push(path);
                }
            } else if !line.starts_with(' ') {
                conffiles = false;
            }
        }
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            continue;
        };
        for path in paths {
            let candidate = Path::new(path);
            if !candidate.is_absolute()
                || candidate
                    .components()
                    .any(|part| matches!(part, Component::ParentDir | Component::CurDir))
            {
                continue;
            }
            let mapped = root.join(candidate.strip_prefix("/").unwrap());
            let Ok(info) = fs::symlink_metadata(&mapped) else {
                continue;
            };
            claims
                .entry(candidate.to_owned())
                .or_default()
                .insert(name.into());
            if residual {
                rows.push(LeftoverData {
                    manager: "apt".into(),
                    native_name: name.into(),
                    path: candidate.to_owned(),
                    size_bytes: info.is_file().then_some(info.len()),
                    kind: "residual configuration".into(),
                });
            }
        }
    }
    // A path claimed by more than one residual package has no single
    // authoritative owner. Leave it unknown rather than assigning it twice.
    rows.retain(|row| {
        claims
            .get(&row.path)
            .is_some_and(|owners| owners.len() == 1)
    });
    // Repeated records need not be adjacent in the database.
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    rows.dedup_by(|a, b| a.path == b.path && a.native_name == b.native_name);
    rows
}

pub fn native_leftovers(host: &Host) -> Vec<LeftoverData> {
    let root = if host.runtime == Runtime::Flatpak {
        Path::new("/run/host")
    } else {
        Path::new("/")
    };
    dpkg_leftovers(root)
}
/// Residual configuration recorded in the dpkg database under `root`.
fn dpkg_leftovers(root: &Path) -> Vec<LeftoverData> {
    #[cfg(test)]
    let fixture = DPKG_FIXTURE_ROOTS.with(|roots| {
        roots.borrow().as_ref().map(|(native, flatpak)| {
            // Only native_leftovers reads these, at either root.
            if root == Path::new("/run/host") {
                flatpak.clone()
            } else {
                native.clone()
            }
        })
    });
    #[cfg(test)]
    let root = fixture.as_deref().unwrap_or(root);
    match fs::read(root.join("var/lib/dpkg/status")) {
        Ok(bytes) if bytes.len() <= 64 * 1024 * 1024 => {
            dpkg_residuals(&String::from_utf8_lossy(&bytes), root)
        }
        _ => vec![],
    }
}

#[cfg(test)]
thread_local! {
    static DPKG_FIXTURE_ROOTS: std::cell::RefCell<Option<(PathBuf, PathBuf)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
mod tests {
    #[test]
    fn manager_folders_name_their_packages() {
        let root = std::env::temp_dir().join(format!("pkgdeck-layout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cargo = root.join("cargo");
        fs::create_dir_all(cargo.join("bin")).unwrap();
        fs::write(
            cargo.join(".crates2.json"),
            r#"{"installs":{"ripgrep 14.1.0 (registry+https://github.com/rust-lang/crates.io-index)":{"bins":["rg"]}}}"#,
        )
        .unwrap();
        let layout = Layout {
            roots: vec![
                (root.join("brew/Cellar"), "homebrew"),
                (root.join("brew/Caskroom"), "homebrew-cask"),
                (root.join("pipx/venvs"), "pipx"),
                (root.join("uv/tools"), "uv"),
                (root.join("mise/installs"), "mise"),
            ],
            cargo_home: Some(cargo.clone()),
        };
        let owner = |path: PathBuf| layout.owners(&path);
        let one = |manager: &str, name: &str| vec![(manager.to_owned(), name.to_owned())];
        assert_eq!(
            owner(root.join("brew/Cellar/jq/1.8.1/bin/jq")),
            one("homebrew", "jq")
        );
        assert_eq!(
            owner(root.join("brew/Caskroom/codex/1.0/codex")),
            one("homebrew-cask", "codex")
        );
        assert_eq!(
            owner(root.join("pipx/venvs/black/bin/black")),
            one("pipx", "black")
        );
        assert_eq!(
            owner(root.join("uv/tools/ruff/bin/ruff")),
            one("uv", "ruff")
        );
        assert_eq!(
            owner(root.join("mise/installs/node/22.1.0/bin/node")),
            one("mise", "node")
        );
        assert_eq!(owner(cargo.join("bin/rg")), one("cargo", "ripgrep"));
        // Cargo's folder also holds tools it didn't install (rustup's proxies).
        assert!(owner(cargo.join("bin/cargo")).is_empty());
        // The folder itself, hidden entries and look-alike paths own nothing.
        assert!(owner(root.join("brew/Cellar")).is_empty());
        assert!(owner(root.join("brew/Cellar/.metadata/x")).is_empty());
        assert!(owner(root.join("brew/Cellarx/jq/bin/jq")).is_empty());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn manager_folders_follow_the_session_and_stay_off_in_sandboxes() {
        let env: BTreeMap<OsString, OsString> = [
            ("HOME", "/nonexistent-home"),
            ("PIPX_HOME", "/nonexistent-pipx"),
            ("CARGO_HOME", "/nonexistent-cargo"),
        ]
        .into_iter()
        .map(|(key, value)| (key.into(), value.into()))
        .collect();
        let native = Layout::native(&Host::new(Runtime::Native, env.clone()));
        let root = |manager: &str| {
            native
                .roots
                .iter()
                .find(|(_, name)| *name == manager)
                .map(|(root, _)| root.clone())
        };
        assert_eq!(root("pipx"), Some("/nonexistent-pipx/venvs".into()));
        assert_eq!(
            root("uv"),
            Some("/nonexistent-home/.local/share/uv/tools".into())
        );
        assert_eq!(
            root("mise"),
            Some("/nonexistent-home/.local/share/mise/installs".into())
        );
        assert_eq!(native.cargo_home, Some("/nonexistent-cargo".into()));
        // Inside a sandbox these paths are not the host's.
        let flatpak = Layout::native(&Host::new(Runtime::Flatpak, env));
        assert!(flatpak.roots.is_empty() && flatpak.cargo_home.is_none());
    }

    use super::*;
    use crate::package::UpdateAvailability;
    use std::{
        os::unix::fs::symlink,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let serial = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "pkgdeck-inspection-{}-{serial}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(fs::canonicalize(path).unwrap())
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn package(backend: &str, name: &str, component: &str) -> Package {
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
            installed_version: Some("1".into()),
            candidate_version: None,
            update: UpdateAvailability::Current,
            icon: None,
            component_ids: vec![component.into()],
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        }
    }
    struct Fixture(BTreeMap<PathBuf, Vec<(String, String)>>);
    impl OwnershipSource for Fixture {
        fn owners(&self, path: &Path, _: &Cancellation) -> Vec<(String, String)> {
            self.0.get(path).cloned().unwrap_or_default()
        }
    }
    fn host(path: &str) -> Host {
        Host::new(
            Runtime::Native,
            BTreeMap::from([(OsString::from("PATH"), OsString::from(path))]),
        )
    }

    #[test]
    fn command_candidates_must_be_files_and_already_marked_as_executable() {
        let temp = Temp::new();
        let data_bin = temp.0.join("first");
        let directory_bin = temp.0.join("second");
        let program_bin = temp.0.join("third");
        fs::create_dir(&data_bin).expect("create the first PATH directory");
        fs::create_dir(&program_bin).expect("create the third PATH directory");
        let data = data_bin.join("tool");
        fs::write(&data, b"not executable").expect("create the non-executable candidate");
        fs::set_permissions(&data, fs::Permissions::from_mode(0o600))
            .expect("clear executable permission before scanning");
        fs::create_dir_all(directory_bin.join("tool")).expect("create a directory named tool");
        let program = program_bin.join("tool");
        crate::test_support::write_executable(&program, b"not run").expect("create the program");
        let path = std::env::join_paths([data_bin, directory_bin, program_bin])
            .expect("make the fixture PATH");
        let host = host(path.to_str().expect("fixture PATH is text"));
        let source = Fixture(BTreeMap::new());
        let cancel = Cancellation::default();
        let normal = inspect_with(&host, "tool", &[], &source, &cancel).expect("inspect the PATH");
        // A writer can grant execute permission between stat and access:
        // only a candidate whose mode said yes is asked.
        let asked = std::cell::RefCell::new(Vec::new());
        let concurrent_change = inspect_with_access(&host, "tool", &[], &source, &cancel, |file| {
            asked.borrow_mut().push(file.to_path_buf());
            true
        })
        .expect("inspect the PATH while the permissions can change");
        assert_eq!(asked.into_inner(), [fs::canonicalize(&program).unwrap()]);
        for report in [normal, concurrent_change] {
            assert_eq!(report.resolved, Some(program.clone()));
            assert_eq!(report.candidates.len(), 3);
            assert!(report.candidates[..2]
                .iter()
                .all(|item| item.state == CandidateState::NotExecutable));
            assert_eq!(report.candidates[2].state, CandidateState::Executable);
        }
    }
    #[test]
    fn path_candidates_preserve_order_links_ambiguity_and_unknowns_without_running_targets() {
        let temp = Temp::new();
        for dir in ["first", "second", "third", "fourth"] {
            fs::create_dir(temp.0.join(dir)).unwrap();
        }
        let first = temp.0.join("first/tool");
        let second = temp.0.join("second/tool");
        let third = temp.0.join("third/tool");
        let fourth = temp.0.join("fourth/tool");
        crate::test_support::write_executable(&second, b"not run").unwrap();
        symlink(&second, &first).unwrap();
        symlink("missing", &third).unwrap();
        symlink("tool", &fourth).unwrap();
        let path = ["first", "second", "third", "fourth"]
            .into_iter()
            .map(|name| temp.0.join(name).display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        let inventory = vec![
            package("apt", "tool-pkg", "tool"),
            package("apt", "tool-pkg", "tool"),
        ];
        let owners = Fixture(BTreeMap::from([(
            first.clone(),
            vec![("apt".into(), "tool-pkg".into())],
        )]));
        let result = inspect_with(
            &host(&path),
            "tool",
            &inventory,
            &owners,
            &Cancellation::default(),
        )
        .unwrap();
        assert_eq!(result.resolved, Some(first.clone()));
        assert_eq!(result.candidates.len(), 4);
        assert_eq!(result.candidates[0].target, Some(second));
        assert_eq!(result.candidates[0].owners[0].state, OwnerState::Ambiguous);
        assert_eq!(result.candidates[1].owners[0].state, OwnerState::Unknown);
        assert_eq!(result.candidates[2].state, CandidateState::BrokenLink);
        assert_eq!(result.candidates[3].state, CandidateState::LinkLoop);
        assert_eq!(
            inspect_with(
                &host(&path),
                "../tool",
                &inventory,
                &owners,
                &Cancellation::default()
            )
            .unwrap_err()
            .to_string(),
            "expected a command name without a path"
        );
        assert!(inspect_with(
            &host(&temp.0.join("second").display().to_string()),
            "tool",
            &inventory,
            &owners,
            &Cancellation::default()
        )
        .unwrap()
        .resolved
        .is_some());
    }
    #[test]
    fn symlink_and_target_ownership_retain_the_claimed_path() {
        let temp = Temp::new();
        let bin = temp.0.join("bin");
        fs::create_dir(&bin).unwrap();
        let link = bin.join("fixture");
        let target = temp.0.join("fixture-target");
        crate::test_support::write_executable(&target, b"never run").unwrap();
        symlink(&target, &link).unwrap();
        let records = Fixture(BTreeMap::from([
            (link.clone(), vec![("apt".into(), "shim:amd64".into())]),
            (target.clone(), vec![("apt".into(), "real:amd64".into())]),
        ]));
        let report = inspect_with(
            &host(&bin.display().to_string()),
            "fixture",
            &[
                package("apt", "shim", "shim"),
                package("apt", "real", "real"),
            ],
            &records,
            &Cancellation::default(),
        )
        .unwrap();
        let owners = &report.candidates[0].owners;
        assert_eq!(owners.len(), 2);
        assert!(owners.iter().any(|owner| owner.path == link
            && owner.native_name == "shim:amd64"
            && owner.state == OwnerState::Known));
        assert!(owners.iter().any(|owner| owner.path == target
            && owner.native_name == "real:amd64"
            && owner.state == OwnerState::Known));
    }
    #[test]
    fn native_owner_parsers_keep_exact_architecture_and_ignore_invalid_lines() {
        assert_eq!(
            parse_owner_records(
                "apt",
                "fixture:amd64, helper:all: /usr/bin/fixture\ninvalid\n"
            ),
            vec![
                ("apt".into(), "fixture:amd64".into()),
                ("apt".into(), "helper:all".into())
            ]
        );
        assert_eq!(
            parse_owner_records("dnf", "fixture|x86_64\nmissing-arch|\ninvalid\n"),
            vec![("dnf".into(), "fixture:x86_64".into())]
        );
        assert_eq!(
            parse_owner_records("zypper", "fixture|noarch\n"),
            vec![("zypper".into(), "fixture:noarch".into())]
        );
        assert_eq!(
            parse_owner_records("pacman", "fixture\n\nhelper\n"),
            vec![
                ("pacman".into(), "fixture".into()),
                ("pacman".into(), "helper".into())
            ]
        );
        assert!(parse_owner_records("unknown", "fixture").is_empty());
    }
    #[test]
    fn native_inspection_uses_only_read_only_manager_queries_for_synthetic_paths() {
        let temp = Temp::new();
        let bin = temp.0.join("bin");
        fs::create_dir(&bin).unwrap();
        let path = bin.join("fixture");
        crate::test_support::write_executable(&path, b"never executed").unwrap();
        let result = inspect_native(
            &host(&bin.display().to_string()),
            "fixture",
            &[],
            &Cancellation::default(),
        )
        .unwrap();
        assert_eq!(result.resolved, Some(path));
        assert_eq!(result.candidates.len(), 1);
        assert!(result.candidates[0]
            .owners
            .iter()
            .all(|owner| owner.state != OwnerState::Known));
    }
    #[test]
    fn inspection_cancellation_and_uninstalled_owner_records_stay_explicit() {
        let temp = Temp::new();
        let executable = temp.0.join("fixture");
        crate::test_support::write_executable(&executable, b"never executed").unwrap();
        let host = host(&temp.0.display().to_string());
        let owners = Fixture(BTreeMap::from([(
            executable,
            vec![("apt".into(), "former-package:amd64".into())],
        )]));
        let mut unavailable = package("apt", "former-package", "former");
        unavailable.installed_version = None;
        let report = inspect_with(
            &host,
            "fixture",
            &[unavailable.clone()],
            &owners,
            &Cancellation::default(),
        )
        .unwrap();
        assert_eq!(report.candidates[0].owners[0].state, OwnerState::Unmatched);
        assert!(audit(&[unavailable], vec![]).installed_copies.is_empty());
        let cancel = Cancellation::default();
        cancel.cancel();
        assert!(matches!(
            inspect_with(&host, "fixture", &[], &owners, &cancel),
            Err(ExecutionError::Cancelled)
        ));
        for invalid in ["", ".", "..", "a/b", "line\nbreak", &"x".repeat(256)] {
            assert!(inspect_with(&host, invalid, &[], &owners, &Cancellation::default()).is_err());
        }
    }
    #[cfg(target_os = "linux")]
    fn flatpak_host(path: &Path, bridge: &Path) -> Host {
        let mut host = Host::new(
            Runtime::Flatpak,
            BTreeMap::from([(OsString::from("PATH"), path.as_os_str().to_owned())]),
        );
        host.set_bridge_for_tests(bridge);
        host
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn sandbox_paths_map_back_to_the_host() {
        let host = flatpak_host(Path::new("/usr/bin"), Path::new("/usr/bin/true"));
        assert_eq!(
            host_path(
                &host,
                Path::new("/usr/bin/x"),
                Path::new("/run/host/usr/lib/x")
            ),
            Path::new("/usr/lib/x")
        );
        assert_eq!(
            host_path(&host, Path::new("/usr/bin/x"), Path::new("/app/bin/x")),
            Path::new("/usr/bin/x")
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn unreadable_plain_and_sandbox_local_candidates_keep_their_state() {
        let temp = Temp::new();
        let bin = temp.0.join("bin");
        let locked = temp.0.join("locked");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&locked).unwrap();
        fs::write(bin.join("data"), b"not executable").unwrap();
        symlink(locked.join("tool"), bin.join("hidden")).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let host = host(&bin.display().to_string());
        let source = Fixture(BTreeMap::new());
        let cancel = Cancellation::default();
        let state = |command: &str| {
            inspect_with(&host, command, &[], &source, &cancel)
                .unwrap()
                .candidates[0]
                .state
                .clone()
        };
        assert_eq!(state("data"), CandidateState::NotExecutable);
        let root = rustix::process::geteuid().is_root();
        let hidden = state("hidden");
        assert!(
            hidden == CandidateState::Unavailable || root && hidden == CandidateState::BrokenLink
        );
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        // In a sandbox, a link that resolves inside the sandbox names itself.
        crate::test_support::write_executable(temp.0.join("real"), b"never executed").unwrap();
        symlink(temp.0.join("real"), bin.join("tool")).unwrap();
        let sandboxed = flatpak_host(&bin, Path::new("/usr/bin/true"));
        let report = inspect_with(&sandboxed, "tool", &[], &source, &cancel).unwrap();
        assert_eq!(report.candidates[0].target, Some(bin.join("tool")));
        assert_eq!(report.candidates[0].owners[0].state, OwnerState::Unknown);
    }
    #[test]
    fn homebrew_prefix_names_the_only_homebrew_folders() {
        let host = Host::new(
            Runtime::Native,
            BTreeMap::from([(
                OsString::from("HOMEBREW_PREFIX"),
                OsString::from("/nonexistent-brew"),
            )]),
        );
        let roots: Vec<_> = Layout::native(&host)
            .roots
            .into_iter()
            .filter(|(_, manager)| manager.starts_with("homebrew"))
            .collect();
        assert_eq!(
            roots,
            [
                (PathBuf::from("/nonexistent-brew/Cellar"), "homebrew"),
                (PathBuf::from("/nonexistent-brew/Caskroom"), "homebrew-cask")
            ]
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn native_owner_databases_are_read_through_the_host() {
        let temp = Temp::new();
        let bin = temp.0.join("bin");
        fs::create_dir(&bin).unwrap();
        let tool = bin.join("tool");
        crate::test_support::write_executable(&tool, b"never executed").unwrap();
        let bridge = temp.0.join("spawn");
        crate::test_support::write_executable(
            &bridge,
            "#!/bin/sh\ncase \"$*\" in\n  */usr/bin/dpkg-query*) echo \"apt-tool: $tool\" ;;\n  */usr/bin/rpm*) echo 'tool|x86_64' ;;\n  */usr/bin/pacman*) echo pacman-tool ;;\nesac\n",
        )
        .unwrap();
        let mut dnf = package("dnf", "tool", "tool");
        dnf.id.architecture = "x86_64".into();
        let report = inspect_native(
            &flatpak_host(&bin, &bridge),
            "tool",
            &[dnf.clone()],
            &Cancellation::default(),
        )
        .unwrap();
        let owners = &report.candidates[0].owners;
        assert_eq!(owners.len(), 1);
        assert_eq!(owners[0].state, OwnerState::Known);
        assert_eq!(owners[0].packages, [dnf.id]);
        let unmatched = inspect_native(
            &flatpak_host(&bin, &bridge),
            "tool",
            &[],
            &Cancellation::default(),
        )
        .unwrap();
        let records: Vec<_> = unmatched.candidates[0]
            .owners
            .iter()
            .map(|owner| (owner.manager.as_str(), owner.native_name.as_str()))
            .collect();
        assert_eq!(
            records,
            [
                ("apt", "apt-tool"),
                ("pacman", "pacman-tool"),
                ("rpm", "tool:x86_64")
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn owner_queries_require_complete_successful_replies_from_installed_managers() {
        let temp = Temp::new();
        let bin = temp.0.join("bin");
        fs::create_dir(&bin).expect("create a fixture PATH");
        crate::test_support::write_executable(bin.join("tool"), b"never executed")
            .expect("create an inspected fixture");
        let bridge = temp.0.join("spawn");
        let mut installed = package("zypper", "owner", "fixture");
        installed.id.architecture = "x86_64".into();
        let mut not_installed = package("dnf", "owner", "fixture");
        not_installed.installed_version = None;
        let expected = installed.id.clone();
        for (size, exit, claimed) in [(8192, 0, true), (8192, 7, false), (70_000, 0, false)] {
            crate::test_support::write_executable(
                &bridge,
                format!(
                    "#!/bin/sh\ncase \"$*\" in\n  */usr/bin/rpm*) printf 'owner|x86_64\\n%{size}s' x; exit {exit} ;;\nesac\n"
                ),
            )
            .expect("write the fake package manager reply");
            let host = flatpak_host(&bin, &bridge);
            let report = inspect_native(
                &host,
                "tool",
                &[installed.clone(), not_installed.clone()],
                &Cancellation::default(),
            )
            .expect("inspect the synthetic executable");
            let owners = &report.candidates[0].owners;
            if claimed {
                assert_eq!(owners.len(), 1);
                assert_eq!(owners[0].state, OwnerState::Known);
                assert_eq!(
                    owners[0].packages.as_slice(),
                    std::slice::from_ref(&expected)
                );
            } else {
                assert_eq!(owners.len(), 1);
                assert_eq!(
                    owners[0].state,
                    OwnerState::Unknown,
                    "size {size}, exit {exit}: {owners:?}"
                );
                assert!(owners[0].packages.is_empty());
            }
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn dpkg_leftovers_need_a_bounded_status_and_existing_files() {
        let temp = Temp::new();
        assert!(dpkg_leftovers(&temp.0).is_empty());
        fs::create_dir_all(temp.0.join("var/lib/dpkg")).unwrap();
        fs::create_dir_all(temp.0.join("etc")).unwrap();
        fs::write(temp.0.join("etc/kept.conf"), b"x").unwrap();
        let status = temp.0.join("var/lib/dpkg/status");
        fs::write(
            &status,
            "Package: gone\nStatus: deinstall ok config-files\nConffiles:\n /etc/kept.conf abc\n /etc/missing.conf def\n etc/relative.conf 0\n /etc/../kept.conf 1\n",
        )
        .unwrap();
        let rows = dpkg_leftovers(&temp.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, Path::new("/etc/kept.conf"));
        assert_eq!(rows[0].size_bytes, Some(1));
        let status_file = fs::OpenOptions::new()
            .write(true)
            .open(&status)
            .expect("open the synthetic dpkg database");
        status_file
            .set_len(67_108_864)
            .expect("fill through the database limit");
        let rows = dpkg_leftovers(&temp.0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, Path::new("/etc/kept.conf"));
        status_file
            .set_len(67_108_865)
            .expect("extend past the database limit");
        assert!(dpkg_leftovers(&temp.0).is_empty());
    }

    #[test]
    fn native_and_flatpak_leftovers_read_from_the_selected_filesystem() {
        let temp = Temp::new();
        let native = temp.0.join("native");
        let flatpak = temp.0.join("flatpak");
        for (root, name) in [(&native, "desktop"), (&flatpak, "host")] {
            let database = root.join("var/lib/dpkg");
            fs::create_dir_all(&database).expect("create the fixture database");
            fs::create_dir(root.join("etc")).expect("create the fixture config directory");
            fs::write(root.join("etc").join(name), name).expect("create the residual file");
            fs::write(
                database.join("status"),
                format!("Package: gone\nStatus: deinstall ok config-files\nConffiles:\n /etc/{name} recorded\n"),
            )
            .expect("write the synthetic dpkg status");
        }
        DPKG_FIXTURE_ROOTS.with(|slot| {
            slot.replace(Some((native, flatpak)));
        });
        let reports = [Runtime::Native, Runtime::Flatpak]
            .map(|runtime| native_leftovers(&Host::new(runtime, BTreeMap::new())));
        DPKG_FIXTURE_ROOTS.with(|slot| {
            slot.take();
        });
        for (report, file) in reports.iter().zip(["/etc/desktop", "/etc/host"]) {
            assert_eq!(report.len(), 1);
            assert_eq!(report[0].path, Path::new(file));
        }
    }
    #[test]
    fn audit_locations_require_an_explicit_appimage_identity() {
        let mut managed = package("appimage", "pkgdeck-aaaa.AppImage", "appimage");
        managed.id.scope = Scope::Environment {
            path: "/synthetic/apps".into(),
        };
        let mut external = package("appimage", "/synthetic/external.AppImage", "external");
        external.id.scope = Scope::User { uid: 1000 };
        let mut environment = package("pip", "fixture", "pip");
        environment.id.scope = Scope::Environment {
            path: "/synthetic/venv".into(),
        };
        let report = audit(&[managed, external, environment], vec![]);
        assert_eq!(
            report
                .installed_copies
                .iter()
                .find(|copy| copy.package.name == "pkgdeck-aaaa.AppImage")
                .unwrap()
                .location
                .as_deref(),
            Some(Path::new("/synthetic/apps/pkgdeck-aaaa.AppImage"))
        );
        assert_eq!(
            report
                .installed_copies
                .iter()
                .find(|copy| copy.package.name == "/synthetic/external.AppImage")
                .unwrap()
                .location
                .as_deref(),
            Some(Path::new("/synthetic/external.AppImage"))
        );
        assert_eq!(
            report
                .installed_copies
                .iter()
                .find(|copy| copy.package.name == "fixture")
                .unwrap()
                .location,
            None
        );

        let mut unrelated = Vec::new();
        for name in [
            "else.AppImage",
            "pkgdeck-archive.zip",
            "pkgdeck-sub/nested.AppImage",
        ] {
            let mut item = package("appimage", name, "fixture");
            item.id.scope = Scope::Environment {
                path: "/synthetic/apps".into(),
            };
            unrelated.push(item);
        }
        let mut relative = package("appimage", "external.AppImage", "fixture");
        relative.id.scope = Scope::User { uid: 1000 };
        unrelated.push(relative);
        let report = audit(&unrelated, vec![]);
        assert_eq!(report.installed_copies.len(), 4);
        assert!(report
            .installed_copies
            .iter()
            .all(|copy| copy.location.is_none()));
    }

    #[test]
    fn residual_files_ignore_other_fields_and_count_repeated_config_paths_once() {
        let temp = Temp::new();
        fs::create_dir(temp.0.join("etc")).expect("create the fixture directory");
        for name in ["a", "b", "description", "summary"] {
            fs::write(temp.0.join("etc").join(name), "fixture").expect("create a fixture file");
        }
        let status = concat!(
            "Package: gone\n",
            "Status: deinstall ok config-files\n",
            "Summary: A package that was removed\n /etc/summary wrong-field\n",
            "Conffiles:\n /etc/a recorded\n /etc/b recorded\n /etc/a repeated\n",
            "Description: A package that was removed\n /etc/description wrong-field\n",
        );
        let actual = dpkg_residuals(status, &temp.0);
        let paths: Vec<_> = actual.iter().map(|row| row.path.as_path()).collect();
        assert_eq!(paths, [Path::new("/etc/a"), Path::new("/etc/b")]);
    }
    #[test]
    fn audit_keeps_exact_copies_and_only_dpkg_owned_residual_paths() {
        let temp = Temp::new();
        let config = temp.0.join("etc/synthetic.conf");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, b"abc").unwrap();
        fs::write(temp.0.join("etc/unique.conf"), b"four").unwrap();
        symlink(&config, temp.0.join("etc/synthetic-link")).unwrap();
        // A blank conffile line names nothing.
        let status = "Package: removed-pkg\nStatus: deinstall ok config-files\nConffiles:\n /etc/synthetic.conf deadbeef\n /etc/synthetic-link deadbeef\n /etc/unique.conf deadbeef\n  \n /etc/missing deadbeef\n\nPackage: installed-pkg\nStatus: install ok installed\nConffiles:\n /etc/synthetic.conf deadbeef\n";
        let leftovers = dpkg_residuals(status, &temp.0);
        assert_eq!(leftovers.len(), 2);
        assert!(leftovers
            .iter()
            .all(|row| row.path != Path::new("/etc/synthetic.conf")));
        assert_eq!(
            leftovers
                .iter()
                .find(|row| row.path == Path::new("/etc/unique.conf"))
                .unwrap()
                .size_bytes,
            Some(4)
        );
        assert_eq!(
            leftovers
                .iter()
                .find(|row| row.path == Path::new("/etc/synthetic-link"))
                .unwrap()
                .size_bytes,
            None
        );
        let inventory = vec![
            package("apt", "player", "player"),
            package("flatpak", "org.example.Player", "player"),
        ];
        let report = audit(&inventory, leftovers);
        assert_eq!(report.groups.len(), 1);
        assert_eq!(report.groups[0].copies.len(), 2);
        assert_ne!(
            report.groups[0].copies[0].package,
            report.groups[0].copies[1].package
        );
        assert_eq!(report.installed_copies.len(), 2);
    }
}
