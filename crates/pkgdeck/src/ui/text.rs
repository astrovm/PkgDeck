//! Read-only package text and command output. GPUI's StyledText provides byte positions in the
//! wrapped layout, so selection does not need a second copy of the layout.

use super::{widgets::column, window::Window};
use crate::ui::skin::Skin;
use gpui::{
    div, prelude::*, ClipboardItem, CursorStyle, Div, FocusHandle, HighlightStyle, KeyDownEvent,
    MouseButton, Role, SharedString, StyledText, Window as NativeWindow,
};
use std::ops::Range;

struct Selection {
    focus: FocusHandle,
    text: SharedString,
    anchor: usize,
    end: usize,
}

impl Selection {
    fn range(&self) -> Range<usize> {
        self.anchor.min(self.end)..self.anchor.max(self.end)
    }
}

pub(super) fn selectable(
    id: impl Into<SharedString>,
    value: String,
    skin: Skin,
    window: &mut NativeWindow,
    cx: &mut Context<Window>,
) -> Div {
    column().child(selectable_label(id, value, skin, window, cx))
}

pub(super) fn selectable_label(
    id: impl Into<SharedString>,
    value: String,
    skin: Skin,
    window: &mut NativeWindow,
    cx: &mut Context<Window>,
) -> gpui::Stateful<Div> {
    let id = id.into();
    let value = SharedString::from(value);
    let state = window.use_keyed_state(format!("selection-{id}"), cx, |_, cx| Selection {
        focus: cx.focus_handle().tab_stop(true),
        text: value.clone(),
        anchor: 0,
        end: 0,
    });
    if state.read(cx).text != value {
        state.update(cx, |s, _| {
            s.text = value.clone();
            s.anchor = 0;
            s.end = 0;
        });
    }
    let focus = state.read(cx).focus.clone();
    let range = state.read(cx).range();
    let color = skin.palette.accent;
    let mut text = StyledText::new(value.clone());
    if focus.is_focused(window) && !range.is_empty() {
        text = text.with_highlights([(
            range,
            HighlightStyle {
                background_color: Some(color.opacity(0.28)),
                ..Default::default()
            },
        )]);
    }
    let start = text.layout().clone();
    let drag = start.clone();
    let press = state.clone();
    let movement = state.clone();
    div()
        .id(id)
        .min_w_0()
        .role(Role::Label)
        .debug_selector(|| value.to_string())
        .aria_label(value)
        .track_focus(&focus)
        .tab_stop(true)
        .cursor(CursorStyle::IBeam)
        .focus_visible(|d| d.border_1().border_color(color))
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            press.update(cx, |s, cx| {
                s.focus.focus(window, cx);
                let index = start
                    .index_for_position(event.position)
                    .unwrap_or_else(|near| near);
                if event.click_count > 1 {
                    s.anchor = 0;
                    s.end = s.text.len();
                } else {
                    if !event.modifiers.shift {
                        s.anchor = index;
                    }
                    s.end = index;
                }
                cx.notify();
            });
            window.prevent_default();
        })
        .on_mouse_move(move |event, window, cx| {
            if event.pressed_button != Some(MouseButton::Left)
                || !movement.read(cx).focus.is_focused(window)
            {
                return;
            }
            let index = drag
                .index_for_position(event.position)
                .unwrap_or_else(|near| near);
            if movement.read(cx).end != index {
                movement.update(cx, |s, cx| {
                    s.end = index;
                    cx.notify();
                });
            }
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            let stroke = &event.keystroke;
            if !stroke.modifiers.secondary(cx) || stroke.modifiers.alt {
                return;
            }
            match stroke.key.as_str() {
                "a" => state.update(cx, |s, cx| {
                    s.anchor = 0;
                    s.end = s.text.len();
                    cx.notify();
                }),
                "c" => {
                    let s = state.read(cx);
                    let range = s.range();
                    let selected = if range.is_empty() {
                        s.text.as_ref()
                    } else {
                        &s.text[range]
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
                }
                _ => return,
            }
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{test_app, Launch};
    use gpui::{
        point, px, AppContext, Entity, Modifiers, MouseDownEvent, TestAppContext, VisualTestContext,
    };

    const TEXT: &str = "café\n東京\nlast";

    // Render just the output so scrolling and global shortcuts cannot intercept events.
    struct Output {
        owner: Entity<Window>,
        value: &'static str,
    }

    impl Render for Output {
        fn render(
            &mut self,
            window: &mut NativeWindow,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            self.owner.update(cx, |view, cx| {
                selectable("output", self.value.to_owned(), view.skin, window, cx)
            })
        }
    }

    fn output(cx: &mut TestAppContext) -> (Entity<Output>, &mut VisualTestContext) {
        let owner = cx.new(|cx| Window::new(test_app(Launch::default()), cx));
        cx.add_window_view(|_, _| Output { owner, value: TEXT })
    }

    fn copy(cx: &mut VisualTestContext, expected: &str) {
        cx.write_to_clipboard(ClipboardItem::new_string("unchanged".into()));
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(expected)
        );
    }

    #[gpui::test]
    fn dragging_backwards_and_shift_clicking_copy_whole_unicode_lines(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = output(cx);
        let color = view.read_with(cx, |output, cx| {
            output.owner.read(cx).skin.palette.accent.opacity(0.28)
        });
        let highlighted = |cx: &mut VisualTestContext| {
            cx.update(|window, _| {
                window
                    .painted_quads()
                    .iter()
                    .any(|q| q.background.as_solid() == Some(color))
            })
        };
        let row = cx.debug_bounds(TEXT).expect("output");
        let first = point(row.left() + px(2.), row.top() + px(4.));
        let second = point(first.x, row.center().y);
        let third = point(first.x, row.bottom() - px(4.));
        cx.simulate_mouse_down(third, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(third, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(first, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(first, MouseButton::Left, Modifiers::none());
        assert!(highlighted(cx));
        cx.simulate_mouse_move(second, None, Modifiers::none());
        copy(cx, "café\n東京\n");
        cx.simulate_click(second, Modifiers::shift());
        copy(cx, "東京\n");

        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        assert!(!highlighted(cx));
        cx.simulate_mouse_move(first, MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        copy(cx, "東京\n");
        cx.simulate_keystrokes("secondary-a");
        copy(cx, TEXT);

        view.update(cx, |output, cx| {
            output.value = "ok";
            cx.notify();
        });
        cx.run_until_parked();
        assert!(!highlighted(cx));
        copy(cx, "ok");
    }

    #[gpui::test]
    fn copy_uses_all_text_without_a_selection_and_ignores_unrelated_keys(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (_view, cx) = output(cx);
        let row = cx.debug_bounds(TEXT).expect("output");
        let middle = point(row.left() + px(2.), row.center().y);
        cx.simulate_click(middle, Modifiers::none());
        cx.simulate_keystrokes("c secondary-alt-c secondary-x");
        assert!(cx.read_from_clipboard().is_none());
        copy(cx, TEXT);

        cx.simulate_event(MouseDownEvent {
            position: middle,
            button: MouseButton::Left,
            click_count: 2,
            modifiers: Modifiers::none(),
            first_mouse: false,
        });
        cx.simulate_mouse_up(middle, MouseButton::Left, Modifiers::none());
        copy(cx, TEXT);
        // A double click moves the anchor to the beginning of the entire output.
        cx.simulate_click(middle, Modifiers::shift());
        copy(cx, "café\n");
    }
}
