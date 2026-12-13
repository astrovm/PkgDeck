use super::*;
use clean::{save_changed, shown_folder};
use durations::{duration_unit, HOUR_UNITS, MINUTE_UNITS, PROJECT_HOURS, PROJECT_RANGE};
use gpui::{TestAppContext, VisualTestContext};
use policies::{automatic_sources, shown_sources, waiting_sources};

#[test]
fn sources_leave_out_managers_that_only_clean() {
    let catalog: Vec<model::Source> = serde_json::from_value(serde_json::json!([
        {"source":"apt", "available":true, "capabilities":["clean","upgrade"]},
        {"source":"projects", "available":true, "capabilities":["clean"]},
        {"source":"dev-caches", "available":true, "capabilities":["clean"]}
    ]))
    .expect("test fixture");
    assert_eq!(
        shown_sources(&catalog)
            .iter()
            .map(|source| source.source.as_str())
            .collect::<Vec<_>>(),
        ["apt"]
    );
}

#[test]
fn project_waits_have_fine_stops_and_read_naturally() {
    assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 168)], 168);
    // A typed wait shows on the nearest stop.
    assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 200)], 168);
    assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 0)], 6);
    assert_eq!(PROJECT_HOURS[model::nearest(&PROJECT_HOURS, 99_999)], 8760);
    assert!(PROJECT_HOURS.windows(2).all(|pair| pair[0] < pair[1]));
    let said: Vec<_> = PROJECT_HOURS
        .iter()
        .map(|hours| model::minutes_text(hours * 60))
        .collect();
    assert_eq!(
        said,
        [
            "6 hours", "12 hours", "1 day", "2 days", "3 days", "4 days", "5 days", "6 days",
            "1 week", "2 weeks", "3 weeks", "1 month", "2 months", "3 months", "4 months",
            "5 months", "6 months", "9 months", "1 year"
        ]
    );
    assert!(PROJECT_RANGE.contains(&PROJECT_HOURS[0]));
    assert!(PROJECT_RANGE.contains(&PROJECT_HOURS[PROJECT_HOURS.len() - 1]));
    // The unit follows the value, unless one was picked that fits it.
    assert_eq!(duration_unit(&HOUR_UNITS, 36, None), 0);
    assert_eq!(duration_unit(&HOUR_UNITS, 48, None), 1);
    assert_eq!(duration_unit(&HOUR_UNITS, 336, None), 2);
    assert_eq!(duration_unit(&HOUR_UNITS, 336, Some(1)), 1);
    assert_eq!(duration_unit(&HOUR_UNITS, 36, Some(1)), 0);
    assert_eq!(duration_unit(&HOUR_UNITS, 36, Some(9)), 0);
    assert_eq!(duration_unit(&MINUTE_UNITS, 90, None), 0);
}

#[test]
fn folders_are_shown_from_the_home() {
    let home = Path::new("/home/me");
    assert_eq!(shown_folder(home, Some(home)), "~");
    assert_eq!(
        shown_folder(Path::new("/home/me/code"), Some(home)),
        "~/code"
    );
    assert_eq!(
        shown_folder(Path::new("/srv/code"), Some(home)),
        "/srv/code"
    );
    assert_eq!(
        shown_folder(Path::new("/home/meg"), Some(home)),
        "/home/meg"
    );
    assert_eq!(
        shown_folder(Path::new("/home/me/code"), None),
        "/home/me/code"
    );
}

fn app() -> App {
    crate::app::test_app(crate::app::Launch::default())
}

fn sources(json: serde_json::Value) -> Vec<model::Source> {
    serde_json::from_value(json).expect("valid source catalog")
}

