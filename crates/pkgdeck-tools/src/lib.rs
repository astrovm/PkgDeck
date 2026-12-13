//! Local acceptance drivers. All fixture state is disposable; no host writes.
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread::sleep,
    time::{Duration, Instant},
};

pub struct Temp(pub PathBuf);
impl Default for Temp {
    fn default() -> Self {
        Self::new()
    }
}
impl Temp {
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "pkgdeck-tools-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub struct Process(pub Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub fn command(args: &[String]) -> Command {
    let mut c = Command::new(&args[0]);
    c.args(&args[1..]);
    c
}
pub fn run(c: &mut Command) -> String {
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{c:?}: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
/// Read a fixture log once the in-flight queries have stopped appending.
fn stable_bytes(path: &Path) -> Vec<u8> {
    let mut last = fs::read(path).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut unchanged_since = Instant::now();
    while Instant::now() < deadline {
        sleep(Duration::from_millis(40));
        let current = fs::read(path).unwrap_or_default();
        if current == last {
            if !last.is_empty() && unchanged_since.elapsed() >= Duration::from_millis(400) {
                return current;
            }
        } else {
            last = current;
            unchanged_since = Instant::now();
        }
    }
    panic!(
        "package queries did not settle at {}: {}",
        path.display(),
        String::from_utf8_lossy(&last)
    );
}

/// Same writer as `pkgdeck-core`. This crate does not depend on it: `fixture`
/// is library code, so a dev-dependency feature would not be on for `cargo build`.
/// Public so both writers stay live here; only `write_executable` is called.
#[path = "../../pkgdeck-core/src/test_support.rs"]
pub mod test_support;
#[track_caller]
fn until(mut predicate: impl FnMut() -> bool, seconds: u64) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !predicate() {
        assert!(Instant::now() < deadline, "acceptance operation timed out");
        sleep(Duration::from_millis(20));
    }
}
fn fixture(batch: bool) -> Temp {
    let dir = Temp::new();
    test_support::write_executable(
        dir.0.join("brew"),
        if batch {
            include_str!("../../pkd/tests/fixtures/brew_batch.sh")
        } else {
            include_str!("../../pkd/tests/fixtures/brew.sh")
        },
    )
    .unwrap();
    dir
}
fn invocation(args: &[String], dir: &Path) -> Vec<String> {
    let mut result = vec![
        "/usr/bin/env".into(),
        "-u".into(),
        "SNAP".into(),
        "-u".into(),
        "FLATPAK_ID".into(),
        format!("HOME={}", dir.display()),
        format!("PATH={}", dir.display()),
    ];
    result.extend_from_slice(args);
    result.extend(["--from".into(), "homebrew".into()]);
    result
}
fn state(dir: &Path) -> Value {
    let path = dir.join("state.json");
    let raw =
        fs::read(&path).unwrap_or_else(|e| panic!("Cannot read fixture state at {path:?}: {e}"));
    serde_json::from_slice(&raw).unwrap()
}

fn update_count(settings: &Path) -> Option<u64> {
    let window: Value = serde_json::from_slice(&fs::read(settings).ok()?).ok()?;
    let badge: Value = serde_json::from_str(window["lastBackgroundState"].as_str()?).ok()?;
    badge["available"].as_u64()
}

