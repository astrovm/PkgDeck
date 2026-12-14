//! Reuse the platform fonts and GPU resources across shots. Each fixture
//! gets a fresh root view with its own application and controller.

use gpui::{
    px, size, AnyWindowHandle, AppContext, Context, Empty, Entity, HeadlessAppContext, Render,
};
use std::{sync::Arc, time::Duration};

pub const SCALE: u32 = 2;

pub struct Renderer {
    pub cx: HeadlessAppContext,
    window: AnyWindowHandle,
}

impl Renderer {
    pub fn new() -> Self {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_platform::current_platform(true).text_system(),
            Arc::new(()),
            gpui_platform::current_headless_renderer,
        );
        cx.update(pkgdeck::setup);
        let window = cx
            .open_window(size(px(1.), px(1.)), |window, cx| {
                window.activate_window();
                cx.new(|_| Empty)
            })
            .expect("open a headless GPUI window")
            .into();
        cx.simulate_window_scale_factor_change(window, SCALE as f32);
        cx.run_until_parked();
        Self { cx, window }
    }

    pub fn show_app(&mut self, size: [f32; 2], mut app: pkgdeck::App) -> Entity<pkgdeck::Window> {
        // Pages and overlays start separate wall-clock transitions. Advancing
        // GPUI's test clock cannot finish them, so draw their final states.
        app.settings.reduce_motion = true;
        self.show(size, |cx| pkgdeck::Window::new(app, cx))
    }

    pub fn show<V: Render>(
        &mut self,
        [width, height]: [f32; 2],
        build: impl FnOnce(&mut Context<V>) -> V,
    ) -> Entity<V> {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.resize(size(px(width), px(height)));
                // The test platform changes size without sending a resize event.
                window.bounds_changed(cx);
                window.replace_root(cx, |_, cx| build(cx))
            })
            .expect("set the headless window's contents")
    }

    pub fn frame(&mut self, elapsed: Duration) {
        self.cx.advance_clock(elapsed);
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.simulate_next_frame(cx);
                // HeadlessAppContext draws dirty windows at the end of each update.
                window.refresh();
            })
            .expect("draw the headless window");
        self.cx.run_until_parked();
    }

    pub fn capture(&mut self) -> image::RgbaImage {
        // Capture reads the last scene. Draw again after any work queued by
        // the first layout, including image loads and list measurements.
        self.frame(Duration::from_millis(16));
        self.cx
            .capture_screenshot(self.window)
            .expect("capture the headless window with the platform renderer")
    }
}
