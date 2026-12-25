//! Error paths and less common native answers of the built-in backends,
//! driven through a scripted transport.
use pkgdeck_core::{backends::*, engine::*, host::AptAction, package::*, process::*};
use std::{
    ffi::OsString,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

type Reply = Result<Completion, ExecutionError>;
type Answer = dyn Fn(&str) -> Reply + Send + Sync;

/// Answers every native call from one closure keyed by a readable command
/// line: `tool arg…`, prefixed with `w:` for writes and `sys:` for system
/// Flatpak calls. Every command line is recorded.
#[derive(Clone)]
struct Script {
    answer: Arc<Answer>,
    calls: Arc<Mutex<Vec<String>>>,
    env: Vec<(&'static str, &'static str)>,
}
impl Script {
    fn new(answer: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Self {
        Self {
            answer: Arc::new(answer),
            calls: Arc::default(),
            env: vec![],
        }
    }
    fn with_env(mut self, name: &'static str, value: &'static str) -> Self {
        self.env.push((name, value));
        self
    }
    fn run(&self, line: String) -> Reply {
        self.calls.lock().unwrap().push(line.clone());
        (self.answer)(&line)
    }
    fn line(prefix: &str, tool: &str, args: &[OsString], write: bool) -> String {
        let mut line = String::new();
        if write {
            line.push_str("w:");
        }
        line.push_str(prefix);
        line.push_str(tool);
        for arg in args {
            line.push(' ');
            line.push_str(&arg.to_string_lossy());
        }
        line
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}
impl Transport for Script {
    fn apt_query(&self, mode: &str, query: &str, arch: &str, _: &Cancellation) -> Reply {
        self.run(format!("apt-query {mode} {query} {arch}"))
    }
    fn apt_write(&self, action: AptAction, _: &Cancellation) -> Reply {
        self.run(format!("w:apt {action:?}"))
    }
    fn brew(&self, args: &[OsString], _: &Cancellation, write: bool) -> Reply {
        self.run(Self::line("", "brew", args, write))
    }
    fn flatpak(&self, args: &[OsString], _: &Cancellation, write: bool, system: bool) -> Reply {
        self.run(Self::line(
            if system { "sys:" } else { "" },
            "flatpak",
            args,
            write,
        ))
    }
    fn flatpak_unused(&self, _: &Cancellation) -> Reply {
        self.run("flatpak-unused".into())
    }
    fn flatpak_remote_keys(&self, system: bool, remote: &str) -> Option<Vec<u8>> {
        let place = if system { "system" } else { "user" };
        self.calls
            .lock()
            .unwrap()
            .push(format!("keys:{place}:{remote}"));
        let keyless = self.env.contains(&("KEYLESS", remote));
        (!keyless).then(|| b"signing keys".to_vec())
    }
    fn system_flatpak_writable(&self) -> bool {
        !self.env.iter().any(|(name, _)| *name == "READ_ONLY_SYSTEM")
    }
    fn env(&self, name: &str) -> Option<OsString> {
        self.env
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.into())
    }
    fn dev_tool(
        &self,
        executable: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Reply {
        self.run(Self::line("", executable, args, write))
    }
    fn venv_pip(
        &self,
        _: &std::path::Path,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Reply {
        self.run(Self::line("", "pip", args, write))
    }
    fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        _: &Cancellation,
        write: bool,
    ) -> Reply {
        self.run(Self::line("", executable, args, write))
    }
}

/// Only the transport's defaults.
struct Bare;
impl Transport for Bare {}

fn exit(code: i32, stdout: &str) -> Reply {
    Ok(Completion {
        code: Some(code),
        signal: None,
        stdout: stdout.as_bytes().to_vec(),
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    })
}
fn ok(stdout: &str) -> Reply {
    exit(0, stdout)
}
fn failed(code: i32) -> Reply {
    Err(ExecutionError::Failed(Completion {
        code: Some(code),
        signal: None,
        stdout: vec![],
        stderr: b"native failure".to_vec(),
        truncated: false,
        cancellation_deferred: false,
    }))
}
fn cleanup_id(backend: &str, key: &str) -> CleanupId {
    CleanupId {
        backend: backend.into(),
        key: key.into(),
    }
}
fn system_id(backend: &str, name: &str, architecture: &str) -> PackageId {
    PackageId {
        backend: backend.into(),
        name: name.into(),
        architecture: architecture.into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    }
}
fn run(backend: &mut dyn Backend, operation: &Operation) -> Result<OperationOutcome, EngineError> {
    backend.execute(operation, &Cancellation::default(), &mut |_| {})
}
fn native_failure(result: Result<impl std::fmt::Debug, EngineError>, code: i32) {
    match result {
        Err(EngineError::Execution(ExecutionError::Failed(completion))) => {
            assert_eq!(completion.code, Some(code))
        }
        other => panic!("expected a failed native command, got {other:?}"),
    }
}
fn invalid_response(result: Result<impl std::fmt::Debug, EngineError>, expected: &str) {
    match result {
        Err(EngineError::InvalidResponse { reason, .. }) => {
            assert!(reason.contains(expected), "{reason}")
        }
        other => panic!("expected {expected:?}, got {other:?}"),
    }
}

#[test]
fn transport_defaults_refuse_previews_and_grouped_writes() {
    let cancel = Cancellation::default();
    let disabled = |result: Reply, expected: &str| match result {
        Err(ExecutionError::Disabled(reason)) => assert_eq!(reason, expected),
        other => panic!("expected {expected:?}, got {other:?}"),
    };
    assert_eq!(Bare.flatpak_remote_keys(false, "x"), None);
    disabled(
        Bare.apt_write_group(&[AptAction::Install("x".into())], &cancel),
        "grouped APT transaction unavailable",
    );
    disabled(
        Bare.flatpak_unused(&cancel),
        "Flatpak cannot show an exact preview of unused runtimes",
    );
    assert!(Bare.supports_flatpak_cleanup());
    assert!(!Bare.docker_is_podman());
    // Detection reads a disabled transport as an absent manager.
    assert_eq!(
        Apt::new(Bare).detect(&cancel).unwrap(),
        Availability::Unavailable("APT not found".into())
    );
    // A Flatpak inventory preview never falls back to a CLI approximation.
    assert!(matches!(
        Flatpak::new(Bare).cleanup(&cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
}

#[test]
fn apt_groups_need_a_transport_that_supports_one_transaction() {
    let script = Script::new(|_| ok(""));
    let mut apt = Apt::new(Bare);
    let operations = [
        Operation::Install(system_id("apt", "one", "amd64")),
        Operation::Install(system_id("apt", "two", "amd64")),
    ];
    let mut messages = vec![];
    let result = apt
        .execute_group(&operations, &Cancellation::default(), &mut |item| {
            messages.push(item)
        })
        .unwrap();
    assert!(matches!(
        result,
        Err(EngineError::Execution(ExecutionError::Disabled(reason)))
            if reason == "grouped APT transaction unavailable"
    ));
    assert!(matches!(&messages[..], [Progress::Message(text)] if text.contains("2 APT packages")));
    // Refresh and upgrade-all never join a package transaction.
    let mut apt = Apt::new(script.clone());
    let mixed = [
        Operation::Install(system_id("apt", "one", "amd64")),
        Operation::UpgradeAll {
            backend: "apt".into(),
        },
    ];
    invalid_response(
        apt.execute_group(&mixed, &Cancellation::default(), &mut |_| {})
            .unwrap(),
        "mixed APT batch",
    );
    assert!(script.calls().is_empty());
}

#[test]
fn apt_cleanup_reports_simulation_failures_and_empty_plans() {
    let cancel = Cancellation::default();
    let answer = |autoremove: Reply, config: Reply, find: Reply| {
        let (autoremove, config, find) = (
            Arc::new(Mutex::new(Some(autoremove))),
            Arc::new(Mutex::new(Some(config))),
            Arc::new(Mutex::new(Some(find))),
        );
        Script::new(move |line| {
            let slot = if line.starts_with("apt-get") {
                &autoremove
            } else if line.starts_with("apt-config") {
                &config
            } else {
                assert!(line.starts_with("find /var/cache/apt/archives/ -maxdepth 1"));
                &find
            };
            slot.lock().unwrap().take().expect("one call per command")
        })
    };
    let config = "ROOT='/'\nCACHE='var/cache/apt'\nARCHIVES='archives/'\n";
    // The autoremove simulation cannot run, or APT rejects it.
    let mut apt = Apt::new(answer(
        Err(ExecutionError::Disabled("APT not found".into())),
        ok(config),
        ok(""),
    ));
    assert!(matches!(
        apt.cleanup_plan(&cleanup_id("apt", "autoremove"), &cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
    let mut apt = Apt::new(answer(exit(100, ""), ok(config), ok("")));
    native_failure(
        apt.cleanup_plan(&cleanup_id("apt", "autoremove"), &cancel),
        100,
    );
    // Nothing removable and no cached downloads: both tasks are absent.
    let script = answer(ok("Reading package lists...\n"), ok(config), ok(""));
    let mut apt = Apt::new(script.clone());
    assert_eq!(apt.cleanup(&cancel).unwrap(), vec![]);
    assert_eq!(
        script.calls()[0],
        "apt-get --simulate -o Debug::NoLocking=1 --purge autoremove"
    );
    assert!(matches!(
        Apt::new(answer(ok(""), ok(config), ok("")))
            .cleanup_plan(&cleanup_id("apt", "autoremove"), &cancel),
        Err(EngineError::NotFound)
    ));
    // The cache location cannot be read, or listing downloads fails.
    let mut apt = Apt::new(answer(
        ok(""),
        Err(ExecutionError::Disabled("apt-config not found".into())),
        ok(""),
    ));
    assert!(matches!(
        apt.cleanup_plan(&cleanup_id("apt", "clean"), &cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
    let mut apt = Apt::new(answer(ok(""), exit(1, ""), ok("")));
    native_failure(apt.cleanup_plan(&cleanup_id("apt", "clean"), &cancel), 1);
    let mut apt = Apt::new(answer(ok(""), ok(config), exit(1, "")));
    native_failure(apt.cleanup_plan(&cleanup_id("apt", "clean"), &cancel), 1);
    // Both failures are reported, not an empty cleanup list.
    let report = Apt::new(answer(exit(100, ""), exit(1, ""), ok(""))).cleanup_report(&cancel);
    assert!(report.items.is_empty());
    assert_eq!(report.failures.len(), 2);
}

#[test]
fn flatpak_unused_cleanup_reports_a_failed_uninstall() {
    let script = Script::new(|line| match line {
        "flatpak-unused" => ok(
            r#"[{"scope":"system","reference":"runtime/org.example.Platform/x86_64/1","bytes":5}]"#,
        ),
        _ => failed(1),
    });
    let mut flatpak = Flatpak::new(script.clone());
    native_failure(
        run(
            &mut flatpak,
            &Operation::Clean(cleanup_id("flatpak", "unused-system")),
        ),
        1,
    );
    assert_eq!(
        script.calls(),
        [
            "flatpak-unused",
            "w:sys:flatpak --system uninstall --unused --noninteractive --assumeyes"
        ]
    );
}

#[test]
fn development_caches_validate_inventories_and_tasks() {
    let cancel = Cancellation::default();
    // pip's cache report must name both counts.
    let mut pip = DevTool::pip(
        Script::new(|line| match line {
            "pip --version" => ok("pip 25.0\n"),
            "pip cache info" => ok("Package index page cache location: /tmp/x\n"),
            other => panic!("unexpected {other}"),
        })
        .with_env("VIRTUAL_ENV", "/venv"),
    );
    assert_eq!(pip.detect(&cancel).unwrap(), Availability::Available);
    invalid_response(pip.cleanup(&cancel), "unrecognized cache inventory");
    // Cargo has no cache task to clean.
    let script = Script::new(|_| ok(""));
    let mut cargo = DevTool::cargo(script.clone());
    assert!(matches!(
        run(&mut cargo, &Operation::Clean(cleanup_id("cargo", "cache"))),
        Err(EngineError::Unsupported {
            capability: Capability::Clean,
            ..
        })
    ));
    assert!(script.calls().is_empty());
}

#[test]
fn firmware_upgrade_all_without_updates_writes_nothing() {
    let device = "a".repeat(40);
    let devices =
        format!(r#"{{"Devices":[{{"DeviceId":"{device}","Name":"Board","Version":"1"}}]}}"#);
    let script = Script::new(move |line| match line {
        "fwupdmgr --json get-devices" => ok(&devices),
        "fwupdmgr --json get-updates" => ok(r#"{"Devices":[]}"#),
        other => panic!("unexpected {other}"),
    });
    let mut firmware = Firmware::new(script.clone());
    let outcome = run(
        &mut firmware,
        &Operation::UpgradeAll {
            backend: "fwupd".into(),
        },
    )
    .unwrap();
    assert!(!outcome.cancellation_deferred);
    assert!(script.calls().iter().all(|line| !line.starts_with("w:")));
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pkgdeck-engine-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const NEW_REMOTE_APP: &str = "org.example.App";
fn offer_line(remote: &str) -> String {
    format!("App\tAn app\t{NEW_REMOTE_APP}\t1.0\tstable\t{remote}")
}
fn remote_line(name: &str, url: &str) -> String {
    format!("{name}\tA title\t{url}\t-\t-\t-")
}
/// `found` is what the system's catalog finds, `user_found` the user's, and
/// each installation has the repositories listed for it.
fn offers_script(found: String, user_found: String, system: String, user: String) -> Script {
    Script::new(move |line| {
        let is_system = line.contains("--system");
        if line.contains(" search ") {
            ok(if is_system { &found } else { &user_found })
        } else if line.contains(" remotes ") {
            ok(if is_system { &system } else { &user })
        } else {
            ok("")
        }
    })
}
fn scopes_and_references(offers: &[Package]) -> Vec<(bool, String)> {
    offers
        .iter()
        .map(|offer| {
            (
                offer.id.scope == Scope::System,
                offer.id.reference.clone().unwrap_or_default(),
            )
        })
        .collect()
}
fn offers_everywhere(script: &Script) -> Vec<(bool, String)> {
    let mut flatpak = Flatpak::new(script.clone());
    flatpak.offer_everywhere();
    let offers = flatpak.search("app", &Cancellation::default()).unwrap();
    scopes_and_references(&offers)
}

#[test]
fn flatpak_search_offers_the_installation_without_the_repository() {
    let cancel = Cancellation::default();
    let reference = format!("{NEW_REMOTE_APP}/{}/stable", std::env::consts::ARCH);
    let new_remote = format!("{FLATPAK_NEW_REMOTE}{reference}");
    let url = "https://example.test/repo/";
    let elsewhere = || {
        offers_script(
            offer_line("only-here"),
            String::new(),
            remote_line("only-here", url),
            remote_line("flathub", "https://dl.flathub.org/repo/"),
        )
    };
    // With nothing found, nothing more is asked.
    let script = offers_script(
        String::new(),
        String::new(),
        remote_line("only-here", url),
        String::new(),
    );
    assert!(offers_everywhere(&script).is_empty());
    assert!(!script.calls().iter().any(|line| line.contains(" remotes ")));
    // Only someone choosing from a list gets it, and nobody else pays for
    // the extra questions.
    let script = elsewhere();
    let mut flatpak = Flatpak::new(script.clone());
    assert_eq!(
        scopes_and_references(&flatpak.search("app", &cancel).unwrap()),
        [(true, reference.clone())]
    );
    assert!(!script.calls().iter().any(|line| line.contains(" remotes ")));
    // An exact name finds what's set up already, even with it on.
    let mut flatpak = Flatpak::new(elsewhere());
    flatpak.offer_everywhere();
    assert_eq!(
        scopes_and_references(&flatpak.lookup(NEW_REMOTE_APP, &cancel).unwrap()),
        [(true, reference.clone())]
    );
    // System to user.
    assert_eq!(
        offers_everywhere(&elsewhere()),
        [(true, reference.clone()), (false, new_remote.clone())]
    );
    // It keeps the repository's name, so it merges with what it copies.
    let mut flatpak = Flatpak::new(elsewhere());
    flatpak.offer_everywhere();
    let offers = flatpak.search("app", &cancel).unwrap();
    assert_eq!(offers[1].id.remote.as_deref(), Some("only-here"));
    assert_eq!(offers[1].candidate_version.as_deref(), Some("1.0"));
    // Its page finds it too.
    let details = flatpak.details(&offers[1].id, &cancel).unwrap();
    assert_eq!(details.package.id, offers[1].id);
    // User to system, unless this machine can't write there.
    let upward = || {
        offers_script(
            String::new(),
            offer_line("only-here"),
            String::new(),
            remote_line("only-here", url),
        )
    };
    assert_eq!(
        offers_everywhere(&upward()),
        [(false, reference.clone()), (true, new_remote.clone())]
    );
    assert_eq!(
        offers_everywhere(&upward().with_env("READ_ONLY_SYSTEM", "1")),
        [(false, reference.clone())]
    );
    // Both installations have it: nothing to add.
    let line = remote_line("only-here", url);
    let both = offers_script(
        offer_line("only-here"),
        offer_line("only-here"),
        line.clone(),
        line,
    );
    assert_eq!(
        offers_everywhere(&both),
        [(false, reference.clone()), (true, reference.clone())]
    );
}

#[test]
fn flatpak_search_only_counts_the_same_app_there_as_installed() {
    let arch = std::env::consts::ARCH;
    let reference = format!("{NEW_REMOTE_APP}/{arch}/stable");
    let twin = (false, format!("{FLATPAK_NEW_REMOTE}{reference}"));
    let lists = |system: String, user: String| {
        let found = offer_line("only-here");
        let here = remote_line("only-here", "https://example.test/repo/");
        let flathub = remote_line("flathub", "https://dl.flathub.org/repo/");
        Script::new(move |asked| {
            let is_system = asked.contains("--system");
            if asked.contains(" search ") && is_system {
                ok(&found)
            } else if asked.contains(" remotes ") {
                ok(if is_system { &here } else { &flathub })
            } else if asked.contains(" list ") {
                ok(if is_system { &system } else { &user })
            } else {
                ok("")
            }
        })
    };
    let installed = |name: &str| format!("{name}\t{arch}\tstable\t1.0\tApp\tother\t\tApp");
    // Having it where the repository is leaves the other place free.
    assert_eq!(
        offers_everywhere(&lists(installed(NEW_REMOTE_APP), String::new())),
        [(true, format!("app/{reference}")), twin.clone()]
    );
    // Another app there doesn't take its place.
    assert_eq!(
        offers_everywhere(&lists(String::new(), installed("org.example.Other"))),
        [(true, reference), twin]
    );
}

#[test]
fn an_engine_passes_on_offering_everywhere() {
    let script = || {
        offers_script(
            offer_line("only-here"),
            String::new(),
            remote_line("only-here", "https://example.test/repo/"),
            remote_line("flathub", "https://dl.flathub.org/repo/"),
        )
    };
    let found = |asked: bool| {
        let mut engine = Engine::default();
        engine.register(Flatpak::new(script())).unwrap();
        if asked {
            engine.offer_everywhere();
        }
        let report = engine.search_backend("flatpak", "app", &Cancellation::default());
        assert!(report.failures.is_empty(), "{:?}", report.failures);
        report.packages.len()
    };
    assert_eq!(found(false), 1);
    assert_eq!(found(true), 2);
}

#[test]
fn flatpak_search_only_offers_repositories_that_stay_as_safe() {
    let reference = format!("{NEW_REMOTE_APP}/{}/stable", std::env::consts::ARCH);
    let alone = [(true, reference.clone())];
    let url = "https://example.test/repo/";
    let with = |system: &str, user: &str| {
        offers_script(
            offer_line("only-here"),
            String::new(),
            system.to_owned(),
            user.to_owned(),
        )
    };
    let line = remote_line("only-here", url);
    let flathub = remote_line("flathub", "https://dl.flathub.org/repo/");
    // What must not be copied.
    for system in [
        "only-here\tA title\thttp://example.test/repo/\t-\t-\t-".to_string(),
        "only-here\tA title\tfile:///srv/repo\t-\t-\t-".to_string(),
        "only-here\tA title\toci+https://example.test/\t-\t-\t-".to_string(),
        "only-here\tA title\t\t-\t-\t-".to_string(),
        format!("only-here\tA title\t{url}\t-\t/etc/filter\t-"),
        format!("only-here\tA title\t{url}\t-\t-\tverified"),
        format!("only-here\tA title\t{url}\t-\t-\t-\tno-gpg-verify"),
        format!("only-here\tA title\t{url}\t-\t-\t-\tsystem,disabled"),
        format!("only-here\tA title\t{url}\t-\t-\t-\tno-enumerate"),
    ] {
        assert_eq!(
            offers_everywhere(&with(&system, &flathub)),
            alone,
            "{system}"
        );
    }
    // Empty values read like `-`.
    let blank = format!("only-here\t\t{url}\t\t\t\t");
    assert_eq!(offers_everywhere(&with(&blank, &flathub)).len(), 2);
    // A malformed name isn't one.
    let odd = format!("--danger\tA title\t{url}\t-\t-\t-");
    assert_eq!(offers_everywhere(&with(&odd, &flathub)), alone);
    // Keys it can't read.
    assert_eq!(
        offers_everywhere(&with(&line, &flathub).with_env("KEYLESS", "only-here")),
        alone
    );
    // Already there: disabled, or under another name with or without a slash.
    for user in [
        "only-here\tOther\thttps://other.test/\t-\t-\t-\tdisabled".to_string(),
        remote_line("other", url),
        remote_line("other", url.trim_end_matches('/')),
    ] {
        assert_eq!(offers_everywhere(&with(&line, &user)), alone, "{user}");
    }
    // Installed there already.
    let arch = std::env::consts::ARCH;
    let installed = format!("{NEW_REMOTE_APP}\t{arch}\tstable\t1.0\tApp\tother\t\tApp");
    let found = offer_line("only-here");
    let script = {
        let (line, flathub) = (line.clone(), flathub.clone());
        Script::new(move |asked| {
            let is_system = asked.contains("--system");
            if asked.contains(" search ") && is_system {
                ok(&found)
            } else if asked.contains(" remotes ") {
                ok(if is_system { &line } else { &flathub })
            } else if asked.contains(" list ") && !is_system {
                ok(&installed)
            } else {
                ok("")
            }
        })
    };
    assert_eq!(offers_everywhere(&script), alone);
    // A list it can't read offers nothing more.
    let found = offer_line("only-here");
    let script = Script::new(move |asked| {
        if asked.contains(" search ") && asked.contains("--system") {
            ok(&found)
        } else if asked.contains(" remotes ") {
            exit(1, "")
        } else {
            ok("")
        }
    });
    assert_eq!(offers_everywhere(&script), alone);
    // Flatpak before 1.14 has no subset column, and so no subsets.
    let found = offer_line("only-here");
    let old = move |system: &'static str| {
        let found = found.clone();
        Script::new(move |asked| {
            let is_system = asked.contains("--system");
            if asked.contains("subset") {
                exit(1, "Unknown column: subset")
            } else if asked.contains(" search ") && is_system {
                ok(&found)
            } else if asked.contains(" remotes ") && is_system {
                ok(system)
            } else {
                ok("")
            }
        })
    };
    assert_eq!(
        offers_everywhere(&old("only-here\tA\thttps://example.test/\t-\t-")).len(),
        2
    );
    assert_eq!(
        offers_everywhere(&old(
            "only-here\tA\thttps://example.test/\t-\t-\tno-gpg-verify"
        )),
        alone
    );
}

/// The `.flatpakref` a scripted install was given, and the script.
fn new_remote_install(
    id: &PackageId,
    remotes: &'static str,
    kinds: &'static [&'static str],
) -> (
    Result<OperationOutcome, EngineError>,
    Script,
    Arc<Mutex<String>>,
) {
    let written = Arc::new(Mutex::new(String::new()));
    let keep = written.clone();
    let script = Script::new(move |line| {
        if line.contains(" remotes ") {
            ok(remotes)
        } else if line.contains(" remote-info ") {
            if kinds.iter().any(|kind| line.contains(kind)) {
                ok("")
            } else {
                exit(1, "No such ref")
            }
        } else {
            if let Some((_, path)) = line.split_once("--from ") {
                *keep.lock().unwrap() = std::fs::read_to_string(path).unwrap();
            }
            ok("")
        }
    });
    let mut flatpak = Flatpak::new(script.clone());
    let result = run(&mut flatpak, &Operation::Install(id.clone()));
    (result, script, written)
}

#[test]
fn flatpak_installs_with_the_repository_it_adds() {
    let arch = std::env::consts::ARCH;
    let uid = rustix::process::getuid().as_raw();
    let mut id = PackageId {
        backend: "flatpak".into(),
        name: NEW_REMOTE_APP.into(),
        architecture: arch.into(),
        scope: Scope::User { uid },
        remote: Some("only-here".into()),
        reference: Some(format!("{FLATPAK_NEW_REMOTE}{NEW_REMOTE_APP}/{arch}/beta")),
    };
    const REMOTES: &str =
        "only-here\tA \\title\thttps://example.test/repo/\torg.example.Repo\t-\t-";
    // Into the user's: the repository comes from the system's.
    let (result, script, written) = new_remote_install(&id, REMOTES, &["app/"]);
    result.unwrap();
    use base64::Engine as _;
    let keys = base64::engine::general_purpose::STANDARD.encode(b"signing keys");
    assert_eq!(
        *written.lock().unwrap(),
        format!(
            "[Flatpak Ref]\nName={NEW_REMOTE_APP}\nBranch=beta\nTitle=A title\nUrl=https://example.test/repo/\nIsRuntime=false\nGPGKey={keys}\nSuggestRemoteName=only-here\nCollectionID=org.example.Repo\n"
        )
    );
    let calls = script.calls();
    assert!(
        calls[0].starts_with("sys:flatpak --system remotes "),
        "{calls:?}"
    );
    let writes: Vec<&String> = calls.iter().filter(|line| line.starts_with("w:")).collect();
    assert_eq!(writes.len(), 2, "{calls:?}");
    assert!(writes[0]
        .starts_with("w:flatpak --user install --noninteractive --assumeyes --reinstall --from "));
    assert_eq!(
        writes[1],
        "w:flatpak --user update --appstream --noninteractive only-here"
    );
    // Its keys and what it is come from there too: this side doesn't have it.
    assert!(
        calls.contains(&"keys:system:only-here".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|line| line.starts_with("sys:flatpak --system remote-info only-here app/")),
        "{calls:?}"
    );
    // Into the system's: one write with the password, and the catalog after
    // it without one.
    let mut system = id.clone();
    system.scope = Scope::System;
    let (result, script, _) = new_remote_install(&system, REMOTES, &["app/"]);
    result.unwrap();
    let calls = script.calls();
    assert!(calls[0].starts_with("flatpak --user remotes "), "{calls:?}");
    let writes: Vec<&String> = calls.iter().filter(|line| line.starts_with("w:")).collect();
    assert_eq!(writes.len(), 2, "{calls:?}");
    assert!(writes[0].starts_with("w:sys:flatpak --system install "));
    assert_eq!(
        writes[1],
        "w:flatpak --system update --appstream --noninteractive only-here"
    );
    assert!(
        calls.contains(&"keys:user:only-here".to_owned()),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|line| line.starts_with("flatpak --user remote-info only-here app/")),
        "{calls:?}"
    );
    // A runtime says so, and a repository without a collection leaves it out.
    let (result, _, written) = new_remote_install(
        &id,
        "only-here\tTitle\thttps://example.test/repo/\t-\t-\t-",
        &["runtime/"],
    );
    result.unwrap();
    let written = written.lock().unwrap();
    assert!(written.contains("IsRuntime=true\n"), "{written}");
    assert!(!written.contains("CollectionID"), "{written}");
    drop(written);
    // Only something that's just a runtime says so: with both, it's the app,
    // and with neither, Flatpak gets to say what's wrong.
    for kinds in [&["app/", "runtime/"][..], &[]] {
        let (result, _, written) = new_remote_install(&id, REMOTES, kinds);
        result.unwrap();
        let written = written.lock().unwrap();
        assert!(
            written.contains("IsRuntime=false\n"),
            "{kinds:?}: {written}"
        );
    }
    // The repository changed since the search: nothing is written.
    for remotes in [
        "other\tTitle\thttps://example.test/repo/\t-\t-\t-",
        "only-here\tTitle\thttp://example.test/repo/\t-\t-\t-",
        "only-here\tTitle\thttps://example.test/repo/\t-\t-\t-\tno-gpg-verify",
    ] {
        let (result, script, _) = new_remote_install(&id, remotes, &["app/"]);
        invalid_response(result, "can't be added here anymore");
        assert!(!script.calls().iter().any(|line| line.starts_with("w:")));
    }
    // Neither does a package that doesn't add up.
    let name = id.name.clone();
    for (change, reason) in [
        (
            (|id: &mut PackageId| id.name = "org.example.Other".into()) as fn(&mut PackageId),
            "invalid native ref",
        ),
        (
            |id: &mut PackageId| id.architecture = "riscv".into(),
            "invalid native ref",
        ),
        (
            |id: &mut PackageId| id.reference = Some(format!("{FLATPAK_NEW_REMOTE}--bad/x/y")),
            "invalid native ref",
        ),
        (
            |id: &mut PackageId| id.remote = Some("--bad".into()),
            "invalid remote",
        ),
        (|id: &mut PackageId| id.remote = None, "invalid remote"),
        (
            |id: &mut PackageId| {
                id.scope = Scope::User {
                    uid: rustix::process::getuid().as_raw() + 1,
                }
            },
            "invalid Flatpak scope",
        ),
        (
            |id: &mut PackageId| {
                id.scope = Scope::Environment {
                    path: "/opt/flatpak".into(),
                }
            },
            "invalid Flatpak scope",
        ),
    ] {
        let mut bad = id.clone();
        change(&mut bad);
        let (result, script, _) = new_remote_install(&bad, REMOTES, &["app/"]);
        invalid_response(result, reason);
        assert!(script.calls().is_empty(), "{name}");
    }
    // Keys it can't read any more.
    id.scope = Scope::User { uid };
    let script = Script::new(|line| {
        if line.contains(" remotes ") {
            ok(REMOTES)
        } else {
            ok("")
        }
    })
    .with_env("KEYLESS", "only-here");
    let mut flatpak = Flatpak::new(script.clone());
    invalid_response(
        run(&mut flatpak, &Operation::Install(id)),
        "can't be added here anymore",
    );
    assert!(!script.calls().iter().any(|line| line.starts_with("w:")));
}

#[test]
fn flatpak_reports_failed_listings_searches_and_writes() {
    let cancel = Cancellation::default();
    let app = "org.example.App\tx86_64\tstable\t1.0\tApp\tflathub\t\tExample";
    // A failed `list` fails the inventory.
    let mut flatpak = Flatpak::new(Script::new(|_| exit(1, "")));
    native_failure(flatpak.installed(&cancel), 1);
    // So does a failed update check for the listed apps.
    let mut flatpak = Flatpak::new(Script::new(move |line| {
        if line.contains(" list ") {
            ok(app)
        } else {
            exit(1, "")
        }
    }));
    native_failure(flatpak.installed(&cancel), 1);
    // A failed user search fails the search.
    let mut flatpak = Flatpak::new(Script::new(|_| exit(1, "")));
    native_failure(flatpak.search("example", &cancel), 1);
    // Upgrading everything stops at the first failed installation.
    let script = Script::new(|_| failed(1));
    let mut flatpak = Flatpak::new(script.clone());
    native_failure(
        run(
            &mut flatpak,
            &Operation::UpgradeAll {
                backend: "flatpak".into(),
            },
        ),
        1,
    );
    assert_eq!(
        script.calls(),
        ["w:flatpak --user update --noninteractive --assumeyes"]
    );
}

#[test]
fn flatpak_bundles_check_scope_before_fetching_and_report_failed_installs() {
    let base = temp_dir("bundle");
    let bundle = base.join("synthetic.flatpak");
    std::fs::write(
        &bundle,
        include_bytes!("../src/backends/fixtures/synthetic.flatpak"),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let package = pkgdeck_core::artifact::inspect(bundle.to_str().unwrap(), &cancel).unwrap();
    let script = Script::new(|_| failed(1));
    let mut flatpak = Flatpak::new(script.clone());
    let mut foreign = package.id.clone();
    foreign.scope = Scope::User { uid: u32::MAX };
    invalid_response(
        run(&mut flatpak, &Operation::Install(foreign)),
        "invalid Flatpak scope",
    );
    assert!(script.calls().is_empty());
    native_failure(run(&mut flatpak, &Operation::Install(package.id)), 1);
    let calls = script.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].starts_with(
        "w:flatpak --user install --noninteractive --assumeyes --reinstall --bundle "
    ));
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn apt_simulations_reject_unreadable_summaries_and_report_failures() {
    let cancel = Cancellation::default();
    let install = Operation::Install(system_id("apt", "tool", "amd64"));
    let summary = |text: &'static str| Script::new(move |_| ok(text));
    invalid_response(
        Apt::new(summary(
            "Inst tool (1.0 Debian:stable [amd64])\nmany upgraded, 1 newly installed, 0 to remove and 0 not upgraded.\n",
        ))
        .operation_plan(&install, &cancel),
        "invalid simulation counts",
    );
    // Lines without a package name are not changes.
    let plan = Apt::new(summary(
        "NOTE:\nInst tool (1.0 Debian:stable [amd64])\n0 upgraded, 1 newly installed, 0 to remove and 0 not upgraded.\n",
    ))
    .operation_plan(&install, &cancel)
    .unwrap()
    .unwrap();
    assert_eq!(plan.changes.len(), 1);
    assert_eq!(plan.changes[0].name, "tool");
    assert_eq!(plan.changes[0].candidate_version.as_deref(), Some("1.0"));
    let unavailable = || Script::new(|_| Err(ExecutionError::Disabled("APT not found".into())));
    assert!(matches!(
        Apt::new(unavailable()).operation_plan(&install, &cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
    assert!(matches!(
        Apt::new(unavailable()).apt_upgrade_plan(&cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
}

#[test]
fn apt_rejects_foreign_tasks_and_identities_before_writing() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| match line {
        line if line.starts_with("apt-get") => exit(100, ""),
        _ => ok(""),
    });
    let mut apt = Apt::new(script.clone());
    // The first failing task fails a plain cleanup listing.
    native_failure(apt.cleanup(&cancel), 100);
    invalid_response(
        apt.cleanup_plan(&cleanup_id("homebrew", "autoremove"), &cancel),
        "foreign cleanup task",
    );
    let mut foreign = system_id("apt", "tool", "amd64");
    foreign.scope = Scope::User { uid: 1 };
    invalid_response(
        run(&mut apt, &Operation::Remove(foreign.clone())),
        "foreign identity or scope",
    );
    assert!(!script.calls().iter().any(|line| line.starts_with("w:")));
    // Removals join one transaction too.
    let grouped = Arc::new(Mutex::new(vec![]));
    struct Group(Arc<Mutex<Vec<Vec<AptAction>>>>);
    impl Transport for Group {
        fn apt_write_group(&self, actions: &[AptAction], _: &Cancellation) -> Reply {
            self.0.lock().unwrap().push(actions.to_vec());
            ok("")
        }
    }
    let outcomes = Apt::new(Group(grouped.clone()))
        .execute_group(
            &[
                Operation::Remove(system_id("apt", "one", "amd64")),
                Operation::Remove(system_id("apt", "two", "all")),
            ],
            &cancel,
            &mut |_| {},
        )
        .unwrap()
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(
        format!("{:?}", grouped.lock().unwrap()),
        r#"[[Remove("one:amd64"), Remove("two:all")]]"#
    );
}

const PREFIX: &str = "/home/linuxbrew/.linuxbrew";
fn brew_id(backend: &str, name: &str) -> PackageId {
    PackageId {
        backend: backend.into(),
        name: name.into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::Environment {
            path: PREFIX.into(),
        },
        remote: None,
        reference: None,
    }
}
fn cask_json(token: &str, homepage: &str) -> String {
    serde_json::json!({"casks": [{
        "full_token": token, "name": [], "desc": null, "homepage": homepage,
        "version": "2.0", "installed": null, "outdated": false,
    }]})
    .to_string()
}
fn formula_installed(version: &str, outdated: bool) -> String {
    format!(
        r#"{{"formulae":[{{"full_name":"wget","desc":"fetch","homepage":"https://example.invalid","versions":{{"stable":"{version}"}},"revision":0,"installed":[{{"version":"1.0"}}],"linked_keg":"1.0","outdated":{outdated},"dependencies":[]}}]}}"#
    )
}
fn cask_installed(version: &str, outdated: bool) -> String {
    format!(
        r#"{{"casks":[{{"full_token":"pkgdeck","name":["PkgDeck"],"desc":"packages","homepage":"https://example.invalid","version":"{version}","installed":"1.0","outdated":{outdated}}}]}}"#
    )
}
fn brew_updates(script: &Script) -> usize {
    script
        .calls()
        .iter()
        .filter(|line| line.as_str() == "brew update")
        .count()
}
/// Homebrew answering detection, then `rest` for everything else.
fn brew(rest: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Script {
    Script::new(move |line| match line {
        "brew --prefix" => ok(&format!("{PREFIX}\n")),
        "brew --version" => ok("Homebrew 7.0.6\n"),
        other => rest(other),
    })
}

#[test]
fn index_refresh_does_not_probe_npm_before_a_named_upgrade_lookup() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| match line {
        "npm root --global" => ok("/opt/npm/lib/node_modules\n"),
        "npm ls --global --depth=0 --json" => {
            ok(r#"{"dependencies":{"eslint":{"version":"9.0.0"}}}"#)
        }
        "npm outdated --global --json --all=false" => ok("{}"),
        other => panic!("unexpected {other}"),
    });
    let mut engine = Engine::default();
    engine.register(DevTool::npm(script.clone())).unwrap();

    assert!(engine.refresh_update_indexes(&[], &cancel).is_empty());
    assert!(script.calls().is_empty());

    let report = engine.lookup_for_mutation("eslint", &cancel);
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.packages.len(), 1);
    assert_eq!(report.packages[0].id.name, "eslint");
    assert_eq!(
        report.packages[0].installed_version.as_deref(),
        Some("9.0.0")
    );
    let mut calls = script.calls();
    // npm lists what is installed and what is outdated at the same time, so
    // either can come first.
    calls[1..].sort();
    assert_eq!(
        calls,
        [
            "npm root --global",
            "npm ls --global --depth=0 --json",
            "npm outdated --global --json --all=false"
        ]
    );
}

#[test]
fn index_refresh_skips_homebrew_cached_as_unavailable() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| panic!("unavailable backend must not run {line}"));
    let mut engine = Engine::default();
    engine.register(HomebrewCask::new(script.clone())).unwrap();
    engine.note_detected(
        "homebrew-cask".into(),
        Ok(Availability::Unavailable("casks require Homebrew 6".into())),
    );

    let failures = engine.refresh_update_indexes(&[], &cancel);
    assert_eq!(failures.len(), 1);
    assert_eq!(
        failures[0],
        BackendFailure {
            backend: "homebrew-cask".into(),
            error: EngineError::Unavailable {
                backend: "homebrew-cask".into(),
                reason: "casks require Homebrew 6".into(),
            },
        }
    );
    // Named upgrades still report the same cached error on lookup.
    assert_eq!(
        engine.lookup_for_mutation("pkgdeck", &cancel).failures,
        failures
    );
    assert!(script.calls().is_empty());
}

#[test]
fn index_refresh_detects_homebrew_before_writing() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| match line {
        "brew --prefix" => Err(ExecutionError::Disabled("Homebrew is not installed".into())),
        other => panic!("unavailable backend must not run {other}"),
    });
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();

    let failures = engine.refresh_update_indexes(&[], &cancel);
    assert_eq!(failures.len(), 1);
    assert!(matches!(failures[0].error, EngineError::Unavailable { .. }));
    assert_eq!(script.calls(), ["brew --prefix"]);
}

#[test]
fn index_refresh_shares_one_fetch_for_available_homebrew_sources() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| match line {
        "brew update" => ok(""),
        other => panic!("cached detection must not run {other}"),
    });
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();
    engine.register(HomebrewCask::new(script.clone())).unwrap();
    for id in ["homebrew", "homebrew-cask"] {
        engine.note_detected(id.into(), Ok(Availability::Available));
    }

    assert!(engine.refresh_update_indexes(&[], &cancel).is_empty());
    assert_eq!(script.calls(), ["brew update"]);
}

#[test]
fn index_refresh_fetches_for_casks_alone() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| match line {
        "brew update" => ok(""),
        other => panic!("cached detection must not run {other}"),
    });
    let mut engine = Engine::default();
    engine.register(HomebrewCask::new(script.clone())).unwrap();
    engine.note_detected("homebrew-cask".into(), Ok(Availability::Available));

    assert!(engine.refresh_update_indexes(&[], &cancel).is_empty());
    assert_eq!(script.calls(), ["brew update"]);
}

#[test]
fn index_refresh_skips_sources_a_refresh_already_fetched() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| panic!("skipped sources must not run {line}"));
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();
    engine.register(HomebrewCask::new(script.clone())).unwrap();

    let skip = ["homebrew".to_string(), "homebrew-cask".to_string()];
    assert!(engine.refresh_update_indexes(&skip, &cancel).is_empty());
    assert!(script.calls().is_empty());
}

#[test]
fn a_cancelled_index_refresh_stops_before_fetching() {
    let cancel = Cancellation::default();
    cancel.cancel();
    let script = Script::new(|line| panic!("cancelled refresh must not run {line}"));
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();
    engine.register(HomebrewCask::new(script.clone())).unwrap();

    assert_eq!(
        engine.refresh_update_indexes(&[], &cancel),
        [BackendFailure {
            backend: "homebrew".into(),
            error: EngineError::Cancelled,
        }]
    );
    assert!(script.calls().is_empty());
}

#[test]
fn a_cancelled_homebrew_fetch_cancels_the_update_check() {
    let cancel = Cancellation::default();
    let script = brew(|line| match line {
        "brew update" => Err(ExecutionError::Cancelled),
        other => panic!("a cancelled fetch must not list: {other}"),
    });
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();
    let report = engine.installed_for_updates(&cancel);
    assert!(report.packages.is_empty());
    assert_eq!(
        report.failures,
        [BackendFailure {
            backend: "homebrew".into(),
            error: EngineError::Cancelled,
        }]
    );
}

#[test]
fn update_checks_fetch_homebrew_once_and_listings_do_not() {
    let cancel = Cancellation::default();
    let fetched = Arc::new(AtomicBool::new(false));
    let script = brew({
        let fetched = fetched.clone();
        move |line| {
            if line == "brew update" {
                fetched.store(true, Ordering::SeqCst);
                return ok("");
            }
            let fresh = fetched.load(Ordering::SeqCst);
            let (version, outdated) = if fresh { ("2.0", true) } else { ("1.0", false) };
            match line {
                "brew info --json=v2 --formula --installed" => {
                    ok(&formula_installed(version, outdated))
                }
                "brew info --json=v2 --cask --installed" => ok(&cask_installed(version, outdated)),
                other => panic!("unexpected {other}"),
            }
        }
    });
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();
    engine.register(HomebrewCask::new(script.clone())).unwrap();
    let listed = engine.installed(&cancel);
    assert!(listed.failures.is_empty(), "{:?}", listed.failures);
    assert_eq!(brew_updates(&script), 0);
    assert!(listed.packages.iter().all(|package| {
        package.update == UpdateAvailability::Current
            && package.installed_version.as_deref() == Some("1.0")
            && package.candidate_version.as_deref() == Some("1.0")
    }));
    assert_eq!(listed.packages.len(), 2);

    let checked = engine.installed_for_updates(&cancel);
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    assert_eq!(brew_updates(&script), 1);
    let mut sources = checked.successful_sources.clone();
    sources.sort();
    assert_eq!(sources, ["homebrew", "homebrew-cask"]);
    for name in ["wget", "pkgdeck"] {
        let package = checked
            .packages
            .iter()
            .find(|package| package.id.name == name)
            .unwrap();
        assert_eq!(package.update, UpdateAvailability::Available, "{name}");
        assert_eq!(package.installed_version.as_deref(), Some("1.0"));
        assert_eq!(package.candidate_version.as_deref(), Some("2.0"));
    }

    // The next check fetches again.
    let again = engine.installed_for_updates(&cancel);
    assert!(again.failures.is_empty(), "{:?}", again.failures);
    assert_eq!(brew_updates(&script), 2);
    assert!(again
        .packages
        .iter()
        .all(|package| package.update == UpdateAvailability::Available));
}

#[test]
fn a_failed_homebrew_fetch_is_shared_and_keeps_the_known_packages() {
    let cancel = Cancellation::default();
    let script = brew(|line| {
        if line == "brew update" {
            return failed(1);
        }
        match line {
            "brew info --json=v2 --formula --installed" => ok(&formula_installed("1.0", false)),
            "brew info --json=v2 --cask --installed" => ok(&cask_installed("1.0", false)),
            other => panic!("unexpected {other}"),
        }
    });
    let mut engine = Engine::default();
    engine.register(Homebrew::new(script.clone())).unwrap();
    engine.register(HomebrewCask::new(script.clone())).unwrap();
    let report = engine.installed_for_updates(&cancel);
    assert_eq!(brew_updates(&script), 1);
    assert!(
        report.successful_sources.is_empty(),
        "{:?}",
        report.successful_sources
    );
    assert_eq!(report.packages.len(), 2);
    assert!(report
        .packages
        .iter()
        .all(|package| package.update == UpdateAvailability::Current));
    assert_eq!(report.failures.len(), 2);
    let mut backends: Vec<_> = report
        .failures
        .iter()
        .map(|failure| failure.backend.as_str())
        .collect();
    backends.sort();
    assert_eq!(backends, ["homebrew", "homebrew-cask"]);
    for failure in &report.failures {
        match &failure.error {
            EngineError::Execution(ExecutionError::Failed(completion)) => {
                assert_eq!(completion.code, Some(1));
            }
            other => panic!("expected the shared brew failure, got {other:?}"),
        }
    }
}

#[test]
fn homebrew_formula_details_report_a_failed_lookup() {
    let cancel = Cancellation::default();
    let mut homebrew = Homebrew::new(brew(|_| failed(1)));
    assert_eq!(homebrew.detect(&cancel).unwrap(), Availability::Available);
    native_failure(homebrew.details(&brew_id("homebrew", "wget"), &cancel), 1);
}

#[test]
fn homebrew_casks_validate_tokens_and_report_failed_lookups() {
    let cancel = Cancellation::default();
    let detected = |script: Script| {
        let mut cask = HomebrewCask::new(script);
        assert_eq!(cask.detect(&cancel).unwrap(), Availability::Available);
        cask
    };
    // A cask without a homepage has no grouping key; the display name falls
    // back to the token.
    let mut cask = detected(brew(|line| match line {
        "brew casks" => ok("plain\n"),
        "brew info --json=v2 --cask -- plain" => ok(&cask_json("plain", "")),
        other => panic!("unexpected {other}"),
    }));
    let found = cask.search("plain", &cancel).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].homepages.is_empty());
    assert_eq!(found[0].display_name, "plain");
    // `brew casks` and `brew info` may only name valid tokens.
    let mut cask = detected(brew(|_| ok("Bad Token\n")));
    invalid_response(cask.search("bad", &cancel), "invalid cask token");
    let mut cask = detected(brew(|line| match line {
        "brew casks" => ok("good\n"),
        _ => ok(&cask_json("-bad", "")),
    }));
    invalid_response(cask.search("good", &cancel), "invalid cask token");
    // Lookups keep brew's failures other than "no such cask".
    let mut cask = detected(brew(|_| failed(2)));
    native_failure(cask.lookup("good", &cancel), 2);
    native_failure(cask.installed(&cancel), 2);
    native_failure(cask.details(&brew_id("homebrew-cask", "good"), &cancel), 2);
    let mut cask = detected(brew(|_| ok("not json")));
    assert!(matches!(
        cask.installed(&cancel),
        Err(EngineError::InvalidResponse { .. })
    ));
    // Only installs can adopt an app, so only they have a plan.
    let script = brew(|_| ok(""));
    let mut cask = detected(script.clone());
    let upgrade = Operation::Upgrade(brew_id("homebrew-cask", "good"));
    assert_eq!(cask.operation_plan(&upgrade, &cancel).unwrap(), None);
    assert!(script.calls().iter().all(|line| !line.contains("info")));
}

#[test]
fn a_cask_homebrew_lost_the_definition_of_does_not_hide_the_others() {
    // What `brew info --json=v2 --cask --installed` said on Homebrew 7.0.12
    // for an installed cask it had no definition for, next to a healthy one.
    let report = serde_json::json!({"casks": [
        {
            "token": "lost", "full_token": "lost", "tap": null, "name": [],
            "desc": null, "homepage": null, "url": "", "version": "0.13.0",
            "installed": "0.13.0", "outdated": false, "artifacts": [],
        },
        {
            "token": "healthy", "full_token": "healthy", "tap": "homebrew/cask",
            "name": ["Healthy"], "desc": null, "homepage": "https://example.invalid",
            "version": "2.0", "installed": "1.0", "outdated": true, "artifacts": [],
        },
    ]})
    .to_string();
    let cancel = Cancellation::default();
    let mut cask = HomebrewCask::new(brew(move |line| match line {
        "brew info --json=v2 --cask --installed" => ok(&report),
        other => panic!("unexpected {other}"),
    }));
    assert_eq!(cask.detect(&cancel).unwrap(), Availability::Available);
    let installed = cask.installed(&cancel).unwrap();
    let names: Vec<_> = installed.iter().map(|p| p.id.name.as_str()).collect();
    assert_eq!(names, ["lost", "healthy"]);
    assert_eq!(installed[0].display_name, "lost");
    assert!(installed[0].homepages.is_empty());
    // No app to take an icon from.
    assert_eq!(installed[0].icon, None);
    assert_eq!(installed[1].homepages, ["https://example.invalid"]);
}

#[test]
fn a_formula_without_a_homepage_does_not_hide_the_others() {
    let report = serde_json::json!({"formulae": [
        {
            "full_name": "me/tools/plain", "desc": null, "homepage": null,
            "versions": {"stable": "1.0"}, "revision": 0,
            "installed": [{"version": "1.0"}], "linked_keg": "1.0",
            "outdated": false, "dependencies": [],
        },
        {
            "full_name": "wget", "desc": "fetch", "homepage": "https://example.invalid",
            "versions": {"stable": "1.0"}, "revision": 0,
            "installed": [{"version": "1.0"}], "linked_keg": "1.0",
            "outdated": false, "dependencies": [],
        },
    ]})
    .to_string();
    let cancel = Cancellation::default();
    let mut formula = Homebrew::new(brew(move |_| ok(&report)));
    assert_eq!(formula.detect(&cancel).unwrap(), Availability::Available);
    let installed = formula.installed(&cancel).unwrap();
    let names: Vec<_> = installed.iter().map(|p| p.id.name.as_str()).collect();
    assert_eq!(names, ["me/tools/plain", "wget"]);
    assert!(installed[0].homepages.is_empty());
    assert_eq!(installed[1].homepages, ["https://example.invalid"]);
}

#[test]
fn homebrew_cask_detection_rejects_a_prefix_that_is_not_text() {
    let mut cask = HomebrewCask::new(Script::new(|_| {
        Ok(Completion {
            code: Some(0),
            signal: None,
            stdout: vec![0xff, b'\n'],
            stderr: vec![],
            truncated: false,
            cancellation_deferred: false,
        })
    }));
    assert!(matches!(
        cask.detect(&Cancellation::default()),
        Err(EngineError::InvalidResponse { .. })
    ));
}

fn manager(kind: &str, script: Script) -> SystemManager<Script> {
    match kind {
        "dnf" => SystemManager::dnf(script),
        "pacman" => SystemManager::pacman(script),
        "zypper" => SystemManager::zypper(script),
        "snap" => SystemManager::snap(script),
        "apk" => SystemManager::apk(script),
        "xbps" => SystemManager::xbps(script),
        _ => SystemManager::macports(script),
    }
}

#[test]
fn pacman_updates_every_selected_package_in_one_transaction() {
    let script = Script::new(|_| ok(""));
    let mut pacman = manager("pacman", script.clone());
    let updates = ["systemd", "systemd-libs"]
        .map(|name| Operation::Upgrade(system_id("pacman", name, "x86_64")));
    let mut messages = vec![];
    let outcomes = pacman
        .execute_group(&updates, &Cancellation::default(), &mut |item| {
            messages.push(item)
        })
        .unwrap()
        .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert!(
        matches!(&messages[..], [Progress::Message(text)] if text == "Updating systemd and systemd-libs in one transaction…")
    );
    // The same command the batch runner was asked to approve.
    let planned = &pkgdeck_core::batch::batch_commands(&updates).unwrap()[0][0];
    assert_eq!(planned.program, "/usr/bin/pacman");
    assert_eq!(
        script.calls(),
        [format!("w:pacman {}", planned.args.join(" "))]
    );
    // A failed transaction fails the whole run.
    let failing = Script::new(|_| failed(1));
    native_failure(
        manager("pacman", failing)
            .execute_group(&updates, &Cancellation::default(), &mut |_| {})
            .unwrap(),
        1,
    );
    // One package, other changes, or other managers aren't grouped here.
    let script = Script::new(|_| ok(""));
    let mut pacman = manager("pacman", script.clone());
    assert!(pacman
        .execute_group(&updates[..1], &Cancellation::default(), &mut |_| {})
        .is_none());
    let mixed = [
        updates[0].clone(),
        Operation::Install(system_id("pacman", "jq", "x86_64")),
    ];
    invalid_response(
        pacman
            .execute_group(&mixed, &Cancellation::default(), &mut |_| {})
            .unwrap(),
        "mixed pacman batch",
    );
    let dnf = ["one", "two"].map(|name| Operation::Upgrade(system_id("dnf", name, "x86_64")));
    assert!(manager("dnf", script.clone())
        .execute_group(&dnf, &Cancellation::default(), &mut |_| {})
        .is_none());
    assert!(script.calls().is_empty());
}

/// pacman's updates and what each updatable package depends on, as
/// systemd 262.1 found them.
fn pacman_lockstep_script() -> Script {
    Script::new(|call| {
        if call == "pacman -Qu" {
            return ok("curl 8.22.0-1 -> 8.23.0-1\n\
systemd 262-1 -> 262.1-1\n\
systemd-libs 262-1 -> 262.1-1\n\
systemd-sysvcompat 262-1 -> 262.1-1\n\
zlib 1:1.3.2-3 -> 1:1.3.2-4 [ignored]\n");
        }
        if call.starts_with("pacman -Qi -- ") {
            return ok("Name            : curl\n\
Architecture    : x86_64\n\
Depends On      : ca-certificates  zlib\n\
\n\
Name            : systemd\n\
Architecture    : x86_64\n\
Depends On      : systemd-libs=262  acl  bash\n\
\n\
Name            : systemd-sysvcompat\n\
Architecture    : x86_64\n\
Depends On      : systemd=262\n\
\n\
Name            : systemd-libs\n\
Architecture    : x86_64\n\
Depends On      : glibc  libcap\n");
        }
        exit(1, "")
    })
}

#[test]
fn pacman_updates_bring_along_what_needs_the_version_they_replace() {
    let cancel = Cancellation::default();
    let update = |name: &str| Operation::Upgrade(system_id("pacman", name, "x86_64"));
    let script = pacman_lockstep_script();
    let mut pacman = manager("pacman", script.clone());
    // systemd pins systemd-libs, and systemd-sysvcompat pins systemd.
    assert_eq!(
        pacman.lockstep(&[update("systemd-libs")], &cancel).unwrap(),
        [update("systemd"), update("systemd-sysvcompat")]
    );
    // Only the other updates are read.
    assert_eq!(
        script.calls(),
        [
            "pacman -Qu",
            "pacman -Qi -- curl systemd systemd-sysvcompat"
        ]
    );
    assert_eq!(
        pacman.lockstep(&[update("systemd")], &cancel).unwrap(),
        [update("systemd-sysvcompat")]
    );
    // Installs bring nothing; neither does what nothing pins, or a batch
    // that has them all.
    let jq = Operation::Install(system_id("pacman", "jq", "x86_64"));
    assert!(pacman.lockstep(&[jq], &cancel).unwrap().is_empty());
    assert!(pacman
        .lockstep(&[update("curl")], &cancel)
        .unwrap()
        .is_empty());
    assert!(pacman
        .lockstep(&[update("systemd-sysvcompat")], &cancel)
        .unwrap()
        .is_empty());
    let all = ["curl", "systemd", "systemd-libs", "systemd-sysvcompat"].map(update);
    let script = pacman_lockstep_script();
    let mut pacman = manager("pacman", script.clone());
    assert!(pacman.lockstep(&all, &cancel).unwrap().is_empty());
    assert_eq!(script.calls(), ["pacman -Qu"]);
    // A listing that fails is an error, so nothing joins.
    let mut broken = manager(
        "pacman",
        Script::new(|call| {
            if call == "pacman -Qu" {
                ok("systemd 262-1 -> 262.1-1\nsystemd-sysvcompat 262-1 -> 262.1-1\n")
            } else {
                failed(1)
            }
        }),
    );
    native_failure(broken.lockstep(&[update("systemd")], &cancel), 1);
    // Other managers update what they need themselves.
    let script = pacman_lockstep_script();
    let dnf = Operation::Upgrade(system_id("dnf", "systemd", "x86_64"));
    assert!(manager("dnf", script.clone())
        .lockstep(&[dnf], &cancel)
        .unwrap()
        .is_empty());
    assert!(script.calls().is_empty());
}

#[test]
fn pacman_follows_version_pins_even_when_the_dependent_is_listed_first() {
    let script = Script::new(|call| match call {
        "pacman -Qu" => ok("a-client 1-1 -> 2-1\nb-library 1-1 -> 2-1\nz-root 1-1 -> 2-1\n"),
        "pacman -Qi -- a-client b-library" => ok("Name            : a-client\n\
             Architecture    : x86_64\n\
             Depends On      : b-library=1-1\n\n\
             Name            : b-library\n\
             Architecture    : x86_64\n\
             Depends On      : z-root=1-1\n"),
        _ => exit(1, ""),
    });
    let update = |name| Operation::Upgrade(system_id("pacman", name, "x86_64"));
    let mut pacman = manager("pacman", script);
    assert_eq!(
        pacman
            .lockstep(&[update("z-root")], &Cancellation::default())
            .expect("read pacman version pins"),
        [update("b-library"), update("a-client")]
    );
}

#[test]
fn apk_xbps_and_macports_writes_use_fixed_noninteractive_commands() {
    let all = |backend: &str| {
        let id = system_id(backend, "tool", std::env::consts::ARCH);
        [
            Operation::Refresh {
                backend: backend.into(),
            },
            Operation::Install(id.clone()),
            Operation::Remove(id.clone()),
            Operation::Upgrade(id),
            Operation::UpgradeAll {
                backend: backend.into(),
            },
        ]
    };
    for (backend, expected) in [
        (
            "apk",
            [
                "w:apk update",
                "w:apk add -- tool",
                "w:apk del -- tool",
                "w:apk upgrade --update-cache -- tool",
                "w:apk upgrade --update-cache",
            ],
        ),
        (
            "xbps",
            [
                "w:xbps-install -S",
                "w:xbps-install -y tool",
                "w:xbps-remove -y tool",
                "w:xbps-install -Syu tool",
                "w:xbps-install -Syu",
            ],
        ),
        (
            "macports",
            [
                "w:port -N selfupdate",
                "w:port -N install tool",
                "w:port -N uninstall tool",
                "w:port -N upgrade tool",
                "w:port -N upgrade outdated",
            ],
        ),
    ] {
        let script = Script::new(|_| ok(""));
        let mut backend_impl = manager(backend, script.clone());
        for operation in all(backend) {
            run(&mut backend_impl, &operation).unwrap();
        }
        assert_eq!(script.calls(), expected);
        // None of them offers a cleanup task.
        assert!(matches!(
            run(
                &mut backend_impl,
                &Operation::Clean(cleanup_id(backend, "cache"))
            ),
            Err(EngineError::Unsupported {
                capability: Capability::Clean,
                ..
            })
        ));
        assert_eq!(script.calls().len(), 5);
    }
}

#[test]
fn apk_refuses_local_archives_before_fetching_them() {
    let script = Script::new(|_| ok(""));
    let mut apk = SystemManager::apk(script.clone());
    let mut id = system_id("apk", "tool", "x86_64");
    id.reference = Some(format!(
        "artifact:deb:{}::https://example.invalid/tool.deb",
        "0".repeat(64)
    ));
    invalid_response(
        run(&mut apk, &Operation::Install(id)),
        "unsupported local archive",
    );
    assert!(script.calls().is_empty());
}

#[test]
fn system_managers_reject_malformed_listings() {
    let cancel = Cancellation::default();
    for (kind, installed, output, expected) in [
        ("dnf", true, "tool|x86_64\n", "invalid repoquery metadata"),
        (
            "dnf",
            true,
            "tool|x86_64||Summary\n",
            "invalid package metadata",
        ),
        ("pacman", true, "tool\n", "invalid package metadata"),
        (
            "zypper",
            true,
            r#"<solvable name="tool" arch="x86_64"/>"#,
            "invalid XML metadata",
        ),
        (
            "snap",
            true,
            "Name Version\ntool\n",
            "invalid list metadata",
        ),
    ] {
        let mut backend = manager(kind, Script::new(move |_| ok(output)));
        let result = if installed {
            backend.installed(&cancel)
        } else {
            backend.search("tool", &cancel)
        };
        invalid_response(result, expected);
    }
    // Blank lines between Pacman entries are skipped.
    let mut pacman = manager(
        "pacman",
        Script::new(|line| match line {
            "pacman -Q" => ok("\ntool 1.0-1\n\n"),
            _ => failed(1),
        }),
    );
    let installed = pacman.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].installed_version.as_deref(), Some("1.0-1"));
}

#[test]
fn system_manager_queries_validate_names_and_exit_codes() {
    let cancel = Cancellation::default();
    let script = Script::new(|_| exit(1, ""));
    let mut dnf = manager("dnf", script.clone());
    invalid_response(dnf.search("-rf", &cancel), "invalid package query");
    assert!(script.calls().is_empty());
    native_failure(dnf.search("tool", &cancel), 1);
}

#[test]
fn held_snaps_list_no_update() {
    // Measured with snapd 2.78: `snap refresh --hold=1h hello-world` marks
    // it held, `snap refresh --list` still lists it, and `snap refresh`
    // says "All snaps up to date".
    let script = Script::new(|line| match line {
        "snap list" => ok(
            "Name         Version  Rev  Tracking       Publisher    Notes\n\
             hello-world  6.3      27   -              canonical**  held\n\
             firefox      150.0    9113 latest/stable  mozilla**    -\n\
             core22       20261001 2955 latest/stable  canonical**  base,held\n",
        ),
        "snap refresh --list" => ok("Name         Version  Rev   Size    Publisher    Notes\n\
             hello-world  6.4      29    20.5kB  canonical**  -\n\
             firefox      151.0    9200  300MB   mozilla**    -\n\
             core22       20261101 3000  70MB    canonical**  base\n"),
        _ => failed(1),
    });
    let installed = manager("snap", script)
        .installed(&Cancellation::default())
        .unwrap();
    let update = |name: &str| {
        let package = installed
            .iter()
            .find(|package| package.id.name == name)
            .unwrap();
        (package.update.clone(), package.candidate_version.clone())
    };
    assert_eq!(
        update("firefox"),
        (UpdateAvailability::Available, Some("151.0".into()))
    );
    // A held snap stays on the version it has.
    for (held, version) in [("hello-world", "6.3"), ("core22", "20261001")] {
        assert_eq!(
            update(held),
            (UpdateAvailability::Current, Some(version.into())),
            "{held}"
        );
    }
}

#[test]
fn update_listings_propagate_cancellation_and_tolerate_failure() {
    let cancel = Cancellation::default();
    let listing = |updates: fn() -> Reply| {
        manager(
            "apk",
            Script::new(move |line| match line {
                "apk list --installed" => ok("tool-1.0-r0 x86_64 {tool} (MIT) [installed]\n"),
                _ => updates(),
            }),
        )
    };
    assert!(matches!(
        listing(|| Err(ExecutionError::Cancelled)).installed(&cancel),
        Err(EngineError::Cancelled)
    ));
    // apk exits 0 when nothing needs an update, so a failed listing can't
    // tell: the row is still listed, with its update unknown.
    let installed = listing(|| failed(1)).installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].update, UpdateAvailability::Unknown);
}

