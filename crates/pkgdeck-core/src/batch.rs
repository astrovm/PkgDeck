//! One narrowly scoped authorization process for a confirmed native batch.
//! The elevated process derives its own command list from typed operations;
//! the frontend may only request each listed command once and in order.
//! Managers that don't share a lock run side by side, each in its own
//! [`lane`], and in order within it.
use crate::{
    host::{AptAction, Authorization, Host, Runtime},
    package::{Operation, PackageId, Scope},
    process::{self, Cancellation, Completion, ExecutionError, Limits},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    ffi::OsString,
    fs,
    io::{PipeReader, PipeWriter, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use crate::spawn::{Child, Io, Launch};

// 2: the runner forwards each line of a command's output as it runs.
// 3: commands in different lanes run at once; replies name their operation.
const PROTOCOL: u8 = 3;
const SYSTEM_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";
const MAX_MESSAGE: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProtectedCommand {
    pub program: String,
    pub args: Vec<String>,
}
impl ProtectedCommand {
    fn new(program: &str, args: impl IntoIterator<Item = String>) -> Self {
        Self {
            program: format!("/usr/bin/{program}"),
            args: args.into_iter().collect(),
        }
    }
}

fn invalid(reason: &str) -> ExecutionError {
    ExecutionError::Invalid(reason.into())
}
fn identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+@-".contains(&b))
}
fn flatpak_identifier(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn system_id<'a>(id: &'a PackageId, backend: &str) -> Result<&'a str, ExecutionError> {
    if id.backend != backend || id.scope != Scope::System || !identifier(&id.name) {
        return Err(invalid("invalid system package identity"));
    }
    Ok(&id.name)
}
fn apt_target(id: &PackageId) -> Result<String, ExecutionError> {
    let name = system_id(id, "apt")?;
    let target = format!("{name}:{}", id.architecture);
    AptAction::Install(target.clone()).arguments()?;
    Ok(target)
}
fn apt_command(action: AptAction) -> Result<ProtectedCommand, ExecutionError> {
    Ok(ProtectedCommand::new(
        "apt-get",
        action
            .arguments()?
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned()),
    ))
}
fn flatpak_ref(id: &PackageId) -> Result<&str, ExecutionError> {
    if id.backend != "flatpak"
        || !flatpak_identifier(&id.name)
        || !flatpak_identifier(&id.architecture)
        || id.scope != Scope::System
    {
        return Err(invalid("invalid system Flatpak identity"));
    }
    if let Some(reference) = &id.reference {
        let fields: Vec<_> = reference.split('/').collect();
        let valid = match fields.as_slice() {
            [kind, name, arch, branch] => {
                matches!(*kind, "app" | "runtime")
                    && *name == id.name
                    && *arch == id.architecture
                    && flatpak_identifier(branch)
            }
            [name, arch, branch] => {
                *name == id.name && *arch == id.architecture && flatpak_identifier(branch)
            }
            _ => false,
        };
        if !valid {
            return Err(invalid("invalid native Flatpak ref"));
        }
        Ok(reference)
    } else {
        Ok(&id.name)
    }
}

/// Commands are generated only from typed identities and fixed manager verbs.
/// User-scoped commands have no entry in the elevated plan.
pub fn protected_commands(operation: &Operation) -> Result<Vec<ProtectedCommand>, ExecutionError> {
    let command = match operation {
        Operation::Refresh { backend } if backend == "apt" => apt_command(AptAction::Refresh)?,
        // A check refreshes only the user's own copy of the lists, so an
        // update refreshes the system's first, under the same approval.
        Operation::UpgradeAll { backend } if backend == "apt" => {
            return Ok(vec![
                apt_command(AptAction::Refresh)?,
                apt_command(AptAction::UpgradeAll)?,
            ]);
        }
        Operation::Upgrade(id) if id.backend == "apt" => {
            return Ok(vec![
                apt_command(AptAction::Refresh)?,
                apt_command(AptAction::Upgrade(apt_target(id)?))?,
            ]);
        }
        Operation::Install(id) if id.backend == "apt" => {
            apt_command(AptAction::Install(apt_target(id)?))?
        }
        Operation::Remove(id) if id.backend == "apt" => {
            apt_command(AptAction::Remove(apt_target(id)?))?
        }
        Operation::Clean(id) if id.backend == "apt" => match id.key.as_str() {
            "autoremove" => apt_command(AptAction::Autoremove)?,
            "clean" => apt_command(AptAction::Clean)?,
            _ => return Err(invalid("unknown APT cleanup task")),
        },
        Operation::Clean(id) if id.backend == "system-files" => {
            let args = crate::backends::system_file_delete_args(&id.key)
                .ok_or_else(|| invalid("unknown system file cleanup task"))?;
            let program = if id.key == "journal" {
                "journalctl"
            } else {
                "find"
            };
            ProtectedCommand::new(program, args)
        }
        // App data goes to the person's own Trash, as the person.
        Operation::Clean(id) if crate::backends::is_data_key(&id.key) => return Ok(vec![]),
        Operation::Clean(id) if id.backend == "snap" => {
            let revisions = crate::backends::snap_revisions(&id.key)
                .ok_or_else(|| invalid("unknown Snap cleanup task"))?;
            return Ok(revisions
                .into_iter()
                .map(|(name, revision)| {
                    ProtectedCommand::new(
                        "snap",
                        ["remove".into(), name, format!("--revision={revision}")],
                    )
                })
                .collect());
        }
        Operation::UpgradeAll { backend } if backend == "flatpak" => ProtectedCommand::new(
            "flatpak",
            ["--system", "update", "--noninteractive", "--assumeyes"].map(str::to_owned),
        ),
        Operation::Clean(id) if id.backend == "flatpak" && id.key == "unused-system" => {
            ProtectedCommand::new(
                "flatpak",
                [
                    "--system",
                    "uninstall",
                    "--unused",
                    "--noninteractive",
                    "--assumeyes",
                ]
                .map(str::to_owned),
            )
        }
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id)
            if id.backend == "flatpak" && id.scope == Scope::System =>
        {
            let reference = flatpak_ref(id)?;
            let verb = match operation {
                Operation::Install(_) => "install",
                Operation::Remove(_) => "uninstall",
                _ => "update",
            };
            let mut args = vec![
                "--system".into(),
                verb.into(),
                "--noninteractive".into(),
                "--assumeyes".into(),
            ];
            if reference.starts_with("runtime/") {
                args.push("--runtime".into());
            } else if reference.starts_with("app/") || id.reference.is_none() {
                args.push("--app".into());
            }
            if verb == "install" {
                let remote = id.remote.as_deref().unwrap_or("flathub");
                if !flatpak_identifier(remote) {
                    return Err(invalid("invalid Flatpak remote"));
                }
                args.push(remote.into());
            }
            args.push(reference.into());
            ProtectedCommand::new("flatpak", args)
        }
        Operation::UpgradeAll { backend } if backend == "fwupd" => {
            firmware_command("update", None)?
        }
        Operation::Upgrade(id) if id.backend == "fwupd" => {
            firmware_command("update", Some(&id.name))?
        }
        // Refreshes of these managers are reviewed and elevated. Snap has no
        // metadata-only refresh, so its refresh runs as the user (see backends).
        Operation::Refresh { backend }
            if matches!(backend.as_str(), "dnf" | "pacman" | "zypper") =>
        {
            manager_command(backend, "refresh", None)?
        }
        Operation::UpgradeAll { backend }
            if matches!(backend.as_str(), "dnf" | "pacman" | "zypper" | "snap") =>
        {
            manager_command(backend, "all", None)?
        }
        Operation::Install(id) | Operation::Remove(id) | Operation::Upgrade(id)
            if matches!(id.backend.as_str(), "dnf" | "pacman" | "zypper" | "snap") =>
        {
            let name = system_id(id, &id.backend)?;
            if id.backend == "snap" && !crate::backends::snap_name(name) {
                return Err(invalid("invalid snap name"));
            }
            let verb = match operation {
                Operation::Install(_) => "install",
                Operation::Remove(_) => "remove",
                _ => "upgrade",
            };
            manager_command(&id.backend, verb, Some(name))?
        }
        _ => return Ok(vec![]),
    };
    Ok(vec![command])
}

/// What one runner session may do.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BatchMode {
    /// Changes someone reviewed and confirmed for this session.
    #[default]
    Reviewed,
    /// Refreshes and updates of installed packages from system managers
    /// only (see [`upgrade_only_allows`]), for unattended updates under a
    /// saved approval. APT removes
    /// packages only with `removals`, which the person allowed in settings.
    UpgradeOnly { removals: bool },
}
/// The runner argument that selects [`BatchMode::UpgradeOnly`]. A saved
/// approval matches the runner's exact command line, this flag included.
pub const UPGRADE_ONLY: &str = "--upgrade-only";
/// Added after [`UPGRADE_ONLY`] when an update may remove packages.
pub const ALLOW_REMOVALS: &str = "--allow-removals";
/// System managers an upgrade-only runner updates.
pub const UPGRADE_ONLY_BACKENDS: &[&str] = &["apt", "flatpak", "dnf", "pacman", "zypper", "snap"];
/// System managers that update one installed package at a time when a
/// release is still waiting (see [`crate::release_wait::can_wait`]).
/// `flatpak update REF` fails when the package isn't installed, so it never
/// installs one. Snap can wait too, but `snap refresh NAME` ignores a hold
/// set with `snap refresh --hold`, so its other updates wait for someone to
/// start them. The other managers never wait, so they update everything.
const UPGRADE_ONLY_PER_PACKAGE: &[&str] = &["flatpak"];

/// Whether an upgrade-only runner may run `operation`: refreshes and full
/// upgrades of [`UPGRADE_ONLY_BACKENDS`], updates of one installed package
/// of [`UPGRADE_ONLY_PER_PACKAGE`], and anything that runs as the user,
/// which never reaches the runner. A per-package update elsewhere is
/// refused: `pacman -S --needed NAME` would install a missing package, and
/// `snap refresh NAME` would update a held snap.
pub fn upgrade_only_allows(operation: &Operation) -> bool {
    let as_user = || protected_commands(operation).is_ok_and(|commands| commands.is_empty());
    match operation {
        Operation::Refresh { backend } | Operation::UpgradeAll { backend } => {
            UPGRADE_ONLY_BACKENDS.contains(&backend.as_str()) || as_user()
        }
        Operation::Upgrade(id) => {
            (UPGRADE_ONLY_PER_PACKAGE.contains(&id.backend.as_str())
                && protected_commands(operation).is_ok())
                || as_user()
        }
        _ => as_user(),
    }
}

/// Refuse any change the runner would make as root other than the ones
/// [`upgrade_only_allows`]. Changes that run as the user never reach the
/// runner and pass.
pub fn check_mode(mode: BatchMode, operations: &[Operation]) -> Result<(), ExecutionError> {
    if mode == BatchMode::Reviewed || operations.iter().all(upgrade_only_allows) {
        Ok(())
    } else {
        Err(invalid(UPGRADE_ONLY_REFUSAL))
    }
}
/// Why an upgrade-only runner refuses a change.
const UPGRADE_ONLY_REFUSAL: &str =
    "unattended updates only refresh sources and update installed packages";
/// The commands the runner itself runs. In upgrade-only mode without
/// removals APT aborts rather than remove anything (`--no-remove`); the
/// frontend still asks for the reviewed command, and the runner substitutes
/// this one.
fn runner_commands(
    mode: BatchMode,
    operations: &[Operation],
) -> Result<Vec<Vec<ProtectedCommand>>, ExecutionError> {
    check_mode(mode, operations)?;
    let mut commands = batch_commands(operations)?;
    if mode == (BatchMode::UpgradeOnly { removals: false }) {
        for (operation, commands) in operations.iter().zip(&mut commands) {
            if matches!(operation, Operation::UpgradeAll { backend } if backend == "apt") {
                // The upgrade, after the refresh.
                let command = commands
                    .last_mut()
                    .expect("an APT update runs the refresh, then the update");
                let verb = command.args.len() - 1;
                command.args.insert(verb, "--no-remove".into());
            }
        }
    }
    Ok(commands)
}

/// Where the run of changes from `index` that one native transaction
/// makes together ends: APT installs, removals or updates, and pacman
/// updates, one verb at a time. Updating pacman packages one by one is a
/// partial upgrade, which fails when packages move in lockstep, like
/// systemd and systemd-libs.
pub fn group_end(operations: &[Operation], index: usize) -> usize {
    let first = &operations[index];
    let mut end = index + 1;
    if joining(first).is_some() {
        for next in &operations[end..] {
            if joining(next).is_none()
                || next.backend() != first.backend()
                || std::mem::discriminant(next) != std::mem::discriminant(first)
            {
                break;
            }
            end += 1;
        }
    }
    end
}

/// The transactions in a batch. Every transaction must consume at least
/// one operation before the next can start.
pub(crate) fn groups(
    operations: &[Operation],
) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == operations.len() {
            return None;
        }
        let end = group_end(operations, start);
        assert!(
            start < end && end <= operations.len(),
            "batch group is out of bounds or does not advance"
        );
        let group = start..end;
        start = end;
        Some(group)
    })
}

/// The package a change that can join a transaction is for.
fn joining(operation: &Operation) -> Option<&PackageId> {
    match operation {
        Operation::Install(id) | Operation::Remove(id) if id.backend == "apt" => Some(id),
        Operation::Upgrade(id) if matches!(id.backend.as_str(), "apt" | "pacman") => Some(id),
        _ => None,
    }
}

/// An update of a Homebrew cask. They need joining for a password's sake, not
/// for a transaction: sudo remembers a password per parent process when there's
/// no terminal, and every `brew` also forgets it as it starts, so only steps
/// of the same `brew` share it.
fn cask_update(operation: &Operation) -> bool {
    matches!(operation, Operation::Upgrade(id) if id.backend == "homebrew-cask")
}

/// The positions of `operations` with every cask update next to the first
/// one, and everything else in its place.
pub fn cask_updates_together(operations: &[Operation]) -> Vec<usize> {
    let is_cask = |index: &usize| cask_update(&operations[*index]);
    let first = (0..operations.len()).find(is_cask);
    let before = |index: &usize| first.is_none_or(|first| *index < first);
    let mut order: Vec<usize> = (0..operations.len()).filter(before).collect();
    order.extend((0..operations.len()).filter(is_cask));
    order.extend((0..operations.len()).filter(|index| !before(index) && !is_cask(index)));
    order
}

/// `lanes` with cask updates next to each other as one run.
pub fn join_cask_updates(
    operations: &[Operation],
    lanes: Vec<Vec<std::ops::Range<usize>>>,
) -> Vec<Vec<std::ops::Range<usize>>> {
    lanes
        .into_iter()
        .map(|runs| {
            let mut joined: Vec<std::ops::Range<usize>> = vec![];
            for run in runs {
                match joined.last_mut() {
                    Some(last)
                        if last.end == run.start
                            && cask_update(&operations[last.start])
                            && cask_update(&operations[run.start]) =>
                    {
                        last.end = run.end;
                    }
                    _ => joined.push(run),
                }
            }
            joined
        })
        .collect()
}

/// The commands for a run [`group_end`] found, all for its first change.
fn group_commands(group: &[Operation]) -> Result<Vec<ProtectedCommand>, ExecutionError> {
    let ids = group.iter().filter_map(joining);
    if group[0].backend() == "pacman" {
        let mut command = manager_command("pacman", "upgrade", None)?;
        for id in ids {
            command.args.push(system_id(id, "pacman")?.into());
        }
        return Ok(vec![command]);
    }
    let action = match group[0] {
        Operation::Install(_) => AptAction::Install,
        Operation::Remove(_) => AptAction::Remove,
        _ => AptAction::Upgrade,
    };
    let actions = ids
        .map(|id| apt_target(id).map(action))
        .collect::<Result<Vec<_>, _>>()?;
    let args = AptAction::group_arguments(&actions)?
        .into_iter()
        .map(|arg| arg.to_string_lossy().into_owned());
    let command = ProtectedCommand::new("apt-get", args);
    // Updates refresh the lists first, as one does on its own.
    Ok(if matches!(group[0], Operation::Upgrade(_)) {
        vec![apt_command(AptAction::Refresh)?, command]
    } else {
        vec![command]
    })
}

pub fn batch_commands(
    operations: &[Operation],
) -> Result<Vec<Vec<ProtectedCommand>>, ExecutionError> {
    let mut commands = operations
        .iter()
        .map(protected_commands)
        .collect::<Result<Vec<_>, _>>()?;
    for group in groups(operations) {
        let (index, end) = (group.start, group.end);
        if end - index > 1 {
            commands[index] = group_commands(&operations[group])?;
            for entry in &mut commands[index + 1..end] {
                entry.clear();
            }
        }
    }
    Ok(commands)
}

