//! Package rows and their controls on GPUI's test display.
use super::{current, Columns};
use crate::{
    app::{App, ReviewOn},
    model::{Column, Page},
    settings::{Appearance, Style},
    ui::scene::{app_with, Fixture},
};
use gpui::{point, px, AppContext, Modifiers, MouseButton, MouseUpEvent, Styled};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

const WIDE: [f32; 2] = [1200., 800.];

fn app(page: Page, rows: Value) -> App {
    app_with(page, Style::Modern, Appearance::Dark, rows)
}

fn packages(page: Page) -> App {
    app(
        page,
        json!([
            {"kind":"package", "source":"apt", "name":"alpha", "installed":"2", "architecture":"all"},
            {"kind":"package", "source":"apt", "name":"beta", "installed":"1", "architecture":"all"}
        ]),
    )
}

// Draw the real list contents in isolation. An inherited underline exposes
// each text run's ink even with GPUI's non-rasterizing test font.
fn paint_list<R>(
    app: App,
    [width, height]: [f32; 2],
    build: impl Fn(&crate::Window, &mut gpui::Window, &mut gpui::Context<crate::Window>) -> gpui::Div
        + 'static,
    check: impl FnOnce(&crate::Window, &gpui::Window) -> R,
) -> R {
    struct Sample<F>(gpui::Entity<crate::Window>, F);
    impl<F> gpui::Render for Sample<F>
    where
        F: Fn(&crate::Window, &mut gpui::Window, &mut gpui::Context<crate::Window>) -> gpui::Div
            + 'static,
    {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            self.0.update(cx, |view, cx| {
                view.prepare(window);
                view.app.refresh_items();
                (self.1)(view, window, cx).underline()
            })
        }
    }

    let mut test = gpui::TestAppContext::single();
    let _session = crate::ui::scene::TestSession::new(&test);
    test.update(crate::setup);
    let view = test.new(|cx| crate::Window::new(app, cx));
    let root = test.open_window(gpui::size(px(width), px(height)), |_, _| {
        Sample(view.clone(), build)
    });
    gpui::VisualTestContext::from_window(root.into(), &test)
        .update(|window, cx| check(view.read(cx), window))
}

fn icons(window: &gpui::Window) -> Vec<gpui::PathPaint> {
    let mut paints = Vec::new();
    for path in &window.rendered_scene().paths {
        path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
    }
    paints
}

#[test]
fn empty_results_distinguish_a_search_miss_from_a_failed_check() {
    for failed in [false, true] {
        let mut app = app(Page::Search, json!([]));
        app.query = "editor".into();
        if failed {
            app.report.failures = serde_json::from_value(json!([
                {"source":"apt","kind":"failed","detail":"Offline"}
            ]))
            .expect("failed search");
        }
        paint_list(
            app,
            WIDE,
            |view, _, cx| view.empty(cx),
            |view, window| {
                let p = view.skin.palette;
                let icon = icons(window)
                    .into_iter()
                    .find(|i| i.bounds.size.width.0 > 20. * window.scale_factor())
                    .expect("large empty-state icon");
                let size = icon.bounds.size;
                if failed {
                    assert_eq!(icon.color.as_solid(), Some(p.warning));
                    assert!(size.width > size.height, "warning triangle");
                } else {
                    assert_eq!(icon.color.as_solid(), Some(p.muted));
                    assert!((size.width.0 - size.height.0).abs() < 0.2, "magnifier");
                }
            },
        );
    }
}

#[test]
fn a_busy_list_fills_the_viewport_with_repeating_placeholder_widths() {
    // Start at one pixel so a multiplication in place of division fails
    // with only 50 placeholders. The status bar precedes the rows.
    for (height, count, refreshing) in [
        (1., 1, false),
        (50., 1, false),
        (51., 2, false),
        (240., 5, false),
        (240., 5, true),
    ] {
        let mut app = app(Page::Updates, json!([]));
        app.busy = !refreshing;
        app.refreshing = refreshing;
        app.settings.reduce_motion = true;
        app.platform.set_system_motion(false);
        paint_list(
            app,
            [478., height],
            move |view, _, cx| {
                view.empty(cx)
                    .on_children_prepainted(move |children, _, _| {
                        assert_eq!(children.len(), count + 1, "height {height}");
                        for row in &children[1..] {
                            assert_eq!(row.size.height, px(60.));
                        }
                    })
            },
            |view, window| {
                if height == 240. {
                    // Four visible rows, each with 400px beside the icon.
                    let scale = window.scale_factor();
                    let mut bars: Vec<_> = window
                        .painted_quads()
                        .into_iter()
                        .filter(|q| q.background.as_solid() == Some(view.skin.palette.line))
                        .map(|q| q.bounds.map(|v| px(v.0 / scale)))
                        .collect();
                    bars.sort_by_key(|b| b.top());
                    // GPUI can paint the center and edges separately.
                    bars.dedup();
                    assert_eq!(
                        bars,
                        [(18., 128.), (78., 148.), (138., 168.), (198., 128.)].map(|(y, width)| {
                            gpui::Bounds::new(point(px(64.), px(y)), gpui::size(px(width), px(10.)))
                        })
                    );
                }
            },
        );
    }
    // With motion enabled, placeholder rows animate smoothly over time.
    let mut app = app(Page::Updates, json!([]));
    app.busy = true;
    app.settings.reduce_motion = false;
    app.platform.set_system_motion(false);
    let mut f = Fixture::new(app, [478., 240.]);
    let alphas = |f: &mut Fixture| -> Vec<f32> {
        let line = f
            .root
            .read_with(&f.cx, |view, _| view.skin.palette.line)
            .expect("palette");
        f.cx.update(|window, _| {
            window
                .painted_quads()
                .into_iter()
                .filter_map(|q| q.background.as_solid())
                .filter(|c| (c.h - line.h).abs() < 0.01 && (c.l - line.l).abs() < 0.01)
                .map(|c| c.a)
                .collect()
        })
    };
    let before = alphas(&mut f);
    assert!(!before.is_empty());
    f.cx.cx.executor().advance_clock(Duration::from_millis(350));
    f.draw();
    let after = alphas(&mut f);
    assert_ne!(before, after, "loading rows should animate between frames");
}

#[test]
fn cleanup_uses_warning_ink_for_a_failed_source_and_muted_ink_for_the_check_time() {
    for failed in [false, true] {
        let mut app = app(Page::Clean, json!([]));
        app.report.checked_at = Some(crate::model::now());
        if failed {
            app.report.phase = "partial".into();
            app.report.successful_sources = vec!["apt".into()];
            app.report.failures = serde_json::from_value(json!([
                {"source":"flatpak","kind":"failed","detail":"Offline"}
            ]))
            .expect("failed check");
        }
        paint_list(
            app,
            WIDE,
            |view, _, cx| view.empty(cx),
            |view, window| {
                let p = view.skin.palette;
                let lines = window.painted_underlines();
                assert_eq!(lines.iter().any(|l| l.color == p.warning), failed);
                assert_eq!(lines.iter().any(|l| l.color == p.muted), !failed);
            },
        );
    }
}

#[test]
fn columns_reserve_the_controls_at_each_breakpoint() {
    for page in [Page::Installed, Page::Updates, Page::Clean] {
        let app = packages(page);
        let check = page != Page::Installed;
        for width in 300..=1000 {
            let cols = Columns::new(&app, width as f32);
            assert_eq!(cols.check, check);
            assert_eq!(cols.icon, width >= 420);
            assert_eq!(cols.compact(), width < 560);
            assert_eq!(cols.summary, width >= 640);
            assert_eq!(cols.action, if width < 360 { 62. } else { 76. });
            let controls =
                cols.action + if check { 32. } else { 0. } + if cols.icon { 48. } else { 0. };
            assert_eq!(cols.available + controls + 27., width as f32);
            let remainder = cols.available - cols.name - cols.version;
            match width {
                ..560 => assert_eq!(remainder, 0.),
                560..640 => assert!((remainder - 12.).abs() < 0.001),
                _ => assert!(remainder > 64.),
            }
        }
    }
}

#[test]
fn clicking_a_heading_orders_the_rows_and_switching_columns_restarts_ascending() {
    let mut f = Fixture::new(packages(Page::Installed), WIDE);
    for (divider, label, first) in [
        ("Resize name", "Name  ▲", "alpha"),
        ("Resize name", "Name  ▼", "beta"),
        ("Resize version", "Version  ▲", "beta"),
        ("Resize version", "Version  ▼", "alpha"),
    ] {
        let at = f.control(divider).center();
        f.cx.simulate_click(point(at.x - px(24.), at.y), Modifiers::default());
        f.draw();
        assert!(f.aria("Label", label).is_some(), "{label}");
        assert!(f.row(first).top() < f.row(if first == "alpha" { "beta" } else { "alpha" }).top());
    }
}

#[test]
fn the_last_heading_sorts_up_to_the_action_column() {
    for (width, heading) in [(1200., Column::Summary), (696., Column::Version)] {
        let mut f = Fixture::new(packages(Page::Installed), [width, 740.]);
        let divider = f.control("Resize version").center();
        let right = f.row("alpha").right();
        // The rightmost 76px plus padding belong to row actions. The divider
        // must precede the last column, even when Summary disappears.
        for (x, ascending) in [
            (divider.x + px(24.), true),
            (right - px(100.), false),
            (right - px(64.), false),
        ] {
            f.cx.simulate_click(point(x, divider.y), Modifiers::default());
            f.draw();
            assert_eq!(f.read_app(|app| app.sort), Some((heading, ascending)));
        }
    }
}