/// Reading a `.snap` runs `snap info`, so the check runs in a child test
/// process whose PATH holds only a synthetic `snap`.
#[test]
fn snap_archives_stop_when_the_assertion_is_not_acknowledged() {
    let Some(base) = std::env::var_os("PKGDECK_ENGINE_SNAP_DIR").map(std::path::PathBuf::from)
    else {
        let base = temp_dir("snap");
        let snap = base.join("snap");
        pkgdeck_core::test_support::write_executable(
            &snap,
            "#!/bin/sh\nprintf 'name: synthetic-snap\\nversion: 1.0\\nsummary: Synthetic\\n'\n",
        )
        .unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "snap_archives_stop_when_the_assertion_is_not_acknowledged",
            ])
            .env("PKGDECK_ENGINE_SNAP_DIR", &base)
            .env("PATH", &base)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
        std::fs::remove_dir_all(base).unwrap();
        return;
    };
    let archive = base.join("sample.snap");
    std::fs::write(&archive, b"synthetic snap").unwrap();
    std::fs::write(base.join("sample.assert"), b"synthetic assertion").unwrap();
    let cancel = Cancellation::default();
    let package = pkgdeck_core::artifact::inspect(archive.to_str().unwrap(), &cancel).unwrap();
    let install = Operation::Install(package.id);
    for (answer, check) in [
        (
            (|| Err(ExecutionError::Disabled("snap not found".into()))) as fn() -> Reply,
            (|result| {
                assert!(matches!(
                    result,
                    Err(EngineError::Execution(ExecutionError::Disabled(_)))
                ))
            }) as fn(Result<OperationOutcome, EngineError>),
        ),
        (|| exit(1, ""), |result| native_failure(result, 1)),
    ] {
        let script = Script::new(move |_| answer());
        let mut snap = SystemManager::snap(script.clone());
        check(run(&mut snap, &install));
        let calls = script.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].starts_with("w:snap ack "));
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
fn detected(mut tool: DevTool<Script>) -> DevTool<Script> {
    assert_eq!(
        tool.detect(&Cancellation::default()).unwrap(),
        Availability::Available
    );
    tool
}

