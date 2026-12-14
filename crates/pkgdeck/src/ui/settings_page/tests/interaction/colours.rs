use super::*;
use crate::ui::shade;
use gpui::hsla;

fn release(f: &mut Fixture, key: &'static str) {
    f.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("picker key"),
    });
    f.draw();
}

#[test]
fn the_hex_editor_preserves_drafts_and_escape_closes_only_the_picker() {
    let mut f = fixture(settings(Tab::Appearance));
    click(&mut f, "Custom accent");
    click(&mut f, "Custom accent hex-field");
    replace(&mut f, appearance::CUSTOM_HEX, "#ff0");
    let field =
        |f: &mut Fixture| aria(&mut f.cx, "TextInput", "Custom accent, #rrggbb")["value"].clone();
    assert_eq!(field(&mut f), "#ff0");
    read(&f, |app| {
        assert_eq!(app.settings.accent, Accent::Blue);
        assert!(app.settings.custom_accent.is_empty());
    });
    f.cx.simulate_input("000");
    f.draw();
    assert_eq!(field(&mut f), "#ff0000");
    read(&f, |app| {
        assert_eq!(app.settings.accent, Accent::Custom);
        assert_eq!(app.settings.custom_accent, "#ff0000");
    });
    replace(&mut f, appearance::CUSTOM_HEX, "#00gg00");
    assert_eq!(field(&mut f), "#00gg00");
    release(&mut f, "g");
    assert_eq!(aria(&mut f.cx, "Button", "Custom accent")["expanded"], true);
    release(&mut f, "escape");
    assert_eq!(
        aria(&mut f.cx, "Button", "Custom accent")["expanded"],
        false
    );
    assert!(!has(&mut f, "TextInput", "Custom accent, #rrggbb"));
    click(&mut f, "Custom accent");
    assert_eq!(field(&mut f), "#ff0000");
    click(&mut f, "Teal");
    assert_eq!(
        aria(&mut f.cx, "Button", "Custom accent")["expanded"],
        false
    );
    click(&mut f, "Custom accent");
    click(&mut f, "Use colour");
    read(&f, |app| {
        assert_eq!(app.settings.accent, Accent::Custom);
        assert_eq!(app.settings.custom_accent, "#ff0000");
        assert_eq!(app.ui.settings.picker, None);
    });
}

#[test]
fn colour_tracks_paint_the_spectrum_and_edit_one_component_at_a_time() {
    let mut app = settings(Tab::Appearance);
    app.settings.custom_accent = "#ff0000".into();
    let mut f = fixture(app);
    click(&mut f, "Custom accent");
    let gradients = f.cx.update(|window, _| {
        window
            .painted_quads()
            .into_iter()
            .map(|q| q.background)
            .collect::<Vec<_>>()
    });
    let red = hsla(0., 1., 0.5, 1.);
    for gradient in [
        shade::across(hsla(0., 0., 0.5, 1.), red),
        shade::across(hsla(0., 1., 0., 1.), red),
        shade::across(red, hsla(0., 1., 1., 1.)),
    ] {
        assert!(gradients.contains(&gradient), "{gradient:?}");
    }
    click(&mut f, "Hue-slider");
    assert_eq!(
        read(&f, |app| app.settings.custom_accent.clone()),
        "#00ffff"
    );
    click(&mut f, "Saturation-slider");
    assert_eq!(
        read(&f, |app| app.ui.settings.picker),
        Some(hsla(0.5, 0.5, 0.5, 1.))
    );
    // The hue track keeps the full spectrum even for a muted accent.
    f.cx.update(|window, _| {
        let quads = window.painted_quads();
        let hue = |n: i32| hsla(n as f32 / 6., 1., 0.5, 1.);
        for i in 0..6 {
            let band = shade::across(hue(i), hue(i + 1));
            assert!(quads.iter().any(|q| q.background == band), "hue band {i}");
        }
    });
    click(&mut f, "Lightness-slider");
    f.keys("end");
    f.draw();
    assert_eq!(
        read(&f, |app| app.settings.custom_accent.clone()),
        "#ffffff"
    );
    f.keys("left");
    f.draw();
    assert_eq!(
        read(&f, |app| app.ui.settings.picker),
        Some(hsla(0.5, 0.5, 0.99, 1.))
    );
    for (name, text, index, maximum) in [
        ("Hue, slider", "180°", 180., 360.),
        ("Saturation, slider", "50%", 50., 100.),
        ("Lightness, slider", "99%", 99., 100.),
    ] {
        let slider = aria(&mut f.cx, "Slider", name);
        assert_eq!(slider["value"], text);
        assert_eq!(slider["numeric_value"], index);
        assert_eq!(slider["min_numeric_value"], 0.);
        assert_eq!(slider["max_numeric_value"], maximum);
        assert_eq!(slider["numeric_value_step"], 1.);
        assert_eq!(slider["orientation"], "Horizontal");
        for action in ["Focus", "Increment", "Decrement", "SetValue"] {
            assert!(actionable(&slider, action), "{name} lacks {action}");
        }
    }
}

