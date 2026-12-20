//! Keyboard routing at the root of the window.
use super::{app_with, installed, Appearance, Field, Fixture, Focusable, Page, Style, TextSize};
use crate::{app::WindowRequest, model::Column};
use gpui::{point, px, KeyDownEvent, Keystroke, Modifiers, PlatformInput};
use serde_json::json;
use std::collections::HashSet;

const SIZE: [f32; 2] = [1100., 700.];

// A key can leave the UI unchanged either because we consumed it or because
// the focused control may still handle it. Check both parts of GPUI's reply.
#[track_caller]
fn press(f: &mut Fixture, key: &str, consumed: bool) {
    let result = f.cx.update(|window, cx| {
        let keystroke = Keystroke::parse_with_os(key, cx.platform_info().os).expect("shortcut");
        window.dispatch_event(
            PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }),
            cx,
        )
    });
    assert_eq!(result.default_prevented, consumed, "{key}");
    assert_eq!(result.propagate, !consumed, "{key}");
    f.draw();
}

#[track_caller]
fn assert_field(f: &mut Fixture, field: Field) {
    f.root
        .update(&mut f.cx, |view, window, cx| {
            assert!(view.inputs[&field].focus_handle(cx).is_focused(window));
        })
        .expect("field focus");
}

#[test]
fn settings_never_asks_to_focus_the_package_list() {
    let mut app = installed(1);
    app.ui.focus_list = false;
    super::super::navigate(&mut app, Page::Settings);
    assert_eq!(app.page, Page::Settings);
    assert!(!app.ui.focus_list && !app.ui.focus_search);
}

#[test]
fn the_mac_window_leaves_option_left_to_the_editor_and_handles_command_back_and_close() {
    let mut app = installed(3);
    app.settings.background_mode = false;
    let mut f = Fixture::new(app, SIZE);
    f.keys("ctrl-l home space ctrl-f");
    assert_field(&mut f, Field::Filter);
    f.root
        .update(&mut f.cx, |view, window, cx| {
            for (key, handled, details, request) in [
                ("alt-left", false, true, WindowRequest::None),
                ("secondary-[", true, false, WindowRequest::None),
                ("secondary-w", true, false, WindowRequest::Quit),
            ] {
                let event = KeyDownEvent {
                    keystroke: Keystroke::parse_with_os(key, cx.platform_info().os)
                        .expect("shortcut"),
                    is_held: false,
                    prefer_character_input: false,
                };
                assert_eq!(view.shortcut(true, &event, window, cx), handled, "{key}");
                assert_eq!(view.app.page_open, details, "{key}");
                assert_eq!(view.app.window_request, request, "{key}");
            }
        })
        .expect("running window");
}

#[test]
fn finding_from_settings_starts_a_search_and_return_submits_without_waiting() {
    let mut f = Fixture::new(installed(2), SIZE);
    f.keys("ctrl-,");
    f.draw();
    assert_eq!(f.read_app(|app| app.page), Page::Settings);
    press(&mut f, "secondary-r", false);
    f.keys("ctrl-f");
    f.draw();
    assert_eq!(f.read_app(|app| app.page), Page::Search);
    assert_field(&mut f, Field::Search);
    press(&mut f, "secondary-l", false);
    assert_field(&mut f, Field::Search);

    f.cx.simulate_input("tool");
    f.read_app(|app| {
        assert!(app.search_due.is_some());
        assert!(app.result_query.is_empty());
    });
    f.change_app(|app| app.sort = Some((Column::Name, false)));
    press(&mut f, "enter", true);
    f.read_app(|app| {
        assert!(app.search_due.is_none());
        assert_eq!(app.result_query, "tool");
        assert!(app.sort.is_none());
    });
    press(&mut f, "escape", true);
    f.read_app(|app| {
        assert!(app.query.is_empty() && app.result_query.is_empty());
        assert!(app.items.is_empty());
    });
    press(&mut f, "escape", true);
    assert_field(&mut f, Field::Search);
}

#[test]
fn escape_only_clears_the_query_on_search_without_modifiers() {
    let mut f = Fixture::new(installed(1), SIZE);
    press(&mut f, "secondary-1", true);
    f.cx.simulate_input("tool");
    for key in ["secondary-escape", "alt-escape", "shift-escape"] {
        press(&mut f, key, false);
        assert!(f.read_app(|app| app.query == "tool"));
    }
    press(&mut f, "secondary-2", true);
    press(&mut f, "secondary-f", true);
    assert_field(&mut f, Field::Filter);
    press(&mut f, "escape", true);
    press(&mut f, "secondary-1", true);
    assert_field(&mut f, Field::Search);
    assert!(f.read_app(|app| app.query == "tool"));
    press(&mut f, "escape", true);
    assert!(f.read_app(|app| app.query.is_empty()));
}

