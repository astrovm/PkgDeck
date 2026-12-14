use super::*;
use crate::ui::adwaita::paint_tests::{assert_cross, render};

fn white_at(w: &Window, p: gpui::Point<Pixels>) -> bool {
    let p = p.scale(w.scale_factor());
    w.rendered_scene().quads.iter().any(|q| {
        q.background.as_solid() == Some(Hsla::white())
            && q.bounds.contains(&p)
            && q.content_mask.bounds.contains(&p)
    })
}

#[test]
fn maximize_is_a_single_hollow_window_with_a_thicker_title_on_xp() {
    for (xp, button, outline, title) in [
        (false, rect(8., 2., 16., 14.), rect(11., 4., 9., 9.), 2.),
        (true, rect(8., 2., 21., 21.), rect(13., 7., 11., 11.), 3.),
    ] {
        render(
            move |w| windows_glyph(w, button, Caption::Maximize, false, Hsla::white(), xp),
            |w| {
                let b = outline.inset(px(0.5));
                for p in [b.origin, b.top_right(), b.bottom_left(), b.bottom_right()] {
                    assert!(white_at(w, p), "missing maximize corner at {p:?}");
                }
                let at = |y| white_at(w, point(b.center().x, outline.top() + px(y)));
                assert!(at(title - 0.5));
                assert!(!at(title + 0.5));
                assert!(!white_at(w, b.center()));
            },
        );
    }
}

#[test]
fn clipping_restore_at_the_left_edge_keeps_the_exposed_back_window() {
    let button = rect(-14., 1., 21., 21.);
    render(
        move |w| windows_glyph(w, button, Caption::Maximize, true, Hsla::white(), true),
        |w| {
            // Only the last two columns of the rear XP window are on screen.
            assert!(white_at(w, point(px(1.5), px(11.5))));
            assert!(!white_at(w, point(px(0.5), px(11.5))));
        },
    );
}

#[test]
fn close_has_pixel_steps_on_retro_and_smooth_diagonals_on_xp() {
    let xp = rect(8., 2., 21., 21.);
    render(
        move |w| windows_glyph(w, xp, Caption::Close, false, Hsla::white(), true),
        |w| assert_cross(w, xp, Hsla::white(), 9.8, 2.4),
    );
    let retro = rect(8., 2., 16., 14.);
    render(
        move |w| windows_glyph(w, retro, Caption::Close, false, Hsla::white(), false),
        |w| {
            let rows = [
                "##....##", ".##..##.", "..####..", "...##...", "..####..", ".##..##.", "##....##",
            ];
            for (y, row) in rows.iter().enumerate() {
                for (x, pixel) in row.bytes().enumerate() {
                    let p = point(px(12.5 + x as f32), px(5.5 + y as f32));
                    assert_eq!(white_at(w, p), pixel == b'#', "at {x},{y}");
                }
            }
        },
    );
}

#[gpui::test]
fn aqua_repaints_on_crossing_the_group_even_between_lights(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    struct Lights(Rc<Cell<usize>>);
    impl gpui::Render for Lights {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            let group = rect(10., 5., 56., 14.);
            let skin = sample(Style::Aqua, false).0;
            let state = WindowState::default();
            div().size_full().children(
                captions(Family::Gel, rect(2., 1., 100., 22.))
                    .into_iter()
                    .map(|(caption, b)| {
                        let face = caption_art(caption, group, skin, state);
                        placed(b).id(("light", caption as usize)).child(face)
                    }),
            )
        }
    }
    let draws = Rc::new(Cell::new(0));
    let (_, cx) = cx.add_window_view(|_, _| Lights(draws.clone()));
    let keys = Modifiers::default();
    let at = |x| point(px(x), px(12.));
    let symbols = |cx: &mut VisualTestContext| cx.update(|w, _| w.rendered_scene().paths.len());
    cx.simulate_mouse_move(at(80.), None, keys);
    assert_eq!(symbols(cx), 0);
    cx.simulate_mouse_move(at(27.), None, keys);
    assert_eq!(symbols(cx), 5, "cross, minus and plus");
    let before = draws.get();
    cx.simulate_mouse_move(at(28.), None, keys);
    assert_eq!(draws.get(), before, "moving inside a gap changes nothing");
    cx.simulate_mouse_down(at(17.), MouseButton::Left, keys);
    cx.simulate_mouse_down(at(17.), MouseButton::Right, keys);
    let held = draws.get();
    cx.simulate_mouse_up(at(17.), MouseButton::Right, keys);
    assert_eq!(
        draws.get(),
        held,
        "a secondary release must not lift the light"
    );
    cx.simulate_mouse_move(at(27.), MouseButton::Left, keys);
    assert!(draws.get() > held, "leaving the held light must raise it");
    assert_eq!(symbols(cx), 5);
    cx.simulate_mouse_move(at(80.), MouseButton::Left, keys);
    assert_eq!(symbols(cx), 0);
    cx.simulate_mouse_up(at(80.), MouseButton::Left, keys);
}

