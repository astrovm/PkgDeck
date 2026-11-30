//! The whole window, drawn headless in fixed states and compared with the
//! reviewed scenes in `tests/fixtures/scenes`. A scene holds every painted
//! shape and every control, so a change to the layout, the placement of
//! text and controls, their colours or their state shows here. Fonts come
//! from the bundled faces only, so the scenes match on every machine.
//! Linux only: a few settings rows differ by platform on purpose.
use super::scene::{capture, check};
use crate::{
    app::{App, Launch, Toast, ToastAction},
    model::{Page, Tone},
    platform::Platform,
    settings::{Appearance, Store, Style},
    ui::SettingsTab,
};
use eframe::egui;
use egui_kittest::Harness;
use pkgdeck_app::controller::ffi::create_synthetic_controller;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const WIDE: egui::Vec2 = egui::vec2(1200.0, 800.0);
/// Below the rail width, above the medium list.
const MEDIUM: egui::Vec2 = egui::vec2(760.0, 700.0);
/// The compact list, one column of text per row.
const COMPACT: egui::Vec2 = egui::vec2(520.0, 760.0);
const SIZES: [(&str, egui::Vec2); 3] = [("wide", WIDE), ("medium", MEDIUM), ("compact", COMPACT)];

fn package(name: &str, display: &str, extra: Value) -> Value {
    let mut row = json!({
        "kind": "package", "name": name, "display_name": display, "source": "apt",
        "architecture": "x86_64", "scope": "system", "scope_label": "System",
        "installed": "1.0", "candidate": null, "update": "current",
        "summary": format!("{display} summary"),
    });
    for (key, value) in extra.as_object().into_iter().flatten() {
        row[key] = value.clone();
    }
    row
}

fn failure() -> Value {
    json!({"kind": "failure", "name": "snap", "source": "snap",
           "summary": "Snap is not running", "available": false})
}

/// Rows of every kind each page draws differently.
fn rows(page: Page) -> Value {
    // Far enough ahead that the shown wait doesn't change during a run.
    let later = pkgdeck_core::release_wait::now() + 3 * 86_400 + 3_600;
    let maps = |scope: &str, label: &str, update: bool| {
        package(
            "org.gnome.Maps",
            "Maps",
            json!({
                "source": "flatpak", "scope": scope, "scope_label": label, "installed": "46",
                "candidate": if update { json!("47") } else { Value::Null },
                "update": if update { "available" } else { "current" },
            }),
        )
    };
    match page {
        Page::Updates => json!([
            package(
                "htop",
                "htop",
                json!({"installed": "3.3", "candidate": "3.4", "update": "available"})
            ),
            package(
                "vlc",
                "VLC media player with a long name that has to be cut short",
                json!({
                    "installed": "3.0.20", "candidate": "3.0.21", "update": "available",
                    "waiting_until": later,
                })
            ),
            package(
                "linux-image",
                "linux-image",
                json!({
                    "installed": "6.8", "candidate": "6.9", "update": "kept_back",
                })
            ),
            maps("user", "User", true),
            package(
                "code",
                "Visual Studio Code",
                json!({
                    "source": "flatpak", "installed": "1.95", "candidate": "1.96",
                    "update": "available", "summary": "",
                })
            ),
            failure(),
        ]),
        Page::Clean => json!([
            {"kind": "cleanup", "name": "apt-cache", "display_name": "APT cache", "source": "apt",
             "cleanup_kind": "package_cache", "cleanup_key": "apt-cache", "bytes": 734_003_200u64,
             "summary": "Downloaded packages", "preview": "/var/cache/apt/archives"},
            {"kind": "cleanup", "name": "thumbnails", "display_name": "Thumbnails", "source": "files",
             "cleanup_kind": "cache", "cleanup_key": "thumbnails", "summary": "Image previews",
             "cleanup_opt_in": true},
            {"kind": "cleanup", "name": "orphans", "display_name": "Unused dependencies",
             "source": "apt", "cleanup_kind": "orphans", "cleanup_key": "orphans",
             "summary": "Installed for packages that are gone", "bytes": 52_428_800u64},
            failure(),
        ]),
        Page::Search => json!([
            package(
                "firefox",
                "Firefox",
                json!({
                    "installed": null, "candidate": "133.0", "same_app_group": "firefox",
                })
            ),
            package(
                "org.mozilla.firefox",
                "Firefox",
                json!({
                    "source": "flatpak", "installed": null, "candidate": "133.0",
                    "same_app_group": "firefox",
                })
            ),
            package("gimp", "GIMP", json!({"installed": "2.10"})),
            package(
                "krita",
                "Krita",
                json!({"installed": null, "candidate": "5.2"})
            ),
            maps("system", "System", false),
            maps("user", "User", false),
        ]),
        _ => json!([
            package("gimp", "GIMP", json!({"installed": "2.10"})),
            package(
                "htop",
                "htop",
                json!({"installed": "3.3", "candidate": "3.4", "update": "available"})
            ),
            maps("system", "System", false),
            maps("user", "User", false),
            package(
                "nginx",
                "nginx",
                json!({
                    "source": "docker", "installed": "latest",
                    "reference": "docker.io/library/nginx:latest", "summary": "",
                })
            ),
            package(
                "tool.AppImage",
                "Tool",
                json!({
                    "source": "appimage", "installed": "0.4", "adopt_with": "homebrew",
                    "summary": "",
                })
            ),
            failure(),
        ]),
    }
}

