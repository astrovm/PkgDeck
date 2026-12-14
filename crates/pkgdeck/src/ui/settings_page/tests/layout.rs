use super::*;
use crate::ui::scene::Fixture;
use gpui::px;

fn settings(tab: Tab) -> App {
    let mut app = app();
    app.page = model::Page::Settings;
    app.ui.settings_tab = tab;
    app.settings.setup_asked = true;
    app.settings.automatic_style = false;
    app.settings.style = Style::Modern;
    app.settings.appearance = Appearance::Light;
    app.settings.reduce_motion = true;
    app.settings.background_mode = true;
    app
}

// The test font paints no glyphs. Its underline spans the shaped line, so
// this checks the actual label width and also catches a wrap onto two lines.
fn check_labels(mut f: Fixture, labels: &[(&'static str, f32)]) {
    struct Underlined(gpui::Entity<Window>);
    impl Render for Underlined {
        fn render(&mut self, _: &mut NativeWindow, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().underline().child(self.0.clone())
        }
    }
    let view = f.root.root(&mut f.cx).expect("settings view");
    f.cx.replace_root_view(|_, _| Underlined(view));
    f.draw();
    for &(name, expected) in labels {
        let control = f.control(name);
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let area = control.scale(scale);
            let mut lines = window
                .painted_underlines()
                .into_iter()
                .filter(|line| area.contains(&line.bounds.center()));
            let line = lines.next().unwrap_or_else(|| panic!("no label in {name}"));
            assert!(lines.next().is_none(), "{name} wrapped");
            let width = line.bounds.size.width.0 / scale;
            assert!((width - expected).abs() < 0.6, "{name} spans {width}");
        });
    }
}

#[test]
fn style_previews_only_shrink_the_name_that_exceeds_the_card_inset() {
    let mut app = settings(Tab::Appearance);
    app.settings.text_size = TextSize::Larger;
    let mut f = Fixture::new(app, [1200., 1600.]);
    let tiger = f.control("style-Mac OS X Tiger");
    assert!((tiger.size.width - px(137.5)).abs() < px(1.));
    // At 125% the long name gets 108 points times the zoom. The six
    // letters of Modern keep their full 0.6 em advance at 13 points.
    check_labels(f, &[("style-Mac OS X Tiger", 135.), ("style-Modern", 58.5)]);
}

#[test]
fn density_scales_section_padding_and_row_spacing_together() {
    let mut f = Fixture::new(settings(Tab::Appearance), [1200., 1600.]);
    for (density, padding, gap) in [
        (Density::Compact, 13.44, 11.76),
        (Density::Roomy, 18.88, 16.52),
    ] {
        f.change_app(|app| app.settings.density = density);
        let last_card = f.control("style-GNOME 51");
        let theme = f.control("Theme-Light");
        let colours = f.control("Palette-Classic");
        // Between sections are two one-point borders, a 14-point gap
        // and the next section's 20-point heading.
        let between = theme.top() - last_card.bottom() - px(36.);
        assert!(
            (between - px(2. * padding + gap)).abs() < px(1.5),
            "{density:?}"
        );
        assert!((colours.top() - theme.bottom() - px(gap)).abs() < px(1.));
    }
}

#[test]
fn narrow_settings_reserve_space_for_the_number_field_and_shrink_long_labels() {
    let mut f = Fixture::new(settings(Tab::Updates), [390., 1800.]);
    let first = f.control("Check every-Minutes");
    let last = f.control("Check every-Weeks");
    assert!((last.right() - f.control("Check every-slider").right()).abs() < px(1.));
    assert!((first.size.width - px(53.25)).abs() < px(1.));
    // Of the 294 points inside the page, the unit labels share 164
    // after the editor and margins. Short labels stay at full size.
    check_labels(
        f,
        &[
            ("Check every-Minutes", 45.4),
            ("Settings-Appearance", 66.5),
            ("Settings-About", 40.5),
        ],
    );
}

#[test]
fn disabling_checks_dims_the_login_switch_and_locks_the_interval_units() {
    let mut app = settings(Tab::Updates);
    app.settings.check_interval = 10080;
    let mut f = Fixture::new(app, [1200., 1600.]);
    f.click("Check every-Weeks");
    f.keys("right down");
    assert_eq!(f.read_app(|app| app.settings.check_interval), 10080);
    f.keys("left");
    f.draw();
    assert_eq!(f.read_app(|app| app.settings.check_interval), 1440);
    assert_eq!(aria(&mut f.cx, "RadioButton", "Days")["toggled"], "True");
    assert!(aria(&mut f.cx, "Tab", "Updates").get("toggled").is_none());
    for (enabled, opacity, minutes) in [(false, 0.5, 1440), (true, 1., 10080)] {
        f.click("Background checks");
        assert_eq!(f.read_app(|app| app.settings.background_mode), enabled);
        let login = f.control("Start at login");
        f.cx.update(|window, _| {
            let area = login.scale(window.scale_factor());
            assert!(
                window.painted_quads().iter().any(|q| {
                    area.contains(&q.bounds.center())
                        && q.background.as_solid() == Some(gpui::white().opacity(opacity))
                }),
                "login switch thumb at {opacity}"
            );
        });
        f.click("Check every-Weeks");
        assert_eq!(f.read_app(|app| app.settings.check_interval), minutes);
    }
}

