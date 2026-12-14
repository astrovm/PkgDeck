//! Pointer input shared by the title bar, sidebar and package list.
use super::{
    app_with, installed, px, Appearance, Fixture, Modifiers, MouseButton, Page, Style, TextSize,
};
use crate::{
    model::{Column, Confirmation},
    ui::skin::Skin,
};
use gpui::{
    point, ExternalPaths, FileDropEvent, MouseDownEvent, NavigationDirection, PathPaint, Pixels,
    Point, Underline,
};

const SIZE: [f32; 2] = [1280., 800.];

fn press_divider(f: &mut Fixture, name: &'static str, click_count: usize) -> Point<Pixels> {
    let position = f.control(name).center();
    f.cx.simulate_mouse_move(position, None, Modifiers::default());
    f.cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    });
    position
}

fn release(f: &mut Fixture, at: Point<Pixels>) {
    f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    f.draw();
    f.root
        .read_with(&f.cx, |view, _| {
            assert!(!view.app.dragging && view.drag.is_none());
        })
        .expect("drag finished");
}

fn reset_divider(f: &mut Fixture, name: &'static str) {
    let at = press_divider(f, name, 2);
    assert!(!f.read_app(|app| app.dragging), "{name}");
    release(f, at);
}

#[test]
fn double_click_resets_only_the_chosen_divider_and_saves_immediately() {
    let mut app = installed(3);
    app.settings.sidebar_width = 300.;
    app.settings.name_column = 0.4;
    app.settings.version_column = 0.25;
    app.settings.details_width = 0.5;
    let mut f = Fixture::new(app, SIZE);
    for (name, expected) in [
        ("Resize version", (300., 0.4, 0., 0.5)),
        ("Resize name", (300., 0., 0., 0.5)),
        ("Resize sidebar", (224., 0., 0., 0.5)),
        ("Resize details", (224., 0., 0., 0.)),
    ] {
        if name == "Resize details" {
            f.keys("ctrl-l home space");
            f.draw();
        }
        // The in-memory store has no file. Saving copies the current sort
        // into Settings, so a reset that forgets to save is still visible.
        f.change_app(|app| {
            app.sort = Some((Column::Version, false));
            app.settings.sort_column.clear();
        });
        reset_divider(&mut f, name);
        f.read_app(|app| {
            let s = &app.settings;
            assert_eq!(
                (
                    s.sidebar_width,
                    s.name_column,
                    s.version_column,
                    s.details_width
                ),
                expected,
                "{name}"
            );
            assert_eq!(s.sort_column, "version");
            assert!(!s.sort_ascending);
        });
    }
    f.root
        .read_with(&f.cx, |view, _| assert_eq!(view.list_width, 546.))
        .expect("default details use 44 percent of the 1000 pixel content");
}

