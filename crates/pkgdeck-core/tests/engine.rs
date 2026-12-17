use pkgdeck_core::{
    engine::*,
    host::{Authorization, Host, Runtime},
    package::*,
    process::{Cancellation, ExecutionError},
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

const ALL: &[Capability] = &[
    Capability::Search,
    Capability::Details,
    Capability::Installed,
    Capability::Install,
    Capability::Remove,
    Capability::Refresh,
    Capability::Upgrade,
];
const ALL_WITH_CLEAN: &[Capability] = &[
    Capability::Search,
    Capability::Details,
    Capability::Installed,
    Capability::Install,
    Capability::Remove,
    Capability::Refresh,
    Capability::Upgrade,
    Capability::Clean,
];
fn id(backend: &str) -> PackageId {
    PackageId {
        backend: backend.into(),
        name: "fixture-tool".into(),
        architecture: "x86_64".into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    }
}
fn package(id: PackageId) -> Package {
    Package {
        display_name: "Synthetic tool".into(),
        summary: "Fixture only".into(),
        id,
        installed_version: None,
        candidate_version: Some("1.0".into()),
        update: UpdateAvailability::Unknown,
        icon: None,
        component_ids: vec![],
        homepages: vec![],
        adopt_with: None,
        waiting_until: None,
    }
}
fn selector() -> Selector {
    Selector {
        name: "fixture-tool".into(),
        backend: None,
        architecture: None,
        scope: None,
    }
}
#[derive(Clone, Copy)]
enum Fault {
    None,
    Unavailable,
    Detect,
    Query,
    WrongIdentity,
    Duplicate,
    MissingInstalled,
    WrongDetails,
    Details,
    CancelDetect,
    Write,
    CancelWrite,
}
struct Synthetic {
    name: String,
    capabilities: &'static [Capability],
    packages: BTreeMap<PackageId, Package>,
    fault: Fault,
    calls: Arc<AtomicUsize>,
}
impl Synthetic {
    fn new(name: &str, fault: Fault) -> Self {
        let package = package(id(name));
        Self {
            name: name.into(),
            capabilities: ALL,
            packages: [(package.id.clone(), package)].into(),
            fault,
            calls: Arc::default(),
        }
    }
}
impl Backend for Synthetic {
    fn id(&self) -> &str {
        &self.name
    }
    fn capabilities(&self) -> &[Capability] {
        self.capabilities
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        match self.fault {
            Fault::Unavailable => Ok(Availability::Unavailable(
                "synthetic executable missing".into(),
            )),
            Fault::Detect => Err(ExecutionError::TimedOut.into()),
            Fault::CancelDetect => {
                cancel.cancel();
                Ok(Availability::Available)
            }
            _ => Ok(Availability::Available),
        }
    }
    fn search(&mut self, query: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        if matches!(self.fault, Fault::Query) {
            return Err(ExecutionError::Io("synthetic read failure".into()).into());
        }
        let mut packages: Vec<_> = self
            .packages
            .values()
            .filter(|p| p.id.name.contains(query))
            .cloned()
            .collect();
        if !packages.is_empty() {
            match self.fault {
                Fault::WrongIdentity => packages[0].id.backend = "foreign".into(),
                Fault::Duplicate => packages.push(packages[0].clone()),
                _ => (),
            }
        }
        Ok(packages)
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(self
            .search("", cancel)?
            .into_iter()
            .filter(|p| {
                p.installed_version.is_some() || matches!(self.fault, Fault::MissingInstalled)
            })
            .collect())
    }
    fn details(&mut self, id: &PackageId, _: &Cancellation) -> Result<PackageDetails, EngineError> {
        if matches!(self.fault, Fault::Details) {
            return Err(EngineError::NotFound);
        }
        let mut package = self.packages.get(id).ok_or(EngineError::NotFound)?.clone();
        if matches!(self.fault, Fault::WrongDetails) {
            package.id.scope = Scope::User { uid: 1234 };
        }
        Ok(PackageDetails {
            package,
            description: "Synthetic package details".into(),
            homepage: Some("https://example.invalid/fixture".into()),
            dependencies: vec!["fixture-runtime".into()],
            data: None,
        })
    }
    fn execute(
        &mut self,
        operation: &Operation,
        cancel: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        progress(Progress::Message("Preparing synthetic operation".into()));
        if matches!(self.fault, Fault::Write) {
            return Err(ExecutionError::LockBusy.into());
        }
        match operation {
            Operation::Refresh { .. } => {
                for package in self.packages.values_mut() {
                    package.candidate_version = Some("2.0".into());
                    package.update = UpdateAvailability::Available;
                }
            }
            Operation::Install(id) | Operation::Upgrade(id) => {
                let package = self.packages.get_mut(id).ok_or(EngineError::NotFound)?;
                package.installed_version = package.candidate_version.clone();
                package.update = UpdateAvailability::Current;
            }
            Operation::UpgradeAll { backend } => {
                if backend != self.id() {
                    return Err(EngineError::NotFound);
                }
                for package in self.packages.values_mut() {
                    package.installed_version = package.candidate_version.clone();
                    package.update = UpdateAvailability::Current;
                }
            }
            Operation::Remove(id) => {
                let package = self.packages.get_mut(id).ok_or(EngineError::NotFound)?;
                package.installed_version = None;
                package.update = UpdateAvailability::Unknown;
            }
            Operation::Clean(_) => return Err(self.unsupported(Capability::Clean)),
        }
        progress(Progress::Transfer {
            completed: 1,
            total: Some(1),
        });
        if matches!(self.fault, Fault::CancelWrite) {
            cancel.cancel();
        }
        Ok(OperationOutcome {
            cancellation_deferred: cancel.requested(),
        })
    }
}
fn engine(fault: Fault) -> Engine {
    let mut engine = Engine::default();
    engine.register(Synthetic::new("synthetic", fault)).unwrap();
    engine
}

struct Cleaner;
impl Backend for Cleaner {
    fn id(&self) -> &str {
        "cleaner"
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Clean]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn cleanup(&mut self, _: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        Ok(vec![CleanupItem {
            id: CleanupId {
                backend: "cleaner".into(),
                key: "orphans".into(),
            },
            kind: CleanupKind::OrphanDependencies,
            title: "Synthetic orphans".into(),
            summary: "One synthetic dependency".into(),
            preview: "synthetic-runtime".into(),
            bytes: None,
            restorable: false,
        }])
    }
    fn execute(
        &mut self,
        operation: &Operation,
        _: &Cancellation,
        _: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        match operation {
            Operation::Clean(id) if id.backend == "cleaner" && id.key == "orphans" => {
                Ok(OperationOutcome::default())
            }
            _ => Err(EngineError::NotFound),
        }
    }
}

struct BrokenCleaner {
    name: &'static str,
    result: Result<Vec<CleanupItem>, EngineError>,
}
impl Backend for BrokenCleaner {
    fn id(&self) -> &str {
        self.name
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Clean]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn cleanup(&mut self, _: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        self.result.clone()
    }
}

fn cleanup_item(backend: &str, key: &str, title: &str) -> CleanupItem {
    CleanupItem {
        id: CleanupId {
            backend: backend.into(),
            key: key.into(),
        },
        kind: CleanupKind::PackageCache,
        title: title.into(),
        summary: "Synthetic cache".into(),
        preview: "/tmp/synthetic-cache".into(),
        bytes: None,
        restorable: false,
    }
}

#[test]
fn cleanup_discovery_omits_unsupported_sources() {
    let mut engine = engine(Fault::None);
    engine.register(Cleaner).unwrap();
    let cancel = Cancellation::default();
    let report = engine.cleanup(&cancel);
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.items[0].id.key, "orphans");
    assert!(report.failures.is_empty());
    assert!(engine
        .execute(
            &Operation::Clean(report.items[0].id.clone()),
            &cancel,
            &mut |_| {}
        )
        .is_ok());
}

#[test]
fn sources_that_only_clean_stay_out_of_package_lists() {
    let mut engine = engine(Fault::None);
    engine.register(Cleaner).unwrap();
    let cancel = Cancellation::default();
    for report in [
        engine.installed(&cancel),
        engine.search("synthetic", &cancel),
    ] {
        assert!(
            report
                .failures
                .iter()
                .all(|failure| failure.backend != "cleaner"),
            "{:?}",
            report.failures
        );
        assert!(report
            .packages
            .iter()
            .all(|package| package.id.backend != "cleaner"));
    }
    // Still there to clean after the lists.
    assert_eq!(engine.cleanup(&cancel).items.len(), 1);
}

