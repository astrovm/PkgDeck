use super::*;
use gpui::{Pixels, ScrollHandle};

fn compact(mut app: App) -> (Fixture, ScrollHandle) {
    app.settings.text_size = TextSize::Larger;
    let f = Fixture::new(app, [360., 400.]);
    let scroll = f
        .root
        .read_with(&f.cx, |view, _| view.modal_scroll.clone())
        .expect("dialog");
    assert!(scroll.bounds().size.height > px(0.));
    assert!(scroll.max_offset().y > px(0.));
    (f, scroll)
}

fn press(f: &mut Fixture, key: &str) {
    f.keys(key);
    f.draw();
}

#[track_caller]
fn near(actual: Pixels, expected: Pixels) {
    assert!(
        (actual - expected).abs() < px(0.1),
        "{actual:?} vs {expected:?}"
    );
}

#[test]
fn source_checks_reaches_the_last_diagnostic_then_tab_reveals_retry() {
    let mut app = checks(Page::Installed, "partial");
    let diagnostic = "Reading index\n".repeat(32) + "Last diagnostic";
    app.report.failures[0].detail = Some(diagnostic.clone());
    let (mut f, scroll) = compact(app);
    let area = scroll.bounds();
    let footer = f.control("Copy diagnostics");
    let page = area.size.height * 0.9;
    let end = scroll.max_offset().y;
    assert!(end > page * 2.);
    assert!(frame(&mut f).text(&diagnostic));
    press(&mut f, "tab"); // Close
    let retry = f.control("Retry");
    for (key, distance) in [
        ("ctrl-end", px(0.)),
        ("alt-down", px(0.)),
        ("pagedown", page),
        ("down", page + px(32. * 1.25)),
        ("up", page),
        ("pageup", px(0.)),
        ("up", px(0.)),
        ("end", end),
        ("pagedown", end),
        ("home", px(0.)),
        ("end", end),
    ] {
        press(&mut f, key);
        near(-scroll.offset().y, distance);
    }
    // The single diagnostic ends at the bottom of the body. GPUI records
    // child bounds before scrolling and control bounds after scrolling.
    let body = scroll.bounds_for_item(0).expect("diagnostic body");
    near(body.bottom() + scroll.offset().y, area.bottom());
    near(f.control("Retry").top(), retry.top() - end);
    assert_eq!(f.control("Copy diagnostics"), footer);
    press(&mut f, "tab");
    near(scroll.offset().y, px(0.));
    // Keyboard focus adds a border to the button. It must return to the
    // same line with its whole height visible.
    let focused = f.control("Retry");
    near(focused.top(), retry.top());
    assert!(focused.top() >= area.top() && focused.bottom() <= area.bottom());
}

#[test]
fn review_pages_through_the_summary_then_the_visible_part_of_the_list_in_both_directions() {
    let app = review(json!({
        "summary": "Review\n".repeat(18) + "Last summary line",
        "items": [
            {"title":"First", "preview": "first output\n".repeat(32)},
            {"title":"Second"}, {"title":"Third"}, {"title":"Fourth"},
            {"title":"Last", "preview":"last output"}
        ]
    }));
    let (mut f, scroll) = compact(app);
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.confirmation_list.clone())
        .expect("review list");
    let area = scroll.bounds();
    let end = scroll.max_offset().y;
    let page = area.size.height * 0.9;
    assert!(list.viewport_bounds().top() > area.bottom());
    assert!(list.viewport_bounds().size.height > area.size.height);
    let inner = || -list.scroll_px_offset_for_scrollbar().y;
    let mut at = px(0.);
    while at < end {
        press(&mut f, "pagedown");
        at = (at + page).min(end);
        near(-scroll.offset().y, at);
        near(inner(), px(0.));
    }
    assert!(list.viewport_bounds().bottom() <= area.bottom() + px(1.));
    for (key, distance) in [
        ("pagedown", page),
        ("down", page + px(38. * 1.25)),
        ("up", page),
        ("pageup", px(0.)),
    ] {
        press(&mut f, key);
        near(inner(), distance);
        near(-scroll.offset().y, end);
    }
    // Fractional page and line steps can leave a subpixel remainder at
    // the top. The next key must still reveal the preceding summary.
    list.scroll_by(px(0.01));
    press(&mut f, "pageup");
    near(-scroll.offset().y, end - page);
    near(inner(), px(0.));
    press(&mut f, "end");
    near(-scroll.offset().y, end);
    near(inner(), list.max_offset_for_scrollbar().y);
    let last = f.control("last output");
    for clip in [area, list.viewport_bounds()] {
        assert!(last.top() >= clip.top() && last.bottom() <= clip.bottom());
    }
    press(&mut f, "home");
    near(scroll.offset().y, px(0.));
    near(inner(), px(0.));
    assert!(list.viewport_bounds().top() > area.bottom());
}

