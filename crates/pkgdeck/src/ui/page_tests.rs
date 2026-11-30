//! Exercise the page headers with the real widgets and synthetic controller.
use super::*;
use crate::{
    app::Launch,
    model::{Page, Source},
    platform::Platform,
    settings::Store,
};
use egui_kittest::{
    kittest::{NodeT, Queryable},
    Harness,
};
use pkgdeck_app::controller::ffi::create_synthetic_controller;
use serde_json::{json, Value};

fn row(kind: &str) -> Row {
    serde_json::from_value(json!({
        "kind": kind, "name": "fixture", "display_name": "Fixture package",
        "source": "apt", "scope": "system", "installed": "1.0",
        "available": true, "summary": "Fixture summary", "preview": "Fixture preview",
        "cleanup_kind": "package_cache", "capabilities": ["search", "install"]
    }))
    .unwrap()
}

fn app(row: &Row, page: Page) -> App {
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    platform.record_links();
    let mut app = App::with_controller(
        create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
        settings,
        store,
        platform,
        Launch::default(),
    );
    app.catalog = ["apt", "flatpak"]
        .map(|source| Source {
            source: source.into(),
            available: true,
            capabilities: vec!["search".into(), "install".into(), "remove".into()],
            ..Source::default()
        })
        .to_vec();
    app.rows = vec![row.clone()];
    app.page = page;
    app.invalidate();
    app.refresh_items();
    if !app.items.is_empty() {
        app.choose(0, true);
    }
    app
}

fn draw(
    app: App,
    row: Row,
    width: f32,
    narrow: bool,
    opened: bool,
) -> Harness<'static, (bool, App)> {
    draw_with_fallback(app, row, width, narrow, opened, false)
}

#[test]
fn an_appimage_page_names_its_update_or_its_new_build() {
    for (installed, candidate, state) in [
        ("1.0", "2.0", "Update 2.0 available"),
        ("2.1.0", "2.1.0", "New build of 2.1.0 available"),
    ] {
        let mut row = row("package");
        row.source = "appimage".into();
        row.installed = Some(installed.into());
        row.candidate = Some(candidate.into());
        row.update = "available".into();
        let harness = draw(app(&row, Page::Updates), row, 900.0, false, false);
        assert!(harness.query_by_label_contains(state).is_some(), "{state}");
    }
}

fn fixture_details(row: &Row) -> Details {
    Details {
        package: Some(row.clone()),
        description: "Fixture description".into(),
        action: if row.is_installed() {
            "Remove"
        } else {
            "Install"
        }
        .into(),
        ..Details::default()
    }
}

fn draw_with_fallback(
    app: App,
    row: Row,
    width: f32,
    narrow: bool,
    opened: bool,
    allow_missing_glyphs: bool,
) -> Harness<'static, (bool, App)> {
    let details = fixture_details(&row);
    draw_details(
        app,
        row,
        details,
        width,
        narrow,
        opened,
        allow_missing_glyphs,
    )
}

fn draw_details(
    mut app: App,
    row: Row,
    details: Details,
    width: f32,
    narrow: bool,
    opened: bool,
    allow_missing_glyphs: bool,
) -> Harness<'static, (bool, App)> {
    if opened {
        app.opened = Some(details.clone());
    }
    let builder = Harness::builder().with_size(vec2(width, 500.0));
    let builder = if allow_missing_glyphs {
        // Header geometry includes arbitrary package names, including emoji
        // outside the bundled faces. Use the application's replacement glyph
        // instead of kittest's new missing-glyph panic or host-specific fonts.
        builder.allow_missing_glyphs()
    } else {
        builder
    };
    let mut harness = builder.build_ui_state(
        move |ui, (ready, app): &mut (bool, App)| {
            if !*ready {
                // This root has no host font directories: snapshots use the
                // bundled faces and egui fallbacks on every OS and architecture.
                let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                crate::setup(ui.ctx(), &root, None);
                set_reduce_motion(ui.ctx(), true);
                *ready = true;
                return;
            }
            let rect = ui.max_rect();
            if row.is_package() {
                app_page(
                    app,
                    ui,
                    rect,
                    &row,
                    Some(details.clone()),
                    Layout { narrow, opened },
                );
            } else {
                panel(app, ui, rect, &row, narrow);
            }
        },
        (false, app),
    );
    harness.run_steps(4);
    harness
}

#[test]
fn an_opened_link_is_labeled_a_link_and_a_file_a_file() {
    for (location, label) in [
        ("https://example.invalid/app.flatpakref", "Link"),
        ("/home/user/Downloads/app.flatpakref", "File"),
    ] {
        let row = row("package");
        let details = Details {
            location: location.into(),
            ..fixture_details(&row)
        };
        let harness = draw_details(
            app(&row, Page::Search),
            row,
            details,
            700.0,
            false,
            true,
            false,
        );
        assert!(harness.query_by_label(label).is_some(), "{location}");
        assert!(harness.query_by_label(location).is_some(), "{location}");
    }
}

fn enabled(harness: &Harness<'_, (bool, App)>, label: &str) -> bool {
    !harness.get_by_label(label).accesskit_node().is_disabled()
}