#[test]
fn dragging_details_uses_scaled_content_and_saves_on_release_outside_the_window() {
    let mut app = installed(3);
    app.settings.text_size = TextSize::Larger;
    app.sort = Some((Column::Name, false));
    let mut f = Fixture::new(app, [1600., 1000.]);
    f.keys("ctrl-l home space");
    f.draw();
    let at = press_divider(&mut f, "Resize details", 1);
    // The right content edge is at 1565 physical pixels. The content spans
    // 1250 physical pixels, or 1000 at the window's 1.25 text scale.
    for (x, share, list) in [(1500., 0.3, 686.), (300., 0.65, 336.), (940., 0.5, 486.)] {
        f.cx.simulate_mouse_move(
            point(px(x), at.y),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        f.draw();
        f.root
            .read_with(&f.cx, |view, _| {
                assert!(view.app.dragging);
                assert_eq!(view.app.settings.details_width, share);
                assert_eq!(view.list_width, list);
                assert!(view.app.settings.sort_column.is_empty());
            })
            .expect("live resize");
    }
    release(&mut f, point(px(-5.), at.y));
    f.cx.simulate_mouse_move(at, None, Modifiers::default());
    f.read_app(|app| {
        assert_eq!(app.settings.details_width, 0.5);
        assert_eq!(app.settings.sort_column, "name");
    });
}

#[test]
fn sidebar_snaps_to_the_rail_below_120_and_expands_to_at_least_168() {
    for (style, rail, inset) in [
        (Style::Modern, 68., 0.),
        (Style::Fluent, 96., 1.),
        (Style::Glass, 68., 10.),
    ] {
        let mut app = installed(1);
        app.settings.style = style;
        let mut f = Fixture::new(app, SIZE);
        let at = press_divider(&mut f, "Resize sidebar", 1);
        for (x, stored, visible) in [
            (20., rail, rail),
            (119., 119., rail),
            (120., 120., 168.),
            (169., 169., 169.),
            (480., 360., 360.),
        ] {
            f.cx.simulate_mouse_move(
                point(px(x + inset), at.y),
                Some(MouseButton::Left),
                Modifiers::default(),
            );
            f.draw();
            f.root
                .read_with(&f.cx, |view, _| {
                    assert!(view.app.dragging);
                    assert_eq!(view.app.settings.sidebar_width, stored);
                    assert_eq!(view.sidebar_width, visible);
                })
                .expect("stored and rendered widths");
        }
        release(&mut f, point(px(480.), at.y));
    }
}

#[test]
fn the_title_bar_extends_only_an_available_seamless_sidebar_divider() {
    const HANDLE: &str = "Resize sidebar in title bar";
    let mut app = installed(1);
    app.settings.style = Style::Fluent;
    app.settings.text_size = TextSize::Larger;
    let mut f = Fixture::new(app, [1026., 800.]);
    assert!(f.cx.debug_bounds(HANDLE).is_none());
    f.cx.simulate_resize(gpui::size(px(1027.), px(800.)));
    f.draw();
    // The 1025 px content at 125% has a one-pixel frame on each side.
    // Title bar and page resize from the same point on the divider.
    let sidebar = f.control("Resize sidebar");
    let title = f.control(HANDLE);
    assert_eq!(title.center().x, sidebar.center().x);
    assert_eq!(title.bottom(), sidebar.top());
    f.change_app(|app| app.ui.open_dialog = true);
    assert!(f.cx.debug_bounds(HANDLE).is_none());
    f.change_app(|app| {
        app.ui.open_dialog = false;
        app.settings.style = Style::Aqua;
    });
    assert!(f.cx.debug_bounds(HANDLE).is_none());
    assert!(f.cx.debug_bounds("Resize sidebar").is_some());
}

#[test]
fn every_style_keeps_the_large_sidebar_cube_clear_of_the_frame_and_navigation() {
    for style in Style::ALL {
        for (size, text) in [
            (SIZE, TextSize::Normal),
            ([900., 650.], TextSize::Larger),
            ([700., 440.], TextSize::Small),
            ([360., 400.], TextSize::Larger),
        ] {
            let mut app = installed(1);
            app.settings.style = style;
            app.settings.text_size = text;
            let mut f = Fixture::new(app, size);
            let search = f.control("Search");
            let logo = f.control("Sidebar icon");
            let zoom = text.zoom();
            assert!(
                (f32::from(logo.size.width) - 32. * zoom).abs() <= 1.,
                "{style:?} {text:?}"
            );
            assert_eq!(logo.size.height, logo.size.width);
            assert!(
                logo.bottom() + px(6. * zoom) <= search.top(),
                "{style:?} {text:?}"
            );
            if size[0] < 1000. {
                assert!((logo.center().x - search.center().x).abs() <= px(1.));
            } else {
                let name = f.control("Sidebar name");
                assert!(name.left() > logo.right());
                assert!((name.center().y - logo.center().y).abs() <= px(1.));
            }
            if size[0] > 360. {
                let refresh = f.control("Refresh");
                let dy = f32::from(logo.center().y - refresh.center().y) / zoom;
                assert!(dy.abs() <= 5., "{style:?} {text:?} off by {dy}");
            }
            assert!(
                f.control("Settings").bottom() < px(size[1]),
                "{style:?} {text:?}"
            );
            f.cx.update(|window, _| {
                let scale = window.scale_factor();
                let mut paints = Vec::new();
                for path in &window.rendered_scene().paths {
                    path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
                }
                let bounds = logo.scale(scale);
                let faces = paints
                    .iter()
                    .filter(|p| bounds.contains(&p.bounds.center()));
                assert_eq!(faces.count(), 3, "missing sidebar cube on {style:?}");
                // No decorative edge may cross the cube, even with larger text.
                for q in window.painted_quads() {
                    if q.bounds.left() <= bounds.left() && q.bounds.right() >= bounds.right() {
                        for y in [q.bounds.top(), q.bounds.bottom()] {
                            assert!(
                                y <= bounds.top() || y >= bounds.bottom(),
                                "{style:?} {text:?} frame at {y:?}"
                            );
                        }
                    }
                }
            });
        }
    }
}

#[test]
fn narrow_failures_remain_separate_from_the_version_and_keep_their_warning() {
    let mut app = installed(2);
    for (row, reason) in app.rows.iter().zip(["Permission denied", "Disk full"]) {
        app.failed_rows.insert(row.identity(), reason.into());
    }
    app.rows[0].summary.clear();
    app.rows[1].summary = "A file viewer".into();
    let mut f = Fixture::new(app, [360., 520.]);
    for reason in ["Permission denied", "Disk full"] {
        assert!(f.aria("Label", reason).is_some(), "{reason}");
    }
    assert!(f.aria("Label", "A file viewer").is_none());
}

#[test]
fn the_sidebar_logo_scales_with_text_and_keeps_its_inset() {
    let mut app = installed(1);
    app.settings.text_size = TextSize::Small;
    let mut f = Fixture::new(app, SIZE);
    let nav = f.control("Installed");
    let logo = f.control("Sidebar icon");
    f.cx.update(|window, _| {
        let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
        for path in &window.rendered_scene().paths {
            path.append_to(&mut paints, &mut curves, &mut tiles);
        }
        let top = paints
            .iter()
            .find(|p| p.color.as_solid() == Some(gpui::Hsla::from(gpui::rgb(0x60a5fa))))
            .expect("top of the sidebar cube")
            .bounds;
        // The top face spans 3/4 of a 32px square inset 6px from the buttons.
        let scale = window.scale_factor();
        let center = f32::from(nav.left()) + (6. + 16.) * 0.9;
        assert!((top.center().x.0 / scale - center).abs() <= 1.);
        assert!((top.size.width.0 / scale - f32::from(logo.size.width) * 0.75).abs() < 0.01);
    });
}

// GPUI's test font has no glyph pixels. An inherited underline gives us the
// position and colour of each real label without changing its layout.
fn underlined(app: crate::App) -> (Fixture, Skin) {
    let mut f = Fixture::new(app, SIZE);
    let skin = f.root.read_with(&f.cx, |view, _| view.skin).expect("skin");
    f.underline();
    (f, skin)
}

fn icon_and_label(f: &mut Fixture, name: &'static str) -> (PathPaint, Underline) {
    let button = f.control(name);
    f.cx.update(|window, _| {
        let bounds = button.scale(window.scale_factor());
        let scene = window.rendered_scene();
        let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
        for path in &scene.paths {
            path.append_to(&mut paints, &mut curves, &mut tiles);
        }
        let mut icons = paints
            .into_iter()
            .filter(|p| bounds.contains(&p.bounds.center()));
        let mut labels = scene
            .underlines
            .iter()
            .filter(|l| bounds.contains(&l.bounds.center()));
        let icon = icons
            .next()
            .unwrap_or_else(|| panic!("missing {name} icon"));
        let label = labels
            .next()
            .unwrap_or_else(|| panic!("missing {name} label"));
        assert!(icons.next().is_none(), "extra {name} icon strokes");
        assert!(labels.next().is_none(), "wrapped {name} label");
        assert!(
            !icon.bounds.is_empty() && !label.bounds.is_empty(),
            "{name}"
        );
        (icon, *label)
    })
}

#[test]
fn tab_keeps_wide_sidebar_icons_and_labels_in_place_at_each_text_size() {
    for style in Style::ALL {
        for text in [
            TextSize::Small,
            TextSize::Normal,
            TextSize::Large,
            TextSize::Larger,
        ] {
            let mut app = installed(1);
            app.settings.style = style;
            app.settings.text_size = text;
            let (mut f, skin) = underlined(app);
            for (name, ring) in [
                ("Search", skin.palette.accent),
                (
                    "Installed",
                    skin.selected_ink().unwrap_or(skin.palette.accent),
                ),
            ] {
                let button = f.control(name);
                let outlined = |f: &mut Fixture| {
                    f.cx.update(|window, _| {
                        let bounds = button.scale(window.scale_factor());
                        window
                            .rendered_scene()
                            .quads
                            .iter()
                            .any(|q| q.bounds == bounds && q.border_color == ring)
                    })
                };
                let (icon, label) = icon_and_label(&mut f, name);
                assert!(!outlined(&mut f), "{style:?} {text:?} {name}");
                f.keys("tab");
                f.draw();
                assert!(outlined(&mut f), "{style:?} {text:?} {name}");
                let (focused_icon, focused_label) = icon_and_label(&mut f, name);
                assert_eq!(
                    (focused_icon.bounds, focused_label.bounds),
                    (icon.bounds, label.bounds),
                    "{style:?} {text:?} {name}"
                );
            }
        }
    }
}

#[test]
fn sidebar_hover_preserves_the_selected_page_highlight() {
    let mut f = Fixture::new(installed(1), SIZE);
    let palette = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("sidebar palette");
    for (name, fill) in [("Updates", palette.hover), ("Installed", palette.selection)] {
        let button = f.control(name);
        f.cx.simulate_mouse_move(button.center(), None, Modifiers::default());
        f.draw();
        f.cx.update(|window, _| {
            let bounds = button.scale(window.scale_factor());
            assert!(
                window.painted_quads().iter().any(|quad| {
                    quad.bounds == bounds && quad.background.as_solid() == Some(fill)
                }),
                "{name}"
            );
        });
    }
}

#[test]
fn hovering_package_actions_and_the_selected_filter_keeps_icons_in_the_label_ink() {
    use gpui::Styled;
    use serde_json::json;

    for style in Style::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let mut app = app_with(
                Page::Installed,
                style,
                appearance,
                json!([{
                    "kind":"package", "name":"tool", "source":"apt",
                    "installed":"1", "candidate":"2", "update":"available"
                }]),
            );
            app.page_sources.insert(
                Page::Installed,
                ["apt".to_owned(), "flatpak".to_owned()].into(),
            );
            app.refresh_items();
            app.choose(0, true);
            let (mut f, skin) = underlined(app);
            let p = skin.palette;
            let primary = skin
                .button(true)
                .text_style()
                .color
                .expect("primary button ink");
            for (name, ink, opacity, hover_fill) in [
                ("Update", primary, 0.94, false),
                (
                    "2 sources",
                    skin.selected_ink().unwrap_or(p.accent),
                    0.94,
                    false,
                ),
                ("Remove", p.danger, 1., true),
            ] {
                let button = f.control(name);
                for (at, expected, fill) in [
                    (button.center(), ink.opacity(opacity), hover_fill),
                    (point(px(0.), px(0.)), ink, false),
                ] {
                    f.cx.simulate_mouse_move(at, None, Modifiers::none());
                    f.draw();
                    let context = format!("{style:?} {appearance:?} {name} at {at:?}");
                    let (icon, label) = icon_and_label(&mut f, name);
                    assert_eq!(label.color, expected, "{context}");
                    assert_eq!(icon.color.as_solid(), Some(expected), "{context}");
                    let tint = match style {
                        Style::Luna | Style::Glass | Style::Aqua => p.accent.opacity(0.14),
                        _ => p.hover,
                    };
                    let painted = f.cx.update(|window, _| {
                        let bounds = button.scale(window.scale_factor());
                        window.rendered_scene().quads.iter().any(|q| {
                            q.bounds == bounds
                                && q.content_mask.bounds.contains(&bounds.center())
                                && q.background.as_solid() == Some(tint)
                        })
                    });
                    assert_eq!(painted, fill, "{context}");
                }
            }
        }
    }
}

