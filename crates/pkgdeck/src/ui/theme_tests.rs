use super::*;

fn schemes() -> Vec<(Scheme, bool)> {
    let mut all = vec![];
    for style in Style::ALL {
        for accent in Accent::ALL {
            for dark in [false, true] {
                all.push((
                    Scheme {
                        style,
                        accent,
                        ..Scheme::default()
                    },
                    dark,
                ));
            }
        }
    }
    all
}

#[test]
fn old_desktops_keep_their_colours_in_the_dark() {
    let of = |style: Style, accent: Accent, dark| {
        Palette::of(
            Scheme {
                style,
                accent,
                ..Scheme::default()
            },
            dark,
        )
    };
    // Title bars and selections follow the accent in every style.
    for style in [Style::Retro, Style::Luna, Style::Glass, Style::Aqua] {
        for accent in [Accent::Blue, Accent::Teal] {
            assert_eq!(
                of(style, accent, true).deep,
                of(style, accent, false).deep,
                "{style:?} {accent:?}"
            );
        }
    }
    assert_eq!(of(Style::Retro, Accent::Navy, true).deep, rgb(0x000080));
    assert_eq!(
        of(Style::Retro, Accent::Navy, true).deep,
        of(Style::Retro, Accent::Navy, false).deep,
    );
    // Graphite, a grey as dark as the window, lifts off it in the dark.
    // On Retro's #3a3a3a, the first step (#474747) is still below 1.25.
    assert_eq!(of(Style::Retro, Accent::Graphite, true).deep, gray(80));
    for style in Style::ALL {
        let graphite = of(style, Accent::Graphite, true);
        assert!(
            contrast(graphite.deep, graphite.canvas) >= 1.25,
            "{style:?}"
        );
        assert!(contrast(Hsla::white(), graphite.deep) >= 4.5, "{style:?}");
    }
    // Windows 98 turns its grey down rather than going black, so its
    // bevels still show: lighter than black, darker than its fields'
    // ink.
    let grey = of(Style::Retro, Accent::Navy, true);
    assert_ne!(grey.canvas, Hsla::black());
    assert!(luminance(grey.surface) < luminance(grey.canvas));
}

#[test]
fn every_style_reads_in_light_and_dark_with_every_accent() {
    for (scheme, dark) in schemes() {
        let palette = Palette::of(scheme, dark);
        let at = format!("{:?} {:?} dark={dark}", scheme.style, scheme.accent);
        assert_eq!(palette.dark, dark);
        assert!(contrast(palette.ink, palette.canvas) >= 7.0, "{at}");
        assert!(contrast(palette.ink, palette.surface) >= 7.0, "{at}");
        assert!(contrast(palette.muted, palette.surface) >= 4.5, "{at}");
        assert!(contrast(palette.accent, palette.surface) >= 2.0, "{at}");
        // Dark canvases are darker than their ink, light ones lighter.
        assert_eq!(
            luminance(palette.canvas) < luminance(palette.ink),
            dark,
            "{at}"
        );
    }
    // Each desktop looks its own. Versions of one desktop may share
    // colours and differ in how they draw.
    for dark in [false, true] {
        let colours = |style| {
            let palette = Palette::of(
                Scheme {
                    style,
                    ..Scheme::default()
                },
                dark,
            );
            (palette.canvas, palette.surface)
        };
        for a in Style::ALL {
            for b in Style::ALL {
                if a != b && colours(a) == colours(b) {
                    assert_eq!(a.family(), b.family(), "{a:?} {b:?} dark={dark}");
                }
            }
        }
    }
}

#[test]
fn an_untinted_window_bar_is_grey_and_readable_and_the_rest_keeps_the_accent() {
    for style in Style::ALL {
        for dark in [false, true] {
            let scheme = |tint_window_bar| Scheme {
                style,
                accent: Accent::Red,
                tint_window_bar,
                ..Scheme::default()
            };
            let tinted = Palette::of(scheme(true), dark);
            let grey = Palette::of(scheme(false), dark);
            let context = format!("{style:?} dark={dark}");
            assert_eq!(tinted.bar, tinted.deep, "{context}");
            assert_eq!(channels(grey.bar)[0], channels(grey.bar)[1], "{context}");
            assert_eq!(channels(grey.bar)[1], channels(grey.bar)[2], "{context}");
            assert!(contrast(Hsla::white(), grey.bar) >= 4.5, "{context}");
            assert_eq!(grey.glass.a, tinted.glass.a, "{context}");
            assert_eq!(
                channels(grey.glass)[0],
                channels(grey.glass)[1],
                "{context}"
            );
            assert_eq!(
                channels(grey.glass)[1],
                channels(grey.glass)[2],
                "{context}"
            );
            // Only the bars and the glass lose the accent.
            assert_eq!(grey.accent, tinted.accent, "{context}");
            assert_eq!(grey.selection, tinted.selection, "{context}");
            assert_eq!(grey.canvas, tinted.canvas, "{context}");
        }
    }
}

