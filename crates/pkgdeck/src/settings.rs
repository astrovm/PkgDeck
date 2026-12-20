//! What the window remembers between runs, in `~/.config/pkgdeck/window.json`.
//! The Qt app kept the same choices in Qt's settings (an INI file on Linux,
//! the app's preferences on macOS); the first run reads them from there.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Light, dark, or whatever the system shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

/// The colours dark mode uses.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DarkTheme {
    /// Neutral greys, no tint.
    #[default]
    Charcoal,
    /// Black behind everything, for OLED screens.
    Black,
    /// The blue-grey PkgDeck first shipped with.
    Slate,
}

/// The colours light mode uses.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LightTheme {
    /// Blue-grey, the light match for Slate.
    #[default]
    Classic,
    /// Neutral greys, no tint.
    White,
    /// Warm, like paper.
    Paper,
}

/// The colour of buttons, selection and links.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Green,
    Teal,
    Graphite,
    /// The deep blue of old title bars.
    Navy,
    /// A soft purple.
    Lavender,
    /// The colour in `custom_accent`.
    Custom,
}

impl Accent {
    /// The swatches Settings shows; [`Accent::Custom`] has its own picker.
    pub const ALL: [Self; 10] = [
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Red,
        Self::Orange,
        Self::Green,
        Self::Teal,
        Self::Graphite,
        Self::Navy,
        Self::Lavender,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Green => "Green",
            Self::Teal => "Teal",
            Self::Graphite => "Graphite",
            Self::Navy => "Navy",
            Self::Lavender => "Lavender",
            Self::Custom => "Custom",
        }
    }
}

/// The shape of everything: corners, borders, depth and shine, after a
/// desktop from the past, or today's flat look. Names of styles PkgDeck
/// no longer has read as the closest one left.
#[derive(
    Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// Flat and rounded.
    #[default]
    Modern,
    /// Windows 98: grey bevels and a title bar in the accent.
    #[serde(alias = "win95")]
    Retro,
    /// Windows XP's blue Luna.
    Luna,
    /// Windows 7: light, sky-blue glass.
    #[serde(alias = "vista")]
    Glass,
    /// Mac OS X's Aqua, as Tiger drew it: gel buttons, plain grey title bars.
    #[serde(alias = "tiger", alias = "gel", alias = "panther", alias = "platinum")]
    Aqua,
    /// Windows 11: Fluent, flat panes on Mica with a bar beside the page you
    /// are on.
    #[serde(alias = "win11")]
    Fluent,
    /// macOS 27: Liquid Glass, an edge-to-edge sidebar and flat traffic
    /// lights.
    #[serde(alias = "tahoe", alias = "macos")]
    Liquid,
    /// KDE Plasma 6: Breeze, flat and light, with blue outlines. KDE 3 and
    /// KDE 4 read as it.
    #[serde(
        alias = "plasma",
        alias = "kde",
        alias = "plastik",
        alias = "kde3",
        alias = "oxygen",
        alias = "kde4"
    )]
    Breeze,
    /// GNOME 51: Adwaita, a header bar and rounded cards. GNOME 2 reads as
    /// it.
    #[serde(
        alias = "gnome",
        alias = "libadwaita",
        alias = "clearlooks",
        alias = "gnome2"
    )]
    Adwaita,
}

/// The desktop a style is a version of. Versions of one desktop share how
/// they draw and differ in the details.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Family {
    Modern,
    /// Windows 98.
    Retro,
    /// Windows XP.
    Luna,
    /// Windows 7.
    Glass,
    /// Mac OS X.
    Gel,
    /// Windows 11.
    Fluent,
    /// macOS 27.
    Liquid,
    /// KDE Plasma 6.
    Breeze,
    /// GNOME 51.
    Adwaita,
}

impl Family {
    /// Whether the desktop draws flat, rounded controls, as Modern does,
    /// rather than bevels and gradients.
    pub fn flat(self) -> bool {
        matches!(
            self,
            Self::Modern | Self::Fluent | Self::Liquid | Self::Breeze | Self::Adwaita
        )
    }
}

