use super::*;
use egui_kittest::{kittest::Queryable, Harness};

fn draw<S>(
    state: S,
    mut widget: impl FnMut(&mut Ui, &mut S) + 'static,
) -> Harness<'static, (bool, S)>
where
    S: 'static,
{
    let mut harness = Harness::builder()
        .with_size(vec2(480.0, 240.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            move |ui, (ready, state): &mut (bool, S)| {
                if !*ready {
                    let root =
                        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
                    crate::setup(ui.ctx(), &root, None);
                    set_reduce_motion(ui.ctx(), true);
                    *ready = true;
                } else {
                    widget(ui, state);
                }
            },
            (false, state),
        );
    harness.run_steps(3);
    harness
}

fn click<S: 'static>(harness: &mut Harness<'_, (bool, S)>, at: Pos2) {
    harness.hover_at(at);
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.step();
    }
}

#[test]
fn compact_buttons_have_square_hit_areas_and_keep_the_full_width_for_layout() {
    for (small, height) in [(false, 36.0), (true, 30.0)] {
        for (icon, icon_only, min_width, trailing, compact_width) in [
            (Some("search"), true, 0.0, 0.0, Some(height)),
            (Some("search"), true, -10.0, -3.0, Some(height - 3.0)),
            (Some("search"), true, height, 0.0, Some(height)),
            (Some("search"), true, 56.0, 24.0, Some(80.0)),
            (Some("search"), false, 0.0, 0.0, None),
            (None, true, 0.0, 0.0, None),
        ] {
            let mut harness = draw(
                (Rect::NOTHING, 0.0, false),
                move |ui, (rect, full_width, clicked)| {
                    let mut button = Button::new(Look::Secondary, "Inspect package details")
                        .icon_only(icon_only)
                        .min_width(min_width)
                        .trailing(trailing);
                    if let Some(icon) = icon {
                        button = button.icon(icon);
                    }
                    if small {
                        button = button.small();
                    }
                    *full_width = button.full_width(ui);
                    let response = button.show(ui);
                    *rect = response.interact_rect;
                    *clicked |= response.clicked();
                },
            );
            let (rect, full_width, _) = harness.state().1;
            assert_eq!(rect.height(), height);
            if let Some(width) = compact_width {
                assert_eq!(rect.width(), width);
                assert!(full_width > rect.width());
            } else {
                assert!(rect.width() > height);
                assert!((rect.width() - full_width).abs() < 0.01);
            }
            click(&mut harness, rect.right_center() - vec2(1.0, 0.0));
            assert!(harness.state().1 .2, "the right edge must be clickable");
        }
    }
}

#[test]
fn button_labels_and_icons_leave_room_for_trailing_controls() {
    for (small, icon) in [(false, false), (false, true), (true, true)] {
        let harness = draw(Rect::NOTHING, move |ui, rect| {
            let mut button = Button::new(Look::Primary, "Inspect").trailing(32.0);
            if icon {
                button = button.icon("cancel");
            }
            if small {
                button = button.small();
            }
            *rect = button.show(ui).rect;
        });
        let rect = harness.state().1;
        let content = Rect::from_min_max(rect.min, rect.max - vec2(32.0, 0.0));
        let shapes = &harness.output().shapes;
        let label = shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "Inspect" => {
                Some(Rect::from_min_size(text.pos, text.galley.size()))
            }
            _ => None,
        });
        let label = label.expect("the button paints its label");
        assert!(content.contains_rect(label));
        assert!((label.center().y - content.center().y).abs() < 0.51);
        if icon {
            let path = shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Path(path) if path.points.len() == 2 => {
                    Some(Rect::from_two_pos(path.points[0], path.points[1]))
                }
                _ => None,
            });
            let path = path.expect("the cancel icon paints a diagonal");
            assert!(content.contains_rect(path));
            assert!((path.center().y - content.center().y).abs() < 0.51);
            // The diagonal spans the middle 14 of the icon's 24 design units.
            assert!((path.width() - if small { 9.33 } else { 10.5 }).abs() < 0.02);
            assert!((label.left() - path.right() - if small { 11.33 } else { 11.75 }).abs() < 0.51);
            assert!((content.center().x - (label.right() + path.left()) / 2.0).abs() < 2.5);
        } else {
            assert!((label.center().x - content.center().x).abs() < 0.51);
        }
    }
}