#[test]
fn cleanup_headers_have_one_action_and_close_back_to_the_list() {
    for (width, narrow) in [(440.0, true), (700.0, false)] {
        let row = row("cleanup");
        let mut harness = draw(app(&row, Page::Clean), row, width, narrow, false);
        assert!(enabled(&harness, "Clean"));
        assert!(harness.query_by_label("Enabled").is_none());
        let clean = harness.get_by_label("Clean").rect();
        let title = harness.get_by_label("Fixture package").rect();
        assert!(clean.left() >= title.right());
        assert!(clean.top() < title.bottom());
        assert!(clean.right() <= width);
        harness
            .get_by_label(if narrow { "Back" } else { "Close details" })
            .click();
        harness.run_steps(2);
        assert!(harness.state().1.selected.is_none());
        if !narrow {
            assert!(harness.state().1.ui.focus_list);
        }
    }
}

#[test]
fn cleanup_waits_for_busy_or_retained_state_and_only_cleans_a_selection() {
    let row = row("cleanup");
    let mut harness = draw(app(&row, Page::Clean), row, 700.0, false, false);
    harness.get_by_label("Clean").click();
    harness.run_steps(2);
    assert!(!harness.state().1.active_rows.is_empty());
    for (busy, retained, expected) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        harness.state_mut().1.busy = busy;
        let rows = harness.state().1.rows.clone();
        harness.state_mut().1.retained = retained.then_some(rows);
        harness.run_steps(2);
        assert_eq!(enabled(&harness, "Clean"), expected);
    }
    harness.state_mut().1.selected = None;
    harness.run_steps(2);
    assert!(harness.query_by_label("Clean").is_none());
}

#[test]
fn package_headers_show_actions_for_opened_files_and_both_flatpak_scopes() {
    for installed in [false, true] {
        let mut row = row("package");
        row.installed = installed.then(|| "1.0".into());
        row.candidate = Some("2.0".into());
        row.source = "appimage".into();
        row.adopt_with = Some("appimage".into());
        let harness = draw(app(&row, Page::Installed), row, 700.0, false, true);
        assert!(harness.query_by_label("Back").is_some());
        assert!(harness.query_by_label("Close").is_none());
        assert!(harness.query_by_label("Manage").is_none());
        assert_eq!(harness.query_by_label("Launch").is_some(), installed);
        assert_eq!(harness.query_by_label("Install").is_some(), !installed);
        assert!(harness.query_by_label("Remove").is_none());
    }
    for count in [0, 1, 2] {
        let mut row = row("package");
        row.source = "flatpak".into();
        let mut app = app(&row, Page::Installed);
        app.items[0].variants = (0..count).collect();
        let harness = draw(app, row, 700.0, false, false);
        // The scope selector paints User and System, while the ordinary
        // package header only names its current source and scope.
        let painted = header_geometry(&harness);
        let texts = painted.as_array().unwrap();
        let has_user = texts.iter().any(|entry| entry["text"] == "User");
        assert_eq!(has_user, count > 1);
        let has_merged_label = texts.iter().any(|entry| {
            entry["text"]
                .as_str()
                .is_some_and(|text| text.contains("User and system"))
        });
        assert_eq!(has_merged_label, count > 1);
    }
}

#[test]
fn an_installed_flatpak_opened_from_a_file_keeps_its_action_beside_launch() {
    for action in ["Update", "Reinstall", "Downgrade"] {
        let mut row = row("package");
        row.source = "flatpak".into();
        row.installed = Some("1.0".into());
        let details = Details {
            package: Some(row.clone()),
            action: action.into(),
            launchable: true,
            ..Details::default()
        };
        let harness = draw_details(
            app(&row, Page::Search),
            row,
            details,
            900.0,
            false,
            true,
            false,
        );
        assert!(harness.query_by_label("Launch").is_some());
        assert!(harness.query_by_label(action).is_some(), "{action}");
        // It stays in the installation it's in.
        assert!(harness.query_by_label("System").is_none());
    }
    // An installed AppImage has only Launch to offer.
    let mut row = row("package");
    row.source = "appimage".into();
    row.installed = Some("1.0".into());
    let details = Details {
        package: Some(row.clone()),
        action: "Manage".into(),
        ..Details::default()
    };
    let harness = draw_details(
        app(&row, Page::Search),
        row,
        details,
        900.0,
        false,
        true,
        false,
    );
    assert!(harness.query_by_label("Launch").is_some());
    assert!(harness.query_by_label("Manage").is_none());
}

/// Every **User** / **System** choice reads the same way, wherever it is.
fn assert_user_comes_first(harness: &Harness<'static, (bool, App)>) {
    let user = harness.get_by_label("User").rect();
    let system = harness.get_by_label("System").rect();
    assert!(user.right() <= system.left(), "{user:?} {system:?}");
}

#[test]
fn a_flatpak_in_both_places_switches_to_the_copy_it_names() {
    let copy = |scope: Value| -> Row {
        serde_json::from_value(json!({
            "kind": "package", "name": "fixture", "source": "flatpak", "remote": "flathub",
            "scope": scope, "installed": "1.0", "available": true,
            "capabilities": ["search", "install"]
        }))
        .unwrap()
    };
    let system = copy(json!("system"));
    let user = copy(json!({"user": {"uid": 1000}}));
    for (shown, chosen, other, wanted) in [
        (&system, "System", "User", &user),
        (&user, "User", "System", &system),
    ] {
        let mut app = app(shown, Page::Installed);
        app.rows = vec![system.clone(), user.clone()];
        app.invalidate();
        app.refresh_items();
        app.choose(0, true);
        let start = app.items[0]
            .variants
            .iter()
            .position(|&raw| app.rows[raw].identity() == shown.identity())
            .unwrap();
        app.choose_scope(start);
        let mut harness = draw(app, shown.clone(), 900.0, false, false);
        assert_user_comes_first(&harness);
        let state = |label: &str| harness.get_by_label(label).accesskit_node().toggled();
        assert_eq!(state(chosen), Some(egui::accesskit::Toggled::True));
        assert_eq!(state(other), Some(egui::accesskit::Toggled::False));
        // Drawing it chooses nothing, and neither does the part already chosen.
        let selected = |harness: &Harness<'static, (bool, App)>| harness.state().1.selected.clone();
        assert_eq!(selected(&harness), Some(shown.identity()));
        harness.get_by_label(chosen).click();
        harness.run_steps(4);
        assert_eq!(selected(&harness), Some(shown.identity()));
        harness.get_by_label(other).click();
        harness.run_steps(4);
        assert_eq!(
            harness.state().1.selected.as_deref(),
            Some(wanted.identity().as_str()),
            "{other}"
        );
    }
}