#[test]
fn background_checks_off_also_stop_starting_at_login() {
    let folder = std::env::temp_dir().join(format!("pkgdeck-autostart-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("test fixture");
    let file = folder.join("pkgdeck.desktop");
    std::fs::write(&file, "[Desktop Entry]\n").expect("test fixture");
    let mut on = app();
    on.c().use_autostart_path(file.clone());
    on.settings.background_mode = true;
    on.settings.autostart = true;
    assert!(set_background(&mut on, false));
    assert!(!on.settings.background_mode);
    assert!(!on.settings.autostart);
    assert!(!file.exists());
    // Turning them on leaves starting at login as it was.
    on.settings.autostart = true;
    assert!(set_background(&mut on, true));
    assert!(on.settings.background_mode && on.settings.autostart);
    std::fs::remove_dir_all(&folder).expect("test fixture");
    // Starting at login that can't be undone keeps the checks on.
    let mut stuck = app();
    stuck.settings.background_mode = true;
    stuck.settings.autostart = true;
    assert!(!set_background(&mut stuck, false));
    assert!(stuck.settings.background_mode && stuck.settings.autostart);
}

#[test]
fn only_found_turned_on_sources_that_update_and_can_wait_are_listed_by_name() {
    let catalog = sources(serde_json::json!([
        {"source":"snap", "available":true, "capabilities":["upgrade"]},
        {"source":"flatpak", "available":true, "capabilities":["upgrade"]},
        {"source":"apt", "available":true, "capabilities":["upgrade"]},
        {"source":"npm", "available":true, "capabilities":["clean"]},
        {"source":"pip", "available":true, "capabilities":["upgrade"]},
        {"source":"brew", "available":false, "capabilities":["upgrade"]}
    ]));
    let enabled = ["snap", "flatpak", "apt", "npm", "brew"]
        .map(String::from)
        .into();
    assert_eq!(waiting_sources(&catalog, &enabled), ["flatpak", "snap"]);
}

#[test]
fn project_settings_are_saved_only_when_changed_and_say_why_not() {
    use pkgdeck_core::host::Runtime;
    use std::collections::BTreeMap;
    let config = std::env::temp_dir().join(format!("pkgdeck-clean-{}", std::process::id()));
    let host = Host::new(
        Runtime::Native,
        BTreeMap::from([("XDG_CONFIG_HOME".into(), config.clone().into_os_string())]),
    );
    let before = ProjectSettings::default();
    assert_eq!(save_changed(&host, &before, &before), None);
    assert!(!config.exists());
    let mut changed = before.clone();
    changed.hours += 24;
    assert_eq!(save_changed(&host, &changed, &before), Some(None));
    assert_eq!(ProjectSettings::load(&host), changed);
    std::fs::remove_dir_all(&config).expect("test fixture");
    // Without a home there is nowhere to keep them.
    let homeless = Host::new(Runtime::Native, BTreeMap::new());
    assert_eq!(
        save_changed(&homeless, &changed, &before),
        Some(Some("Couldn't save: no home folder".into()))
    );
}

#[test]
fn automatic_updates_list_found_turned_on_sources_that_update_by_name() {
    let catalog = sources(serde_json::json!([
        {"source":"snap", "available":true, "capabilities":["upgrade"]},
        {"source":"flatpak", "available":true, "capabilities":["upgrade"]},
        {"source":"npm", "available":true, "capabilities":["clean"]},
        {"source":"brew", "available":false, "capabilities":["upgrade"]},
        {"source":"pip", "available":true, "capabilities":["upgrade"]}
    ]));
    let enabled = ["snap", "flatpak", "npm", "brew"].map(String::from).into();
    assert_eq!(automatic_sources(&catalog, &enabled), ["flatpak", "snap"]);
}

#[test]
fn waits_installation_and_update_permission_are_independent() {
    let mut app = app();
    app.settings.system_approval.clear();
    app.settings.auto_update = false;
    assert!(!policies::password_visible(&app));
    app.settings.auto_update = true;
    assert!(policies::password_visible(&app));
    assert_eq!(policies::install_state(&app, "apt"), (false, false));
    assert_eq!(policies::install_state(&app, "npm"), (true, true));
    app.settings.system_approval = "fixture".into();
    assert_eq!(policies::install_state(&app, "apt"), (true, true));
    policies::set_install(&mut app, "npm", false);
    policies::set_wait(&mut app, "flatpak", false);
    policies::set_wait(&mut app, "flatpak", false);
    assert_eq!(app.settings.manual_sources, ["npm"]);
    assert_eq!(app.release_wait.skipped, ["flatpak"]);
    assert_eq!(policies::install_state(&app, "npm"), (false, true));
    policies::set_wait(&mut app, "flatpak", true);
    assert!(app.release_wait.skipped.is_empty());
    app.settings.auto_update = false;
    assert!(policies::password_visible(&app));
}

#[test]
fn start_at_login_requires_background_checks_and_a_successful_write() {
    let folder = std::env::temp_dir().join(format!("pkgdeck-login-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("create login fixture");
    let blocked = folder.join("blocked");
    std::fs::write(&blocked, "").expect("block login directory");
    let mut app = app();
    for (background, path, works) in [
        (false, folder.join("off.desktop"), false),
        (true, blocked.join("pkgdeck.desktop"), false),
        (true, folder.join("pkgdeck.desktop"), true),
    ] {
        app.settings.background_mode = background;
        app.settings.autostart = false;
        app.c().use_autostart_path(path.clone());
        policies::set_login(&mut app, true);
        assert_eq!(app.settings.autostart, works, "{path:?}");
        assert_eq!(path.exists(), works);
    }
    std::fs::remove_dir_all(folder).expect("remove login fixture");
}

#[test]
fn tray_hint_and_test_notification_follow_background_mode() {
    use crate::settings::TrayIcon;
    let mut app = app();
    for background in [false, true] {
        app.settings.background_mode = background;
        assert_eq!(
            policies::test_available(&app),
            background && app.platform.notifications_available()
        );
        let hint = policies::tray_hint(background, TrayIcon::Never);
        assert_eq!(hint == NEEDS_BACKGROUND, !background);
        assert_eq!(hint.contains(&keys("Ctrl+Q")), background);
    }
}

#[test]
fn typed_duration_keeps_its_unit_and_rejects_out_of_range_counts() {
    let mut app = app();
    app.release_wait.enabled = true;
    app.release_wait.hours = 168;
    let wait = DurationSetting::Release;
    wait.type_count(&mut app, "2");
    assert_eq!(app.release_wait.hours, 336);
    wait.select(&mut app, 1);
    assert_eq!(app.release_wait.hours, 48);
    wait.select(&mut app, 0);
    assert_eq!(app.release_wait.hours, 2);
    wait.type_count(&mut app, "24");
    wait.type_count(&mut app, "240");
    assert_eq!(app.release_wait.hours, 240);
    wait.type_count(&mut app, "3");
    for text in ["", "0", "99999"] {
        wait.type_count(&mut app, text);
    }
    assert_eq!(app.release_wait.hours, 3);
    wait.select(&mut app, 2);
    assert_eq!(app.release_wait.hours, 504);
    wait.type_count(&mut app, "999");
    assert_eq!(app.release_wait.hours, 504);
    wait.slide(&mut app, 0);
    assert_eq!(app.release_wait.hours, 1);
    wait.slide(&mut app, 14);
    assert_eq!(app.release_wait.hours, 1344);
}

#[test]
fn disabled_interval_ignores_all_edits_and_minutes_have_a_lower_bound() {
    let mut app = app();
    app.settings.background_mode = false;
    app.settings.check_interval = 60;
    let every = DurationSetting::Interval;
    every.slide(&mut app, 0);
    every.type_count(&mut app, "3");
    every.select(&mut app, 2);
    assert_eq!(app.settings.check_interval, 60);
    app.settings.background_mode = true;
    every.select(&mut app, 0);
    assert_eq!(app.settings.check_interval, 15);
    every.type_count(&mut app, "45");
    assert_eq!(app.settings.check_interval, 45);
    every.select(&mut app, 3);
    assert_eq!(app.settings.check_interval, 10080);
}

#[test]
fn slider_pointer_and_keyboard_reach_every_stop() {
    use controls::{slider_key, slider_position};
    let last = PROJECT_HOURS.len() - 1;
    for i in 0..=last {
        assert_eq!(slider_position(i as f32 * 10., last as f32 * 10., last), i);
        assert_eq!(slider_key("end", i, last), Some(last));
        assert_eq!(slider_key("home", i, last), Some(0));
        assert_eq!(slider_key("left", i, last), Some(i.saturating_sub(1)));
        assert_eq!(slider_key("up", i, last), Some((i + 1).min(last)));
        assert_eq!(slider_key("tab", i, last), None);
    }
    assert_eq!(slider_position(-50., 120., last), 0);
    assert_eq!(slider_position(1000., 120., last), last);
    assert_eq!(appearance::roundness_text(0), "Square");
    assert_eq!(appearance::roundness_text(2), "50%");
    assert_eq!(appearance::roundness_text(4), "Default");
}

#[test]
fn custom_accent_retains_hue_while_grey_and_saves_as_hex() {
    let mut app = app();
    let grey = gpui::hsla(0.3, 0., 0.5, 1.);
    appearance::set_custom(&mut app, grey);
    assert_eq!(app.settings.accent, Accent::Custom);
    assert_eq!(app.ui.settings.picker, Some(grey));
    assert_eq!(app.settings.custom_accent, "#808080");
    appearance::set_custom(&mut app, gpui::rgb(0xff8800).into());
    assert_eq!(app.settings.custom_accent, "#ff8800");
}

fn settings_window(
    tab: Tab,
    cx: &mut TestAppContext,
) -> (gpui::Entity<Window>, &mut VisualTestContext) {
    cx.update(crate::ui::window::setup);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut app = app();
        app.page = model::Page::Settings;
        app.window_visible = false;
        app.ui.started = true;
        app.ui.settings_tab = tab;
        app.ui.settings.projects = Some(ProjectSettings::default());
        app.settings.reduce_motion = true;
        app.settings.automatic_style = false;
        app.settings.style = Style::Modern;
        app.settings.background_mode = true;
        app.settings.setup_asked = true;
        app.settings.auto_update = true;
        app.settings.system_approval = "fixture".into();
        app.c()
            .set_approval_error("Couldn't skip the password".into());
        Window::new(app, cx)
    });
    cx.simulate_accessibility_activation();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    (view, cx)
}

fn aria(cx: &mut VisualTestContext, role: &str, name: &str) -> serde_json::Value {
    let json = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("settings accessibility tree");
    let tree: serde_json::Value = serde_json::from_str(&json).expect("accessible nodes");
    tree["nodes"]
        .as_object()
        .expect("node map")
        .values()
        .map(|node| &node["aria"])
        .find(|aria| aria["role"] == role && aria["label"] == name)
        .unwrap_or_else(|| panic!("missing {role} named {name}"))
        .clone()
}

#[gpui::test]
fn worktree_choices_announce_losses_and_start_at_the_safest(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (_view, cx) = settings_window(Tab::Clean, cx);
    for choice in WorktreeProtection::ALL {
        let node = aria(cx, "RadioButton", choice.name());
        assert_eq!(node["description"], choice.description());
        assert_eq!(
            node["toggled"],
            if choice == WorktreeProtection::AnyLocalFiles {
                "True"
            } else {
                "False"
            }
        );
    }
    let slider = aria(cx, "Slider", "Old after, slider");
    for action in ["Increment", "Decrement", "SetValue"] {
        assert!(slider["on_action"]
            .as_array()
            .expect("slider actions")
            .iter()
            .any(|a| a == action));
    }
}

#[gpui::test]
fn password_switch_exposes_approval_and_explains_its_scope(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (_view, cx) = settings_window(Tab::Updates, cx);
    let node = aria(cx, "CheckBox", "Skip the password");
    assert_eq!(node["toggled"], "True");
    assert_eq!(
        node["description"],
        "For automatic updates of system packages"
    );
    let tree = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("settings accessibility tree");
    assert!(tree.contains("Couldn't skip the password"));
}

#[cfg(debug_assertions)]
#[gpui::test]
fn tabs_swatches_and_styles_respond_to_clicks(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = settings_window(Tab::Appearance, cx);
    let click = |cx: &mut VisualTestContext, selector: &'static str| {
        let rect = cx.debug_bounds(selector).expect("settings control");
        cx.simulate_click(rect.center(), gpui::Modifiers::default());
        cx.run_until_parked();
    };
    for accent in Accent::ALL {
        click(cx, accent.name());
        view.read_with(cx, |view, _| assert_eq!(view.app.settings.accent, accent));
        assert_eq!(aria(cx, "RadioButton", accent.name())["toggled"], "True");
    }
    click(cx, "Custom accent");
    assert_eq!(aria(cx, "Button", "Custom accent")["expanded"], true);
    click(cx, "style-Windows 98");
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.settings.style, Style::Retro)
    });
    click(cx, "style-Automatic");
    view.read_with(cx, |view, _| assert!(view.app.settings.automatic_style));
    for (selector, tab) in [
        ("Settings-Updates", Tab::Updates),
        ("Settings-Sources", Tab::Sources),
        ("Settings-Clean", Tab::Clean),
        ("Settings-About", Tab::About),
        ("Settings-Appearance", Tab::Appearance),
    ] {
        click(cx, selector);
        view.read_with(cx, |view, _| assert_eq!(view.app.ui.settings_tab, tab));
        assert_eq!(aria(cx, "Tab", tab.name())["selected"], true);
    }
}

