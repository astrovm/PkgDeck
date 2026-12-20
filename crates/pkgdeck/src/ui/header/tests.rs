//! Interactions between header controls, controller state and available width.
use crate::{
    app::{App, Toast, ToastAction},
    model::{Page, Tone},
    settings::{Appearance, Style},
    ui::scene::{app_with, Fixture},
};
use gpui::{px, size};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

const WIDE: [f32; 2] = [1200., 800.];

fn app(page: Page, rows: Value) -> App {
    app_with(page, Style::Modern, Appearance::Light, rows)
}

fn updates() -> App {
    app(
        Page::Updates,
        json!([
            {"kind":"package","name":"alpha","source":"apt","installed":"1","candidate":"2","update":"available"},
            {"kind":"package","name":"beta","source":"apt","installed":"1","candidate":"2","update":"available"},
            {"kind":"package","name":"kernel","source":"apt","installed":"1","candidate":"2","update":"kept_back"}
        ]),
    )
}

// Use the real sidebar and margins. Check the resulting content width before
// testing a breakpoint so a change to the window layout cannot mask a miss.
fn resize(f: &mut Fixture, window: f32, content: f32) {
    f.cx.simulate_resize(size(px(window), px(720.)));
    f.draw();
    let width = f
        .root
        .read_with(&f.cx, |view, _| view.content_width())
        .expect("content width");
    assert_eq!(width, content);
}

#[test]
fn the_three_header_controls_stack_then_grow_then_show_their_names() {
    let mut f = Fixture::new(updates(), WIDE);
    for (window, content, stacked, height, icons) in [
        (358., 270., true, 36., true),
        (359., 271., false, 30., true),
        (411., 315., false, 30., true),
        (412., 316., false, 36., true),
        (667., 543., false, 36., true),
        (668., 544., false, 36., false),
    ] {
        resize(&mut f, window, content);
        let refresh = f.control("Refresh");
        let activity = f.control("Activity");
        assert_eq!(refresh.top() > px(60.), stacked, "{content}");
        assert_eq!(refresh.size.height, px(height), "{content}");
        assert_eq!(
            refresh.size.width == refresh.size.height,
            icons,
            "{content}"
        );
        assert_eq!(
            activity.left() - refresh.right(),
            px(if height == 30. { 3. } else { 8. })
        );
    }
}

#[test]
fn only_failures_with_visible_results_get_a_header_button() {
    let mut app = updates();
    app.report.failures = serde_json::from_value(json!([
        {"source":"flatpak","kind":"failed","detail":"Remote is offline"}
    ]))
    .expect("failure");
    let mut f = Fixture::new(app, WIDE);
    let name = "Couldn't check Flatpak";
    assert_eq!(
        f.aria("Button", name).expect("warning")["description"],
        "Couldn't check Flatpak. Update all will retry the check."
    );
    for (width, icon) in [(1119., true), (1120., false)] {
        resize(&mut f, width, width - 280.);
        let button = f.control(name);
        assert_eq!(button.size.width == button.size.height, icon);
    }
    f.change_app(|app| {
        app.page = Page::Installed;
        app.invalidate();
    });
    assert_eq!(
        f.aria("Button", name).expect("warning")["description"],
        name
    );
    f.change_app(|app| {
        app.rows.clear();
        app.invalidate();
    });
    assert!(f.aria("Button", name).is_none());
    assert!(f.button_enabled("Details"));
}

#[test]
fn installing_from_file_starts_with_a_fresh_link_and_closes_list_controls_on_preview() {
    let mut app = app(Page::Search, json!([]));
    app.ui.open_link = "https://example.invalid/old".into();
    let mut f = Fixture::new(app, WIDE);
    f.click("Install from file…");
    f.read_app(|app| {
        assert!(app.ui.open_dialog);
        assert!(app.ui.open_link.is_empty());
    });
    assert!(f.button_enabled("Choose file…"));
    f.keys("escape");
    f.change_app(|app| app.writing = true);
    assert!(!f.button_enabled("Install from file…"));
    f.change_app(|app| {
        app.writing = false;
        app.ctl.set_opened(
            json!({
                "package":{"kind":"package","source":"apt","name":"alpha","candidate":"1"},
                "action":"Install","description":"Package preview"
            })
            .to_string(),
        );
        app.react();
    });
    for label in ["Refresh", "All sources", "Install from file…"] {
        assert!(f.aria("Button", label).is_none(), "{label}");
    }
    assert!(f.button_enabled("Activity"));
}

#[test]
fn manage_all_applies_only_to_unmanaged_appimages_and_waits_for_fresh_rows() {
    let app = app(
        Page::Installed,
        json!([
            {"kind":"package","source":"appimage","name":"one","installed":"1","adopt_with":"appimage"},
            {"kind":"package","source":"appimage","name":"two","installed":"2"},
            {"kind":"package","source":"appimage","name":"managed","installed":"3"},
            {"kind":"package","source":"apt","name":"unrelated","installed":"4","adopt_with":"apt"}
        ]),
    );
    let expected = HashSet::from([app.rows[0].identity(), app.rows[1].identity()]);
    let mut f = Fixture::new(app, WIDE);
    let manage = "Manage 2 AppImages";
    assert!(f.aria("Button", manage).is_none());
    assert!(f.aria("Button", "Manage 1 AppImages").is_none());
    // At this width three controls fit with labels, but four need icons.
    resize(&mut f, 668., 544.);
    assert!(f.control("Refresh").size.width > px(36.));
    f.change_app(|app| {
        app.rows[1].adopt_with = Some("appimage".into());
        app.retained = Some(app.rows.clone());
    });
    assert!(!f.button_enabled(manage));
    assert_eq!(f.control("Refresh").size.width, px(36.));
    resize(&mut f, 1200., 920.);
    f.change_app(|app| {
        app.retained = None;
        app.checking_updates = true;
    });
    assert!(!f.button_enabled(manage));
    f.change_app(|app| app.checking_updates = false);
    assert!(f.button_enabled(manage));
    f.click(manage);
    assert_eq!(f.read_app(|app| app.active_rows.clone()), expected);
    f.change_app(|app| app.opened = Some(Default::default()));
    assert!(f.aria("Button", manage).is_none());
}