#[test]
fn find_on_updates_and_clean_focuses_the_source_picker() {
    for page in [Page::Updates, Page::Clean] {
        let mut app = app_with(page, Style::Modern, Appearance::Dark, json!([]));
        app.ui.picker_search = "old filter".into();
        let mut f = Fixture::new(app, SIZE);
        f.keys("ctrl-f");
        f.draw();
        assert_field(&mut f, Field::Picker);
        f.read_app(|app| {
            assert_eq!(app.page, page);
            assert!(app.ui.picker_open && app.ui.picker_search.is_empty());
        });
    }
}

#[test]
fn return_with_no_filter_results_never_inserts_a_line_break() {
    let mut f = Fixture::new(installed(3), SIZE);
    f.keys("ctrl-f");
    f.cx.simulate_input("missing");
    press(&mut f, "enter", true);
    assert_field(&mut f, Field::Filter);
    assert_eq!(f.read_app(|app| app.filter.clone()), "missing");
    press(&mut f, "secondary-l", false);
    assert_field(&mut f, Field::Filter);
    press(&mut f, "down", false);
    press(&mut f, "escape", true);
    assert!(f.read_app(|app| app.filter == "missing" && app.selected.is_none()));
    assert_field(&mut f, Field::Filter);
}

#[test]
fn a_field_can_move_the_selection_from_the_last_result_to_the_first() {
    for (page, field, key) in [
        (Page::Installed, Field::Filter, "down"),
        (Page::Installed, Field::Filter, "enter"),
        (Page::Search, Field::Search, "down"),
    ] {
        let mut app = installed(60);
        app.page = page;
        app.query = "tool".into();
        app.result_query = app.query.clone();
        app.invalidate();
        let mut f = Fixture::new(app, SIZE);
        f.change_app(|app| {
            app.choose(59, false);
            app.ui.reveal_selection = true;
        });
        f.keys("ctrl-f");
        f.draw();
        assert_field(&mut f, field);
        f.root
            .read_with(&f.cx, |view, _| {
                assert!(!view.app.ui.keyboard_nav);
                assert!(view.list.logical_scroll_top().item_ix > 0);
            })
            .expect("last result selected without the keyboard");
        assert_eq!(f.read_app(|app| app.selected_index()), Some(59));
        press(&mut f, "f8", false);
        assert_field(&mut f, field);
        press(&mut f, key, true);
        f.root
            .update(&mut f.cx, |view, window, _| {
                assert!(view.list_focus.is_focused(window));
                assert!(view.app.ui.keyboard_nav);
                assert_eq!(view.app.selected_index(), Some(0));
                assert!(!view.app.page_open);
                assert_eq!(view.list.logical_scroll_top().item_ix, 0);
            })
            .expect("focus and reveal the first result");
    }
}

#[test]
fn list_activation_needs_a_selection_and_escape_deselects_before_clearing_search() {
    let mut app = installed(3);
    app.page = Page::Search;
    app.query = "tool".into();
    app.result_query = app.query.clone();
    app.invalidate();
    let mut f = Fixture::new(app, SIZE);
    f.keys("ctrl-l");
    for key in ["space", "enter"] {
        press(&mut f, key, true);
        f.read_app(|app| {
            assert!(app.active_rows.is_empty() && app.selected.is_none() && !app.page_open);
        });
    }
    press(&mut f, "f8", false);
    for (key, index) in [("down", 0), ("down", 1), ("pagedown", 2), ("up", 1)] {
        press(&mut f, key, true);
        assert_eq!(f.read_app(|app| app.selected_index()), Some(index));
    }
    press(&mut f, "enter", true);
    f.read_app(|app| {
        assert!(!app.page_open);
        assert_eq!(app.active_rows, HashSet::from([app.rows[1].identity()]));
    });
    press(&mut f, "escape", true);
    f.read_app(|app| {
        assert!(app.selected.is_none());
        assert_eq!(app.query, "tool");
    });
    press(&mut f, "escape", true);
    assert!(f.read_app(|app| app.query.is_empty()));
}

