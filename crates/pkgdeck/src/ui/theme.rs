//! PkgDeck's look: the colours of the chosen style, theme and accent, the
//! style's shapes, the fonts, and its line icons.

use super::icons;
use super::shade::{self, art};
use super::skin::{channels, gray, lerp, rgb};
use crate::settings::{Accent, DarkTheme, Density, Family, LightTheme, Style, TextSize, Typeface};
use gpui::{
    div, point, px, App, Div, FontWeight, Hsla, ParentElement, PathBuilder, SharedString, Styled,
};
use std::borrow::Cow;

/// The colours of one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub canvas: Hsla,
    pub surface: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub accent_ink: Hsla,
    /// The accent deep enough for white text on it, as the older styles
    /// fill title bars and selections whatever the appearance.
    pub deep: Hsla,
    /// The older styles' title bar fill: [`Palette::deep`] when the window
    /// bar is tinted, else a neutral grey white text still reads on.
    pub bar: Hsla,
    /// The accent bright enough to read on black.
    pub bright: Hsla,
    pub line: Hsla,
    pub strong_line: Hsla,
    pub hover: Hsla,
    pub selection: Hsla,
    pub danger: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub heart: Hsla,
    /// Windows 7's glass colour, its alpha the colour intensity, from the
    /// swatches it shipped.
    pub glass: Hsla,
    /// The accent's hue, which [`Palette::tone`] mixes into greys.
    pub tint: Hsla,
    /// How much of [`Palette::tint`] the window's greys take.
    pub tint_amount: f32,
    pub dark: bool,
}
/// The title bar grey when the window bar is not tinted: dark enough for
/// white text on a light window, a step lighter than a dark one.
fn neutral_bar(canvas: Hsla, dark: bool) -> Hsla {
    // The canvas's average brightness, with no hue of its own.
    let [r, g, b, _] = channels(canvas);
    let average = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    let grey = gray(average as u8);
    if dark {
        lerp(grey, Hsla::white(), 0.25)
    } else {
        lerp(grey, Hsla::black(), 0.6)
    }
}

/// The glass colour Windows 7 shipped closest to `accent`, its alpha the
/// colour intensity; dark windows take the deep swatches.
fn glass_color(accent: Accent, custom: Option<Hsla>, dark: bool) -> Hsla {
    let argb: u32 = match accent {
        // Twilight.
        Accent::Blue | Accent::Navy if dark => 0xA80046AD,
        // Sky, 7's default.
        Accent::Blue => 0x6B74B8FC,
        Accent::Navy => 0xA80046AD,
        // Sea.
        Accent::Teal => 0x8032CDCD,
        // Leaf.
        Accent::Green => 0x6614A600,
        // Ruby.
        Accent::Red => 0xA8CE0F0F,
        // Pumpkin.
        Accent::Orange => 0x80FF9C00,
        // Fuchsia.
        Accent::Pink => 0x66FF0099,
        // Violet.
        Accent::Purple => 0x856E3BA1,
        Accent::Lavender => 0x528D5A94,
        // Slate.
        Accent::Graphite => 0x80555555,
        Accent::Custom => 0x80000000,
    };
    let alpha = (argb >> 24) as f32 / 255.;
    custom.unwrap_or_else(|| rgb(argb)).alpha(alpha)
}

/// The person's choice of style, colours and size, for either appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scheme {
    pub dark: DarkTheme,
    pub light: LightTheme,
    pub accent: Accent,
    /// The colour [`Accent::Custom`] stands for.
    pub custom_accent: Option<Hsla>,
    /// Whether the accent tints the greys of the window; see
    /// [`Settings::tint_backgrounds`](crate::settings::Settings::tint_backgrounds).
    pub tint_backgrounds: bool,
    /// Whether the accent colours the older styles' title bars; see
    /// [`Settings::window_bar_tint`](crate::settings::Settings::window_bar_tint).
    pub tint_window_bar: bool,
    pub text_size: TextSize,
    pub style: Style,
    /// Times the style's own corner roundness, from 0 to 2.
    pub roundness: f32,
    pub density: Density,
    pub typeface: Typeface,
}
impl Default for Scheme {
    fn default() -> Self {
        Self {
            dark: DarkTheme::default(),
            light: LightTheme::default(),
            accent: Accent::default(),
            custom_accent: None,
            tint_backgrounds: false,
            tint_window_bar: true,
            text_size: TextSize::default(),
            style: Style::default(),
            roundness: 1.0,
            density: Density::default(),
            typeface: Typeface::default(),
        }
    }
}