#[test]
fn duplicate_and_source_filters_share_the_caption_and_clear_together() {
    let mut app = app(Page::Installed, json!([]));
    app.duplicates_only = true;
    let mut f = Fixture::new(app, WIDE);
    assert_eq!(
        f.aria("Button", "Duplicates").expect("filter")["selected"],
        true
    );
    for (source, label, icons) in [
        ("apt", "APT, duplicates", false),
        ("dotnet", ".NET tools, duplicates", false),
        ("system-image", "System image, duplicates", true),
    ] {
        f.change_app(|app| {
            app.page_sources
                .insert(Page::Installed, [source.to_owned()].into());
            app.invalidate();
        });
        let bounds = f.control(label);
        assert_eq!(bounds.size.width == bounds.size.height, icons, "{label}");
    }
    resize(&mut f, 668., 544.);
    assert_eq!(f.control("Activity").size.width, px(36.));
    f.click("Clear filter");
    assert!(f.control("Activity").size.width > px(36.));
    assert!(
        f.read_app(|app| !app.duplicates_only && !app.page_sources.contains_key(&Page::Installed))
    );
    assert!(f.aria("Button", "Clear filter").is_none());
}

#[test]
fn urgent_notices_show_output_only_on_request_and_dismiss_it_with_the_notice() {
    let mut app = app(Page::Installed, json!([]));
    app.ctl.set_notice(
        json!({
            "title":"Upgrade stopped","kind":"warning","urgent":true,
            "detail":"Check the mirror","output":"E: mirror unavailable","retry":true
        })
        .to_string(),
    );
    app.react();
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Label", "Check the mirror").is_some());
    assert!(f.cx.debug_bounds("E: mirror unavailable").is_none());
    // The synthetic controller has no pending retry. The notice must survive
    // an obsolete Retry, and the user must still be able to dismiss it.
    f.click("Retry");
    assert!(f.read_app(|app| !app.notice.is_empty()));
    f.click("Show details");
    assert_eq!(
        f.aria("Button", "Hide details").expect("expanded")["expanded"],
        true
    );
    assert!(f.cx.debug_bounds("E: mirror unavailable").is_some());
    f.click("Hide details");
    assert_eq!(
        f.aria("Button", "Show details").expect("collapsed")["expanded"],
        false
    );
    assert!(f.cx.debug_bounds("E: mirror unavailable").is_none());
    f.click("Show details");
    f.click("Dismiss");
    assert!(f.read_app(|app| app.notice.is_empty() && !app.ui.notice_output));
    assert!(f.aria("Label", "Upgrade stopped").is_none());
}

#[test]
fn urgent_notices_use_their_severity_for_the_banner() {
    let mut f = Fixture::new(app(Page::Installed, json!([])), WIDE);
    let p = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("palette");
    for (kind, ink) in [("error", p.danger), ("warning", p.warning)] {
        f.change_app(|app| {
            app.ctl.set_notice(
                json!({
                    "title":"Check the mirror", "kind":kind, "urgent":true
                })
                .to_string(),
            );
            app.react();
        });
        let dismiss = f.control("Dismiss").center();
        f.cx.update(|window, _| {
            let at = dismiss.scale(window.scale_factor());
            let quads = window.painted_quads();
            let banner = quads
                .iter()
                .find(|q| {
                    q.bounds.contains(&at) && q.background.as_solid() == Some(ink.opacity(0.08))
                })
                .expect("light banner behind Dismiss");
            assert!(quads
                .iter()
                .any(|q| q.bounds == banner.bounds && q.border_color == ink.opacity(0.35)));
        });
    }
}

