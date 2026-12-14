use super::*;
use crate::model::{Cleanup, Screenshot};

impl Pane {
    fn run_frame_callbacks(&mut self) -> usize {
        self.cx.update(|window, cx| window.simulate_next_frame(cx))
    }

    fn fills(&mut self, height: f32) -> Vec<(Bounds<Pixels>, f32)> {
        self.cx.update(|window, _| {
            let scale = window.scale_factor();
            let mut fills: Vec<_> = window
                .painted_quads()
                .into_iter()
                .filter(|q| q.bounds.size.height.0 == height * scale)
                .filter_map(|q| {
                    let ink = q
                        .background
                        .as_solid()
                        .filter(|ink| !ink.is_transparent())?;
                    Some((q.bounds.map(|p| px(p.0 / scale)), ink.a))
                })
                .collect();
            // GPUI can paint the center and edges of one rounded fill separately.
            fills.sort_by_key(|(b, _)| (b.top(), b.left()));
            fills.dedup();
            fills
        })
    }

    fn square(&mut self, edge: f32) -> Bounds<Pixels> {
        self.fills(edge)
            .into_iter()
            .map(|(b, _)| b)
            .find(|b| b.size.width == px(edge))
            .expect("painted square")
    }

    fn icon_width(&mut self, area: Bounds<Pixels>) -> Pixels {
        self.cx.update(|window, _| {
            let scale = window.scale_factor();
            let mut paints = Vec::new();
            for path in &window.rendered_scene().paths {
                path.append_to(&mut paints, &mut Vec::new(), &mut Vec::new());
            }
            let icon = paints
                .iter()
                .find(|p| area.scale(scale).contains(&p.bounds.center()))
                .expect("painted icon");
            px(icon.bounds.size.width.0 / scale)
        })
    }
}

#[test]
fn only_the_selected_installed_copy_offers_file_and_data_actions() {
    let mut app = appimage();
    app.app_file.without_fuse = true;
    app.app_file.bytes = Some(4096);
    app.app_file.modified = Some(1_700_000_000);
    app.details.description = "A résumé\nSecond line".into();
    app.details.publisher = "Studio".into();
    app.details.license = "MIT".into();
    app.details.homepage = "https://example.invalid/docs/".into();
    app.details.dependencies = vec!["libexample".into(), "runtime".into()];
    app.details.data = Some(AppData {
        folder: "/home/fixture/#café".into(),
        shown: "~/#café".into(),
        size: "1 MB".into(),
    });
    let mut pane = Pane::new(app);
    let warning = "Starts unpacked: FUSE 2 (libfuse2) is missing.";
    assert!(pane.has("Alert", warning));
    for label in [
        "Publisher",
        "License",
        "Size",
        "File",
        "Updated",
        "Data",
        "~/#café (1 MB)",
    ] {
        assert!(pane.has("Label", label), "{label}");
    }
    pane.copy("A résumé\nSecond line");
    pane.copy("/Applications/Demo.AppImage");
    pane.focus("example.invalid/docs ↗");
    assert_eq!(pane.focused()["role"], "Link");
    pane.activate();
    pane.click("Show in folder");
    pane.click("Open data folder");
    assert_eq!(
        pane.read(|app| app.platform.opened()),
        [
            "https://example.invalid/docs/",
            "file:///Applications/App%20Images",
            "file:///home/fixture/%23caf%C3%A9"
        ]
    );
    assert!(!pane.has("Label", "libexample"));
    for expanded in [true, false] {
        pane.click("Dependencies (2)");
        assert_eq!(
            pane.node("Button", "Dependencies (2)")["expanded"],
            expanded
        );
        assert_eq!(pane.has("Label", "libexample"), expanded);
        assert_eq!(pane.has("Label", "runtime"), expanded);
    }
    pane.change(|app| {
        app.opened = Some(Details {
            package: Some(package("appimage")),
            homepage: "file:///private".into(),
            location: "https://example.invalid/other".into(),
            ..Default::default()
        });
    });
    assert!(pane.nodes("Link").is_empty());
    assert!(pane.has("Label", "Homepage"));
    assert!(pane.has("Label", "Link"));
    assert!(!pane.has("Alert", warning));
    assert!(!pane.has("Button", "Show in folder"));
    assert!(!pane.has("Button", "Open data folder"));
    assert!(!pane.has("Label", "Size"));
    pane.copy("https://example.invalid/other");
}