#[test]
fn an_opened_flatpak_page_chooses_user_or_system_and_remembers_it() {
    for (scope, shown) in [("user", true), ("system", true), ("", false)] {
        let mut row = row("package");
        row.source = "flatpak".into();
        row.installed = None;
        let details = Details {
            package: Some(row.clone()),
            action: "Install".into(),
            flatpak_scope: scope.into(),
            ..Details::default()
        };
        let mut harness = draw_details(
            app(&row, Page::Search),
            row,
            details,
            900.0,
            false,
            true,
            false,
        );
        assert_eq!(harness.query_by_label("System").is_some(), shown);
        assert_eq!(harness.query_by_label("User").is_some(), shown);
        assert!(harness.query_by_label("Install").is_some());
        if !shown {
            continue;
        }
        assert_user_comes_first(&harness);
        // The part already chosen does nothing; the other one is remembered.
        let (same, other, system) = if scope == "user" {
            ("User", "System", true)
        } else {
            ("System", "User", false)
        };
        let saved = |harness: &Harness<'static, (bool, App)>| {
            harness.state().1.settings.opened_flatpaks_for_system
        };
        // A screen reader hears which part is chosen.
        let chosen = |label: &str| harness.get_by_label(label).accesskit_node().toggled();
        assert_eq!(chosen(same), Some(egui::accesskit::Toggled::True));
        assert_eq!(chosen(other), Some(egui::accesskit::Toggled::False));
        // Drawing it chooses nothing.
        assert!(!saved(&harness));
        let before = saved(&harness);
        harness.get_by_label(same).click();
        harness.run_steps(4);
        assert_eq!(saved(&harness), before);
        harness.get_by_label(other).click();
        harness.run_steps(4);
        assert_eq!(saved(&harness), system);
        assert_eq!(harness.state().1.ctl.opened_flatpaks_for_system(), system);
    }
}

#[test]
fn an_installed_flatpak_app_opened_from_a_link_can_launch() {
    for launchable in [false, true] {
        let mut row = row("package");
        row.source = "flatpak".into();
        row.installed = Some(String::new());
        let details = Details {
            package: Some(row.clone()),
            launchable,
            ..Details::default()
        };
        let harness = draw_details(
            app(&row, Page::Search),
            row,
            details,
            700.0,
            false,
            true,
            false,
        );
        // Installed with nothing left to do: Launch, or no button at all.
        assert_eq!(harness.query_by_label("Launch").is_some(), launchable);
        assert!(harness.query_by_label("Install").is_none());
    }
}

#[test]
fn an_appimage_file_opened_without_installing_can_still_launch() {
    for runnable in [false, true] {
        let mut row = row("package");
        row.source = "appimage".into();
        row.installed = None;
        let details = Details {
            runnable,
            ..fixture_details(&row)
        };
        let mut harness = draw_details(
            app(&row, Page::Search),
            row,
            details,
            700.0,
            false,
            true,
            false,
        );
        // Install stays the main button; Launch only starts the file.
        assert!(harness.query_by_label("Install").is_some());
        assert_eq!(harness.query_by_label("Launch").is_some(), runnable);
        if runnable {
            harness.get_by_label("Launch").click();
            harness.run_steps(2);
            // Nothing is open in this controller, and the page says so.
            assert_eq!(harness.state().1.launch_error, "Nothing to start.");
        }
    }
}

#[test]
fn the_homepage_and_an_appimage_folder_open_on_the_desktop() {
    let mut row = row("package");
    row.source = "appimage".into();
    let details = Details {
        homepage: "https://example.invalid/fixture".into(),
        ..fixture_details(&row)
    };
    let app = app(&row, Page::Installed);
    let mut harness = draw_details(app, row, details, 700.0, false, false, false);
    // The first frame reads the file's facts; this one is in a folder.
    harness.state_mut().1.app_file.folder = Some("/home/fixture/My Apps".into());
    harness.run_steps(2);
    harness.get_by_label("example.invalid/fixture ↗").click();
    harness.run_steps(2);
    harness.get_by_label("Show in folder").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().1.platform.opened(),
        [
            "https://example.invalid/fixture",
            "file:///home/fixture/My%20Apps"
        ]
    );
}

#[test]
fn a_long_homepage_wraps_inside_the_panel() {
    let row = row("package");
    let details = Details {
        homepage: format!("https://example.invalid/{}", "long-path/".repeat(12)),
        ..fixture_details(&row)
    };
    let width = 500.0;
    let app = app(&row, Page::Installed);
    let harness = draw_details(app, row, details, width, false, false, false);
    let link = harness
        .get_by_label_contains("example.invalid/long-path")
        .rect();
    assert!(link.right() <= width, "{link:?}");
}

