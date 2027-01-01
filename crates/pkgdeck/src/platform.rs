//! The desktop around the window: the menu bar or tray icon, notifications
//! and the Dock badge. macOS uses AppKit and User Notifications
//! (`native/macos.m`); Linux uses a StatusNotifierItem and freedesktop
//! notifications over D-Bus. What the person does there arrives as
//! [`Event`]s the window reads each frame.

use crate::ui::theme;
use gpui::Hsla;
use std::cell::Cell;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

/// Something done outside the window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// **Open** in the tray menu, or a click on the tray icon.
    Open,
    /// A left click on the tray icon: show the window, or hide it if shown.
    Toggle,
    /// **Check now** in the tray menu.
    Check,
    /// **Quit** in the tray menu.
    Quit,
    /// A notification was clicked.
    NotificationClicked,
    /// macOS let PkgDeck post its own notifications, or stopped letting it.
    Permission(bool),
}

type Wake = Box<dyn Fn() + Send>;
static EVENTS: Mutex<Option<(mpsc::Sender<Event>, Wake)>> = Mutex::new(None);

pub(crate) fn send(event: Event) {
    if let Ok(guard) = EVENTS.lock() {
        if let Some((sender, wake)) = guard.as_ref() {
            let _ = sender.send(event);
            wake();
        }
    }
}

#[cfg(any(target_os = "macos", test))]
#[allow(unsafe_code)]
mod native {
    use std::ffi::{c_char, c_int, CString};
    #[cfg(target_os = "macos")]
    use std::ffi::{c_uchar, c_ulong};

    #[cfg(target_os = "macos")]
    unsafe extern "C" {
        fn pkgdeck_mac_start(callback: extern "C" fn(c_int));
        fn pkgdeck_mac_bundled() -> c_int;
        fn pkgdeck_mac_reduce_motion() -> c_int;
        fn pkgdeck_mac_request_permission();
        fn pkgdeck_mac_refresh_permission();
        fn pkgdeck_mac_open_notification_settings();
        fn pkgdeck_mac_notify(title: *const c_char, body: *const c_char);
        fn pkgdeck_mac_set_badge(label: *const c_char);
        fn pkgdeck_mac_set_tray(visible: c_int, png: *const c_uchar, length: c_ulong);
        fn pkgdeck_mac_activate();
        fn pkgdeck_mac_pump(seconds: f64);
        fn pkgdeck_mac_tray_titles() -> *mut c_char;
        fn pkgdeck_mac_unify_title_bar(
            view: *mut std::ffi::c_void,
            unified: c_int,
            custom: c_int,
        ) -> c_int;
        fn pkgdeck_mac_fill_window(
            view: *mut std::ffi::c_void,
            fill: c_int,
            r: c_uchar,
            g: c_uchar,
            b: c_uchar,
        );
    }
    unsafe extern "C" {
        fn free(pointer: *mut std::ffi::c_void);
    }
    // Run the same callback and return-value conversions on the Linux
    // mutation runner. Only the calls that would enter AppKit are fixtures.
    #[cfg(not(target_os = "macos"))]
    use fixture::*;
    #[cfg(test)]
    #[cfg(not(target_os = "macos"))]
    mod fixture {
        use super::{c_char, c_int};

        thread_local! {
            pub(super) static BUNDLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }

        pub(super) unsafe fn pkgdeck_mac_bundled() -> c_int {
            BUNDLED.get().into()
        }
        pub(super) unsafe fn pkgdeck_mac_reduce_motion() -> c_int {
            0
        }
        pub(super) unsafe fn pkgdeck_mac_tray_titles() -> *mut c_char {
            unsafe extern "C" {
                fn strdup(text: *const c_char) -> *mut c_char;
            }
            if BUNDLED.get() {
                // Like the native bridge, hand over a copy owned by free().
                unsafe { strdup(c"Open\nCheck now\nQuit".as_ptr()) }
            } else {
                std::ptr::null_mut()
            }
        }
        pub(super) unsafe fn pkgdeck_mac_unify_title_bar(
            _view: *mut std::ffi::c_void,
            unified: c_int,
            custom: c_int,
        ) -> c_int {
            // Return success for a unified, system-drawn title.
            i32::from(unified == 1 && custom == 0)
        }
    }

    extern "C" fn event(code: c_int) {
        use super::Event::*;
        let event = match code {
            1 => Open,
            2 => Check,
            3 => Quit,
            4 => NotificationClicked,
            5 => Permission(true),
            6 => Permission(false),
            _ => return,
        };
        #[cfg(test)]
        if CAPTURED_EVENTS
            .with_borrow(|sink| sink.as_ref().map(|sink| sink.send(event)))
            .is_some()
        {
            return;
        }
        super::send(event);
    }

    // A test can exercise this exact callback without starting AppKit or
    // publishing to the sender owned by another test's application.
    #[cfg(test)]
    thread_local! {
        static CAPTURED_EVENTS: std::cell::RefCell<Option<std::sync::mpsc::Sender<super::Event>>> = const { std::cell::RefCell::new(None) };
    }