#[test]
fn cleanup_rejects_invalid_plans_and_preserves_backend_failures() {
    for (name, result) in [
        (
            "foreign",
            Ok(vec![cleanup_item("other", "cache", "Foreign cache")]),
        ),
        (
            "duplicate",
            Ok(vec![
                cleanup_item("duplicate", "cache", "Cache"),
                cleanup_item("duplicate", "cache", "Cache again"),
            ]),
        ),
        ("incomplete", Ok(vec![cleanup_item("incomplete", "", "")])),
        ("failed", Err(ExecutionError::TimedOut.into())),
    ] {
        let mut engine = Engine::default();
        engine
            .register(BrokenCleaner { name, result })
            .expect("unique synthetic backend");
        let report = engine.cleanup(&Cancellation::default());
        assert!(report.items.is_empty());
        assert_eq!(report.failures.len(), 1);
        if name == "failed" {
            assert_eq!(
                report.failures[0].error,
                EngineError::Execution(ExecutionError::TimedOut)
            );
        } else {
            assert!(matches!(
                report.failures[0].error,
                EngineError::InvalidResponse { .. }
            ));
        }
    }
}

#[test]
fn lifecycle_keeps_refresh_separate_from_upgrade_and_emits_ordered_events() {
    let mut engine = engine(Fault::None);
    let cancel = Cancellation::default();
    assert_eq!(
        engine.discover(&cancel)[0].availability,
        Ok(Availability::Available)
    );
    let report = engine.search("fixture", &cancel);
    assert!(report.failures.is_empty());
    let selected = report.select(&selector()).unwrap();
    assert_eq!(selected, id("synthetic"));
    assert!(engine.installed(&cancel).packages.is_empty());
    assert_eq!(
        engine.details(&selected, &cancel).unwrap().dependencies,
        ["fixture-runtime"]
    );
    let mut events = Vec::new();
    let install = Operation::Install(selected.clone());
    assert_eq!(
        engine.execute(&install, &cancel, &mut |e| events.push(e)),
        Ok(OperationOutcome::default())
    );
    assert_eq!(
        events,
        [
            Event::Started(install.clone()),
            Event::Progress {
                operation: install.clone(),
                progress: Progress::Message("Preparing synthetic operation".into())
            },
            Event::Progress {
                operation: install.clone(),
                progress: Progress::Transfer {
                    completed: 1,
                    total: Some(1)
                }
            },
            Event::Finished {
                operation: install,
                result: Ok(OperationOutcome::default())
            }
        ]
    );
    assert_eq!(
        engine.installed(&cancel).packages[0]
            .installed_version
            .as_deref(),
        Some("1.0")
    );
    engine
        .execute(
            &Operation::Refresh {
                backend: "synthetic".into(),
            },
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    let details = engine.details(&selected, &cancel).unwrap();
    assert_eq!(details.package.installed_version.as_deref(), Some("1.0"));
    assert_eq!(details.package.candidate_version.as_deref(), Some("2.0"));
    assert_eq!(details.package.update, UpdateAvailability::Available);
    engine
        .execute(&Operation::Upgrade(selected.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(
        engine.installed(&cancel).packages[0]
            .installed_version
            .as_deref(),
        Some("2.0")
    );
    engine
        .execute(&Operation::Remove(selected), &cancel, &mut |_| {})
        .unwrap();
    assert!(engine.installed(&cancel).packages.is_empty());
}

#[test]
fn matching_names_require_explicit_source_architecture_and_environment_selection() {
    let mut engine = engine(Fault::None);
    engine
        .register(Synthetic::new("other", Fault::None))
        .unwrap();
    let report = engine.search("fixture", &Cancellation::default());
    assert!(matches!(report.select(&selector()), Err(EngineError::Ambiguous(ids)) if ids.len()==2));
    let mut select = selector();
    select.backend = Some("synthetic".into());
    assert_eq!(report.select(&select).unwrap(), id("synthetic"));
    select.name = "Synthetic tool".into();
    assert_eq!(report.select(&select), Err(EngineError::NotFound));
    select.name = "fixture-tool".into();
    let mut variants = report;
    let mut arm = package(id("synthetic"));
    arm.id.architecture = "aarch64".into();
    let mut user = package(id("synthetic"));
    user.id.scope = Scope::User { uid: 42 };
    let mut environment = package(id("synthetic"));
    environment.id.scope = Scope::Environment {
        path: "/synthetic/venv".into(),
    };
    variants.packages.extend([arm, user, environment.clone()]);
    assert!(matches!(
        variants.select(&select),
        Err(EngineError::Ambiguous(_))
    ));
    select.architecture = Some("x86_64".into());
    select.scope = Some(environment.id.scope.clone());
    assert_eq!(variants.select(&select).unwrap(), environment.id);
    select.scope = Some(Scope::User { uid: 43 });
    assert_eq!(variants.select(&select), Err(EngineError::NotFound));
}

#[test]
fn unverified_registry_offers_never_make_a_confirmed_match_ambiguous() {
    let offer = |backend: &str| {
        let mut offer = package(id(backend));
        offer.candidate_version = None;
        offer
    };
    let report = |packages: Vec<Package>| PackageReport {
        packages,
        failures: vec![],
        successful_sources: vec![],
    };
    // A catalog package wins over registry guesses, which stay suggestions.
    let mixed = report(vec![package(id("apt")), offer("npm"), offer("cargo")]);
    assert!(matches!(
        mixed.select(&selector()),
        Err(EngineError::Ambiguous(ids)) if ids.len() == 3
    ));
    assert_eq!(
        mixed.select_confirmed(&selector(), true).unwrap(),
        id("apt")
    );
    assert_eq!(
        mixed.select_confirmed(&selector(), false).unwrap(),
        id("apt")
    );
    assert_eq!(mixed.offer_sources(&selector()), ["cargo", "npm"]);
    // Genuine ambiguity between confirmed packages stays ambiguous.
    let mut i386 = package(id("apt"));
    i386.id.architecture = "i386".into();
    let twins = report(vec![package(id("apt")), i386, offer("npm")]);
    assert!(matches!(
        twins.select_confirmed(&selector(), true),
        Err(EngineError::Ambiguous(ids)) if ids.len() == 2
    ));
    // Only guesses: one is a usable install target, several are not found.
    let single = report(vec![offer("npm")]);
    assert_eq!(
        single.select_confirmed(&selector(), true).unwrap(),
        id("npm")
    );
    assert_eq!(
        single.select_confirmed(&selector(), false),
        Err(EngineError::NotFound)
    );
    let guesses = report(vec![offer("npm"), offer("pipx"), offer("cargo")]);
    assert_eq!(
        guesses.select_confirmed(&selector(), true),
        Err(EngineError::NotFound)
    );
    assert_eq!(guesses.offer_sources(&selector()), ["cargo", "npm", "pipx"]);
    // A pinned source behaves exactly like select.
    let mut pinned = selector();
    pinned.backend = Some("npm".into());
    assert_eq!(guesses.select_confirmed(&pinned, false).unwrap(), id("npm"));
    // Failures still block a guess across an unseen source.
    let mut failed = report(vec![package(id("apt"))]);
    failed.failures.push(BackendFailure {
        backend: "flatpak".into(),
        error: EngineError::Cancelled,
    });
    assert!(matches!(
        failed.select_confirmed(&selector(), true),
        Err(EngineError::Incomplete(_))
    ));
}

#[test]
fn exact_lookups_only_ask_sources_that_can_have_the_name() {
    struct Picky(Synthetic);
    impl Backend for Picky {
        fn id(&self) -> &str {
            self.0.id()
        }
        fn capabilities(&self) -> &[Capability] {
            self.0.capabilities()
        }
        fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
            self.0.detect(cancel)
        }
        fn search(
            &mut self,
            query: &str,
            cancel: &Cancellation,
        ) -> Result<Vec<Package>, EngineError> {
            self.0.search(query, cancel)
        }
        fn may_have(&self, name: &str) -> bool {
            name.contains('.')
        }
    }
    let mut engine = engine(Fault::None);
    let picky = Synthetic::new("picky", Fault::None);
    let calls = picky.calls.clone();
    engine.register(Picky(picky)).unwrap();
    let cancel = Cancellation::default();
    let report = engine.lookup("fixture-tool", &cancel);
    assert_eq!(report.successful_sources, ["synthetic"]);
    assert!(report.failures.is_empty());
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let report = engine.lookup("fixture.tool", &cancel);
    assert_eq!(report.successful_sources, ["picky", "synthetic"]);
    assert!(calls.load(Ordering::Relaxed) > 0);
}

#[test]
fn exact_lookups_skip_sources_that_cannot_search() {
    // Like macOS Updates: it lists installed updates but holds no names.
    let mut engine = engine(Fault::None);
    let mut updates = Synthetic::new("updates", Fault::None);
    updates.capabilities = &[Capability::Installed, Capability::Upgrade];
    let calls = updates.calls.clone();
    engine.register(updates).unwrap();
    let cancel = Cancellation::default();
    for report in [
        engine.lookup("fixture-tool", &cancel),
        engine.lookup_for_mutation("fixture-tool", &cancel),
    ] {
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        assert_eq!(report.successful_sources, ["synthetic"]);
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0);
}

#[test]
fn only_removals_of_an_app_path_read_the_macos_inventory() {
    /// The macOS Applications inventory: it can only hold absolute app paths.
    struct Inventory(Synthetic);
    impl Backend for Inventory {
        fn id(&self) -> &str {
            self.0.id()
        }
        fn capabilities(&self) -> &[Capability] {
            self.0.capabilities()
        }
        fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
            self.0.detect(cancel)
        }
        fn search(
            &mut self,
            query: &str,
            cancel: &Cancellation,
        ) -> Result<Vec<Package>, EngineError> {
            self.0.search(query, cancel)
        }
        fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.0.installed(cancel)
        }
        fn may_have(&self, name: &str) -> bool {
            name.ends_with(".app")
        }
    }
    let app_path = "/Applications/Fixture.app";
    let mut app = package(id("macos-apps"));
    app.id.name = app_path.into();
    app.installed_version = Some("1.0".into());
    let mut inventory = Synthetic::new("macos-apps", Fault::None);
    inventory.packages = [(app.id.clone(), app.clone())].into();
    let calls = inventory.calls.clone();
    let mut tool = package(id("synthetic"));
    tool.installed_version = Some("1.0".into());
    let mut synthetic = Synthetic::new("synthetic", Fault::None);
    synthetic.packages = [(tool.id.clone(), tool.clone())].into();
    let mut engine = Engine::default();
    engine.register(Inventory(inventory)).unwrap();
    engine.register(synthetic).unwrap();
    let cancel = Cancellation::default();

    // Installs, upgrades and removals of other names never read it.
    let report = engine.installed_for_mutation(&cancel);
    assert_eq!(report.packages, [tool.clone()]);
    let report = engine.installed_for_removal("fixture-tool", &cancel);
    assert_eq!(report.packages, [tool.clone()]);
    assert_eq!(report.successful_sources, ["synthetic"]);
    let report = engine.lookup_for_mutation(app_path, &cancel);
    assert!(report.packages.is_empty());
    assert_eq!(report.successful_sources, ["synthetic"]);
    assert_eq!(calls.load(Ordering::Relaxed), 0);

    // Removing an app path finds it next to every other installed package,
    // sorted like any report, so a pinned or unpinned name can pick it.
    let report = engine.installed_for_removal(app_path, &cancel);
    assert!(calls.load(Ordering::Relaxed) > 0);
    assert_eq!(report.packages, [app.clone(), tool]);
    assert_eq!(report.successful_sources, ["synthetic", "macos-apps"]);
    assert!(report.failures.is_empty());
    let mut select = selector();
    select.name = app_path.into();
    assert_eq!(report.select(&select).unwrap(), app.id);

    // An inventory that can't be read blocks the removal it was asked for.
    let mut broken = Synthetic::new("macos-apps", Fault::Query);
    broken.packages.clear();
    let mut engine = Engine::default();
    engine.register(Inventory(broken)).unwrap();
    let report = engine.installed_for_removal(app_path, &cancel);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].backend, "macos-apps");
    assert!(matches!(
        report.select(&select),
        Err(EngineError::Incomplete(_))
    ));
}