#[test]
fn package_actions_close_and_wait_for_review_or_a_retained_list() {
    let row = row("package");
    for narrow in [false, true] {
        let mut harness = draw(
            app(&row, Page::Installed),
            row.clone(),
            700.0,
            narrow,
            false,
        );
        assert_eq!(harness.query_by_label("Close").is_some(), !narrow);
        assert_eq!(harness.query_by_label("Back").is_some(), narrow);
        for (busy, retained, review, expected) in [
            (false, false, false, true),
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
        ] {
            let app = &mut harness.state_mut().1;
            app.busy = busy;
            app.retained = retained.then(|| app.rows.clone());
            app.review_on_page = review;
            harness.run_steps(2);
            assert_eq!(enabled(&harness, "Remove"), expected);
        }
        harness.state_mut().1.review_on_page = false;
        harness.state_mut().1.busy = false;
        harness.get_by_label("Remove").click();
        harness.run_steps(2);
        assert!(!harness.state().1.active_rows.is_empty());
        harness
            .get_by_label(if narrow { "Back" } else { "Close" })
            .click();
        harness.run_steps(2);
        assert!(!harness.state().1.page_open);
        assert!(harness.state().1.ui.focus_list);
    }
}

#[test]
fn opened_install_actions_work_and_review_keeps_the_back_button_disabled() {
    let mut row = row("package");
    row.installed = None;
    row.candidate = Some("2.0".into());
    let mut harness = draw(app(&row, Page::Search), row, 700.0, false, true);
    harness.get_by_label("Install").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().1.review_on,
        crate::app::ReviewOn::Page("opened".into())
    );
    harness.state_mut().1.review_on_page = true;
    harness.run_steps(2);
    assert!(!enabled(&harness, "Back"));
    assert!(!enabled(&harness, "Install"));
    harness.state_mut().1.review_on_page = false;
    harness.run_steps(2);
    harness.get_by_label("Back").click();
    harness.run_steps(2);
    assert!(harness.state().1.opened.is_none());
}

#[test]
fn manage_is_an_extra_action_for_adoptable_rows_and_no_action_is_invented() {
    let mut row = row("package");
    row.adopt_with = Some("apt".into());
    let mut harness = draw(
        app(&row, Page::Installed),
        row.clone(),
        1000.0,
        false,
        false,
    );
    assert!(harness.query_by_label("Remove").is_some());
    harness.get_by_label("Manage").click();
    harness.run_steps(2);
    assert!(harness.state().1.active_rows.contains(&row.identity()));
    row.source = "macos-apps".into();
    row.adopt_with = None;
    let harness = draw(app(&row, Page::Installed), row, 1000.0, false, false);
    for label in ["Manage", "Remove", "Install", "Launch"] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
}

fn header_geometry(harness: &Harness<'_, (bool, App)>) -> Value {
    fn visit(shape: &egui::Shape, out: &mut Vec<Value>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| visit(shape, out)),
            egui::Shape::Text(text) if text.pos.y < 165.0 => out.push(json!({
                "text": text.galley.text(), "x": text.pos.x, "y": text.pos.y,
                "width": text.galley.size().x, "height": text.galley.size().y,
            })),
            _ => {}
        }
    }
    let mut geometry = Vec::new();
    for shape in &harness.output().shapes {
        visit(&shape.shape, &mut geometry);
    }
    for label in [
        "Back",
        "Close",
        "Close details",
        "Clean",
        "Enabled",
        "Launch",
        "Remove",
        "Install",
        "Manage",
    ] {
        if let Some(node) = harness.query_by_label(label) {
            let rect = node.rect();
            geometry.push(json!({"control": label, "x": rect.min.x, "y": rect.min.y,
                "width": rect.width(), "height": rect.height()}));
        }
    }
    Value::Array(geometry)
}

