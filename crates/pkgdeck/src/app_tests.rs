//! The app's reactions, with the controller's properties set by hand: what
//! the window does when rows, notices, confirmations and background state
//! change, without running a package manager.

use super::*;
use pkgdeck_app::controller::Controller;
use pkgdeck_core::engine::Engine;
use serde_json::json;

fn empty(
    _: &[String],
    _: bool,
    _: pkgdeck_core::host::Authorization,
    _: &pkgdeck_core::process::Cancellation,
) -> Result<Engine, pkgdeck_core::engine::EngineError> {
    Ok(Engine::default())
}

fn app_with(launch: Launch) -> App {
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    platform.record_links();
    App::with_controller(
        Controller::synthetic(empty),
        settings,
        store,
        platform,
        launch,
    )
}

fn app() -> App {
    app_with(Launch::default())
}

fn row(name: &str, extra: Value) -> Value {
    let mut row = json!({
        "kind": "package", "name": name, "display_name": name.to_uppercase(), "source": "apt",
        "architecture": "x86_64", "scope": "system", "installed": "1", "candidate": null,
        "update": "current", "summary": "",
    });
    for (key, value) in extra.as_object().unwrap() {
        row[key] = value.clone();
    }
    row
}

/// Sets the controller's rows as a load would, and reacts.
fn rows(app: &mut App, rows: Value) {
    app.ctl.set_rows(rows.to_string());
    app.react();
    app.refresh_items();
}

#[test]
fn launches_choose_sources_and_open_their_input() {
    let app = app_with(Launch {
        from: vec!["flatpak".into()],
        input: "/nonexistent/pkgdeck/thing.flatpakref".into(),
        ..Launch::default()
    });
    assert_eq!(app.enabled, HashSet::from(["flatpak".to_owned()]));
}

#[test]
fn turning_every_source_on_follows_new_sources_too() {
    let mut app = app_with(Launch {
        from: vec!["flatpak".into()],
        ..Launch::default()
    });
    for id in all_sources(&app.catalog) {
        app.set_source_enabled(&id, true);
    }
    assert!(app.enabled.is_empty());
    app.set_source_enabled("flatpak", false);
    assert!(!app.enabled_sources().contains("flatpak"));
}

#[test]
fn pages_keep_their_own_choice_of_sources() {
    let mut app = app_with(Launch {
        from: vec!["homebrew".into()],
        ..Launch::default()
    });
    // Pages keep their own narrower choice.
    app.page_sources
        .insert(Page::Installed, HashSet::from(["apt".to_owned()]));
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([row("a", json!({})), row("b", json!({"source": "homebrew"}))]),
    );
    assert!(app.items.is_empty());
}

#[test]
fn refresh_the_page_refresh_checks_updates_once_and_retains_rows_until_it_finishes() {
    let mut app = app();
    app.page = Page::Updates;
    app.ctl.set_source_catalog(
        json!([{"source":"npm", "available":true, "capabilities":["installed"]}]).to_string(),
    );
    app.react();
    rows(
        &mut app,
        json!([row(
            "tool",
            json!({"source":"npm", "candidate":"2", "update":"available"})
        )]),
    );
    app.refresh_page();
    assert!(app.checking_updates);
    assert!(app.busy);
    assert!(!app.can_act());
    assert_eq!(app.retained.as_ref().unwrap().len(), 1);
    assert!(app.confirmation.is_none());
    app.refresh_page();
    assert!(app.checking_updates);
    // Completion owns its report; it must not start the generic post-write
    // reload that would erase a failed index refresh from that report.
    app.ctl.set_writing(false);
    app.ctl.set_busy(false);
    app.ctl.set_report_state(r#"{"phase":"partial","failures":[{"source":"npm","kind":"failed","detail":"Network unavailable"}]}"#);
    app.react();
    assert!(!app.checking_updates);
    assert!(!app.post_write_reload);
    assert_eq!(app.read_failures().len(), 1);
    assert!(app.retained.is_none());
}

#[test]
fn refresh_page_refresh_respects_busy_confirmations_and_pages_without_lists() {
    let mut app = app();
    app.page = Page::Settings;
    app.refresh_page();
    assert!(!app.busy);
    app.page = Page::Updates;
    app.page = Page::Updates;
    app.enabled = HashSet::from(["invalid-old-setting".to_owned()]);
    app.refresh_page();
    assert!(!app.checking_updates);
    assert!(!app.busy);
    app.enabled.clear();
    app.page = Page::Installed;
    app.busy = true;
    app.refresh_page();
    assert!(!app.ctl.busy());
    app.busy = false;
    app.ctl.set_confirmation("Review");
    app.react();
    app.refresh_page();
    assert!(!app.busy);
    app.confirmation = None;
    app.ctl.set_confirmation("");
    app.react();
    app.refresh_page();
    assert!(app.busy);
    assert!(!app.checking_updates);
}

#[test]
fn a_failed_row_says_why_until_the_controller_forgets_it() {
    let mut app = app();
    app.page = Page::Clean;
    rows(
        &mut app,
        json!([
            {"kind": "cleanup", "name": "a worktrees", "source": "projects", "cleanup_key": "worktrees:/a"},
            {"kind": "cleanup", "name": "b worktrees", "source": "projects", "cleanup_key": "worktrees:/b"},
        ]),
    );
    app.ctl.set_failed_rows(
        json!([{"target": {"source": "projects", "cleanup_key": "worktrees:/a"}, "reason": "b is busy"}])
            .to_string(),
    );
    app.react();
    assert_eq!(app.row_failure(&app.rows[0]), Some("b is busy"));
    assert_eq!(app.row_failure(&app.rows[1]), None);
    app.ctl.set_failed_rows("[]");
    app.react();
    assert_eq!(app.row_failure(&app.rows[0]), None);
}

#[test]
fn another_section_never_shows_the_rows_of_the_one_left() {
    for (from, to) in [
        (Page::Installed, Page::Updates),
        (Page::Updates, Page::Installed),
        (Page::Installed, Page::Clean),
        (Page::Installed, Page::Search),
    ] {
        let mut app = app();
        app.page = from;
        rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
        assert_eq!(app.shown_rows().len(), 2);
        // Something still loads, so the new section waits for its rows.
        app.ctl.set_busy(true);
        app.react();
        if to == Page::Search {
            app.query = "a".into();
        }
        app.open_page(to);
        app.react();
        assert!(
            app.retained.is_none(),
            "{from:?} -> {to:?} kept the rows it left"
        );
        // Its own first rows are shown, even fewer than the old page had.
        rows(&mut app, json!([row("c", json!({"update": "available"}))]));
        let shown: Vec<_> = app
            .shown_rows()
            .iter()
            .map(|row| row.name.clone())
            .collect();
        assert_eq!(shown, ["c"], "{from:?} -> {to:?}");
    }
}

#[test]
fn rows_stay_on_screen_while_the_same_list_reloads() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    assert_eq!(app.items.len(), 2);
    // A reload starts: the old rows stay until new ones cover them.
    app.retained = Some(app.rows.clone());
    app.ctl.set_busy(true);
    rows(&mut app, json!([]));
    assert_eq!(
        app.shown_rows().len(),
        2,
        "empty rows while busy keep the old ones"
    );
    rows(&mut app, json!([row("a", json!({}))]));
    assert!(app.retained.is_some(), "fewer rows don't replace them yet");
    // Retained rows can't be acted on or chosen.
    app.choose(0, true);
    assert!(app.selected.is_none());
    app.propose("remove");
    app.hovered_row(Some(0));
    app.tick(Instant::now() + Duration::from_secs(1));
    app.ctl.set_busy(false);
    app.react();
    assert!(app.retained.is_none());
    assert_eq!(app.items.len(), 1);
    // Once nothing runs, any new list replaces the old one, even a shorter one.
    app.retained = Some(
        app.rows
            .clone()
            .into_iter()
            .chain(app.rows.clone())
            .collect(),
    );
    rows(&mut app, json!([row("c", json!({}))]));
    assert!(app.retained.is_none(), "an idle reload of fewer rows");
    // While busy, a list at least as long as the old one replaces it.
    app.ctl.set_busy(true);
    app.react();
    app.retained = Some(app.rows.clone());
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    assert!(app.retained.is_none(), "a busy reload of more rows");
    app.ctl.set_busy(false);
    app.react();
    // A search narrows retained rows by what's typed.
    app.page = Page::Search;
    app.query = "zz".into();
    app.retained = Some(app.rows.clone());
    app.invalidate();
    app.refresh_items();
    assert!(app.items.is_empty());
}

#[test]
fn changes_flash_the_rows_they_touched() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    app.ctl.set_writing(true);
    app.react();
    assert_eq!(app.snapshot.len(), 2);
    app.ctl.set_busy(true);
    app.ctl.set_writing(false);
    app.react();
    assert!(app.post_write_reload);
    rows(
        &mut app,
        json!([row("a", json!({"installed": "2"})), row("b", json!({}))]),
    );
    assert_eq!(
        app.flashes.keys().collect::<Vec<_>>(),
        [&app.rows[0].identity()],
        "only the row that changed flashes"
    );
    assert_eq!(app.snapshot.len(), 2, "kept until the job ends");
    app.ctl.set_busy(false);
    app.react();
    assert!(
        !app.post_write_reload,
        "the page reloads once the write ends"
    );
    app.tick(Instant::now() + FLASH * 2);
    assert!(app.flashes.is_empty());
    // Without a snapshot there's nothing to compare.
    app.snapshot.clear();
    app.flash_changed_rows();
}

/// Runs a write and ends it with `batch` as its result. The job is still
/// busy when the write ends, as it is until the reload it starts finishes.
fn end_batch(app: &mut App, batch: Value) {
    app.ctl.set_busy(true);
    app.ctl.set_writing(true);
    app.react();
    app.ctl.set_batch_finished(batch.to_string());
    app.ctl.set_writing(false);
    app.react();
}

#[test]
fn finished_rows_stay_done_until_the_reload_confirms() {
    let mut app = app();
    app.page = Page::Updates;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    let (a, b) = (app.rows[0].identity(), app.rows[1].identity());
    end_batch(
        &mut app,
        json!({"sources": ["apt"], "finished": [row("a", json!({}))]}),
    );
    assert!(app.done_rows.contains(&a), "the finished row is Done");
    assert!(!app.done_rows.contains(&b), "an unfinished row is not");
    assert!(!app.post_write_reload, "a refresh replaces the full reload");
    // The reload confirms the rows, so the marks go.
    app.ctl.set_busy(false);
    app.react();
    assert!(app.done_rows.is_empty());
}

#[test]
fn a_failed_row_is_never_marked_done() {
    let mut app = app();
    app.page = Page::Updates;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    let b = app.rows[1].identity();
    // `b` failed, so the batch lists only `a`.
    end_batch(
        &mut app,
        json!({"sources": ["apt"], "finished": [row("a", json!({}))]}),
    );
    assert!(!app.done_rows.contains(&b));
}

#[test]
fn a_single_target_batch_marks_nothing_and_reloads_the_page() {
    let mut app = app();
    app.page = Page::Updates;
    rows(&mut app, json!([row("a", json!({}))]));
    end_batch(&mut app, json!({"sources": [], "finished": []}));
    assert!(app.done_rows.is_empty());
    assert!(app.post_write_reload, "no refresh was planned, so reload");
}

#[test]
fn a_post_write_reload_waits_until_the_next_confirmation_closes() {
    let mut app = app();
    app.page = Page::Updates;
    app.post_write_reload = true;
    app.ctl.set_confirmation("Review APT upgrade");
    app.react();
    assert!(app.confirmation.is_some());
    assert!(app.post_write_reload);

    app.ctl.set_confirmation("");
    app.react();
    assert!(app.confirmation.is_none());
    assert!(!app.post_write_reload);
}

#[test]
fn navigation_keeps_a_visible_package_confirmation_until_it_is_answered() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([row("tool", json!({"update": "available"}))]),
    );
    app.choose(0, true);
    let page = app.page_key().unwrap();
    app.review_on = ReviewOn::Page(page.clone());
    app.ctl.set_confirmation("Update Tool?");
    app.react();
    assert!(app.review_on_page);

    app.open_page(Page::Installed);
    assert_eq!(app.page, Page::Updates);
    assert_eq!(app.page_key().as_ref(), Some(&page));
    assert_eq!(app.confirmation_text(), "Update Tool?");
    app.reload(false, false);
    assert_eq!(app.page_key().as_ref(), Some(&page));
    assert_eq!(app.confirmation_text(), "Update Tool?");

    app.confirm(false);
    app.open_page(Page::Installed);
    assert_eq!(app.page, Page::Installed);
    assert!(!app.review_on_page);
}

#[test]
fn an_empty_first_run_batch_is_safe() {
    let mut app = app();
    app.page = Page::Updates;
    rows(&mut app, json!([row("a", json!({}))]));
    end_batch(&mut app, json!({}));
    assert!(app.done_rows.is_empty());
}

#[test]
fn other_pages_reload_instead_of_refreshing_sources() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({}))]));
    let a = app.rows[0].identity();
    end_batch(
        &mut app,
        json!({"sources": ["apt"], "finished": [row("a", json!({}))]}),
    );
    assert!(app.done_rows.contains(&a));
    assert!(app.post_write_reload);
}

#[test]
fn a_close_while_busy_waits_for_the_job() {
    let mut app = app();
    app.settings.background_mode = false;
    app.ctl.set_busy(true);
    app.react();
    assert!(!app.close_requested());
    assert!(app.close_pending);
    app.ctl.set_busy(true);
    app.react();
    app.ctl.set_busy(false);
    app.react();
    assert_eq!(app.window_request, WindowRequest::Quit);
    let mut app = self::app();
    app.ctl.set_busy(true);
    app.react();
    app.quit();
    assert!(app.close_pending && app.force_quit);
    // Writing to a closing window doesn't reload it.
    let mut app = self::app();
    app.page = Page::Installed;
    app.settings.background_mode = false;
    app.ctl.set_busy(true);
    app.ctl.set_writing(true);
    app.react();
    assert!(app.can_act() && app.can_propose());
    assert!(!app.close_requested());
    assert!(!app.can_act() && !app.can_propose());
    app.ctl.set_writing(false);
    app.react();
    assert!(!app.post_write_reload);
    // Only the job's end closes the window.
    assert!(app.close_pending);
    assert_eq!(app.window_request, WindowRequest::None);
    app.ctl.set_busy(false);
    app.react();
    assert!(!app.close_pending);
    assert_eq!(app.window_request, WindowRequest::Quit);
    assert!(!app.can_act() && !app.can_propose());
}

#[test]
fn reads_show_who_they_wait_for_after_a_moment() {
    let mut app = app();
    app.catalog = serde_json::from_value(json!([
        {"source": "apt", "available": true, "availability_kind": "available"},
        {"source": "snap", "availability_kind": "unavailable"},
    ]))
    .expect("a catalog");
    // Nix is not in the catalog: it doesn't run on this platform.
    app.pending = vec!["apt".into(), "snap".into(), "nix".into()];
    app.ctl.set_busy(true);
    app.react();
    assert!(app.waiting_for().is_empty());
    app.read_started = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(app.waiting_for(), ["APT"]);
    app.ctl.set_writing(true);
    app.react();
    assert!(app.waiting_for().is_empty());
}

