//! A skin supplies decoration and ink. Screens choose the layout and
//! install their own IDs, labels and event handlers.
use super::shade::{art, bands, frame, gradient, Rect};
use super::theme::{self, Palette, Scheme};
use crate::settings::Family;
use gpui::{div, fill, px, BoxShadow, Div, Hsla, ParentElement, Pixels, Styled, Window};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skin {
    pub scheme: Scheme,
    pub palette: Palette,
}

pub(super) fn rgb(hex: u32) -> Hsla {
    gpui::rgb(hex).into()
}
pub(super) fn gray(level: u8) -> Hsla {
    rgb(u32::from(level) * 0x010101)
}

/// GPUI's u32 conversion truncates. Round instead, so user-picked hex
/// colours and the measured 8-bit artwork survive an HSL round trip.
pub(super) fn channels(color: Hsla) -> [u8; 4] {
    let c = color.to_rgb();
    [c.r, c.g, c.b, c.a].map(|x| (x * 255.).round() as u8)
}

pub(super) fn lerp(a: Hsla, b: Hsla, t: f32) -> Hsla {
    if t <= 0. {
        return a;
    }
    if t >= 1. {
        return b;
    }
    let (a, b) = (channels(a), channels(b));
    let mixed = std::array::from_fn(|i| {
        let (x, y) = (f32::from(a[i]), f32::from(b[i]));
        (x + (y - x) * t).round() as u8
    });
    gpui::rgba(u32::from_be_bytes(mixed)).into()
}
pub(super) fn lighter(color: Hsla, amount: f32) -> Hsla {
    lerp(color, Hsla::white(), amount)
}
pub(super) fn darker(color: Hsla, amount: f32) -> Hsla {
    lerp(color, Hsla::black(), amount)
}

/// White or black, whichever reads better on `color`.
pub fn ink_on(color: Hsla) -> Hsla {
    ink_between(color, color)
}

/// Compare each ink where it has the least contrast behind the label.
fn ink_between(dark: Hsla, light: Hsla) -> Hsla {
    if theme::contrast(Hsla::white(), light) >= theme::contrast(Hsla::black(), dark) {
        Hsla::white()
    } else {
        Hsla::black()
    }
}

fn bevel_colors(face: Hsla, sunken: bool) -> [(Hsla, Hsla); 2] {
    // A dark face lights its edges less, or they glare.
    let (light, dark) = if theme::luminance(face) < 0.2 {
        ((0.38, 0.18), (0.9, 0.5))
    } else {
        // On Windows' grey 192 these land on its white, light grey (223),
        // dark grey (128) and black.
        ((1.0, 0.49), (1.0, 1.0 / 3.0))
    };

    let outer_light = lighter(face, light.0);
    let inner_light = lighter(face, light.1);
    let outer_dark = darker(face, dark.0);
    let inner_dark = darker(face, dark.1);
    if sunken {
        [(inner_dark, outer_light), (outer_dark, inner_light)]
    } else {
        [(outer_light, outer_dark), (inner_light, inner_dark)]
    }
}

pub(super) fn retro_edge(window: &mut Window, bounds: Rect, face: Hsla, sunken: bool) {
    for (i, (light, shade)) in bevel_colors(face, sunken).into_iter().enumerate() {
        let area = bounds.inset(px(i as f32));
        let mut top = area;
        top.size.height = px(1.);
        let mut left = area;
        left.size.width = px(1.);
        let mut bottom = top;
        bottom.origin.y = area.bottom() - px(1.);
        let mut right = left;
        right.origin.x = area.right() - px(1.);
        for (strip, color) in [(top, light), (left, light), (bottom, shade), (right, shade)] {
            window.paint_quad(fill(strip, color));
        }
    }
}

fn luna_line(palette: &Palette) -> Hsla {
    if palette.dark {
        lerp(palette.bright, gray(0x60), 0.5)
    } else {
        lerp(palette.deep, gray(0xa0), 0.55)
    }
}

