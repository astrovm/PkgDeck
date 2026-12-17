//! Synchronous orchestration for use on a frontend worker. No shell or UI dependencies.
use crate::{
    host::{Authorization, Host},
    package::*,
    process::{Cancellation, ExecutionError},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Condvar, Mutex,
    },
};

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub struct BackendFailure {
    pub backend: String,
    pub error: EngineError,
}

#[derive(Clone, Copy)]
enum PackageQuery<'a> {
    Installed,
    Removal,
    Search(&'a str),
    Lookup(&'a str),
}
impl<'a> PackageQuery<'a> {
    fn from_search(query: Option<&'a str>) -> Self {
        query.map_or(Self::Installed, Self::Search)
    }
}

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub enum EngineError {
    UnknownBackend(String),
    DuplicateBackend(String),
    Unavailable {
        backend: String,
        reason: String,
    },
    Unsupported {
        backend: String,
        capability: Capability,
    },
    InvalidResponse {
        backend: String,
        reason: String,
    },
    /// PkgDeck stopped the change itself, before the source ran it, or
    /// found it didn't finish and says why in its own words. The refusal
    /// holds no text a tool printed: Activity keeps it as it is.
    Refused {
        backend: String,
        refusal: Refusal,
    },
    NotFound,
    Ambiguous(Vec<PackageId>),
    Incomplete(Vec<BackendFailure>),
    Cancelled,
    Execution(ExecutionError),
}
impl EngineError {
    /// Whether the change itself caused this error, so trying it again at
    /// the same version would fail the same way: its command failed or
    /// crashed, its source answered something PkgDeck can't use, or PkgDeck
    /// explained why it can't make it. A cancel, a password prompt, the
    /// system helper, a busy lock, a repository out of reach, PkgDeck running
    /// as root, an I/O error,
    /// a command stopped from outside or a change PkgDeck only held back
    /// says nothing about the package.
    pub fn blames_change(&self) -> bool {
        match self {
            Self::Refused { refusal, .. } => match refusal {
                Refusal::Explained(_) => true,
                Refusal::PartnerFailed { blamed } => *blamed,
                Refusal::PlanChanged
                | Refusal::CleanupChanged
                | Refusal::NotUnattended
                | Refusal::NeedsReview
                | Refusal::Building => false,
            },
            Self::Execution(error) => match error {
                ExecutionError::Failed(completion) => {
                    completion.signal.is_none() || completion.crashed()
                }
                ExecutionError::Invalid(_) => true,
                ExecutionError::Io(_)
                | ExecutionError::Disabled(_)
                | ExecutionError::Helper(_)
                | ExecutionError::Cancelled
                | ExecutionError::TimedOut
                | ExecutionError::AuthorizationCancelled
                | ExecutionError::AuthorizationDenied
                | ExecutionError::LockBusy
                | ExecutionError::Unreachable(_)
                | ExecutionError::RunsAsRoot
                | ExecutionError::Interrupted => false,
            },
            Self::Unsupported { .. }
            | Self::InvalidResponse { .. }
            | Self::NotFound
            | Self::Ambiguous(_) => true,
            Self::UnknownBackend(_)
            | Self::DuplicateBackend(_)
            | Self::Unavailable { .. }
            | Self::Incomplete(_)
            | Self::Cancelled => false,
        }
    }
}
impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownBackend(id) => write!(f, "unknown backend: {id}"),
            Self::DuplicateBackend(id) => write!(f, "duplicate backend: {id}"),
            Self::Unavailable { backend, reason } => {
                write!(f, "{backend} is unavailable: {reason}")
            }
            Self::Unsupported {
                backend,
                capability,
            } => write!(f, "{backend} does not support {capability:?}"),
            Self::InvalidResponse { backend, reason } => {
                write!(f, "invalid response from {backend}: {reason}")
            }
            Self::Refused { refusal, .. } => refusal.fmt(f),
            Self::NotFound => f.write_str("no package matches the selection"),
            Self::Ambiguous(ids) => write!(
                f,
                "{} packages match; select a backend, architecture, or scope",
                ids.len()
            ),
            Self::Incomplete(errors) => write!(
                f,
                "selection is incomplete: {} backend queries failed",
                errors.len()
            ),
            Self::Cancelled => f.write_str("operation cancelled"),
            Self::Execution(error) => error.fmt(f),
        }
    }
}
/// Why PkgDeck stopped a change. Each one is a sentence people can read.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
#[serde(from = "RefusalJson", into = "RefusalJson")]
pub enum Refusal {
    /// The source would now do something other than what was reviewed.
    PlanChanged,
    /// The cleanup task changed or expired since it was reviewed.
    CleanupChanged,
    /// Automatic updates never touch this source.
    NotUnattended,
    /// Automatic updates touch this source, but not this change.
    NeedsReview,
    /// A change that has to run together with this one failed its check.
    /// `blamed` when that failure blames the partner itself (see
    /// [`EngineError::blames_change`]), so this one fails with it.
    PartnerFailed { blamed: bool },
    /// A build that may use what the cleanup task removes is running.
    Building,
    /// PkgDeck's own explanation, already a full sentence.
    Explained(String),
}
/// [`Refusal`] in `pkd --json`, the shape schema version 1 gave it. A
/// partner's blame only decides what PkgDeck remembers as failed, so it
/// stays out: `"PartnerFailed"` reads back as not blamed.
#[derive(serde::Serialize, serde::Deserialize)]
enum RefusalJson {
    PlanChanged,
    CleanupChanged,
    NotUnattended,
    NeedsReview,
    PartnerFailed,
    Building,
    Explained(String),
}
impl From<Refusal> for RefusalJson {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::PlanChanged => Self::PlanChanged,
            Refusal::CleanupChanged => Self::CleanupChanged,
            Refusal::NotUnattended => Self::NotUnattended,
            Refusal::NeedsReview => Self::NeedsReview,
            Refusal::PartnerFailed { .. } => Self::PartnerFailed,
            Refusal::Building => Self::Building,
            Refusal::Explained(sentence) => Self::Explained(sentence),
        }
    }
}
impl From<RefusalJson> for Refusal {
    fn from(refusal: RefusalJson) -> Self {
        match refusal {
            RefusalJson::PlanChanged => Self::PlanChanged,
            RefusalJson::CleanupChanged => Self::CleanupChanged,
            RefusalJson::NotUnattended => Self::NotUnattended,
            RefusalJson::NeedsReview => Self::NeedsReview,
            RefusalJson::PartnerFailed => Self::PartnerFailed { blamed: false },
            RefusalJson::Building => Self::Building,
            RefusalJson::Explained(sentence) => Self::Explained(sentence),
        }
    }
}
impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::PlanChanged => "The planned changes are different now. Review them again.",
            Self::CleanupChanged => {
                "This cleanup task changed or expired. Reload and review it again."
            }
            Self::NotUnattended => "This source is never updated automatically.",
            Self::NeedsReview => "Automatic updates don't make this change. Start it yourself.",
            Self::PartnerFailed { .. } => {
                "Another change that runs together with this one could not be checked. Review them again."
            }
            Self::Building => "Something that uses it is being built. Clean again when it finishes.",
            Self::Explained(sentence) => sentence,
        })
    }
}
impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Execution(error) => Some(error),
            _ => None,
        }
    }
}
impl From<ExecutionError> for EngineError {
    fn from(error: ExecutionError) -> Self {
        match error {
            ExecutionError::Cancelled => Self::Cancelled,
            error => Self::Execution(error),
        }
    }
}

/// One in-flight update check. Formulae and casks both ask for `brew update`;
/// the first runs it and the other waits, then both see the same result.
struct IndexRefresh {
    started: bool,
    finished: bool,
    error: Option<EngineError>,
}
static UPDATE_CHECKS: Mutex<BTreeMap<u64, IndexRefresh>> = Mutex::new(BTreeMap::new());
static UPDATE_CHECK_TURN: Condvar = Condvar::new();
static NEXT_UPDATE_CHECK: AtomicU64 = AtomicU64::new(1);

/// Nothing panics while it holds the checks, so the lock is never poisoned.
fn update_checks() -> std::sync::MutexGuard<'static, BTreeMap<u64, IndexRefresh>> {
    UPDATE_CHECKS.lock().expect("update checks never panic")
}
/// How long a read waits before its second try.
const READ_AGAIN_AFTER: std::time::Duration =
    std::time::Duration::from_millis(if cfg!(test) { 10 } else { 1500 });
/// A read the manager refused for a moment, because it was busy or exited
/// with an error, gets a second try before its source is shown as broken.
/// Timeouts aren't tried again, since that would double a long wait.
pub(crate) fn read_again_once<T>(
    cancel: &Cancellation,
    read: impl FnMut() -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    read_again_once_with(cancel, read, std::time::Instant::now, std::thread::sleep)
}

