use super::*;
use crate::settings::{FoundUpdates, Store, TrayIcon};
use pkgdeck_core::release_wait::ReleaseWait;
use std::time::{Duration, Instant};

fn settle(app: &mut App) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while *app.ctl.needs_poll() {
        assert!(Instant::now() < deadline, "synthetic worker did not finish");
        app.c().poll();
        app.react();
        std::thread::yield_now();
    }
}

fn catalog(app: &mut App) {
    catalog_with(app, "flatpak");
}

fn catalog_with(app: &mut App, source: &str) {
    settle(app);
    let data = json!([
        {"source":"apt","available":true,"capabilities":["upgrade"]},
        {"source":source,"available":true,"capabilities":["upgrade"]},
        {"source":"snap","available":false,"check_failed":true,"summary":"Snap failed","capabilities":[]}
    ]);
    app.c().set_source_catalog(data.to_string().into());
    app.react();
}

#[test]
fn setup_respects_background_checks_and_reports_the_synthetic_approval_failure() {
    let mut app = settings(Tab::About);
    app.ui.setup_open = true;
    app.settings.background_mode = false;
    let mut f = fixture(app);
    let name = "Update automatically";
    let off = aria(&mut f.cx, "CheckBox", name);
    assert_eq!(off["description"], NEEDS_BACKGROUND);
    assert!(!actionable(&off, "Click"));
    click(&mut f, name);
    assert!(!read(&f, |app| app.ctl.auto_update()));
    update(&mut f, |app| app.settings.background_mode = true);
    click(&mut f, name);
    read(&f, |app| {
        assert!(app.settings.auto_update && app.ctl.auto_update())
    });
    click(&mut f, "Skip the password");
    update(&mut f, settle);
    let error = "PkgDeck's system helper is not installed";
    assert!(has(&mut f, "Alert", error));
    assert_eq!(
        aria(&mut f.cx, "CheckBox", "Skip the password")["toggled"],
        "False"
    );
    read(&f, |app| {
        assert!(app.settings.system_approval.is_empty());
        assert_eq!(app.ctl.approval_error().to_string(), error);
    });
    click(&mut f, name);
    read(&f, |app| {
        assert!(!app.settings.auto_update && !app.ctl.auto_update())
    });
    assert!(!actionable(
        &aria(&mut f.cx, "CheckBox", "Skip the password"),
        "Click"
    ));
}

#[test]
fn checks_gate_notifications_and_wait_reasons_and_announce_the_exact_count() {
    let mut app = settings(Tab::Updates);
    let dir = Scratch::new("login");
    let startup = dir.0.join("pkgdeck.desktop");
    app.c().use_autostart_path(startup.clone());
    app.background.last_check = Some(100);
    app.background.available = 2;
    app.background.waiting = Some("battery".into());
    app.settings.auto_update = true;
    app.release_wait_error = Some("Could not persist the wait".into());
    let mut f = fixture(app);
    let checked = model::short_datetime(100);
    let waiting = "Updates wait for the charger";
    assert!(has(
        &mut f,
        "Status",
        &format!("Checked {checked}, 2 updates")
    ));
    assert!(has(&mut f, "Status", waiting));
    assert!(has(&mut f, "Status", "Could not persist the wait"));
    assert!(!read(&f, |app| app.platform.permission_needed()));
    click(&mut f, "Test notification");
    let expected = [(
        "PkgDeck test".to_string(),
        "Notifications are working.".to_string(),
    )];
    assert_eq!(read(&f, |app| app.platform.recorded()), expected);
    for enabled in [true, false, true] {
        click(&mut f, "Start at login");
        assert_eq!(read(&f, |app| app.settings.autostart), enabled);
        assert_eq!(startup.is_file(), enabled);
    }
    click(&mut f, "Background checks");
    assert!(!startup.exists());
    assert!(!read(&f, |app| app.settings.autostart));
    assert!(!has(&mut f, "Status", waiting));
    for (role, label, action) in [
        ("CheckBox", "Start at login", "Click"),
        ("Button", "Test notification", "Click"),
        ("Slider", "Check every, slider", "Increment"),
        ("TextInput", "Check every, number", "Focus"),
        ("RadioButton", "Minutes", "Click"),
    ] {
        assert!(
            !actionable(&aria(&mut f.cx, role, label), action),
            "{label}"
        );
    }
    for control in [
        "Test notification",
        "Check every-slider",
        "Check every-Minutes",
    ] {
        click(&mut f, control);
    }
    read(&f, |app| {
        assert!(!app.settings.background_mode);
        assert_eq!(app.settings.check_interval, 360);
        assert_eq!(app.platform.recorded(), expected);
    });
    update(&mut f, |app| app.background.available = 1);
    click(&mut f, "Background checks");
    assert!(has(
        &mut f,
        "Status",
        &format!("Checked {checked}, 1 update")
    ));
    assert!(has(&mut f, "Status", waiting));
    click(&mut f, "When updates are found-Do nothing");
    assert!(!has(&mut f, "Status", waiting));
    assert_eq!(
        read(&f, |app| app.settings.found_updates()),
        FoundUpdates::Nothing
    );
    click(&mut f, "When updates are found-Notify me");
    assert_eq!(
        read(&f, |app| app.settings.found_updates()),
        FoundUpdates::Notify
    );
    assert!(!has(&mut f, "Status", waiting));
}

