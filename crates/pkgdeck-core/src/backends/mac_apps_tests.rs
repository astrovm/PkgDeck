use super::removal_fakes::*;
use super::*;
use serde_json::json;
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "pkgdeck-mac-apps-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }
    fn bundle(&self, name: &str, id: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.join("Contents")).unwrap();
        fs::write(
            path.join("Contents/Info.plist"),
            json!({
                "CFBundleIdentifier": id, "CFBundleName": "Fixture App",
                "CFBundleShortVersionString": "1.2.3", "CFBundleVersion": "456"
            })
            .to_string(),
        )
        .unwrap();
        path
    }
    fn backend(&self, ownership: Result<BTreeMap<PathBuf, Vec<String>>, EngineError>) -> MacApps {
        MacApps {
            roots: vec![(self.0.clone(), Scope::System)],
            io: Box::new(FakeIo(ownership)),
            snapshot: None,
            scan_errors: vec![],
            exact_query: false,
            selected: None,
            transport: Box::new(self.mover()),
            uid: rustix::process::getuid().as_raw(),
        }
    }
    fn mover(&self) -> Mover {
        Mover::new(self.0.join("home"))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct FakeIo(Result<BTreeMap<PathBuf, Vec<String>>, EngineError>);
impl AppIo for FakeIo {
    fn plist(&self, path: &Path, _: &Cancellation) -> Result<Value, EngineError> {
        let data = fs::read(path).map_err(ExecutionError::from)?;
        serde_json::from_slice(&data).map_err(|e| invalid(ID, e))
    }
    fn ownership(&self, _: &Cancellation) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
        self.0.clone()
    }
}
fn record(token: &str, source: &str, version: Value) -> Value {
    json!({"token": token, "full_token": token, "installed": version, "artifacts": [{"app": [source]}]})
}
fn owners(root: &Path, casks: Vec<Value>) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
    cask_owners(root, &serde_json::to_vec(&json!({"casks": casks})).unwrap())
}

#[test]
fn exact_package_names_do_not_probe_the_application_inventory() {
    let f = Fixture::new();
    let backend = f.backend(Err(EngineError::Cancelled));
    for name in [
        "curl",
        "obsidian",
        "App.app",
        "/Applications",
        "/Applications/App.app/Contents",
    ] {
        assert!(!backend.may_have(name), "{name}");
    }
    assert!(backend.may_have("/Applications/Utilities/App.app"));
    let mut engine = Engine::default();
    engine.register(backend).unwrap();
    let report = engine.lookup("curl", &Cancellation::default());
    assert!(report.failures.is_empty());
    assert!(report.packages.is_empty());
    assert!(report.successful_sources.is_empty());
}

#[test]
#[cfg(target_os = "macos")]
fn the_app_inventory_reports_apps_under_its_registered_source() {
    let fixture = Fixture::new();
    let bundle = fixture.bundle("Fixture.app", "com.example.fixture");
    let backend = fixture.backend(Ok(BTreeMap::new()));
    let mut engine = Engine::default();
    engine
        .register(backend)
        .expect("register the app inventory");
    let report = engine.installed(&Cancellation::default());
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.successful_sources, ["macos-apps"]);
    assert_eq!(report.packages.len(), 1);
    assert_eq!(report.packages[0].display_name, "Fixture App");
    assert_eq!(
        fs::canonicalize(&report.packages[0].id.name).expect("resolve the reported app"),
        fs::canonicalize(bundle).expect("resolve the fixture app")
    );
}

#[test]
fn disappearing_entries_preserve_siblings_and_report_partial_inventory() {
    struct VanishingApp {
        path: PathBuf,
        during_canonicalize: bool,
    }
    impl AppIo for VanishingApp {
        fn symlink_metadata(&self, path: &Path) -> std::io::Result<fs::Metadata> {
            if path == self.path && !self.during_canonicalize {
                fs::remove_dir_all(path)?;
            }
            fs::symlink_metadata(path)
        }
        fn canonicalize(&self, path: &Path) -> std::io::Result<PathBuf> {
            if path == self.path && self.during_canonicalize {
                fs::remove_dir_all(path)?;
            }
            fs::canonicalize(path)
        }
        fn plist(&self, path: &Path, cancel: &Cancellation) -> Result<Value, EngineError> {
            FakeIo(Ok(BTreeMap::new())).plist(path, cancel)
        }
        fn ownership(
            &self,
            _: &Cancellation,
        ) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
            Ok(BTreeMap::new())
        }
    }
    for during_canonicalize in [false, true] {
        let f = Fixture::new();
        let first = f.bundle("A.app", "md.obsidian");
        let gone = f.bundle("M.app", "md.obsidian");
        let last = f.bundle("Z.app", "md.obsidian");
        let mut backend = f.backend(Ok(BTreeMap::new()));
        backend.io = Box::new(VanishingApp {
            path: gone.clone(),
            during_canonicalize,
        });
        let packages = backend.installed(&Cancellation::default()).unwrap();
        assert_eq!(
            packages
                .iter()
                .map(|p| PathBuf::from(&p.id.name))
                .collect::<Vec<_>>(),
            vec![first, last]
        );
        let errors = backend.query_errors();
        assert_eq!(errors.len(), 1);
        assert!(errors[0].to_string().contains(gone.to_str().unwrap()));
    }
}

// APFS refuses non-UTF-8 names, so only Linux can create this fixture.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_bundle_paths_are_skipped_instead_of_published_lossily() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    let kept = f.bundle("A.app", "md.obsidian");
    let raw = f.0.join(std::ffi::OsStr::from_bytes(b"Bad\xff.app"));
    fs::create_dir_all(raw.join("Contents")).unwrap();
    let mut backend = f.backend(Ok(BTreeMap::new()));
    let packages = backend.installed(&Cancellation::default()).unwrap();
    assert_eq!(
        packages
            .iter()
            .map(|p| PathBuf::from(&p.id.name))
            .collect::<Vec<_>>(),
        vec![kept]
    );
    let errors = backend.query_errors();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains("not valid UTF-8"));
}

#[test]
fn unreadable_nested_folders_preserve_siblings_and_report_the_skipped_path() {
    struct UnreadableFolder(PathBuf);
    impl AppIo for UnreadableFolder {
        fn read_dir(&self, path: &Path) -> std::io::Result<Entries> {
            if path == self.0 {
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            FakeIo(Ok(BTreeMap::new())).read_dir(path)
        }
        fn plist(&self, path: &Path, cancel: &Cancellation) -> Result<Value, EngineError> {
            FakeIo(Ok(BTreeMap::new())).plist(path, cancel)
        }
        fn ownership(
            &self,
            _: &Cancellation,
        ) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
            Ok(BTreeMap::new())
        }
    }
    let f = Fixture::new();
    f.bundle("A.app", "md.obsidian");
    f.bundle("Restricted/Hidden.app", "md.obsidian");
    f.bundle("Z.app", "md.obsidian");
    let skipped = f.0.join("Restricted");
    let mut backend = f.backend(Ok(BTreeMap::new()));
    backend.io = Box::new(UnreadableFolder(skipped.clone()));
    let cancel = Cancellation::default();
    let packages = backend.installed(&cancel).unwrap();
    assert_eq!(packages.len(), 2);
    assert!(packages.iter().all(|p| !p.id.name.contains("Restricted")));
    let errors = backend.query_errors();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].to_string().contains(skipped.to_str().unwrap()));
    assert!(errors[0].to_string().contains("skipped folder"));
    // Filtering a cached snapshot must not erase its incompleteness.
    assert!(backend.search("no matches", &cancel).unwrap().is_empty());
    assert_eq!(backend.query_errors(), errors);
    let path = packages[0].id.name.as_str();
    assert_eq!(
        backend.lookup(path, &cancel).unwrap(),
        vec![packages[0].clone()]
    );
    assert!(backend.query_errors().is_empty());
    backend.installed(&cancel).unwrap();
    assert_eq!(
        backend.query_errors(),
        errors,
        "an exact lookup must not erase cached scan errors"
    );
    let mut fresh = f.backend(Ok(BTreeMap::new()));
    fresh.io = Box::new(UnreadableFolder(skipped));
    assert_eq!(
        fresh.lookup(path, &cancel).unwrap(),
        vec![packages[0].clone()]
    );
    assert!(
        fresh.snapshot.is_none(),
        "exact lookup must not scan siblings"
    );
    assert!(fresh.query_errors().is_empty());
    assert_eq!(
        fresh.details(&packages[0].id, &cancel).unwrap().package,
        packages[0]
    );

    // An unreadable root still fails, rather than becoming empty success.
    let mut backend = f.backend(Ok(BTreeMap::new()));
    backend.io = Box::new(UnreadableFolder(f.0.clone()));
    assert!(backend.installed(&cancel).is_err());
    assert!(backend.snapshot.is_none());
}

