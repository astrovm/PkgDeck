//! Native window behavior on GPUI's test display, with a synthetic controller.

use super::{
    options, remember_size, setup, wait, wallpaper_cache, window_size, Window, DEFAULT_SIZE,
};
use crate::{
    app::{test_app, App, Launch, Tray, TrayExit, WindowRequest},
    model::Page,
    opening,
    platform::Event,
    settings::{Accent, Appearance, Settings, Style, TextSize},
    ui::{dialogs::Dialog, widgets::Field, Drag},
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
        .output()
        .expect("run the isolated window test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(&test),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(stdout.into_owned())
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
    let mut app = test_app(Launch {
        background: true,
        ..Launch::default()
    });
    app.settings.reduce_motion = true;
    app.settings.text_size = TextSize::Larger;
    app.settings.appearance = Appearance::Dark;
    app.c().set_window_open(false);
    let view = cx.new(|cx| Window::new(app, cx));
    view.update(cx, |view, _| {
        assert!(!view.app.window_visible);
        assert!(view.media.is_none() && view.inputs.is_empty());
        assert!(!view.app.settings.setup_asked);
        view.app.handle(Event::Toggle);
        assert_eq!(tray_step(&mut view.app), Err(TrayExit::Show));
        assert_eq!(view.app.window_request, WindowRequest::None);
    });
    assert!(cx.windows().is_empty());
    let mut first = open(&view, cx).await;
    assert_eq!(first.window_title().as_deref(), Some("PkgDeck"));
    view.update_in(&mut first, |view, window, cx| {
        assert!(view.app.window_visible && view.app.ui.started);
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
        view.drag = Some(Drag::Sidebar);
        view.app.dragging = true;
        view.detach(window);
        id
    });
    assert!(cx.windows().is_empty());
    view.update(cx, |view, _| {
        assert!(!view.app.window_visible && !view.app.dragging);
        assert!(view.drag.is_none() && view.appearance.is_none());
        assert!(view.inputs.is_empty() && view.media.is_none());
        assert_eq!(window_size(&view.app.settings), [900., 650.]);
        view.app.handle(Event::Open);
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
        view.app.react();
        assert_eq!(view.app.window_request, WindowRequest::Quit);
        assert!(!view.app.stays_in_tray());
    });
}

fn tray_step(app: &mut App) -> Result<Duration, TrayExit> {
    app.tray_step(&mut Tray::new(false), |_| panic!("unexpected restart"))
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
}

#[gpui::test]
async fn edits_repaint_the_search_and_share_one_controller_wakeup(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    use futures_lite::future::poll_once;

    cx.update(setup);
    let (view, window) = cx.add_window_view(|_, cx| {
        let mut app = test_app(Launch::default());
        app.settings.reduce_motion = true;
        Window::new(app, cx)
    });
    let app = window.to_async();
    let pending = || poll_once(wait(&app, Duration::from_secs(60)));
    assert_eq!(pending().await, None);
    window.simulate_keystrokes("a b c");
    assert_eq!(pending().await, Some(()));
    assert_eq!(pending().await, None, "one wake covers all three edits");
    view.read_with(window, |view, _| {
        assert_eq!(view.app.query, "abc");
        assert!(view.app.search_due.is_some());
    });
    window.simulate_keystrokes("escape");
    assert_eq!(pending().await, Some(()));
    view.read_with(window, |view, cx| {
        assert!(view.app.query.is_empty() && view.app.search_due.is_none());
        assert_eq!(view.inputs[&Field::Search].read(cx).text(), "");
    });
}

#[gpui::test]
fn a_background_notification_shows_updates_and_quit_leaves_the_tray(cx: &mut TestAppContext) {
    if run_isolated(cx).is_some() {
        return;
    }
    let mut app = test_app(Launch {
        background: true,
        ..Launch::default()
    });
    app.c().set_window_open(false);
    assert!(tray_step(&mut app).is_ok());
    assert!(!app.window_visible && !app.ui.started);
    crate::platform::send(Event::NotificationClicked);
    assert_eq!(tray_step(&mut app), Err(TrayExit::Show));
    assert_eq!(app.page, Page::Updates);
    assert_eq!(app.window_request, WindowRequest::None);
    assert!(tray_step(&mut app).is_ok(), "show is consumed once");
    crate::platform::send(Event::Quit);
    assert_eq!(tray_step(&mut app), Err(TrayExit::Quit));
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
        view.read_with(cx, |view, _| {
            assert_eq!(view.smoke_frames, Some(count));
            assert!(!view.app.force_quit);
            assert_eq!(view.app.window_request, WindowRequest::None);
        });
        cx.update(|window, cx| window.simulate_next_frame(cx));
    }
    view.read_with(cx, |view, _| {
        assert!(view.smoke_frames.is_none());
        assert!(view.app.force_quit);
        assert_eq!(view.app.window_request, WindowRequest::Quit);
    });
    cx.update(|window, _| window.refresh());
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
