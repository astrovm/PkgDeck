//! Title bars, caption buttons and borders. On Linux the window manager
//! decides who draws the frame, even after the app requests a style.

use super::shade::{self, art, frame, rect, Rect};
use super::skin::{gray, ink_on, lerp, retro_edge, rgb, Skin};
use super::theme::{self, Palette};
use crate::settings::{Family, Style};
use gpui::{
    canvas, div, fill, point, px, size, AnyElement, BoxShadow, Corners, CursorStyle, Decorations,
    Div, FontWeight, HitboxBehavior, Hsla, InteractiveElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement, Pixels, ResizeEdge, Role, StatefulInteractiveElement, Styled,
    Tiling, Window, WindowControlArea, WindowControls,
};
use std::{cell::Cell, rc::Rc};

/// A button in the title bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Caption {
    Minimize,
    Maximize,
    Close,
}

impl Caption {
    fn supported(self, controls: WindowControls) -> bool {
        match self {
            Self::Minimize => controls.minimize,
            Self::Maximize => controls.maximize,
            Self::Close => true,
        }
    }

    pub fn label(self, maximized: bool) -> &'static str {
        match self {
            Self::Minimize => "Minimize window",
            Self::Maximize if maximized => "Restore window",
            Self::Maximize => "Maximize window",
            Self::Close => "Close window",
        }
    }
}

/// How a style's frame is built: the border on the sides and bottom, the
/// border above the title bar, the title bar's height, and the gap under
/// it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub side: f32,
    pub top: f32,
    pub title: f32,
    pub below: f32,
}

/// The desktop the window is on, as far as its frame goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Desktop {
    #[default]
    Other,
    Kde,
    Mac,
    Gnome,
}

impl Desktop {
    /// The one PkgDeck is running on.
    pub fn detect() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else {
            Self::of(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref())
        }
    }
    /// The Linux desktop `XDG_CURRENT_DESKTOP` names. Budgie lists GNOME
    /// too, as what it's built on, but looks nothing like it.
    pub fn of(names: Option<&str>) -> Self {
        let listed = |desktop: &str| {
            names
                .unwrap_or_default()
                .split(':')
                .any(|name| name.eq_ignore_ascii_case(desktop))
        };
        if crate::backdrop::is_kde(names) {
            Self::Kde
        } else if listed("gnome") && !listed("budgie") {
            Self::Gnome
        } else {
            Self::Other
        }
    }
    /// The style **Automatic** picks here: the one that copies this
    /// desktop, else Modern.
    pub fn style(self) -> Style {
        match self {
            Self::Other => Style::Modern,
            Self::Kde => Style::Breeze,
            Self::Mac => Style::Liquid,
            Self::Gnome => Style::Adwaita,
        }
    }
}

static DESKTOP: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Tells the frame which desktop the window is on. Until then, as in
/// tests and previews, it's none in particular.
pub fn set_desktop(desktop: Desktop) {
    DESKTOP.store(desktop as u8, std::sync::atomic::Ordering::Relaxed);
}

pub fn desktop() -> Desktop {
    Desktop::from_code(DESKTOP.load(std::sync::atomic::Ordering::Relaxed))
}

impl Desktop {
    /// The desktop `set_desktop` stored as `code`.
    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Kde,
            2 => Self::Mac,
            3 => Self::Gnome,
            _ => Self::Other,
        }
    }
}

/// Whether to ask the system to draw the frame for `style` on `desktop`:
/// Modern always asks. Breeze and Liquid ask on the desktops they copy.
/// GNOME draws no frames for apps, so GNOME 51 draws its own there too.
pub fn system_frame(style: Style, desktop: Desktop) -> bool {
    match style.family() {
        Family::Modern => true,
        Family::Breeze => desktop == Desktop::Kde,
        Family::Liquid => desktop == Desktop::Mac,
        _ => false,
    }
}

/// Whether `style`'s title bar is one with the window, with no colour or
/// line of its own between it and the page: macOS 27, Windows 11 and
/// GNOME 51. The sidebar's border then runs up through it, keeping the
/// same colour from top to bottom.
pub fn seamless_title_bar(style: Style) -> bool {
    matches!(
        style.family(),
        Family::Liquid | Family::Fluent | Family::Adwaita
    )
}

/// The title bar the app lays out for `style` on `desktop`: the style's
/// own, none under the system's, but on the Mac macOS 27 keeps its bar
/// under the system's lights, so the sidebar still runs up behind them.
pub fn drawn(style: Style, desktop: Desktop) -> Option<Metrics> {
    if system_frame(style, desktop) && style.family() != Family::Liquid {
        None
    } else {
        metrics(style)
    }
}

/// The frame `style` draws, or None when it keeps the system's.
pub fn metrics(style: Style) -> Option<Metrics> {
    (style.family() != Family::Modern).then(|| client_metrics(style))
}

fn client_metrics(style: Style) -> Metrics {
    let (side, top, title, below) = match style.family() {
        // Windows 98: a raised edge all round, the title bar inside it.
        Family::Retro => (4.0, 4.0, 18.0, 2.0),
        // XP: a blue border, the title bar up to the top.
        Family::Luna => (4.0, 0.0, 30.0, 0.0),
        // Windows 7: 8 pixels of glass and two lines round the content,
        // the title on the glass.
        Family::Glass => (10.0, 0.0, 30.0, 2.0),
        // Aqua: a hairline and the grey title bar.
        Family::Gel => (1.0, 1.0, 22.0, 0.0),
        // Modern borrows the flat Windows 11 controls when it needs a bar.
        Family::Modern | Family::Fluent => (1.0, 1.0, 32.0, 0.0),
        // macOS 27: no edge but a hairline, the lights in a short bar the
        // sidebar runs up behind.
        Family::Liquid => (0.0, 0.0, 52.0, 0.0),
        // Breeze: a hairline outline and a 30 pixel title bar.
        Family::Breeze => (1.0, 0.0, 30.0, 0.0),
        // GNOME: a hairline and a 47 pixel header bar.
        Family::Adwaita => (1.0, 0.0, 47.0, 0.0),
    };
    Metrics {
        side,
        top,
        title,
        below,
    }
}

/// Only native Linux windows negotiate decorations. GPUI's test and
/// headless windows report Server even when previewing a custom frame.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Frame {
    metrics: Metrics,
    system_controls: bool,
    tiling: Tiling,
}

fn effective(style: Style, desktop: Desktop, linux: Option<Decorations>) -> Option<Frame> {
    match linux {
        Some(Decorations::Server) => None,
        Some(Decorations::Client { tiling }) => Some(Frame {
            metrics: client_metrics(style),
            system_controls: false,
            tiling,
        }),
        None => Some(Frame {
            metrics: drawn(style, desktop)?,
            system_controls: system_frame(style, desktop),
            tiling: Tiling::default(),
        }),
    }
}

#[derive(Clone, Copy, Debug)]
#[cfg_attr(test, derive(Default))]
pub(super) struct WindowState {
    pub active: bool,
    pub maximized: bool,
    tiling: Tiling,
}

/// How a caption button is being touched: itself, or the group it's in,
/// which shows Aqua's symbols.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Press {
    pub hovered: bool,
    pub pressed: bool,
    pub group: bool,
}

pub(super) fn native_linux(window: &Window) -> bool {
    cfg!(target_os = "linux") && raw_window_handle::HasWindowHandle::window_handle(window).is_ok()
}

pub(super) fn content_radius(skin: Skin, window: &Window) -> Pixels {
    let linux = native_linux(window).then(|| window.window_decorations());
    let Some(frame) = effective(skin.scheme.style, desktop(), linux) else {
        return px(0.);
    };
    corners(skin, WindowState::of(window, frame.tiling)).bottom_left
}

impl WindowState {
    fn of(window: &Window, tiling: Tiling) -> Self {
        Self::from_platform(window, tiling, window.is_maximized())
    }

    fn from_platform(window: &Window, tiling: Tiling, maximized: bool) -> Self {
        Self {
            active: window.is_window_active(),
            maximized: maximized || window.is_fullscreen(),
            tiling,
        }
    }
}

fn available_controls(window: &Window, mut controls: WindowControls) -> WindowControls {
    controls.minimize &= window.is_minimizable();
    // In fullscreen the restore action exits fullscreen instead of zooming.
    controls.maximize = window.is_fullscreen() || (controls.maximize && window.is_resizable());
    controls
}

pub(super) fn corners(skin: Skin, state: WindowState) -> Corners<Pixels> {
    if state.maximized || state.tiling.is_tiled() {
        return Corners::default();
    }
    let family = skin.scheme.style.family();
    let scale = skin.scheme.roundness.clamp(0., 2.);
    let radius = match family {
        Family::Modern | Family::Retro => 0.,
        Family::Gel => 5.,
        Family::Luna | Family::Fluent => 8.,
        Family::Glass => 6.,
        Family::Liquid => 26.,
        Family::Adwaita => 15.,
        Family::Breeze => 4.,
    };
    let top = px((radius * scale).round());
    let bottom = if matches!(family, Family::Gel | Family::Luna | Family::Glass) {
        px(0.)
    } else {
        top
    };
    Corners {
        top_left: top,
        top_right: top,
        bottom_left: bottom,
        bottom_right: bottom,
    }
}

