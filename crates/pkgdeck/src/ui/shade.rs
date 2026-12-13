//! Native GPUI primitives shared by the control skins and the window frame.

use gpui::{
    canvas, fill, linear_color_stop, linear_gradient, outline, point, px, size, Background, Bounds,
    Canvas, ContentMask, Corners, Hsla, LineCap, LineJoin, PathBuilder, PathStyle, Pixels, Point,
    StrokeOptions, Styled, Window,
};

pub(super) type Rect = Bounds<Pixels>;

/// An absolute canvas leaves layout and input to the surrounding element.
pub(super) fn art(draw: impl FnOnce(Rect, &mut Window) + 'static) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if bounds.size.width > px(0.) && bounds.size.height > px(0.) {
                draw(bounds, window);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub(super) fn rect(x: f32, y: f32, width: f32, height: f32) -> Rect {
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

pub(super) fn frame(
    window: &mut Window,
    bounds: Rect,
    radius: impl Into<Corners<Pixels>>,
    width: f32,
    color: Hsla,
) {
    window.paint_quad(
        outline(bounds, color, Default::default())
            .corner_radii(radius)
            .border_widths(px(width)),
    );
}

pub(super) fn gradient(top: Hsla, bottom: Hsla) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(top, 0.),
        linear_color_stop(bottom, 1.),
    )
}

pub(super) fn across(left: Hsla, right: Hsla) -> Background {
    linear_gradient(
        90.,
        linear_color_stop(left, 0.),
        linear_color_stop(right, 1.),
    )
}

/// GPUI gradients take two stops. Clip each interval of the same rounded
/// quad to its own band, keeping hard transitions at repeated stops.
pub(super) fn bands(
    window: &mut Window,
    bounds: Rect,
    radius: impl Into<Corners<Pixels>>,
    stops: &[(f32, Hsla)],
) {
    let corners = radius.into();
    for pair in stops.windows(2) {
        let [(a, from), (b, to)] = [pair[0], pair[1]];
        if a >= b {
            continue;
        }
        let mut clip = bounds;
        clip.origin.y += bounds.size.height * a;
        clip.size.height = bounds.size.height * (b - a);
        let color = linear_gradient(180., linear_color_stop(from, a), linear_color_stop(to, b));
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            window.paint_quad(fill(bounds, color).corner_radii(corners));
        });
    }
}

pub(super) fn stroke(width: f32) -> PathBuilder {
    PathBuilder::default().with_style(PathStyle::Stroke(StrokeOptions {
        line_width: width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    }))
}

pub(super) fn paint(window: &mut Window, path: PathBuilder, color: impl Into<Background>) {
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(super) fn line(
    window: &mut Window,
    center: Point<Pixels>,
    points: &[(f32, f32)],
    width: f32,
    color: Hsla,
) {
    let mut path = stroke(width);
    for (i, &(x, y)) in points.iter().enumerate() {
        let at = center + point(px(x), px(y));
        if i == 0 {
            path.move_to(at);
        } else {
            path.line_to(at);
        }
    }
    paint(window, path, color);
}

/// Keep a single native image for each caption. A change in scale,
/// accent or state replaces the previous face, including during a drag
/// through the colour picker. GPUI's atlas tracks the image lifetime.
pub(super) fn face<K: PartialEq + 'static>(
    window: &mut Window,
    area: Rect,
    radius: f32,
    key: K,
    draw: impl FnOnce(u32) -> image::RgbaImage,
    fallback: impl FnOnce() -> (Hsla, f32),
) {
    use gpui::RenderImage;
    use std::sync::Arc;

    type CachedFace<K> = ((K, u32), Arc<RenderImage>);

    let side = (f32::from(area.size.width) * window.scale_factor())
        .round()
        .max(1.) as u32;
    let key = (key, side);
    window.with_global_id("face".into(), |id, w| {
        w.with_element_state(id, |old: Option<CachedFace<K>>, w| {
            let image = match old {
                Some((previous, image)) if previous == key => image,
                _ => {
                    let mut image = draw(side);
                    for pixel in image.pixels_mut() {
                        pixel.0.swap(0, 2);
                    }
                    Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
                }
            };
            if let Err(error) =
                w.paint_image(area, area, px(radius).into(), image.clone(), 0, false)
            {
                // An atlas upload can fail even when ordinary quads and paths
                // still work. Keep the control visible and retry on the next paint.
                eprintln!("Could not draw the caption button: {error}");
                let (color, rounding) = fallback();
                w.paint_quad(fill(area, color).corner_radii(px(rounding)));
            }
            ((), (key, image))
        });
    });
}

