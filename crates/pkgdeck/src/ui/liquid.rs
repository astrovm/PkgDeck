//! macOS 27's traffic lights, as macOS 26 draws them: flat coloured discs
//! with a deeper rim, grey while the window is behind another. Their
//! symbols show when the pointer is over the group.

use super::frame::{Caption, Press, WindowState};
use super::shade::{self, Rect};
use super::skin::{darker, gray, rgb};
use gpui::{fill, point, px, Hsla, PathBuilder, Window};

/// How wide the deeper rim around a light's colour is.
const RIM: f32 = 0.5;

/// The rim around a light's colour.
fn rim_hue(caption: Caption) -> Hsla {
    match caption {
        Caption::Close => rgb(0xe63835),
        Caption::Minimize => rgb(0xeebb0b),
        Caption::Maximize => rgb(0x34b237),
    }
}

/// A light's colour.
fn hue(caption: Caption) -> Hsla {
    match caption {
        Caption::Close => rgb(0xec6765),
        Caption::Minimize => rgb(0xf2ca44),
        Caption::Maximize => rgb(0x65c466),
    }
}

fn colors(caption: Caption, press: Press, dark: bool, active: bool) -> (Hsla, Hsla) {
    let lit = active || press.group;
    let base = if lit {
        hue(caption)
    } else {
        gray(if dark { 0x59 } else { 0xcf })
    };
    let rim = if lit {
        rim_hue(caption)
    } else {
        darker(base, 0.08)
    };
    if press.pressed {
        (darker(base, 0.2), darker(rim, 0.2))
    } else {
        (base, rim)
    }
}

pub(super) fn paint(
    w: &mut Window,
    area: Rect,
    caption: Caption,
    press: Press,
    state: WindowState,
    dark: bool,
) {
    let (base, rim) = colors(caption, press, dark, state.active);
    let disc = area.inset(px(2.));
    w.paint_quad(fill(disc, rim).corner_radii(px(7.)));
    w.paint_quad(fill(disc.inset(px(RIM)), base).corner_radii(px(7. - RIM)));
    let line = if dark {
        Hsla::white().opacity(0.14)
    } else {
        Hsla::black().opacity(0.10)
    };
    shade::frame(w, disc.dilate(px(0.5)), px(7.5), 0.5, line);
    if !press.group {
        return;
    }
    let ink = Hsla::black().opacity(0.65);
    match caption {
        Caption::Close => shade::cross(w, area, 2.3, 1.25, ink),
        Caption::Minimize => shade::line(w, area.center(), &[(-2.7, 0.), (2.7, 0.)], 1.25, ink),
        Caption::Maximize => {
            let (corner, leg) = if state.maximized {
                (0.5, -2.8)
            } else {
                (3., 3.2)
            };
            for sign in [1., -1.] {
                let at = area.center() + point(px(sign * corner), px(-sign * corner));
                let mut path = PathBuilder::fill();
                path.add_polygon(
                    &[
                        at,
                        at + point(px(-sign * leg), px(0.)),
                        at + point(px(0.), px(sign * leg)),
                    ],
                    true,
                );
                shade::paint(w, path, ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn traffic_lights_dim_until_the_pointer_returns() {
        for (c, base, rim) in [
            (Caption::Close, 0xec6765, 0xe63835),
            (Caption::Minimize, 0xf2ca44, 0xeebb0b),
            (Caption::Maximize, 0x65c466, 0x34b237),
        ] {
            let rest = Press::default();
            assert_eq!(colors(c, rest, false, true), (rgb(base), rgb(rim)));
            let hovered = Press {
                group: true,
                ..rest
            };
            assert_eq!(colors(c, hovered, false, false), (rgb(base), rgb(rim)));
            for (dark, v) in [(true, 0x59), (false, 0xcf)] {
                assert_eq!(
                    colors(c, rest, dark, false),
                    (gray(v), darker(gray(v), 0.08))
                );
            }
        }
    }

    #[test]
    fn group_hover_shows_the_dash_and_reverses_the_zoom_arrows_after_zoom() {
        use crate::ui::adwaita::paint_tests::{assert_strokes, render, state, REST};
        use crate::ui::shade::rect;
        let area = rect(17., 3., 18., 18.);
        let hover = Press {
            group: true,
            ..REST
        };
        let ink = Hsla::black().opacity(0.65);
        render(
            move |w| {
                paint(
                    w,
                    area,
                    Caption::Minimize,
                    hover,
                    state(false, false),
                    false,
                )
            },
            |w| {
                assert_strokes(w, 1, ink, rect(22.675, 11.375, 6.65, 1.25));
            },
        );

        // Each pair of right triangles points to opposite corners. After
        // zoom the right angles move to the middle and the legs face out.
        for (zoomed, upper, lower) in [
            (
                false,
                [(29., 9.), (25.8, 9.), (29., 12.2)],
                [(23., 15.), (26.2, 15.), (23., 11.8)],
            ),
            (
                true,
                [(26.5, 11.5), (29.3, 11.5), (26.5, 8.7)],
                [(25.5, 12.5), (22.7, 12.5), (25.5, 15.3)],
            ),
        ] {
            render(
                move |w| paint(w, area, Caption::Maximize, hover, state(true, zoomed), true),
                |w| {
                    let scene = w.rendered_scene();
                    let scale = w.scale_factor();
                    assert_eq!(scene.paths.len(), 2);
                    for (path, vertices) in scene.paths.iter().zip([upper, lower]) {
                        let mut fills = Vec::new();
                        let mut edges = Vec::new();
                        path.append_to(&mut fills, &mut edges, &mut Vec::new());
                        assert_eq!(fills[0].color.as_solid(), Some(ink));
                        for (x, y) in vertices {
                            assert!(
                                edges.iter().flat_map(|e| [e.p0, e.p1]).any(|p| {
                                    (p.x / scale - x).abs() < 0.01 && (p.y / scale - y).abs() < 0.01
                                }),
                                "missing vertex ({x}, {y}), zoomed = {zoomed}"
                            );
                        }
                    }
                },
            );
        }
    }
}
