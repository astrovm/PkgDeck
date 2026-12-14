use super::*;

#[test]
fn clean_shows_the_saved_protection_and_warns_only_for_choices_that_lose_files() {
    let mut app = settings(Tab::Clean);
    let selected = WorktreeProtection::UncommittedChanges;
    app.ui.settings.projects = Some(ProjectSettings {
        folders: vec![PathBuf::from("/example/code")],
        hours: 48,
        worktree_protection: selected,
    });
    let mut f = fixture(app);
    assert_eq!(bounds(&mut f, "Old after-slider").size.width, px(252.));
    assert_eq!(
        aria(&mut f.cx, "TextInput", "Old after, number")["value"],
        "2"
    );
    assert_eq!(aria(&mut f.cx, "RadioButton", "Days")["toggled"], "True");
    assert!(has(&mut f, "Button", "Remove folder /example/code"));
    let (mut fixture, palette) = underlined(f);
    let cx = &mut fixture.cx;
    for choice in WorktreeProtection::ALL {
        let name = choice.name();
        let state = if choice == selected { "True" } else { "False" };
        assert_eq!(aria(cx, "RadioButton", name)["toggled"], state);
        let ink = match choice {
            WorktreeProtection::AnyLocalFiles => palette.muted,
            _ => palette.warning,
        };
        assert!(text_width(cx, name, ink) > px(0.));
    }
}

#[test]
fn automatic_worktree_cleaning_alone_can_enable_the_charger_policy() {
    let mut app = settings(Tab::Clean);
    app.settings.background_mode = false;
    let mut f = fixture(app);
    let charger = "Wait for the charger";
    assert!(!has(&mut f, "CheckBox", charger));
    for name in ["Clean automatically", "Clean finished worktrees"] {
        let switch = aria(&mut f.cx, "CheckBox", name);
        assert_eq!(switch["description"], NEEDS_BACKGROUND);
        assert!(!actionable(&switch, "Click"));
    }
    click(&mut f, "Turn on Background checks");
    click(&mut f, "Clean finished worktrees");
    read(&f, |app| {
        assert!(app.settings.background_mode);
        assert!(app.settings.auto_clean_worktrees && app.ctl.auto_clean_worktrees());
        assert!(!app.settings.auto_clean && !app.ctl.auto_clean());
    });
    assert_eq!(
        aria(&mut f.cx, "CheckBox", charger)["description"],
        "Automatic updates wait too"
    );
    click(&mut f, charger);
    assert!(!read(&f, |app| app.ctl.waits().battery));
    click(&mut f, "Clean automatically");
    click(&mut f, "Clean finished worktrees");
    read(&f, |app| {
        assert!(!app.settings.auto_clean_worktrees && !app.ctl.auto_clean_worktrees());
        assert!(app.settings.auto_clean && app.ctl.auto_clean());
    });
    assert!(has(&mut f, "CheckBox", charger));
    click(&mut f, "Clean automatically");
    assert!(!has(&mut f, "CheckBox", charger));
    click(&mut f, "Choose what to clean");
    read(&f, |app| {
        assert_eq!(app.page, model::Page::Clean);
        assert!(app.ui.cleanup_choices_open);
    });
}