/// Breeze's button face: a hair off white, or Breeze Dark's grey.
fn breeze_face(palette: &Palette) -> Hsla {
    palette.tone(rgb(if palette.dark { 0x292c30 } else { 0xfcfcfc }))
}

/// The grey Breeze outlines its controls and frames in.
fn breeze_line(palette: &Palette) -> Hsla {
    lerp(
        palette.canvas,
        palette.ink,
        if palette.dark { 0.25 } else { 0.3 },
    )
}

impl Skin {
    fn family(&self) -> Family {
        self.scheme.style.family()
    }

    pub fn round(&self, radius: f32) -> Pixels {
        let factor = match self.family() {
            Family::Modern | Family::Adwaita => 1.,
            Family::Fluent | Family::Breeze => 0.55,
            Family::Liquid => 1.1,
            Family::Luna => 0.45,
            Family::Gel => 0.35,
            Family::Glass => 0.4,
            Family::Retro => 0.,
        };
        px((radius * factor * self.scheme.roundness.clamp(0., 2.))
            .round()
            .clamp(0., 255.))
    }

    /// A destructive confirmation needs a solid face. A background on the
    /// regular button would be covered by the older themes' painted bands.
    pub(super) fn destructive_button(&self) -> Div {
        let face = self.palette.danger;
        let base = div()
            .border_1()
            .border_color(face)
            .bg(face)
            .text_color(ink_on(face));
        match self.family() {
            Family::Liquid | Family::Gel => base.rounded_full(),
            _ => base.rounded(self.round(9.)),
        }
    }

    pub fn button(&self, primary: bool) -> Div {
        let p = self.palette;
        let family = self.family();
        let radius = self.round(9.);
        let base = div()
            .rounded(radius)
            .text_color(if primary { p.accent_ink } else { p.ink });
        let face = if primary { p.accent } else { p.surface };
        let border = if primary {
            darker(p.accent, 0.15)
        } else {
            p.line
        };
        match family {
            Family::Modern => base.bg(face).border_1().border_color(border),
            Family::Fluent => base
                .bg(face)
                .border_1()
                .border_color(border)
                .shadow(vec![BoxShadow::new(px(0.), px(1.), p.line)]),
            Family::Liquid => base
                .rounded_full()
                .bg(face)
                .border_1()
                .border_color(p.accent.opacity(0.4))
                .child(art(move |b, w| {
                    frame(
                        w,
                        b,
                        b.size.height * 0.5,
                        1.,
                        Hsla::white().opacity(if p.dark { 0.10 } else { 0.47 }),
                    )
                })),
            Family::Adwaita => base.bg(if primary {
                p.accent
            } else {
                p.ink.opacity(0.10)
            }),
            Family::Breeze => base
                .bg(if primary { face } else { breeze_face(&p) })
                .border_1()
                .border_color(if primary { border } else { breeze_line(&p) }),
            Family::Retro => base.bg(p.canvas).text_color(p.ink).child(art(move |b, w| {
                let area = if primary {
                    frame(w, b, px(0.), 1., Hsla::black());
                    b.inset(px(1.))
                } else {
                    b
                };
                retro_edge(w, area, p.canvas, false);
            })),
            Family::Luna => {
                let colors = if p.dark {
                    let base = lighter(p.surface, 0.1);
                    [
                        lighter(base, 0.16),
                        base,
                        darker(base, 0.08),
                        darker(base, 0.25),
                    ]
                } else {
                    [0xffffff, 0xf4f3ee, 0xebe8de, 0xd6d0c5].map(|c| p.tone(rgb(c)))
                };
                let line = if p.dark {
                    lighter(p.deep, 0.25)
                } else {
                    darker(p.deep, 0.45)
                };
                base.text_color(p.ink).child(art(move |b, w| {
                    let [a, c, d, e] = colors;
                    bands(w, b, radius, &[(0., a), (0.6, c), (0.85, d), (1., e)]);
                    frame(w, b, radius, 1., line);
                    if primary {
                        frame(w, b.inset(px(1.)), radius, 2., lighter(p.deep, 0.45));
                    }
                }))
            }
            Family::Glass => {
                let (mut colors, mut line) = if p.dark {
                    let base = lighter(p.surface, 0.1);
                    (
                        [
                            lighter(base, 0.2),
                            lighter(base, 0.14),
                            base,
                            darker(base, 0.12),
                        ],
                        darker(p.canvas, 0.5),
                    )
                } else {
                    (
                        [0xf2, 0xeb, 0xdd, 0xcf].map(|n| p.tone(gray(n))),
                        gray(0x70),
                    )
                };
                if primary {
                    line = if p.dark {
                        p.bright
                    } else {
                        darker(lerp(p.deep, gray(0x80), 0.3), 0.1)
                    };
                    for (color, amount) in colors.iter_mut().zip([0.07, 0.13, 0.28, 0.36]) {
                        let lit = if p.dark {
                            lerp(*color, p.bright, 0.3)
                        } else {
                            lerp(Hsla::white(), p.deep, amount)
                        };
                        *color = lerp(*color, lit, 0.55);
                    }
                }
                base.text_color(p.ink).child(art(move |b, w| {
                    let [top, light, shade, bottom] = colors;
                    bands(
                        w,
                        b,
                        radius,
                        &[(0., top), (0.5, light), (0.5, shade), (1., bottom)],
                    );
                    frame(w, b, radius, 1., line);
                    frame(
                        w,
                        b.inset(px(1.)),
                        radius,
                        1.,
                        Hsla::white().opacity(if p.dark { 0.12 } else { 0.59 }),
                    );
                }))
            }
            Family::Gel => {
                let (stops, edge, ink) = tiger_button(p, primary);
                base.rounded_full()
                    .text_color(ink)
                    .shadow(vec![BoxShadow::new(
                        px(0.),
                        px(1.),
                        Hsla::black().opacity(0.16),
                    )])
                    .child(art(move |b, w| {
                        let r = b.size.height.min(b.size.width) * 0.5;
                        bands(w, b, r, &stops);
                        frame(w, b, r, 1., edge);
                    }))
            }
        }
    }

