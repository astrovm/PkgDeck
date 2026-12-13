//! Windows XP's Luna frame, measured from screenshots of Luna Blue: the
//! title bar row by row, the four-line frame and the caption buttons'
//! colours, lit from the top left. Other accents take the same light and
//! shade in their own colour. In the dark the frame stays Luna's, and
//! windows behind fade to slate rather than XP's pale lilac.

use super::frame::{Caption, Press, WindowState};
use super::shade::{self, Rect};
use super::skin::{channels, Skin};
use super::skin::{lerp, rgb};
use gpui::{fill, px, Corners, Hsla, Pixels, Window};
use image::{Rgba, RgbaImage};

/// Luna Blue's title bar, one colour per row from the window's top.
const TITLE: [u32; 30] = [
    0x0058ee, 0x3f97ff, 0x2b90ff, 0x0372ff, 0x0365f1, 0x005ce9, 0x0058e6, 0x0054e3, 0x0054e3,
    0x0054e3, 0x0055e5, 0x0055e5, 0x0055e5, 0x0055e5, 0x0055e5, 0x0055e5, 0x0055e5, 0x0058ee,
    0x005bf2, 0x005af5, 0x0060f9, 0x0164f9, 0x026afe, 0x026afe, 0x026afe, 0x026afe, 0x0065fd,
    0x0060fc, 0x004de3, 0x0043cf,
];

/// The frame's lines from the outside in.
const FRAME: [u32; 4] = [0x0019cf, 0x0831d9, 0x166aee, 0x0855dd];

/// The blue the measured colours are shades of.
const BLUE: u32 = 0x0054e3;

/// Minimize's and maximize's face, sampled at `ROWS` and `COLS` of the
/// 19-pixel face inside the white border.
const FACE: [[u32; 7]; 8] = [
    [
        0x739af8, 0x608cf7, 0x487af5, 0x3e73f5, 0x336cf4, 0x1f5def, 0x3467e0,
    ],
    [
        0x6590f7, 0x9ab7fa, 0x729af8, 0x628ef7, 0x5283f6, 0x376ef2, 0x1546b9,
    ],
    [
        0x4d7ef6, 0x7099f8, 0x5b86f7, 0x4072f5, 0x2d69f4, 0x2e69f2, 0x1d4cbc,
    ],
    [
        0x376ef4, 0x5785f7, 0x5281f6, 0x3b77f5, 0x226df6, 0x216af3, 0x1649be,
    ],
    [
        0x1e5df3, 0x4276f5, 0x427cf6, 0x347cf6, 0x1e77f8, 0x0d66f4, 0x0641c0,
    ],
    [
        0x0e50ed, 0x2863f0, 0x346cf1, 0x2a70f2, 0x136af4, 0x025af0, 0x003ab9,
    ],
    [
        0x285edf, 0x1b55df, 0x265de0, 0x1e5ee2, 0x0e5be5, 0x014ee2, 0x1f4eb8,
    ],
    [
        0x2856c3, 0x0d3fb6, 0x1445b9, 0x1045be, 0x0641c0, 0x003bbe, 0x1f4eb9,
    ],
];

/// Close's red face, sampled the same way.
const CLOSE: [[u32; 7]; 8] = [
    [
        0xeb8b73, 0xe97b60, 0xe56648, 0xe45f3e, 0xe25633, 0xdc451f, 0xd05334,
    ],
    [
        0xe97f65, 0xf1ac9a, 0xeb8b72, 0xe97c62, 0xe66f52, 0xe15937, 0xaa3315,
    ],
    [
        0xe66a4d, 0xeb8a70, 0xe8765c, 0xe45f40, 0xe25430, 0xdf522e, 0xad3a1d,
    ],
    [
        0xe35937, 0xe87257, 0xe66e52, 0xe55f3a, 0xe55022, 0xe24e21, 0xaf3516,
    ],
    [
        0xdf451e, 0xe46242, 0xe66847, 0xe7643b, 0xea541f, 0xe6440d, 0xb12b06,
    ],
    [
        0xd8370e, 0xdd4c28, 0xe05734, 0xe2552a, 0xe54813, 0xe03802, 0xaa2300,
    ],
    [
        0xcd4928, 0xcc3e1b, 0xcf4726, 0xd2451e, 0xd53d0e, 0xd13001, 0xab3c1f,
    ],
    [
        0xb54428, 0xa62b0d, 0xa93214, 0xae3110, 0xb12a06, 0xae2400, 0xac3c1f,
    ],
];

