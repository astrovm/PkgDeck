//! Page decisions independent of GPUI. The window tests cover event delivery.

use super::*;
use crate::model::{AppData, AppFile, LaunchSettings};
use serde_json::json;

fn package(source: &str) -> Row {
    serde_json::from_value(json!({
        "kind": "package", "name": "fixture", "source": source, "installed": "1.0"
    }))
    .expect("fixture package")
}

const SELECTED: Origin<'static> = Origin::Selected {
    raw: 7,
    merged: false,
};

#[test]
fn installed_flatpak_files_can_launch_and_replace_the_existing_copy() {
    let row = package("flatpak");
    for action in ["Update", "Reinstall", "Downgrade"] {
        let data = Details {
            launchable: true,
            action: action.into(),
            ..Default::default()
        };
        assert_eq!(
            actions(
                &row,
                Origin::Opened(&data),
                Page::Installed,
                &[],
                false,
                false
            ),
            [
                PageAction::Launch {
                    temporary: false,
                    primary: false
                },
                PageAction::Opened(action)
            ]
        );
    }
}

#[test]
fn opened_appimage_never_uses_the_selected_rows_settings_or_manage_action() {
    let mut row = package("appimage");
    row.adopt_with = Some("appimage".into());
    let data = Details {
        action: "Manage".into(),
        ..Default::default()
    };
    let opened = Origin::Opened(&data);
    assert_eq!(SELECTED.appimage(&row), Some(7));
    assert_eq!(opened.appimage(&row), None);
    assert_eq!(
        actions(&row, opened, Page::Installed, &[], false, true),
        [PageAction::Launch {
            temporary: false,
            primary: true
        }]
    );
    assert_eq!(
        actions(&row, SELECTED, Page::Installed, &[], true, false),
        [
            PageAction::Launch {
                temporary: false,
                primary: true
            },
            PageAction::Main(Action::Remove),
            PageAction::Manage
        ]
    );
    row.installed = None;
    assert_eq!(SELECTED.appimage(&row), None);
    let data = Details {
        runnable: true,
        action: "Install".into(),
        ..Default::default()
    };
    assert_eq!(
        actions(
            &row,
            Origin::Opened(&data),
            Page::Installed,
            &[],
            false,
            false
        ),
        [
            PageAction::Launch {
                temporary: true,
                primary: false
            },
            PageAction::Opened("Install")
        ]
    );
}

#[test]
fn updates_appear_once_and_cancel_replaces_the_running_action() {
    let mut row = package("apt");
    row.update = "available".into();
    assert_eq!(
        actions(&row, SELECTED, Page::Installed, &[], false, false),
        [PageAction::Update, PageAction::Main(Action::Remove)]
    );
    assert_eq!(
        actions(&row, SELECTED, Page::Updates, &[], false, false),
        [PageAction::Main(Action::Upgrade)]
    );
    for page in [Page::Installed, Page::Updates] {
        assert_eq!(
            actions(&row, SELECTED, page, &[], false, true),
            [PageAction::Cancel]
        );
    }
    row.update = "kept_back".into();
    assert!(actions(&row, SELECTED, Page::Updates, &[], false, false).is_empty());
}

#[test]
fn flatpak_scopes_follow_the_copy_instead_of_assuming_variant_order() {
    let mut user = package("flatpak");
    user.scope = json!("user");
    let mut system = user.clone();
    system.scope = json!("system");
    let rows = [system, user];
    for variants in [[0, 1], [1, 0]] {
        for system in [false, true] {
            let index = variant_for_scope(&rows, &variants, system).expect("both scopes present");
            let row = &rows[variants[index]];
            assert_eq!(row.is_flatpak_system(), system);
            let origin = Origin::Selected {
                raw: variants[index],
                merged: true,
            };
            assert_eq!(
                actions(row, origin, Page::Installed, &[], false, false).last(),
                Some(&PageAction::Scope(system))
            );
        }
    }
    assert_eq!(variant_for_scope(&rows, &[1, 12], true), None);
    assert_eq!(
        actions(&rows[0], SELECTED, Page::Installed, &[], false, false),
        [PageAction::Main(Action::Remove)]
    );
}

