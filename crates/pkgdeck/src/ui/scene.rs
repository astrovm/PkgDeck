//! Test support: what a frame put on screen, as reviewed text.
//!
//! A scene lists every shape the frame painted (text with its place, size
//! and colour; rectangles, lines, paths, circles and meshes with their
//! geometry and colours) and every control in the accessibility tree (role,
//! name, bounds, state). Tests compare scenes with the reviewed copies in
//! `tests/fixtures/scenes`. Set `PKGDECK_UPDATE_LAYOUT=1` to write the
//! copies again after a reviewed change to the layout or the drawing.
use eframe::egui::{self, epaint, Color32, Pos2, Rect};
use egui_kittest::{kittest::NodeT, Harness};
use std::{collections::BTreeMap, fmt::Write as _, path::PathBuf};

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

fn p(pos: Pos2) -> String {
    format!("{},{}", n(pos.x), n(pos.y))
}

fn r(rect: Rect) -> String {
    format!("{}..{}", p(rect.min), p(rect.max))
}

fn c(color: Color32) -> String {
    let [red, green, blue, alpha] = color.to_array();
    format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
}

fn stroke(stroke: epaint::Stroke) -> String {
    format!("{}/{}", n(stroke.width), c(stroke.color))
}

fn path_stroke(stroke: &epaint::PathStroke) -> String {
    let color = match &stroke.color {
        epaint::ColorMode::Solid(color) => c(*color),
        epaint::ColorMode::UV(_) => "uv".into(),
    };
    format!("{}/{color}", n(stroke.width))
}

fn bounds(points: impl IntoIterator<Item = Pos2>) -> String {
    r(Rect::from_points(&points.into_iter().collect::<Vec<_>>()))
}