// GPUI's test font has no rasterized glyphs. An inherited underline exposes
// the position and ink of each title run, including any offset shadow.
struct Header(Skin, f32);

impl gpui::Render for Header {
    fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let splitter = (self.0.scheme.style == Style::Fluent && self.1 > 0.)
            .then(|| div().id("splitter").w(px(8.)).bg(rgb(0xabcdef)));
        let body = div().into_any_element();
        wrap(body, self.0, self.1, w, false, None, splitter).underline()
    }
}

#[gpui::test]
fn breeze_activation_changes_the_title_ink_header_and_separator(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let skin = sample(Style::Breeze, false).0;
    let (_, cx) = cx.add_window_view(|_, _| Header(skin, 0.));
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    for (ink, header, line) in [
        (skin.palette.ink, 0xdee0e2, 0xc8cacc),
        (skin.palette.muted, 0xeff0f1, 0xd7d8d9),
    ] {
        cx.update(|w, _| {
            let scale = w.scale_factor();
            let width = f32::from(w.viewport_size().width);
            let scene = w.rendered_scene();
            assert_eq!(scene.underlines.len(), 1);
            assert_eq!(scene.underlines[0].color, ink);
            let band = rect(0., 0., width, 30.).scale(scale);
            let corners = Corners {
                top_left: px(4.),
                top_right: px(4.),
                ..Default::default()
            };
            assert!(scene.quads.iter().any(|q| q.bounds == band
                && q.corner_radii == corners.scale(scale)
                && q.background.as_solid() == Some(rgb(header))));
            let bottom = rect(0., 29., width, 1.).scale(scale);
            assert!(scene
                .quads
                .iter()
                .any(|q| q.bounds == bottom && q.background.as_solid() == Some(rgb(line))));
        });
        cx.deactivate_window();
    }
}

#[gpui::test]
fn only_xp_and_light_aqua_offset_a_second_copy_of_the_title(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| Header(sample(Style::Luna, false).0, 0.));
    for (style, dark, shadow) in [
        (Style::Luna, false, Some((1., rgb(0x0f1089).opacity(0.85)))),
        (Style::Luna, true, Some((1., rgb(0x0f1089).opacity(0.85)))),
        (Style::Aqua, false, Some((0., Hsla::white().opacity(0.63)))),
        (Style::Aqua, true, None),
        (Style::Fluent, false, None),
    ] {
        view.write(cx, Header(sample(style, dark).0, 0.));
        cx.run_until_parked();
        cx.update(|w, _| {
            let lines = w.painted_underlines();
            assert_eq!(
                lines.len(),
                1 + usize::from(shadow.is_some()),
                "{style:?} dark={dark}"
            );
            if let Some((dx, color)) = shadow {
                let shade = lines
                    .iter()
                    .find(|l| l.color == color)
                    .expect("title shadow");
                let text = lines.iter().find(|l| l.color != color).expect("title ink");
                assert_eq!(
                    shade.bounds.origin - text.bounds.origin,
                    point(px(dx), px(1.)).scale(w.scale_factor())
                );
            }
            assert!(w.rendered_scene().shadows.is_empty());
        });
    }
}