impl Style {
    /// In the order the picker shows them: Windows oldest to newest, then
    /// the Mac, KDE and GNOME.
    pub const ALL: [Self; 9] = [
        Self::Modern,
        Self::Retro,
        Self::Luna,
        Self::Glass,
        Self::Fluent,
        Self::Aqua,
        Self::Liquid,
        Self::Breeze,
        Self::Adwaita,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Modern => "Modern",
            Self::Retro => "Windows 98",
            Self::Luna => "Windows XP",
            Self::Glass => "Windows 7",
            Self::Aqua => "Mac OS X Tiger",
            Self::Fluent => "Windows 11",
            Self::Liquid => "macOS 27",
            Self::Breeze => "KDE Plasma 6",
            Self::Adwaita => "GNOME 51",
        }
    }
    /// The desktop this style is a version of.
    pub fn family(self) -> Family {
        match self {
            Self::Modern => Family::Modern,
            Self::Retro => Family::Retro,
            Self::Luna => Family::Luna,
            Self::Glass => Family::Glass,
            Self::Aqua => Family::Gel,
            Self::Fluent => Family::Fluent,
            Self::Liquid => Family::Liquid,
            Self::Breeze => Family::Breeze,
            Self::Adwaita => Family::Adwaita,
        }
    }
    /// Whether the style's title bar takes the accent, so the window bar
    /// tint does something.
    pub fn tints_window_bar(self) -> bool {
        matches!(self.family(), Family::Retro | Family::Luna | Family::Glass)
    }
    /// Whether the window bar tint starts on in this style: Windows 7 starts
    /// off, the rest start on.
    pub fn window_bar_tint_default(self) -> bool {
        !matches!(self, Self::Glass)
    }
}

/// How much room rows and controls get.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Roomy,
}

impl Density {
    /// How much taller than normal rows are.
    pub fn scale(self) -> f32 {
        match self {
            Self::Compact => 0.84,
            Self::Normal => 1.0,
            Self::Roomy => 1.18,
        }
    }
}

/// The typeface for text.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Typeface {
    /// The style's own face when it's installed, else PkgDeck's.
    #[default]
    Style,
    /// Inter, which PkgDeck ships.
    Inter,
    /// The system's sans-serif face.
    System,
}

/// How big everything is drawn.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextSize {
    Small,
    #[default]
    Normal,
    Large,
    Larger,
}

impl TextSize {
    /// Scale factor for text and controls.
    pub fn zoom(self) -> f32 {
        match self {
            Self::Small => 0.9,
            Self::Normal => 1.0,
            Self::Large => 1.12,
            Self::Larger => 1.25,
        }
    }
}

/// When the menu bar or tray icon shows, while background checks are on.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrayIcon {
    #[default]
    Always,
    /// Only while updates are waiting.
    Updates,
    /// Never. PkgDeck opens from the app menu or a notification.
    Never,
}

/// What a background check does with the updates it finds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FoundUpdates {
    Notify,
    Install,
    Nothing,
}
impl FoundUpdates {
    pub const ALL: [Self; 3] = [Self::Notify, Self::Install, Self::Nothing];
    pub fn name(self) -> &'static str {
        match self {
            Self::Notify => "Notify me",
            Self::Install => "Install them",
            Self::Nothing => "Do nothing",
        }
    }
}

/// A choice this version doesn't know, from a newer one, reads as the
/// default rather than losing every other setting.
fn or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(T::deserialize(Value::deserialize(deserializer)?).unwrap_or_default())
}