#[test]
fn moving_a_divider_sets_its_share_of_the_space_available_to_columns() {
    // 1200 minus sidebar, margins, fixed columns and controls leaves 737.
    // At 696, the rail replaces the sidebar and the summary disappears.
    for (width, divider, x, expected) in [
        (1200., "Resize name", 535.25, 0.25),
        (1200., "Resize version", 812.57, 0.25),
        (696., "Resize version", 474.75, 0.25),
    ] {
        let mut f = Fixture::new(packages(Page::Updates), [width, 740.]);
        let from = f.control(divider).center();
        let to = point(px(x), from.y);
        f.cx.simulate_mouse_move(from, None, Modifiers::default());
        f.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        f.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        f.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        let share = f.read_app(|app| {
            if divider == "Resize name" {
                app.settings.name_column
            } else {
                app.settings.version_column
            }
        });
        assert!(
            (share - expected).abs() < 0.0001,
            "{width} {divider}: {share}"
        );
    }
}

#[test]
fn partial_checks_name_only_successful_sources_and_keep_failure_details() {
    for (page, phase, answered, message) in [
        (
            Page::Updates,
            "partial",
            vec!["apt"],
            Some("APT is up to date"),
        ),
        (
            Page::Updates,
            "partial",
            vec!["apt", "snap"],
            Some("APT and Snap are up to date"),
        ),
        (
            Page::Clean,
            "partial",
            vec!["apt", "snap", "dnf"],
            Some("Nothing to clean in 3 other sources"),
        ),
        (Page::Installed, "partial", vec!["apt"], None),
        (Page::Updates, "failed", vec!["apt"], None),
        (Page::Updates, "partial", vec![], None),
    ] {
        let mut app = app(page, json!([]));
        app.report.phase = phase.into();
        app.report.successful_sources = answered.into_iter().map(str::to_owned).collect();
        app.report.failures = serde_json::from_value(json!([
            {"source":"flatpak","kind":"failed","detail":"Remote is offline"}
        ]))
        .expect("failure");
        let mut f = Fixture::new(app, WIDE);
        assert!(f.aria("Label", "Couldn't check Flatpak").is_some());
        for candidate in [
            "APT is up to date",
            "APT and Snap are up to date",
            "Nothing to clean in 3 other sources",
        ] {
            assert_eq!(
                f.aria("Label", candidate).is_some(),
                message == Some(candidate),
                "{page:?} {phase}"
            );
        }
        f.click("Details");
        assert!(f.read_app(|app| app.ui.checks_open));
        assert!(f.button_enabled("Copy diagnostics"));
    }
}

#[test]
fn empty_search_distinguishes_opening_writing_and_stopping() {
    let mut search = app(Page::Search, json!([]));
    search.opening = true;
    let mut f = Fixture::new(search, WIDE);
    assert!(f.aria("Label", "Find apps and packages").is_none());
    f.change_app(|app| {
        app.opening = false;
        app.query = "alpha".into();
        app.busy = true;
        app.writing = true;
    });
    assert!(f.aria("Label", "Search will resume shortly").is_some());
    f.change_app(|app| {
        app.writing = false;
        app.busy = false;
        app.report.phase = "cancelled".into();
        app.page_sources
            .insert(Page::Search, ["apt".to_owned()].into());
    });
    assert!(f.aria("Label", "Search stopped").is_some());
    assert!(f.aria("Button", "Clear filters").is_none());
}

#[test]
fn clearing_filters_restores_local_rows_and_reloads_only_for_a_source_filter() {
    for (by_source, filter, duplicates) in [
        (false, "missing", false),
        (false, "", true),
        (false, "missing", true),
        (true, "", false),
    ] {
        let mut app = packages(Page::Installed);
        app.filter = filter.into();
        app.duplicates_only = duplicates;
        let message = if by_source {
            app.page_sources
                .insert(Page::Installed, ["flatpak".to_owned()].into());
            "No results from selected sources"
        } else {
            "No packages match these filters"
        };
        let mut f = Fixture::new(app, WIDE);
        assert!(f.aria("Label", message).is_some());
        f.click("Clear filters");
        f.read_app(|app| {
            assert!(app.filter.is_empty() && !app.duplicates_only);
            assert!(!app.page_sources.contains_key(&Page::Installed));
            assert_eq!(app.busy, by_source);
            assert_eq!(app.items.len(), 2);
        });
    }
}

#[test]
fn a_waiting_update_shows_one_clock_in_the_checkbox_or_action_column() {
    for page in [Page::Updates, Page::Installed] {
        let mut app = packages(page);
        app.rows[0].update = "available".into();
        app.rows[0].waiting_until = Some(pkgdeck_core::release_wait::now() + 86400);
        let mut f = Fixture::new(app, WIDE);
        let row = f.control("alpha");
        let muted = f
            .root
            .read_with(&f.cx, |v, _| v.skin.palette.muted)
            .expect("clock ink");
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let row = row.scale(scale);
            let paints = icons(window);
            // A 16px clock has a circular outline about 14.5px across.
            let clocks: Vec<_> = paints
                .iter()
                .filter(|paint| {
                    let b = paint.bounds;
                    row.contains(&b.center())
                        && paint.color.as_solid() == Some(muted)
                        && (b.size.width.0 / scale - 14.5).abs() < 0.15
                        && (b.size.height.0 / scale - 14.5).abs() < 0.15
                })
                .collect();
            assert_eq!(clocks.len(), 1, "{page:?}");
            let x = clocks[0].bounds.center().x.0;
            if page == Page::Updates {
                assert!(((x - row.left().0) / scale - 22.).abs() < 1.);
            } else {
                assert!((row.right().0 - x) / scale < 76.);
            }
        });
    }
}

#[test]
fn only_current_rows_can_receive_an_action() {
    let mut app = packages(Page::Installed);
    let first = app.rows[0].identity();
    let second = app.rows[1].identity();
    assert!(current(&mut app, 0, &first));
    assert!(!current(&mut app, 2, &first));
    app.retained = Some(app.rows.clone());
    assert!(!current(&mut app, 0, &first));
    app.retained = None;
    app.filter = "beta".into();
    app.invalidate();
    assert!(!current(&mut app, 0, &first));
    assert!(current(&mut app, 0, &second));
}

fn images() -> App {
    let mut app = app(
        Page::Installed,
        json!([
            {"kind":"package","name":"alpha","source":"docker","installed":"latest","reference":"org/alpha:latest"},
            {"kind":"package","name":"beta","source":"podman","installed":"1","reference":"org/beta:1"}
        ]),
    );
    app.enabled
        .extend(["docker".to_owned(), "podman".to_owned()]);
    app
}

const PULL: &str = "Pull alpha from Docker images, User";

#[test]
fn a_sort_before_the_next_frame_invalidates_every_pressed_row_control() {
    for (page, target) in [
        (Page::Installed, "alpha"),
        (Page::Updates, "Select alpha"),
        (Page::Installed, "Remove alpha from APT"),
        (Page::Installed, PULL),
    ] {
        let app = if target == PULL {
            images()
        } else {
            packages(page)
        };
        let mut f = Fixture::new(app, WIDE);
        let at = f.control(target).center();
        f.cx.simulate_mouse_move(at, None, Modifiers::default());
        f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        // Change the model without drawing. The release still reaches the old listener.
        f.root
            .update(&mut f.cx, |view, _, _| {
                view.app.sort = Some((Column::Name, false));
                view.app.invalidate();
            })
            .expect("sort while pressed");
        f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        f.read_app(|app| {
            assert_eq!(app.items[0].raw, 1, "{target}");
            assert!(app.selected.is_none() && !app.page_open, "{target}");
            assert!(
                app.unchecked.is_empty() && app.active_rows.is_empty(),
                "{target}"
            );
        });
    }
}

#[test]
fn a_second_single_click_closes_package_details_but_a_double_click_keeps_them_open() {
    let mut f = Fixture::new(packages(Page::Installed), WIDE);
    f.click("alpha");
    assert!(f.read_app(|app| app.page_open));
    let position = f.control("alpha").center();
    f.cx.simulate_mouse_down(position, MouseButton::Left, Modifiers::default());
    f.cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count: 2,
    });
    f.draw();
    assert!(f.read_app(|app| app.page_open));
    f.click("alpha");
    assert!(f.read_app(|app| !app.page_open && app.selected_index() == Some(0)));
    f.click("alpha");
    assert!(f.read_app(|app| app.page_open));
    f.click("beta");
    assert!(f.read_app(|app| app.page_open && app.selected_index() == Some(1)));
}

