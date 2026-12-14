//! Record what GPUI receives without relying on the host's installed fonts.
use super::*;
use gpui::{
    Bounds, Context, DevicePixels, Font, FontId, FontMetrics, FontRun, GlyphId, IntoElement,
    LineLayout, NoopTextSystem, Pixels, PlatformTextSystem, Render, RenderGlyphParams, Size,
    TestAppContext, TestDispatcher, TextRenderingMode, Window,
};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct TestFonts {
    reject: bool,
    fonts: Mutex<Vec<Cow<'static, [u8]>>>,
    lines: Mutex<Vec<(String, Pixels)>>,
}

impl PlatformTextSystem for TestFonts {
    fn add_fonts(&self, fonts: Vec<Cow<'static, [u8]>>) -> gpui::Result<()> {
        self.fonts.lock().expect("font log").extend(fonts);
        if self.reject {
            return Err(std::io::Error::other("font registration failed").into());
        }
        Ok(())
    }

    fn layout_line(&self, text: &str, size: Pixels, runs: &[FontRun]) -> LineLayout {
        self.lines
            .lock()
            .expect("line log")
            .push((text.into(), size));
        NoopTextSystem.layout_line(text, size, runs)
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

    fn glyph_raster_bounds(
        &self,
        params: &RenderGlyphParams,
    ) -> gpui::Result<Bounds<DevicePixels>> {
        NoopTextSystem.glyph_raster_bounds(params)
    }

    fn rasterize_glyph(
        &self,
        params: &RenderGlyphParams,
        bounds: Bounds<DevicePixels>,
    ) -> gpui::Result<(Size<DevicePixels>, Vec<u8>)> {
        NoopTextSystem.rasterize_glyph(params, bounds)
    }

    fn recommended_rendering_mode(&self, font: FontId, size: Pixels) -> TextRenderingMode {
        NoopTextSystem.recommended_rendering_mode(font, size)
    }
}

#[test]
fn startup_registers_both_weights_of_every_bundled_family() {
    let system = Arc::new(TestFonts::default());
    let app = TestAppContext::build_with_text_system(TestDispatcher::new(0), None, system.clone());
    app.update(init);
    let expected: [&[u8]; 6] = [
        include_bytes!("../../../assets/fonts/Inter-Regular.ttf"),
        include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf"),
        include_bytes!("../../../assets/fonts/W95FA.otf"),
        include_bytes!("../../../assets/fonts/W95FA-Bold.ttf"),
        include_bytes!("../../../assets/fonts/Selawik-Regular.ttf"),
        include_bytes!("../../../assets/fonts/Selawik-Semibold.ttf"),
    ];
    let fonts = system.fonts.lock().expect("font log");
    assert_eq!(fonts.len(), expected.len());
    for face in expected {
        assert!(
            fonts.iter().any(|f| f.as_ref() == face),
            "missing {}-byte face",
            face.len()
        );
    }
    drop(fonts);
    app.quit();
    app.run_until_parked();
}

struct SourceMarks;

impl Render for SourceMarks {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .child(icon("dnf", 15., Hsla::red(), Style::Retro))
            .child(icon("dnf", 16., Hsla::blue(), Style::Modern))
            .child(icon("pacman", 20., Hsla::black(), Style::Glass))
    }
}

#[test]
fn source_initials_survive_font_failure_and_gain_a_frame_at_sixteen_pixels() {
    let system = Arc::new(TestFonts {
        reject: true,
        ..Default::default()
    });
    let mut app =
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, system.clone());
    app.update(init);
    assert!(!system.fonts.lock().expect("font log").is_empty());
    let (_, cx) = app.add_window_view(|_, _| SourceMarks);
    let lines = system.lines.lock().expect("line log");
    for (mark, size) in [("D", 14.25), ("Dn", 6.88), ("Pm", 8.6)] {
        assert!(
            lines
                .iter()
                .any(|(text, actual)| text == mark && (f32::from(*actual) - size).abs() < 0.001),
            "missing {mark} at {size}px in {lines:?}"
        );
    }
    drop(lines);
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let quads = window.painted_quads();
        assert!(!quads.iter().any(|q| q.border_color == Hsla::red()));
        for (ink, side, radius) in [(Hsla::blue(), 16., 3.36), (Hsla::black(), 20., 4.2)] {
            let frame = quads
                .iter()
                .find(|q| q.border_color == ink)
                .expect("monogram frame");
            assert_eq!(
                frame.bounds.size,
                gpui::size(px(side), px(side)).scale(scale)
            );
            assert_eq!(frame.border_widths.top, px(1.).scale(scale));
            assert!((frame.corner_radii.top_left.0 - radius * scale).abs() < 0.001);
        }
    });
    app.quit();
    app.run_until_parked();
}