/// A roundness from 0 to 2; anything else reads as the style's own, 1.
fn roundness<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f32, D::Error> {
    // JSON has no NaN; a number too big for f32 clamps to 2.
    let value = Value::deserialize(deserializer)?.as_f64().unwrap_or(1.0) as f32;
    Ok(value.clamp(0.0, 2.0))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub appearance: Appearance,
    #[serde(deserialize_with = "or_default")]
    pub dark_theme: DarkTheme,
    #[serde(deserialize_with = "or_default")]
    pub light_theme: LightTheme,
    #[serde(deserialize_with = "or_default")]
    pub accent: Accent,
    #[serde(deserialize_with = "or_default")]
    pub text_size: TextSize,
    /// The style on screen. With [`Settings::automatic_style`] it's the one
    /// the desktop matches, picked again at each start.
    #[serde(deserialize_with = "or_default")]
    pub style: Style,
    /// Whether the style follows the desktop: macOS 27 on the Mac, KDE
    /// Plasma 6 on Plasma, GNOME 51 on GNOME, Modern elsewhere. New
    /// settings start on; saved ones from before it stay on the style they
    /// had.
    #[serde(default)]
    pub automatic_style: bool,
    /// The accent picked by hand, as `#rrggbb`, for [`Accent::Custom`].
    pub custom_accent: String,
    /// Whether the accent tints the window's backgrounds, panels and
    /// buttons' greys. Off, they stay neutral and the accent only colours
    /// selection, links and controls.
    pub tint_backgrounds: bool,
    /// Whether the accent colours the title bar of each style that has one,
    /// by the style's name. Read it with [`Settings::window_bar_tint`]. A style
    /// with no entry starts on its default.
    #[serde(deserialize_with = "window_bar_tints")]
    pub window_bar_tints: BTreeMap<Style, bool>,
    /// How round corners are, from 0 (square) to 2, times the style's own.
    #[serde(deserialize_with = "roundness")]
    pub roundness: f32,
    #[serde(deserialize_with = "or_default")]
    pub density: Density,
    #[serde(deserialize_with = "or_default")]
    pub typeface: Typeface,
    pub reduce_motion: bool,
    /// The sources the list reads, as the controller's comma list; empty is
    /// all of them.
    pub source_list: String,
    pub sort_column: String,
    pub sort_ascending: bool,
    /// Keep checking for updates from the menu bar or tray once the window
    /// closes.
    pub background_mode: bool,
    #[serde(deserialize_with = "or_default")]
    pub tray_icon: TrayIcon,
    pub check_interval: i32,
    pub auto_update: bool,
    /// Say when a check finds updates. Automatic updates say what they
    /// installed either way.
    pub notify_updates: bool,
    /// The sources automatic updates leave for you.
    pub manual_sources: Vec<String>,
    /// Automatic updates and cleaning wait while on battery.
    pub wait_for_charger: bool,
    /// Automatic updates wait on a metered connection.
    pub wait_for_unmetered: bool,
    pub allow_removals: bool,
    /// Clean caches and build files once a day, from the background.
    pub auto_clean: bool,
    pub auto_clean_worktrees: bool,
    #[serde(deserialize_with = "or_default")]
    pub cleanup: pkgdeck_core::package::CleanupPreferences,
    /// When that last happened, in seconds since 1970.
    pub auto_cleaned_at: u64,
    pub system_approval: String,
    pub autostart: bool,
    /// Whether the first-run dialog showed. It shows once.
    pub setup_asked: bool,
    pub notification_history: String,
    pub last_background_state: String,
    /// How wide the sidebar was dragged; narrow enough, it shows icons only.
    pub sidebar_width: f32,
    /// The share of the page the details take, 0 for the default.
    pub details_width: f32,
    /// The shares of a list row the name and version columns take, dragged
    /// in the column headings; 0 for the default.
    pub name_column: f32,
    pub version_column: f32,
    /// The window's size the last time it was neither maximized nor full
    /// screen, in logical pixels; 0 for the default.
    #[serde(deserialize_with = "or_default")]
    pub window_width: f32,
    #[serde(deserialize_with = "or_default")]
    pub window_height: f32,
    /// Whether the window was last maximized, so the next one opens so.
    pub window_maximized: bool,
    pub flatpak_scope_choices: String,
    /// Flatpak files and links install for the whole system: the last
    /// choice on their page or in their review.
    #[serde(alias = "flatpakLinksForSystem")]
    pub opened_flatpaks_for_system: bool,
    pub search_hint: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            dark_theme: DarkTheme::Charcoal,
            light_theme: LightTheme::Classic,
            accent: Accent::Blue,
            text_size: TextSize::Normal,
            style: Style::Modern,
            automatic_style: true,
            custom_accent: String::new(),
            tint_backgrounds: false,
            window_bar_tints: BTreeMap::new(),
            roundness: 1.0,
            density: Density::Normal,
            typeface: Typeface::Style,
            reduce_motion: false,
            source_list: String::new(),
            sort_column: String::new(),
            sort_ascending: true,
            background_mode: true,
            tray_icon: TrayIcon::Always,
            check_interval: 360,
            auto_update: false,
            notify_updates: true,
            manual_sources: vec![],
            wait_for_charger: true,
            wait_for_unmetered: true,
            allow_removals: true,
            auto_clean: false,
            auto_clean_worktrees: false,
            cleanup: pkgdeck_core::package::CleanupPreferences::default(),
            auto_cleaned_at: 0,
            system_approval: String::new(),
            autostart: false,
            setup_asked: false,
            notification_history: "{}".into(),
            last_background_state: "{}".into(),
            sidebar_width: 224.0,
            details_width: 0.0,
            name_column: 0.0,
            version_column: 0.0,
            window_width: 0.0,
            window_height: 0.0,
            window_maximized: false,
            flatpak_scope_choices: "{}".into(),
            opened_flatpaks_for_system: false,
            search_hint: String::new(),
        }
    }
}

