//! Stable layout and accessibility snapshots for GPUI's test platform.
//! The headless gallery separately exercises native text shaping and the GPU.
use super::window::Window;
use crate::{
    app::Launch,
    model::Page,
    platform::Platform,
    settings::{Appearance, Store, Style},
    App,
};
use gpui::{
    px, size, Bounds, Hsla, Modifiers, Pixels, ScaledPixels, TestAppContext, VisualTestContext,
    WindowHandle,
};
use pkgdeck_app::controller::ffi::create_synthetic_controller;
use serde_json::{json, Value};

pub(super) fn app_with(page: Page, style: Style, appearance: Appearance, rows: Value) -> App {
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    platform.record_links();
    let mut app = App::with_controller(
        create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
        settings,
        store,
        platform,
        Launch::default(),
    );
    app.settings.reduce_motion = true;
    app.settings.automatic_style = false;
    app.settings.style = style;
    app.settings.appearance = appearance;
    app.page = page;
    app.c()
        .set_report_state(json!({"phase":"complete"}).to_string().into());
    app.c().set_rows(rows.to_string().into());
    app.react();
    app.page = page;
    app.invalidate();
    with_catalog(app)
}

/// The sources a typical Linux desktop has, one of them missing.
fn catalog() -> Vec<crate::model::Source> {
    serde_json::from_value(json!([
        {"source": "apt", "name": "APT", "summary": "Debian packages", "available": true,
         "capabilities": ["search", "install", "remove", "update", "repositories"]},
        {"source": "flatpak", "name": "Flatpak", "summary": "Sandboxed apps", "available": true,
         "capabilities": ["search", "install", "remove", "update", "repositories"]},
        {"source": "snap", "name": "Snap", "summary": "Snap packages", "available": false,
         "availability_kind": "not_running", "check_failed": true,
         "capabilities": ["search", "install"]},
        {"source": "appimage", "name": "AppImage", "summary": "Portable apps", "available": true,
         "capabilities": ["install", "remove", "update"]},
    ]))
    .expect("a catalog")
}

fn with_catalog(mut app: App) -> App {
    app.catalog = catalog();
    app.enabled = ["apt", "flatpak", "appimage"].map(str::to_owned).into();
    app
}

/// Own the app until the last borrowed visual context is out of scope.
/// GPUI 0.3's test macro quits the platform, but TestAppContext::quit is
/// what frees add_window_view's contexts and shuts down the windows.
pub(super) struct TestSession(TestAppContext);

impl TestSession {
    pub(super) fn new(cx: &TestAppContext) -> Self {
        Self(cx.clone())
    }
}

impl Drop for TestSession {
    fn drop(&mut self) {
        self.0.quit();
        self.0.run_until_parked();
    }
}

pub(super) struct Fixture {
    pub cx: VisualTestContext,
    pub root: WindowHandle<Window>,
    _session: TestSession,
}

impl Fixture {
    pub fn new(app: App, [w, h]: [f32; 2]) -> Self {
        let mut test = TestAppContext::single();
        test.update(crate::setup);
        let root = test.open_window(size(px(w), px(h)), |_, cx| Window::new(app, cx));
        let mut cx = VisualTestContext::from_window(root.into(), &test);
        cx.simulate_accessibility_activation();
        let mut view = Self {
            cx,
            root,
            _session: TestSession(test),
        };
        view.draw();
        view
    }

    /// Expose text run positions on the test platform through their underlines.
    pub fn underline(&mut self) {
        use gpui::{div, prelude::*, Entity, Window};

        struct Underlined(Entity<crate::Window>);
        impl Render for Underlined {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().underline().child(self.0.clone())
            }
        }

        let view = self.root.root(&mut self.cx).expect("window");
        self.cx.replace_root_view(|_, _| Underlined(view));
        self.draw();
    }

    pub fn draw(&mut self) {
        // Resolve the viewport size, then the thumb and auto-focus.
        for _ in 0..3 {
            self.cx.update(|window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
            });
            self.cx.run_until_parked();
        }
    }

    pub fn row(&mut self, name: &str) -> Bounds<Pixels> {
        self.root
            .update(&mut self.cx, |view, _, _| {
                let index = view
                    .app
                    .items
                    .iter()
                    .position(|item| view.app.shown_rows()[item.raw].title() == name)
                    .expect("fixture row");
                view.list.bounds_for_item(index).expect("visible row")
            })
            .expect("read test window")
    }

    /// Use each test platform's application shortcut modifier.
    pub fn keys(&mut self, keys: &str) {
        if self.cx.cx.read(|cx| cx.platform_info().is_mac()) {
            self.cx.simulate_keystrokes(&keys.replace("ctrl-", "cmd-"));
        } else {
            self.cx.simulate_keystrokes(keys);
        }
    }
}

pub(super) struct Scratch(pub(super) std::path::PathBuf);

