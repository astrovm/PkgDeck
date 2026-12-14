//! A single-line editor for PkgDeck's search fields and forms.
//!
//! Based on GPUI 0.3.0's examples/input.rs, copyright 2022 - 2025 Zed Industries, Inc.
//! Licensed under Apache-2.0 (https://www.apache.org/licenses/LICENSE-2.0).
//! Adapted for scoped shortcuts, scrolling, accessibility and model synchronization.

use std::{borrow::Cow, collections::VecDeque, ops::Range};

use gpui::{
    canvas, div, fill, point, prelude::*, px, size, App, Bounds, ClipboardItem, CursorStyle,
    ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Hsla,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role,
    ShapedLine, SharedString, TextAlign, UTF16Selection, Window,
};
use unicode_segmentation::UnicodeSegmentation;

const KEY_CONTEXT: &str = "PkgDeckInput";
const HISTORY_LIMIT: usize = 64;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    Home,
    End,
}

#[derive(Clone, Copy, PartialEq, gpui::Action)]
#[action(namespace = pkgdeck_input, no_json)]
pub(super) enum Edit {
    Move(Motion),
    Extend(Motion),
    Delete(Motion),
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// Install once at app startup. The containing view owns Tab and list navigation.
pub fn init(cx: &mut App) {
    use Edit::*;
    use Motion::*;

    let bind = |key, command| KeyBinding::new(key, command, Some(KEY_CONTEXT));
    let mac = cx.platform_info().is_mac();
    let shortcut =
        |mac_key, other_key, command| bind(if mac { mac_key } else { other_key }, command);
    cx.bind_keys([
        bind("left", Move(Left)),
        bind("right", Move(Right)),
        bind("home", Move(Home)),
        bind("end", Move(End)),
        bind("shift-left", Extend(Left)),
        bind("shift-right", Extend(Right)),
        bind("shift-home", Extend(Home)),
        bind("shift-end", Extend(End)),
        bind("backspace", Delete(Left)),
        bind("delete", Delete(Right)),
        shortcut("cmd-a", "ctrl-a", SelectAll),
        shortcut("cmd-c", "ctrl-c", Copy),
        shortcut("cmd-x", "ctrl-x", Cut),
        shortcut("cmd-v", "ctrl-v", Paste),
        shortcut("cmd-z", "ctrl-z", Undo),
        shortcut("cmd-shift-z", "ctrl-shift-z", Redo),
        shortcut("alt-left", "ctrl-left", Move(WordLeft)),
        shortcut("alt-right", "ctrl-right", Move(WordRight)),
        shortcut("alt-shift-left", "ctrl-shift-left", Extend(WordLeft)),
        shortcut("alt-shift-right", "ctrl-shift-right", Extend(WordRight)),
        shortcut("alt-backspace", "ctrl-backspace", Delete(WordLeft)),
        shortcut("alt-delete", "ctrl-delete", Delete(WordRight)),
    ]);
    if mac {
        cx.bind_keys([
            bind("cmd-left", Move(Home)),
            bind("cmd-right", Move(End)),
            bind("cmd-shift-left", Extend(Home)),
            bind("cmd-shift-right", Extend(End)),
            bind("cmd-backspace", Delete(Home)),
        ]);
    } else {
        cx.bind_keys([bind("ctrl-y", Redo)]);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed(pub String);

impl EventEmitter<Changed> for Input {}

/// Offsets in the buffer and shaped line are UTF-8 bytes. Keep the anchor
/// fixed when the active end of a selection crosses it in either direction.
#[derive(Clone, Default)]
struct Buffer {
    text: SharedString,
    anchor: usize,
    caret: usize,
}

impl Buffer {
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn target(&self, motion: Motion) -> usize {
        let caret = self.caret;
        match motion {
            Motion::Home => 0,
            Motion::End => self.text.len(),
            Motion::Left => self
                .text
                .grapheme_indices(true)
                .rev()
                .find_map(|(i, _)| (i < caret).then_some(i))
                .unwrap_or(0),
            Motion::Right => self
                .text
                .grapheme_indices(true)
                .find_map(|(i, _)| (i > caret).then_some(i))
                .unwrap_or(self.text.len()),
            Motion::WordLeft => self
                .text
                .unicode_word_indices()
                .rev()
                .find_map(|(i, _)| (i < caret).then_some(i))
                .unwrap_or(0),
            Motion::WordRight => self
                .text
                .unicode_word_indices()
                .map(|(i, word)| i + word.len())
                .find(|&i| i > caret)
                .unwrap_or(self.text.len()),
        }
    }

    fn utf16_range(&self, range: Range<usize>) -> Range<usize> {
        let start = self.text[..range.start].encode_utf16().count();
        start..start + self.text[range].encode_utf16().count()
    }
}

/// Clamp native offsets at the end of the string and round a partial
/// surrogate pair up to the next scalar boundary.
fn byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    let offset = |units| {
        let mut count = 0;
        for (i, ch) in text.char_indices() {
            if count >= units {
                return i;
            }
            count += ch.len_utf16();
        }
        text.len()
    };
    let start = offset(range.start);
    start..offset(range.end).max(start)
}

fn single_line(text: &str) -> Cow<'_, str> {
    const BREAKS: [char; 8] = [
        '\r', '\n', '\t', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
    ];
    if text.contains(BREAKS) {
        Cow::Owned(text.replace("\r\n", " ").replace(BREAKS, " "))
    } else {
        Cow::Borrowed(text)
    }
}

struct Composition {
    range: Range<usize>,
    original: Buffer,
}

pub struct Input {
    focus: FocusHandle,
    label: SharedString,
    placeholder: SharedString,
    muted: Hsla,
    accent: Hsla,
    buffer: Buffer,
    marked: Option<Composition>,
    undo: VecDeque<Buffer>,
    redo: Vec<Buffer>,
    dragging: bool,
    sync_pending: bool,
    scroll: Pixels,
    layout: Option<Layout>,
}

impl Focusable for Input {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Input {
    pub fn new(label: &str, placeholder: &str, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            label: label.into(),
            placeholder: single_line(placeholder).into(),
            muted: gpui::hsla(0., 0., 0.5, 1.),
            accent: gpui::blue(),
            buffer: Buffer::default(),
            marked: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            dragging: false,
            sync_pending: false,
            scroll: px(0.),
            layout: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.buffer.text
    }

