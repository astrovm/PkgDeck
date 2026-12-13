//! Drive the same GPUI root and event handlers used by the desktop window.
use gpui::{
    point, px, size, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point,
    Role, ScrollDelta, ScrollEvent, Size, TestAppContext, VisualTestContext, WindowHandle,
};
use pkgdeck::{App, Window};
use serde::Deserialize;
use std::collections::BTreeMap;

/// GPUI 0.3 exports semantic information and geometry separately. The accessibility
/// dump describes the last frame. Debug selectors provide logical pixel bounds.
#[derive(Deserialize)]
struct Tree {
    nodes: BTreeMap<String, Node>,
    gpui_focus: Option<String>,
}

#[derive(Deserialize)]
struct Node {
    aria: Aria,
}

#[derive(Debug, Deserialize)]
pub(super) struct Aria {
    role: String,
    label: Option<String>,
    value: Option<String>,
    #[serde(default)]
    on_action: Vec<String>,
    pub toggled: Option<String>,
    pub selected: Option<bool>,
}

impl Aria {
    fn name(&self) -> Option<&str> {
        self.label.as_deref().or(self.value.as_deref())
    }

    pub fn enabled(&self) -> bool {
        self.on_action.iter().any(|action| action == "Click")
    }
}

pub(super) struct Harness {
    pub cx: VisualTestContext,
    window: WindowHandle<Window>,
    tree: Tree,
}

pub(super) fn viewport(width: f32, height: f32) -> Size<Pixels> {
    size(px(width), px(height))
}

pub(super) fn harness(app: App) -> Harness {
    harness_at(app, viewport(1200., 800.))
}

pub(super) fn harness_at(app: App, size: Size<Pixels>) -> Harness {
    let mut cx = TestAppContext::single();
    cx.update(pkgdeck::setup);
    let window = cx.open_window(size, |_, cx| Window::new(app, cx));
    let mut cx = VisualTestContext::from_window(window.into(), &cx);
    cx.simulate_accessibility_activation();
    cx.update(|w, _| w.refresh());
    let tree = snapshot(&mut cx);
    Harness { cx, window, tree }
}

fn snapshot(cx: &mut VisualTestContext) -> Tree {
    cx.run_until_parked();
    let json = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("GPUI accessibility tree");
    serde_json::from_str(&json).expect("GPUI accessibility JSON")
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.cx.quit();
        self.cx.run_until_parked();
    }
}

