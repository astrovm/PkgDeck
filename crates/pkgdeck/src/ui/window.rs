//! GPUI owns the native event loop, including the time between windows.
//! Workers post a single wakeup even when a package manager emits many lines.

use super::{frame, input, skin::Skin, theme, widgets::Field, Drag};
use crate::{
    app::{App, Tray, TrayExit, WindowRequest},
    media::WebLoader,
    settings::{Appearance, Style},
};
use gpui::{
    prelude::*, px, size, Bounds, Entity, FocusHandle, ListAlignment, ListState, QuitMode,
    Window as NativeWindow, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowDecorations, WindowHandle, WindowOptions,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

type Signal = (async_channel::Sender<()>, async_channel::Receiver<()>);
static WAKE: LazyLock<Signal> = LazyLock::new(|| async_channel::bounded(1));

/// Wake the controller. Data travels on the controller's own channels.
pub fn wake() {
    let _ = WAKE.0.try_send(());
}

async fn wait(cx: &gpui::AsyncApp, delay: Duration) {
    futures_lite::future::race(
        async {
            let _ = WAKE.1.recv().await;
        },
        cx.background_executor().timer(delay),
    )
    .await;
}

/// Shared by the desktop, headless screenshots, and the test harness.
pub fn setup(cx: &mut gpui::App) {
    theme::init(cx);
    input::init(cx);
    #[cfg(target_os = "macos")]
    cx.bind_keys([gpui::KeyBinding::new("cmd-m", super::MinimizeWindow, None)]);
}

const DEFAULT_SIZE: [f32; 2] = [1040., 780.];
const MIN_SIZE: [f32; 2] = [360., 400.];

fn window_size(settings: &crate::settings::Settings) -> [f32; 2] {
    let size = [settings.window_width, settings.window_height];
    if size.iter().all(|side| side.is_finite() && *side > 0.) {
        [size[0].max(MIN_SIZE[0]), size[1].max(MIN_SIZE[1])]
    } else {
        DEFAULT_SIZE
    }
}

fn decorations(style: Style) -> WindowDecorations {
    if frame::system_frame(style, frame::desktop()) {
        WindowDecorations::Server
    } else {
        WindowDecorations::Client
    }
}

fn options(app: &App, cx: &gpui::App) -> WindowOptions {
    let [width, height] = window_size(&app.settings);
    let area = Bounds::maximized(None, cx).size;
    let bounds = Bounds::centered(
        None,
        size(px(width).min(area.width), px(height).min(area.height)),
        cx,
    );
    let frame = decorations(app.settings.style);
    let icon = if cfg!(target_os = "macos") {
        // Keep the full-resolution Dock icon from PkgDeck.app.
        None
    } else {
        let hue = theme::Scheme::of(&app.settings);
        let bytes = theme::logo_rgba(theme::logo_tint(hue.accent, hue.custom_accent), 64);
        image::RgbaImage::from_raw(64, 64, bytes).map(Arc::new)
    };
    WindowOptions {
        app_id: Some("io.github.astrovm.PkgDeck".into()),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("PkgDeck".into()),
            appears_transparent: frame == WindowDecorations::Client
                || app.settings.style == Style::Liquid,
            ..Default::default()
        }),
        window_bounds: Some(if app.settings.window_maximized {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        }),
        window_min_size: Some(size(px(MIN_SIZE[0]), px(MIN_SIZE[1]))),
        window_decorations: Some(frame),
        window_background: WindowBackgroundAppearance::Transparent,
        icon,
        ..Default::default()
    }
}

fn remember_size(
    settings: &mut crate::settings::Settings,
    content: gpui::Size<gpui::Pixels>,
    maximized: bool,
    fullscreen: bool,
) {
    if fullscreen {
        return;
    }
    if maximized {
        settings.window_maximized = true;
    } else if content.width >= px(MIN_SIZE[0]) && content.height >= px(MIN_SIZE[1]) {
        settings.window_maximized = false;
        settings.window_width = f32::from(content.width).round();
        settings.window_height = f32::from(content.height).round();
    }
}