    fn text(value: &str) -> CString {
        CString::new(value.replace('\0', "")).unwrap_or_default()
    }
    #[cfg(target_os = "macos")]
    pub fn start() {
        unsafe { pkgdeck_mac_start(event) }
    }
    pub fn bundled() -> bool {
        unsafe { pkgdeck_mac_bundled() != 0 }
    }
    pub fn reduce_motion() -> bool {
        unsafe { pkgdeck_mac_reduce_motion() != 0 }
    }
    #[cfg(target_os = "macos")]
    pub fn request_permission() {
        unsafe { pkgdeck_mac_request_permission() }
    }
    #[cfg(target_os = "macos")]
    pub fn refresh_permission() {
        unsafe { pkgdeck_mac_refresh_permission() }
    }
    #[cfg(target_os = "macos")]
    pub fn open_notification_settings() {
        unsafe { pkgdeck_mac_open_notification_settings() }
    }
    #[cfg(target_os = "macos")]
    pub fn notify(title: &str, body: &str) {
        let (title, body) = (text(title), text(body));
        unsafe { pkgdeck_mac_notify(title.as_ptr(), body.as_ptr()) }
    }
    #[cfg(target_os = "macos")]
    pub fn set_badge(label: &str) {
        let label = text(label);
        unsafe { pkgdeck_mac_set_badge(label.as_ptr()) }
    }
    #[cfg(target_os = "macos")]
    pub fn set_tray(visible: bool, png: &[u8]) {
        unsafe { pkgdeck_mac_set_tray(visible.into(), png.as_ptr(), png.len() as c_ulong) }
    }
    #[cfg(target_os = "macos")]
    pub fn activate() {
        unsafe { pkgdeck_mac_activate() }
    }
    #[cfg(target_os = "macos")]
    pub fn pump(seconds: f64) {
        unsafe { pkgdeck_mac_pump(seconds) }
    }
    #[cfg(target_os = "macos")]
    pub fn fill_window(view: std::ptr::NonNull<std::ffi::c_void>, fill: Option<[u8; 3]>) {
        let [r, g, b] = fill.unwrap_or_default();
        unsafe { pkgdeck_mac_fill_window(view.as_ptr(), fill.is_some().into(), r, g, b) }
    }
    /// `view` must be the window's live `NSView`, on the main thread.
    pub fn unify_title_bar(
        view: std::ptr::NonNull<std::ffi::c_void>,
        unified: bool,
        custom: bool,
    ) -> bool {
        unsafe { pkgdeck_mac_unify_title_bar(view.as_ptr(), unified.into(), custom.into()) != 0 }
    }
    pub fn tray_titles() -> Vec<String> {
        unsafe {
            let raw = pkgdeck_mac_tray_titles();
            if raw.is_null() {
                return vec![];
            }
            let text = std::ffi::CStr::from_ptr(raw).to_string_lossy().into_owned();
            free(raw.cast());
            text.lines().map(str::to_owned).collect()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::super::{Event, Platform};

        #[test]
        fn each_code_from_appkit_becomes_its_event() {
            use Event::*;
            let codes = [
                (1, Open),
                (2, Check),
                (3, Quit),
                (4, NotificationClicked),
                (5, Permission(true)),
                (6, Permission(false)),
            ];
            use std::sync::mpsc::{channel, TryRecvError};
            struct Capture;
            impl Drop for Capture {
                fn drop(&mut self) {
                    super::CAPTURED_EVENTS.with_borrow_mut(|slot| *slot = None);
                }
            }
            let (sender, received) = channel();
            super::CAPTURED_EVENTS.with_borrow_mut(|slot| *slot = Some(sender));
            let _capture = Capture;
            for (code, expected) in codes {
                super::event(code);
                assert_eq!(received.try_recv(), Ok(expected), "AppKit code {code}");
                assert_eq!(
                    received.try_recv(),
                    Err(TryRecvError::Empty),
                    "extra event for {code}"
                );
            }
            for unknown in [-1, 0, 7] {
                super::event(unknown);
                assert_eq!(
                    received.try_recv(),
                    Err(TryRecvError::Empty),
                    "unknown AppKit code {unknown}"
                );
            }
        }

        #[test]
        fn text_for_appkit_drops_nul_bytes() {
            assert_eq!(super::text("a\0b").as_bytes(), b"ab");
        }

        #[test]
        fn a_test_binary_is_no_app_bundle_and_has_no_menu_bar_icon() {
            assert!(!super::bundled());
            assert!(super::tray_titles().is_empty());
            let platform = Platform::start(|| {});
            assert!(!platform.mac_permission_needed());
            assert!(!platform.permission_needed());
            #[cfg(target_os = "macos")]
            assert!(!platform.notifications_available());
        }

        #[cfg(not(target_os = "macos"))]
        #[test]
        fn a_bundled_app_reads_the_menu_and_receives_permission_changes() {
            if !super::super::private_events(
                "platform::native::tests::a_bundled_app_reads_the_menu_and_receives_permission_changes",
            ) {
                return;
            }
            let mut platform = Platform::start(|| {});
            super::fixture::BUNDLED.set(true);
            assert_eq!(super::tray_titles(), ["Open", "Check now", "Quit"]);
            assert!(platform.mac_permission_needed());
            super::event(5);
            assert_eq!(platform.events(), [Event::Permission(true)]);
            assert!(!platform.mac_permission_needed());
            super::event(6);
            assert_eq!(platform.events(), [Event::Permission(false)]);
            assert!(platform.mac_permission_needed());
        }

        #[cfg(not(target_os = "macos"))]
        #[test]
        fn the_title_bar_reports_the_native_result() {
            // The fixture never dereferences the view.
            let view = std::ptr::NonNull::from(&mut 0_u8).cast();
            assert!(super::unify_title_bar(view, true, false));
            assert!(!super::unify_title_bar(view, false, false));
            assert!(!super::unify_title_bar(view, true, true));
            assert!(!super::reduce_motion());
        }

        #[cfg(target_os = "macos")]
        #[test]
        fn reduce_motion_is_the_accessibility_setting() {
            let output = std::process::Command::new("/usr/bin/defaults")
                .args(["read", "com.apple.universalaccess", "reduceMotion"])
                .output()
                .expect("defaults runs");
            let set = String::from_utf8_lossy(&output.stdout).trim() == "1";
            assert_eq!(super::reduce_motion(), set);
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{send, Event, EVENTS};
    use futures_util::{stream, Stream, StreamExt};
    use ksni::blocking::TrayMethods;
    use std::collections::HashMap;
    use std::num::NonZeroUsize;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Once;
    use zbus::message::{Message, Type};
    use zbus::wire::{OwnedVariant, Variant};
    use zbus::{Connection, MatchRule, MessageStream};

    pub struct Tray {
        pub icon: Vec<ksni::Icon>,
        /// Whether the desktop's installed icon looks the same: the
        /// logo's own blue.
        pub named: bool,
    }
    impl ksni::Tray for Tray {
        fn id(&self) -> String {
            "io.github.astrovm.PkgDeck".into()
        }
        fn title(&self) -> String {
            "PkgDeck".into()
        }
        fn icon_name(&self) -> String {
            // Desktops prefer a named icon, so another accent sends none.
            if self.named {
                "io.github.astrovm.PkgDeck".into()
            } else {
                String::new()
            }
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icon.clone()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "PkgDeck".into(),
                ..Default::default()
            }
        }
        fn activate(&mut self, _x: i32, _y: i32, _xdg_token: Option<String>) {
            send(Event::Toggle);
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::StandardItem;
            [
                ("Open", Event::Open),
                ("Check now", Event::Check),
                ("Quit", Event::Quit),
            ]
            .into_iter()
            .map(|(label, event)| {
                StandardItem {
                    label: label.into(),
                    activate: Box::new(move |_, _| send(event)),
                    ..Default::default()
                }
                .into()
            })
            .collect()
        }
    }
    pub type Handle = ksni::blocking::Handle<Tray>;

    const PORTAL: &str = "org.freedesktop.portal.Desktop";

    /// What the desktop's settings portal last said about movement.
    static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);

    pub fn reduce_motion() -> bool {
        REDUCE_MOTION.load(Ordering::Relaxed)
    }

    /// Draws another frame, which reads the movement setting again.
    fn wake_window() {
        if let Ok(guard) = EVENTS.lock() {
            if let Some((_, wake)) = guard.as_ref() {
                wake();
            }
        }
    }

    /// Remembers what the portal said, and wakes the window when it's new.
    pub(super) fn publish_motion(reduced: bool) {
        if REDUCE_MOTION.swap(reduced, Ordering::Relaxed) != reduced {
            wake_window();
        }
    }

    /// Follows the desktop's movement setting, off the window's thread: the
    /// portal can take a while to start. Only a lost bus brings it back here.
    pub fn watch_motion() {
        static STARTED: Once = Once::new();
        STARTED.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("pkgdeck-motion".into())
                .spawn(|| loop {
                    if let Ok(connection) = zbus::block_on(Connection::session()) {
                        zbus::block_on(follow_motion(&connection, &publish_motion));
                    }
                    std::thread::sleep(super::MOTION_RECONNECT);
                });
        });
    }

    /// Reads the setting once, then again only when the portal says it
    /// changed or a new portal starts. Ends when the connection does, or
    /// right after that read if the bus won't send signals, so the caller's
    /// next try is what keeps the setting up to date.
    pub(super) async fn follow_motion(connection: &Connection, publish: &dyn Fn(bool)) {
        // Listen first, so a change during the read isn't missed.
        let signals = portal_signals(connection).await;
        if let Some(reduced) = read_motion(connection).await {
            publish(reduced);
        }
        let Ok(signals) = signals else { return };
        let mut signals = std::pin::pin!(signals);
        while let Some(message) = signals.next().await {
            if !message.is_ok_and(|message| asks_for_a_read(&message)) {
                continue;
            }
            if let Some(reduced) = read_motion(connection).await {
                publish(reduced);
            }
        }
    }

    async fn portal_signals(
        connection: &Connection,
    ) -> zbus::Result<impl Stream<Item = zbus::Result<Message>>> {
        let changes = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.portal.Settings")
            .member("SettingChanged")
            .build()?;
        let owners = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg(0, PORTAL)
            .build()?;
        let queue = NonZeroUsize::new(16);
        Ok(stream::select(
            MessageStream::for_match_rule(changes, connection, queue).await?,
            MessageStream::for_match_rule(owners, connection, queue).await?,
        ))
    }

    /// Whether a signal could change the answer. A change to any key reads
    /// them all: KDE's animation speed only signals `reduced-motion`, so the
    /// value it carries can't be trusted to keep the others right.
    fn asks_for_a_read(message: &Message) -> bool {
        let header = message.header();
        let body = message.body();
        match header.member().map(|member| member.as_str()) {
            Some("SettingChanged") => body
                .deserialize::<(String, String, OwnedVariant)>()
                .is_ok_and(|(namespace, key, _)| {
                    super::MOTION_KEYS.contains(&(namespace.as_str(), key.as_str()))
                }),
            // An empty owner means the portal went away.
            Some("NameOwnerChanged") => body
                .deserialize::<(String, String, String)>()
                .is_ok_and(|(_, _, owner)| !owner.is_empty()),
            _ => false,
        }
    }

    /// Whether the portal asks to keep movement down, or `None` when it
    /// can't say. `ReadAll` takes one call for every key, and a namespace the
    /// desktop doesn't know is just missing, where `ReadOne` makes KDE's
    /// portal log a complaint.
    async fn read_motion(connection: &Connection) -> Option<bool> {
        let namespaces = super::MOTION_KEYS.map(|(namespace, _)| namespace);
        let reply = connection
            .call_method(
                Some(PORTAL),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Settings"),
                "ReadAll",
                &(namespaces.as_slice(),),
            )
            .await
            .ok()?;
        let body = reply.body();
        let mut values: HashMap<String, HashMap<String, OwnedVariant>> = body.deserialize().ok()?;
        Some(super::MOTION_KEYS.iter().any(|&(namespace, key)| {
            values
                .get_mut(namespace)
                .and_then(|keys| keys.remove(key))
                .and_then(|value| setting(value.into()))
                .and_then(|value| super::reduces_motion(key, &value))
                .unwrap_or(false)
        }))
    }

    /// A portal value as a [`super::Setting`], unwrapped however deep.
    pub(super) fn setting(mut value: Variant) -> Option<super::Setting> {
        while let Variant::Variant(inner) = value {
            value = *inner;
        }
        use super::Setting::*;
        Some(match value {
            Variant::Bool(on) => Flag(on),
            Variant::U8(n) => Number(n.into()),
            Variant::I32(n) => Number(n.into()),
            Variant::U32(n) => Number(n.into()),
            Variant::F64(n) => Number(n),
            Variant::Str(text) => Text(text.to_string()),
            _ => return None,
        })
    }

    pub fn spawn(icon: Vec<ksni::Icon>, named: bool) -> Option<Handle> {
        // Flatpak won't let the app own a StatusNotifierItem name, so the
        // icon registers under its connection's own name there instead.
        let sandboxed = std::path::Path::new("/.flatpak-info").exists();
        Tray { icon, named }
            .disable_dbus_name(sandboxed)
            .spawn()
            .map_err(|e| eprintln!("pkgdeck: tray icon unavailable: {e}"))
            .ok()
    }
    pub fn notify(title: &str, body: &str) {
        let (title, body) = (title.to_owned(), body.to_owned());
        std::thread::spawn(move || {
            let shown = notify_rust::Notification::new()
                .appname("PkgDeck")
                .summary(&title)
                .body(&body)
                .icon("io.github.astrovm.PkgDeck")
                .action("default", "Open")
                .timeout(notify_rust::Timeout::Milliseconds(8000))
                .show();
            if let Ok(handle) = shown {
                handle.wait_for_action(|action| {
                    if action == "default" {
                        send(Event::NotificationClicked);
                    }
                });
            }
        });
    }
}