#[test]
fn pull_requires_an_installed_reference_and_targets_the_image_under_the_pointer() {
    let mut f = Fixture::new(images(), WIDE);
    assert!(f.button_enabled(PULL));
    assert!(f.button_enabled("Pull beta from Podman images, User"));
    f.change_app(|app| {
        app.rows[0].installed = None;
        app.rows[1].reference = None;
    });
    assert!(f.aria("Button", PULL).is_none());
    assert!(f
        .aria("Button", "Pull beta from Podman images, User")
        .is_none());
    f.change_app(|app| {
        app.rows[0].installed = Some("latest".into());
        app.page = Page::Updates;
        app.invalidate();
    });
    assert!(f.aria("Button", PULL).is_none());
    f.change_app(|app| {
        app.page = Page::Installed;
        app.invalidate();
        app.busy = true;
    });
    assert!(!f.button_enabled(PULL));
    f.change_app(|app| {
        app.busy = false;
        app.retained = Some(app.rows.clone());
    });
    assert!(!f.button_enabled(PULL));
    f.change_app(|app| {
        app.retained = None;
        app.review_on = ReviewOn::Page(app.rows[1].identity());
    });
    f.click(PULL);
    f.read_app(|app| {
        assert_eq!(app.review_on, ReviewOn::Dialog);
        assert_eq!(app.active_rows, HashSet::from([app.rows[0].identity()]));
        assert!(app.selected.is_none());
    });
    f.change_app(|app| {
        app.writing = true;
        app.busy = true;
        app.progress.label = "Pulling alpha…".into();
        app.opening = true;
    });
    assert!(f.aria("Button", PULL).is_none());
    f.click("Cancel pulling alpha");
    assert!(!f.read_app(|app| app.opening));
}

#[test]
fn compact_rows_keep_update_and_cleanup_information_without_repeating_cache() {
    let mut f = Fixture::new(
        app(
            Page::Updates,
            json!([
                {"kind":"package","name":"kernel","source":"apt","installed":"1","candidate":"2","update":"kept_back"},
                {"kind":"package","name":"editor","source":"apt","installed":"2","candidate":"3","update":"available"}
            ]),
        ),
        [480., 700.],
    );
    assert!(f.aria("Label", "Kept back").is_some());
    assert!(f.aria("Label", "3 from 2").is_some());
    assert!(f.aria("CheckBox", "Select kernel").is_none());
    f.cx.simulate_resize(gpui::size(px(WIDE[0]), px(WIDE[1])));
    f.draw();
    assert!(f.aria("Label", "3").is_some());
    assert!(f.aria("Label", "from 2").is_some());
    assert!(f.aria("Label", "3 from 2").is_none());
    let mut f = Fixture::new(
        app(
            Page::Clean,
            json!([
                {"kind":"cleanup","source":"apt","name":"downloads","cleanup_key":"downloads","summary":"Old archives"},
                {"kind":"cleanup","source":"apt","name":"orphans","cleanup_key":"orphans","cleanup_kind":"orphan_dependencies"}
            ]),
        ),
        [480., 700.],
    );
    assert!(f.aria("Label", "Old archives").is_some());
    assert!(f.aria("Label", "Cache").is_none());
    assert!(f.aria("Label", "Dependencies").is_some());
    f.cx.simulate_resize(gpui::size(px(WIDE[0]), px(WIDE[1])));
    f.draw();
    f.click("downloads");
    f.click("downloads");
    assert!(f.read_app(|app| app.page_open && app.selected_index() == Some(0)));
}

#[test]
fn narrow_rows_give_the_version_and_description_one_shared_line() {
    // This is the spare space in a 360 pt window with large text. Keep the
    // version readable, with a single truncation point and the full tooltip.
    let mut app = packages(Page::Installed);
    app.rows[0].summary = "A document viewer".into();
    app.rows[1].summary = "Supports PDF and ePub".into();
    app.settings.text_size = crate::settings::TextSize::Larger;
    let mut f = Fixture::new(app, [360., 560.]);
    for (width, size) in [
        (360., crate::settings::TextSize::Larger),
        (384., crate::settings::TextSize::Normal),
    ] {
        f.change_app(|app| app.settings.text_size = size);
        f.cx.simulate_resize(gpui::size(px(width), px(560.)));
        f.draw();
        for text in ["2 · A document viewer", "1 · Supports PDF and ePub"] {
            let line = f.aria("Label", text).expect("one line of package details");
            assert!(line.get("description").is_none(), "read each line once");
        }
    }
    // 68 sidebar, 28 padding, 89 row controls and the full 200 for text.
    f.cx.simulate_resize(gpui::size(px(385.), px(560.)));
    f.draw();
    assert!(f.aria("Label", "A document viewer").is_some());
    assert!(f.aria("Label", "2").is_some());
}

#[test]
fn a_narrow_row_highlights_only_the_update_version() {
    use gpui::{div, ParentElement};
    let app = app(
        Page::Updates,
        json!([{
            "kind":"package", "source":"apt", "name":"editor",
            "installed":"1", "candidate":"2", "update":"available", "summary":"Edit text"
        }]),
    );
    paint_list(
        app,
        [300., 100.],
        |view, window, cx| {
            let cols = Columns::new(&view.app, 300.);
            div()
                .size_full()
                .child(view.package_row(0, cols, 78., None, window, cx))
        },
        |view, window| {
            let p = view.skin.palette;
            let lines = window.painted_underlines();
            let version = lines
                .iter()
                .find(|l| l.color == p.accent)
                .expect("2 from 1 in the accent colour");
            assert!(lines.iter().any(|l| l.color == p.muted
                && l.bounds.left() >= version.bounds.right()
                && l.bounds.top() == version.bounds.top()));
        },
    );
}

#[test]
fn a_long_version_leaves_room_for_the_summary_and_wide_rows_show_two_lines() {
    use gpui::{div, ParentElement};
    for width in [400., 800.] {
        let mut app = packages(Page::Installed);
        app.rows[0].installed = Some("1.2.3-pre-release-with-a-long-build-identifier".into());
        app.rows[0].summary = "Editor for documents and spreadsheets. ".repeat(4);
        paint_list(
            app,
            [width, 120.],
            move |view, window, cx| {
                let cols = Columns::new(&view.app, width);
                div()
                    .size_full()
                    .child(view.package_row(0, cols, 78., None, window, cx))
            },
            |_, window| {
                let lines = window.painted_underlines();
                let scale = window.scale_factor();
                // At both widths only the summary starts in the right half
                // of the space before the actions.
                let summary: Vec<_> = lines
                    .iter()
                    .filter(|l| l.bounds.left().0 / scale > width * 0.4)
                    .collect();
                if width == 400. {
                    // The name column has 297px. Version can use up to 55%,
                    // leaving over 120px of summary after the gap.
                    assert_eq!(summary.len(), 1);
                    assert!(summary[0].bounds.left().0 / scale < 190.);
                    assert!(summary[0].bounds.size.width.0 / scale > 115.);
                } else {
                    assert_eq!(summary.len(), 2);
                    // The actions column keeps the text clear of a pair of
                    // buttons even if this row needs only one.
                    let edge = summary
                        .iter()
                        .map(|run| {
                            run.bounds.right().0.min(run.content_mask.bounds.right().0) / scale
                        })
                        .max_by(f32::total_cmp)
                        .expect("last ink");
                    assert!(
                        (width - 92. ..=width - 72.).contains(&edge),
                        "summary ends at {edge} of {width}"
                    );
                    let gap = summary[1].bounds.top().0 - summary[0].bounds.top().0;
                    assert!((gap.abs() / scale - 18.).abs() < 1.);
                }
            },
        );
    }
}

#[test]
fn waiting_failed_and_held_updates_explain_the_status_before_the_summary() {
    let mut app = packages(Page::Installed);
    let until = pkgdeck_core::release_wait::now() + 86400;
    app.rows[0].update = "available".into();
    app.rows[0].waiting_until = Some(until);
    app.rows[0].summary = "Editor".into();
    app.failed_rows
        .insert(app.rows[0].identity(), "Disk full".into());
    app.held.push(crate::model::Held {
        source: "apt".into(),
        name: "alpha".into(),
        reason: "password".into(),
        identity: None,
    });
    let mut f = Fixture::new(app, WIDE);
    let reason = "Update available. alpha, APT, Failed: Disk full";
    let waiting = crate::model::waiting_text(until);
    assert!(f.aria("Button", &format!("{waiting} {reason}")).is_some());
    assert!(f.aria("Label", "Disk full").is_some());
    assert!(f.aria("Label", "Editor").is_none());
    f.change_app(|app| {
        app.page = Page::Updates;
        app.invalidate();
    });
    assert!(f
        .aria(
            "Button",
            &format!("Needs your password. Automatic updates skip it. {reason}")
        )
        .is_some());
    assert!(f.aria("CheckBox", "Select alpha").is_none());
}

#[test]
fn batch_rows_replace_actions_with_marks_but_leave_other_packages_alone() {
    let rows = ["done", "passed", "running", "queued", "outside"].map(|name| {
        json!({
            "kind":"package", "name":name, "architecture":"all", "source":"apt", "installed":"1"
        })
    });
    let mut app = app(Page::Installed, json!(rows));
    app.busy = true;
    app.writing = true;
    app.progress = serde_json::from_value(json!({
        "label":"Updating running", "total":4, "done":1, "targets": &rows[..4],
        "finished":[rows[0]],"passed":[rows[1]],"current":rows[2]
    }))
    .expect("batch");
    let mut f = Fixture::new(app, WIDE);
    for name in ["done", "passed", "running", "queued"] {
        assert!(f
            .aria("Button", &format!("Remove {name} from APT"))
            .is_none());
        assert!(f.aria("Label", name).is_some());
    }
    assert!(f.button_enabled("Remove outside from APT"));
    assert!(f.aria("Button", "Cancel updating running").is_none());
    f.change_app(|app| {
        app.progress.total = 1;
        app.progress.targets = vec![rows[2].clone()];
    });
    assert!(f.button_enabled("Cancel updating running"));
    assert!(f.button_enabled("Remove queued from APT"));
}

