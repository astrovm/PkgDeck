use super::*;

fn editable() -> App {
    let mut app = appimage();
    app.launch_settings = LaunchSettings {
        editable: true,
        arguments: "--original".into(),
        environment: vec![Variable {
            name: "A".into(),
            value: "first".into(),
        }],
        ..Default::default()
    };
    app.update_source = UpdateSource {
        editable: true,
        github: Some("original/demo".into()),
        ..Default::default()
    };
    app
}

impl Pane {
    fn replace(&mut self, field: &'static str, text: &str) {
        self.click(field);
        self.key("secondary-a");
        self.cx.simulate_input(text);
        self.draw();
        assert_eq!(self.node("TextInput", field)["value"], text);
    }

    #[track_caller]
    fn undo_to(&mut self, field: &'static str, expected: &str) {
        self.click(field);
        self.key("secondary-z");
        assert_eq!(self.node("TextInput", field)["value"], expected, "{field}");
    }

    fn save_enabled(&mut self, description: &str) -> bool {
        let button = self
            .nodes("Button")
            .into_iter()
            .find(|node| node["label"] == "Save" && node["description"] == description)
            .expect("named save button");
        enabled(&button)
    }
}

#[test]
fn removing_a_variable_cannot_undo_its_edits_in_an_identical_row() {
    let mut app = editable();
    app.launch_settings.environment.push(Variable {
        name: "B".into(),
        value: "x".into(),
    });
    let mut pane = Pane::new(app);
    pane.replace("Variable 1 name", "B");
    pane.replace("Variable 1 value", "x");
    // Tab from the value to distinguish the two Remove buttons.
    pane.focus("Remove variable");
    assert_eq!(pane.focused()["description"], "Variable 1");
    pane.activate();
    assert!(!pane.has("TextInput", "Variable 2 value"));
    pane.undo_to("Variable 1 value", "x");
    pane.undo_to("Variable 1 name", "B");

    pane.replace("Variable 1 value", "y");
    pane.undo_to("Variable 1 value", "x");
    pane.key("secondary-shift-z");
    assert_eq!(pane.node("TextInput", "Variable 1 value")["value"], "y");
}

#[test]
fn removing_a_middle_variable_resets_later_slots_and_keeps_unaffected_history() {
    let mut app = editable();
    app.launch_settings.environment.extend([
        Variable::default(),
        Variable::default(),
        Variable {
            name: "LAST".into(),
            value: "x".into(),
        },
    ]);
    let mut pane = Pane::new(app);
    pane.replace("Command line arguments", "a");
    pane.replace("Updates from GitHub", "b");
    pane.replace("Variable 1 name", "C");
    pane.replace("Variable 1 value", "y");
    pane.replace("Variable 3 name", "LAST");
    pane.replace("Variable 3 value", "x");
    pane.click("Variable 2 value");
    pane.focus("Remove variable");
    assert_eq!(pane.focused()["description"], "Variable 2");
    pane.activate();
    pane.undo_to("Variable 3 name", "LAST");
    pane.undo_to("Variable 3 value", "x");
    pane.undo_to("Variable 1 name", "A");
    pane.undo_to("Variable 1 value", "first");
    pane.undo_to("Command line arguments", "--original");
    pane.undo_to("Updates from GitHub", "original/demo");
}

#[test]
fn another_appimage_with_matching_settings_cannot_undo_the_previous_drafts() {
    let mut pane = Pane::new(editable());
    pane.replace("Command line arguments", "--next");
    pane.replace("Variable 1 name", "B");
    pane.replace("Variable 1 value", "x");
    pane.replace("Updates from GitHub", "next/demo");
    pane.change(|app| {
        app.rows[0].name = "next".into();
        let identity = app.rows[0].identity();
        app.selected = Some(identity.clone());
        app.details.package = Some(app.rows[0].clone());
        app.app_info(0, &identity);
        app.launch_settings = LaunchSettings {
            editable: true,
            arguments: "--next".into(),
            environment: vec![Variable {
                name: "B".into(),
                value: "x".into(),
            }],
            ..Default::default()
        };
        app.update_source = UpdateSource {
            editable: true,
            github: Some("next/demo".into()),
            ..Default::default()
        };
    });
    pane.undo_to("Command line arguments", "--next");
    pane.undo_to("Variable 1 name", "B");
    pane.undo_to("Variable 1 value", "x");
    pane.undo_to("Updates from GitHub", "next/demo");
    assert!(!pane.save_enabled("Save launch settings"));
    assert!(!pane.save_enabled("Save update source"));
}

