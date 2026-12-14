use super::*;
use crate::{
    model::Page,
    settings::{Appearance, Style, TextSize},
    ui::scene::{app_with, Fixture},
};
use gpui::{AppContext, Entity, Modifiers, TestAppContext};
use serde_json::json;

#[test]
fn dragging_straight_along_the_scrollbar_reaches_both_ends() {
    drag_list(0.);
}

#[test]
fn dragging_off_the_scrollbar_keeps_scrolling_and_does_not_open_a_package() {
    drag_list(36.);
}

fn packages(style: Style, text: TextSize, appearance: Appearance) -> crate::App {
    let rows = (0..100)
        .map(|index| {
            json!({
                "kind": "package", "source": "apt", "name": format!("tool-{index:03}"),
                "installed": "1", "update": "current", "architecture": "all",
                "scope": "system", "scope_label": "System"
            })
        })
        .collect::<Vec<_>>();
    let mut app = app_with(Page::Installed, style, appearance, rows.into());
    app.settings.text_size = text;
    app
}

#[test]
fn the_entire_row_and_remove_target_stop_before_the_scrollbar() {
    for style in Style::ALL {
        for (text, size) in [
            (TextSize::Larger, [900., 570.]),
            (TextSize::Larger, [360., 400.]),
            (TextSize::Normal, [1180., 780.]),
            (TextSize::Small, [700., 500.]),
        ] {
            let mut f = Fixture::new(packages(style, text, Appearance::Dark), size);
            let list = f
                .root
                .read_with(&f.cx, |view, _| view.list.clone())
                .expect("list");
            let viewport = list.viewport_bounds();
            assert!(list.max_offset_for_scrollbar().y > px(0.));
            let row = f.row("tool-000");
            let remove = f.control("Remove tool-000 from APT, System");
            let width = if style.family().flat() { 9. } else { 16. };
            let rail = viewport.right() - px(width * text.zoom());
            assert!(
                remove.right() <= rail,
                "{style:?} {size:?}: remove ends at {}, rail starts at {rail}",
                remove.right()
            );
            assert!(
                row.right() <= rail,
                "{style:?} {size:?}: row ends at {}, rail starts at {rail}",
                row.right()
            );
            assert!(
                remove.right() < row.right(),
                "{style:?} {size:?} {remove:?} {row:?}"
            );
        }
    }
}

#[test]
fn switching_scrollbar_width_preserves_unseen_rows_at_the_same_viewport_width() {
    for text in [TextSize::Normal, TextSize::Larger] {
        let app = packages(Style::Aqua, text, Appearance::Light);
        let scale = text.zoom();
        let mut f = Fixture::new(app, [1100., 640.]);
        let list = f
            .root
            .read_with(&f.cx, |view, _| view.list.clone())
            .expect("list");
        let width = list.viewport_bounds().size.width;
        for (style, inset) in [(Style::Fluent, 9.), (Style::Aqua, 16.)] {
            f.change_app(|app| {
                app.settings.style = style;
            });
            let area = list.viewport_bounds();
            assert_eq!(area.size.width, width);
            assert_eq!(
                list.bounds_for_item(0).expect("first").size.width,
                width - px(inset * scale)
            );
            assert_eq!(
                list.max_offset_for_scrollbar().y,
                px(6000. * scale) - area.size.height
            );
            list.scroll_to_end();
            f.draw();
            assert_eq!(
                list.bounds_for_item(99).expect("last").bottom(),
                area.bottom()
            );
            list.scroll_to(gpui::ListOffset::default());
            f.draw();
        }
    }
}

