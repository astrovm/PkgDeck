use super::*;

#[derive(Clone)]
pub(super) enum Job {
    OpenInput(String),
    ImportRepository(RepositoryImport),
    Repositories(Option<RepositoryAction>),
    Load(String, String),
    BackgroundUpdates(Vec<String>),
    RetrySource(String, String, String),
    RetryFailedUpdates(Vec<String>),
    RefreshSources(Vec<String>),
    Details(PackageId),
    /// Keep the file or link that requested an install through planning,
    /// review and execution. It may share an ID with a different list row.
    PlanOperation(Operation, Option<Box<Package>>),
    /// Resolve the Homebrew cask that can take over a macOS app row and
    /// preview that adoption.
    PlanAdoption(Box<Package>),
    /// Check every AppImage installed some other way before PkgDeck moves
    /// them all in, with one review.
    PlanAdoptAll(Vec<Package>),
    PlanCleanAll(Vec<Operation>),
    /// Preview one cleanup task outside the Clean page, such as an app's
    /// own data from its page.
    PlanCleanup(CleanupId),
    Write(
        Operation,
        Option<Box<TransactionPlan>>,
        Option<Box<Package>>,
    ),
    /// Carries the Updates rows if the plan waits while another page loads.
    PlanUpgrade(Vec<Operation>, usize, Option<Vec<Package>>),
    UpgradeAll(Vec<Operation>, Option<AptUpgradePlan>),
    /// Updates a background check found, applied with nobody watching:
    /// system managers only through the upgrade-only helper. With `true`,
    /// an APT update may remove packages.
    AutoUpgrade(Vec<Operation>, bool),
    /// Cleanup that runs with nobody watching, once a day: what is found
    /// then, as long as [`CleanupItem::automatic`] allows it.
    AutoClean {
        caches: bool,
        worktrees: bool,
        preferences: CleanupPreferences,
    },
    CleanAll(Vec<Operation>),
    /// Cleanup tasks that waited for a build, tried again as they were
    /// reviewed.
    RetryCleans(Vec<CleanupItem>),
    /// Refresh the selected sources, then read their updates in the same worker.
    CheckUpdates {
        operations: Vec<Operation>,
        /// The worker only needs the available sources, in a stable order.
        sources: Vec<String>,
        /// The page uses the original filter and authorization mode.
        view_key: String,
    },
    ManifestExport(PathBuf, Vec<PackageId>),
    ManifestPreview(PathBuf),
}
impl Job {
    pub(super) fn writes(&self) -> bool {
        matches!(
            self,
            Self::Write(..)
                | Self::UpgradeAll(..)
                | Self::AutoUpgrade(..)
                | Self::AutoClean { .. }
                | Self::RetryCleans(_)
                | Self::CleanAll(_)
                | Self::CheckUpdates { .. }
                | Self::Repositories(Some(_))
                | Self::ImportRepository(_)
        )
    }
    /// Previews that decide whether a confirmed change may run.
    pub(super) fn reviews(&self) -> bool {
        matches!(
            self,
            Self::PlanOperation(..)
                | Self::PlanUpgrade(..)
                | Self::PlanCleanAll(_)
                | Self::PlanCleanup(_)
        )
    }
    pub(super) fn opened(&self) -> Option<&Package> {
        match self {
            Self::PlanOperation(_, opened) | Self::Write(_, _, opened) => opened.as_deref(),
            _ => None,
        }
    }
    pub(super) fn operations(&self) -> Vec<Operation> {
        match self {
            Self::Write(operation, ..) => vec![operation.clone()],
            Self::UpgradeAll(operations, _)
            | Self::AutoUpgrade(operations, _)
            | Self::CleanAll(operations)
            | Self::CheckUpdates { operations, .. } => operations.clone(),
            Self::RetryCleans(items) => items
                .iter()
                .map(|item| Operation::Clean(item.id.clone()))
                .collect(),
            _ => vec![],
        }
    }
    pub(super) fn is_user_plan(&self) -> bool {
        matches!(
            self,
            Self::PlanOperation(..)
                | Self::PlanAdoption(..)
                | Self::PlanAdoptAll(..)
                | Self::PlanUpgrade(..)
        )
    }
}
/// How each change in a batch ended, kept as data so the summary, the
/// notice, failed rows and Retry all read the same facts.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Batch {
    /// What the changes are, such as "updates" or "cleanup tasks".
    pub(super) noun: &'static str,
    /// One per change, in the order they were asked for.
    pub(super) steps: Vec<Ended>,
    /// What people must still do, such as restarting after firmware.
    pub(super) note: Option<&'static str>,
}
/// How one change in a batch ended.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ended {
    /// The change as `operation_title` names it.
    pub(super) title: String,
    pub(super) outcome: Outcome,
    pub(super) said: Said,
    /// Why it didn't finish, as Activity keeps it: what `said` says,
    /// without anything a tool printed.
    pub(super) kept: Option<String>,
    /// It failed because of the change itself, so it would fail the same
    /// way again (see [`EngineError::blames_change`]).
    pub(super) blamed: bool,
}
/// What a cleanup task waiting for a build says.
pub(super) const WAITS_FOR_BUILD: &str =
    "Waits for a build that uses it to finish, then cleans on its own.";