#[test]
fn a_minimal_urgent_notice_is_scoped_to_its_page() {
    let mut app = app(Page::Updates, json!([]));
    app.ctl
        .set_notice(r#"{"title":"Disk full","kind":"error","urgent":true}"#);
    app.react();
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Label", "Disk full").is_some());
    assert!(f.button_enabled("Dismiss"));
    assert!(f.aria("Button", "Retry").is_none());
    assert!(f.aria("Button", "Show details").is_none());
    f.change_app(|app| app.page = Page::Installed);
    assert!(f.aria("Label", "Disk full").is_none());
    assert!(f.aria("Button", "Dismiss").is_none());
}

#[test]
fn update_selection_excludes_kept_back_rows_and_changes_caption_at_560() {
    let mut f = Fixture::new(updates(), WIDE);
    assert!(f.button_enabled("Update all"));
    f.click("Select alpha");
    assert_eq!(
        f.aria("CheckBox", "Select all tasks").expect("mixed")["toggled"],
        "Mixed"
    );
    assert!(f.button_enabled("Update selected (1)"));
    resize(&mut f, 683., 559.);
    assert!(f.button_enabled("Update"));
    resize(&mut f, 684., 560.);
    assert!(f.button_enabled("Update selected (1)"));
    f.click("Select beta");
    assert!(f.aria("Button", "Update selected (0)").is_none());
    assert!(f.aria("Button", "Update all").is_none());
    f.click("Select all");
    assert!(f.button_enabled("Update all"));
    f.click("Select none");
    f.read_app(|app| {
        assert_eq!(
            app.unchecked,
            HashSet::from([app.rows[0].identity(), app.rows[1].identity()])
        );
        assert_eq!(app.updates_to_run(), 0);
    });
}

#[test]
fn update_all_can_queue_during_a_write_but_waits_for_a_check() {
    let mut f = Fixture::new(updates(), WIDE);
    for (busy, writing, checking, enabled) in [
        (true, false, false, false),
        (true, true, false, true),
        (true, true, true, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        f.change_app(|app| {
            app.busy = busy;
            app.writing = writing;
            app.checking_updates = checking;
        });
        assert_eq!(f.button_enabled("Update all"), enabled);
        if busy && (!writing || checking) {
            assert!(f.button_enabled("Cancel"));
        } else {
            assert_eq!(f.button_enabled("Refresh"), !busy);
        }
    }
}

#[test]
fn the_subtitle_spins_only_while_reading_over_visible_results() {
    let mut f = Fixture::new(updates(), WIDE);
    let accent = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette.accent)
        .expect("spinner ink");
    for (busy, writing, checking, refreshing, empty, spinning) in [
        (false, false, false, false, false, false),
        (false, false, false, true, false, true),
        (true, true, false, false, false, false),
        (true, true, true, false, false, true),
        (true, false, false, false, false, true),
        (true, false, false, false, true, false),
        (true, true, true, false, true, false),
    ] {
        f.change_app(|app| {
            app.busy = busy;
            app.writing = writing;
            app.checking_updates = checking;
            app.refreshing = refreshing;
            if empty {
                app.rows.clear();
                app.invalidate();
            }
        });
        let first = f.control(if busy && (!writing || checking) {
            "Cancel"
        } else {
            "Refresh"
        });
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let mut paths = Vec::new();
            for path in &window.rendered_scene().paths {
                path.append_to(&mut paths, &mut Vec::new(), &mut Vec::new());
            }
            // Between the sidebar and the first button, below the page title.
            let visible = paths.iter().any(|path| {
                let at = path.bounds.center().map(|v| px(v.0 / scale));
                at.x > px(252.)
                    && at.x < first.left()
                    && at.y > first.center().y
                    && at.y < first.bottom() + px(12.)
                    && path.color.as_solid() == Some(accent)
            });
            assert_eq!(
                visible, spinning,
                "{busy} {writing} {checking} {refreshing} {empty}"
            );
        });
    }
}

#[test]
fn clean_keeps_size_in_the_tooltip_and_shows_it_in_the_button_from_320() {
    let mut f = Fixture::new(
        app(
            Page::Clean,
            json!([
                {"kind":"cleanup","name":"files","source":"apt","cleanup_key":"files","bytes":123},
                {"kind":"cleanup","name":"logs","source":"apt","cleanup_key":"logs","bytes":222}
            ]),
        ),
        WIDE,
    );
    for (window, content) in [(415., 319.), (416., 320.), (515., 419.), (516., 420.)] {
        resize(&mut f, window, content);
        let toggle = f.control("Select none");
        assert_eq!(toggle.size.width == toggle.size.height, content < 420.);
        let full = "Clean all (345 bytes)";
        let name = if content < 320. { "Clean all" } else { full };
        assert_eq!(
            f.aria("Button", name).expect("clean action")["description"],
            full
        );
    }
    f.click("Select files");
    assert!(f.button_enabled("Clean selected (222 bytes)"));
    resize(&mut f, 1200., 920.);
    f.click("Select logs");
    assert!(f.aria("Button", "Clean selected").is_none());
    assert_eq!(
        f.aria("CheckBox", "Select all tasks").expect("unchecked")["toggled"],
        "False"
    );
    f.click("Select logs");
    f.change_app(|app| app.retained = Some(app.rows.clone()));
    assert!(!f.button_enabled("Clean selected (222 bytes)"));
    f.change_app(|app| {
        app.retained = None;
        app.busy = true;
    });
    assert!(!f.button_enabled("Clean selected (222 bytes)"));
}

#[test]
fn opt_in_cleanup_never_offers_to_select_itself() {
    let mut f = Fixture::new(
        app(
            Page::Clean,
            json!([
                {"kind":"cleanup","name":"archives","source":"apt","cleanup_key":"archives","cleanup_opt_in":true}
            ]),
        ),
        WIDE,
    );
    assert!(f.aria("Button", "Select all").is_none());
    assert!(f.aria("Button", "Select none").is_none());
    assert!(f.aria("CheckBox", "Select all tasks").is_none());
    f.click("Select archives");
    assert!(f.button_enabled("Clean all"));
    assert!(f.button_enabled("Select none"));
    f.click("Select none");
    assert_eq!(
        f.aria("CheckBox", "Select archives").expect("opt in")["toggled"],
        "False"
    );
    assert!(f.aria("Button", "Clean all").is_none());
    assert!(f.aria("Button", "Select none").is_none());
}

fn check_activity_mark(
    f: &mut Fixture,
    button: &'static str,
    ink: gpui::Hsla,
    edge: f32,
    overhang: f32,
) {
    let button = f.control(button);
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        let button = button.scale(scale);
        let mark = window
            .painted_quads()
            .into_iter()
            .find(|q| {
                q.background.as_solid() == Some(ink)
                    && q.bounds.size == size(px(edge), px(edge)).scale(scale)
                    && button.contains(&q.bounds.center())
            })
            .expect("activity mark");
        assert_eq!(mark.bounds.right().0 - button.right().0, overhang * scale);
        assert_eq!(button.top().0 - mark.bounds.top().0, overhang * scale);
    });
}

