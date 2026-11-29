//! The interactive side of a change: review, approval, and live progress.
use crate::live::Live;
use crate::presentation::{self, Paint};
use pkgdeck_core::{
    engine::{EngineError, Event},
    host::{Host, Runtime},
    package::{Operation, Progress},
    process::{Cancellation, ExecutionError},
};
use std::cell::{Cell, RefCell};
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;

pub struct Session<'a> {
    live: &'a Live,
    color: bool,
    /// Print a ✓/✗ line per finished change. Off when stderr is not a
    /// terminal, where stdout carries the full result instead.
    show_results: bool,
    /// Details a backend reports while planning, such as the APT
    /// transaction, belong in the review. Messages after that are progress.
    notes: RefCell<Vec<(Operation, String)>>,
    reviewed: Cell<bool>,
    executing: Cell<bool>,
    /// Changes started and finished so far, and of how many.
    position: Cell<usize>,
    finished: Cell<usize>,
    total: Cell<usize>,
    /// The changes running now, in the order they started: changes of
    /// different sources run at once. The status shows the last one.
    running: RefCell<Vec<Operation>>,
    shown: Cell<bool>,
}

impl<'a> Session<'a> {
    pub fn new(live: &'a Live) -> Self {
        Self {
            live,
            color: live.color(),
            show_results: live.animated(),
            notes: RefCell::default(),
            reviewed: Cell::new(false),
            executing: Cell::new(false),
            position: Cell::new(0),
            finished: Cell::new(0),
            total: Cell::new(0),
            running: RefCell::default(),
            shown: Cell::new(false),
        }
    }
    /// True once each change got its own result line.
    pub fn results_shown(&self) -> bool {
        self.shown.get()
    }
    fn review(&self, operations: &[Operation]) {
        self.live.clear();
        eprintln!(
            "{}\n",
            presentation::plan(operations, &self.notes.borrow(), self.color)
        );
        self.reviewed.set(true);
    }
    /// Show the review and ask to apply it.
    pub fn confirm(&self, operations: &[Operation], input: &mut dyn BufRead) -> bool {
        self.review(operations);
        let count = operations.len();
        let question = if count == 1 {
            "Apply this change?".to_string()
        } else {
            format!("Apply these {count} changes?")
        };
        ask(&Paint(self.color).bold(&question), input)
    }
    /// Approved changes are about to start. With `--yes` nothing was
    /// reviewed yet, so show what runs; a refresh needs no review.
    /// `pkd update` starts two batches: its refresh, then the upgrade.
    pub fn start(&self, operations: &[Operation], review: bool) {
        if review && !self.reviewed.get() {
            self.review(operations);
        }
        self.position.set(0);
        self.finished.set(0);
        self.total.set(operations.len());
        self.running.borrow_mut().clear();
        self.executing.set(true);
    }
    /// The status line: the change that started last of those running.
    fn status(&self) {
        let Some(operation) = self.running.borrow().last().cloned() else {
            return;
        };
        let counter = if self.total.get() > 1 {
            format!(" ({}/{})", self.position.get(), self.total.get())
        } else {
            String::new()
        };
        self.live.status(format!(
            "{}{counter}",
            presentation::operation_progress(&operation)
        ));
    }
    /// Details under the status belong to the change it shows.
    fn detail(&self, operation: &Operation, detail: &str) {
        let running = self.running.borrow();
        if running.last().is_none_or(|shown| shown == operation) {
            self.live.detail(detail);
        }
    }
    pub fn event(&self, event: Event) {
        match event {
            Event::Started(operation) => {
                self.position.set(self.position.get() + 1);
                self.running.borrow_mut().push(operation);
                self.status();
            }
            Event::Progress {
                operation,
                progress: Progress::Message(message),
            } => {
                if self.executing.get() {
                    self.detail(&operation, &message);
                } else {
                    self.notes.borrow_mut().push((operation, message));
                }
            }
            Event::Progress {
                operation,
                progress: Progress::Transfer { completed, total },
            } => self.detail(&operation, &transfer(completed, total)),
            Event::Progress {
                operation,
                progress: Progress::Package(name),
            } => self.detail(&operation, &format!("Updating {name}")),
            Event::Finished { operation, result } => {
                self.finished.set(self.finished.get() + 1);
                // Messages after the last change belong to the next review.
                if self.finished.get() >= self.total.get() {
                    self.executing.set(false);
                }
                let shown = self.running.borrow().last() == Some(&operation);
                self.running
                    .borrow_mut()
                    .retain(|running| *running != operation);
                // Back to a change that still runs.
                if shown {
                    self.status();
                }
                if !self.show_results {
                    return;
                }
                let error = result.as_ref().err().map(presentation::error_message);
                let skipped = crate::cli::skipped(&result);
                let deferred = result
                    .as_ref()
                    .is_ok_and(|outcome| outcome.cancellation_deferred);
                self.live.line(&presentation::result_line(
                    &operation,
                    error.as_deref(),
                    skipped,
                    deferred,
                    self.color,
                ));
                self.shown.set(true);
            }
        }
    }
}