    pub fn panel(&self) -> Div {
        let p = self.palette;
        let base = div().bg(p.surface).rounded(self.round(12.));
        if self.family() == Family::Retro {
            return base.child(art(move |b, w| retro_edge(w, b, p.canvas, true)));
        }
        let (offset, blur, alpha) = match self.family() {
            Family::Modern => (1, 6, if p.dark { 40 } else { 10 }),
            // Windows 11's cards lie flat, held by their edge.
            Family::Fluent => (0, 0, 0),
            // macOS 27 lifts its groups a little more.
            Family::Liquid => (2, 14, if p.dark { 60 } else { 18 }),
            // Explorer's panes lie flat on its white.
            Family::Glass if p.dark => (2, 10, 80),
            Family::Gel => (3, 12, if p.dark { 90 } else { 40 }),
            // Breeze's and Adwaita's cards lift a hair.
            Family::Breeze => (1, 4, if p.dark { 60 } else { 14 }),
            Family::Adwaita => (1, 6, if p.dark { 70 } else { 16 }),
            Family::Glass | Family::Retro | Family::Luna => (0, 0, 0),
        };
        let border = match self.family() {
            Family::Luna => luna_line(&p),
            Family::Glass if p.dark => lighter(p.canvas, 0.22),
            Family::Glass => rgb(0xc0c1cd),
            Family::Gel => lerp(p.ink, p.surface, 0.62),
            Family::Breeze => breeze_line(&p),
            Family::Adwaita => p.ink.opacity(if p.dark { 0.1 } else { 0.07 }),
            _ => p.line,
        };
        let panel = base.border_1().border_color(border);
        if alpha == 0 {
            panel
        } else {
            panel.shadow(vec![BoxShadow::new(
                px(0.),
                px(offset as f32),
                Hsla::black().opacity(alpha as f32 / 255.),
            )
            .blur_radius(px(blur as f32))])
        }
    }

