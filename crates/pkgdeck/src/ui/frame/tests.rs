use super::*;
use gpui::{AppContext, IntoElement, Modifiers, TestAppContext, VisualTestContext};

mod input;
mod paint;

struct Sample(Skin);

impl gpui::Render for Sample {
    fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let skin = self.0;
        let p = skin.palette;
        let mut body = div().size_full().flex().flex_col();
        for element in [
            skin.header(),
            skin.panel(),
            skin.button(false),
            skin.button(true),
            skin.field(false),
            skin.field(true),
            skin.sidebar(),
            skin.selection(),
        ] {
            body = body.child(element.w(px(170.)).h(px(30.)));
        }
        let icons = super::super::icons::NAMES
            .iter()
            .map(|name| theme::icon(name, 18., p.ink, skin.scheme.style));
        body = body.child(div().flex().flex_wrap().children(icons));
        wrap(
            body.into_any_element(),
            skin,
            170.,
            window,
            false,
            None,
            None,
        )
    }
}

fn sample(style: Style, dark: bool) -> Sample {
    let scheme = theme::Scheme {
        style,
        ..Default::default()
    };
    Sample(Skin {
        scheme,
        palette: Palette::of(scheme, dark),
    })
}

#[test]
fn linux_negotiation_overrides_requests_but_preserves_client_styles() {
    let tiling = Tiling {
        left: true,
        ..Default::default()
    };
    for desktop in [Desktop::Gnome, Desktop::Kde, Desktop::Other] {
        for style in Style::ALL {
            assert_eq!(effective(style, desktop, Some(Decorations::Server)), None);
            let frame = effective(style, desktop, Some(Decorations::Client { tiling }))
                .expect("client title bar");
            assert!(!frame.system_controls);
            assert_eq!(frame.tiling, tiling);
            if let Some(expected) = metrics(style) {
                assert_eq!(frame.metrics, expected);
            }
            assert_eq!(
                effective(style, desktop, None).map(|f| f.metrics),
                drawn(style, desktop)
            );
        }
    }
    let mac = effective(Style::Liquid, Desktop::Mac, None).expect("unified header");
    assert!(mac.system_controls);
    assert_eq!(Some(mac.metrics), metrics(Style::Liquid));
}

#[test]
fn only_supported_window_actions_get_buttons() {
    for minimize in [true, false] {
        for maximize in [true, false] {
            let controls = WindowControls {
                minimize,
                maximize,
                ..Default::default()
            };
            assert!(Caption::Close.supported(controls));
            assert_eq!(Caption::Minimize.supported(controls), minimize);
            assert_eq!(Caption::Maximize.supported(controls), maximize);
        }
    }
}

#[gpui::test]
fn only_a_title_drag_starts_a_native_move_and_only_once(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    struct Title(Rc<Cell<usize>>);
    impl gpui::Render for Title {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let grabs = self.0.clone();
            div().size_full().child(
                placed(rect(0., 0., 120., 32.))
                    .child(linux_drag(false, move |_| grabs.set(grabs.get() + 1))),
            )
        }
    }
    let grabs = Rc::new(Cell::new(0));
    let (_, cx) = cx.add_window_view(|_, _| Title(grabs.clone()));
    let at = |x| point(px(x), px(16.));
    let left = MouseButton::Left;
    let keys = Modifiers::default();
    cx.simulate_mouse_down(at(50.), MouseButton::Right, keys);
    cx.simulate_mouse_move(at(60.), MouseButton::Right, keys);
    cx.simulate_mouse_up(at(60.), MouseButton::Right, keys);
    cx.simulate_mouse_down(at(50.), left, keys);
    cx.simulate_mouse_move(at(60.), None, keys);
    cx.simulate_mouse_up(at(60.), left, keys);
    cx.simulate_mouse_down(at(160.), left, keys);
    cx.simulate_mouse_move(at(50.), left, keys);
    cx.simulate_mouse_up(at(50.), left, keys);
    cx.simulate_mouse_down(at(50.), left, keys);
    cx.simulate_mouse_move(at(52.), left, keys);
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    assert_eq!(grabs.get(), 0);
    cx.simulate_mouse_move(at(53.), left, keys);
    cx.simulate_mouse_move(at(60.), left, keys);
    assert_eq!(grabs.get(), 1);
    cx.simulate_mouse_up(at(60.), left, keys);
    cx.update(|w, _| {
        w.toggle_fullscreen();
        w.refresh();
    });
    cx.run_until_parked();
    cx.simulate_mouse_down(at(50.), left, keys);
    cx.simulate_mouse_move(at(60.), left, keys);
    cx.simulate_mouse_up(at(60.), left, keys);
    assert_eq!(grabs.get(), 1);
}