#[test]
fn updates_badge_stays_inside_the_button_and_clear_of_the_arrow() {
    let mut app = installed(1);
    app.background.available = 143;
    let mut f = Fixture::new(app, [819., 539.]);
    let accent = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette.accent)
        .expect("palette");
    let compact = f.control("Updates").top();
    for (width, height, shift) in [(819., 539., 0.), (819., 540., 18.), (820., 540., 18.)] {
        f.cx.simulate_resize(gpui::size(px(width), px(height)));
        f.draw();
        let button = f.control("Updates");
        assert_eq!(button.top(), compact + px(shift));
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let button = button.scale(scale);
            let badge = window
                .painted_quads()
                .into_iter()
                .find(|q| {
                    q.background.as_solid() == Some(accent) && button.contains(&q.bounds.center())
                })
                .expect("update count on the Updates button")
                .bounds;
            let mut paths = Vec::new();
            for path in &window.rendered_scene().paths {
                path.append_to(&mut paths, &mut Vec::new(), &mut Vec::new());
            }
            let arrow = paths
                .iter()
                .find(|p| button.contains(&p.bounds.center()))
                .expect("update arrow")
                .bounds;
            assert!(badge.left() >= button.left() && badge.right() <= button.right());
            assert!(badge.top() >= button.top() && badge.bottom() <= button.bottom());
            if width < 820. {
                assert_eq!(badge.size.height.0, 16. * scale);
                assert!((badge.center().x.0 - arrow.center().x.0).abs() <= scale);
                assert!(badge.top().0 >= arrow.bottom().0 + scale);
            } else {
                assert_eq!(badge.size.height.0, 19. * scale);
                assert_eq!(badge.right().0, button.right().0 - 12. * scale);
                assert!((badge.center().y.0 - button.center().y.0).abs() <= scale);
                assert!(badge.left() > arrow.right());
            }
        });
    }
}

