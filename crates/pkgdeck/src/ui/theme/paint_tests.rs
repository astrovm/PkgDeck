//! Inspect the paths GPUI submits at a nonzero origin and a non-native size.
use super::*;
use gpui::{PathCurve, PathPaint};

struct Mark {
    paint: PathPaint,
    curves: Vec<PathCurve>,
    scale: f32,
}

// The 18px icons below have their centre at (20, 12). Leave the entire
// drawing inside render_control's 80 by 24 window, including round caps.
fn paths<const N: usize>(build: impl Fn() -> Div + 'static) -> [Mark; N] {
    let mut marks = Vec::new();
    shade::render_control(
        move || div().pl(px(11.)).pt(px(3.)).child(build()),
        |window| {
            for path in &window.rendered_scene().paths {
                let (mut paints, mut curves, mut tiles) = (vec![], vec![], vec![]);
                path.append_to(&mut paints, &mut curves, &mut tiles);
                assert!(!tiles.is_empty(), "path must reach the viewport");
                // Adjacent tiles can reference the same edge. Count it once.
                let mut edges = Vec::new();
                for curve in curves {
                    if !edges.contains(&curve) {
                        edges.push(curve);
                    }
                }
                marks.push(Mark {
                    paint: paints[0],
                    curves: edges,
                    scale: window.scale_factor(),
                });
            }
        },
    );
    marks
        .try_into()
        .unwrap_or_else(|marks: Vec<Mark>| panic!("expected {N} paths, got {}", marks.len()))
}

impl Mark {
    #[track_caller]
    fn bounds(&self, left: f32, top: f32, right: f32, bottom: f32) {
        let b = self.paint.bounds;
        let actual = [b.left(), b.top(), b.right(), b.bottom()].map(|v| v.0 / self.scale);
        let expected = [left, top, right, bottom];
        // Round joins and Bézier extrema are approximated by the stroker.
        for (a, e) in actual.into_iter().zip(expected) {
            assert!((a - e).abs() < 0.1, "{actual:?} expected {expected:?}");
        }
    }

    // Sample well inside or outside a contour, away from antialiasing.
    // GPUI splits its quadratic curves at extrema. Bisect each monotone
    // edge to count crossings to the left of the sample.
    #[track_caller]
    fn ink_at(&self, x: f32, y: f32, expected: bool) {
        let (x, y) = (x * self.scale, y * self.scale);
        let mut winding = 0;
        for edge in &self.curves {
            if !(edge.p0.y <= y && y < edge.p1.y) {
                continue;
            }
            let (mut lo, mut hi) = (0., 1.);
            for _ in 0..16 {
                let t = (lo + hi) * 0.5;
                if edge.p0.y + t * (edge.b.y + t * edge.a.y) < y {
                    lo = t;
                } else {
                    hi = t;
                }
            }
            if edge.p0.x + lo * (edge.b.x + lo * edge.a.x) < x {
                winding += edge.sign as i32;
            }
        }
        let covered = if self.paint.even_odd.as_bool() {
            winding % 2 != 0
        } else {
            winding != 0
        };
        assert_eq!(covered, expected, "device point ({x}, {y})");
    }
}

#[test]
fn cube_faces_meet_at_the_centre_with_the_shipped_blues() {
    let [top, left, right] = paths(|| logo(rgb(0x2f68d8), 16.));
    top.bounds(13., 4., 25., 11.);
    left.bounds(13., 7.5, 19., 18.);
    right.bounds(19., 7.5, 25., 18.);
    for (face, blue, sample) in [
        (top, 0x60a5fa, (19., 7.5)),
        (left, 0x2563eb, (16., 12.75)),
        (right, 0x3b82f6, (22., 12.75)),
    ] {
        assert_eq!(face.paint.color.as_solid(), Some(rgb(blue)));
        face.ink_at(sample.0, sample.1, true);
    }
}

#[test]
fn the_heart_is_solid_below_the_notch_and_keeps_the_label_ink() {
    let ink = rgb(0xb83248).alpha(0.5);
    let [heart] = paths(move || icon("heart", 18., ink, Style::Aqua));
    assert_eq!(heart.paint.color.as_solid(), Some(ink));
    heart.bounds(12.5, 5.35, 27.5, 18.75);
    heart.ink_at(20., 6., false);
    heart.ink_at(16., 6., true);
    heart.ink_at(24., 6., true);
    heart.ink_at(20., 12., true);
}

