//! The window, drawn headless and used the way a person would: through
//! its accessibility tree, by name. The core behind it is a real
//! controller with no package managers; rows are set by hand.

#[path = "ui/harness.rs"]
mod driver;
use driver::{harness, harness_at, viewport, Harness};
use gpui::{px, Bounds, Role};
use pkgdeck::{
    app::{App, Launch, Toast, ToastAction},
    model::Page,
    platform::Platform,
    settings::{Accent, Appearance, DarkTheme, LightTheme, Store, TextSize},
    ui::SettingsTab,
};
use pkgdeck_app::controller::ffi::create_synthetic_controller;
use serde_json::json;
use std::collections::HashSet;

fn app() -> App {
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    platform.record_links();
    let mut app = App::with_controller(
        create_synthetic_controller(|_, _, _, _| Ok(pkgdeck_core::engine::Engine::default())),
        settings,
        store,
        platform,
        Launch::default(),
    );
    app.settings.reduce_motion = true;
    app.settings.appearance = Appearance::Dark;
    let row = |name: &str, display: &str, installed: Option<&str>, candidate: Option<&str>| {
        json!({
            "kind": "package", "name": name, "display_name": display, "source": "apt",
            "architecture": "x86_64", "scope": "system", "scope_label": "System",
            "installed": installed, "candidate": candidate,
            "update": if installed.is_some() && candidate.is_some() { "available" } else { "current" },
            "summary": format!("{display} summary"),
        })
    };
    let rows = json!([
        row("gimp", "GIMP", Some("2.10"), None),
        row("htop", "htop", Some("3.3"), Some("3.4")),
        row("krita", "Krita", None, Some("5.2")),
    ]);
    app.c().set_rows(rows.to_string().into());
    app.react();
    app
}

fn settings_tab(harness: &mut Harness, tab: SettingsTab) {
    let selector = match tab {
        SettingsTab::Appearance => "Settings-Appearance",
        SettingsTab::Updates => "Settings-Updates",
        SettingsTab::Sources => "Settings-Sources",
        SettingsTab::Clean => "Settings-Clean",
        SettingsTab::About => "Settings-About",
    };
    harness.click_control(Role::Tab, tab.name(), selector);
    assert_eq!(harness.read(|app| app.ui.settings_tab), tab);
    assert_eq!(harness.get(Role::Tab, tab.name()).selected, Some(true));
}

fn show(page: Page) -> Harness {
    let mut app = app();
    app.page = page;
    app.invalidate();
    harness(app)
}

#[test]
fn the_restart_toast_offers_restart_and_closes() {
    let mut harness = show(Page::Installed);
    harness.update(|app| {
        app.restart_toast = Some(Toast {
            text: "Restart PkgDeck to use the new version.".into(),
            tone: pkgdeck::model::Tone::Success,
            action: Some(ToastAction::Restart),
            shown: std::time::Instant::now(),
            lasts: std::time::Duration::from_secs(60),
            from_notice: false,
        });
    });

    assert!(harness.has("Restart"));
    harness.button("Close");
    harness.read(|app| assert!(app.restart_toast.is_none()));
}

#[test]
fn an_update_can_start_from_the_installed_page() {
    let mut harness = show(Page::Installed);
    harness.row("htop, APT, System");
    assert!(harness.has_role(Role::Button, "Remove"));
    harness.button("Update");
    let htop = harness.read(|app| {
        let htop = app.selected_row().expect("selected htop").identity();
        assert!(app.active_rows.contains(&htop));
        htop
    });

    // Only a running change hides it, not one waiting for review.
    assert!(harness.has_role(Role::Button, "Update"));
    // While it runs, the page offers Cancel, not a second Update.
    harness.update(|app| {
        app.writing = true;
        app.active_rows.insert(htop);
    });

    assert!(harness.has_role(Role::Button, "Cancel"));
    assert!(!harness.has_role(Role::Button, "Update"));

    // Without an update waiting, there is nothing to update.
    let mut harness = show(Page::Installed);
    harness.row("GIMP, APT, System");
    assert!(harness.has_role(Role::Button, "Remove"));
    assert!(!harness.has_role(Role::Button, "Update"));
}

#[test]
fn dragging_a_column_divider_resizes_and_double_click_resets() {
    let mut harness = show(Page::Installed);
    let divider = harness.bounds("Resize name").center();
    assert!(harness.has_role(Role::Splitter, "Resize version"));
    harness.drag(divider, divider.x - px(80.), 4);
    let narrower = harness.read(|app| app.settings.name_column);
    assert!(narrower > 0.0, "{narrower}");
    let moved = harness.bounds("Resize name").center();
    assert!(
        (moved.x - (divider.x - px(80.))).abs() < px(2.),
        "{moved:?} {divider:?}"
    );
    assert_eq!(harness.read(|app| app.settings.version_column), 0.);
    harness.double_click(moved);
    assert_eq!(harness.read(|app| app.settings.name_column), 0.);

    let version = harness.bounds("Resize version").center();
    harness.drag(version, version.x + px(40.), 4);
    assert!(harness.read(|app| app.settings.version_column) > 0.);
    assert_eq!(harness.read(|app| app.settings.name_column), 0.);
    let moved = harness.bounds("Resize version").center();
    assert!(
        (moved.x - (version.x + px(40.))).abs() < px(2.),
        "{moved:?} {version:?}"
    );
}

#[test]
fn dragging_the_sidebar_edge_resizes_it_and_thin_shows_icons_only() {
    let mut harness = harness(app());
    let entry = |h: &mut Harness| {
        assert!(h.has_role(Role::Button, "Settings"));
        f32::from(h.bounds("Settings").size.width)
    };
    let wide = entry(&mut harness);
    let drag_to = |h: &mut Harness, to| {
        let from = h.bounds("Resize sidebar").center();
        h.drag(from, px(to), 6);
    };
    drag_to(&mut harness, 300.0);
    let widened = harness.read(|app| app.settings.sidebar_width);
    assert!((widened - 300.0).abs() < 12.0, "{widened}");
    assert!(entry(&mut harness) > wide + 60.0);
    // Thin: icons only.
    drag_to(&mut harness, 40.0);
    harness.read(|app| assert!(app.settings.sidebar_width < 120.0));
    assert!(
        entry(&mut harness) < wide - 100.0,
        "{}",
        entry(&mut harness)
    );
    // Back out again.
    drag_to(&mut harness, 260.0);
    assert!(entry(&mut harness) > wide);
}

#[test]
fn the_sidebar_switches_pages() {
    let mut harness = show(Page::Installed);
    harness.button("Settings");
    harness.read(|app| assert_eq!(app.page, Page::Settings));
    harness.button("Updates");
    harness.read(|app| assert_eq!(app.page, Page::Updates));
}

#[test]
fn a_row_opens_its_page_and_escape_closes_it() {
    let mut harness = show(Page::Installed);
    harness.row("GIMP, APT, System");
    harness.read(|app| assert!(app.page_open));
    harness.read(|app| assert_eq!(app.selected_row().expect("selected row").name, "gimp"));
    harness.key("escape");
    harness.read(|app| assert!(!app.page_open));
    harness.key("escape");
    harness.read(|app| assert!(app.selected.is_none()));
}

#[test]
fn updates_rows_can_be_unchecked() {
    let mut harness = show(Page::Updates);
    assert!(harness.has("Update all"));
    assert!(!harness.has("Select all"));
    harness.button("Select none");
    harness.read(|app| assert!(!app.unchecked.is_empty()));
    assert!(!harness.has("Update all"));
    assert!(!harness.has("Select none"));
    harness.button("Select all");
    harness.read(|app| assert!(app.unchecked.is_empty()));
}

#[test]
fn what_is_still_waiting_gets_no_update_button() {
    let later = pkgdeck::model::now() + 86_400;
    let update = |name: &str, waiting_until: Option<i64>| {
        json!({
            "kind": "package", "name": name, "display_name": name, "source": "apt",
            "architecture": "x86_64", "scope": "system", "scope_label": "System",
            "installed": "1", "candidate": "2", "update": "available",
            "summary": "Summary", "waiting_until": waiting_until,
        })
    };
    let open = |rows: serde_json::Value| {
        let mut app = app();
        app.c().set_rows(rows.to_string().into());
        app.react();
        app.page = Page::Updates;
        app.invalidate();
        harness(app)
    };
    let no_button = |harness: &Harness| {
        assert!(!harness.has("Update all"));
        assert!(!harness.has("Update"));
        assert!(!harness.contains("Update selected"));
    };
    // Everything's waiting: there's nothing to start.
    let harness = open(json!([update("rack", Some(later))]));
    no_button(&harness);
    // With something ready, it's there until that's unchecked too.
    let mut harness = open(json!([
        update("rack", Some(later)),
        update("rainbow", None)
    ]));
    assert!(harness.has("Update all"));
    harness.button("Select none");
    no_button(&harness);
}

#[test]
fn apt_kept_back_rows_show_a_reason_without_an_update_control() {
    let mut app = app();
    app.c().set_rows(
        json!([{
            "kind": "package", "name": "powerdevil", "source": "apt",
            "architecture": "amd64", "scope": "system", "scope_label": "System",
            "installed": "4:6.6.6-0ubuntu0.1", "candidate": "4:6.6.7-0ubuntu0.1",
            "update": "kept_back",
        }])
        .to_string()
        .into(),
    );
    app.react();
    app.page = Page::Updates;
    app.invalidate();
    let harness = harness(app);

    assert!(harness.contains("Update kept back by APT"));
    assert!(!harness.contains("Update powerdevil"));
    assert!(!harness.has("Update all"));
    assert!(!harness.has("Select all"));
    harness.read(|app| assert_eq!(app.updates_to_run(), 0));
}