#[test]
fn page_headers_keep_their_title_and_actions_in_the_reviewed_positions() {
    let mut actual = serde_json::Map::new();
    for kind in ["cleanup", "package"] {
        for (width, narrow) in [
            (440.0, true),
            (480.0, false),
            (500.0, false),
            (504.0, false),
            (560.0, false),
            (600.0, false),
            (700.0, false),
            (1000.0, false),
        ] {
            let mut row = row(kind);
            row.display_name = "A long fixture title with accents áé and emoji 🦀 that must leave room for the header actions".into();
            let page = match kind {
                "cleanup" => Page::Clean,
                _ => Page::Installed,
            };
            for opened in [false, true]
                .into_iter()
                .filter(|opened| !*opened || kind == "package")
            {
                if kind == "package" {
                    row.adopt_with = Some("apt".into());
                }
                let harness =
                    draw_with_fallback(app(&row, page), row.clone(), width, narrow, opened, true);
                actual.insert(
                    format!("{kind}-{width}-{narrow}-{opened}"),
                    header_geometry(&harness),
                );
            }
        }
    }
    let actual = Value::Object(actual);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/page-header-layout.json");
    if std::env::var_os("PKGDECK_UPDATE_LAYOUT").is_some() {
        std::fs::write(path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
        return;
    }
    let expected: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    fn compare(actual: &Value, expected: &Value, path: &str) {
        match (actual, expected) {
            (Value::Number(a), Value::Number(b)) => assert!(
                (a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 0.5,
                "{path}: {a} != {b}"
            ),
            (Value::Array(a), Value::Array(b)) => {
                assert_eq!(a.len(), b.len(), "{path}: missing or extra header content");
                for (i, (a, b)) in a.iter().zip(b).enumerate() {
                    compare(a, b, &format!("{path}/{i}"));
                }
            }
            (Value::Object(a), Value::Object(b)) => {
                assert_eq!(
                    a.keys().collect::<Vec<_>>(),
                    b.keys().collect::<Vec<_>>(),
                    "{path}"
                );
                for (key, a) in a {
                    compare(a, &b[key], &format!("{path}/{key}"));
                }
            }
            _ => assert_eq!(actual, expected, "{path}"),
        }
    }
    compare(&actual, &expected, "headers");
}

#[test]
fn an_apps_own_data_shows_opens_and_goes_to_the_trash() {
    let mut row = row("package");
    row.source = "flatpak".into();
    let details = Details {
        data: Some(crate::model::AppData {
            folder: "/home/fixture/.var/app/org.example.My App".into(),
            shown: "~/.var/app/org.example.My App".into(),
            size: "1.2 GB".into(),
        }),
        ..fixture_details(&row)
    };
    let identity = row.identity();
    let mut harness = draw_details(
        app(&row, Page::Installed),
        row.clone(),
        details,
        700.0,
        false,
        false,
        false,
    );
    assert!(harness
        .query_by_label("~/.var/app/org.example.My App (1.2 GB)")
        .is_some());
    harness.get_by_label("Open data folder").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().1.platform.opened(),
        ["file:///home/fixture/.var/app/org.example.My%20App"]
    );
    // Moving it is a change like any other: reviewed first, for this row.
    harness.get_by_label("Move data to Trash").click();
    harness.run_steps(2);
    assert!(harness.state().1.active_rows.contains(&identity));
    // Without such a folder, none of it shows.
    let harness = draw_details(
        app(&row, Page::Installed),
        row.clone(),
        fixture_details(&row),
        700.0,
        false,
        false,
        false,
    );
    assert!(harness.query_by_label("Open data folder").is_none());
    assert!(harness.query_by_label("Move data to Trash").is_none());
}

#[test]
fn dependencies_open_and_close_from_their_heading() {
    let row = row("package");
    let mut details = fixture_details(&row);
    details.dependencies = vec!["libfoo".into(), "libbar".into()];
    let mut harness = draw_details(
        app(&row, Page::Installed),
        row,
        details,
        900.0,
        false,
        false,
        false,
    );
    assert!(harness.query_by_label("libfoo").is_none());
    for open in [true, false] {
        harness.get_by_label("Dependencies (2)").click();
        harness.run_steps(4);
        assert_eq!(harness.query_by_label("libfoo").is_some(), open);
    }
}

fn appimage_row() -> Row {
    let mut row = row("package");
    row.source = "appimage".into();
    row
}

/// An installed AppImage's page, after its file and settings were read and
/// `change` set them.
fn appimage_page(change: fn(&mut App)) -> Harness<'static, (bool, App)> {
    let row = appimage_row();
    let mut harness = draw(app(&row, Page::Installed), row, 900.0, false, false);
    change(&mut harness.state_mut().1);
    harness.run_steps(4);
    harness
}

#[test]
fn an_appimage_names_the_github_project_it_updates_from() {
    let named = appimage_page(|app| app.update_source.github = Some("owner/name".into()));
    assert!(named.query_by_label("From GitHub, owner/name").is_some());
    let blank = appimage_page(|app| app.update_source.github = Some(String::new()));
    assert!(blank.query_by_label_contains("From GitHub").is_none());
}

fn launch(app: &mut App) {
    let environment = vec![Variable {
        name: "KEY".into(),
        value: "on".into(),
    }];
    app.launch_settings = crate::model::LaunchSettings {
        arguments: "--a".into(),
        environment,
        editable: true,
        error: None,
    };
}

#[test]
fn launch_settings_and_the_update_source_show_only_where_they_can_be_changed() {
    let fixed = appimage_page(|_| {});
    assert!(fixed.query_by_label("LAUNCH SETTINGS").is_none());
    assert!(fixed.query_by_label("UPDATES FROM GITHUB").is_none());
    assert!(appimage_page(launch)
        .query_by_label("LAUNCH SETTINGS")
        .is_some());
    assert!(appimage_page(|app| app.update_source.editable = true)
        .query_by_label("UPDATES FROM GITHUB")
        .is_some());
}

/// The text field that holds `value`.
fn field<'a>(harness: &'a Harness<'_, (bool, App)>, value: &'a str) -> egui_kittest::Node<'a> {
    harness.get(
        egui_kittest::kittest::By::new()
            .role(egui::accesskit::Role::TextInput)
            .value(value),
    )
}

#[test]
fn launch_settings_save_only_once_edited() {
    let mut harness = appimage_page(launch);
    assert!(!enabled(&harness, "Save"));
    field(&harness, "--a").click();
    harness.run_steps(2);
    harness.event(egui::Event::Text("b".into()));
    harness.run_steps(2);
    field(&harness, "--ab");
    assert!(enabled(&harness, "Save"));
}

#[test]
fn a_launch_draft_starts_over_when_the_saved_settings_change() {
    let harness = appimage_page(|app| {
        launch(app);
        app.ui.launch_draft = Some(LaunchDraft {
            identity: appimage_row().identity(),
            arguments: "--stale".into(),
            environment: Vec::new(),
            from: ("--old".into(), Vec::new()),
        });
    });
    let draft = harness.state().1.ui.launch_draft.as_ref();
    assert_eq!(draft.map(|d| d.arguments.as_str()), Some("--a"));
}

