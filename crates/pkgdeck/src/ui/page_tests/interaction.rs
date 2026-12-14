//! Render just the details pane so the list, toolbar and dialog buttons cannot
//! receive a click intended for a package action with the same accessible name.
use super::*;
use crate::{
    app::ReviewOn,
    settings::{Appearance, Style},
    ui::scene::app_with,
};
use gpui::{px, size, Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
use serde_json::Value;
use std::time::Duration;

#[path = "content.rs"]
mod content;
#[path = "editors.rs"]
mod editor_tests;

fn selected(page: Page, rows: Value) -> App {
    let mut app = app_with(page, Style::Modern, Appearance::Dark, rows);
    app.refresh_items();
    app.choose(0, true);
    app.details.package = Some(app.selected_row().expect("visible fixture row").clone());
    app
}

fn installed(source: &str) -> App {
    selected(
        Page::Installed,
        json!([{
            "kind":"package", "source":source, "name":"fixture", "installed":"1.0"
        }]),
    )
}

fn appimage() -> App {
    let mut app = installed("appimage");
    // Populate the same per-row cache as Window::detail, then deliver fake
    // file data. No installed package exists in the synthetic controller.
    app.app_info(0, &app.rows[0].identity());
    app.app_file = AppFile {
        path: "/Applications/Demo.AppImage".into(),
        folder: Some("/Applications/App Images".into()),
        ..Default::default()
    };
    app
}

fn opened(data: Details) -> App {
    let mut app = installed("apt");
    app.opened = Some(data);
    app
}

struct DetailHost {
    view: Entity<Window>,
    narrow: bool,
    scroll: ScrollHandle,
    gallery: ScrollHandle,
    entered: Option<Entity<Instant>>,
}

impl Render for DetailHost {
    fn render(&mut self, window: &mut NativeWindow, cx: &mut Context<Self>) -> impl IntoElement {
        self.view.update(cx, |view, cx| {
            view.prepare(window);
            view.app.refresh_items();
            // The test viewport is the pane itself. Account for the margins
            // and, in split mode, reserve space for a list outside that pane.
            view.list_width = 400.;
            let content = view.width
                + if self.narrow {
                    0.
                } else {
                    view.list_width + 14.
                };
            // Recompute once if including the margins crosses a breakpoint.
            view.width = content + 56.;
            view.width = content + 2. * view.margin();
            view.width += content - view.content_width();
            if window.focused(cx).is_none() {
                view.focus.focus(window, cx);
            }
            let pane = view.detail(self.narrow, window, cx);
            let app = &view.app;
            let key = match &app.opened {
                Some(data) => Some(format!(
                    "opened-{}-{}",
                    data.package.clone().unwrap_or_default().identity(),
                    data.location
                )),
                None => app
                    .selected_row()
                    .map(|row| format!("detail-{}-{}", row.identity(), row.cleanup_key)),
            };
            if let Some(key) = key {
                self.entered = (app.opened.is_some() && !app.reduce_motion()).then(|| {
                    window.use_keyed_state::<Instant>(format!("enter-{key}"), cx, |_, _| {
                        panic!("opened pane did not start its animation")
                    })
                });
                let id = format!("scroll-{key}-review-{}", app.review_on_page);
                self.scroll = window
                    .use_keyed_state::<ScrollHandle>(id, cx, |_, _| {
                        panic!("missing page scroll state")
                    })
                    .read(cx)
                    .clone();
            }
            if let Some(first) = app
                .opened
                .as_ref()
                .or_else(|| app.details_for_selection())
                .and_then(|data| data.screenshots.as_ref())
                .and_then(|shots| shots.first())
            {
                self.gallery = window
                    .use_keyed_state(format!("gallery-{}", first.url), cx, |_, _| {
                        ScrollHandle::new()
                    })
                    .read(cx)
                    .clone();
            }
            column()
                .id("detail-test")
                .size_full()
                .track_focus(&view.focus)
                .text_size(unit(14.))
                .line_height(unit(20.))
                .capture_key_down(cx.listener(Window::key_down))
                .on_key_down(|event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                })
                .child(pane)
        })
    }
}