fn read_again_once_with<T>(
    cancel: &Cancellation,
    mut read: impl FnMut() -> Result<T, EngineError>,
    mut now: impl FnMut() -> std::time::Instant,
    mut wait: impl FnMut(std::time::Duration),
) -> Result<T, EngineError> {
    match read() {
        Err(EngineError::Execution(ExecutionError::Failed(result))) if result.code == Some(127) => {
            Err(EngineError::Execution(ExecutionError::Failed(result)))
        }
        Err(EngineError::Execution(ExecutionError::Failed(_) | ExecutionError::LockBusy)) => {
            let wake = now() + READ_AGAIN_AFTER;
            while now() < wake {
                if cancel.requested() {
                    return Err(EngineError::Cancelled);
                }
                wait(std::time::Duration::from_millis(10));
            }
            read()
        }
        other => other,
    }
}
pub(crate) fn begin_update_check_token() -> u64 {
    let token = NEXT_UPDATE_CHECK.fetch_add(1, Ordering::Relaxed);
    update_checks().insert(
        token,
        IndexRefresh {
            started: false,
            finished: false,
            error: None,
        },
    );
    token
}
pub(crate) fn end_update_check_token(token: u64) {
    update_checks().remove(&token);
}
/// Run `refresh` once for `token`. A second caller with the same token waits
/// and returns the first result, so two backends cannot fetch twice. If the
/// runner stops early, the waiter still wakes.
pub(crate) fn once_per_check(
    token: u64,
    refresh: impl FnOnce() -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    loop {
        let mut checks = update_checks();
        let Some(gate) = checks.get_mut(&token) else {
            return Ok(());
        };
        if gate.finished {
            return match gate.error.clone() {
                Some(error) => Err(error),
                None => Ok(()),
            };
        }
        if gate.started {
            drop(
                UPDATE_CHECK_TURN
                    .wait(checks)
                    .expect("update checks never panic"),
            );
            continue;
        }
        gate.started = true;
        drop(checks);
        // Drop publishes the outcome, including when `refresh` panics, so the
        // waiter cannot sit on the condvar forever.
        let mut finish = CheckFinish {
            token,
            outcome: None,
        };
        let result = refresh();
        finish.outcome = Some(result.clone());
        return result;
    }
}
struct CheckFinish {
    token: u64,
    outcome: Option<Result<(), EngineError>>,
}
impl Drop for CheckFinish {
    fn drop(&mut self) {
        let error = match self.outcome.take() {
            Some(Ok(())) => None,
            Some(Err(error)) => Some(error),
            None => Some(EngineError::Execution(ExecutionError::Invalid(
                "update check stopped before it finished".into(),
            ))),
        };
        if let Some(gate) = update_checks().get_mut(&self.token) {
            gate.finished = true;
            gate.error = error;
        }
        UPDATE_CHECK_TURN.notify_all();
    }
}