#[test]
fn a_pressed_button_moves_its_face_without_moving_the_click_target() {
    for enabled in [true, false] {
        let mut harness = draw((Rect::NOTHING, false, false), move |ui, state| {
            let response = Button::new(Look::Primary, "Apply")
                .enabled(enabled)
                .show(ui);
            *state = (
                response.interact_rect,
                response.hovered(),
                response.is_pointer_button_down_on(),
            );
        });
        let hit = harness.state().1 .0;
        let face = |harness: &Harness<'_, (bool, (Rect, bool, bool))>| {
            harness
                .output()
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect)
                        if (rect.rect.center() - hit.center()).length() < 0.01 =>
                    {
                        Some((rect.rect, rect.fill))
                    }
                    _ => None,
                })
                .expect("the button paints a filled face")
        };
        let (rest, fill) = face(&harness);
        assert_eq!(rest, hit);
        harness.hover_at(hit.center());
        harness.run_steps(3);
        let (_, hover_fill) = face(&harness);
        assert_eq!(
            hover_fill != fill,
            enabled,
            "face {fill:?} -> {hover_fill:?}, response {:?}",
            harness.state().1
        );
        harness.event(egui::Event::PointerButton {
            pos: hit.center(),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(3);
        let (pressed, _) = face(&harness);
        assert_eq!(harness.state().1 .0, hit);
        assert_eq!(harness.state().1 .2, enabled);
        let inset = if enabled { 0.6 } else { 0.0 };
        assert!((pressed.left() - hit.left() - inset).abs() < 0.01);
        assert!((pressed.top() - hit.top() - inset).abs() < 0.01);
    }
}

#[test]
fn a_switch_draws_the_knob_at_the_end_that_matches_its_state() {
    let mut harness = draw((Rect::NOTHING, false), |ui, (rect, on)| {
        *rect = switch(ui, on, true, "Automatic updates").rect;
    });
    let original = harness.state().1 .0;
    let knob = |harness: &Harness<'_, (bool, (Rect, bool))>| {
        harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Circle(circle) if circle.fill == Color32::WHITE => {
                    Some((circle.center, circle.radius))
                }
                _ => None,
            })
            .expect("the switch paints a white thumb")
    };
    let (off, radius) = knob(&harness);
    assert_eq!(off, Pos2::new(original.left() + 12.0, original.center().y));
    assert_eq!(radius, 9.0);
    click(&mut harness, original.center());
    harness.run_steps(3);
    let (on, radius) = knob(&harness);
    assert_eq!(harness.state().1, (original, true));
    assert_eq!(on, Pos2::new(original.right() - 12.0, original.center().y));
    assert!((radius - 9.6).abs() < 0.01);
}

#[test]
fn a_classic_switch_puts_its_check_on_the_right_but_clicks_on_either_side() {
    let mut harness = draw((Rect::NOTHING, false), |ui, (rect, on)| {
        let retro = theme::Skin {
            style: crate::settings::Style::Retro,
            ..theme::Skin::default()
        };
        *rect = theme::with_skin(retro, || switch(ui, on, true, "Automatic updates")).rect;
    });
    let check = |harness: &Harness<'_, (bool, (Rect, bool))>| {
        harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Path(path) if path.points.len() == 3 => {
                    Some(Rect::from_points(&path.points))
                }
                _ => None,
            })
    };
    let (hit, on) = harness.state().1;
    assert!(!on);
    assert!(check(&harness).is_none());
    click(&mut harness, hit.left_center() + vec2(2.0, 0.0));
    assert_eq!(harness.state().1, (hit, true));
    let tick = check(&harness).expect("a checked switch shows a tick");
    assert!(hit.contains_rect(tick));
    assert!(tick.left() > hit.center().x);
    assert!(tick.width() > 6.0 && tick.width() < 14.0);
    assert!((tick.center().y - hit.center().y).abs() < 2.0);
    click(&mut harness, hit.right_center() - vec2(2.0, 0.0));
    assert_eq!(harness.state().1, (hit, false));
    assert!(check(&harness).is_none());
}

#[test]
fn the_luna_switch_marks_hover_only_when_it_can_be_changed() {
    for enabled in [true, false] {
        let mut harness = draw((Rect::NOTHING, false), move |ui, (rect, on)| {
            let luna = theme::Skin {
                style: crate::settings::Style::Luna,
                ..theme::Skin::default()
            };
            *rect = theme::with_skin(luna, || switch(ui, on, enabled, "Automatic updates")).rect;
        });
        let hit = harness.state().1 .0;
        let has_hover_outline = |harness: &Harness<'_, (bool, (Rect, bool))>| {
            harness.output().shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Rect(r)
                    if r.stroke.width == 2.0 && hit.contains_rect(r.rect))
            })
        };
        assert!(!has_hover_outline(&harness));
        harness.hover_at(hit.left_center() + vec2(2.0, 0.0));
        harness.run_steps(3);
        assert_eq!(has_hover_outline(&harness), enabled);
        click(&mut harness, hit.left_center() + vec2(2.0, 0.0));
        assert_eq!(harness.state().1, (hit, enabled));
    }
}