#[test]
fn kept_back_rows_stay_out_of_select_none_and_update_all() {
    let mut app = app();
    app.c().set_rows(json!([
        {"kind": "package", "name": "powerdevil", "source": "apt", "installed": "1", "candidate": "2", "update": "kept_back"},
        {"kind": "package", "name": "htop", "source": "apt", "installed": "1", "candidate": "2", "update": "available"}
    ]).to_string().into());
    app.react();
    app.page = Page::Updates;
    app.invalidate();
    let mut harness = harness(app);

    harness.button("Select none");
    harness.read(|app| assert_eq!(app.unchecked.len(), 1));
    harness.click(Role::CheckBox, "Select htop");
    harness.read(|app| assert!(app.unchecked.is_empty()));
    assert!(harness.has("Update all"));
    assert!(!harness.has("Select powerdevil"));
}

#[test]
fn updates_that_failed_or_need_the_password_are_marked() {
    let mut app = app();
    app.page = Page::Updates;
    app.c().set_held_updates(
        json!([
            {"reason": "failed", "source": "apt", "name": "htop",
                "identity": ["apt", "htop", "x86_64", null, "system", null]},
            {"reason": "password", "source": "homebrew-cask", "name": "htop"},
        ])
        .to_string()
        .into(),
    );
    app.react();
    app.invalidate();
    let mut harness = harness(app);

    assert!(harness.contains("Failed last time. Skipped until"));
    // The cask mark belongs to the cask of that name, not this APT row.
    assert!(!harness.contains("Needs your password"));
    // A row that isn't held says nothing extra.
    // Only the Updates page marks them.
    harness.update(|app| {
        app.page = Page::Installed;
        app.invalidate();
    });

    assert!(harness.contains("htop, APT"));
    assert!(!harness.contains("last time"));
    harness.update(|app| {
        app.page = Page::Updates;
        app.invalidate();
    });

    assert!(harness.contains("last time"));
    harness.update(|app| {
        app.c().set_held_updates("[]".into());
        app.react();
    });

    assert!(!harness.contains("last time"));
}

#[test]
fn the_installed_filter_narrows_the_list() {
    let mut harness = show(Page::Installed);
    harness.click(Role::TextInput, "Filter installed packages");
    assert_eq!(harness.focused_input(), "Filter installed packages");
    harness.type_text("gim");
    harness.read(|app| assert_eq!(app.filter, "gim"));
    assert!(harness.contains("GIMP, APT"));
    assert!(!harness.contains("htop, APT"));
}

#[test]
fn a_confirmation_row_shows_the_version_change_or_the_new_build() {
    let mut app = app();
    app.page = Page::Updates;
    app.invalidate();
    app.c().set_confirmation_data(
        json!({"action": "Update 2 packages", "summary": "Update 2 packages", "items": [
            {"group": "Flatpak", "icon_name": "flatpak", "title": "Pinball", "from": "2.1.0", "to": "2.1.0"},
            {"group": "APT", "icon_name": "apt", "title": "htop", "from": "3.3", "to": "3.4"}
        ]}).to_string().into(),
    );
    app.c().set_confirmation("Update 2 packages?".into());
    app.react();
    let harness = harness(app);

    // The rebuild shows its version once, with "new build" beside it.
    assert!(harness.has("new build"));
    assert_eq!(harness.count("2.1.0"), 1);
    // A real update shows both versions with an arrow.
    for label in ["3.4", "→", "3.3"] {
        assert!(harness.has(label), "{label}");
    }
}

#[test]
fn a_confirmation_asks_and_cancel_turns_it_down() {
    let mut app = app();
    app.page = Page::Installed;
    app.invalidate();
    app.c().set_confirmation_data(json!({"action": "Remove GIMP", "summary": "Remove GIMP\nFrom APT", "details": "gimp gimp-data"}).to_string().into());
    app.c().set_confirmation("Remove GIMP?".into());
    app.react();
    assert!(app.confirm_open);
    let mut harness = harness(app);

    // Short details start open.
    assert!(harness.has("Hide details"));
    harness.button("Hide details");
    assert!(harness.has("Show details"));
    harness.button("Show details");
    assert!(harness.has("Hide details"));
    harness.button("Cancel");
    harness.read(|app| assert!(!app.confirm_open));
    harness.read(|app| assert!(app.confirmation.is_none()));
}

#[test]
fn settings_switches_change_settings() {
    let mut harness = show(Page::Settings);
    settings_tab(&mut harness, SettingsTab::Updates);
    harness.read(|app| assert!(!app.settings.auto_update));
    harness.click_control(
        Role::RadioButton,
        "Install them",
        "When updates are found-Install them",
    );
    harness.read(|app| assert!(app.settings.auto_update));
    harness.read(|app| assert!(app.ctl.auto_update()));
    settings_tab(&mut harness, SettingsTab::Appearance);
    harness.click_control(Role::RadioButton, "Light", "Theme-Light");
    harness.read(|app| assert_eq!(app.settings.appearance, Appearance::Light));
    // Only the colours of the mode on screen are offered.
    assert!(!harness.has("Black"));
    for (choice, selector) in [
        ("Paper", "Colours-Paper"),
        ("Dark", "Theme-Dark"),
        ("Black", "Colours-Black"),
        ("Teal", "Teal"),
        ("Large", "Text size-Large"),
    ] {
        harness.click_control(Role::RadioButton, choice, selector);
    }
    let settings = harness.read(|app| app.settings.clone());
    assert_eq!(settings.dark_theme, DarkTheme::Black);
    assert_eq!(settings.light_theme, LightTheme::Paper);
    assert_eq!(settings.accent, Accent::Teal);
    assert_eq!(settings.text_size, TextSize::Large);
    harness.click(Role::CheckBox, "Animations");
    harness.read(|app| assert!(!app.settings.reduce_motion));
}

#[test]
fn clicking_roundness_allows_arrow_keys_to_change_the_setting() {
    let mut app = app();
    app.page = Page::Settings;
    app.settings.style = pkgdeck::settings::Style::Modern;
    app.settings.roundness = 1.0;
    app.invalidate();
    let mut harness = harness(app);

    harness.click_control(Role::Slider, "Roundness, slider", "Roundness-slider");
    harness.read(|app| assert_eq!(app.settings.roundness, 1.0));
    for (key, roundness) in [("left", 0.75), ("up", 1.0)] {
        harness.key(key);
        harness.read(|app| assert_eq!(app.settings.roundness, roundness));
    }
}

#[test]
fn tint_backgrounds_switch_turns_the_accent_off_the_greys() {
    let mut harness = show(Page::Settings);
    harness.read(|app| assert!(!app.settings.tint_backgrounds));
    harness.click(Role::CheckBox, "Tint backgrounds");
    harness.read(|app| assert!(app.settings.tint_backgrounds));
    harness.click(Role::CheckBox, "Tint backgrounds");
    harness.read(|app| assert!(!app.settings.tint_backgrounds));
}

#[test]
fn tint_window_bar_switch_turns_the_accent_off_the_title_bar() {
    use pkgdeck::settings::Style;
    let mut harness = show(Page::Settings);
    // Modern has no accent title bar, so it offers no switch.
    assert!(!harness.has("Tint window bar"));
    harness.click_control(Role::RadioButton, "Windows 98", "style-Windows 98");
    assert!(harness.has_role(Role::CheckBox, "Tint window bar"));
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Retro)));
    harness.click(Role::CheckBox, "Tint window bar");
    harness.read(|app| assert!(!app.settings.window_bar_tint(Style::Retro)));
    // XP keeps its own choice, so it starts on even though 98 is off.

    harness.click_control(Role::RadioButton, "Windows XP", "style-Windows XP");
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Luna)));
    harness.click(Role::CheckBox, "Tint window bar");
    harness.read(|app| assert!(!app.settings.window_bar_tint(Style::Luna)));
    // Each style remembers its choice when you come back to it.

    harness.click_control(Role::RadioButton, "Windows 98", "style-Windows 98");
    harness.read(|app| assert!(!app.settings.window_bar_tint(Style::Retro)));
    harness.click(Role::CheckBox, "Tint window bar");
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Retro)));

    harness.click_control(Role::RadioButton, "Windows XP", "style-Windows XP");
    harness.read(|app| assert!(!app.settings.window_bar_tint(Style::Luna)));
}

#[test]
fn automatic_style_follows_the_desktop_until_a_style_is_picked() {
    use pkgdeck::settings::Style;
    let mut harness = show(Page::Settings);
    let selected = |harness: &Harness, label: &str| {
        harness.get(Role::RadioButton, label).toggled.as_deref() == Some("True")
    };
    // New settings start on Automatic, which picks Modern on a desktop
    // with no style of its own. Only Automatic shows as chosen.
    harness.read(|app| assert!(app.settings.automatic_style));
    assert!(selected(&harness, "Automatic"));
    assert!(!selected(&harness, "Modern"));
    // Picking a style, even the one Automatic chose, stops following.
    harness.click_control(Role::RadioButton, "Modern", "style-Modern");
    harness.read(|app| assert!(!app.settings.automatic_style));
    harness.read(|app| assert_eq!(app.settings.style, Style::Modern));
    assert!(selected(&harness, "Modern"));
    assert!(!selected(&harness, "Automatic"));
    harness.click_control(Role::RadioButton, "Windows 98", "style-Windows 98");
    harness.read(|app| assert_eq!(app.settings.style, Style::Retro));
    // Back on Automatic, the desktop's style returns.
    harness.click_control(Role::RadioButton, "Automatic", "style-Automatic");
    let settings = harness.read(|app| app.settings.clone());
    assert!(settings.automatic_style);
    assert_eq!(settings.style, pkgdeck::ui::desktop().style());
}

#[test]
fn picking_another_style_keeps_the_background_tint_you_set() {
    use pkgdeck::settings::Style;
    let mut harness = show(Page::Settings);
    harness.click(Role::CheckBox, "Tint backgrounds");
    harness.click_control(Role::RadioButton, "Windows XP", "style-Windows XP");
    harness.read(|app| assert!(app.settings.tint_backgrounds));
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Luna)));
}

