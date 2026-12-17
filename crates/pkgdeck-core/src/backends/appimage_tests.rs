use super::*;

fn type2(path: &Path) {
    let mut header = [0_u8; 64];
    header[..4].copy_from_slice(b"\x7fELF");
    header[4] = 2;
    header[5] = 1;
    header[6] = 1;
    header[8..11].copy_from_slice(b"AI\x02");
    header[18..20].copy_from_slice(&62_u16.to_le_bytes());
    header[20..24].copy_from_slice(&1_u32.to_le_bytes());
    header[52..54].copy_from_slice(&64_u16.to_le_bytes());
    fs::write(path, header).unwrap();
}

fn ignore(_: Progress) {}

#[cfg(target_os = "linux")]
fn appimage_with(
    path: &Path,
    compressor: backhand::compression::Compressor,
    files: &[(&str, &[u8])],
) {
    appimage_contents::fixture::squash(path, compressor, files, &[(".DirIcon", "demo.png")], &[]);
}

#[cfg(target_os = "linux")]
const DEMO_ENTRY: &[u8] = b"[Desktop Entry]\nType=Application\nName=Demo App\nComment=Does demo things\nIcon=demo\nExec=AppRun --no-sandbox %U\nCategories=Game;\nStartupWMClass=demo-app\nX-AppImage-Version=2.0\n\n[Desktop Action New]\nName=Wrong\n";
#[cfg(target_os = "linux")]
const DEMO_PNG: &[u8] = b"\x89PNG\r\n\x1a\ndemo icon";

