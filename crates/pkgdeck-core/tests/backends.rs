use pkgdeck_core::{
    backends::*,
    engine::*,
    host::{AptAction, Authorization},
    package::*,
    process::*,
};
use serde_json::json;
use std::{
    ffi::OsString,
    sync::{Arc, Mutex},
};

type SystemCall = (String, Vec<OsString>);

#[derive(Clone, Default)]
struct Fixture {
    record_writes: bool,
    writes: Arc<Mutex<Vec<SystemCall>>>,
    grouped_apt_writes: Arc<Mutex<Vec<Vec<AptAction>>>>,
    apt_simulation: Option<String>,
    apt_simulation_failure: Option<ExecutionError>,
    apt_held: bool,
    apt_private_lists: bool,
    apt_system_simulation: Option<String>,
    apt_system_queries: Arc<Mutex<usize>>,
    simulations: Arc<Mutex<Vec<SystemCall>>>,
    installed: Arc<Mutex<Option<String>>>,
    local_install: Arc<Mutex<Option<std::path::PathBuf>>>,
    candidate: Arc<Mutex<String>>,
    failure: Arc<Mutex<Option<ExecutionError>>>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            candidate: Arc::new(Mutex::new("1.0".into())),
            ..Self::default()
        }
    }
    fn package(&self) -> PackageDetails {
        let installed = self.installed.lock().unwrap().clone();
        let candidate = self.candidate.lock().unwrap().clone();
        PackageDetails {
            package: Package {
                id: PackageId {
                    backend: "apt".into(),
                    name: "synthetic-fixture".into(),
                    architecture: "all".into(),
                    scope: Scope::System,
                    remote: None,
                    reference: None,
                },
                display_name: "Synthetic fixture".into(),
                summary: "Synthetic package".into(),
                update: if !self.apt_held && installed.as_ref().is_some_and(|v| v != &candidate) {
                    UpdateAvailability::Available
                } else {
                    UpdateAvailability::Current
                },
                installed_version: installed,
                candidate_version: Some(candidate),
                icon: None,
                component_ids: vec![],
                homepages: vec![],
                adopt_with: None,
                waiting_until: None,
            },
            description: "Synthetic package description".into(),
            homepage: None,
            dependencies: vec![],
            data: None,
        }
    }
    fn check(&self, cancel: &Cancellation) -> Result<(), ExecutionError> {
        if cancel.requested() {
            return Err(ExecutionError::Cancelled);
        }
        if let Some(e) = &*self.failure.lock().unwrap() {
            return Err(e.clone());
        }
        Ok(())
    }
}
fn output(value: impl AsRef<[u8]>) -> Completion {
    Completion {
        code: Some(0),
        signal: None,
        stdout: value.as_ref().to_vec(),
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    }
}
impl Transport for Fixture {
    fn private_index(&self, source: &str) -> Option<std::path::PathBuf> {
        (self.apt_private_lists && source == "apt").then(|| "/synthetic/apt".into())
    }
    fn apt_query(
        &self,
        mode: &str,
        query: &str,
        _: &str,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.check(cancel)?;
        let details = self.package();
        let matches = match mode {
            "detect" => false,
            "installed" => details.package.installed_version.is_some(),
            _ => details.package.id.name.contains(query),
        };
        Ok(output(
            serde_json::to_vec(&if matches { vec![details] } else { vec![] }).unwrap(),
        ))
    }
    fn apt_query_system(
        &self,
        mode: &str,
        query: &str,
        arch: &str,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        *self.apt_system_queries.lock().unwrap() += 1;
        self.apt_query(mode, query, arch, cancel)
    }
    fn apt_write(
        &self,
        action: AptAction,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.check(cancel)?;
        if let AptAction::InstallLocal(path) = &action {
            use std::os::unix::fs::PermissionsExt;
            assert!(path.is_file(), "staged archive must exist for the write");
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            *self.local_install.lock().unwrap() = Some(path.clone());
        }
        match action {
            AptAction::Refresh => *self.candidate.lock().unwrap() = "2.0".into(),
            AptAction::Install(_)
            | AptAction::InstallLocal(_)
            | AptAction::Upgrade(_)
            | AptAction::UpgradeAll => {
                *self.installed.lock().unwrap() = Some(self.candidate.lock().unwrap().clone())
            }
            AptAction::Remove(_) => *self.installed.lock().unwrap() = None,
            AptAction::Autoremove | AptAction::Clean => {}
        }
        Ok(output(""))
    }
    fn apt_write_group(
        &self,
        actions: &[AptAction],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.check(cancel)?;
        self.grouped_apt_writes
            .lock()
            .unwrap()
            .push(actions.to_vec());
        Ok(output(""))
    }
    fn brew(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.check(cancel)?;
        let args: Vec<_> = args.iter().map(|s| s.to_str().unwrap()).collect();
        if write {
            match args[0] {
                "update" => *self.candidate.lock().unwrap() = "2.0".into(),
                "install" | "upgrade" => {
                    *self.installed.lock().unwrap() = Some(self.candidate.lock().unwrap().clone())
                }
                "uninstall" => *self.installed.lock().unwrap() = None,
                "autoremove" | "cleanup" => {}
                _ => panic!("unexpected native operation"),
            }
            return Ok(output(""));
        }
        match args[0] {
            "--prefix" => Ok(output("/home/linuxbrew/.linuxbrew\n")),
            "--version" => Ok(output("Homebrew 7.0.6\n")),
            "formulae" => Ok(output("synthetic-fixture\n")),
            "casks" => Ok(output("synthetic-fixture\n")),
            "info" => {
                let installed = self.installed.lock().unwrap().clone();
                let candidate = self.candidate.lock().unwrap().clone();
                let outdated = installed.as_ref().is_some_and(|v| v != &candidate);
                if args.contains(&"--cask") {
                    let cask = json!({"full_token":"synthetic-fixture","name":["Synthetic Fixture"],"desc":"Synthetic package","homepage":"https://example.invalid","version":candidate,"installed":installed,"outdated":outdated});
                    return Ok(output(json!({"casks": if args.contains(&"--installed") && !outdated && json!(cask["installed"]).is_null() { vec![] } else { vec![cask] }}).to_string()));
                }
                let formula = json!({"full_name":"synthetic-fixture","desc":"Synthetic package","homepage":"https://example.invalid","versions":{"stable":candidate},"revision":0,"installed":installed.iter().map(|v| json!({"version":v})).collect::<Vec<_>>(),"outdated":outdated,"dependencies":[]});
                Ok(output(json!({"formulae": if args.contains(&"--installed") && installed.is_none() { vec![] } else { vec![formula] }}).to_string()))
            }
            "autoremove" => Ok(output("unused-formula\n")),
            "cleanup" => Ok(output("Would remove: /tmp/synthetic-cache (1MB)\n==> This operation would free approximately 1MB of disk space.\n")),
            _ => panic!("unexpected metadata query"),
        }
    }
    fn flatpak(
        &self,
        _: &[OsString],
        cancel: &Cancellation,
        _: bool,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        self.check(cancel)?;
        Ok(output(""))
    }
    fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.check(cancel)?;
        if write && self.record_writes {
            self.writes
                .lock()
                .unwrap()
                .push((executable.into(), args.to_vec()));
            return Ok(output(""));
        }
        let args: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
        if executable == "apt-config" {
            return Ok(output(
                "ROOT='/'\nCACHE='var/cache/apt'\nARCHIVES='archives/'\n",
            ));
        }
        if executable == "find" {
            assert_eq!(args[0], "/var/cache/apt/archives/");
            assert_eq!(args.last().unwrap(), "%s\\n");
            return Ok(output("1000\n2000\n500\n"));
        }
        if executable == "dpkg-query" {
            assert_eq!(args.last().unwrap(), "synthetic-orphan");
            return Ok(output("2048\n"));
        }
        if executable == "apt-get" {
            if let Some(error) = self
                .apt_simulation_failure
                .as_ref()
                .filter(|_| args.contains(&"dist-upgrade".into()))
            {
                return Err(error.clone());
            }
            let simulation = if self.apt_private_lists
                && !args.iter().any(|arg| arg.starts_with("Dir::State::Lists="))
            {
                self.apt_system_simulation.as_ref()
            } else {
                self.apt_simulation.as_ref()
            };
            if let Some(simulation) = simulation.filter(|_| args.contains(&"--simulate".into())) {
                self.simulations.lock().unwrap().push((
                    executable.into(),
                    args.iter()
                        .map(|arg| OsString::from(arg.as_ref()))
                        .collect(),
                ));
                return Ok(output(simulation));
            }
            if args.contains(&"autoremove".into()) {
                return Ok(output("Remv synthetic-orphan [1.0]\n"));
            }
            if args.contains(&"clean".into()) {
                return Ok(output("Del synthetic-cache 1.0 [1024 B]\n"));
            }
        }
        if executable == "pacman" {
            if write {
                return Ok(output(""));
            }
            if args.contains(&"-Q".into()) {
                return Ok(output(
                    self.installed
                        .lock()
                        .unwrap()
                        .as_ref()
                        .map(|version| format!("synthetic-fixture {version}\n"))
                        .unwrap_or_default(),
                ));
            }
            let marker = match self.installed.lock().unwrap().as_deref() {
                Some("1.0") => " [installed]".to_owned(),
                Some(version) => format!(" [installed: {version}]"),
                None => String::new(),
            };
            return Ok(output(format!(
                "core/synthetic-fixture 1.0{marker}\nSynthetic package\n"
            )));
        }
        assert_eq!(executable, "dnf");
        if write {
            match args.last().map(|arg| arg.as_ref()) {
                Some("makecache") => *self.candidate.lock().unwrap() = "2.0".into(),
                Some("synthetic-fixture") if args.contains(&"remove".into()) => {
                    *self.installed.lock().unwrap() = None
                }
                Some("synthetic-fixture") => {
                    *self.installed.lock().unwrap() = Some(self.candidate.lock().unwrap().clone())
                }
                _ => panic!("unexpected DNF operation: {args:?}"),
            }
            return Ok(output(""));
        }
        // Run as the user, makecache refreshes the user's own cache.
        if args.last().is_some_and(|arg| arg.as_ref() == "makecache") {
            *self.candidate.lock().unwrap() = "2.0".into();
            return Ok(output(""));
        }
        // check-update exits with 100 when there are updates.
        if args.contains(&"check-update".into()) {
            let candidate = self.candidate.lock().unwrap().clone();
            return match self.installed.lock().unwrap().as_ref() {
                Some(version) if *version != candidate => Err(ExecutionError::Failed(Completion {
                    code: Some(100),
                    ..output(format!(
                        "\nsynthetic-fixture.x86_64   {candidate}   fixture\n"
                    ))
                })),
                _ => Ok(output("")),
            };
        }
        if args.contains(&"--upgrades".into()) {
            let candidate = self.candidate.lock().unwrap().clone();
            return Ok(output(match self.installed.lock().unwrap().as_ref() {
                Some(version) if *version != candidate => {
                    format!("synthetic-fixture|x86_64|{candidate}\n")
                }
                _ => String::new(),
            }));
        }
        let installed = args.contains(&"--installed".into());
        let matches = (installed && self.installed.lock().unwrap().is_some())
            || (!installed
                && args.last().is_some_and(|arg| {
                    // Search asks for names containing the query.
                    let query = arg.strip_prefix('*').unwrap().strip_suffix('*');
                    "synthetic-fixture".contains(query.unwrap())
                }));
        if !matches {
            return Ok(output(""));
        }
        let version = if installed {
            self.installed.lock().unwrap().clone().unwrap()
        } else {
            self.candidate.lock().unwrap().clone()
        };
        Ok(output(format!(
            "synthetic-fixture|x86_64|{version}|Synthetic package\n"
        )))
    }
}
fn lifecycle(mut backend: impl Backend) {
    let cancel = Cancellation::default();
    for capability in [
        Capability::Search,
        Capability::Details,
        Capability::Installed,
        Capability::Install,
        Capability::Remove,
        Capability::Refresh,
        Capability::Upgrade,
    ] {
        assert!(backend.capabilities().contains(&capability));
    }
    assert_eq!(backend.detect(&cancel).unwrap(), Availability::Available);
    assert!(backend
        .search("no-such-fixture", &cancel)
        .unwrap()
        .is_empty());
    assert!(backend.installed(&cancel).unwrap().is_empty());
    let package = backend
        .search("synthetic-fixture", &cancel)
        .unwrap()
        .remove(0);
    assert_eq!(
        backend.details(&package.id, &cancel).unwrap().package,
        package
    );
    let id = package.id;
    let mut progress = vec![];
    backend
        .execute(&Operation::Install(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    assert!(!progress.is_empty());
    assert_eq!(
        backend.installed(&cancel).unwrap()[0]
            .installed_version
            .as_deref(),
        Some("1.0")
    );
    backend
        .execute(
            &Operation::Refresh {
                backend: backend.id().into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    if backend.id() != "dnf" {
        assert_eq!(
            backend.installed(&cancel).unwrap()[0].update,
            UpdateAvailability::Available
        );
    }
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0]
            .installed_version
            .as_deref(),
        Some("2.0")
    );
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert!(backend.installed(&cancel).unwrap().is_empty());
    let mut foreign = id.clone();
    foreign.scope = Scope::User { uid: 1234 };
    assert!(backend.details(&foreign, &cancel).is_err());
    assert!(backend
        .execute(&Operation::Install(foreign), &cancel, &mut |_| {})
        .is_err());
    assert!(backend
        .execute(
            &Operation::Refresh {
                backend: "foreign".into()
            },
            &cancel,
            &mut |_| {}
        )
        .is_err());
    let mut missing = id.clone();
    missing.name = "missing-fixture".into();
    assert_eq!(
        backend.details(&missing, &cancel),
        Err(EngineError::NotFound)
    );
    let mut bad = id;
    bad.name = "--evil-option".into();
    assert!(backend.details(&bad, &cancel).is_err());
    cancel.cancel();
    assert_eq!(backend.detect(&cancel), Err(EngineError::Cancelled));
}
#[test]
fn apt_lifecycle() {
    let mut fixture = Fixture::new();
    fixture.apt_simulation = Some(
        concat!(
            "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n",
            "Inst synthetic-fixture [1.0] (2.0 Synthetic [all])\n"
        )
        .into(),
    );
    lifecycle(Apt::new(fixture));
}

#[test]
fn apt_inventory_checks_that_the_full_upgrade_can_install_a_candidate() {
    let mut fixture = Fixture::new();
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    *fixture.candidate.lock().unwrap() = "2.0".into();
    fixture.apt_simulation = Some(
        concat!(
            "The following packages have been kept back:\n",
            "  synthetic-fixture\n",
            "0 upgraded, 0 newly installed, 0 to remove and 1 not upgraded.\n"
        )
        .into(),
    );
    let mut apt = Apt::new(fixture.clone());
    let cancel = Cancellation::default();
    let rows = apt.installed(&cancel).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].candidate_version.as_deref(), Some("2.0"));
    assert_eq!(rows[0].update, UpdateAvailability::KeptBack);
    assert!(!rows[0].update_ready());
    assert_eq!(fixture.simulations.lock().unwrap().len(), 1);
    assert!(apt.query_errors().is_empty());
    assert_eq!(
        apt.search("synthetic", &cancel).unwrap()[0].update,
        UpdateAvailability::KeptBack
    );
    assert_eq!(
        apt.lookup("synthetic-fixture", &cancel).unwrap()[0].update,
        UpdateAvailability::KeptBack
    );
    let upgrade = Operation::Upgrade(rows[0].id.clone());
    assert!(matches!(
        apt.execute(&upgrade, &cancel, &mut |_| {}),
        Err(EngineError::Refused { .. })
    ));
    assert_eq!(fixture.installed.lock().unwrap().as_deref(), Some("1.0"));

    for (action, expected) in [
        (
            "Inst synthetic-fixture [1.0] (2.0 Synthetic [all])",
            UpdateAvailability::Available,
        ),
        (
            "Inst synthetic-fixture:arm64 [1.0] (2.0 Synthetic [arm64])",
            UpdateAvailability::KeptBack,
        ),
        (
            "Inst synthetic-fixture [1.0] (1.5 Synthetic [all])",
            UpdateAvailability::KeptBack,
        ),
        (
            "Inst synthetic-fixture [1.0] (2.0)",
            UpdateAvailability::Unknown,
        ),
    ] {
        let mut fixture = fixture.clone();
        fixture.apt_simulation = Some(format!(
            "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n{action}\n"
        ));
        let mut apt = Apt::new(fixture);
        let row = apt.installed(&cancel).unwrap().remove(0);
        assert_eq!(row.update, expected, "{action}");
        assert_eq!(
            apt.query_errors().len(),
            usize::from(expected == UpdateAvailability::Unknown)
        );
    }
}

#[test]
fn apt_inventory_can_read_upgrades_even_when_the_full_plan_would_downgrade() {
    let mut fixture = Fixture::new();
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    *fixture.candidate.lock().unwrap() = "2.0".into();
    fixture.apt_simulation = Some(
        concat!(
            "1 upgraded, 0 newly installed, 1 downgraded, 0 to remove and 0 not upgraded.\n",
            "Inst synthetic-fixture [1.0] (2.0 Synthetic [all])\n",
            "Inst other [2.0] (1.0 Synthetic [amd64])\n",
        )
        .into(),
    );
    let mut apt = Apt::new(fixture);
    let cancel = Cancellation::default();
    assert!(apt.installed(&cancel).unwrap()[0].update_ready());
    assert!(apt.query_errors().is_empty());
    assert!(matches!(
        apt.apt_upgrade_plan(&cancel).unwrap().check_no_downgrades(),
        Err(EngineError::Refused { .. })
    ));
}

#[test]
fn named_apt_upgrade_rechecks_the_system_lists_instead_of_the_private_copy() {
    let mut fixture = Fixture::new();
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    *fixture.candidate.lock().unwrap() = "2.0".into();
    fixture.apt_private_lists = true;
    fixture.apt_simulation = Some(
        concat!(
            "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n",
            "Inst synthetic-fixture [1.0] (2.0 Synthetic [all])\n",
        )
        .into(),
    );
    fixture.apt_system_simulation =
        Some("0 upgraded, 0 newly installed, 0 to remove and 1 not upgraded.\n".into());
    let mut apt = Apt::new(fixture.clone());
    let cancel = Cancellation::default();
    let row = apt.installed(&cancel).unwrap().remove(0);
    assert!(row.update_ready());
    let action = Operation::Upgrade(row.id);
    apt.prepare(&action, &cancel, &mut |_| {}).unwrap();
    assert!(matches!(
        apt.execute(&action, &cancel, &mut |_| {}),
        Err(EngineError::Refused { .. })
    ));
    assert_eq!(*fixture.apt_system_queries.lock().unwrap(), 1);
    let simulations = fixture.simulations.lock().unwrap();
    assert!(simulations[0]
        .1
        .contains(&"Dir::State::Lists=/synthetic/apt/lists".into()));
    assert!(!simulations[1]
        .1
        .contains(&"Dir::State::Lists=/synthetic/apt/lists".into()));
    assert_eq!(fixture.installed.lock().unwrap().as_deref(), Some("1.0"));
}

#[test]
fn named_apt_upgrade_refuses_held_packages_and_propagates_metadata_errors() {
    let mut fixture = Fixture::new();
    fixture.apt_held = true;
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    *fixture.candidate.lock().unwrap() = "2.0".into();
    let id = fixture.package().package.id;
    let action = Operation::Upgrade(id);
    let cancel = Cancellation::default();
    let mut apt = Apt::new(fixture.clone());
    let mut progress = Vec::new();
    assert_eq!(
        apt.execute(&action, &cancel, &mut |step| progress.push(step)),
        Err(EngineError::Refused {
            backend: "apt".into(),
            refusal: Refusal::Explained("APT kept back synthetic-fixture.".into()),
        })
    );
    *fixture.failure.lock().unwrap() = Some(ExecutionError::LockBusy);
    assert_eq!(
        apt.execute(&action, &cancel, &mut |step| progress.push(step)),
        Err(EngineError::Execution(ExecutionError::LockBusy))
    );
    assert!(progress.is_empty());
    assert!(fixture.simulations.lock().unwrap().is_empty());
    assert_eq!(*fixture.apt_system_queries.lock().unwrap(), 2);
    assert_eq!(fixture.installed.lock().unwrap().as_deref(), Some("1.0"));
}

#[test]
fn apt_inventory_keeps_installed_rows_on_solver_failure_and_propagates_cancellation() {
    let mut fixture = Fixture::new();
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    *fixture.candidate.lock().unwrap() = "2.0".into();
    fixture.apt_simulation_failure = Some(ExecutionError::LockBusy);
    let mut apt = Apt::new(fixture.clone());
    let cancel = Cancellation::default();
    let rows = apt.installed(&cancel).unwrap();
    assert_eq!(rows[0].installed_version.as_deref(), Some("1.0"));
    assert_eq!(rows[0].update, UpdateAvailability::Unknown);
    assert_eq!(
        apt.query_errors(),
        [EngineError::Execution(ExecutionError::LockBusy)]
    );
    assert_eq!(
        apt.lookup("synthetic-fixture", &cancel).unwrap()[0].update,
        UpdateAvailability::Unknown
    );
    assert!(apt.query_errors().is_empty());
    assert_eq!(apt.installed_for_removal(&cancel).unwrap().len(), 1);
    assert!(apt.query_errors().is_empty());
    assert_eq!(
        apt.execute(
            &Operation::Upgrade(rows[0].id.clone()),
            &cancel,
            &mut |_| {}
        ),
        Err(EngineError::Execution(ExecutionError::LockBusy))
    );
    let mut engine = Engine::default();
    engine.register(apt).unwrap();
    let report = engine.installed_for_removal("synthetic-fixture", &cancel);
    assert!(report.failures.is_empty());
    assert_eq!(report.packages[0].installed_version.as_deref(), Some("1.0"));

    fixture.apt_simulation_failure = Some(ExecutionError::Cancelled);
    assert_eq!(
        Apt::new(fixture).installed(&cancel),
        Err(EngineError::Cancelled)
    );
}

#[test]
fn apt_groups_exact_targets_in_one_native_write_and_rejects_mixed_actions() {
    let fixture = Fixture::new();
    let mut apt = Apt::new(fixture.clone());
    let cancel = Cancellation::default();
    let first = fixture.package().package.id;
    let mut second = first.clone();
    second.name = "second-fixture".into();
    let installs = [
        Operation::Install(first.clone()),
        Operation::Install(second.clone()),
    ];
    let mut progress = Vec::new();
    assert!(apt
        .execute_group(&installs[..1], &cancel, &mut |_| {})
        .is_none());
    let outcomes = apt
        .execute_group(&installs, &cancel, &mut |event| progress.push(event))
        .unwrap()
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes
        .iter()
        .all(|outcome| !outcome.cancellation_deferred));
    assert!(
        matches!(progress.as_slice(), [Progress::Message(message)] if message.contains("2 APT packages in one transaction"))
    );
    let writes = fixture.grouped_apt_writes.lock().unwrap();
    assert_eq!(writes.len(), 1);
    assert!(
        matches!(&writes[0][0], AptAction::Install(target) if target == "synthetic-fixture:all")
    );
    assert!(matches!(&writes[0][1], AptAction::Install(target) if target == "second-fixture:all"));
    drop(writes);

    let mixed = [
        Operation::Install(first.clone()),
        Operation::Remove(second.clone()),
    ];
    assert!(apt
        .execute_group(&mixed, &cancel, &mut |_| {})
        .unwrap()
        .is_err());
    let foreign = [
        Operation::Install(first.clone()),
        Operation::Refresh {
            backend: "apt".into(),
        },
    ];
    assert!(apt
        .execute_group(&foreign, &cancel, &mut |_| {})
        .unwrap()
        .is_err());
    let mut invalid = second;
    invalid.name = "--invalid-target".into();
    assert!(apt
        .execute_group(
            &[
                Operation::Install(first.clone()),
                Operation::Install(invalid)
            ],
            &cancel,
            &mut |_| {}
        )
        .unwrap()
        .is_err());
    assert_eq!(fixture.grouped_apt_writes.lock().unwrap().len(), 1);

    *fixture.failure.lock().unwrap() = Some(ExecutionError::LockBusy);
    assert!(matches!(
        apt.execute_group(&installs, &cancel, &mut |_| {}).unwrap(),
        Err(EngineError::Execution(ExecutionError::LockBusy))
    ));
    assert_eq!(fixture.grouped_apt_writes.lock().unwrap().len(), 1);
}

#[test]
fn an_apt_group_of_upgrades_checks_each_one_before_the_write() {
    let mut fixture = Fixture::new();
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    *fixture.candidate.lock().unwrap() = "2.0".into();
    fixture.apt_simulation = Some(
        concat!(
            "1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n",
            "Inst synthetic-fixture [1.0] (2.0 Synthetic [all])\n",
        )
        .into(),
    );
    let first = fixture.package().package.id;
    let mut second = first.clone();
    second.name = "second-fixture".into();
    let upgrades = [Operation::Upgrade(first), Operation::Upgrade(second)];
    let cancel = Cancellation::default();
    // APT holds the first package back: nothing is written.
    let mut held = fixture.clone();
    held.apt_held = true;
    let mut progress = Vec::new();
    assert_eq!(
        Apt::new(held.clone())
            .execute_group(&upgrades, &cancel, &mut |step| progress.push(step))
            .unwrap(),
        Err(EngineError::Refused {
            backend: "apt".into(),
            refusal: Refusal::Explained("APT kept back synthetic-fixture.".into()),
        })
    );
    assert!(progress.is_empty());
    assert!(held.grouped_apt_writes.lock().unwrap().is_empty());
    assert_eq!(*held.apt_system_queries.lock().unwrap(), 1);
    // An upgrade APT still plans goes out as one write.
    let outcomes = Apt::new(fixture.clone())
        .execute_group(&upgrades, &cancel, &mut |step| progress.push(step))
        .unwrap()
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(progress.len(), 1);
    let writes = fixture.grouped_apt_writes.lock().unwrap();
    assert!(matches!(
        writes.as_slice(),
        [group] if matches!(
            group.as_slice(),
            [AptAction::Upgrade(first), AptAction::Upgrade(second)]
                if first == "synthetic-fixture:all" && second == "second-fixture:all"
        )
    ));
}
#[test]
fn homebrew_lifecycle() {
    lifecycle(Homebrew::new(Fixture::new()));
}

#[test]
fn apt_cleanup_uses_dry_run_plans_and_fixed_operations() {
    let fixture = Fixture::new();
    let mut apt = Apt::new(fixture);
    let cancel = Cancellation::default();
    let items = apt.cleanup(&cancel).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id.backend, "apt");
    assert_eq!(items[0].id.key, "autoremove");
    assert_eq!(items[0].bytes, Some(2048 * 1024));
    assert_eq!(items[1].id.key, "clean");
    assert_eq!(items[1].summary, "3 cached downloads");
    // What `apt-get clean` frees: every download in the cache.
    assert_eq!(items[1].bytes, Some(3500));
    assert!(!items[1].preview.contains("synthetic-cache"));
    for item in items {
        apt.execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
            .unwrap();
    }
    // Only APT's own tasks run; anything else never reaches apt-get.
    for (backend, key) in [
        ("apt", "arbitrary"),
        ("homebrew", "clean"),
        ("homebrew", "autoremove"),
    ] {
        let id = CleanupId {
            backend: backend.into(),
            key: key.into(),
        };
        assert!(
            apt.execute(&Operation::Clean(id), &cancel, &mut |_| {})
                .is_err(),
            "{backend}:{key}"
        );
    }
}

#[test]
fn apt_cache_plan_survives_engine_revalidation_without_preview_authentication() {
    let cancel = Cancellation::default();
    let mut engine = Engine::default();
    engine.register(Apt::new(Fixture::new())).unwrap();
    let report = engine.cleanup(&cancel);
    assert!(report.failures.is_empty());
    let cache = report
        .items
        .into_iter()
        .find(|item| item.id.key == "clean")
        .unwrap();
    engine
        .execute(&Operation::Clean(cache.id.clone()), &cancel, &mut |_| {})
        .unwrap();
    // The reviewed task is single-use, including after a successful write.
    assert!(engine
        .execute(&Operation::Clean(cache.id), &cancel, &mut |_| {})
        .is_err());
}

#[test]
fn homebrew_cleanup_uses_native_dry_run_plans() {
    let fixture = Fixture::new();
    let mut brew = Homebrew::new(fixture);
    let cancel = Cancellation::default();
    brew.detect(&cancel).unwrap();
    let items = brew.cleanup(&cancel).unwrap();
    assert_eq!(items.len(), 2);
    assert!(items.iter().any(|item| item.id.key == "autoremove"));
    let cleanup = items.iter().find(|item| item.id.key == "cleanup");
    // Sized from what brew says it would free.
    assert_eq!(cleanup.and_then(|item| item.bytes), Some(1_000_000));
    // A file that grew, or one gone, still runs; a new one needs a review.
    let reviewed = CleanupItem {
        preview: "Would remove: /cache/a (1MB)\nWould remove: /cache/b (3 files, 2MB)\nPruned 1 symbolic links\n==> This operation would free approximately 3MB of disk space.".into(),
        ..cleanup.unwrap().clone()
    };
    let changed = |preview: &str| CleanupItem {
        preview: preview.into(),
        ..reviewed.clone()
    };
    assert!(brew.cleanup_still_reviewed(&reviewed, &reviewed));
    assert!(brew.cleanup_still_reviewed(
        &reviewed,
        &changed("Would remove: /cache/a (1.5MB)\nPruned 1 symbolic links\n==> This operation would free approximately 1.5MB of disk space.")
    ));
    assert!(!brew.cleanup_still_reviewed(
        &reviewed,
        &changed("Would remove: /cache/a (1MB)\nWould remove: /cache/c (1MB)")
    ));
    assert!(!brew.cleanup_still_reviewed(&reviewed, &changed("Pruned 2 symbolic links")));
    let other = items
        .iter()
        .find(|item| item.id.key == "autoremove")
        .unwrap();
    assert!(!brew.cleanup_still_reviewed(
        other,
        &CleanupItem {
            preview: String::new(),
            ..other.clone()
        }
    ));
    let renamed = CleanupItem {
        summary: "Other".into(),
        ..changed("Would remove: /cache/a (1MB)")
    };
    assert!(!brew.cleanup_still_reviewed(&reviewed, &renamed));
    for item in items {
        brew.execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
            .unwrap();
    }
}
#[test]
fn homebrew_cask_lifecycle() {
    let fixture = Fixture::new();
    let mut backend = HomebrewCask::new(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel).unwrap(), Availability::Available);
    let package = backend.search("fixture", &cancel).unwrap().remove(0);
    assert_eq!(package.id.backend, "homebrew-cask");
    assert_eq!(package.display_name, "Synthetic Fixture");
    lifecycle(backend);
}
#[test]
fn dnf_lifecycle() {
    lifecycle(Dnf::dnf(Fixture::new()));
    let fixture = Fixture::new();
    let mut backend = Dnf::dnf(fixture.clone());
    let cancel = Cancellation::default();
    let offer = backend
        .search("synthetic-fixture", &cancel)
        .unwrap()
        .remove(0);
    assert!(offer.installed_version.is_none());
    *fixture.installed.lock().unwrap() = Some("0.9".into());
    let installed = backend
        .search("synthetic-fixture", &cancel)
        .unwrap()
        .remove(0);
    assert_eq!(installed.installed_version.as_deref(), Some("0.9"));
    assert_eq!(installed.candidate_version.as_deref(), Some("1.0"));
    // The inventory says which packages have an update.
    let row = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(row.update, UpdateAvailability::Available);
    assert_eq!(row.candidate_version.as_deref(), Some("1.0"));
    // A check refreshes the user's cache first, without root.
    assert!(backend.refresh_without_password(&cancel).unwrap());
    backend.arm_update_check(Some(1));
    backend.refresh_update_index(&cancel).unwrap();
    let row = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(row.candidate_version.as_deref(), Some("2.0"));
    *fixture.installed.lock().unwrap() = Some("2.0".into());
    let row = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(row.update, UpdateAvailability::Current);
}

