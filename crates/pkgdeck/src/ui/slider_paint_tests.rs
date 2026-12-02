use super::*;
use crate::settings::Style;
use egui::Shape;

// A fractional horizontal position exercises pixel snapping. The middle
// stop is selected, so marks on either side must not have the same fill.
const STOPS: [f32; 5] = [40.25, 71.25, 102.25, 133.25, 164.25];
const X: f32 = STOPS[2];
const Y: f32 = 62.0;
const DISABLED: f32 = 0.42;

fn track() -> Rect {
    Rect::from_min_max(pos2(40.25, 60.0), pos2(164.25, 64.0))
}

fn paint(style: Style, dark: bool, hover: f32, opacity: f32) -> (Vec<Shape>, Palette) {
    let palette = Palette::of(
        theme::Scheme {
            style,
            ..Default::default()
        },
        dark,
    );
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(Default::default(), |ui| {
        theme::with_skin(
            theme::Skin {
                style,
                // Square corners allow exact colour samples at each end
                // of the gloss without the rounded edge's antialiasing.
                roundness: if style == Style::Aqua { 0.0 } else { 1.0 },
                ..Default::default()
            },
            || paint_steps(ui.painter(), track(), &STOPS, X, hover, &palette, opacity),
        );
    });
    out.textures_delta.clear();
    (out.shapes.into_iter().map(|s| s.shape).collect(), palette)
}

fn has_line(shapes: &[Shape], a: Pos2, b: Pos2, color: Color32) -> bool {
    shapes.iter().any(|s| {
        matches!(s, Shape::LineSegment { points, stroke }
            if (*points == [a, b] || *points == [b, a]) && *stroke == Stroke::new(1.0, color))
    })
}

fn has_rect(shapes: &[Shape], bounds: Rect, fill: Color32, stroke: Stroke) -> bool {
    shapes.iter().any(
        |s| matches!(s, Shape::Rect(r) if r.rect == bounds && r.fill == fill && r.stroke == stroke),
    )
}

fn has_circle(shapes: &[Shape], center: Pos2, radius: f32, fill: Color32, stroke: Stroke) -> bool {
    shapes.iter().any(|s| {
        matches!(s, Shape::Circle(c)
            if c.center == center && c.radius == radius && c.fill == fill && c.stroke == stroke)
    })
}

fn has_square_gradient(shapes: &[Shape], bounds: Rect, top: Color32, bottom: Color32) -> bool {
    shapes.iter().any(|s| {
        let Shape::Mesh(mesh) = s else { return false };
        [
            (bounds.left_top(), top),
            (bounds.right_top(), top),
            (bounds.left_bottom(), bottom),
            (bounds.right_bottom(), bottom),
        ]
        .into_iter()
        .all(|(pos, color)| {
            mesh.vertices
                .iter()
                .any(|v| v.pos == pos && v.color == color)
        })
    })
}

#[test]
fn ticked_slider_has_a_sunken_groove_and_pixel_aligned_ticks() {
    for (style, groove_height) in [(Style::Retro, 4.0), (Style::Luna, 3.0), (Style::Glass, 3.0)] {
        let (shapes, palette) = paint(style, false, 0.0, DISABLED);
        let (face, tick) = if style == Style::Retro {
            (palette.canvas, palette.ink)
        } else {
            (lighter(palette.canvas, 0.6), darker(palette.canvas, 0.45))
        };
        let groove = Rect::from_center_size(pos2(X, Y), vec2(132.0, groove_height));
        assert!(
            has_rect(&shapes, groove, faded(face, DISABLED), Stroke::NONE),
            "{style:?} groove"
        );
        for tick_x in [40.5, 71.5, 102.5, 133.5, 164.5] {
            assert!(
                has_line(
                    &shapes,
                    pos2(tick_x, 73.0),
                    pos2(tick_x, 76.0),
                    faded(tick, DISABLED)
                ),
                "{style:?} tick at {tick_x}"
            );
        }
    }
}