#[test]
fn cancellation_anywhere_in_a_scan_stops_it_and_bad_entries_are_reported() {
    #[derive(Clone, Copy, PartialEq)]
    enum Step {
        Listing,
        Entry,
        Folder,
        Metadata,
    }
    struct Interrupting {
        cancel: Cancellation,
        at: Option<Step>,
        bad_entry: bool,
    }
    impl AppIo for Interrupting {
        fn read_dir(&self, path: &Path) -> std::io::Result<Entries> {
            if self.at == Some(Step::Listing) {
                self.cancel.cancel();
            }
            let mut entries: Vec<_> = FakeIo(Ok(BTreeMap::new())).read_dir(path)?.collect();
            if self.bad_entry {
                entries.push(Err(std::io::Error::other("disk read failed")));
            }
            Ok(Box::new(entries.into_iter()))
        }
        fn symlink_metadata(&self, path: &Path) -> std::io::Result<fs::Metadata> {
            if self.at == Some(Step::Entry)
                || (self.at == Some(Step::Folder) && path.ends_with("Utilities"))
            {
                self.cancel.cancel();
            }
            fs::symlink_metadata(path)
        }
        fn plist(&self, path: &Path, cancel: &Cancellation) -> Result<Value, EngineError> {
            if self.at == Some(Step::Metadata) {
                return Err(EngineError::Cancelled);
            }
            FakeIo(Ok(BTreeMap::new())).plist(path, cancel)
        }
        fn ownership(
            &self,
            _: &Cancellation,
        ) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
            Ok(BTreeMap::new())
        }
    }
    let f = Fixture::new();
    // A plain file sorts first, so the next entry notices a cancellation.
    fs::write(f.0.join("0-readme.txt"), "").unwrap();
    f.bundle("Utilities/Tool.app", "md.obsidian");
    f.bundle("Z.app", "md.obsidian");
    for step in [Step::Listing, Step::Entry, Step::Folder, Step::Metadata] {
        let cancel = Cancellation::default();
        let mut backend = f.backend(Ok(BTreeMap::new()));
        backend.io = Box::new(Interrupting {
            cancel: cancel.clone(),
            at: Some(step),
            bad_entry: false,
        });
        assert!(matches!(
            backend.installed(&cancel),
            Err(EngineError::Cancelled)
        ));
        assert!(backend.snapshot.is_none());
    }
    let cancel = Cancellation::default();
    let mut backend = f.backend(Ok(BTreeMap::new()));
    backend.io = Box::new(Interrupting {
        cancel: cancel.clone(),
        at: None,
        bad_entry: true,
    });
    assert_eq!(backend.installed(&cancel).unwrap().len(), 2);
    let errors = backend.query_errors();
    // Once for the root and once for the nested folder.
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().all(|error| {
        let text = error.to_string();
        text.contains("skipped entry in") && text.contains("disk read failed")
    }));
}

#[test]
fn exact_lookups_stay_inside_the_roots_and_report_shared_ownership() {
    let f = Fixture::new();
    let app = f.bundle("Shared.app", "com.example.shared");
    let name = app.to_str().unwrap();
    let cancel = Cancellation::default();
    let mut backend = f.backend(Ok(BTreeMap::from([(
        fs::canonicalize(&app).unwrap(),
        vec!["first".into(), "second".into()],
    )])));
    let found = backend.lookup(name, &cancel).unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0]
        .summary
        .starts_with("Homebrew ownership is ambiguous (first, second)"));
    assert_eq!(found[0].adopt_with, None);
    assert!(backend
        .lookup("/elsewhere/App.app", &cancel)
        .unwrap()
        .is_empty());
    let missing = f.0.join("Missing.app");
    assert!(backend
        .lookup(missing.to_str().unwrap(), &cancel)
        .unwrap()
        .is_empty());
    // A cancelled Homebrew check is never downgraded to "not found".
    let mut cancelled = f.backend(Err(EngineError::Cancelled));
    assert!(matches!(
        cancelled.lookup(name, &cancel),
        Err(EngineError::Cancelled)
    ));
    cancel.cancel();
    assert!(matches!(
        backend.lookup(name, &cancel),
        Err(EngineError::Cancelled)
    ));
}

#[test]
fn fresh_details_read_only_the_selected_bundle_and_validate_discovery_boundaries() {
    use std::sync::Arc;
    struct CountedIo {
        reads: Arc<AtomicU64>,
        owners: Arc<AtomicU64>,
    }
    impl AppIo for CountedIo {
        fn plist(&self, path: &Path, cancel: &Cancellation) -> Result<Value, EngineError> {
            self.reads.fetch_add(1, Ordering::Relaxed);
            FakeIo(Ok(BTreeMap::new())).plist(path, cancel)
        }
        fn ownership(
            &self,
            _: &Cancellation,
        ) -> Result<BTreeMap<PathBuf, Vec<String>>, EngineError> {
            self.owners.fetch_add(1, Ordering::Relaxed);
            Ok(BTreeMap::new())
        }
    }
    let f = Fixture::new();
    let target = f.bundle("Applications/Utilities/Editor.app", "com.microsoft.VSCode");
    // A full rescan would read these unrelated bundles, too.
    for n in 0..20 {
        f.bundle(&format!("Applications/Other{n}.app"), "md.obsidian");
    }
    let cancel = Cancellation::default();
    let mut inventory = f.backend(Ok(BTreeMap::new()));
    inventory.roots = vec![(f.0.join("Applications"), Scope::System)];
    let package = inventory
        .installed(&cancel)
        .unwrap()
        .into_iter()
        .find(|p| p.id.name == target.to_string_lossy())
        .unwrap();
    let reads = Arc::new(AtomicU64::new(0));
    let owners = Arc::new(AtomicU64::new(0));
    let mut fresh = f.backend(Ok(BTreeMap::new()));
    fresh.roots = inventory.roots.clone();
    fresh.io = Box::new(CountedIo {
        reads: reads.clone(),
        owners: owners.clone(),
    });
    assert_eq!(
        fresh.details(&package.id, &cancel).unwrap(),
        inventory.details(&package.id, &cancel).unwrap()
    );
    assert_eq!(reads.load(Ordering::Relaxed), 1);
    assert_eq!(owners.load(Ordering::Relaxed), 1);
    assert!(fresh.snapshot.is_none());

    let mut variants = Vec::new();
    let mut id = package.id.clone();
    id.backend = "homebrew-cask".into();
    variants.push(id);
    let mut id = package.id.clone();
    id.scope = Scope::User { uid: 999 };
    variants.push(id);
    let mut id = package.id.clone();
    id.architecture = "arm64".into();
    variants.push(id);
    let mut id = package.id.clone();
    id.reference = None;
    variants.push(id);
    let mut id = package.id.clone();
    id.remote = Some("remote".into());
    variants.push(id);
    let hidden = f.bundle("Applications/.hidden/App.app", "md.obsidian");
    let nested = f.bundle("Applications/Parent.app/Contents/Helper.app", "md.obsidian");
    let deep = f.bundle("Applications/a/b/c/d/e/App.app", "md.obsidian");
    let wrong_extension = f.bundle("Applications/Not an app.txt", "md.obsidian");
    let outside = f.bundle("Outside/App.app", "md.obsidian");
    symlink(f.0.join("Outside"), f.0.join("Applications/Linked")).unwrap();
    for path in [
        hidden,
        nested,
        deep,
        wrong_extension,
        outside,
        f.0.join("Applications/Linked/App.app"),
        f.0.join("Applications/../Outside/App.app"),
        f.0.join("Applications/Missing.app"),
    ] {
        let mut id = package.id.clone();
        id.name = path.to_string_lossy().into();
        id.reference = Some(id.name.clone());
        variants.push(id);
    }
    for id in variants {
        assert!(
            matches!(fresh.details(&id, &cancel), Err(EngineError::NotFound)),
            "{id:?}"
        );
    }
    assert_eq!(
        reads.load(Ordering::Relaxed),
        1,
        "invalid identities must not read metadata"
    );
    assert_eq!(
        owners.load(Ordering::Relaxed),
        1,
        "invalid identities must not query Homebrew"
    );
    cancel.cancel();
    assert!(matches!(
        fresh.details(&package.id, &cancel),
        Err(EngineError::Cancelled)
    ));
    assert!(matches!(
        inventory.details(&package.id, &cancel),
        Err(EngineError::Cancelled)
    ));
}