#[cfg(debug_assertions)]
#[gpui::test]
fn interval_supports_pointer_keyboard_and_text_input(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = settings_window(Tab::Updates, cx);
    let track = cx
        .debug_bounds("Check every-slider")
        .expect("check interval slider");
    cx.simulate_click(track.center(), gpui::Modifiers::default());
    cx.simulate_keystrokes("end");
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.settings.check_interval, 10080)
    });
    cx.simulate_keystrokes("home left");
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.settings.check_interval, 15)
    });
    let editor = cx
        .debug_bounds("Check every-field")
        .expect("interval number field");
    cx.simulate_click(editor.center(), gpui::Modifiers::default());
    view.update_in(cx, |view, _, cx| {
        let input = &view.inputs[&Field::Setting("Check every")];
        input.update(cx, crate::ui::input::Input::select_all);
    });
    cx.simulate_input("42");
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.settings.check_interval, 42)
    });
}

#[cfg(debug_assertions)]
mod interaction;
#[cfg(debug_assertions)]
mod layout;

#[test]
fn duration_counts_keep_only_five_ascii_digits_and_respect_each_units_limit() {
    let mut app = app();
    app.release_wait.enabled = true;
    let wait = DurationSetting::Release;
    app.release_wait.hours = 1;
    for (text, hours) in [
        (" a３0x0_4h2!0９7", 420),
        ("00000", 420),
        ("8760", 8760),
        ("8761", 8760),
        ("1", 1),
    ] {
        wait.type_count(&mut app, text);
        assert_eq!(app.release_wait.hours, hours, "{text}");
        assert_eq!(app.ui.settings.units, [None, Some(0), None]);
    }
    wait.select(&mut app, 2);
    wait.type_count(&mut app, "52");
    assert_eq!(app.release_wait.hours, 8736);
    wait.type_count(&mut app, "53");
    assert_eq!(app.release_wait.hours, 8736);
    wait.slide(&mut app, 5);
    assert_eq!(app.release_wait.hours, 48);
    assert_eq!(app.ui.settings.units, [None; 3]);

    let interval = DurationSetting::Interval;
    app.settings.background_mode = true;
    app.settings.check_interval = 15;
    for (text, minutes) in [("10080", 10080), ("10081", 10080), ("1", 15), ("16", 16)] {
        interval.type_count(&mut app, text);
        assert_eq!(app.settings.check_interval, minutes);
    }
    app.release_wait.enabled = false;
    for setting in [wait, DurationSetting::Projects] {
        setting.type_count(&mut app, "123");
        setting.select(&mut app, 1);
        setting.slide(&mut app, 0);
    }
    assert_eq!(app.release_wait.hours, 48);
    assert_eq!(app.ui.settings.projects, None);
    assert_eq!(app.ui.settings.units, [Some(0), None, None]);
}

