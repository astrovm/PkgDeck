use super::*;
use serde_json::json;

/// A row for this machine's own architecture unless a test says otherwise.
fn row(value: Value) -> Row {
    let mut base = json!({
        "kind": "package", "name": "app", "display_name": "", "source": "apt",
        "architecture": std::env::consts::ARCH, "scope": "system", "scope_label": "System",
        "installed": null, "candidate": null, "update": "unknown", "summary": "",
    });
    for (key, field) in value.as_object().unwrap() {
        base[key] = field.clone();
    }
    serde_json::from_value(base).unwrap()
}

#[test]
fn only_an_update_still_too_new_waits() {
    let waits = |value| row(value).waiting_until();
    let far = u64::MAX / 2;
    assert_eq!(waits(json!({"update": "available"})), None);
    assert_eq!(
        waits(json!({"update": "available", "waiting_until": far})),
        Some(far)
    );
    // The wait ended since the list was read.
    assert_eq!(
        waits(json!({"update": "available", "waiting_until": 1})),
        None
    );
    assert_eq!(
        waits(json!({"update": "current", "waiting_until": far})),
        None
    );
    for deadline in [
        None,
        Some(0),
        Some(99),
        Some(100),
        Some(101),
        Some(u64::MAX),
    ] {
        let update = row(json!({"update": "available", "waiting_until": deadline}));
        let expected = match deadline {
            Some(101) => Some(101),
            Some(u64::MAX) => Some(u64::MAX),
            _ => None,
        };
        assert_eq!(update.waiting_until_at(100), expected, "{deadline:?}");
    }
    let text = waiting_text(1_000_000_000);
    assert!(text.starts_with("Waiting until Sep "), "{text}");
    assert!(waiting_text(u64::MAX).starts_with("Waiting until later"));
}

#[test]
fn the_updates_count_keeps_apart_what_is_waiting() {
    assert_eq!(updates_heading(1, 0, 0), "1 update");
    assert_eq!(updates_heading(3, 0, 0), "3 updates");
    assert_eq!(updates_heading(3, 1, 0), "2 updates, 1 waiting");
    assert_eq!(updates_heading(2, 1, 0), "1 update, 1 waiting");
    assert_eq!(updates_heading(2, 2, 0), "2 waiting");
    assert_eq!(updates_heading(3, 0, 3), "3 kept back");
    assert_eq!(updates_heading(4, 1, 2), "1 update, 1 waiting, 2 kept back");
}

#[test]
fn pages_name_their_icons_capabilities_and_filters() {
    for page in Page::ALL {
        assert!(!page.name().is_empty());
        assert!(crate::ui::icons::drawn(page.icon()), "{page:?}");
        assert_eq!(page.lists(), page != Page::Settings);
        assert_eq!(page.filters_sources(), page.capability().is_some());
    }
    assert_eq!(Page::Updates.capability(), Some("upgrade"));
    assert_eq!(Page::Clean.capability(), Some("clean"));
    assert_eq!(Page::Installed.capability(), Some("installed"));
    assert_eq!(Page::Search.capability(), Some("search"));
    assert_eq!(Page::Settings.capability(), None);
}