/// How often the desktop's reduce-motion setting is read again, where
/// nothing says when it changes.
#[cfg(any(test, not(target_os = "linux")))]
const MOTION_REFRESH: Duration = Duration::from_secs(5);

/// How long to wait before connecting to the session bus again after losing
/// it, or reading again if the bus won't send signals.
#[cfg(target_os = "linux")]
const MOTION_RECONNECT: Duration = Duration::from_secs(30);

/// Desktop portal settings that can ask apps to keep movement down: the
/// standard one, GNOME's and KDE's.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MOTION_KEYS: [(&str, &str); 3] = [
    ("org.freedesktop.appearance", "reduced-motion"),
    ("org.gnome.desktop.interface", "enable-animations"),
    ("org.kde.kdeglobals.KDE", "AnimationDurationFactor"),
];

/// A desktop setting's value, as the portal sends it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
enum Setting {
    Flag(bool),
    Number(f64),
    Text(String),
}

/// Whether one of [`MOTION_KEYS`] asks to keep movement down, or `None`
/// when its value makes no sense.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn reduces_motion(key: &str, value: &Setting) -> Option<bool> {
    use Setting::*;
    match (key, value) {
        // 0 has no preference, 1 asks for less.
        ("reduced-motion", Number(n)) => Some(*n == 1.0),
        ("enable-animations", Flag(on)) => Some(!on),
        // KDE scales every animation; 0 turns them off.
        ("AnimationDurationFactor", Number(n)) => Some(*n <= 0.0),
        ("AnimationDurationFactor", Text(text)) => {
            text.trim().parse::<f64>().ok().map(|n| n <= 0.0)
        }
        _ => None,
    }
}