impl Scheme {
    /// What `settings` chose.
    pub fn of(settings: &crate::settings::Settings) -> Self {
        Self {
            dark: settings.dark_theme,
            light: settings.light_theme,
            accent: settings.accent,
            custom_accent: parse_hex(&settings.custom_accent),
            tint_backgrounds: settings.tint_backgrounds,
            tint_window_bar: settings.window_bar_tint(settings.style),
            text_size: settings.text_size,
            style: settings.style,
            roundness: settings.roundness,
            density: settings.density,
            typeface: settings.typeface,
        }
    }
}

/// `#rrggbb` as a colour; anything else is none.
pub fn parse_hex(text: &str) -> Option<Hsla> {
    let hex = text.trim().strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(rgb)
}
/// `color` as `#rrggbb`.
pub fn hex(color: Hsla) -> String {
    let [r, g, b, _] = channels(color);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The accent's colour on a light and on a dark background.
fn accent_colors(accent: Accent) -> (u32, u32) {
    match accent {
        Accent::Blue => (0x2f68d8, 0x7aa7ff),
        Accent::Purple => (0x7247d1, 0xb49cff),
        Accent::Pink => (0xbf2f78, 0xf48fc4),
        Accent::Red => (0xc22f3a, 0xff8f8f),
        Accent::Orange => (0xb85300, 0xffab66),
        Accent::Green => (0x1d7a46, 0x72d39b),
        Accent::Teal => (0x0b7580, 0x5ccfd6),
        Accent::Graphite => (0x3d3d3d, 0xd4d4d4),
        Accent::Navy => (0x000080, 0x7f9cff),
        Accent::Lavender => (0x5b5bb5, 0xb7b7ff),
        // Drawn from `custom_accent`; blue stands in until one is picked.
        Accent::Custom => (0x2f68d8, 0x7aa7ff),
    }
}

/// How bright `color` looks, from 0 to 1.
pub(super) fn luminance(color: Hsla) -> f32 {
    let channel = |c: u8| {
        let c = c as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, _] = channels(color);
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}
/// How far apart two colours' brightness is, from 1 to 21.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// A picked accent, lightened or darkened until links and buttons in it
/// read on the canvas.
fn readable_accent(color: Hsla, canvas: Hsla, dark: bool) -> Hsla {
    let toward = if dark { Hsla::white() } else { Hsla::black() };
    (0..=10)
        .map(|step| lerp(color, toward, step as f32 * 0.08))
        .find(|candidate| contrast(*candidate, canvas) >= 3.0)
        .unwrap_or(toward)
}

impl Palette {
    /// Canvas, surface, ink and muted text as the style's desktop draws
    /// them in every version.
    fn family_colors(scheme: Scheme, dark: bool) -> (u32, u32, u32, u32) {
        match (scheme.style.family(), dark) {
            (Family::Modern, true) => match scheme.dark {
                DarkTheme::Charcoal => (0x121212, 0x1d1d1d, 0xececec, 0xa3a3a3),
                DarkTheme::Black => (0x000000, 0x111111, 0xe6e6e6, 0x9a9a9a),
                DarkTheme::Slate => (0x0e1015, 0x161a21, 0xe9edf3, 0x98a3b3),
            },
            (Family::Modern, false) => match scheme.light {
                LightTheme::Classic => (0xe8edf5, 0xf7f9fd, 0x152135, 0x4e5c72),
                LightTheme::White => (0xf3f3f3, 0xffffff, 0x1b1b1b, 0x5f5f5f),
                LightTheme::Paper => (0xf2ede3, 0xfbf8f2, 0x2a251e, 0x6b6357),
            },
            // Windows 98's grey turned down: the same bevels on a dark face,
            // fields darker still.
            (Family::Retro, true) => (0x3a3a3a, 0x1f1f1f, 0xeeeeee, 0xb0b0b0),
            (Family::Retro, false) => (0xc0c0c0, 0xffffff, 0x000000, 0x404040),
            // XP's slate and Media Center's navy are blue walls, so dark goes
            // near black in every accent. The accent is left to the frame
            // and selection.
            (Family::Luna, true) => (0x1f2023, 0x2a2b2f, 0xf0f2f6, 0xa9b1c2),
            (Family::Luna, false) => (0xece9d8, 0xffffff, 0x000000, 0x575757),
            // Explorer's white.
            (Family::Glass, true) => (0x0e0f11, 0x17191c, 0xeef3fa, 0x9fb4d3),
            (Family::Glass, false) => (0xffffff, 0xffffff, 0x000000, 0x5a6270),
            (Family::Gel, true) => (0x1f1f1f, 0x2b2b2b, 0xe6e6e6, 0x9c9c9c),
            (Family::Gel, false) => (0xececec, 0xffffff, 0x000000, 0x555555),
            // Windows 11: Mica's grey with cards a step lighter.
            (Family::Fluent, true) => (0x202020, 0x2b2b2b, 0xffffff, 0xc5c5c5),
            (Family::Fluent, false) => (0xf3f3f3, 0xfbfbfb, 0x1b1b1b, 0x5f5f5f),
            // macOS: the window's grey behind white content.
            (Family::Liquid, true) => (0x1e1e20, 0x2a2a2d, 0xf5f5f7, 0x9d9da3),
            (Family::Liquid, false) => (0xf0f0f2, 0xffffff, 0x1d1d1f, 0x6e6e73),
            // Breeze and Breeze Dark: the window behind the view.
            (Family::Breeze, true) => (0x202326, 0x141618, 0xfcfcfc, 0xa1a9b1),
            (Family::Breeze, false) => (0xeff0f1, 0xffffff, 0x232629, 0x5f6a76),
            // Adwaita: the window a hair off white, cards white; in the dark,
            // cards a step lighter than the window.
            (Family::Adwaita, true) => (0x222226, 0x343437, 0xffffff, 0xa0a0a4),
            (Family::Adwaita, false) => (0xfafafb, 0xffffff, 0x323237, 0x6c6c71),
        }
    }

    pub fn of(scheme: Scheme, dark: bool) -> Self {
        // Canvas, surface, ink and muted text: Modern's come from the chosen
        // theme, the other styles bring their own.
        let (canvas, surface, ink, muted) = Self::family_colors(scheme, dark);
        let (on_light, on_dark) = accent_colors(scheme.accent);
        let (canvas, ink) = (rgb(canvas), rgb(ink));
        let custom = scheme
            .custom_accent
            .filter(|_| scheme.accent == Accent::Custom);
        let (deep, bright) = match custom {
            Some(color) => (
                readable_accent(color, Hsla::white(), false),
                readable_accent(color, Hsla::black(), true),
            ),
            None => (rgb(on_light), rgb(on_dark)),
        };
        // The accent tints the window's greys: backgrounds, panels and
        // buttons. Every accent gets the same amount, so the tint switch
        // does the same thing whatever colour is picked.
        let hue = custom.unwrap_or(rgb(on_light));
        let tint_amount = match (scheme.style.family(), dark) {
            _ if !scheme.tint_backgrounds => 0.0,
            (family, _) if family.flat() && dark => 0.05,
            (family, _) if family.flat() => 0.04,
            (_, true) => 0.06,
            (_, false) => 0.08,
        };
        let tone = |color: Hsla, share: f32| lerp(color, hue, tint_amount * share);
        // OLED black stays black.
        let canvas = if canvas == Hsla::black() {
            canvas
        } else {
            tone(canvas, 1.0)
        };
        // Dark XP and Windows 7 panels take as much tint as their canvas.
        let surface_share = match scheme.style.family() {
            Family::Glass | Family::Luna if dark => 1.0,
            _ => 0.5,
        };
        let surface = tone(rgb(surface), surface_share);
        // Picked colours are made to read on the tinted canvas.
        let accent = match custom {
            Some(color) => readable_accent(color, canvas, dark),
            _ => rgb(if dark { on_dark } else { on_light }),
        };
        // A grey accent fills title bars and selections as dark as a dark
        // window itself; lift it until the fill stands out. Every dark
        // canvas is dark enough that the fill stands out before white text
        // stops reading on it.
        let deep = if dark {
            (0..=6)
                .map(|step| lerp(deep, Hsla::white(), step as f32 * 0.05))
                .find(|fill| contrast(*fill, canvas) >= 1.25)
                .unwrap_or(deep)
        } else {
            deep
        };
        let bar = if scheme.tint_window_bar {
            deep
        } else {
            neutral_bar(canvas, dark)
        };
        let glass = glass_color(scheme.accent, custom, dark);
        Self {
            canvas,
            surface,
            ink,
            muted: rgb(muted),
            accent,
            accent_ink: if scheme.accent == Accent::Custom {
                // Whichever reads better on a colour picked by hand.
                let dark_ink = if dark { canvas } else { rgb(0x000000) };
                if contrast(Hsla::white(), accent) >= contrast(dark_ink, accent) {
                    Hsla::white()
                } else {
                    dark_ink
                }
            } else if dark {
                canvas
            } else {
                rgb(0xffffff)
            },
            deep,
            bar,
            bright,
            line: ink.opacity(if dark { 0.12 } else { 0.13 }),
            strong_line: ink.opacity(if dark { 0.3 } else { 0.32 }),
            hover: ink.opacity(if dark { 0.06 } else { 0.05 }),
            selection: accent.opacity(if dark { 0.2 } else { 0.14 }),
            danger: rgb(if dark { 0xf28b91 } else { 0xc1343f }),
            success: rgb(if dark { 0x6fd39a } else { 0x1b7a45 }),
            warning: rgb(if dark { 0xf2c56b } else { 0x9a6400 }),
            heart: rgb(0xe34b5f),
            glass: if scheme.tint_window_bar {
                glass
            } else {
                // Keep the glass's intensity, lose its hue.
                bar.alpha(glass.a)
            },
            tint: hue,
            tint_amount,
            dark,
        }
    }
    /// A grey the style draws, tinted by the accent as the window is.
    pub fn tone(&self, color: Hsla) -> Hsla {
        lerp(color, self.tint, self.tint_amount)
    }
    /// The hover tint laid over the surface, as one opaque colour.
    pub fn hover_solid(&self) -> Hsla {
        lerp(self.surface, self.ink, if self.dark { 0.07 } else { 0.05 })
    }
    /// The strong line laid over the surface, as one opaque colour.
    pub fn strong_line_solid(&self) -> Hsla {
        lerp(self.surface, self.ink, if self.dark { 0.28 } else { 0.24 })
    }
    /// A rail that reads on the card and on the window behind it, since
    /// group boxes leave controls on the window's own colour.
    pub fn rail(&self) -> Hsla {
        let (card, window) = (luminance(self.surface), luminance(self.canvas));
        let base = if (window < card) != self.dark {
            self.canvas
        } else {
            self.surface
        };
        lerp(base, self.ink, if self.dark { 0.28 } else { 0.24 })
    }
}

/// Register both weights of each shipped face before shaping any text.
pub fn init(cx: &mut App) {
    const FONTS: [&[u8]; 6] = [
        include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
        include_bytes!("../../assets/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../../assets/fonts/W95FA.otf"),
        include_bytes!("../../assets/fonts/W95FA-Bold.ttf"),
        include_bytes!("../../assets/fonts/Selawik-Regular.ttf"),
        include_bytes!("../../assets/fonts/Selawik-Semibold.ttf"),
    ];
    if let Err(error) = cx
        .text_system()
        .add_fonts(FONTS.into_iter().map(Cow::Borrowed).collect())
    {
        eprintln!("Could not load PkgDeck fonts: {error}");
    }
}

fn xp_face(installed: impl Fn(&str) -> bool) -> &'static str {
    if [
        "/System/Library/Fonts/Supplemental/Tahoma.ttf",
        "/usr/share/wine/fonts/tahoma.ttf",
        "/usr/share/fonts/truetype/wine/tahoma.ttf",
    ]
    .into_iter()
    .any(installed)
    {
        "Tahoma"
    } else {
        "Inter"
    }
}