#[test]
fn notices_become_toasts_banners_and_undo() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({}))]));
    let target = json!({"source": "apt", "name": "a", "architecture": "x86_64", "scope": "system"});
    app.ctl.set_notice(json!({"kind": "success", "title": "Removed A", "undo": true, "undo_action": "install", "target": target}).to_string());
    app.react();
    let toast = app.toast.clone().unwrap();
    assert_eq!(
        (toast.tone, toast.action),
        (Tone::Success, Some(ToastAction::Undo))
    );
    app.toast_action(ToastAction::Undo);
    assert!(app.toast.is_none());
    assert!(app.active_rows.contains(&app.rows[0].identity()));
    // Info is a toast too; it expires and dismisses its notice.
    app.ctl
        .set_notice(json!({"kind": "info", "title": "Nothing to do"}).to_string());
    app.react();
    assert_eq!(app.toast.as_ref().unwrap().tone, Tone::Accent);
    app.tick(Instant::now() + Duration::from_secs(6));
    assert!(app.toast.is_none());
    assert!(app.notice.is_empty());
    // A failure is a calm toast whose Details opens Activity, which keeps it.
    app.ctl
        .set_failure(json!({"kind": "error", "title": "Failed", "retry": true}).to_string());
    app.ctl
        .set_notice(json!({"kind": "error", "title": "Failed"}).to_string());
    app.react();
    let toast = app.toast.clone().unwrap();
    assert_eq!(
        (toast.tone, toast.action, toast.lasts),
        (
            Tone::Warning,
            Some(ToastAction::Details),
            Duration::from_secs(8)
        )
    );
    assert!(app.failure_unseen);
    app.toast_action(ToastAction::Details);
    assert!(app.drawer_open && !app.failure_unseen);
    assert!(app.toast.is_none() && app.notice.is_empty());
    assert_eq!(app.failure.title, "Failed");
    // Seen with Activity open, it raises no dot.
    app.ctl
        .set_failure(json!({"kind": "error", "title": "Again"}).to_string());
    app.react();
    assert!(!app.failure_unseen);
    app.toggle_activity();
    app.ctl.set_failure("{}");
    app.react();
    assert!(app.failure.is_empty() && !app.failure_unseen);
    // Only what needs the person now is a banner, and only on its page.
    app.ctl
        .set_notice(json!({"kind": "error", "title": "Denied", "urgent": true}).to_string());
    app.react();
    assert!(app.toast.is_none());
    assert_eq!(app.notice_page, Page::Installed);
    // Clearing a notice clears its toast.
    app.toast = Some(Toast {
        text: "x".into(),
        tone: Tone::Success,
        action: None,
        shown: Instant::now(),
        lasts: Duration::from_secs(5),
        from_notice: true,
    });
    app.ctl.set_notice("{}");
    app.react();
    assert!(app.toast.is_none());
    // Undo of a row that's gone, or of a notice without a target, does nothing.
    app.ctl.set_notice(json!({"kind": "success", "title": "x", "undo": true, "undo_action": "remove", "target": {"source": "apt", "name": "gone"}}).to_string());
    app.react();
    app.toast_action(ToastAction::Undo);
    app.ctl
        .set_notice(json!({"kind": "success", "title": "x"}).to_string());
    app.react();
    app.toast_action(ToastAction::Undo);
}

#[test]
fn self_updates_restart_now_or_ask() {
    let mut app = app();
    app.ctl.set_self_update("manual");
    app.react();
    assert_eq!(
        app.restart_toast.as_ref().unwrap().action,
        Some(ToastAction::Restart)
    );
    app.toast_action(ToastAction::Restart);
    assert!(app.restart_toast.is_none());
    // An unknown kind does nothing.
    app.ctl.set_self_update("later");
    app.react();
    // Automatic: after five seconds, later while a change runs.
    let before = Instant::now();
    app.ctl.set_self_update("automatic");
    app.react();
    let at = app.restart_at.unwrap();
    assert!(
        (before + Duration::from_secs(5)..=Instant::now() + Duration::from_secs(5)).contains(&at)
    );
    app.ctl.set_writing(true);
    app.react();
    app.tick(at + Duration::from_millis(10));
    assert!(app.restart_at.unwrap() > at);
    app.ctl.set_writing(false);
    app.react();
    app.tick(app.restart_at.unwrap() + Duration::from_millis(10));
    assert!(app.restart_at.is_none());
    // The restart toast lasts a day.
    app.restart_toast = Some(Toast {
        text: "x".into(),
        tone: Tone::Success,
        action: None,
        shown: Instant::now(),
        lasts: Duration::from_secs(1),
        from_notice: false,
    });
    app.tick(Instant::now() + Duration::from_secs(2));
    assert!(app.restart_toast.is_none());
}

#[test]
fn updating_pkgdeck_shows_one_toast() {
    let finish = |kind: &str| {
        let mut app = app();
        app.ctl
            .set_notice(json!({"kind": kind, "title": "Update PkgDeck"}).to_string());
        app.ctl.set_self_update("manual");
        app.react();
        app
    };
    let mut updated = finish("success");
    assert!(updated.toast.is_none());
    assert_eq!(
        updated.restart_toast.as_ref().unwrap().action,
        Some(ToastAction::Restart)
    );
    updated.react();
    assert!(updated.notice.is_empty());
    // Something else in the batch failed: that still says so.
    let failed = finish("error");
    assert_eq!(failed.toast.as_ref().unwrap().tone, Tone::Warning);
    assert!(failed.restart_toast.is_some());
}

#[test]
fn setup_is_offered_once() {
    let mut app = app();
    app.ask_about_setup();
    assert!(app.ui.setup_open);
    assert!(app.settings.setup_asked);
    // Once asked, never again, even after it closes.
    app.ui.setup_open = false;
    app.ask_about_setup();
    assert!(!app.ui.setup_open);
}

#[test]
fn setup_is_not_offered_when_it_makes_no_sense() {
    let toast = Toast {
        text: "PkgDeck was updated.".into(),
        tone: Tone::Success,
        action: Some(ToastAction::Restart),
        shown: Instant::now(),
        lasts: Duration::from_secs(60),
        from_notice: false,
    };
    let all_on = |app: &mut App| {
        app.settings.auto_update = true;
        app.settings.auto_clean = true;
        app.settings.system_approval = "polkit:automatic-updates".into();
        app.settings.autostart = true;
    };
    for case in 0..4 {
        let mut app = app();
        match case {
            0 => app.settings.setup_asked = true,
            // Everything in it needs background checks.
            1 => app.settings.background_mode = false,
            // Another sticky toast is showing; it waits for the next start.
            2 => app.restart_toast = Some(toast.clone()),
            // Nothing left to turn on.
            _ => all_on(&mut app),
        }
        app.ask_about_setup();
        assert!(!app.ui.setup_open, "{case}");
        assert_eq!(app.settings.setup_asked, case == 0, "{case}");
    }
    // Any one still off is worth asking about.
    for off in 0..4 {
        let mut app = app();
        all_on(&mut app);
        match off {
            0 => app.settings.auto_update = false,
            1 => app.settings.auto_clean = false,
            2 => app.settings.system_approval.clear(),
            _ => app.settings.autostart = false,
        }
        app.ask_about_setup();
        assert_eq!(
            app.ui.setup_open,
            off < 3 || app.platform.tray_available(),
            "{off}"
        );
    }
}

#[test]
fn movement_stops_when_asked_here_or_by_the_desktop() {
    let mut app = app();
    assert!(!app.reduce_motion());
    app.settings.reduce_motion = true;
    assert!(app.reduce_motion());
    app.settings.reduce_motion = false;
    app.platform.set_system_motion(true);
    assert!(app.reduce_motion());
    // The setting itself is left as it was.
    assert!(!app.settings.reduce_motion);
}

#[test]
fn automatic_cleaning_is_remembered_and_told_once() {
    let mut app = app();
    app.settings.auto_clean = true;
    app.apply_settings();
    assert!(app.ctl.auto_clean());
    let cleaned = |at: u64, cleaned: Value| {
        json!({"available": 0, "cleaned_at": at, "cleaned": cleaned}).to_string()
    };
    app.ctl.set_background_state(cleaned(
        500,
        json!({"tasks": 2, "failed": 0, "bytes": 4_200_000_000u64}),
    ));
    app.react();
    assert_eq!(app.settings.auto_cleaned_at, 500);
    assert_eq!(
        app.platform.recorded(),
        [("PkgDeck cleanup".to_owned(), "Freed 4.2 GB".to_owned())]
    );
    // The same run seen again, a later check without it, and a run that
    // found nothing say nothing more.
    app.ctl
        .set_background_state(cleaned(500, json!({"tasks": 2, "failed": 0, "bytes": 1})));
    app.react();
    app.ctl
        .set_background_state(json!({"available": 0}).to_string());
    app.react();
    assert_eq!(app.settings.auto_cleaned_at, 500);
    app.ctl
        .set_background_state(cleaned(900, json!({"tasks": 0})));
    app.react();
    assert_eq!(app.settings.auto_cleaned_at, 900);
    assert_eq!(app.platform.recorded().len(), 1);
}

#[test]
fn background_state_saves_badges_and_notifies() {
    let mut app = app();
    app.ctl.set_background_state("");
    app.react();
    assert_eq!(app.background, BackgroundState::default());
    app.ctl.set_background_state(json!({"last_check": 100, "available": 2, "failures": [{"source": "snap", "kind": "unavailable"}], "notify": true}).to_string());
    app.react();
    assert_eq!(app.background.available, 2);
    let saved: Value = serde_json::from_str(&app.settings.last_background_state).unwrap();
    assert_eq!(saved["failures"][0]["source"], "snap");
    assert_eq!(saved["notify"], false);
    app.ctl
        .set_background_state(json!({"available": 1, "notify": true}).to_string());
    app.react();
    assert_eq!(app.background.available, 1);
    app.ctl
        .set_auto_update_result(json!({"updated": 1, "failed": 0, "total": 1}).to_string());
    app.react();
    assert_eq!(
        app.platform.recorded(),
        [
            (
                "PkgDeck updates".to_owned(),
                "2 updates available".to_owned()
            ),
            (
                "PkgDeck updates".to_owned(),
                "1 update available".to_owned()
            ),
            (
                "PkgDeck updates".to_owned(),
                "Installed 1 update".to_owned()
            ),
        ]
    );
    // Nothing installed: no notification.
    app.ctl
        .set_auto_update_result(json!({"total": 0}).to_string());
    app.react();
    assert_eq!(app.platform.recorded().len(), 3);
    app.ctl.set_notification_history("{\"notified\":{}}");
    app.ctl.set_system_approval("sudoers:automatic-updates");
    app.react();
    assert_eq!(app.settings.notification_history, "{\"notified\":{}}");
    assert_eq!(app.settings.system_approval, "sudoers:automatic-updates");
}

#[test]
fn only_background_mode_notifies_and_an_empty_state_keeps_the_last() {
    let mut app = app();
    app.ctl
        .set_background_state(json!({"available": 2}).to_string());
    app.react();
    // An empty state from the controller leaves what is known.
    app.ctl.set_background_state("{}");
    app.react();
    assert_eq!(app.background.available, 2);
    app.settings.background_mode = false;
    app.ctl.set_background_state(
        json!({"available": 3, "notify": true, "cleaned_at": 7, "cleaned": {"tasks": 1, "bytes": 10}})
            .to_string(),
    );
    app.react();
    assert_eq!(app.background.available, 3);
    app.ctl
        .set_auto_update_result(json!({"updated": 1, "failed": 0, "total": 1}).to_string());
    app.react();
    assert!(app.platform.recorded().is_empty());
}

#[test]
fn an_open_review_is_asked_again_only_for_new_text() {
    let mut app = app();
    // A new quick review while the dialog shows the last one runs alone.
    app.confirm_open = true;
    app.quick_change = true;
    app.ctl
        .set_confirmation_data(json!({"action": "Install", "review": false}).to_string());
    app.ctl.set_confirmation("Install C?");
    app.react();
    assert_eq!(app.auto_confirm.as_deref(), Some("Install C?"));
    // New data for the review the dialog shows stays in the dialog.
    app.auto_confirm = None;
    app.quick_change = true;
    app.ctl.set_confirmation_data(
        json!({"action": "Install", "review": false, "notes": ["n"]}).to_string(),
    );
    app.react();
    assert!(app.confirm_open);
    assert_eq!(app.auto_confirm, None);
}

#[test]
fn confirmations_show_on_the_page_in_a_dialog_or_run_alone() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({}))]));
    app.choose(0, true);
    let identity = app.selected.clone().unwrap();
    app.review_on = ReviewOn::Page(identity.clone());
    app.ctl
        .set_confirmation_data(json!({"action": "Remove A"}).to_string());
    app.ctl.set_confirmation("Remove A?");
    app.react();
    assert!(app.review_on_page && !app.confirm_open);
    // New data for the same review keeps where it shows.
    app.ctl
        .set_confirmation_data(json!({"action": "Remove A", "notes": ["n"]}).to_string());
    app.react();
    assert_eq!(app.confirmation.as_ref().unwrap().notes, ["n"]);
    // Choosing another row turns the review down.
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    app.choose(1, true);
    assert!(!app.review_on_page);
    // A Flatpak reference asks in the dialog.
    app.review_on = ReviewOn::Page(app.selected.clone().unwrap());
    app.ctl.set_confirmation("");
    app.react();
    app.ctl
        .set_confirmation_data(json!({"action": "Install", "flatpak_scope": "user"}).to_string());
    app.ctl.set_confirmation("Install?");
    app.react();
    assert!(app.confirm_open);
    app.confirm(false);
    // A quick change that only touches the asked app runs on its own.
    app.quick_change = true;
    app.ctl.set_confirmation("");
    app.react();
    app.ctl
        .set_confirmation_data(json!({"action": "Install", "review": false}).to_string());
    app.ctl.set_confirmation("Install B?");
    app.react();
    assert_eq!(app.auto_confirm.as_deref(), Some("Install B?"));
    app.tick(Instant::now());
    assert!(app.auto_confirm.is_none());
    // A review that changed in the meantime isn't confirmed blindly.
    app.auto_confirm = Some("old".into());
    app.ctl.set_confirmation("new");
    app.react();
    app.tick(Instant::now());
    // Leaving a page with its review open turns it down.
    app.review_on_page = true;
    app.deselect();
    assert!(!app.review_on_page);
    app.review_on_page = true;
    app.close_page();
    assert!(!app.review_on_page);
}

#[test]
fn opened_files_get_a_page_and_its_main_action() {
    let mut app = app();
    app.opening = true;
    app.ctl.set_opened(json!({"package": row("tool", json!({"installed": null, "candidate": "1"})), "action": "Install", "description": "d"}).to_string());
    app.react();
    assert!(!app.opening);
    assert_eq!(app.page_key().as_deref(), Some("opened"));
    assert_eq!(app.opened.as_ref().unwrap().action, "Install");
    app.run_page_action();
    assert_eq!(app.review_on, ReviewOn::Page("opened".into()));
    app.ctl.set_busy(true);
    app.react();
    app.quick_change = false;
    app.run_page_action();
    app.ctl.set_busy(false);
    app.react();
    app.review_on_page = true;
    app.close_page();
    assert!(app.opened.is_none());
    app.ctl.set_opened("");
    app.react();
    assert!(app.opened.is_none());
}

#[test]
fn going_to_another_page_leaves_an_opened_file() {
    for page in [Page::Updates, Page::Search] {
        let mut app = app();
        app.ctl.set_opened(json!({"package": row("tool", json!({"installed": null, "candidate": "1"})), "action": "Install", "description": "d"}).to_string());
        app.react();
        assert!(app.opened.is_some());
        app.open_page(page);
        app.react();
        assert!(app.opened.is_none(), "{page:?}");
        assert_ne!(app.page_key().as_deref(), Some("opened"), "{page:?}");
    }
}

#[test]
fn flatpak_copies_switch_scope_and_reselect_when_one_goes() {
    let mut app = app();
    app.page = Page::Installed;
    let system = row(
        "org.gimp.GIMP",
        json!({"source": "flatpak", "remote": "flathub"}),
    );
    let user = row(
        "org.gimp.GIMP",
        json!({"source": "flatpak", "remote": "flathub", "scope": {"user": {"uid": 1}}, "installed": null}),
    );
    rows(&mut app, json!([system.clone(), user.clone()]));
    assert_eq!(app.items.len(), 1);
    app.choose(0, true);
    assert_eq!(app.scope_choices.len(), 1, "the copy chosen is remembered");
    let first = app.selected.clone().unwrap();
    app.choose_scope(1);
    let second = app.selected.clone().unwrap();
    assert_ne!(second, first);
    assert_eq!(app.scope_choices.len(), 1);
    // Out of range, nothing selected, or busy: nothing happens.
    app.choose_scope(5);
    app.ctl.set_busy(true);
    app.react();
    app.choose_scope(0);
    assert_eq!(app.selected.as_deref(), Some(second.as_str()), "busy");
    app.ctl.set_busy(false);
    app.react();
    let chosen = app.selected.clone();
    app.selected = None;
    app.choose_scope(0);
    app.selected = chosen;
    // The chosen copy goes away: the other copy is selected, page still open.
    rows(&mut app, json!([system]));
    assert_eq!(app.selected.as_deref(), Some(first.as_str()));
    assert!(app.page_open);
    // A copy alone is a plain row: there's no other scope to remember.
    assert!(app.items[0].variants.is_empty());
    app.scope_choices.clear();
    app.choose(0, false);
    assert!(app.scope_choices.is_empty());
}

#[test]
fn the_selection_is_found_again_after_the_list_changes() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([
            row("a", json!({})),
            row("b", json!({})),
            row("c", json!({}))
        ]),
    );
    app.choose(1, false);
    assert_eq!(app.selected_index(), Some(1));
    assert_eq!(app.selected_row().map(|row| row.name.as_str()), Some("b"));
    // The list moves under it.
    rows(&mut app, json!([row("b", json!({})), row("c", json!({}))]));
    assert_eq!(app.selected_index(), Some(0));
    assert_eq!(app.selected_index(), Some(0));
    // Rows cleared mid-frame find nothing, without a crash.
    app.rows.clear();
    assert_eq!(app.selected_index(), None);
    assert!(app.selected_item().is_none());
}