#[gpui::test]
fn preview_content_follows_the_bottom_corners_until_fullscreen(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let cx = cx.add_empty_window();
    cx.update(|w, _| {
        // The test window reports server decorations but has no native handle.
        assert!(!native_linux(w));
        let mut skin = sample(Style::Adwaita, false).0;
        for (roundness, radius) in [(-1., 0.), (0.5, 8.), (1.5, 23.), (3., 30.)] {
            skin.scheme.roundness = roundness;
            assert_eq!(content_radius(skin, w), px(radius));
        }
        assert_eq!(content_radius(sample(Style::Aqua, false).0, w), px(0.));
        w.toggle_fullscreen();
        assert_eq!(content_radius(skin, w), px(0.));
    });
}

#[cfg(target_os = "linux")]
#[test]
fn an_x11_server_frame_keeps_the_content_square() {
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};

    // GPUI consumes process-wide display settings at startup.
    if !crate::platform::private_events(
        "ui::frame::tests::an_x11_server_frame_keeps_the_content_square",
    ) {
        return;
    }
    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Server(
        Command::new("Xvfb")
            .args(["-displayfd", "1", "-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start private X server"),
    );
    let mut number = String::new();
    BufReader::new(server.0.stdout.take().expect("display pipe"))
        .read_line(&mut number)
        .expect("read display number");
    let number: u32 = number.trim().parse().expect("Xvfb display number");
    let display = gpui::GraphicalEnvironment {
        x11_display: Some(format!(":{number}").into()),
        ..Default::default()
    };
    let radius = Rc::new(Cell::new(None));
    let observed = radius.clone();
    gpui_platform::linux(gpui::WindowingModes::X11)
        .with_windowing(gpui::WindowingRequest::Windowed(display))
        .run(move |cx| {
            cx.spawn(async move |cx| {
                cx.open_window(Default::default(), move |w, cx| {
                    assert_eq!(w.window_decorations(), Decorations::Server);
                    observed.set(Some(content_radius(sample(Style::Adwaita, false).0, w)));
                    cx.new(|_| gpui::Empty)
                })
                .await
                .expect("open X11 window");
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    assert_eq!(radius.get(), Some(px(0.)));
}

struct LinuxWindow(Style);

impl gpui::Render for LinuxWindow {
    fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let body = div().size_full().bg(rgb(0x123456)).into_any_element();
        wrap(body, sample(self.0, false).0, 0., w, true, None, None)
    }
}

fn client_frame(cx: &mut VisualTestContext, tiling: Tiling) {
    let handle = cx.update(|w, _| w.window_handle());
    cx.simulate_window_decorations_change(handle, Decorations::Client { tiling });
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
}

fn captures_press(cx: &mut VisualTestContext, x: f32, y: f32, button: MouseButton) -> bool {
    let position = point(px(x), px(y));
    let captured = captures_down(cx, position, button, 1);
    cx.simulate_mouse_up(position, button, Modifiers::default());
    captured
}

fn captures_down(
    cx: &mut VisualTestContext,
    position: gpui::Point<Pixels>,
    button: MouseButton,
    click_count: usize,
) -> bool {
    let down = MouseDownEvent {
        position,
        button,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    };
    let result = cx.update(|w, app| w.dispatch_event(gpui::PlatformInput::MouseDown(down), app));
    !result.propagate
}

// GPUI's test platform does not resize. A resize press must still stop
// before it reaches the application. Test the side away from the title.
fn captures_left_edge(cx: &mut VisualTestContext, x: f32) -> bool {
    captures_press(cx, x, 100., MouseButton::Left)
}

#[test]
fn fluent_places_the_title_after_the_logo_and_breeze_centers_it() {
    for style in [Style::Fluent, Style::Breeze] {
        let skin = sample(style, false).0;
        shade::render_control(
            move || {
                div().underline().child(title_bar(
                    rect(0., 0., 96., 24.),
                    skin,
                    WindowState::default(),
                    WindowControls::default(),
                    false,
                    Window::start_window_move,
                    Window::show_window_menu,
                ))
            },
            |w| {
                let lines = w.painted_underlines();
                assert_eq!(lines.len(), 1);
                assert_eq!(lines[0].color, skin.palette.muted);
                let label = lines[0].bounds;
                if style == Style::Fluent {
                    // 12 px inset, 16 px logo and 5 px gap.
                    assert_eq!(label.left(), px(33.).scale(w.scale_factor()));
                } else {
                    // GPUI snaps the underline origin and width to device pixels.
                    assert!((label.center().x.0 - 48. * w.scale_factor()).abs() <= 1.);
                }
            },
        );
    }
}

#[test]
fn xp_detects_trebuchet_in_linux_and_mac_font_directories() {
    for font in [
        "/usr/share/fonts/truetype/msttcorefonts/trebucbd.ttf",
        "/usr/share/fonts/truetype/msttcorefonts/Trebuchet_MS_Bold.ttf",
        "/usr/share/fonts/msttcore/trebucbd.ttf",
        "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf",
    ] {
        assert!(trebuchet_installed(|path| path == font), "{font}");
    }
    assert!(!trebuchet_installed(|_| false));
}

#[test]
fn luna_respects_the_font_choice_with_and_without_trebuchet() {
    let mut scheme = sample(Style::Luna, false).0.scheme;
    let mut title = title_with_font(div(), scheme, || true);
    assert_eq!(
        title.text_style().font_family.as_deref(),
        Some("Trebuchet MS")
    );
    let mut fallback = title_with_font(div(), scheme, || false);
    assert!(fallback.text_style().font_family.is_none());

    for typeface in [Typeface::Inter, Typeface::System] {
        scheme.typeface = typeface;
        let mut title = title_with_font(div(), scheme, || panic!("explicit font"));
        assert!(title.text_style().font_family.is_none());
    }
    let breeze = sample(Style::Breeze, false).0.scheme;
    let mut title = title_with_font(div(), breeze, || panic!("non-XP caption"));
    assert!(title.text_style().font_family.is_none());
}

#[gpui::test]
fn luna_respects_the_selected_font_and_a_disabled_window_menu(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    struct Title;
    impl gpui::Render for Title {
        fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let controls = WindowControls {
                window_menu: false,
                ..Default::default()
            };
            let state = WindowState::of(w, Tiling::default());
            let bar = |skin| {
                title_bar(
                    rect(0., 0., 400., 30.),
                    skin,
                    state,
                    controls,
                    true,
                    Window::start_window_move,
                    Window::show_window_menu,
                )
            };
            let mut skin = sample(Style::Luna, false).0;
            let installed = [
                "/usr/share/fonts/truetype/msttcorefonts/trebucbd.ttf",
                "/usr/share/fonts/truetype/msttcorefonts/Trebuchet_MS_Bold.ttf",
                "/usr/share/fonts/msttcore/trebucbd.ttf",
                "/System/Library/Fonts/Supplemental/Trebuchet MS Bold.ttf",
            ]
            .iter()
            .any(|path| std::fs::metadata(path).is_ok_and(|file| file.is_file()));
            assert_eq!(
                bar(skin).text_style().font_family,
                installed.then(|| gpui::SharedString::from("Trebuchet MS"))
            );
            assert!(bar(sample(Style::Breeze, false).0)
                .text_style()
                .font_family
                .is_none());
            // The title must inherit Inter even on a machine with Trebuchet.
            skin.scheme.typeface = Typeface::Inter;
            let mut title = bar(skin);
            assert!(title.text_style().font_family.is_none());
            div().size_full().font_family("Inter").child(title)
        }
    }
    let (_, cx) = cx.add_window_view(|_, _| Title);
    assert!(captures_press(cx, 100., 16., MouseButton::Left));
    assert!(!captures_press(cx, 100., 16., MouseButton::Right));
}

#[gpui::test]
fn resize_stops_at_the_content_and_yields_to_tiling_and_fullscreen(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Fluent));
    client_frame(cx, Tiling::default());
    assert!(captures_left_edge(cx, 4.));
    assert!(!captures_left_edge(cx, 5.));
    view.write(cx, LinuxWindow(Style::Glass));
    cx.run_until_parked();
    assert!(captures_left_edge(cx, 9.));
    assert!(!captures_left_edge(cx, 10.));
    client_frame(
        cx,
        Tiling {
            left: true,
            ..Default::default()
        },
    );
    assert!(!captures_left_edge(cx, 0.));
    client_frame(cx, Tiling::default());
    cx.update(|w, _| {
        w.toggle_fullscreen();
        w.refresh();
    });
    cx.run_until_parked();
    assert!(!captures_left_edge(cx, 0.));
}

