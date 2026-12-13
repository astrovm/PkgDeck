use super::{channels, paint, paint_frame, rect, rgb, Caption::*, Rect};
use crate::ui::adwaita::paint_tests::{assert_cross, render, state, DOWN, HOVER, REST};
use gpui::{
    linear_color_stop, linear_gradient, point, px, Corners, Edges, Hsla, Pixels, PrimitiveBatch,
    Window,
};

// GPUI can give adjacent quads the same draw order. The sorted scene
// preserves their insertion order within the batch.
fn assert_rim(w: &Window, bounds: Rect, corners: Corners<Pixels>, color: Hsla) -> usize {
    let scale = w.scale_factor();
    let area = bounds.scale(scale);
    let quads = &w.rendered_scene().quads;
    let (top_index, top) = quads
        .iter()
        .enumerate()
        .find(|(_, q)| {
            q.bounds == area
                && q.border_color == color
                && q.content_mask.bounds.origin == area.origin
        })
        .unwrap_or_else(|| panic!("missing {color:?} rim around {bounds:?}"));
    assert_eq!(top.corner_radii, corners.scale(scale));
    if corners == Corners::default() {
        // GPUI reduces a square outline to four clipped solid fills.
        assert_eq!(top.background.as_solid(), Some(color));
        assert_eq!(top.content_mask.bounds.size.height, px(1.).scale(scale));
    } else {
        assert_eq!(top.border_widths, Edges::all(px(1.).scale(scale)));
    }
    top_index
}

fn assert_solid(w: &Window, bounds: Rect, color: Hsla) -> usize {
    let area = bounds.scale(w.scale_factor());
    w.rendered_scene()
        .quads
        .iter()
        .position(|q| {
            q.bounds == area
                && q.content_mask.bounds.intersect(&area) == area
                && q.background.as_solid() == Some(color)
        })
        .unwrap_or_else(|| panic!("missing {color:?} fill at {bounds:?}"))
}

#[test]
fn glass_dims_with_focus_and_loses_its_rims_when_maximized() {
    let full = rect(3., 1., 74., 22.);
    let inner = rect(10., 10., 60., 8.);
    let sky = gpui::rgba(0x74b8fc6b).into();
    // Different radii expose any accidental symmetry in the inner rim.
    let rounded = Corners {
        top_left: px(7.),
        top_right: px(4.),
        ..Default::default()
    };
    let inset_rounded = Corners {
        top_left: px(6.),
        top_right: px(3.),
        ..Default::default()
    };
    let square = Corners::default();
    for (active, maximized, corners, inside, tint, highlight) in [
        (
            true,
            false,
            rounded,
            inset_rounded,
            [77, 122, 167, 130],
            0.78,
        ),
        (
            false,
            false,
            rounded,
            inset_rounded,
            [77, 123, 168, 77],
            0.59,
        ),
        (false, false, square, square, [77, 123, 168, 77], 0.59),
        (true, true, square, square, [77, 122, 167, 130], 0.78),
        (false, true, square, square, [77, 123, 168, 77], 0.59),
    ] {
        render(
            move |w| paint_frame(w, full, inner, sky, state(active, maximized), corners),
            |w| {
                let scale = w.scale_factor();
                let quads = &w.rendered_scene().quads;
                let area = full.scale(scale);
                let (glass_index, glass) = quads
                    .iter()
                    .enumerate()
                    .find(|(_, q)| {
                        q.bounds == area && q.content_mask.bounds.contains(&area.center())
                    })
                    .expect("glass covers the window");
                assert_eq!(
                    channels(glass.background.as_solid().expect("glass tint")),
                    tint
                );
                let glass_top = if corners == Corners::default() {
                    assert_eq!(glass.corner_radii, Corners::default());
                    glass_index
                } else {
                    let (top_index, top) = quads
                        .iter()
                        .enumerate()
                        .find(|(_, q)| {
                            q.bounds == area
                                && q.background == glass.background
                                && q.content_mask.bounds.top() == area.top()
                        })
                        .expect("rounded glass top edge");
                    assert_eq!(top.corner_radii, corners.scale(scale));
                    top_index
                };
                if maximized {
                    assert_eq!(quads.len(), 1);
                    return;
                }
                let outer_rim = assert_rim(w, full, corners, rgb(0x090f1b).opacity(0.90));
                let inner_rim = assert_rim(
                    w,
                    rect(4., 2., 72., 20.),
                    inside,
                    Hsla::white().opacity(highlight),
                );
                let content_white = assert_rim(
                    w,
                    rect(8., 8., 64., 12.),
                    Corners::default(),
                    Hsla::white().opacity(0.55),
                );
                let content_dark = assert_rim(
                    w,
                    rect(9., 9., 62., 10.),
                    Corners::default(),
                    rgb(0x0b172d).opacity(0.71),
                );
                assert!(glass_top < outer_rim);
                assert!(glass_index < inner_rim);
                assert!(glass_index < content_white);
                assert!(glass_index < content_dark);
            },
        );
    }
}