fn app_with(page: Page, style: Style, appearance: Appearance, rows: Value) -> App {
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
    app.settings.reduce_motion = true;
    app.settings.automatic_style = false;
    app.settings.style = style;
    app.settings.appearance = appearance;
    app.page = page;
    app.c().set_rows(rows.to_string().into());
    app.react();
    app.page = page;
    app.invalidate();
    app
}

fn app(page: Page, style: Style, appearance: Appearance) -> App {
    app_with(page, style, appearance, rows(page))
}

fn dark(page: Page) -> App {
    app(page, Style::Modern, Appearance::Dark)
}

fn harness(app: App, size: egui::Vec2) -> Harness<'static, (bool, App)> {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_step_dt(0.25)
        .build_ui_state(
            |ui, (ready, app): &mut (bool, App)| {
                if !*ready {
                    // No host fonts: the bundled faces and egui's fallbacks.
                    let root =
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                    crate::setup(ui.ctx(), &root, None);
                    *ready = true;
                    return;
                }
                super::show(app, ui);
            },
            (false, app),
        );
    harness.run_steps(6);
    harness
}

fn scene(app: App, size: egui::Vec2) -> Vec<String> {
    capture(&harness(app, size))
}

/// Every width of `make`'s state, by name.
fn widths(scenes: &mut BTreeMap<String, Vec<String>>, name: &str, make: impl Fn() -> App) {
    for (width, size) in SIZES {
        scenes.insert(format!("{name} {width}"), scene(make(), size));
    }
}

#[test]
fn every_page_draws_the_reviewed_scene_at_each_width() {
    let mut scenes = BTreeMap::new();
    for page in [Page::Installed, Page::Updates, Page::Search, Page::Clean] {
        widths(&mut scenes, &format!("{page:?}"), || {
            let mut app = dark(page);
            if page == Page::Search {
                app.query = "a".into();
                app.result_query = "a".into();
            }
            app
        });
    }
    // A row in hand: its page opens beside the list, or over it.
    widths(&mut scenes, "Installed chosen", || {
        let mut app = app(Page::Installed, Style::Modern, Appearance::Light);
        app.refresh_items();
        app.choose(1, true);
        app
    });
    // Checked, unchecked, held and failed rows.
    widths(&mut scenes, "Updates marked", || {
        let mut app = dark(Page::Updates);
        app.refresh_items();
        let rows = app.shown_rows().to_vec();
        app.set_row_checked(&rows[0], false);
        app.held = serde_json::from_value(json!([
            {"reason": "password", "source": "apt", "name": "htop"},
        ]))
        .expect("a held update");
        app.failed_rows
            .insert(rows[4].identity(), "The download was interrupted".into());
        app
    });
    check("pages", &scenes);
}

