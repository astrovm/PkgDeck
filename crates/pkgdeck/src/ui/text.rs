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
    let selectable = div()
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
        .child(text);
    column().child(selectable)
}
