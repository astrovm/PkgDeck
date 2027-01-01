#[test]
fn plasma_names_the_wallpaper_first() {
    let home = std::env::temp_dir().join(format!("pkgdeck-plasma-{}", std::process::id()));
    let config = home.join(".config");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("plasma-org.kde.plasma.desktop-appletsrc"),
        "[Containments][3][Wallpaper][org.kde.image][General]\nImage=/w/only.png\n",
    )
    .unwrap();
    assert_eq!(
        super::wallpaper_setting(&home).as_deref(),
        Some("/w/only.png")
    );
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn blur_follows_the_desktop_unless_turned_off() {
    assert!(super::blur_wanted(None, || true));
    assert!(!super::blur_wanted(None, || false));
    assert!(!super::blur_wanted(Some("1".into()), || {
        panic!("the desktop isn't asked once blur is off")
    }));
}

#[cfg(target_os = "linux")]
#[test]
fn the_tray_names_its_icon_only_in_the_logo_blue() {
    use super::{named_icon, theme, tray_icon};
    use crate::settings::Accent;
    assert!(named_icon(theme::logo_tint(Accent::Blue, None)));
    assert!(!named_icon(theme::logo_tint(Accent::Green, None)));
    assert!(!named_icon(gpui::transparent_black()));
    // The pixels go as ARGB at 64 by 64.
    let hue = theme::logo_tint(Accent::Green, None);
    let icons = tray_icon(hue);
    assert_eq!(icons.len(), 1);
    assert_eq!((icons[0].width, icons[0].height), (64, 64));
    let rgba = theme::logo_rgba(hue, 64);
    assert_eq!(icons[0].data.len(), rgba.len());
    let at = rgba
        .chunks(4)
        .position(|pixel| pixel[3] != 0)
        .expect("the logo has pixels")
        * 4;
    assert_eq!(
        icons[0].data[at..at + 4],
        [rgba[at + 3], rgba[at], rgba[at + 1], rgba[at + 2]]
    );
}

use super::*;

#[test]
fn events_reach_the_window_and_wake_it() {
    if !private_events("platform::tests::events_reach_the_window_and_wake_it") {
        return;
    }
    let (woke, woken) = mpsc::channel();
    let mut platform = Platform::start(move || {
        let _ = woke.send(());
    });
    send(Event::Check);
    send(Event::Permission(true));
    assert_eq!(platform.events(), [Event::Check, Event::Permission(true)]);
    assert_eq!(woken.try_iter().count(), 2);
    assert!(platform.events().is_empty());
    send(Event::Quit);
    assert_eq!(
        platform.wait(std::time::Duration::from_millis(10)),
        [Event::Quit]
    );
    assert!(platform.tray_available());
    platform.set_badge("");
    platform.refresh_permission();
}

#[cfg(target_os = "linux")]
#[test]
fn linux_notification_controls_do_not_request_permission_or_open_settings() {
    if !private_events(
        "platform::tests::linux_notification_controls_do_not_request_permission_or_open_settings",
    ) {
        return;
    }
    let (wake, wakes) = mpsc::channel();
    let mut platform = Platform::start(move || wake.send(()).expect("wake the window"));
    assert!(platform.notifications_available());
    assert!(!platform.permission_needed());
    platform.record_notifications();
    platform.record_links();
    platform.request_permission();
    platform.open_notification_settings();
    platform.refresh_permission();
    assert!(platform.events().is_empty());
    assert_eq!(wakes.try_recv(), Err(mpsc::TryRecvError::Empty));
    assert!(platform.opened().is_empty());
    assert!(platform.recorded().is_empty());
    assert!(!platform.permission_needed());
    send(Event::NotificationClicked);
    assert_eq!(wakes.try_recv(), Ok(()));
    assert_eq!(platform.events(), [Event::NotificationClicked]);

    // The simulated desktop counts each action independently.
    platform.notification_fixture = Some(NotificationFixture {
        tray: false,
        available: false,
        needs_permission: true,
        requests: Cell::new(0),
        settings_opened: Cell::new(0),
    });
    assert!(!platform.tray_available());
    assert!(!platform.notifications_available());
    assert!(platform.permission_needed());
    let fixture = platform.notification_fixture.as_ref().expect("desktop");
    platform.request_permission();
    platform.request_permission();
    assert_eq!(fixture.requests.get(), 2);
    assert_eq!(fixture.settings_opened.get(), 0);
    platform.open_notification_settings();
    assert_eq!(fixture.requests.get(), 2);
    assert_eq!(fixture.settings_opened.get(), 1);
    platform.open_notification_settings();
    assert_eq!(fixture.settings_opened.get(), 2);
}