#[test]
fn explicit_manager_homes_scope_pipx_composer_and_gem_tools() {
    for (make, variable, home, backend, name) in [
        (
            DevTool::pipx as fn(Script) -> DevTool<Script>,
            "PIPX_HOME",
            "/opt/pipx",
            "pipx",
            "tool",
        ),
        (
            DevTool::composer,
            "COMPOSER_HOME",
            "/opt/composer",
            "composer",
            "vendor/tool",
        ),
        (DevTool::gem, "GEM_HOME", "/opt/gems", "gem", "tool"),
    ] {
        let script = Script::new(|line| {
            if line.ends_with("--version") {
                ok("1.0\n")
            } else {
                failed(1)
            }
        })
        .with_env(variable, home);
        let mut tool = detected(make(script.clone()));
        // The configured home is the scope; no home lookup runs.
        assert_eq!(script.calls().len(), 1);
        // Only a package in that home reaches the (failing) native upgrade.
        invalid_response(
            run(
                &mut tool,
                &Operation::Upgrade(dev_id(backend, name, "/elsewhere")),
            ),
            "foreign identity",
        );
        native_failure(
            run(&mut tool, &Operation::Upgrade(dev_id(backend, name, home))),
            1,
        );
        assert!(script.calls()[1].starts_with(&format!("w:{backend} ")));
    }
}

