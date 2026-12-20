use super::*;

#[test]
fn the_directory_follows_xdg_then_home() {
    let env = |pairs: &'static [(&'static str, &'static str)]| {
        move |key: &str| {
            pairs
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        }
    };
    assert_eq!(
        directory(env(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/a")])),
        Some("/xdg/pkgdeck".into())
    );
    assert_eq!(
        directory(env(&[("XDG_CONFIG_HOME", "relative"), ("HOME", "/home/a")])),
        Some("/home/a/.config/pkgdeck".into())
    );
    assert_eq!(directory(env(&[("HOME", "")])), None);
    assert_eq!(directory(env(&[])), None);
}

#[test]
fn the_qt_ini_file_carries_over() {
    let values = parse_ini(
        "[General]\nother=1\n\n[Browser]\nappearance=2\nreduceMotion=true\n\
         checkInterval=720\nsourceList=\"apt,flatpak\"\n\
         systemApproval=sudoers:automatic-updates\n\
         notificationHistory=\"{\\\"notified\\\":{}}\"\nsidebarWidth=0\n\
         autoUpdate=false\nbroken line\n",
    );
    let settings = from_qt(&values);
    assert_eq!(settings.appearance, Appearance::Light);
    assert!(settings.reduce_motion);
    assert!(!settings.auto_update);
    assert_eq!(settings.check_interval, 720);
    assert_eq!(settings.source_list, "apt,flatpak");
    assert_eq!(settings.system_approval, "sudoers:automatic-updates");
    assert_eq!(settings.notification_history, "{\"notified\":{}}");
    // Nonsense keeps the default.
    assert_eq!(settings.sidebar_width, 224.0);
}

#[test]
fn the_mac_preferences_carry_over() {
    let values = parse_plist_json(
        r#"{"Browser.appearance":1,"Browser.autoUpdate":true,"Browser.checkInterval":0,
                "Browser.searchHint":"Searches 17 sources as you type.","Other":1}"#,
    );
    let settings = from_qt(&values);
    assert_eq!(settings.appearance, Appearance::Dark);
    assert!(settings.auto_update);
    assert_eq!(settings.check_interval, 360);
    assert_eq!(settings.search_hint, "Searches 17 sources as you type.");
    assert!(parse_plist_json("not json").is_empty());
    assert!(parse_plist_json("[1]").is_empty());
}