#[test]
fn slider_stops_round_at_half_steps_even_with_a_collapsed_track() {
    use controls::{slider_key, slider_position};
    for (x, stop) in [(4.99, 0), (5., 1), (14.99, 1), (15., 2), (35., 4)] {
        assert_eq!(slider_position(x, 40., 4), stop);
    }
    assert_eq!(slider_position(0.4, 0., 10), 4);
    assert_eq!(slider_position(8., 10., 0), 0);
    assert_eq!(slider_key("right", 0, 4), Some(1));
    assert_eq!(slider_key("down", 4, 4), Some(3));
}

#[test]
fn a_failed_check_without_capabilities_can_be_retried_but_cannot_update() {
    let catalog = sources(serde_json::json!([
        {"source":"snap", "available":false, "check_failed":true, "capabilities":[]},
        {"source":"apt", "available":true, "capabilities":["clean","upgrade"]},
        {"source":"flatpak", "available":false, "capabilities":[]},
        {"source":"macos-apps", "available":true, "capabilities":["upgrade"]},
        {"source":"fwupd", "available":true, "capabilities":["upgrade"]},
        {"source":"projects", "available":true, "capabilities":["clean"]}
    ]));
    let enabled = catalog.iter().map(|entry| entry.source.clone()).collect();
    assert_eq!(
        shown_sources(&catalog)
            .into_iter()
            .map(|entry| entry.source)
            .collect::<Vec<_>>(),
        ["apt", "fwupd", "macos-apps", "snap"]
    );
    assert_eq!(automatic_sources(&catalog, &enabled), ["apt"]);
    assert!(waiting_sources(&catalog, &enabled).is_empty());
}

