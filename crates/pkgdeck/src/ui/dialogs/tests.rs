//! Dialog interactions on GPUI's test display. The synthetic controller
//! publishes state changes synchronously. No desktop poll loop is attached.
use super::*;
use crate::{
    settings::{Appearance, Style, TextSize},
    ui::scene::{app_with, Fixture},
};
use gpui::{point, size, Bounds, Modifiers, Pixels, Point, TestAppContext};
use serde_json::Value;
use std::time::{Duration, Instant};

#[path = "scroll_tests.rs"]
mod scroll;

const SIZE: [f32; 2] = [960., 780.];

fn app(page: Page) -> App {
    app_with(page, Style::Modern, Appearance::Light, json!([]))
}

fn read<T>(f: &Fixture, inspect: impl FnOnce(&App) -> T) -> T {
    f.root
        .read_with(&f.cx, |view, _| inspect(&view.app))
        .expect("dialog window")
}

fn change(f: &mut Fixture, edit: impl FnOnce(&mut App)) {
    f.root
        .update(&mut f.cx, |view, _, cx| {
            edit(&mut view.app);
            cx.notify();
        })
        .expect("update dialog");
    f.draw();
}

fn click(f: &mut Fixture, name: &'static str) {
    let bounds =
        f.cx.debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"));
    f.cx.simulate_click(bounds.center(), Modifiers::default());
    f.draw();
}

// Change the backing model between press and release, before the next
// frame. The listener belongs to the control as it was when pressed.
fn release_after(f: &mut Fixture, name: &'static str, edit: impl FnOnce(&mut App)) {
    let at = f.cx.debug_bounds(name).expect("control to press").center();
    f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
    f.root
        .update(&mut f.cx, |view, _, _| edit(&mut view.app))
        .expect("late update");
    f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
    f.draw();
}

fn clipboard(f: &mut Fixture) -> String {
    f.cx.update(|_, cx| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .expect("text copied")
    })
}

fn replace_input(f: &mut Fixture, value: &str) {
    f.cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.to_owned())));
    f.keys("ctrl-a ctrl-v");
    f.draw();
}

struct Frame(Vec<Value>);

fn frame(f: &mut Fixture) -> Frame {
    f.cx.update(|window, _| {
        let tree: Value =
            serde_json::from_str(&window.debug_a11y_tree_json().expect("active accessibility"))
                .expect("frame");
        // The covered page may have its own Retry or Cancel control.
        let nodes = tree["nodes"].as_object().expect("nodes");
        let dialog = nodes
            .values()
            .find(|node| node["aria"]["role"] == "Dialog")
            .expect("active dialog");
        let mut stack = vec![dialog];
        let mut controls = Vec::new();
        while let Some(node) = stack.pop() {
            controls.push(node["aria"].clone());
            if let Some(children) = node["children"].as_array() {
                stack.extend(
                    children
                        .iter()
                        .map(|key| &nodes[key.as_str().expect("node ID")]),
                );
            }
        }
        Frame(controls)
    })
}

impl Frame {
    fn text(&self, text: &str) -> bool {
        self.0
            .iter()
            .any(|node| node["value"] == text || node["label"] == text)
    }

    fn control(&self, name: &str) -> &Value {
        self.0
            .iter()
            .find(|node| {
                node["label"] == name
                    && matches!(
                        node["role"].as_str(),
                        Some("Button" | "CheckBox" | "RadioButton")
                    )
            })
            .unwrap_or_else(|| panic!("missing control {name}"))
    }

    fn enabled(&self, name: &str) -> bool {
        self.control(name)["on_action"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|action| action == "Click"))
    }
}

#[test]
fn dismissing_the_top_dialog_reveals_the_previous_one_and_preserves_its_draft() {
    let mut app = app(Page::Search);
    app.drawer_open = true;
    app.ui.picker_open = true;
    app.ui.checks_open = true;
    app.ui.open_dialog = true;
    app.ui.open_link = "unfinished".into();
    app.ui.repos_open = true;
    app.ui.add_repo = Some(AddRepo::default());
    app.ui.setup_open = true;
    app.ui.screenshot = Some((String::new(), String::new()));
    app.confirm_open = true;
    assert_eq!(Dialog::current(&app), Some(Dialog::Screenshot));
    app.confirmation = Some(model::Confirmation::default());
    app.confirm_open = false;
    assert_eq!(Dialog::current(&app), Some(Dialog::Screenshot));
    app.confirm_open = true;
    let mut f = Fixture::new(app, SIZE);
    for (dialog, field) in [
        (Dialog::Confirm, None),
        (Dialog::Screenshot, None),
        (Dialog::Setup, None),
        (Dialog::AddRepo, Some(Field::RepoName)),
        (Dialog::Repositories, None),
        (Dialog::Link, Some(Field::Link)),
        (Dialog::Checks, None),
        (Dialog::Picker, Some(Field::Picker)),
        (Dialog::Activity, None),
    ] {
        assert_eq!(read(&f, Dialog::current), Some(dialog));
        assert_eq!(dialog.initial_field(), field);
        if dialog == Dialog::Screenshot {
            assert!(frame(&mut f).text("Screenshot"));
        }
        if dialog == Dialog::Link {
            assert_eq!(read(&f, |app| app.ui.open_link.clone()), "unfinished");
        }
        f.keys("escape");
        f.draw();
    }
    assert_eq!(read(&f, Dialog::current), None);
}

fn check_overlay_motion(
    f: &mut Fixture,
    width: Pixels,
    offset: Point<Pixels>,
    content: impl Fn(&mut Fixture) -> Bounds<Pixels>,
) {
    let render = |f: &mut Fixture, start, reduced| {
        f.root
            .update(&mut f.cx, |view, _, cx| {
                view.app.settings.reduce_motion = reduced;
                view.modal_started = start;
                cx.notify();
            })
            .expect("set overlay animation time");
        f.draw();
        let child = content(f);
        f.cx.update(|window, cx| {
            let scale = window.scale_factor();
            let center = child.center().scale(scale);
            let quads = &window.rendered_scene().quads;
            // Measure the panel itself, even when the window clips its right edge.
            let (panel, alpha) = quads
                .iter()
                .filter(|q| q.bounds.size.width == width.scale(scale) && q.bounds.contains(&center))
                .find_map(|q| {
                    let fill = q.background.as_solid().filter(|c| !c.is_transparent())?;
                    Some((q.bounds.map(|p| px(p.0 / scale)), fill.a))
                })
                .expect("painted overlay panel");
            // GPUI omits a fully transparent veil from the scene.
            let veil = quads
                .iter()
                .filter(|q| q.bounds.size == window.viewport_size().scale(scale))
                .filter_map(|q| q.background.as_solid())
                .find(|color| color.l == 0.)
                .map_or(0., |color| color.a);
            (panel, child, alpha, veil, window.simulate_next_frame(cx))
        })
    };
    // Instant::elapsed saturates at zero before the start, even on a slow host.
    let start = Instant::now() + Duration::from_secs(60);
    let (panel, child, alpha, veil, frames) = render(f, start, true);
    assert_eq!((alpha, veil, frames), (1., 0.28, 0));
    let (moving, moving_child, alpha, veil, frames) = render(f, start, false);
    assert_eq!(moving, panel + offset);
    assert_eq!(moving_child, child + offset);
    assert_eq!((alpha, veil), (0.75, 0.));
    assert!(frames > 0);
    let finished = Instant::now() - Duration::from_millis(120);
    assert_eq!(render(f, finished, false), (panel, child, 1., 0.28, 0));
}