    /// A model echo must not disturb a selection or an active composition.
    pub fn set_text(&mut self, value: &str, cx: &mut Context<Self>) {
        let value = single_line(value);
        if self.text() == value.as_ref() {
            return;
        }
        let end = value.len();
        self.buffer = Buffer {
            text: value.into(),
            anchor: end,
            caret: end,
        };
        self.undo.clear();
        self.redo.clear();
        self.marked = None;
        self.dragging = false;
        self.layout = None;
        self.sync_pending = true;
        cx.notify();
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.finish_composition();
        self.buffer.anchor = 0;
        self.buffer.caret = self.text().len();
        self.sync_pending = true;
        cx.notify();
    }

    pub fn set_colors(&mut self, muted: Hsla, accent: Hsla, cx: &mut Context<Self>) {
        if (self.muted, self.accent) != (muted, accent) {
            self.muted = muted;
            self.accent = accent;
            cx.notify();
        }
    }

    fn select(&mut self, anchor: usize, caret: usize, window: &Window, cx: &mut Context<Self>) {
        self.buffer.anchor = anchor;
        self.buffer.caret = caret;
        if self.marked.is_some() {
            self.finish_composition();
            window.notify_text_input_changed(&self.focus);
        } else {
            window.notify_text_selection_changed(&self.focus);
        }
        cx.notify();
    }

