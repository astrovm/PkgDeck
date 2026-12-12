//! Windows 7's glass frame, measured from screenshots of the
//! real ones at 96 DPI: a dark outer edge and a white inner one, rounded
//! at the top; 8 pixels of glass; a light and a dark line round the
//! window's content; the title on the glass in a white glow; and the
//! caption buttons hung from the top edge.
//!
//! The enclosing window supplies the desktop or its wallpaper fallback.

use super::frame::{Caption, Press, WindowState};
use super::shade::{self, frame, rect, Rect};
use super::skin::{channels, gray, lerp, rgb};
use gpui::{fill, px, BoxShadow, Corners, Hsla, Pixels, Rgba, Window};

/// How Windows 7 balances a glass colour of intensity `alpha`, in percent:
/// plain colour, the colour lit by the brightness behind (afterglow), and
/// the blurred desktop itself. From themecpl.dll's own conversion, as
/// OpenGlass documents it.
pub fn balances(alpha: u8) -> (u32, u32, u32) {
    let balance = ((240 * alpha as i32 - 1530) / 459).clamp(0, 100) as u32;
    if balance < 50 {
        let blur = 100 - balance;
        (5, 100 - 5 - blur.min(95), blur.min(95))
    } else if balance >= 95 {
        let color = balance - 25;
        (color, 0, 100 - color)
    } else {
        let afterglow = 95 - balance;
        let blur = 50 - ((balance - 50) >> 1);
        (100 - afterglow - blur, afterglow, blur)
    }
}

/// How bright a desktop the glass is lit for, from 0 to 1.
const LIGHT: f32 = 0.6;

/// GPUI blends straight alpha over the window's backdrop. Windows 7's
/// afterglow is lit for a desktop of average brightness.
pub fn mix(glass: Hsla, active: bool) -> Hsla {
    let [r, g, b, a] = channels(glass);
    let alpha = if active { a } else { (a as f32 * 0.6) as u8 };
    let rgb = [r, g, b].map(|c| c as f32 / 255.0);
    let (color, afterglow, blur) = balances(alpha);
    let [color, afterglow, blur] = [color, afterglow, blur].map(|p| p as f32 / 100.0);
    let (cover, color) = (1.0 - blur, rgb.map(|c| (color + afterglow * LIGHT) * c));

    let [r, g, b] = color.map(|c| (c / cover).clamp(0., 1.));
    Rgba { r, g, b, a: cover }.into()
}

pub(super) fn paint_frame(
    w: &mut Window,
    full: Rect,
    inner: Rect,
    glass: Hsla,
    state: WindowState,
    corners: Corners<Pixels>,
) {
    w.paint_quad(fill(full, mix(glass, state.active)).corner_radii(corners));
    if state.maximized {
        return;
    }
    frame(w, full, corners, 1., rgb(0x090f1b).opacity(0.90));
    let inside = Corners {
        top_left: (corners.top_left - px(1.)).max(px(0.)),
        top_right: (corners.top_right - px(1.)).max(px(0.)),
        ..Default::default()
    };
    frame(
        w,
        full.inset(px(1.)),
        inside,
        1.,
        Hsla::white().opacity(if state.active { 0.78 } else { 0.59 }),
    );
    frame(
        w,
        inner.dilate(px(2.)),
        px(0.),
        1.,
        Hsla::white().opacity(0.55),
    );
    frame(
        w,
        inner.dilate(px(1.)),
        px(0.),
        1.,
        rgb(0x0b172d).opacity(0.71),
    );
}

/// The look of one button's face: its colours top to bottom, and the glow
/// rising from its bottom edge.
struct Face {
    stops: Vec<(f32, Hsla)>,
    glow: Option<Hsla>,
    halo: Option<Hsla>,
    edge: Hsla,
}