    pub fn field(&self, focused: bool) -> Div {
        let p = self.palette;
        let family = self.family();
        let base = div().bg(p.surface).rounded(self.round(9.));
        let line = if focused {
            p.accent
        } else {
            match family {
                Family::Luna => luna_line(&p),
                Family::Breeze => breeze_line(&p),
                Family::Glass | Family::Gel if p.dark => lighter(p.canvas, 0.3),
                Family::Glass => gray(0xab),
                Family::Gel => gray(0x8e),
                Family::Adwaita => Hsla::transparent_black(),
                _ => p.line,
            }
        };
        match family {
            Family::Retro => base.child(art(move |b, w| retro_edge(w, b, p.canvas, true))),
            Family::Luna => base.rounded(px(0.)).border_1().border_color(line),
            Family::Glass => base
                .rounded(self.round(5.))
                .border_1()
                .border_color(line)
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(2.))
                        .right(px(2.))
                        .h(px(1.))
                        .bg(darker(line, 0.15)),
                ),
            Family::Fluent => {
                let field = base.border_1().border_color(p.line);
                if !focused {
                    return field;
                }
                field.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left(self.round(9.))
                        .right(self.round(9.))
                        .h(px(2.))
                        .bg(p.accent),
                )
            }
            Family::Breeze => base.border_1().border_color(line),
            Family::Adwaita => base
                .bg(p.ink.opacity(0.08))
                .border_2()
                .border_color(line.opacity(0.5)),
            Family::Gel | Family::Modern | Family::Liquid => {
                let gel = family == Family::Gel;
                let base = if gel {
                    base.rounded_full().child(art(move |mut b, w| {
                        let r = b.size.height * 0.25;
                        b.origin.x += r;
                        b.size.width -= r * 2.;
                        b.size.height = px(5.);
                        w.paint_quad(
                            fill(
                                b,
                                gradient(
                                    Hsla::black().opacity(if p.dark { 0.24 } else { 0.12 }),
                                    Hsla::transparent_black(),
                                ),
                            )
                            .corner_radii(px(4.)),
                        );
                    }))
                } else {
                    base
                };
                let field = base
                    .border(px(if focused && !gel { 2. } else { 1. }))
                    .border_color(line);
                if !focused {
                    return field;
                }
                let glow = if gel {
                    lighter(p.deep, 0.4).opacity(0.8)
                } else {
                    p.accent.opacity(0.18)
                };
                field.shadow(vec![
                    BoxShadow::new(px(0.), px(0.), glow).spread_radius(px(3.))
                ])
            }
        }
    }

    pub fn sidebar(&self) -> Div {
        let p = self.palette;
        let pane = |fill: Hsla, line: Hsla| div().bg(fill).border_r_1().border_color(line);
        match self.family() {
            Family::Modern => pane(p.surface, p.line),
            Family::Fluent => div().bg(p.canvas),
            Family::Liquid => pane(
                lerp(p.canvas, p.ink, if p.dark { 0.06 } else { 0.04 }),
                p.line,
            ),
            Family::Breeze => pane(p.surface, breeze_line(&p)),
            Family::Adwaita => pane(
                p.tone(rgb(if p.dark { 0x2e2e32 } else { 0xebebed })),
                Hsla::black().opacity(if p.dark { 0.36 } else { 0.07 }),
            ),
            Family::Retro => pane(p.surface, darker(p.canvas, 0.4))
                .child(art(move |b, w| retro_edge(w, b, p.canvas, true))),
            Family::Luna => {
                let hue = super::luna::base(p.deep);
                // One continuous Explorer task pane. A separate fixed-height
                // heading behind the navigation cuts across scaled controls.
                let (top, bottom, inside, line) = if p.dark {
                    (
                        p.surface,
                        p.canvas,
                        darker(p.surface, 0.12),
                        Hsla::white().opacity(0.08),
                    )
                } else {
                    (
                        super::luna::recolor(0x7ba2e7, hue),
                        super::luna::recolor(0x6375d6, hue),
                        super::luna::recolor(0xd6dff7, hue),
                        Hsla::white(),
                    )
                };
                div().bg(gradient(top, bottom)).child(art(move |b, w| {
                    let area = b.inset((b.size.width * 0.06).clamp(px(4.), px(8.)));
                    w.paint_quad(fill(area, inside).corner_radii(px(4.)));
                    frame(w, area, px(4.), 1., line);
                }))
            }
            Family::Glass if p.dark => {
                pane(Hsla::black().opacity(0.235), Hsla::white().opacity(0.094))
            }
            Family::Glass => pane(p.tone(rgb(0xfcfcfc)), p.tone(rgb(0xd6e5f5))),
            Family::Gel if p.dark => pane(darker(p.canvas, 0.18), Hsla::black()),
            Family::Gel => pane(lerp(gray(0xdc), p.deep, 0.07), gray(0x9a)),
        }
    }

    /// Some styles paint solid selections. Text and icons share their contrasting ink.
    pub fn selected_ink(&self) -> Option<Hsla> {
        match self.family() {
            Family::Liquid | Family::Retro | Family::Luna | Family::Gel => {
                Some(ink_on(self.palette.deep))
            }
            _ => None,
        }
    }

    /// Tiger alternates unselected rows. Its pale blue follows a custom tint.
    pub fn row_stripe(&self, index: usize) -> Option<Hsla> {
        if self.family() != Family::Gel || index.is_multiple_of(2) {
            return None;
        }
        let p = self.palette;
        Some(if p.dark {
            lighter(p.surface, 0.05)
        } else if p.tint_amount > 0. {
            lerp(Hsla::white(), p.tint, 0.08)
        } else {
            rgb(0xedf3fe)
        })
    }

    pub fn selection(&self) -> Div {
        let p = self.palette;
        match self.family() {
            Family::Modern | Family::Fluent => {
                let fill = if self.family() == Family::Modern {
                    p.selection
                } else {
                    p.ink.opacity(if p.dark { 0.09 } else { 0.06 })
                };
                div().rounded(self.round(10.)).bg(fill).child(
                    div()
                        .absolute()
                        .left_0()
                        .top(gpui::relative(0.25))
                        .h(gpui::relative(0.5))
                        .w(px(3.))
                        .rounded_full()
                        .bg(p.accent),
                )
            }
            Family::Liquid => div()
                .rounded(self.round(8.))
                .bg(p.deep)
                .text_color(ink_on(p.deep))
                .border_1()
                .border_color(Hsla::white().opacity(if p.dark { 0.14 } else { 0.27 })),
            Family::Retro | Family::Luna => div().bg(p.deep).text_color(ink_on(p.deep)),
            Family::Glass => {
                let (top, bottom, line) = if p.dark {
                    (
                        lerp(p.surface, p.bright, 0.28),
                        lerp(p.surface, p.bright, 0.18),
                        lerp(p.surface, p.bright, 0.55),
                    )
                } else {
                    (
                        lighter(p.deep, 0.90),
                        lighter(p.deep, 0.78),
                        lighter(p.deep, 0.5),
                    )
                };
                div()
                    .bg(gradient(top, bottom))
                    .rounded(self.round(10.))
                    .border_1()
                    .border_color(line)
            }
            Family::Breeze => div()
                .rounded(self.round(5.))
                .bg(p.accent.opacity(0.25))
                .border_1()
                .border_color(p.accent.opacity(0.75)),
            Family::Adwaita => div().rounded(self.round(6.)).bg(p.ink.opacity(0.1)),
            Family::Gel => {
                // Keep Tiger's shine on bright accents and very dark ones.
                // On midtones, shade down from the accent so white text
                // stays readable even at the light end of the gradient.
                let ink = ink_on(p.deep);
                let shine = lighter(p.deep, 0.3);
                let fill = if theme::contrast(ink, shine) >= 4.5 {
                    gradient(shine, p.deep)
                } else {
                    gradient(p.deep, darker(p.deep, 0.24))
                };
                div()
                    .bg(fill)
                    .text_color(ink)
                    .border_t_1()
                    .border_color(lighter(p.deep, 0.5))
            }
        }
    }

    pub fn header(&self) -> Div {
        let p = self.palette;
        // The list panel clips to a rectangle. Follow its inside edge so
        // the header fill cannot square off the panel's top corners.
        let radius = (self.round(12.) - px(1.)).max(px(0.));
        let base = div()
            .rounded_tl(radius)
            .rounded_tr(radius)
            .border_b_1()
            .border_color(p.line);
        match self.family() {
            Family::Retro => base
                .bg(p.canvas)
                .child(art(move |b, w| retro_edge(w, b, p.canvas, false))),
            Family::Luna => {
                let (top, bottom, edge) = if p.dark {
                    (lighter(p.surface, 0.12), p.surface, darker(p.surface, 0.4))
                } else {
                    (Hsla::white(), rgb(0xebeadb), rgb(0xcbc7b8))
                };
                base.bg(gradient(top, bottom)).border_color(edge)
            }
            Family::Glass => base
                .bg(gradient(
                    if p.dark {
                        lighter(p.surface, 0.08)
                    } else {
                        Hsla::white()
                    },
                    if p.dark { p.surface } else { rgb(0xf4f6f9) },
                ))
                .border_color(lerp(p.ink, p.surface, 0.82)),
            Family::Gel => base.child(art(move |b, w| {
                let face = if p.dark { p.surface } else { gray(0xce) };
                bands(
                    w,
                    b,
                    gpui::Corners {
                        top_left: radius,
                        top_right: radius,
                        ..Default::default()
                    },
                    &[
                        (0., lighter(face, 0.22)),
                        (0.5, lighter(face, 0.12)),
                        (0.5, face),
                        (1., lighter(face, 0.2)),
                    ],
                );
            })),
            _ => base.bg(lerp(p.surface, p.ink, if p.dark { 0.055 } else { 0.035 })),
        }
    }
}