#[test]
fn supports_reports_each_registered_capability() {
    let mut engine = engine(Fault::None);
    let mut limited = Synthetic::new("limited", Fault::None);
    limited.capabilities = &[Capability::Search, Capability::Upgrade];
    engine.register(limited).unwrap();
    assert!(engine.supports("synthetic", Capability::Remove));
    assert!(engine.supports("limited", Capability::Upgrade));
    assert!(!engine.supports("limited", Capability::Remove));
    assert!(!engine.supports("missing", Capability::Search));
}

#[test]
fn partial_queries_preserve_successes_but_cannot_resolve_unseen_ambiguity() {
    let mut engine = engine(Fault::Query);
    engine
        .register(Synthetic::new("working", Fault::None))
        .unwrap();
    let report = engine.search("fixture", &Cancellation::default());
    assert_eq!(report.packages.len(), 1);
    assert_eq!(report.failures.len(), 1);
    assert!(matches!(
        report.select(&selector()),
        Err(EngineError::Incomplete(_))
    ));
    let mut select = selector();
    select.backend = Some("working".into());
    assert_eq!(report.select(&select).unwrap(), id("working"));
    assert_eq!(engine.installed(&Cancellation::default()).failures.len(), 1);
}

#[test]
fn availability_errors_and_unsupported_capabilities_prevent_dispatch() {
    let cancel = Cancellation::default();
    for fault in [Fault::Unavailable, Fault::Detect] {
        let mut engine = engine(fault);
        assert_ne!(
            engine.discover(&cancel)[0].availability,
            Ok(Availability::Available)
        );
        assert_eq!(engine.search("fixture", &cancel).failures.len(), 1);
        assert!(engine
            .execute(&Operation::Install(id("synthetic")), &cancel, &mut |_| {})
            .is_err());
    }
    let mut engine = Engine::default();
    let mut backend = Synthetic::new("limited", Fault::None);
    backend.capabilities = &[Capability::Search];
    engine.register(backend).unwrap();
    assert!(matches!(
        engine.details(&id("limited"), &cancel),
        Err(EngineError::Unsupported {
            capability: Capability::Details,
            ..
        })
    ));
    assert!(matches!(
        engine.execute(&Operation::Remove(id("limited")), &cancel, &mut |_| {}),
        Err(EngineError::Unsupported {
            capability: Capability::Remove,
            ..
        })
    ));
    assert!(matches!(
        engine.register(Synthetic::new("limited", Fault::None)),
        Err(EngineError::DuplicateBackend(_))
    ));
    assert!(matches!(
        engine.details(&id("missing"), &cancel),
        Err(EngineError::UnknownBackend(_))
    ));
}

#[test]
fn malformed_backend_responses_are_not_exposed_as_valid_packages() {
    for fault in [Fault::WrongIdentity, Fault::Duplicate] {
        let report = engine(fault).search("fixture", &Cancellation::default());
        assert!(report.packages.is_empty());
        assert!(matches!(
            report.failures[0].error,
            EngineError::InvalidResponse { .. }
        ));
    }
    assert!(matches!(
        engine(Fault::MissingInstalled)
            .installed(&Cancellation::default())
            .failures[0]
            .error,
        EngineError::InvalidResponse { .. }
    ));
    assert!(matches!(
        engine(Fault::WrongDetails).details(&id("synthetic"), &Cancellation::default()),
        Err(EngineError::InvalidResponse { .. })
    ));
    assert_eq!(
        engine(Fault::Details).details(&id("synthetic"), &Cancellation::default()),
        Err(EngineError::NotFound)
    );
}

