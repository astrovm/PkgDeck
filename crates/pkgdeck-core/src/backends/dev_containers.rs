//! Development containers made with Toolbx (`toolbox`) or Distrobox: one row
//! per container, the way image-based systems (Fedora Silverblue, Bazzite,
//! Aurora…) install developer tools.
//!
//! Updating a container upgrades every package inside it with the
//! container's own package manager. Whether anything is pending is never
//! guessed, so rows report updates as unknown. Containers are never created
//! here. Removing one runs the tool's own `rm --force`, which deletes the
//! container and everything installed in it; the home folder it shares with
//! the host is kept.
//!
//! Only the invoking user's rootless containers are listed. A container
//! Distrobox made is a Distrobox row even when its image carries the Toolbx
//! label (as `fedora-toolbox` images do), so it never appears twice.
use super::{availability, bytes, invalid, transport_path, NativeTransport, Transport};
use crate::{engine::*, package::*, process::*};
use serde::Deserialize;
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf};

const CAPABILITIES: &[Capability] = &[
    Capability::Search,
    Capability::Details,
    Capability::Installed,
    Capability::Upgrade,
    Capability::Remove,
];
/// Labels Toolbx puts on its containers (current and pre-0.0.90).
const TOOLBOX_LABELS: [&str; 2] = [
    "com.github.containers.toolbox",
    "com.github.debarshiray.toolbox",
];
/// Package managers looked for inside a Toolbx container, in this order.
const MANAGERS: [&str; 6] = ["dnf", "apt-get", "pacman", "zypper", "apk", "xbps-install"];
/// Finds the container's package manager. Fixed text: nothing is interpolated.
const FIND_MANAGER: &str = "for m in dnf apt-get pacman zypper apk xbps-install; do \
    if command -v \"$m\" >/dev/null 2>&1; then echo \"$m\"; exit 0; fi; done; exit 3";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Kind {
    Toolbox,
    Distrobox,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Self::Toolbox => "toolbox",
            Self::Distrobox => "distrobox",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Toolbox => "Toolbx",
            Self::Distrobox => "Distrobox",
        }
    }
    fn homepage(self) -> &'static str {
        match self {
            Self::Toolbox => "https://containertoolbx.org/",
            Self::Distrobox => "https://distrobox.it/",
        }
    }
}

pub struct DevContainers<T = NativeTransport> {
    transport: T,
    kind: Kind,
}

/// One container as its tool reports it.
#[derive(Clone, Debug, Default, PartialEq)]
struct Found {
    /// Short (12 character) container id.
    id: String,
    name: String,
    image: String,
    running: bool,
    /// The container engine's own status text, like "Up 2 minutes".
    status: String,
    /// Creation time, seconds since the Unix epoch, when known.
    created: Option<i64>,
    /// The image's declared version label, when it has one.
    image_version: Option<String>,
}

/// One entry of `podman ps --all --format json`.
#[derive(Deserialize, Debug, Default)]
#[serde(default, rename_all = "PascalCase")]
struct PodmanContainer {
    id: String,
    names: Vec<String>,
    image: String,
    state: String,
    status: String,
    created: Option<serde_json::Value>,
    labels: Option<BTreeMap<String, String>>,
    mounts: Option<Vec<String>>,
}

impl PodmanContainer {
    fn label(&self, key: &str) -> Option<&str> {
        self.labels.as_ref()?.get(key).map(String::as_str)
    }
    /// Distrobox's own test: its label, or one of the mounts it adds.
    fn made_by_distrobox(&self) -> bool {
        self.label("manager") == Some("distrobox")
            || self
                .mounts
                .iter()
                .flatten()
                .any(|mount| mount.contains("distrobox"))
    }
    fn toolbox(&self) -> bool {
        TOOLBOX_LABELS
            .iter()
            .any(|key| self.label(key) == Some("true"))
            && !self.made_by_distrobox()
    }
    fn found(&self) -> Option<Found> {
        let name = self.names.first()?;
        if !valid_name(name) || !valid_id(&self.id) {
            return None;
        }
        Some(Found {
            id: self.id.chars().take(12).collect(),
            name: name.clone(),
            image: self.image.clone(),
            running: self.state == "running",
            status: if self.status.is_empty() {
                self.state.clone()
            } else {
                self.status.clone()
            },
            created: self.created.as_ref().and_then(serde_json::Value::as_i64),
            image_version: self
                .label("org.opencontainers.image.version")
                .or_else(|| self.label("version"))
                .filter(|v| !v.is_empty() && v.len() <= 64 && !v.contains(char::is_whitespace))
                .map(Into::into),
        })
    }
}

