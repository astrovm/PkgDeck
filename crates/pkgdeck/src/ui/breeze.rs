//! Plasma 6's Breeze window frame: a flat title bar in the header colour,
//! the title centred, and bare symbols at the right that sit on a disc
//! under the pointer, red for close.

use super::frame::{Caption, Press, WindowState};
use super::shade::{self, Rect};
use super::skin::{darker, rgb};
use super::theme::Palette;
use gpui::{fill, px, Hsla, Window};

/// The title bar's colour: Breeze's header, paler while the window is
/// behind another.
pub(super) fn header(palette: &Palette, active: bool) -> Hsla {
    let hex = match (palette.dark, active) {
        (false, true) => 0xdee0e2,
        (false, false) => 0xeff0f1,
        (true, true) => 0x292c30,
        (true, false) => 0x202326,
    };
    palette.tone(rgb(hex))
}

const RED: u32 = 0xda4453;
fn disc(caption: Caption, press: Press, ink: Hsla) -> Option<Hsla> {
    if !press.hovered && !press.pressed {
        return None;
    }
    Some(if caption == Caption::Close {
        if press.pressed {
            darker(rgb(RED), 0.15)
        } else {
            rgb(RED)
        }
    } else {
        ink.opacity(if press.pressed { 0.3 } else { 0.15 })
    })
}

pub(super) fn paint(
    w: &mut Window,
    b: Rect,
    caption: Caption,
    press: Press,
    state: WindowState,
    p: Palette,
) {
    let mut ink = if state.active { p.ink } else { p.muted };
    if let Some(color) = disc(caption, press, p.ink) {
        w.paint_quad(fill(b.inset(px(2.)), color).corner_radii(px(9.)));
        if caption == Caption::Close {
            ink = Hsla::white();
        }
    }
    let points: &[(f32, f32)] = match caption {
        Caption::Minimize => &[(-4., -2.), (0., 2.), (4., -2.)],
        Caption::Maximize if state.maximized => {
            &[(0., -4.), (4., 0.), (0., 4.), (-4., 0.), (0., -4.)]
        }
        Caption::Maximize => &[(-4., 2.), (0., -2.), (4., 2.)],
        Caption::Close => return shade::cross(w, b, 4., 1.3, ink),
    };
    shade::line(w, b.center(), points, 1.3, ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_alone_turns_red_on_hover() {
        let rest = Press::default();
        let hover = Press {
            hovered: true,
            ..rest
        };
        let ink = Hsla::white();
        assert_eq!(disc(Caption::Close, rest, ink), None);
        assert_eq!(disc(Caption::Close, hover, ink), Some(rgb(RED)));
        assert_eq!(disc(Caption::Minimize, hover, ink), Some(ink.opacity(0.15)));
    }
}

#[cfg(test)]
mod paint_tests;