/// The root entity survives closing the window. Window-specific resources
/// are released on close. A background launch does not create a hidden view.
pub struct Window {
    pub app: App,
    pub(super) skin: Skin,
    pub(super) focus: FocusHandle,
    pub(super) last_focus: Option<gpui::WeakFocusHandle>,
    pub(super) focus_watch: Option<gpui::Subscription>,
    pub(super) list_focus: FocusHandle,
    // A toggle's element ID changes with its target to discard old pointer
    // presses. Its tab stop must survive changing the check marks.
    pub(super) batch_heading_focus: FocusHandle,
    pub(super) batch_footer_focus: FocusHandle,
    pub(super) modal_focus: FocusHandle,
    pub(super) modal_end: FocusHandle,
    pub(super) previous_focus: Option<FocusHandle>,
    pub(super) inputs: HashMap<Field, Entity<input::Input>>,
    pub(super) list: ListState,
    pub(super) drag: Option<Drag>,
    pub(super) media: Option<WebLoader>,
    pub(super) local_pictures: Option<Entity<gpui::RetainAllImageCache>>,
    pub(super) wallpaper: Option<Arc<gpui::RenderImage>>,
    pub(super) modal_started: Instant,
    pub(super) confirmation_list: ListState,
    pub(super) activity_list: ListState,
    pub(super) modal_scroll: gpui::ScrollHandle,
    pub(super) modal: Option<super::dialogs::Dialog>,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) sidebar_width: f32,
    pub(super) scale: f32,
    pub(super) list_width: f32,
    pub(super) list_height: f32,
    pub(super) last_selection: Option<usize>,
    pub(super) list_page: Option<crate::model::Page>,
    pub(super) settings_scroll: [gpui::ScrollHandle; 5],
    pub(super) fields_in_use: std::collections::HashSet<Field>,
    pub(super) toast_hovered: [bool; 2],
    pub(super) focused_field: Option<Field>,
    appearance: Option<(Style, bool, gpui::Hsla, gpui::Hsla)>,
    smoke_frames: Option<u8>,
}

impl Window {
    pub fn new(app: App, cx: &mut Context<Self>) -> Self {
        let scheme = theme::Scheme::of(&app.settings);
        let skin = Skin {
            scheme,
            palette: theme::Palette::of(scheme, false),
        };
        Self {
            smoke_frames: app.launch.smoke_test.then_some(0),
            app,
            skin,
            focus: cx.focus_handle(),
            last_focus: None,
            focus_watch: None,
            list_focus: cx.focus_handle().tab_stop(true),
            batch_heading_focus: cx.focus_handle().tab_stop(true),
            batch_footer_focus: cx.focus_handle().tab_stop(true),
            modal_focus: cx.focus_handle(),
            modal_end: cx.focus_handle(),
            previous_focus: None,
            inputs: HashMap::new(),
            list: ListState::new(0, ListAlignment::Top, px(100.)),
            drag: None,
            media: None,
            local_pictures: Some(gpui::RetainAllImageCache::new(cx)),
            wallpaper: None,
            modal: None,
            modal_started: Instant::now(),
            modal_scroll: Default::default(),
            confirmation_list: ListState::new(0, ListAlignment::Top, px(30.)),
            activity_list: ListState::new(0, ListAlignment::Top, px(90.)),
            appearance: None,
            width: 0.,
            height: 0.,
            sidebar_width: 0.,
            list_width: 0.,
            list_height: 0.,
            last_selection: None,
            scale: 1.,
            list_page: None,
            settings_scroll: Default::default(),
            fields_in_use: Default::default(),
            focused_field: None,
            toast_hovered: [false; 2],
        }
    }