#[gpui::test]
async fn custom_title_double_click_obeys_the_native_resize_capability(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    for resizable in [false, true] {
        let options = gpui::WindowOptions {
            is_resizable: resizable,
            ..Default::default()
        };
        let handle = cx
            .to_async()
            .open_window(options, |_, app| app.new(|_| sample(Style::Fluent, false)))
            .await
            .expect("custom frame");
        let mut display = VisualTestContext::from_window(handle.into(), cx);
        let zoomed = Rc::new(Cell::new(false));
        let called = zoomed.clone();
        let position = display.update(|window, app| {
            app.on_action(move |_: &super::super::MaximizeWindow, _| called.set(true));
            point(window.viewport_size().width * 0.5, px(16.))
        });
        display.simulate_event(MouseDownEvent {
            position,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        display.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
        assert_eq!(zoomed.get(), resizable);
    }
}

#[gpui::test]
async fn fixed_window_omits_resize_and_zoom_but_can_leave_fullscreen(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let options = gpui::WindowOptions {
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    let handle = cx
        .to_async()
        .open_window(options, |_, app| app.new(|_| LinuxWindow(Style::Modern)))
        .await
        .expect("fixed window");
    let mut cx = VisualTestContext::from_window(handle.into(), cx);
    cx.simulate_accessibility_activation();
    client_frame(&mut cx, Tiling::default());
    let tree = cx.update(|w, _| w.debug_a11y_tree_json().expect("window controls"));
    assert!(tree.contains("Close window"));
    assert!(!tree.contains("Minimize window"));
    assert!(!tree.contains("Maximize window"));
    assert!(!captures_left_edge(&mut cx, 1.));
    let zoomed = Rc::new(Cell::new(false));
    let called = zoomed.clone();
    cx.update(|_, app| {
        app.on_action(move |_: &super::super::MaximizeWindow, _| called.set(true));
    });
    let position = point(px(100.), px(16.));
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        modifiers: Modifiers::default(),
        first_mouse: false,
    });
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());
    assert!(!zoomed.get());
    let width = cx.update(|w, _| {
        w.toggle_fullscreen();
        w.refresh();
        w.viewport_size().width
    });
    cx.run_until_parked();
    let tree = cx.update(|w, _| w.debug_a11y_tree_json().expect("fullscreen controls"));
    assert!(tree.contains("Restore window"));
    assert!(!tree.contains("Minimize window"));
    cx.simulate_click(point(width - px(69.), px(16.)), Modifiers::default());
    assert!(!cx.update(|w, _| w.is_fullscreen()));
}

