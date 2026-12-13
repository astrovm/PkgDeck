use super::{paint, rgb, Caption::*, Hsla, Press};
use crate::settings::Style;
use crate::ui::{
    adwaita::paint_tests::{
        assert_cross, assert_disc, assert_strokes, render, skin, state, DOWN, HOVER, REST,
    },
    shade::rect,
};

#[test]
fn close_has_a_muted_cross_until_the_pointer_lights_the_disc() {
    let p = skin(Style::Breeze, false).palette;
    let b = rect(19., 1., 22., 22.);
    for (active, press, face, ink) in [
        (true, REST, None, p.ink),
        (false, REST, None, p.muted),
        (false, HOVER, Some(0xda4453), Hsla::white()),
        (true, DOWN, Some(0xb93a47), Hsla::white()),
    ] {
        render(
            move |w| paint(w, b, Close, press, state(active, false), p),
            |w| {
                if let Some(color) = face {
                    assert_disc(w, rect(21., 3., 18., 18.), rgb(color), 9.);
                } else {
                    assert!(w.painted_quads().is_empty());
                }
                assert_eq!(w.rendered_scene().paths.len(), 2);
                assert_cross(w, b, ink, 8., 1.3);
            },
        );
    }
}

#[test]
fn minimize_points_down_maximize_points_up_and_restore_closes_the_diamond() {
    let p = skin(Style::Breeze, false).palette;
    let b = rect(19., 1., 22., 22.);
    // Isolate the pressed flag. The window normally sends hover too.
    let held = Press {
        pressed: true,
        ..REST
    };
    // Each arm crosses one of these midpoints with the indicated slope.
    let down = [(28., 12., 1.), (32., 12., -1.)];
    let up = [(28., 12., -1.), (32., 12., 1.)];
    let diamond = [
        (28., 10., -1.),
        (32., 10., 1.),
        (28., 14., 1.),
        (32., 14., -1.),
    ];
    for (caption, maximized, press, alpha, arms) in [
        (Minimize, false, HOVER, 0.15, down.as_slice()),
        (Maximize, false, held, 0.30, up.as_slice()),
        (Maximize, true, DOWN, 0.30, diamond.as_slice()),
    ] {
        render(
            move |w| paint(w, b, caption, press, state(false, maximized), p),
            |w| {
                assert_disc(w, rect(21., 3., 18., 18.), p.ink.opacity(alpha), 9.);
                let bounds = if maximized {
                    rect(25.35, 7.35, 9.3, 9.3)
                } else {
                    rect(25.35, 9.35, 9.3, 5.3)
                };
                assert_eq!(w.rendered_scene().paths.len(), 1);
                let curves = assert_strokes(w, 1, p.muted, bounds);
                let scale = w.scale_factor();
                for &(x, y, slope) in arms {
                    assert!(
                        curves.iter().any(|edge| {
                            let (a, b) = (edge.p0, edge.p1);
                            (b.x - a.x) * slope > 3. * scale
                                && b.y - a.y > 3. * scale
                                && ((a.x + b.x) / (2. * scale) - x).abs() < 0.6
                                && ((a.y + b.y) / (2. * scale) - y).abs() < 0.6
                        }),
                        "{caption:?}, missing arm at {x},{y}"
                    );
                }
            },
        );
    }
}
