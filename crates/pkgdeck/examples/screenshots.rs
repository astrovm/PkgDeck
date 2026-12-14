//! Renders the screenshots in `docs/screenshots` from sample data, without
//! a display: `cargo run -p pkgdeck --example screenshots`. `--themes` draws
//! each README style at the same size as the guide screenshots.

mod support;

use gpui::{div, prelude::*, px};
use pkgdeck::{
    app::Launch,
    model::{self, Page},
    platform::Platform,
    settings::{Appearance, Store, Style},
    theme::{self, Palette, Scheme},
    App,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use support::{Renderer, SCALE};

fn row(name: &str, display: &str, source: &str, extra: Value) -> model::Row {
    let mut value = json!({
        "kind": "package", "name": name, "display_name": display, "source": source,
        "architecture": "x86_64", "scope": "system", "scope_label": "System",
        "installed": null, "candidate": null, "update": "unknown", "summary": "",
    });
    for (key, field) in extra.as_object().unwrap() {
        value[key] = field.clone();
    }
    serde_json::from_value(value).unwrap()
}

fn app() -> App {
    let (store, mut settings) = Store::open(None, None);
    settings.appearance = Appearance::Dark;
    let mut app = App::with_controller(
        pkgdeck_app::controller::ffi::create_synthetic_controller(|_, _, _, _| {
            Ok(pkgdeck_core::engine::Engine::default())
        }),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    app.catalog = serde_json::from_value(json!([
        {"source": "apt", "available": true, "capabilities": ["search", "installed", "upgrade", "clean", "remove"]},
        {"source": "flatpak", "available": true, "capabilities": ["search", "installed", "upgrade", "remove"]},
        {"source": "npm", "available": true, "capabilities": ["search", "installed", "upgrade", "remove"]},
        {"source": "cargo", "available": true, "capabilities": ["search", "installed", "upgrade", "remove"]},
    ]))
    .unwrap();
    app.background =
        serde_json::from_value(json!({"last_check": model::now() - 600, "available": 4})).unwrap();
    app
}

fn search_rows() -> Vec<model::Row> {
    vec![
        row(
            "ripgrep",
            "",
            "apt",
            json!({"candidate": "14.1.1-1", "summary": "Recursively searches directories for a regex pattern"}),
        ),
        row(
            "ripgrep",
            "",
            "cargo",
            json!({"installed": "14.1.0", "candidate": "14.1.1", "update": "available", "summary": "ripgrep is a line-oriented search tool", "scope": {"user": {"uid": 1000}}, "scope_label": "User"}),
        ),
        row(
            "ripgrep-all",
            "",
            "cargo",
            json!({"candidate": "0.10.9", "summary": "rga: ripgrep, but also search in PDFs, E-Books, Office documents, zip, tar.gz, etc.", "scope": {"user": {"uid": 1000}}, "scope_label": "User"}),
        ),
        row(
            "io.github.ripgrep.Gui",
            "Ripgrep GUI",
            "flatpak",
            json!({"candidate": "1.4.0", "remote": "flathub", "summary": "Search your files fast"}),
        ),
        row(
            "fd-find",
            "",
            "apt",
            json!({"candidate": "10.2.0-1", "summary": "Simple, fast and user-friendly alternative to find"}),
        ),
        row(
            "ugrep",
            "",
            "apt",
            json!({"candidate": "7.2.2", "summary": "Faster grep with an interactive query UI"}),
        ),
    ]
}

fn firefox_rows() -> Vec<model::Row> {
    vec![
        row(
            "firefox",
            "Firefox",
            "apt",
            json!({"installed": "131.0.3", "update": "current", "summary": "Safe and easy web browser from Mozilla", "same_app_group": "firefox", "same_app_from": ["flatpak"]}),
        ),
        row(
            "org.mozilla.firefox",
            "Firefox",
            "flatpak",
            json!({"installed": "131.0.3", "update": "current", "remote": "flathub", "reference": "app/org.mozilla.firefox/x86_64/stable", "summary": "Fast, Private & Safe Web Browser", "same_app_group": "firefox", "same_app_from": ["apt"]}),
        ),
        row(
            "gimp",
            "GIMP",
            "apt",
            json!({"installed": "2.10.38", "update": "current", "summary": "GNU Image Manipulation Program"}),
        ),
        row(
            "htop",
            "",
            "apt",
            json!({"installed": "3.3.0", "update": "current", "summary": "Interactive processes viewer"}),
        ),
        row(
            "org.kde.krita",
            "Krita",
            "flatpak",
            json!({"installed": "5.2.6", "update": "current", "remote": "flathub", "summary": "Digital painting, creative freedom"}),
        ),
        row(
            "typescript",
            "",
            "npm",
            json!({"installed": "5.6.3", "update": "current", "summary": "TypeScript is a language for application scale JavaScript"}),
        ),
    ]
}

fn update_rows() -> Vec<model::Row> {
    vec![
        row(
            "openssl",
            "",
            "apt",
            json!({"installed": "3.3.1-2", "candidate": "3.3.2-1", "update": "available", "summary": "Secure Sockets Layer toolkit"}),
        ),
        row(
            "typescript",
            "",
            "npm",
            json!({"installed": "5.6.3", "candidate": "5.6.4", "update": "available", "summary": "TypeScript is a language for application scale JavaScript", "scope_label": "/usr/lib/node_modules"}),
        ),
        row(
            "prettier",
            "",
            "npm",
            json!({"installed": "3.3.2", "candidate": "3.3.3", "update": "available", "summary": "Prettier is an opinionated code formatter", "scope_label": "/usr/lib/node_modules"}),
        ),
        row(
            "eslint",
            "",
            "npm",
            json!({"installed": "9.11.0", "candidate": "9.12.0", "update": "available", "summary": "An AST-based pattern checker for JavaScript", "scope_label": "/usr/lib/node_modules"}),
        ),
    ]
}

/// The height of the window's title bar, in points.
const TITLE_BAR: f32 = 34.0;

/// Modern leaves the frame to the desktop. Use the app's own colours,
/// logo and icons to stand in for it on a headless display.
struct DesktopFrame {
    scheme: Scheme,
    palette: Palette,
}

impl Render for DesktopFrame {
    fn render(&mut self, _: &mut gpui::Window, _: &mut Context<Self>) -> impl IntoElement {
        let scheme = self.scheme;
        let palette = self.palette;
        let hue = theme::logo_tint(scheme.accent, scheme.custom_accent);
        let bar = div()
            .relative()
            .w_full()
            .h(px(TITLE_BAR))
            .bg(palette.surface)
            .border_b_1()
            .border_color(palette.line)
            .flex()
            .items_center()
            .justify_center()
            .font_family(theme::font_family(scheme))
            .text_size(px(13.5))
            .text_color(palette.ink)
            .child(theme::logo(hue, 18.).absolute().left(px(11.)))
            .child("PkgDeck")
            .child(
                div()
                    .absolute()
                    .right(px(12.))
                    .flex()
                    .gap(px(14.))
                    .children(
                        ["down", "up", "cancel"]
                            .map(|name| theme::icon(name, 16., palette.ink, scheme.style)),
                    ),
            );
        div()
            .relative()
            .size_full()
            .bg(palette.canvas)
            .child(bar)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(palette.strong_line),
            )
    }
}

impl Renderer {
    fn render(&mut self, name: &str, size: [f32; 2], prepare: impl FnOnce(&mut App)) {
        let image = self.screenshot(size, prepare);
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
        image
            .save(dir.join(format!("{name}.png")))
            .expect("save the documentation screenshot");
    }

    fn screenshot(
        &mut self,
        [width, height]: [f32; 2],
        prepare: impl FnOnce(&mut App),
    ) -> image::RgbaImage {
        let mut app = app();
        prepare(&mut app);
        app.invalidate();

        let full = [width, height + TITLE_BAR];
        if app.settings.style != Style::Modern {
            self.show_app(full, app);
            return self.capture();
        }

        // The window uses its viewport for layout. Give the app only the
        // content area, then fit the image inside the one-point outline.
        let scheme = Scheme::of(&app.settings);
        let palette = Palette::of(scheme, app.settings.appearance == Appearance::Dark);
        self.show_app([width, height], app);
        let body = self.capture();
        self.show(full, |_| DesktopFrame { scheme, palette });
        let mut frame = self.capture();
        let top = frame.height() - body.height();
        let inner = image::imageops::crop_imm(
            &body,
            SCALE,
            0,
            body.width() - 2 * SCALE,
            body.height() - SCALE,
        );
        image::imageops::replace(&mut frame, &*inner, i64::from(SCALE), i64::from(top));
        frame
    }
}

const DETAILS_SIZE: [f32; 2] = [1280.0, 700.0];

fn details(app: &mut App) {
    app.settings.automatic_style = false;
    app.page = Page::Installed;
    app.rows = firefox_rows();
    app.refresh_items();
    let raw = 1;
    app.selected = Some(app.rows[raw].identity());
    app.page_open = true;
    app.details = serde_json::from_value(json!({
        "package": {"kind": "package", "name": "org.mozilla.firefox", "display_name": "Firefox", "source": "flatpak", "architecture": "x86_64", "scope": "system", "remote": "flathub", "reference": "app/org.mozilla.firefox/x86_64/stable", "installed": "131.0.3", "summary": "Fast, Private & Safe Web Browser"},
        "description": "Firefox Browser, also known as Mozilla Firefox or simply Firefox, is a free and open-source web browser developed by the Mozilla Foundation. It blocks trackers, keeps your passwords and bookmarks in sync, and updates itself in the background.",
        "homepage": "https://www.mozilla.org/firefox/",
        "publisher": "Mozilla",
        "license": "MPL-2.0",
        "dependencies": ["org.freedesktop.Platform//24.08", "org.freedesktop.Platform.ffmpeg-full"],
    }))
    .expect("load the Firefox details fixture");
}

/// Keep the same packages and selection in every full-size preview.
/// The guide and the README share the Modern screenshot.
fn themes(renderer: &mut Renderer) {
    use pkgdeck::settings::{
        Accent::{Blue, Pink},
        Appearance::{Dark, Light},
    };
    for (name, style, appearance, accent) in [
        ("details", Style::Modern, Dark, Blue),
        ("details-windows-98", Style::Retro, Light, Blue),
        ("details-windows-xp", Style::Luna, Light, Blue),
        ("details-windows-7", Style::Glass, Dark, Pink),
        ("details-windows-11", Style::Fluent, Dark, Blue),
        ("details-mac-os-x-tiger", Style::Aqua, Dark, Blue),
        ("details-macos-27", Style::Liquid, Light, Blue),
        ("details-kde-plasma-6", Style::Breeze, Dark, Blue),
        ("details-gnome-51", Style::Adwaita, Light, Blue),
    ] {
        renderer.render(name, DETAILS_SIZE, |app| {
            app.settings.style = style;
            app.settings.appearance = appearance;
            app.settings.accent = accent;
            details(app);
        });
    }
}

fn main() {
    let mut renderer = Renderer::new();
    if std::env::args().any(|arg| arg == "--refresh") {
        for (name, size, state) in [
            ("updates-refresh-after", [1180.0, 720.0], "empty"),
            ("updates-refresh-running", [1180.0, 720.0], "running"),
            ("updates-refresh-narrow", [400.0, 640.0], "empty"),
            ("updates-refresh-failed", [1180.0, 720.0], "failed"),
        ] {
            renderer.render(name, size, |app| {
                app.page = Page::Updates;
                app.rows.clear();
                app.background.available = 0;
                app.report.checked_at = Some(model::now());
                if state == "running" {
                    app.rows = update_rows();
                    app.background.available = 4;
                    app.checking_updates = true;
                    app.busy = true;
                    app.writing = true;
                }
                if state == "failed" {
                    app.report.phase = "partial".into();
                    app.report.successful_sources = vec!["npm".into()];
                    app.report.failures = serde_json::from_value(json!([
                        {"source":"apt", "kind":"failed", "detail":"Could not reach the package server."}
                    ])).unwrap();
                }
            });
        }
        return;
    }

    if std::env::args().any(|arg| arg == "--themes") {
        return themes(&mut renderer);
    }
    renderer.render("search", [1180.0, 720.0], |app| {
        app.query = "ripgrep".into();
        app.result_query = "ripgrep".into();
        app.rows = search_rows();
    });
    renderer.render("details", DETAILS_SIZE, details);
    renderer.render("updates", [1180.0, 640.0], |app| {
        app.page = Page::Updates;
        app.rows = update_rows();
    });
    renderer.render("narrow", [520.0, 820.0], |app| {
        app.page = Page::Installed;
        app.rows = firefox_rows();
    });
    renderer.render("settings-clean", [1180.0, 850.0], |app| {
        app.page = Page::Settings;
        app.ui.settings_tab = pkgdeck::ui::SettingsTab::Clean;
        app.rows = vec![];
    });
    renderer.render("repositories", [1180.0, 760.0], |app| {
        app.page = Page::Settings;
        app.ui.settings_tab = pkgdeck::ui::SettingsTab::Sources;
        app.rows = vec![];
        app.ui.repos_open = true;
        app.repositories = serde_json::from_value(json!({
            "repositories": [
                {"backend": "flatpak", "name": "flathub", "title": "Flathub", "url": "https://dl.flathub.org/repo/", "scope": "system", "enabled": true, "priority": 1},
                {"backend": "flatpak", "name": "flathub-beta", "title": "Flathub beta", "url": "https://dl.flathub.org/beta-repo/", "scope": "user", "enabled": false, "priority": 0},
                {"backend": "apt", "name": "noble", "title": "Ubuntu noble main restricted", "url": "http://archive.ubuntu.com/ubuntu", "scope": "system", "enabled": true},
                {"backend": "apt", "name": "noble-security", "title": "Ubuntu noble-security main", "url": "http://security.ubuntu.com/ubuntu", "scope": "system", "enabled": true},
                {"backend": "fwupd", "name": "lvfs", "title": "Linux Vendor Firmware Service", "url": "https://cdn.fwupd.org/downloads/firmware.xml.zst", "scope": "system", "enabled": true},
            ],
            "errors": [],
            "features": {"flatpak_user": true, "flatpak_system": true, "apt_editor": true},
        }))
        .unwrap();
    });
}