impl Settings {
    /// Takes `native`, the style the desktop matches, when the style is
    /// **Automatic**.
    pub fn follow_desktop(&mut self, native: Style) {
        if self.automatic_style {
            self.style = native;
        }
    }

    /// Whether `style`'s title bar takes the accent. Each style keeps its own
    /// choice, so picking another style doesn't change it.
    pub fn window_bar_tint(&self, style: Style) -> bool {
        self.window_bar_tints
            .get(&style)
            .copied()
            .unwrap_or(style.window_bar_tint_default())
    }

    pub fn set_window_bar_tint(&mut self, style: Style, on: bool) {
        self.window_bar_tints.insert(style, on);
    }

    pub fn found_updates(&self) -> FoundUpdates {
        match (self.auto_update, self.notify_updates) {
            (true, _) => FoundUpdates::Install,
            (false, true) => FoundUpdates::Notify,
            (false, false) => FoundUpdates::Nothing,
        }
    }

    pub fn set_found_updates(&mut self, choice: FoundUpdates) {
        self.auto_update = choice == FoundUpdates::Install;
        self.notify_updates = choice != FoundUpdates::Nothing;
    }

    /// Whether automatic updates install from `source`.
    pub fn installs_automatically(&self, source: &str) -> bool {
        self.auto_update && !self.manual_sources.iter().any(|s| s == source)
    }

    pub fn set_installs_automatically(&mut self, source: &str, on: bool) {
        self.manual_sources.retain(|s| s != source);
        if !on {
            self.manual_sources.push(source.to_owned());
            self.manual_sources.sort();
        }
    }
}

/// The window bar choices by style. A style this version doesn't know, or a
/// choice that isn't on or off, is dropped.
fn window_bar_tints<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<Style, bool>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    let Some(entries) = value.as_object() else {
        return Ok(BTreeMap::new());
    };
    Ok(entries
        .iter()
        .filter_map(|(style, on)| {
            let style = serde_json::from_value(Value::String(style.clone())).ok()?;
            Some((style, on.as_bool()?))
        })
        .collect())
}

/// Where the settings live: `$XDG_CONFIG_HOME/pkgdeck`, else
/// `~/.config/pkgdeck`.
pub fn directory(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    match var("XDG_CONFIG_HOME").filter(|dir| dir.starts_with('/')) {
        Some(dir) => Some(PathBuf::from(dir).join("pkgdeck")),
        None => var("HOME")
            .filter(|home| home.starts_with('/'))
            .map(|home| PathBuf::from(home).join(".config/pkgdeck")),
    }
}

/// The Qt app's keys under `[Browser]` and the fields they fill.
fn from_qt(values: &Map<String, Value>) -> Settings {
    let mut settings = Settings::default();
    let text = |key: &str| match values.get(key)? {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    };
    let flag = |key: &str| text(key).map(|value| matches!(value.as_str(), "true" | "1"));
    let number = |key: &str| text(key).and_then(|value| value.parse::<i32>().ok());
    if let Some(value) = number("appearance") {
        settings.appearance = match value {
            1 => Appearance::Dark,
            2 => Appearance::Light,
            _ => Appearance::System,
        };
    }
    for (key, field) in [
        ("reduceMotion", &mut settings.reduce_motion),
        ("sortAscending", &mut settings.sort_ascending),
        ("backgroundMode", &mut settings.background_mode),
        ("autoUpdate", &mut settings.auto_update),
        ("allowRemovals", &mut settings.allow_removals),
        ("autostart", &mut settings.autostart),
    ] {
        if let Some(value) = flag(key) {
            *field = value;
        }
    }
    for (key, field) in [
        ("sourceList", &mut settings.source_list),
        ("sortColumn", &mut settings.sort_column),
        ("systemApproval", &mut settings.system_approval),
        ("notificationHistory", &mut settings.notification_history),
        ("lastBackgroundState", &mut settings.last_background_state),
        ("flatpakScopeChoices", &mut settings.flatpak_scope_choices),
        ("searchHint", &mut settings.search_hint),
    ] {
        if let Some(value) = text(key) {
            *field = value;
        }
    }
    if let Some(minutes) = number("checkInterval").filter(|minutes| *minutes > 0) {
        settings.check_interval = minutes;
    }
    if let Some(width) = number("sidebarWidth").filter(|width| *width > 0) {
        settings.sidebar_width = width as f32;
    }
    settings
}