/// How often cleanup tasks waiting for a build are tried again.
pub(super) const RETRY_CLEANS_EVERY: u64 = 60;
/// A cleanup task waiting for a build: the plan it was reviewed as, and
/// which change of which Activity runs it is, to settle once it runs.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WaitingClean {
    pub(super) item: CleanupItem,
    pub(super) activity: Vec<(u64, usize)>,
}
/// What a step has to say about how it ended.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Said {
    Completed,
    /// It finished before the cancel reached it, so its changes stay.
    KeptAfterCancel,
    /// Administrator access was refused. The advice depends on the
    /// permission option, so it is worded only when shown.
    Denied,
    /// Why it failed or was skipped, already in plain words.
    Because(String),
}
impl Said {
    pub(super) fn text(&self, sudo: bool) -> String {
        match self {
            Self::Completed => "Completed".into(),
            Self::KeptAfterCancel => {
                "Finished before it could be cancelled. Changes were kept.".into()
            }
            Self::Denied => plain_error(
                &EngineError::Execution(ExecutionError::AuthorizationDenied),
                None,
                sudo,
            ),
            Self::Because(reason) => reason.clone(),
        }
    }
}
impl Batch {
    pub(super) fn outcomes(&self) -> impl Iterator<Item = Outcome> + '_ {
        self.steps.iter().map(|step| step.outcome)
    }
    /// "Title: why" for each step that waits for a build or was left alone.
    pub(super) fn left_alone(&self, sudo: bool) -> impl Iterator<Item = String> + '_ {
        self.steps
            .iter()
            .filter(|step| matches!(step.outcome, Outcome::Waiting | Outcome::Skipped))
            .map(move |step| format!("{}: {}", step.title, step.said.text(sudo)))
    }
    /// Each step as Activity keeps it.
    pub(super) fn ended(&self) -> Vec<(Outcome, Option<String>)> {
        self.steps
            .iter()
            .map(|step| (step.outcome, step.kept.clone()))
            .collect()
    }
    /// "Completed 1 of 2 updates.", then each step and the note.
    pub(super) fn text(&self, sudo: bool) -> String {
        let done = self.outcomes().filter(|o| *o == Outcome::Finished).count();
        let mut text = format!("Completed {done} of {} {}.", self.steps.len(), self.noun);
        for step in &self.steps {
            text.push_str(&format!("\n{}: {}", step.title, step.said.text(sudo)));
        }
        if let Some(note) = self.note {
            text.push_str(&format!("\n{note}"));
        }
        text
    }
}
pub(super) struct Confirmed {
    pub(super) job: Job,
    pub(super) activity_id: Option<u64>,
    pub(super) cleanup_preview: Vec<CleanupItem>,
}
pub(super) enum Payload {
    /// An opened file or link, with what it says about itself.
    OpenPackage(Box<PackageDetails>),
    OpenRepository(RepositoryImport),
    Repositories(repositories::Report),
    Packages(PackageReport),
    BackgroundUpdates(PackageReport),
    RetryPackages(String, PackageReport),
    RetryFailedUpdates(Vec<String>, PackageReport),
    RetryCleanup(String, CleanupReport),
    RetrySources(String, Vec<Source>),
    Sources(Vec<Source>),
    Details(Box<PackageDetails>),
    Written(OperationOutcome),
    Batch(Batch),
    CheckedUpdates(Box<PackageReport>, Batch),
    Cleanup(CleanupReport),
    UpgradePreview(
        Vec<Operation>,
        usize,
        Option<AptUpgradePlan>,
        Option<Vec<Package>>,
    ),
    OperationPreview(
        Operation,
        Option<Box<TransactionPlan>>,
        Option<Box<Package>>,
    ),
    /// The cask package that adopts an app, its install and the adoption plan.
    AdoptionPreview(Box<Package>, Operation, Box<TransactionPlan>),
    /// The AppImages that can be moved in, each with its plan, and the
    /// names of those that can't any more.
    AdoptAllPreview(Vec<(Package, Operation, Box<TransactionPlan>)>, Vec<String>),
    ManifestExport(usize),
    ManifestPreview(manifest::Preview),
    CleanPreview(Vec<Operation>, Vec<CleanupItem>),
    CleanupPlan(CleanupItem),
    /// What automatic cleaning did: tasks finished and failed, and about
    /// how much it freed. `tasks` is what it ran, in order, each as it ended,
    /// and `started_at` when, for Activity.
    AutoCleaned {
        cleaned: usize,
        failed: usize,
        bytes: u64,
        tasks: Vec<(CleanupItem, Outcome, Option<String>)>,
        started_at: u64,
    },
    /// How cleanup tasks that waited for a build ended when tried again:
    /// the tasks, and one step for each.
    RetriedCleans(Vec<CleanupItem>, Batch),
}
pub(super) enum Reply {
    Progress(String),
    ProgressEvent(Event),
    /// A line of output from an Update all step that names a package.
    Output(String),
    /// What the failed steps of a batch printed, for the failure's details.
    FailureOutput(String),
    /// A cask whose update stopped for the administrator password.
    NeedsPassword(PackageId),
    /// The sources a streaming load asked, sent before its first partial.
    Asked(Vec<String>),
    /// The sources a preload's latest partial heard from: a preload keeps
    /// its rows for the end, but the section waiting on it names the rest.
    Answered(Vec<String>),
    Partial(PackageReport),
    CleanupPartial(CleanupReport),
    /// How many packages the search matched, sent before each search
    /// report that may carry only the best of them.
    Matches(usize),
    /// The rows for a report's packages, made on the worker before the
    /// report is sent, so the window never encodes thousands of them.
    Rows(Box<PreparedRows>),
    /// Every installed package, and whether update indexes were refreshed
    /// first. Only a refreshed inventory may stand in for Updates.
    Inventory(PackageReport, bool),
    DetailsPreview(Box<PackageDetails>),
    Done(Result<Payload, EngineError>),
    Engine(Box<Engine>),
}

