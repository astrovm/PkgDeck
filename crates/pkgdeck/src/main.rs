//! `pkgdeck`: the window. With `--background` it starts in the tray or
//! menu bar; a second launch hands its file or link to the running one.

use pkgdeck::{app, opening, platform, settings, App};
#[cfg(any(target_os = "macos", test))]
use std::ffi::OsString;
#[cfg(any(target_os = "macos", test))]
use std::path::{Path, PathBuf};

/// Finder and the Dock start apps with only the system PATH, so add
/// Homebrew's and MacPorts' folders for the managers they install.
#[cfg(any(target_os = "macos", test))]
fn prepare_macos_environment(current: Option<OsString>, set_path: impl FnOnce(OsString)) {
    let current = current.unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&current).collect();
    for dir in [
        "/opt/local/sbin",
        "/opt/local/bin",
        "/usr/local/sbin",
        "/usr/local/bin",
        "/opt/homebrew/sbin",
        "/opt/homebrew/bin",
    ] {
        if !dirs.iter().any(|existing| existing.as_os_str() == dir) {
            dirs.insert(0, dir.into());
        }
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        set_path(path);
    }
}

/// The Homebrew cask links the bundled binary into Homebrew's bin directory.
/// Notifications need the bundle's identifier, which a symlink hides, so
/// run the binary from inside the bundle instead.
#[cfg(any(target_os = "macos", test))]
fn exec_from_bundle(executable: std::io::Result<PathBuf>, start: impl FnOnce(&Path)) {
    let Ok(executable) = executable else {
        return;
    };
    let Ok(real) = executable.canonicalize() else {
        return;
    };
    let in_bundle = real
        .parent()
        .is_some_and(|dir| dir.ends_with("Contents/MacOS"));
    if !in_bundle || real == executable {
        return;
    }
    start(&real);
}

#[cfg(any(target_os = "macos", test))]
fn start_bundle_executable(program: &Path) {
    use std::os::unix::process::CommandExt;
    let error = std::process::Command::new(program)
        .args(std::env::args_os().skip(1))
        .exec();
    eprintln!("pkgdeck: cannot run {}: {error}", program.display());
    std::process::exit(1);
}

fn parse(args: &[String]) -> app::Launch {
    let mut launch = app::Launch {
        input: opening::input_from(&args[1.min(args.len())..]),
        ..app::Launch::default()
    };
    let known = pkgdeck_core::backends::BACKEND_IDS;
    let mut iter = args.iter().skip(1).peekable();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--background" => launch.background = true,
            "--smoke-test" => launch.smoke_test = true,
            "--auth" => launch.sudo = iter.next().is_some_and(|value| value == "sudo"),
            "--auth=sudo" => launch.sudo = true,
            "--from" => {
                if let Some(id) = iter.next().filter(|id| known.contains(&id.as_str())) {
                    launch.from.push(id.clone());
                }
            }
            other => {
                if let Some(id) = other
                    .strip_prefix("--from=")
                    .filter(|id| known.contains(id))
                {
                    launch.from.push(id.to_owned());
                }
            }
        }
    }
    launch
}

/// At login or after a restart there's nothing to show: a copy already
/// running stays as it is.
fn quiet(launch: &app::Launch) -> bool {
    launch.background && launch.input.is_empty()
}

/// Set on the copy [`start_fresh`] runs, so it carries the last check over.
const FRESH_START: &str = "PKGDECK_FRESH_START";

/// What a copy started fresh in the tray is given: the same options,
/// without what was opened, and in the background.
fn fresh_args(args: &[String]) -> Vec<String> {
    let input = opening::input_from(&args[1.min(args.len())..]);
    let mut kept: Vec<String> = args
        .iter()
        .skip(1)
        .filter(|arg| *arg != "--background" && (input.is_empty() || **arg != input))
        .cloned()
        .collect();
    kept.push("--background".into());
    kept
}

/// Runs PkgDeck again in this process, in the tray. A new program image
/// leaves behind all a closed window used: graphics libraries, fonts,
/// images and memory the allocator kept. Returns only if that failed.
fn start_fresh(args: &[String]) -> std::io::Error {
    use std::os::unix::process::CommandExt;
    let program = std::env::current_exe()
        .ok()
        .filter(|path| path.is_file())
        .unwrap_or_else(|| "/proc/self/exe".into());
    let mut command = std::process::Command::new(program);
    if let Some(name) = args.first() {
        command.arg0(name);
    }
    command.args(fresh_args(args)).env(FRESH_START, "1").exec()
}

/// Debug builds have no packaged `pkgdeck-host-runner` beside them, so
/// they start themselves as the one elevated helper for a confirmed batch
/// (see `pkgdeck_core::batch::begin`). Release builds never do.
#[cfg(debug_assertions)]
fn run_as_batch_runner() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|flag| flag == "--batch-runner") {
        let args: Vec<_> = args.collect();
        let failed = pkgdeck_core::unattended::run_runner(&args)
            .inspect_err(|error| eprintln!("pkgdeck-host-runner: {error}"))
            .is_err();
        std::process::exit(i32::from(failed));
    }
}