#[test]
fn the_check_mark_grows_before_it_settles() {
    let mut harness = draw((Rect::NOTHING, false), |ui, (rect, checked)| {
        set_reduce_motion(ui.ctx(), false);
        let retro = theme::Skin {
            style: crate::settings::Style::Retro,
            ..theme::Skin::default()
        };
        *rect = theme::with_skin(retro, || switch(ui, checked, true, "Automatic updates")).rect;
    });
    let width = |harness: &Harness<'_, (bool, (Rect, bool))>| {
        harness
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Path(path) if path.points.len() == 3 => {
                    Some(Rect::from_points(&path.points).width())
                }
                _ => None,
            })
    };
    let hit = harness.state().1 .0;
    assert!(width(&harness).is_none());
    click(&mut harness, hit.right_center() - vec2(2.0, 0.0));
    let mut drawn_widths = vec![];
    for _ in 0..10 {
        if let Some(drawn) = width(&harness) {
            drawn_widths.push(drawn);
        }
        harness.step();
    }
    let settled = width(&harness).expect("the checked switch keeps its mark");
    assert_eq!(harness.state().1, (hit, true));
    let first = drawn_widths.first().expect("the check mark appears");
    assert!(
        *first > 0.0 && *first < settled * 0.8,
        "the first mark was {first} before settling at {settled}"
    );
    assert!(drawn_widths.iter().all(|&drawn| drawn < hit.height()));
}

#[test]
fn a_badge_grows_to_fit_its_text_and_stays_centered() {
    let center = Pos2::new(80.0, 45.0);
    for (text, scale) in [
        ("", 0.0),
        ("1", 0.5),
        ("1", 1.0),
        ("10240", 0.5),
        ("10240", 1.0),
    ] {
        let harness = draw((), move |ui, ()| {
            paint_badge(ui, center, text, Color32::BLUE, Color32::WHITE, scale);
        });
        let shapes = &harness.output().shapes;
        let badge = shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == Color32::BLUE => Some(rect.rect),
            _ => None,
        });
        if scale == 0.0 {
            assert!(badge.is_none());
            continue;
        }
        let badge = badge.expect("the count has a visible badge");
        let label = shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(label) if label.galley.text() == text => {
                    Some(Rect::from_min_size(label.pos, label.galley.size()))
                }
                _ => None,
            })
            .expect("the badge shows the count");
        assert_eq!(badge.center(), center);
        assert_eq!(badge.height(), if scale == 0.5 { 10.0 } else { 20.0 });
        assert!((label.center() - center).length() < 0.75);
        assert!(badge.contains_rect(label));
        if text.len() > 1 {
            let insets = if scale == 0.5 { 2.5..=3.5 } else { 5.5..=6.5 };
            assert!(insets.contains(&(label.left() - badge.left())));
            assert!(insets.contains(&(badge.right() - label.right())));
        } else {
            assert!(
                (badge.width() - badge.height()).abs() < 0.7,
                "a one-digit badge stays round at scale {scale}"
            );
        }
    }
}

#[test]
fn controls_only_activate_when_enabled() {
    for enabled in [false, true] {
        let mut harness = draw(
            ([Rect::NOTHING; 3], [false; 3], false),
            move |ui, (rects, activated, on)| {
                let button = Button::new(Look::Primary, "Apply")
                    .enabled(enabled)
                    .show(ui);
                let icon = icon_button(ui, "cancel", "Cancel", Color32::WHITE, enabled);
                let toggle = switch(ui, on, enabled, "Automatic updates");
                *rects = [button.rect, icon.rect, toggle.rect];
                for (flag, hit) in
                    activated
                        .iter_mut()
                        .zip([button.clicked(), icon.clicked(), toggle.changed()])
                {
                    *flag |= hit;
                }
            },
        );
        let [button, icon, toggle] = harness.state().1 .0;
        assert_eq!(icon.size(), vec2(32.0, 32.0));
        assert_eq!(toggle.size(), vec2(40.0, 24.0));
        for rect in [button, icon, toggle] {
            click(&mut harness, rect.center());
            let expected = if enabled {
                CursorIcon::PointingHand
            } else {
                CursorIcon::Default
            };
            assert_eq!(harness.output().platform_output.cursor_icon, expected);
        }
        assert_eq!(harness.state().1 .1, [enabled; 3]);
        assert_eq!(harness.state().1 .2, enabled);
        click(&mut harness, toggle.center());
        assert!(!harness.state().1 .2);
    }
}

