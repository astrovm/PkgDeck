use super::*;
use serde_json::json;

#[test]
fn terminal_tables_keep_their_columns_at_the_breakpoints() {
    let headers = ["NAME", "SOURCE", "VERSION", "SUMMARY"];
    let rows = [vec![
        (
            "長い名前のパッケージ長い名前のパッケージ".into(),
            plain as Style,
        ),
        ("fixture source with a long label".into(), plain as Style),
        (
            "2.345.6789-preview.20261129+fixture-build".into(),
            plain as Style,
        ),
        ("A summary that needs its own column".into(), plain as Style),
    ]];
    for (width, starts) in [
        (59, [Some(0), Some(36), None, None]),
        (60, [Some(0), Some(22), Some(37), None]),
        (89, [Some(0), Some(32), Some(54), None]),
        (90, [Some(0), Some(32), Some(54), Some(76)]),
    ] {
        let output = table(&headers, &rows, width, Paint(false));
        let mut lines = output.lines();
        let header = lines.next().expect("column headings");
        assert_eq!(headers.map(|name| header.find(name)), starts, "{output}");
        let rule = lines.next().expect("line under the heading");
        assert_eq!(rule.width(), width, "{output}");
        let package = lines.next().expect("package row");
        assert!(package.width() <= width, "{output}");
        assert_eq!(lines.next(), None);
    }

    let columns = ["NAME", "SOURCE"];
    let short = table_with_notes(&columns, &rows, 48, Paint(false));
    assert_eq!(short.lines().count(), 3, "{short}");
    let notes = table_with_notes(&headers, &rows, 48, Paint(false));
    assert!(
        notes.contains("\n    2.345.6789-preview.20261129+fixture"),
        "{notes}"
    );
    assert!(notes.lines().all(|line| line.width() <= 48), "{notes}");
}

#[test]
fn terminal_tables_stop_at_the_last_column_when_the_window_is_wider() {
    let rows = [
        vec![("X".into(), plain as Style), ("APT".into(), plain as Style)],
        vec![
            ("wide".into(), plain as Style),
            (String::new(), plain as Style),
        ],
    ];
    let expected = "Name  Source\n────────────\nX     APT\nwide";
    for width in [40, 100] {
        assert_eq!(
            table(&["Name", "Source"], &rows, width, Paint(false)),
            expected
        );
        let colored = table(&["Name", "Source"], &rows, width, Paint(true));
        assert!(
            !colored.lines().any(|line| line.ends_with(' ')),
            "{colored:?}"
        );
    }
    assert_eq!(table(&["Name"], &[], 24, Paint(false)), "Name\n────");
}

#[test]
fn package_details_keep_empty_optional_fields_out_of_the_report() {
    let details = |description: Value, change: &str| {
        json!({
            "package": {
                "id": {"name": "tool", "backend": "apt"},
                "display_name": "tool",
                "update": change,
                "installed_version": "2",
                "candidate_version": "2"
            },
            "description": description,
            "homepage": "",
            "dependencies": []
        })
    };
    let normal = human(&details(Value::Null, "current"), 80, false);
    assert!(normal.starts_with("tool\n\n"), "{normal}");
    assert_eq!(normal.lines().nth(2).map(str::trim), Some("Source  APT"));
    assert!(!normal.contains("Unavailable"), "{normal}");
    assert!(!normal.contains("Homepage"), "{normal}");
    assert!(!normal.contains("Dependencies"), "{normal}");
    assert!(!normal.contains("new build"), "{normal}");
    assert_eq!(human(&details(json!("  "), "current"), 80, false), normal);
    let missing = human(&details(Value::Null, "unknown"), 80, false);
    assert!(
        !missing
            .lines()
            .any(|line| line.trim_start().starts_with("Update  ")),
        "{missing}"
    );
    let rebuilt = human(
        &details(json!("Package description"), "available"),
        80,
        false,
    );
    assert!(
        rebuilt.starts_with("tool\nPackage description\n\n"),
        "{rebuilt}"
    );
    assert!(rebuilt.contains("new build"), "{rebuilt}");
}

#[test]
fn ambiguous_flatpak_choices_use_references_only_when_flags_cannot_pick_one() {
    let id = |backend, arch, scope, reference| {
        json!({"backend": backend, "name": "org.example.Editor", "architecture": arch,
            "scope": scope, "reference": reference})
    };
    let user = json!({"user": {"uid": 1000}});
    let matches = [
        id(
            "flatpak",
            "x86_64",
            user.clone(),
            "app/org.example.Editor/x86_64/stable",
        ),
        id(
            "flatpak",
            "x86_64",
            user.clone(),
            "app/org.example.Editor/x86_64/beta",
        ),
        id("flatpak", "x86_64", user.clone(), ""),
        id("flatpak", "aarch64", user.clone(), "not-needed-for-arm"),
        id(
            "flatpak",
            "x86_64",
            json!("system"),
            "not-needed-for-system",
        ),
        id("snap", "x86_64", user, "not-needed-for-snap"),
    ];
    let output = human(&json!({"error": {"Ambiguous": matches}}), 100, false);
    let choices: Vec<_> = output
        .lines()
        .filter(|line| line.starts_with("  --from"))
        .collect();
    assert_eq!(choices.len(), 6, "{output}");
    for (suffix, choice) in [
        "app/org.example.Editor/x86_64/stable, user",
        "app/org.example.Editor/x86_64/beta, user",
        "org.example.Editor, user",
        "org.example.Editor, user",
        "org.example.Editor, system",
        "org.example.Editor, user",
    ]
    .into_iter()
    .zip(&choices)
    {
        assert!(choice.ends_with(suffix), "{output}");
    }
    assert!(choices[0].starts_with("  --from flatpak --arch x86_64 --scope user"));
    assert!(choices[3].starts_with("  --from flatpak --arch aarch64 --scope user"));
    assert!(choices[4].starts_with("  --from flatpak --arch x86_64 --scope system"));
    assert!(choices[5].starts_with("  --from snap  "));
    assert!(
        choices.iter().all(|line| !line.contains("not-needed-for-")),
        "{output}"
    );
}

