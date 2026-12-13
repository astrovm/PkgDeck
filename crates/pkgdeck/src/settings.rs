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
    return mac_preferences(home?);
    // Elsewhere the Qt app kept its settings only in the ini file.
    #[cfg(not(target_os = "macos"))]
    {
        let _ = home;
        None
    }
}

/// The Qt app's preferences on macOS, through `plutil`.
#[cfg(target_os = "macos")]
fn mac_preferences(home: &Path) -> Option<Settings> {
    let plist = home.join("Library/Preferences/io.github.astrovm.PkgDeck.plist");
    let output = std::process::Command::new("/usr/bin/plutil")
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
mod tests {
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
        let values =
            parse_plist_json(r#"{"Browser.sourceList": ["apt"], "Browser.autostart": true}"#);
        let settings = from_qt(&values);
        assert_eq!(settings.source_list, "");
        assert!(settings.autostart);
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
}
