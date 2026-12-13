mod terminal;

use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "pkgdeck-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        let brew = path.join("brew");
        pkgdeck_core::test_support::write_executable(&brew, include_str!("fixtures/brew.sh"))
            .unwrap();
        Self(path)
    }
    fn command(&self) -> Command {
        let mut command = self.native_command();
        command.args(["--from", "homebrew"]);
        command
    }
    fn native_command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pkd"));
        command
            .env("PATH", &self.0)
            .env("HOME", &self.0)
            .env("XDG_STATE_HOME", &self.0)
            .env("XDG_CACHE_HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0)
            .env_remove("SNAP")
            .env_remove("FLATPAK_ID");
        command
    }
    fn terminal_install(&self, answer: &str, no_color: bool) -> Output {
        self.terminal(
            "exec \"$PKGDECK_TEST_CLI\" --from homebrew install fixture",
            answer,
            no_color,
        )
    }
    fn terminal(&self, invocation: &str, answer: &str, no_color: bool) -> Output {
        let mut command = terminal::command(invocation);
        command
            .env("XDG_STATE_HOME", &self.0)
            .env("XDG_CACHE_HOME", &self.0)
            .env("XDG_CONFIG_HOME", &self.0);
        if no_color {
            command.env("NO_COLOR", "1");
        } else {
            command.env_remove("NO_COLOR");
        }
        terminal::run(&self.0, command, answer)
    }
    fn call(&self, args: &[&str], code: i32) -> Value {
        let output = self.command().arg("--json").args(args).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(code),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["exit_code"], code);
        assert!(!String::from_utf8_lossy(&output.stdout).contains("synthetic native progress"));
        value["data"].clone()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
#[test]
fn commands_use_sanitized_host_transport_and_one_json_document() {
    let fixture = Fixture::new();
    fixture.call(&["sources"], 0);
    assert_eq!(
        fixture.call(&["search", "fixture"], 0)["packages"][0]["id"]["name"],
        "fixture"
    );
    fixture.call(&["info", "fixture"], 0);
    fixture.call(&["doctor"], 2);
    fixture.call(&["install", "fixture"], 2);
    if !rustix_root() {
        fixture.call(&["--yes", "install", "fixture"], 0);
        // Upgrading uses the tap as it is; only a refresh fetches.
        fixture.call(&["--yes", "upgrade", "fixture"], 0);
        assert_eq!(
            fixture.call(&["list"], 0)["packages"][0]["installed_version"],
            "1.0"
        );
        // A failed fetch must not upgrade against the stale tap.
        fs::write(fixture.0.join("fail-update"), "").unwrap();
        let refused = fixture
            .command()
            .args(["--json", "--yes", "update", "fixture"])
            .output()
            .unwrap();
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stdout).contains("synthetic update failure"));
        fs::remove_file(fixture.0.join("fail-update")).unwrap();
        assert_eq!(
            fixture.call(&["list"], 0)["packages"][0]["installed_version"],
            "1.0"
        );
        let refreshed = fixture.call(&["refresh"], 0);
        assert_eq!(refreshed["updates"][0]["candidate_version"], "2.0");
        assert_eq!(
            fixture.call(&["list"], 0)["packages"][0]["update"],
            "available"
        );
        fixture.call(&["--yes", "upgrade", "fixture"], 0);
        assert_eq!(
            fixture.call(&["list"], 0)["packages"][0]["installed_version"],
            "2.0"
        );
        let updated = fixture.call(&["--yes", "update"], 0);
        assert_eq!(
            updated["refresh"]["operations"][0]["operation"]["refresh"]["backend"],
            "homebrew"
        );
        assert_eq!(updated["operations"], serde_json::json!([]));
        fixture.call(&["--yes", "remove", "fixture"], 0);
    }
    assert!(fixture
        .command()
        .args(["search", "fixture"])
        .output()
        .unwrap()
        .status
        .success());
    fs::write(fixture.0.join("fail"), "").unwrap();
    fixture.call(&["sources"], 1);
    fixture.call(&["search", "fixture"], 8);
    fs::remove_file(fixture.0.join("brew")).unwrap();
    fixture.call(&["sources"], 0);
    fixture.call(&["--yes", "update"], 1);
}
fn rustix_root() -> bool {
    std::env::var("USER").is_ok_and(|v| v == "root")
}