/// Use GPUI's system font resolver for installed faces and script fallback.
pub fn font_family(scheme: Scheme) -> SharedString {
    // Probe fonts once, outside the per-frame work of transitions.
    static XP_FACE: std::sync::LazyLock<&str> =
        std::sync::LazyLock::new(|| xp_face(|path| std::path::Path::new(path).is_file()));
    match scheme.typeface {
        Typeface::Inter => "Inter",
        Typeface::System => ".SystemUIFont",
        Typeface::Style => match scheme.style.family() {
            Family::Retro => "W95FA",
            Family::Glass | Family::Fluent => "Selawik",
            Family::Luna => *XP_FACE,
            Family::Gel if cfg!(target_os = "macos") => "Lucida Grande",
            Family::Gel => "DejaVu Sans",
            Family::Breeze => "Noto Sans",
            Family::Modern | Family::Liquid | Family::Adwaita => "Inter",
        },
    }
    .into()
}

/// The logo's three faces in its 128-unit square: top, left and right.
const LOGO: [[(f32, f32); 4]; 3] = [
    [(64.0, 8.0), (112.0, 36.0), (64.0, 64.0), (16.0, 36.0)],
    [(16.0, 36.0), (64.0, 64.0), (64.0, 120.0), (16.0, 92.0)],
    [(64.0, 64.0), (112.0, 36.0), (112.0, 92.0), (64.0, 120.0)],
];