#[test]
fn an_opened_flatpak_chooses_an_installation_only_when_the_controller_offers_it() {
    let row = package("flatpak");
    for (scope, choice) in [("user", Some(false)), ("system", Some(true)), ("", None)] {
        let data = Details {
            flatpak_scope: scope.into(),
            ..Default::default()
        };
        assert_eq!(
            actions(&row, Origin::Opened(&data), Page::Search, &[], false, false),
            choice
                .map(PageAction::Scope)
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn update_status_prioritizes_available_builds_over_source_configuration() {
    let mut row = package("appimage");
    let mut source = UpdateSource {
        github: Some("owner/name".into()),
        editable: true,
        ..Default::default()
    };
    assert_eq!(update_state(&source, &row), "From GitHub, owner/name");
    row.update = "available".into();
    row.candidate = Some("1.0".into());
    assert_eq!(update_state(&source, &row), "New build of 1.0 available");
    row.candidate = Some("2.0".into());
    assert_eq!(update_state(&source, &row), "Update 2.0 available");
    row.update.clear();
    source.github = Some(String::new());
    assert!(update_state(&source, &row).starts_with("No update source yet."));
    source.builtin = true;
    assert_eq!(update_state(&source, &row), "Updates itself");
}

#[test]
fn file_link_data_and_installed_file_facts_are_distinct() {
    let row = package("appimage");
    let mut data = Details {
        location: "https://example.invalid/fixture.flatpakref".into(),
        data: Some(AppData {
            shown: "~/.local/share/fixture".into(),
            size: "1 MB".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    assert_eq!(
        facts(&row, &data, None),
        [
            ("Link", data.location.clone()),
            ("Data", "~/.local/share/fixture (1 MB)".to_owned())
        ]
    );
    data.location = "/tmp/package".into();
    assert_eq!(facts(&row, &data, None)[0], ("File", data.location.clone()));
    let file = AppFile {
        path: "/apps/fixture.AppImage".into(),
        bytes: Some(4096),
        ..Default::default()
    };
    let installed = facts(&row, &data, Some((&file, &UpdateSource::default())));
    assert_eq!(installed[0], ("File", file.path));
    assert_eq!(installed[2], ("Size", model::size(4096)));
}

#[test]
fn partial_details_wait_for_a_description_and_deduplicate_the_list_summary() {
    let mut data = Details {
        more: true,
        ..Default::default()
    };
    assert!(!show_body(&data, false));
    assert!(show_body(&data, true));
    data.description = "Summary".into();
    assert!(show_body(&data, false));
    assert_eq!(
        description_parts(" Summary ", &data.description, false),
        ("", "")
    );
    assert_eq!(
        description_parts(" Summary ", &data.description, true),
        ("", "Summary")
    );
    assert_eq!(
        description_parts("Summary", "Details", false),
        ("Summary", "Details")
    );
}

#[test]
fn folder_links_encode_bytes_and_homepages_only_open_web_urls() {
    assert_eq!(
        folder_url("/home/fixture/My Apps/#café?100%"),
        "file:///home/fixture/My%20Apps/%23caf%C3%A9%3F100%25"
    );
    for prefix in ["https://", "http://"] {
        assert_eq!(
            homepage_label(&format!("{prefix}example.invalid/app/")).as_deref(),
            Some("example.invalid/app ↗")
        );
    }
    for url in ["file:///etc", "javascript:void(0)", "https://", ""] {
        assert_eq!(homepage_label(url), None);
    }
}

#[test]
fn drafts_stay_dirty_until_the_saved_settings_or_identity_change() {
    let mut settings = LaunchSettings {
        arguments: "--one".into(),
        editable: true,
        ..Default::default()
    };
    let mut draft = LaunchDraft::new("first", &settings);
    assert!(!draft.edited());
    draft.arguments.push_str(" --two");
    assert!(draft.edited());
    assert!(draft.current("first", &settings));
    assert!(!draft.current("second", &settings));
    draft.arguments = settings.arguments.clone();
    draft.environment.push(Variable {
        name: "KEY".into(),
        value: "a=\"b\"".into(),
    });
    assert!(draft.edited());
    assert_eq!(
        draft.variables_json(),
        json!([{"name": "KEY", "value": "a=\"b\""}]).to_string()
    );
    settings.environment = draft.environment.clone();
    assert!(!draft.current("first", &settings));
    assert!(!LaunchDraft::new("first", &settings).edited());
}

#[test]
fn inline_confirmation_asks_the_action_once() {
    assert_eq!(review_title(""), "Apply?");
    assert_eq!(review_title("Remove"), "Remove?");
    assert_eq!(review_title("Install?"), "Install?");
}

#[test]
fn cleanup_reviews_keep_the_undo_warning_without_a_changes_array() {
    let mut data = model::Confirmation {
        body: "Cache\n/tmp/example\n\nFinished tasks cannot be undone.".into(),
        summary: "Clean 1 task".into(),
        ..Default::default()
    };
    assert_eq!(review_changes(&data), data.body);
    data.changes = vec!["Install A".into(), "Install B".into()];
    assert_eq!(review_changes(&data), "Install A\nInstall B");
}

#[path = "page_tests/interaction.rs"]
mod interaction;

#[test]
fn opened_launch_priority_depends_on_the_opened_copy_and_its_update() {
    for source in ["apt", "flatpak", "appimage"] {
        for installed in [false, true] {
            for update in [false, true] {
                let mut row = package(source);
                row.installed = installed.then(|| "1.0".into());
                if update {
                    row.update = "available".into();
                }
                assert_eq!(
                    SELECTED.appimage(&row),
                    (source == "appimage" && installed).then_some(7)
                );
                for (launchable, runnable) in [(true, false), (false, true), (false, false)] {
                    for action in ["", "Install"] {
                        let data = Details {
                            launchable,
                            runnable,
                            action: action.into(),
                            ..Default::default()
                        };
                        let origin = Origin::Opened(&data);
                        assert!(origin.opened());
                        assert!(!SELECTED.opened());
                        let mut expected = vec![];
                        match (launchable, source, installed) {
                            (true, _, _) | (_, "appimage", true) => {
                                let replace = source == "flatpak" && action == "Install";
                                expected.push(PageAction::Launch {
                                    temporary: false,
                                    primary: !(update || replace),
                                });
                                if replace {
                                    expected.push(PageAction::Opened("Install"));
                                }
                            }
                            _ => {
                                if runnable {
                                    expected.push(PageAction::Launch {
                                        temporary: true,
                                        primary: false,
                                    });
                                }
                                if action == "Install" {
                                    expected.push(PageAction::Opened("Install"));
                                }
                            }
                        }
                        assert_eq!(
                            actions(&row, origin, Page::Installed, &[], true, true),
                            expected,
                            "{row:?}, {data:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn manage_is_not_duplicated_when_it_is_the_main_action() {
    let mut row = package("macos-apps");
    row.adopt_with = Some("fixture".into());
    let catalog = [Source {
        source: "homebrew-cask".into(),
        available: true,
        ..Default::default()
    }];
    let expected = if cfg!(target_os = "macos") {
        vec![PageAction::Main(Action::Adopt)]
    } else {
        vec![]
    };
    assert_eq!(
        actions(&row, SELECTED, Page::Installed, &catalog, false, false),
        expected
    );
}

#[test]
fn status_and_facts_follow_the_current_copy_and_saved_file_metadata() {
    let mut row = package("appimage");
    let source = UpdateSource {
        builtin: true,
        github: Some("fixture/demo".into()),
        ..Default::default()
    };
    let mut data = Details {
        license: "MIT".into(),
        publisher: "Example Inc.".into(),
        location: "https://example.invalid/demo".into(),
        ..Default::default()
    };
    let mut file = AppFile::default();
    assert_eq!(
        facts(&row, &data, Some((&file, &source))),
        [
            ("Updates", "From GitHub, fixture/demo".into()),
            ("Publisher", data.publisher.clone()),
            ("License", "MIT".into()),
            ("Link", data.location.clone())
        ]
    );
    row.update = "kept_back".into();
    assert_eq!(update_state(&source, &row), "Update kept back by APT");
    row.update = "available".into();
    let until = 4_102_444_800;
    row.waiting_until = Some(until);
    assert_eq!(
        update_state(&source, &row),
        format!("Update available. {}", model::waiting_text(until))
    );
    row.update.clear();
    data = Details::default();
    assert!(facts(&row, &data, Some((&file, &UpdateSource::default()))).is_empty());
    file.modified = Some(1_700_000_000);
    file.bytes = Some(0);
    assert_eq!(
        facts(&row, &data, Some((&file, &UpdateSource::default()))),
        [
            ("Size", model::size(0)),
            ("Updated", model::short_datetime(1_700_000_000))
        ]
    );
}

#[test]
fn review_with_notes_uses_separate_details_and_never_repeats_the_body() {
    let mut review = model::Confirmation::default();
    assert_eq!(review_changes(&review), "");
    review.details = "plan".into();
    assert_eq!(review_changes(&review), "plan");
    review.summary = "short".into();
    assert_eq!(review_changes(&review), "short");
    review.body = "full".into();
    assert_eq!(review_changes(&review), "full");
    review.notes.push("risk".into());
    assert_eq!(review_changes(&review), "plan");
    review.changes = vec!["one".into(), "two".into()];
    assert_eq!(review_changes(&review), "one\ntwo");
    assert_eq!(review_title("Install???"), "Install?");
    assert_eq!(review_title("?"), "Apply?");
}

#[test]
fn drafts_track_saved_arguments_and_ordered_variables_independently() {
    let variables = vec![
        Variable {
            name: "ONE".into(),
            value: "a=b".into(),
        },
        Variable {
            name: "TWO".into(),
            value: "🦀\n\"quoted\"".into(),
        },
    ];
    let settings = LaunchSettings {
        arguments: "--start".into(),
        environment: variables.clone(),
        ..Default::default()
    };
    for change_id in [false, true] {
        for change_args in [false, true] {
            for change_vars in [false, true] {
                let mut other = settings.clone();
                if change_args {
                    other.arguments.clear();
                }
                if change_vars {
                    other.environment.reverse();
                }
                let mut draft = LaunchDraft::new("app", &settings);
                let id = if change_id { "other" } else { "app" };
                assert_eq!(
                    draft.current(id, &other),
                    !(change_id || change_args || change_vars)
                );
                assert_eq!(
                    draft.variables_json(),
                    json!([
                        {"name":"ONE","value":"a=b"}, {"name":"TWO","value":"🦀\n\"quoted\""}
                    ])
                    .to_string()
                );
                draft.arguments = other.arguments;
                draft.environment = other.environment;
                assert_eq!(draft.edited(), change_args || change_vars);
                assert!(draft.current("app", &settings));
            }
        }
    }
}

#[test]
fn folder_links_preserve_only_unreserved_bytes_and_path_separators() {
    for byte in 0..=127u8 {
        let c = char::from(byte);
        let encoded = if c.is_ascii_alphanumeric() || "-._~/".contains(c) {
            c.to_string()
        } else {
            format!("%{byte:02X}")
        };
        assert_eq!(
            folder_url(&format!("/a/{c}/b")),
            format!("file:///a/{encoded}/b")
        );
    }
    assert_eq!(homepage_label("http:////"), None);
    assert_eq!(
        homepage_label("https://host/a?x=1&y=2///").as_deref(),
        Some("host/a?x=1&y=2 ↗")
    );
}
