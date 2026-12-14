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