/// The colour the logo is drawn in for an accent.
pub fn logo_tint(accent: Accent, custom: Option<Hsla>) -> Hsla {
    custom
        .filter(|_| accent == Accent::Custom)
        .unwrap_or(rgb(accent_colors(accent).0))
}

/// The faces' colours: the logo's own blues for blue, shades of `hue`
/// otherwise.
fn logo_colors(hue: Hsla) -> [Hsla; 3] {
    if hue == rgb(accent_colors(Accent::Blue).0) {
        [rgb(0x60a5fa), rgb(0x2563eb), rgb(0x3b82f6)]
    } else {
        [
            lerp(hue, Hsla::white(), 0.4),
            hue,
            lerp(hue, Hsla::white(), 0.18),
        ]
    }
}

pub fn logo(hue: Hsla, size: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .child(art(move |bounds, window| {
            let scale = f32::from(bounds.size.width) / 128.;
            for (face, color) in LOGO.into_iter().zip(logo_colors(hue)) {
                let mut path = PathBuilder::fill();
                path.add_polygon(
                    &face.map(|(x, y)| bounds.origin + point(px(x * scale), px(y * scale))),
                    true,
                );
                shade::paint(window, path, color);
            }
        }))
}

/// The cube as `size` by `size` RGBA pixels, for the Dock, tray and window
/// icons. Each pixel averages 4 by 4 samples, so the edges are smooth.
pub fn logo_rgba(hue: Hsla, size: u32) -> Vec<u8> {
    const SAMPLES: u32 = 4;
    let colors = logo_colors(hue).map(channels);
    let scale = 128.0 / size as f32;
    let inside = |face: &[(f32, f32); 4], x: f32, y: f32| {
        let sides: [f32; 4] = std::array::from_fn(|i| {
            let ((ax, ay), (bx, by)) = (face[i], face[(i + 1) % 4]);
            (bx - ax) * (y - ay) - (by - ay) * (x - ax)
        });
        sides.iter().all(|&side| side >= 0.0) || sides.iter().all(|&side| side <= 0.0)
    };
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut hits) = ([0u32; 3], 0u32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = (x as f32 + (sx as f32 + 0.5) / SAMPLES as f32) * scale;
                    let py = (y as f32 + (sy as f32 + 0.5) / SAMPLES as f32) * scale;
                    if let Some(face) = LOGO.iter().position(|face| inside(face, px, py)) {
                        let [r, g, b, _] = colors[face];
                        sum = [sum[0] + r as u32, sum[1] + g as u32, sum[2] + b as u32];
                        hits += 1;
                    }
                }
            }
            if hits == 0 {
                pixels.extend([0; 4]);
            } else {
                let alpha = hits * 255 / (SAMPLES * SAMPLES);
                pixels.extend(sum.map(|channel| (channel / hits) as u8));
                pixels.push(alpha as u8);
            }
        }
    }
    pixels
}