#[gpui::test]
fn title_icons_keep_all_three_faces_readable_on_classic_coloured_bars(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| Header(sample(Style::Luna, false).0, 0.));
    for style in [Style::Retro, Style::Luna] {
        for dark in [false, true] {
            let scheme = theme::Scheme {
                style,
                tint_window_bar: true,
                ..Default::default()
            };
            let palette = Palette::of(scheme, dark);
            view.write(cx, Header(Skin { scheme, palette }, 0.));
            for active in [true, false] {
                if active {
                    cx.update(|w, _| w.activate_window());
                } else {
                    cx.deactivate_window();
                }
                let bar = if active {
                    palette.bar
                } else if style == Style::Retro {
                    retro_title(palette, false).0
                } else {
                    // The blue band behind the cube, washed toward the inactive colour.
                    lerp(
                        rgb(0x0055e5),
                        if dark { rgb(0x3c4250) } else { rgb(0xcbc2dc) },
                        0.6,
                    )
                };
                cx.run_until_parked();
                cx.update(|w, _| {
                    let mut paths = Vec::new();
                    for path in &w.rendered_scene().paths {
                        path.append_to(&mut paths, &mut Vec::new(), &mut Vec::new());
                    }
                    paths.retain(|p| p.bounds.center().x.0 < 32. * w.scale_factor());
                    let [rim, top, left, right, seam, fold] = paths.as_slice() else {
                        panic!("expected the silhouette, three faces and folded tape on {style:?}");
                    };
                    let edge = rim.color.as_solid().expect("package edge");
                    let lid = top.color.as_solid().expect("package lid");
                    assert_eq!(edge, rgb(0x051747));
                    assert_eq!(lid, Hsla::white());
                    assert_eq!(left.color, shade::gradient(rgb(0x84bafb), rgb(0x4593ef)));
                    assert_eq!(right.color, shade::gradient(rgb(0xd9faff), rgb(0x92d0ff)));
                    assert_eq!(seam.color.as_solid(), Some(rgb(0xaacdff)));
                    assert_eq!(fold.color.as_solid(), Some(rgb(0x5596d6)));
                    // On dark bars the lit faces carry the shape. On light bars
                    // the full silhouette does. Each face must also clear its rim.
                    for face in [
                        lid,
                        rgb(0x84bafb),
                        rgb(0x4593ef),
                        rgb(0xd9faff),
                        rgb(0x92d0ff),
                    ] {
                        assert!(theme::contrast(face, edge) >= 3.);
                    }
                    assert!(
                        theme::contrast(lid, bar).max(theme::contrast(edge, bar)) >= 3.,
                        "{style:?} dark={dark} active={active}"
                    );
                    let scale = w.scale_factor();
                    let origin = rim.bounds.origin;
                    for (part, shape) in [
                        (rim, rect(0., 0., 14., 16.)),
                        (top, rect(1., 1., 12., 6.4)),
                        (left, rect(1., 4.2, 6., 10.7)),
                        (right, rect(7., 4.2, 6., 10.7)),
                        (seam, rect(3., 2., 8., 4.35)),
                        (fold, rect(9., 5.25, 2., 4.75)),
                    ] {
                        let target = shape.scale(scale);
                        let offset = part.bounds.origin - origin;
                        for (actual, expected) in [
                            (offset.x, target.origin.x),
                            (offset.y, target.origin.y),
                            (part.bounds.size.width, target.size.width),
                            (part.bounds.size.height, target.size.height),
                        ] {
                            assert!(
                                (actual.0 - expected.0).abs() < 0.01,
                                "{actual:?} {expected:?}"
                            );
                        }
                    }
                });
            }
        }
    }
}