#[test]
fn a_resize_and_style_change_together_keep_every_row_in_the_scroll_range() {
    let mut f = Fixture::new(
        packages(Style::Fluent, TextSize::Normal, Appearance::Dark),
        [1100., 640.],
    );
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.list.clone())
        .expect("list");
    let width = list.viewport_bounds().size.width;
    // If only the outer edge is tracked, or the gutter is added instead of
    // removed, the new inner width can go unnoticed in a combined resize.
    for (style, outer, inset) in [(Style::Aqua, -7., 16.), (Style::Fluent, 0., 9.)] {
        f.root
            .update(&mut f.cx, |view, _, cx| {
                view.app.settings.style = style;
                cx.notify();
            })
            .expect("open window");
        f.cx.simulate_resize(gpui::size(px(1100. + outer), px(640.)));
        f.draw();
        let viewport = list.viewport_bounds();
        assert_eq!(viewport.size.width, width + px(outer));
        assert_eq!(
            list.bounds_for_item(0).expect("first row").size.width,
            width + px(outer - inset)
        );
        assert_eq!(
            list.max_offset_for_scrollbar().y + viewport.size.height,
            px(6000.)
        );
    }
}

#[test]
fn classic_track_is_opaque_and_scroll_arrows_use_control_ink() {
    for style in [Style::Retro, Style::Luna, Style::Glass, Style::Aqua] {
        for appearance in [Appearance::Dark, Appearance::Light] {
            let mut f = Fixture::new(packages(style, TextSize::Normal, appearance), [1100., 640.]);
            let (area, ink) = f
                .root
                .read_with(&f.cx, |view, _| {
                    (view.list.viewport_bounds(), view.skin.palette.ink)
                })
                .expect("list");
            let rail = shade::rect(
                f32::from(area.right()) - 16.,
                f32::from(area.top()),
                16.,
                f32::from(area.size.height),
            );
            f.cx.update(|window, _| {
                let bounds = rail.scale(window.scale_factor());
                let track = window
                    .painted_quads()
                    .into_iter()
                    .find(|quad| quad.bounds == bounds)
                    .expect("track");
                assert_eq!(
                    track.background.as_solid().expect("solid track").a,
                    1.,
                    "{style:?}"
                );
                let mut paths = Vec::new();
                for path in &window.rendered_scene().paths {
                    path.append_to(&mut paths, &mut Vec::new(), &mut Vec::new());
                }
                let arrows = paths
                    .into_iter()
                    .filter(|path| bounds.contains(&path.bounds.center()))
                    .map(|path| path.color.as_solid())
                    .collect::<Vec<_>>();
                assert_eq!(arrows, [Some(ink), Some(ink)], "{style:?}");
            });
        }
    }
}

#[test]
fn wheel_over_the_thumb_scrolls_the_list_without_selecting_a_package() {
    let mut f = Fixture::new(
        packages(Style::Retro, TextSize::Larger, Appearance::Dark),
        [900., 570.],
    );
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.list.clone())
        .expect("list");
    let area = list.viewport_bounds();
    let position = point(area.right() - px(8.), area.top() + px(30.));
    f.cx.simulate_mouse_move(position, None, Modifiers::default());
    f.cx.simulate_event(gpui::ScrollEvent {
        position,
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-75.))),
        ..Default::default()
    });
    f.draw();
    assert_eq!(list.scroll_px_offset_for_scrollbar().y, px(-75.));
    assert!(f.read_app(|app| app.selected.is_none()));
}

fn drag_list(horizontal_drift: f32) {
    let app = packages(Style::Modern, TextSize::Larger, Appearance::Dark);
    let mut f = Fixture::new(app, [1280., 720.]);
    let (list, height) = f
        .root
        .read_with(&f.cx, |view, _| (view.list.clone(), view.list_height))
        .expect("package list");
    let area = list.viewport_bounds();
    let max = list.max_offset_for_scrollbar().y;
    assert_eq!(max, px(100. * height) - area.size.height);
    assert!(list.bounds_for_item(99).is_none());

    let x = area.right() - px(4.);
    let top = point(x, area.top() + px(10.));
    let bottom = point(x, area.bottom() - px(10.));
    for (from, to, expected, row) in [(top, bottom, -max, 99), (bottom, top, px(0.), 0)] {
        f.cx.simulate_mouse_move(from, None, Modifiers::default());
        f.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        assert!(list.is_scrollbar_dragging());
        f.root
            .read_with(&f.cx, |view, _| assert!(view.app.dragging))
            .expect("begin drag");
        let to = point(to.x - px(horizontal_drift), to.y);
        f.cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        f.draw();
        assert_eq!(list.scroll_px_offset_for_scrollbar().y, expected);
        assert!(list.bounds_for_item(row).is_some());
        f.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        assert!(!list.is_scrollbar_dragging());
        f.root
            .read_with(&f.cx, |view, _| {
                assert!(!view.app.dragging);
                assert!(view.drag.is_none());
                assert!(view.app.selected.is_none());
                assert!(!view.app.page_open);
            })
            .expect("release scroll thumb");
    }
}