/// The colour an icon takes where the older styles draw icons in colour,
/// as theirs were: boxes in cardboard, checks and arrows in green, bins
/// and gears in grey, and each source in its own colour.
pub fn icon_hue(name: &str) -> Option<Hsla> {
    let hex: u32 = match name {
        "package" | "apt" | "discover" | "toolbox" | "distrobox" => 0xc89a55,
        "search" | "filter" | "info" | "help" | "clock" => 0x4f86c6,
        "installed" | "updates" | "up" | "refresh" | "macos-updates" | "fwupd" => 0x2e9b3a,
        "install" | "down" | "flatpak" | "appimage" | "macos-apps" | "mas" => 0x3f7fd0,
        "remove" | "settings" | "sources" | "dev-caches" | "duplicates" | "system-image" => {
            0x8a95a3
        }
        "activity" | "npm" | "gem" => 0xc8392f,
        "projects" | "bell" | "lock" | "warning" | "homebrew" | "homebrew-cask" => 0xe0a526,
        "snap" => 0x6fb38f,
        "docker" => 0x2496ed,
        "podman" | "mise" => 0x8a3fa0,
        "cargo" | "rustup" | "composer" => 0xb5541c,
        "pnpm" | "bun" => 0xe8822a,
        "pip" | "pipx" | "uv" => 0x3a6fb0,
        _ => return None,
    };
    Some(rgb(hex))
}