/// Container names Podman and Docker accept: `[a-zA-Z0-9][a-zA-Z0-9_.-]*`.
/// The first character also keeps a name from ever reading as an option.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

fn valid_id(id: &str) -> bool {
    id.len() >= 12 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Removes terminal color sequences (`ESC [ … letter`).
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `distrobox list --no-color`:
/// `ID           | NAME                 | STATUS             | IMAGE`
fn parse_distrobox_list(text: &str) -> Vec<Found> {
    plain(text)
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('|').map(str::trim).collect();
            let [id, name, status, image] = fields.as_slice() else {
                return None;
            };
            if !valid_id(id) || !valid_name(name) || image.is_empty() {
                return None;
            }
            Some(Found {
                id: (*id).into(),
                name: (*name).into(),
                image: (*image).into(),
                // Distrobox's own rule for the "running" color.
                running: status.starts_with("Up") || status.contains("running"),
                status: (*status).into(),
                created: None,
                image_version: None,
            })
        })
        .collect()
}

fn parse_podman(output: &[u8]) -> Result<Vec<PodmanContainer>, serde_json::Error> {
    // Podman 3 printed `null` for no containers.
    Ok(serde_json::from_slice::<Option<Vec<PodmanContainer>>>(output)?.unwrap_or_default())
}

/// `registry.fedoraproject.org/fedora-toolbox:43` → `43`;
/// `…/ubuntu@sha256:abcdef…` → `sha256:abcdef012345`; no tag → `latest`.
fn image_tag(image: &str) -> String {
    if let Some((_, digest)) = image.split_once('@') {
        return digest.chars().take(19).collect();
    }
    let last = image.rsplit('/').next().unwrap_or(image);
    match last.split_once(':') {
        Some((_, tag)) if !tag.is_empty() => tag.into(),
        _ => "latest".into(),
    }
}

/// `2026-09-28` in UTC, from seconds since the Unix epoch.
fn utc_date(seconds: i64) -> String {
    // Howard Hinnant's days-to-civil algorithm.
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// What Distrobox has put on the host for one container: the commands
/// `distrobox-export --bin` wrote to `~/.local/bin`, and the applications
/// `distrobox-export --app` added to `~/.local/share/applications`.
#[derive(Debug, Default, PartialEq)]
struct Exports {
    binaries: Vec<String>,
    applications: Vec<String>,
}

/// An exported command is a script with `# distrobox_binary` and
/// `# name: <container>` lines.
fn exported_binary(text: &str, container: &str) -> bool {
    let mut lines = text.lines().map(str::trim);
    lines.clone().any(|line| line == "# distrobox_binary")
        && lines.any(|line| line.strip_prefix("# name:").map(str::trim) == Some(container))
}

/// An exported application's `Exec=` runs `distrobox-enter -n <container>`;
/// its name has " (on <container>)" appended, which is dropped here.
fn exported_application(text: &str, container: &str) -> Option<String> {
    let mut name = None;
    let mut ours = false;
    let mut in_entry = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some(value) = line.strip_prefix("Name=") {
            name.get_or_insert_with(|| value.trim().to_owned());
        } else if let Some(exec) = line.strip_prefix("Exec=") {
            let words: Vec<&str> = exec.split_whitespace().collect();
            ours = words
                .first()
                .is_some_and(|program| program.ends_with("distrobox-enter"))
                && words
                    .windows(2)
                    .any(|pair| pair[0] == "-n" && pair[1] == container);
        }
    }
    let name = name?;
    ours.then(|| {
        name.strip_suffix(&format!(" (on {container})"))
            .unwrap_or(&name)
            .to_owned()
    })
}