#[test]
fn review_distinguishes_install_refresh_and_remove_lines() {
    let id = PackageId {
        backend: "apt".into(),
        name: "tool".into(),
        architecture: "all".into(),
        scope: Scope::System,
        remote: None,
        reference: None,
    };
    let install = Operation::Install(id.clone());
    let refresh = Operation::Refresh {
        backend: "apt".into(),
    };
    let remove = Operation::Remove(id);
    let single = plan(std::slice::from_ref(&install), &[], false);
    assert_eq!(single.lines().next(), Some("1 change"));
    let note = "This install also needs a library".to_owned();
    let plan_operations = [refresh, install.clone(), remove];
    let all = plan(&plan_operations, &[], false);
    let lines: Vec<_> = all.lines().collect();
    assert_eq!(lines.len(), 4, "{all}");
    assert_eq!(lines[0], "3 changes");
    for (line, prefix) in lines[1..]
        .iter()
        .zip(["  ↻ Refresh", "  + Install", "  - Remove"])
    {
        assert!(line.starts_with(prefix), "{all}");
    }
    let review = plan(&plan_operations, &[(install, note.clone())], false);
    let lines: Vec<_> = review.lines().collect();
    assert_eq!(lines.len(), 5, "{review}");
    assert!(lines[2].starts_with("  + Install"), "{review}");
    assert_eq!(lines[3].trim(), note, "{review}");
}

