//! The window around the [`App`] for one run of the toolkit's loop, and
//! what it needs set up first.

use crate::{
    app::{App, WindowRequest},
    media,
    settings::{Family, Style},
    theme, ui,
};
use eframe::egui;
use std::{path::Path, sync::Mutex, time::Instant};
/// The window's context while one is open, so other threads can wake it.
static CONTEXT: Mutex<Option<egui::Context>> = Mutex::new(None);

/// Wakes the window if there is one; otherwise the headless loop is
/// already waiting for the same event.
pub fn wake() {
    if let Ok(guard) = CONTEXT.lock() {
        if let Some(ctx) = guard.as_ref() {
            ctx.request_repaint();
        }
    }
}

/// Fonts, colours and image loaders for a new window.
pub fn setup(ctx: &egui::Context, root: &Path, media: Option<std::path::PathBuf>) {
    ctx.set_fonts(theme::fonts(root));
    theme::set_font_root(ctx, root);
    theme::apply(ctx);
    egui_extras::install_image_loaders(ctx);
    ctx.add_bytes_loader(std::sync::Arc::new(media::WebLoader::new(media)));
}

/// The window around the [`App`] for one run of the toolkit's loop.
pub struct Window<'a> {
    app: &'a mut App,
    smoke_test: Option<u32>,
    /// Whether a frame has been drawn, so the window is on screen.
    shown: bool,
    /// Whether the desktop was last asked to blur behind the window.
    blurred: Option<bool>,
    /// What the window was last filled with behind its content.
    filled: Option<Option<[u8; 3]>>,
    /// The accent the window's icon was last drawn in.
    #[cfg(not(target_os = "macos"))]
    icon: Option<egui::Color32>,
    /// The window's size, kept in the settings once it closes: saving
    /// each frame of a resize would rewrite them all the way.
    size: Size,
}

/// The window's size in logical pixels, and whether it's maximized.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Size {
    width: f32,
    height: f32,
    maximized: bool,
}

impl<'a> Window<'a> {
    pub fn new(ctx: &egui::Context, app: &'a mut App) -> Self {
        if let Ok(mut guard) = CONTEXT.lock() {
            *guard = Some(ctx.clone());
        }
        app.window_visible = true;
        app.c().set_window_open(true);
        let smoke_test = app.launch.smoke_test.then_some(0);
        crate::platform::probe_blur(ctx);
        crate::backdrop::allow_wallpaper(wallpaper_cache(
            rustix::process::geteuid().is_root(),
            std::env::var_os,
        ));
        let size = Size {
            width: app.settings.window_width,
            height: app.settings.window_height,
            maximized: app.settings.window_maximized,
        };
        Self {
            app,
            smoke_test,
            shown: false,
            // A new window starts without blur, so only glass asks.
            blurred: Some(false),
            filled: None,
            #[cfg(not(target_os = "macos"))]
            icon: None,
            size,
        }
    }

    /// One frame: run what's due, draw, and answer what the frame asked.
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.app.take_inputs() {
            self.app.window_request = WindowRequest::Show;
        }
        self.app.dragging = ctx.dragged_id().is_some();
        let zoom = ctx.zoom_factor();
        ctx.input(|i| remember_size(i.viewport(), zoom, &mut self.size));
        let wait = self.app.tick(Instant::now());
        ui::show(self.app, ui);
        if self.shown {
            self.app.sync_tray();
        } else {
            self.app.window_shown();
        }
        self.shown = true;
        match ui::window_request(self.app) {
            WindowRequest::Show => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                self.app.platform.activate();
            }
            WindowRequest::Hide | WindowRequest::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            WindowRequest::None => {}
        }
        if let Some(frames) = &mut self.smoke_test {
            *frames += 1;
            if *frames == 3 {
                for line in ready_lines(&self.app.platform.tray_titles()) {
                    println!("{line}");
                }
                self.app.force_quit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
        }
        ctx.request_repaint_after(wait);
    }
}

