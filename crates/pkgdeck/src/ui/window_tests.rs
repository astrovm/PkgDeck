//! Native window behavior on GPUI's test display, with a synthetic controller.

use super::{
    options, remember_size, setup, wait, wallpaper_cache, window_size, Window, DEFAULT_SIZE,
};
use crate::{
    app::{test_app, App, Launch, Tray, TrayExit, WindowRequest},
    model::{Column, Page},
    opening,
    platform::Event,
    settings::{Accent, Appearance, Settings, Style, TextSize},
    ui::{dialogs::Dialog, widgets::Field, Drag, Splitter},
};
use gpui::{
    px, size, AppContext, Bounds, Entity, Focusable, QuitMode, TestAppContext, VisualTestContext,
    WindowBackgroundAppearance, WindowBounds, WindowDecorations,
};
use std::time::Duration;

#[test]
fn a_saved_size_needs_two_valid_sides_and_respects_each_minimum() {
    let mut settings = Settings::default();
    assert_eq!(window_size(&settings), [1040., 780.]);
    for (width, height, expected) in [
        (1500., 900., [1500., 900.]),
        (100., 900., [360., 900.]),
        (1500., 50., [1500., 400.]),
        (100., 50., [360., 400.]),
    ] {
        settings.window_width = width;
        settings.window_height = height;
        assert_eq!(window_size(&settings), expected);
    }
    for bad in [0., -1., f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        for (width, height) in [(bad, 900.), (1500., bad)] {
            settings.window_width = width;
            settings.window_height = height;
            assert_eq!(window_size(&settings), DEFAULT_SIZE);
        }
    }
}

#[test]
fn maximizing_and_fullscreen_preserve_the_restore_size() {
    let mut settings = Settings::default();
    let content = |w, h| size(px(w), px(h));
    // The native frame can be taller than this viewport on macOS.
    remember_size(&mut settings, content(800.6, 600.4), false, false);
    assert_eq!(window_size(&settings), [801., 600.]);
    let screen = content(1920., 1080.);
    remember_size(&mut settings, screen, true, false);
    assert!(settings.window_maximized);
    assert_eq!(window_size(&settings), [801., 600.]);
    for (viewport, fullscreen) in [
        (screen, true),
        (content(359., 700.), false),
        (content(900., 399.), false),
    ] {
        remember_size(&mut settings, viewport, false, fullscreen);
        assert!(settings.window_maximized);
        assert_eq!(window_size(&settings), [801., 600.]);
    }
    remember_size(&mut settings, content(360., 400.), false, false);
    remember_size(&mut settings, screen, true, true);
    assert!(!settings.window_maximized);
    assert_eq!(window_size(&settings), [360., 400.]);
}

#[test]
fn wallpaper_uses_an_absolute_cache_directory_only_when_allowed() {
    let cache = |root, home: Option<&str>, xdg: Option<&str>, disabled: Option<&str>| {
        wallpaper_cache(root, |key| {
            match key {
                "HOME" => home,
                "XDG_CACHE_HOME" => xdg,
                "PKGDECK_NO_CACHE" => disabled,
                _ => None,
            }
            .map(Into::into)
        })
    };
    let home = Some("/home/me");
    let xdg = Some("/cache");
    assert_eq!(cache(false, home, xdg, None), Some("/cache/pkgdeck".into()));
    for fallback in [None, Some("relative")] {
        assert_eq!(
            cache(false, home, fallback, None),
            Some("/home/me/.cache/pkgdeck".into())
        );
        assert_eq!(cache(false, fallback, None, None), None);
    }
    assert_eq!(cache(true, home, xdg, None), None);
    assert_eq!(cache(false, home, xdg, Some("")), None);
    assert_eq!(cache(false, home, xdg, Some("1")), None);
}

// Platform::start installs a process-wide event sender. Attaching a window
// also enables wallpaper access and starts the blur probe. Keep these out of
// parallel tests and disable desktop probing in the child only.
fn run_isolated(cx: &TestAppContext) -> Option<String> {
    let (test, output) = run_child(cx)?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(&test),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(stdout.into_owned())
}