fn firmware_command(verb: &str, id: Option<&str>) -> Result<ProtectedCommand, ExecutionError> {
    let mut args = vec![
        "--assume-yes".into(),
        "--no-reboot-check".into(),
        "--no-unreported-check".into(),
        verb.into(),
    ];
    if let Some(id) = id {
        if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("invalid firmware device ID"));
        }
        args.push(id.into());
    }
    Ok(ProtectedCommand::new("fwupdmgr", args))
}
/// `verb` is `refresh`, `install`, `remove`, `upgrade` or `all`.
fn manager_command(
    backend: &str,
    verb: &str,
    name: Option<&str>,
) -> Result<ProtectedCommand, ExecutionError> {
    let fixed: &[&str] = match (backend, verb) {
        ("dnf", "refresh") => &["-y", "makecache"],
        ("dnf", "install") => &["-y", "install", "--"],
        ("dnf", "remove") => &["-y", "remove", "--"],
        ("dnf", "upgrade") => &["-y", "--refresh", "upgrade", "--"],
        ("dnf", "all") => &["-y", "--refresh", "upgrade"],
        ("pacman", "refresh") => &["-Sy", "--noconfirm"],
        ("pacman", "install") => &["-S", "--noconfirm", "--needed", "--"],
        ("pacman", "upgrade") => &["-Sy", "--noconfirm", "--needed", "--"],
        ("pacman", "remove") => &["-Rns", "--noconfirm", "--"],
        ("pacman", "all") => &["-Syu", "--noconfirm"],
        ("zypper", "refresh") => &["--non-interactive", "refresh"],
        ("zypper", "install") => &[
            "--non-interactive",
            "install",
            "--auto-agree-with-licenses",
            "--",
        ],
        ("zypper", "remove") => &["--non-interactive", "remove", "--"],
        ("zypper", "upgrade") => &["--non-interactive", "update", "--"],
        ("zypper", "all") => &["--non-interactive", "update"],
        ("snap", "upgrade" | "all") => &["refresh"],
        ("snap", "install") => &["install"],
        ("snap", "remove") => &["remove"],
        _ => return Err(invalid("unsupported system manager")),
    };
    let mut args = fixed
        .iter()
        .map(|arg| (*arg).to_owned())
        .collect::<Vec<_>>();
    if let Some(name) = name {
        args.push(name.into());
    }
    Ok(ProtectedCommand::new(backend, args))
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    Start {
        protocol: u8,
        operations: Vec<Operation>,
    },
    Run {
        operation: usize,
        command: usize,
    },
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Response {
    Ready {
        protocol: u8,
    },
    /// A line the running command printed, sent before it completes.
    Output {
        operation: usize,
        line: String,
    },
    Completed {
        operation: usize,
        completion: WireCompletion,
    },
    /// The request for `operation` was refused, or its command couldn't
    /// run. The runner takes no more requests after this.
    Rejected {
        operation: usize,
        reason: String,
    },
}
/// A reply for one operation, as the step waiting for it gets it.
enum Reply {
    Output(String),
    Completed(WireCompletion),
    Rejected(String),
}
impl Response {
    /// The operation a reply is for, and the reply; `None` for Ready.
    fn reply(self) -> Option<(usize, Reply)> {
        match self {
            Self::Ready { .. } => None,
            Self::Output { operation, line } => Some((operation, Reply::Output(line))),
            Self::Completed {
                operation,
                completion,
            } => Some((operation, Reply::Completed(completion))),
            Self::Rejected { operation, reason } => Some((operation, Reply::Rejected(reason))),
        }
    }
}

/// Which package managers can't run at the same time: those that share a
/// lock share a lane, and a lane runs one change at a time, in order.
/// Managers this doesn't name share one lane, as every change did before.
pub fn lane(operation: &Operation) -> &'static str {
    match operation.backend() {
        "apt" => "apt",
        "flatpak" => "flatpak",
        "snap" => "snap",
        // AUR helpers build, then install through pacman.
        "pacman" | "aur" => "pacman",
        "dnf" => "dnf",
        "zypper" => "zypper",
        "apk" => "apk",
        "xbps" => "xbps",
        // One Homebrew lock covers formulae and casks.
        "homebrew" | "homebrew-cask" => "homebrew",
        "nix" => "nix",
        _ => "",
    }
}

/// The runs [`group_end`] finds in `operations`, as `start..end` ranges,
/// split by [`lane`] in the order each lane first appears.
pub fn lanes(operations: &[Operation]) -> Vec<Vec<std::ops::Range<usize>>> {
    let mut lanes: Vec<(&str, Vec<std::ops::Range<usize>>)> = vec![];
    for run in groups(operations) {
        let key = lane(&operations[run.start]);
        match lanes.iter_mut().find(|(lane, _)| *lane == key) {
            Some((_, runs)) => runs.push(run),
            None => lanes.push((key, vec![run])),
        }
    }
    lanes.into_iter().map(|(_, runs)| runs).collect()
}
#[derive(Serialize, Deserialize)]
struct WireCompletion {
    code: Option<i32>,
    signal: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
    cancellation_deferred: bool,
}
impl From<Completion> for WireCompletion {
    fn from(value: Completion) -> Self {
        Self {
            code: value.code,
            signal: value.signal,
            stdout: value.stdout,
            stderr: value.stderr,
            truncated: value.truncated,
            cancellation_deferred: value.cancellation_deferred,
        }
    }
}
impl From<WireCompletion> for Completion {
    fn from(value: WireCompletion) -> Self {
        Self {
            code: value.code,
            signal: value.signal,
            stdout: value.stdout,
            stderr: value.stderr,
            truncated: value.truncated,
            cancellation_deferred: value.cancellation_deferred,
        }
    }
}

fn send<T: Serialize>(pipe: &mut impl Write, value: &T) -> Result<(), ExecutionError> {
    let mut bytes = serde_json::to_vec(value).map_err(|e| ExecutionError::Io(e.to_string()))?;
    if bytes.len() > MAX_MESSAGE {
        return Err(invalid("authorization message too large"));
    }
    bytes.push(b'\n');
    pipe.write_all(&bytes)?;
    pipe.flush()?;
    Ok(())
}
fn line(pipe: &mut impl Read) -> Result<Vec<u8>, ExecutionError> {
    let mut line = Vec::new();
    let mut byte = [0];
    loop {
        match pipe.read(&mut byte)? {
            0 => {
                return Err(ExecutionError::Io(
                    "authorization runner closed unexpectedly".into(),
                ))
            }
            _ if byte[0] == b'\n' => return Ok(line),
            _ => {
                line.push(byte[0]);
                if line.len() > MAX_MESSAGE {
                    return Err(invalid("authorization message too large"));
                }
            }
        }
    }
}