/// The notification environment and recorded native actions in a window test.
#[cfg(test)]
pub(crate) struct NotificationFixture {
    pub tray: bool,
    pub available: bool,
    pub needs_permission: bool,
    pub requests: std::cell::Cell<usize>,
    pub settings_opened: std::cell::Cell<usize>,
}

/// The tray, notifications and badge, and the events they send.
pub struct Platform {
    events: mpsc::Receiver<Event>,
    tray_visible: bool,
    #[cfg(target_os = "linux")]
    tray: Option<linux::Handle>,
    /// The accent the Dock and tray icons are drawn in.
    icon: Hsla,
    /// macOS lets PkgDeck post its own notifications.
    authorized: bool,
    #[cfg(test)]
    pub(crate) notification_fixture: Option<NotificationFixture>,
    /// Notifications kept instead of shown, for tests.
    recorded: Option<std::cell::RefCell<Vec<(String, String)>>>,
    /// Links kept instead of opened, for tests.
    opened: Option<std::cell::RefCell<Vec<String>>>,
    /// Whether the desktop asks to keep movement down, and when it was
    /// read.
    motion: Cell<Option<(Instant, bool)>>,
    /// Reads the desktop's setting; off until
    /// [`Self::follow_system_motion`], so tests don't depend on it.
    follows_motion: bool,
}