#[test]
fn the_desktop_can_disable_animations_without_changing_the_saved_preference() {
    for style in [Style::Modern, Style::Retro] {
        let mut app = settings(Tab::Appearance);
        app.settings.style = style;
        app.settings.reduce_motion = false;
        app.page_changed -= std::time::Duration::from_secs(1);
        app.platform.set_system_motion(true);
        let mut f = fixture(app);
        let node = aria(&mut f.cx, "CheckBox", "Animations");
        assert_eq!(node["description"], "Off in system settings");
        assert_eq!(node["toggled"], "False");
        assert!(!actionable(&node, "Click"));
        click(&mut f, "Animations");
        assert!(!read(&f, |app| app.settings.reduce_motion));
        update(&mut f, |app| app.platform.set_system_motion(false));
        let node = aria(&mut f.cx, "CheckBox", "Animations");
        assert_eq!(node["toggled"], "True");
        assert!(actionable(&node, "Click"));
        let control = bounds(&mut f, "Animations");
        let accent = f
            .root
            .read_with(&f.cx, |view, _| view.skin.palette.accent)
            .expect("switch colour");
        f.cx.update(|window, _| {
            let area = control.scale(window.scale_factor());
            assert!(
                window.painted_quads().iter().any(|q| {
                    area.contains(&q.bounds.center()) && q.background.as_solid() == Some(accent)
                }),
                "enabled {style:?} control must regain full opacity"
            );
        });
        click(&mut f, "Animations");
        assert!(read(&f, |app| app.settings.reduce_motion));
        assert_eq!(
            aria(&mut f.cx, "CheckBox", "Animations")["toggled"],
            "False"
        );
    }
}

#[test]
fn a_quarter_step_places_the_thumb_and_filled_ticks_at_the_selected_stop() {
    let mut f = fixture(settings(Tab::Appearance));
    click(&mut f, "Roundness-slider");
    f.keys("left");
    f.draw();
    assert_eq!(read(&f, |app| app.settings.roundness), 0.75);
    assert_eq!(
        aria(&mut f.cx, "Slider", "Roundness, slider")["value"],
        "75%"
    );
    let slider = bounds(&mut f, "Roundness-slider");
    let palette = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("appearance palette");
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        let y = f32::from(slider.center().y);
        // The key press shows a two-pixel focus border inside the slider.
        let inset = 10. + 2.;
        let left = f32::from(slider.left()) + inset;
        let width = f32::from(slider.size.width) - 2. * inset;
        let quads = window.painted_quads();
        let at = |x: f32, diameter: f32, color| {
            quads.iter().any(|q| {
                let b = q.bounds;
                (b.size.width.0 / scale - diameter).abs() < 1.
                    && (b.size.height.0 / scale - diameter).abs() < 1.
                    && ((b.left().0 + b.right().0) / (2. * scale) - x).abs() < 1.
                    && ((b.top().0 + b.bottom().0) / (2. * scale) - y).abs() < 1.
                    && q.background.as_solid() == Some(color)
            })
        };
        assert!(at(left + width * 0.375, 18., gpui::white()));
        for i in 0..=8 {
            let x = left + 2. + (width - 4.) * i as f32 / 8.;
            let color = if i < 4 {
                palette.accent_ink
            } else {
                palette.muted
            };
            assert!(at(x, 4., color), "tick {i}");
        }
    });
}

