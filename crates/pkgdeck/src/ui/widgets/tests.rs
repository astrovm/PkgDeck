use super::*;
use crate::{
    media::WebLoader,
    model::{Page, Variable},
    settings::{Appearance, Style},
    ui::{page::LaunchDraft, scene::app_with},
};
use gpui::{point, px, AppContext, Entity, Modifiers, TestAppContext, VisualTestContext};
use serde_json::{json, Value};
use std::time::Duration;

fn view(cx: &mut TestAppContext) -> Entity<Window> {
    let app = app_with(Page::Installed, Style::Modern, Appearance::Dark, json!([]));
    cx.new(|cx| Window::new(app, cx))
}

#[gpui::test]
fn edits_only_change_the_addressed_field_of_a_live_draft(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    view(cx).update(cx, |view, cx| {
        let edits = [
            (Field::RepoName, "nightly"),
            (Field::RepoUrl, "https://example.invalid/test.flatpakrepo"),
            (Field::Arguments, "--name 'two words'"),
            (Field::VariableName(1), "LANG"),
            (Field::VariableValue(1), "es_AR.UTF-8"),
            (Field::UpdateSource, "owner/project"),
        ];
        view.app.ui.add_repo = Some(Default::default());
        view.app.ui.launch_draft = Some(LaunchDraft {
            environment: vec![Variable::default(); 2],
            ..Default::default()
        });
        view.app.ui.source_draft = Some(("package-id".into(), "old/source".into()));
        for (field, value) in edits {
            view.edited(field, value, cx);
        }
        let repo = view.app.ui.add_repo.as_ref().expect("repository");
        assert_eq!(repo.name, "nightly");
        assert_eq!(repo.url, "https://example.invalid/test.flatpakrepo");
        let launch = view.app.ui.launch_draft.as_mut().expect("launch settings");
        assert_eq!(launch.arguments, "--name 'two words'");
        assert_eq!(launch.environment[0], Variable::default());
        assert_eq!(launch.environment[1].name, "LANG");
        assert_eq!(launch.environment[1].value, "es_AR.UTF-8");
        assert_eq!(
            view.app.ui.source_draft,
            Some(("package-id".into(), "owner/project".into()))
        );

        // A queued input event may arrive after removing a row or closing its editor.
        launch.environment.pop();
        view.edited(Field::VariableValue(1), "late", cx);
        assert_eq!(
            view.app
                .ui
                .launch_draft
                .take()
                .expect("launch settings")
                .environment,
            [Variable::default()]
        );
        view.app.ui.add_repo = None;
        view.app.ui.source_draft = None;
        for (field, _) in edits {
            view.edited(field, "late", cx);
        }
        assert!(view.app.ui.add_repo.is_none());
        assert!(view.app.ui.launch_draft.is_none());
        assert!(view.app.ui.source_draft.is_none());
    });
}

#[gpui::test]
fn destructive_buttons_reserve_the_red_fill_for_primary_actions(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    view(cx).update(cx, |view, cx| {
        view.skin.palette = Palette::of(view.skin.scheme, true);
        let p = view.skin.palette;
        for (primary, danger, selected, ink, fill) in [
            (true, true, false, gpui::black(), p.danger),
            (true, false, false, p.accent_ink, p.accent),
            (false, true, false, p.danger, p.surface),
            (false, false, true, p.accent, p.selection),
            (false, false, false, p.ink, p.surface),
        ] {
            let mut button = Button::new("Action")
                .primary(primary)
                .danger(danger)
                .selected(selected)
                .show(view, cx, |_| {});
            assert_eq!(button.text_style().color, Some(ink));
            assert_eq!(button.style().background, Some(fill.into()));
        }
    });
}

#[gpui::test]
fn only_the_moving_spinner_requests_another_frame_at_the_scaled_icon_size(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    struct Icon {
        owner: Entity<Window>,
        name: &'static str,
        renders: usize,
    }
    impl Render for Icon {
        fn render(&mut self, _: &mut NativeWindow, cx: &mut Context<Self>) -> impl IntoElement {
            self.renders += 1;
            let owner = self.owner.read(cx);
            owner
                .icon(self.name, 20., owner.skin.palette.ink)
                .debug_selector(|| "icon".into())
        }
    }
    for (name, reduced, moving) in [
        ("spinner", false, true),
        ("spinner", true, false),
        ("search", false, false),
    ] {
        let owner = view(cx);
        owner.update(cx, |view, _| {
            view.scale = 1.25;
            view.app.settings.reduce_motion = false;
            view.app.platform.set_system_motion(reduced);
        });
        let (icon, cx) = cx.add_window_view(|_, _| Icon {
            owner,
            name,
            renders: 0,
        });
        let size = cx.debug_bounds("icon").expect("icon").size;
        assert_eq!(size, gpui::size(px(25.), px(25.)));
        let before = icon.read_with(cx, |icon, _| icon.renders);
        cx.executor().advance_clock(Duration::from_millis(45));
        cx.run_until_parked();
        let after = icon.read_with(cx, |icon, _| icon.renders);
        assert_eq!(after > before, moving, "{name}, reduce motion {reduced}");
    }
}

