//! Test support: what a frame painted, for tests that look at one shape.
use eframe::egui;
use egui_kittest::Harness;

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