struct Pane {
    cx: VisualTestContext,
    host: gpui::WindowHandle<DetailHost>,
    view: Entity<Window>,
    _session: crate::ui::scene::TestSession,
}

impl Pane {
    fn new(app: App) -> Self {
        Self::at(app, 500., 1200., true)
    }

    fn at(mut app: App, width: f32, height: f32, narrow: bool) -> Self {
        app.window_visible = false;
        let mut test = TestAppContext::single();
        test.update(crate::setup);
        let host = test.open_window(size(px(width), px(height)), |_, cx| {
            let view = gpui::AppContext::new(cx, |cx| Window::new(app, cx));
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            DetailHost {
                view,
                narrow,
                scroll: ScrollHandle::new(),
                gallery: ScrollHandle::new(),
                entered: None,
            }
        });
        let view = host
            .read_with(&test, |host, _| host.view.clone())
            .expect("pane");
        let mut cx = VisualTestContext::from_window(host.into(), &test);
        cx.simulate_accessibility_activation();
        let mut pane = Self {
            cx,
            host,
            view,
            _session: crate::ui::scene::TestSession::new(&test),
        };
        pane.draw();
        pane
    }

    fn draw(&mut self) {
        for _ in 0..2 {
            self.cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
            });
            self.cx.run_until_parked();
        }
    }

    fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        self.view.read_with(&self.cx, |view, _| f(&view.app))
    }

    fn change(&mut self, f: impl FnOnce(&mut App)) {
        self.view.update(&mut self.cx, |view, _| f(&mut view.app));
        self.draw();
    }

    fn scroll(&self) -> ScrollHandle {
        self.host
            .read_with(&self.cx, |host, _| host.scroll.clone())
            .expect("page scroll")
    }

    fn tree(&mut self) -> Value {
        let json = self
            .cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("accessible pane");
        serde_json::from_str(&json).expect("GPUI accessibility tree")
    }

    fn nodes(&mut self, role: &str) -> Vec<Value> {
        self.tree()["nodes"]
            .as_object()
            .expect("nodes")
            .values()
            .map(|node| &node["aria"])
            .filter(|aria| aria["role"] == role)
            .cloned()
            .collect()
    }

    fn has(&mut self, role: &str, name: &str) -> bool {
        self.nodes(role).iter().any(|aria| aria["label"] == name)
    }

    #[track_caller]
    fn node(&mut self, role: &str, name: &str) -> Value {
        let nodes = self.nodes(role);
        nodes
            .iter()
            .find(|aria| aria["label"] == name)
            .unwrap_or_else(|| panic!("missing {role} {name:?} in {nodes:?}"))
            .clone()
    }

    fn focused(&mut self) -> Value {
        let tree = self.tree();
        let id = tree["gpui_focus"].as_str().unwrap_or_default();
        tree["nodes"][id]["aria"].clone()
    }

    #[track_caller]
    fn bounds(&mut self, label: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(label)
            .unwrap_or_else(|| panic!("missing {label}"))
    }

    fn click(&mut self, label: &'static str) {
        let position = self.bounds(label).center();
        self.cx
            .simulate_mouse_move(position, None, Modifiers::default());
        self.cx.simulate_click(position, Modifiers::default());
        self.draw();
    }

    fn key(&mut self, key: &str) {
        self.cx.simulate_keystrokes(key);
        self.draw();
    }

    fn focus(&mut self, label: &str) {
        let mut seen = vec![];
        for _ in 0..24 {
            let aria = self.focused();
            if aria["label"] == label {
                return;
            }
            seen.push(aria["label"].clone());
            self.key("tab");
        }
        panic!("could not tab to {label}, visited {seen:?}");
    }

    fn activate(&mut self) {
        self.activate_after(|_| {});
    }

    // Invalidate state between the press and release, before GPUI can
    // rebuild the listener. This exercises the guards on stale controls.
    fn activate_after(&mut self, refresh: impl FnOnce(&mut App)) {
        use gpui::InputEvent;
        self.cx.simulate_keystrokes("space");
        self.cx.update(|window, cx| {
            self.view.update(cx, |view, _| refresh(&mut view.app));
            let up = gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse("space").expect("activation key"),
            };
            window.dispatch_event(up.to_platform_input(), cx);
        });
        self.draw();
    }

    fn copy(&mut self, text: &'static str) {
        self.click(text);
        self.key("secondary-a secondary-c");
        assert_eq!(
            self.cx
                .read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(text)
        );
    }
}