#[test]
fn a_running_update_keeps_its_count_and_a_reachable_cancel_button() {
    let mut app = updates();
    app.failure_unseen = true;
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Status", "Change failed").is_some());
    let p = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("palette");
    // The unselected button has a one-pixel border inside the corner.
    check_activity_mark(&mut f, "Activity", p.warning, 11., 2.);
    f.change_app(|app| {
        app.writing = true;
        app.busy = true;
        app.progress.label = "Updating packages".into();
        app.progress.done = 1;
        app.progress.total = 4;
        app.activity =
            serde_json::from_value(json!([{"state":"queued"},{"state":"queued"}])).expect("queue");
    });
    assert!(f.aria("Status", "Change failed").is_none());
    check_activity_mark(&mut f, "Working", p.accent, 19., 6.);
    assert!(f.aria("Label", "1 of 4").is_some());
    assert_eq!(
        f.aria("ProgressIndicator", "Updating packages")
            .expect("progress")["numeric_value"],
        0.25
    );
    for (window, content, icon) in [(445., 349., true), (446., 350., false)] {
        resize(&mut f, window, content);
        let cancel = f.control("Cancel");
        assert_eq!(cancel.size.width == cancel.size.height, icon);
    }
}

#[test]
fn a_toast_starts_eight_pixels_below_its_resting_place_at_three_quarters_opacity() {
    let mut f = Fixture::new(app(Page::Installed, json!([])), WIDE);
    let surface = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette.surface)
        .expect("palette");
    f.change_app(|app| {
        app.settings.reduce_motion = false;
        app.page_changed = Instant::now() - Duration::from_secs(1);
        app.toast = Some(Toast {
            text: "Package status".into(),
            tone: Tone::Success,
            action: None,
            // elapsed() saturates to zero throughout the first frame.
            shown: Instant::now() + Duration::from_secs(60),
            lasts: Duration::from_secs(60),
            from_notice: false,
        });
    });
    let close = f.control("Close").center();
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        let card = window
            .painted_quads()
            .into_iter()
            .find(|q| {
                q.bounds.contains(&close.scale(scale))
                    && q.bounds.size.height.0 == 52. * scale
                    && q.background.as_solid() == Some(surface.opacity(0.75))
            })
            .expect("entering toast card");
        assert_eq!(card.bounds.bottom().0 / scale, 784.);
    });
}

#[test]
fn toast_cards_center_over_the_content_and_paint_the_status_symbol_in_its_own_ink() {
    let mut f = Fixture::new(app(Page::Installed, json!([])), WIDE);
    let p = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("palette");
    // Bounds of the check, triangle and circle at 20px, including round stroke caps.
    for (tone, ink, width, height) in [
        (Tone::Success, p.success, 16.42, 12.25),
        (Tone::Warning, p.warning, 19.75, 17.25),
        (Tone::Danger, p.danger, 19.75, 17.25),
        (Tone::Accent, p.accent, 18.08, 18.08),
    ] {
        f.change_app(|app| {
            app.toast = Some(Toast {
                text: "Package status".into(),
                tone,
                action: None,
                shown: Instant::now(),
                lasts: Duration::from_secs(60),
                from_notice: false,
            });
        });
        let close = f.control("Close").center();
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let card = window
                .painted_quads()
                .into_iter()
                .find(|q| {
                    q.bounds.contains(&close.scale(scale))
                        && q.bounds.size.height.0 == 52. * scale
                        && q.background.as_solid() == Some(p.surface)
                })
                .expect("toast card")
                .bounds;
            // The content spans x = 252..1172 beside the 224px sidebar.
            assert!((card.center().x.0 / scale - 712.).abs() <= 0.5);
            assert_eq!(card.bottom().0 / scale, 776.);
            let mut paints = Vec::new();
            for path in &window.rendered_scene().paths {
                path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
            }
            let icon = paints
                .iter()
                .find(|path| {
                    card.contains(&path.bounds.center())
                        && path.bounds.center().x.0 < card.left().0 + 34. * scale
                })
                .expect("leading toast icon");
            assert_eq!(icon.color.as_solid(), Some(ink), "{tone:?}");
            let bounds = icon.bounds.size;
            assert!(
                (bounds.width.0 / scale - width).abs() < 0.15,
                "{tone:?} {bounds:?}"
            );
            assert!(
                (bounds.height.0 / scale - height).abs() < 0.15,
                "{tone:?} {bounds:?}"
            );
        });
    }
}