#[test]
fn screenshot_overlay_slides_and_fades_in_then_closes_on_the_veil() {
    let mut app = app(Page::Installed);
    app.ui.screenshot = Some((String::new(), "Package settings".into()));
    app.platform.set_system_motion(false);
    app.page_changed -= Duration::from_secs(1);
    let mut f = Fixture::new(app, [410., 620.]);
    assert!(frame(&mut f).text("Package settings"));
    // The card spans the viewport except for two 16-pixel margins.
    check_overlay_motion(&mut f, px(410. - 32.), point(px(0.), px(6.)), |f| {
        f.control("Close")
    });
    f.cx.simulate_click(point(px(8.), px(280.)), Modifiers::default());
    f.draw();
    assert_eq!(read(&f, Dialog::current), None);
    assert_eq!(read(&f, |app| app.page), Page::Installed);
}

#[test]
fn setup_allows_revisiting_an_existing_approval_when_auto_updates_are_off() {
    let mut app = app(Page::Installed);
    app.ui.setup_open = true;
    app.settings.auto_update = false;
    app.settings.system_approval.clear();
    let mut f = Fixture::new(app, SIZE);
    assert!(!frame(&mut f).enabled("Skip the password"));
    change(&mut f, |app| app.settings.system_approval = "saved".into());
    let saved = frame(&mut f);
    assert!(saved.enabled("Skip the password"));
    assert_eq!(saved.control("Skip the password")["toggled"], "True");
    change(&mut f, |app| {
        app.settings.system_approval.clear();
        app.settings.auto_update = true;
    });
    assert!(frame(&mut f).enabled("Skip the password"));
    click(&mut f, "Done");
    assert_eq!(read(&f, Dialog::current), None);
}

#[test]
fn only_a_valid_focused_link_submits_on_enter_and_preview_uses_the_same_validation() {
    for keyboard in [true, false] {
        let mut app = app(Page::Installed);
        // Keep a foreground read in the synthetic controller. An accepted
        // link queues behind it and is cancelled without polling the worker.
        app.retry_source("apt");
        assert!(app.busy);
        app.ui.open_dialog = true;
        app.ui.open_link = "https://example.invalid/a b".into();
        preview(&mut app);
        assert!(app.ui.open_dialog && !app.opening);
        let mut f = Fixture::new(app, SIZE);
        assert!(!frame(&mut f).enabled("Preview link"));
        f.keys("enter");
        assert_eq!(read(&f, Dialog::current), Some(Dialog::Link));
        replace_input(&mut f, "  flatpak+https://example.invalid/app.flatpakref  ");
        assert!(frame(&mut f).enabled("Preview link"));
        f.root
            .update(&mut f.cx, |view, _, _| {
                assert!(!view.dialog_key(Dialog::Link, "enter", false, false, false));
                assert!(!view.dialog_key(Dialog::Link, "x", false, false, true));
                assert!(!view.dialog_key(Dialog::Link, "j", true, false, true));
                assert!(!view.app.opening);
            })
            .expect("ignore unrelated keys");
        if keyboard {
            f.keys("enter");
        } else {
            click(&mut f, "Preview link");
        }
        read(&f, |app| {
            assert!(!app.ui.open_dialog && app.opening);
            assert_eq!(
                app.ctl.status().to_string(),
                "The file will open when the current operation finishes."
            );
        });
        change(&mut f, App::cancel);
        assert!(!read(&f, |app| app.opening));
    }
}

fn review(data: Value) -> App {
    let mut app = app(Page::Installed);
    app.c().set_confirmation_data(data.to_string().into());
    app.c().set_confirmation("Review changes".into());
    app.react();
    app.active_rows.insert("selected".into());
    assert!(app.confirm_open);
    app
}

#[test]
fn approval_requires_the_matching_modifier_and_preserves_the_active_rows() {
    assert_eq!(approval_key("12-ÇCcLean"), Some('l'));
    assert_eq!(approval_key("9!c"), None);
    for (keys, approve) in [
        ("alt-l", true),
        ("ctrl-enter", true),
        ("alt-c", false),
        ("escape", false),
    ] {
        let mut f = Fixture::new(review(json!({"action":"Clean caches?"})), SIZE);
        f.root
            .update(&mut f.cx, |view, _, _| {
                for (key, command, alt) in [
                    ("down", false, false),
                    ("enter", false, false),
                    ("enter", false, true),
                    ("c", false, false),
                    ("l", false, false),
                    ("l", true, false),
                    ("left", false, true),
                    ("x", false, true),
                    ("j", true, false),
                ] {
                    assert!(
                        !view.dialog_key(Dialog::Confirm, key, command, alt, false),
                        "{key}"
                    );
                    assert!(view.app.confirm_open);
                }
            })
            .expect("review key guards");
        f.keys(keys);
        read(&f, |app| {
            assert!(!app.confirm_open && app.confirmation.is_none(), "{keys}");
            assert_eq!(app.active_rows.contains("selected"), approve, "{keys}");
        });
    }
}

#[test]
fn short_review_exposes_versions_notes_and_trimmed_preview_and_handles_scope() {
    let mut app = review(json!({
        "action":"Install tools", "body":"Fallback", "summary":"Selected tools\nTwo sources",
        "flatpak_scope":"user", "icon":"",
        "items":[
            {"title":"Image", "icon":"", "from":"12", "to":"12", "size":"8 MB"},
            {"title":"Command", "icon_name":"apt", "from":"4", "to":"5", "note":"New dependencies", "preview":"  dry run  "},
            {"title":"Unversioned"},
            {"title":"New install","to":"9.7"},
            {"title":"Removal","from":"6.3"},
        ]
    }));
    app.settings.opened_flatpaks_for_system = false;
    let mut f = Fixture::new(app, SIZE);
    let shown = frame(&mut f);
    for value in [
        "Selected tools",
        "Two sources",
        "new build",
        "12",
        "8 MB",
        "4",
        "→",
        "5",
        "New dependencies",
        "dry run",
        "Unversioned",
        "9.7",
        "6.3",
    ] {
        assert!(shown.text(value), "missing {value}");
    }
    assert!(!shown.text("Fallback"));
    assert_eq!(shown.control("User")["toggled"], "True");
    assert_eq!(shown.control("System")["toggled"], "False");
    click(&mut f, "User");
    assert!(!read(&f, |app| app.settings.opened_flatpaks_for_system));
    click(&mut f, "System");
    assert!(read(&f, |app| app.settings.opened_flatpaks_for_system));
    click(&mut f, "Hide details");
    assert!(!frame(&mut f).text("dry run"));
    f.root
        .update(&mut f.cx, |view, _, _| {
            assert!(!view.dialog_key(Dialog::Confirm, "end", false, false, false));
        })
        .expect("no hidden list scrolling");
    click(&mut f, "Show details");
    assert!(frame(&mut f).text("dry run"));
    click(&mut f, "Install");
    read(&f, |app| {
        assert!(!app.confirm_open && app.active_rows.contains("selected"))
    });
}