#[test]
fn a_launch_settings_save_error_shows_under_them() {
    let harness = appimage_page(|app| {
        launch(app);
        let settings = &app.launch_settings;
        let from = (settings.arguments.clone(), settings.environment.clone());
        app.ui.launch_draft = Some(LaunchDraft {
            identity: appimage_row().identity(),
            arguments: from.0.clone(),
            environment: from.1.clone(),
            from,
        });
        app.ui.launch_save_error = "Couldn't save".into();
    });
    assert!(harness.query_by_label("Couldn't save").is_some());
}

#[test]
fn a_variable_shares_its_row_between_name_and_value() {
    let harness = appimage_page(launch);
    // A field's text sits inside 48 points: its padding and clear button.
    let width = |value: &str| field(&harness, value).rect().width() + 48.0;
    let (arguments, name, value) = (width("--a"), width("KEY"), width("on"));
    assert!(
        (name - (arguments - 60.0) / 2.0).abs() < 0.01,
        "{name} {arguments}"
    );
    assert!((value - (name - 16.0)).abs() < 0.01, "{value} {name}");
}

#[test]
fn a_cleanup_says_what_it_frees_only_when_it_frees_something() {
    for (bytes, shown) in [(Some(0), false), (Some(2048), true), (None, false)] {
        let mut row = row("cleanup");
        row.bytes = bytes;
        let harness = draw(app(&row, Page::Clean), row, 700.0, false, false);
        assert_eq!(
            harness.query_by_label_contains("Frees about").is_some(),
            shown,
            "{bytes:?}"
        );
    }
}

#[test]
fn a_long_chip_wraps_to_the_full_row() {
    let item = "a ".repeat(200);
    let items = vec![item.clone()];
    let harness = Harness::builder()
        .with_size(vec2(400.0, 400.0))
        .build_ui(move |ui| {
            let palette = Palette::current(ui.ctx());
            chips(ui, &items, &palette);
        });
    // The window keeps 8 points round the row.
    let chip = harness.get_by_label(&item).rect();
    assert!(
        chip.width() <= 384.0 && chip.width() > 370.0,
        "{}",
        chip.width()
    );
}

fn github(app: &mut App) {
    app.update_source = crate::model::UpdateSource {
        github: Some("owner/name".into()),
        builtin: false,
        editable: true,
        error: None,
    };
}

#[test]
fn the_update_source_saves_only_once_edited_and_keeps_the_edit() {
    let mut harness = appimage_page(github);
    assert!(!enabled(&harness, "Save"));
    field(&harness, "owner/name").click();
    harness.run_steps(2);
    harness.event(egui::Event::Text("x".into()));
    harness.run_steps(2);
    field(&harness, "owner/namex");
    assert!(enabled(&harness, "Save"));
    assert!(harness.state().1.ui.source_save_error.is_empty());
}

#[test]
fn the_update_source_field_leaves_room_for_its_save_button() {
    let harness = appimage_page(|app| {
        launch(app);
        github(app);
    });
    let width = |value: &str| field(&harness, value).rect().width() + 48.0;
    let (arguments, source) = (width("--a"), width("owner/name"));
    assert!(
        (source - (arguments - 90.0)).abs() < 0.01,
        "{source} {arguments}"
    );
}

#[test]
fn an_update_source_save_error_shows_under_it() {
    let harness = appimage_page(|app| {
        github(app);
        app.ui.source_draft = Some((appimage_row().identity(), "owner/name".into()));
        app.ui.source_save_error = "Not a GitHub project".into();
    });
    assert!(harness.query_by_label("Not a GitHub project").is_some());
}

#[test]
fn only_an_installed_appimage_whose_file_was_found_can_launch() {
    let found = |app: &mut App| app.app_file.path = "/apps/fixture.AppImage".into();
    assert!(appimage_page(found).query_by_label("Launch").is_some());
    assert!(appimage_page(|_| {}).query_by_label("Launch").is_none());
    let broken = appimage_page(|app| {
        app.app_file.path = "/apps/fixture.AppImage".into();
        app.launch_settings.error = Some("Unreadable".into());
    });
    assert!(broken.query_by_label("Launch").is_none());
    // A file read for an AppImage earlier doesn't make a package launchable.
    let row = row("package");
    let mut app = app(&row, Page::Installed);
    found(&mut app);
    let package = draw(app, row, 900.0, false, false);
    assert!(package.query_by_label("Launch").is_none());
}

#[test]
fn a_change_shows_its_progress_on_the_page_it_runs_for() {
    let shown = |how: &str| {
        let row = row("package");
        let mut app = app(&row, Page::Installed);
        app.writing = true;
        app.progress.label = "Working on it".into();
        match how {
            "active" => {
                app.active_rows.insert(row.identity());
            }
            "target" => {
                app.progress.targets = vec![json!({"source": row.source, "name": row.name,
                    "architecture": row.architecture, "scope": row.scope})];
            }
            _ => {}
        }
        let harness = draw(app, row, 900.0, false, how == "opened");
        harness.query_by_label("Working on it").is_some()
    };
    for how in ["active", "target", "opened"] {
        assert!(shown(how), "{how}");
    }
    assert!(!shown("elsewhere"));
}

#[test]
fn the_body_waits_for_details_unless_a_description_is_ready() {
    let body = |more: bool, description: &str| {
        let row = row("package");
        let mut details = fixture_details(&row);
        details.more = more;
        details.description = description.into();
        details.publisher = "Fixture publisher".into();
        let harness = draw_details(
            app(&row, Page::Installed),
            row,
            details,
            900.0,
            false,
            false,
            false,
        );
        harness.query_by_label("Fixture publisher").is_some()
    };
    assert!(body(false, ""));
    assert!(body(true, "Fixture description"));
    assert!(!body(true, ""));
}