// Render controls in isolation so that a painted rectangle can be attributed
// to the control under test, including overlays painted outside its bounds.
struct Sample {
    view: Entity<Window>,
    build: fn(&mut Window, &mut Context<Window>) -> Div,
}

impl Render for Sample {
    fn render(&mut self, _: &mut NativeWindow, cx: &mut Context<Self>) -> impl IntoElement {
        self.view.update(cx, self.build)
    }
}

fn sample(
    cx: &mut TestAppContext,
    build: fn(&mut Window, &mut Context<Window>) -> Div,
) -> (Entity<Window>, &mut VisualTestContext) {
    cx.update(crate::setup);
    let view = view(cx);
    let (_, cx) = cx.add_window_view(|_, _| Sample {
        view: view.clone(),
        build,
    });
    cx.simulate_accessibility_activation();
    redraw(cx);
    (view, cx)
}

fn redraw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.simulate_next_frame(cx);
        window.refresh();
    });
    cx.run_until_parked();
}

fn aria(cx: &mut VisualTestContext, role: &str, label: &str) -> Value {
    let tree = cx
        .update(|window, _| window.debug_a11y_tree_json())
        .expect("accessible tree");
    let tree: Value = serde_json::from_str(&tree).expect("GPUI frame");
    tree["nodes"]
        .as_object()
        .expect("nodes")
        .values()
        .map(|node| &node["aria"])
        .find(|node| node["role"] == role && node["label"] == label)
        .unwrap_or_else(|| panic!("missing {role} {label}"))
        .clone()
}

#[gpui::test]
fn nested_scrollers_reveal_only_the_distance_left_after_the_inner_scroll(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = sample(cx, |view, _| {
        let gap = |height| div().h(px(height)).flex_none();
        let target = gap(30.)
            .id("target")
            .keyboard_control()
            .debug_selector(|| "Target".into());
        let inner = column()
            .id("inner")
            .h(px(48.))
            .flex_none()
            .overflow_y_scroll()
            .follow_focus(&view.settings_scroll[0])
            .child(gap(70.))
            .child(target)
            .child(gap(100.));
        let outer = column()
            .id("outer")
            .h(px(100.))
            .overflow_y_scroll()
            .follow_focus(&view.modal_scroll)
            .child(gap(135.))
            .child(inner)
            .child(gap(100.));
        div().w(px(200.)).child(outer)
    });
    let (outer, inner) = view.read_with(cx, |view, _| {
        (view.modal_scroll.clone(), view.settings_scroll[0].clone())
    });
    cx.update(|window, cx| window.focus_next(cx));
    // The inner pane has room for 9px above and below the control. The
    // outer pane can leave a full 16px at whichever edge it reveals.
    for (start_outer, start_inner, end_outer, top) in [
        (0., 0., 90., 54.),
        (160., 120., 128., 16.),
        (100., 61., 100., 44.),
    ] {
        outer.set_offset(point(px(0.), px(-start_outer)));
        inner.set_offset(point(px(0.), px(-start_inner)));
        redraw(cx);
        cx.dispatch_action(RevealFocus::default());
        redraw(cx);
        assert_eq!(inner.offset().y, px(-61.));
        assert_eq!(outer.offset().y, px(-end_outer));
        assert_eq!(cx.debug_bounds("Target").expect("target").top(), px(top));
    }
}

