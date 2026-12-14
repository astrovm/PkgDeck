//! GPUI handles wheel events and virtual list layout. This overlay uses
//! the same scroll state, so the thumb follows keyboard and wheel scrolling.
use super::{shade, skin, widgets::*, window::Window, Drag};
use crate::settings::Family;
use gpui::{
    div, fill, point, prelude::*, px, Div, ListState, MouseButton, MouseDownEvent, Pixels, Role,
    ScrollHandle, Window as NativeWindow,
};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(super) enum Track {
    List(ListState),
    Area(ScrollHandle),
}

impl Track {
    fn geometry(&self) -> (Pixels, Pixels, Pixels, Pixels) {
        let (bounds, max, offset) = match self {
            Self::List(list) => (
                list.viewport_bounds(),
                list.max_offset_for_scrollbar(),
                list.scroll_px_offset_for_scrollbar(),
            ),
            Self::Area(area) => (area.bounds(), area.max_offset(), area.offset()),
        };
        (bounds.origin.y, bounds.size.height, max.y, -offset.y)
    }
    fn set(&self, at: f32) {
        let pos = point(px(0.), px(-at));
        match self {
            Self::List(list) => list.set_offset_from_scrollbar(pos),
            Self::Area(area) => area.set_offset(point(area.offset().x, pos.y)),
        }
    }
}

/// All distances are logical pixels, including when the text size is changed.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    top: f32,
    end: f32,
    start: f32,
    length: f32,
    travel: f32,
    max: f32,
    offset: f32,
    arrow: f32,
}

impl Geometry {
    fn new(height: f32, max: f32, offset: f32, family: Family, scale: f32) -> Option<Self> {
        if height <= 0. || max <= 0. {
            return None;
        }
        let arrows = matches!(
            family,
            Family::Retro | Family::Luna | Family::Glass | Family::Gel
        );
        let arrow = if arrows && height >= 64. * scale {
            16. * scale
        } else {
            0.
        };
        let top = if family == Family::Gel { 0. } else { arrow };
        let available = height - 2. * arrow;
        let length = (available * height / (height + max))
            .max(24. * scale)
            .min(available);
        let travel = available - length;
        let start = top + travel * (offset / max).clamp(0., 1.);
        Some(Self {
            top,
            end: top + available,
            start,
            length,
            travel,
            max,
            offset,
            arrow,
        })
    }
    fn step(self, y: f32) -> Option<f32> {
        if y < self.top {
            Some(-40.)
        } else if y >= self.end {
            Some(if self.top == 0. && y < self.end + self.arrow {
                -40.
            } else {
                40.
            })
        } else if y < self.start {
            Some(-(self.end - self.top))
        } else if y >= self.start + self.length {
            Some(self.end - self.top)
        } else {
            None
        }
    }
}

#[derive(Clone)]
pub(super) struct Thumb {
    track: Track,
    geometry: Geometry,
    at: f32,
    step: Option<f32>,
    next: Instant,
}

impl Thumb {
    fn begin(track: Track, g: Geometry, y: Pixels) -> Self {
        if let Track::List(list) = &track {
            list.scrollbar_drag_started();
        }
        let at = f32::from(y);
        let step = g.step(at - f32::from(track.geometry().0));
        if let Some(step) = step {
            track.set((g.offset + step).clamp(0., g.max));
        }
        Self {
            track,
            geometry: g,
            at,
            step,
            next: Instant::now() + Duration::from_millis(400),
        }
    }
    pub(super) fn update(&self, y: Pixels) {
        let g = self.geometry;
        if self.step.is_none() && g.travel > 0. {
            self.track
                .set((g.offset + (f32::from(y) - self.at) * g.max / g.travel).clamp(0., g.max));
        }
    }
    pub(super) fn repeat(&mut self, window: &NativeWindow) {
        let Some(step) = self.step else { return };
        let now = Instant::now();
        if now >= self.next {
            let amount =
                step.signum() * 640. * (now.duration_since(self.next).as_secs_f32() + 1. / 60.);
            self.track
                .set((f32::from(self.track.geometry().3) + amount).clamp(0., self.geometry.max));
            self.next = now + Duration::from_secs_f32(1. / 60.);
        }
        window.request_animation_frame();
    }
    pub(super) fn end(&self) {
        if let Track::List(list) = &self.track {
            list.scrollbar_drag_ended();
        }
    }
}

impl Window {
    /// Keep the scroll track inside the wheel hitbox, but outside every
    /// item's paint and click bounds, even before the first measurement.
    pub(super) fn scrollbar_width(&self) -> f32 {
        if self.skin.scheme.style.family().flat() {
            9.
        } else {
            16.
        }
    }