#[test]
fn the_updates_rail_keeps_the_exact_count_in_its_hint() {
    let mut f = Fixture::new(installed(1), [480., 620.]);
    for (count, selector) in [
        (999, "Badge 999"),
        (1000, "Badge 999+"),
        (98765, "Badge 999+"),
    ] {
        f.change_app(|app| app.background.available = count);
        let button = f.aria("Button", "Updates").expect("updates");
        assert_eq!(button["description"], format!("Updates ({count})"));
        assert!(f.cx.debug_bounds(selector).is_some(), "{button}");
    }
    f.cx.simulate_resize(gpui::size(px(1100.), px(620.)));
    f.draw();
    assert!(f.cx.debug_bounds("Badge 98765").is_some());
}

#[test]
fn clearing_the_update_count_removes_the_badge_and_its_hint() {
    let mut f = Fixture::new(installed(1), [480., 620.]);
    f.change_app(|app| app.background.available = 3);
    assert!(f.cx.debug_bounds("Badge 3").is_some());
    assert_eq!(
        f.aria("Button", "Updates").expect("updates")["description"],
        "Updates (3)"
    );
    assert_eq!(
        f.aria("Button", "Installed").expect("installed")["description"],
        "Installed"
    );

    f.change_app(|app| app.background.available = 0);
    assert!(f.cx.debug_bounds("Badge 3").is_none());
    assert!(f.cx.debug_bounds("Badge 0").is_none());
    assert_eq!(
        f.aria("Button", "Updates").expect("updates")["description"],
        "Updates"
    );
}