/// Small text files only; exports are a few hundred bytes.
fn small_text(path: &std::path::Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

fn sorted_entries(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    entries
}

impl<T> DevContainers<T> {
    pub fn toolbox(transport: T) -> Self {
        Self {
            transport,
            kind: Kind::Toolbox,
        }
    }
    pub fn distrobox(transport: T) -> Self {
        Self {
            transport,
            kind: Kind::Distrobox,
        }
    }
}

impl<T: Transport> DevContainers<T> {
    fn id_str(&self) -> &'static str {
        self.kind.id()
    }

    fn tool(
        &self,
        args: &[&str],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        self.transport.dev_tool(self.id_str(), &args, cancel, write)
    }

    fn podman(&self, cancel: &Cancellation) -> Result<Vec<PodmanContainer>, EngineError> {
        let args: Vec<OsString> = ["ps", "--all", "--format", "json"]
            .iter()
            .map(OsString::from)
            .collect();
        let output = bytes(
            self.id_str(),
            self.transport.container("podman", &args, cancel, false)?,
        )?;
        parse_podman(&output).map_err(|error| invalid(self.id_str(), error))
    }

    fn containers(&self, cancel: &Cancellation) -> Result<Vec<Found>, EngineError> {
        let mut found = match self.kind {
            Kind::Toolbox => self
                .podman(cancel)?
                .iter()
                .filter(|c| c.toolbox())
                .filter_map(PodmanContainer::found)
                .collect(),
            Kind::Distrobox => {
                let output = bytes(
                    self.id_str(),
                    self.tool(&["list", "--no-color"], cancel, false)?,
                )?;
                let text = String::from_utf8(output).map_err(|e| invalid(self.id_str(), e))?;
                parse_distrobox_list(&text)
            }
        };
        found.sort_by(|a, b| a.name.cmp(&b.name));
        found.dedup_by(|a, b| a.name == b.name);
        Ok(found)
    }

    fn home(&self) -> Option<PathBuf> {
        transport_path(&self.transport, "HOME")
    }

    fn data_home(&self) -> Option<PathBuf> {
        transport_path(&self.transport, "XDG_DATA_HOME")
            .or_else(|| self.home().map(|home| home.join(".local/share")))
    }

    /// The icon of the launcher `distrobox create` adds for the container.
    fn launcher_icon(&self, name: &str) -> Option<PathBuf> {
        let launcher = self
            .data_home()?
            .join("applications")
            .join(format!("{name}.desktop"));
        let text = small_text(&launcher)?;
        let enters = text.lines().any(|line| {
            line.strip_prefix("Exec=").is_some_and(|exec| {
                let words: Vec<&str> = exec.split_whitespace().collect();
                words.first().is_some_and(|p| p.ends_with("distrobox"))
                    && words.get(1) == Some(&"enter")
                    && words.last() == Some(&name)
            })
        });
        let icon = text
            .lines()
            .find_map(|line| line.strip_prefix("Icon="))
            .map(|icon| PathBuf::from(icon.trim()))?;
        (enters && icon.is_absolute() && icon.is_file()).then_some(icon)
    }

    fn exports(&self, name: &str) -> Exports {
        let Some(home) = self.home() else {
            return Exports::default();
        };
        let binaries = sorted_entries(&home.join(".local/bin"))
            .into_iter()
            .filter(|path| small_text(path).is_some_and(|text| exported_binary(&text, name)))
            .filter_map(|path| Some(path.file_name()?.to_str()?.to_owned()))
            .collect();
        let prefix = format!("{name}-");
        let applications = sorted_entries(&home.join(".local/share/applications"))
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .and_then(|f| f.to_str())
                    .is_some_and(|f| f.starts_with(&prefix) && f.ends_with(".desktop"))
            })
            .filter_map(|path| exported_application(&small_text(&path)?, name))
            .collect();
        Exports {
            binaries,
            applications,
        }
    }

    fn package(&self, found: &Found) -> Package {
        let short_image = found.image.rsplit('/').next().unwrap_or(&found.image);
        let state = if found.running { "running" } else { "stopped" };
        Package {
            id: PackageId {
                backend: self.id_str().into(),
                name: found.name.clone(),
                architecture: "unknown".into(),
                scope: Scope::User {
                    uid: rustix::process::getuid().as_raw(),
                },
                remote: None,
                reference: None,
            },
            display_name: found.name.clone(),
            summary: format!("{short_image} · {state}"),
            installed_version: Some(
                found
                    .image_version
                    .clone()
                    .unwrap_or_else(|| image_tag(&found.image)),
            ),
            candidate_version: None,
            // Knowing would mean starting the container and refreshing its
            // repositories, so it is never guessed.
            update: UpdateAvailability::Unknown,
            icon: match self.kind {
                Kind::Distrobox => self.launcher_icon(&found.name),
                Kind::Toolbox => None,
            },
            component_ids: vec![],
            homepages: vec![self.kind.homepage().into()],
            adopt_with: None,
            waiting_until: None,
        }
    }

    fn rows(&self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(self
            .containers(cancel)?
            .iter()
            .map(|found| self.package(found))
            .collect())
    }

    fn find(&self, id: &PackageId, cancel: &Cancellation) -> Result<Found, EngineError> {
        if id.backend != self.id_str() || !valid_name(&id.name) {
            return Err(invalid(self.id_str(), "foreign or invalid container"));
        }
        self.containers(cancel)?
            .into_iter()
            .find(|found| found.name == id.name)
            .ok_or(EngineError::NotFound)
    }

    /// Distrobox lists no creation time; Podman does, when it runs the
    /// container. Its entry is used only when the id matches exactly.
    fn podman_details(&self, found: &Found, cancel: &Cancellation) -> Option<Found> {
        self.podman(cancel)
            .ok()?
            .iter()
            .find(|c| c.id.starts_with(&found.id) && c.names.first() == Some(&found.name))
            .and_then(PodmanContainer::found)
    }

    /// Runs `toolbox run --container <name> <args…>`.
    fn toolbox_run(
        &self,
        name: &str,
        args: &[&str],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        let mut all = vec!["run", "--container", name];
        all.extend_from_slice(args);
        self.tool(&all, cancel, write)
    }

    /// The upgrade commands for a Toolbx container's package manager, each
    /// run through `sudo -S` (Toolbx users have an empty password, so sudo
    /// asks nothing; with a real password it fails instead of waiting).
    /// `manager` is one of `MANAGERS`.
    fn toolbox_steps(manager: &str) -> Vec<Vec<&'static str>> {
        const APT: [&str; 2] = ["env", "DEBIAN_FRONTEND=noninteractive"];
        let steps: Vec<Vec<&str>> = match manager {
            "dnf" => vec![vec!["dnf", "-y", "upgrade", "--refresh"]],
            "apt-get" => vec![
                [&APT[..], &["apt-get", "update"]].concat(),
                [
                    &APT[..],
                    &[
                        "apt-get",
                        "-y",
                        "-o",
                        "Dpkg::Options::=--force-confdef",
                        "-o",
                        "Dpkg::Options::=--force-confold",
                        "upgrade",
                    ],
                ]
                .concat(),
            ],
            "pacman" => vec![vec!["pacman", "-Syu", "--noconfirm"]],
            "zypper" => vec![vec!["zypper", "--non-interactive", "update"]],
            "apk" => vec![vec!["apk", "upgrade", "--update-cache"]],
            _ => vec![vec!["xbps-install", "-Suy"]],
        };
        steps
            .into_iter()
            .map(|step| [&["sudo", "-S"][..], &step].concat())
            .collect()
    }

    fn sudo_refused(error: &ExecutionError) -> bool {
        let ExecutionError::Failed(result) = error else {
            return false;
        };
        let stderr = String::from_utf8_lossy(&result.stderr);
        stderr.contains("sudo:")
            && (stderr.contains("password is required")
                || stderr.contains("no password was provided")
                || stderr.contains("incorrect password"))
    }

    fn upgrade(
        &self,
        found: &Found,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<bool, EngineError> {
        let name = found.name.as_str();
        let mut deferred = false;
        let mut last = String::new();
        match self.kind {
            Kind::Distrobox => {
                progress(Progress::Message(format!(
                    "Updating the packages in {name} with distrobox upgrade…"
                )));
                let completion = self.tool(&["upgrade", name], cancel, true)?;
                deferred |= completion.cancellation_deferred;
                last = String::from_utf8_lossy(&bytes(self.id_str(), completion)?).into();
            }
            Kind::Toolbox => {
                progress(Progress::Message(format!(
                    "Looking for the package manager in {name}…"
                )));
                // This starts the container if it was stopped, as entering
                // it would.
                let unknown = || {
                    invalid(
                        self.id_str(),
                        format!("{name} has no package manager PkgDeck knows how to run"),
                    )
                };
                let output =
                    match self.toolbox_run(name, &["sh", "-c", FIND_MANAGER], cancel, false) {
                        Err(ExecutionError::Failed(result)) if result.code == Some(3) => {
                            return Err(unknown())
                        }
                        result => bytes(self.id_str(), result?)?,
                    };
                let manager = String::from_utf8_lossy(&output)
                    .lines()
                    .map(str::trim)
                    .rfind(|line| MANAGERS.contains(line))
                    .map(str::to_owned)
                    .ok_or_else(unknown)?;
                let steps = Self::toolbox_steps(&manager);
                if cancel.requested() {
                    return Err(EngineError::Cancelled);
                }
                for step in steps {
                    progress(Progress::Message(format!(
                        "Running {} in {name}…",
                        step[2..].join(" ")
                    )));
                    let completion = match self.toolbox_run(name, &step, cancel, true) {
                        Err(error) if Self::sudo_refused(&error) => {
                            return Err(invalid(
                                self.id_str(),
                                format!(
                                    "sudo in {name} asks for a password; update it from a terminal with `toolbox enter {name}`"
                                ),
                            ))
                        }
                        result => result?,
                    };
                    deferred |= completion.cancellation_deferred;
                    last = String::from_utf8_lossy(&bytes(self.id_str(), completion)?).into();
                    // A later step never starts after cancellation.
                    if cancel.requested() {
                        break;
                    }
                }
            }
        }
        if let Some(line) = last.lines().map(str::trim).rfind(|l| !l.is_empty()) {
            progress(Progress::Message(plain(line)));
        }
        Ok(deferred)
    }

    /// `toolbox rm --force <name>` or `distrobox rm --force <name>`: removes
    /// the container even while it runs, without asking. Distrobox also
    /// deletes its exports and launcher; neither touches the home folder.
    /// No `--` goes before the name: `distrobox rm` drops every name after
    /// it. Names never start with a dash (see `valid_name`).
    fn remove(
        &self,
        found: &Found,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        let name = found.name.as_str();
        progress(Progress::Message(format!(
            "Removing the container {name} and everything installed in it with {} rm…",
            self.id_str()
        )));
        let completion = self.tool(&["rm", "--force", name], cancel, true)?;
        let deferred = completion.cancellation_deferred;
        bytes(self.id_str(), completion)?;
        // Verify with a fresh read; writes may finish after cancellation.
        if self
            .containers(&Cancellation::default())?
            .iter()
            .any(|c| c.name == found.name)
        {
            return Err(invalid(
                self.id_str(),
                format!(
                    "{} rm finished, but the container {name} is still there",
                    self.id_str()
                ),
            ));
        }
        Ok(OperationOutcome {
            cancellation_deferred: deferred,
        })
    }
}

