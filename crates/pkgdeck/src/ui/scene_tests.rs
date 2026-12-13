//! Compare GPUI controls and paint commands at each breakpoint. The
//! test platform uses deterministic metrics, independent of host fonts.
//! Linux only, because the set of actions and settings varies by OS.
use super::scene::{app_with, capture, Fixture};
use crate::{
    app::{App, Toast, ToastAction},
    model::{Page, Tone},
    settings::{Appearance, Style},
    ui::SettingsTab,
};
use gpui::{point, px, Bounds, Modifiers, Pixels, Point};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::PathBuf,
    time::{Duration, Instant},
};

const WIDE: [f32; 2] = [1200.0, 800.0];
/// Below the rail width, above the medium list.
const MEDIUM: [f32; 2] = [760.0, 700.0];
/// The compact list, one column of text per row.
const COMPACT: [f32; 2] = [520.0, 760.0];
/// A named change to the app before it is drawn.
type Change<'a> = (&'a str, &'a dyn Fn(&mut App));

const SIZES: [(&str, [f32; 2]); 3] = [("wide", WIDE), ("medium", MEDIUM), ("compact", COMPACT)];

fn package(name: &str, display: &str, extra: Value) -> Value {
    let mut row = json!({
        "kind": "package", "name": name, "display_name": display, "source": "apt",
        // Not x86_64: on another machine that would be a foreign package,
        // and its row would name the architecture.
        "architecture": "all", "scope": "system", "scope_label": "System",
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

fn app(page: Page, style: Style, appearance: Appearance) -> App {
    app_with(page, style, appearance, rows(page))
}

fn dark(page: Page) -> App {
    app(page, Style::Modern, Appearance::Dark)
}

fn scene(app: App, size: [f32; 2]) -> Vec<String> {
    capture(&mut Fixture::new(app, size))
}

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

#[test]
fn dialogs_draw_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    let dialog = |open: &dyn Fn(&mut App)| {
        let mut app = dark(Page::Installed);
        open(&mut app);
        app
    };
    let states: [Change; 10] = [
        ("confirm", &|app| {
            app.confirmation = Some(
                serde_json::from_value(json!({
                    "action": "upgrade", "body": "Update 2 packages?",
                    "summary": "2 updates, 12 MB to download", "details": "apt-get upgrade",
                    "notes": ["The system restarts its services."],
                    "changes": ["Restarts the web server"],
                    "items": [
                        {"group": "Update", "icon_name": "updates", "title": "htop",
                         "from": "3.3", "to": "3.4", "size": "120 kB"},
                        {"group": "Update", "icon_name": "updates", "title": "Maps",
                         "from": "46", "to": "47", "size": "12 MB", "note": "User"},
                        {"group": "Install", "icon_name": "install", "title": "libfoo",
                         "to": "1.2", "preview": "A dependency"},
                    ],
                }))
                .expect("a confirmation"),
            );
            app.confirm_open = true;
        }),
        ("open link", &|app| {
            app.ui.open_dialog = true;
            app.ui.open_link = "https://example.invalid/app.flatpakref".into();
        }),
        ("repositories", &|app| {
            app.repositories = serde_json::from_value(json!({
                "repositories": [
                    {"backend": "apt", "name": "main", "title": "Debian main",
                     "url": "https://deb.debian.org/debian", "scope": "system", "enabled": true,
                     "priority": 500, "source_name": "APT"},
                    {"backend": "apt", "name": "backports", "title": "Backports",
                     "url": "https://deb.debian.org/debian", "scope": "system", "enabled": false,
                     "source_name": "APT"},
                    {"backend": "flatpak", "name": "flathub", "title": "Flathub",
                     "url": "https://dl.flathub.org/repo/", "scope": "user", "enabled": true,
                     "source_name": "Flatpak"},
                ],
                "errors": ["Snap: couldn't list stores"],
                "features": {"flatpak_user": true, "flatpak_system": true, "apt_editor": true},
            }))
            .expect("repositories");
            app.ui.repos_open = true;
        }),
        ("add repository", &|app| {
            app.ui.add_repo = Some(super::dialogs::AddRepo {
                name: "flathub beta".into(),
                url: "https://example.invalid/beta.flatpakrepo".into(),
                user: true,
            });
        }),
        ("source checks", &|app| app.ui.checks_open = true),
        ("setup", &|app| app.ui.setup_open = true),
        ("picker", &|app| app.ui.picker_open = true),
        ("unavailable sources", &|app| {
            app.ui.picker_open = true;
            app.ui.picker_unavailable = true;
        }),
        ("screenshot", &|app| {
            app.ui.screenshot = Some(("".into(), "A screenshot that didn't load".into()));
        }),
        ("dependencies", &|app| {
            app.refresh_items();
            app.choose(0, true);
            app.details = crate::model::Details {
                package: app.selected_row().cloned(),
                dependencies: ["libc6", "libgtk-3-0", "libpng16"]
                    .map(str::to_owned)
                    .into(),
                ..Default::default()
            };
            app.ui.dependencies_open = true;
        }),
    ];
    for (name, open) in states {
        for (width, size) in [("wide", WIDE), ("compact", COMPACT)] {
            scenes.insert(format!("{name} {width}"), scene(dialog(open), size));
        }
    }
    check("dialogs", &scenes);
}

#[test]
fn activity_and_progress_draw_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    let entries = || -> Vec<crate::model::Activity> {
        serde_json::from_value(json!([
            {"id": 3, "frontend": "gui", "state": "running", "started_at": 1_700_000_300,
             "operations": [{"action": "upgrade", "target": {"source": "apt", "name": "htop"}}],
             "labels": ["Updating htop"], "outcomes": [], "reasons": [], "log": [], "output": ""},
            {"id": 2, "frontend": "gui", "state": "failed", "started_at": 1_700_000_100,
             "finished_at": 1_700_000_160,
             "operations": [{"action": "remove", "target": {"source": "apt", "name": "gimp"}}],
             "labels": ["Removing GIMP"], "outcomes": ["failed"],
             "reasons": ["The package is in use"], "log": [], "output": "E: dpkg was interrupted"},
            {"id": 1, "frontend": "pkd", "state": "finished", "started_at": 1_700_000_000,
             "finished_at": 1_700_000_030,
             "operations": [{"action": "install", "target": {"source": "flatpak", "name": "org.gnome.Maps"}}],
             "labels": ["Installing Maps"], "outcomes": ["finished"], "reasons": [null],
             "log": [], "output": ""},
        ]))
        .expect("activity")
    };
    for (width, size) in [("wide", WIDE), ("compact", COMPACT)] {
        let mut app = dark(Page::Updates);
        app.activity = entries();
        app.drawer_open = true;
        scenes.insert(format!("drawer {width}"), scene(app, size));
        // An opened card turns its arrow up, and a long title stops short
        // of the time.
        let mut app = dark(Page::Updates);
        app.activity = entries();
        app.activity[2].labels[0] =
            "Installing Maps, Weather, Clocks, Contacts, Calendar, Characters, Fonts, Logs, Disks, Boxes and Photos".into();
        app.expanded.insert(2);
        app.drawer_open = true;
        scenes.insert(format!("opened {width}"), scene(app, size));
        let mut app = dark(Page::Updates);
        app.activity = entries();
        app.writing = true;
        app.busy = true;
        app.progress = serde_json::from_value(json!({
            "activity_id": 3, "label": "Updating htop", "done": 1, "total": 3,
            "transferred": 1_048_576u64, "transfer_total": 4_194_304u64, "fraction": 0.25,
            "action": "upgrade", "sources": ["apt"],
            "targets": [{"source": "apt", "name": "htop"}],
            "current": {"source": "apt", "name": "htop"},
        }))
        .expect("progress");
        scenes.insert(format!("progress {width}"), scene(app, size));
        let mut app = dark(Page::Installed);
        app.notice = serde_json::from_value(json!({
            "kind": "error", "title": "Couldn't remove GIMP",
            "detail": "The package is in use by another program.", "output": "E: in use",
            "retry": true, "operation": "remove", "urgent": true,
        }))
        .expect("a notice");
        app.notice_page = Page::Installed;
        scenes.insert(format!("notice {width}"), scene(app, size));
    }
    check("activity", &scenes);
}

#[test]
fn package_pages_draw_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    let details = |name: &str| -> crate::model::Details {
        serde_json::from_value(json!({
            "description": format!("{name} does many things.\n\nIt has a second paragraph that runs long enough to wrap across the page at every width."),
            "homepage": "https://example.invalid", "publisher": "Example Inc.",
            "license": "GPL-3.0-or-later", "dependencies": ["libc6", "libgtk-3-0", "libpng16"],
            "screenshots": [], "launchable": true,
        }))
        .expect("details")
    };
    for page in [Page::Installed, Page::Updates, Page::Search, Page::Clean] {
        for (width, size) in SIZES {
            let mut app = dark(page);
            app.refresh_items();
            app.choose(0, true);
            let mut chosen = details("The first row");
            chosen.package = app.selected_row().cloned();
            app.details = chosen;
            scenes.insert(format!("{page:?} {width}"), scene(app, size));
        }
    }
    // A file or link opened from outside, over the list.
    for (width, size) in SIZES {
        let mut app = dark(Page::Search);
        let mut opened = details("An opened bundle");
        opened.package = app.rows.get(3).cloned();
        opened.location = "/home/user/Downloads/krita.flatpakref".into();
        app.opened = Some(opened);
        scenes.insert(format!("opened {width}"), scene(app, size));
    }
    check("package-pages", &scenes);
}