fn enabled(aria: &Value) -> bool {
    aria["on_action"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|a| a == "Click"))
}

#[test]
fn changes_are_blocked_during_checks_retention_or_review_but_launch_stays_available() {
    let mut app = appimage();
    app.rows[0].update = "available".into();
    app.rows[0].candidate = Some("2.0".into());
    app.rows[0].adopt_with = Some("appimage".into());
    app.details.data = Some(AppData::default());
    let mut pane = Pane::new(app);
    assert!(pane.has("Label", "2.0"));
    assert!(pane.has("Label", "from 1.0"));
    for (checking, retained, reviewing, allowed) in [
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
        (false, false, false, true),
    ] {
        pane.change(|app| {
            app.checking_updates = checking;
            app.retained = retained.then(|| app.rows.clone());
            app.review_on_page = reviewing;
            assert_eq!(may_change(app), allowed);
        });
        for label in ["Update", "Remove", "Manage", "Move data to Trash"] {
            assert_eq!(enabled(&pane.node("Button", label)), allowed, "{label}");
            pane.click(label);
            pane.read(|app| {
                assert_eq!(
                    app.active_rows.contains(&app.rows[0].identity()),
                    allowed,
                    "{label}"
                )
            });
            pane.change(|app| app.active_rows.clear());
        }
        assert_eq!(enabled(&pane.node("Button", "Back")), !reviewing);
        assert!(enabled(&pane.node("Button", "Launch")));
    }
    pane.click("Launch");
    assert!(pane.has("Alert", "Nothing to start."));
    pane.click("Back");
    pane.read(|app| {
        assert!(!app.page_open);
        assert!(app.ui.focus_list);
        assert!(app.selected.is_some());
    });
}

#[test]
fn selected_and_opened_flatpak_actions_target_their_own_scope() {
    let app = selected(
        Page::Installed,
        json!([
            {"kind":"package","name":"demo","source":"flatpak","scope":"user","installed":"u"},
            {"kind":"package","name":"demo","source":"flatpak","scope":"system","installed":"s"}
        ]),
    );
    let mut pane = Pane::at(app, 940., 800., false);
    assert!(pane.has("RadioGroup", "Flatpak installation"));
    for (name, system) in [("System", true), ("User", false), ("System", true)] {
        pane.click(name);
        pane.read(|app| {
            assert_eq!(
                app.selected_row().expect("chosen copy").is_flatpak_system(),
                system
            )
        });
        assert_eq!(pane.node("RadioButton", name)["toggled"], "True");
        assert!(pane.has("Label", if system { "s" } else { "u" }));
    }
    pane.change(|app| {
        app.settings.opened_flatpaks_for_system = false;
        app.opened = Some(Details {
            package: Some(package("flatpak")),
            flatpak_scope: "user".into(),
            action: "Update".into(),
            launchable: true,
            ..Default::default()
        });
    });
    assert_eq!(pane.node("RadioButton", "System")["toggled"], "False");
    pane.click("User");
    assert!(!pane.read(|app| app.settings.opened_flatpaks_for_system));
    pane.click("System");
    assert!(pane.read(|app| app.settings.opened_flatpaks_for_system));
    pane.click("Update");
    pane.read(|app| {
        assert_eq!(app.review_on, ReviewOn::Page("opened".into()));
        assert!(app.active_rows.is_empty());
    });
    pane.click("Back");
    assert!(pane.read(|app| app.opened.is_none() && app.page_open));
    pane.click("Close");
    assert!(!pane.read(|app| app.page_open));
}