#[test]
fn selections_survive_reloads_or_clear() {
    let mut app = app();
    app.page = Page::Search;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    app.choose(1, false);
    app.choose(1, false);
    app.choose(9, false);
    // Search keeps the selection while the raw rows still have it.
    app.result_query = "x".into();
    app.query = "x".into();
    app.invalidate();
    app.refresh_items();
    app.restore_selection();
    assert!(app.selected.is_some());
    // Elsewhere a missing row clears it.
    app.page = Page::Installed;
    rows(&mut app, json!([row("c", json!({}))]));
    assert!(app.selected.is_none());
    // A row still there asks for its details again when they're empty.
    app.choose(0, true);
    app.ctl.set_details("{}");
    app.react();
    app.restore_selection();
    assert!(app.selected.is_some());
    assert!(app.selected_row().is_some());
    assert!(app.details_for_selection().is_none());
}

#[test]
fn row_actions_need_a_row_an_action_and_a_free_controller() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        // A Mac app this computer can neither adopt nor remove.
        json!([row("m", json!({"source": "macos-apps", "installed": "1"}))]),
    );
    assert_eq!(app.items.len(), 1);
    app.run_row_action(0);
    assert!(app.confirmation.is_none() && app.active_rows.is_empty());
    app.run_row_action(7);
    app.run_adopt();
    assert!(app.active_rows.is_empty(), "no selection");
    app.choose(0, false);
    app.run_adopt();
    assert!(
        app.active_rows.is_empty(),
        "an unmanaged app without an adopter"
    );
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([
            row("a", json!({})),
            row("t", json!({"source": "appimage", "adopt_with": "appimage"}))
        ]),
    );
    app.ctl.set_busy(true);
    app.react();
    app.run_row_action(0);
    assert!(app.active_rows.is_empty(), "no change while a read runs");
    app.choose(1, false);
    app.run_adopt();
    assert!(app.active_rows.is_empty(), "no adoption while a read runs");
    app.ctl.set_busy(false);
    app.react();
    app.run_adopt();
    assert!(!app.active_rows.is_empty());
    // Moving all in takes the AppImages PkgDeck can adopt, none else.
    rows(
        &mut app,
        json!([
            row("a", json!({})),
            row("t", json!({"source": "appimage", "adopt_with": "appimage"})),
            row("u", json!({"source": "appimage"}))
        ]),
    );
    app.active_rows.clear();
    app.selected = None;
    app.propose("adopt-all");
    assert_eq!(app.active_rows, HashSet::from([app.rows[1].identity()]));

    app.choose(0, false);
    // Updates with nothing checked do nothing.
    app.page = Page::Updates;
    app.invalidate();
    app.refresh_items();
    app.unchecked = app
        .items
        .iter()
        .map(|i| app.rows[i.raw].identity())
        .collect();
    app.upgrade_updates();
}

#[test]
fn pages_load_what_they_show() {
    let mut app = app();
    app.open_page(Page::Settings);
    app.reload(true, false);
    app.submit_search();
    app.open_page(Page::Search);
    app.open_page(Page::Search);
    app.query = "x".into();
    app.retry_source("apt");
    app.page_sources
        .insert(Page::Installed, HashSet::from(["apt".to_owned()]));
    assert_eq!(app.source_summary(Page::Installed), "APT");
    assert_eq!(app.sources_csv(Page::Installed), "apt");
    app.enabled = HashSet::from(["apt".to_owned(), "snap".to_owned()]);
    assert_eq!(app.sources_csv(Page::Updates), "apt,snap");
    app.change_repository(json!({"backend": "flatpak"}));
    assert!(
        app.ctl
            .status()
            .to_string()
            .starts_with("This repository change isn't valid"),
        "{}",
        app.ctl.status()
    );
    app.change_repository(
        json!({"backend": "flatpak", "name": "x", "scope": "user", "action": "remove"}),
    );
    assert!(app.confirmation.is_some(), "a removal is reviewed first");
    app.opening = true;
    app.cancel();
    assert!(!app.opening, "a cancel stops opening a file too");
}

#[test]
fn installed_appimages_read_their_page_once() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("t", json!({"source": "appimage"}))]));
    app.app_info(0, "t");
    app.app_info(0, "t");
    assert_eq!(app.app_info_for.as_deref(), Some("t"));
    app.reread_app_info();
    assert!(app.app_info_for.is_none());
}

#[test]
fn failures_come_from_the_report_or_failure_rows() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([
            {"kind": "failure", "source": "apt", "failure_kind": "unavailable", "summary": "apt is broken"},
            {"kind": "failure", "source": "snap", "failure_kind": "unsupported"},
        ]),
    );
    let failures = app.read_failures();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].source, "apt");
    assert_eq!(failures[0].kind, "unavailable");
    assert_eq!(failures[0].detail.as_deref(), Some("apt is broken"));
    assert_eq!(app.failure_reason("apt"), "apt is broken");
    app.ctl.set_report_state(json!({"phase": "partial", "failures": [{"source": "apt", "kind": "failed", "detail": "d"}, {"source": "apt", "kind": "cancelled"}]}).to_string());
    app.react();
    assert_eq!(app.read_failures().len(), 1);
    app.rows.clear();
    assert_eq!(app.failure_reason("apt"), "d");
}

#[test]
fn failure_rows_follow_fresh_results_while_the_old_list_is_retained() {
    let mut app = app();
    app.page = Page::Updates;
    let package = row("a", json!({"update":"available"}));
    let failure =
        json!({"kind":"failure","source":"apt","failure_kind":"failed","summary":"offline"});
    rows(&mut app, json!([package, package, package]));
    assert!(app.read_failures().is_empty());
    app.retained = Some(app.rows.clone());
    app.ctl.set_busy(true);
    rows(&mut app, json!([package, failure]));
    assert_eq!(app.items.len(), 3);
    assert_eq!(app.read_failures()[0].detail.as_deref(), Some("offline"));
    rows(&mut app, json!([failure, package]));
    assert_eq!(app.read_failures()[0].source, "apt");
    app.ctl.set_busy(false);
    rows(&mut app, json!([package, package]));
    assert!(app.read_failures().is_empty());
}

#[test]
fn a_source_that_failed_more_than_once_is_one_entry_with_each_reason() {
    let mut app = app();
    app.page = Page::Updates;
    let failure =
        |detail: Option<&str>| json!({"source": "apt", "kind": "failed", "detail": detail});
    app.ctl.set_report_state(
        json!({"phase": "partial", "failures": [
            failure(Some("one remote is off")),
            failure(None),
            failure(Some("another can't be reached")),
            failure(Some("one remote is off")),
            {"source": "snap", "kind": "failed", "detail": "snap is broken"},
        ]})
        .to_string(),
    );
    app.react();
    let failures = app.read_failures();
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert_eq!(failures[0].source, "apt");
    assert_eq!(
        failures[0].detail.as_deref(),
        Some("one remote is off\nanother can't be reached")
    );
    assert_eq!(failures[1].detail.as_deref(), Some("snap is broken"));
    // A first failure with no reason takes the next one's.
    app.ctl.set_report_state(
        json!({"phase": "partial", "failures": [failure(None), failure(Some("late reason"))]})
            .to_string(),
    );
    app.react();
    assert_eq!(
        app.read_failures()[0].detail.as_deref(),
        Some("late reason")
    );
}

#[test]
fn ticks_run_what_is_due() {
    if !crate::platform::private_events("app::tests::ticks_run_what_is_due") {
        return;
    }
    let mut app = app();
    crate::platform::send(Event::Open);
    app.tick(Instant::now());
    assert_eq!(app.window_request, WindowRequest::Show);
    app.platform.record_notifications();
    // A background check is due.
    app.next_check = Instant::now() - Duration::from_secs(1);
    app.tick(Instant::now());
    assert!(app.next_check > Instant::now());
    // A restart that isn't due yet waits.
    let at = Instant::now() + Duration::from_secs(60);
    app.restart_at = Some(at);
    app.tick(Instant::now());
    assert_eq!(app.restart_at, Some(at));
    // A search due soon shortens the wait.
    app.search_due = Some(Instant::now() + Duration::from_millis(50));
    assert!(app.tick(Instant::now()) <= Duration::from_millis(50));
    // Second launches hand their input over.
    let path = std::env::temp_dir().join(format!("pkgdeck-app-{}", std::process::id()));
    app.listener = crate::opening::claim(&path, "", false, || {}).unwrap();
    assert!(crate::opening::forward(&path, "/nonexistent/pkgdeck/x.deb"));
    let mut input = None;
    for _ in 0..500 {
        input = app.next_input();
        if input.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(input.as_deref(), Some("/nonexistent/pkgdeck/x.deb"));
    app.listener = None;
    assert_eq!(app.next_input(), None);
}

#[test]
fn activity_is_read_once_the_window_shows_and_is_ready_when_the_drawer_opens() {
    use pkgdeck_core::{activity::History, package::Operation};
    let dir = std::env::temp_dir().join(format!("pkgdeck-activity-ready-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("activity.json");
    let refresh = Operation::Refresh {
        backend: "flatpak".into(),
    };
    let state = pkgdeck_core::activity::State::Queued;
    History::new(path.clone())
        .begin("gui", vec![refresh], vec![], state)
        .unwrap();
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    let mut app = App::with_controller(
        pkgdeck_app::controller::Controller::synthetic_with_activity(empty, path),
        settings,
        store,
        platform,
        Launch::default(),
    );
    app.window_shown();
    // The reply shows the frame its reader wakes the window, however soon
    // after the last poll that is.
    let now = Instant::now();
    let deadline = now + Duration::from_secs(10);
    while app.activity.is_empty() {
        assert!(Instant::now() < deadline, "Activity was never read");
        std::thread::sleep(Duration::from_millis(1));
        app.last_poll = now;
        app.tick(now + Duration::from_millis(1));
    }
    assert!(!app.drawer_open);
    // Opening the drawer reads it again for runs from elsewhere, and slides
    // in with what it already has meanwhile.
    app.toggle_activity();
    assert_eq!(app.activity.len(), 1);
    assert_eq!(app.activity[0].title(), "Refresh Flatpak package lists");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn activity_and_repositories_are_read() {
    let mut app = app();
    app.ctl
        .set_activity(json!([{"id": 3, "state": "queued"}]).to_string());
    app.ctl.set_repositories(
        json!({"repositories": [{"backend": "flatpak", "name": "flathub", "enabled": true}]})
            .to_string(),
    );
    app.react();
    assert_eq!(app.queued_count(), 1);
    assert_eq!(app.repositories.repositories[0].name, "flathub");
}

#[test]
fn writes_off_a_list_page_dont_reload() {
    let mut app = app();
    app.page = Page::Settings;
    app.ctl.set_writing(true);
    app.react();
    app.ctl.set_writing(false);
    app.react();
    assert!(!app.post_write_reload);
}

#[test]
fn a_selection_without_its_row_or_group_clears() {
    let mut app = app();
    app.page = Page::Installed;
    let copy = row("org.x.App", json!({"source": "flatpak"}));
    rows(&mut app, json!([copy]));
    app.choose(0, true);
    rows(&mut app, json!([row("other", json!({}))]));
    assert!(app.selected.is_none());
    // On Search, a selection whose raw row is still there but filtered stays.
    app.page = Page::Search;
    rows(&mut app, json!([row("kept", json!({}))]));
    app.result_query = "kept".into();
    app.invalidate();
    app.refresh_items();
    app.choose(0, false);
    app.page_sources
        .insert(Page::Search, HashSet::from(["snap".to_owned()]));
    app.invalidate();
    app.refresh_items();
    app.restore_selection();
    assert!(app.selected.is_some());
}

#[test]
fn proposals_for_the_selection_review_where_it_was_asked() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({}))]));
    app.choose(0, true);
    app.propose("remove");
    assert_eq!(app.review_on, ReviewOn::Page(app.selected.clone().unwrap()));
}

#[test]
fn opening_text_that_isnt_a_file_answers_at_once() {
    let mut app = app();
    app.open_input("   ");
    assert!(!app.opening);
}

#[test]
fn a_copy_started_in_the_background_stays_hidden() {
    // No window was ever up: a restart after an update keeps it hidden,
    // and the tray's toggle shows it.
    let mut app = app();
    assert!(!app.window_visible);
    app.handle(Event::Toggle);
    assert_eq!(app.window_request, WindowRequest::Show);
}

#[test]
fn restarting_without_an_install_stays_open() {
    let mut app = app();
    app.restart();
    assert!(!app.force_quit);
    app.restarted(true);
    assert!(app.force_quit);
    assert_eq!(app.window_request, WindowRequest::Quit);
}

#[test]
fn quiet_paths_do_nothing() {
    let mut app = app();
    app.page = Page::Installed;
    // The writing flag changed back before anyone looked.
    app.ctl.set_writing(true);
    app.ctl.set_writing(false);
    app.react();
    assert!(!app.post_write_reload);
    // A background check that found nothing new doesn't notify.
    app.ctl.set_background_state(
        json!({"last_check": 1, "available": 0, "notify": false}).to_string(),
    );
    app.react();
    assert!(app.platform.recorded().is_empty());
    // No toast to hide; a toast of its own doesn't dismiss the notice.
    app.hide_toast();
    app.toast = Some(Toast {
        text: "x".into(),
        tone: Tone::Success,
        action: None,
        shown: Instant::now(),
        lasts: Duration::from_secs(5),
        from_notice: false,
    });
    app.hide_toast();
    // Rows a change didn't know about don't flash.
    rows(&mut app, json!([row("a", json!({}))]));
    app.ctl.set_writing(true);
    app.react();
    rows(
        &mut app,
        json!([row("a", json!({})), row("new", json!({}))]),
    );
    assert!(app.flashes.is_empty());
    // Opening while busy keeps showing "Opening…".
    app.ctl.set_busy(true);
    app.react();
    app.open_input("/nonexistent/pkgdeck/x.deb");
    assert!(app.opening);
}

#[test]
fn a_reload_that_ends_empty_clears_the_list() {
    let reload = |phase: &str| {
        let mut app = app();
        app.page = Page::Updates;
        rows(
            &mut app,
            json!([row("a", json!({"candidate": "2", "update": "available"}))]),
        );
        // A forced reload keeps the rows on screen while it reads.
        app.retained = Some(app.rows.clone());
        app.ctl.set_busy(true);
        app.ctl.set_rows("[]");
        app.react();
        assert_eq!(app.rows.len(), 1);
        // Nothing arrives after that: the rows are already empty.
        app.ctl
            .set_report_state(json!({"phase": phase}).to_string());
        app.ctl.set_busy(false);
        app.react();
        app
    };
    let done = reload("complete");
    assert!(done.rows.is_empty());
    assert!(done.retained.is_none());
    // Stopped or failed, it said nothing about them: they stay.
    for phase in ["cancelled", "failed"] {
        let stopped = reload(phase);
        assert_eq!(stopped.rows.len(), 1, "{phase}");
        assert!(stopped.retained.is_none(), "{phase}");
    }
}

#[test]
fn a_finished_updates_list_keeps_what_is_waiting() {
    let mut app = app();
    app.page = Page::Updates;
    app.ctl
        .set_report_state(json!({"phase":"complete"}).to_string());
    app.ctl.set_background_state(
        json!({"last_check": 100, "available": 3, "failures": [{"source": "snap", "kind": "unavailable"}],
               "notify": false, "manual": 1, "waiting": "battery", "driver_in_use": true})
        .to_string(),
    );
    app.react();
    app.ctl.set_rows(json!([row("a", json!({}))]).to_string());
    app.react();
    assert_eq!(app.background.available, 0);
    let state: Value = serde_json::from_str(app.ctl.background_state()).unwrap();
    assert_eq!(state["waiting"], "battery");
    assert_eq!(state["driver_in_use"], true);
    assert_eq!(state["manual"], 1);
    assert_eq!(state["failures"][0]["source"], "snap");
    assert!(state["last_check"].as_u64().unwrap() > 100);
}

#[test]
fn update_counts_are_reused_until_the_next_release_even_if_the_clock_moves_back() {
    let mut app = app();
    app.page = Page::Updates;
    let waits = |name, until| row(name, json!({"update":"available","waiting_until":until}));
    rows(
        &mut app,
        json!([
            waits("late", 300),
            waits("early", 200),
            waits("also early", 200),
            row("held", json!({"update":"kept_back","waiting_until":150})),
            row("ready", json!({"update":"available"})),
            row("source", json!({"kind":"source"})),
        ]),
    );
    for (now, built, waiting, selectable) in [
        (100, 100, 3, 1),
        (100, 100, 3, 1),
        (199, 100, 3, 1),
        (200, 200, 1, 3),
        (299, 200, 1, 3),
        (300, 300, 0, 4),
        (301, 300, 0, 4),
        (199, 199, 3, 1),
    ] {
        let summary = app.updates_at(now);
        assert_eq!(summary.as_of, built, "at {now}");
        assert!(summary.valid_at(now), "another draw at {now}");
        assert_eq!(summary.waiting, waiting);
        assert_eq!(summary.kept_back, 1);
        assert_eq!(summary.total, selectable);
        assert_eq!(summary.selected, selectable);
        assert_eq!(
            app.rows
                .iter()
                .filter(|row| row.selectable_update_at(now))
                .count(),
            selectable
        );
    }
    assert_eq!(app.updates_heading(), "5 updates, 1 kept back");
    assert_eq!(app.updates_to_run(), 4);
}

