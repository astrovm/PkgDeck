//! Aqua's traffic lights, shaded pixel by pixel from columns measured on
//! screenshots of Tiger: a dark rim, a white cap of light at
//! the top, a deep hue that glows brighter toward the bottom.

use super::frame::{Caption, Press, WindowState};
use super::shade::{self, Rect};
use super::skin::rgb;
use gpui::Window;
use image::{Rgba, RgbaImage};

/// One light's colours: a column through its middle, top to bottom, and
/// the rim at its sides.
struct Light {
    column: [u32; 14],
    side: u32,
}

/// Tiger's lights.
const TIGER: [Light; 3] = [
    Light {
        column: [
            0x131313, 0x999090, 0xe5dede, 0xdfb4b5, 0xc5635e, 0xc34a43, 0xd56056, 0xea7870,
            0xf88d84, 0xfa9d93, 0xfaa89f, 0xf9b5aa, 0xdf9f97, 0x7f4e46,
        ],
        side: 0x591014,
    },
    Light {
        column: [
            0x251113, 0xa39090, 0xe7dede, 0xead2b8, 0xe1a74e, 0xe89e28, 0xf5b13e, 0xfac557,
            0xfdd96a, 0xffec79, 0xfffa84, 0xfdfd91, 0xe6e480, 0x858135,
        ],
        side: 0x7a3013,
    },
    Light {
        column: [
            0x131313, 0x909190, 0xdde1e0, 0xc3d8b8, 0x85b552, 0x75b12d, 0x88c341, 0xa0d85b,
            0xb5eb6f, 0xc4fc7e, 0xd1ff8a, 0xdbfd95, 0xc2e282, 0x668138,
        ],
        side: 0x1b3d12,
    },
];

/// A light in a window that isn't in front: clear grey.
const ASLEEP: Light = Light {
    column: [
        0x646464, 0xa0a0a0, 0xdadada, 0xd2d2d2, 0xbbbbbb, 0xc4c4c4, 0xd2d2d2, 0xdcdcdc, 0xe5e5e5,
        0xe7e7e7, 0xe8e8e8, 0xefefef, 0xdfdfdf, 0xa6a6a6,
    ],
    side: 0x878787,
};

/// How a light shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    Lit,
    Pressed,
    Asleep,
}

fn channels(color: u32) -> [f32; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8].map(f32::from)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t)
}

fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The light's colour at `(u, v)`, both -1 to 1 across it, or `None`
/// outside it. Fitted to the screenshots.
fn shade(light: &Light, u: f32, v: f32) -> Option<[f32; 3]> {
    let r = u.hypot(v);
    if r > 1.0 {
        return None;
    }
    let column = light.column.map(channels);
    let side = channels(light.side);
    // The hue, deepest just under the cap, brightest near the bottom.
    let row = (v + 1.0) / 2.0 * 14.0 - 0.5;
    let body = if row <= 5.0 {
        column[5]
    } else if row >= 12.0 {
        column[12]
    } else {
        let i = row as usize;
        mix(column[i], column[i + 1], row - i as f32)
    };
    // Darker toward the sides, less so where the bottom glows.
    let edge = smoothstep(0.2, 1.25, r) * (1.0 - 1.55 * v.max(0.0));
    let mut color = mix(body, side, edge.max(0.0));
    // The cap of light at the top.
    let (cy, cw, ch) = (-0.62, 0.6, 0.24);
    let d = (u / cw).hypot((v - cy) / ch);
    if d < 1.0 {
        let t = (v - (cy - ch)) / (2.0 * ch);
        let alpha = (0.95 + (0.65 - 0.95) * t) * (1.0 - smoothstep(0.75, 1.0, d));
        color = mix(color, mix([255.0; 3], body, 0.15), alpha);
    }
    // The rim: black at the top, the hue's dark at the sides, lighter
    // at the bottom.
    let width = 0.24;
    if r > 1.0 - width {
        let rim = if v < 0.0 {
            mix(side, column[0], -v)
        } else {
            mix(side, column[13], v)
        };
        color = mix(color, rim, smoothstep(1.0 - width, 1.0 - width * 0.4, r));
    }
    Some(color)
}