#[test]
fn inventory_preserves_copies_scopes_and_candidate_evidence_without_writes() {
    let f = Fixture::new();
    let system = f.bundle("system/Visual Studio Code.app", "com.microsoft.VSCode");
    let user = f.bundle("user/Renamed Editor.app", "com.microsoft.VSCode");
    f.bundle(
        "system/Visual Studio Code.app/Contents/Helper.app",
        "com.microsoft.helper",
    );
    symlink(&system, f.0.join("system/Alias.app")).unwrap();
    let mut backend = f.backend(Ok(BTreeMap::from([(
        fs::canonicalize(&system).unwrap(),
        vec!["visual-studio-code".into()],
    )])));
    backend.roots = vec![
        (f.0.join("system"), Scope::System),
        (f.0.join("user"), Scope::User { uid: 123 }),
    ];
    let cancel = Cancellation::default();
    let packages = backend.installed(&cancel).unwrap();
    assert_eq!(
        packages.len(),
        2,
        "aliases and nested helper apps are not extra installations"
    );
    let external = packages
        .iter()
        .find(|p| p.id.reference.as_deref() == user.to_str())
        .unwrap();
    assert_eq!(external.id.scope, Scope::User { uid: 123 });
    assert_eq!(external.installed_version.as_deref(), Some("1.2.3"));
    assert_eq!(external.update, UpdateAvailability::Unknown);
    assert!(external.candidate_version.is_none());
    assert!(external
        .summary
        .contains("Homebrew ownership unknown: no cask app link points here"));
    assert!(external
        .summary
        .contains("Available through Homebrew: visual-studio-code (candidate)"));
    let details = backend.details(&external.id, &cancel).unwrap();
    assert!(details.description.contains("com.microsoft.VSCode"));
    assert!(details.description.contains("have not been verified"));
    assert!(details.description.contains("Bundle build: 456"));
    let managed = packages
        .iter()
        .find(|p| {
            p.summary
                .contains("Managed by Homebrew (visual-studio-code)")
        })
        .unwrap();
    assert!(!managed.summary.contains("Available through Homebrew"));
    // Homebrew already owns that copy: nothing to hand over.
    assert_eq!(managed.adopt_with, None);
    assert_eq!(external.adopt_with.as_deref(), Some("visual-studio-code"));
    assert_eq!(
        serde_json::to_value(external).unwrap()["adopt_with"],
        "visual-studio-code"
    );
    assert!(serde_json::to_value(managed)
        .unwrap()
        .get("adopt_with")
        .is_none());
    assert_eq!(backend.search("renamed editor", &cancel).unwrap().len(), 1);
    let mut wrong = external.id.clone();
    wrong.scope = Scope::System;
    assert!(matches!(
        backend.details(&wrong, &cancel),
        Err(EngineError::NotFound)
    ));
    for operation in [
        Operation::Install(external.id.clone()),
        Operation::Upgrade(external.id.clone()),
    ] {
        assert!(matches!(
            backend.execute(&operation, &cancel, &mut |_| panic!(
                "this source never installs or updates"
            )),
            Err(EngineError::Unsupported { .. })
        ));
    }
    assert!(user.exists() && system.exists());
}

#[test]
fn catalog_uses_identifiers_never_names_and_excludes_app_store_receipts() {
    let f = Fixture::new();
    f.bundle("Obsidian.app", "unrelated.publisher");
    f.bundle("Firefox Beta.app", "org.mozilla.firefoxbeta");
    f.bundle("Known Firefox.app", "org.mozilla.firefox");
    f.bundle("Renamed.app", "md.obsidian");
    let store = f.bundle("Store.app", "md.obsidian");
    fs::create_dir_all(store.join("Contents/_MASReceipt")).unwrap();
    fs::write(store.join("Contents/_MASReceipt/receipt"), "receipt").unwrap();
    let mut backend = f.backend(Ok(BTreeMap::new()));
    let cancel = Cancellation::default();
    let packages = backend.installed(&cancel).unwrap();
    for package in packages {
        let details = backend.details(&package.id, &cancel).unwrap();
        if package.id.name.ends_with("Known Firefox.app") {
            assert!(details.homepage.unwrap().ends_with("/firefox"));
            assert_eq!(package.adopt_with.as_deref(), Some("firefox"));
        } else if package.id.name.ends_with("Renamed.app") {
            assert!(details.homepage.unwrap().ends_with("/obsidian"));
            assert_eq!(package.adopt_with.as_deref(), Some("obsidian"));
        } else {
            // Unknown publishers, other editions and App Store copies
            // are never offered to Homebrew.
            assert_eq!(package.adopt_with, None);
            assert!(details.homepage.is_none());
            assert!(!details.description.contains("Available through Homebrew"));
        }
        if package.id.name.ends_with("Store.app") {
            assert!(details.description.contains("App Store receipt present"));
        }
    }
}

#[test]
fn unreadable_metadata_and_failed_brew_checks_keep_apps_visible_as_unknown() {
    let f = Fixture::new();
    let broken = f.bundle("Broken.app", "md.obsidian");
    fs::write(broken.join("Contents/Info.plist"), "bad plist").unwrap();
    f.bundle("Healthy.app", "md.obsidian");
    let mut backend = f.backend(Err(invalid(ID, "brew unavailable")));
    let cancel = Cancellation::default();
    let apps = backend.installed(&cancel).unwrap();
    assert_eq!(apps.len(), 2);
    assert!(apps
        .iter()
        .all(|p| p.summary.contains("could not be checked") && p.adopt_with.is_none()));
    let broken = apps.iter().find(|p| p.display_name == "Broken").unwrap();
    assert_eq!(broken.installed_version.as_deref(), Some("unknown"));
    let details = backend.details(&broken.id, &cancel).unwrap();
    assert!(details.description.contains("metadata unavailable"));
    assert!(details.description.contains("brew unavailable"));
    assert!(details.homepage.is_none());
}

#[test]
fn ownership_requires_installed_record_and_exact_artifact_symlink_target() {
    let f = Fixture::new();
    let app = f.bundle("Applications/Editor.app", "com.microsoft.VSCode");
    let other = f.bundle("Other/Editor.app", "com.microsoft.VSCode");
    let root = f.0.join("Caskroom");
    let stage = root.join("editor/1.0");
    fs::create_dir_all(&stage).unwrap();
    symlink(&app, stage.join("Editor.app")).unwrap();
    let records = owners(&root, vec![record("editor", "Editor.app", json!("1.0"))]).unwrap();
    assert_eq!(records[&fs::canonicalize(&app).unwrap()], vec!["editor"]);
    assert!(!records.contains_key(&fs::canonicalize(other).unwrap()));
    assert!(owners(&root, vec![]).unwrap().is_empty());
    assert!(
        owners(&root, vec![record("editor", "Editor.app", Value::Null)])
            .unwrap()
            .is_empty()
    );
    assert!(
        owners(&root, vec![record("editor", "Editor.app", json!("2.0"))])
            .unwrap()
            .is_empty()
    );
    fs::remove_file(stage.join("Editor.app")).unwrap();
    fs::create_dir(stage.join("Editor.app")).unwrap();
    assert!(
        owners(&root, vec![record("editor", "Editor.app", json!("1.0"))])
            .unwrap()
            .is_empty()
    );
    // A link to an app that is gone owns nothing.
    fs::remove_dir(stage.join("Editor.app")).unwrap();
    symlink(f.0.join("Gone.app"), stage.join("Editor.app")).unwrap();
    assert!(
        owners(&root, vec![record("editor", "Editor.app", json!("1.0"))])
            .unwrap()
            .is_empty()
    );
}

#[test]
fn renamed_casks_own_app_links_left_under_their_old_token() {
    let f = Fixture::new();
    let app = f.bundle("Applications/Viewer.app", "com.example.viewer");
    let copied = f.bundle("Other/Copied.app", "com.example.copied");
    let root = f.0.join("Caskroom");
    let old = root.join("old-viewer/7.1");
    fs::create_dir_all(&old).unwrap();
    symlink(&app, old.join("Viewer.app")).unwrap();
    // Only Homebrew's links count, not a bundle copied into the folder.
    fs::create_dir(old.join("Copied.app")).unwrap();
    let renamed = |old_tokens: Value| {
        json!({"token": "new-viewer", "full_token": "new-viewer", "installed": "7.1",
            "old_tokens": old_tokens, "artifacts": [{"pkg": ["Viewer.pkg"]}]})
    };
    let records = owners(&root, vec![renamed(json!(["old-viewer"]))]).unwrap();
    assert_eq!(
        records[&fs::canonicalize(&app).unwrap()],
        vec!["new-viewer"]
    );
    assert!(!records.contains_key(&fs::canonicalize(copied).unwrap()));
    assert!(owners(&root, vec![renamed(json!([]))]).unwrap().is_empty());
    // An old token with nothing left under it owns nothing.
    assert!(owners(&root, vec![renamed(json!(["never-installed"]))])
        .unwrap()
        .is_empty());
    assert!(owners(&root, vec![renamed(json!(["../old-viewer"]))])
        .unwrap()
        .is_empty());
    for token in ["old viewer", "owner/tap/old-viewer"] {
        let folder = root.join(token).join("7.1");
        fs::create_dir_all(&folder).expect("create a non-cask fixture folder");
        symlink(&app, folder.join("Viewer.app")).expect("link the fixture bundle");
        assert!(owners(&root, vec![renamed(json!([token]))])
            .expect("read valid cask records")
            .is_empty());
    }
}

