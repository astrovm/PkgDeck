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

#[test]
fn indeterminate_progress_moves_until_reduced_or_measured() {
    fn segment(f: &mut Fixture) -> (f32, f32) {
        f.draw();
        f.cx.update(|window, _| {
            let mut bars = window
                .painted_quads()
                .into_iter()
                .map(|quad| quad.bounds)
                .filter(|bounds| (bounds.size.height.0 - 5. * window.scale_factor()).abs() < 0.01)
                .collect::<Vec<_>>();
            bars.sort_by(|a, b| b.size.width.0.total_cmp(&a.size.width.0));
            // Rounded rectangles emit a quad for each clip region.
            bars.dedup();
            let [track, fill, ..] = bars.as_slice() else {
                panic!("expected a progress track and its segment: {bars:?}")
            };
            (
                (fill.left().0 - track.left().0) / track.size.width.0,
                fill.size.width.0 / track.size.width.0,
            )
        })
    }
    for (reduced, fraction) in [(false, None), (true, None), (false, Some(0.6))] {
        let mut app = installed(1);
        app.settings.reduce_motion = reduced;
        app.page_changed -= std::time::Duration::from_secs(1);
        app.busy = true;
        app.writing = true;
        app.progress.label = "Installing package".into();
        app.progress.fraction = fraction;
        let mut f = Fixture::new(app, [940., 640.]);
        let start = segment(&mut f);
        f.cx.executor()
            .advance_clock(std::time::Duration::from_millis(250));
        let end = segment(&mut f);
        if let Some(value) = fraction {
            assert_eq!(start, end);
            assert!(
                start.0.abs() < 0.01 && (start.1 - value as f32).abs() < 0.01,
                "{start:?}"
            );
        } else if reduced {
            assert_eq!(start, end);
            assert!((start.0 + start.1 / 2. - 0.5).abs() < 0.01, "{start:?}");
        } else {
            assert!(end.0 > start.0 + 0.1, "{start:?} to {end:?}");
        }
    }
}

#[test]
fn keyboard_navigation_survives_a_list_leaving_the_window() {
    let mut f = Fixture::new(installed(8), [480., 760.]);
    f.cx.simulate_keystrokes("ctrl-l home space");
    f.draw();
    f.root
        .read_with(&f.cx, |view, _| assert!(view.app.page_open))
        .expect("open package");
    f.cx.simulate_keystrokes("escape");
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert!(!view.app.page_open);
            assert!(view.list_focus.is_focused(window));
        })
        .expect("back to list");
    f.cx.simulate_keystrokes("ctrl-5");
    f.draw();
    f.cx.simulate_keystrokes("ctrl-2");
    f.draw();
    f.root
        .read_with(&f.cx, |view, _| assert_eq!(view.app.page, Page::Installed))
        .expect("leave settings");
    f.cx.simulate_keystrokes("ctrl-f tab");
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert!(view.list_focus.is_focused(window));
        })
        .expect("list is in the tab order");
}

#[test]
fn a_refresh_preserves_the_scroll_position_without_a_selection() {
    let mut f = Fixture::new(installed(100), [880., 620.]);
    f.root
        .update(&mut f.cx, |view, _, cx| {
            view.list.scroll_to(gpui::ListOffset {
                item_ix: 50,
                offset_in_item: px(9.),
            });
            cx.notify();
        })
        .expect("scroll halfway");
    f.draw();
    let top = f
        .root
        .update(&mut f.cx, |view, _, cx| {
            let top = view.list.logical_scroll_top();
            assert_eq!(top.item_ix, 50);
            assert!(view.app.selected.is_none());
            let mut extra = view.app.rows[0].clone();
            extra.name = "zzzz".into();
            view.app.rows.push(extra);
            view.app.invalidate();
            cx.notify();
            top
        })
        .expect("add package");
    f.draw();
    f.root
        .read_with(&f.cx, |view, _| {
            assert_eq!(view.list.item_count(), 101);
            let after = view.list.logical_scroll_top();
            assert_eq!(after.item_ix, top.item_ix);
            assert_eq!(after.offset_in_item, top.offset_in_item);
        })
        .expect("preserve scroll");
}

fn focused_control(f: &mut Fixture, key: &str, expected: &str) -> String {
    capture(f)
        .into_iter()
        .find(|line| line.ends_with(" focused"))
        .unwrap_or_else(|| panic!("{key}: expected {expected}, focus left the controls"))
}

fn release(f: &mut Fixture, key: &'static str) {
    f.cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).expect("activation key"),
    });
    f.draw();
}

