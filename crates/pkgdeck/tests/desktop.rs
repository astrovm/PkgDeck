//! The desktop is one for the whole process, so it's set here, in a test
//! program of its own, away from tests that read it.
use pkgdeck::ui::{desktop, set_desktop, Desktop};

#[test]
fn the_desktop_set_is_the_one_every_window_reads() {
    assert_eq!(desktop(), Desktop::Other);
    for set in [Desktop::Kde, Desktop::Mac, Desktop::Gnome, Desktop::Other] {
        set_desktop(set);
        assert_eq!(desktop(), set);
    }
}