#[test]
fn temporary_launch_and_install_never_act_on_the_underlying_selection() {
    let mut row = package("appimage");
    row.installed = None;
    row.candidate = Some("3.0".into());
    let mut pane = Pane::new(opened(Details {
        package: Some(row),
        action: "Install".into(),
        runnable: true,
        more: true,
        location: "/tmp/Demo.AppImage".into(),
        ..Default::default()
    }));
    assert!(pane.has("Label", "3.0"));
    assert!(!pane.has("ProgressIndicator", "Loading package details"));
    assert_eq!(
        pane.node("Button", "Launch")["description"],
        "Start it without installing"
    );
    pane.click("Launch");
    assert!(pane.has("Alert", "Nothing to start."));
    pane.click("Install");
    assert_eq!(
        pane.read(|app| app.review_on.clone()),
        ReviewOn::Page("opened".into())
    );
    assert!(pane.read(|app| app.active_rows.is_empty()));
}

#[test]
fn progress_belongs_only_to_the_active_row_batch_target_or_opened_file() {
    let mut app = installed("apt");
    app.progress.label = "Applying fixture".into();
    app.progress.fraction = Some(0.375);
    let mut pane = Pane::new(app);
    let progress = |pane: &mut Pane| pane.has("ProgressIndicator", "Applying fixture");
    assert!(!progress(&mut pane));
    pane.change(|app| app.writing = true);
    assert!(!progress(&mut pane));
    pane.change(|app| {
        app.progress
            .targets
            .push(json!({"source":"apt","name":"fixture","architecture":""}))
    });
    assert_eq!(
        pane.node("ProgressIndicator", "Applying fixture")["numeric_value"],
        0.375
    );
    assert!(pane.has("Button", "Remove"));
    pane.change(|app| {
        app.progress.targets.clear();
        app.progress.label.clear();
        app.active_rows.insert(app.rows[0].identity());
        app.opening = true;
    });
    assert!(pane.nodes("ProgressIndicator").is_empty());
    assert!(!pane.has("Button", "Remove"));
    pane.click("Cancel");
    assert!(!pane.read(|app| app.opening));
    pane.change(|app| {
        app.writing = true;
        app.progress.label = "Applying fixture".into();
        app.active_rows.insert(app.rows[0].identity());
    });
    assert!(progress(&mut pane));
    pane.change(|app| {
        app.active_rows.clear();
        app.opened = Some(Details::default());
    });
    assert!(progress(&mut pane));
    assert!(!pane.has("Button", "Remove"));
}

#[test]
fn inline_review_blocks_navigation_and_dispatches_the_chosen_answer() {
    for (action, button, approved) in [
        ("Remove demo?", "Cancel", false),
        ("Install demo", "Install", true),
    ] {
        let mut app = installed("apt");
        app.review_on_page = true;
        app.active_rows.insert(app.rows[0].identity());
        app.confirmation = Some(model::Confirmation {
            action: action.into(),
            notes: vec!["Check this change".into()],
            changes: if approved {
                vec![]
            } else {
                vec!["Remove A".into(), "Remove B".into()]
            },
            ..Default::default()
        });
        let mut pane = Pane::new(app);
        assert!(pane.has(
            "Alert",
            if approved {
                "Install demo?"
            } else {
                "Remove demo?"
            }
        ));
        assert!(pane.has("Label", "Check this change"));
        pane.click("Back");
        assert!(pane.read(|app| app.review_on_page && app.page_open));
        if !approved {
            pane.copy("Remove A\nRemove B");
        }
        pane.click(button);
        pane.read(|app| {
            assert!(!app.review_on_page && !app.confirm_open);
            assert_eq!(app.active_rows.contains(&app.rows[0].identity()), approved);
        });
    }
}