#[test]
fn rows_know_their_title_identity_and_state() {
    let firefox = row(
        json!({"name": "org.mozilla.firefox", "display_name": "Firefox", "source": "flatpak", "architecture": "x86_64", "installed": "", "remote": "", "reference": "app/org.mozilla.firefox/x86_64/stable"}),
    );
    assert_eq!(firefox.title(), "Firefox");
    assert!(firefox.is_installed());
    assert!(!firefox.has_update());
    assert!(firefox.is_flatpak_system());
    // An empty remote counts as none, as notices and progress send it.
    let target = json!({"source": "flatpak", "name": "org.mozilla.firefox", "architecture": "x86_64", "remote": "", "scope": "system", "reference": "app/org.mozilla.firefox/x86_64/stable"});
    assert_eq!(identity_of_row_value(&target), firefox.identity());
    let empty_remote_and_reference = row(json!({"name": "fixture"})).identity_value();
    let empty = identity_of(&empty_remote_and_reference);
    for field in [Value::Null, json!(""), json!(5), json!({"invalid": true})] {
        let notice = json!({
            "source": "apt", "name": "fixture", "architecture": std::env::consts::ARCH,
            "scope": "system", "remote": field, "reference": field,
        });
        assert_eq!(identity_of_row_value(&notice), empty);
    }
    // The quick text is the same as the JSON one, with an empty
    // reference too.
    for value in [
        json!({"remote": "flathub", "reference": "", "scope": {"user": 1000}}),
        json!({"remote": null, "reference": "app/x", "scope": "system"}),
    ] {
        let row = row(value);
        assert_eq!(row.identity(), identity_of(&row.identity_value()));
    }
    let blank = row(json!({"display_name": "  "}));
    assert_eq!(blank.title(), "app");
    assert!(row(json!({})).fabricated());
    assert!(!row(json!({"candidate": "1"})).fabricated());
    assert!(!row(json!({"kind": "cleanup"})).fabricated());
    assert_eq!(parse::<Vec<Row>>("not json"), vec![]);
    assert_eq!(parse::<Vec<Row>>(""), vec![]);
    let details: Details = parse(
        r#"{"package": {"name": "a", "installed": null}, "publisher": null, "description": "d"}"#,
    );
    assert_eq!(details.description, "d");
    assert_eq!(details.package.unwrap().installed, None);
    assert_eq!(parse::<Vec<Row>>(r#"[{"kind": 1}]"#), vec![]);
}

#[test]
fn panels_say_what_cleanups_failures_and_sources_are() {
    let report = ReportState {
        last_success: HashMap::from([("apt".into(), 0)]),
        ..ReportState::default()
    };
    let cleanup: Details =
        serde_json::from_value(json!({"cleanup": {"summary": "Frees 20 MB", "preview": "a\nb"}}))
            .unwrap();
    assert_eq!(cleanup.panel_text(&report), "Frees 20 MB\n\na\nb");
    let failure: Details = serde_json::from_value(
        json!({"failure": {"backend": "snap", "error": "snapd is off"}, "hint": "Start it"}),
    )
    .unwrap();
    assert_eq!(failure.panel_text(&report), "snapd is off\nStart it");
    let source: Details =
        serde_json::from_value(json!({"source": "apt", "availability": "Available"})).unwrap();
    assert!(source
        .panel_text(&report)
        .starts_with("Available\nLast successful check: "));
    let never: Details =
        serde_json::from_value(json!({"source": "dnf", "availability": "Available"})).unwrap();
    assert_eq!(
        never.panel_text(&report),
        "Available\nLast successful check: No successful check yet"
    );
    assert_eq!(Details::default().panel_text(&report), "");
}

#[test]
fn notices_choose_toast_or_banner_and_undo() {
    assert!(Notice::default().is_empty());
    for data in [json!({"kind": "info"}), json!({"title": "Finished"})] {
        let notice: Notice = serde_json::from_value(data).expect("read a partial notice");
        assert!(!notice.is_empty());
    }
    let success: Notice = serde_json::from_value(json!({"kind": "success", "title": "Installed", "undo": true, "undo_action": "remove", "target": {}})).unwrap();
    assert!(success.is_toast() && success.can_undo() && !success.is_empty());
    let info: Notice = serde_json::from_value(
        json!({"kind": "info", "title": "x", "undo": true, "undo_action": "upgrade", "target": {}}),
    )
    .unwrap();
    assert!(info.is_toast() && !info.can_undo());
    let error: Notice = serde_json::from_value(
        json!({"kind": "error", "title": "Failed", "undo": true, "undo_action": "install"}),
    )
    .unwrap();
    // A failure is a toast too, unless it needs the person now.
    assert!(error.is_toast() && !error.can_undo());
    let urgent: Notice =
        serde_json::from_value(json!({"kind": "error", "title": "Denied", "urgent": true}))
            .unwrap();
    assert!(!urgent.is_toast());
}

#[test]
fn failed_rows_match_their_package_or_cleanup_task() {
    let package: FailedRow = serde_json::from_value(json!({
        "target": {"source": "apt", "name": "htop", "architecture": "x86_64", "remote": null,
            "scope": "system", "reference": null},
        "reason": "Disk full",
    }))
    .unwrap();
    let row: Row = serde_json::from_value(json!({"kind": "package", "name": "htop",
        "source": "apt", "architecture": "x86_64", "scope": "system"}))
    .unwrap();
    assert_eq!(package.key(), row.identity());
    let task: FailedRow = serde_json::from_value(
        json!({"target": {"source": "projects", "cleanup_key": "worktrees:/a"}, "reason": "busy"}),
    )
    .unwrap();
    let cleanup: Row = serde_json::from_value(json!({"kind": "cleanup", "name": "a worktrees",
        "source": "projects", "cleanup_key": "worktrees:/a"}))
    .unwrap();
    assert_eq!(task.key(), cleanup.identity());
    assert_ne!(task.key(), row.identity());
}

#[test]
fn progress_measures_bytes_then_steps_then_fractions() {
    let bytes = Progress {
        transferred: 50,
        transfer_total: Some(200),
        total: 3,
        done: 1,
        ..Progress::default()
    };
    assert_eq!(bytes.bar(), Some(0.25));
    assert_eq!(bytes.count(), "25%");
    let steps = Progress {
        total: 4,
        done: 1,
        transfer_total: Some(0),
        ..Progress::default()
    };
    assert_eq!(steps.bar(), Some(0.25));
    assert_eq!(steps.count(), "1 of 4");
    let running = Progress {
        current: Some(json!({"source": "apt", "name": "a"})),
        ..steps.clone()
    };
    assert_eq!(running.count(), "2 of 4");
    let by_source = Progress {
        current_source: Some("apt".into()),
        done: 4,
        ..steps.clone()
    };
    assert_eq!(by_source.count(), "4 of 4");
    let at_once = Progress {
        running: vec![RunningStep::default(), RunningStep::default()],
        ..running.clone()
    };
    assert_eq!(at_once.count(), "3 of 4");
    let fraction = Progress {
        total: 1,
        fraction: Some(1.5),
        ..Progress::default()
    };
    assert_eq!(fraction.bar(), Some(1.0));
    assert_eq!(fraction.count(), "");
    assert_eq!(Progress::default().bar(), None);
}

#[test]
fn progress_tells_each_row_how_far_it_is() {
    let id = |name: &str| json!({"source": "apt", "name": name, "architecture": "x86_64", "scope": "system"});
    let identity = |name: &str| identity_of_row_value(&id(name));
    let single = Progress {
        targets: vec![id("a")],
        total: 1,
        fraction: Some(0.5),
        ..Progress::default()
    };
    assert_eq!(
        single.for_row(&identity("a"), "apt"),
        Some(RowState::Running)
    );
    assert_eq!(single.for_row(&identity("b"), "apt"), None);
    let batch = Progress {
        targets: vec![id("a"), id("b"), id("c")],
        finished: vec![id("a")],
        current: Some(id("b")),
        total: 3,
        transferred: 1,
        transfer_total: Some(4),
        ..Progress::default()
    };
    assert_eq!(batch.for_row(&identity("a"), "apt"), Some(RowState::Done));
    assert_eq!(
        batch.for_row(&identity("b"), "apt"),
        Some(RowState::Running)
    );
    assert_eq!(batch.for_row(&identity("c"), "apt"), Some(RowState::Queued));
    let moved_past = Progress {
        finished: vec![],
        passed: vec![id("a")],
        ..batch.clone()
    };
    assert_eq!(
        moved_past.for_row(&identity("a"), "apt"),
        Some(RowState::Passed)
    );
    let by_source = Progress {
        targets: vec![id("a"), id("b")],
        current_source: Some("apt".into()),
        total: 2,
        ..Progress::default()
    };
    assert_eq!(
        by_source.for_row(&identity("a"), "apt"),
        Some(RowState::Running)
    );
    assert_eq!(
        by_source.for_row(&identity("a"), "flatpak"),
        Some(RowState::Queued)
    );
    // Steps of different sources run at once.
    let at_once = Progress {
        targets: vec![id("a"), id("b"), id("c")],
        current: Some(id("b")),
        running: vec![
            RunningStep {
                current: Some(id("a")),
                source: "apt".into(),
            },
            RunningStep {
                current: None,
                source: "snap".into(),
            },
        ],
        total: 3,
        ..Progress::default()
    };
    for (name, source, state) in [
        ("a", "apt", RowState::Running),
        ("b", "apt", RowState::Running),
        ("c", "apt", RowState::Queued),
        ("c", "snap", RowState::Running),
    ] {
        assert_eq!(
            at_once.for_row(&identity(name), source),
            Some(state),
            "{name}"
        );
    }
}

#[test]
fn activity_entries_say_what_happened() {
    let entry = |value: Value| -> Activity { serde_json::from_value(value).unwrap() };
    let install =
        json!({"install": {"backend": "flatpak", "name": "org.kde.krita", "scope": "system"}});
    let queued = entry(json!({"id": 1, "state": "queued", "operations": [install]}));
    assert_eq!(queued.title(), "Install org.kde.krita (Flatpak, System)");
    assert_eq!(queued.result(), "Queued");
    assert_eq!(queued.tone(), Tone::Muted);
    assert!(queued.others().is_empty());
    for (state, result, tone) in [
        ("running", "In progress", Tone::Accent),
        ("authorizing", "In progress", Tone::Accent),
        ("finished", "Completed", Tone::Success),
        ("failed", "Failed", Tone::Warning),
        ("cancelled", "Cancelled", Tone::Muted),
        ("interrupted", "Interrupted", Tone::Muted),
        ("strange", "strange", Tone::Success),
    ] {
        let e = entry(json!({"state": state}));
        assert_eq!((e.result().as_str(), e.tone()), (result, tone), "{state}");
    }
    assert!(entry(json!({"state": "running"})).running());
    let one = |outcome: Value| entry(json!({"state": "finished", "outcomes": [outcome]})).result();
    assert_eq!(one(json!("failed")), "Failed");
    assert_eq!(one(json!("cancelled")), "Cancelled");
    assert_eq!(one(json!("succeeded")), "Completed");
    let all = entry(
        json!({"state": "finished", "outcomes": ["ok", "ok"], "labels": ["Update a", "Update b"]}),
    );
    assert_eq!(all.result(), "All 2 completed");
    assert_eq!(all.title(), "Update a");
    assert_eq!(all.others(), ["Update b"]);
    let mixed =
        entry(json!({"state": "finished", "outcomes": ["ok", {"error": "x"}, "cancelled"]}));
    assert_eq!(mixed.result(), "1 completed, 1 failed, 1 cancelled");
    assert_eq!(mixed.tone(), Tone::Warning);
    // Waiting for a build or left alone isn't failing.
    assert_eq!(one(json!("waiting")), "Waiting for a build");
    assert_eq!(one(json!("skipped")), "Skipped");
    let waits = entry(json!({
        "state": "finished",
        "outcomes": ["finished", "waiting", "skipped"],
        "reasons": [null, "Waits for a build.", "It changed."],
        "labels": ["Clean Bun cache", "Clean Cargo downloads", "Clean images"],
    }));
    assert_eq!(waits.result(), "1 completed, 1 waiting, 1 skipped");
    assert_eq!(waits.tone(), Tone::Muted);
    assert_eq!(
        waits.detail_lines(),
        [
            "Clean Cargo downloads: Waits for a build.",
            "Clean images: It changed."
        ]
    );
    let skipped =
        entry(json!({"state": "finished", "outcomes": ["skipped"], "reasons": ["It changed."]}));
    assert_eq!(skipped.tone(), Tone::Muted);
    // The first change's reason stands alone, and steps go by their
    // operations when there are no labels.
    let failed = entry(json!({
        "state": "failed",
        "outcomes": ["failed"],
        "reasons": ["Disk full."],
        "operations": [install],
    }));
    assert_eq!(failed.detail_lines(), ["Disk full."]);
    let unlabeled = entry(json!({
        "outcomes": ["finished", "failed", "finished"],
        "reasons": [null, "Busy."],
        "operations": [install, {"clean": {"backend": "apt", "key": "cache"}}, install],
    }));
    assert_eq!(
        unlabeled.detail_lines(),
        [
            "Clean cache (APT): Busy.",
            "Install org.kde.krita (Flatpak, System)"
        ]
    );
    assert!(entry(json!({})).detail_lines().is_empty());
    // A run that's over says when it finished. One still waiting for a
    // build isn't over: it says since when it waits.
    let now = 1_800_000_000;
    let timed = |outcomes: Value| {
        entry(json!({"started_at": now - 185, "finished_at": now - 120, "outcomes": outcomes}))
    };
    assert_eq!(
        timed(json!(["finished"])).timing(now),
        Some(format!(
            "Finished {}, took 1 min 5 s",
            time_or_date(now - 120, now)
        ))
    );
    assert_eq!(
        timed(json!(["finished", "waiting"])).timing(now),
        Some(format!("Waiting since {}", time_or_date(now - 185, now)))
    );
    assert_eq!(entry(json!({})).timing(now), None);
    assert_eq!(entry(json!({"log": "line"})).log_text(), "line");
    assert_eq!(entry(json!({"output": ["a", 2]})).log_text(), "a\n2");
    assert_eq!(entry(json!({})).log_text(), "");
    for (log, has) in [
        (json!({"log": "line"}), true),
        (json!({"log": "", "output": ["a"]}), true),
        (json!({"log": [], "output": ""}), false),
        (json!({"log": 3}), false),
    ] {
        assert_eq!(entry(log.clone()).has_log(), has, "{log}");
    }
    assert_eq!(entry(json!({})).title(), "Change");
    let two_ops =
        entry(json!({"operations": [install, {"clean": {"backend": "apt", "key": "cache"}}]}));
    assert_eq!(two_ops.others(), ["Clean cache (APT)"]);
    let mut one_label = two_ops;
    one_label.labels.push("Install Krita".into());
    assert_eq!(one_label.title(), "Install Krita");
    assert_eq!(one_label.others(), ["Clean cache (APT)"]);
}

#[test]
fn operations_read_in_plain_words() {
    let text = |value: Value| operation_text(&value);
    assert_eq!(
        text(json!({"install": {"backend": "apt", "name": "fixture", "scope": "legacy"}})),
        "Install fixture (APT)"
    );
    assert_eq!(
        text(json!({"upgrade_all": {"backend": "apt"}})),
        "Update all (APT)"
    );
    assert_eq!(
        text(json!({"refresh": {"backend": "snap"}})),
        "Refresh (Snap)"
    );
    assert_eq!(
        text(json!({"remove": {"backend": "npm", "name": "ts", "scope": {"user": {"uid": 1}}}})),
        "Remove ts (npm, User)"
    );
    assert_eq!(
        text(
            json!({"upgrade": {"backend": "homebrew", "name": "node", "scope": {"environment": {"path": "/opt/homebrew"}}}})
        ),
        "Update node (Homebrew, /opt/homebrew)"
    );
    assert_eq!(text(json!({"other": {}})), "Change");
    assert_eq!(
        text(json!({"upgrade": {"name": "x", "scope": {"odd": 1}}})),
        "Update x"
    );
    assert_eq!(text(json!([])), "Change");
}

#[test]
fn confirmations_name_their_apply_button() {
    let data = |action: &str| Confirmation {
        action: action.into(),
        ..Confirmation::default()
    };
    assert_eq!(data("Remove GIMP").verb(), "Remove");
    assert!(data("Remove GIMP").removes());
    assert_eq!(data("Install…").verb(), "Install");
    assert_eq!(data("").verb(), "Apply");
    assert!(!data("Update all").removes());
}

#[test]
fn automatic_update_results_read_as_a_sentence() {
    let result = |updated, failed| {
        AutoUpdateResult {
            updated,
            failed,
            total: updated + failed,
        }
        .message()
    };
    assert_eq!(result(0, 0), "No updates installed");
    assert_eq!(result(1, 0), "Installed 1 update");
    assert_eq!(result(3, 2), "Installed 3 updates, 2 need your attention");
}

#[test]
fn source_lines_say_where_a_row_comes_from() {
    let line = |value: Value, merged| source_line(&row(value), merged);
    assert_eq!(
        line(
            json!({"name": "org.gimp.GIMP", "source": "flatpak", "scope": "system"}),
            false
        ),
        "Flatpak, System"
    );
    assert_eq!(
        line(
            json!({"name": "anchor", "display_name": "Anchor (AVM)", "source": "anchor", "scope_label": "User 4242"}),
            false
        ),
        "User 4242"
    );
    assert_eq!(
        line(
            json!({"name": "firefox-esr", "display_name": "Firefox ESR"}),
            false
        ),
        "APT, System"
    );
    assert_eq!(
        line(
            json!({"name": "node", "display_name": "Node.js", "source": "homebrew", "scope_label": "/opt/homebrew"}),
            false
        ),
        "node, Homebrew, /opt/homebrew"
    );
    assert_eq!(
        line(
            json!({"name": "org.gimp.GIMP", "display_name": "GIMP", "source": "flatpak", "remote": "flathub", "scope": {"user": {"uid": 1}}, "reference": "app/org.gimp.GIMP/x86_64/beta"}),
            false
        ),
        "Flatpak, flathub, User, beta"
    );
    assert_eq!(
        line(
            json!({"source": "flatpak", "reference": "app/x/x86_64/stable"}),
            true
        ),
        "Flatpak, User and system"
    );
    assert_eq!(
        line(
            json!({"source": "appimage", "adopt_with": "appimage", "scope_label": ""}),
            false
        ),
        "AppImage, not managed"
    );
    assert_eq!(
        line(json!({"source": "appimage", "scope_label": ""}), false),
        "AppImage"
    );
    assert_eq!(
        line(json!({"source": "apt", "adopt_with": "appimage"}), false),
        "APT, System"
    );
    assert_eq!(
        line(json!({"kind": "cleanup", "scope_label": "System"}), false),
        "APT"
    );
    assert_eq!(
        line(
            json!({"source": "docker", "scope": {"user": {"uid": 1}}}),
            false
        ),
        "Docker images, User"
    );
    for (source, name) in [
        ("docker", "Docker, System"),
        ("podman", "Podman, System"),
        ("apt", "APT"),
    ] {
        assert_eq!(
            line(json!({"kind": "cleanup", "source": source}), false),
            name
        );
    }
}

#[test]
fn an_update_with_no_version_reads_unknown() {
    let new = |value: Value| new_version(&row(value));
    assert_eq!(
        new(json!({"installed": "1", "candidate": "2", "update": "available"})),
        "2"
    );
    for candidate in [json!(""), json!(null)] {
        let update = json!({"installed": "", "candidate": candidate, "update": "available"});
        assert_eq!(new(update), "Unknown");
    }
}

#[test]
fn an_update_says_what_it_replaces_or_that_it_is_a_new_build() {
    let replaces = |value: Value| replaces_text(&row(value));
    assert_eq!(
        replaces(json!({"installed": "1", "candidate": "2", "update": "available"})),
        Some("from 1".into())
    );
    // Flathub rebuilt 2.1.0: same label, new commit.
    assert_eq!(
        replaces(json!({"installed": "2.1.0", "candidate": "2.1.0", "update": "available"})),
        Some("new build".into())
    );
    for installed in [json!(""), json!(null)] {
        let update = json!({"installed": installed, "candidate": "2", "update": "available"});
        assert_eq!(replaces(update), None);
    }
    // APT reports an up-to-date package's version twice: no update, no line.
    assert_eq!(
        replaces(json!({"installed": "1.0", "candidate": "1.0", "update": "current"})),
        None
    );
    // An unknown new version is not a rebuild.
    assert_eq!(
        replaces(json!({"installed": "1", "candidate": "", "update": "available"})),
        Some("from 1".into())
    );
}

#[test]
fn a_page_names_the_update_or_the_new_build() {
    let update = |installed: &str, candidate: &str, state: &str| {
        row(json!({"installed": installed, "candidate": candidate, "update": state}))
    };
    let normal = update("1", "2", "available");
    assert_eq!(update_version(&normal), Some("2"));
    assert_eq!(update_text(&normal), "Update 2 available");
    let rebuilt = update("2.1.0", "2.1.0", "available");
    assert_eq!(update_version(&rebuilt), Some("2.1.0"));
    assert_eq!(update_text(&rebuilt), "New build of 2.1.0 available");
    // No version from the source: an update with no version to name.
    let unnamed = update("1", "", "available");
    assert_eq!(update_version(&unnamed), None);
    assert_eq!(update_text(&unnamed), "Update available");
    // A newer version that isn't offered as an update is no update.
    assert_eq!(update_version(&update("1", "2", "current")), None);
}

#[test]
fn versions_read_by_kind_and_state() {
    let version = |value: Value| version_text(&row(value));
    // A newer version the source doesn't offer as an update isn't one.
    assert_eq!(
        version(json!({"installed": "1", "candidate": "2", "update": "current"})),
        "1"
    );
    assert_eq!(
        version(json!({"kind": "cleanup", "cleanup_kind": "orphan_dependencies"})),
        "Dependencies"
    );
    assert_eq!(
        version(json!({"kind": "cleanup", "cleanup_kind": "duplicate_copy"})),
        "Extra copy"
    );
    assert_eq!(
        version(json!({"kind": "cleanup", "cleanup_kind": "package_cache"})),
        "Cache"
    );
    for (kind, text) in [
        ("unused", "Unused"),
        ("build_files", "Build files"),
        ("worktree", "Worktree"),
        ("data", "Data"),
    ] {
        assert_eq!(
            version(json!({"kind": "cleanup", "cleanup_kind": kind})),
            text
        );
    }
    // What a task frees, when it can tell.
    assert_eq!(
        version(json!({"kind": "cleanup", "cleanup_kind": "data", "bytes": 4_200_000})),
        "4.2 MB"
    );
    assert_eq!(
        version(json!({"kind": "cleanup", "cleanup_kind": "worktree", "bytes": 0})),
        "Worktree"
    );
    assert_eq!(version(json!({"kind": "failure"})), "Failed");
    assert_eq!(
        version(json!({"update": "available", "installed": "1", "candidate": "2"})),
        "2 from 1"
    );
    assert_eq!(
        version(json!({"update": "available", "installed": "2", "candidate": "2"})),
        "2 (new build)"
    );
    assert_eq!(
        version(json!({"update": "available", "installed": "", "candidate": ""})),
        "Unknown"
    );
    // The installed version is unknown: the new one is all there is to show.
    assert_eq!(
        version(json!({"update": "available", "installed": "", "candidate": "2"})),
        "2"
    );
    assert_eq!(
        version(json!({"update": "available", "installed": "1"})),
        "1"
    );
    assert_eq!(version(json!({"update": "available"})), "Unknown");
    assert_eq!(version(json!({"installed": ""})), "Unknown");
    assert_eq!(version(json!({"installed": "3"})), "3");
    assert_eq!(version(json!({"candidate": "4"})), "4");
    assert_eq!(version(json!({})), "Unknown");
}

fn catalog() -> Vec<Source> {
    serde_json::from_value(json!([
        {"source": "apt", "available": true, "capabilities": ["search", "installed", "upgrade", "clean", "remove"]},
        {"source": "flatpak", "available": true, "capabilities": ["search", "installed"]},
        {"source": "homebrew-cask", "available": true},
        {"source": "fwupd", "available": true, "capabilities": ["upgrade"]},
        {"source": "macos-apps", "available": true, "capabilities": ["remove"]},
        {"source": "snap", "available": false, "summary": "snapd isn't running"},
    ]))
    .unwrap()
}

#[test]
fn the_catalog_answers_for_missing_sources_too() {
    let entry = catalog_entry(&[], "apt");
    assert_eq!(entry.source, "apt");
    assert_eq!(entry.name, "APT");
    assert_eq!(entry.availability_kind, "checking");
    assert_eq!(entry.summary, "Checking availability…");
    let entry = catalog_entry(&catalog(), "pacman");
    assert_eq!(entry.availability_kind, "platform");
    assert!(!entry.available);
    assert!(catalog_entry(&catalog(), "apt").available);
}

#[test]
fn row_actions_follow_source_page_and_state() {
    let cat = catalog();
    let action = |value: Value, page| row_action(&row(value), page, &cat);
    assert_eq!(
        action(json!({"kind": "cleanup"}), Page::Clean),
        Some(Action::Clean)
    );
    assert_eq!(
        action(json!({"installed": "1"}), Page::Updates),
        Some(Action::Upgrade)
    );
    assert_eq!(
        action(json!({"installed": "1"}), Page::Installed),
        Some(Action::Remove)
    );
    assert_eq!(action(json!({}), Page::Search), Some(Action::Install));
    // Firmware never installs: it updates, or has nothing to do.
    assert_eq!(
        action(
            json!({"source": "fwupd", "installed": "1", "update": "available"}),
            Page::Installed
        ),
        Some(Action::Upgrade)
    );
    assert_eq!(
        action(
            json!({"source": "fwupd", "installed": "1"}),
            Page::Installed
        ),
        None
    );
    let conda: Vec<Source> = serde_json::from_value(
        json!([{"source": "conda", "available": true, "capabilities": ["remove"]}]),
    )
    .unwrap();
    assert_eq!(
        row_action(
            &row(json!({"source": "conda", "installed": "1"})),
            Page::Installed,
            &conda
        ),
        Some(Action::Remove)
    );
    let mac_adopt = action(
        json!({"source": "macos-apps", "installed": "1", "adopt_with": "firefox"}),
        Page::Installed,
    );
    let mac_remove = action(
        json!({"source": "macos-apps", "installed": "1"}),
        Page::Installed,
    );
    #[cfg(target_os = "macos")]
    assert_eq!(mac_adopt, Some(Action::Adopt));
    #[cfg(not(target_os = "macos"))]
    assert_eq!(mac_adopt, Some(Action::Remove));
    assert_eq!(mac_remove, Some(Action::Remove));
    assert_eq!(
        row_action(&row(json!({"source": "macos-apps"})), Page::Installed, &[]),
        None
    );
    // Failures and notes have nothing to do.
    assert_eq!(
        row_action(&row(json!({"kind": "failure"})), Page::Installed, &[]),
        None
    );
    for action in [
        Action::Install,
        Action::Remove,
        Action::Upgrade,
        Action::Clean,
        Action::Adopt,
    ] {
        assert!(
            !action.key().is_empty() && !action.label().is_empty() && !action.icon().is_empty()
        );
        assert!(crate::ui::icons::drawn(action.icon()), "{action:?}");
        let _ = action.tone();
    }
    assert!(can_adopt(
        &row(json!({"source": "appimage", "adopt_with": "appimage"})),
        &cat
    ));
    assert!(!can_adopt(
        &row(json!({"source": "appimage", "adopt_with": "other"})),
        &cat
    ));
    assert!(can_adopt(
        &row(json!({"source": "homebrew", "adopt_with": "x"})),
        &cat
    ));
    assert!(!can_adopt(
        &row(json!({"kind": "cleanup", "adopt_with": "x"})),
        &cat
    ));
    assert!(!can_adopt(&row(json!({})), &cat));
}

#[test]
fn search_ranks_exact_then_prefix_then_substring_then_summary() {
    let rank = |value: Value| relevance(&row(value), " Fire ");
    assert_eq!(rank(json!({"name": "fire", "candidate": "1"})), 0);
    assert_eq!(
        rank(json!({"name": "org.x.fire", "source": "flatpak", "candidate": "1"})),
        0
    );
    assert_eq!(
        rank(json!({"name": "org.x.fire", "source": "apt", "candidate": "1"})),
        2
    );
    assert_eq!(
        rank(json!({"name": "org.x.water", "source": "flatpak", "candidate": "1"})),
        5
    );
    assert_eq!(rank(json!({"name": "firefox", "candidate": "1"})), 1);
    assert_eq!(rank(json!({"name": "campfire", "candidate": "1"})), 2);
    assert_eq!(
        rank(json!({"name": "x", "summary": "Fire starter", "candidate": "1"})),
        3
    );
    assert_eq!(
        rank(json!({"name": "x", "summary": "Light a fire", "candidate": "1"})),
        4
    );
    assert_eq!(rank(json!({"name": "x", "candidate": "1"})), 5);
    assert_eq!(rank(json!({"name": "x"})), 11);
}

fn names(rows: &[Row], items: &[Item]) -> Vec<String> {
    items
        .iter()
        .map(|item| rows[item.raw].name.clone())
        .collect()
}

#[test]
fn visible_rows_filter_by_page_source_and_text() {
    let rows = vec![
        row(json!({"name": "zsh", "installed": "5", "summary": "Shell"})),
        row(
            json!({"name": "bash", "installed": "5", "source": "homebrew", "same_app_from": ["apt"]}),
        ),
        row(json!({"kind": "failure", "name": "snap", "source": "snap"})),
        row(json!({"kind": "cleanup", "name": "cache", "cleanup_kind": "package_cache"})),
        row(json!({"name": "ghost"})),
        row(json!({"name": "apt", "source": "apt", "installed": "1"})),
    ];
    let options = |page| ViewOptions {
        page: Some(page),
        ..ViewOptions::default()
    };
    assert_eq!(
        names(&rows, &visible(&rows, &options(Page::Clean))),
        ["cache"]
    );
    let search = ViewOptions {
        query: "s",
        ..options(Page::Search)
    };
    assert!(!names(&rows, &visible(&rows, &search)).contains(&"ghost".to_owned()));
    let apt = HashSet::from(["apt".to_owned()]);
    let only_apt = ViewOptions {
        sources: Some(&apt),
        ..options(Page::Installed)
    };
    assert_eq!(
        names(&rows, &visible(&rows, &only_apt)),
        ["apt", "cache", "ghost", "zsh"]
    );
    let filtered = ViewOptions {
        filter: "SHELL",
        ..options(Page::Installed)
    };
    assert_eq!(names(&rows, &visible(&rows, &filtered)), ["zsh"]);
    let duplicates = ViewOptions {
        duplicates_only: true,
        ..options(Page::Installed)
    };
    assert_eq!(names(&rows, &visible(&rows, &duplicates)), ["bash"]);
}

#[test]
fn visible_rows_sort_by_column_relevance_or_name() {
    let rows = vec![
        row(json!({"name": "b", "installed": "2", "summary": "zz", "candidate": "1"})),
        row(json!({"name": "a", "installed": "", "candidate": "3", "summary": "yy"})),
        row(json!({"name": "c", "installed": "1", "summary": "a match", "candidate": "1"})),
    ];
    let sorted = |column, ascending| {
        let options = ViewOptions {
            page: Some(Page::Updates),
            sort: Some((column, ascending)),
            ..ViewOptions::default()
        };
        names(&rows, &visible(&rows, &options))
    };
    assert_eq!(sorted(Column::Name, true), ["a", "b", "c"]);
    assert_eq!(sorted(Column::Name, false), ["c", "b", "a"]);
    assert_eq!(sorted(Column::Version, true), ["c", "b", "a"]);
    assert_eq!(sorted(Column::Summary, true), ["c", "a", "b"]);
    let options = ViewOptions {
        page: Some(Page::Search),
        query: "match",
        ..ViewOptions::default()
    };
    assert_eq!(names(&rows, &visible(&rows, &options))[0], "c");
    // Without a search, or off Search, rows keep the order they came in.
    for (page, query) in [(Page::Search, " "), (Page::Updates, "match")] {
        let options = ViewOptions {
            page: Some(page),
            query,
            ..ViewOptions::default()
        };
        assert_eq!(
            names(&rows, &visible(&rows, &options)),
            ["b", "a", "c"],
            "{page:?}"
        );
    }
    for column in [Column::Name, Column::Version, Column::Summary] {
        assert_eq!(Column::from_key(column.key()), Some(column));
    }
    assert_eq!(Column::from_key("status"), Some(Column::Summary));
    assert_eq!(Column::from_key("capabilities"), None);
    // Ties fall back to the name, then the source, both turned around too.
    let rows = vec![
        row(json!({"name": "x", "source": "snap", "installed": "1"})),
        row(json!({"name": "x", "source": "apt", "installed": "1"})),
        row(json!({"name": "w", "source": "apt", "installed": "1"})),
    ];
    let order = |column, ascending| {
        let options = ViewOptions {
            page: Some(Page::Updates),
            sort: Some((column, ascending)),
            ..ViewOptions::default()
        };
        visible(&rows, &options)
            .iter()
            .map(|item| format!("{}/{}", rows[item.raw].name, rows[item.raw].source))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(Column::Version, true), ["w/apt", "x/apt", "x/snap"]);
    assert_eq!(order(Column::Version, false), ["x/snap", "x/apt", "w/apt"]);
}

#[test]
fn group_headings_appear_for_installed_or_unsorted_nonempty_search_only() {
    let rows = [
        row(json!({"name": "first", "candidate": "1", "same_app_group": "fixture"})),
        row(json!({"name": "middle", "candidate": "1"})),
        row(json!({"name": "third", "candidate": "1", "same_app_group": "fixture"})),
    ];
    for (page, query, sort, grouped) in [
        (Page::Installed, "", Some((Column::Name, true)), true),
        (Page::Search, "needle", None, true),
        (Page::Search, "", None, false),
        (Page::Search, "needle", Some((Column::Name, true)), false),
        (Page::Updates, "needle", None, false),
    ] {
        let options = ViewOptions {
            page: Some(page),
            query,
            sort,
            ..ViewOptions::default()
        };
        let items = visible(&rows, &options);
        assert_eq!(items.len(), 3);
        let headers: Vec<_> = items.iter().filter(|item| item.group.is_some()).collect();
        if grouped {
            assert_eq!(headers.len(), 1);
            assert_eq!(names(&rows, &items), ["first", "third", "middle"]);
        } else {
            assert!(headers.is_empty(), "{page:?}, {query:?}, {sort:?}");
            assert_eq!(names(&rows, &items), ["first", "middle", "third"]);
        }
    }
}

#[test]
fn flatpak_scope_merge_needs_packages_from_both_scopes() {
    let flatpak = |kind, source, scope| {
        row(json!({
            "kind": kind, "source": source, "name": "org.example.Fixture", "candidate": "1",
            "remote": "flathub", "scope": scope, "reference": "app/org.example.Fixture/x86_64/stable",
        }))
    };
    let system = json!("system");
    let user = json!({"user": {"uid": 1}});
    let options = ViewOptions {
        page: Some(Page::Installed),
        ..ViewOptions::default()
    };
    for (first_kind, first_source, first, second_kind, second_source, second, merge) in [
        (
            "package",
            "flatpak",
            system.clone(),
            "package",
            "flatpak",
            user.clone(),
            true,
        ),
        (
            "package",
            "flatpak",
            system.clone(),
            "package",
            "flatpak",
            system.clone(),
            false,
        ),
        (
            "package",
            "flatpak",
            user.clone(),
            "package",
            "flatpak",
            user.clone(),
            false,
        ),
        (
            "package",
            "flatpak",
            system.clone(),
            "cleanup",
            "flatpak",
            user.clone(),
            false,
        ),
        ("package", "flatpak", system, "package", "apt", user, false),
    ] {
        let rows = [
            flatpak(first_kind, first_source, first),
            flatpak(second_kind, second_source, second),
        ];
        let order = ListOrder::new(&rows, &options);
        // Scanning scopes is the expensive part of filtering. Never send
        // an unrelated package or a non-package to that scan.
        if merge {
            assert_eq!(order.scope_pairs, [true, true]);
        } else {
            assert!(order.scope_pairs.is_empty());
        }
        let items = order.filter(&rows, &options);
        if merge {
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].variants.len(), 2);
        } else {
            assert_eq!(items.len(), 2);
            assert!(items.iter().all(|item| item.variants.is_empty()));
        }
    }
}

