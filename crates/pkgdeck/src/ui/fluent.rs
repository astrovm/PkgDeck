//! Windows 11's window frame: the title bar on Mica, and its three
//! caption buttons flush with the corner, 46 by 32, with one-pixel symbols.

use super::frame::{Caption, Press, WindowState};
use super::shade::{self, Rect};
use super::skin::{lerp, rgb, Skin};
use gpui::{fill, point, px, size, Corners, Hsla, Window};

pub(super) fn paint(
    w: &mut Window,
    b: Rect,
    caption: Caption,
    press: Press,
    state: WindowState,
    skin: Skin,
) {
    let p = skin.palette;
    let close = caption == Caption::Close;
    let touched = press.hovered || press.pressed;
    if touched {
        let color = if close {
            rgb(0xc42b1c).opacity(if press.pressed { 0.9 } else { 1. })
        } else {
            p.ink.opacity(match (p.dark, press.pressed) {
                (true, true) => 0.04,
                (true, false) => 0.09,
                (false, true) => 0.03,
                (false, false) => 0.06,
            })
        };
        let radius = if close && !state.maximized {
            (super::frame::corners(skin, state).top_right - px(1.)).max(px(0.))
        } else {
            px(0.)
        };
        w.paint_quad(fill(b, color).corner_radii(Corners {
            top_right: radius,
            ..Default::default()
        }));
    }
    let ink = if close && touched {
        Hsla::white()
    } else if state.active || press.hovered {
        p.ink
    } else {
        lerp(p.ink, p.canvas, 0.5)
    };
    let c = b.center();
    match caption {
        Caption::Close => shade::cross(w, b, 5., 1., ink),
        Caption::Minimize => shade::line(w, c, &[(-5., 0.), (5., 0.)], 1., ink),
        Caption::Maximize if state.maximized => {
            let front = Rect::new(c - point(px(5.), px(3.)), size(px(8.), px(8.)));
            shade::frame(w, front, px(1.), 1., ink);
            shade::line(
                w,
                c,
                &[
                    (-2.5, -3.),
                    (-2.5, -4.5),
                    (4.5, -4.5),
                    (4.5, 2.5),
                    (3., 2.5),
                ],
                1.,
                ink,
            );
        }
        Caption::Maximize => shade::frame(
            w,
            Rect::centered_at(c, size(px(10.), px(10.))),
            px(2.),
            1.,
            ink,
        ),
    }
}

#[cfg(test)]
mod tests;