    fn edit(&mut self, edit: &Edit, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.buffer.selection();
        match *edit {
            Edit::Move(motion) | Edit::Extend(motion) => {
                let extend = matches!(*edit, Edit::Extend(_));
                let caret = match motion {
                    Motion::Left if !extend && !selection.is_empty() => selection.start,
                    Motion::Right if !extend && !selection.is_empty() => selection.end,
                    _ => self.buffer.target(motion),
                };
                let anchor = if extend { self.buffer.anchor } else { caret };
                self.select(anchor, caret, window, cx);
            }
            Edit::SelectAll => self.select_all(cx),
            Edit::Delete(motion) => {
                let range = if selection.is_empty() {
                    let offset = self.buffer.target(motion);
                    let caret = self.buffer.caret;
                    caret.min(offset)..caret.max(offset)
                } else {
                    selection
                };
                self.replace(range, "", None, window, cx);
            }
            Edit::Copy | Edit::Cut => {
                if !selection.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        self.text()[selection.clone()].to_owned(),
                    ));
                    if *edit == Edit::Cut {
                        self.replace(selection, "", None, window, cx);
                    }
                }
            }
            Edit::Paste => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.paste(item, window, cx);
                }
            }
            Edit::Undo | Edit::Redo => {
                self.finish_composition();
                let undo = *edit == Edit::Undo;
                let snapshot = if undo {
                    self.undo.pop_back()
                } else {
                    self.redo.pop()
                };
                if let Some(snapshot) = snapshot {
                    let old = std::mem::replace(&mut self.buffer, snapshot);
                    if undo {
                        self.redo.push(old);
                    } else {
                        self.undo.push_back(old);
                    }
                    self.changed(window, cx);
                }
            }
        }
    }

    fn replacement_range(&self, native: Option<Range<usize>>) -> Range<usize> {
        native
            .map(|range| byte_range(self.text(), range))
            .or_else(|| self.marked.as_ref().map(|mark| mark.range.clone()))
            .unwrap_or_else(|| self.buffer.selection())
    }

    fn finish_composition(&mut self) {
        if let Some(mark) = self.marked.take() {
            self.record_edit(mark.original);
        }
    }

    fn record_edit(&mut self, original: Buffer) {
        if self.buffer.text != original.text {
            if self.undo.len() == HISTORY_LIMIT {
                self.undo.pop_front();
            }
            self.undo.push_back(original);
            self.redo.clear();
        }
    }

    // A composing selection is relative to the replacement, in UTF-16 units.
    fn replace(
        &mut self,
        range: Range<usize>,
        replacement: &str,
        composition: Option<Range<usize>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let replacement = single_line(replacement);
        let changed = &self.text()[range.clone()] != replacement.as_ref();
        let start = range.start;
        let end = start + replacement.len();
        // One undo step for the entire composition, none if it was canceled.
        let original = self
            .marked
            .take()
            .map(|mark| mark.original)
            .unwrap_or_else(|| self.buffer.clone());
        if changed {
            let mut text = self.text().to_owned();
            text.replace_range(range, &replacement);
            self.buffer.text = text.into();
        }
        if composition.is_some() && start < end {
            self.marked = Some(Composition {
                range: start..end,
                original,
            });
        } else {
            self.record_edit(original);
        }
        let selected = composition
            .map(|range| byte_range(&replacement, range))
            .unwrap_or(replacement.len()..replacement.len());
        self.buffer.anchor = start + selected.start;
        self.buffer.caret = start + selected.end;
        if changed {
            self.changed(window, cx);
        } else {
            window.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }

    fn changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.layout = None;
        window.notify_text_input_changed(&self.focus);
        cx.emit(Changed(self.text().to_owned()));
        cx.notify();
    }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = byte_range(self.text(), range);
        *actual = Some(self.buffer.utf16_range(bytes.clone()));
        Some(self.text()[bytes].to_owned())
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text().encode_utf16().count())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.utf16_range(self.buffer.selection()),
            reversed: self.buffer.caret < self.buffer.anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = byte_range(self.text(), range);
        self.buffer.anchor = selection.start;
        self.buffer.caret = selection.end;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_ref()
            .map(|mark| self.buffer.utf16_range(mark.range.clone()))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition();
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(self.replacement_range(range), text, None, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = text.encode_utf16().count();
        self.replace(
            self.replacement_range(range),
            text,
            Some(selected.unwrap_or(end..end)),
            window,
            cx,
        );
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.layout.as_ref()?.rect(byte_range(self.text(), range)))
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        if !layout.bounds.contains(&position) {
            return None;
        }
        let index = self.index_at(position);
        Some(self.text()[..index].encode_utf16().count())
    }
}

/// Use the same scrolled origin for painting, IME bounds and pointer hit testing.
struct Layout {
    line: ShapedLine,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    height: Pixels,
}

impl Layout {
    fn rect(&self, range: Range<usize>) -> Bounds<Pixels> {
        let x1 = self.line.x_for_index(range.start);
        let x2 = self.line.x_for_index(range.end);
        Bounds::new(
            point(self.origin.x + x1.min(x2), self.origin.y),
            size((x2 - x1).abs(), self.height),
        )
    }
}