#[test]
fn filtering_out_one_flatpak_scope_leaves_no_scope_switcher() {
    let app = |scope, summary| {
        row(json!({
            "kind": "package", "source": "flatpak", "name": "org.example.Editor",
            "installed": "1", "summary": summary, "scope": scope, "remote": "flathub",
        }))
    };
    let rows = [
        app(json!("system"), "shared"),
        app(json!({"user":{"uid":1}}), "personal"),
    ];
    let mut options = ViewOptions {
        page: Some(Page::Installed),
        ..Default::default()
    };
    let order = ListOrder::new(&rows, &options);
    assert_eq!(order.filter(&rows, &options)[0].variants, [0, 1]);
    for (filter, index) in [("shared", 0), ("personal", 1)] {
        options.filter = filter;
        let items = order.filter(&rows, &options);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].raw, index);
        assert!(items[0].variants.is_empty());
    }
}

#[test]
fn scope_candidates_skip_single_copies_even_when_both_scopes_have_other_apps() {
    let app = |name, scope| row(json!({"name":name, "source":"flatpak", "scope":scope}));
    let system = json!("system");
    let user = json!({"user": {"uid": 1}});
    let rows = [
        app("a", system.clone()),
        app("b", user.clone()),
        app("c", user),
        app("c", system),
    ];
    assert!(possible_scope_pairs(&rows, &[0, 1]).is_empty());
    assert_eq!(
        possible_scope_pairs(&rows, &[3, 2, 0, 1]),
        [false, false, true, true]
    );
}