#[test]
fn pacman_zypper_and_snap_parsers_preserve_system_identities() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new();
    let mut pacman = Pacman::pacman(fixture.clone());
    assert!(pacman.search("synthetic-fixture", &cancel).unwrap()[0]
        .installed_version
        .is_none());
    *fixture.installed.lock().unwrap() = Some("1.0".into());
    assert_eq!(
        pacman.search("synthetic-fixture", &cancel).unwrap()[0]
            .installed_version
            .as_deref(),
        Some("1.0")
    );
    let mut zypper = Zypper::zypper(Raw(output("<solvable name=\"synthetic-fixture\" edition=\"1.0\" arch=\"x86_64\" summary=\"Synthetic package\"/>")));
    let mut snap = Snap::snap(Raw(output("Name Version Rev Tracking Publisher Notes\nsynthetic-fixture 1.0 1 latest/stable synthetic -\n")));
    for backend in [&mut pacman as &mut dyn Backend, &mut zypper, &mut snap] {
        let package = backend
            .search("synthetic-fixture", &cancel)
            .unwrap()
            .remove(0);
        assert_eq!(package.id.backend, backend.id());
        assert_eq!(package.id.scope, Scope::System);
        backend
            .execute(&Operation::Install(package.id), &cancel, &mut |_| {})
            .unwrap();
    }
}

#[test]
fn snap_search_keeps_store_summaries_for_ranking() {
    let cancel = Cancellation::default();
    let mut snap = Snap::snap(Raw(output(
        "Name Version Publisher Notes Summary\ngimp 2.10.38 snapcrafters - GNU Image Manipulation Program\nopenvino-ai-plugins-gimp 1.0 intel - AI plugins for GIMP\nbare 1.0 canonical -\n",
    )));
    let packages = snap.search("gimp", &cancel).unwrap();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[0].summary, "GNU Image Manipulation Program");
    assert_eq!(packages[1].summary, "AI plugins for GIMP");
    assert_eq!(packages[2].summary, "");
    // `snap list` has no summary column: installed rows keep the placeholder.
    let installed = snap.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 3);
    assert!(installed.iter().all(|p| p.summary == "Snap package"));
    assert!(installed.iter().all(|p| p.installed_version.is_some()));
}

#[derive(Clone)]
struct SnapCheck {
    updates: Result<String, ExecutionError>,
}
impl Transport for SnapCheck {
    fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        assert_eq!(executable, "snap");
        assert!(!write, "an update check must not elevate or apply changes");
        let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
        match args.as_slice() {
            [list] if list == "list" => Ok(output("Name Version Rev Tracking Publisher Notes\nfixture-one 1.0 1 latest/stable synthetic -\nfixture-two 2.0 2 latest/stable synthetic -\n")),
            [refresh, list] if refresh == "refresh" && list == "--list" => self.updates.clone().map(output),
            _ => panic!("unexpected Snap query: {args:?}"),
        }
    }
}

#[test]
fn refresh_snap_checks_read_pending_updates_without_applying_them() {
    for subset in 0..4 {
        let mut updates = "Name Version Rev Publisher Notes\n".to_owned();
        if subset & 1 != 0 {
            updates.push_str("fixture-one 1.1 3 synthetic -\n");
        }
        if subset & 2 != 0 {
            updates.push_str("fixture-two 2.0 4 synthetic -\n");
        }
        let mut snap = Snap::snap(SnapCheck {
            updates: Ok(updates),
        });
        for _ in 0..2 {
            let packages = snap.installed(&Cancellation::default()).unwrap();
            assert_eq!(packages.len(), 2);
            for (i, package) in packages.iter().enumerate() {
                let available = subset & (1 << i) != 0;
                assert_eq!(package.update == UpdateAvailability::Available, available);
                assert_eq!(
                    package.candidate_version.as_deref(),
                    if available {
                        Some(if i == 0 { "1.1" } else { "2.0" })
                    } else {
                        package.installed_version.as_deref()
                    }
                );
            }
        }
    }
}

#[test]
fn refresh_snap_query_failures_remain_failures_in_the_inventory_report() {
    for error in [
        ExecutionError::Io("fixture store unavailable".into()),
        ExecutionError::AuthorizationDenied,
        ExecutionError::Cancelled,
    ] {
        let mut engine = Engine::default();
        engine
            .register(Snap::snap(SnapCheck {
                updates: Err(error),
            }))
            .unwrap();
        let report = engine.installed(&Cancellation::default());
        assert_eq!(report.failures.len(), 1);
        assert_eq!(report.failures[0].backend, "snap");
        assert!(report.successful_sources.is_empty());
        assert!(report.packages.is_empty());
    }
}

#[test]
fn refresh_snap_error_handling_preserves_other_managers_cached_inventory_behavior() {
    struct CachedInventory;
    impl Transport for CachedInventory {
        fn system_manager(
            &self,
            executable: &str,
            args: &[OsString],
            _: &Cancellation,
            write: bool,
        ) -> Result<Completion, ExecutionError> {
            assert!(!write);
            let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
            match (executable, args.as_slice()) {
                ("apk", [list, installed]) if list == "list" && installed == "--installed" => Ok(
                    output("fixture-1.0-r0 x86_64 {fixture} (MIT) [installed]\n"),
                ),
                ("xbps-query", [list]) if list == "-l" => {
                    Ok(output("ii fixture-1.0_1 Synthetic package\n"))
                }
                ("port", [quiet, installed]) if quiet == "-q" && installed == "installed" => {
                    Ok(output("fixture @1.0_0 (active)\n"))
                }
                _ => Err(ExecutionError::Io(
                    "fixture update query unavailable".into(),
                )),
            }
        }
    }
    for mut backend in [
        SystemManager::apk(CachedInventory),
        SystemManager::xbps(CachedInventory),
        SystemManager::macports(CachedInventory),
    ] {
        let packages = backend.installed(&Cancellation::default()).unwrap();
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].id.name, "fixture");
        assert!(packages[0].installed_version.is_some());
    }
}

#[test]
fn refresh_snap_update_output_never_changes_installed_identities_or_runs_a_write() {
    // Deterministic fuzz input includes binary bytes, broken UTF-8 and short rows.
    for seed in 0..256_u32 {
        let bytes: Vec<_> = (0..64)
            .map(|i| ((seed * 37 + i * 17) % 256) as u8)
            .collect();
        let mut snap = Snap::snap(SnapCheck {
            updates: Ok(String::from_utf8_lossy(&bytes).into_owned()),
        });
        let packages = snap.installed(&Cancellation::default()).unwrap();
        assert_eq!(
            packages
                .iter()
                .map(|p| p.id.name.as_str())
                .collect::<Vec<_>>(),
            ["fixture-one", "fixture-two"]
        );
        assert_eq!(packages[0].installed_version.as_deref(), Some("1.0"));
        assert_eq!(packages[1].installed_version.as_deref(), Some("2.0"));
    }
}

#[test]
fn flatpak_lists_user_and_system_applications_without_collapsing_scope() {
    let cancel = Cancellation::default();
    let mut backend = Flatpak::new(FlatpakFixture::default());
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let packages = backend.installed(&cancel).unwrap();
    assert_eq!(packages.len(), 2);
    assert!(packages
        .iter()
        .any(|package| package.id.scope == Scope::System));
    assert!(packages
        .iter()
        .any(|package| matches!(package.id.scope, Scope::User { .. })));
}

#[test]
fn flatpak_list_accepts_an_omitted_empty_options_column() {
    let cancel = Cancellation::default();
    let installed = format!(
        "io.example.App\t{}\tstable\t1.0\tSynthetic app\tflathub\n",
        std::env::consts::ARCH
    );
    let mut backend = Flatpak::new(FlatpakFixture {
        installed: Some(installed),
        ..FlatpakFixture::default()
    });
    let packages = backend.installed(&cancel).unwrap();
    assert_eq!(packages.len(), 2);
    assert!(packages
        .iter()
        .all(|package| package.display_name == "io.example.App"));
    assert!(packages
        .iter()
        .all(|package| package.summary == "Synthetic app"));
}

#[test]
fn flatpak_updates_survive_an_unreachable_remote() {
    let cancel = Cancellation::default();
    let arch = std::env::consts::ARCH;
    let installed = format!(
        "io.example.One\t{arch}\tstable\t1.0\tOne\tflathub\n\
         io.example.Two\t{arch}\tstable\t1.0\tTwo\tastrovm\n"
    );
    let mut backend = Flatpak::new(FlatpakFixture {
        installed: Some(installed.clone()),
        unreachable: vec!["astrovm"],
        ..FlatpakFixture::default()
    });
    let packages = backend.installed(&cancel).unwrap();
    let updates: Vec<_> = packages
        .iter()
        .filter(|package| package.update == UpdateAvailability::Available)
        .collect();
    assert_eq!(updates.len(), 2, "one per installation");
    assert!(updates
        .iter()
        .all(|package| package.id.name == "io.example.One"));
    // The rows are usable, but the source is not complete.
    let skipped = backend.query_errors();
    assert_eq!(skipped.len(), 2);
    assert!(skipped
        .iter()
        .all(|error| error.to_string().contains("astrovm")));
    // A search does not repeat another query's errors.
    backend.search("io.example.One", &cancel).unwrap();
    assert!(backend.query_errors().is_empty());

    // With one remote there is nothing to fall back to.
    let single_remote = FlatpakFixture {
        installed: Some(format!(
            "io.example.Two\t{arch}\tstable\t1.0\tTwo\tastrovm\n"
        )),
        unreachable: vec!["astrovm"],
        ..FlatpakFixture::default()
    };
    let mut single = Flatpak::new(single_remote.clone());
    assert!(single.installed(&cancel).is_err());
    assert!(!single_remote
        .calls
        .lock()
        .expect("read the commands that listed updates")
        .iter()
        .any(|(args, _, _)| args.iter().any(|arg| arg == "astrovm")));

    // When every remote fails the source really is unreachable.
    let mut all = Flatpak::new(FlatpakFixture {
        installed: Some(installed),
        unreachable: vec!["astrovm", "flathub"],
        ..FlatpakFixture::default()
    });
    assert!(all.installed(&cancel).is_err());
}

#[test]
fn flatpak_lists_reject_bad_identity_fields_without_looking_for_updates() {
    let cancel = Cancellation::default();
    let valid = [
        "io.example.App",
        std::env::consts::ARCH,
        "stable",
        "1.0",
        "Test app",
        "flathub",
    ];
    for column in [0, 1, 2, 5] {
        let mut fields = valid;
        fields[column] = "invalid identity with spaces";
        let fixture = FlatpakFixture {
            installed: Some(fields.join("\t")),
            ..FlatpakFixture::default()
        };
        let mut backend = Flatpak::new(fixture.clone());
        assert!(
            matches!(
                backend.installed(&cancel),
                Err(EngineError::InvalidResponse { .. })
            ),
            "column {column}"
        );
        assert!(!fixture
            .calls
            .lock()
            .expect("read the rejected listing's commands")
            .iter()
            .any(|(args, _, _)| args.iter().any(|arg| arg == "remote-ls")));
    }
}

#[test]
fn flatpak_updates_leave_out_remotes_of_bundles_and_local_builds() {
    let cancel = Cancellation::default();
    let arch = std::env::consts::ARCH;
    // Flatpak disables a bundle's remote, and never lists a local build's.
    let remotes = "flathub\tuser\n\
                   artcraft-origin\tuser,disabled,no-enumerate,no-gpg-verify\n\
                   devel-origin\tuser,no-enumerate,no-gpg-verify\n";
    let fixture = |installed: String| FlatpakFixture {
        installed: Some(installed),
        unreachable: vec!["artcraft-origin", "devel-origin"],
        remotes: Some(remotes),
        ..FlatpakFixture::default()
    };
    let mixed = format!(
        "io.example.One\t{arch}\tstable\t1.0\tOne\tflathub\n\
         io.example.Bundle\t{arch}\tstable\t1.0\tBundle\tartcraft-origin\n\
         io.example.Devel\t{arch}\tstable\t1.0\tDevel\tdevel-origin\n"
    );
    let fixture_mixed = fixture(mixed);
    let mut backend = Flatpak::new(fixture_mixed.clone());
    let packages = backend.installed(&cancel).unwrap();
    assert!(packages
        .iter()
        .any(|p| p.id.name == "io.example.One" && p.update == UpdateAvailability::Available));
    // Nothing failed: those apps just have nowhere to get updates from.
    assert!(
        backend.query_errors().is_empty(),
        "{:?}",
        backend.query_errors()
    );
    // Their remotes are never asked on their own.
    let calls = fixture_mixed.calls.lock().unwrap();
    assert!(!calls
        .iter()
        .any(|(args, _, _)| args.iter().any(|arg| arg.ends_with("-origin"))));
    drop(calls);
    // Only bundles and local builds: no updates, and no failure.
    let mut local = Flatpak::new(fixture(format!(
        "io.example.Bundle\t{arch}\tstable\t1.0\tBundle\tartcraft-origin\n"
    )));
    let packages = local.installed(&cancel).unwrap();
    assert!(packages
        .iter()
        .all(|p| p.update != UpdateAvailability::Available));
    assert!(local.query_errors().is_empty());
    // A real remote that fails still counts.
    let mut broken = Flatpak::new(FlatpakFixture {
        unreachable: vec!["artcraft-origin", "astrovm"],
        ..fixture(format!(
            "io.example.Bundle\t{arch}\tstable\t1.0\tBundle\tartcraft-origin\n\
             io.example.Two\t{arch}\tstable\t1.0\tTwo\tastrovm\n"
        ))
    });
    assert!(broken.installed(&cancel).is_err());
}

type FlatpakCall = (Vec<String>, bool, bool);

