//! Renders the window against this computer's real package managers, read
//! only and without a display, to `target/real/*.png`:
//! `cargo run -p pkgdeck --example real`. Nothing is installed, removed or
//! updated, and background checks stay off.

mod support;

use gpui::Entity;
use pkgdeck::{
    app::Launch,
    model::Page,
    platform::Platform,
    settings::{Appearance, Settings, Store},
    App, Window,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use support::Renderer;

struct Session {
    view: Entity<Window>,
    renderer: Renderer,
}

impl Session {
    fn update(&mut self, change: impl FnOnce(&mut App)) {
        self.view
            .update(&mut self.renderer.cx, |view, _| change(&mut view.app));
    }

    fn step(&mut self, frames: usize) {
        const FRAME: Duration = Duration::from_millis(16);
        for _ in 0..frames {
            self.update(|app| {
                app.tick(Instant::now());
            });
            self.renderer.frame(FRAME);
            std::thread::sleep(FRAME);
        }
    }

    fn settle(&mut self, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(120);
        self.step(10);
        while self
            .view
            .read_with(&self.renderer.cx, |view, _| view.app.busy)
            && Instant::now() < deadline
        {
            self.step(5);
        }
        self.step(30);
        self.view.read_with(&self.renderer.cx, |view, _| {
            let app = &view.app;
            eprintln!(
                "{what}: {} rows, {} shown, busy {}",
                app.rows.len(),
                app.items.len(),
                app.busy
            );
        });
    }

    fn save(&mut self, name: &str) {
        let image = self.renderer.capture();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/real");
        std::fs::create_dir_all(&dir).expect("create the real package screenshots directory");
        image
            .save(dir.join(format!("{name}.png")))
            .expect("save the package screenshot");
    }
}

fn main() {
    let (store, _) = Store::open(None, None);
    let settings = Settings {
        background_mode: false,
        appearance: Appearance::Dark,
        ..Settings::default()
    };
    let app = App::with_controller(
        pkgdeck_app::controller::ffi::create_controller(),
        settings,
        store,
        Platform::start(|| {}),
        Launch::default(),
    );
    let mut renderer = Renderer::new();
    let view = renderer.show([1280.0, 820.0], |cx| Window::new(app, cx));
    let mut session = Session { view, renderer };
    for page in [Page::Installed, Page::Updates, Page::Clean, Page::Settings] {
        session.update(|app| app.open_page(page));
        session.settle(page.name());
        session.save(page.name());
    }
    session.update(|app| app.open_page(Page::Installed));
    session.settle("Installed again");
    session.update(|app| app.choose(0, true));
    session.settle("details");
    session.step(60);
    session.save("details");
    session.update(|app| {
        app.open_page(Page::Search);
        app.query = "git".into();
        app.submit_search();
    });
    session.settle("Search");
    session.save("Search");
    session.update(|app| app.open_page(Page::Settings));
    session.step(30);
    session.save("Settings");
}