#[test]
fn a_flatpak_in_both_scopes_stays_where_its_first_copy_was() {
    let flatpak = |name: &str, scope: Value, summary: &str| {
        row(json!({
            "name": name, "source": "flatpak", "remote": "flathub", "candidate": "1",
            "reference": format!("{name}/x86_64/stable"), "scope": scope, "summary": summary,
        }))
    };
    let rows = vec![
        flatpak("org.gimp.GIMP", json!("system"), "a"),
        flatpak("org.other.App", json!("system"), "b"),
        flatpak("org.gimp.GIMP", json!({"user": {"uid": 1}}), "c"),
    ];
    let options = ViewOptions {
        page: Some(Page::Search),
        sort: Some((Column::Summary, true)),
        ..ViewOptions::default()
    };
    let items = visible(&rows, &options);
    assert_eq!(
        items.iter().map(|item| item.raw).collect::<Vec<_>>(),
        [0, 1]
    );
    assert_eq!(items[0].variants, vec![0, 2]);
}

#[test]
fn a_flatpak_with_a_repository_in_one_place_still_gets_both_scopes() {
    let reference = "org.gimp.GIMP/x86_64/stable";
    let real = |scope: Value| {
        row(json!({
            "name": "org.gimp.GIMP", "source": "flatpak", "remote": "only-here",
            "candidate": "1", "reference": reference, "scope": scope,
        }))
    };
    let twin = |scope: Value| {
        row(json!({
            "name": "org.gimp.GIMP", "source": "flatpak", "remote": "only-here",
            "candidate": "1", "reference": format!("{FLATPAK_NEW_REMOTE}{reference}"), "scope": scope,
        }))
    };
    let options = ViewOptions {
        page: Some(Page::Search),
        ..ViewOptions::default()
    };
    let user = json!({"user": {"uid": 1}});
    // System has it: System stays first and chosen.
    let rows = vec![twin(user.clone()), real(json!("system"))];
    let items = visible(&rows, &options);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].variants, vec![1, 0]);
    assert_eq!(items[0].raw, 1);
    // Only the user has it: System is listed first, but opening the row
    // doesn't start on what needs a new repository.
    let rows = vec![real(user), twin(json!("system"))];
    let items = visible(&rows, &options);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].variants, vec![1, 0]);
    assert_eq!(items[0].raw, 0);
    // Picking it is remembered.
    let choices = HashMap::from([(flatpak_group(&rows[0]).unwrap(), rows[1].identity())]);
    let chosen = ViewOptions {
        scope_choices: Some(&choices),
        ..options
    };
    assert_eq!(visible(&rows, &chosen)[0].raw, 1);
    // Once installed it stays one row, on the installed copy, with either
    // kind of offer for the other scope.
    let installed = row(json!({
        "name": "org.gimp.GIMP", "source": "flatpak",
        "installed": "1", "reference": format!("app/{reference}"),
        "scope": {"user": {"uid": 1}},
    }));
    for offer in [real(json!("system")), twin(json!("system"))] {
        let group = flatpak_group(&offer);
        let rows = vec![offer, installed.clone()];
        let items = visible(&rows, &options);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].raw, 1);
        // Its choice is kept under the offer's group, whichever is chosen.
        assert_eq!(shown_flatpak_group(&rows, &items[0]), group);
        let choices = HashMap::from([(group.unwrap(), rows[0].identity())]);
        let chosen = ViewOptions {
            scope_choices: Some(&choices),
            ..options
        };
        assert_eq!(visible(&rows, &chosen)[0].raw, 0);
    }
    // An installed copy doesn't say where it came from, so two offers for
    // the other scope leave it on its own.
    let no_origin = row(json!({
        "name": "org.gimp.GIMP", "source": "flatpak", "installed": "1",
        "reference": format!("app/{reference}"), "scope": {"user": {"uid": 1}},
    }));
    let rows = vec![real(json!("system")), no_origin.clone()];
    let items = visible(&rows, &options);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].raw, 1);
    assert_eq!(items[0].variants, vec![0, 1]);
    let other = row(json!({
        "name": "org.gimp.GIMP", "source": "flatpak", "remote": "other",
        "candidate": "1", "reference": reference, "scope": "system",
    }));
    let rows = vec![real(json!("system")), other, no_origin.clone()];
    assert_eq!(visible(&rows, &options).len(), 3);
    // Nor does it join an offer for its own scope.
    let rows = vec![real(json!({"user": {"uid": 1}})), no_origin.clone()];
    assert_eq!(visible(&rows, &options).len(), 2);
    // Installed in both, they merge with each other, as ever.
    let system_copy = row(json!({
        "name": "org.gimp.GIMP", "source": "flatpak", "installed": "1",
        "reference": format!("app/{reference}"), "scope": "system",
    }));
    let rows = vec![no_origin, system_copy];
    let items = visible(&rows, &options);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].raw, 1);
    // A runtime reads the same, and another branch is another row.
    let runtime = row(json!({
        "name": "org.gimp.GIMP", "source": "flatpak",
        "installed": "1", "reference": format!("runtime/{reference}"),
        "scope": {"user": {"uid": 1}},
    }));
    let rows = vec![real(json!("system")), runtime];
    assert_eq!(visible(&rows, &options).len(), 1);
    let beta = row(json!({
        "name": "org.gimp.GIMP", "source": "flatpak",
        "installed": "1", "reference": "app/org.gimp.GIMP/x86_64/beta",
        "scope": {"user": {"uid": 1}},
    }));
    let rows = vec![real(json!("system")), beta];
    assert_eq!(visible(&rows, &options).len(), 2);
}