impl<T: Transport> DevContainers<T> {
    /// Whether the tool is there. Off Linux it is not probed: the
    /// containers need a Linux kernel.
    fn detect_on(
        &mut self,
        linux: bool,
        cancel: &Cancellation,
    ) -> Result<Availability, EngineError> {
        if !linux {
            return Ok(Availability::Unavailable(format!(
                "{} containers run on Linux",
                self.kind.label()
            )));
        }
        let probe = match self.kind {
            Kind::Toolbox => "--version",
            Kind::Distrobox => "version",
        };
        availability(self.tool(&[probe], cancel, false))
    }
}

impl<T: Transport> Backend for DevContainers<T> {
    fn id(&self) -> &str {
        self.id_str()
    }
    fn capabilities(&self) -> &[Capability] {
        CAPABILITIES
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        self.detect_on(cfg!(target_os = "linux"), cancel)
    }
    fn may_have(&self, name: &str) -> bool {
        valid_name(name)
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        // Only existing containers: creating one is left to the tool.
        Ok(self
            .rows(cancel)?
            .into_iter()
            .filter(|row| search_matches(&row.id.name, query))
            .collect())
    }
    fn lookup(&mut self, name: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        if !valid_name(name) {
            return Ok(vec![]);
        }
        Ok(self
            .rows(cancel)?
            .into_iter()
            .filter(|row| row.id.name == name)
            .collect())
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.rows(cancel)
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        let mut found = self.find(id, cancel)?;
        if self.kind == Kind::Distrobox {
            if let Some(podman) = self.podman_details(&found, cancel) {
                found.created = podman.created;
                found.image_version = podman.image_version;
            }
        }
        let package = self.package(&found);
        let mut made = format!("Made from {}", found.image);
        if let Some(version) = &found.image_version {
            made.push_str(&format!(" (image version {version})"));
        }
        if let Some(created) = found.created {
            made.push_str(&format!(" on {}", utc_date(created)));
        }
        let mut lines = vec![
            format!("{made}."),
            format!("Container {}, status: {}.", found.id, found.status),
        ];
        let command = match self.kind {
            Kind::Toolbox => {
                lines.push(
                    "Updating runs the container's package manager (dnf, apt-get, pacman, zypper, apk or xbps-install) through `toolbox run` and sudo, starting the container if it is stopped.".into(),
                );
                format!("toolbox enter {}", found.name)
            }
            Kind::Distrobox => {
                let exports = self.exports(&found.name);
                let mut exported = vec![];
                if !exports.applications.is_empty() {
                    exported.push(format!("applications {}", exports.applications.join(", ")));
                }
                if !exports.binaries.is_empty() {
                    exported.push(format!(
                        "commands {} in ~/.local/bin",
                        exports.binaries.join(", ")
                    ));
                }
                if !exported.is_empty() {
                    lines.push(format!("Exported to the host: {}.", exported.join("; ")));
                }
                lines.push(
                    "Updating runs `distrobox upgrade`, which upgrades every package with the container's own package manager, starting the container if it is stopped.".into(),
                );
                format!("distrobox enter {}", found.name)
            }
        };
        lines.push(format!(
            "Install tools with `{command}`. Removing runs `{} rm --force`, which deletes the container and everything installed in it{}; your home folder is kept.",
            self.id_str(),
            match self.kind {
                Kind::Toolbox => "",
                Kind::Distrobox => ", along with what it exported to the host",
            }
        ));
        Ok(PackageDetails {
            package,
            description: lines.join(" "),
            homepage: Some(self.kind.homepage().into()),
            dependencies: vec![],
            data: None,
        })
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        let (id, remove) = match operation {
            Operation::Upgrade(id) => (id, false),
            Operation::Remove(id) => (id, true),
            _ => return Err(self.unsupported(operation.capability())),
        };
        let found = self.find(id, cancel)?;
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        if remove {
            return self.remove(&found, cancel, progress);
        }
        let deferred = self.upgrade(&found, cancel, progress)?;
        // Verify with a fresh read; writes may finish after cancellation.
        let after = self.containers(&Cancellation::default())?;
        if !after
            .iter()
            .any(|c| c.name == found.name && c.id == found.id)
        {
            return Err(invalid(
                self.id_str(),
                format!(
                    "{} finished, but the container {} is no longer listed",
                    self.id_str(),
                    found.name
                ),
            ));
        }
        Ok(OperationOutcome {
            cancellation_deferred: deferred,
        })
    }
}

#[cfg(test)]
#[path = "dev_containers_tests.rs"]
mod tests;