fn transfer(completed: u64, total: Option<u64>) -> String {
    match total {
        Some(total) if total > 0 => format!("{}%", completed * 100 / total),
        _ => format!("{} KB", completed / 1024),
    }
}

/// A yes/no question on stderr; anything but an explicit yes means no.
pub fn ask(question: &str, input: &mut dyn BufRead) -> bool {
    eprint!("{question} [y/N] ");
    let _ = io::stderr().flush();
    let mut answer = String::new();
    input.read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Package managers whose changes need administrator access in this batch.
pub fn protected_sources(operations: &[Operation]) -> Vec<String> {
    let Ok(commands) = pkgdeck_core::batch::batch_commands(operations) else {
        return vec![];
    };
    let mut sources: Vec<String> = Vec::new();
    for (operation, commands) in operations.iter().zip(commands) {
        let backend = operation.backend().to_string();
        if (!commands.is_empty() || runs_sudo(operation)) && !sources.contains(&backend) {
            sources.push(backend);
        }
    }
    sources
}

/// macOS changes that reach root through sudo outside the batch helper:
/// MacPorts and macOS updates through `sudo -n`, and casks and the App
/// Store through the sudo their own tools run. Asking first lets every one
/// of them reuse this terminal's sudo login.
fn runs_sudo(operation: &Operation) -> bool {
    match operation.backend() {
        "macports" => true,
        "macos-updates" | "mas" => matches!(operation, Operation::Upgrade(_)),
        "homebrew-cask" => !matches!(operation, Operation::Refresh { .. } | Operation::Clean(_)),
        _ => false,
    }
}

/// `sudo -n` only works with a cached login, so in a terminal ask sudo for
/// the password before changes start. sudo reads it, not PkgDeck.
pub struct LoginEnvironment<'a> {
    input_is_terminal: fn() -> bool,
    error_is_terminal: fn() -> bool,
    runtime: fn() -> Runtime,
    helper: &'a Path,
}
impl LoginEnvironment<'static> {
    pub fn system() -> Self {
        Self {
            input_is_terminal: || io::stdin().is_terminal(),
            error_is_terminal: || io::stderr().is_terminal(),
            runtime: || Host::current().runtime,
            helper: Path::new("/usr/bin/sudo"),
        }
    }
}

pub fn sudo_login(
    live: &Live,
    operations: &[Operation],
    cancel: &Cancellation,
    environment: LoginEnvironment<'_>,
) -> Result<(), EngineError> {
    let interactive = (environment.input_is_terminal)()
        && (environment.error_is_terminal)()
        && matches!((environment.runtime)(), Runtime::Native | Runtime::AppImage);
    let sources = protected_sources(operations);
    if sources.is_empty() || !interactive {
        return Ok(());
    }
    sudo_prompt(live, &sources, cancel, environment.helper)
}