impl Harness {
    pub fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        self.window
            .read_with(&self.cx, |view, _| f(&view.app))
            .expect("open window")
    }

    /// Only for setting up fixtures and delivering controller results.
    pub fn update<R>(&mut self, f: impl FnOnce(&mut App) -> R) -> R {
        let result = self
            .window
            .update(&mut self.cx, |view, _, cx| {
                let result = f(&mut view.app);
                cx.notify();
                result
            })
            .expect("open window");
        self.refresh();
        result
    }

    pub fn refresh(&mut self) {
        self.tree = snapshot(&mut self.cx);
    }

    pub fn frame(&mut self) {
        self.cx.update(|window, cx| window.draw(cx).clear(cx));
        self.refresh();
    }

    fn nodes(&self) -> impl Iterator<Item = &Aria> {
        self.tree.nodes.values().map(|node| &node.aria)
    }

    pub fn count(&self, name: &str) -> usize {
        self.nodes().filter(|n| n.name() == Some(name)).count()
    }

    pub fn has(&self, name: &str) -> bool {
        self.nodes().any(|n| n.name() == Some(name))
    }

    pub fn contains(&self, text: &str) -> bool {
        self.nodes()
            .any(|n| n.name().is_some_and(|name| name.contains(text)))
    }

    pub fn count_role(&self, role: Role, name: &str) -> usize {
        let role = format!("{role:?}");
        self.nodes()
            .filter(|n| n.role == role && n.name() == Some(name))
            .count()
    }

    pub fn has_role(&self, role: Role, name: &str) -> bool {
        self.count_role(role, name) > 0
    }

    #[track_caller]
    pub fn get(&self, role: Role, name: &str) -> &Aria {
        let role = format!("{role:?}");
        self.nodes()
            .find(|n| n.role == role && n.name() == Some(name))
            .unwrap_or_else(|| {
                panic!(
                    "missing {role} {name:?}, found {:?}",
                    self.nodes().filter_map(Aria::name).collect::<Vec<_>>()
                )
            })
    }

    pub fn focused_input(&self) -> &str {
        let id = self.tree.gpui_focus.as_ref().expect("focused node");
        let node = &self.tree.nodes[id].aria;
        assert_eq!(node.role, "TextInput");
        node.name().expect("named input")
    }

    pub fn key(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.refresh();
    }

    pub fn shortcut(&mut self, keys: &str) {
        let modifier = self.cx.cx.read(|cx| {
            if cx.platform_info().is_mac() {
                "cmd"
            } else {
                "ctrl"
            }
        });
        self.key(&format!("{modifier}-{keys}"));
    }

    pub fn type_text(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.refresh();
    }

    pub fn clipboard(&self) -> String {
        let item = self.cx.read_from_clipboard().expect("copied diagnostics");
        assert_eq!(item.entries().len(), 1);
        item.text().expect("plain text")
    }

    #[track_caller]
    pub fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no GPUI bounds for {selector:?}"))
    }

    pub fn scroll(&mut self, position: Point<Pixels>, dy: Pixels) {
        self.cx
            .simulate_mouse_move(position, None, Modifiers::default());
        self.cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), dy)),
            ..Default::default()
        });
        self.refresh();
    }

    /// Re-read the position after wheel input. Controls can move when a
    /// preference changes the type size or reveals additional options.
    #[track_caller]
    fn reveal_setting(&mut self, selector: &'static str) {
        let tabs = self.bounds("Settings-Appearance");
        let size = self.cx.update(|window, _| window.viewport_size());
        // Stay below the fixed tabs and clear of the title bar and bottom border.
        let top = tabs.bottom() + px(12.);
        let bottom = size.height - px(32.);
        let middle = point(size.width * 0.5, (top + bottom) * 0.5);
        let center = self.bounds(selector).center();
        if center.y < top || center.y > bottom {
            self.scroll(middle, middle.y - center.y);
        }
        let center = self.bounds(selector).center();
        assert!(
            (top..=bottom).contains(&center.y),
            "{selector:?} remained outside Settings at {center:?}"
        );
    }

    pub fn click_at(&mut self, position: Point<Pixels>) {
        let modifiers = Modifiers::default();
        self.cx.simulate_mouse_move(position, None, modifiers);
        self.cx.simulate_click(position, modifiers);
        self.refresh();
    }

    #[track_caller]
    pub fn click(&mut self, role: Role, name: &'static str) {
        self.click_control(role, name, name);
    }

    #[track_caller]
    pub fn click_control(&mut self, role: Role, name: &str, selector: &'static str) {
        if role != Role::Tab
            && self.read(|app| app.page == pkgdeck::model::Page::Settings)
            && !matches!(name, "Settings" | "Updates")
        {
            self.reveal_setting(selector);
        }
        let node = self.get(role, name);
        if matches!(
            role,
            Role::Button | Role::Tab | Role::RadioButton | Role::CheckBox
        ) {
            assert!(node.enabled(), "{name:?} has no click action");
        }
        let center = self.bounds(selector).center();
        self.click_at(center);
    }

    #[track_caller]
    pub fn button(&mut self, name: &'static str) {
        self.click(Role::Button, name);
    }

    #[track_caller]
    pub fn row(&mut self, label: &'static str) {
        let (title, _) = label.split_once(',').expect("package title and source");
        assert!(
            self.nodes().any(|n| n.role == "Button"
                && n.enabled()
                && n.name().is_some_and(|name| name.contains(label))),
            "missing row for {label}"
        );
        let center = self.bounds(title).center();
        self.click_at(center);
    }

    pub fn drag(&mut self, start: Point<Pixels>, to: Pixels, steps: usize) {
        let button = MouseButton::Left;
        let modifiers = Modifiers::default();
        self.cx.simulate_mouse_move(start, None, modifiers);
        self.cx.simulate_mouse_down(start, button, modifiers);
        for step in 1..=steps {
            let x = start.x + (to - start.x) * (step as f32 / steps as f32);
            self.cx
                .simulate_mouse_move(point(x, start.y), button, modifiers);
        }
        self.cx
            .simulate_mouse_up(point(to, start.y), button, modifiers);
        self.refresh();
    }

    pub fn double_click(&mut self, position: Point<Pixels>) {
        let button = MouseButton::Left;
        let modifiers = Modifiers::default();
        self.cx.simulate_mouse_move(position, None, modifiers);
        // GPUI receives the click count from the window system.
        for click_count in [1, 2] {
            self.cx.simulate_event(MouseDownEvent {
                position,
                button,
                click_count,
                modifiers,
                first_mouse: false,
            });
            self.cx.simulate_event(MouseUpEvent {
                position,
                button,
                click_count,
                modifiers,
            });
        }
        self.refresh();
    }
}