fn tiger_button(p: Palette, primary: bool) -> (Vec<(f32, Hsla)>, Hsla, Hsla) {
    let base = if primary {
        p.deep
    } else if p.dark {
        lighter(p.surface, 0.16)
    } else {
        p.tone(gray(0xe6))
    };
    let measured = if p.dark {
        None
    } else if !primary && p.tint_amount == 0. {
        Some(&TIGER_BUTTON[..])
    } else if primary && p.deep == rgb(0x2f68d8) {
        Some(&TIGER_DEFAULT[..])
    } else {
        None
    };
    if let Some(rows) = measured {
        return (
            rows.iter().map(|&(t, c)| (t, rgb(c))).collect(),
            if primary { rgb(0x45457e) } else { gray(0x60) },
            p.ink,
        );
    }
    let sheen = gel_sheen(p.dark);
    let (a, b, c) = if primary {
        (0.45, 0.2, 0.6)
    } else {
        (0.75 * sheen, 0.45 * sheen, 0.8 * sheen)
    };
    let light = lighter(base, b);
    let ink = if primary {
        ink_between(base, light)
    } else {
        p.ink
    };
    let edge = if primary {
        darker(base, 0.45)
    } else if p.dark {
        darker(p.canvas, 0.5)
    } else {
        gray(0x8c)
    };
    (
        vec![
            (0., lighter(base, a)),
            (0.5, light),
            (0.5, base),
            (1., lighter(base, c)),
        ],
        edge,
        ink,
    )
}