#[test]
fn replacing_the_launch_draft_ends_composition_but_keeps_source_history() {
    use crate::ui::widgets::Field;
    use gpui::EntityInputHandler;

    let mut pane = Pane::new(editable());
    pane.replace("Updates from GitHub", "x");
    pane.click("Command line arguments");
    pane.key("secondary-a");
    let arguments = |pane: &Pane| {
        pane.view
            .read_with(&pane.cx, |view, _| view.inputs[&Field::Arguments].clone())
    };
    arguments(&pane).update_in(&mut pane.cx, |input, window, cx| {
        input.replace_and_mark_text_in_range(None, "漢", None, window, cx);
    });
    pane.draw();
    arguments(&pane).update_in(&mut pane.cx, |input, window, cx| {
        assert_eq!(input.marked_text_range(window, cx), Some(0..1));
    });
    pane.change(|app| app.launch_settings.arguments = "漢".into());
    arguments(&pane).update_in(&mut pane.cx, |input, window, cx| {
        assert_eq!(input.marked_text_range(window, cx), None);
    });
    pane.undo_to("Command line arguments", "漢");
    pane.undo_to("Updates from GitHub", "original/demo");
}

#[test]
fn launch_fields_update_only_the_draft_and_errors_retain_every_edit() {
    let mut app = editable();
    app.update_source = UpdateSource::default();
    let mut pane = Pane::new(app);
    assert!(pane.has("Heading", "Launch settings"));
    assert!(!pane.has("Heading", "Updates from GitHub"));
    assert!(!pane.save_enabled("Save launch settings"));
    assert_eq!(pane.node("TextInput", "Variable 1 name")["value"], "A");
    assert_eq!(
        pane.node("Button", "Remove variable")["description"],
        "Variable 1"
    );
    pane.click("Remove variable");
    assert!(!pane.has("TextInput", "Variable 1 name"));
    assert!(pane.save_enabled("Save launch settings"));
    pane.click("Add variable");
    assert_eq!(pane.focused()["label"], "Variable 1 name");
    pane.cx.simulate_input("A");
    pane.replace("Variable 1 value", "first");
    assert!(!pane.save_enabled("Save launch settings"));
    pane.click("Add variable");
    assert_eq!(pane.focused()["label"], "Variable 2 name");
    pane.cx.simulate_input("SECOND");
    pane.replace("Variable 2 value", "x=y");
    pane.replace("Command line arguments", "--draft");
    pane.click("Save");
    assert!(pane.has("Alert", "Nothing to change."));
    pane.read(|app| {
        assert_eq!(app.launch_settings.arguments, "--original");
        assert_eq!(app.launch_settings.environment.len(), 1);
        let draft = app
            .ui
            .launch_draft
            .as_ref()
            .expect("unsaved launch settings");
        assert_eq!(draft.arguments, "--draft");
        assert_eq!(
            draft.variables_json(),
            json!([
                {"name":"A","value":"first"},{"name":"SECOND","value":"x=y"}
            ])
            .to_string()
        );
        assert_eq!(app.ui.launch_save_error, "Nothing to change.");
    });
    pane.change(|app| app.launch_settings.arguments = "--external".into());
    assert!(!pane.has("Alert", "Nothing to change."));
    assert_eq!(
        pane.node("TextInput", "Command line arguments")["value"],
        "--external"
    );
    assert!(!pane.has("TextInput", "Variable 2 name"));
    assert!(!pane.save_enabled("Save launch settings"));
}