#[cfg(target_os = "linux")]
#[test]
fn the_tray_publishes_its_identity_and_routes_desktop_actions() {
    use ksni::{menu::MenuItem, Tray as _};

    if !private_events(
        "platform::tests::the_tray_publishes_its_identity_and_routes_desktop_actions",
    ) {
        return;
    }
    let mut platform = Platform::start(|| {});
    let mut tray = linux::Tray {
        icon: vec![ksni::Icon {
            width: 1,
            height: 1,
            data: vec![255, 10, 20, 30],
        }],
        named: true,
    };
    assert_eq!(tray.id(), "io.github.astrovm.PkgDeck");
    assert_eq!(tray.title(), "PkgDeck");
    assert_eq!(tray.tool_tip().title, "PkgDeck");
    assert_eq!(tray.icon_name(), "io.github.astrovm.PkgDeck");
    tray.named = false;
    assert!(
        tray.icon_name().is_empty(),
        "an accented icon sends its own pixels"
    );
    let icons = tray.icon_pixmap();
    assert_eq!(icons.len(), 1);
    assert_eq!((icons[0].width, icons[0].height), (1, 1));
    assert_eq!(icons[0].data, [255, 10, 20, 30]);

    for token in [None, Some("desktop-token".to_owned())] {
        tray.activate(0, 0, token);
        assert_eq!(platform.events(), [Event::Toggle]);
    }
    let items = tray.menu();
    let actions = [
        ("Open", Event::Open),
        ("Check now", Event::Check),
        ("Quit", Event::Quit),
    ];
    assert_eq!(items.len(), actions.len());
    for (item, (label, event)) in items.into_iter().zip(actions) {
        let MenuItem::Standard(item) = item else {
            panic!("the tray needs a menu action for {label}");
        };
        assert_eq!(item.label, label);
        assert!(item.enabled && item.visible);
        for token in [None, Some("menu-token".to_owned())] {
            (item.activate)(&mut tray, token);
            assert_eq!(platform.events(), [event]);
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_link_goes_to_xdg_open_without_the_bundled_libraries() {
    // The child gets a fake xdg-open first on its PATH, which a test
    // must not change for the other tests in this process.
    const OPENED: &str = "PKGDECK_TEST_OPENED";
    if let Some(opened) = std::env::var_os(OPENED) {
        open_url("https://example.invalid/page");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut said = String::new();
        while !said.ends_with('\n') && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            said = std::fs::read_to_string(&opened).unwrap_or_default();
        }
        assert_eq!(said, "https://example.invalid/page /opt/keep\n");
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("pkgdeck-open-url-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).expect("make the fake opener's folder");
    let opener = dir.join("xdg-open");
    std::fs::write(
        &opener,
        "#!/bin/sh\nprintf '%s %s\\n' \"$1\" \"${LD_LIBRARY_PATH-unset}\" > \"$PKGDECK_TEST_OPENED.new\"\n\
         mv \"$PKGDECK_TEST_OPENED.new\" \"$PKGDECK_TEST_OPENED\"\n",
    )
    .expect("write the fake opener");
    std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755))
        .expect("make the fake opener executable");
    let path = std::env::join_paths(std::iter::once(dir.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .expect("join the PATH");
    let check = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "platform::tests::a_link_goes_to_xdg_open_without_the_bundled_libraries",
        ])
        .env(OPENED, dir.join("opened"))
        .env("PATH", path)
        .env("APPDIR", "/tmp/.mount_PkgDeck")
        .env("LD_LIBRARY_PATH", "/tmp/.mount_PkgDeck/usr/lib:/opt/keep")
        .output()
        .expect("run the link check in a child");
    std::fs::remove_dir_all(&dir).expect("remove the fake opener");
    let summary = String::from_utf8_lossy(&check.stdout);
    assert!(
        check.status.success() && summary.contains("1 passed; 0 failed"),
        "{summary}\n{}",
        String::from_utf8_lossy(&check.stderr)
    );
}

#[test]
fn links_open_without_the_bundled_libraries() {
    let appdir = std::path::Path::new("/tmp/.mount_PkgDeck");
    let kept = |paths: &str| {
        host_libraries(std::ffi::OsStr::new(paths), appdir).map(|kept| kept.into_string().unwrap())
    };
    assert_eq!(kept("/tmp/.mount_PkgDeck/usr/lib"), None);
    assert_eq!(
        kept("/tmp/.mount_PkgDeck/usr/lib:/opt/cuda/lib64::/usr/local/lib"),
        Some("/opt/cuda/lib64:/usr/local/lib".into())
    );
    // A sibling folder that only starts with the same name stays.
    assert_eq!(
        kept("/tmp/.mount_PkgDeckOther/lib"),
        Some("/tmp/.mount_PkgDeckOther/lib".into())
    );
}

#[test]
fn the_desktop_can_ask_to_keep_movement_down() {
    use Setting::*;
    for (key, value, reduced) in [
        ("reduced-motion", Number(1.0), Some(true)),
        ("reduced-motion", Number(0.0), Some(false)),
        ("reduced-motion", Flag(true), None),
        ("enable-animations", Flag(false), Some(true)),
        ("enable-animations", Flag(true), Some(false)),
        ("enable-animations", Text("false".into()), None),
        ("AnimationDurationFactor", Number(0.0), Some(true)),
        ("AnimationDurationFactor", Number(0.5), Some(false)),
        ("AnimationDurationFactor", Text(" 0 ".into()), Some(true)),
        ("AnimationDurationFactor", Text("1.5".into()), Some(false)),
        ("AnimationDurationFactor", Text("fast".into()), None),
        ("AnimationDurationFactor", Flag(false), None),
        ("color-scheme", Number(1.0), None),
    ] {
        assert_eq!(reduces_motion(key, &value), reduced, "{key} {value:?}");
    }
}

/// A settings portal on a private socket that counts every call.
#[cfg(target_os = "linux")]
mod fake_portal {
    use super::Setting;
    use futures_util::StreamExt;
    use std::{
        collections::HashMap,
        os::unix::net::UnixStream,
        sync::{
            atomic::{AtomicBool, AtomicUsize, Ordering},
            mpsc, Arc, Mutex,
        },
        time::Duration,
    };
    use zbus::{connection::Builder, message::Type, wire::Variant, Connection};

    pub type Values = HashMap<String, HashMap<String, Variant<'static>>>;

    pub struct Portal {
        pub connection: Connection,
        reads: Arc<AtomicUsize>,
        values: Arc<Mutex<Values>>,
        pub broken: Arc<AtomicBool>,
    }

    impl Portal {
        /// The portal, and the app's end of the connection to it.
        pub fn start() -> (Self, Connection) {
            let (ours, theirs) = UnixStream::pair().unwrap();
            let server = std::thread::spawn(move || Self::serve(ours, Values::default()));
            let client = zbus::block_on(Builder::unix_stream(theirs).p2p().build()).unwrap();
            (server.join().unwrap(), client)
        }

        /// Answers one client on `stream`, starting with `values`. It also
        /// answers what a client asks the bus, so it can stand in for one.
        pub fn serve(stream: UnixStream, values: Values) -> Self {
            // A client's first call can come right away, so this listens
            // from before the connection starts reading.
            let mut calls = zbus::block_on(
                Builder::unix_stream(stream)
                    .server(zbus::Guid::generate())
                    .p2p()
                    .build_message_stream(),
            )
            .unwrap();
            let connection = Connection::from(&calls);
            let portal = Self {
                connection: connection.clone(),
                reads: Default::default(),
                values: Arc::new(Mutex::new(values)),
                broken: Default::default(),
            };
            let (reads, values, broken) = (
                portal.reads.clone(),
                portal.values.clone(),
                portal.broken.clone(),
            );
            std::thread::spawn(move || {
                zbus::block_on(async {
                    while let Some(Ok(call)) = calls.next().await {
                        if call.message_type() != Type::MethodCall {
                            continue;
                        }
                        let header = call.header();
                        let member = header.member().map_or("", |name| name.as_str());
                        let to_the_bus = header
                            .interface()
                            .is_some_and(|name| name.as_str() == "org.freedesktop.DBus");
                        if to_the_bus {
                            let _ = if member == "Hello" {
                                connection.reply(&header, &":1.1").await
                            } else {
                                connection.reply(&header, &()).await
                            };
                            continue;
                        }
                        reads.fetch_add(1, Ordering::SeqCst);
                        if member == "ReadAll" && !broken.load(Ordering::SeqCst) {
                            let answer = values.lock().unwrap().clone();
                            let _ = connection.reply(&header, &answer).await;
                        } else {
                            let _ = connection
                                .reply_error(
                                    &header,
                                    "org.freedesktop.portal.Error.NotFound",
                                    &"Requested setting not found",
                                )
                                .await;
                        }
                    }
                })
            });
            portal
        }

        pub fn reads(&self) -> usize {
            self.reads.load(Ordering::SeqCst)
        }

        /// Changes a value without telling anyone.
        pub fn set(&self, namespace: &str, key: &str, value: Setting) {
            let value = match value {
                Setting::Flag(on) => Variant::Bool(on),
                Setting::Number(n) => Variant::F64(n),
                Setting::Text(text) => Variant::from(text),
            };
            self.values
                .lock()
                .unwrap()
                .entry(namespace.into())
                .or_default()
                .insert(key.into(), value);
        }

        pub fn setting_changed(&self, namespace: &str, key: &str) {
            zbus::block_on(self.connection.emit_signal(
                None::<&str>,
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.Settings",
                "SettingChanged",
                &(namespace, key, Variant::U32(0)),
            ))
            .unwrap();
        }

        pub fn owner_changed(&self, name: &str, owner: &str) {
            zbus::block_on(self.connection.emit_signal(
                None::<&str>,
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus",
                "NameOwnerChanged",
                &(name, "", owner),
            ))
            .unwrap();
        }
    }

    /// The next value published, which must come soon.
    pub fn next(published: &mpsc::Receiver<bool>) -> bool {
        published.recv_timeout(Duration::from_secs(10)).unwrap()
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_portal_is_read_once_and_again_only_when_it_says_something_changed() {
    use fake_portal::{next, Portal};
    use Setting::*;
    let quiet = |published: &mpsc::Receiver<bool>| {
        assert_eq!(
            published.recv_timeout(std::time::Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
    };
    let (portal, client) = Portal::start();
    let (publish, published) = mpsc::channel();
    let follower = std::thread::spawn(move || {
        zbus::block_on(linux::follow_motion(&client, &|reduced| {
            let _ = publish.send(reduced);
        }));
    });
    let appearance = "org.freedesktop.appearance";
    let kde = "org.kde.kdeglobals.KDE";
    // One read at the start, of everything at once.
    assert!(!next(&published));
    assert_eq!(portal.reads(), 1);
    // A signal for what PkgDeck reads brings it up to date, with one read.
    portal.set(appearance, "reduced-motion", Number(1.0));
    portal.setting_changed(appearance, "reduced-motion");
    assert!(next(&published));
    assert_eq!(portal.reads(), 2);
    // Without a signal, nothing is read, however long it waits.
    portal.set(appearance, "reduced-motion", Number(0.0));
    quiet(&published);
    assert_eq!(portal.reads(), 2);
    // Other settings changing doesn't read either: the next signal that
    // matters is the one and only read.
    portal.setting_changed(appearance, "color-scheme");
    portal.setting_changed("org.example.other", "reduced-motion");
    portal.setting_changed(appearance, "reduced-motion");
    assert!(!next(&published));
    quiet(&published);
    assert_eq!(portal.reads(), 3);
    // KDE only signals `reduced-motion` when its animation speed changes,
    // so one signal must refresh every key, not just the one it names.
    portal.set(kde, "AnimationDurationFactor", Text("0".into()));
    portal.setting_changed(kde, "AnimationDurationFactor");
    assert!(next(&published));
    portal.set(kde, "AnimationDurationFactor", Text("0.5".into()));
    portal.setting_changed(appearance, "reduced-motion");
    assert!(!next(&published));
    assert_eq!(portal.reads(), 5);
    // The portal going away reads nothing, and a failed read keeps what
    // was known. When a portal appears, it's asked again.
    portal.set(kde, "AnimationDurationFactor", Text("0".into()));
    portal.owner_changed("org.freedesktop.portal.Desktop", "");
    quiet(&published);
    assert_eq!(portal.reads(), 5);
    portal
        .broken
        .store(true, std::sync::atomic::Ordering::SeqCst);
    portal.owner_changed("org.freedesktop.portal.Desktop", ":1.2");
    portal.owner_changed("org.example.other", ":1.3");
    for _ in 0..1000 {
        if portal.reads() == 6 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(portal.reads(), 6);
    assert_eq!(published.try_recv(), Err(mpsc::TryRecvError::Empty));
    portal
        .broken
        .store(false, std::sync::atomic::Ordering::SeqCst);
    portal.owner_changed("org.freedesktop.portal.Desktop", ":1.4");
    assert!(next(&published));
    assert_eq!(portal.reads(), 7);
    // A lost connection ends it, so the caller can connect again.
    zbus::block_on(portal.connection.clone().close()).unwrap();
    follower.join().unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn the_watcher_reads_the_portal_on_the_session_bus() {
    use std::os::unix::net::UnixListener;
    use std::process::{Command, Stdio};
    use std::time::Duration;
    use zbus::wire::Variant;
    // The watcher is one for the whole process and uses the real session
    // bus, so a separate process runs it, with a fake bus as its session.
    const CHILD: &str = "PKGDECK_TEST_WATCHER";
    if std::env::var_os(CHILD).is_some() {
        let mut platform = Platform::start(|| {});
        platform.follow_system_motion();
        for _ in 0..1000 {
            if platform.reduce_motion() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the watcher never read the portal");
    }
    let path = std::env::temp_dir().join(format!("pkgdeck-bus-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "platform::tests::the_watcher_reads_the_portal_on_the_session_bus",
        ])
        .env(CHILD, "1")
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={}", path.display()),
        )
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let values = fake_portal::Values::from([(
        "org.freedesktop.appearance".to_string(),
        std::collections::HashMap::from([("reduced-motion".to_string(), Variant::F64(1.0))]),
    )]);
    let portal = loop {
        match listener.accept() {
            Ok((stream, _)) => break Some(fake_portal::Portal::serve(stream, values)),
            // Stopping without connecting fails below.
            Err(_) if child.try_wait().unwrap().is_some() => break None,
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let finished = child.wait().unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(finished.success(), "{finished}");
    assert_eq!(portal.map(|portal| portal.reads()), Some(1));
}

#[cfg(target_os = "linux")]
#[test]
fn portal_values_become_settings() {
    use linux::setting;
    use zbus::wire::Variant;
    use Setting::*;
    assert_eq!(setting(Variant::Bool(false)), Some(Flag(false)));
    assert_eq!(setting(Variant::U8(1)), Some(Number(1.0)));
    assert_eq!(setting(Variant::I32(-1)), Some(Number(-1.0)));
    assert_eq!(setting(Variant::U32(1)), Some(Number(1.0)));
    assert_eq!(setting(Variant::F64(0.5)), Some(Number(0.5)));
    assert_eq!(setting(Variant::from("0")), Some(Text("0".into())));
    // A value can come wrapped more than once.
    let wrapped = Variant::Variant(Box::new(Variant::Variant(Box::new(Variant::U32(1)))));
    assert_eq!(setting(wrapped), Some(Number(1.0)));
    assert_eq!(setting(Variant::I64(1)), None);
}

#[test]
fn desktop_motion_is_read_only_when_following_and_the_cached_setting_is_stale() {
    let mut platform = Platform::start(|| {});
    platform.refresh_motion(|| panic!("not following"));
    assert!(platform.motion.get().is_none());
    platform.follows_motion = true;
    platform.refresh_motion(|| true);
    let (read, reduced) = platform.motion.get().expect("first read");
    assert!(reduced);
    platform.refresh_motion(|| panic!("still fresh"));
    platform.motion.set(Some((read - MOTION_REFRESH, true)));
    platform.refresh_motion(|| false);
    assert!(!platform.motion.get().expect("refreshed").1);
}

#[test]
fn movement_follows_the_desktop_only_when_asked() {
    if !private_events("platform::tests::movement_follows_the_desktop_only_when_asked") {
        return;
    }
    let mut platform = Platform::start(|| {});
    assert!(!platform.reduce_motion());
    platform.set_system_motion(true);
    assert!(platform.reduce_motion());
    platform.set_system_motion(false);
    assert!(!platform.reduce_motion());
    // Linux hears about changes, and a change wakes the window once. No
    // real watcher here, so the test doesn't depend on this desktop.
    #[cfg(target_os = "linux")]
    {
        platform.follows_motion = true;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let wakes = Arc::new(AtomicUsize::new(0));
        let woken = wakes.clone();
        let _newest = Platform::start(move || {
            woken.fetch_add(1, Ordering::Relaxed);
        });
        linux::publish_motion(true);
        assert!(platform.reduce_motion());
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        linux::publish_motion(true);
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        linux::publish_motion(false);
        assert!(!platform.reduce_motion());
    }
    // Elsewhere, following reads the desktop now and keeps that a while.
    #[cfg(not(target_os = "linux"))]
    {
        platform.set_system_motion(true);
        platform.follow_system_motion();
        assert!(platform.reduce_motion());
        platform.motion.set(None);
        let first = platform.reduce_motion();
        assert!(platform.motion.get().is_some());
        assert_eq!(platform.reduce_motion(), first);
        // A read as old as the refresh time is read again.
        let stale = Instant::now()
            .checked_sub(MOTION_REFRESH)
            .expect("time to go back");
        platform.motion.set(Some((stale, !first)));
        assert_eq!(platform.reduce_motion(), first);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn x11_leaves_the_icon_alone_when_the_atom_lookup_fails() {
    use std::io::Read as _;
    use std::net::Shutdown;
    use std::os::unix::net::UnixStream;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{InternAtomRequest, Setup};
    use x11rb::rust_connection::{DefaultStream, RustConnection};

    // The server accepts requests but disconnects before replying. Keep
    // its read half open to observe every request, including buffered ones.
    let (client, mut server) = UnixStream::pair().expect("private X11 socket");
    server.shutdown(Shutdown::Write).expect("stop X11 replies");
    let (stream, _) = DefaultStream::from_unix_stream(client).expect("X11 stream");
    let setup = Setup {
        resource_id_mask: 0x1f_ffff,
        ..Default::default()
    };
    let connection = RustConnection::for_connected_stream(stream, setup).expect("X11 client");
    set_window_icon(&connection, 42, blue());
    connection.flush().expect("flush all X11 requests");
    drop(connection);

    let mut requests = Vec::new();
    server
        .read_to_end(&mut requests)
        .expect("read X11 requests");
    let (lookup, _) = InternAtomRequest {
        only_if_exists: false,
        name: b"_NET_WM_ICON".as_slice().into(),
    }
    .serialize();
    assert_eq!(
        requests,
        lookup.concat(),
        "only InternAtom, no ChangeProperty"
    );
}

/// KWin blurs behind a window that has the blur region property; an
/// empty region means the whole window. Checked on a private X server.
#[cfg(target_os = "linux")]
#[test]
fn x11_tracks_blur_and_accent_changes() {
    use std::io::Read as _;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{
        AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask,
        WindowClass, PROPERTY_NOTIFY_EVENT,
    };

    // set_x11_appearance asks on its own connection to the display DISPLAY names,
    // so it runs in a child that has the private display there.
    const BLUR_WINDOW: &str = "PKGDECK_TEST_BLUR_WINDOW";
    if let Some(window) = std::env::var_os(BLUR_WINDOW) {
        let window: u32 = window.to_str().and_then(|id| id.parse().ok()).unwrap();
        let (connection, _) = x11rb::connect(None).expect("the display DISPLAY names");
        let atom = connection
            .intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        let blurred = || {
            let reply = connection
                .get_property(false, window, atom, AtomEnum::ANY, 0, 16)
                .unwrap()
                .reply()
                .unwrap();
            reply.type_ == u32::from(AtomEnum::CARDINAL)
        };
        let icon_atom = connection
            .intern_atom(false, b"_NET_WM_ICON")
            .expect("request icon atom")
            .reply()
            .expect("icon atom")
            .atom;
        let icon = || {
            let reply = connection
                .get_property(false, window, icon_atom, AtomEnum::CARDINAL, 0, 4098)
                .expect("request window icon")
                .reply()
                .expect("read window icon");
            reply
                .value32()
                .map(|values| values.collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let updates = [
            (true, gpui::rgb(0x2374c0).into()),
            (false, gpui::rgb(0xe03b72).into()),
        ];
        // Subscribe before the worker writes. Wait for both properties
        // on each update, even when the worker finishes before we read.
        let (observer, _) = x11rb::connect(None).expect("watch the private display");
        observer
            .change_window_attributes(
                window,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )
            .expect("subscribe to window properties")
            .check()
            .expect("X11 registered the subscription");
        let (publish, changes) = mpsc::channel();
        let watcher = std::thread::spawn(move || {
            for _ in 0..2 * updates.len() {
                let event = observer.wait_for_event().expect("window property event");
                publish.send(event.response_type()).expect("report change");
            }
        });
        for (blur, hue) in updates {
            let rgba = crate::theme::logo_rgba(hue, 64);
            let mut expected = vec![64, 64];
            expected.extend(
                rgba.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|pixel| u32::from_be_bytes([pixel[3], pixel[0], pixel[1], pixel[2]])),
            );
            set_x11_appearance(window, blur, hue);
            for _ in 0..2 {
                assert_eq!(
                    changes.recv_timeout(Duration::from_secs(10)),
                    Ok(PROPERTY_NOTIFY_EVENT),
                    "waiting for blur and icon changes"
                );
            }
            assert_eq!(blurred(), blur);
            let actual = icon();
            assert_eq!(
                actual.len(),
                expected.len(),
                "the window icon has two dimensions and 64 by 64 pixels"
            );
            assert_eq!(
                actual, expected,
                "the window icon follows the current accent"
            );
        }
        watcher.join().expect("finish watching the window");
        return;
    }
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut server = Server(
        std::process::Command::new("Xvfb")
            .args(["-displayfd", "1", "-nolisten", "tcp"])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("Xvfb runs the X11 tests, as in CI"),
    );
    let mut number = String::new();
    let mut out = server.0.stdout.take().expect("Xvfb's display number");
    let mut byte = [0];
    while out.read(&mut byte).expect("Xvfb says its display") == 1 && byte[0] != b'\n' {
        number.push(char::from(byte[0]));
    }
    let display = format!(":{number}");
    let (connection, screen) = x11rb::connect(Some(&display)).expect("the private display");
    let root = connection.setup().roots[screen].root;
    let window = connection.generate_id().unwrap();
    connection
        .create_window(
            0,
            window,
            root,
            0,
            0,
            10,
            10,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap();
    let atom = connection
        .intern_atom(false, b"_KDE_NET_WM_BLUR_BEHIND_REGION")
        .unwrap()
        .reply()
        .unwrap()
        .atom;
    let region = || {
        connection
            .get_property(false, window, atom, AtomEnum::ANY, 0, 16)
            .unwrap()
            .reply()
            .unwrap()
    };
    assert_eq!(region().type_, u32::from(AtomEnum::NONE));
    set_blur_region(&connection, window, true);
    let set = region();
    assert_eq!(set.type_, u32::from(AtomEnum::CARDINAL));
    assert_eq!((set.format, set.value_len), (32, 0));
    set_blur_region(&connection, window, false);
    assert_eq!(region().type_, u32::from(AtomEnum::NONE));
    let check = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "platform::tests::x11_tracks_blur_and_accent_changes",
        ])
        .env("DISPLAY", &display)
        .env(BLUR_WINDOW, window.to_string())
        .output()
        .expect("ask for the blur from a child");
    let summary = String::from_utf8_lossy(&check.stdout);
    assert!(
        check.status.success() && summary.contains("1 passed; 0 failed"),
        "{summary}\n{}",
        String::from_utf8_lossy(&check.stderr)
    );
}