#[test]
fn mixed_read_only_and_writable_sources_keep_writes_and_confirmation() {
    let fixture = Fixture::new();
    let from = ["--from", "macos-apps"];
    assert_eq!(
        fixture.call(&[from[0], from[1], "install", "fixture"], 2)["error"],
        "confirmation_required"
    );
    if !rustix_root() {
        for operation in ["install", "upgrade", "remove"] {
            fixture.call(&[from[0], from[1], "--yes", operation, "fixture"], 0);
        }
        assert!(fixture.call(&["list"], 0)["packages"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}

#[test]
fn container_images_keep_stable_ids_and_friendly_cli_names() {
    let fixture = Fixture::new();
    let docker = fixture.0.join("docker");
    pkgdeck_core::test_support::write_executable(
        &docker,
        r#"#!/bin/sh
case "$1" in
  version) printf '%s\n' '{}' ;;
  image) printf '%s\n' '{"ID":"sha256:0123456789abcdef","Repository":"example/app","Tag":"latest","Digest":"sha256:aaaa","Size":"42MB","CreatedSince":"2 days ago"}' ;;
  *) exit 64 ;;
esac
"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pkd"))
        .env("PATH", &fixture.0)
        .env("HOME", &fixture.0)
        .env("XDG_STATE_HOME", &fixture.0)
        .env("XDG_CACHE_HOME", &fixture.0)
        .env("XDG_CONFIG_HOME", &fixture.0)
        .env_remove("SNAP")
        .env_remove("FLATPAK_ID")
        .args(["--json", "--from", "docker", "list"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    let image = &value["data"]["packages"][0];
    assert_eq!(image["id"]["name"], "sha256:0123456789abcdef");
    assert_eq!(image["id"]["reference"], "example/app:latest");
    assert_eq!(image["display_name"], "example/app:latest");
    assert_eq!(image["id"]["scope"], "system");
}
#[test]
fn flatpak_fails_closed_without_host_bridge() {
    let fixture = Fixture::new();
    for args in [
        vec!["--json", "--from", "apt", "search", "fixture"],
        vec!["--json", "--from", "homebrew", "list"],
        vec!["--json", "--yes", "--from", "apt", "install", "fixture"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_pkd"))
            .env("HOME", &fixture.0)
            .env("XDG_STATE_HOME", &fixture.0)
            .env("XDG_CACHE_HOME", &fixture.0)
            .env("XDG_CONFIG_HOME", &fixture.0)
            .env("FLATPAK_ID", "io.github.astrovm.PkgDeck")
            .env(
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/pkgdeck-synthetic-missing-bus",
            )
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(value.to_string().to_lowercase().contains("unavailable"));
    }
}

#[test]
fn a_terminal_waiting_for_input_stops_at_its_deadline() {
    let fixture = Fixture::new();
    let error = terminal::run_with_limit(
        &fixture.0,
        terminal::command("read -r line"),
        "",
        std::time::Duration::from_millis(200),
    )
    .expect_err("the terminal must time out while the input pipe stays open");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}

#[test]
fn a_terminal_drains_output_larger_than_its_buffer_from_both_streams() {
    let fixture = Fixture::new();
    let output = fixture.terminal("printf 'out%65536s' x; printf 'err' >&2", "", true);
    assert!(output.status.success());
    assert_eq!(output.stdout.len(), 3 + 65536 + 3);
    assert!(output.stdout.starts_with(b"out "));
    assert!(output.stdout.ends_with(b"xerr"));
}

#[test]
fn a_terminal_command_ignoring_hangup_is_reaped_at_the_deadline() {
    let fixture = Fixture::new();
    let error = terminal::run_with_limit(
        &fixture.0,
        terminal::command(r#"trap '' HUP; echo $$ > "$HOME/pid"; exec /bin/sleep 5"#),
        "",
        std::time::Duration::from_secs(1),
    )
    .expect_err("sleep must time out");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert_stopped(fixture.0.join("pid"));
}

#[test]
fn a_terminal_timeout_also_stops_the_manager_in_its_own_process_group() {
    let fixture = Fixture::new();
    fs::write(fixture.0.join("slow-update"), "6").expect("slow fixture");
    let error = terminal::run_with_limit(
        &fixture.0,
        terminal::command(r#"exec "$PKGDECK_TEST_CLI" --from homebrew refresh"#),
        "",
        std::time::Duration::from_secs(2),
    )
    .expect_err("the slow refresh must time out");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert_stopped(fixture.0.join("update-pid"));
}

fn assert_stopped(path: PathBuf) {
    let pid = fs::read_to_string(path).expect("command started");
    let pid = rustix::process::Pid::from_raw(pid.trim().parse().expect("command PID"))
        .expect("positive command PID");
    assert_eq!(
        rustix::process::test_kill_process(pid),
        Err(rustix::io::Errno::SRCH)
    );
}

#[test]
fn terminal_confirmation_defaults_to_no_and_accepts_explicit_approval() {
    let fixture = Fixture::new();
    let declined = fixture.terminal_install("\n", false);
    let output = String::from_utf8_lossy(&declined.stdout);
    assert_eq!(declined.status.code(), Some(7), "{output}");
    assert!(output.contains("Install fixture"));
    assert!(output.contains("Homebrew"), "{output}");
    assert!(
        output.contains("Apply this change?") && output.contains("[y/N]"),
        "{output}"
    );
    assert!(!output.contains("Apply these 1 changes?"), "{output}");
    assert!(
        output
            .find("Finding packages")
            .zip(output.find("Apply this change?"))
            .is_some_and(|(working, confirm)| working < confirm),
        "the terminal shows progress before asking for confirmation: {output}"
    );
    assert!(output.contains("Cancelled. Nothing was changed."));
    assert!(output.contains("\x1b["));
    assert!(!fixture.0.join("state.json").exists());

    if !rustix_root() {
        let approved = fixture.terminal_install("yes\n", true);
        let output = String::from_utf8_lossy(&approved.stdout);
        assert!(approved.status.success(), "{output}");
        assert!(output.contains("✓ Install fixture"));
        assert!(output.contains("Done. 1 change applied."));
        assert!(!output.contains('\x1b'));
        let state: Value =
            serde_json::from_slice(&fs::read(fixture.0.join("state.json")).unwrap()).unwrap();
        assert_eq!(state["installed"], "1.0");
    }
}

#[test]
fn one_terminal_stream_is_not_enough_to_approve_a_change() {
    let fixture = Fixture::new();
    for (command, written_result) in [
        (
            "exec \"$PKGDECK_TEST_CLI\" --from homebrew install fixture </dev/null",
            false,
        ),
        (
            "exec \"$PKGDECK_TEST_CLI\" --from homebrew install fixture >\"$HOME/answer\"",
            true,
        ),
        (
            "exec \"$PKGDECK_TEST_CLI\" --json --from homebrew install fixture",
            false,
        ),
    ] {
        let output = fixture.terminal(command, "\n", true);
        let text = if written_result {
            fs::read_to_string(fixture.0.join("answer")).expect("redirected output")
        } else {
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        assert_eq!(output.status.code(), Some(2), "{text}");
        assert!(text.contains("add --yes"), "{text}");
        assert!(!text.contains("[y/N]"), "{text}");
        assert!(!fixture.0.join("state.json").exists());
    }
}

#[test]
fn piped_text_results_keep_the_individual_operations() {
    let fixture = Fixture::new();
    let output = fixture
        .command()
        .arg("refresh")
        .output()
        .expect("run fixture refresh");
    let report = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{report}");
    assert!(report.contains("Refresh Homebrew"), "{report}");
}

#[test]
fn a_command_without_from_still_discovers_the_available_managers() {
    let fixture = Fixture::new();
    let output = fixture
        .native_command()
        .args(["--json", "sources"])
        .output()
        .expect("discover fixture managers");
    let document: Value =
        serde_json::from_slice(&output.stdout).expect("source discovery handles JSON");
    let sources = document["data"]["sources"]
        .as_array()
        .expect("source report");
    assert!(
        sources
            .iter()
            .any(|source| source["backend"] == "homebrew"
                && source["availability"]["Ok"] == "available"),
        "{document}"
    );
}

#[test]
fn a_terminal_refresh_runs_without_reviewing_a_change() {
    let fixture = Fixture::new();
    let output = fixture.terminal(
        "exec \"$PKGDECK_TEST_CLI\" --from homebrew refresh",
        "",
        true,
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("✓ Refresh Homebrew"), "{text}");
    assert!(
        !text.contains("1 change") && !text.contains("[y/N]"),
        "{text}"
    );
}

#[test]
fn native_search_uses_installed_inventory_for_package_actions() {
    let fixture = Fixture::new();
    let executable = fixture.0.join("dnf");
    pkgdeck_core::test_support::write_executable(&executable, r#"#!/bin/sh
case " $* " in
  *" --installed "*)
    if [ -f "$HOME/installed" ]; then
      printf '%s\n' 'synthetic-player|x86_64|1.0|Synthetic installed player'
    fi
    ;;
  *)
    printf '%s\n' 'synthetic-player|x86_64|2.0|Synthetic player' 'synthetic-player-plugin|x86_64|1.0|Synthetic plugin'
    ;;
esac
"#).unwrap();
    let search = || {
        let output = Command::new(env!("CARGO_BIN_EXE_pkd"))
            .env("PATH", &fixture.0)
            .env("HOME", &fixture.0)
            .env("XDG_STATE_HOME", &fixture.0)
            .env("XDG_CACHE_HOME", &fixture.0)
            .env("XDG_CONFIG_HOME", &fixture.0)
            .env_remove("SNAP")
            .env_remove("FLATPAK_ID")
            .args(["--json", "--from", "dnf", "search", "synthetic-player"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["data"]["packages"].clone()
    };
    let offers = search();
    assert_eq!(offers.as_array().unwrap().len(), 2);
    assert!(offers
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["installed_version"].is_null()));
    fs::write(fixture.0.join("installed"), "").unwrap();
    let packages = search();
    assert_eq!(packages[0]["id"]["name"], "synthetic-player");
    assert_eq!(packages[0]["installed_version"], "1.0");
    assert_eq!(packages[0]["candidate_version"], "2.0");
    assert!(packages[1]["installed_version"].is_null());
}

#[test]
fn repositories_use_selected_scope_and_require_noninteractive_consent() {
    let fixture = Fixture::new();
    let flatpak = fixture.0.join("flatpak");
    pkgdeck_core::test_support::write_executable(
        &flatpak,
        r#"#!/bin/sh
case "$*" in
  *remotes*) printf 'fixture\tFixture\thttps://example.invalid\t1\n' ;;
  *) printf '%s\n' "$@" > "$HOME/repository-call" ;;
esac
"#,
    )
    .unwrap();
    let command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pkd"));
        command
            .env("PATH", &fixture.0)
            .env("HOME", &fixture.0)
            .env("XDG_STATE_HOME", &fixture.0)
            .env("XDG_CACHE_HOME", &fixture.0)
            .env("XDG_CONFIG_HOME", &fixture.0)
            .env_remove("SNAP")
            .env_remove("FLATPAK_ID")
            .args(["--json", "--from", "flatpak", "--scope", "user"]);
        command
    };
    let listed = command().args(["repos", "list"]).output().unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let data: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(data["data"]["repositories"].as_array().unwrap().len(), 1);
    assert!(data["data"]["repositories"][0]["scope"]
        .get("user")
        .is_some());
    let declined = command()
        .args(["repos", "disable", "fixture"])
        .output()
        .unwrap();
    assert_eq!(declined.status.code(), Some(2));
    assert!(!fixture.0.join("repository-call").exists());
    if !rustix::process::geteuid().is_root() {
        let approved = command()
            .args(["--yes", "repos", "disable", "fixture"])
            .output()
            .unwrap();
        assert!(
            approved.status.success(),
            "{}",
            String::from_utf8_lossy(&approved.stdout)
        );
        let called = fs::read_to_string(fixture.0.join("repository-call")).unwrap();
        assert!(called.contains("--user\n"));
        assert!(called.contains("remote-modify\n--disable\nfixture\n"));
        assert!(!called.contains("--system"));
    }
}