/// The light drawn `size` pixels across, smoothed at its edge.
fn image(light: &Light, side: u32, dim: f32) -> RgbaImage {
    const SAMPLES: u32 = 4;
    RgbaImage::from_fn(side, side, |x, y| {
        let mut sum = [0.0; 3];
        let mut hits = 0;
        for sy in 0..SAMPLES {
            for sx in 0..SAMPLES {
                let u = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / side as f32 * 2.0 - 1.0;
                let v = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / side as f32 * 2.0 - 1.0;
                if let Some(color) = shade(light, u, v) {
                    sum = [0, 1, 2].map(|i| sum[i] + color[i]);
                    hits += 1;
                }
            }
        }
        let cover = hits as f32 / (SAMPLES * SAMPLES) as f32;

        // GPUI takes straight alpha. Average only the covered samples.
        let [r, g, b] = sum.map(|c| (c * dim / hits.max(1) as f32).round() as u8);
        Rgba([r, g, b, (cover * 255.).round() as u8])
    })
}
fn light(caption: Caption, look: Look) -> &'static Light {
    if look == Look::Asleep {
        return &ASLEEP;
    }
    &TIGER[match caption {
        Caption::Close => 0,
        Caption::Minimize => 1,
        Caption::Maximize => 2,
    }]
}

