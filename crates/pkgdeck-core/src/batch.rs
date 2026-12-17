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
use crate::host::SYSTEM_PATH;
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
/// Every independent manager gets its own lane so multi-source batches run
/// concurrently.
pub fn lane(operation: &Operation) -> &str {
    match operation.backend() {
        // AUR helpers build, then install through pacman.
        "pacman" | "aur" => "pacman",
        // One Homebrew lock covers formulae and casks.
        "homebrew" | "homebrew-cask" => "homebrew",
        other => other,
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
    let mut output = child.stdout.take().expect("piped stdout");
    if let Err(error) = send(
        &mut input,
        &Request::Start {
            protocol: PROTOCOL,
            operations: operations.to_vec(),
        },
    ) {
        return Err(authorization_start_error(child, error));
    }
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
struct Approved<'a> {
    next: Vec<usize>,
    /// The last operation each lane started, while it's running.
    lanes: std::collections::BTreeMap<&'a str, (usize, bool)>,
    /// Why a command couldn't run; no more start after one.
    failed: Option<ExecutionError>,
}
impl<'a> Approved<'a> {
    fn start(
        &mut self,
        commands: &[Vec<ProtectedCommand>],
        key: &'a str,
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
#[path = "batch_tests.rs"]
mod tests;