#[gpui::test]
fn native_frame_tracks_decoration_changes_and_keeps_buttons_above_resize(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    cx.update(theme::init);
    let (view, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Modern));
    cx.simulate_accessibility_activation();
    let (handle, width) = cx.update(|w, _| (w.window_handle(), w.viewport_size().width));
    client_frame(cx, Tiling::default());
    cx.update(|w, _| {
        let tree = w.debug_a11y_tree_json().expect("accessibility tree");
        for label in ["Minimize window", "Maximize window", "Close window"] {
            assert!(tree.contains(label), "{label}");
        }
        assert_eq!(w.client_inset(), Some(px(0.)));
        let body = w
            .painted_quads()
            .into_iter()
            .find(|q| q.background.as_solid() == Some(rgb(0x123456)))
            .expect("content below Modern's title");
        assert_eq!(body.bounds.top(), px(33.).scale(w.scale_factor()));
    });
    let zooms = Rc::new(Cell::new(0));
    let calls = zooms.clone();
    cx.update(|_, app| {
        app.on_action(move |_: &super::super::MaximizeWindow, _| calls.set(calls.get() + 1));
    });
    cx.simulate_click(point(width - px(70.), px(3.)), Modifiers::default());
    assert_eq!(zooms.get(), 1);
    let position = point(width * 0.5, px(16.));
    // The test platform panics on start_window_move, so the first
    // click also verifies that movement waits for an actual drag.
    cx.simulate_click(position, Modifiers::default());
    assert_eq!(zooms.get(), 1, "the first title click must not zoom");
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        click_count: 2,
        modifiers: Modifiers::default(),
        first_mouse: false,
    });
    assert_eq!(zooms.get(), 2);
    cx.simulate_mouse_up(position, MouseButton::Left, Modifiers::default());

    cx.update(|w, _| {
        w.toggle_fullscreen();
        w.refresh();
    });
    cx.run_until_parked();
    cx.simulate_click(point(width - px(69.), px(3.)), Modifiers::default());
    assert!(!cx.update(|w, _| w.is_fullscreen()));
    assert_eq!(zooms.get(), 2);

    view.write(cx, LinuxWindow(Style::Glass));
    cx.run_until_parked();
    cx.update(|w, _| {
        assert!(w
            .debug_a11y_tree_json()
            .expect("client frame")
            .contains("Close window"));
    });
    cx.simulate_window_decorations_change(handle, Decorations::Server);
    cx.update(|w, _| w.refresh());
    cx.run_until_parked();
    cx.update(|w, _| {
        assert!(!w
            .debug_a11y_tree_json()
            .expect("server frame")
            .contains("Close window"));
        let body = w
            .painted_quads()
            .into_iter()
            .find(|q| q.background.as_solid() == Some(rgb(0x123456)))
            .expect("unframed content");
        assert_eq!(
            body.bounds,
            Rect::new(Default::default(), w.viewport_size()).scale(w.scale_factor())
        );
    });
}

