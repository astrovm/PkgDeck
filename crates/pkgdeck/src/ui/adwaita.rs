//! GNOME's window, as libadwaita draws it: a header bar the sidebar's own
//! colour runs up into, a bold centred title, and only a close button, a
//! round grey one, as GNOME's default layout has.

use super::frame::Press;
use super::shade::{self, Rect};
use super::theme::Palette;
use gpui::{fill, px, Window};

pub(super) fn paint(w: &mut Window, b: Rect, press: Press, p: Palette, active: bool) {
    let wash = if press.pressed {
        0.30
    } else if press.hovered {
        0.15
    } else {
        0.1
    };
    w.paint_quad(fill(b, p.ink.opacity(wash)).corner_radii(px(12.)));
    let ink = if active { p.ink } else { p.ink.opacity(0.5) };
    shade::cross(w, b, 3.75, 1.6, ink);
}

#[cfg(test)]
pub(super) mod paint_tests;