#[gpui::test]
fn logos_keep_their_insets_and_glass_glows_behind_one_line(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    use crate::settings::Accent::{Blue, Green};
    let (view, cx) = cx.add_window_view(|_, _| Header(sample(Style::Fluent, false).0, 0.));
    // The left face starts 2px from the left and 4.5px from the top of the logo.
    for (style, dark, accent, x, y, color) in [
        (Style::Fluent, false, Green, 15., 13.5, 0x1d7a46),
        (Style::Breeze, true, Green, 9., 11.5, 0x72d39b),
        (Style::Glass, true, Blue, 10., 11.5, 0x2563eb),
        (Style::Glass, false, Blue, 6., 11.5, 0x2563eb),
    ] {
        let scheme = theme::Scheme {
            style,
            accent,
            ..Default::default()
        };
        let skin = Skin {
            scheme,
            palette: Palette::of(scheme, dark),
        };
        if style == Style::Glass && !dark {
            cx.update(|w, _| w.toggle_fullscreen());
        }
        view.write(cx, Header(skin, 0.));
        cx.run_until_parked();
        cx.update(|w, _| {
            let scene = w.rendered_scene();
            let mut paints = Vec::new();
            for path in &scene.paths {
                path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
            }
            let face = rect(x, y, 6., 10.5).scale(w.scale_factor());
            assert!(
                paints
                    .iter()
                    .any(|p| p.bounds == face && p.color.as_solid() == Some(rgb(color))),
                "{style:?} dark={dark}"
            );
            if style == Style::Glass {
                let glow = if dark {
                    Hsla::black().opacity(0.6)
                } else {
                    Hsla::white().opacity(0.9)
                };
                let shadow = scene
                    .shadows
                    .iter()
                    .find(|s| s.color == glow)
                    .expect("glass title glow");
                // A 15.5px line plus three pixels of spread on either side.
                assert!((shadow.shape_bounds.size.height.0 / w.scale_factor() - 21.5).abs() <= 1.);
            }
        });
    }
}

#[gpui::test]
fn desktop_rims_and_the_retro_bevel_disappear_in_fullscreen(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| Header(sample(Style::Retro, false).0, 0.));
    for fullscreen in [false, true] {
        if fullscreen {
            cx.update(|w, _| w.toggle_fullscreen());
        }
        for (style, edge) in [
            (Style::Aqua, gray(0x7c)),
            (Style::Breeze, rgb(0xb2b3b5)),
            (Style::Adwaita, Hsla::black().opacity(0.16)),
            (Style::Retro, Hsla::white()),
        ] {
            view.write(cx, Header(sample(style, false).0, 0.));
            cx.run_until_parked();
            cx.update(|w, _| {
                let full = Rect::new(Default::default(), w.viewport_size()).scale(w.scale_factor());
                let raised = w.rendered_scene().quads.iter().any(|q| {
                    if style == Style::Retro {
                        q.bounds.origin == full.origin
                            && q.bounds.size.width == full.size.width
                            && q.bounds.size.height == px(1.).scale(w.scale_factor())
                            && q.background.as_solid() == Some(edge)
                    } else {
                        q.bounds == full
                            && q.border_color == edge
                            && q.border_widths.top == px(1.).scale(w.scale_factor())
                    }
                });
                assert_eq!(raised, !fullscreen, "{style:?}");
            });
        }
    }
}

#[gpui::test]
fn sidebar_and_splitter_meet_the_page_at_the_bottom_of_a_seamless_title(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| Header(sample(Style::Adwaita, false).0, 0.));
    for (style, width, sidebar) in [
        (Style::Adwaita, 0., None),
        (Style::Adwaita, 120., Some(rect(1., 0., 120., 47.))),
        (Style::Breeze, 120., None),
        (Style::Fluent, 120., Some(rect(1., 1., 120., 32.))),
    ] {
        view.write(cx, Header(sample(style, false).0, width));
        cx.run_until_parked();
        cx.update(|w, _| {
            let scale = w.scale_factor();
            let quads = &w.rendered_scene().quads;
            let pane = quads.iter().find(|q| {
                q.bounds.left() == px(1.).scale(scale)
                    && q.bounds.top() <= px(1.).scale(scale)
                    && q.bounds.size.width <= px(120.).scale(scale)
            });
            assert_eq!(
                pane.map(|q| q.bounds),
                sidebar.map(|b| b.scale(scale)),
                "{style:?}"
            );
            if style == Style::Fluent {
                let split = quads
                    .iter()
                    .find(|q| q.background.as_solid() == Some(rgb(0xabcdef)))
                    .expect("sidebar handle");
                assert_eq!(split.bounds, rect(117., 1., 8., 32.).scale(scale));
            }
        });
    }
}