#[test]
fn installer_package_casks_name_their_receipts() {
    let longest = "r".repeat(255);
    let casks = json!({"casks": [
        {"full_token": "drive", "installed": "130.0", "artifacts": [
            {"pkg": ["Drive.pkg"]},
            {"uninstall": [{"pkgutil": [
                "com.example.drive", "com.example.drive\\..*", longest, "", "r".repeat(256),
                "com.example.ignored\nextra"
            ], "delete": null}]}]},
        {"full_token": "vpn", "installed": "1.0", "artifacts": [
            {"uninstall": [{"pkgutil": "com.example.vpn"}, {"pkgutil": 5}]}]},
        {"full_token": "gone", "installed": null, "artifacts": [
            {"uninstall": [{"pkgutil": "com.example.gone"}]}]},
        {"full_token": "plain", "installed": "2.0", "artifacts": [{"app": ["Plain.app"]}]}
    ]});
    assert_eq!(
        receipt_patterns(&serde_json::to_vec(&casks).unwrap()).unwrap(),
        vec![
            (
                "drive".to_owned(),
                vec![
                    "com.example.drive".to_owned(),
                    "com.example.drive\\..*".to_owned(),
                    longest,
                ]
            ),
            ("vpn".to_owned(), vec!["com.example.vpn".to_owned()]),
        ]
    );
    assert!(receipt_id("com.google.drivefs.arm64"));
    assert!(!receipt_id("com.example; rm"));
    assert!(!receipt_id(""));
}

#[test]
fn receipts_locate_top_level_bundles_only() {
    // A package that installs into the bundle itself.
    assert_eq!(
        receipt_bundles(
            "package-id: com.example.vpn\nvolume: /\nlocation: Applications/VPN.app\n",
            "Contents\nContents/Frameworks/Sparkle.framework/Updater.app\n"
        ),
        vec![PathBuf::from("/Applications/VPN.app")]
    );
    // A package that installs several apps and their contents.
    assert_eq!(
        receipt_bundles(
            "volume: /\nlocation: Applications\n",
            "Docs.app\nDocs.app/Contents\nDocs.app/Contents/Helper.app\nSheets.app\nREADME\n"
        ),
        vec![
            PathBuf::from("/Applications/Docs.app"),
            PathBuf::from("/Applications/Sheets.app")
        ]
    );
    // A package installed at the volume root lists paths from there.
    assert_eq!(
        receipt_bundles(
            "volume: /\nlocation: /\n",
            "Applications\nApplications/Tool.app\nApplications/Tool.app/Contents\n"
        ),
        vec![PathBuf::from("/Applications/Tool.app")]
    );
    assert!(receipt_bundles("volume: /\nlocation: ../Applications\n", "Docs.app\n").is_empty());
    assert!(receipt_bundles("volume: relative\nlocation: Applications\n", "Docs.app\n").is_empty());
    assert!(receipt_bundles("location: Applications\n", "Docs.app\n").is_empty());
    assert!(receipt_bundles("volume: /\nlocation: Applications\n", "../Escape.app\n").is_empty());
}

#[test]
fn ownership_rejects_malformed_and_escaping_records() {
    let f = Fixture::new();
    assert!(cask_owners(&f.0, br#"{}"#).is_err());
    let mut wrong_full_token = record("editor", "Editor.app", json!("1"));
    wrong_full_token["full_token"] = "".into();
    for entry in [
        record("../editor", "Editor.app", json!("1")),
        record("owner/tap/editor", "Editor.app", json!("1")),
        wrong_full_token,
        record("editor", "../Editor.app", json!("1")),
        record("editor", "/Applications/Editor.app", json!("1")),
        record("editor", "Editor.app", json!("../../outside")),
        record("editor", "Editor.app", json!("..")),
        record("editor", "Editor.app", json!("beta/14")),
    ] {
        assert!(owners(&f.0, vec![entry]).is_err());
    }
}

#[test]
fn the_inventory_uses_a_safe_readable_name_when_the_display_name_is_invalid() {
    let fixture = Fixture::new();
    let bundle = fixture.bundle("Named.app", "com.example.named");
    let cancel = Cancellation::default();
    for (display, accepted) in [
        ("   ".to_owned(), false),
        ("Line\nName".to_owned(), false),
        ("x".repeat(513), false),
        ("x".repeat(512), true),
    ] {
        fs::write(
            bundle.join("Contents/Info.plist"),
            json!({
                "CFBundleIdentifier": "com.example.named",
                "CFBundleDisplayName": display,
                "CFBundleName": "Fallback name"
            })
            .to_string(),
        )
        .expect("write the fixture metadata");
        let mut backend = fixture.backend(Ok(BTreeMap::new()));
        let packages = backend.installed(&cancel).expect("list the fixture");
        let expected = if accepted {
            display.as_str()
        } else {
            "Fallback name"
        };
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].display_name, expected);
    }
}

#[test]
fn cancellation_is_not_downgraded_to_unknown_or_served_from_cache() {
    let f = Fixture::new();
    f.bundle("App.app", "md.obsidian");
    let mut backend = f.backend(Err(EngineError::Cancelled));
    assert!(matches!(
        backend.installed(&Cancellation::default()),
        Err(EngineError::Cancelled)
    ));
    let mut backend = f.backend(Ok(BTreeMap::new()));
    let cancel = Cancellation::default();
    backend.installed(&cancel).unwrap();
    cancel.cancel();
    assert!(matches!(
        backend.installed(&cancel),
        Err(EngineError::Cancelled)
    ));
    assert!(matches!(
        backend.detect(&cancel),
        Err(EngineError::Cancelled)
    ));
    assert_eq!(
        backend.capabilities(),
        [
            Capability::Search,
            Capability::Installed,
            Capability::Details,
            Capability::Remove
        ]
    );
}

#[test]
fn nested_folders_are_scanned_but_directory_symlinks_are_not_followed() {
    let f = Fixture::new();
    f.bundle("Utilities/App.app", "md.obsidian");
    f.bundle("a/b/c/d/At limit.app", "com.example.limit");
    f.bundle("a/b/c/d/e/Too deep.app", "com.example.deep");
    symlink(&f.0, f.0.join("loop")).unwrap();
    let mut backend = f.backend(Ok(BTreeMap::new()));
    backend.roots.push((f.0.join("missing"), Scope::System));
    let packages = backend
        .installed(&Cancellation::default())
        .expect("read apps in the fixture");
    assert_eq!(packages.len(), 2);
    assert!(packages
        .iter()
        .any(|p| p.id.name.ends_with("/At limit.app")));
    assert!(!packages
        .iter()
        .any(|p| p.id.name.ends_with("/Too deep.app")));
}

