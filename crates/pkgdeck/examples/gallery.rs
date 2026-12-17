//! Renders each page with sample data to `target/gallery/*.png`, without a
//! display, so the look can be checked by eye:
//! `cargo run -p pkgdeck --example gallery`. `--only <text>` renders just
//! the shots whose name has `text`; `--styles`, `--mixes` and
//! `--accents` render more. `--check-overlays` checks the first frame of a
//! drawer and a dialog without writing images. `--measure-lists` times
//! warm GPUI redraws separately from startup and image encoding. Add
//! `--styles` to measure all nine styles instead of Modern alone.

mod support;

use pkgdeck::{
    app::{Launch, Toast, ToastAction},
    model::{self, Page, Tone},
    platform::Platform,
    settings::{Accent, Store},
    App,
};
use serde_json::json;
use std::path::PathBuf;
use support::Renderer;

fn sample_app() -> App {
    let (store, settings) = Store::open(None, None);
    let mut app = App::with_controller(
        pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
            Ok(pkgdeck_core::engine::Engine::default())
        }),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    let row = |name: &str,
               display: &str,
               source: &str,
               installed: Option<&str>,
               candidate: Option<&str>,
               update: &str,
               summary: &str| {
        serde_json::from_value::<model::Row>(json!({
            "kind": "package", "name": name, "display_name": display, "source": source,
            "architecture": "x86_64", "scope": "system", "scope_label": "System",
            "installed": installed, "candidate": candidate, "update": update, "summary": summary,
            "same_app_from": [], "same_app_group": null,
        }))
        .unwrap()
    };
    app.rows = vec![
        row(
            "org.mozilla.firefox",
            "Firefox",
            "flatpak",
            Some("131.0.2"),
            Some("132.0"),
            "available",
            "Fast, private and safe web browser",
        ),
        row(
            "gimp",
            "GIMP",
            "apt",
            Some("2.10.36"),
            None,
            "current",
            "GNU Image Manipulation Program",
        ),
        row(
            "ripgrep",
            "",
            "cargo",
            Some("14.1.0"),
            Some("14.1.1"),
            "available",
            "Recursively search directories for a regex pattern",
        ),
        row(
            "node",
            "Node.js",
            "homebrew",
            Some("22.9.0"),
            None,
            "current",
            "Platform built on V8 to build network applications",
        ),
        row(
            "htop",
            "",
            "apt",
            Some("3.3.0"),
            None,
            "current",
            "Interactive processes viewer",
        ),
        row(
            "com.visualstudio.code",
            "Visual Studio Code",
            "flatpak",
            Some("1.94.2"),
            None,
            "current",
            "Code editing. Redefined.",
        ),
        row(
            "typescript",
            "",
            "npm",
            Some("5.6.3"),
            Some("5.6.4"),
            "available",
            "TypeScript is a language for application scale JavaScript development",
        ),
        row(
            "uv",
            "",
            "uv",
            Some("0.4.20"),
            None,
            "current",
            "An extremely fast Python package and project manager",
        ),
        row(
            "org.kde.krita",
            "Krita",
            "flatpak",
            None,
            Some("5.2.6"),
            "unknown",
            "Digital painting, creative freedom",
        ),
    ];
    app.catalog = serde_json::from_value(json!([
        {"source": "apt", "name": "APT", "available": true, "capabilities": ["search", "installed", "upgrade", "clean", "refresh"]},
        {"source": "flatpak", "name": "Flatpak", "available": true, "capabilities": ["search", "installed", "upgrade"]},
        {"source": "cargo", "name": "Cargo", "available": true, "capabilities": ["installed", "upgrade"]},
        {"source": "snap", "name": "Snap", "available": false, "summary": "snapd isn't running"},
        {"source": "homebrew", "name": "Homebrew", "available": false, "check_failed": true, "summary": "Homebrew took too long to answer."},
    ]))
    .unwrap();
    app.background =
        serde_json::from_value(json!({"last_check": model::now() - 600, "available": 3})).unwrap();
    app.invalidate();
    app
}

fn offline(app: &mut App, page: Page) {
    app.page = page;
    app.invalidate();
}