#[test]
fn hover_holds_only_its_own_toast_and_closing_a_notice_leaves_restart_available() {
    let mut app = app(Page::Installed, json!([]));
    app.ctl
        .set_notice(r#"{"kind":"success","title":"Installed alpha"}"#);
    app.react();
    let now = Instant::now();
    app.restart_toast = Some(Toast {
        text: "Restart to finish".into(),
        tone: Tone::Accent,
        action: Some(ToastAction::Restart),
        shown: now,
        lasts: Duration::from_secs(15),
        from_notice: false,
    });
    let mut f = Fixture::new(app, WIDE);
    assert!(f.button_enabled("Restart"));
    f.root
        .update(&mut f.cx, |view, _, _| {
            let later = now + Duration::from_secs(2);
            view.toast_hovered = [true, false];
            view.hold_toasts(later);
            assert_eq!(view.app.toast.as_ref().expect("notice").shown, later);
            assert_eq!(view.app.restart_toast.as_ref().expect("restart").shown, now);
        })
        .expect("hold notice");
    // Both cards have a Close button. Dismiss the restart card separately
    // to give the notice control an unambiguous selector.
    let restart = f
        .root
        .update(&mut f.cx, |view, _, cx| {
            cx.notify();
            view.app.restart_toast.take()
        })
        .expect("remove restart");
    f.draw();
    assert!(f.aria("Label", "Installed alpha").is_some());
    f.click("Close");
    assert!(f.read_app(|app| app.toast.is_none() && app.notice.is_empty()));
    f.change_app(|app| app.restart_toast = restart);
    f.root
        .update(&mut f.cx, |view, _, _| {
            view.toast_hovered = [true, true];
            let later = now + Duration::from_secs(3);
            view.hold_toasts(later);
            assert_eq!(view.toast_hovered, [false, true]);
            assert_eq!(
                view.app.restart_toast.as_ref().expect("restart").shown,
                later
            );
        })
        .expect("hold restart");
    f.click("Close");
    assert!(f.read_app(|app| app.restart_toast.is_none()));
}

#[test]
fn cancelling_a_filtered_update_check_keeps_the_filter_and_offers_a_retry() {
    let mut app = app(Page::Updates, json!([]));
    app.page_sources
        .insert(Page::Updates, ["apt".to_owned()].into());
    let mut f = Fixture::new(app, WIDE);
    f.click("Refresh");
    assert_eq!(
        f.aria("Button", "Cancel").expect("checking")["description"],
        "Cancel this check"
    );
    f.click("Cancel");
    assert_eq!(
        f.read_app(|app| app.ctl.status().to_string()),
        "Cancelling once the package manager finishes safely…"
    );
    // Deliver the terminal report without polling the synthetic worker.
    f.change_app(|app| {
        app.ctl.set_report_state(r#"{"phase":"cancelled"}"#);
        app.ctl.set_writing(false);
        app.ctl.set_busy(false);
        app.react();
    });
    assert!(f.aria("Label", "Loading stopped").is_some());
    assert!(f.aria("Label", "You're up to date").is_none());
    assert!(f.aria("Button", "Clear filters").is_none());
    assert_eq!(
        f.aria("Button", "APT").expect("source filter")["selected"],
        true
    );
    assert!(f.button_enabled("Refresh"));
}

#[test]
fn undo_targets_the_exact_installed_copy_or_stops_if_it_disappeared() {
    let copy = |arch: &str| {
        json!({
            "kind":"package","source":"apt","name":"editor","installed":"1","architecture":arch
        })
    };
    for available in [true, false] {
        let target = copy("i386");
        let mut app = app(Page::Installed, json!([copy("amd64"), target]));
        app.ctl.set_notice(
            json!({"kind":"success","title":"Installed editor","undo":true,
                   "undo_action":"remove","target":target})
            .to_string(),
        );
        app.react();
        let expected = if available {
            HashSet::from([app.rows[1].identity()])
        } else {
            HashSet::new()
        };
        let mut f = Fixture::new(app, WIDE);
        if !available {
            f.change_app(|app| {
                app.ctl.set_rows(json!([copy("amd64")]).to_string());
                app.react();
            });
        }
        f.click("Undo");
        f.read_app(|app| {
            assert_eq!(app.active_rows, expected);
            assert!(app.notice.is_empty());
            assert!(app.toast.is_none());
        });
        assert!(f.aria("Button", "Undo").is_none());
    }
}

#[test]
fn the_source_warning_opens_one_diagnostic_per_source_and_preserves_each_reason() {
    let mut app = updates();
    app.ctl.set_report_state(
        json!({"phase":"partial","successful_sources":["apt"],"failures":[
            {"source":"flatpak","kind":"failed","detail":"First remote offline"},
            {"source":"flatpak","kind":"failed","detail":"Second remote offline"},
            {"source":"flatpak","kind":"failed","detail":"First remote offline"},
            {"source":"appimage","kind":"cancelled"}
        ]})
        .to_string(),
    );
    app.react();
    let mut f = Fixture::new(app, WIDE);
    f.click("Couldn't check Flatpak");
    assert!(f
        .aria("Label", "First remote offline\nSecond remote offline")
        .is_some());
    assert!(f.button_enabled("Retry"));
    f.keys("escape");
    f.draw();
    assert!(f.button_enabled("Update all"));
}

#[test]
fn failure_details_open_activity_and_clear_the_unseen_indicator() {
    let mut app = updates();
    let failure = json!({"kind":"error","title":"Update failed","detail":"Archive is corrupt"});
    app.ctl.set_notice(failure.to_string());
    app.ctl.set_failure(failure.to_string());
    app.react();
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Status", "Change failed").is_some());
    f.click("Details");
    assert!(f.aria("Dialog", "Activity").is_some());
    assert!(f.aria("Label", "Archive is corrupt").is_some());
    f.click("Close (Esc)");
    assert!(f.aria("Status", "Change failed").is_none());
    assert!(f.aria("Button", "Details").is_none());
    assert!(f.read_app(|app| !app.failure.is_empty()));
}

fn replace_while_pressed(f: &mut Fixture, label: &'static str, next: Value, repaint: bool) {
    let position = f.control(label).center();
    f.cx.simulate_mouse_move(position, None, gpui::Modifiers::default());
    f.cx.simulate_mouse_down(
        position,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    f.root
        .update(&mut f.cx, |view, _, _| {
            view.app.ctl.set_notice(next.to_string());
            view.app.react();
        })
        .expect("replace the notice before release");
    if repaint {
        f.draw();
    }
    f.cx.simulate_mouse_up(
        position,
        gpui::MouseButton::Left,
        gpui::Modifiers::default(),
    );
    f.draw();
}

fn stale_undo(repaint: bool) {
    let copy = |arch: &str| {
        json!({
            "kind":"package","source":"apt","name":"editor","installed":"1","architecture":arch
        })
    };
    let installed = |arch: &str| {
        json!({
            "kind":"success","title":"Installed editor","undo":true,
            "undo_action":"remove","target":copy(arch)
        })
    };
    let mut app = app(Page::Installed, json!([copy("amd64"), copy("i386")]));
    app.ctl.set_notice(installed("amd64").to_string());
    app.react();
    let mut f = Fixture::new(app, WIDE);
    replace_while_pressed(&mut f, "Undo", installed("i386"), repaint);
    f.read_app(|app| {
        assert!(app.active_rows.is_empty(), "undid a replacement package");
        assert_eq!(app.notice.target, Some(copy("i386")));
    });
    f.click("Undo");
    f.read_app(|app| {
        assert_eq!(app.active_rows, HashSet::from([app.rows[1].identity()]));
        assert!(app.toast.is_none());
    });
}

#[test]
fn undo_checks_the_notice_that_received_the_press() {
    stale_undo(false);
}

#[test]
fn a_repaint_cannot_transfer_an_undo_press_to_a_new_package() {
    stale_undo(true);
}

#[test]
fn dismiss_and_details_belong_to_the_notice_that_was_pressed() {
    let warning = |job: &str| {
        json!({
            "kind":"error","urgent":true,"title":"Change stopped","retry":true,
            "detail":"Check the mirror","output":job
        })
    };
    for button in ["Dismiss", "Show details"] {
        let mut app = app(Page::Installed, json!([]));
        app.ctl.set_notice(warning("first").to_string());
        app.react();
        let mut f = Fixture::new(app, WIDE);
        replace_while_pressed(&mut f, button, warning("second"), false);
        f.read_app(|app| {
            assert_eq!(app.notice.output, "second");
            assert!(!app.ui.notice_output);
        });
        f.click("Show details");
        assert!(f.cx.debug_bounds("second").is_some());
        f.change_app(|app| {
            app.ctl.set_notice(warning("third").to_string());
            app.react();
        });
        assert!(f.cx.debug_bounds("third").is_none());
    }
}

#[test]
fn an_urgent_notice_replaces_the_old_toast_and_its_undo() {
    let mut app = app(Page::Installed, json!([]));
    app.ctl.set_notice(
        json!({
            "kind":"success", "title":"Installed editor", "undo":true,
            "undo_action":"remove", "target":{"kind":"package", "source":"apt", "name":"editor"}
        })
        .to_string(),
    );
    app.react();
    let mut f = Fixture::new(app, WIDE);
    assert!(f.button_enabled("Undo"));
    assert!(f.aria("Button", "Dismiss").is_none());
    f.change_app(|app| {
        app.ctl.set_notice(
            json!({
                "kind":"error", "title":"Change needs attention", "urgent":true,
                "detail":"Access denied"
            })
            .to_string(),
        );
        app.react();
    });
    assert!(f.aria("Label", "Access denied").is_some());
    assert!(f.aria("Button", "Undo").is_none());
    assert!(f.read_app(|app| app.toast.is_none() && !app.notice.is_empty()));
}

#[test]
fn undo_waits_for_the_active_review_even_when_the_press_started_earlier() {
    let row = json!({"kind":"package","name":"editor","installed":"1","source":"apt","architecture":"amd64","scope":"system"});
    let mut app = app(Page::Installed, json!([row]));
    app.ctl.set_notice(
        json!({
            "kind":"success","title":"Installed editor","undo":true,
            "undo_action":"remove","target":row
        })
        .to_string(),
    );
    app.react();
    let mut f = Fixture::new(app, WIDE);
    f.keys("ctrl-l home space ctrl-d");
    let active = f.read_app(|app| app.active_rows.clone());
    let at = f.control("Undo").center();
    f.cx.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    f.root
        .update(&mut f.cx, |view, _, _| {
            view.app
                .ctl
                .set_confirmation_data(json!({"action":"Remove editor?"}).to_string());
            view.app.ctl.set_confirmation("Remove editor?");
            view.app.react();
            assert!(view.app.review_on_page);
        })
        .expect("start a review before releasing Undo");
    f.cx.simulate_mouse_up(at, gpui::MouseButton::Left, gpui::Modifiers::default());
    f.draw();
    f.read_app(|app| {
        assert_eq!(
            app.confirmation.as_ref().expect("review").action,
            "Remove editor?"
        );
        assert_eq!(app.active_rows, active);
        assert!(app.toast.is_some());
    });
    let button = f.aria("Button", "Undo").expect("temporary disabled Undo");
    assert!(!button["on_action"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == "Click")));
    f.click("Undo");
    assert!(f.read_app(|app| app.confirmation.is_some() && app.toast.is_some()));
    f.keys("escape");
    assert!(f.read_app(|app| app.confirmation.is_none() && app.active_rows.is_empty()));
    f.click("Undo");
    assert!(
        f.read_app(|app| app.toast.is_none() && app.active_rows.contains(&app.rows[0].identity()))
    );
}

#[test]
fn update_selected_cannot_switch_packages_during_a_press() {
    for redraw in [false, true] {
        let mut f = Fixture::new(updates(), WIDE);
        f.click("Select alpha");
        let action = "Update selected (1)";
        let start = f.control(action).center();
        let left = gpui::MouseButton::Left;
        let mods = gpui::Modifiers::default();
        f.cx.simulate_mouse_move(start, None, mods);
        f.cx.simulate_mouse_down(start, left, mods);
        f.root
            .update(&mut f.cx, |view, _, _| {
                let app = &mut view.app;
                app.unchecked.remove(&app.rows[0].identity());
                app.unchecked.insert(app.rows[1].identity());
            })
            .expect("swap selections with the same count");
        if redraw {
            f.draw();
            assert_eq!(f.control(action).center(), start);
        }
        f.cx.simulate_mouse_up(start, left, mods);
        f.draw();
        assert!(
            f.read_app(|app| app.active_rows.is_empty()),
            "redraw {redraw}"
        );
        assert!(f.button_enabled(action));
        f.click(action);
        f.read_app(|app| {
            assert_eq!(app.active_rows, HashSet::from([app.rows[0].identity()]));
        });
    }
}

#[test]
fn batch_buttons_require_the_same_rows_and_check_marks_on_release() {
    check_batch_press(false);
}

#[test]
fn the_list_heading_checkbox_requires_the_same_rows_and_check_marks_on_release() {
    check_batch_press(true);
}

fn check_batch_press(heading: bool) {
    let control = |button| if heading { "Select all tasks" } else { button };
    for page in [Page::Updates, Page::Clean] {
        // Keep titles, count and size unchanged. Replace only beta's identity.
        let rows = |variant: &str| {
            if page == Page::Updates {
                json!([
                    {"kind":"package","name":"alpha","source":"apt","installed":"1","candidate":"2","update":"available"},
                    {"kind":"package","name":"beta","source":"apt","installed":"1","candidate":"2","update":"available","architecture":variant}
                ])
            } else {
                json!([
                    {"kind":"cleanup","name":"alpha","source":"apt","cleanup_key":"alpha","bytes":100},
                    {"kind":"cleanup","name":"beta","source":"apt","cleanup_key":variant,"bytes":100}
                ])
            }
        };
        for (pressed, next, replacement, expected) in [
            ("Select none", "Select none", true, [true, true]),
            ("Select all", "Select all", true, [false, true]),
            ("Select none", "Select all", false, [false, true]),
            ("Select all", "Select none", false, [true, true]),
            // Same button and count, but the other package is now checked.
            ("Select all", "Select all", false, [true, false]),
        ] {
            for redraw in [false, true] {
                let mut f = Fixture::new(app(page, rows("amd64")), WIDE);
                if pressed == "Select all" {
                    f.click("Select alpha");
                }
                assert!(f.button_enabled(pressed));
                let start = f.control(control(pressed)).center();
                let left = gpui::MouseButton::Left;
                let mods = gpui::Modifiers::default();
                f.cx.simulate_mouse_move(start, None, mods);
                f.cx.simulate_mouse_down(start, left, mods);
                f.root
                    .update(&mut f.cx, |view, _, _| {
                        let app = &mut view.app;
                        if replacement {
                            let previous = app.rows[1].identity();
                            app.ctl.set_rows(rows("i386").to_string());
                            app.react();
                            assert_ne!(app.rows[1].identity(), previous);
                        } else {
                            for (index, checked) in expected.into_iter().enumerate() {
                                app.set_row_checked(&app.rows[index].clone(), checked);
                            }
                        }
                    })
                    .expect("change targets while pressed");
                let end = if redraw {
                    f.draw();
                    f.control(control(next)).center()
                } else {
                    start
                };
                f.cx.simulate_mouse_up(end, left, mods);
                f.draw();
                let checked =
                    |app: &App| [app.row_checked(&app.rows[0]), app.row_checked(&app.rows[1])];
                assert_eq!(
                    f.read_app(checked),
                    expected,
                    "{page:?} {pressed} to {next}, replacement {replacement}, redraw {redraw}"
                );
                assert!(f.button_enabled(next));
                f.click(control(next));
                assert_eq!(
                    f.read_app(checked),
                    [next == "Select all"; 2],
                    "fresh {next} on {page:?}"
                );
            }
        }
    }
}

#[test]
fn selecting_none_on_updates_never_switches_to_clean_or_selects_all() {
    for switch_page in [true, false] {
        for redraw in [true, false] {
            let mut f = Fixture::new(updates(), WIDE);
            let start = f.control("Select none").center();
            let left = gpui::MouseButton::Left;
            let mods = gpui::Modifiers::default();
            f.cx.simulate_mouse_move(start, None, mods);
            f.cx.simulate_mouse_down(start, left, mods);
            f.root
                .update(&mut f.cx, |view, _, _| {
                    let app = &mut view.app;
                    if switch_page {
                        app.page = Page::Clean;
                        app.ctl.set_rows(
                            json!([
                                {"kind":"cleanup","name":"cache","cleanup_key":"apt","source":"apt"}
                            ])
                            .to_string(),
                        );
                        app.react();
                        app.invalidate();
                        app.refresh_items();
                        assert!(app.row_checked(&app.rows[0]));
                    } else {
                        app.unchecked.insert(app.rows[0].identity());
                    }
                })
                .expect("change the selection while the mouse is down");
            let end = if redraw {
                f.draw();
                f.control(if switch_page {
                    "Select none"
                } else {
                    "Select all"
                })
                .center()
            } else {
                start
            };
            f.cx.simulate_mouse_up(end, left, mods);
            f.draw();
            f.read_app(|app| {
                if switch_page {
                    assert!(
                        app.row_checked(&app.rows[0]),
                        "overwrote cleanup preferences, redraw {redraw}"
                    );
                    assert!(app.unchecked.is_empty(), "updates changed, redraw {redraw}");
                } else {
                    assert_eq!(
                        app.unchecked,
                        HashSet::from([app.rows[0].identity()]),
                        "reversed the intent, redraw {redraw}"
                    );
                }
            });
        }
    }
}

#[test]
fn the_heading_toggle_keeps_keyboard_focus_between_presses() {
    toggle_twice_with_the_keyboard("Select all tasks", "Select all tasks");
}

#[test]
fn the_footer_toggle_keeps_keyboard_focus_between_presses() {
    toggle_twice_with_the_keyboard("Select none", "Select all");
}

fn toggle_twice_with_the_keyboard(initial: &str, toggled: &str) {
    let mut f = Fixture::new(updates(), WIDE);
    let focused = |f: &mut Fixture| {
        f.cx.update(|window, _| {
            let tree: Value =
                serde_json::from_str(&window.debug_a11y_tree_json().expect("accessibility"))
                    .expect("frame");
            let id = tree["gpui_focus"].as_str().unwrap_or_default();
            tree["nodes"][id]["aria"]["label"].clone()
        })
    };
    for _ in 0..48 {
        f.keys("tab");
        f.draw();
        if focused(&mut f) == initial {
            break;
        }
    }
    assert_eq!(focused(&mut f), initial);
    for (remaining, label) in [(0, toggled), (2, initial)] {
        f.keys("space");
        f.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").expect("Space"),
        });
        f.draw();
        assert_eq!(f.read_app(App::updates_to_run), remaining);
        assert_eq!(focused(&mut f), label);
    }
}