#[test]
fn the_repository_editor_keeps_home_end_and_selection_in_a_scrolling_form() {
    let mut app = repositories(true, true);
    app.ui.add_repo = Some(draft(true));
    let (mut f, scroll) = compact(app);
    let start = scroll.offset().y;
    press(&mut f, "home shift-end ctrl-c");
    assert_eq!(clipboard(&mut f), "beta-2");
    near(scroll.offset().y, start);
    press(&mut f, "home right end shift-left ctrl-c");
    assert_eq!(clipboard(&mut f), "2");
    near(scroll.offset().y, start);
    press(&mut f, "shift-tab"); // Close
    press(&mut f, "end");
    near(-scroll.offset().y, scroll.max_offset().y);
}

#[test]
fn a_shorter_review_viewport_limits_pages_and_collapsing_keeps_its_position() {
    let app = review(json!({
        "summary": "Summary line\n".repeat(40),
        "items": [{"title":"Package", "preview":"Output\n".repeat(32)}]
    }));
    let mut f = Fixture::new(app, SIZE);
    let (body, list) = f
        .root
        .read_with(&f.cx, |view, _| {
            (view.modal_scroll.clone(), view.confirmation_list.clone())
        })
        .expect("review");
    let page = list.viewport_bounds().size.height * 0.9;
    assert!(page > px(0.) && list.viewport_bounds().size.height < body.bounds().size.height);
    assert!(body.max_offset().y > px(0.));
    press(&mut f, "end");
    let end = list.max_offset_for_scrollbar().y;
    assert!(end > page);
    press(&mut f, "pageup");
    near(-list.scroll_px_offset_for_scrollbar().y, end - page);
    near(-body.offset().y, body.max_offset().y);
    click(&mut f, "Hide details");
    assert!(body.max_offset().y > px(0.));
    press(&mut f, "home");
    near(body.offset().y, px(0.));
    press(&mut f, "end");
    near(-body.offset().y, body.max_offset().y);
    near(-list.scroll_px_offset_for_scrollbar().y, end - page);
    assert!(f.control("Show details").bottom() <= body.bounds().bottom());
}

// The text selector spans the whole log, even when only a few lines fit.
const LOG: &str = "01\n02\n03\n04\n05\n06\n07\n08\n09\n10\n\
                   11\n12\n13\n14\n15\n16\n17\n18\n19\n20\n\
                   21\n22\n23\n24\n25\n26\n27\n28\n29\n30\n\
                   31\n32\n33\n34\n35\n36\n37\n38\n39\n40";

fn history() -> App {
    let mut entries: Vec<_> = (1..=30)
        .map(|id| json!({"id":id, "state":"finished", "labels":[format!("Job {id}")]}))
        .collect();
    entries.push(json!({"id":31, "state":"failed", "labels":["Latest"], "log":LOG}));
    activity(entries.into())
}

fn activity_list(f: &Fixture) -> gpui::ListState {
    f.root
        .read_with(&f.cx, |view, _| view.activity_list.clone())
        .expect("activity")
}

fn focus_log(f: &mut Fixture) {
    let log = f.control(LOG);
    let start = point(log.left() + px(2.), log.top() + px(5.));
    f.cx.simulate_click(start, Modifiers::default());
    f.draw();
}

#[test]
fn focused_job_scrolls_only_its_output_and_keeps_the_selection() {
    let mut f = Fixture::new(history(), SIZE);
    click(&mut f, "Latest");
    let list = activity_list(&f);
    assert!(list.max_offset_for_scrollbar().y > px(0.));
    focus_log(&mut f);
    let log = f.control(LOG);
    let second = point(log.left() + px(2.), log.top() + px(22.));
    f.cx.simulate_click(second, Modifiers::shift());
    press(&mut f, "ctrl-c");
    assert_eq!(clipboard(&mut f), "01\n");
    let start = f.control(LOG);
    let end = start.size.height - px(162. - 2. * 10.);
    let page = px(162. * 0.9);
    assert!(end > page * 2.);
    for (key, distance) in [
        ("ctrl-end", px(0.)),
        ("alt-down", px(0.)),
        ("up", px(0.)),
        ("pagedown", page),
        ("down", page + px(17.)),
        ("up", page),
        ("pageup", px(0.)),
        ("end", end),
        ("pagedown", end),
        ("down", end),
        ("home", px(0.)),
        ("pageup", px(0.)),
    ] {
        press(&mut f, key);
        near(list.scroll_px_offset_for_scrollbar().y, px(0.));
        near(start.top() - f.control(LOG).top(), distance.round());
    }
    press(&mut f, "ctrl-c");
    assert_eq!(clipboard(&mut f), "01\n");
    press(&mut f, "tab"); // Copy output
    press(&mut f, "pagedown");
    near(
        -list.scroll_px_offset_for_scrollbar().y,
        list.viewport_bounds().size.height * 0.9,
    );
}