/// Cleanup tasks, biggest first, as Clean lists them.
fn clean_rows(app: &mut App) {
    let task = |name: &str, display: &str, source: &str, kind: &str, summary: &str, bytes: u64| {
        serde_json::from_value::<model::Row>(json!({
                "kind": "cleanup", "name": name, "display_name": display, "source": source,
                "cleanup_key": name, "cleanup_kind": kind, "cleanup_opt_in": matches!(kind, "data" | "orphan_dependencies" | "duplicate_copy"), "summary": summary, "preview": "", "bytes": bytes,
            }))
            .unwrap()
    };
    app.rows = vec![
        task(
            "sccache",
            "sccache compiler cache",
            "dev-caches",
            "package_cache",
            "Manages its own size limit",
            2_000_000_000,
        ),
        task(
            "worktrees:/fake/project",
            "project worktrees",
            "projects",
            "worktree",
            "2 finished worktrees",
            3_000_000_000,
        ),
        task(
            "build:~/code/website",
            "website build files",
            "projects",
            "build_files",
            "Unchanged for 3 months",
            2_400_000_000,
        ),
        task(
            "cargo",
            "Cargo downloads",
            "dev-caches",
            "package_cache",
            "Downloaded crates and Git checkouts",
            1_800_000_000,
        ),
        task(
            "unused-images",
            "Unused images",
            "docker",
            "unused",
            "4 images no container uses",
            950_000_000,
        ),
        task(
            "brew-cleanup",
            "Old Homebrew downloads and versions",
            "homebrew",
            "package_cache",
            "Old files that brew cleanup would remove",
            310_000_000,
        ),
        task(
            "unused-volumes",
            "Unused volumes",
            "docker",
            "data",
            "2 volumes no container uses",
            120_000_000,
        ),
        task(
            "apt-autoremove",
            "Unused dependencies",
            "apt",
            "orphan_dependencies",
            "3 packages nothing needs",
            48_000_000,
        ),
    ];
}

struct Gallery {
    renderer: Option<Renderer>,
    only: Option<String>,
}

impl Gallery {
    fn render(&mut self, name: &str, size: [f32; 2], dark: bool, prepare: impl FnOnce(&mut App)) {
        if self.only.as_ref().is_some_and(|only| !name.contains(only)) {
            return;
        }
        let mut app = sample_app();
        prepare(&mut app);
        app.settings.automatic_style = false;
        app.settings.appearance = if dark {
            pkgdeck::settings::Appearance::Dark
        } else {
            pkgdeck::settings::Appearance::Light
        };
        let renderer = self.renderer.get_or_insert_with(Renderer::new);
        renderer.show_app(size, app);
        let image = renderer.capture();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/gallery");
        std::fs::create_dir_all(&dir).expect("create the gallery directory");
        image
            .save(dir.join(format!("{name}.png")))
            .expect("save the gallery image");
    }
}