#[test]
fn only_a_package_picture_gets_a_source_badge_and_batch_marks_replace_it() {
    use crate::model::{Row, RowState};
    use gpui::size;
    let mut test = gpui::TestAppContext::single();
    let _session = crate::ui::scene::TestSession::new(&test);
    test.update(crate::setup);
    let root = test.new(|cx| crate::Window::new(packages(Page::Installed), cx));
    let cx = test.add_empty_window();
    cx.update(|window, _| window.set_rem_size(px(16.)));
    for (kind, picture, batch, badge) in [
        ("failure", false, None, false),
        ("cleanup", true, None, false),
        ("package", false, None, false),
        ("package", true, None, true),
        ("package", true, Some(RowState::Running), true),
        ("package", false, Some(RowState::Done), true),
    ] {
        let row: Row = serde_json::from_value(json!({
            "source":"apt","kind":kind,"name":"alpha","icon":picture.then_some("https://example.invalid/alpha.png")
        })).expect("icon row");
        assert_eq!(
            super::source_badge_shown(&row, 32., batch.is_some()),
            kind == "package" && batch.is_none()
        );
        cx.draw(point(px(0.), px(0.)), size(px(36.), px(36.)), |_, cx| {
            root.read(cx)
                .package_icon(&row, batch)
                .on_children_prepainted(move |children, _, _| {
                    assert_eq!(
                        children.len(),
                        if badge { 2 } else { 1 },
                        "{kind} {picture} {batch:?}"
                    );
                    if badge {
                        let corner = children[1];
                        assert_eq!(corner.size, size(px(18.), px(18.)));
                        assert_eq!(corner.right(), px(39.));
                        assert_eq!(corner.bottom(), px(39.));
                    }
                })
        });
    }
}

#[test]
fn a_missing_picture_uses_the_source_glyph_or_a_warning_for_a_failure() {
    for kind in ["package", "failure"] {
        let app = app(
            Page::Installed,
            json!([{"kind":kind,"source":"apt","name":"alpha"}]),
        );
        paint_list(
            app,
            [36., 36.],
            |view, _, _| view.package_icon(&view.app.rows[0], None),
            |view, window| {
                let p = view.skin.palette;
                let icon = icons(window).into_iter().next().expect("fallback icon");
                let width = icon.bounds.size.width.0 / window.scale_factor();
                if kind == "failure" {
                    assert_eq!(icon.color.as_solid(), Some(p.warning));
                    assert!(width > 20., "warning triangle");
                } else {
                    assert_eq!(icon.color.as_solid(), Some(p.accent));
                    assert!(width < 20., "APT box");
                }
            },
        );
    }
}

#[test]
fn obsolete_virtual_rows_take_no_space_after_a_result_disappears() {
    use gpui::{div, size, ParentElement};
    let mut test = gpui::TestAppContext::single();
    let _session = crate::ui::scene::TestSession::new(&test);
    test.update(crate::setup);
    let (root, cx) = test.add_window_view(|_, cx| crate::Window::new(packages(Page::Updates), cx));
    cx.draw(
        point(px(0.), px(0.)),
        size(px(800.), px(100.)),
        |window, cx| {
            root.update(cx, |view, cx| {
                let cols = Columns::new(&view.app, 800.);
                // A list callback can already have a position when the model shrinks.
                view.app.items.pop();
                view.app.rows.clear();
                view.app.invalidate();
                div()
                    .flex()
                    .flex_col()
                    .child(view.package_row(1, cols, 60., None, window, cx))
                    .child(view.package_row(0, cols, 60., None, window, cx))
                    .on_children_prepainted(|children, _, _| {
                        assert_eq!(children.len(), 2);
                        assert_eq!(children[0].size.height, px(0.));
                        assert_eq!(children[1].size.height, px(0.));
                    })
            })
        },
    );
}

#[test]
fn only_fresh_changes_flash_and_reduced_motion_disables_the_flash() {
    let mut app = packages(Page::Installed);
    app.platform.set_system_motion(false);
    app.settings.reduce_motion = false;
    app.ui.reveal_selection = true;
    app.page_changed -= Duration::from_secs(2);
    let mut f = Fixture::new(app, WIDE);
    assert!(!f.read_app(|app| app.ui.reveal_selection));
    let flash = |f: &mut Fixture| {
        let success = f
            .root
            .read_with(&f.cx, |view, _| view.skin.palette.success)
            .expect("palette");
        f.cx.update(|window, _| {
            window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.bounds.size.width.0 > 800. * window.scale_factor())
                .filter_map(|quad| quad.background.as_solid())
                .find(|color| {
                    color.h == success.h
                        && color.s == success.s
                        && color.l == success.l
                        && color.a > 0.
                })
                .map(|color| color.a)
        })
    };
    f.change_app(|app| {
        let now = Instant::now();
        app.flashes
            .insert(app.rows[0].identity(), now - Duration::from_millis(250));
        app.flashes
            .insert(app.rows[1].identity(), now - Duration::from_secs(2));
    });
    let alpha = flash(&mut f).expect("fresh change");
    assert!(alpha > 0. && alpha <= 0.151, "{alpha}");
    f.change_app(|app| app.settings.reduce_motion = true);
    assert_eq!(flash(&mut f), None);
    f.change_app(|app| {
        app.settings.reduce_motion = false;
        app.flashes.remove(&app.rows[0].identity());
    });
    assert_eq!(flash(&mut f), None);
}

#[test]
fn an_expired_flash_leaves_the_selected_row_filled() {
    let mut app = packages(Page::Installed);
    app.settings.style = Style::Retro;
    app.settings.reduce_motion = false;
    app.platform.set_system_motion(false);
    app.page_changed -= Duration::from_secs(2);
    app.selected = Some(app.rows[1].identity());
    app.flashes.insert(
        app.rows[1].identity(),
        Instant::now() - Duration::from_secs(2),
    );
    let mut f = Fixture::new(app, WIDE);
    let fill = f
        .root
        .read_with(&f.cx, |v, _| v.skin.palette.deep)
        .expect("selection");
    assert!(row_fill(&mut f, "beta", fill) > 0.8);
}

// Installed state can change while the identity stays the same. Before a
// redraw the old listener runs. After a redraw GPUI carries the pending press
// to the new listener if the control still has the same element ID.
fn refresh_during_install_press(redraw: bool) {
    let mut app = app(
        Page::Search,
        json!([
            {"kind":"package","name":"alpha","source":"apt","candidate":"2"}
        ]),
    );
    app.query = "alpha".into();
    app.result_query = app.query.clone();
    let mut f = Fixture::new(app, WIDE);
    let at = f.control("Install alpha from APT").center();
    f.cx.simulate_mouse_move(at, None, Modifiers::default());
    f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    f.root
        .update(&mut f.cx, |view, _, _| {
            // A refresh now reports this same package as installed.
            view.app.c().set_rows(
                json!([
                    {"kind":"package","name":"alpha","source":"apt","candidate":"2","installed":"2"}
                ])
                .to_string()
                .into(),
            );
            view.app.react();
        })
        .expect("new installed version");
    if redraw {
        f.draw();
        assert!(f.button_enabled("Remove alpha from APT"));
    }
    f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    assert!(
        f.read_app(|app| app.active_rows.is_empty() && !app.page_open && app.selected.is_none()),
        "release must not propose removal or open the row underneath"
    );
    f.draw();
    f.click("Remove alpha from APT");
    f.read_app(|app| assert!(app.active_rows.contains(&app.rows[0].identity())));
}

#[test]
fn an_install_press_cannot_become_a_remove_before_repaint() {
    refresh_during_install_press(false);
}

#[test]
fn an_install_press_cannot_become_a_remove_after_repaint() {
    refresh_during_install_press(true);
}

#[test]
fn a_filtered_check_without_rows_keeps_the_empty_result_and_last_check() {
    let mut app = app(Page::Clean, json!([]));
    app.page_sources
        .insert(Page::Clean, ["apt".to_owned()].into());
    app.report.checked_at = Some(crate::model::now());
    app.writing = true;
    app.busy = true;
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Label", "Nothing to clean").is_some());
    assert!(f.aria("Label", "Checked just now").is_some());
    assert!(f.button_enabled("Clear filters"));
}

#[test]
fn a_cleanup_position_that_no_longer_points_to_a_task_cannot_be_checked() {
    let mut app = app(
        Page::Clean,
        json!([
            {"kind":"cleanup","name":"cache","source":"apt","cleanup_key":"cache"}
        ]),
    );
    app.refresh_items();
    // Exercise the row renderer with the old item mapping and a failure in
    // the new report. A fresh visible list would filter out that failure.
    app.rows[0].kind = "failure".into();
    let mut f = Fixture::new(app, WIDE);
    let check = f.aria("CheckBox", "Select cache").expect("old position");
    assert_eq!(check["toggled"], "False");
    assert!(check["on_action"].is_null());
    assert!(f.aria("Button", "Clean all").is_none());
}