// Project edits use Host::current(). Run this one test in its own environment
// so no other test can see the temporary home or change the destination.
#[test]
fn project_edits_survive_reopening_and_recover_from_a_failed_write() {
    const HOME_FIXTURE: &str = "PKGDECK_TEST_PROJECT_HOME";
    let Some(home) = std::env::var_os(HOME_FIXTURE).map(PathBuf::from) else {
        let scratch = Scratch::new("projects");
        let module = module_path!().split_once("::").expect("unit test module").1;
        let test =
            format!("{module}::project_edits_survive_reopening_and_recover_from_a_failed_write");
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", &test])
            .env(HOME_FIXTURE, &scratch.0)
            .env("HOME", &scratch.0)
            .env("XDG_CONFIG_HOME", scratch.0.join("config"))
            .env_remove("FLATPAK_ID")
            .output()
            .expect("run with temporary project settings");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            scratch.0.join("config/pkgdeck/clean.json").is_file(),
            "the child test did not run"
        );
        return;
    };
    assert_eq!(home.parent(), Some(std::env::temp_dir().as_path()));
    assert!(home
        .file_name()
        .expect("fixture")
        .to_string_lossy()
        .starts_with("pkgdeck-settings-projects-"));
    let host = Host::current();
    let path = home.join("config/pkgdeck/clean.json");
    assert_eq!(ProjectSettings::path(&host).as_ref(), Some(&path));
    let mut app = settings(Tab::Clean);
    app.ui.settings.projects = None;
    let mut f = fixture(app);
    assert_eq!(
        read(&f, |app| app.ui.settings.projects.clone()),
        Some(ProjectSettings::defaults(&host))
    );
    assert!(!path.exists());
    click(&mut f, "Always keep");
    assert!(!path.exists(), "unchanged protection must not write a file");

    let blocked = path.with_extension("json.new");
    std::fs::create_dir_all(&blocked).expect("block the temporary file");
    click(&mut f, "Keep if files are new or edited");
    let error = read(&f, |app| app.ui.settings.project_error.clone()).expect("failed save");
    assert!(error.starts_with("Couldn't save: "));
    assert!(has(&mut f, "Alert", &error));
    assert_eq!(
        aria(&mut f.cx, "RadioButton", "Keep if files are new or edited")["toggled"],
        "True"
    );
    assert_eq!(
        ProjectSettings::load(&host).worktree_protection,
        WorktreeProtection::AnyLocalFiles
    );
    std::fs::remove_dir(&blocked).expect("unblock settings");
    click(&mut f, "Keep if files are new or edited");
    assert!(
        has(&mut f, "Alert", &error),
        "a no-op cannot clear a save error"
    );
    assert!(!path.exists());
    for choice in [
        WorktreeProtection::EditedTrackedFiles,
        WorktreeProtection::AnyLocalFiles,
    ] {
        click(&mut f, choice.name());
        assert_eq!(ProjectSettings::load(&host).worktree_protection, choice);
        assert_eq!(
            aria(&mut f.cx, "RadioButton", choice.name())["toggled"],
            "True"
        );
        assert!(!has(&mut f, "Alert", &error));
    }
    let code = home.join("code");
    let other = home.join("other");
    update(&mut f, |app| {
        app.ui.settings.edit_projects(|projects| {
            projects.add_folder(code.clone());
            projects.add_folder(other.clone());
            projects.add_folder(code.clone());
        })
    });
    assert_eq!(
        ProjectSettings::load(&host).folders,
        [home.clone(), code, other.clone()]
    );
    // Keep the window's listener from the pressed frame while the folder
    // order changes. A release must never remove the replacement path.
    let at = bounds(&mut f, "Remove folder ~/code").center();
    f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    f.root
        .update(&mut f.cx, |view, _, _| {
            view.app
                .ui
                .settings
                .projects
                .as_mut()
                .expect("projects")
                .folders
                .swap(1, 2);
        })
        .expect("reorder folders");
    f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    f.draw();
    assert!(ProjectSettings::load(&host).folders.contains(&other));
    update(&mut f, |app| app.ui.settings.projects = None);
    click(&mut f, "Remove folder ~/code");
    assert_eq!(
        ProjectSettings::load(&host).folders,
        [home.clone(), other.clone()]
    );
    assert!(!has(&mut f, "Button", "Remove folder ~/code"));

    click(&mut f, "Old after-slider");
    f.keys("home");
    f.draw();
    assert_eq!(ProjectSettings::load(&host).hours, 6);
    click(&mut f, "Old after-field");
    replace(&mut f, "Old after", "43800");
    assert_eq!(ProjectSettings::load(&host).hours, 43_800);
    update(&mut f, |app| app.ui.settings.projects = None);
    let expected = ProjectSettings {
        hours: 43_800,
        folders: vec![home, other],
        worktree_protection: WorktreeProtection::AnyLocalFiles,
    };
    assert_eq!(
        read(&f, |app| app.ui.settings.projects.clone()),
        Some(expected)
    );
    assert_eq!(
        aria(&mut f.cx, "Slider", "Old after, slider")["numeric_value"],
        18.
    );
}