#[test]
fn windows_7_turns_the_window_bar_off_and_keeps_the_background_tint() {
    use pkgdeck::settings::Style;
    let mut harness = show(Page::Settings);
    harness.click(Role::CheckBox, "Tint backgrounds");
    harness.read(|app| assert!(app.settings.tint_backgrounds));
    // The card sits past the visible part of the picker, so bring it in first.

    harness.click_control(Role::RadioButton, "Windows 7", "style-Windows 7");
    let settings = harness.read(|app| app.settings.clone());
    assert_eq!(settings.style, Style::Glass);
    assert!(settings.tint_backgrounds);
    assert!(!settings.window_bar_tint(Style::Glass));
    harness.click(Role::CheckBox, "Tint window bar");
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Glass)));
    // Leaving and coming back keeps the choice Windows 7 was given.

    harness.click_control(Role::RadioButton, "Windows 98", "style-Windows 98");
    harness.click_control(Role::RadioButton, "Windows 7", "style-Windows 7");
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Glass)));
    harness.read(|app| assert!(app.settings.tint_backgrounds));
    // Re-picking the style already in use changes nothing.
    harness.click_control(Role::RadioButton, "Windows 7", "style-Windows 7");
    harness.read(|app| assert!(app.settings.window_bar_tint(Style::Glass)));
}

#[test]
fn styles_and_their_choices_change_the_look() {
    use pkgdeck::settings::{Density, Style, Typeface};
    let mut harness = show(Page::Settings);
    // Every style is offered, Modern first and chosen.
    for style in Style::ALL {
        assert!(harness.has(style.name()), "{style:?}");
    }
    assert!(harness.has("Charcoal"));
    harness.click_control(Role::RadioButton, "Windows 98", "style-Windows 98");
    let settings = harness.read(|app| app.settings.clone());
    assert_eq!(settings.style, Style::Retro);
    assert_eq!(settings.accent, Accent::Blue);
    // Windows 98 has its own colours and is always square.
    assert!(!harness.has("Charcoal"));
    assert!(!harness.has("Roundness"));
    harness.click_control(Role::RadioButton, "Windows XP", "style-Windows XP");
    assert!(harness.has("Roundness"));
    for (choice, selector) in [
        ("Roomy", "Density-Roomy"),
        ("Inter", "Font-Inter"),
        ("Teal", "Teal"),
    ] {
        harness.click_control(Role::RadioButton, choice, selector);
    }
    let settings = harness.read(|app| app.settings.clone());
    assert_eq!(settings.style, Style::Luna);
    assert_eq!(settings.density, Density::Roomy);
    assert_eq!(settings.typeface, Typeface::Inter);
    assert_eq!(settings.accent, Accent::Teal);
    // Choosing the style on screen again keeps the accent picked since.
    harness.click_control(Role::RadioButton, "Windows XP", "style-Windows XP");
    harness.read(|app| assert_eq!(app.settings.accent, Accent::Teal));
    assert!(harness.has("Custom accent"));
    // Looks aren't saved to or loaded from files.
    assert!(!harness.has("Export"));
    assert!(!harness.has("Import"));
    harness.click_control(Role::RadioButton, "Modern", "style-Modern");
    harness.read(|app| assert_eq!(app.settings.accent, Accent::Teal));
    assert!(harness.has("Charcoal"));
}

#[test]
fn every_style_mixes_with_every_other_look_option() {
    use pkgdeck::settings::{Density, Family, Style, Typeface};
    let mut harness = show(Page::Installed);
    let colours = ["", "#ffe14d", "#202020", "#f4f4f4"];
    let sizes = [
        TextSize::Small,
        TextSize::Normal,
        TextSize::Large,
        TextSize::Larger,
    ];
    let densities = [Density::Compact, Density::Normal, Density::Roomy];
    let faces = [Typeface::Style, Typeface::Inter, Typeface::System];
    let mut turn = 0;
    for style in Style::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for roundness in [0.0, 1.0, 2.0] {
                turn += 1;
                let colour = colours[turn % colours.len()];
                harness.update(|app| {
                    let settings = &mut app.settings;
                    settings.style = style;
                    settings.appearance = appearance;
                    settings.roundness = roundness;
                    settings.custom_accent = colour.to_owned();
                    settings.accent = if colour.is_empty() {
                        Accent::Blue
                    } else {
                        Accent::Custom
                    };
                    settings.text_size = sizes[turn % sizes.len()];
                    settings.density = densities[turn % densities.len()];
                    settings.typeface = faces[turn % faces.len()];
                });
                let at = format!("{style:?} {appearance:?} round={roundness} {colour}");
                for page in [Page::Installed, Page::Settings] {
                    harness.update(|app| {
                        app.page = page;
                        app.invalidate();
                    });
                }
                // Switches stay switches to a screen reader, drawn as a
                // check box or not.
                assert!(harness.has_role(Role::CheckBox, "Animations"), "{at}");
                // Only styles with corners offer to change them.
                assert_eq!(
                    harness.has("Roundness"),
                    style.family() != Family::Retro,
                    "{at}"
                );
                // The older styles bring their own title bar and buttons;
                // GNOME offers close alone.
                for caption in ["Minimize window", "Maximize window", "Close window"] {
                    let shown = style != Style::Modern
                        && (style.family() != Family::Adwaita || caption == "Close window");
                    assert_eq!(
                        harness.has_role(Role::Button, caption),
                        shown,
                        "{at} {caption}"
                    );
                }
            }
        }
    }
}

#[test]
fn the_older_styles_title_bar_buttons_answer_clicks() {
    use pkgdeck::{
        app::WindowRequest,
        settings::Style,
        ui::{MaximizeWindow, MinimizeWindow},
    };
    use std::{cell::Cell, rc::Rc};

    for style in Style::ALL.into_iter().filter(|s| *s != Style::Modern) {
        let mut h = show(Page::Installed);
        h.update(|app| {
            app.settings.style = style;
            app.invalidate();
        });
        if style == Style::Adwaita {
            assert!(!h.has_role(Role::Button, "Minimize window"));
            assert!(!h.has_role(Role::Button, "Maximize window"));
        } else {
            // The headless platform has no window manager. Observe the
            // actions which a native window forwards to its manager.
            let command = Rc::new(Cell::new(None));
            let minimize = command.clone();
            let maximize = command.clone();
            h.cx.update(|_, cx| {
                cx.on_action(move |_: &MinimizeWindow, _| minimize.set(Some("minimize")));
                cx.on_action(move |_: &MaximizeWindow, _| maximize.set(Some("maximize")));
            });
            h.button("Minimize window");
            assert_eq!(command.take(), Some("minimize"), "{style:?}");
            h.button("Maximize window");
            assert_eq!(command.take(), Some("maximize"), "{style:?}");
            // The GPUI test platform supports fullscreen and restore.
            h.cx.update(|window, _| {
                window.toggle_fullscreen();
                window.refresh();
            });
            h.refresh();
            h.button("Restore window");
            assert!(
                !h.cx.update(|window, _| window.is_fullscreen()),
                "{style:?}"
            );
            assert!(h.has_role(Role::Button, "Maximize window"));
        }
        assert_eq!(h.read(|app| app.window_request), WindowRequest::None);
        h.button("Close window");
        assert!(
            h.read(|app| matches!(
                app.window_request,
                WindowRequest::Hide | WindowRequest::Quit
            )),
            "{style:?}"
        );
    }
    let mut h = show(Page::Installed);
    assert!(!h.has("Close window"));
    for style in [Style::Retro, Style::Luna, Style::Modern] {
        h.update(|app| {
            app.settings.style = style;
            app.invalidate();
        });
        assert_eq!(
            h.has_role(Role::Button, "Close window"),
            style != Style::Modern
        );
    }
}

/// A catalog with two package managers, one whose check failed and one
/// that isn't on this computer.
fn with_sources(mut app: App) -> App {
    app.c().set_source_catalog(
        json!([
            {"source": "apt", "name": "APT", "summary": "Available", "available": true,
             "availability_kind": "available", "capabilities": ["installed", "upgrade", "refresh"]},
            {"source": "flatpak", "name": "Flatpak", "summary": "Available", "available": true,
             "availability_kind": "available", "capabilities": ["installed", "upgrade"]},
            {"source": "homebrew", "name": "Homebrew", "summary": "Homebrew didn't answer.",
             "available": false, "availability_kind": "failed", "check_failed": true,
             "capabilities": ["installed", "refresh"]},
            {"source": "snap", "name": "Snap", "summary": "Unavailable: not installed",
             "available": false, "availability_kind": "unavailable", "capabilities": ["installed"]},
        ])
        .to_string()
        .into(),
    );
    app.react();
    app
}

fn switch_enabled(harness: &Harness, label: &str) -> bool {
    harness.get(Role::CheckBox, label).enabled()
}

#[test]
fn settings_turn_package_managers_on_and_off() {
    let mut harness = show(Page::Settings);
    settings_tab(&mut harness, SettingsTab::Sources);
    assert!(harness.has("Looking for package managers…"));
    let mut app = with_sources(app());
    app.page = Page::Settings;
    app.ui.settings_tab = SettingsTab::Sources;
    app.invalidate();
    let mut harness = harness_at(app, viewport(1200.0, 2400.0));

    assert!(!harness.has("Looking for package managers…"));
    for name in ["APT", "Flatpak", "Homebrew"] {
        assert!(switch_enabled(&harness, name), "{name}");
    }
    // Only what is on this computer, and why a check failed.
    assert!(!harness.has("Snap"));
    assert!(harness.has("Homebrew didn't answer."));
    for (name, selector) in [
        ("Flatpak", "source-flatpak"),
        ("Homebrew", "source-homebrew"),
    ] {
        harness.click_control(Role::CheckBox, name, selector);
        harness.read(|app| assert!(!app.enabled_sources().contains(&name.to_lowercase())));
    }
    // The last one here stays on, whatever else is on.
    assert!(!switch_enabled(&harness, "APT"));
    harness.click_control(Role::CheckBox, "Flatpak", "source-flatpak");
    assert!(switch_enabled(&harness, "APT"));
    harness.read(|app| assert!(app.enabled_sources().contains("flatpak")));
    // Nothing can change while a change runs.
    harness.update(|app| {
        app.writing = true;
    });

    assert!(!switch_enabled(&harness, "Flatpak"));
    harness.update(|app| {
        app.writing = false;
    });
    harness.button("Repositories");
    harness.read(|app| assert!(app.ui.repos_open));
}