#[test]
fn look_settings_draw_the_reviewed_scene() {
    use crate::settings::{Accent, Density, TextSize};
    let mut scenes = BTreeMap::new();
    let look = |change: &dyn Fn(&mut App)| {
        let mut app = dark(Page::Updates);
        change(&mut app);
        app
    };
    let looks: [Change; 9] = [
        ("purple", &|app| app.settings.accent = Accent::Purple),
        ("graphite", &|app| app.settings.accent = Accent::Graphite),
        ("custom", &|app| {
            app.settings.accent = Accent::Custom;
            app.settings.custom_accent = "#c0ffee".into();
        }),
        ("square", &|app| app.settings.roundness = 0.0),
        ("round", &|app| app.settings.roundness = 2.0),
        ("small text", &|app| {
            app.settings.text_size = TextSize::Small
        }),
        ("larger text", &|app| {
            app.settings.text_size = TextSize::Larger
        }),
        ("compact rows", &|app| {
            app.settings.density = Density::Compact
        }),
        ("roomy rows", &|app| app.settings.density = Density::Roomy),
    ];
    for (name, change) in looks {
        scenes.insert(name.into(), scene(look(change), WIDE));
    }
    check("looks", &scenes);
}

#[test]
fn long_lists_and_pointer_feedback_draw_the_reviewed_scene() {
    let mut scenes = BTreeMap::new();
    let long = || {
        let rows: Vec<Value> = (0..60)
            .map(|n| {
                package(
                    &format!("package-{n:02}"),
                    &format!("Package {n:02}"),
                    json!({}),
                )
            })
            .collect();
        app_with(
            Page::Installed,
            Style::Modern,
            Appearance::Dark,
            Value::Array(rows),
        )
    };
    for (width, size) in SIZES {
        scenes.insert(format!("long {width}"), scene(long(), size));
    }
    for style in [
        Style::Retro,
        Style::Luna,
        Style::Glass,
        Style::Aqua,
        Style::Liquid,
        Style::Breeze,
    ] {
        let mut app = long();
        app.settings.style = style;
        scenes.insert(format!("long {style:?}"), scene(app, MEDIUM));
    }
    // Scrolled to the end with the keyboard, the last row chosen.
    let mut focused = long();
    focused.ui.focus_list = true;
    let mut ended = Fixture::new(focused, WIDE);
    ended.cx.simulate_keystrokes("end");
    ended.draw();
    scenes.insert("long end".into(), capture(&mut ended));
    // The pointer over a row, then over its button.
    for (width, size) in SIZES {
        let mut pointed = Fixture::new(dark(Page::Installed), size);
        let row = pointed.row("htop");
        pointed.hover_at(row.center());
        scenes.insert(format!("hover row {width}"), capture(&mut pointed));
        pointed.hover_button(row);
        scenes.insert(format!("hover button {width}"), capture(&mut pointed));
    }
    check("lists", &scenes);
}