#[test]
fn update_source_saves_only_changed_text_on_plain_enter_or_click() {
    let mut app = editable();
    app.launch_settings.editable = false;
    let mut pane = Pane::new(app);
    let field = "Updates from GitHub";
    assert!(pane.has("Heading", field));
    assert!(!pane.has("Heading", "Launch settings"));
    assert!(!pane.save_enabled("Save update source"));
    pane.click(field);
    pane.key("enter");
    assert!(pane.read(|app| app.ui.source_save_error.is_empty()));
    pane.replace(field, "owner/demo");
    assert!(pane.save_enabled("Save update source"));
    pane.key("left shift-enter");
    pane.cx.simulate_event(KeyDownEvent {
        keystroke: gpui::Keystroke::parse("enter").expect("enter"),
        is_held: true,
        prefer_character_input: false,
    });
    assert!(pane.read(|app| app.ui.source_save_error.is_empty()));
    pane.key("enter");
    assert!(pane.has("Alert", "Nothing to change."));
    assert_eq!(pane.node("TextInput", field)["value"], "owner/demo");
    pane.change(|app| app.ui.source_save_error.clear());
    assert!(!pane.has("Alert", "Nothing to change."));
    pane.click("Save");
    assert_eq!(
        pane.read(|app| app.ui.source_save_error.clone()),
        "Nothing to change."
    );
    pane.replace(field, "original/demo");
    assert!(!pane.save_enabled("Save update source"));
    pane.click("Save");
    pane.read(|app| {
        assert_eq!(app.update_source.github.as_deref(), Some("original/demo"));
        assert_eq!(
            app.ui.source_draft.as_ref().expect("draft").1,
            "original/demo"
        );
    });
}

#[test]
fn drafts_and_validation_errors_belong_to_one_identity_and_saved_launch_settings() {
    let mut app = editable();
    let identity = app.rows[0].identity();
    app.ui.launch_draft = Some(LaunchDraft::new("different", &app.launch_settings));
    app.ui.source_draft = Some(("different".into(), "wrong/repo".into()));
    app.ui.launch_save_error = "wrong launch error".into();
    app.ui.source_save_error = "wrong source error".into();
    let mut pane = Pane::new(app);
    pane.read(|app| {
        assert_eq!(
            app.ui.launch_draft.as_ref().expect("launch").identity,
            identity
        );
        assert_eq!(
            app.ui.source_draft,
            Some((identity.clone(), "original/demo".into()))
        );
        assert_eq!(app.ui.launch_save_error, "");
        assert_eq!(app.ui.source_save_error, "");
    });
    pane.change(|app| {
        app.ui.launch_draft.as_mut().expect("draft").arguments = "--unsaved".into();
        app.ui.source_draft.as_mut().expect("draft").1 = "new/name".into();
        app.ui.launch_save_error = "invalid arguments".into();
        app.ui.source_save_error = "invalid source".into();
    });
    for error in ["invalid arguments", "invalid source"] {
        assert!(pane.has("Alert", error));
    }
    assert!(pane.save_enabled("Save launch settings"));
    assert!(pane.save_enabled("Save update source"));
    pane.change(|app| app.launch_settings.environment[0].value = "reloaded".into());
    assert_eq!(
        pane.node("TextInput", "Variable 1 value")["value"],
        "reloaded"
    );
    assert_eq!(
        pane.node("TextInput", "Command line arguments")["value"],
        "--original"
    );
    assert!(!pane.has("Alert", "invalid arguments"));
    assert!(pane.has("Alert", "invalid source"));
    assert_eq!(
        pane.node("TextInput", "Updates from GitHub")["value"],
        "new/name"
    );
    pane.change(|app| {
        app.launch_settings.error = Some("Unreadable menu entry".into());
        app.update_source.error = Some("Cannot load repository".into());
    });
    assert!(!pane.has("Button", "Launch"));
    assert!(pane.nodes("TextInput").is_empty());
    assert!(pane.has("Alert", "Unreadable menu entry"));
    assert!(pane.has("Alert", "Cannot load repository"));
    assert!(!pane.has("Alert", "invalid source"));
    pane.change(|app| {
        app.launch_settings = LaunchSettings::default();
        app.update_source = UpdateSource::default();
    });
    assert!(pane.nodes("Alert").is_empty());
    assert!(pane.nodes("TextInput").is_empty());
    assert!(pane.has("Button", "Launch"));
    pane.change(|app| app.app_file.path.clear());
    assert!(!pane.has("Button", "Launch"));
}

#[test]
fn editor_controls_wrap_only_below_their_respective_width_limits() {
    for width in [229., 230., 249., 250., 340.] {
        let mut pane = Pane::at(
            editable(),
            width + if width < 300. { 38. } else { 54. },
            1200.,
            true,
        );
        let name = pane.bounds("Variable 1 name");
        let value = pane.bounds("Variable 1 value");
        assert_eq!(
            value.top() > name.bottom(),
            width < 250.,
            "{width}: {name:?}, {value:?}"
        );
        pane.change(|app| app.launch_settings.editable = false);
        let source = pane.bounds("Updates from GitHub");
        let save = pane.bounds("Save");
        assert_eq!(
            save.top() > source.bottom(),
            width < 230.,
            "{width}: {source:?}, {save:?}"
        );
    }
}