#[test]
fn compact_filter_hints_keep_the_full_accessible_label() {
    let mut app = installed(1);
    app.settings.text_size = TextSize::Larger;
    app.settings.style = Style::Adwaita;
    let mut f = Fixture::new(app, [360., 400.]);
    for (page, label, hint) in [
        ("Installed", "Filter installed packages", "Filter packages"),
        ("Search", "Search apps and packages", "Search packages"),
    ] {
        f.click(page);
        let node = f
            .aria("TextInput", label)
            .expect("unchanged accessible label");
        assert_eq!(node["placeholder"], hint, "{node}");
    }
}

#[test]
fn the_header_and_filter_gain_space_at_540_pixels() {
    let mut f = Fixture::new(installed(1), [900., 539.]);
    let header = f.control("Activity");
    let filter = f.control("Filter installed packages");
    f.cx.simulate_resize(gpui::size(px(900.), px(540.)));
    f.draw();
    assert_eq!(f.control("Activity").top(), header.top() + px(10.));
    assert_eq!(
        f.control("Filter installed packages").top(),
        filter.top() + px(15.)
    );
}

#[test]
fn the_page_shows_write_progress_only_outside_update_checks_and_activity() {
    const LABEL: &str = "Installing tool";
    let mut app = installed(1);
    app.busy = true;
    app.progress.label = LABEL.into();
    app.progress.fraction = Some(0.375);
    let mut f = Fixture::new(app, SIZE);
    let progress = |f: &mut Fixture| f.aria("ProgressIndicator", LABEL);
    assert!(progress(&mut f).is_none());
    f.change_app(|app| app.writing = true);
    assert_eq!(
        progress(&mut f).expect("write progress")["numeric_value"],
        0.375
    );
    f.change_app(|app| app.checking_updates = true);
    assert!(progress(&mut f).is_none());
    f.change_app(|app| {
        app.checking_updates = false;
        app.drawer_open = true;
    });
    assert!(progress(&mut f).is_none());
}