#[test]
fn reading_blocks_package_shortcuts_but_writing_allows_queueing() {
    for key in [
        "secondary-i",
        "secondary-d",
        "secondary-u",
        "secondary-shift-u",
    ] {
        let mut app = app_with(
            Page::Updates,
            Style::Modern,
            Appearance::Dark,
            json!([
                {"kind":"package","name":"alpha","source":"apt","installed":"1","candidate":"2","update":"available"},
                {"kind":"package","name":"beta","source":"apt","installed":"1","candidate":"2","update":"available"},
                {"kind":"package","name":"held","source":"apt","installed":"1","candidate":"2","update":"kept_back"}
            ]),
        );
        app.unchecked.insert(app.rows[0].identity());
        let mut f = Fixture::new(app, SIZE);
        f.keys("ctrl-l home");
        f.change_app(|app| {
            app.ctl.set_busy(true);
            app.react();
        });
        press(&mut f, key, false);
        assert!(f.read_app(|app| app.active_rows.is_empty()));
        f.change_app(|app| {
            app.ctl.set_writing(true);
            app.react();
        });
        press(&mut f, key, true);
        let target = usize::from(key == "secondary-shift-u");
        f.read_app(|app| {
            assert_eq!(
                app.active_rows,
                HashSet::from([app.rows[target].identity()]),
                "{key}"
            );
        });
    }
}

#[test]
fn remove_needs_an_installed_row_and_update_all_needs_the_updates_page() {
    let mut app = installed(2);
    app.page = Page::Search;
    app.rows[0].installed = None;
    app.rows[0].candidate = Some("1".into());
    app.invalidate();
    let mut f = Fixture::new(app, SIZE);
    f.keys("ctrl-l");
    press(&mut f, "secondary-d", false);
    f.keys("home");
    press(&mut f, "secondary-d", false);
    press(&mut f, "secondary-shift-u", false);
    assert!(f.read_app(|app| app.active_rows.is_empty()));
    press(&mut f, "secondary-i", true);
    f.read_app(|app| assert_eq!(app.active_rows, HashSet::from([app.rows[0].identity()])));
    f.change_app(|app| app.active_rows.clear());
    f.keys("end");
    press(&mut f, "secondary-d", true);
    f.read_app(|app| assert_eq!(app.active_rows, HashSet::from([app.rows[1].identity()])));
}

#[test]
fn refresh_keeps_the_open_package_while_the_controller_reads() {
    let mut f = Fixture::new(installed(3), SIZE);
    f.keys("ctrl-l end space");
    press(&mut f, "secondary-r", true);
    f.read_app(|app| {
        assert!(app.busy && app.page_open);
        assert_eq!(app.selected_index(), Some(2));
        assert_eq!(app.shown_rows()[2].title(), "tool-0002");
    });
}

#[test]
fn modified_shortcuts_do_not_cycle_focus_or_quit_the_app() {
    let mut f = Fixture::new(installed(1), SIZE);
    f.keys("ctrl-f");
    for key in [
        "secondary-tab",
        "alt-tab",
        "secondary-shift-q",
        "secondary-alt-q",
    ] {
        press(&mut f, key, false);
        assert_field(&mut f, Field::Filter);
        assert_eq!(f.read_app(|app| app.window_request), WindowRequest::None);
    }
    press(&mut f, "secondary-q", true);
    f.read_app(|app| {
        assert!(app.force_quit);
        assert_eq!(app.window_request, WindowRequest::Quit);
    });
}

#[test]
fn shutdown_consumes_keys_on_the_last_interactive_frame() {
    for key in ["secondary-5", "f8"] {
        let mut f = Fixture::new(installed(1), SIZE);
        // Switching to keyboard input dirties the window. GPUI redraws dirty
        // windows before dispatch, so settle that change before quitting.
        press(&mut f, "f8", false);
        f.cx.update(|window, cx| window.draw(cx).clear(cx));
        f.root
            .update(&mut f.cx, |view, _, _| view.app.quit())
            .expect("quit before the next frame");
        press(&mut f, key, true);
        assert_eq!(f.read_app(|app| app.page), Page::Installed);
        assert!(f.aria("Status", "Closing PkgDeck…").is_some());
    }
}

#[test]
fn close_window_shortcut_is_specific_to_macos_and_does_not_force_quit() {
    let mut app = installed(1);
    app.settings.background_mode = false;
    let mut f = Fixture::new(app, SIZE);
    f.keys("ctrl-f");
    for key in ["secondary-shift-w", "secondary-alt-w"] {
        press(&mut f, key, false);
        assert_field(&mut f, Field::Filter);
    }
    f.change_app(|app| app.ui.open_dialog = true);
    press(&mut f, "secondary-w", false);
    assert!(f.read_app(|app| app.ui.open_dialog && app.window_request == WindowRequest::None));
    press(&mut f, "escape", true);
    let mac = cfg!(target_os = "macos");
    press(&mut f, "secondary-w", mac);
    f.read_app(|app| {
        assert!(!app.force_quit);
        assert_eq!(
            app.window_request,
            if mac {
                WindowRequest::Quit
            } else {
                WindowRequest::None
            }
        );
    });
}