#[gpui::test]
fn slider_accessibility_actions_apply_only_valid_stops(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    use gpui::{accesskit::ActionData, AccessibleAction::*};

    let (view, cx) = settings_window(Tab::Updates, cx);
    let stops = model::INTERVALS;
    let last = stops.len() - 1;
    for (action, at, number, expected) in [
        (Increment, 2, None, Some(3)),
        (Increment, last, None, Some(last)),
        (Decrement, 2, None, Some(1)),
        (Decrement, 0, None, Some(0)),
        (SetValue, 0, Some(2.49), Some(2)),
        (SetValue, last, Some(2.5), Some(3)),
        (SetValue, 2, Some(-1.), Some(0)),
        (SetValue, 2, Some(1000.), Some(last)),
        (SetValue, 2, Some(f64::NAN), None),
        (SetValue, 2, Some(f64::INFINITY), None),
        (SetValue, 2, None, None),
    ] {
        view.update(cx, |view, _| {
            view.app.settings.check_interval = stops[at] as i32;
        });
        let called = std::rc::Rc::new(std::cell::Cell::new(None));
        let observed = called.clone();
        let handle =
            controls::slider_action(action, at, last, view.downgrade(), move |view, next, _| {
                assert!(observed.replace(Some(next)).is_none());
                DurationSetting::Interval.slide(&mut view.app, next);
            });
        cx.update(|window, cx| handle(number.map(ActionData::NumericValue).as_ref(), window, cx));
        assert_eq!(called.get(), expected, "{action:?} at {at}, {number:?}");
        view.read_with(cx, |view, _| {
            assert_eq!(
                view.app.settings.check_interval,
                stops[expected.unwrap_or(at)] as i32
            );
        });
    }
}

#[gpui::test]
fn settings_ignore_a_slider_accessibility_action_after_quit(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = settings_window(Tab::Updates, cx);
    let stops = model::INTERVALS;
    let change = controls::slider_action(
        gpui::AccessibleAction::Increment,
        1,
        stops.len() - 1,
        view.downgrade(),
        |view, next, _| DurationSetting::Interval.slide(&mut view.app, next),
    );
    view.update(cx, |view, _| {
        view.app.settings.check_interval = stops[1] as i32;
        view.app.quit();
    });
    cx.update(|window, cx| change(None, window, cx));
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.settings.check_interval, stops[1] as i32);
    });
}
