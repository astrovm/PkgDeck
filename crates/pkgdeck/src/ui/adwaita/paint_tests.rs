//! Shared checks for isolated caption buttons. Measure in logical pixels so
//! the test window's display scale does not change the expected artwork.

use super::paint;
use crate::settings::Style;
use crate::ui::{
    frame::{Press, WindowState},
    shade::{self, rect, Rect},
    skin::Skin,
    theme::{Palette, Scheme},
};
use gpui::{div, px, size, Corners, Hsla, ParentElement, PathCurve, Window};

pub(in crate::ui) const REST: Press = Press {
    hovered: false,
    pressed: false,
    group: false,
};
pub(in crate::ui) const HOVER: Press = Press {
    hovered: true,
    ..REST
};
pub(in crate::ui) const DOWN: Press = Press {
    pressed: true,
    ..HOVER
};

pub(in crate::ui) fn state(active: bool, maximized: bool) -> WindowState {
    let mut state = WindowState::default();
    (state.active, state.maximized) = (active, maximized);
    state
}

pub(in crate::ui) fn skin(style: Style, dark: bool) -> Skin {
    let scheme = Scheme {
        style,
        ..Scheme::default()
    };
    Skin {
        scheme,
        palette: Palette::of(scheme, dark),
    }
}

pub(in crate::ui) fn render(
    draw: impl Fn(&mut Window) + Copy + 'static,
    check: impl FnOnce(&Window),
) {
    shade::render_control(move || div().child(shade::art(move |_, w| draw(w))), check);
}

pub(in crate::ui) fn assert_disc(w: &Window, bounds: Rect, color: Hsla, radius: f32) {
    let scale = w.scale_factor();
    let quads = w.painted_quads();
    // GPUI may split the fill into an interior and rounded edge strips.
    assert!(quads
        .iter()
        .any(|q| q.corner_radii == Corners::all(px(radius).scale(scale))));
    for q in quads {
        assert_eq!(q.bounds, bounds.scale(scale));
        assert_eq!(q.background.as_solid(), Some(color));
    }
}

pub(in crate::ui) fn assert_strokes(
    w: &Window,
    count: usize,
    ink: Hsla,
    bounds: Rect,
) -> Vec<PathCurve> {
    let mut curves = Vec::new();
    let mut matches = 0;
    for path in &w.rendered_scene().paths {
        let mut paints = Vec::new();
        let mut edges = Vec::new();
        path.append_to(&mut paints, &mut edges, &mut Vec::new());
        let paint = paints.first().expect("painted stroke");
        if paint.color.as_solid() != Some(ink) {
            continue;
        }
        matches += 1;
        let b = paint.bounds;
        // Round caps are approximated by curves.
        for (actual, expected) in [
            (b.left(), bounds.left()),
            (b.right(), bounds.right()),
            (b.top(), bounds.top()),
            (b.bottom(), bounds.bottom()),
        ] {
            assert!(
                (actual.0 / w.scale_factor() - f32::from(expected)).abs() < 0.17,
                "stroke {b:?}, expected {bounds:?} at {}x",
                w.scale_factor()
            );
        }
        curves.extend(edges);
    }
    assert_eq!(matches, count, "strokes in {ink:?}");
    curves
}

pub(in crate::ui) fn assert_cross(w: &Window, button: Rect, ink: Hsla, span: f32, width: f32) {
    let side = px(span + width);
    let bounds = Rect::centered_at(button.center(), size(side, side));
    let curves = assert_strokes(w, 2, ink, bounds);
    // A long edge of a stroke runs parallel to its diagonal at half the stroke width.
    let center = button.center().scale(w.scale_factor());
    for direction in [-1., 1.] {
        assert!(
            curves.iter().any(|edge| {
                let dx = (edge.p1.x - edge.p0.x) / w.scale_factor();
                let dy = (edge.p1.y - edge.p0.y) / w.scale_factor();
                let x = edge.p0.x - center.x.0;
                let y = edge.p0.y - center.y.0;
                let distance = (x - direction * y).abs() * std::f32::consts::FRAC_1_SQRT_2;
                (dx * direction - span).abs() < 0.05
                    && (dy - span).abs() < 0.05
                    && (distance / w.scale_factor() - width * 0.5).abs() < 0.05
            }),
            "missing diagonal of span {span} in {ink:?}"
        );
    }
}

#[test]
fn close_disc_tracks_the_pointer_while_only_the_cross_dims_on_focus_loss() {
    let p = skin(Style::Adwaita, false).palette;
    let b = rect(19., 0., 24., 24.);
    for (press, active, wash, ink) in [
        (REST, true, 0.10, p.ink),
        (REST, false, 0.10, p.ink.opacity(0.5)),
        (HOVER, false, 0.15, p.ink.opacity(0.5)),
        (DOWN, true, 0.30, p.ink),
    ] {
        render(
            move |w| paint(w, b, press, p, active),
            |w| {
                assert_disc(w, b, p.ink.opacity(wash), 12.);
                assert_eq!(w.rendered_scene().paths.len(), 2);
                assert_cross(w, b, ink, 7.5, 1.6);
            },
        );
    }
}