#[test]
fn best_effort_batches_keep_successes_and_emit_terminal_failure_events() {
    let mut engine = engine(Fault::Write);
    engine
        .register(Synthetic::new("working", Fault::None))
        .unwrap();
    let operations = [
        Operation::Install(id("synthetic")),
        Operation::Install(id("working")),
        Operation::Refresh {
            backend: "missing".into(),
        },
    ];
    let mut events = Vec::new();
    let results = engine.execute_batch(&operations, &Cancellation::default(), &mut |e| {
        events.push(e)
    });
    assert_eq!(results[0], Err(ExecutionError::LockBusy.into()));
    assert!(results[1].is_ok());
    assert!(matches!(results[2], Err(EngineError::UnknownBackend(_))));
    let finished: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Finished { operation, result } => Some((operation.clone(), result.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(finished.len(), results.len());
    for (operation, result) in operations.iter().zip(&results) {
        assert!(
            finished
                .iter()
                .any(|(op, res)| op == operation && res == result),
            "missing terminal event for {operation:?}"
        );
    }
    assert_eq!(engine.installed(&Cancellation::default()).packages.len(), 1);
}

#[test]
fn cancellation_stops_pending_work_without_relabeling_completed_writes() {
    let mut engine = engine(Fault::CancelWrite);
    let cancel = Cancellation::default();
    let operations = [
        Operation::Install(id("synthetic")),
        Operation::Remove(id("synthetic")),
    ];
    let mut events = Vec::new();
    let result = engine.execute_batch(&operations, &cancel, &mut |e| events.push(e));
    assert_eq!(
        result,
        [
            Ok(OperationOutcome {
                cancellation_deferred: true
            }),
            Err(EngineError::Cancelled)
        ]
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Finished { .. }))
            .count(),
        2
    );
    assert_eq!(
        engine.discover(&cancel)[0].availability,
        Err(EngineError::Cancelled)
    );
    assert_eq!(
        engine.search("", &cancel).failures[0].error,
        EngineError::Cancelled
    );
    assert_eq!(engine.installed(&Cancellation::default()).packages.len(), 1);
    let mut engine = Engine::default();
    let backend = Synthetic::new("during-detect", Fault::CancelDetect);
    let calls = backend.calls.clone();
    engine.register(backend).unwrap();
    assert_eq!(
        engine.execute(
            &Operation::Install(id("during-detect")),
            &Cancellation::default(),
            &mut |_| {}
        ),
        Err(EngineError::Cancelled)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

struct Defaults;
impl Backend for Defaults {
    fn id(&self) -> &str {
        "defaults"
    }
    fn capabilities(&self) -> &[Capability] {
        ALL_WITH_CLEAN
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
}
#[test]
fn unimplemented_backend_methods_explicitly_report_unsupported() {
    let mut engine = Engine::default();
    engine.register(Defaults).unwrap();
    let cancel = Cancellation::default();
    assert!(matches!(
        engine.search("", &cancel).failures[0].error,
        EngineError::Unsupported {
            capability: Capability::Search,
            ..
        }
    ));
    assert!(matches!(
        engine.installed(&cancel).failures[0].error,
        EngineError::Unsupported {
            capability: Capability::Installed,
            ..
        }
    ));
    assert!(matches!(
        engine.details(&id("defaults"), &cancel),
        Err(EngineError::Unsupported {
            capability: Capability::Details,
            ..
        })
    ));
    assert!(matches!(
        engine.execute(&Operation::Upgrade(id("defaults")), &cancel, &mut |_| {}),
        Err(EngineError::Unsupported {
            capability: Capability::Upgrade,
            ..
        })
    ));
    let cleanup = engine.cleanup(&cancel);
    assert!(cleanup.items.is_empty());
    assert!(matches!(
        cleanup.failures.as_slice(),
        [BackendFailure {
            backend,
            error: EngineError::Unsupported {
                capability: Capability::Clean,
                ..
            }
        }] if backend == "defaults"
    ));
    assert!(matches!(
        engine.execute(
            &Operation::Clean(CleanupId {
                backend: "defaults".into(),
                key: "missing".into(),
            }),
            &cancel,
            &mut |_| {}
        ),
        Err(EngineError::Unsupported {
            capability: Capability::Clean,
            ..
        })
    ));
}

#[test]
fn errors_keep_typed_execution_causes_and_useful_diagnostics() {
    use std::error::Error;
    assert_eq!(
        EngineError::from(ExecutionError::Cancelled),
        EngineError::Cancelled
    );
    let wrapped = EngineError::from(ExecutionError::AuthorizationDenied);
    assert!(wrapped.source().is_some());
    for error in [
        EngineError::UnknownBackend("fixture".into()),
        EngineError::DuplicateBackend("fixture".into()),
        EngineError::Unavailable {
            backend: "fixture".into(),
            reason: "missing".into(),
        },
        EngineError::Unsupported {
            backend: "fixture".into(),
            capability: Capability::Search,
        },
        EngineError::InvalidResponse {
            backend: "fixture".into(),
            reason: "wrong identity".into(),
        },
        EngineError::NotFound,
        EngineError::Ambiguous(vec![id("one"), id("two")]),
        EngineError::Incomplete(vec![]),
        EngineError::Cancelled,
        wrapped,
    ] {
        assert!(!error.to_string().is_empty());
    }
    assert!(EngineError::NotFound.source().is_none());
}

#[test]
fn details_reuse_skips_detection_for_warm_engines() {
    let cancel = Cancellation::default();
    // No detect() call happens before details_reuse: a broken detector would
    // fail here if the engine re-validated availability.
    let mut broken = Engine::default();
    broken
        .register(Synthetic::new("synthetic", Fault::Detect))
        .unwrap();
    assert!(matches!(
        broken.details_reuse(&id("synthetic"), &cancel),
        Ok(details) if details.package.id == id("synthetic")
    ));
    // Unknown backends, missing capabilities, wrong identities, and prior
    // cancellation still report precisely.
    let mut ready = engine(Fault::None);
    assert_eq!(
        ready.details_reuse(&id("missing"), &cancel),
        Err(EngineError::UnknownBackend("missing".into()))
    );
    let mut bare = Engine::default();
    bare.register(Defaults).unwrap();
    assert!(matches!(
        bare.details_reuse(&id("defaults"), &cancel),
        Err(EngineError::Unsupported { .. })
    ));
    let mut wrong = engine(Fault::WrongDetails);
    assert!(matches!(
        wrong.details_reuse(&id("synthetic"), &cancel),
        Err(EngineError::InvalidResponse { .. })
    ));
    let missing = PackageId {
        backend: "synthetic".into(),
        ..id("synthetic")
    };
    let mut missing_id = missing.clone();
    missing_id.name = "absent".into();
    assert_eq!(
        engine(Fault::None).details_reuse(&missing_id, &cancel),
        Err(EngineError::NotFound)
    );
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(
        engine(Fault::None).details_reuse(&id("synthetic"), &cancelled),
        Err(EngineError::Cancelled)
    );
}

#[test]
fn partial_backend_inventory_keeps_rows_and_errors_in_sync_and_streaming_queries() {
    struct Partial;
    impl Backend for Partial {
        fn id(&self) -> &str {
            "partial"
        }
        fn capabilities(&self) -> &[Capability] {
            ALL
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            let mut p = package(id(self.id()));
            p.installed_version = Some("1.0".into());
            Ok(vec![p])
        }
        fn search(&mut self, _: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.installed(cancel)
        }
        fn query_errors(&self) -> Vec<EngineError> {
            vec![EngineError::InvalidResponse {
                backend: self.id().into(),
                reason: "skipped folder /Applications/Restricted: permission denied".into(),
            }]
        }
    }
    let mut engine = Engine::default();
    engine.register(Partial).unwrap();
    let cancel = Cancellation::default();
    let report = engine.installed(&cancel);
    assert_eq!(report.packages.len(), 1);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].backend, "partial");
    assert!(report.successful_sources.is_empty());
    assert!(matches!(
        report.select(&selector()),
        Err(EngineError::Incomplete(_))
    ));
    let mut emitted = Vec::new();
    assert_eq!(
        engine.installed_stream(&cancel, &mut |p| emitted.push(p)),
        report
    );
    assert_eq!(emitted, vec![report.clone()]);
    assert_eq!(engine.search("fixture", &cancel), report);
    assert_eq!(
        engine.search_stream("fixture", &cancel, &mut |_| {}),
        report
    );
}

#[test]
fn streaming_reports_cumulative_partials_equal_to_the_sync_query() {
    let cancel = Cancellation::default();
    let mut live = Engine::default();
    live.register(Synthetic::new("one", Fault::None)).unwrap();
    live.register(Synthetic::new("two", Fault::Query)).unwrap();
    // Every source asked answers once, as a success or a failure.
    assert_eq!(live.source_ids(), ["one", "two"]);
    let mut partials = vec![];
    let final_report = live.search_stream("fixture", &cancel, &mut |partial| {
        assert!(partial.packages.windows(2).all(|w| w[0].id <= w[1].id));
        partials.push(partial);
    });
    // One emission per backend. Reports are cumulative, so a failure
    // reappears in later partials; assert on membership, never on sums.
    assert_eq!(partials.len(), 2);
    for partial in &partials {
        assert!(partial.failures.iter().all(|f| f.backend == "two"));
    }
    assert_eq!(final_report.failures.len(), 1);
    assert_eq!(final_report.successful_sources, ["one"]);
    assert_eq!(partials.last().unwrap(), &final_report);
    // The terminal emission matches a synchronous query on the same state.
    assert_eq!(live.search("fixture", &cancel), final_report);
    // Cancellation surfaces per backend like the synchronous query.
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let mut dead = Engine::default();
    dead.register(Synthetic::new("one", Fault::None)).unwrap();
    let mut seen = 0;
    dead.search_stream("fixture", &cancelled, &mut |_| seen += 1);
    assert_eq!(seen, 1);
    // The engine reassembles itself and stays usable afterwards.
    let report = dead.search("fixture", &Cancellation::default());
    assert!(report.failures.is_empty());

    // Detection can cancel before a query starts. The cancellation is
    // preserved as a backend failure rather than being mistaken for an empty
    // successful report.
    let cancelled = Cancellation::default();
    let mut detecting = Engine::default();
    detecting
        .register(Synthetic::new("cancel-detect", Fault::CancelDetect))
        .unwrap();
    let report = detecting.search("fixture", &cancelled);
    assert!(matches!(
        report.failures.as_slice(),
        [BackendFailure {
            error: EngineError::Cancelled,
            ..
        }]
    ));
}

#[test]
fn installed_stream_reports_cumulative_partials_equal_to_the_sync_query() {
    let cancel = Cancellation::default();
    let mut live = Engine::default();
    live.register(Synthetic::new("one", Fault::None)).unwrap();
    live.register(Synthetic::new("two", Fault::Query)).unwrap();
    let mut partials = vec![];
    let final_report = live.installed_stream(&cancel, &mut |partial| {
        assert!(partial.packages.windows(2).all(|w| w[0].id <= w[1].id));
        partials.push(partial);
    });
    // One emission per backend. Reports are cumulative, so a failure
    // reappears in later partials; assert on membership, never on sums.
    assert_eq!(partials.len(), 2);
    for partial in &partials {
        assert!(partial.failures.iter().all(|f| f.backend == "two"));
    }
    assert_eq!(final_report.failures.len(), 1);
    assert_eq!(partials.last().unwrap(), &final_report);
    // The terminal emission matches a synchronous query on the same state.
    assert_eq!(live.installed(&cancel), final_report);
}

#[test]
fn an_update_check_stream_keeps_installed_rows_and_source_failures() {
    let mut ready = Synthetic::new("update-stream-fixture", Fault::None);
    for item in ready.packages.values_mut() {
        item.installed_version = Some("1.0".into());
    }
    let mut engine = Engine::default();
    engine
        .register(ready)
        .expect("register the available fixture");
    engine
        .register(Synthetic::new("update-stream-broken", Fault::Query))
        .expect("register the failing fixture");
    let mut emitted = Vec::new();
    let cancel = Cancellation::default();
    let report = engine.installed_for_updates_stream(&cancel, &mut |row| emitted.push(row));
    assert_eq!(emitted.len(), 2);
    assert_eq!(emitted.last(), Some(&report));
    assert_eq!(report.packages.len(), 1);
    assert_eq!(report.packages[0].id.backend, "update-stream-fixture");
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].backend, "update-stream-broken");
    assert_eq!(engine.installed_for_updates(&cancel), report);
}

