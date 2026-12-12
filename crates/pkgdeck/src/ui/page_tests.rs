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