    pub(super) fn scrolling_list(
        &self,
        state: ListState,
        content: impl IntoElement,
        estimated_height: f32,
        window: &NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let gutter = unit(self.scrollbar_width()).to_pixels(window.rem_size());
        let hint = px(estimated_height * self.scale);
        self.scrolling(Track::List(state.clone()), content, window, cx)
            .on_children_prepainted(move |_, window, _| {
                // GPUI clears all height estimates when the inner width changes,
                // including an inset change at the same window size. Restore
                // offscreen estimates so End and the thumb can reach every row.
                let layout = (state.viewport_bounds().size.width, gutter);
                window.with_global_id("item-width".into(), |id, window| {
                    window.with_element_state(id, |last, window| {
                        if last != Some(layout) {
                            state.clone().with_uniform_item_height(hint);
                            window.request_animation_frame();
                        }
                        ((), layout)
                    })
                });
            })
    }

    pub(super) fn scrolling(
        &self,
        track: Track,
        content: impl IntoElement,
        window: &NativeWindow,
        cx: &mut Context<Self>,
    ) -> Div {
        let (_, height, max, offset) = track.geometry();
        let family = self.skin.scheme.style.family();
        let mut pane = div()
            .relative()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .overflow_hidden()
            .child(content);
        if height <= px(0.) {
            window.request_animation_frame();
            return pane;
        }
        let Some(g) = Geometry::new(height.into(), max.into(), offset.into(), family, self.scale)
        else {
            return pane;
        };
        let p = self.skin.palette;
        let thumb = match family {
            Family::Retro => self.skin.button(false),
            Family::Glass | Family::Luna => self.skin.button(false).rounded(px(3.)),
            Family::Gel => div()
                .rounded_full()
                .bg(shade::across(skin::lighter(p.accent, 0.42), p.deep))
                .border_1()
                .border_color(p.deep),
            _ => div().rounded_full().bg(p.muted.opacity(0.78)).mx(unit(2.)),
        };
        let mut bar = div()
            .absolute()
            .right_0()
            .top_0()
            .w(unit(self.scrollbar_width()))
            .h_full()
            .block_mouse_except_scroll()
            // The bar owns pointer drags. Pass wheel events to the list.
            .on_mouse_move(cx.listener(Self::mouse_move))
            .id("scrollbar")
            .role(Role::ScrollBar)
            .aria_label("Scroll")
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(f64::from(g.max))
            .aria_numeric_value(f64::from(g.offset))
            .when(!family.flat(), |d| d.bg(skin::lerp(p.surface, p.ink, 0.08)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    view.drag = Some(Drag::Scroll(Thumb::begin(
                        track.clone(),
                        g,
                        event.position.y,
                    )));
                    view.app.dragging = true;
                    cx.notify();
                }),
            );
        if g.arrow > 0. {
            for (name, top) in [
                ("up", if family == Family::Gel { g.end } else { 0. }),
                ("down", f32::from(height) - g.arrow),
            ] {
                bar = bar.child(
                    self.skin
                        .button(false)
                        .absolute()
                        .left_0()
                        .top(px(top))
                        .size(px(g.arrow))
                        .flex()
                        .justify_center()
                        .items_center()
                        .child(self.symbol(name, 12., p.ink)),
                );
            }
        }
        pane = pane.child(
            bar.child(
                thumb
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(g.start))
                    .h(px(g.length))
                    .hover(|d| d.bg(p.accent))
                    .when(g.arrow > 0. && g.length > 26., |d| {
                        d.child(shade::art(move |area, window| {
                            for dy in [-3., 0., 3.] {
                                let mark = shade::rect(
                                    f32::from(area.origin.x) + 4.,
                                    f32::from(area.center().y) + dy,
                                    f32::from(area.size.width) - 8.,
                                    1.,
                                );
                                window.paint_quad(fill(mark, p.muted));
                            }
                        }))
                    }),
            ),
        );
        pane
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_range_and_thumb_cover_the_same_endpoints() {
        for family in [Family::Modern, Family::Retro, Family::Gel] {
            for height in [9., 32., 100., 1000.] {
                let begin = Geometry::new(height, 2000., 0., family, 1.).expect("overflow");
                let end = Geometry::new(height, 2000., 2000., family, 1.).expect("overflow");
                assert_eq!(begin.start, begin.top);
                assert!((end.start + end.length - end.end).abs() < 0.001);
                assert_eq!(begin.step(begin.start + begin.length / 2.), None);
                assert!(begin.length > 0.);
                assert!(begin.travel >= 0.);
            }
        }
        assert!(Geometry::new(400., 0., 0., Family::Retro, 1.).is_none());
    }
    #[test]
    fn aqua_keeps_both_arrows_at_the_bottom() {
        let aqua = Geometry::new(280., 100., 40., Family::Gel, 1.).expect("overflow");
        assert_eq!(aqua.step(250.), Some(-40.));
        assert_eq!(aqua.step(270.), Some(40.));
        assert_eq!(aqua.step(1.), Some(-248.));
        let xp = Geometry::new(280., 100., 40., Family::Luna, 1.).expect("overflow");
        assert_eq!(xp.step(1.), Some(-40.));
        assert_eq!(xp.step(270.), Some(40.));
    }

    #[test]
    fn arrow_hits_include_the_first_pixel_and_exclude_the_next_button() {
        let gel = Geometry::new(200., 200., 100., Family::Gel, 1.).expect("Aqua");
        assert_eq!(gel.step(167.5), Some(168.));
        assert_eq!(gel.step(168.), Some(-40.));
        assert_eq!(gel.step(183.5), Some(-40.));
        assert_eq!(gel.step(184.), Some(40.));

        let classic = Geometry::new(200., 200., 100., Family::Retro, 1.).expect("classic");
        assert_eq!(classic.step(15.5), Some(-40.));
        assert_eq!(classic.step(16.), Some(-168.));
        assert_eq!(classic.step(183.5), Some(168.));
        assert_eq!(classic.step(184.), Some(40.));
    }

    #[test]
    fn a_thumb_filling_the_track_cannot_move_the_content() {
        let area = ScrollHandle::new();
        let original = point(px(-4.), px(-30.));
        area.set_offset(original);
        let g = Geometry::new(24., 100., 30., Family::Modern, 1.).expect("overflow");
        assert_eq!(g.travel, 0.);
        let thumb = Thumb::begin(Track::Area(area.clone()), g, px(12.));
        for pointer in [12., 20., -5.] {
            thumb.update(px(pointer));
            assert_eq!(area.offset(), original);
        }
    }

    #[test]
    fn thumb_length_and_position_scale_with_both_content_and_viewport() {
        for family in [
            Family::Modern,
            Family::Gel,
            Family::Retro,
            Family::Glass,
            Family::Luna,
        ] {
            for scale in [0.75, 1., 1.25, 2.] {
                for height in [0., 1., 63., 64., 65., 128., 300., 4096.] {
                    for max in [0., 1., 42., 500., 20_000.] {
                        let mut last = 0.;
                        for progress in [-0.1_f32, 0., 0.1, 0.5, 0.99, 1., 1.1] {
                            let geometry =
                                Geometry::new(height, max, progress * max, family, scale);
                            if height == 0. || max == 0. {
                                assert!(geometry.is_none());
                                continue;
                            }
                            let g = geometry.expect("scrollable area");
                            let arrow = if family == Family::Modern || height < 64. * scale {
                                0.
                            } else {
                                16. * scale
                            };
                            let track = height - 2. * arrow;
                            assert_eq!(g.arrow, arrow);
                            assert_eq!(g.top, if family == Family::Gel { 0. } else { arrow });
                            assert_eq!(g.end - g.top, track);
                            let length = (height / (max + height) * track)
                                .max(24. * scale)
                                .min(track);
                            assert!((g.length - length).abs() < 0.001);
                            let at = g.top + progress.clamp(0., 1.) * (track - length);
                            assert!((g.start - at).abs() < 0.001);
                            assert!(g.start >= last);
                            last = g.start;
                            assert_eq!(g.step(g.start), None);
                            if g.start > g.top {
                                assert_eq!(g.step(g.top), Some(-track));
                            }
                            if g.start + g.length < g.end {
                                assert_eq!(g.step(g.start + g.length), Some(track));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_preserves_the_horizontal_offset_and_clamps_both_ends() {
        let handle = ScrollHandle::new();
        handle.set_offset(point(px(-20.), px(-100.)));
        let track = Track::Area(handle.clone());
        let g = Geometry::new(200., 600., 100., Family::Modern, 1.).expect("can drag");
        let drag = Thumb::begin(track.clone(), g, px(40.));
        assert!(drag.step.is_none());
        for (pointer, expected) in [
            (40., 100.),
            (30., 60.),
            (70., 220.),
            (900., 600.),
            (-10., 0.),
        ] {
            drag.update(px(pointer));
            assert_eq!(handle.offset(), point(px(-20.), px(-expected)));
        }
        drag.end();
        for (pointer, offset) in [(10., 0.), (80., 300.)] {
            let page = Thumb::begin(track.clone(), g, px(pointer));
            assert!(page.step.is_some());
            page.update(px(155.));
            assert_eq!(handle.offset(), point(px(-20.), px(-offset)));
            page.end();
        }
    }
}

#[cfg(test)]
mod interaction_tests;