const ROWS: [f32; 8] = [0.0, 2.0, 5.0, 9.0, 13.0, 16.0, 17.0, 18.0];
const COLS: [f32; 7] = [0.0, 2.0, 5.0, 9.0, 13.0, 16.0, 18.0];

fn luma(color: Hsla) -> f32 {
    let c = color.to_rgb();
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b
}

/// `color`, a shade of Luna's blue, as the same shade of `base`.
pub fn recolor(color: u32, base: Option<Hsla>) -> Hsla {
    let color = rgb(color);
    let Some(base) = base else {
        return color;
    };
    let shift = luma(color) - luma(rgb(BLUE));
    if shift >= 0.0 {
        lerp(
            base,
            Hsla::white(),
            (shift / (1.0 - luma(rgb(BLUE)))).min(1.0),
        )
    } else {
        lerp(base, Hsla::black(), (-shift / luma(rgb(BLUE))).min(1.0))
    }
}

/// The title bar's colours top to bottom, as gradient stops; each
/// measured row keeps its own band.
fn title_stops(base: Option<Hsla>, active: bool, dark: bool) -> Vec<(f32, Hsla)> {
    let rows = TITLE.len() as f32;
    TITLE
        .iter()
        .enumerate()
        .flat_map(|(row, &color)| {
            let color = recolor(color, base);
            // Under the title, another accent darkens until white reads
            // on it; Luna's blue already does.
            let mut color = color;
            if base.is_some() && (4..28).contains(&row) {
                for _ in 0..20 {
                    if super::theme::contrast(Hsla::white(), color) >= 4.5 {
                        break;
                    }
                    color = lerp(color, Hsla::black(), 0.06);
                }
            }
            // Away from the front, the blue washes out.
            let color = if active {
                color
            } else {
                lerp(color, away(dark), 0.6)
            };
            [(row as f32 / rows, color), ((row + 1) as f32 / rows, color)]
        })
        .collect()
}

/// What windows behind wash toward: Luna's pale lilac, or slate in the
/// dark.
fn away(dark: bool) -> Hsla {
    if dark {
        rgb(0x3c4250)
    } else {
        rgb(0xcbc2dc)
    }
}

/// The accent to shade with, or `None` for Luna's own blue.
pub fn base(deep: Hsla) -> Option<Hsla> {
    (deep != rgb(0x2f68d8)).then_some(deep)
}

/// The frame, the title bar and their rounded top corners.
pub(super) fn paint_frame(
    w: &mut Window,
    full: Rect,
    bar: Rect,
    skin: Skin,
    state: WindowState,
    corners: Corners<Pixels>,
) {
    let p = skin.palette;
    let hue = base(p.bar);
    if !state.maximized {
        for (i, &value) in FRAME.iter().enumerate() {
            let color = recolor(value, hue);
            let color = if state.active {
                color
            } else {
                lerp(color, away(p.dark), 0.6)
            };
            w.paint_quad(fill(full.inset(px(i as f32)), color).corner_radii(corners));
        }
    }
    let mut strip = full;
    strip.size.height = bar.size.height;
    shade::bands(w, strip, corners, &title_stops(hue, state.active, p.dark));
}
/// How a button shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Light {
    Rest,
    Hover,
    Down,
    Away,
}

/// The face's colour `x`, `y` pixels into its 19-pixel square, between
/// the samples.
fn sample(face: &[[u32; 7]; 8], x: f32, y: f32) -> [f32; 3] {
    let find = |marks: &[f32], at: f32| {
        let i = marks
            .windows(2)
            .position(|pair| at <= pair[1])
            .unwrap_or(marks.len() - 2);
        let t = ((at - marks[i]) / (marks[i + 1] - marks[i])).clamp(0.0, 1.0);
        (i, t)
    };
    let (row, ty) = find(&ROWS, y);
    let (col, tx) = find(&COLS, x);
    let c = |r: usize, k: usize| {
        let v = face[r][k];
        [(v >> 16) as u8, (v >> 8) as u8, v as u8].map(f32::from)
    };
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    mix(
        mix(c(row, col), c(row, col + 1), tx),
        mix(c(row + 1, col), c(row + 1, col + 1), tx),
        ty,
    )
}