#[test]
fn a_loaded_body_fades_in_from_55_percent() {
    fn colour(harness: &Harness<'_, (bool, App)>) -> Option<egui::Color32> {
        harness
            .output()
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "Fixture description" => {
                    Some(text.fallback_color)
                }
                _ => None,
            })
    }
    let row = row("package");
    let details = fixture_details(&row);
    let mut harness = draw_details(
        app(&row, Page::Installed),
        row,
        details,
        900.0,
        false,
        false,
        false,
    );
    set_reduce_motion(&harness.ctx, false);
    let now = std::time::Instant::now();
    harness.state_mut().1.details_loaded = now - std::time::Duration::from_secs(1);
    harness.step();
    let settled = colour(&harness);
    // Details that haven't arrived yet: the body is where its fade starts.
    harness.state_mut().1.details_loaded = now + std::time::Duration::from_secs(60);
    harness.step();
    assert!(settled.is_some());
    assert_eq!(colour(&harness), settled.map(|c| c.gamma_multiply(0.55)));
}

/// Every shape of `harness`'s last frame, nested ones included.
fn shapes(harness: &Harness<'_, impl Sized>) -> Vec<egui::Shape> {
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            shape => out.push(shape.clone()),
        }
    }
    let mut out = Vec::new();
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

fn painted(harness: &Harness<'_, (bool, App)>) -> Vec<String> {
    shapes(harness)
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect()
}

fn rects(harness: &Harness<'_, impl Sized>) -> Vec<egui::epaint::RectShape> {
    shapes(harness)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) => Some(rect),
            _ => None,
        })
        .collect()
}

#[test]
fn cancel_takes_the_action_place_only_while_its_change_runs() {
    let cancel = |writing: bool, active: bool| {
        let row = row("package");
        let mut app = app(&row, Page::Installed);
        app.writing = writing;
        if active {
            app.active_rows.insert(row.identity());
        }
        let harness = draw(app, row, 900.0, false, false);
        harness.query_by_label("Cancel").is_some()
    };
    assert!(cancel(true, true));
    assert!(!cancel(true, false));
    assert!(!cancel(false, true));
}

#[test]
fn remove_shrinks_to_an_icon_beside_launch() {
    fn with_remove(app: &mut App) {
        app.catalog.push(Source {
            source: "appimage".into(),
            available: true,
            capabilities: vec!["remove".into()],
            ..Source::default()
        });
    }
    let plain = appimage_page(with_remove);
    assert!(plain.query_by_label("Launch").is_none());
    assert!(painted(&plain).contains(&"Remove".to_owned()));
    let launchable = appimage_page(|app| {
        with_remove(app);
        app.app_file.path = "/apps/fixture.AppImage".into();
    });
    assert!(launchable.query_by_label("Launch").is_some());
    assert!(launchable.query_by_label("Remove").is_some());
    assert!(!painted(&launchable).contains(&"Remove".to_owned()));
}

#[test]
fn an_adoptable_appimage_says_what_manage_does_except_when_opened() {
    let hint = "Manage moves it into PkgDeck, which keeps it updated.";
    let mut row = appimage_row();
    row.adopt_with = Some("appimage".into());
    for opened in [false, true] {
        let harness = draw(
            app(&row, Page::Installed),
            row.clone(),
            900.0,
            false,
            opened,
        );
        assert_eq!(harness.query_by_label(hint).is_some(), !opened, "{opened}");
    }
}

#[test]
fn an_appimage_without_fuse_says_it_starts_unpacked() {
    let warning = "Starts unpacked: FUSE 2 (libfuse2) is missing.";
    let without = appimage_page(|app| app.app_file.without_fuse = true);
    assert!(without.query_by_label(warning).is_some());
    assert!(appimage_page(|_| {}).query_by_label(warning).is_none());
}

#[test]
fn details_still_loading_show_as_bars_under_the_body_except_when_opened() {
    let bars = |opened: bool, more: bool| {
        let row = row("package");
        let mut details = fixture_details(&row);
        details.more = more;
        let harness = draw_details(
            app(&row, Page::Installed),
            row,
            details,
            900.0,
            false,
            opened,
            false,
        );
        let bar = Palette::current(&harness.ctx)
            .hover_solid()
            .gamma_multiply(0.75);
        rects(&harness)
            .iter()
            .filter(|r| r.fill == bar && r.rect.height() == 10.0)
            .count()
    };
    assert_eq!(bars(false, true), 4);
    assert_eq!(bars(false, false), 0);
    assert_eq!(bars(true, true), 0);
}

/// An opened file's page `width` points wide in an 800-point window. The
/// state is (fonts ready, page shown, app).
fn opened_harness(width: f32) -> Harness<'static, (bool, bool, App)> {
    let mut row = row("package");
    row.installed = None;
    let mut app = app(&row, Page::Search);
    app.opened = Some(fixture_details(&row));
    let mut harness = Harness::builder()
        .with_size(vec2(800.0, 500.0))
        .build_ui_state(
            move |ui, (ready, shown, app): &mut (bool, bool, App)| {
                if !*ready {
                    let root =
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                    crate::setup(ui.ctx(), &root, None);
                    set_reduce_motion(ui.ctx(), true);
                    *ready = true;
                    return;
                }
                if *shown {
                    let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 500.0));
                    opened_page(app, ui, rect);
                }
            },
            (false, true, app),
        );
    harness.run_steps(2);
    harness
}