#[test]
fn flatpaks_in_both_scopes_become_one_row() {
    let system = row(
        json!({"name": "org.gimp.GIMP", "source": "flatpak", "remote": "flathub", "installed": "2"}),
    );
    let user = row(
        json!({"name": "org.gimp.GIMP", "source": "flatpak", "remote": "flathub", "scope": {"user": {"uid": 1}}}),
    );
    let alone = row(json!({"name": "org.kde.krita", "source": "flatpak"}));
    let rows = vec![user.clone(), system.clone(), alone];
    let options = ViewOptions {
        page: Some(Page::Installed),
        ..ViewOptions::default()
    };
    let items = visible(&rows, &options);
    assert_eq!(items.len(), 2);
    let merged = items.iter().find(|item| !item.variants.is_empty()).unwrap();
    // System first, and the installed copy is chosen.
    assert_eq!(merged.variants, vec![1, 0]);
    assert_eq!(merged.raw, 1);
    let choices = HashMap::from([(flatpak_group(&user).unwrap(), user.identity())]);
    let chosen = ViewOptions {
        scope_choices: Some(&choices),
        ..options
    };
    let items = visible(&rows, &chosen);
    assert_eq!(
        items
            .iter()
            .find(|item| !item.variants.is_empty())
            .unwrap()
            .raw,
        0
    );
    // Neither installed: System.
    let rows = vec![
        row(json!({"name": "x", "source": "flatpak", "scope": {"user": {"uid": 1}}})),
        row(json!({"name": "x", "source": "flatpak"})),
    ];
    let items = visible(
        &rows,
        &ViewOptions {
            page: Some(Page::Search),
            query: "x",
            ..ViewOptions::default()
        },
    );
    assert_eq!(items.len(), 0, "search drops rows with no version");
    let rows = vec![
        row(
            json!({"name": "x", "source": "flatpak", "scope": {"user": {"uid": 1}}, "candidate": "1"}),
        ),
        row(json!({"name": "x", "source": "flatpak", "candidate": "1"})),
    ];
    let items = visible(
        &rows,
        &ViewOptions {
            page: Some(Page::Search),
            query: "x",
            ..ViewOptions::default()
        },
    );
    assert_eq!(items[0].raw, 1);
    assert_eq!(flatpak_group(&row(json!({}))), None);
}