/// Implementations use documented APIs/structured output and the host boundary for commands.
/// Cancellation must be propagated to reads; native writes retain their deferred-cancel semantics.
pub trait Backend: Send {
    fn id(&self) -> &str;
    fn capabilities(&self) -> &[Capability];
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError>;
    fn search(
        &mut self,
        _query: &str,
        _cancel: &Cancellation,
    ) -> Result<Vec<Package>, EngineError> {
        Err(self.unsupported(Capability::Search))
    }
    fn installed(&mut self, _cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Err(self.unsupported(Capability::Installed))
    }
    /// Installed identities for removal need no upgrade verification.
    fn installed_for_removal(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<Vec<Package>, EngineError> {
        self.installed(cancel)
    }
    /// Join an update check. Backends that share one refresh (Homebrew
    /// formulae and casks share `brew update`) keep `token` until the check
    /// ends. `None` is every other query, which must not fetch.
    fn arm_update_check(&mut self, _token: Option<u64>) {}
    /// How many hours old a new release must be before this source installs
    /// it, for managers that can limit that themselves. 0 is no limit.
    fn set_release_age(&mut self, _hours: u32) {}
    /// Offer what a search finds wherever it could go, not only where it's
    /// set up already. Only someone choosing from a list wants that: a name
    /// typed into `pkd install` must still find one thing.
    fn offer_everywhere(&mut self) {}
    /// Whether this source's own list leaves out releases that are too new,
    /// so PkgDeck has nothing to hold back. Checked only while a wait is on.
    fn limits_release_age(&mut self, _cancel: &Cancellation) -> bool {
        false
    }
    /// Whether update checks need an explicit metadata refresh. This is a
    /// cheap declaration: non-participants are not detected just to refresh.
    fn has_update_index(&self) -> bool {
        false
    }
    /// Refresh metadata before an update check lists installed packages.
    /// Listing Homebrew sets `HOMEBREW_NO_AUTO_UPDATE`, and its `outdated`
    /// flag is computed from the local tap, so a new cask stays invisible
    /// until something runs `brew update`. Armed Homebrew backends do that
    /// once per check. Everything else leaves lists as they are.
    fn refresh_update_index(&mut self, _cancel: &Cancellation) -> Result<(), EngineError> {
        Ok(())
    }
    /// Refresh the package lists without asking for a password, where the
    /// system has a way: PackageKit for APT, Pacman and Zypper, DNF's own
    /// cache for the user. `Ok(false)` leaves it to [`Operation::Refresh`],
    /// which may need one.
    fn refresh_without_password(&mut self, _cancel: &Cancellation) -> Result<bool, EngineError> {
        Ok(false)
    }
    /// Run before `operation`'s checks: APT refreshes the system's lists
    /// before an update, so the reviewed plan is checked against them.
    fn prepare(
        &mut self,
        _operation: &Operation,
        _cancel: &Cancellation,
        _progress: &mut dyn FnMut(Progress),
    ) -> Result<(), EngineError> {
        Ok(())
    }
    /// Failures from skipped portions of the most recent successful search or
    /// installed query. These accompany usable rows, but prevent the source
    /// from being treated as complete. Cached queries must retain their errors.
    fn query_errors(&self) -> Vec<EngineError> {
        vec![]
    }
    /// Cheap, local check used by exact-name lookups: `false` only when no
    /// package or reference of this backend can ever be called `name` (for
    /// example a Flatpak app id always contains a dot). Never runs commands.
    fn may_have(&self, _name: &str) -> bool {
        true
    }
    /// Exact-name lookup can avoid enumerating an entire inventory. The
    /// default retains each manager's existing search behavior.
    fn lookup(&mut self, name: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.search(name, cancel)
    }
    fn details(
        &mut self,
        _id: &PackageId,
        _cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        Err(self.unsupported(Capability::Details))
    }
    fn cleanup(&mut self, _cancel: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        Err(self.unsupported(Capability::Clean))
    }
    fn cleanup_report(&mut self, cancel: &Cancellation) -> CleanupReport {
        match self.cleanup(cancel) {
            Ok(items) => CleanupReport {
                items,
                failures: vec![],
            },
            Err(error) => CleanupReport {
                items: vec![],
                failures: vec![BackendFailure {
                    backend: self.id().into(),
                    error,
                }],
            },
        }
    }
    fn cleanup_plan(
        &mut self,
        id: &CleanupId,
        cancel: &Cancellation,
    ) -> Result<CleanupItem, EngineError> {
        self.cleanup(cancel)?
            .into_iter()
            .find(|item| item.id == *id)
            .ok_or(EngineError::NotFound)
    }
    /// Whether `current`, a fresh plan for a task reviewed as `reviewed`,
    /// may still run. By default only the same plan may; a backend can also
    /// allow one that removes only part of what was reviewed.
    fn cleanup_still_reviewed(&self, reviewed: &CleanupItem, current: &CleanupItem) -> bool {
        reviewed == current
    }
    /// Whether nothing the `reviewed` task would remove is left, now that
    /// it isn't offered anymore. Then it is already done. By default a task
    /// goes away only once there is nothing left for it.
    fn cleanup_gone(&self, _reviewed: &CleanupItem) -> bool {
        true
    }
    fn apt_upgrade_plan(&mut self, _cancel: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
        Err(self.unsupported(Capability::Upgrade))
    }
    /// Optional native plan. `None` means the manager cannot provide a
    /// reliable preview for this operation.
    fn operation_plan(
        &mut self,
        _operation: &Operation,
        _cancel: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        Ok(None)
    }
    fn execute(
        &mut self,
        operation: &Operation,
        _cancel: &Cancellation,
        _progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        Err(self.unsupported(operation.capability()))
    }
    /// Updates that have to join `operations`, a run of this manager's
    /// updates: installed packages that need the exact version one of them
    /// replaces. Most managers update those on their own.
    fn lockstep(
        &mut self,
        _operations: &[Operation],
        _cancel: &Cancellation,
    ) -> Result<Vec<Operation>, EngineError> {
        Ok(vec![])
    }
    /// A manager may combine exact same-verb selections in one native write.
    fn execute_group(
        &mut self,
        _operations: &[Operation],
        _cancel: &Cancellation,
        _progress: &mut dyn FnMut(Progress),
    ) -> Option<Result<Vec<OperationOutcome>, EngineError>> {
        None
    }
    /// Runs `operations` together and says how each one went. In a
    /// transaction, [`Self::execute_group`], they all go the same way; a
    /// manager that carries on after one fails answers for each itself.
    fn execute_joined(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Option<Vec<Result<OperationOutcome, EngineError>>> {
        let grouped = self.execute_group(operations, cancel, progress)?;
        Some(match grouped {
            Ok(outcomes) => vec![Ok(outcomes[0].clone()); operations.len()],
            Err(error) => vec![Err(error); operations.len()],
        })
    }
    fn unsupported(&self, capability: Capability) -> EngineError {
        EngineError::Unsupported {
            backend: self.id().into(),
            capability,
        }
    }
}

#[derive(serde::Serialize, Clone, Debug, Default, Eq, PartialEq)]
pub struct CleanupReport {
    pub items: Vec<CleanupItem>,
    pub failures: Vec<BackendFailure>,
}

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub struct Source {
    pub backend: String,
    pub capabilities: Vec<Capability>,
    pub availability: Result<Availability, EngineError>,
}

#[derive(serde::Serialize, Clone, Debug, Default, Eq, PartialEq)]
pub struct PackageReport {
    pub packages: Vec<Package>,
    pub failures: Vec<BackendFailure>,
    /// Backends whose query completed successfully, including empty results.
    #[serde(default)]
    pub successful_sources: Vec<String>,
}
impl PackageReport {
    /// Never selects across an unqueried/failed source or collapses same-name packages.
    pub fn select(&self, selector: &Selector) -> Result<PackageId, EngineError> {
        self.check_failures(selector)?;
        Self::decide(self.matches(selector).map(|p| &p.id).cloned().collect())
    }

    /// Selection for a name typed without `--from`. Registry sources (npm,
    /// Cargo, pipx, …) answer every valid name with an unverified install
    /// offer, so they must not make a catalog match ambiguous: packages a
    /// source confirmed (installed, or listed with a version) win, and an
    /// offer is chosen only when it is the single possibility. With
    /// `offers` false, offers never count, which suits reads such as
    /// details. Several offers and nothing confirmed is `NotFound`; see
    /// [`offer_sources`](Self::offer_sources) for what could still be tried.
    /// A pinned backend behaves exactly like [`select`](Self::select).
    pub fn select_confirmed(
        &self,
        selector: &Selector,
        offers: bool,
    ) -> Result<PackageId, EngineError> {
        if selector.backend.is_some() {
            return self.select(selector);
        }
        self.check_failures(selector)?;
        let (unverified, confirmed): (Vec<&Package>, Vec<&Package>) = self
            .matches(selector)
            .partition(|package| unverified_search_offer(package));
        if !confirmed.is_empty() {
            return Self::decide(confirmed.iter().map(|p| p.id.clone()).collect());
        }
        match unverified.as_slice() {
            [one] if offers => Ok(one.id.clone()),
            _ => Err(EngineError::NotFound),
        }
    }

    /// Sorted, distinct backends that only offered to try installing this
    /// exact name, without confirming that it exists.
    pub fn offer_sources(&self, selector: &Selector) -> Vec<String> {
        self.matches(selector)
            .filter(|package| unverified_search_offer(package))
            .map(|package| package.id.backend.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    fn matches<'a>(&'a self, selector: &'a Selector) -> impl Iterator<Item = &'a Package> + 'a {
        self.packages.iter().filter(move |p| {
            let id = &p.id;
            (id.name == selector.name || id.reference.as_deref() == Some(selector.name.as_str()))
                && selector.backend.as_ref().is_none_or(|b| b == &id.backend)
                && selector
                    .architecture
                    .as_ref()
                    .is_none_or(|a| a == &id.architecture)
                && selector.scope.as_ref().is_none_or(|s| s == &id.scope)
        })
    }

    fn decide(matches: BTreeSet<PackageId>) -> Result<PackageId, EngineError> {
        match matches.len() {
            0 => Err(EngineError::NotFound),
            1 => Ok(matches.into_iter().next().expect("one match")),
            _ => Err(EngineError::Ambiguous(matches.into_iter().collect())),
        }
    }

    fn check_failures(&self, selector: &Selector) -> Result<(), EngineError> {
        let failures: Vec<_> = self
            .failures
            .iter()
            .filter(|failure| {
                selector
                    .backend
                    .as_ref()
                    .is_none_or(|backend| backend == &failure.backend)
            })
            .cloned()
            .collect();
        if failures.is_empty() {
            Ok(())
        } else {
            Err(EngineError::Incomplete(failures))
        }
    }

    fn record(
        &mut self,
        id: String,
        result: Result<(Vec<Package>, Vec<EngineError>), EngineError>,
    ) {
        match result {
            Ok((packages, errors)) => {
                self.packages.extend(packages);
                if errors.is_empty() {
                    self.successful_sources.push(id.clone());
                }
                self.failures
                    .extend(errors.into_iter().map(|error| BackendFailure {
                        backend: id.clone(),
                        error,
                    }));
            }
            Err(error) => self.failures.push(BackendFailure { backend: id, error }),
        }
    }
}

#[derive(serde::Serialize, Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// Dispatch started, including availability/capability checks; not proof of a write.
    Started(Operation),
    Progress {
        operation: Operation,
        progress: Progress,
    },
    Finished {
        operation: Operation,
        result: Result<OperationOutcome, EngineError>,
    },
}

/// How many lanes of a batch run at once (see [`crate::batch::lanes`]):
/// enough to overlap network-bound managers and tools without swamping a disk.
const LANES_AT_ONCE: usize = 6;

#[derive(Default)]
pub struct Engine {
    backends: BTreeMap<String, Box<dyn Backend>>,
    /// Successful detections, noted by [`native_engine`](crate::backends::native_engine)
    /// (and friends) or learned by a query, so later queries on the same
    /// engine skip their own round. Failed detections are never cached: the
    /// next query retries them. Frontends reuse an engine only briefly.
    detected: BTreeMap<String, Availability>,
    /// Sources registered without a probe that drop out silently once
    /// detection finds them missing, as if never registered.
    optional: BTreeSet<String>,
    cleanup_plans: BTreeMap<CleanupId, CleanupItem>,
    apt_upgrade_plan: Option<AptUpgradePlan>,
    operation_plan: Option<TransactionPlan>,
    batch_authorization: Option<(Host, Authorization)>,
    batch_mode: crate::batch::BatchMode,
    unattended: bool,
    joins_cask_updates: bool,
    release_watch: Option<crate::release_wait::ReleaseWatch>,
}
/// Whether `backend` has packages at all. Sources that only clean, such as
/// developer caches, stay out of searches and installed lists; a package
/// manager missing one of those still reports it as unsupported.
fn lists_packages(backend: &dyn Backend) -> bool {
    backend
        .capabilities()
        .iter()
        .any(|capability| *capability != Capability::Clean)
}
/// Whether an exact-name lookup should ask `backend`. A source that can't
/// search, such as macOS Updates, holds no name to look up.
fn can_look_up(backend: &dyn Backend, name: &str) -> bool {
    backend.capabilities().contains(&Capability::Search) && backend.may_have(name)
}
impl Engine {
    /// Native engines use one trusted runner for the protected part of a
    /// confirmed batch when it is installed by the host package.
    pub fn enable_batch_authorization(&mut self, host: Host, authorization: Authorization) {
        self.batch_authorization = Some((host, authorization));
    }
    /// Run batches through an upgrade-only runner, for unattended updates
    /// under a saved approval: no password prompt, and nothing but
    /// refreshes and full upgrades of system managers.
    pub fn set_batch_mode(&mut self, mode: crate::batch::BatchMode) {
        self.batch_mode = mode;
    }
    /// Nobody is watching: refuse sources that would ask for a password or
    /// need someone there (see [`crate::unattended::Unattended::Never`]).
    pub fn set_unattended(&mut self, unattended: bool) {
        self.unattended = unattended;
    }
    /// Wait for new releases: managers get their own limit, and installed
    /// lists mark what's still too new in every other source.
    pub fn set_release_watch(&mut self, watch: crate::release_wait::ReleaseWatch) {
        for (id, backend) in &mut self.backends {
            let hours = if watch.wait().applies_to(id) {
                watch.wait().hours
            } else {
                0
            };
            backend.set_release_age(hours);
        }
        self.release_watch = Some(watch);
    }
    /// See [`Backend::offer_everywhere`].
    pub fn offer_everywhere(&mut self) {
        for backend in self.backends.values_mut() {
            backend.offer_everywhere();
        }
    }
    /// Someone is here to answer one password dialog for all of a batch's
    /// cask updates: run them with one `brew` (see
    /// [`crate::batch::join_cask_updates`]).
    pub fn set_joins_cask_updates(&mut self, joins: bool) {
        self.joins_cask_updates = joins;
    }
    /// Simulate the host APT solver before asking the user to approve a full update.
    pub fn plan_apt_upgrade(
        &mut self,
        cancel: &Cancellation,
    ) -> Result<AptUpgradePlan, EngineError> {
        self.apt_upgrade_plan = None;
        let plan = self
            .ready("apt", Capability::Upgrade, cancel)?
            .apt_upgrade_plan(cancel)?;
        self.apt_upgrade_plan = Some(plan.clone());
        Ok(plan)
    }

    /// Transfer an approved plan to a fresh worker engine. It is always
    /// re-simulated there, before authorization or any APT write.
    pub fn remember_apt_upgrade_plan(&mut self, plan: AptUpgradePlan) {
        self.apt_upgrade_plan = Some(plan);
    }
    pub fn plan_operation(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        self.operation_plan = None;
        let plan = self
            .ready(operation.backend(), operation.capability(), cancel)?
            .operation_plan(operation, cancel)?;
        if plan
            .as_ref()
            .is_some_and(|plan| &plan.operation != operation)
        {
            return Err(EngineError::InvalidResponse {
                backend: operation.backend().into(),
                reason: "native preview targeted a different operation".into(),
            });
        }
        self.operation_plan = plan.clone();
        Ok(plan)
    }
    pub fn remember_operation_plan(&mut self, plan: TransactionPlan) {
        self.operation_plan = Some(plan);
    }
    pub fn register(&mut self, backend: impl Backend + 'static) -> Result<(), EngineError> {
        self.register_boxed(Box::new(backend))
    }
    pub fn register_boxed(&mut self, backend: Box<dyn Backend>) -> Result<(), EngineError> {
        let id = backend.id().to_owned();
        if self.backends.contains_key(&id) {
            return Err(EngineError::DuplicateBackend(id));
        }
        self.backends.insert(id, backend);
        Ok(())
    }
    /// Register a source that may be missing. Each query detects it in its
    /// own worker, so a slow probe never holds back the other sources, and a
    /// missing one is skipped instead of reported.
    pub fn register_optional(&mut self, backend: Box<dyn Backend>) -> Result<(), EngineError> {
        let id = backend.id().to_owned();
        self.register_boxed(backend)?;
        self.optional.insert(id);
        Ok(())
    }
    /// Whether a worker's outcome for `id`, already learned, stays out of
    /// reports.
    fn quiet(&self, id: &str, error: Option<&EngineError>) -> bool {
        Self::silent(self.optional.contains(id), self.detected.get(id), error)
    }
    /// Whether an optional source's outcome stays out of reports: detection
    /// found it missing, or the query was cancelled before detection could
    /// tell, so a missing source never shows up as cancelled.
    fn silent(optional: bool, noted: Option<&Availability>, error: Option<&EngineError>) -> bool {
        optional
            && match noted {
                Some(Availability::Unavailable(_)) => true,
                Some(Availability::Available) => false,
                None => matches!(error, Some(EngineError::Cancelled)),
            }
    }

    /// Remember a detection outcome for the query that follows registration.
    /// Only definitive outcomes are kept; failures fall through to a fresh
    /// detection at query time, preserving today's retry behavior.
    pub fn note_detected(&mut self, id: String, status: Result<Availability, EngineError>) {
        if let Ok(availability) = status {
            self.detected.insert(id, availability);
        }
    }

    pub fn discover(&mut self, cancel: &Cancellation) -> Vec<Source> {
        // Detection spawns native tools; probe every backend concurrently and
        // keep the registration order in the result.
        let sources: Vec<Source> = std::thread::scope(|s| {
            let workers: Vec<_> = self
                .backends
                .iter_mut()
                .map(|(id, backend)| {
                    s.spawn(move || Source {
                        backend: id.clone(),
                        capabilities: backend.capabilities().to_vec(),
                        availability: if cancel.requested() {
                            Err(EngineError::Cancelled)
                        } else {
                            backend.detect(cancel)
                        },
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("detection worker panicked"))
                .collect()
        });
        // Optional sources keep what this learned; missing ones stay hidden.
        for source in &sources {
            if let (true, Ok(availability)) = (
                self.optional.contains(&source.backend),
                &source.availability,
            ) {
                self.detected
                    .insert(source.backend.clone(), availability.clone());
            }
        }
        sources
            .into_iter()
            .filter(|source| !self.quiet(&source.backend, None))
            .collect()
    }

    fn ready(
        &mut self,
        id: &str,
        capability: Capability,
        cancel: &Cancellation,
    ) -> Result<&mut Box<dyn Backend>, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let backend = self
            .backends
            .get_mut(id)
            .ok_or_else(|| EngineError::UnknownBackend(id.into()))?;
        if self.optional.contains(id) {
            // Detect again before acting, as for any source. A missing one
            // was never there.
            let mut noted = None;
            let available = Self::available_backend(&mut **backend, id, &mut noted, cancel);
            if let Some(availability) = noted {
                self.detected.insert(id.into(), availability);
            }
            match available {
                Err(EngineError::Unavailable { .. }) => {
                    return Err(EngineError::UnknownBackend(id.into()))
                }
                result => result?,
            }
            if !backend.capabilities().contains(&capability) {
                return Err(backend.unsupported(capability));
            }
            return Ok(backend);
        }
        Self::ready_backend(&mut **backend, id, capability, cancel)?;
        Ok(backend)
    }

    /// Capability, availability, and cancellation checks for one backend.
    fn ready_backend<'a>(
        backend: &'a mut dyn Backend,
        id: &str,
        capability: Capability,
        cancel: &Cancellation,
    ) -> Result<&'a mut dyn Backend, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        if !backend.capabilities().contains(&capability) {
            return Err(backend.unsupported(capability));
        }
        if let Availability::Unavailable(reason) = backend.detect(cancel)? {
            return Err(EngineError::Unavailable {
                backend: id.into(),
                reason,
            });
        }
        // Detection may have taken time; do not start an operation after cancellation.
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        Ok(backend)
    }

    pub fn search(&mut self, query: &str, cancel: &Cancellation) -> PackageReport {
        self.query(Some(query), cancel)
    }
    /// Query one exact backend for an imported manifest entry. This avoids
    /// sending each imported name to every remote manager.
    pub fn search_backend(
        &mut self,
        id: &str,
        query: &str,
        cancel: &Cancellation,
    ) -> PackageReport {
        match self
            .ready(id, Capability::Search, cancel)
            .and_then(|backend| backend.search(query, cancel))
        {
            Ok(packages) => PackageReport {
                packages,
                failures: vec![],
                successful_sources: vec![id.into()],
            },
            Err(error) => PackageReport {
                packages: vec![],
                failures: vec![BackendFailure {
                    backend: id.into(),
                    error,
                }],
                successful_sources: vec![],
            },
        }
    }
    pub fn installed(&mut self, cancel: &Cancellation) -> PackageReport {
        self.query(None, cancel)
    }
    /// Installed packages after refreshing metadata that an update check
    /// would otherwise miss. Homebrew fetches its taps once; formulae and
    /// casks share that fetch. Other managers list as [`installed`] does.
    pub fn installed_for_updates(&mut self, cancel: &Cancellation) -> PackageReport {
        self.checking_updates(|engine| engine.installed(cancel))
    }
    /// [`installed_stream`](Self::installed_stream) for an update check.
    /// Homebrew's rows wait on `brew update`; other sources still arrive as
    /// they answer.
    pub fn installed_for_updates_stream(
        &mut self,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(PackageReport),
    ) -> PackageReport {
        self.checking_updates(|engine| engine.installed_stream(cancel, emit))
    }
    /// Fetch update metadata without listing, so later listings, even in
    /// another process, see new versions. `pkd refresh` and `pkd update`
    /// call this once after their refresh operations; `skip` names the
    /// sources those already fetched (Homebrew's refresh is the same
    /// `brew update`). Failures are returned and not cached as a list.
    pub fn refresh_update_indexes(
        &mut self,
        skip: &[String],
        cancel: &Cancellation,
    ) -> Vec<BackendFailure> {
        self.checking_updates(|engine| {
            let (noted, optional) = (&engine.detected, &engine.optional);
            let results: Vec<_> = std::thread::scope(|s| {
                let workers: Vec<_> = engine
                    .backends
                    .iter_mut()
                    .filter(|(id, backend)| backend.has_update_index() && !skip.contains(id))
                    .map(|(id, backend)| {
                        let mut noted = noted.get(id).cloned();
                        let optional = optional.contains(id);
                        s.spawn(move || {
                            if cancel.requested() {
                                return (id.clone(), noted, Some(EngineError::Cancelled), optional);
                            }
                            let available =
                                Self::available_backend(&mut **backend, id, &mut noted, cancel);
                            let error = available
                                .and_then(|()| {
                                    read_again_once(cancel, || backend.refresh_update_index(cancel))
                                })
                                .err();
                            (id.clone(), noted, error, optional)
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().expect("index refresh worker panicked"))
                    .collect()
            });
            let mut failures = Vec::new();
            for (id, noted, error, optional) in results {
                if let Some(availability) = noted {
                    engine.detected.insert(id.clone(), availability);
                }
                if Self::silent(optional, engine.detected.get(&id), error.as_ref()) {
                    continue;
                }
                if let Some(error) = error {
                    let cancelled = matches!(error, EngineError::Cancelled);
                    failures.push(BackendFailure { backend: id, error });
                    if cancelled {
                        break;
                    }
                }
            }
            failures
        })
    }
    /// Arm every backend, run `body`, then disarm. The token stays live for
    /// the whole call, including worker threads `body` spawns.
    fn checking_updates<T>(&mut self, body: impl FnOnce(&mut Self) -> T) -> T {
        let token = begin_update_check_token();
        for backend in self.backends.values_mut() {
            backend.arm_update_check(Some(token));
        }
        let result = body(self);
        for backend in self.backends.values_mut() {
            backend.arm_update_check(None);
        }
        end_update_check_token(token);
        result
    }
    /// Mutation planning excludes inventory-only sources, including their
    /// errors: they cannot contribute an operation or an ambiguous target.
    pub fn installed_for_mutation(&mut self, cancel: &Cancellation) -> PackageReport {
        self.query_where(PackageQuery::Installed, cancel, &|backend| {
            !crate::backends::inventory_only(backend.id())
        })
    }
    /// Installed packages a removal of `name` may pick: everything
    /// [`installed_for_mutation`](Self::installed_for_mutation) reads, plus
    /// an exact lookup in the inventory-only sources that could hold `name`
    /// (a macOS app's path). Other names never read those inventories.
    pub fn installed_for_removal(&mut self, name: &str, cancel: &Cancellation) -> PackageReport {
        let mut report = self.query_where(PackageQuery::Removal, cancel, &|backend| {
            !crate::backends::inventory_only(backend.id())
        });
        let inventory = self.query_where(PackageQuery::Lookup(name), cancel, &|backend| {
            crate::backends::inventory_only(backend.id()) && can_look_up(backend, name)
        });
        report.packages.extend(inventory.packages);
        report.packages.sort_by(|a, b| a.id.cmp(&b.id));
        report.failures.extend(inventory.failures);
        report
            .successful_sources
            .extend(inventory.successful_sources);
        report
    }
    pub fn lookup_for_mutation(&mut self, name: &str, cancel: &Cancellation) -> PackageReport {
        self.query_where(PackageQuery::Lookup(name), cancel, &|backend| {
            !crate::backends::inventory_only(backend.id()) && can_look_up(backend, name)
        })
    }
    /// Every registered source, sorted: the ones a stream will answer for,
    /// so a frontend can show which are still pending.
    pub fn source_ids(&self) -> Vec<String> {
        self.backends.keys().cloned().collect()
    }
    /// Whether a registered backend declares `capability`. Frontends check
    /// this before asking for confirmation; [`execute`](Self::execute)
    /// refuses unsupported changes regardless.
    pub fn supports(&self, backend: &str, capability: Capability) -> bool {
        self.backends
            .get(backend)
            .is_some_and(|backend| backend.capabilities().contains(&capability))
    }
    /// Discover cleanup plans independently per backend. Sources without a
    /// cleanup capability are omitted; they have nothing to show on this view.
    pub fn cleanup(&mut self, cancel: &Cancellation) -> CleanupReport {
        self.cleanup_stream(cancel, &mut |_| {})
    }

    /// Discover cleanup plans concurrently, emitting the cumulative sorted
    /// report as each backend (or ready burst) finishes so fast sources appear
    /// while slow directory walks are still running.
    pub fn cleanup_stream(
        &mut self,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(CleanupReport),
    ) -> CleanupReport {
        self.cleanup_plans.clear();
        let backends = std::mem::take(&mut self.backends);
        let (noted, optional) = (&self.detected, &self.optional);
        let (cleanable, idle): (BTreeMap<_, _>, BTreeMap<_, _>) = backends
            .into_iter()
            .partition(|(_, backend)| backend.capabilities().contains(&Capability::Clean));
        self.backends = idle;
        let (tx, rx) = std::sync::mpsc::channel();
        let (report, stash, learned) = std::thread::scope(|s| {
            for (id, mut backend) in cleanable {
                let tx = tx.clone();
                let mut noted = noted.get(&id).cloned();
                let optional = optional.contains(&id);
                s.spawn(move || {
                    let result = if !optional {
                        Self::ready_backend(&mut *backend, &id, Capability::Clean, cancel)
                            .map(|backend| backend.cleanup_report(cancel))
                    } else if cancel.requested() {
                        Err(EngineError::Cancelled)
                    } else {
                        Self::available_backend(&mut *backend, &id, &mut noted, cancel)
                            .map(|()| backend.cleanup_report(cancel))
                    };
                    let _ = tx.send((id, backend, noted, result));
                });
            }
            drop(tx);
            let mut report = CleanupReport::default();
            let mut stash = Vec::new();
            let mut learned = Vec::new();
            while let Ok((id, backend, noted, result)) = rx.recv() {
                let missing = Self::silent(
                    optional.contains(&id),
                    noted.as_ref(),
                    result.as_ref().err(),
                );
                learned.push((id.clone(), noted));
                stash.push((id.clone(), backend));
                if missing {
                    continue;
                }
                let mut seen = BTreeSet::new();
                match result {
                    Ok(partial)
                        if partial.failures.iter().all(|failure| failure.backend == id)
                            && partial.items.iter().all(|item| {
                                item.id.backend == id
                                    && !item.id.key.is_empty()
                                    && !item.title.trim().is_empty()
                                    && seen.insert(item.id.clone())
                            }) =>
                    {
                        report.items.extend(partial.items);
                        report.failures.extend(partial.failures);
                    }
                    Ok(_) => report.failures.push(BackendFailure {
                        backend: id.clone(),
                        error: EngineError::InvalidResponse {
                            backend: id,
                            reason: "foreign, duplicate, or incomplete cleanup item".into(),
                        },
                    }),
                    Err(error) => report.failures.push(BackendFailure { backend: id, error }),
                }
                report.items.sort_by(|a, b| a.id.cmp(&b.id));
                report.failures.sort_by(|a, b| a.backend.cmp(&b.backend));
                emit(report.clone());
            }
            (report, stash, learned)
        });
        for (id, backend) in stash {
            self.backends.insert(id, backend);
        }
        for (id, noted) in learned {
            self.learn(&id, noted);
        }
        for item in &report.items {
            self.remember_cleanup_plan(item.clone());
        }
        report
    }

    /// One cleanup task as it stands now, such as an app's own data from
    /// its page, remembered as the plan a confirmation shows.
    pub fn cleanup_plan(
        &mut self,
        id: &CleanupId,
        cancel: &Cancellation,
    ) -> Result<CleanupItem, EngineError> {
        let item = self
            .ready(&id.backend, Capability::Clean, cancel)?
            .cleanup_plan(id, cancel)?;
        self.remember_cleanup_plan(item.clone());
        Ok(item)
    }

    /// Preserve the preview a frontend showed for confirmation. Execution
    /// checks it against a fresh native preview before allowing a cleanup write.
    pub fn remember_cleanup_plan(&mut self, item: CleanupItem) {
        self.cleanup_plans.insert(item.id.clone(), item);
    }
    fn query(&mut self, query: Option<&str>, cancel: &Cancellation) -> PackageReport {
        self.query_where(
            PackageQuery::from_search(query),
            cancel,
            &|_: &dyn Backend| true,
        )
    }
    /// Search for one exact package name. Backends whose package names can
    /// never be `name` (see [`Backend::may_have`]), or that can't search at
    /// all, are not asked, so they appear neither as failures nor as
    /// successful sources. Selection on the result behaves as on a full
    /// [`search`](Self::search).
    pub fn lookup(&mut self, name: &str, cancel: &Cancellation) -> PackageReport {
        self.query_where(
            PackageQuery::Lookup(name),
            cancel,
            &|backend: &dyn Backend| can_look_up(backend, name),
        )
    }
    fn query_where(
        &mut self,
        query: PackageQuery<'_>,
        cancel: &Cancellation,
        ask: &(dyn Fn(&dyn Backend) -> bool + Sync),
    ) -> PackageReport {
        let noted = &self.detected;
        let watch = self.release_watch.as_ref();
        // Query backends concurrently; results merge in registration order so
        // the report is identical to a sequential traversal.
        let results: Vec<_> = std::thread::scope(|s| {
            let workers: Vec<_> = self
                .backends
                .iter_mut()
                .filter(|(_, backend)| lists_packages(&***backend) && ask(&***backend))
                .map(|(id, backend)| {
                    let mut noted = noted.get(id).cloned();
                    s.spawn(move || {
                        let result = Self::query_backend(
                            &mut **backend,
                            id,
                            &mut noted,
                            query,
                            watch,
                            cancel,
                        );
                        (id.clone(), noted, result)
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("query worker panicked"))
                .collect()
        });
        let mut report = PackageReport::default();
        for (id, noted, result) in results {
            self.learn(&id, noted);
            if self.quiet(&id, result.as_ref().err()) {
                continue;
            }
            report.record(id, result);
        }
        report.packages.sort_by(|a, b| a.id.cmp(&b.id));
        report
    }

    /// Query every backend concurrently, emitting the cumulative sorted
    /// report as each backend answers. The final emission equals [`search`]
    /// / [`installed`](Self::installed); frontends render partials for
    /// perceived speed while the terminal state stays deterministic.
    /// Backends return to the engine afterwards for reuse. Cancellation
    /// surfaces per backend like the synchronous query; there is no
    /// cross-backend rollback.
    pub fn search_stream(
        &mut self,
        query: &str,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(PackageReport),
    ) -> PackageReport {
        self.stream(Some(query), cancel, emit)
    }
    /// Installed-set counterpart to [`search_stream`](Self::search_stream):
    /// same cumulative sorted partials, same terminal report as
    /// [`installed`](Self::installed).
    pub fn installed_stream(
        &mut self,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(PackageReport),
    ) -> PackageReport {
        self.stream(None, cancel, emit)
    }
    fn stream(
        &mut self,
        query: Option<&str>,
        cancel: &Cancellation,
        emit: &mut dyn FnMut(PackageReport),
    ) -> PackageReport {
        let query = PackageQuery::from_search(query);
        // Workers own their backends so queries run concurrently; the engine
        // reassembles itself afterwards for reuse.
        let backends = std::mem::take(&mut self.backends);
        let (noted, optional) = (&self.detected, &self.optional);
        let watch = self.release_watch.as_ref();
        let (tx, rx) = std::sync::mpsc::channel();
        let (backends, idle): (BTreeMap<_, _>, BTreeMap<_, _>) = backends
            .into_iter()
            .partition(|(_, backend)| lists_packages(&**backend));
        self.backends = idle;
        let (accumulated, stash, learned) = std::thread::scope(|s| {
            for (id, mut backend) in backends {
                let tx = tx.clone();
                let mut noted = noted.get(&id).cloned();
                s.spawn(move || {
                    let result =
                        Self::query_backend(&mut *backend, &id, &mut noted, query, watch, cancel);
                    let _ = tx.send((id, backend, noted, result));
                });
            }
            drop(tx);
            let mut accumulated = PackageReport::default();
            let mut stash = Vec::new();
            let mut learned = Vec::new();
            while let Ok((id, backend, noted, result)) = rx.recv() {
                // A missing optional source answers nothing at all, even
                // when cancelled before detection could tell.
                let missing = Self::silent(
                    optional.contains(&id),
                    noted.as_ref(),
                    result.as_ref().err(),
                );
                learned.push((id.clone(), noted));
                stash.push((id.clone(), backend));
                if missing {
                    continue;
                }
                accumulated.record(id, result);
                accumulated.packages.sort_by(|a, b| a.id.cmp(&b.id));
                accumulated.successful_sources.sort();
                accumulated
                    .failures
                    .sort_by(|a, b| a.backend.cmp(&b.backend));
                emit(accumulated.clone());
            }
            (accumulated, stash, learned)
        });
        for (id, backend) in stash {
            self.backends.insert(id, backend);
        }
        for (id, noted) in learned {
            self.learn(&id, noted);
        }
        accumulated
    }

    /// One backend query with the same checks as [`Engine::ready`], consulting a
    /// remembered detection outcome first. Shared by the synchronous query and
    /// the streaming fan-out so both agree on success, failure, and validation.
    fn query_backend(
        backend: &mut dyn Backend,
        id: &str,
        noted: &mut Option<Availability>,
        query: PackageQuery<'_>,
        watch: Option<&crate::release_wait::ReleaseWatch>,
        cancel: &Cancellation,
    ) -> Result<(Vec<Package>, Vec<EngineError>), EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        let inventory = matches!(query, PackageQuery::Installed | PackageQuery::Removal);
        let capability = if !inventory {
            Capability::Search
        } else {
            Capability::Installed
        };
        if !backend.capabilities().contains(&capability) {
            return Err(backend.unsupported(capability));
        }
        Self::available_backend(backend, id, noted, cancel)?;
        // An update check refreshes before listing. A fetch failure still
        // lists what is already known and reports the failure beside those rows.
        let mut index_error = None;
        if inventory {
            match read_again_once(cancel, || backend.refresh_update_index(cancel)) {
                Ok(()) => {}
                Err(EngineError::Cancelled) => return Err(EngineError::Cancelled),
                Err(error) => index_error = Some(error),
            }
        }
        let mut packages = read_again_once(cancel, || match query {
            PackageQuery::Lookup(name) => backend.lookup(name, cancel),
            PackageQuery::Search(query) => backend.search(query, cancel),
            PackageQuery::Installed => backend.installed(cancel),
            PackageQuery::Removal => backend.installed_for_removal(cancel),
        })?;
        let mut seen = BTreeSet::new();
        if packages.iter().any(|p| {
            p.id.backend != id
                || !seen.insert(&p.id)
                || (inventory && p.installed_version.is_none())
        }) {
            return Err(EngineError::InvalidResponse {
                backend: id.into(),
                reason: "foreign/duplicate identity or missing installed state".into(),
            });
        }
        let mut errors = backend.query_errors();
        if let Some(error) = index_error {
            errors.insert(0, error);
        }
        // Only an installed list says what's new. A name someone asked for
        // by itself never waits.
        if let Some(watch) = watch.filter(|watch| inventory && watch.wait().applies_to(id)) {
            if !backend.limits_release_age(cancel) {
                let now = crate::release_wait::now();
                watch.mark(id, &mut packages, errors.is_empty(), now);
            }
        }
        Ok((packages, errors))
    }

    /// Queries and index refreshes honor the same cached detection outcomes.
    /// A fresh detection's outcome is left in `noted` for the engine to
    /// remember. Callers check cancellation first.
    fn available_backend(
        backend: &mut dyn Backend,
        id: &str,
        noted: &mut Option<Availability>,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        let fresh = noted.is_none();
        let availability = match noted {
            Some(availability) => availability.clone(),
            None => noted.insert(backend.detect(cancel)?).clone(),
        };
        if let Availability::Unavailable(reason) = availability {
            return Err(EngineError::Unavailable {
                backend: id.into(),
                reason,
            });
        }
        // Detection may have taken time; do not start a query after
        // cancellation.
        if fresh && cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        Ok(())
    }
    /// Keep what a worker's detection learned for later queries.
    fn learn(&mut self, id: &str, noted: Option<Availability>) {
        if let Some(availability) = noted {
            self.detected.insert(id.into(), availability);
        }
    }

    pub fn details(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        let backend = self.ready(&id.backend, Capability::Details, cancel)?;
        fetch_details(&mut **backend, id, cancel)
    }

    /// Details against previously detected state, without re-running
    /// detection. Prefer [`details`](Self::details) for cold engines: this
    /// skips availability re-validation, so a backend removed after
    /// discovery surfaces its command failure instead of `Unavailable`.
    /// Frontends reuse warm engines for selections and rebuild on
    /// navigation, where discovery runs again.
    pub fn details_reuse(
        &mut self,
        id: &PackageId,
        cancel: &Cancellation,
    ) -> Result<PackageDetails, EngineError> {
        if cancel.requested() {
            return Err(EngineError::Cancelled);
        }
        // An optional source counts as registered once a query found it.
        let found = !self.optional.contains(&id.backend)
            || matches!(
                self.detected.get(&id.backend),
                Some(Availability::Available)
            );
        let backend = self
            .backends
            .get_mut(&id.backend)
            .filter(|_| found)
            .ok_or_else(|| EngineError::UnknownBackend(id.backend.clone()))?;
        if !backend.capabilities().contains(&Capability::Details) {
            return Err(backend.unsupported(Capability::Details));
        }
        fetch_details(&mut **backend, id, cancel)
    }

    pub fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Result<OperationOutcome, EngineError> {
        if let Some(result) = self.refresh_without_password(operation, cancel, events) {
            return result;
        }
        // Several commands as root share one approval, like a batch, and an
        // update that others have to join runs with them.
        let one = std::slice::from_ref(operation);
        if crate::batch::protected_commands(operation).is_ok_and(|commands| commands.len() > 1)
            || (matches!(operation, Operation::Upgrade(_))
                && self.with_lockstep(one, cancel).len() > 1)
        {
            return self
                .execute_batch(one, cancel, events)
                .pop()
                .unwrap_or(Err(EngineError::Cancelled));
        }
        self.execute_started(operation, cancel, events, false)
    }

    /// A refresh the system can do without a password, done that way, with
    /// its events. `None` for every other operation, and for refreshes
    /// that need the usual, authorized run.
    fn refresh_without_password(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Option<Result<OperationOutcome, EngineError>> {
        let Operation::Refresh { backend } = operation else {
            return None;
        };
        if cancel.requested() {
            return None;
        }
        let ready = self.ready(backend, Capability::Refresh, cancel).ok()?;
        let result = match ready.refresh_without_password(cancel) {
            Ok(false) => return None,
            Ok(true) => Ok(OperationOutcome::default()),
            Err(error) => Err(error),
        };
        events(Event::Started(operation.clone()));
        crate::cache::invalidate(backend);
        events(Event::Finished {
            operation: operation.clone(),
            result: result.clone(),
        });
        Some(result)
    }

    fn execute_started(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
        already_started: bool,
    ) -> Result<OperationOutcome, EngineError> {
        if !already_started {
            events(Event::Started(operation.clone()));
        }
        let expected = match operation {
            Operation::Clean(id) => self.cleanup_plans.remove(id),
            _ => None,
        };
        let expected_apt = if matches!(operation, Operation::UpgradeAll { backend } if backend == "apt")
        {
            self.apt_upgrade_plan.take()
        } else {
            None
        };
        let expected_plan = self
            .operation_plan
            .take()
            .filter(|plan| &plan.operation == operation);
        let result = self
            .ready(operation.backend(), operation.capability(), cancel)
            .and_then(|backend| {
                backend.prepare(operation, cancel, &mut |progress| {
                    events(Event::Progress {
                        operation: operation.clone(),
                        progress,
                    })
                })?;
                if verify_reviewed_plans(
                    &mut **backend,
                    operation,
                    expected_apt.as_ref(),
                    expected.as_ref(),
                    expected_plan.as_ref(),
                    cancel,
                )? {
                    events(Event::Progress {
                        operation: operation.clone(),
                        progress: Progress::Message("Already clean.".into()),
                    });
                    return Ok(OperationOutcome::default());
                }
                backend.execute(operation, cancel, &mut |progress| {
                    events(Event::Progress {
                        operation: operation.clone(),
                        progress,
                    })
                })
            });
        // Even a failed write may have changed something.
        crate::cache::invalidate(operation.backend());
        events(Event::Finished {
            operation: operation.clone(),
            result: result.clone(),
        });
        result
    }

    /// Check every native preview and typed target before authorization. A
    /// change that fails doesn't run, nor does any that shares its
    /// transaction.
    fn preflight(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
    ) -> Result<(), EngineError> {
        let expected_apt = self.apt_upgrade_plan.clone();
        let expected_cleanup = match operation {
            Operation::Clean(id) => self.cleanup_plans.get(id).cloned(),
            _ => None,
        };
        let expected_plan = self
            .operation_plan
            .as_ref()
            .filter(|plan| &plan.operation == operation)
            .cloned();
        let backend = self.ready(operation.backend(), operation.capability(), cancel)?;
        verify_reviewed_plans(
            &mut **backend,
            operation,
            expected_apt.as_ref(),
            expected_cleanup.as_ref(),
            expected_plan.as_ref(),
            cancel,
        )?;
        crate::batch::protected_commands(operation)?;
        Ok(())
    }

    /// `operations` with the updates that have to join them (see
    /// [`Backend::lockstep`]), each right after the run of updates it
    /// joins, so they update in one transaction.
    pub fn with_lockstep(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
    ) -> Vec<Operation> {
        let mut all = Vec::with_capacity(operations.len());
        for group in crate::batch::groups(operations) {
            let (index, end) = (group.start, group.end);
            all.extend_from_slice(&operations[index..end]);
            if matches!(operations[index], Operation::Upgrade(_)) {
                // Without them the update fails as it would have.
                let joining = self
                    .ready(operations[index].backend(), Capability::Upgrade, cancel)
                    .and_then(|backend| backend.lockstep(&operations[index..end], cancel))
                    .unwrap_or_default();
                for operation in joining {
                    if !operations.contains(&operation) && !all.contains(&operation) {
                        all.push(operation);
                    }
                }
            }
        }
        all
    }

    /// Ordered, best-effort batch. Successful writes are not rolled back after another failure.
    /// Every input receives its own result and terminal event, including cancelled items.
    /// Updates that have to join them run too, in the same transaction,
    /// with no result or events of their own. Cask updates that join (see
    /// [`Self::set_joins_cask_updates`]) run where the first of them is;
    /// results stay in the order of `operations`.
    pub fn execute_batch(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        if !self.joins_cask_updates {
            return self.execute_in_order(operations, cancel, events);
        }
        let order = crate::batch::cask_updates_together(operations);
        let together: Vec<Operation> = order.iter().map(|at| operations[*at].clone()).collect();
        let mut results: Vec<_> = order
            .into_iter()
            .zip(self.execute_in_order(&together, cancel, events))
            .collect();
        results.sort_by_key(|(at, _)| *at);
        results.into_iter().map(|(_, result)| result).collect()
    }

    fn execute_in_order(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        let all = self.with_lockstep(operations, cancel);
        if all.len() == operations.len() {
            return self.execute_listed(operations, cancel, events);
        }
        let joined = |operation: &Operation| !operations.contains(operation);
        let results = self.execute_listed(&all, cancel, &mut |event| match &event {
            Event::Started(operation)
            | Event::Progress { operation, .. }
            | Event::Finished { operation, .. }
                if joined(operation) => {}
            _ => events(event),
        });
        all.iter()
            .zip(results)
            .filter(|(operation, _)| !joined(operation))
            .map(|(_, result)| result)
            .collect()
    }

    fn execute_listed(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        // Refreshes that need no password run first, so the rest only ask
        // for one if they still need it.
        let done: Vec<_> = operations
            .iter()
            .map(|operation| self.refresh_without_password(operation, cancel, events))
            .collect();
        finish_remaining(operations, done, |rest| {
            self.execute_authorized(rest, cancel, events)
        })
    }

    fn execute_authorized(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        if operations.is_empty() {
            return vec![];
        }
        if self.batch_authorization.is_none() {
            // Without the batch runner nothing joins: each change runs alone.
            let singles = crate::batch::lanes(operations)
                .into_iter()
                .map(|runs| {
                    runs.into_iter()
                        .flatten()
                        .map(|index| index..index + 1)
                        .collect()
                })
                .collect();
            return self.run_lanes(operations, singles, cancel, events, false);
        }
        let checked: Vec<_> = operations
            .iter()
            .map(|operation| {
                // A source that would ask for a password, or that needs
                // someone there (firmware), never runs unattended.
                if self.unattended
                    && crate::unattended::unattended(operation.backend())
                        == crate::unattended::Unattended::Never
                {
                    return Err(EngineError::Refused {
                        backend: operation.backend().into(),
                        refusal: Refusal::NotUnattended,
                    });
                }
                // A change the runner's mode refuses fails on its own, so
                // the rest of the batch still runs.
                if crate::batch::check_mode(self.batch_mode, std::slice::from_ref(operation))
                    .is_err()
                {
                    return Err(EngineError::Refused {
                        backend: operation.backend().into(),
                        refusal: Refusal::NeedsReview,
                    });
                }
                self.preflight(operation, cancel)
            })
            .collect();
        if !checked.iter().any(Result::is_err) {
            return self.execute_checked(operations, cancel, events);
        }
        // A change that fails its check doesn't run, nor do the ones that
        // would share its transaction. The rest were checked and still run.
        let mut results: Vec<Option<Result<OperationOutcome, EngineError>>> =
            (0..operations.len()).map(|_| None).collect();
        for group in crate::batch::groups(operations) {
            let (index, end) = (group.start, group.end);
            if checked[index..end].iter().any(Result::is_err) {
                let members = &operations[index..end];
                for (position, (operation, result)) in (index..end).zip(
                    members
                        .iter()
                        .zip(partner_failure_results(members, &checked[index..end])),
                ) {
                    events(Event::Started(operation.clone()));
                    events(Event::Finished {
                        operation: operation.clone(),
                        result: result.clone(),
                    });
                    results[position] = Some(result);
                }
            }
        }
        finish_remaining(operations, results, |rest| {
            self.execute_checked(rest, cancel, events)
        })
    }

    /// Runs `operations`, each already checked, with one authorization for
    /// all of them when they need one.
    fn execute_checked(
        &mut self,
        operations: &[Operation],
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        if operations.is_empty() {
            return vec![];
        }
        // Each change on its own: in a batch, a transaction's first change
        // carries the commands of the rest.
        let protected: Vec<bool> = operations
            .iter()
            .map(|operation| {
                !crate::batch::protected_commands(operation)
                    .expect("individual protected commands were validated above")
                    .is_empty()
            })
            .collect();
        if !protected.contains(&true) {
            let lanes = self.lanes(operations);
            return self.run_lanes(operations, lanes, cancel, events, false);
        }
        let (host, authorization) = self.batch_authorization.clone().expect("configured above");
        events(Event::Started(operations[0].clone()));
        events(Event::Progress {
            operation: operations[0].clone(),
            progress: Progress::Message("Authorizing system changes for this batch…".into()),
        });
        let guard =
            match crate::batch::begin(&host, authorization, self.batch_mode, operations, cancel) {
                Ok(guard) => guard,
                Err(error) => {
                    return self.without_runner(operations, &protected, error, cancel, events)
                }
            };
        if guard.is_none() {
            events(Event::Progress {
                operation: operations[0].clone(),
                progress: Progress::Message(
                    "Batch helper not found. You may be asked for permission more than once."
                        .into(),
                ),
            });
        }
        let lanes = self.lanes(operations);
        let results = self.run_lanes(operations, lanes, cancel, events, true);
        drop(guard);
        results
    }

    /// The helper didn't start, so the changes it would run fail with
    /// `error`. The changes that run as the user still run, unless the
    /// person stopped the batch. `Started` for the first change went out.
    fn without_runner(
        &mut self,
        operations: &[Operation],
        protected: &[bool],
        error: crate::process::ExecutionError,
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        use crate::process::ExecutionError;
        let stopped = matches!(
            error,
            ExecutionError::Cancelled | ExecutionError::AuthorizationCancelled
        );
        let results: Vec<Option<Result<OperationOutcome, EngineError>>> = operations
            .iter()
            .zip(protected)
            .enumerate()
            .map(|(index, (operation, protected))| {
                (stopped || *protected).then(|| {
                    if index != 0 {
                        events(Event::Started(operation.clone()));
                    }
                    let result = Err(EngineError::from(error.clone()));
                    events(Event::Finished {
                        operation: operation.clone(),
                        result: result.clone(),
                    });
                    result
                })
            })
            .collect();
        let first_started = results[0].is_none();
        finish_remaining(operations, results, |rest| {
            let lanes = self.lanes(rest);
            self.run_lanes(rest, lanes, cancel, events, first_started)
        })
    }

    fn lanes(&self, operations: &[Operation]) -> Vec<Vec<std::ops::Range<usize>>> {
        let lanes = crate::batch::lanes(operations);
        if self.joins_cask_updates {
            crate::batch::join_cask_updates(operations, lanes)
        } else {
            lanes
        }
    }

    /// Runs `operations` lane by lane (see [`crate::batch::lanes`]), up to
    /// [`LANES_AT_ONCE`] lanes at a time, each with its own part of this
    /// engine. `first_started`: the first operation's `Started` went out.
    fn run_lanes(
        &mut self,
        operations: &[Operation],
        lanes: Vec<Vec<std::ops::Range<usize>>>,
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
        first_started: bool,
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        if lanes.len() < 2 {
            return lanes
                .into_iter()
                .flatten()
                .flat_map(|run| self.run_group(operations, run, cancel, events, first_started))
                .collect();
        }
        let session = crate::batch::share();
        let queue: std::sync::Mutex<std::collections::VecDeque<_>> = std::sync::Mutex::new(
            lanes
                .into_iter()
                .map(|runs| (self.lane(operations, &runs), runs))
                .collect(),
        );
        let workers = LANES_AT_ONCE.min(queue.lock().expect("lanes").len());
        let done = std::sync::Mutex::new(Vec::new());
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                let sender = sender.clone();
                let (queue, done, session) = (&queue, &done, &session);
                scope.spawn(move || {
                    let _entered = session.as_ref().map(crate::batch::SharedSession::enter);
                    loop {
                        let Some((mut engine, runs)) = queue.lock().expect("lanes").pop_front()
                        else {
                            break;
                        };
                        let mut results = vec![];
                        for run in runs {
                            let start = run.start;
                            let outcomes = engine.run_group(
                                operations,
                                run,
                                cancel,
                                &mut |event| {
                                    let _ = sender.send(event);
                                },
                                first_started,
                            );
                            results.extend((start..).zip(outcomes));
                        }
                        done.lock().expect("lanes").push((engine, results));
                    }
                });
            }
            // Events reach the caller here, on its own thread.
            drop(sender);
            for event in receiver {
                events(event);
            }
        });
        let mut results: Vec<Option<Result<OperationOutcome, EngineError>>> =
            (0..operations.len()).map(|_| None).collect();
        for (engine, outcomes) in done.into_inner().expect("lanes") {
            self.backends.extend(engine.backends);
            self.detected.extend(engine.detected);
            for (index, result) in outcomes {
                results[index] = Some(result);
            }
        }
        results
            .into_iter()
            .map(|result| result.unwrap_or(Err(EngineError::Cancelled)))
            .collect()
    }

    /// An engine for one lane's `runs`: the backends they use, moved out of
    /// this one, and what was reviewed for them.
    fn lane(&mut self, operations: &[Operation], runs: &[std::ops::Range<usize>]) -> Engine {
        let members: Vec<&Operation> = runs
            .iter()
            .flat_map(|run| &operations[run.clone()])
            .collect();
        let backends = members
            .iter()
            .filter_map(|operation| self.backends.remove_entry(operation.backend()))
            .collect();
        let cleanup_plans = members
            .iter()
            .filter_map(|operation| match operation {
                Operation::Clean(id) => self.cleanup_plans.remove_entry(id),
                _ => None,
            })
            .collect();
        let apt_upgrade_plan = members
            .iter()
            .any(|operation| matches!(operation, Operation::UpgradeAll { backend } if backend == "apt"))
            .then(|| self.apt_upgrade_plan.take())
            .flatten();
        let operation_plan = self
            .operation_plan
            .take_if(|plan| members.contains(&&plan.operation));
        Engine {
            backends,
            detected: self.detected.clone(),
            optional: self.optional.clone(),
            cleanup_plans,
            apt_upgrade_plan,
            operation_plan,
            batch_authorization: self.batch_authorization.clone(),
            batch_mode: self.batch_mode,
            unattended: self.unattended,
            joins_cask_updates: self.joins_cask_updates,
            // Only lists mark what's waiting. A lane makes changes, and its
            // backends already have their limits.
            release_watch: None,
        }
    }

    /// Runs one run [`crate::batch::group_end`] found: a change, or several
    /// its manager makes in one transaction.
    fn run_group(
        &mut self,
        operations: &[Operation],
        run: std::ops::Range<usize>,
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
        first_started: bool,
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        let (index, end) = (run.start, run.end);
        let operation = &operations[index];
        let backend = operation.backend();
        crate::batch::set_operation(index);
        let started = |position: usize| first_started && position == 0;
        if end - index == 1 {
            return vec![self.execute_started(operation, cancel, events, started(index))];
        }
        for (offset, member) in operations[index..end].iter().enumerate() {
            if !started(index + offset) {
                events(Event::Started(member.clone()));
            }
        }
        let prepared = self
            .ready(backend, operation.capability(), cancel)
            .and_then(|manager| {
                manager.prepare(operation, cancel, &mut |progress| {
                    events(Event::Progress {
                        operation: operation.clone(),
                        progress,
                    })
                })
            });
        let rechecked = operations[index..end]
            .iter()
            .map(|member| {
                prepared
                    .clone()
                    .and_then(|()| self.preflight(member, cancel))
            })
            .collect::<Vec<_>>();
        let members = &operations[index..end];
        let results = if rechecked.iter().all(Result::is_ok) {
            self.join(operation, members, cancel, events)
        } else if crate::batch::group_end(operations, index) >= end {
            // One transaction: it runs whole or not at all. A member that
            // passed its check fails with its partner, and with its blame.
            partner_failure_results(members, &rechecked)
        } else {
            // Joined only to share a password (cask updates): each one
            // that passed its check runs, whatever happened to the others.
            let ready: Vec<Operation> = members
                .iter()
                .zip(&rechecked)
                .filter(|(_, checked)| checked.is_ok())
                .map(|(member, _)| member.clone())
                .collect();
            let mut ran = if ready.is_empty() {
                vec![]
            } else {
                self.join(&ready[0], &ready, cancel, events)
            }
            .into_iter();
            rechecked
                .into_iter()
                .map(|checked| match checked {
                    Ok(()) => ran.next().unwrap_or(Err(EngineError::Cancelled)),
                    Err(error) => Err(error),
                })
                .collect()
        };
        crate::cache::invalidate(backend);
        operations[index..end]
            .iter()
            .zip(results)
            .map(|(member, result)| {
                events(Event::Finished {
                    operation: member.clone(),
                    result: result.clone(),
                });
                result
            })
            .collect()
    }

    /// Runs `members` together, with progress shown on `operation`.
    fn join(
        &mut self,
        operation: &Operation,
        members: &[Operation],
        cancel: &Cancellation,
        events: &mut dyn FnMut(Event),
    ) -> Vec<Result<OperationOutcome, EngineError>> {
        let backend = operation.backend();
        self.ready(backend, operation.capability(), cancel)
            .and_then(|manager| {
                manager
                    .execute_joined(members, cancel, &mut |progress| {
                        events(Event::Progress {
                            operation: operation.clone(),
                            progress,
                        });
                    })
                    .ok_or_else(|| EngineError::InvalidResponse {
                        backend: backend.into(),
                        reason: "grouped operation unavailable".into(),
                    })
            })
            .unwrap_or_else(|error| vec![Err(error); members.len()])
    }
}

/// Looks at the cleanup task `id`, reviewed as `reviewed`, again before it
/// runs: whether what it would remove is gone already, so it has nothing
/// left to do. A task that changed in any other way is refused.
fn already_clean(
    backend: &mut dyn Backend,
    id: &CleanupId,
    reviewed: Option<&CleanupItem>,
    cancel: &Cancellation,
) -> Result<bool, EngineError> {
    let current = match backend.cleanup_plan(id, cancel) {
        Err(EngineError::NotFound)
            if reviewed.is_some_and(|reviewed| backend.cleanup_gone(reviewed)) =>
        {
            return Ok(true);
        }
        current => current?,
    };
    if !reviewed.is_some_and(|reviewed| backend.cleanup_still_reviewed(reviewed, &current)) {
        return Err(EngineError::Refused {
            backend: id.backend.clone(),
            refusal: Refusal::CleanupChanged,
        });
    }
    Ok(false)
}

fn fetch_details(
    backend: &mut dyn Backend,
    id: &PackageId,
    cancel: &Cancellation,
) -> Result<PackageDetails, EngineError> {
    let result = backend.details(id, cancel)?;
    if result.package.id != *id {
        return Err(EngineError::InvalidResponse {
            backend: id.backend.clone(),
            reason: "details returned a different identity".into(),
        });
    }
    Ok(result)
}

/// Checks reviewed APT, cleanup, and transaction plans against fresh backend
/// state. Returns `Ok(true)` when a cleanup task is already clean.
fn verify_reviewed_plans(
    backend: &mut dyn Backend,
    operation: &Operation,
    expected_apt: Option<&AptUpgradePlan>,
    expected_cleanup: Option<&CleanupItem>,
    expected_plan: Option<&TransactionPlan>,
    cancel: &Cancellation,
) -> Result<bool, EngineError> {
    if matches!(operation, Operation::UpgradeAll { backend } if backend == "apt") {
        let current = backend.apt_upgrade_plan(cancel)?;
        current.check_no_downgrades()?;
        if expected_apt != Some(&current) {
            return Err(EngineError::Refused {
                backend: "apt".into(),
                refusal: Refusal::PlanChanged,
            });
        }
    }
    if let Operation::Clean(id) = operation {
        // Backends may need an explicitly authorized preview for this exact
        // task (APT clean, for example). A general discovery would omit it
        // and reject a valid reviewed plan.
        if already_clean(backend, id, expected_cleanup, cancel)? {
            return Ok(true);
        }
    }
    if let Some(expected) = expected_plan {
        let current = backend.operation_plan(operation, cancel)?;
        if current.as_ref() != Some(expected) {
            return Err(EngineError::Refused {
                backend: operation.backend().into(),
                refusal: Refusal::PlanChanged,
            });
        }
    }
    Ok(false)
}

fn finish_remaining(
    operations: &[Operation],
    done: Vec<Option<Result<OperationOutcome, EngineError>>>,
    run: impl FnOnce(&[Operation]) -> Vec<Result<OperationOutcome, EngineError>>,
) -> Vec<Result<OperationOutcome, EngineError>> {
    let rest: Vec<Operation> = operations
        .iter()
        .zip(&done)
        .filter(|(_, done)| done.is_none())
        .map(|(operation, _)| operation.clone())
        .collect();
    let mut ran = run(&rest).into_iter();
    done.into_iter()
        .map(|done| done.unwrap_or_else(|| ran.next().unwrap_or(Err(EngineError::Cancelled))))
        .collect()
}

fn partner_failure_results(
    members: &[Operation],
    checked: &[Result<(), EngineError>],
) -> Vec<Result<OperationOutcome, EngineError>> {
    let blamed = checked
        .iter()
        .any(|checked| checked.as_ref().is_err_and(EngineError::blames_change));
    checked
        .iter()
        .zip(members)
        .map(|(checked, member)| {
            Err(checked
                .clone()
                .err()
                .unwrap_or_else(|| EngineError::Refused {
                    backend: member.backend().into(),
                    refusal: Refusal::PartnerFailed { blamed },
                }))
        })
        .collect()
}

/// `current` is the `reviewed` cleanup task with some entries gone and none
/// new: the same task, and every entry `entries` reads from its preview now
/// was listed then. For [`Backend::cleanup_still_reviewed`].
pub fn only_fewer(
    reviewed: &CleanupItem,
    current: &CleanupItem,
    entries: fn(&str) -> Vec<&str>,
) -> bool {
    let listed = entries(&reviewed.preview);
    (&reviewed.id, &reviewed.kind, &reviewed.title) == (&current.id, &current.kind, &current.title)
        && entries(&current.preview)
            .iter()
            .all(|entry| listed.contains(entry))
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