#[test]
fn the_check_mark_scales_its_stroke_and_keeps_a_one_pixel_minimum() {
    let ink = rgb(0x345678).alpha(0.5);
    // The check spans (3,5) to (21,18) on the 24-unit grid. The round
    // caps extend half a stroke beyond the drawing at each extreme.
    for (style, color, half) in [
        (None, ink, 0.6375),
        (Some(Style::Modern), ink, 0.6375),
        (Some(Style::Luna), rgb(0x288833).alpha(0.5), 0.9),
    ] {
        let [check] = paths(move || icon_at("installed", 18., ink, style, 0.));
        assert_eq!(check.paint.color.as_solid(), Some(color));
        check.bounds(13.25 - half, 6.75 - half, 26.75 + half, 16.5 + half);
        check.ink_at(15.5, 14.25, true);
        check.ink_at(20., 12., false);
    }
    let [tiny] = paths(move || icon("installed", 8., ink, Style::Modern));
    tiny.bounds(11.5, 4.167, 18.5, 9.5);
}

#[test]
fn the_box_has_a_translucent_fill_under_a_thin_coloured_outline() {
    // Shading reverses strictly above 55% lightness. Use HSLA directly
    // because an 8-bit grey cannot represent the exact threshold.
    let cutoff = 0.55_f32;
    for (style, lightness, top, bottom, line) in [
        (Style::Retro, 0., 0xd0a96f, 0xd0a96f, 0x322715),
        (Style::Glass, 0., 0xe6d2b3, 0xc89a55, 0x6e552f),
        (Style::Glass, cutoff, 0xe6d2b3, 0xc89a55, 0x6e552f),
        (Style::Glass, cutoff.next_up(), 0xc89a55, 0x6e552f, 0xdfc49c),
    ] {
        let ink = gpui::hsla(0., 0., lightness, 0.5);
        let [fill, edge] = paths(move || icon("package", 18., ink, style));
        let tint = |hex| rgb(hex).alpha(0.5);
        assert_eq!(
            fill.paint.color,
            shade::gradient(tint(top), tint(bottom)),
            "{style:?} lightness {lightness}"
        );
        assert_eq!(
            edge.paint.color.as_solid(),
            Some(tint(line)),
            "{style:?} lightness {lightness}"
        );
        fill.bounds(13.25, 4.5, 26.75, 19.5);
        edge.bounds(12.75, 4., 27.25, 20.);
        fill.ink_at(16., 14., true);
        edge.ink_at(16., 14., false);
        edge.ink_at(20., 14., true);
    }
}

#[test]
fn a_period_symbol_without_a_hue_uses_a_light_or_translucent_fill() {
    for (ink, fill) in [
        (Hsla::black().alpha(0.5), gray(158).alpha(0.5)),
        (Hsla::white().alpha(0.5), Hsla::white().alpha(0.15)),
    ] {
        let [body, edge] = paths(move || icon("launch", 18., ink, Style::Luna));
        assert_eq!(body.paint.color, shade::gradient(fill, fill));
        assert_eq!(edge.paint.color.as_solid(), Some(ink));
        body.bounds(16.25, 6., 25.25, 18.);
        body.ink_at(19., 12., true);
        edge.ink_at(19., 12., false);
    }
}

#[test]
fn the_lens_outline_and_handle_share_the_disabled_blue_ink() {
    // At 20px the 1.3-unit outline still clears the one-pixel minimum.
    // The lens reaches (3,3) and the handle ends at (21,21) on the grid.
    let [lens] = paths(|| icon("search", 20., Hsla::red().alpha(0.5), Style::Glass));
    assert_eq!(lens.paint.color.as_solid(), Some(rgb(0x2b4a6d).alpha(0.5)));
    lens.bounds(12.96, 4.96, 29.04, 21.04);
    lens.ink_at(19.33, 11.33, false);
    lens.ink_at(19.33, 5.5, true);
    lens.ink_at(26., 18., true);
}