#[test]
fn stale_confirmations_and_missing_rows_have_no_content() {
    let mut f = Fixture::new(app(Page::Installed), SIZE);
    f.root
        .update(&mut f.cx, |view, window, cx| {
            assert!(view.confirmation(window, cx).1.is_none());
            assert!(view.confirmation_line(&Line::Text, window, cx).is_none());
            assert!(!view.dialog_key(Dialog::Confirm, "down", false, false, false));
            assert!(!view.dialog_key(Dialog::Confirm, "a", false, true, false));
            view.app.confirmation = Some(model::Confirmation::default());
            assert!(view.confirmation_line(&Line::Item(0), window, cx).is_none());
            assert!(view
                .confirmation_line(&Line::Group("Missing".into(), 1, 0), window, cx)
                .is_none());
        })
        .expect("missing review");
}

const REPO_URL: &str = "https://example.invalid/beta.flatpakrepo";

fn repositories(system: bool, user: bool) -> App {
    let mut app = app(Page::Installed);
    app.ui.repos_open = true;
    app.repositories.features = model::RepositoryFeatures {
        flatpak_system: system,
        flatpak_user: user,
        apt_editor: true,
    };
    app
}

fn draft(user: bool) -> AddRepo {
    AddRepo {
        name: "beta-2".into(),
        url: REPO_URL.into(),
        user,
    }
}

fn expect_review(f: &Fixture, body: &str) {
    read(f, |app| {
        assert_eq!(
            Dialog::current(app),
            Some(Dialog::Confirm),
            "{}",
            app.ctl.status()
        );
        let data = app.confirmation.as_ref().expect("change to approve");
        assert_eq!(data.action, "Apply");
        assert_eq!(data.body, body);
        assert!(app.ui.repos_open && app.ui.add_repo.is_none());
        assert!(!app.writing);
    });
}

#[test]
fn repository_form_validates_both_fields_and_submits_the_selected_scope() {
    assert!(name_valid(".local_2-rc"));
    assert!(!name_valid("repo/child"));
    assert!(!repo_url_valid(
        "https://example.invalid/a\u{2003}b.flatpakrepo"
    ));
    let mut f = Fixture::new(repositories(true, true), SIZE);
    click(&mut f, "Add Flatpak repository");
    let name_error = "Letters, numbers, dots, underscores and dashes. Can't start with a dash.";
    let url_error = "Enter an HTTPS .flatpakrepo URL.";
    let blank = frame(&mut f);
    assert!(!blank.enabled("Add"));
    assert!(!blank.text(name_error) && !blank.text(url_error));
    assert_eq!(blank.control("System")["toggled"], "True");
    replace_input(&mut f, "-beta");
    click(&mut f, "Address");
    replace_input(&mut f, "http://example.invalid/beta.flatpakrepo");
    let invalid = frame(&mut f);
    assert!(invalid.text(name_error) && invalid.text(url_error));
    assert!(!invalid.enabled("Add"));
    replace_input(&mut f, REPO_URL);
    let invalid_name = frame(&mut f);
    assert!(invalid_name.text(name_error) && !invalid_name.text(url_error));
    assert!(!invalid_name.enabled("Add"));
    click(&mut f, "Name");
    replace_input(&mut f, "beta-2");
    let valid = frame(&mut f);
    assert!(!valid.text(name_error) && !valid.text(url_error));
    assert!(valid.enabled("Add"));
    click(&mut f, "System");
    click(&mut f, "User");
    assert_eq!(frame(&mut f).control("User")["toggled"], "True");
    click(&mut f, "System");
    assert_eq!(frame(&mut f).control("User")["toggled"], "False");
    click(&mut f, "User");
    change(&mut f, |app| app.busy = true);
    assert!(!frame(&mut f).enabled("Add"));
    click(&mut f, "Add");
    assert_eq!(read(&f, Dialog::current), Some(Dialog::AddRepo));
    change(&mut f, |app| app.busy = false);
    click(&mut f, "Add");
    expect_review(
        &f,
        &format!("Add repository from {REPO_URL}\nbeta-2, Flatpak, User"),
    );
    click(&mut f, "Cancel");
    assert_eq!(read(&f, Dialog::current), Some(Dialog::Repositories));
}

#[test]
fn repository_add_defaults_to_the_only_supported_scope_and_cancel_forgets_input() {
    for (system, scope) in [(true, "System"), (false, "User")] {
        let mut f = Fixture::new(repositories(system, !system), SIZE);
        click(&mut f, "Add Flatpak repository");
        assert_eq!(
            read(&f, |app| app.ui.add_repo.as_ref().map(|repo| repo.user)),
            Some(!system)
        );
        assert!(f.cx.debug_bounds("System").is_none());
        f.cx.simulate_input("discarded");
        click(&mut f, "Cancel");
        assert_eq!(read(&f, Dialog::current), Some(Dialog::Repositories));
        click(&mut f, "Add Flatpak repository");
        read(&f, |app| {
            assert!(app
                .ui
                .add_repo
                .as_ref()
                .expect("fresh draft")
                .name
                .is_empty())
        });
        change(&mut f, |app| app.ui.add_repo = Some(draft(!system)));
        click(&mut f, "Add");
        expect_review(
            &f,
            &format!("Add repository from {REPO_URL}\nbeta-2, Flatpak, {scope}"),
        );
    }
}

#[test]
fn add_rechecks_a_replaced_or_discarded_draft_on_release() {
    let mut app = repositories(true, true);
    app.ui.add_repo = Some(draft(false));
    let mut f = Fixture::new(app, SIZE);
    for (name, url) in [
        ("-bad", REPO_URL),
        ("beta", "http://example.invalid/beta.flatpakrepo"),
    ] {
        release_after(&mut f, "Add", |app| {
            let repo = app.ui.add_repo.as_mut().expect("open draft");
            repo.name = name.into();
            repo.url = url.into();
        });
        read(&f, |app| {
            assert!(app.confirmation.is_none());
            assert_eq!(app.ui.add_repo.as_ref().expect("draft retained").name, name);
        });
        assert!(!frame(&mut f).enabled("Add"));
        change(&mut f, |app| app.ui.add_repo = Some(draft(false)));
    }
    for control in ["User", "Add"] {
        release_after(&mut f, control, |app| app.ui.add_repo = None);
        assert_eq!(read(&f, Dialog::current), Some(Dialog::Repositories));
        change(&mut f, |app| app.ui.add_repo = Some(draft(false)));
    }
}

fn remote(backend: &str, scope: &str, priority: Option<i64>) -> model::Repository {
    model::Repository {
        backend: backend.into(),
        scope: scope.into(),
        name: "beta".into(),
        priority,
        url: "https://example.invalid/beta".into(),
        enabled: true,
        ..Default::default()
    }
}

#[test]
fn repository_actions_preserve_the_backend_scope_and_priority_direction() {
    let mut app = repositories(true, false);
    app.repositories
        .repositories
        .push(remote("flatpak", "system", Some(37)));
    let mut f = Fixture::new(app, SIZE);
    let initial = frame(&mut f);
    assert!(initial.text("beta") && initial.text("Flatpak, System"));
    assert!(initial.text("https://example.invalid/beta"));
    assert_eq!(initial.control("Enabled")["toggled"], "True");
    for (action, operation) in [
        ("Raise priority", "Set repository priority to 38"),
        ("Lower priority", "Set repository priority to 36"),
        ("Enabled", "Disable repository"),
        ("Remove repository", "Remove repository"),
    ] {
        assert!(frame(&mut f).enabled(action));
        click(&mut f, action);
        expect_review(&f, &format!("{operation}\nbeta, Flatpak, System"));
        f.keys("escape");
        f.draw();
    }
    change(&mut f, |app| {
        let repo = &mut app.repositories.repositories[0];
        repo.backend = "fwupd".into();
        repo.priority = None;
        repo.enabled = false;
    });
    assert!(f.cx.debug_bounds("Remove repository").is_none());
    click(&mut f, "Enabled");
    expect_review(&f, "Enable repository\nbeta, Firmware, System");
}