fn install_rect(harness: &Harness<'_, (bool, bool, App)>) -> Rect {
    harness.get_by_label("Install").rect()
}

#[test]
fn an_opened_page_slides_in_from_32_points_right() {
    let mut harness = opened_harness(800.0);
    let settled = install_rect(&harness).min.x;
    harness.state_mut().1 = false;
    harness.step();
    set_reduce_motion(&harness.ctx, false);
    harness.state_mut().1 = true;
    harness.step();
    assert!((install_rect(&harness).min.x - settled - 32.0).abs() < 0.01);
}

#[test]
fn an_opened_page_puts_its_buttons_under_the_title_below_600_points() {
    let top = |width: f32| install_rect(&opened_harness(width)).top();
    assert!(top(600.0) < top(599.0));
}

#[test]
fn the_scope_switch_knob_sits_on_the_chosen_part() {
    for (scope, chosen) in [("user", "User"), ("system", "System")] {
        let mut row = row("package");
        row.source = "flatpak".into();
        row.installed = None;
        let details = Details {
            package: Some(row.clone()),
            action: "Install".into(),
            flatpak_scope: scope.into(),
            ..Details::default()
        };
        let harness = draw_details(
            app(&row, Page::Search),
            row,
            details,
            900.0,
            false,
            true,
            false,
        );
        let surface = Palette::current(&harness.ctx).surface;
        let knob = rects(&harness)
            .into_iter()
            .find(|r| r.fill == surface && r.rect.size() == vec2(69.0, 26.0))
            .expect("knob");
        let part = harness.get_by_label(chosen).rect();
        assert_eq!(knob.rect.min, part.min + vec2(3.0, 3.0), "{scope}");
    }
}

#[test]
fn a_review_on_the_page_names_the_change_and_lists_what_it_does() {
    let row = row("package");
    let mut app = app(&row, Page::Installed);
    app.review_on_page = true;
    app.confirmation = Some(crate::model::Confirmation {
        action: "Install".into(),
        changes: vec!["Install fixture 1.0".into()],
        ..Default::default()
    });
    let harness = draw(app, row, 900.0, false, false);
    assert!(harness.query_by_label("Install?").is_some());
    assert!(harness.query_by_label("Install fixture 1.0").is_some());
}

#[test]
fn a_cleanup_title_leaves_room_for_clean_only_when_it_shows() {
    let title = "A cleanup task with a long name that wraps over several lines here";
    let width = |selected: bool| {
        let mut row = row("cleanup");
        row.display_name = title.into();
        let mut app = app(&row, Page::Clean);
        if !selected {
            app.selected = None;
        }
        let harness = draw(app, row, 600.0, false, false);
        assert_eq!(harness.query_by_label("Clean").is_some(), selected);
        harness.get_by_label(title).rect().width()
    };
    let (with_clean, without) = (width(true), width(false));
    assert!(without - with_clean > 100.0, "{with_clean} {without}");
}

#[test]
fn a_description_that_repeats_the_summary_shows_once_and_only_when_opened() {
    let shown = |opened: bool, description: &str| {
        let row = row("package");
        let details = Details {
            description: description.into(),
            ..fixture_details(&row)
        };
        let harness = draw_details(
            app(&row, Page::Installed),
            row,
            details,
            900.0,
            false,
            opened,
            false,
        );
        let texts = painted(&harness);
        ["Fixture summary", "Fixture description"]
            .map(|text| texts.iter().filter(|t| t.as_str() == text).count())
    };
    // The list already shows the summary beside a page that isn't opened.
    assert_eq!(shown(false, "Fixture summary"), [0, 0]);
    assert_eq!(shown(true, "Fixture summary"), [1, 0]);
    assert_eq!(shown(false, "Fixture description"), [1, 1]);
}

#[test]
fn only_an_appimage_names_its_own_file() {
    let file = |source: &str| {
        let mut row = row("package");
        row.source = source.into();
        let details = Details {
            location: "/usr/share/fixture".into(),
            ..fixture_details(&row)
        };
        let mut harness = draw_details(
            app(&row, Page::Installed),
            row,
            details,
            900.0,
            false,
            false,
            false,
        );
        harness.state_mut().1.app_file.path = "/apps/fixture.AppImage".into();
        harness.run_steps(4);
        let texts = painted(&harness);
        ["/apps/fixture.AppImage", "/usr/share/fixture"]
            .map(|path| texts.iter().any(|t| t.contains(path)))
    };
    assert_eq!(file("appimage"), [true, false]);
    assert_eq!(file("apt"), [false, true]);
}

#[test]
fn moving_data_to_the_trash_waits_for_a_retained_list() {
    let row = row("package");
    let details = Details {
        data: Some(crate::model::AppData {
            folder: "/home/fixture/.local/share/fixture".into(),
            shown: "~/.local/share/fixture".into(),
            size: "1 MB".into(),
        }),
        ..fixture_details(&row)
    };
    let mut harness = draw_details(
        app(&row, Page::Installed),
        row,
        details,
        700.0,
        false,
        false,
        false,
    );
    assert!(enabled(&harness, "Move data to Trash"));
    let rows = harness.state().1.rows.clone();
    harness.state_mut().1.retained = Some(rows);
    harness.run_steps(2);
    assert!(!enabled(&harness, "Move data to Trash"));
}