#[test]
fn the_same_app_from_several_sources_sits_together() {
    let rows = vec![
        row(
            json!({"name": "firefox", "display_name": "Firefox", "installed": "1", "same_app_group": "firefox"}),
        ),
        row(json!({"name": "firefox-esr", "installed": "1", "same_app_group": "firefox"})),
        row(json!({"name": "htop", "installed": "1"})),
        row(
            json!({"name": "org.mozilla.firefox", "source": "flatpak", "installed": "1", "same_app_group": "firefox"}),
        ),
        row(json!({"name": "lonely", "installed": "1", "same_app_group": "lonely"})),
        row(json!({"name": "vim-gtk", "installed": "1", "same_app_group": "vim"})),
        row(
            json!({"name": "vim", "source": "homebrew", "installed": "1", "same_app_group": "vim"}),
        ),
    ];
    let items = visible(
        &rows,
        &ViewOptions {
            page: Some(Page::Installed),
            ..ViewOptions::default()
        },
    );
    assert_eq!(
        names(&rows, &items),
        [
            "firefox",
            "firefox-esr",
            "org.mozilla.firefox",
            "htop",
            "lonely",
            "vim",
            "vim-gtk"
        ]
    );
    let heading = items[0].group.as_ref().unwrap();
    assert_eq!(heading.title, "Firefox");
    assert_eq!(heading.sources, ["APT", "Flatpak"]);
    assert!(items[1].group.is_none() && items[3].group.is_none());
    // Without a display name, the shortest name titles the group.
    assert_eq!(items[5].group.as_ref().unwrap().title, "vim");
    // A filter that matches one member keeps the whole group.
    let filtered = visible(
        &rows,
        &ViewOptions {
            page: Some(Page::Installed),
            filter: "mozilla",
            ..ViewOptions::default()
        },
    );
    assert_eq!(
        names(&rows, &filtered),
        ["firefox", "firefox-esr", "org.mozilla.firefox"]
    );
}

#[test]
fn sources_are_listed_grouped_and_matched_to_files() {
    let ids = all_sources(
        &serde_json::from_value::<Vec<Source>>(json!([{"source": "newcomer"}, {"source": "apt"}]))
            .unwrap(),
    );
    assert_eq!(ids.last().unwrap(), "newcomer");
    assert_eq!(ids.iter().filter(|id| *id == "apt").count(), 1);
    assert_eq!(category("apt"), "System");
    assert_eq!(category("flatpak"), "Applications");
    assert_eq!(category("docker"), "Containers");
    assert_eq!(category("cargo"), "Developer tools");
    assert!(CATEGORIES.contains(&category("anything")));
    let patterns = file_patterns(&catalog());
    assert!(patterns.contains(&"deb") && patterns.contains(&"flatpakref"));
    assert!(!patterns.contains(&"snap"), "snap isn't available");
    let everything: Vec<Source> = [
        "appimage", "apt", "dnf", "zypper", "pacman", "flatpak", "snap",
    ]
    .iter()
    .map(|id| Source {
        source: (*id).into(),
        available: true,
        ..Source::default()
    })
    .collect();
    let patterns = file_patterns(&everything);
    for expected in ["AppImage", "rpm", "zst", "snap", "ymp"] {
        assert!(patterns.contains(&expected), "{expected}");
    }
    for (source, expected) in [
        ("dnf", vec!["rpm", "repo"]),
        ("zypper", vec!["rpm", "repo", "ymp"]),
    ] {
        let available = Source {
            source: source.into(),
            available: true,
            ..Source::default()
        };
        assert_eq!(file_patterns(&[available]), expected);
    }
    assert_eq!(file_patterns(&[]), AWAITING_CATALOG);
}