#[test]
fn partial_and_mismatched_responses_only_reveal_current_text() {
    let mut app = installed("apt");
    app.rows[0].summary = "Short summary".into();
    app.details.more = true;
    app.details.publisher = "Publisher waiting for text".into();
    app.settings.reduce_motion = false;
    let mut pane = Pane::new(app);
    let loading = "Loading package details";
    assert!(pane.has("ProgressIndicator", loading));
    assert!(!pane.has("Label", "Publisher"));
    pane.change(|app| {
        app.details.description = "Full text".into();
        app.details_loaded = Instant::now();
    });
    assert!(pane.has("ProgressIndicator", loading));
    assert!(pane.has("Label", "Full text"));
    assert!(pane.has("Label", "Publisher waiting for text"));
    pane.change(|app| {
        app.details.more = false;
        app.details_loaded -= Duration::from_secs(1);
    });
    assert!(!pane.has("ProgressIndicator", loading));
    pane.copy("Full text");
    pane.change(|app| app.details.package = Some(package("flatpak")));
    assert!(!pane.has("Label", "Full text"));
    assert!(pane.has("ProgressIndicator", loading));
    pane.change(|app| {
        app.opened = Some(Details {
            package: Some(package("apt")),
            more: true,
            description: "Open file".into(),
            ..Default::default()
        })
    });
    assert!(!pane.has("ProgressIndicator", loading));
    assert!(pane.has("Label", "Open file"));
    pane.change(|app| {
        app.opened = None;
        app.deselect();
    });
    assert!(pane.nodes("ScrollView").is_empty());
    assert!(pane.nodes("Heading").is_empty());
}

#[test]
fn cleanup_uses_loaded_preview_and_rejects_a_second_action_during_review() {
    let app = selected(
        Page::Clean,
        json!([{
            "kind":"cleanup", "source":"apt", "name":"cache", "display_name":"APT cache",
            "bytes":2048, "summary":"Remove stale entries", "cleanup_key":"cached",
            "preview":"Old entries:\n /cache/one\n\n /cache/two "
        }]),
    );
    let mut pane = Pane::at(app, 320., 900., true);
    assert!(pane.has("Heading", "APT cache"));
    assert!(pane.has("Label", "APT"));
    // Header, reclaimed bytes, summary, note and the selectable paths.
    assert!(pane.scroll().bounds_for_item(4).is_some());
    assert!(pane.scroll().bounds_for_item(5).is_none());
    pane.copy("/cache/one\n/cache/two");
    let clean = pane.bounds("Clean");
    assert!(clean.top() > pane.bounds("Back").bottom());
    pane.change(|app| {
        app.details.cleanup = Some(Cleanup {
            summary: String::new(),
            preview: "/new/entry".into(),
            ..Default::default()
        });
        app.rows[0].bytes = Some(0);
    });
    assert!(!pane.has("Label", "/cache/one\n/cache/two"));
    pane.copy("/new/entry");
    // Just the scrolling header and item list remain. Empty summary, note
    // and zero bytes must not leave phantom sections in the keyboard order.
    assert!(pane.scroll().bounds_for_item(1).is_some());
    assert!(pane.scroll().bounds_for_item(2).is_none());
    pane.click("Clean");
    pane.read(|app| assert!(app.active_rows.contains(&app.rows[0].identity())));
    pane.change(|app| {
        app.review_on_page = true;
        app.confirmation = Some(model::Confirmation {
            action: "Clean".into(),
            body: "This cannot be undone.".into(),
            ..Default::default()
        });
    });
    assert_eq!(
        pane.nodes("Button")
            .iter()
            .filter(|n| n["label"] == "Clean" && enabled(n))
            .count(),
        1
    );
    pane.copy("This cannot be undone.");
    pane.click("Cancel");
    pane.click("Back");
    assert!(pane.read(|app| app.selected.is_none() && app.ui.focus_list));
}

#[test]
fn cleanup_in_a_single_pane_keeps_back_and_wraps_clean_only_below_the_limit() {
    for (width, beside) in [(433., false), (434., true)] {
        let app = selected(
            Page::Clean,
            json!([{"kind":"cleanup","name":"cache","source":"apt","cleanup_key":"cached"}]),
        );
        let mut pane = Pane::at(app, width, 800., true);
        let back = pane.bounds("Back");
        let clean = pane.bounds("Clean");
        assert!(!pane.has("Button", "Close details"));
        let icon = pane.square(44.);
        assert!(back.right() < icon.left());
        if beside {
            assert_eq!(clean.center().y, back.center().y);
            assert!(clean.left() > icon.right());
        } else {
            assert!(clean.top() > back.bottom());
            assert_eq!(clean.left(), back.left());
        }
    }
}