#[test]
fn closing_during_a_quiet_read_prevents_refresh_and_retry() {
    let mut app = app(Page::Search, json!([]));
    app.open_page(Page::Installed);
    app.ctl.set_notice(
        json!({"kind":"error","urgent":true,"title":"Update failed","retry":true}).to_string(),
    );
    app.ctl.set_busy(false);
    app.react();
    let mut f = Fixture::new(app, WIDE);
    assert!(f.button_enabled("Retry"));
    f.change_app(App::quit);
    f.read_app(|app| assert!(app.force_quit && app.reading && !app.busy));
    f.keys("ctrl-r");
    f.draw();
    f.read_app(|app| assert!(!app.busy, "refresh started while quitting"));
    assert!(f.aria("Button", "Retry").is_none());
}

#[test]
fn quitting_between_press_and_release_does_not_propose_undo() {
    let row = json!({"kind":"package","name":"editor","installed":"1","source":"apt"});
    let mut app = app(Page::Installed, json!([row]));
    app.ctl.set_notice(
        json!({
            "kind":"success","title":"Installed editor","undo":true,
            "undo_action":"remove","target":row
        })
        .to_string(),
    );
    app.ctl.set_busy(true);
    app.react();
    let mut f = Fixture::new(app, WIDE);
    let position = f.control("Undo").center();
    let left = gpui::MouseButton::Left;
    let mods = gpui::Modifiers::default();
    f.cx.simulate_mouse_down(position, left, mods);
    f.root
        .update(&mut f.cx, |view, _, _| view.app.quit())
        .expect("quit before repaint");
    f.cx.simulate_mouse_up(position, left, mods);
    f.draw();
    f.read_app(|app| {
        assert!(app.active_rows.is_empty());
        assert!(app.toast.is_some());
    });
    assert!(f.aria("Status", "Closing PkgDeck…").is_some());
}