#[test]
fn refresh_one_header_refresh_stays_visible_and_uses_the_same_shortcut() {
    for page in [Page::Updates, Page::Installed, Page::Clean, Page::Search] {
        for empty in [false, true] {
            for size in [viewport(1200.0, 800.0), viewport(400.0, 600.0)] {
                let mut app = with_sources(app());
                app.page = page;
                if page == Page::Search {
                    app.query = "fixture".into();
                }
                if empty {
                    app.c().set_rows("[]".into());
                    app.react();
                }
                app.invalidate();
                let mut h = harness_at(app, size);

                assert_eq!(
                    h.count_role(Role::Button, "Refresh"),
                    1,
                    "{page:?} {empty} {size:?}"
                );
                for obsolete in ["Check again", "Reload (Ctrl+R)", "Check for updates"] {
                    assert!(!h.has(obsolete), "{obsolete}");
                }
                h.button("Refresh");
                h.read(|app| assert!(app.busy));
                h.read(|app| assert_eq!(app.checking_updates, page == Page::Updates));
                h.read(|app| assert!(app.confirmation.is_none()));
                if page == Page::Updates {
                    h.read(|app| {
                        assert!(!app.retained.as_ref().is_some_and(|rows| rows.is_empty()))
                    });
                }
                // The spinner and Cancel are one control: no separate busy label.
                let busy_label = if page == Page::Updates {
                    "Checking…"
                } else {
                    "Refreshing…"
                };
                assert!(!h.has_role(Role::Button, busy_label));
                assert_eq!(
                    h.count_role(Role::Button, "Cancel"),
                    1,
                    "{page:?} {empty} {size:?}"
                );
                h.button("Cancel");
            }
        }
    }
    let mut h = harness(with_sources(app()));
    h.update(|app| {
        app.page = Page::Updates;
    });

    h.shortcut("r");
    h.read(|app| assert!(app.checking_updates));
    h.read(|app| assert!(app.confirmation.is_none()));
    // Repeated shortcuts don't replace or queue the running check.
    h.shortcut("r");
    h.read(|app| assert!(app.checking_updates));
}

#[test]
fn ctrl_f_opens_the_source_picker_as_its_button_does() {
    let mut h = harness(with_sources(app()));
    h.update(|app| {
        app.page = Page::Updates;
    });

    // What Installed's picker left behind.
    h.update(|app| {
        app.ui.picker_draft = HashSet::from(["flatpak".to_owned()]);
        app.ui.picker_search = "flat".into();
    });
    h.shortcut("f");
    h.read(|app| {
        assert!(app.ui.picker_open);
        assert_eq!(app.ui.picker_search, "");
        assert_eq!(
            app.ui.picker_draft,
            HashSet::from(["apt".to_owned(), "flatpak".to_owned()])
        );
    });
    let input = h.focused_input().to_owned();
    h.type_text("apt");
    h.shortcut("f");
    h.read(|app| assert!(app.ui.picker_open));
    assert_eq!(h.focused_input(), input);
    assert_eq!(h.read(|app| app.ui.picker_search.clone()), "apt");
}

#[test]
fn one_button_refreshes_the_sources_and_checks_for_updates() {
    let mut h = harness(with_sources(app()));
    h.update(|app| {
        app.page = Page::Updates;
    });

    assert!(!h.has_role(Role::Button, "Refresh sources"));
    // The old shortcut for a separate refresh does nothing now.
    h.shortcut("m");
    h.read(|app| assert!(!app.checking_updates));
    h.read(|app| assert!(app.confirmation.is_none()));
    // One click refreshes and checks, with no review first.
    h.button("Refresh");
    h.read(|app| assert!(app.checking_updates));
    h.read(|app| assert!(app.confirmation.is_none()));
}

#[test]
fn settings_say_what_automatic_updates_wait_for() {
    for (waiting, waiting_for, text) in [
        ("battery", json!([]), "Updates wait for the charger"),
        (
            "metered",
            json!([]),
            "Updates wait for an unmetered connection",
        ),
        ("build", json!([]), "Updates wait for builds to finish"),
        (
            "build",
            json!(["APT", "Cargo", "npm"]),
            "APT, Cargo and npm updates wait for builds to finish",
        ),
    ] {
        let mut app = app();
        app.settings.background_mode = true;
        app.settings.auto_update = true;
        app.c().set_background_state(
            json!({"last_check": 100, "available": 1, "notify": false, "waiting": waiting, "waiting_for": waiting_for}).to_string().into(),
        );
        app.react();
        app.page = Page::Settings;
        app.ui.settings_tab = SettingsTab::Updates;
        app.invalidate();
        let mut harness = harness(app);

        assert!(harness.has(text), "{text}");
        // With automatic updates off, nothing waits.
        harness.click_control(
            Role::RadioButton,
            "Notify me",
            "When updates are found-Notify me",
        );
        assert!(!harness.has(text), "{text}");
    }
    // A reason this version doesn't know shows nothing.
    let state: pkgdeck::model::BackgroundState =
        serde_json::from_value(json!({"waiting": "lunch"})).expect("valid fixture");
    assert_eq!(state.waiting_text(), None);
}

#[test]
fn the_activity_drawer_opens_and_closes() {
    let mut harness = show(Page::Installed);
    harness.button("Activity");
    harness.read(|app| assert!(app.drawer_open));
    assert!(harness.has("Nothing has run yet"));
    assert!(harness.read(|app| app.activity.is_empty()));
    harness.key("escape");
    harness.read(|app| assert!(!app.drawer_open));
}

#[test]
fn a_new_page_opens_no_row() {
    let mut app = app();
    let task = json!({"kind": "cleanup", "name": "cache", "display_name": "APT download cache",
                      "source": "apt", "cleanup_kind": "package_cache", "summary": "12 cached downloads"});
    app.c().set_rows(json!([task]).to_string().into());
    app.react();
    app.page = Page::Clean;
    app.invalidate();
    let mut harness = harness(app);

    // Opening a page focuses its list, as the sidebar does.
    harness.shortcut("l");
    harness.read(|app| assert!(!app.items.is_empty()));
    harness.read(|app| assert!(app.selected.is_none()));
    assert!(!harness.has("Close details"));
}

#[test]
fn mid_width_windows_keep_the_list_beside_the_page() {
    let mut app = app();
    app.page = Page::Installed;
    app.invalidate();
    let mut harness = harness_at(app, viewport(760., 760.));
    harness.row("GIMP, APT, System");
    harness.read(|app| assert!(app.page_open));
    assert!(harness.contains("Krita, APT"));
    assert!(!harness.has("Back"));
}

fn list_and_page_cards(harness: &mut Harness) -> Vec<Bounds<f32>> {
    harness.cx.update(|window, _| {
        let scale = window.scale_factor();
        let mut panels: Vec<_> = window
            .painted_quads()
            .into_iter()
            .filter(|quad| {
                quad.border_widths.left.as_f32() == scale
                    && quad.corner_radii.top_left.as_f32() == 12. * scale
            })
            .map(|quad| quad.bounds.map(|edge| edge.as_f32() / scale))
            .filter(|bounds| bounds.size.height > 350. && bounds.size.width > 250.)
            .collect();
        panels.sort_by(|a, b| a.left().total_cmp(&b.left()));
        // GPUI emits one clipped border quad per side of the same panel.
        panels.dedup();
        panels
    })
}

#[test]
fn both_columns_keep_room_when_the_details_width_is_changed() {
    for width in [760.0, 1200.0, 1800.0] {
        for share in [0.3, 0.5, 0.65] {
            let mut app = app();
            app.page = Page::Installed;
            app.settings.details_width = share;
            app.invalidate();
            let mut harness = harness_at(app, viewport(width, 800.0));

            harness.row("GIMP, APT, System");
            let cards = list_and_page_cards(&mut harness);
            assert_eq!(cards.len(), 2, "{width}, {share}: {cards:?}");
            let (list, page) = (cards[0], cards[1]);
            assert!(
                list.size.width >= 265.9 && page.size.width >= 279.9,
                "{width}, {share}: {cards:?}"
            );
            assert!((page.left() - list.right() - 14.0).abs() < 0.1);
            assert_eq!(page.top(), list.top());
            assert_eq!(page.bottom(), list.bottom());
            assert!(page.right() <= width);
            if width == 760.0 && share == 0.3 {
                assert!((page.size.width - 280.0).abs() < 0.1);
            }
            if width == 760.0 && share == 0.65 {
                assert!((list.size.width - 266.0).abs() < 0.1);
            }
            if share == 0.5 {
                assert!((page.size.width - list.size.width - 14.0).abs() < 0.1);
            }
        }
    }
}

#[test]
fn the_columns_stay_inside_the_window_as_the_page_opens_and_closes() {
    let mut app = app();
    app.page = Page::Installed;
    app.settings.reduce_motion = false;
    app.invalidate();
    let mut harness = harness_at(app, viewport(1200.0, 800.0));

    let list = list_and_page_cards(&mut harness)[0];
    for open in [true, false] {
        if open {
            harness.row("GIMP, APT, System");
        } else {
            harness.button("Close");
        }
        for step in 0..30 {
            harness.frame();
            let cards = list_and_page_cards(&mut harness);
            assert_eq!(cards.len(), if open { 2 } else { 1 });
            for card in cards {
                assert!(
                    [card.left(), card.right(), card.top(), card.bottom()]
                        .iter()
                        .all(|v| v.is_finite())
                        && card.size.width >= 0.,
                    "step {step}: {card:?}"
                );
                assert!(
                    card.left() >= list.left() && card.right() <= list.right() + 24.1,
                    "step {step}: {card:?}"
                );
            }
        }
    }
    let cards = list_and_page_cards(&mut harness);
    assert_eq!(cards.len(), 1);
    assert!((cards[0].left() - list.left()).abs() < 0.1);
    assert!((cards[0].right() - list.right()).abs() < 0.1);
}