#[test]
fn output_scrolling_scales_the_line_page_and_visible_height_together() {
    const LOG: &str =
        "01\n02\n03\n04\n05\n06\n07\n08\n09\n10\n11\n12\n13\n14\n15\n16\n17\n18\n19\n20";
    for size in [
        TextSize::Small,
        TextSize::Normal,
        TextSize::Large,
        TextSize::Larger,
    ] {
        let mut app = installed(1);
        app.settings.text_size = size;
        let notice = json!({"kind":"error","title":"Failed","urgent":true,"output":LOG});
        app.ctl.set_notice(notice.to_string());
        app.react();
        let mut f = Fixture::new(app, SIZE);
        f.click("Show details");
        let log = f.control(LOG);
        f.cx.simulate_click(
            point(log.left() + px(4.), log.top() + px(5.)),
            Modifiers::default(),
        );
        f.draw();
        let top = f.control(LOG).top();
        let line = px(17. * size.zoom());
        let page = px(162. * size.zoom() * 0.9);
        for (key, consumed, distance) in [
            ("secondary-end", false, px(0.)),
            ("alt-down", false, px(0.)),
            ("down", true, line),
            ("pagedown", true, line + page),
            ("up", true, page),
            ("pageup", true, px(0.)),
        ] {
            press(&mut f, key, consumed);
            assert!(
                (top - f.control(LOG).top() - distance).abs() <= px(1.),
                "{size:?}, {key}"
            );
        }
        press(&mut f, "end", true);
        // The 162px pane reserves 10px above and below the text.
        let visible = f.control(LOG).bottom() - top;
        assert!(
            (visible - px(142. * size.zoom())).abs() <= px(2.),
            "{size:?}"
        );
        press(&mut f, "home", true);
        assert_eq!(f.control(LOG).top(), top);
    }
}

#[test]
fn tab_reveals_the_start_of_a_tall_preview_inside_a_shorter_dialog() {
    let mut app = installed(1);
    app.settings.text_size = TextSize::Larger;
    app.confirmation = Some(
        serde_json::from_value(json!({
            "action":"Clean caches?", "summary":"Review\n".repeat(18),
            "items":[{"title":"Package", "preview":"Output\n".repeat(32)},
                     {"title":"Second"}, {"title":"Third"}, {"title":"Fourth"}]
        }))
        .expect("review"),
    );
    app.confirm_open = true;
    let mut f = Fixture::new(app, [360., 400.]);
    let (body, list) = f
        .root
        .read_with(&f.cx, |view, _| {
            (view.modal_scroll.clone(), view.confirmation_list.clone())
        })
        .expect("nested review");
    assert!(list.viewport_bounds().size.height > body.bounds().size.height);
    for _ in 0..3 {
        press(&mut f, "tab", true); // Close, Hide details, preview
    }
    // The list has moved the preview up to its own top. The enclosing
    // dialog must reveal that new position, not scroll past the first line.
    assert!(list.scroll_px_offset_for_scrollbar().y < px(0.));
    assert!(body.offset().y < px(0.));
    assert!((list.viewport_bounds().top() - body.bounds().top()).abs() <= px(1.));
}

#[test]
fn tab_and_escape_still_work_after_a_late_focus_request_behind_a_dialog() {
    let mut app = installed(2);
    app.ui.open_dialog = true;
    let mut f = Fixture::new(app, SIZE);
    for key in ["tab", "escape"] {
        f.root
            .update(&mut f.cx, |view, window, cx| {
                view.list_focus.focus(window, cx)
            })
            .expect("late focus request");
        press(&mut f, key, true);
        if key == "tab" {
            f.root
                .update(&mut f.cx, |view, window, cx| {
                    assert!(view.modal_focus.contains_focused(window, cx));
                    assert!(!view.modal_focus.is_focused(window));
                })
                .expect("tab reaches a dialog control");
        }
    }
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert!(view.modal.is_none());
            assert!(view.focus.is_focused(window));
        })
        .expect("return to the page");
}

#[test]
fn back_shortcuts_only_leave_details_with_the_platform_modifiers() {
    let mut f = Fixture::new(installed(3), SIZE);
    f.keys("ctrl-l home space");
    for key in ["alt-shift-left", "alt-right", "left", "["] {
        press(&mut f, key, false);
        assert!(f.read_app(|app| app.page_open));
    }
    let mac = cfg!(target_os = "macos");
    press(&mut f, "secondary-[", mac);
    assert_eq!(f.read_app(|app| app.page_open), !mac);
    if mac {
        f.keys("space");
    } else {
        press(&mut f, "secondary-f", true);
        assert_field(&mut f, Field::Filter);
    }
    press(&mut f, "alt-left", true);
    f.read_app(|app| {
        assert!(!app.page_open);
        assert_eq!(app.selected_index(), Some(0));
    });
}