impl Input {
    fn index_at(&self, position: Point<Pixels>) -> usize {
        let Some(layout) = self.layout.as_ref() else {
            return self.buffer.caret;
        };
        if self.text().is_empty() || position.x < layout.bounds.left() {
            return 0;
        }
        if position.x >= layout.bounds.right() {
            return self.text().len();
        }
        let x = position.x - layout.origin.x;
        // GPUI returns glyph indices. Snap to the nearest complete grapheme
        // even when the font renders a cluster as several separate glyphs.
        let hit = layout.line.closest_index_for_x(x);
        let mut left = 0;
        for (right, _) in self.text().grapheme_indices(true).skip(1) {
            if right >= hit {
                return nearest(&layout.line, x, left, right);
            }
            left = right;
        }
        nearest(&layout.line, x, left, self.text().len())
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        window.request_virtual_keyboard();
        let hit = self.index_at(event.position);
        self.dragging = true;
        if event.modifiers.shift {
            self.select(self.buffer.anchor, hit, window, cx);
        } else if event.click_count >= 3 {
            self.select_all(cx);
        } else if event.click_count == 2 {
            let word = self
                .text()
                .split_word_bound_indices()
                .map(|(start, part)| start..start + part.len())
                .find(|range| range.contains(&hit.min(self.text().len().saturating_sub(1))))
                .unwrap_or(hit..hit);
            self.select(word.start, word.end, window, cx);
        } else {
            self.select(hit, hit, window, cx);
        }
        cx.stop_propagation();
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.dragging = false;
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, view.clone()),
            cx,
        );
        // A drag continues even when the pointer leaves the field.
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase.capture() && event.dragging() && view.read(cx).dragging {
                view.update(cx, |input, cx| {
                    let hit = input.index_at(event.position);
                    if hit != input.buffer.caret {
                        input.select(input.buffer.anchor, hit, window, cx);
                    }
                });
            }
        });

        let mut style = window.text_style();
        let display = if self.text().is_empty() {
            style.color = self.muted;
            self.placeholder.clone()
        } else {
            self.buffer.text.clone()
        };
        let run = style.to_run(display.len());
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &[run], None);
        let height = window.line_height().min(bounds.size.height);
        let caret_width = px(2.);
        let visible = (bounds.size.width - caret_width).max(px(0.));
        let caret = line.x_for_index(self.buffer.caret);
        let focused = self.focus.is_focused(window);
        self.scroll = if focused {
            self.scroll
                .min((line.width() - visible).max(px(0.)))
                .clamp((caret - visible).max(px(0.)), caret)
        } else {
            px(0.)
        };
        let layout = Layout {
            line,
            bounds,
            origin: point(bounds.left() - self.scroll, bounds.center().y - height / 2.),
            height,
        };
        let selection = self.buffer.selection();
        if focused && !selection.is_empty() {
            window.paint_quad(fill(
                layout.rect(selection.clone()),
                self.accent.opacity(0.3),
            ));
        }
        if let Err(error) =
            layout
                .line
                .paint(layout.origin, height, TextAlign::Left, None, window, cx)
        {
            eprintln!("Could not draw the input field: {error}");
        }
        if let Some(marked) = &self.marked {
            let rect = layout.rect(marked.range.clone());
            window.paint_quad(fill(
                Bounds::new(
                    point(rect.left(), rect.bottom() - px(1.)),
                    size(rect.size.width, px(1.)),
                ),
                self.accent,
            ));
        }
        if focused && selection.is_empty() {
            window.paint_quad(fill(
                Bounds::new(
                    point(layout.origin.x + caret, layout.origin.y),
                    size(caret_width, height),
                ),
                self.accent,
            ));
        }
        self.layout = Some(layout);
    }
}

fn nearest(line: &ShapedLine, x: Pixels, left: usize, right: usize) -> usize {
    if (line.x_for_index(left) - x).abs() < (line.x_for_index(right) - x).abs() {
        left
    } else {
        right
    }
}