fn run_child(cx: &TestAppContext) -> Option<(String, std::process::Output)> {
    const CHILD: &str = "PKGDECK_WINDOW_TEST";
    let name = cx.test_function_name().expect("GPUI test name");
    if std::env::var(CHILD).as_deref() == Ok(name) {
        return None;
    }
    let test = format!("ui::window::tests::{name}");
    let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", &test, "--nocapture", "--format=pretty"])
        .env(CHILD, name)
        .env("PKGDECK_NO_BLUR", "1")
        .env("PKGDECK_NO_CACHE", "1")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .expect("run the isolated window test");
    Some((test, output))
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn showing_a_hidden_window_without_a_display_exits_with_a_diagnostic(cx: &mut TestAppContext) {
    if let Some((_, result)) = run_child(cx) {
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert_eq!(result.status.code(), Some(1), "{diagnostic}");
        assert!(diagnostic.contains("pkgdeck: cannot"), "{diagnostic}");
        assert!(!String::from_utf8_lossy(&result.stdout).contains("PKGDECK_GUI_READY"));
        return;
    }
    let mut app = test_app(Launch {
        background: true,
        ..Default::default()
    });
    app.c().set_window_open(false);
    crate::platform::send(Event::Open);
    super::run(app, None, true, || panic!("unexpected relaunch"));
    panic!("the display connection should fail");
}

#[gpui::test]
fn native_options_keep_the_restore_bounds_and_the_platform_icon(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    let mut app = test_app(Launch::default());
    app.settings.accent = Accent::Custom;
    app.settings.custom_accent = "#e02460".into();
    let initial = cx.read(|cx| options(&app, cx));
    assert_eq!(initial.app_id.as_deref(), Some("io.github.astrovm.PkgDeck"));
    assert_eq!(
        initial.window_bounds,
        Some(cx.read(|cx| WindowBounds::centered(None, size(px(1040.), px(780.)), cx)))
    );
    assert_eq!(initial.window_min_size, Some(size(px(360.), px(400.))));
    assert_eq!(initial.window_decorations, Some(WindowDecorations::Server));
    let titlebar = initial.titlebar.expect("system title bar");
    assert_eq!(titlebar.title.as_deref(), Some("PkgDeck"));
    assert!(!titlebar.appears_transparent);
    if cfg!(target_os = "macos") {
        assert!(initial.icon.is_none(), "keep the bundled Dock icon");
    } else {
        let icon = initial.icon.expect("window icon");
        assert_eq!(icon.dimensions(), (64, 64));
        assert_eq!(icon.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(icon.get_pixel(20, 39).0, [0xe0, 0x24, 0x60, 255]);
        assert_eq!(icon.get_pixel(31, 4).0[3], 191);
    }

    app.settings.window_width = 1500.;
    app.settings.window_height = 900.;
    app.settings.window_maximized = true;
    app.settings.style = Style::Glass;
    cx.read(|cx| {
        let saved = options(&app, cx);
        assert_eq!(
            saved.window_bounds,
            Some(WindowBounds::Maximized(Bounds::centered(
                None,
                size(px(1500.), px(900.)),
                cx
            )))
        );
        assert_eq!(saved.window_decorations, Some(WindowDecorations::Client));
        assert!(saved.titlebar.expect("custom frame").appears_transparent);
        assert_eq!(
            saved.window_background,
            WindowBackgroundAppearance::Transparent
        );
        app.settings.window_maximized = false;
        app.settings.window_width = 4000.;
        app.settings.window_height = 3000.;
        assert_eq!(
            options(&app, cx).window_bounds,
            Some(WindowBounds::Windowed(Bounds::maximized(None, cx)))
        );
        crate::ui::set_desktop(crate::ui::Desktop::Mac);
        app.settings.style = Style::Liquid;
        let liquid = options(&app, cx);
        assert_eq!(liquid.window_decorations, Some(WindowDecorations::Server));
        assert!(
            liquid
                .titlebar
                .expect("unified title bar")
                .appears_transparent
        );
    });
}

async fn open(view: &Entity<Window>, cx: &TestAppContext) -> VisualTestContext {
    let options = cx.read(|cx| options(&view.read(cx).app, cx));
    let root = view.clone();
    let handle = cx
        .to_async()
        .open_window(options, move |window, cx| {
            root.update(cx, |view, cx| view.attach(None, window, cx));
            root
        })
        .await
        .expect("open a GPUI test window");
    VisualTestContext::from_window(handle.into(), cx)
}

#[gpui::test]
async fn a_unified_mac_title_bar_leaves_the_caption_buttons_to_appkit(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    crate::ui::set_desktop(crate::ui::Desktop::Mac);
    cx.update(|cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        setup(cx);
    });
    let mut app = test_app(Launch::default());
    app.settings.style = Style::Liquid;
    app.settings.reduce_motion = true;
    let view = cx.new(|cx| Window::new(app, cx));
    let mut window = open(&view, cx).await;
    window.simulate_accessibility_activation();
    for style in [Style::Liquid, Style::Aqua, Style::Liquid] {
        view.update(cx, |view, cx| {
            view.app.settings.style = style;
            cx.notify();
        });
        window.run_until_parked();
        let tree = window.update(|w, _| w.debug_a11y_tree_json().expect("window controls"));
        for label in ["Close window", "Minimize window", "Maximize window"] {
            assert_eq!(
                tree.contains(label),
                style == Style::Aqua,
                "{style:?} {label}"
            );
        }
    }
    view.update_in(&mut window, |view, window, _| view.detach(window));
}

#[gpui::test]
fn detaching_releases_local_and_downloaded_pictures_and_reopening_paints_both(
    cx: &mut TestAppContext,
) {
    use gpui::{prelude::*, ImageSource};
    use sha2::{Digest, Sha256};
    use std::{fs, time::Instant};

    if run_isolated(cx).is_some() {
        return;
    }
    const LOCAL: &str = concat!("file://", env!("CARGO_MANIFEST_DIR"), "/assets/logo-64.png");
    const URL: &str = "https://example.invalid/logo.png";
    struct Pictures(Entity<Window>);
    impl Render for Pictures {
        fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
            let view = self.0.read(cx);
            gpui::div()
                .flex()
                .children([LOCAL, URL].map(|uri| view.picture(uri, "dnf", uri).size(px(64.))))
        }
    }

    let _session = crate::ui::scene::TestSession::new(cx);
    cx.update(|cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        setup(cx);
    });
    let view = cx.new(|cx| Window::new(test_app(Launch::default()), cx));
    let dir = std::env::temp_dir().join(format!("pkgdeck-pictures-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("media cache");
    let file = dir.join(hex::encode(Sha256::digest(URL.as_bytes())));
    fs::write(&file, include_bytes!("../../assets/logo-64.png")).expect("seed cached download");
    let local = ImageSource::from(crate::backdrop::file_path(LOCAL));
    let mut retained = Vec::new();
    for _ in 0..2 {
        let (_, window) = cx.add_window_view(|window, cx| {
            view.update(cx, |view, cx| view.attach(Some(dir.clone()), window, cx));
            Pictures(view.clone())
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        let remote = loop {
            let image = view.read_with(window, |view, _| {
                view.media.as_ref().expect("loader").load(URL).expect("PNG")
            });
            if let Some(image) = image {
                break ImageSource::from(image);
            }
            assert!(
                Instant::now() < deadline,
                "media worker did not read the logo"
            );
            std::thread::sleep(Duration::from_millis(1));
        };
        // Give GPUI a frame to request decoding and another to paint the result.
        for _ in 0..2 {
            window.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
            });
            window.run_until_parked();
        }
        let cached = |cx: &gpui::App| [local.is_asset_cached(cx), remote.is_asset_cached(cx)];
        let cache = window.update(|window, cx| {
            assert_eq!(window.rendered_scene().polychrome_sprites.len(), 2);
            // GPUI caches paths privately and claims downloaded bytes in the app.
            assert_eq!(cached(cx), [false, true]);
            let local = view.read(cx).local_pictures.as_ref().expect("window cache");
            assert_eq!(local.read(cx).len(), 1);
            local.downgrade()
        });
        view.update_in(window, |view, window, _| view.detach(window));
        assert!(cx.windows().is_empty());
        assert!(cache.upgrade().is_none(), "the window cache survived close");
        retained.push(cx.read(cached));
    }
    fs::remove_file(file).expect("remove logo");
    fs::remove_dir(dir).expect("remove media cache");
    assert_eq!(retained, [[false, false]; 2], "local and downloaded assets");
}

#[gpui::test]
async fn glass_uses_the_loaded_pixels_once_and_drops_them_with_the_dialog(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    use crate::backdrop;
    use futures_lite::future::poll_once;

    // The test supplies the pixels. Never start the desktop wallpaper reader.
    crate::platform::WALLPAPER_LOAD.call_once(|| {});
    backdrop::set_can_blur(true);
    cx.update(|cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        setup(cx);
    });
    let mut app = test_app(Launch::default());
    app.settings.style = Style::Glass;
    app.settings.accent = Accent::Green;
    let green = crate::ui::theme::logo_tint(Accent::Green, None);
    app.settings.appearance = Appearance::Light;
    app.settings.reduce_motion = true;
    let view = cx.new(|cx| Window::new(app, cx));
    let mut window = open(&view, cx).await;
    view.read_with(cx, |view, _| {
        assert!(matches!(view.appearance, Some((Style::Glass, true, ..))));
        assert_ne!(view.app.platform.icon(), green);
        assert!(!view.skin.palette.dark);
        assert!(view.wallpaper.is_none());
    });

    backdrop::set_can_blur(false);
    window.update(|window, cx| window.simulate_next_frame(cx));
    view.read_with(cx, |view, _| {
        assert!(matches!(view.appearance, Some((Style::Glass, false, ..))));
        assert_eq!(view.app.platform.icon(), green);
        assert!(view.wallpaper.is_none());
        assert_eq!(view.modal, Some(Dialog::Setup));
        assert!(view.previous_focus.is_some() && view.last_focus.is_some());
        assert!(view.focus_watch.is_some());
    });
    let context = cx.to_async();
    let wake = || poll_once(wait(&context, Duration::from_secs(1)));
    assert_eq!(wake().await, Some(()), "first frame");
    assert_eq!(wake().await, None);
    backdrop::wallpaper_loaded(backdrop::Wallpaper {
        size: [2, 2],
        pixels: vec![
            [1, 2, 3, 255],
            [4, 5, 6, 255],
            [7, 8, 9, 255],
            [10, 11, 12, 255],
        ],
    });
    assert_eq!(wake().await, Some(()), "wallpaper ready");
    window.update(|window, _| window.refresh());
    let image = view.read_with(cx, |view, _| {
        let frame = view.wallpaper.as_ref().expect("fallback wallpaper");
        assert_eq!(
            frame.as_bytes(0).expect("BGRA frame"),
            &[3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 12, 11, 10, 255]
        );
        frame.clone()
    });
    window.simulate_resize(size(px(842.), px(610.)));
    view.read_with(cx, |view, _| {
        assert_eq!(view.wallpaper.as_ref(), Some(&image));
    });
    assert!(!window.simulate_close());
    assert_eq!(wake().await, Some(()), "close veto");
    view.update_in(&mut window, |view, window, _| {
        assert_eq!(view.app.window_request, WindowRequest::Hide);
        // A close can arrive before the last resize has been rendered.
        view.app.settings.window_width = 700.;
        view.app.sort = Some((Column::Summary, false));
        view.detach(window);
    });
    assert!(cx.windows().is_empty());
    view.read_with(cx, |view, _| {
        assert!(view.wallpaper.is_none() && view.modal.is_none());
        assert!(view.previous_focus.is_none() && view.last_focus.is_none());
        assert!(view.focus_watch.is_none());
        assert_eq!(window_size(&view.app.settings), [842., 610.]);
        assert_eq!(view.app.settings.sort_column, "summary");
        assert!(!view.app.settings.sort_ascending);
    });
}