#[test]
fn update_counts_follow_the_shown_rows_and_checks_even_when_lengths_match() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([
            row("a", json!({"update":"available","bytes":u64::MAX})),
            row("b", json!({"update":"available","bytes":42})),
            row(
                "c",
                json!({"source":"snap","update":"available","waiting_until":u64::MAX})
            ),
        ]),
    );
    let all = app.updates_at(10);
    assert_eq!((all.total, all.selected, all.bytes), (2, 2, u64::MAX));
    assert_eq!(app.updates_at(11).as_of, 10);
    assert_eq!(app.updates_heading(), "2 updates, 1 waiting");
    app.unchecked.insert(app.rows[0].identity());
    let only_b = app.updates_at(12);
    assert_eq!((only_b.selected, only_b.bytes), (1, 42));
    assert_eq!(app.updates_at(13).as_of, 12);
    app.unchecked.remove(&app.rows[0].identity());
    app.unchecked.insert(app.rows[1].identity());
    let only_a = app.updates_at(14);
    assert_eq!((only_a.selected, only_a.bytes), (1, u64::MAX));
    assert_ne!(only_a.key, only_b.key);
    assert_ne!(app.unchecked, HashSet::from([app.rows[0].identity()]));
    app.unchecked.clear();
    assert_eq!(app.updates_at(15).key, all.key);

    app.retained = Some(app.rows.clone());
    app.rows[0].update = "kept_back".into();
    app.invalidate();
    app.refresh_items();
    assert_eq!(app.updates_at(16).key, all.key);
    app.retained = None;
    app.invalidate();
    app.refresh_items();
    assert_eq!(app.updates_heading(), "1 update, 1 waiting, 1 kept back");
    assert_eq!(app.updates_to_run(), 1);
    app.page_sources
        .insert(Page::Updates, HashSet::from(["snap".into()]));
    app.invalidate();
    app.refresh_items();
    assert_eq!(app.updates_heading(), "1 waiting");
    assert_eq!(app.updates_to_run(), 0);
    assert_eq!(app.updates_at(u64::MAX).selected, 1);
}

#[test]
fn a_partial_update_cannot_use_positions_from_retained_rows() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([
            row("a", json!({"update":"available"})),
            row("b", json!({"update":"available"}))
        ]),
    );
    app.unchecked.insert(app.rows[0].identity());
    assert_eq!(app.updates_to_run(), 1);
    app.retained = Some(app.rows.clone());
    app.ctl.set_busy(true);
    rows(&mut app, json!([row("new", json!({"update":"available"}))]));
    assert_eq!(app.items.len(), 2);
    assert_eq!(app.rows.len(), 1);
    assert_eq!(app.updates_to_run(), 1);
    app.upgrade_updates();
    assert!(app.active_rows.is_empty());
    assert!(app.confirmation.is_none());
}

#[test]
fn what_is_still_waiting_stays_out_of_the_count_and_update_all() {
    let far = u64::MAX / 2;
    let mut app = app();
    app.page = Page::Updates;
    app.ctl
        .set_report_state(json!({"phase":"complete"}).to_string());
    let ready = row("a", json!({"candidate": "2", "update": "available"}));
    let waiting = row(
        "b",
        json!({"candidate": "3", "update": "available", "waiting_until": far}),
    );
    rows(&mut app, json!([ready, waiting]));
    assert_eq!(app.background.available, 1);
    assert_eq!(app.updates_to_run(), 1);

    // It's never selected: not at first, not when asked, not by Select all.
    let a = app.rows[0].clone();
    let b = app.rows[1].clone();
    assert!(app.row_checked(&a));
    assert!(!app.row_checked(&b));
    assert!(!app.select_all_checks(&b));
    app.set_row_checked(&b, true);
    assert!(!app.row_checked(&b));
    assert!(app.unchecked.is_empty());
    app.set_all_checked(true);
    assert!(!app.row_checked(&b));
    assert_eq!(app.updates_to_run(), 1);
    // With what's ready unchecked, nothing runs.
    app.set_row_checked(&a, false);
    assert_eq!(app.updates_to_run(), 0);
    app.upgrade_updates();
    assert!(app.active_rows.is_empty());
    // Update selected runs what's checked, and never what's waiting.
    let c = row("c", json!({"candidate": "4", "update": "available"}));
    rows(&mut app, json!([ready, waiting, c]));
    let c_row = app.rows[2].clone();
    assert_eq!(app.updates_to_run(), 1);
    assert!(!app.row_checked(&a));
    app.active_rows.insert(a.identity());
    app.upgrade_updates();
    assert_eq!(app.active_rows, HashSet::from([c_row.identity()]));
    app.active_rows.clear();
    app.confirm(false);
    // Once it's ready, it's selected like the others.
    let mut now_ready = b;
    now_ready.waiting_until = None;
    assert!(app.row_checked(&now_ready));

    // With only that left, Update all has nothing to run and starts nothing.
    let mut app = self::app();
    app.page = Page::Updates;
    app.ctl
        .set_report_state(json!({"phase":"complete"}).to_string());
    rows(&mut app, json!([waiting]));
    assert_eq!(app.background.available, 0);
    assert_eq!(app.updates_to_run(), 0);
    app.upgrade_updates();
    assert!(app.active_rows.is_empty());
}

#[test]
fn a_finished_updates_list_sets_the_badge() {
    let mut app = app();
    app.ctl.set_background_state(
        json!({"last_check": 100, "available": 1, "failures": [], "notify": false}).to_string(),
    );
    app.react();
    let updates = json!([
        row("a", json!({"candidate": "2", "update": "available"})),
        row("b", json!({"candidate": "3", "update": "available"})),
        row("c", json!({})),
    ]);
    // Another page's rows leave it alone.
    app.page = Page::Installed;
    app.ctl.set_rows(updates.to_string());
    app.react();
    assert_eq!(app.background.available, 1);
    // A snapshot still reloading doesn't count yet.
    app.page = Page::Updates;
    app.ctl.set_refreshing(true);
    app.ctl.set_rows(json!([updates[0]]).to_string());
    app.react();
    assert_eq!(app.background.available, 1);
    app.ctl.set_refreshing(false);
    app.react();
    assert_eq!(app.background.available, 1);
    // The finished list does, quietly.
    app.ctl
        .set_report_state(json!({"phase":"complete"}).to_string());
    app.ctl.set_rows(updates.to_string());
    app.react();
    assert_eq!(app.background.available, 2);
    assert!(!app.background.notify);
    let saved: Value = serde_json::from_str(&app.settings.last_background_state).unwrap();
    assert_eq!(saved["available"], 2);
    assert!(app.platform.recorded().is_empty());
    // A list narrowed to some sources is only part of the count.
    app.page_sources
        .insert(Page::Updates, ["apt".to_owned()].into_iter().collect());
    app.ctl.set_rows(json!([updates[0]]).to_string());
    app.react();
    assert_eq!(app.background.available, 2);
}

#[test]
fn big_row_lists_come_back_the_same_from_memory() {
    let mut app = app();
    let list = |prefix: &str| {
        Value::Array(
            (0..200)
                .map(|i| row(&format!("{prefix}{i}"), json!({})))
                .collect(),
        )
        .to_string()
    };
    let show = |app: &mut App, text: &str| {
        app.ctl.set_rows(text);
        app.react();
        app.rows[0].name.clone()
    };
    // More lists than are kept, so the first is dropped and parsed again.
    for prefix in ["a", "b", "c", "d", "e"] {
        assert_eq!(show(&mut app, &list(prefix)), format!("{prefix}0"));
    }
    assert_eq!(show(&mut app, &list("a")), "a0");
    // Back to one still kept.
    assert_eq!(show(&mut app, &list("d")), "d0");
    assert_eq!(app.rows.len(), 200);
    assert_eq!(app.parsed.len(), 4);
    // A list under 200 rows is parsed each time, not kept.
    let small = Value::Array((0..199).map(|i| row(&format!("s{i}"), json!({}))).collect());
    assert_eq!(show(&mut app, &small.to_string()), "s0");
    assert!(app.parsed.iter().all(|(_, rows)| rows.len() == 200));
}

#[test]
fn the_window_sleeps_until_something_is_due() {
    let mut app = app();
    let now = Instant::now();
    app.ctl.set_needs_poll(false);
    app.last_poll = now;
    app.next_check = now + Duration::from_secs(60);
    assert_eq!(app.tick(now), SLEEP);
    // Its own timers: a toast that expires, a restart, the next check.
    app.toast = Some(Toast {
        text: "x".into(),
        tone: Tone::Success,
        action: None,
        shown: now,
        lasts: Duration::from_secs(4),
        from_notice: false,
    });
    assert_eq!(app.tick(now), Duration::from_secs(4));
    app.restart_at = Some(now + Duration::from_secs(3));
    assert_eq!(app.tick(now), Duration::from_secs(3));
    app.next_check = now + Duration::from_secs(2);
    assert_eq!(app.tick(now), Duration::from_secs(2));
    // While reading, a worker's reply is picked up the frame it wakes the
    // window, however soon after the last poll.
    app.toast = None;
    app.restart_at = None;
    app.next_check = now + Duration::from_secs(60);
    app.ctl.set_needs_poll(true);
    app.last_poll = now;
    let soon = now + Duration::from_millis(10);
    let wait = app.tick(soon);
    assert_eq!(app.last_poll, soon);
    // Still reading, and nothing is due: it looks again in a second in case
    // a worker stops without a reply.
    assert!(app.ctl.needs_poll());
    assert_eq!(wait, Duration::from_secs(1));
    // While a change runs, its output is read in batches: a poll too soon
    // after the last waits for its turn.
    app.ctl.set_busy(true);
    app.react();
    let sooner = soon + Duration::from_millis(10);
    assert_eq!(app.tick(sooner), POLL_BUSY - Duration::from_millis(10));
    assert_eq!(app.last_poll, soon);
    let later = soon + POLL_BUSY;
    app.tick(later);
    assert_eq!(app.last_poll, later);
}

#[test]
fn wait_for_new_releases_is_saved_where_pkd_reads_it() {
    use pkgdeck_core::release_wait::ReleaseWait;
    let dir = std::env::temp_dir().join(format!("pkgdeck-release-wait-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let open = || {
        let (store, settings) = Store::open(Some(dir.clone()), None);
        App::with_controller(
            Controller::synthetic(empty),
            settings,
            store,
            Platform::start(|| {}),
            Launch::default(),
        )
    };
    let mut app = open();
    assert_eq!(app.release_wait, ReleaseWait::default());
    let wait = ReleaseWait {
        enabled: true,
        hours: 72,
        skipped: vec!["claude".into()],
    };
    let file = dir.join("release-wait.json");

    // A drag saves once, when it lets go.
    app.dragging = true;
    app.set_release_wait(ReleaseWait {
        hours: 5,
        ..wait.clone()
    });
    app.set_release_wait(wait.clone());
    app.tick(Instant::now());
    assert!(!file.exists());
    app.dragging = false;
    app.tick(Instant::now());
    assert_eq!(app.release_wait_error, None);
    assert_eq!(ReleaseWait::load(&file), wait);
    // Back after a restart.
    assert_eq!(open().release_wait, wait);

    // Not being able to save says so.
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "a file, not a folder").unwrap();
    app.set_release_wait(ReleaseWait::default());
    app.tick(Instant::now());
    let error = app.release_wait_error.clone().unwrap();
    assert!(error.starts_with("Couldn't save this: "), "{error}");
    assert!(!error.contains("os error"), "{error}");
    std::fs::remove_file(&dir).unwrap();
}

