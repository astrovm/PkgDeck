use super::{tests::editor, *};
use gpui::{
    DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, LineLayout, NoopTextSystem,
    PlatformTextSystem, RenderGlyphParams, ScaledPixels, Size, TestAppContext, TestDispatcher,
    TextRenderingMode,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn fills(window: &Window, color: Hsla) -> Vec<Bounds<ScaledPixels>> {
    window
        .painted_quads()
        .into_iter()
        .filter(|q| q.background.as_solid() == Some(color))
        .map(|q| q.bounds)
        .collect()
}

#[gpui::test]
fn composition_paints_selection_and_underline_until_movement(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = editor(cx, "abc");
    let accent = gpui::hsla(0.42, 0.75, 0.6, 1.);
    let highlight = accent.opacity(0.3);
    view.update_in(cx, |input, window, cx| {
        input.set_colors(gpui::black(), accent, cx);
        input.replace_and_mark_text_in_range(Some(1..2), "é字", Some(0..2), window, cx);
    });
    cx.run_until_parked();
    view.update_in(cx, |input, window, cx| {
        let scale = window.scale_factor();
        let mark = input
            .bounds_for_range(1..3, Bounds::default(), window, cx)
            .expect("mark");
        let selected = fills(window, highlight);
        let underlines = fills(window, accent);
        let ([selection], [underline]) = (selected.as_slice(), underlines.as_slice()) else {
            panic!("expected a selection and underline, got {selected:?} and {underlines:?}");
        };
        assert!((selection.left().0 - mark.left().scale(scale).0).abs() <= 0.5);
        assert!((selection.right().0 - mark.right().scale(scale).0).abs() <= 0.5);
        assert_eq!(underline.left(), selection.left());
        assert_eq!(underline.bottom_right(), selection.bottom_right());
        assert_eq!(underline.size.height, px(1.).scale(scale));
    });
    cx.simulate_keystrokes("right");
    view.update_in(cx, |input, window, cx| {
        assert_eq!(input.marked_text_range(window, cx), None);
        assert!(fills(window, highlight).is_empty());
        let caret = fills(window, accent);
        assert_eq!(caret.len(), 1);
        assert_eq!(caret[0].size.width, px(2.).scale(window.scale_factor()));
        let mark_end = input
            .bounds_for_range(3..3, Bounds::default(), window, cx)
            .expect("caret");
        assert!((caret[0].left().0 - mark_end.left().scale(window.scale_factor()).0).abs() <= 0.5);
    });
    cx.simulate_keystrokes("secondary-z");
    view.read_with(cx, |input, _| assert_eq!(input.text(), "abc"));
}

#[gpui::test]
fn blur_commits_the_mark_and_hides_the_selection(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = editor(cx, "a");
    view.update_in(cx, |input, window, cx| {
        input.replace_and_mark_text_in_range(None, "b", Some(0..1), window, cx);
        window.blur(cx);
    });
    cx.run_until_parked();
    view.update_in(cx, |input, window, cx| {
        assert_eq!(input.marked_text_range(window, cx), None);
        assert_eq!(input.buffer.selection(), 1..2);
        assert!(fills(window, input.accent.opacity(0.3)).is_empty());
        assert!(fills(window, input.accent).is_empty());
        input.focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-z");
    view.read_with(cx, |input, _| assert_eq!(input.text(), "a"));
}

#[gpui::test]
fn scrolled_caret_stays_visible_without_panning_on_every_arrow(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = editor(cx, &"w".repeat(500));
    cx.simulate_resize(size(px(300.), px(60.)));
    cx.run_until_parked();
    let right_edge = |window: &mut Window, _: &mut App| {
        let caret = fills(window, gpui::blue());
        assert_eq!(caret.len(), 1);
        assert_eq!(caret[0].right(), px(300.).scale(window.scale_factor()));
        assert_eq!(caret[0].center().y, px(30.).scale(window.scale_factor()));
    };
    cx.update(right_edge);
    let scroll = view.read_with(cx, |input, _| {
        let layout = input.layout.as_ref().expect("scrolled field");
        assert!(input.index_at(layout.bounds.origin) > 0);
        assert_eq!(
            input.index_at(layout.bounds.origin - point(px(1.), px(0.))),
            0
        );
        input.scroll
    });
    cx.simulate_keystrokes("left");
    view.read_with(cx, |input, _| assert_eq!(input.scroll, scroll));
    cx.simulate_keystrokes("delete");
    cx.update(right_edge);
    cx.update(|window, cx| window.blur(cx));
    cx.run_until_parked();
    view.read_with(cx, |input, _| assert_eq!(input.scroll, px(0.)));
    cx.update(|window, _| assert!(fills(window, gpui::blue()).is_empty()));
}

// Keep GPUI's test metrics and shaping, but simulate a failure while drawing glyphs.
#[derive(Default)]
struct FailedRaster(AtomicBool);

impl PlatformTextSystem for FailedRaster {
    fn glyph_raster_bounds(&self, _: &RenderGlyphParams) -> gpui::Result<Bounds<DevicePixels>> {
        self.0.store(true, Ordering::Relaxed);
        Err(std::io::Error::other("glyph unavailable").into())
    }

    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
        NoopTextSystem.add_fonts(fonts)
    }

    fn all_font_names(&self) -> Vec<String> {
        NoopTextSystem.all_font_names()
    }

    fn font_id(&self, font: &Font) -> gpui::Result<FontId> {
        NoopTextSystem.font_id(font)
    }

    fn font_metrics(&self, id: FontId) -> FontMetrics {
        NoopTextSystem.font_metrics(id)
    }

    fn typographic_bounds(&self, font: FontId, glyph: GlyphId) -> gpui::Result<Bounds<f32>> {
        NoopTextSystem.typographic_bounds(font, glyph)
    }

    fn advance(&self, font: FontId, glyph: GlyphId) -> gpui::Result<Size<f32>> {
        NoopTextSystem.advance(font, glyph)
    }

    fn glyph_for_char(&self, font: FontId, ch: char) -> Option<GlyphId> {
        NoopTextSystem.glyph_for_char(font, ch)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        NoopTextSystem.layout_line(text, size, runs)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

#[test]
fn glyph_failure_preserves_hit_testing_and_editing() {
    let raster = Arc::new(FailedRaster::default());
    let mut app =
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, raster.clone());
    let (view, cx) = editor(&mut app, "ac");
    assert!(raster.0.load(Ordering::Relaxed));
    let middle = view.update_in(cx, |input, window, cx| {
        input
            .bounds_for_range(1..1, Bounds::default(), window, cx)
            .expect("caret")
            .center()
    });
    cx.simulate_click(middle, gpui::Modifiers::none());
    cx.simulate_keystrokes("b");
    view.read_with(cx, |input, _| assert_eq!(input.text(), "abc"));
    app.quit();
    app.run_until_parked();
}