#[test]
fn batch_summary_never_says_failed_or_skipped_packages_were_applied() {
    let change = |name, skipped| {
        json!({"operation": {"install": {"name": name, "backend": "apt", "architecture": "all", "scope": "system"}},
            "result": {"Err": "Unavailable"}, "skipped": skipped})
    };
    let report = json!({"operations": [change("one", false), change("two", true)]});
    let text = operations_summary(&report, false);
    assert_eq!(text, "1 of 2 changes failed, 1 skipped.");
    let empty = human(&json!({"operations": []}), 80, false);
    assert_eq!(empty, "Nothing to do. Everything is up to date.");
}
#[test]
fn portable_inventory_summary_shows_status_and_proposed_change() {
    let exported = human(
        &json!({"manifest_export":{"path":"synthetic.json", "packages":2}}),
        100,
        false,
    );
    assert!(exported.contains("Exported 2 packages to synthetic.json"));
    let preview = human(
        &json!({"manifest_preview":{"packages":[
            {"package":{"name":"org.example.App", "backend":"flatpak"},
             "status":"ambiguous", "reason":"choose a repository",
             "proposed_changes":[{"kind":"repository_addition", "detail":"Review flathub"}]}
        ]}}),
        100,
        false,
    );
    assert!(preview.contains("org.example.App"));
    assert!(preview.contains("Ambiguous"));
    assert_eq!(humanize("already_installed"), "Already installed");
    assert_eq!(humanize(""), "");
    let one = human(
        &json!({"manifest_export":{"path":"one.json", "packages":1}}),
        100,
        false,
    );
    assert!(one.contains("Exported 1 package to one.json"));
    assert!(preview.contains("Review flathub"));
}
#[test]
fn repository_and_firmware_labels_are_human_readable() {
    let output = human(
        &json!({"repositories":[
        {"title":"Synthetic", "backend":"flatpak", "scope":"system", "enabled":true, "url":"https://example.invalid"},
        {"title":"Disabled", "backend":"fwupd", "scope":"system", "enabled":false, "url":"https://example.invalid"}
    ], "errors":["Synthetic failure"]}),
        120,
        false,
    );
    assert!(output.contains("● Synthetic"));
    assert!(output.contains("○ Disabled"));
    assert!(output.contains("system"));
    assert!(output.contains("Synthetic failure"));
    let output = human(
        &json!({"packages":[{"id":{"name":"opaque-id","backend":"fwupd"},"display_name":"Synthetic BIOS", "installed_version":"1"}]}),
        120,
        false,
    );
    assert!(output.contains("Synthetic BIOS"));
    assert!(!output.contains("opaque-id"));
}
#[test]
fn tables_fit_narrow_unicode_terminals_and_strip_control_sequences() {
    let data = json!({"packages":[{"id":{"name":"工具-package-with-a-long-name", "backend":"fixture"}, "candidate_version":"2", "summary":"hello\u{001b}[31m\nworld"}],"failures":[]});
    for width in [24, 60, 100] {
        let output = human(&data, width, false);
        assert!(!output.contains('\u{001b}'));
        for line in output.lines().take(3) {
            assert!(line.width() <= width);
        }
        assert!(output.contains("fixture"));
    }
    let colored = human(&data, 100, true);
    assert!(colored.contains("\x1b[2mNAME\x1b[0m"));
    assert!(!colored.contains("PkgDeck"));
    assert_eq!(cell("a", 0), "");
}
#[test]
fn package_states_have_portable_markers() {
    assert_eq!(package_marker(false, false), "○");
    assert_eq!(package_marker(true, false), "●");
    assert_eq!(package_marker(true, true), "↑");
    let output = human(
        &json!({"packages":[{"id":{"name":"fixture","backend":"apt"},"installed_version":"1","update":"available"}]}),
        100,
        false,
    );
    assert!(output.contains("↑ fixture"));
    assert!(output.contains("↑ update available"));
    assert!(!output.contains('\u{1b}'));
}
#[test]
fn empty_results_and_ambiguous_choices_are_actionable() {
    let empty = human(&json!({"packages": [], "failures": []}), 80, false);
    assert!(empty.contains("No packages found."));
    assert!(!empty.contains("NAME"));
    assert!(!empty.contains("Not installed"));
    let incomplete = human(
        &json!({"packages": [], "failures": [{"backend":"apt", "error":"synthetic failure"}]}),
        80,
        false,
    );
    assert!(incomplete.contains("No packages returned from checked sources."));
    assert!(incomplete.contains("! APT: synthetic failure"));
    let ambiguous = human(
        &json!({"error":{"Ambiguous":[
            {"backend":"apt","name":"fixture","architecture":"amd64","scope":"system"},
            {"backend":"apt","name":"fixture","architecture":"i386","scope":"system"}
        ]},"message":"2 packages match; select a backend, architecture, or scope"}),
        80,
        false,
    );
    assert!(ambiguous.contains("--from apt --arch amd64  fixture, amd64, system"));
    assert!(ambiguous.contains("--from apt --arch i386   fixture, i386, system"));
    let scopes = human(
        &json!({"error":{"Ambiguous":[
            {"backend":"flatpak","name":"org.example.App","architecture":"x86_64","scope":"system"},
            {"backend":"flatpak","name":"org.example.App","architecture":"x86_64","scope":{"user":{"uid":1000}}}
        ]},"message":"2 packages match"}),
        100,
        false,
    );
    assert!(
        scopes.contains("--from flatpak --scope system  org.example.App, system"),
        "{scopes}"
    );
    assert!(
        scopes.contains("--from flatpak --scope user    org.example.App, user"),
        "{scopes}"
    );
    let branches = human(
        &json!({"error":{"Ambiguous":[
            {"backend":"flatpak","name":"org.example.App","architecture":"x86_64","scope":"system","reference":"org.example.App/x86_64/stable"},
            {"backend":"flatpak","name":"org.example.App","architecture":"x86_64","scope":"system","reference":"org.example.App/x86_64/beta"}
        ]},"message":"2 packages match"}),
        100,
        false,
    );
    assert!(
        branches.contains("--from flatpak  org.example.App/x86_64/stable, system"),
        "{branches}"
    );
    assert!(
        branches.contains("--from flatpak  org.example.App/x86_64/beta, system"),
        "{branches}"
    );
    let mixed = human(
        &json!({"error":{"Ambiguous":[
            {"backend":"apt","name":"htop","architecture":"amd64","scope":"system"},
            {"backend":"pipx","name":"htop","architecture":"x86_64","scope":{"environment":{"path":"/venv"}}}
        ]},"message":"2 packages match"}),
        80,
        false,
    );
    assert!(
        mixed.contains("--from apt   htop, amd64, system"),
        "{mixed}"
    );
    assert!(
        mixed.contains("--from pipx  htop") && !mixed.contains("/venv"),
        "{mixed}"
    );
}
#[test]
fn inspection_and_audit_render_exact_read_only_evidence() {
    let command = json!({"inspection":{"command":"tool","environment":"Native host","path":"/first:/second",
        "resolved":"/first/tool","ownership_note":"Unknown remains unknown.","candidates":[
            {"path":"/first/tool","target":"/target/tool","state":"executable","owners":[
                {"manager":"apt","native_name":"fixture:amd64","state":"known","packages":[
                    {"backend":"apt","name":"fixture","scope":"system"}]}]}]}});
    let output = human(&command, 100, false);
    assert!(output.contains("Resolved  /first/tool"));
    assert!(output.contains("/target/tool"));
    assert!(
        output.contains("Installed by fixture:amd64 (APT)"),
        "{output}"
    );
    assert!(
        output.contains("    Package: fixture from APT, system"),
        "{output}"
    );
    let audited = json!({"audit":{"groups":[{"key":"fixture","copies":[{"package":{"backend":"apt","name":"fixture","scope":"system"},"installed_version":"1"}]}],
        "leftovers":[{"manager":"apt","native_name":"old-fixture","path":"/etc/old.conf","size_bytes":4}],
        "data_note":"Unknown data remains unknown."}});
    let output = human(&audited, 100, false);
    assert!(output.contains("1 app installed more than once"));
    assert!(output.contains("1 leftover file from removed packages"));
    let empty = human(
        &json!({"audit":{"groups":[],"leftovers":[],"data_note":"Note."}}),
        100,
        false,
    );
    assert!(empty.contains("No apps installed more than once."));
    assert!(empty.contains("No leftover files from removed packages."));
    assert!(output.contains("/etc/old.conf"));
    assert!(output.contains("Unknown data remains unknown."));
    // Several rows, and rows with parts missing, still render.
    let many = human(
        &json!({"audit":{"groups":[{"key":"one"},{"key":"two","copies":[]}],
            "leftovers":[{"path":"/etc/a"},{"path":"/etc/b"}],"data_note":"Note."}}),
        100,
        false,
    );
    assert!(many.contains("2 apps installed more than once"), "{many}");
    assert!(
        many.contains("\none\n") && many.contains("\ntwo\n"),
        "{many}"
    );
    assert!(
        many.contains("2 leftover files from removed packages"),
        "{many}"
    );
    let bare = human(&json!({"audit":{"data_note":"Only the note."}}), 100, false);
    assert_eq!(bare.trim(), "Only the note.");
    let sparse = human(
        &json!({"inspection":{"command":"tool","ownership_note":"Note.","candidates":[
            {"path":"/first/tool","state":"broken_link"},
            {"path":"/second/tool","state":"executable","owners":[
                {"manager":"","native_name":"","state":"unknown"}]}]}}),
        100,
        false,
    );
    assert!(sparse.contains("/first/tool"), "{sparse}");
    assert!(sparse.contains("/second/tool"), "{sparse}");
    let no_candidates = human(
        &json!({"inspection":{"command":"tool","ownership_note":"Nothing found."}}),
        100,
        false,
    );
    assert!(
        no_candidates.trim_end().ends_with("Nothing found."),
        "{no_candidates}"
    );
}
#[test]
fn cleanup_plans_and_failures_are_concise_and_actionable() {
    assert_eq!(
        operation(&Operation::Clean(pkgdeck_core::package::CleanupId {
            backend: "apt".into(),
            key: "autoremove".into(),
        })),
        "Clean up autoremove  APT"
    );
    assert_eq!(
        operation(&Operation::UpgradeAll {
            backend: "homebrew".into(),
        }),
        "Update all Homebrew packages"
    );
    let plans = json!({
        "items": [{
            "id": {"backend": "apt", "key": "autoremove"},
            "title": "Unused dependencies",
            "summary": "One package",
            "kind": "orphan_dependencies",
            "bytes": 4_200_000
        }, {
            "id": {"backend": "docker", "key": "unused-volumes"},
            "title": "Unused volumes",
            "summary": "Data",
            "kind": "data",
            "bytes": 9_000_000_000u64
        }, {
            "id": {"backend": "apt", "key": "clean"},
            "title": "Old downloads",
            "summary": "Cache",
            "kind": "package_cache"
        }],
        "failures": [
            {"backend": "snap", "error": {"unsupported": {"capability": "clean"}}},
            {"backend": "homebrew", "error": "synthetic failure"}
        ]
    });
    let output = human(&plans, 100, false);
    assert!(output.contains("apt:autoremove"));
    assert!(output.contains("Unused dependencies"));
    assert!(output.contains("4.2 MB"));
    assert!(output.contains("9.0 GB"));
    assert!(
        output.contains("`pkd clean --all` frees about 4.2 MB."),
        "{output}"
    );
    assert!(output.contains("pkd clean --all"));
    assert!(output.contains("No cleanup tasks in: Snap"));
    assert!(output.contains("Homebrew: synthetic failure"));

    let empty = human(&json!({"items": [], "failures": []}), 80, false);
    assert!(empty.contains("Nothing to clean"));
    let unknown = human(
        &json!({"items": [{"id": {"backend": "apt", "key": "clean"}, "title": "Old downloads", "kind": "package_cache"}], "failures": []}),
        80,
        false,
    );
    assert!(!unknown.contains("frees about"));
}
#[test]
fn package_table_shows_the_installed_version_when_present() {
    let output = human(
        &json!({"packages":[
            {"id":{"name":"installed","backend":"apt"},"installed_version":"1.2.3","candidate_version":"9.9.9"},
            {"id":{"name":"available","backend":"apt"},"candidate_version":"4.5.6"}
        ]}),
        100,
        false,
    );
    assert!(output.contains("1.2.3"));
    assert!(output.contains("4.5.6"));
    assert!(!output.contains("9.9.9"));
}
#[test]
fn every_change_kind_has_a_title_progress_and_context() {
    let id = |backend: &str, arch: &str, scope: Scope| PackageId {
        backend: backend.into(),
        name: "tool".into(),
        architecture: arch.into(),
        scope,
        remote: None,
        reference: None,
    };
    let cases = [
        (
            Operation::Install(id("apt", "i386", Scope::System)),
            "Install tool",
            "Installing tool",
            "APT, i386",
        ),
        (
            Operation::Remove(id("flatpak", "x86_64", Scope::System)),
            "Remove tool",
            "Removing tool",
            "Flatpak, system",
        ),
        (
            Operation::Upgrade(id("npm", "all", Scope::User { uid: 1 })),
            "Update tool",
            "Updating tool",
            "npm, user",
        ),
        (
            Operation::Refresh {
                backend: "apt".into(),
            },
            "Refresh APT",
            "Refreshing APT",
            "",
        ),
        (
            Operation::UpgradeAll {
                backend: "snap".into(),
            },
            "Update all Snap packages",
            "Updating all Snap packages",
            "",
        ),
        (
            Operation::Clean(pkgdeck_core::package::CleanupId {
                backend: "apt".into(),
                key: "clean".into(),
            }),
            "Clean up clean",
            "Cleaning up clean",
            "APT",
        ),
    ];
    let operations: Vec<_> = cases.iter().map(|case| case.0.clone()).collect();
    for (operation, title, progress, context) in &cases {
        assert_eq!(operation_title(operation), *title);
        assert_eq!(operation_progress(operation), *progress);
        assert_eq!(operation_context(operation), *context);
    }
    // An App Store app is named for people, not by its App Store ID.
    let mut app = id("mas", "unknown", Scope::System);
    app.name = "iMovie".into();
    app.reference = Some("408981434".into());
    assert_eq!(operation_title(&Operation::Upgrade(app)), "Update iMovie");
    let notes = [(operations[4].clone(), "Update (1): snapd\n".to_string())];
    for color in [false, true] {
        let review = plan(&operations, &notes, color);
        assert!(review.contains("6 changes"), "{review}");
        assert!(review.contains("Update (1): snapd"), "{review}");
        assert!(plan(&operations[..1], &[], color).contains("1 change"));
        let done = result_line(&operations[0], None, false, false, color);
        assert!(done.contains("Install tool"));
        let failed = result_line(&operations[1], Some("busy"), false, true, color);
        assert!(failed.contains("busy") && failed.contains("after you cancelled"));
        assert!(failed.contains("✗"), "{failed}");
        // Left alone isn't failed: a dash, not a cross.
        let skipped = result_line(&operations[1], Some("A build uses it."), true, false, color);
        assert!(
            skipped.contains("–") && !skipped.contains("✗") && skipped.contains("A build uses it."),
            "{skipped}"
        );
    }
}
#[test]
fn errors_read_as_plain_language_with_next_steps() {
    let failed = |code: Option<i64>, stderr: &str| json!({"Execution": {"Failed": {"code": code, "stderr": stderr}}});
    for (error, expected) in [
        (json!("Cancelled"), "Cancelled."),
        (json!("NotFound"), "Use `pkd search`"),
        (json!("Other"), "Other"),
        (
            json!({"Execution": "AuthorizationCancelled"}),
            "was cancelled",
        ),
        (
            json!({"Execution": "LockBusy"}),
            "Another package manager is running",
        ),
        (json!({"Execution": "Interrupted"}), "was interrupted"),
        (
            json!({"Execution": {"Unreachable": "opening http://mirror: Connection refused."}}),
            "couldn't be reached, so nothing was changed: opening http://mirror: Connection refused. Try again",
        ),
        (json!({"Execution": "TimedOut"}), "took too long"),
        (json!({"Execution": "Cancelled"}), "Cancelled."),
        (json!({"Execution": "RunsAsRoot"}), "runs as root"),
        (json!({"Execution": {"Invalid": "bad input"}}), "bad input"),
        (json!({"Execution": {"Io": "broken pipe"}}), "broken pipe"),
        (
            failed(Some(100), "E: one\n\nE: two\n"),
            "The package manager exited with code 100: E: one",
        ),
        (failed(None, ""), "The package manager was stopped."),
        (json!({"Execution": {"Unknown": 1}}), "Unknown"),
        (
            json!({"Unavailable": {"backend": "dnf", "reason": "not found"}}),
            "PkgDeck couldn't use DNF: not found",
        ),
        (
            json!({"InvalidResponse": {"backend": "apt", "reason": "odd"}}),
            "APT: odd",
        ),
        (
            json!({"Refused": {"backend": "apt", "refusal": "PlanChanged"}}),
            "The planned changes are different now. Review them again.",
        ),
        (
            json!({"Refused": {"backend": "appimage", "refusal": {"Explained": "Nothing was changed."}}}),
            "Nothing was changed.",
        ),
        (
            json!({"Refused": {"backend": "apt", "refusal": "Unknown"}}),
            "Refused: backend: apt; refusal: Unknown",
        ),
        (
            json!({"Incomplete": [{"backend": "apt", "error": {"Execution": "TimedOut"}}]}),
            "Some sources didn't answer, so nothing was changed. APT: The package manager took too long to answer. Try again, or leave them out with --from.",
        ),
        (json!({"Ambiguous": [{}, {}]}), "2 packages have this name"),
        (json!({"UnknownBackend": "x"}), "UnknownBackend: x"),
        (json!(7), "7"),
    ] {
        let text = error_text(&error);
        assert!(text.contains(expected), "{error} -> {text}");
    }
    for (capability, verb) in [
        ("search", "search"),
        ("details", "show package details"),
        ("installed", "list installed packages"),
        ("install", "install packages"),
        ("remove", "remove packages"),
        ("upgrade", "update packages"),
        ("clean", "clean up"),
        ("other", "other"),
    ] {
        assert_eq!(capability_verb(capability), verb);
    }
    assert_eq!(error_message(&EngineError::Cancelled), "Cancelled.");
    assert_eq!(failure_text(&json!("plain")), "plain");
    assert_eq!(error_text(&json!({})), "");
    assert_eq!(
        error_text(&json!({"Execution": "TimedOut", "source": "fixture"})),
        "Execution: TimedOut; source: fixture"
    );
}
#[test]
fn release_wait_says_what_it_does() {
    let text = |wait: Value| human(&json!({"release_wait": wait}), 100, false);
    assert!(text(json!({"enabled": false, "hours": 24, "skipped": []})).contains("don't wait"));
    assert_eq!(
        text(json!({"enabled": true, "hours": 24, "skipped": []})),
        "New releases wait 1 day. System sources never wait."
    );
    assert_eq!(
        text(json!({"enabled": true, "hours": 12, "skipped": ["npm"]})),
        "New releases wait 12 hours. System sources never wait.\nThese don't wait: npm."
    );
}