#[test]
#[cfg(target_os = "linux")]
fn reads_name_version_icon_and_arguments_from_inside_the_appimage() {
    use backhand::compression::Compressor;
    let base = test_base("contents");
    for (index, compressor) in [Compressor::Gzip, Compressor::Xz, Compressor::Zstd]
        .into_iter()
        .enumerate()
    {
        let path = base.join(format!("demo-{index}.AppImage"));
        appimage_with(
            &path,
            compressor,
            &[("demo.desktop", DEMO_ENTRY), ("demo.png", DEMO_PNG)],
        );
        let contents = appimage_contents::read(&path).unwrap();
        assert_eq!(contents.name.as_deref(), Some("Demo App"));
        assert_eq!(contents.comment.as_deref(), Some("Does demo things"));
        assert_eq!(contents.version.as_deref(), Some("2.0"));
        assert_eq!(contents.categories.as_deref(), Some("Game;"));
        assert_eq!(contents.startup_wm_class.as_deref(), Some("demo-app"));
        assert_eq!(contents.arguments.as_deref(), Some("--no-sandbox %U"));
        assert_eq!(
            contents
                .icon
                .as_ref()
                .map(|icon| (icon.bytes.as_slice(), icon.extension)),
            Some((DEMO_PNG, "png"))
        );
    }
    // Without a named icon, .DirIcon is used; without an entry, nothing.
    let bare = base.join("bare.AppImage");
    appimage_with(&bare, Compressor::Gzip, &[("demo.png", DEMO_PNG)]);
    let contents = appimage_contents::read(&bare).unwrap();
    assert_eq!(contents.name, None);
    assert_eq!(
        contents.icon.map(|icon| icon.bytes),
        Some(DEMO_PNG.to_vec())
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn contents_are_remembered_on_disk_without_the_icon_until_the_file_changes() {
    let base = test_base("remembered");
    let uid = rustix::process::getuid().as_raw();
    let root = base.join("data/pkgdeck/appimages");
    let backend = AppImage::new(root.clone(), base.join("data/applications"), uid);
    let path = base.join("demo.AppImage");
    appimage_with(
        &path,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", DEMO_ENTRY), ("demo.png", DEMO_PNG)],
    );
    // Just read: the icon comes along, but isn't kept.
    let read = backend.contents(&path);
    assert_eq!(read.name.as_deref(), Some("Demo App"));
    assert!(read.icon.is_some());
    let file = fs::read_to_string(root.with_file_name(CONTENTS_FILE)).unwrap();
    assert!(file.contains("Demo App"));
    assert!(!file.contains("demo icon"));
    assert!(backend.contents(&path).icon.is_none());

    // Another start reads the file, not the image: here the image is
    // garbage of the remembered size and time.
    let other = base.join("other.AppImage");
    fs::write(&other, b"not an image").unwrap();
    let metadata = fs::metadata(&other).unwrap();
    let key = (metadata.len(), metadata.mtime(), metadata.mtime_nsec());
    let remembered = Contents {
        name: Some("Remembered".into()),
        ..Contents::default()
    };
    backend.remember_contents(&other, key, &remembered);
    assert_eq!(backend.contents(&other).name.as_deref(), Some("Remembered"));
    // Changed since: read again, and garbage reads as nothing.
    let changed = base.join("changed.AppImage");
    fs::write(&changed, b"not an image either").unwrap();
    backend.remember_contents(&changed, (1, 0, 0), &remembered);
    assert_eq!(backend.contents(&changed).name, None);
    // Files that are gone are dropped the next time one is kept.
    fs::remove_file(&other).unwrap();
    backend.remember_contents(&path, (1, 0, 0), &remembered);
    let kept = backend.remembered_contents();
    assert!(!kept.contains_key(&other.display().to_string()));
    assert!(kept.contains_key(&path.display().to_string()));
    // A damaged file is the same as none.
    fs::write(root.with_file_name(CONTENTS_FILE), b"{").unwrap();
    assert!(backend.remembered_contents().is_empty());
    let _ = fs::remove_dir_all(&base);
}

#[test]
#[cfg(target_os = "linux")]
fn an_extra_copy_of_a_managed_appimage_is_cleaned_up_or_moved_in() {
    let base = test_base("extra");
    let uid = rustix::process::getuid().as_raw();
    let root = base.join("data/pkgdeck/appimages");
    let applications = base.join("data/applications");
    fs::create_dir_all(&applications).unwrap();
    let folder = base.join("AppImages");
    fs::create_dir_all(&folder).unwrap();
    let original = folder.join("demo.appimage");
    appimage_with(
        &original,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", DEMO_ENTRY), ("demo.png", DEMO_PNG)],
    );
    let mut backend = AppImage::new(root.clone(), applications.clone(), uid);
    let cancel = Cancellation::default();
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(backend.cleanup(&cancelled), Err(EngineError::Cancelled));
    // PkgDeck manages one copy; the file it came from has no menu entry.
    let preview = backend
        .search(original.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let digest = preview.id.reference.clone().unwrap();
    let architecture = preview.id.architecture.clone();
    backend
        .execute(&Operation::Install(preview.id), &cancel, &mut ignore)
        .unwrap();
    assert!(backend.cleanup(&cancel).unwrap().is_empty());
    // Another copy with its own menu entry is an extra one.
    let copy = folder.join("demo-copy.appimage");
    let entry = applications.join("demo-copy.desktop");
    let place_copy = || {
        fs::copy(&original, &copy).unwrap();
        fs::write(
            &entry,
            format!(
                "[Desktop Entry]\nName=Demo App\nExec=\"{}\" %U\n",
                copy.display()
            ),
        )
        .unwrap();
    };
    place_copy();
    let items = backend.cleanup(&cancel).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].kind, CleanupKind::DuplicateCopy);
    assert_eq!(items[0].title, "Extra copy of Demo App");
    // Only a copy that's still an extra one goes.
    let elsewhere = CleanupId {
        backend: "appimage".into(),
        key: base.join("elsewhere.appimage").display().to_string(),
    };
    assert_eq!(
        backend.execute(&Operation::Clean(elsewhere), &cancel, &mut ignore),
        Err(EngineError::NotFound)
    );
    backend
        .execute(&Operation::Clean(items[0].id.clone()), &cancel, &mut ignore)
        .unwrap();
    assert!(!copy.exists());
    assert!(!entry.exists());
    assert!(backend.cleanup(&cancel).unwrap().is_empty());
    // Managing a copy identical to the managed one retires that copy too.
    place_copy();
    let again = backend
        .search(copy.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    backend
        .execute(&Operation::Install(again.id), &cancel, &mut ignore)
        .unwrap();
    assert!(!copy.exists());
    assert!(!entry.exists());
    // Its page shows the file it starts from.
    let managed = backend.installed_id(&digest, &architecture);
    let file = backend.file(&managed).unwrap();
    assert!(file.managed);
    assert_eq!(file.path, root.join(&managed.name));
    assert_eq!(file.bytes, fs::metadata(&original).unwrap().len());
    assert!(file.modified > 0);
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn a_new_version_replaces_the_one_pkgdeck_already_has() {
    let base = test_base("new-version");
    let (mut backend, old, old_entry) = managed_demo(&base);
    let root = base.join("pkgdeck/appimages");
    let cancel = Cancellation::default();
    backend
        .set_launch_settings(&old, "--name Mine %U", &[("GREETING".into(), "hi".into())])
        .unwrap();
    backend.set_update_source(&old, "owner/demo").unwrap();
    // The next version, downloaded by hand: the same app, another file.
    let newer = base.join("demo-2.1.AppImage");
    let entry = String::from_utf8_lossy(DEMO_ENTRY).replace("Version=2.0", "Version=2.1");
    appimage_with(
        &newer,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", entry.as_bytes()), ("demo.png", DEMO_PNG)],
    );
    let preview = backend
        .search(newer.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let install = Operation::Install(preview.id.clone());
    let plan = backend.operation_plan(&install, &cancel).unwrap().unwrap();
    assert_eq!(plan.adopts, None);
    assert_eq!(
        plan.changes,
        vec![PlannedChange {
            action: PlannedAction::Remove,
            name: "Demo App".into(),
            installed_version: Some("2.0".into()),
            candidate_version: None,
        }]
    );
    assert!(plan
        .native_preview
        .starts_with("Replaces the Demo App PkgDeck already has at "));
    // Opened from a link, it was read when it was opened, so its review
    // says the same.
    let link = "https://example.invalid/demo-2.1.AppImage";
    let downloaded = PackageId {
        name: link.into(),
        reference: Some(format!(
            "artifact:appimage:{}::{link}",
            preview.id.reference.as_deref().unwrap()
        )),
        ..preview.id.clone()
    };
    let linked = backend
        .operation_plan(&Operation::Install(downloaded.clone()), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(linked.changes, plan.changes);
    let unread = PackageId {
        reference: Some(format!("artifact:appimage:{}::{link}", "0".repeat(64))),
        ..downloaded
    };
    assert_eq!(
        backend
            .operation_plan(&Operation::Install(unread), &cancel)
            .unwrap(),
        None
    );
    backend.execute(&install, &cancel, &mut ignore).unwrap();
    // Only the new one is left, started and updated like the old one.
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1, "{installed:?}");
    let new = &installed[0].id;
    assert_eq!(installed[0].installed_version.as_deref(), Some("2.1"));
    assert!(!root.join(&old.name).exists());
    assert!(!old_entry.exists());
    let settings = backend.launch_settings(new).unwrap();
    assert_eq!(settings.arguments, "--name Mine %U");
    assert_eq!(settings.environment, vec![("GREETING".into(), "hi".into())]);
    assert_eq!(
        backend.update_source(new).unwrap().github.as_deref(),
        Some("owner/demo")
    );
    assert!(backend.github_source(&old.name).is_none());
    // Another app, or the same name for another window, stays.
    let other = base.join("other.AppImage");
    let entry = String::from_utf8_lossy(DEMO_ENTRY).replace("demo-app", "demo-beta");
    appimage_with(
        &other,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", entry.as_bytes())],
    );
    let preview = backend
        .search(other.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let install = Operation::Install(preview.id);
    assert_eq!(backend.operation_plan(&install, &cancel).unwrap(), None);
    backend.execute(&install, &cancel, &mut ignore).unwrap();
    assert_eq!(backend.installed(&cancel).unwrap().len(), 2);
    assert!(backend.cleanup(&cancel).unwrap().is_empty());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn the_same_app_has_the_same_name_and_window_class() {
    let app = |name: Option<&str>, class: Option<&str>| Contents {
        name: name.map(Into::into),
        startup_wm_class: class.map(Into::into),
        ..Contents::default()
    };
    for (a, b, same) in [
        (
            app(Some("Zap Fast"), Some("zap")),
            app(Some("zap-fast"), Some("zap")),
            true,
        ),
        // One that names no window class is still the same app.
        (
            app(Some("ZapFast"), None),
            app(Some("ZapFast"), Some("zap")),
            true,
        ),
        (
            app(Some("ZapFast"), Some("zap")),
            app(Some("ZapFast"), Some("zap-beta")),
            false,
        ),
        (app(Some("ZapFast"), None), app(Some("Other"), None), false),
        (app(None, None), app(None, None), false),
        (app(Some(" "), None), app(Some("-"), None), false),
    ] {
        assert_eq!(AppImage::same_app(&a, &b), same, "{a:?} {b:?}");
    }
}

#[test]
#[cfg(target_os = "linux")]
fn older_copies_installed_before_replacing_existed_are_cleaned_up() {
    let base = test_base("older-copies");
    let (mut backend, old, old_entry) = managed_demo(&base);
    let root = base.join("pkgdeck/appimages");
    let cancel = Cancellation::default();
    // Put the old copy aside, so the newer one installs next to it, the
    // way PkgDeck used to.
    let aside = base.join("aside");
    fs::create_dir_all(&aside).unwrap();
    fs::rename(root.join(&old.name), aside.join("file")).unwrap();
    fs::rename(&old_entry, aside.join("entry")).unwrap();
    let newer = base.join("demo-2.1.AppImage");
    let entry = String::from_utf8_lossy(DEMO_ENTRY).replace("Version=2.0", "Version=2.1");
    appimage_with(
        &newer,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", entry.as_bytes())],
    );
    let preview = backend
        .search(newer.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    backend
        .execute(&Operation::Install(preview.id), &cancel, &mut ignore)
        .unwrap();
    fs::rename(aside.join("file"), root.join(&old.name)).unwrap();
    fs::rename(aside.join("entry"), &old_entry).unwrap();
    fs::File::options()
        .write(true)
        .open(root.join(&old.name))
        .unwrap()
        .set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
        .unwrap();
    assert_eq!(backend.installed(&cancel).unwrap().len(), 2);
    let items = backend.cleanup(&cancel).unwrap();
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0].kind, CleanupKind::DuplicateCopy);
    assert_eq!(items[0].title, "Older copy of Demo App");
    assert_eq!(items[0].id.key, old.name);
    backend
        .execute(&Operation::Clean(items[0].id.clone()), &cancel, &mut ignore)
        .unwrap();
    assert!(!root.join(&old.name).exists());
    assert!(!old_entry.exists());
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].installed_version.as_deref(), Some("2.1"));
    assert!(backend.cleanup(&cancel).unwrap().is_empty());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn appimage_files_run_where_they_are_without_installing() {
    let base = test_base("run-file");
    let uid = rustix::process::getuid().as_raw();
    let mut backend = AppImage::new(base.join("root"), base.join("applications"), uid);
    let file = base.join("Demo.AppImage");
    type2(&file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    backend.fuse2 = Some(true);
    let command = backend.run_command(&file, uid).unwrap();
    assert_eq!(command.program, file.display().to_string());
    assert!(command.arguments.is_empty() && command.environment.is_empty());
    // A newer runtime starts the usual way, with or without FUSE 2.
    backend.fuse2 = Some(false);
    assert!(backend
        .run_command(&file, uid)
        .unwrap()
        .environment
        .is_empty());
    // Allowed to run, as a file manager does, and nothing more.
    assert_eq!(mode(&file), 0o744);
    assert!(!base.join("root").exists());
    // An older runtime starts unpacked without FUSE 2.
    let mut bytes = fs::read(&file).unwrap();
    bytes.extend_from_slice(b"libfuse.so.2");
    crate::test_support::write_executable(&file, bytes).unwrap();
    backend.fuse2 = Some(false);
    assert_eq!(
        backend.run_command(&file, uid).unwrap().environment,
        [("APPIMAGE_EXTRACT_AND_RUN".to_owned(), "1".to_owned())]
    );
    // Someone else's file is left as it is.
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let error = backend.run_command(&file, uid + 1).unwrap_err().to_string();
    assert!(error.contains("isn't yours"), "{error}");
    assert_eq!(mode(&file), 0o644);
    // Only an AppImage, by its full path.
    assert!(backend
        .run_command(Path::new("Demo.AppImage"), uid)
        .is_err());
    let notes = base.join("notes.txt");
    fs::write(&notes, "not an AppImage").unwrap();
    assert!(backend.run_command(&notes, uid).is_err());
    assert!(backend
        .run_command(&base.join("missing.AppImage"), uid)
        .is_err());
    // A header alone isn't a program: Linux refuses to start it, and
    // the error says so. macOS hands it to a child that fails later.
    #[cfg(target_os = "linux")]
    {
        let error = backend.run_file(&file).unwrap_err().to_string();
        assert!(error.contains("couldn't start it"), "{error}");
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn appimages_that_need_fuse2_start_unpacked_without_it() {
    use std::io::{Seek, SeekFrom, Write};

    let base = test_base("fuse");
    let uid = rustix::process::getuid().as_raw();
    let root = base.join("data/pkgdeck/appimages");
    let applications = base.join("data/applications");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&applications).unwrap();
    let mut backend = AppImage::new(root.clone(), applications.clone(), uid);
    let id = backend.installed_id(&"ef".repeat(32), "x86_64");
    let file = root.join(&id.name);
    let record = base.join("record");
    // An older runtime names libfuse.so.2, which it loads to mount itself.
    crate::test_support::write_executable(
        &file,
        format!(
            "#!/bin/sh\n# libfuse.so.2\nprintf '%s\\n' \"$APPIMAGE_EXTRACT_AND_RUN\" > '{}'\n",
            record.display()
        ),
    )
    .unwrap();
    fs::write(
        applications.join(format!("pkgdeck-{}.desktop", &id.name[8..72])),
        format!(
            "[Desktop Entry]\nName=Old\nExec=\"{}\" %U\n",
            file.display()
        ),
    )
    .unwrap();
    let launch = |backend: &AppImage| {
        let _ = fs::remove_file(&record);
        backend.launch(&id).unwrap();
        (0..200)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                fs::read_to_string(&record)
                    .ok()
                    .filter(|text| text.ends_with('\n'))
            })
            .unwrap()
    };
    backend.fuse2 = Some(true);
    assert!(!backend.file(&id).unwrap().without_fuse);
    assert_eq!(launch(&backend), "\n");
    backend.fuse2 = Some(false);
    assert!(backend.file(&id).unwrap().without_fuse);
    assert_eq!(launch(&backend), "1\n");
    // This computer's own answer.
    backend.fuse2 = None;
    let here = AppImage::fuse2_under(Path::new("/"));
    assert_eq!(backend.file(&id).unwrap().without_fuse, !here);
    // A Flatpak looks in the host's system, not in its own runtime.
    assert_eq!(
        AppImage::system_root(crate::host::Runtime::Flatpak),
        Path::new("/run/host")
    );
    for runtime in [
        crate::host::Runtime::Native,
        crate::host::Runtime::AppImage,
        crate::host::Runtime::Snap,
    ] {
        assert_eq!(AppImage::system_root(runtime), Path::new("/"));
    }
    let host = base.join("host");
    assert!(!AppImage::fuse2_under(&host));
    let library = host.join("usr/lib64/libfuse.so.2");
    fs::create_dir_all(library.parent().unwrap()).unwrap();
    fs::write(&library, "").unwrap();
    assert!(AppImage::fuse2_under(&host));

    // Only the runtime at the front matters. A bundled library name
    // well inside the app's data must not force an unpacked launch.
    let modern = base.join("modern");
    let mut runtime = fs::File::create(&modern).expect("create a modern runtime fixture");
    runtime.set_len(1_048_576).expect("write the runtime");
    runtime.seek(SeekFrom::End(0)).expect("append app contents");
    runtime
        .write_all(b"libfuse.so.2")
        .expect("write the app contents");
    assert!(!AppImage::needs_fuse2(&modern));
    assert!(!AppImage::needs_fuse2(&base.join("missing")));
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn manage_moves_an_external_appimage_in_with_a_full_desktop_entry() {
    let base = test_base("manage");
    let uid = rustix::process::getuid().as_raw();
    let root = base.join("data/pkgdeck/appimages");
    let applications = base.join("data/applications");
    fs::create_dir_all(&applications).unwrap();
    let folder = base.join("AppImages");
    fs::create_dir_all(&folder).unwrap();
    let original = folder.join("demo.appimage");
    appimage_with(
        &original,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", DEMO_ENTRY), ("demo.png", DEMO_PNG)],
    );
    // Gear Lever style: two entries for one file, with a stale version,
    // and a variable someone set there, which carries over.
    for name in ["demo.desktop", "gearlever_demo.desktop"] {
        fs::write(
            applications.join(name),
            format!(
                "[Desktop Entry]\nName=Demo App\nExec=env DESKTOPINTEGRATION=1 \"{}\" --no-sandbox %U\nX-AppImage-Version=1.0\n",
                original.display()
            ),
        )
        .unwrap();
    }
    let mut backend = AppImage::new(root.clone(), applications.clone(), uid);
    let cancel = Cancellation::default();
    let external = backend.installed(&cancel).unwrap();
    assert_eq!(external.len(), 1);
    assert_eq!(external[0].installed_version.as_deref(), Some("2.0"));
    // What the app says it is; its page shows where the file is.
    assert_eq!(external[0].summary, "Does demo things");
    assert_eq!(external[0].adopt_with.as_deref(), Some("appimage"));

    let preview = backend
        .search(original.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    assert_eq!(preview.display_name, "Demo App");
    assert_eq!(preview.summary, "Does demo things");
    assert_eq!(preview.candidate_version.as_deref(), Some("2.0"));
    assert_eq!(preview.installed_version, None);
    let digest = preview.id.reference.clone().unwrap();
    let icon = base.join(format!("data/pkgdeck/appimage-icons/pkgdeck-{digest}.png"));
    assert_eq!(preview.icon.as_deref(), Some(icon.as_path()));

    assert_eq!(preview.adopt_with.as_deref(), Some("appimage"));
    let install = Operation::Install(preview.id);
    let plan = backend.operation_plan(&install, &cancel).unwrap().unwrap();
    assert_eq!(
        plan.adopts.as_deref(),
        Some(original.canonicalize().unwrap().as_path())
    );
    assert_eq!(plan.changes[0].name, "Demo App");
    assert_eq!(plan.changes[0].candidate_version.as_deref(), Some("2.0"));
    backend.execute(&install, &cancel, &mut ignore).unwrap();
    assert!(!original.exists());
    assert!(!applications.join("demo.desktop").exists());
    assert!(!applications.join("gearlever_demo.desktop").exists());
    let managed = root.join(format!("pkgdeck-{digest}.AppImage"));
    let entry = fs::read_to_string(applications.join(format!("pkgdeck-{digest}.desktop"))).unwrap();
    assert_eq!(
        entry,
        format!(
            "[Desktop Entry]\nType=Application\nName=Demo App\nComment=Does demo things\nIcon={}\nExec=env DESKTOPINTEGRATION=1 \"{}\" --no-sandbox %U\nTryExec={}\nTerminal=false\nCategories=Game;\nStartupWMClass=demo-app\nX-AppImage-Version=2.0\n",
            icon.display(),
            managed.display(),
            managed.display()
        )
    );
    assert_eq!(fs::read(&icon).unwrap(), DEMO_PNG);

    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].display_name, "Demo App");
    assert_eq!(installed[0].summary, "Does demo things");
    assert_eq!(installed[0].installed_version.as_deref(), Some("2.0"));
    assert_eq!(installed[0].icon.as_deref(), Some(icon.as_path()));
    assert_eq!(installed[0].adopt_with, None);
    assert_eq!(
        backend
            .details(&installed[0].id, &cancel)
            .unwrap()
            .description,
        "Does demo things"
    );

    backend
        .execute(
            &Operation::Remove(installed[0].id.clone()),
            &cancel,
            &mut ignore,
        )
        .unwrap();
    assert!(!managed.exists());
    assert!(!icon.exists());
    assert!(backend.installed(&cancel).unwrap().is_empty());
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn manage_plans_only_installs_of_appimages_installed_elsewhere() {
    let base = test_base("plans");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications.clone(), uid);
    let cancel = Cancellation::default();
    // No desktop entry inside: the plan names the file.
    let original = base.join("bare.appimage");
    appimage_with(
        &original,
        backhand::compression::Compressor::Gzip,
        &[("demo.png", DEMO_PNG)],
    );
    let mut id = backend
        .search(original.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0)
        .id;
    // Not installed elsewhere yet: an ordinary install, nothing to plan.
    assert_eq!(
        backend
            .operation_plan(&Operation::Install(id.clone()), &cancel)
            .unwrap(),
        None
    );
    fs::write(
        applications.join("bare.desktop"),
        format!(
            "[Desktop Entry]\nName=Bare\nExec={} %U\n",
            original.display()
        ),
    )
    .unwrap();
    let plan = backend
        .operation_plan(&Operation::Install(id.clone()), &cancel)
        .unwrap()
        .unwrap();
    assert_eq!(plan.changes[0].name, "bare.appimage");
    assert_eq!(plan.changes[0].candidate_version, None);
    assert_eq!(
        plan.native_preview,
        format!(
            "Moves {} into PkgDeck's folder and replaces its menu entries.",
            original.display()
        )
    );
    // Other operations and identities are never planned.
    assert_eq!(
        backend
            .operation_plan(&Operation::Remove(id.clone()), &cancel)
            .unwrap(),
        None
    );
    id.scope = Scope::System;
    assert_eq!(
        backend
            .operation_plan(&Operation::Install(id.clone()), &cancel)
            .unwrap(),
        None
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn manage_reports_an_old_copy_it_cannot_remove() {
    let base = test_base("stuck-original");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let folder = base.join("readonly");
    fs::create_dir_all(&folder).unwrap();
    let original = folder.join("demo.appimage");
    appimage_with(
        &original,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", DEMO_ENTRY), ("demo.png", DEMO_PNG)],
    );
    fs::write(
        applications.join("demo.desktop"),
        format!(
            "[Desktop Entry]\nName=Demo\nExec={} %U\n",
            original.display()
        ),
    )
    .unwrap();
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications.clone(), uid);
    let cancel = Cancellation::default();
    let id = backend
        .search(original.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0)
        .id;
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    // Needs a non-root user: root ignores directory permissions.
    let result = backend.execute(&Operation::Install(id), &cancel, &mut ignore);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("PkgDeck now manages this AppImage, but couldn't remove the old copy"),
        "{error}"
    );
    assert!(original.exists());
    // The managed copy works and the old entry is gone, so it's listed once.
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert!(AppImage::managed_name(&installed[0].id.name));
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn icons_that_cannot_be_saved_are_skipped() {
    let base = test_base("icons");
    let backend = AppImage::new(
        base.join("pkgdeck/appimages"),
        base.join("applications"),
        1000,
    );
    let icon = Icon {
        bytes: DEMO_PNG.to_vec(),
        extension: "png",
    };
    let saved = backend.save_icon("demo", &icon).unwrap();
    assert_eq!(fs::read(&saved).unwrap(), DEMO_PNG);
    // The same icon again is left as is.
    assert_eq!(backend.save_icon("demo", &icon).as_ref(), Some(&saved));
    fs::set_permissions(backend.icons(), fs::Permissions::from_mode(0o555)).unwrap();
    // Needs a non-root user: root ignores directory permissions.
    let unwritable = backend.save_icon("other", &icon);
    // An icon already saved needs no write, even in a folder that takes none.
    let kept = backend.save_icon("demo", &icon);
    fs::set_permissions(backend.icons(), fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(unwritable, None);
    assert_eq!(kept.as_ref(), Some(&saved));
    assert_eq!(fs::read_dir(backend.icons()).unwrap().count(), 1);
    // A changed icon replaces the old one.
    let changed = Icon {
        bytes: b"<svg/>".to_vec(),
        extension: "png",
    };
    assert_eq!(backend.save_icon("demo", &changed), Some(saved.clone()));
    assert_eq!(fs::read(&saved).unwrap(), b"<svg/>");
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn an_import_finds_only_its_own_earlier_copy() {
    let base = test_base("existing-import");
    fs::create_dir_all(&base).unwrap();
    let destination = base.join("Demo.AppImage");
    let entry = base.join("demo.desktop");
    // Neither there yet: a new import.
    assert!(!AppImage::existing_import(&destination, &entry, "ab").unwrap());
    // A file without its menu entry, or an entry without its file, is
    // something else in the way.
    for (present, missing) in [(&destination, &entry), (&entry, &destination)] {
        fs::write(present, "x").unwrap();
        let _ = fs::remove_file(missing);
        let error = AppImage::existing_import(&destination, &entry, "ab")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("conflicts with an existing installation"),
            "{error}"
        );
        fs::remove_file(present).unwrap();
    }
    // Both there, started by the entry, but with other contents: still
    // in the way. With the reviewed contents it is the earlier import.
    fs::write(&destination, "x").unwrap();
    fs::write(
        &entry,
        format!("[Desktop Entry]\nExec=\"{}\" %U\n", destination.display()),
    )
    .unwrap();
    let error = AppImage::existing_import(&destination, &entry, "ab")
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("conflicts with an existing installation"),
        "{error}"
    );
    let digest = AppImage::digest(&destination, &Cancellation::default()).unwrap();
    assert!(AppImage::existing_import(&destination, &entry, &digest).unwrap());
    // The same file started by another program is not the import.
    fs::write(&entry, "[Desktop Entry]\nExec=/usr/bin/other %U\n").unwrap();
    assert!(AppImage::existing_import(&destination, &entry, &digest).is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn an_external_icon_is_named_after_its_path() {
    assert_eq!(
        AppImage::external_icon_key(Path::new("/opt/apps/Demo.AppImage")),
        "external-570ee64b38c1aab9"
    );
}

/// A managed AppImage, imported from a fixture with `--no-sandbox %U`.
#[cfg(target_os = "linux")]
fn managed_demo(base: &Path) -> (AppImage, PackageId, PathBuf) {
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let source = base.join("demo.AppImage");
    appimage_with(
        &source,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", DEMO_ENTRY), ("demo.png", DEMO_PNG)],
    );
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications, uid);
    let cancel = Cancellation::default();
    let id = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0)
        .id;
    backend
        .execute(&Operation::Install(id), &cancel, &mut ignore)
        .unwrap();
    let installed = backend.installed(&cancel).unwrap().remove(0);
    let entry = base.join(format!(
        "applications/pkgdeck-{}.desktop",
        &installed.id.name[8..72]
    ));
    (backend, installed.id, entry)
}

#[test]
#[cfg(target_os = "linux")]
fn only_appimage_work_on_installed_files_reaches_the_backend() {
    let base = test_base("installed-work");
    let (mut backend, id, _) = managed_demo(&base);
    let cancel = Cancellation::default();
    // Search finds an installed AppImage by the name people see.
    assert!(!id.name.to_ascii_lowercase().contains("demo"));
    let found = backend.search("demo", &cancel).unwrap();
    assert_eq!(found.iter().map(|p| &p.id).collect::<Vec<_>>(), [&id]);
    // A path to nothing is a name to look for, not a file to import.
    assert!(backend
        .search("/nowhere/Missing.AppImage", &cancel)
        .unwrap()
        .is_empty());
    // Another backend's work is refused before anything runs.
    let foreign = PackageId {
        backend: "flatpak".into(),
        ..id.clone()
    };
    for operation in [
        Operation::Upgrade(foreign),
        Operation::UpgradeAll {
            backend: "flatpak".into(),
        },
    ] {
        let error = backend
            .execute(&operation, &cancel, &mut ignore)
            .unwrap_err()
            .to_string();
        assert!(error.contains("foreign or unsupported"), "{error}");
    }
    // A PkgDeck name in someone else's folder isn't this backend's copy.
    let elsewhere = PackageId {
        scope: Scope::User {
            uid: rustix::process::getuid().as_raw() + 1,
        },
        ..id
    };
    assert_eq!(
        backend.update(&elsewhere, &cancel),
        Err(EngineError::NotFound)
    );
    // Downloads stop above 2 GiB, and 2 GiB itself downloads and is
    // checked. This curl only creates the file it is told to write.
    let target = base.join("target.AppImage");
    let curl = base.join("curl");
    crate::test_support::write_executable(
        &curl,
        "#!/bin/sh\nwhile [ \"$1\" != --output ]; do shift; done\n: > \"$2\"\n",
    )
    .unwrap();
    backend.curl = Some(curl);
    let verify = |file: &Path| Err(AppImage::invalid(format!("checked {}", file.exists())));
    let size_error = |size| {
        backend
            .replace_with_download(
                &target,
                DownloadAsset {
                    url: "https://example.invalid/a",
                    name: "A",
                    size,
                    architecture: "x86_64",
                },
                &cancel,
                verify,
            )
            .unwrap_err()
            .to_string()
    };
    assert!(size_error(MAX_IMPORT_BYTES + 1).contains("larger than 2 GiB"));
    assert!(size_error(MAX_IMPORT_BYTES).contains("checked true"));
    assert!(!target.exists());
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn a_failed_update_says_why_after_long_progress() {
    let base = test_base("updater-reason");
    let (backend, id, _) = managed_demo(&base);
    with_update_info(&base.join("pkgdeck/appimages").join(&id.name));
    let updater = base.join("updater");
    // Two megabytes of progress, then the reason.
    crate::test_support::write_executable(
        &updater,
        "#!/bin/sh\nhead -c 2097152 /dev/zero | tr '\\0' 'x' >&2\nprintf '\\nerror: no space left\\n' >&2\nexit 1\n",
    )
    .unwrap();
    let backend = backend.with_updater(updater);
    let error = backend
        .update(&id, &Cancellation::default())
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("no space left"),
        "{}",
        &error[..error.len().min(200)]
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn launch_settings_live_in_the_menu_entry() {
    let base = test_base("launch-settings");
    let (mut backend, id, entry) = managed_demo(&base);
    let file = base.join("pkgdeck/appimages").join(&id.name);
    assert_eq!(
        backend.launch_settings(&id).unwrap(),
        LaunchSettings {
            arguments: "--no-sandbox %U".into(),
            environment: vec![],
            editable: true
        }
    );
    backend
        .set_launch_settings(
            &id,
            "--no-sandbox --name \"My App\" %U",
            &[
                ("DESKTOPINTEGRATION".into(), "1".into()),
                ("GREETING".into(), "hi there".into()),
            ],
        )
        .unwrap();
    let written = fs::read_to_string(&entry).unwrap();
    assert!(
        written.contains(&format!("\nExec=env DESKTOPINTEGRATION=1 \"GREETING=hi there\" \"{}\" --no-sandbox --name \"My App\" %U\n", file.display())),
        "{written}"
    );
    // Everything else in the entry stays as it was.
    assert!(written.starts_with("[Desktop Entry]\nType=Application\nName=Demo App\n"));
    assert!(written.contains("\nStartupWMClass=demo-app\n"));
    let settings = backend.launch_settings(&id).unwrap();
    assert_eq!(settings.arguments, "--no-sandbox --name \"My App\" %U");
    assert_eq!(
        settings.environment[1],
        ("GREETING".into(), "hi there".into())
    );
    // Opening the same file again still finds it installed.
    let cancel = Cancellation::default();
    let again = backend
        .search(base.join("demo.AppImage").to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    assert!(again.installed_version.is_some());
    // Bad input changes nothing.
    for (arguments, environment) in [
        ("\"unclosed", vec![]),
        ("", vec![("1BAD".to_owned(), "x".to_owned())]),
        ("", vec![("OK".to_owned(), "line\nbreak".to_owned())]),
    ] {
        assert!(backend
            .set_launch_settings(&id, arguments, &environment)
            .is_err());
    }
    assert_eq!(fs::read_to_string(&entry).unwrap(), written);
    // An entry PkgDeck can't read, or that starts something else, is reported.
    fs::write(&entry, "[Desktop Entry]\nName=Demo\n").unwrap();
    assert!(backend
        .launch_settings(&id)
        .unwrap_err()
        .to_string()
        .contains("no command"));
    fs::write(&entry, "[Desktop Entry]\nExec=/bin/true\n").unwrap();
    assert!(backend
        .launch(&id)
        .unwrap_err()
        .to_string()
        .contains("something other"));
    // The fixture is no real program: starting it fails, and says so.
    fs::write(&entry, &written).unwrap();
    assert!(backend
        .launch(&id)
        .unwrap_err()
        .to_string()
        .contains("couldn't start it"));
    // An entry that can't be saved leaves no partial file behind.
    let applications = base.join("applications");
    fs::set_permissions(&applications, fs::Permissions::from_mode(0o555)).unwrap();
    let unwritable = backend.set_launch_settings(&id, "%U", &[]);
    fs::set_permissions(&applications, fs::Permissions::from_mode(0o755)).unwrap();
    // Needs a non-root user: root ignores directory permissions.
    assert!(unwritable
        .unwrap_err()
        .to_string()
        .contains("couldn't save"));
    assert_eq!(fs::read_dir(&applications).unwrap().count(), 1);
    assert_eq!(
        backend
            .launch_settings(&PackageId {
                name: "missing".into(),
                ..id
            })
            .unwrap_err(),
        EngineError::NotFound
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn external_appimages_launch_but_only_managed_ones_change() {
    let base = test_base("launch-external");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let original = base.join("demo.appimage");
    appimage_with(
        &original,
        backhand::compression::Compressor::Gzip,
        &[("demo.png", DEMO_PNG)],
    );
    fs::write(
        applications.join("demo.desktop"),
        "[Desktop Entry]\nName=Demo\n[Desktop Action New]\nExec=/bin/false\n",
    )
    .unwrap();
    let backend = AppImage::new(base.join("pkgdeck/appimages"), applications.clone(), uid);
    // Without a command in its main group it isn't listed at all.
    assert!(backend.external_packages().unwrap().is_empty());
    fs::write(
        applications.join("demo.desktop"),
        format!(
            "[Desktop Entry]\nName=Demo\nExec=env A=1 \"{}\" %f\n",
            original.display()
        ),
    )
    .unwrap();
    let id = backend.external_packages().unwrap().remove(0).id;
    let settings = backend.launch_settings(&id).unwrap();
    assert_eq!(
        settings,
        LaunchSettings {
            arguments: "%f".into(),
            environment: vec![("A".into(), "1".into())],
            editable: false
        }
    );
    assert!(backend
        .set_launch_settings(&id, "", &[])
        .unwrap_err()
        .to_string()
        .contains("Manage it first"));
    fs::remove_dir_all(base).unwrap();
}

/// A stand-in for curl: GitHub's API from `releases.json`, `status` and
/// `etag` in `dir` (304 when asked again with that ETag), and downloads
/// from `download`. Every call is logged to `calls`.
#[cfg(target_os = "linux")]
fn fake_curl(dir: &Path) -> PathBuf {
    let curl = dir.join("curl");
    crate::test_support::write_executable(
        &curl,
        format!(
            r#"#!/bin/sh
dir='{}'
out=''; headers=''; known=''; url=''
while [ $# -gt 0 ]; do
  case "$1" in
    --output) shift; out="$1" ;;
    --dump-header) shift; headers="$1" ;;
    --header) shift; case "$1" in If-None-Match:*) known="${{1#If-None-Match: }}" ;; esac ;;
    --max-filesize|--connect-timeout|--max-time|--proto|--proto-redir|--max-redirs|--write-out) shift ;;
    --*) ;;
    *) url="$1" ;;
  esac
  shift
done
echo "$url $known" >> "$dir/calls"
case "$url" in
  https://api.github.com/*)
    status=$(cat "$dir/status")
    if [ -n "$known" ] && [ "$known" = "$(cat "$dir/etag")" ]; then status=304; : > "$out"; else cat "$dir/releases.json" > "$out"; fi
    printf 'HTTP/2 %s\r\nETag: %s\r\n\r\n' "$status" "$(cat "$dir/etag")" > "$headers"
    printf '%s' "$status" ;;
  *.yml) [ -f "$dir/feed" ] || exit 22; cat "$dir/feed" ;;
  *) [ -f "$dir/download" ] || exit 22; cat "$dir/download" > "$out" ;;
esac
"#,
            dir.display()
        ),
    )
    .unwrap();
    fs::write(dir.join("status"), "200").unwrap();
    fs::write(dir.join("etag"), "\"v1\"").unwrap();
    curl
}

#[cfg(target_os = "linux")]
fn release(tag: &str, name: &str, sha256: Option<&str>) -> String {
    serde_json::json!([{"tag_name": tag, "draft": false, "prerelease": false, "assets": [{
        "name": name,
        "browser_download_url": format!("https://example.invalid/{name}"),
        "size": 1000,
        "digest": sha256.map(|sha| format!("sha256:{sha}")),
    }]}])
    .to_string()
}

/// An Electron app outside PkgDeck's folder, the way Cua's installer
/// leaves Cua Spaces: version with a build number, no update address.
#[cfg(target_os = "linux")]
fn electron_image(path: &Path, version: &str, config: &str) {
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Electron Demo\nIcon=demo\nExec=AppRun %U\nX-AppImage-Version={version}\n"
    );
    appimage_contents::fixture::squash(
        path,
        backhand::compression::Compressor::Gzip,
        &[
            ("demo.desktop", entry.as_bytes()),
            ("demo.png", DEMO_PNG),
            ("resources/app-update.yml", config.as_bytes()),
        ],
        &[],
        &["resources"],
    );
}

#[cfg(target_os = "linux")]
fn feed_list(version: &str, sha512: &str) -> String {
    format!(
        "version: {version}\nfiles:\n  - url: https://example.invalid/Demo.AppImage\n    sha512: {sha512}\n    size: 1000\npath: https://example.invalid/Demo.AppImage\nsha512: {sha512}\n"
    )
}

#[test]
#[cfg(target_os = "linux")]
fn electron_appimages_check_and_update_from_their_own_feed() {
    use base64::Engine;
    const FEED: &str = "provider: generic\nurl: https://example.invalid/demo\nchannel: latest\n";
    let base = test_base("electron");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let bin = base.join("home-bin");
    fs::create_dir_all(&bin).unwrap();
    let image = bin.join("demo-app");
    electron_image(&image, "2.0.0.130", FEED);
    fs::set_permissions(&image, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        applications.join("demo.desktop"),
        format!(
            "[Desktop Entry]\nName=Electron Demo\nExec=\"{}\" %U\n",
            image.display()
        ),
    )
    .unwrap();
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications, uid);
    let server = base.join("server");
    fs::create_dir_all(&server).unwrap();
    backend.curl = Some(fake_curl(&server));
    let cancel = Cancellation::default();
    let id = backend.external_packages().unwrap().remove(0).id;

    // Its page says it has a way to update.
    assert_eq!(
        backend.update_source(&id).unwrap(),
        UpdateSource {
            github: None,
            builtin: true,
            editable: false
        }
    );
    // No answer is never "up to date".
    let listed = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(listed.update, UpdateAvailability::Unknown);
    fs::write(server.join("feed"), "not a list").unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Unknown
    );
    // The build number isn't a newer release.
    fs::write(server.join("feed"), feed_list("2.0.0", "sum")).unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Current
    );
    fs::write(server.join("feed"), feed_list("1.9.0", "sum")).unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Current
    );
    // Long release notes before the version are read through.
    fs::write(
        server.join("feed"),
        format!(
            "releaseNotes: {}\n{}",
            "x".repeat(4096),
            feed_list("2.0.0", "sum")
        ),
    )
    .unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Current
    );
    let new = server.join("new.AppImage");
    electron_image(&new, "2.1.0.7", FEED);
    fs::copy(&new, server.join("download")).unwrap();
    let sha512 = base64::engine::general_purpose::STANDARD
        .encode(AppImage::hash_bounded::<sha2::Sha512>(&new, u64::MAX, &cancel).unwrap());
    fs::write(server.join("feed"), feed_list("2.1.0", &sha512)).unwrap();
    let offered = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(offered.update, UpdateAvailability::Available);
    assert_eq!(offered.installed_version.as_deref(), Some("2.0.0.130"));
    assert_eq!(offered.candidate_version.as_deref(), Some("2.1.0"));
    assert!(fs::read_to_string(server.join("calls"))
        .unwrap()
        .contains("https://example.invalid/demo/latest-linux.yml"));

    // A download that doesn't match its checksum changes nothing.
    let before = fs::read(&image).unwrap();
    fs::write(server.join("feed"), feed_list("2.1.0", "d3Jvbmc=")).unwrap();
    let refused = backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut ignore)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("checksum"), "{refused}");
    assert_eq!(fs::read(&image).unwrap(), before);
    // Nor does one that isn't an AppImage for this computer.
    fs::write(server.join("feed"), feed_list("2.1.0", &sha512)).unwrap();
    let junk = server.join("junk");
    fs::write(&junk, b"not an AppImage").unwrap();
    fs::copy(&junk, server.join("download")).unwrap();
    let junk_sum = base64::engine::general_purpose::STANDARD
        .encode(AppImage::hash_bounded::<sha2::Sha512>(&junk, u64::MAX, &cancel).unwrap());
    fs::write(server.join("feed"), feed_list("2.1.0", &junk_sum)).unwrap();
    assert!(backend
        .execute(&Operation::Upgrade(id.clone()), &cancel, &mut ignore)
        .is_err());
    assert_eq!(fs::read(&image).unwrap(), before);

    // The real one replaces the file where it is, and nothing is left behind.
    fs::copy(&new, server.join("download")).unwrap();
    fs::write(server.join("feed"), feed_list("2.1.0", &sha512)).unwrap();
    backend
        .execute(&Operation::Upgrade(id), &cancel, &mut ignore)
        .unwrap();
    assert_eq!(fs::read(&image).unwrap(), fs::read(&new).unwrap());
    assert_eq!(
        fs::metadata(&image).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(fs::read_dir(&bin).unwrap().count(), 1);
    let updated = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(updated.installed_version.as_deref(), Some("2.1.0.7"));
    assert_eq!(updated.update, UpdateAvailability::Current);
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn electron_appimages_without_a_version_or_time_stay_unknown() {
    let base = test_base("electron-unknown");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let image = base.join("demo-app");
    electron_image(
        &image,
        "",
        "provider: generic\nurl: https://example.invalid/demo\n",
    );
    fs::write(
        applications.join("demo.desktop"),
        format!("[Desktop Entry]\nName=Demo\nExec=\"{}\"\n", image.display()),
    )
    .unwrap();
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications, uid);
    let server = base.join("server");
    fs::create_dir_all(&server).unwrap();
    backend.curl = Some(fake_curl(&server));
    // A file that names no version can't be compared with the list.
    fs::write(server.join("feed"), feed_list("2.1.0", "sum")).unwrap();
    let listed = backend.installed(&Cancellation::default()).unwrap();
    assert_eq!(listed[0].update, UpdateAvailability::Unknown);
    // Cancelling while the list is read stops the whole answer.
    let slow = server.join("slow-curl");
    crate::test_support::write_executable(&slow, "#!/bin/sh\nexec sleep 30\n").unwrap();
    backend.curl = Some(slow);
    let interrupted = Cancellation::default();
    let signal = interrupted.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        signal.cancel();
    });
    assert!(matches!(
        backend.installed(&interrupted),
        Err(EngineError::Cancelled)
    ));
    thread.join().unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn what_was_remembered_before_feeds_is_read_again() {
    let base = test_base("contents-old");
    let root = base.join("pkgdeck/appimages");
    fs::create_dir_all(&root).unwrap();
    let image = base.join("demo.AppImage");
    electron_image(
        &image,
        "2.0.0",
        "provider: generic\nurl: https://example.invalid/demo\n",
    );
    let backend = AppImage::new(root.clone(), base.join("applications"), 0);
    // An older PkgDeck remembered this very file, without its feed.
    let old = root.with_file_name(OLD_CONTENTS_FILE);
    let metadata = fs::metadata(&image).unwrap();
    fs::write(
        &old,
        serde_json::json!({
            image.display().to_string(): [
                [metadata.len(), metadata.mtime(), metadata.mtime_nsec()],
                {"name": "Old", "version": "2.0.0"},
            ]
        })
        .to_string(),
    )
    .unwrap();
    assert!(backend.contents(&image).update_feed.is_some());
    assert!(!old.exists());
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn github_releases_update_appimages_without_their_own_address() {
    let base = test_base("github");
    let (mut backend, id, _) = managed_demo(&base);
    let server = base.join("server");
    fs::create_dir_all(&server).unwrap();
    backend.curl = Some(fake_curl(&server));
    let cancel = Cancellation::default();
    let calls = || {
        fs::read_to_string(server.join("calls"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    // Nothing set: it has no way to update.
    assert_eq!(
        backend.update_source(&id).unwrap(),
        UpdateSource {
            github: None,
            builtin: false,
            editable: true
        }
    );
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Current
    );
    assert!(backend
        .set_update_source(&id, "not a project")
        .unwrap_err()
        .to_string()
        .contains("owner/name"));
    backend
        .set_update_source(&id, "https://github.com/example/demo/releases")
        .unwrap();
    assert_eq!(
        backend.update_source(&id).unwrap().github.as_deref(),
        Some("example/demo")
    );
    // A newer version on GitHub is offered; the same one isn't.
    fs::write(
        server.join("releases.json"),
        release("v2.1.0", "Demo-2.1.0.AppImage", None),
    )
    .unwrap();
    let offered = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(offered.update, UpdateAvailability::Available);
    assert_eq!(offered.installed_version.as_deref(), Some("2.0"));
    assert_eq!(offered.candidate_version.as_deref(), Some("2.1.0"));
    assert_eq!(calls(), 1);
    // The answer is reused for a while, then asked again with its ETag.
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Available
    );
    assert_eq!(calls(), 1);
    let kept = base.join("pkgdeck/appimage-github/example__demo.json");
    let mut record: serde_json::Value = serde_json::from_slice(&fs::read(&kept).unwrap()).unwrap();
    assert_eq!(record["etag"], "\"v1\"");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // An answer 14 minutes old is still used; one 15 minutes old isn't.
    record["fetched"] = (now - 14 * 60).into();
    fs::write(&kept, record.to_string()).unwrap();
    backend.installed(&cancel).unwrap();
    assert_eq!(calls(), 1);
    record["fetched"] = (now - 15 * 60).into();
    fs::write(&kept, record.to_string()).unwrap();
    fs::write(
        server.join("releases.json"),
        "not JSON, never read on a 304",
    )
    .unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Available
    );
    assert!(fs::read_to_string(server.join("calls"))
        .unwrap()
        .lines()
        .last()
        .unwrap()
        .ends_with("\"v1\""));
    // Older or equal versions aren't updates; unreadable ones that differ are.
    for (tag, expected) in [
        ("v2.0", UpdateAvailability::Current),
        ("2.0.0", UpdateAvailability::Current),
        ("v1.9.0", UpdateAvailability::Current),
        ("v2.0.1", UpdateAvailability::Available),
        ("build-7", UpdateAvailability::Available),
    ] {
        fs::remove_file(&kept).unwrap();
        fs::write(server.join("etag"), format!("\"{tag}\"")).unwrap();
        fs::write(
            server.join("releases.json"),
            release(tag, "Demo.AppImage", None),
        )
        .unwrap();
        assert_eq!(
            backend.installed(&cancel).unwrap()[0].update,
            expected,
            "{tag}"
        );
    }
    // GitHub saying no leaves the update unknown and the list intact,
    // and the reason says which no it was.
    for (status, reason) in [
        ("403", "limiting how often PkgDeck can ask"),
        ("429", "limiting how often PkgDeck can ask"),
        ("404", "GitHub has no project example/demo"),
        ("500", "GitHub didn't answer (500)"),
    ] {
        let _ = fs::remove_file(&kept);
        fs::write(server.join("status"), status).unwrap();
        assert_eq!(
            backend.installed(&cancel).unwrap()[0].update,
            UpdateAvailability::Unknown,
            "{status}"
        );
        let error = backend
            .github_releases("example/demo", &cancel)
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{status}: {error}");
    }
    let _ = fs::remove_file(&kept);
    fs::write(server.join("status"), "200").unwrap();
    fs::write(server.join("releases.json"), "[{]").unwrap();
    assert!(backend
        .github_releases("example/demo", &cancel)
        .unwrap_err()
        .to_string()
        .contains("couldn't be read"));
    // No AppImage for this computer: unknown, and nothing to update to.
    fs::write(
        server.join("releases.json"),
        release("v3.0.0", "Demo-3.0.0-arm64.AppImage", None),
    )
    .unwrap();
    assert_eq!(
        backend.installed(&cancel).unwrap()[0].update,
        UpdateAvailability::Unknown
    );
    assert!(backend
        .update(&id, &cancel)
        .unwrap_err()
        .to_string()
        .contains("no AppImage for this computer"));
    // Updating checks GitHub's checksum and the file, then replaces it.
    let file = base.join("pkgdeck/appimages").join(&id.name);
    let newer = server.join("download");
    let entry = DEMO_ENTRY.to_vec();
    let entry = String::from_utf8(entry)
        .unwrap()
        .replace("X-AppImage-Version=2.0", "X-AppImage-Version=2.1.0");
    appimage_with(
        &newer,
        backhand::compression::Compressor::Gzip,
        &[("demo.desktop", entry.as_bytes()), ("demo.png", DEMO_PNG)],
    );
    let sha = AppImage::digest(&newer, &cancel).unwrap();
    let before = fs::read(&file).unwrap();
    let _ = fs::remove_file(&kept);
    fs::write(
        server.join("releases.json"),
        release("v2.1.0", "Demo-2.1.0.AppImage", Some(&"0".repeat(64))),
    )
    .unwrap();
    assert!(backend.update(&id, &cancel).is_err());
    assert_eq!(fs::read(&file).unwrap(), before);
    let _ = fs::remove_file(&kept);
    fs::write(
        server.join("releases.json"),
        release("v2.1.0", "Demo-2.1.0.AppImage", Some(&sha)),
    )
    .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "appimage".into(),
            },
            &cancel,
            &mut ignore,
        )
        .unwrap();
    assert_eq!(fs::read(&file).unwrap(), fs::read(&newer).unwrap());
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let installed = backend.installed(&cancel).unwrap().remove(0);
    assert_eq!(installed.installed_version.as_deref(), Some("2.1.0"));
    assert_eq!(installed.update, UpdateAvailability::Current);
    // A download that fails, or isn't for this computer, changes nothing.
    let current = fs::read(&file).unwrap();
    fs::remove_file(&newer).unwrap();
    assert!(backend
        .update(&id, &cancel)
        .unwrap_err()
        .to_string()
        .contains("downloading"));
    // Without a checksum from GitHub, the file itself is still checked.
    let _ = fs::remove_file(&kept);
    fs::write(
        server.join("releases.json"),
        release("v2.2.0", "Demo-2.2.0.AppImage", None),
    )
    .unwrap();
    let mut arm = fs::read(&file).unwrap();
    arm[18..20].copy_from_slice(&183_u16.to_le_bytes());
    fs::write(&newer, &arm).unwrap();
    assert!(backend
        .update(&id, &cancel)
        .unwrap_err()
        .to_string()
        .contains("another kind of computer"));
    assert_eq!(fs::read(&file).unwrap(), current);
    assert!(fs::read_dir(base.join("pkgdeck/appimages"))
        .unwrap()
        .all(|e| !e.unwrap().file_name().to_string_lossy().starts_with('.')));
    // Releases kept from a moment ago are used without asking; a file
    // too large, or curl missing for the download, is refused.
    let _ = fs::remove_file(&kept);
    let mut huge: serde_json::Value =
        serde_json::from_str(&release("v9.0.0", "Demo-9.0.0.AppImage", None)).unwrap();
    huge[0]["assets"][0]["size"] = (MAX_IMPORT_BYTES + 1).into();
    fs::write(server.join("releases.json"), huge.to_string()).unwrap();
    assert!(backend
        .update(&id, &cancel)
        .unwrap_err()
        .to_string()
        .contains("larger than 2 GiB"));
    fs::write(&kept, serde_json::json!({"fetched": u64::MAX / 2, "releases": serde_json::from_str::<serde_json::Value>(&release("v9.0.0", "Demo-9.0.0.AppImage", None)).unwrap()}).to_string()).unwrap();
    backend.curl = Some(base.join("missing-curl"));
    assert!(backend.update(&id, &cancel).is_err());
    assert_eq!(fs::read(&file).unwrap(), current);
    backend.curl = Some(fake_curl(&server));
    // Clearing it stops GitHub updates; removing the app forgets it.
    backend.set_update_source(&id, " ").unwrap();
    assert_eq!(backend.update_source(&id).unwrap().github, None);
    backend.set_update_source(&id, "example/demo").unwrap();
    backend
        .execute(&Operation::Remove(id.clone()), &cancel, &mut ignore)
        .unwrap();
    assert!(
        !fs::read_to_string(base.join("pkgdeck/appimage-sources.json"))
            .unwrap()
            .contains("example")
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn curl_comes_from_the_host() {
    let backend = AppImage::new("/nonexistent/a".into(), "/nonexistent/b".into(), 1000);
    // Every build PkgDeck tests on has curl; it's found on the PATH.
    assert!(backend.curl().unwrap().ends_with("curl"));
    // Without curl, a download says why it can't start.
    let empty = test_base("no-curl");
    fs::create_dir_all(&empty).unwrap();
    let host = Host::new(
        crate::host::Runtime::Native,
        [(
            std::ffi::OsString::from("PATH"),
            empty.as_os_str().to_os_string(),
        )]
        .into(),
    );
    let error = AppImage::curl_on(&host).unwrap_err();
    assert!(error.to_string().ends_with(crate::host::NO_CURL), "{error}");
    fs::remove_dir_all(empty).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn without_a_version_github_checksums_decide() {
    let base = test_base("github-digest");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let source = base.join("bare.AppImage");
    appimage_with(
        &source,
        backhand::compression::Compressor::Gzip,
        &[("demo.png", DEMO_PNG)],
    );
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications.clone(), uid);
    let server = base.join("server");
    fs::create_dir_all(&server).unwrap();
    backend.curl = Some(fake_curl(&server));
    let cancel = Cancellation::default();
    let id = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0)
        .id;
    backend
        .execute(&Operation::Install(id), &cancel, &mut ignore)
        .unwrap();
    let id = backend.installed(&cancel).unwrap().remove(0).id;
    backend.set_update_source(&id, "example/bare").unwrap();
    let kept = base.join("pkgdeck/appimage-github/example__bare.json");
    let sha = AppImage::digest(&source, &cancel).unwrap();
    for (digest, expected) in [
        (Some(sha.as_str()), UpdateAvailability::Current),
        (Some(&*"f".repeat(64)), UpdateAvailability::Available),
        (None, UpdateAvailability::Unknown),
    ] {
        let _ = fs::remove_file(&kept);
        fs::write(
            server.join("releases.json"),
            release("v1", "Bare.AppImage", digest),
        )
        .unwrap();
        assert_eq!(
            backend.installed(&cancel).unwrap()[0].update,
            expected,
            "{digest:?}"
        );
    }
    // AppImages PkgDeck doesn't manage can't be pointed at GitHub.
    let other = base.join("other.appimage");
    appimage_with(
        &other,
        backhand::compression::Compressor::Gzip,
        &[("demo.png", DEMO_PNG)],
    );
    fs::write(
        applications.join("other.desktop"),
        format!(
            "[Desktop Entry]\nName=Other\nExec=\"{}\"\n",
            other.display()
        ),
    )
    .unwrap();
    let external = backend.external_packages().unwrap().remove(0).id;
    assert_eq!(
        backend.update_source(&external).unwrap(),
        UpdateSource {
            github: None,
            builtin: false,
            editable: false
        }
    );
    assert!(backend
        .set_update_source(&external, "example/other")
        .unwrap_err()
        .to_string()
        .contains("Manage it first"));
    // A sources file that can't be written is reported.
    fs::remove_file(base.join("pkgdeck/appimage-sources.json")).unwrap();
    fs::create_dir(base.join("pkgdeck/appimage-sources.json")).unwrap();
    assert!(backend
        .set_update_source(&id, "example/bare")
        .unwrap_err()
        .to_string()
        .contains("couldn't save"));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn launching_runs_the_command_detached_with_its_environment() {
    let base = test_base("spawn");
    let record = base.join("record");
    let program = base.join("program");
    crate::test_support::write_executable(
        &program,
        format!(
            "#!/bin/sh\nprintf '%s|%s\\n' \"$GREETING\" \"$*\" > '{}'\n",
            record.display()
        ),
    )
    .unwrap();
    let command = desktop_exec::Command {
        environment: vec![("GREETING".into(), "hi".into())],
        program: program.display().to_string(),
        arguments: vec!["--flag".into(), "%U".into()],
    };
    desktop_exec::spawn(&command, None).unwrap();
    let wait = || {
        (0..200)
            .find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                fs::read_to_string(&record)
                    .ok()
                    .filter(|text| text.ends_with('\n'))
            })
            .expect("the program never ran")
    };
    assert_eq!(wait(), "hi|--flag\n");
    // From a Flatpak, flatpak-spawn starts it on the host.
    fs::remove_file(&record).unwrap();
    let bridge = base.join("flatpak-spawn");
    crate::test_support::write_executable(
        &bridge,
        format!(
            "#!/bin/sh\nprintf '%s|%s\\n' \"${{GREETING:-}}\" \"$*\" > '{}'\n",
            record.display()
        ),
    )
    .unwrap();
    desktop_exec::spawn(&command, Some(&bridge)).unwrap();
    assert_eq!(
        wait(),
        format!("|--host --env=GREETING=hi {} --flag\n", program.display())
    );
    assert!(desktop_exec::spawn(&command, Some(&base.join("missing"))).is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn removing_an_external_appimage_removes_every_entry_for_it() {
    let base = test_base("external-entries");
    let uid = rustix::process::getuid().as_raw();
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let original = base.join("demo.appimage");
    appimage_with(
        &original,
        backhand::compression::Compressor::Gzip,
        &[("demo.png", DEMO_PNG)],
    );
    for name in ["a.desktop", "b.desktop"] {
        fs::write(
            applications.join(name),
            format!(
                "[Desktop Entry]\nName=Demo\nExec={} %U\n",
                original.display()
            ),
        )
        .unwrap();
    }
    let mut backend = AppImage::new(base.join("pkgdeck/appimages"), applications.clone(), uid);
    let cancel = Cancellation::default();
    let external = backend.installed(&cancel).unwrap().remove(0);
    // No usable Icon= in its entry, so the AppImage's own icon is shown.
    let icon = external.icon.clone().unwrap();
    assert_eq!(fs::read(&icon).unwrap(), DEMO_PNG);
    for foreign in [
        PackageId {
            backend: "flatpak".into(),
            ..external.id.clone()
        },
        PackageId {
            scope: Scope::System,
            ..external.id.clone()
        },
        PackageId {
            remote: Some("elsewhere".into()),
            ..external.id.clone()
        },
    ] {
        assert!(matches!(
            backend.execute(&Operation::Remove(foreign), &cancel, &mut ignore),
            Err(EngineError::InvalidResponse { backend, .. }) if backend == "appimage"
        ));
        assert!(original.is_file());
        assert!(applications.join("a.desktop").is_file());
    }
    backend
        .execute(&Operation::Remove(external.id), &cancel, &mut ignore)
        .unwrap();
    assert!(!original.exists());
    assert!(fs::read_dir(&applications).unwrap().next().is_none());
    assert!(!icon.exists());
    fs::remove_dir_all(base).unwrap();
}

/// Adds a `.upd_info` section carrying `zsyn` to the Type 2 file at `path`.
fn with_update_info(path: &Path) -> Vec<u8> {
    let mut bytes = fs::read(path).unwrap();
    bytes[40..48].copy_from_slice(&64_u64.to_le_bytes());
    bytes[58..60].copy_from_slice(&64_u16.to_le_bytes());
    bytes[60..62].copy_from_slice(&3_u16.to_le_bytes());
    bytes[62..64].copy_from_slice(&1_u16.to_le_bytes());
    bytes.resize(64 + 3 * 64, 0);
    let names = b"\0.shstrtab\0.upd_info\0";
    let names_offset = bytes.len() as u64;
    bytes[64 + 64 + 24..64 + 64 + 32].copy_from_slice(&names_offset.to_le_bytes());
    bytes[64 + 64 + 32..64 + 64 + 40].copy_from_slice(&(names.len() as u64).to_le_bytes());
    let update_offset = names_offset + names.len() as u64;
    bytes[64 + 128..64 + 132].copy_from_slice(&11_u32.to_le_bytes());
    bytes[64 + 128 + 24..64 + 128 + 32].copy_from_slice(&update_offset.to_le_bytes());
    bytes[64 + 128 + 32..64 + 128 + 40].copy_from_slice(&4_u64.to_le_bytes());
    bytes.extend_from_slice(names);
    bytes.extend_from_slice(b"zsyn");
    fs::write(path, &bytes).unwrap();
    bytes
}

#[cfg(target_os = "linux")]
fn updater(base: &Path, status: u8) -> (PathBuf, PathBuf) {
    let updater = base.join("updater");
    let calls = base.join("updater-calls");
    crate::test_support::write_executable(
        &updater,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\nexit {status}\n",
            calls.display()
        ),
    )
    .unwrap();
    (updater, calls)
}