#[test]
fn narrow_windows_still_show_rows_and_their_page() {
    let mut app = app();
    app.page = Page::Installed;
    app.invalidate();
    let mut harness = harness_at(app, viewport(480., 760.));
    harness.row("Krita, APT");
    harness.read(|app| assert!(app.page_open));
    harness.button("Back");
    harness.read(|app| assert!(!app.page_open));
}

#[test]
fn rows_replaced_mid_frame_do_not_crash_the_list() {
    let mut harness = show(Page::Installed);
    harness.read(|app| assert!(!app.items.is_empty()));
    // A key or callback can swap the rows after this frame built its items.
    harness.update(|app| {
        app.rows.clear();
    });

    harness.update(|app| {
        app.invalidate();
    });

    harness.read(|app| assert!(app.items.is_empty()));
}

#[test]
fn arrow_keys_on_an_empty_list_do_nothing() {
    let mut harness = show(Page::Installed);
    harness.shortcut("l");
    harness.update(|app| {
        app.filter = "nothing matches this".into();
        app.invalidate();
    });

    for key in ["down", "end", "pagedown"] {
        harness.key(key);
    }
    harness.read(|app| assert!(app.items.is_empty()));
}

fn installed_tools() -> App {
    let mut app = app();
    let rows: Vec<_> = (0..80)
        .map(|n| {
            json!({
                "kind": "package", "name": format!("tool{n:02}"),
                "display_name": format!("Tool {n:02}"), "source": "apt",
                "architecture": "x86_64", "scope": "system", "scope_label": "System",
                "installed": "1.0", "candidate": null, "update": "current",
                "summary": "Synthetic tool",
            })
        })
        .collect();
    app.c().set_rows(json!(rows).to_string().into());
    app.react();
    app.page = Page::Installed;
    app.invalidate();
    app
}

#[test]
fn the_classic_scroll_track_scrolls_without_targeting_the_neighbouring_remove_button() {
    let mut app = installed_tools();
    app.settings.automatic_style = false;
    app.settings.style = pkgdeck::settings::Style::Retro;
    app.settings.appearance = Appearance::Dark;
    app.settings.text_size = TextSize::Larger;
    let mut harness = harness_at(app, viewport(900., 570.));
    harness.shortcut("l");
    let first = harness.bounds("Tool 00");
    let package = harness.read(|app| app.rows[0].clone());
    let label = format!(
        "Remove Tool 00 from {}",
        pkgdeck::model::source_line(&package, false)
    );
    assert!(harness.has_role(Role::Button, &label));
    // The Windows 98 track is 20 px wide at this zoom, with a 7.5 px
    // margin between it and the row. Aim for the middle of the thumb.
    let track = gpui::point(first.right() + px(17.5), first.center().y);
    assert!(track.x < px(900.));
    harness.scroll(track, px(-800.));
    assert!(!harness.contains("Tool 00"));
    harness.read(|app| {
        assert!(app.selected_row().is_none());
        assert!(app.confirmation.is_none());
    });
    harness.key("end");
    assert!(harness.contains("Tool 79"));
    harness.key("home");
    assert!(harness.contains("Tool 00"));
    assert_eq!(harness.bounds("Tool 00"), first);
    assert!(harness.has_role(Role::Button, &label));
}

#[test]
fn keys_bring_the_chosen_row_back_into_view() {
    let mut harness = harness(installed_tools());
    harness.shortcut("l");
    let shown = |harness: &Harness, label: &str| harness.contains(label);
    // A real wheel gesture scrolls the virtualized list independently of selection.
    let center = harness.bounds("Tool 00").center();
    harness.scroll(center, px(-800.));
    assert!(!shown(&harness, "Tool 00"));
    harness.scroll(center, px(800.));
    assert!(shown(&harness, "Tool 00"));
    harness.key("end");
    harness.read(|app| assert_eq!(app.selected_row().expect("selected row").name, "tool79"));
    assert!(shown(&harness, "Tool 79"));
    assert!(!shown(&harness, "Tool 00"));
    // Back at the top, the first row shows again.
    harness.key("home");
    harness.read(|app| assert_eq!(app.selected_row().expect("selected row").name, "tool00"));
    assert!(shown(&harness, "Tool 00"));
}

#[test]
fn a_list_that_loads_late_does_not_steal_typing_from_search() {
    let mut harness = show(Page::Updates);
    let rows = harness.read(|app| app.rows.clone());
    // Updates is still loading, so its list isn't drawn to take focus yet.
    harness.update(|app| {
        app.rows.clear();
        app.invalidate();
    });

    harness.shortcut("3");
    harness.shortcut("1");
    harness.type_text("fi");
    // Search results arrive and the list draws.
    harness.update(|app| {
        app.rows = rows;
        app.invalidate();
    });

    harness.type_text("re");
    harness.read(|app| assert_eq!(app.query, "fire"));
    assert_eq!(harness.focused_input(), "Search apps and packages");
}

#[test]
fn rows_work_while_they_animate_in() {
    let mut app = app();
    app.settings.reduce_motion = false;
    app.page = Page::Installed;
    app.invalidate();
    let mut harness = harness(app);
    harness.update(|app| app.page_changed = std::time::Instant::now());
    harness.row("GIMP, APT");
    harness.read(|app| assert_eq!(app.selected_row().expect("selected row").name, "gimp"));
    harness.key("down");
    harness.read(|app| assert_eq!(app.selected_row().expect("selected row").name, "htop"));
}

#[test]
fn the_progress_card_reads_out_every_running_step() {
    let mut app = app();
    app.page = Page::Updates;
    app.busy = true;
    app.writing = true;
    app.progress = serde_json::from_value(json!({
        "activity_id": 7, "label": "Updating GNOME 46 and 1 more", "done": 0, "total": 3,
        "running": [{"source": "apt"}, {"source": "snap"}],
    }))
    .expect("valid fixture");
    app.invalidate();
    let harness = harness(app);

    assert!(harness.has("Updating GNOME 46 and 1 more"));
    assert!(harness.has("2 of 3"));
}

#[test]
fn activity_says_why_a_cleanup_waits_or_was_skipped() {
    let mut app = app();
    app.settings.reduce_motion = true;
    app.activity = serde_json::from_value(json!([{
        "id": 9, "frontend": "auto", "started_at": 1, "finished_at": 2, "state": "finished",
        "operations": [
            {"clean": {"backend": "dev-caches", "key": "cargo"}},
            {"clean": {"backend": "podman", "key": "dangling-images"}}
        ],
        "labels": ["Clean Cargo downloads", "Clean dangling Podman images"],
        "outcomes": ["waiting", "skipped"],
        "reasons": ["Waits for a build that uses it to finish, then cleans on its own.", "It changed."]
    }])).expect("valid fixture");
    app.drawer_open = true;
    app.expanded.insert(9);
    let harness = harness(app);

    assert!(harness.has("1 waiting, 1 skipped"));
    assert!(harness.contains("Automatic"));
    assert!(harness.has("Waits for a build that uses it to finish, then cleans on its own."));
    assert!(harness.has("Clean dangling Podman images: It changed."));
}

#[test]
fn a_running_change_shows_its_words_only_while_it_is_the_live_one() {
    let mut app = app();
    app.activity = serde_json::from_value(json!([{
        "id": 7, "operations": [{"upgrade_all": {"backend": "apt"}}],
        "labels": ["Update all (APT)"], "started_at": 1, "state": "running", "outcomes": []
    }]))
    .expect("valid fixture");
    app.drawer_open = true;
    app.busy = true;
    app.writing = true;
    app.progress.activity_id = Some(7);
    app.progress.label = "Unpacking htop".into();
    let mut harness = harness(app);

    // The drawer is on the right; the page may have its own Cancel.
    let cancel_in_drawer = |harness: &mut Harness| {
        harness.has_role(Role::Button, "Cancel") && harness.bounds("Cancel").left() > px(700.)
    };
    assert!(harness.has("Unpacking htop"));
    assert!(cancel_in_drawer(&mut harness));
    // Reading with a count: the count, but nothing to cancel.
    harness.update(|app| {
        // Not busy, so the page has no Cancel of its own for a load.
        app.busy = false;
        app.writing = false;
        app.reading = true;
        app.progress.label.clear();
        app.progress.done = 1;
        app.progress.total = 3;
    });

    assert!(harness.has("1 of 3"));
    assert!(!cancel_in_drawer(&mut harness));
    // Words without a count, still with nothing to cancel.
    harness.update(|app| {
        app.progress.total = 0;
        app.progress.label = "Reading package lists".into();
    });

    assert!(harness.has("Reading package lists"));
    assert!(!cancel_in_drawer(&mut harness));
    // Another change is the live one.
    harness.update(|app| {
        app.writing = true;
        app.progress.label = "Unpacking htop".into();
        app.progress.activity_id = Some(8);
    });

    assert!(!harness.has("Unpacking htop"));
    assert!(!harness.has("1 of 3"));
    assert!(!cancel_in_drawer(&mut harness));
}

#[test]
fn clean_all_works_while_lists_load_but_waits_for_a_change() {
    let mut app = app();
    let task = |name: &str| {
        json!({"kind": "cleanup", "name": name, "display_name": name, "source": "apt",
               "cleanup_kind": "package_cache", "summary": "12 cached downloads"})
    };
    app.c().set_rows(
        json!([task("APT download cache"), task("Unused dependencies")])
            .to_string()
            .into(),
    );
    app.react();
    app.page = Page::Clean;
    app.invalidate();
    app.busy = true;
    app.reading = true;
    let mut harness = harness(app);

    let enabled = |harness: &Harness| harness.get(Role::Button, "Clean all").enabled();
    assert!(enabled(&harness));
    harness.update(|app| {
        app.reading = false;
    });

    assert!(!enabled(&harness));
    harness.update(|app| {
        app.busy = false;
        // A change keeps its rows on screen while it runs.
        app.retained = Some(app.rows.clone());
    });

    assert!(!enabled(&harness));
}