impl Render for Input {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.is_focused(window) {
            self.finish_composition();
            self.dragging = false;
        }
        if std::mem::take(&mut self.sync_pending) {
            window.notify_text_input_changed(&self.focus);
        }
        let view = cx.entity();
        div()
            .id("input")
            .track_focus(&self.focus)
            .key_context(KEY_CONTEXT)
            .role(Role::TextInput)
            .debug_selector(|| self.label.to_string())
            .aria_label(self.label.clone())
            .aria_value(self.buffer.text.clone())
            .aria_placeholder(self.placeholder.clone())
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::edit))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .flex_1()
            .min_w_0()
            .size_full()
            .overflow_hidden()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        view.update(cx, |input, cx| input.paint(bounds, window, cx));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod paint_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    pub(super) fn editor<'a>(
        cx: &'a mut TestAppContext,
        text: &str,
    ) -> (Entity<Input>, &'a mut VisualTestContext) {
        cx.update(init);
        cx.add_window_view(|window, cx| {
            let mut input = Input::new("Search packages", "Package name", cx);
            input.set_text(text, cx);
            input.focus.focus(window, cx);
            input
        })
    }

    #[gpui::test]
    fn composition_uses_relative_utf16_selection_and_survives_model_echo(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "🐧abc");
        view.update_in(cx, |input, window, cx| {
            input.replace_and_mark_text_in_range(Some(2..4), "é🙂", Some(1..3), window, cx);
            assert_eq!(input.text(), "🐧é🙂c");
            input.set_text("🐧é🙂c", cx);
            assert_eq!(input.marked_text_range(window, cx), Some(2..5));
            assert_eq!(
                input
                    .selected_text_range(false, window, cx)
                    .map(|s| s.range),
                Some(3..5)
            );
            input.replace_and_mark_text_in_range(None, "漢", None, window, cx);
            assert_eq!(input.text(), "🐧漢c");
            input.replace_text_in_range(None, "漢字", window, cx);
            assert_eq!(input.text(), "🐧漢字c");
            assert_eq!(input.marked_text_range(window, cx), None);
            let mut actual = None;
            let tail = input.text_for_range(1..usize::MAX, &mut actual, window, cx);
            assert_eq!(tail.as_deref(), Some("漢字c"));
            assert_eq!(actual, Some(2..5));
        });
        cx.simulate_keystrokes("secondary-z");
        view.read_with(cx, |input, _| assert_eq!(input.text(), "🐧abc"));
    }

    #[gpui::test]
    fn native_queries_use_utf16_and_wait_for_fresh_geometry(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "a🐧éz");
        view.update_in(cx, |input, window, cx| {
            assert_eq!(input.text_length_utf16(window, cx), Some(5));
            let bounds = input.layout.as_ref().expect("field").bounds;
            let start = input
                .bounds_for_range(1..1, bounds, window, cx)
                .expect("start");
            let end = input
                .bounds_for_range(3..3, bounds, window, cx)
                .expect("end");
            assert_eq!(start.size.width, px(0.));
            assert!(end.left() > start.left());
            let selection = input.selection_bounds_for_range(1..2, bounds, window, cx);
            assert_eq!(selection.len(), 1);
            assert_eq!(selection[0].origin, start.origin);
            assert_eq!(selection[0].size.height, start.size.height);
            assert_eq!(selection[0].size.width, end.left() - start.left());
            assert_eq!(
                input.character_index_for_point(end.center(), window, cx),
                Some(3)
            );
            let outside = point(bounds.left() - px(1.), bounds.center().y);
            assert_eq!(input.character_index_for_point(outside, window, cx), None);

            input.set_selected_text_range(2..4, window, cx);
            let selected = input.selected_text_range(false, window, cx).expect("range");
            assert_eq!(selected.range, 3..4);
            assert!(!selected.reversed);
            input.replace_text_in_range(None, "xy", window, cx);
            assert_eq!(input.text(), "a🐧xyz");
            let caret = input.selected_text_range(false, window, cx).expect("caret");
            assert_eq!(caret.range, 5..5);
            assert!(!caret.reversed);
            assert!(input
                .selection_bounds_for_range(1..3, bounds, window, cx)
                .is_empty());
            assert_eq!(
                input.character_index_for_point(start.center(), window, cx),
                None
            );
            assert_eq!(input.index_at(start.center()), "a🐧xy".len());
        });
        cx.run_until_parked();
        view.update_in(cx, |input, window, cx| {
            let caret = input
                .bounds_for_range(5..5, Bounds::default(), window, cx)
                .expect("repaint");
            assert_eq!(
                input.character_index_for_point(caret.center(), window, cx),
                Some(5)
            );
        });
    }

    #[gpui::test]
    fn mac_shortcuts_extend_by_word_and_delete_to_the_start(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        cx.set_platform_info(gpui::PlatformInfo {
            os: gpui::OperatingSystem::Mac,
            target: gpui::PlatformTarget::Native,
        });
        let (view, cx) = editor(cx, "one café");
        cx.simulate_keystrokes("cmd-left alt-shift-right cmd-c");
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("one")
        );
        cx.simulate_keystrokes("cmd-right alt-left cmd-backspace");
        view.read_with(cx, |input, _| assert_eq!(input.text(), "café"));
        cx.simulate_keystrokes("cmd-z cmd-shift-left");
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..4));
        cx.simulate_keystrokes("cmd-shift-right");
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 4..9));
    }

    #[gpui::test]
    fn empty_clipboard_and_no_op_edits_preserve_redo(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        cx.set_platform_info(gpui::PlatformInfo {
            os: gpui::OperatingSystem::Linux,
            target: gpui::PlatformTarget::Native,
        });
        let (view, cx) = editor(cx, "ab");
        cx.simulate_keystrokes("c ctrl-z");
        let mut edits = cx.events::<Changed, _>(&view);
        cx.simulate_keystrokes("ctrl-v ctrl-c ctrl-x delete");
        assert!(cx.read_from_clipboard().is_none());
        cx.simulate_keystrokes("ctrl-a ctrl-c ctrl-v");
        view.read_with(cx, |input, _| {
            assert_eq!(input.text(), "ab");
            assert_eq!(input.buffer.selection(), 2..2);
        });
        assert!(edits.try_recv().is_err());
        cx.simulate_keystrokes("ctrl-y");
        assert_eq!(edits.try_recv().ok(), Some(Changed("abc".into())));
        assert!(edits.try_recv().is_err());
    }

    #[gpui::test]
    fn arrow_keys_cross_the_anchor_and_collapse_at_the_requested_edge(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "abcd");
        for (keys, anchor, caret) in [
            ("home right shift-right shift-right", 1, 3),
            ("shift-left shift-left shift-left", 1, 0),
            ("right", 1, 1),
            ("shift-right shift-right left", 1, 1),
            ("right right", 3, 3),
        ] {
            cx.simulate_keystrokes(keys);
            view.read_with(cx, |input, _| {
                assert_eq!(
                    (input.buffer.anchor, input.buffer.caret),
                    (anchor, caret),
                    "{keys}"
                );
            });
        }
    }

    #[gpui::test]
    fn keyboard_selection_and_deletion_use_grapheme_boundaries(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "A👩‍💻e\u{301}Z");
        cx.simulate_keystrokes("left shift-left shift-left");
        view.update_in(cx, |input, window, cx| {
            let selection = input
                .selected_text_range(false, window, cx)
                .expect("native selection");
            assert!(selection.reversed);
            assert_eq!(selection.range, 1..8);
        });
        cx.simulate_keystrokes("right backspace left delete");
        view.read_with(cx, |input, _| assert_eq!(input.text(), "AZ"));
        cx.simulate_keystrokes("shift-home shift-end");
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 1..2));
    }

    #[gpui::test]
    fn clipboard_edits_emit_once_and_model_sync_is_silent(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "");
        let mut edits = cx.events::<Changed, _>(&view);
        view.update(cx, |input, cx| {
            input.set_text("one", cx);
            input.select_all(cx);
            input.set_text("one", cx);
        });
        cx.simulate_keystrokes("secondary-c");
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("one")
        );
        assert!(edits.try_recv().is_err());
        cx.simulate_keystrokes("secondary-x");
        assert_eq!(edits.try_recv().ok(), Some(Changed(String::new())));
        cx.write_to_clipboard(ClipboardItem::new_string("a\r\nb\tc\u{2028}d".into()));
        cx.simulate_keystrokes("secondary-v");
        assert_eq!(edits.try_recv().ok(), Some(Changed("a b c d".into())));
        assert!(edits.try_recv().is_err());
        cx.simulate_keystrokes("secondary-z secondary-shift-z");
        view.read_with(cx, |input, _| assert_eq!(input.text(), "a b c d"));
    }

    #[gpui::test]
    fn clicks_select_words_and_shift_extends_from_the_word_start(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "go café");
        let (start, past_end) = view.read_with(cx, |input, _| {
            let layout = input.layout.as_ref().expect("field");
            (layout.origin, layout.bounds.center())
        });
        let click = |cx: &mut VisualTestContext, click_count| {
            cx.simulate_event(MouseDownEvent {
                position: past_end,
                button: MouseButton::Left,
                click_count,
                modifiers: Modifiers::none(),
                first_mouse: false,
            });
            cx.simulate_mouse_up(past_end, MouseButton::Left, Modifiers::none());
        };
        click(cx, 2);
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 3..8));
        cx.simulate_click(start, Modifiers::shift());
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..3));
        click(cx, 3);
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..8));
        cx.simulate_keystrokes("delete");
        click(cx, 2);
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..0));
    }

    #[gpui::test]
    fn dragging_snaps_a_split_grapheme_and_stops_on_release_outside(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "e\u{301}x");
        let (first, last, outside, beyond) = view.update_in(cx, |input, window, cx| {
            let bounds = input.layout.as_ref().expect("field").bounds;
            let first = input
                .bounds_for_range(0..2, bounds, window, cx)
                .expect("grapheme");
            let last = input
                .bounds_for_range(2..3, bounds, window, cx)
                .expect("last glyph");
            (
                first,
                last,
                point(bounds.left() - px(1.), bounds.center().y),
                point(bounds.right() + px(1.), bounds.center().y),
            )
        });
        let left = first.center() - point(first.size.width / 4., px(0.));
        cx.simulate_mouse_down(left, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(left, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(beyond, None, Modifiers::none());
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..0));
        cx.simulate_mouse_move(first.center(), MouseButton::Left, Modifiers::none());
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..3));
        for (fraction, end) in [(0.75, 4), (0.25, 3)] {
            let hit = point(last.left() + last.size.width * fraction, last.center().y);
            cx.simulate_mouse_move(hit, MouseButton::Left, Modifiers::none());
            view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..end));
        }
        cx.simulate_mouse_move(beyond, MouseButton::Left, Modifiers::none());
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..4));
        cx.simulate_mouse_up(beyond, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::none());
        view.read_with(cx, |input, _| assert_eq!(input.buffer.selection(), 0..4));
    }

    #[gpui::test]
    fn long_line_scrolls_with_caret_and_pointer_selection(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let text = "a".repeat(2_000);
        let (view, cx) = editor(cx, &text);
        let (start, end) = view.update_in(cx, |input, window, cx| {
            let bounds = input.layout.as_ref().expect("painted input").bounds;
            assert!(input.scroll > px(0.));
            let caret = input
                .bounds_for_range(2000..2000, bounds, window, cx)
                .expect("caret bounds");
            assert!(bounds.contains(&caret.center()));
            let start = input
                .bounds_for_range(1996..1996, bounds, window, cx)
                .expect("visible glyph")
                .center();
            assert_eq!(
                input.character_index_for_point(start, window, cx),
                Some(1996)
            );
            (start, caret.center())
        });
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
        view.read_with(cx, |input, _| {
            assert_eq!(input.buffer.selection(), 1996..2000)
        });
        cx.simulate_keystrokes("home");
        view.read_with(cx, |input, _| assert_eq!(input.scroll, px(0.)));
    }

    #[gpui::test]
    fn tab_focus_exposes_the_label_role_and_current_value(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) =
            cx.add_window_view(|_, cx| Input::new("Search packages", "Package name", cx));
        cx.simulate_accessibility_activation();
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        view.update_in(cx, |input, window, _| {
            assert!(input.focus.is_focused(window))
        });
        cx.simulate_keystrokes("g i t");
        let tree = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("accessible tree");
        for field in ["TextInput", "Search packages", "Package name", "git"] {
            assert!(tree.contains(&format!("\"{field}\"")), "{tree}");
        }
    }

    #[test]
    fn adjacent_line_breaks_each_become_a_space_except_crlf() {
        let breaks = [
            '\r', '\n', '\t', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}',
        ];
        for a in breaks {
            for b in breaks {
                let original = format!("é{a}{b}🏔");
                let expected = if (a, b) == ('\r', '\n') {
                    "é 🏔"
                } else {
                    "é  🏔"
                };
                assert_eq!(single_line(&original), expected, "{original:?}");
            }
        }
    }

    #[test]
    fn native_ranges_round_up_to_scalar_boundaries_and_never_reverse() {
        // Exercise all pairs of native offsets in mixed one- and two-unit
        // scalars, including malformed ranges from an input method.
        for first in ["", "a", "🤝", "\u{301}", "汉"] {
            for second in ["", "b", "🦀", "ä", "界"] {
                for last in ["", "c", "🦉", "\u{200d}"] {
                    let text = format!("{first}{second}{last}");
                    let buffer = Buffer {
                        text: text.clone().into(),
                        anchor: 0,
                        caret: 0,
                    };
                    let boundaries = (0..=text.len())
                        .filter(|&byte| text.is_char_boundary(byte))
                        .map(|byte| (text[..byte].encode_utf16().count(), byte))
                        .collect::<Vec<_>>();
                    let native_len = text.encode_utf16().count();
                    let adjust = |offset: usize| {
                        boundaries
                            .iter()
                            .find(|(n, _)| *n >= offset)
                            .copied()
                            .unwrap_or((native_len, text.len()))
                    };
                    for left in 0..=native_len + 2 {
                        for right in 0..=native_len + 2 {
                            let from = adjust(left);
                            let to = adjust(right.max(left));
                            let bytes = byte_range(&text, left..right);
                            assert_eq!(bytes, from.1..to.1, "{text:?} {left}..{right}");
                            assert_eq!(buffer.utf16_range(bytes), from.0..to.0);
                        }
                    }
                }
            }
        }
        assert_eq!(byte_range("🦀", usize::MAX..usize::MAX), 4..4);
    }

    #[test]
    fn cursor_motion_respects_graphemes_words_and_punctuation() {
        let text = "  go! café? 😎";
        let word = |caret, motion| {
            Buffer {
                text: text.into(),
                caret,
                anchor: caret,
            }
            .target(motion)
        };
        for (caret, left, right) in [
            (0, 0, 4),
            (2, 0, 4),
            (3, 2, 4),
            (4, 2, 11),
            (6, 2, 11),
            (11, 6, 17),
            (17, 6, 17),
        ] {
            assert_eq!(word(caret, Motion::WordLeft), left, "back from {caret}");
            assert_eq!(
                word(caret, Motion::WordRight),
                right,
                "forward from {caret}"
            );
        }
        for (from, to) in [(0, 1), (8, 9), (9, 11), (13, 17)] {
            assert_eq!(word(from, Motion::Right), to);
            assert_eq!(word(to, Motion::Left), from);
        }
        assert_eq!(word(0, Motion::Left), 0);
        assert_eq!(word(17, Motion::Right), 17);
        assert_eq!(
            single_line("a\r\nb\tc\u{b}d\u{c}e\u{85}f\u{2028}g\u{2029}h\ri\nj"),
            "a b c d e f g h i j"
        );
    }

    #[gpui::test]
    fn editor_undo_is_bounded_and_a_new_edit_discards_redo(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "");
        view.update_in(cx, |input, window, cx| {
            for _ in 0..66 {
                input.replace_text_in_range(None, "x", window, cx);
            }
            for _ in 0..66 {
                input.edit(&Edit::Undo, window, cx);
            }
            assert_eq!(input.text(), "xx");
            assert_eq!(input.redo.len(), 64);
            input.edit(&Edit::Redo, window, cx);
            assert_eq!(input.text(), "xxx");
            input.replace_text_in_range(None, "y", window, cx);
            input.edit(&Edit::Redo, window, cx);
            assert_eq!(input.text(), "xxxy");
            input.set_text("client", cx);
            input.edit(&Edit::Undo, window, cx);
            assert_eq!(input.text(), "client");
            input.set_selected_text_range(1..5, window, cx);
            input.edit(&Edit::Move(Motion::Left), window, cx);
            assert_eq!(input.buffer.selection(), 1..1);
            input.edit(&Edit::Extend(Motion::End), window, cx);
            input.edit(&Edit::Delete(Motion::Left), window, cx);
            assert_eq!(input.text(), "c");
        });
    }

    #[gpui::test]
    fn unmarking_commits_a_composition_and_canceling_does_not(cx: &mut TestAppContext) {
        let _session = crate::ui::scene::TestSession::new(cx);
        let (view, cx) = editor(cx, "a");
        view.update_in(cx, |input, window, cx| {
            input.replace_and_mark_text_in_range(None, "🍵", Some(0..2), window, cx);
            input.unmark_text(window, cx);
            assert_eq!(input.text(), "a🍵");
            assert!(input.marked_text_range(window, cx).is_none());
            input.edit(&Edit::Undo, window, cx);
            assert_eq!(input.text(), "a");
            input.replace_and_mark_text_in_range(None, "ab", None, window, cx);
            input.replace_and_mark_text_in_range(None, "", None, window, cx);
            assert_eq!(input.text(), "a");
            assert!(input.undo.is_empty());
            assert!(input.marked.is_none());
            input.edit(&Edit::Redo, window, cx);
            assert_eq!(input.text(), "a🍵");
        });
    }
}