/// The logo as the menu bar wants it: black on clear, at twice 18 points.
#[cfg(target_os = "macos")]
const TEMPLATE_ICON: &[u8] = include_bytes!("../assets/logo-template.png");
/// The logo's own blue, which the installed icons are drawn in.
fn blue() -> Hsla {
    theme::logo_tint(crate::settings::Accent::Blue, None)
}

/// Whether the tray can send the installed icon's name instead of pixels:
/// only while it is drawn in the logo's own blue.
#[cfg(target_os = "linux")]
fn named_icon(hue: Hsla) -> bool {
    hue == blue()
}

impl Platform {
    /// Starts listening; `wake` brings the window back to read events.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (sender, events) = mpsc::channel();
        if let Ok(mut guard) = EVENTS.lock() {
            *guard = Some((sender, Box::new(wake)));
        }
        #[cfg(target_os = "macos")]
        native::start();
        Self {
            events,
            tray_visible: false,
            #[cfg(target_os = "linux")]
            tray: None,
            icon: blue(),
            authorized: false,
            #[cfg(test)]
            notification_fixture: None,
            recorded: None,
            opened: None,
            motion: Cell::new(None),
            follows_motion: false,
        }
    }

    /// Follows the desktop's reduce-motion setting from now on.
    pub fn follow_system_motion(&mut self) {
        self.follows_motion = true;
        #[cfg(target_os = "linux")]
        linux::watch_motion();
    }

    /// Acts as if the desktop asked to keep movement down, or not.
    #[doc(hidden)]
    pub fn set_system_motion(&mut self, reduced: bool) {
        self.follows_motion = false;
        self.motion.set(Some((Instant::now(), reduced)));
    }

    /// Whether the desktop asks apps to keep movement down. It can change
    /// while PkgDeck runs: Linux hears about it, and elsewhere it's read
    /// again every few seconds.
    pub fn reduce_motion(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.follows_motion {
            return linux::reduce_motion();
        }
        #[cfg(target_os = "macos")]
        self.refresh_motion(native::reduce_motion);
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        self.refresh_motion(|| false);
        self.motion.get().is_some_and(|(_, reduced)| reduced)
    }

    #[cfg(any(test, not(target_os = "linux")))]
    fn refresh_motion(&self, read_setting: impl FnOnce() -> bool) {
        if self.follows_motion
            && self
                .motion
                .get()
                .is_none_or(|(read, _)| read.elapsed() >= MOTION_REFRESH)
        {
            let reduced = read_setting();
            self.motion.set(Some((Instant::now(), reduced)));
        }
    }

    /// Keeps notifications instead of showing them, and says they work.
    #[doc(hidden)]
    pub fn record_notifications(&mut self) {
        self.recorded = Some(Default::default());
    }

    /// What was kept by [`Self::record_notifications`].
    #[doc(hidden)]
    pub fn recorded(&self) -> Vec<(String, String)> {
        self.recorded
            .as_ref()
            .map(|r| r.borrow().clone())
            .unwrap_or_default()
    }

    /// Keeps links instead of opening them.
    #[doc(hidden)]
    pub fn record_links(&mut self) {
        self.opened = Some(Default::default());
    }

    /// What was kept by [`Self::record_links`].
    #[doc(hidden)]
    pub fn opened(&self) -> Vec<String> {
        self.opened
            .as_ref()
            .map(|r| r.borrow().clone())
            .unwrap_or_default()
    }

    /// Opens a web link in the browser, or a `file://` folder in the file
    /// manager.
    pub fn open(&self, url: &str) {
        if let Some(opened) = &self.opened {
            opened.borrow_mut().push(url.into());
            return;
        }
        open_url(url);
    }

    /// What happened since the last call. The window's own loop delivers
    /// the menu bar icon's clicks, so this never runs the native loop:
    /// AppKit can't be re-entered while it hands the window an event.
    pub fn events(&mut self) -> Vec<Event> {
        self.take(None)
    }

    /// Like [`Self::events`], but waits up to `timeout` for the first one.
    /// With no window open, this is what keeps the tray answering.
    pub fn wait(&mut self, timeout: std::time::Duration) -> Vec<Event> {
        #[cfg(target_os = "macos")]
        native::pump(timeout.as_secs_f64());
        #[cfg(not(target_os = "macos"))]
        let first = self.events.recv_timeout(timeout).ok();
        #[cfg(target_os = "macos")]
        let first = None;
        self.take(first)
    }

    fn take(&mut self, first: Option<Event>) -> Vec<Event> {
        let events: Vec<Event> = first.into_iter().chain(self.events.try_iter()).collect();
        for event in &events {
            if let Event::Permission(allowed) = event {
                self.authorized = *allowed;
            }
        }
        events
    }

    /// Whether this desktop can show a menu bar or tray icon.
    pub fn tray_available(&self) -> bool {
        #[cfg(test)]
        if let Some(fixture) = &self.notification_fixture {
            return fixture.tray;
        }
        cfg!(any(target_os = "macos", target_os = "linux"))
    }

    /// Whether notifications can be shown at all.
    pub fn notifications_available(&self) -> bool {
        #[cfg(test)]
        if let Some(fixture) = &self.notification_fixture {
            return fixture.available;
        }
        if self.recorded.is_some() {
            return true;
        }
        #[cfg(target_os = "macos")]
        return native::bundled();
        #[cfg(not(target_os = "macos"))]
        return cfg!(target_os = "linux");
    }

    /// macOS needs the person to allow PkgDeck's own notifications.
    pub fn permission_needed(&self) -> bool {
        #[cfg(test)]
        if let Some(fixture) = &self.notification_fixture {
            return fixture.needs_permission;
        }
        #[cfg(target_os = "macos")]
        return self.mac_permission_needed();
        #[cfg(not(target_os = "macos"))]
        return false;
    }

    #[cfg(any(test, target_os = "macos"))]
    fn mac_permission_needed(&self) -> bool {
        native::bundled() && !self.authorized
    }

    pub fn request_permission(&self) {
        #[cfg(test)]
        if let Some(fixture) = &self.notification_fixture {
            fixture.requests.set(fixture.requests.get() + 1);
            #[cfg(target_os = "macos")]
            return;
        }
        #[cfg(target_os = "macos")]
        native::request_permission();
    }

    /// Reads the permission again; it can change in System Settings.
    pub fn refresh_permission(&self) {
        #[cfg(target_os = "macos")]
        native::refresh_permission();
    }

    pub fn open_notification_settings(&self) {
        #[cfg(test)]
        if let Some(fixture) = &self.notification_fixture {
            fixture
                .settings_opened
                .set(fixture.settings_opened.get() + 1);
            #[cfg(target_os = "macos")]
            return;
        }
        #[cfg(target_os = "macos")]
        native::open_notification_settings();
    }

    pub fn set_tray(&mut self, visible: bool) {
        if visible == self.tray_visible {
            return;
        }
        self.tray_visible = visible;
        #[cfg(target_os = "macos")]
        native::set_tray(visible, TEMPLATE_ICON);
        #[cfg(target_os = "linux")]
        {
            if visible {
                self.tray = linux::spawn(tray_icon(self.icon), named_icon(self.icon));
            } else if let Some(tray) = self.tray.take() {
                tray.shutdown().wait();
            }
        }
    }

    pub fn notify(&self, title: &str, body: &str) {
        if let Some(recorded) = &self.recorded {
            recorded.borrow_mut().push((title.into(), body.into()));
            return;
        }
        #[cfg(target_os = "macos")]
        native::notify(title, body);
        #[cfg(target_os = "linux")]
        linux::notify(title, body);
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = (title, body);
    }

    /// Text such as an update count on the Dock icon; "" clears it.
    pub fn set_badge(&self, label: &str) {
        #[cfg(target_os = "macos")]
        native::set_badge(label);
        #[cfg(not(target_os = "macos"))]
        let _ = label;
    }

    /// Bring the app forward after showing its window from the tray.
    pub fn activate(&self) {
        #[cfg(target_os = "macos")]
        native::activate();
    }

    /// The tray menu's items, for the startup check.
    pub fn tray_titles(&self) -> Vec<String> {
        if !self.tray_visible {
            return vec![];
        }
        #[cfg(target_os = "macos")]
        return native::tray_titles();
        #[cfg(not(target_os = "macos"))]
        return vec!["Open".into(), "Check now".into(), "Quit".into()];
    }

    /// The accent the tray icon is drawn in.
    pub fn icon(&self) -> Hsla {
        self.icon
    }

    /// Draws the Linux tray icon in the accent. macOS keeps the bundle's
    /// Dock icon and the system's black or white menu bar template.
    pub fn set_icon(&mut self, hue: Hsla) {
        if hue == self.icon {
            return;
        }
        self.icon = hue;
        #[cfg(target_os = "linux")]
        if let Some(tray) = &self.tray {
            let (icon, named) = (tray_icon(hue), named_icon(hue));
            tray.update(move |tray| {
                tray.icon = icon;
                tray.named = named;
            });
        }
    }
}