#[test]
fn tab_reveals_the_output_viewport_then_copy_and_the_job_header_on_return() {
    let mut app = history();
    app.activity.last_mut().expect("latest").reasons = vec![Some("Step\n".repeat(9))];
    app.expanded.insert(31);
    let mut f = Fixture::new(app, [540., 400.]);
    let list = activity_list(&f);
    let area = list.viewport_bounds();
    press(&mut f, "tab"); // Close
    press(&mut f, "tab"); // Latest
    assert!(f.control(LOG).top() + px(152.) > area.bottom());
    press(&mut f, "tab");
    let top = f.control(LOG).top();
    assert!(top - px(10.) >= area.top() && top + px(152.) <= area.bottom());
    let at = list.scroll_px_offset_for_scrollbar().y;
    assert!(at < px(0.));
    press(&mut f, "end");
    near(f.control(LOG).bottom(), top + px(142.));
    near(list.scroll_px_offset_for_scrollbar().y, at);
    let gap = f.control("Copy output").top() - f.control(LOG).bottom();
    press(&mut f, "tab");
    let button = f.control("Copy output");
    assert!(
        button.bottom() <= area.bottom(),
        "Copy output {button:?}, list {area:?}, offset {:?}",
        list.scroll_px_offset_for_scrollbar()
    );
    press(&mut f, "shift-tab");
    near(
        f.control("Copy output").top() - f.control(LOG).bottom(),
        gap,
    );
    assert!(f.control(LOG).bottom() - px(152.) >= area.top());
    press(&mut f, "shift-tab");
    assert!(f.control("Latest").top() >= area.top());
}

#[test]
fn failure_and_notice_outputs_scroll_at_the_selected_text_size() {
    for drawer in [true, false] {
        let mut app = history();
        app.settings.text_size = TextSize::Larger;
        app.drawer_open = drawer;
        let data = json!({"kind":"error","title":"Failed","urgent":true,"output":LOG});
        if drawer {
            app.c().set_failure(data.to_string().into());
        } else {
            app.c().set_notice(data.to_string().into());
        }
        app.react();
        let mut f = Fixture::new(app, SIZE);
        click(
            &mut f,
            if drawer {
                "Show output"
            } else {
                "Show details"
            },
        );
        focus_log(&mut f);
        press(&mut f, "ctrl-a ctrl-c");
        assert_eq!(clipboard(&mut f), LOG);
        let top = f.control(LOG).top();
        press(&mut f, "down");
        near(top - f.control(LOG).top(), px(17. * 1.25).round());
        press(&mut f, "end");
        assert!((f.control(LOG).bottom() - top - px(142. * 1.25)).abs() <= px(2.));
        press(&mut f, "home");
        near(f.control(LOG).top(), top);
        if drawer {
            let list = activity_list(&f);
            near(list.scroll_px_offset_for_scrollbar().y, px(0.));
            press(&mut f, "shift-tab");
            press(&mut f, "end");
            near(
                -list.scroll_px_offset_for_scrollbar().y,
                list.max_offset_for_scrollbar().y,
            );
        }
    }
}

#[test]
fn tab_reveals_a_long_confirmation_preview_and_paging_stays_in_the_review_list() {
    let app = review(json!({
        "summary": "Summary\n".repeat(20),
        "items": [{"title":"Package", "preview":LOG}]
    }));
    let (mut f, body) = compact(app);
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.confirmation_list.clone())
        .expect("review list");
    press(&mut f, "tab"); // Close
    press(&mut f, "tab"); // Hide details
    press(&mut f, "tab"); // Preview
    press(&mut f, "ctrl-c");
    assert_eq!(clipboard(&mut f), LOG);
    let preview = f.control(LOG);
    for area in [body.bounds(), list.viewport_bounds()] {
        assert!(preview.top() >= area.top() && preview.top() + px(20.) <= area.bottom());
    }
    press(&mut f, "end");
    near(-body.offset().y, body.max_offset().y);
    near(
        -list.scroll_px_offset_for_scrollbar().y,
        list.max_offset_for_scrollbar().y,
    );
    assert!(f.control(LOG).bottom() <= body.bounds().bottom() + px(1.));
    press(&mut f, "pageup");
    near(
        -list.scroll_px_offset_for_scrollbar().y,
        list.max_offset_for_scrollbar().y
            - body
                .bounds()
                .size
                .height
                .min(list.viewport_bounds().size.height)
                * 0.9,
    );
}