#[test]
fn development_inventories_report_failed_listings() {
    let cancel = Cancellation::default();
    let mut pip = detected(DevTool::pip(
        Script::new(|line| match line {
            "pip --version" => ok("pip 25.0\n"),
            _ => failed(1),
        })
        .with_env("VIRTUAL_ENV", "/venv"),
    ));
    native_failure(pip.installed(&cancel), 1);
    let mut composer = detected(DevTool::composer(
        Script::new(|line| match line {
            "composer --version" => ok("Composer 2\n"),
            _ => failed(1),
        })
        .with_env("COMPOSER_HOME", "/opt/composer"),
    ));
    native_failure(composer.installed(&cancel), 1);
    // Composer upgrades each outdated package; a failed one fails the batch.
    let script = Script::new(|line| match line {
        "composer --version" => ok("Composer 2\n"),
        "composer global show --format=json" => {
            ok(r#"{"installed":[{"name":"vendor/tool","version":"1.0.0"}]}"#)
        }
        "composer global show --outdated --format=json" => {
            ok(r#"{"installed":[{"name":"vendor/tool","version":"1.0.0","latest":"1.1.0"}]}"#)
        }
        _ => failed(1),
    })
    .with_env("COMPOSER_HOME", "/opt/composer");
    let mut composer = detected(DevTool::composer(script.clone()));
    native_failure(
        run(
            &mut composer,
            &Operation::UpgradeAll {
                backend: "composer".into(),
            },
        ),
        1,
    );
    assert_eq!(
        script.calls().last().unwrap(),
        "w:composer global require --no-interaction --no-progress vendor/tool"
    );
}

#[test]
fn mise_lists_tools_without_update_data_and_upgrades_only_installed_ones() {
    let cancel = Cancellation::default();
    let script = Script::new(|line| match line {
        "mise --version" => ok("2026.9.0\n"),
        "mise ls --global --json" => ok(
            r#"{"node":[{"version":"22.0.0","installed":true,"active":true}],"go":[{"version":"1.25","installed":false}]}"#,
        ),
        "mise outdated --json" => failed(1),
        "mise registry --json" => ok(
            r#"[{"short":"nodejs-extra","description":"Other","aliases":[]},{"short":"node","aliases":["nodejs"]},{"short":"bun","aliases":["nodejs"]}]"#,
        ),
        other => panic!("unexpected {other}"),
    })
    .with_env("MISE_DATA_DIR", "/opt/mise");
    let mut mise = detected(DevTool::mise(script.clone()));
    // An unavailable update check leaves the installed version current.
    let installed = mise.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].summary, "Global mise tool");
    assert_eq!(installed[0].update, UpdateAvailability::Current);
    // Exact names use the registry too; alias matches rank before others.
    let found = mise.lookup("nodejs", &cancel).unwrap();
    let names: Vec<_> = found
        .iter()
        .map(|package| package.id.name.as_str())
        .collect();
    assert_eq!(names, ["node", "bun", "nodejs-extra", "nodejs"]);
    assert_eq!(found[0].installed_version.as_deref(), Some("22.0.0"));
    // With no installed global tool, upgrading everything does nothing.
    let script = Script::new(|line| match line {
        "mise --version" => ok("2026.9.0\n"),
        "mise ls --global --json" => ok("{}"),
        other => panic!("unexpected {other}"),
    })
    .with_env("MISE_DATA_DIR", "/opt/mise");
    let mut mise = detected(DevTool::mise(script.clone()));
    run(
        &mut mise,
        &Operation::UpgradeAll {
            backend: "mise".into(),
        },
    )
    .unwrap();
    assert!(script.calls().iter().all(|line| !line.starts_with("w:")));
}