#[test]
fn page_content_slides_and_fades_then_stops_requesting_frames() {
    use std::time::{Duration, Instant};

    fn frame(f: &mut Fixture) -> (Pixels, f32, usize) {
        let field = f.control("Filter installed packages");
        f.cx.update(|window, cx| {
            let scale = window.scale_factor();
            let center = field.center().scale(scale);
            let fill = window
                .painted_quads()
                .into_iter()
                .filter(|q| q.bounds.size.height.0 == 38. * scale && q.bounds.contains(&center))
                .filter_map(|q| q.background.as_solid())
                .find(|fill| fill.a > 0.)
                .expect("painted filter");
            (field.top(), fill.a, window.simulate_next_frame(cx))
        })
    }

    let mut app = installed(1);
    app.platform.set_system_motion(false);
    // Instant::elapsed saturates at zero before the start. Hold the first
    // frame there so its position and opacity do not depend on machine speed.
    app.page_changed = Instant::now() + Duration::from_secs(60);
    let mut f = Fixture::new(app, SIZE);
    let (top, opacity, idle) = frame(&mut f);
    assert_eq!(opacity, 1.);
    f.change_app(|app| app.settings.reduce_motion = false);
    let (start, opacity, pending) = frame(&mut f);
    assert_eq!(start, top + px(6.));
    assert!((opacity - 0.75).abs() < 0.001);
    assert!(pending > idle);

    // After one third of the duration less than 30% of the slide remains.
    f.change_app(|app| app.page_changed = Instant::now() - Duration::from_millis(40));
    let (moving, opacity, _) = frame(&mut f);
    assert!((top..=top + px(2.)).contains(&moving));
    assert!((0.925..=1.).contains(&opacity));

    f.change_app(|app| app.page_changed = Instant::now() - Duration::from_millis(120));
    assert_eq!(frame(&mut f), (top, 1., idle));
}

#[test]
fn column_drags_clamp_at_both_limits_and_ignore_motion_after_release() {
    for (name, min, max) in [("Resize name", 0.15, 0.8), ("Resize version", 0.1, 0.6)] {
        let mut f = Fixture::new(installed(3), SIZE);
        let share = |f: &Fixture| {
            f.read_app(|app| {
                if name == "Resize name" {
                    app.settings.name_column
                } else {
                    app.settings.version_column
                }
            })
        };
        let at = press_divider(&mut f, name, 1);
        for (x, expected) in [(30., min), (1260., max)] {
            f.cx.simulate_mouse_move(
                point(px(x), at.y),
                Some(MouseButton::Left),
                Modifiers::default(),
            );
            f.draw();
            assert_eq!(share(&f), expected, "{name} at {x}");
        }
        release(&mut f, point(px(1260.), at.y));
        f.cx.simulate_mouse_move(at, None, Modifiers::default());
        assert_eq!(share(&f), max);
    }
}

