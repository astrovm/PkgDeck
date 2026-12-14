use super::*;
use crate::ui::shade::{rect, render_control};
use gpui::{linear_color_stop, linear_gradient, point, Corners, Edges, Quad};

fn light(style: Style) -> Skin {
    let scheme = Scheme {
        style,
        ..Scheme::default()
    };
    Skin {
        scheme,
        palette: Palette::of(scheme, false),
    }
}

// Sample the centre column of render_control's 80 × 24 window, away from
// antialiased corners. A clipped gradient can share bounds with another band.
fn middle(w: &Window, y: f32) -> &Quad {
    let at = point(px(40.), px(y)).scale(w.scale_factor());
    w.rendered_scene()
        .quads
        .iter()
        .rev()
        .find(|q| q.bounds.contains(&at) && q.content_mask.bounds.contains(&at))
        .unwrap_or_else(|| panic!("no paint at {at:?}"))
}

#[test]
fn xp_keeps_one_inset_panel_across_the_sidebar_widths() {
    for (width, inset) in [(60., 4.), (100., 6.), (180., 8.)] {
        render_control(
            move || {
                div().child(
                    light(Style::Luna)
                        .sidebar()
                        .absolute()
                        .w(px(width))
                        .h_full(),
                )
            },
            |w| {
                let area = rect(inset, inset, width - 2. * inset, 24. - 2. * inset);
                // GPUI can split one rounded panel into several clipped quads.
                let mut panels = w
                    .rendered_scene()
                    .quads
                    .iter()
                    .filter(|q| q.background.as_solid() == Some(rgb(0xd6dff7)))
                    .peekable();
                assert!(panels.peek().is_some());
                for panel in panels {
                    assert_eq!(panel.bounds, area.scale(w.scale_factor()));
                }
            },
        );
    }
}

#[test]
fn light_panels_and_idle_fields_keep_their_desktop_edges() {
    let adwaita = rgb(0x323237);
    for (style, panel, field) in [
        (Style::Luna, rgb(0x6d87b9), rgb(0x6d87b9)),
        (Style::Glass, rgb(0xc0c1cd), gray(0xab)),
        (Style::Aqua, gray(0x9e), gray(0x8e)),
        (Style::Breeze, rgb(0xb2b3b5), rgb(0xb2b3b5)),
        (Style::Adwaita, adwaita.alpha(0.07), adwaita.alpha(0.08)),
    ] {
        let skin = light(style);
        for (is_panel, expected) in [(true, panel), (false, field)] {
            render_control(
                move || {
                    if is_panel {
                        skin.panel()
                    } else {
                        skin.field(false)
                    }
                },
                |w| {
                    // GPUI paints square borders as clipped fills. Adwaita
                    // leaves the field fill visible all the way to the edge.
                    let edge = middle(w, 0.5);
                    let color = if edge.border_widths == Edges::default() {
                        edge.background.as_solid()
                    } else {
                        assert_eq!(
                            edge.border_widths,
                            Edges::all(px(1.).scale(w.scale_factor()))
                        );
                        Some(edge.border_color)
                    };
                    assert_eq!(color, Some(expected), "{style:?} panel={is_panel}");
                },
            );
        }
    }
}

#[test]
fn only_focused_fields_cast_a_three_pixel_glow() {
    for (style, focused_width, glow) in [
        (Style::Modern, 2., rgb(0x2f68d8).alpha(0.18)),
        (Style::Liquid, 2., rgb(0x2f68d8).alpha(0.18)),
        (Style::Aqua, 1., rgb(0x82a4e8).alpha(0.8)),
    ] {
        let skin = light(style);
        for focused in [false, true] {
            render_control(
                move || div().p(px(4.)).child(skin.field(focused).size_full()),
                |w| {
                    let scale = w.scale_factor();
                    let edge = middle(w, 4.5);
                    let width = if focused { focused_width } else { 1. };
                    assert_eq!(edge.border_widths, Edges::all(px(width).scale(scale)));
                    let shadows = &w.rendered_scene().shadows;
                    assert_eq!(
                        shadows.len(),
                        usize::from(focused),
                        "{style:?} focused={focused}"
                    );
                    if focused {
                        assert_eq!(edge.border_color, skin.palette.accent);
                        assert_eq!(shadows[0].color, glow);
                        assert_eq!(shadows[0].shape_bounds, rect(1., 1., 78., 22.).scale(scale));
                    }
                },
            );
        }
    }
}

#[test]
fn liquid_button_highlight_follows_the_inside_of_the_pill() {
    let skin = light(Style::Liquid);
    for (primary, height) in [(true, 24.), (false, 16.)] {
        render_control(
            move || div().child(skin.button(primary).w_full().h(px(height))),
            |w| {
                let scale = w.scale_factor();
                let rim = w
                    .rendered_scene()
                    .quads
                    .iter()
                    .find(|q| q.border_color == Hsla::white().alpha(0.47))
                    .expect("white inner highlight");
                let inner = rect(0., 0., 80., height).inset(px(1.));
                assert_eq!(rim.bounds, inner.scale(scale));
                assert_eq!(rim.border_widths, Edges::all(px(1.).scale(scale)));
                assert_eq!(
                    rim.corner_radii,
                    Corners::all((inner.size.height / 2.).scale(scale))
                );
            },
        );
    }
}