#[test]
fn a_pull_press_expires_when_the_image_disappears_or_another_job_starts() {
    for change in ["reference", "uninstalled", "busy"] {
        let mut f = Fixture::new(images(), WIDE);
        let at = f.control(PULL).center();
        f.cx.simulate_mouse_move(at, None, Modifiers::default());
        f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        f.root
            .update(&mut f.cx, |view, _, _| match change {
                "reference" => view.app.rows[0].reference = None,
                "uninstalled" => view.app.rows[0].installed = None,
                _ => view.app.busy = true,
            })
            .expect("image was updated");
        f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        assert!(f.read_app(|app| app.active_rows.is_empty()), "{change}");
    }
}

#[test]
fn switching_from_an_ascending_column_starts_the_next_column_ascending() {
    let mut app = packages(Page::Installed);
    app.rows[0].summary = "Writer".into();
    app.rows[1].summary = "Reader".into();
    app.sort = Some((Column::Name, true));
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Label", "Name  ▲").is_some());
    for (heading, first) in [
        ("Summary  ▲", "Installed. beta, APT, Reader"),
        ("Summary  ▼", "Installed. alpha, APT, Writer"),
        ("Summary  ▲", "Installed. beta, APT, Reader"),
    ] {
        let at = f.control("Resize version").center();
        f.cx.simulate_click(point(at.x + px(24.), at.y), Modifiers::default());
        f.draw();
        assert!(f.aria("Label", heading).is_some(), "{heading}");
        let row = f.aria("Button", first).expect("installed package");
        assert_eq!(row["position_in_set"], 1);
        assert_eq!(row["size_of_set"], 2);
    }
}

#[test]
fn a_group_heading_takes_space_only_while_both_sources_are_visible() {
    let mut f = Fixture::new(
        app(
            Page::Installed,
            json!([
                {"kind":"package","name":"editor","source":"apt","installed":"1","same_app_group":"editor"},
                {"kind":"package","name":"middle","source":"apt","installed":"1"},
                {"kind":"package","name":"org.example.Editor","source":"flatpak","installed":"2","same_app_group":"editor"}
            ]),
        ),
        WIDE,
    );
    assert!(f.aria("Label", "APT, Flatpak").is_some());
    let first = f.row("editor");
    let second = f.row("org.example.Editor");
    assert_eq!(first.size.height, second.size.height + px(36.));
    assert_eq!(first.bottom(), second.top());
    assert_eq!(second.bottom(), f.row("middle").top());
    f.change_app(|app| {
        app.page_sources
            .insert(Page::Installed, ["apt".to_owned()].into());
        app.invalidate();
    });
    assert!(f.aria("Label", "APT, Flatpak").is_none());
    assert_eq!(f.row("editor").size.height, second.size.height);
    assert_eq!(f.row("editor").bottom(), f.row("middle").top());
}

#[test]
fn unsupported_sources_do_not_report_success_or_offer_failure_details() {
    let mut app = app(Page::Updates, json!([]));
    app.c().set_report_state(
        r#"{"phase":"unsupported","failures":[],"successful_sources":[]}"#.into(),
    );
    app.react();
    let mut f = Fixture::new(app, WIDE);
    assert!(f.aria("Label", "None of your sources work here").is_some());
    assert!(f.aria("Label", "You're up to date").is_none());
    assert!(f.aria("Button", "Details").is_none());
    assert!(f.button_enabled("Refresh"));
}

#[test]
fn a_source_filter_can_hide_all_cleanup_tasks_without_hiding_the_check_time() {
    let mut app = app(
        Page::Clean,
        json!([{"kind":"cleanup","name":"cache","source":"apt","cleanup_key":"cache"}]),
    );
    app.report.checked_at = Some(crate::model::now());
    app.page_sources
        .insert(Page::Clean, ["flatpak".to_owned()].into());
    let mut f = Fixture::new(app, WIDE);
    assert!(f
        .aria("Label", "No results from selected sources")
        .is_some());
    assert!(f.aria("Label", "Checked just now").is_some());
    assert!(f.aria("Label", "Nothing to clean").is_none());
    assert!(f.button_enabled("Clear filters"));
}

fn start_update(app: &mut App) {
    let row = &app.rows[0];
    let progress = json!({
        "label":"Updating alpha…", "total":1,
        "targets":[{"source":row.source, "name":row.name, "scope":row.scope,
                    "architecture":row.architecture, "reference":row.reference, "remote":row.remote}]
    });
    app.c().set_busy(true);
    app.c().set_writing(true);
    app.c().set_progress(progress.to_string().into());
    app.react();
}

#[test]
fn a_write_starting_before_release_blocks_a_second_remove_or_pull() {
    for target in ["Remove alpha from APT", PULL] {
        let app = if target == PULL {
            images()
        } else {
            packages(Page::Installed)
        };
        let mut f = Fixture::new(app, WIDE);
        let at = f.control(target).center();
        f.cx.simulate_mouse_move(at, None, Modifiers::default());
        f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        // A queued job can start without a local press on this row. Other
        // packages can still queue actions, so the busy flag alone is not enough.
        f.root
            .update(&mut f.cx, |view, _, _| {
                start_update(&mut view.app);
                assert!(view.app.can_act());
            })
            .expect("start queued change before repaint");
        f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        f.draw();
        assert!(f.read_app(|app| app.active_rows.is_empty()), "{target}");
        assert!(f.button_enabled("Cancel updating alpha"));
        assert!(f.aria("Button", target).is_none());
    }
}

#[test]
fn only_an_actionable_selection_highlights_remove() {
    let mut f = Fixture::new(packages(Page::Installed), WIDE);
    f.keys("ctrl-l home");
    f.draw();
    let p = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("action colors");
    for (checking, retained) in [(false, false), (true, false), (false, true)] {
        f.change_app(|app| {
            app.checking_updates = checking;
            app.retained = retained.then(|| app.rows.clone());
        });
        let button = "Remove alpha from APT";
        let enabled = !checking && !retained;
        assert_eq!(f.button_enabled(button), enabled);
        let area = f.control(button);
        f.cx.update(|window, _| {
            let bounds = area.scale(window.scale_factor());
            let ink = icons(window)
                .into_iter()
                .find(|i| bounds.contains(&i.bounds.center()))
                .and_then(|i| i.color.as_solid())
                .expect("remove icon");
            // Disabled controls also dim the whole button.
            assert_eq!(ink.alpha(1.), if enabled { p.danger } else { p.muted });
        });
    }
}

#[test]
fn matching_package_identities_do_not_highlight_two_rows() {
    let mut f = Fixture::new(
        app(
            Page::Installed,
            json!([
                {"kind":"package","source":"apt","name":"editor","installed":"1","summary":"First"},
                {"kind":"package","source":"apt","name":"editor","installed":"2","summary":"Second"}
            ]),
        ),
        WIDE,
    );
    f.keys("ctrl-l home");
    f.draw();
    for (summary, selected) in [("First", true), ("Second", false)] {
        let label = format!("Installed. editor, APT, {summary}");
        let row = f.aria("Button", &label).expect("package row");
        assert_eq!(row["selected"], selected, "{label}");
    }
}

#[test]
fn the_list_focus_border_follows_keyboard_navigation() {
    let mut f = Fixture::new(packages(Page::Installed), WIDE);
    let p = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("border colors");
    for (keys, expected) in [("ctrl-l", p.line), ("home", p.accent), ("ctrl-f", p.line)] {
        f.keys(keys);
        f.draw();
        let first = f.row("alpha");
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let panel = window
                .painted_quads()
                .into_iter()
                .find(|q| {
                    q.bounds.contains(&first.center().scale(scale))
                        // Nine pixels for the scroll track and two for the border.
                        && q.bounds.size.width == (first.size.width + px(11.)).scale(scale)
                        && q.border_widths.left.0 > 0.
                })
                .expect("list panel around the rows");
            assert_eq!(panel.border_color, expected, "{keys}");
        });
    }
}

#[test]
fn releasing_cancel_after_the_update_finishes_leaves_the_new_search_running() {
    for control in ["Cancel updating alpha", "Cancel"] {
        let result = |version: &str| {
            json!([{"kind":"package","name":"alpha","source":"apt",
                "installed":version,"candidate":"2"}])
        };
        let mut app = app(Page::Search, result("1"));
        app.query = "alpha".into();
        app.result_query = app.query.clone();
        start_update(&mut app);
        let mut f = Fixture::new(app, WIDE);
        let at = f.control(control).center();
        f.cx.simulate_mouse_move(at, None, Modifiers::default());
        f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        let status = f
            .root
            .update(&mut f.cx, |view, _, _| {
                let app = &mut view.app;
                app.c().set_writing(false);
                app.c().set_busy(false);
                app.c().set_progress("{}".into());
                app.react();
                // The automatic reload has already streamed the updated package
                // back to the same position, but GPUI still has the old listener.
                app.c().set_rows(result("2").to_string().into());
                app.react();
                assert!(app.reading);
                assert!(app.retained.is_none());
                app.ctl.status().to_string()
            })
            .expect("refresh search after a write");
        f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        assert_eq!(
            f.read_app(|app| app.ctl.status().to_string()),
            status,
            "stale {control}"
        );
        f.draw();
        assert!(f.button_enabled("Remove alpha from APT"));
        f.click("Cancel");
        assert_ne!(f.read_app(|app| app.ctl.status().to_string()), status);
    }
}

