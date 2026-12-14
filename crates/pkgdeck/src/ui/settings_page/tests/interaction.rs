use super::*;
use crate::ui::scene::{Fixture, Scratch};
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

// The synthetic font has no glyph pixels. Inherited underlines expose the
// label colours in the same positions as the text.
fn underlined(mut f: Fixture) -> (Fixture, Palette) {
    struct Underlined(gpui::Entity<Window>);
    impl Render for Underlined {
        fn render(&mut self, _: &mut NativeWindow, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().underline().child(self.0.clone())
        }
    }

    let palette = f
        .root
        .read_with(&f.cx, |view, _| view.skin.palette)
        .expect("settings palette");
    let view = f.root.root(&mut f.cx).expect("settings view");
    f.cx.update(|window, cx| {
        window.replace_root(cx, |_, _| Underlined(view));
    });
    f.draw();
    (f, palette)
}

#[track_caller]
fn text_width(cx: &mut VisualTestContext, selector: &'static str, ink: Hsla) -> Pixels {
    let bounds = cx.debug_bounds(selector).expect("labelled control");
    cx.update(|window, _| {
        let area = bounds.scale(window.scale_factor());
        let line = window
            .painted_underlines()
            .into_iter()
            .find(|line| area.contains(&line.bounds.center()) && line.color == ink)
            .unwrap_or_else(|| panic!("missing {ink:?} text in {selector}"));
        px(line.bounds.size.width.0 / window.scale_factor())
    })
}

#[test]
fn narrow_tabs_shrink_the_long_label_and_keep_the_short_label_at_full_size() {
    let (mut fixture, palette) = underlined(Fixture::new(settings(Tab::Appearance), [410., 900.]));
    let cx = &mut fixture.cx;
    let tab = cx.debug_bounds("Settings-Appearance").expect("long tab");
    let long = text_width(cx, "Settings-Appearance", palette.ink);
    let short = text_width(cx, "Settings-Clean", palette.muted);
    assert!((tab.size.width - long - px(6.)).abs() < px(2.));
    assert!((short - px(40.5)).abs() < px(1.));
}

#[test]
fn aqua_marks_the_selected_tab_with_the_blue_button_and_contrasting_text() {
    let mut app = settings(Tab::Updates);
    app.settings.style = Style::Aqua;
    app.settings.accent = Accent::Blue;
    let (mut fixture, palette) = underlined(fixture(app));
    let cx = &mut fixture.cx;
    assert!(text_width(cx, "Settings-Updates", palette.accent_ink) > px(0.));
    assert!(text_width(cx, "Settings-Clean", palette.muted) > px(0.));
    for (selector, selected) in [("Settings-Updates", true), ("Settings-Clean", false)] {
        let tab = cx.debug_bounds(selector).expect("tab");
        cx.update(|window, _| {
            let area = tab.scale(window.scale_factor());
            let blue_edge = Hsla::from(gpui::rgb(0x45457e));
            assert_eq!(
                window
                    .painted_quads()
                    .iter()
                    .any(|q| area.contains(&q.bounds.center()) && q.border_color == blue_edge),
                selected,
                "{selector}"
            );
        });
    }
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
    let slider = bounds(&mut f, "Check every-slider");
    assert_eq!(slider.size.width, px(302.));
    let minutes = bounds(&mut f, "Check every-Minutes");
    let weeks = bounds(&mut f, "Check every-Weeks");
    assert!((weeks.right() - slider.right()).abs() < px(1.));
    // The fixture font advances 7.2 points per letter at 12 points.
    // Each label gets six points of padding on both sides before scaling.
    let available = weeks.right() - minutes.left();
    let total: f32 = 21. * 7.2 + 4. * 12.;
    let expected = available * ((7. * 7.2 + 12.) / total);
    assert!((minutes.size.width - expected).abs() < px(1.));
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

fn quit_before_repaint(f: &mut Fixture) {
    f.root
        .update(&mut f.cx, |view, _, _| view.app.quit())
        .expect("quit before repaint");
}

#[test]
fn settings_ignore_a_switch_release_after_quit() {
    let mut f = fixture(settings(Tab::Updates));
    let at = bounds(&mut f, "Background checks").center();
    let original = read(&f, |app| app.settings.background_mode);
    f.cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    quit_before_repaint(&mut f);
    f.cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(read(&f, |app| app.settings.background_mode), original);
}

#[test]
fn settings_ignore_a_slider_press_after_quit() {
    let mut f = fixture(settings(Tab::Appearance));
    let slider = bounds(&mut f, "Roundness-slider");
    let end = point(slider.right() - px(1.), slider.center().y);
    let original = read(&f, |app| app.settings.roundness);
    quit_before_repaint(&mut f);
    f.cx.simulate_mouse_down(end, MouseButton::Left, Modifiers::none());
    read(&f, |app| {
        assert_eq!(app.settings.roundness, original);
        assert!(!app.dragging);
    });
}

#[test]
fn settings_ignore_a_slider_drag_after_quit() {
    let mut f = fixture(settings(Tab::Appearance));
    let slider = bounds(&mut f, "Roundness-slider");
    let start = slider.center();
    let end = point(slider.right() - px(1.), start.y);
    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let original = read(&f, |app| app.settings.roundness);
    quit_before_repaint(&mut f);
    f.cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    assert_eq!(read(&f, |app| app.settings.roundness), original);
    f.cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    assert_eq!(read(&f, |app| app.settings.roundness), original);
}

#[test]
fn settings_ignore_a_switch_key_release_after_quit() {
    for quit in [false, true] {
        let mut f = fixture(settings(Tab::Updates));
        click(&mut f, "Background checks");
        let original = read(&f, |app| app.settings.background_mode);
        f.keys("space");
        assert_eq!(read(&f, |app| app.settings.background_mode), original);
        if quit {
            quit_before_repaint(&mut f);
        }
        f.cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").expect("space"),
        });
        assert_eq!(
            read(&f, |app| app.settings.background_mode),
            if quit { original } else { !original }
        );
    }
}

#[test]
fn quitting_during_a_slider_drag_ignores_release_outside_the_window() {
    let mut f = fixture(settings(Tab::Appearance));
    let start = bounds(&mut f, "Roundness-slider").center();
    f.cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let original = read(&f, |app| app.settings.roundness);
    quit_before_repaint(&mut f);
    f.cx.simulate_mouse_up(
        point(px(-30.), start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    assert_eq!(read(&f, |app| app.settings.roundness), original);
}