#[test]
fn glass_keeps_the_swatch_intensity_when_the_title_bar_loses_its_hue() {
    let mut settings = crate::settings::Settings {
        style: Style::Glass,
        accent: Accent::Blue,
        custom_accent: "#19a04e".into(),
        ..Default::default()
    };
    let glass = |settings: &crate::settings::Settings, dark| {
        channels(Palette::of(Scheme::of(settings), dark).glass)
    };
    // Windows 7 starts with a neutral bar. White darkens to 102,
    // and the dark canvas (#0e0f11) averages to 15 before lifting.
    assert_eq!(glass(&settings, false), [102, 102, 102, 0x6b]);
    assert_eq!(glass(&settings, true), [75, 75, 75, 0xa8]);
    settings.set_window_bar_tint(Style::Glass, true);
    assert_eq!(glass(&settings, false), [0x74, 0xb8, 0xfc, 0x6b]);
    assert_eq!(glass(&settings, true), [0, 0x46, 0xad, 0xa8]);
    settings.accent = Accent::Custom;
    assert_eq!(glass(&settings, true), [0x19, 0xa0, 0x4e, 0x80]);
}

#[test]
fn solid_controls_contrast_with_their_card_and_the_window_behind_it() {
    // Retro's white fields are lighter than its grey window. Its
    // dark fields are darker. In both modes the rail needs the window.
    for (dark, hover, line, rail) in [(false, 242, 194, 146), (true, 45, 89, 108)] {
        let palette = Palette::of(
            Scheme {
                style: Style::Retro,
                ..Scheme::default()
            },
            dark,
        );
        assert_eq!(palette.hover_solid(), gray(hover));
        assert_eq!(palette.strong_line_solid(), gray(line));
        assert_eq!(palette.rail(), gray(rail));
        // Reversing the two backgrounds must keep the same rail.
        let reversed = Palette {
            canvas: palette.surface,
            surface: palette.canvas,
            ..palette
        };
        assert_eq!(reversed.rail(), palette.rail());
        assert_eq!(reversed.rail(), reversed.strong_line_solid());
    }
}

#[test]
fn modern_keeps_its_colours_whatever_the_new_choices() {
    let tinted = Scheme {
        tint_backgrounds: true,
        ..Scheme::default()
    };
    let modern = Palette::of(tinted, true);
    // Modern's greys, tinted with its blue.
    let blue = rgb(accent_colors(Accent::Blue).0);
    assert_eq!(modern.canvas, lerp(rgb(0x121212), blue, 0.05));
    // Modern's cards take half the tint. Dark XP and 7 take all of it.
    assert_eq!(modern.surface, rgb(0x1d1f22));
    for (style, surface) in [(Style::Luna, 0x2a2f39), (Style::Glass, 0x181e27)] {
        assert_eq!(
            Palette::of(Scheme { style, ..tinted }, true).surface,
            rgb(surface)
        );
    }
    assert_eq!(modern.accent, rgb(0x7aa7ff));
    let light = Palette::of(tinted, false);
    assert_eq!(light.canvas, lerp(rgb(0xe8edf5), blue, 0.04));
    assert_eq!(light.accent_ink, Hsla::white());
    let tuned = Scheme {
        roundness: 2.0,
        density: Density::Roomy,
        typeface: Typeface::System,
        custom_accent: Some(Hsla::red()),
        ..tinted
    };
    // A picked colour counts only once Custom is the accent.
    assert_eq!(Palette::of(tuned, true), modern);
    // Older styles bring their own colours whatever Modern's theme.
    let retro = |dark: DarkTheme| {
        Palette::of(
            Scheme {
                style: Style::Retro,
                dark,
                ..Scheme::default()
            },
            true,
        )
    };
    assert_eq!(retro(DarkTheme::Slate), retro(DarkTheme::Black));
}