#[gpui::test]
async fn closing_to_the_tray_releases_the_window_and_reopens_the_same_search(
    cx: &mut TestAppContext,
) {
    if run_isolated(cx).is_some() {
        return;
    }
    cx.update(|cx| {
        cx.set_quit_mode(QuitMode::Explicit);
        setup(cx);
    });
    use futures_lite::future::poll_once;
    use std::sync::{mpsc, OnceLock};

    // The synthetic source check uses a real worker thread. Wait for its
    // callback before polling, without advancing GPUI's virtual clock.
    static READY: OnceLock<mpsc::Sender<()>> = OnceLock::new();
    let (sent, received) = mpsc::channel();
    READY.set(sent).expect("isolated worker");
    pkgdeck_app::wake::set_waker(|| {
        super::wake();
        let _ = READY.get().expect("worker callback").send(());
    });
    let context = cx.to_async();
    // A real worker cannot wake GPUI's single-threaded test scheduler.
    // Check the queued signal on the test thread after the worker sends it.
    assert!(super::WAKE.1.is_empty());
    let mut app = test_app(Launch {
        background: true,
        ..Launch::default()
    });
    app.settings.reduce_motion = true;
    app.settings.text_size = TextSize::Larger;
    app.settings.appearance = Appearance::Dark;
    app.c().set_window_open(false);
    received
        .recv_timeout(Duration::from_secs(10))
        .expect("source check");
    assert_eq!(
        poll_once(wait(&context, Duration::from_secs(1))).await,
        Some(())
    );
    assert!(*app.ctl.needs_poll());
    assert_eq!(tray_step(&mut app), Ok(Duration::from_millis(500)));
    assert!(app.idle(), "the hidden controller completed discovery");
    let view = cx.new(|cx| Window::new(app, cx));
    view.update(cx, |view, _| {
        assert!(!view.app.window_visible);
        assert!(view.media.is_none() && view.inputs.is_empty());
        assert!(!view.app.settings.setup_asked);
        crate::platform::send(Event::Toggle);
        assert_eq!(tray_step(&mut view.app), Err(TrayExit::Show));
        assert_eq!(view.app.window_request, WindowRequest::None);
    });
    assert!(cx.windows().is_empty());
    let mut first = open(&view, cx).await;
    assert_eq!(first.window_title().as_deref(), Some("PkgDeck"));
    view.update_in(&mut first, |view, window, cx| {
        assert!(view.app.window_visible && view.app.ui.started);
        assert!(
            *view.app.ctl.needs_poll(),
            "opening queues section preloads"
        );
        assert!(view.media.is_some() && view.skin.palette.dark);
        assert!(!view.app.settings.setup_asked);
        assert!(view.inputs[&Field::Search]
            .focus_handle(cx)
            .is_focused(window));
    });
    first.update(|window, cx| window.simulate_next_frame(cx));
    view.read_with(cx, |view, _| {
        assert!(view.app.settings.setup_asked);
        assert_eq!(view.modal, Some(Dialog::Setup));
    });
    first.simulate_keystrokes("escape");
    first.simulate_keystrokes("g i t");
    first.simulate_resize(size(px(900.), px(650.)));
    view.update_in(&mut first, |view, window, _| {
        assert_eq!(view.app.query, "git");
        assert!(view.app.search_due.is_some());
        assert_eq!(window.rem_size(), px(20.));
        assert_eq!((view.width, view.height), (720., 520.));
        assert_eq!(window_size(&view.app.settings), [900., 650.]);
        window.toggle_fullscreen();
    });
    // Like X11, the test platform reports regular window bounds even when
    // fullscreen. Neither the resize nor closing there may change the size
    // used to restore the next window.
    first.simulate_resize(size(px(1280.), px(800.)));
    view.update_in(&mut first, |view, window, _| {
        assert!(window.is_fullscreen());
        assert_eq!(window.viewport_size(), size(px(1280.), px(800.)));
        assert_eq!(window_size(&view.app.settings), [900., 650.]);
        view.app.handle(Event::Toggle);
        assert_eq!(
            std::mem::take(&mut view.app.window_request),
            WindowRequest::Hide
        );
    });
    // The native callback vetoes immediate destruction. The controller
    // chooses Hide and the event loop detaches only after reading it.
    assert!(!first.simulate_close());
    let old_input = view.update_in(&mut first, |view, window, _| {
        assert_eq!(
            std::mem::take(&mut view.app.window_request),
            WindowRequest::Hide
        );
        assert!(view.app.window_visible && view.app.stays_in_tray());
        let id = view.inputs[&Field::Search].entity_id();
        view.drag = Some(Drag::Resize(Splitter::Sidebar));
        view.app.dragging = true;
        view.detach(window);
        id
    });
    assert!(cx.windows().is_empty());
    view.update(cx, |view, _| {
        assert!(!view.app.window_visible && !view.app.dragging);
        assert!(!*view.app.ctl.needs_poll(), "closing drops queued preloads");
        assert!(view.drag.is_none() && view.appearance.is_none());
        assert!(view.inputs.is_empty() && view.media.is_none());
        assert_eq!(window_size(&view.app.settings), [900., 650.]);
        crate::platform::send(Event::Open);
        assert_eq!(tray_step(&mut view.app), Err(TrayExit::Show));
    });
    let mut second = open(&view, cx).await;
    second.update(|window, cx| window.simulate_next_frame(cx));
    view.update_in(&mut second, |view, window, cx| {
        assert_eq!(window.viewport_size(), size(px(900.), px(650.)));
        assert!(view.app.window_visible && view.media.is_some());
        assert!(view.modal.is_none(), "setup was already offered");
        let input = &view.inputs[&Field::Search];
        assert_ne!(input.entity_id(), old_input);
        assert_eq!(input.read(cx).text(), "git");
        assert!(input.focus_handle(cx).is_focused(window));
        view.app.settings.background_mode = false;
        view.app.c().set_busy(true);
        view.app.react();
    });
    // The custom title bar uses the same close policy. Without background
    // mode it must wait for the running job before quitting.
    second.update(crate::ui::request_close);
    view.update(cx, |view, _| {
        assert_eq!(view.app.window_request, WindowRequest::None);
        assert!(view.app.window_visible);
        view.app.c().set_busy(false);
        view.app.tick(std::time::Instant::now());
        assert_eq!(view.app.window_request, WindowRequest::Quit);
        assert!(!view.app.stays_in_tray());
    });
}