#[test]
fn the_search_hint_counts_what_can_search() {
    let enabled: HashSet<String> = ["apt", "flatpak", "snap"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(
        search_hint(&[], &enabled, ""),
        "Searches your sources as you type."
    );
    assert_eq!(search_hint(&[], &enabled, "Saved."), "Saved.");
    assert_eq!(
        search_hint(&catalog(), &enabled, ""),
        "Searches 2 sources as you type."
    );
    let only_apt = HashSet::from(["apt".to_owned()]);
    assert_eq!(
        search_hint(&catalog(), &only_apt, ""),
        "Searches APT as you type."
    );
    assert_eq!(
        search_hint(&catalog(), &HashSet::new(), ""),
        "No source can search. Turn one on in Settings."
    );
    let sources = [
        Source {
            source: "cargo".into(),
            available: true,
            capabilities: vec!["search".into()],
            ..Source::default()
        },
        Source {
            source: "apt".into(),
            available: true,
            capabilities: vec!["clean".into()],
            ..Source::default()
        },
    ];
    let enabled = HashSet::from(["apt".to_owned(), "cargo".to_owned()]);
    assert_eq!(
        search_hint(&sources, &enabled, ""),
        "Searches Cargo as you type."
    );
}

#[test]
fn failure_titles_name_one_or_count_many() {
    let failure = |source: &str, kind: &str| Failure {
        source: source.into(),
        kind: kind.into(),
        detail: None,
        ..Default::default()
    };
    assert_eq!(
        failure_title(&[failure("snap", "unavailable")]),
        "Couldn't check Snap"
    );
    assert_eq!(
        failure_title(&[failure("snap", "failed"), failure("apt", "partial")]),
        "Couldn't check 2 sources"
    );
    assert_eq!(
        failure_title(&[failure("apt", "partial")]),
        "Some apps couldn't be read"
    );
}

#[test]
fn times_sizes_and_intervals_read_naturally() {
    let now = 1_800_000_000;
    assert_eq!(checked_ago(now - 10, now), "Checked just now");
    assert_eq!(checked_ago(now + 10, now), "Checked just now");
    assert_eq!(checked_ago(now - 60, now), "Checked 1 minute ago");
    assert_eq!(checked_ago(now - 300, now), "Checked 5 minutes ago");
    assert_eq!(checked_ago(now - 3600, now), "Checked 1 hour ago");
    assert_eq!(checked_ago(now - 7300, now), "Checked 2 hours ago");
    assert!(checked_ago(now - 90_000, now).starts_with("Checked "));
    assert!(!short_datetime(now).is_empty());
    assert_eq!(short_datetime(i64::MAX), "");
    assert_eq!(time_or_date(now, now).len(), 5);
    assert_eq!(
        time_or_date(now - 10 * 86_400, now),
        short_datetime(now - 10 * 86_400)
    );
    assert!(super::now() > 1_700_000_000);
    assert_eq!(duration(-5), "0 s");
    assert_eq!(duration(42), "42 s");
    assert_eq!(duration(185), "3 min 5 s");
    assert_eq!(duration(3720), "1 h 2 min");
    assert_eq!(size(820), "820 bytes");
    assert_eq!(size(4_200_000), "4.2 MB");
    assert_eq!(size(31_000_000), "31 MB");
    assert_eq!(size(2_000_000_000_000_000), "2000 TB");
    assert_eq!(INTERVALS[nearest_interval(30)], 30);
    assert_eq!(INTERVALS[nearest_interval(100)], 120);
    assert_eq!(INTERVALS[nearest_interval(99_999)], 10080);
    assert_eq!(INTERVALS[nearest_interval(-4)], 15);
    assert_eq!(nearest(&[], 5), 0);
    // Every stop up to a day is a few hours, then every day up to a week.
    assert!(INTERVALS.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(INTERVALS.len() >= 15);
    for (minutes, text) in [
        (0, "1 minute"),
        (15, "15 minutes"),
        (60, "1 hour"),
        (90, "90 minutes"),
        (36 * 60, "36 hours"),
        (1440, "1 day"),
        (10 * 1440, "10 days"),
        (10080, "1 week"),
        (4 * 10080, "4 weeks"),
        (43_200, "1 month"),
        (9 * 43_200, "9 months"),
        (525_600, "1 year"),
    ] {
        assert_eq!(minutes_text(minutes), text, "{minutes}");
    }
}

#[test]
fn scopes_read_as_people_say_them() {
    let home = Some("/home/fixture");
    assert_eq!(
        friendly_scope("/home/fixture/.cargo", home, 1000),
        "~/.cargo"
    );
    assert_eq!(friendly_scope("/home/fixture", home, 1000), "~");
    // A neighbour's folder or a lookalike prefix stays whole.
    assert_eq!(
        friendly_scope("/home/fixtured/.cargo", home, 1000),
        "/home/fixtured/.cargo"
    );
    assert_eq!(
        friendly_scope("/usr/lib/node_modules", home, 1000),
        "/usr/lib/node_modules"
    );
    assert_eq!(
        friendly_scope("/usr/lib/node_modules", Some("/"), 1000),
        "/usr/lib/node_modules"
    );
    assert_eq!(friendly_scope("/", Some("/"), 1000), "/");
    assert_eq!(
        friendly_scope("/home/fixture/.bun", None, 1000),
        "/home/fixture/.bun"
    );
    assert_eq!(friendly_scope("User 1000", home, 1000), "User");
    assert_eq!(friendly_scope("User 1001", home, 1000), "User 1001");
    assert_eq!(friendly_scope("System", home, 1000), "System");
}

#[test]
fn nulls_read_as_missing_on_either_parse_path() {
    // Every field set: the direct path.
    let plain = r#"[{"kind": "package", "name": "a", "summary": "s", "installed": null, "same_app_from": ["b"]}]"#;
    // A null where a field can't take one: the slow path.
    let nulls = r#"[{"kind": "package", "name": "a", "summary": null, "installed": null, "same_app_from": null}]"#;
    let rows = parse::<Vec<Row>>(plain);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].summary, "s");
    assert_eq!(rows[0].installed, None);
    assert_eq!(rows[0].same_app_from, vec!["b".to_owned()]);
    let rows = parse::<Vec<Row>>(nulls);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "a");
    assert_eq!(rows[0].summary, "");
    assert!(rows[0].same_app_from.is_empty());
}

#[test]
fn only_another_machines_apt_architecture_is_named() {
    assert!(foreign_apt_architecture("i386", "x86_64"));
    assert!(foreign_apt_architecture("amd64", "aarch64"));
    assert!(!foreign_apt_architecture("amd64", "x86_64"));
    assert!(!foreign_apt_architecture("arm64", "aarch64"));
    assert!(!foreign_apt_architecture("i386", "x86"));
    assert!(!foreign_apt_architecture("armhf", "arm"));
    assert!(!foreign_apt_architecture("ppc64el", "powerpc64"));
    assert!(!foreign_apt_architecture("riscv64", "riscv64"));
    assert!(!foreign_apt_architecture("x86_64", "x86_64"));
    assert!(!foreign_apt_architecture("all", "x86_64"));
    assert!(!foreign_apt_architecture("", "x86_64"));
    let line = source_line(
        &row(json!({"name": "cargo", "architecture": "s390x"})),
        false,
    );
    assert!(
        line.ends_with(", s390x") || std::env::consts::ARCH == "s390x",
        "{line}"
    );
}

#[test]
fn the_installed_filter_ignores_case_and_spaces_and_keeps_same_app_copies() {
    let rows = vec![
        row(
            json!({"name": "firefox", "display_name": "Firefox", "installed": "1", "same_app_group": "fx"}),
        ),
        row(
            json!({"name": "org.mozilla.firefox", "source": "flatpak", "installed": "1", "same_app_group": "fx"}),
        ),
        row(json!({"name": "gimp", "summary": "Image Editor", "installed": "1"})),
        row(json!({"name": "htop", "installed": "1"})),
    ];
    let shown = |filter: &str| {
        let options = ViewOptions {
            page: Some(Page::Installed),
            filter,
            ..ViewOptions::default()
        };
        let mut names = names(&rows, &visible(&rows, &options));
        names.sort();
        names
    };
    assert_eq!(shown("  IMAGE "), ["gimp"]);
    // A match on one copy keeps the other copies of that app.
    assert_eq!(shown("Firefox"), ["firefox", "org.mozilla.firefox"]);
    assert_eq!(shown("flatpak"), ["firefox", "org.mozilla.firefox"]);
    assert_eq!(shown("nothing"), Vec::<String>::new());
    assert_eq!(shown("").len(), 4);
}

#[test]
fn a_rows_filter_cache_does_not_change_what_it_equals() {
    let rows = [row(json!({"name": "gimp"})), row(json!({"name": "gimp"}))];
    let options = ViewOptions {
        page: Some(Page::Installed),
        filter: "gimp",
        ..ViewOptions::default()
    };
    assert_eq!(visible(&rows[..1], &options).len(), 1);
    assert_eq!(rows[0], rows[1]);
    assert_ne!(rows[0], row(json!({"name": "htop"})));
}

#[test]
fn held_updates_say_why_and_match_their_row() {
    let row: Row = parse(
        &json!({"kind": "package", "name": "app", "source": "homebrew-cask",
            "architecture": "aarch64", "scope": "system"})
        .to_string(),
    );
    let held = |value: Value| -> Held { parse(&value.to_string()) };
    let password = held(json!({"reason": "password", "source": "homebrew-cask", "name": "app"}));
    assert!(password.matches(&row));
    assert_eq!(password.icon(), "lock");
    assert!(password.tip().starts_with("Needs your password"));
    let failed = held(
        json!({"reason": "failed", "source": "homebrew-cask", "name": "app",
        "identity": row.identity_value()}),
    );
    assert!(failed.matches(&row));
    assert_eq!(failed.icon(), "warning");
    assert!(failed.tip().starts_with("Failed last time"));
    // Another copy of the same name in another scope isn't this row.
    let other = held(
        json!({"reason": "failed", "source": "homebrew-cask", "name": "app",
        "identity": ["homebrew-cask", "app", "aarch64", null, {"user": {"uid": 501}}, null]}),
    );
    assert!(!other.matches(&row));
    assert!(!held(json!({"reason": "failed", "source": "apt", "name": "app"})).matches(&row));
}