#[test]
fn settings_wait_for_a_drag_to_end_before_they_are_written() {
    let dir = std::env::temp_dir().join(format!("pkgdeck-drag-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (store, settings) = Store::open(Some(dir.clone()), None);
    let mut app = App::with_controller(
        Controller::synthetic(empty),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    app.tick(Instant::now());
    app.dragging = true;
    app.settings.name_column = 0.4;
    app.tick(Instant::now());
    assert_eq!(app.store.saved().name_column, 0.0);
    app.dragging = false;
    app.tick(Instant::now());
    assert_eq!(app.store.saved().name_column, 0.4);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn sources_can_be_checked_again() {
    let mut app = app();
    // The first check, from the start, ends first.
    let deadline = Instant::now() + Duration::from_secs(20);
    while app.ctl.needs_poll() && Instant::now() < deadline {
        app.tick(Instant::now() + Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.ctl.needs_poll());
    app.ctl.recheck_sources();
    assert!(app.ctl.needs_poll());
}

fn idle_tray_app() -> App {
    let mut app = test_app(Launch {
        background: true,
        ..Launch::default()
    });
    app.platform.record_notifications();
    app.ctl.set_window_open(false);
    // The first check of the sources, from the start, runs even then.
    assert!(!app.idle());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !app.idle() && Instant::now() < deadline {
        app.tick(Instant::now() + Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.idle());
    app
}

#[test]
fn the_tray_is_idle_only_with_nothing_running_or_waiting() {
    let mut app = idle_tray_app();
    app.busy = true;
    assert!(!app.idle());
    app.busy = false;
    app.search_due = Some(Instant::now());
    assert!(!app.idle());
    app.search_due = None;
    app.restart_at = Some(Instant::now());
    assert!(!app.idle());
    app.restart_at = None;
    app.ctl.set_needs_poll(true);
    assert!(!app.idle());
    app.ctl.set_needs_poll(false);
    app.ctl.set_confirmation("{\"title\":\"Remove?\"}");
    assert!(!app.idle());
    app.ctl.set_confirmation(String::new());
    assert!(app.idle());
}

#[test]
fn cleanup_choices_survive_navigation_and_do_not_change_update_sources() {
    let mut app = app();
    app.catalog = serde_json::from_value(json!([
        {"source":"apt", "available":true, "capabilities":["installed","upgrade","clean"]},
        {"source":"dev-caches", "available":true, "capabilities":["clean"]}
    ]))
    .unwrap();
    app.enabled = ["apt".into()].into();
    assert!(app.effective_sources(Page::Clean).contains("dev-caches"));
    assert!(!app.effective_sources(Page::Updates).contains("dev-caches"));
    let row: Row = serde_json::from_value(json!({"kind":"cleanup", "source":"dev-caches", "name":"Compiler cache", "cleanup_key":"sccache", "cleanup_kind":"package_cache"})).unwrap();
    assert!(!app.row_checked(&row));
    app.set_row_checked(&row, true);
    assert!(app.row_checked(&row));
    app.set_row_checked(&row, false);
    app.unchecked.clear();
    assert!(!app.row_checked(&row));
    let saved = serde_json::to_string(&app.settings).unwrap();
    app.settings = serde_json::from_str(&saved).unwrap();
    assert!(!app.row_checked(&row));
    // Turning a source off for updates leaves Clean reading it.
    app.set_source_enabled("apt", false);
    assert!(app.effective_sources(Page::Clean).contains("apt"));
    assert_eq!(app.sources_csv(Page::Clean), "");
    assert!(!app.row_checked(&row));
}

#[test]
fn package_rows_check_on_their_own() {
    let mut app = app();
    let package: Row = serde_json::from_value(row("htop", json!({}))).unwrap();
    assert!(app.row_checked(&package));
    app.set_row_checked(&package, false);
    assert!(!app.row_checked(&package));
    assert!(app.settings.cleanup.excluded.len() == 1, "only sccache");
    app.set_row_checked(&package, true);
    assert!(app.row_checked(&package));
}

#[test]
fn a_clean_filter_with_no_usable_source_reads_nothing() {
    let mut app = app();
    // Clean must not fall back to every source before discovery finishes.
    app.page_sources.insert(Page::Clean, ["gone".into()].into());
    assert_eq!(
        app.sources_csv(Page::Clean),
        pkgdeck_core::backends::NO_BACKENDS
    );
    app.page_sources.clear();
    app.catalog = serde_json::from_value(json!([
        {"source":"apt", "available":true, "capabilities":["installed","upgrade","clean"]},
        {"source":"dev-caches", "available":true, "capabilities":["clean"]}
    ]))
    .unwrap();
    // Sources turned off for updates still count on Clean.
    app.enabled = ["apt".into()].into();
    assert_eq!(app.sources_csv(Page::Clean), "");
    assert_eq!(app.sources_csv(Page::Updates), "apt");
    app.set_page_sources(Page::Clean, ["dev-caches".into()].into());
    assert_eq!(app.sources_csv(Page::Clean), "dev-caches");
    // Choosing every source is the same as no filter.
    app.set_page_sources(Page::Clean, ["apt".into(), "dev-caches".into()].into());
    assert_eq!(app.sources_csv(Page::Clean), "");
    // A filter that matches nothing here reads nothing, not everything.
    app.page_sources.insert(Page::Clean, ["gone".into()].into());
    assert_eq!(
        app.sources_csv(Page::Clean),
        pkgdeck_core::backends::NO_BACKENDS
    );
}

#[test]
fn select_all_never_checks_a_task_that_deletes_data() {
    let mut app = app();
    app.page = Page::Clean;
    let rows = json!([
        {"kind":"cleanup", "name":"one", "source":"dev-caches", "cleanup_key":"one", "cleanup_kind":"package_cache"},
        {"kind":"cleanup", "name":"vol", "source":"docker", "cleanup_key":"vol", "cleanup_kind":"data", "cleanup_opt_in":true},
        {"kind":"cleanup", "name":"deps", "source":"apt", "cleanup_key":"deps", "cleanup_kind":"orphan_dependencies", "cleanup_opt_in":true},
        {"kind":"cleanup", "name":"sccache", "source":"dev-caches", "cleanup_key":"sccache", "cleanup_kind":"package_cache"}
    ]);
    app.ctl.set_rows(rows.to_string());
    app.react();
    app.refresh_items();
    let row = |index: usize| serde_json::from_value::<Row>(rows[index].clone()).unwrap();
    app.set_all_checked(false);
    app.set_all_checked(true);
    assert!(app.row_checked(&row(0)));
    assert!(!app.row_checked(&row(1)));
    assert!(!app.select_all_checks(&row(1)));
    // sccache starts unchecked too, as it keeps its own size.
    assert!(!app.row_checked(&row(3)));
    assert!(!app.select_all_checks(&row(3)));
    // One checked by hand stays checked, and Select none clears it too.
    app.set_row_checked(&row(2), true);
    assert!(app.select_all_checks(&row(2)));
    app.set_all_checked(true);
    assert!(app.row_checked(&row(2)));
    assert!(!app.row_checked(&row(1)));
    app.set_row_checked(&row(3), true);
    app.set_all_checked(true);
    assert!(app.row_checked(&row(3)));
    app.set_all_checked(false);
    assert!((0..4).all(|index| !app.row_checked(&row(index))));
    app.set_all_checked(true);
    assert!(!app.row_checked(&row(3)));
}

#[test]
fn the_heading_toggle_changes_only_ready_updates_in_the_shown_sources() {
    let mut app = app();
    app.page = Page::Updates;
    app.page_sources
        .insert(Page::Updates, HashSet::from(["apt".into()]));
    rows(
        &mut app,
        json!([
            row("a", json!({"update":"available"})),
            row("b", json!({"update":"kept_back"})),
            row("c", json!({"update":"available","waiting_until":u64::MAX})),
            row("d", json!({"update":"available","source":"snap"})),
        ]),
    );
    let shown = app.rows[0].identity();
    let hidden = app.rows[3].identity();
    app.unchecked.insert(hidden.clone());
    assert_eq!(app.updates_to_run(), 1);
    app.set_all_checked(false);
    assert_eq!(app.unchecked, HashSet::from([shown, hidden.clone()]));
    assert_eq!(app.updates_to_run(), 0);
    app.set_all_checked(true);
    assert_eq!(app.unchecked, HashSet::from([hidden]));
    assert_eq!(app.updates_to_run(), 1);
}

#[test]
fn select_all_and_none_touch_every_row_off_clean_and_only_tasks_on_it() {
    let mut app = app();
    app.page = Page::Updates;
    let rows = json!([
        {"kind":"package", "name":"tool", "source":"apt"},
        {"kind":"package", "name":"other", "source":"apt"}
    ]);
    app.ctl.set_rows(rows.to_string());
    app.react();
    app.refresh_items();
    let row = |index: usize| serde_json::from_value::<Row>(rows[index].clone()).unwrap();
    assert!(app.select_all_checks(&row(0)));
    app.set_all_checked(false);
    assert!(!app.row_checked(&row(0)) && !app.row_checked(&row(1)));
    app.set_all_checked(true);
    assert!(app.row_checked(&row(0)) && app.row_checked(&row(1)));
    // On Clean, a row that isn't a task is left as it is.
    app.page = Page::Clean;
    assert!(!app.select_all_checks(&row(0)));
    app.set_all_checked(false);
    assert!(app.row_checked(&row(0)));
}

#[test]
fn clean_selected_reviews_only_the_checked_batch_tasks() {
    let mut app = app();
    app.page = Page::Clean;
    let rows = json!([
        {"kind":"cleanup", "name":"one", "source":"dev-caches", "cleanup_key":"one", "cleanup_kind":"package_cache"},
        {"kind":"cleanup", "name":"two", "source":"dev-caches", "cleanup_key":"two", "cleanup_kind":"package_cache"},
        {"kind":"cleanup", "name":"vol", "source":"docker", "cleanup_key":"vol", "cleanup_kind":"data", "cleanup_opt_in":true}
    ]);
    app.ctl.set_rows(rows.to_string());
    app.react();
    app.refresh_items();
    let two: Row = serde_json::from_value(rows[1].clone()).unwrap();
    app.set_row_checked(&two, false);
    // While an older list is still on screen, nothing is reviewed.
    app.retained = Some(app.rows.clone());
    app.clean_selected();
    assert!(app.active_rows.is_empty());
    app.retained = None;
    app.clean_selected();
    assert_eq!(app.active_rows.len(), 1);
    assert!(app.active_rows.contains(
        &serde_json::from_value::<Row>(rows[0].clone())
            .unwrap()
            .identity()
    ));
    // A volume goes once it's checked.
    let vol: Row = serde_json::from_value(rows[2].clone()).unwrap();
    assert!(!app.row_checked(&vol));
    app.set_row_checked(&vol, true);
    app.clean_selected();
    assert_eq!(app.active_rows.len(), 2);
    assert!(app.active_rows.contains(&vol.identity()));
    // Nothing checked: nothing to review.
    let mut app = self::app();
    app.page = Page::Clean;
    app.ctl.set_rows(json!([rows[2]]).to_string());
    app.react();
    app.refresh_items();
    app.clean_selected();
    assert!(app.active_rows.is_empty());
}

#[test]
fn refresh_failure_survives_the_real_worker_completion() {
    use pkgdeck_core::{
        engine::{Backend, EngineError},
        package::*,
    };
    struct FailingRefresh;
    impl Backend for FailingRefresh {
        fn id(&self) -> &str {
            "flatpak"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Installed, Capability::Refresh]
        }
        fn detect(
            &mut self,
            _: &pkgdeck_core::process::Cancellation,
        ) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn installed(
            &mut self,
            _: &pkgdeck_core::process::Cancellation,
        ) -> Result<Vec<Package>, EngineError> {
            Ok(vec![serde_json::from_value(json!({
                "id":{"backend":"flatpak","name":"fixture","architecture":"all","scope":"system"},
                "display_name":"Fixture","summary":"Disposable fixture","installed_version":"1","candidate_version":"2","update":"available"
            })).unwrap()])
        }
        fn execute(
            &mut self,
            _: &Operation,
            _: &pkgdeck_core::process::Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<OperationOutcome, EngineError> {
            Err(EngineError::InvalidResponse {
                backend: "flatpak".into(),
                reason: "Fixture package server is unavailable".into(),
            })
        }
    }
    fn failing_engine(
        _: &[String],
        _: bool,
        _: pkgdeck_core::host::Authorization,
        _: &pkgdeck_core::process::Cancellation,
    ) -> Result<Engine, EngineError> {
        let mut engine = Engine::default();
        engine.register(FailingRefresh)?;
        Ok(engine)
    }
    let (store, mut settings) = Store::open(None, None);
    settings.source_list = "flatpak".into();
    settings.background_mode = false;
    let mut app = App::with_controller(
        Controller::synthetic(failing_engine),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    app.open_page(Page::Updates);
    let finish = |app: &mut App| {
        let until = Instant::now() + Duration::from_secs(5);
        while !app.idle() && Instant::now() < until {
            app.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(app.idle());
    };
    finish(&mut app);
    assert_eq!(app.rows.iter().filter(|row| row.is_package()).count(), 1);
    app.refresh_page();
    assert!(app.checking_updates);
    finish(&mut app);
    assert!(!app.checking_updates);
    assert_eq!(
        app.read_failures().len(),
        1,
        "completion must preserve the failed index refresh"
    );
    assert_eq!(app.read_failures()[0].source, "flatpak");
    assert!(app.read_failures()[0]
        .detail
        .as_deref()
        .unwrap()
        .contains("Fixture package server"));
    assert_eq!(app.rows.iter().filter(|row| row.is_package()).count(), 1);
    assert!(!app.post_write_reload);
    // A read retaining old rows cannot propose a change from that snapshot.
    app.retained = Some(app.rows.clone());
    app.propose("upgrade-all");
    assert!(!app.busy);
    assert!(app.confirmation.is_none());
    app.retained = None;
}

#[test]
fn refresh_checks_block_changes_and_other_work_keeps_its_existing_rules() {
    let mut app = app();
    let states = [
        (false, false, false, true), // idle
        (true, false, false, false), // loading the list
        (true, true, false, true),   // another write may be queued
        (true, false, true, true),   // background details don't block changes
        (true, true, true, true),
    ];
    for (busy, writing, reading, allowed) in states {
        app.busy = busy;
        app.writing = writing;
        app.reading = reading;
        app.checking_updates = false;
        assert_eq!(app.can_act(), allowed);
        app.checking_updates = true;
        assert!(!app.can_act());
        app.upgrade_updates();
        app.propose("upgrade-all");
        assert!(app.confirmation.is_none());
    }
}

#[test]
fn checks_tell_about_what_automatic_updates_leave_or_say_nothing() {
    let mut app = app();
    // An automatic run installs 3 and leaves 2 for you.
    app.ctl
        .set_background_state(json!({"available": 5, "notify": true, "manual": 2}).to_string());
    app.react();
    assert_eq!(
        app.platform.recorded(),
        [(
            "PkgDeck updates".to_owned(),
            "2 updates available".to_owned()
        )]
    );
    // Do nothing: the badge still counts, and nothing pops up.
    app.settings
        .set_found_updates(crate::settings::FoundUpdates::Nothing);
    app.ctl
        .set_background_state(json!({"available": 3, "notify": true}).to_string());
    app.react();
    assert_eq!(app.background.available, 3);
    assert_eq!(app.platform.recorded().len(), 1);
}

// The menu bar icon needs a running NSApplication, which tests don't have.
#[cfg(target_os = "linux")]
#[test]
fn the_tray_icon_shows_always_with_updates_or_never() {
    use crate::settings::TrayIcon;
    let mut app = app();
    let shown = |app: &mut App, tray: TrayIcon, available: u64| {
        app.settings.tray_icon = tray;
        app.background.available = available;
        app.sync_tray();
        !app.platform.tray_titles().is_empty()
    };
    assert!(shown(&mut app, TrayIcon::Always, 0));
    assert!(!shown(&mut app, TrayIcon::Updates, 0));
    assert!(shown(&mut app, TrayIcon::Updates, 2));
    assert!(!shown(&mut app, TrayIcon::Never, 2));
    // Without background checks there is no icon at all.
    app.settings.background_mode = false;
    assert!(!shown(&mut app, TrayIcon::Always, 2));
}

#[test]
fn the_last_flatpak_link_scope_is_saved_and_starts_the_next_link() {
    let dir = std::env::temp_dir().join(format!("pkgdeck-link-scope-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (store, settings) = Store::open(Some(dir.clone()), None);
    let mut app = App::with_controller(
        Controller::synthetic(empty),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    assert!(!app.ctl.opened_flatpaks_for_system());
    app.choose_opened_flatpak_scope(true);
    assert!(app.ctl.opened_flatpaks_for_system());
    assert!(app.store.saved().opened_flatpaks_for_system);
    // The next start reads it back and tells the controller.
    let (store, settings) = Store::open(Some(dir.clone()), None);
    assert!(settings.opened_flatpaks_for_system);
    let mut again = App::with_controller(
        Controller::synthetic(empty),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    assert!(again.ctl.opened_flatpaks_for_system());
    again.choose_opened_flatpak_scope(false);
    assert!(!again.ctl.opened_flatpaks_for_system());
    assert!(!again.store.saved().opened_flatpaks_for_system);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn settings_tell_the_controller_which_sources_to_leave_for_you() {
    let mut app = app();
    app.settings
        .set_found_updates(crate::settings::FoundUpdates::Install);
    app.settings.set_installs_automatically("apt", false);
    // Waiting for the charger and a free connection starts on.
    app.apply_settings();
    assert!(app.ctl.auto_update());
    assert_eq!(app.ctl.manual_sources(), ["apt"]);
    assert_eq!(
        app.ctl.waits(),
        pkgdeck_core::hold::Waits {
            battery: true,
            metered: true
        }
    );
    app.settings.wait_for_charger = false;
    app.apply_settings();
    assert!(!app.ctl.waits().battery && app.ctl.waits().metered);
}

/// A real worker over one source whose reads are slow enough that a page
/// switch lands while they still run. Nothing has an update and nothing
/// needs cleaning, so Updates and Clean are empty, like most days.
mod slow_source {
    use pkgdeck_core::{
        engine::{Backend, Engine, EngineError},
        package::*,
        process::Cancellation,
    };
    use serde_json::json;

    pub const INSTALLED: usize = 50;

    fn slow() {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    fn installed() -> Vec<Package> {
        (0..INSTALLED)
            .map(|n| {
                serde_json::from_value(json!({
                    "id": {"backend": "flatpak", "name": format!("app{n}"), "architecture": "all", "scope": "system"},
                    "display_name": format!("App {n}"), "summary": "", "installed_version": "1", "update": "current"
                }))
                .unwrap()
            })
            .collect()
    }

    struct SlowSource;
    impl Backend for SlowSource {
        fn id(&self) -> &str {
            "flatpak"
        }
        fn capabilities(&self) -> &[Capability] {
            &[Capability::Search, Capability::Installed, Capability::Clean]
        }
        fn detect(&mut self, _: &Cancellation) -> Result<Availability, EngineError> {
            Ok(Availability::Available)
        }
        fn search(&mut self, query: &str, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            slow();
            Ok(installed()
                .into_iter()
                .filter(|package| package.id.name.contains(query))
                .collect())
        }
        fn installed(&mut self, _: &Cancellation) -> Result<Vec<Package>, EngineError> {
            slow();
            Ok(installed())
        }
        fn cleanup(&mut self, _: &Cancellation) -> Result<Vec<CleanupItem>, EngineError> {
            slow();
            Ok(vec![])
        }
        fn execute(
            &mut self,
            _: &Operation,
            _: &Cancellation,
            _: &mut dyn FnMut(Progress),
        ) -> Result<OperationOutcome, EngineError> {
            unreachable!("nothing is changed")
        }
    }

    pub fn engine(
        _: &[String],
        _: bool,
        _: pkgdeck_core::host::Authorization,
        _: &Cancellation,
    ) -> Result<Engine, EngineError> {
        let mut engine = Engine::default();
        engine.register(SlowSource)?;
        Ok(engine)
    }
}

/// Leaving a section while it reloads, for every pair of sections, straight
/// or by way of Settings. Once the old rows are let go, the window shows
/// exactly the controller's rows, never the section it left. Updates once
/// listed every installed package as an update this way.
#[test]
fn every_section_shows_its_own_rows_after_leaving_one_mid_reload() {
    let sections = [Page::Search, Page::Installed, Page::Updates, Page::Clean];
    let identities = |rows: &[Row]| rows.iter().map(Row::identity).collect::<Vec<_>>();
    // Every case runs; the ones that went wrong are listed at the end.
    let wrong = std::cell::RefCell::new(std::collections::BTreeMap::<String, String>::new());
    let mirrors_controller = |app: &App, case: &str| {
        if app.retained.is_some() || wrong.borrow().contains_key(case) {
            return;
        }
        let held: Vec<Row> = model::parse(app.ctl.rows());
        let not_updates = app
            .items
            .iter()
            .filter(|item| app.page == Page::Updates && app.rows[item.raw].update != "available")
            .count();
        if identities(&app.rows) != identities(&held) || not_updates > 0 {
            wrong.borrow_mut().insert(
                case.to_owned(),
                format!(
                    "shows {} rows ({not_updates} with no update on Updates), the controller holds {}",
                    app.rows.len(),
                    held.len()
                ),
            );
        }
    };
    for from in sections {
        for to in sections.into_iter().filter(|&to| to != from) {
            for by_settings in [false, true] {
                let case = format!("{from:?} -> {to:?}, by Settings: {by_settings}");
                let (store, mut settings) = Store::open(None, None);
                settings.source_list = "flatpak".into();
                settings.background_mode = false;
                let mut app = App::with_controller(
                    Controller::synthetic(slow_source::engine),
                    settings,
                    store,
                    Platform::start(|| {}),
                    Launch::default(),
                );
                app.ctl.set_window_open(true);
                let run = |app: &mut App, check: &dyn Fn(&App)| {
                    let until = Instant::now() + Duration::from_secs(10);
                    loop {
                        app.tick(Instant::now());
                        app.refresh_items();
                        check(app);
                        if app.idle() || Instant::now() >= until {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    assert!(app.idle(), "{case}: still loading");
                };
                app.query = "app".into();
                app.open_page(from);
                // The window starts on Search, so going there reads nothing.
                app.submit_search();
                run(&mut app, &|_| {});
                assert!(!app.rows.is_empty() || matches!(from, Page::Updates | Page::Clean));
                // Reload the section on screen, as Refresh or a finished
                // change does, and leave it while that still reads.
                app.reload(true, true);
                assert!(app.busy, "{case}: the reload must still run");
                if by_settings {
                    app.open_page(Page::Settings);
                    app.tick(Instant::now());
                }
                app.open_page(to);
                app.refresh_items();
                mirrors_controller(&app, &case);
                run(&mut app, &|app| mirrors_controller(app, &case));
                mirrors_controller(&app, &case);
            }
        }
    }
    let wrong = wrong.into_inner();
    assert!(
        wrong.is_empty(),
        "{} of 24 cases showed another section's rows:\n{}",
        wrong.len(),
        wrong
            .iter()
            .map(|(case, what)| format!("{case}: {what}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn row_buttons_on_kept_rows_wait_for_the_reload() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    app.choose(1, false);
    // A reload streams fewer rows than the list it keeps on screen.
    app.retained = Some(app.rows.clone());
    app.ctl.set_busy(true);
    app.react();
    rows(&mut app, json!([row("a", json!({}))]));
    assert_eq!(app.items.len(), 2);
    app.run_row_action(1);
    app.run_adopt();
    assert!(app.active_rows.is_empty());
}

/// However the window came to hold another section's rows, a section it
/// opens never shows them, even when the controller's rows don't change.
#[test]
fn a_section_drops_rows_it_holds_for_another_one() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    // A reload keeps them on screen while the controller has none.
    app.retained = Some(app.rows.clone());
    app.ctl.set_busy(true);
    app.react();
    rows(&mut app, json!([]));
    assert_eq!(app.rows.len(), 2);
    app.open_page(Page::Updates);
    app.refresh_items();
    assert!(app.shown_rows().is_empty());
    assert!(app.items.is_empty());
}

#[test]
fn idle_choices_cover_the_branches_a_busy_window_skips() {
    let mut app = app();
    app.sort = Some((Column::Name, false));
    app.save_settings();
    assert_eq!(app.settings.sort_column, "name");
    assert!(!app.settings.sort_ascending);

    let now = Instant::now();
    app.hover_warm = Some((0, now - Duration::from_secs(1)));
    app.warmed = Some(0);
    app.tick(now);
    assert!(app.hover_warm.is_none());
    assert_eq!(app.warmed, Some(0));

    app.drawer_open = true;
    app.toast_action(ToastAction::Details);
    assert!(app.drawer_open);

    app.page = Page::Installed;
    app.selected = Some("gone".into());
    app.retained = Some(vec![]);
    app.restore_selection();
    assert_eq!(app.selected.as_deref(), Some("gone"));

    app.opened = None;
    app.selected = None;
    app.retained = None;
    app.run_page_action();
    app.propose("pin");
    app.open_file(std::path::Path::new("relative"));
    assert!(!app.opening);

    app.page = Page::Installed;
    rows(&mut app, json!([row("htop", json!({}))]));
    app.choose(0, false);
    app.items[0].variants = vec![0];
    app.sort = Some((Column::Version, true));
    app.choose_scope(0);
    assert!(app.scope_choices.is_empty());
    assert_eq!(app.settings.sort_column, "version");
}

#[test]
fn a_hover_warms_only_a_new_visible_package_after_the_hover_delay() {
    let mut app = app();
    app.settings.background_mode = false;
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([row("first", json!({})), row("second", json!({}))]),
    );
    app.hovered_row(Some(0));
    let (_, entered) = app.hover_warm.expect("the pointer is over a package");

    app.tick(entered + WARM_AFTER - Duration::from_nanos(1));
    assert_eq!(
        app.warmed, None,
        "a pointer crossing a row does not prefetch it"
    );

    app.retained = Some(app.rows.clone());
    app.tick(entered + WARM_AFTER);
    assert_eq!(
        app.warmed, None,
        "rows retained during a reload are not prefetched"
    );
    assert!(app.hover_warm.is_some());

    app.retained = None;
    app.tick(entered + WARM_AFTER);
    assert_eq!(
        app.warmed,
        Some(0),
        "the same visible package can now be prefetched"
    );
    assert!(app.hover_warm.is_none());

    let now = entered + WARM_AFTER * 2;
    for raw in [app.rows.len(), app.rows.len() + 1] {
        // A reply can replace the list between the hover and the next tick.
        app.hover_warm = Some((raw, entered));
        app.tick(now);
        assert_eq!(
            app.warmed,
            Some(0),
            "a vanished row is not a prefetch target"
        );
        assert!(app.hover_warm.is_none());
    }

    app.hover_warm = Some((1, entered));
    app.tick(now);
    assert_eq!(
        app.warmed,
        Some(1),
        "a different visible package can be prefetched"
    );
}

#[test]
fn row_highlights_stop_at_the_end_of_the_visible_flash() {
    let mut app = app();
    app.settings.background_mode = false;
    let shown = Instant::now();
    app.flashes.insert("changed-package".into(), shown);
    app.tick(shown + FLASH - Duration::from_nanos(1));
    assert!(app.flashes.contains_key("changed-package"));
    app.tick(shown + FLASH);
    assert!(!app.flashes.contains_key("changed-package"));
}

#[test]
fn a_closed_window_stays_in_the_tray_only_in_background_mode() {
    let mut app = app();
    assert!(app.settings.background_mode);
    assert_eq!(
        app.stays_in_tray(),
        cfg!(any(target_os = "macos", target_os = "linux"))
    );
    app.settings.background_mode = false;
    assert!(!app.stays_in_tray());
    app.settings.background_mode = true;
    app.force_quit = true;
    assert!(!app.stays_in_tray());
}

#[test]
fn memory_goes_back_only_when_work_has_just_ended() {
    assert!(went_idle(true, false));
    assert!(!went_idle(true, true));
    assert!(!went_idle(false, false));
    assert!(!went_idle(false, true));
}

#[test]
fn the_tray_restarts_once_after_continuous_idle_time() {
    if !crate::platform::private_events(
        "app::tests::the_tray_restarts_once_after_continuous_idle_time",
    ) {
        return;
    }
    let mut app = idle_tray_app();
    let mut tray = Tray::new(true);
    let step =
        |app: &mut App, tray: &mut Tray| app.tray_step(tray, |_| panic!("unexpected restart"));
    let period = Ok(Duration::from_millis(500));
    app.window_request = WindowRequest::Hide;
    assert_eq!(step(&mut app, &mut tray), period);
    assert_eq!(app.window_request, WindowRequest::None);
    assert!(tray.was_idle && tray.idle_since.is_some());

    // Even when the old deadline has passed, a new review blocks restart.
    let old = Instant::now() - SETTLE;
    tray.idle_since = Some(old);
    app.ctl.set_confirmation("Review the update");
    assert_eq!(step(&mut app, &mut tray), period);
    assert!(app.confirm_open && !tray.was_idle);
    assert_eq!(tray.idle_since, None);
    assert!(tray.fresh_due);
    app.ctl.set_confirmation(String::new());
    let resumed = Instant::now();
    assert_eq!(step(&mut app, &mut tray), period);
    assert!(tray.was_idle && !app.confirm_open);
    assert!(tray.idle_since.is_some_and(|at| at >= resumed));

    // An Open already waiting in the queue wins over a due restart.
    tray.idle_since = Some(old);
    crate::platform::send(Event::Open);
    assert_eq!(step(&mut app, &mut tray), Err(TrayExit::Show));
    assert!(tray.fresh_due);
    assert_eq!(app.window_request, WindowRequest::None);

    // A failed replacement leaves this process answering the tray. Saving
    // is required even during a drag, when tick would normally skip it.
    app.dragging = true;
    app.sort = Some((Column::Version, false));
    let mut attempts = 0;
    assert_eq!(
        app.tray_step(&mut tray, |app| {
            attempts += 1;
            assert_eq!(app.settings.sort_column, "version");
            assert!(!app.settings.sort_ascending);
            std::io::Error::other("test restart failed")
        }),
        period
    );
    assert_eq!(attempts, 1);
    assert!(!tray.fresh_due);
    assert_eq!(tray.idle_since, Some(old));
    assert_eq!(step(&mut app, &mut tray), period);
    crate::platform::send(Event::Open);
    assert_eq!(step(&mut app, &mut tray), Err(TrayExit::Show));
    assert_eq!(app.window_request, WindowRequest::None);
    app.sort = Some((Column::Summary, true));
    crate::platform::send(Event::Quit);
    assert_eq!(step(&mut app, &mut tray), Err(TrayExit::Quit));
    assert!(app.force_quit && app.settings.sort_ascending);
    assert_eq!(app.settings.sort_column, "summary");
}

// The tray loop shows the menu bar icon and waits on the NSApplication,
// which tests don't have: these run on Linux.

/// Stands in for starting fresh, which a test can't: the tray quits
/// instead.
#[cfg(target_os = "linux")]
fn quit_instead(app: &mut App) -> std::io::Error {
    app.window_request = WindowRequest::Quit;
    std::io::Error::other("no new program image in a test")
}

/// Claims a listener for `app` and hands it `input` after `after`, so a
/// tray that waits too long still returns.
#[cfg(target_os = "linux")]
fn second_launch(app: &mut App, name: &str, input: &'static str, after: Duration) {
    let path = std::env::temp_dir().join(format!("pkgdeck-tray-{name}-{}", std::process::id()));
    app.listener = crate::opening::claim(&path, "", false, || {}).unwrap();
    std::thread::spawn(move || {
        std::thread::sleep(after);
        crate::opening::forward(&path, input);
    });
}

#[cfg(target_os = "linux")]
#[test]
fn the_tray_returns_when_the_window_is_asked_for_or_quit() {
    if !crate::platform::private_events(
        "app::tests::the_tray_returns_when_the_window_is_asked_for_or_quit",
    ) {
        return;
    }
    let mut app = app();
    app.window_request = WindowRequest::Show;
    assert_eq!(
        app.wait_in_tray(false, |_| unreachable!("not idle long enough")),
        TrayExit::Show
    );
    assert_eq!(app.window_request, WindowRequest::None);
    app.window_request = WindowRequest::Quit;
    assert_eq!(
        app.wait_in_tray(false, |_| unreachable!("not idle long enough")),
        TrayExit::Quit
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_second_launch_shows_the_window_and_opens_only_a_real_input() {
    if !crate::platform::private_events(
        "app::tests::a_second_launch_shows_the_window_and_opens_only_a_real_input",
    ) {
        return;
    }
    // A tray that never hears the launch quits once it settled.
    let mut app = app();
    second_launch(&mut app, "show", "", Duration::ZERO);
    assert_eq!(app.wait_in_tray(true, quit_instead), TrayExit::Show);
    // Only showing the window is no request to open a file.
    assert!(!app.opening);
    assert_ne!(app.ctl.status().to_string(), "Choose an installation file.");
    let mut app = self::app();
    second_launch(
        &mut app,
        "open",
        "/nonexistent/pkgdeck/x.deb",
        Duration::ZERO,
    );
    assert_eq!(app.wait_in_tray(true, quit_instead), TrayExit::Show);
    assert!(app.opening, "the file opens");
}

#[cfg(target_os = "linux")]
#[test]
fn the_tray_answers_its_menu_while_it_waits() {
    if !crate::platform::private_events("app::tests::the_tray_answers_its_menu_while_it_waits") {
        return;
    }
    let mut app = app();
    let menu = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(50));
        crate::platform::send(Event::Quit);
    });
    assert_eq!(app.wait_in_tray(true, quit_instead), TrayExit::Quit);
    menu.join().expect("the menu's thread ends");
    assert!(app.force_quit, "the tray heard its Quit");
}

#[cfg(target_os = "linux")]
#[test]
fn an_idle_tray_starts_fresh_once_it_settled() {
    if !crate::platform::private_events("app::tests::an_idle_tray_starts_fresh_once_it_settled") {
        return;
    }
    let mut app = app();
    let started = Instant::now();
    let mut tries = 0;
    let exit = app.wait_in_tray(true, |app| {
        tries += 1;
        quit_instead(app)
    });
    assert_eq!(exit, TrayExit::Quit);
    assert_eq!(tries, 1);
    let waited = started.elapsed();
    assert!(waited >= SETTLE, "started fresh after {waited:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_tray_with_nothing_due_never_starts_fresh() {
    if !crate::platform::private_events("app::tests::a_tray_with_nothing_due_never_starts_fresh") {
        return;
    }
    let mut app = app();
    second_launch(&mut app, "stay", "", SETTLE + Duration::from_secs(1));
    assert_eq!(
        app.wait_in_tray(false, |_| unreachable!("starting fresh was not due")),
        TrayExit::Show
    );
}

#[test]
fn update_notices_need_background_mode() {
    let mut app = app();
    app.settings.background_mode = false;
    app.ctl
        .set_auto_update_result(json!({"updated": 2, "failed": 0, "total": 2}).to_string());
    app.react();
    assert!(app.platform.recorded().is_empty());
}

#[test]
fn the_request_to_restart_stays_for_a_day() {
    let mut app = app();
    app.ctl.set_self_update("manual");
    app.react();
    let shown = app.restart_toast.as_ref().expect("asks to restart").shown;
    app.tick(shown + Duration::from_secs(23 * 60 * 60));
    assert!(app.restart_toast.is_some());
    app.tick(shown + Duration::from_secs(24 * 60 * 60));
    assert!(app.restart_toast.is_none());
}

#[test]
fn the_badge_counts_updates_and_hides_at_zero() {
    assert_eq!(badge(0), "");
    assert_eq!(badge(1), "1");
    assert_eq!(badge(12), "12");
}

#[test]
fn a_new_plan_that_must_choose_where_it_installs_asks_in_the_dialog() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({}))]));
    app.choose(0, true);
    app.review_on = ReviewOn::Page(app.selected.clone().unwrap());
    app.ctl
        .set_confirmation_data(json!({"action": "Remove A"}).to_string());
    app.ctl.set_confirmation("Remove A?");
    app.react();
    assert!(app.review_on_page && !app.confirm_open);
    app.ctl
        .set_confirmation_data(json!({"action": "Install", "flatpak_scope": "user"}).to_string());
    app.ctl.set_confirmation("Install A?");
    app.react();
    assert!(app.confirm_open);
}

#[test]
fn turning_a_review_down_lets_its_rows_go() {
    let mut app = app();
    app.active_rows.insert("a".into());
    app.confirm(true);
    assert!(app.active_rows.contains("a"), "an approved change runs");
    app.confirm(false);
    assert!(app.active_rows.is_empty());
}

#[test]
fn hiding_a_toast_dismisses_only_the_notice_it_came_from() {
    let mut app = app();
    app.ctl
        .set_notice(json!({"kind": "info", "title": "Nothing to do"}).to_string());
    app.react();
    assert!(app.toast.as_ref().is_some_and(|toast| toast.from_notice));
    app.toast = Some(Toast {
        text: "Copied".into(),
        tone: Tone::Accent,
        action: None,
        shown: Instant::now(),
        lasts: Duration::from_secs(5),
        from_notice: false,
    });
    app.hide_toast();
    assert!(app.toast.is_none());
    assert!(!app.notice.is_empty(), "the notice stays");
}

#[test]
fn rows_that_cannot_update_are_never_unchecked() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([row("k", json!({"update": "kept_back", "candidate": "2"}))]),
    );
    let kept = app.rows[0].clone();
    app.set_row_checked(&kept, false);
    assert!(app.unchecked.is_empty());
}

#[test]
fn opening_the_search_page_again_keeps_its_results() {
    let mut app = app();
    app.query = "x".into();
    rows(&mut app, json!([row("a", json!({}))]));
    app.open_page(Page::Search);
    assert!(!app.busy, "no new search");
    app.open_page(Page::Settings);
    assert!(!app.busy, "Settings lists nothing");
}

#[test]
fn a_reload_keeps_the_selection_only_when_asked() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({}))]));
    app.choose(0, false);
    app.reload(false, true);
    assert!(app.selected.is_some());
    app.reload(false, false);
    assert!(app.selected.is_none());
}

#[test]
fn a_retry_reads_the_source_again() {
    let mut app = app();
    app.page = Page::Installed;
    app.retry_source("apt");
    assert!(app.busy);
}

#[test]
fn only_package_rows_warm_their_details() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([
            row("a", json!({})),
            row(
                "snap",
                json!({"kind": "failure", "source": "snap", "summary": "down"})
            )
        ]),
    );
    app.hovered_row(Some(0));
    assert!(app.hover_warm.is_some());
    app.hovered_row(Some(1));
    assert!(app.hover_warm.is_none());
    app.hovered_row(Some(9));
    assert!(app.hover_warm.is_none());
}

#[test]
fn a_selection_the_filter_hides_is_let_go() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([row("gimp", json!({})), row("htop", json!({}))]),
    );
    app.choose(1, false);
    app.filter = "gim".into();
    app.invalidate();
    app.restore_selection();
    assert!(app.selected.is_none());
}

#[test]
fn a_row_action_reviews_on_the_page_only_for_the_open_row() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("a", json!({})), row("b", json!({}))]));
    app.choose(0, true);
    app.run_row_action(1);
    assert_eq!(app.review_on, ReviewOn::Dialog);
}