#[test]
fn repository_actions_follow_limits_permissions_and_the_busy_state() {
    let mut app = repositories(false, true);
    app.repositories
        .repositories
        .push(remote("flatpak", "user", Some(0)));
    let mut f = Fixture::new(app, SIZE);
    let lowest = frame(&mut f);
    assert!(lowest.enabled("Raise priority") && !lowest.enabled("Lower priority"));
    assert!(lowest.enabled("Enabled") && lowest.enabled("Remove repository"));
    change(&mut f, |app| {
        app.repositories.repositories[0].priority = Some(9999)
    });
    let highest = frame(&mut f);
    assert!(!highest.enabled("Raise priority") && highest.enabled("Lower priority"));
    change(&mut f, |app| {
        app.repositories.repositories[0].priority = Some(42);
        app.c().set_status("Refreshing test sources".into());
        app.c().set_busy(true);
        app.react();
    });
    let busy = frame(&mut f);
    assert!(busy.text("Refreshing test sources"));
    for name in [
        "Enabled",
        "Raise priority",
        "Lower priority",
        "Remove repository",
        "Add Flatpak repository",
        "Edit APT sources",
        "Reload",
    ] {
        assert!(!busy.enabled(name), "{name}");
    }
    change(&mut f, |app| {
        app.c().set_busy(false);
        app.react();
        app.repositories.repositories[0].scope = "system".into();
    });
    let denied = frame(&mut f);
    assert!(!denied.enabled("Enabled") && !denied.enabled("Raise priority"));
    assert!(!denied.text("Remove repository"));
    change(&mut f, |app| {
        app.repositories.features = model::RepositoryFeatures::default();
        app.repositories.repositories[0] = remote("apt", "system", None);
    });
    let apt = frame(&mut f);
    assert!(!apt.enabled("Enabled"));
    assert!(!apt.text("Add Flatpak repository") && !apt.text("Edit APT sources"));
    assert!(!apt.text("Raise priority") && !apt.text("Remove repository"));
}

#[test]
fn repository_grid_switches_to_pairs_only_above_690_and_omits_repeated_addresses() {
    let mut app = repositories(true, true);
    let mut first = remote("flatpak", "user", None);
    first.title = format!("Mirror at {}", first.url);
    let mut second = remote("apt", "system", Some(500));
    second.url.clear();
    app.repositories.repositories = vec![first, second];
    app.repositories
        .errors
        .push("Could not read the test mirror".into());
    let mut f = Fixture::new(app, [690., 740.]);
    let grid = frame(&mut f);
    assert!(grid.text("Could not read the test mirror"));
    assert!(grid.text("Mirror at https://example.invalid/beta"));
    assert!(!grid.text("https://example.invalid/beta"));
    assert!(!grid.enabled("Lower priority"));
    let remove =
        f.cx.debug_bounds("Remove repository")
            .expect("first action");
    let raise = f.cx.debug_bounds("Raise priority").expect("second action");
    assert!(raise.top() > remove.bottom());
    f.cx.simulate_resize(size(px(691.), px(740.)));
    f.draw();
    let remove = f.cx.debug_bounds("Remove repository").expect("left action");
    let raise = f.cx.debug_bounds("Raise priority").expect("right action");
    assert!(raise.left() > remove.right());
}

#[test]
fn reload_reads_while_the_editor_requests_a_write_on_the_synthetic_host() {
    for (action, writing) in [("Reload", false), ("Edit APT sources", true)] {
        let mut f = Fixture::new(repositories(false, false), SIZE);
        assert!(frame(&mut f).enabled(action));
        click(&mut f, action);
        read(&f, |app| {
            assert!(app.busy && app.confirmation.is_none());
            assert_eq!(app.writing, writing);
        });
        assert!(!frame(&mut f).enabled(action));
    }
}

fn checks(page: Page, kind: &str) -> App {
    let mut app = app(page);
    app.ui.checks_open = true;
    app.report.phase = "partial".into();
    app.report.failures.push(model::Failure {
        source: "apt".into(),
        kind: kind.into(),
        detail: Some("First error\nSecond error".into()),
        ..Default::default()
    });
    app
}

#[test]
fn long_diagnostics_keep_the_dialog_controls_inset_at_the_compact_width_boundary() {
    let mut app = checks(Page::Installed, "partial");
    app.report.failures[0].detail = Some("Reading index\n".repeat(32));
    let mut f = Fixture::new(app, [461., 480.]);
    let scroll = f
        .root
        .read_with(&f.cx, |view, _| view.modal_scroll.clone())
        .expect("diagnostics");
    // The card leaves 16 pixels on either side and 45 above and below.
    // Its one-pixel border sits outside the content padding.
    for (width, padding) in [(461., 12.), (462., 20.), (463., 20.)] {
        f.cx.simulate_resize(size(px(width), px(480.)));
        f.draw();
        let body = scroll.bounds();
        let close = f.control("Close");
        let copy = f.control("Copy diagnostics");
        let inset = px(1. + padding);
        assert_eq!(body.left(), px(16.) + inset);
        assert_eq!(body.right(), px(width - 16.) - inset);
        assert_eq!(close.top(), px(45.) + inset);
        assert_eq!(copy.bottom(), px(480. - 45.) - inset);
        assert!(close.bottom() < body.top() && body.bottom() < copy.top());
        assert!(scroll.max_offset().y > px(0.));
    }
}

#[test]
fn diagnostics_use_the_visible_page_and_repeat_the_source_for_each_line() {
    let mut app = checks(Page::Installed, "partial");
    app.report.failures.push(model::Failure {
        source: "flatpak".into(),
        kind: "offline".into(),
        detail: Some(String::new()),
        ..Default::default()
    });
    app.c().set_rows(
        json!([{"kind":"failure", "source":"flatpak", "summary":"No cached index"}])
            .to_string()
            .into(),
    );
    app.react();
    let mut f = Fixture::new(app, SIZE);
    assert!(frame(&mut f).text("No cached index"));
    click(&mut f, "Copy diagnostics");
    assert_eq!(clipboard(&mut f), "View: Installed\nState: partial\napt (partial): First error\napt (partial): Second error\nflatpak (offline): No cached index\n");
    assert_eq!(read(&f, Dialog::current), Some(Dialog::Checks));
    click(&mut f, "Turn off");
    read(&f, |app| {
        assert!(!app.ui.checks_open);
        assert!(app.enabled.contains("apt") && !app.enabled.contains("flatpak"));
        assert!(!app.settings.source_list.contains("flatpak"));
    });
}