#[test]
fn a_checkbox_press_does_not_follow_a_replacement_architecture() {
    // The sort also puts editor first on screen but second in the report.
    let update = |arch: &str| {
        json!([
            {"kind":"package","name":"viewer","source":"apt","installed":"1","candidate":"2","update":"available"},
            {"kind":"package","name":"editor","architecture":arch,"source":"apt",
             "installed":"1","candidate":"2","update":"available"}
        ])
    };
    for redraw in [false, true] {
        let mut app = app(Page::Updates, update("amd64"));
        app.sort = Some((Column::Name, true));
        let mut f = Fixture::new(app, WIDE);
        assert!(f.row("editor").top() < f.row("viewer").top());
        let at = f.control("Select editor").center();
        f.cx.simulate_mouse_move(at, None, Modifiers::default());
        f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
        f.root
            .update(&mut f.cx, |view, _, _| {
                view.app.c().set_rows(update("i386").to_string().into());
                view.app.react();
            })
            .expect("replace the package under the pointer");
        if redraw {
            f.draw();
        }
        f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
        f.draw();
        assert_eq!(
            f.aria("CheckBox", "Select editor").expect("new row")["toggled"],
            "True"
        );
        assert!(f.read_app(|app| app.selected.is_none()));
        f.click("Select editor");
        f.read_app(|app| {
            assert_eq!(app.rows[1].architecture, "i386");
            assert_eq!(app.unchecked, HashSet::from([app.rows[1].identity()]));
        });
    }
}

fn scrolling_packages() -> (Fixture, gpui::ListState) {
    let rows: Vec<_> = (0..100)
        .map(|i| {
            json!({
                "kind":"package","name":format!("tool-{i:02}"),"source":"apt",
                "installed":"1","candidate":"2","update":"available"
            })
        })
        .collect();
    let f = Fixture::new(app(Page::Installed, rows.into()), WIDE);
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.list.clone())
        .expect("package list");
    (f, list)
}

#[test]
fn row_height_changes_update_the_whole_scroll_range_and_keep_the_anchor() {
    use crate::settings::{Density, TextSize};
    let (mut f, list) = scrolling_packages();
    let anchor = gpui::ListOffset {
        item_ix: 45,
        offset_in_item: px(7.),
    };
    list.scroll_to(anchor);
    f.draw();
    for (density, text, height) in [
        (Density::Normal, TextSize::Normal, 60.),
        (Density::Compact, TextSize::Normal, 50.),
        (Density::Normal, TextSize::Larger, 75.),
    ] {
        f.change_app(|app| {
            app.settings.density = density;
            app.settings.text_size = text;
        });
        assert_eq!(list.logical_scroll_top(), anchor);
        let viewport = list.viewport_bounds();
        let row = f.row("tool-45");
        assert_eq!(row.top(), viewport.top() - px(7.));
        assert_eq!(row.size.height, px(height));
        // Include the unseen rows. A correct visible row can still have a
        // scrollbar that uses the previous density for the rest of the list.
        assert_eq!(
            list.max_offset_for_scrollbar().y + viewport.size.height,
            px(100. * height)
        );
    }
    // Keep the zoom and viewport fixed. A width change would replace all
    // the height estimates before the new scrollbar range could be read.
    f.change_app(|app| {
        app.rows.truncate(80);
        app.invalidate();
    });
    assert_eq!(list.logical_scroll_top(), anchor);
    assert_eq!(
        list.max_offset_for_scrollbar().y + list.viewport_bounds().size.height,
        px(80. * 75.)
    );
}

#[test]
fn shrinking_past_the_anchor_shows_the_tail_but_a_new_page_starts_at_the_top() {
    let (mut f, list) = scrolling_packages();
    list.scroll_to_end();
    f.draw();
    assert!(list.logical_scroll_top().item_ix > 40);
    f.change_app(|app| {
        app.rows.truncate(40);
        app.invalidate();
    });
    assert_eq!(list.item_count(), 40);
    assert!(list.logical_scroll_top().item_ix > 0);
    assert_eq!(f.row("tool-39").bottom(), list.viewport_bounds().bottom());
    // A page switch has to reset the offset even with identical results.
    f.change_app(|app| {
        app.page = Page::Updates;
        app.invalidate();
    });
    assert_eq!(list.logical_scroll_top(), gpui::ListOffset::default());
    assert_eq!(f.row("tool-00").top(), list.viewport_bounds().top());
    assert!(f.button_enabled("Update all"));
}

fn row_fill(f: &mut Fixture, name: &str, ink: gpui::Hsla) -> f32 {
    let row = f.row(name);
    f.cx.update(|window, _| {
        let row = row.scale(window.scale_factor());
        window
            .painted_quads()
            .iter()
            .filter(|q| {
                q.background.as_solid() == Some(ink)
                    && q.bounds.size.width.0 > row.size.width.0 * 0.8
            })
            .map(|q| {
                let top = q
                    .bounds
                    .top()
                    .0
                    .max(q.content_mask.bounds.top().0)
                    .max(row.top().0);
                let bottom = q
                    .bounds
                    .bottom()
                    .0
                    .min(q.content_mask.bounds.bottom().0)
                    .min(row.bottom().0);
                (bottom - top).max(0.) / row.size.height.0
            })
            .fold(0., f32::max)
    })
}

#[test]
fn tiger_alternates_unselected_rows_in_both_appearances_and_follows_the_accent() {
    use crate::ui::skin::{lerp, lighter, rgb};
    for (appearance, tinted) in [
        (Appearance::Light, false),
        (Appearance::Dark, false),
        (Appearance::Light, true),
    ] {
        let mut app = packages(Page::Installed);
        app.settings.style = Style::Aqua;
        app.settings.appearance = appearance;
        app.settings.tint_backgrounds = tinted;
        let mut f = Fixture::new(app, WIDE);
        let p = f
            .root
            .read_with(&f.cx, |v, _| v.skin.palette)
            .expect("Tiger palette");
        let stripe = match (appearance, tinted) {
            (Appearance::Dark, _) => lighter(p.surface, 0.05),
            (_, true) => lerp(gpui::Hsla::white(), p.tint, 0.08),
            _ => rgb(0xedf3fe),
        };
        assert_eq!(row_fill(&mut f, "alpha", stripe), 0.);
        assert!(
            row_fill(&mut f, "beta", stripe) > 0.8,
            "{appearance:?}, tinted {tinted}"
        );
        f.keys("ctrl-l end");
        f.draw();
        assert_eq!(row_fill(&mut f, "beta", stripe), 0.);
    }
}

#[test]
fn moving_selection_changes_row_ink_only_after_crossing_the_midpoint() {
    use gpui::{div, ParentElement};
    // Sample both directions at exact positions, including the instant
    // when the spring is halfway between two rows.
    for (position, highlighted, fills) in [
        (0., false, 0),
        (0.5, false, 1),
        (0.75, true, 1),
        (1.25, true, 1),
        (1.5, false, 1),
        (2., false, 0),
    ] {
        let mut app = packages(Page::Installed);
        app.settings.style = Style::Retro;
        app.settings.appearance = Appearance::Light;
        paint_list(
            app,
            [800., 60.],
            move |view, window, cx| {
                let cols = Columns::new(&view.app, 800.);
                div()
                    .size_full()
                    .child(view.package_row(1, cols, 60., Some(position), window, cx))
            },
            |view, window| {
                let p = view.skin.palette;
                let lines = window.painted_underlines();
                assert!(lines.len() >= 3, "name, source and version");
                if highlighted {
                    let selected = view.skin.selected_ink().expect("solid selection");
                    assert!(lines.iter().all(|l| l.color == selected), "{position}");
                } else {
                    assert!(lines.iter().any(|l| l.color == p.ink), "{position}");
                    assert!(lines.iter().any(|l| l.color == p.muted), "{position}");
                }
                let painted = window
                    .painted_quads()
                    .into_iter()
                    .filter(|q| q.background.as_solid() == Some(p.deep))
                    .count();
                assert_eq!(painted, fills, "{position}");
            },
        );
    }
}

// GPUI exposes layout outlines only in debug builds. At exactly one row
// away, the fill itself is clipped out, but an unnecessary clip container
// still takes a layout and paint pass. Compare it with the stationary row.
#[cfg(debug_assertions)]
#[test]
fn only_rows_overlapping_the_moving_selection_lay_out_an_overlay() {
    use gpui::{div, ParentElement};
    let outlines = |position| {
        paint_list(
            packages(Page::Installed),
            [800., 60.],
            move |view, window, cx| {
                let cols = Columns::new(&view.app, 800.);
                div()
                    .size_full()
                    .debug_below()
                    .child(view.package_row(1, cols, 60., position, window, cx))
            },
            |_, window| {
                window
                    .painted_quads()
                    .iter()
                    .filter(|q| q.border_color == gpui::red())
                    .count()
            },
        )
    };
    let resting = outlines(None);
    assert!(resting > 0);
    assert!(outlines(Some(0.5)) > resting);
    assert_eq!(outlines(Some(0.)), resting);
    assert_eq!(outlines(Some(2.)), resting);
}