#[gpui::test]
fn button_and_checkbox_hints_appear_after_hover_and_clear_on_exit(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = sample(cx, |view, cx| {
        let clear = Button::new("Clear")
            .icon("cancel")
            .icon_only(true)
            .plain(true)
            .show(view, cx, |app| app.filter.clear());
        let toggle = view.checkbox(
            "include",
            "Include",
            view.app.duplicates_only,
            true,
            cx,
            |app, value| app.duplicates_only = value,
        );
        row()
            .h(px(50.))
            .child(clear)
            .child(hint(toggle, view.skin, "Include in update"))
    });
    let surface = view.read_with(cx, |view, _| view.skin.palette.surface);
    let tooltip = |cx: &mut VisualTestContext| {
        cx.update(|window, _| {
            window.painted_quads().iter().any(|quad| {
                quad.background.as_solid() == Some(surface)
                    && quad.bounds.size.width.0 > 18. * window.scale_factor()
            })
        })
    };
    for (role, name, description) in [
        ("Button", "Clear", "Clear"),
        ("CheckBox", "Include", "Include in update"),
    ] {
        assert_eq!(aria(cx, role, name)["description"], description);
        let target = cx.debug_bounds(name).expect("hit target");
        cx.simulate_mouse_move(target.center(), None, Modifiers::default());
        redraw(cx);
        assert!(!tooltip(cx));
        cx.executor().advance_clock(Duration::from_millis(501));
        redraw(cx);
        assert!(tooltip(cx), "no tooltip for {name}");
        cx.simulate_mouse_move(point(px(300.), px(100.)), None, Modifiers::default());
        redraw(cx);
        assert!(!tooltip(cx));
    }
    let checkbox = cx.debug_bounds("Include").expect("checkbox");
    for (expected, toggled) in [(true, "True"), (false, "False")] {
        cx.simulate_click(checkbox.center(), Modifiers::default());
        redraw(cx);
        view.read_with(cx, |view, _| assert_eq!(view.app.duplicates_only, expected));
        assert_eq!(aria(cx, "CheckBox", "Include")["toggled"], toggled);
    }
}

#[gpui::test]
fn a_progress_segment_sweeps_until_the_first_positive_measurement(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = sample(cx, |view, _| {
        column().w(px(200.)).child(view.progress_bar(
            "download",
            "Download".into(),
            view.app.progress.bar(),
        ))
    });
    let accent = view.read_with(cx, |view, _| view.skin.palette.accent);
    let check = |cx: &mut VisualTestContext, left: f32, width: f32| {
        redraw(cx);
        cx.update(|window, _| {
            let fill = window
                .painted_quads()
                .into_iter()
                .find(|quad| quad.background.as_solid() == Some(accent))
                .expect("visible progress segment");
            let scale = window.scale_factor();
            assert!((fill.bounds.left().0 / scale - left).abs() < 1.);
            assert!((fill.bounds.size.width.0 / scale - width).abs() < 1.);
        });
    };
    let progress = |cx: &mut VisualTestContext| aria(cx, "ProgressIndicator", "Download");
    assert!(progress(cx)["numeric_value"].is_null());
    check(cx, 70., 60.);
    view.update(cx, |view, _| {
        view.app.platform.set_system_motion(false);
        view.app.settings.reduce_motion = false;
        view.app.progress.fraction = Some(0.);
    });
    // The 200px track starts at phase 0.35, then advances one fifth of a cycle.
    check(cx, 13.255, 60.);
    assert_eq!(progress(cx)["numeric_value"], 0.);
    cx.executor().advance_clock(Duration::from_millis(250));
    check(cx, 89.435, 60.);
    view.update(cx, |view, _| view.app.progress.fraction = Some(0.25));
    check(cx, 0., 50.);
    assert_eq!(progress(cx)["numeric_value"], 0.25);
}

