use super::*;
use crate::ui::scene::Fixture;
use gpui::{point, px, Bounds, Modifiers, MouseButton, Pixels};
use serde_json::{json, Value};

mod colours;
mod projects;
mod updates;

fn settings(tab: Tab) -> App {
    let mut app = app();
    app.page = model::Page::Settings;
    app.ui.settings_tab = tab;
    app.ui.settings.projects = Some(ProjectSettings::default());
    app.settings.automatic_style = false;
    app.settings.style = Style::Modern;
    app.settings.appearance = Appearance::Light;
    app.settings.reduce_motion = true;
    app.settings.setup_asked = true;
    app.platform.record_links();
    app.platform.record_notifications();
    app
}

fn fixture(app: App) -> Fixture {
    Fixture::new(app, [1200., 2200.])
}

fn read<R>(f: &Fixture, check: impl FnOnce(&App) -> R) -> R {
    f.root
        .read_with(&f.cx, |view, _| check(&view.app))
        .expect("read Settings")
}

fn update(f: &mut Fixture, edit: impl FnOnce(&mut App)) {
    f.root
        .update(&mut f.cx, |view, _, cx| {
            edit(&mut view.app);
            cx.notify();
        })
        .expect("edit Settings fixture");
    f.draw();
}

#[track_caller]
fn bounds(f: &mut Fixture, selector: &'static str) -> Bounds<Pixels> {
    f.cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing control {selector}"))
}

#[track_caller]
fn click(f: &mut Fixture, selector: &'static str) {
    let at = bounds(f, selector).center();
    f.cx.simulate_click(at, Modifiers::none());
    f.draw();
}

fn replace(f: &mut Fixture, name: &'static str, text: &str) {
    f.root
        .update(&mut f.cx, |view, _, cx| {
            view.inputs[&Field::Setting(name)].update(cx, crate::ui::input::Input::select_all);
        })
        .expect("select field contents");
    f.cx.simulate_input(text);
    f.draw();
}

fn has(f: &mut Fixture, role: &str, label: &str) -> bool {
    let json =
        f.cx.update(|window, _| window.debug_a11y_tree_json())
            .expect("accessibility active");
    let tree: Value = serde_json::from_str(&json).expect("frame");
    tree["nodes"]
        .as_object()
        .expect("nodes")
        .values()
        .any(|node| {
            let aria = &node["aria"];
            aria["role"] == role && aria["label"] == label
        })
}

fn actionable(node: &Value, action: &str) -> bool {
    node["on_action"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|a| a == action))
}

#[test]
fn tab_arrows_move_focus_with_selection_and_stop_at_both_ends() {
    let mut f = fixture(settings(Tab::Appearance));
    click(&mut f, "Settings-Appearance");
    for (key, expected) in [
        ("left", Tab::Appearance),
        ("right", Tab::Updates),
        ("down", Tab::Sources),
        ("right", Tab::Clean),
        ("down", Tab::About),
        ("right", Tab::About),
        ("left", Tab::Clean),
        ("up", Tab::Sources),
        ("left", Tab::Updates),
        ("up", Tab::Appearance),
    ] {
        f.keys(key);
        f.draw();
        assert_eq!(read(&f, |app| app.ui.settings_tab), expected, "{key}");
        assert!(has(&mut f, "TabPanel", expected.name()));
        for tab in Tab::ALL {
            assert_eq!(
                aria(&mut f.cx, "Tab", tab.name())["selected"],
                tab == expected
            );
        }
    }
}

#[test]
fn page_keys_scroll_nine_tenths_of_the_panel_and_preserve_other_tabs() {
    let mut f = Fixture::new(settings(Tab::Updates), [940., 460.]);
    let scroll = f
        .root
        .read_with(&f.cx, |view, _| {
            view.settings_scroll[Tab::Updates as usize].clone()
        })
        .expect("Updates panel");
    click(&mut f, "Check every-slider");
    let interval = read(&f, |app| app.settings.check_interval);
    let distance = scroll.bounds().size.height * 0.9;
    assert!(scroll.max_offset().y > distance);
    assert_eq!(scroll.offset().y, px(0.));
    f.keys("pagedown");
    f.draw();
    assert!((scroll.offset().y + distance).abs() < px(1.));
    assert_eq!(read(&f, |app| app.settings.check_interval), interval);
    f.keys("pageup");
    f.draw();
    assert!(scroll.offset().y.abs() < px(1.));
    f.keys("pagedown");
    f.draw();
    click(&mut f, "Settings-About");
    assert!((scroll.offset().y + distance).abs() < px(1.));
    f.root
        .read_with(&f.cx, |view, _| {
            assert_eq!(view.settings_scroll[Tab::About as usize].offset().y, px(0.));
        })
        .expect("About panel");
}

#[test]
fn about_exposes_the_version_and_platform_shortcuts_and_opens_the_project() {
    let mut f = fixture(settings(Tab::About));
    let version = read(&f, |app| app.ctl.version().to_string());
    assert!(has(
        &mut f,
        "Group",
        &format!("PkgDeck {version}. Made with love by astro")
    ));
    assert_eq!(aria(&mut f.cx, "Heading", "Keyboard shortcuts")["level"], 2);
    assert!(!has(&mut f, "Heading", ""));
    for (name, standard, mac) in [
        ("Update selected", "Ctrl+Shift+U", "⇧⌘U"),
        ("Settings", "Ctrl+,", "⌘,"),
        ("Select result", "↑ / ↓", "↑ / ↓"),
    ] {
        let shortcut = aria(&mut f.cx, "Group", name);
        let expected = if cfg!(target_os = "macos") {
            mac
        } else {
            standard
        };
        assert_eq!(shortcut["value"], expected);
        assert_eq!(shortcut["keyboard_shortcut"], expected);
    }
    click(&mut f, "GitHub");
    assert_eq!(
        read(&f, |app| app.platform.opened()),
        ["https://github.com/astrovm/PkgDeck"]
    );
}

#[test]
fn interval_editor_displays_the_selected_unit_and_restores_invalid_drafts() {
    let mut app = settings(Tab::Updates);
    app.settings.check_interval = 120;
    let mut f = fixture(app);
    let number =
        |f: &mut Fixture| aria(&mut f.cx, "TextInput", "Check every, number")["value"].clone();
    assert_eq!(number(&mut f), "2");
    click(&mut f, "Check every-Days");
    assert_eq!(read(&f, |app| app.settings.check_interval), 2880);
    assert_eq!(number(&mut f), "2");
    click(&mut f, "Check every-field");
    replace(&mut f, "Check every", "9");
    assert_eq!(number(&mut f), "9");
    assert_eq!(read(&f, |app| app.settings.check_interval), 2880);
    click(&mut f, "Check every-Days");
    assert_eq!(number(&mut f), "2");
    f.keys("left");
    f.draw();
    assert_eq!(read(&f, |app| app.settings.check_interval), 120);
    assert_eq!(aria(&mut f.cx, "RadioButton", "Hours")["toggled"], "True");
    f.root
        .update(&mut f.cx, |view, _, cx| {
            let before = view.app.settings.clone();
            let wait = view.app.release_wait.clone();
            view.setting_changed("not a setting", "30", cx);
            assert_eq!(view.app.settings, before);
            assert_eq!(view.app.release_wait, wait);
            assert_eq!(view.app.ui.settings.units, [Some(1), None, None]);
        })
        .expect("unknown setting");
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pkgdeck-settings-{name}-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&dir).expect("new settings directory");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).expect("remove temporary settings");
    }
}
