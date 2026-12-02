//! The desktop is one for the whole process, so it's set here, in a test
//! program of its own, away from tests that read it.
use pkgdeck::ui::{desktop, set_desktop, Desktop};

/// Run as a child with `XDG_CURRENT_DESKTOP` set: says what it detects.
#[test]
fn the_desktop_comes_from_the_session() {
    if std::env::var_os("PKGDECK_DETECT_CHILD").is_some() {
        println!("detected={:?}", Desktop::detect());
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_desktop_comes_from_the_session",
            "--nocapture",
        ])
        .env("PKGDECK_DETECT_CHILD", "1")
        .env("XDG_CURRENT_DESKTOP", "KDE")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let expected = if cfg!(target_os = "macos") {
        Desktop::Mac
    } else {
        Desktop::Kde
    };
    assert!(
        stdout.contains(&format!("detected={expected:?}")),
        "{stdout}"
    );
}

#[test]
fn the_desktop_set_is_the_one_every_window_reads() {
    assert_eq!(desktop(), Desktop::Other);
    for set in [Desktop::Kde, Desktop::Mac, Desktop::Gnome, Desktop::Other] {
        set_desktop(set);
        assert_eq!(desktop(), set);
    }
}