#[derive(Clone, Default)]
struct FlatpakFixture {
    calls: Arc<Mutex<Vec<FlatpakCall>>>,
    installed: Option<String>,
    user_updates: Option<Completion>,
    system_updates: Option<Completion>,
    /// A remote whose summary cannot be loaded. Flatpak then refuses to list
    /// updates from any remote unless one is named.
    unreachable: Vec<&'static str>,
    /// Flatpak has never fetched a summary, so cached reads fail.
    uncached: bool,
    /// Refreshing AppStream data fails, such as offline.
    appstream_fails: bool,
    /// What `flatpak remotes` prints: name and options.
    remotes: Option<&'static str>,
    /// What `flatpak --user mask` prints. The system has no masks.
    user_masks: Option<&'static str>,
    /// What `flatpak info --show-metadata` prints for each ref.
    metadata: Vec<(&'static str, &'static str)>,
}
impl Transport for FlatpakFixture {
    fn apt_query(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn brew(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn flatpak(
        &self,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
        system: bool,
    ) -> Result<Completion, ExecutionError> {
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        self.calls
            .lock()
            .unwrap()
            .push((args.clone(), write, system));
        if self.appstream_fails && args.contains(&"--appstream".into()) {
            return Err(ExecutionError::Failed(Completion {
                code: Some(1),
                signal: None,
                stdout: vec![],
                stderr: b"error: Unable to load summary from remote flathub: Could not resolve hostname\n".to_vec(),
                truncated: false,
                cancellation_deferred: false,
            }));
        }
        if args.contains(&"remote-ls".into()) {
            if self.uncached && args.contains(&"--cached".into()) {
                return Err(ExecutionError::Failed(Completion {
                    code: Some(1),
                    signal: None,
                    stdout: vec![],
                    stderr: b"error: Unable to load summary from remote flathub: No cached summary for remote 'flathub'\n".to_vec(),
                    truncated: false,
                    cancellation_deferred: false,
                }));
            }
            if !self.unreachable.is_empty() {
                // The remote is the only argument after `remote-ls` that
                // isn't an option.
                let asked = args.iter().skip(2).find(|arg| !arg.starts_with("--"));
                if let Some(remote) = self
                    .unreachable
                    .iter()
                    .find(|remote| asked.is_none_or(|asked| asked == *remote))
                {
                    return Err(ExecutionError::Failed(Completion {
                        code: Some(1),
                        signal: None,
                        stdout: vec![],
                        stderr: format!(
                            "error: Unable to load summary from remote {remote}: SSL connect error"
                        )
                        .into_bytes(),
                        truncated: false,
                        cancellation_deferred: false,
                    }));
                }
                return Ok(output(format!(
                    "app/io.example.One/{}/stable\t2.0\t{}\n",
                    std::env::consts::ARCH,
                    asked.unwrap()
                )));
            }
            return Ok(if system {
                self.system_updates.clone()
            } else {
                self.user_updates.clone()
            }
            .unwrap_or_else(|| output("")));
        }
        if args.contains(&"remotes".into()) {
            return Ok(output(self.remotes.unwrap_or_default()));
        }
        if args.contains(&"mask".into()) {
            return Ok(output(if system {
                ""
            } else {
                self.user_masks.unwrap_or_default()
            }));
        }
        if args.contains(&"--show-metadata".into()) {
            return Ok(output(
                self.metadata
                    .iter()
                    .find(|(reference, _)| args.last() == Some(&(*reference).to_owned()))
                    .map_or("", |(_, metadata)| *metadata),
            ));
        }
        if args.contains(&"list".into()) {
            if let Some(installed) = &self.installed {
                return Ok(output(installed));
            }
            // The user row carries flatpak's app name column; the system
            // row leaves it out, like an older fixture or a nameless ref.
            let (name, title) = if system {
                ("io.example.System", "")
            } else {
                ("io.example.User", "\tUser App")
            };
            return Ok(output(format!(
                "{name}\t{}\tstable\t1.0\tSynthetic app\tflathub\tcurrent{title}\n",
                std::env::consts::ARCH
            )));
        }
        if args.contains(&"search".into()) {
            return Ok(output(
                "Synthetic app\tSynthetic description\tio.example.User\t1.0\tstable\tflathub\n",
            ));
        }
        Ok(output(""))
    }
}

#[test]
fn flatpak_operations_keep_scope_and_noninteractive_arguments() {
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    let cancel = Cancellation::default();
    let packages = backend.installed(&cancel).unwrap();
    let user = packages
        .iter()
        .find(|p| matches!(p.id.scope, Scope::User { .. }))
        .unwrap()
        .id
        .clone();
    let system = packages
        .iter()
        .find(|p| p.id.scope == Scope::System)
        .unwrap()
        .id
        .clone();
    // Installed apps show their app name, falling back to the id.
    let names: Vec<_> = packages.iter().map(|p| p.display_name.as_str()).collect();
    assert!(names.contains(&"User App") && names.contains(&"io.example.System"));
    let offers = backend.search("io.example.User", &cancel).unwrap();
    assert_eq!(offers.len(), 2);
    let offer = offers
        .into_iter()
        .find(|package| package.id.remote.as_deref() == Some("flathub"))
        .unwrap();
    let offered_details = backend.details(&offer.id, &cancel).unwrap();
    assert_eq!(offered_details.package.id, offer.id);
    assert_eq!(offered_details.description, "Synthetic description");
    assert!(backend.search("--bad", &cancel).is_err());
    assert_eq!(backend.details(&user, &cancel).unwrap().package.id, user);
    for operation in [
        Operation::Install(user.clone()),
        Operation::Remove(user),
        Operation::Upgrade(system),
    ] {
        backend.execute(&operation, &cancel, &mut |_| {}).unwrap();
    }
    backend
        .execute(
            &Operation::Refresh {
                backend: "flatpak".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert!(calls
        .iter()
        .any(|(args, write, system)| *write && !*system && args.contains(&"flathub".into())));
    assert!(calls.iter().any(|(args, write, system)| *write
        && *system
        && args.first().is_some_and(|scope| scope == "--system")));
}

#[test]
fn flatpak_reference_install_revalidates_and_cleans_temporary_file() {
    let base =
        std::env::temp_dir().join(format!("pkgdeck-flatpakref-install-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let source = base.join("Synthetic reference.flatpakref");
    std::fs::write(
        &source,
        "[Flatpak Ref]\nName=org.example.Synthetic\nUrl=https://example.invalid/repo\n",
    )
    .unwrap();
    let cancel = Cancellation::default();
    let package = pkgdeck_core::flatpak_ref::inspect(source.to_str().unwrap(), &cancel).unwrap();
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    let mut progress = Vec::new();
    backend
        .execute(
            &Operation::Install(package.id.clone()),
            &cancel,
            &mut |item| progress.push(item),
        )
        .unwrap();
    assert!(progress.iter().any(|item| matches!(item, Progress::Message(message) if message.contains("Installing Flatpak reference"))));
    let calls = fixture.calls.lock().unwrap();
    let (args, write, system) = calls
        .iter()
        .find(|(args, _, _)| args.contains(&"--from".into()))
        .unwrap();
    assert!(*write && !*system);
    assert_eq!(args[0], "--user");
    assert!(args.contains(&"--reinstall".into()));
    let temporary = std::path::Path::new(args.last().unwrap());
    assert!(!temporary.exists());
    drop(calls);
    let mut system = package.id.clone();
    system.scope = Scope::System;
    backend
        .execute(&Operation::Install(system), &cancel, &mut |_| {})
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    let (args, write, system) = calls
        .iter()
        .rfind(|(args, _, _)| args.contains(&"--from".into()))
        .unwrap();
    assert!(*write && *system);
    assert_eq!(args[0], "--system");
    assert!(!std::path::Path::new(args.last().unwrap()).exists());
    drop(calls);
    std::fs::write(
        &source,
        "[Flatpak Ref]\nName=org.example.Other\nUrl=https://example.invalid/repo\n",
    )
    .unwrap();
    assert!(backend
        .execute(&Operation::Install(package.id), &cancel, &mut |_| {})
        .is_err());
    assert_eq!(
        fixture
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(args, _, _)| args.contains(&"--from".into()))
            .count(),
        2
    );
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn flatpak_rejects_malformed_metadata_and_foreign_operations() {
    let cancel = Cancellation::default();
    let mut backend = Flatpak::new(Raw(output("bad\tmetadata\n")));
    assert!(backend.installed(&cancel).is_err());
    let mut invalid_utf8 = Flatpak::new(Raw(Completion {
        code: Some(0),
        signal: None,
        stdout: vec![0xff],
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    }));
    assert!(invalid_utf8.installed(&cancel).is_err());
    let foreign = PackageId {
        backend: "flatpak".into(),
        name: "io.example.App".into(),
        architecture: "x86_64".into(),
        scope: Scope::Environment {
            path: "/synthetic".into(),
        },
        remote: None,
        reference: None,
    };
    assert!(backend
        .execute(&Operation::Install(foreign), &cancel, &mut |_| {})
        .is_err());
    assert!(backend
        .execute(
            &Operation::Refresh {
                backend: "apt".into()
            },
            &cancel,
            &mut |_| {}
        )
        .is_err());
}

#[test]
fn explicit_optional_sources_remain_discoverable_when_unavailable() {
    // Change PATH only in an isolated process: other tests run concurrently,
    // and a locally installed manager must never turn this into an integration test.
    if std::env::var_os("PKGDECK_UNAVAILABLE_SOURCES_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "explicit_optional_sources_remain_discoverable_when_unavailable",
                "--nocapture",
            ])
            .env("PKGDECK_UNAVAILABLE_SOURCES_CHILD", "1")
            .env("PATH", "/nonexistent-pkgdeck-fixture")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let cancel = Cancellation::default();
    for source in [
        "appimage", "flatpak", "dnf", "pacman", "zypper", "snap", "docker", "podman", "cargo",
        "npm", "pnpm", "bun", "pip", "pipx", "uv", "composer", "gem",
    ] {
        let mut engine = native_engine(
            &[source.to_string()],
            true,
            Authorization::SudoNonInteractive,
            &cancel,
        )
        .unwrap();
        let sources = engine.discover(&cancel);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].backend, source);
    }
}

#[test]
fn native_engine_accepts_source_sets() {
    let cancel = Cancellation::default();
    native_engine(&[], true, Authorization::SudoNonInteractive, &cancel).unwrap();
    let mut pair = native_engine(
        &["apt".to_string(), "flatpak".to_string()],
        true,
        Authorization::SudoNonInteractive,
        &cancel,
    )
    .unwrap();
    let mut ids: Vec<_> = pair
        .discover(&cancel)
        .into_iter()
        .map(|source| source.backend)
        .collect();
    ids.sort();
    assert_eq!(ids, vec!["apt", "flatpak"]);
    assert!(matches!(
        native_engine(
            &["apt".to_string(), "foreign".to_string()],
            false,
            Authorization::Polkit,
            &cancel
        ),
        Err(EngineError::UnknownBackend(_))
    ));
}

#[test]
fn backend_validation_preserves_invalid_and_transport_failures() {
    let cancel = Cancellation::default();
    let fixture = Fixture::new();
    *fixture.failure.lock().unwrap() = Some(ExecutionError::AuthorizationDenied);
    assert_eq!(
        Flatpak::new(fixture).detect(&cancel),
        Err(ExecutionError::AuthorizationDenied.into())
    );
    let mut flatpak = Flatpak::new(Raw(output("")));
    let foreign = PackageId {
        backend: "apt".into(),
        name: "io.example.App".into(),
        architecture: "x86_64".into(),
        scope: Scope::User { uid: 1 },
        remote: None,
        reference: None,
    };
    assert!(flatpak
        .execute(&Operation::Install(foreign), &cancel, &mut |_| {})
        .is_err());
    let mut brew = Homebrew::new(Raw(output("{\"formulae\":[]}")));
    brew.detect(&cancel).unwrap();
    let missing = PackageId {
        backend: "homebrew".into(),
        name: "missing".into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::Environment {
            path: "/synthetic".into(),
        },
        remote: None,
        reference: None,
    };
    assert_eq!(brew.details(&missing, &cancel), Err(EngineError::NotFound));
}

#[derive(Clone)]
struct FailingFlatpak(ExecutionError);
impl Transport for FailingFlatpak {
    fn apt_query(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn brew(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn flatpak(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        Err(self.0.clone())
    }
}

#[test]
fn optional_backends_report_transport_and_metadata_failures() {
    let cancel = Cancellation::default();
    let error = ExecutionError::TimedOut;
    let mut flatpak = Flatpak::new(FailingFlatpak(error.clone()));
    assert_eq!(flatpak.installed(&cancel), Err(error.clone().into()));
    assert_eq!(flatpak.detect(&cancel), Err(error.clone().into()));
    assert_eq!(
        flatpak.execute(
            &Operation::Refresh {
                backend: "flatpak".into()
            },
            &cancel,
            &mut |_| {},
        ),
        Err(error.into())
    );

    #[derive(Clone)]
    struct RelativePrefix;
    impl Transport for RelativePrefix {
        fn apt_query(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &Cancellation,
        ) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn brew(
            &self,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            Ok(output("relative-prefix\\n"))
        }
        fn flatpak(
            &self,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
    }
    let mut relative_prefix = Homebrew::new(RelativePrefix);
    assert!(relative_prefix.detect(&cancel).is_err());
}
#[test]
fn failures_preserve_native_categories() {
    for error in [
        ExecutionError::Disabled("missing".into()),
        ExecutionError::AuthorizationDenied,
        ExecutionError::LockBusy,
        ExecutionError::TimedOut,
    ] {
        let fixture = Fixture::new();
        *fixture.failure.lock().unwrap() = Some(error.clone());
        let expected = match error {
            ExecutionError::Disabled(reason) => Ok(Availability::Unavailable(reason)),
            e => Err(e.into()),
        };
        assert_eq!(
            Apt::new(fixture.clone()).detect(&Cancellation::default()),
            expected
        );
        assert_eq!(
            Homebrew::new(fixture).detect(&Cancellation::default()),
            expected
        );
    }
}

#[derive(Clone)]
struct Raw(Completion);
impl Transport for Raw {
    fn apt_query(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        Ok(self.0.clone())
    }
    fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
        Ok(self.0.clone())
    }
    fn brew(
        &self,
        args: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        if args == [OsString::from("--prefix")] {
            Ok(output("/synthetic"))
        } else {
            Ok(self.0.clone())
        }
    }
    fn flatpak(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        Ok(self.0.clone())
    }
    fn system_manager(
        &self,
        _: &str,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        Ok(self.0.clone())
    }
}
#[test]
fn malformed_metadata_is_never_treated_as_an_empty_success() {
    let cancel = Cancellation::default();
    let mut truncated = output("[]");
    truncated.truncated = true;
    let mut failed = output("[]");
    failed.code = Some(1);
    for result in [output("not json"), truncated, failed] {
        assert!(Apt::new(Raw(result.clone()))
            .search("fixture", &cancel)
            .is_err());
        let mut brew = Homebrew::new(Raw(result));
        brew.detect(&cancel).unwrap();
        assert!(brew.installed(&cancel).is_err());
    }
    for formula in [
        json!({"full_name":"../unsafe"}),
        json!({"full_name":"--option"}),
    ] {
        let mut value = json!({"full_name":"fixture","desc":null,"homepage":"","versions":{"stable":"1.0"},"revision":2,"installed":[],"outdated":false,"dependencies":[]});
        value["full_name"] = formula["full_name"].clone();
        let mut brew = Homebrew::new(Raw(output(json!({"formulae":[value]}).to_string())));
        brew.detect(&cancel).unwrap();
        assert!(brew.installed(&cancel).is_err());
    }
    let value = json!({"full_name":"fixture","desc":null,"homepage":"","versions":{"stable":"1.0"},"revision":2,"installed":[],"outdated":false,"dependencies":[]});
    let mut brew = Homebrew::new(Raw(output(json!({"formulae":[value]}).to_string())));
    assert!(brew.installed(&cancel).is_err());
    brew.detect(&cancel).unwrap();
    assert_eq!(
        brew.installed(&cancel).unwrap()[0]
            .candidate_version
            .as_deref(),
        Some("1.0_2")
    );
    for invalid in [output([0xff]), output("--option\n")] {
        let mut brew = Homebrew::new(Raw(invalid));
        brew.detect(&cancel).unwrap();
        assert!(brew.search("", &cancel).is_err());
    }
}
#[test]
fn native_apt_transport_reads_host_metadata_or_reports_prerequisites() {
    use pkgdeck_core::host::{Authorization, Host, Runtime};
    let cancel = Cancellation::default();
    let native = NativeTransport {
        host: Host::new(
            Runtime::Native,
            [("PATH".into(), "/usr/bin:/bin".into())].into(),
        ),
        authorization: Authorization::SudoNonInteractive,
    };
    // Read-only integration: no packages are installed by this test.
    match native.apt_query("detect", "", "", &cancel) {
        Ok(_) => assert!(native
            .apt_query(
                "search",
                "pkgdeck-nonexistent-synthetic-fixture",
                "",
                &cancel
            )
            .unwrap()
            .stdout
            .starts_with(b"[]")),
        Err(error) => assert!(matches!(
            error,
            ExecutionError::Failed(_) | ExecutionError::Io(_) | ExecutionError::Disabled(_)
        )),
    }
    let unavailable = NativeTransport {
        host: Host::new(
            Runtime::Native,
            [("PATH".into(), "/nonexistent-fixture".into())].into(),
        ),
        authorization: Authorization::SudoNonInteractive,
    };
    assert!(matches!(
        unavailable.apt_query("detect", "", "", &cancel),
        Err(ExecutionError::Disabled(_))
    ));
    let sandbox = NativeTransport {
        host: Host::new(Runtime::Flatpak, Default::default()),
        authorization: Authorization::Polkit,
    };
    assert!(sandbox.apt_query("detect", "", "", &cancel).is_err());
    assert!(sandbox.apt_write(AptAction::Refresh, &cancel).is_err());
    assert!(sandbox.brew(&[], &cancel, true).is_err());
    assert!(matches!(
        native_engine(
            &["foreign".to_string()],
            false,
            Authorization::Polkit,
            &cancel
        ),
        Err(EngineError::UnknownBackend(_))
    ));
}

#[test]
fn homebrew_reports_linked_version_when_old_kegs_are_retained() {
    let cancel = Cancellation::default();
    for (linked, installed) in [(json!("1.0"), "1.0"), (json!(null), "2.0")] {
        let value = json!({"full_name":"fixture","desc":null,"homepage":"","versions":{"stable":"2.0"},"revision":0,"installed":[{"version":"2.0"},{"version":"1.0"}],"linked_keg":linked,"outdated":false,"dependencies":[]});
        let mut brew = Homebrew::new(Raw(output(json!({"formulae":[value]}).to_string())));
        brew.detect(&cancel).unwrap();
        assert_eq!(
            brew.installed(&cancel).unwrap()[0]
                .installed_version
                .as_deref(),
            Some(installed)
        );
    }
}

#[test]
fn flatpak_remote_search_details_and_upgrade_all() {
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    let cancel = Cancellation::default();
    let results = backend.search("io.example.User", &cancel).unwrap();
    // Each installation offers its own target; installed state must not leak.
    assert_eq!(results.len(), 2);
    assert!(matches!(results[0].id.scope, Scope::User { .. }));
    assert_eq!(results[0].installed_version.as_deref(), Some("1.0"));
    let system_offer = results
        .iter()
        .find(|p| p.id.scope == Scope::System)
        .unwrap();
    assert!(system_offer.installed_version.is_none());
    backend
        .execute(
            &Operation::Install(system_offer.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(fixture
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(args, write, system)| *write
            && *system
            && args.contains(&"install".into())
            && args.contains(&"--system".into())));
    let id = results[0].id.clone();
    assert!(id.remote.is_none());
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    let mut missing = id.clone();
    missing.name = "io.example.Missing".into();
    missing.reference = Some(format!(
        "app/io.example.Missing/{}/stable",
        std::env::consts::ARCH
    ));
    assert_eq!(
        backend.details(&missing, &cancel),
        Err(EngineError::NotFound)
    );
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "flatpak".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert!(calls.iter().any(|(args, write, system)| *write
        && !*system
        && args.contains(&"update".into())
        && args.contains(&"--assumeyes".into())));
    assert!(calls.iter().any(|(args, write, system)| *write
        && *system
        && args.contains(&"update".into())
        && args.contains(&"--assumeyes".into())));
    assert!(backend
        .execute(
            &Operation::UpgradeAll {
                backend: "apt".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .is_err());
}

#[test]
fn flatpak_search_rejects_malformed_remote_metadata() {
    let cancel = Cancellation::default();
    for metadata in [
        "only\tthree\tfields\n",
        "Name\tDescription\tbad id!\t1.0\tstable\tflathub\n",
        "Name\tDescription\tio.example.App\t1.0\tstable\t\n",
        "Name\tDescription\tio.example.App\t1.0\tstable\t!!!\n",
    ] {
        let mut backend = Flatpak::new(Raw(output(metadata)));
        assert!(backend.search("io.example.App", &cancel).is_err());
    }
}

#[test]
fn flatpak_search_without_matches_is_empty_not_malformed() {
    // flatpak prints a (translated) notice instead of rows when nothing
    // matches, such as for an installation without remotes.
    #[derive(Clone)]
    struct Notice(&'static str);
    impl Transport for Notice {
        fn apt_query(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &Cancellation,
        ) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn brew(
            &self,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn flatpak(
            &self,
            args: &[OsString],
            _: &Cancellation,
            _: bool,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            // Only search prints the notice; an empty list prints nothing.
            Ok(output(if args.contains(&"search".into()) {
                self.0
            } else {
                ""
            }))
        }
    }
    let cancel = Cancellation::default();
    for notice in ["No matches found\n", "Keine Treffer gefunden\n", "\n"] {
        let mut backend = Flatpak::new(Notice(notice));
        assert_eq!(backend.search("htop", &cancel), Ok(vec![]), "{notice:?}");
    }
}

#[test]
fn flatpak_detect_reports_unavailable_backend() {
    let cancel = Cancellation::default();
    let mut backend = Flatpak::new(FailingFlatpak(ExecutionError::Disabled("missing".into())));
    assert_eq!(
        backend.detect(&cancel),
        Ok(Availability::Unavailable("missing".into()))
    );
}

#[test]
fn flatpak_remote_search_requires_explicit_installation_scope() {
    let cancel = Cancellation::default();
    let mut engine = Engine::default();
    engine
        .register(Flatpak::new(FlatpakFixture::default()))
        .unwrap();
    let report = engine.search("io.example.User", &cancel);
    assert!(report.failures.is_empty());
    let id = report
        .select(&Selector {
            name: "io.example.User".into(),
            backend: Some("flatpak".into()),
            architecture: None,
            scope: Some(Scope::User {
                uid: rustix::process::getuid().as_raw(),
            }),
        })
        .unwrap();
    assert!(id.remote.is_none());
    assert_eq!(engine.details(&id, &cancel).unwrap().package.id, id);
}

#[test]
fn flatpak_search_survives_failing_system_scope() {
    #[derive(Clone)]
    struct UserOnly;
    impl Transport for UserOnly {
        fn apt_query(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: &Cancellation,
        ) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn brew(
            &self,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            unreachable!()
        }
        fn flatpak(
            &self,
            args: &[OsString],
            _: &Cancellation,
            _: bool,
            system: bool,
        ) -> Result<Completion, ExecutionError> {
            if args.iter().any(|arg| arg == "list") {
                return Ok(output(""));
            }
            if system {
                return Err(ExecutionError::TimedOut);
            }
            Ok(output(
                "Synthetic app\tSynthetic description\tio.example.App\t1.0\tstable\tflathub\n",
            ))
        }
    }
    let cancel = Cancellation::default();
    let mut backend = Flatpak::new(UserOnly);
    let results = backend.search("io.example.App", &cancel).unwrap();
    assert_eq!(results.len(), 1);
    assert!(matches!(results[0].id.scope, Scope::User { .. }));
}

/// Holds each Flatpak read until every read of its group has started, so
/// reads that run one after another time out instead of answering.
#[derive(Clone, Default)]
struct FlatpakGate {
    state: Arc<(Mutex<FlatpakGateState>, std::sync::Condvar)>,
}
#[derive(Default)]
struct FlatpakGateState {
    /// How many reads of each group must be in flight together.
    groups: std::collections::BTreeMap<&'static str, usize>,
    arrived: std::collections::BTreeMap<&'static str, usize>,
    timed_out: Vec<String>,
}
impl FlatpakGate {
    fn expect(&self, groups: &[(&'static str, usize)]) {
        let mut state = self.state.0.lock().unwrap();
        state.groups = groups.iter().copied().collect();
        state.arrived.clear();
    }
    fn timed_out(&self) -> Vec<String> {
        self.state.0.lock().unwrap().timed_out.clone()
    }
}
impl Transport for FlatpakGate {
    fn flatpak(
        &self,
        args: &[OsString],
        _: &Cancellation,
        _: bool,
        system: bool,
    ) -> Result<Completion, ExecutionError> {
        // Whether Flatpak may use its cached summaries doesn't matter here.
        let args: Vec<_> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .filter(|arg| arg != "--cached")
            .collect();
        // Neither installation masks anything. Masks are read only after
        // the updates, so they aren't part of what runs at once.
        if args[1] == "mask" {
            return Ok(output(""));
        }
        // Searches and listings are local reads; update checks name a
        // remote once asking every remote failed.
        let group = match (args[1].as_str(), args.len()) {
            ("search" | "list", _) => "read",
            (_, 4) => "updates",
            _ => "remote",
        };
        let (lock, ready) = &*self.state;
        let mut state = lock.lock().unwrap();
        *state.arrived.entry(group).or_default() += 1;
        ready.notify_all();
        let target = state.groups[group];
        let (mut state, wait) = ready
            .wait_timeout_while(state, std::time::Duration::from_secs(10), |state| {
                state.arrived[group] < target
            })
            .unwrap();
        if wait.timed_out() {
            state.timed_out.push(args.join(" "));
        }
        drop(state);
        let arch = std::env::consts::ARCH;
        let name = if system { "System" } else { "User" };
        if group == "updates" {
            return Err(ExecutionError::Failed(Completion {
                code: Some(1),
                signal: None,
                stdout: vec![],
                stderr: b"error: Unable to load summary from remote astrovm".to_vec(),
                truncated: false,
                cancellation_deferred: false,
            }));
        }
        Ok(output(match args[1].as_str() {
            "search" => format!(
                "{name} app\tSynthetic description\tio.example.{name}\t1.0\tstable\tflathub\n"
            ),
            "list" => format!(
                "io.example.{name}\t{arch}\tstable\t1.0\tSynthetic app\tflathub\n\
                 io.example.Other\t{arch}\tstable\t1.0\tSynthetic app\tastrovm\n"
            ),
            _ if args[4] == "flathub" => {
                format!("app/io.example.{name}/{arch}/stable\t2.0\tflathub\n")
            }
            _ => String::new(),
        }))
    }
}

#[test]
fn flatpak_reads_both_installations_at_once() {
    let cancel = Cancellation::default();
    let gate = FlatpakGate::default();
    let mut backend = Flatpak::new(gate.clone());
    // Both catalogs and both inventories are read together.
    gate.expect(&[("read", 4)]);
    let offers = backend.search("example", &cancel).unwrap();
    let names: Vec<_> = offers.iter().map(|offer| offer.id.name.as_str()).collect();
    assert_eq!(
        names,
        ["io.example.User", "io.example.System"],
        "user first"
    );
    assert!(matches!(offers[0].id.scope, Scope::User { .. }));
    assert_eq!(offers[1].id.scope, Scope::System);
    assert!(offers.iter().all(|offer| offer.installed_version.is_some()));
    // Each installation lists and checks updates alongside the other, and
    // every remote of both installations is asked at once.
    gate.expect(&[("read", 2), ("updates", 2), ("remote", 4)]);
    let installed = backend.installed(&cancel).unwrap();
    let rows: Vec<_> = installed
        .iter()
        .map(|package| {
            (
                package.id.name.as_str(),
                package.id.scope == Scope::System,
                package.update == UpdateAvailability::Available,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("io.example.User", false, true),
            ("io.example.Other", false, false),
            ("io.example.System", true, true),
            ("io.example.Other", true, false),
        ]
    );
    assert!(backend.query_errors().is_empty());
    assert!(gate.timed_out().is_empty(), "{:?}", gate.timed_out());
}

const CARGO_LIST: &str = "cargo-install-test v1.2.3 (registry+https://github.com/rust-lang/crates.io-index):\n    cargo-install-test\n\nripgrep v14.1.0:\n    rg\nsourceless v2.0.0:\n    sourceless\n";
const NPM_LIST: &str =
    r#"{"dependencies": {"left-pad": {"version": "1.3.0"}, "@scope/tool": {"version": "2.0.0"}}}"#;
const NPM_OUTDATED: &str =
    r#"{"left-pad": {"current": "1.3.0", "wanted": "1.3.1", "latest": "2.0.0"}}"#;
const PNPM_LIST: &str = r#"[{"path": "/home/test/.local/share/pnpm/global/9", "private": true, "dependencies": {"typescript": {"from": "typescript", "version": "7.0.2"}}}]"#;

type DevCall = (String, Vec<String>, bool);

#[derive(Clone, Default)]
struct DevFixture {
    home: Option<String>,
    version: String,
    root: Option<String>,
    list: String,
    list_after_write: Option<String>,
    outdated: Option<String>,
    bun_preview: Option<String>,
    bun_lookup_truncated: bool,
    pnpm_exclusions: Option<String>,
    list_failed_stdout: Option<String>,
    fail: Option<ExecutionError>,
    fail_writes: bool,
    fail_spec: Option<String>,
    venv: Option<String>,
    pip_list: String,
    pip_outdated: Option<String>,
    extra_env: std::collections::BTreeMap<String, String>,
    registry: Option<String>,
    /// `gem search --remote` keeps only the registry rows whose name
    /// contains the pattern, ignoring case, as RubyGems does.
    gem_matches: bool,
    /// A subcommand that behaves as if the user cancelled it.
    cancel_on: Option<String>,
    /// A write subcommand that finishes after the user asked to cancel.
    deferred_write: Option<String>,
    calls: Arc<Mutex<Vec<DevCall>>>,
}

impl DevFixture {
    fn calls(&self) -> Vec<DevCall> {
        self.calls.lock().unwrap().clone()
    }
    fn writes(&self, executable: &str) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|(exe, _, write)| exe == executable && *write)
            .map(|(_, args, _)| args)
            .collect()
    }
    fn list_result(&self) -> Result<Completion, ExecutionError> {
        match &self.list_failed_stdout {
            Some(stdout) => Err(ExecutionError::Failed(Completion {
                code: Some(1),
                signal: None,
                stdout: stdout.as_bytes().to_vec(),
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            })),
            None => Ok(output(&self.list)),
        }
    }
}

impl Transport for DevFixture {
    fn apt_query(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn brew(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn flatpak(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn env(&self, name: &str) -> Option<OsString> {
        if let Some(value) = self.extra_env.get(name) {
            return Some(OsString::from(value));
        }
        if name == "HOME" {
            self.home.clone().map(OsString::from)
        } else if name == "VIRTUAL_ENV" {
            self.venv.clone().map(OsString::from)
        } else {
            None
        }
    }
    fn venv_pip(
        &self,
        _venv: &std::path::Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        if cancel.requested() {
            return Err(ExecutionError::Cancelled);
        }
        let rendered: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        self.calls
            .lock()
            .unwrap()
            .push(("pip".into(), rendered.clone(), write));
        if let Some(error) = &self.fail {
            return Err(error.clone());
        }
        if write && self.fail_writes {
            return Err(ExecutionError::Failed(Completion {
                code: Some(1),
                signal: None,
                stdout: vec![],
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            }));
        }
        let first = rendered.first().map(String::as_str);
        match first {
            Some("--version") => Ok(output(&self.version)),
            Some("list") if rendered.contains(&"--outdated".to_string()) => {
                match &self.pip_outdated {
                    Some(json) => Ok(output(json)),
                    None => Err(ExecutionError::Failed(Completion {
                        code: Some(1),
                        signal: None,
                        stdout: vec![],
                        stderr: vec![],
                        truncated: false,
                        cancellation_deferred: false,
                    })),
                }
            }
            Some("list") => Ok(output(&self.pip_list)),
            _ => Ok(output("")),
        }
    }
    fn dev_tool(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        if cancel.requested() {
            return Err(ExecutionError::Cancelled);
        }
        let rendered: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        self.calls
            .lock()
            .unwrap()
            .push((executable.into(), rendered.clone(), write));
        if let Some(error) = &self.fail {
            return Err(error.clone());
        }
        if write
            && (self.fail_writes
                || self
                    .fail_spec
                    .as_ref()
                    .is_some_and(|spec| rendered.contains(spec)))
        {
            return Err(ExecutionError::Failed(Completion {
                code: Some(1),
                signal: None,
                stdout: vec![],
                stderr: vec![],
                truncated: false,
                cancellation_deferred: false,
            }));
        }
        let first = rendered.first().map(String::as_str);
        if first.is_some() && first == self.cancel_on.as_deref() {
            return Err(ExecutionError::Cancelled);
        }
        if write && first.is_some() && first == self.deferred_write.as_deref() {
            return Ok(Completion {
                code: Some(0),
                signal: None,
                stdout: vec![],
                stderr: vec![],
                truncated: false,
                cancellation_deferred: true,
            });
        }
        // Registry searches, however the command is spelled (`cargo --config
        // … search`, `composer global search`).
        if !write && rendered.iter().any(|arg| arg == "search") {
            return match &self.registry {
                Some(text) if self.gem_matches => {
                    let pattern = rendered[2].replace("\\.", ".").to_ascii_lowercase();
                    Ok(output(
                        text.lines()
                            .filter(|line| {
                                let name = line.split(' ').next().unwrap_or_default();
                                name.to_ascii_lowercase().contains(&pattern)
                            })
                            .map(|line| format!("{line}\n"))
                            .collect::<String>(),
                    ))
                }
                Some(text) => Ok(output(text)),
                None => Err(ExecutionError::Failed(Completion {
                    code: Some(1),
                    signal: None,
                    stdout: vec![],
                    stderr: b"network unreachable".to_vec(),
                    truncated: false,
                    cancellation_deferred: false,
                })),
            };
        }
        match (executable, first) {
            (_, Some("--version")) => Ok(output(&self.version)),
            (_, Some("root")) => match &self.root {
                Some(root) => Ok(output(format!("{root}\n"))),
                None => Err(ExecutionError::Disabled(format!(
                    "{executable} home not found"
                ))),
            },
            ("cargo", Some("install")) if rendered.contains(&"--list".to_string()) => {
                self.list_result()
            }
            ("npm", Some("ls")) | ("pnpm", Some("ls")) => self
                .list_after_write
                .as_ref()
                .filter(|_| !self.writes(executable).is_empty())
                .map_or_else(|| self.list_result(), |list| Ok(output(list))),
            ("npm", Some("outdated")) | ("pnpm", Some("outdated")) => match &self.outdated {
                Some(json) => Ok(output(json)),
                None => Err(ExecutionError::Failed(Completion {
                    code: Some(1),
                    signal: None,
                    stdout: vec![],
                    stderr: vec![],
                    truncated: false,
                    cancellation_deferred: false,
                })),
            },
            ("pnpm", Some("config")) => {
                Ok(output(self.pnpm_exclusions.as_deref().unwrap_or("null")))
            }
            ("pipx", Some("list")) if rendered.contains(&"--outdated".to_string()) => {
                match &self.outdated {
                    Some(json) => Ok(output(json)),
                    None => Err(ExecutionError::Failed(Completion {
                        code: Some(1),
                        signal: None,
                        stdout: vec![],
                        stderr: vec![],
                        truncated: false,
                        cancellation_deferred: false,
                    })),
                }
            }
            ("pipx", Some("list")) => self.list_result(),
            ("pipx", Some("runpip")) => match &self.pip_outdated {
                Some(json) => Ok(output(json)),
                None => Err(ExecutionError::Failed(Completion {
                    code: Some(1),
                    signal: None,
                    stdout: vec![],
                    stderr: vec![],
                    truncated: false,
                    cancellation_deferred: false,
                })),
            },
            ("uv", Some("tool")) if rendered.get(1).map(String::as_str) == Some("dir") => {
                match &self.root {
                    Some(root) => Ok(output(format!("{root}\n"))),
                    None => Err(ExecutionError::Disabled("uv not found".into())),
                }
            }
            ("uv", Some("tool")) => {
                if rendered.contains(&"--outdated".to_string()) {
                    match &self.outdated {
                        Some(text) => Ok(output(text)),
                        None => Err(ExecutionError::Failed(Completion {
                            code: Some(1),
                            signal: None,
                            stdout: vec![],
                            stderr: vec![],
                            truncated: false,
                            cancellation_deferred: false,
                        })),
                    }
                } else {
                    self.list_result()
                }
            }
            ("composer", Some("config")) => match &self.root {
                Some(root) => Ok(output(format!("{root}\n"))),
                None => Err(ExecutionError::Disabled("Composer not found".into())),
            },
            ("composer", Some("global")) => {
                if rendered.contains(&"--outdated".to_string()) {
                    match &self.outdated {
                        Some(json) => Ok(output(json)),
                        None => Err(ExecutionError::Failed(Completion {
                            code: Some(1),
                            signal: None,
                            stdout: vec![],
                            stderr: vec![],
                            truncated: false,
                            cancellation_deferred: false,
                        })),
                    }
                } else {
                    self.list_result()
                }
            }
            // `bun pm view … version`: every tool's latest version.
            ("bun", Some("pm")) => match &self.outdated {
                Some(text) => Ok(Completion {
                    truncated: self.bun_lookup_truncated,
                    ..output(text)
                }),
                None => Err(ExecutionError::Failed(Completion {
                    code: Some(1),
                    signal: None,
                    stdout: vec![],
                    stderr: b"network unreachable".to_vec(),
                    truncated: false,
                    cancellation_deferred: false,
                })),
            },
            ("bun", Some("add")) if !write => {
                Ok(output(self.bun_preview.as_deref().unwrap_or_default()))
            }
            ("mise", Some("ls")) => self.list_result(),
            ("mise", Some("outdated")) => {
                Ok(output(self.outdated.clone().unwrap_or_else(|| "{}".into())))
            }
            ("mise", Some("registry")) => {
                Ok(output(self.registry.clone().unwrap_or_else(|| "[]".into())))
            }
            ("gem", Some("env")) => match &self.root {
                Some(root) => Ok(output(format!(
                    "RubyGems Environment:\n- USER INSTALLATION DIRECTORY: {root}\n"
                ))),
                None => Err(ExecutionError::Disabled("RubyGems not found".into())),
            },
            ("gem", Some("outdated")) => match &self.outdated {
                Some(text) => Ok(output(text)),
                None => Err(ExecutionError::Failed(Completion {
                    code: Some(1),
                    signal: None,
                    stdout: vec![],
                    stderr: vec![],
                    truncated: false,
                    cancellation_deferred: false,
                })),
            },
            _ => Ok(output("")),
        }
    }
}

fn dev_id(backend: &str, name: &str, home: &str) -> PackageId {
    PackageId {
        backend: backend.into(),
        name: name.into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::Environment { path: home.into() },
        remote: None,
        reference: None,
    }
}

#[test]
fn cargo_lifecycle() {
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "cargo 1.98.1\n".into(),
        list: CARGO_LIST.into(),
        ..DevFixture::default()
    };
    let mut backend = DevTool::cargo(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 3);
    assert!(installed.iter().all(|p| p.installed_version.is_some()));
    // Rows a search lists; unversioned exact-name offers are never listed.
    let listed = |packages: Vec<Package>| {
        packages
            .into_iter()
            .filter(|p| p.installed_version.is_some() || p.candidate_version.is_some())
            .count()
    };
    assert_eq!(listed(backend.search("cargo-install", &cancel).unwrap()), 1);
    let candidates = backend.search("missing-tool", &cancel).unwrap();
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].installed_version.is_none());
    assert!(backend.search("--evil", &cancel).unwrap().is_empty());
    let id = installed[0].id.clone();
    assert_eq!(
        id.scope,
        Scope::Environment {
            path: "/home/test/.cargo".into()
        }
    );
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    assert_eq!(
        backend.details(
            &dev_id("cargo", "missing-tool", "/home/test/.cargo"),
            &cancel
        ),
        Err(EngineError::NotFound)
    );
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("cargo", "new-tool", "/home/test/.cargo")),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "cargo".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(!progress.is_empty());
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "cargo".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Install(dev_id("apt", "new-tool", "/home/test/.cargo")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    assert!(backend
        .execute(
            &Operation::Install(dev_id("cargo", "--evil", "/home/test/.cargo")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    let writes = fixture.writes("cargo");
    assert!(writes.contains(&vec!["install".into(), "new-tool".into()]));
    assert!(writes.contains(&vec![
        "install".into(),
        "--force".into(),
        installed[0].id.name.clone()
    ]));
    assert!(writes.contains(&vec!["uninstall".into(), installed[0].id.name.clone()]));
    // Offline, no tool is known to be outdated, so updating all reinstalls
    // none of them.
    assert_eq!(
        writes
            .iter()
            .filter(|args| args.contains(&"--force".into()))
            .count(),
        1
    );
}

#[test]
fn searches_reach_each_registry_through_the_managers_own_search() {
    let cancel = Cancellation::default();
    let listed = |packages: Vec<Package>| {
        packages
            .into_iter()
            .filter(|p| p.installed_version.is_some() || p.candidate_version.is_some())
            .map(|p| {
                (
                    p.id.name,
                    p.candidate_version.unwrap_or_default(),
                    p.installed_version.is_some(),
                )
            })
            .collect::<Vec<_>>()
    };
    // npm: JSON from `npm search`; pnpm and Bun use npm's search too.
    let npm_hits = r#"[
      {"name": "ripgrep", "version": "0.3.1", "description": "ripgrep in npm"},
      {"name": "left-pad", "version": "1.3.0", "description": "Installed already"},
      {"name": "typescript", "version": "7.0.2", "description": "Installed with pnpm"},
      {"name": "../evil", "version": "1.0.0"}
    ]"#;
    for (make, list, installed) in [
        (
            DevTool::npm as fn(DevFixture) -> DevTool<DevFixture>,
            NPM_LIST,
            "left-pad",
        ),
        (DevTool::pnpm, PNPM_LIST, "typescript"),
    ] {
        let fixture = DevFixture {
            version: "12.0.2\n".into(),
            root: Some("/home/test/lib/node_modules".into()),
            list: list.into(),
            registry: Some(npm_hits.into()),
            ..DevFixture::default()
        };
        let mut backend = make(fixture.clone());
        backend.detect(&cancel).unwrap();
        let found = listed(backend.search("pad", &cancel).unwrap());
        assert!(
            found.contains(&("ripgrep".into(), "0.3.1".into(), false)),
            "{found:?}"
        );
        // A registry hit that is installed is the installed row, listed once.
        assert_eq!(
            found.iter().filter(|(name, ..)| name == installed).count(),
            1
        );
        assert!(found
            .iter()
            .any(|(name, _, is_installed)| name == installed && *is_installed));
        assert!(found.iter().all(|(name, ..)| name != "../evil"));
        assert!(fixture.calls().iter().any(|(exe, args, write)| exe == "npm"
            && !write
            && args
                == &[
                    "search",
                    "--json",
                    "--searchlimit=20",
                    "--fetch-retries=0",
                    "--fetch-timeout=15000",
                    "--",
                    "pad"
                ]));
        // Exact names stay offers and never query the registry, so an
        // unrelated npm package cannot make an install ambiguous.
        let before = fixture.calls().len();
        let exact = backend.lookup("ripgrep", &cancel).unwrap();
        assert_eq!(exact.len(), 1);
        assert!(exact[0].candidate_version.is_none() && exact[0].installed_version.is_none());
        assert!(fixture.calls()[before..]
            .iter()
            .all(|(_, args, _)| args.first().map(String::as_str) != Some("search")));
    }
    // crates.io through `cargo search`.
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "cargo 1.98.1\n".into(),
        list: CARGO_LIST.into(),
        registry: Some("fd-find = \"10.3.0\"       # A simple, fast alternative to find\n... and 680 crates more (use --limit N to see more)\nnote: to learn more about a package, run `cargo info <name>`\n".into()),
        ..DevFixture::default()
    };
    let mut cargo = DevTool::cargo(fixture.clone());
    cargo.detect(&cancel).unwrap();
    assert_eq!(
        listed(cargo.search("fd-find", &cancel).unwrap()),
        [("fd-find".into(), "10.3.0".into(), false)]
    );
    assert!(fixture.calls().iter().any(|(_, args, _)| args
        == &[
            "--config",
            "net.retry=0",
            "--config",
            "http.timeout=15",
            "search",
            "--limit",
            "20",
            "--",
            "fd-find"
        ]));
    // RubyGems through `gem search --remote`, only for plain gem names.
    let gem_home = std::env::temp_dir().join(format!("pkgdeck-gem-search-{}", std::process::id()));
    std::fs::create_dir_all(gem_home.join("specifications")).unwrap();
    let fixture = DevFixture {
        version: "4.0.20\n".into(),
        root: Some(gem_home.display().to_string()),
        registry: Some("rubocop-rspec (3.10.2)\nrubocop-rails (2.30.0, 2.29.1)\nnokogiri (1.19.4 ruby aarch64-linux-gnu x86_64-darwin, 1.17.2 x86_64-linux)\n".into()),
        ..DevFixture::default()
    };
    let mut gem = DevTool::gem(fixture.clone());
    gem.detect(&cancel).unwrap();
    let found = listed(gem.search("rubocop", &cancel).unwrap());
    assert!(found.contains(&("rubocop-rails".into(), "2.30.0".into(), false)));
    // Platform labels after the version are not part of it.
    assert!(found.contains(&("nokogiri".into(), "1.19.4".into(), false)));
    // Dots are literal, not regular expression wildcards.
    gem.search("rack.test", &cancel).unwrap();
    assert!(fixture
        .calls()
        .iter()
        .any(|(_, args, _)| args == &["search", "--remote", r"rack\.test"]));
    let before = fixture.calls().len();
    gem.search("a(b", &cancel).unwrap();
    gem.search("ab", &cancel).unwrap();
    assert!(fixture.calls()[before..]
        .iter()
        .all(|(_, args, _)| args.first().map(String::as_str) != Some("search")));
    // RubyGems lists matches alphabetically; the exact name survives the cap.
    let rows: String = (0..25)
        .map(|n| format!("a-rack-helper-{n:02} (1.0.{n})\n"))
        .chain(["rack (3.2.1)\n".to_string()])
        .collect();
    let mut many = DevTool::gem(DevFixture {
        version: "4.0.20\n".into(),
        root: Some(gem_home.display().to_string()),
        registry: Some(rows),
        ..DevFixture::default()
    });
    many.detect(&cancel).unwrap();
    let found = listed(many.search("rack", &cancel).unwrap());
    assert_eq!(found.len(), 20);
    assert_eq!(found[0], ("rack".into(), "3.2.1".into(), false));
    std::fs::remove_dir_all(&gem_home).unwrap();
    // Packagist through `composer search`, which reports no version.
    let fixture = DevFixture {
        version: "Composer version 2.10.2\n".into(),
        root: Some("/home/test/.config/composer".into()),
        list: "{}".into(),
        registry: Some(r#"[{"name": "monolog/monolog", "description": "Logging", "url": "https://packagist.org/packages/monolog/monolog"}]"#.into()),
        ..DevFixture::default()
    };
    let mut composer = DevTool::composer(fixture.clone());
    composer.detect(&cancel).unwrap();
    assert_eq!(
        listed(composer.search("monolog", &cancel).unwrap()),
        [("monolog/monolog".into(), "latest".into(), false)]
    );
    // Searches in the global context that `global require` installs from.
    assert!(fixture
        .calls()
        .iter()
        .any(|(_, args, _)| args == &["global", "search", "--format=json", "--", "monolog"]));
    // Offline: installed matches remain and the search does not fail.
    let mut offline = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        ..DevFixture::default()
    });
    offline.detect(&cancel).unwrap();
    for query in ["left", "LEFT", "left-pad"] {
        assert_eq!(
            listed(offline.search(query, &cancel).unwrap()),
            [("left-pad".into(), "1.3.0".into(), true)]
        );
    }
    assert!(listed(offline.search("missing", &cancel).unwrap()).is_empty());
    // Cancelling a registry search cancels the search.
    let mut cancelled = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        registry: Some("[]".into()),
        cancel_on: Some("search".into()),
        ..DevFixture::default()
    });
    cancelled.detect(&cancel).unwrap();
    assert_eq!(
        cancelled.search("left", &cancel),
        Err(EngineError::Cancelled)
    );
    // PyPI has no search: pipx and uv never run one.
    let fixture = DevFixture {
        version: "uv 0.12.11\n".into(),
        root: Some("/home/test/.local/share/uv/tools".into()),
        list: UV_LIST.into(),
        registry: Some("unexpected".into()),
        ..DevFixture::default()
    };
    let mut uv = DevTool::uv(fixture.clone());
    uv.detect(&cancel).unwrap();
    uv.search("cowsay", &cancel).unwrap();
    assert!(fixture
        .calls()
        .iter()
        .all(|(_, args, _)| args.first().map(String::as_str) != Some("search")));
}

#[test]
fn registry_searches_are_reused_while_typing() {
    let cancel = Cancellation::default();
    let searches = |fixture: &DevFixture| {
        fixture
            .calls()
            .iter()
            .filter(|(_, args, write)| !write && args.iter().any(|arg| arg == "search"))
            .count()
    };
    let listed = |packages: Vec<Package>| {
        packages
            .into_iter()
            .filter(|p| p.candidate_version.is_some())
            .map(|p| (p.id.name, p.candidate_version.unwrap_or_default()))
            .collect::<Vec<_>>()
    };
    // RubyGems lists every gem containing the query, so longer queries that
    // contain a searched one narrow its list without asking again, and
    // still rank as a fresh search would.
    let gem_home = std::env::temp_dir().join(format!("pkgdeck-gem-reuse-{}", std::process::id()));
    std::fs::create_dir_all(gem_home.join("specifications")).unwrap();
    let rows: String = (0..25)
        .map(|n| format!("a-kde-helper-{n:02} (1.0.{n})\n"))
        .chain(
            [
                "akdec (0.1)",
                "KDE-tools (2.0)",
                "kdeconnect (1.0)",
                "kdec (0.3)",
                "kdx (0.2)",
            ]
            .map(|row| format!("{row}\n")),
        )
        .collect();
    let gem_fixture = || DevFixture {
        version: "4.0.20\n".into(),
        root: Some(gem_home.display().to_string()),
        registry: Some(rows.clone()),
        gem_matches: true,
        ..DevFixture::default()
    };
    let fixture = gem_fixture();
    let mut gem = DevTool::gem(fixture.clone());
    gem.detect(&cancel).unwrap();
    let kde = listed(gem.search("kde", &cancel).unwrap());
    assert_eq!(kde.len(), 20);
    assert_eq!(kde[0], ("KDE-tools".into(), "2.0".into()));
    assert_eq!(searches(&fixture), 1);
    for query in ["kdec", "KDE", "kde-t", "kdeconnect", "kde"] {
        let fresh_fixture = gem_fixture();
        let mut fresh = DevTool::gem(fresh_fixture.clone());
        fresh.detect(&cancel).unwrap();
        assert_eq!(
            listed(gem.search(query, &cancel).unwrap()),
            listed(fresh.search(query, &cancel).unwrap()),
            "{query}"
        );
        assert_eq!(searches(&fresh_fixture), 1);
    }
    assert_eq!(
        listed(gem.search("kdec", &cancel).unwrap()),
        [
            ("kdec".into(), "0.3".into()),
            ("kdeconnect".into(), "1.0".into()),
            ("akdec".into(), "0.1".into()),
        ]
    );
    assert_eq!(searches(&fixture), 1);
    // A query that does not contain a searched one asks the registry.
    assert_eq!(
        listed(gem.search("kdx", &cancel).unwrap()),
        [("kdx".into(), "0.2".into())]
    );
    assert_eq!(searches(&fixture), 2);
    // Too short to search, so nothing is narrowed either.
    assert!(listed(gem.search("kd", &cancel).unwrap()).is_empty());
    assert_eq!(searches(&fixture), 2);
    // `gem search` exits cleanly with no rows when it cannot reach a
    // source, so empty answers are asked again rather than reused.
    for query in ["qqq", "qqq", "qqqx"] {
        assert!(listed(gem.search(query, &cancel).unwrap()).is_empty());
    }
    assert_eq!(searches(&fixture), 5);
    // Only the most recent answers are kept.
    for n in 0..15 {
        gem.search(&format!("helper-{n:02}"), &cancel).unwrap();
    }
    assert_eq!(searches(&fixture), 20);
    gem.search("kdx", &cancel).unwrap();
    assert_eq!(searches(&fixture), 20);
    gem.search("kdec", &cancel).unwrap();
    assert_eq!(searches(&fixture), 21);
    // A change asks the registry again.
    let offer = gem
        .search("kdeconnect", &cancel)
        .unwrap()
        .into_iter()
        .find(|p| p.id.name == "kdeconnect")
        .unwrap();
    assert_eq!(searches(&fixture), 21);
    gem.execute(&Operation::Install(offer.id), &cancel, &mut |_| {})
        .unwrap();
    gem.search("kdeconnect", &cancel).unwrap();
    assert_eq!(searches(&fixture), 22);
    std::fs::remove_dir_all(&gem_home).unwrap();

    // npm ranks and caps its answers, so only the same query is reused.
    let npm_fixture = |registry: Option<&str>| DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        registry: registry.map(Into::into),
        ..DevFixture::default()
    };
    let fixture = npm_fixture(Some(
        r#"[{"name": "lerna", "version": "9.0.0", "description": "Monorepos"}]"#,
    ));
    let mut npm = DevTool::npm(fixture.clone());
    npm.detect(&cancel).unwrap();
    for _ in 0..2 {
        assert_eq!(
            listed(npm.search("le", &cancel).unwrap()),
            [
                ("left-pad".into(), "1.3.0".into()),
                ("lerna".into(), "9.0.0".into())
            ]
        );
    }
    assert_eq!(searches(&fixture), 1);
    npm.search("ler", &cancel).unwrap();
    assert_eq!(searches(&fixture), 2);
    // The npm registry refuses 1 or more than 64 characters, so those are
    // not sent; installed matches remain.
    let long = "a".repeat(65);
    for query in ["l", " l ", "é", long.as_str()] {
        npm.search(query, &cancel).unwrap();
    }
    assert_eq!(
        listed(npm.search("l", &cancel).unwrap()),
        [
            ("@scope/tool".into(), "2.0.0".into()),
            ("left-pad".into(), "1.3.0".into())
        ]
    );
    assert_eq!(searches(&fixture), 2);
    npm.search(&long[1..], &cancel).unwrap();
    assert_eq!(searches(&fixture), 3);
    // Failed or unreadable answers are not kept.
    for registry in [None, Some("not json")] {
        let fixture = npm_fixture(registry);
        let mut npm = DevTool::npm(fixture.clone());
        npm.detect(&cancel).unwrap();
        npm.search("left", &cancel).unwrap();
        npm.search("left", &cancel).unwrap();
        assert_eq!(searches(&fixture), 2);
    }
}

#[test]
fn registries_without_search_offer_known_ai_tools_by_exact_package() {
    let cancel = Cancellation::default();
    let npm_fixture = DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        ..DevFixture::default()
    };
    let mut npm = DevTool::npm(npm_fixture.clone());
    npm.detect(&cancel).unwrap();
    let offers: Vec<_> = npm
        .search("copilot", &cancel)
        .unwrap()
        .into_iter()
        .filter(|p| p.candidate_version.is_some())
        .collect();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].id.name, "@github/copilot");
    assert_eq!(offers[0].display_name, "GitHub Copilot CLI");
    assert_eq!(offers[0].candidate_version.as_deref(), Some("latest"));
    assert!(offers[0].installed_version.is_none());
    // The visible offer opens its details, as the GUI does on selection.
    let details = npm.details(&offers[0].id, &cancel).unwrap();
    assert_eq!(details.package.display_name, "GitHub Copilot CLI");
    // The offer installs the exact package, never the product name.
    npm.execute(
        &Operation::Install(offers[0].id.clone()),
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(
        npm_fixture.writes("npm"),
        vec![vec![
            "install".to_string(),
            "--global".into(),
            "@github/copilot".into()
        ]]
    );
    // A catalog alias keeps the exact package name typed installable:
    // `amp` is also an unrelated npm package.
    let amp = npm.search("amp", &cancel).unwrap();
    assert!(amp.iter().any(|p| p.id.name == "@sourcegraph/amp"));
    assert!(amp
        .iter()
        .any(|p| p.id.name == "amp" && p.candidate_version.is_none()));
    // PyPI-only tools are not offered through npm.
    assert!(npm
        .search("aider", &cancel)
        .unwrap()
        .iter()
        .all(|p| p.id.name != "aider-chat"));

    let mut uv = DevTool::uv(DevFixture {
        version: "uv 0.12.11\n".into(),
        root: Some("/home/test/.local/share/uv/tools".into()),
        list: UV_LIST.into(),
        ..DevFixture::default()
    });
    uv.detect(&cancel).unwrap();
    let offers: Vec<_> = uv
        .search("aider", &cancel)
        .unwrap()
        .into_iter()
        .filter(|p| p.candidate_version.is_some())
        .collect();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].id.name, "aider-chat");
    // An installed catalog tool found by its product name is shown as
    // installed, not offered again.
    let mut installed = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: r#"{"dependencies": {"@anthropic-ai/claude-code": {"version": "2.1.283"}}}"#.into(),
        ..DevFixture::default()
    });
    installed.detect(&cancel).unwrap();
    let claude: Vec<_> = installed
        .search("Claude Code", &cancel)
        .unwrap()
        .into_iter()
        .filter(|p| p.id.name == "@anthropic-ai/claude-code")
        .collect();
    assert_eq!(claude.len(), 1);
    assert_eq!(claude[0].installed_version.as_deref(), Some("2.1.283"));
    // Cargo has no catalog route, so it keeps its plain install-by-name offer.
    let mut cargo = DevTool::cargo(DevFixture {
        home: Some("/home/test".into()),
        version: "cargo 1.98.1\n".into(),
        list: CARGO_LIST.into(),
        ..DevFixture::default()
    });
    cargo.detect(&cancel).unwrap();
    let offers = cargo.search("copilot", &cancel).unwrap();
    assert_eq!(offers.len(), 1);
    assert_eq!(offers[0].id.name, "copilot");
    assert!(offers[0].candidate_version.is_none());
}

#[test]
fn npm_lifecycle() {
    let fixture = DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        outdated: Some(NPM_OUTDATED.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::npm(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    let outdated = installed.iter().find(|p| p.id.name == "left-pad").unwrap();
    assert_eq!(outdated.update, UpdateAvailability::Available);
    assert_eq!(outdated.candidate_version.as_deref(), Some("1.3.1"));
    let current = installed
        .iter()
        .find(|p| p.id.name == "@scope/tool")
        .unwrap();
    assert_eq!(current.update, UpdateAvailability::Current);
    assert_eq!(current.candidate_version.as_deref(), Some("2.0.0"));
    let id = outdated.id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("npm", "new-tool", "/home/test/lib/node_modules")),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "npm".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "npm".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Install(dev_id("npm", "../evil", "/home/test/lib/node_modules")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    assert_eq!(
        fixture.writes("npm"),
        [
            ["install", "--global", "new-tool"],
            ["install", "--global", "left-pad@1.3.1"],
            ["uninstall", "--global", "left-pad"],
            ["install", "--global", "left-pad@1.3.1"],
        ]
    );
}

#[test]
fn npm_upgrade_skips_downgrades_in_single_and_bulk_updates() {
    let fixture = DevFixture {
        version: "12.2.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: r#"{"dependencies": {
            "cf": {"version": "1.0.0-rc.0"},
            "other-tool": {"version": "1.0.0"},
            "local-tool": {"version": "1.0.0", "resolved": "file:../local-tool"},
            "git-tool": {"version": "1.0.0", "resolved": "git+ssh://git@example.invalid/tool"},
            "registry-tool": {"version": "1.0.0", "resolved": "https://registry.example.invalid/registry-tool/-/registry-tool-1.0.0.tgz"},
            "same-version": {"version": "1.0.0+old"},
            "unknown-version": {"version": "local"}
        }}"#
        .into(),
        outdated: Some(
            r#"{
            "cf": {"current": "1.0.0-rc.0", "wanted": "0.15.0", "latest": "0.15.0"},
            "other-tool": {"wanted": "1.1.0", "latest": "2.0.0"},
            "local-tool": {"wanted": "2.0.0"},
            "git-tool": {"wanted": "2.0.0"},
            "registry-tool": {"wanted": "1.2.0"},
            "same-version": {"wanted": "1.0.0+new"},
            "unknown-version": {"wanted": "2.0.0"}
        }"#
            .into(),
        ),
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    let packages = backend.installed(&cancel).unwrap();
    let ready: Vec<_> = packages
        .iter()
        .filter(|package| package.update == UpdateAvailability::Available)
        .map(|package| package.id.name.as_str())
        .collect();
    // A package the registry sent is updated. One from a folder or git is not.
    assert_eq!(ready, ["other-tool", "registry-tool"]);
    let cf = packages
        .iter()
        .find(|package| package.id.name == "cf")
        .unwrap();
    assert_eq!(cf.candidate_version.as_deref(), Some("1.0.0-rc.0"));
    backend
        .execute(&Operation::Upgrade(cf.id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert!(fixture.writes("npm").is_empty());

    let all = Operation::UpgradeAll {
        backend: "npm".into(),
    };
    backend.execute(&all, &cancel, &mut |_| {}).unwrap();
    assert_eq!(
        fixture.writes("npm"),
        [
            ["install", "--global", "other-tool@1.1.0"],
            ["install", "--global", "registry-tool@1.2.0"]
        ]
    );

    let fixture = DevFixture {
        outdated: Some(r#"{"cf": {"wanted": "1.0.0-rc.1", "latest": "1.0.0-rc.1"}}"#.into()),
        ..fixture
    };
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    assert_eq!(
        backend
            .details(&cf.id, &cancel)
            .unwrap()
            .package
            .candidate_version
            .as_deref(),
        Some("1.0.0-rc.1")
    );
    backend
        .execute(&Operation::Upgrade(cf.id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(
        fixture.writes("npm").last().unwrap(),
        &["install", "--global", "cf@1.0.0-rc.1"]
    );
}

#[test]
fn npm_bulk_upgrade_continues_after_failure_and_stops_after_deferred_cancellation() {
    let fixture = DevFixture {
        version: "12.2.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list:
            r#"{"dependencies": {"first": {"version": "1.0.0"}, "second": {"version": "1.0.0"}}}"#
                .into(),
        outdated: Some(r#"{"first": {"wanted": "2.0.0"}, "second": {"wanted": "2.0.0"}}"#.into()),
        fail_writes: true,
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let all = Operation::UpgradeAll {
        backend: "npm".into(),
    };
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    assert!(backend.execute(&all, &cancel, &mut |_| {}).is_err());
    assert_eq!(
        fixture.writes("npm"),
        [
            ["install", "--global", "first@2.0.0"],
            ["install", "--global", "second@2.0.0"]
        ]
    );

    let fixture = DevFixture {
        fail_writes: false,
        deferred_write: Some("install".into()),
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    assert!(
        backend
            .execute(&all, &cancel, &mut |_| {})
            .unwrap()
            .cancellation_deferred
    );
    assert_eq!(
        fixture.writes("npm"),
        [["install", "--global", "first@2.0.0"]]
    );

    let fixture = DevFixture {
        fail_spec: Some("first@2.0.0".into()),
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    assert!(backend.execute(&all, &cancel, &mut |_| {}).is_err());
    assert_eq!(fixture.writes("npm").len(), 2);
}

#[test]
fn npm_rechecks_installed_versions_and_refuses_failed_update_checks() {
    let fixture = DevFixture {
        version: "12.2.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list:
            r#"{"dependencies": {"first": {"version": "1.0.0"}, "second": {"version": "1.0.0"}}}"#
                .into(),
        list_after_write: Some(
            r#"{"dependencies": {"first": {"version": "2.0.0"}, "second": {"version": "3.0.0"}}}"#
                .into(),
        ),
        outdated: Some(r#"{"first": {"wanted": "2.0.0"}, "second": {"wanted": "2.0.0"}}"#.into()),
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let all = Operation::UpgradeAll {
        backend: "npm".into(),
    };
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    backend.execute(&all, &cancel, &mut |_| {}).unwrap();
    assert_eq!(
        fixture.writes("npm"),
        [["install", "--global", "first@2.0.0"]]
    );

    let offline = DevFixture {
        outdated: None,
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::npm(offline.clone());
    backend.detect(&cancel).unwrap();
    assert_eq!(backend.installed(&cancel).unwrap().len(), 2);
    let id = dev_id("npm", "first", "/home/test/lib/node_modules");
    assert!(backend
        .execute(&Operation::Upgrade(id), &cancel, &mut |_| {})
        .is_err());
    assert!(offline
        .calls()
        .iter()
        .any(|(_, args, _)| args == &["outdated", "--global", "--json", "--all=false"]));
    assert!(offline.writes("npm").is_empty());

    let mut backend = DevTool::npm(DevFixture {
        cancel_on: Some("outdated".into()),
        ..offline
    });
    backend.detect(&cancel).unwrap();
    assert_eq!(backend.installed(&cancel), Err(EngineError::Cancelled));
}

#[test]
fn npm_named_upgrade_uses_the_global_entry_and_reports_a_cancelled_write() {
    let fixture = DevFixture {
        version: "12.2.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: r#"{"dependencies":{"tool":{"version":"1.0.0"},"nested-only":{"version":"1.0.0"}}}"#.into(),
        outdated: Some(r#"{
            "tool": {"location":"/home/test/lib/node_modules/tool","wanted":"2.0.0"},
            "nested-only": {"location":"/home/test/lib/node_modules/peer/node_modules/nested-only","wanted":"2.0.0"}
        }"#.into()),
        cancel_on: Some("install".into()),
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let mut backend = DevTool::npm(fixture.clone());
    backend.detect(&cancel).unwrap();
    let packages = backend.installed(&cancel).unwrap();
    assert_eq!(packages[0].update, UpdateAvailability::Current);
    assert_eq!(packages[1].candidate_version.as_deref(), Some("2.0.0"));
    let result = backend.execute(
        &Operation::Upgrade(packages[1].id.clone()),
        &cancel,
        &mut |_| {},
    );
    assert_eq!(result, Err(EngineError::Cancelled));
    assert_eq!(
        fixture.writes("npm"),
        [["install", "--global", "tool@2.0.0"]]
    );
}

#[test]
fn pnpm_lifecycle() {
    let fixture = DevFixture {
        version: "10.0.0\n".into(),
        root: Some("/home/test/.local/share/pnpm/global/9".into()),
        list: PNPM_LIST.into(),
        outdated: Some("{}".into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::pnpm(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].update, UpdateAvailability::Current);
    assert_eq!(installed[0].candidate_version.as_deref(), Some("7.0.2"));
    let id = installed[0].id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id(
                "pnpm",
                "new-tool",
                "/home/test/.local/share/pnpm/global/9",
            )),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "pnpm".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "pnpm".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Upgrade(dev_id("pnpm", "typescript", "/elsewhere")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    assert_eq!(
        fixture.writes("pnpm"),
        [
            ["add", "--global", "new-tool"],
            ["remove", "--global", "typescript"]
        ]
    );
}

#[test]
fn pnpm_outdated_newer_reports_available() {
    let base = std::env::temp_dir().join(format!("pkgdeck-pnpm-group-{}", std::process::id()));
    let actual = base.join("actual");
    let group = actual.join("group");
    let alias = base.join("alias");
    std::fs::create_dir_all(&group).unwrap();
    std::os::unix::fs::symlink(&actual, &alias).unwrap();
    std::fs::write(
        group.join("package.json"),
        r#"{"dependencies":{"@scope/peer":"1.0.0","typescript":"7.0.2"}}"#,
    )
    .unwrap();
    let fixture = DevFixture {
        version: "12.21.0\n".into(),
        root: Some(alias.display().to_string()),
        list: r#"[{"path": "/global", "dependencies": {
            "typescript": {"from": "typescript", "version": "7.0.2", "path": "/global/group/node_modules/typescript"},
            "@scope/peer": {"from": "@scope/peer", "version": "1.0.0", "path": "/global/group/node_modules/@scope/peer"},
            "ahead": {"from": "ahead", "version": "1.0.0-rc.0"},
            "alias": {"from": "different-package", "version": "1.0.0"}
        }}]"#
            .replacen("/global", &alias.display().to_string(), 1)
            .replace("/global", &actual.display().to_string()),
        outdated: Some(
            r#"{
            "typescript": {"current": "7.0.2", "wanted": "7.0.2", "latest": "7.1.0"},
            "@scope/peer": {"latest": "2.0.0"},
            "ahead": {"latest": "0.15.0"},
            "alias": {"latest": "2.0.0"}
        }"#
            .into(),
        ),
        pnpm_exclusions: Some(r#"["existing-package"]"#.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::pnpm(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    let find = |name| {
        installed
            .iter()
            .find(|package| package.id.name == name)
            .unwrap()
    };
    let typescript = find("typescript");
    assert_eq!(typescript.update, UpdateAvailability::Available);
    assert_eq!(typescript.candidate_version.as_deref(), Some("7.1.0"));
    for name in ["ahead", "alias"] {
        let package = find(name);
        assert_eq!(package.update, UpdateAvailability::Current);
        backend
            .execute(
                &Operation::Upgrade(package.id.clone()),
                &cancel,
                &mut |_| {},
            )
            .unwrap();
    }
    assert!(fixture.writes("pnpm").is_empty());
    backend
        .execute(
            &Operation::Upgrade(typescript.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "pnpm".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        fixture.writes("pnpm"),
        [
            vec![
                "add",
                "--global",
                "@scope/peer@1.0.0,typescript@7.1.0",
                "--config.minimumReleaseAgeExclude=existing-package",
                "--config.minimumReleaseAgeExclude=@scope/peer@1.0.0"
            ],
            vec!["add", "--global", "@scope/peer@2.0.0,typescript@7.1.0"],
        ]
    );
    let fixture = DevFixture {
        version: "11.20.0\n".into(),
        pnpm_exclusions: Some(String::new()),
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::pnpm(fixture.clone());
    backend.detect(&cancel).unwrap();
    backend
        .execute(
            &Operation::Upgrade(typescript.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        fixture.writes("pnpm"),
        [[
            "add",
            "--global",
            "@scope/peer@1.0.0,typescript@7.1.0",
            "--config.minimumReleaseAgeExclude=@scope/peer@1.0.0"
        ]]
    );
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn pnpm_refuses_to_replace_a_group_with_a_non_registry_member() {
    let base =
        std::env::temp_dir().join(format!("pkgdeck-pnpm-local-group-{}", std::process::id()));
    let group = base.join("group");
    std::fs::create_dir_all(&group).unwrap();
    let fixture = DevFixture {
        version: "12.21.0\n".into(),
        root: Some(base.display().to_string()),
        list: r#"[{"path": "/global", "dependencies": {
            "tool": {"from": "tool", "version": "1.0.0", "path": "/global/group/node_modules/tool"},
            "local": {"from": "local", "version": "1.0.0", "path": "/global/group/node_modules/local"}
        }}]"#.replace("/global", &base.display().to_string()),
        outdated: Some(r#"{"tool": {"latest": "2.0.0"}}"#.into()),
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let mut backend = DevTool::pnpm(fixture.clone());
    backend.detect(&cancel).unwrap();
    let update = Operation::Upgrade(dev_id("pnpm", "tool", &base.display().to_string()));
    let error = backend.execute(&update, &cancel, &mut |_| {}).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Missing global install manifest"),
        "{error}"
    );
    std::fs::write(
        group.join("package.json"),
        r#"{"dependencies":{"local":"file:../local.tgz","tool":"1.0.0"}}"#,
    )
    .unwrap();
    let error = backend.execute(&update, &cancel, &mut |_| {}).unwrap_err();
    assert!(
        error.to_string().contains("Cannot preserve local"),
        "{error}"
    );
    assert!(fixture.writes("pnpm").is_empty());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn pnpm_rechecks_each_tool_after_a_write() {
    let fixture = DevFixture {
        version: "10.0.0\n".into(),
        root: Some("/global".into()),
        list: r#"[{"path":"/global","dependencies":{
            "first":{"version":"1.0.0","path":"/global/group/node_modules/other"},
            "second":{"version":"1.0.0","path":"/global/group/packages/second"},
            "third":{"version":"1.0.0"},
            "fourth":{"version":"1.0.0"}
        }}]"#.into(),
        list_after_write: Some(r#"[{"path":"/global","dependencies":{
            "first":{"version":"2.0.0"},
            "second":{"version":"1.0.0","path":"/global/group/packages/second"},
            "third":{"version":"3.0.0"}
        }}]"#.into()),
        outdated: Some(r#"{"first":{"latest":"2.0.0"},"second":{"latest":"2.0.0"},"third":{"latest":"2.0.0"},"fourth":{"latest":"2.0.0"}}"#.into()),
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let mut backend = DevTool::pnpm(fixture.clone());
    backend.detect(&cancel).unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "pnpm".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        fixture.writes("pnpm"),
        [
            ["add", "--global", "first@2.0.0"],
            ["add", "--global", "second@2.0.0"]
        ]
    );
    let fixture = DevFixture {
        version: "12.21.0\n".into(),
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::pnpm(fixture.clone());
    backend.detect(&cancel).unwrap();
    let id = dev_id("pnpm", "first", "/global");
    let error = backend
        .execute(&Operation::Upgrade(id), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Cannot find the global install group"),
        "{error}"
    );
    assert!(fixture.writes("pnpm").is_empty());
}

#[test]
fn pnpm_without_its_bin_directory_on_path_is_unavailable() {
    // pnpm 12's output when `pnpm setup` never ran.
    let failed = |stderr: &str| {
        Some(ExecutionError::Failed(Completion {
            code: Some(1),
            signal: None,
            stdout: vec![],
            stderr: stderr.as_bytes().to_vec(),
            truncated: false,
            cancellation_deferred: false,
        }))
    };
    let not_in_path = "Error: ERR_PNPM_GLOBAL_BIN_DIR_NOT_IN_PATH\n\n  × The configured global bin directory \"/Users/test/Library/pnpm/bin\" is not\n  │ in PATH\n  help: Run \"pnpm setup\" to update your shell configuration.\n";
    let cancel = Cancellation::default();
    let mut pnpm = DevTool::pnpm(DevFixture {
        fail: failed(not_in_path),
        ..DevFixture::default()
    });
    match pnpm.detect(&cancel) {
        Ok(Availability::Unavailable(reason)) => assert!(reason.contains("pnpm setup"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // Any other pnpm failure, or npm, still reports the failure.
    let mut other = DevTool::pnpm(DevFixture {
        fail: failed("Error: ERR_PNPM_UNEXPECTED\n"),
        ..DevFixture::default()
    });
    assert!(other.detect(&cancel).is_err());
    let mut npm = DevTool::npm(DevFixture {
        fail: failed(not_in_path),
        ..DevFixture::default()
    });
    assert!(npm.detect(&cancel).is_err());
}

#[test]
fn bun_lifecycle() {
    let base = std::env::temp_dir().join(format!("pkgdeck-bun-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let modules = base.join(".bun/install/global/node_modules");
    for (dir, manifest) in [
        (
            "alpha",
            r#"{"name": "alpha", "version": "1.0.0", "description": "Alpha tool", "homepage": "https://example.invalid"}"#,
        ),
        ("beta", r#"{"name": "beta", "version": "2.0.0"}"#),
        (
            "@scope/gamma",
            r#"{"name": "@scope/gamma", "version": "3.0.0"}"#,
        ),
        ("broken", "not json"),
        ("noversion", r#"{"name": "noversion"}"#),
        ("badname", r#"{"name": "--evil", "version": "1.0.0"}"#),
        // A dependency of an installed tool, hoisted next to it.
        ("hoisted", r#"{"name": "hoisted", "version": "4.0.0"}"#),
    ] {
        let dir = modules.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("package.json"), manifest).unwrap();
    }
    std::fs::write(modules.join("stray.txt"), "not a package").unwrap();
    // Bun's global manifest names what the user installed; `missing` was
    // removed from disk and `../escape` is not a package name.
    std::fs::write(
        base.join(".bun/install/global/package.json"),
        r#"{"dependencies": {"alpha": "^1.0.0", "beta": "latest", "@scope/gamma": "^3.0.0",
            "broken": "*", "noversion": "*", "badname": "*", "missing": "*", "../escape": "*"}}"#,
    )
    .unwrap();
    let fixture = DevFixture {
        home: Some(base.to_str().unwrap().into()),
        version: "1.3.0\n".into(),
        ..DevFixture::default()
    };
    let mut backend = DevTool::bun(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 3);
    assert!(!installed.iter().any(|p| p.id.name == "hoisted"));
    let alpha = installed.iter().find(|p| p.id.name == "alpha").unwrap();
    assert_eq!(alpha.summary, "Alpha tool");
    assert_eq!(alpha.homepages, ["https://example.invalid"]);
    assert_eq!(alpha.update, UpdateAvailability::Current);
    let beta = installed.iter().find(|p| p.id.name == "beta").unwrap();
    assert_eq!(beta.summary, "Bun-installed command-line tool");
    assert!(beta.homepages.is_empty());
    assert!(installed.iter().any(|p| p.id.name == "@scope/gamma"));
    let home = format!("{}/.bun/install/global", base.display());
    assert_eq!(
        alpha.id.scope,
        Scope::Environment {
            path: home.clone().into()
        }
    );
    assert_eq!(
        backend.details(&alpha.id, &cancel).unwrap().package.id,
        alpha.id
    );
    assert_eq!(
        backend.details(&dev_id("bun", "missing", &home), &cancel),
        Err(EngineError::NotFound)
    );
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("bun", "new-tool", &home)),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(alpha.id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(alpha.id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "bun".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "bun".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Remove(dev_id("bun", "alpha", "/elsewhere")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    assert_eq!(
        fixture.writes("bun"),
        [
            ["add", "--global", "new-tool"],
            ["remove", "--global", "alpha"]
        ]
    );
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn cargo_checks_crates_io_for_newer_versions() {
    // A crates.io tool with a newer release, one ahead of crates.io, and a
    // path install that crates.io can't know about.
    let list = "ripgrep v14.1.0:\n    rg\nfd-find v10.0.0 (registry+https://github.com/rust-lang/crates.io-index):\n    fd\nlocal v0.1.0 (/home/test/src/local):\n    local\n";
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "cargo 1.98.1\n".into(),
        list: list.into(),
        registry: Some(
            "ripgrep = \"15.2.0\"    # Fast grep\nfd-find = \"9.0.0\"    # Find\nlocal = \"9.0.0\"\n"
                .into(),
        ),
        ..DevFixture::default()
    };
    let mut backend = DevTool::cargo(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    let find = |name: &str| installed.iter().find(|p| p.id.name == name).unwrap();
    assert_eq!(find("ripgrep").update, UpdateAvailability::Available);
    assert_eq!(find("ripgrep").candidate_version.as_deref(), Some("15.2.0"));
    assert_eq!(find("fd-find").update, UpdateAvailability::Current);
    assert_eq!(find("fd-find").candidate_version, None);
    assert_eq!(find("local").update, UpdateAvailability::Current);
    let searched = |fixture: &DevFixture| {
        fixture
            .calls()
            .into_iter()
            .filter(|(_, args, _)| args.iter().any(|arg| arg == "search"))
            .map(|(_, args, _)| args.last().cloned().unwrap())
            .collect::<Vec<_>>()
    };
    let mut names = searched(&fixture);
    names.sort();
    assert_eq!(names, ["fd-find", "ripgrep"]);
    // Details check only the tool that opens; searches check none.
    let ripgrep = find("ripgrep").id.clone();
    let details = backend.details(&ripgrep, &cancel).unwrap();
    assert_eq!(details.package.candidate_version.as_deref(), Some("15.2.0"));
    assert_eq!(searched(&fixture).len(), 3);
    backend.search("fd", &cancel).unwrap();
    assert_eq!(searched(&fixture)[3..], ["fd"]);
    // Offline, tools stay listed without a candidate.
    let mut offline = DevTool::cargo(DevFixture {
        registry: None,
        ..fixture.clone()
    });
    assert_eq!(offline.detect(&cancel), Ok(Availability::Available));
    assert!(offline
        .installed(&cancel)
        .unwrap()
        .iter()
        .all(|p| p.candidate_version.is_none()));
    // Cancelling during the check stops the listing.
    let mut cancelled = DevTool::cargo(DevFixture {
        cancel_on: Some("--config".into()),
        ..fixture
    });
    assert_eq!(cancelled.detect(&cancel), Ok(Availability::Available));
    assert_eq!(cancelled.installed(&cancel), Err(EngineError::Cancelled));
}

#[test]
fn cargo_updates_only_outdated_crates_io_tools_with_their_features() {
    let base = std::env::temp_dir().join(format!("pkgdeck-cargo-updates-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join(".cargo")).unwrap();
    std::fs::write(
        base.join(".cargo/.crates2.json"),
        r#"{"installs": {"bat 0.24.0 (registry+https://github.com/rust-lang/crates.io-index)": {"all_features": true}, "ripgrep 14.1.0 (registry+https://github.com/rust-lang/crates.io-index)": {"features": ["pcre2"], "all_features": false, "no_default_features": true}}}"#,
    )
    .unwrap();
    // Two outdated crates.io tools, a current one, and two from elsewhere
    // whose names crates.io has for other crates.
    let list = "bat v0.24.0:\n    bat\nfd-find v10.0.0:\n    fd\nripgrep v14.1.0:\n    rg\navm v1.1.2 (https://github.com/solana-foundation/anchor?tag=v1.1.2#24035e2b):\n    avm\nlocal v0.1.0 (/home/test/src/local):\n    local\nother v0.1.0 (registry `my-registry`):\n    other\nvendored v0.1.0 (dir /home/test/vendor):\n    vendored\n";
    let fixture = DevFixture {
        home: Some(base.to_str().unwrap().into()),
        version: "cargo 1.98.1\n".into(),
        list: list.into(),
        registry: Some(
            "bat = \"0.25.0\"\nfd-find = \"10.0.0\"\nripgrep = \"15.2.0\"\navm = \"9.0.0\"\nlocal = \"9.0.0\"\nother = \"9.0.0\"\nvendored = \"9.0.0\"\n"
                .into(),
        ),
        ..DevFixture::default()
    };
    let mut backend = DevTool::cargo(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let all = Operation::UpgradeAll {
        backend: "cargo".into(),
    };
    backend.execute(&all, &cancel, &mut |_| {}).unwrap();
    assert_eq!(
        fixture.writes("cargo"),
        [
            vec!["install", "--force", "--all-features", "bat"],
            vec![
                "install",
                "--force",
                "--no-default-features",
                "--features=pcre2",
                "ripgrep"
            ]
        ]
    );
    // Updating a tool from git by hand is refused, instead of installing
    // crates.io's crate of the same name.
    let installed = backend.installed(&cancel).unwrap();
    let avm = installed.iter().find(|p| p.id.name == "avm").unwrap();
    assert_eq!(
        backend
            .execute(&Operation::Upgrade(avm.id.clone()), &cancel, &mut |_| {})
            .unwrap_err()
            .to_string(),
        "avm was installed from a Git repository, not crates.io. Update it the way you installed it."
    );
    let local = installed.iter().find(|p| p.id.name == "local").unwrap();
    assert_eq!(
        backend
            .execute(&Operation::Upgrade(local.id.clone()), &cancel, &mut |_| {})
            .unwrap_err()
            .to_string(),
        "local was installed from a folder, not crates.io. Update it the way you installed it."
    );
    let other = installed.iter().find(|p| p.id.name == "other").unwrap();
    assert_eq!(
        backend
            .execute(&Operation::Upgrade(other.id.clone()), &cancel, &mut |_| {})
            .unwrap_err()
            .to_string(),
        "other was installed from another registry, not crates.io. Update it the way you installed it."
    );
    let vendored = installed.iter().find(|p| p.id.name == "vendored").unwrap();
    assert_eq!(
        backend
            .execute(
                &Operation::Upgrade(vendored.id.clone()),
                &cancel,
                &mut |_| {}
            )
            .unwrap_err()
            .to_string(),
        "vendored was installed from a folder, not crates.io. Update it the way you installed it."
    );
    assert_eq!(fixture.writes("cargo").len(), 2);
    let cancelled = DevFixture {
        calls: Default::default(),
        ..fixture.clone()
    };
    let mut backend = DevTool::cargo(cancelled.clone());
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let stop = Cancellation::default();
    assert_eq!(
        backend.execute(&all, &stop, &mut |progress| {
            if matches!(progress, Progress::Package(name) if name == "ripgrep") {
                stop.cancel();
            }
        }),
        Err(EngineError::Cancelled)
    );
    assert_eq!(
        cancelled.writes("cargo"),
        [["install", "--force", "--all-features", "bat"]]
    );
    // One tool failing doesn't keep the next from updating.
    let failing = DevFixture {
        fail_writes: true,
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::cargo(failing.clone());
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    assert!(backend.execute(&all, &cancel, &mut |_| {}).is_err());
    assert_eq!(failing.writes("cargo").len(), 2);
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn bun_checks_the_registry_for_newer_versions() {
    let base = std::env::temp_dir().join(format!("pkgdeck-bun-updates-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let global = base.join(".bun/install/global");
    for (name, version) in [
        ("alpha", "1.0.0"),
        ("beta", "2.0.0"),
        ("odd", "1.0"),
        ("forked", "1.0.0"),
    ] {
        let dir = global.join("node_modules").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            format!(r#"{{"name": "{name}", "version": "{version}"}}"#),
        )
        .unwrap();
    }
    std::fs::write(
        global.join("package.json"),
        r#"{"dependencies": {"alpha": "*", "beta": "*", "odd": "*", "forked": "github:me/forked"}}"#,
    )
    .unwrap();
    let fixture = DevFixture {
        home: Some(base.to_str().unwrap().into()),
        version: "1.4.2\n".into(),
        // The registry's latest release, for every tool.
        outdated: Some("1.5.0\n".into()),
        bun_preview: Some("bun add\n\ninstalled alpha@1.4.8\n".into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::bun(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    let find = |name: &str| installed.iter().find(|p| p.id.name == name).unwrap();
    assert_eq!(find("alpha").update, UpdateAvailability::Available);
    assert_eq!(find("alpha").candidate_version.as_deref(), Some("1.5.0"));
    // Older than installed, or not a version PkgDeck can compare.
    assert_eq!(find("beta").update, UpdateAvailability::Current);
    assert_eq!(find("odd").update, UpdateAvailability::Current);
    // From git, so npm's package of the same name is another one.
    assert_eq!(find("forked").update, UpdateAvailability::Current);
    let mut views: Vec<Vec<String>> = fixture
        .calls()
        .into_iter()
        .filter(|(exe, args, _)| exe == "bun" && args.first().map(String::as_str) == Some("pm"))
        .map(|(_, args, _)| args)
        .collect();
    views.sort();
    assert_eq!(views.len(), 3);
    assert_eq!(
        views[0],
        [
            "pm",
            "view",
            "--cwd",
            global.to_str().unwrap(),
            "alpha",
            "version"
        ]
    );
    let alpha = find("alpha").id.clone();
    assert_eq!(
        backend
            .details(&alpha, &cancel)
            .unwrap()
            .package
            .candidate_version
            .as_deref(),
        Some("1.5.0")
    );
    // Updating all updates only the outdated tool.
    let all = Operation::UpgradeAll {
        backend: "bun".into(),
    };
    backend.execute(&all, &cancel, &mut |_| {}).unwrap();
    assert_eq!(fixture.writes("bun"), [["add", "--global", "alpha@1.4.8"]]);
    // Cancelled while updating, it stops there.
    let stop = Cancellation::default();
    assert_eq!(
        backend.execute(&all, &stop, &mut |progress| {
            if matches!(progress, Progress::Package(_)) {
                stop.cancel();
            }
        }),
        Err(EngineError::Cancelled)
    );
    assert_eq!(fixture.writes("bun").len(), 1);
    for name in ["beta", "odd", "forked"] {
        let id = find(name).id.clone();
        backend
            .execute(&Operation::Upgrade(id), &cancel, &mut |_| {})
            .unwrap();
    }
    assert_eq!(fixture.writes("bun").len(), 1);
    backend.set_release_age(48);
    backend
        .execute(&Operation::Upgrade(alpha), &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(
        fixture.writes("bun")[1],
        [
            "add",
            "--global",
            "alpha@1.4.8",
            "--minimum-release-age=172800"
        ]
    );
    let mut offline = DevTool::bun(DevFixture {
        outdated: None,
        ..fixture.clone()
    });
    assert_eq!(offline.detect(&cancel), Ok(Availability::Available));
    assert!(offline
        .installed(&cancel)
        .unwrap()
        .iter()
        .all(|p| p.update == UpdateAvailability::Current));
    let mut incomplete = DevTool::bun(DevFixture {
        bun_lookup_truncated: true,
        ..fixture.clone()
    });
    assert_eq!(incomplete.detect(&cancel), Ok(Availability::Available));
    let unchanged = incomplete
        .installed(&cancel)
        .expect("keep the installed tools when a lookup is truncated");
    assert_eq!(unchanged.len(), installed.len());
    assert!(unchanged
        .iter()
        .all(|p| p.update == UpdateAvailability::Current));
    let mut cancelled = DevTool::bun(DevFixture {
        cancel_on: Some("pm".into()),
        ..fixture.clone()
    });
    assert_eq!(cancelled.detect(&cancel), Ok(Availability::Available));
    assert_eq!(cancelled.installed(&cancel), Err(EngineError::Cancelled));
    let unrecognizable = DevFixture {
        bun_preview: Some("installed alpha@unknown\n".into()),
        calls: Default::default(),
        ..fixture.clone()
    };
    let mut backend = DevTool::bun(unrecognizable.clone());
    backend.detect(&cancel).unwrap();
    assert!(backend.execute(&all, &cancel, &mut |_| {}).is_err());
    assert!(unrecognizable.writes("bun").is_empty());
    // The registry has a newer release, but Bun would install the version
    // that is there already (the newer one is too young): nothing to do.
    let held = DevFixture {
        bun_preview: Some("installed alpha@1.0.0\n".into()),
        calls: Default::default(),
        ..fixture.clone()
    };
    let mut backend = DevTool::bun(held.clone());
    backend.detect(&cancel).unwrap();
    backend.execute(&all, &cancel, &mut |_| {}).unwrap();
    assert!(held.writes("bun").is_empty());
    let renamed = DevFixture {
        calls: Default::default(),
        ..fixture
    };
    let mut backend = DevTool::bun(renamed.clone());
    backend.detect(&cancel).unwrap();
    backend
        .execute(&all, &cancel, &mut |progress| {
            if matches!(progress, Progress::Package(_)) {
                std::fs::write(
                    global.join("node_modules/alpha/package.json"),
                    r#"{"name":"different","version":"1.0.0"}"#,
                )
                .unwrap();
            }
        })
        .unwrap();
    assert!(renamed.writes("bun").is_empty());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn bun_without_global_tree_lists_nothing() {
    let base = std::env::temp_dir().join(format!("pkgdeck-bun-empty-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let fixture = DevFixture {
        home: Some(base.to_str().unwrap().into()),
        version: "1.3.0\n".into(),
        ..DevFixture::default()
    };
    let mut backend = DevTool::bun(fixture);
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    assert!(backend.installed(&cancel).unwrap().is_empty());
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn dev_backends_reject_malformed_metadata() {
    let cancel = Cancellation::default();
    for list in [
        "garbage without colon\n",
        "lonely:\n",
        "foo bar:\n",
        "bad name v1.0 (registry):\n",
        "tool v1.0 not-a-source:\n",
        "tool v1.0 (missing-close:\n",
        "tool v1.0 missing-open):\n",
        "tool v:\n",
        "tool v1.0\t0 (registry):\n",
    ] {
        let mut backend = DevTool::cargo(DevFixture {
            home: Some("/home/test".into()),
            version: "cargo 1.98.1\n".into(),
            list: list.into(),
            ..DevFixture::default()
        });
        assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
        assert!(backend.installed(&cancel).is_err());
    }
    let mut npm = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        list_failed_stdout: Some(r#"{"error": {"code": "E500"}}"#.into()),
        ..DevFixture::default()
    });
    assert_eq!(npm.detect(&cancel), Ok(Availability::Available));
    assert!(npm.installed(&cancel).is_err());
    for (stdout, expected) in [
        (
            r#"{"error": {"code": "ELSPROBLEMS", "summary": "missing: left-pad@1.3.0, required by root"}}"#,
            "ls failed: missing: left-pad@1.3.0, required by root",
        ),
        (
            r#"{"problems": ["missing: a@1, required by root", "invalid: b@2"]}"#,
            "ls failed: missing: a@1, required by root; invalid: b@2",
        ),
        (
            r#"{"error": {"code": "EACCES"}}"#,
            "ls failed: npm error EACCES",
        ),
        (r#"{"error": {}}"#, "npm reported an error"),
    ] {
        let mut failing = DevTool::npm(DevFixture {
            version: "12.0.2\n".into(),
            root: Some("/home/test/lib/node_modules".into()),
            list_failed_stdout: Some(stdout.into()),
            ..DevFixture::default()
        });
        assert_eq!(failing.detect(&cancel), Ok(Availability::Available));
        let error = failing.installed(&cancel).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
    let limit = "é".repeat(240);
    for (summary, suffix) in [(limit.clone(), ""), (format!("{limit}é"), "…")] {
        let mut backend = DevTool::npm(DevFixture {
            version: "12.0.2\n".into(),
            root: Some("/home/test/lib/node_modules".into()),
            list_failed_stdout: Some(
                serde_json::json!({"error": {"summary": summary}}).to_string(),
            ),
            ..DevFixture::default()
        });
        assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
        let error = backend.installed(&cancel).unwrap_err().to_string();
        assert!(
            error.ends_with(&format!("ls failed: {limit}{suffix}")),
            "{error}"
        );
    }
    let mut empty = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: r#"{"name": "lib"}"#.into(),
        outdated: Some(r#"{}"#.into()),
        ..DevFixture::default()
    });
    assert_eq!(empty.detect(&cancel), Ok(Availability::Available));
    assert!(empty.installed(&cancel).unwrap().is_empty());
    let mut stale = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(stale.detect(&cancel), Ok(Availability::Available));
    let installed = stale.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    assert!(installed
        .iter()
        .all(|p| p.update == UpdateAvailability::Current));
}

#[test]
fn dev_writes_reject_foreign_architectures_and_bad_names_before_launch() {
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "cargo 1.98.1\n".into(),
        ..DevFixture::default()
    };
    let cancel = Cancellation::default();
    let mut backend = DevTool::cargo(fixture.clone());
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let home = "/home/test/.cargo";
    let longest = "a".repeat(214);
    let valid = dev_id("cargo", &longest, home);
    let foreign = PackageId {
        architecture: "foreign-architecture".into(),
        ..valid.clone()
    };
    let too_long = dev_id("cargo", &format!("{longest}a"), home);
    for rejected in [foreign, too_long, dev_id("cargo", "", home)] {
        assert!(matches!(
            backend.execute(&Operation::Install(rejected), &cancel, &mut |_| {}),
            Err(EngineError::InvalidResponse { .. })
        ));
    }
    assert!(fixture.writes("cargo").is_empty());
    backend
        .execute(&Operation::Install(valid), &cancel, &mut |_| {})
        .expect("install the longest supported crate name in the fixture");
    assert_eq!(fixture.writes("cargo"), [["install", longest.as_str()]]);

    let root = "/home/test/lib/node_modules";
    let registry = DevFixture {
        root: Some(root.into()),
        ..DevFixture::default()
    };
    let mut npm = DevTool::npm(registry.clone());
    assert_eq!(npm.detect(&cancel), Ok(Availability::Available));
    // Both parts are short enough on their own. The limit applies to the
    // whole scoped name, including the marker and separator.
    let scoped = format!("@{}/{}", "s".repeat(106), "p".repeat(106));
    let oversized = dev_id("npm", &format!("{scoped}p"), root);
    assert!(matches!(
        npm.execute(&Operation::Install(oversized), &cancel, &mut |_| {}),
        Err(EngineError::InvalidResponse { .. })
    ));
    assert!(registry.writes("npm").is_empty());
    let supported = dev_id("npm", &scoped, root);
    npm.execute(&Operation::Install(supported), &cancel, &mut |_| {})
        .expect("install the longest supported scoped name in the fixture");
    assert_eq!(
        registry.writes("npm"),
        [["install", "--global", scoped.as_str()]]
    );
}

#[test]
fn dev_transport_reports_unavailable_and_errors() {
    let cancel = Cancellation::default();
    let mut missing = DevTool::cargo(DevFixture {
        home: Some("/home/test".into()),
        fail: Some(ExecutionError::Disabled("cargo not found".into())),
        ..DevFixture::default()
    });
    assert_eq!(
        missing.detect(&cancel),
        Ok(Availability::Unavailable("cargo not found".into()))
    );
    let mut broken = DevTool::npm(DevFixture {
        root: Some("/home/test/lib/node_modules".into()),
        fail: Some(ExecutionError::TimedOut),
        ..DevFixture::default()
    });
    assert_eq!(broken.detect(&cancel), Err(ExecutionError::TimedOut.into()));
    assert!(broken.installed(&cancel).is_err());
    // Fixtures without overrides deny the manager and hide HOME.
    let mut denied = DevTool::npm(Raw(output("")));
    assert_eq!(
        denied.detect(&cancel),
        Ok(Availability::Unavailable("npm not found".into()))
    );
    let mut homeless = DevTool::cargo(Raw(output("")));
    assert_eq!(
        homeless.detect(&cancel),
        Ok(Availability::Unavailable("cargo home not found".into()))
    );
    // Operations without a detected home fail closed.
    let mut cold = DevTool::cargo(DevFixture {
        home: Some("/home/test".into()),
        ..DevFixture::default()
    });
    assert!(cold.installed(&cancel).is_err());
    assert!(cold.search("tool", &cancel).is_err());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let mut backend = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: NPM_LIST.into(),
        outdated: Some(NPM_OUTDATED.into()),
        ..DevFixture::default()
    });
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    assert_eq!(
        backend.installed(&cancelled),
        Err(ExecutionError::Cancelled.into())
    );
}

#[test]
fn dev_managers_reject_relative_roots_and_failed_writes() {
    let cancel = Cancellation::default();
    let mut relative = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("relative/node_modules".into()),
        ..DevFixture::default()
    });
    assert!(relative.detect(&cancel).is_err());
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "cargo 1.98.1\n".into(),
        list: CARGO_LIST.into(),
        registry: Some("ripgrep = \"15.2.0\"\n".into()),
        fail_writes: true,
        ..DevFixture::default()
    };
    let mut backend = DevTool::cargo(fixture);
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    assert_eq!(backend.installed(&cancel).unwrap().len(), 3);
    assert!(backend
        .execute(
            &Operation::UpgradeAll {
                backend: "cargo".into()
            },
            &cancel,
            &mut |_| {},
        )
        .is_err());
}

#[test]
fn dev_managers_reject_unparseable_registries() {
    let cancel = Cancellation::default();
    for (make, list) in [
        ("npm", "not json".to_string()),
        ("pnpm", "not json".to_string()),
    ] {
        let mut backend = match make {
            "npm" => DevTool::npm(DevFixture {
                version: "12.0.2\n".into(),
                root: Some("/home/test/lib/node_modules".into()),
                list,
                outdated: Some(r#"{}"#.into()),
                ..DevFixture::default()
            }),
            _ => DevTool::pnpm(DevFixture {
                version: "10.0.0\n".into(),
                root: Some("/home/test/.local/share/pnpm/global/9".into()),
                list,
                outdated: Some(r#"{}"#.into()),
                ..DevFixture::default()
            }),
        };
        assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
        assert!(backend.installed(&cancel).is_err());
    }
    let mut poisoned = DevTool::npm(DevFixture {
        version: "12.0.2\n".into(),
        root: Some("/home/test/lib/node_modules".into()),
        list: r#"{"dependencies": {"--evil": {"version": "1.0.0"}}}"#.into(),
        outdated: Some(r#"{}"#.into()),
        ..DevFixture::default()
    });
    assert_eq!(poisoned.detect(&cancel), Ok(Availability::Available));
    assert!(poisoned.installed(&cancel).is_err());
    let mut pnpm_poisoned = DevTool::pnpm(DevFixture {
        version: "10.0.0\n".into(),
        root: Some("/home/test/.local/share/pnpm/global/9".into()),
        list: r#"[{"path": "/home/test/.local/share/pnpm/global/9", "dependencies": {"../evil": {"from": "x", "version": "1.0.0"}}}]"#.into(),
        outdated: Some(r#"{}"#.into()),
        ..DevFixture::default()
    });
    assert_eq!(pnpm_poisoned.detect(&cancel), Ok(Availability::Available));
    assert!(pnpm_poisoned.installed(&cancel).is_err());
}

#[test]
fn bun_skips_unreadable_manifests() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("pkgdeck-bun-skip-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let modules = base.join(".bun/install/global/node_modules");
    std::fs::create_dir_all(modules.join("emptyver")).unwrap();
    std::fs::write(
        modules.join("emptyver/package.json"),
        r#"{"name": "emptyver", "version": ""}"#,
    )
    .unwrap();
    let fixture = DevFixture {
        home: Some(base.to_str().unwrap().into()),
        version: "1.3.0\n".into(),
        ..DevFixture::default()
    };
    let mut backend = DevTool::bun(fixture);
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    // Without a global manifest nothing was installed with Bun.
    assert!(backend.installed(&cancel).unwrap().is_empty());
    let manifest = base.join(".bun/install/global/package.json");
    std::fs::write(&manifest, r#"{"dependencies": {"emptyver": "*"}}"#).unwrap();
    assert!(backend.installed(&cancel).unwrap().is_empty());
    std::fs::write(&manifest, "not json").unwrap();
    assert!(backend.installed(&cancel).is_err());
    std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert!(backend.installed(&cancel).is_err());
    std::fs::set_permissions(&manifest, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_dir_all(&base).unwrap();
}

const PIP_LIST: &str = r#"[{"name": "cowsay", "version": "6.0"}, {"name": "requests", "version": "2.32.0"}, {"name": "pip", "version": "25.1.1"}, {"name": "setuptools", "version": "80.0.0"}]"#;
const PIP_OUTDATED: &str = r#"[{"name": "cowsay", "version": "6.0", "latest_version": "6.1"}]"#;
const PIPX_LIST: &str = r#"{"venvs": {"cowsay": {"metadata": {"main_package": {"package": "cowsay", "package_version": "6.0"}}}}}"#;
const PIPX_OUTDATED: &str = r#"{"command": ["list"], "data": {"packages": [{"environment": "cowsay", "package": "cowsay", "version": "6.0", "latest_version": "6.1"}]}, "errors": [], "exit_code": 0}"#;
const UV_LIST: &str = "cowsay v6.0\n- cowsay\nrequests v2.32.0\n- requests\n";
const UV_OUTDATED: &str = "cowsay v6.0 [latest: 6.1]\n- cowsay\n";
// `mise ls --global --json` and `mise outdated --json` from mise 2026.9.
const MISE_LIST: &str = r#"{
  "yq": [{"version": "4.40.5", "requested_version": "4", "installed": true, "active": true,
    "install_path": "/home/test/.local/share/mise/installs/yq/4.40.5",
    "source": {"type": "mise.toml", "path": "/home/test/.config/mise/config.toml"}}],
  "go": [{"version": "1.24.12", "requested_version": "1.24", "installed": true, "active": false},
         {"version": "1.24.13", "requested_version": "1.24", "installed": true, "active": true}],
  "node": [{"version": "22.1.0", "requested_version": "22", "installed": false, "active": false}],
  "ubi:owner/tool[exe=tool]": [{"version": "1.0.0", "installed": true, "active": true}]
}"#;
const MISE_OUTDATED: &str = r#"{"yq": {"name": "yq", "requested": "4", "current": "4.40.5", "bump": null,
  "latest": "4.53.6", "source": {"type": "mise.toml", "path": "/home/test/.config/mise/config.toml"}}}"#;
const MISE_REGISTRY: &str = r#"[
  {"short": "yq", "backends": ["aqua:mikefarah/yq"], "description": "YAML processor"},
  {"short": "jq", "backends": ["aqua:jqlang/jq"], "description": "Command-line JSON processor", "aliases": []},
  {"short": "jaq", "backends": ["aqua:01mf02/jaq"], "description": "A jq clone"},
  {"short": "1password", "backends": ["aqua:1password/cli"], "description": "Password manager", "aliases": ["op"]}
]"#;
const COMPOSER_LIST: &str = r#"{"installed": [{"name": "psr/log", "version": "1.0.0", "description": "Common interface for logging libraries", "homepage": "https://example.invalid"}]}"#;
const COMPOSER_OUTDATED: &str = r#"{"installed": [{"name": "psr/log", "version": "1.0.0", "description": "Common interface for logging libraries", "latest": "3.0.2"}]}"#;

#[test]
fn pip_lifecycle() {
    let fixture = DevFixture {
        venv: Some("/home/test/venv".into()),
        version: "pip 25.1.1\n".into(),
        pip_list: PIP_LIST.into(),
        pip_outdated: Some(PIP_OUTDATED.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::pip(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    let outdated = installed.iter().find(|p| p.id.name == "cowsay").unwrap();
    assert_eq!(outdated.update, UpdateAvailability::Available);
    assert_eq!(outdated.candidate_version.as_deref(), Some("6.1"));
    let current = installed.iter().find(|p| p.id.name == "requests").unwrap();
    assert_eq!(current.update, UpdateAvailability::Current);
    assert_eq!(
        outdated.id.scope,
        Scope::Environment {
            path: "/home/test/venv".into()
        }
    );
    assert_eq!(backend.search("cowsay", &cancel).unwrap().len(), 1);
    let candidates = backend.search("new-tool", &cancel).unwrap();
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].installed_version.is_none());
    assert!(backend.search("--evil", &cancel).unwrap().is_empty());
    let id = outdated.id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    assert_eq!(
        backend.details(&dev_id("pip", "missing", "/home/test/venv"), &cancel),
        Err(EngineError::NotFound)
    );
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("pip", "new-tool", "/home/test/venv")),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "pip".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(!progress.is_empty());
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "pip".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Install(dev_id("pip", "../evil", "/home/test/venv")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    let writes = fixture.writes("pip");
    assert!(writes.contains(&vec!["install".into(), "new-tool".into()]));
    assert!(writes.contains(&vec!["install".into(), "--upgrade".into(), "cowsay".into()]));
    assert!(writes.contains(&vec!["uninstall".into(), "-y".into(), "cowsay".into()]));
}

#[test]
fn pip_requires_an_explicit_virtual_environment() {
    let cancel = Cancellation::default();
    let mut missing = DevTool::pip(DevFixture {
        version: "pip 25.1.1\n".into(),
        pip_list: PIP_LIST.into(),
        ..DevFixture::default()
    });
    assert_eq!(
        missing.detect(&cancel),
        Ok(Availability::Unavailable(
            "pip requires an explicitly selected virtual environment".into()
        ))
    );
    let mut relative = DevTool::pip(DevFixture {
        venv: Some("relative/venv".into()),
        version: "pip 25.1.1\n".into(),
        pip_list: PIP_LIST.into(),
        ..DevFixture::default()
    });
    assert!(relative.detect(&cancel).is_err());
    // Operations without a detected home fail closed.
    let mut cold = DevTool::pip(DevFixture {
        venv: Some("/home/test/venv".into()),
        ..DevFixture::default()
    });
    assert!(cold.installed(&cancel).is_err());
    assert!(cold.search("tool", &cancel).is_err());
}

#[test]
fn pipx_without_list_outdated_still_reports_updates() {
    let runpip: Vec<String> = ["runpip", "cowsay", "list", "--outdated", "--format=json"]
        .map(String::from)
        .into();
    let read = |pip_outdated: Option<&str>| {
        let fixture = DevFixture {
            home: Some("/home/test".into()),
            version: "1.8.0\n".into(),
            list: PIPX_LIST.into(),
            pip_outdated: pip_outdated.map(Into::into),
            ..DevFixture::default()
        };
        let mut backend = DevTool::pipx(fixture.clone());
        let cancel = Cancellation::default();
        backend.detect(&cancel).unwrap();
        let installed = backend.installed(&cancel).unwrap();
        assert_eq!(installed.len(), 1);
        (installed.into_iter().next().unwrap(), fixture.calls())
    };
    // pip names the project however it's spelled, and lists dependencies too.
    let (tool, calls) = read(Some(
        r#"[{"name": "wcwidth", "version": "1", "latest_version": "2"},
            {"name": "CowSay", "version": "6.0", "latest_version": "6.1"}]"#,
    ));
    assert_eq!(tool.update, UpdateAvailability::Available);
    assert_eq!(tool.candidate_version.as_deref(), Some("6.1"));
    assert!(
        calls.iter().any(|(_, args, _)| *args == runpip),
        "{calls:?}"
    );
    // Only a dependency is behind: pipx wouldn't update this tool for it.
    let (tool, _) = read(Some(
        r#"[{"name": "wcwidth", "version": "1", "latest_version": "2"}]"#,
    ));
    assert_eq!(tool.update, UpdateAvailability::Current);
    // No answer at all still lists what's installed.
    for answer in [None, Some("not json")] {
        let (tool, _) = read(answer);
        assert_eq!(tool.update, UpdateAvailability::Current);
        assert_eq!(tool.installed_version.as_deref(), Some("6.0"));
    }
    // A pipx that can answer for everything at once isn't asked per tool.
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "1.18.13\n".into(),
        list: PIPX_LIST.into(),
        outdated: Some(PIPX_OUTDATED.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::pipx(fixture.clone());
    let cancel = Cancellation::default();
    backend.detect(&cancel).unwrap();
    backend.installed(&cancel).unwrap();
    assert!(fixture.calls().iter().all(|(_, args, _)| *args != runpip));
}

#[test]
fn pipx_lifecycle() {
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "1.17.2\n".into(),
        list: PIPX_LIST.into(),
        outdated: Some(PIPX_OUTDATED.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::pipx(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id.name, "cowsay");
    assert_eq!(installed[0].update, UpdateAvailability::Available);
    assert_eq!(installed[0].candidate_version.as_deref(), Some("6.1"));
    assert_eq!(
        installed[0].id.scope,
        Scope::Environment {
            path: "/home/test/.local/share/pipx".into()
        }
    );
    let id = installed[0].id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("pipx", "new-tool", "/home/test/.local/share/pipx")),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "pipx".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "pipx".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Install(dev_id(
                "pipx",
                "https://example.invalid/tool.tar.gz",
                "/home/test/.local/share/pipx"
            )),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    let writes = fixture.writes("pipx");
    assert!(writes.contains(&vec!["install".into(), "new-tool".into()]));
    assert!(writes.contains(&vec!["upgrade".into(), "cowsay".into()]));
    assert!(writes.contains(&vec!["uninstall".into(), "cowsay".into()]));
    assert!(writes.contains(&vec!["upgrade-all".into()]));
}

#[test]
fn mise_lists_and_changes_only_global_tools() {
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "2026.9.15 linux-arm64 (2026-09-27)\n".into(),
        list: MISE_LIST.into(),
        outdated: Some(MISE_OUTDATED.into()),
        registry: Some(MISE_REGISTRY.into()),
        ..DevFixture::default()
    };
    let home = "/home/test/.local/share/mise";
    let mut backend = DevTool::mise(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    // Not-installed requests and tools with backend options are left out.
    let names: Vec<_> = installed.iter().map(|p| p.id.name.as_str()).collect();
    assert_eq!(names, ["go", "yq"]);
    let go = &installed[0];
    assert_eq!(go.installed_version.as_deref(), Some("1.24.13"));
    assert_eq!(go.update, UpdateAvailability::Current);
    let yq = &installed[1];
    assert_eq!(yq.id.scope, Scope::Environment { path: home.into() });
    assert_eq!(yq.candidate_version.as_deref(), Some("4.53.6"));
    assert_eq!(yq.update, UpdateAvailability::Available);
    assert_eq!(yq.summary, "Global mise tool, version 4");
    // Search covers installed tools and mise's registry, including aliases.
    let found = backend.search("jq", &cancel).unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|p| (p.id.name.as_str(), p.installed_version.is_some()))
        .collect();
    assert_eq!(found, [("jq", false), ("jaq", false)]);
    assert!(backend
        .search("jq", &cancel)
        .unwrap()
        .iter()
        .all(|p| p.candidate_version.as_deref() == Some("latest")));
    assert_eq!(
        backend.search("op", &cancel).unwrap()[0].id.name,
        "1password"
    );
    // Searches skip mise's network-bound update check.
    let before = fixture.calls().len();
    backend.search("go", &cancel).unwrap();
    assert!(fixture.calls()[before..]
        .iter()
        .all(|(_, args, _)| args.first().map(String::as_str) != Some("outdated")));
    // A registry match that is not installed still opens its details,
    // without the update check.
    let jq = backend.search("jq", &cancel).unwrap().remove(0);
    let before = fixture.calls().len();
    let details = backend.details(&jq.id, &cancel).unwrap();
    assert_eq!(details.package.id.name, "jq");
    assert_eq!(details.description, "Command-line JSON processor");
    assert!(fixture.calls()[before..]
        .iter()
        .all(|(_, args, _)| args.first().map(String::as_str) != Some("outdated")));
    // An installed tool's details keep its update state.
    assert_eq!(
        backend
            .details(&yq.id, &cancel)
            .unwrap()
            .package
            .candidate_version
            .as_deref(),
        Some("4.53.6")
    );
    assert!(backend
        .search("yq", &cancel)
        .unwrap()
        .iter()
        .all(|p| p.installed_version.is_some()));
    // An installed tool found only through the registry (its description
    // here) is shown as installed, not offered again.
    let yaml: Vec<_> = backend
        .search("yaml", &cancel)
        .unwrap()
        .into_iter()
        .filter(|p| p.installed_version.is_some() || p.candidate_version.is_some())
        .collect();
    assert_eq!(yaml.len(), 1);
    assert_eq!(yaml[0].installed_version.as_deref(), Some("4.40.5"));
    // Backend-qualified tools are not registry entries but stay installable
    // by exact name; the offer has no version, so it is not a listed match.
    let exact = backend.search("cargo:ripgrep", &cancel).unwrap();
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0].id.name, "cargo:ripgrep");
    assert!(exact[0].candidate_version.is_none());
    let cancel = Cancellation::default();
    let before = fixture.calls().len();
    for operation in [
        Operation::Install(dev_id("mise", "jq", home)),
        Operation::Upgrade(yq.id.clone()),
        Operation::Remove(yq.id.clone()),
        Operation::UpgradeAll {
            backend: "mise".into(),
        },
    ] {
        backend.execute(&operation, &cancel, &mut |_| {}).unwrap();
    }
    // `mise upgrade` finds outdated tools itself; upgrade-all skips the check.
    assert!(fixture.calls()[before..]
        .iter()
        .all(|(_, args, _)| args.first().map(String::as_str) != Some("outdated")));
    assert_eq!(
        fixture.writes("mise"),
        vec![
            vec!["use".to_string(), "--global".into(), "jq".into()],
            vec!["upgrade".into(), "yq".into()],
            vec!["unuse".into(), "--global".into(), "yq".into()],
            vec!["prune".into(), "--yes".into(), "yq".into()],
            vec!["upgrade".into(), "go".into(), "yq".into()],
        ]
    );
    // Versions, paths, options and foreign scopes never reach mise.
    let longest = "a".repeat(214);
    let too_long = format!("{longest}a");
    let writes_before = fixture.writes("mise").len();
    for name in [
        "",
        "jq@1.7",
        "--global",
        "../jq",
        "npm:@scope/pkg@1",
        "@scope",
        "npm!extra:tool",
        "ubi:o/r[exe=x]",
        "Go Tool",
        &too_long,
    ] {
        assert!(
            backend
                .execute(
                    &Operation::Install(dev_id("mise", name, home)),
                    &cancel,
                    &mut |_| {}
                )
                .is_err(),
            "{name}"
        );
    }
    assert_eq!(fixture.writes("mise").len(), writes_before);
    for name in [
        "node",
        "aqua:cli/cli",
        "npm:@anthropic-ai/claude-code",
        "cargo:ripgrep",
        "go:github.com/x/y",
        "backend-2:owner/tool",
        &longest,
    ] {
        assert!(
            backend
                .execute(
                    &Operation::Install(dev_id("mise", name, home)),
                    &cancel,
                    &mut |_| {}
                )
                .is_ok(),
            "{name}"
        );
    }
    assert_eq!(
        fixture
            .writes("mise")
            .last()
            .expect("install the longest name"),
        &["use", "--global", longest.as_str()]
    );
    assert!(backend
        .execute(
            &Operation::Install(dev_id("mise", "jq", "/elsewhere")),
            &cancel,
            &mut |_| {}
        )
        .is_err());
}

#[test]
fn mise_reports_the_running_version_and_keeps_exact_registry_matches() {
    let cancel = Cancellation::default();
    // `go = ["1.22.12", "1.25.1"]`: both are active, and the first one runs.
    let list = r#"{"go": [
      {"version": "1.22.12", "requested_version": "1.22.12", "installed": true, "active": true},
      {"version": "1.25.1", "requested_version": "1.25.1", "installed": true, "active": true}
    ]}"#;
    // Sixty tools match "op"; the exact one comes last in registry order.
    let mut registry: Vec<String> = (0..60)
        .map(|n| format!(r#"{{"short": "tool{n}", "description": "op helper {n}"}}"#))
        .collect();
    registry.push(r#"{"short": "op", "description": "1Password CLI"}"#.into());
    let mut backend = DevTool::mise(DevFixture {
        home: Some("/home/test".into()),
        version: "2026.9.15\n".into(),
        list: list.into(),
        registry: Some(format!("[{}]", registry.join(","))),
        ..DevFixture::default()
    });
    backend.detect(&cancel).unwrap();
    let go = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(go.installed_version.as_deref(), Some("1.22.12"));
    let found = backend.search("op", &cancel).unwrap();
    let op = found.iter().find(|p| p.id.name == "op").unwrap();
    assert_eq!(op.candidate_version.as_deref(), Some("latest"));
    assert_eq!(
        backend.details(&op.id, &cancel).unwrap().description,
        "1Password CLI"
    );
}

#[test]
fn cancelled_mise_update_checks_are_not_reported_as_current() {
    let cancel = Cancellation::default();
    let mut backend = DevTool::mise(DevFixture {
        home: Some("/home/test".into()),
        version: "2026.9.15\n".into(),
        list: MISE_LIST.into(),
        outdated: Some(MISE_OUTDATED.into()),
        cancel_on: Some("outdated".into()),
        ..DevFixture::default()
    });
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    assert_eq!(backend.installed(&cancel), Err(EngineError::Cancelled));
}

#[test]
fn mise_remove_stops_after_an_unuse_that_finished_past_a_cancel() {
    let cancel = Cancellation::default();
    let fixture = DevFixture {
        home: Some("/home/test".into()),
        version: "2026.9.15\n".into(),
        list: MISE_LIST.into(),
        deferred_write: Some("unuse".into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::mise(fixture.clone());
    backend.detect(&cancel).unwrap();
    let outcome = backend
        .execute(
            &Operation::Remove(dev_id("mise", "yq", "/home/test/.local/share/mise")),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(outcome.cancellation_deferred);
    assert_eq!(
        fixture.writes("mise"),
        vec![vec!["unuse".to_string(), "--global".into(), "yq".into()]]
    );
}

#[test]
fn mise_home_follows_its_data_directory() {
    let cancel = Cancellation::default();
    for (env, expected) in [
        (vec![("MISE_DATA_DIR", "/data/mise")], "/data/mise"),
        (vec![("XDG_DATA_HOME", "/xdg")], "/xdg/mise"),
    ] {
        let fixture = DevFixture {
            home: Some("/home/test".into()),
            version: "2026.9.15\n".into(),
            list: "{}".into(),
            extra_env: env.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
            ..DevFixture::default()
        };
        let mut backend = DevTool::mise(fixture);
        assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
        let offer = backend.search("anything-new", &cancel).unwrap();
        // Only the unlisted exact-name offer: no version, so never a match.
        assert!(offer.iter().all(|p| p.candidate_version.is_none()));
        assert!(backend
            .execute(
                &Operation::Install(dev_id("mise", "jq", expected)),
                &cancel,
                &mut |_| {}
            )
            .is_ok());
    }
    let relative = DevFixture {
        version: "2026.9.15\n".into(),
        extra_env: [("MISE_DATA_DIR".to_string(), "relative".to_string())].into(),
        ..DevFixture::default()
    };
    assert!(DevTool::mise(relative).detect(&cancel).is_err());
    let homeless = DevFixture {
        version: "2026.9.15\n".into(),
        ..DevFixture::default()
    };
    assert!(matches!(
        DevTool::mise(homeless).detect(&cancel),
        Ok(Availability::Unavailable(_))
    ));
}

#[test]
fn uv_lifecycle() {
    let fixture = DevFixture {
        version: "uv 0.12.11\n".into(),
        root: Some("/home/test/.local/share/uv/tools".into()),
        list: UV_LIST.into(),
        outdated: Some(UV_OUTDATED.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::uv(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    let outdated = installed.iter().find(|p| p.id.name == "cowsay").unwrap();
    assert_eq!(outdated.update, UpdateAvailability::Available);
    assert_eq!(outdated.candidate_version.as_deref(), Some("6.1"));
    let id = outdated.id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("uv", "new-tool", "/home/test/.local/share/uv/tools")),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "uv".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "uv".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    let writes = fixture.writes("uv");
    assert!(writes.contains(&vec!["tool".into(), "install".into(), "new-tool".into()]));
    // uv keeps exact pins, so upgrades reinstall at @latest like pnpm/Bun.
    assert_eq!(
        writes
            .iter()
            .filter(|args| {
                **args
                    == vec![
                        "tool".to_string(),
                        "install".to_string(),
                        "--force".to_string(),
                        "cowsay@latest".to_string(),
                    ]
            })
            .count(),
        2
    );
    assert!(writes.contains(&vec!["tool".into(), "uninstall".into(), "cowsay".into()]));
    assert!(!writes
        .iter()
        .any(|args| args.contains(&"upgrade".to_string())));
}

#[test]
fn uv_inventory_skips_executable_lines_and_never_checks_updates_for_an_empty_list() {
    let cancel = Cancellation::default();
    for (listing, expected_calls) in [
        (" \n", 0),
        ("No tools installed\n", 0),
        ("virtualenv v20.36.0\n- virtualenv\n-\n\n", 1),
    ] {
        let fixture = DevFixture {
            version: "uv 0.12.11\n".into(),
            root: Some("/home/test/.local/share/uv/tools".into()),
            list: listing.into(),
            outdated: Some("virtualenv v20.36.0 [latest: 20.36.1]\n- virtualenv\n".into()),
            ..DevFixture::default()
        };
        let mut backend = DevTool::uv(fixture.clone());
        assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
        let packages = backend.installed(&cancel).expect("read the uv inventory");
        assert_eq!(packages.len(), expected_calls);
        if let Some(package) = packages.first() {
            assert_eq!(package.id.name, "virtualenv");
            assert_eq!(package.candidate_version.as_deref(), Some("20.36.1"));
        }
        assert_eq!(
            fixture
                .calls()
                .iter()
                .filter(
                    |(manager, args, _)| manager == "uv" && args == &["tool", "list", "--outdated"]
                )
                .count(),
            expected_calls
        );
    }
}

#[test]
fn composer_lifecycle() {
    let fixture = DevFixture {
        version: "Composer version 2.10.3\n".into(),
        root: Some("/home/test/.config/composer".into()),
        list: COMPOSER_LIST.into(),
        outdated: Some(COMPOSER_OUTDATED.into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::composer(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id.name, "psr/log");
    assert_eq!(installed[0].update, UpdateAvailability::Available);
    assert_eq!(installed[0].candidate_version.as_deref(), Some("3.0.2"));
    assert_eq!(
        installed[0].summary,
        "Common interface for logging libraries"
    );
    let id = installed[0].id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    assert_eq!(
        backend.details(
            &dev_id("composer", "missing/package", "/home/test/.config/composer"),
            &cancel
        ),
        Err(EngineError::NotFound)
    );
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id(
                "composer",
                "monolog/monolog",
                "/home/test/.config/composer",
            )),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "composer".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "composer".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    // Bare names without a vendor are rejected before any manager runs.
    assert!(backend
        .execute(
            &Operation::Install(dev_id("composer", "monolog", "/home/test/.config/composer")),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    let writes = fixture.writes("composer");
    assert!(writes.contains(&vec![
        "global".into(),
        "require".into(),
        "--no-interaction".into(),
        "--no-progress".into(),
        "monolog/monolog".into()
    ]));
    assert!(writes.contains(&vec!["global".into(), "remove".into(), "psr/log".into()]));
    // Upgrade-all re-requires each package so pinned constraints still move.
    assert_eq!(
        writes
            .iter()
            .filter(|args| {
                **args
                    == vec![
                        "global".to_string(),
                        "require".to_string(),
                        "--no-interaction".to_string(),
                        "--no-progress".to_string(),
                        "psr/log".to_string(),
                    ]
            })
            .count(),
        2
    );
    assert!(!writes
        .iter()
        .any(|args| args.contains(&"update".to_string())));
}

#[test]
fn gem_lifecycle() {
    let base = std::env::temp_dir().join(format!("pkgdeck-gem-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("gem");
    std::fs::create_dir_all(home.join("specifications")).unwrap();
    // A retained older version beside the new one still reports one identity.
    for spec in [
        "cowsay-0.3.0.gemspec",
        "cowsay-0.2.0.gemspec",
        "rake-13.0.0.gemspec",
    ] {
        std::fs::write(home.join("specifications").join(spec), "# stub\n").unwrap();
    }
    let fixture = DevFixture {
        root: Some(home.to_str().unwrap().into()),
        version: "4.0.20\n".into(),
        outdated: Some("cowsay (0.3.0 < 0.4.0)\n".into()),
        ..DevFixture::default()
    };
    let mut backend = DevTool::gem(fixture.clone());
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    let outdated = installed.iter().find(|p| p.id.name == "cowsay").unwrap();
    assert_eq!(outdated.update, UpdateAvailability::Available);
    assert_eq!(outdated.candidate_version.as_deref(), Some("0.4.0"));
    let current = installed.iter().find(|p| p.id.name == "rake").unwrap();
    assert_eq!(current.update, UpdateAvailability::Current);
    assert_eq!(outdated.id.scope, Scope::Environment { path: home.clone() });
    let id = outdated.id.clone();
    assert_eq!(backend.details(&id, &cancel).unwrap().package.id, id);
    assert_eq!(
        backend.details(&dev_id("gem", "missing", home.to_str().unwrap()), &cancel),
        Err(EngineError::NotFound)
    );
    let mut progress = vec![];
    backend
        .execute(
            &Operation::Install(dev_id("gem", "new-tool", home.to_str().unwrap())),
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |p| {
            progress.push(p)
        })
        .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "gem".into(),
            },
            &cancel,
            &mut |p| progress.push(p),
        )
        .unwrap();
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "gem".into()
            },
            &cancel,
            &mut |p| progress.push(p)
        ),
        Err(EngineError::Unsupported { .. })
    ));
    assert!(backend
        .execute(
            &Operation::Install(dev_id("gem", "--evil", home.to_str().unwrap())),
            &cancel,
            &mut |p| progress.push(p)
        )
        .is_err());
    let writes = fixture.writes("gem");
    assert!(writes.contains(&vec![
        "install".into(),
        "--user-install".into(),
        "--no-document".into(),
        "new-tool".into()
    ]));
    assert!(writes.contains(&vec![
        "update".into(),
        "--user-install".into(),
        "--no-document".into(),
        "cowsay".into()
    ]));
    assert!(writes.contains(&vec![
        "uninstall".into(),
        "--user-install".into(),
        "-x".into(),
        "-a".into(),
        "cowsay".into()
    ]));
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn python_php_and_ruby_name_policies_reject_options_paths_and_urls() {
    for (make, valid, invalid) in [
        ("pip", "cowsay", "--evil"),
        ("pipx", "cowsay", "https://example.invalid/tool.tar.gz"),
        ("uv", "cowsay", "../evil"),
        ("gem", "cowsay", "--evil"),
    ] {
        let mut backend = match make {
            "pip" => DevTool::pip(DevFixture {
                venv: Some("/home/test/venv".into()),
                version: "pip\n".into(),
                pip_list: "[]".into(),
                ..DevFixture::default()
            }),
            "pipx" => DevTool::pipx(DevFixture {
                home: Some("/home/test".into()),
                version: "1.0\n".into(),
                list: r#"{"venvs": {}}"#.into(),
                ..DevFixture::default()
            }),
            "uv" => DevTool::uv(DevFixture {
                version: "uv\n".into(),
                root: Some("/home/test/tools".into()),
                list: "".into(),
                ..DevFixture::default()
            }),
            _ => DevTool::gem(DevFixture {
                version: "gem\n".into(),
                root: Some("/home/test/gem".into()),
                ..DevFixture::default()
            }),
        };
        assert_eq!(backend.id(), make);
        assert_eq!(
            backend.detect(&Cancellation::default()),
            Ok(Availability::Available)
        );
        // Invalid names never become synthetic candidates.
        assert!(backend
            .search(invalid, &Cancellation::default())
            .unwrap()
            .is_empty());
        assert_eq!(
            backend
                .search(valid, &Cancellation::default())
                .unwrap()
                .len(),
            1
        );
    }
    // Composer requires vendor/package.
    let mut composer = DevTool::composer(DevFixture {
        root: Some("/home/test/composer".into()),
        list: COMPOSER_LIST.into(),
        ..DevFixture::default()
    });
    assert_eq!(
        composer.detect(&Cancellation::default()),
        Ok(Availability::Available)
    );
    assert!(composer
        .search("monolog", &Cancellation::default())
        .unwrap()
        .is_empty());
    assert_eq!(
        composer
            .search("monolog/monolog", &Cancellation::default())
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn python_php_and_ruby_malformed_metadata_is_never_treated_as_an_empty_success() {
    let cancel = Cancellation::default();
    // pip: invalid JSON and invalid entries.
    for (list, outdated) in [
        ("not json".to_string(), Some(PIP_OUTDATED.into())),
        (
            r#"[{"name": "--evil", "version": "1.0"}]"#.to_string(),
            Some(PIP_OUTDATED.into()),
        ),
        (r#"[{"name": "ok", "version": ""}]"#.to_string(), None),
    ] {
        let mut backend = DevTool::pip(DevFixture {
            venv: Some("/home/test/venv".into()),
            version: "pip 25.1.1\n".into(),
            pip_list: list,
            pip_outdated: outdated,
            ..DevFixture::default()
        });
        assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
        // Empty versions fail validation; other cases either list or error.
        let _ = backend.installed(&cancel);
    }
    let mut bad_pip = DevTool::pip(DevFixture {
        venv: Some("/home/test/venv".into()),
        version: "pip 25.1.1\n".into(),
        pip_list: "not json".into(),
        pip_outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(bad_pip.detect(&cancel), Ok(Availability::Available));
    assert!(bad_pip.installed(&cancel).is_err());
    // pipx: invalid JSON.
    let mut bad_pipx = DevTool::pipx(DevFixture {
        home: Some("/home/test".into()),
        version: "1.0\n".into(),
        list: "not json".into(),
        ..DevFixture::default()
    });
    assert_eq!(bad_pipx.detect(&cancel), Ok(Availability::Available));
    assert!(bad_pipx.installed(&cancel).is_err());
    // uv: relative tool dir and unreadable output.
    let mut relative_uv = DevTool::uv(DevFixture {
        version: "uv\n".into(),
        root: Some("relative/tools".into()),
        ..DevFixture::default()
    });
    assert!(relative_uv.detect(&cancel).is_err());
    // composer: invalid JSON and relative home.
    let mut bad_composer = DevTool::composer(DevFixture {
        version: "Composer\n".into(),
        root: Some("/home/test/composer".into()),
        list: "not json".into(),
        ..DevFixture::default()
    });
    assert_eq!(bad_composer.detect(&cancel), Ok(Availability::Available));
    assert!(bad_composer.installed(&cancel).is_err());
    let mut relative_composer = DevTool::composer(DevFixture {
        version: "Composer\n".into(),
        root: Some("relative/composer".into()),
        ..DevFixture::default()
    });
    assert!(relative_composer.detect(&cancel).is_err());
    // gem: invalid specification names are skipped, outdated failures stay current.
    let base = std::env::temp_dir().join(format!("pkgdeck-gem-malformed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("specifications")).unwrap();
    std::fs::write(
        base.join("specifications").join("nodash.gemspec"),
        "# stub\n",
    )
    .unwrap();
    std::fs::write(
        base.join("specifications").join("ok-1.0.gemspec"),
        "# stub\n",
    )
    .unwrap();
    let mut gem = DevTool::gem(DevFixture {
        root: Some(base.to_str().unwrap().into()),
        version: "4.0.20\n".into(),
        outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(gem.detect(&cancel), Ok(Availability::Available));
    let installed = gem.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id.name, "ok");
    assert_eq!(installed[0].update, UpdateAvailability::Current);
    std::fs::remove_dir_all(&base).unwrap();
    // gem: option-like specification names fail closed, never list as empty.
    let evil_base = std::env::temp_dir().join(format!("pkgdeck-gem-evil-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&evil_base);
    std::fs::create_dir_all(evil_base.join("specifications")).unwrap();
    std::fs::write(
        evil_base.join("specifications").join("--evil-1.0.gemspec"),
        "# stub\n",
    )
    .unwrap();
    let mut evil_gem = DevTool::gem(DevFixture {
        root: Some(evil_base.to_str().unwrap().into()),
        version: "4.0.20\n".into(),
        outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(evil_gem.detect(&cancel), Ok(Availability::Available));
    assert!(evil_gem.installed(&cancel).is_err());
    std::fs::remove_dir_all(&evil_base).unwrap();
    // gem without specifications lists nothing.
    let empty_base = std::env::temp_dir().join(format!("pkgdeck-gem-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty_base);
    std::fs::create_dir_all(&empty_base).unwrap();
    let mut empty_gem = DevTool::gem(DevFixture {
        root: Some(empty_base.to_str().unwrap().into()),
        version: "4.0.20\n".into(),
        ..DevFixture::default()
    });
    assert_eq!(empty_gem.detect(&cancel), Ok(Availability::Available));
    assert!(empty_gem.installed(&cancel).unwrap().is_empty());
    std::fs::remove_dir_all(&empty_base).unwrap();
}

#[test]
fn python_php_and_ruby_transports_report_unavailable_and_failed_writes() {
    let cancel = Cancellation::default();
    let mut missing_pipx = DevTool::pipx(DevFixture {
        home: Some("/home/test".into()),
        fail: Some(ExecutionError::Disabled("pipx not found".into())),
        ..DevFixture::default()
    });
    assert_eq!(
        missing_pipx.detect(&cancel),
        Ok(Availability::Unavailable("pipx not found".into()))
    );
    let mut broken_uv = DevTool::uv(DevFixture {
        root: Some("/home/test/tools".into()),
        fail: Some(ExecutionError::TimedOut),
        ..DevFixture::default()
    });
    assert_eq!(
        broken_uv.detect(&cancel),
        Err(ExecutionError::TimedOut.into())
    );
    let fixture = DevFixture {
        venv: Some("/home/test/venv".into()),
        version: "pip 25.1.1\n".into(),
        pip_list: PIP_LIST.into(),
        pip_outdated: Some(PIP_OUTDATED.into()),
        fail_writes: true,
        ..DevFixture::default()
    };
    let mut backend = DevTool::pip(fixture);
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    assert_eq!(backend.installed(&cancel).unwrap().len(), 2);
    assert!(backend
        .execute(
            &Operation::UpgradeAll {
                backend: "pip".into()
            },
            &cancel,
            &mut |_| {},
        )
        .is_err());
    // Missing optionals stay discoverable but unavailable.
    for source in ["pip", "pipx", "uv", "composer", "gem"] {
        let mut engine = native_engine(
            &[source.to_string()],
            true,
            Authorization::SudoNonInteractive,
            &cancel,
        )
        .unwrap();
        let sources = engine.discover(&cancel);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].backend, source);
    }
}

#[test]
fn python_php_and_ruby_relative_homes_fail_closed() {
    let cancel = Cancellation::default();
    for (make, variable) in [
        ("pipx", "PIPX_HOME"),
        ("uv", "UV_TOOL_DIR"),
        ("composer", "COMPOSER_HOME"),
        ("gem", "GEM_HOME"),
    ] {
        // Access the fixture through detection with a relative override.
        let fixture = DevFixture {
            extra_env: [(variable.to_string(), "relative/home".to_string())]
                .into_iter()
                .collect(),
            version: "test\n".into(),
            ..DevFixture::default()
        };
        let mut backend = match make {
            "pipx" => DevTool::pipx(fixture),
            "uv" => DevTool::uv(fixture),
            "composer" => DevTool::composer(fixture),
            _ => DevTool::gem(fixture),
        };
        assert!(backend.detect(&cancel).is_err());
    }
}

#[test]
fn python_php_and_ruby_unreachable_registries_keep_installed_state_current() {
    let cancel = Cancellation::default();
    let mut pip = DevTool::pip(DevFixture {
        venv: Some("/home/test/venv".into()),
        version: "pip\n".into(),
        pip_list: PIP_LIST.into(),
        pip_outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(pip.detect(&cancel), Ok(Availability::Available));
    let installed = pip.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    assert!(installed
        .iter()
        .all(|p| p.update == UpdateAvailability::Current));
    let mut pipx = DevTool::pipx(DevFixture {
        home: Some("/home/test".into()),
        version: "1.0\n".into(),
        list: PIPX_LIST.into(),
        outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(pipx.detect(&cancel), Ok(Availability::Available));
    let installed = pipx.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].update, UpdateAvailability::Current);
    let mut uv = DevTool::uv(DevFixture {
        version: "uv\n".into(),
        root: Some("/home/test/tools".into()),
        list: UV_LIST.into(),
        outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(uv.detect(&cancel), Ok(Availability::Available));
    assert!(uv
        .installed(&cancel)
        .unwrap()
        .iter()
        .all(|p| p.update == UpdateAvailability::Current));
    let mut composer = DevTool::composer(DevFixture {
        version: "Composer\n".into(),
        root: Some("/home/test/composer".into()),
        list: COMPOSER_LIST.into(),
        outdated: None,
        ..DevFixture::default()
    });
    assert_eq!(composer.detect(&cancel), Ok(Availability::Available));
    assert!(composer
        .installed(&cancel)
        .unwrap()
        .iter()
        .all(|p| p.update == UpdateAvailability::Current));
}

#[test]
fn python_php_and_ruby_managers_skip_malformed_rows_and_reject_foreign_names() {
    let cancel = Cancellation::default();
    // uv skips executable continuations and garbage rows but rejects
    // option-like tool names instead of running them.
    let mut uv = DevTool::uv(DevFixture {
        version: "uv\n".into(),
        root: Some("/home/test/tools".into()),
        list: "cowsay v6.0\n- cowsay\ngarbage row\n\n".into(),
        outdated: Some("".into()),
        ..DevFixture::default()
    });
    assert_eq!(uv.detect(&cancel), Ok(Availability::Available));
    let installed = uv.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id.name, "cowsay");
    let mut evil_uv = DevTool::uv(DevFixture {
        version: "uv\n".into(),
        root: Some("/home/test/tools".into()),
        list: "--evil v1.0\n".into(),
        outdated: Some("".into()),
        ..DevFixture::default()
    });
    assert_eq!(evil_uv.detect(&cancel), Ok(Availability::Available));
    assert!(evil_uv.installed(&cancel).is_err());
    // An empty Composer home lists nothing; failed metadata never does.
    let mut empty = DevTool::composer(DevFixture {
        version: "Composer\n".into(),
        root: Some("/home/test/composer".into()),
        list: "   \n".into(),
        ..DevFixture::default()
    });
    assert_eq!(empty.detect(&cancel), Ok(Availability::Available));
    assert!(empty.installed(&cancel).unwrap().is_empty());
    let mut bad_pipx = DevTool::pipx(DevFixture {
        home: Some("/home/test".into()),
        version: "1.0\n".into(),
        list: "not json".into(),
        ..DevFixture::default()
    });
    assert_eq!(bad_pipx.detect(&cancel), Ok(Availability::Available));
    assert!(bad_pipx.installed(&cancel).is_err());
}

#[test]
fn gem_tolerates_garbage_outdated_rows_and_cancellation() {
    let base = std::env::temp_dir().join(format!("pkgdeck-gem-outdated-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("specifications")).unwrap();
    std::fs::write(
        base.join("specifications").join("ok-1.0.gemspec"),
        "# stub\n",
    )
    .unwrap();
    std::fs::write(base.join("specifications").join("README"), "not a spec\n").unwrap();
    let mut backend = DevTool::gem(DevFixture {
        root: Some(base.to_str().unwrap().into()),
        version: "4.0.20\n".into(),
        outdated: Some("garbage line\nok (1.0 < 1.1)\n--evil (1 < 2)\n".into()),
        ..DevFixture::default()
    });
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].candidate_version.as_deref(), Some("1.1"));
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(backend.installed(&cancelled), Err(EngineError::Cancelled));
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn gem_reports_unreadable_specification_directories() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("pkgdeck-gem-perms-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("specifications")).unwrap();
    let mut backend = DevTool::gem(DevFixture {
        root: Some(base.to_str().unwrap().into()),
        version: "4.0.20\n".into(),
        ..DevFixture::default()
    });
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel), Ok(Availability::Available));
    std::fs::set_permissions(
        base.join("specifications"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    // Root bypasses permission bits; otherwise the failure must surface.
    let result = backend.installed(&cancel);
    std::fs::set_permissions(
        base.join("specifications"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    if rustix::process::geteuid().is_root() {
        let _ = result;
    } else {
        assert!(result.is_err());
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn default_venv_pip_transport_reports_disabled() {
    // Fixtures without a venv_pip override deny pip while other seams work.
    let cancel = Cancellation::default();
    let raw = Raw(output(""));
    assert!(matches!(
        raw.venv_pip(std::path::Path::new("/home/test/venv"), &[], &cancel, false),
        Err(ExecutionError::Disabled(_))
    ));
}

#[test]
fn native_venv_pip_transport_uses_the_selected_environment() {
    use pkgdeck_core::host::{Host, Runtime};
    let base = std::env::temp_dir().join(format!("pkgdeck-venv-transport-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let venv = base.join("venv");
    std::fs::create_dir_all(venv.join("bin")).unwrap();
    std::os::unix::fs::symlink("/usr/bin/true", venv.join("bin/python")).unwrap();
    std::fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
    let transport = NativeTransport {
        host: Host::new(
            Runtime::Native,
            [("PATH".into(), "/usr/bin:/bin".into())].into(),
        ),
        authorization: Authorization::SudoNonInteractive,
    };
    let cancel = Cancellation::default();
    let ok = transport
        .venv_pip(&venv, &["--version".into()], &cancel, false)
        .unwrap();
    assert_eq!(ok.code, Some(0));
    assert!(matches!(
        transport.venv_pip(&base.join("missing"), &[], &cancel, false),
        Err(ExecutionError::Disabled(_))
    ));
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn flatpak_updates_match_commits_by_scope_origin_kind_and_branch() {
    let fixture = FlatpakFixture {
        installed: Some("io.example.App\tx86_64\tstable\t1\tApp\tflathub\tcurrent\nio.example.App\tx86_64\tbeta\t1\tApp beta\tflathub\t\norg.example.Platform\tx86_64\t50\t\tPlatform\tflathub\truntime\n".into()),
        user_updates: Some(output("app/io.example.App/x86_64/stable\t1\tflathub\napp/io.example.App/x86_64/beta\t2\tother-remote\nruntime/org.example.Platform/x86_64/50\t\tflathub\nruntime/org.example.Platform/x86_64/49\t\tflathub\n")),
        ..Default::default()
    };
    let mut backend = Flatpak::new(fixture.clone());
    let cancel = Cancellation::default();
    let packages = backend.installed(&cancel).unwrap();
    assert_eq!(packages.len(), 6);
    assert!(packages
        .iter()
        .filter(|p| p.id.scope == Scope::System)
        .all(|p| p.update == UpdateAvailability::Current));
    let updates: Vec<_> = packages
        .iter()
        .filter(|p| p.update == UpdateAvailability::Available)
        .collect();
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0].installed_version, updates[0].candidate_version);
    let runtime = updates[1];
    assert!(runtime.component_ids.is_empty());
    assert_eq!(
        runtime.id.reference.as_deref(),
        Some("runtime/org.example.Platform/x86_64/50")
    );
    assert_eq!(runtime.candidate_version.as_deref(), Some(""));
    let exact = backend
        .search("runtime/org.example.Platform/x86_64/50", &cancel)
        .unwrap();
    assert_eq!(exact.len(), 2);
    assert!(exact
        .iter()
        .all(|package| package.id.reference == runtime.id.reference));
    assert_eq!(
        backend.details(&runtime.id, &cancel).unwrap().package.id,
        runtime.id
    );

    backend
        .execute(
            &Operation::Upgrade(runtime.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert!(calls.iter().any(|(args, write, system)| *write
        && !*system
        && args.contains(&"--runtime".into())
        && args.last().unwrap() == "runtime/org.example.Platform/x86_64/50"));
    drop(calls);
    let mut wrong = runtime.id.clone();
    wrong.reference = Some("runtime/org.other.Platform/x86_64/50".into());
    assert!(backend
        .execute(&Operation::Upgrade(wrong), &cancel, &mut |_| {})
        .is_err());
    let report = PackageReport {
        packages,
        failures: vec![],
        successful_sources: vec![],
    };
    assert_eq!(
        report
            .select(&Selector {
                name: "app/io.example.App/x86_64/stable".into(),
                backend: Some("flatpak".into()),
                architecture: None,
                scope: Some(Scope::System),
            })
            .unwrap()
            .reference
            .as_deref(),
        Some("app/io.example.App/x86_64/stable")
    );
}

#[test]
fn masked_flatpaks_list_no_update() {
    // Measured with Flatpak 1.18.4: `flatpak --user mask org.test.App`
    // leaves the app and its extension in `remote-ls --updates`, but
    // `flatpak update` says "Nothing to update."
    let fixture = FlatpakFixture {
        installed: Some(
            "org.test.App\tx86_64\tstable\t1\tApp\tlocal\tcurrent\n\
             org.test.App.Plugin\tx86_64\tstable\t\tPlugin\tlocal\truntime\n\
             org.test.Platform\tx86_64\t1\t\tPlatform\tlocal\truntime\n\
             org.test.Platform\tx86_64\t2\t\tPlatform\tlocal\truntime\n\
             org.other.App\tx86_64\tstable\t1\tOther\tlocal\tcurrent\n"
                .into(),
        ),
        user_updates: Some(output(
            "app/org.test.App/x86_64/stable\t2\tlocal\n\
             runtime/org.test.App.Plugin/x86_64/stable\t\tlocal\n\
             runtime/org.test.Platform/x86_64/1\t\tlocal\n\
             runtime/org.test.Platform/x86_64/2\t\tlocal\n\
             app/org.other.App/x86_64/stable\t2\tlocal\n",
        )),
        user_masks: Some("  org.test.App\n  org.test.Platform//1\n"),
        metadata: vec![(
            "runtime/org.test.App.Plugin/x86_64/stable",
            "[Runtime]\nname=org.test.App.Plugin\n\n[ExtensionOf]\nref=app/org.test.App/x86_64/stable\n",
        )],
        ..Default::default()
    };
    let packages = Flatpak::new(fixture.clone())
        .installed(&Cancellation::default())
        .unwrap();
    let update = |reference: &str| {
        packages
            .iter()
            .find(|p| p.id.scope != Scope::System && p.id.reference.as_deref() == Some(reference))
            .map(|p| (p.update.clone(), p.candidate_version.clone()))
            .unwrap()
    };
    for (reference, version) in [
        ("app/org.test.App/x86_64/stable", "1"),
        ("runtime/org.test.App.Plugin/x86_64/stable", ""),
        ("runtime/org.test.Platform/x86_64/1", ""),
    ] {
        assert_eq!(
            update(reference),
            (UpdateAvailability::Current, Some(version.into())),
            "{reference}"
        );
    }
    for (reference, version) in [
        ("runtime/org.test.Platform/x86_64/2", ""),
        ("app/org.other.App/x86_64/stable", "2"),
    ] {
        assert_eq!(
            update(reference),
            (UpdateAvailability::Available, Some(version.into())),
            "{reference}"
        );
    }
    // Only runtimes can be extensions, so only they are looked up.
    let calls = fixture.calls.lock().unwrap();
    let looked_up: Vec<_> = calls
        .iter()
        .filter(|(args, _, _)| args.contains(&"--show-metadata".into()))
        .map(|(args, _, _)| args.last().unwrap().as_str())
        .collect();
    assert_eq!(
        looked_up,
        [
            "runtime/org.test.App.Plugin/x86_64/stable",
            "runtime/org.test.Platform/x86_64/2"
        ]
    );
    // The system installation has no updates, so it isn't asked for masks.
    let asked: Vec<_> = calls
        .iter()
        .filter(|(args, _, _)| args.contains(&"mask".into()))
        .collect();
    assert_eq!(
        asked,
        [&(vec!["--user".into(), "mask".into()], false, false)]
    );
}

#[test]
fn flatpak_update_query_failures_are_not_reported_as_current() {
    let cancel = Cancellation::default();
    let mut failed = output("");
    failed.code = Some(1);
    let mut truncated = output("");
    truncated.truncated = true;
    for updates in [
        output("broken"),
        output("app/--bad/x86_64/stable\t1\tflathub"),
        failed,
        truncated,
    ] {
        let mut backend = Flatpak::new(FlatpakFixture {
            user_updates: Some(updates),
            ..Default::default()
        });
        assert!(backend.installed(&cancel).is_err());
    }
    // An app with no recorded origin is not evidence of a disabled local
    // remote. Keep a failed update check visible instead of marking it current.
    let mut failed_without_origin = output("");
    failed_without_origin.code = Some(1);
    let mut backend = Flatpak::new(FlatpakFixture {
        installed: Some(format!(
            "io.example.App\t{}\tstable\t1.0\tApp\t\n",
            std::env::consts::ARCH
        )),
        user_updates: Some(failed_without_origin),
        ..FlatpakFixture::default()
    });
    assert!(backend.installed(&cancel).is_err());
    let fixture = FlatpakFixture {
        installed: Some(String::new()),
        ..Default::default()
    };
    assert!(Flatpak::new(fixture.clone())
        .installed(&cancel)
        .unwrap()
        .is_empty());
    assert!(!fixture
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|(args, _, _)| args.contains(&"remote-ls".into())));
}

#[test]
fn flatpak_asks_remotes_again_only_during_an_update_check() {
    let cancel = Cancellation::default();
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    let update_asks = |fixture: &FlatpakFixture| {
        let calls = std::mem::take(&mut *fixture.calls.lock().unwrap());
        assert!(!calls
            .iter()
            .any(|(args, _, _)| args.iter().any(|arg| arg == "remotes")));
        calls
            .into_iter()
            .filter(|(args, _, _)| args.iter().any(|arg| arg == "remote-ls"))
            .map(|(args, _, _)| args.iter().any(|arg| arg == "--cached"))
            .collect::<Vec<_>>()
    };
    backend.installed(&cancel).unwrap();
    assert_eq!(update_asks(&fixture), [true, true]);
    backend.arm_update_check(Some(1));
    backend.installed(&cancel).unwrap();
    assert_eq!(update_asks(&fixture), [false, false]);
    backend.arm_update_check(None);
    backend.installed(&cancel).unwrap();
    assert_eq!(update_asks(&fixture), [true, true]);
    // A remote with no cached summary yet is asked instead.
    let uncached = FlatpakFixture {
        uncached: true,
        ..FlatpakFixture::default()
    };
    let rows = Flatpak::new(uncached.clone()).installed(&cancel).unwrap();
    assert!(!rows.is_empty());
    let mut asks = update_asks(&uncached);
    asks.sort();
    assert_eq!(asks, [false, false, true, true]);
}

#[test]
fn flatpak_update_checks_refresh_appstream_before_reading_versions() {
    let cancel = Cancellation::default();
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    let refreshes = |fixture: &FlatpakFixture| {
        let calls = std::mem::take(&mut *fixture.calls.lock().unwrap());
        let refresh = |args: &Vec<String>| args.iter().any(|arg| arg == "--appstream");
        // Each refresh comes before the listing of the same installation.
        for (index, (args, write, system)) in calls.iter().enumerate() {
            if refresh(args) {
                assert!(!write, "{args:?}");
                assert!(calls[index + 1..]
                    .iter()
                    .any(|(later, _, s)| s == system && later.contains(&"remote-ls".into())));
            }
        }
        calls
            .iter()
            .filter(|(args, _, _)| refresh(args))
            .map(|(_, _, system)| *system)
            .collect::<Vec<_>>()
    };
    backend.installed(&cancel).unwrap();
    assert!(refreshes(&fixture).is_empty());
    backend.arm_update_check(Some(1));
    backend.installed(&cancel).unwrap();
    let mut scopes = refreshes(&fixture);
    scopes.sort();
    assert_eq!(scopes, [false, true]);
    // A failed refresh still lists the updates.
    let failing = FlatpakFixture {
        appstream_fails: true,
        ..FlatpakFixture::default()
    };
    let mut backend = Flatpak::new(failing.clone());
    backend.arm_update_check(Some(1));
    let rows = backend.installed(&cancel).unwrap();
    assert!(rows.iter().any(|row| row.candidate_version.is_some()));
    assert_eq!(refreshes(&failing).len(), 2);
    // A cancelled check asks for nothing more.
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let _ = backend.installed(&cancelled);
    assert!(refreshes(&failing).is_empty());
}

#[test]
fn flatpak_refresh_reads_appstream_in_both_scopes_without_elevation() {
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    backend
        .execute(
            &Operation::Refresh {
                backend: "flatpak".into(),
            },
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    let mut calls = fixture.calls.lock().unwrap().clone();
    // Both scopes refresh at the same time, so either can come first.
    calls.sort();
    assert_eq!(
        calls,
        [
            (
                ["--system", "update", "--appstream", "--noninteractive"]
                    .map(str::to_owned)
                    .to_vec(),
                true,
                false,
            ),
            (
                ["--user", "update", "--appstream", "--noninteractive"]
                    .map(str::to_owned)
                    .to_vec(),
                true,
                false,
            ),
        ]
    );
}

/// A `fwupdmgr` argument list and whether it was a write.
type FwupdCall = (Vec<String>, bool);
/// Records every `fwupdmgr` call and answers with the given exit code.
#[derive(Clone, Default)]
struct FwupdCalls {
    calls: Arc<Mutex<Vec<FwupdCall>>>,
    code: Option<i32>,
}
impl Transport for FwupdCalls {
    fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        assert_eq!(executable, "fwupdmgr");
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        self.calls.lock().unwrap().push((args, write));
        let completion = Completion {
            code: self.code,
            signal: None,
            stdout: vec![],
            stderr: vec![],
            truncated: false,
            cancellation_deferred: false,
        };
        match self.code {
            Some(0) | None => Ok(completion),
            Some(_) => Err(ExecutionError::Failed(completion)),
        }
    }
}

#[test]
fn fwupd_refresh_runs_as_the_user_and_exit_two_means_current() {
    let calls = FwupdCalls {
        code: Some(2),
        ..FwupdCalls::default()
    };
    let mut backend = Firmware::new(calls.clone());
    let outcome = backend
        .execute(
            &Operation::Refresh {
                backend: "fwupd".into(),
            },
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert!(!outcome.cancellation_deferred);
    assert_eq!(
        *calls.calls.lock().unwrap(),
        [(
            [
                "--assume-yes",
                "--no-reboot-check",
                "--no-unreported-check",
                "refresh"
            ]
            .map(str::to_owned)
            .to_vec(),
            false,
        )]
    );
}

#[test]
fn flatpak_search_preserves_branch_without_guessing_kind_or_fetching_updates() {
    let fixture = FlatpakFixture {
        installed: Some(String::new()),
        ..Default::default()
    };
    let mut backend = Flatpak::new(fixture.clone());
    let cancel = Cancellation::default();
    let rows = backend.search("User", &cancel).unwrap();
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].id.scope, rows[1].id.scope);
    let id = &rows[0].id;
    assert!(rows[0].installed_version.is_none());
    assert_eq!(
        id.reference.as_deref(),
        Some(format!("io.example.User/{}/stable", std::env::consts::ARCH).as_str())
    );
    backend
        .execute(&Operation::Install(id.clone()), &cancel, &mut |_| {})
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    assert!(!calls
        .iter()
        .any(|(args, _, _)| args.iter().any(|arg| arg == "remote-ls")));
    let (args, _, system) = calls.iter().find(|(_, write, _)| *write).unwrap();
    assert!(!system);
    assert_eq!(args.last().map(String::as_str), id.reference.as_deref());
    assert!(!args.iter().any(|arg| arg == "--app" || arg == "--runtime"));
}

#[test]
fn apt_single_operation_preview_uses_read_only_simulation_and_exact_target() {
    let fixture = Fixture {
        apt_simulation: Some("0 upgraded, 1 newly installed, 1 to remove and 0 not upgraded.\nInst synthetic-fixture (2.0 Ubuntu:stable [amd64])\nRemv retired [1.0]\n".into()),
        ..Fixture::new()
    };
    let mut apt = Apt::new(fixture.clone());
    let id = PackageId {
        backend: "apt".into(),
        name: "synthetic-fixture".into(),
        architecture: "amd64".into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    };
    let operation = Operation::Install(id.clone());
    let plan = apt
        .operation_plan(&operation, &Cancellation::default())
        .unwrap()
        .unwrap();
    assert_eq!(plan.operation, operation);
    assert_eq!(plan.changes.len(), 2);
    assert_eq!(plan.changes[0].action, PlannedAction::Install);
    assert_eq!(plan.changes[0].candidate_version.as_deref(), Some("2.0"));
    assert_eq!(plan.changes[1].action, PlannedAction::Remove);
    assert_eq!(plan.changes[1].installed_version.as_deref(), Some("1.0"));
    let calls = fixture.simulations.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "apt-get");
    assert_eq!(
        calls[0].1,
        [
            "--simulate",
            "-o",
            "Debug::NoLocking=1",
            "install",
            "synthetic-fixture:amd64"
        ]
    );
    drop(calls);
    assert!(fixture.writes.lock().unwrap().is_empty());
    let upgrade_all = apt.apt_upgrade_plan(&Cancellation::default()).unwrap();
    assert_eq!(upgrade_all.installs, ["synthetic-fixture"]);
    assert_eq!(upgrade_all.removals, ["retired"]);
    assert_eq!(
        fixture.simulations.lock().unwrap()[1].1.last().unwrap(),
        "dist-upgrade"
    );
    assert!(apt
        .operation_plan(
            &Operation::Refresh {
                backend: "apt".into()
            },
            &Cancellation::default()
        )
        .unwrap()
        .is_none());
    let mut foreign = id;
    foreign.backend = "snap".into();
    assert!(apt
        .operation_plan(&Operation::Remove(foreign), &Cancellation::default())
        .is_err());
}

#[test]
#[cfg(target_os = "linux")]
fn apt_local_archive_uses_exact_path_and_revalidates_before_install() {
    let base = std::env::temp_dir().join(format!("pkgdeck-apt-local-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let control = base.join("staging/DEBIAN");
    std::fs::create_dir_all(&control).unwrap();
    std::fs::write(control.join("control"), "Package: pkgdeck-synthetic\nVersion: 1.0\nArchitecture: all\nMaintainer: PkgDeck tests <nobody@example.invalid>\nDescription: Synthetic fixture\n").unwrap();
    let archive = base.join("Synthetic ñ package.deb");
    assert!(std::process::Command::new("dpkg-deb")
        .args(["--build", "--root-owner-group"])
        .arg(base.join("staging"))
        .arg(&archive)
        .status()
        .unwrap()
        .success());
    let cancel = Cancellation::default();
    let id = pkgdeck_core::local_deb::inspect(&archive, &cancel)
        .unwrap()
        .id;
    let fixture = Fixture {
        apt_simulation: Some("0 upgraded, 1 newly installed, 0 to remove and 0 not upgraded.\nInst pkgdeck-synthetic (1.0 Synthetic:stable [all])\n".into()),
        ..Fixture::new()
    };
    let mut apt = Apt::new(fixture.clone());
    let operation = Operation::Install(id);
    let plan = apt.operation_plan(&operation, &cancel).unwrap().unwrap();
    assert_eq!(plan.changes[0].name, "pkgdeck-synthetic");
    let calls = fixture.simulations.lock().unwrap();
    assert_eq!(calls[0].1.last().unwrap(), archive.as_os_str());
    drop(calls);
    apt.execute(&operation, &cancel, &mut |_| {}).unwrap();
    assert_eq!(fixture.installed.lock().unwrap().as_deref(), Some("1.0"));
    let staged = fixture.local_install.lock().unwrap().clone().unwrap();
    assert_ne!(staged, archive);
    assert!(
        !staged.exists(),
        "staged archive must be removed after APT returns"
    );
    let artifact = pkgdeck_core::artifact::inspect(archive.to_str().unwrap(), &cancel).unwrap();
    let artifact_operation = Operation::Install(artifact.id);
    let artifact_plan = apt
        .operation_plan(&artifact_operation, &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(artifact_plan.changes[0].name, "pkgdeck-synthetic");
    apt.execute(&artifact_operation, &cancel, &mut |_| {})
        .unwrap();
    let artifact_stage = fixture.local_install.lock().unwrap().clone().unwrap();
    assert_ne!(artifact_stage, archive);
    assert!(!artifact_stage.exists());
    std::fs::write(&archive, b"changed since preview").unwrap();
    assert!(apt.execute(&operation, &cancel, &mut |_| {}).is_err());
    assert!(apt
        .execute(&artifact_operation, &cancel, &mut |_| {})
        .is_err());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn flatpak_bundle_install_uses_a_private_reviewed_file() {
    let base = std::env::temp_dir().join(format!("pkgdeck-flatpak-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let bundle = base.join("synthetic.flatpak");
    std::fs::write(
        &bundle,
        include_bytes!("../src/backends/fixtures/synthetic.flatpak"),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let package = pkgdeck_core::artifact::inspect(bundle.to_str().unwrap(), &cancel).unwrap();
    let fixture = FlatpakFixture::default();
    let mut backend = Flatpak::new(fixture.clone());
    backend
        .execute(
            &Operation::Install(package.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let calls = fixture.calls.lock().unwrap();
    let (args, write, system) = calls.last().unwrap();
    assert!(*write && !*system);
    assert!(args.contains(&"--bundle".into()));
    assert!(args.contains(&"--reinstall".into()));
    let path = std::path::Path::new(args.last().unwrap());
    assert_ne!(path, bundle);
    assert!(!path.exists());
    drop(calls);
    std::fs::write(&bundle, b"changed flatpak bundle").unwrap();
    assert!(backend
        .execute(&Operation::Install(package.id), &cancel, &mut |_| {})
        .is_err());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn local_archives_use_exact_native_managers() {
    let base = std::env::var_os("PKGDECK_ARTIFACT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("pkgdeck-native-artifacts-{}", std::process::id()))
        });
    if std::env::var_os("PKGDECK_ARTIFACT_CHILD").is_none() {
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for (name, response) in [
            ("dnf", "exit 0"),
            ("zypper", "exit 0"),
            ("rpm", "printf 'synthetic-rpm|1.0-1|x86_64|Synthetic RPM'"),
            ("pacman", "printf 'Name : synthetic-arch\\nVersion : 1.0-1\\nArchitecture : x86_64\\nDescription : Synthetic Arch\\n'"),
            ("snap", "printf 'name: synthetic-snap\\nversion: 1.0\\nsummary: Synthetic Snap\\n'"),
        ] {
            let script = base.join(name);
            pkgdeck_core::test_support::write_executable(&script, format!("#!/bin/sh\n{response}\n")).unwrap();
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "local_archives_use_exact_native_managers",
                "--nocapture",
            ])
            .env("PKGDECK_ARTIFACT_CHILD", "1")
            .env("PKGDECK_ARTIFACT_DIR", &base)
            .env("PATH", &base)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::remove_dir_all(base).unwrap();
        return;
    }
    let cancel = Cancellation::default();
    for (file, backend_name) in [
        ("sample.rpm", "dnf"),
        ("zypper.rpm", "zypper"),
        ("sample.pkg.tar.zst", "pacman"),
        ("sample.snap", "snap"),
    ] {
        if backend_name == "zypper" {
            std::fs::remove_file(base.join("dnf")).unwrap();
        }
        let archive = base.join(file);
        std::fs::write(&archive, b"synthetic archive bytes").unwrap();
        if file.ends_with(".snap") {
            std::fs::write(base.join("sample.assert"), b"synthetic signed assertion").unwrap();
        }
        let package = pkgdeck_core::artifact::inspect(archive.to_str().unwrap(), &cancel).unwrap();
        let fixture = Fixture {
            record_writes: true,
            ..Fixture::new()
        };
        let mut backend = match backend_name {
            "dnf" => Dnf::dnf(fixture.clone()),
            "zypper" => Zypper::zypper(fixture.clone()),
            "pacman" => Pacman::pacman(fixture.clone()),
            _ => Snap::snap(fixture.clone()),
        };
        backend
            .execute(
                &Operation::Install(package.id.clone()),
                &cancel,
                &mut |_| {},
            )
            .unwrap();
        let writes = fixture.writes.lock().unwrap();
        let (manager, args) = writes.last().unwrap();
        assert_eq!(manager, backend_name);
        assert!(args
            .iter()
            .any(|arg| arg.to_string_lossy().contains("pkgdeck-input-")));
        if backend_name == "snap" {
            assert_eq!(writes.len(), 2);
            assert_eq!(writes[0].1[0], "ack");
        }
        drop(writes);
        std::fs::write(&archive, b"changed after preview").unwrap();
        assert!(backend
            .execute(&Operation::Install(package.id), &cancel, &mut |_| {})
            .is_err());
    }
}

#[test]
fn system_manager_actions_preserve_native_target_and_noninteractive_mode() {
    for source in ["dnf", "pacman", "zypper"] {
        let fixture = Fixture {
            record_writes: true,
            ..Fixture::new()
        };
        let mut backend = match source {
            "dnf" => Dnf::dnf(fixture.clone()),
            "pacman" => Pacman::pacman(fixture.clone()),
            _ => Zypper::zypper(fixture.clone()),
        };
        let id = PackageId {
            backend: source.into(),
            name: "synthetic-player".into(),
            architecture: "x86_64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        };
        for operation in [
            Operation::Install(id.clone()),
            Operation::Remove(id.clone()),
            Operation::Upgrade(id.clone()),
            Operation::Refresh {
                backend: source.into(),
            },
            Operation::UpgradeAll {
                backend: source.into(),
            },
        ] {
            backend
                .execute(&operation, &Cancellation::default(), &mut |_| {})
                .unwrap();
            let writes = fixture.writes.lock().unwrap();
            let (executable, args) = writes.last().unwrap();
            assert_eq!(executable, source);
            if matches!(
                operation,
                Operation::Install(_) | Operation::Remove(_) | Operation::Upgrade(_)
            ) {
                assert_eq!(args.last().unwrap(), "synthetic-player");
            } else {
                assert!(!args.iter().any(|arg| arg == "synthetic-player"));
            }
            if let Operation::Remove(_) = operation {
                assert!(args
                    .iter()
                    .any(|arg| arg == if source == "pacman" { "-Rns" } else { "remove" }));
            }
            let noninteractive = match source {
                "dnf" => Some("-y"),
                "pacman" => Some("--noconfirm"),
                "zypper" => Some("--non-interactive"),
                _ => None,
            };
            if let Some(flag) = noninteractive {
                assert!(args.iter().any(|arg| arg == flag));
            }
        }
        assert_eq!(fixture.writes.lock().unwrap().len(), 5);
    }
}

#[derive(Clone, Default)]
struct CleanupFixture {
    preview: String,
    truncated: bool,
    apt_cache_denied: bool,
    apt_cache_empty: bool,
    apt_cache_garbled: bool,
    apt_cache_one: bool,
    calls: Arc<Mutex<Vec<DevCall>>>,
}
impl Transport for CleanupFixture {
    fn apt_query(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn brew(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn system_manager(
        &self,
        exe: &str,
        args: &[OsString],
        cancel: &Cancellation,
        authenticated: bool,
    ) -> Result<Completion, ExecutionError> {
        self.dev_tool(exe, args, cancel, authenticated)?;
        if exe == "apt-config" {
            return Ok(output(
                "ROOT='/'\nCACHE='var/cache/apt'\nARCHIVES='archives/'\n",
            ));
        }
        if exe == "find" && self.apt_cache_denied {
            return Err(ExecutionError::Io("Permission denied".into()));
        }
        if exe == "find" && self.apt_cache_one {
            return Ok(output("4096\n"));
        }
        if exe == "find" && self.apt_cache_garbled {
            return Ok(output("12\nnot a size\n"));
        }
        if exe == "find" {
            return Ok(output(if self.apt_cache_empty {
                ""
            } else {
                "1\n2\n3\n"
            }));
        }
        if exe == "dpkg-query" {
            return Err(ExecutionError::Io("dpkg-query is missing".into()));
        }
        assert_eq!(exe, "apt-get");
        Ok(output("Remv unused-package [1.0]\n"))
    }
    fn flatpak_unused(&self, _: &Cancellation) -> Result<Completion, ExecutionError> {
        let mut result = output(&self.preview);
        result.truncated = self.truncated;
        Ok(result)
    }
    fn flatpak(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        self.dev_tool("flatpak", args, cancel, write)
    }
    fn env(&self, name: &str) -> Option<OsString> {
        (name == "VIRTUAL_ENV").then(|| "/tmp/synthetic-venv".into())
    }
    fn venv_pip(
        &self,
        _: &std::path::Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.dev_tool("pip", args, cancel, write)
    }
    fn dev_tool(
        &self,
        exe: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.calls.lock().unwrap().push((
            exe.into(),
            args.iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect(),
            write,
        ));
        let mut result = output(if write { "" } else { &self.preview });
        result.truncated = self.truncated;
        Ok(result)
    }
}

#[test]
fn flatpak_cleanup_is_scope_specific_and_revalidated() {
    let fixture = CleanupFixture { preview: r#"[{"scope":"user","reference":"runtime/org.example.Runtime/x86_64/stable","bytes":4096},{"scope":"system","reference":"runtime/org.example.Extension/x86_64/stable","bytes":2048}]"#.into(), ..Default::default() };
    let mut backend = Flatpak::new(fixture.clone());
    let items = backend.cleanup(&Cancellation::default()).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id.key, "unused-user");
    assert_eq!(items[1].id.key, "unused-system");
    assert!(items[0].preview.contains("4096 bytes installed"));
    for item in items {
        backend
            .execute(
                &Operation::Clean(item.id),
                &Cancellation::default(),
                &mut |_| {},
            )
            .unwrap();
    }
    let calls = fixture.calls.lock().unwrap();
    assert_eq!(
        calls[0].1,
        [
            "--user",
            "uninstall",
            "--unused",
            "--noninteractive",
            "--assumeyes"
        ]
    );
    assert_eq!(calls[1].1[0], "--system");
    assert!(calls.iter().all(|(_, _, write)| *write));
}

#[test]
fn native_flatpak_unused_runtimes_are_unavailable_without_an_authoritative_preview() {
    let mut backend = Flatpak::new(NativeTransport {
        host: pkgdeck_core::host::Host::new(
            pkgdeck_core::host::Runtime::Native,
            Default::default(),
        ),
        authorization: Authorization::Polkit,
    });
    // Leftover app data is still offered, but no unused runtime ever is,
    // and with no home there is no app data to look at either.
    assert!(backend.capabilities().contains(&Capability::Clean));
    assert_eq!(backend.cleanup(&Cancellation::default()).unwrap(), vec![]);
    assert!(matches!(
        backend.execute(
            &Operation::Clean(CleanupId {
                backend: "flatpak".into(),
                key: "unused-user".into(),
            }),
            &Cancellation::default(),
            &mut |_| {},
        ),
        Err(EngineError::Unsupported { .. })
    ));
}

#[test]
fn flatpak_cleanup_rejects_invalid_or_disappeared_candidates() {
    for preview in [
        "[]",
        r#"[{"scope":"user","reference":"app/org.example.App/x86_64/stable","bytes":1}]"#,
        r#"[{"scope":"other","reference":"runtime/org.example.Runtime/x86_64/stable","bytes":1}]"#,
        "broken",
    ] {
        let fixture = CleanupFixture {
            preview: preview.into(),
            ..Default::default()
        };
        let mut backend = Flatpak::new(fixture.clone());
        assert!(backend
            .execute(
                &Operation::Clean(CleanupId {
                    backend: "flatpak".into(),
                    key: "unused-user".into()
                }),
                &Cancellation::default(),
                &mut |_| {}
            )
            .is_err());
        assert!(fixture.calls.lock().unwrap().is_empty());
    }
    let mut backend = Flatpak::new(CleanupFixture::default());
    assert!(backend
        .execute(
            &Operation::Clean(CleanupId {
                backend: "flatpak".into(),
                key: "all".into()
            }),
            &Cancellation::default(),
            &mut |_| {}
        )
        .is_err());
}

#[test]
fn development_cache_cleanup_uses_native_previews_and_fixed_commands() {
    for (name, preview, expected) in [
        (
            "npm",
            "make-fetch-happen:request-cache:https://registry.npmjs.org/example\n",
            vec!["cache", "clean", "--force"],
        ),
        ("uv", "4096\n", vec!["cache", "clean"]),
        (
            "pip",
            "Number of HTTP files: 2\nNumber of locally built wheels: 1\n",
            vec!["cache", "purge"],
        ),
    ] {
        let fixture = CleanupFixture {
            preview: preview.into(),
            ..Default::default()
        };
        let mut backend = match name {
            "npm" => DevTool::npm(fixture.clone()),
            "uv" => DevTool::uv(fixture.clone()),
            _ => DevTool::pip(fixture.clone()),
        };
        if name == "pip" {
            backend.detect(&Cancellation::default()).unwrap();
        }
        assert!(backend.capabilities().contains(&Capability::Clean));
        let tasks = backend.cleanup(&Cancellation::default()).unwrap();
        assert_eq!(tasks.len(), 1);
        assert!(fixture
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|(_, _, write)| !write));
        backend
            .execute(
                &Operation::Clean(tasks[0].id.clone()),
                &Cancellation::default(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(fixture.calls.lock().unwrap().last().unwrap().1, expected);
        assert!(backend
            .execute(
                &Operation::Clean(CleanupId {
                    backend: name.into(),
                    key: "arbitrary".into()
                }),
                &Cancellation::default(),
                &mut |_| {}
            )
            .is_err());
    }
}

#[test]
fn cache_cleanup_does_not_offer_empty_or_invalid_inventories() {
    for (preview, error) in [("0", false), ("nonsense", true)] {
        let mut backend = DevTool::uv(CleanupFixture {
            preview: preview.into(),
            ..Default::default()
        });
        let result = backend.cleanup(&Cancellation::default());
        if error {
            assert!(result.is_err());
        } else {
            assert!(result.unwrap().is_empty());
        }
    }
    let mut backend = DevTool::npm(CleanupFixture::default());
    assert!(backend
        .cleanup(&Cancellation::default())
        .unwrap()
        .is_empty());
    assert!(backend
        .execute(
            &Operation::Clean(CleanupId {
                backend: "npm".into(),
                key: "cache".into()
            }),
            &Cancellation::default(),
            &mut |_| {}
        )
        .is_err());
    let mut backend = DevTool::npm(CleanupFixture {
        preview: "partial".into(),
        truncated: true,
        ..Default::default()
    });
    assert!(backend.cleanup(&Cancellation::default()).is_err());
    let mut backend = DevTool::pnpm(CleanupFixture::default());
    assert!(!backend.capabilities().contains(&Capability::Clean));
    assert!(backend.cleanup(&Cancellation::default()).is_err());
}

#[test]
fn apt_cleanup_loads_cache_without_authentication_and_preserves_orphans_on_failure() {
    let fixture = CleanupFixture {
        apt_cache_denied: true,
        ..Default::default()
    };
    let mut backend = Apt::new(fixture.clone());
    let report = backend.cleanup_report(&Cancellation::default());
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id.key, "autoremove");
    // Without a size the task is still offered.
    assert_eq!(report.items[0].bytes, None);
    assert_eq!(report.failures.len(), 1);
    assert!(fixture
        .calls
        .lock()
        .unwrap()
        .iter()
        .all(|(_, _, authenticated)| !authenticated));
    let mut backend = Apt::new(CleanupFixture::default());
    let report = backend.cleanup_report(&Cancellation::default());
    assert_eq!(report.items.len(), 2);
    assert!(report.failures.is_empty());
    let plan = backend
        .cleanup_plan(
            &CleanupId {
                backend: "apt".into(),
                key: "clean".into(),
            },
            &Cancellation::default(),
        )
        .unwrap();
    assert_eq!(plan.id.key, "clean");
    for (_, args, authenticated) in fixture.calls.lock().unwrap().iter() {
        assert!(!authenticated);
        assert!(!args.contains(&"clean".into()));
    }
    assert!(backend
        .cleanup_plan(
            &CleanupId {
                backend: "apt".into(),
                key: "arbitrary".into()
            },
            &Cancellation::default()
        )
        .is_err());
    let mut backend = Apt::new(CleanupFixture {
        apt_cache_empty: true,
        ..Default::default()
    });
    let report = backend.cleanup_report(&Cancellation::default());
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id.key, "autoremove");
    // Output that isn't sizes is a failure, never a made-up size.
    let mut backend = Apt::new(CleanupFixture {
        apt_cache_garbled: true,
        ..Default::default()
    });
    let report = backend.cleanup_report(&Cancellation::default());
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id.key, "autoremove");
    assert_eq!(report.failures.len(), 1);
    // The size is every download's, added up.
    let mut backend = Apt::new(CleanupFixture::default());
    let cache = backend.cleanup_report(&Cancellation::default());
    assert_eq!(cache.items[1].bytes, Some(6));
    let mut backend = Apt::new(CleanupFixture {
        apt_cache_one: true,
        ..Default::default()
    });
    let one = backend.cleanup_report(&Cancellation::default());
    assert_eq!(one.items[1].summary, "1 cached download");
    assert_eq!(one.items[1].bytes, Some(4096));
}

/// Records every system manager call, reads and writes alike.
#[derive(Clone, Default)]
struct SystemCalls(Arc<Mutex<Vec<SystemManagerCall>>>);
type SystemManagerCall = (String, Vec<String>, bool);
impl Transport for SystemCalls {
    fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        let args = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        self.0
            .lock()
            .unwrap()
            .push((executable.into(), args, write));
        Ok(output(""))
    }
}

#[test]
fn snap_refresh_lists_snaps_as_the_user_and_never_upgrades() {
    let calls = SystemCalls::default();
    let mut backend = Snap::snap(calls.clone());
    backend
        .execute(
            &Operation::Refresh {
                backend: "snap".into(),
            },
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        *calls.0.lock().unwrap(),
        [(
            "snap".to_owned(),
            vec!["refresh".to_owned(), "--list".to_owned()],
            false
        )]
    );
}

#[test]
fn snap_failed_native_completion_cannot_report_success() {
    let mut failed = output("synthetic manager output");
    failed.code = Some(1);
    failed.stderr = b"synthetic permission denied".to_vec();
    let mut backend = Snap::snap(Raw(failed.clone()));
    let package = PackageId {
        backend: "snap".into(),
        name: "synthetic-fixture".into(),
        architecture: "x86_64".into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    };
    for operation in [
        Operation::Install(package.clone()),
        Operation::Remove(package.clone()),
        Operation::Upgrade(package),
        Operation::Refresh {
            backend: "snap".into(),
        },
        Operation::UpgradeAll {
            backend: "snap".into(),
        },
    ] {
        assert_eq!(
            backend.execute(&operation, &Cancellation::default(), &mut |_| {}),
            Err(EngineError::Execution(ExecutionError::Failed(
                failed.clone()
            )))
        );
    }
}

#[test]
fn flatpak_refresh_does_not_hide_failed_privileged_completion() {
    let mut failed = output("authorization failed");
    failed.code = Some(1);
    let mut backend = Flatpak::new(Raw(failed));
    assert!(matches!(
        backend.execute(
            &Operation::Refresh {
                backend: "flatpak".into()
            },
            &Cancellation::default(),
            &mut |_| {}
        ),
        Err(EngineError::Execution(ExecutionError::Failed(_)))
    ));
}

/// Answers each system manager command by the longest matching prefix of
/// "executable args…" and records what ran.
#[derive(Clone, Default)]
struct Script {
    replies: Arc<Mutex<Vec<(String, String)>>>,
    calls: Arc<Mutex<Vec<String>>>,
}
impl Script {
    fn new(replies: &[(&str, &str)]) -> Self {
        let script = Self::default();
        *script.replies.lock().unwrap() = replies
            .iter()
            .map(|(command, reply)| ((*command).into(), (*reply).into()))
            .collect();
        script
    }
}
impl Transport for Script {
    fn apt_query(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn apt_write(&self, _: AptAction, _: &Cancellation) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn brew(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn flatpak(
        &self,
        _: &[OsString],
        _: &Cancellation,
        _: bool,
        _: bool,
    ) -> Result<Completion, ExecutionError> {
        unreachable!()
    }
    fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        let line = std::iter::once(executable.to_owned())
            .chain(args.iter().map(|arg| arg.to_string_lossy().into_owned()))
            .collect::<Vec<_>>()
            .join(" ");
        self.calls
            .lock()
            .unwrap()
            .push(format!("{line}{}", if write { " (write)" } else { "" }));
        let reply = self
            .replies
            .lock()
            .unwrap()
            .iter()
            .filter(|(command, _)| line.starts_with(command.as_str()))
            .max_by_key(|(command, _)| command.len())
            .map(|(_, reply)| reply.clone());
        // No reply fails with code 1. A reply of "exit N" fails with that
        // code, and any lines after it are its output. Like the host, a
        // write that ran answers with its code; a failed read is an error.
        let (code, stdout) = match reply.as_deref().map(|reply| reply.strip_prefix("exit ")) {
            Some(None) => return Ok(output(reply.unwrap())),
            Some(Some(code)) => code.split_once('\n').unwrap_or((code, "")),
            None => ("1", ""),
        };
        let done = Completion {
            code: Some(code.parse().unwrap()),
            ..output(stdout)
        };
        if write {
            Ok(done)
        } else {
            Err(ExecutionError::Failed(done))
        }
    }
}

#[test]
fn apk_lists_updates_and_writes_with_its_own_verbs() {
    let cancel = Cancellation::default();
    // apk reports the machine's own architecture, which search rows use too.
    let arch = std::env::consts::ARCH;
    let installed_lines = format!("busybox-1.37.0-r12 {arch} {{busybox}} (GPL-2.0-only) [installed]\njq-1.8.2-r0 {arch} {{jq}} (MIT) [installed]\n");
    // apk 3 pads the count. A package /etc/apk/world pins isn't listed.
    let upgradable_lines =
        "( 1/10) Upgrading busybox (1.37.0-r12 -> 1.37.0-r13)\n(2/2) Installing new-dependency (1.0-r0)\nOK: 10.0 MiB in 20 packages\n";
    let script = Script::new(&[
        ("apk list --installed", installed_lines.as_str()),
        ("apk upgrade --simulate", upgradable_lines),
        ("apk search -v jq", "gojq-0.12.19-r3 - Pure Go implementation of jq\njq-1.8.2-r0 - A lightweight and flexible command-line JSON processor\n"),
        ("apk add", ""),
        ("apk del", ""),
    ]);
    let mut apk = SystemManager::apk(script.clone());
    let installed = apk.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    assert_eq!(installed[0].id.name, "busybox");
    assert_eq!(installed[0].id.architecture, arch);
    assert_eq!(
        installed[0].installed_version.as_deref(),
        Some("1.37.0-r12")
    );
    assert_eq!(
        installed[0].candidate_version.as_deref(),
        Some("1.37.0-r13")
    );
    assert_eq!(installed[0].update, UpdateAvailability::Available);
    assert_eq!(installed[1].update, UpdateAvailability::Current);
    let found = apk.search("jq", &cancel).unwrap();
    assert_eq!(found[1].id.name, "jq");
    assert_eq!(
        found[1].summary,
        "A lightweight and flexible command-line JSON processor"
    );
    assert_eq!(found[1].installed_version.as_deref(), Some("1.8.2-r0"));
    apk.execute(
        &Operation::Remove(installed[1].id.clone()),
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    assert!(script
        .calls
        .lock()
        .unwrap()
        .contains(&"apk del -- jq (write)".into()));
}

#[test]
fn apk_shows_updates_when_its_simulated_upgrade_cant_tell() {
    let cancel = Cancellation::default();
    let arch = std::env::consts::ARCH;
    let installed_lines = format!("busybox-1.37.0-r12 {arch} {{busybox}} (GPL-2.0-only) [installed]\nscanelf-1.3.9-r1 {arch} {{pax-utils}} (GPL-2.0-only) [installed]\n");
    let updates = |script: &Script| {
        let installed = SystemManager::apk(script.clone())
            .installed(&cancel)
            .unwrap();
        installed
            .into_iter()
            .map(|p| (p.id.name, p.candidate_version, p.update))
            .collect::<Vec<_>>()
    };
    let simulated =
        "(1/1) Upgrading scanelf@edge (1.3.9-r1 -> 1.3.11-r0)\nOK: 8 MiB in 16 packages\n";
    let expected = [
        (
            "busybox".to_owned(),
            Some("1.37.0-r12".to_owned()),
            UpdateAvailability::Current,
        ),
        (
            "scanelf".to_owned(),
            Some("1.3.11-r0".to_owned()),
            UpdateAvailability::Available,
        ),
    ];
    // A package world pins to a tagged repository ("scanelf@edge") updates
    // under its own name.
    let tagged = Script::new(&[
        ("apk list --installed", installed_lines.as_str()),
        (
            "apk upgrade --simulate --force-missing-repositories",
            simulated,
        ),
    ]);
    assert_eq!(updates(&tagged), expected);
    // apk before 2.12 doesn't know --force-missing-repositories; it's asked
    // again without it.
    let old = Script::new(&[
        ("apk list --installed", installed_lines.as_str()),
        (
            "apk upgrade --simulate --force-missing-repositories",
            "exit 1\napk: unrecognized option: force-missing-repositories\n",
        ),
        ("apk upgrade --simulate", simulated),
    ]);
    assert_eq!(updates(&old), expected);
    // A world apk can't solve fails the simulation, and would fail every
    // update too: no row says whether it has one.
    let unsolvable = Script::new(&[
        ("apk list --installed", installed_lines.as_str()),
        (
            "apk upgrade --simulate",
            "exit 1\nERROR: unable to select packages:\n  nosuchpkg (no such package):\n",
        ),
    ]);
    assert!(updates(&unsolvable)
        .iter()
        .all(|(_, _, update)| *update == UpdateAvailability::Unknown));
    assert_eq!(unsolvable.calls.lock().unwrap().len(), 2);
}

#[test]
fn apk_doesnt_blame_an_update_on_a_repository_it_cant_reach() {
    let cancel = Cancellation::default();
    let id = |name: &str| PackageId {
        backend: "apk".into(),
        name: name.into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    };
    let mut apk = SystemManager::apk(Script::new(&[
        ("apk upgrade --update-cache -- zlib", "exit 99\nWARNING: updating and opening http://127.0.0.1:9/x/x86_64/APKINDEX.tar.gz: Connection refused\nERROR: Not continuing due to stale/unavailable repositories. Use --force-missing-repositories to continue.\n"),
        ("apk upgrade --update-cache -- musl", "exit 1\nERROR: musl-1.2.6-r0: BAD signature\n"),
        ("apk upgrade --update-cache -- jq", "exit 99\nERROR: Not continuing due to stale/unavailable repositories. Use --force-missing-repositories to continue.\n"),
        // apk before 2.14 skips the repository, so its refusal text with
        // another exit code is the update's own.
        ("apk upgrade --update-cache -- curl", "exit 1\nERROR: Not continuing due to stale/unavailable repositories.\n"),
        ("apk upgrade --update-cache -- xz", &format!("exit 99\nWARNING: opening https://example.invalid/\x1b[31m{}/APKINDEX.tar.gz: Connection refused\nERROR: Not continuing due to stale/unavailable repositories.\n", "a".repeat(400))),
    ]));
    let error = apk
        .execute(&Operation::Upgrade(id("zlib")), &cancel, &mut |_| {})
        .unwrap_err();
    assert_eq!(
        error,
        EngineError::Execution(ExecutionError::Unreachable(
            "updating and opening http://127.0.0.1:9/x/x86_64/APKINDEX.tar.gz: Connection refused"
                .into()
        ))
    );
    assert!(!error.blames_change());
    // Without a line that names the repository, apk's refusal says it.
    assert_eq!(
        apk.execute(&Operation::Upgrade(id("jq")), &cancel, &mut |_| {}),
        Err(EngineError::Execution(ExecutionError::Unreachable(
            "Not continuing due to stale/unavailable repositories.".into()
        )))
    );
    // A line apk printed is one line of plain text, at most 300 characters.
    let Err(EngineError::Execution(ExecutionError::Unreachable(line))) =
        apk.execute(&Operation::Upgrade(id("xz")), &cancel, &mut |_| {})
    else {
        panic!("xz wasn't refused for its repository");
    };
    assert!(
        line.starts_with("opening https://example.invalid/ [31maaa"),
        "{line}"
    );
    assert!(!line.chars().any(char::is_control), "{line}");
    assert_eq!(line.chars().count(), 301);
    assert!(line.ends_with('…'));
    // Any other failure is the update's own.
    for name in ["musl", "curl"] {
        let error = apk
            .execute(&Operation::Upgrade(id(name)), &cancel, &mut |_| {})
            .unwrap_err();
        assert!(error.blames_change(), "{name}: {error:?}");
    }
}

#[test]
fn xbps_reads_with_xbps_query_and_writes_with_install_and_remove() {
    let cancel = Cancellation::default();
    let script = Script::new(&[
        ("xbps-query -l", "ii acl-2.4.0_1                      Access Control List filesystem support\nii jq-1.8.2_1                       Command-line JSON processor\n"),
        ("xbps-install -Mun", "acl-2.4.1_1 update aarch64 https://repo-default.voidlinux.org/current/aarch64 6112808 2556855\njq-1.8.2_1 install aarch64 https://repo 1 1\n"),
        ("xbps-query -Rs jq", "[-] ijq-1.4.0_1                        Interactive jq tool for the terminal\n[*] jq-1.8.2_1                         Command-line JSON processor\n"),
        ("xbps-remove", ""),
        ("xbps-install -Syu", ""),
    ]);
    let mut xbps = SystemManager::xbps(script.clone());
    let installed = xbps.installed(&cancel).unwrap();
    assert_eq!(installed[0].id.name, "acl");
    assert_eq!(
        installed[0].summary,
        "Access Control List filesystem support"
    );
    assert_eq!(installed[0].candidate_version.as_deref(), Some("2.4.1_1"));
    assert_eq!(installed[1].update, UpdateAvailability::Current);
    let found = xbps.search("jq", &cancel).unwrap();
    assert_eq!(
        found.iter().map(|p| p.id.name.as_str()).collect::<Vec<_>>(),
        ["ijq", "jq"]
    );
    xbps.execute(
        &Operation::Remove(installed[1].id.clone()),
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    xbps.execute(
        &Operation::Upgrade(installed[0].id.clone()),
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let calls = script.calls.lock().unwrap().clone();
    assert!(
        calls.contains(&"xbps-remove -y jq (write)".into()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&"xbps-install -Syu acl (write)".into()),
        "{calls:?}"
    );
}

#[test]
fn macports_keeps_variants_and_lists_only_active_ports() {
    let cancel = Cancellation::default();
    let script = Script::new(&[
        (
            "port -q installed",
            "  xz @5.8.1_0 (active)\n  xz @5.6.3_0\n  wget @1.25.0_0+ssl (active)\n",
        ),
        (
            "port -q outdated",
            "xz                             5.8.1_0 < 5.8.2_0\n",
        ),
        (
            "port search --name --line wget",
            "wget\t1.25.0\tnet www\tinternet file retriever\nNo match for wgetx found\n",
        ),
        ("port -N", ""),
    ]);
    let mut ports = SystemManager::macports(script.clone());
    let installed = ports.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2, "inactive versions are not rows");
    assert_eq!(installed[0].installed_version.as_deref(), Some("5.8.1_0"));
    assert_eq!(installed[0].candidate_version.as_deref(), Some("5.8.2_0"));
    assert_eq!(
        installed[1].installed_version.as_deref(),
        Some("1.25.0_0+ssl")
    );
    let found = ports.search("wget", &cancel).unwrap();
    assert_eq!(found[0].summary, "internet file retriever");
    ports
        .execute(
            &Operation::UpgradeAll {
                backend: "macports".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(script
        .calls
        .lock()
        .unwrap()
        .contains(&"port -N upgrade outdated (write)".into()));
}

#[test]
fn pacman_details_after_a_lookup_reuse_its_rows_until_a_change() {
    let cancel = Cancellation::default();
    let script = Script::new(&[
        // pacman marks an older installed version in its search rows.
        (
            "pacman -Ss tool",
            "extra/tool 2.0-1 [installed: 1.0-1]\n    A tool\n",
        ),
        ("pacman -Q", "tool 1.0-1\n"),
        ("pacman -Qmq", "exit 1"),
        ("pacman -Rns", ""),
    ]);
    let calls = || script.calls.lock().unwrap().len();
    let mut pacman = Pacman::pacman(script.clone());
    let found = pacman.lookup("tool", &cancel).unwrap();
    let id = found[0].id.clone();
    let after_lookup = calls();
    // `pkd info`: the lookup's row answers, with the installed version merged.
    let details = pacman.details(&id, &cancel).unwrap();
    assert_eq!(calls(), after_lookup);
    assert_eq!(details.package, found[0]);
    assert_eq!(details.package.installed_version.as_deref(), Some("1.0-1"));
    assert_eq!(details.description, "A tool");
    // Read once: asking again searches again.
    pacman.details(&id, &cancel).unwrap();
    let searched = calls() - after_lookup;
    assert!(searched > 0);
    // A change clears what the lookup read.
    pacman.lookup("tool", &cancel).unwrap();
    pacman
        .execute(&Operation::Remove(id.clone()), &cancel, &mut |_| {})
        .unwrap();
    let before = calls();
    pacman.details(&id, &cancel).unwrap();
    assert_eq!(calls() - before, searched);
    // A failed lookup leaves nothing behind either.
    pacman.lookup("tool", &cancel).unwrap();
    assert!(pacman.lookup("-bad", &cancel).is_err());
    let before = calls();
    pacman.details(&id, &cancel).unwrap();
    assert_eq!(calls() - before, searched);
}

#[test]
fn pacman_leaves_aur_packages_to_the_aur_source() {
    let cancel = Cancellation::default();
    let script = Script::new(&[
        ("pacman -Q", "bash 5.3-1\nyay 12.0.0-1\n"),
        ("pacman -Qmq", "yay\n"),
    ]);
    let mut pacman = Pacman::pacman(script.clone());
    let names: Vec<String> = pacman
        .installed(&cancel)
        .unwrap()
        .into_iter()
        .map(|p| p.id.name)
        .collect();
    assert_eq!(names, ["bash"]);
    // pacman -Q exits 1 when no package is foreign: every row stays Pacman's.
    let none = Script::new(&[
        ("pacman -Q", "bash 5.3-1\nyay 12.0.0-1\n"),
        ("pacman -Qmq", "exit 1"),
    ]);
    assert_eq!(Pacman::pacman(none).installed(&cancel).unwrap().len(), 2);
    // Without synced databases every package looks foreign; keep them all.
    let unsynced = Script::new(&[
        ("pacman -Q", "bash 5.3-1\nyay 12.0.0-1\n"),
        ("pacman -Qmq", "bash\nyay\n"),
    ]);
    assert_eq!(
        Pacman::pacman(unsynced).installed(&cancel).unwrap().len(),
        2
    );
}

#[test]
fn searches_with_several_words_ask_for_the_longest_and_keep_full_matches() {
    let cancel = Cancellation::default();
    let script = Script::new(&[(
        "pacman -Ss editor",
        "extra/kate 26.08-1\n    Advanced text editor\n\
         extra/text-editor 1.0-1\n    Plain\n\
         extra/vim 9.2-1\n    Vi editor improved\n",
    )]);
    let mut pacman = Pacman::pacman(script.clone());
    let names: Vec<_> = pacman
        .search("text editor", &cancel)
        .unwrap()
        .into_iter()
        .map(|p| p.id.name)
        .collect();
    // The name or the description has every word, separators ignored.
    assert_eq!(names, ["kate", "text-editor"]);
    assert_eq!(*script.calls.lock().unwrap(), ["pacman -Ss editor"]);
    // Words that can't be package names, or none at all, are refused.
    for query in ["text e/ditor", "a;b c", " - ", "-text editor"] {
        assert!(
            matches!(
                pacman.search(query, &cancel),
                Err(EngineError::InvalidResponse { .. })
            ),
            "{query}"
        );
    }
}

#[test]
fn pacman_detects_and_searches_with_one_command_each() {
    let cancel = Cancellation::default();
    let script = Script::new(&[
        ("pacman -Q", "bash 5.3-1\nyay 12.0.0-1\n"),
        (
            "pacman -Ss edit",
            "extra/ed 1.22-1\n    A line editor\n\
             extra/kate 26.08-1 (kde-applications kde-utilities) [installed]\n    Advanced editor\n\
             extra/vim 9.2-1 [installed: 9.1-1]\n    Vi Improved\n",
        ),
    ]);
    let mut pacman = Pacman::pacman(script.clone());
    assert_eq!(pacman.detect(&cancel).unwrap(), Availability::Available);
    let rows: Vec<_> = pacman
        .search("edit", &cancel)
        .unwrap()
        .into_iter()
        .map(|p| (p.id.name, p.installed_version, p.candidate_version))
        .collect();
    assert_eq!(
        rows,
        [
            ("ed".into(), None, Some("1.22-1".into())),
            (
                "kate".into(),
                Some("26.08-1".into()),
                Some("26.08-1".into())
            ),
            ("vim".into(), Some("9.1-1".into()), Some("9.2-1".into())),
        ]
    );
    // Neither asks for foreign packages, and search needs no installed list.
    assert_eq!(
        *script.calls.lock().unwrap(),
        ["pacman -Q", "pacman -Ss edit"]
    );
    // pacman -Ss exits 1 when nothing matches: no rows, not a failure.
    let none = Script::new(&[("pacman -Ss", "exit 1")]);
    assert!(Pacman::pacman(none)
        .search("missing", &cancel)
        .unwrap()
        .is_empty());
    let broken = Script::new(&[("pacman -Ss", "exit 2")]);
    assert!(matches!(
        Pacman::pacman(broken).search("missing", &cancel),
        Err(EngineError::Execution(ExecutionError::Failed(_)))
    ));
}

#[test]
fn dnf_leaves_out_updates_versionlock_holds() {
    let cancel = Cancellation::default();
    let upgrades = "dnf -C --quiet repoquery --upgrades";
    let installed = "dnf --quiet repoquery --latest-limit 1 --installed";
    let check = "dnf -C --quiet check-update";
    // dnf 4's repoquery lists curl-minimal although versionlock holds it.
    let listed = "curl-minimal|x86_64|7.76.1-40.el9_8.9\n\nglibc-common|x86_64|2.34-284.el9_8.4\n\nlibcurl-minimal|x86_64|7.76.1-40.el9_8.9\n\nglibc-minimal-langpack-with-a-long-name|x86_64|2.34-284.el9_8.4\n";
    let rows = "curl-minimal|x86_64|7.76.1-40.el9_8.8|URL tool\nglibc-common|x86_64|2.34-284.el9_8.3|Common\nlibcurl-minimal|x86_64|7.76.1-40.el9_8.8|URL library\nglibc-minimal-langpack-with-a-long-name|x86_64|2.34-284.el9_8.3|Langpack\n";
    let updates = |check_update: &str| {
        let script = Script::new(&[(upgrades, listed), (installed, rows), (check, check_update)]);
        Dnf::dnf(script)
            .installed(&cancel)
            .unwrap()
            .into_iter()
            .map(|p| (p.id.name, p.update))
            .collect::<Vec<_>>()
    };
    let [available, current] = [UpdateAvailability::Available, UpdateAvailability::Current];
    // dnf 4 wraps a long name onto its own line. What an update obsoletes
    // (curl-minimal here) isn't an update.
    assert_eq!(
        updates("exit 100\n\nglibc-common.x86_64                        2.34-284.el9_8.4              baseos\nglibc-minimal-langpack-with-a-long-name.x86_64\n                                           2.34-284.el9_8.4              baseos\nlibcurl-minimal.x86_64                     7.76.1-40.el9_8.9              baseos\nObsoleting Packages\ncurl-full.x86_64                           7.76.1-40.el9_8.9              baseos\n    curl-minimal.x86_64                    7.76.1-40.el9_8.8              @System\n"),
        [
            ("curl-minimal".into(), current.clone()),
            ("glibc-common".into(), available.clone()),
            ("libcurl-minimal".into(), available.clone()),
            ("glibc-minimal-langpack-with-a-long-name".into(), available.clone()),
        ]
    );
    // dnf 5 has a heading and one space between columns.
    assert_eq!(
        updates("exit 100\nUpgrades\ncurl-minimal.x86_64 7.76.1-40.el9_8.9 updates\n")
            .into_iter()
            .filter(|(_, update)| *update == available)
            .count(),
        1
    );
    // Exit 0: every update is held back.
    assert!(updates("").into_iter().all(|(_, update)| update == current));
    // When check-update can't tell, the listing stays as repoquery has it.
    assert!(updates("exit 1")
        .into_iter()
        .all(|(_, update)| update == available));
}

#[test]
fn dnf_searches_names_containing_the_query_from_cached_metadata() {
    let cancel = Cancellation::default();
    let format =
        "--latest-limit 1 --queryformat %{name}|%{arch}|%{version}-%{release}|%{summary}\n";
    let search = format!("dnf -C --quiet repoquery {format} *vim*");
    let script = Script::new(&[
        (
            search.as_str(),
            "neovim|aarch64|0.12-1|Vim fork\nvim-enhanced|aarch64|9.2-1|Vim\n",
        ),
        (
            "dnf --quiet repoquery --latest-limit 1 --installed",
            "vim-enhanced|aarch64|9.1-1|Vim\n",
        ),
    ]);
    let rows: Vec<_> = Dnf::dnf(script.clone())
        .search("vim", &cancel)
        .unwrap()
        .into_iter()
        .map(|p| (p.id.name, p.installed_version))
        .collect();
    assert_eq!(
        rows,
        [
            ("neovim".into(), None),
            ("vim-enhanced".into(), Some("9.1-1".into()))
        ]
    );
    assert!(script.calls.lock().unwrap().contains(&search));
    // Without a metadata cache, cache-only mode fails; DNF then fetches it.
    let uncached = Script::new(&[
        (search.as_str(), "exit 1"),
        (
            &format!("dnf --quiet repoquery {format} *vim*"),
            "vim-enhanced|aarch64|9.2-1|Vim\n",
        ),
        ("dnf --quiet repoquery --latest-limit 1 --installed", ""),
    ]);
    assert_eq!(
        Dnf::dnf(uncached.clone()).search("vim", &cancel).unwrap()[0]
            .id
            .name,
        "vim-enhanced"
    );
    assert_eq!(uncached.calls.lock().unwrap().len(), 3);
    // A missing DNF is not retried.
    let calls = Arc::new(Mutex::new(0));
    struct Missing(Arc<Mutex<usize>>);
    impl Transport for Missing {
        fn system_manager(
            &self,
            executable: &str,
            _: &[OsString],
            _: &Cancellation,
            _: bool,
        ) -> Result<Completion, ExecutionError> {
            *self.0.lock().unwrap() += 1;
            Err(ExecutionError::Disabled(format!("{executable} not found")))
        }
    }
    assert!(matches!(
        Dnf::dnf(Missing(calls.clone())).search("vim", &cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
    // Search and installed run concurrently; neither is retried when DNF is missing.
    assert_eq!(*calls.lock().unwrap(), 2);
}