#[test]
fn glides_settle_without_overshoot_whatever_the_frame_rate() {
    use gpui::{SpringConfig, SpringState};
    // The critically damped spring used by the Settings switches and sliders.
    let spring = SpringConfig::new(1600., 80., 1.);
    let initial = SpringState {
        position: 100.,
        velocity: 0.,
    };
    for hz in [30, 60, 120] {
        let mut state = initial;
        for _ in 0..hz {
            let previous = state.position;
            state = spring.step(state, 0., 1. / hz as f32);
            assert!(
                (0.0..=previous).contains(&state.position),
                "{hz} Hz overshot to {state:?}"
            );
        }
        assert!(state.position < 0.01, "still {state:?} after one second");
    }
    let moving = SpringState {
        position: 40.,
        velocity: -300.,
    };
    let whole = spring.step(moving, 0., 0.02);
    let half = spring.step(moving, 0., 0.01);
    let halves = spring.step(half, 0., 0.01);
    assert!((whole.position - halves.position).abs() < 1e-3);
    assert!((whole.velocity - halves.velocity).abs() < 1e-2);
    let mut state = initial;
    for _ in 0..10 {
        state = spring.step(state, 0., 0.017);
    }
    assert!(state.position < 5., "{state:?}");
}

#[test]
fn a_long_error_wraps_beside_its_buttons_not_under_them() {
    let mut app = app();
    app.page = Page::Updates;
    app.invalidate();
    let detail = "Refresh Firmware package lists: Firmware couldn't run: Error executing command as another user: Not authorized.";
    // Only an urgent failure is a banner.
    app.c().set_notice(json!({"kind": "error", "title": "2 of 6 changes failed", "detail": detail, "output": "x", "retry": true, "urgent": true}).to_string().into());
    app.react();
    let mut harness = harness_at(app, viewport(1000.0, 600.0));
    assert!(harness.contains("Refresh Firmware package lists"));
    let text = harness.bounds(detail);
    for button in ["Show details", "Retry", "Dismiss"] {
        let rect = harness.bounds(button);
        assert!(!rect.intersects(&text), "{button} sits on the message");
    }
}

#[test]
fn a_failed_clean_is_a_toast_a_marked_row_and_a_card_in_activity() {
    let mut app = app();
    app.page = Page::Clean;
    let rows = json!([
        {"kind":"cleanup", "name":"app worktrees", "display_name":"app worktrees", "source":"projects", "cleanup_key":"worktrees:/code/app", "cleanup_kind":"worktree", "summary":"2 finished worktrees", "bytes":1_000_000}
    ]);
    app.c().set_rows(rows.to_string().into());
    let failure = json!({"kind": "error", "title": "Clean app worktrees failed", "detail": "app worktrees: Couldn't remove ~/.trees/b: b is busy", "retry": true});
    app.c().set_failed_rows(
        json!([{"target": {"source": "projects", "cleanup_key": "worktrees:/code/app"}, "reason": "Couldn't remove ~/.trees/b: b is busy"}]).to_string().into(),
    );
    app.c().set_failure(failure.to_string().into());
    app.c().set_notice(failure.to_string().into());
    app.react();
    app.invalidate();
    let mut harness = harness_at(app, viewport(1200.0, 700.0));

    // No banner: a toast, and the row says why.
    assert!(!harness.has("Show details"));
    assert!(harness.contains("Failed: Couldn't remove ~/.trees/b"));
    harness.button("Details");
    harness.read(|app| assert!(app.drawer_open));
    harness.read(|app| assert!(!app.failure_unseen));
    assert!(harness.has("Clean app worktrees failed"));
    assert!(harness.has("Retry"));
    // Dismissed there, it's gone everywhere.
    harness.button("Dismiss");
    harness.read(|app| assert!(app.failure.is_empty()));
    assert!(!harness.has("Clean app worktrees failed"));
}

#[test]
fn a_failed_cleanup_keeps_its_retry_after_loading_another_source() {
    use pkgdeck_core::{
        engine::{Engine, EngineError},
        fake::Fake,
        package::{Capability, CleanupId, CleanupItem, CleanupKind},
    };
    fn tasks(source: &str) -> Vec<CleanupItem> {
        if source != "projects" {
            return vec![];
        }
        vec![CleanupItem {
            id: CleanupId {
                backend: source.into(),
                key: "worktrees:/code/fixture".into(),
            },
            kind: CleanupKind::Worktree,
            title: "Fixture worktrees".into(),
            summary: "Finished worktrees".into(),
            preview: "Remove the fixture worktree".into(),
            bytes: Some(1000),
            restorable: false,
        }]
    }
    fn settle(app: &mut App) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while *app.ctl.busy() && std::time::Instant::now() < deadline {
            app.c().poll();
            app.react();
            std::thread::yield_now();
        }
        app.react();
        assert!(!app.busy);
    }
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    platform.record_links();
    let controller = create_synthetic_controller(|sources, _, _, _| {
        let mut engine = Engine::default();
        for source in ["projects", "dev-caches"] {
            if sources.is_empty() || sources.iter().any(|id| id == source) {
                let busy = EngineError::InvalidResponse {
                    backend: source.into(),
                    reason: "Fixture is busy".into(),
                };
                let cleaner = Fake::new(source, &[Capability::Clean])
                    .cleaning(tasks(source))
                    .answering(Err(busy));
                engine.register(cleaner).expect("valid fixture");
            }
        }
        Ok(engine)
    });
    let mut app = App::with_controller(controller, settings, store, platform, Launch::default());
    app.settings.reduce_motion = true;
    app.page = Page::Clean;
    app.c()
        .load("Clean".into(), "".into(), "projects".into(), false, true);
    settle(&mut app);
    let mut h = harness(app);

    h.button("Run cleanup Fixture worktrees");
    h.update(settle);

    h.button("Clean");
    h.update(settle);

    h.read(|app| assert!(!app.failure.is_empty()));
    h.update(|app| {
        app.c()
            .load("Clean".into(), "".into(), "dev-caches".into(), false, true)
    });
    h.update(settle);

    h.read(|app| assert!(app.rows.is_empty()));
    h.read(|app| assert!(!app.failure.is_empty()));
    h.button("Activity");
    assert!(h.has("Clean Fixture worktrees failed"));
    assert!(h.has_role(Role::Button, "Retry"));
}

#[test]
fn clean_checkboxes_select_only_the_requested_tasks_and_sizes() {
    let mut app = app();
    app.page = Page::Clean;
    let rows = json!([
        {"kind":"cleanup", "name":"one", "display_name":"First cache", "source":"dev-caches", "cleanup_key":"one", "cleanup_kind":"package_cache", "bytes":1_000_000},
        {"kind":"cleanup", "name":"two", "display_name":"Second cache", "source":"dev-caches", "cleanup_key":"two", "cleanup_kind":"build_files", "bytes":2_000_000},
        {"kind":"cleanup", "name":"volume", "display_name":"Volume", "source":"docker", "cleanup_key":"vol", "cleanup_kind":"data", "cleanup_opt_in":true, "bytes":9_000_000}
    ]);
    app.c().set_rows(rows.to_string().into());
    app.react();
    let mut harness = harness(app);

    // The volume waits to be checked.
    assert!(harness.has("Clean selected (3.0 MB)"));
    harness.click(Role::CheckBox, "Select Volume");
    assert!(harness.has("Clean all (12 MB)"));
    harness.click(Role::CheckBox, "Select First cache");
    assert!(harness.has("Clean selected (11 MB)"));
    assert_eq!(
        harness
            .get(Role::CheckBox, "Select all tasks")
            .toggled
            .as_deref(),
        Some("Mixed")
    );
    // Some checked: one button, to check the rest.
    assert!(!harness.has("Select none"));
    harness.button("Select all");
    assert!(harness.has("Clean all (12 MB)"));
    assert!(!harness.has("Select all"));
    harness.button("Select none");
    assert!(!harness.contains("Clean selected"));
    // Select all leaves the volume out once it's unchecked again.
    harness.button("Select all");
    assert!(harness.has("Clean selected (3.0 MB)"));
    assert!(!harness.has("Select all"));
    harness.click(Role::CheckBox, "Select all tasks");
    assert!(!harness.contains("Clean selected"));
    harness.click(Role::CheckBox, "Select all tasks");
    assert!(harness.has("Clean selected (3.0 MB)"));
    assert!(!harness.has("Clean all (12 MB)"));
}

#[test]
fn automatic_worktree_cleanup_can_be_enabled_independently_of_caches() {
    let mut harness = show(Page::Settings);
    settings_tab(&mut harness, SettingsTab::Clean);
    harness.read(|app| assert!(!app.settings.auto_clean_worktrees));
    harness.click(Role::CheckBox, "Clean finished worktrees");
    harness.read(|app| assert!(app.settings.auto_clean_worktrees));
    assert!(harness.update(|app| app.c().auto_clean_worktrees()));
    harness.read(|app| assert!(!app.settings.auto_clean));
    harness.click(Role::CheckBox, "Clean finished worktrees");
    harness.read(|app| assert!(!app.settings.auto_clean_worktrees));
}

#[test]
fn settings_tabs_show_one_part_at_a_time() {
    let mut harness = show(Page::Settings);
    // Appearance first.
    assert!(harness.has("Accent"));
    assert!(!harness.has("Check every"));
    let only = [
        (SettingsTab::Updates, "Check every"),
        (SettingsTab::Sources, "Looking for package managers…"),
        (SettingsTab::Clean, "Old after"),
        (SettingsTab::About, "GitHub"),
        (SettingsTab::Appearance, "Accent"),
    ];
    for (tab, shown) in only {
        settings_tab(&mut harness, tab);
        for (_, other) in only.iter().filter(|(other, _)| *other != tab) {
            assert!(!harness.has(other), "{tab:?} {other}");
        }
        assert!(harness.has(shown), "{tab:?}");
    }
    // Shortcuts are listed without unfolding them.
    settings_tab(&mut harness, SettingsTab::About);
    assert!(harness.has("Update selected"));
}