    /// Attach a native window, or reattach after the user clicks Open.
    fn attach(
        &mut self,
        media: Option<PathBuf>,
        window: &mut NativeWindow,
        cx: &mut Context<Self>,
    ) {
        self.app.window_visible = true;
        self.app.c().set_window_open(true);
        self.app.ui.started = false;
        self.media = Some(WebLoader::new(media));
        self.local_pictures
            .get_or_insert_with(|| gpui::RetainAllImageCache::new(cx));
        crate::platform::probe_blur();
        crate::backdrop::allow_wallpaper(wallpaper_cache(
            rustix::process::geteuid().is_root(),
            std::env::var_os,
        ));
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = view.update(cx, |this, cx| this.close(cx));
            // The controller decides whether to hide, quit or wait for work.
            false
        });
        window.set_window_title("PkgDeck");
        let view = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = view.update(cx, |this, cx| {
                this.app.window_shown();
                this.app.sync_tray();
                this.changed(cx);
            });
        });
    }

    fn remember_window(&mut self, window: &NativeWindow) {
        // WindowBounds on macOS includes the title bar and reports a zoomed
        // window as Windowed. X11 can report Windowed during fullscreen.
        // GPUI creates the next window from its content size on both.
        remember_size(
            &mut self.app.settings,
            window.viewport_size(),
            window.is_maximized(),
            window.is_fullscreen(),
        );
    }

    fn detach(&mut self, window: &mut NativeWindow) {
        self.remember_window(window);
        self.app.window_visible = false;
        self.app.c().set_window_open(false);
        self.app.dragging = false;
        self.drag = None;
        self.appearance = None;
        self.modal = None;
        self.previous_focus = None;
        self.last_focus = None;
        self.focus_watch = None;
        self.media = None;
        self.local_pictures = None;
        self.wallpaper = None;
        self.inputs.clear();
        self.app.save_settings();
        window.remove_window();
    }

    pub(super) fn changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        wake();
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.app.close_requested();
        self.changed(cx);
    }

    pub(super) fn prepare(&mut self, window: &mut NativeWindow) {
        let dark = match self.app.settings.appearance {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        let scheme = theme::Scheme::of(&self.app.settings);
        self.skin = Skin {
            scheme,
            palette: theme::Palette::of(scheme, dark),
        };
        self.scale = scheme.text_size.zoom();
        window.set_rem_size(px(16. * self.scale));
        // Size columns and overlays to the usable space. A client frame can
        // consume 20 px horizontally and a full title bar vertically.
        let viewport = frame::content_bounds(scheme.style, window).size;
        self.width = f32::from(viewport.width) / self.scale;
        self.height = f32::from(viewport.height) / self.scale;
        if !self.app.window_visible {
            return;
        }
        // A maximized window no longer reports the last normal bounds.
        self.remember_window(window);
        let blur = scheme.style == Style::Glass && crate::backdrop::can_blur();
        let hue = theme::logo_tint(scheme.accent, scheme.custom_accent);
        let appearance = (scheme.style, blur, self.skin.palette.canvas, hue);
        if self.appearance != Some(appearance) {
            self.appearance = Some(appearance);
            let frame = decorations(scheme.style);
            window.request_decorations(frame);
            window.set_background_appearance(if blur {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Transparent
            });
            let handle = raw_window_handle::HasWindowHandle::window_handle(window)
                .ok()
                .map(|handle| handle.as_raw());
            #[cfg(target_os = "linux")]
            if let Some(id) = handle.and_then(x11_id) {
                crate::platform::set_x11_appearance(id, blur, hue);
            }
            #[cfg(target_os = "macos")]
            self.apply_title_bar(
                window,
                handle,
                frame,
                blur,
                |view, fill, unified, custom| {
                    crate::platform::fill_window(view, fill);
                    crate::platform::unify_title_bar(view, unified, custom)
                },
            );
        }
        if scheme.style == Style::Glass && !blur && self.wallpaper.is_none() {
            if let Some(copy) = crate::platform::wallpaper() {
                let [w, h] = copy.size;
                let image = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
                    let [r, g, b, a] = copy.pixels[y as usize * w + x as usize];
                    image::Rgba([b, g, r, a])
                });
                self.wallpaper = Some(Arc::new(gpui::RenderImage::new([image::Frame::new(image)])));
            }
        }
    }

    #[cfg(any(target_os = "macos", test))]
    fn apply_title_bar(
        &mut self,
        window: &NativeWindow,
        handle: Option<raw_window_handle::RawWindowHandle>,
        frame: WindowDecorations,
        blur: bool,
        apply: impl FnOnce(std::ptr::NonNull<std::ffi::c_void>, Option<[u8; 3]>, bool, bool) -> bool,
    ) {
        let system = frame == WindowDecorations::Server;
        if let Some(raw_window_handle::RawWindowHandle::AppKit(handle)) = handle {
            let [r, g, b, _] = u32::from(self.skin.palette.canvas.to_rgb()).to_be_bytes();
            let fill = (system && !blur).then_some([r, g, b]);
            let unified = system && self.app.settings.style == Style::Liquid;
            // AppKit cannot install a toolbar until GPUI restores the titled mask.
            if !apply(handle.ns_view, fill, unified, !system) {
                self.appearance = None;
                window.request_animation_frame();
            }
        }
        // A change to the style mask can recreate the title bar.
        #[cfg(target_os = "macos")]
        window.set_native_titlebar_visibility(system);
    }

    pub(super) fn smoke_frame(&mut self, window: &NativeWindow) {
        if let Some(count) = &mut self.smoke_frames {
            *count += 1;
            if *count >= 3 {
                self.smoke_frames = None;
                let titles = self.app.platform.tray_titles();
                if !titles.is_empty() {
                    println!("PKGDECK_TRAY_MENU {}", titles.join("|"));
                }
                println!("PKGDECK_GUI_READY");
                self.app.quit();
                wake();
            } else {
                window.request_animation_frame();
            }
        }
    }
}