#[gpui::test]
fn retro_minimize_tracks_a_held_press_across_the_button_boundary(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (_, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Retro));
    client_frame(cx, Tiling::default());
    let calls = Rc::new(Cell::new(0));
    let count = calls.clone();
    let width = cx.update(|w, app| {
        app.on_action(move |_: &super::super::MinimizeWindow, _| count.set(count.get() + 1));
        f32::from(w.viewport_size().width)
    });
    let button = point(px(width - 48.), px(13.));
    let outside = point(px(width - 60.), px(13.));
    let keys = Modifiers::default();
    let left = MouseButton::Left;
    let right = MouseButton::Right;
    // A sunken button shifts the black minimize stroke one pixel down and right.
    let stroke = |cx: &mut VisualTestContext, offset: f32| {
        cx.update(|w, _| {
            let bounds = rect(width - 52. + offset, 15. + offset, 6., 2.).scale(w.scale_factor());
            assert!(
                w.painted_quads().iter().any(|q| {
                    q.bounds == bounds && q.background.as_solid() == Some(Hsla::black())
                }),
                "missing minimize stroke at {bounds:?}"
            );
        });
    };
    cx.simulate_mouse_move(button, None, keys);
    stroke(cx, 0.);
    cx.simulate_mouse_down(button, right, keys);
    stroke(cx, 0.);
    cx.simulate_mouse_up(button, right, keys);
    cx.simulate_mouse_down(button, left, keys);
    stroke(cx, 1.);
    cx.simulate_mouse_move(outside, left, keys);
    stroke(cx, 0.);
    cx.simulate_mouse_up(outside, left, keys);
    cx.simulate_mouse_move(button, None, keys);
    stroke(cx, 0.);
    assert_eq!(calls.get(), 0);

    // Releasing another button must neither activate nor lift the face.
    cx.simulate_mouse_down(button, left, keys);
    cx.simulate_mouse_down(button, right, keys);
    cx.simulate_mouse_up(button, right, keys);
    stroke(cx, 1.);
    assert_eq!(calls.get(), 0);
    cx.simulate_mouse_up(outside, left, keys);
    stroke(cx, 0.);
    cx.simulate_click(button, keys);
    assert_eq!(calls.get(), 1);
    stroke(cx, 0.);

    // Re-entry must repaint even if nothing else in the window changes.
    cx.simulate_mouse_move(button, None, keys);
    cx.simulate_mouse_down(button, left, keys);
    cx.simulate_mouse_move(outside, left, keys);
    stroke(cx, 0.);
    cx.simulate_mouse_move(button, left, keys);
    stroke(cx, 1.);
    cx.simulate_mouse_up(button, left, keys);
    assert_eq!(calls.get(), 2);
}

#[gpui::test]
fn restore_shows_two_windows_with_no_strokes_bleeding_through_the_front(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| LinuxWindow(Style::Retro));
    client_frame(cx, Tiling::default());
    cx.update(|w, _| {
        w.toggle_fullscreen();
        w.refresh();
    });
    cx.run_until_parked();
    for (style, ink, front, back) in [
        (
            Style::Retro,
            Hsla::black(),
            rect(3., 5., 6., 6.),
            rect(5., 2., 6., 6.),
        ),
        (
            Style::Luna,
            Hsla::white(),
            rect(5., 8., 8., 8.),
            rect(8., 4., 8., 8.),
        ),
    ] {
        view.write(cx, LinuxWindow(style));
        cx.run_until_parked();
        cx.update(|w, _| {
            let full = Rect::new(Default::default(), w.viewport_size());
            let (bar, _) = layout(client_metrics(style), full, true);
            let button = captions(style.family(), bar)[1].1;
            let quads = w.painted_quads();
            let painted = |x, y| {
                let p = (button.origin + point(x, y)).scale(w.scale_factor());
                quads.iter().any(|q| {
                    q.background.as_solid() == Some(ink)
                        && q.bounds.contains(&p)
                        && q.content_mask.bounds.contains(&p)
                })
            };
            let overlap = back.bottom() - px(0.5);
            assert!(painted(back.center().x, back.top() + px(0.5)));
            assert!(painted(back.left() + px(0.5), front.top() - px(0.5)));
            assert!(painted(front.right() + px(0.5), overlap));
            assert!(!painted(back.left() + px(0.5), overlap), "{style:?}");
            assert!(painted(front.center().x, front.bottom() - px(0.5)));
        });
    }
}

#[gpui::test]
fn activating_the_window_lights_the_title_and_strengthens_the_fluent_border(
    cx: &mut TestAppContext,
) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = cx.add_window_view(|_, _| sample(Style::Fluent, false));
    let palette = sample(Style::Fluent, false).0.palette;
    let border = |cx: &mut VisualTestContext, color| {
        cx.update(|w, _| {
            let full = Rect::new(Default::default(), w.viewport_size()).scale(w.scale_factor());
            assert!(w.painted_quads().iter().any(|q| {
                q.bounds == full && q.border_color == color && q.border_widths.top.0 > 0.
            }));
        });
    };
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    border(cx, palette.strong_line);
    for (start, end) in [(0x000080, 0x1084d0), (0x204060, 0x8496a8)] {
        let mut retro = sample(Style::Retro, false);
        retro.0.palette.bar = rgb(start);
        view.write(cx, retro);
        cx.run_until_parked();
        cx.update(|w, _| {
            let gradient = shade::across(rgb(start), rgb(end));
            assert!(w.painted_quads().iter().any(|q| q.background == gradient));
        });
    }
    view.write(cx, sample(Style::Aqua, false));
    cx.run_until_parked();
    cx.update(|w, _| {
        let line =
            rect(6., 22., f32::from(w.viewport_size().width) - 12., 1.).scale(w.scale_factor());
        assert!(w
            .painted_quads()
            .iter()
            .any(|q| q.bounds == line && q.background.as_solid() == Some(gray(0x8c))));
    });
    cx.deactivate_window();
    view.write(cx, sample(Style::Fluent, false));
    cx.run_until_parked();
    border(cx, palette.line);
}

