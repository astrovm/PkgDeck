use super::*;
use crate::host::Runtime;
use std::{collections::BTreeMap, process::Command};

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("pkgdeck-projects-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    // Git prints worktrees by their real path.
    fs::canonicalize(root).unwrap()
}
fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}
// Git may remove a file between listing it and dating it. Other errors
// must still fail the fixture instead of leaving a file freshly dated.
fn if_present<T>(path: &Path, result: std::io::Result<T>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}
/// Every file under `dir` last changed `days` ago.
fn age_files(dir: &Path, days: u64) {
    age_files_after_metadata(dir, days, |_| {});
}
// Tests can remove a path at the exact point Git's cleanup would race.
fn age_files_after_metadata(dir: &Path, days: u64, mut after_metadata: impl FnMut(&Path)) {
    let when = SystemTime::now() - Duration::from_secs(days * 86_400);
    let mut pending = vec![dir.to_owned()];
    while let Some(path) = pending.pop() {
        let Some(metadata) = if_present(&path, fs::symlink_metadata(&path)) else {
            continue;
        };
        after_metadata(&path);
        if metadata.is_dir() {
            if let Some(entries) = if_present(&path, fs::read_dir(&path)) {
                pending.extend(
                    entries.filter_map(|entry| if_present(&path, entry).map(|entry| entry.path())),
                );
            }
        } else if metadata.is_file() {
            // The owner may date a file it can't write, like Git's objects.
            if_present(
                &path,
                fs::File::open(&path).and_then(|file| file.set_modified(when)),
            );
        }
    }
}