pub(super) struct Worker {
    pub(super) handle: thread::JoinHandle<()>,
    pub(super) receiver: mpsc::Receiver<Reply>,
    pub(super) cancel: Cancellation,
    pub(super) job: Job,
}
/// Preloads one section on its own thread so opening it is instant and a
/// foreground search never waits behind it.
pub(super) struct PrefetchWorker {
    pub(super) handle: thread::JoinHandle<()>,
    pub(super) receiver: mpsc::Receiver<Reply>,
    pub(super) cancel: Cancellation,
    pub(super) view: String,
    pub(super) key: String,
    /// Sources or elevation changed, or a write started: drop its result.
    pub(super) stale: bool,
    /// The sources it asked, and those that answered so far.
    pub(super) asked: Vec<String>,
    pub(super) answered: Vec<String>,
    /// What its engine checked, so the next preload or search can reuse it.
    pub(super) scope: (Vec<String>, bool, Instant),
}
/// Loads one package's details while a search or section still streams,
/// so a selection never waits for the slowest package manager.
pub(super) struct DetailsWorker {
    pub(super) handle: thread::JoinHandle<()>,
    pub(super) receiver: mpsc::Receiver<Reply>,
    pub(super) cancel: Cancellation,
    pub(super) id: PackageId,
}
/// Saving or removing the system update approval: the reply is the
/// approval key, or why it failed.
pub(super) struct ApprovalWorker {
    pub(super) handle: thread::JoinHandle<()>,
    pub(super) receiver: mpsc::Receiver<Result<String, String>>,
}
pub(super) struct CatalogWorker {
    pub(super) handle: thread::JoinHandle<()>,
    pub(super) receiver: mpsc::Receiver<Vec<Source>>,
    pub(super) cancel: Cancellation,
}