#[test]
fn stale_manage_and_scope_buttons_ignore_a_disappearing_selection() {
    let mut app = appimage();
    app.rows[0].adopt_with = Some("appimage".into());
    let mut pane = Pane::new(app);
    pane.focus("Manage");
    pane.activate_after(App::deselect);
    pane.read(|app| {
        assert!(app.selected.is_none());
        assert!(app.active_rows.is_empty());
        assert_eq!(app.review_on, ReviewOn::Dialog);
    });
    let app = selected(
        Page::Installed,
        json!([
            {"kind":"package","name":"demo","source":"flatpak","scope":"system","installed":"1"},
            {"kind":"package","name":"demo","source":"flatpak","scope":"user","installed":"2"}
        ]),
    );
    let mut pane = Pane::new(app);
    let selected = pane.read(|app| app.selected.clone());
    assert!(pane.has("Label", "Flatpak, User and system"));
    pane.focus("User");
    pane.activate_after(|app| app.items[0].variants.retain(|&raw| raw == 0));
    assert_eq!(pane.read(|app| app.selected.clone()), selected);
    assert!(pane.nodes("RadioButton").is_empty());
    assert!(pane.has("Label", "Flatpak, System"));
}

#[test]
fn appimage_management_message_is_exclusive_to_adoptable_selected_copies() {
    let mut pane = Pane::new(appimage());
    pane.view.update(&mut pane.cx, |view, cx| {
        let mut row = package("appimage");
        for (source, adopt, opened, expected) in [
            ("appimage", true, false, 1),
            ("appimage", false, false, 0),
            ("appimage", true, true, 0),
            ("apt", true, false, 0),
        ] {
            row.source = source.into();
            row.adopt_with = adopt.then(|| "appimage".into());
            let mut parts = vec![];
            let data = Details::default();
            let origin = if opened {
                Origin::Opened(&data)
            } else {
                SELECTED
            };
            view.package_messages(&row, origin, &mut parts, cx);
            assert_eq!(
                parts.len(),
                expected,
                "{source}, adopt {adopt}, opened {opened}"
            );
        }
    });
}

#[test]
fn launch_and_upgrade_coexist_and_removal_only_collapses_for_a_launchable_copy() {
    let mut app = appimage();
    app.rows[0].update = "available".into();
    let mut pane = Pane::new(app);
    let icon = pane.bounds("Remove");
    assert_eq!(icon.size.width, icon.size.height);
    assert_eq!(pane.node("Button", "Remove")["description"], "Remove");
    pane.change(|app| app.page = Page::Updates);
    assert!(pane.has("Button", "Launch"));
    assert!(pane.has("Button", "Update"));
    assert!(!pane.has("Button", "Remove"));
    pane.click("Update");
    assert!(pane.read(|app| app.active_rows.contains(&app.rows[0].identity())));
    pane.change(|app| {
        app.page = Page::Installed;
        app.app_file.path.clear();
    });
    assert!(!pane.has("Button", "Launch"));
    assert!(pane.node("Button", "Remove")["description"].is_null());
    assert!(pane.bounds("Remove").size.width > icon.size.width);
}

#[test]
fn header_wraps_actions_at_the_space_required_for_each_button_group() {
    for (width, narrow, beside) in [
        (495., false, false),
        (496., false, true),
        (620., true, false),
    ] {
        let mut pane = Pane::at(installed("apt"), width, 820., narrow);
        let close = pane.bounds(if narrow { "Back" } else { "Close" });
        assert_eq!(
            pane.bounds("Remove").center().y == close.center().y,
            beside,
            "{width}"
        );
    }
    for (width, beside) in [(613., false), (614., true)] {
        let mut pane = Pane::at(
            opened(Details {
                package: Some(package("flatpak")),
                action: "Install".into(),
                ..Default::default()
            }),
            width,
            820.,
            true,
        );
        assert_eq!(
            pane.bounds("Install").center().y == pane.bounds("Back").center().y,
            beside,
            "{width}"
        );
    }
}

#[test]
fn compact_headers_keep_the_icon_and_move_the_title_above_the_actions() {
    let mut prior = None;
    for (width, icon) in [
        (237., 38.),
        (238., 38.),
        (307., 38.),
        (308., 52.),
        (600., 52.),
    ] {
        let mut pane = Pane::at(installed("apt"), width, 850., true);
        assert!(pane.has("Heading", "fixture"));
        let square = pane.cx.update(|window, _| {
            let edge = icon * window.scale_factor();
            window.painted_quads().into_iter().any(|quad| {
                let size = quad.bounds.size;
                size.width.0 == edge && size.height.0 == edge
            })
        });
        assert!(square, "missing {icon} icon at width {width}");
        let top = pane.bounds("Remove").top();
        if width == 238. {
            assert!(top < prior.expect("stacked header"));
        }
        prior = Some(top);
    }
}