#[test]
fn what_waits_is_noted_after_a_refresh_and_an_upgrade() {
    let package = json!({"id": {"name": "tool", "backend": "npm"}, "display_name": "tool",
        "installed_version": "1", "candidate_version": "2"});
    let refreshed = |updates: Vec<Value>, waiting: Vec<Value>| {
        operations_summary(
            &json!({"operations": [], "updates": updates, "waiting": waiting, "failures": []}),
            false,
        )
    };
    // Nothing ready isn't "up to date" while something waits.
    let only = refreshed(vec![], vec![package.clone()]);
    assert!(!only.contains("up to date"), "{only}");
    assert!(only.contains("1 new release is still waiting"), "{only}");
    let both = refreshed(
        vec![package.clone()],
        vec![package.clone(), package.clone()],
    );
    assert!(both.contains("1 update available"), "{both}");
    assert!(both.contains("2 new releases are still waiting"), "{both}");
    let none = refreshed(vec![], vec![]);
    assert!(
        none.contains("up to date") && !none.contains("waiting"),
        "{none}"
    );

    let upgraded = operations_summary(&json!({"operations": [], "waiting": 2}), false);
    assert!(
        upgraded.contains("2 new releases are still waiting"),
        "{upgraded}"
    );
}

#[test]
fn refresh_text_reports_apt_updates_kept_back() {
    let package = json!({"id": {"name": "powerdevil", "backend": "apt"}});
    for (packages, expected) in [
        (vec![package.clone()], "APT kept back 1 update."),
        (vec![package.clone(), package], "APT kept back 2 updates."),
    ] {
        let result = operations_summary(
            &json!({"operations": [], "updates": [], "kept_back": packages, "failures": []}),
            false,
        );
        assert_eq!(result, expected);
    }
    let mixed = operations_summary(
        &json!({"operations": [], "updates": [{}], "kept_back": [{}], "failures": []}),
        false,
    );
    assert!(mixed.ends_with("\nAPT kept back 1 update."), "{mixed}");
    let no_holdbacks = operations_summary(
        &json!({"operations": [], "updates": [], "kept_back": [], "failures": []}),
        false,
    );
    assert_eq!(no_holdbacks, "Everything is up to date.");
}