#[test]
fn source_checks_show_concrete_guidance_copyable_command_and_toggleable_output() {
    let mut app = app(Page::Updates);
    app.ui.checks_open = true;
    app.report.phase = "partial".into();
    app.enabled.insert("pnpm".into());
    app.catalog.push(model::Source {
        source: "pnpm".into(),
        name: "pnpm".into(),
        available: false,
        check_failed: true,
        ..Default::default()
    });
    app.report.failures.push(model::Failure {
        source: "pnpm".into(),
        kind: "failed".into(),
        detail: Some("pnpm couldn't run: env: node: No such file or directory.".into()),
        hint: Some("Configure pnpm's global bin directory in a terminal, then retry.".into()),
        command: Some("pnpm setup".into()),
        output: Some("env: node: No such file or directory".into()),
    });
    let mut f = Fixture::new(app, SIZE);
    assert!(frame(&mut f).text("Configure pnpm's global bin directory in a terminal, then retry."));
    click(&mut f, "Copy command");
    assert_eq!(clipboard(&mut f), "pnpm setup");
    assert!(!frame(&mut f).text("Hide output"));
    click(&mut f, "Show output");
    assert!(frame(&mut f).text("Hide output"));
    click(&mut f, "Hide output");
    assert!(frame(&mut f).text("Show output"));
    click(&mut f, "Copy diagnostics");
    let copied = clipboard(&mut f);
    assert!(copied.contains("Hint: Configure pnpm's global bin directory"));
    assert!(copied.contains("Command: pnpm setup"));
    assert!(copied.contains("Output:\nenv: node: No such file or directory"));
}

#[test]
fn retry_waits_for_the_search_and_never_offers_to_disable_the_only_source() {
    let mut app = checks(Page::Search, "partial");
    app.query = "tools".into();
    app.search_due = Some(Instant::now());
    let mut f = Fixture::new(app, SIZE);
    let dirty = frame(&mut f);
    assert!(!dirty.enabled("Retry") && !dirty.text("Turn off"));
    click(&mut f, "Retry");
    assert_eq!(read(&f, Dialog::current), Some(Dialog::Checks));
    change(&mut f, |app| {
        app.search_due = None;
        app.report.failures[0].kind = "unsupported".into();
        app.enabled = HashSet::from(["apt".into()]);
    });
    let unsupported = frame(&mut f);
    assert!(!unsupported.enabled("Retry") && !unsupported.text("Turn off"));
    change(&mut f, |app| {
        app.report.failures[0].kind = "offline".into();
        app.busy = true;
    });
    assert!(!frame(&mut f).enabled("Retry"));
    change(&mut f, |app| app.busy = false);
    assert!(frame(&mut f).enabled("Retry"));
    change(&mut f, |app| {
        app.page = Page::Installed;
        app.search_due = Some(Instant::now());
    });
    assert!(frame(&mut f).enabled("Retry"));
    click(&mut f, "Retry");
    read(&f, |app| {
        assert!(app.busy && !app.ui.checks_open);
        assert_eq!(app.report.phase, "loading");
    });
}

fn picker(page: Page) -> App {
    let mut app = app(page);
    for source in &mut app.catalog {
        if matches!(source.source.as_str(), "apt" | "flatpak") {
            source
                .capabilities
                .extend(["installed", "clean"].map(str::to_owned));
        }
    }
    app.ui.picker_open = true;
    app
}

#[test]
fn duplicates_filter_only_rebuilds_the_loaded_rows_and_survives_reopening() {
    let mut app = picker(Page::Installed);
    app.c().set_rows(json!([
        {"kind":"package","source":"apt","name":"unique","installed":"1"},
        {"kind":"package","source":"flatpak","name":"duplicate","installed":"2","same_app_from":["apt"]}
    ]).to_string().into());
    app.react();
    let mut f = Fixture::new(app, SIZE);
    assert_eq!(read(&f, |app| app.items.len()), 2);
    click(&mut f, "Only duplicates");
    read(&f, |app| {
        assert!(app.duplicates_only && app.ui.picker_duplicates);
        assert!(!app.busy && app.page_sources.is_empty());
        assert_eq!(app.items.len(), 1);
        assert_eq!(app.shown_rows()[app.items[0].raw].name, "duplicate");
    });
    f.keys("escape");
    change(&mut f, |app| {
        app.ui.picker_search = "stale".into();
        app.ui.picker_duplicates = false;
        open_picker(app);
        assert!(app.ui.picker_focus && app.ui.picker_search.is_empty());
    });
    assert_eq!(frame(&mut f).control("Only duplicates")["toggled"], "True");
    click(&mut f, "Only duplicates");
    assert_eq!(read(&f, |app| app.items.len()), 2);
    click(&mut f, "Only duplicates");
    change(&mut f, clear_filter);
    read(&f, |app| {
        assert!(!app.duplicates_only && !app.ui.picker_duplicates);
        assert_eq!(app.items.len(), 2);
        assert!(!app.busy);
    });
    change(&mut f, |app| {
        app.c().set_rows("[]".into());
        app.react();
    });
    assert!(!frame(&mut f).text("Only duplicates"));
    change(&mut f, |app| app.duplicates_only = true);
    assert!(frame(&mut f).text("Only duplicates"));
}

#[test]
fn picker_reloads_only_for_source_changes_and_never_unchecks_the_last_usable_one() {
    let mut f = Fixture::new(picker(Page::Installed), SIZE);
    let both = HashSet::from(["apt".to_owned(), "flatpak".to_owned()]);
    assert_eq!(read(&f, |app| app.ui.picker_draft.clone()), both);
    click(&mut f, "Flatpak");
    let apt = HashSet::from(["apt".to_owned()]);
    read(&f, |app| {
        assert!(app.busy);
        assert_eq!(app.page_sources[&Page::Installed], apt);
        assert_eq!(app.ui.picker_draft, apt);
    });
    let one = frame(&mut f);
    assert!(!one.enabled("APT"));
    assert!(one.enabled("Flatpak"));
    assert_eq!(one.control("APT")["toggled"], "True");
    assert_eq!(one.control("Flatpak")["toggled"], "False");
    click(&mut f, "APT");
    assert_eq!(read(&f, |app| app.ui.picker_draft.clone()), apt);
    click(&mut f, "Flatpak");
    read(&f, |app| {
        assert_eq!(app.ui.picker_draft, both);
        assert!(app.page_sources.is_empty());
    });
    release_after(&mut f, "APT", |app| {
        app.page_sources.insert(Page::Installed, apt.clone());
    });
    assert_eq!(
        read(&f, |app| app.page_sources.get(&Page::Installed).cloned()),
        Some(apt)
    );
    change(&mut f, clear_filter);
    assert_eq!(read(&f, |app| app.ui.picker_draft.clone()), both);
}

#[test]
fn clear_and_apply_keep_installed_preferences_separate_from_other_pages() {
    let mut app = picker(Page::Clean);
    app.enabled = HashSet::from(["apt".into()]);
    app.duplicates_only = true;
    app.ui.picker_duplicates = false;
    app.page_sources
        .insert(Page::Installed, HashSet::from(["apt".into()]));
    app.page_sources
        .insert(Page::Clean, HashSet::from(["flatpak".into()]));
    app.ui.picker_draft = picker_sources(&app, Page::Clean);
    apply_picker(&mut app, Page::Clean);
    assert!(app.duplicates_only && !app.busy);
    clear_filter(&mut app);
    assert!(app.busy && app.duplicates_only);
    assert!(app.page_sources.contains_key(&Page::Installed));
    assert!(!app.page_sources.contains_key(&Page::Clean));
    let mut f = Fixture::new(app, SIZE);
    let clean = frame(&mut f);
    assert!(clean.enabled("Flatpak"));
    assert_eq!(clean.control("Flatpak")["toggled"], "True");
    assert!(!clean.text("Only duplicates"));
    change(&mut f, |app| {
        app.page = Page::Installed;
        app.duplicates_only = false;
        clear_filter(app);
    });
    let installed = frame(&mut f);
    assert!(!installed.enabled("Flatpak"));
    assert_eq!(
        installed.control("Flatpak")["description"],
        "Turned off in Settings"
    );
}