#[test]
fn selection_glides_between_rows_and_snaps_when_motion_is_reduced() {
    let mut app = packages(Page::Installed);
    app.settings.style = Style::Retro;
    app.settings.reduce_motion = false;
    app.platform.set_system_motion(false);
    app.page_changed -= Duration::from_secs(1);
    let mut f = Fixture::new(app, WIDE);
    let ink = f
        .root
        .read_with(&f.cx, |v, _| v.skin.palette.deep)
        .expect("selection ink");
    f.keys("ctrl-l home");
    f.draw();
    assert!(row_fill(&mut f, "alpha", ink) > 0.8);
    f.keys("down");
    f.draw();
    f.cx.cx.executor().advance_clock(Duration::from_millis(35));
    f.draw();
    let old = row_fill(&mut f, "alpha", ink);
    let new = row_fill(&mut f, "beta", ink);
    assert!(old > 0.05 && new > 0.05 && old + new < 1.05, "{old}, {new}");
    f.cx.cx.executor().advance_clock(Duration::from_secs(1));
    f.draw();
    assert_eq!(row_fill(&mut f, "alpha", ink), 0.);
    assert!(row_fill(&mut f, "beta", ink) > 0.8);
    f.change_app(|app| app.settings.reduce_motion = true);
    f.keys("home");
    f.draw();
    assert!(row_fill(&mut f, "alpha", ink) > 0.8);
    assert_eq!(row_fill(&mut f, "beta", ink), 0.);
}

#[test]
fn home_and_end_do_not_sweep_selection_across_unrelated_packages() {
    let mut app = app(
        Page::Installed,
        json!([
            {"kind":"package","source":"apt","name":"alpha","installed":"1"},
            {"kind":"package","source":"apt","name":"beta","installed":"1"},
            {"kind":"package","source":"apt","name":"gamma","installed":"1"}
        ]),
    );
    app.settings.style = Style::Retro;
    app.platform.set_system_motion(false);
    app.settings.reduce_motion = false;
    app.page_changed -= Duration::from_secs(1);
    let mut f = Fixture::new(app, WIDE);
    let ink = f
        .root
        .read_with(&f.cx, |v, _| v.skin.palette.deep)
        .expect("highlight");
    f.keys("ctrl-l home");
    f.draw();
    for (key, destination) in [("end", "gamma"), ("home", "alpha")] {
        f.keys(key);
        for ms in [0, 35, 120] {
            f.cx.cx.executor().advance_clock(Duration::from_millis(ms));
            f.draw();
            assert!(row_fill(&mut f, destination, ink) > 0.8, "{key} +{ms}");
            assert_eq!(row_fill(&mut f, "beta", ink), 0.);
        }
    }
}

#[test]
fn row_commands_hold_position_when_selection_and_focus_change() {
    for style in Style::ALL {
        let mut app = packages(Page::Installed);
        app.settings.style = style;
        let mut f = Fixture::new(app, WIDE);
        let before = f.control("Remove alpha from APT");
        f.keys("ctrl-l home");
        f.draw();
        let focused = f.control("Remove alpha from APT");
        assert_eq!(
            before, focused,
            "keyboard selection moved a {style:?} action"
        );
        f.keys("down");
        f.draw();
        assert_eq!(before, f.control("Remove alpha from APT"));
    }
}

#[test]
fn the_updates_heading_separates_ready_waiting_and_kept_packages() {
    let until = pkgdeck_core::release_wait::now() + 3600;
    let app = app(
        Page::Updates,
        json!([
            {"kind":"package","name":"kernel","source":"apt","installed":"1","update":"kept_back"},
            {"kind":"package","name":"player","source":"apt","installed":"1","candidate":"2","update":"available","waiting_until":until}
        ]),
    );
    let mut f = Fixture::new(app, WIDE);
    assert_eq!(f.read_app(super::heading_text), "1 waiting, 1 kept back");
    for name in [
        "Select all tasks",
        "Select all",
        "Select none",
        "Update all",
    ] {
        assert!(
            f.cx.debug_bounds(name).is_none(),
            "{name} appeared without an eligible update"
        );
    }
    f.change_app(|app| {
        app.rows[1].waiting_until = None;
        app.invalidate();
    });
    assert_eq!(f.read_app(super::heading_text), "1 update, 1 kept back");
    assert!(f.button_enabled("Update all"));
    f.control("Select all tasks");
}

#[test]
fn the_focus_ring_follows_only_the_keyboard_selected_package() {
    let mut app = packages(Page::Installed);
    app.settings.text_size = crate::settings::TextSize::Larger;
    let mut f = Fixture::new(app, [1500., 1000.]);
    let ring = |f: &mut Fixture, name| {
        let button = f.control(name);
        f.cx.update(|w, _| {
            let bounds = button.scale(w.scale_factor());
            // GPUI represents the square focus border as clipped fills.
            w.painted_quads().into_iter().any(|q| {
                q.bounds == bounds
                    && q.content_mask.bounds.left() == bounds.left()
                    && q.content_mask.bounds.size.width == px(2.).scale(w.scale_factor())
            })
        })
    };
    let before = f.control("Remove alpha from APT");
    f.keys("ctrl-l home");
    f.draw();
    assert!(ring(&mut f, "alpha"));
    assert!(!ring(&mut f, "beta"));
    assert_eq!(before, f.control("Remove alpha from APT"));
    f.keys("ctrl-f");
    f.draw();
    assert!(!ring(&mut f, "alpha"));
    f.click("beta");
    assert_eq!(f.read_app(App::selected_index), Some(1));
    assert!(!ring(&mut f, "beta"));
}

#[test]
fn the_selection_follows_a_package_that_moves_one_place_when_filtering() {
    let mut app = app(
        Page::Installed,
        json!([
            {"kind":"package","source":"apt","name":"alpha","installed":"1"},
            {"kind":"package","source":"apt","name":"beta","installed":"1"},
            {"kind":"package","source":"apt","name":"delta","installed":"1"}
        ]),
    );
    app.settings.style = Style::Retro;
    app.platform.set_system_motion(false);
    app.settings.reduce_motion = false;
    app.page_changed -= Duration::from_secs(1);
    let mut f = Fixture::new(app, WIDE);
    let ink = f
        .root
        .read_with(&f.cx, |v, _| v.skin.palette.deep)
        .expect("highlight");
    f.keys("ctrl-l home down");
    f.draw();
    f.cx.cx.executor().advance_clock(Duration::from_secs(1));
    f.draw();
    assert!(row_fill(&mut f, "beta", ink) > 0.8);
    for (filter, other) in [("e", "delta"), ("", "alpha")] {
        f.change_app(|app| app.set_filter(filter));
        for ms in [0, 35, 120] {
            f.cx.cx.executor().advance_clock(Duration::from_millis(ms));
            f.draw();
            assert_eq!(row_fill(&mut f, other, ink), 0., "{other} at {ms} ms");
            assert!(row_fill(&mut f, "beta", ink) > 0.8);
        }
    }
}

#[test]
fn a_pending_update_leaves_room_for_the_clock_and_remove_at_medium_width() {
    let mut shifted = Vec::new();
    for style in Style::ALL {
        let mut app = packages(Page::Installed);
        app.settings.style = style;
        app.settings.text_size = crate::settings::TextSize::Larger;
        app.rows[0].update = "available".into();
        app.rows[0].waiting_until = Some(u64::MAX);
        let mut f = Fixture::new(app, [900., 650.]);
        let first = f.control("Remove alpha from APT");
        let second = f.control("Remove beta from APT");
        let row = f.row("alpha");
        let width = f
            .root
            .read_with(&f.cx, |view, _| view.list_width)
            .expect("list width");
        assert!((560. ..640.).contains(&width), "{style:?} {width}");
        if first.right() != second.right() || (row.right() - first.right() - px(15.)).abs() > px(1.)
        {
            shifted.push((
                style,
                row.right() - first.right(),
                row.right() - second.right(),
            ));
        }
    }
    assert!(
        shifted.is_empty(),
        "misaligned package actions: {shifted:?}"
    );
}

#[test]
fn status_and_both_image_actions_cannot_extend_into_the_scrollbar() {
    let mut app = images();
    app.settings.style = Style::Retro;
    app.settings.text_size = crate::settings::TextSize::Larger;
    app.rows[0].update = "available".into();
    app.rows[0].waiting_until = Some(u64::MAX);
    let mut f = Fixture::new(app, [900., 650.]);
    let a = f.control(PULL);
    let b = f.control("Pull beta from Podman images, User");
    assert_eq!(a.right(), b.right(), "same action column for all rows");
    let remove = f.control("Remove alpha from Docker images, User");
    assert!(remove.right() + px(14.) <= f.row("alpha").right());

    // The status must not push the version out from under its heading.
    let rows = [f.row("alpha"), f.row("beta")];
    let divider = f.control("Resize version");
    f.underline();
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        let lines = window.painted_underlines();
        let bar = divider.scale(scale);
        let heading = lines
            .iter()
            .filter(|l| {
                l.bounds.left() >= bar.right()
                    && l.bounds.top() >= bar.top()
                    && l.bounds.bottom() <= bar.bottom()
            })
            .map(|l| l.bounds.left().0)
            .min_by(f32::total_cmp)
            .expect("Version heading");
        for row in rows {
            let bounds = row.scale(scale);
            let version = lines
                .iter()
                .filter(|l| bounds.contains(&l.bounds.center()))
                .map(|l| l.bounds.left().0)
                .max_by(f32::total_cmp)
                .expect("version");
            assert!(
                (version - heading).abs() <= 1.,
                "version {version}, heading {heading}"
            );
        }
    });
}