#[test]
fn wide_panel_places_the_action_beside_the_title_and_has_no_empty_preview() {
    let app = selected(
        Page::Clean,
        json!([{
            "kind":"cleanup", "name":"APT", "source":"apt", "cleanup_key":"cached"
        }]),
    );
    let mut pane = Pane::at(app, 600., 800., false);
    assert_eq!(
        pane.bounds("Clean").center().y,
        pane.bounds("Close details").center().y
    );
    assert!(!pane.has("Label", "APT"));
    assert!(pane.scroll().bounds_for_item(0).is_some());
    assert!(pane.scroll().bounds_for_item(1).is_none());
    pane.click("Close details");
    assert!(pane.read(|app| app.selected.is_none() && !app.page_open));
}

#[test]
fn source_and_failure_panels_copy_the_most_specific_available_explanation() {
    let mut app = selected(
        Page::Installed,
        json!([{
            "kind":"source", "source":"apt", "name":"APT", "summary":"Available locally"
        }]),
    );
    app.details = Details::default();
    let mut pane = Pane::at(app, 700., 800., false);
    let tile = pane.square(44.);
    let apt = pane.icon_width(tile);
    pane.copy("Available locally");
    pane.change(|app| {
        app.details.source = Some("apt".into());
        app.details.availability = "Available".into();
    });
    pane.copy("Available\nLast successful check: No successful check yet");
    // Failure rows are filtered from the list. Deliver the failure to the
    // already selected panel without rebuilding that list.
    pane.change(|app| {
        app.rows[0].kind = "failure".into();
        app.details.failure = Some(json!({"error":"Offline"}));
        app.details.hint = "Retry later".into();
    });
    pane.copy("Offline\nRetry later");
    // The warning triangle spans more of the tile than the APT box.
    assert!(pane.icon_width(tile) > apt);
    assert!(!pane.has("Button", "Clean"));
}

#[test]
fn opened_update_uses_the_up_arrow_instead_of_the_wider_install_tray() {
    let width = |action: &'static str| {
        let mut pane = Pane::new(opened(Details {
            package: Some(package("flatpak")),
            action: action.into(),
            ..Default::default()
        }));
        let button = pane.bounds(action);
        pane.icon_width(button)
    };
    assert!(width("Update") < width("Install"));
}

#[test]
fn source_badge_overlaps_the_lower_right_corner_at_each_picture_size() {
    for (width, open, edge) in [
        (307., false, 38.),
        (308., false, 52.),
        (613., true, 52.),
        (614., true, 72.),
    ] {
        let mut app = installed("apt");
        app.opened = open.then(|| app.details.clone());
        let mut pane = Pane::at(app, width, 850., true);
        let slot = pane.square(edge);
        // Without artwork the APT box should leave a broad gutter on both
        // sides. Measure the painted strokes, not just the background tile.
        let ink = pane.icon_width(slot);
        assert!(
            (px(edge * 0.4)..=px(edge * 0.5)).contains(&ink),
            "{edge}: {ink:?}"
        );
        pane.change(|app| {
            app.rows[0].icon = Some("https://example.invalid/icon.png".into());
            if let Some(data) = &mut app.opened {
                data.package = Some(app.rows[0].clone());
            }
        });
        assert!(pane.has("Image", "fixture"));
        let badge = pane.square(19.);
        assert_eq!(badge.right(), slot.right() + px(4.), "width {width}");
        assert_eq!(badge.bottom(), slot.bottom() + px(4.), "width {width}");
    }
}

fn shot(url: &str, caption: &str) -> Screenshot {
    Screenshot {
        url: url.into(),
        caption: caption.into(),
    }
}

impl Pane {
    fn gallery(&self) -> ScrollHandle {
        self.host
            .read_with(&self.cx, |host, _| host.gallery.clone())
            .expect("gallery")
    }
}