#[gpui::test]
fn only_dark_glass_shades_the_page_over_the_backdrop(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    struct Page(Style, bool);
    impl gpui::Render for Page {
        fn render(&mut self, w: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            let wallpaper = art(|b, w| w.paint_quad(fill(b, rgb(0x123456))));
            wrap(
                div().into_any_element(),
                sample(self.0, self.1).0,
                0.,
                w,
                false,
                Some(wallpaper.into_any_element()),
                None,
            )
        }
    }
    let (view, cx) = cx.add_window_view(|_, _| Page(Style::Glass, false));
    for (style, dark) in [
        (Style::Glass, false),
        (Style::Glass, true),
        (Style::Fluent, true),
    ] {
        view.write(cx, Page(style, dark));
        cx.run_until_parked();
        cx.update(|w, _| {
            let p = sample(style, dark).0.palette;
            let full = Rect::new(Default::default(), w.viewport_size());
            let (_, page) = layout(client_metrics(style), full, false);
            let quads = w.painted_quads();
            let background = quads
                .iter()
                .find(|q| q.bounds == page.scale(w.scale_factor()))
                .expect("page background")
                .background;
            if style == Style::Glass && dark {
                assert_eq!(background, shade::gradient(rgb(0x26292d), p.canvas));
            } else {
                assert_eq!(background.as_solid(), Some(p.canvas));
            }
            let wallpaper = quads
                .iter()
                .find(|q| q.background.as_solid() == Some(rgb(0x123456)));
            if let Some(wallpaper) = wallpaper {
                assert_eq!(style, Style::Glass);
                assert_eq!(wallpaper.bounds, full.scale(w.scale_factor()));
            }
        });
    }
}

#[gpui::test]
fn all_styles_paint_in_the_same_native_window(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    cx.update(theme::init);
    let (view, cx) = cx.add_window_view(|_, _| sample(Style::Modern, false));
    for style in Style::ALL {
        for dark in [false, true] {
            let sample = sample(style, dark);
            let p = sample.0.palette;
            view.write(cx, sample);
            cx.run_until_parked();
            cx.update(|w, _| {
                let quads = w.painted_quads();
                let has_fill = |color| quads.iter().any(|q| q.background.as_solid() == Some(color));
                assert!(has_fill(p.surface), "{style:?}, dark={dark}");
                if style == Style::Glass {
                    assert!(has_fill(super::super::aero::mix(
                        p.glass,
                        w.is_window_active()
                    )));
                }
                if matches!(
                    style,
                    Style::Luna | Style::Aqua | Style::Glass | Style::Retro
                ) {
                    assert!(
                        quads.iter().any(|q| q.background.as_solid().is_none()),
                        "{style:?}"
                    );
                }
            });
        }
    }
}

#[gpui::test]
fn double_click_and_restore_button_both_leave_fullscreen(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (_, cx) = cx.add_window_view(|_, _| sample(Style::Fluent, false));
    for button in [true, false] {
        cx.update(|w, _| {
            w.toggle_fullscreen();
            w.refresh();
        });
        cx.run_until_parked();
        let width = cx.update(|w, _| w.viewport_size().width);
        if button {
            // The second button, inside the usual resize strip.
            cx.simulate_click(point(width - px(69.), px(3.)), Modifiers::default());
        } else {
            cx.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: point(width * 0.5, px(16.)),
                click_count: 2,
                modifiers: Modifiers::default(),
                first_mouse: false,
            });
        }
        assert!(!cx.update(|w, _| w.is_fullscreen()));
    }
}

#[test]
fn the_desktop_comes_from_its_names() {
    assert_eq!(Desktop::of(Some("KDE")), Desktop::Kde);
    assert_eq!(Desktop::of(Some("ubuntu:KDE")), Desktop::Kde);
    for names in [
        "GNOME",
        "gnome",
        "ubuntu:GNOME",
        "GNOME-Classic:GNOME",
        "GNOME-Flashback:GNOME",
        "pop:GNOME",
    ] {
        assert_eq!(Desktop::of(Some(names)), Desktop::Gnome, "{names}");
    }
    for names in [
        None,
        Some(""),
        Some("KDEX"),
        Some("GNOMEX"),
        Some("Budgie:GNOME"),
        Some("X-Cinnamon"),
        Some("XFCE"),
        Some("MATE"),
        Some("COSMIC"),
        Some("LXQt"),
        Some("Pantheon"),
        Some("sway"),
        Some("Hyprland"),
    ] {
        assert_eq!(Desktop::of(names), Desktop::Other, "{names:?}");
    }
}