/// Hands `url` to the desktop: `open` on a Mac, `xdg-open` elsewhere,
/// which goes through the desktop portal inside Flatpak.
fn open_url(url: &str) {
    use std::process::{Command, Stdio};
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/open");
    #[cfg(not(target_os = "macos"))]
    let mut command = Command::new("xdg-open");
    command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // An AppImage or Snap puts its own libraries first, and the browser
    // it would start can't run with them.
    if let (Some(paths), Some(appdir)) = (
        std::env::var_os("LD_LIBRARY_PATH"),
        std::env::var_os("APPDIR"),
    ) {
        match host_libraries(&paths, std::path::Path::new(&appdir)) {
            Some(kept) => command.env("LD_LIBRARY_PATH", kept),
            None => command.env_remove("LD_LIBRARY_PATH"),
        };
    }
    match command.spawn() {
        // Waited for off the window's thread, so it leaves no zombie.
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(error) => eprintln!("pkgdeck: cannot open {url}: {error}"),
    }
}

/// `LD_LIBRARY_PATH` without the folders inside `appdir`, or `None` when
/// nothing is left.
fn host_libraries(paths: &std::ffi::OsStr, appdir: &std::path::Path) -> Option<std::ffi::OsString> {
    let kept: Vec<_> = std::env::split_paths(paths)
        .filter(|path| !path.as_os_str().is_empty() && !path.starts_with(appdir))
        .collect();
    if kept.is_empty() {
        return None;
    }
    std::env::join_paths(kept).ok()
}