#[test]
fn picker_search_distinguishes_unavailable_unsupported_and_disabled_sources() {
    let mut app = picker(Page::Search);
    app.enabled.remove("flatpak");
    let catalog = std::mem::take(&mut app.catalog);
    app.ui.picker_focus = true;
    let mut f = Fixture::new(app, SIZE);
    assert!(frame(&mut f).text("Checking sources…"));
    change(&mut f, |app| app.catalog = catalog);
    let initial = frame(&mut f);
    assert_eq!(
        initial.control("Flatpak")["description"],
        "Turned off in Settings"
    );
    assert_eq!(
        initial.control("AppImage")["description"],
        "Not supported in this view"
    );
    assert!(!initial.enabled("AppImage") && !initial.enabled("Flatpak"));
    assert!(f.cx.debug_bounds("Snap").is_none());
    f.cx.simulate_input("snap");
    f.draw();
    assert!(f.cx.debug_bounds("APT").is_none());
    click(&mut f, "Show unavailable (1)");
    let unavailable = frame(&mut f);
    assert_eq!(unavailable.control("Snap")["description"], "Snap packages");
    assert!(!unavailable.enabled("Snap"));
    change(&mut f, |app| app.ui.picker_search = "  FlAtPaK  ".into());
    assert!(f.cx.debug_bounds("Snap").is_none());
    assert!(f.cx.debug_bounds("Flatpak").is_some());
    click(&mut f, "Hide unavailable");
    let filtered = frame(&mut f);
    assert!(!filtered.text("Hide unavailable") && !filtered.text("Show unavailable (0)"));
    assert!(!read(&f, |app| app.ui.picker_unavailable));
}

fn activity(entries: Value) -> App {
    let mut app = app(Page::Installed);
    app.drawer_open = true;
    app.c().set_activity(entries.to_string().into());
    app.react();
    app
}

#[test]
fn newest_entry_comes_first_and_each_header_expands_only_its_own_details() {
    let mut f = Fixture::new(
        activity(json!([
            {"id":10, "labels":["Plain"], "state":"queued"},
            {"id":11, "labels":["Timed"], "state":"finished", "started_at":1, "finished_at":61},
            {"id":12, "labels":["Log only"], "state":"failed", "log":["first", "second"], "output":"old log"},
            {"id":13, "labels":["Automatic clean", "Remove caches"], "frontend":"auto", "state":"queued", "reasons":["Waiting", "Busy"]}
        ])),
        SIZE,
    );
    let before = frame(&mut f);
    assert!(before.text("and 1 more") && before.text("Failed") && before.text("Queued"));
    assert!(!before.text("Completed") && !before.text("Copy output"));
    assert!(before.0.iter().any(|node| node["value"]
        .as_str()
        .is_some_and(|v| v.starts_with("Automatic, "))));
    assert!(!before.enabled("Plain"));
    let newest = f.cx.debug_bounds("Automatic clean").expect("newest");
    let oldest = f.cx.debug_bounds("Plain").expect("oldest");
    assert!(newest.bottom() < oldest.top());
    click(&mut f, "Plain");
    assert!(read(&f, |app| app.expanded.is_empty()));
    click(&mut f, "Automatic clean");
    let expanded = frame(&mut f);
    assert_eq!(expanded.control("Automatic clean")["expanded"], true);
    assert!(expanded.text("Waiting") && expanded.text("Remove caches: Busy"));
    assert!(!expanded.text("Copy output"));
    click(&mut f, "Log only");
    assert_eq!(
        read(&f, |app| app.expanded.clone()),
        HashSet::from([12, 13])
    );
    click(&mut f, "Copy output");
    assert_eq!(clipboard(&mut f), "first\nsecond");
    click(&mut f, "Log only");
    assert_eq!(read(&f, |app| app.expanded.clone()), HashSet::from([13]));
    assert!(!frame(&mut f).text("Copy output"));
    click(&mut f, "Timed");
    let timed = frame(&mut f);
    assert!(timed.0.iter().any(|node| node["value"]
        .as_str()
        .is_some_and(|v| v.starts_with("Finished ") && v.ends_with("took 1 min 0 s"))));
    // Deliver the controller's next history revision. The click must
    // consume it through App::react even without a native activity store.
    release_after(&mut f, "Cancel queued", |app| {
        app.c().set_activity("[]".into())
    });
    assert_eq!(read(&f, App::queued_count), 0);
    assert!(frame(&mut f).text("Nothing has run yet"));
    assert_eq!(read(&f, Dialog::current), Some(Dialog::Activity));
    click(&mut f, "Close (Esc)");
    assert_eq!(read(&f, Dialog::current), None);
}

#[test]
fn a_failure_without_history_can_be_inspected_then_dismissed() {
    let mut app = activity(json!([]));
    app.c().set_failure(json!({"kind":"error","title":"Test failed","detail":"No space","output":"Device full","retry":true}).to_string().into());
    app.react();
    let mut f = Fixture::new(app, SIZE);
    let closed = frame(&mut f);
    assert!(closed.text("Test failed") && closed.text("No space"));
    assert!(!closed.text("Device full") && !closed.text("Nothing has run yet"));
    assert!(!closed.text("Cancel queued"));
    assert!(closed.enabled("Retry"));
    // A synthetic failure has no native retry job. Publish the transition
    // to busy and check that the listener consumes it on release.
    release_after(&mut f, "Retry", |app| app.c().set_busy(true));
    assert!(read(&f, |app| app.busy));
    assert!(!frame(&mut f).enabled("Retry"));
    click(&mut f, "Show output");
    let open = frame(&mut f);
    assert!(open.text("Device full"));
    assert_eq!(open.control("Hide output")["expanded"], true);
    click(&mut f, "Hide output");
    assert!(!frame(&mut f).text("Device full"));
    click(&mut f, "Show output");
    click(&mut f, "Dismiss");
    read(&f, |app| {
        assert!(app.failure.is_empty() && !app.ui.notice_output)
    });
    assert!(frame(&mut f).text("Nothing has run yet"));
    change(&mut f, |app| {
        app.failure.title = "No diagnostics".into();
        app.ui.notice_output = true;
    });
    let simple = frame(&mut f);
    assert!(simple.text("No diagnostics"));
    assert!(!simple.text("Retry") && !simple.text("Show output") && !simple.text("Hide output"));
    assert!(simple.text("Dismiss"));
}

#[test]
fn the_cancel_action_belongs_to_the_live_write() {
    let mut app = activity(json!([{"id":8,"state":"running","labels":["Updating tools"]}]));
    app.progress.activity_id = Some(7);
    app.progress.label = "Installing version 2".into();
    app.writing = true;
    let mut f = Fixture::new(app, SIZE);
    assert!(!frame(&mut f).text("Installing version 2"));
    change(&mut f, |app| {
        app.progress.activity_id = Some(8);
        app.writing = false;
    });
    let reading = frame(&mut f);
    assert!(reading.text("Installing version 2") && !reading.text("Cancel"));
    change(&mut f, |app| {
        app.writing = true;
        app.opening = true;
    });
    assert!(f.cx.debug_bounds("Cancel").expect("live cancel").left() > px(480.));
    click(&mut f, "Cancel");
    assert!(!read(&f, |app| app.opening));
}