#[test]
fn icon_only_buttons_supply_tooltips_even_when_unavailable() {
    for (parent_enabled, enabled, icon_only, explicit, expected) in [
        (true, true, true, None, "Refresh"),
        (true, false, true, None, "Refresh"),
        (false, true, true, None, "Refresh"),
        (
            true,
            false,
            true,
            Some("Reload this page"),
            "Reload this page",
        ),
        // A full-size button paints its label once and needs no tooltip.
        (true, true, false, None, "Refresh"),
    ] {
        let mut harness = draw(Rect::NOTHING, move |ui, rect| {
            if !parent_enabled {
                ui.disable();
            }
            let mut button = Button::new(Look::Secondary, "Refresh")
                .icon("refresh")
                .icon_only(icon_only)
                .enabled(enabled);
            if let Some(text) = explicit {
                button = button.tooltip(text);
            }
            *rect = button.show(ui).rect;
        });
        harness.hover_at(harness.state().1.center());
        harness.run_steps(45);
        let tooltips: Vec<_> = harness
            .output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        assert_eq!(
            tooltips,
            [expected],
            "parent_enabled={parent_enabled}, enabled={enabled}, icon_only={icon_only}"
        );
    }
}

#[test]
fn a_loading_button_uses_a_spinner_only_when_motion_is_allowed() {
    for loading in [false, true] {
        for reduced in [false, true] {
            let harness = draw(Rect::NOTHING, move |ui, rect| {
                set_reduce_motion(ui.ctx(), reduced);
                *rect = Button::new(Look::Secondary, "Refresh")
                    .icon("cancel")
                    .icon_only(true)
                    .loading(loading)
                    .show(ui)
                    .interact_rect;
            });
            let shows_spinner = harness.output().shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Path(path) if path.points.len() > 16),
            );
            assert_eq!(
                shows_spinner,
                loading && !reduced,
                "loading={loading}, reduced={reduced}"
            );
            assert_eq!(harness.state().1.size(), Vec2::splat(36.0));
        }
    }
}

struct SearchField {
    text: String,
    edit: Rect,
    origin: Pos2,
    bottom: f32,
    focused: bool,
    submits: usize,
    clears: usize,
}

#[test]
fn fields_reserve_space_for_the_icon_and_clear_target() {
    for large in [false, true] {
        let mut harness = draw(
            SearchField {
                text: String::new(),
                edit: Rect::NOTHING,
                origin: Pos2::ZERO,
                bottom: 0.0,
                focused: false,
                submits: 0,
                clears: 0,
            },
            move |ui, state| {
                state.origin = ui.next_widget_position();
                let mut field = Field::new(
                    &mut state.text,
                    "Find a package",
                    Id::unique("pkgdeck-widget-test-search"),
                )
                .width(240.0)
                .icon("search");
                if large {
                    field = field.large();
                }
                let result = field.show(ui);
                state.edit = result.response.interact_rect;
                state.focused = result.response.has_focus();
                state.submits += usize::from(result.submitted);
                state.clears += usize::from(result.cleared);
                state.bottom = ui.next_widget_position().y - ui.spacing().item_spacing.y;
            },
        );
        let state = &harness.state().1;
        let empty = state.edit;
        assert_eq!(
            state.bottom - state.origin.y,
            if large { 46.0 } else { 38.0 }
        );
        assert_eq!(empty.left() - state.origin.x, 40.0);
        assert_eq!(empty.right() - state.origin.x, 232.0);
        let clear = Pos2::new(
            state.origin.x + 218.0,
            (state.origin.y + state.bottom) / 2.0,
        );
        click(&mut harness, clear);
        assert_eq!(
            harness.state().1.clears,
            0,
            "empty fields have no clear target"
        );

        click(&mut harness, empty.center());
        assert!(harness.state().1.focused);
        harness.event(egui::Event::Text("ripgrep".into()));
        harness.run_steps(2);
        let state = &harness.state().1;
        assert_eq!(state.text, "ripgrep");
        assert!(state.edit.right() < clear.x - 13.0);
        assert_eq!(state.edit.right() - state.origin.x, 204.0);
        assert_eq!(state.submits, 0);
        // Losing focus without Enter must not submit.
        click(&mut harness, Pos2::new(470.0, 220.0));
        assert_eq!(harness.state().1.submits, 0);
        click(&mut harness, empty.center());
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert_eq!(harness.state().1.submits, 1);
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert_eq!(
            harness.state().1.submits,
            1,
            "Enter without focus must not submit"
        );

        click(&mut harness, clear);
        harness.step();
        let state = &harness.state().1;
        assert!(state.text.is_empty());
        assert!(state.focused, "clearing returns focus to the field");
        assert_eq!(state.clears, 1);
        assert_eq!(state.edit, empty);
    }
}

