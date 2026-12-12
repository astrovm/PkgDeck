//! Stable layout and accessibility snapshots for GPUI's test platform.
//! The headless gallery separately exercises native text shaping and the GPU.
use super::window::Window;
use crate::App;
use gpui::{
    point, px, size, Bounds, Hsla, Modifiers, Pixels, Point, ScaledPixels, TestAppContext,
    VisualTestContext, WindowHandle,
};
use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write as _, path::PathBuf};

pub(super) struct Fixture {
    pub cx: VisualTestContext,
    pub root: WindowHandle<Window>,
}

impl Fixture {
    pub fn new(app: App, [w, h]: [f32; 2]) -> Self {
        let mut test = TestAppContext::single();
        test.update(crate::setup);
        let root = test.open_window(size(px(w), px(h)), |_, cx| Window::new(app, cx));
        let mut cx = VisualTestContext::from_window(root.into(), &test);
        cx.simulate_accessibility_activation();
        let mut view = Self { cx, root };
        view.draw();
        view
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

    pub fn hover_at(&mut self, point: Point<Pixels>) {
        self.cx
            .simulate_mouse_move(point, None, Modifiers::default());
        self.draw();
    }

    pub fn hover_button(&mut self, row: Bounds<Pixels>) {
        self.hover_at(point(row.right() - px(26.), row.center().y));
    }
}

/// Coordinates within this many points of the reviewed copy still match.
/// Float results can differ in the last bits between CPUs; a layout change
/// moves something by at least a pixel.
const TOLERANCE: f64 = 0.26;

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

fn tokens(line: &str) -> Vec<&str> {
    line.split([' ', ',', '/'])
        .flat_map(|token| token.split(".."))
        .filter(|token| !token.is_empty())
        .collect()
}

fn same(actual: &str, expected: &str) -> bool {
    let (a, b) = (tokens(actual), tokens(expected));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            a == b
                || matches!((a.parse::<f64>(), b.parse::<f64>()),
                    (Ok(a), Ok(b)) if (a - b).abs() < TOLERANCE)
        })
}

/// Compares the scenes with the reviewed copy named `name`.
pub fn check(name: &str, scenes: &BTreeMap<String, Vec<String>>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/scenes")
        .join(format!("{name}.txt"));
    let mut text = String::new();
    for (scene, lines) in scenes {
        let _ = writeln!(text, "== {scene}");
        for line in lines {
            let _ = writeln!(text, "{line}");
        }
    }
    if std::env::var_os("PKGDECK_UPDATE_LAYOUT").is_some() {
        std::fs::create_dir_all(path.parent().expect("the fixture has a folder"))
            .expect("the fixture folder can be made");
        std::fs::write(&path, text).expect("the fixture can be written");
        return;
    }
    let reviewed = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut expected: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut current = None;
    for line in reviewed.lines() {
        if let Some(scene) = line.strip_prefix("== ") {
            current = Some(scene);
            expected.entry(scene).or_default();
        } else if let Some(scene) = current {
            expected.entry(scene).or_default().push(line);
        }
    }
    assert_eq!(
        scenes.keys().map(String::as_str).collect::<Vec<_>>(),
        expected.keys().copied().collect::<Vec<_>>(),
        "{name}: the scenes differ"
    );
    for (scene, lines) in scenes {
        let reviewed = &expected[scene.as_str()];
        for (index, (actual, wanted)) in lines.iter().zip(reviewed).enumerate() {
            assert!(
                same(actual, wanted),
                "{name}/{scene} line {index}:\n  drawn:    {actual}\n  reviewed: {wanted}"
            );
        }
        assert_eq!(
            lines.len(),
            reviewed.len(),
            "{name}/{scene}: drawn {} lines, reviewed {}; first extra: {:?}",
            lines.len(),
            reviewed.len(),
            lines.get(reviewed.len()).or(None).map_or_else(
                || reviewed.get(lines.len()).copied().unwrap_or_default(),
                String::as_str
            ),
        );
    }
}