#[test]
fn drawer_keeps_its_padding_and_page_gutter_at_both_width_boundaries() {
    let mut f = Fixture::new(
        activity(json!([{"id":1,"labels":["Example"]}])),
        [379., 600.],
    );
    let mut viewport = |width| {
        f.cx.simulate_resize(size(px(width), px(600.)));
        f.draw();
        f.root
            .read_with(&f.cx, |view, _| view.activity_list.viewport_bounds())
            .expect("drawer list")
    };
    let narrow = viewport(379.);
    let full = viewport(380.);
    assert_eq!(full.left() - narrow.left(), px(8.));
    assert_eq!(full.size.width - narrow.size.width, px(-15.));
    let capped = viewport(519.);
    let inset = viewport(520.);
    assert_eq!(capped.size.width - inset.size.width, px(8.));
    assert_eq!(inset.left() - capped.left(), px(9.));
    assert_eq!(viewport(528.).size.width, capped.size.width);
}

#[test]
fn activity_shortcut_only_closes_the_drawer_with_the_platform_modifier() {
    let mut f = Fixture::new(activity(json!([])), SIZE);
    f.root
        .update(&mut f.cx, |view, _, _| {
            assert!(!view.dialog_key(Dialog::Activity, "end", false, false, false));
            assert!(!view.dialog_key(Dialog::Activity, "j", false, false, false));
            assert!(!view.dialog_key(Dialog::Activity, "x", true, false, false));
            assert!(view.app.drawer_open);
        })
        .expect("empty drawer keys");
    f.keys("ctrl-j");
    assert_eq!(read(&f, Dialog::current), None);
}

#[test]
fn lists_scroll_by_scaled_lines_and_nine_tenths_of_the_viewport_only_when_visible() {
    let entries: Vec<_> = (1..=80)
        .map(|id| json!({"id":id,"state":"finished","labels":[format!("Task {id}")]}))
        .collect();
    let mut app = activity(entries.into());
    app.settings.text_size = TextSize::Larger;
    let mut f = Fixture::new(app, SIZE);
    for (dialog, row) in [(Dialog::Activity, 66.), (Dialog::Confirm, 38.)] {
        if dialog == Dialog::Confirm {
            change(&mut f, |app| {
                let items = (1..=80)
                    .map(|id| model::ConfirmItem {
                        title: format!("Package {id}"),
                        ..Default::default()
                    })
                    .collect();
                app.confirmation = Some(model::Confirmation {
                    items,
                    ..Default::default()
                });
                app.confirm_open = true;
            });
            f.root
                .update(&mut f.cx, |view, _, _| {
                    assert!(!view.dialog_key(dialog, "down", false, false, false));
                })
                .expect("collapsed review");
            click(&mut f, "Show details");
        }
        f.root
            .update(&mut f.cx, |view, _, _| {
                let list = if dialog == Dialog::Activity {
                    view.activity_list.clone()
                } else {
                    view.confirmation_list.clone()
                };
                assert_eq!(list.item_count(), 80);
                let page = list.viewport_bounds().size.height * 0.9;
                let line = px(row * 1.25);
                assert!(page > line);
                let offset = || -list.scroll_px_offset_for_scrollbar().y;
                for (key, command, alt) in [
                    ("down", true, false),
                    ("down", false, true),
                    ("j", false, false),
                ] {
                    assert!(!view.dialog_key(dialog, key, command, alt, false));
                    assert_eq!(offset(), px(0.));
                }
                for (key, expected) in [
                    ("down", line),
                    ("pagedown", line + page),
                    ("up", page),
                    ("pageup", px(0.)),
                    (
                        "end",
                        list.max_offset_for_scrollbar().y + list.viewport_bounds().size.height,
                    ),
                    ("home", px(0.)),
                ] {
                    assert!(view.dialog_key(dialog, key, false, false, false));
                    assert!(
                        (offset() - expected).abs() < px(0.01),
                        "{dialog:?} {key}: {:?} instead of {expected:?}",
                        offset()
                    );
                }
            })
            .expect("scroll position before layout remeasures rows");
    }
}

// The list requests its rows during layout, after the parent has built
// the drawer. Losing an entry in that interval must leave an empty slot.
#[gpui::test]
fn a_shorter_history_at_layout_time_does_not_reuse_the_removed_row(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    struct ShrinkingHistory(gpui::Entity<Window>);

    impl Render for ShrinkingHistory {
        fn render(
            &mut self,
            window: &mut NativeWindow,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            self.0.update(cx, |view, cx| {
                view.width = 700.;
                view.app.activity.truncate(1);
                view.app.activity.push(model::Activity {
                    id: 2,
                    labels: vec!["Removed".into()],
                    ..Default::default()
                });
                let drawer = view.activity_drawer(window, cx);
                view.app.activity.pop();
                drawer
            })
        }
    }

    cx.update(crate::setup);
    let app = activity(json!([{"id":1,"labels":["Survives"]}]));
    let view = gpui::AppContext::new(cx, |cx| Window::new(app, cx));
    let (_, display) = cx.add_window_view(|_, _| ShrinkingHistory(view.clone()));
    assert!(display.debug_bounds("Survives").is_some());
    assert!(display.debug_bounds("Removed").is_none());
    view.read_with(display, |view, _| {
        assert_eq!(view.activity_list.item_count(), 2);
        assert_eq!(view.app.activity.len(), 1);
    });
}

#[test]
fn activity_overlay_slides_in_from_the_right_and_stops_requesting_frames() {
    let mut app = activity(json!([{"id":1,"labels":["Example"]}]));
    app.platform.set_system_motion(false);
    app.page_changed -= Duration::from_secs(1);
    let mut f = Fixture::new(app, SIZE);
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.activity_list.clone())
        .expect("drawer");
    check_overlay_motion(&mut f, px(480.), point(px(28.), px(0.)), |_| {
        list.viewport_bounds()
    });
}

#[test]
fn screenshots_leave_room_for_the_header_and_stop_growing_at_full_size() {
    let mut app = app(Page::Installed);
    app.ui.screenshot = Some((String::new(), "Preview".into()));
    let mut f = Fixture::new(app, SIZE);
    for (height, image) in [(600., 420.), (860., 680.), (960., 680.)] {
        f.cx.simulate_resize(size(px(960.), px(height)));
        f.draw();
        f.root
            .read_with(&f.cx, |view, _| {
                let body = &view.modal_scroll;
                let bounds = body.bounds_for_item(0).expect("image");
                assert_eq!(bounds.size.height, px(image));
                assert_eq!(body.max_offset().y, px(0.));
            })
            .expect("screenshot");
    }
}

