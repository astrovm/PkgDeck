use super::*;
#[test]
fn repository_cli_scopes_validation_and_confirmation() {
    let root = std::env::temp_dir().join(format!("pkgdeck-repos-cli-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    // Lists one remote per installation; changes succeed silently.
    let flatpak = root.join("flatpak");
    pkgdeck_core::test_support::write_executable(
        &flatpak,
        "#!/bin/sh\ncase \"$*\" in *remotes*) printf 'fixture\\tFixture\\thttps://example.invalid\\t1\\t\\n' ;; esac\n",
    )
    .unwrap();
    let transport = pkgdeck_core::backends::NativeTransport {
        host: Host::new(
            pkgdeck_core::host::Runtime::Native,
            [
                ("PATH".into(), root.as_os_str().to_owned()),
                ("HOME".into(), root.as_os_str().to_owned()),
            ]
            .into(),
        ),
        authorization: Authorization::Polkit,
    };
    let invoke = |words: &[&str], approve: bool| {
        let args =
            Args::try_parse_from(std::iter::once("pkd").chain(words.iter().copied())).unwrap();
        repository_dispatch(
            &transport,
            &root,
            &args,
            args.repos().unwrap(),
            &Cancellation::default(),
            &mut |_| approve,
        )
    };
    let (data, code) = invoke(&["repos"], false);
    assert_eq!(code, 0);
    assert_eq!(data["repositories"].as_array().unwrap().len(), 2);
    let (data, code) = invoke(
        &["--scope", "system", "--from", "flatpak", "repos", "list"],
        false,
    );
    assert_eq!(code, 0);
    assert_eq!(data["repositories"].as_array().unwrap().len(), 1);
    assert_eq!(data["repositories"][0]["scope"], "system");
    for words in [
        vec!["add", "fixture", "https://example.invalid/repo.flatpakrepo"],
        vec!["remove", "fixture"],
        vec!["enable", "fixture"],
        vec!["disable", "fixture"],
        vec!["priority", "fixture", "2"],
    ] {
        let mut args = vec!["--from", "flatpak", "repos"];
        args.extend(words);
        assert_eq!(invoke(&args, false).1, 7);
        assert_eq!(invoke(&args, true).1, 0);
    }
    assert_eq!(invoke(&["repos", "remove", "fixture"], true).1, 2);
    assert_ne!(
        invoke(
            &["--from", "flatpak", "repos", "priority", "fixture", "10000"],
            true
        )
        .1,
        0
    );
    assert_ne!(invoke(&["--from", "apt", "repos", "edit"], true).1, 0);
    assert_ne!(
        invoke(
            &["--scope", "user", "--from", "fwupd", "repos", "enable", "fixture"],
            true
        )
        .1,
        0
    );
    assert!(Args::try_parse_from(["pkd", "list"])
        .unwrap()
        .repos()
        .is_none());
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn standalone_update_all_uses_exact_installations() {
    for tool in pkgdeck_core::backends::StandaloneTool::ALL {
        let mut engine = Engine::default();
        engine
            .register(Fixture {
                backend: tool.id().into(),
                installed: true,
                fail: None,
                read_failure: None,
                verified: true,
            })
            .unwrap();
        let args = Args::try_parse_from(["pkd", "--from", tool.id(), "upgrade"]).unwrap();
        let (_, code) = dispatch(
            &mut engine,
            &args,
            &Cancellation::default(),
            &mut |operations| {
                assert_eq!(operations.len(), 1);
                assert!(
                    matches!(&operations[0], Operation::Upgrade(id) if id.backend == tool.id())
                );
                false
            },
            &mut ignore,
        );
        assert_eq!(code, 7);
    }
}
#[test]
fn mixed_firmware_update_plan_pins_device_and_shows_requirements() {
    let mut engine = engine();
    engine
        .register(Fixture {
            backend: "fwupd".into(),
            installed: true,
            fail: None,
            read_failure: None,
            verified: true,
        })
        .unwrap();
    let args = Args::try_parse_from(["pkd", "upgrade"]).unwrap();
    let mut messages = vec![];
    let (data, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut |operations| {
            assert!(operations
                .iter()
                .any(|op| matches!(op, Operation::Upgrade(id) if id.backend == "fwupd")));
            assert!(operations
                .iter()
                .any(|op| matches!(op, Operation::UpgradeAll { backend } if backend == "apt")));
            true
        },
        &mut |event| {
            if let Event::Progress {
                progress: Progress::Message(message),
                ..
            } = event
            {
                messages.push(message);
            }
        },
    );
    assert_eq!(code, 0, "{data}");
    assert!(messages
        .iter()
        .any(|message| message.contains("Fixture: Synthetic")));
}
#[test]
fn named_package_scope_is_honored() {
    let cancel = Cancellation::default();
    let mut engine = engine();
    let system = Args::try_parse_from(["pkd", "--scope", "system", "info", "fixture"]).unwrap();
    assert_eq!(
        select(&mut engine, &system, "fixture", Lookup::Details, &cancel)
            .result
            .unwrap()
            .scope,
        Scope::System
    );
    let user = Args::try_parse_from(["pkd", "--scope", "user", "info", "fixture"]).unwrap();
    assert!(
        select(&mut engine, &user, "fixture", Lookup::Details, &cancel)
            .result
            .is_err()
    );
    assert!(Args::try_parse_from(["pkd", "--scope", "invalid", "info", "fixture"]).is_err());
    assert_eq!(
        call(&mut engine, &["--scope", "user", "upgrade"], true).0["operations"],
        json!([])
    );
    let (updated, code) = call(&mut engine, &["--scope", "user", "update"], true);
    assert_eq!((code, &updated["operations"]), (0, &json!([])));
    assert_eq!(
        call(&mut engine, &["--scope", "user", "refresh"], true).1,
        2
    );
}
#[test]
fn inventory_cli_exports_and_previews_exact_packages_without_writes() {
    let path = std::env::temp_dir().join(format!(
        "pkgdeck inventory test {} {:?}.json",
        std::process::id(),
        std::thread::current().id()
    ));
    let path_text = path.to_str().unwrap();
    let mut installed = engine();
    let export_args =
        Args::try_parse_from(["pkd", "inventory", "export", path_text, "fixture"]).unwrap();
    let (exported, code) = dispatch(
        &mut installed,
        &export_args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(code, 0, "{exported}");
    assert_eq!(exported["manifest_export"]["packages"], 1);
    assert_eq!(manifest::read(&path).unwrap().packages[0].name, "fixture");

    let mut target = Engine::default();
    target
        .register(Fixture {
            backend: "apt".into(),
            installed: false,
            fail: None,
            read_failure: None,
            verified: true,
        })
        .unwrap();
    let preview_args = Args::try_parse_from(["pkd", "inventory", "preview", path_text]).unwrap();
    let (preview, code) = dispatch(
        &mut target,
        &preview_args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(code, 0, "{preview}");
    assert_eq!(
        preview["manifest_preview"]["packages"][0]["status"],
        "installable"
    );
    let (_, duplicate_code) = dispatch(
        &mut engine(),
        &export_args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(duplicate_code, 1);
    let missing_args = Args::try_parse_from([
        "pkd",
        "inventory",
        "export",
        path_text,
        "missing-synthetic-package",
    ])
    .unwrap();
    let (_, missing_code) = dispatch(
        &mut engine(),
        &missing_args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(missing_code, 3);
    let mut failed_target = Engine::default();
    failed_target
        .register(Fixture {
            backend: "apt".into(),
            installed: false,
            fail: None,
            read_failure: Some(EngineError::InvalidResponse {
                backend: "apt".into(),
                reason: "synthetic catalog failure".into(),
            }),
            verified: true,
        })
        .unwrap();
    let (incomplete, incomplete_code) = dispatch(
        &mut failed_target,
        &preview_args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(incomplete_code, 8);
    assert_eq!(
        incomplete["manifest_preview"]["packages"][0]["status"],
        "unavailable"
    );
    std::fs::remove_file(path).unwrap();
    let (_, absent_code) = dispatch(
        &mut engine(),
        &preview_args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(absent_code, 1);
}
struct Fixture {
    backend: String,
    installed: bool,
    fail: Option<EngineError>,
    read_failure: Option<EngineError>,
    verified: bool,
}
impl Fixture {
    fn package(&self) -> Package {
        Package {
            id: PackageId {
                backend: self.backend.clone(),
                name: "fixture".into(),
                architecture: "all".into(),
                scope: Scope::System,
                remote: None,
                reference: None,
            },
            display_name: "Fixture".into(),
            summary: "Synthetic".into(),
            installed_version: self.installed.then(|| "1.0".into()),
            candidate_version: self.verified.then(|| "2.0".into()),
            update: UpdateAvailability::Available,
            icon: None,
            component_ids: vec![],
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        }
    }
}
impl Backend for Fixture {
    fn id(&self) -> &str {
        &self.backend
    }
    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Search,
            Capability::Details,
            Capability::Installed,
            Capability::Install,
            Capability::Remove,
            Capability::Refresh,
            Capability::Upgrade,
            Capability::Clean,
        ]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn search(&mut self, _: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        if let Some(error) = &self.read_failure {
            return Err(error.clone());
        }
        Ok(vec![self.package()])
    }
    fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        if let Some(error) = &self.read_failure {
            return Err(error.clone());
        }
        Ok(if self.installed {
            vec![self.package()]
        } else {
            vec![]
        })
    }
    fn details(&mut self, _: &PackageId, _: &Cancellation) -> Result<PackageDetails, EngineError> {
        Ok(PackageDetails {
            package: self.package(),
            description: "Synthetic".into(),
            homepage: None,
            dependencies: vec![],
            data: None,
        })
    }
    fn cleanup(&mut self, _: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
        if let Some(error) = &self.read_failure {
            return Err(error.clone());
        }
        Ok(vec![
            CleanupItem {
                id: CleanupId {
                    backend: self.backend.clone(),
                    key: "orphans".into(),
                },
                kind: CleanupKind::OrphanDependencies,
                title: "Synthetic cleanup".into(),
                summary: "One synthetic dependency".into(),
                preview: "synthetic-runtime".into(),
                bytes: None,
                restorable: false,
            },
            CleanupItem {
                id: CleanupId {
                    backend: self.backend.clone(),
                    key: "volumes".into(),
                },
                kind: CleanupKind::Data,
                title: "Unused volumes".into(),
                summary: "Data nothing uses".into(),
                preview: "synthetic-volume".into(),
                bytes: Some(1),
                restorable: false,
            },
        ])
    }
    // An installed app's own data: planned by name, never listed.
    fn cleanup_plan(
        &mut self,
        id: &CleanupId,
        cancel: &Cancellation,
    ) -> Result<CleanupItem, EngineError> {
        if id.key != "data:fixture" {
            return self
                .cleanup(cancel)?
                .into_iter()
                .find(|item| item.id == *id)
                .ok_or(EngineError::NotFound);
        }
        Ok(CleanupItem {
            id: id.clone(),
            kind: CleanupKind::Data,
            title: "Fixture data".into(),
            summary: "Fixture starts over without it".into(),
            preview: "~/.var/app/fixture".into(),
            bytes: Some(1),
            restorable: true,
        })
    }
    fn apt_upgrade_plan(&mut self, _: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
        Ok(AptUpgradePlan {
            preview: "Inst fixture [1.0] (2.0 synthetic)".into(),
            upgrades: vec!["fixture".into()],
            installs: vec![],
            removals: if self.verified {
                vec![]
            } else {
                vec!["old-fixture".into()]
            },
        })
    }
    fn execute(
        &mut self,
        op: &Operation,
        _: &Cancellation,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        if let Some(e) = &self.fail {
            return Err(e.clone());
        }
        self.installed = !matches!(op, Operation::Remove(_));
        progress(Progress::Message("synthetic write".into()));
        Ok(OperationOutcome::default())
    }
}
fn engine() -> Engine {
    let mut engine = Engine::default();
    engine
        .register(Fixture {
            read_failure: None,
            verified: true,
            backend: "apt".into(),
            installed: true,
            fail: None,
        })
        .unwrap();
    engine
}
fn call(engine: &mut Engine, argv: &[&str], approve: bool) -> (Value, u8) {
    let args = Args::parse_from(std::iter::once("pkd").chain(argv.iter().copied()));
    dispatch(
        engine,
        &args,
        &Cancellation::default(),
        &mut |_| approve,
        &mut ignore,
    )
}
fn ignore(_: Event) {}
/// An npm with one update ready and, once the wait is on, one too new.
fn waiting_engine(
    dir: &std::path::Path,
) -> (Engine, std::sync::Arc<std::sync::Mutex<Vec<Operation>>>) {
    use pkgdeck_core::release_wait::{ReleaseWait, ReleaseWatch};
    let row = |name: &str| Package {
        id: PackageId {
            backend: "npm".into(),
            name: name.into(),
            architecture: "all".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        },
        display_name: name.into(),
        summary: String::new(),
        installed_version: Some("1".into()),
        candidate_version: Some("2".into()),
        update: UpdateAvailability::Available,
        icon: None,
        component_ids: vec![],
        homepages: vec![],
        adopt_with: None,
        waiting_until: None,
    };
    // Seen long ago, so the wait for this one is over.
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("seen.json"),
        serde_json::to_string(&json!([{"id": row("ready").id, "version": "2", "at": 1}])).unwrap(),
    )
    .unwrap();
    let fake = pkgdeck_core::fake::Fake::new(
        "npm",
        &[
            Capability::Installed,
            Capability::Search,
            Capability::Upgrade,
        ],
    )
    .listing(vec![row("ready"), row("fresh")]);
    let ran = fake.ran.clone();
    let mut engine = Engine::default();
    engine.register(fake).unwrap();
    engine.set_release_watch(ReleaseWatch::new(
        ReleaseWait {
            enabled: true,
            hours: 24,
            skipped: vec![],
        },
        Some(dir.join("seen.json")),
    ));
    (engine, ran)
}
fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pkd-release-wait-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}
#[test]
fn upgrade_leaves_out_what_waits_and_says_so() {
    let dir = scratch_dir("upgrade");
    let (mut engine, ran) = waiting_engine(&dir);
    let (data, code) = call(&mut engine, &["--yes", "upgrade"], true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["waiting"], 1, "{data}");
    let ran = ran.lock().unwrap().clone();
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(
        matches!(&ran[0], Operation::Upgrade(id) if id.name == "ready"),
        "the source can't update as a whole: {ran:?}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
#[test]
fn upgrade_by_name_installs_what_waits() {
    let dir = scratch_dir("named");
    let (mut engine, ran) = waiting_engine(&dir);
    let (data, code) = call(&mut engine, &["--yes", "upgrade", "fresh"], true);
    assert_eq!(code, 0, "{data}");
    assert!(data["waiting"].is_null(), "{data}");
    let ran = ran.lock().unwrap().clone();
    assert!(
        matches!(&ran[..], [Operation::Upgrade(id)] if id.name == "fresh"),
        "{ran:?}"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
#[test]
fn refresh_lists_what_waits_apart_from_what_upgrade_would_install() {
    let dir = scratch_dir("refresh");
    let (mut engine, _) = waiting_engine(&dir);
    let (data, code) = call(&mut engine, &["refresh"], true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["updates"][0]["id"]["name"], "ready", "{data}");
    assert_eq!(data["updates"].as_array().unwrap().len(), 1, "{data}");
    assert_eq!(data["waiting"][0]["id"]["name"], "fresh", "{data}");
    assert!(data["waiting"][0]["waiting_until"].is_u64(), "{data}");
    std::fs::remove_dir_all(&dir).unwrap();
}
#[test]
fn release_wait_changes_only_what_it_was_told_to() {
    let dir = scratch_dir("command");
    let path = dir.join("release-wait.json");
    let run = |time, skip: &[&str], no_skip: &[&str]| {
        let owned = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        release_wait_command(Some(&path), time, &owned(skip), &owned(no_skip))
    };
    let wait = |data: &Value| data["release_wait"].clone();
    // Reading saves nothing, and it starts off.
    assert_eq!(run(None, &[], &[]).1, 0);
    assert!(!path.exists());
    assert_eq!(wait(&run(None, &[], &[]).0)["enabled"], false);

    for (time, hours) in [("12h", 12), ("3d", 72), ("2w", 336), ("3", 72), ("1h", 1)] {
        let (data, code) = run(Some(time), &[], &[]);
        assert_eq!(code, 0, "{time}");
        assert_eq!(wait(&data)["enabled"], true, "{time}");
        assert_eq!(wait(&data)["hours"], hours, "{time}");
    }
    run(Some("3d"), &[], &[]);
    let (data, _) = run(None, &["claude", "claude", "bun"], &[]);
    assert_eq!(wait(&data)["skipped"], json!(["bun", "claude"]));
    assert_eq!(wait(&data)["hours"], 72);
    let (data, _) = run(None, &[], &["bun"]);
    assert_eq!(wait(&data)["skipped"], json!(["claude"]));

    // Off keeps the time and the skipped sources for turning it back on.
    let (data, _) = run(Some("off"), &[], &[]);
    assert_eq!(wait(&data)["enabled"], false);
    assert_eq!(wait(&data)["hours"], 72);
    assert_eq!(wait(&data)["skipped"], json!(["claude"]));
    let (data, _) = run(Some("on"), &[], &[]);
    assert_eq!(wait(&data)["enabled"], true);
    assert_eq!(wait(&data)["hours"], 72);
    run(Some("off"), &[], &[]);

    // Refused changes leave the setting alone.
    for time in [
        "soon",
        "-1",
        "0",
        "0h",
        "8761h",
        "366d",
        "d",
        "99999999999w",
        "",
    ] {
        let (data, code) = run(Some(time), &[], &[]);
        assert_eq!(code, 2, "{time}");
        assert!(data["message"].as_str().unwrap().contains("12h"), "{data}");
    }
    let (data, code) = run(Some("9"), &["apt"], &[]);
    assert_eq!(code, 2);
    assert!(data["message"].as_str().unwrap().contains("apt"), "{data}");
    assert_eq!(wait(&run(None, &[], &[]).0)["hours"], 72);

    let (data, code) = release_wait_command(None, None, &[], &[]);
    assert_eq!(code, 2, "{data}");

    // Saying it couldn't save beats pretending it did.
    let inside_a_file = path.join("release-wait.json");
    let (data, code) = release_wait_command(Some(&inside_a_file), Some("off"), &[], &[]);
    assert_eq!((code, &data["error"]), (1, &json!("not_saved")), "{data}");
    let message = data["message"].as_str().unwrap();
    assert!(message.starts_with("Couldn't save the setting: "), "{data}");
    assert!(!message.contains("os error"), "{data}");
    std::fs::remove_dir_all(&dir).unwrap();
}
fn decline(_: &[Operation]) -> bool {
    false
}
fn record(events: &mut Vec<Event>) -> impl FnMut(Event) + '_ {
    |event| events.push(event)
}
#[test]
fn read_only_inventory_cannot_block_or_ambiguate_mutation_planning() {
    use std::sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    };
    /// Counts every read, which mutation planning must never make.
    struct Inventory(Arc<AtomicU32>);
    impl Backend for Inventory {
        fn id(&self) -> &str {
            "macos-apps"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Search, Capability::Installed]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Availability::Available)
        }
        fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(vec![])
        }
        fn search(&mut self, _: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(vec![])
        }
        fn may_have(&self, name: &str) -> bool {
            name.ends_with(".app")
        }
    }
    let reads = Arc::new(AtomicU32::new(0));
    for words in [
        vec!["install", "fixture"],
        vec!["remove", "fixture"],
        vec!["upgrade", "fixture"],
        vec!["upgrade"],
    ] {
        let mut engine = Engine::default();
        engine.register(Inventory(Arc::clone(&reads))).unwrap();
        engine
            .register(Fixture {
                backend: "homebrew".into(),
                installed: true,
                fail: None,
                read_failure: None,
                verified: true,
            })
            .unwrap();
        let args = Args::try_parse_from(std::iter::once("pkd").chain(words)).unwrap();
        let mut confirmed = false;
        let (data, code) = dispatch(
            &mut engine,
            &args,
            &Cancellation::default(),
            &mut |ops| {
                assert_eq!(ops.len(), 1);
                assert_eq!(ops[0].backend(), "homebrew");
                confirmed = true;
                false
            },
            &mut ignore,
        );
        assert!(confirmed, "{data}");
        assert_eq!(code, 7, "{data}");
    }
    assert_eq!(reads.load(Ordering::Relaxed), 0);
    // Reading commands do use it.
    let mut engine = Engine::default();
    engine.register(Inventory(Arc::clone(&reads))).unwrap();
    for words in [&["sources"][..], &["list"], &["search", "fixture"]] {
        assert_eq!(call(&mut engine, words, false).1, 0);
    }
    assert!(reads.load(Ordering::Relaxed) >= 3);
    // An app path is a valid information lookup, not an install target.
    let path = "/Applications/Fixture.app";
    let before = reads.load(Ordering::Relaxed);
    let (data, code) = call(&mut engine, &["install", path], false);
    assert_eq!(code, 3, "{data}");
    assert_eq!(reads.load(Ordering::Relaxed), before);
    let (data, code) = call(&mut engine, &["info", path], false);
    assert_eq!(code, 3, "{data}");
    assert!(reads.load(Ordering::Relaxed) > before);
    // Removing an app by its path is the one change that asks it.
    let before = reads.load(Ordering::Relaxed);
    let (data, code) = call(&mut engine, &["remove", path], false);
    assert_eq!(code, 3, "{data}");
    assert!(reads.load(Ordering::Relaxed) > before);
}
/// A source that reads its packages but can't remove them.
struct NoRemoval(Fixture);
impl Backend for NoRemoval {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Search,
            Capability::Installed,
            Capability::Upgrade,
        ]
    }
    fn detect(&mut self, cancel: &Cancellation) -> Result<Availability, EngineError> {
        self.0.detect(cancel)
    }
    fn search(&mut self, query: &str, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.0.search(query, cancel)
    }
    fn installed(&mut self, cancel: &Cancellation) -> Result<Vec<Package>, EngineError> {
        self.0.installed(cancel)
    }
}
fn fixture(backend: &str) -> Fixture {
    Fixture {
        backend: backend.into(),
        installed: true,
        fail: None,
        read_failure: None,
        verified: true,
    }
}
#[test]
fn removals_reach_sources_that_support_them_and_others_fail_before_confirmation() {
    for backend in ["macos-apps", "fwupd", "codex"] {
        for yes in [false, true] {
            // Without Remove, the change is refused before it is shown.
            let mut engine = Engine::default();
            engine.register(NoRemoval(fixture(backend))).unwrap();
            let mut argv = vec!["pkd", "remove", "--from", backend, "fixture"];
            if yes {
                argv.push("--yes");
            }
            let args = Args::try_parse_from(&argv).unwrap();
            let mut events = vec![];
            // Asking would be declined and exit with 7, not 1.
            let (data, code) = dispatch(
                &mut engine,
                &args,
                &Cancellation::default(),
                &mut decline,
                &mut record(&mut events),
            );
            assert_eq!(code, 1, "{data}");
            assert_eq!(data["error"]["Unsupported"]["backend"], backend, "{data}");
            assert_eq!(
                data["error"]["Unsupported"]["capability"], "remove",
                "{data}"
            );
            assert!(events.is_empty());
            // With Remove, it is confirmed and runs like any removal.
            let mut engine = Engine::default();
            engine.register(fixture(backend)).unwrap();
            let mut asked = vec![];
            let mut events = vec![];
            let (data, code) = dispatch(
                &mut engine,
                &args,
                &Cancellation::default(),
                &mut |ops| {
                    asked.extend_from_slice(ops);
                    yes
                },
                &mut record(&mut events),
            );
            if yes {
                assert!(asked.is_empty());
                assert_eq!(code, 0, "{data}");
                assert_eq!(
                    data["operations"][0]["operation"]["remove"]["backend"], backend,
                    "{data}"
                );
                assert!(matches!(
                    events.last(),
                    Some(Event::Finished { result: Ok(_), .. })
                ));
            } else {
                assert_eq!(asked.len(), 1, "{data}");
                assert!(
                    matches!(&asked[0], Operation::Remove(id) if id.backend == backend),
                    "{data}"
                );
                assert_eq!(code, 7, "{data}");
                assert!(events.is_empty());
            }
        }
    }
}

#[test]
fn remove_can_find_an_appimage_in_the_removal_only_inventory() {
    struct ExternalFile(Package);
    impl Backend for ExternalFile {
        fn id(&self) -> &str {
            "appimage"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Installed, Capability::Remove]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            Ok(vec![])
        }
        fn installed_for_removal(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            Ok(vec![self.0.clone()])
        }
    }

    let name = "/fixtures/Editor.AppImage";
    let mut image = fixture("appimage").package();
    image.id.name = name.into();
    let id = image.id.clone();
    let mut engine = Engine::default();
    engine
        .register(ExternalFile(image))
        .expect("register the AppImage fixture");
    let (listed, code) = call(&mut engine, &["list"], false);
    assert_eq!(code, 0, "{listed}");
    assert_eq!(listed["packages"], json!([]));
    let args = Args::parse_from(["pkd", "--from", "appimage", "remove", name]);
    let mut reviewed = Vec::new();
    let (data, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut |ops| {
            reviewed.extend_from_slice(ops);
            false
        },
        &mut ignore,
    );
    assert_eq!(code, 7, "{data}");
    assert_eq!(reviewed, [Operation::Remove(id)]);
}

#[test]
fn inventory_only_installs_and_upgrades_fail_before_confirmation_or_activity_events() {
    for command in ["install", "upgrade"] {
        for yes in [false, true] {
            let mut engine = Engine::default();
            engine
                .register(Fixture {
                    backend: "macos-apps".into(),
                    installed: true,
                    fail: None,
                    read_failure: None,
                    verified: true,
                })
                .unwrap();
            let mut argv = vec!["pkd", command, "--from", "macos-apps", "fixture"];
            if yes {
                argv.push("--yes");
            }
            let args = Args::try_parse_from(argv).unwrap();
            let mut events = vec![];
            let (data, code) = dispatch(
                &mut engine,
                &args,
                &Cancellation::default(),
                &mut decline,
                &mut record(&mut events),
            );
            assert_ne!(code, 0);
            assert_eq!(
                data["error"]["Unsupported"]["backend"], "macos-apps",
                "{data}"
            );
            assert!(data.get("operations").is_none(), "{data}");
            assert!(events.is_empty());
        }
    }
}
#[test]
fn help_completions_and_the_update_commands() {
    use clap::CommandFactory;
    // `update` is no longer another name for `refresh`.
    let args = Args::try_parse_from(["pkd", "refresh"]).unwrap();
    assert!(matches!(args.command, Some(Commands::Refresh)));
    let args = Args::try_parse_from(["pkd", "update", "vim", "--allow-removals"]).unwrap();
    assert!(matches!(
        args.command,
        Some(Commands::Update { names, allow_removals: true }) if names == ["vim"]
    ));
    let mut command = Args::command();
    let help = command.render_long_help().to_string();
    assert!(
        help.contains("Examples:") && help.contains("pkd refresh") && help.contains("pkd update"),
        "{help}"
    );
    assert!(!help.contains("[alias: update]"), "{help}");
    assert!(!help.contains("homebrew-cask"), "{help}");
    // Everyday commands come first.
    let order: Vec<_> = command
        .get_subcommands()
        .map(|c| c.get_name().to_string())
        .collect();
    assert_eq!(&order[..4], ["search", "info", "install", "remove"]);
    for (shell, marker) in [
        (Shell::Bash, "complete -F"),
        (Shell::Zsh, "#compdef pkd"),
        (Shell::Fish, "complete -c pkd"),
    ] {
        let mut script = Vec::new();
        completions(shell, &mut script);
        let script = String::from_utf8(script).unwrap();
        assert!(
            script.contains(marker) && script.contains("refresh") && script.contains("update"),
            "{script}"
        );
    }
    assert!(Args::try_parse_from(["pkd", "completions", "powershell"]).is_err());
    assert_eq!(
        run(&Args::try_parse_from(["pkd", "completions", "bash"]).unwrap()),
        0
    );
    assert!(working_label(&Commands::Completions { shell: Shell::Fish }).is_none());
}
#[test]
fn every_command_succeeds_and_writes_need_confirmation() {
    assert!(Args::try_parse_from(["pkd", "clean", "--authenticate"]).is_err());
    let mut engine = engine();
    for args in [
        vec!["sources"],
        vec!["search", "fixture"],
        vec!["list"],
        vec!["info", "fixture"],
        vec!["install", "fixture", "fixture"],
        vec!["upgrade", "fixture"],
        vec!["upgrade"],
        vec!["update"],
        vec!["refresh"],
        vec!["remove", "fixture"],
        vec!["clean"],
        vec!["clean", "apt:orphans"],
    ] {
        assert_eq!(call(&mut engine, &args, true).1, 0, "{args:?}");
    }
    assert_eq!(call(&mut engine, &["install", "fixture"], false).1, 7);
    assert_eq!(call(&mut engine, &["clean", "apt:orphans"], false).1, 7);
    assert_eq!(call(&mut engine, &["clean", "missing:plan"], true).1, 3);
    let cleaned = call(&mut engine, &["clean", "--all"], true);
    assert_eq!(cleaned.1, 0);
    assert_eq!(
        cleaned.0["operations"][0]["operation"],
        json!({"clean":{"backend":"apt","key":"orphans"}})
    );
    // Data goes only when named.
    assert_eq!(cleaned.0["operations"].as_array().unwrap().len(), 1);
    let volumes = call(&mut engine, &["clean", "apt:volumes"], true);
    assert_eq!(volumes.1, 0);
    assert_eq!(
        volumes.0["operations"][0]["operation"],
        json!({"clean":{"backend":"apt","key":"volumes"}})
    );
    // An installed app's data isn't listed, but goes by its key.
    let data = call(&mut engine, &["clean", "apt:data:fixture"], true);
    assert_eq!(data.1, 0);
    assert_eq!(
        data.0["operations"][0]["operation"],
        json!({"clean":{"backend":"apt","key":"data:fixture"}})
    );
    assert_eq!(call(&mut engine, &["clean", "apt:data:missing"], true).1, 3);
    // A task is always named with its source.
    assert_eq!(call(&mut engine, &["clean", "fixture"], true).1, 3);
    assert_eq!(call(&mut engine, &["--scope", "user", "clean"], true).1, 2);
    assert_eq!(
        call(&mut engine, &["--yes", "install", "fixture"], false).1,
        0
    );
    assert_eq!(call(&mut engine, &["doctor"], false).1, 2);
    assert_eq!(call(&mut engine, &["info", "missing"], false).1, 3);
    let (missing, code) = call(&mut engine, &["install", "missing"], true);
    assert_eq!(code, 3);
    assert!(missing.get("offers").is_none(), "{missing}");
    assert_eq!(
        missing["message"],
        "No package has that exact name. Use `pkd search` to find it."
    );
    assert_eq!(
        call(&mut engine, &["--arch", "foreign", "upgrade"], true).0["operations"],
        json!([])
    );
    assert_eq!(
        call(&mut engine, &["upgrade"], true).0["operations"][0]["operation"],
        json!({"upgrade_all":{"backend":"apt"}})
    );
    let args = Args::parse_from(["pkd", "--auth", "polkit", "sources"]);
    assert!(matches!(
        Authorization::from(args.auth),
        Authorization::Polkit
    ));
    assert!(matches!(
        Authorization::from(Auth::Sudo),
        Authorization::SudoNonInteractive
    ));

    let mut failed_discovery = Engine::default();
    failed_discovery
        .register(Fixture {
            read_failure: Some(ExecutionError::TimedOut.into()),
            verified: true,
            backend: "apt".into(),
            installed: true,
            fail: None,
        })
        .unwrap();
    assert_eq!(call(&mut failed_discovery, &["clean"], true).1, 8);
    assert_ne!(call(&mut failed_discovery, &["clean", "--all"], true).1, 0);

    let mut failed_write = Engine::default();
    failed_write
        .register(Fixture {
            read_failure: None,
            verified: true,
            backend: "apt".into(),
            installed: true,
            fail: Some(ExecutionError::LockBusy.into()),
        })
        .unwrap();
    assert_ne!(call(&mut failed_write, &["clean", "--all"], true).1, 0);
}
#[test]
fn inspection_commands_are_read_only_and_preserve_report_shapes() {
    assert_eq!(inspection_sources(&[]), ["apt", "dnf", "pacman", "zypper"]);
    assert_eq!(
        inspection_sources(&["flatpak".into(), "apt".into()]),
        ["apt"]
    );
    assert!(inspection_sources(&["flatpak".into()]).is_empty());
    let mut engine = engine();
    let (inspected, code) = call(&mut engine, &["inspect", "pkgdeck-fixture-missing"], false);
    assert_eq!(code, 0);
    assert_eq!(
        inspected["inspection"]["command"],
        "pkgdeck-fixture-missing"
    );
    assert!(inspected["inspection"]["resolved"].is_null());
    let (invalid, code) = call(&mut engine, &["inspect", "../outside"], false);
    assert_eq!(code, 1);
    assert!(invalid["error"].is_object());
    let (audited, code) = call(&mut engine, &["audit"], false);
    assert_eq!(code, 0);
    assert!(audited["audit"]["installed_copies"].is_array());
    assert_eq!(
        audited["audit"]["installed_copies"][0]["package"]["backend"],
        "apt"
    );
    let mut user = fixture("flatpak").package();
    user.id.scope = InstallScope::User.native();
    engine
        .register(
            pkgdeck_core::fake::Fake::new("flatpak", &[Capability::Installed]).listing(vec![user]),
        )
        .expect("register a separate user installation");
    for (scope, backend) in [("system", "apt"), ("user", "flatpak")] {
        let (audit, code) = call(&mut engine, &["--scope", scope, "audit"], false);
        assert_eq!(code, 0, "{audit}");
        let copies = audit["audit"]["installed_copies"]
            .as_array()
            .expect("scoped inventory");
        assert_eq!(copies.len(), 1, "{audit}");
        assert_eq!(copies[0]["package"]["backend"], backend);
    }
    let mut unavailable = Engine::default();
    unavailable
        .register(Fixture {
            backend: "dnf".into(),
            installed: false,
            fail: None,
            read_failure: Some(EngineError::Unavailable {
                backend: "dnf".into(),
                reason: "synthetic missing manager".into(),
            }),
            verified: true,
        })
        .unwrap();
    let (implicit, code) = call(
        &mut unavailable,
        &["inspect", "pkgdeck-fixture-missing"],
        false,
    );
    assert_eq!(code, 0);
    assert!(implicit["failures"].as_array().unwrap().is_empty());
    let (explicit, code) = call(
        &mut unavailable,
        &["--from", "dnf", "inspect", "pkgdeck-fixture-missing"],
        false,
    );
    assert_eq!(code, 8);
    assert_eq!(explicit["failures"].as_array().unwrap().len(), 1);
}
#[test]
fn a_listed_data_task_is_not_added_to_the_plan_twice() {
    let item = CleanupItem {
        id: CleanupId {
            backend: "flatpak".into(),
            key: "data:org.example.Fixture".into(),
        },
        kind: CleanupKind::Data,
        title: "Fixture data".into(),
        summary: "Synthetic data directory".into(),
        preview: "fixture data only".into(),
        bytes: None,
        restorable: true,
    };
    let mut engine = Engine::default();
    engine
        .register(
            pkgdeck_core::fake::Fake::new("flatpak", &[Capability::Clean]).cleaning(vec![item]),
        )
        .expect("register the fixture cleanup source");
    let (data, code) = call(
        &mut engine,
        &["clean", "flatpak:data:org.example.Fixture"],
        true,
    );
    assert_eq!(code, 0, "{data}");
    let operations = data["operations"].as_array().expect("cleanup results");
    assert_eq!(operations.len(), 1, "{data}");
    assert_eq!(
        operations[0]["operation"],
        json!({"clean":{"backend":"flatpak","key":"data:org.example.Fixture"}})
    );
}

#[test]
fn apt_review_only_reports_nonempty_parts_of_the_plan() {
    let mut events = vec![];
    let args = Args::try_parse_from(["pkd", "upgrade"]).expect("upgrade command");
    let (_, code) = dispatch(
        &mut engine(),
        &args,
        &Cancellation::default(),
        &mut decline,
        &mut record(&mut events),
    );
    assert_eq!(code, 7, "the fixture declined the review");
    assert!(
        matches!(
            events.as_slice(),
            [Event::Progress {
                progress: Progress::Message(message), ..
            }] if message == "Update (1): fixture"
        ),
        "{events:?}"
    );
}

#[test]
fn apt_removals_require_separate_cli_consent() {
    let mut engine = Engine::default();
    engine
        .register(Fixture {
            backend: "apt".into(),
            installed: true,
            fail: None,
            read_failure: None,
            verified: false,
        })
        .unwrap();
    let (blocked, code) = call(&mut engine, &["--yes", "upgrade"], true);
    assert_eq!(code, 2);
    assert_eq!(blocked["error"], "apt_removals_require_consent");
    assert_eq!(blocked["plan"]["removals"], json!(["old-fixture"]));
    assert_eq!(
        call(&mut engine, &["--yes", "upgrade", "--allow-removals"], true).1,
        0
    );
}

#[test]
fn apt_upgrades_refuse_kept_back_targets_and_downgrade_plans() {
    use pkgdeck_core::backends::{Apt, Transport};
    use pkgdeck_core::process::Completion;
    use std::ffi::OsString;

    struct AptPlan(&'static str);

    fn completed(stdout: Vec<u8>) -> Completion {
        Completion {
            code: Some(0),
            signal: None,
            stdout,
            stderr: vec![],
            truncated: false,
            cancellation_deferred: false,
        }
    }

    impl Transport for AptPlan {
        fn apt_query(
            &self,
            mode: &str,
            _: &str,
            _: &str,
            _: &Cancellation,
        ) -> Result<Completion, ExecutionError> {
            if mode == "detect" {
                return Ok(completed(b"[]".to_vec()));
            }
            let mut source = fixture("apt");
            let details = source
                .details(&source.package().id, &Cancellation::default())
                .unwrap();
            Ok(completed(serde_json::to_vec(&[details]).unwrap()))
        }

        fn system_manager(
            &self,
            executable: &str,
            args: &[OsString],
            _: &Cancellation,
            write: bool,
        ) -> Result<Completion, ExecutionError> {
            assert_eq!(executable, "apt-get");
            assert!(!write && args[0] == "--simulate" && args.last().unwrap() == "dist-upgrade");
            Ok(completed(self.0.as_bytes().to_vec()))
        }
    }

    for (words, plan, reason) in [
        (
            ["--from", "apt", "upgrade", "fixture"],
            "0 upgraded, 0 newly installed, 0 to remove and 1 not upgraded.\n",
            "APT kept back fixture.",
        ),
        (
            ["--yes", "--from=apt", "upgrade", "--allow-removals"],
            concat!(
                "1 upgraded, 0 newly installed, 1 downgraded, 0 to remove and 0 not upgraded.\n",
                "Inst fixture [1.0] (2.0 Synthetic [all])\n",
                "Inst dependency [2.0] (1.0 Synthetic [all])\n",
            ),
            "APT would downgrade installed packages.",
        ),
    ] {
        let mut engine = Engine::default();
        engine.register(Apt::new(AptPlan(plan))).unwrap();
        let (data, code) = call(&mut engine, &words, true);
        assert_eq!(code, 1, "{data}");
        assert_eq!(data["error"]["Refused"]["backend"], "apt", "{data}");
        assert!(
            data["message"]
                .as_str()
                .is_some_and(|message| message.contains(reason)),
            "{data}"
        );
    }
}

#[test]
fn source_ambiguity_partial_results_and_exit_codes() {
    let mut engine = engine();
    engine
        .register(Fixture {
            read_failure: None,
            verified: true,
            backend: "homebrew".into(),
            installed: true,
            fail: Some(ExecutionError::AuthorizationDenied.into()),
        })
        .unwrap();
    assert_eq!(call(&mut engine, &["install", "fixture"], true).1, 4);
    assert_eq!(
        call(&mut engine, &["--from", "apt", "install", "fixture"], true).1,
        0
    );
    assert_eq!(call(&mut engine, &["refresh"], true).1, 8);
    // A full update stops when a source couldn't refresh.
    let (data, code) = call(&mut engine, &["update"], true);
    assert_eq!(code, 4, "{data}");
    assert_eq!(data["error"]["Incomplete"][0]["backend"], "homebrew");
    assert_eq!(data["refresh"]["operations"].as_array().unwrap().len(), 2);
    assert_eq!(
        call(
            &mut engine,
            &["--from", "homebrew", "install", "fixture"],
            true
        )
        .1,
        5
    );
    for (error, code) in [
        (EngineError::Cancelled, 7),
        (ExecutionError::AuthorizationCancelled.into(), 7),
        (ExecutionError::LockBusy.into(), 6),
        (ExecutionError::TimedOut.into(), 1),
        (EngineError::Incomplete(vec![]), 4),
    ] {
        assert_eq!(error_code(&error), code);
    }
    // Changes PkgDeck left alone don't fail a batch.
    let building = || -> Result<OperationOutcome, EngineError> {
        Err(EngineError::Refused {
            backend: "apt".into(),
            refusal: Refusal::Building,
        })
    };
    let done = || Ok(OperationOutcome::default());
    let busy = || Err(ExecutionError::LockBusy.into());
    assert_eq!(exit_code(&[building()]), 0);
    assert_eq!(exit_code(&[done(), building()]), 0);
    assert_eq!(exit_code(&[building(), busy()]), 6);
    assert_eq!(exit_code(&[done(), building(), busy()]), 8);
    assert_eq!(exit_code(&[done(), busy()]), 8);
}

#[test]
fn search_hides_guesses_preserves_partial_results_and_keeps_explicit_install() {
    let mut engine = engine();
    engine
        .register(Fixture {
            backend: "cargo".into(),
            installed: false,
            fail: None,
            read_failure: None,
            verified: false,
        })
        .unwrap();
    let (report, code) = call(&mut engine, &["search", "fixture"], false);
    assert_eq!(code, 0);
    assert_eq!(report["packages"].as_array().unwrap().len(), 1);
    assert_eq!(report["packages"][0]["id"]["backend"], "apt");
    assert_eq!(
        call(
            &mut engine,
            &["--from", "cargo", "install", "fixture"],
            true
        )
        .1,
        0
    );
    engine
        .register(Fixture {
            backend: "flatpak".into(),
            installed: false,
            fail: None,
            read_failure: Some(ExecutionError::TimedOut.into()),
            verified: true,
        })
        .unwrap();
    let (report, code) = call(&mut engine, &["search", "fixture"], false);
    assert_eq!(code, 8);
    assert_eq!(report["packages"].as_array().unwrap().len(), 2);
    assert_eq!(report["failures"].as_array().unwrap().len(), 1);
    assert_eq!(report["failures"][0]["backend"], "flatpak");
    assert_eq!(call(&mut engine, &["upgrade"], true).1, 4);
}

#[test]
fn registry_guesses_never_make_a_typed_name_ambiguous() {
    let guess = |backend: &str| Fixture {
        backend: backend.into(),
        installed: false,
        fail: None,
        read_failure: None,
        verified: false,
    };
    let mut engine = engine();
    engine.register(guess("cargo")).unwrap();
    engine.register(guess("npm")).unwrap();
    let args = Args::try_parse_from(["pkd", "install", "fixture"]).unwrap();
    let mut notes = vec![];
    let (data, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut |operations| {
            assert!(matches!(operations, [Operation::Install(id)] if id.backend == "apt"));
            true
        },
        &mut |event| {
            if let Event::Progress {
                progress: Progress::Message(message),
                ..
            } = event
            {
                notes.push(message);
            }
        },
    );
    assert_eq!(code, 0, "{data}");
    assert!(
        notes.contains(
            &"Cargo and npm may also have this name. To use one of them instead, add --from cargo or --from npm."
                .to_string()
        ),
        "{notes:?}"
    );
    assert_eq!(call(&mut engine, &["info", "fixture"], false).1, 0);
    let mut one = self::engine();
    one.register(guess("npm")).unwrap();
    let mut notes = vec![];
    let (_, code) = dispatch(
        &mut one,
        &args,
        &Cancellation::default(),
        &mut |_| true,
        &mut |event| {
            if let Event::Progress {
                progress: Progress::Message(message),
                ..
            } = event
            {
                notes.push(message);
            }
        },
    );
    assert_eq!(code, 0);
    assert!(
        notes.contains(
            &"npm may also have this name. To use it instead, add --from npm.".to_string()
        ),
        "{notes:?}"
    );

    let mut guesses = Engine::default();
    for backend in ["cargo", "npm", "pipx"] {
        guesses.register(guess(backend)).unwrap();
    }
    let (data, code) = call(&mut guesses, &["install", "fixture"], true);
    assert_eq!(code, 3);
    assert_eq!(data["offers"], json!(["cargo", "npm", "pipx"]));
    assert_eq!(
        data["message"],
        "No package named fixture was found. PkgDeck can't confirm names in Cargo, npm, and pipx, but they can try to install it by name: add --from cargo, --from npm, or --from pipx."
    );
    let (data, code) = call(&mut guesses, &["info", "fixture"], false);
    assert_eq!(code, 3);
    assert!(data.get("offers").is_none());
    // A single guess is still a usable install target, and --from pins it.
    let mut single = Engine::default();
    single.register(guess("npm")).unwrap();
    let (data, code) = call(&mut single, &["install", "fixture"], true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(
        call(
            &mut guesses,
            &["--from", "pipx", "install", "fixture"],
            true
        )
        .1,
        0
    );
    assert_eq!(from_flags(&["npm".into()]), "--from npm");
    assert_eq!(source_list(&["pipx".into()]), "pipx");
    assert_eq!(source_list(&[]), "");
    assert_eq!(from_flags(&[]), "");
}

#[test]
fn every_reading_command_names_what_it_is_doing() {
    for (words, label) in [
        (vec!["search", "vim"], "Searching for vim"),
        (vec!["info", "vim"], "Looking up vim"),
        (vec!["inspect", "vim"], "Inspecting vim"),
        (vec!["list"], "Reading installed packages"),
        (
            vec!["inventory", "preview", "saved.json"],
            "Reading installed packages",
        ),
        (vec!["audit"], "Looking for duplicates and leftovers"),
        (vec!["sources"], "Checking package managers"),
        (vec!["refresh"], "Checking for updates"),
        (vec!["update"], "Checking for updates"),
        (vec!["upgrade"], "Reading available updates"),
        (vec!["upgrade", "vim"], "Finding packages"),
        (vec!["install", "vim"], "Finding packages"),
        (vec!["remove", "vim"], "Finding packages"),
        (vec!["clean"], "Looking for cleanup tasks"),
        (vec!["repos"], "Reading repositories"),
    ] {
        let args = Args::try_parse_from(std::iter::once("pkd").chain(words)).unwrap();
        assert_eq!(
            working_label(args.command.as_ref().unwrap()).unwrap(),
            label
        );
    }
    let doctor = Args::try_parse_from(["pkd", "doctor"]).unwrap();
    assert!(working_label(doctor.command.as_ref().unwrap()).is_none());
}
/// A source that lists packages but has nothing to refresh.
fn no_refresh(id: &str) -> pkgdeck_core::fake::Fake {
    pkgdeck_core::fake::Fake::new(id, &[Capability::Search, Capability::Installed])
}
#[test]
fn refresh_refreshes_only_capable_sources_without_asking() {
    let mut engine = engine();
    engine.register(no_refresh("npm")).unwrap();
    let args = Args::try_parse_from(["pkd", "refresh"]).unwrap();
    assert!(!args.command.as_ref().unwrap().writes());
    let (data, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut decline,
        &mut ignore,
    );
    assert_eq!(code, 0, "{data}");
    assert_eq!(
        data["operations"],
        json!([{"operation":{"refresh":{"backend":"apt"}},"result":{"Ok":{"cancellation_deferred":false}}}])
    );
    assert_eq!(data["updates"][0]["id"]["backend"], "apt");
    // A source without package lists, even asked for by name, checks
    // for updates as it lists.
    let mut engine = Engine::default();
    engine.register(no_refresh("npm")).unwrap();
    let (data, code) = call(&mut engine, &["--from", "npm", "refresh"], true);
    assert_eq!((code, &data["operations"]), (0, &json!([])), "{data}");
    let (data, code) = call(&mut engine, &["--from", "npm", "update"], true);
    assert_eq!((code, &data["operations"]), (0, &json!([])), "{data}");
}

#[test]
fn refresh_skips_a_missing_source_unless_it_was_requested() {
    let unavailable = || {
        pkgdeck_core::fake::Fake::new("npm", &[Capability::Refresh, Capability::Installed])
            .unavailable("fixture manager is not installed")
    };
    let mut all = engine();
    all.register_optional(Box::new(unavailable()))
        .expect("register optional npm");
    let (data, code) = call(&mut all, &["refresh"], false);
    assert_eq!(code, 0, "{data}");
    let operations = data["operations"].as_array().expect("refresh operations");
    assert_eq!(operations.len(), 1, "{data}");
    assert_eq!(operations[0]["operation"]["refresh"]["backend"], "apt");

    // A known manager can become unavailable after the engine was
    // built. Running a general refresh still refreshes the others.
    let mut all = engine();
    all.register(unavailable()).expect("register known npm");
    let (data, code) = call(&mut all, &["refresh"], false);
    assert_eq!(code, 8, "{data}");
    assert_eq!(
        data["operations"][0]["operation"]["refresh"]["backend"],
        "apt"
    );
    assert_eq!(data["failures"][0]["backend"], "npm");

    let mut named = Engine::default();
    named
        .register(unavailable())
        .expect("register requested npm");
    let (data, code) = call(&mut named, &["--from", "npm", "refresh"], false);
    assert_ne!(code, 0, "{data}");
    assert_eq!(data["error"]["Unavailable"]["backend"], "npm");
    assert_eq!(
        data["error"]["Unavailable"]["reason"],
        "fixture manager is not installed"
    );
}

#[test]
fn refresh_keeps_apt_holdbacks_separate_from_available_and_current_packages() {
    let package = |name: &str, update| {
        let mut pkg = fixture("apt").package();
        pkg.id.name = name.into();
        pkg.update = update;
        pkg
    };
    let mut engine = Engine::default();
    engine
        .register(
            pkgdeck_core::fake::Fake::new("apt", &[Capability::Installed, Capability::Refresh])
                .listing(vec![
                    package("kept", UpdateAvailability::KeptBack),
                    package("ready", UpdateAvailability::Available),
                    package("current", UpdateAvailability::Current),
                ]),
        )
        .expect("register the APT fixture");
    let (data, code) = call(&mut engine, &["refresh"], false);
    assert_eq!(code, 0, "{data}");
    let held = data["kept_back"].as_array().expect("held packages");
    let ready = data["updates"].as_array().expect("ready packages");
    assert_eq!((held.len(), ready.len()), (1, 1), "{data}");
    assert_eq!(held[0]["id"]["name"], "kept");
    assert_eq!(ready[0]["id"]["name"], "ready");
    assert_eq!(data["waiting"], json!([]));
}

#[test]
fn shared_homebrew_refresh_does_not_take_the_result_of_another_manager() {
    let mut engine = Engine::default();
    let apt = pkgdeck_core::fake::Fake::new("apt", &[Capability::Installed, Capability::Refresh])
        .answering(Err(ExecutionError::LockBusy.into()));
    engine.register(apt).expect("register APT");
    for id in ["homebrew", "homebrew-cask"] {
        engine
            .register(Indexed::new(id, true, false))
            .expect("register Homebrew source");
    }
    let (data, code) = call(&mut engine, &["refresh"], false);
    assert_eq!(code, 8, "{data}");
    let operations = data["operations"].as_array().expect("all refresh results");
    assert_eq!(operations.len(), 3, "{data}");
    for result in operations {
        let backend = result["operation"]["refresh"]["backend"]
            .as_str()
            .expect("backend ID");
        assert_eq!(
            result["result"].get("Ok").is_some(),
            backend != "apt",
            "{result}"
        );
    }
}

#[test]
fn search_list_and_export_respect_scope_when_a_source_has_both_scopes() {
    let package = |name: &str, scope, architecture: &str| {
        let mut package = fixture("flatpak").package();
        package.id.name = name.into();
        package.id.scope = scope;
        package.id.architecture = architecture.into();
        package
    };
    let user = InstallScope::User.native();
    let mut engine = Engine::default();
    engine
        .register(
            pkgdeck_core::fake::Fake::new("flatpak", &[Capability::Search, Capability::Installed])
                .listing(vec![
                    package("user-native", user.clone(), "x86_64"),
                    package("user-other-arch", user, "aarch64"),
                    package("system-native", Scope::System, "x86_64"),
                ]),
        )
        .expect("register both Flatpak installations");
    for argv in [
        &["--scope", "user", "list"][..],
        &["--scope", "user", "search", "user"],
    ] {
        let (data, code) = call(&mut engine, argv, false);
        assert_eq!(code, 0, "{data}");
        let packages = data["packages"].as_array().expect("user packages");
        assert_eq!(packages.len(), 2, "{data}");
        assert!(
            packages
                .iter()
                .all(|p| p["id"]["scope"].get("user").is_some()),
            "{data}"
        );
    }
    let dir = scratch_dir("export-scope-and-architecture");
    std::fs::create_dir_all(&dir).expect("create directory for the export");
    let path = dir.join("packages.json");
    let (data, code) = call(
        &mut engine,
        &[
            "--scope",
            "user",
            "--arch",
            "x86_64",
            "inventory",
            "export",
            path.to_str().expect("UTF-8 manifest path"),
        ],
        false,
    );
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["manifest_export"]["packages"], 1, "{data}");
    let saved = std::fs::read_to_string(path).expect("exported manifest");
    assert!(saved.contains("user-native"), "{saved}");
    std::fs::remove_dir_all(dir).expect("remove manifest fixture");
}

#[test]
fn info_does_not_offer_unverified_registry_names() {
    let mut engine = engine();
    engine
        .register(Fixture {
            backend: "npm".into(),
            installed: false,
            fail: None,
            read_failure: None,
            verified: false,
        })
        .expect("register the fixture registry");
    let args = Args::parse_from(["pkd", "info", "fixture"]);
    let selection = select(
        &mut engine,
        &args,
        "fixture",
        Lookup::Details,
        &Cancellation::default(),
    );
    assert_eq!(selection.result.expect("confirmed package").backend, "apt");
    assert!(selection.offers.is_empty());
}

/// A source with an update index, like macOS updates or Homebrew: it
/// fetches only during an update check or its own refresh, and shows
/// its one package, `indexed`, as updatable only once it has fetched.
struct Indexed {
    id: &'static str,
    refresh: bool,
    fail: bool,
    armed: bool,
    fetched: bool,
    fetches: std::sync::Arc<std::sync::atomic::AtomicU32>,
}
impl Indexed {
    fn new(id: &'static str, refresh: bool, fail: bool) -> Self {
        Self {
            id,
            refresh,
            fail,
            armed: false,
            fetched: false,
            fetches: Default::default(),
        }
    }
    fn fetch(&mut self) {
        self.fetches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.fetched = true;
    }
}
impl Backend for Indexed {
    fn id(&self) -> &str {
        self.id
    }
    fn capabilities(&self) -> &[Capability] {
        if self.refresh {
            &[
                Capability::Installed,
                Capability::Upgrade,
                Capability::Refresh,
            ]
        } else {
            &[Capability::Installed, Capability::Upgrade]
        }
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        Ok(Availability::Available)
    }
    fn has_update_index(&self) -> bool {
        true
    }
    fn arm_update_check(&mut self, token: Option<u64>) {
        self.armed = token.is_some();
    }
    fn refresh_update_index(&mut self, _: &Cancellation) -> Result<(), EngineError> {
        if !self.armed {
            return Ok(());
        }
        if self.fail {
            return Err(EngineError::InvalidResponse {
                backend: self.id.into(),
                reason: "synthetic fetch failure".into(),
            });
        }
        self.fetch();
        Ok(())
    }
    fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let mut package = fixture(self.id).package();
        package.id.name = "indexed".into();
        if !self.fetched {
            package.update = UpdateAvailability::Current;
        }
        Ok(vec![package])
    }
    fn execute(
        &mut self,
        op: &Operation,
        _: &Cancellation,
        _: &mut dyn FnMut(Progress),
    ) -> Result<OperationOutcome, EngineError> {
        if matches!(op, Operation::Refresh { .. }) {
            self.fetch();
        }
        Ok(OperationOutcome::default())
    }
}
#[test]
fn refresh_fetches_every_index_once_and_upgrade_never_fetches() {
    let scan = Indexed::new("macos-updates", false, false);
    let brew = Indexed::new("homebrew", true, false);
    let (scans, brews) = (scan.fetches.clone(), brew.fetches.clone());
    let count = |counter: &std::sync::Arc<std::sync::atomic::AtomicU32>| {
        counter.load(std::sync::atomic::Ordering::Relaxed)
    };
    let mut engine = Engine::default();
    engine.register(scan).unwrap();
    engine.register(brew).unwrap();
    // Before a refresh, upgrade finds nothing and fetches nothing.
    assert_eq!(
        call(&mut engine, &["upgrade"], true).0["operations"],
        json!([])
    );
    call(
        &mut engine,
        &["upgrade", "indexed", "--from", "homebrew"],
        true,
    );
    assert_eq!((count(&scans), count(&brews)), (0, 0));
    // Homebrew's refresh is its fetch; the scan has no refresh of its own.
    let (data, code) = call(&mut engine, &["refresh"], false);
    assert_eq!(code, 0, "{data}");
    assert_eq!((count(&scans), count(&brews)), (1, 1));
    assert_eq!(
        data["operations"][0]["operation"],
        json!({"refresh":{"backend":"homebrew"}})
    );
    let updated: Vec<_> = data["updates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| package["id"]["backend"].as_str().unwrap())
        .collect();
    assert_eq!(updated, ["homebrew", "macos-updates"]);
    // Upgrade then uses what the refresh found, without fetching.
    let (data, code) = call(&mut engine, &["upgrade"], true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["operations"].as_array().unwrap().len(), 2);
    assert_eq!((count(&scans), count(&brews)), (1, 1));
}
#[test]
fn upgrading_a_named_package_that_is_up_to_date_changes_nothing() {
    let mut engine = Engine::default();
    engine
        .register(Indexed::new("homebrew", true, false))
        .unwrap();
    let upgrade = ["upgrade", "indexed", "--from", "homebrew"];
    let (data, code) = call(&mut engine, &upgrade, true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["operations"], json!([]));
    // Once there's something newer, the same command updates it.
    call(&mut engine, &["refresh"], false);
    let (data, code) = call(&mut engine, &upgrade, true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["operations"].as_array().unwrap().len(), 1, "{data}");
    // A name nothing has still isn't found.
    let (_, code) = call(
        &mut engine,
        &["upgrade", "missing", "--from", "homebrew"],
        true,
    );
    assert_ne!(code, 0);
}
#[test]
fn both_homebrew_sources_share_one_brew_update() {
    let formulae = Indexed::new("homebrew", true, false);
    let casks = Indexed::new("homebrew-cask", true, false);
    let (formula_fetches, cask_fetches) = (formulae.fetches.clone(), casks.fetches.clone());
    let mut engine = Engine::default();
    engine.register(formulae).unwrap();
    engine.register(casks).unwrap();
    let (data, code) = call(&mut engine, &["refresh"], false);
    assert_eq!(code, 0, "{data}");
    let fetches = formula_fetches.load(std::sync::atomic::Ordering::Relaxed)
        + cask_fetches.load(std::sync::atomic::Ordering::Relaxed);
    assert_eq!(fetches, 1);
    // Both still read as refreshed.
    let refreshed: Vec<_> = data["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["operation"]["refresh"]["backend"].as_str().unwrap())
        .collect();
    assert_eq!(refreshed, ["homebrew", "homebrew-cask"]);
}
#[test]
fn update_refreshes_then_upgrades_with_one_review() {
    let mut engine = engine();
    let mut reviews = vec![];
    let args = Args::try_parse_from(["pkd", "update"]).unwrap();
    let (data, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut |operations| {
            reviews.push(operations.to_vec());
            true
        },
        &mut ignore,
    );
    assert_eq!(code, 0, "{data}");
    assert_eq!(
        reviews,
        [vec![Operation::UpgradeAll {
            backend: "apt".into()
        }]]
    );
    assert_eq!(
        data["refresh"]["operations"][0]["operation"],
        json!({"refresh":{"backend":"apt"}})
    );
    assert_eq!(
        data["operations"][0]["operation"],
        json!({"upgrade_all":{"backend":"apt"}})
    );
    // Declining keeps the refresh, which needed no approval.
    let (data, code) = call(&mut engine, &["update", "fixture"], false);
    assert_eq!(code, 7, "{data}");
    assert_eq!(data["refresh"]["operations"].as_array().unwrap().len(), 1);
    // Install and upgrade only sources still refuse before refreshing.
    let (data, code) = call(&mut engine, &["--from", "macos-apps", "update"], true);
    assert_eq!(code, 1);
    assert!(data.get("refresh").is_none(), "{data}");
}
#[test]
fn a_failed_fetch_stops_updates_from_its_source_only_when_named() {
    let mut engine = engine();
    engine
        .register(Indexed::new("macos-updates", false, true))
        .unwrap();
    let (data, code) = call(&mut engine, &["refresh"], false);
    assert_eq!(code, 8, "{data}");
    assert_eq!(data["failures"][0]["backend"], "macos-updates");
    // Nothing is upgraded in a full update.
    let (data, code) = call(&mut engine, &["update"], true);
    assert_eq!(code, 4, "{data}");
    assert_eq!(data["error"]["Incomplete"][0]["backend"], "macos-updates");
    // A named update goes on for other sources, as a partial result.
    let (data, code) = call(&mut engine, &["update", "fixture"], true);
    assert_eq!(code, 8, "{data}");
    assert_eq!(
        data["operations"][0]["operation"]["upgrade"]["backend"],
        "apt"
    );
    assert_eq!(data["refresh"]["failures"][0]["backend"], "macos-updates");
    let (data, code) = call(&mut engine, &["update", "indexed"], true);
    assert_eq!(code, 1, "{data}");
    assert_eq!(data["error"]["InvalidResponse"]["backend"], "macos-updates");
}
#[test]
fn upgrade_all_handles_empty_and_incomplete_installed_reports() {
    let mut empty = Engine::default();
    empty
        .register(Fixture {
            read_failure: None,
            verified: true,
            backend: "apt".into(),
            installed: false,
            fail: None,
        })
        .unwrap();
    assert_eq!(
        call(&mut empty, &["upgrade"], true).0["operations"],
        json!([])
    );
    let mut failed = Engine::default();
    failed
        .register(Fixture {
            read_failure: None,
            verified: true,
            backend: "apt".into(),
            installed: true,
            fail: Some(ExecutionError::TimedOut.into()),
        })
        .unwrap();
    assert_eq!(call(&mut failed, &["upgrade"], true).1, 1);
}
/// Installed with an update, but its plan and details can't be read,
/// and, when the flag is false, it can't even be detected.
struct Faulty(&'static str, bool);
impl Backend for Faulty {
    fn id(&self) -> &str {
        self.0
    }
    fn capabilities(&self) -> &[Capability] {
        &[
            Capability::Installed,
            Capability::Details,
            Capability::Upgrade,
            Capability::Refresh,
        ]
    }
    fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
        let failure = EngineError::InvalidResponse {
            backend: self.0.into(),
            reason: "synthetic detection failure".into(),
        };
        self.1.then_some(Availability::Available).ok_or(failure)
    }
    fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
        let mut package = Fixture {
            backend: self.0.into(),
            installed: true,
            fail: None,
            read_failure: None,
            verified: true,
        }
        .package();
        package.update = UpdateAvailability::Available;
        Ok(vec![package])
    }
    fn details(&mut self, _: &PackageId, _: &Cancellation) -> Result<PackageDetails, EngineError> {
        Err(EngineError::NotFound)
    }
    fn apt_upgrade_plan(&mut self, _: &Cancellation) -> Result<AptUpgradePlan, EngineError> {
        Err(ExecutionError::LockBusy.into())
    }
}
#[test]
fn plans_stop_on_unreadable_sources_plans_and_details() {
    let mut apt = Engine::default();
    apt.register(Faulty("apt", true)).unwrap();
    // The APT plan is read before anything runs.
    assert_eq!(call(&mut apt, &["--yes", "upgrade"], true).1, 6);
    let mut firmware = Engine::default();
    firmware.register(Faulty("fwupd", true)).unwrap();
    assert_eq!(call(&mut firmware, &["--yes", "upgrade"], true).1, 3);
    // A source asked for by name must be readable to refresh it.
    let mut broken = Engine::default();
    broken.register(Faulty("dnf", false)).unwrap();
    let (data, code) = call(&mut broken, &["--from", "dnf", "refresh"], true);
    assert_eq!(code, 1);
    assert_eq!(data["error"]["InvalidResponse"]["backend"], "dnf");
    assert_eq!(
        call(&mut broken, &["refresh"], true).0["operations"],
        json!([])
    );
}
#[test]
fn repository_and_read_only_cleanup_requests_are_refused() {
    let mut engine = engine();
    let (data, code) = call(&mut engine, &["repos"], false);
    assert_eq!(code, 2);
    assert_eq!(
        data["error"],
        "repository commands use the native repository service"
    );
    let mut inventory = Engine::default();
    inventory
        .register(Fixture {
            backend: "macos-apps".into(),
            installed: true,
            fail: None,
            read_failure: None,
            verified: true,
        })
        .unwrap();
    let (data, code) = call(&mut inventory, &["--yes", "clean", "--all"], true);
    assert_eq!(code, 1);
    assert_eq!(data["error"]["Unsupported"]["backend"], "macos-apps");
    assert_eq!(data["error"]["Unsupported"]["capability"], "clean");
    let args = Args::try_parse_from(["pkd", "install", "fixture"]).unwrap();
    let mut events = vec![];
    let (data, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut decline,
        &mut record(&mut events),
    );
    assert_eq!((code, &data["error"]), (7, &json!("confirmation_declined")));
    assert!(events.is_empty());
    let (_, code) = dispatch(
        &mut engine,
        &args,
        &Cancellation::default(),
        &mut |_| true,
        &mut record(&mut events),
    );
    assert_eq!(code, 0);
    assert!(matches!(events.last(), Some(Event::Finished { .. })));
}
#[test]
fn inventory_export_needs_a_complete_inventory_and_honors_one_source() {
    let path = std::env::temp_dir().join(format!(
        "pkgdeck inventory from {} {:?}.json",
        std::process::id(),
        std::thread::current().id()
    ));
    let path_text = path.to_str().unwrap();
    let mut failed = Engine::default();
    failed
        .register(Fixture {
            backend: "apt".into(),
            installed: true,
            fail: None,
            read_failure: Some(ExecutionError::TimedOut.into()),
            verified: true,
        })
        .unwrap();
    let (data, code) = call(&mut failed, &["inventory", "export", path_text], false);
    assert_eq!(code, 4, "{data}");
    assert!(!path.exists());
    let mut multiple = engine();
    multiple
        .register(fixture("homebrew"))
        .expect("another source has the same package name");
    let (data, code) = call(
        &mut multiple,
        &["--from", "apt", "inventory", "export", path_text, "fixture"],
        false,
    );
    assert_eq!(code, 0, "{data}");
    assert_eq!(manifest::read(&path).unwrap().packages[0].backend, "apt");
    std::fs::remove_file(path).unwrap();
}
#[test]
fn an_upgrade_only_counts_waiting_releases_that_match_its_flags() {
    let dir = scratch_dir("scoped-upgrade-wait");
    for (flags, waiting) in [
        (["--scope", "system", "--arch", "all"], 1),
        (["--scope", "user", "--arch", "all"], 0),
        (["--scope", "system", "--arch", "arm64"], 0),
    ] {
        let (mut engine, _) = waiting_engine(&dir);
        let arguments = flags.into_iter().chain(["upgrade"]).collect::<Vec<_>>();
        let (data, code) = call(&mut engine, &arguments, true);
        assert_eq!(code, 0, "{data}");
        assert_eq!(data["waiting"].as_u64().unwrap_or(0), waiting, "{data}");
    }
    std::fs::remove_dir_all(dir).expect("remove the release wait fixture");
}

#[test]
fn upgrade_plans_one_source_update_once_and_scope_or_arch_names_each_package() {
    let row = |name: &str| Package {
        id: PackageId {
            backend: "dnf".into(),
            name: name.into(),
            architecture: "amd64".into(),
            scope: Scope::System,
            remote: None,
            reference: None,
        },
        display_name: name.into(),
        summary: String::new(),
        installed_version: Some("1".into()),
        candidate_version: Some("2".into()),
        update: UpdateAvailability::Available,
        icon: None,
        component_ids: vec![],
        homepages: vec![],
        adopt_with: None,
        waiting_until: None,
    };
    let mut engine = Engine::default();
    engine
        .register(
            pkgdeck_core::fake::Fake::new(
                "dnf",
                &[
                    Capability::Installed,
                    Capability::Search,
                    Capability::Upgrade,
                ],
            )
            .listing(vec![row("one"), row("two")]),
        )
        .unwrap();
    // Two updates from one source make one source update.
    let (data, code) = call(&mut engine, &["upgrade"], true);
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["operations"].as_array().unwrap().len(), 1, "{data}");
    assert_eq!(
        data["operations"][0]["operation"],
        json!({"upgrade_all": {"backend": "dnf"}})
    );
    // A scope or architecture names each matching package instead.
    let (data, code) = call(
        &mut engine,
        &["--scope", "system", "--arch", "amd64", "upgrade"],
        true,
    );
    assert_eq!(code, 0, "{data}");
    let names: Vec<_> = data["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["operation"]["upgrade"]["name"].clone())
        .collect();
    assert_eq!(names, [json!("one"), json!("two")], "{data}");
    // Export keeps only packages of that scope and architecture.
    let path = std::env::temp_dir().join(format!(
        "pkgdeck inventory scoped {} {:?}.json",
        std::process::id(),
        std::thread::current().id()
    ));
    let path_text = path.to_str().unwrap();
    let (data, code) = call(
        &mut engine,
        &[
            "--scope",
            "system",
            "--arch",
            "amd64",
            "inventory",
            "export",
            path_text,
            "two",
        ],
        false,
    );
    assert_eq!(code, 0, "{data}");
    assert_eq!(manifest::read(&path).unwrap().packages[0].name, "two");
    let (data, code) = call(
        &mut engine,
        &["--arch", "arm64", "inventory", "export", path_text, "two"],
        false,
    );
    assert_ne!(code, 0, "{data}");
    std::fs::remove_file(path).unwrap();
}
#[test]
fn running_no_operations_records_no_activity() {
    let root = std::env::temp_dir().join(format!(
        "pkgdeck-cli-empty-history-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let history = History::new(root.join("activity.json"));
    let results = execute(
        &mut engine(),
        Some(&history),
        &[],
        vec![],
        &Cancellation::default(),
        &mut ignore,
    );
    assert!(results.is_empty());
    assert!(history.entries().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(root);
}
#[test]
fn approval_errors_stop_changes_and_history_records_each_outcome() {
    let root = std::env::temp_dir().join(format!(
        "pkgdeck-cli-history-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let history = History::new(root.join("activity.json"));
    let args = Args::try_parse_from(["pkd", "--yes", "install", "fixture"]).unwrap();
    let mut authorized = vec![];
    let (data, code) = dispatch_with(
        &mut engine(),
        &args,
        Some(&history),
        &Cancellation::default(),
        &mut decline,
        &mut |operations| {
            authorized.push(operations.len());
            Err(ExecutionError::AuthorizationDenied.into())
        },
        &mut ignore,
    );
    assert_eq!(code, 5, "{data}");
    assert_eq!(authorized, [1]);
    assert!(history.entries().unwrap().is_empty());
    // A refresh gets permission the same way.
    let refresh = Args::try_parse_from(["pkd", "refresh"]).unwrap();
    let (data, code) = dispatch_with(
        &mut engine(),
        &refresh,
        Some(&history),
        &Cancellation::default(),
        &mut decline,
        &mut |_| Err(ExecutionError::AuthorizationDenied.into()),
        &mut ignore,
    );
    assert_eq!(code, 5, "{data}");
    assert!(history.entries().unwrap().is_empty());
    for (fail, state) in [
        (None, State::Finished),
        (Some(EngineError::Cancelled), State::Cancelled),
        (Some(ExecutionError::LockBusy.into()), State::Failed),
    ] {
        let mut engine = Engine::default();
        engine
            .register(Fixture {
                backend: "apt".into(),
                installed: false,
                fail,
                read_failure: None,
                verified: true,
            })
            .unwrap();
        dispatch_with(
            &mut engine,
            &args,
            Some(&history),
            &Cancellation::default(),
            &mut decline,
            &mut |_| Ok(()),
            &mut ignore,
        );
        let entry = history.entries().unwrap().pop().unwrap();
        assert_eq!((entry.frontend.as_str(), entry.state), ("cli", state));
    }
    // A cleanup task a build uses is skipped, not failed, and Activity
    // keeps what it's called: once cleaned, it can't be found again.
    let mut engine = Engine::default();
    engine
        .register(Fixture {
            backend: "apt".into(),
            installed: true,
            fail: Some(EngineError::Refused {
                backend: "apt".into(),
                refusal: Refusal::Building,
            }),
            read_failure: None,
            verified: true,
        })
        .unwrap();
    let clean = Args::try_parse_from(["pkd", "--yes", "clean", "apt:orphans"]).unwrap();
    let (data, code) = dispatch_with(
        &mut engine,
        &clean,
        Some(&history),
        &Cancellation::default(),
        &mut decline,
        &mut |_| Ok(()),
        &mut ignore,
    );
    assert_eq!(code, 0, "{data}");
    assert_eq!(data["operations"][0]["skipped"], true, "{data}");
    let entry = history.entries().unwrap().pop().unwrap();
    assert_eq!(entry.outcomes, [activity::Outcome::Skipped]);
    assert_eq!(entry.names, [Some("Synthetic cleanup".to_owned())]);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn an_unsupported_search_is_reported_without_failing_other_results() {
    let mut engine = engine();
    engine
        .register(Fixture {
            read_failure: Some(EngineError::Unsupported {
                backend: "dnf".into(),
                capability: Capability::Search,
            }),
            ..fixture("dnf")
        })
        .expect("add another source");
    let (report, code) = call(&mut engine, &["search", "fixture"], false);
    assert_eq!(code, 0, "{report}");
    assert_eq!(report["packages"].as_array().expect("results").len(), 1);
    assert_eq!(report["failures"][0]["backend"], "dnf");
}

#[test]
fn leaving_the_command_releases_its_interrupt_handler() {
    let cancel = Cancellation::default();
    let id = signal_hook::flag::register(signal_hook::consts::SIGINT, cancel.flag())
        .expect("register interrupt handler");
    drop(SignalGuard(id));
    assert!(!signal_hook::low_level::unregister(id), "still registered");
}

#[test]
fn a_source_the_engine_cannot_build_is_reported() {
    let mut args = Args::try_parse_from(["pkd", "--json", "list"]).unwrap();
    args.from = vec!["synthetic-unknown".into()];
    assert_eq!(run(&args), 1);
    // A command without a working status, in text mode, fails the same way.
    let mut args = Args::try_parse_from(["pkd", "doctor"]).unwrap();
    args.from = vec!["synthetic-unknown".into()];
    assert_eq!(run(&args), 1);
}
#[test]
fn scope_applies_only_to_package_queries_and_changes() {
    for (words, scoped) in [
        (&["list"][..], true),
        (&["install", "vim"], true),
        (&["inventory", "export", "saved.json"], true),
        (&["upgrade"], true),
        (&["update"], true),
        (&["refresh"], false),
        (&["sources"], false),
        (&["doctor"], false),
        (&["clean"], false),
        (&["inventory", "preview", "saved.json"], false),
    ] {
        let args =
            Args::try_parse_from(std::iter::once("pkd").chain(words.iter().copied())).unwrap();
        assert_eq!(args.command.unwrap().takes_scope(), scoped, "{words:?}");
    }
}
