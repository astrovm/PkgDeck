//! Sanitized host execution boundary, including the Flatpak host bridge.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::process::{self, Cancellation, Completion, ExecutionError, Limits};
use crate::spawn::Launch;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Runtime {
    Native,
    AppImage,
    Flatpak,
    Snap,
}

impl Runtime {
    /// The runtime this program runs in.
    pub fn detect(env: &BTreeMap<OsString, OsString>, flatpak_info: bool) -> Self {
        Self::detect_for(env, flatpak_info, std::env::current_exe().ok().as_deref())
    }
    /// [`detect`](Self::detect) for the program at `executable`. Everything
    /// an AppImage starts inherits its variables, such as a terminal and
    /// what runs in it, so they only count when this program is inside the
    /// AppImage's folder.
    pub fn detect_for(
        env: &BTreeMap<OsString, OsString>,
        flatpak_info: bool,
        executable: Option<&Path>,
    ) -> Self {
        // A variable that is set but empty names no package, and every path
        // starts with the empty path.
        let named = |name: &str| {
            env.get(&OsString::from(name))
                .filter(|value| !value.is_empty())
        };
        let appdir = named("APPDIR")
            .map(PathBuf::from)
            .map(|dir| fs::canonicalize(&dir).unwrap_or(dir));
        if named("SNAP").is_some() {
            Self::Snap
        } else if flatpak_info || named("FLATPAK_ID").is_some() {
            Self::Flatpak
        } else if appdir
            .zip(executable)
            .is_some_and(|(dir, executable)| executable.starts_with(dir))
        {
            Self::AppImage
        } else {
            Self::Native
        }
    }

    /// Whether host tools and their files are seen as they are, so their
    /// answers can be kept: true outside a sandbox.
    pub fn sees_host_files(self) -> bool {
        matches!(self, Self::Native | Self::AppImage)
    }

    pub fn disabled_reason(self) -> Option<&'static str> {
        None
    }
}

/// A snapshot of the invoking user's environment, stripped of packaging/runtime injection.
#[derive(Clone, Debug)]
pub struct Host {
    pub runtime: Runtime,
    env: BTreeMap<OsString, OsString>,
    excluded: Vec<PathBuf>,
    #[cfg(target_os = "linux")]
    portal: crate::portal::Portal,
}

/// Why a write refuses to start when the frontend itself runs as root.
/// Why a download can't start.
pub const NO_CURL: &str = "PkgDeck needs curl to download this, and curl isn't installed";
pub const ROOT_REFUSAL: &str = "PkgDeck can't make changes when it runs as root. Run it as your normal user; it asks for permission when needed.";

/// Writes refuse to run as root (see [`ROOT_REFUSAL`]).
pub(crate) fn refuse_root(write: bool) -> Result<(), ExecutionError> {
    refuse_root_as(write, rustix::process::geteuid().is_root())
}
fn refuse_root_as(write: bool, root: bool) -> Result<(), ExecutionError> {
    if write && root {
        return Err(ExecutionError::RunsAsRoot);
    }
    Ok(())
}

/// How long a package manager may take to answer a read.
fn read_timeout(executable: &str, args: &[OsString]) -> std::time::Duration {
    // A firmware metadata refresh downloads the whole catalog.
    let fwupd_refresh = executable == "fwupdmgr" && args.iter().any(|arg| arg == "refresh");
    if executable == "softwareupdate" || fwupd_refresh {
        // Their listings ask remote servers and can take minutes.
        std::time::Duration::from_secs(300)
    } else if matches!(executable, "snap" | "fwupdmgr" | "zypper" | "dnf") {
        // zypper and DNF rebuild their package cache on the first read
        // after a change, which takes seconds on a slow computer.
        std::time::Duration::from_secs(60)
    } else {
        Limits::default().timeout
    }
}

/// A cancellation marker belongs to one job, shared by all its brew calls.
pub(crate) struct AskpassRun(PathBuf);
impl AskpassRun {
    fn create_in(parent: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        let mut attempt = 0u64;
        loop {
            let path = parent.join(format!("pkgdeck-askpass-{}-{attempt}", std::process::id()));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => attempt += 1,
                Err(error) => return Err(error),
            }
        }
    }
}
impl Drop for AskpassRun {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Points sudo at the password dialog bundled with the macOS app, so a
/// Homebrew cask that needs administrator access (Docker Desktop removing
/// its helper tools, for one) can ask for the password without a terminal.
/// A prompt the person set up themselves wins; other builds have no helper.
fn use_askpass(
    env: &mut BTreeMap<OsString, OsString>,
    executable: Option<&Path>,
    cancel: &Cancellation,
) -> Result<(), ExecutionError> {
    let helper = executable
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|contents| contents.join("Resources/pkgdeck-askpass"))
        .filter(|helper| helper.is_file());
    if let Some(helper) = helper.filter(|_| !env.contains_key(&OsString::from("SUDO_ASKPASS"))) {
        let run = cancel
            .askpass
            .get_or_init(|| {
                AskpassRun::create_in(&std::env::temp_dir()).map_err(ExecutionError::from)
            })
            .as_ref()
            .map_err(Clone::clone)?;
        env.insert("SUDO_ASKPASS".into(), helper.into_os_string());
        // Homebrew removes ordinary variables before cask system_command.
        // Its HOMEBREW_ namespace survives all the way through sudo -A.
        env.insert(
            "HOMEBREW_PKGDECK_ASKPASS_DIR".into(),
            run.0.clone().into_os_string(),
        );
    }
    Ok(())
}

/// What Homebrew's curl reads through `HOMEBREW_CURLRC`. Homebrew sets curl no
/// connection limit, so one address that never answers held `brew update` for
/// about 75 s on a network with broken IPv6, against under 6 s with this.
const BREW_CURL_CONFIG: &str = "connect-timeout = 5\n";

/// Points Homebrew's curl at [`BREW_CURL_CONFIG`], kept in `folder`. Homebrew
/// goes on without it if the file can't be saved. A file with another name
/// the person set in `brew.env` still wins, as Homebrew reads that last.
fn use_brew_curl_config(env: &mut BTreeMap<OsString, OsString>, folder: Option<PathBuf>) {
    let Some(file) = folder
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join("homebrew-curlrc"))
    else {
        return;
    };
    if save_brew_curl_config(&file).is_ok() {
        env.insert("HOMEBREW_CURLRC".into(), file.into_os_string());
    }
}

/// Saves the file under a name of its own first, so a brew already running
/// never reads half of it.
fn save_brew_curl_config(file: &Path) -> std::io::Result<()> {
    if std::fs::read(file).is_ok_and(|saved| saved == BREW_CURL_CONFIG.as_bytes()) {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap_or(file))?;
    let unique = format!(
        "partial-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    );
    let partial = file.with_extension(unique);
    std::fs::write(&partial, BREW_CURL_CONFIG)?;
    std::fs::rename(&partial, file).inspect_err(|_| {
        let _ = std::fs::remove_file(&partial);
    })
}

#[cfg(test)]
mod brew_curl_config_tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("pkgdeck-brew-curl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn homebrews_curl_gets_a_connection_limit_from_a_saved_file() {
        let folder = folder("saved");
        let mut env = BTreeMap::new();
        use_brew_curl_config(&mut env, Some(folder.join("nested")));
        let file = folder.join("nested/homebrew-curlrc");
        assert_eq!(
            env.get(&OsString::from("HOMEBREW_CURLRC")),
            Some(&file.clone().into_os_string())
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "connect-timeout = 5\n"
        );
        // A file changed by anything else goes back to what PkgDeck needs,
        // with nothing left beside it.
        std::fs::write(&file, "output = /tmp/elsewhere\n").unwrap();
        use_brew_curl_config(&mut env, Some(folder.join("nested")));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "connect-timeout = 5\n"
        );
        assert_eq!(std::fs::read_dir(folder.join("nested")).unwrap().count(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn homebrew_runs_without_the_file_when_it_cant_be_saved() {
        let folder = folder("unsaved");
        let mut env = BTreeMap::new();
        use_brew_curl_config(&mut env, None);
        use_brew_curl_config(&mut env, Some(PathBuf::from("relative/folder")));
        assert!(env.is_empty());
        assert!(!Path::new("relative").exists());
        // A plain file where the folder has to be.
        std::fs::write(&folder, "").unwrap();
        use_brew_curl_config(&mut env, Some(folder.clone()));
        assert!(env.is_empty());
        // A folder where the file has to be: only the rename can fail.
        let blocked = folder.with_extension("blocked");
        std::fs::create_dir_all(blocked.join("homebrew-curlrc/inside")).unwrap();
        use_brew_curl_config(&mut env, Some(blocked.clone()));
        assert!(env.is_empty());
        assert_eq!(std::fs::read_dir(&blocked).unwrap().count(), 1);
        std::fs::remove_file(folder).unwrap();
        std::fs::remove_dir_all(blocked).unwrap();
    }
}

#[cfg(test)]
mod askpass_tests {
    use super::*;
    #[test]
    fn bundled_brew_calls_share_cancellation_but_reads_and_automatic_writes_never_prompt() {
        const REENTRY: &str = "PKGDECK_ASKPASS_TEST_BUNDLE";
        if let Some(root) = std::env::var_os(REENTRY).map(PathBuf::from) {
            let host = Host::new(
                Runtime::Native,
                BTreeMap::from([
                    ("HOME".into(), root.clone().into_os_string()),
                    ("PATH".into(), root.join("bin").into_os_string()),
                ]),
            );
            let args = [OsString::from("fixture")];
            let cancel = Cancellation::default();
            for (write, ask) in [(false, true), (true, false)] {
                let result = host.brew_asking(&args, &cancel, write, ask).unwrap();
                assert_eq!(result.stdout, b"completed\n");
                assert!(cancel.askpass.get().is_none());
            }
            assert!(!root.join("dialogs").exists());
            let failed = Cancellation::default();
            let problem = ExecutionError::Io("fixture: private directory unavailable".into());
            assert!(failed.askpass.set(Err(problem.clone())).is_ok());
            assert_eq!(
                host.brew_asking(&args, &failed, true, true).unwrap_err(),
                problem
            );
            assert!(!root.join("dialogs").exists());
            for _ in 0..2 {
                let result = host.brew_asking(&args, &cancel, true, true).unwrap();
                assert_eq!(result.stdout, b"completed\n");
            }
            assert_eq!(
                fs::read_to_string(root.join("dialogs")).unwrap(),
                "dialog\n"
            );
            let scope = fs::read_to_string(root.join("scope")).unwrap();
            drop(cancel);
            assert!(!Path::new(scope.trim()).exists());
            host.brew_asking(&args, &Cancellation::default(), true, true)
                .unwrap();
            assert_eq!(
                fs::read_to_string(root.join("dialogs")).unwrap(),
                "dialog\ndialog\n"
            );
            return;
        }
        let root =
            std::env::temp_dir().join(format!("pkgdeck-bundled-brew-{}", std::process::id()));
        let contents = root.join("PkgDeck.app/Contents");
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        fs::create_dir_all(contents.join("Resources")).unwrap();
        fs::create_dir_all(root.join("bin")).unwrap();
        let fake = root.join("bin/osascript");
        let helper = include_str!("../../../packaging/macos/pkgdeck-askpass")
            .replace("/usr/bin/osascript", fake.to_str().unwrap());
        for (path, script) in [
            (contents.join("Resources/pkgdeck-askpass"), helper),
            (fake, "#!/bin/sh\nprintf 'dialog\\n' >> \"$HOME/dialogs\"\nprintf '%s\\n' \"$HOMEBREW_PKGDECK_ASKPASS_DIR\" > \"$HOME/scope\"\nexit 1\n".into()),
            (root.join("bin/brew"), "#!/bin/sh\nif [ -n \"$SUDO_ASKPASS\" ]; then\nfor step in 1 2 3; do \"$SUDO_ASKPASS\" >/dev/null 2>&1 || :; done\nfi\nprintf 'completed\\n'\n".into()),
        ] {
            crate::test_support::write_executable(&path, script).unwrap();
        }
        let binary = contents.join("MacOS/askpass-test");
        crate::test_support::copy_executable(std::env::current_exe().unwrap(), &binary).unwrap();
        let output = Command::new(&binary)
            .args([
                "--exact",
                "host::askpass_tests::bundled_brew_calls_share_cancellation_but_reads_and_automatic_writes_never_prompt",
                "--nocapture",
            ])
            .env(REENTRY, &root)
            .output()
            .unwrap();
        fs::remove_dir_all(root).unwrap();
        let transcript = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{transcript}");
    }
    #[test]
    fn askpass_cancellation_is_private_and_never_reuses_an_existing_directory() {
        use std::os::unix::fs::PermissionsExt;
        const FIXTURE: &str = "PKGDECK_TEST_ASKPASS_COLLISIONS";
        if let Some(root) = std::env::var_os(FIXTURE).map(PathBuf::from) {
            assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
            assert!(root
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("pkgdeck-askpass-scope-")));
            let first = AskpassRun::create_in(&root).expect("prepare the first private directory");
            assert_eq!(
                fs::metadata(&first.0)
                    .expect("read its permissions")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
            fs::write(first.0.join("cancelled"), "").expect("mark the old job as stopped");
            let next = AskpassRun::create_in(&root).expect("skip the existing directory");
            assert_ne!(first.0, next.0);
            assert!(!next.0.join("cancelled").exists());
            let path = first.0.clone();
            drop(first);
            assert!(!path.exists());
            drop(next);
            let file = root.join("file");
            fs::write(&file, "fixture").expect("put a file where the directory should be");
            let failure = AskpassRun::create_in(&file)
                .err()
                .expect("a file is not a parent directory");
            assert_eq!(failure.kind(), std::io::ErrorKind::NotADirectory);
            return;
        }
        let root =
            std::env::temp_dir().join(format!("pkgdeck-askpass-scope-{}", std::process::id()));
        fs::create_dir(&root).expect("create a private fixture directory");
        let mut child = std::process::Command::new(std::env::current_exe().expect("test binary"));
        child.env(FIXTURE, &root).args([
            "--exact",
            "host::askpass_tests::askpass_cancellation_is_private_and_never_reuses_an_existing_directory",
        ]);
        let result = process::run(
            child,
            Limits {
                timeout: std::time::Duration::from_secs(5),
                ..Limits::default()
            },
            &Cancellation::default(),
            false,
        );
        fs::remove_dir_all(root).expect("remove the isolated fixture");
        let result = result.expect("the collision and invalid-parent checks must finish");
        let summary = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.code == Some(0) && summary.contains("1 passed; 0 failed"),
            "{summary}"
        );
    }
    #[test]
    fn homebrew_asks_for_passwords_with_the_bundled_dialog() {
        let bundle = std::env::temp_dir()
            .join(format!("pkgdeck-askpass-{}", std::process::id()))
            .join("PkgDeck.app/Contents");
        fs::create_dir_all(bundle.join("MacOS")).unwrap();
        fs::create_dir_all(bundle.join("Resources")).unwrap();
        let executable = bundle.join("MacOS/pkgdeck");
        let mut env = BTreeMap::new();
        let cancel = Cancellation::default();
        use_askpass(&mut env, Some(&executable), &cancel).unwrap();
        assert!(env.is_empty(), "no helper, no prompt");
        let helper = bundle.join("Resources/pkgdeck-askpass");
        fs::write(&helper, "#!/bin/sh\n").unwrap();
        // An allocation failure is shared too, and never falls back to an
        // unscoped helper that could keep asking indefinitely.
        let failed = Cancellation::default();
        let problem = ExecutionError::Io("fixture: no private directory".into());
        assert!(failed.askpass.set(Err(problem.clone())).is_ok());
        assert_eq!(
            use_askpass(&mut env, Some(&executable), &failed),
            Err(problem)
        );
        assert!(env.is_empty());
        use_askpass(&mut env, Some(&executable), &cancel).unwrap();
        assert_eq!(
            env.get(&OsString::from("SUDO_ASKPASS")),
            Some(&helper.clone().into_os_string())
        );
        let marker = PathBuf::from(
            env.get(&OsString::from("HOMEBREW_PKGDECK_ASKPASS_DIR"))
                .unwrap(),
        );
        assert!(marker.is_dir());
        fs::write(marker.join("cancelled"), "").unwrap();
        let mut later = BTreeMap::new();
        let observed = cancel.with_output(std::sync::Arc::new(|_| {}));
        use_askpass(&mut later, Some(&executable), &observed).unwrap();
        assert_eq!(
            later, env,
            "all brew calls in a job share the same cancellation"
        );
        drop(observed);
        assert!(marker.exists());
        drop(cancel);
        assert!(!marker.exists());
        let mut own = BTreeMap::from([(
            OsString::from("SUDO_ASKPASS"),
            OsString::from("/usr/local/bin/mine"),
        )]);
        use_askpass(&mut own, Some(&executable), &Cancellation::default()).unwrap();
        assert_eq!(
            own.get(&OsString::from("SUDO_ASKPASS")),
            Some(&OsString::from("/usr/local/bin/mine"))
        );
        let mut none = BTreeMap::new();
        use_askpass(&mut none, None, &Cancellation::default()).unwrap();
        assert!(none.is_empty());
        fs::remove_dir_all(bundle.parent().unwrap().parent().unwrap()).unwrap();
    }
}

#[cfg(test)]
mod host_output_tests {
    use super::*;

    #[test]
    fn package_and_container_commands_preserve_large_but_complete_replies() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-engine-and-venv-{}", std::process::id()));
        let bin = root.join("bin");
        let venv = root.join("venv");
        fs::create_dir_all(&bin).expect("make the fake container tool directory");
        fs::create_dir_all(venv.join("bin")).expect("make the fake interpreter directory");
        fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").expect("mark the fake venv");
        let stdout = "#!/bin/sh\nprintf '%2097152s' x\n";
        crate::test_support::write_executable(bin.join("pkgdeck-container-fixture"), stdout)
            .expect("fake container tool");
        crate::test_support::write_executable(venv.join("bin/python"), stdout)
            .expect("fake python tool");
        let host = Host::new(
            Runtime::Native,
            BTreeMap::from([("PATH".into(), bin.into_os_string())]),
        );
        let cancel = Cancellation::default();
        for output in [
            host.container_engine("pkgdeck-container-fixture", "Fixture", &[], &cancel, false),
            host.venv_pip(&venv, &["list".into()], &cancel, false),
            host.refresh_index("pkgdeck-container-fixture", &[], &cancel),
        ] {
            let result = output.expect("read a complete report from the fake tool");
            assert_eq!(result.stdout.len(), 2_097_152);
            assert_eq!(result.stdout.last(), Some(&b'x'));
            assert!(!result.truncated);
        }
        fs::remove_dir_all(root).expect("remove the fixtures");
    }

    #[test]
    fn development_tool_output_and_environment_stay_with_one_invocation() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-development-output-{}", std::process::id()));
        fs::create_dir(&root).expect("make the private tool directory");
        crate::test_support::write_executable(
            root.join("pkgdeck-fixture"),
            "#!/bin/sh\nprintf '%s\\n' \"${PKGDECK_TEST_EXTRA-unset}\"\nprintf '%2097152s' x\n",
        )
        .expect("make a fake development tool");
        let host = Host::new(
            Runtime::Native,
            BTreeMap::from([("PATH".into(), root.clone().into_os_string())]),
        );
        let cancel = Cancellation::default();
        let tool = |env: &[(&str, OsString)]| {
            host.dev_tool_with("pkgdeck-fixture", "Fixture", &[], env, &cancel, false)
                .expect("read the output of the fake tool")
        };
        for (result, prefix) in [
            (
                tool(&[("PKGDECK_TEST_EXTRA", "scoped".into())]),
                b"scoped\n".as_slice(),
            ),
            (tool(&[]), b"unset\n".as_slice()),
        ] {
            assert_eq!(result.stdout.len(), prefix.len() + 2_097_152);
            assert!(result.stdout.starts_with(prefix));
            assert!(!result.truncated);
        }
        fs::remove_dir_all(root).expect("remove the test tool");
    }

    #[test]
    fn the_two_brew_installation_lists_cache_reads_but_never_writes() {
        const FIXTURE: &str = "PKGDECK_TEST_BREW_LIST_CACHE";
        if let Some(root) = std::env::var_os(FIXTURE).map(PathBuf::from) {
            assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
            assert_eq!(
                std::env::var_os("XDG_CACHE_HOME"),
                Some(root.join("cache").into_os_string())
            );
            let host = Host::new(
                Runtime::Native,
                BTreeMap::from([
                    ("HOME".into(), root.clone().into_os_string()),
                    ("PATH".into(), root.join("bin").into_os_string()),
                ]),
            );
            let cancel = Cancellation::default();
            let run = |args: &[&str], write| {
                let args: Vec<_> = args.iter().map(OsString::from).collect();
                host.brew_asking(&args, &cancel, write, false)
                    .expect("read the fake brew reply")
            };
            let large = run(&["large"], false);
            assert_eq!(large.stdout.len(), 2_097_152);
            assert!(!large.truncated);
            for (args, changed) in [
                (&["info", "--json=v2", "--installed"][..], "formula"),
                (&["info", "--json=v2", "--cask", "--installed"][..], "cask"),
            ] {
                let report = root.join("live-listing");
                fs::write(&report, "first\n").expect("set the initial fake inventory");
                assert_eq!(run(args, false).stdout, b"first\n");
                fs::write(&report, "changed\n").expect("make the next actual reply different");
                assert_eq!(
                    run(args, false).stdout,
                    b"first\n",
                    "the unchanged view uses its cache"
                );
                assert_eq!(
                    run(args, true).stdout,
                    b"changed\n",
                    "a write bypasses the read cache"
                );
                fs::create_dir(root.join("Cellar").join(changed))
                    .expect("change a watched install");
                assert_eq!(
                    run(args, false).stdout,
                    b"changed\n",
                    "a changed install invalidates the cache"
                );
            }
            return;
        }
        let root =
            std::env::temp_dir().join(format!("pkgdeck-brew-list-cache-{}", std::process::id()));
        fs::create_dir(&root).expect("make the private brew fixture");
        fs::create_dir(root.join("bin")).expect("make the fixture bin");
        fs::create_dir(root.join("Cellar")).expect("make a watched install folder");
        crate::test_support::write_executable(root.join("bin/brew"), "#!/bin/sh\nif [ \"$1\" = large ]; then printf '%2097152s' x; else /bin/cat \"$HOME/live-listing\"; fi\n")
            .expect("make a fake brew executable");
        let output = Command::new(std::env::current_exe().expect("test binary"))
            .env(FIXTURE, &root)
            .env("XDG_CACHE_HOME", root.join("cache"))
            .env_remove("PKGDECK_NO_CACHE")
            .args(["--exact", "host::host_output_tests::the_two_brew_installation_lists_cache_reads_but_never_writes"])
            .output()
            .expect("run the brew checks with an isolated cache");
        fs::remove_dir_all(root).expect("remove the fixture");
        let summary = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && summary.contains("1 passed; 0 failed"),
            "{summary}"
        );
    }

    #[test]
    fn the_macos_tool_can_read_only_this_process_from_ps() {
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let pid = std::process::id();
        let result = host
            .macos_tool(
                Path::new("/bin/ps"),
                &[
                    "-p".into(),
                    pid.to_string().into(),
                    "-o".into(),
                    "pid=".into(),
                ],
                &Cancellation::default(),
                false,
            )
            .expect("read the PID of the test process");
        assert_eq!(result.code, Some(0));
        assert_eq!(
            String::from_utf8_lossy(&result.stdout).trim().parse(),
            Ok(pid)
        );
    }

    #[test]
    fn the_macos_tool_accepts_exactly_four_mib_before_truncating_output() {
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let cancel = Cancellation::default();
        for (length, truncated) in [(4_194_304_i32, false), (4_194_305, true)] {
            let result = host
                .macos_tool_using(
                    Path::new("/bin/ps"),
                    &[],
                    &cancel,
                    false,
                    |launch, limits, token, write| {
                        assert_eq!(launch.program(), std::ffi::OsStr::new("/bin/ps"));
                        assert!(!write);
                        let mut fixture = Command::new("/bin/sh");
                        fixture.args(["-c", "printf '%*s' \"$1\" x", "sh", &length.to_string()]);
                        process::run(fixture, limits, token, write)
                    },
                )
                .expect("read the fixture at the macOS command's real limit");
            assert_eq!(result.code, Some(0));
            assert_eq!(result.stdout.len(), 4_194_304);
            assert_eq!(result.truncated, truncated);
        }
    }

    #[test]
    fn an_updater_keeps_output_through_exactly_one_mib() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-standalone-output-{}", std::process::id()));
        fs::create_dir(&root).expect("make the updater fixture directory");
        let updater = root.join("updater");
        crate::test_support::write_executable(&updater, "#!/bin/sh\nprintf '%*s' \"$1\" x\n")
            .expect("make a fake updater");
        let host = Host::new(
            Runtime::Native,
            BTreeMap::from([("HOME".into(), root.clone().into_os_string())]),
        );
        let cancel = Cancellation::default();
        for (length, truncated) in [(1_048_576, false), (1_048_577, true)] {
            let result = host
                .standalone_write_within(
                    &updater,
                    &[length.to_string().into()],
                    &[],
                    std::time::Duration::from_secs(5),
                    &cancel,
                )
                .expect("read from the fake updater");
            assert_eq!(result.code, Some(0));
            assert_eq!(result.stdout.len(), 1_048_576);
            assert_eq!(result.truncated, truncated);
        }
        fs::remove_dir_all(root).expect("remove the private updater fixture");
    }
}