#[test]
fn refresh_puts_waiting_releases_on_their_own_line_without_a_blank_first_line() {
    let waiting = json!([{"id": {"backend": "cargo", "name": "tool"}}]);
    let only_waiting = operations_summary(
        &json!({"operations": [], "updates": [], "waiting": &waiting, "failures": []}),
        false,
    );
    assert_eq!(only_waiting.lines().count(), 1);
    assert!(only_waiting.starts_with("1 new release is still waiting."));

    let with_update = operations_summary(
        &json!({
            "operations": [],
            "waiting": waiting,
            "updates": [{
                "id": {"backend": "apt", "name": "editor"},
                "installed_version": "1.0",
                "candidate_version": "2.0"
            }],
            "kept_back": [{"id": {"backend": "apt", "name": "runtime"}}],
            "failures": []
        }),
        false,
    );
    let lines: Vec<_> = with_update.lines().collect();
    assert!(lines[0].starts_with("1 update available:"));
    assert!(lines[1].contains("editor"));
    assert!(lines[3].starts_with("1 new release is still waiting."));
    assert_eq!(lines[4], "APT kept back 1 update.");
}

#[test]
fn scopes_updates_unavailable_sources_and_source_errors_render() {
    let packages = json!({"packages": [
        {"id": {"name": "org.example.App", "backend": "flatpak", "scope": {"user": {"uid": 1}}},
         "installed_version": "1", "candidate_version": "2", "update": "available"},
        {"id": {"name": "org.example.App", "backend": "flatpak", "scope": "system"},
         "installed_version": "1"}
    ]});
    let output = human(&packages, 120, true);
    assert!(output.contains("flatpak (user)") && output.contains("flatpak (system)"));
    assert!(output.contains("1 → 2"));
    let rebuilt = json!({"packages": [
        {"id": {"name": "org.example.App", "backend": "flatpak", "scope": "system"},
         "installed_version": "2.1.0", "candidate_version": "2.1.0", "update": "available"}
    ]});
    let output = human(&rebuilt, 120, true);
    assert!(output.contains("2.1.0 (new build)"), "{output}");
    assert!(!output.contains("2.1.0 → 2.1.0"), "{output}");
    // An empty version is unknown, never a blank column.
    let blank = json!({"packages": [
        {"id": {"name": "blank", "backend": "apt", "scope": "system"},
         "installed_version": "", "candidate_version": "", "update": "current"}
    ]});
    let output = human(&blank, 120, false);
    assert!(output.contains("Unknown"), "{output}");
    let sources = json!({"sources": [
        {"backend": "apt", "availability": {"Ok": "available"}, "capabilities": ["search"]},
        {"backend": "dnf", "availability": {"Ok": {"unavailable": "not installed"}}, "capabilities": []}
    ]});
    let output = human(&sources, 120, true);
    assert!(output.contains("not installed"), "{output}");
    let repositories = json!({"repositories": [], "errors": ["Synthetic error"]});
    assert!(human(&repositories, 120, false).contains("! Synthetic error"));
    // The system error code and parts of PkgDeck stay out of the words.
    let repositories =
        json!({"repositories": [], "errors": ["APT: Permission denied (os error 13)"]});
    let shown = human(&repositories, 120, false);
    assert!(
        shown.contains("! APT: Permission denied\n") || shown.ends_with("! APT: Permission denied"),
        "{shown}"
    );
    assert_eq!(
        error_text(&json!({"Execution": {"Io": "No such file or directory (os error 2)"}})),
        "No such file or directory"
    );
    assert_eq!(
        error_text(
            &json!({"InvalidResponse": {"backend": "repositories", "reason": "invalid repository name"}})
        ),
        "invalid repository name"
    );
    assert_eq!(
        error_text(&json!({"InvalidResponse": {"backend": "flatpak", "reason": "bad row"}})),
        "Flatpak: bad row"
    );
    let details =
        json!({"package": {"id": {"name": "tool", "backend": "apt"}, "update": "available"}});
    assert!(human(&details, 80, true).contains("available"));
    let inspection = json!({"inspection": {"command": "tool", "candidates": []},
        "failures": [{"backend": "dnf", "error": {"Execution": "TimedOut"}}]});
    assert!(human(&inspection, 80, false).contains("! DNF: The package manager took too long"));
    assert_eq!(error_text(&json!({"Execution": "Disabled"})), "Disabled");
}
#[test]
fn plain_wording_display_names_and_narrow_layouts() {
    // Ownership records read as sentences in every state.
    let candidate = json!({"path": "/usr/games/cowsay"});
    let owner = |state: &str, path: &str| json!({"manager": "apt", "native_name": "cowsay", "state": state, "path": path});
    for (owner, expected) in [
        (
            owner("known", "/usr/games/cowsay"),
            "Installed by cowsay (APT)",
        ),
        (
            owner("known", "/usr/share/cowsay"),
            "Installed by cowsay (APT) as /usr/share/cowsay",
        ),
        (
            owner("ambiguous", "/usr/games/cowsay"),
            "Installed by cowsay (APT), which matches several installed packages:",
        ),
        (
            owner("unmatched", "/usr/games/cowsay"),
            "APT lists /usr/games/cowsay under cowsay, but cowsay isn't in the installed list",
        ),
        (
            owner("unknown", "/usr/games/cowsay"),
            "No package manager claims /usr/games/cowsay",
        ),
    ] {
        assert_eq!(owner_line(&owner, &candidate), expected);
    }
    // Display names lead; the id follows when it differs.
    let named = |backend: &str, display: &str| json!({"id": {"name": "org.example.App", "backend": backend}, "display_name": display});
    assert_eq!(
        package_name(&named("flatpak", "Example")),
        ("Example (org.example.App)".into(), true)
    );
    assert_eq!(
        package_name(&named("fwupd", "System Firmware")),
        ("System Firmware".into(), false)
    );
    assert_eq!(
        package_name(&named("flatpak", " ")),
        ("org.example.App".into(), false)
    );
    // Info: the display name, plain states and the new version.
    let details = json!({"package": {"id": {"name": "org.example.App", "backend": "flatpak",
        "scope": {"user": {"uid": 1000}}}, "display_name": "Example", "installed_version": "1",
        "candidate_version": "2", "update": "available"}});
    let output = human(&details, 80, false);
    for expected in [
        "Example (org.example.App)",
        "Source  Flatpak",
        "Scope  user",
        "Update  available (2)",
    ] {
        assert!(output.contains(expected), "{output}");
    }
    let current = json!({"package": {"id": {"name": "tool", "backend": "apt", "scope": "system"},
        "installed_version": "1", "update": "current"}});
    let output = human(&current, 80, true);
    assert!(
        output.contains("up to date") && output.contains("system"),
        "{output}"
    );
    assert_eq!(
        scope_text(&json!({"environment": {"path": "/opt/tools"}})),
        "environment /opt/tools"
    );
    // Narrow tables abbreviate Flatpak scopes; the legend lists only
    // states that appear.
    let packages = json!({"packages": [
        {"id": {"name": "org.example.App", "backend": "flatpak", "scope": "system"},
         "display_name": "Example", "installed_version": "1"},
        {"id": {"name": "org.example.App", "backend": "flatpak", "scope": {"user": {"uid": 1}}},
         "installed_version": "1", "candidate_version": "2", "update": "available"}
    ]});
    let narrow = human(&packages, 30, false);
    assert!(narrow.contains("flatpak·sys"), "{narrow}");
    assert!(narrow.contains("flatpak·user"), "{narrow}");
    assert!(
        narrow.contains("● installed   ↑ update available"),
        "{narrow}"
    );
    assert!(!narrow.contains("not installed"), "{narrow}");
    let colored = human(&packages, 120, true);
    assert!(colored.contains("flatpak (system)"), "{colored}");
    assert!(colored.contains("Example"), "{colored}");
    // Sources: a failed check says why, and narrow terminals keep the
    // details on an indented line.
    let sources = json!({"sources": [
        {"backend": "apt", "availability": {"Err": {"Execution": {"Failed": {"code": 100,
            "stderr": "W: noise\nE: The lock is held\n"}}}}, "capabilities": []},
        {"backend": "dnf", "availability": {"Err": {"Execution": {"Failed": {"code": 1,
            "stderr": ""}}}}, "capabilities": []},
        {"backend": "snap", "availability": {"Err": {"Execution": "TimedOut"}}, "capabilities": []},
        {"backend": "npm", "availability": {"Ok": "available"},
         "capabilities": ["search", "details", "installed", "install", "remove", "upgrade"]}
    ]});
    let wide = human(&sources, 120, false);
    for expected in [
        "failed",
        "Couldn't run APT: E: The lock is held",
        "Couldn't run DNF: it exited with code 1.",
        "Couldn't check Snap: The package manager took too long",
    ] {
        assert!(wide.contains(expected), "{wide}");
    }
    let narrow = human(&sources, 40, false);
    assert!(narrow.contains("\n    Couldn't run APT:"), "{narrow}");
    assert!(narrow.lines().all(|line| line.width() <= 40), "{narrow}");
    assert!(narrow.contains("upgrade"), "{narrow}");
    // Words wrap at the width; a word that can't fit is cut to it.
    assert_eq!(wrap("one two three", 8), ["one two", "three"]);
    assert_eq!(wrap("abcdefghij xy", 5), ["abcd…", "xy"]);
    assert!(wrap("   ", 5).is_empty());
    // The text presentation selector makes the watch one column wide.
    // A word that already fits must not be clipped at its first codepoint.
    let text_watch = "abcdefg⌚\u{fe0e}";
    assert_eq!(text_watch.width(), 8);
    assert_eq!(wrap(&format!("x {text_watch}"), 8), ["x", text_watch]);
    // A short form replaces the long one only when the long one can't fit.
    let both = with_short("flatpak (system)", "flatpak·sys");
    assert_eq!(cell(&both, 20).trim_end(), "flatpak (system)");
    assert_eq!(cell(&both, 12).trim_end(), "flatpak·sys");
    assert_eq!(long_text(&both), "flatpak (system)");
    // Failures name the source once, with how the command ended.
    let failed = |code: Value, signal: Value, stderr: &str| {
        json!({"backend": "apt", "error": {"Execution": {"Failed": {"code": code,
            "signal": signal, "stderr": stderr}}}})
    };
    assert_eq!(
        failure_text(&failed(
            json!(100),
            Value::Null,
            "E: Unable to locate package x\n"
        )),
        "APT exited with code 100: E: Unable to locate package x"
    );
    assert_eq!(
        failure_text(&failed(Value::Null, json!(9), "")),
        "APT was stopped by signal 9."
    );
    // Named rows keep their color on the name and dim the id.
    assert_eq!(with_dim_id(Paint(false), "plain", Paint::bold), "plain");
    let updates = json!({"packages": [{"id": {"name": "org.example.App", "backend": "flatpak"},
        "display_name": "Example", "installed_version": "1", "candidate_version": "2",
        "update": "available"}]});
    let colored = human(&updates, 120, true);
    assert!(
        colored.contains("\x1b[36m↑ Example\x1b[0m\x1b[2m (org.example.App)"),
        "{colored:?}"
    );
    assert_eq!(scope_text(&json!("other")), "other");
    // Removing everything from a source names it plainly.
    assert_eq!(everything_from("apt"), "all APT packages");
    assert_eq!(everything_from("docker"), "all Docker images");
    assert_eq!(everything_from("fwupd"), "all firmware");
}
#[test]
fn sources_list_usable_ones_first_and_errors_name_their_source_once() {
    let sources = json!({"sources": [
        {"backend": "bun", "availability": {"Ok": {"unavailable": "Bun not found"}}, "capabilities": []},
        {"backend": "apt", "availability": {"Ok": "available"}, "capabilities": ["search"]}
    ]});
    let output = human(&sources, 120, false);
    assert!(
        output.find("apt").unwrap() < output.find("bun").unwrap(),
        "{output}"
    );
    let status = human(&sources, 120, true);
    assert!(status.contains("\x1b[32mavailable\x1b[0m"), "{status:?}");
    assert!(!status.contains("\x1b[32munavailable\x1b[0m"), "{status:?}");
    let failure = json!({"backend": "flatpak", "error": {"InvalidResponse": {"backend": "flatpak", "reason": "bad"}}});
    assert_eq!(failure_text(&failure), "Flatpak: bad");
    let failure = json!({"backend": "dnf", "error": {"Unavailable": {"backend": "dnf", "reason": "missing"}}});
    assert_eq!(failure_text(&failure), "PkgDeck couldn't use DNF: missing");
    let repositories = json!({"repositories": [
        {"title": "Flathub", "backend": "flatpak", "scope": {"user": {"uid": 1000}}, "enabled": true, "url": "https://dl.flathub.org/repo/"}
    ]});
    let output = human(&repositories, 120, false);
    assert!(
        output.contains("user") && !output.contains("uid"),
        "{output}"
    );
}
#[test]
fn batch_summaries_count_what_happened() {
    let op =
        |result: Value| json!({"operation": {"refresh": {"backend": "apt"}}, "result": result});
    let install = |result: Value| json!({"operation": {"install": {"name": "tool", "backend": "apt", "architecture": "all", "scope": "system"}}, "result": result});
    let skip = || {
        let mut item = install(json!({"Err": "Building"}));
        item["skipped"] = json!(true);
        item
    };
    for (operations, expected) in [
        (vec![], "Nothing to do"),
        (
            vec![install(json!({"Ok": {}})), install(json!({"Ok": {}}))],
            "Done. 2 changes applied.",
        ),
        (vec![install(json!({"Err": "x"}))], "The change failed."),
        (
            vec![install(json!({"Err": "x"})), install(json!({"Err": "y"}))],
            "All 2 changes failed.",
        ),
        (
            vec![install(json!({"Ok": {}})), install(json!({"Err": "y"}))],
            "1 of 2 changes failed. The rest were applied.",
        ),
        // Skipped changes didn't fail.
        (vec![skip()], "Nothing was changed. The change was skipped."),
        (
            vec![skip(), skip()],
            "Nothing was changed. All 2 changes were skipped.",
        ),
        (
            vec![install(json!({"Ok": {}})), skip()],
            "Done. 1 change applied, 1 skipped.",
        ),
        (
            vec![
                install(json!({"Ok": {}})),
                install(json!({"Ok": {}})),
                skip(),
            ],
            "Done. 2 changes applied, 1 skipped.",
        ),
        (
            vec![install(json!({"Err": "x"})), skip()],
            "1 of 2 changes failed, 1 skipped.",
        ),
        (
            vec![
                install(json!({"Ok": {}})),
                install(json!({"Err": "x"})),
                skip(),
            ],
            "1 of 3 changes failed, 1 skipped. The rest were applied.",
        ),
    ] {
        for color in [false, true] {
            let summary = operations_summary(&json!({"operations": operations}), color);
            assert!(summary.contains(expected), "{summary}");
        }
    }
    // `pkd refresh` ends with the updates it found.
    let id = json!({"name": "tool", "backend": "apt", "architecture": "all", "scope": "system"});
    let failure = json!({"backend": "macos-updates", "error": {"InvalidResponse": {"backend": "macos-updates", "reason": "offline"}}});
    for (data, expected) in [
        (
            json!({"operations": [op(json!({"Ok": {}}))], "updates": [], "failures": []}),
            "Everything is up to date.",
        ),
        (
            json!({"operations": [op(json!({"Err": "x"}))], "updates": [], "failures": []}),
            "No updates found in the sources that answered.",
        ),
        (
            json!({"operations": [], "updates": [], "failures": [failure]}),
            "! macOS Updates: offline",
        ),
        (
            json!({"operations": [], "updates": [
                {"id": id, "installed_version": "1.0", "candidate_version": "2.0"},
                {"id": id, "display_name": "Tool", "installed_version": "1.0", "candidate_version": null}
            ], "failures": []}),
            "2 updates available:\n  ↑ tool  APT  1.0 → 2.0\n  ↑ Tool (tool)  APT  1.0\nRun `pkd upgrade` to install them.",
        ),
        // The source rebuilt the same version, as Flathub does.
        (
            json!({"operations": [], "updates": [
                {"id": id, "installed_version": "2.1.0", "candidate_version": "2.1.0"}
            ], "failures": []}),
            "1 update available:\n  ↑ tool  APT  2.1.0 (new build)\n",
        ),
        // An empty version is unknown, never " (new build)" or "1.0 → ".
        (
            json!({"operations": [], "updates": [
                {"id": id, "installed_version": "", "candidate_version": ""},
                {"id": id, "installed_version": "1.0", "candidate_version": ""},
                {"id": id, "installed_version": "", "candidate_version": "2.0"}
            ], "failures": []}),
            "3 updates available:\n  ↑ tool  APT  Unknown\n  ↑ tool  APT  1.0\n  ↑ tool  APT  2.0\n",
        ),
        (
            json!({"operations": [], "updates": [{"id": id, "installed_version": "1.0"}], "failures": []}),
            "1 update available:",
        ),
        (
            json!({"operations": [], "updates": [{"id": id, "installed_version": ""}], "failures": []}),
            "1 update available:\n  ↑ tool  APT  Unknown\n",
        ),
    ] {
        let text = human(&data, 80, false);
        assert!(text.contains(expected), "{text}");
        assert!(!operations_summary(&data, true).is_empty());
    }
    // `pkd update` shows its refresh before the upgrade, and sources it
    // couldn't check after the summary.
    let updated = json!({
        "refresh": {"operations": [op(json!({"Ok": {}}))], "failures": [failure]},
        "operations": [install(json!({"Ok": {}}))]
    });
    let text = human(&updated, 80, false);
    assert!(
        text.starts_with("✓ Refresh APT\n✓ Install tool")
            && text.ends_with("Done. 1 change applied.\n! macOS Updates: offline"),
        "{text}"
    );
    let only_install = human(
        &json!({"operations": [install(json!({"Ok": {}}))]}),
        80,
        false,
    );
    assert!(
        only_install.ends_with("\n\nDone. 1 change applied."),
        "{only_install}"
    );
    // A skipped change's line has a dash and its reason, not a cross.
    let text = human(&json!({"operations": [skip()]}), 80, false);
    assert!(
        text.starts_with("– Install tool  APT\n  Building\n") && !text.contains("✗"),
        "{text}"
    );
}
#[test]
fn details_failures_and_operations_are_readable() {
    let id =
        json!({"name":"synthetic", "backend":"fixture", "architecture":"all", "scope":"system"});
    assert!(human(
        &json!({"package":{"id":id}, "description":"Test", "dependencies":["library"]}),
        80,
        false
    )
    .contains("Dependencies  library"));
    let uninstalled = human(
        &json!({"package":{"id":{"name":"synthetic","backend":"fixture","architecture":"all","scope":"system"},"installed_version":null}}),
        80,
        false,
    );
    assert!(uninstalled.contains("Installed  no"));
    let installed = human(
        &json!({"package":{"id":{"name":"synthetic","backend":"fixture","architecture":"all","scope":"system"},"installed_version":"1.0"}}),
        80,
        false,
    );
    assert!(installed.contains("Installed  1.0"));
    // A rebuild of the same version says so once, not 2.1.0 twice.
    let rebuilt = human(
        &json!({"package":{"id":id,"installed_version":"2.1.0","candidate_version":"2.1.0","update":"available"}}),
        80,
        false,
    );
    assert!(
        rebuilt.contains(
            "Installed  2.1.0\n   Available  new build\n      Update  available (new build)"
        ),
        "{rebuilt}"
    );
    // APT reports an up-to-date package's version twice: no new build.
    let current = human(
        &json!({"package":{"id":id,"installed_version":"1.0","candidate_version":"1.0","update":"current"}}),
        80,
        false,
    );
    assert!(
        current.contains("Installed  1.0\n   Available  1.0\n      Update  up to date"),
        "{current}"
    );
    // An empty version is unknown: installed, with no version to show.
    let unknown = human(
        &json!({"package":{"id":id,"installed_version":"","candidate_version":"","update":"available"}}),
        80,
        false,
    );
    assert!(
        unknown.contains("Installed  yes\n      Update  available"),
        "{unknown}"
    );
    // An app's own folder, and how much it takes, like its page in the app.
    let data = json!({"package":{"id":id,"installed_version":"1.0"},"data":{"folder":"/home/user/.var/app/synthetic","shown":"~/.var/app/synthetic","bytes":49152}});
    let shown = human(&data, 80, false);
    let row = format!(
        "        Data  ~/.var/app/synthetic ({})",
        pkgdeck_core::disk::size(49152)
    );
    assert!(shown.contains(&row), "{shown}");
    assert!(!installed.contains("Data"));
    assert!(human(&json!({"sources":[{"backend":"fixture","availability":{"Ok":"available"},"capabilities":["search"]}]}), 100, false).contains("available"));
    assert!(human(
        &json!({"packages":[],"failures":[{"backend":"fixture","error":"offline"}]}),
        80,
        false
    )
    .contains("fixture: offline"));
    let ops = json!({"operations":[{"operation":{"install":id},"result":{"Ok":{"cancellation_deferred":true}}},{"operation":{"remove":id},"result":{"Err":"denied"}},{"operation":{"upgrade":id},"result":{"Ok":{}}},{"operation":{"refresh":{"backend":"fixture"}},"result":{"Ok":{}}}]});
    let output = human(&ops, 80, false);
    for expected in [
        "✓ Install synthetic  fixture",
        "✗ Remove synthetic",
        "  denied",
        "✓ Update synthetic",
        "✓ Refresh fixture",
        "after you cancelled",
        "1 of 4 changes failed",
    ] {
        assert!(output.contains(expected), "{output}");
    }
    let denied = json!({"operations":[{"operation":{"upgrade_all":{"backend":"apt"}},"result":{"Err":{"Execution":"AuthorizationDenied"}}}]});
    let output = human(&denied, 80, false);
    assert!(output.contains("✗ Update all APT packages"), "{output}");
    assert!(
        output.contains("Administrator access was denied"),
        "{output}"
    );
    assert!(output.contains("The change failed."), "{output}");
    assert_eq!(
        error_text(&json!({"Unsupported":{"backend":"npm","capability":"refresh"}})),
        "npm can't refresh package lists."
    );
    assert!(human(&json!({"operations":[]}), 80, false).contains("Nothing to do"));
    assert!(human(&json!({"error":"declined"}), 80, false).contains("✗ declined"));
    assert!(human(&json!({"message":"Retry", "error":1}), 80, false).contains("Retry"));
    assert_eq!(value(&json!(2)), "2");
}