#[test]
fn retry_replaces_failed_sources_and_writes_disable_all_manager_switches() {
    let mut app = settings(Tab::Sources);
    catalog(&mut app);
    let mut f = fixture(app);
    assert!(has(&mut f, "Alert", "Snap failed"));
    assert!(has(&mut f, "Button", "Retry"));
    click(&mut f, "source-flatpak");
    assert!(!actionable(&aria(&mut f.cx, "CheckBox", "APT"), "Click"));
    assert!(actionable(&aria(&mut f.cx, "CheckBox", "Flatpak"), "Click"));
    click(&mut f, "source-apt");
    read(&f, |app| {
        assert!(app.enabled_sources().contains("apt"));
        assert!(!app.enabled_sources().contains("flatpak"));
    });
    update(&mut f, |app| {
        app.writing = true;
        app.busy = true;
    });
    for name in ["APT", "Flatpak", "Snap"] {
        assert!(!actionable(&aria(&mut f.cx, "CheckBox", name), "Click"));
    }
    assert!(!actionable(
        &aria(&mut f.cx, "Button", "Repositories"),
        "Click"
    ));
    click(&mut f, "source-flatpak");
    click(&mut f, "Repositories");
    read(&f, |app| {
        assert!(!app.ui.repos_open);
        assert!(!app.enabled_sources().contains("flatpak"));
    });
    update(&mut f, |app| {
        app.writing = false;
        app.busy = false;
    });
    click(&mut f, "source-flatpak");
    assert!(read(&f, |app| app.settings.source_list.is_empty()));
    click(&mut f, "Retry");
    assert!(read(&f, |app| *app.ctl.needs_poll()));
    update(&mut f, settle);
    assert!(read(&f, |app| app.catalog.is_empty()));
    assert!(!has(&mut f, "Alert", "Snap failed"));
    assert!(has(&mut f, "Status", "Looking for package managers…"));
}

fn reopen(dir: &Path) -> App {
    let (store, settings) = Store::open(Some(dir.to_owned()), None);
    let mut app = App::with_controller(
        pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
            Ok(pkgdeck_core::engine::Engine::default())
        }),
        settings,
        store,
        crate::platform::Platform::start(|| {}),
        crate::app::Launch::default(),
    );
    app.platform.record_notifications();
    app.platform.record_links();
    app.settings.tray_icon = TrayIcon::Never;
    app.settings.reduce_motion = true;
    app.settings.automatic_style = false;
    app.page = model::Page::Settings;
    app.ui.settings_tab = Tab::Updates;
    catalog_with(&mut app, "npm");
    app
}