#[test]
fn disk_and_gear_have_a_hollow_hub_and_a_separate_outer_ring() {
    let ink = Hsla::red().alpha(0.5);
    for (name, radius) in [("system-image", 7.125), ("rustup", 5.625)] {
        let [rings] = paths(move || icon_at(name, 18., ink, None, 0.));
        assert_eq!(rings.paint.color.as_solid(), Some(ink));
        rings.ink_at(20., 12., false);
        for sign in [-1., 1.] {
            for r in [1.875, radius] {
                rings.ink_at(20. + sign * r, 12., true);
                rings.ink_at(20., 12. + sign * r, true);
            }
            rings.ink_at(20. + sign * 3.75, 12., false);
        }
    }
}

#[test]
fn the_spinner_rotates_a_quarter_circle_gap_and_refresh_keeps_both_arcs() {
    let ink = Hsla::blue();
    // A 6.75px radius and a 0.6375px half stroke. At 45 degrees the
    // ends project 4.77px onto each axis before the round caps.
    let spinner = move |turn| {
        let [arc] = paths(move || icon_at("spinner", 18., ink, None, turn));
        arc
    };
    let top_gap = spinner(0.125);
    let right_gap = spinner(0.375);
    top_gap.bounds(12.61, 6.59, 27.39, 19.39);
    right_gap.bounds(12.61, 4.61, 25.41, 19.39);
    let [refresh] = paths(move || icon_at("refresh", 18., ink, None, 0.));
    for (mark, top, right, left) in [
        (top_gap, false, true, true),
        (right_gap, true, false, true),
        (refresh, true, false, false),
    ] {
        assert_eq!(mark.paint.color.as_solid(), Some(ink));
        mark.ink_at(20., 5.25, top);
        mark.ink_at(26.75, 12., right);
        mark.ink_at(20., 18.75, true);
        mark.ink_at(13.25, 12., left);
        mark.ink_at(20., 12., false);
    }
}

#[test]
fn disabled_initials_and_their_frame_keep_the_same_ink() {
    use std::{cell::Cell, rc::Rc};

    // GPUI's test font has no rasterized glyphs. Inspect the text style
    // inherited by a child during paint, beside the real initials.
    let ink = rgb(0x903080).alpha(0.375);
    for (side, font) in [(15., 14.25), (16., 6.88)] {
        let painted = Rc::new(Cell::new(false));
        let seen = painted.clone();
        shade::render_control(
            move || {
                let seen = seen.clone();
                let mark = icon("dnf", side, ink, Style::Retro).child(art(move |_, w| {
                    let label = w.text_style();
                    assert_eq!(label.color, ink);
                    assert_eq!(label.font_weight, FontWeight::BOLD);
                    let size = label.font_size.to_pixels(w.rem_size());
                    assert!((f32::from(size) - font).abs() < 0.001);
                    seen.set(true);
                }));
                div().pl(px(11.)).pt(px(3.)).child(mark)
            },
            |window| {
                assert!(painted.get(), "initials must be visible at {side}px");
                assert!(window.rendered_scene().paths.is_empty());
                let quads = window.painted_quads();
                if side == 15. {
                    assert!(quads.is_empty());
                } else {
                    let scale = window.scale_factor();
                    let frame = quads.first().expect("frame at 16px");
                    assert_eq!(frame.bounds, shade::rect(11., 3., 16., 16.).scale(scale));
                    assert_eq!(frame.border_color, ink);
                    assert_eq!(frame.border_widths.top, px(1.).scale(scale));
                    assert!((frame.corner_radii.top_left.0 / scale - 3.36).abs() < 0.001);
                }
            },
        );
    }
}

#[test]
fn period_toolbar_details_contrast_with_dark_surfaces_and_keep_their_hues() {
    for style in [Style::Retro, Style::Luna, Style::Glass, Style::Aqua] {
        let scheme = Scheme {
            style,
            ..Scheme::default()
        };
        let p = Palette::of(scheme, true);
        for ink in [p.ink, p.muted, p.accent] {
            let [lens] = paths(move || icon("search", 18., ink, style));
            let [tick] = paths(move || icon("installed", 18., ink, style));
            let [_, edge] = paths(move || icon("package", 18., ink, style));
            for shape in [lens, tick, edge] {
                let outline = shape.paint.color.as_solid().expect("solid icon detail");
                assert!(
                    contrast(outline, p.canvas) >= 3. && contrast(outline, p.surface) >= 3.,
                    "{style:?} outline {}",
                    hex(outline),
                );
                assert!(outline.s > 0.1, "keep the toolbar colours");
            }
        }
    }
}