#[cfg(target_os = "macos")]
#[test]
fn option_left_in_the_filter_moves_one_word_instead_of_closing_details() {
    let mut f = Fixture::new(installed(3), SIZE);
    f.keys("ctrl-l home space ctrl-f");
    f.cx.simulate_input("tool");
    // Command-Option-Left has no editor binding, so it also reaches the
    // window's raw key listener. Neither combination should navigate back.
    press(&mut f, "secondary-alt-left", false);
    f.keys("alt-left");
    f.cx.simulate_input("x");
    f.read_app(|app| {
        assert_eq!(app.filter, "xtool");
        assert!(app.page_open);
    });
}

#[test]
fn leaving_a_file_preview_restores_list_focus_even_without_a_selected_package() {
    let mut f = Fixture::new(installed(2), SIZE);
    for key in ["alt-left", "escape"] {
        f.change_app(|app| {
            app.ctl.set_opened(
                json!({
                    "package":{"kind":"package","source":"apt","name":"preview","candidate":"1"},
                    "action":"Install","description":"Package preview"
                })
                .to_string(),
            );
            app.react();
            app.ui.focus_list = true;
        });
        f.root
            .update(&mut f.cx, |view, window, _| {
                assert!(view.app.opened.is_some());
                assert!(!view.list_visible() && !view.list_focus.is_focused(window));
            })
            .expect("the hidden list must not take focus");
        press(&mut f, key, true);
        f.root
            .update(&mut f.cx, |view, window, _| {
                assert!(view.app.opened.is_none() && view.app.ctl.opened().is_empty());
                assert!(view.app.selected.is_none());
                assert!(view.list_focus.is_focused(window));
            })
            .expect("return from preview");
    }
}

#[test]
fn focus_without_a_surviving_ancestor_returns_to_the_root() {
    let mut f = Fixture::new(installed(2), SIZE);
    // A late accessibility request may refer to a handle that still lives
    // even though no element in the current frame tracks it.
    let stale = f.cx.update(|window, cx| {
        let handle = cx.focus_handle();
        handle.focus(window, cx);
        handle
    });
    f.draw();
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert!(!stale.is_focused(window));
            assert!(view.focus.is_focused(window));
        })
        .expect("fallback after focus loss");
    f.keys("ctrl-f");
    f.draw();
    assert_field(&mut f, Field::Filter);
}

#[test]
fn the_picker_keeps_focus_until_the_first_source_check_provides_a_tab_stop() {
    let mut app = installed(1);
    let catalog = std::mem::take(&mut app.catalog);
    app.ui.picker_open = true;
    app.ui.picker_focus = true;
    let mut f = Fixture::new(app, SIZE);
    assert!(f.aria("Label", "Checking sources…").is_some());
    for key in ["tab", "shift-tab"] {
        press(&mut f, key, true);
        f.root
            .update(&mut f.cx, |view, window, _| {
                assert!(view.modal_focus.is_focused(window));
                assert!(!view.inputs.contains_key(&Field::Picker));
            })
            .expect("no page control should receive focus");
    }
    f.change_app(|app| app.catalog = catalog);
    assert_field(&mut f, Field::Picker);
}

#[test]
fn only_a_visible_window_exposes_minimize_and_maximize() {
    use crate::ui::{CloseWindow, MaximizeWindow, MinimizeWindow};

    let mut app = installed(1);
    app.settings.background_mode = false;
    let mut f = Fixture::new(app, SIZE);
    for visible in [false, true, false] {
        f.change_app(|app| app.window_visible = visible);
        f.cx.update(|window, cx| {
            assert_eq!(window.is_action_available(&MinimizeWindow, cx), visible);
            assert_eq!(window.is_action_available(&MaximizeWindow, cx), visible);
            assert!(window.is_action_available(&CloseWindow, cx));
        });
    }
    f.cx.dispatch_action(CloseWindow);
    assert_eq!(f.read_app(|app| app.window_request), WindowRequest::Quit);
}

fn updates() -> crate::App {
    app_with(
        Page::Updates,
        Style::Modern,
        Appearance::Dark,
        json!([
            {"kind":"package","name":"demo","source":"flatpak","scope":"user","installed":"1","candidate":"2","update":"available"},
            {"kind":"package","name":"other","source":"apt","installed":"1","candidate":"2","update":"available"}
        ]),
    )
}

fn pending_update() -> Fixture {
    let mut f = Fixture::new(updates(), SIZE);
    f.keys("ctrl-l home space ctrl-u");
    f.change_app(|app| {
        app.ctl
            .set_confirmation_data(json!({"action":"Update demo?"}).to_string());
        app.ctl.set_confirmation("Update demo?");
        app.react();
        assert!(app.review_on_page && app.page_open);
    });
    f
}