/// Where to keep the blurred copy, if this user enabled the media cache.
fn wallpaper_cache(
    root: bool,
    env: impl Fn(&'static str) -> Option<std::ffi::OsString>,
) -> Option<PathBuf> {
    let var = |key| {
        env(key)
            .and_then(|v| v.into_string().ok())
            .filter(|v| v.starts_with('/'))
    };
    if root || env("PKGDECK_NO_CACHE").is_some() {
        return None;
    }
    let dir = var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
    Some(dir.join("pkgdeck"))
}

#[cfg(target_os = "linux")]
fn x11_id(raw: raw_window_handle::RawWindowHandle) -> Option<u32> {
    use raw_window_handle::RawWindowHandle;
    match raw {
        RawWindowHandle::Xlib(handle) => u32::try_from(handle.window).ok(),
        RawWindowHandle::Xcb(handle) => Some(handle.window.get()),
        _ => None,
    }
}

// GPUI consumes WAYLAND_SOCKET at startup, even when it starts headless.
// For a named display its mode-switch API reports errors to the caller,
// whereas connecting during startup would panic on an unreachable display.
#[cfg(target_os = "linux")]
fn linux_windowing(
    mut env: gpui::GraphicalEnvironment,
    inherited: bool,
    token: Option<String>,
) -> (gpui::WindowingRequest, Option<gpui::WindowingRequest>) {
    use gpui::WindowingRequest::{Headless, Windowed};
    if inherited {
        // The backend selector needs a nonempty display name. With an
        // inherited socket it uses the descriptor and never opens this path.
        if env
            .wayland_display
            .as_ref()
            .is_none_or(|name| name.is_empty())
        {
            env.wayland_display = Some("wayland-0".into());
        }
        (Windowed(env), None)
    } else {
        env.activation_token = token.filter(|token| !token.is_empty());
        (Headless, Some(Windowed(env)))
    }
}

pub fn run(
    mut app: App,
    media: Option<PathBuf>,
    hidden: bool,
    restart: impl Fn() -> std::io::Error + 'static,
) {
    // On Linux no display connection, fonts or renderer are needed at login.
    if hidden
        && cfg!(target_os = "linux")
        && app.wait_in_tray(false, |_| restart()) == TrayExit::Quit
    {
        return;
    }
    // Linux has already handled the background wait above. Only AppKit
    // enters the GPUI loop while the application is still hidden.
    #[cfg(not(target_os = "macos"))]
    let hidden = false;
    #[cfg(target_os = "linux")]
    let (initial, display) = linux_windowing(
        gpui::GraphicalEnvironment::detect(),
        std::env::var_os("WAYLAND_SOCKET").is_some(),
        std::env::var("XDG_ACTIVATION_TOKEN").ok(),
    );
    // GPUI must create its own NSApplication subclass first. Starting with
    // the accessory policy also avoids flashing a Dock icon at login.
    #[cfg(not(target_os = "linux"))]
    let (initial, display) = (
        if hidden {
            gpui::WindowingRequest::Headless
        } else {
            gpui::WindowingRequest::Windowed(gpui::GraphicalEnvironment::detect())
        },
        None,
    );
    let application = gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .with_windowing(initial);
    application.on_reopen(|_| crate::platform::send(crate::platform::Event::Open));
    application.run(move |cx| {
        smoke_reopen(&mut app, hidden, cx.graphical_environment().is_none());
        let view = cx.new(|cx| Window::new(app, cx));
        let save = view.clone();
        cx.on_app_quit(move |cx| {
            save.update(cx, |this, _| this.app.save_on_exit());
            std::future::ready(())
        })
        .detach();
        cx.spawn(async move |cx| {
            if let Err(error) = start_desktop(cx, display, view, media, hidden, restart).await {
                eprintln!("pkgdeck: {error}");
                std::process::exit(1);
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}

// Exercise the same menu bar to window transition as a second launch.
fn smoke_reopen(app: &mut App, hidden: bool, headless: bool) {
    if hidden && app.launch.smoke_test {
        if headless {
            println!("PKGDECK_BACKGROUND_READY");
        }
        app.handle(crate::platform::Event::Open);
    }
}

async fn start_desktop(
    cx: &mut gpui::AsyncApp,
    display: Option<gpui::WindowingRequest>,
    view: Entity<Window>,
    media: Option<PathBuf>,
    hidden: bool,
    restart: impl Fn() -> std::io::Error,
) -> Result<(), String> {
    if let Some(request) = display {
        cx.update(|cx| cx.request_windowing(request))
            .await
            .map_err(|error| format!("cannot connect to the display: {error:#}"))?;
    }
    // A malformed inherited environment can leave GPUI offscreen.
    // Never report success for an invisible Linux window.
    #[cfg(target_os = "linux")]
    if cx.update(|cx| cx.graphical_environment().is_none()) {
        return Err("cannot open a window without a Wayland or X11 display".into());
    }
    run_windows(cx, view, media, hidden, restart).await
}

// Keep the controller alive between native windows. Opening a second
// window must reuse its model, pending jobs, and already registered fonts.
async fn run_windows(
    cx: &mut gpui::AsyncApp,
    view: Entity<Window>,
    media: Option<PathBuf>,
    hidden: bool,
    restart: impl Fn() -> std::io::Error,
) -> Result<(), String> {
    let mut handle: Option<WindowHandle<Window>> = None;
    let mut tray = Tray::new(false);
    let mut first = true;
    let mut show = !hidden;
    loop {
        if show {
            if first {
                cx.update(setup);
                first = false;
            }
            let options = cx.update(|cx| {
                cx.set_activation_policy(gpui::ActivationPolicy::Regular);
                options(&view.read(cx).app, cx)
            });
            let root = view.clone();
            let cache = media.clone();
            let opened = cx
                .open_window(options, move |window, cx| {
                    root.update(cx, |this, cx| this.attach(cache, window, cx));
                    root
                })
                .await
                .map_err(|error| format!("cannot open the window: {error:#}"))?;
            handle = Some(opened);
            cx.update(|cx| cx.activate(true));
            show = false;
        }

        if let Some(open) = handle {
            let (delay, request) = view.update(cx, |this, cx| {
                this.hold_toasts(Instant::now());
                let app = &mut this.app;
                let wait = app.tick(Instant::now());
                if app.take_inputs() {
                    app.window_request = WindowRequest::Show;
                }
                app.sync_tray();
                cx.notify();
                (wait, std::mem::take(&mut app.window_request))
            });
            match request {
                WindowRequest::Quit | WindowRequest::Hide => {
                    let _ = open.update(cx, |this, window, _| this.detach(window));
                    handle = None;
                    if request == WindowRequest::Quit
                        || !cx.update(|cx| view.read(cx).app.stays_in_tray())
                    {
                        break;
                    }
                    tray = view.update(cx, |this, cx| {
                        cx.set_activation_policy(gpui::ActivationPolicy::Accessory);
                        Tray::after_close(this.app.launch.smoke_test)
                    });
                    crate::memory::release();
                    continue;
                }
                WindowRequest::Show => {
                    let _ = open.update(cx, |this, window, _| {
                        window.activate_window();
                        this.app.platform.activate();
                    });
                }
                WindowRequest::None => {}
            }
            wait(cx, delay).await;
        } else {
            match view.update(cx, |this, _| this.app.tray_step(&mut tray, |_| restart())) {
                Ok(delay) => wait(cx, delay).await,
                Err(TrayExit::Show) => show = true,
                Err(TrayExit::Quit) => break,
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "window_tests.rs"]
mod tests;