#[test]
fn cleanup_revalidates_confirmed_preview_before_writing() {
    let mut engine = Engine::default();
    engine.register(Cleaner).unwrap();
    let cancel = Cancellation::default();
    let mut plan = engine.cleanup(&cancel).items.remove(0);
    let operation = Operation::Clean(plan.id.clone());
    plan.preview = "a different previously confirmed target".into();
    engine.remember_cleanup_plan(plan);
    let mut events = Vec::new();
    assert!(matches!(
        engine.execute(&operation, &cancel, &mut |event| events.push(event)),
        Err(EngineError::Refused {
            refusal: Refusal::CleanupChanged,
            ..
        })
    ));
    assert_eq!(events.len(), 2);
    let plan = engine.cleanup(&cancel).items.remove(0);
    assert!(engine
        .execute(&Operation::Clean(plan.id), &cancel, &mut |_| {})
        .is_ok());
    // A used confirmation cannot be replayed without a new preview.
    assert!(matches!(
        engine.execute(&operation, &cancel, &mut |_| {}),
        Err(EngineError::Refused {
            refusal: Refusal::CleanupChanged,
            ..
        })
    ));
}

#[test]
fn a_reviewed_cleanup_that_is_gone_already_counts_as_done() {
    let mut engine = Engine::default();
    engine
        .register(BrokenCleaner {
            name: "gone",
            result: Ok(vec![]),
        })
        .unwrap();
    let cancel = Cancellation::default();
    let reviewed = cleanup_item("gone", "cache", "Synthetic cache");
    let operation = Operation::Clean(reviewed.id.clone());
    engine.remember_cleanup_plan(reviewed);
    let mut events = Vec::new();
    assert!(engine
        .execute(&operation, &cancel, &mut |event| events.push(event))
        .is_ok());
    assert!(events.iter().any(|event| matches!(
        event,
        Event::Progress {
            progress: Progress::Message(text),
            ..
        } if text == "Already clean."
    )));
    // With no review to go by, a task that isn't there isn't found.
    assert!(matches!(
        engine.execute(&operation, &cancel, &mut |_| {}),
        Err(EngineError::NotFound)
    ));
}

#[test]
fn confirmed_batch_rejects_a_stale_cleanup_and_runs_the_rest() {
    let mut engine = engine(Fault::None);
    engine.register(Cleaner).unwrap();
    let cancel = Cancellation::default();
    let mut reviewed = engine.cleanup(&cancel).items.remove(0);
    let cleanup = Operation::Clean(reviewed.id.clone());
    reviewed.preview = "stale synthetic preview".into();
    engine.remember_cleanup_plan(reviewed);
    engine.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let operations = [
        Operation::Refresh {
            backend: "synthetic".into(),
        },
        cleanup,
    ];
    let mut events = Vec::new();
    let outcomes = engine.execute_batch(&operations, &cancel, &mut |event| events.push(event));
    // The refresh was checked and still runs; the stale cleanup never starts.
    assert!(outcomes[0].is_ok(), "{:?}", outcomes[0]);
    assert!(matches!(
        &outcomes[1],
        Err(EngineError::Refused {
            refusal: Refusal::CleanupChanged,
            ..
        })
    ));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Started(_)))
            .count(),
        2
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Finished { .. }))
            .count(),
        2
    );
    assert!(!events.iter().any(|event| matches!(
        event,
        Event::Progress { operation, .. } if *operation == operations[1]
    )));
}

#[test]
fn batch_rejects_upgrade_without_backend_apt_preview() {
    let cancel = Cancellation::default();
    let mut engine = Engine::default();
    engine.register(Synthetic::new("apt", Fault::None)).unwrap();
    assert!(matches!(
        engine.plan_apt_upgrade(&cancel),
        Err(EngineError::Unsupported { .. })
    ));
    engine.remember_apt_upgrade_plan(AptUpgradePlan {
        preview: "synthetic reviewed transaction".into(),
        upgrades: vec!["synthetic".into()],
        installs: vec![],
        removals: vec![],
    });
    engine.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let results = engine.execute_batch(
        &[Operation::UpgradeAll {
            backend: "apt".into(),
        }],
        &cancel,
        &mut |_| {},
    );
    assert!(matches!(&results[0], Err(EngineError::Unsupported { .. })));
}

struct ChangingPreview {
    calls: usize,
    wrong_target: bool,
}
impl Backend for ChangingPreview {
    fn id(&self) -> &str {
        "plan"
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Install]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn operation_plan(
        &mut self,
        operation: &Operation,
        _: &Cancellation,
    ) -> Result<Option<TransactionPlan>, EngineError> {
        self.calls += 1;
        let operation = if self.wrong_target {
            Operation::Install(PackageId {
                name: "different".into(),
                ..id("plan")
            })
        } else {
            operation.clone()
        };
        Ok(Some(TransactionPlan {
            operation,
            native_preview: format!("synthetic plan {}", self.calls),
            changes: vec![],
            download_bytes: None,
            disk_bytes: None,
            restart_required: None,
            adopts: None,
        }))
    }
}

#[test]
fn batch_rejects_a_changed_or_misdirected_native_preview() {
    let cancel = Cancellation::default();
    let operation = Operation::Install(id("plan"));
    let mut wrong = Engine::default();
    wrong
        .register(ChangingPreview {
            calls: 0,
            wrong_target: true,
        })
        .unwrap();
    assert!(matches!(
        wrong.plan_operation(&operation, &cancel),
        Err(EngineError::InvalidResponse { .. })
    ));

    let mut changed = Engine::default();
    changed
        .register(ChangingPreview {
            calls: 0,
            wrong_target: false,
        })
        .unwrap();
    let reviewed = changed
        .plan_operation(&operation, &cancel)
        .unwrap()
        .unwrap();
    changed.remember_operation_plan(reviewed);
    changed.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let results = changed.execute_batch(&[operation], &cancel, &mut |_| {});
    assert!(matches!(
        &results[0],
        Err(EngineError::Refused {
            refusal: Refusal::PlanChanged,
            ..
        })
    ));
}

#[derive(Clone, Copy)]
enum GroupResult {
    Missing,
    Failed,
    Succeeded,
}
struct AptGroupScenario(GroupResult);
struct MissingAptGroup;
impl Backend for MissingAptGroup {
    fn id(&self) -> &str {
        "apt"
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Install]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
}
impl Backend for AptGroupScenario {
    fn id(&self) -> &str {
        "apt"
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Install]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn execute_group(
        &mut self,
        operations: &[Operation],
        _: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Option<Result<Vec<OperationOutcome>, EngineError>> {
        assert_eq!(operations.len(), 2);
        match self.0 {
            GroupResult::Missing => unreachable!("missing handler uses the default method"),
            GroupResult::Failed => Some(Err(ExecutionError::LockBusy.into())),
            GroupResult::Succeeded => {
                progress(Progress::Message("synthetic grouped install".into()));
                Some(Ok(vec![OperationOutcome::default(); operations.len()]))
            }
        }
    }
}

#[test]
fn exact_apt_group_reports_missing_failed_and_successful_native_transactions() {
    let selected = ["first", "second"].map(|name| {
        Operation::Install(PackageId {
            backend: "apt".into(),
            name: name.into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        })
    });
    for scenario in [
        GroupResult::Missing,
        GroupResult::Failed,
        GroupResult::Succeeded,
    ] {
        let mut engine = Engine::default();
        if matches!(scenario, GroupResult::Missing) {
            engine.register(MissingAptGroup).unwrap();
        } else {
            engine.register(AptGroupScenario(scenario)).unwrap();
        }
        engine
            .register(Synthetic::new("synthetic", Fault::None))
            .unwrap();
        engine.enable_batch_authorization(
            Host::new(Runtime::Native, Default::default()),
            Authorization::Polkit,
        );
        let operations = [
            selected[0].clone(),
            selected[1].clone(),
            Operation::Refresh {
                backend: "synthetic".into(),
            },
        ];
        let mut events = Vec::new();
        let outcomes = engine.execute_batch(&operations, &Cancellation::default(), &mut |event| {
            events.push(event)
        });
        assert_eq!(outcomes.len(), 3);
        assert_eq!(
            outcomes[0].is_ok(),
            matches!(scenario, GroupResult::Succeeded)
        );
        assert_eq!(
            outcomes[1].is_ok(),
            matches!(scenario, GroupResult::Succeeded)
        );
        assert!(outcomes[2].is_ok());
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Finished { .. }))
                .count(),
            3
        );
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Progress { operation, .. } if operation == &selected[0]))
                .count(),
            if matches!(scenario, GroupResult::Succeeded) {
                3
            } else {
                2
            }
        );
    }
}