#[test]
fn both_cancel_buttons_have_their_own_focus_while_opening_a_link() {
    let mut app = app_with(Page::Search, Style::Modern, Appearance::Dark, json!([]));
    app.busy = true;
    app.opening = true;
    let mut f = Fixture::new(app, [960., 680.]);
    let cancel = |s: &str| s.contains(r#""label":"Cancel""#);
    assert_eq!(capture(&mut f).iter().filter(|s| cancel(s)).count(), 2);
    // Moving back from search goes through All sources and Activity.
    // Moving forward from search goes straight to the inline action.
    for (keys, tip) in [
        (
            "shift-tab shift-tab shift-tab",
            "Cancel reading package data",
        ),
        ("ctrl-f tab", "Cancel opening the file or link"),
    ] {
        f.cx.simulate_keystrokes(keys);
        f.draw();
        let focused = focused_control(&mut f, keys, tip);
        assert!(cancel(&focused) && focused.contains(tip), "{focused}");
    }
    f.cx.simulate_keystrokes("space");
    release(&mut f, "space");
    f.root
        .read_with(&f.cx, |view, _| assert!(!view.app.opening))
        .expect("opening canceled");
    // The focused inline button has disappeared. The next shortcut still
    // needs to reach the window.
    f.cx.simulate_keystrokes("ctrl-5");
    f.root
        .read_with(&f.cx, |view, _| assert_eq!(view.app.page, Page::Settings))
        .expect("settings after cancellation");
}

#[test]
fn reverse_tab_wraps_to_the_last_enabled_control_and_enter_respects_focus() {
    let mut app = installed(4);
    app.ui.open_dialog = true;
    app.ui.open_link = "https://example.invalid/app.flatpakref".into();
    let mut f = Fixture::new(app, [900., 670.]);
    for (key, expected) in [
        ("shift-tab", "Close"),
        ("shift-tab", "Preview link"),
        ("tab", "Close"),
        ("tab", "Paste an HTTPS link"),
        ("tab", "Choose file…"),
        ("shift-tab", "Paste an HTTPS link"),
        ("shift-tab", "Close"),
    ] {
        f.cx.simulate_keystrokes(key);
        f.draw();
        let got = focused_control(&mut f, key, expected);
        assert!(
            got.contains(expected),
            "{key}: expected {expected}, got {got}"
        );
    }
    // GPUI clicks a focused button on release. simulate_keystrokes sends
    // the press only, which must not submit the link behind Close.
    f.cx.simulate_keystrokes("enter");
    f.root
        .read_with(&f.cx, |view, _| {
            assert!(view.app.ui.open_dialog && !view.app.opening)
        })
        .expect("wait for key release");
    release(&mut f, "enter");
    f.root
        .read_with(&f.cx, |view, _| {
            assert!(!view.app.ui.open_dialog);
            assert!(!view.app.opening);
            assert!(view.app.opened.is_none());
        })
        .expect("close instead of previewing");
}

#[test]
fn a_modal_rejects_a_late_focus_request_for_a_package() {
    let mut app = installed(4);
    app.ui.open_dialog = true;
    let mut f = Fixture::new(app, [900., 670.]);
    // Simulate a late accessibility focus request from the previous frame.
    f.root
        .update(&mut f.cx, |view, window, cx| {
            view.list_focus.focus(window, cx);
        })
        .expect("external focus request");
    f.cx.simulate_keystrokes("down space");
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, cx| {
            assert!(view.modal_focus.contains_focused(window, cx));
            assert!(view.app.selected.is_none() && !view.app.page_open);
        })
        .expect("no package action");
    f.cx.simulate_keystrokes("escape");
    f.draw();
    f.root
        .read_with(&f.cx, |view, _| assert!(view.modal.is_none()))
        .expect("dismiss");
}

#[test]
fn confirmation_details_scroll_by_keyboard_and_copy_exact_text() {
    let mut app = installed(1);
    let items = (0..100)
        .map(|index| json!({"title":format!("Package {index}"), "preview": format!("/cache/package-{index}")}))
        .collect::<Vec<_>>();
    app.confirmation = Some(
        serde_json::from_value(json!({
            "action":"clean", "body":"Clean these packages?", "items":items,
            "details":"Output from the dry run"
        }))
        .expect("cleanup review"),
    );
    app.confirm_open = true;
    let mut f = Fixture::new(app, [900., 720.]);
    let show = f.cx.debug_bounds("Show details").expect("collapsed review");
    f.cx.simulate_click(show.center(), Modifiers::default());
    f.draw();
    assert!(f.cx.debug_bounds("Hide details").is_some());
    assert!(focused_control(&mut f, "click", "Hide details").contains("Hide details"));
    for (key, first, last) in [("pagedown", 1, 15), ("end", 85, 100), ("home", 0, 0)] {
        f.cx.simulate_keystrokes(key);
        f.draw();
        f.root
            .read_with(&f.cx, |view, _| {
                let at = view.confirmation_list.logical_scroll_top().item_ix;
                assert!((first..=last).contains(&at), "{key}: first item was {at}");
                assert!(view.app.confirm_open);
            })
            .expect("scroll details");
    }
    for (key, text) in [
        ("home", "/cache/package-0"),
        ("end", "Output from the dry run"),
    ] {
        f.cx.simulate_keystrokes(key);
        f.draw();
        let row = f.cx.debug_bounds(text).expect("selectable command output");
        f.cx.simulate_click(row.center(), Modifiers::default());
        f.cx.simulate_keystrokes("ctrl-a ctrl-c");
        f.cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some(text)
            )
        });
    }
}