#[test]
fn layout_choices_keep_their_selection_after_rescaling() {
    let mut f = fixture(settings(Tab::Appearance));
    for (density, gap) in [("Density-Compact", 11.76), ("Density-Roomy", 16.52)] {
        click(&mut f, density);
        let selected = bounds(&mut f, density);
        let next = bounds(&mut f, "Font-Inter");
        assert!((next.top() - selected.bottom() - px(gap)).abs() < px(1.));
        let surface = f
            .root
            .read_with(&f.cx, |view, _| view.skin.palette.surface)
            .expect("marker colour");
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            assert!(
                window.painted_quads().iter().any(|q| {
                    let b = q.bounds;
                    q.background.as_solid() == Some(surface)
                        && (b.left().0 / scale - f32::from(selected.left()) - 3.).abs() < 1.
                        && (b.top().0 / scale - f32::from(selected.top()) - 3.).abs() < 1.
                        && (b.size.width.0 / scale - 78.).abs() < 1.
                        && (b.size.height.0 / scale - 28.).abs() < 1.
                }),
                "marker must follow {density}"
            );
        });
    }
    click(&mut f, "Font-Inter");
    click(&mut f, "Text size-Larger");
    read(&f, |app| {
        assert_eq!(app.settings.density, Density::Roomy);
        assert_eq!(app.settings.typeface, Typeface::Inter);
        assert_eq!(app.settings.text_size, TextSize::Larger);
    });
    for label in ["Roomy", "Inter", "Larger"] {
        assert_eq!(aria(&mut f.cx, "RadioButton", label)["toggled"], "True");
    }
    for selector in [
        "Density-Roomy",
        "Density-Compact",
        "Font-Inter",
        "Text size-Larger",
    ] {
        let width = bounds(&mut f, selector).size.width;
        assert!((width - px(105.)).abs() < px(1.), "{selector}: {width:?}");
    }
    let tab = bounds(&mut f, "Settings-Appearance");
    f.root
        .update(&mut f.cx, |view, window, _| {
            let mut font = gpui::font(theme::font_family(view.skin.scheme));
            font.weight = FontWeight::SEMIBOLD;
            let text = "Appearance";
            let run = gpui::TextRun {
                len: text.len(),
                font,
                color: view.skin.palette.ink,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let label = window
                .text_system()
                .layout_line(text, px(16.875), &[run], None)
                .width;
            let measured = view.setting_text_width(window, text, 13.5);
            assert!((px(measured * 1.25) - label).abs() < px(0.01));
            assert!((tab.size.width - (label + px(40.)).max(px(105.))).abs() < px(1.));
        })
        .expect("scaled tab label");
    click(&mut f, "style-Windows 98");
    assert!(!has(&mut f, "Slider", "Roundness, slider"));
    assert!(!has(&mut f, "RadioGroup", "Palette"));
    assert_eq!(
        aria(&mut f.cx, "RadioButton", "Windows 98")["toggled"],
        "True"
    );
    click(&mut f, "style-Modern");
    assert!(has(&mut f, "Slider", "Roundness, slider"));
    assert!(has(&mut f, "RadioGroup", "Palette"));
    assert_eq!(
        aria(&mut f.cx, "RadioButton", "Windows 98")["toggled"],
        "False"
    );
}