#[test]
fn gallery_filters_missing_images_scrolls_to_keyboard_focus_and_opens_the_captioned_copy() {
    let first = "https://example.invalid/a.png";
    let last = "https://example.invalid/b.png";
    let mut app = installed("apt");
    app.rows[0].icon = Some("https://example.invalid/icon.png".into());
    app.details.screenshots = Some(vec![
        shot("", "Empty"),
        shot(first, ""),
        shot(last, "Preview"),
    ]);
    let mut pane = Pane::at(app, 310., 850., true);
    assert!(pane.has("Image", "fixture"));
    assert!(!pane.has("Button", "Enlarge Empty"));
    assert!(pane.has("Button", "Enlarge Screenshot 2"));
    assert_eq!(
        pane.node("Button", "Enlarge Preview")["description"],
        "Preview"
    );
    assert!(pane.gallery().max_offset().x > px(0.));
    pane.focus("Enlarge Preview");
    assert!(pane.gallery().offset().x < px(0.));
    pane.activate();
    assert_eq!(
        pane.read(|app| app.ui.screenshot.clone()),
        Some((last.into(), "Preview".into()))
    );
    pane.key("shift-tab");
    assert_eq!(pane.focused()["label"], "Enlarge Screenshot 2");
    assert_eq!(pane.gallery().offset().x, px(0.));
    pane.activate();
    assert_eq!(
        pane.read(|app| app.ui.screenshot.clone()),
        Some((first.into(), String::new()))
    );
}

#[test]
fn gallery_dimensions_distinguish_narrow_selected_and_opened_packages() {
    for (width, open, w, h) in [
        (230., false, 192., 120.),
        (337., true, 200., 120.),
        (338., false, 260., 150.),
        (613., true, 260., 150.),
        (614., true, 360., 225.),
        (614., false, 260., 150.),
    ] {
        let mut app = installed("apt");
        app.details.screenshots = Some(vec![shot("https://example.invalid/preview", "Details")]);
        if open {
            app.opened = Some(app.details.clone());
        }
        let pane = Pane::at(app, width, 800., true);
        let image = pane.gallery().bounds_for_item(0).expect("screenshot");
        assert_eq!(
            image.size,
            size(px(w), px(h)),
            "width {width}, opened {open}"
        );
    }
}