pub(super) fn paint(w: &mut Window, b: Rect, caption: Caption, press: Press, state: WindowState) {
    let look = if press.pressed {
        Look::Pressed
    } else if state.active || press.group {
        Look::Lit
    } else {
        Look::Asleep
    };
    let lamp = light(caption, look);
    shade::face(
        w,
        b,
        0.,
        (caption, look),
        |side| image(lamp, side, if look == Look::Pressed { 0.72 } else { 1. }),
        || (rgb(lamp.column[7]), 7.),
    );
    if !press.group {
        return;
    }
    let ink = rgb(match caption {
        Caption::Close => 0x4d0000,
        Caption::Minimize => 0x995700,
        Caption::Maximize => 0x006500,
    });
    if caption == Caption::Close {
        shade::cross(w, b, 2.6, 1.3, ink);
    } else {
        shade::line(w, b.center(), &[(-3., 0.), (3., 0.)], 1.3, ink);
        if caption == Caption::Maximize {
            shade::line(w, b.center(), &[(0., -3.), (0., 3.)], 1.3, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(light: &Light, u: f32, v: f32) -> [u8; 3] {
        shade(light, u, v)
            .expect("sample inside light")
            .map(|c| c.round() as u8)
    }

    fn near(a: [u8; 3], b: u32, by: u8) -> bool {
        let b = channels(b).map(|c| c as u8);
        (0..3).all(|i| a[i].abs_diff(b[i]) <= by)
    }

    #[test]
    fn the_red_light_keeps_its_top_rim_and_fading_highlight() {
        // Samples from the fitted Tiger close light, rounded to display RGB.
        // The edge of the cap blends both horizontally and vertically.
        let close = &TIGER[0];
        assert_eq!(at(close, 0., -1.), [19, 19, 19]);
        assert_eq!(at(close, 0., -0.8), [198, 175, 174]);
        assert_eq!(at(close, 0.4, -0.47), [175, 88, 85]);
        assert_eq!(at(close, 0.78, -0.28), [100, 27, 29]);
    }

    #[test]
    fn lights_follow_the_screenshots() {
        for light in &TIGER {
            // Round, and nothing outside.
            assert!(shade(light, 0.75, 0.75).is_none());
            assert!(shade(light, 0.0, 0.99).is_some());
            // The middle row of the column, the glow near the bottom
            // and the cap of light near the top.
            let middle = (7.5 / 14.0) * 2.0 - 1.0;
            assert!(near(at(light, 0.0, middle), light.column[7], 6));
            let glow = (10.5 / 14.0) * 2.0 - 1.0;
            assert!(near(at(light, 0.0, glow), light.column[10], 12));
            let cap = at(light, 0.0, -0.7);
            let deep = at(light, 0.0, -0.2);
            assert!(
                cap.map(u32::from).iter().sum::<u32>() > deep.map(u32::from).iter().sum::<u32>()
            );
            // Darker at the rim than inside.
            let rim = at(light, 0.97, 0.0);
            let inside = at(light, 0.0, 0.0);
            assert!(
                rim.map(u32::from).iter().sum::<u32>() < inside.map(u32::from).iter().sum::<u32>()
            );
        }
    }

    #[test]
    fn images_are_smooth_round_and_dim_when_pressed() {
        let lit = image(&TIGER[0], 28, 1.);
        let down = image(&TIGER[0], 28, 0.72);
        assert_eq!(lit[(0, 0)][3], 0);
        assert_eq!(lit[(14, 14)][3], 255);
        assert!(lit.pixels().any(|p| (1..255).contains(&p[3])));
        assert!(down[(14, 14)][0] < lit[(14, 14)][0]);
        assert_eq!(down[(14, 14)][3], 255);

        for y in 0..28 {
            for x in 0..14 {
                assert_eq!(lit[(x, y)][3], lit[(27 - x, y)][3], "x symmetry ({x},{y})");
                assert_eq!(lit[(y, x)][3], lit[(y, 27 - x)][3], "y symmetry ({y},{x})");
            }
        }
        let area: f32 = lit.pixels().map(|p| f32::from(p[3]) / 255.).sum();
        assert!(
            (area - std::f32::consts::PI * 14. * 14.).abs() < 2.,
            "disc area {area}"
        );

        let center = lit[(14, 14)];
        assert!(
            near([center[0], center[1], center[2]], TIGER[0].column[7], 10),
            "{center:?}"
        );
        for c in 0..3 {
            let dimmed = (f32::from(center[c]) * 0.72).round() as u8;
            assert!(
                down[(14, 14)][c].abs_diff(dimmed) <= 2,
                "channel {c}: {:?} vs {center:?}",
                down[(14, 14)]
            );
        }

        // Antialiased edge pixels keep straight-alpha rim colour rather than darkening.
        let mut partial_bottom = 0;
        for x in 0..28 {
            let p = lit[(x, 27)];
            if (1..255).contains(&p[3]) {
                partial_bottom += 1;
                assert!(
                    near([p[0], p[1], p[2]], TIGER[0].column[13], 10),
                    "bottom rim at x={x}: {p:?}"
                );
            }
        }
        assert!(partial_bottom > 0);
    }

    #[test]
    fn asleep_lights_are_grey_and_others_take_their_hue() {
        for caption in [Caption::Close, Caption::Minimize, Caption::Maximize] {
            let grey = at(light(caption, Look::Asleep), 0.0, 0.0);
            assert!(grey[0].abs_diff(grey[1]) <= 2 && grey[1].abs_diff(grey[2]) <= 2);
            let hue = at(light(caption, Look::Lit), 0.0, 0.0);
            let spread = hue.iter().max().expect("three channels")
                - hue.iter().min().expect("three channels");
            assert!(spread > 60, "{caption:?} {hue:?}");
        }
        // Red, then yellow, then green.
        let lit = |caption| at(light(caption, Look::Lit), 0.0, 0.0);
        assert!(lit(Caption::Close)[0] > lit(Caption::Close)[1]);
        assert!(lit(Caption::Minimize)[0] > 200 && lit(Caption::Minimize)[1] > 150);
        assert!(lit(Caption::Maximize)[1] > lit(Caption::Maximize)[0]);
    }

    #[derive(Clone)]
    struct Surface {
        width: u32,
        height: u32,
        bgra: Vec<u8>,
    }

    impl Surface {
        fn rgba(&self, x: u32, y: u32) -> [u8; 4] {
            let i = ((y * self.width + x) * 4) as usize;
            [
                self.bgra[i + 2],
                self.bgra[i + 1],
                self.bgra[i],
                self.bgra[i + 3],
            ]
        }
    }

    #[derive(Default)]
    struct CapturingAtlas {
        inner: gpui::HeadlessAtlas,
        reject_images: bool,
        surfaces: std::sync::Mutex<std::collections::HashMap<gpui::AtlasTextureId, Surface>>,
    }

    impl CapturingAtlas {
        fn surface(&self, id: gpui::AtlasTextureId) -> Surface {
            self.surfaces
                .lock()
                .expect("atlas lock")
                .get(&id)
                .cloned()
                .expect("uploaded traffic light texture")
        }
    }

    impl gpui::PlatformAtlas for CapturingAtlas {
        fn get_or_insert_with<'a>(
            &self,
            key: gpui::AtlasKey,
            build: &mut dyn FnMut() -> gpui::Result<
                Option<(gpui::Size<gpui::DevicePixels>, std::borrow::Cow<'a, [u8]>)>,
            >,
        ) -> gpui::Result<Option<gpui::AtlasTile>> {
            if self.reject_images && matches!(key, gpui::AtlasKey::Image(_)) {
                return Err(std::io::Error::other("image upload failed").into());
            }
            let mut captured = None;
            let tile = gpui::PlatformAtlas::get_or_insert_with(&self.inner, key, &mut || {
                let built = build()?;
                if let Some((size, bytes)) = &built {
                    captured = Some(Surface {
                        width: size.width.0 as u32,
                        height: size.height.0 as u32,
                        bgra: bytes.to_vec(),
                    });
                }
                Ok(built)
            })?;
            if let (Some(tile), Some(surface)) = (tile, captured) {
                self.surfaces
                    .lock()
                    .expect("atlas lock")
                    .insert(tile.texture_id, surface);
            }
            Ok(tile)
        }

        fn remove(&self, key: &gpui::AtlasKey) {
            gpui::PlatformAtlas::remove(&self.inner, key);
        }

        fn remove_where(&self, predicate: &mut dyn FnMut(&gpui::AtlasKey) -> bool) {
            gpui::PlatformAtlas::remove_where(&self.inner, predicate);
        }

        fn texture_bytes(&self, texture_id: gpui::AtlasTextureId) -> usize {
            gpui::PlatformAtlas::texture_bytes(&self.inner, texture_id)
        }

        fn take_glyphs_invalidated(&self) -> bool {
            gpui::PlatformAtlas::take_glyphs_invalidated(&self.inner)
        }
    }

    struct AtlasRenderer(std::sync::Arc<CapturingAtlas>);

    impl gpui::PlatformHeadlessRenderer for AtlasRenderer {
        fn render_scene_to_image(
            &mut self,
            _scene: &gpui::Scene,
            size: gpui::Size<gpui::DevicePixels>,
        ) -> gpui::Result<RgbaImage> {
            Ok(RgbaImage::new(
                size.width.0.max(1) as u32,
                size.height.0.max(1) as u32,
            ))
        }

        fn render_scene(
            &mut self,
            _scene: &gpui::Scene,
            _size: gpui::Size<gpui::DevicePixels>,
        ) -> gpui::Result<()> {
            Ok(())
        }

        fn sprite_atlas(&self) -> std::sync::Arc<dyn gpui::PlatformAtlas> {
            self.0.clone()
        }
    }

    fn render_light(
        reject_images: bool,
        draw: impl Fn(&mut Window) + Copy + 'static,
        check: impl FnOnce(&Window, &CapturingAtlas),
    ) {
        use gpui::{
            div, px, size, AppContext as _, Context, HeadlessAppContext, IntoElement,
            NoopTextSystem, ParentElement, PlatformHeadlessRenderer, Render, Styled,
        };
        use std::sync::Arc;

        struct Control<F>(F);
        impl<F: Fn(&mut Window) + Copy + 'static> Render for Control<F> {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let draw = self.0;
                div().size_full().child(shade::art(move |_, w| draw(w)))
            }
        }

        let atlas = Arc::new(CapturingAtlas {
            reject_images,
            ..CapturingAtlas::default()
        });
        let shared = atlas.clone();
        let mut app = HeadlessAppContext::with_platform(
            Arc::new(NoopTextSystem::new()),
            Arc::new(()),
            move || {
                let renderer: Box<dyn PlatformHeadlessRenderer> =
                    Box::new(AtlasRenderer(shared.clone()));
                Ok(Some(renderer))
            },
        );
        let root = app
            .open_window(size(px(80.), px(24.)), |_, cx| cx.new(|_| Control(draw)))
            .expect("open headless window");
        app.update_window(root.into(), |_, w, _| {
            check(w, &atlas);
            w.remove_window();
        })
        .expect("inspect headless window");
        app.run_until_parked();
    }

    fn assert_face_sprite(w: &Window, atlas: &CapturingAtlas, b: Rect) -> [u8; 4] {
        let scale = w.scale_factor();
        let scene = w.rendered_scene();
        assert_eq!(scene.polychrome_sprites.len(), 1);
        let sprite = scene.polychrome_sprites[0];
        assert_eq!(sprite.bounds, b.scale(scale));
        assert_eq!(sprite.corner_radii, gpui::Corners::default());
        assert_eq!(sprite.tile.bounds.size, b.size.to_device_pixels(scale));
        let surface = atlas.surface(sprite.tile.texture_id);
        let side = sprite.tile.bounds.size.width.0 as u32;
        assert_eq!((surface.width, surface.height), (side, side));
        assert_eq!(surface.rgba(0, 0)[3], 0);
        let center = surface.rgba(side / 2, side / 2);
        assert_eq!(center[3], 255);
        center
    }

    fn assert_symbol_above_disc(w: &Window) {
        let batches: Vec<_> = w.rendered_scene().batches().collect();
        let disc = batches
            .iter()
            .position(|batch| matches!(batch, gpui::PrimitiveBatch::PolychromeSprites { .. }))
            .expect("traffic light disc batch");
        let symbol = batches
            .iter()
            .position(|batch| matches!(batch, gpui::PrimitiveBatch::Paths(_)))
            .expect("traffic light symbol batch");
        assert!(disc < symbol, "symbol must paint over the traffic light");
    }

    fn assert_bars(w: &Window, expected: &[Rect], ink: gpui::Hsla) {
        let scale = w.scale_factor();
        let mut paints = Vec::new();
        for path in &w.rendered_scene().paths {
            path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
        }
        assert_eq!(paints.len(), expected.len());
        for (paint, bounds) in paints.iter().zip(expected) {
            assert_eq!(paint.color.as_solid(), Some(ink));
            let b = paint.bounds;
            for (actual, want) in [
                (b.left(), bounds.left()),
                (b.right(), bounds.right()),
                (b.top(), bounds.top()),
                (b.bottom(), bounds.bottom()),
            ] {
                assert!(
                    (actual.0 / scale - f32::from(want)).abs() < 0.17,
                    "stroke {b:?}, expected {bounds:?} at {scale}x"
                );
            }
        }
    }

    #[test]
    fn traffic_lights_wake_on_focus_or_group_hover_and_dim_when_pressed() {
        use crate::ui::adwaita::paint_tests::{assert_cross, state, REST};
        use crate::ui::shade::rect;

        let b = rect(8., 5., 14., 14.);
        let group = Press {
            group: true,
            ..REST
        };
        let pressed = Press {
            pressed: true,
            ..group
        };
        let mut lit_center: Option<[u8; 3]> = None;
        for (active, press, expect_symbol) in [
            (false, REST, false),
            (true, REST, false),
            (false, group, true),
            (true, pressed, true),
        ] {
            render_light(
                false,
                move |w| paint(w, b, Caption::Close, press, state(active, false)),
                |w, atlas| {
                    let center = assert_face_sprite(w, atlas, b);
                    let color = [center[0], center[1], center[2]];
                    if press.pressed {
                        let base = lit_center.expect("lit reference");
                        for c in 0..3 {
                            let dimmed = (f32::from(base[c]) * 0.72).round() as u8;
                            assert!(
                                color[c].abs_diff(dimmed) <= 2,
                                "pressed channel {c}: {color:?} vs {base:?}"
                            );
                        }
                    } else if active || press.group {
                        assert!(near(color, TIGER[0].column[7], 10), "{color:?}");
                        lit_center = Some(color);
                    } else {
                        assert!(near(color, ASLEEP.column[7], 10), "{color:?}");
                        assert!(
                            color[0].abs_diff(color[1]) <= 2 && color[1].abs_diff(color[2]) <= 2
                        );
                    }
                    if expect_symbol {
                        assert_symbol_above_disc(w);
                        assert_eq!(w.rendered_scene().paths.len(), 2);
                        assert_cross(w, b, rgb(0x4d0000), 5.2, 1.3);
                    } else {
                        assert!(w.rendered_scene().paths.is_empty());
                    }
                },
            );
        }
    }

    #[test]
    fn group_hover_paints_each_traffic_lights_hue_and_symbol_above_its_disc() {
        use crate::ui::adwaita::paint_tests::{assert_cross, state, REST};
        use crate::ui::shade::rect;
        use gpui::{px, size};

        let b = rect(8., 5., 14., 14.);
        let group = Press {
            group: true,
            ..REST
        };
        let horizontal = Rect::centered_at(b.center(), size(px(7.3), px(1.3)));
        let vertical = Rect::centered_at(b.center(), size(px(1.3), px(7.3)));
        for (caption, expected_hue) in [
            (Caption::Close, TIGER[0].column[7]),
            (Caption::Minimize, TIGER[1].column[7]),
            (Caption::Maximize, TIGER[2].column[7]),
        ] {
            render_light(
                false,
                move |w| paint(w, b, caption, group, state(false, false)),
                |w, atlas| {
                    let center = assert_face_sprite(w, atlas, b);
                    assert!(
                        near([center[0], center[1], center[2]], expected_hue, 10),
                        "{caption:?}: {center:?}"
                    );
                    assert_symbol_above_disc(w);
                    match caption {
                        Caption::Close => {
                            assert_eq!(w.rendered_scene().paths.len(), 2);
                            assert_cross(w, b, rgb(0x4d0000), 5.2, 1.3);
                        }
                        Caption::Minimize => assert_bars(w, &[horizontal], rgb(0x995700)),
                        Caption::Maximize => assert_bars(w, &[horizontal, vertical], rgb(0x006500)),
                    }
                },
            );
        }
    }

    #[test]
    fn a_failed_image_upload_leaves_the_traffic_light_visible() {
        use crate::ui::adwaita::paint_tests::{assert_cross, assert_disc, state, REST};
        let b = shade::rect(9., 5., 14., 14.);
        let hovered = Press {
            group: true,
            ..REST
        };
        render_light(
            true,
            move |w| paint(w, b, Caption::Close, hovered, state(true, false)),
            |w, _| {
                assert!(w.rendered_scene().polychrome_sprites.is_empty());
                assert_disc(w, b, rgb(0xea7870), 7.);
                assert_cross(w, b, rgb(0x4d0000), 5.2, 1.3);
            },
        );
    }

    #[test]
    fn a_failed_image_upload_keeps_luna_caption_symbols_on_their_own_faces() {
        use crate::settings::Style;
        use crate::ui::{
            adwaita::paint_tests::{skin, state, REST},
            luna,
        };
        let skin = skin(Style::Luna, false);
        let b = shade::rect(8., 2., 20., 20.);
        for (caption, color) in [
            (Caption::Close, rgb(0xe55f3a)),
            (Caption::Minimize, skin.palette.bar),
        ] {
            render_light(
                true,
                move |w| luna::paint(w, b, caption, REST, state(true, false), skin),
                |w, _| {
                    assert!(w.rendered_scene().polychrome_sprites.is_empty());
                    let area = b.inset(gpui::px(1.)).scale(w.scale_factor());
                    assert!(
                        w.painted_quads().iter().any(|q| {
                            q.bounds == area && q.background.as_solid() == Some(color)
                        }),
                        "{caption:?}"
                    );
                },
            );
        }
    }
}