#[test]
fn the_accent_tints_the_window_in_every_style_and_accent() {
    for style in Style::ALL {
        for dark in [false, true] {
            let at = format!("{style:?} dark={dark}");
            let wearing = |accent| {
                Palette::of(
                    Scheme {
                        style,
                        accent,
                        tint_backgrounds: true,
                        ..Scheme::default()
                    },
                    dark,
                )
            };
            let blue = wearing(Accent::Blue);
            let green = wearing(Accent::Green);
            // Blue gets the same tint as any other accent.
            assert!(blue.tint_amount > 0.0, "{at}");
            assert_eq!(blue.tint_amount, green.tint_amount, "{at}");
            assert!(green.tint_amount > 0.0, "{at}");
            assert_ne!(green.canvas, blue.canvas, "{at}");
            assert_ne!(green.surface, blue.surface, "{at}");
            let (_, surface, _, _) = Palette::family_colors(
                Scheme {
                    style,
                    ..Scheme::default()
                },
                dark,
            );
            let share = if dark && matches!(style.family(), Family::Glass | Family::Luna) {
                1.
            } else {
                0.5
            };
            assert_eq!(
                blue.surface,
                lerp(rgb(surface), blue.tint, blue.tint_amount * share),
                "{at}"
            );
            assert_eq!(
                green.tone(Hsla::white()),
                lerp(Hsla::white(), green.tint, green.tint_amount)
            );
        }
    }
    // Windows 11 in its own blue is Mica's plain #f3f3f3.
    let mica = Palette::of(
        Scheme {
            style: Style::Fluent,
            ..Scheme::default()
        },
        false,
    );
    assert_eq!(mica.canvas, rgb(0xf3f3f3));
    // OLED black stays black whatever the accent.
    let black = Palette::of(
        Scheme {
            dark: DarkTheme::Black,
            accent: Accent::Purple,
            tint_backgrounds: true,
            ..Scheme::default()
        },
        true,
    );
    assert_eq!(black.canvas, Hsla::black());
    assert_ne!(black.surface, gray(0x11));
    // Windows 7's dark blue gives way to near black.
    let glass = |accent| {
        Palette::of(
            Scheme {
                style: Style::Glass,
                accent,
                ..Scheme::default()
            },
            true,
        )
        .canvas
    };
    let green = glass(Accent::Green);
    assert!(luminance(green) < 0.01, "{green:?}");
    // Its own blue too: near black, not Media Center's navy.
    assert_eq!(glass(Accent::Blue), rgb(0x0e0f11));
}

#[test]
fn windows_7_light_tints_its_white_canvas_visibly() {
    let canvas = |tint_backgrounds| {
        Palette::of(
            Scheme {
                style: Style::Glass,
                accent: Accent::Blue,
                tint_backgrounds,
                ..Scheme::default()
            },
            false,
        )
        .canvas
    };
    let plain = canvas(false);
    assert_eq!(plain, rgb(0xffffff));
    // Tinted, the white reads as blue, not as white.
    let tinted = canvas(true);
    assert!(255 - channels(tinted)[0] >= 10, "{tinted:?}");
    assert!(channels(tinted)[2] > channels(tinted)[0], "{tinted:?}");
}

#[test]
fn turning_the_tint_off_keeps_the_greys_neutral_and_the_accent_on_controls() {
    for style in Style::ALL {
        for dark in [false, true] {
            let at = format!("{style:?} dark={dark}");
            let plain = |accent| {
                Palette::of(
                    Scheme {
                        style,
                        accent,
                        tint_backgrounds: false,
                        ..Scheme::default()
                    },
                    dark,
                )
            };
            let blue = plain(Accent::Blue);
            let green = plain(Accent::Green);
            assert_eq!(green.tint_amount, 0.0, "{at}");
            // The greys ignore the accent.
            assert_eq!(green.canvas, blue.canvas, "{at}");
            assert_eq!(green.surface, blue.surface, "{at}");
            assert_eq!(green.tone(Hsla::white()), Hsla::white(), "{at}");
            // The accent still colours selection, links and controls.
            assert_ne!(green.accent, blue.accent, "{at}");
            assert_ne!(green.selection, blue.selection, "{at}");
            // And the tint is what changes the greys.
            let tinted = Palette::of(
                Scheme {
                    style,
                    accent: Accent::Green,
                    ..Scheme::default()
                },
                dark,
            );
            if tinted.tint_amount > 0.0 {
                assert_ne!(tinted.canvas, green.canvas, "{at}");
            }
        }
    }
    // Modern in light is Classic's blue-grey, untouched by any accent.
    for accent in [Accent::Blue, Accent::Red, Accent::Custom] {
        let light = Palette::of(
            Scheme {
                accent,
                custom_accent: Some(Hsla::red()),
                tint_backgrounds: false,
                ..Scheme::default()
            },
            false,
        );
        assert_eq!(light.canvas, rgb(0xe8edf5), "{accent:?}");
        assert_eq!(light.surface, rgb(0xf7f9fd), "{accent:?}");
    }
}