// Check the actual band covering a point, including both stops and direction.
fn assert_band(w: &Window, b: Rect, y: f32, from: (f32, Hsla), to: (f32, Hsla)) -> usize {
    let scale = w.scale_factor();
    let sample = point(b.center().x, px(y)).scale(scale);
    let gradient = linear_gradient(
        180.,
        linear_color_stop(from.1, from.0),
        linear_color_stop(to.1, to.0),
    );
    w.rendered_scene()
        .quads
        .iter()
        .position(|q| {
            q.bounds == b.scale(scale)
                && q.content_mask.bounds.contains(&sample)
                && q.background == gradient
        })
        .unwrap_or_else(|| panic!("missing gradient {gradient:?} at y={y}"))
}

fn assert_bottom_corners(
    w: &Window,
    b: Rect,
    corners: Corners<Pixels>,
    from: (f32, Hsla),
    to: (f32, Hsla),
) {
    let scale = w.scale_factor();
    let area = b.scale(scale);
    let gradient = linear_gradient(
        180.,
        linear_color_stop(from.1, from.0),
        linear_color_stop(to.1, to.0),
    );
    let bottom = w
        .rendered_scene()
        .quads
        .iter()
        .find(|q| {
            q.bounds == area
                && q.background == gradient
                && q.content_mask.bounds.bottom() == area.bottom()
        })
        .unwrap_or_else(|| panic!("missing bottom strip for {gradient:?}"));
    assert_eq!(bottom.corner_radii, corners.scale(scale));
}

fn assert_layered_cross(w: &Window, b: Rect, outline: Hsla, ink: Hsla) {
    let scene = w.rendered_scene();
    assert_eq!(scene.paths.len(), 4);
    assert_cross(w, b, outline, 7.6, 5.);
    assert_cross(w, b, ink, 6.8, 3.);
    let colors: Vec<_> = scene
        .paths
        .iter()
        .map(|path| {
            let mut paints = Vec::new();
            path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
            paints.first().and_then(|paint| paint.color.as_solid())
        })
        .collect();
    assert_eq!(
        colors.as_slice(),
        [Some(outline), Some(outline), Some(ink), Some(ink)].as_slice()
    );
    let batches: Vec<_> = scene.batches().collect();
    let last_quad = batches
        .iter()
        .rposition(|batch| matches!(batch, PrimitiveBatch::Quads(_)))
        .expect("button quads");
    let first_path = batches
        .iter()
        .position(|batch| matches!(batch, PrimitiveBatch::Paths(_)))
        .expect("cross paths");
    assert!(last_quad < first_path, "cross must paint over the face");
}

