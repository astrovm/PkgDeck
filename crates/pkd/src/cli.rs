use crate::live::Live;
use crate::session::Session;
use clap::{Parser, Subcommand, ValueEnum};
use pkgdeck_core::{
    activity::{self, History, State},
    engine::*,
    host::{Authorization, Host},
    inspection::{audit, inspect_native, native_leftovers, OwnerState},
    manifest,
    package::*,
    process::{Cancellation, ExecutionError},
};
use serde_json::{json, Value};
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version = pkgdeck_core::VERSION,
    about = "Search, install, update, and clean up packages from every package manager",
    after_help = EXAMPLES
)]
pub struct Args {
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// Only use this source, such as apt or flatpak. Repeat to pick
    /// several; omit to use every available source. `pkd sources` lists
    /// them.
    #[arg(long, global = true, value_name = "SOURCE", hide_possible_values = true, value_parser = clap::builder::PossibleValuesParser::new(pkgdeck_core::backends::BACKEND_IDS))]
    pub from: Vec<String>,
    /// Pick a package architecture when the same name exists for several.
    #[arg(long, global = true)]
    pub arch: Option<String>,
    /// Pick the user or system installation.
    #[arg(long, global = true, value_enum)]
    pub scope: Option<InstallScope>,
    /// Approve changes without asking.
    #[arg(long, short = 'y', global = true)]
    pub yes: bool,
    /// How to get permission for system changes: an existing sudo login, or the desktop polkit prompt.
    #[arg(long, global = true, value_enum, default_value = "sudo")]
    pub auth: Auth,
    #[command(subcommand)]
    pub command: Option<Commands>,
}
#[derive(Clone, Copy, ValueEnum)]
pub enum InstallScope {
    User,
    System,
}
impl InstallScope {
    fn native(self) -> Scope {
        match self {
            Self::User => Scope::User {
                uid: rustix::process::getuid().as_raw(),
            },
            Self::System => Scope::System,
        }
    }
}
fn matches_scope(package: &Package, scope: Option<InstallScope>) -> bool {
    scope.is_none_or(|scope| scope.native() == package.id.scope)
}
fn is_hard_failure(failure: &BackendFailure) -> bool {
    !matches!(failure.error, EngineError::Unsupported { .. })
}
fn confirmation_declined() -> (Value, u8) {
    (
        json!({"error": "confirmation_declined", "message": "Cancelled. Nothing was changed."}),
        7,
    )
}
fn join_list(items: &[String], conjunction: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} {conjunction} {b}"),
        [rest @ .., last] => format!("{}, {conjunction} {last}", rest.join(", ")),
    }
}
impl Args {
    fn selector(&self, name: impl Into<String>) -> Selector {
        Selector {
            name: name.into(),
            // A single --from pins the backend; several restrict the engine to
            // that set and leave ambiguity resolution to the selector.
            backend: match self.from.as_slice() {
                [one] => Some(one.clone()),
                _ => None,
            },
            architecture: self.arch.clone(),
            scope: self.scope.map(InstallScope::native),
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Auth {
    Sudo,
    Polkit,
}
impl From<Auth> for Authorization {
    fn from(value: Auth) -> Self {
        match value {
            Auth::Sudo => Self::SudoNonInteractive,
            Auth::Polkit => Self::Polkit,
        }
    }
}
const EXAMPLES: &str = "\
Examples:
  pkd search vlc                  Find packages in every source
  pkd info cowsay                 Show one package
  pkd install cowsay              Install by exact name
  pkd install --from flatpak org.videolan.VLC
  pkd refresh                     Check for updates; installs nothing
  pkd update                      Check for updates, then install them
  pkd list --from npm             List what one source installed
  pkd completions bash > ~/.local/share/bash-completion/completions/pkd";
#[derive(Subcommand)]
pub enum Commands {
    /// Search packages by name or description. Best matches come first.
    Search {
        /// Words to look for.
        query: String,
    },
    /// Show details for one package, by exact name.
    Info {
        /// The exact package name, as `pkd search` shows it.
        name: String,
    },
    /// Install packages, by exact name.
    Install {
        /// Exact package names, as `pkd search` shows them.
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Remove installed packages.
    Remove {
        /// Installed package names, as `pkd list` shows them.
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Install available updates for the named packages, or everything.
    ///
    /// Uses the update information already on this machine and never checks
    /// for new updates: run `pkd refresh` first, or use `pkd update`.
    Upgrade {
        /// Installed packages to update. Omit to update everything.
        names: Vec<String>,
        /// Allow an APT full upgrade to remove packages.
        #[arg(long)]
        allow_removals: bool,
    },
    /// Check for updates, then install them: `pkd refresh`, then `pkd upgrade`.
    ///
    /// Takes the same names and options as `pkd upgrade`, and asks once.
    Update {
        /// Installed packages to update. Omit to update everything.
        names: Vec<String>,
        /// Allow an APT full upgrade to remove packages.
        #[arg(long)]
        allow_removals: bool,
    },
    /// Check every source for updates and list them. Installs nothing.
    ///
    /// Refreshes package lists (such as `apt update` or `brew update`) and
    /// fetches other update information, such as Apple's software updates.
    Refresh,
    /// List installed packages.
    List,
    /// List cleanup tasks, or run the ones you name.
    Clean {
        /// Task keys shown by `pkd clean`, such as apt:autoremove.
        targets: Vec<String>,
        /// Run every cleanup task.
        #[arg(long)]
        all: bool,
    },
    /// List package managers, whether they are available, and what they support.
    Sources,
    /// Check that PkgDeck can find and run your package managers.
    Doctor,
    /// List or manage repositories.
    Repos {
        #[command(subcommand)]
        command: Option<RepoCommand>,
    },
    /// Show which file runs for a command and which package installed it. Never runs the command.
    Inspect {
        /// A command name, such as `python3`, or a path.
        command: String,
    },
    /// Find apps installed more than once, and config files left behind by removed packages.
    Audit,
    /// Save your installed software to a file, or check a saved list on this machine.
    Inventory {
        #[command(subcommand)]
        command: InventoryCommand,
    },
    /// Keep brand-new releases out of `pkd upgrade` and automatic updates for a while.
    ///
    /// A defense against bad versions that get caught within days. System
    /// sources like APT never wait. Run without options to see the setting.
    ReleaseWait {
        /// How long a new release waits, like `12h`, `3d` or `2w`, or `on` or `off`.
        /// A number alone is days.
        time: Option<String>,
        /// Sources that shouldn't wait, such as a tool that ships every day.
        #[arg(long, value_name = "SOURCE")]
        skip: Vec<String>,
        /// Sources that should wait again.
        #[arg(long, value_name = "SOURCE")]
        no_skip: Vec<String>,
    },
    /// Print a shell completion script, for bash, zsh, or fish.
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}
/// Shells `pkd completions` can write a script for.
#[derive(Clone, Copy, ValueEnum)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}
impl From<Shell> for clap_complete::Shell {
    fn from(shell: Shell) -> Self {
        match shell {
            Shell::Bash => Self::Bash,
            Shell::Zsh => Self::Zsh,
            Shell::Fish => Self::Fish,
        }
    }
}
/// Writes the completion script for `shell` to `out`.
fn completions(shell: Shell, out: &mut dyn Write) {
    use clap::CommandFactory;
    clap_complete::generate(
        clap_complete::Shell::from(shell),
        &mut Args::command(),
        "pkd",
        out,
    );
}
#[derive(Subcommand)]
pub enum InventoryCommand {
    /// Save the named installed packages, or all of them if no names are given.
    Export {
        /// New file to write. An existing file is never overwritten.
        path: PathBuf,
        /// Installed packages to save. Omit to save everything.
        names: Vec<String>,
    },
    /// Check a saved list against this machine. Changes nothing.
    Preview {
        /// A list saved with `pkd inventory export`.
        path: PathBuf,
    },
}
#[derive(Subcommand)]
pub enum RepoCommand {
    /// List repositories.
    List,
    /// Add a Flatpak repository from an HTTPS .flatpakrepo URL.
    Add { name: String, url: String },
    /// Remove a Flatpak repository. Apps installed from it are kept.
    Remove { name: String },
    /// Enable a Flatpak or firmware repository.
    Enable { name: String },
    /// Disable a Flatpak or firmware repository.
    Disable { name: String },
    /// Set a Flatpak repository priority (0 to 9999, higher wins).
    Priority { name: String, priority: i32 },
    /// Open the Software Sources editor for APT.
    Edit,
}
impl Args {
    /// For `pkd repos`, its subcommand, if any.
    fn repos(&self) -> Option<Option<&RepoCommand>> {
        match &self.command {
            Some(Commands::Repos { command }) => Some(command.as_ref()),
            _ => None,
        }
    }
}
impl Commands {
    /// Package queries and changes; `--scope` means nothing to the rest.
    fn takes_scope(&self) -> bool {
        !matches!(
            self,
            Self::Refresh
                | Self::Sources
                | Self::Doctor
                | Self::Clean { .. }
                | Self::Inventory {
                    command: InventoryCommand::Preview { .. }
                }
        )
    }
    /// Commands that change installed software and so need approval.
    /// Refreshing package lists changes nothing you would review, so it runs
    /// without asking, like the app's background refresh.
    fn writes(&self) -> bool {
        matches!(self, Self::Repos { command: Some(command) } if !matches!(command, RepoCommand::List))
            || matches!(
                self,
                Self::Install { .. }
                    | Self::Remove { .. }
                    | Self::Upgrade { .. }
                    | Self::Update { .. }
            )
            || matches!(self.cleanup_request(), (targets, all) if all || !targets.is_empty())
    }
    /// The cleanup task keys asked for, and whether every task was.
    fn cleanup_request(&self) -> (&[String], bool) {
        match self {
            Self::Clean { targets, all } => (targets, *all),
            _ => (&[], false),
        }
    }
}
fn error_code(error: &EngineError) -> u8 {
    match error {
        EngineError::NotFound => 3,
        EngineError::Ambiguous(_) | EngineError::Incomplete(_) => 4,
        EngineError::Cancelled
        | EngineError::Execution(
            ExecutionError::Cancelled | ExecutionError::AuthorizationCancelled,
        ) => 7,
        EngineError::Execution(ExecutionError::AuthorizationDenied) => 5,
        EngineError::Execution(ExecutionError::LockBusy) => 6,
        _ => 1,
    }
}
fn failure(error: EngineError) -> (Value, u8) {
    let code = error_code(&error);
    let message = crate::presentation::error_message(&error);
    (json!({"error": error, "message": message}), code)
}
/// An install or upgrade limited to inventory-only sources, which never
/// install or upgrade. Removal goes on to planning: the source decides.
fn inventory_only_mutation(args: &Args) -> Option<EngineError> {
    let capability = match args.command.as_ref()? {
        Commands::Install { .. } => Capability::Install,
        Commands::Upgrade { .. } | Commands::Update { .. } => Capability::Upgrade,
        _ => return None,
    };
    if args
        .from
        .iter()
        .any(|id| !pkgdeck_core::backends::inventory_only(id))
    {
        return None;
    }
    args.from.first().map(|id| EngineError::Unsupported {
        backend: id.clone(),
        capability,
    })
}
/// What a typed package name is looked up for.
#[derive(Clone, Copy, PartialEq)]
enum Lookup {
    /// `info`: only packages a source confirmed have details.
    Details,
    /// `install`: an unverified registry offer counts when it is the only one.
    Install,
    /// `upgrade NAME`: installed packages only.
    Installed,
    /// `remove`: installed packages, and a macOS app by its path.
    Remove,
}
/// The package a typed name picks. `offers` are registry sources that
/// could also try the name but did not confirm it exists; they never make
/// a confirmed match ambiguous. On `NotFound`, `offers` says where the user
/// could still try.
struct Selection {
    result: Result<PackageId, EngineError>,
    offers: Vec<String>,
    update: Option<UpdateAvailability>,
}
fn select(
    engine: &mut Engine,
    args: &Args,
    name: &str,
    lookup: Lookup,
    cancel: &Cancellation,
) -> Selection {
    let report = if lookup == Lookup::Installed {
        engine.installed_for_mutation(cancel)
    } else if lookup == Lookup::Remove {
        engine.installed_for_removal(name, cancel)
    } else if lookup == Lookup::Install {
        engine.lookup_for_mutation(name, cancel)
    } else {
        engine.lookup(name, cancel)
    };
    let selector = args.selector(name);
    let result = report.select_confirmed(&selector, lookup == Lookup::Install);
    let offers = if lookup == Lookup::Install && selector.backend.is_none() {
        let chosen = result.as_ref().ok().map(|id| id.backend.as_str());
        report
            .offer_sources(&selector)
            .into_iter()
            .filter(|backend| Some(backend.as_str()) != chosen)
            .collect()
    } else {
        vec![]
    };
    let update = result.as_ref().ok().and_then(|id| {
        report
            .packages
            .iter()
            .find(|package| package.id == *id)
            .map(|package| package.update.clone())
    });
    Selection {
        result,
        offers,
        update,
    }
}
/// "npm, pipx" → "--from npm or --from pipx".
fn from_flags(sources: &[String]) -> String {
    let flags: Vec<_> = sources.iter().map(|s| format!("--from {s}")).collect();
    join_list(&flags, "or")
}
/// "npm, Cargo, and pipx", by display name.
fn source_list(sources: &[String]) -> String {
    let names: Vec<_> = sources
        .iter()
        .map(|s| pkgdeck_core::backends::display_name(s).to_string())
        .collect();
    join_list(&names, "and")
}

#[cfg(test)]
pub fn dispatch(
    engine: &mut Engine,
    args: &Args,
    cancel: &Cancellation,
    confirm: &mut dyn FnMut(&[Operation]) -> bool,
    events: &mut dyn FnMut(Event),
) -> (Value, u8) {
    dispatch_with(engine, args, None, cancel, confirm, &mut |_| Ok(()), events)
}
/// `authorize` runs once approved changes are about to start, so a password
/// prompt comes after the review and never before it.
/// Changes are recorded in `history`, when there is one.
pub fn dispatch_with(
    engine: &mut Engine,
    args: &Args,
    history: Option<&History>,
    cancel: &Cancellation,
    confirm: &mut dyn FnMut(&[Operation]) -> bool,
    authorize: &mut dyn FnMut(&[Operation]) -> Result<(), EngineError>,
    events: &mut dyn FnMut(Event),
) -> (Value, u8) {
    let command = args.command.as_ref().expect("CLI command");
    if args.scope.is_some() && !command.takes_scope() {
        return (
            json!({"error": "--scope applies to package queries and operations, not source or cleanup operations"}),
            2,
        );
    }
    match command {
        Commands::Refresh => refresh_report(engine, args, history, cancel, authorize, events),
        // Refresh, then upgrade from what it found, with one review. A full
        // update stops if any source couldn't refresh, as a full upgrade
        // stops on a source it can't read. A named update refuses only
        // packages from such a source: its stale lists could hide the new
        // version.
        Commands::Update {
            names,
            allow_removals,
        } => {
            if let Some(error) = inventory_only_mutation(args) {
                return failure(error);
            }
            let refreshed = match refresh_sources(engine, args, history, cancel, authorize, events)
            {
                Ok(refreshed) => refreshed,
                Err(error) => return failure(error),
            };
            let failures: Vec<_> = refreshed
                .failed
                .iter()
                .chain(&refreshed.index_failures)
                .cloned()
                .collect();
            let (mut data, code) = if names.is_empty() && !failures.is_empty() {
                failure(EngineError::Incomplete(failures.clone()))
            } else {
                let upgrade = Commands::Upgrade {
                    names: names.clone(),
                    allow_removals: *allow_removals,
                };
                let asks = Asks {
                    confirm,
                    authorize,
                    events,
                };
                dispatch_command(engine, args, &upgrade, &failures, history, cancel, asks)
            };
            data["refresh"] = json!({
                "operations": refreshed.operations,
                "failures": refreshed.index_failures,
            });
            // Upgrades that worked beside a failed refresh are a partial result.
            let code = if code == 0 && !failures.is_empty() {
                8
            } else {
                code
            };
            (data, code)
        }
        command => dispatch_command(
            engine,
            args,
            command,
            &[],
            history,
            cancel,
            Asks {
                confirm,
                authorize,
                events,
            },
        ),
    }
}
/// What a refresh did, for its report or for the upgrade `update` runs next.
struct Refreshed {
    /// Each refresh operation and its result, as `operations` shows them.
    operations: Vec<Value>,
    /// Sources whose refresh operation failed.
    failed: Vec<BackendFailure>,
    /// Update indexes that couldn't be fetched.
    index_failures: Vec<BackendFailure>,
    /// The refresh operations' exit code.
    code: u8,
}
/// Fetch every update index, then refresh package lists. Only sources that
/// keep package lists can refresh them; the rest, such as npm, check for
/// updates whenever they list, even when asked for by name. Missing
/// managers are skipped unless they were asked for by name. A source whose
/// refresh operation fetches
/// its index too (Homebrew's `brew update`) fetches once. Refreshing
/// changes nothing you would review, so it runs without asking, like the
/// app's background refresh.
fn refresh_sources(
    engine: &mut Engine,
    args: &Args,
    history: Option<&History>,
    cancel: &Cancellation,
    authorize: &mut dyn FnMut(&[Operation]) -> Result<(), EngineError>,
    events: &mut dyn FnMut(Event),
) -> Result<Refreshed, EngineError> {
    let mut operations = Vec::new();
    for source in engine.discover(cancel) {
        match source.availability {
            Ok(Availability::Available) if source.capabilities.contains(&Capability::Refresh) => {
                operations.push(Operation::Refresh {
                    backend: source.backend,
                })
            }
            Ok(Availability::Unavailable(reason)) if !args.from.is_empty() => {
                return Err(EngineError::Unavailable {
                    backend: source.backend,
                    reason,
                })
            }
            Err(error) if !args.from.is_empty() => return Err(error),
            _ => {}
        }
    }
    // Before the operations, while the spinner still says what is happening.
    let refreshing: Vec<_> = operations
        .iter()
        .map(|operation| operation.backend().to_string())
        .collect();
    let index_failures = engine.refresh_update_indexes(&refreshing, cancel);
    if !operations.is_empty() {
        authorize(&operations)?;
    }
    // `brew update` refreshes formulae and casks together: with both
    // sources, it runs once and its result stands for both.
    let shared = ["homebrew", "homebrew-cask"].iter().all(|id| {
        operations
            .iter()
            .any(|operation| operation.backend() == *id)
    });
    let run: Vec<Operation> = operations
        .iter()
        .filter(|operation| !(shared && operation.backend() == "homebrew-cask"))
        .cloned()
        .collect();
    let mut results = execute(engine, history, &run, vec![], cancel, events);
    if shared {
        let brew = run
            .iter()
            .position(|operation| operation.backend() == "homebrew")
            .expect("both Homebrew sources refresh");
        let cask = operations
            .iter()
            .position(|operation| operation.backend() == "homebrew-cask")
            .expect("both Homebrew sources refresh");
        let result = results[brew].clone();
        results.insert(cask, result);
    }
    let failed = operations
        .iter()
        .zip(&results)
        .filter_map(|(operation, result)| {
            result.as_ref().err().map(|error| BackendFailure {
                backend: operation.backend().into(),
                error: error.clone(),
            })
        })
        .collect();
    Ok(Refreshed {
        code: exit_code(&results),
        operations: results_json(operations, results),
        failed,
        index_failures,
    })
}
/// `pkd refresh`: refresh, then list the updates `pkd upgrade` would
/// install. Sources that couldn't be refreshed or read make it partial.
fn refresh_report(
    engine: &mut Engine,
    args: &Args,
    history: Option<&History>,
    cancel: &Cancellation,
    authorize: &mut dyn FnMut(&[Operation]) -> Result<(), EngineError>,
    events: &mut dyn FnMut(Event),
) -> (Value, u8) {
    let refreshed = match refresh_sources(engine, args, history, cancel, authorize, events) {
        Ok(refreshed) => refreshed,
        Err(error) => return failure(error),
    };
    let report = engine.installed_for_mutation(cancel);
    let mut failures = refreshed.index_failures;
    failures.extend(report.failures);
    let kept_back: Vec<_> = report
        .packages
        .iter()
        .filter(|p| p.update == UpdateAvailability::KeptBack)
        .collect();
    let (waiting, updates): (Vec<_>, Vec<_>) = report
        .packages
        .iter()
        .filter(|p| p.update == UpdateAvailability::Available)
        .partition(|p| p.waiting());
    let code = if refreshed.code == 0 && !failures.is_empty() {
        8
    } else {
        refreshed.code
    };
    (
        json!({"operations": refreshed.operations, "updates": updates, "waiting": waiting,
            "kept_back": kept_back, "failures": failures}),
        code,
    )
}
/// Every command but `refresh` and `update`, plus the upgrade `update` runs
/// after its refresh, with the sources that refresh failed for.
/// How a command checks with the person running it: it asks to go ahead,
/// asks for access once approved, and shows its progress.
struct Asks<'a> {
    confirm: &'a mut dyn FnMut(&[Operation]) -> bool,
    authorize: &'a mut dyn FnMut(&[Operation]) -> Result<(), EngineError>,
    events: &'a mut dyn FnMut(Event),
}
fn dispatch_command(
    engine: &mut Engine,
    args: &Args,
    command: &Commands,
    refresh_failures: &[BackendFailure],
    history: Option<&History>,
    cancel: &Cancellation,
    Asks {
        confirm,
        authorize,
        events,
    }: Asks,
) -> (Value, u8) {
    match command {
        Commands::Repos { .. } => {
            return (
                json!({"error": "repository commands use the native repository service"}),
                2,
            )
        }
        Commands::Sources => {
            let sources = engine.discover(cancel);
            let code = if sources.iter().any(|s| s.availability.is_err()) {
                1
            } else {
                0
            };
            return (json!({"sources": sources}), code);
        }
        Commands::Search { query } => {
            let mut report = engine.search(query, cancel);
            report
                .packages
                .retain(|p| !unverified_search_offer(p) && matches_scope(p, args.scope));
            rank_search_matches(&mut report.packages, query);
            // A source that can't search is a note, not a failed search.
            let code = if report.failures.iter().any(is_hard_failure) {
                8
            } else {
                0
            };
            return (json!(report), code);
        }
        Commands::List => {
            let mut report = engine.installed(cancel);
            report.packages.retain(|p| matches_scope(p, args.scope));
            let code = if report.failures.is_empty() { 0 } else { 8 };
            return (json!(report), code);
        }
        Commands::Inventory { command } => {
            return match command {
                InventoryCommand::Export { path, names } => {
                    let mut report = engine.installed(cancel);
                    if !report.failures.is_empty() {
                        return failure(EngineError::Incomplete(report.failures));
                    }
                    report.packages.retain(|package| {
                        matches_scope(package, args.scope)
                            && args
                                .arch
                                .as_ref()
                                .is_none_or(|arch| arch == &package.id.architecture)
                    });
                    let selected: Result<Vec<_>, _> = names
                        .iter()
                        .map(|name| report.select(&args.selector(name)))
                        .collect();
                    let selected = match selected {
                        Ok(selected) => selected,
                        Err(error) => return failure(error),
                    };
                    match manifest::export(&report.packages, &selected).and_then(|document| {
                        manifest::write_new(path, &document)?;
                        Ok(document.packages.len())
                    }) {
                        Ok(count) => (json!({"manifest_export":{"path":path,"packages":count}}), 0),
                        Err(error) => (json!({"error":error.to_string()}), 1),
                    }
                }
                InventoryCommand::Preview { path } => match manifest::read(path)
                    .and_then(|document| manifest::inspect(engine, &document, cancel))
                {
                    Ok(preview) => {
                        let incomplete = preview.incomplete();
                        (
                            json!({"manifest_preview":preview}),
                            if incomplete { 8 } else { 0 },
                        )
                    }
                    Err(error) => (json!({"error":error.to_string()}), 1),
                },
            };
        }
        Commands::Info { name } => {
            return match select(engine, args, name, Lookup::Details, cancel)
                .result
                .and_then(|id| engine.details(&id, cancel))
            {
                Ok(details) => (json!(details), 0),
                Err(e) => failure(e),
            }
        }
        Commands::Inspect { command } => {
            let mut inventory = engine.installed(cancel);
            if args.from.is_empty() {
                inventory
                    .failures
                    .retain(|failure| !matches!(failure.error, EngineError::Unavailable { .. }));
            }
            inventory
                .packages
                .retain(|package| matches_scope(package, args.scope));
            let host = Host::current();
            let mut result = inspect_native(&host, command, &inventory.packages, cancel);
            // Owners found from a manager's own folders (Homebrew's Cellar,
            // pipx venvs, …) name sources whose inventories weren't read up
            // front; read just those, then match again.
            if let Ok(report) = &result {
                let extra: Vec<String> = report
                    .candidates
                    .iter()
                    .flat_map(|candidate| &candidate.owners)
                    .filter(|owner| owner.state == OwnerState::Unmatched)
                    .map(|owner| owner.manager.clone())
                    .filter(|manager| args.from.is_empty() || args.from.contains(manager))
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let auth = args.auth.into();
                let more = (!extra.is_empty())
                    .then(|| pkgdeck_core::backends::native_engine(&extra, false, auth, cancel))
                    .and_then(Result::ok);
                if let Some(mut more) = more {
                    let more = more.installed(cancel);
                    inventory.packages.extend(
                        more.packages
                            .into_iter()
                            .filter(|package| matches_scope(package, args.scope)),
                    );
                    inventory
                        .failures
                        .extend(more.failures.into_iter().filter(|failure| {
                            !matches!(failure.error, EngineError::Unavailable { .. })
                        }));
                    result = inspect_native(&host, command, &inventory.packages, cancel);
                }
            }
            let code = if inventory.failures.is_empty() { 0 } else { 8 };
            return match result {
                Ok(report) => (
                    json!({"inspection": report, "failures": inventory.failures}),
                    code,
                ),
                Err(error) => failure(error.into()),
            };
        }
        Commands::Audit => {
            let mut inventory = engine.installed(cancel);
            inventory
                .packages
                .retain(|package| matches_scope(package, args.scope));
            let code = if inventory.failures.is_empty() { 0 } else { 8 };
            return (
                json!({"audit": audit(&inventory.packages, native_leftovers(&Host::current())), "failures": inventory.failures}),
                code,
            );
        }
        Commands::Doctor => {
            return (
                json!({"error": "doctor only prints text; run it without --json"}),
                2,
            )
        }
        Commands::Clean { targets, all } if targets.is_empty() && !all => {
            let report = engine.cleanup(cancel);
            let code = if report.failures.iter().any(is_hard_failure) {
                8
            } else {
                0
            };
            return (json!(report), code);
        }
        _ => (),
    }
    if let Some(error) = inventory_only_mutation(args) {
        return failure(error);
    }
    // A typed name no source confirmed, with the registries that could try it.
    let mut missing: Option<(String, Vec<String>)> = None;
    // Registry sources that could also try a name a catalog source matched.
    let mut alternatives: Vec<(Operation, Vec<String>)> = Vec::new();
    // What each chosen cleanup task is called, for Activity: once it's
    // done, its title can't be found again.
    let mut titles = std::collections::BTreeMap::new();
    // New releases `pkd upgrade` left out, too new to install yet.
    let mut waiting = 0;
    let planned = (|| -> Result<Vec<Operation>, EngineError> {
        match command {
            // Reads what the last refresh found; `update` refreshes first.
            Commands::Upgrade { names, .. } if names.is_empty() => {
                let report = engine.installed_for_mutation(cancel);
                if !report.failures.is_empty() {
                    return Err(EngineError::Incomplete(report.failures));
                }
                let is_waiting = |p: &Package| {
                    p.update == UpdateAvailability::Available
                        && p.waiting()
                        && !pkgdeck_core::backends::inventory_only(&p.id.backend)
                        && args.arch.as_ref().is_none_or(|a| a == &p.id.architecture)
                        && matches_scope(p, args.scope)
                };
                waiting = report.packages.iter().filter(|p| is_waiting(p)).count();
                // A source with a release still waiting updates the others
                // one by one, since updating the whole source would bring
                // that release along.
                let waiting_sources: std::collections::BTreeSet<String> = report
                    .packages
                    .iter()
                    .filter(|p| is_waiting(p))
                    .map(|p| p.id.backend.clone())
                    .collect();
                if args.arch.is_some() || args.scope.is_some() {
                    return Ok(report
                        .packages
                        .into_iter()
                        .filter(|p| {
                            p.update == UpdateAvailability::Available
                                && !p.waiting()
                                && args.arch.as_ref().is_none_or(|a| a == &p.id.architecture)
                                && matches_scope(p, args.scope)
                        })
                        .map(|p| Operation::Upgrade(p.id))
                        .collect());
                }
                let mut operations = Vec::new();
                for package in report
                    .packages
                    .into_iter()
                    .filter(|p| p.update == UpdateAvailability::Available && !p.waiting())
                    .filter(|p| !pkgdeck_core::backends::inventory_only(&p.id.backend))
                {
                    let operation =
                        if pkgdeck_core::backends::per_package_upgrades(&package.id.backend)
                            || waiting_sources.contains(&package.id.backend)
                        {
                            Operation::Upgrade(package.id)
                        } else {
                            Operation::UpgradeAll {
                                backend: package.id.backend,
                            }
                        };
                    if !operations.contains(&operation) {
                        operations.push(operation);
                    }
                }
                Ok(operations)
            }
            Commands::Install { names }
            | Commands::Remove { names }
            | Commands::Upgrade { names, .. } => {
                let mut operations = Vec::new();
                let lookup = match command {
                    Commands::Install { .. } => Lookup::Install,
                    Commands::Remove { .. } => Lookup::Remove,
                    _ => Lookup::Installed,
                };
                for name in names {
                    let selection = select(engine, args, name, lookup, cancel);
                    let id = match selection.result {
                        Ok(id) => id,
                        Err(error) => {
                            if matches!(error, EngineError::NotFound)
                                && !selection.offers.is_empty()
                            {
                                missing = Some((name.clone(), selection.offers));
                            }
                            return Err(error);
                        }
                    };
                    if let Some(failure) = refresh_failures
                        .iter()
                        .find(|failure| failure.backend == id.backend)
                    {
                        return Err(failure.error.clone());
                    }
                    if lookup == Lookup::Installed {
                        match selection.update {
                            Some(UpdateAvailability::Current) => continue,
                            Some(UpdateAvailability::KeptBack) => {
                                return Err(EngineError::Refused {
                                    backend: id.backend,
                                    refusal: Refusal::Explained(format!(
                                        "APT kept back {}.",
                                        id.name
                                    )),
                                });
                            }
                            _ => {}
                        }
                    }
                    let operation = match command {
                        Commands::Install { .. } => Operation::Install(id),
                        Commands::Remove { .. } => Operation::Remove(id),
                        _ => Operation::Upgrade(id),
                    };
                    if !selection.offers.is_empty() {
                        alternatives.push((operation.clone(), selection.offers));
                    }
                    if !operations.contains(&operation) {
                        operations.push(operation);
                    }
                }
                Ok(operations)
            }
            // Only cleanup with named tasks, or --all, is left.
            _ => {
                let (targets, all) = command.cleanup_request();
                let report = engine.cleanup(cancel);
                let hard_failures: Vec<_> = report
                    .failures
                    .into_iter()
                    .filter(is_hard_failure)
                    .collect();
                if !hard_failures.is_empty() {
                    return Err(EngineError::Incomplete(hard_failures));
                }
                let requested: std::collections::BTreeSet<_> = targets.iter().cloned().collect();
                let mut items: Vec<_> = report
                    .items
                    .into_iter()
                    // Data, such as container volumes, only goes by name.
                    .filter(|item| {
                        (all && item.kind.in_clean_all())
                            || requested.contains(&format!("{}:{}", item.id.backend, item.id.key))
                    })
                    .collect();
                // An installed app's own data isn't listed, only named:
                // `flatpak:data:org.example.App`.
                for target in &requested {
                    let Some((backend, key)) = target.split_once(':') else {
                        continue;
                    };
                    let id = CleanupId {
                        backend: backend.into(),
                        key: key.into(),
                    };
                    if pkgdeck_core::backends::is_data_key(key)
                        && !items.iter().any(|item| item.id == id)
                    {
                        items.push(engine.cleanup_plan(&id, cancel)?);
                    }
                }
                let operations: Vec<_> = items
                    .into_iter()
                    .map(|item| {
                        titles.insert(item.id.clone(), item.title);
                        Operation::Clean(item.id)
                    })
                    .collect();
                if !all && operations.len() != requested.len() {
                    return Err(EngineError::NotFound);
                }
                Ok(operations)
            }
        }
    })();
    let operations = match planned {
        Ok(ops) => ops,
        Err(e) => {
            let (mut data, code) = failure(e);
            if let Some((name, offers)) = missing {
                data["message"] = json!(format!(
                    "No package named {name} was found. PkgDeck can't confirm names in {sources}, but they can try to install it by name: add {flags}.",
                    name = crate::presentation::clean(&name),
                    sources = source_list(&offers),
                    flags = from_flags(&offers)
                ));
                data["offers"] = json!(offers);
            }
            return (data, code);
        }
    };
    // Updates that have to join the chosen ones, so the review lists them.
    let operations = engine.with_lockstep(&operations, cancel);
    // A change its source can't make, such as removing firmware, and any
    // change but removal on an inventory-only source, is refused before
    // confirmation, progress events, and activity history rather than by
    // execute's capability check after approval.
    if let Some(operation) = operations.iter().find(|operation| {
        !engine.supports(operation.backend(), operation.capability())
            || (pkgdeck_core::backends::inventory_only(operation.backend())
                && !matches!(operation, Operation::Remove(_)))
    }) {
        return failure(EngineError::Unsupported {
            backend: operation.backend().into(),
            capability: operation.capability(),
        });
    }
    for (operation, offers) in alternatives {
        events(Event::Progress {
            operation,
            progress: Progress::Message(format!(
                "{} may also have this name. To use {} instead, add {}.",
                source_list(&offers),
                if offers.len() == 1 {
                    "it"
                } else {
                    "one of them"
                },
                from_flags(&offers)
            )),
        });
    }
    if let Some(operation) = operations.iter().find(
        |operation| matches!(operation, Operation::UpgradeAll { backend } if backend == "apt"),
    ) {
        let plan = match engine.plan_apt_upgrade(cancel) {
            Ok(plan) => plan,
            Err(error) => return failure(error),
        };
        if let Err(error) = plan.check_no_downgrades() {
            return failure(error);
        }
        events(Event::Progress {
            operation: operation.clone(),
            // Shown under "Update all apt packages"; empty sections add nothing.
            progress: Progress::Message(
                plan.summary()
                    .lines()
                    .filter(|line| !line.ends_with(": none"))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        });
        if !plan.removals.is_empty()
            && !matches!(
                command,
                Commands::Upgrade {
                    allow_removals: true,
                    ..
                }
            )
        {
            return (
                json!({"error": "apt_removals_require_consent", "message": "This upgrade would remove packages. Review the plan, then add --allow-removals to approve.", "plan": plan}),
                2,
            );
        }
    }
    for operation in &operations {
        if let Operation::Upgrade(id) = operation {
            if id.backend == "fwupd" {
                match engine.details(id, cancel) {
                    Ok(details) => events(Event::Progress {
                        operation: operation.clone(),
                        progress: Progress::Message(format!(
                            "{}: {}",
                            details.package.display_name, details.package.summary
                        )),
                    }),
                    Err(error) => return failure(error),
                }
            }
        }
    }
    if !operations.is_empty() && !args.yes && !confirm(&operations) {
        return confirmation_declined();
    }
    if !operations.is_empty() {
        if let Err(error) = authorize(&operations) {
            return failure(error);
        }
    }
    let names = operations
        .iter()
        .map(|operation| match operation {
            Operation::Clean(id) => titles.get(id).cloned(),
            _ => None,
        })
        .collect();
    let results = execute(engine, history, &operations, names, cancel, events);
    let code = exit_code(&results);
    let mut data = json!({ "operations": results_json(operations, results) });
    if waiting > 0 {
        data["waiting"] = json!(waiting);
    }
    (data, code)
}
/// Run approved operations, recording them in `history` when there is one,
/// under `names` when known.
fn execute(
    engine: &mut Engine,
    history: Option<&History>,
    operations: &[Operation],
    names: Vec<Option<String>>,
    cancel: &Cancellation,
    events: &mut dyn FnMut(Event),
) -> Vec<Result<OperationOutcome, EngineError>> {
    // Nothing to run leaves no entry: the drawer would show a bare "Change".
    let activity_id = history
        .filter(|_| !operations.is_empty())
        .and_then(|store| {
            store
                .begin("cli", operations.to_vec(), names, State::Running)
                .ok()
        });
    let results = engine.execute_batch(operations, cancel, events);
    if let (Some(store), Some(id)) = (history, activity_id) {
        let _ = store.finish(id, results.iter().map(activity::ended).collect());
    }
    results
}
/// 0 when every change worked or was skipped, 8 when some worked and
/// others failed, else the first failure's code.
fn exit_code(results: &[Result<OperationOutcome, EngineError>]) -> u8 {
    let mut failures = results
        .iter()
        .filter(|result| !skipped(result))
        .filter_map(|result| result.as_ref().err());
    match failures.next() {
        None => 0,
        Some(_) if results.iter().any(Result::is_ok) => 8,
        Some(first) => error_code(first),
    }
}
/// Whether PkgDeck left a change alone, like a cleanup task a build uses.
/// Nothing went wrong: Activity calls it skipped too.
pub(crate) fn skipped(result: &Result<OperationOutcome, EngineError>) -> bool {
    activity::ended(result).0 == activity::Outcome::Skipped
}
/// Each change with its result, and a readable message when it failed.
fn results_json(
    operations: Vec<Operation>,
    results: Vec<Result<OperationOutcome, EngineError>>,
) -> Vec<Value> {
    operations
        .into_iter()
        .zip(results)
        .map(|(operation, result)| match &result {
            Ok(_) => json!({"operation": operation, "result": result}),
            Err(error) => {
                let mut item = json!({
                    "operation": operation,
                    "result": result,
                    "message": crate::presentation::error_message(error),
                });
                if skipped(&result) {
                    item["skipped"] = json!(true);
                }
                item
            }
        })
        .collect()
}
pub(crate) fn color_for(stream: &impl IsTerminal) -> bool {
    stream.is_terminal()
        && std::env::var_os("NO_COLOR").is_none()
        && std::env::var("TERM").is_ok_and(|term| term != "dumb")
}
/// `results_shown` means each change already got its own line on stderr, so
/// stdout only needs the closing summary.
fn emit(args: &Args, data: Value, code: u8, results_shown: bool) -> u8 {
    let text = if args.json {
        serde_json::to_string(&json!({"schema_version":1,"exit_code":code,"data":data}))
            .expect("serializable result")
    } else {
        let color = color_for(&io::stdout());
        if results_shown && data["operations"].is_array() {
            format!(
                "\n{}",
                crate::presentation::operations_summary(&data, color)
            )
        } else {
            let width = if io::stdout().is_terminal() {
                rustix::termios::tcgetwinsize(io::stdout())
                    .map_or(100, |size| usize::from(size.ws_col))
            } else {
                100
            };
            crate::presentation::human(&data, width, color)
        }
    };
    if writeln!(io::stdout().lock(), "{text}").is_err() {
        return 1;
    }
    code
}
/// What the spinner says while a command reads from package managers.
fn working_label(command: &Commands) -> Option<String> {
    Some(match command {
        Commands::Search { query } => {
            format!("Searching for {}", crate::presentation::clean(query))
        }
        Commands::Info { name } => format!("Looking up {}", crate::presentation::clean(name)),
        Commands::Inspect { command } => {
            format!("Inspecting {}", crate::presentation::clean(command))
        }
        Commands::List | Commands::Inventory { .. } => "Reading installed packages".into(),
        Commands::Audit => "Looking for duplicates and leftovers".into(),
        Commands::Sources => "Checking package managers".into(),
        Commands::Refresh | Commands::Update { .. } => "Checking for updates".into(),
        Commands::Upgrade { names, .. } if names.is_empty() => "Reading available updates".into(),
        Commands::Install { .. } | Commands::Remove { .. } | Commands::Upgrade { .. } => {
            "Finding packages".into()
        }
        Commands::Clean { .. } => "Looking for cleanup tasks".into(),
        Commands::Repos { .. } => "Reading repositories".into(),
        Commands::Doctor | Commands::Completions { .. } | Commands::ReleaseWait { .. } => {
            return None
        }
    })
}
fn repository_command(
    args: &Args,
    command: Option<&RepoCommand>,
    cancel: &Cancellation,
    live: &Live,
) -> (Value, u8) {
    use pkgdeck_core::{backends::NativeTransport, host::Host};
    let transport = NativeTransport {
        host: Host::current(),
        authorization: args.auth.into(),
    };
    repository_dispatch(
        &transport,
        std::path::Path::new("/"),
        args,
        command,
        cancel,
        &mut |label| {
            live.clear();
            eprintln!("{}", crate::presentation::clean(label));
            crate::session::ask("Apply this repository change?", &mut io::stdin().lock())
        },
    )
}
fn repository_dispatch(
    transport: &impl pkgdeck_core::backends::Transport,
    root: &std::path::Path,
    args: &Args,
    command: Option<&RepoCommand>,
    cancel: &Cancellation,
    confirm: &mut dyn FnMut(&str) -> bool,
) -> (Value, u8) {
    use pkgdeck_core::repositories::{self, Action, Change};
    let (name, change) = match command {
        None | Some(RepoCommand::List) => {
            let report = repositories::list_selected(
                transport,
                root,
                cancel,
                &args.from,
                args.scope.map(InstallScope::native).as_ref(),
            );
            let code = if report.errors.is_empty() { 0 } else { 8 };
            return (json!(report), code);
        }
        Some(RepoCommand::Add { name, url }) => (name.clone(), Change::Add { url: url.clone() }),
        Some(RepoCommand::Remove { name }) => (name.clone(), Change::Remove),
        Some(RepoCommand::Enable { name }) => (name.clone(), Change::SetEnabled { enabled: true }),
        Some(RepoCommand::Disable { name }) => {
            (name.clone(), Change::SetEnabled { enabled: false })
        }
        Some(RepoCommand::Priority { name, priority }) => (
            name.clone(),
            Change::SetPriority {
                priority: *priority,
            },
        ),
        Some(RepoCommand::Edit) => ("sources".into(), Change::OpenEditor),
    };
    let [backend] = args.from.as_slice() else {
        return (
            json!({"error": "choose one package manager with --from"}),
            2,
        );
    };
    let scope = args.scope.map(InstallScope::native).unwrap_or_else(|| {
        if backend == "flatpak" {
            InstallScope::User.native()
        } else {
            Scope::System
        }
    });
    let action = Action {
        backend: backend.clone(),
        name,
        scope,
        change,
    };
    if let Err(error) = action.validate() {
        return failure(error);
    }
    if !args.yes && !confirm(&action.label()) {
        return confirmation_declined();
    }
    match repositories::apply(transport, &action, cancel) {
        Ok(()) => (json!({"message": "Repository operation completed"}), 0),
        Err(error) => failure(error),
    }
}
/// A wait like `12h`, `3d` or `2w`, in hours. A number alone is days.
fn wait_hours(text: &str) -> Option<u32> {
    let (number, size) = match text.as_bytes().last()? {
        b'h' => (&text[..text.len() - 1], 1),
        b'd' => (&text[..text.len() - 1], 24),
        b'w' => (&text[..text.len() - 1], 168),
        _ => (text, 24),
    };
    number
        .parse::<u32>()
        .ok()?
        .checked_mul(size)
        .filter(|hours| pkgdeck_core::release_wait::HOUR_RANGE.contains(hours))
}
/// `pkd release-wait`: shows the setting, after changing what was asked.
fn release_wait_command(
    path: Option<&std::path::Path>,
    time: Option<&str>,
    skip: &[String],
    no_skip: &[String],
) -> (Value, u8) {
    use pkgdeck_core::release_wait::{can_wait, ReleaseWait};
    let refuse = |message: String| (json!({"error": "invalid_input", "message": message}), 2);
    let Some(path) = path else {
        return refuse("No home folder to keep the setting in.".into());
    };
    let mut wait = ReleaseWait::load(path);
    match time {
        None => {}
        Some("off") => wait.enabled = false,
        Some("on") => wait.enabled = true,
        Some(time) => {
            let Some(hours) = wait_hours(time) else {
                return refuse(
                    "Expected a time from 1h to 1 year, like 12h, 3d or 2w, or on or off.".into(),
                );
            };
            wait.enabled = true;
            wait.hours = hours;
        }
    }
    if let Some(source) = skip.iter().find(|source| !can_wait(source)) {
        return refuse(format!("{source} never waits, so it can't be skipped."));
    }
    wait.skipped.extend(skip.iter().cloned());
    wait.skipped.retain(|source| !no_skip.contains(source));
    wait.skipped.sort();
    wait.skipped.dedup();
    if time.is_some() || !skip.is_empty() || !no_skip.is_empty() {
        if let Err(error) = wait.save(path) {
            return (
                json!({"error": "not_saved", "message": format!("Couldn't save the setting: {}", pkgdeck_core::process::without_os_code(&error.to_string()))}),
                1,
            );
        }
    }
    (json!({"release_wait": wait}), 0)
}
pub fn run(args: &Args) -> u8 {
    if let Some(Commands::Completions { shell }) = args.command {
        completions(shell, &mut io::stdout().lock());
        return 0;
    }
    if let Some(Commands::ReleaseWait {
        time,
        skip,
        no_skip,
    }) = &args.command
    {
        let path = pkgdeck_core::release_wait::ReleaseWait::default_path();
        let (data, code) = release_wait_command(path.as_deref(), time.as_deref(), skip, no_skip);
        return emit(args, data, code, false);
    }
    if let Some(error) = inventory_only_mutation(args) {
        let (data, code) = failure(error);
        return emit(args, data, code, false);
    }
    if args.command.as_ref().is_some_and(Commands::writes)
        && !args.yes
        && (args.json || !io::stdin().is_terminal() || !io::stdout().is_terminal())
    {
        return emit(
            args,
            json!({"error":"confirmation_required","message":"add --yes to approve changes in JSON or non-interactive mode"}),
            2,
            false,
        );
    }
    struct SignalGuard(signal_hook::SigId);
    impl Drop for SignalGuard {
        fn drop(&mut self) {
            signal_hook::low_level::unregister(self.0);
        }
    }
    let cancel = Cancellation::default();
    // Registration only fails for signals a process may not handle.
    let _signal = SignalGuard(
        signal_hook::flag::register(signal_hook::consts::SIGINT, cancel.flag())
            .expect("SIGINT can be handled"),
    );
    let command = args.command.as_ref().expect("CLI command");
    // JSON output stays machine-only: no spinner or result lines on stderr.
    let live = if args.json {
        Live::off()
    } else {
        Live::new(color_for(&io::stderr()))
    };
    if !args.json {
        if let Some(label) = working_label(command) {
            live.status(label);
        }
    }
    if let Some(repos) = args.repos() {
        let (data, code) = repository_command(args, repos, &cancel, &live);
        drop(live);
        return emit(args, data, code, false);
    }
    // Native ownership databases can only identify these package managers.
    // Querying every unrelated inventory makes a simple PATH lookup slow.
    let inspection = matches!(command, Commands::Inspect { .. });
    let sources = if inspection {
        inspection_sources(&args.from)
    } else {
        args.from.clone()
    };
    let selected_engine = if inspection && sources.is_empty() {
        Ok(Engine::default())
    } else {
        pkgdeck_core::backends::native_engine(
            &sources,
            matches!(command, Commands::Sources),
            args.auth.into(),
            &cancel,
        )
    };
    let mut engine = match selected_engine {
        Ok(engine) => engine,
        Err(e) => {
            drop(live);
            let (data, code) = failure(e);
            return emit(args, data, code, false);
        }
    };
    if let Some(watch) = pkgdeck_core::release_wait::ReleaseWatch::from_saved() {
        engine.set_release_watch(watch);
    }
    let session = Session::new(&live);
    let history = History::default_store();
    let (data, code) = dispatch_with(
        &mut engine,
        args,
        history.as_ref(),
        &cancel,
        &mut |operations| session.confirm(operations, &mut io::stdin().lock()),
        &mut |operations| {
            if args.json {
                return Ok(());
            }
            if matches!(args.auth, Auth::Sudo) {
                crate::session::sudo_login(
                    &live,
                    operations,
                    &cancel,
                    crate::session::LoginEnvironment::system(),
                )?;
            }
            // A refresh changes nothing to review, so it just starts.
            let refresh = operations
                .iter()
                .all(|operation| matches!(operation, Operation::Refresh { .. }));
            session.start(operations, !refresh);
            Ok(())
        },
        &mut |event| session.event(event),
    );
    let shown = session.results_shown();
    drop(session);
    drop(live);
    emit(args, data, code, shown)
}

fn inspection_sources(requested: &[String]) -> Vec<String> {
    const NATIVE_OWNERS: [&str; 4] = ["apt", "dnf", "pacman", "zypper"];
    if requested.is_empty() {
        NATIVE_OWNERS
            .iter()
            .map(|source| (*source).into())
            .collect()
    } else {
        requested
            .iter()
            .filter(|source| NATIVE_OWNERS.contains(&source.as_str()))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;
