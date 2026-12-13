use super::{channels, paint, paint_frame, rect, rgb, Caption::*, Rect};
use crate::ui::adwaita::paint_tests::{assert_cross, render, state, DOWN, HOVER, REST};
use gpui::{linear_color_stop, linear_gradient, point, px, Corners, Edges, Hsla, Pixels, Window};

fn assert_rim(w: &Window, bounds: Rect, corners: Corners<Pixels>, color: Hsla) {
    let scale = w.scale_factor();
    let area = bounds.scale(scale);
    let quads = w.painted_quads();
    let top = quads
        .iter()
        .find(|q| {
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
}

fn assert_solid(w: &Window, bounds: Rect, color: Hsla) {
    let area = bounds.scale(w.scale_factor());
    assert!(
        w.rendered_scene().quads.iter().any(|q| {
            q.bounds == area
                && q.content_mask.bounds.intersect(&area) == area
                && q.background.as_solid() == Some(color)
        }),
        "missing {color:?} fill at {bounds:?}"
    );
}

#[test]
fn glass_dims_with_focus_and_loses_its_rims_when_maximized() {
    let full = rect(3., 1., 74., 22.);
    let inner = rect(10., 10., 60., 8.);
    let sky = gpui::rgba(0x74b8fc6b).into();
    for (active, maximized, tint, highlight) in [
        (true, false, [77, 122, 167, 130], 0.78),
        (false, false, [77, 123, 168, 77], 0.59),
        (true, true, [77, 122, 167, 130], 0.78),
    ] {
        // Different radii expose any accidental symmetry in the inner rim.
        let corners = if maximized {
            Corners::default()
        } else {
            Corners {
                top_left: px(7.),
                top_right: px(4.),
                ..Default::default()
            }
        };
        render(
            move |w| paint_frame(w, full, inner, sky, state(active, maximized), corners),
            |w| {
                let quads = w.painted_quads();
                let area = full.scale(w.scale_factor());
                let glass = quads
                    .iter()
                    .find(|q| q.bounds == area && q.content_mask.bounds.contains(&area.center()))
                    .expect("glass covers the window");
                assert_eq!(
                    channels(glass.background.as_solid().expect("glass tint")),
                    tint
                );
                if maximized {
                    assert_eq!(quads.len(), 1);
                    return;
                }
                assert_rim(w, full, corners, rgb(0x090f1b).opacity(0.90));
                assert_rim(
                    w,
                    rect(4., 2., 72., 20.),
                    Corners {
                        top_left: px(6.),
                        top_right: px(3.),
                        ..Default::default()
                    },
                    Hsla::white().opacity(highlight),
                );
                assert_rim(
                    w,
                    rect(8., 8., 64., 12.),
                    Corners::default(),
                    Hsla::white().opacity(0.55),
                );
                assert_rim(
                    w,
                    rect(9., 9., 62., 10.),
                    Corners::default(),
                    rgb(0x0b172d).opacity(0.71),
                );
            },
        );
    }
}

// Check the actual band covering a point, including both stops and direction.
fn assert_band(w: &Window, b: Rect, y: f32, from: (f32, Hsla), to: (f32, Hsla)) {
    let scale = w.scale_factor();
    let sample = point(b.center().x, px(y)).scale(scale);
    let gradient = linear_gradient(
        180.,
        linear_color_stop(from.1, from.0),
        linear_color_stop(to.1, to.0),
    );
    assert!(
        w.rendered_scene().quads.iter().any(|q| {
            q.bounds == b.scale(scale)
                && q.content_mask.bounds.contains(&sample)
                && q.background == gradient
        }),
        "missing gradient {gradient:?} at y={y}"
    );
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
                assert_rim(w, b, corners, white.opacity(inner));
                assert_solid(w, rect(14., 3., 46., 1.), white.opacity(top));
                if active {
                    assert_band(w, b, 6., (0., rgb(0xe8aaa7)), (0.45, rgb(0xd67b74)));
                    assert_band(w, b, 14., (0.5, rgb(0xc54335)), (0.75, rgb(0xac3e34)));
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
                }
                assert!(w.rendered_scene().shadows.is_empty());
                assert_eq!(w.rendered_scene().paths.len(), 4);
                assert_cross(w, b, rgb(outline), 7.6, 5.);
                assert_cross(w, b, rgb(ink), 6.8, 3.);
            },
        );
    }
}

#[test]
fn hover_wakes_the_symbol_and_press_drops_the_halo_but_keeps_a_bottom_glow() {
    let close = rect(14., 3., 46., 18.);
    let minimize = rect(13., 3., 27., 18.);
    for (caption, b, press, bottom, glow, halo) in [
        (
            Close,
            close,
            HOVER,
            [0xd42809, 0xd8452a],
            0xf4e676c8,
            Some(0xe68e75aa),
        ),
        (Close, close, DOWN, [0x8f1d08, 0xb5482c], 0xf4b06096, None),
        (
            Minimize,
            minimize,
            HOVER,
            [0x1a6ca1, 0x2a85bd],
            0x2acedad2,
            Some(0x5dc4f096),
        ),
        (
            Minimize,
            minimize,
            DOWN,
            [0x092747, 0x0c3a5c],
            0x0bfdfaaa,
            None,
        ),
    ] {
        render(
            move |w| paint(w, b, caption, press, state(false, false)),
            |w| {
                let scale = w.scale_factor();
                let corners = if caption == Close {
                    assert_eq!(w.rendered_scene().paths.len(), 4);
                    assert_cross(w, b, rgb(0x535767), 7.6, 5.);
                    assert_cross(w, b, rgb(0xfafafa), 6.8, 3.);
                    Corners {
                        bottom_right: px(5.),
                        ..Default::default()
                    }
                } else {
                    // The centre at x=26.5 snaps to the next whole pixel.
                    assert_solid(w, rect(22., 12., 10., 5.), rgb(0x535767));
                    assert_solid(w, rect(23., 13., 8., 3.), rgb(0xfafafa));
                    Corners {
                        bottom_left: px(5.),
                        ..Default::default()
                    }
                };
                assert_rim(w, b, corners, Hsla::white().opacity(0.31));
                assert_band(w, b, 16., (0.5, rgb(bottom[0])), (1., rgb(bottom[1])));
                let glow: Hsla = gpui::rgba(glow).into();
                assert_band(w, b, 16., (0., glow.opacity(0.)), (1., glow));
                let shadows = &w.rendered_scene().shadows;
                if let Some(color) = halo {
                    assert_eq!(shadows.len(), 1);
                    let shadow = shadows[0];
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
    for (maximized, windows) in [(false, single.as_slice()), (true, pair.as_slice())] {
        render(
            move |w| paint(w, b, Maximize, REST, state(true, maximized)),
            |w| {
                assert_rim(w, b, Corners::default(), Hsla::white().opacity(0.43));
                let blue = rgb(0x285078);
                let holes = w
                    .rendered_scene()
                    .quads
                    .iter()
                    .filter(|q| q.background.as_solid() == Some(blue))
                    .count();
                assert_eq!(holes, windows.len());
                for &(outer, hole) in windows {
                    assert_solid(w, outer, rgb(0x535767));
                    assert_solid(w, outer.inset(px(1.)), rgb(0xfafafa));
                    assert_solid(w, hole, rgb(0x535767));
                    assert_solid(w, hole.inset(px(1.)), blue);
                }
            },
        );
    }
}
