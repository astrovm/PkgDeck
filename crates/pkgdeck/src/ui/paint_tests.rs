//! Check the paths GPUI actually sends to the renderer. A toolbar style can
//! override a supplied ink, so checking only palette values misses regressions.
use super::{
    scene::{app_with, Fixture},
    theme::contrast,
};
use crate::{
    model::Page,
    settings::{Appearance, Style},
};
use gpui::{Bounds, Hsla, Modifiers, Pixels};
use serde_json::json;

fn button_ink(view: &mut Fixture, button: Bounds<Pixels>) -> Hsla {
    view.cx.update(|window, _| {
        let bounds = button.scale(window.scale_factor());
        let (mut paints, mut curves, mut tiles) = (Vec::new(), Vec::new(), Vec::new());
        for path in &window.rendered_scene().paths {
            path.append_to(&mut paints, &mut curves, &mut tiles);
        }
        let mut strokes = paints
            .iter()
            .filter(|paint| bounds.contains(&paint.bounds.center()));
        let icon = strokes.next().expect("the action has a painted icon");
        assert!(strokes.next().is_none(), "one monochrome control symbol");
        assert!(icon.bounds.size.width.0 > 0. && icon.bounds.size.height.0 > 0.);
        icon.color
            .as_solid()
            .expect("the action has a solid stroke")
    })
}

#[test]
fn remove_is_readable_at_rest_and_uses_the_danger_ink_on_hover_in_every_style() {
    for style in Style::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let app = app_with(
                Page::Installed,
                style,
                appearance,
                json!([{"kind":"package","source":"apt","name":"tool","installed":"1"}]),
            );
            let mut view = Fixture::new(app, [1180., 780.]);
            let button = view
                .cx
                .debug_bounds("Remove tool from APT")
                .expect("remove action");
            let palette = view
                .root
                .read_with(&view.cx, |window, _| window.skin.palette)
                .expect("rendered palette");
            let ink = button_ink(&mut view, button);
            assert_eq!(ink, palette.muted, "{style:?} {appearance:?}");
            assert_eq!(ink.a, 1.);
            assert!(
                contrast(ink, palette.surface) >= 3.,
                "{style:?} {appearance:?}"
            );
            view.cx
                .simulate_mouse_move(button.center(), None, Modifiers::none());
            view.draw();
            assert_eq!(
                button_ink(&mut view, button),
                palette.danger,
                "hover in {style:?} {appearance:?}"
            );
        }
    }
}

#[test]
fn every_checked_item_uses_the_control_ink_even_in_a_colour_toolbar_theme() {
    for style in Style::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let app = app_with(
                Page::Updates,
                style,
                appearance,
                json!([{"kind":"package","source":"apt","name":"tool","installed":"1","update":"available"}]),
            );
            let mut view = Fixture::new(app, [1180., 780.]);
            let p = view
                .root
                .read_with(&view.cx, |view, _| view.skin.palette)
                .expect("palette");
            for label in ["Select tool", "Select all tasks"] {
                let bounds = view.control(label);
                let ink = button_ink(&mut view, bounds);
                assert_eq!(ink, p.accent_ink, "{style:?} {appearance:?} {label}");
                assert!(contrast(ink, p.accent) >= 3.);
            }
        }
    }
}

// Inspect the last visible layer at the centre of the face. In three of
// the classic styles a gradient can completely cover the element's fill.
#[test]
fn hover_reaches_the_visible_face_of_the_refresh_button_in_each_theme() {
    let mut unchanged = Vec::new();
    for style in Style::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let app = app_with(Page::Installed, style, appearance, json!([]));
            let mut f = Fixture::new(app, [1180., 780.]);
            let bounds = f.control("Refresh");
            let face = |view: &mut Fixture| {
                view.cx.update(|window, _| {
                    let center = bounds.center().scale(window.scale_factor());
                    let face = window
                        .rendered_scene()
                        .quads
                        .iter()
                        .rev()
                        .find(|q| {
                            q.bounds.contains(&center)
                                && q.content_mask.bounds.contains(&center)
                                && q.background.as_solid().is_none_or(|color| color.a > 0.)
                        })
                        .expect("visible refresh button");
                    // GPUI may split the centre from the masked corner strips.
                    let radius = window
                        .rendered_scene()
                        .quads
                        .iter()
                        .filter(|q| q.bounds == face.bounds && q.background == face.background)
                        .map(|q| q.corner_radii.top_left.0)
                        .fold(0., f32::max)
                        / window.scale_factor();
                    (face.background, radius)
                })
            };
            let resting = face(&mut f);
            f.cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
            f.draw();
            assert_eq!(
                bounds,
                f.control("Refresh"),
                "hover must not move the control"
            );
            let hovered = face(&mut f);
            if resting.0 == hovered.0 {
                unchanged.push((style, appearance));
            }
            // The gloss on Tiger must stay inside its capsule. Other
            // gradients follow the smaller radius of the button itself.
            match style {
                Style::Aqua => assert!(hovered.1 >= 14., "{style:?} radius {}", hovered.1),
                Style::Luna | Style::Glass => {
                    assert!(hovered.1 < 14., "{style:?} radius {}", hovered.1)
                }
                _ => {}
            }
            f.cx.simulate_mouse_move(gpui::Point::default(), None, Modifiers::none());
            f.draw();
            assert!(face(&mut f) == resting);
            f.change_app(|app| {
                app.busy = true;
                app.writing = true;
            });
            assert!(!f.button_enabled("Refresh"));
            let disabled = face(&mut f);
            f.cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
            f.draw();
            assert!(
                face(&mut f) == disabled,
                "{style:?} highlights a disabled button"
            );
        }
    }
    assert!(
        unchanged.is_empty(),
        "missing hover feedback on {unchanged:?}"
    );
}