fn tray_step(app: &mut App) -> Result<Duration, TrayExit> {
    app.tray_step(&mut Tray::new(false), |_| panic!("unexpected restart"))
}

#[cfg(target_os = "linux")]
#[gpui::test]
fn a_hidden_launch_can_quit_from_the_tray_before_connecting_to_a_display(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    use std::{cell::Cell, rc::Rc};

    let mut app = test_app(Launch {
        background: true,
        ..Launch::default()
    });
    app.c().set_window_open(false);
    assert!(*app.ctl.needs_poll());
    let finished = Rc::new(Cell::new(false));
    let observed = finished.clone();
    // Post Quit during the poll, after tick drained the previous events.
    // The blocking tray loop has to pick it up through Platform::wait.
    app.c()
        .on_needs_poll_changed(move |controller| {
            if !*controller.needs_poll() {
                observed.set(true);
                crate::platform::send(Event::Quit);
            }
        })
        .release();
    super::run(app, None, true, || panic!("no relaunch at login"));
    assert!(finished.get());
}

#[gpui::test]
fn a_second_launch_shows_the_window_but_only_a_file_starts_opening(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf, sync::mpsc};

    struct SocketDir(PathBuf);
    impl Drop for SocketDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir(&self.0);
        }
    }
    let dir = std::env::temp_dir().join(format!("pkw-{}", std::process::id()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .expect("private socket directory");
    let dir = SocketDir(dir);
    let path = dir.0.join("open");
    let mut app = test_app(Launch::default());
    app.c().set_window_open(false);
    let (sent, received) = mpsc::channel();
    app.listener = opening::claim(&path, "", false, move || {
        super::wake();
        let _ = sent.send(());
    })
    .expect("listen for a second launch");
    assert!(app.listener.is_some());
    let forward = |input: &str| {
        assert!(opening::forward(&path, input));
        // The callback runs after the input is in the controller's queue.
        received
            .recv_timeout(Duration::from_secs(10))
            .expect("listener wake");
        assert_eq!(super::WAKE.1.try_recv(), Ok(()));
    };
    forward("");
    assert_eq!(tray_step(&mut app), Err(TrayExit::Show));
    assert!(!app.opening);
    assert_ne!(app.ctl.status().to_string(), "Choose an installation file.");
    assert!(!app.take_inputs());
    forward(&dir.0.join("missing.deb").to_string_lossy());
    assert_eq!(tray_step(&mut app), Err(TrayExit::Show));
    assert!(app.opening);
    assert!(!app.take_inputs());
    forward("");
    crate::platform::send(Event::Quit);
    wait_for_tray_quit(&mut app);
    assert!(app.force_quit && !app.take_inputs());
    assert_eq!(app.window_request, WindowRequest::None);
}

#[gpui::test]
async fn edits_repaint_the_search_and_share_one_controller_wakeup(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    use futures_lite::future::poll_once;

    let _session = crate::ui::scene::TestSession::new(cx);
    cx.update(setup);
    let (view, window) = cx.add_window_view(|_, cx| {
        let mut app = test_app(Launch::default());
        app.settings.reduce_motion = true;
        Window::new(app, cx)
    });
    let app = window.to_async();
    let pending = || poll_once(wait(&app, Duration::from_secs(60)));
    assert_eq!(pending().await, None);
    window.simulate_keystrokes("a b d backspace c");
    assert_eq!(pending().await, Some(()));
    assert_eq!(pending().await, None, "one wake covers all edits");
    let due = view.read_with(window, |view, _| {
        assert_eq!(view.app.query, "abc");
        view.app.search_due.expect("debounce deadline")
    });
    let delay = view.update(window, |view, _| {
        let wait = view.app.tick(due - Duration::from_millis(20));
        assert!(view.app.result_query.is_empty());
        assert_eq!(view.app.search_due, Some(due));
        wait
    });
    assert_eq!(delay, Duration::from_millis(20));
    let mut timer = std::pin::pin!(wait(&app, delay));
    assert_eq!(poll_once(timer.as_mut()).await, None);
    window.run_until_parked();
    window
        .cx
        .executor()
        .advance_clock(Duration::from_millis(19));
    window.run_until_parked();
    assert_eq!(poll_once(timer.as_mut()).await, None);
    window.cx.executor().advance_clock(Duration::from_millis(1));
    window.run_until_parked();
    assert_eq!(poll_once(timer.as_mut()).await, Some(()));
    view.update(window, |view, _| {
        view.app.tick(due);
        assert_eq!(view.app.result_query, "abc");
        assert_eq!(view.app.search_due, None);
    });
    window.simulate_keystrokes("escape");
    assert_eq!(pending().await, Some(()));
    view.read_with(window, |view, cx| {
        assert!(view.app.query.is_empty() && view.app.search_due.is_none());
        assert_eq!(view.inputs[&Field::Search].read(cx).text(), "");
    });
}

#[gpui::test]
async fn a_background_notification_shows_updates_and_quit_leaves_the_tray(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    use futures_lite::future::poll_once;

    let mut app = test_app(Launch {
        background: true,
        ..Launch::default()
    });
    app.platform = crate::platform::Platform::start(super::wake);
    app.platform.record_notifications();
    app.c().set_window_open(false);
    let delay = tray_step(&mut app).expect("keep waiting in the tray");
    assert_eq!(delay, Duration::from_millis(500));
    assert!(!app.window_visible && !app.ui.started);
    let context = cx.to_async();
    let mut sleeping = std::pin::pin!(wait(&context, delay));
    assert_eq!(poll_once(sleeping.as_mut()).await, None);
    crate::platform::send(Event::NotificationClicked);
    assert_eq!(poll_once(sleeping.as_mut()).await, Some(()));
    assert_eq!(tray_step(&mut app), Err(TrayExit::Show));
    assert_eq!(app.page, Page::Updates);
    assert_eq!(app.window_request, WindowRequest::None);
    assert!(tray_step(&mut app).is_ok(), "show is consumed once");
    crate::platform::send(Event::Quit);
    crate::platform::send(Event::Open);
    assert_eq!(poll_once(wait(&context, delay)).await, Some(()));
    wait_for_tray_quit(&mut app);
    assert!(app.force_quit && !app.stays_in_tray());
    assert!(cx.windows().is_empty());
}

#[gpui::test]
fn a_smoke_launch_reports_ready_and_quits_only_on_frame_three(cx: &mut TestAppContext) {
    if let Some(output) = run_isolated(cx) {
        assert_eq!(output.matches("PKGDECK_GUI_READY").count(), 1);
        assert!(!output.contains("PKGDECK_TRAY_MENU"));
        return;
    }
    let _session = crate::ui::scene::TestSession::new(cx);
    cx.update(setup);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut app = test_app(Launch {
            smoke_test: true,
            ..Launch::default()
        });
        app.settings.reduce_motion = true;
        let mut view = Window::new(app, cx);
        // GPUI draws during window construction. Count only controlled frames.
        assert_eq!(view.smoke_frames.take(), Some(0));
        view
    });
    view.update_in(cx, |view, window, _| {
        view.smoke_frames = Some(0);
        window.refresh();
    });
    for count in [1, 2] {
        assert!(super::WAKE.1.is_empty());
        view.read_with(cx, |view, _| {
            assert_eq!(view.smoke_frames, Some(count));
            assert!(!view.app.force_quit);
            assert_eq!(view.app.window_request, WindowRequest::None);
        });
        cx.update(|window, cx| window.simulate_next_frame(cx));
    }
    assert_eq!(super::WAKE.1.try_recv(), Ok(()));
    view.read_with(cx, |view, _| {
        assert!(view.smoke_frames.is_none());
        assert!(view.app.force_quit);
        assert_eq!(view.app.window_request, WindowRequest::Quit);
    });
    cx.update(|window, _| window.refresh());
    assert!(super::WAKE.1.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn an_inherited_socket_selects_wayland_immediately_even_without_a_display_name() {
    use gpui::{GraphicalEnvironment, WindowingRequest::*};
    for (name, expected) in [
        (None, "wayland-0"),
        (Some(""), "wayland-0"),
        (Some("custom"), "custom"),
    ] {
        let env = GraphicalEnvironment {
            wayland_display: name.map(Into::into),
            x11_display: Some(":1".into()),
            ..Default::default()
        };
        let (Windowed(env), None) = super::linux_windowing(env, true, Some("first".into())) else {
            panic!("a headless start would discard the socket")
        };
        assert_eq!(
            env.wayland_display.as_deref(),
            Some(std::ffi::OsStr::new(expected))
        );
        assert_eq!(env.x11_display.as_deref(), Some(std::ffi::OsStr::new(":1")));
        assert!(
            env.activation_token.is_none(),
            "GPUI consumes the initial token"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn named_displays_connect_fallibly_and_keep_the_launchers_activation_token() {
    use gpui::{GraphicalEnvironment, WindowingRequest::*};
    for (token, expected) in [
        (None, None),
        (Some(""), None),
        (Some("launch"), Some("launch")),
    ] {
        let env = GraphicalEnvironment {
            wayland_display: Some("real-display".into()),
            ..Default::default()
        };
        let (Headless, Some(Windowed(env))) =
            super::linux_windowing(env, false, token.map(Into::into))
        else {
            panic!("connect after GPUI starts")
        };
        assert_eq!(
            env.wayland_display.as_deref(),
            Some(std::ffi::OsStr::new("real-display"))
        );
        assert_eq!(env.activation_token.as_deref(), expected);
    }
}

fn start_controller(cx: &mut TestAppContext, hidden: bool) -> (Entity<Window>, gpui::Task<()>) {
    cx.update(|cx| cx.set_quit_mode(QuitMode::Explicit));
    let mut app = test_app(Launch {
        background: hidden,
        ..Launch::default()
    });
    app.settings.background_mode = true;
    app.settings.reduce_motion = true;
    app.settings.setup_asked = true;
    app.platform.record_notifications();
    app.c().set_window_open(!hidden);
    let view = cx.new(|cx| Window::new(app, cx));
    let root = view.clone();
    let task = cx.spawn(move |mut cx| async move {
        // A wait that returns immediately while idle would spin inside
        // run_windows and prevent even the test executor from advancing.
        let idle = wait(&cx, Duration::from_secs(1));
        assert_eq!(futures_lite::future::poll_once(idle).await, None);
        super::run_windows(&mut cx, root, None, hidden, || panic!("unexpected restart"))
            .await
            .expect("run GPUI controller");
    });
    cx.run_until_parked();
    (view, task)
}

fn deliver(cx: &mut TestAppContext, event: Event) {
    crate::platform::send(event);
    super::wake();
    cx.run_until_parked();
}

#[gpui::test]
async fn controller_reopens_the_same_search_and_quits_from_the_tray(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    let (view, task) = start_controller(cx, true);
    assert!(cx.windows().is_empty());
    deliver(cx, Event::Open);
    assert_eq!(cx.windows().len(), 1);
    let first = cx.windows()[0];
    let mut window = VisualTestContext::from_window(first, cx);
    window.simulate_keystrokes("g i t");
    view.read_with(cx, |view, _| assert_eq!(view.app.query, "git"));
    deliver(cx, Event::Open);
    assert_eq!(cx.windows(), [first], "Open must reuse the current window");
    assert!(!window.simulate_close());
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    view.read_with(cx, |view, _| {
        assert!(!view.app.window_visible);
        assert!(view.media.is_none() && view.inputs.is_empty());
    });
    deliver(cx, Event::Toggle);
    assert_eq!(cx.windows().len(), 1);
    assert_ne!(cx.windows()[0], first);
    view.read_with(cx, |view, cx| {
        assert!(view.app.window_visible);
        assert_eq!(view.app.query, "git");
        assert_eq!(view.inputs[&Field::Search].read(cx).text(), "git");
    });
    deliver(cx, Event::Toggle);
    assert!(cx.windows().is_empty());
    deliver(cx, Event::Quit);
    task.await;
    view.read_with(cx, |view, _| assert!(view.app.force_quit));
    assert!(cx.windows().is_empty());
}

#[gpui::test]
async fn hiding_after_background_mode_is_disabled_releases_the_controller(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    let (view, mut task) = start_controller(cx, false);
    view.update(cx, |view, _| view.app.settings.background_mode = false);
    deliver(cx, Event::Toggle);
    assert!(cx.windows().is_empty());
    assert_eq!(futures_lite::future::poll_once(&mut task).await, Some(()));
    view.read_with(cx, |view, _| {
        assert!(!view.app.window_visible);
        assert!(view.inputs.is_empty());
    });
}

#[gpui::test]
async fn quitting_with_a_visible_window_detaches_the_controller(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    let (view, task) = start_controller(cx, false);
    assert_eq!(cx.windows().len(), 1);
    view.read_with(cx, |view, _| {
        assert!(view.app.window_visible && !view.inputs.is_empty());
    });
    deliver(cx, Event::Quit);
    task.await;
    assert!(cx.windows().is_empty());
    view.read_with(cx, |view, _| {
        assert!(view.app.force_quit && !view.app.window_visible);
        assert!(view.media.is_none() && view.inputs.is_empty());
    });
}

fn wait_for_tray_quit(app: &mut App) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    let mut tray = Tray::new(false);
    loop {
        match app.tray_step(&mut tray, |_| panic!("unexpected restart")) {
            Err(TrayExit::Quit) => break,
            Err(TrayExit::Show) => panic!("reopened during shutdown"),
            Ok(wait) => {
                assert!(std::time::Instant::now() < deadline, "still shutting down");
                std::thread::sleep(wait.min(Duration::from_millis(10)));
            }
        }
    }
    assert!(!app.busy && !app.writing && !app.reading);
}

#[gpui::test]
async fn tray_quit_keeps_the_visible_window_until_the_last_write_update(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    let (view, mut task) = start_controller(cx, false);
    let window = cx.windows()[0];
    view.update(cx, |view, _| {
        view.app.c().set_busy(true);
        view.app.c().set_writing(true);
        view.app.react();
    });
    crate::platform::send(Event::Toggle);
    deliver(cx, Event::Quit);
    assert_eq!(cx.windows(), [window]);
    assert_eq!(futures_lite::future::poll_once(&mut task).await, None);
    view.read_with(cx, |view, _| {
        assert!(view.app.force_quit && view.app.window_visible);
        assert!(!view.inputs.is_empty());
    });
    view.update(cx, |view, _| {
        view.app.c().set_notification_history("last write".into());
        view.app.c().set_writing(false);
        view.app.c().set_busy(false);
    });
    deliver(cx, Event::Open);
    assert_eq!(futures_lite::future::poll_once(&mut task).await, Some(()));
    assert!(cx.windows().is_empty());
    view.read_with(cx, |view, _| {
        assert_eq!(view.app.settings.notification_history, "last write");
        assert!(!view.app.busy && !view.app.writing && !view.app.window_visible);
        assert!(view.inputs.is_empty());
    });
}

#[gpui::test]
async fn tray_quit_discards_second_launches_before_and_during_shutdown(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    for hidden in [false, true] {
        let (view, mut task) = start_controller(cx, hidden);
        let windows = cx.windows();
        let status = view.read_with(cx, |view, _| view.app.ctl.status().to_string());
        let path = std::env::temp_dir().join(format!("pkq-{}-{hidden}", std::process::id()));
        let (sent, received) = std::sync::mpsc::channel();
        view.update(cx, |view, _| {
            view.app.listener = opening::claim(&path, "", false, move || {
                let _ = sent.send(());
            })
            .expect("private listener");
            assert!(view.app.listener.is_some());
            view.app.c().set_busy(true);
            view.app.react();
        });
        let forward = |input| {
            assert!(opening::forward(&path, input));
            received
                .recv_timeout(Duration::from_secs(10))
                .expect("second launch");
        };
        if !hidden {
            let mut window = VisualTestContext::from_window(windows[0], cx);
            window.deactivate_window();
            assert_eq!(cx.update(|cx| cx.active_window()), None);
            forward("");
            super::wake();
            cx.run_until_parked();
            assert_eq!(cx.update(|cx| cx.active_window()), Some(windows[0]));
            assert_eq!(cx.windows(), windows);
            view.update(cx, |view, _| {
                assert!(!view.app.opening);
                assert_eq!(view.app.next_input(), None);
            });
        }
        // A file arriving on the same wake as Quit must not even start opening.
        crate::platform::send(Event::Quit);
        forward("/nonexistent/pkgdeck/queued.deb");
        super::wake();
        cx.run_until_parked();
        assert_eq!(cx.windows(), windows);
        view.update(cx, |view, _| {
            assert!(view.app.force_quit && !view.app.opening);
            assert_eq!(view.app.next_input(), None);
            assert_eq!(view.app.ctl.status().as_str(), status);
        });
        forward("");
        forward("/nonexistent/pkgdeck/later.deb");
        deliver(cx, Event::Open);
        assert_eq!(cx.windows(), windows);
        assert_eq!(futures_lite::future::poll_once(&mut task).await, None);
        view.update(cx, |view, _| {
            assert!(!view.app.opening);
            assert_eq!(view.app.next_input(), None);
            view.app.c().set_busy(false);
        });
        deliver(cx, Event::NotificationClicked);
        assert_eq!(futures_lite::future::poll_once(&mut task).await, Some(()));
        assert!(cx.windows().is_empty());
        view.read_with(cx, |view, _| {
            assert_eq!(view.app.page, Page::Search);
            assert!(!view.app.busy && !view.app.window_visible);
        });
    }
}

#[cfg(target_os = "linux")]
#[test]
fn x11_appearance_uses_the_xid_and_leaves_other_displays_alone() {
    use raw_window_handle::{
        RawWindowHandle, WaylandWindowHandle, XcbWindowHandle, XlibWindowHandle,
    };
    use std::{num::NonZeroU32, ptr::NonNull};
    let xcb = XcbWindowHandle::new(NonZeroU32::new(1024).expect("a valid xid"));
    assert_eq!(super::x11_id(RawWindowHandle::Xcb(xcb)), Some(1024));
    let xlib = XlibWindowHandle::new(137);
    assert_eq!(super::x11_id(RawWindowHandle::Xlib(xlib)), Some(137));
    #[cfg(target_pointer_width = "64")]
    assert_eq!(
        super::x11_id(RawWindowHandle::Xlib(XlibWindowHandle::new(u64::MAX))),
        None
    );
    let other = WaylandWindowHandle::new(NonNull::dangling());
    assert_eq!(super::x11_id(RawWindowHandle::Wayland(other)), None);
}

#[gpui::test]
fn title_bar_changes_retry_only_when_the_native_toolbar_is_not_ready(cx: &mut TestAppContext) {
    use gpui::{Context, IntoElement, Render};
    use raw_window_handle::{AppKitWindowHandle, RawWindowHandle, XlibWindowHandle};
    if run_isolated(cx).is_some() {
        return;
    }
    // GPUI can only schedule another frame while it is drawing a view.
    struct TitleBar(Entity<Window>);
    impl Render for TitleBar {
        fn render(&mut self, w: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |view, _| {
                // The callback inspects the view identity without calling AppKit.
                let mut token = 0_u8;
                let ptr = std::ptr::NonNull::from(&mut token).cast();
                let handle = RawWindowHandle::AppKit(AppKitWindowHandle::new(ptr));
                let canvas = gpui::rgb(0xff00ff).into();
                let solid = Some([255, 0, 255]);
                view.skin.palette.canvas = canvas;
                for (style, server, blur, ready, fill, unified, custom) in [
                    (Style::Modern, true, false, true, solid, false, false),
                    (Style::Liquid, true, false, false, solid, true, false),
                    (Style::Liquid, true, false, true, solid, true, false),
                    (Style::Glass, false, false, true, None, false, true),
                    (Style::Glass, true, true, true, None, false, false),
                    (Style::Liquid, false, false, true, None, false, true),
                ] {
                    view.app.settings.style = style;
                    view.appearance = Some((style, blur, canvas, canvas));
                    let mut observed = None;
                    let frame = if server {
                        WindowDecorations::Server
                    } else {
                        WindowDecorations::Client
                    };
                    view.apply_title_bar(w, Some(handle), frame, blur, |v, rgb, joined, own| {
                        observed = Some((v, rgb, joined, own));
                        ready
                    });
                    assert_eq!(observed, Some((ptr, fill, unified, custom)));
                    assert_eq!(view.appearance.is_some(), ready);
                }
                let other = RawWindowHandle::Xlib(XlibWindowHandle::new(7));
                for handle in [None, Some(other)] {
                    view.apply_title_bar(
                        w,
                        handle,
                        WindowDecorations::Server,
                        false,
                        |_, _, _, _| panic!("foreign handle"),
                    );
                }
            });
            gpui::div()
        }
    }
    let window = cx.open_window(size(px(400.), px(320.)), |_, cx| {
        TitleBar(cx.new(|cx| Window::new(test_app(Launch::default()), cx)))
    });
    let mut display = VisualTestContext::from_window(window.into(), cx);
    assert_eq!(display.update(|w, cx| w.simulate_next_frame(cx)), 1);
}

#[gpui::test]
fn a_background_smoke_launch_requests_one_window_and_only_marks_headless_startup(
    cx: &mut TestAppContext,
) {
    if let Some(lines) = run_isolated(cx) {
        assert_eq!(lines.matches("PKGDECK_BACKGROUND_READY").count(), 1);
        return;
    }
    for (hidden, smoke_test, headless, request) in [
        (false, true, false, WindowRequest::None),
        (true, false, true, WindowRequest::None),
        (true, true, false, WindowRequest::Show),
        (true, true, true, WindowRequest::Show),
    ] {
        let mut app = test_app(Launch {
            background: hidden,
            smoke_test,
            ..Default::default()
        });
        super::smoke_reopen(&mut app, hidden, headless);
        assert_eq!(app.window_request, request);
    }
}

#[cfg(target_os = "linux")]
#[gpui::test]
async fn a_missing_display_cannot_report_a_visible_window(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    for (request, why) in [
        (None, "without a Wayland or X11 display"),
        (
            Some(gpui::WindowingRequest::Windowed(Default::default())),
            "cannot connect to the display",
        ),
    ] {
        let view = cx.new(|cx| Window::new(test_app(Launch::default()), cx));
        let error = super::start_desktop(&mut cx.to_async(), request, view, None, false, || {
            panic!("restart")
        })
        .await
        .expect_err("offscreen platform");
        assert!(error.contains(why), "{error}");
        assert!(cx.windows().is_empty());
    }
}

#[gpui::test]
fn a_renderer_failure_does_not_attach_a_window(cx: &mut TestAppContext) {
    use std::{cell::RefCell, rc::Rc, sync::Arc};
    if run_isolated(cx).is_some() {
        return;
    }
    let mut display = gpui::HeadlessAppContext::with_platform(
        Arc::new(gpui::NoopTextSystem::new()),
        Arc::new(()),
        || Err(std::io::Error::other("renderer unavailable").into()),
    );
    let failed = Rc::new(RefCell::new(None));
    let result = failed.clone();
    display.update(|cx| {
        let view = cx.new(|cx| Window::new(test_app(Launch::default()), cx));
        cx.spawn(async move |cx| {
            let error = super::run_windows(cx, view, None, false, || panic!("restart"))
                .await
                .expect_err("could not create renderer");
            result.replace(Some(error));
        })
        .detach();
    });
    display.run_until_parked();
    assert_eq!(
        failed.borrow().as_deref(),
        Some("cannot open the window: renderer unavailable")
    );
    display.update(|cx| assert!(cx.windows().is_empty()));
}