#[test]
fn aging_files_skips_disappeared_paths_but_reports_other_errors() {
    let root = scratch("aging-missing");
    let missing = root.join("gone");
    age_files(&missing, 30);
    // The same rule applies if a directory or file vanishes after its
    // metadata was read, before listing or opening it.
    assert!(if_present(&missing, fs::read_dir(&missing)).is_none());
    assert!(if_present(&missing, fs::File::open(&missing)).is_none());

    let file = root.join("file");
    write(&file, "keep");
    // A real error that also occurs for root: a file is not a directory.
    let error = std::panic::catch_unwind(|| if_present(&file, fs::read_dir(&file)))
        .expect_err("filesystem errors must fail the fixture");
    let message = error.downcast_ref::<String>().unwrap();
    assert!(message.contains(file.to_str().unwrap()), "{message}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "keep");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn aging_files_tolerates_removal_between_metadata_and_listing_or_opening() {
    let root = scratch("aging-race");
    let dir = root.join("gone-dir");
    fs::create_dir(&dir).unwrap();
    age_files_after_metadata(&dir, 30, |path| fs::remove_dir(path).unwrap());
    assert!(!dir.exists());

    let file = root.join("gone-file");
    write(&file, "remove");
    let survivor = root.join("keep-file");
    write(&survivor, "keep");
    age_files_after_metadata(&root, 30, |path| {
        if path == file {
            fs::remove_file(path).unwrap();
        }
    });
    assert!(!file.exists());
    assert_eq!(fs::read_to_string(&survivor).unwrap(), "keep");
    assert!(
        SystemTime::now()
            .duration_since(fs::metadata(&survivor).unwrap().modified().unwrap())
            .unwrap()
            >= Duration::from_secs(30 * 86_400)
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn aging_files_dates_read_only_files_without_following_symlinks() {
    use std::os::unix::fs::PermissionsExt;

    let root = scratch("aging-read-only");
    let dir = root.join("project");
    let file = dir.join("objects/object");
    write(&file, "object");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    let outside = root.join("outside");
    write(&outside, "keep");
    let original_time = fs::metadata(&outside).unwrap().modified().unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
    age_files(&dir, 30);

    let metadata = fs::metadata(&file).unwrap();
    assert!(
        SystemTime::now()
            .duration_since(metadata.modified().unwrap())
            .unwrap()
            >= Duration::from_secs(30 * 86_400)
    );
    assert_eq!(metadata.permissions().mode() & 0o777, 0o444);
    assert_eq!(fs::read_to_string(&file).unwrap(), "object");
    assert!(fs::symlink_metadata(dir.join("link"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        fs::metadata(&outside).unwrap().modified().unwrap(),
        original_time
    );
    fs::remove_dir_all(root).unwrap();
}
/// Tools for the machine in `root`: the real Git, and a `ps` that lists
/// `processes`.
fn tools(root: &Path, processes: &str) -> PathBuf {
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let git = Host::current().resolve("git").unwrap().expect("git");
    let _ = fs::remove_file(bin.join("git"));
    std::os::unix::fs::symlink(git, bin.join("git")).unwrap();
    let ps = bin.join("ps");
    crate::test_support::write_executable(&ps, format!("#!/bin/sh\nprintf '{processes}'\n"))
        .unwrap();
    bin
}
fn host(home: &Path, bin: &Path, extra: &[(&str, &Path)]) -> Host {
    let mut env = BTreeMap::from([
        ("HOME".into(), home.as_os_str().to_owned()),
        ("PATH".into(), bin.as_os_str().to_owned()),
    ]);
    for (name, value) in extra {
        env.insert(name.into(), value.as_os_str().to_owned());
    }
    Host::new(Runtime::Native, env)
}
fn projects(home: &Path, bin: &Path, folders: Vec<PathBuf>, days: u32) -> Projects {
    Projects::new(host(home, bin, &[])).with_settings(ProjectSettings {
        folders,
        hours: days * 24,
        ..ProjectSettings::default()
    })
}
/// A backend that follows the macOS privacy rules on every system.
fn mac_projects(home: &Path, bin: &Path, folders: Vec<PathBuf>, days: u32) -> Projects {
    projects(home, bin, folders, days).with_mac_rules(true)
}
fn keys(items: &[CleanupItem]) -> Vec<String> {
    items.iter().map(|item| item.id.key.clone()).collect()
}

/// Every file and folder under `dir` last changed `days` ago.
fn age_all(dir: &Path, days: u64) {
    let when = SystemTime::now() - Duration::from_secs(days * 86_400);
    for entry in fs::read_dir(dir).unwrap().flatten() {
        if entry.file_type().unwrap().is_dir() {
            age_all(&entry.path(), days);
        } else {
            fs::File::open(entry.path())
                .and_then(|file| file.set_modified(when))
                .unwrap();
        }
    }
    fs::File::open(dir)
        .and_then(|file| file.set_modified(when))
        .unwrap();
}

#[test]
fn old_cargo_output_in_the_cache_folder_is_offered_and_deleted() {
    let home = scratch("cached-output");
    let cache = if cfg!(target_os = "macos") {
        home.join("Library/Caches")
    } else {
        home.join(".cache")
    };
    let cargo_tag = "Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n";
    // Search the user cache, but never offer to remove its root.
    write(&cache.join("CACHEDIR.TAG"), cargo_tag);
    let output = |path: &Path| {
        write(&path.join("CACHEDIR.TAG"), cargo_tag);
        write(&path.join("debug/deps/libapp.rlib"), &"x".repeat(64 * 1024));
    };
    let old = cache.join("tool/containers/ab12/cd34-x86_64/target");
    output(&old);
    let outside = home.join("code/target");
    output(&outside);
    age_all(&outside, 30);
    let nested_bookkeeping = old.join("debug/deps/internal/current");
    write(&nested_bookkeeping, "cache bookkeeping");
    // Built in lately, inside another tool's cache, or too deep to look.
    let fresh = cache.join("fresh/target");
    output(&fresh);
    write(
        &cache.join("huggingface/CACHEDIR.TAG"),
        "Signature: 8a477f597d28d172789f06886806bc55\n# created by huggingface_hub.\n",
    );
    output(&cache.join("huggingface/target"));
    output(&cache.join("a/b/c/d/e/f/target"));
    age_all(&cache, 30);
    let built_now = SystemTime::now();
    fs::File::open(fresh.join("debug/deps/libapp.rlib"))
        .and_then(|file| file.set_modified(built_now))
        .expect("replace a build result at the last scanned depth");
    fs::File::open(&nested_bookkeeping)
        .and_then(|file| file.set_modified(built_now))
        .expect("update metadata below the build-result scan");
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![home.join("code")], 7);
    let cancel = Cancellation::default();
    let items = backend.cleanup(&cancel).unwrap();
    let key = format!("cache-build:{}", old.display());
    assert_eq!(keys(&items), std::slice::from_ref(&key));
    let deadline = last_build(&old);
    assert!(backend
        .cached_output_item(&old, deadline - Duration::from_secs(1), &cancel)
        .is_none());
    let at_deadline = backend
        .cached_output_item(&old, deadline, &cancel)
        .expect("the output is eligible as soon as its wait ends");
    assert_eq!(at_deadline.id.key, key);
    let item = &items[0];
    assert_eq!(item.kind, CleanupKind::BuildFiles);
    assert_eq!(item.title, "cd34-x86_64 build output");
    assert_eq!(item.summary, "Not built in for 4 weeks");
    let shown_cache = if cfg!(target_os = "macos") {
        "~/Library/Caches"
    } else {
        "~/.cache"
    };
    assert_eq!(
        item.preview,
        format!("Deletes this folder Cargo builds in. The next build makes it again.\n{shown_cache}/tool/containers/ab12/cd34-x86_64/target")
    );
    assert!(item.bytes.unwrap() >= 64 * 1024);
    assert_eq!(backend.cleanup_plan(&item.id, &cancel).unwrap(), *item);
    // Only Cargo's output in the cache folder can be named.
    for elsewhere in [
        outside,
        cache.join("huggingface"),
        cache.join("tool/../tool/containers/ab12/cd34-x86_64/target"),
        cache.clone(),
        PathBuf::from("relative/target"),
    ] {
        let id = CleanupId {
            backend: "projects".into(),
            key: format!("cache-build:{}", elsewhere.display()),
        };
        assert!(matches!(
            backend.cleanup_plan(&id, &cancel),
            Err(EngineError::NotFound)
        ));
    }
    // Stopped, it looks no further.
    let stopped = Cancellation::default();
    stopped.cancel();
    let device = fs::metadata(&cache).unwrap().dev();
    assert!(cargo_outputs(&cache, 0, device, &stopped).is_empty());
    // A newer setting, or a fresh build, keeps it.
    let mut stricter = projects(&home, &bin, vec![home.join("code")], 60);
    assert!(stricter.cleanup(&cancel).unwrap().is_empty());
    // A Rust build may be using it.
    let building = tools(&home, "10 1 cargo build\n");
    let mut waiting = projects(&home, &building, vec![home.join("code")], 7);
    assert!(matches!(
        waiting.execute(&Operation::Clean(item.id.clone()), &cancel, &mut |_| {}),
        Err(EngineError::Refused {
            refusal: Refusal::Building,
            ..
        })
    ));
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![home.join("code")], 7);
    let mut said = vec![];
    backend
        .execute(
            &Operation::Clean(item.id.clone()),
            &cancel,
            &mut |progress| said.push(progress),
        )
        .unwrap();
    assert_eq!(
        said,
        [Progress::Message(
            "Cleaning cd34-x86_64 build output…".into()
        )]
    );
    assert!(!old.exists() && old.parent().unwrap().exists() && fresh.exists());
    assert!(backend.cleanup_gone(item));
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn build_files_of_old_projects_are_offered_and_deleted() {
    let home = scratch("build");
    let code = home.join("code");
    let fill = |path: &Path| write(path, &"x".repeat(64 * 1024));
    // An old Rust project.
    write(&code.join("rusty/Cargo.toml"), "[package]");
    write(&code.join("rusty/src/main.rs"), "fn main() {}");
    fill(&code.join("rusty/target/debug/app"));
    // An old web app, with a nested Git checkout inside node_modules
    // that is not a project of its own.
    write(&code.join("web/package.json"), "{}");
    fill(&code.join("web/node_modules/left-pad/index.js"));
    write(&code.join("web/node_modules/dep/.git/HEAD"), "ref");
    fill(&code.join("web/.next/cache"));
    // Gradle, Flutter, .NET, CMake and Zig.
    write(&code.join("android/settings.gradle"), "");
    write(&code.join("android/app/build.gradle"), "");
    fill(&code.join("android/app/build/out.apk"));
    fill(&code.join("android/.gradle/state"));
    write(&code.join("flutter/pubspec.yaml"), "");
    fill(&code.join("flutter/.dart_tool/x"));
    write(&code.join("dotnet/App.csproj"), "");
    fill(&code.join("dotnet/bin/App.dll"));
    fill(&code.join("dotnet/obj/App.o"));
    write(&code.join("native/CMakeLists.txt"), "");
    fill(&code.join("native/out/CMakeCache.txt"));
    write(&code.join("zig/build.zig"), "");
    fill(&code.join("zig/zig-out/app"));
    // Folders that only look like build output.
    write(&code.join("plain/notes.txt"), "");
    fill(&code.join("plain/target/keep"));
    write(&code.join("docs/package.json"), "{}");
    fill(&code.join("docs/build/index.html"));
    // Out of reach: the home's Library, hidden folders, a link out.
    write(&home.join("Library/app/Cargo.toml"), "");
    fill(&home.join("Library/app/target/x"));
    write(&home.join(".hidden/app/Cargo.toml"), "");
    fill(&home.join(".hidden/app/target/x"));
    let elsewhere = scratch("build-elsewhere");
    write(&elsewhere.join("app/Cargo.toml"), "");
    fill(&elsewhere.join("app/target/x"));
    std::os::unix::fs::symlink(&elsewhere, code.join("link")).unwrap();
    age_files(&home, 30);
    age_files(&elsewhere, 30);
    // Changed today: still in use.
    write(&code.join("fresh/package.json"), "{}");
    fill(&code.join("fresh/node_modules/x"));
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![home.clone()], 7);
    let cancel = Cancellation::default();
    assert_eq!(backend.detect(&cancel).unwrap(), Availability::Available);
    assert_eq!(backend.id(), "projects");
    assert!(backend.capabilities().contains(&Capability::Clean));
    let items = backend.cleanup(&cancel).unwrap();
    let build = |name: &str| format!("build:{}", code.join(name).display());
    let mut found = keys(&items);
    found.sort();
    let mut expected: Vec<_> = [
        "android", "dotnet", "flutter", "native", "rusty", "web", "zig",
    ]
    .map(build)
    .to_vec();
    expected.sort();
    assert_eq!(found, expected);
    let item = |name: &str| {
        items
            .iter()
            .find(|item| item.id.key == build(name))
            .unwrap()
    };
    assert_eq!(
        item("web").preview,
        "Deletes these folders. A build or an install makes them again.\n~/code/web/.next\n~/code/web/node_modules"
    );
    assert!(item("android").preview.contains("~/code/android/app/build"));
    assert!(item("android").preview.contains("~/code/android/.gradle"));
    assert!(item("native").preview.contains("~/code/native/out"));
    assert_eq!(item("rusty").title, "rusty build files");
    assert_eq!(item("rusty").kind, CleanupKind::BuildFiles);
    assert_eq!(item("rusty").summary, "Unchanged for 4 weeks");
    assert!(item("web").bytes.unwrap() >= 128 * 1024);

    // The plan is the same when looked at again, and deleting it keeps
    // the project itself.
    let id = item("rusty").id.clone();
    assert_eq!(&backend.cleanup_plan(&id, &cancel).unwrap(), item("rusty"));
    backend
        .execute(&Operation::Clean(id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert!(!code.join("rusty/target").exists());
    assert!(code.join("rusty/src/main.rs").exists());
    assert!(matches!(
        backend.cleanup_plan(&id, &cancel),
        Err(EngineError::NotFound)
    ));
    // A project changed since the review is left alone.
    let web = item("web").id.clone();
    write(&code.join("web/index.js"), "");
    assert!(matches!(
        backend.execute(&Operation::Clean(web), &cancel, &mut |_| {}),
        Err(EngineError::NotFound)
    ));
    assert!(code.join("web/node_modules").exists());
    fs::remove_dir_all(&home).unwrap();
    fs::remove_dir_all(&elsewhere).unwrap();
}

#[test]
fn a_cache_tag_on_a_selected_root_does_not_offer_the_project_itself() {
    let home = scratch("cache-tag-root");
    let root = home.join("project");
    write(&root.join("Cargo.toml"), "");
    write(&root.join("CACHEDIR.TAG"), "fixture");
    write(&root.join("output/CACHEDIR.TAG"), "fixture");
    write(&root.join("output/result"), "generated");
    age_files(&root, 30);
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![root.clone()], 7);
    let cancel = Cancellation::default();
    let found = projects_in(&root, Some(home.clone()), backend.mac, &cancel);
    assert_eq!(found.len(), 1, "one project at the selected root");
    let project = &found[0];
    assert_eq!(project.folders, [root.join("output")]);
    assert!(backend
        .build_item(project, project.newest - Duration::from_secs(1), &cancel)
        .is_none());
    let item = backend
        .build_item(project, project.newest, &cancel)
        .expect("eligible at the cutoff");
    assert!(
        item.preview.ends_with("~/project/output"),
        "{}",
        item.preview
    );
    let plan = backend
        .cleanup(&cancel)
        .expect("make the reviewed cleanup plan");
    assert_eq!(keys(&plan).as_slice(), std::slice::from_ref(&item.id.key));
    backend
        .execute(&Operation::Clean(item.id), &cancel, &mut drop::<Progress>)
        .expect("remove only the generated folder");
    assert!(root.join("Cargo.toml").is_file());
    assert!(root.join("CACHEDIR.TAG").is_file());
    assert!(!root.join("output").exists());
    fs::remove_dir_all(home).expect("remove the fixture");
}

#[test]
fn keys_outside_the_folders_builds_and_cancelling_change_nothing() {
    let home = scratch("refuse");
    let project = home.join("code/app");
    write(&project.join("Cargo.toml"), "");
    write(&project.join("target/x"), "built");
    // A real, old project that no folder of the settings holds.
    let outside = home.join("elsewhere/app");
    write(&outside.join("Cargo.toml"), "");
    write(&outside.join("target/x"), "built");
    age_files(&home, 30);
    let cancel = Cancellation::default();
    // Something is being built.
    let bin = tools(&home, "10 1 /usr/bin/cargo build\\n");
    let mut backend = projects(&home, &bin, vec![home.join("code")], 7);
    let id = backend.cleanup(&cancel).unwrap()[0].id.clone();
    assert!(matches!(
        backend.execute(&Operation::Clean(id.clone()), &cancel, &mut |_| {}),
        Err(EngineError::Refused {
            refusal: Refusal::Building,
            ..
        })
    ));
    assert!(project.join("target/x").exists());
    // A build of something else leaves it free to clean.
    let bin = tools(
        &home,
        "10 1 java org.gradle.wrapper.GradleWrapperMain build\\n",
    );
    let mut backend = projects(&home, &bin, vec![home.join("code")], 7);
    backend
        .execute(&Operation::Clean(id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert!(!project.join("target").exists());
    write(&project.join("target/x"), "built");
    age_files(&home, 30);
    // Only folders the settings name, written plainly.
    let bin = tools(&home, "");
    // A folder in the settings that is gone is skipped.
    let mut backend = projects(
        &home,
        &bin,
        vec![home.join("missing"), home.join("code")],
        7,
    );
    assert_eq!(backend.cleanup(&cancel).unwrap().len(), 1);
    for key in [
        format!("build:{}", home.display()),
        format!("build:{}", outside.display()),
        format!("build:{}/code/../code/app", home.display()),
        "build:relative/app".into(),
        format!("other:{}", project.display()),
    ] {
        let other = CleanupId {
            backend: "projects".into(),
            key,
        };
        assert!(matches!(
            backend.cleanup_plan(&other, &cancel),
            Err(EngineError::NotFound)
        ));
    }
    let wrong_backend = CleanupId {
        backend: "dev-caches".into(),
        ..id.clone()
    };
    assert!(backend.cleanup_plan(&wrong_backend, &cancel).is_err());
    let mut ignore = |_: Progress| {};
    ignore(Progress::Message("looked".into()));
    let refresh = Operation::Refresh {
        backend: "projects".into(),
    };
    assert!(backend.execute(&refresh, &cancel, &mut ignore).is_err());
    // A longer wait leaves the project for now.
    let mut patient = projects(&home, &bin, vec![home.join("code")], 60);
    assert!(patient.cleanup(&cancel).unwrap().is_empty());
    // No folders: nothing to look at.
    let mut nowhere = projects(&home, &bin, vec![], 7);
    assert!(matches!(
        nowhere.detect(&cancel).unwrap(),
        Availability::Unavailable(_)
    ));
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(matches!(
        backend.cleanup(&cancelled),
        Err(EngineError::Cancelled)
    ));
    assert!(matches!(
        backend.execute(&Operation::Clean(id), &cancelled, &mut |_| {}),
        Err(EngineError::NotFound | EngineError::Cancelled)
    ));
    assert!(project.join("target/x").exists());
    // The project outside is found as soon as its folder is one of them.
    let mut wider = projects(&home, &bin, vec![home.join("elsewhere")], 7);
    let outside_id = CleanupId {
        backend: "projects".into(),
        key: format!("build:{}", outside.display()),
    };
    assert_eq!(
        wider.cleanup_plan(&outside_id, &cancel).unwrap().id,
        outside_id
    );
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn cleaning_stops_when_cancelled_and_says_what_it_could_not_remove() {
    let home = scratch("stop");
    let code = home.join("code");
    write(&code.join("web/package.json"), "{}");
    write(&code.join("web/node_modules/x"), "dep");
    write(&code.join("web/.next/cache"), "built");
    // Not a repository after all, and a folder nobody may read.
    fs::create_dir_all(code.join("broken/.git")).unwrap();
    write(&code.join("broken/Cargo.toml"), "");
    fs::create_dir_all(code.join("private/app")).unwrap();
    age_files(&home, 30);
    let mode = |path: &Path, mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![code.clone()], 7);
    let cancel = Cancellation::default();
    let mut ignore = |_: Progress| {};
    mode(&code.join("private"), 0o000);
    let items = backend.cleanup(&cancel).unwrap();
    mode(&code.join("private"), 0o755);
    assert_eq!(
        keys(&items),
        [format!("build:{}", code.join("web").display())]
    );
    let web = Operation::Clean(items[0].id.clone());
    // Cancelled once the clean begins: nothing goes.
    let stopping = Cancellation::default();
    assert!(matches!(
        backend.execute(&web, &stopping, &mut |_| stopping.cancel()),
        Err(EngineError::Cancelled)
    ));
    assert!(code.join("web/node_modules/x").exists());
    // A folder that can't go says which one. Root may change anything,
    // so this only shows for everyone else.
    mode(&code.join("web"), 0o555);
    let result = backend.execute(&web, &cancel, &mut ignore);
    mode(&code.join("web"), 0o755);
    let root_user = rustix::process::geteuid().is_root();
    assert!(
        root_user
            || result.is_err_and(|error| error.to_string().contains("Couldn't remove ~/code/web/"))
    );

    // A detached worktree shows its folder alone.
    let repo = home.join("repo");
    write(&repo.join("README"), "hi");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "first"]);
    let detached = home.join(".trees/detached");
    let path = detached.display().to_string();
    git(&repo, &["worktree", "add", "--quiet", "--detach", &path]);
    age_files(&home, 30);
    let mut backend = projects(&home, &bin, vec![repo.clone()], 7);
    let items = backend.cleanup(&cancel).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(
        items[0].preview.ends_with("\n~/.trees/detached"),
        "{items:?}"
    );
    let clean = Operation::Clean(items[0].id.clone());
    let stopping = Cancellation::default();
    assert!(matches!(
        backend.execute(&clean, &stopping, &mut |_| stopping.cancel()),
        Err(EngineError::Cancelled)
    ));
    assert!(detached.exists());
    // Git refusing to remove or prune one says so.
    let refusing = home.join("refusing");
    fs::create_dir_all(&refusing).unwrap();
    let real = Host::current().resolve("git").unwrap().expect("git");
    crate::test_support::write_executable(
        refusing.join("git"),
        format!(
            "#!/bin/sh\ncase \"$3 $4\" in 'worktree remove'|'worktree prune') echo 'fatal: it is busy' >&2; exit 1 ;; esac\nexec '{}' \"$@\"\n",
            real.display()
        ),
    )
    .unwrap();
    crate::test_support::copy_executable(bin.join("ps"), refusing.join("ps")).unwrap();
    let mut refused = projects(&home, &refusing, vec![repo.clone()], 7);
    let error = refused.execute(&clean, &cancel, &mut ignore).unwrap_err();
    assert!(
        error.to_string().contains("~/.trees/detached: it is busy"),
        "{error}"
    );
    // A folder deleted by hand needs a prune first.
    fs::remove_dir_all(&detached).unwrap();
    let error = refused.execute(&clean, &cancel, &mut ignore).unwrap_err();
    assert!(
        error.to_string().contains("git worktree prune failed"),
        "{error}"
    );
    fs::remove_dir_all(&home).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(done.status.success(), "{args:?}: {done:?}");
}

#[test]
fn a_prunable_git_entry_is_missing_even_if_its_directory_still_exists() {
    let home = scratch("prunable-metadata");
    let repo = home.join("repo");
    fs::create_dir(&repo).expect("create a temporary repository");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    let directory = home.join("swept");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "swept",
            directory.to_str().expect("fixture path is text"),
        ],
    );
    fs::remove_file(directory.join(".git")).expect("disconnect the linked checkout");
    write(&directory.join("personal-file"), "still on disk");
    let bin = tools(&home, "");
    let backend = projects(&home, &bin, vec![repo.clone()], 7);
    let cancel = Cancellation::default();
    let list = backend
        .git(&repo, &["worktree", "list", "--porcelain"], &cancel)
        .expect("read Git's own worktree state");
    assert!(
        list.lines().any(|line| line.starts_with("prunable ")),
        "{list}"
    );
    let eligible = backend.worktrees(&repo, SystemTime::now(), &cancel);
    assert_eq!(eligible.len(), 1);
    assert_eq!(eligible[0].path, directory);
    assert!(eligible[0].missing);
    assert!(directory.join("personal-file").is_file());
    fs::remove_dir_all(home).expect("remove only the fixture repository");
}

#[test]
fn only_finished_untouched_worktrees_are_offered_and_removed() {
    let home = scratch("worktrees");
    let repo = home.join("repo");
    write(&repo.join("README"), "hi");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "first"]);
    let trees = home.join(".trees");
    let tree = |name: &str| trees.join(name);
    for name in ["merged", "ahead", "dirty", "locked", "gone", "fresh"] {
        let path = tree(name).display().to_string();
        git(&repo, &["worktree", "add", "--quiet", "-b", name, &path]);
    }
    // Work that isn't on main yet.
    write(&tree("ahead").join("new"), "work");
    git(&tree("ahead"), &["add", "."]);
    git(&tree("ahead"), &["commit", "--quiet", "-m", "wip"]);
    write(&tree("dirty").join("draft"), "unsaved");
    git(
        &repo,
        &["worktree", "lock", &tree("locked").display().to_string()],
    );
    age_files(&home, 30);
    // Deleted by hand, and one still in use.
    fs::remove_dir_all(tree("gone")).unwrap();
    write(&tree("fresh").join("README"), "edited today");
    git(&tree("fresh"), &["commit", "--quiet", "-am", "today"]);
    git(&repo, &["merge", "--quiet", "--ff-only", "fresh"]);
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![home.clone()], 7);
    let cancel = Cancellation::default();
    let items = backend.cleanup(&cancel).unwrap();
    let key = format!("worktrees:{}", repo.display());
    let item = items
        .iter()
        .find(|item| item.id.key == key)
        .expect("worktrees");
    assert_eq!(item.kind, CleanupKind::Worktree);
    assert_eq!(item.title, "repo worktrees");
    assert_eq!(item.summary, "2 finished worktrees");
    assert_eq!(
        item.preview,
        "Removes these worktrees. Their branches stay, so you can check them out again.\n~/.trees/gone (folder already gone)\n~/.trees/merged (merged)"
    );
    assert!(item.bytes.unwrap() > 0);
    assert_eq!(&backend.cleanup_plan(&item.id, &cancel).unwrap(), item);
    // The same repository through `..` is not a folder the settings name.
    let roundabout = CleanupId {
        backend: "projects".into(),
        key: format!("worktrees:{}/../repo", repo.display()),
    };
    assert_eq!(
        backend.cleanup_plan(&roundabout, &cancel),
        Err(EngineError::NotFound)
    );
    backend
        .execute(&Operation::Clean(item.id.clone()), &cancel, &mut |_| {})
        .unwrap();
    assert!(!tree("merged").exists());
    for name in ["ahead", "dirty", "locked", "fresh"] {
        assert!(tree(name).exists(), "{name}");
    }
    let list = Command::new("git")
        .args(["worktree", "list", "--porcelain"])
        .current_dir(&repo)
        .output()
        .unwrap();
    let list = String::from_utf8(list.stdout).unwrap();
    assert!(
        !list.contains("/gone") && !list.contains("/merged"),
        "{list}"
    );
    // The branch stays.
    git(
        &repo,
        &["rev-parse", "--verify", "--quiet", "refs/heads/merged"],
    );
    // Nothing left to offer for the repository.
    assert!(matches!(
        backend.cleanup_plan(&item.id, &cancel),
        Err(EngineError::NotFound)
    ));
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_worktree_whose_remote_branch_was_deleted_counts_as_finished() {
    let home = scratch("gone-upstream");
    let origin = home.join("origin.git");
    let repo = home.join("repo");
    fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--quiet", "--bare", "-b", "main"]);
    write(&repo.join("README"), "hi");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "first"]);
    git(
        &repo,
        &["remote", "add", "origin", &origin.display().to_string()],
    );
    git(&repo, &["push", "--quiet", "-u", "origin", "main"]);
    git(&repo, &["remote", "set-head", "origin", "main"]);
    let squashed = home.join(".trees/squashed");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "squashed",
            &squashed.display().to_string(),
        ],
    );
    write(&squashed.join("feature"), "done");
    git(&squashed, &["add", "."]);
    git(&squashed, &["commit", "--quiet", "-m", "feature"]);
    git(&squashed, &["push", "--quiet", "-u", "origin", "squashed"]);
    // Merged with a squash on the server, which deletes the branch.
    git(&origin, &["branch", "-D", "squashed"]);
    git(&repo, &["fetch", "--quiet", "--prune"]);
    age_files(&home, 30);
    let bin = tools(&home, "");
    let mut backend = projects(&home, &bin, vec![repo.clone()], 7);
    let items = backend.cleanup(&Cancellation::default()).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert!(items[0].preview.ends_with("~/.trees/squashed (squashed)"));
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn worktree_protection_checks_real_git_files_and_removal_for_every_choice() {
    // Exhaust the local-file states for each policy, using real repositories.
    for (policy_index, protection) in WorktreeProtection::ALL.into_iter().enumerate() {
        for state in 0..6 {
            let home = scratch(&format!("protection-{policy_index}-{state}"));
            let repo = home.join("repo");
            write(&repo.join("tracked"), "original");
            write(&repo.join(".gitignore"), ".env\nignored/\n");
            git(&repo, &["init", "--quiet", "-b", "main"]);
            git(&repo, &["add", "."]);
            git(&repo, &["commit", "--quiet", "-m", "fixture"]);
            let tree = home.join(".trees/finished");
            git(
                &repo,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    "finished",
                    tree.to_str().unwrap(),
                ],
            );
            match state {
                0 => {}
                1 => write(&tree.join(".env"), "fake config"),
                2 => write(&tree.join("draft"), "untracked"),
                3 => write(&tree.join("tracked"), "edited"),
                4 => {
                    write(&tree.join("tracked"), "staged");
                    git(&tree, &["add", "tracked"]);
                }
                _ => {
                    fs::remove_file(tree.join("tracked")).unwrap();
                }
            }
            age_files(&home, 30);
            let bin = tools(&home, "");
            let mut backend = projects(&home, &bin, vec![repo.clone()], 7);
            backend.settings.as_mut().unwrap().worktree_protection = protection;
            let cancel = Cancellation::default();
            let items = backend.cleanup(&cancel).unwrap();
            let allowed = state == 0
                || (state == 1 && protection != WorktreeProtection::AnyLocalFiles)
                || (state == 2 && protection == WorktreeProtection::EditedTrackedFiles);
            assert_eq!(!items.is_empty(), allowed, "{protection:?}, state {state}");
            if let Some(item) = items.first() {
                backend
                    .execute(&Operation::Clean(item.id.clone()), &cancel, &mut |_| {})
                    .unwrap();
                assert!(!tree.exists(), "{protection:?}, state {state}");
                git(&repo, &["rev-parse", "--verify", "refs/heads/finished"]);
            } else {
                assert!(tree.exists());
            }
            fs::remove_dir_all(home).unwrap();
        }
    }
}