// request_animation_frame needs a rendered view. Deliver one repeat per
// deadline, even if the test platform draws extra frames.
struct Held {
    thumb: Thumb,
    deadline: Option<Instant>,
}

impl Render for Held {
    fn render(&mut self, window: &mut NativeWindow, _: &mut Context<Self>) -> impl IntoElement {
        if let Some(deadline) = self.deadline.take() {
            self.thumb.next = deadline;
            self.thumb.repeat(window);
        }
        div()
    }
}

#[gpui::test]
fn holding_an_arrow_waits_then_catches_up_from_the_current_offset(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let g = Geometry::new(200., 4000., 2000., Family::Retro, 1.).expect("overflow");
    for (y, direction) in [(0., -1.), (199., 1.)] {
        let area = ScrollHandle::new();
        let delay = Duration::from_millis(400);
        let before = Instant::now();
        let thumb = Thumb::begin(Track::Area(area.clone()), g, px(y));
        assert!((before + delay..=Instant::now() + delay).contains(&thumb.next));
        let future = Instant::now() + Duration::from_secs(60);
        let (held, cx) = cx.add_window_view(|_, _| Held {
            thumb,
            deadline: Some(future),
        });
        assert_eq!(area.offset().y, px(-(2000. + direction * 40.)));
        assert_eq!(held.read_with(cx, |held, _| held.thumb.next), future);

        area.set_offset(point(px(-7.), px(-1500.)));
        let start = Instant::now();
        let deadline = start - Duration::from_millis(125);
        held.update(cx, |held, cx| {
            held.deadline = Some(deadline);
            cx.notify();
        });
        cx.run_until_parked();
        let frame = Duration::from_secs_f32(1. / 60.);
        let next = held.read_with(cx, |held, _| held.thumb.next);
        assert!((start + frame..=Instant::now() + frame).contains(&next));
        // The new deadline is one frame beyond the render time. Its
        // distance from the old one includes the missed frames exactly.
        let distance = (next - deadline).as_secs_f32() * 640.;
        let expected = (1500. + direction * distance).clamp(0., 4000.);
        assert!((f32::from(area.offset().y) + expected).abs() < 0.001);
        assert_eq!(area.offset().x, px(-7.));
    }
}

struct Pane {
    view: Entity<Window>,
    height: f32,
}

impl Render for Pane {
    fn render(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> impl IntoElement {
        self.view.update(cx, |view, cx| {
            let body = div()
                .id("content")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&view.modal_scroll)
                .child(div().h(px(2. * self.height)));
            let pane = view.scrolling(Track::Area(view.modal_scroll.clone()), body, window, cx);
            column().w(px(200.)).h(px(self.height)).child(pane)
        })
    }
}