fn face_of(caption: Caption, press: Press, active: bool) -> Face {
    let white = |a: u8| Hsla::white().opacity(f32::from(a) / 255.);
    let red = caption == Caption::Close && (active || press.hovered);
    match (red, press.pressed, press.hovered) {
        (true, true, _) => Face {
            stops: vec![
                (0.0, rgb(0xd6928a)),
                (0.5, rgb(0xb0503f)),
                (0.5, rgb(0x8f1d08)),
                (1.0, rgb(0xb5482c)),
            ],
            glow: Some(rgb(0xf4b060).opacity(150. / 255.)),
            halo: None,
            edge: rgb(0x3a0b05),
        },
        (true, false, true) => Face {
            stops: vec![
                (0.0, rgb(0xfb9d8b)),
                (0.25, rgb(0xee6d56)),
                (0.5, rgb(0xee6d56)),
                (0.5, rgb(0xd42809)),
                (1.0, rgb(0xd8452a)),
            ],
            glow: Some(rgb(0xf4e676).opacity(200. / 255.)),
            halo: Some(rgb(0xe68e75).opacity(170. / 255.)),
            edge: rgb(0x47100a),
        },
        (true, false, false) => Face {
            stops: vec![
                (0.0, rgb(0xe8aaa7)),
                (0.45, rgb(0xd67b74)),
                (0.5, rgb(0xc54335)),
                (0.75, rgb(0xac3e34)),
                (0.95, rgb(0xcf7d6a)),
                (1.0, rgb(0xdfb1aa)),
            ],
            glow: None,
            halo: None,
            edge: rgb(0x391209),
        },
        (false, true, _) => Face {
            stops: vec![
                (0.0, rgb(0x86a7bc)),
                (0.5, rgb(0x86a7bc)),
                (0.5, rgb(0x092747)),
                (1.0, rgb(0x0c3a5c)),
            ],
            glow: Some(rgb(0x0bfdfa).opacity(170. / 255.)),
            halo: None,
            edge: rgb(0x0b1a2a),
        },
        (false, false, true) => Face {
            stops: vec![
                (0.0, rgb(0xd7ebf7)),
                (0.5, rgb(0xb6d9ee)),
                (0.5, rgb(0x1a6ca1)),
                (1.0, rgb(0x2a85bd)),
            ],
            glow: Some(rgb(0x2aceda).opacity(210. / 255.)),
            halo: Some(rgb(0x5dc4f0).opacity(150. / 255.)),
            edge: rgb(0x14304a),
        },
        (false, false, false) => Face {
            // Clear glass, lit above its middle and shaded below.
            stops: vec![
                (0.0, white(140)),
                (0.2, white(130)),
                (0.5, white(55)),
                (0.5, rgb(0x00125b).opacity(56. / 255.)),
                (0.75, rgb(0x001466).opacity(50. / 255.)),
                (1.0, rgb(0x204d9f).opacity(40. / 255.)),
            ],
            glow: None,
            halo: None,
            edge: rgb(0x0d1828).opacity(if active { 0.75 } else { 0.51 }),
        },
    }
}

pub(super) fn paint(w: &mut Window, b: Rect, caption: Caption, press: Press, state: WindowState) {
    let face = face_of(caption, press, state.active);
    let corners = Corners {
        bottom_left: px(if caption == Caption::Minimize { 5. } else { 0. }),
        bottom_right: px(if caption == Caption::Close { 5. } else { 0. }),
        ..Default::default()
    };
    if let Some(halo) = face.halo {
        w.paint_drop_shadows(
            b,
            corners,
            &[BoxShadow::new(px(0.), px(0.), halo)
                .blur_radius(px(9.))
                .spread_radius(px(2.))],
        );
    }
    frame(
        w,
        b.dilate(px(2.)),
        corners,
        1.,
        Hsla::white().opacity(if state.active { 0.59 } else { 0.39 }),
    );
    shade::bands(w, b, corners, &face.stops);
    frame(w, b.dilate(px(1.)), corners, 1., face.edge);
    if let Some(glow) = face.glow {
        w.paint_quad(fill(b, shade::gradient(glow.opacity(0.), glow)).corner_radii(corners));
    }
    frame(
        w,
        b,
        corners,
        1.,
        Hsla::white().opacity(if state.active { 0.43 } else { 0.31 }),
    );
    let mut top = b;
    top.size.height = px(1.);
    w.paint_quad(fill(
        top,
        Hsla::white().opacity(if state.active { 0.92 } else { 0.67 }),
    ));
    symbol(
        w,
        b,
        caption,
        state.maximized,
        state.active || press.hovered,
    );
}

