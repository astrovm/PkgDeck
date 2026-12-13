use super::{paint, rgb, Caption::*, Corners, Hsla, Window};
use crate::settings::Style;
use crate::ui::{
    adwaita::paint_tests::{assert_cross, assert_strokes, render, skin, state, DOWN, HOVER, REST},
    shade::{rect, Rect},
};
use gpui::{px, Edges};

fn assert_face(w: &Window, b: Rect, color: Hsla, radius: f32) {
    let scale = w.scale_factor();
    let corner = Corners {
        top_right: px(radius),
        ..Default::default()
    };
    let quads = w.painted_quads();
    // Check the strip at the top edge, since the interior has no radius.
    let top = quads
        .iter()
        .find(|q| q.content_mask.bounds.top() == b.top().scale(scale))
        .expect("top of caption face");
    assert_eq!(top.corner_radii, corner.scale(scale));
    for q in quads {
        assert_eq!(q.bounds, b.scale(scale));
        assert_eq!(q.background.as_solid(), Some(color));
    }
}

#[test]
fn close_follows_the_window_corner_and_turns_white_on_red() {
    let skin = skin(Style::Fluent, false);
    let b = rect(7., 0., 46., 32.);
    for (press, active, maximized, alpha, radius, ink) in [
        (REST, true, false, None, 0., skin.palette.ink),
        (REST, false, false, None, 0., rgb(0x878787)),
        (HOVER, false, false, Some(1.), 7., Hsla::white()),
        (DOWN, true, false, Some(0.9), 7., Hsla::white()),
        (HOVER, true, true, Some(1.), 0., Hsla::white()),
    ] {
        render(
            move |w| paint(w, b, Close, press, state(active, maximized), skin),
            |w| {
                if let Some(alpha) = alpha {
                    assert_face(w, b, rgb(0xc42b1c).opacity(alpha), radius);
                } else {
                    assert!(w.painted_quads().is_empty());
                }
                assert_eq!(w.rendered_scene().paths.len(), 2);
                assert_cross(w, b, ink, 10., 1.);
            },
        );
    }
}

#[test]
fn minimize_lights_up_on_an_inactive_window_with_a_lighter_wash_when_pressed() {
    let b = rect(7., 0., 46., 32.);
    for (dark, press, alpha) in [
        (false, HOVER, 0.06),
        (false, DOWN, 0.03),
        (true, HOVER, 0.09),
        (true, DOWN, 0.04),
    ] {
        let skin = skin(Style::Fluent, dark);
        let ink = skin.palette.ink;
        render(
            move |w| paint(w, b, Minimize, press, state(false, false), skin),
            |w| {
                assert_face(w, b, ink.opacity(alpha), 0.);
                assert_eq!(w.rendered_scene().paths.len(), 1);
                let edges = assert_strokes(w, 1, ink, rect(24.5, 15.5, 11., 1.));
                let scale = w.scale_factor();
                for y in [15.5, 16.5] {
                    assert!(
                        edges.iter().any(|edge| {
                            (edge.p0.y / scale - y).abs() < 0.05
                                && (edge.p1.y / scale - y).abs() < 0.05
                                && ((edge.p1.x - edge.p0.x).abs() / scale - 10.).abs() < 0.05
                        }),
                        "missing horizontal edge at {y}"
                    );
                }
            },
        );
    }
}

#[test]
fn restore_shows_only_the_exposed_edges_behind_the_smaller_front_window() {
    let skin = skin(Style::Fluent, false);
    let b = rect(7., 0., 46., 32.);
    let ink = skin.palette.ink;
    for (maximized, front, radius) in [
        (false, rect(25., 11., 10., 10.), 2.),
        (true, rect(25., 13., 8., 8.), 1.),
    ] {
        render(
            move |w| paint(w, b, Maximize, REST, state(true, maximized), skin),
            |w| {
                let scale = w.scale_factor();
                let quads = w.painted_quads();
                assert!(!quads.is_empty());
                for q in quads {
                    assert_eq!(q.bounds, front.scale(scale));
                    assert_eq!(q.corner_radii, Corners::all(px(radius).scale(scale)));
                    assert_eq!(q.border_widths, Edges::all(px(1.).scale(scale)));
                    assert_eq!(q.border_color, ink);
                    assert!(q.background.is_transparent());
                }
                if !maximized {
                    assert!(w.rendered_scene().paths.is_empty());
                    return;
                }
                assert_eq!(w.rendered_scene().paths.len(), 1);
                let edges = assert_strokes(w, 1, ink, rect(27., 11., 8., 8.));
                // The back window's left edge ends where the front starts.
                for (x, bottom) in [(27., 13.), (35., 18.5)] {
                    assert!(
                        edges.iter().any(|edge| {
                            (edge.p0.x / scale - x).abs() < 0.05
                                && (edge.p1.x / scale - x).abs() < 0.05
                                && (edge.p0.y / scale - 11.5).abs() < 0.05
                                && (edge.p1.y / scale - bottom).abs() < 0.05
                        }),
                        "missing vertical edge at {x}"
                    );
                }
            },
        );
    }
}