#[test]
fn imports_and_removes_only_managed_type2_files() {
    let base = std::env::temp_dir().join(format!("pkgdeck-appimage-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("data/pkgdeck/appimages");
    let applications = base.join("data/applications");
    let mut backend = AppImage::new(root.clone(), applications.clone(), 1000);
    let cancel = Cancellation::default();
    let cancelled_preview = Cancellation::default();
    cancelled_preview.cancel();
    assert_eq!(
        backend.search(source.to_str().unwrap(), &cancelled_preview),
        Err(EngineError::Cancelled)
    );
    let import = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    assert!(backend.details(&import.id, &cancel).is_err());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(
        backend.execute(
            &Operation::Install(import.id.clone()),
            &cancelled,
            &mut |_| {}
        ),
        Err(EngineError::Cancelled)
    );
    assert!(!root.exists());
    backend
        .execute(&Operation::Install(import.id), &cancel, &mut |_| {})
        .unwrap();
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id.scope, Scope::User { uid: 1000 });
    assert_eq!(
        fs::read(&source).unwrap(),
        fs::read(root.join(&installed[0].id.name)).unwrap()
    );
    assert!(applications
        .join(format!("pkgdeck-{}.desktop", &installed[0].id.name[8..72]))
        .exists());
    backend
        .execute(
            &Operation::Remove(installed[0].id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(backend.installed(&cancel).unwrap().is_empty());
    assert!(source.exists());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn only_a_file_named_like_a_pkgdeck_copy_is_removed_as_managed() {
    let base = std::env::temp_dir().join(format!("pkgdeck-appimage-names-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("data/pkgdeck/appimages");
    fs::create_dir_all(&root).unwrap();
    let mut backend = AppImage::new(root.clone(), base.join("data/applications"), 1000);
    let cancel = Cancellation::default();
    let hex = "0123456789abcdef".repeat(4);
    let good = format!("pkgdeck-{hex}.AppImage");
    assert_eq!(good.len(), 81);
    assert!(AppImage::managed_name(&good));
    let bad = [
        ("x".repeat(81), "81 bytes of anything"),
        (format!("xkgdeck-{hex}.AppImage"), "wrong prefix"),
        (format!("pkgdeck-{hex}.AppImagx"), "wrong suffix"),
        (format!("pkgdeck-{}.AppImage", "g".repeat(64)), "not hex"),
        (
            format!("pkgdeck-{}.AppImage", &hex[..63]),
            "one digit short",
        ),
        (format!("pkgdeck-{hex}0.AppImage"), "one digit long"),
    ];
    for (name, why) in &bad {
        assert!(!AppImage::managed_name(name), "managed: {why}");
        // A file with that name sits in the folder; removing it as a
        // managed copy would delete it.
        fs::write(root.join(name), b"not ours").unwrap();
        let mut id = backend.installed_id(&hex, "x86_64");
        id.name = name.clone();
        assert!(
            backend
                .execute(&Operation::Remove(id), &cancel, &mut |_| {})
                .is_err(),
            "removed: {why}"
        );
        assert!(root.join(name).exists(), "deleted: {why}");
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn imports_reviewed_https_appimage_without_executing_it() {
    let base = std::env::var_os("PKGDECK_REMOTE_APPIMAGE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("pkgdeck-remote-appimage-{}", std::process::id()))
        });
    if std::env::var_os("PKGDECK_REMOTE_APPIMAGE_CHILD").is_none() {
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let image = base.join("payload");
        type2(&image);
        let curl = base.join("curl");
        crate::test_support::write_executable(&curl, format!("#!/bin/sh\nfor arg; do\n if [ \"$previous\" = '--output' ]; then output=\"$arg\"; fi\n previous=\"$arg\"\ndone\n/bin/cp '{}' \"$output\"\n", image.display())).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "backends::appimage::tests::imports_reviewed_https_appimage_without_executing_it",
                "--nocapture",
            ])
            .env("PKGDECK_REMOTE_APPIMAGE_CHILD", "1")
            .env("PKGDECK_REMOTE_APPIMAGE_DIR", &base)
            .env("XDG_DATA_HOME", base.join("data"))
            .env("PATH", &base)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        fs::remove_dir_all(base).unwrap();
        return;
    }
    let cancel = Cancellation::default();
    let url = "https://example.invalid/Synthetic.AppImage";
    let package = crate::artifact::inspect(url, &cancel).unwrap();
    assert_eq!(package.id.scope, AppImage::native().import_scope());
    let mut backend = AppImage::native();
    backend
        .execute(&Operation::Install(package.id), &cancel, &mut |_| {})
        .unwrap();
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].id.backend, "appimage");
    assert!(backend.root.join(&installed[0].id.name).is_file());
}

#[test]
fn rejects_non_appimage_imports() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-invalid-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let source = base.join("not-an-appimage");
    fs::write(&source, "not executable metadata").unwrap();
    let mut backend = AppImage::new(base.join("owned"), base.join("applications"), 1000);
    assert!(backend
        .search(source.to_str().unwrap(), &Cancellation::default())
        .is_err());
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn import_rejects_symlinks_and_existing_destination_conflicts() {
    let base =
        std::env::temp_dir().join(format!("pkgdeck-appimage-conflict-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let source = base.join("Sample App.AppImage");
    type2(&source);
    let alias = base.join("alias.AppImage");
    std::os::unix::fs::symlink(&source, &alias).unwrap();
    let root = base.join("owned");
    let mut backend = AppImage::new(root.clone(), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    assert!(backend.search(alias.to_str().unwrap(), &cancel).is_err());
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let digest = candidate.id.reference.clone().unwrap();
    fs::create_dir_all(&root).unwrap();
    let target = root.join(format!("pkgdeck-{digest}.AppImage"));
    fs::write(&target, b"foreign file").unwrap();
    assert!(backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut |_| {})
        .is_err());
    assert_eq!(fs::read(&target).unwrap(), b"foreign file");
    assert!(source.exists());
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn interrupted_copy_stops_before_publishing_more_bytes() {
    struct CancelAfterRead(Cancellation);
    impl Read for CancelAfterRead {
        // Copying checks cancellation before every read, so this runs once.
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            buffer[..4].copy_from_slice(b"data");
            self.0.cancel();
            Ok(4)
        }
    }
    let cancel = Cancellation::default();
    let mut source = CancelAfterRead(cancel.clone());
    let mut output = Vec::new();
    assert_eq!(
        AppImage::copy_bounded(&mut source, &mut output, &cancel),
        Err(EngineError::Cancelled)
    );
    assert_eq!(output, b"data");
}
#[test]
fn unavailable_bundled_updater_is_reported() {
    let backend = AppImage::new(
        PathBuf::from("/nonexistent/pkgdeck-owned"),
        PathBuf::from("/nonexistent/pkgdeck-applications"),
        rustix::process::getuid().as_raw(),
    );
    let error = backend.updater().unwrap_err().to_string();
    assert!(error.contains("bundled AppImage updater is unavailable"));
}
#[test]
fn bounded_elf_sections_report_update_metadata() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-update-info-{}",
        std::process::id()
    ));
    let _ = fs::create_dir_all(&base);
    let source = base.join("with-update.AppImage");
    type2(&source);
    let mut bytes = with_update_info(&source);
    assert!(AppImage::has_update_metadata(&source).unwrap());
    let mut backend = AppImage::new(base.join("owned"), base.join("apps"), 1000);
    assert!(backend
        .search(source.to_str().unwrap(), &Cancellation::default())
        .is_ok());
    let mut invalid_table = bytes.clone();
    invalid_table[58..60].copy_from_slice(&32_u16.to_le_bytes());
    fs::write(&source, invalid_table).unwrap();
    assert!(AppImage::has_update_metadata(&source).is_err());
    let mut invalid_names = bytes.clone();
    invalid_names[64 + 64 + 32..64 + 64 + 40].copy_from_slice(&(1024_u64 * 1024 + 1).to_le_bytes());
    fs::write(&source, invalid_names).unwrap();
    assert!(AppImage::has_update_metadata(&source).is_err());
    let mut invalid_data = bytes.clone();
    invalid_data[64 + 128 + 32..64 + 128 + 40].copy_from_slice(&5000_u64.to_le_bytes());
    fs::write(&source, invalid_data).unwrap();
    assert!(AppImage::has_update_metadata(&source).is_err());
    bytes[64 + 128..64 + 132].copy_from_slice(&0_u32.to_le_bytes());
    fs::write(&source, bytes).unwrap();
    assert!(!AppImage::has_update_metadata(&source).unwrap());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn appimage_update_sections_can_end_exactly_at_the_file_boundary() {
    let base = test_base("section-boundaries");
    let source = base.join("header-only.AppImage");
    type2(&source);
    let header = fs::read(&source).expect("Type 2 header");
    assert_eq!(AppImage::has_update_metadata(&source), Ok(false));

    #[derive(Clone, Copy)]
    enum Block {
        Table,
        Names,
        Metadata,
    }
    use Block::{Metadata, Names, Table};
    // These are ELF headers and section contents, not executable code.
    // The update entry is last so a partial table can't pass unnoticed.
    let image = |count: u16, names_len: usize, data_len: usize, order: [Block; 3]| {
        let mut bytes = header.clone();
        let (mut table, mut names, mut data) = (0, 0, 0);
        for block in order {
            let offset = bytes.len();
            match block {
                Table => {
                    table = offset;
                    bytes.resize(offset + usize::from(count) * 64, 0);
                }
                Names => {
                    names = offset;
                    bytes.extend_from_slice(b"\0.shstrtab\0.upd_info\0");
                    bytes.resize(offset + names_len, 0);
                }
                Metadata => {
                    data = offset;
                    bytes.extend_from_slice(b"zsync");
                    bytes.resize(offset + data_len, 0);
                }
            }
        }
        bytes[40..48].copy_from_slice(&(table as u64).to_le_bytes());
        bytes[58..60].copy_from_slice(&64_u16.to_le_bytes());
        bytes[60..62].copy_from_slice(&count.to_le_bytes());
        bytes[62..64].copy_from_slice(&1_u16.to_le_bytes());
        let fill = |entry: &mut [u8], index: u32, offset: usize, len: usize| {
            entry[..4].copy_from_slice(&index.to_le_bytes());
            entry[24..32].copy_from_slice(&(offset as u64).to_le_bytes());
            entry[32..40].copy_from_slice(&(len as u64).to_le_bytes());
        };
        fill(&mut bytes[table + 64..][..64], 1, names, names_len);
        let last = table + usize::from(count - 1) * 64;
        fill(&mut bytes[last..][..64], 11, data, data_len);
        bytes
    };
    for (order, invalid) in [
        ([Names, Metadata, Table], "invalid ELF section table"),
        ([Table, Metadata, Names], "invalid ELF section names"),
        ([Table, Names, Metadata], "invalid AppImage update metadata"),
    ] {
        let mut bytes = image(4_096, 1_048_576, 4_096, order);
        fs::write(&source, &bytes).expect("write the complete sections");
        assert_eq!(AppImage::has_update_metadata(&source), Ok(true));
        bytes.pop();
        fs::write(&source, &bytes).expect("truncate the last section");
        assert_eq!(
            AppImage::has_update_metadata(&source),
            Err(AppImage::invalid(invalid))
        );
    }

    for (count, names, data, invalid) in [
        (4_097, 128, 64, "invalid ELF section table"),
        (3, 1_048_577, 64, "invalid ELF section names"),
        (3, 128, 4_097, "invalid AppImage update metadata"),
    ] {
        fs::write(&source, image(count, names, data, [Table, Names, Metadata]))
            .expect("write the oversized section fixture");
        assert_eq!(
            AppImage::has_update_metadata(&source),
            Err(AppImage::invalid(invalid))
        );
    }

    let mut bytes = image(3, 128, 64, [Table, Names, Metadata]);
    bytes[60..62].copy_from_slice(&0_u16.to_le_bytes());
    fs::write(&source, &bytes).expect("write an incomplete section table header");
    assert_eq!(
        AppImage::has_update_metadata(&source),
        Err(AppImage::invalid("invalid ELF section table"))
    );
    fs::remove_dir_all(base).expect("remove the section fixtures");
}

#[test]
fn desktop_exec_paths_accept_quoted_and_plain_appimages() {
    assert_eq!(
        AppImage::exec_path("\"/home/user/Apps/Audacity.AppImage\" %U"),
        Some(PathBuf::from("/home/user/Apps/Audacity.AppImage"))
    );
    assert_eq!(
        AppImage::exec_path("/home/user/Apps/Audacity.AppImage --verbose"),
        Some(PathBuf::from("/home/user/Apps/Audacity.AppImage"))
    );
    assert_eq!(
        AppImage::exec_path("\"/home/user/Apps/Audacity\\\"Edition.AppImage\""),
        Some(PathBuf::from("/home/user/Apps/Audacity\"Edition.AppImage"))
    );
    assert_eq!(AppImage::exec_path("Audacity.AppImage"), None);
    // Gear Lever writes environment variables through `env`.
    assert_eq!(
        AppImage::exec_path("env DESKTOPINTEGRATION=1 \"/home/user/Apps/Trezor.AppImage\" %U"),
        Some(PathBuf::from("/home/user/Apps/Trezor.AppImage"))
    );
    assert_eq!(
        AppImage::exec_path("\"/home/user/Apps/Audacity.AppImage"),
        None
    );
}

#[test]
fn local_search_details_and_validation_are_explicit() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-coverage-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let root = base.join("owned");
    let applications = base.join("applications");
    let source = base.join("external.AppImage");
    fs::create_dir_all(&base).unwrap();
    type2(&source);
    let mut backend = AppImage::new(root.clone(), applications, 1000);
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    assert_eq!(
        candidate.id.scope,
        Scope::Environment { path: root.clone() }
    );
    assert!(backend.search("not-present", &cancel).unwrap().is_empty());
    assert_eq!(
        backend.details(&candidate.id, &cancel),
        Err(EngineError::NotFound)
    );
    assert!(backend
        .execute(&Operation::Remove(candidate.id), &cancel, &mut |_| {})
        .is_err());
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(backend.detect(&cancelled), Err(EngineError::Cancelled));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn discovers_and_removes_user_owned_external_desktop_entries() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-external-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let applications = base.join("applications");
    let external = base.join("Audacity.AppImage");
    fs::create_dir_all(&applications).unwrap();
    type2(&external);
    let icon = base.join("audacity.png");
    fs::write(&icon, "png").unwrap();
    let desktop = applications.join("audacity.desktop");
    fs::write(
        &desktop,
        format!(
            "[Desktop Entry]\nType=Application\nName=Audacity Portable\nExec=\"{}\" %U\nIcon={}\nX-AppImage-Version=4.0\n",
            external.display(),
            icon.display()
        ),
    )
    .unwrap();
    let cancel = Cancellation::default();
    // Someone else's AppImage file is not offered.
    let me = rustix::process::getuid().as_raw();
    let mut other = AppImage::new(base.join("owned"), applications.clone(), me + 1);
    assert!(other.search("audacity", &cancel).unwrap().is_empty());
    let mut backend = AppImage::new(base.join("owned"), applications, me);
    let package = backend.search("audacity", &cancel).unwrap().remove(0);
    assert_eq!(package.display_name, "Audacity Portable");
    assert_eq!(package.installed_version.as_deref(), Some("4.0"));
    assert_eq!(package.icon, Some(icon));
    assert_eq!(
        backend.details(&package.id, &cancel).unwrap().package,
        package
    );
    backend
        .execute(&Operation::Remove(package.id), &cancel, &mut |_| {})
        .unwrap();
    assert!(!external.exists());
    assert!(!desktop.exists());
    // An entry that starts a file in PkgDeck's own folder is not external.
    let inside = base.join(format!("owned/pkgdeck-{}.AppImage", "a".repeat(64)));
    fs::create_dir_all(inside.parent().unwrap()).unwrap();
    type2(&inside);
    fs::write(
        base.join("applications/inside.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Inside Portable\nExec=\"{}\" %U\n",
            inside.display()
        ),
    )
    .unwrap();
    let listed = backend.installed(&cancel).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].adopt_with, None);
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn an_appimage_in_its_own_folder_through_a_link_is_not_external() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-linked-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(base.join("real/owned")).unwrap();
    std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();
    let root = base.join("link/owned");
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let inside = root.join(format!("pkgdeck-{}.AppImage", "a".repeat(64)));
    type2(&inside);
    fs::write(
        applications.join("inside.desktop"),
        format!(
            "[Desktop Entry]\nType=Application\nName=Inside Portable\nExec=\"{}\" %U\n",
            inside.display()
        ),
    )
    .unwrap();
    let cancel = Cancellation::default();
    let me = rustix::process::getuid().as_raw();
    let mut backend = AppImage::new(root.clone(), applications, me);
    let listed = backend.installed(&cancel).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].adopt_with, None);
    // Named by its real path, it is still not imported.
    let real = fs::canonicalize(&inside).unwrap();
    assert!(!real.starts_with(&root));
    let id = PackageId {
        backend: "appimage".into(),
        name: real.display().to_string(),
        architecture: AppImage::type2(&real).unwrap(),
        scope: Scope::Environment { path: root },
        remote: None,
        reference: Some(AppImage::digest(&real, &cancel).unwrap()),
    };
    let error = backend
        .execute(&Operation::Install(id), &cancel, &mut |_| {})
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("expected an external absolute AppImage path"),
        "{error}"
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn homebrew_cask_appimages_belong_to_homebrew_casks() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-homebrew-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let obsidian = base.join("Applications/Obsidian.AppImage");
    fs::create_dir_all(obsidian.parent().unwrap()).unwrap();
    type2(&obsidian);
    fs::write(
        applications.join("appimagekit-obsidian.desktop"),
        format!(
            "[Desktop Entry]\nName=Obsidian\nExec={} %U\n",
            obsidian.display()
        ),
    )
    .unwrap();
    let caskroom = base.join("Caskroom");
    let version = caskroom.join("obsidian/1.13.7");
    fs::create_dir_all(&version).unwrap();
    fs::create_dir_all(caskroom.join("obsidian/.metadata/1.13.7")).unwrap();
    let backend = || {
        AppImage::new(
            base.join("owned"),
            applications.clone(),
            rustix::process::getuid().as_raw(),
        )
        .with_caskroom(caskroom.clone())
    };
    let cancel = Cancellation::default();
    // Until Homebrew links it, the AppImage looks like any external one.
    assert_eq!(backend().search("obsidian", &cancel).unwrap().len(), 1);
    std::os::unix::fs::symlink(&obsidian, version.join("Obsidian-1.13.7-arm64.AppImage")).unwrap();
    assert!(backend().search("obsidian", &cancel).unwrap().is_empty());
    assert!(backend().installed(&cancel).unwrap().is_empty());
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn upgrades_managed_and_external_appimages_with_the_bundled_helper() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-updater-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let (updater, calls) = updater(&base, 0);
    let source = base.join("source.AppImage");
    type2(&source);
    with_update_info(&source);
    let root = base.join("owned");
    let mut backend = AppImage::new(
        root.clone(),
        applications.clone(),
        rustix::process::getuid().as_raw(),
    )
    .with_updater(updater.clone());
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut |_| {})
        .unwrap();
    let managed = backend.installed(&cancel).unwrap().remove(0);

    let external = base.join("external.AppImage");
    type2(&external);
    with_update_info(&external);
    fs::write(
        applications.join("external.desktop"),
        format!("[Desktop Entry]\nExec={}\n", external.display()),
    )
    .unwrap();
    let external = backend.search("external", &cancel).unwrap().remove(0);

    backend
        .execute(
            &Operation::Upgrade(managed.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(fs::read_to_string(&calls)
        .unwrap()
        .contains(&root.join(&managed.id.name).display().to_string()));
    fs::write(&calls, "").unwrap();
    backend
        .execute(
            &Operation::Upgrade(external.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    assert!(fs::read_to_string(&calls)
        .unwrap()
        .contains(&external.id.name));
    fs::write(&calls, "").unwrap();
    crate::test_support::write_executable(
        &updater,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> {}\n[ \"$2\" != --check-for-update ]\n",
            calls.display()
        ),
    )
    .unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "appimage".into(),
            },
            &cancel,
            &mut ignore,
        )
        .unwrap();
    assert_eq!(fs::read_to_string(&calls).unwrap().lines().count(), 18);

    crate::test_support::write_executable(&updater, "#!/bin/sh\nexit 9\n").unwrap();
    assert!(backend
        .execute(&Operation::Upgrade(managed.id), &cancel, &mut |_| {})
        .is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn managed_files_support_details_and_idempotent_imports() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-managed-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("owned");
    let mut backend = AppImage::new(root.clone(), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    backend
        .execute(
            &Operation::Install(candidate.id.clone()),
            &cancel,
            &mut |_| {},
        )
        .unwrap();
    backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut |_| {})
        .unwrap();
    let duplicate = backend.search(source.to_str().unwrap(), &cancel).unwrap();
    // Opening a file that's already imported shows it as installed.
    assert_eq!(duplicate[0].installed_version.as_deref(), Some("local"));
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(
        backend.details(&installed[0].id, &cancel).unwrap().package,
        installed[0]
    );
    fs::write(root.join("foreign.AppImage"), b"ignored").unwrap();
    assert!(backend.installed(&cancel).is_err());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn import_rejects_changed_architecture_and_managed_sources() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-identity-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("owned");
    let mut backend = AppImage::new(root.clone(), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    let mut candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let mut unreviewed = candidate.id.clone();
    unreviewed.reference = None;
    assert!(backend
        .execute(&Operation::Install(unreviewed), &cancel, &mut |_| {})
        .is_err());
    let candidate_id = candidate.id.clone();
    candidate.id.architecture = "aarch64".into();
    assert!(backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut |_| {})
        .is_err());
    fs::create_dir_all(&root).unwrap();
    let managed_source = root.join("nested.AppImage");
    type2(&managed_source);
    let foreign = PackageId {
        backend: "appimage".into(),
        name: managed_source.display().to_string(),
        architecture: "x86_64".into(),
        scope: Scope::Environment { path: root },
        remote: None,
        reference: None,
    };
    let error = backend
        .execute(&Operation::Install(foreign.clone()), &cancel, &mut |_| {})
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("expected an external absolute AppImage path"),
        "{error}"
    );
    // Even reviewed, a file PkgDeck already manages is not imported.
    let mut reviewed = foreign;
    reviewed.reference = Some(AppImage::digest(&managed_source, &cancel).unwrap());
    let error = backend
        .execute(&Operation::Install(reviewed), &cancel, &mut |_| {})
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("expected an external absolute AppImage path"),
        "{error}"
    );
    // A reviewed external file for another folder is not this import.
    let mut elsewhere = candidate_id;
    elsewhere.scope = Scope::Environment {
        path: base.join("other"),
    };
    let error = backend
        .execute(&Operation::Install(elsewhere), &cancel, &mut |_| {})
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("expected an AppImage import path"),
        "{error}"
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn type2_metadata_reports_unknown_architecture_and_rejects_relative_paths() {
    let base =
        std::env::temp_dir().join(format!("pkgdeck-appimage-arch-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let source = base.join("external.AppImage");
    type2(&source);
    let mut bytes = fs::read(&source).unwrap();
    bytes[18..20].copy_from_slice(&0_u16.to_le_bytes());
    fs::write(&source, bytes).unwrap();
    let mut backend = AppImage::new(base.join("owned"), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    assert!(backend.search(source.to_str().unwrap(), &cancel).is_err());
    assert!(backend
        .search("relative.AppImage", &cancel)
        .unwrap()
        .is_empty());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn reports_appimage_interface_and_invalid_storage_paths() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-interface-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let aarch64 = base.join("aarch64.AppImage");
    type2(&aarch64);
    let mut bytes = fs::read(&aarch64).unwrap();
    bytes[18..20].copy_from_slice(&183_u16.to_le_bytes());
    fs::write(&aarch64, bytes).unwrap();
    assert_eq!(AppImage::type2(&aarch64).unwrap(), "aarch64");
    assert_eq!(
        AppImage::desktop_appimage_path("TryExec=/opt/Audacity.AppImage\nExec=audacity"),
        Some(PathBuf::from("/opt/Audacity.AppImage"))
    );
    assert_eq!(
        AppImage::desktop_appimage_path(
            "TryExec=gearlever\nExec=\"/opt/Audacity Portable.AppImage\" %U"
        ),
        Some(PathBuf::from("/opt/Audacity Portable.AppImage"))
    );

    let root = base.join("owned");
    let applications = base.join("applications");
    let uid = rustix::process::getuid().as_raw();
    let mut backend = AppImage::new(root.clone(), applications.clone(), uid);
    assert_eq!(backend.id(), "appimage");
    assert!(backend.capabilities().contains(&Capability::Upgrade));
    assert_eq!(
        backend.detect(&Cancellation::default()),
        Ok(if cfg!(target_os = "linux") {
            Availability::Available
        } else {
            Availability::Unavailable("AppImage requires Linux".into())
        })
    );
    let foreign = PackageId {
        backend: "other".into(),
        name: aarch64.display().to_string(),
        architecture: "aarch64".into(),
        scope: Scope::Environment { path: root.clone() },
        remote: None,
        reference: None,
    };
    assert!(backend
        .execute(
            &Operation::Install(foreign),
            &Cancellation::default(),
            &mut ignore
        )
        .is_err());

    fs::write(&root, "not a directory").unwrap();
    assert!(backend.installed(&Cancellation::default()).is_err());
    fs::remove_file(&root).unwrap();
    fs::write(&applications, "not a directory").unwrap();
    assert!(backend
        .search("anything", &Cancellation::default())
        .is_err());
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn duplicate_desktop_entries_collapse_to_one_identity() {
    let base = std::env::temp_dir().join(format!(
        "pkgdeck-appimage-duplicate-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&base);
    let applications = base.join("applications");
    let external = base.join("Example.AppImage");
    fs::create_dir_all(&applications).unwrap();
    type2(&external);
    for name in ["example.desktop", "example-copy.desktop"] {
        fs::write(
            applications.join(name),
            format!(
                "[Desktop Entry]\nType=Application\nName=Example\nExec=\"{}\" %U\n",
                external.display()
            ),
        )
        .unwrap();
    }
    let mut backend = AppImage::new(
        base.join("owned"),
        applications,
        rustix::process::getuid().as_raw(),
    );
    let cancel = Cancellation::default();
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 1);
    assert_eq!(
        backend.details(&installed[0].id, &cancel).unwrap().package,
        installed[0]
    );
    fs::remove_dir_all(base).unwrap();
}

fn test_base(name: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("pkgdeck-appimage-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    base
}

#[test]
fn non_type2_files_are_rejected_before_hashing() {
    let base = test_base("header");
    let file = base.join("file.AppImage");
    let mut backend = AppImage::new(base.join("owned"), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    fs::write(&file, [b'#'; 64]).unwrap();
    assert_eq!(
        backend.search(file.to_str().unwrap(), &cancel),
        Err(AppImage::invalid("expected a Type 2 AppImage ELF file"))
    );
    type2(&file);
    let header = fs::read(&file).expect("Type 2 fixture header");
    for (offset, value) in [(0, 0), (10, 1)] {
        let mut bytes = header.clone();
        bytes[offset] = value;
        fs::write(&file, bytes).expect("write the fixture header");
        assert_eq!(
            backend.search(file.to_str().expect("fixture name"), &cancel),
            Err(AppImage::invalid("expected a Type 2 AppImage ELF file")),
            "header byte {offset}"
        );
    }
    // Unsupported ELF class, byte order, version, or header size.
    for (offset, value) in [(4, 1), (5, 2), (6, 0), (20, 0), (52, 32)] {
        let mut bytes = header.clone();
        bytes[offset] = value;
        fs::write(&file, bytes).expect("write the fixture header");
        assert_eq!(
            backend.search(file.to_str().expect("fixture name"), &cancel),
            Err(AppImage::invalid("malformed or unsupported ELF header")),
            "header byte {offset}"
        );
    }
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn the_type2_header_can_be_read_at_the_import_size_limit() {
    let base = test_base("header-size");
    let file = base.join("sparse.AppImage");
    type2(&file);
    // No data needs to be written, read, or hashed beyond the header.
    let handle = fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .expect("fixture file");
    let limit = 2 * 1024 * 1024 * 1024;
    handle.set_len(limit).expect("make a sparse file");
    assert_eq!(AppImage::type2(&file), Ok("x86_64".into()));
    handle.set_len(limit + 1).expect("extend the sparse file");
    assert_eq!(
        AppImage::type2(&file),
        Err(AppImage::invalid(
            "expected a regular AppImage no larger than 2 GiB"
        ))
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn hashing_and_copying_stop_at_the_size_limit() {
    let base = test_base("limits");
    let file = base.join("file");
    fs::write(&file, b"0123456789").unwrap();
    let cancel = Cancellation::default();
    assert_eq!(
        AppImage::digest_bounded(&file, 9, &cancel),
        Err(AppImage::invalid("AppImage exceeds 2 GiB"))
    );
    assert_eq!(
        AppImage::digest_bounded(&file, 10, &cancel),
        AppImage::digest(&file, &cancel)
    );
    fs::remove_dir_all(base).unwrap();

    /// Report the size of a stream without allocating its full contents.
    struct BytesLeft(u64);
    impl Read for BytesLeft {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let count = self.0.min(buffer.len() as u64) as usize;
            self.0 -= count as u64;
            Ok(count)
        }
    }
    let limit = 2 * 1024 * 1024 * 1024;
    assert_eq!(
        AppImage::copy_bounded(&mut BytesLeft(limit), &mut std::io::sink(), &cancel),
        Ok(())
    );
    assert_eq!(
        AppImage::copy_bounded(&mut BytesLeft(limit + 1), &mut std::io::sink(), &cancel),
        Err(AppImage::invalid("AppImage exceeds 2 GiB"))
    );
}

#[test]
fn imports_require_the_reviewed_digest() {
    let base = test_base("digest");
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("owned");
    let mut backend = AppImage::new(root.clone(), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    for reference in [None, Some("0".repeat(64))] {
        let id = PackageId {
            reference,
            ..candidate.id.clone()
        };
        assert_eq!(
            backend.execute(&Operation::Install(id), &cancel, &mut ignore),
            Err(AppImage::invalid("AppImage changed or was not previewed"))
        );
    }
    // Changed after the preview: the reviewed digest no longer matches.
    fs::write(
        &source,
        [fs::read(&source).unwrap(), b"more".to_vec()].concat(),
    )
    .unwrap();
    assert_eq!(
        backend.execute(&Operation::Install(candidate.id), &cancel, &mut ignore),
        Err(AppImage::invalid("AppImage changed or was not previewed"))
    );
    assert!(!root.exists());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn an_unwritable_applications_folder_leaves_no_managed_copy() {
    // Needs a non-root user: root ignores directory permissions.
    let base = test_base("readonly");
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("owned");
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    fs::set_permissions(&applications, fs::Permissions::from_mode(0o555)).unwrap();
    let mut backend = AppImage::new(root.clone(), applications.clone(), 1000);
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let error = backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut ignore)
        .unwrap_err()
        .to_string();
    assert!(error.contains("desktop entry failed"), "{error}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::set_permissions(&applications, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn a_failed_desktop_entry_write_removes_the_partial_import() {
    use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
    const CHILD: &str = "PKGDECK_APPIMAGE_FSIZE_CHILD";
    let base = match std::env::var_os(CHILD) {
        Some(base) => PathBuf::from(base),
        None => {
            let base = test_base("fsize");
            // A size limit that fails the write needs SIGXFSZ ignored, which
            // only an exec can set up; the child runs just this test.
            let output = std::process::Command::new("/bin/sh")
                .arg("-c")
                .arg("trap '' XFSZ; exec \"$0\" \"$@\"")
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "backends::appimage::tests::a_failed_desktop_entry_write_removes_the_partial_import",
                    "--nocapture",
                ])
                .env(CHILD, &base)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{stderr}");
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(stdout.contains("1 passed"), "{stdout}");
            fs::remove_dir_all(base).unwrap();
            return;
        }
    };
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("owned");
    let applications = base.join("applications");
    let mut backend = AppImage::new(root.clone(), applications.clone(), 1000);
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    // The 64-byte AppImage fits; its much longer desktop entry does not.
    let limit = getrlimit(Resource::Fsize);
    setrlimit(
        Resource::Fsize,
        Rlimit {
            current: Some(100),
            maximum: limit.maximum,
        },
    )
    .unwrap();
    let result = backend.execute(&Operation::Install(candidate.id), &cancel, &mut ignore);
    setrlimit(Resource::Fsize, limit).unwrap();
    let error = result.unwrap_err().to_string();
    assert!(error.contains("desktop entry failed"), "{error}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&applications).unwrap().count(), 0);
}

#[test]
#[cfg(target_os = "linux")]
fn appimages_with_update_metadata_offer_updates() {
    let base = test_base("offers");
    let applications = base.join("applications");
    fs::create_dir_all(&applications).unwrap();
    let (updater, calls) = updater(&base, 1);
    let source = base.join("source.AppImage");
    type2(&source);
    with_update_info(&source);
    let external = base.join("external.AppImage");
    type2(&external);
    with_update_info(&external);
    fs::write(
        applications.join("external.desktop"),
        format!("[Desktop Entry]\nExec={}\n", external.display()),
    )
    .unwrap();
    let mut backend = AppImage::new(
        base.join("owned"),
        applications,
        rustix::process::getuid().as_raw(),
    )
    .with_updater(updater.clone());
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut ignore)
        .unwrap();
    let installed = backend.installed(&cancel).unwrap();
    assert_eq!(installed.len(), 2);
    assert!(installed
        .iter()
        .all(|package| package.update == UpdateAvailability::Available));
    assert!(fs::read_to_string(&calls)
        .unwrap()
        .contains("--check-for-update"));
    let original = fs::read(&source).unwrap();
    // Current files stay out of Updates even though metadata is present.
    crate::test_support::write_executable(&updater, "#!/bin/sh\nexit 0\n").unwrap();
    assert!(backend
        .installed(&cancel)
        .unwrap()
        .iter()
        .all(|package| package.update == UpdateAvailability::Current));
    assert_eq!(fs::read(&source).unwrap(), original);
    assert!(
        backend
            .details(&installed[0].id, &cancel)
            .unwrap()
            .package
            .update
            == UpdateAvailability::Unknown
    );
    let _ = self::updater(&base, 0);
    fs::write(&calls, "").unwrap();
    backend
        .execute(
            &Operation::UpgradeAll {
                backend: "appimage".into(),
            },
            &cancel,
            &mut ignore,
        )
        .unwrap();
    let probes = fs::read_to_string(&calls).unwrap();
    assert_eq!(probes.matches("--check-for-update").count(), 2);
    assert!(!probes.contains("--overwrite"));
    // Failed network/probe operations must never become Current or Available,
    // and never hide the installed AppImages.
    crate::test_support::write_executable(
        &updater,
        "#!/bin/sh\necho 'error: unavailable source' >&2\nexit 2\n",
    )
    .unwrap();
    let offline = backend.installed(&cancel).unwrap();
    assert_eq!(offline.len(), 2);
    assert!(offline
        .iter()
        .all(|package| package.update == UpdateAvailability::Unknown));
    fs::remove_file(&updater).unwrap();
    let missing = backend.installed(&cancel).unwrap();
    assert_eq!(missing.len(), 2);
    assert!(missing
        .iter()
        .all(|package| package.update == UpdateAvailability::Unknown));
    // Cancellation applies to the read-only check, including while it runs.
    crate::test_support::write_executable(&updater, "#!/bin/sh\nexec sleep 30\n").unwrap();
    let interrupted = Cancellation::default();
    let signal = interrupted.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        signal.cancel();
    });
    assert!(matches!(
        backend.installed(&interrupted),
        Err(EngineError::Cancelled)
    ));
    thread.join().unwrap();
    assert!(matches!(
        backend.installed(&interrupted),
        Err(EngineError::Cancelled)
    ));
    // A build missing its bundled updater cannot establish availability.
    let mut unavailable = AppImage::new(
        base.join("owned"),
        base.join("applications"),
        rustix::process::getuid().as_raw(),
    );
    assert!(unavailable
        .installed(&cancel)
        .unwrap()
        .iter()
        .all(|package| package.update == UpdateAvailability::Unknown));
    // An updater that cannot start fails the update.
    let mut broken = AppImage::new(
        base.join("owned"),
        base.join("applications"),
        rustix::process::getuid().as_raw(),
    )
    .with_updater(base.join("missing-updater"));
    let managed = installed
        .into_iter()
        .find(|package| AppImage::managed_name(&package.id.name))
        .unwrap();
    assert!(matches!(
        broken.execute(&Operation::Upgrade(managed.id), &cancel, &mut ignore),
        Err(EngineError::Execution(_))
    ));
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn the_native_folders_come_from_the_host() {
    use crate::host::Runtime;
    use std::collections::BTreeMap;
    let nowhere = AppImage::for_host(&Host::new(Runtime::Native, BTreeMap::new()));
    assert_eq!(
        nowhere.root,
        Path::new("/nonexistent/pkgdeck-host-data-unavailable/pkgdeck/appimages")
    );
    assert_eq!(
        nowhere.caskrooms,
        [PathBuf::from("/home/linuxbrew/.linuxbrew/Caskroom")]
    );
    let home = AppImage::for_host(&Host::new(
        Runtime::Native,
        BTreeMap::from([("HOME".into(), "/home/someone".into())]),
    ));
    assert_eq!(
        home.applications,
        Path::new("/home/someone/.local/share/applications")
    );
}

#[test]
fn programs_start_through_flatpak_spawn_only_from_a_flatpak() {
    use crate::host::Runtime;
    assert_eq!(
        AppImage::bridge(Runtime::Flatpak),
        Some(Path::new("flatpak-spawn"))
    );
    assert_eq!(AppImage::bridge(Runtime::Native), None);
}

#[test]
fn read_and_write_failures_are_errors() {
    let base = test_base("io");
    let cancel = Cancellation::default();
    // A folder opens, but reading it fails.
    assert!(AppImage::digest(&base, &cancel).is_err());
    assert!(AppImage::copy_bounded(
        &mut fs::File::open(&base).unwrap(),
        &mut std::io::sink(),
        &cancel
    )
    .is_err());
    let mut full: &mut [u8] = &mut [];
    assert!(AppImage::copy_bounded(&mut &b"data"[..], &mut full, &cancel).is_err());
    // A file one byte long has no 64-byte ELF header.
    let short = base.join("short");
    fs::write(&short, b"x").unwrap();
    assert!(AppImage::has_update_metadata(&short).is_err());
    assert!(AppImage::has_update_metadata(&base.join("missing")).is_err());
    assert!(AppImage::read_at(&fs::File::open(&short).unwrap(), 1, 1).is_err());
    // Only an empty folder can be replaced by a rename.
    let target = base.join("target");
    fs::create_dir_all(target.join("inside")).unwrap();
    let error = AppImage::place(&short, &target, |from, to| fs::rename(from, to));
    assert!(error.is_err());
    assert!(short.exists());
    fs::remove_dir_all(base).unwrap();
}

#[test]
#[cfg(target_os = "linux")]
fn a_copy_that_cannot_reach_the_disk_is_an_error() {
    // /dev/null takes the bytes but can't be synced.
    let mut null = fs::OpenOptions::new()
        .write(true)
        .open("/dev/null")
        .unwrap();
    let error = AppImage::copy_durably(&mut &b"data"[..], &mut null, &Cancellation::default());
    assert!(error.is_err());
}

#[test]
fn missing_files_have_no_contents_and_odd_names_are_not_managed() {
    use std::os::unix::ffi::OsStrExt;
    let base = test_base("odd");
    let backend = AppImage::new(base.join("owned"), base.join("applications"), 1000);
    assert_eq!(
        *backend.contents(&base.join("missing.AppImage")),
        Contents::default()
    );
    let odd = base.join(std::ffi::OsStr::from_bytes(b"pkgdeck-\xff.AppImage"));
    assert_eq!(
        backend.package(odd),
        Err(AppImage::invalid("managed filename is not UTF-8"))
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn paths_in_home_are_shown_from_the_tilde() {
    let path = Path::new("/home/someone/Apps/app.AppImage");
    assert_eq!(
        AppImage::shown_under(path, Some("/home/someone".into())),
        "~/Apps/app.AppImage"
    );
    assert_eq!(
        AppImage::shown_under(path, Some("/home/other".into())),
        "/home/someone/Apps/app.AppImage"
    );
    assert_eq!(
        AppImage::shown_under(path, None),
        "/home/someone/Apps/app.AppImage"
    );
}

#[test]
fn the_updater_is_looked_for_beside_the_bin_folder() {
    assert_eq!(
        AppImage::updater_beside(Path::new("/pkgdeck")),
        Err(AppImage::invalid("cannot locate bundled AppImage updater"))
    );
    let base = test_base("updater");
    assert_eq!(
        AppImage::updater_beside(&base.join("bin/pkgdeck")),
        Err(AppImage::invalid("bundled AppImage updater is unavailable"))
    );
    let helper = base.join("lib/pkgdeck/appimageupdatetool.AppImage");
    fs::create_dir_all(helper.parent().unwrap()).unwrap();
    fs::write(&helper, b"").unwrap();
    assert_eq!(
        AppImage::updater_beside(&base.join("bin/pkgdeck")),
        Ok(helper)
    );
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn an_unwritable_managed_folder_stops_the_import() {
    // Needs a non-root user: root ignores directory permissions.
    let base = test_base("readonly-root");
    let source = base.join("external.AppImage");
    type2(&source);
    let root = base.join("owned");
    fs::create_dir_all(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();
    let mut backend = AppImage::new(root.clone(), base.join("applications"), 1000);
    let cancel = Cancellation::default();
    let candidate = backend
        .search(source.to_str().unwrap(), &cancel)
        .unwrap()
        .remove(0);
    let error = backend
        .execute(&Operation::Install(candidate.id), &cancel, &mut ignore)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Permission denied"), "{error}");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_dir_all(base).unwrap();
}