#[test]
fn ai_tool_offers_do_not_repeat_a_registry_hit() {
    let script = Script::new(|line| match line {
        "npm root --global" => ok("/opt/npm/lib/node_modules\n"),
        "npm ls --global --depth=0 --json" => ok(r#"{"dependencies":{}}"#),
        line if line.starts_with("npm search") => {
            ok(r#"[{"name":"@openai/codex","version":"1.0.0","description":"Registry entry"}]"#)
        }
        _ => failed(1),
    });
    let mut npm = detected(DevTool::npm(script));
    let found = npm.search("codex", &Cancellation::default()).unwrap();
    let codex: Vec<_> = found
        .iter()
        .filter(|package| package.id.name == "@openai/codex")
        .collect();
    assert_eq!(codex.len(), 1);
    assert_eq!(codex[0].summary, "Registry entry");
}

#[test]
fn cargo_rejects_listed_tools_with_invalid_names() {
    let mut cargo = detected(DevTool::cargo(
        Script::new(|line| match line {
            "cargo --version" => ok("cargo 1.90.0\n"),
            _ => ok("-evil v1.0.0:\n    evil\n"),
        })
        .with_env("HOME", "/home/user"),
    ));
    invalid_response(
        cargo.installed(&Cancellation::default()),
        "invalid package name",
    );
}

#[test]
fn flatpak_update_checks_and_bundle_scopes() {
    let cancel = Cancellation::default();
    let app = "org.example.App\tx86_64\tstable\t1.0\tApp\tflathub\t\tExample";
    // The update check cannot run at all.
    let mut flatpak = Flatpak::new(Script::new(move |line| {
        if line.contains(" list ") {
            ok(app)
        } else {
            Err(ExecutionError::Disabled("Flatpak not found".into()))
        }
    }));
    assert!(matches!(
        flatpak.installed(&cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
    // A bundle installs where the person chose: this user or the system.
    let base = temp_dir("system-bundle");
    let bundle = base.join("synthetic.flatpak");
    std::fs::write(
        &bundle,
        include_bytes!("../src/backends/fixtures/synthetic.flatpak"),
    )
    .unwrap();
    let mut id = pkgdeck_core::artifact::inspect(bundle.to_str().unwrap(), &cancel)
        .unwrap()
        .id;
    let user = id.scope.clone();
    for (scope, flag) in [
        (user, "--user install"),
        (Scope::System, "--system install"),
    ] {
        id.scope = scope;
        let script = Script::new(|_| ok(""));
        let mut flatpak = Flatpak::new(script.clone());
        run(&mut flatpak, &Operation::Install(id.clone())).unwrap();
        let calls = script.calls();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].contains(flag), "{calls:?}");
        assert!(calls[0].contains("--bundle"), "{calls:?}");
        // Only the system installation runs with the password.
        assert_eq!(calls[0].starts_with("w:sys:"), id.scope == Scope::System);
    }
    // Nowhere else, and never before the file is checked.
    let uid = rustix::process::getuid().as_raw();
    for scope in [
        Scope::User { uid: uid + 1 },
        Scope::Environment {
            path: "/opt/flatpak".into(),
        },
    ] {
        id.scope = scope;
        let script = Script::new(|_| ok(""));
        let mut flatpak = Flatpak::new(script.clone());
        invalid_response(
            run(&mut flatpak, &Operation::Install(id.clone())),
            "invalid Flatpak scope",
        );
        assert!(script.calls().is_empty());
    }
    // The file itself still has to be the one that was reviewed.
    id.scope = Scope::System;
    id.name = "org.example.Other".into();
    let script = Script::new(|_| ok(""));
    let mut flatpak = Flatpak::new(script.clone());
    invalid_response(
        run(&mut flatpak, &Operation::Install(id)),
        "identity changed",
    );
    assert!(script.calls().is_empty());
    std::fs::remove_dir_all(base).unwrap();
}

#[test]
fn apt_plans_and_writes_cover_upgrades() {
    let cancel = Cancellation::default();
    let upgrade = Operation::Upgrade(system_id("apt", "tool", "amd64"));
    let plan = Apt::new(Script::new(|_| {
        ok("Inst tool [0.9] (1.0 Debian:stable [amd64])\n1 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n")
    }))
    .operation_plan(&upgrade, &cancel)
    .unwrap()
    .unwrap();
    assert_eq!(plan.changes[0].action, PlannedAction::Upgrade);
    assert_eq!(plan.changes[0].installed_version.as_deref(), Some("0.9"));
    // APT refusing a simulation is a failure, not an empty plan.
    native_failure(
        Apt::new(Script::new(|_| exit(100, ""))).operation_plan(&upgrade, &cancel),
        100,
    );
    native_failure(
        Apt::new(Script::new(|_| exit(100, ""))).apt_upgrade_plan(&cancel),
        100,
    );
    // A full upgrade is one native write; upgrades of several packages
    // share one transaction.
    let script = Script::new(|_| ok(""));
    let mut apt = Apt::new(script.clone());
    run(
        &mut apt,
        &Operation::UpgradeAll {
            backend: "apt".into(),
        },
    )
    .unwrap();
    assert_eq!(script.calls(), ["w:apt UpgradeAll"]);
    struct Group(Arc<Mutex<String>>);
    impl Transport for Group {
        fn apt_query(&self, mode: &str, _: &str, _: &str, _: &Cancellation) -> Reply {
            assert_eq!(mode, "installed");
            let rows: Vec<_> = ["tool", "other"].into_iter().map(|name| serde_json::json!({
                "package": {"id": system_id("apt", name, "amd64"), "display_name": name,
                    "summary": "", "installed_version": "0.9", "candidate_version": "1.0", "update": "available"},
                "description": "", "dependencies": []
            })).collect();
            ok(&serde_json::to_string(&rows).unwrap())
        }
        fn system_manager(
            &self,
            executable: &str,
            args: &[OsString],
            _: &Cancellation,
            write: bool,
        ) -> Reply {
            assert_eq!(executable, "apt-get");
            assert_eq!(
                args.last().and_then(|arg| arg.to_str()),
                Some("dist-upgrade")
            );
            assert!(!write);
            ok(concat!(
                "2 upgraded, 0 newly installed, 0 to remove and 0 not upgraded.\n",
                "Inst tool [0.9] (1.0 Debian:stable [amd64])\n",
                "Inst other [0.9] (1.0 Debian:stable [amd64])\n",
            ))
        }
        fn apt_write_group(&self, actions: &[AptAction], _: &Cancellation) -> Reply {
            *self.0.lock().unwrap() = format!("{actions:?}");
            ok("")
        }
    }
    let grouped = Arc::new(Mutex::new(String::new()));
    Apt::new(Group(grouped.clone()))
        .execute_group(
            &[
                upgrade,
                Operation::Upgrade(system_id("apt", "other", "amd64")),
            ],
            &cancel,
            &mut |_| {},
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        *grouped.lock().unwrap(),
        r#"[Upgrade("tool:amd64"), Upgrade("other:amd64")]"#
    );
}

#[test]
fn homebrew_upgrades_every_formula_and_validates_cask_answers() {
    let cancel = Cancellation::default();
    let script = brew(|_| ok(""));
    let mut homebrew = Homebrew::new(script.clone());
    homebrew.detect(&cancel).unwrap();
    run(
        &mut homebrew,
        &Operation::UpgradeAll {
            backend: "homebrew".into(),
        },
    )
    .unwrap();
    assert_eq!(script.calls().last().unwrap(), "w:brew upgrade --formula");
    // A cask prefix must be absolute.
    let mut cask = HomebrewCask::new(Script::new(|_| ok("relative/prefix\n")));
    invalid_response(cask.detect(&cancel), "prefix must be absolute");
    // Details need a readable report.
    let mut cask = HomebrewCask::new(brew(|_| ok("not json")));
    cask.detect(&cancel).unwrap();
    assert!(matches!(
        cask.details(&brew_id("homebrew-cask", "good"), &cancel),
        Err(EngineError::InvalidResponse { .. })
    ));
}

#[test]
fn homebrew_never_launches_commands_for_foreign_operations() {
    let cancel = Cancellation::default();
    let script = brew(|_| ok(""));
    let mut formula = Homebrew::new(script.clone());
    formula.detect(&cancel).expect("detect a formula prefix");
    let mut cask = HomebrewCask::new(script.clone());
    cask.detect(&cancel).expect("detect a cask prefix");
    let before = script.calls();
    for operation in [
        Operation::UpgradeAll {
            backend: "homebrew-cask".into(),
        },
        Operation::Clean(cleanup_id("apt", "autoremove")),
        Operation::Clean(cleanup_id("apt", "cleanup")),
        Operation::Clean(cleanup_id("homebrew", "cache")),
        Operation::Install(brew_id("homebrew-cask", "fixture")),
        Operation::Install(PackageId {
            architecture: "foreign-architecture".into(),
            ..brew_id("homebrew", "fixture")
        }),
        Operation::Install(brew_id("homebrew", "not a formula")),
    ] {
        assert!(
            matches!(
                run(&mut formula, &operation),
                Err(EngineError::InvalidResponse { .. })
            ),
            "{operation:?}"
        );
    }
    for operation in [
        Operation::UpgradeAll {
            backend: "homebrew".into(),
        },
        Operation::Install(brew_id("homebrew", "fixture")),
        Operation::Install(PackageId {
            architecture: "foreign-architecture".into(),
            ..brew_id("homebrew-cask", "fixture")
        }),
    ] {
        assert!(
            matches!(
                run(&mut cask, &operation),
                Err(EngineError::InvalidResponse { .. })
            ),
            "{operation:?}"
        );
    }
    assert_eq!(script.calls(), before);
    run(
        &mut formula,
        &Operation::Clean(cleanup_id("homebrew", "cleanup")),
    )
    .expect("allow cleanup for this source");
    run(
        &mut cask,
        &Operation::UpgradeAll {
            backend: "homebrew-cask".into(),
        },
    )
    .expect("allow a cask upgrade for this source");
    assert_eq!(
        &script.calls()[before.len()..],
        ["w:brew cleanup", "w:brew upgrade --cask"]
    );
}

#[test]
fn development_homes_come_from_the_environment_or_the_manager() {
    let cancel = Cancellation::default();
    // uv's configured tool directory is used as is.
    let script = Script::new(|_| ok("uv 0.9\n")).with_env("UV_TOOL_DIR", "/opt/uv-tools");
    let mut uv = detected(DevTool::uv(script.clone()));
    assert_eq!(script.calls(), ["uv --version"]);
    native_failure_or_ok(&mut uv);
    // RubyGems names its user directory in `gem env`.
    for (env, expected) in [
        (
            "  - USER INSTALLATION DIRECTORY: /home/user/.local/share/gem/ruby/3.3.0\n",
            Ok(()),
        ),
        ("  - USER INSTALLATION DIRECTORY: relative\n", Err(())),
        ("  - INSTALLATION DIRECTORY: /usr/lib/ruby\n", Err(())),
    ] {
        let mut gem = DevTool::gem(Script::new(move |line| match line {
            "gem env" => ok(env),
            _ => ok("3.5\n"),
        }));
        match (gem.detect(&cancel), expected) {
            (Ok(Availability::Available), Ok(())) => {}
            (Err(EngineError::Execution(ExecutionError::Invalid(reason))), Err(())) => {
                assert_eq!(reason, "RubyGems user directory must be absolute")
            }
            (other, _) => panic!("{env:?}: {other:?}"),
        }
    }
    let _ = cancel;
}

/// uv lists nothing installed here, so upgrading everything writes nothing.
fn native_failure_or_ok(uv: &mut DevTool<Script>) {
    assert!(uv.installed(&Cancellation::default()).unwrap().is_empty());
}

#[test]
fn development_listings_report_failing_exit_statuses() {
    let cancel = Cancellation::default();
    let mut pip = detected(DevTool::pip(
        Script::new(|line| match line {
            "pip --version" => ok("pip 25.0\n"),
            _ => exit(2, ""),
        })
        .with_env("VIRTUAL_ENV", "/venv"),
    ));
    native_failure(pip.installed(&cancel), 2);
    let mut composer = detected(DevTool::composer(
        Script::new(|line| match line {
            "composer --version" => ok("Composer 2\n"),
            _ => exit(2, ""),
        })
        .with_env("COMPOSER_HOME", "/opt/composer"),
    ));
    native_failure(composer.installed(&cancel), 2);
    // mise names with an invalid backend prefix are refused.
    let script = Script::new(|_| ok("2026.9.0\n")).with_env("MISE_DATA_DIR", "/opt/mise");
    let mut mise = detected(DevTool::mise(script.clone()));
    for name in ["Upper:tool", ":tool"] {
        invalid_response(
            run(
                &mut mise,
                &Operation::Upgrade(dev_id("mise", name, "/opt/mise")),
            ),
            "foreign identity",
        );
    }
    assert_eq!(script.calls().len(), 1);
}

fn cask_update(name: &str) -> Operation {
    Operation::Upgrade(PackageId {
        backend: "homebrew-cask".into(),
        name: name.into(),
        architecture: std::env::consts::ARCH.into(),
        scope: Scope::Environment {
            path: PREFIX.into(),
        },
        remote: None,
        reference: None,
    })
}
/// What `brew info` says about casks, as (name, installed, latest).
fn cask_versions(casks: &[(&str, &str, &str)]) -> String {
    let casks: Vec<_> = casks
        .iter()
        .map(|(name, installed, latest)| {
            serde_json::json!({
                "full_token": name, "name": [name], "desc": null, "homepage": null,
                "version": latest, "installed": installed, "outdated": installed != latest,
            })
        })
        .collect();
    serde_json::json!({ "casks": casks }).to_string()
}
/// A failed `brew`, with what it printed to standard output and error.
fn brew_failed(stdout: &str, stderr: &str) -> Reply {
    Err(ExecutionError::Failed(Completion {
        code: Some(1),
        signal: None,
        stdout: stdout.into(),
        stderr: stderr.into(),
        truncated: false,
        cancellation_deferred: false,
    }))
}
fn cask_ready(script: &Script) -> HomebrewCask<Script> {
    let mut casks = HomebrewCask::new(script.clone());
    casks.detect(&Cancellation::default()).unwrap();
    script.calls.lock().unwrap().clear();
    casks
}
/// What a failed update's error says went wrong.
fn said(result: &Result<OperationOutcome, EngineError>) -> (String, String) {
    match result {
        Err(EngineError::Execution(ExecutionError::Failed(result))) => (
            String::from_utf8_lossy(&result.stdout).into_owned(),
            String::from_utf8_lossy(&result.stderr).into_owned(),
        ),
        other => panic!("not a failed brew: {other:?}"),
    }
}

#[test]
fn cask_updates_run_in_one_brew_so_one_password_covers_them() {
    let script = brew(|line| panic!("unexpected {line}"));
    let script = Script {
        answer: Arc::new(move |line| match line {
            "w:brew upgrade --cask -- first second tap/tools/third" => ok(""),
            "brew info --json=v2 --cask -- first second tap/tools/third" => ok(&cask_versions(&[
                ("first", "2", "2"),
                ("second", "2", "2"),
                ("tap/tools/third", "2", "2"),
            ])),
            other => (script.answer)(other),
        }),
        ..Script::new(|_| ok(""))
    };
    let operations = ["first", "second", "tap/tools/third"].map(cask_update);
    let mut casks = cask_ready(&script);
    let mut progress = vec![];
    let results = casks
        .execute_joined(&operations, &Cancellation::default(), &mut |item| {
            progress.push(item);
        })
        .unwrap();
    assert_eq!(results, vec![Ok(OperationOutcome::default()); 3]);
    assert_eq!(
        script.calls(),
        [
            "w:brew upgrade --cask -- first second tap/tools/third",
            "brew info --json=v2 --cask -- first second tap/tools/third",
        ]
    );
    assert_eq!(progress.len(), 1);
}

/// What Homebrew 7.0.12 printed to standard error for `brew upgrade --cask`
/// in a macOS VM: one cask stopped at sudo, one whose installer failed, and
/// the others went on.
const TWO_FAILED: &str = "\
==> Fetching downloads for: worked, locked, tap/tools/strict and quiet
Warning: No checksum defined for cask 'worked', skipping verification.
✔︎ Cask worked (2)
sudo: no password was provided
sudo: a password is required
Warning: Reverting upgrade for Cask locked
Warning: Temporary files retained at:
/private/tmp/cask-locked-20261104-17176-6h0yvt
Error: locked: Failure while executing; `/usr/bin/sudo -A -E -- /usr/bin/true` exited with 1. Here's the output:
sudo: no password was provided
sudo: a password is required
Warning: Reverting upgrade for Cask tap/tools/strict
Error: tap/tools/strict: Failure while executing; `/usr/bin/false` exited with 1.
Error: Not upgrading 1 pinned package:
";

#[test]
fn each_cask_gets_its_own_result_from_one_brew() {
    let script = brew(|line| match line {
        "w:brew upgrade --cask -- worked locked tap/tools/strict quiet" => {
            brew_failed("==> Upgrading worked\n", TWO_FAILED)
        }
        "brew info --json=v2 --cask -- worked locked tap/tools/strict quiet" => {
            ok(&cask_versions(&[
                ("worked", "2", "2"),
                ("locked", "1", "2"),
                ("tap/tools/strict", "1", "2"),
                ("quiet", "2", "2"),
            ]))
        }
        other => panic!("unexpected {other}"),
    });
    let operations = ["worked", "locked", "tap/tools/strict", "quiet"].map(cask_update);
    let results = cask_ready(&script)
        .execute_joined(&operations, &Cancellation::default(), &mut |_| {})
        .unwrap();
    assert!(results[0].is_ok(), "{:?}", results[0]);
    assert!(results[3].is_ok(), "{:?}", results[3]);
    // Each failure says only its own: a cask that stopped at sudo is told
    // apart from one whose installer failed by this text.
    let (out, locked) = said(&results[1]);
    assert_eq!(out, "");
    assert_eq!(
        locked,
        "Error: locked: Failure while executing; `/usr/bin/sudo -A -E -- /usr/bin/true` \
         exited with 1. Here's the output:\nsudo: no password was provided\n\
         sudo: a password is required\n"
    );
    let (out, strict) = said(&results[2]);
    assert_eq!(out, "");
    assert_eq!(
        strict,
        "Error: tap/tools/strict: Failure while executing; `/usr/bin/false` exited with 1.\n"
    );
    // One `brew`, then one look at what it left.
    assert_eq!(script.calls().len(), 2);
}

#[test]
fn a_cask_that_stops_brew_is_left_out_so_the_rest_share_one_brew() {
    // One ticked cask is gone, or its tap is, and brew stops before it
    // updates anything. Running the rest one by one would ask once each.
    for (gone, said_by_brew, look) in [
        (
            "gone",
            "Error: Cask 'gone' is not installed.\n",
            ok(&cask_versions(&[("first", "1", "2"), ("second", "1", "2")])),
        ),
        (
            "tap/tools/gone",
            "Error: Cask 'gone' is unavailable: '/taps/gone.rb' does not exist.\n",
            brew_failed("", "Error: Cask 'gone' is unavailable\n"),
        ),
    ] {
        let joined = format!("w:brew upgrade --cask -- {gone} first second");
        let looked = format!("brew info --json=v2 --cask -- {gone} first second");
        let stopped = said_by_brew.to_string();
        let script = brew(move |line| match line {
            line if line == joined => brew_failed("", &stopped),
            line if line == looked => look.clone(),
            "w:brew upgrade --cask -- first second" => ok(""),
            "brew info --json=v2 --cask -- first second" => {
                ok(&cask_versions(&[("first", "2", "2"), ("second", "2", "2")]))
            }
            other => panic!("unexpected {other}"),
        });
        let results = cask_ready(&script)
            .execute_joined(
                &[gone, "first", "second"].map(cask_update),
                &Cancellation::default(),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(said(&results[0]).1, said_by_brew);
        assert!(results[1].is_ok(), "{:?}", results[1]);
        assert!(results[2].is_ok(), "{:?}", results[2]);
        let writes = script
            .calls()
            .iter()
            .filter(|c| c.starts_with("w:"))
            .count();
        assert_eq!(writes, 2, "{:?}", script.calls());
    }
}

#[test]
fn a_cask_brew_wont_touch_fails_once_with_brews_words() {
    let pinned = "Error: Not upgrading 1 pinned package:\n  pinned 1\n";
    let script = brew(move |line| match line {
        "w:brew upgrade --cask -- pinned other" | "w:brew upgrade --cask -- pinned" => {
            brew_failed("", pinned)
        }
        "brew info --json=v2 --cask -- pinned other" => {
            ok(&cask_versions(&[("pinned", "1", "2"), ("other", "2", "2")]))
        }
        "brew info --json=v2 --cask -- pinned" => ok(&cask_versions(&[("pinned", "1", "2")])),
        other => panic!("unexpected {other}"),
    });
    let results = cask_ready(&script)
        .execute_joined(
            &["pinned", "other"].map(cask_update),
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(said(&results[0]).1, pinned);
    assert!(results[1].is_ok(), "{:?}", results[1]);
    // Alone already, so there's nothing more to try.
    let writes = script
        .calls()
        .iter()
        .filter(|c| c.starts_with("w:"))
        .count();
    assert_eq!(writes, 2, "{:?}", script.calls());
}

#[test]
fn a_cask_brew_skipped_without_failing_does_not_read_as_updated() {
    // brew skips a disabled cask and still exits 0.
    let left_behind = Err(EngineError::Refused {
        backend: "homebrew-cask".into(),
        refusal: Refusal::Explained("Homebrew didn't update this cask or say why.".into()),
    });
    let script = brew(|line| match line {
        "w:brew upgrade --cask -- disabled other no-version unknown" => ok(""),
        "brew info --json=v2 --cask -- disabled other no-version unknown" => {
            let mut report: serde_json::Value = serde_json::from_str(&cask_versions(&[
                ("disabled", "1", "2"),
                ("other", "2", "2"),
                ("no-version", "1", "2"),
            ]))
            .unwrap();
            report["casks"][2]["version"] = serde_json::Value::Null;
            ok(&report.to_string())
        }
        other => panic!("unexpected {other}"),
    });
    let results = cask_ready(&script)
        .execute_joined(
            &["disabled", "other", "no-version", "unknown"].map(cask_update),
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(results[0], left_behind);
    assert!(results[1].is_ok(), "{:?}", results[1]);
    assert_eq!(results[2], left_behind);
    // brew said it worked and its list doesn't say otherwise.
    assert!(results[3].is_ok(), "{:?}", results[3]);

    // The same when it runs on its own, as automatic updates do.
    let script = brew(|line| match line {
        "w:brew upgrade --cask -- disabled" => ok("Not upgrading disabled, it is disabled\n"),
        "brew info --json=v2 --cask -- disabled" => ok(&cask_versions(&[("disabled", "1", "2")])),
        "w:brew upgrade --cask -- fine" => ok(""),
        "brew info --json=v2 --cask -- fine" => brew_failed("", "broken"),
        other => panic!("unexpected {other}"),
    });
    let mut casks = cask_ready(&script);
    let cancel = Cancellation::default();
    assert_eq!(
        casks.execute(&cask_update("disabled"), &cancel, &mut |_| {}),
        left_behind
    );
    assert!(casks
        .execute(&cask_update("fine"), &cancel, &mut |_| {})
        .is_ok());
}

#[test]
fn a_failed_cask_keeps_none_of_the_next_ones_output() {
    let stderr = "\
Error: strict: Failure while executing; `/usr/bin/false` exited with 1.
sudo: no password was provided
sudo: a password is required
Warning: Reverting upgrade for Cask locked
Error: locked: Failure while executing; `/usr/bin/sudo -A -E -- /usr/bin/true` exited with 1. Here's the output:
sudo: no password was provided
sudo: a password is required
";
    let script = brew(move |line| match line {
        "w:brew upgrade --cask -- strict locked" => brew_failed("", stderr),
        "brew info --json=v2 --cask -- strict locked" => ok(&cask_versions(&[
            ("strict", "1", "2"),
            ("locked", "1", "2"),
        ])),
        other => panic!("unexpected {other}"),
    });
    let results = cask_ready(&script)
        .execute_joined(
            &["strict", "locked"].map(cask_update),
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(
        said(&results[0]).1,
        "Error: strict: Failure while executing; `/usr/bin/false` exited with 1.\n"
    );
    assert!(said(&results[1])
        .1
        .ends_with("sudo: a password is required\n"));
}

#[test]
fn losing_sight_of_one_brew_still_tells_what_it_finished() {
    let lost = Err(EngineError::Execution(ExecutionError::Io("read".into())));
    let script = brew(|line| match line {
        "w:brew upgrade --cask -- first second" => Err(ExecutionError::Io("read".into())),
        "brew info --json=v2 --cask -- first second" => {
            ok(&cask_versions(&[("first", "2", "2"), ("second", "1", "2")]))
        }
        other => panic!("unexpected {other}"),
    });
    let results = cask_ready(&script)
        .execute_joined(
            &["first", "second"].map(cask_update),
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert!(results[0].is_ok(), "{:?}", results[0]);
    assert_eq!(results[1], lost);
}

#[test]
fn casks_are_tried_on_their_own_when_brew_cant_say_how_they_went() {
    for look in [brew_failed("", "broken"), ok("not json")] {
        let script = brew(move |line| match line {
            "w:brew upgrade --cask -- first second" => brew_failed("", "Error: stopped\n"),
            "brew info --json=v2 --cask -- first second" => look.clone(),
            "w:brew upgrade --cask -- first" => ok(""),
            "brew info --json=v2 --cask -- first" => look.clone(),
            "w:brew upgrade --cask -- second" => brew_failed("", "Error: its own\n"),
            other => panic!("unexpected {other}"),
        });
        let results = cask_ready(&script)
            .execute_joined(
                &["first", "second"].map(cask_update),
                &Cancellation::default(),
                &mut |_| {},
            )
            .unwrap();
        assert!(results[0].is_ok(), "{:?}", results[0]);
        assert_eq!(said(&results[1]).1, "Error: its own\n");
    }
}

#[test]
fn a_cancel_while_one_brew_runs_keeps_what_it_finished() {
    let deferred = |result: Reply| match result {
        Err(ExecutionError::Failed(mut result)) => {
            result.cancellation_deferred = true;
            Err(ExecutionError::Failed(result))
        }
        Ok(mut result) => {
            result.cancellation_deferred = true;
            Ok(result)
        }
        other => other,
    };
    // Cancelled while it ran, and everything finished.
    let script = brew(move |line| match line {
        "w:brew upgrade --cask -- first second" => deferred(ok("")),
        "brew info --json=v2 --cask -- first second" => {
            ok(&cask_versions(&[("first", "2", "2"), ("second", "2", "2")]))
        }
        other => panic!("unexpected {other}"),
    });
    let results = cask_ready(&script)
        .execute_joined(
            &["first", "second"].map(cask_update),
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    let kept = OperationOutcome {
        cancellation_deferred: true,
    };
    assert_eq!(results, vec![Ok(kept.clone()); 2]);
    // One finished, one failed: nothing new starts after the cancel, which
    // the real transport refuses.
    let cancel = Cancellation::default();
    let asked = cancel.clone();
    let script = brew(move |line| match line {
        "w:brew upgrade --cask -- first second third" => {
            asked.cancel();
            deferred(brew_failed("", "Error: second: broken\n"))
        }
        "brew info --json=v2 --cask -- first second third" => ok(&cask_versions(&[
            ("first", "2", "2"),
            ("second", "1", "2"),
            ("third", "1", "2"),
        ])),
        "w:brew upgrade --cask -- third" => Err(ExecutionError::Cancelled),
        other => panic!("unexpected {other}"),
    });
    let results = cask_ready(&script)
        .execute_joined(
            &["first", "second", "third"].map(cask_update),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(results[0], Ok(kept));
    assert!(said(&results[1]).1.contains("second: broken"));
    assert!(matches!(results[2], Err(EngineError::Cancelled)));
}

#[test]
fn cask_updates_that_cant_run_together_all_say_why() {
    // brew is gone: nothing to look at afterwards.
    let script = brew(|line| match line {
        "w:brew upgrade --cask -- first second" => {
            Err(ExecutionError::Disabled("Homebrew not found".into()))
        }
        other => panic!("unexpected {other}"),
    });
    let operations = ["first", "second"].map(cask_update);
    let results = cask_ready(&script)
        .execute_joined(&operations, &Cancellation::default(), &mut |_| {})
        .unwrap();
    assert_eq!(
        results,
        vec![
            Err(EngineError::Execution(ExecutionError::Disabled(
                "Homebrew not found".into()
            )));
            2
        ]
    );
    // A name that isn't a cask's never reaches brew.
    let script = brew(|line| panic!("unexpected {line}"));
    let results = cask_ready(&script)
        .execute_joined(
            &[cask_update("first"), cask_update("--not-a-cask")],
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert!(results
        .iter()
        .all(|result| matches!(result, Err(EngineError::InvalidResponse { .. }))));
    assert!(script.calls().is_empty());
    // Nor does anything but an update.
    let results = cask_ready(&script)
        .execute_joined(
            &[
                cask_update("first"),
                Operation::Refresh {
                    backend: "homebrew-cask".into(),
                },
            ],
            &Cancellation::default(),
            &mut |_| {},
        )
        .unwrap();
    assert!(results.iter().all(Result::is_err));
    assert!(script.calls().is_empty());
}