#[test]
fn automatic_picks_the_style_that_copies_the_desktop() {
    assert_eq!(Desktop::Mac.style(), Style::Liquid);
    assert_eq!(Desktop::Kde.style(), Style::Breeze);
    assert_eq!(Desktop::Gnome.style(), Style::Adwaita);
    assert_eq!(Desktop::Other.style(), Style::Modern);
    // Where Automatic copies the desktop's own look, the system's frame
    // stays, but GNOME draws none for apps.
    for desktop in [Desktop::Other, Desktop::Kde, Desktop::Mac] {
        assert!(system_frame(desktop.style(), desktop), "{desktop:?}");
    }
    assert!(!system_frame(Style::Adwaita, Desktop::Gnome));
}

#[test]
fn the_desktop_set_reads_back() {
    for desktop in [Desktop::Kde, Desktop::Mac, Desktop::Gnome, Desktop::Other] {
        assert_eq!(Desktop::from_code(desktop as u8), desktop);
    }
}

#[test]
fn a_style_keeps_the_system_frame_on_the_desktop_it_copies() {
    let desktops = [Desktop::Other, Desktop::Kde, Desktop::Mac, Desktop::Gnome];
    for style in Style::ALL {
        for desktop in desktops {
            let system = matches!(
                (style, desktop),
                (Style::Modern, _) | (Style::Breeze, Desktop::Kde) | (Style::Liquid, Desktop::Mac)
            );
            assert_eq!(
                system_frame(style, desktop),
                system,
                "{style:?} {desktop:?}"
            );
        }
    }
    // GNOME has no frame of its own for apps, so GNOME 51 never asks.
    assert!(!system_frame(Style::Adwaita, Desktop::Other));
}

#[test]
fn only_macos_27_lays_out_a_bar_under_the_system_frame() {
    assert_eq!(drawn(Style::Breeze, Desktop::Kde), None);
    assert_eq!(drawn(Style::Modern, Desktop::Mac), None);
    assert_eq!(drawn(Style::Liquid, Desktop::Mac), metrics(Style::Liquid));
    // The styles that copy another desktop still draw theirs.
    assert_eq!(drawn(Style::Breeze, Desktop::Mac), metrics(Style::Breeze));
    assert_eq!(drawn(Style::Luna, Desktop::Kde), metrics(Style::Luna));
    assert_eq!(drawn(Style::Aqua, Desktop::Mac), metrics(Style::Aqua));
}

#[test]
fn title_and_buttons_stay_above_the_app() {
    for style in Style::ALL {
        let Some(metrics) = drawn(style, Desktop::Other) else {
            assert_eq!(style, Style::Modern);
            continue;
        };
        for maximized in [true, false] {
            let full = rect(11., 7., 800., 600.);
            let (bar, inner) = layout(metrics, full, maximized);
            let side = px(if maximized { 0. } else { metrics.side });
            assert_eq!(bar.left(), full.left() + side);
            assert_eq!(bar.right(), full.right() - side);
            assert_eq!(
                bar.top(),
                full.top() + px(if maximized { 0. } else { metrics.top })
            );
            assert_eq!(bar.size.height, px(metrics.title));
            assert_eq!(inner.top(), bar.bottom() + px(metrics.below));
            assert_eq!(inner.left(), bar.left());
            assert_eq!(inner.right(), bar.right());
            assert_eq!(inner.bottom(), full.bottom() - side);
            let buttons = captions(style.family(), bar);
            assert_eq!(buttons.len(), if style == Style::Adwaita { 1 } else { 3 });
            for (i, (caption, b)) in buttons.iter().enumerate() {
                assert_eq!(bar.intersect(b), *b, "{style:?} {caption:?}");
                assert!(!b.intersects(&inner));
                if i > 0 {
                    assert!(buttons[i - 1].1.right() <= b.left());
                }
            }
            let close = buttons
                .iter()
                .find(|(c, _)| *c == Caption::Close)
                .expect("close");
            assert_eq!(
                close.1.center().x < bar.center().x,
                matches!(style, Style::Aqua | Style::Liquid)
            );
        }
    }
}

#[test]
fn caption_buttons_match_their_desktops() {
    let bar = rect(4., 0., 777., 30.);
    let xp = captions(Family::Luna, bar);
    assert_eq!(xp[2].1, rect(758., 6., 21., 21.));
    assert_eq!(xp[0].1.left(), px(712.));
    let glass = captions(Family::Glass, bar);
    assert_eq!(glass[2].1.size.width, px(46.));
    assert_eq!(glass[2].1.right(), bar.right());
    assert_eq!(glass[1].1.left() - glass[0].1.right(), px(1.));
    // A flush glass title keeps three pixels clear at the outside edge.
    for (left, gap) in [(0., 3.), (0.25, 3.), (0.5, 0.)] {
        let bar = rect(left, 0., 800., 30.);
        let close = captions(Family::Glass, bar)[2].1;
        assert_eq!(bar.right() - close.right(), px(gap));
    }
    let aqua = captions(Family::Gel, rect(1., 1., 800., 22.));
    assert_eq!(aqua[0], (Caption::Close, rect(9., 5., 14., 14.)));
    let breeze = captions(Family::Breeze, bar);
    assert_eq!(breeze[2], (Caption::Close, rect(755., 4., 22., 22.)));
    let fluent = captions(Family::Fluent, rect(0., 0., 800., 32.));
    assert_eq!(fluent[2].1, rect(754., 0., 46., 32.));
    assert_eq!(fluent[1].1.right(), fluent[2].1.left());
    let mac = captions(Family::Liquid, rect(0., 0., 800., 52.));
    assert_eq!(mac[0].1.center(), point(px(26.), px(26.)));
    assert_eq!(mac[2].1.center().x, px(72.));
    assert_eq!(Caption::Maximize.label(true), "Restore window");
    assert_eq!(Caption::Maximize.label(false), "Maximize window");
}