#[test]
fn stepped_slider_snaps_and_accepts_arrows_only_while_enabled_and_focused() {
    for enabled in [true, false] {
        let mut harness = draw(2usize, move |ui, index| {
            steps(
                ui,
                Id::unique("pkgdeck-widget-test-steps"),
                5,
                index,
                enabled,
                200.0,
                "Scale",
            );
            let _ = ui.button("Following control");
        });
        let track = harness.get_by_label("Scale").rect();
        harness.key_press(egui::Key::ArrowUp);
        harness.step();
        assert_eq!(harness.state().1, 2);
        for (x, index) in [
            (0.02, 0),
            (0.12, 0),
            (0.24, 1),
            (0.50, 2),
            (0.74, 3),
            (0.88, 4),
            (0.98, 4),
        ] {
            click(
                &mut harness,
                Pos2::new(track.left() + track.width() * x, track.center().y),
            );
            assert_eq!(harness.state().1, if enabled { index } else { 2 });
        }
        for (key, index) in [
            (egui::Key::ArrowLeft, 3),
            (egui::Key::ArrowDown, 2),
            (egui::Key::ArrowRight, 3),
            (egui::Key::ArrowUp, 4),
        ] {
            harness.key_press(key);
            harness.step();
            assert_eq!(
                harness.state().1,
                if enabled { index } else { 2 },
                "{key:?}"
            );
        }
        if enabled {
            harness.key_press(egui::Key::Tab);
            harness.step();
            harness.key_press(egui::Key::ArrowLeft);
            harness.step();
            assert_eq!(harness.state().1, 4, "Tab must move focus off the slider");
        }
    }
}