impl Fixture {
    pub fn hover_at(&mut self, point: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(point, None, Modifiers::default());
        self.draw();
    }

    pub fn hover_button(&mut self, row: Bounds<Pixels>) {
        self.hover_at(point(row.right() - px(26.), row.center().y));
    }
}
/// Coordinates within this many points of the reviewed copy still match.
/// Float results can differ in the last bits between CPUs; a layout change
/// moves something by at least a pixel.
const TOLERANCE: f64 = 0.26;

fn tokens(line: &str) -> Vec<&str> {
    line.split([' ', ',', '/'])
        .flat_map(|token| token.split(".."))
        .filter(|token| !token.is_empty())
        .collect()
}

fn same(actual: &str, expected: &str) -> bool {
    let (a, b) = (tokens(actual), tokens(expected));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            a == b
                || matches!((a.parse::<f64>(), b.parse::<f64>()),
                    (Ok(a), Ok(b)) if (a - b).abs() < TOLERANCE)
        })
}

#[test]
fn scene_comparison_accepts_subpixel_drift_but_preserves_labels_and_structure() {
    assert!(same("Title 2,0..4/8", "Title 2 0 4 8"));
    assert!(same("Title 0,10", "Title 0.25,9.75"));
    assert!(!same("Title 0", "Title 0.26"));
    assert!(!same("Title -0.26", "Title 0"));
    assert!(!same("Title 1", "Menu 1"));
    assert!(!same("1", "1 2"));
    assert!(!same("1 2", "1"));
    assert!(!same("1", "Menu"));
}