#[test]
fn neither_batch_control_changes_the_check_marks_of_filtered_sources() {
    for (none, all) in [
        ("Select none", "Select all"),
        ("Select all tasks", "Select all tasks"),
    ] {
        let mut app = updates();
        app.rows[1].source = "flatpak".into();
        app.page_sources
            .insert(Page::Updates, HashSet::from(["apt".into()]));
        app.invalidate();
        let hidden = app.rows[1].identity();
        let visible = app.rows[0].identity();
        app.unchecked.insert(hidden.clone());
        let mut f = Fixture::new(app, WIDE);
        assert_eq!(f.read_app(|app| app.updates_to_run()), 1);
        f.click(none);
        f.read_app(|app| {
            assert_eq!(app.updates_to_run(), 0);
            assert_eq!(app.unchecked, HashSet::from([hidden.clone(), visible]));
        });
        f.click(all);
        f.read_app(|app| {
            assert_eq!(app.updates_to_run(), 1);
            assert_eq!(app.unchecked, HashSet::from([hidden.clone()]));
        });
        f.change_app(|app| {
            app.page_sources.clear();
            app.invalidate();
        });
        assert!(f.button_enabled("Update selected (1)"));
    }
}

#[test]
fn applying_and_clearing_a_source_filter_preserve_excluded_updates() {
    let mut app = updates();
    app.rows[1].source = "flatpak".into();
    let excluded = app.rows[1].clone();
    app.set_row_checked(&excluded, false);
    app.set_page_sources(Page::Updates, HashSet::from(["apt".into()]));
    assert!(!app.row_checked(&excluded), "applying the filter");
    crate::ui::dialogs::clear_filter(&mut app);
    assert!(!app.row_checked(&excluded), "clearing the filter");
    app.open_page(Page::Installed);
    assert!(app.unchecked.is_empty(), "leaving Updates resets its batch");
}