/// The title and content use the same coordinates as the resize handles.
pub(super) fn content_bounds(style: Style, window: &Window) -> Rect {
    let full = Rect::new(point(px(0.), px(0.)), window.viewport_size());
    let linux = native_linux(window).then(|| window.window_decorations());
    let Some(frame) = effective(style, desktop(), linux) else {
        return full;
    };
    let state = WindowState::of(window, frame.tiling);
    layout(frame.metrics, full, state.maximized).1
}

fn layout(metrics: Metrics, full: Rect, maximized: bool) -> (Rect, Rect) {
    let (side, top) = if maximized {
        (px(0.), px(0.))
    } else {
        (px(metrics.side), px(metrics.top))
    };
    let bar = Rect::new(
        full.origin + point(side, top),
        size(full.size.width - side * 2., px(metrics.title)),
    );
    let inner = Rect::from_corners(
        point(bar.left(), bar.bottom() + px(metrics.below)),
        full.bottom_right() - point(side, side),
    );
    (bar, inner)
}

fn captions(family: Family, bar: Rect) -> Vec<(Caption, Rect)> {
    use Caption::{Close, Maximize, Minimize};
    let left = f32::from(bar.left());
    let right = f32::from(bar.right());
    let top = f32::from(bar.top());
    let middle = f32::from(bar.center().y);
    let right_buttons = [Minimize, Maximize, Close];
    let spaced = |order: [Caption; 3], x: f32, y: f32, width: f32, height: f32, pitch: f32| {
        order
            .into_iter()
            .enumerate()
            .map(|(i, c)| (c, rect(x + i as f32 * pitch, y, width, height)))
            .collect()
    };
    match family {
        Family::Retro => vec![
            (Minimize, rect(right - 52., top + 2., 16., 14.)),
            (Maximize, rect(right - 36., top + 2., 16., 14.)),
            (Close, rect(right - 18., top + 2., 16., 14.)),
        ],
        Family::Luna => spaced(right_buttons, right - 69., top + 6., 21., 21., 23.),
        Family::Glass => {
            let edge = if left < 0.5 { right - 3. } else { right };
            vec![
                (Minimize, rect(edge - 101., top + 1., 27., 18.)),
                (Maximize, rect(edge - 73., top + 1., 26., 18.)),
                (Close, rect(edge - 46., top + 1., 46., 18.)),
            ]
        }
        Family::Gel => spaced(
            [Close, Minimize, Maximize],
            left + 8.,
            middle - 7.,
            14.,
            14.,
            21.,
        ),
        Family::Liquid => spaced(
            [Close, Minimize, Maximize],
            left + 17.,
            middle - 9.,
            18.,
            18.,
            23.,
        ),
        Family::Modern | Family::Fluent => spaced(right_buttons, right - 138., top, 46., 32., 46.),
        Family::Breeze => spaced(right_buttons, right - 74., middle - 11., 22., 22., 24.),
        Family::Adwaita => vec![(Close, rect(right - 35., middle - 12., 24., 24.))],
    }
}

fn retro_title(palette: Palette, active: bool) -> (Hsla, Hsla) {
    let bar = palette.bar;
    if active {
        // Windows 98's navy fades to its light blue; another colour
        // fades to a lighter self.
        let end = if bar == rgb(0x000080) {
            rgb(0x1084d0)
        } else {
            lerp(bar, Hsla::white(), 0.45)
        };
        (bar, end)
    } else {
        let dim = lerp(palette.canvas, palette.ink, 0.35);
        (dim, lerp(dim, palette.canvas, 0.6))
    }
}

/// The app owns the contents. Only the glass frame leaves the enclosing
/// desktop visible behind it. The sidebar continues into unified headers.
pub fn wrap(
    body: AnyElement,
    skin: Skin,
    sidebar_width: f32,
    window: &mut Window,
    native_linux: bool,
    backdrop: Option<AnyElement>,
    title_splitter: Option<gpui::Stateful<Div>>,
) -> Div {
    let style = skin.scheme.style;
    let family = style.family();
    let p = skin.palette;
    let mut outer = div()
        .relative()
        .size_full()
        .overflow_hidden()
        .font_family(theme::font_family(skin.scheme))
        .text_color(p.ink);
    let linux = native_linux.then(|| window.window_decorations());
    if native_linux {
        // The resize strips are inside the visible border. GPUI subtracts
        // only invisible margins (such as shadows) from window geometry.
        window.set_client_inset(px(0.));
    }
    let Some(Frame {
        metrics,
        system_controls,
        tiling,
    }) = effective(style, desktop(), linux)
    else {
        window.set_client_corner_radii(Corners::default());
        return outer.bg(p.canvas).child(body);
    };
    let state = WindowState::of(window, tiling);
    let full = Rect::new(point(px(0.), px(0.)), window.viewport_size());
    let (bar, inner) = layout(metrics, full, state.maximized);
    let radius = corners(skin, state);
    window.set_client_corner_radii(radius);

    if family == Family::Glass {
        outer = outer.children(super::aero::backdrop(
            backdrop,
            crate::backdrop::can_blur(),
            p.dark,
            radius,
        ));
    }
    outer = outer.child(art(move |bounds, w| {
        let (bar, inner) = layout(metrics, bounds, state.maximized);
        match family {
            Family::Glass => super::aero::paint_frame(w, bounds, inner, p.glass, state, radius),
            Family::Luna => super::luna::paint_frame(w, bounds, bar, skin, state, radius),
            Family::Retro => {
                w.paint_quad(fill(bounds, p.canvas));
                if !state.maximized {
                    retro_edge(w, bounds, p.canvas, false);
                }
                let (from, to) = retro_title(p, state.active);
                w.paint_quad(fill(bar, shade::across(from, to)));
            }
            Family::Gel => {
                let (top, bottom, line) = match (p.dark, state.active) {
                    (true, _) => (gray(0x4a), gray(0x2e), Hsla::black()),
                    (false, true) => (gray(0xe8), gray(0xca), gray(0x8c)),
                    (false, false) => (gray(0xf2), gray(0xe0), gray(0xa8)),
                };
                w.paint_quad(fill(bounds, p.canvas).corner_radii(radius));
                w.paint_quad(fill(bar, shade::gradient(top, bottom)).corner_radii(radius));
                let mut strip = bar;
                strip.size.height = px(1.);
                strip.origin.x += radius.top_left;
                strip.size.width -= radius.top_left * 2.;
                w.paint_quad(fill(
                    strip,
                    Hsla::white().opacity(if p.dark { 0.12 } else { 0.78 }),
                ));
                strip.origin.y = bar.bottom() - px(1.);
                w.paint_quad(fill(strip, line));
            }
            Family::Breeze => {
                let color = super::breeze::header(&p, state.active);
                let corners = Corners {
                    top_left: radius.top_left,
                    top_right: radius.top_right,
                    ..Default::default()
                };
                w.paint_quad(fill(bounds, p.canvas).corner_radii(radius));
                let mut band = bounds;
                band.size.height = bar.size.height;
                w.paint_quad(fill(band, color).corner_radii(corners));
                band.origin.y = bar.bottom() - px(1.);
                band.size.height = px(1.);
                w.paint_quad(fill(band, lerp(color, p.ink, 0.12)));
            }
            _ => w.paint_quad(fill(bounds, p.canvas).corner_radii(radius)),
        }
    }));

    if seamless_title_bar(style) && sidebar_width > 0. {
        outer = outer.child(
            skin.sidebar()
                .absolute()
                .left(bar.left())
                .top(bar.top())
                .w(px(sidebar_width).min(bar.size.width))
                .h(bar.size.height)
                .rounded_tl(radius.top_left),
        );
    }
    let mut content = placed(inner)
        .overflow_hidden()
        .rounded_bl(radius.bottom_left)
        .rounded_br(radius.bottom_right);
    content = if family == Family::Glass && p.dark {
        content.bg(shade::gradient(p.tone(rgb(0x26292d)), p.canvas))
    } else {
        content.bg(p.canvas)
    };
    let controls = if native_linux {
        window.window_controls()
    } else {
        WindowControls::default()
    };
    let controls = available_controls(window, controls);
    outer = outer.child(content.child(body)).child(title_bar(
        bar,
        skin,
        state,
        controls,
        native_linux,
        Window::start_window_move,
        Window::show_window_menu,
    ));
    // A seamless header extends the divider through the drag region.
    // The native window's outer resize handles still take precedence.
    if let Some(splitter) = title_splitter {
        outer = outer.child(
            splitter
                .absolute()
                .occlude()
                .left(
                    bar.left() + px(sidebar_width)
                        - super::widgets::unit(4.).to_pixels(window.rem_size()),
                )
                .top(bar.top())
                .h(inner.top() - bar.top()),
        );
    }
    if system_controls {
        return outer;
    }
    if !state.maximized {
        let edge = match family {
            Family::Gel => Some(if p.dark { Hsla::black() } else { gray(0x7c) }),
            Family::Breeze => Some(lerp(p.canvas, p.ink, if p.dark { 0.2 } else { 0.3 })),
            Family::Adwaita => Some(if p.dark {
                Hsla::white().opacity(0.07)
            } else {
                Hsla::black().opacity(0.16)
            }),
            Family::Fluent if state.active => Some(p.strong_line),
            Family::Modern | Family::Fluent | Family::Liquid => Some(p.line),
            _ => None,
        };
        if let Some(edge) = edge {
            outer = outer.child(art(move |b, w| frame(w, b, radius, 1., edge)));
        }
    }
    if !state.maximized && window.is_resizable() {
        for (edge, area) in handles(full, metrics.side.max(5.), tiling) {
            outer = outer.child(placed(area).occlude().cursor(cursor(edge)).on_mouse_down(
                MouseButton::Left,
                move |_, window, cx| {
                    cx.stop_propagation();
                    window.start_window_resize(edge);
                },
            ));
        }
    }
    // Caption hitboxes come last, so their outer pixels win over the
    // resize strip even on the edge-to-edge Windows 11 buttons.
    let mut buttons = captions(family, bar);
    buttons.retain(|(caption, _)| caption.supported(controls));
    let group = buttons
        .iter()
        .map(|(_, b)| *b)
        .reduce(|a, b| a.union(&b))
        .unwrap_or_default();
    for (caption, bounds) in buttons {
        let label = caption.label(state.maximized);
        outer = outer.child(
            placed(bounds)
                .id(("window-control", caption as usize))
                .role(Role::Button)
                .debug_selector(|| label.to_owned())
                .aria_label(label)
                .occlude()
                .child(caption_art(caption, group, skin, state))
                .on_click(move |event, w, cx| {
                    if !event.standard_click() {
                        return;
                    }
                    cx.stop_propagation();
                    match caption {
                        Caption::Minimize => w.dispatch_action(Box::new(super::MinimizeWindow), cx),
                        Caption::Maximize => zoom(w, cx),
                        Caption::Close => crate::ui::request_close(w, cx),
                    }
                }),
        );
    }
    outer
}