#[test]
fn review_reserves_space_for_output_and_indents_items_under_their_source_icon() {
    let mut f = Fixture::new(
        review(json!({
            "items":[
                {"title":"Standalone","icon_name":"dnf","preview":"First command"},
                {"title":"Grouped","group":"Arch","icon_name":"pacman","preview":"Second command"}
            ],
            "details":"More output"
        })),
        SIZE,
    );
    let shown = frame(&mut f);
    assert!(shown.text("Arch") && shown.text("More output"));
    // GPUI can split a rounded outline into several clipped quads. Each
    // monogram has one bounds rectangle across all those fragments.
    let muted = f
        .root
        .read_with(&f.cx, |v, _| v.skin.palette.muted)
        .expect("review skin");
    f.cx.update(|window, _| {
        let scale = window.scale_factor();
        let icon = |side| {
            let mut frames = window
                .rendered_scene()
                .quads
                .iter()
                .filter(|q| {
                    q.bounds.size == size(px(side), px(side)).scale(scale)
                        && q.border_color == muted
                        && q.border_widths.top.0 > 0.
                })
                .map(|q| q.bounds);
            let first = frames.next().expect("source monogram");
            assert!(
                frames.all(|bounds| bounds == first),
                "duplicate source icon"
            );
            first
        };
        let standalone = icon(17.);
        let group = icon(16.);
        assert!(standalone.bottom() < group.top());
        assert_eq!(group.left(), standalone.left());
    });
    let standalone = f.control("First command").left();
    assert_eq!(f.control("Second command").left(), standalone + px(22.));
    let list = f
        .root
        .read_with(&f.cx, |view, _| view.confirmation_list.clone())
        .expect("review");
    // Four rows plus the output allowance, inside a one-pixel border.
    assert_eq!(list.viewport_bounds().size.height, px(236.));
    f.cx.simulate_resize(size(px(960.), px(500.)));
    f.draw();
    assert_eq!(list.viewport_bounds().size.height, px(198.));
}

#[test]
fn additional_offscreen_rows_extend_both_scroll_ranges_at_the_selected_text_size() {
    let jobs = |count| {
        (0..count)
            .map(|id| json!({"id":id,"labels":["Job"],"state":"finished"}))
            .collect::<Vec<_>>()
    };
    let changes = |count| json!({"items":vec![json!({"title":"Tool"}); count]});
    for (mut app, row) in [(activity(jobs(60).into()), 66.), (review(changes(60)), 38.)] {
        app.settings.text_size = TextSize::Larger;
        let confirm = app.confirm_open;
        let mut f = Fixture::new(app, SIZE);
        if confirm {
            click(&mut f, "Show details");
        }
        let list = f
            .root
            .read_with(&f.cx, |view, _| {
                if confirm {
                    view.confirmation_list.clone()
                } else {
                    view.activity_list.clone()
                }
            })
            .expect("open list");
        // Keep the viewport width and visible rows fixed so only the
        // unmeasured rows can change the length of the scrollbar.
        let before = list.max_offset_for_scrollbar().y;
        change(&mut f, |app| {
            if confirm {
                app.c()
                    .set_confirmation_data(changes(80).to_string().into());
            } else {
                app.c()
                    .set_activity(Value::Array(jobs(80)).to_string().into());
            }
            app.react();
        });
        let added = list.max_offset_for_scrollbar().y - before;
        assert_eq!(added, px(20. * row * 1.25));
    }
}

#[test]
fn repository_controls_stay_distinct_across_the_first_two_pairs() {
    let mut app = repositories(true, false);
    let mut third = remote("fwupd", "system", None);
    third.name = "stable".into();
    app.repositories.repositories = vec![
        remote("apt", "system", Some(500)),
        remote("flatpak", "system", None),
        third,
    ];
    let mut f = Fixture::new(app, [689., 780.]);
    let first = f.control("Raise priority");
    assert!(f.control("Remove repository").top() > first.bottom());
    f.cx.simulate_resize(size(px(691.), px(780.)));
    f.draw();
    let first = f.control("Raise priority");
    let second = f.control("Remove repository");
    assert_eq!(first.top(), second.top());
    assert!(second.left() > first.right());
    // The last Enabled checkbox starts the next row.
    assert!(f.control("Enabled").top() > second.bottom());
    click(&mut f, "Enabled");
    expect_review(&f, "Disable repository\nstable, Firmware, System");
}

#[test]
fn the_picker_hides_duplicates_for_unique_packages_and_dims_only_unavailable_choices() {
    let mut app = picker(Page::Installed);
    let rows = json!([{"kind":"package","source":"apt","name":"tool","installed":"1"}]);
    app.c().set_rows(rows.to_string().into());
    app.react();
    app.enabled.remove("flatpak");
    let mut f = Fixture::new(app, SIZE);
    let shown = frame(&mut f);
    assert!(!shown.text("Only duplicates"));
    assert!(!shown.enabled("APT") && !shown.enabled("Flatpak"));
    let palette = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("palette");
    for (source, border) in [
        ("APT", palette.accent),
        ("Flatpak", palette.strong_line.opacity(0.6)),
    ] {
        let row = f.control(source);
        f.cx.update(|window, _| {
            let scale = window.scale_factor();
            let checkbox = window
                .painted_quads()
                .into_iter()
                .find(|quad| {
                    quad.bounds.size.width.0 == 17. * scale
                        && row.scale(scale).contains(&quad.bounds.center())
                        && quad.border_widths.left.0 > 0.
                })
                .expect("checkbox border");
            assert_eq!(checkbox.border_color, border, "{source}");
        });
    }
}

#[test]
fn a_long_source_picker_keeps_its_footer_below_the_capped_scrolling_choices() {
    let mut app = picker(Page::Search);
    app.ui.picker_unavailable = true;
    let mut f = Fixture::new(app, SIZE);
    for (height, choices) in [(680., 408.), (780., 440.)] {
        f.cx.simulate_resize(size(px(960.), px(height)));
        f.draw();
        let start = f.control("Find a source").center().y + px(19. + 4.);
        let end = f.control("Hide unavailable").top() - px(12.);
        assert!((end - start - px(choices)).abs() < px(0.1));
    }
}

#[test]
fn drawer_cancel_accepts_progress_but_rejects_a_replacement_write_or_queue() {
    let publish = |app: &mut App, id, queued, bytes| {
        let history = json!([
            {"id":queued,"state":"queued","labels":["Waiting"]},
            {"id":id,"state":"running","labels":["Installing"]}
        ]);
        let progress = json!({"activity_id":id,"transferred":bytes,"transfer_total":100});
        app.c().set_activity(history.to_string().into());
        app.c().set_progress(progress.to_string().into());
        app.react();
    };
    let cases = [(9, 1, 10, false), (8, 2, 10, false), (8, 1, 20, true)];
    for redraw in [false, true] {
        for (id, queued, bytes, cancel) in cases {
            let mut app = activity(json!([]));
            app.c().set_writing(true);
            publish(&mut app, 8, 1, 10);
            // App::cancel clears this even without a native worker.
            app.opening = true;
            let mut f = Fixture::new(app, SIZE);
            let update = |app: &mut App| publish(app, id, queued, bytes);
            if redraw {
                let at = f.control("Cancel").center();
                f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
                change(&mut f, update);
                assert!(f.control("Cancel").contains(&at));
                f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
                f.draw();
            } else {
                release_after(&mut f, "Cancel", update);
            }
            assert_eq!(
                !read(&f, |app| app.opening),
                cancel,
                "redraw={redraw}, job={id}, queue={queued}"
            );
            if !cancel {
                click(&mut f, "Cancel");
                assert!(!read(&f, |app| app.opening));
            }
        }
    }
}