/// The colour logo as the StatusNotifierItem wants it: ARGB, big-endian.
#[cfg(target_os = "linux")]
fn tray_icon(hue: Hsla) -> Vec<ksni::Icon> {
    const SIZE: u32 = 64;
    let rgba = theme::logo_rgba(hue, SIZE);
    let data = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, a]| [*a, *r, *g, *b])
        .collect();
    vec![ksni::Icon {
        width: SIZE as i32,
        height: SIZE as i32,
        data,
    }]
}

#[cfg(target_os = "macos")]
pub(crate) use native::{fill_window, unify_title_bar};

/// Finds out whether the desktop can blur, once, off the caller's thread,
/// and wakes the window when it knows.
pub fn probe_blur() {
    use crate::backdrop;
    static PROBE: std::sync::Once = std::sync::Once::new();
    PROBE.call_once(|| {
        if !backdrop::probe_needed() {
            return;
        }
        std::thread::spawn(move || {
            backdrop::blur_known(blur_wanted(std::env::var_os("PKGDECK_NO_BLUR"), || {
                desktop_blurs(std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref())
            }));
        });
    });
}

/// Whether to blur: never with PKGDECK_NO_BLUR set, for desktops whose
/// blur misbehaves; otherwise when the desktop `blurs`, which is asked only
/// then.
fn blur_wanted(no_blur: Option<std::ffi::OsString>, blurs: impl FnOnce() -> bool) -> bool {
    no_blur.is_none() && blurs()
}

#[cfg(target_os = "macos")]
fn desktop_blurs(_desktop: Option<&str>) -> bool {
    true
}