#[test]
fn retro_slider_thumb_points_down_and_its_two_bevels_are_inset() {
    let (shapes, palette) = paint(Style::Retro, false, 0.0, 1.0);
    let face = palette.canvas;
    // A five-sided thumb with the tip aligned to the tick, not to
    // either rounded edge. The inner bevel leaves the outer one visible.
    let outer = [
        pos2(97.0, 51.0),
        pos2(108.0, 51.0),
        pos2(108.0, 65.5),
        pos2(102.5, 71.0),
        pos2(97.0, 65.5),
    ];
    let inner = [
        pos2(98.0, 52.0),
        pos2(107.0, 52.0),
        pos2(107.0, 65.5),
        pos2(102.5, 70.0),
        pos2(98.0, 65.5),
    ];
    assert!(
        shapes.iter().any(
            |s| matches!(s, Shape::Path(p) if p.closed && p.points == outer && p.fill == face)
        ),
        "the thumb face must match the outer bevel"
    );
    for (name, [a, b, c, d, e], light, dark) in [
        ("outer", outer, lighter(face, 0.9), darker(face, 0.85)),
        ("inner", inner, lighter(face, 0.45), darker(face, 0.33)),
    ] {
        for (start, end, color) in [
            (e, a, light),
            (a, b, light),
            (b, c, dark),
            (c, d, dark),
            (d, e, light),
        ] {
            assert!(
                has_line(&shapes, start, end, color),
                "{name} bevel from {start:?} to {end:?}"
            );
        }
    }
}

#[test]
fn luna_slider_foot_and_glass_slider_border_change_only_past_half_hover() {
    let thumb = Rect::from_center_size(pos2(102.0, 61.0), vec2(11.0, 20.0));
    let foot = Rect::from_min_max(pos2(97.5, 67.0), pos2(106.5, 70.0));
    for (hover, luna_foot, glass_border) in [
        (0.0, 0x21a121, 0x707070),
        (0.5, 0x21a121, 0x707070),
        (1.0, 0xf8b636, 0x3c7fb1),
    ] {
        let (luna, _) = paint(Style::Luna, false, hover, 1.0);
        let (glass, _) = paint(Style::Glass, false, hover, 1.0);
        for (name, shapes, border) in [("Luna", &luna, 0x76889f), ("Glass", &glass, glass_border)] {
            assert!(
                has_rect(
                    shapes,
                    thumb,
                    Color32::TRANSPARENT,
                    Stroke::new(1.0, rgb(border))
                ),
                "{name} thumb border at hover {hover}"
            );
            assert!(
                shapes
                    .iter()
                    .any(|s| matches!(s, Shape::Mesh(m) if m.calc_bounds().contains_rect(thumb))),
                "{name} thumb needs a gradient under its border"
            );
        }
        let foot_color = rgb(luna_foot);
        assert!(
            has_square_gradient(&luna, foot, lighter(foot_color, 0.3), foot_color),
            "Luna foot at hover {hover}"
        );
        assert_eq!(
            glass.iter().filter(|s| matches!(s, Shape::Mesh(_))).count(),
            1,
            "Glass has a thumb gradient but no coloured foot"
        );
    }
}