/// What a smoke test prints once the window is up: the tray's `menu`,
/// when it has one, and that the window is ready.
fn ready_lines(menu: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if !menu.is_empty() {
        lines.push(format!("PKGDECK_TRAY_MENU {}", menu.join("|")));
    }
    lines.push("PKGDECK_GUI_READY".to_owned());
    lines
}

/// Follows the window's size and whether it's maximized, so the next one
/// opens the same. Maximized or full screen, it keeps the size it goes
/// back to; minimized, it keeps everything. `zoom` turns points back into
/// the logical pixels the window was opened in.
fn remember_size(viewport: &egui::ViewportInfo, zoom: f32, size: &mut Size) {
    if viewport.minimized.unwrap_or(false) || viewport.fullscreen.unwrap_or(false) {
        return;
    }
    size.maximized = viewport.maximized.unwrap_or(false);
    if let Some(rect) = viewport.inner_rect.filter(|_| !size.maximized) {
        size.width = (rect.width() * zoom).round();
        size.height = (rect.height() * zoom).round();
    }
}

/// Where the wallpaper's blurred copy is kept: in PkgDeck's cache, unless
/// running as `root` or told not to cache. `env` reads the environment.
fn wallpaper_cache(
    root: bool,
    env: impl Fn(&'static str) -> Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    let var = |key| {
        env(key)
            .and_then(|v| v.into_string().ok())
            .filter(|v| v.starts_with('/'))
    };
    if root || env("PKGDECK_NO_CACHE").is_some() {
        return None;
    }
    let dir = var("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| var("HOME").map(|home| std::path::PathBuf::from(home).join(".cache")))?;
    Some(dir.join("pkgdeck"))
}

/// Asks the desktop to blur behind the window, or to stop: through winit
/// on Wayland and macOS, and through KWin's own property on X11.
fn ask_blur(frame: &eframe::Frame, blur: bool) {
    if let Some(window) = frame.winit_window() {
        window.set_blur(blur);
    }
    #[cfg(target_os = "linux")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let window = frame
            .window_handle()
            .ok()
            .and_then(|handle| match handle.as_raw() {
                RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok(),
                RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
                _ => None,
            });
        if let Some(window) = window {
            crate::platform::blur_x11(window, blur);
        }
    }
}

/// What the window asks of the desktop.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    /// The desktop blurs behind the window: glass, where it can.
    blur: bool,
    /// The system's frame, which Modern keeps, needs the window filled
    /// behind it; the frames styles draw themselves need it see-through.
    system: bool,
    /// macOS 27 runs its own bar up under the system's lights.
    unified: bool,
}

impl Look {
    /// For the style chosen in Settings and the style on screen, on
    /// `desktop`, where it `can_blur` or not.
    fn of(chosen: Style, shown: Style, desktop: crate::ui::Desktop, can_blur: bool) -> Self {
        let system = crate::ui::system_frame(shown, desktop);
        Self {
            blur: can_blur && chosen.family() == Family::Glass,
            system,
            unified: system && shown.family() == Family::Liquid,
        }
    }
}

/// What fills the window behind its content: the canvas's colour under
/// the system's frame, or nothing, see-through, for glass and the frames
/// styles draw themselves.
fn backdrop(system_frame: bool, blur: bool, palette: &theme::Palette) -> Option<[u8; 3]> {
    let [r, g, b, _] = palette.canvas.to_array();
    (!blur && system_frame).then_some([r, g, b])
}

/// On the Mac, runs the app up under a see-through system title bar, or
/// puts the usual one back. Returns false while the window can't take it
/// yet; elsewhere there's nothing to do.
fn unify_title_bar(frame: &eframe::Frame, unified: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
                return crate::platform::unify_title_bar(handle.ns_view, unified);
            }
        }
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (frame, unified);
        true
    }
}

/// Fills the window behind its content with a colour, or makes it
/// see-through. Only the Mac leaves the system's title bar unfilled in a
/// see-through window. Returns whether the window could be reached.
fn fill_window(frame: &eframe::Frame, fill: Option<[u8; 3]>) -> bool {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
                crate::platform::fill_window(handle.ns_view, fill);
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (frame, fill);
        true
    }
}