#[test]
fn selected_icons_share_the_label_ink_in_every_style() {
    for style in Style::ALL {
        let skin = light(style);
        render_control(
            move || {
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .text_color(skin.palette.ink)
                    .child(skin.selection().size_full().underline().child("Row"))
            },
            |w| {
                // The test font has no glyph pixels. Its underline inherits the label ink.
                let lines = w.painted_underlines();
                assert_eq!(lines.len(), 1, "{style:?}");
                let selected = matches!(
                    style,
                    Style::Retro | Style::Luna | Style::Liquid | Style::Aqua
                )
                .then_some(Hsla::white());
                assert_eq!(skin.selected_ink(), selected, "{style:?}");
                assert_eq!(
                    lines[0].color,
                    selected.unwrap_or(skin.palette.ink),
                    "{style:?}"
                );
            },
        );
    }
}

// A rounded control paints a border quad over its fill, with transparent
// pixels across the middle. Inspect those layers separately.
fn header_fill(w: &Window, y: f32) -> &Quad {
    let at = point(px(40.), px(y)).scale(w.scale_factor());
    w.rendered_scene()
        .quads
        .iter()
        .rev()
        .find(|q| {
            q.bounds.contains(&at)
                && q.content_mask.bounds.contains(&at)
                && q.background.as_solid().is_none_or(|ink| ink.a > 0.)
        })
        .expect("header fill")
}

#[test]
fn luna_and_glass_headers_end_in_a_one_pixel_separator() {
    for (style, bottom, separator) in [
        (Style::Luna, 0xebeadb, 0xcbc7b8),
        (Style::Glass, 0xf4f6f9, 0xd1d1d1),
    ] {
        let skin = light(style);
        render_control(
            move || skin.header(),
            |w| {
                let face = gradient(Hsla::white(), rgb(bottom));
                assert_eq!(header_fill(w, 22.5).background, face, "{style:?}");
                let edge = middle(w, 23.5);
                assert_eq!(edge.border_widths.bottom, px(1.).scale(w.scale_factor()));
                assert_eq!(edge.border_color, rgb(separator), "{style:?}");
            },
        );
    }
}

#[test]
fn retro_header_raises_both_edges_above_the_separator() {
    render_control(
        || light(Style::Retro).header(),
        |w| {
            for (y, level) in [(0.5, 255), (1.5, 223), (12., 192), (21.5, 128), (22.5, 0)] {
                assert_eq!(
                    middle(w, y).background.as_solid(),
                    Some(gray(level)),
                    "y={y}"
                );
            }
        },
    );
}

#[test]
fn aqua_header_shine_breaks_at_the_midpoint() {
    render_control(
        || light(Style::Aqua).header(),
        |w| {
            for (y, from, to, start, end) in [(10., 217, 212, 0., 0.5), (13., 206, 216, 0.5, 1.)] {
                assert_eq!(
                    middle(w, y).background,
                    linear_gradient(
                        180.,
                        linear_color_stop(gray(from), start),
                        linear_color_stop(gray(to), end)
                    )
                );
            }
        },
    );
}

#[test]
fn column_headers_follow_the_inside_of_the_panel_and_stand_out_from_rows() {
    for style in Style::ALL {
        for dark in [false, true] {
            let mut skin = light(style);
            skin.palette = Palette::of(skin.scheme, dark);
            let p = skin.palette;
            render_control(
                move || skin.header(),
                |w| {
                    let top = header_fill(w, 0.5);
                    if style.family().flat() {
                        let face = top.background.as_solid().expect("header surface");
                        let expected = lerp(p.surface, p.ink, if dark { 0.055 } else { 0.035 });
                        assert_eq!(face, expected, "{style:?} {dark}");
                        assert_ne!(face, p.surface);
                        assert_eq!(top.corner_radii.bottom_right.0, 0.);
                        assert_eq!(top.corner_radii.bottom_left.0, 0.);
                    }
                    let r = (f32::from(skin.round(12.)) - 1.).max(0.) * w.scale_factor();
                    assert_eq!(top.corner_radii.top_left.0, r, "{style:?}");
                    assert_eq!(top.corner_radii.top_right.0, r, "{style:?}");
                },
            );
        }
    }
}

#[test]
fn tiger_selection_text_and_symbols_contrast_at_both_ends_of_the_gradient() {
    use crate::settings::Accent;
    for (accent, dark, ink, shine) in [
        (0xff8a00, true, Hsla::black(), true),
        (0x808080, false, Hsla::black(), true),
        (0x2f68d8, false, Hsla::white(), false),
        (0x000000, false, Hsla::white(), true),
    ] {
        let scheme = Scheme {
            style: Style::Aqua,
            accent: Accent::Custom,
            custom_accent: Some(rgb(accent)),
            ..Scheme::default()
        };
        let skin = Skin {
            scheme,
            palette: Palette::of(scheme, dark),
        };
        let face = skin.palette.deep;
        let (top, bottom) = if shine {
            (lighter(face, 0.3), face)
        } else {
            (face, darker(face, 0.24))
        };
        render_control(
            move || skin.selection().underline().child("Row"),
            |w| {
                let actual = w.painted_underlines()[0].color;
                assert_eq!(skin.selected_ink(), Some(actual));
                assert_eq!(actual, ink, "accent #{accent:06x}");
                assert!(w
                    .painted_quads()
                    .iter()
                    .any(|q| q.background == gradient(top, bottom)));
                for band in [top, bottom] {
                    assert!(theme::contrast(actual, band) >= 4.5, "accent #{accent:06x}");
                }
            },
        );
    }
}