#[test]
fn updates_waiting_for_a_release_have_no_batch_controls() {
    let app = app(
        Page::Updates,
        json!([
            {"kind":"package","name":"alpha","source":"apt","installed":"1","candidate":"2","update":"available","waiting_until":u64::MAX},
            {"kind":"package","name":"beta","source":"apt","installed":"1","candidate":"2","update":"kept_back"}
        ]),
    );
    let mut f = Fixture::new(app, WIDE);
    f.read_app(|app| {
        assert_eq!(app.items.len(), 2);
        assert!(super::BatchSelection::of(app).is_none());
    });
    for name in [
        "Select all tasks",
        "Select none",
        "Select all",
        "Update all",
    ] {
        assert!(f.cx.debug_bounds(name).is_none(), "{name}");
    }
}

#[test]
fn updates_wait_for_current_results_even_when_a_write_can_queue_more_changes() {
    let mut f = Fixture::new(updates(), WIDE);
    f.change_app(|app| {
        app.busy = true;
        app.writing = true;
        app.retained = Some(app.rows.clone());
    });
    assert!(!f.button_enabled("Update all"));
    f.change_app(|app| {
        let beta = app.rows[1].identity();
        app.unchecked.insert(beta);
    });
    assert!(!f.button_enabled("Update selected (1)"));
    f.change_app(|app| app.retained = None);
    assert!(f.button_enabled("Update selected (1)"));
}