/// A repository whose `lib` submodule is checked out in the finished
/// worktree it returns. Like a real one, the submodule's history lives
/// under the worktree's Git folder.
fn with_submodule(home: &Path) -> (PathBuf, PathBuf) {
    let lib = home.join("lib");
    write(&lib.join("code"), "lib");
    write(&lib.join(".gitignore"), "ignored\n");
    git(&lib, &["init", "--quiet", "-b", "main"]);
    git(&lib, &["add", "."]);
    git(&lib, &["commit", "--quiet", "-m", "lib"]);
    let repo = home.join("repo");
    write(&repo.join("README"), "hi");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    let url = lib.display().to_string();
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "--quiet",
            &url,
            "lib",
        ],
    );
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "first"]);
    let tree = home.join(".trees/finished");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "finished",
            tree.to_str().unwrap(),
        ],
    );
    git(
        &tree,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--quiet",
        ],
    );
    (repo, tree)
}

#[test]
fn worktrees_with_submodules_go_unless_the_submodule_has_something_to_keep() {
    for (policy_index, protection) in WorktreeProtection::ALL.into_iter().enumerate() {
        for state in 0..5 {
            let home = scratch(&format!("submodule-{policy_index}-{state}"));
            let (repo, tree) = with_submodule(&home);
            let lib = tree.join("lib");
            match state {
                0 => {}
                1 => write(&lib.join("draft"), "untracked"),
                2 => write(&lib.join("ignored"), "built"),
                // Two stashes: the older one lives only in the reflog.
                3 => {
                    for change in ["first", "second"] {
                        write(&lib.join("code"), change);
                        git(&lib, &["stash", "--quiet"]);
                    }
                }
                // Merged, but the submodule commit is nowhere else.
                _ => {
                    write(&lib.join("code"), "only here");
                    git(&lib, &["commit", "--quiet", "-am", "local"]);
                    git(&tree, &["commit", "--quiet", "-am", "bump lib"]);
                    git(&repo, &["merge", "--quiet", "--ff-only", "finished"]);
                }
            }
            age_files(&home, 30);
            let bin = tools(&home, "");
            let mut backend = projects(&home, &bin, vec![repo.clone()], 7);
            backend.settings.as_mut().unwrap().worktree_protection = protection;
            let cancel = Cancellation::default();
            let items = backend.cleanup(&cancel).unwrap();
            let allowed = state == 0
                || (state == 1 && protection == WorktreeProtection::EditedTrackedFiles)
                || (state == 2 && protection != WorktreeProtection::AnyLocalFiles);
            assert_eq!(!items.is_empty(), allowed, "{protection:?}, state {state}");
            if let Some(item) = items.first() {
                backend
                    .execute(&Operation::Clean(item.id.clone()), &cancel, &mut |_| {})
                    .unwrap();
                assert!(!tree.exists(), "{protection:?}, state {state}");
                git(&repo, &["rev-parse", "--verify", "refs/heads/finished"]);
            } else {
                assert!(lib.join("code").exists());
            }
            fs::remove_dir_all(home).unwrap();
        }
    }
}