#[test]
fn github_in_about_opens_the_project_page() {
    let mut harness = show(Page::Settings);
    settings_tab(&mut harness, SettingsTab::About);
    harness.click(Role::Button, "GitHub");
    assert_eq!(
        harness.read(|app| app.platform.opened()),
        ["https://github.com/astrovm/PkgDeck"]
    );
}

#[test]
fn clean_settings_use_the_clean_page_list_and_say_what_they_need() {
    let mut app = app();
    app.page = Page::Settings;
    app.ui.settings_tab = SettingsTab::Clean;
    // Re-enabling checks must not create a native tray icon on the test thread.
    app.settings.tray_icon = pkgdeck::settings::TrayIcon::Never;
    app.catalog = serde_json::from_value(json!([
        {"source":"apt", "available":true, "capabilities":["installed","upgrade","clean"]},
        {"source":"dev-caches", "available":true, "capabilities":["clean"]},
        {"source":"projects", "available":true, "capabilities":["clean"]}
    ]))
    .expect("valid fixture");
    let mut harness = harness(app);

    // No second list of what to clean: Clean's checkboxes are the one.
    assert!(!harness.contains("Clean APT"));
    assert!(!harness.contains("sccache"));
    assert!(harness.has("Once a day. Cleans what's checked on Clean"));
    // Waiting for the charger shows once something cleans on its own.
    assert!(!harness.has("Wait for the charger"));
    harness.click(Role::CheckBox, "Clean automatically");
    assert!(harness.has("Automatic updates wait too"));
    harness.click(Role::CheckBox, "Wait for the charger");
    harness.read(|app| assert!(!app.settings.wait_for_charger));
    harness.click(Role::CheckBox, "Clean automatically");
    // Without background checks, each switch says why it is off, and one
    // button turns them back on.
    harness.update(|app| {
        app.settings.background_mode = false;
    });

    assert!(switch_disabled(&harness, "Clean automatically"));
    assert!(switch_disabled(&harness, "Clean finished worktrees"));
    assert_eq!(harness.count("Needs Background checks"), 2);
    harness.button("Turn on Background checks");
    harness.read(|app| assert!(app.settings.background_mode));
    assert!(!switch_disabled(&harness, "Clean automatically"));
    assert!(!harness.has("Turn on Background checks"));
    harness.button("Choose what to clean");
    harness.read(|app| assert_eq!(app.page, Page::Clean));
}

fn switch_disabled(harness: &Harness, label: &str) -> bool {
    !switch_enabled(harness, label)
}

#[test]
fn a_source_that_failed_twice_shows_once_with_both_reasons() {
    let mut app = with_sources(app());
    app.page = Page::Updates;
    app.c().set_rows("[]".into());
    app.react();
    app.report.phase = "partial".into();
    app.report.failures = serde_json::from_value(json!([
        {"source": "apt", "kind": "failed", "detail": "First remote is off"},
        {"source": "apt", "kind": "failed", "detail": "Second remote is gone"}
    ]))
    .expect("valid fixture");
    app.invalidate();
    let mut harness = harness(app);

    // One source, named, not "2 sources": the title the list paints.
    let failures = harness.read(|app| app.read_failures());
    assert_eq!(
        pkgdeck::model::failure_title(&failures),
        "Couldn't check APT"
    );
    harness.button("Details");
    assert_eq!(harness.count("Retry"), 1);
    assert!(harness.has("First remote is off\nSecond remote is gone"));
    harness.button("Copy diagnostics");
    let copied = harness.clipboard();
    assert!(
        copied.contains("apt (failed): First remote is off\napt (failed): Second remote is gone\n"),
        "{}",
        copied
    );
}

