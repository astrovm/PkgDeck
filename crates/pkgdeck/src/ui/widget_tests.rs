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