pub const BACKENDS: &[(&str, &str)] = &[
    ("APT", "apt-get"),
    ("DNF", "dnf"),
    ("Pacman", "pacman"),
    ("Zypper", "zypper"),
    ("apk", "apk"),
    ("XBPS", "xbps-install"),
    ("MacPorts", "port"),
    ("Nix", "nix"),
    ("Flatpak", "flatpak"),
    ("Snap", "snap"),
    ("Firmware (fwupd)", "fwupdmgr"),
    ("Mac App Store (mas)", "mas"),
    ("Homebrew", "brew"),
    ("Docker", "docker"),
    ("Podman", "podman"),
    ("Toolbx", "toolbox"),
    ("Distrobox", "distrobox"),
    ("Cargo", "cargo"),
    ("rustup", "rustup"),
    ("Go", "go"),
    (".NET", "dotnet"),
    ("npm", "npm"),
    ("pnpm", "pnpm"),
    ("Bun", "bun"),
    ("pip (virtual environment)", "pip3"),
    ("pipx", "pipx"),
    ("uv", "uv"),
    ("mise", "mise"),
    ("pixi", "pixi"),
    ("conda", "conda"),
    ("Composer", "composer"),
    ("RubyGems", "gem"),
];

fn repository_install_args(
    source: &Path,
    backend: &str,
    suffix: &str,
    digest: &str,
) -> Result<Vec<OsString>, ExecutionError> {
    if !source.is_absolute()
        || !source.is_file()
        || digest.len() != 64
        || !digest.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(ExecutionError::Invalid("invalid repository file".into()));
    }
    let directory = match (backend, suffix) {
        ("apt", "sources" | "list") => "/etc/apt/sources.list.d",
        ("dnf", "repo") => "/etc/yum.repos.d",
        ("zypper", "repo") => "/etc/zypp/repos.d",
        _ => {
            return Err(ExecutionError::Invalid(
                "unsupported repository format".into(),
            ));
        }
    };
    let destination = Path::new(directory).join(format!("pkgdeck-{digest}.{suffix}"));
    Ok(vec![
        "--mode=0644".into(),
        "--no-target-directory".into(),
        "--".into(),
        source.as_os_str().to_os_string(),
        destination.as_os_str().to_os_string(),
    ])
}