#[test]
fn close_changes_from_clear_glass_to_red_and_dims_both_cross_layers() {
    let b = rect(14., 3., 46., 18.);
    let corners = Corners {
        bottom_right: px(5.),
        ..Default::default()
    };
    let white = Hsla::white();
    for (active, outer, edge, inner, top, outline, ink) in [
        (true, 0.59, rgb(0x391209), 0.43, 0.92, 0x535767, 0xfafafa),
        (
            false,
            0.39,
            rgb(0x0d1828).opacity(0.51),
            0.31,
            0.67,
            0x878995,
            0xebebeb,
        ),
    ] {
        render(
            move |w| paint(w, b, Close, REST, state(active, false)),
            |w| {
                assert_rim(w, rect(12., 1., 50., 22.), corners, white.opacity(outer));
                assert_rim(w, rect(13., 2., 48., 20.), corners, edge);
                let inner_rim = assert_rim(w, b, corners, white.opacity(inner));
                let top_line = assert_solid(w, rect(14., 3., 46., 1.), white.opacity(top));
                assert!(inner_rim < top_line);
                if active {
                    assert_band(w, b, 6., (0., rgb(0xe8aaa7)), (0.45, rgb(0xd67b74)));
                    assert_band(w, b, 14., (0.5, rgb(0xc54335)), (0.75, rgb(0xac3e34)));
                    assert_bottom_corners(
                        w,
                        b,
                        corners,
                        (0.95, rgb(0xcf7d6a)),
                        (1., rgb(0xdfb1aa)),
                    );
                } else {
                    assert_band(
                        w,
                        b,
                        5.,
                        (0., white.opacity(140. / 255.)),
                        (0.2, white.opacity(130. / 255.)),
                    );
                    assert_band(
                        w,
                        b,
                        9.,
                        (0.2, white.opacity(130. / 255.)),
                        (0.5, white.opacity(55. / 255.)),
                    );
                    assert_band(
                        w,
                        b,
                        14.,
                        (0.5, rgb(0x00125b).opacity(56. / 255.)),
                        (0.75, rgb(0x001466).opacity(50. / 255.)),
                    );
                    assert_band(
                        w,
                        b,
                        19.,
                        (0.75, rgb(0x001466).opacity(50. / 255.)),
                        (1., rgb(0x204d9f).opacity(40. / 255.)),
                    );
                    assert_bottom_corners(
                        w,
                        b,
                        corners,
                        (0.75, rgb(0x001466).opacity(50. / 255.)),
                        (1., rgb(0x204d9f).opacity(40. / 255.)),
                    );
                }
                assert!(w.rendered_scene().shadows.is_empty());
                assert_layered_cross(w, b, rgb(outline), rgb(ink));
            },
        );
    }
}

#[test]
fn hover_wakes_the_symbol_and_press_drops_the_halo_but_keeps_a_bottom_glow() {
    let close = rect(14., 3., 46., 18.);
    let minimize = rect(13., 3., 27., 18.);
    for (caption, b, press, upper, bottom, edge, glow, halo) in [
        (
            Close,
            close,
            HOVER,
            (0., 0xfb9d8b, 0.25, 0xee6d56),
            [0xd42809, 0xd8452a],
            0x47100a,
            0xf4e676c8,
            Some(0xe68e75aa),
        ),
        (
            Close,
            close,
            DOWN,
            (0., 0xd6928a, 0.5, 0xb0503f),
            [0x8f1d08, 0xb5482c],
            0x3a0b05,
            0xf4b06096,
            None,
        ),
        (
            Minimize,
            minimize,
            HOVER,
            (0., 0xd7ebf7, 0.5, 0xb6d9ee),
            [0x1a6ca1, 0x2a85bd],
            0x14304a,
            0x2acedad2,
            Some(0x5dc4f096),
        ),
        (
            Minimize,
            minimize,
            DOWN,
            (0., 0x86a7bc, 0.5, 0x86a7bc),
            [0x092747, 0x0c3a5c],
            0x0b1a2a,
            0x0bfdfaaa,
            None,
        ),
    ] {
        render(
            move |w| paint(w, b, caption, press, state(false, false)),
            |w| {
                let scale = w.scale_factor();
                let corners = if caption == Close {
                    Corners {
                        bottom_right: px(5.),
                        ..Default::default()
                    }
                } else {
                    Corners {
                        bottom_left: px(5.),
                        ..Default::default()
                    }
                };
                assert_rim(w, b.dilate(px(1.)), corners, rgb(edge));
                assert_rim(w, b, corners, Hsla::white().opacity(0.31));
                assert_band(w, b, 5., (upper.0, rgb(upper.1)), (upper.2, rgb(upper.3)));
                let bottom_order =
                    assert_band(w, b, 16., (0.5, rgb(bottom[0])), (1., rgb(bottom[1])));
                assert_bottom_corners(w, b, corners, (0.5, rgb(bottom[0])), (1., rgb(bottom[1])));
                let glow: Hsla = gpui::rgba(glow).into();
                let glow_order = assert_band(w, b, 16., (0., glow.opacity(0.)), (1., glow));
                assert_bottom_corners(w, b, corners, (0., glow.opacity(0.)), (1., glow));
                assert!(bottom_order < glow_order, "glow sits over the face");
                if caption == Close {
                    assert_layered_cross(w, b, rgb(0x535767), rgb(0xfafafa));
                } else {
                    // The centre at x=26.5 snaps to the next whole pixel.
                    let outline = assert_solid(w, rect(22., 12., 10., 5.), rgb(0x535767));
                    let inner = assert_solid(w, rect(23., 13., 8., 3.), rgb(0xfafafa));
                    assert!(glow_order < outline);
                    assert!(outline < inner);
                }
                let shadows = &w.rendered_scene().shadows;
                if let Some(color) = halo {
                    assert_eq!(shadows.len(), 1);
                    let shadow = shadows[0];
                    assert!(
                        matches!(
                            w.rendered_scene().batches().next(),
                            Some(PrimitiveBatch::Shadows(_))
                        ),
                        "halo sits behind the button"
                    );
                    assert_eq!(channels(shadow.color), u32::to_be_bytes(color));
                    assert_eq!(shadow.blur_radius, px(9.).scale(scale));
                    assert_eq!(shadow.shape_bounds, b.dilate(px(2.)).scale(scale));
                    assert_eq!(shadow.shape_corner_radii, corners.scale(scale));
                } else {
                    assert!(shadows.is_empty());
                }
            },
        );
    }
}