fn symbol(w: &mut Window, b: Rect, caption: Caption, maximized: bool, active: bool) {
    let outline = if active {
        rgb(0x535767)
    } else {
        lerp(rgb(0x535767), Hsla::white(), 0.3)
    };
    let white = gray(if active { 250 } else { 235 });

    let at = |x: f32, y: f32, width: f32, height: f32| {
        rect(
            (f32::from(b.center().x) + x).round(),
            f32::from(b.top()) + y,
            width,
            height,
        )
    };
    let ring = |w: &mut Window, area: Rect, thickness: f32| {
        w.paint_quad(fill(area, outline));
        w.paint_quad(fill(area.inset(px(1.)), white));
        let mut hole = area.inset(px(thickness));
        hole.origin.y += px(1.);
        hole.size.height -= px(1.);
        w.paint_quad(fill(hole, outline));
        w.paint_quad(fill(hole.inset(px(1.)), rgb(0x285078)));
    };
    match caption {
        Caption::Minimize => {
            let area = at(-5., 9., 10., 5.);
            w.paint_quad(fill(area, outline));
            w.paint_quad(fill(area.inset(px(1.)), white));
        }
        Caption::Maximize if maximized => {
            ring(w, at(-3., 3., 9., 8.), 2.);
            ring(w, at(-6., 6., 9., 8.), 2.);
        }
        Caption::Maximize => ring(w, at(-6., 4., 12., 10.), 3.),
        Caption::Close => {
            shade::cross(w, b, 3.8, 5., outline);
            shade::cross(w, b, 3.4, 3., white);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_7_balances_match_its_swatches() {
        // Sky, Windows 7's default: about half the desktop shows through.
        assert_eq!(balances(0x6B), (8, 43, 49));
        // Twilight, nearly opaque colour.
        assert_eq!(balances(0xA8), (56, 11, 33));
        // The faintest and the strongest intensities.
        let (color, afterglow, blur) = balances(26);
        assert_eq!(color + afterglow + blur, 100);
        assert!(blur >= 90, "{blur}");
        let (color, afterglow, blur) = balances(255);
        assert_eq!((color, afterglow, blur), (75, 0, 25));
        for alpha in 0..=255u8 {
            let (color, afterglow, blur) = balances(alpha);
            assert_eq!(color + afterglow + blur, 100, "{alpha}");
        }
    }

    #[test]
    fn faint_glass_shows_more_desktop_the_fainter_it_is() {
        // A fifth of the way, the desktop gives way to the lit colour.
        assert_eq!(balances(45), (5, 15, 80));
        // Halfway, where both rules meet and agree.
        assert_eq!(balances(102), (5, 45, 50));
        assert_eq!(balances(104), (6, 44, 50));
    }

    #[test]
    fn glass_shows_the_desktop_and_clears_behind_other_windows() {
        let sky: Hsla = gpui::rgba(0x74b8fc6b).into();
        let front = mix(sky, true);
        let behind = mix(sky, false);
        assert!((0.49..0.53).contains(&front.a));
        assert!(behind.a < front.a);
        for glass in [front, behind] {
            assert!(glass.to_rgb().b > glass.to_rgb().r);
        }
    }

    #[test]
    fn only_the_awake_close_button_is_red_at_rest() {
        let rest = Press::default();
        assert_ne!(
            face_of(Caption::Close, rest, true).stops,
            face_of(Caption::Maximize, rest, true).stops
        );
        assert_eq!(
            face_of(Caption::Close, rest, false).stops,
            face_of(Caption::Maximize, rest, false).stops
        );
    }
}