/// Swaps the `git` the backend finds for one that runs `rules` first.
/// A rule sees Git's arguments: `$2` is the folder, `$3` the command.
fn git_with_rules(bin: &Path, rules: &str) {
    let real = Host::current().resolve("git").unwrap().expect("git");
    let _ = fs::remove_file(bin.join("git"));
    crate::test_support::write_executable(
        bin.join("git"),
        format!("#!/bin/sh\n{rules}\nexec '{}' \"$@\"\n", real.display()),
    )
    .unwrap();
}

#[test]
fn a_worktree_stays_when_git_cant_check_it_or_its_submodules() {
    let rules = [
        // The worktree's own status.
        "if [ \"$3\" = status ]; then case \"$2\" in */finished) exit 1;; esac; fi",
        // Listing its submodules.
        "if [ \"$3\" = ls-files ]; then exit 1; fi",
        // A submodule Git listed under a name that isn't valid text.
        "if [ \"$3\" = ls-files ]; then printf '160000 0000000000000000000000000000000000000000 0\\tbad\\377\\0'; exit 0; fi",
        // Each of the three looks inside a submodule.
        "if [ \"$3\" = status ]; then case \"$2\" in */lib) exit 1;; esac; fi",
        "if [ \"$3\" = rev-list ]; then case \"$2\" in */lib) exit 1;; esac; fi",
        "if [ \"$3\" = stash ]; then case \"$2\" in */lib) exit 1;; esac; fi",
    ];
    for (index, rule) in rules.into_iter().enumerate() {
        let home = scratch(&format!("unchecked-{index}"));
        let (repo, tree) = with_submodule(&home);
        age_files(&home, 30);
        let bin = tools(&home, "");
        git_with_rules(&bin, rule);
        let mut backend = projects(&home, &bin, vec![repo], 7);
        let items = backend.cleanup(&Cancellation::default()).unwrap();
        assert!(items.is_empty(), "rule {index}: {items:?}");
        assert!(tree.join("lib/code").exists());
        fs::remove_dir_all(home).unwrap();
    }
}