impl Scratch {
    pub(super) fn new(name: &str) -> Self {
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

impl Fixture {
    pub(super) fn read_app<R>(&self, read: impl FnOnce(&App) -> R) -> R {
        self.root
            .read_with(&self.cx, |view, _| read(&view.app))
            .expect("open window")
    }

    pub(super) fn change_app(&mut self, change: impl FnOnce(&mut App)) {
        self.root
            .update(&mut self.cx, |view, _, cx| {
                change(&mut view.app);
                cx.notify();
            })
            .expect("update window");
        self.draw();
    }

    #[track_caller]
    pub(super) fn control(&mut self, name: &'static str) -> Bounds<Pixels> {
        self.cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"))
    }

    pub(super) fn click(&mut self, name: &'static str) {
        let position = self.control(name).center();
        self.cx
            .simulate_mouse_move(position, None, Modifiers::default());
        self.cx.simulate_click(position, Modifiers::default());
        self.draw();
    }

    pub(super) fn aria(&mut self, role: &str, name: &str) -> Option<Value> {
        let tree = self
            .cx
            .update(|window, _| window.debug_a11y_tree_json())
            .expect("accessibility active");
        let tree: Value = serde_json::from_str(&tree).expect("GPUI frame");
        tree["nodes"]
            .as_object()
            .expect("nodes")
            .values()
            .map(|node| &node["aria"])
            .find(|node| node["role"] == role && (node["label"] == name || node["value"] == name))
            .cloned()
    }

    #[track_caller]
    pub(super) fn button_enabled(&mut self, name: &str) -> bool {
        let node = self
            .aria("Button", name)
            .unwrap_or_else(|| panic!("missing button {name}"));
        node["on_action"]
            .as_array()
            .is_some_and(|actions| actions.iter().any(|a| a == "Click"))
    }
}

fn n(value: f32) -> String {
    if value.is_finite() {
        format!("{value:.1}")
    } else if value > 0.0 {
        "inf".into()
    } else {
        "-inf".into()
    }
}

fn rect(bounds: Bounds<ScaledPixels>) -> String {
    format!(
        "{},{}..{},{}",
        n(bounds.origin.x.0),
        n(bounds.origin.y.0),
        n(bounds.right().0),
        n(bounds.bottom().0)
    )
}
fn color(value: Hsla) -> String {
    format!("#{:08x}", u32::from(value.to_rgb()))
}

/// Read the actual draw commands and frame tree. Ephemeral node handles,
/// creation sites, and timestamps are deliberately absent from the fixtures.
pub(super) fn capture(view: &mut Fixture) -> Vec<String> {
    view.cx.update(|window, _| {
        let mut out = Vec::new();
        let mut clip = String::new();
        for quad in window.painted_quads() {
            let mask = rect(quad.content_mask.bounds);
            if mask != clip {
                out.push(format!("clip {mask}"));
                clip = mask;
            }
            let fill = quad
                .background
                .as_solid()
                .map(color)
                .unwrap_or_else(|| format!("{:?}", quad.background));
            let corners = quad.corner_radii;
            let border = quad.border_widths;
            let radii = [
                corners.top_left,
                corners.top_right,
                corners.bottom_right,
                corners.bottom_left,
            ]
            .map(|v| n(v.0))
            .join(",");
            let widths = [border.top, border.right, border.bottom, border.left]
                .map(|v| n(v.0))
                .join(",");
            out.push(format!(
                "quad {} {fill} {radii} {widths} {}",
                rect(quad.bounds),
                color(quad.border_color)
            ));
        }
        for underline in window.painted_underlines() {
            out.push(format!(
                "line {} {} {}",
                rect(underline.bounds),
                color(underline.color),
                n(underline.thickness.0)
            ));
        }
        let tree: Value =
            serde_json::from_str(&window.debug_a11y_tree_json().expect("accessibility active"))
                .expect("GPUI frame");
        let nodes = tree["nodes"].as_object().expect("accessibility nodes");
        assert!(!nodes.is_empty());
        let mut ids: Vec<_> = nodes.keys().collect();
        ids.sort_by_key(|key| (key.len(), *key));
        for id in ids {
            let mut aria = nodes[id]["aria"].clone();
            for field in ["label", "value", "description", "tooltip"] {
                if let Some(text) = aria[field].as_str() {
                    let normalized = if is_local_time(text) {
                        "<local time>".into()
                    } else {
                        without_local_time(text)
                    };
                    aria[field] = Value::String(normalized);
                }
            }
            let focus = if tree["gpui_focus"].as_str() == Some(id.as_str()) {
                " focused"
            } else {
                ""
            };
            out.push(format!("node {aria}{focus}"));
        }
        out
    })
}

/// "14:05" or "Oct 8, 14:05", as `model::time_or_date` writes them.
fn is_local_time(text: &str) -> bool {
    let clock = |time: &str| {
        let bytes = time.as_bytes();
        bytes.len() == 5
            && bytes[2] == b':'
            && [0, 1, 3, 4].iter().all(|&at| bytes[at].is_ascii_digit())
    };
    match text.split_once(", ") {
        Some((date, time)) => {
            clock(time)
                && date.len() >= 5
                && date.split_once(' ').is_some_and(|(month, day)| {
                    month.len() == 3 && !day.is_empty() && day.bytes().all(|b| b.is_ascii_digit())
                })
        }
        None => clock(text),
    }
}

/// A release wait names a local clock time, which depends on the machine's
/// time zone. The wait itself still shows.
fn without_local_time(label: &str) -> String {
    const WAIT: &str = "Waiting until ";
    match label.find(WAIT) {
        Some(start) => {
            let rest = &label[start + WAIT.len()..];
            let end = rest.find(". ").unwrap_or(rest.len());
            format!("{}{WAIT}<local time>{}", &label[..start], &rest[end..])
        }
        None => label.to_owned(),
    }
}