#[test]
fn stale_clicks_cannot_remove_past_the_end_or_save_discarded_drafts() {
    for button in ["Add variable", "Remove variable", "Save"] {
        let mut app = editable();
        app.update_source.editable = false;
        let mut pane = Pane::new(app);
        pane.replace("Command line arguments", "--different");
        // A refresh can invalidate a draft after GPUI built the listener.
        pane.focus(button);
        pane.activate_after(|app| app.ui.launch_draft = None);
        pane.read(|app| {
            assert_eq!(
                app.ui.launch_draft,
                Some(LaunchDraft::new(
                    &app.rows[0].identity(),
                    &app.launch_settings
                ))
            );
            assert!(app.ui.launch_save_error.is_empty());
        });
    }
    let mut pane = Pane::new(editable());
    pane.focus("Remove variable");
    pane.activate_after(|app| {
        app.ui
            .launch_draft
            .as_mut()
            .expect("draft")
            .environment
            .clear();
    });
    assert!(pane.read(|app| app
        .ui
        .launch_draft
        .as_ref()
        .expect("draft")
        .environment
        .is_empty()));
    pane.replace("Updates from GitHub", "new/project");
    pane.view
        .update(&mut pane.cx, |view, _| view.app.ui.source_draft = None);
    pane.key("enter");
    assert!(pane.read(|app| app.ui.source_save_error.is_empty()));
    assert_eq!(
        pane.node("TextInput", "Updates from GitHub")["value"],
        "original/demo"
    );
}