#[test]
fn holding_update_does_not_allow_a_shortcut_to_switch_to_remove() {
    let mut f = pending_update();
    let at = f.control("Update").center();
    f.cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
    f.cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    let id = f.read_app(|app| app.ui.confirmation_id);
    for key in [
        "secondary-d",
        "secondary-u",
        "secondary-shift-u",
        "secondary-i",
    ] {
        press(&mut f, key, false);
        assert_eq!(f.read_app(|app| app.ui.confirmation_id), id);
        assert!(f.control("Update").contains(&at), "{key}");
    }
    // Moving back over the button switches GPUI from keyboard to mouse mode.
    let release = f.control("Update").center();
    f.cx.simulate_mouse_move(release, gpui::MouseButton::Left, gpui::Modifiers::default());
    f.cx.simulate_mouse_up(release, gpui::MouseButton::Left, gpui::Modifiers::default());
    f.draw();
    f.read_app(|app| {
        assert!(!app.review_on_page);
        assert_eq!(app.active_rows, HashSet::from([app.rows[0].identity()]));
    });
}

#[test]
fn a_press_belongs_only_to_the_review_that_received_it() {
    for inline in [true, false] {
        for redraw in [false, true] {
            let mut f = pending_update();
            if !inline {
                f.change_app(|app| {
                    app.confirm_open = true;
                    app.review_on_page = false;
                    app.review_on = crate::app::ReviewOn::Dialog;
                });
            }
            let at = f.control("Update").center();
            f.cx.simulate_mouse_move(at, None, gpui::Modifiers::default());
            f.cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
            f.root
                .update(&mut f.cx, |view, _, _| {
                    let app = &mut view.app;
                    app.ctl
                        .set_confirmation_data(json!({"action":"Remove demo?"}).to_string());
                    app.ctl.set_confirmation("Remove demo?");
                    app.react();
                })
                .expect("replace the review before releasing Update");
            if redraw {
                f.draw();
            }
            f.cx.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::default());
            f.draw();
            f.read_app(|app| {
                assert_eq!(
                    app.confirmation_text(),
                    "Remove demo?",
                    "inline {inline}, redraw {redraw}"
                );
                assert_eq!((app.review_on_page, app.confirm_open), (inline, !inline));
            });
            f.click("Remove");
            assert!(f.read_app(|app| app.confirmation.is_none()));
        }
    }
}

#[test]
fn selected_row_cannot_hide_a_pending_review() {
    let mut f = pending_update();
    f.click("demo");
    assert!(f.read_app(|app| app.review_on_page && app.page_open));
    f.click("Cancel");
    f.click("demo");
    assert!(f.read_app(|app| !app.review_on_page && !app.page_open));
}

#[test]
fn file_previews_do_not_act_on_the_hidden_selection_or_update_batch() {
    let mut f = Fixture::new(updates(), SIZE);
    f.keys("ctrl-l home");
    f.change_app(|app| {
        app.ctl.set_opened(
            json!({
                "package":{"kind":"package","source":"apt","name":"preview","candidate":"1"},
                "action":"Install","description":"File preview"
            })
            .to_string(),
        );
        app.react();
        assert!(app.selected.is_some() && app.opened.is_some());
    });
    for key in [
        "secondary-d",
        "secondary-u",
        "secondary-shift-u",
        "secondary-i",
    ] {
        press(&mut f, key, false);
        assert!(f.read_app(|app| app.active_rows.is_empty()));
    }
    f.keys("escape ctrl-d");
    assert!(f.read_app(|app| app.active_rows.contains(&app.rows[0].identity())));
}

#[test]
fn narrow_cleanup_requires_activation_and_back_returns_to_the_list() {
    let app = app_with(
        Page::Clean,
        Style::Modern,
        Appearance::Dark,
        json!([
            {"kind":"cleanup","source":"apt","name":"downloads","cleanup_key":"downloads","summary":"Old archives"},
            {"kind":"cleanup","source":"apt","name":"orphans","cleanup_key":"orphans","cleanup_kind":"orphan_dependencies"}
        ]),
    );
    let mut f = Fixture::new(app, [480., 760.]);
    f.keys("ctrl-l down down");
    f.root
        .update(&mut f.cx, |view, window, _| {
            assert_eq!(view.app.selected_index(), Some(1));
            assert!(view.list_visible() && view.list_focus.is_focused(window));
        })
        .expect("move to the second task without entering details");
    for key in ["alt-left", "escape"] {
        f.keys("space");
        assert!(f.read_app(|app| app.page_open));
        press(&mut f, key, true);
        f.root
            .update(&mut f.cx, |view, window, _| {
                assert!(view.app.selected.is_none() && !view.app.page_open);
                assert!(view.list_visible() && view.list_focus.is_focused(window));
            })
            .expect("return to cleanup tasks");
        f.keys("home");
    }
}