// painted_quads() omits vector art. Record just its paint commands using
// GPUI's headless renderer interface, without a GPU or saved screenshots.
mod paths {
    use super::*;
    use gpui::{
        size, AppContext, DevicePixels, HeadlessAppContext, HeadlessAtlas, NoopTextSystem,
        PathPaint, PlatformAtlas, PlatformHeadlessRenderer, Scene, Size,
    };
    use std::{cell::RefCell, rc::Rc, sync::Arc};

    struct Recorder(Rc<RefCell<Vec<PathPaint>>>);

    impl PlatformHeadlessRenderer for Recorder {
        fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
            Arc::new(HeadlessAtlas::default())
        }

        fn render_scene(&mut self, scene: &Scene, _: Size<DevicePixels>) -> gpui::Result<()> {
            let mut paints = self.0.borrow_mut();
            paints.clear();
            for path in &scene.paths {
                path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
            }
            Ok(())
        }

        fn render_scene_to_image(
            &mut self,
            scene: &Scene,
            size: Size<DevicePixels>,
        ) -> gpui::Result<image::RgbaImage> {
            self.render_scene(scene, size)?;
            Ok(image::RgbaImage::default())
        }
    }

    fn paths(app: App) -> (f32, Vec<PathPaint>) {
        let paints = Rc::new(RefCell::new(Vec::new()));
        let target = paints.clone();
        let mut cx =
            HeadlessAppContext::with_platform(Arc::new(NoopTextSystem), Arc::new(()), move || {
                Ok(Some(Box::new(Recorder(target.clone()))))
            });
        cx.update(crate::setup);
        let root = cx
            .open_window(size(px(1200.), px(1800.)), |_, cx| {
                cx.new(|cx| Window::new(app, cx))
            })
            .expect("headless settings");
        let scale = cx
            .update_window(root.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
                window.scale_factor()
            })
            .expect("draw settings");
        cx.capture_screenshot(root.into()).expect("record paths");
        cx.update_window(root.into(), |_, window, _| window.remove_window())
            .expect("close settings");
        cx.run_until_parked();
        (scale, paints.take())
    }

    #[test]
    fn custom_swatch_has_twenty_four_overlapping_sectors_around_one_centre() {
        let (scale, paints) = paths(settings(Tab::Appearance));
        let sectors: Vec<_> = paints
            .iter()
            .filter_map(|paint| {
                let color = paint.color.as_solid()?;
                (color.s == 0.8 && color.l == 0.58).then_some((color.h, paint.bounds))
            })
            .collect();
        assert_eq!(sectors.len(), 24);
        let sector = |i: usize| {
            sectors
                .iter()
                .find(|(h, _)| *h == i as f32 / 24.)
                .expect("hue")
                .1
        };
        let center = sector(0).origin;
        for i in 0..24 {
            let b = sector(i);
            // Each band is 15 degrees wide plus a 1.5 degree overlap.
            let angles = [15. * i as f32, 15. * i as f32 + 16.5];
            for (origin, lo, hi, offsets) in [
                (
                    center.x.0,
                    b.left().0,
                    b.right().0,
                    angles.map(|a| a.to_radians().cos()),
                ),
                (
                    center.y.0,
                    b.top().0,
                    b.bottom().0,
                    angles.map(|a| a.to_radians().sin()),
                ),
            ] {
                let [a, b] = offsets;
                assert!(((lo - origin) / scale - 9.5 * a.min(b).min(0.)).abs() < 0.01);
                assert!(((hi - origin) / scale - 9.5 * a.max(b).max(0.)).abs() < 0.01);
            }
        }
        let mut app = settings(Tab::Appearance);
        app.settings.accent = Accent::Custom;
        app.settings.custom_accent = "#112233".into();
        let (_, selected) = paths(app);
        assert!(!selected
            .iter()
            .any(|p| p.color.as_solid() == Some(hsla(0., 0.8, 0.58, 1.))));
    }

    #[test]
    fn about_scales_the_logo_with_text_size() {
        for (size, expected) in [(TextSize::Small, 27.), (TextSize::Larger, 37.5)] {
            let mut app = settings(Tab::About);
            app.settings.text_size = size;
            let (scale, paints) = paths(app);
            // The top face spans three quarters of the logo's 40 point box.
            let top = Hsla::from(gpui::rgb(0x60a5fa));
            assert!(paints.iter().any(|p| p.color.as_solid() == Some(top)
                && (p.bounds.size.width.0 / scale - expected).abs() < 0.01));
        }
    }
}