fn sudo_prompt(
    live: &Live,
    sources: &[String],
    cancel: &Cancellation,
    sudo: &Path,
) -> Result<(), EngineError> {
    let cached = std::process::Command::new(sudo)
        .args(["-n", "-v"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if cached {
        return Ok(());
    }
    live.clear();
    eprintln!(
        "{}",
        Paint(live.color()).dim(&format!(
            "Administrator access is needed for {}.",
            sources.join(", ")
        ))
    );
    // sudo's own prompt: sudo-rs wraps a custom one in its own text.
    let granted = std::process::Command::new(sudo)
        .arg("-v")
        .status()
        .is_ok_and(|status| status.success());
    if granted {
        Ok(())
    } else if cancel.requested() {
        Err(ExecutionError::AuthorizationCancelled.into())
    } else {
        Err(ExecutionError::AuthorizationDenied.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pkgdeck_core::package::{OperationOutcome, PackageId, Scope};

    fn apt(name: &str) -> Operation {
        Operation::Install(PackageId {
            backend: "apt".into(),
            name: name.into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        })
    }
    fn homebrew() -> Operation {
        Operation::UpgradeAll {
            backend: "homebrew".into(),
        }
    }

    #[test]
    fn review_notes_approval_and_progress_follow_the_batch() {
        let live = Live::forced(false);
        let mut session = Session::new(&live);
        session.show_results = true;
        let operations = [apt("fixture"), homebrew()];
        // Planning messages become review notes, not progress.
        session.event(Event::Progress {
            operation: operations[0].clone(),
            progress: Progress::Message("Update (1): fixture".into()),
        });
        assert_eq!(session.notes.borrow().len(), 1);
        assert!(!session.confirm(&operations, &mut &b"\n"[..]));
        assert!(session.confirm(&operations, &mut &b"YES\n"[..]));
        assert!(session.confirm(&operations[..1], &mut &b"y\n"[..]));
        session.start(&operations, true);
        assert_eq!(session.total.get(), 2);
        session.event(Event::Started(operations[0].clone()));
        session.event(Event::Progress {
            operation: operations[0].clone(),
            progress: Progress::Message("Unpacking fixture".into()),
        });
        assert_eq!(session.notes.borrow().len(), 1);
        session.event(Event::Progress {
            operation: operations[0].clone(),
            progress: Progress::Transfer {
                completed: 512,
                total: Some(1024),
            },
        });
        session.event(Event::Progress {
            operation: operations[0].clone(),
            progress: Progress::Package("fixture".into()),
        });
        session.event(Event::Finished {
            operation: operations[0].clone(),
            result: Ok(OperationOutcome {
                cancellation_deferred: true,
            }),
        });
        session.event(Event::Started(operations[1].clone()));
        session.event(Event::Finished {
            operation: operations[1].clone(),
            result: Err(ExecutionError::LockBusy.into()),
        });
        assert!(session.results_shown());
        assert_eq!(session.position.get(), 2);
        // A second batch plans and counts on its own.
        session.event(Event::Progress {
            operation: operations[1].clone(),
            progress: Progress::Message("Update (2): fixture".into()),
        });
        assert_eq!(session.notes.borrow().len(), 2);
        session.start(&operations[1..], true);
        session.event(Event::Started(operations[1].clone()));
        assert_eq!(session.position.get(), 1);
    }

    #[test]
    fn changes_running_at_once_show_the_latest_and_end_with_the_last() {
        let live = Live::forced(false);
        let session = Session::new(&live);
        let operations = [apt("fixture"), homebrew()];
        session.start(&operations, false);
        session.event(Event::Started(operations[0].clone()));
        session.event(Event::Started(operations[1].clone()));
        let status = |operation: &Operation| {
            Some(format!(
                "{} (2/2)",
                presentation::operation_progress(operation)
            ))
        };
        assert_eq!(live.showing().0, status(&operations[1]));
        // Only the change it shows writes under the status.
        let message = |operation: &Operation, text: &str| Event::Progress {
            operation: operation.clone(),
            progress: Progress::Message(text.into()),
        };
        session.event(message(&operations[0], "Unpacking fixture"));
        assert_eq!(live.showing().1, "");
        session.event(message(&operations[1], "Pouring tool"));
        assert_eq!(live.showing().1, "Pouring tool");
        session.event(Event::Finished {
            operation: operations[1].clone(),
            result: Ok(OperationOutcome::default()),
        });
        // Back to the one still running, whose messages are still progress.
        assert_eq!(live.showing(), (status(&operations[0]), String::new()));
        session.event(message(&operations[0], "Unpacking fixture"));
        assert_eq!(live.showing().1, "Unpacking fixture");
        assert!(session.notes.borrow().is_empty());
        session.event(Event::Finished {
            operation: operations[0].clone(),
            result: Ok(OperationOutcome::default()),
        });
        session.event(message(&operations[0], "Update (1): fixture"));
        assert_eq!(session.notes.borrow().len(), 1);
        // One change has nothing to count.
        session.start(&operations[..1], false);
        session.event(Event::Started(operations[0].clone()));
        assert_eq!(
            live.showing().0,
            Some(presentation::operation_progress(&operations[0]))
        );
    }

    #[test]
    fn unattended_changes_are_shown_once_and_refreshes_skip_review() {
        let live = Live::forced(true);
        let session = Session::new(&live);
        session.start(&[homebrew()], false);
        assert!(!session.reviewed.get());
        session.start(&[homebrew()], true);
        assert!(session.reviewed.get());
        // Without a terminal, stdout carries the results instead.
        let quiet = Live::new(false);
        let session = Session::new(&quiet);
        session.event(Event::Finished {
            operation: homebrew(),
            result: Ok(OperationOutcome::default()),
        });
        assert!(!session.results_shown() || quiet.animated());
    }

    #[test]
    fn transfer_progress_reads_as_percent_or_size() {
        assert_eq!(transfer(50, Some(200)), "25%");
        assert_eq!(transfer(4096, None), "4 KB");
        assert_eq!(transfer(4096, Some(0)), "4 KB");
    }

    #[test]
    fn only_system_changes_need_administrator_access() {
        assert_eq!(
            protected_sources(&[apt("one"), apt("two"), homebrew()]),
            ["apt"]
        );
        assert!(protected_sources(&[homebrew()]).is_empty());
        // On macOS, sudo runs outside the batch helper too.
        let all = |backend: &str| Operation::UpgradeAll {
            backend: backend.into(),
        };
        let refresh = |backend: &str| Operation::Refresh {
            backend: backend.into(),
        };
        assert_eq!(
            protected_sources(&[all("homebrew-cask"), all("macports"), homebrew()]),
            ["homebrew-cask", "macports"]
        );
        assert!(protected_sources(&[refresh("homebrew-cask")]).is_empty());
        // macOS updates and the App Store reach sudo only to update.
        let upgrade = |backend: &str| {
            Operation::Upgrade(PackageId {
                backend: backend.into(),
                name: "one".into(),
                architecture: "all".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            })
        };
        assert_eq!(
            protected_sources(&[upgrade("macos-updates"), upgrade("mas"), refresh("mas")]),
            ["macos-updates", "mas"]
        );
        // A plan that can't be turned into commands protects nothing.
        let unknown_cleanup = Operation::Clean(pkgdeck_core::package::CleanupId {
            backend: "apt".into(),
            key: "unknown".into(),
        });
        assert!(protected_sources(&[unknown_cleanup]).is_empty());
    }

    #[test]
    fn sudo_prompt_uses_a_cached_login_or_asks_once() {
        let dir = std::env::temp_dir().join(format!("pkd-sudo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = |name: &str, script: &str| {
            let path = dir.join(name);
            pkgdeck_core::test_support::write_executable(&path, format!("#!/bin/sh\n{script}\n"))
                .unwrap();
            path
        };
        let live = Live::new(false);
        let sources = ["apt".to_string()];
        let cancel = Cancellation::default();
        let cached = fake("cached", "exit 0");
        assert!(sudo_prompt(&live, &sources, &cancel, &cached).is_ok());
        let denied = fake("refuses", "exit 1");
        let protected = [Operation::UpgradeAll {
            backend: "apt".into(),
        }];
        let yes = (|| true) as fn() -> bool;
        let no = (|| false) as fn() -> bool;
        let native = (|| Runtime::Native) as fn() -> Runtime;
        let image = (|| Runtime::AppImage) as fn() -> Runtime;
        let sandbox = (|| Runtime::Flatpak) as fn() -> Runtime;
        let login = |input_is_terminal, error_is_terminal, runtime, helper| LoginEnvironment {
            input_is_terminal,
            error_is_terminal,
            runtime,
            helper,
        };
        // Either redirected stream is enough to keep the prompt closed.
        for terminal in [
            login(no, yes, native, &denied),
            login(yes, no, native, &denied),
            login(yes, yes, sandbox, &denied),
        ] {
            assert_eq!(sudo_login(&live, &protected, &cancel, terminal), Ok(()));
        }
        assert_eq!(
            sudo_login(&live, &[], &cancel, login(yes, yes, native, &denied)),
            Ok(())
        );
        assert_eq!(
            sudo_login(&live, &protected, &cancel, login(yes, yes, native, &cached)),
            Ok(())
        );
        for runtime in [native, image] {
            assert_eq!(
                sudo_login(
                    &live,
                    &protected,
                    &cancel,
                    login(yes, yes, runtime, &denied)
                ),
                Err(ExecutionError::AuthorizationDenied.into())
            );
        }
        let asks = fake("asks", r#"[ "$1" = -n ] && exit 1; exit 0"#);
        assert!(sudo_prompt(&live, &sources, &cancel, &asks).is_ok());
        let denied = fake("denied", "exit 1");
        assert_eq!(
            sudo_prompt(&live, &sources, &cancel, &denied),
            Err(ExecutionError::AuthorizationDenied.into())
        );
        cancel.cancel();
        assert_eq!(
            sudo_prompt(&live, &sources, &cancel, &denied),
            Err(ExecutionError::AuthorizationCancelled.into())
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