#[test]
fn row_and_batch_actions_cannot_replace_an_inline_review() {
    let mut f = pending_update();
    f.change_app(|app| {
        let original = app.active_rows.clone();
        let target = app.review_on.clone();
        assert!(!app.can_act());
        app.run_row_action(1);
        app.upgrade_updates();
        app.clean_selected();
        app.propose("upgrade-all");
        assert_eq!(app.active_rows, original);
        assert_eq!(app.review_on, target);
        assert!(app.review_on_page && !app.confirm_open);
    });
}

#[cfg(target_os = "macos")]
#[test]
fn command_m_is_bound_to_the_visible_window_minimize_action() {
    use crate::ui::MinimizeWindow;
    let mut f = Fixture::new(installed(1), SIZE);
    f.change_app(|app| app.window_visible = true);
    f.cx.update(|window, _| {
        let binding = window
            .highest_precedence_binding_for_action(&MinimizeWindow)
            .expect("Cmd+M");
        let expected = gpui::KeyBinding::new("cmd-m", MinimizeWindow, None);
        assert_eq!(binding.keystrokes(), expected.keystrokes());
    });
}

fn similar_projects() -> crate::App {
    app_with(
        Page::Clean,
        Style::Modern,
        Appearance::Dark,
        json!([
            {"kind":"cleanup","name":"demo build files","source":"apt","cleanup_key":"/a/demo","preview":"/a/demo/target"},
            {"kind":"cleanup","name":"demo build files","source":"apt","cleanup_key":"/b/demo","preview":"/b/demo/target"}
        ]),
    )
}

#[test]
fn cleanup_selection_previews_only_when_the_list_can_stay_visible() {
    let mut f = Fixture::new(similar_projects(), [879., 700.]);
    f.keys("ctrl-l end");
    for (width, preview) in [(879., false), (880., true), (879., false)] {
        f.cx.simulate_resize(gpui::size(px(width), px(700.)));
        f.draw();
        assert_eq!(f.cx.debug_bounds("Resize details").is_some(), preview);
        assert!(f.aria("List", "Packages").is_some());
        assert!(f.read_app(|app| app.selected_index() == Some(1) && !app.page_open));
    }
}

#[test]
fn same_title_cleanup_selection_and_action_stay_on_the_second_project() {
    let mut f = Fixture::new(similar_projects(), SIZE);
    f.keys("ctrl-l end space");
    f.read_app(|app| {
        assert_eq!(app.selected_index(), Some(1));
        assert_eq!(
            app.selected_row().expect("a cleanup task").cleanup_key,
            "/b/demo"
        );
        assert_ne!(app.rows[0].identity(), app.rows[1].identity());
    });
    f.change_app(|app| {
        app.rows.swap(0, 1);
        app.invalidate();
        app.refresh_items();
        app.run_page_action();
        assert_eq!(app.selected_item().expect("kept task").raw, 0);
        assert_eq!(
            app.active_rows,
            HashSet::from([crate::model::cleanup_row_key("apt", "/b/demo")])
        );
        assert_eq!(
            app.review_on,
            crate::app::ReviewOn::Page(app.rows[0].identity())
        );
    });
}

#[test]
fn a_cleanup_selection_cannot_invoke_package_shortcuts_after_a_file_preview() {
    let mut f = Fixture::new(similar_projects(), SIZE);
    f.change_app(|app| {
        app.ctl.set_opened(
            json!({
                "package":{"kind":"package","source":"appimage","name":"Tool.AppImage"},
                "action":"Install"
            })
            .to_string(),
        );
        app.react();
    });
    f.keys("escape ctrl-l home");
    assert!(f.read_app(|app| app.opened.is_none() && app.selected_row().is_some()));
    for key in [
        "secondary-i",
        "secondary-u",
        "secondary-d",
        "secondary-shift-u",
    ] {
        press(&mut f, key, false);
        assert!(f.read_app(|app| app.active_rows.is_empty()));
    }
    f.keys("enter");
    assert!(f.read_app(|app| !app.active_rows.is_empty()));
}

#[test]
fn filtering_out_the_reviewed_row_cancels_its_proposal_and_restores_navigation() {
    for duplicates in [false, true] {
        let mut f = Fixture::new(installed(3), SIZE);
        f.keys("ctrl-l home space ctrl-d");
        f.change_app(|app| {
            app.ctl
                .set_confirmation_data(json!({"action":"Remove tool-0000?"}).to_string());
            app.ctl.set_confirmation("Remove tool-0000?");
            app.react();
            assert!(app.review_on_page);
        });
        f.keys("ctrl-f");
        f.cx.simulate_input("tool-");
        f.draw();
        assert!(f.read_app(|app| app.review_on_page));
        if duplicates {
            f.change_app(|app| {
                app.duplicates_only = true;
                app.invalidate();
            });
        } else {
            f.cx.simulate_input("0002");
            f.draw();
        }
        f.read_app(|app| {
            assert!(app.selected_row().is_none());
            assert!(!app.review_on_page && app.confirmation.is_none());
            assert!(app.ctl.confirmation().is_empty() && app.active_rows.is_empty());
        });
        f.keys("ctrl-1");
        assert_eq!(f.read_app(|app| app.page), Page::Search);
    }
}