#[test]
fn a_worktree_that_stops_being_checkable_after_the_plan_stays_and_says_why() {
    let home = scratch("unchecked-later");
    let repo = home.join("repo");
    write(&repo.join("tracked"), "original");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "fixture"]);
    let tree = home.join(".trees/a");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "a",
            tree.to_str().unwrap(),
        ],
    );
    age_files(&home, 30);
    let bin = tools(&home, "");
    // Its fourth status check fails: after the look, the plan and the list.
    git_with_rules(
        &bin,
        // The PATH holds only this folder, so count with the shell's own.
        "if [ \"$3\" = status ]; then n=0; while [ -e \"$0.$n\" ]; do n=$((n+1)); done; : > \"$0.$n\"; if [ $n = 3 ]; then echo 'fatal: gone' >&2; exit 1; fi; fi",
    );
    let mut backend = projects(&home, &bin, vec![repo], 7);
    let cancel = Cancellation::default();
    let item = backend.cleanup(&cancel).unwrap().remove(0);
    let error = backend
        .execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Couldn't remove ~/.trees/a: Git couldn't check it"
    );
    assert!(tree.join("tracked").exists());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_file_saved_after_the_check_keeps_the_worktree_from_a_forced_removal() {
    let home = scratch("saved-later");
    let repo = home.join("repo");
    write(&repo.join("tracked"), "original");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "fixture"]);
    let tree = home.join(".trees/a");
    let path = tree.display().to_string();
    git(&repo, &["worktree", "add", "--quiet", "-b", "a", &path]);
    age_files(&home, 30);
    // The user saves a file right as the plain removal starts, so Git
    // refuses it for a reason PkgDeck didn't see.
    let bin = tools(&home, "");
    let real = Host::current().resolve("git").unwrap().expect("git");
    fs::remove_file(bin.join("git")).unwrap();
    crate::test_support::write_executable(
        bin.join("git"),
        format!(
            "#!/bin/sh\nif [ \"$3 $4\" = 'worktree remove' ] && [ \"$5\" != --force ]; then echo saved >> \"$5/tracked\"; fi\nexec '{}' \"$@\"\n",
            real.display()
        ),
    )
    .unwrap();
    let mut backend = projects(&home, &bin, vec![repo], 7);
    let cancel = Cancellation::default();
    let item = backend.cleanup(&cancel).unwrap().remove(0);
    let error = backend
        .execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(error
        .to_string()
        .starts_with("Couldn't remove ~/.trees/a: "));
    assert_eq!(
        fs::read_to_string(tree.join("tracked")).unwrap(),
        "originalsaved\n"
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_worktree_git_keeps_says_why_and_the_rest_still_go() {
    let home = scratch("partial");
    let repo = home.join("repo");
    write(&repo.join("tracked"), "original");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "fixture"]);
    let tree = |name: &str| home.join(".trees").join(name);
    for name in ["a", "b", "c"] {
        let path = tree(name).display().to_string();
        git(&repo, &["worktree", "add", "--quiet", "-b", name, &path]);
    }
    age_files(&home, 30);
    // Git refuses `b` for a reason of its own, even forced.
    let bin = tools(&home, "");
    let real = Host::current().resolve("git").unwrap().expect("git");
    fs::remove_file(bin.join("git")).unwrap();
    crate::test_support::write_executable(
        bin.join("git"),
        format!(
            "#!/bin/sh\ncase \"$3 $*\" in worktree*/.trees/b) echo 'error: noise' >&2; echo 'fatal: b is busy' >&2; echo \"use 'remove -f -f' to override\" >&2; exit 1 ;; esac\nexec '{}' \"$@\"\n",
            real.display()
        ),
    )
    .unwrap();
    let mut backend = projects(&home, &bin, vec![repo.clone()], 7);
    let cancel = Cancellation::default();
    let item = backend.cleanup(&cancel).unwrap().remove(0);
    assert_eq!(item.summary, "3 finished worktrees");
    let error = backend
        .execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
        .unwrap_err();
    assert_eq!(error.to_string(), "Couldn't remove ~/.trees/b: b is busy");
    assert!(!tree("a").exists() && !tree("c").exists());
    assert!(tree("b").join("tracked").exists());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn changed_settings_and_new_edits_are_checked_before_worktree_removal() {
    let home = scratch("settings-recheck");
    let repo = home.join("repo");
    write(&repo.join("tracked"), "original");
    write(&repo.join(".gitignore"), ".env\n");
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "-m", "fixture"]);
    let tree = home.join(".trees/finished");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "finished",
            tree.to_str().unwrap(),
        ],
    );
    write(&tree.join(".env"), "fake config");
    age_files(&home, 30);
    let bin = tools(&home, "");
    let host = host(&home, &bin, &[]);
    let mut settings = ProjectSettings {
        folders: vec![repo.clone()],
        ..ProjectSettings::default()
    };
    settings.save(&host).unwrap();
    let mut backend = Projects::new(host.clone());
    let cancel = Cancellation::default();
    assert!(backend.cleanup(&cancel).unwrap().is_empty());
    settings.worktree_protection = WorktreeProtection::UncommittedChanges;
    settings.save(&host).unwrap();
    let item = backend.cleanup(&cancel).unwrap().remove(0);
    write(&tree.join("tracked"), "new edit");
    assert!(backend
        .execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
        .is_err());
    assert_eq!(
        fs::read_to_string(tree.join("tracked")).unwrap(),
        "new edit"
    );
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn hidden_folders_and_folders_too_deep_are_not_looked_into() {
    let home = scratch("depth");
    let nested = |start: &str, levels: usize| {
        (0..levels).fold(home.join(start), |path, level| {
            path.join(format!("level{level}"))
        })
    };
    // The folder the scan starts in is level 0.
    let deepest = nested("code", MAX_DEPTH);
    let too_deep = nested("far", MAX_DEPTH + 1);
    let hidden = home.join("code/.hidden/app");
    for project in [&deepest, &too_deep, &hidden] {
        write(&project.join("Cargo.toml"), "");
        write(&project.join("target/x"), "built");
    }
    age_files(&home, 30);
    let bin = tools(&home, "");
    let cancel = Cancellation::default();
    for mac in [false, true] {
        let mut backend =
            projects(&home, &bin, vec![home.join("code"), home.join("far")], 7).with_mac_rules(mac);
        assert_eq!(
            keys(&backend.cleanup(&cancel).unwrap()),
            vec![format!("build:{}", deepest.display())]
        );
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn without_the_mac_rules_home_folders_and_app_bundles_are_ordinary_folders() {
    let parent = scratch("plain-rules");
    let home = parent.join("home");
    let roots = [
        home.join("Desktop/project"),
        home.join("Documents/project"),
        home.join("Downloads/project"),
        home.join("Example.app/Contents/Resources"),
        home.join("code/project"),
    ];
    for root in &roots {
        write(&root.join("package.json"), "{}");
        write(&root.join("node_modules/data"), "fixture");
    }
    age_files(&parent, 30);
    let bin = tools(&home, "");
    let cancel = Cancellation::default();
    let expected: Vec<String> = roots
        .iter()
        .map(|root| format!("build:{}", root.display()))
        .collect();
    let mut plain = projects(&home, &bin, vec![home.clone()], 7).with_mac_rules(false);
    let sorted = |items: &[CleanupItem]| {
        let mut keys = keys(items);
        keys.sort();
        keys
    };
    let items = plain.cleanup(&cancel).unwrap();
    assert_eq!(sorted(&items), expected);
    for item in &items {
        assert_eq!(&plain.cleanup_plan(&item.id, &cancel).unwrap(), item);
    }
    // The same folders under the macOS rules: only the ordinary one.
    let mut mac = mac_projects(&home, &bin, vec![home.clone()], 7);
    assert_eq!(sorted(&mac.cleanup(&cancel).unwrap()), expected[4..]);
    // A new backend follows the rules of the system it runs on.
    let native = Projects::new(host(&home, &bin, &[]));
    assert_eq!(native.mac, cfg!(target_os = "macos"));
    let in_bundle = CleanupId {
        backend: "projects".into(),
        key: expected[3].clone(),
    };
    plain
        .execute(&Operation::Clean(in_bundle), &cancel, &mut |_| {})
        .unwrap();
    assert!(!roots[3].join("node_modules").exists());
    assert!(roots[3].join("package.json").exists());
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn broad_mac_scans_skip_protected_folders_but_selected_roots_work() {
    let parent = scratch("mac-protected");
    let home = parent.join("home");
    for folder in ["Desktop", "Documents", "Downloads", "code", "Library"] {
        write(&home.join(folder).join("project/package.json"), "{}");
        write(&home.join(folder).join("project/node_modules/data"), "keep");
    }
    age_files(&parent, 30);
    let bin = tools(&home, "");
    let cancel = Cancellation::default();
    let alias = parent.join("alias");
    std::os::unix::fs::symlink(&home, &alias).unwrap();
    // Starting above the home folder must also respect the boundary.
    for root in [&home, &parent, &alias] {
        let mut backend = mac_projects(&home, &bin, vec![root.clone()], 7);
        let expected_home = if root == &alias { &alias } else { &home };
        assert_eq!(
            keys(&backend.cleanup(&cancel).unwrap()),
            vec![format!(
                "build:{}",
                expected_home.join("code/project").display()
            )]
        );
        for folder in ["Desktop", "Documents", "Downloads"] {
            let id = CleanupId {
                backend: "projects".into(),
                key: format!(
                    "build:{}",
                    expected_home.join(folder).join("project").display()
                ),
            };
            assert!(matches!(
                backend.cleanup_plan(&id, &cancel),
                Err(EngineError::NotFound)
            ));
            assert!(matches!(
                backend.execute(&Operation::Clean(id), &cancel, &mut |_| {}),
                Err(EngineError::NotFound)
            ));
            assert!(home.join(folder).join("project/node_modules/data").exists());
        }
    }
    let invalid = home.join("code/..");
    let mut backend = mac_projects(&home, &bin, vec![invalid.clone()], 7);
    assert!(backend.cleanup(&cancel).unwrap().is_empty());
    let settings = ProjectSettings {
        folders: vec![invalid],
        ..ProjectSettings::default()
    };
    let host = host(&home, &bin, &[]);
    settings.save(&host).unwrap();
    assert!(ProjectSettings::load(&host).folders.is_empty());
    for folder in ["Desktop", "Documents", "Downloads"] {
        let root = home.join(folder);
        let mut backend = mac_projects(&home, &bin, vec![root.clone()], 7);
        let items = backend.cleanup(&cancel).unwrap();
        assert_eq!(
            keys(&items),
            vec![format!("build:{}", root.join("project").display())]
        );
        backend
            .execute(&Operation::Clean(items[0].id.clone()), &cancel, &mut |_| {})
            .unwrap();
        assert!(!root.join("project/node_modules").exists());
        assert!(root.join("project/package.json").exists());
    }
    assert!(home.join("Library/project/node_modules/data").exists());
    fs::remove_dir_all(parent).unwrap();
}

#[test]
fn mac_protected_names_inside_normal_project_folders_are_still_scanned() {
    let home = scratch("mac-nested-names");
    for name in ["Desktop", "Documents", "Downloads"] {
        write(
            &home.join("code").join(name).join("project/package.json"),
            "{}",
        );
        write(
            &home
                .join("code")
                .join(name)
                .join("project/node_modules/data"),
            "fixture",
        );
    }
    age_files(&home, 30);
    let bin = tools(&home, "");
    let mut backend = mac_projects(&home, &bin, vec![home.clone()], 7);
    let cancel = Cancellation::default();
    let items = backend.cleanup(&cancel).unwrap();
    assert_eq!(items.len(), 3);
    for item in items {
        backend
            .execute(&Operation::Clean(item.id), &cancel, &mut |_| {})
            .unwrap();
    }
    for name in ["Desktop", "Documents", "Downloads"] {
        let project = home.join("code").join(name).join("project");
        assert!(!project.join("node_modules").exists());
        assert!(project.join("package.json").exists());
    }
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn mac_cleanup_keys_handle_missing_roots_projects_and_home() {
    let home = scratch("mac-missing-paths");
    let code = home.join("code");
    write(&code.join("project/package.json"), "{}");
    write(&code.join("project/node_modules/data"), "keep");
    age_files(&home, 30);
    let bin = tools(&home, "");
    let cancel = Cancellation::default();
    for root in [code.clone(), home.join("missing")] {
        let mut backend = mac_projects(&home, &bin, vec![root.clone()], 7);
        let id = CleanupId {
            backend: "projects".into(),
            key: format!("build:{}", root.join("missing-project").display()),
        };
        assert!(matches!(
            backend.cleanup_plan(&id, &cancel),
            Err(EngineError::NotFound)
        ));
        assert!(matches!(
            backend.execute(&Operation::Clean(id), &cancel, &mut |_| {}),
            Err(EngineError::NotFound)
        ));
    }
    for absent_home in [None, Some(home.join("missing-home"))] {
        let mut env = BTreeMap::from([("PATH".into(), bin.as_os_str().to_owned())]);
        if let Some(home) = absent_home {
            env.insert("HOME".into(), home.into_os_string());
        }
        let mut backend = Projects::new(Host::new(Runtime::Native, env))
            .with_mac_rules(true)
            .with_settings(ProjectSettings {
                folders: vec![code.clone()],
                hours: DEFAULT_HOURS,
                ..ProjectSettings::default()
            });
        let items = backend.cleanup(&cancel).unwrap();
        assert_eq!(items.len(), 1);
        assert!(backend.cleanup_plan(&items[0].id, &cancel).is_ok());
    }
    assert!(code.join("project/node_modules/data").exists());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn bundle_path_rule_holds_for_generated_case_and_depth_variants() {
    for casing in 0..8 {
        let extension: String = "app"
            .chars()
            .enumerate()
            .map(|(index, letter)| {
                if casing & (1 << index) == 0 {
                    letter
                } else {
                    letter.to_ascii_uppercase()
                }
            })
            .collect();
        for depth in 0..=MAX_DEPTH {
            let mut path = PathBuf::from(format!("/fixtures/Example.{extension}"));
            for index in 0..depth {
                path.push(format!("folder{index}"));
            }
            assert!(in_app_bundle(&path));
            // Similar names and substrings are ordinary project folders.
            assert!(!in_app_bundle(&PathBuf::from(format!(
                "/fixtures/Example.{extension}-source/folder{depth}"
            ))));
        }
    }
}

#[test]
fn mac_app_dependencies_are_never_offered_for_project_cleanup() {
    let home = scratch("mac-apps");
    let app = home.join("Applications/Example.app");
    write(&app.join("Contents/Resources/package.json"), "{}");
    write(&app.join("Contents/Resources/node_modules/data"), "keep");
    age_files(&home, 30);
    let bin = tools(&home, "");
    let cancel = Cancellation::default();
    let alias = home.join("app-alias");
    std::os::unix::fs::symlink(app.join("Contents/Resources"), &alias).unwrap();
    for root in [
        home.clone(),
        app.clone(),
        home.join("Applications"),
        app.join("Contents/Resources"),
        alias,
    ] {
        let mut backend = mac_projects(&home, &bin, vec![root], 7);
        assert!(backend.cleanup(&cancel).unwrap().is_empty());
    }
    assert!(app.join("Contents/Resources/node_modules/data").exists());
    fs::remove_dir_all(home).unwrap();
}

#[test]
fn settings_default_to_the_home_and_a_week_and_survive_bad_files() {
    let home = scratch("settings");
    let bin = home.join("bin");
    let host = host(&home, &bin, &[]);
    assert_eq!(
        ProjectSettings::load(&host),
        ProjectSettings {
            folders: vec![home.clone()],
            hours: 168,
            ..ProjectSettings::default()
        }
    );
    let path = ProjectSettings::path(&host).unwrap();
    assert_eq!(path, home.join(".config/pkgdeck/clean.json"));
    let saved = ProjectSettings {
        folders: vec![home.join("code"), PathBuf::from("/srv/projects")],
        hours: 6,
        worktree_protection: WorktreeProtection::UncommittedChanges,
    };
    saved.save(&host).unwrap();
    assert_eq!(ProjectSettings::load(&host), saved);
    // Hand edits: missing fields, relative folders, broken JSON.
    fs::write(&path, r#"{"folders": ["relative", "/abs"]}"#).unwrap();
    assert_eq!(
        ProjectSettings::load(&host),
        ProjectSettings {
            folders: vec![PathBuf::from("/abs")],
            hours: 168,
            ..ProjectSettings::default()
        }
    );
    // Settings saved in days keep their time.
    fs::write(&path, r#"{"folders": ["/abs"], "days": 3}"#).unwrap();
    assert_eq!(ProjectSettings::load(&host).hours, 72);
    fs::write(&path, r#"{"days": 3, "hours": 5}"#).unwrap();
    assert_eq!(ProjectSettings::load(&host).hours, 5);
    assert!(!String::from_utf8(serde_json::to_vec(&saved).unwrap())
        .unwrap()
        .contains("days"));
    fs::write(&path, "{").unwrap();
    assert_eq!(ProjectSettings::load(&host).hours, 168);
    // XDG_CONFIG_HOME wins when it's a real path.
    let config = home.join("xdg");
    let xdg = super::tests::host(&home, &bin, &[("XDG_CONFIG_HOME", &config)]);
    assert_eq!(
        ProjectSettings::path(&xdg).unwrap(),
        config.join("pkgdeck/clean.json")
    );
    let relative = super::tests::host(&home, &bin, &[("XDG_CONFIG_HOME", Path::new("xdg"))]);
    assert_eq!(ProjectSettings::path(&relative).unwrap(), path);
    // Without a home there is nowhere to keep them.
    let homeless = Host::new(
        Runtime::Native,
        BTreeMap::from([("PATH".into(), bin.into_os_string())]),
    );
    assert_eq!(ProjectSettings::path(&homeless), None);
    assert!(ProjectSettings::defaults(&homeless).folders.is_empty());
    assert!(saved.save(&homeless).is_err());
    // A file where the folder should be.
    fs::remove_dir_all(home.join(".config")).unwrap();
    fs::write(home.join(".config"), "").unwrap();
    assert!(saved.save(&host).is_err());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_folder_is_added_once() {
    let mut settings = ProjectSettings::default();
    settings.add_folder(PathBuf::from("/srv/projects"));
    settings.add_folder(PathBuf::from("/home/me/code"));
    settings.add_folder(PathBuf::from("/srv/projects"));
    assert_eq!(
        settings.folders,
        [
            PathBuf::from("/srv/projects"),
            PathBuf::from("/home/me/code")
        ]
    );
}

#[test]
fn protection_choices_have_the_promised_labels_and_file_rules() {
    assert_eq!(
        WorktreeProtection::ALL.map(WorktreeProtection::name),
        [
            "Always keep",
            "Keep if files are new or edited",
            "Keep only if files are edited"
        ]
    );
    assert_eq!(
        WorktreeProtection::ALL.map(WorktreeProtection::description),
        [
            "Safest. Keeps everything",
            "Loses ignored files, like .env",
            "Loses new and ignored files, like .env"
        ]
    );
}

#[test]
fn ages_read_in_rough_steps() {
    let now = SystemTime::now();
    let ago = |days: u64| age(now - Duration::from_secs(days * 86_400 + 60), now);
    assert_eq!(ago(0), "Unchanged for a few hours");
    assert_eq!(ago(1), "Unchanged for a few days");
    assert_eq!(ago(6), "Unchanged for a few days");
    assert_eq!(ago(7), "Unchanged for a week");
    assert_eq!(ago(21), "Unchanged for 3 weeks");
    assert_eq!(ago(59), "Unchanged for 8 weeks");
    assert_eq!(ago(60), "Unchanged for 2 months");
    assert_eq!(ago(729), "Unchanged for 24 months");
    assert_eq!(ago(730), "Unchanged for 2 years");
    assert_eq!(ago(400 * 3), "Unchanged for 3 years");
    assert_eq!(
        age(now + Duration::from_secs(60), now),
        "Unchanged for a few hours"
    );
}

#[test]
fn a_project_waits_only_for_builds_of_its_own_kind() {
    let home = scratch("kinds");
    let mixed = home.join("mixed");
    for file in [
        "Cargo.toml",
        "settings.gradle",
        "pom.xml",
        "go.mod",
        "App.csproj",
    ] {
        write(&mixed.join(file), "");
    }
    let flutter = home.join("flutter");
    write(&flutter.join("pubspec.yaml"), "");
    write(&home.join("swift/Package.swift"), "");
    use Toolchain::*;
    assert_eq!(builds_using([home.as_path()]), [Native]);
    assert_eq!(
        builds_using([mixed.as_path()]),
        [Rust, Gradle, Maven, Go, Dotnet, Native]
    );
    assert_eq!(
        builds_using([flutter.as_path(), home.join("swift").as_path()]),
        [Gradle, Apple, Native]
    );
    // A folder that is gone names nothing.
    assert_eq!(builds_using([home.join("missing").as_path()]), [Native]);
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_task_is_gone_when_every_folder_it_listed_is() {
    let home = scratch("gone");
    let bin = tools(&home, "");
    let backend = projects(&home, &bin, vec![home.join("code")], 7);
    let item = |kind, lines: &[String]| CleanupItem {
        id: CleanupId {
            backend: "projects".into(),
            key: "build:/x".into(),
        },
        kind,
        title: String::new(),
        summary: String::new(),
        preview: format!("Deletes these folders.\n{}", lines.join("\n")),
        bytes: None,
        restorable: false,
    };
    write(&home.join("code/app/target/x"), "built");
    let elsewhere = home.join("elsewhere/out");
    let builds = |lines: &[String]| item(CleanupKind::BuildFiles, lines);
    assert!(backend.cleanup_gone(&builds(&["~/code/app/node_modules".into()])));
    assert!(backend.cleanup_gone(&builds(&[elsewhere.display().to_string()])));
    assert!(!backend.cleanup_gone(&builds(&[
        "~/code/app/node_modules".into(),
        "~/code/app/target".into()
    ])));
    fs::create_dir_all(&elsewhere).unwrap();
    assert!(!backend.cleanup_gone(&builds(&[elsewhere.display().to_string()])));
    // A worktree line names its branch or says it was gone already.
    let trees = |lines: &[String]| item(CleanupKind::Worktree, lines);
    assert!(backend.cleanup_gone(&trees(&[
        "~/.trees/done (feature)".into(),
        "~/.trees/lost (folder already gone)".into(),
        "~/.trees/detached".into(),
    ])));
    write(&home.join(".trees/done/README"), "hi");
    assert!(!backend.cleanup_gone(&trees(&["~/.trees/done (feature)".into()])));
    // Without a home, a path is read as written.
    let homeless = Projects::new(Host::new(Runtime::Native, BTreeMap::new()));
    assert!(homeless.cleanup_gone(&trees(&["~/.trees/done (feature)".into()])));
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn swift_build_folders_cache_roots_and_nameless_paths() {
    let mut swift = std::collections::BTreeSet::new();
    assert!(!build_folder(".build", &swift));
    swift.insert("Package.swift".into());
    assert!(build_folder(".build", &swift));

    let home = scratch("named");
    let bin = tools(&home, "");
    let cache = home.join("xdg-cache");
    let rooted = host(&home, &bin, &[("XDG_CACHE_HOME", cache.as_path())]);
    #[cfg(target_os = "macos")]
    let expected = home.join("Library/Caches");
    #[cfg(not(target_os = "macos"))]
    let expected = cache.clone();
    assert_eq!(cache_root(&rooted), Some(expected));

    fs::create_dir_all(home.join("code")).unwrap();
    let backend = Projects::new(rooted);
    let cancel = Cancellation::default();
    let item = backend
        .build_item(
            &Project {
                root: PathBuf::from("/"),
                repository: false,
                folders: vec![home.join("code")],
                newest: SystemTime::UNIX_EPOCH,
            },
            SystemTime::now(),
            &cancel,
        )
        .unwrap();
    assert_eq!(item.title, "/ build files");
    let tree = backend
        .worktree_item(
            Path::new("/"),
            &[Worktree {
                path: home.join("wt"),
                missing: true,
                branch: None,
            }],
            &cancel,
        )
        .unwrap();
    assert_eq!(tree.title, "/ worktrees");

    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert!(backend.git_run(&home, &["status"], &cancelled).is_err());

    let git = bin.join("git");
    fs::remove_file(&git).unwrap();
    crate::test_support::write_executable(&git, "#!/bin/sh\nprintf '160000 abc 0\tmissing'\n")
        .unwrap();
    assert!(backend.submodules(&home, &cancel).unwrap().is_empty());
    fs::remove_dir_all(&home).unwrap();
}

#[test]
fn a_folder_on_another_disk_is_left_and_a_missing_build_has_no_time() {
    let root = scratch("other-disk");
    fs::create_dir_all(root.join("child")).unwrap();
    fs::write(root.join("note"), b"x").unwrap();
    let cancel = Cancellation::default();
    let mut walk = Walk {
        cancel: &cancel,
        home: None,
        mac: false,
        device: u64::MAX,
        projects: vec![],
    };
    walk.visit(&root, 0, None);
    assert!(walk.projects.is_empty());
    assert_eq!(last_build(&root.join("missing")), SystemTime::UNIX_EPOCH);
    fs::remove_dir_all(root).unwrap();
}