#[test]
fn the_drawn_logo_matches_the_shipped_one_and_follows_the_accent() {
    // In blue, the drawn cube is the logo PkgDeck ships.
    let shipped = image::load_from_memory(include_bytes!("../../assets/logo-64.png"))
        .expect("valid test fixture")
        .to_rgba8()
        .into_raw();
    let blue = logo_tint(Accent::Blue, None);
    let drawn = logo_rgba(blue, 64);
    assert_eq!(drawn.len(), shipped.len());
    let off = drawn
        .iter()
        .zip(&shipped)
        .map(|(a, b)| a.abs_diff(*b) as u64)
        .sum::<u64>()
        / drawn.len() as u64;
    assert!(off <= 2, "{off}");
    // The tray uses these 64-pixel bounds. Check the edges and the
    // partly covered pixels on each side of the centered top vertex.
    let alpha_at = |x: usize, y: usize| drawn[(y * 64 + x) * 4 + 3];
    assert_eq!((alpha_at(7, 32), alpha_at(8, 32)), (0, 255));
    assert_eq!((alpha_at(55, 32), alpha_at(56, 32)), (255, 0));
    assert_eq!((alpha_at(31, 4), alpha_at(32, 4)), (191, 191));
    // Corners stay clear; each face takes a shade of the accent.
    let green = logo_tint(Accent::Green, None);
    let pixels = logo_rgba(green, 128);
    let at = |x: usize, y: usize| -> Hsla {
        let i = (y * 128 + x) * 4;
        gpui::rgba(u32::from_be_bytes([
            pixels[i],
            pixels[i + 1],
            pixels[i + 2],
            pixels[i + 3],
        ]))
        .into()
    };
    assert_eq!(at(0, 0).a, 0.);
    assert_eq!(at(127, 127).a, 0.);
    assert_eq!(at(64, 36), logo_colors(green)[0]);
    assert_eq!(at(40, 78), green);
    assert_eq!(at(88, 78), logo_colors(green)[2]);
    // A picked colour counts only once Custom is the accent.
    let red = Some(Hsla::red());
    assert_eq!(logo_tint(Accent::Custom, red), Hsla::red());
    assert_eq!(logo_tint(Accent::Green, red), green);
    assert_eq!(
        Palette::of(
            Scheme {
                accent: Accent::Green,
                ..Scheme::default()
            },
            false
        )
        .tint,
        green
    );
}

#[test]
fn a_picked_accent_is_made_to_read_with_ink_that_reads_on_it() {
    let picks = [
        0xffff00, 0xffffff, 0x000000, 0x777777, 0x00ff00, 0x0000ff, 0xff8800, 0x3a6ea5,
    ];
    for style in Style::ALL {
        for dark in [false, true] {
            for pick in picks {
                let scheme = Scheme {
                    style,
                    accent: Accent::Custom,
                    custom_accent: Some(rgb(pick)),
                    ..Scheme::default()
                };
                let palette = Palette::of(scheme, dark);
                let at = format!("{style:?} dark={dark} {pick:06x}");
                assert!(contrast(palette.accent, palette.canvas) >= 3.0, "{at}");
                assert!(contrast(palette.accent_ink, palette.accent) >= 3.0, "{at}");
            }
        }
    }
    // A colour that already reads is kept as it is.
    let blue = rgb(0x2050c0);
    assert_eq!(readable_accent(blue, Hsla::white(), false), blue);
    // Yellow on white darkens; black on black lightens.
    let yellow = readable_accent(rgb(0xffff00), Hsla::white(), false);
    assert!(luminance(yellow) < luminance(rgb(0xffff00)));
    let black = readable_accent(Hsla::black(), Hsla::black(), true);
    assert_eq!(black, gray(102));
    assert_eq!(
        readable_accent(Hsla::white(), Hsla::white(), false),
        gray(133)
    );
    // Custom without a colour is the blue it starts from.
    let unset = Palette::of(
        Scheme {
            accent: Accent::Custom,
            ..Scheme::default()
        },
        false,
    );
    assert_eq!(unset.accent, rgb(accent_colors(Accent::Custom).0));
    assert!((contrast(Hsla::white(), Hsla::black()) - 21.0).abs() < 0.01);
    assert_eq!(contrast(blue, blue), 1.0);
}