// The title bar remains hittable while a modal occludes the page.
fn title_bar() -> Point<Pixels> {
    point(px(480.), px(16.))
}

fn back(f: &mut Fixture) {
    let at = title_bar();
    let button = MouseButton::Navigate(NavigationDirection::Back);
    f.cx.simulate_mouse_move(at, None, Modifiers::default());
    f.cx.simulate_mouse_down(at, button, Modifiers::default());
    f.cx.simulate_mouse_up(at, button, Modifiers::default());
    f.draw();
}

#[test]
fn mouse_back_respects_the_dialog_and_inline_review_then_returns_to_the_list() {
    let mut app = installed(3);
    app.settings.style = Style::Fluent;
    let mut f = Fixture::new(app, SIZE);
    f.keys("ctrl-l end space ctrl-f");
    f.change_app(|app| app.ui.open_dialog = true);
    back(&mut f);
    assert!(f.read_app(|app| app.ui.open_dialog && app.page_open));
    f.keys("escape");
    f.change_app(|app| {
        app.review_on_page = true;
        app.active_rows.insert(app.rows[2].identity());
        app.confirmation = Some(Confirmation {
            action: "Remove tool-0002?".into(),
            ..Default::default()
        });
    });
    back(&mut f);
    assert!(f.read_app(|app| app.page_open && app.review_on_page && !app.active_rows.is_empty()));
    f.keys("escape");
    f.draw();
    assert!(f.read_app(|app| app.page_open && !app.review_on_page && app.active_rows.is_empty()));
    back(&mut f);
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert!(!view.app.page_open);
            assert_eq!(view.app.selected_index(), Some(2));
            assert!(view.list_focus.is_focused(window));
        })
        .expect("selected package in the list");
    f.keys("ctrl-f");
    f.draw();
    back(&mut f);
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert_eq!(view.app.selected_index(), Some(2));
            assert!(!view.list_focus.is_focused(window));
        })
        .expect("no navigation from the list");
}

fn drop_files(f: &mut Fixture, files: &[&str]) {
    let position = title_bar();
    f.cx.simulate_mouse_move(position, None, Modifiers::default());
    let paths = ExternalPaths(files.iter().map(std::path::PathBuf::from).collect());
    f.cx.simulate_event(FileDropEvent::Entered { position, paths });
    f.cx.simulate_event(FileDropEvent::Pending { position });
    f.cx.simulate_event(FileDropEvent::Submit { position });
    f.cx.simulate_event(FileDropEvent::Ended);
    f.draw();
}

#[test]
fn dropping_files_opens_only_one_nonempty_path_outside_a_dialog() {
    const FILE: &str = "/nonexistent/pkgdeck/fixture package.deb";
    let mut app = installed(1);
    app.settings.style = Style::Fluent;
    app.ui.open_dialog = true;
    let mut f = Fixture::new(app, SIZE);
    drop_files(&mut f, &[FILE]);
    assert!(f.read_app(|app| app.ui.open_dialog && !app.opening && !app.busy));
    f.keys("escape");
    f.draw();
    for files in [
        &[][..],
        &[""][..],
        &[FILE, "/nonexistent/pkgdeck/second.deb"][..],
    ] {
        drop_files(&mut f, files);
        assert!(f.read_app(|app| !app.opening && !app.busy), "{files:?}");
    }
    drop_files(&mut f, &[FILE]);
    assert!(f.read_app(|app| app.opening && app.busy && !app.writing));
    assert!(f.aria("Label", "Opening…").is_some());
}

#[test]
fn a_file_drop_cannot_interrupt_shutdown_before_the_last_frame() {
    let mut f = Fixture::new(installed(2), SIZE);
    let position = title_bar();
    let paths = ExternalPaths(
        ["/nonexistent/pkgdeck/dropped.deb".into()]
            .into_iter()
            .collect(),
    );
    f.cx.simulate_mouse_move(position, None, Modifiers::default());
    f.cx.simulate_event(FileDropEvent::Entered { position, paths });
    f.cx.simulate_event(FileDropEvent::Pending { position });
    f.root
        .update(&mut f.cx, |view, _, _| view.app.quit())
        .expect("quit with a drop in progress");
    f.cx.simulate_event(FileDropEvent::Submit { position });
    f.cx.simulate_event(FileDropEvent::Ended);
    f.read_app(|app| {
        assert!(!app.opening && !app.busy);
        assert!(app.opened.is_none());
    });
}