/// pacman, counting the transactions it's asked for and their size.
#[derive(Default)]
struct PacmanGroup {
    transactions: Arc<std::sync::Mutex<Vec<usize>>>,
    lockstep_calls: Arc<AtomicUsize>,
}
impl Backend for PacmanGroup {
    fn id(&self) -> &str {
        "pacman"
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Upgrade]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn execute(
        &mut self,
        _: &Operation,
        _: &Cancellation,
        _: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        self.transactions.lock().unwrap().push(1);
        Ok(OperationOutcome::default())
    }
    fn execute_group(
        &mut self,
        operations: &[Operation],
        _: &Cancellation,
        _: &mut dyn FnMut(Progress),
    ) -> Option<Result<Vec<OperationOutcome>, EngineError>> {
        self.transactions.lock().unwrap().push(operations.len());
        Some(Ok(vec![OperationOutcome::default(); operations.len()]))
    }
    /// systemd-sysvcompat needs the systemd it was built with.
    fn lockstep(
        &mut self,
        operations: &[Operation],
        _: &Cancellation,
    ) -> Result<Vec<Operation>, EngineError> {
        self.lockstep_calls.fetch_add(1, Ordering::Relaxed);
        let has = |name: &str| {
            operations
                .iter()
                .any(|operation| matches!(operation, Operation::Upgrade(id) if id.name == name))
        };
        Ok(if has("systemd") && !has("systemd-sysvcompat") {
            vec![pacman_update("systemd-sysvcompat")]
        } else {
            vec![]
        })
    }
}
fn pacman_update(name: &str) -> Operation {
    Operation::Upgrade(PackageId {
        backend: "pacman".into(),
        name: name.into(),
        architecture: "x86_64".into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    })
}

#[test]
fn pacman_updates_in_a_batch_run_as_one_transaction() {
    let update = |name: &str| {
        Operation::Upgrade(PackageId {
            backend: "pacman".into(),
            name: name.into(),
            architecture: "x86_64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        })
    };
    let transactions = std::sync::Arc::default();
    let mut engine = Engine::default();
    engine
        .register(PacmanGroup {
            transactions: Arc::clone(&transactions),
            ..PacmanGroup::default()
        })
        .unwrap();
    engine
        .register(Synthetic::new("synthetic", Fault::None))
        .unwrap();
    engine.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let operations = [
        update("systemd"),
        update("systemd-libs"),
        update("systemd-sysvcompat"),
        Operation::Refresh {
            backend: "synthetic".into(),
        },
        update("zlib"),
    ];
    let mut finished = 0;
    let outcomes = engine.execute_batch(&operations, &Cancellation::default(), &mut |event| {
        finished += usize::from(matches!(event, Event::Finished { .. }));
    });
    assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
    assert_eq!(finished, operations.len());
    // The three together, then the one after another source on its own.
    assert_eq!(*transactions.lock().unwrap(), [3, 1]);
}

#[test]
fn an_update_brings_along_what_needs_the_version_it_replaces() {
    let transactions = std::sync::Arc::default();
    let mut engine = Engine::default();
    engine
        .register(PacmanGroup {
            transactions: Arc::clone(&transactions),
            ..PacmanGroup::default()
        })
        .unwrap();
    engine
        .register(Synthetic::new("synthetic", Fault::None))
        .unwrap();
    engine.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let refresh = Operation::Refresh {
        backend: "synthetic".into(),
    };
    let operations = [pacman_update("systemd"), refresh.clone()];
    let cancel = Cancellation::default();
    // A review can list it.
    assert_eq!(
        engine.with_lockstep(&operations, &cancel),
        [
            pacman_update("systemd"),
            pacman_update("systemd-sysvcompat"),
            refresh
        ]
    );
    // Run without that review, it joins the transaction but has no result
    // or events of its own.
    let mut events = vec![];
    let outcomes = engine.execute_batch(&operations, &cancel, &mut |event| events.push(event));
    assert_eq!(outcomes.len(), 2);
    assert!(outcomes.iter().all(Result::is_ok), "{outcomes:?}");
    assert_eq!(*transactions.lock().unwrap(), [2]);
    let joined = pacman_update("systemd-sysvcompat");
    assert!(!events.iter().any(|event| match event {
        Event::Started(operation)
        | Event::Progress { operation, .. }
        | Event::Finished { operation, .. } => *operation == joined,
    }));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Finished { .. }))
            .count(),
        2
    );
    // One update on its own brings it along too.
    transactions.lock().unwrap().clear();
    let mut finished = vec![];
    let outcome = engine.execute(&operations[0], &cancel, &mut |event| {
        if let Event::Finished { operation, .. } = event {
            finished.push(operation);
        }
    });
    assert!(outcome.is_ok());
    assert_eq!(finished, [pacman_update("systemd")]);
    assert_eq!(*transactions.lock().unwrap(), [2]);
    // Listed already, it runs once.
    transactions.lock().unwrap().clear();
    let listed = engine.with_lockstep(&operations, &cancel);
    assert_eq!(engine.execute_batch(&listed, &cancel, &mut |_| {}).len(), 3);
    assert_eq!(*transactions.lock().unwrap(), [2]);
}

#[test]
fn a_single_upgrade_without_partners_checks_the_plan_once() {
    let group = PacmanGroup::default();
    let lockstep = Arc::clone(&group.lockstep_calls);
    let transactions = Arc::clone(&group.transactions);
    let mut engine = Engine::default();
    engine.register(group).expect("register pacman fixture");
    let operation = pacman_update("zlib");
    let mut events = Vec::new();
    engine
        .execute(&operation, &Cancellation::default(), &mut |event| {
            events.push(event)
        })
        .expect("run the one change");
    assert_eq!(lockstep.load(Ordering::Relaxed), 1);
    assert_eq!(*transactions.lock().expect("recorded transactions"), [1]);
    assert_eq!(
        events,
        [
            Event::Started(operation.clone()),
            Event::Finished {
                operation,
                result: Ok(OperationOutcome::default())
            },
        ]
    );
}

#[test]
fn a_single_reviewed_upgrade_does_not_run_a_batch_preflight() {
    struct Reviewed(Arc<AtomicUsize>);
    impl Backend for Reviewed {
        fn id(&self) -> &str {
            "reviewed-fixture"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Upgrade]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn operation_plan(
            &mut self,
            operation: &Operation,
            _: &Cancellation,
        ) -> Result<Option<TransactionPlan>, EngineError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Some(TransactionPlan {
                operation: operation.clone(),
                native_preview: "the reviewed fixture".into(),
                changes: vec![],
                download_bytes: None,
                disk_bytes: None,
                restart_required: None,
                adopts: None,
            }))
        }
        fn execute(
            &mut self,
            _: &Operation,
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<OperationOutcome, EngineError> {
            Ok(OperationOutcome::default())
        }
    }

    let checks = Arc::new(AtomicUsize::new(0));
    let mut engine = Engine::default();
    engine
        .register(Reviewed(Arc::clone(&checks)))
        .expect("register the reviewed fixture");
    // This backend has no privileged commands. Its review never needs a helper.
    engine.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let operation = Operation::Upgrade(id("reviewed-fixture"));
    let cancel = Cancellation::default();
    let plan = engine
        .plan_operation(&operation, &cancel)
        .expect("preview the upgrade")
        .expect("the fixture has a native plan");
    assert_eq!(checks.load(Ordering::Relaxed), 1);
    engine.remember_operation_plan(plan);
    assert_eq!(
        engine.execute(&operation, &cancel, &mut |_| {}),
        Ok(OperationOutcome::default())
    );
    assert_eq!(
        checks.load(Ordering::Relaxed),
        2,
        "the direct write checks the preview once"
    );
}

