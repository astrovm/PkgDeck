//! Interactions that depend on GPUI focus, clipping and list state.
use super::{
    dialogs::Dialog,
    scene::{capture, Fixture},
    scene_tests::app_with,
    widgets::Field,
};
use crate::{
    model::Page,
    settings::{Appearance, Style, TextSize},
};
use gpui::{px, Focusable, Modifiers, MouseButton};
use serde_json::json;

fn installed(count: usize) -> crate::App {
    let rows = (0..count)
        .map(|index| {
            let name = format!("tool-{index:04}");
            json!({
                "kind": "package", "name": name, "source": "apt",
                "architecture": "all", "scope": "system", "scope_label": "System",
                "installed": "1.0", "update": "current",
            })
        })
        .collect::<Vec<_>>();
    app_with(
        Page::Installed,
        Style::Modern,
        Appearance::Dark,
        rows.into(),
    )
}

#[test]
fn virtual_rows_follow_the_keyboard_across_the_whole_catalog() {
    let mut f = Fixture::new(installed(5000), [920., 620.]);
    f.root
        .update(&mut f.cx, |view, _, _| {
            assert_eq!(view.list.item_count(), 5000);
            assert!(view.list.bounds_for_item(0).is_some());
            assert!(view.list.bounds_for_item(4999).is_none());
        })
        .expect("initial list");
    let frame = capture(&mut f);
    assert!(frame.iter().any(|line| line.contains("tool-0000")));
    assert!(!frame.iter().any(|line| line.contains("tool-4999")));
    f.cx.simulate_keystrokes("ctrl-l");
    for (key, index) in [
        ("end", 4999),
        ("down", 4999),
        ("pageup", 4989),
        ("home", 0),
        ("up", 0),
        ("pagedown", 10),
    ] {
        f.cx.simulate_keystrokes(key);
        f.draw();
        f.root
            .update(&mut f.cx, |view, window, _| {
                assert!(view.list_focus.is_focused(window));
                assert_eq!(view.app.selected_index(), Some(index), "{key}");
                let bounds = view
                    .list
                    .bounds_for_item(index)
                    .expect("selection rendered");
                let viewport = view.list.viewport_bounds();
                assert!(
                    bounds.top() >= viewport.top() - px(1.)
                        && bounds.bottom() <= viewport.bottom() + px(1.),
                    "{key}: {bounds:?}, viewport {viewport:?}"
                );
            })
            .expect("list selection");
    }
    f.cx.simulate_keystrokes("space");
    f.root
        .read_with(&f.cx, |view, _| assert!(view.app.page_open))
        .expect("open row");
}

#[test]
fn a_filtered_list_restarts_at_the_matching_row_and_clear_keeps_focus() {
    let mut f = Fixture::new(installed(300), [750., 550.]);
    f.cx.simulate_keystrokes("ctrl-l end ctrl-f");
    f.cx.simulate_input("tool-0234");
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, cx| {
            assert_eq!(view.app.items.len(), 1);
            assert_eq!(
                view.app.shown_rows()[view.app.items[0].raw].title(),
                "tool-0234"
            );
            assert_eq!(view.list.logical_scroll_top().item_ix, 0);
            assert!(view.inputs[&Field::Filter]
                .focus_handle(cx)
                .is_focused(window));
        })
        .expect("filter");
    let clear = f.cx.debug_bounds("Clear").expect("clear button");
    let input =
        f.cx.debug_bounds("Filter installed packages")
            .expect("filter");
    assert!(clear.left() >= input.right() && clear.size.width == clear.size.height);
    f.cx.simulate_click(clear.center(), Modifiers::default());
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, cx| {
            assert_eq!(view.app.items.len(), 300);
            assert!(view.app.filter.is_empty());
            assert!(view.inputs[&Field::Filter]
                .focus_handle(cx)
                .is_focused(window));
        })
        .expect("cleared list");
}

#[test]
fn tab_and_shift_tab_stay_in_the_dialog_and_escape_returns_to_the_field() {
    let mut f = Fixture::new(installed(8), [900., 670.]);
    f.cx.simulate_keystrokes("ctrl-f");
    f.root
        .update(&mut f.cx, |view, _, cx| {
            view.app.ui.open_dialog = true;
            cx.notify();
        })
        .expect("open");
    f.draw();
    f.cx.simulate_input("http://example.invalid/tool");
    f.cx.simulate_keystrokes("enter ctrl-5");
    f.draw();
    let disabled = f.cx.debug_bounds("Preview link").expect("preview");
    f.cx.simulate_click(disabled.center(), Modifiers::default());
    for keys in ["tab", "tab", "tab", "shift-tab", "shift-tab", "shift-tab"] {
        f.cx.simulate_keystrokes(keys);
        f.draw();
        f.root
            .update(&mut f.cx, |view, window, cx| {
                assert_eq!(view.app.page, Page::Installed);
                assert_eq!(view.modal, Some(Dialog::Link));
                assert!(view.modal_focus.contains_focused(window, cx));
                assert_eq!(view.app.ui.open_link, "http://example.invalid/tool");
                assert!(view.app.filter.is_empty());
            })
            .expect("modal focus");
    }
    f.cx.simulate_keystrokes("escape");
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, cx| {
            assert_eq!(view.modal, None);
            assert!(view.inputs[&Field::Filter]
                .focus_handle(cx)
                .is_focused(window));
            assert!(!view.inputs.contains_key(&Field::Link));
        })
        .expect("return focus");
}

#[test]
fn a_refresh_between_press_and_release_cannot_open_a_different_package() {
    let mut f = Fixture::new(installed(10), [900., 680.]);
    let at = f.row("tool-0000").center();
    f.cx.simulate_mouse_move(at, None, Modifiers::default());
    f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    f.root
        .update(&mut f.cx, |view, _, cx| {
            view.app.filter = "tool-0001".into();
            view.app.invalidate();
            cx.notify();
        })
        .expect("filter changed");
    f.draw();
    f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    f.root
        .read_with(&f.cx, |view, _| {
            assert!(!view.app.page_open);
            assert!(view.app.selected.is_none());
        })
        .expect("stale click");
    let at = f.row("tool-0001").center();
    f.cx.simulate_click(at, Modifiers::default());
    f.root
        .read_with(&f.cx, |view, _| {
            assert_eq!(
                view.app.selected_row().expect("chosen package").title(),
                "tool-0001"
            );
            assert!(view.app.page_open);
        })
        .expect("fresh click");
}

#[test]
fn largest_text_keeps_filter_and_activity_controls_in_the_small_window() {
    let mut app = installed(5);
    app.settings.text_size = TextSize::Larger;
    let mut f = Fixture::new(app, [360., 400.]);
    for name in ["Filter installed packages", "Activity", "Settings"] {
        let b =
            f.cx.debug_bounds(name)
                .unwrap_or_else(|| panic!("missing {name}"));
        assert!(
            b.size.width > px(0.) && b.size.height > px(0.),
            "{name}: {b:?}"
        );
        assert!(
            b.left() >= px(0.)
                && b.top() >= px(0.)
                && b.right() <= px(360.)
                && b.bottom() <= px(400.),
            "{name}: {b:?}"
        );
    }
}