#[test]
fn each_slider_style_marks_the_step_chosen_with_the_pointer() {
    use crate::settings::{Family, Style};

    for style in Style::ALL {
        let mut harness = draw(2, move |ui, index| {
            theme::with_skin(
                theme::Skin {
                    style,
                    ..theme::Skin::default()
                },
                || {
                    steps(
                        ui,
                        Id::unique("styled-steps"),
                        5,
                        index,
                        true,
                        200.0,
                        "Scale",
                    );
                },
            );
        });
        let hit = harness.get_by_label("Scale").rect();
        for (pointer_x, thumb_x, index) in [
            (hit.left() + 2.0, hit.left() + 10.0, 0),
            (hit.right() - 2.0, hit.right() - 10.0, 4),
            (hit.center().x, hit.center().x, 2),
        ] {
            click(&mut harness, Pos2::new(pointer_x, hit.center().y));
            harness.run_steps(3);
            assert_eq!(harness.state().1, index, "{style:?}");
            let thumb = harness
                .output()
                .shapes
                .iter()
                .find_map(|shape| match (style.family(), &shape.shape) {
                    (
                        Family::Modern
                        | Family::Fluent
                        | Family::Liquid
                        | Family::Breeze
                        | Family::Adwaita,
                        egui::Shape::Circle(circle),
                    ) if (8.9..=10.6).contains(&circle.radius) => Some(circle.center),
                    (Family::Retro, egui::Shape::Path(path))
                        if path.closed && path.points.len() == 5 =>
                    {
                        let tip = path.points[3];
                        let bounds = Rect::from_points(&path.points);
                        assert!((tip.x - bounds.center().x).abs() < 0.51, "{style:?}");
                        assert_eq!(tip.y, bounds.bottom());
                        Some(bounds.center() + vec2(0.0, 1.0))
                    }
                    (Family::Luna | Family::Glass, egui::Shape::Rect(rect))
                        if rect.rect.size() == vec2(11.0, 20.0) =>
                    {
                        Some(rect.rect.center() + vec2(0.0, 1.0))
                    }
                    (Family::Gel, egui::Shape::Rect(rect))
                        if rect.stroke.width > 0.0
                            && (18.0..=19.0).contains(&rect.rect.height()) =>
                    {
                        Some(rect.rect.center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{style:?} must draw the selected step"));
            assert!((thumb.x - thumb_x).abs() < 0.51, "{style:?}: {thumb:?}");
            // Adwaita draws a shadow within one point of the knob.
            assert!(
                (thumb.y - hit.center().y).abs() < 0.75,
                "{style:?}: {thumb:?}"
            );
        }
    }
}

#[test]
fn motion_follows_frame_time_and_can_be_disabled() {
    let ctx = egui::Context::default();
    let id = Id::unique("pkgdeck-widget-test-slide");
    let mut positions = Vec::new();
    let mut last = 0.0;
    for (i, time) in [
        0.0, 0.04, 0.08, 0.12, 0.20, 0.30, 0.40, 0.50, 0.60, 0.70, 0.80, 0.90,
    ]
    .into_iter()
    .enumerate()
    {
        ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                let ctx = ui.ctx();
                let elapsed = clock(ctx);
                assert!((elapsed - time as f32).abs() < 1e-6);
                let progress = progress_since(ctx, elapsed, 0.30);
                assert!((last..=1.0).contains(&progress));
                if time == 0.0 {
                    assert_eq!(progress, 0.0);
                } else if time < 0.30 {
                    assert!(progress > last && progress < 1.0);
                } else {
                    assert_eq!(progress, 1.0);
                }
                last = progress;
                positions.push(glide(ctx, id, if i == 0 { 4.0 } else { 20.0 }, 0.30));
            },
        )
        .textures_delta
        .clear();
    }
    assert_eq!(positions[0], 4.0);
    assert!((4.0..14.0).contains(&positions[1]) && positions[1] > 4.0);
    assert!(positions.windows(2).all(|p| p[0] <= p[1] && p[1] <= 20.0));
    assert_eq!(positions.last(), Some(&20.0));
    set_reduce_motion(&ctx, true);
    ctx.run_ui(
        egui::RawInput {
            time: Some(0.92),
            ..Default::default()
        },
        |ui| {
            assert_eq!(progress_since(ui.ctx(), 0.0, 0.30), 1.0);
            assert_eq!(glide(ui.ctx(), id, 7.0, 0.30), 7.0);
        },
    )
    .textures_delta
    .clear();
}

#[test]
fn a_glide_moves_as_far_as_the_time_since_its_last_frame() {
    let ctx = egui::Context::default();
    let id = Id::unique("pkgdeck-widget-test-glide-time");
    let at = |time: f64, target: f32| {
        let mut shown = 0.0;
        ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| shown = glide(ui.ctx(), id, target, 0.30),
        )
        .textures_delta
        .clear();
        shown
    };
    // Ten seconds in, the next frame comes 40 ms later.
    assert_eq!(at(10.0, 4.0), 4.0);
    let (offset, _) = spring_step(-16.0, 0.0, 6.0 / 0.30, 0.04);
    assert!((at(10.04, 20.0) - (20.0 + offset)).abs() < 1e-3);
}

#[test]
fn a_glide_stops_only_once_it_is_both_close_and_slow() {
    let ctx = egui::Context::default();
    let id = Id::unique("pkgdeck-widget-test-glide-stop");
    let at = |time: f64, target: f32| {
        let mut shown = 0.0;
        ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| shown = glide(ui.ctx(), id, target, 0.30),
        )
        .textures_delta
        .clear();
        shown
    };
    let speed = || {
        ctx.data(|data| data.get_temp::<Spring>(id.with("glide")))
            .expect("the glide keeps its spring")
            .speed
    };
    let moving = |speed: f32, time: f64| {
        ctx.data_mut(|data| {
            data.insert_temp(
                id.with("glide"),
                Spring {
                    at: 20.0,
                    speed,
                    time,
                },
            )
        });
    };
    // A new target in the same frame is far away while nothing moves yet:
    // the glide starts toward it from where it was.
    assert_eq!(at(10.0, 4.0), 4.0);
    assert_eq!(at(10.0, 20.0), 4.0);
    // At its target, it stops once slower than ten times its closeness
    // (0.004 for 20), and not while faster.
    moving(5.0, 20.0);
    assert_eq!(at(20.0, 20.0), 20.0);
    assert_eq!(speed(), 5.0);
    moving(0.01, 30.0);
    assert_eq!(at(30.0, 20.0), 20.0);
    assert_eq!(speed(), 0.0);
}