#[test]
fn joining_updates_do_not_repeat_an_explicit_or_previously_joined_update() {
    let mut engine = Engine::default();
    engine
        .register(PacmanGroup::default())
        .expect("register pacman fixture");
    let update = pacman_update("systemd");
    let partner = pacman_update("systemd-sysvcompat");
    let unrelated = Operation::Refresh {
        backend: "fixture".into(),
    };
    let explicit = [update.clone(), unrelated.clone(), partner.clone()];
    let inferred = [update.clone(), unrelated.clone(), update.clone()];
    let cancel = Cancellation::default();
    assert_eq!(engine.with_lockstep(&explicit, &cancel), explicit);
    assert_eq!(
        engine.with_lockstep(&inferred, &cancel),
        [update.clone(), partner, unrelated, update]
    );
}

#[test]
fn cancelling_at_the_authorization_boundary_stops_every_batch_write() {
    let mut engine = Engine::default();
    engine.register(MissingAptGroup).unwrap();
    engine
        .register(Synthetic::new("synthetic", Fault::None))
        .unwrap();
    engine.enable_batch_authorization(
        Host::new(Runtime::Native, Default::default()),
        Authorization::Polkit,
    );
    let operations = [
        Operation::Install(PackageId {
            backend: "apt".into(),
            name: "fixture-tool".into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        }),
        Operation::Refresh {
            backend: "synthetic".into(),
        },
    ];
    let cancel = Cancellation::default();
    let mut events = Vec::new();
    let results = engine.execute_batch(&operations, &cancel, &mut |event| {
        if matches!(&event, Event::Progress { progress: Progress::Message(message), .. } if message.starts_with("Authorizing system changes")) {
            cancel.cancel();
        }
        events.push(event);
    });
    assert_eq!(results, vec![Err(EngineError::Cancelled); 2]);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Finished { .. }))
            .count(),
        2
    );
    assert!(
        matches!(events.first(), Some(Event::Started(operation)) if operation == &operations[0])
    );
}

/// A source that may be missing: counts its probes and index refreshes.
struct Maybe {
    name: &'static str,
    status: Result<Availability, EngineError>,
    capabilities: &'static [Capability],
    detects: Arc<AtomicUsize>,
    refreshes: Arc<AtomicUsize>,
}
impl Maybe {
    fn new(name: &'static str, status: Result<Availability, EngineError>) -> Self {
        Self {
            name,
            status,
            capabilities: ALL_WITH_CLEAN,
            detects: Arc::default(),
            refreshes: Arc::default(),
        }
    }
    fn present(name: &'static str) -> Self {
        Self::new(name, Ok(Availability::Available))
    }
    fn missing(name: &'static str) -> Self {
        Self::new(name, Ok(Availability::Unavailable("not installed".into())))
    }
    fn broken(name: &'static str) -> Self {
        Self::new(name, Err(ExecutionError::TimedOut.into()))
    }
    fn row(&self) -> Package {
        let mut row = package(id(self.name));
        row.installed_version = Some("1.0".into());
        row
    }
}
impl Backend for Maybe {
    fn id(&self) -> &str {
        self.name
    }
    fn capabilities(&self) -> &[Capability] {
        self.capabilities
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        self.detects.fetch_add(1, Ordering::Relaxed);
        self.status.clone()
    }
    fn has_update_index(&self) -> bool {
        true
    }
    fn refresh_update_index(&mut self, _: &Cancellation) -> Result<(), EngineError> {
        self.refreshes.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    fn search(&mut self, _: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(vec![self.row()])
    }
    fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        Ok(vec![self.row()])
    }
    fn details(&mut self, _: &PackageId, _: &Cancellation) -> Result<PackageDetails, EngineError> {
        Ok(PackageDetails {
            package: self.row(),
            description: String::new(),
            homepage: None,
            dependencies: vec![],
            data: None,
        })
    }
    fn cleanup(&mut self, _: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        Ok(vec![cleanup_item(self.name, "cache", "Synthetic cache")])
    }
}

/// An engine of optional sources: one present, one missing, one whose
/// probe fails. Returns the probe counters in that order.
fn optional_engine() -> (Engine, [Arc<AtomicUsize>; 3]) {
    let mut engine = Engine::default();
    let sources = [
        Maybe::present("present"),
        Maybe::missing("missing"),
        Maybe::broken("broken"),
    ];
    let detects = sources.each_ref().map(|source| source.detects.clone());
    for source in sources {
        engine.register_optional(Box::new(source)).unwrap();
    }
    (engine, detects)
}
fn probes(detects: &[Arc<AtomicUsize>; 3]) -> [usize; 3] {
    detects
        .each_ref()
        .map(|count| count.load(Ordering::Relaxed))
}
fn failed(failures: &[BackendFailure]) -> Vec<&str> {
    failures
        .iter()
        .map(|failure| failure.backend.as_str())
        .collect()
}

#[test]
fn optional_sources_detect_in_their_own_query_and_remember_it() {
    let cancel = Cancellation::default();
    let (mut engine, detects) = optional_engine();
    assert_eq!(probes(&detects), [0, 0, 0]);
    // A missing source is neither a failure nor a source that answered; a
    // failing probe is still reported.
    let report = engine.search("fixture", &cancel);
    assert_eq!(report.successful_sources, ["present"]);
    assert_eq!(failed(&report.failures), ["broken"]);
    assert_eq!(report.packages.len(), 1);
    assert_eq!(probes(&detects), [1, 1, 1]);
    // Later queries on the same engine reuse what detection learned. A
    // failed probe runs again.
    let installed = engine.installed(&cancel);
    assert_eq!(installed.successful_sources, ["present"]);
    assert_eq!(failed(&installed.failures), ["broken"]);
    assert_eq!(probes(&detects), [1, 1, 2]);
    let lookup = engine.lookup("fixture-tool", &cancel);
    assert_eq!(lookup.successful_sources, ["present"]);
    assert_eq!(probes(&detects), [1, 1, 3]);
}

#[test]
fn optional_sources_stream_without_a_trace_when_missing() {
    let cancel = Cancellation::default();
    let (mut engine, detects) = optional_engine();
    let mut partials = Vec::new();
    let report = engine.search_stream("fixture", &cancel, &mut |partial| partials.push(partial));
    // Only the present and broken sources answer.
    assert_eq!(partials.len(), 2);
    assert_eq!(partials.last(), Some(&report));
    assert_eq!(report.successful_sources, ["present"]);
    assert_eq!(failed(&report.failures), ["broken"]);
    // Every backend returns to the engine and keeps what it learned.
    let mut again = Vec::new();
    let report = engine.installed_stream(&cancel, &mut |partial| again.push(partial));
    assert_eq!(again.len(), 2);
    assert_eq!(report.successful_sources, ["present"]);
    assert_eq!(probes(&detects), [1, 1, 2]);
    assert_eq!(
        engine.search("fixture", &cancel).successful_sources,
        ["present"]
    );
    assert_eq!(probes(&detects), [1, 1, 3]);
}

#[test]
fn optional_sources_found_missing_are_not_listed_or_acted_on() {
    let cancel = Cancellation::default();
    let (mut engine, detects) = optional_engine();
    let listed: Vec<_> = engine
        .discover(&cancel)
        .into_iter()
        .map(|source| source.backend)
        .collect();
    assert_eq!(listed, ["broken", "present"]);
    // Discovery's outcome serves the next query.
    assert_eq!(engine.installed(&cancel).successful_sources, ["present"]);
    assert_eq!(probes(&detects), [1, 1, 2]);
    // A missing source reads as unknown, as if it was never registered.
    assert_eq!(
        engine.details(&id("missing"), &cancel),
        Err(EngineError::UnknownBackend("missing".into()))
    );
    assert_eq!(
        engine.details_reuse(&id("missing"), &cancel),
        Err(EngineError::UnknownBackend("missing".into()))
    );
    assert_eq!(
        engine.details(&id("broken"), &cancel),
        Err(ExecutionError::TimedOut.into())
    );
    // Acting on a source checks it again first.
    assert!(engine.details(&id("present"), &cancel).is_ok());
    assert_eq!(probes(&detects), [2, 2, 3]);
    assert!(engine.details_reuse(&id("present"), &cancel).is_ok());
    let mut bare = Engine::default();
    let mut search_only = Maybe::present("present");
    search_only.capabilities = &[Capability::Search];
    bare.register_optional(Box::new(search_only)).unwrap();
    assert!(matches!(
        bare.details(&id("present"), &cancel),
        Err(EngineError::Unsupported { .. })
    ));
    // Before any query has found it, a warm reuse doesn't trust it.
    let (mut cold, _) = optional_engine();
    assert_eq!(
        cold.details_reuse(&id("present"), &cancel),
        Err(EngineError::UnknownBackend("present".into()))
    );
    assert_eq!(
        cold.register_optional(Box::new(Maybe::present("present"))),
        Err(EngineError::DuplicateBackend("present".into()))
    );
}