#[test]
fn facts_stack_below_the_label_until_the_value_has_room() {
    for (width, stacked) in [(393., true), (394., false), (700., false)] {
        let mut app = installed("apt");
        app.details.description = "Description".into();
        app.details.license = "MIT".into();
        let mut pane = Pane::at(app, width, 900., true);
        assert_eq!(
            pane.bounds("MIT").left() == pane.bounds("Description").left(),
            stacked,
            "{width}"
        );
    }
}

#[test]
fn button_emphasis_depends_on_the_action_and_the_presence_of_launch() {
    let mut pane = Pane::new(installed("apt"));
    pane.view.update(&mut pane.cx, |view, cx| {
        for (action, launchable, primary) in [
            (Action::Install, false, true),
            (Action::Install, true, false),
            (Action::Adopt, false, true),
            (Action::Adopt, true, false),
            (Action::Remove, false, false),
            (Action::Remove, true, false),
            (Action::Upgrade, false, true),
            (Action::Upgrade, true, true),
        ] {
            let mut button = view.page_button(PageAction::Main(action), SELECTED, launchable, cx);
            let mut expected = view.skin.button(primary);
            assert_eq!(
                button.style().background,
                expected.style().background,
                "{action:?} with launch {launchable}"
            );
            assert_eq!(button.style().border_color, expected.style().border_color);
        }
    });
}

#[test]
fn a_held_remove_button_cannot_follow_selection_across_a_redraw() {
    use gpui::MouseButton;

    let mut pane = Pane::new(selected(
        Page::Installed,
        json!([
            {"kind":"package","source":"apt","name":"alpha","installed":"1"},
            {"kind":"package","source":"apt","name":"beta","installed":"1"}
        ]),
    ));
    assert!(pane.has("Heading", "alpha"));
    let at = pane.bounds("Remove").center();
    pane.cx.simulate_mouse_move(at, None, Modifiers::none());
    pane.cx
        .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    pane.change(|app| app.choose(1, true));
    assert!(pane.has("Heading", "beta"));
    assert_eq!(pane.bounds("Remove").center(), at);
    pane.cx
        .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    pane.read(|app| {
        assert!(app.active_rows.is_empty());
        assert_eq!(app.review_on, ReviewOn::Dialog);
    });

    // A new click at exactly the same position must still work.
    pane.click("Remove");
    pane.read(|app| {
        assert_eq!(app.active_rows.len(), 1);
        assert!(app.active_rows.contains(&app.rows[1].identity()));
    });
}

#[test]
fn releasing_an_old_package_action_cannot_change_a_different_package_or_operation() {
    for change in ["installation", "selection", "opened"] {
        let mut pane = Pane::new(selected(
            Page::Search,
            json!([
                {"kind":"package","name":"sample","source":"apt","candidate":"2"},
                {"kind":"package","name":"second","source":"apt","candidate":"1"}
            ]),
        ));
        pane.focus("Install");
        pane.activate_after(|app| match change {
            "installation" => app.rows[0].installed = Some("2".into()),
            "selection" => app.choose(1, true),
            _ => {
                app.opened = Some(Details {
                    action: "Update".into(),
                    ..Default::default()
                })
            }
        });
        pane.read(|app| {
            assert!(app.active_rows.is_empty(), "{change}");
            assert_eq!(app.review_on, ReviewOn::Dialog, "{change}");
        });
    }
}