// Run this on the main thread. On macOS the renderer uses AppKit for fonts.
fn check_overlays() {
    let mut renderer = Renderer::new();
    for (page, name) in [
        (Page::Installed, "Activity"),
        (Page::Settings, "Repositories"),
    ] {
        let mut app = sample_app();
        offline(&mut app, page);
        // Isolate the overlay from the page's own entrance animation.
        app.page_changed -= std::time::Duration::from_secs(1);
        app.drawer_open = page == Page::Installed;
        app.ui.repos_open = page == Page::Settings;
        let view = renderer.show_app([900., 600.], app);
        let first = renderer.capture();
        // The reduced-motion rendering is the settled state of the same view.
        view.update(&mut renderer.cx, |window, _| {
            window.app.settings.reduce_motion = true;
        });
        let settled = renderer.capture();
        view.update(&mut renderer.cx, |window, _| {
            window.app.drawer_open = false;
            window.app.ui.repos_open = false;
        });
        assert!(settled != renderer.capture(), "missing {name} overlay");
        let changed = first
            .pixels()
            .zip(settled.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(changed, 0, "{name} pixels still changing after capture");
    }
}

/// Each style with the other options pushed to their ends, to see they
/// mix: a picked colour, corners, room, face and size. Only these with
/// `--mixes`.
fn mixes(gallery: &mut Gallery) {
    use pkgdeck::settings::{Accent, Density, Style, TextSize, Typeface};
    let mixes = [
        (
            Style::Modern,
            false,
            "#00ff66",
            0.0,
            Density::Compact,
            Typeface::System,
            TextSize::Small,
        ),
        (
            Style::Retro,
            true,
            "#ffe14d",
            2.0,
            Density::Roomy,
            Typeface::Inter,
            TextSize::Larger,
        ),
        (
            Style::Luna,
            true,
            "#ff4fa3",
            0.0,
            Density::Compact,
            Typeface::Style,
            TextSize::Large,
        ),
        (
            Style::Glass,
            false,
            "#0b3d0b",
            2.0,
            Density::Roomy,
            Typeface::System,
            TextSize::Small,
        ),
        (
            Style::Aqua,
            false,
            "#fff3b0",
            0.0,
            Density::Roomy,
            Typeface::Inter,
            TextSize::Normal,
        ),
        (
            Style::Aqua,
            true,
            "#ff8a00",
            2.0,
            Density::Compact,
            Typeface::Inter,
            TextSize::Small,
        ),
        (
            Style::Fluent,
            true,
            "#60cdff",
            1.0,
            Density::Normal,
            Typeface::Style,
            TextSize::Normal,
        ),
        (
            Style::Fluent,
            false,
            "#c42b1c",
            2.0,
            Density::Roomy,
            Typeface::Inter,
            TextSize::Large,
        ),
        (
            Style::Liquid,
            false,
            "#007aff",
            1.0,
            Density::Normal,
            Typeface::Style,
            TextSize::Normal,
        ),
        (
            Style::Liquid,
            true,
            "#ff375f",
            0.0,
            Density::Compact,
            Typeface::System,
            TextSize::Small,
        ),
    ];
    for (style, dark, color, roundness, density, typeface, size) in mixes {
        let set = |app: &mut App| {
            app.settings.style = style;
            app.settings.accent = Accent::Custom;
            app.settings.custom_accent = color.to_owned();
            app.settings.roundness = roundness;
            app.settings.density = density;
            app.settings.typeface = typeface;
            app.settings.text_size = size;
        };
        let name = style.name().to_lowercase().replace(' ', "-");
        gallery.render(
            &format!("mix-{name}-installed"),
            [1180.0, 780.0],
            dark,
            |app| {
                set(app);
                offline(app, Page::Installed);
                app.refresh_items();
                app.selected = Some(app.rows[app.items[1].raw].identity());
            },
        );
        gallery.render(
            &format!("mix-{name}-settings"),
            [1180.0, 1100.0],
            dark,
            |app| {
                set(app);
                offline(app, Page::Settings);
            },
        );
    }
}

/// Settings and a chosen row in every style, mode and accent, plus a
/// colour picked by hand and each of Modern's themes. Only these with
/// `--accents`.
fn accents(gallery: &mut Gallery) {
    use pkgdeck::settings::{Accent, DarkTheme, LightTheme, Style};
    let mut shot = |name: String, dark: bool, set: &dyn Fn(&mut App)| {
        gallery.render(&format!("{name}-settings"), [1180.0, 760.0], dark, |app| {
            set(app);
            offline(app, Page::Settings);
        });
        gallery.render(&format!("{name}-selected"), [1180.0, 520.0], dark, |app| {
            set(app);
            offline(app, Page::Installed);
            app.refresh_items();
            app.selected = Some(app.rows[app.items[1].raw].identity());
        });
    };
    for style in Style::ALL {
        let name = style.name().to_lowercase().replace(' ', "-");
        for dark in [false, true] {
            let mode = if dark { "dark" } else { "light" };
            for accent in Accent::ALL.into_iter().chain([Accent::Custom]) {
                let label = accent.name().to_lowercase();
                shot(format!("accent-{name}-{mode}-{label}"), dark, &|app| {
                    app.settings.style = style;
                    app.settings.accent = accent;
                    app.settings.custom_accent = "#e8c547".into();
                });
            }
        }
    }
    for theme in [DarkTheme::Charcoal, DarkTheme::Black, DarkTheme::Slate] {
        shot(
            format!("theme-dark-{theme:?}").to_lowercase(),
            true,
            &|app| {
                app.settings.dark_theme = theme;
            },
        );
    }
    for theme in [LightTheme::Classic, LightTheme::White, LightTheme::Paper] {
        shot(
            format!("theme-light-{theme:?}").to_lowercase(),
            false,
            &|app| {
                app.settings.light_theme = theme;
            },
        );
    }
}

fn long_list(app: &mut App, page: Page, count: usize) {
    offline(app, page);
    let sample = app.rows[0].clone();
    app.rows = (0..count)
        .map(|i| {
            let mut row = sample.clone();
            row.name = format!("org.example.Editor{i}");
            row.display_name = format!("Editor {i:05}");
            row
        })
        .collect();
}

// Time the work done by the application and GPUI to prepare a frame.
// No screenshot readback, window server, frame pacing or package queries.
fn measure_lists() {
    use pkgdeck::settings::Style;
    let styles: &[Style] = if std::env::args().any(|arg| arg == "--styles") {
        &Style::ALL
    } else {
        &[Style::Modern]
    };
    let mut renderer = Renderer::new();
    for &style in styles {
        println!("{}", style.name());
        measure_style(&mut renderer, style);
    }
}

fn measure_style(renderer: &mut Renderer, style: pkgdeck::settings::Style) {
    use std::time::{Duration, Instant};
    for (page, filtered, mixed) in [
        (Page::Installed, false, false),
        (Page::Updates, false, false),
        (Page::Installed, true, false),
        (Page::Installed, true, true),
    ] {
        for count in [100, 10_000] {
            let mut app = sample_app();
            long_list(&mut app, page, count);
            if mixed {
                // Also cover a large system installation with user packages.
                for row in app.rows.iter_mut().step_by(10) {
                    row.scope = json!({"user":{"uid":1000}});
                }
            }
            if filtered {
                // Type a filter that hides only the selected package.
                let last = app.rows.last_mut().expect("selected package");
                last.name = "org.example.Player".into();
                last.display_name = "Player".into();
                app.selected = Some(last.identity());
                app.filter = "editor".into();
            }
            app.settings.automatic_style = false;
            app.settings.style = style;
            let view = renderer.show_app([1180., 780.], app);
            let frame = Duration::from_millis(16);
            for _ in 0..10 {
                renderer.frame(frame);
            }
            renderer.cx.update(|cx| {
                let app = &view.read(cx).app;
                assert_eq!(app.items.len(), count - usize::from(filtered));
                assert_eq!(app.selected.is_some(), filtered);
                assert!(app.selected_index().is_none());
            });
            let mut samples = Vec::with_capacity(100);
            for _ in 0..100 {
                let start = Instant::now();
                renderer.frame(frame);
                samples.push(start.elapsed().as_micros());
            }
            samples.sort_unstable();
            let scope = if mixed { " mixed" } else { "" };
            let state = if filtered { " filtered" } else { "" };
            println!(
                "{page:?}{scope}{state} {count} rows, median {} us, p95 {} us",
                samples[49], samples[94]
            );
            if filtered {
                // Type and erase the final letter while the same selection
                // stays hidden. Include rebuilding the list in the frame.
                samples.clear();
                for i in 0..100 {
                    let start = Instant::now();
                    renderer.cx.update(|cx| {
                        view.update(cx, |view, _| {
                            view.app
                                .set_filter(if i % 2 == 0 { "edito" } else { "editor" });
                        });
                    });
                    renderer.frame(frame);
                    samples.push(start.elapsed().as_micros());
                }
                samples.sort_unstable();
                println!(
                    "{page:?}{scope} typing {count} rows, median {} us, p95 {} us",
                    samples[49], samples[94]
                );
            }
        }
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--measure-lists") {
        return measure_lists();
    }
    if std::env::args().any(|arg| arg == "--check-overlays") {
        return check_overlays();
    }
    let mut gallery = Gallery {
        renderer: None,
        only: std::env::args().skip_while(|arg| arg != "--only").nth(1),
    };
    if std::env::args().any(|arg| arg == "--mixes") {
        return mixes(&mut gallery);
    }
    if std::env::args().any(|arg| arg == "--accents") {
        return accents(&mut gallery);
    }
    // Update all part way: one done, one running, one waiting. Only the
    // card moves; each row carries a quiet mark.
    for dark in [false, true] {
        let mode = if dark { "dark" } else { "light" };
        gallery.render(
            &format!("batch-progress-{mode}"),
            [1180.0, 640.0],
            dark,
            |app| {
                let id = |name: &str, source: &str| json!({"source": source, "name": name, "architecture": "x86_64", "scope": "system"});
                offline(app, Page::Updates);
                app.writing = true;
                app.progress = serde_json::from_value(json!({
                "label": "Updating ripgrep", "total": 5, "done": 2,
                "targets": [id("org.mozilla.firefox", "flatpak"), id("gimp", "apt"), id("ripgrep", "cargo"), id("node", "homebrew"), id("htop", "apt")],
                "finished": [id("org.mozilla.firefox", "flatpak"), id("gimp", "apt")],
                "current": id("ripgrep", "cargo"),
            }))
            .unwrap();
            },
        );
    }
    // Each style, light and dark, on a list and on Settings. Only these
    // with `--styles`.
    for style in pkgdeck::settings::Style::ALL {
        let name = style.name().to_lowercase().replace(' ', "-");
        for dark in [false, true] {
            let mode = if dark { "dark" } else { "light" };
            gallery.render(
                &format!("style-{name}-installed-{mode}"),
                [1180.0, 780.0],
                dark,
                |app| {
                    app.settings.style = style;
                    app.settings.accent = Accent::Blue;
                    offline(app, Page::Installed);
                },
            );
            // A narrow scrolling list, at the largest text setting.
            gallery.render(
                &format!("style-{name}-rows-{mode}"),
                [900., 570.],
                dark,
                |app| {
                    app.settings.style = style;
                    app.settings.text_size = pkgdeck::settings::TextSize::Larger;
                    long_list(app, Page::Installed, 100);
                    app.selected = Some(app.rows[1].identity());
                },
            );
            // A row chosen, as each style marks it.
            gallery.render(
                &format!("style-{name}-selected-{mode}"),
                [1180.0, 780.0],
                dark,
                |app| {
                    app.settings.style = style;
                    app.settings.accent = Accent::Blue;
                    offline(app, Page::Installed);
                    app.refresh_items();
                    app.selected = Some(app.rows[app.items[1].raw].identity());
                },
            );
            // Short enough that the page scrolls, to see the bar.
            gallery.render(
                &format!("style-{name}-scroll-{mode}"),
                [900.0, 420.0],
                dark,
                |app| {
                    app.settings.style = style;
                    app.settings.accent = Accent::Blue;
                    offline(app, Page::Settings);
                },
            );
            // Nothing to update: the empty state and its button.
            gallery.render(
                &format!("style-{name}-updates-{mode}"),
                [900.0, 600.0],
                dark,
                |app| {
                    app.settings.style = style;
                    app.settings.accent = Accent::Blue;
                    offline(app, Page::Updates);
                    app.background.available = 0;
                    app.rows.clear();
                    app.invalidate();
                },
            );
            gallery.render(
                &format!("style-{name}-settings-{mode}"),
                [1180.0, 1100.0],
                dark,
                |app| {
                    app.settings.style = style;
                    app.settings.accent = Accent::Blue;
                    offline(app, Page::Settings);
                },
            );
        }
    }
    if std::env::args().any(|arg| arg == "--styles") {
        return;
    }
    gallery.render("search-empty", [1180.0, 780.0], true, |app| {
        app.rows.clear()
    });
    gallery.render("installed", [1180.0, 780.0], true, |app| {
        offline(app, Page::Installed)
    });
    gallery.render("installed-light", [1180.0, 780.0], false, |app| {
        offline(app, Page::Installed)
    });
    gallery.render("details", [1280.0, 800.0], true, |app| {
        offline(app, Page::Installed);
        app.refresh_items();
        app.selected = Some(app.rows[app.items[0].raw].identity());
        app.page_open = true;
    });
    // An installed Flatpak's page with its own data folder, and without.
    for (name, data) in [("details-data", true), ("details-no-data", false)] {
        gallery.render(name, [1280.0, 800.0], true, move |app| {
            offline(app, Page::Installed);
            app.refresh_items();
            let firefox = app
                .rows
                .iter()
                .find(|row| row.name == "org.mozilla.firefox")
                .cloned()
                .unwrap();
            app.selected = Some(firefox.identity());
            app.page_open = true;
            let mut details: model::Details = serde_json::from_value(json!({
                "description": "Fast, private and safe web browser",
                "publisher": "Mozilla",
                "license": "MPL-2.0",
                "data": data.then(|| json!({
                    "folder": "/home/fixture/.var/app/org.mozilla.firefox",
                    "shown": "~/.var/app/org.mozilla.firefox",
                    "size": "1.2 GB",
                })),
            }))
            .unwrap();
            details.package = Some(firefox);
            app.details = details;
        });
    }
    // Wait for new releases: the settings, and a clock on what's too new.
    use pkgdeck::ui::SettingsTab;
    for (name, size, dark, enabled, text_size) in [
        ("release-wait-off", [1180.0, 1000.0], false, false, None),
        ("release-wait-on", [1180.0, 1320.0], false, true, None),
        ("release-wait-on-dark", [1180.0, 1320.0], true, true, None),
        (
            "release-wait-narrow-largest",
            [620.0, 1800.0],
            false,
            true,
            Some(pkgdeck::settings::TextSize::Larger),
        ),
    ] {
        gallery.render(name, size, dark, |app| {
            offline(app, Page::Settings);
            app.ui.settings_tab = SettingsTab::Updates;
            app.release_wait.enabled = enabled;
            app.release_wait.hours = 72;
            app.release_wait.skipped = vec!["cargo".into()];
            if let Some(text_size) = text_size {
                app.settings.text_size = text_size;
            }
        });
    }
    for (name, size) in [
        ("release-wait-row", [1180.0, 640.0]),
        ("release-wait-row-narrow", [640.0, 640.0]),
    ] {
        gallery.render(name, size, false, |app| {
            app.rows[0].waiting_until = Some(pkgdeck_core::release_wait::now() + 20 * 3600);
            offline(app, Page::Updates);
        });
    }
    gallery.render("updates", [1180.0, 780.0], false, |app| {
        offline(app, Page::Updates);
        let rows: Vec<model::Row> = app
            .rows
            .iter()
            .filter(|r| r.has_update())
            .cloned()
            .collect();
        app.rows = rows;
        app.invalidate();
    });
    for (name, update) in [
        ("apt-kept-back-before", "available"),
        ("apt-kept-back-after", "kept_back"),
    ] {
        gallery.render(name, [1120.0, 640.0], true, |app| {
            app.rows = [
                (
                    "libpowerdevilcore2",
                    "Shared library for KDE power management",
                ),
                ("powerdevil", "KDE power management service"),
                (
                    "powerdevil-data",
                    "Data files for the KDE power management service",
                ),
            ]
            .into_iter()
            .map(|(name, summary)| {
                serde_json::from_value(json!({
                    "kind": "package", "name": name, "source": "apt", "scope": "system",
                    "scope_label": "System", "architecture": "amd64", "summary": summary,
                    "installed": "4:6.6.6-0ubuntu0.1", "candidate": "4:6.6.7-0ubuntu0.1",
                    "update": update,
                }))
                .unwrap()
            })
            .collect();
            app.background.available = if update == "available" {
                app.rows.len() as u64
            } else {
                0
            };
            offline(app, Page::Updates);
        });
    }
    gallery.render("clean", [1500.0, 860.0], true, |app| {
        clean_rows(app);
        app.rows[3].preview =
            "Empties these folders:\n~/.cargo/registry/cache\n~/.cargo/registry/src\n~/.cargo/git/checkouts".into();
        offline(app, Page::Clean);
        app.refresh_items();
        app.selected = Some(app.rows[app.items[1].raw].identity());
    });
    for tab in pkgdeck::ui::SettingsTab::ALL {
        let name = tab.name().to_lowercase();
        gallery.render(&format!("settings-{name}"), [1180.0, 1100.0], true, |app| {
            offline(app, Page::Settings);
            app.ui.settings_tab = tab;
            app.ui.cleanup_choices_open = tab == SettingsTab::Clean;
        });
    }
    for width in [900.0, 700.0, 460.0] {
        for tab in [
            pkgdeck::ui::SettingsTab::Appearance,
            pkgdeck::ui::SettingsTab::Clean,
        ] {
            let name = tab.name().to_lowercase();
            gallery.render(
                &format!("settings-{name}-{width}"),
                [width, 1700.0],
                true,
                |app| {
                    offline(app, Page::Settings);
                    app.ui.settings_tab = tab;
                },
            );
        }
    }
    gallery.render("narrow", [520.0, 760.0], true, |app| {
        offline(app, Page::Installed)
    });
    gallery.render("activity", [1180.0, 780.0], true, |app| {
        offline(app, Page::Installed);
        app.drawer_open = true;
        app.activity = serde_json::from_value(json!([
            {"id": 1, "operations": [{"install": {"backend": "flatpak", "name": "org.kde.krita"}}], "labels": ["Install Krita (Flatpak, System)"], "started_at": model::now() - 4000, "finished_at": model::now() - 3900, "state": "finished", "outcomes": []},
            {"id": 2, "operations": [{"upgrade_all": {"backend": "apt"}}], "labels": ["Update all (APT)"], "started_at": model::now() - 60, "state": "running", "outcomes": []}
        ])).unwrap();
    });
    for (name, confirmation) in [
        (
            "confirm-update",
            json!({"action": "Update", "summary": "Update 7 selected packages\nIf one update fails, the others can still finish.", "items": [
                {"group": "npm", "icon_name": "npm", "title": "@anthropic-ai/claude-code", "from": "2.1.3", "to": "2.1.4"},
                {"group": "Flatpak", "icon_name": "flatpak", "title": "Krita", "from": "5.2.9", "to": "5.2.11"},
                {"group": "Flatpak", "icon_name": "flatpak", "title": "Telegram Desktop", "from": "5.6.3", "to": "5.6.4"},
                {"group": "APT", "icon_name": "apt", "title": "libssl3", "from": "3.0.13-1", "to": "3.0.15-1"},
                {"group": "APT", "icon_name": "apt", "title": "openssh-client", "from": "1:9.6p1-3", "to": "1:9.6p1-4"},
                {"group": "APT", "icon_name": "apt", "title": "curl", "from": "8.5.0-2", "to": "8.5.0-3"},
                {"group": "Firmware", "icon_name": "fwupd", "title": "UEFI dbx", "from": "371", "to": "417", "note": "Revokes old boot loaders"}
            ]}),
        ),
        (
            "confirm-update-apt",
            json!({"action": "Update", "summary": "Update 7 packages", "items": [
                {"group": "APT", "icon_name": "apt", "title": "ffmpeg", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"},
                {"group": "APT", "icon_name": "apt", "title": "libavcodec62", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"},
                {"group": "APT", "icon_name": "apt", "title": "libavcodec62 (i386)", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"},
                {"group": "APT", "icon_name": "apt", "title": "libavformat62", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"},
                {"group": "APT", "icon_name": "apt", "title": "libavfilter11", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"},
                {"group": "APT", "icon_name": "apt", "title": "libswscale9", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"},
                {"group": "APT", "icon_name": "apt", "title": "libswresample6", "from": "7:8.0.1-3ubuntu2+esm4", "to": "7:8.0.1-3ubuntu2+esm5"}
            ]}),
        ),
        (
            "confirm-update-short",
            json!({"action": "Update", "summary": "Update 2 selected packages", "items": [
                {"group": "npm", "icon_name": "npm", "title": "@anthropic-ai/claude-code", "from": "2.1.3", "to": "2.1.4"},
                {"group": "Flatpak", "icon_name": "flatpak", "title": "Telegram Desktop", "from": "5.6.3", "to": "5.6.4"}
            ]}),
        ),
        (
            "confirm-refresh",
            json!({"action": "Refresh", "summary": "Refresh 3 sources", "items": [
                {"icon_name": "apt", "title": "APT"}, {"icon_name": "flatpak", "title": "Flatpak"}, {"icon_name": "fwupd", "title": "Firmware"}
            ]}),
        ),
        (
            "confirm-trash-data",
            json!({"action": "Move to Trash", "summary": "Move to Trash\nFrees about 1.2 GB.\nMoved folders can be restored from the Trash.", "items": [
                {"group": "Flatpak", "icon_name": "flatpak", "title": "Firefox data", "size": "1.2 GB", "preview": "Moves this folder to the Trash, with the settings and files the app kept in it.\n~/.var/app/org.mozilla.firefox"}
            ]}),
        ),
        (
            "confirm-clean",
            json!({"action": "Clean 2 tasks", "summary": "Clean 2 tasks\nFrees about 4.2 GB.\nFinished tasks cannot be undone.", "items": [
                {"group": "APT", "icon_name": "apt", "title": "Package cache", "size": "3.1 GB", "preview": "Would remove 412 files in /var/cache/apt/archives"},
                {"group": "Docker", "icon_name": "docker", "title": "Unused images", "size": "1.1 GB", "preview": "Deleted Images:\nuntagged: nginx:1.25"}
            ]}),
        ),
    ] {
        gallery.render(name, [1180.0, 780.0], true, |app| {
            offline(app, Page::Installed);
            app.confirmation = Some(serde_json::from_value(confirmation).unwrap());
            app.confirm_open = true;
            // Long lists start closed, so open them.
            app.ui.confirm_details_flipped =
                name.starts_with("confirm-update") && !name.ends_with("short");
        });
    }
    // Only what needs the person now is a banner.
    gallery.render("notice-urgent", [1000.0, 420.0], true, |app| {
        offline(app, Page::Updates);
        app.c().set_notice(json!({"kind": "error", "title": "Firmware didn't update", "detail": "Your password wasn't accepted. Try again and enter it when asked.", "retry": true, "urgent": true}).to_string().into());
        app.react();
    });
    // Anything else: a calm toast, the reason on its row, a dot on Activity.
    let failed = || {
        let failure = json!({"kind": "error", "title": "Clean project worktrees failed", "detail": "project worktrees: Couldn't remove ~/.trees/lyrics-bar: a submodule has commits that aren't pushed", "output": "fatal: working trees containing submodules cannot be moved or removed", "retry": true});
        let rows = json!([{"target": {"source": "projects", "cleanup_key": "worktrees:/fake/project"}, "reason": "Couldn't remove ~/.trees/lyrics-bar: a submodule has commits that aren't pushed"}]);
        (failure, rows)
    };
    gallery.render("failure-toast", [1500.0, 860.0], true, |app| {
        clean_rows(app);
        offline(app, Page::Clean);
        let (failure, rows) = failed();
        app.c().set_failed_rows(rows.to_string().into());
        app.c().set_failure(failure.to_string().into());
        app.c().set_notice(failure.to_string().into());
        app.react();
        if let Some(toast) = &mut app.toast {
            toast.lasts = std::time::Duration::from_secs(60);
        }
    });
    gallery.render("failure-activity", [1180.0, 780.0], true, |app| {
        clean_rows(app);
        offline(app, Page::Clean);
        let (failure, rows) = failed();
        app.c().set_failed_rows(rows.to_string().into());
        app.c().set_failure(failure.to_string().into());
        app.react();
        app.drawer_open = true;
        app.ui.notice_output = true;
        app.activity = serde_json::from_value(json!([
            {"id": 1, "operations": [{"clean": {"backend": "projects", "key": "worktrees:/fake/project"}}], "labels": ["Clean project worktrees"], "started_at": model::now() - 120, "finished_at": model::now() - 100, "state": "finished", "outcomes": ["failed"]}
        ])).unwrap();
    });
    // Automatic cleaning during a build: what waits says why.
    gallery.render("build-wait-activity", [1180.0, 780.0], true, |app| {
        offline(app, Page::Installed);
        app.drawer_open = true;
        app.expanded.insert(1);
        app.activity = serde_json::from_value(json!([
            {"id": 1, "frontend": "auto", "operations": [
                {"clean": {"backend": "dev-caches", "key": "bun"}},
                {"clean": {"backend": "dev-caches", "key": "gradle"}},
                {"clean": {"backend": "podman", "key": "dangling-images"}}
            ], "labels": ["Clean Bun cache", "Clean Gradle caches", "Clean Dangling Podman images"],
            "started_at": model::now() - 300, "finished_at": model::now() - 290, "state": "finished",
            "outcomes": ["finished", "waiting", "finished"],
            "reasons": [null, "Waits for a build that uses it to finish, then cleans on its own.", null]}
        ])).unwrap();
    });
    gallery.render("build-wait-settings", [1180.0, 1100.0], true, |app| {
        offline(app, Page::Settings);
        app.ui.settings_tab = pkgdeck::ui::SettingsTab::Updates;
        app.settings.background_mode = true;
        app.settings.auto_update = true;
        app.c().set_background_state(
            json!({"last_check": model::now() - 600, "available": 3, "notify": false, "waiting": "build", "waiting_for": ["APT", "Cargo"]})
                .to_string()
                .into(),
        );
        app.react();
    });
    // A source that couldn't be checked: one button beside Activity.
    gallery.render("source-check", [1180.0, 500.0], true, |app| {
        offline(app, Page::Installed);
        app.rows.push(serde_json::from_value(json!({"kind": "failure", "name": "snap", "source": "snap", "failure_kind": "unavailable", "summary": "snapd isn't running."})).unwrap());
        app.invalidate();
    });
    // Source checks dialog with actionable guidance, command copy, and raw output.
    gallery.render("source-checks-remediation", [1180.0, 780.0], true, |app| {
        offline(app, Page::Updates);
        app.report.phase = "partial".into();
        app.report.failures = vec![
            model::Failure {
                source: "pnpm".into(),
                kind: "failed".into(),
                detail: Some("pnpm couldn't run: env: node: No such file or directory.".into()),
                hint: Some("Node.js isn't available on PkgDeck's PATH. Install Node.js or set a default version in fnm, nvm, Volta or mise, then retry.".into()),
                command: Some("pnpm setup".into()),
                output: Some("env: node: No such file or directory\nERR_PNPM_GLOBAL_BIN_DIR_NOT_IN_PATH".into()),
            },
        ];
        app.ui.checks_open = true;
        app.ui.checks_expanded.insert("pnpm".into());
        app.invalidate();
    });
    // Loading skeleton with top progress bar, and refreshing list with retained rows.
    gallery.render("loading-skeleton", [1180.0, 700.0], true, |app| {
        offline(app, Page::Updates);
        app.rows.clear();
        app.busy = true;
        app.invalidate();
    });
    gallery.render("refreshing-list", [1180.0, 700.0], true, |app| {
        offline(app, Page::Updates);
        app.refreshing = true;
        app.invalidate();
    });
    gallery.render("confirm", [1180.0, 780.0], false, |app| {
        offline(app, Page::Installed);
        app.confirmation = Some(serde_json::from_value(json!({"action": "Remove GIMP", "summary": "Remove GIMP\nFrom APT, System", "details": "The following packages will be REMOVED:\n  gimp gimp-data"})).unwrap());
        app.confirm_open = true;
        app.toast = Some(Toast {
            text: "Installed Krita".into(),
            tone: Tone::Success,
            action: None,
            shown: std::time::Instant::now(),
            lasts: std::time::Duration::from_secs(60),
            from_notice: false,
        });
    });
    gallery.render("toasts", [1180.0, 780.0], false, |app| {
        offline(app, Page::Installed);
        let toast = |text: &str, action| Toast {
            text: text.into(),
            tone: Tone::Success,
            action,
            shown: std::time::Instant::now(),
            lasts: std::time::Duration::from_secs(60),
            from_notice: false,
        };
        app.toast = Some(toast("Update all Flatpak packages finished", None));
        app.restart_toast = Some(toast(
            "Restart PkgDeck to use the new version.",
            Some(ToastAction::Restart),
        ));
    });
}