#[test]
fn update_all_runs_when_everything_that_can_update_is_checked() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([
            row("a", json!({"update": "available", "candidate": "2"})),
            row("k", json!({"update": "kept_back", "candidate": "2"}))
        ]),
    );
    assert_eq!(app.items.len(), 2);
    app.upgrade_updates();
    // Update all covers the whole page.
    assert_eq!(app.active_rows.len(), 2);
}

#[test]
fn a_failure_reason_comes_from_that_sources_failure_row() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([
            row("a", json!({"summary": "An app"})),
            // A package from that source is not its failure.
            row("b", json!({"source": "snap", "summary": "A snap"})),
            row(
                "snap",
                json!({"kind": "failure", "source": "snap", "summary": "snapd is not running"})
            )
        ]),
    );
    assert_eq!(app.failure_reason("snap"), "snapd is not running");
}

#[test]
fn a_dropped_file_opens_like_a_second_launch() {
    let mut app = app();
    app.open_file(std::path::Path::new("/nonexistent/pkgdeck/x.deb"));
    assert!(app.opening);
}

#[test]
fn the_tray_icon_follows_the_accent() {
    let mut app = app();
    let green = crate::ui::theme::logo_tint(crate::settings::Accent::Green, None);
    assert_ne!(app.platform.icon(), green);
    app.settings.accent = crate::settings::Accent::Green;
    app.sync_icon();
    assert_eq!(app.platform.icon(), green);
}