#[test]
fn uneven_animation_frames_preserve_a_springs_path() {
    let (offset, speed) = spring_step(-16.0, 0.0, 20.0, 0.10);
    let (split_offset, split_speed) = spring_step(-16.0, 0.0, 20.0, 0.03);
    let (split_offset, split_speed) = spring_step(split_offset, split_speed, 20.0, 0.07);
    assert!((-16.0..0.0).contains(&offset));
    assert!(speed > 0.0);
    assert!((offset - split_offset).abs() < 1e-5);
    assert!((speed - split_speed).abs() < 1e-4);
}

fn next_repaint(paint: impl FnMut(&mut Ui)) -> std::time::Duration {
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
    }
    let mut output = ctx.run_ui(egui::RawInput::default(), paint);
    output.textures_delta.clear();
    output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

#[test]
fn animations_stop_requesting_frames_when_finished_or_hidden() {
    use std::time::Duration;
    for (elapsed, repaint) in [
        (0.0, Duration::ZERO),
        (0.2, Duration::MAX),
        (0.4, Duration::MAX),
    ] {
        assert_eq!(
            next_repaint(|ui| {
                let _ = progress_since(ui.ctx(), elapsed, 0.2);
            }),
            repaint
        );
    }
    for (visible, reduce_motion) in [(true, false), (false, false), (true, true)] {
        let repaint = next_repaint(|ui| {
            set_reduce_motion(ui.ctx(), reduce_motion);
            let pos = if visible {
                ui.clip_rect().center()
            } else {
                ui.clip_rect().right_bottom() + vec2(50.0, 50.0)
            };
            paint_spinner(
                ui,
                Rect::from_center_size(pos, vec2(18.0, 18.0)),
                Color32::WHITE,
            );
        });
        if visible && !reduce_motion {
            assert!(repaint > Duration::ZERO && repaint <= Duration::from_millis(16));
        } else {
            assert_eq!(repaint, Duration::MAX);
        }
    }
}

#[test]
fn a_card_keeps_content_clear_of_its_edges() {
    let harness = draw((Rect::NOTHING, Rect::NOTHING), |ui, (outer, inner)| {
        let palette = Palette::current(ui.ctx());
        let shown = show_card(ui, card(&palette), |ui| ui.label("Fixture").rect);
        *outer = shown.response.rect;
        *inner = shown.inner;
    });
    let (outer, inner) = harness.state().1;
    assert!(inner.left() - outer.left() >= 16.0);
    assert!(outer.right() - inner.right() >= 16.0);
    assert!(inner.top() - outer.top() >= 16.0);
    assert!(outer.bottom() - inner.bottom() >= 16.0);
}

#[test]
fn a_progress_bar_fills_from_the_left_or_sweeps_within_its_track() {
    let bounds = Rect::from_min_size(Pos2::new(20.0, 20.0), vec2(100.0, 6.0));
    let color = Color32::LIGHT_BLUE;
    let draw_fill = |fraction, reduced, time| {
        let ctx = egui::Context::default();
        set_reduce_motion(&ctx, reduced);
        let mut frame = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                paint_bar(
                    ui,
                    bounds,
                    fraction,
                    color,
                    Id::unique("pkgdeck-widget-test-bar"),
                )
            },
        );
        frame.textures_delta.clear();
        let fills: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
                _ => None,
            })
            .collect();
        let [fill] = fills.as_slice() else {
            panic!("expected one progress indicator: {fills:?}")
        };
        assert!(
            bounds.contains_rect(*fill),
            "{fill:?} must fit inside {bounds:?}"
        );
        *fill
    };

    for (progress, width) in [(0.25, 25.0), (0.75, 75.0), (1.25, 100.0)] {
        let fill = draw_fill(Some(progress), true, 0.0);
        assert_eq!(fill.left(), bounds.left());
        assert_eq!(fill.width(), width);
    }
    let still = draw_fill(None, true, 0.0);
    assert_eq!(still.width(), 30.0);
    assert_eq!(still.center(), bounds.center());
    assert_eq!(draw_fill(Some(0.0), true, 1.0), still);
    let start = draw_fill(None, false, 0.0);
    let later = draw_fill(None, false, 0.55);
    assert!(later.left() > start.left());
    assert_eq!(later.right(), bounds.right());
    // A sweep takes 1.25 seconds and starts 35% in, so 0.1875 seconds later
    // it is half way through its ease, in the middle of the track.
    let middle = draw_fill(None, false, 0.1875);
    assert!(
        (middle.center().x - bounds.center().x).abs() < 0.01
            && (middle.width() - 30.0).abs() < 0.01,
        "{middle:?}"
    );
    assert!(
        later.width() < still.width(),
        "the track clips the sweeping segment"
    );
}