#[test]
fn empty_and_failed_galleries_leave_no_section_or_focus_target() {
    use sha2::{Digest, Sha256};
    let url = "https://example.invalid/invalid";
    let cache = std::env::temp_dir().join(format!("pkgdeck-page-media-{}", std::process::id()));
    std::fs::create_dir(&cache).expect("fresh test cache");
    let file = cache.join(hex::encode(Sha256::digest(url.as_bytes())));
    std::fs::write(&file, b"invalid image").expect("seed media cache");
    let good = "https://example.invalid/valid";
    let svg = cache.join(hex::encode(Sha256::digest(good.as_bytes())));
    std::fs::write(&svg, br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>"#).expect("seed cached SVG");
    let loader = crate::media::WebLoader::new(Some(cache.clone()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while loader.load(url).is_ok() {
        assert!(
            Instant::now() < deadline,
            "invalid cached image never rejected"
        );
        std::thread::yield_now();
    }
    while loader.load(good).expect("valid cached image").is_none() {
        assert!(Instant::now() < deadline, "cached image never ready");
        std::thread::yield_now();
    }
    std::fs::remove_file(svg).expect("discard cached SVG");
    std::fs::remove_file(file).expect("discard invalid image");
    std::fs::remove_dir(cache).expect("remove cache");
    let mut pane = Pane::new(installed("apt"));
    pane.view
        .update(&mut pane.cx, |view, _| view.media = Some(loader));
    for shots in [vec![], vec![shot("", "Missing")], vec![shot(url, "Broken")]] {
        pane.change(|app| app.details.screenshots = Some(shots));
        assert!(pane.scroll().bounds_for_item(0).is_none());
        assert!(pane.nodes("Image").is_empty());
    }
    pane.change(|app| {
        app.details.screenshots = Some(vec![
            shot("/nonexistent/pkgdeck-preview.png", "Local"),
            shot(url, "Broken"),
            shot(good, "Cached"),
        ])
    });
    assert!(pane.has("Button", "Enlarge Local"));
    assert!(pane.has("Button", "Enlarge Cached"));
    assert!(!pane.has("Button", "Enlarge Broken"));
    assert_eq!(pane.nodes("Image").len(), 2);
}

#[test]
fn keyboard_scroll_uses_scaled_lines_and_viewport_pages_and_respects_modifiers() {
    let mut app = installed("apt");
    app.settings.text_size = crate::settings::TextSize::Larger;
    app.details.description = "line\n".repeat(120);
    app.details.dependencies = vec!["last".into()];
    let mut pane = Pane::at(app, 650., 520., true);
    pane.focus("Details");
    let scroll = pane.scroll();
    let page = scroll.bounds().size.height * 0.85;
    assert!(scroll.max_offset().y > page * 2.);
    for (key, distance) in [
        ("home", px(0.)),
        ("down", px(40.)),
        ("shift-down", px(40.)),
        ("left", px(40.)),
        ("up", px(0.)),
        ("pagedown", page),
        ("pagedown", page * 2.),
        ("pageup", page),
        ("end", scroll.max_offset().y),
        ("home", px(0.)),
    ] {
        pane.key(key);
        assert!(
            (scroll.offset().y + distance).abs() < px(1.),
            "{key}: {:?}, expected -{distance:?}",
            scroll.offset()
        );
    }
    pane.focus("Dependencies (1)");
    assert!(scroll.offset().y < -page);
    pane.key("home");
    assert_eq!(scroll.offset().y, px(0.));
}

#[test]
fn headers_scroll_below_both_size_limits_and_stay_pinned_at_the_limits() {
    for (width, height, pinned) in [
        (337., 640., false),
        (338., 639., false),
        (338., 640., true),
        (339., 640., true),
        (340., 640., true),
        (353., 640., true),
        (354., 640., true),
        (480., 800., true),
    ] {
        let mut app = installed("apt");
        app.details.description = "Scrollable text".into();
        let mut pane = Pane::at(app, width, height, true);
        assert_eq!(
            pane.bounds("Back").top() < pane.scroll().bounds().top(),
            pinned,
            "{width} x {height}"
        );
        assert_eq!(pane.scroll().bounds_for_item(1).is_none(), pinned);
    }
}

#[test]
fn loading_bars_pulse_together_and_stay_solid_with_reduced_motion() {
    let mut app = installed("apt");
    app.details.more = true;
    app.settings.reduce_motion = false;
    app.platform.set_system_motion(false);
    let mut pane = Pane::new(app);
    let base = pane
        .view
        .read_with(&pane.cx, |view, _| view.skin.palette.hover.a);
    let check = |pane: &mut Pane, opacity: f32| {
        let bars = pane.fills(10.);
        assert_eq!(bars.len(), 4);
        for (_, alpha) in bars {
            assert!(
                (alpha / base - opacity).abs() < 0.001,
                "expected {opacity}, saw {}",
                alpha / base
            );
        }
    };
    check(&mut pane, 0.78);
    for opacity in [1., 0.78, 0.56, 0.78] {
        pane.cx.executor().advance_clock(Duration::from_millis(400));
        pane.draw();
        check(&mut pane, opacity);
    }
    pane.change(|app| app.platform.set_system_motion(true));
    check(&mut pane, 1.);
    pane.cx
        .executor()
        .advance_clock(Duration::from_millis(1200));
    pane.draw();
    check(&mut pane, 1.);
}

#[test]
fn loaded_screenshots_fade_in_unless_motion_is_reduced() {
    let mut app = installed("apt");
    app.details.screenshots = Some(vec![shot("https://example.invalid/demo", "Demo")]);
    app.platform.set_system_motion(false);
    app.details_loaded = Instant::now() + Duration::from_secs(60);
    let mut pane = Pane::new(app);
    let alpha = |pane: &mut Pane| {
        let fills = pane.fills(150.);
        assert_eq!(fills.len(), 1);
        fills[0].1
    };
    let full = alpha(&mut pane);
    assert!(full > 0.);
    pane.change(|app| app.settings.reduce_motion = false);
    assert!((alpha(&mut pane) / full - 0.75).abs() < 0.001);
    assert!(pane.run_frame_callbacks() > 0);
    // The page uses Instant. A late frame can already be fully visible.
    pane.change(|app| app.details_loaded = Instant::now() - Duration::from_millis(60));
    assert!((0.968..=1.).contains(&(alpha(&mut pane) / full)));
    pane.change(|app| app.details_loaded = Instant::now() - Duration::from_millis(120));
    assert_eq!(alpha(&mut pane), full);
    assert_eq!(pane.run_frame_callbacks(), 0);
}

#[test]
fn opened_animation_advances_from_the_right_and_stops_at_the_static_position() {
    let mut app = opened(Details {
        package: Some(package("flatpak")),
        description: "Opening a package".into(),
        ..Default::default()
    });
    app.settings.reduce_motion = false;
    app.platform.set_system_motion(false);
    app.details_loaded -= Duration::from_secs(1);
    let mut pane = Pane::new(app);
    // DetailHost gives the whole viewport to the card. Its background is
    // independent of the separate fade applied to newly loaded sections.
    let viewport = pane.cx.update(|window, _| window.viewport_size());
    let panel = |pane: &mut Pane| {
        pane.fills(viewport.height.into())
            .into_iter()
            .find(|(bounds, _)| bounds.size == viewport)
            .expect("painted details panel")
    };
    let clock = pane.cx.executor();
    let offset = gpui::point(px(12.), px(0.));
    let settled = Bounds::new(gpui::point(px(0.), px(0.)), viewport);
    assert_eq!(panel(&mut pane), (settled + offset, 0.75));
    let start = pane.scroll().bounds();
    assert_eq!(pane.fills(52.).len(), 1, "the icon starts visible");
    let icon = pane.square(52.);
    assert!(pane.run_frame_callbacks() > 0);

    // Halfway through the cubic fade, one eighth of the travel remains.
    clock.advance_clock(Duration::from_millis(60));
    pane.draw();
    let (moving, alpha) = panel(&mut pane);
    assert_eq!(alpha, 0.96875);
    assert!((px(1.)..=px(2.)).contains(&moving.left()));
    let end = start - offset;
    assert_eq!(pane.scroll().bounds().left(), end.left() + moving.left());
    assert!(pane.run_frame_callbacks() > 0);
    clock.advance_clock(Duration::from_millis(59));
    pane.draw();
    assert!(pane.run_frame_callbacks() > 0);
    clock.advance_clock(Duration::from_millis(1));
    pane.draw();
    assert_eq!(panel(&mut pane), (settled, 1.));
    assert_eq!(pane.scroll().bounds(), end);
    assert_eq!(pane.square(52.), icon - offset);
    assert_eq!(pane.run_frame_callbacks(), 0);

    // Replay the opening and turn motion off while the panel is moving.
    let entered = pane
        .host
        .read_with(&pane.cx, |host, _| host.entered.clone())
        .expect("pane")
        .expect("entry clock");
    entered.update(&mut pane.cx, |start, _| *start = clock.now());
    pane.draw();
    assert_eq!(panel(&mut pane), (settled + offset, 0.75));
    pane.change(|app| app.settings.reduce_motion = true);
    assert_eq!(panel(&mut pane), (settled, 1.));
    assert_eq!(pane.scroll().bounds(), end);
    assert_eq!(pane.square(52.), icon - offset);
    assert_eq!(pane.run_frame_callbacks(), 0);
}

#[test]
fn partial_text_and_empty_file_info_do_not_create_blank_sections() {
    let mut app = installed("apt");
    app.rows[0].installed = Some(String::new());
    app.rows[0].candidate = Some("1.5".into());
    app.rows[0].summary = "Only summary".into();
    let mut pane = Pane::new(app);
    assert!(pane.has("Label", "1.5"));
    assert!(pane.scroll().bounds_for_item(0).is_some());
    assert!(pane.scroll().bounds_for_item(1).is_none());
    pane.change(|app| {
        app.rows[0].candidate = Some(String::new());
        app.details.description = " Only summary ".into();
    });
    assert!(!pane.has("Label", "1.5"));
    // GPUI keeps the previous child bounds when the last child disappears.
    // Check the current accessible content, then measure a fresh empty pane.
    assert!(!pane.has("Label", "Only summary"));
    assert!(!pane.has("Label", " Only summary "));
    let mut empty = installed("apt");
    empty.rows[0].installed = Some(String::new());
    empty.rows[0].candidate = Some(String::new());
    empty.rows[0].summary = "Only summary".into();
    empty.details.description = " Only summary ".into();
    assert!(Pane::new(empty).scroll().bounds_for_item(0).is_none());
    pane.change(|app| {
        app.rows[0].summary.clear();
        app.details.description = "Description only".into();
    });
    assert!(pane.has("Label", "Description only"));
    assert!(pane.scroll().bounds_for_item(1).is_none());
}

#[test]
fn page_transitions_stop_requesting_frames_at_the_deadline() {
    let duration = Duration::from_millis(120);
    assert_eq!(enter_remaining(Duration::ZERO), Some(1.));
    assert_eq!(enter_remaining(duration / 2), Some(0.125));
    assert!(enter_remaining(duration - Duration::from_nanos(1)).is_some());
    assert_eq!(enter_remaining(duration), None);
    assert_eq!(enter_remaining(duration + Duration::from_nanos(1)), None);
}