#[test]
fn handles_cover_only_the_outer_strips_and_all_eight_directions() {
    use ResizeEdge::*;
    let areas = handles(rect(0., 0., 800., 600.), 5., Tiling::default());
    let edge = |x, y| {
        areas
            .iter()
            .find(|(_, b)| b.contains(&point(px(x), px(y))))
            .map(|(edge, _)| *edge)
    };
    for (x, y, want) in [
        (1., 1., TopLeft),
        (14., 2., TopLeft),
        (15., 2., Top),
        (798., 6., TopRight),
        (798., 14., TopRight),
        (798., 15., Right),
        (2., 598., BottomLeft),
        (790., 598., BottomRight),
        (400., 2., Top),
        (400., 598., Bottom),
        (2., 300., Left),
        (798., 300., Right),
    ] {
        assert_eq!(edge(x, y), Some(want));
    }
    for (x, y) in [(6., 6.), (794., 594.), (400., 300.)] {
        assert_eq!(edge(x, y), None);
    }
    assert_ne!(cursor(TopLeft), cursor(TopRight));
}

#[test]
fn small_windows_keep_one_resize_target_per_border_pixel() {
    // On the short axis the corners meet in the middle. Even there,
    // the strips must leave the centre of the window to the app.
    for (width, height, inset) in [(24., 60., 4.), (72., 18., 3.), (36., 36., 5.)] {
        let full = rect(11., 7., width, height);
        let content = full.inset(px(inset));
        let areas = handles(full, 5., Tiling::default());
        for (_, area) in &areas {
            assert_eq!(area.intersect(&full), *area);
        }
        for y in 0..height as usize {
            for x in 0..width as usize {
                let p = full.origin + point(px(x as f32), px(y as f32));
                let hits = areas.iter().filter(|(_, b)| b.contains(&p)).count();
                assert_eq!(
                    hits,
                    usize::from(!content.contains(&p)),
                    "{full:?} at {p:?}"
                );
            }
        }
    }
}

#[test]
fn tiled_edges_have_no_resize_grab_and_free_edges_reach_the_corner() {
    use ResizeEdge::*;
    let full = rect(0., 0., 800., 600.);
    for mask in 0..16 {
        let tiled = Tiling {
            top: mask & 1 != 0,
            bottom: mask & 2 != 0,
            left: mask & 4 != 0,
            right: mask & 8 != 0,
        };
        let areas = handles(full, 5., tiled);
        for (x, y, horizontal, vertical, corner) in [
            (1., 1., (Top, tiled.top), (Left, tiled.left), TopLeft),
            (799., 1., (Top, tiled.top), (Right, tiled.right), TopRight),
            (
                1.,
                599.,
                (Bottom, tiled.bottom),
                (Left, tiled.left),
                BottomLeft,
            ),
            (
                799.,
                599.,
                (Bottom, tiled.bottom),
                (Right, tiled.right),
                BottomRight,
            ),
        ] {
            let expected = match (horizontal.1, vertical.1) {
                (false, false) => Some(corner),
                (true, false) => Some(vertical.0),
                (false, true) => Some(horizontal.0),
                (true, true) => None,
            };
            let mut hits = areas
                .iter()
                .filter(|(_, b)| b.contains(&point(px(x), px(y))))
                .map(|(edge, _)| *edge);
            assert_eq!(hits.next(), expected, "{tiled:?} {corner:?}");
            assert_eq!(hits.next(), None);
        }
    }
}

#[test]
fn maximized_windows_are_square_and_tiger_only_rounds_the_top() {
    for style in Style::ALL {
        let scheme = theme::Scheme {
            style,
            ..Default::default()
        };
        let skin = Skin {
            scheme,
            palette: Palette::of(scheme, false),
        };
        let state = WindowState {
            active: true,
            maximized: true,
            tiling: Tiling::default(),
        };
        assert_eq!(corners(skin, state), Corners::default());
        let tiled = WindowState {
            maximized: false,
            tiling: Tiling::tiled(),
            ..state
        };
        assert_eq!(corners(skin, tiled), Corners::default());
        let normal = corners(
            skin,
            WindowState {
                maximized: false,
                ..state
            },
        );
        if style == Style::Aqua {
            assert_eq!(normal.top_left, px(5.));
            assert_eq!(normal.bottom_left, px(0.));
        }
    }
}