#[test]
fn maximize_has_one_hollow_window_and_restore_has_two_offset_windows() {
    let b = rect(14., 3., 26., 18.);
    let single = [(rect(21., 7., 12., 10.), rect(24., 11., 6., 3.))];
    let pair = [
        (rect(24., 6., 9., 8.), rect(26., 9., 5., 3.)),
        (rect(21., 9., 9., 8.), rect(23., 12., 5., 3.)),
    ];
    for (active, maximized, edge, inner, outline, ink, windows) in [
        (
            true,
            false,
            0.75,
            0.43,
            0x535767,
            0xfafafa,
            single.as_slice(),
        ),
        (true, true, 0.75, 0.43, 0x535767, 0xfafafa, pair.as_slice()),
        (
            false,
            false,
            0.51,
            0.31,
            0x878995,
            0xebebeb,
            single.as_slice(),
        ),
    ] {
        render(
            move |w| paint(w, b, Maximize, REST, state(active, maximized)),
            |w| {
                assert_rim(
                    w,
                    b.dilate(px(1.)),
                    Corners::default(),
                    rgb(0x0d1828).opacity(edge),
                );
                assert_rim(w, b, Corners::default(), Hsla::white().opacity(inner));
                assert!(w.rendered_scene().shadows.is_empty());
                let blue = rgb(0x285078);
                let holes = w
                    .rendered_scene()
                    .quads
                    .iter()
                    .filter(|q| q.background.as_solid() == Some(blue))
                    .count();
                assert_eq!(holes, windows.len());
                let mut previous_blue = None;
                for &(outer, hole) in windows {
                    let outer_order = assert_solid(w, outer, rgb(outline));
                    let white_order = assert_solid(w, outer.inset(px(1.)), rgb(ink));
                    let hole_order = assert_solid(w, hole, rgb(outline));
                    let blue_order = assert_solid(w, hole.inset(px(1.)), blue);
                    assert!(outer_order < white_order);
                    assert!(white_order < hole_order);
                    assert!(hole_order < blue_order);
                    if let Some(back_blue) = previous_blue {
                        assert!(back_blue < outer_order, "front window overlaps the back");
                    }
                    previous_blue = Some(blue_order);
                }
            },
        );
    }
}