#[test]
fn screen_reader_focus_tracks_the_selected_package_without_moving_keyboard_focus() {
    let mut f = Fixture::new(installed(100), SIZE);
    f.keys("ctrl-l");
    for (key, title) in [
        ("down", "tool-0000"),
        ("down", "tool-0001"),
        ("pagedown", "tool-0011"),
        ("up", "tool-0010"),
        ("pageup", "tool-0000"),
        ("end", "tool-0099"),
        ("home", "tool-0000"),
    ] {
        f.keys(key);
        f.draw();
        f.cx.update(|window, _| {
            let tree: serde_json::Value =
                serde_json::from_str(&window.debug_a11y_tree_json().expect("active accessibility"))
                    .expect("accessibility tree");
            let focus = tree["gpui_focus"].as_str().expect("list focus");
            assert_eq!(tree["nodes"][focus]["aria"]["label"], "Packages");
            let row = tree["active_descendant_focus"]
                .as_str()
                .expect("selected row announced");
            let node = &tree["nodes"][row]["aria"];
            assert!(
                node["label"]
                    .as_str()
                    .is_some_and(|label| label.contains(title)),
                "{node}"
            );
            assert_eq!(node["selected"], true);
        });
    }
    f.keys("escape");
    f.draw();
    f.cx.update(|window, _| {
        let tree: serde_json::Value =
            serde_json::from_str(&window.debug_a11y_tree_json().expect("accessibility"))
                .expect("tree");
        assert!(tree["active_descendant_focus"].is_null());
    });
}

#[test]
fn refreshing_the_list_preserves_the_open_file_review_without_a_list_selection() {
    let mut f = Fixture::new(installed(3), SIZE);
    f.change_app(|app| {
        app.ctl.set_opened(
            json!({
                "package":{"kind":"package","name":"archive","source":"apt","candidate":"1"},
                "action":"Install","description":"Local file"
            })
            .to_string(),
        );
        app.react();
        app.run_page_action();
        app.ctl
            .set_confirmation_data(json!({"action":"Install archive?","review":true}).to_string());
        app.ctl.set_confirmation("Install archive?");
        app.react();
        assert!(app.review_on_page && app.selected.is_none());
        app.filter = "no such package".into();
        app.invalidate();
        app.refresh_items();
    });
    f.read_app(|app| {
        assert!(app.items.is_empty());
        assert!(app.review_on_page);
        assert_eq!(
            app.confirmation.as_ref().expect("file review").action,
            "Install archive?"
        );
    });
}

fn quit_before_filter_redraw() -> (Fixture, gpui::Entity<crate::ui::input::Input>) {
    let mut f = Fixture::new(installed(1), SIZE);
    f.keys("ctrl-f a b");
    assert_field(&mut f, Field::Filter);
    assert_eq!(f.read_app(|app| app.filter.clone()), "ab");
    f.cx.update(|window, cx| window.draw(cx).clear(cx));
    let field = f
        .root
        .update(&mut f.cx, |view, _, _| {
            view.app.quit();
            view.inputs[&Field::Filter].clone()
        })
        .expect("quit after the last interactive frame");
    (f, field)
}

#[test]
fn a_bound_edit_cannot_change_the_filter_during_shutdown() {
    let (mut f, input) = quit_before_filter_redraw();
    f.keys("backspace");
    assert_eq!(f.read_app(|app| app.filter.clone()), "ab");
    assert_eq!(
        input.read_with(&f.cx, |input, _| input.text().to_owned()),
        "ab"
    );
}

#[test]
fn a_late_input_method_commit_cannot_change_the_filter_during_shutdown() {
    use gpui::EntityInputHandler;
    let (mut f, input) = quit_before_filter_redraw();
    f.cx.update(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "文", window, cx)
        });
    });
    assert_eq!(f.read_app(|app| app.filter.clone()), "ab");
}

#[test]
fn the_list_shortcut_leaves_an_empty_filter_result_focused() {
    let mut f = Fixture::new(installed(1), SIZE);
    f.keys("ctrl-f z z z z");
    f.draw();
    assert!(f.read_app(|app| app.items.is_empty()));
    press(&mut f, "secondary-l", false);
    assert_field(&mut f, Field::Filter);
}