#[test]
fn all_ten_choices_fill_two_balanced_rows_on_a_wide_settings_page() {
    for text in [TextSize::Small, TextSize::Normal, TextSize::Larger] {
        let mut app = settings(Tab::Appearance);
        app.settings.text_size = text;
        let mut f = Fixture::new(app, [1600., 1500.]);
        let a = f.control("style-Automatic");
        let b = f.control("style-Modern");
        let e = f.control("style-Windows 7");
        let second = f.control("style-Windows 11");
        let last = f.control("style-GNOME 51");
        assert!(b.left() - a.right() >= px(9. * text.zoom()));
        assert_eq!(a.top(), e.top());
        assert!(second.top() > a.bottom());
        assert_eq!(a.left(), second.left());
        assert_eq!(e.right(), last.right());
        assert_eq!(second.top(), last.top());
    }
}

#[test]
fn accent_choices_wrap_evenly_without_shrinking_the_hit_targets() {
    for (style, width, text, counts) in [
        (Style::Modern, 900., TextSize::Normal, vec![11]),
        (Style::Modern, 460., TextSize::Normal, vec![6, 5]),
        (Style::Retro, 360., TextSize::Normal, vec![6, 5]),
        (Style::Adwaita, 360., TextSize::Larger, vec![3, 3, 3, 2]),
        (Style::Retro, 450., TextSize::Larger, vec![6, 5]),
        (Style::Modern, 518., TextSize::Normal, vec![11]),
        (Style::Modern, 517., TextSize::Normal, vec![6, 5]),
        (Style::Modern, 340., TextSize::Normal, vec![6, 5]),
        (Style::Modern, 339., TextSize::Normal, vec![4, 4, 3]),
    ] {
        let mut app = settings(Tab::Appearance);
        app.settings.style = style;
        app.settings.text_size = text;
        let mut f = Fixture::new(app, [width, 2600.]);
        let mut rows = Vec::new();
        let mut last_y = None;
        for name in Accent::ALL
            .map(Accent::name)
            .into_iter()
            .chain(["Custom accent"])
        {
            let bounds = f.control(name);
            assert!(
                (bounds.size.width - px(26. * text.zoom())).abs() < px(1.),
                "{name}"
            );
            assert!(bounds.right() < px(width), "{style:?} {width} {name}");
            if last_y != Some(bounds.top()) {
                rows.push(0);
                last_y = Some(bounds.top());
            }
            *rows.last_mut().expect("accent row") += 1;
        }
        assert_eq!(rows, counts, "{style:?} width {width}, {text:?}");
    }
}

#[test]
fn tab_does_not_move_the_thumb_of_a_switch() {
    for on in [false, true] {
        let mut app = settings(Tab::Appearance);
        app.settings.tint_backgrounds = on;
        let mut f = Fixture::new(app, [1200., 1500.]);
        let thumb = |f: &mut Fixture| {
            let toggle = f.control("Tint backgrounds");
            f.cx.update(|window, _| {
                let scale = window.scale_factor();
                let bounds = toggle.scale(scale);
                window
                    .rendered_scene()
                    .quads
                    .iter()
                    .rev()
                    .find(|q| {
                        bounds.contains(&q.bounds.center())
                            && (q.bounds.size.width.0 / scale - 18.).abs() < 1.
                    })
                    .expect("switch thumb")
                    .bounds
            })
        };
        let before = thumb(&mut f);
        f.click("Lavender");
        f.keys("tab tab");
        f.draw();
        assert!(crate::ui::scene::capture(&mut f)
            .iter()
            .any(|line| line.ends_with(" focused") && line.contains("Tint backgrounds")));
        assert_eq!(thumb(&mut f), before);
        f.cx.update(|window, _| {
            let ring = window
                .rendered_scene()
                .shadows
                .iter()
                .find(|s| s.inset.as_bool() && s.bounds.contains(&before.center()))
                .expect("switch focus ring");
            assert_eq!(
                (ring.shape_bounds.left() - ring.bounds.left()).0,
                2. * window.scale_factor()
            );
        });
    }
}