#[cfg(target_os = "linux")]
fn desktop_blurs(desktop: Option<&str>) -> bool {
    crate::backdrop::blurs_on(desktop, kwin_blur_loaded)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn desktop_blurs(_desktop: Option<&str>) -> bool {
    false
}

/// Asks KWin whether its blur effect is on.
#[cfg(target_os = "linux")]
fn kwin_blur_loaded() -> Option<bool> {
    let connection = zbus::block_on(zbus::Connection::session()).ok()?;
    let reply = zbus::block_on(connection.call_method(
        Some("org.kde.KWin"),
        "/Effects",
        Some("org.kde.kwin.Effects"),
        "isEffectLoaded",
        &("blur",),
    ))
    .ok()?;
    reply.body().deserialize::<bool>().ok()
}

/// Update the X11 icon and request or remove background blur.
/// KWin reads this property; an empty region means the whole window, as
/// GPUI asks on Wayland and macOS. The few pixels outside the rounded
/// top corners blur too, too small to notice; content covers the rest.
/// One thread does the asking, so quick toggles land in order.
#[cfg(target_os = "linux")]
pub fn set_x11_appearance(window: u32, blur: bool, hue: Hsla) {
    use std::sync::mpsc::{channel, Sender};
    type Appearance = (u32, bool, Hsla);
    static ASK: Mutex<Option<Sender<Appearance>>> = Mutex::new(None);
    let Ok(mut ask) = ASK.lock() else {
        return;
    };
    let sender = ask.get_or_insert_with(|| {
        let (sender, asks) = channel();
        std::thread::spawn(move || {
            let mut connection = None;
            for (window, blur, hue) in asks {
                if connection.is_none() {
                    connection = x11rb::connect(None).ok().map(|(connection, _)| connection);
                }
                if let Some(connection) = &connection {
                    set_blur_region(connection, window, blur);
                    set_window_icon(connection, window, hue);
                    let _ = x11rb::connection::Connection::flush(connection);
                }
            }
        });
        sender
    });
    let _ = sender.send((window, blur, hue));
}

#[cfg(target_os = "linux")]
fn set_blur_region(connection: &impl x11rb::connection::Connection, window: u32, blur: bool) {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
    use x11rb::wrapper::ConnectionExt as _;
    let Ok(atom) = connection
        .intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
        .map_err(drop)
        .and_then(|cookie| cookie.reply().map_err(drop))
    else {
        return;
    };
    let _ = if blur {
        connection
            .change_property32(
                PropMode::REPLACE,
                window,
                atom.atom,
                AtomEnum::CARDINAL,
                &[],
            )
            .map(drop)
    } else {
        connection.delete_property(window, atom.atom).map(drop)
    };
}

/// GPUI installs the initial icon. X11 uses a CARDINAL array with two
/// dimensions followed by one ARGB value per pixel for later updates.
#[cfg(target_os = "linux")]
fn set_window_icon(connection: &impl x11rb::connection::Connection, window: u32, hue: Hsla) {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
    use x11rb::wrapper::ConnectionExt as _;
    let Ok(atom) = connection
        .intern_atom(false, b"_NET_WM_ICON")
        .map_err(drop)
        .and_then(|cookie| cookie.reply().map_err(drop))
    else {
        return;
    };
    let mut data = vec![64, 64];
    data.extend(
        theme::logo_rgba(hue, 64)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|rgba| u32::from_be_bytes([rgba[3], rgba[0], rgba[1], rgba[2]])),
    );
    let _ = connection.change_property32(
        PropMode::REPLACE,
        window,
        atom.atom,
        AtomEnum::CARDINAL,
        &data,
    );
}

/// Starts the one wallpaper load. Tests mark it done, so they never read
/// the desktop's real wallpaper.
pub(crate) static WALLPAPER_LOAD: std::sync::Once = std::sync::Once::new();

/// The wallpaper's copy once loaded, if allowed. The first call starts
/// loading it off the caller's thread, from the cache when an earlier run
/// made it, and wakes the window when it's ready.
pub fn wallpaper() -> Option<std::sync::Arc<crate::backdrop::Wallpaper>> {
    use crate::backdrop;
    let cache = backdrop::wallpaper_cache()?;
    WALLPAPER_LOAD.call_once(|| {
        std::thread::spawn(move || {
            let home = std::env::var("HOME").ok().map(std::path::PathBuf::from);
            let Some(path) = home
                .as_deref()
                .and_then(wallpaper_setting)
                .and_then(|setting| backdrop::wallpaper_file(&setting))
            else {
                return;
            };
            if let Some(copy) = backdrop::load_wallpaper(&path, cache.as_deref()) {
                backdrop::wallpaper_loaded(copy);
            }
        });
    });
    backdrop::current_wallpaper()
}

/// The wallpaper the desktop names: Plasma's for the first screen, else
/// GNOME's.
fn wallpaper_setting(home: &std::path::Path) -> Option<String> {
    let plasma =
        std::fs::read_to_string(home.join(".config/plasma-org.kde.plasma.desktop-appletsrc"))
            .ok()
            .and_then(|text| crate::backdrop::plasma_wallpaper(&text));
    plasma.or_else(|| {
        let out = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.background", "picture-uri"])
            .output()
            .ok()?;
        Some(
            String::from_utf8_lossy(&out.stdout)
                .trim()
                .trim_matches('\'')
                .to_owned(),
        )
    })
}

// A broken event loop can keep waiting after it should have opened a
// window or quit. Bound the whole private process on the Linux runner,
// including cases where the loop never gets back to the test.
#[cfg(test)]
pub(crate) fn event_test_process() -> std::process::Command {
    let executable = std::env::current_exe().expect("test executable");
    #[cfg(target_os = "linux")]
    {
        let mut command = std::process::Command::new("timeout");
        command.args(["--kill-after=2s", "20s"]).arg(executable);
        command
    }
    #[cfg(not(target_os = "linux"))]
    std::process::Command::new(executable)
}

// The process has a single destination for desktop events. Give each test
// that sends a real event a private process so it cannot quit another app.
#[cfg(test)]
pub(crate) fn private_events(test: &str) -> bool {
    const CHILD: &str = "PKGDECK_PRIVATE_EVENTS";
    if std::env::var(CHILD).as_deref() == Ok(test) {
        return true;
    }
    let output = event_test_process()
        .args(["--exact", test, "--nocapture", "--format=pretty"])
        .env(CHILD, test)
        .output()
        .expect("run with a private desktop event queue");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "{test} exited with {}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains(test),
        "the child did not run {test}: {stdout}"
    );
    false
}

#[cfg(test)]
#[path = "platform_tests.rs"]
mod tests;
