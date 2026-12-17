//! Updates for upstream-owned CLI installations. Discovery never installs tools.
use super::*;
use semver::Version;
use serde_json::Value;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandaloneTool {
    Codex,
    Claude,
    Grok,
    OpenCode,
    Cursor,
    Copilot,
    Kiro,
    Antigravity,
    Amp,
    Droid,
    Solana,
    Anchor,
    Foundry,
    Cua,
    CuaDriver,
}
impl StandaloneTool {
    pub const ALL: [Self; 15] = [
        Self::Codex,
        Self::Claude,
        Self::Grok,
        Self::OpenCode,
        Self::Cursor,
        Self::Copilot,
        Self::Kiro,
        Self::Antigravity,
        Self::Amp,
        Self::Droid,
        Self::Solana,
        Self::Anchor,
        Self::Foundry,
        Self::Cua,
        Self::CuaDriver,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Grok => "grok",
            Self::OpenCode => "opencode",
            Self::Cursor => "cursor",
            Self::Copilot => "copilot",
            Self::Kiro => "kiro",
            Self::Antigravity => "antigravity",
            Self::Amp => "amp",
            Self::Droid => "droid",
            Self::Solana => "solana",
            Self::Anchor => "anchor",
            Self::Foundry => "foundry",
            Self::Cua => "cua",
            Self::CuaDriver => "cua-driver",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Grok => "Grok",
            Self::OpenCode => "OpenCode",
            Self::Cursor => "Cursor CLI",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Kiro => "Kiro CLI",
            Self::Antigravity => "Antigravity CLI",
            Self::Amp => "Amp",
            Self::Droid => "Factory Droid",
            Self::Solana => "Solana CLI (Agave)",
            Self::Anchor => "Anchor (AVM)",
            Self::Foundry => "Foundry",
            Self::Cua => "Cua",
            Self::CuaDriver => "Cua Driver",
        }
    }
    /// What the person needs to do once an update is in.
    fn after_update_note(self) -> &'static str {
        match self {
            // Its installer stops the MCP servers of running agents. Claude
            // Code starts its own again, but not every agent may.
            Self::CuaDriver => "Restart any agent that lost its Cua Driver tools.",
            _ => "Restart existing sessions to use it.",
        }
    }
    /// What finishes an update when PkgDeck's own try fails.
    fn refresh_command(self) -> &'static str {
        match self {
            Self::CuaDriver => "cua-driver skills update",
            _ => "cua connect update",
        }
    }
    /// Text a tool's `--version` output must contain, where it names itself.
    /// The rest install a bare binary whose output is only a version.
    fn version_marker(self) -> Option<&'static str> {
        match self {
            Self::Copilot => Some("GitHub Copilot CLI"),
            Self::Kiro => Some("kiro-cli"),
            Self::Solana => Some("agave-install"),
            Self::Foundry => Some("forge"),
            // The space keeps `cua-driver` from answering as `cua`.
            Self::Cua => Some("cua "),
            Self::CuaDriver => Some("cua-driver"),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Installation {
    launcher: PathBuf,
    /// What installs a new release: the launcher itself, or the toolchain's
    /// own installer beside it (`avm`, `foundryup`).
    updater: PathBuf,
    version: Version,
    channel: String,
}
trait StandaloneIo: Send {
    fn locate(
        &self,
        tool: StandaloneTool,
        cancel: &Cancellation,
    ) -> Result<Option<Installation>, EngineError>;
    fn latest(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Version, EngineError>;
    fn update(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        version: &Version,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError>;
    /// Brings up to date what a tool's updater leaves alone, like the copies
    /// of itself it gave other programs. `None` when there's nothing to do.
    fn after_update(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Option<Completion>, EngineError>;
    fn remove(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError>;
}
struct NativeStandalone {
    host: Host,
    /// Removal moves files here instead of deleting them, so a mistake can
    /// be undone: macOS's `trash`. Linux deletes them.
    trash: Option<PathBuf>,
    /// Remembered `--version` answers; `None` asks every time.
    versions: Option<Versions>,
}
/// Each binary's `--version` answer, kept until the binary changes. Some
/// tools take seconds to answer it.
struct Versions {
    store: Option<crate::cache::Store>,
    /// Clean answers by fingerprint of the launcher and its binary.
    seen: Mutex<BTreeMap<String, Completion>>,
}
impl Versions {
    fn new(store: Option<crate::cache::Store>) -> Self {
        Self {
            store,
            seen: Mutex::default(),
        }
    }
    fn seen(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Completion>> {
        self.seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
    fn read(
        &self,
        tool: StandaloneTool,
        launcher: &Path,
        run: impl FnOnce() -> Result<Completion, ExecutionError>,
    ) -> Result<Completion, ExecutionError> {
        use crate::cache::{fingerprint, Watch};
        let binary = fs::canonicalize(launcher).unwrap_or_else(|_| launcher.into());
        let watches = [Watch::file(launcher), Watch::file(binary)];
        let before = fingerprint(&watches, &[]).unwrap_or_default();
        if let Some(known) = self.seen().get(&before) {
            return Ok(known.clone());
        }
        let result = crate::cache::completion(
            self.store.as_ref(),
            tool.id(),
            "version",
            &[&launcher.to_string_lossy()],
            &watches,
            &[],
            run,
        )?;
        let clean = result.code == Some(0) && !result.truncated;
        if clean && fingerprint(&watches, &[]).unwrap_or_default() == before {
            self.seen().insert(before, result.clone());
        }
        Ok(result)
    }
    /// After an update or removal, which may change more than the binary.
    fn forget(&self, tool: StandaloneTool) {
        self.seen().clear();
        if let Some(store) = &self.store {
            store.invalidate(tool.id());
        }
    }
}
pub struct Standalone {
    tool: StandaloneTool,
    io: Box<dyn StandaloneIo>,
}
impl Standalone {
    pub fn native(tool: StandaloneTool) -> Self {
        Self {
            tool,
            io: Box::new(NativeStandalone {
                host: Host::current(),
                trash: cfg!(target_os = "macos").then(|| "/usr/bin/trash".into()),
                versions: Some(Versions::new(crate::cache::Store::user())),
            }),
        }
    }
}
fn invalid_data(tool: StandaloneTool, reason: impl std::fmt::Display) -> EngineError {
    invalid(tool.id(), reason)
}
/// GitHub answers 403 or 429 when an address checks too often. Say that
/// instead of showing curl's words.
fn github_rate_limit(tool: StandaloneTool, url: &str, error: EngineError) -> EngineError {
    let EngineError::Execution(ExecutionError::Failed(result)) = &error else {
        return error;
    };
    let stderr = String::from_utf8_lossy(&result.stderr);
    if url.starts_with("https://github.com/")
        && (stderr.contains("error: 403") || stderr.contains("error: 429"))
    {
        return invalid_data(
            tool,
            "GitHub is limiting update checks from this network. Try again in about an hour",
        );
    }
    error
}
/// Which release of each Cua product the official installer would install.
const CUA_MANIFEST: &str =
    "https://github.com/trycua/cua/releases/download/cua-install-latest/release-artifacts.json";
/// Cua's installers and programs send usage events unless told not to.
fn no_telemetry() -> [(&'static str, OsString); 1] {
    [("DO_NOT_TRACK", "1".into())]
}
enum ReleaseLink<'a> {
    Tag(&'a str),
    /// The repository moved; its latest link is at the new name.
    Moved,
}
/// Where GitHub's latest-release link points: a release tag, or the same
/// link under a moved repository's new name.
fn release_link(location: &str) -> Option<ReleaseLink<'_>> {
    let rest = location.strip_prefix("https://github.com/")?;
    let mut parts = rest.splitn(5, '/');
    let (owner, repo, releases) = (parts.next()?, parts.next()?, parts.next()?);
    let plain = |part: &str| {
        part.bytes().any(|b| b != b'.')
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    if !plain(owner) || !plain(repo) || releases != "releases" {
        return None;
    }
    match (parts.next()?, parts.next()) {
        ("latest", None) => Some(ReleaseLink::Moved),
        ("tag", Some(tag)) if plain(tag) => Some(ReleaseLink::Tag(tag)),
        _ => None,
    }
}
fn version(tool: StandaloneTool, text: &str) -> Result<Version, EngineError> {
    // Foundry marks its stable builds `1.3.5-stable`; the suffix is not a
    // pre-release.
    let text = text
        .trim()
        .trim_start_matches("rust-v")
        .trim_start_matches('v')
        .trim_end_matches("-stable");
    Version::parse(text)
        .or_else(|error| date_version(text).ok_or(error))
        .map_err(|error| invalid_data(tool, format!("invalid version: {error}")))
}
/// Date versions such as Cursor's `2026.09.26-dd393fe`, which semver rejects
/// for the leading zero. The build suffix is metadata: dates set precedence.
fn date_version(text: &str) -> Option<Version> {
    let (date, build) = match text.split_once('-') {
        Some((date, build)) => (date, Some(build)),
        None => (text, None),
    };
    let mut parts = date.split('.').map(|part| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u64>().ok())
            .flatten()
    });
    let (major, minor, patch) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    let mut version = Version::new(major, minor, patch);
    if let Some(build) = build {
        version.build = semver::BuildMetadata::new(build).ok()?;
    }
    Some(version)
}
fn installed_version(tool: StandaloneTool, text: &str) -> Result<Version, EngineError> {
    text.split_whitespace()
        .map(|part| part.trim_end_matches(['.', ',']))
        .find_map(|part| version(tool, part).ok())
        .ok_or_else(|| invalid_data(tool, "unrecognized installed version"))
}
impl Standalone {
    fn installation(&self, cancel: &Cancellation) -> Result<Installation, EngineError> {
        self.io
            .locate(self.tool, cancel)?
            .ok_or(EngineError::NotFound)
    }
    fn package(&self, installation: &Installation, candidate: Option<Version>) -> Package {
        Package {
            id: PackageId {
                backend: self.tool.id().into(),
                name: self.tool.id().into(),
                architecture: std::env::consts::ARCH.into(),
                scope: Scope::User {
                    uid: rustix::process::getuid().as_raw(),
                },
                remote: None,
                reference: Some(installation.launcher.to_string_lossy().into()),
            },
            display_name: self.tool.name().into(),
            summary: "Standalone CLI tool".into(),
            installed_version: Some(installation.version.to_string()),
            update: match &candidate {
                Some(candidate) if candidate.cmp_precedence(&installation.version).is_gt() => {
                    UpdateAvailability::Available
                }
                Some(_) => UpdateAvailability::Current,
                None => UpdateAvailability::Unknown,
            },
            candidate_version: candidate.map(|v| v.to_string()),
            icon: None,
            component_ids: vec![],
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        }
    }
    /// Shows what a tool's updater or removal printed; returns whether it
    /// finished after a cancellation.
    fn finish(
        &self,
        completion: Completion,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<bool, EngineError> {
        let deferred = completion.cancellation_deferred;
        let output = bytes(self.id(), completion)?;
        if !output.is_empty() {
            progress(Progress::Message(String::from_utf8_lossy(&output).into()));
        }
        Ok(deferred)
    }
    /// Runs what follows an update. The tool is already updated by then, so
    /// a failure here only says what's left to do.
    fn refresh(
        &self,
        updated: &Installation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> bool {
        let refreshed = self
            .io
            .after_update(self.tool, updated, cancel)
            .and_then(|completion| match completion {
                Some(completion) => self.finish(completion, progress),
                None => Ok(false),
            });
        refreshed.unwrap_or_else(|error| {
            progress(Progress::Message(format!(
                "{} is updated, but its skills and MCP settings aren't ({error}). Run `{}` to finish.",
                self.tool.name(),
                self.tool.refresh_command(),
            )));
            false
        })
    }
    fn remove(
        &self,
        installation: &Installation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        progress(Progress::Message(format!(
            "Removing {} {}…",
            self.tool.name(),
            installation.version
        )));
        let completion = self.io.remove(self.tool, installation, cancel)?;
        let deferred = self.finish(completion, progress)?;
        // Native writes may complete after cancellation. Verification must still run.
        if self
            .io
            .locate(self.tool, &Cancellation::default())?
            .is_some()
        {
            return Err(invalid_data(
                self.tool,
                "removal finished but the tool is still installed",
            ));
        }
        progress(Progress::Message(format!(
            "{} removed. Its settings were kept.",
            self.tool.name()
        )));
        Ok(OperationOutcome {
            cancellation_deferred: deferred,
        })
    }
}
impl Backend for Standalone {
    fn id(&self) -> &str {
        self.tool.id()
    }
    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Search,
            Capability::Installed,
            Capability::Details,
            Capability::Upgrade,
            Capability::Remove,
        ]
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        Ok(if self.io.locate(self.tool, cancel)?.is_some() {
            Availability::Available
        } else {
            Availability::Unavailable("No supported standalone installation found".into())
        })
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        // Search only known installed tools; never manufacture install offers.
        if !self
            .tool
            .name()
            .to_lowercase()
            .contains(&query.to_lowercase())
            && !self.tool.id().contains(&query.to_lowercase())
        {
            return Ok(vec![]);
        }
        Ok(self
            .io
            .locate(self.tool, cancel)?
            .map(|i| self.package(&i, None))
            .into_iter()
            .collect())
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let Some(installation) = self.io.locate(self.tool, cancel)? else {
            return Ok(vec![]);
        };
        let candidate = self.io.latest(self.tool, &installation, cancel)?;
        Ok(vec![self.package(&installation, Some(candidate))])
    }
    fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        let installation = self.installation(cancel)?;
        let package = self.package(&installation, None);
        if package.id != *id {
            return Err(EngineError::NotFound);
        }
        Ok(PackageDetails {
            description: format!(
                "{} standalone installation\n{}\nChannel: {}",
                self.tool.name(),
                installation.launcher.display(),
                installation.channel
            ),
            package,
            homepage: None,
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
        let (Operation::Upgrade(id) | Operation::Remove(id)) = operation else {
            return Err(self.unsupported(operation.capability()));
        };
        let installation = self.installation(cancel)?;
        if self.package(&installation, None).id != *id {
            return Err(EngineError::NotFound);
        }
        if let Operation::Remove(_) = operation {
            return self.remove(&installation, cancel, progress);
        }
        let candidate = self.io.latest(self.tool, &installation, cancel)?;
        if !candidate.cmp_precedence(&installation.version).is_gt() {
            return Ok(OperationOutcome::default());
        }
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        progress(Progress::Message(format!(
            "Updating {} {} → {} with its own updater…",
            self.tool.name(),
            installation.version,
            candidate
        )));
        let completion = self
            .io
            .update(self.tool, &installation, &candidate, cancel)?;
        let deferred = self.finish(completion, progress)?;
        // Native writes may complete after cancellation. Verification must still run.
        let updated = self.installation(&Cancellation::default())?;
        if !updated
            .version
            .cmp_precedence(&installation.version)
            .is_gt()
        {
            return Err(invalid_data(self.tool, "updater completed without installing a newer version; check the tool's update policy"));
        }
        let deferred = self.refresh(&updated, cancel, progress) || deferred;
        progress(Progress::Message(format!(
            "{} updated to {}. {}",
            self.tool.name(),
            updated.version,
            self.tool.after_update_note()
        )));
        Ok(OperationOutcome {
            cancellation_deferred: deferred,
        })
    }
}

fn read_text(path: &Path) -> Result<Option<String>, EngineError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ExecutionError::from(e).into()),
    };
    let mut bytes = Vec::new();
    file.take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(ExecutionError::from)?;
    if bytes.len() > 1024 * 1024 {
        return Err(ExecutionError::Invalid("standalone metadata too large".into()).into());
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| ExecutionError::Invalid(e.to_string()).into())
}
impl NativeStandalone {
    fn home(&self) -> Result<PathBuf, EngineError> {
        self.host
            .var("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or_else(|| ExecutionError::Invalid("absolute HOME required".into()).into())
    }
    fn setting_path(&self, key: &str, default: PathBuf) -> Result<PathBuf, EngineError> {
        let path = self.host.var(key).map(PathBuf::from).unwrap_or(default);
        if !path.is_absolute() {
            return Err(ExecutionError::Invalid(format!("{key} must be absolute")).into());
        }
        Ok(path)
    }
    fn fetch(&self, url: &str, cancel: &Cancellation) -> Result<String, EngineError> {
        self.curl(
            &[
                "--location",
                "--proto-redir",
                "=https",
                "--max-filesize",
                "1048576",
                url,
            ],
            1024 * 1024,
            cancel,
        )
    }
    /// Where `url` redirects, without following it.
    fn redirect(&self, url: &str, cancel: &Cancellation) -> Result<String, EngineError> {
        self.curl(
            &[
                "--output",
                "/dev/null",
                "--write-out",
                "%{redirect_url}",
                url,
            ],
            64 * 1024,
            cancel,
        )
    }
    /// curl over HTTPS only, with short timeouts, then `args`.
    fn curl(
        &self,
        args: &[&str],
        output_bytes: usize,
        cancel: &Cancellation,
    ) -> Result<String, EngineError> {
        let curl = self.host.resolve("curl")?.ok_or_else(|| {
            ExecutionError::Disabled("curl is required to check standalone updates".into())
        })?;
        let args: Vec<OsString> = [
            "-q",
            "--fail",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--connect-timeout",
            "5",
            "--max-time",
            "15",
            "--user-agent",
            "PkgDeck",
        ]
        .iter()
        .chain(args)
        .map(Into::into)
        .collect();
        let result = self.host.read(
            &curl,
            &args,
            Limits {
                timeout: Duration::from_secs(20),
                output_bytes,
            },
            cancel,
        )?;
        let bytes = bytes("standalone", result)?;
        String::from_utf8(bytes).map_err(|e| invalid("standalone", e))
    }
    fn version_at(
        &self,
        tool: StandaloneTool,
        launcher: &Path,
        cancel: &Cancellation,
    ) -> Result<Option<Version>, EngineError> {
        let run = || {
            self.host
                .read(launcher, &["--version".into()], Limits::default(), cancel)
        };
        let output = match &self.versions {
            Some(versions) => versions.read(tool, launcher, run)?,
            None => run()?,
        };
        let text = String::from_utf8_lossy(&bytes(tool.id(), output)?).into_owned();
        // A binary with the right name that does not identify as the tool is
        // someone else's.
        if tool
            .version_marker()
            .is_some_and(|marker| !text.contains(marker))
        {
            return Ok(None);
        }
        installed_version(tool, &text).map(Some)
    }
}

impl NativeStandalone {
    /// Agave's installer keeps releases in its data folder and records the
    /// release channel it follows in its config.
    fn locate_solana(
        &self,
        home: &Path,
        cancel: &Cancellation,
    ) -> Result<Option<Installation>, EngineError> {
        let tool = StandaloneTool::Solana;
        let install = home.join(".local/share/solana/install");
        let launcher = install.join("active_release/bin/agave-install");
        if native_binary(tool, &launcher, &install.join("releases"))?.is_none() {
            return Ok(None);
        }
        let Some(config) = read_text(&home.join(".config/solana/install/config.yml"))? else {
            return Ok(None);
        };
        let Some(channel) = solana_channel(&config) else {
            return Ok(None);
        };
        let Some(version) = self.version_at(tool, &launcher, cancel)? else {
            return Ok(None);
        };
        Ok(Some(Installation {
            updater: launcher.clone(),
            launcher,
            version,
            channel,
        }))
    }
    /// AVM keeps each Anchor release as `bin/anchor-<version>` and names the
    /// active one in `.version`.
    fn locate_anchor(&self, home: &Path) -> Result<Option<Installation>, EngineError> {
        let tool = StandaloneTool::Anchor;
        let avm = self.setting_path("AVM_HOME", home.join(".avm"))?;
        let bin = avm.join("bin");
        let launcher = bin.join("avm");
        if native_binary(tool, &launcher, &bin)?.is_none() {
            return Ok(None);
        }
        let Some(active) = read_text(&avm.join(".version"))? else {
            return Ok(None);
        };
        let active = active.trim();
        let version = version(tool, active)?;
        if native_binary(tool, &bin.join(format!("anchor-{active}")), &bin)?.is_none() {
            return Ok(None);
        }
        Ok(Some(Installation {
            updater: launcher.clone(),
            launcher,
            version,
            channel: "latest".into(),
        }))
    }
    /// foundryup installs each release under `versions` and links forge,
    /// cast, anvil and chisel into `bin`, beside itself.
    fn locate_foundry(
        &self,
        home: &Path,
        cancel: &Cancellation,
    ) -> Result<Option<Installation>, EngineError> {
        let tool = StandaloneTool::Foundry;
        let root = self.setting_path("FOUNDRY_DIR", home.join(".foundry"))?;
        let launcher = root.join("bin/forge");
        let updater = root.join("bin/foundryup");
        if native_binary(tool, &launcher, &root)?.is_none()
            || native_binary(tool, &updater, &root.join("bin"))?.is_none()
        {
            return Ok(None);
        }
        let Some(version) = self.version_at(tool, &launcher, cancel)? else {
            return Ok(None);
        };
        Ok(Some(Installation {
            channel: if version.pre.as_str() == "nightly" {
                "nightly"
            } else {
                "stable"
            }
            .into(),
            launcher,
            updater,
            version,
        }))
    }
    /// The newest release on an Agave channel: the channel names a commit,
    /// and the workspace version at that commit is its release.
    fn solana_latest(
        &self,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Version, EngineError> {
        let tool = StandaloneTool::Solana;
        let target = match (std::env::consts::ARCH, std::env::consts::OS) {
            (arch, "macos") => format!("{arch}-apple-darwin"),
            (arch, _) => format!("{arch}-unknown-linux-gnu"),
        };
        let manifest = self.fetch(
            &format!(
                "https://release.anza.xyz/{}/solana-release-{target}.yml",
                installation.channel
            ),
            cancel,
        )?;
        let commit = manifest
            .lines()
            .find_map(|line| line.strip_prefix("commit:"))
            .map(str::trim)
            .filter(|commit| commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(|| invalid_data(tool, "channel names no release commit"))?;
        let cargo = self.fetch(
            &format!("https://raw.githubusercontent.com/anza-xyz/agave/{commit}/Cargo.toml"),
            cancel,
        )?;
        let release = cargo
            .split("[workspace.package]")
            .nth(1)
            .and_then(|section| {
                section
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("version = \""))
            })
            .and_then(|rest| rest.split('"').next())
            .ok_or_else(|| invalid_data(tool, "release names no version"))?;
        version(tool, release)
    }
}

/// The channel an Agave config follows (`explicit_release: !Channel
/// stable`), or `pinned` for a fixed release; anything else isn't Agave's.
fn solana_channel(config: &str) -> Option<String> {
    let release = config
        .lines()
        .find_map(|line| line.strip_prefix("explicit_release:"))?
        .trim();
    if release.starts_with("!Semver ") {
        return Some("pinned".into());
    }
    release
        .strip_prefix("!Channel ")
        .filter(|channel| matches!(*channel, "stable" | "beta" | "edge"))
        .map(Into::into)
}

impl StandaloneIo for NativeStandalone {
    fn locate(
        &self,
        tool: StandaloneTool,
        cancel: &Cancellation,
    ) -> Result<Option<Installation>, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let home = self.home()?;
        let (launcher, root) = match tool {
            StandaloneTool::Codex => (
                self.setting_path("CODEX_INSTALL_DIR", home.join(".local/bin"))?
                    .join("codex"),
                self.setting_path("CODEX_HOME", home.join(".codex"))?
                    .join("packages/standalone/releases"),
            ),
            StandaloneTool::Claude => (
                home.join(".local/bin/claude"),
                self.setting_path("XDG_DATA_HOME", home.join(".local/share"))?
                    .join("claude/versions"),
            ),
            StandaloneTool::Grok => (
                self.setting_path("GROK_BIN_DIR", home.join(".grok/bin"))?
                    .join("grok"),
                home.join(".grok/downloads"),
            ),
            StandaloneTool::OpenCode => (
                home.join(".opencode/bin/opencode"),
                home.join(".opencode/bin"),
            ),
            // Grok's installer can also create `~/.local/bin/agent`; only a
            // launcher resolving into Cursor's own versions folder is Cursor's.
            StandaloneTool::Cursor => {
                let root = home.join(".local/share/cursor-agent/versions");
                let agent = home.join(".local/bin/agent");
                let launcher = if native_binary(tool, &agent, &root)?.is_some() {
                    agent
                } else {
                    home.join(".local/bin/cursor-agent")
                };
                (launcher, root)
            }
            // These installers place one binary in ~/.local/bin; Homebrew, npm
            // and system packages link from elsewhere and are not adopted.
            StandaloneTool::Copilot => (home.join(".local/bin/copilot"), home.join(".local/bin")),
            StandaloneTool::Kiro => (home.join(".local/bin/kiro-cli"), home.join(".local/bin")),
            StandaloneTool::Antigravity => (home.join(".local/bin/agy"), home.join(".local/bin")),
            StandaloneTool::Amp => {
                let root = self
                    .setting_path("AMP_HOME", home.join(".amp"))?
                    .join("bin");
                (root.join("amp"), root)
            }
            StandaloneTool::Droid => (home.join(".local/bin/droid"), home.join(".local/bin")),
            StandaloneTool::Cua => (home.join(".local/bin/cua"), home.join(".local/bin")),
            // On macOS the installer links to the app that wraps the binary.
            StandaloneTool::CuaDriver => {
                let launcher = home.join(".local/bin/cua-driver");
                let root = cua_driver_root(
                    &launcher,
                    self.host
                        .filesystem_path(Path::new("/Applications/CuaDriver.app")),
                    self.cua_driver_home(&home)?.join("packages/releases"),
                );
                (launcher, root)
            }
            StandaloneTool::Solana => return self.locate_solana(&home, cancel),
            StandaloneTool::Anchor => return self.locate_anchor(&home),
            StandaloneTool::Foundry => return self.locate_foundry(&home, cancel),
        };
        let Some(binary) = native_binary(tool, &launcher, &root)? else {
            return Ok(None);
        };
        if tool == StandaloneTool::Codex {
            // bin/codex sits two levels below its release folder.
            let manifest = binary
                .ancestors()
                .nth(2)
                .map(|release| release.join("codex-package.json"))
                .unwrap_or_default();
            let Some(text) = read_text(&manifest)? else {
                return Ok(None);
            };
            let data: Value = serde_json::from_str(&text).map_err(|e| invalid_data(tool, e))?;
            if data["layoutVersion"] != 1
                || data["entrypoint"] != "bin/codex"
                || data["variant"] != "codex"
            {
                return Ok(None);
            }
        }
        let mut channel = "latest".to_owned();
        if tool == StandaloneTool::Claude {
            let config = self.setting_path("CLAUDE_CONFIG_DIR", home.join(".claude"))?;
            for path in [
                config.join("settings.json"),
                self.host.filesystem_path(std::path::Path::new(
                    "/etc/claude-code/managed-settings.json",
                )),
            ] {
                if let Some(text) = read_text(&path)? {
                    let settings: Value =
                        serde_json::from_str(&text).map_err(|e| invalid_data(tool, e))?;
                    if let Some(value) = settings.get("autoUpdatesChannel") {
                        channel = value
                            .as_str()
                            .filter(|v| matches!(*v, "stable" | "latest"))
                            .ok_or_else(|| invalid_data(tool, "unsupported update channel"))?
                            .into();
                    }
                }
            }
        } else if matches!(tool, StandaloneTool::Grok | StandaloneTool::CuaDriver) {
            channel = "configured channel".into();
        }
        let Some(version) = self.version_at(tool, &launcher, cancel)? else {
            return Ok(None);
        };
        Ok(Some(Installation {
            version,
            updater: launcher.clone(),
            launcher,
            channel,
        }))
    }
    fn latest(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Version, EngineError> {
        match (tool, installation.channel.as_str()) {
            // A pinned Agave release and Foundry's nightly builds have
            // no newer release to offer.
            (StandaloneTool::Solana, "pinned") | (StandaloneTool::Foundry, "nightly") => {
                return Ok(installation.version.clone());
            }
            (StandaloneTool::Solana, _) => return self.solana_latest(installation, cancel),
            _ => {}
        }
        if tool == StandaloneTool::Grok {
            let output = self.host.read(
                &installation.launcher,
                &["update".into(), "--check".into(), "--json".into()],
                Limits {
                    timeout: Duration::from_secs(30),
                    ..Limits::default()
                },
                cancel,
            )?;
            let data: Value = serde_json::from_slice(&bytes(tool.id(), output)?)
                .map_err(|e| invalid_data(tool, e))?;
            if !data["error"].is_null() || data["installer"] != "internal" {
                return Err(invalid_data(
                    tool,
                    "native update check failed or installation is managed externally",
                ));
            }
            match data["updateAvailable"].as_bool() {
                Some(false) => return Ok(installation.version.clone()),
                Some(true) => {}
                None => return Err(invalid_data(tool, "missing update availability")),
            }
            return version(
                tool,
                data["latestVersion"]
                    .as_str()
                    .ok_or_else(|| invalid_data(tool, "missing latestVersion"))?,
            );
        }
        if tool == StandaloneTool::CuaDriver {
            // Its own check follows the channel it's on, and remembers the
            // answer for a day: GitHub's API allows an address only 60 checks
            // an hour, and `trycua/cua` has no latest link for this tool.
            let output = self.host.read(
                &installation.launcher,
                &["check-update".into(), "--json".into()],
                Limits {
                    timeout: Duration::from_secs(30),
                    ..Limits::default()
                },
                cancel,
            )?;
            let data: Value = serde_json::from_slice(&bytes(tool.id(), output)?)
                .map_err(|e| invalid_data(tool, e))?;
            if !data["error"].is_null() {
                return Err(invalid_data(tool, "its update check failed"));
            }
            match data["update_available"].as_bool() {
                Some(false) => return Ok(installation.version.clone()),
                Some(true) => {}
                None => return Err(invalid_data(tool, "missing update availability")),
            }
            return version(
                tool,
                data["latest_version"]
                    .as_str()
                    .ok_or_else(|| invalid_data(tool, "missing latest_version"))?,
            );
        }
        if tool == StandaloneTool::Cua {
            // Every Cua product releases from `trycua/cua`, so its latest link
            // names whichever shipped last. The installer's manifest names
            // each product's release.
            let text = self
                .fetch(CUA_MANIFEST, cancel)
                .map_err(|error| github_rate_limit(tool, CUA_MANIFEST, error))?;
            let data: Value = serde_json::from_str(&text).map_err(|e| invalid_data(tool, e))?;
            return version(
                tool,
                data["versions"]["cli"]
                    .as_str()
                    .ok_or_else(|| invalid_data(tool, "missing CLI version"))?,
            );
        }
        if tool == StandaloneTool::Droid {
            // The installer script pins the current release as VER="x.y.z".
            let script = self.fetch("https://app.factory.ai/cli", cancel)?;
            let release = script
                .lines()
                .find_map(|line| line.trim().strip_prefix("VER=\""))
                .and_then(|rest| rest.split('"').next())
                .ok_or_else(|| invalid_data(tool, "installer names no release"))?;
            return version(tool, release);
        }
        if tool == StandaloneTool::Amp {
            return version(
                tool,
                &self.fetch("https://static.ampcode.com/cli/cli-version.txt", cancel)?,
            );
        }
        if tool == StandaloneTool::Cursor {
            // The installer script names the current release in its download URL.
            let script = self.fetch("https://cursor.com/install", cancel)?;
            let release = script
                .split("downloads.cursor.com/lab/")
                .nth(1)
                .and_then(|rest| rest.split('/').next())
                .ok_or_else(|| invalid_data(tool, "installer names no release"))?;
            return version(tool, release);
        }
        if matches!(tool, StandaloneTool::Kiro | StandaloneTool::Antigravity) {
            let url = if tool == StandaloneTool::Kiro {
                "https://prod.download.cli.kiro.dev/stable/latest/manifest.json".to_owned()
            } else {
                let os = std::env::consts::OS.replace("macos", "darwin");
                let arch = std::env::consts::ARCH
                    .replace("aarch64", "arm64")
                    .replace("x86_64", "amd64");
                format!("https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{os}_{arch}.json")
            };
            let data: Value = serde_json::from_str(&self.fetch(&url, cancel)?)
                .map_err(|e| invalid_data(tool, e))?;
            return version(
                tool,
                data["version"]
                    .as_str()
                    .ok_or_else(|| invalid_data(tool, "missing version"))?,
            );
        }
        let repository = match tool {
            StandaloneTool::OpenCode => Some("anomalyco/opencode"),
            StandaloneTool::Anchor => Some("solana-foundation/anchor"),
            StandaloneTool::Foundry => Some("foundry-rs/foundry"),
            StandaloneTool::Copilot => Some("github/copilot-cli"),
            _ => None,
        };
        if let Some(repository) = repository {
            // The release page's latest link redirects to the newest stable
            // release, never a draft or pre-release. GitHub's API would allow
            // an address only 60 checks an hour.
            // A moved repository redirects to its new name first.
            let mut url = format!("https://github.com/{repository}/releases/latest");
            for _ in 0..3 {
                let location = self
                    .redirect(&url, cancel)
                    .map_err(|error| github_rate_limit(tool, &url, error))?;
                match release_link(location.trim()) {
                    Some(ReleaseLink::Tag(tag)) => return version(tool, tag),
                    Some(ReleaseLink::Moved) => url = location.trim().to_owned(),
                    None => break,
                }
            }
            return Err(invalid_data(tool, "no stable release"));
        }
        let url = match tool {
            StandaloneTool::Codex => "https://releases.openai.com/codex/channels/latest".into(),
            // Claude; every other tool returned above.
            _ => format!(
                "https://downloads.claude.ai/claude-code-releases/{}",
                installation.channel
            ),
        };
        let text = self.fetch(&url, cancel)?;
        if tool == StandaloneTool::Claude {
            return version(tool, &text);
        }
        let data: Value = serde_json::from_str(&text).map_err(|e| invalid_data(tool, e))?;
        if data["draft"].as_bool() == Some(true) || data["prerelease"].as_bool() == Some(true) {
            return Err(invalid_data(tool, "release is not stable"));
        }
        version(
            tool,
            data["tag_name"]
                .as_str()
                .ok_or_else(|| invalid_data(tool, "missing release tag"))?,
        )
    }
    fn update(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        candidate: &Version,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        let result = self.run_update(tool, installation, candidate, cancel);
        self.forget(tool);
        result
    }
    fn after_update(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Option<Completion>, EngineError> {
        let args: &[&str] = match tool {
            StandaloneTool::Cua => &["connect", "update"],
            StandaloneTool::CuaDriver
                if self
                    .cua_driver_home(&self.home()?)?
                    .join("skills/cua-driver")
                    .is_dir() =>
            {
                &["skills", "update"]
            }
            _ => return Ok(None),
        };
        Ok(Some(self.cua_step(&installation.launcher, args, cancel)?))
    }
    fn remove(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        let result = self.run_remove(tool, installation, cancel);
        self.forget(tool);
        result
    }
}

impl NativeStandalone {
    fn forget(&self, tool: StandaloneTool) {
        if let Some(versions) = &self.versions {
            versions.forget(tool);
        }
    }
    fn run_update(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        candidate: &Version,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        // Recheck ownership/layout immediately before invoking any updater.
        let current = self.locate(tool, cancel)?.ok_or(EngineError::NotFound)?;
        if current.launcher != installation.launcher {
            return Err(EngineError::NotFound);
        }
        if !current.version.cmp_precedence(candidate).is_lt() {
            return Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: vec![],
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            });
        }
        let args: Vec<OsString> = match tool {
            StandaloneTool::Codex => return self.install_codex(installation, candidate, cancel),
            StandaloneTool::Cua => return self.install_cua(candidate, cancel),
            StandaloneTool::CuaDriver => return self.install_cua_driver(cancel),
            StandaloneTool::Claude => vec!["update".into()],
            StandaloneTool::Grok => vec![
                "update".into(),
                "--version".into(),
                candidate.to_string().into(),
            ],
            StandaloneTool::OpenCode => vec![
                "upgrade".into(),
                candidate.to_string().into(),
                "--method".into(),
                "curl".into(),
            ],
            // These update to their latest release; the version check that
            // follows confirms it.
            StandaloneTool::Cursor
            | StandaloneTool::Copilot
            | StandaloneTool::Antigravity
            | StandaloneTool::Amp
            | StandaloneTool::Droid => vec!["update".into()],
            StandaloneTool::Kiro => vec!["update".into(), "--non-interactive".into()],
            // `agave-install update` follows the configured channel.
            StandaloneTool::Solana => vec!["update".into()],
            // `avm install` activates the release it installs. `avm update`
            // is not used: older AVMs pick pre-releases without binaries.
            // `--force` finishes an install that stopped after downloading
            // Anchor; without it AVM says it's installed and never switches.
            StandaloneTool::Anchor => vec![
                "install".into(),
                "--force".into(),
                candidate.to_string().into(),
            ],
            StandaloneTool::Foundry => vec!["--install".into(), "stable".into()],
        };
        Ok(self
            .host
            .standalone_write(&installation.updater, &args, &[], cancel)?)
    }
    fn run_remove(
        &self,
        tool: StandaloneTool,
        installation: &Installation,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        crate::host::refuse_root(true)?;
        // Recheck ownership/layout immediately before removing anything.
        let current = self.locate(tool, cancel)?.ok_or(EngineError::NotFound)?;
        if current.launcher != installation.launcher {
            return Err(EngineError::NotFound);
        }
        if tool == StandaloneTool::CuaDriver {
            return self.uninstall_cua_driver(cancel);
        }
        let home = self.home()?;
        let removal = self.removal(tool, &home)?;
        let targets = removal.targets(tool, &home)?;
        let disconnected = if tool == StandaloneTool::Cua {
            self.before_removing_cua(installation, &home, cancel)?
        } else {
            true
        };
        let mut completion = match &self.trash {
            Some(trash) => {
                let args: Vec<OsString> = targets.iter().map(Into::into).collect();
                self.host.standalone_write(trash, &args, &[], cancel)?
            }
            None => {
                for target in &targets {
                    delete(target)?;
                }
                Completion {
                    code: Some(0),
                    signal: None,
                    stdout: vec![],
                    stderr: vec![],
                    truncated: false,
                    cancellation_deferred: false,
                }
            }
        };
        // Only folders left empty go; anything else in them stays.
        for folder in &removal.emptied {
            let _ = fs::remove_dir(folder);
        }
        if !disconnected {
            completion.stdout.extend_from_slice(
                b"Some agents may still list Cua's skills or MCP server. Remove them in each agent's settings.\n",
            );
        }
        Ok(completion)
    }
}

/// What removing a tool takes away: what its official installer put there,
/// never the tool's settings, credentials or keys.
struct Removal {
    /// The tool's own folder. A launcher goes only while it resolves here.
    root: PathBuf,
    launchers: Vec<PathBuf>,
    /// Folders and files the installer created.
    paths: Vec<PathBuf>,
    /// Folders that go too once nothing else is left in them.
    emptied: Vec<PathBuf>,
}
impl NativeStandalone {
    /// Paths come from the same settings `locate` reads.
    fn removal(&self, tool: StandaloneTool, home: &Path) -> Result<Removal, EngineError> {
        let bin = home.join(".local/bin");
        let removal = |root: PathBuf, launchers: &[&str], paths: Vec<PathBuf>| Removal {
            launchers: launchers.iter().map(|name| bin.join(name)).collect(),
            root,
            paths,
            emptied: vec![],
        };
        Ok(match tool {
            StandaloneTool::Codex => {
                let dir = self.setting_path("CODEX_INSTALL_DIR", bin.clone())?;
                let codex = self.setting_path("CODEX_HOME", home.join(".codex"))?;
                let root = codex.join("packages/standalone");
                Removal {
                    launchers: vec![dir.join("codex"), dir.join("codex-code-mode-host")],
                    paths: vec![root.clone()],
                    root,
                    emptied: vec![codex.join("packages")],
                }
            }
            StandaloneTool::Claude => {
                let root = self
                    .setting_path("XDG_DATA_HOME", home.join(".local/share"))?
                    .join("claude");
                removal(root.clone(), &["claude"], vec![root])
            }
            // Grok links both `grok` and `agent`, beside itself and in
            // ~/.local/bin.
            StandaloneTool::Grok => {
                let dir = self.setting_path("GROK_BIN_DIR", home.join(".grok/bin"))?;
                let root = home.join(".grok/downloads");
                let mut removal = removal(root.clone(), &["grok", "agent"], vec![root]);
                removal
                    .launchers
                    .extend([dir.join("grok"), dir.join("agent")]);
                removal.emptied.push(home.join(".grok/bin"));
                removal
            }
            // ~/.opencode also holds OpenCode's plugins, which stay.
            StandaloneTool::OpenCode => {
                let root = home.join(".opencode/bin");
                removal(root.clone(), &[], vec![root])
            }
            StandaloneTool::Cursor => {
                let root = home.join(".local/share/cursor-agent");
                removal(root.clone(), &["agent", "cursor-agent"], vec![root])
            }
            StandaloneTool::Copilot => removal(bin.clone(), &["copilot"], vec![]),
            StandaloneTool::Kiro => removal(bin.clone(), &["kiro-cli", "kiro-cli-chat"], vec![]),
            StandaloneTool::Antigravity => removal(bin.clone(), &["agy"], vec![]),
            StandaloneTool::Droid => removal(bin.clone(), &["droid"], vec![]),
            // The installer links amp into ~/.local/bin and keeps its
            // download checks beside the binary.
            StandaloneTool::Amp => {
                let amp = self.setting_path("AMP_HOME", home.join(".amp"))?;
                let root = amp.join("bin");
                let mut paths = vec![root.clone()];
                paths.extend(
                    [
                        "amp-install-version.txt",
                        "amp-install-checksum.txt",
                        "amp-install-signature.minisign",
                        "signing-key.pub",
                    ]
                    .map(|name| amp.join(name)),
                );
                let mut removal = removal(root, &["amp"], paths);
                removal.emptied.push(amp);
                removal
            }
            // Keypairs and the installer's channel live in ~/.config/solana
            // and stay.
            StandaloneTool::Solana => {
                let solana = home.join(".local/share/solana");
                let mut removal =
                    removal(solana.join("install"), &[], vec![solana.join("install")]);
                removal.emptied.push(solana);
                removal
            }
            // AVM installs itself with Cargo, which records it beside `bin`.
            StandaloneTool::Anchor => {
                let avm = self.setting_path("AVM_HOME", home.join(".avm"))?;
                let paths = ["bin", ".version", ".crates.toml", ".crates2.json"]
                    .map(|name| avm.join(name))
                    .into();
                let mut removal = removal(avm.join("bin"), &[], paths);
                removal.emptied.push(avm);
                removal
            }
            // Cast wallets (keystores) and caches stay in the Foundry folder.
            StandaloneTool::Foundry => {
                let foundry = self.setting_path("FOUNDRY_DIR", home.join(".foundry"))?;
                let paths = ["bin", "versions", "share/man"]
                    .map(|name| foundry.join(name))
                    .into();
                let mut removal = removal(foundry.join("bin"), &[], paths);
                removal.emptied.extend([foundry.join("share"), foundry]);
                removal
            }
            // What ships with the CLI. ~/.cua, with your settings, sign-in
            // and Spaces, stays.
            StandaloneTool::Cua => removal(
                bin.clone(),
                &[
                    "cua",
                    "cua-microvm-init",
                    "cua-spacesd-linux-x86_64",
                    "cua-spacesd-linux-aarch64",
                    "cua-vz",
                    "cua-netgw",
                ],
                vec![],
            ),
            // `run_remove` hands this one to its own uninstaller.
            StandaloneTool::CuaDriver => return Err(EngineError::NotFound),
        })
    }
}
impl Removal {
    /// What to remove, checked like `native_binary` checks a launcher: a
    /// folder or file must be the user's own, not a link somewhere else, not
    /// in a package manager's prefix and not the home folder or above it.
    fn targets(&self, tool: StandaloneTool, home: &Path) -> Result<Vec<PathBuf>, EngineError> {
        let mut launchers: Vec<PathBuf> = vec![];
        let root = fs::canonicalize(&self.root).ok();
        for launcher in &self.launchers {
            // Launchers that now point elsewhere belong to something else.
            let ours = fs::canonicalize(launcher)
                .is_ok_and(|target| root.as_ref().is_some_and(|root| target.starts_with(root)));
            // GROK_BIN_DIR may name ~/.local/bin, listing a link twice.
            if ours && !launchers.contains(launcher) {
                launchers.push(launcher.clone());
            }
        }
        // Launchers go last, so a removal failing partway still leaves the
        // tool findable, and removable again.
        let mut targets = vec![];
        let home = fs::canonicalize(home).map_err(ExecutionError::from)?;
        for path in &self.paths {
            let metadata = match fs::symlink_metadata(path) {
                Ok(metadata) => metadata,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(ExecutionError::from(e).into()),
            };
            let foreign = metadata.file_type().is_symlink()
                || metadata.uid() != rustix::process::getuid().as_raw()
                || {
                    let path = fs::canonicalize(path).map_err(ExecutionError::from)?;
                    home.starts_with(&path) || managed(&path)
                };
            if foreign {
                return Err(invalid_data(
                    tool,
                    format!(
                        "PkgDeck won't remove {}: it links somewhere else, isn't yours, or holds your home folder. Nothing was removed.",
                        path.display()
                    ),
                ));
            }
            targets.push(path.clone());
        }
        targets.extend(launchers);
        Ok(targets)
    }
}

/// Deletes a file, a link (not what it points to) or a whole folder.
fn delete(path: &Path) -> Result<(), EngineError> {
    let folder = fs::symlink_metadata(path)
        .map_err(ExecutionError::from)?
        .is_dir();
    if folder {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(|e| ExecutionError::from(e).into())
}

/// Whether a path lies in npm's or Homebrew's own storage.
fn managed(path: &Path) -> bool {
    path.components().any(|p| {
        matches!(
            p.as_os_str().to_str(),
            Some("node_modules" | "Cellar" | "Caskroom")
        )
    })
}

impl NativeStandalone {
    /// Download to private storage, then run an official installer with
    /// `shell`. No network bytes are piped into a shell.
    fn run_installer(
        &self,
        url: &str,
        shell: &str,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        let script = self.fetch(url, cancel)?;
        let temporary = InstallerFile::create(script.as_bytes())?;
        let shell = self
            .host
            .resolve(shell)?
            .ok_or_else(|| ExecutionError::Disabled(format!("{shell} not found")))?;
        let mut arguments = vec![temporary.0.join("install.sh").into_os_string()];
        arguments.extend_from_slice(args);
        Ok(self
            .host
            .standalone_write(&shell, &arguments, env, cancel)?)
    }
    /// The official pinned-version installer.
    fn install_codex(
        &self,
        installation: &Installation,
        candidate: &Version,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        let parent = installation
            .launcher
            .parent()
            .ok_or(EngineError::NotFound)?;
        self.run_installer(
            "https://chatgpt.com/codex/install.sh",
            "sh",
            &["--release".into(), candidate.to_string().into()],
            &[
                ("CODEX_NON_INTERACTIVE", "1".into()),
                ("CODEX_INSTALL_DIR", parent.as_os_str().into()),
            ],
            cancel,
        )
    }
}

impl NativeStandalone {
    fn cua_driver_home(&self, home: &Path) -> Result<PathBuf, EngineError> {
        self.setting_path("CUA_DRIVER_RS_HOME", home.join(".cua-driver"))
    }
    /// A follow-up with its own short limit, so a stuck one can't hold up a
    /// removal or the end of an update for long.
    fn cua_step(
        &self,
        launcher: &Path,
        args: &[&str],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let args: Vec<OsString> = args.iter().map(Into::into).collect();
        self.host.standalone_write_within(
            launcher,
            &args,
            &no_telemetry(),
            Duration::from_secs(150),
            cancel,
        )
    }
    /// The CLI only: `--cli-only` leaves the Cua Spaces app alone, and the
    /// remaining flags keep the installer from asking anything or signing in.
    fn install_cua(
        &self,
        candidate: &Version,
        cancel: &Cancellation,
    ) -> Result<Completion, EngineError> {
        self.run_installer(
            "https://cua.ai/install.sh",
            "sh",
            &[
                "--cli-only".into(),
                "--yes".into(),
                "--no-onboarding".into(),
                "--no-modify-path".into(),
                "--version".into(),
                candidate.to_string().into(),
            ],
            &no_telemetry(),
            cancel,
        )
    }
    /// `cua-driver update --apply` runs this same installer, which stops every
    /// running cua-driver, so that command dies (signal 15) before it can say
    /// how the update went. Run directly, the installer finishes and follows
    /// the saved stable or nightly channel.
    fn install_cua_driver(&self, cancel: &Cancellation) -> Result<Completion, EngineError> {
        self.run_installer(
            "https://cua.ai/driver/install.sh",
            "bash",
            &["--no-modify-path".into()],
            &no_telemetry(),
            cancel,
        )
    }
    /// Its daemon, the app on macOS and its links in other agents take care
    /// that only its uninstaller has.
    fn uninstall_cua_driver(&self, cancel: &Cancellation) -> Result<Completion, EngineError> {
        self.run_installer(
            "https://cua.ai/driver/uninstall.sh",
            "bash",
            &[],
            &no_telemetry(),
            cancel,
        )
    }
    /// Takes Cua out of the agents it connected, whose settings would
    /// otherwise point to a missing program, and stops its daemon. Answers
    /// whether the agents are clean. Neither step can stop the removal, except
    /// a computer others reach through Cua: turning that off is the user's
    /// call, and without the CLI its service stops working.
    fn before_removing_cua(
        &self,
        installation: &Installation,
        home: &Path,
        cancel: &Cancellation,
    ) -> Result<bool, EngineError> {
        let cua_home = self.setting_path("CUA_HOME", home.join(".cua"))?;
        if cua_home.join("host/config.json").exists() {
            return Err(invalid_data(
                StandaloneTool::Cua,
                "this computer is set up for remote access. Run `cua host remove`, then remove Cua again. Nothing was removed.",
            ));
        }
        let launcher = &installation.launcher;
        let disconnected = self.cua_step(launcher, &["connect", "remove", "--yes"], cancel);
        if matches!(disconnected, Err(ExecutionError::Cancelled)) {
            return Err(EngineError::Cancelled);
        }
        let _ = self.cua_step(launcher, &["daemon", "stop"], cancel);
        Ok(disconnected.is_ok_and(|result| result.code == Some(0)))
    }
}

/// Where Cua Driver's binaries live: the app its launcher points into, on
/// macOS, else its releases folder.
fn cua_driver_root(launcher: &Path, app: PathBuf, releases: PathBuf) -> PathBuf {
    if fs::canonicalize(launcher).is_ok_and(|binary| binary.starts_with(&app)) {
        app
    } else {
        releases
    }
}

/// A standalone install is an owned native binary in the upstream's private
/// storage. npm scripts and Homebrew/package-manager symlinks are not adopted.
fn native_binary(
    tool: StandaloneTool,
    launcher: &Path,
    root: &Path,
) -> Result<Option<PathBuf>, EngineError> {
    let binary = match fs::canonicalize(launcher) {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ExecutionError::from(e).into()),
    };
    let root = match fs::canonicalize(root) {
        Ok(path) => path,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(ExecutionError::from(e).into()),
    };
    // Do not follow a private storage root redirected into a manager prefix.
    if !binary.starts_with(&root) || managed(&root) {
        return Ok(None);
    }
    let metadata = fs::metadata(&binary).map_err(ExecutionError::from)?;
    if !metadata.is_file()
        || metadata.uid() != rustix::process::getuid().as_raw()
        || metadata.permissions().mode() & 0o111 == 0
    {
        return Ok(None);
    }
    // Cursor ships a launcher script beside its bundled Node app.
    if tool == StandaloneTool::Cursor {
        let bundled = binary
            .file_name()
            .is_some_and(|name| name == "cursor-agent")
            && binary
                .parent()
                .is_some_and(|dir| dir.join("index.js").is_file());
        return Ok(bundled.then_some(binary));
    }
    let mut header = [0; 4];
    if fs::File::open(&binary)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_err()
    {
        return Ok(None);
    }
    if !matches!(
        header,
        [0x7f, b'E', b'L', b'F']
            | [0xcf, 0xfa, 0xed, 0xfe]
            | [0xfe, 0xed, 0xfa, 0xcf]
            | [0xca, 0xfe, 0xba, 0xbe]
    ) {
        return Ok(None);
    }
    Ok(Some(binary))
}

struct InstallerFile(PathBuf);
impl InstallerFile {
    fn create(bytes: &[u8]) -> Result<Self, EngineError> {
        use std::io::Write;
        use std::os::unix::fs::DirBuilderExt;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "pkgdeck-installer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .map_err(ExecutionError::from)?;
        let owned = Self(path);
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(owned.0.join("install.sh"))
            .map_err(ExecutionError::from)?;
        file.write_all(bytes).map_err(ExecutionError::from)?;
        Ok(owned)
    }
}
impl Drop for InstallerFile {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
#[path = "standalone_tests.rs"]
mod tests;