// The controller resolves installed AppImages through XDG_DATA_HOME. Run this
// one case in a fresh copy of the test binary so concurrent tests and the
// user's environment never see a changed HOME or a fixture menu entry.
#[test]
fn successful_saves_reload_the_menu_entry_and_update_source() {
    use crate::{app::Launch, platform::Platform, settings::Store};
    use pkgdeck_app::controller::ffi::create_synthetic_controller;
    use pkgdeck_core::{engine::Engine, fake::Fake, host::Host, package::Capability};
    use std::{env, fs, path::PathBuf, process::Command};

    const CHILD: &str = "PKGDECK_TEST_APPIMAGE_HOME";
    let Some(home) = env::var_os(CHILD) else {
        let home = env::temp_dir().join(format!("pkgdeck-page-save-{}", std::process::id()));
        fs::create_dir(&home).expect("new isolated home");
        let test = concat!(
            module_path!(),
            "::successful_saves_reload_the_menu_entry_and_update_source"
        );
        let (_, name) = test.split_once("::").expect("unit test within crate");
        let output = Command::new(env::current_exe().expect("test binary"))
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, &home)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &home)
            .env("XDG_CACHE_HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env_remove("FLATPAK_ID")
            .output()
            .expect("run isolated editor test");
        let saved = home.join("pkgdeck/appimage-sources.json").is_file();
        fs::remove_dir_all(home).expect("discard isolated home");
        assert!(
            output.status.success() && saved,
            "isolated save failed: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    };
    assert_eq!(Host::current().var("XDG_DATA_HOME"), Some(home.clone()));
    let home = PathBuf::from(home);
    let root = home.join("pkgdeck/appimages");
    let entries = home.join("applications");
    fs::create_dir_all(&root).expect("fake managed files");
    fs::create_dir(&entries).expect("fake menu");
    let digest = "ab".repeat(32);
    let file = root.join(format!("pkgdeck-{digest}.AppImage"));
    fs::write(&file, b"inert file").expect("non-executable placeholder");
    let entry = entries.join(format!("pkgdeck-{digest}.desktop"));
    fs::write(
        &entry,
        format!(
            "[Desktop Entry]\nName=Demo\nExec=\"{}\" --before\n",
            file.display()
        ),
    )
    .expect("fixture menu entry");
    let controller = create_synthetic_controller(|_, _, _, _| {
        let mut engine = Engine::default();
        let package = serde_json::from_value(json!({
            "id":{"backend":"appimage", "name":format!("pkgdeck-{}.AppImage", "ab".repeat(32)),
                  "architecture":"all", "scope":{"user":{"uid":rustix::process::getuid().as_raw()}}},
            "display_name":"Demo","summary":"Fixture","installed_version":"1","update":"current"
        })).expect("managed AppImage");
        engine.register(Fake::new("appimage", &[Capability::Installed]).listing(vec![package]))?;
        Ok(engine)
    });
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_links();
    platform.record_notifications();
    let mut app = App::with_controller(controller, settings, store, platform, Launch::default());
    app.settings.reduce_motion = true;
    app.page = Page::Installed;
    app.c().set_source_catalog(
        r#"[{"source":"appimage","available":true,"capabilities":["installed"]}]"#.into(),
    );
    app.c().load(
        "Installed".into(),
        "".into(),
        "appimage".into(),
        false,
        true,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while *app.ctl.busy() {
        assert!(Instant::now() < deadline, "fake inventory did not load");
        app.c().poll();
        app.react();
        std::thread::yield_now();
    }
    app.react();
    app.refresh_items();
    let row = app.rows.first().expect("loaded fake app").clone();
    app.selected = Some(row.identity());
    app.page_open = true;
    app.details.package = Some(row);
    let mut pane = Pane::new(app);
    assert_eq!(
        pane.node("TextInput", "Command line arguments")["value"],
        "--before"
    );
    pane.replace("Command line arguments", "--after");
    pane.click("Add variable");
    pane.cx.simulate_input("GREETING");
    pane.replace("Variable 1 value", "hello");
    // Only the launch save is enabled. Tab from the value through Remove
    // and Add to avoid relying on duplicate Save debug selectors.
    pane.focus("Save");
    assert_eq!(pane.focused()["description"], "Save launch settings");
    pane.activate();
    pane.read(|app| {
        assert_eq!(app.ui.launch_save_error, "");
        assert_eq!(app.launch_settings.arguments, "--after");
        assert_eq!(
            app.launch_settings.environment,
            [Variable {
                name: "GREETING".into(),
                value: "hello".into()
            }]
        );
        assert!(!app
            .ui
            .launch_draft
            .as_ref()
            .expect("reloaded launch draft")
            .edited());
    });
    assert!(fs::read_to_string(entry)
        .expect("saved entry")
        .contains("--after"));
    assert!(!pane.save_enabled("Save launch settings"));
    pane.replace("Updates from GitHub", "owner/demo");
    pane.key("enter");
    pane.read(|app| {
        assert_eq!(app.ui.source_save_error, "");
        assert_eq!(app.update_source.github.as_deref(), Some("owner/demo"));
        assert_eq!(app.launch_settings.arguments, "--after");
    });
    assert!(!pane.save_enabled("Save update source"));
    assert!(pane.has("Label", "From GitHub, owner/demo"));
}

#[test]
fn launch_save_cannot_write_the_old_row_after_selection_is_lost() {
    let mut app = editable();
    app.update_source.editable = false;
    let mut pane = Pane::new(app);
    pane.replace("Command line arguments", "--different");
    pane.focus("Save");
    pane.activate_after(App::deselect);
    pane.read(|app| {
        assert!(app.selected.is_none());
        assert!(
            app.ui.launch_save_error.is_empty(),
            "{}",
            app.ui.launch_save_error
        );
        assert_eq!(
            app.ui.launch_draft.as_ref().expect("draft").arguments,
            "--different"
        );
    });
}

#[test]
fn source_save_cannot_write_the_old_row_after_selection_is_lost() {
    let mut app = editable();
    app.launch_settings.editable = false;
    let mut pane = Pane::new(app);
    pane.replace("Updates from GitHub", "new/project");
    pane.focus("Save");
    pane.activate_after(App::deselect);
    pane.read(|app| {
        assert!(app.selected.is_none());
        assert!(
            app.ui.source_save_error.is_empty(),
            "{}",
            app.ui.source_save_error
        );
        assert_eq!(
            app.ui.source_draft.as_ref().expect("draft").1,
            "new/project"
        );
    });
}

#[test]
fn source_return_key_rechecks_the_selected_appimage_before_saving() {
    let mut pane = Pane::new(editable());
    pane.replace("Updates from GitHub", "new/project");
    pane.view
        .update(&mut pane.cx, |view, _| view.app.deselect());
    pane.key("enter");
    pane.read(|app| {
        assert!(app.selected.is_none());
        assert!(
            app.ui.source_save_error.is_empty(),
            "{}",
            app.ui.source_save_error
        );
        assert_eq!(
            app.ui.source_draft.as_ref().expect("draft").1,
            "new/project"
        );
    });
}