/// CPU ticks used by `pid`, or `None` while one of its child processes is
/// still running. Linux-only, like the rest of the desktop driver.
fn settled_cpu(pid: u32) -> Option<u64> {
    let stat = |pid: &str| fs::read_to_string(format!("/proc/{pid}/stat")).ok();
    // Fields after the parenthesised command name: state, ppid, ..., utime, stime.
    let fields = |stat: &str| -> Vec<String> {
        stat.rsplit_once(')')
            .map(|(_, rest)| rest.split_whitespace().map(String::from).collect())
            .unwrap_or_default()
    };
    let own = fields(&stat(&pid.to_string())?);
    let ticks = own.get(11)?.parse::<u64>().ok()? + own.get(12)?.parse::<u64>().ok()?;
    let parent = pid.to_string();
    for entry in fs::read_dir("/proc").ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(child) = stat(&name) else { continue };
        let child = fields(&child);
        if child.get(1) == Some(&parent) && child.first().map(String::as_str) != Some("Z") {
            return None;
        }
    }
    Some(ticks)
}
/// The command lines of `pid`'s running child processes.
fn helpers(pid: u32) -> Vec<String> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            let stat = fs::read_to_string(dir.join("stat")).ok()?;
            let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
            (fields.get(1) == Some(&pid.to_string().as_str()) && fields.first() != Some(&"Z"))
                .then(|| fs::read(dir.join("cmdline")).ok())
                .flatten()
                .map(|line| {
                    String::from_utf8_lossy(&line)
                        .replace('\0', " ")
                        .trim()
                        .to_owned()
                })
        })
        .collect()
}
pub struct Desktop {
    server: Process,
    process: Option<Process>,
    dir: Temp,
    display: String,
    window: String,
}
impl Default for Desktop {
    fn default() -> Self {
        Self::new()
    }
}
impl Desktop {
    pub fn new() -> Self {
        let dir = Temp::new();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o700)).unwrap();
        let displayfile = dir.0.join("display");
        let output = fs::File::create(&displayfile).unwrap();
        let errors = dir.0.join("xvfb.log");
        let mut server = Process(
            Command::new("Xvfb")
                .args([
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    "1280x900x24",
                    "-nolisten",
                    "tcp",
                    "-ac",
                ])
                .stdout(output)
                .stderr(fs::File::create(&errors).unwrap())
                .spawn()
                .unwrap(),
        );
        // A busy runner can take a while to start it; one that stops says why.
        until(
            || {
                if let Ok(Some(status)) = server.0.try_wait() {
                    panic!(
                        "Xvfb stopped ({status}): {}",
                        fs::read_to_string(&errors).unwrap_or_default()
                    );
                }
                fs::read_to_string(&displayfile).unwrap().contains('\n')
            },
            30,
        );
        let number = fs::read_to_string(displayfile).unwrap();
        assert!(number.trim().chars().all(|c| c.is_ascii_digit()));
        Self {
            server,
            process: None,
            dir,
            display: format!(":{}", number.trim()),
            window: String::new(),
        }
    }
    fn xcommand(&self) -> Command {
        let mut c = Command::new("timeout");
        c.args(["--kill-after=5s", "10s", "xdotool"]);
        c.env("DISPLAY", &self.display);
        c
    }
    pub fn xdo(&self, args: &[&str]) -> String {
        run(self.xcommand().args(args)).trim().to_string()
    }
    pub fn launch(&mut self, args: &[String]) {
        let log = fs::File::create(self.dir.0.join("application.log")).unwrap();
        // The first window opens Set up PkgDeck, and a dialog takes the
        // keyboard. Answered already, unless an earlier launch saved more.
        let settings = self.dir.0.join("pkgdeck/window.json");
        if !settings.exists() {
            fs::create_dir_all(settings.parent().unwrap()).unwrap();
            fs::write(&settings, r#"{"setupAsked":true}"#).unwrap();
        }
        self.process = Some(Process(
            command(args)
                .env("DISPLAY", &self.display)
                .env_remove("WAYLAND_DISPLAY")
                .env("XDG_RUNTIME_DIR", &self.dir.0)
                .env("XDG_CONFIG_HOME", &self.dir.0)
                .env("XDG_STATE_HOME", &self.dir.0)
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        ));
        until(
            || {
                assert!(
                    self.process
                        .as_mut()
                        .unwrap()
                        .0
                        .try_wait()
                        .unwrap()
                        .is_none(),
                    "{}",
                    self.logs()
                );
                let out = self
                    .xcommand()
                    .args(["search", "--onlyvisible", "--name", "^PkgDeck"])
                    .output()
                    .unwrap();
                if out.status.success() {
                    self.window = String::from_utf8(out.stdout)
                        .unwrap()
                        .lines()
                        .next()
                        .unwrap()
                        .into();
                    true
                } else {
                    false
                }
            },
            20,
        );
        // XCreateWindow precedes mapping. Even a visible search can race with
        // a resize/remap, so retry focus until X confirms the input target.
        until(
            || {
                self.xcommand()
                    .args(["windowfocus", &self.window])
                    .output()
                    .is_ok_and(|output| output.status.success())
            },
            20,
        );
        self.idle();
    }
    /// The app's output, then whether it exited and which helpers it is
    /// running, so a failure says what the app was doing.
    fn logs(&mut self) -> String {
        let mut text = fs::read_to_string(self.dir.0.join("application.log")).unwrap_or_default();
        if let Some(process) = self.process.as_mut() {
            match process.0.try_wait() {
                Ok(Some(status)) => text.push_str(&format!("\napp exited: {status}")),
                _ => {
                    let helpers = helpers(process.0.id());
                    text.push_str(&format!("\napp running, helpers: {helpers:?}"));
                }
            }
        }
        // "Failed to open connection to X server" alone does not say whether
        // the X server stopped or its socket went away.
        match self.server.0.try_wait() {
            Ok(Some(status)) => {
                // Read the log after the exit, so it has the last message.
                let errors = fs::read_to_string(self.dir.0.join("xvfb.log")).unwrap_or_default();
                text.push_str(&format!("\nXvfb stopped ({status}): {errors}"));
            }
            Ok(None) => {
                let socket = format!("/tmp/.X11-unix/X{}", &self.display[1..]);
                let present = Path::new(&socket).exists();
                text.push_str(&format!("\nXvfb running, {socket} present: {present}"));
            }
            Err(error) => text.push_str(&format!("\nXvfb state unknown: {error}")),
        }
        text
    }
    /// Wait until the app has settled: no helper process is running and the
    /// app has used no CPU for a short quiet period. Anything still busy
    /// after two seconds (an animation, a slow helper) waits the full time.
    pub fn idle(&mut self) {
        self.settle(Duration::from_secs(2));
    }
    /// [`Self::idle`], waiting up to `limit` for a slow helper, such as a
    /// search or `brew update` on a busy runner.
    fn settle(&mut self, limit: Duration) {
        let pid = self.process.as_ref().unwrap().0.id();
        let start = Instant::now();
        let quiet_for = Duration::from_millis(300);
        sleep(Duration::from_millis(150));
        let mut last = settled_cpu(pid);
        let mut quiet_since = Instant::now();
        while start.elapsed() < limit {
            sleep(Duration::from_millis(50));
            let now = settled_cpu(pid);
            if now.is_none() || now != last {
                last = now;
                quiet_since = Instant::now();
            } else if quiet_since.elapsed() >= quiet_for {
                break;
            }
        }
        assert!(
            self.process
                .as_mut()
                .unwrap()
                .0
                .try_wait()
                .unwrap()
                .is_none(),
            "{}",
            self.logs()
        );
    }
    pub fn key(&mut self, key: &str) {
        self.xdo(&["key", "--clearmodifiers", key]);
        self.idle();
    }
    pub fn search(&mut self, name: &str) {
        self.key("ctrl+1");
        self.key("ctrl+f");
        self.key("ctrl+a");
        self.xdo(&["type", "--clearmodifiers", "--delay", "0", name]);
        self.key("Return");
        // The list can only take focus once the results are in, and a
        // manager's query can take longer than idle() waits.
        self.settle(Duration::from_secs(30));
        // Focusing the list selects its first row.
        self.key("ctrl+l");
        self.key("Home");
    }
    /// When PkgDeck last changed the user's own copies of package indexes,
    /// which a check refreshes without an operation of its own.
    fn indexes_changed() -> Option<std::time::SystemTime> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))?;
        newest_change(&base.join("pkgdeck/indexes"), 3)
    }
    pub fn write(&mut self, op: &str, name: &str) {
        let history = self.dir.0.join("pkgdeck/activity.json");
        let entries = || -> Vec<Value> {
            fs::read(&history)
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        };
        let previous = entries()
            .last()
            .and_then(|entry| entry["id"].as_u64())
            .unwrap_or(0);
        let (propose, confirm) = match op {
            "install" => ("Return", "alt+i"),
            "remove" => ("ctrl+d", "alt+r"),
            "upgrade" => ("ctrl+u", "alt+u"),
            // Check for updates refreshes first, with no review.
            "refresh" => ("ctrl+r", ""),
            _ => panic!("unknown operation"),
        };
        let started = || {
            entries()
                .last()
                .is_some_and(|entry| entry["id"].as_u64().unwrap_or(0) > previous)
        };
        let indexes = Self::indexes_changed();
        // System managers refresh their own copy as the check reads them,
        // with no operation in history.
        let refreshed = || op == "refresh" && Self::indexes_changed() > indexes;
        // idle() gives up after two seconds, and the shortcuts are disabled
        // while the app is busy. A slow details query on a real manager can
        // swallow both keys. History records an operation when it begins, so
        // nothing was applied until an entry appears and resending is safe.
        // Each try starts over from the search: a slow query can leave
        // nothing selected, and resending the keys alone can't fix that.
        for attempt in 1.. {
            // Check for updates lives on Updates; open it and let it load first.
            if op == "refresh" {
                self.key("ctrl+3");
                self.settle(Duration::from_secs(30));
            } else {
                self.search(name);
            }
            self.key(propose);
            if !confirm.is_empty() {
                self.key(confirm);
            }
            let wait = Instant::now() + Duration::from_secs(15);
            while !started() && !refreshed() && Instant::now() < wait {
                sleep(Duration::from_millis(50));
            }
            if started() {
                break;
            }
            if refreshed() {
                // The check goes on to read every source.
                self.settle(Duration::from_secs(60));
                return;
            }
            assert!(attempt < 3, "{op} did not start\n{}", self.logs());
        }
        // CPU idleness is not transaction completion. In particular, the ARM
        // package test could request Quit while the real manager was writing.
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let rows = entries();
            if let Some(entry) = rows
                .last()
                .filter(|entry| entry["id"].as_u64().unwrap_or(0) > previous)
            {
                if entry["finished_at"].is_number() {
                    assert_eq!(entry["state"], "finished", "{op}: {entry}\n{}", self.logs());
                    break;
                }
            }
            assert!(
                Instant::now() < deadline,
                "{op} did not finish: {rows:?}\n{}",
                self.logs()
            );
            sleep(Duration::from_millis(50));
        }
    }
    pub fn close(&mut self) {
        self.xdo(&["key", "--clearmodifiers", "ctrl+q"]);
        until(
            || {
                self.process
                    .as_mut()
                    .unwrap()
                    .0
                    .try_wait()
                    .unwrap()
                    .is_some()
            },
            10,
        );
        assert!(
            self.process.as_mut().unwrap().0.wait().unwrap().success(),
            "{}",
            self.logs()
        );
        assert!(!self.logs().contains("panicked"), "{}", self.logs());
        let _ = &mut self.server;
    }
}
/// The latest change under `dir`, folders included: a folder changes when
/// a download is renamed into it, whatever date the file itself carries.
fn newest_change(dir: &Path, depth: usize) -> Option<std::time::SystemTime> {
    let mut found = fs::metadata(dir).and_then(|meta| meta.modified()).ok();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let time = if path.is_dir() && depth > 0 {
            newest_change(&path, depth - 1)
        } else {
            entry.metadata().and_then(|meta| meta.modified()).ok()
        };
        found = found.max(time);
    }
    found
}
pub fn gui_lifecycle(args: &[String]) {
    let dir = fixture(false);
    let mut call = invocation(args, &dir.0);
    call.extend(["--auth".into(), "sudo".into()]);
    let mut gui = Desktop::new();
    gui.launch(&call);
    // The Updates preload runs `brew update` in the background, which moves
    // the fixture's tap to 2.0. Let it land first so it cannot race the
    // install below or the query count.
    until(
        || {
            fs::read(dir.0.join("state.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|current| current["candidate"] == "2.0")
        },
        30,
    );
    gui.search("fixture");
    // Selection can still be fetching details. Wait until that query lands
    // so the next arrow is what the assertion measures.
    let queries = stable_bytes(&dir.0.join("queries.log"));
    gui.key("Up");
    assert_eq!(fs::read(dir.0.join("queries.log")).unwrap(), queries);
    for (op, installed) in [("install", json!("2.0")), ("refresh", json!("2.0"))] {
        gui.write(op, "fixture");
        assert!(
            dir.0.join("state.json").exists(),
            "operation {op}: {}",
            gui.logs()
        );
        until(
            || {
                fs::read(dir.0.join("state.json"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                    .is_some_and(|current| {
                        current["installed"] == installed
                            && (op != "refresh" || current["candidate"] == "2.0")
                    })
            },
            15,
        );
        assert_eq!(
            state(&dir.0)["installed"],
            installed,
            "operation {op}: {}",
            gui.logs()
        );
        if op == "refresh" {
            assert_eq!(
                state(&dir.0)["candidate"],
                "2.0",
                "operation {op}: {}",
                gui.logs()
            );
        }
    }
    gui.key("ctrl+2");
    gui.key("ctrl+3");
    gui.xdo(&["windowsize", &gui.window, "400", "520"]);
    gui.key("ctrl+f");
    gui.xdo(&["windowsize", &gui.window, "1100", "760"]);
    fs::write(dir.0.join("fail"), "").unwrap();
    gui.search("fixture");
    fs::remove_file(dir.0.join("fail")).unwrap();
    test_support::write_executable(dir.0.join("brew"), "#!/bin/sh\nexec /bin/sleep 30\n").unwrap();
    gui.xdo(&["key", "--clearmodifiers", "ctrl+r"]);
    sleep(Duration::from_millis(300));
    gui.key("Escape");
    gui.close();
    // The next window opens at the size this one was left at.
    let saved: Value =
        serde_json::from_slice(&fs::read(gui.dir.0.join("pkgdeck/window.json")).unwrap()).unwrap();
    assert_eq!(
        (&saved["windowWidth"], &saved["windowHeight"]),
        (&json!(1100.0), &json!(760.0)),
        "{saved}"
    );
    gui.launch(&call);
    let geometry = gui.xdo(&["getwindowgeometry", &gui.window]);
    assert!(geometry.contains("Geometry: 1100x760"), "{geometry}");
    gui.close();
    for mode in ["success", "fail", "slow", "query-fails"] {
        let dir = fixture(true);
        let initial = json!({"fixture-a":"1","fixture-b":"1","fixture-current":"2"});
        fs::write(dir.0.join("state.json"), initial.to_string()).unwrap();
        if mode != "success" {
            fs::write(dir.0.join(mode), "").unwrap();
        }
        let mut call = invocation(args, &dir.0);
        call.extend(["--auth".into(), "sudo".into()]);
        let mut gui = Desktop::new();
        gui.launch(&call);
        gui.key("ctrl+3");
        // An idle CPU between queries does not mean the shortcuts are
        // enabled. The app saves its badge count after Updates has loaded.
        let settings = gui.dir.0.join("pkgdeck/window.json");
        let count = if mode == "query-fails" { 0 } else { 2 };
        until(|| update_count(&settings) == Some(count), 30);
        let history = gui.dir.0.join("pkgdeck/activity.json");
        gui.key("ctrl+shift+u");
        gui.key("alt+c");
        assert_eq!(state(&dir.0), initial, "{}", gui.logs());
        assert!(!dir.0.join("attempts").exists());
        assert!(!history.exists(), "Cancel started a batch in {mode}");
        gui.key("ctrl+shift+u");
        if mode == "slow" {
            gui.xdo(&["key", "--clearmodifiers", "alt+u"]);
            until(|| dir.0.join("started").exists(), 10);
            gui.key("Escape");
        } else {
            gui.key("alt+u");
        }
        // A failed write and an ignored shortcut both leave the fixture
        // unchanged. Only the write leaves a completed Activity entry.
        if mode == "query-fails" {
            assert!(!history.exists(), "no updates were available");
        } else {
            let entries = || {
                fs::read(&history)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                    .unwrap_or_default()
            };
            until(|| entries()[0]["finished_at"].is_number(), 10);
            let entries = entries();
            assert_eq!(entries.as_array().map(Vec::len), Some(1), "{entries}");
            let outcome = if mode == "fail" { "failed" } else { "finished" };
            assert_eq!(entries[0]["state"], outcome, "{mode}: {entries}");
        }
        let mut expected = initial;
        if matches!(mode, "success" | "slow") {
            expected["fixture-a"] = json!("2");
            expected["fixture-b"] = json!("2");
        }
        assert_eq!(state(&dir.0), expected, "mode {mode}: {}", gui.logs());
        if matches!(mode, "success" | "slow") {
            assert_eq!(fs::read_to_string(dir.0.join("attempts")).unwrap(), "all\n");
        } else {
            assert!(!dir.0.join("attempts").exists());
        }
        gui.key("ctrl+r");
        gui.close();
    }
}
pub fn gui(args: &[String], failure: bool) {
    use std::os::unix::fs::PermissionsExt;
    let dir = Temp::new();
    // The launch registers a single-instance socket in the runtime folder.
    // Give it a private, short one (a socket path must fit in sockaddr_un) so
    // the test never hands off to an installed PkgDeck that is running.
    let runtime = PathBuf::from("/tmp").join(dir.0.file_name().unwrap());
    let _ = fs::remove_dir_all(&runtime);
    fs::create_dir_all(&runtime).unwrap();
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).unwrap();
    // A private X display; the failure run gets none at all.
    let desktop = (!failure).then(Desktop::new);
    let mut c = Command::new("timeout");
    c.args(["--kill-after=5s", "60s"]).args(args);
    c.env("XDG_CONFIG_HOME", &dir.0)
        .env("XDG_DATA_HOME", &dir.0)
        .env("XDG_DATA_DIRS", &dir.0)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env_remove("WAYLAND_DISPLAY")
        .arg("--smoke-test");
    match &desktop {
        Some(desktop) => {
            c.env("DISPLAY", &desktop.display)
                .env("SNAP", "/synthetic-disabled-runtime");
        }
        None => {
            c.env_remove("DISPLAY");
        }
    }
    let out = c.output().unwrap();
    let _ = fs::remove_dir_all(&runtime);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(i32::from(failure)),
        "{stdout}{stderr}"
    );
    if failure {
        assert!(stderr.contains("pkgdeck: "), "{stderr}");
    } else {
        assert!(stdout.contains("PKGDECK_GUI_READY"), "{stdout}{stderr}");
    }
}

pub fn apt_lock_probe() {
    assert_eq!(
        fs::read_to_string("/etc/pkgdeck-disposable-ci-runner")
            .unwrap()
            .trim(),
        "github-hosted-ubuntu-26.04"
    );
    assert!(rustix::process::geteuid().is_root());
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/var/lib/dpkg/lock-frontend")
        .unwrap();
    // The same whole-file F_SETLK write lock that dpkg and APT take.
    rustix::fs::fcntl_lock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let out = Command::new("runuser")
        .args([
            "-u",
            "pkgdeck-test",
            "--",
            "/opt/pkgdeck-bin/examples/apt-probe",
            "sudo",
            "install",
            "pkgdeck-fixture",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("APT is busy"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn update_count_distinguishes_a_finished_empty_check_from_startup() {
        let dir = Temp::new();
        let settings = dir.0.join("window.json");
        assert_eq!(update_count(&settings), None);
        for data in [
            "{",
            "{}",
            r#"{"lastBackgroundState":"{"}"#,
            r#"{"lastBackgroundState":"{}"}"#,
        ] {
            fs::write(&settings, data).expect("write initial settings");
            assert_eq!(update_count(&settings), None);
        }
        for count in [0, 2] {
            let badge = json!({"available": count});
            let window = json!({"lastBackgroundState": badge.to_string()});
            fs::write(&settings, window.to_string()).expect("write completed check");
            assert_eq!(update_count(&settings), Some(count));
        }
    }

    fn at(path: &Path, seconds: u64) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn a_refreshed_copy_counts_as_a_change_even_with_old_file_dates() {
        let root =
            std::env::temp_dir().join(format!("pkgdeck-tools-indexes-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        assert_eq!(newest_change(&root, 3), None);
        let lists = root.join("apt/lists");
        fs::create_dir_all(&lists).unwrap();
        let before = newest_change(&root, 3).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        // APT dates a list by the server's copy, often long ago.
        let list = lists.join("example_Packages");
        fs::write(&list, "").unwrap();
        at(&list, 100);
        assert!(newest_change(&root, 3).unwrap() > before);
        fs::remove_dir_all(root).unwrap();
    }
}
