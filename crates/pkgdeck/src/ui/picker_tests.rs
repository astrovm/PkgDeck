//! Run the real Linux picker fallback in a child process. Only our test
//! Zenity is on PATH, and the child cannot contact a desktop portal.
use super::scene::{app_with, Fixture, Scratch};
use super::SettingsTab;
use crate::{
    model::Page,
    settings::{Appearance, Style},
    App,
};
use pkgdeck_core::{backends::ProjectSettings, host::Host};
use serde_json::json;
use std::{env, fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

const ROOT: &str = "PKGDECK_TEST_PICKER";

#[test]
fn file_and_folder_pickers_apply_only_the_returned_selection() {
    if let Some(root) = env::var_os(ROOT) {
        let root = Path::new(&root);
        assert_eq!(root.parent(), Some(env::temp_dir().as_path()));
        assert_eq!(env::var_os("PATH").as_deref(), Some(root.as_os_str()));
        let accept = env::var_os("HOME").is_some();
        choose_file(root, accept);
        choose_folder(root, accept);
        return;
    }
    let thread = std::thread::current();
    let test = thread.name().expect("test name");
    for accept in [true, false] {
        let scratch = Scratch::new("picker");
        let dir = &scratch.0;
        let zenity = dir.join("zenity");
        fs::write(
            &zenity,
            r#"#!/bin/sh
set -eu
printf '%s\n' "$PWD" "$@" > "$PKGDECK_TEST_PICKER/call"
[ -f "$PKGDECK_TEST_PICKER/result" ] || exit 1
read -r result < "$PKGDECK_TEST_PICKER/result"
printf '%s\n' "$result"
"#,
        )
        .expect("write picker");
        fs::set_permissions(&zenity, fs::Permissions::from_mode(0o700)).expect("picker executable");
        fs::create_dir(dir.join("start")).expect("start directory");
        let mut command = Command::new(env::current_exe().expect("test binary"));
        command
            .args(["--exact", test, "--nocapture"])
            .current_dir(dir.join("start"))
            .env(ROOT, dir)
            .env("PATH", dir)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("XDG_CACHE_HOME", dir.join("cache"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("XDG_RUNTIME_DIR", dir)
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/nonexistent/pkgdeck-test-bus",
            )
            .env_remove("HOME")
            .env_remove("FLATPAK_ID")
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET");
        if accept {
            command.env("HOME", dir);
        }
        let output = command.output().expect("run isolated picker");
        assert!(
            output.status.success() && dir.join("call").exists(),
            "picker accepted={accept}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn app(page: Page) -> App {
    app_with(page, Style::Modern, Appearance::Light, json!([]))
}

fn choose_file(root: &Path, accept: bool) {
    let mut app = app(Page::Installed);
    app.retry_source("apt");
    assert!(app.busy);
    app.ui.open_dialog = true;
    if accept {
        fs::write(root.join("result"), "/tmp/Demo package.deb\n").expect("file choice");
    } else {
        for source in &mut app.catalog {
            source.available = false;
        }
    }
    let mut f = Fixture::new(app, [1000., 780.]);
    f.click("Choose file…");
    let command = fs::read_to_string(root.join("call")).expect("requested a file");
    assert!(command.contains("--file-selection"));
    assert!(!command.contains("--directory"));
    assert_eq!(command.contains("--file-filter"), accept, "{command}");
    if accept {
        assert!(
            command.contains("*.deb") && command.contains("*.AppImage"),
            "{command}"
        );
    }
    f.read_app(|app| {
        assert!(!app.ui.open_dialog);
        assert_eq!(app.opening, accept);
    });
    f.change_app(App::cancel);
    fs::remove_file(root.join("call")).expect("clear picker log");
}

fn choose_folder(root: &Path, accept: bool) {
    let mut app = app(Page::Settings);
    app.ui.settings_tab = SettingsTab::Clean;
    app.settings.setup_asked = true;
    let host = Host::current();
    let before = ProjectSettings::load(&host);
    let chosen = root.join("My Projects");
    if accept {
        fs::create_dir(&chosen).expect("project folder");
        fs::write(root.join("result"), format!("{}\n", chosen.display()))
            .expect("directory choice");
    }
    let mut f = Fixture::new(app, [1200., 2200.]);
    f.click("Add folder");
    let command = fs::read_to_string(root.join("call")).expect("requested a folder");
    assert!(command.contains("--directory") && command.contains("--file-selection"));
    let start = if accept {
        root.to_owned()
    } else {
        root.join("start")
    };
    assert_eq!(command.lines().next(), start.to_str());
    let mut expected = before;
    if accept {
        expected.add_folder(chosen);
    }
    assert_eq!(ProjectSettings::load(&host), expected);
    assert_eq!(
        ProjectSettings::path(&host).expect("config file").exists(),
        accept
    );
}