#[test]
fn resizing_a_column_keeps_its_divider_under_the_pointer() {
    let mut shifted = Vec::new();
    for style in Style::ALL {
        for text in [
            crate::settings::TextSize::Normal,
            crate::settings::TextSize::Larger,
        ] {
            let mut app = packages(Page::Updates);
            app.settings.style = style;
            app.settings.text_size = text;
            let mut f = Fixture::new(app, WIDE);
            let from = f.control("Resize name").center();
            let to = point(from.x + px(35.), from.y);
            f.cx.simulate_mouse_move(from, None, Modifiers::none());
            f.cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
            f.cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
            f.cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
            f.draw();
            let after = f.control("Resize name").center();
            if after.x != to.x {
                shifted.push((style, text, after.x - to.x));
            }
        }
    }
    assert!(
        shifted.is_empty(),
        "divider moved away from the pointer: {shifted:?}"
    );
}

#[test]
fn a_sliding_highlight_never_leaves_white_letters_on_a_white_row() {
    use gpui::{div, ParentElement};

    for style in [Style::Retro, Style::Luna, Style::Aqua, Style::Liquid] {
        // Both directions, just before and after the selection changes rows.
        for delta in [-0.52_f32, -0.5, -0.48, 0.48, 0.5, 0.52] {
            for (width, height) in [(800., 50.), (480., 78.)] {
                let mut app = packages(Page::Installed);
                app.settings.style = style;
                app.settings.appearance = Appearance::Light;
                app.selected = Some(app.rows[1].identity());
                paint_list(
                    app,
                    [width, height],
                    move |view, window, cx| {
                        let cols = Columns::new(&view.app, width);
                        div().size_full().child(view.package_row(
                            1,
                            cols,
                            height,
                            Some(1. + delta),
                            window,
                            cx,
                        ))
                    },
                    |view, w| {
                        let selected = view.skin.selected_ink().expect("opaque selection");
                        let face = w
                            .painted_quads()
                            .into_iter()
                            .find(|q| {
                                q.bounds.size.width.0 > width - 40.
                                    && (q.background.as_solid() == Some(view.skin.palette.deep)
                                        || (style == Style::Aqua
                                            && q.background.as_solid().is_none()))
                            })
                            .expect("sliding face");
                        let lines = w.painted_underlines();
                        assert!(lines.len() >= 3);
                        for line in lines {
                            // Sample the letters above the baseline, not just their underline.
                            for dy in [2., 10.] {
                                let mut at = line.bounds.center();
                                at.y.0 -= dy;
                                let filled = face.bounds.contains(&at)
                                    && face.content_mask.bounds.contains(&at);
                                assert_eq!(filled, delta.abs() <= 0.5, "{style:?} {delta} {at:?}");
                                assert_eq!(
                                    filled,
                                    line.color == selected,
                                    "{style:?} {delta} {at:?}"
                                );
                            }
                        }
                    },
                );
            }
        }
    }
}

fn animated_rows(style: Style, appearance: Appearance) -> (Fixture, gpui::Hsla) {
    let mut app = app_with(
        Page::Installed,
        style,
        appearance,
        Value::Array(
            (0..5)
                .map(|i| {
                    json!({
                        "kind":"package", "source":"apt", "name":format!("row{i}"), "installed":"1"
                    })
                })
                .collect(),
        ),
    );
    app.platform.set_system_motion(false);
    app.settings.reduce_motion = false;
    app.page_changed -= Duration::from_secs(1);
    let mut f = Fixture::new(app, WIDE);
    let ink = f
        .root
        .read_with(&f.cx, |v, _| {
            if style == Style::Modern {
                v.skin.palette.selection
            } else {
                v.skin.palette.deep
            }
        })
        .expect("highlight");
    f.keys("ctrl-l home");
    f.draw();
    (f, ink)
}

#[test]
fn a_jump_resets_the_repeat_interval_for_the_next_step() {
    let (mut f, ink) = animated_rows(Style::Retro, Appearance::Dark);
    f.keys("down");
    f.draw();
    f.cx.cx.executor().advance_clock(Duration::from_millis(20));
    f.keys("end");
    f.draw();
    f.cx.cx.executor().advance_clock(Duration::from_millis(20));
    f.keys("up");
    f.draw();
    assert_eq!(f.read_app(|a| a.selected_index()), Some(3));
    assert!(row_fill(&mut f, "row4", ink) > 0.8);
}

#[test]
fn steady_key_repeats_stay_in_step_between_display_frames() {
    let (mut f, ink) = animated_rows(Style::Modern, Appearance::Light);
    let clock = f.cx.cx.executor().clone();
    // Four presses 90 ms apart. At 60 Hz the frames that show these steps
    // arrive 83, 100 and 83 ms apart. The input rate stays the same.
    let mut previous_delay = 0;
    for (row, delay) in [10, 3, 13, 6].into_iter().enumerate() {
        clock.advance_clock(Duration::from_millis(90 - previous_delay));
        f.cx.update(|window, cx| {
            window.dispatch_keystroke(gpui::Keystroke::parse("down").expect("arrow key"), cx);
            // Test windows draw when this update returns.
            clock.advance_clock(Duration::from_millis(delay));
        });
        f.draw();
        let fill = row_fill(&mut f, &format!("row{}", row + 1), ink);
        if row == 0 {
            assert!(fill < 0.5);
        } else {
            assert!(fill > 0.8, "repeat {row} fell behind: {fill}");
        }
        previous_delay = delay;
    }
}

#[test]
fn a_slow_arrow_repeat_only_paints_the_two_rows_in_transit() {
    for style in [Style::Modern, Style::Retro] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let (mut f, ink) = animated_rows(style, appearance);
            for (key, start) in [("down", 0usize), ("up", 4)] {
                for offset in 1..5 {
                    let current = start.abs_diff(offset);
                    let previous = start.abs_diff(offset - 1);
                    f.keys(key);
                    f.draw();
                    assert!(row_fill(&mut f, &format!("row{previous}"), ink) > 0.8);
                    for ms in [16, 16, 16, 16, 16, 16, 5] {
                        for row in 0..5 {
                            if row != previous && row != current {
                                assert_eq!(row_fill(&mut f, &format!("row{row}"), ink), 0.,
                                    "{style:?} {appearance:?}: row {row} painted after {key} to {current}");
                            }
                        }
                        f.cx.cx.executor().advance_clock(Duration::from_millis(ms));
                        f.draw();
                    }
                }
                f.cx.cx.executor().advance_clock(Duration::from_secs(1));
                f.draw();
            }
        }
    }
}

#[test]
fn rapid_arrow_repeats_keep_the_highlight_within_one_step_of_the_selection() {
    let (mut f, ink) = animated_rows(Style::Retro, Appearance::Dark);
    for (key, from, to) in [("down", 0_usize, 4_usize), ("up", 4, 0)] {
        for offset in 1..=4 {
            let current = from.abs_diff(offset);
            f.keys(key);
            f.draw();
            assert_eq!(f.read_app(|app| app.selected_index()), Some(current));
            // Hold the arrow key at 50 repeats a second. No part of the
            // highlight should be left on a package two steps away.
            if offset > 1 {
                assert!(row_fill(&mut f, &format!("row{current}"), ink) > 0.8);
            }
            for row in 0_usize..5 {
                if row.abs_diff(current) > 1 {
                    assert_eq!(
                        row_fill(&mut f, &format!("row{row}"), ink),
                        0.,
                        "row {row} still highlighted after {key} to {current}"
                    );
                }
            }
            f.cx.cx.executor().advance_clock(Duration::from_millis(20));
            f.draw();
        }
        f.cx.cx.executor().advance_clock(Duration::from_secs(1));
        f.draw();
        assert!(row_fill(&mut f, &format!("row{to}"), ink) > 0.8);
    }
}

#[test]
fn a_pause_between_steps_restores_the_glide_after_keyboard_repeat() {
    for pause in [99, 100] {
        let (mut f, ink) = animated_rows(Style::Retro, Appearance::Dark);
        f.keys("down");
        f.draw();
        f.cx.cx.executor().advance_clock(Duration::from_millis(20));
        f.draw();
        f.keys("up");
        f.draw();
        assert_eq!(row_fill(&mut f, "row1", ink), 0.);
        f.cx.cx
            .executor()
            .advance_clock(Duration::from_millis(pause));
        f.draw();
        f.keys("down");
        f.draw();
        if pause < 100 {
            assert!(row_fill(&mut f, "row1", ink) > 0.8);
        } else {
            assert!(row_fill(&mut f, "row0", ink) > 0.8);
        }
    }
}