#[test]
fn inventory_rejects_excessive_directory_entries_instead_of_truncating() {
    let f = Fixture::new();
    for n in 0..=MAX_ENTRIES {
        fs::write(f.0.join(n.to_string()), "").unwrap();
    }
    let mut backend = f.backend(Ok(BTreeMap::new()));
    assert!(matches!(
        backend.installed(&Cancellation::default()),
        Err(EngineError::InvalidResponse { .. })
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn native_plutil_reads_xml_and_binary_bundles_without_launching_them() {
    let f = Fixture::new();
    let app = f.bundle("Native.app", "md.obsidian");
    let path = app.join("Contents/Info.plist");
    fs::write(&path, r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>md.obsidian</string></dict></plist>"#).unwrap();
    let native = NativeApps(Host::current());
    let cancel = Cancellation::default();
    assert_eq!(
        native.plist(&path, &cancel).unwrap()["CFBundleIdentifier"],
        "md.obsidian"
    );
    let mut cold = f.backend(Ok(BTreeMap::new()));
    cold.io = Box::new(NativeApps(Scripted::new(&f.0.join("Caskroom"), json!([]))));
    let id = PackageId {
        backend: ID.into(),
        name: app.to_string_lossy().into(),
        architecture: "unknown".into(),
        scope: Scope::System,
        remote: None,
        reference: Some(app.to_string_lossy().into()),
    };
    let details = cold.details(&id, &cancel).unwrap();
    assert!(cold.snapshot.is_none());
    assert!(details
        .description
        .contains("Bundle identifier: md.obsidian"));
    assert_eq!(cold.installed(&cancel).unwrap(), vec![details.package]);
    let result = native
        .0
        .read(
            Path::new("/usr/bin/plutil"),
            &[
                "-convert".into(),
                "binary1".into(),
                "--".into(),
                path.clone().into(),
            ],
            Limits::default(),
            &cancel,
        )
        .unwrap();
    assert_eq!(result.code, Some(0));
    assert_eq!(
        native.plist(&path, &cancel).unwrap()["CFBundleIdentifier"],
        "md.obsidian"
    );
}

/// Answers Homebrew and pkgutil from fixtures. plutil runs for real on
/// the fixture's own files, or `printed` answers it too.
struct Scripted {
    host: Host,
    /// plutil prints the file as it is: the fixture is already the JSON
    /// that plutil would make of it. This works where there is no plutil.
    printed: bool,
    caskroom: Vec<u8>,
    casks: Value,
    /// `pkgutil` arguments joined by spaces → its output.
    pkgutil: BTreeMap<String, String>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl Scripted {
    fn new(caskroom: &Path, casks: Value) -> Self {
        Self {
            host: Host::current(),
            printed: false,
            caskroom: format!("{}\n", caskroom.display()).into_bytes(),
            casks,
            pkgutil: BTreeMap::new(),
            calls: Default::default(),
        }
    }
}
fn completion(code: i32, stdout: impl Into<Vec<u8>>) -> Completion {
    Completion {
        code: Some(code),
        signal: None,
        stdout: stdout.into(),
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    }
}
fn incomplete(stdout: impl Into<Vec<u8>>) -> Completion {
    Completion {
        truncated: true,
        ..completion(0, stdout)
    }
}
/// What a command that printed `out` gives back under `limits`.
fn cut(out: &[u8], limits: Limits) -> Completion {
    let kept = out.len().min(limits.output_bytes);
    let mut result = completion(0, &out[..kept]);
    result.truncated = kept < out.len();
    result
}
impl Commands for Scripted {
    fn read(
        &self,
        executable: &Path,
        args: &[OsString],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let line = args
            .iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ");
        if executable == Path::new("/usr/bin/plutil") {
            if !self.printed {
                return self.host.read(executable, args, limits, cancel);
            }
            self.calls.lock().unwrap().push(format!(
                "plutil {line} ({} s, {} bytes)",
                limits.timeout.as_secs(),
                limits.output_bytes
            ));
            let file = args.last().expect("plutil is given a file");
            return Ok(cut(&fs::read(file)?, limits));
        }
        assert_eq!(executable, Path::new("/usr/sbin/pkgutil"));
        self.calls.lock().unwrap().push(format!("pkgutil {line}"));
        match line.as_str() {
            "--pkg-info com.example.broken" => Err(ExecutionError::TimedOut),
            "--pkgs=com.example.failed-list" => Ok(completion(1, "com.example.receipt\n")),
            "--pkgs=com.example.cut-off-list" => Ok(incomplete("com.example.receipt\n")),
            "--pkg-info com.example.cut-off-info" => {
                Ok(incomplete("volume: /\nlocation: Applications\n"))
            }
            "--pkg-info com.example.failed-info" => {
                Ok(completion(1, "volume: /\nlocation: Applications\n"))
            }
            "--files com.example.failed-files" => Ok(completion(1, "Fixture.app\n")),
            "--files com.example.truncated" => Ok(incomplete("VPN.app\n")),
            _ => Ok(self
                .pkgutil
                .get(&line)
                .map_or_else(|| completion(1, ""), |out| cut(out.as_bytes(), limits))),
        }
    }
    fn brew(&self, args: &[OsString], _: &Cancellation) -> Result<Completion, ExecutionError> {
        let args: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
        self.calls
            .lock()
            .unwrap()
            .push(format!("brew {}", args.join(" ")));
        if args[0] == "--caskroom" {
            return Ok(completion(0, self.caskroom.clone()));
        }
        assert_eq!(args, ["info", "--json=v2", "--cask", "--installed"]);
        // `null` stands for a failed listing, a string for a cut-off one.
        if self.casks.is_null() {
            return Err(ExecutionError::TimedOut);
        }
        let mut result = completion(0, json!({"casks": self.casks}).to_string());
        result.truncated = self.casks.is_string();
        Ok(result)
    }
}

/// Homebrew's records come from `brew --caskroom` and the installed
/// listing; a cask that ran an installer package is matched through
/// the pkgutil receipts its uninstall step names.
#[test]
fn native_ownership_reads_caskroom_links_and_installer_receipts() {
    let f = Fixture::new();
    let linked = f.bundle("Applications/Editor.app", "com.microsoft.VSCode");
    let vpn = f.bundle("Applications/VPN.app", "com.example.vpn");
    let docs = f.bundle("Applications/Docs.app", "com.example.docs");
    let root = f.0.join("Caskroom");
    fs::create_dir_all(root.join("editor/1.0")).unwrap();
    symlink(&linked, root.join("editor/1.0/Editor.app")).unwrap();
    let volume = f.0.to_string_lossy().into_owned();
    let mut commands = Scripted::new(
        &root,
        json!([
            {"token": "editor", "full_token": "editor", "installed": "1.0",
             "artifacts": [{"app": ["Editor.app"]},
                           {"uninstall": [{"pkgutil": "com.example.editor"}]}]},
            {"token": "vpn", "full_token": "vpn", "installed": "2.0", "artifacts": [
                {"uninstall": [{"pkgutil": ["com.example.vpn", "com.example.vpn.*"]}]}]},
            {"token": "suite", "full_token": "suite", "installed": "3.0", "artifacts": [
                {"uninstall": [{"pkgutil": ["com.example.suite", "com.example.missing"]}]}]},
        ]),
    );
    // Receipts can list many files. The ownership check must still see
    // the bundle at the end rather than use an incomplete listing.
    let mut suite_files = "usr/local/share/suite/content.txt\n".repeat(65_536);
    suite_files.push_str("Docs.app\nDocs.app/Contents\nGone.app\n");
    commands.pkgutil = BTreeMap::from([
        (
            "--pkgs=com.example.editor".into(),
            "com.example.editor\n".into(),
        ),
        (
            "--pkg-info com.example.editor".into(),
            format!("volume: {volume}\nlocation: Applications/Editor.app\n"),
        ),
        ("--files com.example.editor".into(), "Contents\n".into()),
        // Both patterns find the same receipt; bad IDs are dropped.
        (
            "--pkgs=com.example.vpn".into(),
            "com.example.vpn\nnot valid; id\n".into(),
        ),
        (
            "--pkgs=com.example.vpn.*".into(),
            "com.example.vpn\ncom.example.broken\ncom.example.truncated\n".into(),
        ),
        (
            "--pkg-info com.example.vpn".into(),
            format!("volume: {volume}\nlocation: Applications/VPN.app\n"),
        ),
        ("--files com.example.vpn".into(), "Contents\n".into()),
        (
            "--pkg-info com.example.truncated".into(),
            format!("volume: {volume}\nlocation: Applications\n"),
        ),
        (
            "--pkgs=com.example.suite".into(),
            "com.example.suite\ncom.example.failed\n".into(),
        ),
        (
            "--pkg-info com.example.suite".into(),
            format!("volume: {volume}\nlocation: Applications\n"),
        ),
        // A listed bundle that is no longer there is skipped.
        ("--files com.example.suite".into(), suite_files),
        (
            "--pkg-info com.example.failed".into(),
            format!("volume: {volume}\nlocation: Applications\n"),
        ),
    ]);
    let calls = commands.calls.clone();
    let native = NativeApps(commands);
    let cancel = Cancellation::default();
    let owners = native.ownership(&cancel).unwrap();
    let canonical = |path: &Path| fs::canonicalize(path).unwrap();
    assert_eq!(
        owners,
        BTreeMap::from([
            (canonical(&linked), vec!["editor".to_owned()]),
            (canonical(&vpn), vec!["vpn".to_owned()]),
            (canonical(&docs), vec!["suite".to_owned()]),
        ])
    );
    let calls = calls.lock().unwrap().clone();
    assert_eq!(
        calls[..2],
        ["brew --caskroom", "brew info --json=v2 --cask --installed"]
    );
    // Each receipt is read once, however many patterns found it.
    assert_eq!(
        calls
            .iter()
            .filter(|call| *call == "pkgutil --pkg-info com.example.vpn")
            .count(),
        1
    );
    assert!(!calls.iter().any(|call| call.contains("not valid")));
    // A failed pattern lookup is no match, not an error.
    assert!(calls.contains(&"pkgutil --pkgs=com.example.missing".to_owned()));
    cancel.cancel();
    assert!(matches!(
        native.ownership(&cancel),
        Err(EngineError::Cancelled)
    ));
}

#[test]
fn partial_receipt_lists_do_not_claim_app_ownership() {
    let fixture = Fixture::new();
    let mut commands = Scripted::new(&fixture.0, json!([]));
    commands.pkgutil.insert(
        "--pkgs=com.example.complete-list".into(),
        "com.example.receipt\n".into(),
    );
    commands.pkgutil.insert(
        "--pkg-info com.example.truncated".into(),
        "volume: /\nlocation: Applications\n".into(),
    );
    commands.pkgutil.insert(
        "--files com.example.cut-off-info".into(),
        "Fixture.app\n".into(),
    );
    commands.pkgutil.insert(
        "--files com.example.failed-info".into(),
        "Fixture.app\n".into(),
    );
    commands.pkgutil.insert(
        "--pkg-info com.example.failed-files".into(),
        "volume: /\nlocation: Applications\n".into(),
    );
    commands.pkgutil.insert(
        "--pkg-info com.example.complete-list".into(),
        "volume: /\nlocation: Applications\n".into(),
    );
    commands.pkgutil.insert(
        "--files com.example.complete-list".into(),
        "Fixture.app\n".into(),
    );
    let native = NativeApps(commands);
    let cancel = Cancellation::default();
    assert_eq!(
        native.receipts("com.example.complete-list", &cancel),
        ["com.example.receipt"]
    );
    for pattern in ["com.example.failed-list", "com.example.cut-off-list"] {
        assert!(native.receipts(pattern, &cancel).is_empty(), "{pattern}");
    }
    assert_eq!(
        native
            .receipt_bundles("com.example.complete-list", &cancel)
            .expect("read a complete receipt"),
        [PathBuf::from("/Applications/Fixture.app")]
    );
    for id in [
        "com.example.truncated",
        "com.example.cut-off-info",
        "com.example.failed-info",
        "com.example.failed-files",
    ] {
        assert!(native
            .receipt_bundles(id, &cancel)
            .expect("discard an incomplete or failed reply")
            .is_empty());
    }
}

#[test]
fn native_ownership_rejects_a_bad_caskroom_and_brew_failures() {
    let cancel = Cancellation::default();
    let relative = Scripted::new(Path::new("Caskroom"), json!([]));
    assert!(NativeApps(relative)
        .ownership(&cancel)
        .unwrap_err()
        .to_string()
        .contains("relative Caskroom"));
    let mut garbled = Scripted::new(Path::new("/opt"), json!([]));
    garbled.caskroom = b"/opt/\xff\n".to_vec();
    assert!(NativeApps(garbled).ownership(&cancel).is_err());
    assert!(matches!(
        NativeApps(Scripted::new(Path::new("/opt"), Value::Null)).ownership(&cancel),
        Err(EngineError::Execution(ExecutionError::TimedOut))
    ));
    assert!(
        NativeApps(Scripted::new(Path::new("/opt"), json!("cut off")))
            .ownership(&cancel)
            .is_err()
    );
    // Without Homebrew on PATH nothing runs, and the check fails.
    let empty = Fixture::new();
    let host = Host::new(
        crate::host::Runtime::Native,
        BTreeMap::from([("PATH".into(), empty.0.clone().into_os_string())]),
    );
    assert!(matches!(
        NativeApps(host).ownership(&cancel),
        Err(EngineError::Execution(ExecutionError::Disabled(_)))
    ));
}

/// The checks before and after plutil, on every system: plutil's answer
/// is the file itself.
#[test]
fn a_plist_is_a_small_regular_file_that_plutil_turns_into_json() {
    let f = Fixture::new();
    let mut commands = Scripted::new(&f.0, json!([]));
    commands.printed = true;
    let calls = commands.calls.clone();
    let native = NativeApps(commands);
    let cancel = Cancellation::default();
    assert!(matches!(
        native.plist(&f.0.join("missing.plist"), &cancel),
        Err(EngineError::Execution(ExecutionError::Io(_)))
    ));
    let padded = |bytes: usize| {
        let mut json = br#"{"CFBundleIdentifier": "com.example.Boundary"}"#.to_vec();
        json.resize(bytes, b' ');
        json
    };
    let big = f.0.join("big.plist");
    fs::write(&big, padded(1024 * 1024 + 1)).unwrap();
    for refused in [&f.0, &big] {
        assert!(native
            .plist(refused, &cancel)
            .unwrap_err()
            .to_string()
            .contains("bounded regular file"));
    }
    // None of them reached plutil.
    assert!(calls.lock().unwrap().is_empty());
    let boundary = f.0.join("boundary.plist");
    fs::write(&boundary, padded(1024 * 1024)).unwrap();
    assert_eq!(
        native.plist(&boundary, &cancel).unwrap(),
        json!({"CFBundleIdentifier": "com.example.Boundary"})
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [format!(
            "plutil -convert json -o - -- {} (5 s, 1048576 bytes)",
            boundary.display()
        )]
    );
    let bad = f.0.join("bad.plist");
    fs::write(&bad, "not a plist").unwrap();
    assert!(matches!(
        native.plist(&bad, &cancel),
        Err(EngineError::InvalidResponse { .. })
    ));
}

#[test]
fn only_the_restricted_flag_marks_a_protected_item() {
    assert!(sip_restricted(0x0008_0000));
    assert!(sip_restricted(0x0008_0020));
    // Other flags, such as hidden or compressed, protect nothing.
    for flags in [0, 0x0000_8000, 0x0000_0020, 0x0004_0000, !0x0008_0000] {
        assert!(!sip_restricted(flags), "{flags:#x}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn native_plists_must_be_small_regular_files() {
    let f = Fixture::new();
    let native = NativeApps(Host::current());
    let cancel = Cancellation::default();
    assert!(native.plist(&f.0.join("missing.plist"), &cancel).is_err());
    assert!(native
        .plist(&f.0, &cancel)
        .unwrap_err()
        .to_string()
        .contains("bounded regular file"));
    let big = f.0.join("big.plist");
    fs::write(&big, vec![b' '; 1024 * 1024 + 1]).unwrap();
    assert!(native
        .plist(&big, &cancel)
        .unwrap_err()
        .to_string()
        .contains("bounded regular file"));
    let boundary = f.0.join("boundary.plist");
    let notes = "x".repeat(8192);
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
            <plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>com.example.Boundary</string>
            <key>ReleaseNotes</key><string>{notes}</string>
            </dict></plist>"#
    );
    let mut plist = plist.into_bytes();
    // Valid XML can have whitespace after its root element.
    plist.resize(1_048_576, b' ');
    fs::write(&boundary, plist).expect("write a plist at the file size limit");
    let decoded = native
        .plist(&boundary, &cancel)
        .expect("read the metadata without truncation at the size limit");
    assert_eq!(decoded["CFBundleIdentifier"], "com.example.Boundary");
    assert_eq!(decoded["ReleaseNotes"].as_str(), Some(notes.as_str()));
    let bad = f.0.join("bad.plist");
    fs::write(&bad, "not a plist").unwrap();
    assert!(native.plist(&bad, &cancel).is_err());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        native.plist(&bad, &cancelled),
        Err(EngineError::Cancelled)
    ));
}

#[cfg(target_os = "macos")]
#[test]
fn a_missing_bundle_has_no_icon_path() {
    let fixture = Fixture::new();
    let missing = fixture.0.join("Missing.app");
    assert_eq!(app_icon(&missing, &Cancellation::default()), None);
}

/// Off macOS nothing runs plutil or asks Homebrew for casks: a bundle
/// found anyway is listed without metadata or an owner.
#[cfg(not(target_os = "macos"))]
#[test]
fn other_systems_read_no_bundles() {
    let f = Fixture::new();
    let bundle = f.bundle("Native.app", "md.obsidian");
    let mut backend = f.backend(Ok(BTreeMap::new()));
    backend.io = Box::new(NoApps);
    let cancel = Cancellation::default();
    assert!(matches!(
        backend.io.ownership(&cancel),
        Err(EngineError::Unavailable { .. })
    ));
    assert!(matches!(
        backend
            .io
            .plist(&bundle.join("Contents/Info.plist"), &cancel),
        Err(EngineError::Unavailable { .. })
    ));
    let rows = backend.installed(&cancel).unwrap();
    assert_eq!(rows.len(), 1);
    // No icon is read either.
    assert_eq!(app_icon(&bundle, &cancel), None);
    // The rows carry the name the backend is registered under.
    assert_eq!(backend.id(), "macos-apps");
    assert_eq!(rows[0].id.backend, backend.id());
    assert_eq!(rows[0].installed_version.as_deref(), Some("unknown"));
    assert!(rows[0]
        .summary
        .starts_with("Homebrew ownership could not be checked"));
}

fn app_id(path: &Path) -> PackageId {
    let name: String = path.to_string_lossy().into();
    PackageId {
        backend: ID.into(),
        name: name.clone(),
        architecture: "unknown".into(),
        scope: Scope::System,
        remote: None,
        reference: Some(name),
    }
}
fn removal(path: &Path) -> Operation {
    Operation::Remove(app_id(path))
}
fn remove(
    backend: &mut MacApps,
    path: &Path,
) -> (Result<OperationOutcome, EngineError>, Vec<Progress>) {
    let mut messages = vec![];
    let result = backend.execute(&removal(path), &Cancellation::default(), &mut |p| {
        messages.push(p)
    });
    (result, messages)
}
fn uid() -> u32 {
    rustix::process::getuid().as_raw()
}

#[test]
fn removal_moves_an_app_you_own_to_the_trash_and_forgets_the_listing() {
    let f = Fixture::new();
    let app = f.bundle("Editor.app", "com.example.editor");
    let mut backend = f.backend(Ok(BTreeMap::new()));
    let mover = f.mover();
    backend.transport = Box::new(mover.clone());
    backend.installed(&Cancellation::default()).unwrap();
    let (result, messages) = remove(&mut backend, &app);
    result.unwrap();
    assert!(!app.exists());
    assert!(f
        .0
        .join("home/.Trash/Editor.app/Contents/Info.plist")
        .is_file());
    assert_eq!(
        messages,
        [Progress::Message("Moving Fixture App to the Trash…".into())]
    );
    assert_eq!(
        mover.calls(),
        [
            "/bin/ps -axww -o comm=".to_owned(),
            format!("/usr/bin/trash -s {}", app.display())
        ]
    );
    // The listing is read again next time, and the app is gone from it.
    assert!(backend.snapshot.is_none());
    assert!(matches!(
        remove(&mut backend, &app).0,
        Err(EngineError::NotFound)
    ));
    // This source still never installs or updates.
    assert!(backend.capabilities().contains(&Capability::Remove));
}

#[test]
fn apps_owned_by_the_system_move_after_the_password_prompt() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let first = f.bundle("Store.app", "com.example.store");
    let second = f.bundle("Utilities/Store.app", "com.example.store");
    let mut backend = f.backend(Ok(BTreeMap::new()));
    // Someone else owns these bundles, as root owns App Store apps.
    backend.uid = uid() + 1;
    let mover = f.mover();
    backend.transport = Box::new(mover.clone());
    let trash = f.0.join("home/.Trash");
    fs::create_dir_all(f.0.join("home")).unwrap();
    let (result, messages) = remove(&mut backend, &first);
    result.unwrap();
    assert!(
        matches!(&messages[0], Progress::Message(text) if text.contains("macOS asks for an administrator password"))
    );
    // A missing Trash is created for its owner only.
    assert_eq!(
        fs::metadata(&trash).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(trash.join("Store.app").is_dir());
    // A same-named app already in the Trash is kept; this one is numbered.
    remove(&mut backend, &second).0.unwrap();
    assert!(trash.join("Store 2.app").is_dir());
    assert_eq!(
        mover.calls()[1],
        format!(
            "mv -n -- {} {}",
            first.display(),
            trash.join("Store.app").display()
        )
    );
}

#[test]
fn a_refused_or_failed_password_prompt_leaves_the_app_in_place() {
    let f = Fixture::new();
    let app = f.bundle("Store.app", "com.example.store");
    fs::create_dir_all(f.0.join("home/.Trash")).unwrap();
    for (privileged, expected) in [
        (Privileged::Cancel, "authorization cancelled"),
        (Privileged::Denied, "authorization denied"),
        (Privileged::Fail, "the package manager"),
        (Privileged::Ignore, "is still in its folder"),
    ] {
        let mut backend = f.backend(Ok(BTreeMap::new()));
        backend.uid = uid() + 1;
        let mut mover = f.mover();
        mover.privileged = privileged;
        backend.transport = Box::new(mover);
        let error = remove(&mut backend, &app).0.unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
        assert!(
            !error.to_string().contains(app.to_str().unwrap()),
            "{error}"
        );
        assert!(app.is_dir());
    }
    // Cancel in the password dialog is its own outcome, not a failure.
    let mut backend = f.backend(Ok(BTreeMap::new()));
    backend.uid = uid() + 1;
    let mut mover = f.mover();
    mover.privileged = Privileged::Cancel;
    backend.transport = Box::new(mover);
    assert!(matches!(
        remove(&mut backend, &app).0,
        Err(EngineError::Execution(
            ExecutionError::AuthorizationCancelled
        ))
    ));
}

#[test]
fn the_trash_must_be_a_folder_the_person_owns() {
    let f = Fixture::new();
    let app = f.bundle("Store.app", "com.example.store");
    let attempt = |mover: Mover| {
        let mut backend = f.backend(Ok(BTreeMap::new()));
        backend.uid = uid() + 1;
        backend.transport = Box::new(mover.clone());
        let error = remove(&mut backend, &app).0.unwrap_err().to_string();
        // Nothing was moved.
        assert!(!mover.calls().iter().any(|call| call.starts_with("mv")));
        error
    };
    let mut homeless = f.mover();
    homeless.home = None;
    assert!(attempt(homeless).contains("can't find your home folder"));
    let mut relative = f.mover();
    relative.home = Some("home".into());
    assert!(attempt(relative).contains("can't find your home folder"));
    // An alias would send the app somewhere else.
    fs::create_dir_all(f.0.join("home")).unwrap();
    fs::create_dir_all(f.0.join("elsewhere")).unwrap();
    symlink(f.0.join("elsewhere"), f.0.join("home/.Trash")).unwrap();
    assert_eq!(
        attempt(f.mover()),
        "Your Trash isn't a folder you own, so PkgDeck won't move apps into it."
    );
    fs::remove_file(f.0.join("home/.Trash")).unwrap();
    // Every name is taken.
    fs::create_dir(f.0.join("home/.Trash")).unwrap();
    fs::create_dir(f.0.join("home/.Trash/Store.app")).unwrap();
    for n in 2..=TRASH_NAMES {
        fs::create_dir(f.0.join(format!("home/.Trash/Store {n}.app"))).unwrap();
    }
    assert!(attempt(f.mover()).contains("already holds 100 apps named Store"));
    assert!(app.is_dir());
}

#[test]
fn homebrew_uninstalls_the_casks_it_manages() {
    let f = Fixture::new();
    let owned = f.bundle("Owned.app", "com.example.owned");
    let kept = f.bundle("Kept.app", "com.example.kept");
    let shared = f.bundle("Shared.app", "com.example.shared");
    let canonical = |path: &Path| fs::canonicalize(path).unwrap();
    let records = BTreeMap::from([
        (canonical(&owned), vec!["tap/tools/owned".to_owned()]),
        (canonical(&kept), vec!["kept".to_owned()]),
        (
            canonical(&shared),
            vec!["first".to_owned(), "second".to_owned()],
        ),
    ]);
    let backend = || f.backend(Ok(records.clone()));
    let mut apps = backend();
    let mut mover = f.mover();
    mover.brew_removes = Some(owned.clone());
    apps.transport = Box::new(mover.clone());
    let (result, messages) = remove(&mut apps, &owned);
    result.unwrap();
    assert!(!owned.exists());
    assert_eq!(
        messages,
        [Progress::Message(
            "Uninstalling Fixture App with Homebrew (tap/tools/owned)…".into()
        )]
    );
    assert_eq!(
        mover.calls().last().unwrap(),
        "brew uninstall --cask --force -- tap/tools/owned"
    );
    // Homebrew that leaves the app behind is reported.
    let mut apps = backend();
    let error = remove(&mut apps, &kept).0.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Homebrew finished, but Fixture App is still in its folder."
    );
    // Two casks claim it: PkgDeck can't pick one.
    let mut apps = backend();
    let error = remove(&mut apps, &shared).0.unwrap_err();
    assert!(error
        .to_string()
        .contains("more than one cask for Fixture App (first, second)"));
    // A failing Homebrew is reported as it is.
    let mut apps = backend();
    let mut mover = f.mover();
    mover.brew_error = Some("Error: It seems the App source is not there.\n");
    apps.transport = Box::new(mover);
    assert!(matches!(
        remove(&mut apps, &kept).0,
        Err(EngineError::Execution(ExecutionError::Failed(_)))
    ));
    assert!(kept.is_dir() && shared.is_dir());
}

#[test]
fn homebrew_that_cannot_be_checked_blocks_removal_unless_it_is_missing() {
    let f = Fixture::new();
    let app = f.bundle("App.app", "com.example.app");
    let mut broken = f.backend(Err(invalid(ID, "brew broke")));
    let error = remove(&mut broken, &app).0.unwrap_err();
    // What brew printed stays out: Activity keeps this sentence.
    assert_eq!(
        error.to_string(),
        "PkgDeck couldn't check whether Homebrew manages Fixture App, so it won't remove it."
    );
    let mut cancelled = f.backend(Err(EngineError::Cancelled));
    assert!(matches!(
        remove(&mut cancelled, &app).0,
        Err(EngineError::Cancelled)
    ));
    assert!(app.is_dir());
    // No Homebrew at all: nothing else can manage the app.
    let mut plain = f.backend(Err(
        ExecutionError::Disabled("Homebrew not found".into()).into()
    ));
    remove(&mut plain, &app).0.unwrap();
    assert!(!app.exists());
}

#[test]
fn removal_refuses_a_bundle_that_changed_since_it_was_listed() {
    let f = Fixture::new();
    let app = f.bundle("App.app", "com.example.app");
    let rewrite = |id: &str| {
        fs::write(
            app.join("Contents/Info.plist"),
            json!({"CFBundleIdentifier": id}).to_string(),
        )
        .unwrap()
    };
    let cancel = Cancellation::default();
    // Listed by a scan, then replaced by another app at the same path.
    let mut scanned = f.backend(Ok(BTreeMap::new()));
    let mover = f.mover();
    scanned.transport = Box::new(mover.clone());
    scanned.installed(&cancel).unwrap();
    // The new app has its own name. The refusal names the one listed,
    // and Activity keeps the sentence, so no home path is in it.
    fs::write(
        app.join("Contents/Info.plist"),
        json!({"CFBundleIdentifier": "com.example.other", "CFBundleDisplayName": "Other"})
            .to_string(),
    )
    .unwrap();
    assert_eq!(
        remove(&mut scanned, &app).0.unwrap_err().to_string(),
        "Fixture App changed since PkgDeck listed it. Reload, then try again."
    );
    // Picked by its exact path, then changed.
    let mut picked = f.backend(Ok(BTreeMap::new()));
    picked.transport = Box::new(mover.clone());
    picked.lookup(app.to_str().unwrap(), &cancel).unwrap();
    rewrite("com.example.third");
    assert!(remove(&mut picked, &app).0.is_err());
    assert!(app.is_dir());
    assert!(mover.calls().is_empty(), "nothing ran");
}

#[test]
fn removal_refuses_open_apps_aliases_root_and_cancellation() {
    let f = Fixture::new();
    let app = f.bundle("App.app", "com.example.app");
    // Open: its executable is running.
    let mut open = f.backend(Ok(BTreeMap::new()));
    let mut mover = f.mover();
    mover.ps = format!(
        "/usr/libexec/launchd\n{}/Contents/MacOS/fixture\n",
        app.display()
    );
    open.transport = Box::new(mover);
    let error = remove(&mut open, &app).0.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Fixture App is open. Quit it, then remove it again."
    );
    let mut other = f.backend(Ok(BTreeMap::new()));
    let alias = f.0.join("Alias.app");
    symlink(&app, &alias).unwrap();
    let error = remove(&mut other, &alias).0.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("is an alias, not the app itself"),
        "{error}"
    );
    // The path can come from mas, so only the app is named.
    assert!(
        !error.to_string().contains(alias.to_str().unwrap()),
        "{error}"
    );
    // PkgDeck running as root has no person's Trash to use.
    let mut root = f.backend(Ok(BTreeMap::new()));
    root.uid = 0;
    let error = remove(&mut root, &app).0.unwrap_err();
    assert_eq!(error.to_string(), crate::host::ROOT_REFUSAL);
    // Cancelling before or while checking moves nothing.
    let cancel = Cancellation::default();
    cancel.cancel();
    assert!(matches!(
        other.execute(&removal(&app), &cancel, &mut drop::<Progress>),
        Err(EngineError::Cancelled)
    ));
    let mut cancelling = f.backend(Ok(BTreeMap::new()));
    let mut mover = f.mover();
    mover.cancel_on_ps = true;
    cancelling.transport = Box::new(mover);
    assert!(matches!(
        remove(&mut cancelling, &app).0,
        Err(EngineError::Cancelled)
    ));
    // A failed check for open apps stops the removal, too.
    let mut unchecked = f.backend(Ok(BTreeMap::new()));
    let mut mover = f.mover();
    mover.ps_fails = true;
    unchecked.transport = Box::new(mover.clone());
    assert!(matches!(
        remove(&mut unchecked, &app).0,
        Err(EngineError::Execution(ExecutionError::Failed(_)))
    ));
    assert_eq!(mover.calls().len(), 1, "only ps ran");
    assert!(app.is_dir());
    // Another app whose name starts the same is not this one.
    let mut mover = f.mover();
    mover.ps = format!(
        "{} 2.app/Contents/MacOS/fixture\n",
        app.with_extension("").display()
    );
    other.transport = Box::new(mover);
    remove(&mut other, &app).0.unwrap();
    assert!(!app.exists());
}

#[test]
fn apps_that_come_with_macos_are_never_removed() {
    let f = Fixture::new();
    assert!(part_of_macos(Path::new(
        "/System/Applications/PkgDeck Missing.app"
    )));
    let data = Path::new("/System/Volumes/Data/Applications/PkgDeck Missing.app");
    assert_eq!(
        visible(data),
        PathBuf::from("/Applications/PkgDeck Missing.app")
    );
    assert!(!part_of_macos(data));
    assert!(!part_of_macos(&f.0));
}

#[cfg(target_os = "macos")]
#[test]
fn protected_macos_apps_are_listed_but_never_removed() {
    let f = Fixture::new();
    // System Integrity Protection's restricted flag.
    assert!(part_of_macos(Path::new("/bin")));
    // Like Safari: an alias in the folder, the app on the system volume.
    let finder = Path::new("/System/Library/CoreServices/Finder.app");
    let alias = f.0.join("Finder.app");
    symlink(finder, &alias).unwrap();
    let mut backend = f.backend(Ok(BTreeMap::new()));
    let listed = backend
        .details(&app_id(&alias), &Cancellation::default())
        .unwrap();
    assert!(listed
        .description
        .contains("Part of macOS, so PkgDeck won't remove it."));
    let error = remove(&mut backend, &alias).0.unwrap_err();
    assert_eq!(
        error.to_string(),
        "Finder is part of macOS, so PkgDeck won't remove it."
    );
    assert!(finder.is_dir());
}

#[test]
fn without_an_absolute_home_only_the_system_folder_is_scanned() {
    for env in [
        BTreeMap::new(),
        BTreeMap::from([("HOME".into(), "relative".into())]),
    ] {
        let apps = MacApps::native(NativeTransport {
            host: Host::new(crate::host::Runtime::Native, env),
            authorization: crate::host::Authorization::SudoNonInteractive,
        });
        assert_eq!(
            apps.roots,
            [(PathBuf::from("/Applications"), Scope::System)]
        );
    }
}

#[test]
fn only_the_native_transport_runs_macos_tools() {
    struct Nothing;
    impl Transport for Nothing {}
    let cancel = Cancellation::default();
    assert!(matches!(
        Nothing.macos_tool(Path::new("/bin/ps"), &[], &cancel, false),
        Err(ExecutionError::Disabled(reason)) if reason == "/bin/ps is unavailable"
    ));
    let native = NativeTransport {
        host: Host::current(),
        authorization: crate::host::Authorization::SudoNonInteractive,
    };
    let pid = std::process::id().to_string();
    let ps = native
        .macos_tool(
            Path::new("/bin/ps"),
            &["-p".into(), pid.clone().into(), "-o".into(), "pid=".into()],
            &cancel,
            false,
        )
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&ps.stdout).trim(), pid);
}