#[test]
fn settings_save_once_and_read_back() {
    let dir = std::env::temp_dir().join(format!("pkgdeck-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut store, mut settings) = Store::open(Some(dir.clone()), None);
    assert_eq!(settings, Settings::default());
    settings.auto_update = true;
    settings.search_hint = "ünïcode ✓ 日本".into();
    store.save(&settings);
    let modified = std::fs::metadata(dir.join("window.json"))
        .unwrap()
        .modified()
        .unwrap();
    store.save(&settings);
    assert_eq!(
        std::fs::metadata(dir.join("window.json"))
            .unwrap()
            .modified()
            .unwrap(),
        modified
    );
    let (_, read) = Store::open(Some(dir.clone()), None);
    assert_eq!(read, settings);

    // A directory blocks the temporary write regardless of file permissions.
    let staging = dir.join("window.json.partial");
    std::fs::create_dir(&staging).expect("block settings write");
    settings.auto_update = false;
    store.save(&settings);
    assert_eq!(store.saved(), &read);
    assert_eq!(Store::open(Some(dir.clone()), None).1, read);

    std::fs::remove_dir(staging).expect("unblock settings write");
    store.save(&settings);
    assert_eq!(store.saved(), &settings);
    assert_eq!(Store::open(Some(dir.clone()), None).1, settings);

    // A damaged file falls back to the defaults.
    std::fs::write(dir.join("window.json"), "{oops").unwrap();
    assert_eq!(Store::open(Some(dir.clone()), None).1, Settings::default());
    // Missing fields take their defaults.
    std::fs::write(dir.join("window.json"), r#"{"autoUpdate":true}"#).unwrap();
    let partial = Store::open(Some(dir.clone()), None).1;
    assert!(partial.auto_update && partial.background_mode);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_qt_ini_file_is_read_when_there_is_no_new_file() {
    let dir = std::env::temp_dir().join(format!("pkgdeck-legacy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("PkgDeck.conf"), "[Browser]\nautostart=true\n").unwrap();
    assert!(Store::open(Some(dir.clone()), None).1.autostart);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn top_level_keys_read_like_qt_reads_them() {
    // Qt reads keys under [General] as if they had no section.
    let values = parse_ini("[General]\nBrowser/autostart=true\n");
    assert!(from_qt(&values).autostart);
    // Keys before any section aren't Qt's.
    assert!(parse_ini("Browser/autostart=true\n").is_empty());
}

/// Only macOS kept the Qt app's settings as preferences.
#[cfg(not(target_os = "macos"))]
#[test]
fn mac_preferences_are_not_read_elsewhere() {
    let dir = std::env::temp_dir().join(format!("pkgdeck-no-plist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let preferences = dir.join("home/Library/Preferences");
    std::fs::create_dir_all(&preferences).unwrap();
    std::fs::write(
        preferences.join("io.github.astrovm.PkgDeck.plist"),
        r#"{"Browser.autostart": true}"#,
    )
    .unwrap();
    let config = dir.join("config");
    assert_eq!(legacy(&config, Some(&dir.join("home"))), None);
    assert_eq!(
        Store::open(Some(config), Some(&dir.join("home"))).1,
        Settings::default()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn odd_values_and_escapes_read_sensibly() {
    let values = parse_ini(
        "[Browser]\nappearance=0\nsidebarWidth=180\nsearchHint=\"a\\nb\\tc\\rd\\\"e\\\"\n",
    );
    let settings = from_qt(&values);
    assert_eq!(settings.appearance, Appearance::System);
    assert_eq!(settings.sidebar_width, 180.0);
    assert_eq!(settings.search_hint, "a\nb\tc\rd\"e");
    assert_eq!(unquote("\"trailing\\\""), "trailing");
    let values = parse_plist_json(r#"{"Browser.sourceList": ["apt"], "Browser.autostart": true}"#);
    let settings = from_qt(&values);
    assert_eq!(settings.source_list, "");
    assert!(settings.autostart);
}

#[test]
fn only_browser_settings_from_the_converted_plist_are_imported() {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time after the Unix epoch")
        .as_nanos();
    let home = std::env::temp_dir().join(format!("pkgdeck-convert-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&home).expect("fresh fixture home");
    let tool = home.join("plutil");
    pkgdeck_core::test_support::write_executable(
        &tool,
        r#"#!/bin/sh
[ "$1 $2 $3 $4" = "-convert json -o -" ] || exit 1
[ "$5" = "${0%/*}/Library/Preferences/io.github.astrovm.PkgDeck.plist" ] || exit 1
printf '%s' '{"Browser.autoUpdate":true}'
"#,
    )
    .expect("fixture converter");
    assert!(
        mac_preferences(&home, &tool)
            .expect("imported settings")
            .auto_update
    );
    pkgdeck_core::test_support::write_executable(
        &tool,
        r#"#!/bin/sh
printf '%s' '{"Other.autoUpdate":true}'
"#,
    )
    .expect("empty converter");
    assert_eq!(mac_preferences(&home, &tool), None);
    std::fs::remove_dir_all(home).expect("remove fixture home");
}

#[test]
fn mac_preferences_are_read_with_plutil() {
    let home = std::env::temp_dir().join(format!("pkgdeck-home-{}", std::process::id()));
    let prefs = home.join("Library/Preferences");
    std::fs::create_dir_all(&prefs).unwrap();
    std::fs::write(
        prefs.join("io.github.astrovm.PkgDeck.plist"),
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Browser.autoUpdate</key><true/></dict></plist>"#,
    )
    .unwrap();
    let config = home.join("config");
    let read = Store::open(Some(config), Some(&home)).1;
    assert_eq!(read.auto_update, cfg!(target_os = "macos"));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn the_flatpak_choice_saved_for_links_still_counts() {
    let settings: Settings = serde_json::from_str(r#"{"flatpakLinksForSystem":true}"#).unwrap();
    assert!(settings.opened_flatpaks_for_system);
    let saved = serde_json::to_string(&settings).unwrap();
    assert!(
        saved.contains(r#""openedFlatpaksForSystem":true"#),
        "{saved}"
    );
    let again: Settings = serde_json::from_str(&saved).unwrap();
    assert!(again.opened_flatpaks_for_system);
}

#[test]
fn looks_are_read_and_unknown_ones_fall_back() {
    let settings: Settings = serde_json::from_str(
        r#"{"darkTheme":"black","lightTheme":"paper","accent":"teal","textSize":"large"}"#,
    )
    .unwrap();
    assert_eq!(settings.dark_theme, DarkTheme::Black);
    assert_eq!(settings.light_theme, LightTheme::Paper);
    assert_eq!(settings.accent, Accent::Teal);
    assert_eq!(settings.text_size, TextSize::Large);
    let settings: Settings = serde_json::from_str(
        r#"{"darkTheme":"neon","lightTheme":"x","accent":"gold","textSize":"huge","autostart":true}"#,
    )
    .unwrap();
    assert_eq!(settings.dark_theme, DarkTheme::Charcoal);
    assert_eq!(settings.light_theme, LightTheme::Classic);
    assert_eq!(settings.accent, Accent::Blue);
    assert_eq!(settings.text_size, TextSize::Normal);
    assert!(settings.autostart);
}

#[test]
fn settings_from_before_styles_stay_modern_with_their_colours() {
    let settings: Settings = serde_json::from_str(
        r#"{"darkTheme":"slate","lightTheme":"paper","accent":"pink","textSize":"large"}"#,
    )
    .unwrap();
    assert_eq!(settings.style, Style::Modern);
    assert_eq!(settings.roundness, 1.0);
    assert_eq!(settings.density, Density::Normal);
    assert_eq!(settings.typeface, Typeface::Style);
    assert_eq!(settings.custom_accent, "");
    assert!(!settings.tint_backgrounds);
    assert!(settings.window_bar_tint(Style::Retro));
    assert_eq!(
        (settings.dark_theme, settings.light_theme, settings.accent),
        (DarkTheme::Slate, LightTheme::Paper, Accent::Pink)
    );
    // Values a newer or broken version wrote read sensibly.
    for (roundness, read) in [
        ("2.5", 2.0),
        ("-1", 0.0),
        ("1e300", 2.0),
        ("-1e300", 0.0),
        ("0.5", 0.5),
        ("\"round\"", 1.0),
        ("null", 1.0),
    ] {
        let text = format!(
            r#"{{"style":"bubbles","density":"tiny","typeface":"comic","roundness":{roundness}}}"#
        );
        let settings: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(settings.roundness, read, "{roundness}");
        assert_eq!(settings.style, Style::Modern);
        assert_eq!(settings.density, Density::Normal);
        assert_eq!(settings.typeface, Typeface::Style);
    }
    let saved = Settings {
        style: Style::Aqua,
        accent: Accent::Custom,
        custom_accent: "#ff8800".into(),
        roundness: 1.5,
        density: Density::Roomy,
        typeface: Typeface::System,
        ..Settings::default()
    };
    let read: Settings = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    assert_eq!(read, saved);
}

#[test]
fn new_settings_follow_the_desktop_and_saved_ones_keep_their_style() {
    let mut fresh = Settings::default();
    assert!(fresh.automatic_style);
    fresh.follow_desktop(Style::Breeze);
    assert_eq!(fresh.style, Style::Breeze);
    // Settings saved before Automatic existed keep the style they had,
    // Modern included, since there's no telling it was never picked.
    for text in [r#"{"style":"modern"}"#, r#"{"style":"luna"}"#, "{}"] {
        let mut saved: Settings = serde_json::from_str(text).unwrap();
        assert!(!saved.automatic_style, "{text}");
        let style = saved.style;
        saved.follow_desktop(Style::Adwaita);
        assert_eq!(saved.style, style, "{text}");
    }
    // Either choice reads back as saved.
    for automatic in [true, false] {
        let saved = Settings {
            automatic_style: automatic,
            style: Style::Liquid,
            ..Settings::default()
        };
        let text = serde_json::to_string(&saved).unwrap();
        let read: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(read, saved, "{text}");
    }
}

#[test]
fn tint_backgrounds_saves_and_reads_back_off() {
    let read: Settings = serde_json::from_str(r#"{"tintBackgrounds":false}"#).unwrap();
    assert!(!read.tint_backgrounds);
    let saved = Settings {
        tint_backgrounds: false,
        ..Settings::default()
    };
    let text = serde_json::to_string(&saved).unwrap();
    assert!(text.contains(r#""tintBackgrounds":false"#), "{text}");
    let read: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(read, saved);
}

#[test]
fn window_bar_tint_starts_on_except_for_windows_7() {
    let settings = Settings::default();
    for style in Style::ALL {
        let on = style != Style::Glass;
        assert_eq!(settings.window_bar_tint(style), on, "{style:?}");
    }
}

#[test]
fn window_bar_tint_is_kept_for_each_style_on_its_own() {
    let mut settings = Settings::default();
    settings.set_window_bar_tint(Style::Luna, false);
    settings.set_window_bar_tint(Style::Glass, true);
    assert!(!settings.window_bar_tint(Style::Luna));
    assert!(settings.window_bar_tint(Style::Retro));
    assert!(settings.window_bar_tint(Style::Glass));
    assert!(settings.window_bar_tint(Style::Modern));
}

#[test]
fn window_bar_tint_saves_and_reads_back_per_style() {
    let mut saved = Settings::default();
    saved.set_window_bar_tint(Style::Retro, false);
    saved.set_window_bar_tint(Style::Glass, true);
    let text = serde_json::to_string(&saved).unwrap();
    assert!(
        text.contains(r#""windowBarTints":{"retro":false,"glass":true}"#),
        "{text}"
    );
    let read: Settings = serde_json::from_str(&text).unwrap();
    assert_eq!(read, saved);
    assert!(!read.window_bar_tint(Style::Retro));
    assert!(read.window_bar_tint(Style::Luna));
    assert!(read.window_bar_tint(Style::Glass));
}

#[test]
fn window_bar_tint_drops_unknown_styles_and_bad_values() {
    let read: Settings = serde_json::from_str(
        r#"{"windowBarTints":{"retro":false,"bubbles":false,"luna":"yes","glass":true}}"#,
    )
    .unwrap();
    assert_eq!(read.window_bar_tints.len(), 2);
    assert!(!read.window_bar_tint(Style::Retro));
    assert!(read.window_bar_tint(Style::Luna));
    assert!(read.window_bar_tint(Style::Glass));
}

#[test]
fn window_bar_tints_that_are_not_an_object_start_on_the_defaults() {
    for text in [r#"{"windowBarTints":null}"#, r#"{"windowBarTints":[true]}"#] {
        let read: Settings = serde_json::from_str(text).unwrap();
        assert!(read.window_bar_tints.is_empty(), "{text}");
        assert!(read.window_bar_tint(Style::Retro), "{text}");
        assert!(!read.window_bar_tint(Style::Glass), "{text}");
    }
}

#[test]
fn old_single_window_bar_setting_is_not_read() {
    // The one switch used to apply to every style. Those choices are
    // not carried over, so each style starts on its default.
    let read: Settings = serde_json::from_str(r#"{"tintWindowBar":false}"#).unwrap();
    assert!(read.window_bar_tint(Style::Retro));
    assert!(!read.window_bar_tint(Style::Glass));
}

#[test]
fn only_styles_with_an_accent_title_bar_offer_the_window_bar_tint() {
    for style in Style::ALL {
        let tinted = matches!(style, Style::Retro | Style::Luna | Style::Glass);
        assert_eq!(style.tints_window_bar(), tinted, "{style:?}");
    }
}

#[test]
fn every_style_has_a_name_and_settings_start_on_the_blue_accent() {
    let names: std::collections::HashSet<_> = Style::ALL.map(Style::name).into();
    assert_eq!(names.len(), Style::ALL.len());
    assert_eq!(Settings::default().accent, Accent::Blue);
    // Each style is one version of one desktop.
    let families = Style::ALL.map(Style::family);
    assert_eq!(
        families,
        [
            Family::Modern,
            Family::Retro,
            Family::Luna,
            Family::Glass,
            Family::Fluent,
            Family::Gel,
            Family::Liquid,
            Family::Breeze,
            Family::Adwaita,
        ]
    );
    // Every style is saved under a name of its own and read back.
    let saved: std::collections::HashSet<_> = Style::ALL
        .map(|style| {
            let text = serde_json::to_string(&style).unwrap();
            assert_eq!(serde_json::from_str::<Style>(&text).unwrap(), style);
            text
        })
        .into();
    assert_eq!(saved.len(), Style::ALL.len());
    // Styles PkgDeck dropped read as the closest one left.
    for (text, style) in [
        ("\"win95\"", Style::Retro),
        ("\"retro\"", Style::Retro),
        ("\"vista\"", Style::Glass),
        ("\"tiger\"", Style::Aqua),
        ("\"gel\"", Style::Aqua),
        ("\"panther\"", Style::Aqua),
        ("\"platinum\"", Style::Aqua),
        ("\"plastik\"", Style::Breeze),
        ("\"oxygen\"", Style::Breeze),
        ("\"clearlooks\"", Style::Adwaita),
    ] {
        assert_eq!(serde_json::from_str::<Style>(text).unwrap(), style);
    }
    assert!(!Accent::ALL.contains(&Accent::Custom));
    assert_eq!(Accent::Custom.name(), "Custom");
    let scales = [Density::Compact, Density::Normal, Density::Roomy].map(Density::scale);
    assert!(scales[0] < scales[1] && scales[1] < scales[2]);
    assert_eq!(scales[1], 1.0);
}

#[test]
fn text_sizes_go_from_small_to_larger() {
    let zooms = [
        TextSize::Small,
        TextSize::Normal,
        TextSize::Large,
        TextSize::Larger,
    ]
    .map(TextSize::zoom);
    assert_eq!(zooms, [0.9, 1.0, 1.12, 1.25]);
}

#[test]
fn without_a_directory_nothing_is_saved() {
    let (mut store, settings) = Store::open(None, None);
    store.save(&Settings {
        autostart: true,
        ..settings
    });
}

#[test]
fn what_checks_do_with_updates_reads_back_from_the_switches() {
    let mut settings = Settings::default();
    // Before the choice, notifying was all a check did, or installing.
    assert_eq!(settings.found_updates(), FoundUpdates::Notify);
    settings.auto_update = true;
    assert_eq!(settings.found_updates(), FoundUpdates::Install);
    for choice in FoundUpdates::ALL {
        settings.set_found_updates(choice);
        assert_eq!(settings.found_updates(), choice);
    }
    assert!(!settings.auto_update && !settings.notify_updates);
    assert_eq!(
        FoundUpdates::ALL.map(FoundUpdates::name),
        ["Notify me", "Install them", "Do nothing"]
    );
}

#[test]
fn sources_left_for_you_are_kept_once_each() {
    let mut settings = Settings::default();
    // Nothing installs while automatic updates are off.
    assert!(!settings.installs_automatically("flatpak"));
    settings.set_found_updates(FoundUpdates::Install);
    assert!(settings.installs_automatically("flatpak"));
    settings.set_installs_automatically("flatpak", false);
    settings.set_installs_automatically("apt", false);
    settings.set_installs_automatically("apt", false);
    assert_eq!(settings.manual_sources, ["apt", "flatpak"]);
    assert!(!settings.installs_automatically("apt"));
    assert!(settings.installs_automatically("snap"));
    settings.set_installs_automatically("apt", true);
    assert_eq!(settings.manual_sources, ["flatpak"]);
}

#[test]
fn the_window_size_reads_back_and_a_bad_one_reads_as_the_default() {
    let saved = Settings {
        window_width: 1500.0,
        window_height: 900.0,
        window_maximized: true,
        ..Default::default()
    };
    let text = serde_json::to_string(&saved).unwrap();
    assert!(text.contains(r#""windowWidth":1500.0"#));
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), saved);
    let read: Settings =
        serde_json::from_str(r#"{"windowWidth":"wide","windowHeight":null,"autoUpdate":true}"#)
            .unwrap();
    assert_eq!((read.window_width, read.window_height), (0.0, 0.0));
    assert!(read.auto_update);
}

#[test]
fn the_tray_choice_reads_back_and_an_unknown_one_shows_the_icon() {
    let read = |json: &str| serde_json::from_str::<Settings>(json).unwrap().tray_icon;
    assert_eq!(read("{}"), TrayIcon::Always);
    assert_eq!(read(r#"{"trayIcon":"updates"}"#), TrayIcon::Updates);
    assert_eq!(read(r#"{"trayIcon":"never"}"#), TrayIcon::Never);
    assert_eq!(read(r#"{"trayIcon":"sometimes"}"#), TrayIcon::Always);
    let settings = Settings {
        tray_icon: TrayIcon::Never,
        manual_sources: vec!["apt".into()],
        notify_updates: false,
        ..Settings::default()
    };
    let text = serde_json::to_string(&settings).unwrap();
    assert!(text.contains(r#""trayIcon":"never""#), "{text}");
    assert_eq!(serde_json::from_str::<Settings>(&text).unwrap(), settings);
}