impl Drop for Window<'_> {
    fn drop(&mut self) {
        let settings = &mut self.app.settings;
        settings.window_width = self.size.width;
        settings.window_height = self.size.height;
        settings.window_maximized = self.size.maximized;
        self.app.window_visible = false;
        self.app.c().set_window_open(false);
        if let Ok(mut guard) = CONTEXT.lock() {
            *guard = None;
        }
    }
}

impl eframe::App for Window<'_> {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let style = theme::skin().style;
        let look = Look::of(
            self.app.settings.style,
            style,
            crate::ui::desktop(),
            crate::backdrop::can_blur(),
        );
        let blur = look.blur;
        if self.blurred != Some(blur) {
            self.blurred = Some(blur);
            ask_blur(frame, blur);
        }
        theme::set_see_through(blur);
        let fill = backdrop(look.system, blur, &theme::Palette::current(ui.ctx()));
        if self.filled != Some(fill) && fill_window(frame, fill) {
            self.filled = Some(fill);
        }
        if !unify_title_bar(frame, look.unified) {
            // The system's frame isn't back yet: try again next frame.
            ui.ctx().request_repaint();
        }
        self.app.sync_icon();
        // Elsewhere the window carries its own icon, which follows too.
        #[cfg(not(target_os = "macos"))]
        {
            let hue = theme::Palette::current(ui.ctx()).tint;
            if self.icon != Some(hue) {
                self.icon = Some(hue);
                const SIZE: u32 = 64;
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(
                        egui::IconData {
                            rgba: theme::logo_rgba(hue, SIZE),
                            width: SIZE,
                            height: SIZE,
                        },
                    ))));
            }
        }
        self.frame(ui);
    }
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Launch, ui::Desktop};
    use egui::ViewportCommand;
    use theme::{Palette, Scheme};

    /// Tests that open a window, or wake one, take turns: there is only
    /// one open window to wake.
    fn one_window() -> std::sync::MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A window around `app` as [`Window::new`] makes it, without asking
    /// the desktop for anything, and not a smoke test.
    fn window(app: &mut App) -> Window<'_> {
        Window {
            app,
            smoke_test: None,
            shown: false,
            blurred: Some(false),
            filled: None,
            #[cfg(not(target_os = "macos"))]
            icon: None,
            size: Size {
                width: 700.0,
                height: 500.0,
                maximized: true,
            },
        }
    }

    /// Draws `window` one frame a step. The frame drawn as it opens only
    /// sets it up.
    fn harness(window: Window<'_>) -> egui_kittest::Harness<'_, (bool, Window<'_>)> {
        let harness = egui_kittest::Harness::builder()
            .with_size(egui::vec2(900.0, 600.0))
            .build_ui_state(
                |ui, (ready, window): &mut (bool, Window<'_>)| {
                    if !*ready {
                        crate::setup(ui.ctx(), Path::new("/"), None);
                        *ready = true;
                        return;
                    }
                    window.frame(ui);
                },
                (false, window),
            );
        // A widget that asks for another pass would draw a second frame in
        // the same step.
        harness
            .ctx
            .options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        harness
    }

    /// Whether the last frame sent `command` to the window.
    fn sent(
        harness: &egui_kittest::Harness<'_, (bool, Window<'_>)>,
        command: &ViewportCommand,
    ) -> bool {
        harness
            .output()
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|output| output.commands.contains(command))
    }

    #[test]
    fn waking_repaints_the_open_window() {
        let _turn = one_window();
        // Without a window there is nothing to wake.
        *CONTEXT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        wake();
        let ctx = egui::Context::default();
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = woken.clone();
        ctx.set_request_repaint_callback(move |_| {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        *CONTEXT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(ctx);
        wake();
        *CONTEXT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        assert_eq!(woken.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn the_wallpaper_is_cached_in_pkgdeck_s_cache_unless_told_not_to() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |key: &'static str| {
                pairs
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| std::ffi::OsString::from(value))
            }
        };
        let cached = |path: &str| Some(std::path::PathBuf::from(path));
        let home = env(&[("HOME", "/home/me")]);
        assert_eq!(
            wallpaper_cache(false, home),
            cached("/home/me/.cache/pkgdeck")
        );
        let xdg = env(&[("HOME", "/home/me"), ("XDG_CACHE_HOME", "/cache")]);
        assert_eq!(wallpaper_cache(false, xdg), cached("/cache/pkgdeck"));
        // Only absolute folders count.
        let relative = env(&[("HOME", "/home/me"), ("XDG_CACHE_HOME", "cache")]);
        assert_eq!(
            wallpaper_cache(false, relative),
            cached("/home/me/.cache/pkgdeck")
        );
        assert_eq!(wallpaper_cache(false, env(&[("HOME", "me")])), None);
        assert_eq!(wallpaper_cache(false, env(&[])), None);
        // `root` keeps nothing, and neither does anyone who asks, even
        // with an empty value.
        assert_eq!(wallpaper_cache(true, home), None);
        let off = env(&[("HOME", "/home/me"), ("PKGDECK_NO_CACHE", "")]);
        assert_eq!(wallpaper_cache(false, off), None);
    }

    #[test]
    fn only_glass_blurs_and_only_the_mac_s_own_frame_runs_under_its_bar() {
        let look = |blur, system, unified| Look {
            blur,
            system,
            unified,
        };
        // Glass blurs where the desktop can, whatever is on screen yet.
        assert_eq!(
            Look::of(Style::Glass, Style::Retro, Desktop::Kde, true),
            look(true, false, false)
        );
        assert_eq!(
            Look::of(Style::Glass, Style::Glass, Desktop::Kde, false),
            look(false, false, false)
        );
        assert_eq!(
            Look::of(Style::Modern, Style::Glass, Desktop::Kde, true),
            look(false, false, false)
        );
        // Modern keeps the system's frame everywhere; macOS 27 only on the
        // Mac, where it also runs under the bar.
        for desktop in [Desktop::Other, Desktop::Mac] {
            assert_eq!(
                Look::of(Style::Modern, Style::Modern, desktop, true),
                look(false, true, false)
            );
        }
        assert_eq!(
            Look::of(Style::Liquid, Style::Liquid, Desktop::Mac, true),
            look(false, true, true)
        );
        assert_eq!(
            Look::of(Style::Liquid, Style::Liquid, Desktop::Gnome, true),
            look(false, false, false)
        );
    }

    #[test]
    fn a_smoke_test_says_it_is_ready_with_the_tray_s_menu() {
        let menu = ["Open".to_owned(), "Quit".to_owned()];
        assert_eq!(
            ready_lines(&menu),
            ["PKGDECK_TRAY_MENU Open|Quit", "PKGDECK_GUI_READY"]
        );
        assert_eq!(ready_lines(&[]), ["PKGDECK_GUI_READY"]);
    }

    #[test]
    fn a_smoke_test_quits_on_its_third_frame_and_the_window_keeps_its_size() {
        let _turn = one_window();
        let mut app = crate::app::test_app(Launch::default());
        app.window_visible = true;
        let size;
        {
            let mut harness = harness(window(&mut app));
            // The harness draws as it opens; the smoke test counts after.
            harness.state_mut().1.smoke_test = Some(0);
            for _ in 0..2 {
                harness.step();
                assert!(!harness.state().1.app.force_quit);
                assert!(!sent(&harness, &ViewportCommand::Close));
            }
            harness.step();
            assert!(harness.state().1.app.force_quit);
            assert!(sent(&harness, &ViewportCommand::Close));
            size = harness.state().1.size;
        }
        // The size it had is kept once the window closes.
        assert!(!app.window_visible);
        let settings = &app.settings;
        let kept = Size {
            width: settings.window_width,
            height: settings.window_height,
            maximized: settings.window_maximized,
        };
        assert_eq!(kept, size);
        let before = crate::app::test_app(Launch::default()).settings;
        assert_ne!(
            (before.window_width, before.window_height),
            (size.width, size.height)
        );
    }

    // Showing the window brings the app to the front, which on the Mac
    // needs the NSApplication that tests don't have.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_second_launch_shows_the_window_and_opens_only_a_real_input() {
        let _turn = one_window();
        let mut app = crate::app::test_app(Launch::default());
        let path = std::env::temp_dir().join(format!("pkgdeck-window-{}", std::process::id()));
        app.listener = crate::opening::claim(&path, "", false, || {})
            .ok()
            .flatten();
        assert!(app.listener.is_some());
        let mut harness = harness(window(&mut app));
        let shown = |harness: &egui_kittest::Harness<'_, (bool, Window<'_>)>| {
            sent(harness, &ViewportCommand::Focus)
        };
        harness.run_steps(3);
        assert!(!shown(&harness), "nothing asked for the window");
        /// Steps frame by frame until the listener hears the launch and
        /// `done`, or gives up.
        fn step_until(
            harness: &mut egui_kittest::Harness<'_, (bool, Window<'_>)>,
            done: &dyn Fn(&egui_kittest::Harness<'_, (bool, Window<'_>)>) -> bool,
        ) -> bool {
            for _ in 0..500 {
                harness.step();
                if done(harness) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            false
        }
        assert!(crate::opening::forward(&path, ""));
        assert!(step_until(&mut harness, &shown));
        assert!(!harness.state().1.app.opening, "nothing to open");
        harness.step();
        assert!(!shown(&harness), "asked once");
        assert!(crate::opening::forward(&path, "/nonexistent/pkgdeck/x.deb"));
        assert!(step_until(&mut harness, &|harness| harness
            .state()
            .1
            .app
            .opening));
        assert!(shown(&harness));
    }

    #[test]
    fn the_window_clears_to_see_through() {
        let _turn = one_window();
        let mut app = crate::app::test_app(Launch::default());
        let window = window(&mut app);
        // Glass and the frames styles draw themselves show what's behind.
        assert_eq!(
            eframe::App::clear_color(&window, &egui::Visuals::dark()),
            [0.0; 4]
        );
    }

    #[test]
    fn the_window_keeps_the_size_it_goes_back_to() {
        let mut size = Size {
            width: 0.0,
            height: 0.0,
            maximized: false,
        };
        let sized = |width, height, maximized| Size {
            width,
            height,
            maximized,
        };
        let mut viewport = egui::ViewportInfo {
            inner_rect: Some(egui::Rect::from_min_size(
                egui::pos2(10.0, 20.0),
                egui::vec2(640.4, 480.0),
            )),
            ..Default::default()
        };
        // Points under a larger text size are bigger than pixels.
        remember_size(&viewport, 1.25, &mut size);
        assert_eq!(size, sized(801.0, 600.0, false));
        let mut big = viewport.clone();
        big.inner_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1920.0, 1080.0),
        ));
        big.maximized = Some(true);
        remember_size(&big, 1.0, &mut size);
        assert_eq!(size, sized(801.0, 600.0, true));
        // Full screen and minimized windows change nothing.
        for (fullscreen, minimized) in [(true, false), (false, true)] {
            let mut odd = big.clone();
            odd.maximized = Some(false);
            odd.fullscreen = Some(fullscreen);
            odd.minimized = Some(minimized);
            remember_size(&odd, 1.0, &mut size);
            assert_eq!(size, sized(801.0, 600.0, true));
        }
        viewport.maximized = Some(false);
        remember_size(&viewport, 1.0, &mut size);
        assert_eq!(size, sized(640.0, 480.0, false));
        // Before the window reports a size, the last one stays.
        viewport.inner_rect = None;
        remember_size(&viewport, 1.0, &mut size);
        assert_eq!(size, sized(640.0, 480.0, false));
    }

    #[test]
    fn only_the_system_frame_is_filled_behind() {
        for dark in [true, false] {
            let palette = Palette::of(Scheme::default(), dark);
            let [r, g, b, _] = palette.canvas.to_array();
            assert_eq!(backdrop(true, false, &palette), Some([r, g, b]));
            assert_eq!(backdrop(true, true, &palette), None);
            assert_eq!(backdrop(false, false, &palette), None);
            assert_eq!(backdrop(false, true, &palette), None);
        }
    }
}