fn image(close: bool, light: Light, base: Option<Hsla>, dark: bool, side: u32) -> RgbaImage {
    let face = if close { &CLOSE } else { &FACE };
    let scale = side as f32 / 19.;
    RgbaImage::from_fn(side, side, |x, y| {
        let [r, g, b] = sample(
            face,
            (x as f32 + 0.5) / scale - 0.5,
            (y as f32 + 0.5) / scale - 0.5,
        );
        let packed = u32::from_be_bytes([0, r as u8, g as u8, b as u8]);
        let color = if close {
            rgb(packed)
        } else {
            recolor(packed, base)
        };
        let color = match light {
            Light::Rest => color,
            Light::Hover => lerp(color, Hsla::white(), 0.2),
            Light::Down => lerp(color, Hsla::black(), 0.22),
            Light::Away => lerp(color, away(dark), 0.55),
        };
        Rgba(channels(color))
    })
}

pub(super) fn paint(
    w: &mut Window,
    b: Rect,
    caption: Caption,
    press: Press,
    state: WindowState,
    skin: Skin,
) {
    let p = skin.palette;
    let light = if press.pressed {
        Light::Down
    } else if press.hovered {
        Light::Hover
    } else if state.active {
        Light::Rest
    } else {
        Light::Away
    };
    let close = caption == Caption::Close;
    let hue = if close { None } else { base(p.bar) };
    shade::face(
        w,
        b.inset(px(1.)),
        2.,
        (close, light, hue, p.dark),
        |side| image(close, light, hue, p.dark, side),
        || (if close { rgb(CLOSE[3][3]) } else { p.bar }, 2.),
    );
    let border = Hsla::white().opacity(if state.active || press.hovered {
        1.
    } else {
        0.78
    });
    shade::frame(w, b, px(3.), 1., border);
    super::frame::windows_glyph(w, b, caption, state.maximized, Hsla::white(), true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activating_the_window_restores_the_frame_and_lights_the_close_button() {
        use crate::model::Page;
        use crate::settings::{Accent, Appearance, Style};
        use crate::ui::scene::{app_with, Fixture};
        use gpui::{Modifiers, MouseButton};

        let app = app_with(
            Page::Installed,
            Style::Luna,
            Appearance::Light,
            serde_json::json!([]),
        );
        let mut view = Fixture::new(app, [800., 600.]);
        let close = view.control("Close window");
        let minimize = view.control("Minimize window");
        let maximize = view.control("Maximize window");
        let faces = |view: &mut Fixture, opacity| {
            view.draw();
            view.cx.update(|w, _| {
                let scale = w.scale_factor();
                let scene = w.rendered_scene();
                let rim = scene
                    .quads
                    .iter()
                    .find(|q| q.bounds == close.scale(scale))
                    .expect("white caption rim");
                assert_eq!(rim.border_color, Hsla::white().opacity(opacity));
                assert_eq!(rim.corner_radii.top_left, px(3.).scale(scale));
                [close, minimize, maximize].map(|button| {
                    let inside = button.inset(px(1.));
                    let sprite = scene
                        .polychrome_sprites
                        .iter()
                        .find(|s| s.bounds == inside.scale(scale))
                        .expect("face just inside the rim");
                    assert_eq!(sprite.corner_radii.top_left, px(2.).scale(scale));
                    assert_eq!(sprite.tile.bounds.size, inside.size.to_device_pixels(scale));
                    sprite.tile.texture_id
                })
            })
        };

        view.cx
            .simulate_mouse_move(close.center(), None, Modifiers::none());
        let inactive_hover = faces(&mut view, 1.)[0];
        view.cx
            .simulate_mouse_move(gpui::point(px(100.), px(100.)), None, Modifiers::none());
        let inactive = faces(&mut view, 0.78)[0];
        assert_ne!(inactive, inactive_hover);
        view.cx.update(|w, _| w.activate_window());
        view.cx.run_until_parked();
        let [active, blue_min, blue_max] = faces(&mut view, 1.);
        assert_ne!(active, inactive);
        assert_eq!(faces(&mut view, 1.)[0], active, "reuse an unchanged face");
        view.cx.update(|w, _| {
            let full = Rect::new(Default::default(), w.viewport_size());
            for (i, color) in FRAME.into_iter().enumerate() {
                let bounds = full.inset(px(i as f32)).scale(w.scale_factor());
                assert!(
                    w.rendered_scene().quads.iter().any(|q| {
                        q.bounds == bounds && q.background.as_solid() == Some(rgb(color))
                    }),
                    "active frame line {i}"
                );
            }
        });
        // Only minimize and maximize take the new accent. Close keeps its red face.
        view.change_app(|app| app.settings.accent = Accent::Green);
        let [red, green_min, green_max] = faces(&mut view, 1.);
        assert_eq!(red, active);
        assert_ne!(green_min, blue_min);
        assert_ne!(green_max, blue_max);
        view.cx
            .simulate_mouse_move(close.center(), None, Modifiers::none());
        let hovered = faces(&mut view, 1.)[0];
        assert_ne!(hovered, active);
        view.cx
            .simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::none());
        assert_ne!(faces(&mut view, 1.)[0], hovered, "pressed overrides hover");
        view.cx.deactivate_window();
    }

    #[test]
    fn the_close_face_stays_red_and_keeps_its_highlight_and_pressed_shade() {
        // Sample just left of the white cross, where the face is visible.
        for (light, expected) in [
            (Light::Rest, [230, 110, 82, 255]),
            (Light::Hover, [235, 139, 117, 255]),
            (Light::Down, [179, 86, 64, 255]),
            (Light::Away, [215, 156, 158, 255]),
        ] {
            let face = image(true, light, Some(rgb(0x1d7a46)), false, 19);
            assert_eq!(face[(5, 9)].0, expected, "{light:?}");
        }
    }

    #[test]
    fn tripling_the_scale_preserves_the_centers_of_measured_face_pixels() {
        // At 3x the center of the sample at (5, 9) lands at (16, 28).
        for (close, expected) in [(false, [82, 129, 246, 255]), (true, [230, 110, 82, 255])] {
            let face = image(close, Light::Rest, None, false, 57);
            assert_eq!(face[(16, 28)].0, expected, "close={close}");
        }
    }

    #[test]
    fn blue_keeps_its_measured_colours_and_others_follow_its_shading() {
        assert_eq!(recolor(0x3f97ff, None), rgb(0x3f97ff));
        let green = rgb(0x1d7a46);
        // The base blue becomes the accent; lighter and darker rows stay
        // lighter and darker.
        assert_eq!(recolor(BLUE, Some(green)), green);
        assert_eq!(
            channels(recolor(0x3f97ff, Some(green))),
            [106, 167, 133, 255]
        );
        assert_eq!(channels(recolor(0x0043cf, Some(green))), [24, 102, 59, 255]);
        assert_eq!(channels(recolor(0, Some(green))), [0, 0, 0, 255]);
        for (primary, weight) in [(0xff0000, 0.299), (0x00ff00, 0.587), (0x0000ff, 0.114)] {
            assert!((luma(rgb(primary)) - weight).abs() < 0.00001);
        }
        assert_eq!(base(rgb(0x2f68d8)), None);
        assert_eq!(base(green), Some(green));
    }

    #[test]
    fn white_titles_read_on_every_accent() {
        use crate::settings::{Accent, Style};
        use crate::ui::theme::{contrast, Palette, Scheme};
        for accent in Accent::ALL {
            let palette = Palette::of(
                Scheme {
                    style: Style::Luna,
                    accent,
                    ..Scheme::default()
                },
                false,
            );
            // The rows the title's letters sit on.
            for (_, color) in &title_stops(base(palette.deep), true, false)[14..44] {
                let ratio = contrast(Hsla::white(), *color);
                assert!(ratio >= 4.5, "{accent:?} {color:?} {ratio}");
            }
        }
    }

    #[test]
    fn the_title_bar_runs_row_by_row() {
        let stops = title_stops(None, true, false);
        assert_eq!(stops.len(), 60);
        assert_eq!(stops[2], (1.0 / 30.0, rgb(0x3f97ff)));
        assert_eq!(stops.last().expect("last row").1, rgb(0x0043cf));
        // Behind, it pales; in the dark it fades to slate instead. In
        // front it's Luna's blue either way.
        let away = title_stops(None, false, false);
        assert!(luma(away[14].1) > luma(stops[14].1));
        assert_eq!(title_stops(None, true, true), stops);
        let slate = title_stops(None, false, true);
        assert!(luma(slate[14].1) < luma(away[14].1));
    }

    #[test]
    fn faces_are_lit_from_the_top_left() {
        for close in [false, true] {
            let face = if close { &CLOSE } else { &FACE };
            let sum = |c: [f32; 3]| c.iter().sum::<f32>();
            assert!(sum(sample(face, 3.0, 3.0)) > sum(sample(face, 15.0, 15.0)));
            // On a sample, the sample itself.
            let corner = sample(face, 18.0, 18.0);
            let want = face[7][6];
            assert_eq!(corner[0] as u32, want >> 16);
        }

        let middle = |light| {
            let pixel = image(false, light, None, false, 19)[(9, 9)];
            luma(gpui::rgba(u32::from_be_bytes(pixel.0)).into())
        };
        assert!(middle(Light::Hover) > middle(Light::Rest));
        assert!(middle(Light::Down) < middle(Light::Rest));
    }
}