#[test]
fn optional_sources_found_missing_skip_cleanup_and_index_refreshes() {
    let cancel = Cancellation::default();
    let (mut engine, detects) = optional_engine();
    let report = engine.cleanup(&cancel);
    let items: Vec<_> = report
        .items
        .iter()
        .map(|item| item.id.backend.as_str())
        .collect();
    assert_eq!(items, ["present"]);
    assert_eq!(failed(&report.failures), ["broken"]);
    // Cleanup remembers detection too.
    engine.cleanup(&cancel);
    assert_eq!(probes(&detects), [1, 1, 2]);

    let (mut engine, detects) = optional_engine();
    let mut refreshed = Maybe::present("refreshed");
    let refreshes = refreshed.refreshes.clone();
    refreshed.capabilities = &[Capability::Installed];
    engine.register_optional(Box::new(refreshed)).unwrap();
    let failures = engine.refresh_update_indexes(&[], &cancel);
    assert_eq!(failed(&failures), ["broken"]);
    assert_eq!(refreshes.load(Ordering::Relaxed), 1);
    engine.refresh_update_indexes(&[], &cancel);
    assert_eq!(probes(&detects), [1, 1, 2]);

    // Cancelling before detection can tell keeps optional sources quiet;
    // only a source known to be present reports it was cancelled.
    let cancelled = Cancellation::default();
    cancelled.cancel();
    let (mut engine, _) = optional_engine();
    assert!(engine.cleanup(&cancelled).failures.is_empty());
    assert!(engine.refresh_update_indexes(&[], &cancelled).is_empty());
    engine.search("fixture", &cancel);
    let report = engine.cleanup(&cancelled);
    assert_eq!(failed(&report.failures), ["present"]);
    assert_eq!(report.failures[0].error, EngineError::Cancelled);
    let failures = engine.refresh_update_indexes(&[], &cancelled);
    assert_eq!(failed(&failures), ["present"]);
    assert_eq!(failures[0].error, EngineError::Cancelled);
}

#[test]
fn optional_sources_stay_quiet_when_cancelled_before_detection() {
    let cancel = Cancellation::default();
    cancel.cancel();
    let (mut engine, detects) = optional_engine();
    let report = engine.search("fixture", &cancel);
    assert!(report.failures.is_empty());
    assert!(report.successful_sources.is_empty());
    let mut partials = Vec::new();
    let report = engine.installed_stream(&cancel, &mut |partial| partials.push(partial));
    assert!(partials.is_empty());
    assert!(report.failures.is_empty());
    assert_eq!(probes(&detects), [0, 0, 0]);

    // Once detection found a source, a cancelled query reports it, both
    // directly and streamed, while the missing and unknown ones stay quiet.
    let (mut engine, _) = optional_engine();
    engine.search("fixture", &Cancellation::default());
    assert_eq!(
        failed(&engine.search("fixture", &cancel).failures),
        ["present"]
    );
    let report = engine.installed_stream(&cancel, &mut |_| {});
    assert_eq!(failed(&report.failures), ["present"]);
    assert_eq!(report.failures[0].error, EngineError::Cancelled);
    // Every backend went back to the engine.
    assert_eq!(
        engine
            .search("fixture", &Cancellation::default())
            .successful_sources,
        ["present"]
    );
}

/// Changes in flight, the most there ever were, and who started each.
struct Meetings {
    wait_for: usize,
    state: std::sync::Mutex<(usize, usize, Vec<&'static str>)>,
    runner: std::sync::Mutex<Option<std::thread::ThreadId>>,
    ready: std::sync::Condvar,
}
impl Meetings {
    fn new(wait_for: usize) -> Self {
        Self {
            wait_for,
            state: Default::default(),
            runner: Default::default(),
            ready: Default::default(),
        }
    }
}
struct Meeting(&'static str, Arc<Meetings>);
impl Backend for Meeting {
    fn id(&self) -> &str {
        self.0
    }
    fn capabilities(&self) -> &[Capability] {
        &[Capability::Refresh]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn execute(
        &mut self,
        _: &Operation,
        _: &Cancellation,
        _: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        let meetings = &self.1;
        *meetings.runner.lock().expect("record the fixture thread") =
            Some(std::thread::current().id());
        let mut state = meetings.state.lock().unwrap();
        state.0 += 1;
        state.1 = state.1.max(state.0);
        state.2.push(self.0);
        meetings.ready.notify_all();
        // Use a bounded wait so a regression that runs changes one at a
        // time fails an assertion instead of hanging the fixture.
        let (mut state, _) = meetings
            .ready
            .wait_timeout_while(state, std::time::Duration::from_secs(10), |state| {
                state.2.len() < meetings.wait_for
            })
            .unwrap();
        state.0 -= 1;
        Ok(OperationOutcome::default())
    }
}

#[test]
fn different_managers_change_at_once_and_each_one_in_order() {
    let meetings = Arc::new(Meetings::new(6));
    let mut engine = Engine::default();
    let backends = [
        "apt",
        "homebrew",
        "flatpak",
        "homebrew-cask",
        "snap",
        "cargo",
        "npm",
        "pip",
    ];
    for backend in backends {
        engine
            .register(Meeting(backend, Arc::clone(&meetings)))
            .unwrap();
    }
    let operations = backends.map(|backend| Operation::Refresh {
        backend: backend.into(),
    });
    let mut events = vec![];
    let outcomes = engine.execute_batch(&operations, &Cancellation::default(), &mut |event| {
        events.push(event);
    });
    assert_eq!(outcomes, vec![Ok(OperationOutcome::default()); 8]);
    let (_, most, mut started) = std::mem::take(&mut *meetings.state.lock().unwrap());
    // Six lanes at a time. Homebrew's two share one lock, so they share a
    // lane and go one after the other, like pip goes once a lane is free.
    assert_eq!(most, 6);
    started[..6].sort_unstable();
    started[6..].sort_unstable();
    assert_eq!(
        started,
        [
            "apt",
            "cargo",
            "flatpak",
            "homebrew",
            "npm",
            "snap",
            "homebrew-cask",
            "pip",
        ]
    );
    // Every change starts, then finishes.
    for operation in &operations {
        let at = |finished: bool| {
            events.iter().position(|event| match event {
                Event::Started(started) => !finished && started == operation,
                Event::Finished {
                    operation: done, ..
                } => finished && done == operation,
                _ => false,
            })
        };
        assert!(at(false).unwrap() < at(true).unwrap(), "{operation:?}");
    }
    // The managers come back to the engine once their lanes end.
    for backend in backends {
        assert!(engine.supports(backend, Capability::Refresh), "{backend}");
    }
}

#[test]
fn two_independent_managers_still_run_in_parallel() {
    let meetings = Arc::new(Meetings::new(2));
    let mut engine = Engine::default();
    // These two names have separate manager locks. Unknown names share
    // the fallback lane, so they would not exercise the worker pool.
    let backends = ["apt", "flatpak"];
    for backend in backends {
        engine
            .register(Meeting(backend, Arc::clone(&meetings)))
            .expect("register the fake manager");
    }
    let operations = backends.map(|backend| Operation::Refresh {
        backend: backend.into(),
    });
    let outcomes = engine.execute_batch(&operations, &Cancellation::default(), &mut |_| {});
    assert_eq!(outcomes, vec![Ok(OperationOutcome::default()); 2]);
    assert_eq!(meetings.state.lock().expect("recorded concurrency").1, 2);
}

#[test]
fn one_manager_runs_on_the_calling_thread() {
    let meetings = Arc::new(Meetings::new(1));
    let mut engine = Engine::default();
    engine
        .register(Meeting("apt", Arc::clone(&meetings)))
        .expect("register the fake manager");
    let operations = [Operation::Refresh {
        backend: "apt".into(),
    }];
    let outcomes = engine.execute_batch(&operations, &Cancellation::default(), &mut |_| {});
    assert_eq!(outcomes, [Ok(OperationOutcome::default())]);
    assert_eq!(
        *meetings.runner.lock().expect("recorded thread"),
        Some(std::thread::current().id())
    );
}

#[test]
fn a_reviewed_cleanup_runs_in_its_own_lane_once() {
    let mut engine = Engine::default();
    engine.register(Cleaner).unwrap();
    engine
        .register(Synthetic::new("flatpak", Fault::None))
        .unwrap();
    let cancel = Cancellation::default();
    let reviewed = engine.cleanup(&cancel).items.remove(0);
    let operations = [
        Operation::Refresh {
            backend: "flatpak".into(),
        },
        Operation::Clean(reviewed.id.clone()),
    ];
    engine.remember_cleanup_plan(reviewed);
    let outcomes = engine.execute_batch(&operations, &cancel, &mut |_| {});
    assert!(outcomes.iter().all(Result::is_ok));
    // Its lane used the confirmation up.
    assert!(matches!(
        engine.execute_batch(&operations, &cancel, &mut |_| {})[..],
        [
            Ok(_),
            Err(EngineError::Refused {
                refusal: Refusal::CleanupChanged,
                ..
            })
        ]
    ));
}