#[test]
fn install_and_release_wait_exceptions_are_independent_across_restarts() {
    let dir = Scratch::new("policies");
    let mut f = fixture(reopen(&dir.0));
    click(&mut f, "When updates are found-Install them");
    assert!(has(&mut f, "Group", "Install from"));
    let apt = aria(&mut f.cx, "CheckBox", "APT");
    assert_eq!(apt["description"], "Needs Skip the password");
    assert!(!actionable(&apt, "Click"));
    click(&mut f, "install-apt");
    assert!(read(&f, |app| app.ctl.manual_sources().is_empty()));
    click(&mut f, "install-npm");
    click(&mut f, "Allow removals");
    click(&mut f, "Wait for the charger");
    read(&f, |app| {
        assert!(!app.ctl.waits().battery);
        assert!(app.ctl.waits().metered);
        assert_eq!(app.ctl.manual_sources(), ["npm"]);
    });
    if cfg!(target_os = "linux") {
        click(&mut f, "Wait on metered connections");
    }
    click(&mut f, "Wait for new releases");
    assert!(read(&f, |app| app.release_wait.applies_to("npm")));
    click(&mut f, "wait-npm");
    click(&mut f, "Wait-Weeks");
    click(&mut f, "Wait-field");
    replace(&mut f, "Wait", "3");
    click(&mut f, "Wait for new releases");
    assert!(!has(&mut f, "Slider", "Wait, slider"));
    click(&mut f, "Wait for new releases");
    let wait = ReleaseWait {
        enabled: true,
        hours: 504,
        skipped: vec!["npm".into()],
    };
    assert_eq!(read(&f, |app| app.release_wait.clone()), wait);
    update(&mut f, |app| {
        app.tick(Instant::now());
    });
    let reopened = reopen(&dir.0);
    assert_eq!(reopened.release_wait, wait);
    assert_eq!(reopened.settings.manual_sources, ["npm"]);
    assert_eq!(reopened.ctl.manual_sources(), ["npm"]);
    assert!(reopened.ctl.auto_update());
    assert!(!reopened.settings.allow_removals);
    assert!(!reopened.ctl.waits().battery);
    assert_eq!(reopened.ctl.waits().metered, !cfg!(target_os = "linux"));
    let mut f = fixture(reopened);
    click(&mut f, "wait-npm");
    assert!(read(&f, |app| app.release_wait.applies_to("npm")));
    assert_eq!(read(&f, |app| app.settings.manual_sources.clone()), ["npm"]);
    click(&mut f, "install-npm");
    click(&mut f, "Allow removals");
    click(&mut f, "Wait for the charger");
    if cfg!(target_os = "linux") {
        click(&mut f, "Wait on metered connections");
    }
    read(&f, |app| {
        assert!(app.ctl.manual_sources().is_empty());
        assert!(app.settings.allow_removals);
        assert!(app.ctl.waits().battery && app.ctl.waits().metered);
    });
}

#[test]
fn dragging_the_wait_across_the_interval_updates_only_the_wait_and_saves_on_release() {
    let dir = Scratch::new("drag");
    let mut app = reopen(&dir.0);
    app.release_wait.enabled = true;
    DurationSetting::Release.type_count(&mut app, "1");
    app.tick(Instant::now());
    assert!(!dir.0.join("release-wait.json").exists(), "unchanged wait");
    let mut f = fixture(app);
    let slider = bounds(&mut f, "Wait-slider");
    let other = bounds(&mut f, "Check every-slider");
    let start = point(slider.left() + px(1.), slider.center().y);
    let end = point(other.right() + px(20.), other.center().y);
    let left = MouseButton::Left;
    let mods = Modifiers::none();
    f.cx.simulate_mouse_move(start, None, mods);
    f.cx.simulate_mouse_down(start, left, mods);
    assert_eq!(read(&f, |app| app.release_wait.hours), 1);
    f.cx.simulate_mouse_move(point(start.x + px(15.), start.y), left, mods);
    f.cx.simulate_mouse_move(slider.center(), left, mods);
    f.draw();
    assert_eq!(read(&f, |app| app.release_wait.hours), 96);
    f.cx.simulate_mouse_move(end, left, mods);
    update(&mut f, |app| {
        assert!(app.dragging);
        assert_eq!(app.release_wait.hours, 1344);
        assert_eq!(app.settings.check_interval, 360);
        app.tick(Instant::now());
    });
    let path = dir.0.join("release-wait.json");
    assert!(!path.exists());
    f.cx.simulate_mouse_up(end, left, mods);
    update(&mut f, |app| {
        assert!(!app.dragging);
        app.tick(Instant::now());
    });
    assert_eq!(
        ReleaseWait::load(&path),
        ReleaseWait {
            enabled: true,
            hours: 1344,
            skipped: vec![]
        }
    );
    assert_eq!(read(&f, |app| app.settings.check_interval), 360);
}

fn notification_window(tray: bool, available: bool, needs_permission: bool) -> Fixture {
    let mut app = settings(Tab::Updates);
    app.settings.background_mode = true;
    app.platform.notification_fixture = Some(crate::platform::NotificationFixture {
        tray,
        available,
        needs_permission,
        requests: Default::default(),
        settings_opened: Default::default(),
    });
    fixture(app)
}