#[test]
fn a_new_file_cannot_receive_the_old_files_install_press() {
    for change in ["file", "operation", "reference", "closed"] {
        let (mut row, location) = if change == "reference" {
            (package("dnf"), "fixture")
        } else {
            (package("flatpak"), "/tmp/one.flatpakref")
        };
        if change == "reference" {
            row.reference = Some("artifact:rpm:first-digest::/tmp/one.rpm".into());
        }
        let mut pane = Pane::new(opened(Details {
            package: Some(row),
            action: "Install".into(),
            location: location.into(),
            ..Default::default()
        }));
        pane.focus("Install");
        pane.activate_after(|app| {
            let data = app.opened.as_mut().expect("opened file");
            match change {
                "file" => data.location = "/tmp/two.flatpakref".into(),
                "operation" => data.action = "Reinstall".into(),
                // Two native packages can show the same name as their location.
                "reference" => {
                    data.package.as_mut().expect("preview package").reference =
                        Some("artifact:rpm:another-digest::/tmp/two.rpm".into())
                }
                _ => app.opened = None,
            }
        });
        pane.read(|app| {
            assert!(app.active_rows.is_empty(), "{change}");
            assert_eq!(app.review_on, ReviewOn::Dialog, "{change}");
        });
    }
}

#[test]
fn a_cleanup_press_cannot_install_a_file_that_arrives_before_release() {
    let app = selected(
        Page::Clean,
        json!([{
            "kind":"cleanup","name":"build files","source":"apt","cleanup_key":"/a/demo"
        }]),
    );
    let mut pane = Pane::new(app);
    pane.focus("Clean");
    pane.activate_after(|app| {
        app.opened = Some(Details {
            location: "/b/Tool.AppImage".into(),
            action: "Install".into(),
            ..Default::default()
        });
    });
    pane.read(|app| {
        assert_eq!(app.review_on, ReviewOn::Dialog);
        assert!(app.active_rows.is_empty());
    });
}

#[test]
fn a_data_trash_press_cannot_switch_packages_before_release() {
    let mut app = selected(
        Page::Installed,
        json!([
            {"kind":"package","source":"appimage","name":"alpha","installed":"1"},
            {"kind":"package","source":"appimage","name":"beta","installed":"1"}
        ]),
    );
    app.details.data = Some(AppData {
        folder: "/tmp/alpha".into(),
        shown: "alpha".into(),
        size: "1 MB".into(),
    });
    let mut pane = Pane::new(app);
    pane.focus("Move data to Trash");
    pane.activate_after(|app| app.choose(1, true));
    pane.read(|app| {
        assert_eq!(app.selected_index(), Some(1));
        assert!(app.active_rows.is_empty());
        assert_eq!(app.review_on, ReviewOn::Dialog);
    });
}

#[test]
fn a_cancel_press_on_the_page_stays_with_the_original_activity() {
    use gpui::MouseButton;
    let progress = |activity_id: u64, done: u32| {
        json!({
            "activity_id":activity_id,"total":3, "done":done
        })
        .to_string()
        .into()
    };

    for (redraw, next) in [(false, 20), (true, 20), (true, 19)] {
        let mut app = installed("apt");
        app.active_rows.insert(app.rows[0].identity());
        app.c().set_writing(true);
        app.c().set_busy(true);
        app.c().set_progress(progress(19, 1));
        app.react();
        let mut pane = Pane::new(app);
        // A progress label would add a second Cancel button on the card.
        assert_eq!(
            pane.nodes("Button")
                .iter()
                .filter(|node| node["label"] == "Cancel")
                .count(),
            1
        );
        let at = pane.bounds("Cancel").center();
        pane.cx.simulate_mouse_move(at, None, Modifiers::none());
        pane.cx
            .simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        pane.view.update(&mut pane.cx, |view, _| {
            view.app.c().set_progress(progress(next, 2));
            view.app.react();
            // Cancel clears the flag even when the test has no real worker.
            view.app.opening = true;
        });
        if redraw {
            pane.draw();
            assert_eq!(pane.bounds("Cancel").center(), at);
        }
        pane.cx
            .simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        assert_eq!(
            pane.read(|app| app.opening),
            next != 19,
            "redraw {redraw}, activity {next}"
        );
        if next != 19 {
            pane.draw();
            pane.click("Cancel");
            assert!(!pane.read(|app| app.opening));
        }
    }
}