pub struct ScopeGuard;
/// The runner's replies, handed to the step waiting for each operation.
#[derive(Default)]
struct Replies {
    waiting: std::collections::BTreeMap<usize, std::sync::mpsc::Sender<Reply>>,
    /// The runner stopped answering; nothing more will come.
    closed: bool,
}
type SharedReplies = std::sync::Arc<std::sync::Mutex<Replies>>;
struct Session {
    child: std::sync::Mutex<Child>,
    input: std::sync::Mutex<Option<PipeWriter>>,
    replies: SharedReplies,
    reader: std::sync::Mutex<Option<std::thread::JoinHandle<()>>>,
    commands: Vec<Vec<ProtectedCommand>>,
    next: std::sync::Mutex<Vec<usize>>,
}
thread_local! {
    static SESSION: RefCell<Option<std::sync::Arc<Session>>> = const { RefCell::new(None) };
    /// The operation this thread is running, see [`set_operation`].
    static CURRENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests run this program as the helper, with no password prompt.
    #[cfg(test)]
    static DIRECT_RUNNER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub(crate) fn set_direct_runner(path: Option<PathBuf>) {
    DIRECT_RUNNER.with(|cell| *cell.borrow_mut() = path);
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SESSION.with(|cell| {
            cell.borrow_mut().take();
        });
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        // The elevated runner may not accept signals from the frontend.
        // EOF must let it leave its request loop before we wait for it.
        // A step that panicked while holding one changes nothing here.
        use std::sync::PoisonError;
        self.input
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        // Also close a runner that sent a malformed Ready frame. A batch
        // error must never leave an elevated child waiting for more input.
        // Native children are kept until reaped. For a portal child,
        // kill collects any recorded exit before sending a signal.
        let child = self.child.get_mut().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
        // Its output closed with it.
        if let Some(reader) = self
            .reader
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            let _ = reader.join();
        }
    }
}
/// Reads the runner's replies until it closes, handing each to the step
/// waiting for its operation.
fn read_replies(mut output: PipeReader, replies: SharedReplies) {
    let mut unexpected = false;
    while let Ok(bytes) = line(&mut output) {
        let Some((operation, reply)) = serde_json::from_slice::<Response>(&bytes)
            .ok()
            .and_then(Response::reply)
        else {
            unexpected = true;
            break;
        };
        let replies = replies.lock().expect("runner replies");
        if let Some(waiting) = replies.waiting.get(&operation) {
            let _ = waiting.send(reply);
        }
    }
    let mut replies = replies.lock().expect("runner replies");
    replies.closed = true;
    // Dropping every sender wakes whoever still waits.
    for waiting in std::mem::take(&mut replies.waiting).into_values() {
        if unexpected {
            let _ = waiting.send(Reply::Rejected("unexpected authorization response".into()));
        }
    }
}
impl Session {
    /// Run the next approved command of change `index`, which must be the
    /// one asked for, through the helper, and wait for it. A command that ran answers with its completion, so any error
    /// here is the helper's: the change didn't fail on its own.
    fn run(
        &self,
        index: usize,
        actual: &ProtectedCommand,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.exchange(index, actual, cancel).map_err(helper_failed)
    }
    fn exchange(
        &self,
        index: usize,
        actual: &ProtectedCommand,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let next = self.next.lock().expect("runner state").get(index).copied();
        let expected = next.and_then(|next| self.commands.get(index)?.get(next));
        let (Some(next), Some(expected)) = (next, expected) else {
            return Err(invalid("protected command outside approved batch"));
        };
        if expected != actual {
            return Err(invalid("protected command differs from approved batch"));
        }
        if cancel.requested() {
            return Err(ExecutionError::Cancelled);
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        {
            let mut replies = self.replies.lock().expect("runner replies");
            if replies.closed {
                return Err(closed());
            }
            if replies.waiting.contains_key(&index) {
                return Err(invalid("protected command already running"));
            }
            replies.waiting.insert(index, sender);
        }
        let result = (|| {
            send(
                self.input
                    .lock()
                    .expect("runner input")
                    .as_mut()
                    .ok_or_else(closed)?,
                &Request::Run {
                    operation: index,
                    command: next,
                },
            )?;
            loop {
                match receiver.recv().map_err(|_| closed())? {
                    Reply::Output(line) => cancel.observe(&line),
                    Reply::Completed(completion) => {
                        self.next.lock().expect("runner state")[index] += 1;
                        let mut result: Completion = completion.into();
                        result.cancellation_deferred = cancel.requested();
                        return Ok(result);
                    }
                    Reply::Rejected(reason) => return Err(invalid(&reason)),
                }
            }
        })();
        self.replies
            .lock()
            .expect("runner replies")
            .waiting
            .remove(&index);
        result
    }
}
fn closed() -> ExecutionError {
    ExecutionError::Io("authorization runner closed unexpectedly".into())
}
/// The batch's session, for other threads to run their part of it in.
#[derive(Clone)]
pub struct SharedSession(std::sync::Arc<Session>);
/// While held, this thread runs its commands through the shared session.
pub struct Entered;
impl Drop for Entered {
    fn drop(&mut self) {
        SESSION.with(|cell| {
            cell.borrow_mut().take();
        });
    }
}
/// The session this thread runs in, if any.
pub fn share() -> Option<SharedSession> {
    SESSION.with(|cell| cell.borrow().clone().map(SharedSession))
}
impl SharedSession {
    pub fn enter(&self) -> Entered {
        SESSION.with(|cell| *cell.borrow_mut() = Some(std::sync::Arc::clone(&self.0)));
        Entered
    }
}
fn flatpak_app_path(info: &str) -> Option<PathBuf> {
    let mut in_instance = false;
    let mut app_path = None;
    for line in info.lines() {
        if line.starts_with('[') {
            in_instance = line == "[Instance]";
        } else if in_instance {
            if let Some(path) = line.strip_prefix("app-path=") {
                if app_path.replace(path).is_some() {
                    return None;
                }
            }
        }
    }
    let path = PathBuf::from(app_path?);
    if !path.is_absolute()
        || path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        || path.file_name()? != "files"
    {
        return None;
    }
    Some(path)
}
fn bundled_runner_path(runtime: Runtime, executable: &Path, flatpak_info: &str) -> Option<PathBuf> {
    let package = if runtime == Runtime::Flatpak {
        flatpak_app_path(flatpak_info)?
    } else {
        executable.parent()?.parent()?.to_path_buf()
    };
    Some(package.join("libexec/pkgdeck-host-runner"))
}
fn find_runner(runtime: Runtime, executable: &Path, flatpak_info: &str) -> Option<PathBuf> {
    let bundled = bundled_runner_path(runtime, executable, flatpak_info)?;
    let executable_file = |path: &Path| {
        path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
    };
    if executable_file(&bundled) {
        return Some(bundled);
    }
    if runtime == Runtime::Native {
        return [
            executable.with_file_name("pkgdeck-host-runner"),
            PathBuf::from("/usr/libexec/pkgdeck-host-runner"),
        ]
        .into_iter()
        .find(|path| executable_file(path));
    }
    None
}
pub(crate) fn runner_path(host: &Host) -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = DIRECT_RUNNER.with(|cell| cell.borrow().clone()) {
        return Some(path);
    }
    let info = if host.runtime == Runtime::Flatpak {
        fs::read_to_string("/.flatpak-info").ok()?
    } else {
        String::new()
    };
    let executable = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    find_runner(host.runtime, &executable, &info)
}
fn appimage_launcher(path: &Path) -> Option<PathBuf> {
    let path = fs::canonicalize(path).ok()?;
    (path.is_file() && rustix::fs::access(&path, rustix::fs::Access::EXEC_OK).is_ok())
        .then_some(path)
}
pub fn begin(
    host: &Host,
    authorization: Authorization,
    mode: BatchMode,
    operations: &[Operation],
    cancel: &Cancellation,
) -> Result<Option<ScopeGuard>, ExecutionError> {
    // Whatever stops the helper before it runs anything is the helper's
    // failure, not a change's.
    prepare(host, authorization, mode, operations, cancel).map_err(helper_failed)
}
fn prepare(
    host: &Host,
    authorization: Authorization,
    mode: BatchMode,
    operations: &[Operation],
    cancel: &Cancellation,
) -> Result<Option<ScopeGuard>, ExecutionError> {
    if SESSION.with(|cell| cell.borrow().is_some()) {
        return Err(invalid("nested authorization batch"));
    }
    if cancel.requested() {
        return Err(ExecutionError::Cancelled);
    }
    check_mode(mode, operations)?;
    let commands = batch_commands(operations)?;
    if !commands.iter().any(|entry| !entry.is_empty()) {
        return Ok(None);
    }
    let appimage = if host.runtime == Runtime::AppImage {
        std::env::var_os("APPIMAGE").and_then(|path| appimage_launcher(Path::new(&path)))
    } else {
        None
    };
    start_runner(
        host,
        authorization,
        mode,
        choose_runner(host, mode, appimage),
        operations,
        commands,
        cancel,
    )
}
/// The runner to start: the AppImage's launcher, else the packaged runner,
/// else this debug build itself. `true` marks a program that runs it with
/// `--batch-runner`.
fn choose_runner(
    host: &Host,
    mode: BatchMode,
    appimage: Option<PathBuf>,
) -> Option<(PathBuf, bool)> {
    appimage
        .map(|path| (path, true))
        .or_else(|| runner_path(host).map(|path| (path, false)))
        .or_else(|| self_runner(host, mode))
}
/// A debug build run from its build folder has no packaged runner, which
/// would ask for the password once per source. It starts itself as the
/// runner (`--batch-runner`) instead. Release builds never do.
#[cfg(debug_assertions)]
fn self_runner(host: &Host, mode: BatchMode) -> Option<(PathBuf, bool)> {
    let executable = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
    self_runner_for(mode, host.runtime, executable)
}
#[cfg(not(debug_assertions))]
fn self_runner(_: &Host, _: BatchMode) -> Option<(PathBuf, bool)> {
    None
}
#[cfg(debug_assertions)]
fn self_runner_for(
    mode: BatchMode,
    runtime: Runtime,
    executable: PathBuf,
) -> Option<(PathBuf, bool)> {
    // Only the window knows `--batch-runner`, not a test binary or `pkd`.
    (mode == BatchMode::Reviewed
        && runtime == Runtime::Native
        && executable.file_name()? == "pkgdeck")
        .then_some((executable, true))
}
/// Start the session through `runner`, the one [`begin`] found, if any.
fn start_runner(
    host: &Host,
    authorization: Authorization,
    mode: BatchMode,
    runner: Option<(PathBuf, bool)>,
    operations: &[Operation],
    commands: Vec<Vec<ProtectedCommand>>,
    cancel: &Cancellation,
) -> Result<Option<ScopeGuard>, ExecutionError> {
    match runner_command(host, authorization, mode, runner)? {
        Some(command) => begin_session(command, operations, commands, cancel),
        // Without a runner each command would ask for a password on its
        // own; nobody is there to answer during an unattended update.
        None if mode != BatchMode::Reviewed => Err(ExecutionError::Disabled(
            "unattended updates need PkgDeck's system helper".into(),
        )),
        None => Ok(None),
    }
}
/// The authorization prompt that starts `runner`: a packaged host runner,
/// or (with `true`) a program that runs it with `--batch-runner`, such as
/// an AppImage launcher or a debug `pkgdeck`.
fn runner_command(
    host: &Host,
    authorization: Authorization,
    mode: BatchMode,
    runner: Option<(PathBuf, bool)>,
) -> Result<Option<Launch>, ExecutionError> {
    let Some((path, appimage)) = runner else {
        return Ok(None);
    };
    #[cfg(test)]
    if DIRECT_RUNNER.with(|cell| cell.borrow().is_some()) {
        let mut command = host.command(&path, &[])?;
        command.stderr(Io::Null).process_group();
        return Ok(Some(command));
    }
    let (program, mut args) = authorization.prefix(&path);
    if appimage {
        args.push("--batch-runner".into());
    }
    if let BatchMode::UpgradeOnly { removals } = mode {
        args.push(UPGRADE_ONLY.into());
        if removals {
            args.push(ALLOW_REMOVALS.into());
        }
    }
    let mut command = host.command(Path::new(program), &args)?;
    command.stderr(Io::Null).process_group();
    Ok(Some(command))
}
/// How long the user has to answer the authorization prompt.
const AUTHORIZATION_TIMEOUT: Duration = Duration::from_secs(120);
#[cfg(test)]
const FIXTURE_AUTHORIZATION_TIMEOUT: Duration = Duration::from_secs(10);
fn begin_session(
    command: impl Into<Launch>,
    operations: &[Operation],
    commands: Vec<Vec<ProtectedCommand>>,
    cancel: &Cancellation,
) -> Result<Option<ScopeGuard>, ExecutionError> {
    let timeout = AUTHORIZATION_TIMEOUT;
    #[cfg(test)]
    let timeout = DIRECT_RUNNER.with(|fake| {
        if fake.borrow().is_some() {
            // Only the test runner is active here. No person has to answer.
            FIXTURE_AUTHORIZATION_TIMEOUT
        } else {
            timeout
        }
    });
    begin_session_within(command.into(), operations, commands, cancel, timeout)
}
fn begin_session_within(
    command: Launch,
    operations: &[Operation],
    commands: Vec<Vec<ProtectedCommand>>,
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Option<ScopeGuard>, ExecutionError> {
    start_session(command, operations, commands, cancel, timeout).map_err(helper_failed)
}
/// An I/O or protocol error between PkgDeck and its system helper is the
/// helper's, not the change's. Answers such as a refused password pass.
fn helper_failed(error: ExecutionError) -> ExecutionError {
    match error {
        ExecutionError::Io(reason) | ExecutionError::Invalid(reason) => {
            ExecutionError::Helper(reason)
        }
        error => error,
    }
}
fn start_session(
    mut command: Launch,
    operations: &[Operation],
    commands: Vec<Vec<ProtectedCommand>>,
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Option<ScopeGuard>, ExecutionError> {
    if SESSION.with(|cell| cell.borrow().is_some()) {
        return Err(invalid("nested authorization batch"));
    }
    command.stdin(Io::Piped).stdout(Io::Piped).stderr(Io::Null);
    let mut child = command
        .spawn()
        .map_err(|e| ExecutionError::Io(e.to_string()))?;
    let mut input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    if let Err(error) = send(
        &mut input,
        &Request::Start {
            protocol: PROTOCOL,
            operations: operations.to_vec(),
        },
    ) {
        return Err(authorization_start_error(child, error));
    }
    let mut output = output;
    let session = Session {
        child: std::sync::Mutex::new(child),
        input: std::sync::Mutex::new(Some(input)),
        replies: SharedReplies::default(),
        reader: std::sync::Mutex::new(None),
        next: std::sync::Mutex::new(vec![0; commands.len()]),
        commands,
    };
    let start = Instant::now();
    crate::process::set_nonblocking(&output, true)?;
    #[cfg(test)]
    crate::process::check_nonblocking(&output)?;
    let ready = read_ready(&mut output, wait_readable, || {
        check_authorization(cancel, || start.elapsed(), timeout)?;
        if let Some(status) = session.child.lock().expect("runner").try_wait()? {
            return Err(match status.code() {
                Some(126) => ExecutionError::AuthorizationCancelled,
                _ => ExecutionError::AuthorizationDenied,
            });
        }
        Ok(())
    })?;
    crate::process::set_nonblocking(&output, false)?;
    if !matches!(ready, Response::Ready { protocol: PROTOCOL }) {
        return Err(ExecutionError::AuthorizationDenied);
    }
    let replies = std::sync::Arc::clone(&session.replies);
    *session.reader.lock().expect("runner reader") =
        Some(std::thread::spawn(move || read_replies(output, replies)));
    SESSION.with(|cell| {
        *cell.borrow_mut() = Some(std::sync::Arc::new(session));
        Ok(Some(ScopeGuard))
    })
}

fn check_authorization(
    cancel: &Cancellation,
    elapsed: impl FnOnce() -> Duration,
    timeout: Duration,
) -> Result<(), ExecutionError> {
    if cancel.requested() {
        return Err(ExecutionError::AuthorizationCancelled);
    }
    if elapsed() > timeout {
        return Err(ExecutionError::AuthorizationDenied);
    }
    Ok(())
}

/// Read the helper's first reply while still accepting cancellation. Only
/// a nonblocking read with no bytes yet may wait for another read.
fn read_ready<R: Read>(
    output: &mut R,
    mut readable: impl FnMut(&R) -> std::io::Result<()>,
    mut pending: impl FnMut() -> Result<(), ExecutionError>,
) -> Result<Response, ExecutionError> {
    let mut frame = Vec::new();
    loop {
        pending()?;
        // The ready frame is short and written before any native command.
        // stdout is nonblocking so cancellation can dismiss a pending prompt.
        let mut chunk = [0; 8192];
        let count = match output.read(&mut chunk) {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                readable(output)?;
                continue;
            }
            result => result?,
        };
        if count == 0 {
            return Err(ExecutionError::AuthorizationDenied);
        }
        let previous = frame.len();
        let incoming = &chunk[..count];
        frame.extend_from_slice(incoming);
        if frame.len() > MAX_MESSAGE {
            return Err(invalid("authorization message too large"));
        }
        // A newline in an earlier chunk would already have ended the frame.
        if let Some(end) = incoming.iter().position(|byte| *byte == b'\n') {
            return serde_json::from_slice::<Response>(&frame[..previous + end])
                .map_err(|e| ExecutionError::Io(e.to_string()));
        }
    }
}

/// Wake as soon as a partial ready frame has more bytes, while bounding
/// the wait so cancellation and child exit stay responsive.
fn wait_readable(output: &impl std::os::fd::AsFd) -> std::io::Result<()> {
    let mut fds = [rustix::event::PollFd::new(
        output,
        rustix::event::PollFlags::IN,
    )];
    let timeout = rustix::event::Timespec {
        tv_sec: 0,
        tv_nsec: 20_000_000,
    };
    Ok(unless_interrupted(rustix::event::poll(
        &mut fds,
        Some(&timeout),
    ))?)
}

/// A wait cut short by a signal is not an error; the caller waits again.
fn unless_interrupted(result: rustix::io::Result<usize>) -> rustix::io::Result<()> {
    match result {
        Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
        Err(error) => Err(error),
    }
}

fn authorization_start_error(mut child: Child, error: ExecutionError) -> ExecutionError {
    // A helper can close stdin before its dismissal is observed. Treat that
    // startup race as an authorization result, not an I/O failure.
    let exit = child
        .try_wait()
        .ok()
        .flatten()
        .and_then(|status| status.code());
    let _ = child.kill();
    let _ = child.wait();
    match error {
        ExecutionError::Io(_) if exit == Some(126) => ExecutionError::AuthorizationCancelled,
        ExecutionError::Io(_) => ExecutionError::AuthorizationDenied,
        other => other,
    }
}

/// The operation this thread's next protected commands belong to.
pub fn set_operation(index: usize) {
    CURRENT.with(|current| current.set(index));
}
pub fn run_in_scope(
    executable: &Path,
    args: &[OsString],
    cancel: &Cancellation,
) -> Option<Result<Completion, ExecutionError>> {
    let session = SESSION.with(|cell| cell.borrow().clone())?;
    let actual = ProtectedCommand {
        program: executable.to_string_lossy().into_owned(),
        args: args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
    };
    Some(session.run(CURRENT.with(std::cell::Cell::get), &actual, cancel))
}

/// Entry point for the elevated binary. No executable path or argument list
/// is read from the frontend after its typed plan has been validated.
pub fn serve(mode: BatchMode) -> Result<(), ExecutionError> {
    serve_as(
        rustix::process::geteuid().is_root(),
        mode,
        &mut std::io::stdin().lock(),
        &mut std::io::stdout(),
    )
}
fn serve_as(
    root: bool,
    mode: BatchMode,
    input: &mut impl Read,
    output: &mut (impl Write + Send),
) -> Result<(), ExecutionError> {
    if !root {
        return Err(invalid("host runner requires root"));
    }
    serve_protocol(mode, input, output, run_protected)
}
/// Run one approved command with a fixed system environment, handing each
/// line it prints to `on_line`.
fn run_protected(
    expected: &ProtectedCommand,
    on_line: &mut dyn FnMut(&str),
) -> Result<Completion, ExecutionError> {
    let mut native = Command::new(&expected.program);
    native
        .args(&expected.args)
        .env_clear()
        .env("PATH", SYSTEM_PATH)
        .env("LC_ALL", "C")
        .current_dir("/");
    process::run_observed(
        native,
        Limits::default(),
        &Cancellation::default(),
        true,
        on_line,
    )
}
/// Runs one approved command, handing each line it prints to the second
/// argument. Commands in different lanes run at once.
trait RunProtected:
    Fn(&ProtectedCommand, &mut dyn FnMut(&str)) -> Result<Completion, ExecutionError> + Sync
{
}
impl<
        F: Fn(&ProtectedCommand, &mut dyn FnMut(&str)) -> Result<Completion, ExecutionError> + Sync,
    > RunProtected for F
{
}
/// What the runner has let start, so each command runs once, in order in
/// its lane, and one at a time there.
struct Approved {
    next: Vec<usize>,
    /// The last operation each lane started, while it's running.
    lanes: std::collections::BTreeMap<&'static str, (usize, bool)>,
    /// Why a command couldn't run; no more start after one.
    failed: Option<ExecutionError>,
}
impl Approved {
    fn start(
        &mut self,
        commands: &[Vec<ProtectedCommand>],
        key: &'static str,
        operation: usize,
        command: usize,
    ) -> bool {
        let lane = self.lanes.get(key).copied();
        let ok = self.failed.is_none()
            && operation < commands.len()
            && command == self.next[operation]
            && command < commands[operation].len()
            && lane.is_none_or(|(last, running)| !running && last <= operation);
        if ok {
            self.next[operation] += 1;
            self.lanes.insert(key, (operation, true));
        }
        ok
    }
}
fn serve_protocol(
    mode: BatchMode,
    mut input: &mut impl Read,
    output: &mut (impl Write + Send),
    run: impl RunProtected,
) -> Result<(), ExecutionError> {
    let start: Request =
        serde_json::from_slice(&line(&mut input)?).map_err(|e| invalid(&e.to_string()))?;
    let operations = match start {
        Request::Start {
            protocol: PROTOCOL,
            operations,
        } if !operations.is_empty() && operations.len() <= 1024 => operations,
        _ => return Err(invalid("invalid authorization protocol or plan")),
    };
    let commands = runner_commands(mode, &operations)?;
    if !commands.iter().any(|entry| !entry.is_empty()) {
        return Err(invalid("empty protected plan"));
    }
    send(output, &Response::Ready { protocol: PROTOCOL })?;
    let output = std::sync::Mutex::new(output);
    let reply = |response: &Response| send(&mut **output.lock().expect("runner output"), response);
    let state = std::sync::Mutex::new(Approved {
        next: vec![0; commands.len()],
        lanes: Default::default(),
        failed: None,
    });
    let (operations, commands, run, reply, approved) =
        (&operations, &commands, &run, &reply, &state);
    std::thread::scope(|scope| {
        while let Ok(bytes) = line(&mut input) {
            let request: Request =
                serde_json::from_slice(&bytes).map_err(|e| invalid(&e.to_string()))?;
            let Request::Run { operation, command } = request else {
                return Err(invalid("runner already initialized"));
            };
            let key = operations.get(operation).map_or("", lane);
            if !approved
                .lock()
                .expect("runner state")
                .start(commands, key, operation, command)
            {
                reply(&Response::Rejected {
                    operation,
                    reason: "command outside approved batch".into(),
                })?;
                return Err(invalid("command outside approved batch"));
            }
            scope.spawn(move || {
                let expected = &commands[operation][command];
                let completion = run(expected, &mut |line| {
                    // The frontend follows progress from these; a lost line
                    // is not worth failing the command over.
                    let _ = reply(&Response::Output {
                        operation,
                        line: line.to_owned(),
                    });
                });
                let mut state = approved.lock().expect("runner state");
                state.lanes.insert(key, (operation, false));
                let sent = match completion {
                    Ok(completion) => reply(&Response::Completed {
                        operation,
                        completion: completion.into(),
                    }),
                    Err(error) => {
                        let sent = reply(&Response::Rejected {
                            operation,
                            reason: error.to_string(),
                        });
                        state.failed.get_or_insert(error);
                        sent
                    }
                };
                if let Err(error) = sent {
                    state.failed.get_or_insert(error);
                }
            });
        }
        Ok(())
    })?;
    match state.into_inner().expect("runner state").failed {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// The fake never waits for a person. If a bad frame prevents the
    /// exchange from finishing, close just this test's owned helper.
    struct FixtureSession {
        _scope: ScopeGuard,
        finished: std::sync::mpsc::Sender<()>,
        watchdog: Option<std::thread::JoinHandle<()>>,
    }

    impl FixtureSession {
        fn watch(scope: ScopeGuard, timeout: Duration) -> Self {
            let session = share().expect("the fixture owns its helper").0;
            let (finished, done) = std::sync::mpsc::channel();
            let watchdog = std::thread::spawn(move || {
                if done.recv_timeout(timeout).is_err() {
                    session.input.lock().expect("fixture input").take();
                    let _ = session.child.lock().expect("fixture child").kill();
                    let mut replies = session.replies.lock().expect("fixture replies");
                    replies.closed = true;
                    replies.waiting.clear();
                }
            });
            Self {
                _scope: scope,
                finished,
                watchdog: Some(watchdog),
            }
        }
    }

    impl Drop for FixtureSession {
        fn drop(&mut self) {
            let _ = self.finished.send(());
            if let Some(watchdog) = self.watchdog.take() {
                let _ = watchdog.join();
            }
        }
    }

    fn fixture_session(
        command: impl Into<Launch>,
        operations: &[Operation],
        commands: Vec<Vec<ProtectedCommand>>,
        cancel: &Cancellation,
    ) -> Result<Option<FixtureSession>, ExecutionError> {
        begin_session_within(
            command.into(),
            operations,
            commands,
            cancel,
            FIXTURE_AUTHORIZATION_TIMEOUT,
        )
        .map(|scope| scope.map(|scope| FixtureSession::watch(scope, Duration::from_secs(20))))
    }

    #[test]
    fn only_native_launchers_fall_back_to_a_real_executable_beside_them() {
        use std::os::unix::fs::PermissionsExt;
        let root =
            std::env::temp_dir().join(format!("pkgdeck-runner-lookup-{}", std::process::id()));
        fs::create_dir_all(root.join("bin")).expect("create fixture application root");
        fs::create_dir_all(root.join("libexec")).expect("create fixture package folder");
        let launcher = root.join("bin/pkd");
        let beside = root.join("bin/pkgdeck-host-runner");
        crate::test_support::write_executable(&beside, "#!/bin/sh\nexit 0\n")
            .expect("place the fallback helper");
        let bundled = root.join("libexec/pkgdeck-host-runner");
        fs::create_dir(&bundled).expect("a directory with the helper's name");
        assert_eq!(find_runner(Runtime::AppImage, &launcher, ""), None);
        assert_eq!(appimage_launcher(&bundled), None);
        fs::remove_dir(&bundled).expect("remove the directory only");
        fs::write(&bundled, b"not executable").expect("place a nonexecutable file");
        fs::set_permissions(&bundled, fs::Permissions::from_mode(0o644))
            .expect("disable execution");
        assert_eq!(find_runner(Runtime::AppImage, &launcher, ""), None);
        assert_eq!(appimage_launcher(&bundled), None);
        assert_eq!(find_runner(Runtime::Native, &launcher, ""), Some(beside));
        fs::remove_dir_all(root).expect("remove the fixture root");
    }

    #[test]
    fn a_native_launcher_uses_its_bundled_runner_and_only_a_debug_build_uses_itself() {
        const FIXTURE: &str = "PKGDECK_TEST_NATIVE_RUNNER_BIN";
        let current = fs::canonicalize(std::env::current_exe().expect("test binary"))
            .expect("resolve test binary");
        if std::env::var_os(FIXTURE).is_some() {
            let root = current
                .parent()
                .and_then(Path::parent)
                .expect("fixture root");
            let bundled = root.join("libexec/pkgdeck-host-runner");
            let host = Host::new(Runtime::Native, Default::default());
            assert_eq!(
                current.file_name().and_then(|name| name.to_str()),
                Some("pkgdeck")
            );
            assert_eq!(runner_path(&host), Some(bundled));
            assert_eq!(
                self_runner(&host, BatchMode::Reviewed),
                cfg!(debug_assertions).then_some((current, true))
            );
            return;
        }
        // A hard link lets the real executable lookup see the `pkgdeck`
        // name without copying the test binary or touching installed files.
        let root = current
            .parent()
            .expect("test target")
            .join(format!("pkgdeck-test-runner-{}", std::process::id()));
        fs::create_dir_all(root.join("bin")).expect("make fixture executable folder");
        fs::create_dir_all(root.join("libexec")).expect("make fixture helper folder");
        let launcher = root.join("bin/pkgdeck");
        fs::hard_link(current, &launcher).expect("make a local name for the test binary");
        crate::test_support::write_executable(
            root.join("libexec/pkgdeck-host-runner"),
            "#!/bin/sh\nexit 0\n",
        )
        .expect("place a fake packaged runner");
        let result = Command::new(launcher)
            .env(FIXTURE, "1")
            .args(["--exact", "batch::tests::a_native_launcher_uses_its_bundled_runner_and_only_a_debug_build_uses_itself"])
            .output()
            .expect("run the named test binary");
        fs::remove_dir_all(root).expect("remove the fixture without touching the original link");
        let summary = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && summary.contains("1 passed; 0 failed"),
            "{summary}"
        );
    }

    #[test]
    fn an_unresponsive_fixture_runner_cannot_strand_the_test_suite() {
        let mut helper = Command::new("/bin/sh");
        helper.arg("-c").arg(
            r#"IFS= read -r start
printf '%s\n' '{"type":"ready","protocol":3}'
while IFS= read -r request; do :; done"#,
        );
        let operations = [Operation::Install(id("apt", "demo"))];
        let cancel = Cancellation::default();
        let scope = begin_session_within(
            helper.into(),
            &operations,
            batch_commands(&operations).expect("prepare the fixture"),
            &cancel,
            FIXTURE_AUTHORIZATION_TIMEOUT,
        )
        .expect("start the fake")
        .expect("get a session for the fake");
        let session = share().expect("the test holds the session").0;
        let mut fixture = FixtureSession::watch(scope, Duration::ZERO);
        fixture
            .watchdog
            .take()
            .expect("watchdog")
            .join()
            .expect("stop the fake");
        assert!(session.input.lock().expect("fixture input").is_none());
        assert!(session.replies.lock().expect("fixture replies").closed);
    }

    fn id(backend: &str, name: &str) -> PackageId {
        PackageId {
            backend: backend.into(),
            name: name.into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        }
    }
    fn input(requests: &[Request]) -> Vec<u8> {
        let mut input = Vec::new();
        for request in requests {
            send(&mut input, request).unwrap();
        }
        input
    }
    fn completion() -> Completion {
        Completion {
            code: Some(0),
            signal: None,
            stdout: b"done".to_vec(),
            stderr: vec![],
            truncated: false,
            cancellation_deferred: false,
        }
    }
    /// Runs nothing; records every command the runner was asked to run.
    #[derive(Default)]
    struct Recorder(std::sync::Mutex<Vec<ProtectedCommand>>);
    impl Recorder {
        fn run(&self) -> impl RunProtected + '_ {
            |command, _| {
                self.0.lock().unwrap().push(command.clone());
                Ok(completion())
            }
        }
        fn calls(&self) -> Vec<ProtectedCommand> {
            self.0.lock().unwrap().clone()
        }
    }

    #[test]
    fn mixed_manager_scope_runs_exact_typed_commands_once() {
        let operations = vec![
            Operation::Install(id("apt", "synthetic-pkg")),
            Operation::Upgrade(id("snap", "synthetic-snap")),
            Operation::Upgrade(id("flatpak", "org.example.Test")),
        ];
        let requests = [
            Request::Start {
                protocol: PROTOCOL,
                operations: operations.clone(),
            },
            Request::Run {
                operation: 0,
                command: 0,
            },
            Request::Run {
                operation: 1,
                command: 0,
            },
            Request::Run {
                operation: 2,
                command: 0,
            },
        ];
        let seen = std::sync::Mutex::new(Vec::new());
        let mut output = Vec::new();
        serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&requests)),
            &mut output,
            |command, on_line| {
                seen.lock().unwrap().push(command.clone());
                on_line(&format!("Running {}", command.program));
                Ok(completion())
            },
        )
        .unwrap();
        // Three lanes, so in any order.
        let mut seen: Vec<_> = seen
            .into_inner()
            .unwrap()
            .into_iter()
            .map(|command| command.program)
            .collect();
        seen.sort();
        assert_eq!(
            seen,
            ["/usr/bin/apt-get", "/usr/bin/flatpak", "/usr/bin/snap"]
        );
        let replies = output
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice::<Response>(line).unwrap())
            .collect::<Vec<_>>();
        // Ready, then each command's output line before its completion,
        // both naming its operation.
        assert_eq!(replies.len(), 7);
        assert!(matches!(replies[0], Response::Ready { protocol: PROTOCOL }));
        for (operation, program) in [(0, "apt-get"), (1, "snap"), (2, "flatpak")] {
            let output = replies.iter().position(|reply| {
                matches!(reply, Response::Output { operation: at, line }
                    if *at == operation && *line == format!("Running /usr/bin/{program}"))
            });
            let completed = replies.iter().position(|reply| {
                matches!(reply, Response::Completed { operation: at, .. } if *at == operation)
            });
            assert!(output.unwrap() < completed.unwrap());
        }
    }

    #[test]
    fn upgrade_only_runners_refresh_and_update_installed_packages_and_nothing_else() {
        let all = |backend: &str| Operation::UpgradeAll {
            backend: backend.into(),
        };
        let refresh = |backend: &str| Operation::Refresh {
            backend: backend.into(),
        };
        let allowed: Vec<_> = UPGRADE_ONLY_BACKENDS
            .iter()
            .flat_map(|backend| [refresh(backend), all(backend)])
            .collect();
        assert_eq!(
            check_mode(BatchMode::UpgradeOnly { removals: false }, &allowed),
            Ok(())
        );
        // Changes that run as the user never reach the runner.
        let mut user = id("homebrew", "wget");
        user.scope = Scope::User { uid: 1000 };
        let user_changes = [all("homebrew"), all("cargo"), Operation::Upgrade(user)];
        assert_eq!(
            check_mode(BatchMode::UpgradeOnly { removals: false }, &user_changes),
            Ok(())
        );
        // A source with a release still waiting updates its other
        // packages one by one. Only system managers that can wait do, and
        // not Snap: `snap refresh NAME` ignores holds.
        for backend in UPGRADE_ONLY_BACKENDS {
            assert_eq!(
                UPGRADE_ONLY_PER_PACKAGE.contains(backend),
                crate::release_wait::can_wait(backend) && *backend != "snap",
                "{backend}"
            );
        }
        assert!(crate::release_wait::can_wait("snap"));
        let mut runtime = id("flatpak", "org.example.Platform");
        runtime.architecture = "x86_64".into();
        runtime.reference = Some("runtime/org.example.Platform/x86_64/stable".into());
        let one_by_one: Vec<_> = [id("flatpak", "org.example.App"), runtime]
            .into_iter()
            .map(Operation::Upgrade)
            .collect();
        for operation in &one_by_one {
            assert!(upgrade_only_allows(operation), "{operation:?}");
            assert!(!protected_commands(operation).unwrap().is_empty());
        }
        assert_eq!(
            check_mode(BatchMode::UpgradeOnly { removals: false }, &one_by_one),
            Ok(())
        );
        // A component isn't installed yet, so `snap refresh` would install
        // it: no snap command takes one.
        for component in ["synthetic+extra", "synthetic_key+extra"] {
            for operation in [
                Operation::Upgrade(id("snap", component)),
                Operation::Install(id("snap", component)),
                Operation::Remove(id("snap", component)),
            ] {
                assert!(protected_commands(&operation).is_err(), "{operation:?}");
                assert!(!upgrade_only_allows(&operation), "{operation:?}");
            }
        }
        assert!(protected_commands(&Operation::Upgrade(id("snap", "synthetic_key"))).is_ok());
        for refused in [
            Operation::Install(id("apt", "synthetic")),
            Operation::Remove(id("dnf", "synthetic")),
            // `pacman -S --needed NAME` would install a missing package.
            Operation::Upgrade(id("pacman", "synthetic")),
            Operation::Upgrade(id("apt", "synthetic")),
            // `snap refresh NAME` would update a held snap.
            Operation::Upgrade(id("snap", "synthetic")),
            all("fwupd"),
            Operation::Upgrade(id("fwupd", "synthetic")),
            Operation::Install(id("flatpak", "org.example.App")),
            Operation::Clean(crate::package::CleanupId {
                backend: "apt".into(),
                key: "autoremove".into(),
            }),
        ] {
            assert!(
                check_mode(
                    BatchMode::UpgradeOnly { removals: false },
                    &[all("apt"), refused.clone()]
                )
                .is_err(),
                "{refused:?}"
            );
            assert_eq!(check_mode(BatchMode::Reviewed, &[refused]), Ok(()));
        }

        // APT never removes anything in this mode; the frontend still asks
        // for the reviewed command by index.
        let operations = vec![refresh("apt"), all("apt"), all("dnf")];
        let reviewed = batch_commands(&operations).unwrap();
        let runner =
            runner_commands(BatchMode::UpgradeOnly { removals: false }, &operations).unwrap();
        assert_eq!(runner[0], reviewed[0]);
        assert_eq!(runner[2], reviewed[2]);
        // The update refreshes the lists first, as reviewed.
        assert_eq!(runner[1][0], reviewed[1][0]);
        assert_eq!(runner[1][0].args.last().unwrap(), "update");
        assert_eq!(
            runner[1][1].args,
            [
                "--assume-yes",
                "-o",
                "DPkg::Lock::Timeout=0",
                "-o",
                "APT::Get::allow-downgrades=false",
                "-o",
                "APT::Get::Force-Yes=false",
                "--no-remove",
                "dist-upgrade"
            ]
        );
        let requests = [
            Request::Start {
                protocol: PROTOCOL,
                operations: operations.clone(),
            },
            Request::Run {
                operation: 1,
                command: 0,
            },
        ];
        let recorder = Recorder::default();
        serve_protocol(
            BatchMode::UpgradeOnly { removals: false },
            &mut Cursor::new(input(&requests)),
            &mut Vec::new(),
            recorder.run(),
        )
        .unwrap();
        assert_eq!(recorder.calls(), [runner[1][0].clone()]);

        // With removals allowed, APT runs the reviewed command as is.
        let removing =
            runner_commands(BatchMode::UpgradeOnly { removals: true }, &operations).unwrap();
        assert_eq!(removing, reviewed);

        // An install never starts, even before the first command.
        let mut output = Vec::new();
        let recorder = Recorder::default();
        assert!(serve_protocol(
            BatchMode::UpgradeOnly { removals: false },
            &mut Cursor::new(input(&[Request::Start {
                protocol: PROTOCOL,
                operations: vec![Operation::Install(id("apt", "synthetic"))],
            }])),
            &mut output,
            recorder.run(),
        )
        .is_err());
        assert!(output.is_empty() && recorder.calls().is_empty());
    }

    #[test]
    fn upgrade_only_sessions_start_the_runner_with_its_flag_or_not_at_all() {
        let host = Host::new(Runtime::Native, Default::default());
        let runner = PathBuf::from("/usr/libexec/pkgdeck-host-runner");
        let command = runner_command(
            &host,
            Authorization::Polkit,
            BatchMode::UpgradeOnly { removals: false },
            Some((runner, false)),
        )
        .unwrap()
        .unwrap();
        let args: Vec<_> = command
            .args()
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            [
                "--disable-internal-agent",
                "/usr/libexec/pkgdeck-host-runner",
                "--upgrade-only"
            ]
        );
        let command = runner_command(
            &host,
            Authorization::Polkit,
            BatchMode::UpgradeOnly { removals: true },
            Some((PathBuf::from("/usr/libexec/pkgdeck-host-runner"), false)),
        )
        .unwrap()
        .unwrap();
        assert!(command
            .args()
            .into_iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .eq([
                "--disable-internal-agent",
                "/usr/libexec/pkgdeck-host-runner",
                "--upgrade-only",
                "--allow-removals"
            ]));
        let cancel = Cancellation::default();
        let refused = begin(
            &host,
            Authorization::Polkit,
            BatchMode::UpgradeOnly { removals: false },
            &[Operation::Install(id("apt", "synthetic"))],
            &cancel,
        );
        assert!(matches!(refused, Err(ExecutionError::Helper(_))));
    }

    #[test]
    fn consecutive_apt_targets_are_one_approved_native_command() {
        let operations = vec![
            Operation::Install(id("apt", "synthetic-one")),
            Operation::Install(id("apt", "synthetic-two")),
        ];
        let commands = batch_commands(&operations).unwrap();
        assert_eq!(commands[0].len(), 1);
        assert!(commands[1].is_empty());
        assert!(commands[0][0]
            .args
            .ends_with(&["synthetic-one:amd64".into(), "synthetic-two:amd64".into()]));
        let requests = [
            Request::Start {
                protocol: PROTOCOL,
                operations,
            },
            Request::Run {
                operation: 0,
                command: 0,
            },
        ];
        let calls = std::sync::atomic::AtomicUsize::new(0);
        serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&requests)),
            &mut Vec::new(),
            |_, _| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(completion())
            },
        )
        .unwrap();
        assert_eq!(calls.into_inner(), 1);
    }

    #[test]
    fn duplicate_or_out_of_order_request_cannot_repeat_a_write() {
        let operations = vec![Operation::Refresh {
            backend: "apt".into(),
        }];
        let requests = [
            Request::Start {
                protocol: PROTOCOL,
                operations,
            },
            Request::Run {
                operation: 0,
                command: 0,
            },
            Request::Run {
                operation: 0,
                command: 0,
            },
        ];
        let recorder = Recorder::default();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&requests)),
            &mut Vec::new(),
            recorder.run(),
        );
        assert!(matches!(result, Err(ExecutionError::Invalid(_))));
        assert_eq!(recorder.calls().len(), 1);
    }

    #[test]
    fn invalid_plan_is_rejected_before_ready_or_write() {
        let operations = vec![Operation::Install(id("apt", "--purge"))];
        let mut output = Vec::new();
        let recorder = Recorder::default();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[Request::Start {
                protocol: PROTOCOL,
                operations,
            }])),
            &mut output,
            recorder.run(),
        );
        assert!(matches!(result, Err(ExecutionError::Invalid(_))));
        assert!(output.is_empty());
        assert!(recorder.calls().is_empty());
    }

    #[test]
    fn user_flatpak_never_enters_protected_plan() {
        let mut user = id("flatpak", "org.example.Test");
        user.scope = Scope::User { uid: 1000 };
        assert!(protected_commands(&Operation::Install(user))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn supported_system_operations_build_only_fixed_manager_verbs() {
        use crate::package::CleanupId;
        let targets = [
            (
                Operation::Refresh {
                    backend: "apt".into(),
                },
                "apt-get",
                "update",
            ),
            (
                Operation::UpgradeAll {
                    backend: "apt".into(),
                },
                "apt-get",
                "upgrade",
            ),
            (
                Operation::Install(id("apt", "synthetic")),
                "apt-get",
                "install",
            ),
            (
                Operation::Remove(id("apt", "synthetic")),
                "apt-get",
                "remove",
            ),
            (
                Operation::Upgrade(id("apt", "synthetic")),
                "apt-get",
                "install",
            ),
            (
                Operation::Clean(CleanupId {
                    backend: "apt".into(),
                    key: "autoremove".into(),
                }),
                "apt-get",
                "autoremove",
            ),
            (
                Operation::Clean(CleanupId {
                    backend: "apt".into(),
                    key: "clean".into(),
                }),
                "apt-get",
                "clean",
            ),
            (
                Operation::UpgradeAll {
                    backend: "flatpak".into(),
                },
                "flatpak",
                "update",
            ),
            (
                Operation::Clean(CleanupId {
                    backend: "flatpak".into(),
                    key: "unused-system".into(),
                }),
                "flatpak",
                "uninstall",
            ),
            (
                Operation::Install(id("flatpak", "org.example.Test")),
                "flatpak",
                "install",
            ),
            (
                Operation::Remove(id("flatpak", "org.example.Test")),
                "flatpak",
                "uninstall",
            ),
            (
                Operation::Upgrade(id("flatpak", "org.example.Test")),
                "flatpak",
                "update",
            ),
            (
                Operation::UpgradeAll {
                    backend: "fwupd".into(),
                },
                "fwupdmgr",
                "update",
            ),
            (
                Operation::Upgrade(id("fwupd", &"a".repeat(40))),
                "fwupdmgr",
                "update",
            ),
        ];
        for (operation, binary, verb) in targets {
            let mut commands = protected_commands(&operation).unwrap();
            // APT updates refresh the system's lists first: a check only
            // refreshed the user's own copy.
            if binary == "apt-get"
                && matches!(
                    operation,
                    Operation::Upgrade(_) | Operation::UpgradeAll { .. }
                )
            {
                assert_eq!(commands.len(), 2, "{operation:?}");
                assert_eq!(commands[0], apt_command(AptAction::Refresh).unwrap());
                commands.remove(0);
            }
            assert_eq!(commands.len(), 1, "{operation:?}");
            assert_eq!(commands[0].program, format!("/usr/bin/{binary}"));
            assert!(
                commands[0]
                    .args
                    .iter()
                    .any(|arg| arg == verb || (verb == "upgrade" && arg == "dist-upgrade")),
                "{operation:?}"
            );
        }
        // Routine checks never elevate a refresh; only the explicit,
        // reviewed refresh of these managers does.
        for backend in ["dnf", "pacman", "zypper"] {
            for operation in [
                Operation::Refresh {
                    backend: backend.into(),
                },
                Operation::UpgradeAll {
                    backend: backend.into(),
                },
                Operation::Install(id(backend, "synthetic")),
                Operation::Remove(id(backend, "synthetic")),
                Operation::Upgrade(id(backend, "synthetic")),
            ] {
                let commands = protected_commands(&operation).unwrap();
                assert_eq!(commands.len(), 1, "{operation:?}");
                assert_eq!(commands[0].program, format!("/usr/bin/{backend}"));
                assert!(commands[0].args.iter().all(|part| !part.contains('\n')));
            }
        }
    }

    #[test]
    fn malformed_identities_and_unknown_tasks_fail_before_runner_ready() {
        use crate::package::CleanupId;
        let mut wrong_scope = id("apt", "synthetic");
        wrong_scope.scope = Scope::User { uid: 1000 };
        let mut bad_flatpak = id("flatpak", "org.example.Test");
        bad_flatpak.reference = Some("app/other/x86_64/stable".into());
        let mut bad_remote = id("flatpak", "org.example.Test");
        bad_remote.remote = Some("--command".into());
        for operation in [
            Operation::Install(wrong_scope),
            Operation::Install(id("apt", "--purge")),
            Operation::Install(id("dnf", "--command")),
            Operation::Install(bad_flatpak),
            Operation::Install(bad_remote),
            Operation::Upgrade(id("fwupd", "bad-device")),
            Operation::Clean(CleanupId {
                backend: "apt".into(),
                key: "unknown".into(),
            }),
        ] {
            assert!(protected_commands(&operation).is_err(), "{operation:?}");
        }
        let mut runtime = id("flatpak", "org.example.Runtime");
        runtime.reference = Some("runtime/org.example.Runtime/amd64/stable".into());
        let command = protected_commands(&Operation::Install(runtime))
            .unwrap()
            .pop()
            .unwrap();
        assert!(command.args.contains(&"--runtime".into()));
        assert!(!command.args.contains(&"--app".into()));
    }

    fn flatpak_id(name: &str, architecture: &str, reference: Option<&str>) -> PackageId {
        PackageId {
            backend: "flatpak".into(),
            name: name.into(),
            architecture: architecture.into(),
            scope: Scope::System,
            remote: None,
            reference: reference.map(str::to_owned),
        }
    }

    #[test]
    fn flatpak_identity_and_reference_are_checked_one_field_at_a_time() {
        const NAME: &str = "org.example.Test";
        // User-scoped Flatpak has no entry in the elevated plan: Ok and empty.
        let allowed = |id| matches!(protected_commands(&Operation::Install(id)), Ok(commands) if !commands.is_empty());
        for reference in [
            None,
            Some("app/org.example.Test/x86_64/stable"),
            Some("runtime/org.example.Test/x86_64/stable"),
            Some("org.example.Test/x86_64/stable"),
        ] {
            assert!(
                allowed(flatpak_id(NAME, "x86_64", reference)),
                "{reference:?}"
            );
        }
        // Each of these is wrong in exactly one way.
        for (name, arch, reference) in [
            ("--x", "x86_64", None),
            ("", "x86_64", None),
            (NAME, "--x", None),
            (NAME, "", None),
            // A different name with the right architecture, and the reverse.
            (NAME, "x86_64", Some("app/evil/x86_64/stable")),
            (NAME, "x86_64", Some("app/org.example.Test/aarch64/stable")),
            (NAME, "x86_64", Some("evil/x86_64/stable")),
            (NAME, "x86_64", Some("org.example.Test/aarch64/stable")),
            (NAME, "x86_64", Some("evil/aarch64/stable")),
            // Wrong kind, bad branch, wrong number of fields.
            (NAME, "x86_64", Some("other/org.example.Test/x86_64/stable")),
            (NAME, "x86_64", Some("app/org.example.Test/x86_64/--x")),
            (NAME, "x86_64", Some("org.example.Test/x86_64/--x")),
            (NAME, "x86_64", Some("x86_64/stable")),
            (
                NAME,
                "x86_64",
                Some("app/org.example.Test/x86_64/stable/extra"),
            ),
        ] {
            assert!(
                !allowed(flatpak_id(name, arch, reference)),
                "{name} {arch} {reference:?}"
            );
        }
        let mut user = flatpak_id(NAME, "x86_64", None);
        user.scope = Scope::User { uid: 1000 };
        assert!(!allowed(user));
    }

    #[test]
    fn only_the_system_flatpak_cleanup_becomes_a_root_command() {
        use crate::package::CleanupId;
        let clean = |backend: &str, key: &str| {
            protected_commands(&Operation::Clean(CleanupId {
                backend: backend.into(),
                key: key.into(),
            }))
            .unwrap()
        };
        let commands = clean("flatpak", "unused-system");
        assert_eq!(commands.len(), 1);
        assert!(commands[0].args.contains(&"--unused".to_owned()));
        for (backend, key) in [
            ("npm", "cache"),
            ("flatpak", "other"),
            ("flatpak", "unused"),
            ("npm", "unused-system"),
        ] {
            assert!(clean(backend, key).is_empty(), "{backend} {key}");
        }
    }

    #[test]
    fn system_file_snap_and_app_data_cleanups_each_take_their_own_path() {
        use crate::package::CleanupId;
        let clean = |backend: &str, key: &str| {
            protected_commands(&Operation::Clean(CleanupId {
                backend: backend.into(),
                key: key.into(),
            }))
        };
        // System files: the journal is trimmed with journalctl, every other
        // task is a fixed `find ... -delete`, and an unknown task is refused.
        let journal = clean("system-files", "journal").unwrap();
        assert_eq!(journal.len(), 1);
        assert_eq!(journal[0].program, "/usr/bin/journalctl");
        assert!(journal[0].args[0].starts_with("--vacuum-time="));
        let dumps = clean("system-files", "coredumps").unwrap();
        assert_eq!(dumps.len(), 1);
        assert_eq!(dumps[0].program, "/usr/bin/find");
        assert_eq!(dumps[0].args.last().map(String::as_str), Some("-delete"));
        assert!(clean("system-files", "everything").is_err());
        // Snap: one `snap remove` per disabled revision, nothing for a key
        // that isn't a list of them.
        let snaps = clean("snap", "disabled-revisions:core22=1380,firefox=x5").unwrap();
        assert_eq!(
            snaps,
            vec![
                ProtectedCommand::new(
                    "snap",
                    ["remove", "core22", "--revision=1380"].map(str::to_owned)
                ),
                ProtectedCommand::new(
                    "snap",
                    ["remove", "firefox", "--revision=x5"].map(str::to_owned)
                ),
            ]
        );
        assert!(clean("snap", "disabled-revisions:../etc=1").is_err());
        assert!(clean("snap", "other").is_err());
        // App data goes to the person's own Trash, never through root: not
        // even for Snap, which has a root cleanup of its own.
        for backend in ["flatpak", "snap"] {
            for key in ["data:org.example.Test", "leftover:example"] {
                assert!(clean(backend, key).unwrap().is_empty(), "{backend} {key}");
            }
        }
        assert!(clean("system-files", "data:org.example.Test").is_err());
    }

    #[test]
    fn system_managers_install_remove_and_upgrade_with_their_own_verb() {
        for (backend, install, remove, upgrade) in [
            ("dnf", "install", "remove", "upgrade"),
            ("pacman", "-S", "-Rns", "-Sy"),
            ("zypper", "install", "remove", "update"),
            ("snap", "install", "remove", "refresh"),
        ] {
            for (operation, verb) in [
                (Operation::Install(id(backend, "synthetic")), install),
                (Operation::Remove(id(backend, "synthetic")), remove),
                (Operation::Upgrade(id(backend, "synthetic")), upgrade),
            ] {
                let mut commands = protected_commands(&operation).unwrap();
                assert_eq!(commands.len(), 1, "{operation:?}");
                let command = commands.pop().unwrap();
                assert!(
                    command.args.iter().any(|arg| arg == verb),
                    "{backend}: {operation:?} should use {verb}, got {:?}",
                    command.args
                );
                assert_eq!(
                    command.args.last().map(String::as_str),
                    Some("synthetic"),
                    "{backend}: {operation:?}"
                );
            }
        }
    }

    #[test]
    fn a_system_flatpak_app_reference_is_installed_as_an_app() {
        let mut app = id("flatpak", "org.example.App");
        app.reference = Some("app/org.example.App/amd64/stable".into());
        let command = protected_commands(&Operation::Install(app))
            .unwrap()
            .pop()
            .unwrap();
        assert!(command.args.contains(&"--app".into()), "{:?}", command.args);
        assert!(!command.args.contains(&"--runtime".into()));
    }

    #[test]
    fn firmware_device_ids_are_exactly_forty_hex_digits() {
        let upgrade = |name: &str| protected_commands(&Operation::Upgrade(id("fwupd", name)));
        assert!(upgrade(&"a".repeat(40)).is_ok());
        assert!(upgrade("0123456789abcdefABCDEF0123456789abcdef01").is_ok());
        for bad in [
            "-".repeat(40),
            "--assume-yes--assume-yes--assume-yes--ass".to_owned(),
            "a".repeat(39),
            "a".repeat(41),
            "abc".to_owned(),
            String::new(),
            format!("{}g", "a".repeat(39)),
        ] {
            assert!(upgrade(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_command_is_approved_once_in_order_and_one_at_a_time_per_lane() {
        let command = || ProtectedCommand::new("apt-get", ["update".to_owned()]);
        // Operation 0 has two commands, the others one each.
        let commands = vec![
            vec![command(), command()],
            vec![command()],
            vec![command()],
            vec![command()],
        ];
        let mut approved = Approved {
            next: vec![0; commands.len()],
            lanes: Default::default(),
            failed: None,
        };
        let finish = |approved: &mut Approved, key, operation| {
            approved.lanes.insert(key, (operation, false));
        };
        // Steps run in order: the second command first is refused.
        assert!(!approved.start(&commands, "apt", 0, 1));
        assert!(approved.start(&commands, "apt", 0, 0));
        // Nothing else starts in the lane while it runs, but another lane may.
        assert!(!approved.start(&commands, "apt", 0, 1));
        assert!(!approved.start(&commands, "apt", 1, 0));
        assert!(approved.start(&commands, "dnf", 3, 0));
        finish(&mut approved, "apt", 0);
        // A finished command cannot be requested again.
        assert!(!approved.start(&commands, "apt", 0, 0));
        // The next step of the same operation can follow.
        assert!(approved.start(&commands, "apt", 0, 1));
        assert_eq!(approved.next, vec![2, 0, 0, 1]);
        finish(&mut approved, "apt", 0);
        // A later operation follows an earlier one in its lane, and an
        // earlier one cannot start after a later one.
        assert!(approved.start(&commands, "apt", 2, 0));
        finish(&mut approved, "apt", 2);
        assert!(!approved.start(&commands, "apt", 1, 0));
        let mut fresh = Approved {
            next: vec![0; commands.len()],
            lanes: Default::default(),
            failed: None,
        };
        assert!(fresh.start(&commands, "apt", 1, 0));
        finish(&mut fresh, "apt", 1);
        assert!(fresh.start(&commands, "apt", 2, 0));
        finish(&mut fresh, "apt", 2);
        assert!(!fresh.start(&commands, "apt", 0, 0));
        // An operation outside the plan, or a command past its end.
        assert!(!approved.start(&commands, "apt", 4, 0));
        assert!(!approved.start(&commands, "apt", 0, 2));
        // The same holds with nothing else in the way: its lane is idle and
        // it is next in line, yet there is no third command to start.
        let mut done = Approved {
            next: vec![0; commands.len()],
            lanes: Default::default(),
            failed: None,
        };
        assert!(done.start(&commands, "apt", 0, 0));
        finish(&mut done, "apt", 0);
        assert!(done.start(&commands, "apt", 0, 1));
        finish(&mut done, "apt", 0);
        assert_eq!(done.next[0], 2);
        assert!(!done.start(&commands, "apt", 0, 2));
        // Once a command failed, none start.
        fresh.failed = Some(invalid("failed"));
        assert!(!fresh.start(&commands, "dnf", 0, 0));
    }

    #[test]
    fn authorization_protocol_rejects_empty_restarts_and_out_of_plan_indices() {
        let recorder = Recorder::default();
        let run = recorder.run();
        for request in [
            Request::Start {
                protocol: PROTOCOL,
                operations: vec![],
            },
            Request::Start {
                protocol: PROTOCOL + 1,
                operations: vec![Operation::Refresh {
                    backend: "apt".into(),
                }],
            },
            Request::Start {
                protocol: PROTOCOL,
                operations: vec![Operation::Refresh {
                    backend: "unknown".into(),
                }],
            },
        ] {
            let mut output = Vec::new();
            assert!(serve_protocol(
                BatchMode::Reviewed,
                &mut Cursor::new(input(&[request])),
                &mut output,
                &run
            )
            .is_err());
            assert!(output.is_empty());
        }
        for invalid_run in [
            Request::Run {
                operation: 1,
                command: 0,
            },
            Request::Run {
                operation: 0,
                command: 1,
            },
            Request::Start {
                protocol: PROTOCOL,
                operations: vec![Operation::Refresh {
                    backend: "apt".into(),
                }],
            },
        ] {
            let requests = [
                Request::Start {
                    protocol: PROTOCOL,
                    operations: vec![Operation::Refresh {
                        backend: "apt".into(),
                    }],
                },
                invalid_run,
            ];
            let mut output = Vec::new();
            assert!(serve_protocol(
                BatchMode::Reviewed,
                &mut Cursor::new(input(&requests)),
                &mut output,
                &run
            )
            .is_err());
        }
        drop(run);
        assert!(recorder.calls().is_empty());
    }

    #[test]
    fn scoped_session_accepts_only_the_next_approved_command() {
        // The child implements just the framed protocol. No native package
        // tool is started; this exercises the frontend side of the boundary.
        let script = r#"IFS= read -r start
printf '%s\n' '{"type":"ready","protocol":3}'
while IFS= read -r request; do
  printf '%s\n' '{"type":"output","operation":0,"line":"Unpacking synthetic:amd64 (2) over (1) ..."}'
  printf '%s\n' '{"type":"completed","operation":0,"completion":{"code":0,"signal":null,"stdout":[100,111,110,101],"stderr":[],"truncated":false,"cancellation_deferred":false}}'
done"#;
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(script);
        let operations = [Operation::Install(id("apt", "synthetic"))];
        let approved = batch_commands(&operations).unwrap();
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, approved.clone(), &cancel)
            .unwrap()
            .unwrap();
        assert!(matches!(
            begin_session(
                Command::new("/bin/true"),
                &operations,
                approved.clone(),
                &cancel
            ),
            Err(ExecutionError::Helper(_))
        ));
        set_operation(0);
        let command = &approved[0][0];
        let args = command.args.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(matches!(
            run_in_scope(Path::new("/usr/bin/apt-get"), &["--purge".into()], &cancel),
            Some(Err(ExecutionError::Helper(_)))
        ));
        // Output lines reach the job's observer while the command runs.
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = lines.clone();
        let observed = cancel.with_output(std::sync::Arc::new(move |line: &str| {
            seen.lock().unwrap().push(line.to_owned());
        }));
        let result = run_in_scope(Path::new(&command.program), &args, &observed)
            .unwrap()
            .unwrap();
        assert_eq!(result.stdout, b"done");
        assert_eq!(
            *lines.lock().unwrap(),
            ["Unpacking synthetic:amd64 (2) over (1) ..."]
        );
        assert!(matches!(
            run_in_scope(Path::new(&command.program), &args, &cancel),
            Some(Err(ExecutionError::Helper(_)))
        ));
        set_operation(10);
        assert!(matches!(
            run_in_scope(Path::new(&command.program), &args, &cancel),
            Some(Err(ExecutionError::Helper(_)))
        ));
        drop(scope);
        assert!(run_in_scope(Path::new(&command.program), &args, &cancel).is_none());
    }

    fn two_step_plan(operations: &[Operation; 2]) -> Vec<Vec<ProtectedCommand>> {
        let plan = batch_commands(operations).expect("build the two-step fixture plan");
        // The fake runner waits for both requests. Validate the plan before
        // starting it, so one rejected command cannot strand the other step.
        assert_eq!(plan.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
        plan
    }

    #[test]
    fn threads_run_their_steps_through_one_session_at_once() {
        // The runner answers only once both steps asked, the later one first.
        let script = r#"IFS= read -r start
printf '%s\n' '{"type":"ready","protocol":3}'
IFS= read -r first
IFS= read -r second
for request in "$second" "$first"; do
  case $request in *'"operation":0'*) step=0 ;; *) step=1 ;; esac
  printf '{"type":"output","operation":%s,"line":"step %s"}\n' $step $step
  printf '{"type":"completed","operation":%s,"completion":{"code":0,"signal":null,"stdout":[],"stderr":[],"truncated":false,"cancellation_deferred":false}}\n' $step
done"#;
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(script);
        let operations = [
            Operation::Install(id("apt", "synthetic")),
            Operation::Upgrade(PackageId {
                remote: Some("flathub".into()),
                ..id("flatpak", "org.example.Test")
            }),
        ];
        let approved = two_step_plan(&operations);
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, approved.clone(), &cancel)
            .unwrap()
            .unwrap();
        let shared = share().unwrap();
        let seen = std::thread::scope(|threads| {
            let steps = (0..2)
                .map(|step| {
                    let (shared, command, cancel) = (&shared, &approved[step][0], &cancel);
                    threads.spawn(move || {
                        let entered = shared.enter();
                        set_operation(step);
                        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                        let seen = lines.clone();
                        let observed =
                            cancel.with_output(std::sync::Arc::new(move |line: &str| {
                                seen.lock().unwrap().push(line.to_owned());
                            }));
                        let args = command.args.iter().map(OsString::from).collect::<Vec<_>>();
                        let code = run_in_scope(Path::new(&command.program), &args, &observed)
                            .unwrap()
                            .unwrap()
                            .code;
                        let lines = lines.lock().unwrap().clone();
                        // Leaving it, this thread runs nothing through it.
                        drop(entered);
                        assert!(share().is_none());
                        (code, lines)
                    })
                })
                .collect::<Vec<_>>();
            steps
                .into_iter()
                .map(|step| step.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            seen,
            [
                (Some(0), vec!["step 0".to_owned()]),
                (Some(0), vec!["step 1".to_owned()])
            ]
        );
        drop(scope);
        assert!(share().is_none());
    }

    #[test]
    fn a_step_runs_once_at_a_time_and_not_after_the_runner_closed() {
        // The runner answers once it has both steps' requests, then leaves.
        let script = r#"IFS= read -r start
printf '%s\n' '{"type":"ready","protocol":3}'
IFS= read -r first
IFS= read -r second
for step in 0 1; do
  printf '{"type":"completed","operation":%s,"completion":{"code":0,"signal":null,"stdout":[],"stderr":[],"truncated":false,"cancellation_deferred":false}}\n' $step
done"#;
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(script);
        let operations = [
            Operation::Install(id("apt", "synthetic")),
            Operation::Upgrade(PackageId {
                remote: Some("flathub".into()),
                ..id("flatpak", "org.example.Test")
            }),
        ];
        let approved = two_step_plan(&operations);
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, approved.clone(), &cancel)
            .unwrap()
            .unwrap();
        let session = share().unwrap().0;
        let args = |step: usize| {
            approved[step][0]
                .args
                .iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        };
        let program = |step: usize| PathBuf::from(&approved[step][0].program);
        let wait_for = |done: &dyn Fn(&Replies) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !done(&session.replies.lock().unwrap()) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        std::thread::scope(|threads| {
            let first = threads.spawn(|| {
                let _entered = SharedSession(session.clone()).enter();
                set_operation(0);
                run_in_scope(&program(0), &args(0), &cancel).unwrap()
            });
            wait_for(&|replies| replies.waiting.contains_key(&0));
            // The same step again, while it runs.
            set_operation(0);
            assert!(matches!(
                run_in_scope(&program(0), &args(0), &cancel),
                Some(Err(ExecutionError::Helper(reason))) if reason.contains("already running")
            ));
            set_operation(1);
            assert!(run_in_scope(&program(1), &args(1), &cancel)
                .unwrap()
                .is_ok());
            assert!(first.join().unwrap().is_ok());
        });
        wait_for(&|replies| replies.closed);
        set_operation(1);
        assert!(matches!(
            run_in_scope(&program(1), &args(1), &cancel),
            Some(Err(ExecutionError::Helper(_)))
        ));
        // A step it still had to run finds it gone.
        let flatpak = &approved[1][0];
        *session.next.lock().unwrap() = vec![0, 0];
        set_operation(1);
        assert!(matches!(
            run_in_scope(Path::new(&flatpak.program), &args(1), &cancel),
            Some(Err(ExecutionError::Helper(reason))) if reason.contains("closed unexpectedly")
        ));
        drop(scope);
    }

    #[test]
    fn ending_a_session_stops_a_runner_that_would_keep_going() {
        let pid = std::env::temp_dir().join(format!("pkgdeck-lingering-{}", std::process::id()));
        // It ignores the end of its input, and TERM. It ends by itself after
        // two minutes, for a test killed before it could stop it, and the
        // guard below stops it when the test fails.
        let script = format!(
            r#"trap '' TERM
printf '%s' $$ >'{}'
IFS= read -r start
printf '%s\n' '{{"type":"ready","protocol":3}}'
n=0; while [ $n -lt 120 ]; do sleep 1 </dev/null >/dev/null 2>&1; n=$((n+1)); done"#,
            pid.display()
        );
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(script);
        let operations = [Operation::Install(id("apt", "synthetic"))];
        let approved = batch_commands(&operations).unwrap();
        let scope = fixture_session(child, &operations, approved, &Cancellation::default())
            .unwrap()
            .unwrap();
        let runner = fs::read_to_string(&pid).unwrap();
        let _ = fs::remove_file(&pid);
        let runner = rustix::process::Pid::from_raw(runner.parse().unwrap()).unwrap();
        struct Stop(rustix::process::Pid);
        impl Drop for Stop {
            fn drop(&mut self) {
                let _ = rustix::process::kill_process(self.0, rustix::process::Signal::KILL);
            }
        }
        // One still running is stopped when the test ends, even by a failure.
        let _stop = Stop(runner);
        let alive = || rustix::process::test_kill_process(runner).is_ok();
        assert!(alive());
        drop(scope);
        assert!(!alive());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ending_a_portal_session_signals_only_a_live_runner() {
        let dir =
            std::env::temp_dir().join(format!("pkgdeck-portal-session-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create the private portal fixture");
        let bridge = crate::portal::fake_bridge(&dir);
        let operations = [Operation::Install(id("apt", "synthetic"))];
        let mut signals = Vec::new();
        for (ended, after_ready) in [
            (true, "IFS= read -r finish; exit 7"),
            (false, "exec /bin/sleep 15"),
        ] {
            let (portal, calls) = crate::portal::fake_recording_signals(&bridge);
            let script = format!(
                "IFS= read -r start\nprintf '%s\\n' '{{\"type\":\"ready\",\"protocol\":3}}'\n{after_ready}"
            );
            let program = portal
                .program(vec!["/bin/sh".into(), "-c".into(), script.into()], None)
                .expect("the private portal can launch the fake runner");
            let scope = start_session(
                Launch::host(program),
                &operations,
                batch_commands(&operations).expect("plan the fixture operation"),
                &Cancellation::default(),
                Duration::from_secs(5),
            )
            .expect("read the fake runner's Ready reply")
            .expect("start a portal scope");
            let session = share().expect("the portal scope has a session").0;
            let child_ended = || session.child.lock().expect("fixture child").ended();
            if ended {
                writeln!(
                    session
                        .input
                        .lock()
                        .expect("fixture input")
                        .as_mut()
                        .expect("open input"),
                    "finish"
                )
                .expect("let the fake runner exit");
                let until = Instant::now() + Duration::from_secs(5);
                while !child_ended() && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            // Check the bus, without collecting the exit into the child.
            assert_eq!(child_ended(), ended, "fixture runner state");
            drop(session);
            drop(scope);
            let received = calls.lock().expect("fixture signals");
            signals.push(
                received
                    .iter()
                    .map(|&(_, signal, group)| (signal, group))
                    .collect::<Vec<_>>(),
            );
        }
        fs::remove_dir_all(dir).expect("remove the private portal fixture");
        assert_eq!(
            signals[0],
            [],
            "do not signal a runner whose exit is on the bus"
        );
        assert_eq!(
            signals[1],
            [(rustix::process::Signal::KILL.as_raw() as u32, true)],
            "stop the live runner's process group"
        );
    }

    #[test]
    fn scoped_session_can_cancel_a_pending_authorization() {
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(
            "IFS= read -r start; sleep 2; printf '%s\\n' '{\"type\":\"ready\",\"protocol\":3}'",
        );
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        let cancel = Cancellation::default();
        let trigger = cancel.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            trigger.cancel();
        });
        let result = fixture_session(child, &operations, commands, &cancel);
        thread.join().unwrap();
        assert!(matches!(
            result,
            Err(ExecutionError::AuthorizationCancelled)
        ));
    }

    #[test]
    fn absent_host_runner_keeps_unprivileged_or_invalid_batches_outside_scope() {
        use std::collections::BTreeMap;
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let cancel = Cancellation::default();
        let user = Operation::Install(PackageId {
            scope: Scope::User { uid: 1000 },
            ..id("flatpak", "org.example.Test")
        });
        assert!(begin(
            &host,
            Authorization::Polkit,
            BatchMode::Reviewed,
            &[user],
            &cancel
        )
        .unwrap()
        .is_none());
        assert!(begin(
            &host,
            Authorization::Polkit,
            BatchMode::Reviewed,
            &[Operation::Refresh {
                backend: "apt".into()
            }],
            &cancel
        )
        .unwrap()
        .is_none());
        let flatpak = Host::new(Runtime::Flatpak, BTreeMap::new());
        assert!(runner_path(&flatpak).is_none());
        // A debug window without a packaged runner runs as its own, so one
        // password covers a reviewed batch; nothing else ever does.
        #[cfg(debug_assertions)]
        {
            let window = PathBuf::from("/work/target/debug/pkgdeck");
            let upgrade_only = BatchMode::UpgradeOnly { removals: false };
            assert_eq!(
                self_runner_for(BatchMode::Reviewed, Runtime::Native, window.clone()),
                Some((window.clone(), true))
            );
            assert_eq!(
                self_runner_for(upgrade_only, Runtime::Native, window.clone()),
                None
            );
            assert_eq!(
                self_runner_for(BatchMode::Reviewed, Runtime::Flatpak, window),
                None
            );
            for other in [
                "/work/target/debug/pkd",
                "/work/target/debug/deps/batch-1a2b",
            ] {
                assert_eq!(
                    self_runner_for(BatchMode::Reviewed, Runtime::Native, other.into()),
                    None
                );
            }
        }
        assert!(begin(
            &host,
            Authorization::Polkit,
            BatchMode::Reviewed,
            &[Operation::Install(id("apt", "--purge"))],
            &cancel
        )
        .is_err());
        cancel.cancel();
        assert!(matches!(
            begin(
                &host,
                Authorization::Polkit,
                BatchMode::Reviewed,
                &[Operation::Refresh {
                    backend: "apt".into()
                }],
                &cancel
            ),
            Err(ExecutionError::Cancelled)
        ));
    }

    #[test]
    fn framing_rejects_truncation_and_oversized_messages() {
        assert!(matches!(
            line(&mut Cursor::new(Vec::<u8>::new())),
            Err(ExecutionError::Io(_))
        ));
        assert!(matches!(
            line(&mut Cursor::new(vec![b'x'; MAX_MESSAGE + 1])),
            Err(ExecutionError::Invalid(_))
        ));
        assert!(matches!(
            send(&mut Vec::new(), &"x".repeat(MAX_MESSAGE + 1)),
            Err(ExecutionError::Invalid(_))
        ));
        let mut output = Vec::new();
        let recorder = Recorder::default();
        assert!(matches!(
            serve_protocol(
                BatchMode::Reviewed,
                &mut Cursor::new(b"not json\n"),
                &mut output,
                recorder.run()
            ),
            Err(ExecutionError::Invalid(_))
        ));
        assert!(recorder.calls().is_empty());
    }

    #[test]
    fn authorization_frames_accept_exactly_four_mib_before_the_newline() {
        // JSON uses two bytes for the quotes around an ASCII string.
        let value = "x".repeat(4_194_302);
        let mut wire = Vec::new();
        send(&mut wire, &value).expect("serialize a frame at the wire limit");
        assert_eq!(wire.len(), 4_194_305);
        assert_eq!(wire.last(), Some(&b'\n'));
        let bytes = line(&mut Cursor::new(&wire)).expect("read a frame at the wire limit");
        assert_eq!(
            serde_json::from_slice::<String>(&bytes).expect("JSON string"),
            value
        );

        wire.insert(wire.len() - 2, b'x');
        assert!(matches!(
            line(&mut Cursor::new(&wire)),
            Err(ExecutionError::Invalid(reason)) if reason == "authorization message too large"
        ));
        wire.clear();
        assert!(matches!(
            send(&mut wire, &format!("{value}x")),
            Err(ExecutionError::Invalid(reason)) if reason == "authorization message too large"
        ));
        assert!(wire.is_empty(), "an oversized frame sends nothing");
    }

    #[test]
    fn authorization_session_rejects_wrong_ready_and_dismissed_prompts() {
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        for script in [
            // A runner speaking another protocol version is refused.
            "IFS= read -r start; printf '%s\\n' '{\"type\":\"ready\",\"protocol\":2}'; sleep 1",
            "IFS= read -r start; printf '%s\\n' '{\"type\":\"rejected\",\"operation\":0,\"reason\":\"no\"}'; sleep 1",
            "exit 126",
        ] {
            let mut child = Command::new("/bin/sh");
            child.arg("-c").arg(script);
            assert!(matches!(
                fixture_session(child, &operations, commands.clone(), &Cancellation::default()),
                Err(ExecutionError::AuthorizationDenied | ExecutionError::AuthorizationCancelled)
            ));
        }
    }

    #[test]
    fn authorization_can_finish_at_the_deadline_but_not_after() {
        let cancel = Cancellation::default();
        let deadline = Duration::from_secs(120);
        for age in [Duration::ZERO, deadline - Duration::from_nanos(1), deadline] {
            assert_eq!(check_authorization(&cancel, || age, deadline), Ok(()));
        }
        assert_eq!(
            check_authorization(&cancel, || deadline + Duration::from_nanos(1), deadline),
            Err(ExecutionError::AuthorizationDenied)
        );
        let elapsed_checked = std::cell::Cell::new(false);
        let elapsed = || {
            elapsed_checked.set(true);
            Duration::ZERO
        };
        assert_eq!(check_authorization(&cancel, elapsed, deadline), Ok(()));
        assert!(elapsed_checked.replace(false));
        cancel.cancel();
        assert_eq!(
            check_authorization(&cancel, elapsed, deadline),
            Err(ExecutionError::AuthorizationCancelled)
        );
        assert!(
            !elapsed_checked.get(),
            "check cancellation before the clock"
        );
    }

    #[test]
    fn authorization_reply_retries_only_when_nonblocking_output_is_empty() {
        use std::io::{self, Cursor, ErrorKind};
        struct Reply {
            next_error: Option<ErrorKind>,
            rest: Cursor<&'static [u8]>,
        }
        impl Read for Reply {
            fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
                if let Some(error) = self.next_error.take() {
                    return Err(error.into());
                }
                self.rest.read(output)
            }
        }
        let ready = b"{\"type\":\"ready\",\"protocol\":3}\n";
        let mut output = Reply {
            next_error: Some(ErrorKind::WouldBlock),
            rest: Cursor::new(ready),
        };
        let waited = std::cell::Cell::new(0);
        let readable = |_: &Reply| {
            waited.set(waited.get() + 1);
            Ok(())
        };
        let result = read_ready(&mut output, readable, || Ok(()));
        assert!(matches!(result, Ok(Response::Ready { protocol: PROTOCOL })));
        assert_eq!(waited.get(), 1);

        let mut output = Reply {
            next_error: Some(ErrorKind::BrokenPipe),
            rest: Cursor::new(ready),
        };
        let result = read_ready(&mut output, readable, || Ok(()));
        assert!(matches!(result, Err(ExecutionError::Io(_))));
        assert_eq!(waited.get(), 1, "don't wait on a broken pipe");
    }

    #[test]
    fn the_ready_frame_can_fill_the_message_limit_but_not_exceed_it() {
        use std::io::Cursor;
        let ready = b"{\"type\":\"ready\",\"protocol\":3}\n";
        let at_size = |size| {
            let mut message = vec![b' '; size - ready.len()];
            message.extend_from_slice(ready);
            let mut output = Cursor::new(message);
            read_ready(&mut output, |_| panic!("fixture is readable"), || Ok(()))
        };
        assert!(matches!(
            at_size(4 * 1024 * 1024),
            Ok(Response::Ready { protocol: PROTOCOL })
        ));
        assert!(
            matches!(at_size(4 * 1024 * 1024 + 1), Err(ExecutionError::Invalid(reason)) if reason == "authorization message too large")
        );
        // Keep the existing check order when the final read contains both
        // the newline and the byte that puts the response over the limit.
        let spaces = Cursor::new(vec![b' '; 4_194_304 - ready.len()]);
        let mut tail = ready.to_vec();
        tail.push(b'x');
        assert!(matches!(
            read_ready(&mut spaces.chain(Cursor::new(tail)), |_| Ok(()), || Ok(())),
            Err(ExecutionError::Invalid(reason)) if reason == "authorization message too large"
        ));
    }

    #[test]
    fn a_split_ready_frame_ends_at_the_first_newline() {
        let first = Cursor::new(b"{\"type\":\"rea");
        let rest = Cursor::new(b"dy\",\"protocol\":3}\ntrailing frame\n");
        let mut reply = first.chain(rest);
        assert!(matches!(
            read_ready(&mut reply, |_| Ok(()), || Ok(())),
            Ok(Response::Ready { protocol: 3 })
        ));
    }

    #[test]
    fn helper_exit_before_ready_is_cancelled_only_for_a_dismissed_prompt() {
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        // A lingering child keeps stdout open, so the helper's exit status
        // is observed instead of end of output.
        for (code, cancelled) in [(126, true), (1, false)] {
            let mut child = Command::new("/bin/sh");
            child.arg("-c").arg(format!(
                "IFS= read -r start; sleep 2 </dev/null & exit {code}"
            ));
            let result = fixture_session(
                child,
                &operations,
                commands.clone(),
                &Cancellation::default(),
            );
            assert!(matches!(
                (result, cancelled),
                (Err(ExecutionError::AuthorizationCancelled), true)
                    | (Err(ExecutionError::AuthorizationDenied), false)
            ));
        }
    }

    #[test]
    fn authorization_start_failure_uses_helper_exit_status() {
        for (script, cancelled) in [("exit 126", true), ("exit 1", false)] {
            let mut child = Command::new("/bin/sh")
                .arg("-c")
                .arg(script)
                .spawn()
                .unwrap();
            child.wait().unwrap();
            let result =
                authorization_start_error(child.into(), ExecutionError::Io("closed pipe".into()));
            assert!(matches!(result, ExecutionError::AuthorizationCancelled) == cancelled);
        }
        let mut child = Command::new("/bin/sh")
            .arg("-c")
            .arg("exit 126")
            .spawn()
            .unwrap();
        child.wait().unwrap();
        assert!(matches!(
            authorization_start_error(child.into(), ExecutionError::Invalid("synthetic".into())),
            ExecutionError::Invalid(reason) if reason == "synthetic"
        ));
    }

    #[test]
    fn scoped_session_preserves_native_rejection_and_cancel_before_dispatch() {
        let script = r#"IFS= read -r start
printf '%s\n' '{"type":"ready","protocol":3}'
while IFS= read -r request; do
  printf '%s\n' '{"type":"rejected","operation":0,"reason":"synthetic rejection"}'
done"#;
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(script);
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, commands.clone(), &cancel)
            .unwrap()
            .unwrap();
        set_operation(0);
        let command = &commands[0][0];
        let args = command.args.iter().map(OsString::from).collect::<Vec<_>>();
        let result = run_in_scope(Path::new(&command.program), &args, &cancel).unwrap();
        assert!(
            matches!(result, Err(ExecutionError::Helper(reason)) if reason == "synthetic rejection")
        );
        cancel.cancel();
        assert!(matches!(
            run_in_scope(Path::new(&command.program), &args, &cancel),
            Some(Err(ExecutionError::Cancelled))
        ));
        drop(scope);
    }

    #[test]
    fn flatpak_runner_uses_its_own_deployment_for_system_and_user_installs() {
        let commit = "a".repeat(64);
        for base in ["/var/lib/flatpak", "/home/user/.local/share/flatpak"] {
            let path = format!("{base}/app/io.github.astrovm.PkgDeck/x86_64/master/{commit}/files");
            let info = format!("top=level\n[Instance]\nbranch=master\napp-path={path}\n");
            assert_eq!(
                bundled_runner_path(Runtime::Flatpak, Path::new("/app/bin/pkd"), &info),
                Some(Path::new(&path).join("libexec/pkgdeck-host-runner"))
            );
            assert!(flatpak_app_path(&format!("{info}app-path={path}\n")).is_none());
        }
        for invalid in [
            "relative/files".to_owned(),
            "/tmp/../files".to_owned(),
            "/tmp/other".to_owned(),
        ] {
            assert!(flatpak_app_path(&format!("[Instance]\napp-path={invalid}\n")).is_none());
        }
    }

    #[test]
    fn user_owned_packaged_runners_are_available_to_every_linux_format() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-bundled-runner-{}", std::process::id()));
        let runner = root.join("libexec/pkgdeck-host-runner");
        fs::create_dir_all(runner.parent().unwrap()).unwrap();
        crate::test_support::write_executable(&runner, b"synthetic runner").unwrap();
        for runtime in [Runtime::Native, Runtime::AppImage, Runtime::Snap] {
            assert_eq!(
                find_runner(runtime, &root.join("bin/pkd"), ""),
                Some(runner.clone())
            );
        }
        let files = root
            .join("app/io.github.astrovm.PkgDeck/x86_64/master")
            .join("a".repeat(64))
            .join("files");
        let flatpak_runner = files.join("libexec/pkgdeck-host-runner");
        fs::create_dir_all(flatpak_runner.parent().unwrap()).unwrap();
        crate::test_support::write_executable(&flatpak_runner, b"synthetic runner").unwrap();
        assert_eq!(
            find_runner(
                Runtime::Flatpak,
                Path::new("/app/bin/pkd"),
                &format!("[Instance]\napp-path={}\n", files.display())
            ),
            Some(flatpak_runner)
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn appimage_launches_its_bundled_runner_from_a_fresh_mount() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-appimage-runner-{}", std::process::id()));
        let launcher = root.join("AppRun");
        let runner = root.join("usr/libexec/pkgdeck-host-runner");
        fs::create_dir_all(runner.parent().unwrap()).unwrap();
        crate::test_support::write_executable(
            &launcher,
            include_str!("../../../packaging/appimage/AppRun"),
        )
        .unwrap();
        crate::test_support::write_executable(
            &runner,
            b"#!/bin/sh\nprintf 'runner:%s\n' \"$APPDIR\"\n",
        )
        .unwrap();
        assert_eq!(
            appimage_launcher(&launcher),
            Some(fs::canonicalize(&launcher).unwrap())
        );
        let output = Command::new(&launcher)
            .arg("--batch-runner")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            output.stdout,
            format!("runner:{}\n", root.display()).as_bytes()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_native_batch_ignores_appimage_environment() {
        const FIXTURE: &str = "PKGDECK_TEST_APPIMAGE_BATCH";
        if let Some(root) = std::env::var_os(FIXTURE).map(PathBuf::from) {
            // Start only our fixture scripts, without a privilege prompt.
            let temporary = std::env::temp_dir()
                .canonicalize()
                .expect("temporary directory");
            assert_eq!(root.parent(), Some(temporary.as_path()));
            assert!(root
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("pkgdeck-batch-runtime-")));
            let launcher = root.join("launcher");
            let installed = root.join("installed");
            assert_eq!(
                std::env::var_os("APPIMAGE").as_deref(),
                Some(launcher.as_os_str())
            );
            set_direct_runner(Some(installed.clone()));
            let operations = [Operation::Refresh {
                backend: "apt".into(),
            }];
            for (runtime, expected) in [
                (Runtime::AppImage, &launcher),
                (Runtime::Native, &installed),
            ] {
                let host = Host::new(runtime, Default::default());
                let scope = begin(
                    &host,
                    Authorization::Polkit,
                    BatchMode::Reviewed,
                    &operations,
                    &Cancellation::default(),
                )
                .expect("the fake runner answers ready")
                .expect("the batch uses a runner");
                let marker = root.join("which");
                assert_eq!(
                    fs::read_to_string(&marker).expect("record the runner used"),
                    expected.to_string_lossy()
                );
                fs::remove_file(marker).expect("clear the trace");
                drop(scope);
            }
            return;
        }
        let root =
            std::env::temp_dir().join(format!("pkgdeck-batch-runtime-{}", std::process::id()));
        fs::create_dir_all(&root).expect("create the fixture runner directory");
        let root = root.canonicalize().expect("fixture runner directory");
        let script = r#"#!/bin/sh
IFS= read -r start || exit 1
printf '%s' "$0" > "${0%/*}/which"
printf '%s\n' '{"type":"ready","protocol":3}'
cat >/dev/null
"#;
        for name in ["launcher", "installed"] {
            crate::test_support::write_executable(root.join(name), script)
                .expect("write the fixture runner");
        }
        let output = Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "batch::tests::a_native_batch_ignores_appimage_environment",
            ])
            .env(FIXTURE, &root)
            .env("APPIMAGE", root.join("launcher"))
            .output()
            .expect("run with a fixture environment");
        fs::remove_dir_all(root).expect("remove the fixture runner directory");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn scoped_grouped_apt_write_runs_the_confirmed_targets_once() {
        use std::collections::BTreeMap;
        let script = r#"IFS= read -r start
printf '%s\n' '{"type":"ready","protocol":3}'
while IFS= read -r request; do
  printf '%s\n' '{"type":"completed","operation":0,"completion":{"code":0,"signal":null,"stdout":[100,111,110,101],"stderr":[],"truncated":false,"cancellation_deferred":false}}'
done"#;
        let operations = [
            Operation::Install(id("apt", "one")),
            Operation::Install(id("apt", "two")),
        ];
        let commands = batch_commands(&operations).unwrap();
        assert!(commands[1].is_empty());
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(script);
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, commands, &cancel)
            .unwrap()
            .unwrap();
        set_operation(0);
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let result = host
            .apt_group(
                &[
                    AptAction::Install("one:amd64".into()),
                    AptAction::Install("two:amd64".into()),
                ],
                Authorization::Polkit,
                &cancel,
            )
            .unwrap();
        assert_eq!(result.code, Some(0));
        assert_eq!(result.stdout, b"done");
        set_operation(1);
        drop(scope);
    }

    /// The APT backend itself, run through a session whose runner approves
    /// what `batch_commands` planned and logs each command it's asked for.
    #[cfg(target_os = "linux")]
    #[test]
    fn apt_updates_send_the_refresh_then_the_update_in_one_session() {
        // APT builds these commands: Linux development hosts and CI have it
        // (docs/development.md lists libapt-pkg-dev).
        use crate::engine::Backend;
        use std::collections::BTreeMap;
        let log = std::env::temp_dir().join(format!("pkgdeck-apt-session-{}", std::process::id()));
        let script = format!(
            r#"IFS= read -r start
printf '%s\n' '{{"type":"ready","protocol":3}}'
while IFS= read -r request; do
  printf '%s\n' "$request" >>'{}'
  printf '%s\n' '{{"type":"completed","operation":0,"completion":{{"code":0,"signal":null,"stdout":[],"stderr":[],"truncated":false,"cancellation_deferred":false}}}}'
done"#,
            log.display()
        );
        let session = |operations: &[Operation]| {
            let _ = fs::remove_file(&log);
            let mut child = Command::new("/bin/sh");
            child.arg("-c").arg(&script);
            let commands = batch_commands(operations).unwrap();
            let scope = fixture_session(child, operations, commands, &Cancellation::default())
                .unwrap()
                .unwrap();
            set_operation(0);
            scope
        };
        let requests = || fs::read_to_string(&log).unwrap_or_default();
        let mut apt = crate::backends::Apt::new(crate::backends::NativeTransport {
            host: Host::new(Runtime::Native, BTreeMap::new()),
            authorization: Authorization::Polkit,
        });
        let cancel = Cancellation::default();
        let all = Operation::UpgradeAll {
            backend: "apt".into(),
        };
        let scope = session(std::slice::from_ref(&all));
        apt.prepare(&all, &cancel, &mut |_| {}).unwrap();
        apt.execute(&all, &cancel, &mut |_| {}).unwrap();
        drop(scope);
        assert_eq!(
            requests(),
            "{\"type\":\"run\",\"operation\":0,\"command\":0}\n{\"type\":\"run\",\"operation\":0,\"command\":1}\n"
        );
        // Grouped updates: one refresh, then the group.
        let updates = [
            Operation::Upgrade(id("apt", "one")),
            Operation::Upgrade(id("apt", "two")),
        ];
        let scope = session(&updates);
        apt.prepare(&updates[0], &cancel, &mut |_| {}).unwrap();
        apt.execute_group(&updates, &cancel, &mut |_| {})
            .unwrap()
            .unwrap();
        drop(scope);
        assert_eq!(requests().lines().count(), 2);
        // Skipping the refresh is refused before anything runs as root.
        let scope = session(std::slice::from_ref(&all));
        assert!(apt.execute(&all, &cancel, &mut |_| {}).is_err());
        drop(scope);
        assert_eq!(requests(), "");
        let _ = fs::remove_file(&log);
    }

    #[test]
    fn an_empty_or_single_step_batch_has_no_extra_commands() {
        assert!(batch_commands(&[])
            .expect("empty batch compiles")
            .is_empty());
        assert!(lanes(&[]).is_empty());
        let one = [Operation::Remove(id("apt", "example"))];
        let commands = batch_commands(&one).expect("single removal compiles");
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].len(), 1);
        let command = &commands[0][0];
        assert_eq!(command.program, "/usr/bin/apt-get");
        assert!(command
            .args
            .ends_with(&["remove".into(), "example:amd64".into()]));
        let lanes = lanes(&one);
        assert_eq!(lanes.len(), 1);
        assert_eq!(lanes[0].as_slice(), std::slice::from_ref(&(0..1)));
    }

    #[test]
    fn apt_grouping_stops_at_other_backends_and_preserves_each_verb() {
        let operations = [
            Operation::Remove(id("apt", "one")),
            Operation::Remove(id("apt", "two")),
            Operation::Remove(id("snap", "third")),
            Operation::Upgrade(id("apt", "four")),
            Operation::Upgrade(id("apt", "five")),
            Operation::Install(id("apt", "six")),
        ];
        let commands = batch_commands(&operations).unwrap();
        assert!(commands[1].is_empty());
        assert_eq!(commands[2][0].program, "/usr/bin/snap");
        assert!(commands[4].is_empty());
        assert_eq!(commands[5][0].program, "/usr/bin/apt-get");
        assert!(commands[0][0]
            .args
            .ends_with(&["one:amd64".into(), "two:amd64".into()]));
        // One refresh before both updates.
        assert_eq!(commands[3][0], apt_command(AptAction::Refresh).unwrap());
        assert!(commands[3][1]
            .args
            .ends_with(&["four:amd64".into(), "five:amd64".into()]));
        assert_eq!(commands[0].len(), 1);
        assert_eq!(commands[5].len(), 1);
        assert_eq!(
            commands[0][0]
                .args
                .iter()
                .filter(|value| *value == "remove")
                .count(),
            1
        );
    }

    #[test]
    fn pacman_updates_run_in_one_transaction_and_nothing_else_joins_them() {
        let operations = [
            Operation::Upgrade(id("pacman", "systemd")),
            Operation::Upgrade(id("pacman", "systemd-libs")),
            Operation::Upgrade(id("pacman", "systemd-sysvcompat")),
            Operation::Install(id("pacman", "jq")),
            Operation::Install(id("pacman", "curl")),
            Operation::Upgrade(id("dnf", "other")),
            Operation::Upgrade(id("pacman", "zlib")),
            Operation::Remove(id("pacman", "one")),
            Operation::Remove(id("pacman", "two")),
        ];
        let commands = batch_commands(&operations).unwrap();
        let mut together = manager_command("pacman", "upgrade", None).unwrap();
        together
            .args
            .extend(["systemd", "systemd-libs", "systemd-sysvcompat"].map(String::from));
        assert_eq!(commands[0], [together]);
        assert!(commands[1].is_empty() && commands[2].is_empty());
        // Installs, removals, other sources and a lone update keep their own.
        for (index, commands) in commands.iter().enumerate().skip(3) {
            assert_eq!(*commands, protected_commands(&operations[index]).unwrap());
        }
        assert_eq!(
            (0..operations.len())
                .map(|index| group_end(&operations, index))
                .collect::<Vec<_>>(),
            [3, 3, 3, 4, 5, 6, 7, 8, 9]
        );
        // A name that isn't one is refused for the whole run.
        let bad = [
            Operation::Upgrade(id("pacman", "systemd")),
            Operation::Upgrade(id("pacman", "--sysroot=/")),
        ];
        assert!(batch_commands(&bad).is_err());
    }

    #[test]
    fn updates_from_two_sources_that_each_join_stay_apart() {
        let operations = [
            Operation::Upgrade(id("apt", "one")),
            Operation::Upgrade(id("pacman", "two")),
        ];
        assert_eq!(group_end(&operations, 0), 1);
    }

    #[test]
    fn managers_that_share_a_lock_share_a_lane() {
        let operations = [
            Operation::Upgrade(id("apt", "one")),
            Operation::Upgrade(id("apt", "two")),
            Operation::UpgradeAll {
                backend: "flatpak".into(),
            },
            Operation::Upgrade(id("homebrew", "jq")),
            Operation::Refresh {
                backend: "apt".into(),
            },
            Operation::Upgrade(id("homebrew-cask", "firefox")),
            Operation::Upgrade(id("rustup", "stable")),
            Operation::Upgrade(id("aur", "yay")),
            Operation::Upgrade(id("pip", "black")),
            Operation::Upgrade(id("pacman", "zlib")),
            Operation::Refresh {
                backend: "flatpak".into(),
            },
        ];
        assert_eq!(
            lanes(&operations),
            [
                vec![0..2, 4..5],
                vec![2..3, 10..11],
                vec![3..4, 5..6],
                // Every manager without a lane of its own shares one.
                vec![6..7, 8..9],
                vec![7..8, 9..10],
            ]
        );
        for backend in ["snap", "dnf", "zypper", "apk", "xbps", "nix"] {
            let refresh = Operation::Refresh {
                backend: backend.into(),
            };
            assert_eq!(lane(&refresh), backend);
        }
        assert!(lanes(&[]).is_empty());
    }

    /// Output that tells `sender` once the runner refuses something. The
    /// runner holds its state while it writes that, so whatever it reads next
    /// sees the refusal.
    struct Watched(Vec<u8>, std::sync::mpsc::Sender<()>);
    impl Write for Watched {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.extend_from_slice(bytes);
            if bytes.windows(8).any(|word| word == b"rejected") {
                let _ = self.1.send(());
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    /// Input that hands out `later` only once `ready` says so.
    struct Paced(
        Cursor<Vec<u8>>,
        std::sync::mpsc::Receiver<()>,
        Option<Vec<u8>>,
    );
    impl Read for Paced {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let count = self.0.read(buf)?;
            match self.2.take() {
                Some(later) if count == 0 => {
                    let _ = self.1.recv_timeout(Duration::from_secs(10));
                    self.0 = Cursor::new(later);
                    self.0.read(buf)
                }
                later => {
                    self.2 = later;
                    Ok(count)
                }
            }
        }
    }

    #[test]
    fn the_runner_runs_lanes_at_once_and_each_lane_in_order() {
        let operations = vec![
            Operation::Refresh {
                backend: "apt".into(),
            },
            Operation::Refresh {
                backend: "dnf".into(),
            },
            Operation::Install(id("apt", "jq")),
        ];
        let run = |operation: usize| Request::Run {
            operation,
            command: 0,
        };
        let start = || Request::Start {
            protocol: PROTOCOL,
            operations: operations.clone(),
        };
        // apt and dnf meet: each finishes only once both started.
        let (started, ready) = (std::sync::Mutex::new(0), std::sync::Condvar::new());
        let met = std::sync::Mutex::new(vec![]);
        serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[start(), run(0), run(1)])),
            &mut Vec::new(),
            |_, _| {
                let mut count = started.lock().unwrap();
                *count += 1;
                ready.notify_all();
                let (count, wait) = ready
                    .wait_timeout_while(count, Duration::from_secs(10), |count| *count < 2)
                    .unwrap();
                drop(count);
                met.lock().unwrap().push(!wait.timed_out());
                Ok(completion())
            },
        )
        .unwrap();
        assert_eq!(*met.lock().unwrap(), [true, true]);
        // A lane runs one at a time: apt's second change can't start while
        // its first runs, which only ends once the second was refused.
        let (sender, refused) = std::sync::mpsc::channel();
        let refused = std::sync::Mutex::new(refused);
        let mut output = Watched(vec![], sender);
        let recorder = Recorder::default();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[start(), run(0), run(2)])),
            &mut output,
            |command, _| {
                recorder.0.lock().unwrap().push(command.clone());
                let _ = refused
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
                Ok(completion())
            },
        );
        assert!(matches!(result, Err(ExecutionError::Invalid(_))));
        assert_eq!(recorder.calls().len(), 1);
        let output = String::from_utf8(output.0).unwrap();
        assert!(
            output.contains(
                r#"{"type":"rejected","operation":2,"reason":"command outside approved batch"}"#
            ),
            "{output}"
        );
        assert!(
            output.contains(r#"{"type":"completed","operation":0,"#),
            "{output}"
        );
        // ... and in order: once apt's second change ran, its first can't.
        let recorder = Recorder::default();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[start(), run(2), run(0)])),
            &mut Vec::new(),
            recorder.run(),
        );
        assert!(matches!(result, Err(ExecutionError::Invalid(_))));
        assert_eq!(recorder.calls().len(), 1);
    }

    #[test]
    fn after_a_command_fails_to_run_the_runner_starts_no_more() {
        let first = input(&[
            Request::Start {
                protocol: PROTOCOL,
                operations: vec![
                    Operation::Refresh {
                        backend: "apt".into(),
                    },
                    Operation::Refresh {
                        backend: "dnf".into(),
                    },
                ],
            },
            Request::Run {
                operation: 0,
                command: 0,
            },
        ]);
        // dnf's request comes in only once apt's failure was sent.
        let later = input(&[Request::Run {
            operation: 1,
            command: 0,
        }]);
        let (sender, failed) = std::sync::mpsc::channel();
        let mut output = Watched(vec![], sender);
        let recorder = Recorder::default();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Paced(Cursor::new(first), failed, Some(later)),
            &mut output,
            |command, _| {
                recorder.0.lock().unwrap().push(command.clone());
                Err(ExecutionError::Io("no such program".into()))
            },
        );
        assert!(matches!(result, Err(ExecutionError::Invalid(_))));
        assert_eq!(recorder.calls().len(), 1);
        let output = String::from_utf8(output.0).unwrap();
        assert!(
            output.contains(r#"{"type":"rejected","operation":0,"reason":"no such program"}"#),
            "{output}"
        );
        assert!(
            output.contains(
                r#"{"type":"rejected","operation":1,"reason":"command outside approved batch"}"#
            ),
            "{output}"
        );
    }

    #[test]
    fn flatpak_refs_validate_short_form_and_reject_malformed_scope() {
        let mut app = id("flatpak", "org.example.Test");
        app.architecture = "x86_64".into();
        app.reference = Some("org.example.Test/x86_64/stable".into());
        assert_eq!(flatpak_ref(&app).unwrap(), "org.example.Test/x86_64/stable");
        app.reference = Some("org.example.Other/x86_64/stable".into());
        assert!(flatpak_ref(&app).is_err());
        app.reference = Some("org.example.Test/x86_64".into());
        assert!(flatpak_ref(&app).is_err());
        app.reference = None;
        app.scope = Scope::User { uid: 1000 };
        assert!(flatpak_ref(&app).is_err());
        assert!(manager_command("unsupported", "refresh", None).is_err());
        // `snap refresh` upgrades every snap, so a refresh never maps to it.
        assert!(manager_command("snap", "refresh", None).is_err());
    }

    #[test]
    fn metadata_refreshes_of_flatpak_fwupd_and_snap_never_elevate() {
        for backend in ["flatpak", "fwupd", "snap"] {
            let refresh = Operation::Refresh {
                backend: backend.into(),
            };
            assert!(
                protected_commands(&refresh).unwrap().is_empty(),
                "{backend}"
            );
        }
        // Refreshing needs no approval, so an unattended run may do it too.
        let refreshes = UPGRADE_ONLY_BACKENDS
            .iter()
            .map(|backend| Operation::Refresh {
                backend: (*backend).into(),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            check_mode(BatchMode::UpgradeOnly { removals: false }, &refreshes),
            Ok(())
        );
    }

    #[test]
    fn protocol_rejects_malformed_followup_and_propagates_native_failure() {
        let start = Request::Start {
            protocol: PROTOCOL,
            operations: vec![Operation::Refresh {
                backend: "apt".into(),
            }],
        };
        let mut malformed = input(&[start]);
        malformed.extend_from_slice(b"not-json\n");
        let mut output = Vec::new();
        let recorder = Recorder::default();
        assert!(matches!(
            serve_protocol(
                BatchMode::Reviewed,
                &mut Cursor::new(malformed),
                &mut output,
                recorder.run()
            ),
            Err(ExecutionError::Invalid(_))
        ));
        assert!(recorder.calls().is_empty());
        assert!(matches!(
            serde_json::from_slice::<Response>(output.split(|b| *b == b'\n').next().unwrap())
                .unwrap(),
            Response::Ready { .. }
        ));

        let requests = [
            Request::Start {
                protocol: PROTOCOL,
                operations: vec![Operation::Refresh {
                    backend: "apt".into(),
                }],
            },
            Request::Run {
                operation: 0,
                command: 0,
            },
        ];
        let mut output = Vec::new();
        assert!(matches!(
            serve_protocol(
                BatchMode::Reviewed,
                &mut Cursor::new(input(&requests)),
                &mut output,
                |_, _| Err(ExecutionError::AuthorizationDenied)
            ),
            Err(ExecutionError::AuthorizationDenied)
        ));
        // The frontend hears why, for that operation.
        let replies: Vec<Response> = output
            .split(|b| *b == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice(line).unwrap())
            .collect();
        assert!(matches!(
            &replies[..],
            [
                Response::Ready { .. },
                Response::Rejected { operation: 0, .. }
            ]
        ));
    }

    #[test]
    fn session_rejects_unexpected_completion_and_oversized_ready() {
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        let mut oversized = Command::new("/bin/sh");
        // Keep the runner alive until the reader rejects the frame. A
        // coverage run may take more than a second to drain this pipe.
        oversized.arg("-c").arg(format!(
            "IFS= read -r start; printf '%{}s\\n' x; exec /bin/cat >/dev/null",
            MAX_MESSAGE + 1
        ));
        let error = fixture_session(
            oversized,
            &operations,
            commands.clone(),
            &Cancellation::default(),
        )
        .err()
        .expect("oversized authorization reply must fail the handshake");
        assert_eq!(
            error,
            ExecutionError::Helper("authorization message too large".into())
        );

        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg("IFS= read -r start; printf '%s\\n' '{\"type\":\"ready\",\"protocol\":3}'; IFS= read -r request; printf '%s\\n' '{\"type\":\"ready\",\"protocol\":3}'");
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, commands.clone(), &cancel)
            .unwrap()
            .unwrap();
        let command = &commands[0][0];
        let args = command.args.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(matches!(
            run_in_scope(Path::new(&command.program), &args, &cancel),
            Some(Err(ExecutionError::Helper(_)))
        ));
        drop(scope);
    }

    #[test]
    fn nested_batch_is_rejected_before_starting_another_runner() {
        use std::collections::BTreeMap;
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg("IFS= read -r start; printf '%s\\n' '{\"type\":\"ready\",\"protocol\":3}'; IFS= read -r request");
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, commands, &cancel)
            .unwrap()
            .unwrap();
        let host = Host::new(Runtime::Native, BTreeMap::new());
        assert!(matches!(
            begin(
                &host,
                Authorization::Polkit,
                BatchMode::Reviewed,
                &operations,
                &cancel
            ),
            Err(ExecutionError::Helper(_))
        ));
        drop(scope);
    }

    #[test]
    fn runner_fails_closed_when_ready_channel_closes_or_authorization_fails() {
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        for script in [
            "IFS= read -r start; exec 1>&-; sleep 1",
            "IFS= read -r start; exit 1",
        ] {
            let mut child = Command::new("/bin/sh");
            child.arg("-c").arg(script);
            assert!(matches!(
                fixture_session(
                    child,
                    &operations,
                    commands.clone(),
                    &Cancellation::default()
                ),
                Err(ExecutionError::AuthorizationDenied)
            ));
        }
    }

    #[test]
    fn runner_stops_before_dispatch_when_ready_cannot_be_written() {
        let start = Request::Start {
            protocol: PROTOCOL,
            operations: vec![Operation::Refresh {
                backend: "apt".into(),
            }],
        };
        let recorder = Recorder::default();
        let mut full: &mut [u8] = &mut [];
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[start])),
            &mut full,
            recorder.run(),
        );
        assert!(matches!(result, Err(ExecutionError::Io(_))));
        assert!(recorder.calls().is_empty());
    }

    /// Room for exactly the Ready frame; every later reply fails to write.
    fn ready_only() -> Vec<u8> {
        let mut ready = Vec::new();
        send(&mut ready, &Response::Ready { protocol: PROTOCOL }).unwrap();
        vec![0; ready.len()]
    }

    #[test]
    fn runner_stops_when_a_reply_cannot_be_written() {
        let refresh = || Request::Start {
            protocol: PROTOCOL,
            operations: vec![Operation::Refresh {
                backend: "apt".into(),
            }],
        };
        // The rejection of an out-of-plan request cannot be delivered.
        let recorder = Recorder::default();
        let mut buffer = ready_only();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[
                refresh(),
                Request::Run {
                    operation: 0,
                    command: 1,
                },
            ])),
            &mut &mut buffer[..],
            recorder.run(),
        );
        assert!(matches!(result, Err(ExecutionError::Io(_))));
        assert!(recorder.calls().is_empty());
        // Nor can a finished command's completion, after it ran once.
        let mut buffer = ready_only();
        let result = serve_protocol(
            BatchMode::Reviewed,
            &mut Cursor::new(input(&[
                refresh(),
                Request::Run {
                    operation: 0,
                    command: 0,
                },
            ])),
            &mut &mut buffer[..],
            recorder.run(),
        );
        assert!(matches!(result, Err(ExecutionError::Io(_))));
        assert_eq!(recorder.calls().len(), 1);
    }

    #[test]
    fn only_root_serves_the_protocol() {
        let invalid_plan = input(&[Request::Start {
            protocol: PROTOCOL,
            operations: vec![],
        }]);
        let mut input = Cursor::new(invalid_plan);
        let mut output = Vec::new();
        assert!(matches!(
            serve_as(false, BatchMode::Reviewed, &mut input, &mut output),
            Err(ExecutionError::Invalid(reason)) if reason == "host runner requires root"
        ));
        assert_eq!(input.position(), 0);
        // As root the request is read and validated before anything runs.
        assert!(matches!(
            serve_as(true, BatchMode::Reviewed, &mut input, &mut output),
            Err(ExecutionError::Invalid(reason)) if reason.contains("invalid authorization protocol")
        ));
        assert!(output.is_empty());
        // A root test process would read this process's stdin, so skip it.
        assert!(
            rustix::process::geteuid().is_root()
                || matches!(
                    serve(BatchMode::Reviewed),
                    Err(ExecutionError::Invalid(reason)) if reason == "host runner requires root"
                )
        );
    }

    #[test]
    fn approved_commands_run_with_a_fixed_system_environment() {
        let mut lines = Vec::new();
        let result = run_protected(
            &ProtectedCommand {
                program: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    "printf '%s|%s|%s' \"$PATH\" \"$LC_ALL\" \"$PWD\"".into(),
                ],
            },
            &mut |line| lines.push(line.to_owned()),
        )
        .unwrap();
        assert_eq!(result.code, Some(0));
        assert_eq!(result.stdout, format!("{SYSTEM_PATH}|C|/").as_bytes());
        assert_eq!(lines, [format!("{SYSTEM_PATH}|C|/")]);
    }

    #[test]
    fn the_wait_for_the_ready_frame_sleeps_on_a_quiet_pipe_and_wakes_for_bytes() {
        use std::io::Read;
        let (reader, writer) = rustix::pipe::pipe().expect("create the private pipe");
        let mut reader = std::fs::File::from(reader);
        crate::process::set_nonblocking(&reader, true).expect("make the pipe nonblocking");
        // Nothing to read until the byte arrives: each wait lasts its 20 ms,
        // so the waits are about as many as the time allows. Counting them
        // holds on a slow machine too, where a late byte only adds waits and
        // time alike. Three more allow for waits a signal cut short.
        let start = Instant::now();
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            rustix::io::write(&writer, b"x").expect("write to the private pipe");
            writer
        });
        let mut waits = 0u128;
        let mut byte = [0];
        loop {
            match reader.read(&mut byte) {
                Ok(_) => break,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => panic!("read the private pipe: {error}"),
            }
            wait_readable(&reader).expect("wait on the open pipe");
            waits += 1;
        }
        let allowed = start.elapsed().as_millis() / 20 + 3;
        assert!(
            waits <= allowed,
            "{waits} waits in {:?}: an empty pipe is waited on, not polled in a loop",
            start.elapsed()
        );
        let writer = late.join().expect("the writer thread ends");
        // A byte is there: every wait returns at once.
        rustix::io::write(&writer, b"x").expect("write to the private pipe");
        let start = Instant::now();
        for _ in 0..200 {
            wait_readable(&reader).expect("wait on the readable pipe");
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "200 waits on a readable pipe took {:?}",
            start.elapsed()
        );
    }

    #[test]
    fn waits_for_authorization_retry_interrupts_and_time_out() {
        assert_eq!(unless_interrupted(Ok(1)), Ok(()));
        assert_eq!(unless_interrupted(Err(rustix::io::Errno::INTR)), Ok(()));
        assert_eq!(
            unless_interrupted(Err(rustix::io::Errno::BADF)),
            Err(rustix::io::Errno::BADF)
        );
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg("IFS= read -r start; sleep 5");
        let started = Instant::now();
        assert!(matches!(
            begin_session_within(
                child.into(),
                &operations,
                batch_commands(&operations).unwrap(),
                &Cancellation::default(),
                Duration::ZERO
            ),
            Err(ExecutionError::AuthorizationDenied)
        ));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_runner_that_closes_its_input_at_once_is_a_denial() {
        // A plan larger than a pipe buffer cannot be written to a helper
        // that stopped reading.
        let operations = vec![
            Operation::Refresh {
                backend: "apt".into(),
            };
            4096
        ];
        let commands = batch_commands(&operations).unwrap();
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg("exec 0<&-; sleep 5");
        assert!(matches!(
            fixture_session(child, &operations, commands, &Cancellation::default()),
            Err(ExecutionError::AuthorizationDenied)
        ));
    }

    #[test]
    fn a_runner_that_stops_reading_requests_fails_the_command() {
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        let mut child = Command::new("/bin/sh");
        child.arg("-c").arg(
            "IFS= read -r start; exec 0<&-; printf '%s\\n' '{\"type\":\"ready\",\"protocol\":3}'; sleep 5",
        );
        let cancel = Cancellation::default();
        let scope = fixture_session(child, &operations, commands.clone(), &cancel)
            .unwrap()
            .unwrap();
        set_operation(0);
        let command = &commands[0][0];
        let args = command.args.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(matches!(
            run_in_scope(Path::new(&command.program), &args, &cancel),
            Some(Err(ExecutionError::Helper(_)))
        ));
        drop(scope);
    }

    #[test]
    fn runner_commands_start_the_runner_through_the_authorization_prompt() {
        use std::collections::BTreeMap;
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let runner = PathBuf::from("/opt/pkgdeck/libexec/pkgdeck-host-runner");
        assert!(
            runner_command(&host, Authorization::Polkit, BatchMode::Reviewed, None)
                .unwrap()
                .is_none()
        );
        let args = |command: &Launch| {
            command
                .args()
                .into_iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let command = runner_command(
            &host,
            Authorization::Polkit,
            BatchMode::Reviewed,
            Some((runner.clone(), true)),
        )
        .unwrap()
        .unwrap();
        assert_eq!(command.program(), "/usr/bin/pkexec");
        assert_eq!(
            args(&command),
            [
                "--disable-internal-agent",
                "/opt/pkgdeck/libexec/pkgdeck-host-runner",
                "--batch-runner"
            ]
        );
        let command = runner_command(
            &host,
            Authorization::SudoNonInteractive,
            BatchMode::Reviewed,
            Some((runner, false)),
        )
        .unwrap()
        .unwrap();
        assert_eq!(command.program(), "/usr/bin/sudo");
        assert_eq!(
            args(&command),
            ["-n", "--", "/opt/pkgdeck/libexec/pkgdeck-host-runner"]
        );
        // Outside Flatpak an AppImage without its launcher has no packaged
        // runner beside the executable either.
        // (Inside a real AppImage its launcher would be used instead.)
        let appimage = Host::new(Runtime::AppImage, BTreeMap::new());
        let refresh = [Operation::Refresh {
            backend: "apt".into(),
        }];
        assert!(
            std::env::var_os("APPIMAGE").is_some()
                || begin(
                    &appimage,
                    Authorization::Polkit,
                    BatchMode::Reviewed,
                    &refresh,
                    &Cancellation::default()
                )
                .unwrap()
                .is_none()
        );
        assert_eq!(
            find_runner(Runtime::AppImage, Path::new("/nonexistent/bin/pkd"), ""),
            None
        );
    }

    #[test]
    fn cask_updates_move_next_to_the_first_and_join_as_one_run() {
        let update = |backend: &str, name: &str| {
            Operation::Upgrade(PackageId {
                backend: backend.into(),
                name: name.into(),
                architecture: "fixture".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            })
        };
        let (cask, formula, other) = ("homebrew-cask", "homebrew", "flatpak");
        let operations = [
            update(other, "a"),
            update(cask, "b"),
            update(formula, "c"),
            update(cask, "d"),
            update(other, "e"),
            update(cask, "f"),
        ];
        assert_eq!(cask_updates_together(&operations), [0, 1, 3, 5, 2, 4]);
        assert_eq!(cask_updates_together(&operations[..1]), [0]);
        assert!(cask_updates_together(&[]).is_empty());
        let together = [1, 3, 5, 0, 2, 4].map(|at| operations[at].clone());
        assert_eq!(
            join_cask_updates(&together, lanes(&together)),
            [vec![0..3, 4..5], vec![3..4, 5..6]]
        );
        // A cask's install or removal stays apart: only updates report each.
        let install = Operation::Install(PackageId {
            backend: cask.into(),
            name: "g".into(),
            architecture: "fixture".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        });
        let mixed = [update(cask, "b"), install, update(cask, "d")];
        assert_eq!(cask_updates_together(&mixed), [0, 2, 1]);
        assert_eq!(
            join_cask_updates(&mixed, lanes(&mixed)),
            [vec![0..1, 1..2, 2..3]]
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_found_runner_starts_and_a_missing_one_refuses_unattended_batches() {
        let refresh = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = || batch_commands(&refresh).unwrap();
        let cancel = Cancellation::default();
        let upgrade_only = BatchMode::UpgradeOnly { removals: false };
        // A bridge that exits at once: the runner never says it is ready.
        let mut flatpak = Host::new(Runtime::Flatpak, Default::default());
        flatpak.set_bridge_for_tests(Path::new("/usr/bin/true"));
        let runner = PathBuf::from("/opt/pkgdeck/libexec/pkgdeck-host-runner");
        assert!(start_runner(
            &flatpak,
            Authorization::Polkit,
            upgrade_only,
            Some((runner, false)),
            &refresh,
            commands(),
            &cancel,
        )
        .is_err());
        assert!(SESSION.with(|cell| cell.borrow().is_none()));
        let native = Host::new(Runtime::Native, Default::default());
        assert!(matches!(
            start_runner(
                &native,
                Authorization::Polkit,
                upgrade_only,
                None,
                &refresh,
                commands(),
                &cancel,
            ),
            Err(ExecutionError::Disabled(reason)) if reason.contains("system helper")
        ));
        assert!(start_runner(
            &native,
            Authorization::Polkit,
            BatchMode::Reviewed,
            None,
            &refresh,
            commands(),
            &cancel,
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn a_runner_that_does_not_start_or_answers_garbage_fails_the_helper() {
        let operations = [Operation::Refresh {
            backend: "apt".into(),
        }];
        let commands = batch_commands(&operations).unwrap();
        let missing = Command::new("/nonexistent/pkgdeck-runner");
        assert!(matches!(
            fixture_session(
                missing,
                &operations,
                commands.clone(),
                &Cancellation::default()
            ),
            Err(ExecutionError::Helper(_))
        ));
        let mut garbage = Command::new("/bin/sh");
        garbage
            .arg("-c")
            .arg("IFS= read -r start; printf 'not json\\n'; sleep 1");
        assert!(matches!(
            fixture_session(garbage, &operations, commands, &Cancellation::default()),
            Err(ExecutionError::Helper(_))
        ));
    }

    #[test]
    fn a_reply_nobody_waits_for_is_dropped() {
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer
            .write_all(b"{\"type\":\"completed\",\"operation\":7,\"completion\":{\"code\":0,\"signal\":null,\"stdout\":[],\"stderr\":[],\"truncated\":false,\"cancellation_deferred\":false}}\n")
            .unwrap();
        drop(writer);
        let replies = SharedReplies::default();
        read_replies(reader, std::sync::Arc::clone(&replies));
        let replies = replies.lock().unwrap();
        assert!(replies.closed);
        assert!(replies.waiting.is_empty());
    }

    #[test]
    fn a_joined_apt_change_with_a_bad_package_builds_no_command() {
        let user = PackageId {
            scope: Scope::User { uid: 1000 },
            ..id("apt", "two")
        };
        assert_eq!(
            group_commands(&[
                Operation::Install(id("apt", "one")),
                Operation::Install(user),
            ]),
            Err(invalid("invalid system package identity"))
        );
    }

    #[test]
    fn an_appimage_runs_its_own_launcher_as_the_runner() {
        let host = Host::new(Runtime::AppImage, Default::default());
        let launcher = PathBuf::from("/tmp/.mount_pkgdeck/AppRun");
        assert_eq!(
            choose_runner(&host, BatchMode::Reviewed, Some(launcher.clone())),
            Some((launcher, true))
        );
    }
}