/// Qt's INI file: `[Browser]` then `key=value` lines. Text with commas or
/// quotes is written in double quotes with backslash escapes.
fn parse_ini(text: &str) -> Map<String, Value> {
    let mut values = Map::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            section = name.to_owned();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = match section.as_str() {
            "General" => key.trim().to_owned(),
            _ => format!("{section}/{}", key.trim()),
        };
        let Some(key) = key.strip_prefix("Browser/") else {
            continue;
        };
        values.insert(key.to_owned(), Value::String(unquote(value.trim())));
    }
    values
}

fn unquote(value: &str) -> String {
    let Some(inner) = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    else {
        return value.to_owned();
    };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

/// The macOS preferences, `Browser.key` entries, as `plutil` prints them.
#[cfg(any(target_os = "macos", test))]
fn parse_plist_json(text: &str) -> Map<String, Value> {
    let Ok(Value::Object(all)) = serde_json::from_str::<Value>(text) else {
        return Map::new();
    };
    all.into_iter()
        .filter_map(|(key, value)| Some((key.strip_prefix("Browser.")?.to_owned(), value)))
        .collect()
}

/// What the Qt app saved, if anything.
fn legacy(directory: &Path, home: Option<&Path>) -> Option<Settings> {
    let ini = std::fs::read_to_string(directory.join("PkgDeck.conf")).ok();
    if let Some(values) = ini.map(|text| parse_ini(&text)).filter(|v| !v.is_empty()) {
        return Some(from_qt(&values));
    }
    #[cfg(target_os = "macos")]
    return mac_preferences(home?, Path::new("/usr/bin/plutil"));
    // Elsewhere the Qt app kept its settings only in the ini file.
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        None
    }
}

/// The Qt app's preferences on macOS, through `plutil`.
#[cfg(any(target_os = "macos", test))]
fn mac_preferences(home: &Path, plutil: &Path) -> Option<Settings> {
    let plist = home.join("Library/Preferences/io.github.astrovm.PkgDeck.plist");
    let output = std::process::Command::new(plutil)
        .args(["-convert", "json", "-o", "-"])
        .arg(&plist)
        .output()
        .ok()?;
    let values = parse_plist_json(&String::from_utf8_lossy(&output.stdout));
    (!values.is_empty()).then(|| from_qt(&values))
}

/// Reads and saves the settings in one directory.
pub struct Store {
    file: Option<PathBuf>,
    saved: Settings,
}

impl Store {
    /// Where Wait for new releases is kept, next to the settings, so `pkd`
    /// shares it.
    pub fn release_wait_path(&self) -> Option<PathBuf> {
        Some(self.file.as_ref()?.with_file_name("release-wait.json"))
    }

    #[cfg(test)]
    pub fn saved(&self) -> &Settings {
        &self.saved
    }

    /// The settings in `directory`, the Qt app's if there are none yet, or
    /// the defaults. Without a directory nothing is saved.
    pub fn open(directory: Option<PathBuf>, home: Option<&Path>) -> (Self, Settings) {
        let Some(directory) = directory else {
            return (
                Self {
                    file: None,
                    saved: Settings::default(),
                },
                Settings::default(),
            );
        };
        let file = directory.join("window.json");
        let settings = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .or_else(|| legacy(&directory, home))
            .unwrap_or_default();
        (
            Self {
                file: Some(file),
                saved: Settings::default(),
            },
            settings,
        )
    }

    /// Writes `settings` when they changed since the last save. The file is
    /// replaced whole, so a crash halfway leaves the old one.
    pub fn save(&mut self, settings: &Settings) {
        if *settings == self.saved {
            return;
        }
        let Some(file) = &self.file else {
            return;
        };
        let text = serde_json::to_string_pretty(settings).expect("settings are plain data");
        let partial = file.with_extension("json.partial");
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&partial, text))
            .and_then(|()| std::fs::rename(&partial, file));
        if written.is_ok() {
            self.saved = settings.clone();
        }
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