pub(super) fn cross(window: &mut Window, area: Rect, radius: f32, width: f32, color: Hsla) {
    for d in [-radius, radius] {
        line(
            window,
            area.center(),
            &[(-radius, -d), (radius, d)],
            width,
            color,
        );
    }
}

/// Paint one control in isolation so its quads and paths can be inspected.
#[cfg(test)]
pub(super) fn render_control(build: impl Fn() -> gpui::Div + 'static, check: impl FnOnce(&Window)) {
    use gpui::{Context, Div, IntoElement, Render, TestAppContext, VisualTestContext};

    struct Control<F>(F);
    impl<F: Fn() -> Div + 'static> Render for Control<F> {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            (self.0)().size_full()
        }
    }

    let mut app = TestAppContext::single();
    let _session = crate::ui::scene::TestSession::new(&app);
    let root = app.open_window(size(px(80.), px(24.)), |_, _| Control(build));
    VisualTestContext::from_window(root.into(), &app).update(|w, _| check(w));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, ParentElement};

    #[test]
    fn empty_canvases_skip_drawing_and_bands_meet_at_the_hard_stop() {
        let (white, black) = (Hsla::white(), Hsla::black());
        render_control(
            move || {
                div()
                    .child(art(|_, _| panic!("zero width")).w(px(0.)))
                    .child(art(|_, _| panic!("zero height")).h(px(0.)))
                    .child(art(move |_, w| {
                        bands(
                            w,
                            rect(7., 5., 40., 16.),
                            px(0.),
                            &[(0., white), (0.25, black), (0.25, white), (1., black)],
                        );
                    }))
            },
            |w| {
                let scale = w.scale_factor();
                let quads = w.painted_quads();
                assert_eq!(quads.len(), 2);
                for (clip, start, end) in [
                    (rect(7., 5., 40., 4.), 0., 0.25),
                    (rect(7., 9., 40., 12.), 0.25, 1.),
                ] {
                    let band = quads
                        .iter()
                        .find(|q| q.content_mask.bounds == clip.scale(scale))
                        .expect("the band covers its rows alone");
                    assert_eq!(band.bounds, rect(7., 5., 40., 16.).scale(scale));
                    assert_eq!(
                        band.background,
                        linear_gradient(
                            180.,
                            linear_color_stop(white, start),
                            linear_color_stop(black, end)
                        )
                    );
                }
            },
        );
    }

    #[test]
    fn a_bad_path_does_not_prevent_the_two_round_diagonals_of_a_cross() {
        render_control(
            || {
                div().child(art(|_, w| {
                    // Overflow during the transform makes GPUI reject the path.
                    let mut invalid = PathBuilder::default();
                    invalid.move_to(point(px(2.), px(3.)));
                    invalid.line_to(point(px(4.), px(5.)));
                    invalid.scale(f32::MAX);
                    paint(w, invalid, Hsla::black());
                    cross(w, rect(18., 2., 24., 18.), 5., 2., Hsla::white());
                }))
            },
            |w| {
                let scale = w.scale_factor();
                let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
                for path in &w.rendered_scene().paths {
                    path.append_to(&mut paints, &mut curves, &mut tiles);
                }
                assert_eq!(paints.len(), 2);
                for path in paints {
                    assert_eq!(path.color.as_solid(), Some(Hsla::white()));
                    let b = path.bounds;
                    // Round caps extend one pixel beyond each endpoint.
                    for (actual, expected) in [
                        (b.left(), 24.),
                        (b.right(), 36.),
                        (b.top(), 5.),
                        (b.bottom(), 17.),
                    ] {
                        assert!((actual.0 / scale - expected).abs() < 0.05);
                    }
                }
                for direction in [-1., 1.] {
                    assert!(
                        curves.iter().any(|edge| {
                            (edge.p1.x - edge.p0.x) * direction > 9. * scale
                                && edge.p1.y - edge.p0.y > 9. * scale
                        }),
                        "both diagonals must be present"
                    );
                }
            },
        );
    }
}