#[cfg(test)]
mod repository_install_tests {
    use super::*;
    #[test]
    fn repository_destinations_are_fixed_and_content_addressed() {
        let source =
            std::env::temp_dir().join(format!("pkgdeck-repo-install-{}", std::process::id()));
        std::fs::write(&source, b"synthetic source").unwrap();
        let digest = "a".repeat(64);
        for (backend, suffix, destination) in [
            ("apt", "sources", "/etc/apt/sources.list.d"),
            ("apt", "list", "/etc/apt/sources.list.d"),
            ("dnf", "repo", "/etc/yum.repos.d"),
            ("zypper", "repo", "/etc/zypp/repos.d"),
        ] {
            let args = repository_install_args(&source, backend, suffix, &digest).unwrap();
            assert_eq!(args[0], "--mode=0644");
            assert_eq!(args[2], "--");
            assert_eq!(args[3], source.as_os_str());
            assert_eq!(
                Path::new(&args[4]).parent().unwrap(),
                Path::new(destination)
            );
            assert_eq!(
                Path::new(&args[4]).file_name().unwrap().to_str().unwrap(),
                format!("pkgdeck-{digest}.{suffix}")
            );
        }
        assert!(repository_install_args(&source, "apt", "repo", &digest).is_err());
        assert!(repository_install_args(&source, "apt", "sources", "unsafe").is_err());
        assert!(
            repository_install_args(Path::new("relative.sources"), "apt", "sources", &digest)
                .is_err()
        );
        std::fs::remove_file(source).unwrap();
    }
    #[test]
    fn each_bad_repository_install_argument_is_refused_on_its_own() {
        let folder = std::env::temp_dir().join(format!("pkgdeck-repo-args-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("synthetic.sources");
        std::fs::write(&file, b"synthetic source").unwrap();
        // A relative path that does name a file, so only "relative" is wrong.
        let relative = Path::new("Cargo.toml");
        assert!(relative.is_file() && !relative.is_absolute());
        let digest = "0123456789abcdef".repeat(4);
        assert!(repository_install_args(&file, "apt", "sources", &digest).is_ok());
        let slash = format!("{}/", "a".repeat(63));
        let rows = [
            (relative, digest.as_str(), "relative path"),
            (folder.as_path(), digest.as_str(), "folder, not a file"),
            (
                &folder.join("missing.sources"),
                digest.as_str(),
                "file that is not there",
            ),
            (file.as_path(), &digest[..63], "63 hex digits"),
            (file.as_path(), &format!("{digest}0"), "65 hex digits"),
            (file.as_path(), slash.as_str(), "64 characters with a slash"),
            (file.as_path(), &"g".repeat(64), "64 characters, not hex"),
            (file.as_path(), "", "no digest"),
        ];
        let accepted: Vec<_> = rows
            .iter()
            .filter_map(|(path, digest, why)| {
                repository_install_args(path, "apt", "sources", digest)
                    .is_ok()
                    .then_some(*why)
            })
            .collect();
        assert!(accepted.is_empty(), "accepted: {accepted:?}");
        // A digest that could leave the folder never reaches the destination.
        let escape = format!("../{}", "a".repeat(61));
        assert_eq!(escape.len(), 64);
        assert!(repository_install_args(&file, "apt", "sources", &escape).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn reviewed_repository_write_passes_only_fixed_install_arguments() {
        let source =
            std::env::temp_dir().join(format!("pkgdeck-reviewed-source-{}", std::process::id()));
        std::fs::write(&source, b"synthetic source").unwrap();
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let digest = "b".repeat(64);
        let result = host
            .install_repository_file_with(&source, "apt", "sources", &digest, |args| {
                assert_eq!(args[0], "--mode=0644");
                assert_eq!(args[1], "--no-target-directory");
                assert_eq!(args[2], "--");
                assert_eq!(args[3], source.as_os_str());
                assert_eq!(
                    args[4],
                    OsString::from(format!("/etc/apt/sources.list.d/pkgdeck-{digest}.sources"))
                );
                Ok(Completion {
                    code: Some(0),
                    signal: None,
                    stdout: vec![],
                    stderr: vec![],
                    truncated: false,
                    cancellation_deferred: false,
                })
            })
            .unwrap();
        assert_eq!(result.code, Some(0));
        assert!(host
            .install_repository_file_with(&source, "apt", "repo", &digest, |_| panic!(
                "must not run an unsupported write"
            ))
            .is_err());
        assert!(host
            .install_repository_file(
                &source,
                "apt",
                "repo",
                &digest,
                Authorization::Polkit,
                &Cancellation::default(),
            )
            .is_err());
        std::fs::remove_file(source).unwrap();
    }
    #[test]
    fn one_click_hands_the_reviewed_path_to_the_native_ui() {
        let root = std::env::temp_dir().join(format!(
            "pkgdeck-one-click-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("synthetic.ymp");
        let record = root.join("record");
        let executable = root.join("OneClickInstallUI");
        std::fs::write(&source, b"<metapackage/>").unwrap();
        crate::test_support::write_executable(
            &executable,
            format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", record.display()),
        )
        .unwrap();
        let host = Host::new(Runtime::Native, BTreeMap::new());
        let cancel = Cancellation::default();
        let installed = Path::new("/usr/sbin/OneClickInstallUI").exists()
            || Path::new("/usr/bin/OneClickInstallUI").exists();
        let one_click = || host.one_click(&source, &cancel);
        assert!(installed || matches!(one_click(), Err(ExecutionError::Disabled(_))));
        assert!(host
            .one_click_with_candidates(&source, &cancel, &[Path::new("/missing/OneClickInstallUI")])
            .is_err());
        let result = host
            .one_click_with_candidates(&source, &cancel, &[&executable])
            .unwrap();
        assert_eq!(result.code, Some(0));
        assert_eq!(
            std::fs::read_to_string(record).unwrap(),
            source.to_str().unwrap()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}

impl Host {
    pub fn current() -> Self {
        let mut env = std::env::vars_os().collect();
        let runtime = Runtime::detect(&env, Path::new("/.flatpak-info").exists());
        if runtime == Runtime::Flatpak {
            // Never reinterpret sandbox HOME/XDG/PATH as host configuration.
            env = flatpak_host_environment().unwrap_or_default();
        }
        Self::new(runtime, env)
    }

    pub fn new(runtime: Runtime, source: BTreeMap<OsString, OsString>) -> Self {
        let excluded = ["APPDIR", "SNAP"]
            .into_iter()
            .filter_map(|name| source.get(&OsString::from(name)))
            .map(PathBuf::from)
            .map(|path| fs::canonicalize(&path).unwrap_or(path))
            // An empty variable names no folder. Every path starts with
            // the empty path, so it would exclude them all.
            .filter(|path| path.is_absolute())
            .collect::<Vec<_>>();
        let mut env = BTreeMap::new();
        // No LD_*, PYTHONPATH, NODE_OPTIONS, APT_CONFIG, shell startup files,
        // or Qt plugin variables are inherited by host tools.
        // The second list carries explicit manager homes/selections only.
        for name in [
            "HOME",
            "USER",
            "LOGNAME",
            "TERM",
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XAUTHORITY",
            "DBUS_SESSION_BUS_ADDRESS",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_DATA_DIRS",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "SSH_AUTH_SOCK",
            "VIRTUAL_ENV",
            "PIPX_HOME",
            "PIPX_BIN_DIR",
            "UV_TOOL_DIR",
            "MISE_DATA_DIR",
            "MISE_CONFIG_DIR",
            "MISE_GLOBAL_CONFIG_FILE",
            "MISE_INSTALLS_DIR",
            "MISE_STATE_DIR",
            "MISE_CACHE_DIR",
            // Go and .NET: where their tools install and which proxy to use.
            "GOBIN",
            "GOPATH",
            "GOROOT",
            "GOPROXY",
            "DOTNET_ROOT",
            "DOTNET_CLI_HOME",
            // Build caches that Clean empties, when moved.
            "GOCACHE",
            "GOMODCACHE",
            "GRADLE_USER_HOME",
            "YARN_CACHE_FOLDER",
            "SCCACHE_DIR",
            "PIP_CACHE_DIR",
            // Where Hugging Face keeps models, and Android its SDK and
            // emulators, for the cleanup tasks that look there.
            "HF_HOME",
            "HF_HUB_CACHE",
            "ANDROID_HOME",
            "ANDROID_SDK_ROOT",
            "ANDROID_USER_HOME",
            "ANDROID_AVD_HOME",
            // A custom Homebrew location (command ownership) and cache
            // (when cached Homebrew listings expire).
            "HOMEBREW_PREFIX",
            "HOMEBREW_CACHE",
            // pixi and the conda family: their homes, and the manager a
            // `conda init` shell names.
            "PIXI_HOME",
            "CONDA_EXE",
            "MAMBA_EXE",
            "MAMBA_ROOT_PREFIX",
            "CONDARC",
            "CONDA_ENVS_PATH",
            "CONDA_PKGS_DIRS",
            // pnpm refuses global commands when PNPM_HOME is set in the
            // session but missing here; Cargo and Bun read theirs too.
            "PNPM_HOME",
            // Node version managers, where they keep node, npm and pnpm.
            "FNM_DIR",
            "NVM_DIR",
            "VOLTA_HOME",
            "ASDF_DATA_DIR",
            "NODENV_ROOT",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "BUN_INSTALL",
            "COMPOSER_HOME",
            "GEM_HOME",
            "CODEX_HOME",
            "CODEX_INSTALL_DIR",
            "CLAUDE_CONFIG_DIR",
            "GROK_BIN_DIR",
            "AVM_HOME",
            "FOUNDRY_DIR",
            "CUA_HOME",
            "CUA_DRIVER_RS_HOME",
            "DISABLE_UPDATES",
            // Oh My Zsh's checkout and its custom plugins and themes.
            "ZSH",
            "ZSH_CUSTOM",
        ] {
            if let Some(value) = source.get(&OsString::from(name)) {
                env.insert(name.into(), value.clone());
            }
        }
        // A first `dotnet` run would otherwise print a welcome banner, send
        // telemetry, create an HTTPS development certificate and edit the
        // user's PATH setup, none of which a tool listing should do.
        for (name, value) in [
            ("DOTNET_CLI_TELEMETRY_OPTOUT", "1"),
            ("DOTNET_NOLOGO", "1"),
            ("DOTNET_GENERATE_ASPNET_CERTIFICATE", "false"),
            ("DOTNET_ADD_GLOBAL_TOOLS_TO_PATH", "false"),
            // Git fails instead of waiting for a password nobody can type.
            ("GIT_TERMINAL_PROMPT", "0"),
        ] {
            env.insert(name.into(), value.into());
        }
        let path = source
            .get(&OsString::from("PATH"))
            .cloned()
            .unwrap_or_else(|| {
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into()
            });
        let dirs: Vec<_> = std::env::split_paths(&path)
            .filter(|p| p.is_absolute() && !excluded.iter().any(|root| p.starts_with(root)))
            .collect();
        env.insert(
            "PATH".into(),
            std::env::join_paths(dirs).expect("PATH entries came from split_paths"),
        );
        env.insert("LC_ALL".into(), "C".into());
        env.insert("LANG".into(), "C".into());
        Self {
            runtime,
            env,
            excluded,
            #[cfg(target_os = "linux")]
            portal: crate::portal::Portal::session(),
        }
    }

    /// Fake the host: host commands run `bridge` here, with the arguments
    /// `flatpak-spawn --host` would get. A missing one means no host.
    #[cfg(test)]
    #[cfg(target_os = "linux")]
    pub(crate) fn set_bridge_for_tests(&mut self, bridge: &Path) {
        self.portal = crate::portal::fake(bridge);
    }

    /// Read one sanitized environment value (for example `HOME`) without
    /// exposing the whole map. Tool homes derive from this, never from PATH.
    pub fn var(&self, name: &str) -> Option<OsString> {
        self.env.get(&OsString::from(name)).cloned()
    }

    /// Translate a host path for local filesystem inspection inside Flatpak.
    /// Executable arguments always retain their original host paths.
    pub fn filesystem_path(&self, path: &Path) -> PathBuf {
        if self.runtime == Runtime::Flatpak
            && ["/usr", "/etc", "/bin", "/sbin", "/lib", "/lib32", "/lib64"]
                .iter()
                .any(|root| path.starts_with(root))
        {
            Path::new("/run/host").join(path.strip_prefix("/").unwrap())
        } else {
            path.to_owned()
        }
    }

    /// Whether `path` is an executable file on the host.
    fn host_file(&self, path: &Path) -> Result<bool, ExecutionError> {
        if self.runtime != Runtime::Flatpak {
            return Ok(
                path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
            );
        }
        // Validate in the host namespace: sandbox symlinks and runtime files
        // cannot prove that a host executable exists or is runnable.
        for flag in ["-f", "-x"] {
            let command =
                self.flatpak_host_command(Path::new("/usr/bin/test"), &[flag.into(), path.into()])?;
            let result = process::run(command, Limits::default(), &Cancellation::default(), false)?;
            match result.code {
                Some(0) => {}
                Some(1) => return Ok(false),
                _ => return Err(ExecutionError::Failed(result)),
            }
        }
        Ok(true)
    }

    /// Resolve on the host, never by running a shell or probing a packaged runtime.
    pub fn resolve(&self, name: &str) -> Result<Option<PathBuf>, ExecutionError> {
        if name.is_empty() || name.contains('/') {
            return Err(ExecutionError::Invalid(
                "expected an executable name".into(),
            ));
        }
        let path = &self.env[&OsString::from("PATH")];
        if self.runtime == Runtime::Flatpak {
            for dir in std::env::split_paths(path) {
                let candidate = dir.join(name);
                // A cheap mapped filesystem check avoids a host round trip
                // for absent directories; final validation is always remote.
                if fs::symlink_metadata(self.filesystem_path(&candidate)).is_ok()
                    && self.host_file(&candidate)?
                {
                    return Ok(Some(candidate));
                }
            }
            return Ok(None);
        }
        Ok(std::env::split_paths(path).find_map(|dir| {
            let candidate = dir.join(name);
            let target = fs::canonicalize(&candidate).ok()?;
            if self.excluded.iter().any(|root| target.starts_with(root)) {
                return None;
            }
            let metadata = fs::metadata(&target).ok()?;
            (metadata.is_file()
                && rustix::fs::access(&candidate, rustix::fs::Access::EXEC_OK).is_ok())
            .then_some(candidate)
        }))
    }

    pub(crate) fn command(
        &self,
        executable: &Path,
        args: &[OsString],
    ) -> Result<Launch, ExecutionError> {
        if !executable.is_absolute() {
            return Err(ExecutionError::Invalid(
                "host executable must be absolute".into(),
            ));
        }
        if self.runtime == Runtime::Flatpak {
            return self.flatpak_host_command(executable, args);
        }
        let mut command = Command::new(executable);
        command
            .args(args)
            .env_clear()
            .envs(&self.env)
            .current_dir("/");
        Ok(command.into())
    }

    /// Unprivileged bounded execution; arguments are never interpreted by a shell.
    pub fn read(
        &self,
        executable: &Path,
        args: &[OsString],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        process::run(self.command(executable, args)?, limits, cancel, false)
    }

    /// Run a program PkgDeck ships, such as the APT helper. Inside the
    /// Flatpak it runs in the sandbox next to PkgDeck, never on the host,
    /// with only the locale and `env`: host variables don't fit the sandbox.
    pub fn read_bundled(
        &self,
        executable: &Path,
        args: &[OsString],
        env: &[(&str, &str)],
        limits: Limits,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        if self.runtime != Runtime::Flatpak {
            let mut command = self.command(executable, args)?;
            command.envs(env.iter().copied());
            return process::run(command, limits, cancel, false);
        }
        let mut command = Command::new(executable);
        command
            .args(args)
            .env_clear()
            .envs(self.env.iter().filter(|(name, _)| {
                matches!(
                    name.to_str(),
                    Some("LANG" | "LANGUAGE" | "LC_ALL" | "LC_MESSAGES")
                )
            }))
            .envs(env.iter().copied())
            .current_dir("/");
        process::run(command, limits, cancel, false)
    }

    /// The fixed macOS programs app removal runs as the invoking user:
    /// `/bin/ps` to see which apps are open and `/usr/bin/trash` to move an
    /// app the user owns to their Trash. Nothing else runs through here.
    pub fn macos_tool(
        &self,
        executable: &Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.macos_tool_using(executable, args, cancel, write, process::run)
    }

    fn macos_tool_using(
        &self,
        executable: &Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        run: impl FnOnce(Launch, Limits, &Cancellation, bool) -> Result<Completion, ExecutionError>,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        if !matches!(executable.to_str(), Some("/bin/ps" | "/usr/bin/trash")) {
            return Err(ExecutionError::Invalid(format!(
                "{} is not a macOS tool PkgDeck runs",
                executable.display()
            )));
        }
        run(
            self.command(executable, args)?,
            Limits {
                timeout: std::time::Duration::from_secs(60),
                output_bytes: 4 * 1024 * 1024,
            },
            cancel,
            write,
        )
    }

    /// Add `dir` to PATH, `first` or last, without adding duplicates. A folder
    /// whose name can't join PATH (it has a `:`) is left out.
    fn add_to_path(&mut self, dir: &Path, first: bool) {
        let key = OsString::from("PATH");
        let mut dirs: Vec<PathBuf> = std::env::split_paths(&self.env[&key]).collect();
        if first {
            if dirs.first().is_some_and(|existing| existing == dir) {
                return;
            }
            dirs.retain(|existing| existing != dir);
            dirs.insert(0, dir.to_owned());
        } else {
            if dirs.iter().any(|existing| existing == dir) {
                return;
            }
            dirs.push(dir.to_owned());
        }
        if let Ok(joined) = std::env::join_paths(dirs) {
            self.env.insert(key, joined);
        }
    }

    /// Run an already identified standalone installation as its owner. The
    /// adapter supplies fixed updater arguments, never a user shell command.
    pub(crate) fn standalone_write(
        &self,
        executable: &Path,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        // AVM builds solana-verify from source during an Anchor update, which
        // takes minutes on slower machines.
        self.standalone_write_within(
            executable,
            args,
            env,
            std::time::Duration::from_secs(900),
            cancel,
        )
    }

    /// `standalone_write` with a time limit of its own.
    pub(crate) fn standalone_write_within(
        &self,
        executable: &Path,
        args: &[OsString],
        env: &[(&str, OsString)],
        timeout: std::time::Duration,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(true)?;
        let mut host = self.clone();
        // Updaters such as AVM run Cargo themselves, which a desktop app's
        // PATH misses when rustup installed it in the user's home.
        if self.resolve("cargo")?.is_none() {
            if let Some(dir) = self
                .user_install("cargo")?
                .as_deref()
                .and_then(Path::parent)
            {
                host.add_to_path(dir, false);
            }
        }
        host.env.extend(
            env.iter()
                .map(|(key, value)| ((*key).into(), value.clone())),
        );
        let command = host.command(executable, args)?;
        process::run(
            command,
            Limits {
                timeout,
                output_bytes: 1024 * 1024,
            },
            cancel,
            true,
        )
    }

    /// Homebrew always runs as the invoking user, with automatic unrelated work disabled.
    /// Update checks call `brew update` themselves. `HOMEBREW_NO_AUTO_UPDATE` stays
    /// set so `info` and `upgrade` do not fetch on their own.
    pub fn brew(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.brew_asking(args, cancel, write, true)
    }
    /// [`Self::brew`], with `ask` saying whether a cask's sudo may show the
    /// password dialog. Automatic updates and the CLI pass false: sudo then
    /// runs only under a saved approval, or asks in the CLI's terminal.
    pub fn brew_asking(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        ask: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = self
            .resolve("brew")?
            .ok_or_else(|| ExecutionError::Disabled("Homebrew not found".into()))?;
        let mut host = self.clone();
        for name in [
            "HOMEBREW_NO_AUTO_UPDATE",
            "HOMEBREW_NO_INSTALL_CLEANUP",
            "HOMEBREW_NO_ANALYTICS",
            "HOMEBREW_NO_ENV_HINTS",
            "HOMEBREW_NO_COLOR",
        ] {
            host.env.insert(name.into(), "1".into());
        }
        use_brew_curl_config(
            &mut host.env,
            crate::cache::user_folder(|name| std::env::var_os(name)),
        );
        // The job's cancellation token owns the marker across every native
        // call, including checked casks updated with separate brew calls.
        if ask && write {
            use_askpass(
                &mut host.env,
                std::env::current_exe().ok().as_deref(),
                cancel,
            )?;
        }
        let run = || {
            let command = host.command(&path, args)?;
            process::run(
                command,
                Limits {
                    timeout: std::time::Duration::from_secs(120),
                    output_bytes: 32 * 1024 * 1024,
                },
                cancel,
                write,
            )
        };
        // The installed listings take seconds of Homebrew's own start-up, and
        // their answer only changes with what is installed, fetched cask and
        // formula data, taps, or Homebrew itself.
        let text: Vec<&str> = args.iter().filter_map(|arg| arg.to_str()).collect();
        let source = match text.as_slice() {
            ["info", "--json=v2", "--cask", "--installed"] => Some("homebrew-cask"),
            ["info", "--json=v2", "--installed"] => Some("homebrew"),
            _ => None,
        };
        let result = match source.filter(|_| !write && self.runtime.sees_host_files()) {
            Some(source) => crate::cache::completion(
                crate::cache::Store::user().as_ref(),
                source,
                "brew",
                &text,
                &self.brew_watches(&path, self.brew_cache_folder().as_deref()),
                &[],
                run,
            )?,
            None => run()?,
        };
        if result.code == Some(0) {
            Ok(result)
        } else {
            Err(ExecutionError::Failed(result))
        }
    }

    /// Where Homebrew answers may be kept between runs, and everything they
    /// depend on. `None` in a sandbox, without a cache, or without Homebrew.
    /// Homebrew says where its data is, since `brew.env` files can move it.
    pub fn brew_cache(&self) -> Option<(crate::cache::Store, Vec<crate::cache::Watch>)> {
        if !self.runtime.sees_host_files() {
            return None;
        }
        let brew = self.resolve("brew").ok().flatten()?;
        let asked = self
            .brew_asking(&["--cache".into()], &Cancellation::default(), false, false)
            .ok()?;
        let cache = PathBuf::from(String::from_utf8_lossy(&asked.stdout).trim());
        Some((
            crate::cache::Store::user()?,
            self.brew_details_watches(&brew, &cache)?,
        ))
    }

    /// Everything Homebrew package details depend on, with `cache` being
    /// Homebrew's cache folder. `None` when its fetched data isn't there, so
    /// a wrong folder turns keeping off instead of keeping stale details.
    pub(crate) fn brew_details_watches(
        &self,
        brew: &Path,
        cache: &Path,
    ) -> Option<Vec<crate::cache::Watch>> {
        if !cache.is_absolute() || !cache.join("api").is_dir() {
            return None;
        }
        Some(self.brew_watches(brew, Some(cache))).filter(|watches| !watches.is_empty())
    }

    /// Homebrew's cache folder as its default or `HOMEBREW_CACHE` puts it.
    fn brew_cache_folder(&self) -> Option<PathBuf> {
        self.var("HOMEBREW_CACHE")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                let home = self.var("HOME").map(PathBuf::from)?;
                Some(if cfg!(target_os = "macos") {
                    home.join("Library/Caches/Homebrew")
                } else {
                    self.var("XDG_CACHE_HOME")
                        .map(PathBuf::from)
                        .unwrap_or_else(|| home.join(".cache"))
                        .join("Homebrew")
                })
            })
    }

    /// Everything a Homebrew installed-package listing depends on, with
    /// `cache` being Homebrew's cache folder.
    pub(crate) fn brew_watches(
        &self,
        brew: &Path,
        cache: Option<&Path>,
    ) -> Vec<crate::cache::Watch> {
        use crate::cache::Watch;
        let brew = fs::canonicalize(brew).unwrap_or_else(|_| brew.to_owned());
        // bin/brew lives in the Homebrew repository, which is the prefix on
        // Apple Silicon and a Homebrew folder inside it elsewhere.
        let Some(repository) = brew.parent().and_then(Path::parent).map(Path::to_owned) else {
            return vec![];
        };
        let prefix = if repository
            .file_name()
            .is_some_and(|name| name == "Homebrew")
        {
            repository
                .parent()
                .map_or_else(|| repository.clone(), Path::to_owned)
        } else {
            repository.clone()
        };
        let mut watches = vec![
            Watch::tree(prefix.join("Caskroom"), 2),
            Watch::tree(prefix.join("Cellar"), 2),
            // Which installed version is linked.
            Watch::tree(prefix.join("var/homebrew/linked"), 1),
            Watch::tree(repository.join("Library/Taps"), 4),
            Watch::file(repository.join(".git/HEAD")),
        ];
        watches.extend(cache.map(|cache| Watch::tree(cache.join("api"), 2)));
        watches
    }

    /// Official installers put Cargo, rustup, Nix, pixi and the conda family outside
    /// the PATH a desktop app starts with, and Node version managers put npm and
    /// pnpm there only in a shell they set up. Only their fixed per-user locations,
    /// or the executable a `conda init` shell names, are tried.
    fn user_install(&self, name: &str) -> Result<Option<PathBuf>, ExecutionError> {
        let path = |key: &str| {
            self.var(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = path("HOME");
        let mut candidates = vec![];
        match name {
            "pixi" => {
                candidates.extend(path("PIXI_HOME").map(|dir| dir.join("bin/pixi")));
                candidates.extend(home.as_ref().map(|home| home.join(".pixi/bin/pixi")));
            }
            "conda" | "mamba" => {
                candidates.extend(path("CONDA_EXE").map(|exe| exe.with_file_name(name)));
                for dir in ["miniforge3", "miniconda3", "anaconda3", "mambaforge"] {
                    candidates.extend(
                        home.as_ref()
                            .map(|home| home.join(dir).join("bin").join(name)),
                    );
                }
            }
            // `go install` writes to GOBIN, else GOPATH/bin, else ~/go/bin.
            "go" => {
                candidates.extend(path("GOROOT").map(|dir| dir.join("bin/go")));
                candidates.push("/usr/local/go/bin/go".into());
                candidates.push("/opt/homebrew/bin/go".into());
            }
            "dotnet" => {
                candidates.extend(path("DOTNET_ROOT").map(|dir| dir.join("dotnet")));
                candidates.extend(home.as_ref().map(|home| home.join(".dotnet/dotnet")));
                candidates.push("/usr/local/share/dotnet/dotnet".into());
            }
            // rustup puts cargo and its own binary in the same folder.
            "cargo" | "rustup" => {
                candidates.extend(path("CARGO_HOME").map(|dir| dir.join("bin").join(name)));
                candidates.extend(home.as_ref().map(|home| home.join(".cargo/bin").join(name)));
            }
            // Single-user installs link into the profile; multi-user ones
            // into the default profile.
            "nix" => {
                candidates.extend(home.as_ref().map(|home| home.join(".nix-profile/bin/nix")));
                candidates.push("/nix/var/nix/profiles/default/bin/nix".into());
            }
            "micromamba" => {
                candidates.extend(path("MAMBA_EXE"));
                candidates.extend(home.as_ref().map(|home| home.join(".local/bin/micromamba")));
            }
            "bun" => {
                candidates.extend(path("BUN_INSTALL").map(|dir| dir.join("bin/bun")));
                candidates.extend(home.as_ref().map(|home| home.join(".bun/bin/bun")));
            }
            "uv" | "pipx" | "mise" => {
                candidates.extend(home.as_ref().map(|home| home.join(".local/bin").join(name)));
                candidates.extend(path("HOMEBREW_PREFIX").map(|dir| dir.join("bin").join(name)));
            }
            // The default Node of fnm, Volta, nvm, mise, asdf and nodenv, plus
            // standalone pnpm and HOMEBREW_PREFIX locations desktop PATH often misses.
            "node" | "npm" | "pnpm" => {
                let data = path("XDG_DATA_HOME")
                    .or_else(|| home.as_ref().map(|home| home.join(".local/share")));
                let fnm = [
                    path("FNM_DIR"),
                    data.as_ref().map(|data| data.join("fnm")),
                    home.as_ref().map(|home| home.join(".fnm")),
                    home.as_ref()
                        .map(|home| home.join("Library/Application Support/fnm")),
                ];
                for dir in fnm.into_iter().flatten() {
                    candidates.push(dir.join("aliases/default/bin").join(name));
                }
                candidates.extend(
                    path("VOLTA_HOME")
                        .or_else(|| home.as_ref().map(|home| home.join(".volta")))
                        .map(|dir| dir.join("bin").join(name)),
                );
                let nvm = path("NVM_DIR").or_else(|| home.as_ref().map(|home| home.join(".nvm")));
                candidates.extend(
                    nvm.and_then(|nvm| self.nvm_default(&nvm))
                        .map(|dir| dir.join("bin").join(name)),
                );
                candidates.extend(
                    path("MISE_DATA_DIR")
                        .or_else(|| data.as_ref().map(|data| data.join("mise")))
                        .map(|dir| dir.join("shims").join(name)),
                );
                candidates.extend(
                    path("ASDF_DATA_DIR")
                        .or_else(|| home.as_ref().map(|home| home.join(".asdf")))
                        .map(|dir| dir.join("shims").join(name)),
                );
                candidates.extend(
                    path("NODENV_ROOT")
                        .or_else(|| home.as_ref().map(|home| home.join(".nodenv")))
                        .map(|dir| dir.join("shims").join(name)),
                );
                if name == "pnpm" {
                    candidates.extend(
                        self.pnpm_home_candidates()
                            .into_iter()
                            .map(|dir| dir.join("pnpm")),
                    );
                }
                candidates.extend(path("HOMEBREW_PREFIX").map(|dir| dir.join("bin").join(name)));
            }
            _ => {}
        }
        for candidate in candidates {
            if candidate.file_name().is_some_and(|file| file == name)
                && self.host_file(&candidate)?
            {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }

    /// Standard pnpm global bin locations in priority order (`PNPM_HOME` first,
    /// then XDG/Linux and macOS defaults).
    fn pnpm_home_candidates(&self) -> Vec<PathBuf> {
        let path = |key: &str| {
            self.var(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = path("HOME");
        let data =
            path("XDG_DATA_HOME").or_else(|| home.as_ref().map(|home| home.join(".local/share")));
        [
            path("PNPM_HOME"),
            data.map(|data| data.join("pnpm")),
            home.map(|home| home.join("Library/pnpm")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Where `name` runs from: the PATH, or else a per-user install a
    /// desktop app's PATH misses (see [`Self::user_install`]).
    pub fn find(&self, name: &str) -> Result<Option<PathBuf>, ExecutionError> {
        match self.resolve(name)? {
            Some(path) => Ok(Some(path)),
            None => self.user_install(name),
        }
    }

    /// The Node nvm's `default` alias names: an exact version, or the newest
    /// installed one it starts with (`22`, `22.1`). Other aliases, such as
    /// `lts/*` or `node`, or a missing `default` alias, get the newest
    /// installed version.
    fn nvm_default(&self, nvm: &Path) -> Option<PathBuf> {
        let versions = nvm.join("versions/node");
        let numbers = |name: &str| -> Option<Vec<u64>> {
            name.strip_prefix('v')?
                .split('.')
                .map(|part| part.parse().ok())
                .collect()
        };
        let wanted: Option<Vec<u64>> =
            fs::read_to_string(self.filesystem_path(&nvm.join("alias/default")))
                .ok()
                .and_then(|alias| {
                    let alias = alias.trim().trim_start_matches('v');
                    alias.split('.').map(|part| part.parse().ok()).collect()
                });
        fs::read_dir(self.filesystem_path(&versions))
            .ok()?
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter_map(|name| Some((numbers(&name)?, name)))
            .filter(|(version, _)| {
                wanted
                    .as_ref()
                    .is_none_or(|wanted| version.starts_with(wanted))
            })
            .max()
            .map(|(_, name)| versions.join(name))
    }

    /// Development tools always run as the invoking user with a bounded
    /// output cap; arguments are never interpreted by a shell. `label` names
    /// the manager for disabled diagnostics.
    pub fn dev_tool(
        &self,
        executable: &str,
        label: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.dev_tool_with(executable, label, args, &[], cancel, write)
    }
    /// [`dev_tool`](Self::dev_tool) with extra variables set for this one run.
    pub fn dev_tool_with(
        &self,
        executable: &str,
        label: &str,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let mut host = std::borrow::Cow::Borrowed(self);
        if !env.is_empty() {
            let owned = host.to_mut();
            for (name, value) in env {
                owned.env.insert((*name).into(), value.clone());
            }
        }
        let path = match self.resolve(executable)? {
            Some(path) => path,
            None => {
                let path = self
                    .user_install(executable)?
                    .ok_or_else(|| ExecutionError::Disabled(format!("{label} not found")))?;
                // npm and pnpm start the `node` next to them, through PATH.
                // An install is found by its file name, so it has a folder.
                let dir = path.parent().expect("a found install has a folder");
                host.to_mut().add_to_path(dir, true);
                path
            }
        };
        // npm and pnpm scripts invoke `#!/usr/bin/env node` through PATH. When
        // pnpm/npm lives on PATH (or in PNPM_HOME) while Node lives in a
        // version manager (fnm, nvm, Volta, mise, asdf, nodenv), ensure `node`
        // is reachable on PATH too.
        if matches!(executable, "npm" | "pnpm") && host.resolve("node")?.is_none() {
            if let Some(node) = host.user_install("node")? {
                let dir = node.parent().expect("a found install has a folder");
                host.to_mut().add_to_path(dir, false);
            }
        }
        // pnpm 11+ refuses global commands when its configured global bin
        // directory exists on disk but is missing from a desktop app's PATH.
        if executable == "pnpm" {
            if let Some(dir) = host
                .pnpm_home_candidates()
                .into_iter()
                .find(|dir| self.filesystem_path(dir).is_dir())
            {
                host.to_mut().add_to_path(&dir, false);
            }
        }
        let command = host.command(&path, args)?;
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(300),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            write,
        )?;
        if result.code == Some(0) {
            Ok(result)
        } else {
            Err(ExecutionError::Failed(result))
        }
    }

    /// True when the `docker` executable is emulated by Podman (the
    /// `/usr/bin/docker` wrapper script or a symlink to `podman`). The Docker
    /// backend stays unregistered on such hosts so Podman remains the single
    /// source of truth for the shared image store.
    pub fn docker_is_podman_shim(&self) -> bool {
        let path = match self.resolve("docker").ok().flatten() {
            Some(path) => path,
            None => return false,
        };
        let probe = self.filesystem_path(&path);
        // Symlink directly to the podman binary.
        if fs::read_link(&probe)
            .ok()
            .is_some_and(|target| target.file_name().is_some_and(|name| name == "podman"))
        {
            return true;
        }
        // A path can have different names on disk. The device and inode
        // identify hard links and symlink chains that lead to the same file.
        // Only compare them when both programs are in this filesystem view.
        use std::os::unix::fs::MetadataExt;
        let identity = |path: &Path| {
            fs::metadata(path)
                .ok()
                .map(|metadata| (metadata.dev(), metadata.ino()))
        };
        if self.runtime != Runtime::Flatpak
            && self.resolve("podman").ok().flatten().is_some_and(|podman| {
                identity(&podman).is_some_and(|id| identity(&path) == Some(id))
            })
        {
            return true;
        }
        // Wrapper script that execs podman; ELF binaries are never parsed.
        let script = fs::metadata(&probe)
            .ok()
            .filter(|meta| meta.len() < 65536)
            .and_then(|_| fs::read(&probe).ok());
        script.is_some_and(|bytes| {
            let text = String::from_utf8_lossy(&bytes);
            text.starts_with("#!")
                && text.lines().any(|line| {
                    let line = line.trim();
                    line.starts_with("exec ")
                        && line
                            .split_whitespace()
                            .any(|word| word.trim_matches('"').rsplit('/').next() == Some("podman"))
                })
        })
    }

    /// Run Docker or Podman as the invoking user. Reads use a short deadline so
    /// a stopped daemon cannot stall every package view; pulls and removals keep
    /// the normal deferred-cancellation write contract.
    pub fn container_engine(
        &self,
        executable: &str,
        label: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = self
            .resolve(executable)?
            .ok_or_else(|| ExecutionError::Disabled(format!("{label} not found")))?;
        let command = self.command(&path, args)?;
        let result = process::run(
            command,
            Limits {
                timeout: if write {
                    std::time::Duration::from_secs(300)
                } else {
                    std::time::Duration::from_secs(8)
                },
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            write,
        )?;
        if result.code == Some(0) {
            Ok(result)
        } else {
            Err(ExecutionError::Failed(result))
        }
    }

    /// pip inside an explicitly selected virtual environment. `venv` must be
    /// the environment root; `<venv>/bin/python -m pip` is the only entry
    /// point so system pip is never touched. User-scoped like `dev_tool`.
    /// The interpreter symlink is deliberately never resolved: venv discovery
    /// uses `argv[0]`'s directory, and resolving it would escape into the
    /// base interpreter's site packages. A `pyvenv.cfg` marker is required.
    pub fn venv_pip(
        &self,
        venv: &Path,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        self.venv_pip_with(venv, args, &[], cancel, write)
    }
    /// [`venv_pip`](Self::venv_pip) with extra variables set for this one run.
    pub fn venv_pip_with(
        &self,
        venv: &Path,
        args: &[OsString],
        env: &[(&str, OsString)],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        if !venv.is_absolute() {
            return Err(ExecutionError::Invalid(
                "virtual environment path must be absolute".into(),
            ));
        }
        let python = venv.join("bin/python");
        let meta = fs::symlink_metadata(self.filesystem_path(&python)).map_err(|_| {
            ExecutionError::Disabled("pip virtual environment not found".to_string())
        })?;
        if !meta.file_type().is_symlink() && !meta.is_file() {
            return Err(ExecutionError::Disabled(
                "pip virtual environment not found".to_string(),
            ));
        }
        if fs::metadata(self.filesystem_path(&venv.join("pyvenv.cfg")))
            .map(|marker| !marker.is_file())
            .unwrap_or(true)
        {
            return Err(ExecutionError::Disabled(
                "pip virtual environment not found".to_string(),
            ));
        }
        // Where the python really is. The excluded roots are real paths too,
        // so a bundle is found under any name, also when it holds no more
        // than the environment's bin folder. The names count as well: a
        // root that was not there to resolve stays as it was named.
        let real_python =
            fs::canonicalize(self.filesystem_path(venv)).map(|real| real.join("bin/python"));
        if self.excluded.iter().any(|root| {
            real_python
                .as_ref()
                .is_ok_and(|real| real.starts_with(root))
                || venv.starts_with(root)
                || python.starts_with(root)
        }) {
            return Err(ExecutionError::Disabled(
                "pip virtual environment not found".to_string(),
            ));
        }
        if !self.host_file(&python)? {
            return Err(ExecutionError::Disabled(
                "pip virtual environment not found".to_string(),
            ));
        }
        let mut full = vec![OsString::from("-m"), OsString::from("pip")];
        full.extend(args.iter().cloned());
        let mut host = std::borrow::Cow::Borrowed(self);
        if !env.is_empty() {
            let owned = host.to_mut();
            for (name, value) in env {
                owned.env.insert((*name).into(), value.clone());
            }
        }
        let command = host.command(&python, &full)?;
        let result = process::run(
            command,
            Limits {
                timeout: std::time::Duration::from_secs(300),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            write,
        )?;
        if result.code == Some(0) {
            Ok(result)
        } else {
            Err(ExecutionError::Failed(result))
        }
    }

    /// APT-only authorization boundary.
    /// User-scoped tools never enter this path, and the frontend itself must not be root.
    pub fn apt(
        &self,
        action: AptAction,
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(true)?;
        let result = self.privileged(
            Path::new("/usr/bin/apt-get"),
            &action.arguments()?,
            authorization,
            cancel,
        )?;
        classify_apt(result)
    }

    /// Execute one validated APT transaction with several exact targets.
    pub fn apt_group(
        &self,
        actions: &[AptAction],
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        // A request that makes no sense is refused first, as root too.
        let arguments = AptAction::group_arguments(actions)?;
        refuse_root(true)?;
        classify_apt(self.privileged(
            Path::new("/usr/bin/apt-get"),
            &arguments,
            authorization,
            cancel,
        )?)
    }

    /// Runs Flatpak from the invoking user's sanitized environment. System writes
    /// use the same non-interactive authorization boundary as APT.
    pub fn flatpak(
        &self,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        system: bool,
        authorization: Authorization,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = if write && system {
            if self.runtime == Runtime::Flatpak {
                let path = Path::new("/usr/bin/flatpak");
                if !self.host_file(path)? {
                    return Err(ExecutionError::Disabled("system Flatpak not found".into()));
                }
                path.to_owned()
            } else {
                system_flatpak_path(Path::new("/usr/bin/flatpak"))?
            }
        } else {
            self.resolve("flatpak")?
                .ok_or_else(|| ExecutionError::Disabled("Flatpak not found".into()))?
        };
        if write && system {
            return self.privileged(&path, args, authorization, cancel);
        }
        let command = self.command(&path, args)?;
        let result = process::run(command, FLATPAK_QUERY_LIMITS, cancel, write)?;
        if result.code == Some(0) {
            Ok(result)
        } else {
            Err(ExecutionError::Failed(result))
        }
    }
}

// Remote catalog queries can download metadata on their first call. Keep
// them cancellable, but allow more time and output than local reads.
const FLATPAK_QUERY_LIMITS: Limits = Limits {
    timeout: std::time::Duration::from_secs(120),
    output_bytes: 32 * 1024 * 1024,
};

#[cfg(test)]
mod flatpak_limit_tests {
    use super::*;

    #[test]
    fn flatpak_query_limits_keep_a_large_catalog_reply_complete() {
        let mut fixture = Command::new("/bin/sh");
        fixture.args(["-c", "printf '%2097152s' x"]);
        let result = process::run(
            fixture,
            FLATPAK_QUERY_LIMITS,
            &Cancellation::default(),
            false,
        )
        .expect("read the catalog fixture at the production transfer limit");
        assert_eq!(result.stdout.len(), 2_097_152);
        assert_eq!(result.stdout.last(), Some(&b'x'));
        assert!(!result.truncated);
    }

    #[test]
    fn flatpak_queries_allow_more_time_and_output_than_plain_reads() {
        let plain = Limits::default();
        assert!(FLATPAK_QUERY_LIMITS.timeout > plain.timeout);
        assert!(FLATPAK_QUERY_LIMITS.output_bytes > plain.output_bytes);
    }
}

impl Host {
    pub fn system_flatpak_available(&self) -> bool {
        cfg!(target_os = "linux")
            && self
                .host_file(Path::new("/usr/bin/flatpak"))
                .unwrap_or(false)
    }

    /// `executable` on the host, from `/` with only the sanitized
    /// environment, through the Flatpak portal.
    fn flatpak_host_command(
        &self,
        executable: &Path,
        #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] args: &[OsString],
    ) -> Result<Launch, ExecutionError> {
        if !executable.is_absolute() {
            return Err(ExecutionError::Invalid(
                "host executable must be absolute".into(),
            ));
        }
        #[cfg(target_os = "linux")]
        {
            let argv = std::iter::once(executable.as_os_str().to_owned())
                .chain(args.iter().cloned())
                .collect();
            if let Some(program) = self.portal.program(argv, Some(self.env.clone())) {
                return Ok(Launch::host(program));
            }
        }
        Err(ExecutionError::Disabled(
            "Flatpak host bridge is unavailable".into(),
        ))
    }

    fn source_editor_path(
        &self,
        authorization: Authorization,
    ) -> Result<Option<PathBuf>, ExecutionError> {
        let authenticator = match authorization {
            Authorization::Polkit => Path::new("/usr/bin/pkexec"),
            Authorization::SudoNonInteractive => Path::new("/usr/bin/sudo"),
        };
        self.source_editor_path_with(
            authenticator,
            Path::new("/usr/bin/env"),
            &[
                Path::new("/usr/bin/software-properties-qt"),
                Path::new("/usr/bin/software-properties-gtk"),
            ],
        )
    }

    fn source_editor_path_with(
        &self,
        authenticator: &Path,
        env: &Path,
        editors: &[&Path],
    ) -> Result<Option<PathBuf>, ExecutionError> {
        if !cfg!(target_os = "linux")
            || self.resolve("apt-get")?.is_none()
            || !self.host_file(authenticator)?
            || !self.host_file(env)?
            || self.var("DISPLAY").is_none()
        {
            return Ok(None);
        }
        for path in editors {
            if self.host_file(path)? {
                return Ok(Some((*path).to_owned()));
            }
        }
        Ok(None)
    }

    pub fn source_editor_available(&self, authorization: Authorization) -> bool {
        self.source_editor_path(authorization)
            .ok()
            .flatten()
            .is_some()
    }

    fn source_editor_command(
        &self,
        authorization: Authorization,
        editor: &Path,
    ) -> Result<Launch, ExecutionError> {
        let authenticator = match authorization {
            Authorization::Polkit => Path::new("/usr/bin/pkexec"),
            Authorization::SudoNonInteractive => Path::new("/usr/bin/sudo"),
        };
        let mut args = match authorization {
            Authorization::Polkit => vec!["--disable-internal-agent".into()],
            Authorization::SudoNonInteractive => vec!["-n".into(), "--".into()],
        };
        args.push(Path::new("/usr/bin/env").as_os_str().to_owned());
        for name in ["DISPLAY", "XAUTHORITY"] {
            if let Some(value) = self.var(name) {
                let mut assignment = OsString::from(format!("{name}="));
                assignment.push(value);
                args.push(assignment);
            }
        }
        args.push(editor.as_os_str().to_owned());
        self.command(authenticator, &args)
    }

    fn run_source_editor(command: impl Into<Launch>) -> Result<(), ExecutionError> {
        let status = command
            .into()
            .status()
            .map_err(|error| ExecutionError::Io(error.to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(ExecutionError::Io(format!(
                "Software Sources exited with {status}"
            )))
        }
    }

    /// Run the distro editor with the authentication its desktop entry expects.
    pub fn open_source_editor(&self, authorization: Authorization) -> Result<(), ExecutionError> {
        let path = self.source_editor_path(authorization)?.ok_or_else(|| {
            ExecutionError::Disabled("APT Software Sources editor is unavailable".into())
        })?;
        Self::run_source_editor(self.source_editor_command(authorization, &path)?)
    }

    /// Install one reviewed repository definition under a content-addressed
    /// filename. The caller validates both bytes and kind before this boundary.
    pub(crate) fn install_repository_file(
        &self,
        source: &Path,
        backend: &str,
        suffix: &str,
        digest: &str,
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.install_repository_file_with(source, backend, suffix, digest, |args| {
            self.privileged(Path::new("/usr/bin/install"), args, authorization, cancel)
        })
    }

    fn install_repository_file_with(
        &self,
        source: &Path,
        backend: &str,
        suffix: &str,
        digest: &str,
        execute: impl FnOnce(&[OsString]) -> Result<Completion, ExecutionError>,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(true)?;
        let args = repository_install_args(source, backend, suffix, digest)?;
        execute(&args)
    }

    /// The distro's One Click installer owns its own preview and authorization.
    pub(crate) fn one_click(
        &self,
        source: &Path,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        self.one_click_with_candidates(
            source,
            cancel,
            &[
                Path::new("/usr/sbin/OneClickInstallUI"),
                Path::new("/usr/bin/OneClickInstallUI"),
            ],
        )
    }

    fn one_click_with_candidates(
        &self,
        source: &Path,
        cancel: &Cancellation,
        candidates: &[&Path],
    ) -> Result<Completion, ExecutionError> {
        let executable = candidates
            .iter()
            .map(|path| path.to_path_buf())
            .find(|path| self.host_file(path).unwrap_or(false))
            .ok_or_else(|| {
                ExecutionError::Disabled("openSUSE One Click installer is unavailable".into())
            })?;
        process::run(
            self.command(&executable, &[source.as_os_str().to_os_string()])?,
            Limits::default(),
            cancel,
            true,
        )
    }

    /// Runs a distro package manager. Writes always use a fixed system path before
    /// entering the authorization boundary, never an executable found in PATH.
    pub fn system_manager(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
        authorization: Authorization,
    ) -> Result<Completion, ExecutionError> {
        refuse_root(write)?;
        let path = if write {
            // Privileged writes only ever run the manager from its fixed
            // system location, never whatever PATH finds first.
            let dirs: &[&str] = match executable {
                "apk" => &["/sbin", "/usr/sbin"],
                "port" => &["/opt/local/bin"],
                "softwareupdate" => &["/usr/sbin"],
                // Moves a system-owned app to the Trash (see mac_apps.rs).
                "mv" => &["/bin"],
                _ => &["/usr/bin"],
            };
            let mut found = None;
            for dir in dirs {
                let path = Path::new(dir).join(executable);
                if self.host_file(&path)? {
                    found = Some(path);
                    break;
                }
            }
            found.ok_or_else(|| ExecutionError::Disabled(format!("{executable} not found")))?
        } else {
            match self.resolve(executable)? {
                Some(path) => path,
                // MacPorts' folder is rarely on a shell's PATH.
                None if executable == "port"
                    && self.host_file(Path::new("/opt/local/bin/port"))? =>
                {
                    PathBuf::from("/opt/local/bin/port")
                }
                None if executable == "softwareupdate"
                    && self.host_file(Path::new("/usr/sbin/softwareupdate"))? =>
                {
                    PathBuf::from("/usr/sbin/softwareupdate")
                }
                None => return Err(ExecutionError::Disabled(format!("{executable} not found"))),
            }
        };
        if write {
            self.privileged(&path, args, authorization, cancel)
        } else {
            let timeout = read_timeout(executable, args);
            let command = self.command(&path, args)?;
            let result = process::run(
                command,
                Limits {
                    timeout,
                    output_bytes: Limits::default().output_bytes,
                },
                cancel,
                false,
            )?;
            if result.code == Some(0) {
                Ok(result)
            } else {
                Err(ExecutionError::Failed(result))
            }
        }
    }

    /// Refresh an index the user owns, such as DNF's user cache or one of
    /// PkgDeck's own copies (see `private_index`). The first one downloads
    /// every index, which can take minutes.
    pub fn refresh_index(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let path = self
            .resolve(executable)?
            .ok_or_else(|| ExecutionError::Disabled(format!("{executable} not found")))?;
        let result = process::run(
            self.command(&path, args)?,
            Limits {
                timeout: std::time::Duration::from_secs(600),
                output_bytes: 32 * 1024 * 1024,
            },
            cancel,
            false,
        )?;
        if result.code == Some(0) {
            Ok(result)
        } else {
            Err(ExecutionError::Failed(result))
        }
    }

    fn privileged(
        &self,
        executable: &Path,
        args: &[OsString],
        authorization: Authorization,
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        if let Some(result) = crate::batch::run_in_scope(executable, args, cancel) {
            return result;
        }
        #[cfg(target_os = "macos")]
        if asks_macos_administrator(self.runtime, authorization) {
            return self.macos_administrator(executable, args, cancel);
        }
        let (program, mut prefixed) = authorization.prefix(executable);
        prefixed.extend(args.iter().cloned());
        let mut host = self.clone();
        host.env
            .insert("PATH".into(), "/usr/sbin:/usr/bin:/sbin:/bin".into());
        let command = host.command(Path::new(program), &prefixed)?;
        administrator_access(
            process::run(command, Limits::default(), cancel, true)?,
            authorization,
        )
    }
}

#[cfg(target_os = "macos")]
impl Host {
    /// Run one command as root after macOS's own administrator password
    /// dialog. Every argument is shell-quoted and then escaped for AppleScript,
    /// so no argument can change the command.
    fn macos_administrator(
        &self,
        executable: &Path,
        args: &[OsString],
        cancel: &Cancellation,
    ) -> Result<Completion, ExecutionError> {
        let script = administrator_script(executable, args)?;
        let mut host = self.clone();
        host.env
            .insert("PATH".into(), "/usr/sbin:/usr/bin:/sbin:/bin".into());
        let osascript = Path::new("/usr/bin/osascript");
        let command = host.command(osascript, &["-e".into(), script.into()])?;
        administrator_result(process::run(command, Limits::default(), cancel, true)?)
    }
}

/// macOS has no polkit; its system prompt is the administrator password
/// dialog. Only a polkit request from PkgDeck running as a plain Mac app
/// goes to it.
#[cfg(any(target_os = "macos", test))]
fn asks_macos_administrator(runtime: Runtime, authorization: Authorization) -> bool {
    runtime == Runtime::Native && matches!(authorization, Authorization::Polkit)
}

/// AppleScript error -128 is the password dialog's Cancel button.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn administrator_result(result: Completion) -> Result<Completion, ExecutionError> {
    if result.code != Some(0) && String::from_utf8_lossy(&result.stderr).contains("(-128)") {
        return Err(ExecutionError::AuthorizationCancelled);
    }
    Ok(result)
}

/// One shell command line with every word single-quoted.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn shell_command(
    executable: &Path,
    args: &[OsString],
) -> Result<String, ExecutionError> {
    let quote = |arg: &std::ffi::OsStr| -> Result<String, ExecutionError> {
        let text = arg
            .to_str()
            .filter(|text| !text.contains('\0'))
            .ok_or_else(|| {
                ExecutionError::Invalid("administrator command arguments must be text".into())
            })?;
        Ok(format!("'{}'", text.replace('\'', "'\\''")))
    };
    Ok(std::iter::once(executable.as_os_str())
        .chain(args.iter().map(OsString::as_os_str))
        .map(quote)
        .collect::<Result<Vec<_>, _>>()?
        .join(" "))
}

/// An AppleScript string literal.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn applescript_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `do shell script "'/opt/local/bin/port' '-N' 'install' 'xz'" …`
#[cfg(any(target_os = "macos", test))]
pub(crate) fn administrator_script(
    executable: &Path,
    args: &[OsString],
) -> Result<String, ExecutionError> {
    Ok(format!(
        "do shell script {} with administrator privileges without altering line endings",
        applescript_string(&shell_command(executable, args)?)
    ))
}

#[cfg(test)]
mod brew_cache_tests {
    use super::*;

    /// A cached Homebrew listing is dropped when an install, a tap or
    /// fetched Homebrew data changes, on both Homebrew layouts.
    #[test]
    fn brew_listings_expire_when_homebrew_changes() {
        for nested in [false, true] {
            let root = std::env::temp_dir().join(format!(
                "pkgdeck-brew-cache-{}-{nested}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            let repository = if nested {
                root.join("Homebrew")
            } else {
                root.clone()
            };
            fs::create_dir_all(repository.join("bin")).unwrap();
            fs::write(repository.join("bin/brew"), "").unwrap();
            fs::create_dir_all(root.join("Caskroom")).unwrap();
            fs::create_dir_all(repository.join("Library/Taps/me/homebrew-tools/Casks")).unwrap();
            let env = [
                ("HOME", root.join("home")),
                ("HOMEBREW_CACHE", root.join("cache")),
                ("PATH", "/usr/bin:/bin".into()),
            ]
            .into_iter()
            .map(|(key, value)| (OsString::from(key), value.into_os_string()))
            .collect();
            let host = Host::new(Runtime::Native, env);
            let watches = host.brew_watches(
                &repository.join("bin/brew"),
                host.brew_cache_folder().as_deref(),
            );
            let now = || crate::cache::fingerprint(&watches, &[]).unwrap();
            let before = now();
            assert_eq!(before, now(), "nothing changed");
            fs::create_dir_all(root.join("Caskroom/firefox/1.0")).unwrap();
            let installed = now();
            assert_ne!(before, installed, "an installed cask");
            fs::write(
                repository.join("Library/Taps/me/homebrew-tools/Casks/tool.rb"),
                "cask",
            )
            .unwrap();
            let tapped = now();
            assert_ne!(installed, tapped, "a tap's cask");
            fs::create_dir_all(root.join("cache/api")).unwrap();
            fs::write(root.join("cache/api/cask.jws.json"), "{}").unwrap();
            assert_ne!(tapped, now(), "fetched cask data");
            fs::remove_dir_all(&root).unwrap();
        }
    }
}

#[cfg(test)]
mod administrator_tests {
    use super::*;

    /// The rule itself, which every system builds for its tests.
    #[test]
    fn only_a_native_polkit_request_asks_the_macos_administrator() {
        for (runtime, authorization, asks) in [
            (Runtime::Native, Authorization::Polkit, true),
            (Runtime::Native, Authorization::SudoNonInteractive, false),
            (Runtime::AppImage, Authorization::Polkit, false),
            (Runtime::Snap, Authorization::SudoNonInteractive, false),
        ] {
            assert_eq!(
                asks_macos_administrator(runtime, authorization),
                asks,
                "{runtime:?} {authorization:?}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_native_polkit_routes_to_the_macos_administrator_dialog() {
        let cancel = Cancellation::default();
        cancel.cancel();
        let executable = Path::new("/usr/bin/true");
        let invalid = ["cannot cross the shell\0boundary".into()];
        for (runtime, authorization, expects_text_validation) in [
            (Runtime::Native, Authorization::Polkit, true),
            (Runtime::Native, Authorization::SudoNonInteractive, false),
            (Runtime::AppImage, Authorization::Polkit, false),
            (Runtime::Snap, Authorization::Polkit, false),
        ] {
            let host = Host::new(runtime, BTreeMap::new());
            let result = host.privileged(executable, &invalid, authorization, &cancel);
            if expects_text_validation {
                assert!(
                    matches!(result, Err(ExecutionError::Invalid(ref error))
                        if error == "administrator command arguments must be text"),
                    "{runtime:?} should validate the AppleScript arguments: {result:?}"
                );
            } else {
                assert!(
                    matches!(result, Err(ExecutionError::Cancelled)),
                    "{result:?}"
                );
            }
        }
    }

    /// The administrator command survives quotes, spaces and backslashes:
    /// the real shell gets back exactly the arguments, and on macOS the real
    /// AppleScript parser gets back exactly the shell line.
    #[test]
    fn administrator_commands_quote_every_argument() {
        let args: Vec<OsString> = [
            "%s|",
            "it's",
            "\"quoted\" \\ back",
            "$(touch /tmp/x)",
            "a b",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        let line = shell_command(Path::new("/usr/bin/printf"), &args).unwrap();
        let out = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&line)
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "it's|\"quoted\" \\ back|$(touch /tmp/x)|a b|"
        );
        assert!(shell_command(Path::new("/bin/echo"), &["a\0b".into()]).is_err());
        let script = administrator_script(Path::new("/usr/bin/printf"), &args).unwrap();
        assert!(
            script.starts_with(r#"do shell script "'/usr/bin/printf' '%s|' 'it'\\''s'"#),
            "{script}"
        );
        assert!(script.ends_with("with administrator privileges without altering line endings"));
        if cfg!(target_os = "macos") {
            let out = std::process::Command::new("/usr/bin/osascript")
                .arg("-e")
                .arg(format!("return {}", applescript_string(&line)))
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout).trim_end_matches('\n'),
                line
            );
        }
    }
}

fn flatpak_host_environment() -> Option<BTreeMap<OsString, OsString>> {
    #[cfg(target_os = "linux")]
    return flatpak_host_environment_from(&crate::portal::Portal::session());
    #[cfg(not(target_os = "linux"))]
    None
}

fn system_flatpak_path(path: &Path) -> Result<PathBuf, ExecutionError> {
    if !path.is_file() {
        return Err(ExecutionError::Disabled("system Flatpak not found".into()));
    }
    Ok(path.to_owned())
}

/// The environment the host's Flatpak session helper has, which is the
/// user's session environment.
#[cfg(target_os = "linux")]
fn flatpak_host_environment_from(
    portal: &crate::portal::Portal,
) -> Option<BTreeMap<OsString, OsString>> {
    let program = portal.program(vec!["/usr/bin/env".into(), "-0".into()], None)?;
    let output = process::run(
        Launch::host(program),
        Limits::default(),
        &Cancellation::default(),
        false,
    )
    .ok()?;
    if output.code != Some(0) || output.truncated {
        return None;
    }
    parse_flatpak_host_environment(&output.stdout)
}

#[cfg(target_os = "linux")]
fn parse_flatpak_host_environment(output: &[u8]) -> Option<BTreeMap<OsString, OsString>> {
    let mut env = BTreeMap::new();
    for entry in output.split(|byte| *byte == 0) {
        if entry.is_empty() {
            continue;
        }
        let split = entry.iter().position(|byte| *byte == b'=')?;
        use std::os::unix::ffi::OsStringExt;
        env.insert(
            OsString::from_vec(entry[..split].to_vec()),
            OsString::from_vec(entry[split + 1..].to_vec()),
        );
    }
    Some(env)
}

#[cfg(test)]
mod flatpak_bridge_tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::ffi::OsStr;

    #[cfg(target_os = "linux")]
    #[test]
    fn flatpak_paths_and_general_commands_use_the_host_namespace() {
        let mut host = Host::new(
            Runtime::Flatpak,
            [
                ("PATH".into(), "/usr/bin".into()),
                ("HOME".into(), "/home/fixture".into()),
            ]
            .into(),
        );
        host.set_bridge_for_tests(Path::new("/usr/bin/true"));
        for name in ["apt-get", "brew", "podman", "python3"] {
            let path = Path::new("/usr/bin").join(name);
            let command = host
                .command(&path, &["literal;$(no-shell)".into()])
                .unwrap();
            let program = command.host_program().unwrap();
            assert_eq!(
                program.argv,
                [path.as_os_str(), OsStr::new("literal;$(no-shell)")]
            );
        }
        assert_eq!(
            host.filesystem_path(Path::new("/etc/apt")),
            Path::new("/run/host/etc/apt")
        );
        assert_eq!(
            host.filesystem_path(Path::new("/usr/share/icons")),
            Path::new("/run/host/usr/share/icons")
        );
        assert_eq!(
            host.filesystem_path(Path::new("/home/fixture/tool")),
            Path::new("/home/fixture/tool")
        );
        assert_eq!(
            Host::new(Runtime::Native, BTreeMap::new()).filesystem_path(Path::new("/etc/apt")),
            Path::new("/etc/apt")
        );
        assert!(host
            .host_file(Path::new("/synthetic-host-executable"))
            .unwrap());
        host.set_bridge_for_tests(Path::new("/usr/bin/false"));
        assert!(!host
            .host_file(Path::new("/synthetic-host-executable"))
            .unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn authorization_environment_is_forwarded_to_host_not_bridge() {
        let mut host = Host::new(
            Runtime::Flatpak,
            [("PATH".into(), "/home/fixture/bin".into())].into(),
        );
        host.set_bridge_for_tests(Path::new("/bin/echo"));
        let result = host
            .privileged(
                Path::new("/usr/bin/apt-get"),
                &["--simulate".into()],
                Authorization::SudoNonInteractive,
                &Cancellation::default(),
            )
            .unwrap();
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(output.contains("--env=PATH=/usr/sbin:/usr/bin:/sbin:/bin"));
        assert!(output.contains("/usr/bin/sudo -n -- /usr/bin/apt-get --simulate"));
        assert!(!output.contains("/home/fixture/bin"));
        // Homebrew policy must reach the host process itself.
        let directory =
            std::env::temp_dir().join(format!("pkgdeck-bridge-brew-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        std::os::unix::fs::symlink("/usr/bin/true", directory.join("brew")).unwrap();
        host.env.insert("PATH".into(), directory.as_os_str().into());
        let result = host
            .brew(&["--version".into()], &Cancellation::default(), false)
            .unwrap();
        assert!(host.resolve("pkgdeck-synthetic-missing").unwrap().is_none());
        std::fs::create_dir(directory.join("bin")).unwrap();
        std::fs::write(directory.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        std::os::unix::fs::symlink("/usr/bin/python3", directory.join("bin/python")).unwrap();
        let pip = host
            .venv_pip(
                &directory,
                &["list".into()],
                &Cancellation::default(),
                false,
            )
            .unwrap();
        assert!(String::from_utf8(pip.stdout)
            .unwrap()
            .contains("/bin/python -m pip list"));
        std::os::unix::fs::symlink("/usr/bin/true", directory.join("flatpak")).unwrap();
        let flatpak = host
            .flatpak(
                &["--user".into(), "list".into()],
                &Cancellation::default(),
                false,
                false,
                Authorization::Polkit,
            )
            .unwrap();
        assert!(String::from_utf8(flatpak.stdout)
            .unwrap()
            .contains("/flatpak --user list"));
        std::fs::remove_dir_all(directory).unwrap();
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(output.contains("--env=HOMEBREW_NO_AUTO_UPDATE=1"));
        assert!(output.contains("--env=HOMEBREW_NO_INSTALL_CLEANUP=1"));
        assert!(output.contains("--env=HOMEBREW_NO_ANALYTICS=1"));
        assert!(output.contains("homebrew-curlrc"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn system_writes_use_fixed_host_paths_and_fail_closed_when_unavailable() {
        let mut host = Host::new(
            Runtime::Flatpak,
            [("PATH".into(), "/home/fixture/untrusted-bin".into())].into(),
        );
        host.set_bridge_for_tests(Path::new("/bin/echo"));
        let cancel = Cancellation::default();
        let flatpak = host
            .flatpak(
                &["--system".into(), "update".into()],
                &cancel,
                true,
                true,
                Authorization::SudoNonInteractive,
            )
            .unwrap();
        let output = String::from_utf8(flatpak.stdout).unwrap();
        assert!(output.contains("/usr/bin/sudo -n -- /usr/bin/flatpak --system update"));
        assert!(!output.contains("/home/fixture/untrusted-bin/flatpak"));

        let manager = host
            .system_manager(
                "dnf",
                &["install".into(), "synthetic-package".into()],
                &cancel,
                true,
                Authorization::Polkit,
            )
            .unwrap();
        let output = String::from_utf8(manager.stdout).unwrap();
        assert!(output.contains("/usr/bin/dnf install synthetic-package"));
        assert!(!output.contains("/home/fixture/untrusted-bin/dnf"));
        // Removing a system-owned app moves it with the system's own mv.
        let moved = host
            .system_manager(
                "mv",
                &["-n".into(), "a".into(), "b".into()],
                &cancel,
                true,
                Authorization::SudoNonInteractive,
            )
            .unwrap();
        assert!(String::from_utf8(moved.stdout)
            .unwrap()
            .contains("/usr/bin/sudo -n -- /bin/mv -n a b"));
        // App removal runs only its two fixed programs as the user.
        let ps = host
            .macos_tool(Path::new("/bin/ps"), &["-ax".into()], &cancel, false)
            .unwrap();
        assert!(String::from_utf8(ps.stdout)
            .unwrap()
            .contains("/bin/ps -ax"));
        assert!(matches!(
            host.macos_tool(Path::new("/bin/rm"), &[], &cancel, true),
            Err(ExecutionError::Invalid(reason)) if reason.contains("/bin/rm")
        ));

        host.set_bridge_for_tests(Path::new("/usr/bin/false"));
        assert!(matches!(
            host.flatpak(&[], &cancel, true, true, Authorization::Polkit),
            Err(ExecutionError::Disabled(reason)) if reason == "system Flatpak not found"
        ));
        assert!(matches!(
            host.system_manager("dnf", &[], &cancel, true, Authorization::Polkit),
            Err(ExecutionError::Disabled(reason)) if reason == "dnf not found"
        ));
    }

    #[test]
    fn source_editor_requires_an_apt_desktop_session() {
        let host = Host::new(Runtime::Native, BTreeMap::new());
        assert!(!host.source_editor_available(Authorization::Polkit));
        assert!(matches!(
            host.open_source_editor(Authorization::Polkit),
            Err(ExecutionError::Disabled(reason)) if reason.contains("APT Software Sources")
        ));
    }

    #[test]
    fn source_editor_reports_the_child_result() {
        assert!(Host::run_source_editor(Command::new("/usr/bin/true")).is_ok());
        assert!(matches!(
            Host::run_source_editor(Command::new("/nonexistent/editor")),
            Err(ExecutionError::Io(_))
        ));
        let mut rejected = Command::new("/bin/sh");
        rejected.args(["-c", "exit 7"]);
        assert!(matches!(
            Host::run_source_editor(rejected),
            Err(ExecutionError::Io(message)) if message.contains("exit status: 7")
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn source_editor_requires_real_helpers_and_chooses_an_available_editor() {
        let directory = std::env::temp_dir().join(format!(
            "pkgdeck-editor-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&directory).unwrap();
        let executable = |name: &str| {
            let path = directory.join(name);
            crate::test_support::write_executable(&path, b"#!/bin/sh\nexit 0\n").unwrap();
            path
        };
        executable("apt-get");
        let authenticator = executable("pkexec");
        let env = executable("env");
        let first = directory.join("software-properties-qt");
        let second = executable("software-properties-gtk");
        let host = Host::new(
            Runtime::Native,
            [
                ("PATH".into(), directory.as_os_str().to_owned()),
                ("DISPLAY".into(), ":91".into()),
            ]
            .into(),
        );
        assert_eq!(
            host.source_editor_path_with(&authenticator, &env, &[&first, &second])
                .unwrap(),
            Some(second)
        );
        let first = executable("software-properties-qt");
        assert_eq!(
            host.source_editor_path_with(
                &authenticator,
                &env,
                &[&first, &directory.join("missing")]
            )
            .unwrap(),
            Some(first.clone())
        );
        // Without APT or a display there is nothing to open.
        let without_apt = Host::new(
            Runtime::Native,
            [
                ("PATH".into(), "/nonexistent/pkgdeck".into()),
                ("DISPLAY".into(), ":91".into()),
            ]
            .into(),
        );
        let headless = Host::new(
            Runtime::Native,
            [("PATH".into(), directory.as_os_str().to_owned())].into(),
        );
        for host in [without_apt, headless] {
            assert!(host
                .source_editor_path_with(&authenticator, &env, &[&first])
                .unwrap()
                .is_none());
        }
        std::fs::remove_file(&authenticator).unwrap();
        assert!(host
            .source_editor_path_with(&authenticator, &env, &[&first])
            .unwrap()
            .is_none());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn system_flatpak_write_availability_uses_the_host_namespace() {
        let mut host = Host::new(Runtime::Flatpak, BTreeMap::new());
        host.set_bridge_for_tests(Path::new("/usr/bin/true"));
        assert_eq!(host.system_flatpak_available(), cfg!(target_os = "linux"));
        host.set_bridge_for_tests(Path::new("/usr/bin/false"));
        assert!(!host.system_flatpak_available());
    }

    #[test]
    fn source_editor_pins_privileged_helpers_despite_untrusted_path() {
        let host = Host::new(
            Runtime::Native,
            [
                ("PATH".into(), "/tmp/untrusted-bin:/usr/bin".into()),
                ("DISPLAY".into(), ":91".into()),
                ("XAUTHORITY".into(), "/tmp/synthetic-auth".into()),
            ]
            .into(),
        );
        for (authorization, expected_program, prefix) in [
            (
                Authorization::Polkit,
                "/usr/bin/pkexec",
                "--disable-internal-agent",
            ),
            (Authorization::SudoNonInteractive, "/usr/bin/sudo", "-n"),
        ] {
            let command = host
                .source_editor_command(authorization, Path::new("/tmp/synthetic-editor"))
                .unwrap();
            assert_eq!(command.program(), expected_program);
            let args = command
                .args()
                .into_iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            assert_eq!(args[0], prefix);
            assert!(args.contains(&"/usr/bin/env".into()));
            assert!(args.contains(&"DISPLAY=:91".into()));
            assert!(args.contains(&"XAUTHORITY=/tmp/synthetic-auth".into()));
            assert_eq!(args.last().unwrap(), "/tmp/synthetic-editor");
            assert!(!args.iter().any(|arg| arg.contains("/tmp/untrusted-bin")));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bridge_commands_pin_the_host_program_and_forward_only_sanitized_values() {
        let host = Host::new(
            Runtime::Flatpak,
            [
                ("HOME".into(), "/home/fixture".into()),
                ("PATH".into(), "/usr/bin".into()),
                (
                    "XDG_CONFIG_HOME".into(),
                    "/home/fixture/.config-custom".into(),
                ),
                (
                    "XDG_DATA_HOME".into(),
                    "/home/fixture/.local/share-custom".into(),
                ),
                ("XDG_DATA_DIRS".into(), "/opt/apps/share:/usr/share".into()),
                ("XDG_CACHE_HOME".into(), "/home/fixture/.cache-alt".into()),
                ("XDG_RUNTIME_DIR".into(), "/run/user/1000".into()),
            ]
            .into(),
        );
        let mut host = host;
        // Outside a real sandbox there is no host to reach.
        assert!(matches!(
            host.flatpak_host_command(Path::new("/usr/bin/flatpak"), &[]),
            Err(ExecutionError::Disabled(_))
        ));
        host.set_bridge_for_tests(Path::new("/usr/bin/true"));
        let command = host
            .flatpak_host_command(
                Path::new("/usr/bin/flatpak"),
                &["--user".into(), "list".into()],
            )
            .unwrap();
        let program = command.host_program().unwrap();
        assert_eq!(program.argv, ["/usr/bin/flatpak", "--user", "list"]);
        // Exactly the sanitized environment, nothing from the session helper.
        let env = program.env.as_ref().unwrap();
        assert_eq!(env, &host.env);
        let var = |name: &str| env.get(OsStr::new(name)).and_then(|value| value.to_str());
        assert_eq!(var("XDG_RUNTIME_DIR"), Some("/run/user/1000"));
        assert_eq!(var("HOME"), Some("/home/fixture"));
        assert_eq!(var("XDG_CACHE_HOME"), Some("/home/fixture/.cache-alt"));
        assert_eq!(var("XDG_CONFIG_HOME"), Some("/home/fixture/.config-custom"));
        assert_eq!(
            var("XDG_DATA_HOME"),
            Some("/home/fixture/.local/share-custom")
        );
        assert_eq!(var("XDG_DATA_DIRS"), Some("/opt/apps/share:/usr/share"));
        assert!(matches!(
            host.flatpak_host_command(Path::new("flatpak"), &[]),
            Err(ExecutionError::Invalid(_))
        ));
        host.set_bridge_for_tests(Path::new("/missing-flatpak-spawn"));
        assert!(matches!(
            host.flatpak_host_command(Path::new("/usr/bin/flatpak"), &[]),
            Err(ExecutionError::Disabled(_))
        ));
        assert_eq!(
            system_flatpak_path(Path::new("/usr/bin/true")).unwrap(),
            Path::new("/usr/bin/true")
        );
        assert!(matches!(
            system_flatpak_path(Path::new("/missing-system-flatpak")),
            Err(ExecutionError::Disabled(_))
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn host_environment_probe_parses_nul_records_and_rejects_failures() {
        let env = parse_flatpak_host_environment(b"HOME=/home/fixture\0PATH=/usr/bin\0").unwrap();
        assert_eq!(
            env.get(&OsString::from("HOME")),
            Some(&"/home/fixture".into())
        );
        assert_eq!(env.get(&OsString::from("PATH")), Some(&"/usr/bin".into()));
        assert!(parse_flatpak_host_environment(b"malformed").is_none());

        let path =
            std::env::temp_dir().join(format!("pkgdeck-flatpak-spawn-{}", std::process::id()));
        crate::test_support::write_executable(&path, b"#!/bin/sh\nexit 7\n").unwrap();
        assert!(flatpak_host_environment_from(&crate::portal::fake(&path)).is_none());
        fs::remove_file(path).unwrap();
        let missing = crate::portal::fake(Path::new("/missing-flatpak-spawn"));
        assert!(flatpak_host_environment_from(&missing).is_none());
    }
}

#[cfg(test)]
mod docker_shim_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn host_with_bin(entries: &[(&str, &str)]) -> (Host, PathBuf) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "pkgdeck-docker-shim-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("bin")).unwrap();
        for (name, body) in entries {
            let path = root.join("bin").join(name);
            crate::test_support::write_executable(&path, body).unwrap();
        }
        let mut env = BTreeMap::new();
        env.insert("PATH".into(), root.join("bin").into());
        (Host::new(Runtime::Native, env), root)
    }

    #[test]
    fn docker_symlinked_to_podman_is_a_shim() {
        let (host, root) = host_with_bin(&[("podman", "#!/bin/sh\nexit 0\n")]);
        symlink(root.join("bin/podman"), root.join("bin/docker")).unwrap();
        assert!(host.docker_is_podman_shim());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_docker_hard_link_to_podman_does_not_open_a_second_store() {
        let (host, root) = host_with_bin(&[("podman", "#!/bin/sh\nexit 0\n")]);
        fs::hard_link(root.join("bin/podman"), root.join("bin/docker"))
            .expect("make the synthetic Docker alias");
        let shim = host.docker_is_podman_shim();
        fs::remove_dir_all(root).expect("remove the fake bin directory");
        assert!(shim);
    }

    #[test]
    fn docker_wrapper_script_execing_podman_is_a_shim() {
        let (host, root) = host_with_bin(&[
            ("podman", "#!/bin/sh\nexit 0\n"),
            ("docker", "#!/bin/sh\nexec /usr/bin/podman \"$@\"\n"),
        ]);
        assert!(host.docker_is_podman_shim());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn real_docker_and_missing_docker_are_not_shims() {
        let (host, root) = host_with_bin(&[
            ("podman", "#!/bin/sh\nexit 0\n"),
            (
                "docker",
                "#!/bin/sh\n# podman is also installed, but this is a separate Docker CLI\necho Docker version 99.0\n",
            ),
        ]);
        assert!(!host.docker_is_podman_shim());
        std::fs::remove_dir_all(root).unwrap();
        let (lonely, root) = host_with_bin(&[("podman", "#!/bin/sh\nexit 0\n")]);
        assert!(!lonely.docker_is_podman_shim());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Authorization {
    /// Uses an existing desktop polkit agent; never reads passwords from application pipes.
    Polkit,
    /// Requires an existing sudo grant; never prompts or changes sudo policy.
    SudoNonInteractive,
}

impl Authorization {
    pub(crate) fn prefix(self, executable: &Path) -> (&'static str, Vec<OsString>) {
        match self {
            Self::Polkit => (
                "/usr/bin/pkexec",
                vec!["--disable-internal-agent".into(), executable.into()],
            ),
            Self::SudoNonInteractive => (
                "/usr/bin/sudo",
                vec!["-n".into(), "--".into(), executable.into()],
            ),
        }
    }
}

#[derive(Clone, Debug)]
pub enum AptAction {
    Refresh,
    Upgrade(String),
    UpgradeAll,
    Install(String),
    InstallLocal(PathBuf),
    Remove(String),
    Autoremove,
    Clean,
}

impl AptAction {
    pub fn group_arguments(actions: &[Self]) -> Result<Vec<OsString>, ExecutionError> {
        let Some(first) = actions.first() else {
            return Err(ExecutionError::Invalid("empty APT transaction".into()));
        };
        let kind = std::mem::discriminant(first);
        if !matches!(first, Self::Install(_) | Self::Remove(_) | Self::Upgrade(_))
            || actions
                .iter()
                .any(|action| std::mem::discriminant(action) != kind)
        {
            return Err(ExecutionError::Invalid(
                "mixed APT transaction verbs".into(),
            ));
        }
        let mut arguments = first.arguments()?;
        for action in &actions[1..] {
            let next = action.arguments()?;
            arguments.push(next.last().expect("validated target").clone());
        }
        Ok(arguments)
    }
    pub fn arguments(&self) -> Result<Vec<OsString>, ExecutionError> {
        let (operation, package) = match self {
            Self::Refresh => {
                return Ok([
                    "--assume-yes",
                    "-o",
                    "DPkg::Lock::Timeout=0",
                    "-o",
                    "APT::Update::Error-Mode=any",
                    "update",
                ]
                .map(OsString::from)
                .to_vec());
            }
            Self::UpgradeAll => {
                return Ok([
                    "--assume-yes",
                    "-o",
                    "DPkg::Lock::Timeout=0",
                    "-o",
                    "APT::Get::allow-downgrades=false",
                    "-o",
                    "APT::Get::Force-Yes=false",
                    "dist-upgrade",
                ]
                .map(OsString::from)
                .to_vec());
            }
            Self::Autoremove => {
                return Ok([
                    "--assume-yes",
                    "-o",
                    "DPkg::Lock::Timeout=0",
                    "--purge",
                    "autoremove",
                ]
                .map(OsString::from)
                .to_vec());
            }
            Self::Clean => {
                return Ok(["--assume-yes", "-o", "DPkg::Lock::Timeout=0", "clean"]
                    .map(OsString::from)
                    .to_vec());
            }
            Self::InstallLocal(path) => {
                if !path.is_absolute() || path.extension().is_none_or(|ext| ext != "deb") {
                    return Err(ExecutionError::Invalid(
                        "expected an absolute .deb path".into(),
                    ));
                }
                return Ok(vec![
                    "--assume-yes".into(),
                    "-o".into(),
                    "DPkg::Lock::Timeout=0".into(),
                    "--no-remove".into(),
                    "--".into(),
                    "install".into(),
                    path.as_os_str().to_os_string(),
                ]);
            }
            Self::Upgrade(package) => ("install", package),
            Self::Install(package) => ("install", package),
            Self::Remove(package) => ("remove", package),
        };
        let name = package
            .split_once(':')
            .map_or(package.as_str(), |(name, _)| name);
        let arch_valid = package.split_once(':').is_none_or(|(_, arch)| {
            !arch.is_empty()
                && arch
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
        if !arch_valid
            || name.len() < 2
            || !name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+.-".contains(&b))
        {
            return Err(ExecutionError::Invalid(
                "expected a Debian package name, not a path or option".into(),
            ));
        }
        let mut args = vec!["--assume-yes", "-o", "DPkg::Lock::Timeout=0"];
        if operation == "install" {
            args.push("--no-remove");
        }
        if matches!(self, Self::Upgrade(_)) {
            args.extend([
                "-o",
                "APT::Get::allow-downgrades=false",
                "-o",
                "APT::Get::Force-Yes=false",
                "--only-upgrade",
            ]);
        }
        args.extend(["--", operation, package]);
        Ok(args.into_iter().map(OsString::from).collect())
    }
}

/// Whether a privileged program got to run at all. pkexec exits with 126 for
/// a dismissed dialog and 127 when it's not authorized, which is also what
/// KDE's agent gives for a closed dialog. `sudo -n` exits with 1 and says so.
fn administrator_access(
    result: Completion,
    authorization: Authorization,
) -> Result<Completion, ExecutionError> {
    match (authorization, result.code) {
        (Authorization::Polkit, Some(126)) => Err(ExecutionError::AuthorizationCancelled),
        (Authorization::Polkit, Some(127)) => Err(ExecutionError::AuthorizationDenied),
        (Authorization::SudoNonInteractive, Some(1))
            if String::from_utf8_lossy(&result.stderr).contains("sudo:") =>
        {
            Err(ExecutionError::AuthorizationDenied)
        }
        _ => Ok(result),
    }
}

pub fn classify_apt(result: Completion) -> Result<Completion, ExecutionError> {
    let stderr = String::from_utf8_lossy(&result.stderr);
    match result.code {
        Some(0) => Ok(result),
        _ if stderr.contains("Could not get lock") || stderr.contains("Unable to acquire") => {
            Err(ExecutionError::LockBusy)
        }
        _ if stderr.contains("dpkg was interrupted") => Err(ExecutionError::Interrupted),
        None => Err(ExecutionError::Interrupted),
        _ => Err(ExecutionError::Failed(result)),
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn scratch(name: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "pkgdeck-host-{name}-{}-{}",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }
    fn executable(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        crate::test_support::write_executable(path, format!("#!/bin/sh\n{body}\n")).unwrap();
    }
    fn host(runtime: Runtime, env: &[(&str, &Path)]) -> Host {
        Host::new(
            runtime,
            env.iter()
                .map(|(key, value)| (OsString::from(key), value.as_os_str().to_owned()))
                .collect(),
        )
    }
    fn cancelled() -> Cancellation {
        let cancel = Cancellation::default();
        cancel.cancel();
        cancel
    }

    #[test]
    fn bundled_programs_run_in_the_flatpak_sandbox_with_only_the_locale() {
        let root = scratch("bundled");
        let tool = root.join("tool");
        executable(&tool, "env | sort");
        let env = [("HOME", root.as_path())];
        let run = |host: Host| {
            let result = host
                .read_bundled(
                    &tool,
                    &[],
                    &[("PKGDECK_APT_HOST", "/run/host")],
                    Limits::default(),
                    &Cancellation::default(),
                )
                .unwrap();
            String::from_utf8(result.stdout).unwrap()
        };
        // Run here, not on the host, which this test has no way to reach.
        let sandboxed = run(host(Runtime::Flatpak, &env));
        // Host tools always read the C locale; so does the helper.
        assert!(sandboxed.contains("LANG=C\n"));
        assert!(sandboxed.contains("PKGDECK_APT_HOST=/run/host\n"));
        assert!(!sandboxed.contains("HOME="));
        // A native build runs it like any host program.
        let native = run(host(Runtime::Native, &env));
        assert!(native.contains("HOME="));
        assert!(native.contains("PKGDECK_APT_HOST=/run/host\n"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refreshing_an_index_runs_as_the_user_and_reports_how_it_ended() {
        let root = scratch("refresh-index");
        executable(&root.join("fetch"), "echo fetched; echo \"$@\"");
        executable(&root.join("broken"), "echo unreachable >&2; exit 3");
        // Its PATH is only this folder.
        executable(&root.join("slow"), "exec /bin/sleep 30");
        executable(
            &root.join("chatty"),
            "exec /usr/bin/head -c 1048576 /dev/zero",
        );
        let host = host(Runtime::Native, &[("PATH", &root)]);
        let cancel = Cancellation::default();
        let done = host
            .refresh_index("fetch", &["-Sy".into()], &cancel)
            .unwrap();
        assert_eq!(done.stdout, b"fetched\n-Sy\n");
        // A long download log is kept whole.
        let chatty = host.refresh_index("chatty", &[], &cancel).unwrap();
        assert_eq!((chatty.stdout.len(), chatty.truncated), (1 << 20, false));
        assert!(matches!(
            host.refresh_index("broken", &[], &cancel),
            Err(ExecutionError::Failed(result)) if result.code == Some(3) && result.stderr == b"unreachable\n"
        ));
        assert!(matches!(
            host.refresh_index("absent", &[], &cancel),
            Err(ExecutionError::Disabled(reason)) if reason == "absent not found"
        ));
        // Cancelling stops a download in progress.
        let cancel = Cancellation::default();
        let stop = cancel.clone();
        let started = std::time::Instant::now();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            stop.cancel();
        });
        assert!(matches!(
            host.refresh_index("slow", &[], &cancel),
            Err(ExecutionError::Cancelled)
        ));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        stopper.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn slow_package_manager_reads_get_more_time() {
        let read = |executable: &str, args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            read_timeout(executable, &args).as_secs()
        };
        assert_eq!(read("softwareupdate", &["--list"]), 300);
        assert_eq!(read("fwupdmgr", &["refresh"]), 300);
        assert_eq!(read("fwupdmgr", &["get-updates"]), 60);
        for manager in ["snap", "zypper", "dnf"] {
            assert_eq!(read(manager, &["search"]), 60, "{manager}");
        }
        assert_eq!(read("pacman", &["-Q"]), 10);
    }

    #[test]
    fn only_writes_as_root_are_refused() {
        assert_eq!(refuse_root_as(true, true), Err(ExecutionError::RunsAsRoot));
        assert_eq!(ExecutionError::RunsAsRoot.to_string(), ROOT_REFUSAL);
        assert!(refuse_root_as(false, true).is_ok());
        assert!(refuse_root_as(true, false).is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_failing_host_probe_is_an_error_not_a_missing_file() {
        let root = scratch("probe");
        let bridge = root.join("spawn");
        executable(&bridge, "exit 2");
        let mut host = host(Runtime::Flatpak, &[]);
        host.set_bridge_for_tests(&bridge);
        assert!(matches!(
            host.host_file(Path::new("/usr/bin/flatpak")),
            Err(ExecutionError::Failed(result)) if result.code == Some(2)
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn homebrew_listings_go_through_the_cache_and_keep_errors() {
        let root = scratch("brew");
        executable(&root.join("bin/brew"), "exit 0");
        let host = host(
            Runtime::Native,
            &[("PATH", &root.join("bin")), ("HOME", &root)],
        );
        for args in [
            &["info", "--json=v2", "--installed"][..],
            &["info", "--json=v2", "--cask", "--installed"],
        ] {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            assert!(matches!(
                host.brew(&args, &cancelled(), false),
                Err(ExecutionError::Cancelled)
            ));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn homebrew_answers_are_kept_only_where_homebrew_keeps_its_data() {
        let root = scratch("brew-kept");
        let cache = root.join("cache");
        let env = [
            ("PATH", root.join("bin")),
            ("HOME", root.clone()),
            ("HOMEBREW_CACHE", cache.clone()),
        ];
        let env: Vec<(&str, &Path)> = env.iter().map(|(k, v)| (*k, v.as_path())).collect();
        assert!(host(Runtime::Native, &env).brew_cache().is_none());
        // Like brew, which also reads HOMEBREW_CACHE from brew.env files.
        executable(&root.join("bin/brew"), "echo \"$HOMEBREW_CACHE\"");
        assert!(host(Runtime::Flatpak, &env).brew_cache().is_none());
        // A cache folder without fetched data, or no answer at all.
        assert!(host(Runtime::Native, &env).brew_cache().is_none());
        assert!(host(Runtime::Native, &env[..2]).brew_cache().is_none());
        fs::create_dir_all(cache.join("api")).unwrap();
        let cellar = fs::canonicalize(&root).unwrap().join("Cellar");
        let watches = host(Runtime::Native, &env)
            .brew_cache()
            .map(|(_, watches)| watches)
            .unwrap_or_default();
        let watched = |path: &Path| watches.iter().any(|watch| watch.path == path);
        assert_eq!(watched(&cellar), crate::cache::Store::user().is_some());
        assert_eq!(
            watched(&cache.join("api")),
            crate::cache::Store::user().is_some()
        );
        // Homebrew failing keeps nothing.
        executable(&root.join("bin/brew"), "exit 1");
        assert!(host(Runtime::Native, &env).brew_cache().is_none());
        // Nor does a Homebrew outside a repository.
        let host = host(Runtime::Native, &env);
        assert!(host
            .brew_details_watches(Path::new("/brew"), &cache)
            .is_none());
        assert!(host
            .brew_details_watches(Path::new("/brew"), Path::new("cache"))
            .is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn homebrew_watches_need_a_repository_and_follow_the_cache_folder() {
        let host_without_home = host(Runtime::Native, &[]);
        assert!(host_without_home
            .brew_watches(Path::new("/brew"), None)
            .is_empty());
        assert_eq!(
            host_without_home
                .brew_watches(Path::new("/synthetic/bin/brew"), None)
                .len(),
            5
        );
        let root = scratch("brew-cache");
        let home = root.join("home");
        let xdg = root.join("xdg");
        let cache_watch = |host: &Host| {
            host.brew_watches(
                Path::new("/synthetic/bin/brew"),
                host.brew_cache_folder().as_deref(),
            )
            .last()
            .unwrap()
            .path
            .clone()
        };
        let plain = host(Runtime::Native, &[("HOME", &home)]);
        let custom = host(
            Runtime::Native,
            &[("HOME", &home), ("XDG_CACHE_HOME", &xdg)],
        );
        if cfg!(target_os = "macos") {
            assert_eq!(
                cache_watch(&plain),
                home.join("Library/Caches/Homebrew/api")
            );
            assert_eq!(
                cache_watch(&custom),
                home.join("Library/Caches/Homebrew/api")
            );
        } else {
            assert_eq!(cache_watch(&plain), home.join(".cache/Homebrew/api"));
            assert_eq!(cache_watch(&custom), xdg.join("Homebrew/api"));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conda_family_executables_can_live_outside_the_desktop_path() {
        let root = scratch("conda-family");
        let path = root.join("empty-path");
        let home = root.join("home");
        let conda = root.join("tools/bin/conda");
        let mamba = conda.with_file_name("mamba");
        let micromamba = root.join("mamba/bin/micromamba");
        fs::create_dir_all(&path).expect("create an empty desktop PATH");
        for tool in [&conda, &mamba, &micromamba] {
            executable(tool, "exit 0");
        }

        let configured = host(
            Runtime::Native,
            &[
                ("PATH", &path),
                ("HOME", &home),
                ("CONDA_EXE", &conda),
                ("MAMBA_EXE", &micromamba),
            ],
        );
        for (name, expected) in [
            ("conda", conda),
            ("mamba", mamba),
            ("micromamba", micromamba),
        ] {
            assert_eq!(
                configured.find(name).expect("discover the named tool"),
                Some(expected)
            );
        }

        let under_home = host(Runtime::Native, &[("PATH", &path), ("HOME", &home)]);
        for (name, relative) in [
            ("conda", "miniforge3/bin/conda"),
            ("mamba", "mambaforge/bin/mamba"),
            ("micromamba", ".local/bin/micromamba"),
        ] {
            assert_eq!(under_home.find(name).expect("check before install"), None);
            let expected = home.join(relative);
            executable(&expected, "exit 0");
            assert_eq!(
                under_home.find(name).expect("discover the installed tool"),
                Some(expected)
            );
        }
        fs::remove_dir_all(root).expect("remove the developer tool fixtures");
    }

    #[test]
    fn official_installer_locations_are_found_off_path() {
        let root = scratch("user-install");
        let home = root.join("home");
        let tools = root.join("tools");
        for (name, variable, under_variable, under_home) in [
            ("pixi", "PIXI_HOME", "bin/pixi", Some(".pixi/bin/pixi")),
            ("go", "GOROOT", "bin/go", None),
            ("dotnet", "DOTNET_ROOT", "dotnet", Some(".dotnet/dotnet")),
            (
                "rustup",
                "CARGO_HOME",
                "bin/rustup",
                Some(".cargo/bin/rustup"),
            ),
            ("cargo", "CARGO_HOME", "bin/cargo", Some(".cargo/bin/cargo")),
            ("nix", "", "", Some(".nix-profile/bin/nix")),
        ] {
            let from_variable = tools.join(name).join(under_variable);
            if !variable.is_empty() {
                executable(&from_variable, "exit 0");
                let host = host(
                    Runtime::Native,
                    &[(variable, &tools.join(name)), ("HOME", &home)],
                );
                assert_eq!(host.user_install(name).unwrap(), Some(from_variable));
            }
            if let Some(relative) = under_home {
                executable(&home.join(relative), "exit 0");
                let host = host(Runtime::Native, &[("HOME", &home)]);
                assert_eq!(host.user_install(name).unwrap(), Some(home.join(relative)));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn node_version_managers_lend_npm_and_pnpm_with_their_node() {
        let root = scratch("node-managers");
        let home = root.join("home");
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let found = |vars: &[(&str, &Path)], name: &str| {
            let mut vars = vars.to_vec();
            vars.extend([("HOME", home.as_path()), ("PATH", bin.as_path())]);
            host(Runtime::Native, &vars).user_install(name).unwrap()
        };
        // None installed.
        assert_eq!(found(&[], "npm"), None);
        // nvm: an exact default, a major version, then any other alias.
        let nvm = home.join(".nvm");
        for version in ["v20.11.0", "v22.1.0", "v22.12.0", "v9.0.0"] {
            executable(
                &nvm.join("versions/node").join(version).join("bin/npm"),
                "exit 0",
            );
        }
        fs::create_dir_all(nvm.join("versions/node/not-a-version")).unwrap();
        let alias = nvm.join("alias/default");
        fs::create_dir_all(alias.parent().unwrap()).unwrap();
        for (default, version) in [
            ("v20.11.0\n", Some("v20.11.0")),
            ("22", Some("v22.12.0")),
            ("22.1", Some("v22.1.0")),
            ("lts/*", Some("v22.12.0")),
            ("18", None),
        ] {
            fs::write(&alias, default).unwrap();
            assert_eq!(
                found(&[], "npm"),
                version.map(|version| nvm.join("versions/node").join(version).join("bin/npm")),
                "{default}"
            );
        }
        // Volta comes before nvm, and fnm before both.
        executable(&home.join(".volta/bin/pnpm"), "exit 0");
        executable(&nvm.join("versions/node/v9.0.0/bin/pnpm"), "exit 0");
        assert_eq!(found(&[], "pnpm"), Some(home.join(".volta/bin/pnpm")));
        let fnm = home.join(".local/share/fnm/aliases/default/bin");
        executable(&fnm.join("pnpm"), "exit 0");
        assert_eq!(found(&[], "pnpm"), Some(fnm.join("pnpm")));
        // Moved fnm and Volta homes.
        let moved = root.join("moved");
        executable(&moved.join("fnm/aliases/default/bin/npm"), "exit 0");
        assert_eq!(
            found(&[("FNM_DIR", &moved.join("fnm"))], "npm"),
            Some(moved.join("fnm/aliases/default/bin/npm"))
        );
        executable(&moved.join("volta/bin/npm"), "exit 0");
        assert_eq!(
            found(&[("VOLTA_HOME", &moved.join("volta"))], "npm"),
            Some(moved.join("volta/bin/npm"))
        );
        // npm runs with the node next to it first on PATH.
        executable(&fnm.join("npm"), "printf %s \"$PATH\"");
        let host = host(Runtime::Native, &[("HOME", &home), ("PATH", &bin)]);
        assert_eq!(host.find("npm").unwrap(), Some(fnm.join("npm")));
        let result = host
            .dev_tool("npm", "npm", &[], &Cancellation::default(), false)
            .unwrap();
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("{}:{}", fnm.display(), bin.display())
        );
        // A folder that can't join PATH leaves it as it is.
        let odd = root.join("odd:home");
        let odd_npm = odd.join(".volta/bin/npm");
        executable(&odd_npm, "printf %s \"$PATH\"");
        let odd_host = self::host(Runtime::Native, &[("HOME", &odd), ("PATH", &bin)]);
        let result = odd_host
            .dev_tool("npm", "npm", &[], &Cancellation::default(), false)
            .unwrap();
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            bin.to_str().unwrap()
        );
        // One on PATH wins, with PATH as it is when no extra node is needed.
        executable(&bin.join("npm"), "printf %s \"$PATH\"");
        assert_eq!(host.find("npm").unwrap(), Some(bin.join("npm")));
        let result = host
            .dev_tool("npm", "npm", &[], &Cancellation::default(), false)
            .unwrap();
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            bin.to_str().unwrap()
        );
        // When pnpm is on PATH (or in PNPM_HOME) while node only lives in a
        // version manager, dev_tool adds node's directory and PNPM_HOME to PATH.
        let split_home = root.join("split-home");
        let split_fnm = split_home.join(".local/share/fnm/aliases/default/bin");
        let pnpm_home = split_home.join(".local/share/pnpm");
        executable(&pnpm_home.join("pnpm"), "printf %s \"$PATH\"");
        executable(&split_fnm.join("node"), "exit 0");
        let split_host = self::host(
            Runtime::Native,
            &[
                ("HOME", &split_home),
                ("PATH", &bin),
                ("PNPM_HOME", &pnpm_home),
            ],
        );
        // pnpm is found in PNPM_HOME and fnm's node is appended to PATH.
        let result = split_host
            .dev_tool("pnpm", "pnpm", &[], &Cancellation::default(), false)
            .unwrap();
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!(
                "{}:{}:{}",
                pnpm_home.display(),
                bin.display(),
                split_fnm.display()
            )
        );
        // Even when pnpm is already on PATH, missing node and existing PNPM_HOME are added.
        executable(&bin.join("pnpm"), "printf %s \"$PATH\"");
        let result = split_host
            .dev_tool("pnpm", "pnpm", &[], &Cancellation::default(), false)
            .unwrap();
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!(
                "{}:{}:{}",
                bin.display(),
                split_fnm.display(),
                pnpm_home.display()
            )
        );
        // When no PNPM_HOME directory exists on disk, PATH keeps only bin and node.
        let bare_home = root.join("bare-home");
        let bare_host = self::host(Runtime::Native, &[("HOME", &bare_home), ("PATH", &bin)]);
        let result = bare_host
            .dev_tool("pnpm", "pnpm", &[], &Cancellation::default(), false)
            .unwrap();
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            bin.to_str().unwrap()
        );
        // Adding an already-present dir is a no-op (both first and last).
        let mut dedup = split_host.clone();
        dedup.add_to_path(&bin, true);
        dedup.add_to_path(&bin, false);
        assert_eq!(dedup.var("PATH"), Some(OsString::from(bin.as_os_str())));
        // mise, asdf, nodenv, bun, uv/pipx, and nvm without alias/default.
        let extra = root.join("extra");
        executable(&extra.join(".local/share/mise/shims/node"), "exit 0");
        executable(&extra.join(".asdf/shims/npm"), "exit 0");
        executable(&extra.join(".nodenv/shims/pnpm"), "exit 0");
        executable(&extra.join(".bun/bin/bun"), "exit 0");
        executable(&extra.join(".local/bin/uv"), "exit 0");
        let extra_host = self::host(Runtime::Native, &[("HOME", &extra), ("PATH", &bin)]);
        assert_eq!(
            extra_host.user_install("node").unwrap(),
            Some(extra.join(".local/share/mise/shims/node"))
        );
        assert_eq!(
            extra_host.user_install("npm").unwrap(),
            Some(extra.join(".asdf/shims/npm"))
        );
        assert_eq!(
            extra_host.user_install("pnpm").unwrap(),
            Some(extra.join(".nodenv/shims/pnpm"))
        );
        assert_eq!(
            extra_host.user_install("bun").unwrap(),
            Some(extra.join(".bun/bin/bun"))
        );
        assert_eq!(
            extra_host.user_install("uv").unwrap(),
            Some(extra.join(".local/bin/uv"))
        );
        // nvm without alias/default picks newest installed version.
        let nvm_no_alias = root.join("nvm-no-alias");
        executable(
            &nvm_no_alias.join(".nvm/versions/node/v22.5.0/bin/node"),
            "exit 0",
        );
        executable(
            &nvm_no_alias.join(".nvm/versions/node/v20.1.0/bin/node"),
            "exit 0",
        );
        let nvm_host = self::host(Runtime::Native, &[("HOME", &nvm_no_alias), ("PATH", &bin)]);
        assert_eq!(
            nvm_host.user_install("node").unwrap(),
            Some(nvm_no_alias.join(".nvm/versions/node/v22.5.0/bin/node"))
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn standalone_updaters_find_cargo_off_path() {
        let root = scratch("updater-cargo");
        let home = root.join("home");
        let bin = root.join("bin");
        let updater = root.join("updater");
        executable(&updater, "printf %s \"$PATH\"");
        let path = |host: &Host| {
            let result = host
                .standalone_write(&updater, &[], &[], &Cancellation::default())
                .unwrap();
            String::from_utf8(result.stdout).unwrap()
        };
        let host = host(Runtime::Native, &[("PATH", &bin), ("HOME", &home)]);
        // No Cargo anywhere: PATH stays as it is.
        assert_eq!(path(&host), bin.to_str().unwrap());
        // rustup's Cargo in the home folder joins the end of PATH.
        executable(&home.join(".cargo/bin/cargo"), "exit 0");
        assert_eq!(
            path(&host),
            format!("{}:{}", bin.display(), home.join(".cargo/bin").display())
        );
        // A Cargo already on PATH wins, so nothing is added.
        executable(&bin.join("cargo"), "exit 0");
        assert_eq!(path(&host), bin.to_str().unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_virtual_environment_inside_the_app_bundle_is_never_run() {
        let root = scratch("venv-bundle");
        let bundle = root.join("AppDir");
        let (inside, outside) = (bundle.join("venv"), root.join("venv"));
        for venv in [&inside, &outside] {
            executable(&venv.join("bin/python"), "echo ran");
            fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        }
        // The bundled environment under a name outside the bundle.
        let alias = root.join("alias");
        symlink(&inside, &alias).unwrap();
        let list = |host: &Host, venv: &Path| {
            host.venv_pip(venv, &["list".into()], &Cancellation::default(), false)
        };
        let bundled = host(Runtime::Native, &[("PATH", &root), ("APPDIR", &bundle)]);
        for venv in [&inside, &alias] {
            assert!(
                matches!(
                    list(&bundled, venv),
                    Err(ExecutionError::Disabled(reason))
                        if reason == "pip virtual environment not found"
                ),
                "{}",
                venv.display()
            );
        }
        assert_eq!(list(&bundled, &outside).unwrap().stdout, b"ran\n");
        // A link in the bundle is refused by its name, wherever it leads.
        let link = fs::canonicalize(&bundle).unwrap().join("link");
        symlink(&outside, &link).unwrap();
        assert!(matches!(
            list(&bundled, &link),
            Err(ExecutionError::Disabled(reason)) if reason == "pip virtual environment not found"
        ));
        // The bundle is a folder of the environment: its python is bundled,
        // also when the environment's name is not its real path (on macOS
        // the temporary folder is a link).
        let around = host(
            Runtime::Native,
            &[("PATH", &root), ("APPDIR", &outside.join("bin"))],
        );
        assert!(matches!(
            list(&around, &outside),
            Err(ExecutionError::Disabled(reason)) if reason == "pip virtual environment not found"
        ));
        // A bundle folder that was not there when the host was read keeps
        // the name it was given, and the python is refused by its name.
        let later = root.join("later");
        let named = host(
            Runtime::Native,
            &[("PATH", &root), ("APPDIR", &later.join("venv/bin"))],
        );
        symlink(&root, &later).unwrap();
        assert!(matches!(
            list(&named, &later.join("venv")),
            Err(ExecutionError::Disabled(reason)) if reason == "pip virtual environment not found"
        ));
        // An empty variable names no bundle, so nothing is excluded.
        let unset = host(
            Runtime::Native,
            &[("PATH", &root), ("APPDIR", Path::new(""))],
        );
        assert_eq!(unset.var("PATH"), Some(root.clone().into_os_string()));
        assert_eq!(list(&unset, &outside).unwrap().stdout, b"ran\n");
        // Without a bundle, the same link is an ordinary environment.
        let plain = host(Runtime::Native, &[("PATH", &root)]);
        assert_eq!(list(&plain, &alias).unwrap().stdout, b"ran\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn user_tools_stop_before_running_when_cancelled() {
        let root = scratch("cancel");
        let bin = root.join("bin");
        executable(&bin.join("tool"), "exit 0");
        let host = host(Runtime::Native, &[("PATH", &bin), ("HOME", &root)]);
        assert!(matches!(
            host.dev_tool("tool", "Tool", &[], &cancelled(), false),
            Err(ExecutionError::Cancelled)
        ));
        assert!(matches!(
            host.system_manager("tool", &[], &cancelled(), false, Authorization::Polkit),
            Err(ExecutionError::Cancelled)
        ));
        assert!(matches!(
            host.container_engine("tool", "Tool", &[], &cancelled(), false),
            Err(ExecutionError::Cancelled)
        ));
        let venv = root.join("venv");
        executable(&venv.join("bin/python"), "echo broken >&2; exit 3");
        fs::write(venv.join("pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        assert!(matches!(
            host.venv_pip(&venv, &["list".into()], &cancelled(), false),
            Err(ExecutionError::Cancelled)
        ));
        assert!(matches!(
            host.venv_pip(&venv, &["list".into()], &Cancellation::default(), false),
            Err(ExecutionError::Failed(result)) if result.code == Some(3) && result.stderr == b"broken\n"
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn only_small_wrappers_that_exec_podman_are_shims() {
        let root = scratch("docker-wrapper");
        let bin = root.join("bin");
        fs::create_dir_all(&bin).expect("create the fixture tool directory");
        let host = host(Runtime::Native, &[("PATH", &bin)]);
        let docker = bin.join("docker");
        let header = b"#!/bin/sh\nexec \"/fixture/podman\" \"$@\"\n# ";
        for (length, expected) in [(65_535, true), (65_536, false), (65_537, false)] {
            let mut bytes = header.to_vec();
            bytes.resize(length, b'x');
            crate::test_support::write_executable(&docker, bytes).expect("write the wrapper");
            assert_eq!(host.docker_is_podman_shim(), expected, "length {length}");
        }
        executable(&docker, "exec /fixture/not-podman");
        assert!(!host.docker_is_podman_shim());
        fs::remove_dir_all(root).expect("remove the fixture tool directory");
    }

    #[test]
    fn docker_is_a_shim_only_when_it_is_podman() {
        let root = scratch("docker");
        let bin = root.join("bin");
        let host = host(Runtime::Native, &[("PATH", &bin)]);
        executable(&root.join("podman"), "exit 0");
        symlink(root.join("podman"), root.join("alias")).unwrap();
        fs::create_dir_all(&bin).unwrap();
        symlink(root.join("podman"), bin.join("podman")).unwrap();
        // A chain of links that ends at podman.
        symlink(root.join("alias"), bin.join("docker")).unwrap();
        assert!(host.docker_is_podman_shim());
        fs::remove_file(bin.join("docker")).unwrap();
        // A large binary is never read as a script.
        crate::test_support::write_executable(bin.join("docker"), vec![b'#'; 70_000]).unwrap();
        assert!(!host.docker_is_podman_shim());
        fs::remove_file(bin.join("docker")).unwrap();
        // A link to another program is not Podman.
        executable(&root.join("moby"), "exit 0");
        symlink(root.join("moby"), bin.join("docker")).unwrap();
        assert!(!host.docker_is_podman_shim());
        fs::remove_file(bin.join("docker")).unwrap();
        fs::remove_file(bin.join("podman")).unwrap();
        executable(&bin.join("docker"), "exec /usr/bin/podman \"$@\"");
        assert!(host.docker_is_podman_shim());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn privileged_commands_say_when_they_never_got_administrator_access() {
        let root = scratch("privileged-access");
        let script = root.join("answer");
        let answer = |authorization, reply: &str| {
            crate::test_support::write_executable(&script, format!("#!/bin/sh\n{reply}\n"))
                .unwrap();
            let mut host = host(Runtime::Flatpak, &[]);
            host.set_bridge_for_tests(&script);
            host.privileged(
                Path::new("/usr/bin/flatpak"),
                &["--system".into()],
                authorization,
                &Cancellation::default(),
            )
        };
        let polkit = Authorization::Polkit;
        let sudo = Authorization::SudoNonInteractive;
        // pkexec's own exit codes. KDE's agent gives 127 for a closed dialog
        // too, the same as for three wrong passwords.
        assert_eq!(
            answer(polkit, "exit 126"),
            Err(ExecutionError::AuthorizationCancelled)
        );
        assert_eq!(
            answer(polkit, "exit 127"),
            Err(ExecutionError::AuthorizationDenied)
        );
        assert_eq!(
            answer(sudo, "echo 'sudo: a password is required' >&2; exit 1"),
            Err(ExecutionError::AuthorizationDenied)
        );
        // What the program itself answers stays for its caller to read.
        assert_eq!(answer(polkit, "exit 0").unwrap().code, Some(0));
        assert_eq!(
            answer(polkit, "echo 'sudo: not ours' >&2; exit 1")
                .unwrap()
                .code,
            Some(1)
        );
        assert_eq!(answer(sudo, "exit 1").unwrap().code, Some(1));
        assert_eq!(answer(sudo, "exit 127").unwrap().code, Some(127));
        assert_eq!(answer(sudo, "exit 3").unwrap().code, Some(3));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn privileged_apt_and_repository_writes_use_fixed_programs() {
        let root = scratch("privileged");
        let mut host = host(Runtime::Flatpak, &[]);
        host.set_bridge_for_tests(Path::new("/bin/echo"));
        let cancel = Cancellation::default();
        let apt = host
            .apt(
                AptAction::Install("fixture".into()),
                Authorization::SudoNonInteractive,
                &cancel,
            )
            .unwrap();
        assert!(
            String::from_utf8_lossy(&apt.stdout).contains("/usr/bin/sudo -n -- /usr/bin/apt-get")
        );
        let source = root.join("fixture.sources");
        fs::write(&source, "Types: deb\n").unwrap();
        let digest = "c".repeat(64);
        let installed = host
            .install_repository_file(
                &source,
                "apt",
                "sources",
                &digest,
                Authorization::Polkit,
                &cancel,
            )
            .unwrap();
        let output = String::from_utf8_lossy(&installed.stdout).into_owned();
        assert!(output.contains("/usr/bin/pkexec --disable-internal-agent /usr/bin/install"));
        assert!(output.contains(&format!("pkgdeck-{digest}.sources")));
        host.set_bridge_for_tests(&root.join("missing-spawn"));
        assert!(matches!(
            host.apt_group(
                &[AptAction::Install("fixture".into())],
                Authorization::Polkit,
                &cancel
            ),
            Err(ExecutionError::Disabled(_))
        ));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn macports_is_found_in_its_own_folder_off_path() {
        let root = scratch("port");
        let bridge = root.join("spawn");
        executable(&bridge, "echo \"$@\"");
        let mut host = host(Runtime::Flatpak, &[("PATH", &root.join("empty"))]);
        host.set_bridge_for_tests(&bridge);
        let result = host
            .system_manager(
                "port",
                &["installed".into()],
                &Cancellation::default(),
                false,
                Authorization::Polkit,
            )
            .unwrap();
        assert!(
            String::from_utf8_lossy(&result.stdout).ends_with("/opt/local/bin/port installed\n")
        );
        // softwareupdate lives in /usr/sbin, which PATH often leaves out.
        let result = host
            .system_manager(
                "softwareupdate",
                &["--list".into()],
                &Cancellation::default(),
                false,
                Authorization::Polkit,
            )
            .unwrap();
        assert!(
            String::from_utf8_lossy(&result.stdout).ends_with("/usr/sbin/softwareupdate --list\n")
        );
        // Those two folders stand in only for their own manager.
        assert!(matches!(
            host.system_manager("synthetic", &[], &Cancellation::default(), false, Authorization::Polkit),
            Err(ExecutionError::Disabled(reason)) if reason == "synthetic not found"
        ));
        // Writes run each manager from its own system folder.
        for (manager, path) in [
            ("apk", "/sbin/apk"),
            ("port", "/opt/local/bin/port"),
            ("softwareupdate", "/usr/sbin/softwareupdate"),
        ] {
            let result = host
                .system_manager(
                    manager,
                    &["synthetic".into()],
                    &Cancellation::default(),
                    true,
                    Authorization::SudoNonInteractive,
                )
                .unwrap();
            let ran = String::from_utf8_lossy(&result.stdout);
            let want = format!(" {path} synthetic");
            assert!(ran.contains(&want), "{manager}: {ran}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn administrator_dialog_cancel_is_reported() {
        let completion = |code, stderr: &str| Completion {
            code: Some(code),
            signal: None,
            stdout: vec![],
            stderr: stderr.as_bytes().to_vec(),
            truncated: false,
            cancellation_deferred: false,
        };
        assert!(matches!(
            administrator_result(completion(1, "execution error: User canceled. (-128)")),
            Err(ExecutionError::AuthorizationCancelled)
        ));
        assert_eq!(
            administrator_result(completion(1, "other failure"))
                .unwrap()
                .code,
            Some(1)
        );
        assert_eq!(
            administrator_result(completion(0, "")).unwrap().code,
            Some(0)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn host_environment_comes_from_the_bridge() {
        let root = scratch("environment");
        let bridge = root.join("spawn");
        executable(&bridge, "printf 'HOME=/home/fixture\\0PATH=/usr/bin\\0'");
        let env = flatpak_host_environment_from(&crate::portal::fake(&bridge)).unwrap();
        assert_eq!(env[&OsString::from("HOME")], "/home/fixture");
        assert_eq!(env[&OsString::from("PATH")], "/usr/bin");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn source_editor_opens_through_the_host_bridge() {
        let root = scratch("editor");
        let record = root.join("record");
        let bridge = root.join("spawn");
        executable(&bridge, &format!("echo \"$@\" >> '{}'", record.display()));
        executable(&root.join("bin/apt-get"), "exit 0");
        let mut host = host(
            Runtime::Flatpak,
            &[("PATH", &root.join("bin")), ("DISPLAY", Path::new(":91"))],
        );
        host.set_bridge_for_tests(&bridge);
        let transport = crate::backends::NativeTransport {
            host,
            authorization: Authorization::Polkit,
        };
        assert!(crate::backends::Transport::repository_editor_available(
            &transport
        ));
        let host = &transport.host;
        assert!(host
            .source_editor_path_with(Path::new("/usr/bin/pkexec"), Path::new("/usr/bin/env"), &[])
            .unwrap()
            .is_none());
        host.open_source_editor(Authorization::Polkit).unwrap();
        let calls = fs::read_to_string(&record).unwrap();
        assert!(calls.lines().last().unwrap().ends_with(
            "/usr/bin/pkexec --disable-internal-agent /usr/bin/env DISPLAY=:91 /usr/bin/software-properties-qt"
        ));
        fs::remove_dir_all(root).unwrap();
    }
}