#[test]
fn a_single_move_and_release_updates_roundness_inside_and_outside_the_slider() {
    let mut f = fixture(settings(Tab::Appearance));
    let slider = bounds(&mut f, "Roundness-slider");
    let left = MouseButton::Left;
    let mods = Modifiers::none();
    let start = slider.center();
    let end = point(slider.right() - px(1.), start.y);
    let outside = point(slider.left() - px(8.), start.y + px(60.));
    for (from, to, expected) in [(start, end, 2.), (end, outside, 0.)] {
        f.cx.simulate_mouse_move(from, None, mods);
        f.cx.simulate_mouse_down(from, left, mods);
        f.cx.simulate_mouse_move(to, left, mods);
        f.cx.simulate_mouse_up(to, left, mods);
        f.draw();
        read(&f, |app| {
            assert!(!app.dragging);
            assert_eq!(app.settings.roundness, expected);
        });
    }
}

#[test]
fn the_thumb_matches_the_track_without_waiting_for_a_spring_during_a_drag() {
    let mut app = settings(Tab::Appearance);
    app.platform.set_system_motion(false);
    app.settings.reduce_motion = false;
    app.page_changed -= std::time::Duration::from_secs(1);
    let mut f = fixture(app);
    let slider = bounds(&mut f, "Roundness-slider");
    let end = point(slider.right() - px(10.), slider.center().y);
    f.cx.simulate_mouse_down(end, MouseButton::Left, Modifiers::none());
    f.draw();
    assert_eq!(read(&f, |app| app.settings.roundness), 2.);
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        let area = slider.scale(scale);
        let thumb = window
            .painted_quads()
            .into_iter()
            .find(|q| {
                q.bounds.size.width.0 == 18. * scale
                    && q.background.as_solid() == Some(gpui::white())
                    && area.contains(&q.bounds.center())
            })
            .expect("slider thumb");
        assert!((thumb.bounds.center().x.0 / scale - f32::from(end.x)).abs() <= 1.);
    });
    f.cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
}

#[test]
fn the_selected_accent_has_a_contrasting_check_mark_even_on_a_custom_colour() {
    for (accent, custom) in [
        (Accent::Blue, ""),
        (Accent::Custom, "#ebffac"),
        (Accent::Custom, "#14486c"),
    ] {
        let mut app = settings(Tab::Appearance);
        app.settings.accent = accent;
        app.settings.custom_accent = custom.to_owned();
        let mut f = fixture(app);
        let swatch = bounds(
            &mut f,
            if accent == Accent::Custom {
                "Custom accent"
            } else {
                "Blue"
            },
        );
        let color = crate::ui::theme::parse_hex(custom).unwrap_or_else(|| {
            read(&f, |app| {
                Palette::of(crate::ui::theme::Scheme::of(&app.settings), false).accent
            })
        });
        f.cx.update(|window, _| {
            let center = swatch.center().scale(window.scale_factor());
            let (mut inks, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
            for path in &window.rendered_scene().paths {
                path.append_to(&mut inks, &mut curves, &mut tiles);
            }
            let mark = inks
                .iter()
                .find(|paint| paint.bounds.contains(&center))
                .expect("accent tick");
            let ink = mark.color.as_solid().expect("tick ink");
            assert!(
                crate::ui::theme::contrast(color, ink) >= 4.5,
                "{accent:?}, {custom}"
            );
        });
    }
}