#[test]
fn colours_go_to_hex_and_back() {
    for color in [rgb(0x000000), rgb(0xffffff), rgb(0x3a6ea5), rgb(0x0a0b0c)] {
        assert_eq!(parse_hex(&hex(color)), Some(color));
    }
    assert_eq!(hex(rgb(0x0a0b0c)), "#0a0b0c");
    assert_eq!(parse_hex(" #FF8800 "), Some(rgb(0xff8800)));
    for bad in [
        "", "#", "ff8800", "#ff880", "#ff88000", "#gg8800", "#ff 800", "#ÿÿÿ",
    ] {
        assert_eq!(parse_hex(bad), None, "{bad}");
    }
}

#[test]
fn brightness_runs_from_black_to_white() {
    assert_eq!(luminance(Hsla::black()), 0.0);
    assert!((luminance(Hsla::white()) - 1.0).abs() < 1e-6);
    // Near black is linear; sRGB's mid grey is a fifth as bright as white.
    assert!((luminance(gray(10)) - 0.003035).abs() < 1e-6);
    assert!((luminance(gray(128)) - 0.2158).abs() < 1e-3);
    assert!((contrast(Hsla::white(), Hsla::black()) - 21.0).abs() < 1e-3);
}

#[test]
fn a_picked_accent_changes_only_as_much_as_it_needs_to_read() {
    let yellow = rgb(0xffe066);
    let navy = rgb(0x102060);
    for (color, canvas, dark) in [(yellow, Hsla::white(), false), (navy, rgb(0x1e1e1e), true)] {
        let readable = readable_accent(color, canvas, dark);
        let reads = contrast(readable, canvas);
        // It reads, but only just, still near the colour picked.
        assert!((3.0..4.0).contains(&reads), "{dark} {readable:?} {reads}");
        let moved = |pick: fn(Hsla) -> u8| pick(readable).abs_diff(pick(color));
        let most = [
            moved(|c| channels(c)[0]),
            moved(|c| channels(c)[1]),
            moved(|c| channels(c)[2]),
        ]
        .into_iter()
        .max()
        .expect("valid test fixture");
        assert!(most < 160, "{dark} {readable:?}");
    }
    // One that reads already stays.
    let blue = rgb(0x0050c8);
    assert_eq!(readable_accent(blue, Hsla::white(), false), blue);
}

#[test]
fn text_on_a_picked_accent_is_whichever_of_white_or_dark_reads_better() {
    let of = |accent, custom_accent| {
        Palette::of(
            Scheme {
                accent,
                custom_accent,
                ..Scheme::default()
            },
            false,
        )
        .accent_ink
    };
    assert_eq!(of(Accent::Custom, Some(rgb(0xffe066))), Hsla::black());
    assert_eq!(of(Accent::Custom, Some(rgb(0x102060))), Hsla::white());
    // A preset's own text colour, even on a light one.
    assert_eq!(of(Accent::Lavender, None), Hsla::white());
}

#[test]
fn every_dark_canvas_is_too_dark_for_a_fill_white_text_fails_on_to_blend_in() {
    // A fill white text reads on below 4.5 is at least 18.3% bright;
    // to stand out less than 1.25 from it, a canvas needs 13.6%. So
    // in a dark window the lift stops at standing out first.
    use crate::settings::DarkTheme;
    let picks = [
        None,
        Some(Hsla::white()),
        Some(rgb(0x808080)),
        Some(Hsla::black()),
    ];
    for dark in [DarkTheme::Charcoal, DarkTheme::Black, DarkTheme::Slate] {
        for style in Style::ALL {
            for tint_backgrounds in [false, true] {
                let accents = Accent::ALL.map(|accent| (accent, None));
                let custom = picks.map(|pick| (Accent::Custom, pick));
                for (accent, custom_accent) in accents.into_iter().chain(custom) {
                    let palette = Palette::of(
                        Scheme {
                            dark,
                            style,
                            accent,
                            custom_accent,
                            tint_backgrounds,
                            ..Scheme::default()
                        },
                        true,
                    );
                    assert!(
                        luminance(palette.canvas) < 0.136,
                        "{dark:?} {style:?} {accent:?} {:?}",
                        palette.canvas
                    );
                }
            }
        }
    }
}