#[gpui::test]
fn local_and_cached_pictures_replace_the_scaled_monogram_and_keep_their_names(
    cx: &mut TestAppContext,
) {
    let _session = crate::ui::scene::TestSession::new(cx);
    use sha2::{Digest, Sha256};
    use std::{fs, time::Instant};
    const URL: &str = "https://example.invalid/logo.png";
    const LOCAL: &str = concat!("file://", env!("CARGO_MANIFEST_DIR"), "/assets/logo-64.png");
    const LOGO: &[u8] = include_bytes!("../../../assets/logo-64.png");
    let (view, cx) = sample(cx, |view, _| {
        view.scale = 2.;
        row().children(
            [(URL, "Remote"), (LOCAL, "Local"), ("", "Missing")]
                .map(|(uri, label)| view.picture(uri, "dnf", label).size(px(64.))),
        )
    });
    // The fallback initials have a square border. A decoded image has none.
    let monograms = |cx: &mut VisualTestContext| {
        cx.update(|window, _| {
            let mut centers = window
                .painted_quads()
                .into_iter()
                .filter(|quad| quad.bounds.size.width.0 == 46. * window.scale_factor())
                .map(|quad| (quad.bounds.center().x.0 / window.scale_factor()).round() as i32)
                .collect::<Vec<_>>();
            centers.sort_unstable();
            centers.dedup();
            centers
        })
    };
    assert_eq!(monograms(cx), [32, 160]);
    assert_eq!(aria(cx, "Image", "Remote")["label"], "Remote");
    view.read_with(cx, |view, cx| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/logo-64.png");
        assert!(!gpui::ImageSource::from(path).is_asset_cached(cx));
        let local = view.local_pictures.as_ref().expect("window cache");
        assert_eq!(local.read(cx).len(), 1);
    });

    // Seed the media worker's disk cache before enabling it. No HTTP request
    // is necessary, even on the first lookup.
    let dir = std::env::temp_dir().join(format!("pkgdeck-widget-media-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("cache directory");
    let file = dir.join(hex::encode(Sha256::digest(URL.as_bytes())));
    fs::write(&file, LOGO).expect("cached logo");
    view.update(cx, |view, _| {
        view.media = Some(WebLoader::new(Some(dir.clone())))
    });
    redraw(cx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while view.read_with(cx, |view, _| {
        view.media.as_ref().expect("loader").byte_size()
    }) != LOGO.len()
    {
        assert!(Instant::now() < deadline, "cached image was not read");
        std::thread::sleep(Duration::from_millis(1));
    }
    fs::remove_file(file).expect("remove logo");
    fs::remove_dir(dir).expect("remove test cache");
    redraw(cx);
    redraw(cx);
    assert_eq!(monograms(cx), [160]);
    let image = view.read_with(cx, |view, _| {
        view.media
            .as_ref()
            .expect("loader")
            .load(URL)
            .expect("cached image")
            .expect("loaded bytes")
    });
    for label in ["Remote", "Local", "Missing"] {
        assert_eq!(aria(cx, "Image", label)["label"], label);
    }

    // Another consumer still needs this decode after the picture leaves the tree.
    cx.update(|_, cx| {
        assert!(image.is_asset_cached(cx));
        image.claim_asset(cx);
    });
    view.update(cx, |view, _| {
        view.media = None;
        view.local_pictures = None;
    });
    redraw(cx);
    assert_eq!(monograms(cx), [32, 96, 160]);
    cx.update(|_, cx| {
        assert!(image.is_asset_cached(cx));
        image.clone().release_asset(cx);
        assert!(!image.is_asset_cached(cx));
    });
}

#[gpui::test]
fn toolbar_symbols_grow_with_the_text_scale(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    view(cx).update(cx, |view, _| {
        view.scale = 1.25;
        let mut symbol = view.symbol("settings", 16., Hsla::white());
        let size = &symbol.style().size;
        assert_eq!(size.width, Some(px(20.).into()));
        assert_eq!(size.height, Some(px(20.).into()));
    });
}

#[gpui::test]
fn primary_actions_keep_the_ink_of_their_painted_button(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    view(cx).update(cx, |view, cx| {
        for style in Style::ALL {
            for dark in [false, true] {
                for accent in [
                    crate::settings::Accent::Blue,
                    crate::settings::Accent::Green,
                ] {
                    view.skin.scheme.style = style;
                    view.skin.scheme.accent = accent;
                    view.skin.scheme.tint_backgrounds = false;
                    view.skin.palette = Palette::of(view.skin.scheme, dark);
                    let mut expected = view.skin.button(true);
                    let mut button = Button::new("Install").primary(true).show(view, cx, |_| {});
                    assert_eq!(
                        button.text_style().color,
                        expected.text_style().color,
                        "{style:?} {accent:?} dark={dark}"
                    );
                }
            }
        }
    });
}

#[gpui::test]
fn removal_actions_paint_a_readable_red_face_in_each_theme(cx: &mut TestAppContext) {
    let _session = crate::ui::scene::TestSession::new(cx);
    let (view, cx) = sample(cx, |view, cx| {
        div().child(
            Button::new("Remove")
                .primary(true)
                .danger(true)
                .show(view, cx, |_| {}),
        )
    });
    cx.simulate_mouse_move(point(px(400.), px(300.)), None, Modifiers::none());
    for style in Style::ALL {
        for dark in [false, true] {
            let (face, ink) = view.update(cx, |view, cx| {
                view.skin.scheme.style = style;
                view.skin.palette = Palette::of(view.skin.scheme, dark);
                let mut button =
                    Button::new("Remove")
                        .primary(true)
                        .danger(true)
                        .show(view, cx, |_| {});
                let mut corners = match style {
                    Style::Aqua | Style::Liquid => div().rounded_full(),
                    _ => div().rounded(view.skin.round(9.)),
                };
                assert_eq!(button.style().corner_radii, corners.style().corner_radii);
                let ink = button.text_style().color.expect("button label");
                (view.skin.palette.danger, ink)
            });
            redraw(cx);
            let center = cx.debug_bounds("Remove").expect("remove action").center();
            cx.update(|window, _| {
                let at = center.scale(window.scale_factor());
                let painted = window
                    .painted_quads()
                    .iter()
                    .rev()
                    .find(|quad| {
                        quad.bounds.contains(&at) && quad.content_mask.bounds.contains(&at)
                    })
                    .expect("button face")
                    .background
                    .as_solid();
                assert_eq!(painted, Some(face), "{style:?} dark={dark}");
            });
            assert!(theme::contrast(face, ink) >= 4.5, "{style:?} dark={dark}");
        }
    }
}