#[test]
fn closing_keeps_the_scaled_sidebar_band_aligned_with_the_title_bar() {
    let mut app = installed(1);
    app.settings.style = Style::Fluent;
    app.settings.text_size = TextSize::Larger;
    app.settings.sidebar_width = 245.;
    let mut f = Fixture::new(app, [1600., 1000.]);
    f.draw();
    let (width, ink) = f
        .root
        .read_with(&f.cx, |view, _| {
            (view.sidebar_width * 1.25, view.skin.palette.canvas)
        })
        .expect("sidebar");
    f.change_app(|app| app.quit());
    assert!(f.aria("Status", "Closing PkgDeck…").is_some());
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        assert!(window.painted_quads().iter().any(|q| {
            q.background.as_solid() == Some(ink)
                && (q.bounds.size.width.0 - width * scale).abs() < 0.6
                && q.bounds.origin.y.0 < 12. * scale
                && q.bounds.size.height.0 > 12. * scale
        }));
    });
}

#[test]
fn tab_keeps_the_toolbar_and_all_its_labels_in_place() {
    let mut moved = Vec::new();
    for style in Style::ALL {
        for text in [TextSize::Normal, TextSize::Larger] {
            let mut app = installed(1);
            app.settings.style = style;
            app.settings.text_size = text;
            let (mut f, _) = underlined(app);
            let names = ["All sources", "Activity", "Refresh"];
            let positions = |f: &mut Fixture| {
                names.map(|name| {
                    let button = f.control(name);
                    let (icon, label) = icon_and_label(f, name);
                    (button, icon.bounds, label.bounds)
                })
            };
            let before = positions(&mut f);
            f.keys("ctrl-f");
            for name in names {
                f.keys("shift-tab");
                f.draw();
                let focus = super::focused_control(&mut f, "shift-tab", name);
                assert!(focus.contains(name), "{focus}");
                if before != positions(&mut f) {
                    moved.push((style, text, name));
                }
            }
        }
    }
    assert!(moved.is_empty(), "focus moved the toolbar: {moved:?}");
}

#[test]
fn tab_keeps_column_labels_aligned_with_the_rows() {
    for style in Style::ALL {
        let mut app = installed(1);
        app.settings.style = style;
        let (mut f, _) = underlined(app);
        f.keys("ctrl-f");
        let labels = |f: &mut Fixture| {
            let center = f.control("Resize name").center();
            let left = f.control("tool-0000").left();
            f.cx.update(|window, _| {
                let scale = window.scale_factor();
                let y = center.scale(scale).y.0;
                let mut lines = window
                    .painted_underlines()
                    .into_iter()
                    .filter(|u| {
                        u.bounds.left() > left.scale(scale)
                            && (u.bounds.top().0 - y).abs() < 13. * scale
                    })
                    .map(|u| u.bounds)
                    .collect::<Vec<_>>();
                // GPUI groups paint commands by overlap with the focus ring.
                lines.sort_by(|a, b| a.left().0.total_cmp(&b.left().0));
                lines
            })
        };
        let before = labels(&mut f);
        assert_eq!(before.len(), 3);
        for _ in 0..5 {
            f.keys("tab");
            f.draw();
            if super::focused_control(&mut f, "tab", "Name").contains("Name") {
                break;
            }
        }
        assert!(super::focused_control(&mut f, "tab", "Name").contains("Name"));
        assert_eq!(labels(&mut f), before, "{style:?}");
        f.cx.update(|window, _| {
            let ring = window
                .rendered_scene()
                .shadows
                .iter()
                .find(|s| s.inset.as_bool() && s.bounds.contains(&before[0].center()))
                .expect("Name focus ring");
            assert_eq!(
                (ring.shape_bounds.left() - ring.bounds.left()).0,
                window.scale_factor()
            );
        });
    }
}