#[test]
fn empty_pages_say_why_in_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    let empty = |page: Page| app_with(page, Style::Modern, Appearance::Dark, json!([]));
    for page in [Page::Installed, Page::Updates, Page::Search, Page::Clean] {
        widths(&mut scenes, &format!("{page:?} empty"), || {
            let mut app = empty(page);
            app.report.phase = "finished".into();
            if page == Page::Search {
                app.query = "zzz".into();
                app.result_query = "zzz".into();
            }
            app
        });
    }
    widths(&mut scenes, "Search prompt", || empty(Page::Search));
    for phase in ["cancelled", "unsupported", "failed"] {
        widths(&mut scenes, &format!("Installed {phase}"), || {
            let mut app = empty(Page::Installed);
            app.report.phase = phase.into();
            if phase == "failed" {
                app.report.failures = serde_json::from_value(json!([
                    {"source": "snap", "kind": "unavailable", "detail": "Snap is not running"},
                ]))
                .expect("a failure");
            }
            app
        });
    }
    widths(&mut scenes, "Updates partly checked", || {
        let mut app = empty(Page::Updates);
        app.report.phase = "finished".into();
        app.report.successful_sources = vec!["apt".into(), "flatpak".into()];
        app.report.failures = serde_json::from_value(json!([
            {"source": "snap", "kind": "unavailable"},
        ]))
        .expect("a failure");
        app
    });
    widths(&mut scenes, "Installed filtered", || {
        let mut app = empty(Page::Installed);
        app.report.phase = "finished".into();
        app.filter = "nothing".into();
        app
    });
    check("empty", &scenes);
}

#[test]
fn every_style_draws_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    for style in [
        Style::Modern,
        Style::Retro,
        Style::Luna,
        Style::Glass,
        Style::Aqua,
        Style::Fluent,
        Style::Liquid,
        Style::Breeze,
        Style::Adwaita,
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            scenes.insert(
                format!("{style:?} {appearance:?}"),
                scene(app(Page::Updates, style, appearance), WIDE),
            );
        }
        let mut chosen = app(Page::Installed, style, Appearance::Light);
        chosen.refresh_items();
        chosen.choose(0, true);
        scenes.insert(format!("{style:?} chosen narrow"), scene(chosen, COMPACT));
    }
    check("styles", &scenes);
}

#[test]
fn every_settings_tab_draws_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    for (width, size) in [("wide", WIDE), ("compact", COMPACT)] {
        for tab in SettingsTab::ALL {
            let mut app = dark(Page::Settings);
            app.ui.settings_tab = tab;
            scenes.insert(format!("{tab:?} {width}"), scene(app, size));
        }
    }
    for style in [Style::Retro, Style::Fluent, Style::Liquid] {
        let mut app = app(Page::Settings, style, Appearance::Light);
        app.ui.settings_tab = SettingsTab::Appearance;
        scenes.insert(format!("Appearance {style:?}"), scene(app, WIDE));
    }
    check("settings", &scenes);
}

#[test]
fn toasts_and_the_drawer_draw_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    let toast = |text: &str, tone, action| Toast {
        text: text.into(),
        tone,
        action,
        shown: Instant::now(),
        lasts: Duration::from_secs(600),
        from_notice: false,
    };
    for (width, size) in [("wide", WIDE), ("compact", COMPACT)] {
        let mut app = dark(Page::Installed);
        app.restart_toast = Some(toast(
            "Restart PkgDeck to use the new version.",
            Tone::Success,
            Some(ToastAction::Restart),
        ));
        app.toast = Some(toast("Removed GIMP.", Tone::Muted, None));
        scenes.insert(format!("toasts {width}"), scene(app, size));
        let mut app = dark(Page::Installed);
        app.toast = Some(toast(
            "Couldn't remove GIMP: the package is in use by another program",
            Tone::Danger,
            None,
        ));
        scenes.insert(format!("danger {width}"), scene(app, size));
        let mut app = dark(Page::Installed);
        app.drawer_open = true;
        scenes.insert(format!("drawer {width}"), scene(app, size));
    }
    check("toasts", &scenes);
}