/// Tiger's white gel button, measured row by row: pale above a hard
/// split, brightening to white below.
const TIGER_BUTTON: [(f32, u32); 12] = [
    (0.0, 0xf9f9f9),
    (0.08, 0xf2f2f2),
    (0.16, 0xeeeeee),
    (0.21, 0xececec),
    (0.42, 0xededed),
    (0.42, 0xdadada),
    (0.47, 0xdfdfdf),
    (0.58, 0xe7e7e7),
    (0.68, 0xf0f0f0),
    (0.79, 0xf9f9f9),
    (0.84, 0xffffff),
    (1.0, 0xffffff),
];

/// Tiger's blue default button, measured the same way.
const TIGER_DEFAULT: [(f32, u32); 11] = [
    (0.0, 0xc7ceea),
    (0.16, 0xa1bee5),
    (0.26, 0x89b6e3),
    (0.42, 0x82b4e7),
    (0.42, 0x569de6),
    (0.53, 0x67aef4),
    (0.63, 0x74bafc),
    (0.74, 0x85caff),
    (0.84, 0x89d2ff),
    (0.9, 0x8ddaff),
    (1.0, 0x89dffc),
];

/// How much shine Aqua's clear gel keeps: a dark window turns it down so
/// light text still reads on it.
fn gel_sheen(dark: bool) -> f32 {
    if dark {
        0.3
    } else {
        1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Style;

    mod paint;

    #[test]
    fn bevels_keep_the_four_windows_98_greys() {
        let raised = bevel_colors(gray(192), false);
        assert_eq!(raised, [(gray(255), gray(0)), (gray(223), gray(128))]);
        assert_eq!(
            bevel_colors(gray(192), true),
            [(gray(128), gray(255)), (gray(0), gray(223))]
        );
    }

    #[test]
    fn controls_keep_their_corner_scale() {
        let round = |style, roundness| {
            let scheme = Scheme {
                style,
                roundness,
                ..Scheme::default()
            };
            Skin {
                scheme,
                palette: Palette::of(scheme, false),
            }
            .round(12.)
        };
        assert_eq!(round(Style::Luna, 1.), px(5.));
        assert_eq!(round(Style::Aqua, 1.), px(4.));
        assert_eq!(round(Style::Retro, 2.), px(0.));
        assert_eq!(round(Style::Modern, 9.), px(24.));
        assert_eq!(round(Style::Modern, -1.), px(0.));
    }

    #[test]
    fn tiger_gel_keeps_the_measured_split_and_dims_in_the_dark() {
        let scheme = Scheme {
            style: Style::Aqua,
            ..Scheme::default()
        };
        let light = Palette::of(scheme, false);
        for (primary, rows) in [(false, &TIGER_BUTTON[..]), (true, &TIGER_DEFAULT[..])] {
            let (stops, _, ink) = tiger_button(light, primary);
            assert_eq!(ink, Hsla::black());
            assert_eq!(
                stops,
                rows.iter().map(|&(t, c)| (t, rgb(c))).collect::<Vec<_>>()
            );
            assert!(stops
                .windows(2)
                .any(|s| s[0].0 == s[1].0 && s[0].1 != s[1].1));
        }
        let (dark, _, ink) = tiger_button(Palette::of(scheme, true), false);
        assert!(dark.iter().all(|&(_, c)| theme::contrast(c, ink) >= 3.));
    }

    #[test]
    fn gel_buttons_paint_the_tint_and_give_the_label_contrasting_ink() {
        use crate::settings::Accent;
        use crate::ui::shade::{rect, render_control};
        use gpui::{linear_color_stop, linear_gradient, point};

        let aqua = |accent, dark, tint_backgrounds| {
            let scheme = Scheme {
                style: Style::Aqua,
                accent,
                custom_accent: Some(gray(0x54)),
                tint_backgrounds,
                ..Scheme::default()
            };
            Skin {
                scheme,
                palette: Palette::of(scheme, dark),
            }
        };
        let custom = aqua(Accent::Custom, false, false);
        let green = aqua(Accent::Green, false, true);
        let navy = aqua(Accent::Navy, false, false);
        let dark = aqua(Accent::Blue, true, false);
        // Sample both halves of the split. A navy face needs white ink even
        // on a light window, while a green face needs black.
        let tinted = [0xf5f7f6, 0xe8ecea, 0xd6ddd9, 0xf7f8f7];
        let green_face = [0x83b699, 0x4a956b, 0x1d7a46, 0xa5cab5];
        let navy_face = [0x7373b9, 0x333399, 0x000080, 0x9999cc];
        let custom_face = [0xa1a1a1, 0x767676, 0x545454, 0xbbbbbb];
        let charcoal = [0x757575, 0x656565, 0x4d4d4d, 0x787878];
        for (skin, primary, colors, edge, ink) in [
            (green, false, tinted, 0x8c8c8c, 0x000000),
            (green, true, green_face, 0x104327, 0x000000),
            (navy, true, navy_face, 0x000046, 0xffffff),
            (custom, true, custom_face, 0x2e2e2e, 0xffffff),
            (dark, false, charcoal, 0x101010, 0xe6e6e6),
        ] {
            let [top, light, shade, bottom] = colors.map(rgb);
            render_control(
                move || {
                    skin.button(primary).child(art(move |_, w| {
                        // GPUI's test font has no pixels. Read the inherited label colour.
                        let label = w.text_style().color;
                        assert_eq!(label, rgb(ink));
                        for face in [light, shade] {
                            assert!(theme::contrast(label, face) >= 3.);
                        }
                    }))
                },
                |w| {
                    let scale = w.scale_factor();
                    let bounds = rect(0., 0., 80., 24.).scale(scale);
                    let quads = &w.rendered_scene().quads;
                    for (y, from, to, start, end) in
                        [(11., top, light, 0., 0.5), (13., shade, bottom, 0.5, 1.)]
                    {
                        let at = point(px(40.), px(y)).scale(scale);
                        let band = quads
                            .iter()
                            .find(|q| q.bounds == bounds && q.content_mask.bounds.contains(&at))
                            .expect("gel face under the label");
                        assert_eq!(
                            band.background,
                            linear_gradient(
                                180.,
                                linear_color_stop(from, start),
                                linear_color_stop(to, end)
                            )
                        );
                    }
                    let rim = quads
                        .iter()
                        .find(|q| q.bounds == bounds && q.border_widths.top.0 > 0.)
                        .expect("pill outline");
                    assert_eq!(rim.border_color, rgb(edge));
                    assert_eq!(rim.border_widths.top, px(1.).scale(scale));
                    assert_eq!(rim.corner_radii.top_left, px(12.).scale(scale));
                },
            );
        }
    }

    #[test]
    fn tiger_primary_labels_maximize_contrast_across_the_split() {
        for dark in [false, true] {
            for level in 0..=255 {
                let scheme = Scheme {
                    style: Style::Aqua,
                    accent: crate::settings::Accent::Custom,
                    custom_accent: Some(gray(level)),
                    ..Scheme::default()
                };
                let (stops, _, ink) = tiger_button(Palette::of(scheme, dark), true);
                let minimum = |color| {
                    theme::contrast(color, stops[1].1).min(theme::contrast(color, stops[2].1))
                };
                let best = minimum(Hsla::white()).max(minimum(Hsla::black()));
                assert_eq!(minimum(ink), best, "level {level}, dark {dark}");
                assert!(best >= 3., "level {level}, dark {dark}");
            }
        }
    }

    #[test]
    fn ink_takes_whichever_of_white_and_black_reads_better() {
        // Equal minimum contrast keeps the same preference for white.
        assert_eq!(ink_between(Hsla::black(), Hsla::white()), Hsla::white());
        assert_eq!(ink_on(rgb(0x000080)), Hsla::white());
        assert_eq!(ink_on(rgb(0x7f9cff)), Hsla::black());
        assert_eq!(ink_on(Hsla::white()), Hsla::black());
        assert_eq!(ink_on(Hsla::black()), Hsla::white());
    }

    #[test]
    fn blends_reach_both_ends_and_stay_inside() {
        let (a, b) = (rgb(0x0064c8), rgb(0xc86400));
        assert_eq!(lerp(a, b, 0.0), a);
        assert_eq!(lerp(a, b, 1.0), b);
        assert_eq!(lerp(a, b, -1.0), a);
        assert_eq!(lerp(a, b, 2.0), b);
        assert_eq!(lerp(a, b, 0.5), rgb(0x646464));
        assert_eq!(lighter(a, 1.0), Hsla::white());
        assert_eq!(darker(a, 1.0), Hsla::black());
    }
}