#[test]
fn refresh_a_failed_list_uses_the_header_check_and_offers_details() {
    let mut app = with_sources(app());
    app.page = Page::Updates;
    app.c().set_rows("[]".into());
    app.react();
    app.report.phase = "finished".into();
    app.report.failures = serde_json::from_value(json!([
        {"source": "apt", "kind": "failed", "detail": "APT broke"}
    ]))
    .expect("valid fixture");
    app.invalidate();
    let mut harness = harness(app);

    for label in ["Refresh", "Details"] {
        assert!(harness.has_role(Role::Button, label), "{label}");
    }
    assert!(!harness.has("Check again"));
    harness.button("Details");
    harness.read(|app| assert!(app.ui.checks_open));
    // Copy diagnostics hands the failures to the clipboard.
    harness.button("Copy diagnostics");
    let copied = harness.clipboard();
    assert!(copied.contains("View: Updates"), "{}", copied);
    assert!(copied.contains("apt (failed): "), "{}", copied);
    harness.key("escape");
    assert!(!harness.read(|app| app.ui.checks_open));

    harness.button("Refresh");
    assert!(harness
        .update(|app| app.c().report_state().to_string())
        .contains(r#""phase":"loading""#));
}

#[test]
fn nothing_to_select_offers_no_select_button() {
    for page in [Page::Updates, Page::Clean] {
        let mut app = app();
        app.page = page;
        // Only a source that failed, or no updates at all.
        let rows = if page == Page::Clean {
            json!([{"kind":"failure", "name":"docker", "source":"docker", "summary":"Docker is not running", "available":false}])
        } else {
            json!([])
        };
        app.c().set_rows(rows.to_string().into());
        app.react();
        app.invalidate();
        let harness = harness(app);

        for label in ["Select all", "Select none"] {
            assert!(!harness.has(label), "{page:?} {label}");
        }
    }
}

#[test]
fn installed_list_widgets_sit_on_the_ui_grid() {
    // GPUI snaps layout edges to device pixels, including fractional scales.
    for scale in [1., 1.25, 1.5, 1.75, 2.] {
        let mut h = show(Page::Installed);
        h.cx.simulate_scale_factor_change(scale);
        for size in [viewport(1200., 800.), viewport(900., 600.)] {
            h.cx.simulate_resize(size);
            h.frame();
            assert_eq!(h.cx.update(|w, _| w.viewport_size()), size);
            for selector in [
                "Search",
                "Installed",
                "Updates",
                "Clean",
                "Settings",
                "Resize sidebar",
                "Filter installed packages",
                "Refresh",
                "Activity",
                "Resize version",
                "GIMP",
                "htop",
                "Krita",
            ]
            .into_iter()
            .chain((size.width == px(1200.)).then_some("Resize name"))
            {
                let b = h.bounds(selector);
                for edge in [b.left(), b.top(), b.right(), b.bottom()] {
                    let physical = f32::from(edge) * scale;
                    assert!(
                        (physical - physical.round()).abs() < 0.001,
                        "{selector} at {scale}x {size:?}: {b:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn refresh_header_reports_fresh_partial_and_running_checks_and_preserves_batch_progress() {
    let mut app = with_sources(app());
    app.page = Page::Updates;
    app.report.checked_at = Some(pkgdeck::model::now());
    app.invalidate();
    let mut h = harness(app);

    assert!(h.contains("Last checked"));
    let count = h.read(|app| app.items.len());
    let caption = format!(
        "{count} {} · Last checked",
        if count == 1 { "update" } else { "updates" }
    );
    assert!(h.contains(&caption));
    assert!(h.bounds("Update all").bottom() <= px(800.));
    assert!(h.get(Role::Button, "Update all").enabled());
    h.update(|app| {
        app.report.failures = serde_json::from_value(json!([{"source":"apt","kind":"failed"}]))
            .expect("valid fixture");
    });

    assert!(h.contains("Some sources couldn't be checked"));
    h.update(|app| {
        app.report.failures.clear();
        app.busy = true;
        app.writing = true;
        app.progress.label = "Updating…".into();
    });

    // While updates install, the count stays: nothing is being checked.
    assert!(!h.contains("Checking for updates"));
    assert!(h.contains(&format!(
        "{count} {}",
        if count == 1 { "update" } else { "updates" }
    )));
    // Ordinary writes retain their progress card and its Cancel control.
    assert_eq!(h.count_role(Role::Button, "Cancel"), 1);
    assert!(h.get(Role::Button, "Update all").enabled());
    // Completed work can leave its last progress text behind.
    h.update(|app| {
        app.writing = false;
        app.busy = false;
    });

    assert_eq!(h.count_role(Role::Button, "Cancel"), 0);
    h.update(|app| {
        app.writing = true;
        app.busy = true;
        app.checking_updates = true;
    });

    assert!(h.has("Checking for updates…"));
    // Loading the list is a check too, said the same way.
    h.update(|app| {
        app.writing = false;
        app.checking_updates = false;
    });

    assert!(h.has("Checking for updates…"));
    h.update(|app| {
        app.writing = true;
        app.checking_updates = true;
    });

    assert_eq!(h.count_role(Role::Button, "Cancel"), 1);
    assert!(!h.get(Role::Button, "Update all").enabled());
}

#[test]
fn refresh_checks_block_update_shortcuts_and_normal_updates_can_still_be_reviewed() {
    use pkgdeck_core::{
        engine::Engine,
        fake::Fake,
        package::{Capability, Package, PackageId, Scope, UpdateAvailability},
    };
    fn package() -> Package {
        Package {
            id: PackageId {
                backend: "flatpak".into(),
                name: "org.example.Fixture".into(),
                architecture: "all".into(),
                scope: Scope::User { uid: 1234 },
                remote: None,
                reference: None,
            },
            display_name: "Fixture".into(),
            summary: "Synthetic package".into(),
            installed_version: Some("1.0".into()),
            candidate_version: Some("2.0".into()),
            update: UpdateAvailability::Available,
            icon: None,
            component_ids: vec![],
            homepages: vec![],
            adopt_with: None,
            waiting_until: None,
        }
    }
    let (store, settings) = Store::open(None, None);
    let mut platform = Platform::start(|| {});
    platform.record_notifications();
    platform.record_links();
    let controller = create_synthetic_controller(|_, _, _, _| {
        let mut engine = Engine::default();
        let flatpak = Fake::new("flatpak", &[Capability::Installed, Capability::Upgrade]);
        engine
            .register(flatpak.listing(vec![package()]))
            .expect("valid fixture");
        Ok(engine)
    });
    let mut app = App::with_controller(controller, settings, store, platform, Launch::default());
    app.settings.reduce_motion = true;
    app.page = Page::Updates;
    app.c().set_source_catalog(
        json!([{"source":"flatpak", "available":true, "capabilities":["installed", "upgrade"]}])
            .to_string()
            .into(),
    );
    app.c()
        .load("Updates".into(), "".into(), "flatpak".into(), false, true);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while *app.ctl.busy() && std::time::Instant::now() < deadline {
        app.c().poll();
        app.react();
        std::thread::yield_now();
    }
    app.react();
    assert!(!app.busy);
    let mut h = harness(app);

    h.read(|app| assert_eq!(app.items.len(), 1));
    h.shortcut("shift-u");
    assert!(
        h.read(|app| app.confirmation.is_some()),
        "idle updates must be reviewable by shortcut"
    );
    h.shortcut("enter");
    h.read(|app| assert!(app.writing));

    h.shortcut("shift-u");
    assert!(
        h.read(|app| app.confirmation.is_some()),
        "another update can be reviewed while a write runs"
    );
    h.key("escape");
    assert!(h.read(|app| app.confirmation.is_none()));
    h.update(|app| {
        app.checking_updates = true;
    });

    h.shortcut("shift-u");
    h.read(|app| assert!(app.confirmation.is_none()));
    h.update(|app| {
        app.cancel();
    });
}

#[test]
fn an_empty_list_still_reloading_never_says_up_to_date() {
    let mut app = with_sources(app());
    app.page = Page::Updates;
    app.c().set_background_state(
        json!({"last_check": 100, "available": 3, "failures": [], "notify": false})
            .to_string()
            .into(),
    );
    app.c().set_rows("[]".into());
    app.c().set_refreshing(true);
    app.react();
    app.report.checked_at = Some(pkgdeck::model::now() - 13 * 60 * 60);
    app.invalidate();
    let mut h = harness(app);

    assert_eq!(h.count("You're up to date"), 0);
    assert!(!h.contains("Last checked"));
    assert!(h.has("Checking for updates…"));
    h.read(|app| assert_eq!(app.background.available, 3));
    // The reload landed, and there really is nothing.
    h.update(|app| {
        let checked_at = app.report.checked_at;
        app.c().set_report_state(
            json!({"phase":"complete","checked_at":checked_at})
                .to_string()
                .into(),
        );
        app.c().set_refreshing(false);
        app.react();
    });

    assert_eq!(h.count("You're up to date"), 1);
    assert!(h.contains("Last checked"));
    h.read(|app| assert_eq!(app.background.available, 0));
}

#[test]
fn an_empty_list_is_only_loading_while_a_read_is_running() {
    let count = |writing: bool| {
        let mut app = with_sources(app());
        app.page = Page::Updates;
        app.c().set_rows("[]".into());
        app.c().set_busy(true);
        app.react();
        app.writing = writing;
        app.invalidate();
        harness(app).count("You're up to date")
    };
    assert_eq!(count(false), 0);
    // A write is busy too, but no rows are on their way.
    assert_eq!(count(true), 1);
}

#[test]
fn refresh_empty_updates_show_the_timestamp_only_in_the_header() {
    for page in [Page::Updates, Page::Clean] {
        let mut app = with_sources(app());
        app.page = page;
        app.c().set_rows("[]".into());
        app.react();
        app.report.checked_at = Some(pkgdeck::model::now());
        app.invalidate();
        let h = harness(app);

        assert_eq!(
            h.count("Checked just now"),
            usize::from(page == Page::Clean)
        );
        if page == Page::Updates {
            assert!(h.has("Last checked just now"));
        }
    }
}

#[test]
fn refresh_timestamps_belong_to_updates_and_other_pages_keep_their_counts() {
    for page in [Page::Installed, Page::Search] {
        let mut app = with_sources(app());
        app.page = page;
        if page == Page::Search {
            app.query = "fixture".into();
        }
        app.report.checked_at = Some(pkgdeck::model::now());
        app.invalidate();
        let h = harness(app);

        let count = h.read(|app| app.items.len());
        let caption = format!(
            "{count} {}",
            if count == 1 { "package" } else { "packages" }
        );
        assert!(h.has(&caption), "{page:?}");
        assert!(!h.contains("Last checked"), "{page:?}");
    }
}

#[test]
fn the_activity_drawer_dims_the_page_inside_the_windows_rounded_corners() {
    let mut app = app();
    app.settings.style = pkgdeck::settings::Style::Adwaita;
    app.drawer_open = true;
    let mut harness = harness(app);
    let scrim = harness
        .cx
        .update(|w, _| {
            let scale = w.scale_factor();
            w.painted_quads().into_iter().find(|quad| {
                quad.background
                    .as_solid()
                    .is_some_and(|c| c.l == 0. && c.a > 0. && c.a < 1.)
                    && quad.bounds.bottom().as_f32() > 790. * scale
                    && quad.bounds.size.width.as_f32() > 1190. * scale
            })
        })
        .expect("the page dims behind the drawer");
    // The veil must leave both of the rounded bottom corners clear.
    let corners = scrim.corner_radii;
    assert!(
        corners.bottom_left.as_f32() > 0. && corners.bottom_right.as_f32() > 0.,
        "{corners:?}"
    );
}

#[test]
fn settings_pick_the_tray_icon_and_what_checks_do_with_updates() {
    use pkgdeck::settings::{FoundUpdates, TrayIcon};
    let mut app = app();
    let source = |id: &str, name: &str| {
        json!({"source": id, "name": name, "summary": "Available", "available": true,
               "availability_kind": "available", "capabilities": ["installed", "upgrade"]})
    };
    // Firmware never updates on its own, so it gets no switch.
    app.c().set_source_catalog(
        json!([
            source("apt", "APT"),
            source("homebrew", "Homebrew"),
            source("fwupd", "Firmware")
        ])
        .to_string()
        .into(),
    );
    app.react();
    app.page = Page::Settings;
    app.ui.settings_tab = SettingsTab::Updates;
    app.invalidate();
    let mut harness = harness_at(app, viewport(1200.0, 2400.0));

    let never = if cfg!(target_os = "macos") {
        "Open PkgDeck from your apps. Quit with ⌘Q"
    } else {
        "Open PkgDeck from your apps. Quit with Ctrl+Q"
    };
    assert!(!harness.has(never));
    harness.click_control(
        Role::RadioButton,
        "Never",
        if cfg!(target_os = "macos") {
            "Menu bar icon-Never"
        } else {
            "Tray icon-Never"
        },
    );
    harness.read(|app| assert_eq!(app.settings.tray_icon, TrayIcon::Never));
    assert!(harness.has(never));
    harness.click_control(
        Role::RadioButton,
        "With updates",
        if cfg!(target_os = "macos") {
            "Menu bar icon-With updates"
        } else {
            "Tray icon-With updates"
        },
    );
    harness.read(|app| assert_eq!(app.settings.tray_icon, TrayIcon::Updates));
    // Notifying is the start; the sources show once updates install.
    assert!(!harness.has("Install from"));
    harness.click_control(
        Role::RadioButton,
        "Do nothing",
        "When updates are found-Do nothing",
    );
    assert_eq!(
        harness.read(|app| app.settings.found_updates()),
        FoundUpdates::Nothing
    );
    harness.click_control(
        Role::RadioButton,
        "Install them",
        "When updates are found-Install them",
    );
    assert_eq!(
        harness.read(|app| app.settings.found_updates()),
        FoundUpdates::Install
    );
    assert!(harness.has("Install from"));
    // APT needs the password skipped; Homebrew runs as you.
    assert!(!switch_enabled(&harness, "APT"));
    assert!(harness.has("Needs Skip the password"));
    assert!(switch_enabled(&harness, "Homebrew"));
    assert!(!harness.has("Firmware"));
    harness.click_control(Role::CheckBox, "Homebrew", "install-homebrew");
    harness.read(|app| assert_eq!(app.settings.manual_sources, ["homebrew"]));
    harness.read(|app| assert_eq!(app.ctl.manual_sources(), ["homebrew"]));
    // Both waits start on, and turn off here.
    let waits = [
        "Wait for the charger",
        #[cfg(target_os = "linux")]
        "Wait on metered connections",
    ];
    for label in waits {
        harness.click(Role::CheckBox, label);
    }
    let settings = harness.read(|app| app.settings.clone());
    assert!(!settings.wait_for_charger);
    assert_eq!(settings.wait_for_unmetered, !cfg!(target_os = "linux"));
    harness.read(|app| assert!(!app.ctl.waits().battery));
    // With the password skipped, APT can install on its own too.
    harness.update(|app| {
        app.settings.system_approval = "key".into();
    });

    assert!(switch_enabled(&harness, "APT"));
    assert!(!harness.has("Needs Skip the password"));
    // Without background checks, the choices say what they need.
    harness.click(Role::CheckBox, "Background checks");
    // The tray icon and the choice of what checks do, among others.
    assert!(harness.count("Needs Background checks") >= 2);
}

#[test]
fn the_failure_card_shows_its_detail_and_output_on_request() {
    let mut app = app();
    app.c().set_failure(
        json!({"kind": "error", "title": "Install Vim failed", "detail": "Vim: the mirror is down",
               "output": "E: 404 Not Found", "retry": true})
        .to_string()
        .into(),
    );
    app.react();
    app.drawer_open = true;
    let mut harness = harness(app);

    assert!(harness.has("Vim: the mirror is down"));
    assert!(harness.get(Role::Button, "Retry").enabled());
    // What it printed waits behind a button.
    assert!(!harness.has("E: 404 Not Found"));
    harness.button("Show output");
    assert!(harness.has("E: 404 Not Found"));
    harness.button("Hide output");
    assert!(!harness.has("E: 404 Not Found"));
    // Without output there is nothing to show.
    harness.update(|app| {
        app.c().set_failure(
            json!({"kind": "error", "title": "Install Vim failed", "detail": "", "retry": true})
                .to_string()
                .into(),
        );
        app.react();
    });

    assert!(harness.has("Install Vim failed"));
    assert!(!harness.has("Show output"));
}