#[gpui::test]
fn arrow_placement_and_the_26_pixel_grip_boundary_follow_the_theme(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    // The content is twice the viewport height. Taking off the two 16px
    // arrows leaves a 26px thumb at 84px and a 28px thumb at 88px.
    for (style, height, expected) in [
        // With less than 64px there is no room for arrow buttons or a grip.
        (Style::Retro, 60., vec![]),
        (Style::Retro, 84., vec![]),
        (Style::Retro, 88., vec![27., 30., 33.]),
        (Style::Aqua, 84., vec![]),
        (Style::Glass, 84., vec![]),
        (Style::Luna, 84., vec![]),
        (Style::Modern, 88., vec![]),
    ] {
        let app = app_with(Page::Installed, style, Appearance::Light, json!([]));
        let view = cx.new(|cx| Window::new(app, cx));
        let palette = view.read_with(cx, |view, _| view.skin.palette);
        let (_, cx) = cx.add_window_view(|_, _| Pane { view, height });
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.refresh();
        });
        cx.run_until_parked();
        cx.update(|window, _| {
            let scale = window.scale_factor();
            let quads = window.painted_quads();
            let rail = shade::rect(184., 0., 16., height).scale(scale);
            let has_rail = quads.iter().any(|q| q.bounds == rail);
            assert_eq!(has_rail, style != Style::Modern);
            let thumb = if style == Style::Modern {
                shade::rect(193., 0., 5., height / 2.)
            } else if height < 64. {
                // Hide arrows when they cannot fit, but keep the gutter.
                shade::rect(184., 0., 16., height / 2.)
            } else {
                // Aqua pairs the arrows at the bottom. The other themes
                // put one button at each end of the track.
                let (up, start) = if style == Style::Aqua {
                    (height - 32., 0.)
                } else {
                    (0., 16.)
                };
                for y in [up, height - 16.] {
                    let arrow = shade::rect(184., y, 16., 16.).scale(scale);
                    assert!(
                        quads.iter().any(|q| q.bounds == arrow),
                        "{style:?} arrow at {y}"
                    );
                }
                shade::rect(184., start, 16., (height - 32.) / 2.)
            };
            assert!(quads.iter().any(|q| q.bounds == thumb.scale(scale)));
            let mut marks = quads
                .iter()
                .filter(|q| q.background.as_solid() == Some(palette.muted))
                .map(|q| q.bounds)
                .collect::<Vec<_>>();
            marks.sort_by_key(|bounds| bounds.top());
            let expected = expected
                .into_iter()
                .map(|y| shade::rect(188., y, 8., 1.).scale(scale))
                .collect::<Vec<_>>();
            assert_eq!(marks, expected, "{style:?} at {height}");
        });
    }
}

#[test]
fn a_selected_source_icon_has_its_own_surface_and_separators_stop_inside_each_row() {
    for style in Style::ALL {
        for mode in [Appearance::Light, Appearance::Dark] {
            let mut app = packages(style, TextSize::Normal, mode);
            app.selected = Some(app.rows[1].identity());
            let mut f = Fixture::new(app, [1180., 720.]);
            let first = f.row("tool-000");
            let next = f.row("tool-001");
            f.cx.update(|window, _| {
                let scale = window.scale_factor();
                let quads = window.painted_quads();
                let divider = quads
                    .iter()
                    .find(|q| {
                        q.bounds.bottom() == first.scale(scale).bottom()
                            && q.bounds.bottom() == next.scale(scale).top()
                            && q.bounds.size.width > first.scale(scale).size.width * 0.9
                            && q.bounds.size.height.0 == scale
                    })
                    .unwrap_or_else(|| panic!("no inset separator in {style:?}"));
                assert_eq!(
                    divider.bounds.left().0,
                    f32::from(first.left() + px(12.)) * scale
                );
                assert_eq!(
                    divider.bounds.right().0,
                    f32::from(first.right() - px(12.)) * scale
                );
                let tile = quads
                    .iter()
                    .find(|q| {
                        q.bounds.size.width.0 == 36. * scale
                            && q.bounds.size.height.0 == 36. * scale
                            && next.scale(scale).contains(&q.bounds.center())
                    })
                    .expect("source tile");
                assert_eq!(
                    tile.background.as_solid().expect("tile surface").a,
                    1.,
                    "{style:?}"
                );
            });
        }
    }
}

#[test]
fn the_last_package_does_not_have_a_separator_against_the_frame() {
    for count in [1, 2, 3] {
        let mut app = packages(Style::Modern, TextSize::Normal, Appearance::Light);
        app.rows.truncate(count);
        app.invalidate();
        let mut f = Fixture::new(app, [1180., 720.]);
        let last = f.row(&format!("tool-{:03}", count - 1));
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let bounds = last.scale(scale);
            assert!(
                !window.painted_quads().iter().any(|q| {
                    q.bounds.bottom() == bounds.bottom()
                        && q.bounds.left().0 == bounds.left().0 + 12. * scale
                        && q.bounds.right().0 == bounds.right().0 - 12. * scale
                        && q.bounds.size.height.0 == scale
                }),
                "bottom divider after row {count}"
            );
        });
    }
}