#[test]
fn color_transitions_keep_both_endpoints_and_blend_premultiplied_channels() {
    let start = Color32::from_rgba_premultiplied(10, 40, 20, 100);
    let end = Color32::from_rgba_premultiplied(80, 24, 50, 200);
    assert_eq!(mix(start, end, 0.0), start);
    assert_eq!(mix(start, end, 1.0), end);
    assert_eq!(mix(start, end, 0.5).to_array(), [45, 32, 35, 150]);
    assert_eq!(alpha(end, 0.0), Color32::TRANSPARENT);
    assert_eq!(alpha(end, 0.5).to_array(), [40, 12, 25, 100]);
    assert_eq!(alpha(end, 1.0), end);
}

#[test]
fn a_thing_appears_from_nothing_each_time_it_starts_to_show() {
    let ctx = egui::Context::default();
    let id = Id::unique("pkgdeck-widget-test-appear");
    let frame = |time: f64, shown: bool| {
        let mut value = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                time: Some(time),
                ..Default::default()
            },
            |ui| {
                if shown {
                    let first = appear(ui.ctx(), id, 0.4, easing::linear);
                    // Asked twice in a frame, it gives the same answer.
                    assert_eq!(appear(ui.ctx(), id, 0.4, easing::linear), first);
                    value = Some(first);
                }
            },
        );
        output.textures_delta.clear();
        value.map(|value| (value, ctx.has_requested_repaint()))
    };
    // It asks for frames until it is all there.
    assert_eq!(frame(10.0, true), Some((0.0, true)));
    assert_eq!(frame(10.1, true), Some((0.25, true)));
    assert_eq!(frame(10.3, true), Some((0.75, true)));
    assert_eq!(frame(10.4, true).map(|(value, _)| value), Some(1.0));
    assert_eq!(frame(12.0, true), Some((1.0, false)));
    // After a frame without it, it starts again.
    assert_eq!(frame(12.1, false), None);
    assert_eq!(frame(12.2, true), Some((0.0, true)));
    assert_eq!(frame(12.4, true), Some((0.5, true)));
    // Without motion, it is all there at once.
    set_reduce_motion(&ctx, true);
    assert_eq!(frame(12.5, false), None);
    assert_eq!(frame(12.6, true).map(|(value, _)| value), Some(1.0));
}

#[test]
fn the_dim_deepens_with_the_sheet() {
    assert_eq!(dim(70, 0.0), Color32::from_black_alpha(0));
    assert_eq!(dim(70, 0.5), Color32::from_black_alpha(35));
    assert_eq!(dim(130, 0.25), Color32::from_black_alpha(32));
    assert_eq!(dim(130, 1.0), Color32::from_black_alpha(130));
}

#[test]
fn an_icon_names_its_image() {
    assert_eq!(image_uri(None), None);
    assert_eq!(image_uri(Some("")), None);
    assert_eq!(
        image_uri(Some("/usr/share/icons/demo.png")).as_deref(),
        Some("file:///usr/share/icons/demo.png")
    );
    for url in ["https://example.com/demo.png", "file:///tmp/demo.png"] {
        assert_eq!(image_uri(Some(url)).as_deref(), Some(url));
    }
}

#[test]
fn a_changes_output_shows_and_hides_with_its_button_and_copies() {
    let copied = |harness: &Harness<'_, (bool, (bool, String))>| {
        harness.output().platform_output.commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == "one\ntwo"),
        )
    };
    let mut harness = draw((false, "one\ntwo".to_owned()), |ui, (shown, output)| {
        output_toggle(ui, shown, output, ["Show output", "Hide output"]);
        output_box(ui, *shown, output, "output");
    });
    assert!(harness.query_by_label("Copy").is_none());
    harness.get_by_label("Show output").click();
    harness.run_steps(2);
    assert!(harness.state().1 .0);
    assert!(harness.query_by_label_contains("two").is_some());
    harness.get_by_label("Copy").click();
    harness.step();
    assert!(copied(&harness));
    harness.get_by_label("Hide output").click();
    harness.run_steps(2);
    assert!(!harness.state().1 .0);
    assert!(harness.query_by_label("Copy").is_none());
    // Nothing printed: no button and no box, even when asked to show.
    harness.state_mut().1 = (true, String::new());
    harness.run_steps(2);
    for label in ["Show output", "Hide output", "Copy"] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
}
