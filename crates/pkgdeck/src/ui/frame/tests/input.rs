use super::*;
use std::cell::RefCell;

#[derive(Debug, PartialEq)]
enum Action {
    Move,
    Zoom,
    Menu(gpui::Point<Pixels>),
}

// X11 uses GPUI's default controls. Wayland can withhold individual actions.
// Record the compositor calls and listen for the real MaximizeWindow action.
#[derive(Clone, Default)]
struct Title {
    native_linux: bool,
    maximized: bool,
    controls: WindowControls,
    actions: Rc<RefCell<Vec<Action>>>,
}

impl gpui::Render for Title {
    fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let state = WindowState::from_platform(w, Tiling::default(), self.maximized);
        let full = Rect::new(Default::default(), w.viewport_size());
        let (bar, _) = layout(client_metrics(Style::Fluent), full, state.maximized);
        let moves = self.actions.clone();
        let menus = self.actions.clone();
        div().size_full().child(title_bar(
            bar,
            sample(Style::Fluent, false).0,
            state,
            available_controls(w, self.controls),
            self.native_linux,
            move |_| moves.borrow_mut().push(Action::Move),
            move |_, p| menus.borrow_mut().push(Action::Menu(p)),
        ))
    }
}

impl Title {
    fn open<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (gpui::Entity<Self>, &'a mut VisualTestContext) {
        let zooms = self.actions.clone();
        cx.update(|app| {
            app.on_action(move |_: &crate::ui::MaximizeWindow, _| {
                zooms.borrow_mut().push(Action::Zoom);
            });
        });
        cx.add_window_view(|_, _| self.clone())
    }
}

#[gpui::test]
fn title_presses_move_once_or_zoom_only_if_supported(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let mut title = Title::default();
    let (view, cx) = title.open(cx);
    let left = MouseButton::Left;
    let keys = Modifiers::default();
    let at = point(px(130.), px(17.));
    for native_linux in [false, true] {
        title.native_linux = native_linux;
        for maximize in [true, false] {
            title.controls.maximize = maximize;
            view.write(cx, title.clone());
            cx.run_until_parked();

            assert!(captures_down(cx, at, left, 1));
            if native_linux {
                assert!(title.actions.borrow().is_empty());
            } else {
                assert_eq!(*title.actions.borrow(), [Action::Move]);
            }
            cx.simulate_mouse_move(point(px(133.), at.y), left, keys);
            cx.simulate_mouse_move(point(px(140.), at.y), left, keys);
            cx.simulate_mouse_up(at, left, keys);
            assert_eq!(title.actions.take(), [Action::Move]);

            // The compositor must not take the first click of a double click.
            if native_linux {
                assert!(captures_press(cx, 130., 17., left));
                assert!(title.actions.borrow().is_empty());
            }
            assert!(captures_down(cx, at, left, 2));
            if maximize {
                cx.simulate_mouse_move(point(px(140.), at.y), left, keys);
            }
            cx.simulate_mouse_up(at, left, keys);
            if maximize {
                assert_eq!(title.actions.take(), [Action::Zoom]);
            } else {
                assert!(title.actions.borrow().is_empty());
            }
        }
    }
}

#[gpui::test]
fn only_an_enabled_window_menu_takes_the_secondary_press(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let mut title = Title::default();
    let (view, cx) = title.open(cx);
    for native_linux in [false, true] {
        title.native_linux = native_linux;
        for enabled in [true, false] {
            title.controls.window_menu = enabled;
            view.write(cx, title.clone());
            cx.run_until_parked();
            assert!(!captures_press(cx, 123., 40., MouseButton::Right));
            assert_eq!(captures_press(cx, 123., 19., MouseButton::Right), enabled);
            if enabled {
                assert_eq!(
                    title.actions.take(),
                    [Action::Menu(point(px(123.), px(19.)))]
                );
            } else {
                assert!(title.actions.borrow().is_empty());
            }
        }
    }
}

#[gpui::test]
fn maximized_title_reaches_the_edge_and_fullscreen_always_allows_restore(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let mut title = Title {
        native_linux: true,
        ..Default::default()
    };
    let (view, cx) = title.open(cx);
    let top = point(px(110.), px(0.));
    let left = MouseButton::Left;
    assert!(!captures_press(cx, 110., 0., left));
    assert!(captures_press(cx, 110., 32., left));
    title.maximized = true;
    view.write(cx, title.clone());
    cx.run_until_parked();
    assert!(!captures_press(cx, 110., 32., left));
    assert!(captures_down(cx, top, left, 2));
    cx.simulate_mouse_up(top, left, Modifiers::default());
    assert_eq!(title.actions.take(), [Action::Zoom]);

    // Wayland can withhold maximize even on a resizable window.
    title.maximized = false;
    title.controls.maximize = false;
    view.write(cx, title.clone());
    cx.update(|w, _| {
        assert!(w.is_resizable());
        w.toggle_fullscreen();
        w.refresh();
    });
    cx.run_until_parked();
    assert!(captures_down(cx, top, left, 2));
    cx.simulate_mouse_up(top, left, Modifiers::default());
    assert!(!cx.update(|w, _| w.is_fullscreen()));
    assert!(title.actions.borrow().is_empty());
}