#[test]
fn tray_selection_survives_turning_background_checks_back_on() {
    let mut f = notification_window(true, true, false);
    let selector = if cfg!(target_os = "macos") {
        "Menu bar icon-With updates"
    } else {
        "Tray icon-With updates"
    };
    assert_eq!(aria(&mut f.cx, "RadioButton", "Never")["toggled"], "True");
    assert!(f.button_enabled("Test notification"));
    click(&mut f, "Background checks");
    assert!(!f.button_enabled("Test notification"));
    click(&mut f, selector);
    assert_eq!(read(&f, |app| app.settings.tray_icon), TrayIcon::Updates);
    click(&mut f, "Background checks");
    assert!(f.button_enabled("Test notification"));
    for (name, state) in [
        ("Always", "False"),
        ("With updates", "True"),
        ("Never", "False"),
    ] {
        assert_eq!(aria(&mut f.cx, "RadioButton", name)["toggled"], state);
    }
}

#[test]
fn missing_desktop_services_explain_why_notifications_are_unavailable() {
    let mac = cfg!(target_os = "macos");
    for (tray, warning) in [
        (
            false,
            if mac {
                "No menu bar icon, so no notifications"
            } else {
                "No system tray, so no notifications"
            },
        ),
        (
            true,
            if mac {
                "Off in System Settings"
            } else {
                "This system tray can't show notifications"
            },
        ),
    ] {
        let mut f = notification_window(tray, false, false);
        assert!(has(&mut f, "Status", warning));
        assert!(!has(&mut f, "Button", "Notification settings"));
        assert_eq!(
            actionable(&aria(&mut f.cx, "CheckBox", "Start at login"), "Click"),
            tray
        );
        let name = "Test notification";
        assert!(!actionable(&aria(&mut f.cx, "Button", name), "Click"));
        click(&mut f, name);
        assert!(read(&f, |app| app.platform.recorded().is_empty()));
        if !tray {
            let login = Scratch::new("no-tray");
            update(&mut f, |app| {
                app.c().use_autostart_path(login.0.join("denied.desktop"));
                policies::set_login(app, true);
            });
            assert!(!read(&f, |app| app.settings.autostart));
        }
    }
}

#[test]
fn permission_controls_send_the_requested_action_to_the_desktop() {
    let mut f = notification_window(true, true, true);
    let warning = "Allow PkgDeck to show its own icon";
    assert!(has(&mut f, "Status", warning));
    click(&mut f, "Notification settings");
    click(&mut f, "Test notification");
    update(&mut f, |app| {
        let desktop = app.platform.notification_fixture.as_mut().expect("desktop");
        assert_eq!(desktop.settings_opened.get(), 1);
        assert_eq!(desktop.requests.get(), 1);
        desktop.needs_permission = false;
    });
    assert!(!has(&mut f, "Status", warning));
    assert!(!has(&mut f, "Button", "Notification settings"));
    click(&mut f, "Test notification");
    read(&f, |app| {
        let desktop = app.platform.notification_fixture.as_ref().expect("desktop");
        assert_eq!(desktop.requests.get(), 1);
        assert_eq!(app.platform.recorded().len(), 2);
    });
}

#[test]
fn leaving_the_updates_tab_disarms_a_pressed_wait_slider() {
    let mut app = settings(Tab::Updates);
    app.release_wait.enabled = true;
    let mut f = fixture(app);
    let track = bounds(&mut f, "Wait-slider");
    let position = track.center();
    let left = MouseButton::Left;
    let mods = Modifiers::none();
    f.cx.simulate_mouse_down(position, left, mods);
    assert_eq!(read(&f, |app| app.release_wait.hours), 96);
    update(&mut f, |app| app.ui.settings_tab = Tab::About);
    let other = point(track.right(), position.y);
    f.cx.simulate_mouse_move(other, left, mods);
    f.cx.simulate_mouse_up(other, left, mods);
    f.draw();
    read(&f, |app| {
        assert_eq!(app.ui.settings_tab, Tab::About);
        assert!(!app.dragging);
        assert_eq!(app.release_wait.hours, 96);
    });
}

#[test]
fn setup_without_a_tray_does_not_offer_an_unusable_login_switch() {
    let mut f = notification_window(false, false, false);
    update(&mut f, |app| {
        app.ui.settings_tab = Tab::About;
        app.ui.setup_open = true;
    });
    assert!(has(&mut f, "Button", "Done"));
    assert!(!has(&mut f, "CheckBox", "Start at login"));
    click(&mut f, "Done");
    update(&mut f, |app| app.ui.settings_tab = Tab::Updates);
    assert!(has(&mut f, "CheckBox", "Start at login"));
}