/// A coloured icon's fill, top and bottom, and its outline: flat with a
/// black edge on Windows 98, shaded from light on XP, 7 and
/// Aqua.
fn icon_tones(family: Family, hue: Hsla) -> (Hsla, Hsla, Hsla) {
    match family {
        Family::Retro => {
            let fill = lerp(hue, Hsla::white(), 0.15);
            (fill, fill, lerp(hue, Hsla::black(), 0.75))
        }
        _ => (
            lerp(hue, Hsla::white(), 0.55),
            hue,
            lerp(hue, Hsla::black(), 0.45),
        ),
    }
}

/// Icons retain the old toolbar colours on the four period desktops.
/// Unknown sources get their own initials instead of sharing a package glyph.
pub fn icon(name: &str, size: f32, color: Hsla, style: Style) -> Div {
    icon_at(name, size, color, Some(style), 0.)
}

pub(super) fn icon_at(name: &str, size: f32, color: Hsla, style: Option<Style>, turn: f32) -> Div {
    let view = div().size(px(size)).flex_none();
    if !icons::drawn(name) {
        let letters = icons::monogram(name);
        let text = if size < 16. {
            letters.get(..1).unwrap_or("")
        } else {
            letters
        };
        let view = view
            .flex()
            .items_center()
            .justify_center()
            .text_color(color)
            .text_size(px(size * if size < 16. { 0.95 } else { 0.43 }))
            .font_weight(FontWeight::BOLD)
            .child(text.to_owned());
        return if size < 16. {
            view
        } else {
            view.rounded(px(size * 0.21)).border_1().border_color(color)
        };
    }
    let period = style.map(Style::family).filter(|family| !family.flat());
    let name = name.to_owned();
    // Resolve the ink during paint so GPUI can apply focus and group-hover
    // styles to vector icons in the same pass as text.
    view.text_color(color).child(art(move |bounds, window| {
        let color = window.text_style().color;
        let scale = f32::from(bounds.size.width) / 24.;
        let at = |x: f32, y: f32| bounds.origin + point(px(x * scale), px(y * scale));
        if name == "heart" {
            let mut path = PathBuilder::fill();
            path.move_to(at(12., 21.));
            path.cubic_bezier_to(at(2., 8.5), at(9., 18.), at(2., 13.));
            path.cubic_bezier_to(at(12., 6.), at(2., 3.), at(8., 1.));
            path.cubic_bezier_to(at(22., 8.5), at(16., 1.), at(22., 3.));
            path.cubic_bezier_to(at(12., 21.), at(22., 13.), at(15., 18.));
            path.close();
            shade::paint(window, path, color);
            return;
        }
        let mut ink = color;
        let mut width = 1.7;
        if let Some(family) = period {
            let polygons = icons::closed_shapes(&name);
            let rings = icons::rings(&name);
            let hue = icon_hue(&name);
            let (top, bottom) = if let Some(hue) = hue {
                let (top, bottom, outline) = icon_tones(family, hue);
                if polygons.is_empty() && rings.is_empty() {
                    ink = lerp(hue, Hsla::black(), 0.12).opacity(color.a);
                    width = 2.4;
                } else {
                    ink = outline.opacity(color.a);
                    width = 1.3;
                }
                // The original outlines are nearly black. For a light foreground,
                // reverse the shading so the handles, spokes and edges still read
                // against dark controls. Keep the hue and disabled opacity.
                if color.l > 0.55 {
                    ink = lerp(hue, Hsla::white(), 0.42).opacity(color.a);
                    (hue.opacity(color.a), outline.opacity(color.a))
                } else {
                    (top.opacity(color.a), bottom.opacity(color.a))
                }
            } else {
                let fill = if luminance(color) < 0.5 {
                    lerp(color, Hsla::white(), 0.62).alpha(color.a)
                } else {
                    color.opacity(0.3)
                };
                (fill, fill)
            };
            for polygon in polygons.iter() {
                let mut path = PathBuilder::fill();
                let points: Vec<_> = polygon.iter().map(|&(x, y)| at(x, y)).collect();
                path.add_polygon(&points, true);
                shade::paint(window, path, shade::gradient(top, bottom));
            }
            for &(x, y, r) in rings {
                let radius = px(r * scale);
                let disc =
                    gpui::Bounds::new(at(x - r, y - r), gpui::size(radius * 2., radius * 2.));
                window.paint_quad(
                    gpui::fill(disc, shade::gradient(top, bottom)).corner_radii(radius),
                );
            }
        }
        let mut path = shade::stroke((width * scale).max(1.));
        for stroke in icons::strokes(&name) {
            for (i, xy) in stroke.as_chunks::<2>().0.iter().enumerate() {
                let point = at(xy[0], xy[1]);
                if i == 0 {
                    path.move_to(point);
                } else {
                    path.line_to(point);
                }
            }
        }
        let mut arc = |x: f32, y: f32, r: f32, start: f32, end: f32| {
            let on_circle = |angle: f32| {
                at(
                    x + r * angle.to_radians().cos(),
                    y + r * angle.to_radians().sin(),
                )
            };
            let radii = point(px(r * scale), px(r * scale));
            path.move_to(on_circle(start));
            for angle in [(start + end) / 2., end] {
                path.arc_to(radii, px(0.), false, true, on_circle(angle));
            }
        };
        for &(x, y, r) in icons::rings(&name) {
            arc(x, y, r, 0., 360.);
        }
        match name.as_str() {
            "system-image" | "rustup" => arc(12., 12., 2.5, 0., 360.),
            "spinner" => arc(12., 12., 9., 360. * turn - 90., 360. * turn + 180.),
            "refresh" => {
                arc(12., 12., 9., -158.4, -21.6);
                arc(12., 12., 9., 21.6, 158.4);
            }
            _ => {}
        }
        shade::paint(window, path, ink);
    }))
}
#[cfg(test)]
mod paint_tests;
#[cfg(test)]
mod text_tests;

#[cfg(test)]
#[path = "theme_tests.rs"]
mod tests;