#[test]
fn round_sliders_mark_the_active_steps_and_keep_their_distinct_knobs() {
    for (style, dot_radius) in [
        (Style::Modern, 3.0),
        (Style::Fluent, 3.0),
        (Style::Liquid, 3.0),
        (Style::Breeze, 2.5),
        (Style::Adwaita, 2.5),
    ] {
        for (hover, flat_radius) in [(0.0, 9.0), (0.5, 9.75), (1.0, 10.5)] {
            let (shapes, palette) = paint(style, false, hover, DISABLED);
            let shade = |color| faded(color, DISABLED);
            let accent = shade(palette.accent);
            let rail = shade(palette.rail());
            let center = pos2(X, Y);
            let clear = Color32::TRANSPARENT;
            let no_stroke = Stroke::NONE;
            assert!(
                has_rect(&shapes, track(), rail, no_stroke),
                "{style:?} rail"
            );
            let active = Rect::from_min_max(track().min, pos2(X, track().bottom()));
            assert!(
                has_rect(&shapes, active, accent, no_stroke),
                "{style:?} active rail"
            );
            for (at, color) in STOPS.into_iter().zip([accent, accent, accent, rail, rail]) {
                assert!(
                    has_circle(&shapes, pos2(at, Y), dot_radius, color, no_stroke),
                    "{style:?} mark at {at}"
                );
            }
            match style {
                Style::Breeze => {
                    let outline = lerp(
                        lerp(palette.canvas, palette.ink, 0.3),
                        palette.accent,
                        hover,
                    );
                    assert!(
                        has_circle(
                            &shapes,
                            center,
                            9.0,
                            shade(palette.tone(rgb(0xfcfcfc))),
                            Stroke::new(1.0, shade(outline))
                        ),
                        "Breeze outline at hover {hover}"
                    );
                }
                Style::Adwaita => {
                    let radius = 9.0 + hover;
                    assert!(
                        has_circle(&shapes, center, radius, shade(Color32::WHITE), no_stroke),
                        "Adwaita white knob at hover {hover}"
                    );
                    assert!(
                        has_circle(
                            &shapes,
                            pos2(X, 62.6),
                            radius,
                            Color32::from_black_alpha(19),
                            no_stroke
                        ),
                        "Adwaita shadow sits below the knob and fades when disabled"
                    );
                    assert!(
                        has_circle(
                            &shapes,
                            center,
                            radius,
                            clear,
                            Stroke::new(1.0, Color32::from_black_alpha(12))
                        ),
                        "Adwaita knob outline at hover {hover}"
                    );
                }
                _ => {
                    assert!(
                        has_circle(&shapes, center, flat_radius, accent, no_stroke),
                        "{style:?} outer knob at hover {hover}"
                    );
                    assert!(
                        has_circle(&shapes, center, 4.0, shade(palette.surface), no_stroke),
                        "{style:?} knob center"
                    );
                }
            }
        }
    }
}

#[test]
fn aqua_slider_bead_lifts_off_its_groove_and_dark_mode_dampens_the_shine() {
    for (dark, top_alpha, bottom_alpha) in [(false, 79, 18), (true, 23, 5)] {
        let (shapes, palette) = paint(Style::Aqua, dark, 1.0, DISABLED);
        let groove = Rect::from_center_size(pos2(X, Y), vec2(132.0, 6.0));
        let bead = Rect::from_center_size(pos2(X, Y), vec2(19.0, 19.0));
        let clear = Color32::TRANSPARENT;
        assert!(
            has_rect(
                &shapes,
                groove,
                clear,
                Stroke::new(1.0, faded(darker(palette.canvas, 0.4), DISABLED))
            ),
            "Aqua groove border"
        );
        assert!(
            has_rect(
                &shapes,
                bead,
                clear,
                Stroke::new(1.0, faded(darker(palette.accent, 0.45), DISABLED))
            ),
            "Aqua bead at full hover"
        );
        let shadow = bead.translate(vec2(0.0, 1.0));
        assert!(shapes.iter().any(|s| matches!(s, Shape::Rect(r) if r.rect == shadow && r.fill == faded(Color32::from_black_alpha(60), DISABLED) && r.blur_width == 3.0)), "Aqua bead casts a soft shadow below it");
        let gloss = Rect::from_min_max(pos2(96.55, 53.5), pos2(107.95, 62.0));
        assert!(
            has_square_gradient(
                &shapes,
                gloss,
                Color32::from_white_alpha(top_alpha),
                Color32::from_white_alpha(bottom_alpha)
            ),
            "Aqua shine has the expected fade in dark={dark}"
        );
    }
}