// Check inherited descriptors before starting any workers. A stale number can
// be reused for an unrelated file as soon as the app opens its first socket.
#[cfg(target_os = "linux")]
fn stale_wayland_socket(value: &std::ffi::OsStr) -> bool {
    use std::os::unix::fs::FileTypeExt;

    value
        .to_str()
        .and_then(|s| s.parse::<std::os::fd::RawFd>().ok())
        .and_then(|fd| std::fs::metadata(format!("/proc/self/fd/{fd}")).ok())
        .is_none_or(|file| !file.file_type().is_socket())
}

fn main() {
    #[cfg(debug_assertions)]
    run_as_batch_runner();
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_SOCKET")
        .as_deref()
        .is_some_and(stale_wayland_socket)
    {
        std::env::remove_var("WAYLAND_SOCKET");
    }
    pkgdeck::memory::tune();
    let args: Vec<String> = std::env::args().collect();
    let fresh = std::env::var_os(FRESH_START).is_some();
    // Package managers PkgDeck runs don't need to see it.
    std::env::remove_var(FRESH_START);
    if args.iter().any(|arg| arg == "--version") {
        println!("pkgdeck {}", pkgdeck_core::VERSION);
        return;
    }
    #[cfg(target_os = "macos")]
    {
        exec_from_bundle(std::env::current_exe(), start_bundle_executable);
        prepare_macos_environment(std::env::var_os("PATH"), |path| {
            std::env::set_var("PATH", path)
        });
    }
    let launch = parse(&args);
    pkgdeck::ui::set_desktop(pkgdeck::ui::Desktop::detect());
    let var = |key: &str| std::env::var(key).ok();
    let socket = opening::socket_path(var("XDG_RUNTIME_DIR"), rustix::process::geteuid().as_raw());
    let listener = if launch.smoke_test {
        None
    } else {
        match opening::claim(&socket, &launch.input, quiet(&launch), pkgdeck::wake) {
            Ok(None) => return,
            Ok(Some(listener)) => Some(listener),
            Err(_) => None,
        }
    };
    let home = var("HOME")
        .filter(|home| home.starts_with('/'))
        .map(std::path::PathBuf::from);
    let (store, mut settings) = settings::Store::open(settings::directory(var), home.as_deref());
    settings.follow_desktop(pkgdeck::ui::desktop().style());
    let media =
        pkgdeck::media::cache_directory(rustix::process::geteuid().is_root(), var, home.as_deref());
    let mut platform = platform::Platform::start(pkgdeck::wake);
    platform.follow_system_motion();
    pkgdeck_app::wake::set_waker(pkgdeck::wake);
    let start_hidden = launch.background && settings.background_mode && platform.tray_available();
    let controller = pkgdeck_app::controller::Controller::new();
    let mut app = App::with_controller(controller, settings, store, platform, launch);
    app.listener = listener;
    if fresh {
        if let Some(last) = app.background.last_check {
            app.ctl.resume_checks(last.max(0) as u64);
        }
    }
    if start_hidden {
        app.ctl.set_window_open(false);
        #[cfg(target_os = "linux")]
        app.sync_tray();
        pkgdeck::memory::release();
    }
    pkgdeck::ui::window::run(app, media, start_hidden, move || start_fresh(&args));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_live_socket_can_be_passed_to_gpui() {
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;
        let (socket, _peer) = UnixStream::pair().expect("local socket");
        let file = std::fs::File::open("/dev/null").expect("normal descriptor");
        assert!(!stale_wayland_socket(
            socket.as_raw_fd().to_string().as_ref()
        ));
        assert!(stale_wayland_socket(file.as_raw_fd().to_string().as_ref()));
        for invalid in ["", "-1", "invalid", "2147483647", "2147483648"] {
            assert!(stale_wayland_socket(invalid.as_ref()), "{invalid}");
        }
    }

    #[test]
    fn finder_launches_find_macos_package_managers_without_duplicate_paths() {
        let configured = |path: Option<&str>| {
            let mut result = None;
            prepare_macos_environment(path.map(OsString::from), |path| result = Some(path));
            std::env::split_paths(&result.expect("set the startup environment"))
                .map(|path| {
                    path.into_os_string()
                        .into_string()
                        .expect("an ASCII fixture path")
                })
                .collect::<Vec<_>>()
        };
        let inherited = configured(Some("/fixture/bin:/opt/homebrew/bin:/usr/bin"));
        assert_eq!(
            inherited,
            [
                "/opt/homebrew/sbin",
                "/usr/local/bin",
                "/usr/local/sbin",
                "/opt/local/bin",
                "/opt/local/sbin",
                "/fixture/bin",
                "/opt/homebrew/bin",
                "/usr/bin"
            ]
        );
        assert_eq!(
            configured(None),
            [
                "/opt/homebrew/bin",
                "/opt/homebrew/sbin",
                "/usr/local/bin",
                "/usr/local/sbin",
                "/opt/local/bin",
                "/opt/local/sbin",
                "/usr/bin",
                "/bin",
                "/usr/sbin",
                "/sbin"
            ]
        );
        // An explicitly empty PATH still has its empty final component.
        assert_eq!(configured(Some("")).last().map(String::as_str), Some(""));
    }

    #[test]
    fn only_a_link_to_an_app_bundle_chooses_a_replacement_executable() {
        use std::{fs, os::unix::fs::symlink};
        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("current time after the Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "pkgdeck-bundle-path-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create the private bundle fixture");
        let scratch = Scratch(path);
        let root = scratch
            .0
            .canonicalize()
            .expect("resolve the temporary directory");
        let bundle = root.join("Fixture.app/Contents/MacOS");
        fs::create_dir_all(&bundle).expect("create a fixture bundle");
        let bundle_tool = bundle.join("pkgdeck");
        let ordinary_tool = root.join("pkgdeck-ordinary");
        fs::write(&bundle_tool, b"fake bundle executable").expect("create the bundled fixture");
        fs::write(&ordinary_tool, b"fake standalone executable")
            .expect("create the ordinary fixture");
        let cask = root.join("cask-link");
        symlink(&bundle_tool, &cask).expect("link a cask to the bundle");
        let ordinary = root.join("ordinary-link");
        symlink(ordinary_tool, &ordinary).expect("link to an ordinary executable");
        let chosen = |executable| {
            let mut target = None;
            exec_from_bundle(executable, |path| target = Some(path.to_owned()));
            target
        };
        assert_eq!(chosen(Ok(cask)), Some(bundle_tool.clone()));
        assert_eq!(chosen(Ok(bundle_tool)), None);
        assert_eq!(chosen(Ok(ordinary)), None);
        assert_eq!(chosen(Ok(root.join("missing"))), None);
        assert_eq!(chosen(Err(std::io::ErrorKind::NotFound.into())), None);
    }

    #[test]
    fn the_bundle_process_replaces_the_launcher_with_its_arguments() {
        const CHILD: &str = "PKGDECK_BUNDLE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            start_bundle_executable(Path::new("/bin/echo"));
            return;
        }
        let test = "tests::the_bundle_process_replaces_the_launcher_with_its_arguments";
        let output = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args(["--exact", test])
            .env(CHILD, "1")
            .output()
            .expect("launch in a private process");
        assert!(output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout).ends_with(&format!("--exact {test}\n")),
            "the replacement program receives the launcher arguments: {output:?}",
        );
    }

    #[test]
    fn the_launch_uses_sudo_only_when_asked_for_it() {
        let launch = |args: &[&str]| {
            parse(
                &std::iter::once("pkgdeck")
                    .chain(args.iter().copied())
                    .map(str::to_owned)
                    .collect::<Vec<_>>(),
            )
        };
        assert!(launch(&["--auth", "sudo"]).sudo);
        assert!(launch(&["--auth=sudo"]).sudo);
        assert!(!launch(&["--auth", "polkit"]).sudo);
        assert!(!launch(&["--auth"]).sudo);
    }

    #[test]
    fn only_a_background_launch_with_nothing_to_open_is_quiet() {
        let launch = |args: &[&str]| {
            let mut args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            args.insert(0, "pkgdeck".into());
            quiet(&parse(&args))
        };
        assert!(launch(&["--background"]));
        assert!(!launch(&[]));
        assert!(!launch(&["/tmp/a.flatpakref"]));
        assert!(!launch(&["--background", "/tmp/a.flatpakref"]));
    }

    #[test]
    fn a_fresh_start_keeps_the_options_but_not_what_was_opened() {
        let fresh = |args: &[&str]| {
            let mut args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
            args.insert(0, "pkgdeck".into());
            fresh_args(&args)
        };
        assert_eq!(fresh(&[]), ["--background"]);
        // Never twice, and always last.
        assert_eq!(fresh(&["--background"]), ["--background"]);
        assert_eq!(
            fresh(&["--background", "--auth", "sudo", "--from=apt"]),
            ["--auth", "sudo", "--from=apt", "--background"]
        );
        // A file opened at launch was handled; the fresh copy doesn't
        // open it again.
        assert_eq!(
            fresh(&["/tmp/a.flatpakref", "--from", "flatpak"]),
            ["--from", "flatpak", "--background"]
        );
        assert_eq!(
            fresh(&["https://example.com/app.flatpakref"]),
            ["--background"]
        );
        assert!(quiet(&parse(
            &std::iter::once("pkgdeck".to_owned())
                .chain(fresh(&["/tmp/a.deb"]))
                .collect::<Vec<_>>()
        )));
        // The program's own name doesn't count as something to open.
        assert_eq!(fresh_args(&[]), ["--background"]);
    }
}