#[test]
fn xp_uses_bundled_inter_when_tahoma_is_missing() {
    assert_eq!(xp_face(|_| false), "Inter");
    for path in [
        "/System/Library/Fonts/Supplemental/Tahoma.ttf",
        "/usr/share/wine/fonts/tahoma.ttf",
        "/usr/share/fonts/truetype/wine/tahoma.ttf",
    ] {
        assert_eq!(xp_face(|name| name == path), "Tahoma");
    }
}

#[test]
fn style_faces_honour_the_typeface_override() {
    let tahoma = std::path::Path::new("/System/Library/Fonts/Supplemental/Tahoma.ttf").is_file()
        || ["/usr/share/wine/fonts", "/usr/share/fonts/truetype/wine"]
            .iter()
            .any(|dir| std::path::Path::new(dir).join("tahoma.ttf").is_file());
    for (style, name) in [
        (Style::Retro, "W95FA"),
        (Style::Luna, if tahoma { "Tahoma" } else { "Inter" }),
        (
            Style::Aqua,
            if cfg!(target_os = "macos") {
                "Lucida Grande"
            } else {
                "DejaVu Sans"
            },
        ),
        (Style::Glass, "Selawik"),
        (Style::Fluent, "Selawik"),
        (Style::Modern, "Inter"),
        (Style::Liquid, "Inter"),
        (Style::Adwaita, "Inter"),
        (Style::Breeze, "Noto Sans"),
    ] {
        let family = |typeface| {
            font_family(Scheme {
                style,
                typeface,
                ..Scheme::default()
            })
        };
        assert_eq!(family(Typeface::Style).as_str(), name);
        assert_eq!(family(Typeface::Inter).as_str(), "Inter");
        assert_eq!(family(Typeface::System).as_str(), ".SystemUIFont");
    }
}

#[test]
fn only_period_styles_fill_the_search_lens_and_respect_disabled_opacity() {
    struct Lenses;
    impl gpui::Render for Lenses {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            let ink = Hsla::black().opacity(0.5);
            // A control symbol without a desktop style keeps its text ink.
            let control = icon_at("search", 48., ink, Default::default(), 0.);
            let mut row = div().flex().pl(px(7.)).pt(px(11.)).child(control);
            for style in Style::ALL {
                row = row.child(icon("search", 48., ink, style));
            }
            row
        }
    }

    let mut app = gpui::TestAppContext::single();
    let (_, cx) = app.add_window_view(|_, _| Lenses);
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        let lens_at = |x| {
            quads.iter().find(|q| {
                q.bounds.left() >= px(x).scale(scale)
                    && q.bounds.left() < px(x + 48.).scale(scale)
                    && q.corner_radii.top_left.0 > 0.
            })
        };
        assert!(lens_at(7.).is_none(), "control symbols have no fill");
        // The 24-unit drawing has its lens at (10,10) with radius 7.
        // At double size the upper left corner is six pixels in.
        for (i, style) in Style::ALL.into_iter().enumerate() {
            let x = 7. + (i + 1) as f32 * 48.;
            let lens = lens_at(x);
            let (top, bottom) = match style {
                Style::Retro => (0x6998cf, 0x6998cf),
                Style::Luna | Style::Glass | Style::Aqua => (0xb0c9e5, 0x4f86c6),
                _ => {
                    assert!(lens.is_none(), "{style:?} must stay monochrome");
                    continue;
                }
            };
            let lens = lens.unwrap_or_else(|| panic!("missing {style:?} lens"));
            assert_eq!(lens.bounds, shade::rect(x + 6., 17., 28., 28.).scale(scale));
            assert_eq!(lens.corner_radii.top_left, px(14.).scale(scale));
            assert_eq!(
                lens.background,
                shade::gradient(rgb(top).alpha(0.5), rgb(bottom).alpha(0.5)),
                "{style:?}"
            );
        }
    });
    app.quit();
    app.run_until_parked();
}

#[test]
fn period_icons_keep_their_shading_and_outline() {
    assert_eq!(icon_hue("macos-updates"), Some(rgb(0x2e9b3a)));
    assert_eq!(icon_hue("cancel"), None);
    assert_eq!(icon_hue("spinner"), None);
    let hue = icon_hue("package").expect("the package has a colour");
    for family in [Family::Retro, Family::Gel, Family::Glass, Family::Luna] {
        let (top, bottom, line) = icon_tones(family, hue);
        assert_eq!(top == bottom, family == Family::Retro);
        assert!(luminance(line) < luminance(bottom));
    }
}
