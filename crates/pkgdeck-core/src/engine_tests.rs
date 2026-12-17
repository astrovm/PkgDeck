use super::*;

mod refusal_tests {
    use super::*;

    #[test]
    fn each_refusal_says_what_to_do_next() {
        for (refusal, sentence) in [
            (
                Refusal::PlanChanged,
                "The planned changes are different now. Review them again.",
            ),
            (
                Refusal::CleanupChanged,
                "This cleanup task changed or expired. Reload and review it again.",
            ),
            (
                Refusal::NotUnattended,
                "This source is never updated automatically.",
            ),
            (
                Refusal::PartnerFailed { blamed: true },
                "Another change that runs together with this one could not be checked. Review them again.",
            ),
            (
                Refusal::Explained("Nothing was changed.".into()),
                "Nothing was changed.",
            ),
        ] {
            let error = EngineError::Refused {
                backend: "fixture".into(),
                refusal,
            };
            assert_eq!(error.to_string(), sentence);
        }
    }

    #[test]
    fn json_keeps_the_refusal_shape_of_schema_version_1() {
        for (refusal, json, read_back) in [
            (Refusal::PlanChanged, r#""PlanChanged""#, None),
            (Refusal::CleanupChanged, r#""CleanupChanged""#, None),
            (Refusal::NotUnattended, r#""NotUnattended""#, None),
            (Refusal::NeedsReview, r#""NeedsReview""#, None),
            (
                Refusal::PartnerFailed { blamed: false },
                r#""PartnerFailed""#,
                None,
            ),
            (
                Refusal::PartnerFailed { blamed: true },
                r#""PartnerFailed""#,
                Some(Refusal::PartnerFailed { blamed: false }),
            ),
            (Refusal::Building, r#""Building""#, None),
            (
                Refusal::Explained("Nothing was changed.".into()),
                r#"{"Explained":"Nothing was changed."}"#,
                None,
            ),
        ] {
            assert_eq!(serde_json::to_string(&refusal).unwrap(), json);
            assert_eq!(
                serde_json::from_str::<Refusal>(json).unwrap(),
                read_back.unwrap_or(refusal)
            );
        }
    }
}

mod apt_upgrade_tests {
    use super::*;
    use crate::host::Runtime;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    struct AptFixture {
        reads: usize,
        drift: bool,
        writes: Arc<AtomicUsize>,
    }
    impl Backend for AptFixture {
        fn id(&self) -> &str {
            "apt"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Upgrade]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn apt_upgrade_plan(&mut self, _: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
            self.reads += 1;
            Ok(AptUpgradePlan {
                preview: if self.drift && self.reads > 1 {
                    "Inst changed"
                } else {
                    "Inst original"
                }
                .into(),
                upgrades: vec!["synthetic".into()],
                installs: vec![],
                removals: vec![],
            })
        }
        fn execute(
            &mut self,
            _: &Operation,
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<OperationOutcome, EngineError> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Ok(OperationOutcome::default())
        }
    }
    #[test]
    fn apt_full_upgrade_requires_a_fresh_matching_preview() {
        let cancel = Cancellation::default();
        let op = Operation::UpgradeAll {
            backend: "apt".into(),
        };
        for (preview, drift, succeeds) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            let writes = Arc::new(AtomicUsize::new(0));
            let mut engine = Engine::default();
            engine
                .register(AptFixture {
                    reads: 0,
                    drift,
                    writes: writes.clone(),
                })
                .unwrap();
            if preview {
                engine.plan_apt_upgrade(&cancel).unwrap();
            }
            assert_eq!(engine.execute(&op, &cancel, &mut |_| {}).is_ok(), succeeds);
            assert_eq!(writes.load(Ordering::SeqCst), usize::from(succeeds));
        }
    }

    #[test]
    fn an_apt_update_checks_its_plan_against_the_lists_it_refreshed() {
        struct Refreshing {
            newer_lists: bool,
            refreshed: bool,
            log: Arc<std::sync::Mutex<Vec<&'static str>>>,
        }
        impl Backend for Refreshing {
            fn id(&self) -> &str {
                "apt"
            }
            fn capabilities(&self) -> &[Capability] {
                &[Capability::Upgrade]
            }
            fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
                Ok(Availability::Available)
            }
            fn prepare(
                &mut self,
                _: &Operation,
                _: &Cancellation,
                _: &mut dyn FnMut(Progress),
            ) -> Result<(), EngineError> {
                self.log.lock().unwrap().push("refresh");
                self.refreshed = true;
                Ok(())
            }
            fn apt_upgrade_plan(
                &mut self,
                _: &Cancellation,
            ) -> Result<AptUpgradePlan, EngineError> {
                self.log.lock().unwrap().push("plan");
                Ok(AptUpgradePlan {
                    preview: if self.refreshed && self.newer_lists {
                        "Inst newer"
                    } else {
                        "Inst reviewed"
                    }
                    .into(),
                    upgrades: vec!["synthetic".into()],
                    installs: vec![],
                    removals: vec![],
                })
            }
            fn execute(
                &mut self,
                _: &Operation,
                _: &Cancellation,
                _: &mut dyn FnMut(Progress),
            ) -> Result<OperationOutcome, EngineError> {
                self.log.lock().unwrap().push("upgrade");
                Ok(OperationOutcome::default())
            }
        }
        let cancel = Cancellation::default();
        let op = Operation::UpgradeAll {
            backend: "apt".into(),
        };
        for newer_lists in [false, true] {
            let log = Arc::default();
            let mut engine = Engine::default();
            engine
                .register(Refreshing {
                    newer_lists,
                    refreshed: false,
                    log: Arc::clone(&log),
                })
                .unwrap();
            engine.plan_apt_upgrade(&cancel).unwrap();
            let result = engine.execute(&op, &cancel, &mut |_| {});
            // The refresh comes before the check, so a plan that changed
            // with it is reviewed again instead of installed.
            if newer_lists {
                assert!(result.is_err());
                assert_eq!(*log.lock().unwrap(), ["plan", "refresh", "plan"]);
            } else {
                assert!(result.is_ok());
                assert_eq!(*log.lock().unwrap(), ["plan", "refresh", "plan", "upgrade"]);
            }
        }
    }

    /// APT whose refresh before an update works or fails, logging what
    /// the engine asked of it.
    struct Lists {
        refresh: Result<(), EngineError>,
        log: Arc<std::sync::Mutex<Vec<String>>>,
    }
    impl Backend for Lists {
        fn id(&self) -> &str {
            "apt"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Upgrade, Capability::Install]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn prepare(
            &mut self,
            operation: &Operation,
            _: &Cancellation,
            progress: &mut dyn FnMut(Progress),
        ) -> Result<(), EngineError> {
            self.log
                .lock()
                .unwrap()
                .push(format!("refresh before {operation:?}"));
            progress(Progress::Message("Refreshing package lists…".into()));
            self.refresh.clone()
        }
        fn apt_upgrade_plan(&mut self, _: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
            self.log.lock().unwrap().push("plan".into());
            Ok(empty_plan())
        }
        fn execute(
            &mut self,
            operation: &Operation,
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<OperationOutcome, EngineError> {
            self.log.lock().unwrap().push(format!("run {operation:?}"));
            Ok(OperationOutcome::default())
        }
        fn execute_group(
            &mut self,
            operations: &[Operation],
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Option<Result<Vec<OperationOutcome>, EngineError>> {
            self.log
                .lock()
                .unwrap()
                .push(format!("group of {}", operations.len()));
            Some(Ok(vec![OperationOutcome::default(); operations.len()]))
        }
    }
    fn empty_plan() -> AptUpgradePlan {
        AptUpgradePlan {
            preview: String::new(),
            upgrades: vec![],
            installs: vec![],
            removals: vec![],
        }
    }
    fn apt_id(name: &str) -> PackageId {
        PackageId {
            backend: "apt".into(),
            name: name.into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        }
    }
    fn lists_engine(
        refresh: Result<(), EngineError>,
        authorized: bool,
    ) -> (Engine, Arc<std::sync::Mutex<Vec<String>>>) {
        let log = Arc::default();
        let mut engine = Engine::default();
        engine
            .register(Lists {
                refresh,
                log: Arc::clone(&log),
            })
            .unwrap();
        if authorized {
            // No PATH, so no helper: the batch runs without a prompt.
            engine.enable_batch_authorization(
                crate::host::Host::new(Runtime::Native, Default::default()),
                crate::host::Authorization::SudoNonInteractive,
            );
        }
        (engine, log)
    }

    #[test]
    fn a_failed_refresh_stops_the_update_before_its_check() {
        let cancel = Cancellation::default();
        let failed = EngineError::Execution(crate::process::ExecutionError::Invalid(
            "mirror unreachable".into(),
        ));
        let (mut engine, log) = lists_engine(Err(failed.clone()), false);
        engine.remember_apt_upgrade_plan(empty_plan());
        let op = Operation::UpgradeAll {
            backend: "apt".into(),
        };
        assert_eq!(
            engine.execute(&op, &cancel, &mut |_| {}),
            Err(failed.clone())
        );
        assert_eq!(*log.lock().unwrap(), [format!("refresh before {op:?}")]);
        // A refresh that works goes on to the check.
        let (mut engine, log) = lists_engine(Ok(()), false);
        engine.remember_apt_upgrade_plan(empty_plan());
        let _ = engine.execute(&op, &cancel, &mut |_| {});
        assert_eq!(
            log.lock().unwrap()[..2],
            [format!("refresh before {op:?}"), "plan".into()]
        );
        // A group of updates stops as one.
        let (mut engine, log) = lists_engine(Err(failed.clone()), true);
        let ops = [
            Operation::Upgrade(apt_id("one")),
            Operation::Upgrade(apt_id("two")),
        ];
        let results = engine.execute_batch(&ops, &cancel, &mut |_| {});
        assert_eq!(results, [Err(failed.clone()), Err(failed)]);
        assert_eq!(
            *log.lock().unwrap(),
            [format!("refresh before {:?}", ops[0])]
        );
    }

    #[test]
    fn a_remembered_apt_plan_is_what_the_update_is_checked_against() {
        let cancel = Cancellation::default();
        let op = Operation::UpgradeAll {
            backend: "apt".into(),
        };
        // A worker that was handed the reviewed plan runs the matching update.
        let (mut engine, log) = lists_engine(Ok(()), false);
        engine.remember_apt_upgrade_plan(empty_plan());
        assert_eq!(
            engine.execute(&op, &cancel, &mut |_| {}),
            Ok(Default::default())
        );
        assert!(log.lock().unwrap().contains(&format!("run {op:?}")));
        // A different reviewed plan changed, so nothing runs.
        let (mut engine, log) = lists_engine(Ok(()), false);
        let mut reviewed = empty_plan();
        reviewed.preview = "another transaction".into();
        engine.remember_apt_upgrade_plan(reviewed);
        let refused = Err(EngineError::Refused {
            backend: "apt".into(),
            refusal: Refusal::PlanChanged,
        });
        assert_eq!(engine.execute(&op, &cancel, &mut |_| {}), refused);
        assert!(!log.lock().unwrap().contains(&format!("run {op:?}")));
        // So does an update nobody reviewed.
        let (mut engine, log) = lists_engine(Ok(()), false);
        assert_eq!(engine.execute(&op, &cancel, &mut |_| {}), refused);
        assert!(!log.lock().unwrap().contains(&format!("run {op:?}")));
    }

    #[test]
    fn upgrade_only_mode_keeps_changes_that_are_not_updates_away_from_the_runner() {
        let cancel = Cancellation::default();
        let install = [Operation::Install(apt_id("one"))];
        // Reviewed: the change goes ahead.
        let (mut engine, log) = lists_engine(Ok(()), true);
        let results = engine.execute_batch(&install, &cancel, &mut |_| {});
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        assert!(!log.lock().unwrap().is_empty());
        // Upgrade-only: refused before anything runs.
        let (mut engine, log) = lists_engine(Ok(()), true);
        engine.set_batch_mode(crate::batch::BatchMode::UpgradeOnly { removals: false });
        let results = engine.execute_batch(&install, &cancel, &mut |_| {});
        assert!(
            matches!(
                results.as_slice(),
                [Err(EngineError::Refused {
                    refusal: Refusal::NeedsReview,
                    ..
                })]
            ),
            "{results:?}"
        );
        assert!(log.lock().unwrap().is_empty());
    }

    /// What a test engine's sources logged, and what the user source ran.
    type Logs = (
        Arc<std::sync::Mutex<Vec<String>>>,
        Arc<std::sync::Mutex<Vec<Operation>>>,
    );
    /// [`lists_engine`] plus a source that runs as the user.
    fn lists_and_user_engine(mode: crate::batch::BatchMode) -> (Engine, Logs) {
        let (mut engine, log) = lists_engine(Ok(()), true);
        let user = crate::fake::Fake::new("user", &[Capability::Upgrade]);
        let ran = Arc::clone(&user.ran);
        engine.register(user).unwrap();
        engine.set_batch_mode(mode);
        (engine, (log, ran))
    }
    fn user_update() -> Operation {
        Operation::Upgrade(PackageId {
            backend: "user".into(),
            scope: Scope::User { uid: 1000 },
            ..apt_id("tool")
        })
    }

    #[test]
    fn a_change_the_upgrade_only_runner_refuses_fails_alone() {
        let (mut engine, (log, ran)) =
            lists_and_user_engine(crate::batch::BatchMode::UpgradeOnly { removals: false });
        let operations = [Operation::Install(apt_id("one")), user_update()];
        let results = engine.execute_batch(&operations, &Cancellation::default(), &mut |_| {});
        assert_eq!(
            results[0],
            Err(EngineError::Refused {
                backend: "apt".into(),
                refusal: Refusal::NeedsReview,
            })
        );
        assert!(results[1].is_ok(), "{results:?}");
        assert!(log.lock().unwrap().is_empty());
        assert_eq!(*ran.lock().unwrap(), [user_update()]);
    }

    #[test]
    fn user_changes_run_when_the_helper_does_not_start() {
        // No PATH, so no helper: an upgrade-only batch can't start one.
        let (mut engine, (log, ran)) =
            lists_and_user_engine(crate::batch::BatchMode::UpgradeOnly { removals: false });
        engine.remember_apt_upgrade_plan(empty_plan());
        let operations = [
            Operation::UpgradeAll {
                backend: "apt".into(),
            },
            user_update(),
        ];
        let mut events = vec![];
        let results = engine.execute_batch(&operations, &Cancellation::default(), &mut |event| {
            events.push(event)
        });
        assert_eq!(
            results[0],
            Err(EngineError::Execution(ExecutionError::Disabled(
                "unattended updates need PkgDeck's system helper".into()
            )))
        );
        assert!(results[1].is_ok(), "{results:?}");
        assert!(!log
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.starts_with("run")));
        assert_eq!(*ran.lock().unwrap(), [user_update()]);
        // Each change starts once and finishes once.
        for operation in &operations {
            let count = |started: bool| {
                events
                    .iter()
                    .filter(|event| match event {
                        Event::Started(at) => started && at == operation,
                        Event::Finished { operation: at, .. } => !started && at == operation,
                        _ => false,
                    })
                    .count()
            };
            assert_eq!((count(true), count(false)), (1, 1), "{operation:?}");
        }
        // Every change of a transaction needs the helper, not only the
        // first, which carries the commands of the rest.
        let (mut engine, (log, ran)) =
            lists_and_user_engine(crate::batch::BatchMode::UpgradeOnly { removals: false });
        let grouped = [
            Operation::Upgrade(apt_id("one")),
            Operation::Upgrade(apt_id("two")),
            user_update(),
        ];
        // The helper refuses them, so it doesn't start.
        let results = engine.execute_checked(&grouped, &Cancellation::default(), &mut |_| {});
        assert!(results[0].is_err() && results[1].is_err(), "{results:?}");
        assert!(results[2].is_ok(), "{results:?}");
        log.lock().unwrap().push("skipped".into());
        assert!(!log
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.starts_with("run")));
        assert_eq!(*ran.lock().unwrap(), [user_update()]);
        // A batch the person stopped runs nothing more.
        let (mut engine, (_, ran)) = lists_and_user_engine(crate::batch::BatchMode::Reviewed);
        let protected = [Operation::Upgrade(apt_id("one"))];
        let stopped = engine.without_runner(
            &[protected[0].clone(), user_update()],
            &[true, false],
            ExecutionError::AuthorizationCancelled,
            &Cancellation::default(),
            &mut |_| {},
        );
        assert!(stopped.iter().all(Result::is_err), "{stopped:?}");
        assert!(ran.lock().unwrap().is_empty());
    }

    #[test]
    fn grouped_apt_updates_refresh_once_and_a_single_one_uses_the_batch() {
        let cancel = Cancellation::default();
        let (mut engine, log) = lists_engine(Ok(()), true);
        let ops = [
            Operation::Upgrade(apt_id("one")),
            Operation::Upgrade(apt_id("two")),
        ];
        let results = engine.execute_batch(&ops, &cancel, &mut |_| {});
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        assert_eq!(
            *log.lock().unwrap(),
            [format!("refresh before {:?}", ops[0]), "group of 2".into()]
        );
        // One update has two commands as root, so it shares one approval
        // like a batch does.
        let (mut engine, log) = lists_engine(Ok(()), true);
        let mut said = vec![];
        engine
            .execute(&ops[0], &cancel, &mut |event| {
                if let Event::Progress {
                    progress: Progress::Message(message),
                    ..
                } = event
                {
                    said.push(message);
                }
            })
            .unwrap();
        assert!(said.iter().any(|m| m.contains("Authorizing")), "{said:?}");
        assert_eq!(
            *log.lock().unwrap(),
            [
                format!("refresh before {:?}", ops[0]),
                format!("run {:?}", ops[0])
            ]
        );
        // An install has one, and runs on its own.
        let (mut engine, log) = lists_engine(Ok(()), true);
        let install = Operation::Install(apt_id("one"));
        let mut events = vec![];
        let done = engine.execute(&install, &cancel, &mut |event| events.push(event));
        assert_eq!(done, Ok(OperationOutcome::default()));
        assert!(!format!("{events:?}").contains("Authorizing"), "{events:?}");
        assert_eq!(
            *log.lock().unwrap(),
            [
                format!("refresh before {install:?}"),
                format!("run {install:?}")
            ]
        );
    }

    #[test]
    fn changed_later_plan_blocks_only_its_own_write_before_authorization() {
        struct UserFixture(Arc<AtomicUsize>);
        impl Backend for UserFixture {
            fn id(&self) -> &str {
                "user"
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
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(OperationOutcome::default())
            }
        }
        let writes = Arc::new(AtomicUsize::new(0));
        let mut engine = Engine::default();
        engine.register(UserFixture(writes.clone())).unwrap();
        engine
            .register(AptFixture {
                reads: 0,
                drift: true,
                writes: writes.clone(),
            })
            .unwrap();
        engine.enable_batch_authorization(
            Host::new(Runtime::Native, Default::default()),
            Authorization::Polkit,
        );
        let cancel = Cancellation::default();
        engine.plan_apt_upgrade(&cancel).unwrap();
        let operations = [
            Operation::Refresh {
                backend: "user".into(),
            },
            Operation::UpgradeAll {
                backend: "apt".into(),
            },
        ];
        let mut events = Vec::new();
        let results = engine.execute_batch(&operations, &cancel, &mut |event| events.push(event));
        // Only the changed plan is refused; the other change still runs.
        assert!(results[0].is_ok(), "{:?}", results[0]);
        assert!(results[1].is_err());
        assert_eq!(writes.load(Ordering::SeqCst), 1);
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
        // With the reviewed plan still current, both writes run.
        let mut engine = Engine::default();
        engine.register(UserFixture(writes.clone())).unwrap();
        engine
            .register(AptFixture {
                reads: 0,
                drift: false,
                writes: writes.clone(),
            })
            .unwrap();
        engine.enable_batch_authorization(
            Host::new(Runtime::Native, Default::default()),
            Authorization::Polkit,
        );
        engine.plan_apt_upgrade(&cancel).unwrap();
        let results = engine.execute_batch(&operations, &cancel, &mut |_| {});
        assert!(results.iter().all(Result::is_ok));
        assert_eq!(writes.load(Ordering::SeqCst), 3);
    }

    /// Formulae and casks that record how they ran, and fail `broken`.
    /// The update with a reviewed plan passes its first check only;
    /// `unprepared` fails before any.
    struct BrewFixture {
        id: &'static str,
        broken: &'static str,
        unprepared: bool,
        reads: usize,
        log: Arc<std::sync::Mutex<Vec<String>>>,
    }
    impl BrewFixture {
        fn log_updates(&self, operations: &[Operation]) {
            let mut names = Vec::new();
            for operation in operations {
                if let Operation::Upgrade(id) = operation {
                    names.push(id.name.as_str());
                }
            }
            self.log.lock().unwrap().push(names.join(" "));
        }
        fn result(&self, operation: &Operation) -> Result<OperationOutcome, EngineError> {
            match operation {
                Operation::Upgrade(id) if id.name == self.broken => Err(EngineError::Cancelled),
                _ => Ok(OperationOutcome::default()),
            }
        }
    }
    fn brew_plan(operation: &Operation, preview: &str) -> TransactionPlan {
        TransactionPlan {
            operation: operation.clone(),
            native_preview: preview.into(),
            changes: vec![],
            download_bytes: None,
            disk_bytes: None,
            restart_required: None,
            adopts: None,
        }
    }
    impl Backend for BrewFixture {
        fn id(&self) -> &str {
            self.id
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Upgrade]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn execute(
            &mut self,
            operation: &Operation,
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<OperationOutcome, EngineError> {
            self.log_updates(std::slice::from_ref(operation));
            self.result(operation)
        }
        fn execute_joined(
            &mut self,
            operations: &[Operation],
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Option<Vec<Result<OperationOutcome, EngineError>>> {
            self.log_updates(operations);
            Some(operations.iter().map(|op| self.result(op)).collect())
        }
        fn prepare(
            &mut self,
            _: &Operation,
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<(), EngineError> {
            if self.unprepared {
                return Err(EngineError::Execution(ExecutionError::Invalid(
                    "brew couldn't update its data".into(),
                )));
            }
            Ok(())
        }
        fn operation_plan(
            &mut self,
            operation: &Operation,
            _: &Cancellation,
        ) -> Result<Option<TransactionPlan>, EngineError> {
            // Asked only for the update with a reviewed plan.
            self.reads += 1;
            let preview = if self.reads > 1 {
                "changed"
            } else {
                "reviewed"
            };
            Ok(Some(brew_plan(operation, preview)))
        }
    }
    fn brew_update(backend: &str, name: &str) -> Operation {
        Operation::Upgrade(PackageId {
            backend: backend.into(),
            name: name.into(),
            architecture: "fixture".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        })
    }

    #[test]
    fn someones_cask_updates_run_together_and_keep_their_own_results() {
        let run = |joins: bool, operations: &[Operation]| {
            let log = Arc::new(std::sync::Mutex::new(vec![]));
            let mut engine = Engine::default();
            for id in ["homebrew", "homebrew-cask"] {
                engine
                    .register(BrewFixture {
                        id,
                        broken: "second",
                        unprepared: false,
                        reads: 0,
                        log: log.clone(),
                    })
                    .unwrap();
            }
            engine.enable_batch_authorization(
                Host::new(Runtime::Native, Default::default()),
                Authorization::Polkit,
            );
            engine.set_joins_cask_updates(joins);
            let mut finished = vec![];
            let results =
                engine.execute_batch(operations, &Cancellation::default(), &mut |event| {
                    if let Event::Finished { operation, result } = event {
                        finished.push((operation, result.is_ok()));
                    }
                });
            let ran = log.lock().unwrap().clone();
            (ran, results, finished)
        };
        // Casks on both sides of a formula are one run, wherever they were.
        let selected = [
            brew_update("homebrew-cask", "first"),
            brew_update("homebrew", "formula"),
            brew_update("homebrew-cask", "second"),
            brew_update("homebrew-cask", "third"),
        ];
        let (ran, results, finished) = run(true, &selected);
        assert_eq!(ran, ["first second third", "formula"]);
        // Answers stay in the order asked for, each with its own result.
        assert_eq!(
            results.iter().map(Result::is_ok).collect::<Vec<_>>(),
            [true, true, false, true]
        );
        for (operation, ok) in [
            (&selected[0], true),
            (&selected[1], true),
            (&selected[2], false),
            (&selected[3], true),
        ] {
            assert!(finished.contains(&(operation.clone(), ok)), "{operation:?}");
        }
        // One cask has nothing to join.
        let (ran, ..) = run(true, &selected[..2]);
        assert_eq!(ran, ["first", "formula"]);
        // Automatic updates and the CLI run each on its own, as before.
        let (ran, results, _) = run(false, &selected);
        assert_eq!(ran, ["first", "formula", "second", "third"]);
        assert_eq!(
            results.iter().map(Result::is_ok).collect::<Vec<_>>(),
            [true, true, false, true]
        );
        // A refresh is not an update, so the join log stays empty.
        let log = Arc::new(std::sync::Mutex::new(vec![]));
        BrewFixture {
            id: "homebrew-cask",
            broken: "",
            unprepared: false,
            reads: 0,
            log: log.clone(),
        }
        .log_updates(&[Operation::Refresh {
            backend: "homebrew-cask".into(),
        }]);
        assert_eq!(log.lock().unwrap().as_slice(), ["".to_owned()]);
    }

    #[test]
    fn cask_updates_that_pass_their_last_check_run_without_the_others() {
        let casks = [
            brew_update("homebrew-cask", "first"),
            brew_update("homebrew-cask", "second"),
            brew_update("homebrew-cask", "third"),
        ];
        let run = |unprepared: bool| {
            let log = Arc::new(std::sync::Mutex::new(vec![]));
            let mut engine = Engine::default();
            engine
                .register(BrewFixture {
                    id: "homebrew-cask",
                    broken: "",
                    unprepared,
                    reads: 0,
                    log: log.clone(),
                })
                .unwrap();
            engine.enable_batch_authorization(
                Host::new(Runtime::Native, Default::default()),
                Authorization::Polkit,
            );
            engine.set_joins_cask_updates(true);
            engine.remember_operation_plan(brew_plan(&casks[1], "reviewed"));
            let results = engine.execute_batch(&casks, &Cancellation::default(), &mut |_| {});
            let ran = log.lock().unwrap().clone();
            (ran, results)
        };
        // Casks join only to share a password, so one whose plan changed
        // since its first check fails alone, and the rest still update.
        let (ran, results) = run(false);
        assert_eq!(ran, ["first third"]);
        assert_eq!(
            results,
            [
                Ok(OperationOutcome::default()),
                Err(EngineError::Refused {
                    backend: "homebrew-cask".into(),
                    refusal: Refusal::PlanChanged,
                }),
                Ok(OperationOutcome::default()),
            ]
        );
        // Homebrew couldn't get ready, before any last check: no cask
        // updates, and each fails with that.
        let (ran, results) = run(true);
        assert!(ran.is_empty());
        assert_eq!(
            results,
            vec![
                Err(EngineError::Execution(ExecutionError::Invalid(
                    "brew couldn't update its data".into()
                )));
                3
            ]
        );
    }

    #[test]
    fn finishing_a_group_does_not_repeat_the_start_sent_before_approval() {
        let member = |name: &str| {
            let mut package = apt_id(name);
            package.backend = "pkgdeck-fixture-group-events".into();
            Operation::Upgrade(package)
        };
        let operations = [member("first"), member("second")];
        let mut events = vec![Event::Started(operations[0].clone())];
        let outcomes = Engine::default().run_group(
            &operations,
            0..2,
            &Cancellation::default(),
            &mut |event| events.push(event),
            true,
        );
        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.iter().all(Result::is_err));
        // Each kind of event skips the other.
        let started: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::Started(operation) => Some(operation.clone()),
                _ => None,
            })
            .collect();
        let finished: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::Finished { operation, .. } => Some(operation.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(started, operations);
        assert_eq!(finished, operations);
    }

    #[test]
    fn an_update_that_is_already_in_the_batch_is_not_added_again() {
        struct AlreadyThere;
        impl Backend for AlreadyThere {
            fn id(&self) -> &str {
                "apt"
            }
            fn capabilities(&self) -> &[Capability] {
                &[Capability::Upgrade]
            }
            fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
                Ok(Availability::Available)
            }
            fn lockstep(
                &mut self,
                operations: &[Operation],
                _: &Cancellation,
            ) -> Result<Vec<Operation>, EngineError> {
                Ok(vec![operations[0].clone()])
            }
        }
        let mut engine = Engine::default();
        engine.register(AlreadyThere).unwrap();
        let update = Operation::Upgrade(apt_id("systemd"));
        let all = engine.with_lockstep(std::slice::from_ref(&update), &Cancellation::default());
        assert_eq!(all, vec![update]);
    }

    #[test]
    fn a_reviewed_plan_follows_only_its_own_lane() {
        let apt = brew_update("apt", "one");
        let flatpak = brew_update("flatpak", "two");
        let mut engine = Engine::default();
        for id in ["apt", "flatpak"] {
            engine
                .register(BrewFixture {
                    id,
                    broken: "",
                    unprepared: false,
                    reads: 0,
                    log: Arc::new(std::sync::Mutex::new(vec![])),
                })
                .unwrap();
        }
        engine.remember_operation_plan(brew_plan(&flatpak, "reviewed"));
        let results = engine.execute_batch(&[apt, flatpak], &Cancellation::default(), &mut |_| {});
        assert!(results.iter().all(Result::is_ok), "{results:?}");
    }

    #[test]
    fn a_helper_that_starts_runs_the_batch_once() {
        let dir =
            std::env::temp_dir().join(format!("pkgdeck-direct-runner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("runner");
        crate::test_support::write_executable(
            &script,
            "#!/bin/sh\nIFS= read -r _\nprintf '%s\\n' '{\"type\":\"ready\",\"protocol\":3}'\nwhile IFS= read -r _; do :; done\n",
        )
        .unwrap();
        crate::batch::set_direct_runner(Some(script));
        struct ClearRunner;
        impl Drop for ClearRunner {
            fn drop(&mut self) {
                crate::batch::set_direct_runner(None);
            }
        }
        let _clear = ClearRunner;
        let (mut engine, log) = lists_engine(Ok(()), true);
        let mut events = Vec::new();
        let results = engine.execute_batch(
            &[Operation::Upgrade(apt_id("one"))],
            &Cancellation::default(),
            &mut |event| events.push(event),
        );
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        assert!(
            events
                .iter()
                .all(|event| !format!("{event:?}").contains("Batch helper not found")),
            "{events:?}"
        );
        assert!(log
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.starts_with("run ")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_refresh_without_a_password_never_authorizes_the_batch() {
        struct Lists {
            without_password: Result<bool, EngineError>,
            writes: Arc<AtomicUsize>,
        }
        impl Backend for Lists {
            fn id(&self) -> &str {
                "apt"
            }
            fn capabilities(&self) -> &[Capability] {
                &[Capability::Refresh]
            }
            fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
                Ok(Availability::Available)
            }
            fn refresh_without_password(&mut self, _: &Cancellation) -> Result<bool, EngineError> {
                self.without_password.clone()
            }
            fn execute(
                &mut self,
                _: &Operation,
                _: &Cancellation,
                _: &mut dyn FnMut(Progress),
            ) -> Result<OperationOutcome, EngineError> {
                self.writes.fetch_add(1, Ordering::SeqCst);
                Ok(OperationOutcome::default())
            }
        }
        let refresh = Operation::Refresh {
            backend: "apt".into(),
        };
        let cancel = Cancellation::default();
        let failed = EngineError::Execution(ExecutionError::Invalid("no network".into()));
        for (without_password, writes, succeeds) in [
            (Ok(true), 0, true),
            (Err(failed), 0, false),
            (Ok(false), 1, true),
        ] {
            let needs_root = without_password == Ok(false);
            let count = Arc::new(AtomicUsize::new(0));
            let mut engine = Engine::default();
            engine
                .register(Lists {
                    without_password,
                    writes: count.clone(),
                })
                .unwrap();
            // An authorized batch would ask for the password first; one that
            // still needs root runs here without it.
            if !needs_root {
                engine.enable_batch_authorization(
                    Host::new(Runtime::Native, Default::default()),
                    Authorization::Polkit,
                );
            }
            let mut events = Vec::new();
            let results =
                engine.execute_batch(std::slice::from_ref(&refresh), &cancel, &mut |event| {
                    events.push(event)
                });
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].is_ok(), succeeds);
            assert_eq!(count.load(Ordering::SeqCst), writes);
            assert!(!format!("{events:?}").contains("Authorizing"));
            assert!(matches!(&events[0], Event::Started(op) if *op == refresh));
            assert!(
                matches!(events.last(), Some(Event::Finished { operation, .. }) if *operation == refresh)
            );
            // A single refresh goes the same way.
            let single = engine.execute(&refresh, &cancel, &mut |_| {});
            assert_eq!(single.is_ok(), succeeds);
            assert_eq!(count.load(Ordering::SeqCst), writes * 2);
            // A cancelled one never starts it.
            let cancelled = Cancellation::default();
            cancelled.cancel();
            assert!(engine.execute(&refresh, &cancelled, &mut |_| {}).is_err());
            assert_eq!(count.load(Ordering::SeqCst), writes * 2);
        }
    }

    #[test]
    fn unattended_batches_refuse_sources_that_need_someone_there() {
        let fwupd = crate::fake::Fake::new("fwupd", &[Capability::Refresh]);
        let user = crate::fake::Fake::new("user", &[Capability::Refresh]);
        let (firmware, users) = (fwupd.ran.clone(), user.ran.clone());
        let mut engine = Engine::default();
        engine.register(fwupd).unwrap();
        engine.register(user).unwrap();
        engine.enable_batch_authorization(
            Host::new(Runtime::Native, Default::default()),
            Authorization::Polkit,
        );
        engine.set_batch_mode(crate::batch::BatchMode::UpgradeOnly { removals: false });
        engine.set_unattended(true);
        let operations = ["fwupd", "user"].map(|backend| Operation::Refresh {
            backend: backend.into(),
        });
        let results = engine.execute_batch(&operations, &Cancellation::default(), &mut |_| {});
        assert!(matches!(
            &results[0],
            Err(EngineError::Refused { backend, refusal: Refusal::NotUnattended })
                if backend == "fwupd"
        ));
        // The other source still runs on its own.
        assert!(results[1].is_ok(), "{:?}", results[1]);
        assert!(firmware.lock().unwrap().is_empty());
        assert_eq!(users.lock().unwrap().len(), 1);
        // With someone there, it runs again.
        engine.set_unattended(false);
        let results = engine.execute_batch(&operations[1..], &Cancellation::default(), &mut |_| {});
        assert!(results.iter().all(Result::is_ok), "{results:?}");
        assert_eq!(users.lock().unwrap().len(), 2);
    }

    #[test]
    fn exact_apt_selections_share_one_native_transaction_and_keep_two_outcomes() {
        struct GroupedFixture(Arc<AtomicUsize>);
        impl Backend for GroupedFixture {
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
                _: &mut dyn FnMut(Progress),
            ) -> Option<Result<Vec<OperationOutcome>, EngineError>> {
                assert_eq!(operations.len(), 2);
                self.0.fetch_add(1, Ordering::SeqCst);
                Some(Ok(vec![OperationOutcome::default(); 2]))
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let mut engine = Engine::default();
        engine.register(GroupedFixture(calls.clone())).unwrap();
        engine.enable_batch_authorization(
            Host::new(Runtime::Native, Default::default()),
            Authorization::Polkit,
        );
        let selected = ["synthetic-one", "synthetic-two"].map(|name| {
            Operation::Install(PackageId {
                backend: "apt".into(),
                name: name.into(),
                architecture: "amd64".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            })
        });
        let mut events = Vec::new();
        let outcomes = engine.execute_batch(&selected, &Cancellation::default(), &mut |event| {
            events.push(event)
        });
        assert!(outcomes.iter().all(Result::is_ok));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Finished { .. }))
                .count(),
            2
        );
    }
}

mod operation_plan_tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    struct PlannedFixture {
        reads: usize,
        drift: bool,
        writes: Arc<AtomicUsize>,
    }
    impl Backend for PlannedFixture {
        fn id(&self) -> &str {
            "fixture"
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
            self.reads += 1;
            Ok(Some(TransactionPlan {
                operation: operation.clone(),
                native_preview: if self.drift && self.reads > 1 {
                    "extra removal"
                } else {
                    "install only"
                }
                .into(),
                changes: if self.drift && self.reads > 1 {
                    vec![PlannedChange {
                        action: PlannedAction::Remove,
                        name: "extra-library".into(),
                        installed_version: Some("1".into()),
                        candidate_version: None,
                    }]
                } else {
                    vec![]
                },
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
            self.writes.fetch_add(1, Ordering::SeqCst);
            Ok(OperationOutcome::default())
        }
    }
    #[test]
    fn a_plan_handed_to_a_fresh_engine_is_checked_before_the_write() {
        let cancel = Cancellation::default();
        let operation = Operation::Install(PackageId {
            backend: "fixture".into(),
            name: "anonymous".into(),
            architecture: "all".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        });
        // The plan the person reviewed, from the engine that previewed it.
        let mut previewer = Engine::default();
        previewer
            .register(PlannedFixture {
                reads: 0,
                drift: true,
                writes: Arc::new(AtomicUsize::new(0)),
            })
            .unwrap();
        let reviewed = previewer
            .plan_operation(&operation, &cancel)
            .unwrap()
            .unwrap();
        // The worker engine reads a different transaction by then.
        let writes = Arc::new(AtomicUsize::new(0));
        let mut worker = Engine::default();
        worker
            .register(PlannedFixture {
                reads: 1,
                drift: true,
                writes: writes.clone(),
            })
            .unwrap();
        worker.remember_operation_plan(reviewed);
        assert_eq!(
            worker.execute(&operation, &cancel, &mut |_| {}),
            Err(EngineError::Refused {
                backend: "fixture".into(),
                refusal: Refusal::PlanChanged,
            })
        );
        assert_eq!(writes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn changed_single_operation_plan_blocks_write() {
        let cancel = Cancellation::default();
        let operation = Operation::Install(PackageId {
            backend: "fixture".into(),
            name: "anonymous".into(),
            architecture: "all".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        });
        for drift in [false, true] {
            let writes = Arc::new(AtomicUsize::new(0));
            let mut engine = Engine::default();
            engine
                .register(PlannedFixture {
                    reads: 0,
                    drift,
                    writes: writes.clone(),
                })
                .unwrap();
            assert!(engine
                .plan_operation(&operation, &cancel)
                .unwrap()
                .is_some());
            assert_eq!(
                engine.execute(&operation, &cancel, &mut |_| {}).is_ok(),
                !drift
            );
            assert_eq!(writes.load(Ordering::SeqCst), usize::from(!drift));
        }
    }
}

mod update_check_tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    fn failed_read() -> EngineError {
        EngineError::Execution(ExecutionError::Failed(crate::process::Completion {
            code: Some(1),
            signal: None,
            stdout: vec![],
            stderr: b"busy for a moment".to_vec(),
            truncated: false,
            cancellation_deferred: false,
        }))
    }

    #[test]
    fn streamed_failures_are_sorted_even_when_the_last_source_answers_first() {
        struct Unavailable(&'static str, Option<std::sync::mpsc::Receiver<()>>);
        impl Backend for Unavailable {
            fn id(&self) -> &str {
                self.0
            }
            fn capabilities(&self) -> &[Capability] {
                &[Capability::Installed]
            }
            fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
                if let Some(wait) = self.1.take() {
                    wait.recv_timeout(std::time::Duration::from_secs(5))
                        .expect("the other source reported first");
                }
                Err(failed_read())
            }
        }

        let mut engine = Engine::default();
        let (release, wait) = std::sync::mpsc::channel();
        engine
            .register(Unavailable("apt", Some(wait)))
            .expect("apt");
        engine
            .register(Unavailable("flatpak", None))
            .expect("flatpak");
        let sources = |report: &PackageReport| {
            report
                .failures
                .iter()
                .map(|failure| failure.backend.clone())
                .collect::<Vec<_>>()
        };
        let mut partials = Vec::new();
        let report = engine.installed_stream(&Cancellation::default(), &mut |partial| {
            partials.push(sources(&partial));
            if partials.len() == 1 {
                release.send(()).expect("release apt");
            }
        });
        assert_eq!(partials, [vec!["flatpak"], vec!["apt", "flatpak"]]);
        assert_eq!(sources(&report), ["apt", "flatpak"]);
    }

    #[test]
    fn a_read_that_fails_once_is_tried_again() {
        for first in [
            failed_read(),
            EngineError::Execution(ExecutionError::LockBusy),
        ] {
            let mut calls = 0;
            let result = read_again_once(&Cancellation::default(), || {
                calls += 1;
                if calls == 1 {
                    Err(first.clone())
                } else {
                    Ok("rows")
                }
            });
            assert_eq!(result.unwrap(), "rows");
            assert_eq!(calls, 2);
        }
    }

    #[test]
    fn a_read_can_retry_at_the_wake_time_without_another_wait() {
        let start = std::time::Instant::now();
        for (first, expected_delays) in [(9, vec![Duration::from_millis(10)]), (10, vec![])] {
            let mut clock = [
                start,
                start + Duration::from_millis(first),
                start + Duration::from_millis(10),
                start + Duration::from_millis(20),
            ]
            .into_iter();
            let mut calls = 0;
            let mut delays = Vec::new();
            let result = read_again_once_with(
                &Cancellation::default(),
                || {
                    calls += 1;
                    if calls == 1 {
                        Err(failed_read())
                    } else {
                        Ok("rows")
                    }
                },
                || {
                    clock
                        .next()
                        .expect("retry clock stays within the fake interval")
                },
                |delay| delays.push(delay),
            );
            assert_eq!(result, Ok("rows"));
            assert_eq!(calls, 2);
            assert_eq!(delays, expected_delays);
        }
    }

    #[test]
    fn a_read_that_fails_twice_reports_the_second_failure() {
        let mut calls = 0;
        let result: Result<(), _> = read_again_once(&Cancellation::default(), || {
            calls += 1;
            Err(if calls == 1 {
                failed_read()
            } else {
                EngineError::Execution(ExecutionError::LockBusy)
            })
        });
        assert!(matches!(
            result,
            Err(EngineError::Execution(ExecutionError::LockBusy))
        ));
        assert_eq!(calls, 2);
    }

    #[test]
    fn timeouts_and_other_errors_are_not_tried_again() {
        for error in [
            EngineError::Execution(ExecutionError::TimedOut),
            EngineError::Execution(ExecutionError::Io("no such file".into())),
            EngineError::NotFound,
            EngineError::Cancelled,
        ] {
            let mut calls = 0;
            let result: Result<(), _> = read_again_once(&Cancellation::default(), || {
                calls += 1;
                Err(error.clone())
            });
            assert!(result.is_err());
            assert_eq!(calls, 1, "{error}");
        }
        let mut calls = 0;
        assert_eq!(
            read_again_once(&Cancellation::default(), || {
                calls += 1;
                Ok::<_, EngineError>(1)
            })
            .unwrap(),
            1
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn cancelling_skips_the_second_try() {
        let cancel = Cancellation::default();
        let mut calls = 0;
        let result: Result<(), _> = read_again_once(&cancel, || {
            calls += 1;
            cancel.cancel();
            Err(failed_read())
        });
        assert!(matches!(result, Err(EngineError::Cancelled)));
        assert_eq!(calls, 1);
    }

    #[test]
    fn a_check_without_a_live_token_does_not_refresh() {
        assert_eq!(
            once_per_check(0, || panic!("no live check, nothing to refresh")),
            Ok(())
        );
    }

    #[test]
    fn a_check_ended_during_its_refresh_returns_the_refresh_result() {
        let token = begin_update_check_token();
        let result = once_per_check(token, || {
            end_update_check_token(token);
            Err(EngineError::Cancelled)
        });
        assert_eq!(result, Err(EngineError::Cancelled));
        // The check is gone, so nothing more refreshes for it.
        assert_eq!(
            once_per_check(token, || panic!("the check has ended")),
            Ok(())
        );
    }

    #[test]
    fn a_second_caller_waits_for_the_first_result() {
        let token = begin_update_check_token();
        let (started_tx, started) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let first = thread::spawn(move || {
            once_per_check(token, || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Err(EngineError::Cancelled)
            })
        });
        started
            .recv_timeout(Duration::from_secs(3))
            .expect("the first caller started");
        let (send, answer) = mpsc::channel();
        let second = thread::spawn(move || {
            let result = once_per_check(token, || Err(EngineError::NotFound));
            let _ = send.send(result);
        });
        // Let the second caller reach the wait before the first finishes.
        thread::sleep(Duration::from_millis(100));
        release.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Err(EngineError::Cancelled));
        assert_eq!(
            end_fixture_and_wait(token, answer, second),
            Ok(Err(EngineError::Cancelled))
        );
    }

    fn end_fixture_and_wait(
        token: u64,
        receiver: mpsc::Receiver<Result<(), EngineError>>,
        worker: thread::JoinHandle<()>,
    ) -> Result<Result<(), EngineError>, mpsc::RecvTimeoutError> {
        let result = receiver.recv_timeout(Duration::from_secs(3));
        // Removing this fixture's own token also lets it leave the wait
        // if a mutant forgot to publish its result.
        update_checks().remove(&token);
        UPDATE_CHECK_TURN.notify_all();
        worker
            .join()
            .expect("the fixture worker can leave after its token was removed");
        result
    }

    #[test]
    fn a_refresh_that_panics_still_finishes_the_check() {
        let token = begin_update_check_token();
        let panicked =
            std::panic::catch_unwind(|| once_per_check(token, || panic!("refresh stopped")));
        assert!(panicked.is_err());
        let (send, answer) = mpsc::channel();
        let waiter = thread::spawn(move || {
            let result = once_per_check(token, || Err(EngineError::NotFound));
            let _ = send.send(result);
        });
        assert_eq!(
            end_fixture_and_wait(token, answer, waiter),
            Ok(Err(EngineError::Execution(ExecutionError::Invalid(
                "update check stopped before it finished".into(),
            )))),
        );
    }
}

mod read_again_tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    fn busy() -> EngineError {
        EngineError::Execution(ExecutionError::LockBusy)
    }
    fn package(name: &str) -> Package {
        Package {
            id: PackageId {
                backend: "flaky".into(),
                name: name.into(),
                architecture: "amd64".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            },
            display_name: name.into(),
            summary: String::new(),
            installed_version: Some("1".into()),
            candidate_version: Some("1".into()),
            update: UpdateAvailability::Current,
            icon: None,
            component_ids: vec![],
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        }
    }
    /// Busy on every first read, and always busy refreshing its index.
    #[derive(Default)]
    struct Flaky {
        reads: Arc<AtomicUsize>,
        refreshes: Arc<AtomicUsize>,
    }
    impl Flaky {
        fn read(&self, name: &str) -> Result<Vec<Package>, EngineError> {
            if self.reads.fetch_add(1, Ordering::SeqCst).is_multiple_of(2) {
                Err(busy())
            } else {
                Ok(vec![package(name)])
            }
        }
    }
    impl Backend for Flaky {
        fn id(&self) -> &str {
            "flaky"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Search, Capability::Installed]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn has_update_index(&self) -> bool {
            true
        }
        fn refresh_update_index(&mut self, _: &Cancellation) -> Result<(), EngineError> {
            self.refreshes.fetch_add(1, Ordering::SeqCst);
            Err(busy())
        }
        fn search(&mut self, _: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.read("searched")
        }
        fn lookup(&mut self, _: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.read("looked-up")
        }
        fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.read("installed")
        }
    }
    fn names(report: &PackageReport) -> Vec<&str> {
        report.packages.iter().map(|p| p.id.name.as_str()).collect()
    }

    #[test]
    fn searches_lookups_and_listings_survive_one_busy_read() {
        let flaky = Flaky::default();
        let reads = flaky.reads.clone();
        let mut engine = Engine::default();
        engine.register(flaky).unwrap();
        let cancel = Cancellation::default();
        let search = engine.search("x", &cancel);
        assert_eq!(names(&search), ["searched"]);
        assert!(search.failures.is_empty());
        let lookup = engine.lookup("x", &cancel);
        assert_eq!(names(&lookup), ["looked-up"]);
        assert!(lookup.failures.is_empty());
        // The listing still arrives; only the busy index is reported.
        let installed = engine.installed(&cancel);
        assert_eq!(names(&installed), ["installed"]);
        assert_eq!(installed.failures.len(), 1);
        assert_eq!(reads.load(Ordering::SeqCst), 6);
    }

    #[test]
    fn an_index_that_stays_busy_is_reported_after_a_second_try() {
        let flaky = Flaky::default();
        let refreshes = flaky.refreshes.clone();
        let mut engine = Engine::default();
        engine.register(flaky).unwrap();
        let failures = engine.refresh_update_indexes(&[], &Cancellation::default());
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].backend, "flaky");
        assert!(matches!(
            failures[0].error,
            EngineError::Execution(ExecutionError::LockBusy)
        ));
        assert_eq!(refreshes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn missing_command_exit_127_is_not_retried() {
        let calls = AtomicUsize::new(0);
        let result: Result<(), EngineError> = read_again_once(&Cancellation::default(), || {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(EngineError::Execution(ExecutionError::Failed(
                crate::process::Completion {
                    code: Some(127),
                    signal: None,
                    stdout: vec![],
                    stderr: b"env: node: No such file or directory\n".to_vec(),
                    truncated: false,
                    cancellation_deferred: false,
                },
            )))
        });
        assert!(result.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