/// Compares the scenes with the reviewed copy named `name`.
pub fn check(name: &str, scenes: &BTreeMap<String, Vec<String>>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/scenes")
        .join(format!("{name}.txt"));
    let mut text = String::new();
    for (scene, lines) in scenes {
        let _ = writeln!(text, "== {scene}");
        for line in lines {
            let _ = writeln!(text, "{line}");
        }
    }
    if std::env::var_os("PKGDECK_UPDATE_LAYOUT").is_some() {
        std::fs::create_dir_all(path.parent().expect("the fixture has a folder"))
            .expect("the fixture folder can be made");
        std::fs::write(&path, text).expect("the fixture can be written");
        return;
    }
    let reviewed = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut expected: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut current = None;
    for line in reviewed.lines() {
        if let Some(scene) = line.strip_prefix("== ") {
            current = Some(scene);
            expected.entry(scene).or_default();
        } else if let Some(scene) = current {
            expected.entry(scene).or_default().push(line);
        }
    }
    assert_eq!(
        scenes.keys().map(String::as_str).collect::<Vec<_>>(),
        expected.keys().copied().collect::<Vec<_>>(),
        "{name}: the scenes differ"
    );
    for (scene, lines) in scenes {
        let reviewed = &expected[scene.as_str()];
        for (index, (actual, wanted)) in lines.iter().zip(reviewed).enumerate() {
            assert!(
                same(actual, wanted),
                "{name}/{scene} line {index}:\n  drawn:    {actual}\n  reviewed: {wanted}"
            );
        }
        assert_eq!(
            lines.len(),
            reviewed.len(),
            "{name}/{scene}: drawn {} lines, reviewed {}; first extra: {:?}",
            lines.len(),
            reviewed.len(),
            lines.get(reviewed.len()).or(None).map_or_else(
                || reviewed.get(lines.len()).copied().unwrap_or_default(),
                String::as_str
            ),
        );
    }
}