#[test]
fn updates_are_not_checked_again_while_a_review_waits() {
    let mut app = app();
    app.page = Page::Updates;
    app.ctl.set_source_catalog(
        json!([{"source":"npm", "available":true, "capabilities":["installed"]}]).to_string(),
    );
    app.ctl.set_confirmation("Review npm upgrade");
    app.react();
    assert!(app.confirmation.is_some());
    app.refresh_page();
    assert!(!app.checking_updates);
    assert!(!app.busy);
}

#[test]
fn disabling_background_checks_does_not_leave_an_expired_wakeup() {
    let mut app = app();
    app.settings.background_mode = false;
    app.ctl.set_needs_poll(false);
    let now = Instant::now();
    app.next_check = now;
    assert_eq!(app.tick(now), SLEEP);
}

#[test]
fn quit_wins_over_later_tray_commands_in_the_same_batch() {
    if !crate::platform::private_events(
        "app::tests::quit_wins_over_later_tray_commands_in_the_same_batch",
    ) {
        return;
    }
    for later in [Event::Open, Event::Toggle, Event::NotificationClicked] {
        let mut app = idle_tray_app();
        let mut tray = Tray::new(false);
        let page = app.page;
        app.handle(Event::Quit);
        app.handle(later);
        assert_eq!(
            app.tray_step(&mut tray, |_| panic!("not restarting")),
            Err(TrayExit::Quit)
        );
        assert!(app.force_quit);
        assert_eq!(app.page, page);
    }
}

