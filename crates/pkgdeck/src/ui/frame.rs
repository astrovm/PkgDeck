//! Title bars, caption buttons and borders. On Linux the window manager
//! decides who draws the frame, even after the app requests a style.

use super::shade::{self, art, frame, rect, Rect};
use super::skin::{gray, ink_on, lerp, retro_edge, rgb, Skin};
use super::theme::{self, Palette};
use crate::settings::{Family, Style, Typeface};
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

impl Frame {
    fn corners(self, skin: Skin, state: WindowState) -> Corners<Pixels> {
        // AppKit clips the unified window. A second curve exposes the
        // window background around the sidebar under the traffic lights.
        if self.system_controls {
            Corners::default()
        } else {
            corners(skin, state)
        }
    }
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
    frame
        .corners(skin, WindowState::of(window, frame.tiling))
        .bottom_left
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
    let Some(decoration) = effective(style, desktop(), linux) else {
        window.set_client_corner_radii(Corners::default());
        return outer.bg(p.canvas).child(body);
    };
    let Frame {
        metrics,
        system_controls,
        tiling,
    } = decoration;
    let state = WindowState::of(window, tiling);
    let full = Rect::new(point(px(0.), px(0.)), window.viewport_size());
    let (bar, inner) = layout(metrics, full, state.maximized);
    let radius = decoration.corners(skin, state);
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
    static TREBUCHET: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        trebuchet_installed(|path| std::path::Path::new(path).is_file())
    });
    title = title_with_font(title, skin.scheme, || *TREBUCHET);
    if icon {
        let inset = match family {
            Family::Fluent => 12.,
            Family::Breeze => 6.,
            Family::Glass if !state.maximized => -2.,
            _ => 4.,
        };
        // Keep the stock blue cube. For a chosen accent, use its dark-mode
        // shade on coloured captions so a face cannot match the bar itself.
        let dark_bar = p.dark || matches!(family, Family::Retro | Family::Luna);
        let hue = if dark_bar && p.tint != rgb(0x2f68d8) {
            p.bright
        } else {
            p.tint
        };
        let logo = theme::logo(hue, 16.);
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

/// Only the default XP caption can override the window's font.
fn title_with_font(title: Div, scheme: theme::Scheme, has_trebuchet: impl FnOnce() -> bool) -> Div {
    if scheme.style.family() == Family::Luna
        && scheme.typeface == Typeface::Style
        && has_trebuchet()
    {
        title.font_family("Trebuchet MS")
    } else {
        title
    }
}

fn trebuchet_installed(is_file: impl Fn(&str) -> bool) -> bool {
    [
        "/usr/share/fonts/truetype/msttcorefonts/trebucbd.ttf",
        "/usr/share/fonts/truetype/msttcorefonts/Trebuchet_MS_Bold.ttf",
        "/usr/share/fonts/msttcore/trebucbd.ttf",
        "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf",
    ]
    .into_iter()
    .any(is_file)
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
mod tests;