fn placed(b: Rect) -> Div {
    div()
        .absolute()
        .left(b.left())
        .top(b.top())
        .w(b.size.width)
        .h(b.size.height)
}

fn zoom(w: &mut Window, cx: &mut gpui::App) {
    if w.is_fullscreen() {
        w.toggle_fullscreen();
    } else {
        w.dispatch_action(Box::new(super::MaximizeWindow), cx);
    }
}

/// Hold a press across repaints until release or the native grab.
fn press_state<T: Default + 'static>(w: &mut Window, id: &'static str) -> Rc<Cell<T>> {
    w.with_global_id(id.into(), |id, w| {
        w.with_element_state(id, |previous: Option<Rc<Cell<T>>>, _| {
            let held = previous.unwrap_or_default();
            (held.clone(), held)
        })
    })
}

/// The compositor takes the pointer grab when a move starts. Wait for
/// motion so a first click can still be followed by a double click.
fn linux_drag(can_zoom: bool, start_move: impl Fn(&Window) + 'static) -> impl gpui::IntoElement {
    canvas(
        |b, w, _| w.insert_hitbox(b, HitboxBehavior::Normal),
        move |_, hitbox, w, _| {
            let start = press_state::<Option<gpui::Point<Pixels>>>(w, "title-drag");
            let down = start.clone();
            w.on_mouse_event(move |event: &MouseDownEvent, phase, w, cx| {
                if phase.capture() {
                    down.set(None);
                } else if event.button == MouseButton::Left && hitbox.is_hovered(w) {
                    cx.stop_propagation();
                    if event.click_count == 2 && can_zoom {
                        zoom(w, cx);
                    } else if !w.is_fullscreen() {
                        down.set(Some(event.position));
                    }
                }
            });
            let up = start.clone();
            w.on_mouse_event(move |_: &MouseUpEvent, phase, _, _| {
                if phase.capture() {
                    up.set(None);
                }
            });
            w.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, w, cx| {
                if phase.capture()
                    && event.dragging()
                    && start
                        .get()
                        .is_some_and(|p| (event.position - p).magnitude() > 2.)
                {
                    start.set(None);
                    cx.stop_propagation();
                    start_move(w);
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn title_bar(
    bar: Rect,
    skin: Skin,
    state: WindowState,
    controls: WindowControls,
    native_linux: bool,
    start_move: impl Fn(&Window) + 'static,
    show_menu: impl Fn(&Window, gpui::Point<Pixels>) + 'static,
) -> Div {
    let p = skin.palette;
    let family = skin.scheme.style.family();
    let mut title = placed(bar)
        .flex()
        .items_center()
        .whitespace_nowrap()
        .window_control_area(WindowControlArea::Drag);
    if native_linux {
        title = title.child(linux_drag(controls.maximize, start_move));
    } else {
        title = title.on_mouse_down(MouseButton::Left, move |event, w, cx| {
            cx.stop_propagation();
            if event.click_count == 2 {
                if controls.maximize {
                    zoom(w, cx);
                }
            } else {
                start_move(w);
            }
        });
    }
    if controls.window_menu {
        title = title.on_mouse_down(MouseButton::Right, move |event, w, cx| {
            cx.stop_propagation();
            show_menu(w, event.position);
        });
    }
    let ink = if state.active { p.ink } else { p.muted };
    let (font_size, color, bold, centered, icon) = match family {
        Family::Liquid => return title,
        Family::Modern => (13., ink, false, true, false),
        Family::Retro => (
            12.,
            if state.active {
                ink_on(p.bar)
            } else {
                lerp(p.canvas, Hsla::white(), 0.6)
            },
            true,
            false,
            true,
        ),
        Family::Luna => (15., Hsla::white(), true, false, true),
        Family::Glass => (
            12.5,
            if p.dark { Hsla::white() } else { Hsla::black() },
            false,
            false,
            true,
        ),
        Family::Fluent => (12., ink, false, false, true),
        Family::Breeze => (12.5, ink, false, true, true),
        Family::Gel => (13., ink, false, true, false),
        Family::Adwaita => (14., ink, true, true, false),
    };
    if centered {
        title = title.justify_center();
    }
    if bold {
        title = title.font_weight(FontWeight::BOLD);
    }
    static TREBUCHET: std::sync::LazyLock<bool> = std::sync::LazyLock::new(trebuchet_installed);
    if family == Family::Luna
        && skin.scheme.typeface == crate::settings::Typeface::Style
        && *TREBUCHET
    {
        title = title.font_family("Trebuchet MS");
    }
    if icon {
        let inset = match family {
            Family::Fluent => 12.,
            Family::Breeze => 6.,
            Family::Glass if !state.maximized => -2.,
            _ => 4.,
        };
        let logo = if matches!(family, Family::Luna | Family::Retro) {
            classic_package()
        } else {
            let hue = if p.dark && p.tint != rgb(0x2f68d8) {
                p.bright
            } else {
                p.tint
            };
            theme::logo(hue, 16.)
        };
        title = if centered {
            title.child(
                logo.absolute()
                    .left(px(inset))
                    .top((bar.size.height - px(16.)) * 0.5),
            )
        } else {
            title.child(logo.ml(px(inset)).mr(px(5.)))
        };
    }
    let mut text = div()
        .relative()
        .text_size(px(font_size))
        .line_height(px(font_size + 3.))
        .text_color(color);
    if family == Family::Glass {
        let glow = if p.dark {
            Hsla::black().opacity(0.6)
        } else {
            Hsla::white().opacity(0.9)
        };
        text = text
            .rounded_full()
            .bg(glow.opacity(0.55))
            .shadow(vec![BoxShadow::new(px(0.), px(0.), glow)
                .spread_radius(px(3.))
                .blur_radius(px(12.))]);
    }
    if family == Family::Luna || (family == Family::Gel && !p.dark) {
        let (dx, shadow) = if family == Family::Luna {
            (1., rgb(0x0f1089).opacity(0.85))
        } else {
            (0., Hsla::white().opacity(0.63))
        };
        text = text.child(
            div()
                .absolute()
                .left(px(dx))
                .top(px(1.))
                .text_color(shadow)
                .child("PkgDeck"),
        );
    }
    title.child(text.child("PkgDeck"))
}

/// The 16 px Windows caption uses a small parcel. Its silhouette separates
/// the three lit faces from the title bar, even when that bar is blue.
fn classic_package() -> Div {
    div().size(px(16.)).flex_none().child(art(|b, w| {
        fn face<const N: usize>(
            w: &mut Window,
            bounds: Rect,
            points: [(f32, f32); N],
            color: impl Into<gpui::Background>,
        ) {
            let mut path = gpui::PathBuilder::fill();
            path.add_polygon(
                &points.map(|(x, y)| bounds.origin + point(px(x), px(y))),
                true,
            );
            shade::paint(w, path, color);
        }
        face(
            w,
            b,
            [
                (8., 0.),
                (15., 3.75),
                (15., 12.25),
                (8., 16.),
                (1., 12.25),
                (1., 3.75),
            ],
            rgb(0x051747),
        );
        face(
            w,
            b,
            [(8., 1.), (14., 4.2), (8., 7.4), (2., 4.2)],
            Hsla::white(),
        );
        face(
            w,
            b,
            [(2., 4.2), (8., 7.4), (8., 14.9), (2., 11.7)],
            shade::gradient(rgb(0x84bafb), rgb(0x4593ef)),
        );
        face(
            w,
            b,
            [(8., 7.4), (14., 4.2), (14., 11.7), (8., 14.9)],
            shade::gradient(rgb(0xd9faff), rgb(0x92d0ff)),
        );
        // The tape crosses the lid and folds down the right face.
        face(
            w,
            b,
            [(4., 3.1), (6., 2.), (12., 5.25), (10., 6.35)],
            rgb(0xaacdff),
        );
        face(
            w,
            b,
            [(10., 6.35), (12., 5.25), (12., 8.9), (10., 10.)],
            rgb(0x5596d6),
        );
    }))
}

fn trebuchet_installed() -> bool {
    [
        "/usr/share/fonts/truetype/msttcorefonts/trebucbd.ttf",
        "/usr/share/fonts/truetype/msttcorefonts/Trebuchet_MS_Bold.ttf",
        "/usr/share/fonts/msttcore/trebucbd.ttf",
        "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf",
    ]
    .iter()
    .any(|p| std::path::Path::new(p).is_file())
}

/// A GPUI button handles clicks, including keyboard activation. Only
/// the painted face needs to track a press that leaves the hitbox.
fn caption_art(
    caption: Caption,
    group: Rect,
    skin: Skin,
    state: WindowState,
) -> impl gpui::IntoElement {
    canvas(
        |b, w, _| w.insert_hitbox(b, HitboxBehavior::Normal),
        move |b, hitbox, w, _| {
            let hovered = hitbox.is_hovered(w);
            let held = press_state::<bool>(w, "caption-press");
            let press = Press {
                hovered,
                pressed: hovered && held.get(),
                group: group.contains(&w.mouse_position()),
            };
            // GPUI suspends on_hover during a press. Track boundary crossings
            // even while dragging, including the shared Aqua button group.
            let face = hitbox.clone();
            w.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, w, _| {
                if phase.capture()
                    && (face.is_hovered(w) != hovered
                        || group.contains(&event.position) != press.group)
                {
                    w.refresh();
                }
            });
            let down = held.clone();
            w.on_mouse_event(move |event: &MouseDownEvent, phase, w, _| {
                if phase.bubble() && event.button == MouseButton::Left && hitbox.is_hovered(w) {
                    down.set(true);
                    w.refresh();
                }
            });
            w.on_mouse_event(move |event: &MouseUpEvent, phase, w, _| {
                if phase.capture() && event.button == MouseButton::Left && held.replace(false) {
                    w.refresh();
                }
            });
            let p = skin.palette;
            match skin.scheme.style.family() {
                Family::Adwaita => super::adwaita::paint(w, b, press, p, state.active),
                Family::Breeze => super::breeze::paint(w, b, caption, press, state, p),
                Family::Modern | Family::Fluent => {
                    super::fluent::paint(w, b, caption, press, state, skin)
                }
                Family::Gel => super::gel::paint(w, b, caption, press, state),
                Family::Liquid => super::liquid::paint(w, b, caption, press, state, p.dark),
                Family::Glass => super::aero::paint(w, b, caption, press, state),
                Family::Luna => super::luna::paint(w, b, caption, press, state, skin),
                Family::Retro => {
                    w.paint_quad(fill(b, p.canvas));
                    retro_edge(w, b, p.canvas, press.pressed);
                    let mut face = b;
                    if press.pressed {
                        face.origin += point(px(1.), px(1.));
                    }
                    windows_glyph(w, face, caption, state.maximized, p.ink, false);
                }
            }
        },
    )
    .size_full()
}

pub(super) fn windows_glyph(
    w: &mut Window,
    b: Rect,
    c: Caption,
    maximized: bool,
    ink: Hsla,
    xp: bool,
) {
    let at = |x, y, width, height| {
        rect(
            f32::from(b.left()) + x,
            f32::from(b.top()) + y,
            width,
            height,
        )
    };
    let draw_box = |w: &mut Window, area: Rect, thick: f32| {
        frame(w, area, px(0.), 1., ink);
        let mut top = area;
        top.size.height = px(thick);
        w.paint_quad(fill(top, ink));
    };
    match c {
        Caption::Minimize => w.paint_quad(fill(
            if xp {
                at(5., 13., 7., 3.)
            } else {
                at(4., 9., 6., 2.)
            },
            ink,
        )),
        Caption::Maximize if maximized => {
            let (back, front) = if xp {
                (at(8., 4., 8., 8.), at(5., 8., 8., 8.))
            } else {
                (at(5., 2., 6., 6.), at(3., 5., 6., 6.))
            };
            let mut top = back;
            top.size.height = front.top() - back.top();
            let mut right = back;
            right.origin.x = front.right();
            right.size.width = back.right() - front.right();
            for bounds in [top, right] {
                w.with_content_mask(Some(gpui::ContentMask { bounds }), |w| {
                    draw_box(w, back, 2.)
                });
            }
            draw_box(w, front, 2.);
        }
        Caption::Maximize if xp => draw_box(w, at(5., 5., 11., 11.), 3.),
        Caption::Maximize => draw_box(w, at(3., 2., 9., 9.), 2.),
        Caption::Close if xp => shade::cross(w, b, 4.9, 2.4, ink),
        Caption::Close => {
            for y in 0..7 {
                let x = y.min(6 - y);
                for x in [x, 6 - x] {
                    w.paint_quad(fill(at(4. + x as f32, 3. + y as f32, 2., 1.), ink));
                }
            }
        }
    }
}

/// The L-shaped corners extend along both edges without taking a
/// square out of the app. Caption hitboxes are above all these strips.
fn handles(full: Rect, reach: f32, tiled: Tiling) -> Vec<(ResizeEdge, Rect)> {
    use ResizeEdge::*;
    let (x, y) = (f32::from(full.left()), f32::from(full.top()));
    let (width, height) = (f32::from(full.size.width), f32::from(full.size.height));
    let r = reach.min(width / 6.).min(height / 6.);
    let c = r * 3.;
    let (end, bottom) = (x + width, y + height);
    // A free edge continues to the end where it meets a tiled edge.
    let left = if tiled.left { 0. } else { c };
    let right = if tiled.right { 0. } else { c };
    let top = if tiled.top { 0. } else { c };
    let base = if tiled.bottom { 0. } else { c };
    let mut areas = Vec::with_capacity(12);
    for (edge, row, fixed, first, last) in [
        (Top, y, tiled.top, TopLeft, TopRight),
        (Bottom, bottom - r, tiled.bottom, BottomLeft, BottomRight),
    ] {
        if !fixed {
            areas.push((edge, rect(x + left, row, width - left - right, r)));
            if !tiled.left {
                areas.push((first, rect(x, row, c, r)));
            }
            if !tiled.right {
                areas.push((last, rect(end - c, row, c, r)));
            }
        }
    }
    for (edge, column, fixed, first, last) in [
        (Left, x, tiled.left, TopLeft, BottomLeft),
        (Right, end - r, tiled.right, TopRight, BottomRight),
    ] {
        if !fixed {
            areas.push((edge, rect(column, y + top, r, height - top - base)));
            if !tiled.top {
                areas.push((first, rect(column, y + r, r, c - r)));
            }
            if !tiled.bottom {
                areas.push((last, rect(column, bottom - c, r, c - r)));
            }
        }
    }
    areas
}

fn cursor(edge: ResizeEdge) -> CursorStyle {
    use ResizeEdge::*;
    match edge {
        Top | Bottom => CursorStyle::ResizeUpDown,
        Left | Right => CursorStyle::ResizeLeftRight,
        TopLeft | BottomRight => CursorStyle::ResizeUpLeftDownRight,
        TopRight | BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, IntoElement, Modifiers, TestAppContext, VisualTestContext};

    mod input;
    mod paint;

    struct Sample(Skin);

    impl gpui::Render for Sample {
        fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let skin = self.0;
            let p = skin.palette;
            let mut body = div().size_full().flex().flex_col();
            for element in [
                skin.header(),
                skin.panel(),
                skin.button(false),
                skin.button(true),
                skin.field(false),
                skin.field(true),
                skin.sidebar(),
                skin.selection(),
            ] {
                body = body.child(element.w(px(170.)).h(px(30.)));
            }
            let icons = super::super::icons::NAMES
                .iter()
                .map(|name| theme::icon(name, 18., p.ink, skin.scheme.style));
            body = body.child(div().flex().flex_wrap().children(icons));
            wrap(
                body.into_any_element(),
                skin,
                170.,
                window,
                false,
                None,
                None,
            )
        }
    }

    fn sample(style: Style, dark: bool) -> Sample {
        let scheme = theme::Scheme {
            style,
            ..Default::default()
        };
        Sample(Skin {
            scheme,
            palette: Palette::of(scheme, dark),
        })
    }

    #[test]
    fn linux_negotiation_overrides_requests_but_preserves_client_styles() {
        let tiling = Tiling {
            left: true,
            ..Default::default()
        };
        for desktop in [Desktop::Gnome, Desktop::Kde, Desktop::Other] {
            for style in Style::ALL {
                assert_eq!(effective(style, desktop, Some(Decorations::Server)), None);
                let frame = effective(style, desktop, Some(Decorations::Client { tiling }))
                    .expect("client title bar");
                assert!(!frame.system_controls);
                assert_eq!(frame.tiling, tiling);
                if let Some(expected) = metrics(style) {
                    assert_eq!(frame.metrics, expected);
                }
                assert_eq!(
                    effective(style, desktop, None).map(|f| f.metrics),
                    drawn(style, desktop)
                );
            }
        }
        let mac = effective(Style::Liquid, Desktop::Mac, None).expect("unified header");
        assert!(mac.system_controls);
        assert_eq!(Some(mac.metrics), metrics(Style::Liquid));
    }

    #[test]
    fn only_supported_window_actions_get_buttons() {
        for minimize in [true, false] {
            for maximize in [true, false] {
                let controls = WindowControls {
                    minimize,
                    maximize,
                    ..Default::default()
                };
                assert!(Caption::Close.supported(controls));
                assert_eq!(Caption::Minimize.supported(controls), minimize);
                assert_eq!(Caption::Maximize.supported(controls), maximize);
            }
        }
    }

    #[gpui::test]
    fn only_a_title_drag_starts_a_native_move_and_only_once(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        struct Title(Rc<Cell<usize>>);
        impl gpui::Render for Title {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let grabs = self.0.clone();
                div().size_full().child(
                    placed(rect(0., 0., 120., 32.))
                        .child(linux_drag(false, move |_| grabs.set(grabs.get() + 1))),
                )
            }
        }
        let grabs = Rc::new(Cell::new(0));
        let (_, cx) = cx.add_window_view(|_, _| Title(grabs.clone()));
        let at = |x| point(px(x), px(16.));
        let left = MouseButton::Left;
        let keys = Modifiers::default();
        cx.simulate_mouse_down(at(50.), MouseButton::Right, keys);
        cx.simulate_mouse_move(at(60.), MouseButton::Right, keys);
        cx.simulate_mouse_up(at(60.), MouseButton::Right, keys);
        cx.simulate_mouse_down(at(50.), left, keys);
        cx.simulate_mouse_move(at(60.), None, keys);
        cx.simulate_mouse_up(at(60.), left, keys);
        cx.simulate_mouse_down(at(160.), left, keys);
        cx.simulate_mouse_move(at(50.), left, keys);
        cx.simulate_mouse_up(at(50.), left, keys);
        cx.simulate_mouse_down(at(50.), left, keys);
        cx.simulate_mouse_move(at(52.), left, keys);
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        assert_eq!(grabs.get(), 0);
        cx.simulate_mouse_move(at(53.), left, keys);
        cx.simulate_mouse_move(at(60.), left, keys);
        assert_eq!(grabs.get(), 1);
        cx.simulate_mouse_up(at(60.), left, keys);
        cx.update(|w, _| {
            w.toggle_fullscreen();
            w.refresh();
        });
        cx.run_until_parked();
        cx.simulate_mouse_down(at(50.), left, keys);
        cx.simulate_mouse_move(at(60.), left, keys);
        cx.simulate_mouse_up(at(60.), left, keys);
        assert_eq!(grabs.get(), 1);
    }

    #[gpui::test]
    fn preview_content_follows_the_bottom_corners_until_fullscreen(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let cx = cx.add_empty_window();
        cx.update(|w, _| {
            // The test window reports server decorations but has no native handle.
            assert!(!native_linux(w));
            let mut skin = sample(Style::Adwaita, false).0;
            for (roundness, radius) in [(-1., 0.), (0.5, 8.), (1.5, 23.), (3., 30.)] {
                skin.scheme.roundness = roundness;
                assert_eq!(content_radius(skin, w), px(radius));
            }
            assert_eq!(content_radius(sample(Style::Aqua, false).0, w), px(0.));
            w.toggle_fullscreen();
            assert_eq!(content_radius(skin, w), px(0.));
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn an_x11_server_frame_keeps_the_content_square() {
        use std::io::{BufRead, BufReader};
        use std::process::{Child, Command, Stdio};

        // GPUI consumes process-wide display settings at startup.
        if !crate::platform::private_events(
            "ui::frame::tests::an_x11_server_frame_keeps_the_content_square",
        ) {
            return;
        }
        struct Server(Child);
        impl Drop for Server {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut server = Server(
            Command::new("Xvfb")
                .args(["-displayfd", "1", "-nolisten", "tcp"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("start private X server"),
        );
        let mut number = String::new();
        BufReader::new(server.0.stdout.take().expect("display pipe"))
            .read_line(&mut number)
            .expect("read display number");
        let number: u32 = number.trim().parse().expect("Xvfb display number");
        let display = gpui::GraphicalEnvironment {
            x11_display: Some(format!(":{number}").into()),
            ..Default::default()
        };
        let radius = Rc::new(Cell::new(None));
        let observed = radius.clone();
        gpui_platform::linux(gpui::WindowingModes::X11)
            .with_windowing(gpui::WindowingRequest::Windowed(display))
            .run(move |cx| {
                cx.spawn(async move |cx| {
                    cx.open_window(Default::default(), move |w, cx| {
                        assert_eq!(w.window_decorations(), Decorations::Server);
                        observed.set(Some(content_radius(sample(Style::Adwaita, false).0, w)));
                        cx.new(|_| gpui::Empty)
                    })
                    .await
                    .expect("open X11 window");
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        assert_eq!(radius.get(), Some(px(0.)));
    }

    struct LinuxWindow(Style);

    impl gpui::Render for LinuxWindow {
        fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let body = div().size_full().bg(rgb(0x123456)).into_any_element();
            wrap(body, sample(self.0, false).0, 0., w, true, None, None)
        }
    }

    fn client_frame(cx: &mut VisualTestContext, tiling: Tiling) {
        let handle = cx.update(|w, _| w.window_handle());
        cx.simulate_window_decorations_change(handle, Decorations::Client { tiling });
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
    }

    fn captures_press(cx: &mut VisualTestContext, x: f32, y: f32, button: MouseButton) -> bool {
        let position = point(px(x), px(y));
        let captured = captures_down(cx, position, button, 1);
        cx.simulate_mouse_up(position, button, Modifiers::default());
        captured
    }

    fn captures_down(
        cx: &mut VisualTestContext,
        position: gpui::Point<Pixels>,
        button: MouseButton,
        click_count: usize,
    ) -> bool {
        let down = MouseDownEvent {
            position,
            button,
            modifiers: Modifiers::default(),
            click_count,
            first_mouse: false,
        };
        let result =
            cx.update(|w, app| w.dispatch_event(gpui::PlatformInput::MouseDown(down), app));
        !result.propagate
    }

    // GPUI's test platform does not resize. A resize press must still stop
    // before it reaches the application. Test the side away from the title.
    fn captures_left_edge(cx: &mut VisualTestContext, x: f32) -> bool {
        captures_press(cx, x, 100., MouseButton::Left)
    }

    #[test]
    fn fluent_places_the_title_after_the_logo_and_breeze_centers_it() {
        for style in [Style::Fluent, Style::Breeze] {
            let skin = sample(style, false).0;
            shade::render_control(
                move || {
                    div().underline().child(title_bar(
                        rect(0., 0., 96., 24.),
                        skin,
                        WindowState::default(),
                        WindowControls::default(),
                        false,
                        Window::start_window_move,
                        Window::show_window_menu,
                    ))
                },
                |w| {
                    let lines = w.painted_underlines();
                    assert_eq!(lines.len(), 1);
                    assert_eq!(lines[0].color, skin.palette.muted);
                    let label = lines[0].bounds;
                    if style == Style::Fluent {
                        // 12 px inset, 16 px logo and 5 px gap.
                        assert_eq!(label.left(), px(33.).scale(w.scale_factor()));
                    } else {
                        // GPUI snaps the underline origin and width to device pixels.
                        assert!((label.center().x.0 - 48. * w.scale_factor()).abs() <= 1.);
                    }
                },
            );
        }
    }

    #[gpui::test]
    fn luna_respects_the_selected_font_and_a_disabled_window_menu(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        struct Title;
        impl gpui::Render for Title {
            fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let controls = WindowControls {
                    window_menu: false,
                    ..Default::default()
                };
                let state = WindowState::of(w, Tiling::default());
                let bar = |skin| {
                    title_bar(
                        rect(0., 0., 400., 30.),
                        skin,
                        state,
                        controls,
                        true,
                        Window::start_window_move,
                        Window::show_window_menu,
                    )
                };
                let mut skin = sample(Style::Luna, false).0;
                let installed = [
                    "/usr/share/fonts/truetype/msttcorefonts/trebucbd.ttf",
                    "/usr/share/fonts/truetype/msttcorefonts/Trebuchet_MS_Bold.ttf",
                    "/usr/share/fonts/msttcore/trebucbd.ttf",
                    "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf",
                ]
                .iter()
                .any(|path| std::fs::metadata(path).is_ok_and(|file| file.is_file()));
                assert_eq!(
                    bar(skin).text_style().font_family,
                    installed.then(|| gpui::SharedString::from("Trebuchet MS"))
                );
                assert!(bar(sample(Style::Breeze, false).0)
                    .text_style()
                    .font_family
                    .is_none());
                // The title must inherit Inter even on a machine with Trebuchet.
                skin.scheme.typeface = crate::settings::Typeface::Inter;
                let mut title = bar(skin);
                assert!(title.text_style().font_family.is_none());
                div().size_full().font_family("Inter").child(title)
            }
        }
        let (_, cx) = cx.add_window_view(|_, _| Title);
        assert!(captures_press(cx, 100., 16., MouseButton::Left));
        assert!(!captures_press(cx, 100., 16., MouseButton::Right));
    }

    #[gpui::test]
    fn resize_stops_at_the_content_and_yields_to_tiling_and_fullscreen(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Fluent));
        client_frame(cx, Tiling::default());
        assert!(captures_left_edge(cx, 4.));
        assert!(!captures_left_edge(cx, 5.));
        view.write(cx, LinuxWindow(Style::Glass));
        cx.run_until_parked();
        assert!(captures_left_edge(cx, 9.));
        assert!(!captures_left_edge(cx, 10.));
        client_frame(
            cx,
            Tiling {
                left: true,
                ..Default::default()
            },
        );
        assert!(!captures_left_edge(cx, 0.));
        client_frame(cx, Tiling::default());
        cx.update(|w, _| {
            w.toggle_fullscreen();
            w.refresh();
        });
        cx.run_until_parked();
        assert!(!captures_left_edge(cx, 0.));
    }

    #[gpui::test]
    async fn custom_title_double_click_obeys_the_native_resize_capability(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        for resizable in [false, true] {
            let options = gpui::WindowOptions {
                is_resizable: resizable,
                ..Default::default()
            };
            let handle = cx
                .to_async()
                .open_window(options, |_, app| app.new(|_| sample(Style::Fluent, false)))
                .await
                .expect("custom frame");
            let mut display = VisualTestContext::from_window(handle.into(), cx);
            let zoomed = Rc::new(Cell::new(false));
            let called = zoomed.clone();
            let position = display.update(|window, app| {
                app.on_action(move |_: &super::super::MaximizeWindow, _| called.set(true));
                point(window.viewport_size().width * 0.5, px(16.))
            });
            display.simulate_event(MouseDownEvent {
                position,
                button: MouseButton::Left,
                modifiers: Modifiers::default(),
                click_count: 2,
                first_mouse: false,
            });
            display.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
            assert_eq!(zoomed.get(), resizable);
        }
    }

    #[gpui::test]
    async fn fixed_window_omits_resize_and_zoom_but_can_leave_fullscreen(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let options = gpui::WindowOptions {
            is_resizable: false,
            is_minimizable: false,
            ..Default::default()
        };
        let handle = cx
            .to_async()
            .open_window(options, |_, app| app.new(|_| LinuxWindow(Style::Modern)))
            .await
            .expect("fixed window");
        let mut cx = VisualTestContext::from_window(handle.into(), cx);
        cx.simulate_accessibility_activation();
        client_frame(&mut cx, Tiling::default());
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().expect("window controls"));
        assert!(tree.contains("Close window"));
        assert!(!tree.contains("Minimize window"));
        assert!(!tree.contains("Maximize window"));
        assert!(!captures_left_edge(&mut cx, 1.));
        let zoomed = Rc::new(Cell::new(false));
        let called = zoomed.clone();
        cx.update(|_, app| {
            app.on_action(move |_: &super::super::MaximizeWindow, _| called.set(true));
        });
        let position = point(px(100.), px(16.));
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 2,
            modifiers: Modifiers::default(),
            first_mouse: false,
        });
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
        assert!(!zoomed.get());
        let width = cx.update(|w, _| {
            w.toggle_fullscreen();
            w.refresh();
            w.viewport_size().width
        });
        cx.run_until_parked();
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().expect("fullscreen controls"));
        assert!(tree.contains("Restore window"));
        assert!(!tree.contains("Minimize window"));
        cx.simulate_click(point(width - px(69.), px(16.)), Modifiers::default());
        assert!(!cx.update(|w, _| w.is_fullscreen()));
    }

    #[gpui::test]
    fn native_frame_tracks_decoration_changes_and_keeps_buttons_above_resize(
        cx: &mut TestAppContext,
    ) {
        let _session = crate::ui::scene::TestSession::new(cx);
        cx.update(theme::init);
        let (view, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Modern));
        cx.simulate_accessibility_activation();
        let (handle, width) = cx.update(|w, _| (w.window_handle(), w.viewport_size().width));
        client_frame(cx, Tiling::default());
        cx.update(|w, _| {
            let tree = w.debug_a11y_tree_json().expect("accessibility tree");
            for label in ["Minimize window", "Maximize window", "Close window"] {
                assert!(tree.contains(label), "{label}");
            }
            assert_eq!(w.client_inset(), Some(px(0.)));
            let body = w
                .painted_quads()
                .into_iter()
                .find(|q| q.background.as_solid() == Some(rgb(0x123456)))
                .expect("content below Modern's title");
            assert_eq!(body.bounds.top(), px(33.).scale(w.scale_factor()));
        });
        let zooms = Rc::new(Cell::new(0));
        let calls = zooms.clone();
        cx.update(|_, app| {
            app.on_action(move |_: &super::super::MaximizeWindow, _| calls.set(calls.get() + 1));
        });
        cx.simulate_click(point(width - px(70.), px(3.)), Modifiers::default());
        assert_eq!(zooms.get(), 1);
        let position = point(width * 0.5, px(16.));
        // The test platform panics on start_window_move, so the first
        // click also verifies that movement waits for an actual drag.
        cx.simulate_click(position, Modifiers::default());
        assert_eq!(zooms.get(), 1, "the first title click must not zoom");
        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 2,
            modifiers: Modifiers::default(),
            first_mouse: false,
        });
        assert_eq!(zooms.get(), 2);
        cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());

        cx.update(|w, _| {
            w.toggle_fullscreen();
            w.refresh();
        });
        cx.run_until_parked();
        cx.simulate_click(point(width - px(69.), px(3.)), Modifiers::default());
        assert!(!cx.update(|w, _| w.is_fullscreen()));
        assert_eq!(zooms.get(), 2);

        view.write(cx, LinuxWindow(Style::Glass));
        cx.run_until_parked();
        cx.update(|w, _| {
            assert!(w
                .debug_a11y_tree_json()
                .expect("client frame")
                .contains("Close window"));
        });
        cx.simulate_window_decorations_change(handle, Decorations::Server);
        cx.update(|w, _| w.refresh());
        cx.run_until_parked();
        cx.update(|w, _| {
            assert!(!w
                .debug_a11y_tree_json()
                .expect("server frame")
                .contains("Close window"));
            let body = w
                .painted_quads()
                .into_iter()
                .find(|q| q.background.as_solid() == Some(rgb(0x123456)))
                .expect("unframed content");
            assert_eq!(
                body.bounds,
                Rect::new(Default::default(), w.viewport_size()).scale(w.scale_factor())
            );
        });
    }

    #[gpui::test]
    fn retro_minimize_tracks_a_held_press_across_the_button_boundary(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (_, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Retro));
        client_frame(cx, Tiling::default());
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        let width = cx.update(|w, app| {
            app.on_action(move |_: &super::super::MinimizeWindow, _| count.set(count.get() + 1));
            f32::from(w.viewport_size().width)
        });
        let button = point(px(width - 48.), px(13.));
        let outside = point(px(width - 60.), px(13.));
        let keys = Modifiers::default();
        let left = MouseButton::Left;
        let right = MouseButton::Right;
        // A sunken button shifts the black minimize stroke one pixel down and right.
        let stroke = |cx: &mut VisualTestContext, offset: f32| {
            cx.update(|w, _| {
                let bounds =
                    rect(width - 52. + offset, 15. + offset, 6., 2.).scale(w.scale_factor());
                assert!(
                    w.painted_quads().iter().any(|q| {
                        q.bounds == bounds && q.background.as_solid() == Some(Hsla::black())
                    }),
                    "missing minimize stroke at {bounds:?}"
                );
            });
        };
        cx.simulate_mouse_move(button, None, keys);
        stroke(cx, 0.);
        cx.simulate_mouse_down(button, right, keys);
        stroke(cx, 0.);
        cx.simulate_mouse_up(button, right, keys);
        cx.simulate_mouse_down(button, left, keys);
        stroke(cx, 1.);
        cx.simulate_mouse_move(outside, left, keys);
        stroke(cx, 0.);
        cx.simulate_mouse_up(outside, left, keys);
        cx.simulate_mouse_move(button, None, keys);
        stroke(cx, 0.);
        assert_eq!(calls.get(), 0);

        // Releasing another button must neither activate nor lift the face.
        cx.simulate_mouse_down(button, left, keys);
        cx.simulate_mouse_down(button, right, keys);
        cx.simulate_mouse_up(button, right, keys);
        stroke(cx, 1.);
        assert_eq!(calls.get(), 0);
        cx.simulate_mouse_up(outside, left, keys);
        stroke(cx, 0.);
        cx.simulate_click(button, keys);
        assert_eq!(calls.get(), 1);
        stroke(cx, 0.);

        // Re-entry must repaint even if nothing else in the window changes.
        cx.simulate_mouse_move(button, None, keys);
        cx.simulate_mouse_down(button, left, keys);
        cx.simulate_mouse_move(outside, left, keys);
        stroke(cx, 0.);
        cx.simulate_mouse_move(button, left, keys);
        stroke(cx, 1.);
        cx.simulate_mouse_up(button, left, keys);
        assert_eq!(calls.get(), 2);
    }

    #[gpui::test]
    fn restore_shows_two_windows_with_no_strokes_bleeding_through_the_front(
        cx: &mut TestAppContext,
    ) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Retro));
        client_frame(cx, Tiling::default());
        cx.update(|w, _| {
            w.toggle_fullscreen();
            w.refresh();
        });
        cx.run_until_parked();
        for (style, ink, front, back) in [
            (
                Style::Retro,
                Hsla::black(),
                rect(3., 5., 6., 6.),
                rect(5., 2., 6., 6.),
            ),
            (
                Style::Luna,
                Hsla::white(),
                rect(5., 8., 8., 8.),
                rect(8., 4., 8., 8.),
            ),
        ] {
            view.write(cx, LinuxWindow(style));
            cx.run_until_parked();
            cx.update(|w, _| {
                let full = Rect::new(Default::default(), w.viewport_size());
                let (bar, _) = layout(client_metrics(style), full, true);
                let button = captions(style.family(), bar)[1].1;
                let quads = w.painted_quads();
                let painted = |x, y| {
                    let p = (button.origin + point(x, y)).scale(w.scale_factor());
                    quads.iter().any(|q| {
                        q.background.as_solid() == Some(ink)
                            && q.bounds.contains(&p)
                            && q.content_mask.bounds.contains(&p)
                    })
                };
                let overlap = back.bottom() - px(0.5);
                assert!(painted(back.center().x, back.top() + px(0.5)));
                assert!(painted(back.left() + px(0.5), front.top() - px(0.5)));
                assert!(painted(front.right() + px(0.5), overlap));
                assert!(!painted(back.left() + px(0.5), overlap), "{style:?}");
                assert!(painted(front.center().x, front.bottom() - px(0.5)));
            });
        }
    }

    #[gpui::test]
    fn activating_the_window_lights_the_title_and_strengthens_the_fluent_border(
        cx: &mut TestAppContext,
    ) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = cx.add_window_view(|_, _| sample(Style::Fluent, false));
        let palette = sample(Style::Fluent, false).0.palette;
        let border = |cx: &mut VisualTestContext, color| {
            cx.update(|w, _| {
                let full = Rect::new(Default::default(), w.viewport_size()).scale(w.scale_factor());
                assert!(w.painted_quads().iter().any(|q| {
                    q.bounds == full && q.border_color == color && q.border_widths.top.0 > 0.
                }));
            });
        };
        cx.update(|w, _| w.activate_window());
        cx.run_until_parked();
        border(cx, palette.strong_line);
        for (start, end) in [(0x000080, 0x1084d0), (0x204060, 0x8496a8)] {
            let mut retro = sample(Style::Retro, false);
            retro.0.palette.bar = rgb(start);
            view.write(cx, retro);
            cx.run_until_parked();
            cx.update(|w, _| {
                let gradient = shade::across(rgb(start), rgb(end));
                assert!(w.painted_quads().iter().any(|q| q.background == gradient));
            });
        }
        view.write(cx, sample(Style::Aqua, false));
        cx.run_until_parked();
        cx.update(|w, _| {
            let line =
                rect(6., 22., f32::from(w.viewport_size().width) - 12., 1.).scale(w.scale_factor());
            assert!(w
                .painted_quads()
                .iter()
                .any(|q| q.bounds == line && q.background.as_solid() == Some(gray(0x8c))));
        });
        cx.deactivate_window();
        view.write(cx, sample(Style::Fluent, false));
        cx.run_until_parked();
        border(cx, palette.line);
    }

    #[gpui::test]
    fn only_dark_glass_shades_the_page_over_the_backdrop(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        struct Page(Style, bool);
        impl gpui::Render for Page {
            fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let wallpaper = art(|b, w| w.paint_quad(fill(b, rgb(0x123456))));
                wrap(
                    div().into_any_element(),
                    sample(self.0, self.1).0,
                    0.,
                    w,
                    false,
                    Some(wallpaper.into_any_element()),
                    None,
                )
            }
        }
        let (view, cx) = cx.add_window_view(|_, _| Page(Style::Glass, false));
        for (style, dark) in [
            (Style::Glass, false),
            (Style::Glass, true),
            (Style::Fluent, true),
        ] {
            view.write(cx, Page(style, dark));
            cx.run_until_parked();
            cx.update(|w, _| {
                let p = sample(style, dark).0.palette;
                let full = Rect::new(Default::default(), w.viewport_size());
                let (_, page) = layout(client_metrics(style), full, false);
                let quads = w.painted_quads();
                let background = quads
                    .iter()
                    .find(|q| q.bounds == page.scale(w.scale_factor()))
                    .expect("page background")
                    .background;
                if style == Style::Glass && dark {
                    assert_eq!(background, shade::gradient(rgb(0x26292d), p.canvas));
                } else {
                    assert_eq!(background.as_solid(), Some(p.canvas));
                }
                let wallpaper = quads
                    .iter()
                    .find(|q| q.background.as_solid() == Some(rgb(0x123456)));
                if let Some(wallpaper) = wallpaper {
                    assert_eq!(style, Style::Glass);
                    assert_eq!(wallpaper.bounds, full.scale(w.scale_factor()));
                }
            });
        }
    }

    #[gpui::test]
    fn all_styles_paint_in_the_same_native_window(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        cx.update(theme::init);
        let (view, cx) = cx.add_window_view(|_, _| sample(Style::Modern, false));
        for style in Style::ALL {
            for dark in [false, true] {
                let sample = sample(style, dark);
                let p = sample.0.palette;
                view.write(cx, sample);
                cx.run_until_parked();
                cx.update(|w, _| {
                    let quads = w.painted_quads();
                    let has_fill =
                        |color| quads.iter().any(|q| q.background.as_solid() == Some(color));
                    assert!(has_fill(p.surface), "{style:?}, dark={dark}");
                    if style == Style::Glass {
                        assert!(has_fill(super::super::aero::mix(
                            p.glass,
                            w.is_window_active()
                        )));
                    }
                    if matches!(
                        style,
                        Style::Luna | Style::Aqua | Style::Glass | Style::Retro
                    ) {
                        assert!(
                            quads.iter().any(|q| q.background.as_solid().is_none()),
                            "{style:?}"
                        );
                    }
                });
            }
        }
    }

    #[gpui::test]
    fn double_click_and_restore_button_both_leave_fullscreen(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (_, cx) = cx.add_window_view(|_, _| sample(Style::Fluent, false));
        for button in [true, false] {
            cx.update(|w, _| {
                w.toggle_fullscreen();
                w.refresh();
            });
            cx.run_until_parked();
            let width = cx.update(|w, _| w.viewport_size().width);
            if button {
                // The second button, inside the usual resize strip.
                cx.simulate_click(point(width - px(69.), px(3.)), Modifiers::default());
            } else {
                cx.simulate_event(MouseDownEvent {
                    button: MouseButton::Left,
                    position: point(width * 0.5, px(16.)),
                    click_count: 2,
                    modifiers: Modifiers::default(),
                    first_mouse: false,
                });
            }
            assert!(!cx.update(|w, _| w.is_fullscreen()));
        }
    }

    #[test]
    fn the_desktop_comes_from_its_names() {
        assert_eq!(Desktop::of(Some("KDE")), Desktop::Kde);
        assert_eq!(Desktop::of(Some("ubuntu:KDE")), Desktop::Kde);
        for names in [
            "GNOME",
            "gnome",
            "ubuntu:GNOME",
            "GNOME-Classic:GNOME",
            "GNOME-Flashback:GNOME",
            "pop:GNOME",
        ] {
            assert_eq!(Desktop::of(Some(names)), Desktop::Gnome, "{names}");
        }
        for names in [
            None,
            Some(""),
            Some("KDEX"),
            Some("GNOMEX"),
            Some("Budgie:GNOME"),
            Some("X-Cinnamon"),
            Some("XFCE"),
            Some("MATE"),
            Some("COSMIC"),
            Some("LXQt"),
            Some("Pantheon"),
            Some("sway"),
            Some("Hyprland"),
        ] {
            assert_eq!(Desktop::of(names), Desktop::Other, "{names:?}");
        }
    }

    #[test]
    fn automatic_picks_the_style_that_copies_the_desktop() {
        assert_eq!(Desktop::Mac.style(), Style::Liquid);
        assert_eq!(Desktop::Kde.style(), Style::Breeze);
        assert_eq!(Desktop::Gnome.style(), Style::Adwaita);
        assert_eq!(Desktop::Other.style(), Style::Modern);
        // Where Automatic copies the desktop's own look, the system's frame
        // stays, but GNOME draws none for apps.
        for desktop in [Desktop::Other, Desktop::Kde, Desktop::Mac] {
            assert!(system_frame(desktop.style(), desktop), "{desktop:?}");
        }
        assert!(!system_frame(Style::Adwaita, Desktop::Gnome));
    }

    #[test]
    fn the_desktop_set_reads_back() {
        for desktop in [Desktop::Kde, Desktop::Mac, Desktop::Gnome, Desktop::Other] {
            assert_eq!(Desktop::from_code(desktop as u8), desktop);
        }
    }

    #[test]
    fn a_style_keeps_the_system_frame_on_the_desktop_it_copies() {
        let desktops = [Desktop::Other, Desktop::Kde, Desktop::Mac, Desktop::Gnome];
        for style in Style::ALL {
            for desktop in desktops {
                let system = matches!(
                    (style, desktop),
                    (Style::Modern, _)
                        | (Style::Breeze, Desktop::Kde)
                        | (Style::Liquid, Desktop::Mac)
                );
                assert_eq!(
                    system_frame(style, desktop),
                    system,
                    "{style:?} {desktop:?}"
                );
            }
        }
        // GNOME has no frame of its own for apps, so GNOME 51 never asks.
        assert!(!system_frame(Style::Adwaita, Desktop::Other));
    }

    #[test]
    fn only_macos_27_lays_out_a_bar_under_the_system_frame() {
        assert_eq!(drawn(Style::Breeze, Desktop::Kde), None);
        assert_eq!(drawn(Style::Modern, Desktop::Mac), None);
        assert_eq!(drawn(Style::Liquid, Desktop::Mac), metrics(Style::Liquid));
        // The styles that copy another desktop still draw theirs.
        assert_eq!(drawn(Style::Breeze, Desktop::Mac), metrics(Style::Breeze));
        assert_eq!(drawn(Style::Luna, Desktop::Kde), metrics(Style::Luna));
        assert_eq!(drawn(Style::Aqua, Desktop::Mac), metrics(Style::Aqua));
    }

    #[test]
    fn title_and_buttons_stay_above_the_app() {
        for style in Style::ALL {
            let Some(metrics) = drawn(style, Desktop::Other) else {
                assert_eq!(style, Style::Modern);
                continue;
            };
            for maximized in [true, false] {
                let full = rect(11., 7., 800., 600.);
                let (bar, inner) = layout(metrics, full, maximized);
                let side = px(if maximized { 0. } else { metrics.side });
                assert_eq!(bar.left(), full.left() + side);
                assert_eq!(bar.right(), full.right() - side);
                assert_eq!(
                    bar.top(),
                    full.top() + px(if maximized { 0. } else { metrics.top })
                );
                assert_eq!(bar.size.height, px(metrics.title));
                assert_eq!(inner.top(), bar.bottom() + px(metrics.below));
                assert_eq!(inner.left(), bar.left());
                assert_eq!(inner.right(), bar.right());
                assert_eq!(inner.bottom(), full.bottom() - side);
                let buttons = captions(style.family(), bar);
                assert_eq!(buttons.len(), if style == Style::Adwaita { 1 } else { 3 });
                for (i, (caption, b)) in buttons.iter().enumerate() {
                    assert_eq!(bar.intersect(b), *b, "{style:?} {caption:?}");
                    assert!(!b.intersects(&inner));
                    if i > 0 {
                        assert!(buttons[i - 1].1.right() <= b.left());
                    }
                }
                let close = buttons
                    .iter()
                    .find(|(c, _)| *c == Caption::Close)
                    .expect("close");
                assert_eq!(
                    close.1.center().x < bar.center().x,
                    matches!(style, Style::Aqua | Style::Liquid)
                );
            }
        }
    }

    #[test]
    fn caption_buttons_match_their_desktops() {
        let bar = rect(4., 0., 777., 30.);
        let xp = captions(Family::Luna, bar);
        assert_eq!(xp[2].1, rect(758., 6., 21., 21.));
        assert_eq!(xp[0].1.left(), px(712.));
        let glass = captions(Family::Glass, bar);
        assert_eq!(glass[2].1.size.width, px(46.));
        assert_eq!(glass[2].1.right(), bar.right());
        assert_eq!(glass[1].1.left() - glass[0].1.right(), px(1.));
        // A flush glass title keeps three pixels clear at the outside edge.
        for (left, gap) in [(0., 3.), (0.25, 3.), (0.5, 0.)] {
            let bar = rect(left, 0., 800., 30.);
            let close = captions(Family::Glass, bar)[2].1;
            assert_eq!(bar.right() - close.right(), px(gap));
        }
        let aqua = captions(Family::Gel, rect(1., 1., 800., 22.));
        assert_eq!(aqua[0], (Caption::Close, rect(9., 5., 14., 14.)));
        let breeze = captions(Family::Breeze, bar);
        assert_eq!(breeze[2], (Caption::Close, rect(755., 4., 22., 22.)));
        let fluent = captions(Family::Fluent, rect(0., 0., 800., 32.));
        assert_eq!(fluent[2].1, rect(754., 0., 46., 32.));
        assert_eq!(fluent[1].1.right(), fluent[2].1.left());
        let mac = captions(Family::Liquid, rect(0., 0., 800., 52.));
        assert_eq!(mac[0].1.center(), point(px(26.), px(26.)));
        assert_eq!(mac[2].1.center().x, px(72.));
        assert_eq!(Caption::Maximize.label(true), "Restore window");
        assert_eq!(Caption::Maximize.label(false), "Maximize window");
    }

    #[test]
    fn handles_cover_only_the_outer_strips_and_all_eight_directions() {
        use ResizeEdge::*;
        let areas = handles(rect(0., 0., 800., 600.), 5., Tiling::default());
        let edge = |x, y| {
            areas
                .iter()
                .find(|(_, b)| b.contains(&point(px(x), px(y))))
                .map(|(edge, _)| *edge)
        };
        for (x, y, want) in [
            (1., 1., TopLeft),
            (14., 2., TopLeft),
            (15., 2., Top),
            (798., 6., TopRight),
            (798., 14., TopRight),
            (798., 15., Right),
            (2., 598., BottomLeft),
            (790., 598., BottomRight),
            (400., 2., Top),
            (400., 598., Bottom),
            (2., 300., Left),
            (798., 300., Right),
        ] {
            assert_eq!(edge(x, y), Some(want));
        }
        for (x, y) in [(6., 6.), (794., 594.), (400., 300.)] {
            assert_eq!(edge(x, y), None);
        }
        assert_ne!(cursor(TopLeft), cursor(TopRight));
    }

    #[test]
    fn small_windows_keep_one_resize_target_per_border_pixel() {
        // On the short axis the corners meet in the middle. Even there,
        // the strips must leave the centre of the window to the app.
        for (width, height, inset) in [(24., 60., 4.), (72., 18., 3.), (36., 36., 5.)] {
            let full = rect(11., 7., width, height);
            let content = full.inset(px(inset));
            let areas = handles(full, 5., Tiling::default());
            for (_, area) in &areas {
                assert_eq!(area.intersect(&full), *area);
            }
            for y in 0..height as usize {
                for x in 0..width as usize {
                    let p = full.origin + point(px(x as f32), px(y as f32));
                    let hits = areas.iter().filter(|(_, b)| b.contains(&p)).count();
                    assert_eq!(
                        hits,
                        usize::from(!content.contains(&p)),
                        "{full:?} at {p:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn tiled_edges_have_no_resize_grab_and_free_edges_reach_the_corner() {
        use ResizeEdge::*;
        let full = rect(0., 0., 800., 600.);
        for mask in 0..16 {
            let tiled = Tiling {
                top: mask & 1 != 0,
                bottom: mask & 2 != 0,
                left: mask & 4 != 0,
                right: mask & 8 != 0,
            };
            let areas = handles(full, 5., tiled);
            for (x, y, horizontal, vertical, corner) in [
                (1., 1., (Top, tiled.top), (Left, tiled.left), TopLeft),
                (799., 1., (Top, tiled.top), (Right, tiled.right), TopRight),
                (
                    1.,
                    599.,
                    (Bottom, tiled.bottom),
                    (Left, tiled.left),
                    BottomLeft,
                ),
                (
                    799.,
                    599.,
                    (Bottom, tiled.bottom),
                    (Right, tiled.right),
                    BottomRight,
                ),
            ] {
                let expected = match (horizontal.1, vertical.1) {
                    (false, false) => Some(corner),
                    (true, false) => Some(vertical.0),
                    (false, true) => Some(horizontal.0),
                    (true, true) => None,
                };
                let mut hits = areas
                    .iter()
                    .filter(|(_, b)| b.contains(&point(px(x), px(y))))
                    .map(|(edge, _)| *edge);
                assert_eq!(hits.next(), expected, "{tiled:?} {corner:?}");
                assert_eq!(hits.next(), None);
            }
        }
    }

    #[test]
    fn maximized_windows_are_square_and_tiger_only_rounds_the_top() {
        for style in Style::ALL {
            let scheme = theme::Scheme {
                style,
                ..Default::default()
            };
            let skin = Skin {
                scheme,
                palette: Palette::of(scheme, false),
            };
            let state = WindowState {
                active: true,
                maximized: true,
                tiling: Tiling::default(),
            };
            assert_eq!(corners(skin, state), Corners::default());
            let tiled = WindowState {
                maximized: false,
                tiling: Tiling::tiled(),
                ..state
            };
            assert_eq!(corners(skin, tiled), Corners::default());
            let normal = corners(
                skin,
                WindowState {
                    maximized: false,
                    ..state
                },
            );
            if style == Style::Aqua {
                assert_eq!(normal.top_left, px(5.));
                assert_eq!(normal.bottom_left, px(0.));
            }
        }
    }
}