#[test]
fn tray_quit_cancels_the_queue_and_polls_the_running_write_to_completion() {
    if !crate::platform::private_events(
        "app::tests::tray_quit_cancels_the_queue_and_polls_the_running_write_to_completion",
    ) {
        return;
    }
    use pkgdeck_app::controller::Controller;
    use pkgdeck_core::{
        activity::{History, State},
        fake::Fake,
        package::Capability,
    };

    fn engine(
        _: &[String],
        _: bool,
        _: pkgdeck_core::host::Authorization,
        _: &pkgdeck_core::process::Cancellation,
    ) -> Result<Engine, pkgdeck_core::engine::EngineError> {
        let packages = ["first", "second"].map(|name| {
            serde_json::from_value(json!({
                "id": {"backend":"flatpak","name":name,"architecture":"all","scope":"system"},
                "display_name":name,"summary":"","installed_version":"1","update":"current"
            }))
            .expect("synthetic installed package")
        });
        let mut engine = Engine::default();
        engine.register(
            Fake::new("flatpak", &[Capability::Installed, Capability::Remove])
                .listing(packages.into()),
        )?;
        Ok(engine)
    }

    struct ActivityDir(std::path::PathBuf);
    impl Drop for ActivityDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!("pkgdeck-tray-quit-{}", std::process::id()));
    std::fs::create_dir(&path).expect("private activity directory");
    let dir = ActivityDir(path);
    let path = dir.0.join("activity.json");
    let history = History::new(path.clone());
    let (store, mut settings) = Store::open(None, None);
    settings.source_list = "flatpak".into();
    settings.tray_icon = crate::settings::TrayIcon::Never;
    let mut app = App::with_controller(
        Controller::synthetic_with_activity(engine, path),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    app.platform.record_notifications();
    app.ctl.set_window_open(false);
    app.open_page(Page::Installed);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.idle() {
        assert!(
            Instant::now() < deadline,
            "installed packages never arrived"
        );
        app.ctl.poll();
        app.react();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.rows.len(), 2);

    // No poll between confirmations. Even a fast worker still owns the
    // first change until the controller processes its final reply.
    for index in [0, 1] {
        app.ctl.propose("remove", index);
        app.ctl.confirm(true);
        app.react();
    }
    assert!(app.busy && app.writing);
    let entries = history.entries().expect("queued changes");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].state, State::Running);
    assert_eq!(entries[1].state, State::Queued);

    app.handle(Event::Quit);
    assert_eq!(app.window_request, WindowRequest::None);
    assert!(app.force_quit && app.close_pending);
    assert!(app.ctl.status().starts_with("Cancelling"));
    let entries = history.entries().expect("cancelled queue");
    assert_eq!(entries[0].state, State::Running);
    assert_eq!(entries[1].state, State::Cancelled);

    let mut tray = Tray::new(true);
    loop {
        app.last_poll = Instant::now() - POLL_BUSY;
        match app.tray_step(&mut tray, |_| panic!("restarted during shutdown")) {
            Err(TrayExit::Quit) => break,
            Err(TrayExit::Show) => panic!("showed the window during shutdown"),
            Ok(_) => {
                assert!(Instant::now() < deadline, "the write did not settle");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
    assert!(!app.busy && !app.writing && !app.post_write_reload);
    assert!(!app.notice.is_empty(), "the final reply must reach the app");
    let entries = history.entries().expect("final activity");
    assert!(entries[0].finished_at.is_some());
    assert_eq!(entries[1].state, State::Cancelled);
}

#[test]
fn tray_quit_cancels_a_read_and_ignores_commands_until_it_finishes() {
    let mut app = idle_tray_app();
    app.open_page(Page::Installed);
    assert!(app.busy && app.reading && !app.writing);
    app.handle(Event::Open);
    app.handle(Event::Quit);
    assert!(app.ctl.status().starts_with("Cancelling"));
    for event in [
        Event::Open,
        Event::Toggle,
        Event::NotificationClicked,
        Event::Quit,
    ] {
        app.handle(event);
        assert_eq!(app.window_request, WindowRequest::None);
        assert_eq!(app.page, Page::Installed);
    }
    app.search_due = Some(Instant::now());
    app.next_check = Instant::now();
    let check = app.next_check;
    app.last_poll = Instant::now();
    assert_eq!(app.tick(app.last_poll), POLL_BUSY);
    assert!(app.search_due.is_some());
    assert_eq!(app.next_check, check);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.window_request == WindowRequest::None {
        assert!(Instant::now() < deadline, "the read did not settle");
        app.tick(app.last_poll + POLL_BUSY);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!app.busy && !app.reading);
    assert_eq!(app.window_request, WindowRequest::Quit);
}

#[test]
fn tray_quit_waits_for_a_background_write_without_a_busy_transition() {
    if !crate::platform::private_events(
        "app::tests::tray_quit_waits_for_a_background_write_without_a_busy_transition",
    ) {
        return;
    }
    let mut app = idle_tray_app();
    app.ctl.set_writing(true);
    app.react();
    assert!(app.writing && !app.busy);
    app.handle(Event::Quit);
    let mut tray = Tray::new(true);
    assert!(app
        .tray_step(&mut tray, |_| panic!("unexpected restart"))
        .is_ok());
    app.ctl.set_writing(false);
    app.ctl.set_notification_history("final history");
    assert_eq!(
        app.tray_step(&mut tray, |_| panic!("unexpected restart")),
        Err(TrayExit::Quit)
    );
    assert_eq!(app.settings.notification_history, "final history");
}

#[test]
fn tray_quit_cancels_a_quiet_read_even_when_the_window_is_not_busy() {
    let mut app = idle_tray_app();
    app.open_page(Page::Installed);
    // A quiet reload has a reader behind cached rows without a busy indicator.
    app.ctl.set_busy(false);
    app.react();
    assert!(app.reading && !app.busy);
    app.handle(Event::Quit);
    assert!(app.ctl.status().starts_with("Cancelling"));
    assert_eq!(app.window_request, WindowRequest::None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.window_request == WindowRequest::None {
        assert!(Instant::now() < deadline, "quiet read never ended");
        app.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!app.reading);
    assert_eq!(app.window_request, WindowRequest::Quit);
}

#[test]
fn shutdown_waits_for_an_approval_already_requested_without_a_package_job() {
    let mut app = app();
    app.ctl.allow_system_updates(true);
    assert!(app.ctl.needs_poll());
    app.quit();
    assert!(app.close_pending && app.force_quit);
    assert_eq!(app.window_request, WindowRequest::None);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.window_request != WindowRequest::Quit {
        assert!(Instant::now() < deadline, "quit did not settle");
        app.ctl.poll();
        app.react();
        std::thread::yield_now();
    }
    assert_eq!(
        app.ctl.approval_error().to_string(),
        "PkgDeck's system helper is not installed"
    );
}

#[test]
fn closing_polls_a_busy_job_at_the_deadline_and_stops_after_quit() {
    let mut app = app();
    app.settings.background_mode = false;
    app.ctl.set_busy(true);
    app.react();
    assert!(!app.close_requested());
    app.handle(Event::Open);
    assert_eq!(app.window_request, WindowRequest::None);

    let start = app.last_poll;
    let due = start + POLL_BUSY;
    app.tick(due - Duration::from_millis(1));
    assert_eq!(app.last_poll, start);
    app.tick(due);
    assert_eq!(app.last_poll, due);

    app.ctl.set_busy(false);
    app.react();
    assert_eq!(app.window_request, WindowRequest::Quit);
    app.handle(Event::Open);
    assert_eq!(app.window_request, WindowRequest::Quit);
    app.ctl.set_needs_poll(true);
    app.tick(due + POLL_BUSY);
    assert_eq!(app.last_poll, due);
}

#[test]
fn a_quiet_read_or_write_replaces_the_cancel_target_even_within_one_poll() {
    let mut app = app();
    app.ctl.set_reading(true);
    app.react();
    let read = app.ui.job_id;
    // The old job ends and another starts before the window reacts.
    app.ctl.set_reading(false);
    app.ctl.set_reading(true);
    app.react();
    assert!(app.reading && !app.busy);
    assert_ne!(app.ui.job_id, read);

    app.ctl.set_reading(false);
    app.ctl.set_writing(true);
    app.react();
    let write = app.ui.job_id;
    app.ctl.set_writing(false);
    app.ctl.set_writing(true);
    app.react();
    assert!(app.writing && !app.busy);
    assert_ne!(app.ui.job_id, write);
}

#[test]
fn progress_keeps_the_cancel_target_until_the_activity_changes() {
    let mut app = app();
    app.ctl.set_writing(true);
    app.ctl.set_progress(r#"{"activity_id":7,"done":1}"#);
    app.react();
    let job = app.ui.job_id;
    app.ctl.set_progress(r#"{"activity_id":7,"done":2}"#);
    app.react();
    assert_eq!(app.ui.job_id, job);
    app.ctl.set_progress(r#"{"activity_id":8,"done":0}"#);
    app.react();
    assert_ne!(app.ui.job_id, job);
}

#[test]
fn filtering_cancels_a_row_review_only_when_the_row_disappears() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([row("gimp", json!({})), row("htop", json!({}))]),
    );
    app.choose(0, true);
    app.propose("remove");
    app.ctl.set_confirmation("Remove GIMP?");
    app.react();
    assert!(app.review_on_page);
    assert!(!app.can_propose());

    app.filter = "gim".into();
    app.invalidate();
    app.refresh_items();
    assert!(app.review_on_page);
    assert_eq!(app.confirmation_text(), "Remove GIMP?");
    assert_eq!(app.active_rows, HashSet::from([app.rows[0].identity()]));

    app.filter = "htop".into();
    app.invalidate();
    app.refresh_items();
    assert!(app.selected.is_none() && !app.page_open);
    assert!(!app.review_on_page && app.confirmation_text().is_empty());
    assert!(app.active_rows.is_empty());
    assert!(app.can_propose());
}

#[test]
fn a_file_preview_blocks_list_proposals_and_keeps_its_review_when_filtered() {
    let mut app = app();
    app.page = Page::Installed;
    rows(&mut app, json!([row("htop", json!({}))]));
    let package = row("archive", json!({"installed": null, "candidate": "1"}));
    app.ctl
        .set_opened(json!({"package": package, "action": "Install"}).to_string());
    app.react();
    assert!(!app.can_propose());
    app.run_page_action();
    app.ctl.set_confirmation("Install archive?");
    app.react();
    assert!(app.review_on_page);

    app.filter = "missing".into();
    app.invalidate();
    app.refresh_items();
    assert!(app.items.is_empty() && app.selected.is_none());
    assert!(app.review_on_page);
    assert_eq!(app.confirmation_text(), "Install archive?");
}

#[test]
fn updating_checked_packages_waits_for_the_check_and_stops_at_shutdown() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([
            row("a", json!({"update": "available", "candidate": "2"})),
            row("b", json!({"update": "available", "candidate": "2"}))
        ]),
    );
    // A partial selection bypasses the separate guards in propose("upgrade-all").
    let skipped = app.rows[0].clone();
    app.set_row_checked(&skipped, false);
    assert_eq!(app.updates_to_run(), 1);
    app.ctl.set_busy(true);
    app.ctl.set_writing(true);
    app.checking_updates = true;
    app.react();
    app.upgrade_updates();
    assert!(app.active_rows.is_empty());

    app.ctl.set_writing(false);
    app.ctl.set_busy(false);
    app.react();
    app.upgrade_updates();
    assert_eq!(app.active_rows, HashSet::from([app.rows[1].identity()]));
    app.confirm(false);
    app.quit();
    assert_eq!(app.updates_to_run(), 1);
    app.upgrade_updates();
    assert!(app.active_rows.is_empty());
}

#[test]
fn only_regular_linux_windows_restart_in_the_tray_after_close() {
    if !crate::platform::private_events(
        "app::tests::only_regular_linux_windows_restart_in_the_tray_after_close",
    ) {
        return;
    }
    for smoke in [true, false] {
        let mut app = idle_tray_app();
        let mut tray = Tray::after_close(smoke);
        tray.idle_since = Some(Instant::now() - SETTLE);
        let mut starts = 0;
        for _ in 0..2 {
            let wait = app.tray_step(&mut tray, |_| {
                starts += 1;
                std::io::Error::other("restart failed")
            });
            assert_eq!(wait, Ok(Duration::from_millis(500)));
        }
        assert_eq!(starts, usize::from(!smoke && cfg!(target_os = "linux")));
    }
}

#[test]
fn quitting_before_the_next_tick_saves_the_last_release_wait_without_rechecking() {
    use pkgdeck_core::release_wait::ReleaseWait;
    let dir = std::env::temp_dir().join(format!("pkgdeck-quit-policy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("release-wait.json");
    for (quit, hours) in [(true, 48), (false, 72)] {
        let mut app = app();
        app.store = Store::open(Some(dir.clone()), None).0;
        app.settings.background_mode = false;
        app.dragging = quit;
        let wait = ReleaseWait {
            enabled: true,
            hours,
            skipped: vec!["editor".into()],
        };
        app.set_release_wait(wait.clone());
        if quit {
            app.quit();
        } else {
            assert!(app.close_requested());
        }
        assert_eq!(ReleaseWait::load(&file), wait);
        assert!(!app.release_wait_changed);
        assert_eq!(app.release_wait_error, None);
        assert!(!app.checking_updates && !app.reading && !app.writing);
        assert_eq!(app.window_request, WindowRequest::Quit);
    }
    std::fs::remove_dir_all(dir).expect("remove policy fixture");
}

#[test]
fn refreshing_a_complete_list_keeps_the_previous_count_until_it_finishes() {
    let mut app = app();
    app.page = Page::Updates;
    app.report.phase = "complete".into();
    app.background.available = 4;
    let saved = app.ctl.background_state().to_owned();
    app.refreshing = true;
    app.count_shown_updates();
    assert_eq!(app.ctl.background_state(), saved);
    app.refreshing = false;
    app.count_shown_updates();
    assert_ne!(app.ctl.background_state(), saved);
}

#[test]
fn an_unfinished_updates_load_keeps_the_saved_badge_and_check_time() {
    let mut app = app();
    app.ctl.set_background_state(
        json!({"last_check": 100, "available": 4, "failures": [], "notify": false}).to_string(),
    );
    app.react();
    app.page = Page::Updates;
    for phase in ["", "loading", "stale", "cancelled"] {
        app.ctl.set_busy(true);
        app.ctl.set_report_state(json!({"phase":phase}).to_string());
        app.react();
        app.ctl.set_busy(false);
        app.react();
        assert_eq!(app.background.available, 4, "{phase}");
        assert_eq!(app.background.last_check, Some(100), "{phase}");
    }
    app.ctl.set_busy(true);
    app.react();
    app.ctl
        .set_report_state(json!({"phase":"complete"}).to_string());
    app.ctl.set_busy(false);
    app.react();
    assert_eq!(app.background.available, 0);
}

#[test]
fn failed_and_incomplete_sources_cannot_replace_a_full_update_count() {
    for phase in ["failed", "partial", "cached", "unsupported"] {
        let mut app = app();
        app.ctl.set_background_state(
            json!({"last_check":100,"available":4,"failures":[],"notify":false}).to_string(),
        );
        app.react();
        let saved = app.settings.last_background_state.clone();
        app.page = Page::Updates;
        app.ctl.set_busy(true);
        app.react();
        let mut report = json!({"phase":phase,"checked_at":200});
        if phase != "unsupported" {
            report["failures"] = json!([{"source":"flatpak","kind":"failed","detail":"offline"}]);
        }
        if matches!(phase, "partial" | "cached") {
            report["successful_sources"] = json!(["apt"]);
            app.ctl.set_rows(
                json!([row("a", json!({"candidate":"2","update":"available"}))]).to_string(),
            );
        }
        app.ctl.set_report_state(report.to_string());
        app.ctl.set_busy(false);
        app.react();
        assert_eq!(app.background.available, 4, "{phase}");
        assert_eq!(app.background.last_check, Some(100), "{phase}");
        assert_eq!(app.settings.last_background_state, saved, "{phase}");
    }
}

#[test]
fn a_first_cached_update_check_uses_the_original_read_time() {
    let mut app = app();
    assert_eq!(app.background.last_check, None);
    app.page = Page::Updates;
    app.ctl.set_report_state(
        json!({"phase":"cached","checked_at":200,"successful_sources":["apt"]}).to_string(),
    );
    rows(
        &mut app,
        json!([row("a", json!({"candidate":"2","update":"available"}))]),
    );
    assert_eq!(app.background.available, 1);
    assert_eq!(app.background.last_check, Some(200));
}

#[test]
fn an_update_snapshot_counts_only_when_newer_and_keeps_its_read_time() {
    for (read, available, last) in [
        (None, 4, 100),
        (Some(-1), 4, 100),
        (Some(99), 4, 100),
        (Some(100), 4, 100),
        (Some(101), 1, 101),
    ] {
        let mut app = app();
        app.ctl.set_background_state(
            json!({"last_check":100,"available":4,"failures":[],"notify":false}).to_string(),
        );
        app.react();
        app.page = Page::Updates;
        app.ctl
            .set_report_state(json!({"phase":"cached","checked_at":read}).to_string());
        rows(
            &mut app,
            json!([row("a", json!({"candidate":"2","update":"available"}))]),
        );
        assert_eq!(app.background.available, available, "{read:?}");
        assert_eq!(app.background.last_check, Some(last), "{read:?}");
    }
}

#[test]
fn narrowing_sources_removes_retained_rows_before_the_reload_finishes() {
    let mut app = app();
    app.page = Page::Installed;
    app.rows_page = Some(Page::Installed);
    app.catalog = serde_json::from_value(json!([
        {"source":"apt","name":"APT","available":true,"capabilities":["installed"]},
        {"source":"flatpak","name":"Flatpak","available":true,"capabilities":["installed"]}
    ]))
    .expect("sources");
    app.rows = serde_json::from_value(json!([
        row("keep", json!({})),
        row("hide", json!({"source":"flatpak"}))
    ]))
    .expect("installed packages");
    app.set_page_sources(Page::Installed, ["apt".into()].into());
    let retained = app.retained.as_ref().expect("old rows during load");
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].name, "keep");
}

#[test]
fn package_commands_refuse_a_selected_cleanup_task() {
    let mut app = app();
    app.page = Page::Clean;
    rows(
        &mut app,
        json!([{
            "kind": "cleanup", "name": "build files", "source": "projects",
            "cleanup_key": "/project/target", "cleanup_kind": "build"
        }]),
    );
    app.choose(0, true);
    assert!(app.selected_row().is_some_and(|row| !row.is_package()));
    assert!(app.can_propose());
    for action in ["install", "remove", "upgrade"] {
        app.propose(action);
        assert_eq!(app.review_on, ReviewOn::Dialog, "{action}");
        assert!(app.active_rows.is_empty(), "{action}");
        assert!(app.confirmation.is_none() && !app.busy, "{action}");
    }
}

#[test]
fn update_counts_match_each_checked_subset_with_held_and_delayed_rows() {
    let mut app = app();
    app.page = Page::Updates;
    rows(
        &mut app,
        json!([
            row("alpha", json!({"update":"available","bytes":16})),
            row("beta", json!({"update":"available","bytes":256})),
            row("gamma", json!({"update":"available"})),
            row("held", json!({"update":"kept_back","bytes":4096})),
            row(
                "wait",
                json!({"update":"available","waiting_until":u64::MAX,"bytes":65536})
            )
        ]),
    );
    // Replacing all exclusions must also replace the previous total.
    assert_eq!(app.updates_to_run(), 3);
    app.unchecked = app.rows.iter().map(Row::identity).collect();
    assert_eq!(app.updates_to_run(), 0);
    let mut keys = HashSet::new();
    // Visit every subset in Gray-code order. Only one check mark changes
    // between draws, including when the edited row is unavailable.
    for step in 0..32u32 {
        let mask = step ^ (step >> 1);
        for (i, row) in app.rows.iter().enumerate() {
            if mask & (1 << i) == 0 {
                app.unchecked.remove(&row.identity());
            } else {
                app.unchecked.insert(row.identity());
            }
        }
        let expected = (!mask) & 7;
        let summary = app.update_summary();
        assert_eq!(
            (summary.waiting, summary.kept_back, summary.total),
            (1, 1, 3)
        );
        assert_eq!(summary.selected, expected.count_ones() as usize);
        assert_eq!(
            summary.bytes,
            u64::from(expected & 1) * 16 + u64::from(expected & 2) * 128
        );
        for (i, row) in app.rows.iter().enumerate() {
            assert_eq!(
                app.row_checked(row),
                expected & (1 << i) != 0,
                "{mask} {}",
                row.name
            );
        }
        keys.insert(summary.key);
    }
    assert_eq!(
        keys.len(),
        8,
        "only ready packages affect the selection guard"
    );
}

#[test]
fn a_hidden_selection_comes_back_and_never_blocks_a_new_pick() {
    let mut app = app();
    app.page = Page::Installed;
    rows(
        &mut app,
        json!([
            row("painter", json!({})),
            row("reader", json!({})),
            row("writer", json!({}))
        ]),
    );
    let filter = |app: &mut App, query: &str| {
        app.filter = query.to_owned();
        app.invalidate();
        app.refresh_items();
    };
    app.choose(1, false);
    assert_eq!(app.selected_index(), Some(1));
    filter(&mut app, "ter");
    assert!(app.selected_index().is_none());
    assert!(app.selected_row().is_none());
    assert_eq!(app.items.len(), 2);
    filter(&mut app, "");
    assert_eq!(app.selected_row().expect("restored").name, "reader");
    filter(&mut app, "ter");
    assert!(app.selected_row().is_none());
    app.choose(0, false);
    filter(&mut app, "");
    assert_eq!(app.selected_row().expect("new selection").name, "painter");
}

#[test]
fn typing_in_installed_keeps_scope_choices_and_uses_the_latest_order() {
    let mut app = app();
    app.page = Page::Installed;
    let rows_in_both_scopes = json!([
        row("player", json!({"source":"flatpak", "summary":"music"})),
        row(
            "reader",
            json!({"source":"flatpak", "summary":"book", "scope":{"user":{"uid":1}}})
        ),
        row(
            "editor",
            json!({"source":"flatpak", "summary":"system edit"})
        ),
        row(
            "editor",
            json!({"source":"flatpak", "summary":"user edit", "scope":{"user":{"uid":1}}})
        ),
        row("writer", json!({"source":"apt", "summary":"write"}))
    ]);
    rows(&mut app, rows_in_both_scopes);
    assert_eq!(app.items.len(), 4);
    app.choose(0, true);
    app.choose_scope(1);
    assert!(app.installed_order.get().is_some());
    let chosen = app.selected.clone();
    for (query, expected) in [
        (" EdIT ", vec![3]),
        ("system", vec![2]),
        ("usEr", vec![3]),
        ("absent", vec![]),
        ("", vec![3, 0, 1, 4]),
    ] {
        app.set_filter(query);
        assert!(
            app.installed_order.get().is_some(),
            "typing should reuse the sorted rows"
        );
        app.refresh_items();
        let raw: Vec<_> = app.items.iter().map(|i| i.raw).collect();
        assert_eq!(raw, expected, "query {query}");
        assert_eq!(app.selected, chosen);
        assert_eq!(app.selected_index(), expected.iter().position(|&i| i == 3));
    }
    app.sort = Some((Column::Name, false));
    app.invalidate();
    assert!(app.installed_order.get().is_none());
    app.set_filter("e");
    app.refresh_items();
    assert_eq!(app.selected_index(), Some(3));
    assert_eq!(app.items[3].variants, [2, 3]);
    rows(
        &mut app,
        json!([row("editor", json!({"source":"flatpak"}))]),
    );
    app.set_filter("edit");
    app.refresh_items();
    assert_eq!(app.items.len(), 1);
    assert_eq!(app.items[0].raw, 0);
    assert!(app.items[0].variants.is_empty());
}

#[test]
fn a_requested_check_starts_discovery_on_a_fresh_controller() {
    let mut app = app();
    app.ctl = Controller::synthetic(empty);
    app.ctl.set_window_open(false);
    assert!(!app.ctl.needs_poll());
    app.check_sources();
    assert!(app.ctl.needs_poll());
}

#[test]
fn changing_sources_in_settings_discards_the_previous_check_and_allows_a_retry() {
    let mut app = app();
    app.page = Page::Settings;
    app.settings.background_mode = true;
    app.enabled = ["apt".into(), "npm".into()].into();
    app.ctl = Controller::synthetic(empty);
    let finish = |app: &mut App| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.ctl.needs_poll() {
            assert!(Instant::now() < deadline, "background check must finish");
            app.ctl.poll();
            std::thread::yield_now();
        }
    };
    let before = app.ctl.background_state().to_owned();
    app.check_updates(true);
    assert!(app.ctl.needs_poll());
    // The worker may have replied, but the window has not polled it yet.
    app.set_source_enabled("npm", false);
    finish(&mut app);
    assert_eq!(app.ctl.background_state(), before);
    app.check_updates(false);
    assert!(app.ctl.needs_poll());
    // Reapplying the same selection keeps the replacement check.
    app.set_source_enabled("apt", true);
    finish(&mut app);
    assert_ne!(app.ctl.background_state(), before);
}

#[test]
fn background_checks_use_only_enabled_queryable_sources() {
    use std::sync::Mutex;
    static REQUESTS: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
    let mut app = app();
    let check = |app: &mut App, expected: &[&str]| {
        app.ctl = Controller::synthetic(|sources, _, _, _| {
            REQUESTS
                .lock()
                .expect("record request")
                .push(sources.to_vec());
            Ok(Engine::default())
        });
        // The tray makes no extra requests to preload Installed and Updates.
        app.ctl.set_window_open(false);
        app.check_updates(true);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.ctl.needs_poll() {
            assert!(Instant::now() < deadline, "background check must finish");
            app.ctl.poll();
            std::thread::yield_now();
        }
        let requests = std::mem::take(&mut *REQUESTS.lock().expect("read request"));
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0], expected);
    };
    app.catalog = serde_json::from_value(json!([
        {"source":"apt", "available":true},
        {"source":"npm", "available":true},
        {"source":"dnf", "available":false}
    ]))
    .expect("fixture catalog");
    // An empty preference deliberately enables all managers.
    check(&mut app, &[]);
    app.enabled = ["apt".into(), "dnf".into()].into();
    check(&mut app, &["apt"]);
    app.enabled.remove("apt");
    check(&mut app, &[pkgdeck_core::backends::NO_BACKENDS]);
    // Until discovery finishes, the enabled manager still gets a chance.
    app.catalog.clear();
    check(&mut app, &["dnf"]);
}

#[test]
fn turning_off_one_source_never_queries_unavailable_catalog_sources() {
    let mut app = app();
    app.catalog = serde_json::from_value(json!([
        {"source":"apt", "available":true, "capabilities":["installed","upgrade"]},
        {"source":"pnpm", "available":false, "check_failed":true, "capabilities":["installed","upgrade"]},
        {"source":"dnf", "available":false, "check_failed":false, "capabilities":["installed","upgrade"]},
        {"source":"mas", "available":false, "check_failed":false, "capabilities":["installed","upgrade"]}
    ]))
    .unwrap();
    app.set_source_enabled("pnpm", false);
    assert_eq!(app.sources_csv(Page::Updates), "apt");
    assert_eq!(app.sources_csv(Page::Installed), "apt");
    // Turning off the last available source yields NO_BACKENDS rather than empty (all).
    app.set_source_enabled("apt", false);
    assert_eq!(
        app.sources_csv(Page::Updates),
        pkgdeck_core::backends::NO_BACKENDS
    );
}

#[test]
fn merged_read_failures_preserve_hint_command_and_output() {
    let mut app = app();
    app.report.phase = "partial".into();
    app.report.failures = vec![
        Failure {
            source: "pnpm".into(),
            kind: "failed".into(),
            detail: Some("First error".into()),
            ..Default::default()
        },
        Failure {
            source: "pnpm".into(),
            kind: "failed".into(),
            detail: Some("Second error".into()),
            hint: Some("Run pnpm setup".into()),
            command: Some("pnpm setup".into()),
            output: Some("ERR_PNPM_GLOBAL_BIN_DIR_NOT_IN_PATH".into()),
        },
        Failure {
            source: "pnpm".into(),
            kind: "failed".into(),
            detail: Some("Third error".into()),
            hint: Some("Later hint".into()),
            command: Some("later command".into()),
            output: Some("later output".into()),
        },
    ];
    let failures = app.read_failures();
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].hint.as_deref(), Some("Run pnpm setup"));
    assert_eq!(failures[0].command.as_deref(), Some("pnpm setup"));
    assert_eq!(
        failures[0].output.as_deref(),
        Some("ERR_PNPM_GLOBAL_BIN_DIR_NOT_IN_PATH")
    );
}

#[test]
fn list_loading_includes_updates_refresh_while_writing_indexes() {
    let mut app = app();
    app.page = Page::Updates;
    assert!(!app.is_list_loading());

    app.busy = true;
    app.writing = false;
    assert!(app.is_list_loading());

    app.writing = true;
    app.checking_updates = false;
    assert!(!app.is_list_loading());

    app.checking_updates = true;
    assert!(app.is_list_loading());

    app.page = Page::Installed;
    assert!(!app.is_list_loading());

    app.busy = false;
    app.writing = false;
    app.checking_updates = false;
    app.refreshing = true;
    assert!(app.is_list_loading());
}