#[test]
fn npm_packages_name_their_node_version_instead_of_its_path() {
    for (path, node) in [
        (
            "/home/fixture/.local/share/fnm/node-versions/v24.15.0/installation/lib/node_modules",
            Some("Node 24.15.0"),
        ),
        (
            "/home/fixture/.nvm/versions/node/v22.11.0/lib/node_modules",
            Some("Node 22.11.0"),
        ),
        (
            "/home/fixture/.local/share/mise/installs/node/20.18.1/lib/node_modules",
            Some("Node 20.18.1"),
        ),
        ("/usr/lib/node_modules", None),
        ("/home/fixture/.npm-global/lib/node_modules", None),
        ("/home/fixture/v1.2.3/lib/node_modules", None),
        ("/home/fixture/.nvm/versions/node/v22.11/lib", None),
        ("/home/fixture/.nvm/versions/node/v22.x.0/lib", None),
        ("/home/fixture/.nvm/versions/node/v.1.0/lib", None),
        ("", None),
    ] {
        assert_eq!(node_version(path).as_deref(), node, "{path}");
    }
    let mut row = Row {
        kind: "package".into(),
        name: "cf".into(),
        display_name: "cf".into(),
        source: "npm".into(),
        scope_label:
            "/home/fixture/.local/share/fnm/node-versions/v24.15.0/installation/lib/node_modules"
                .into(),
        ..Row::default()
    };
    assert_eq!(source_line(&row, false), "npm, Node 24.15.0");
    // Other sources keep their path.
    row.source = "cargo".into();
    assert!(source_line(&row, false).contains("node-versions"));
}

#[test]
fn installed_lists_every_source_a_to_z() {
    let rows = vec![
        row(json!({"name": "zed", "source": "appimage", "installed": "1"})),
        row(json!({"name": "Anchor", "source": "standalone", "installed": "1"})),
        row(json!({"name": "7zip", "source": "apt", "installed": "1"})),
        row(json!({"name": "bat", "source": "cargo", "installed": "1"})),
        row(json!({"name": "bat", "source": "apt", "installed": "1"})),
    ];
    let installed = ViewOptions {
        page: Some(Page::Installed),
        ..ViewOptions::default()
    };
    let items = visible(&rows, &installed);
    assert_eq!(
        names(&rows, &items),
        ["7zip", "Anchor", "bat", "bat", "zed"]
    );
    // The same name keeps a steady order by source.
    assert_eq!(rows[items[2].raw].source, "apt");
    // Updates keeps the order the sources answered in.
    let updates = ViewOptions {
        page: Some(Page::Updates),
        ..ViewOptions::default()
    };
    let rows: Vec<Row> = rows
        .into_iter()
        .map(|mut r| {
            r.candidate = Some("2".into());
            r.update = "available".into();
            r
        })
        .collect();
    assert_eq!(
        names(&rows, &visible(&rows, &updates)),
        ["zed", "Anchor", "7zip", "bat", "bat"]
    );
}

#[test]
fn cleanup_tasks_sort_by_what_they_free() {
    let rows: Vec<Row> = [
        ("small", Some(9_000)),
        ("unknown", None),
        ("big", Some(2_000_000_000)),
    ]
    .into_iter()
    .map(|(name, bytes)| row(json!({"kind": "cleanup", "name": name, "bytes": bytes})))
    .collect();
    let sorted = |ascending| {
        let options = ViewOptions {
            page: Some(Page::Clean),
            sort: Some((Column::Version, ascending)),
            ..ViewOptions::default()
        };
        names(&rows, &visible(&rows, &options))
    };
    assert_eq!(sorted(false), ["big", "small", "unknown"]);
    assert_eq!(sorted(true), ["unknown", "small", "big"]);
}

#[test]
fn automatic_cleaning_says_what_it_freed() {
    let said = |tasks, failed, bytes| {
        AutoCleaned {
            tasks,
            failed,
            bytes,
        }
        .message()
    };
    assert_eq!(said(0, 0, 0), None);
    assert_eq!(said(3, 0, 4_200_000_000).as_deref(), Some("Freed 4.2 GB"));
    assert_eq!(said(1, 0, 0).as_deref(), Some("Finished automatic cleanup"));
    assert_eq!(
        said(2, 1, 900).as_deref(),
        Some("Freed 900 bytes, 1 task failed")
    );
    assert_eq!(said(0, 2, 0).as_deref(), Some("2 cleanup tasks failed"));
    assert_eq!(said(0, 1, 0).as_deref(), Some("1 cleanup task failed"));
}

#[test]
fn cleanup_previews_split_into_a_note_and_items() {
    assert_eq!(
        cleanup_preview("Empties these folders:\n~/a\n\n  ~/b \n"),
        ("Empties these folders:", vec!["~/a", "~/b"])
    );
    assert_eq!(
        cleanup_preview("APT selects obsolete downloads during cleanup."),
        ("APT selects obsolete downloads during cleanup.", vec![])
    );
    assert_eq!(
        cleanup_preview("libfoo\nlibbar"),
        ("", vec!["libfoo", "libbar"])
    );
    assert_eq!(cleanup_preview(""), ("", vec![]));
}

#[test]
fn only_short_confirmation_details_start_open() {
    let item = |n: usize| {
        (0..n)
            .map(|i| json!({"title": format!("pkg{i}")}))
            .collect::<Vec<_>>()
    };
    let confirmation =
        |value: serde_json::Value| -> Confirmation { serde_json::from_value(value).unwrap() };
    assert!(confirmation(json!({"items": item(5)})).short());
    assert!(!confirmation(json!({"items": item(6)})).short());
    assert!(confirmation(json!({"details": "a\n\nb"})).short());
    assert!(!confirmation(json!({"details": "1\n2\n3\n4\n5\n6"})).short());
    assert!(!confirmation(json!({})).has_details());
    assert!(!confirmation(json!({"details": " \n"})).has_details());
    assert!(confirmation(json!({"items": item(1)})).has_details());
}

#[test]
fn settings_name_the_updates_that_wait_for_builds() {
    let waiting = |waiting: &str, waiting_for: &[&str]| {
        BackgroundState {
            waiting: Some(waiting.into()),
            waiting_for: waiting_for.iter().map(|name| (*name).to_owned()).collect(),
            ..BackgroundState::default()
        }
        .waiting_text()
    };
    assert_eq!(
        waiting("build", &["APT"]).as_deref(),
        Some("APT updates wait for builds to finish")
    );
    assert_eq!(
        waiting("build", &["APT", "Cargo"]).as_deref(),
        Some("APT and Cargo updates wait for builds to finish")
    );
    assert_eq!(waiting("later", &[]), None);
    assert_eq!(BackgroundState::default().waiting_text(), None);
}

#[test]
fn settings_say_when_cua_driver_waits_to_go_idle() {
    let driver = BackgroundState {
        driver_in_use: true,
        ..BackgroundState::default()
    };
    assert_eq!(
        driver.waiting_text().as_deref(),
        Some("Cua Driver updates wait until it's idle")
    );
    assert_eq!(
        BackgroundState {
            waiting: Some("build".into()),
            waiting_for: vec!["APT".into()],
            ..driver
        }
        .waiting_text()
        .as_deref(),
        Some("APT updates wait for builds to finish. Cua Driver updates wait until it's idle")
    );
}

#[test]
fn only_cleanup_tasks_with_a_key_use_it_as_their_identity() {
    let mut item = row(json!({}));
    let package = item.identity();
    assert!(item.has_identity(&package));
    assert!(!item.has_identity("other"));
    item.name = "renamed".into();
    assert!(!item.has_identity(&package));
    assert_ne!(item.identity(), package);
    let key = "project:/a/demo";
    assert_eq!(row(json!({"kind":"cleanup"})).identity(), package);
    assert_eq!(row(json!({"cleanup_key":key})).identity(), package);
    let clean = row(json!({"kind":"cleanup","cleanup_key":key}));
    assert_eq!(clean.identity(), cleanup_row_key("apt", key));
    assert!(clean.has_identity(&cleanup_row_key("apt", key)));

    let r = row(json!({}));
    let progress = Progress {
        action: "upgrade".into(),
        total: 2,
        targets: vec![json!({
            "source": r.source,
            "name": r.name,
            "architecture": r.architecture,
            "scope": r.scope,
        })],
        ..Progress::default()
    };
    assert_eq!(
        progress.for_row(&r.identity(), &r.source),
        Some(RowState::Queued)
    );
    assert_eq!(progress, progress.clone());
}