/// Adds `shape`, after a `clip` line when its clip differs from the last.
fn shape(clip_rect: Rect, shape: &egui::Shape, clip: &mut String, out: &mut Vec<String>) {
    let current = r(clip_rect);
    let line = match shape {
        egui::Shape::Noop | egui::Shape::Callback(_) => return,
        egui::Shape::Vec(shapes) => {
            for inner in shapes {
                self::shape(clip_rect, inner, clip, out);
            }
            return;
        }
        egui::Shape::Text(text) => {
            let colors = text
                .galley
                .job
                .sections
                .iter()
                .map(|section| c(section.format.color))
                .collect::<Vec<_>>()
                .join(",");
            let size = text.galley.size();
            let mut line = if is_local_time(text.galley.text()) {
                // The clock time depends on the time zone, and so does its
                // width. Its right edge and line stay put.
                format!(
                    "text <local time> right {} y {} height {} ink {colors}",
                    n(text.pos.x + size.x),
                    n(text.pos.y),
                    n(size.y),
                )
            } else {
                format!(
                    "text {:?} at {} size {},{} ink {colors}",
                    text.galley.text(),
                    p(text.pos),
                    n(size.x),
                    n(size.y),
                )
            };
            // Only what differs from a plain text shape.
            if colors != c(text.fallback_color) {
                let _ = write!(line, " fallback {}", c(text.fallback_color));
            }
            if let Some(color) = text.override_text_color {
                let _ = write!(line, " override {}", c(color));
            }
            if text.opacity_factor != 1.0 {
                let _ = write!(line, " opacity {}", n(text.opacity_factor));
            }
            if text.angle != 0.0 {
                let _ = write!(line, " angle {}", n(text.angle));
            }
            if text.underline != epaint::Stroke::NONE {
                let _ = write!(line, " underline {}", stroke(text.underline));
            }
            line
        }
        egui::Shape::Rect(rect) => {
            let mut line = format!(
                "rect {} radius {:?} fill {}",
                r(rect.rect),
                rect.corner_radius,
                c(rect.fill),
            );
            if rect.stroke != epaint::Stroke::NONE {
                let _ = write!(
                    line,
                    " stroke {} {:?}",
                    stroke(rect.stroke),
                    rect.stroke_kind
                );
            }
            if rect.blur_width != 0.0 {
                let _ = write!(line, " blur {}", n(rect.blur_width));
            }
            if rect.angle != 0.0 {
                let _ = write!(line, " angle {}", n(rect.angle));
            }
            if rect.brush.is_some() {
                line.push_str(" image");
            }
            line
        }
        egui::Shape::LineSegment { points, stroke: s } => {
            format!(
                "line {} {} stroke {}",
                p(points[0]),
                p(points[1]),
                stroke(*s)
            )
        }
        egui::Shape::Path(path) => format!(
            "path {} closed {} fill {} stroke {} points {}",
            path.points.len(),
            path.closed,
            c(path.fill),
            path_stroke(&path.stroke),
            path.points
                .iter()
                .map(|point| p(*point))
                .collect::<Vec<_>>()
                .join(" "),
        ),
        egui::Shape::Circle(circle) => format!(
            "circle {} radius {} fill {} stroke {}",
            p(circle.center),
            n(circle.radius),
            c(circle.fill),
            stroke(circle.stroke),
        ),
        egui::Shape::Ellipse(ellipse) => format!(
            "ellipse {} radius {},{} fill {} stroke {}",
            p(ellipse.center),
            n(ellipse.radius.x),
            n(ellipse.radius.y),
            c(ellipse.fill),
            stroke(ellipse.stroke),
        ),
        egui::Shape::Band(band) => format!(
            "band {} fill {} stroke {}",
            band.points.len(),
            c(band.fill),
            stroke(band.stroke),
        ),
        egui::Shape::Mesh(mesh) => {
            // Meshes are image quads and gradients: their place, texture and
            // the sum of their colours stand for the whole.
            let mut sum = [0u64; 4];
            for vertex in &mesh.vertices {
                for (total, part) in sum.iter_mut().zip(vertex.color.to_array()) {
                    *total += u64::from(part);
                }
            }
            if mesh.vertices.is_empty() {
                return;
            }
            format!(
                "mesh {} vertices {} indices {:?} bounds {} colours {:?}",
                mesh.vertices.len(),
                mesh.indices.len(),
                mesh.texture_id,
                bounds(mesh.vertices.iter().map(|vertex| vertex.pos)),
                sum,
            )
        }
        egui::Shape::QuadraticBezier(curve) => format!(
            "quadratic {} fill {} stroke {}",
            curve
                .points
                .iter()
                .map(|point| p(*point))
                .collect::<Vec<_>>()
                .join(" "),
            c(curve.fill),
            path_stroke(&curve.stroke),
        ),
        egui::Shape::CubicBezier(curve) => format!(
            "cubic {} fill {} stroke {}",
            curve
                .points
                .iter()
                .map(|point| p(*point))
                .collect::<Vec<_>>()
                .join(" "),
            c(curve.fill),
            path_stroke(&curve.stroke),
        ),
    };
    if *clip != current {
        out.push(format!("clip {current}"));
        *clip = current;
    }
    out.push(line);
}

/// The frame the harness drew last, shapes first, then the controls.
/// Every shape the last frame painted, with nested lists opened.
pub fn shapes<State>(harness: &Harness<'_, State>) -> Vec<egui::Shape> {
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            shape => out.push(shape.clone()),
        }
    }
    let mut out = Vec::new();
    for clipped in &harness.output().shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

pub fn capture<State>(harness: &Harness<'_, State>) -> Vec<String> {
    let mut out = Vec::new();
    let mut clip = String::new();
    for clipped in &harness.output().shapes {
        shape(clipped.clip_rect, &clipped.shape, &mut clip, &mut out);
    }
    for node in harness.root().children_recursive() {
        let access = node.accesskit_node();
        let label = without_local_time(&access.label().unwrap_or_default());
        let value = access.value().unwrap_or_default();
        if label.is_empty() && value.is_empty() {
            continue;
        }
        let mut line = format!("node {:?} {label:?} at {}", access.role(), r(node.rect()));
        if !value.is_empty() {
            let _ = write!(line, " value {value:?}");
        }
        if access.is_disabled() {
            line.push_str(" disabled");
        }
        if let Some(toggled) = access.toggled() {
            let _ = write!(line, " toggled {toggled:?}");
        }
        if let Some(selected) = access.is_selected() {
            let _ = write!(line, " selected {selected}");
        }
        if access.is_focused() {
            line.push_str(" focused");
        }
        out.push(line);
    }
    out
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
