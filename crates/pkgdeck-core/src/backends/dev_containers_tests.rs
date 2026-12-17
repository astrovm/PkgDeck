use super::*;
use std::sync::{Arc, Mutex};

/// `podman ps --all --format json` (Podman 5.8, Fedora 43) with a Toolbx
/// container, a Distrobox container made from the Toolbx image (which
/// carries the Toolbx label), a plain Distrobox container and an
/// unrelated container.
const PODMAN: &str = r#"[
  {
    "Command": ["toolbox", "--log-level", "debug", "init-container"],
    "CreatedAt": "8 seconds ago",
    "Id": "1b418630ab8e0776d39dab117fe3f214c27e0c774d70c2a698c510a1b0068b55",
    "Image": "registry.fedoraproject.org/fedora-toolbox:43",
    "Labels": {
      "com.github.containers.toolbox": "true",
      "name": "fedora-toolbox",
      "org.opencontainers.image.version": "43",
      "version": "43"
    },
    "Mounts": ["/etc/profile.d/toolbox.sh", "/run/host", "/home/dev", "/usr/bin/toolbox"],
    "Names": ["fedora-toolbox-43"],
    "State": "running",
    "Status": "Up 3 minutes",
    "Created": 1790569975
  },
  {
    "Id": "d03cf38f6ad72c1d9b0d0a6e2b7f1f5e8f3f6c1b1c9e5c4c1f6f1a6b0c2d3e4f",
    "Image": "registry.fedoraproject.org/fedora-toolbox:43",
    "Labels": {
      "com.github.containers.toolbox": "true",
      "distrobox.unshare_groups": "0",
      "manager": "distrobox",
      "org.opencontainers.image.version": "43"
    },
    "Mounts": ["/tmp", "/usr/bin/entrypoint", "/usr/bin/distrobox-host-exec", "/usr/bin/distrobox-export"],
    "Names": ["dbx-fedora"],
    "State": "created",
    "Status": "Created",
    "Created": 1790569990
  },
  {
    "Id": "0c0ffee0c0ffee0c0ffee0c0ffee0c0ffee0c0ffee0c0ffee0c0ffee0c0ffee0c",
    "Image": "registry.fedoraproject.org/fedora-toolbox:42",
    "Labels": {"com.github.containers.toolbox": "true"},
    "Mounts": ["/usr/bin/entrypoint", "/usr/bin/distrobox-export"],
    "Names": ["old-distrobox"],
    "State": "exited",
    "Status": "Exited (0) 2 days ago",
    "Created": 1790000000
  },
  {
    "Id": "2fa79b20b732aa11bb22cc33dd44ee55ff66007788990011223344556677889a",
    "Image": "docker.io/library/alpine:3.22",
    "Labels": {"distrobox.unshare_groups": "0", "manager": "distrobox"},
    "Mounts": ["/usr/bin/entrypoint"],
    "Names": ["alpine-box"],
    "State": "running",
    "Status": "Up About a minute",
    "Created": 1790570000
  },
  {
    "Id": "99aa88bb77cc66dd55ee44ff3300112233445566778899aabbccddeeff001122",
    "Image": "docker.io/library/nginx:latest",
    "Labels": null,
    "Mounts": [],
    "Names": ["web"],
    "State": "running",
    "Status": "Up 1 hour",
    "Created": 1790570001
  },
  {
    "Id": "legacy",
    "Image": "registry.fedoraproject.org/fedora-toolbox:30",
    "Labels": {"com.github.debarshiray.toolbox": "true"},
    "Names": ["--help"],
    "State": "exited"
  }
]"#;

/// `distrobox list --no-color` (Distrobox 1.8.2.5).
const DISTROBOX_LIST: &str = "ID           | NAME                 | STATUS             | IMAGE                         \n\
551e7da831c7 | alpine-box           | Up 2 minutes       | docker.io/library/alpine:3.22 \n\
d03cf38f6ad7 | dbx-fedora           | Created            | registry.fedoraproject.org/fedora-toolbox:43\n";

#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
    /// `distrobox list` output; replaced to simulate a vanished container.
    list: Arc<Mutex<String>>,
    /// The manager `sh -c FIND_MANAGER` reports inside a Toolbx container.
    manager: Option<&'static str>,
    /// Make `sudo -S` fail the way it does when a password is set.
    password: bool,
    /// Every upgrade step inside a Toolbx container fails with this.
    run_failure: Option<ExecutionError>,
    /// Finding the package manager fails with a native error.
    probe_failure: Option<ExecutionError>,
    missing: bool,
    /// Every call fails with this.
    failure: Option<ExecutionError>,
    /// Replaces the `podman ps` answer.
    podman: Option<Completion>,
    /// `distrobox list` exits with an error.
    list_fails: bool,
    /// Cancellation arrives while looking for the package manager.
    cancel_after_probe: bool,
    /// Cancellation arrives during the first upgrade step, which finishes.
    cancel_on_write: bool,
    /// What `distrobox list` reports after an upgrade, if changed.
    after_upgrade: Option<&'static str>,
    /// Set once `rm` took a container out; Podman then lists none.
    removed: Arc<Mutex<bool>>,
    /// `rm` succeeds without removing anything.
    rm_keeps: bool,
    /// `rm` fails with this.
    rm_failure: Option<ExecutionError>,
    home: Option<PathBuf>,
    data_home: Option<PathBuf>,
    /// `distrobox upgrade` prints nothing.
    silent: bool,
}
fn done(text: &str, code: i32) -> Completion {
    Completion {
        code: Some(code),
        signal: None,
        stdout: text.as_bytes().to_vec(),
        stderr: vec![],
        truncated: false,
        cancellation_deferred: false,
    }
}
impl Transport for Fake {
    fn env(&self, name: &str) -> Option<OsString> {
        let value = match name {
            "HOME" => &self.home,
            _ => {
                assert_eq!(name, "XDG_DATA_HOME");
                &self.data_home
            }
        };
        value.clone().map(Into::into)
    }
    fn dev_tool(
        &self,
        executable: &str,
        args: &[OsString],
        cancel: &Cancellation,
        write: bool,
    ) -> Result<Completion, ExecutionError> {
        let args: Vec<String> = args.iter().map(|a| a.to_string_lossy().into()).collect();
        let line = format!("{executable} {}", args.join(" "));
        self.calls
            .lock()
            .unwrap()
            .push(format!("{}{line}", if write { "write: " } else { "" }));
        if self.missing {
            return Err(ExecutionError::Disabled(format!("{executable} not found")));
        }
        if let Some(error) = &self.failure {
            return Err(error.clone());
        }
        match (executable, args[0].as_str()) {
            ("podman", "ps") if *self.removed.lock().unwrap() => Ok(done("[]", 0)),
            ("podman", "ps") => Ok(self.podman.clone().unwrap_or_else(|| done(PODMAN, 0))),
            ("toolbox", "--version") => Ok(done("toolbox version 0.3\n", 0)),
            ("distrobox", "version") => Ok(done("distrobox: 1.8.2.5\n", 0)),
            ("distrobox", "list") => Ok(done(
                &self.list.lock().unwrap(),
                if self.list_fails { 1 } else { 0 },
            )),
            ("distrobox", "upgrade") => {
                if let Some(list) = self.after_upgrade {
                    *self.list.lock().unwrap() = list.into();
                }
                let output = if self.silent {
                    ""
                } else {
                    "OK: 26166 distinct packages available\nOK: 537 MiB in 376 packages\n"
                };
                if self.cancel_on_write {
                    cancel.cancel();
                }
                Ok(Completion {
                    cancellation_deferred: self.cancel_on_write,
                    ..done(output, 0)
                })
            }
            (_, "rm") => {
                assert!(write);
                if let Some(error) = &self.rm_failure {
                    return Err(error.clone());
                }
                if !self.rm_keeps {
                    *self.removed.lock().unwrap() = true;
                    let mut list = self.list.lock().unwrap();
                    *list = list
                        .lines()
                        .filter(|line| !line.contains(&format!("| {} ", args[2])))
                        .map(|line| format!("{line}\n"))
                        .collect();
                }
                Ok(done("Removing container...\n", 0))
            }
            ("toolbox", "run") if args[3] == "sh" => {
                if self.cancel_after_probe {
                    cancel.cancel();
                }
                if let Some(failure) = &self.probe_failure {
                    return Err(failure.clone());
                }
                match self.manager {
                    Some(manager) => Ok(done(&format!("{manager}\n"), 0)),
                    None => Err(ExecutionError::Failed(done("", 3))),
                }
            }
            ("toolbox", "run") if self.password => {
                let mut result = done("", 1);
                result.stderr =
                    b"sudo: no password was provided\nsudo: a password is required\n".to_vec();
                Err(ExecutionError::Failed(result))
            }
            _ if self.run_failure.is_some() => Err(self.run_failure.clone().unwrap()),
            _ => {
                assert_eq!(
                    line.split_whitespace().take(2).collect::<Vec<_>>(),
                    ["toolbox", "run"]
                );
                if self.cancel_on_write {
                    cancel.cancel();
                }
                Ok(Completion {
                    cancellation_deferred: self.cancel_on_write,
                    ..done("\u{1b}[32mComplete!\u{1b}[0m\n", 0)
                })
            }
        }
    }
}
fn ignore(_: Progress) {}
fn fake() -> Fake {
    Fake {
        list: Arc::new(Mutex::new(DISTROBOX_LIST.into())),
        manager: Some("dnf"),
        ..Fake::default()
    }
}
fn names(rows: &[Package]) -> Vec<&str> {
    rows.iter().map(|r| r.id.name.as_str()).collect()
}

#[test]
fn each_container_is_listed_by_the_tool_that_made_it() {
    let cancel = Cancellation::default();
    let toolbox = DevContainers::toolbox(fake()).installed(&cancel).unwrap();
    // Distrobox containers never appear as Toolbx ones, even with the
    // Toolbx label from their image; unlabelled and invalid ones are skipped.
    assert_eq!(names(&toolbox), vec!["fedora-toolbox-43"]);
    let row = &toolbox[0];
    assert_eq!(row.id.backend, "toolbox");
    assert_eq!(row.installed_version.as_deref(), Some("43"));
    assert_eq!(row.update, UpdateAvailability::Unknown);
    assert_eq!(row.summary, "fedora-toolbox:43 · running");
    assert_eq!(row.homepages, ["https://containertoolbx.org/"]);
    let distrobox = DevContainers::distrobox(fake()).installed(&cancel).unwrap();
    assert_eq!(names(&distrobox), vec!["alpine-box", "dbx-fedora"]);
    assert_eq!(distrobox[0].installed_version.as_deref(), Some("3.22"));
    assert_eq!(distrobox[0].summary, "alpine:3.22 · running");
    assert_eq!(distrobox[1].summary, "fedora-toolbox:43 · stopped");
    assert_eq!(distrobox[0].homepages, ["https://distrobox.it/"]);
}

#[test]
fn container_inventory_requires_each_identity_and_uses_only_readable_image_versions() {
    use serde_json::{json, Value};
    let fixture: Vec<Value> = serde_json::from_str(PODMAN).expect("read a Podman reply");
    let template = &fixture[0];
    let cancel = Cancellation::default();
    let inventory = |container: Value| {
        DevContainers::toolbox(Fake {
            podman: Some(done(&json!([container]).to_string(), 0)),
            ..fake()
        })
        .installed(&cancel)
        .expect("list fixture containers")
    };

    for (key, invalid) in [("Id", json!("bad id")), ("Names", json!(["--option"]))] {
        let mut altered = template.clone();
        altered[key] = invalid;
        assert!(inventory(altered).is_empty(), "invalid {key}");
    }

    let at_limit = "v".repeat(64);
    for (label, shown) in [
        (String::new(), "43"),
        ("raw 4.1".into(), "43"),
        ("v".repeat(65), "43"),
        (at_limit.clone(), at_limit.as_str()),
    ] {
        let mut altered = template.clone();
        altered["Labels"]["org.opencontainers.image.version"] = json!(label);
        let rows = inventory(altered);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].installed_version.as_deref(), Some(shown));
    }
}

#[test]
fn distrobox_list_parsing_tolerates_colors_and_long_status() {
    let colored = "ID           | NAME                 | STATUS             | IMAGE\n\
\u{1b}[32m551e7da831c7 | alpine-box           | Up 2 minutes       | docker.io/library/alpine:3.22 \u{1b}[0m\n\
\u{1b}[33m2fa79b20b732 | very-long-container-name-here | Exited (1) 1 second ago | docker.io/library/ubuntu:26.04\u{1b}[0m\n\
garbage line\n\
nothexnothex | bad | Up | x\n\
551e7da831c7 | bad name | Up | x\n";
    let found = parse_distrobox_list(colored);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].id, "551e7da831c7");
    assert!(found[0].running);
    assert_eq!(found[1].name, "very-long-container-name-here");
    assert_eq!(found[1].status, "Exited (1) 1 second ago");
    assert!(!found[1].running);
    assert_eq!(parse_distrobox_list(""), vec![]);
}

#[test]
fn helpers() {
    assert_eq!(
        image_tag("registry.fedoraproject.org/fedora-toolbox:43"),
        "43"
    );
    assert_eq!(image_tag("localhost:5000/tools"), "latest");
    assert_eq!(image_tag("localhost:5000/tools:"), "latest");
    assert_eq!(image_tag("quay.io/toolbx/ubuntu-toolbox:24.04"), "24.04");
    assert_eq!(
        image_tag("docker.io/library/ubuntu@sha256:0123456789abcdef0123"),
        "sha256:0123456789ab"
    );
    assert_eq!(utc_date(0), "1970-01-01");
    assert_eq!(utc_date(-2_203_891_200), "1900-03-01");
    assert_eq!(utc_date(920_246_400), "1999-03-01");
    assert_eq!(utc_date(1_790_569_975), "2026-09-28");
    assert_eq!(utc_date(951_782_400), "2000-02-29");
    assert!(valid_name("fedora-toolbox-43"));
    assert!(!valid_name("-n"));
    assert!(!valid_name("a b"));
    assert!(!valid_name(""));
    assert_eq!(parse_podman(b"null").unwrap().len(), 0);
    assert_eq!(parse_podman(b"[]").unwrap().len(), 0);
}

#[test]
fn exports_are_matched_to_their_container_exactly() {
    // Written by distrobox-export 1.8.2.5.
    let binary = "#!/bin/sh\n# distrobox_binary\n# name: alpine-box\nif [ -z \"${CONTAINER_ID}\" ]; then\n\texec \"/usr/bin/distrobox-enter\"  -n alpine-box  --  '/bin/busybox'  \"$@\"\nfi\n";
    assert!(exported_binary(binary, "alpine-box"));
    assert!(!exported_binary(binary, "alpine"));
    assert!(!exported_binary(
        "#!/bin/sh\n# name: alpine-box\n",
        "alpine-box"
    ));
    let app = "[Desktop Entry]\nType=Application\nName=Hello Tool (on alpine-box)\nExec=/usr/bin/distrobox-enter  -n alpine-box  --   hello-tool  %U\n";
    assert_eq!(
        exported_application(app, "alpine-box").as_deref(),
        Some("Hello Tool")
    );
    assert_eq!(exported_application(app, "alpine"), None);
    // The container's own launcher is not an export.
    let launcher = "[Desktop Entry]\nName=Alpine-box\nExec=/usr/bin/distrobox enter  alpine-box\n\n[Desktop Action Remove]\nExec=/usr/bin/distrobox rm  alpine-box\n";
    assert_eq!(exported_application(launcher, "alpine-box"), None);

    let home = std::env::temp_dir().join(format!("pkgdeck-dbx-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let apps = home.join(".local/share/applications");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::create_dir_all(home.join(".local/bin")).unwrap();
    std::fs::write(home.join(".local/bin/busybox"), binary).unwrap();
    let mut bounded = binary.as_bytes().to_vec();
    bounded.resize(64 * 1024, b' ');
    std::fs::write(home.join(".local/bin/boundary"), &bounded).expect("write a 64 KiB export");
    bounded.push(b' ');
    std::fs::write(home.join(".local/bin/oversized"), bounded).expect("write an oversized export");
    std::fs::write(home.join(".local/bin/other"), "#!/bin/sh\nexec true\n").unwrap();
    std::fs::write(apps.join("alpine-box-hello-tool.desktop"), app).unwrap();
    std::fs::write(apps.join("alpine-box-not-a-launcher.txt"), app).expect("write a text fixture");
    std::fs::write(apps.join("unrelated.desktop"), app).expect("write an unrelated launcher");
    std::fs::write(apps.join("alpine-box.desktop"), launcher).unwrap();
    let icon = home.join("alpine.png");
    std::fs::write(&icon, b"png").unwrap();
    std::fs::write(
        apps.join("dbx-fedora.desktop"),
        format!(
            "[Desktop Entry]\nExec=/usr/bin/distrobox enter  dbx-fedora\nIcon={}\n",
            icon.display()
        ),
    )
    .unwrap();
    let mut backend = DevContainers::distrobox(Fake {
        home: Some(home.clone()),
        ..fake()
    });
    assert_eq!(
        backend.exports("alpine-box"),
        Exports {
            binaries: vec!["boundary".into(), "busybox".into()],
            applications: vec!["Hello Tool".into()],
        }
    );
    assert_eq!(backend.exports("dbx-fedora"), Exports::default());
    assert_eq!(backend.launcher_icon("dbx-fedora"), Some(icon.clone()));
    assert_eq!(backend.launcher_icon("alpine-box"), None);
    // XDG_DATA_HOME wins when it is absolute; a relative one is ignored.
    let data_home = |path: PathBuf, home: Option<PathBuf>| {
        DevContainers::distrobox(Fake {
            data_home: Some(path),
            home,
            ..fake()
        })
        .launcher_icon("dbx-fedora")
    };
    assert_eq!(
        data_home(home.join(".local/share"), None),
        Some(icon.clone())
    );
    assert_eq!(
        data_home("relative".into(), Some(home.clone())),
        Some(icon.clone())
    );
    for (command, icon, shown) in [
        ("distrobox enter dbx-fedora", icon.clone(), true),
        ("terminal enter dbx-fedora", icon.clone(), false),
        ("distrobox rm dbx-fedora", icon.clone(), false),
        ("distrobox enter other", icon.clone(), false),
        ("distrobox enter dbx-fedora", "relative.png".into(), false),
        (
            "distrobox enter dbx-fedora",
            home.join("missing.png"),
            false,
        ),
    ] {
        std::fs::write(
            apps.join("dbx-fedora.desktop"),
            format!("[Desktop Entry]\nExec={command}\nIcon={}\n", icon.display()),
        )
        .expect("write a launcher fixture");
        let rows = backend
            .installed(&Cancellation::default())
            .expect("list containers");
        let row = rows
            .iter()
            .find(|row| row.id.name == "dbx-fedora")
            .expect("find the container");
        assert_eq!(row.icon.as_ref(), shown.then_some(&icon), "{command}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn details_show_image_created_and_exports() {
    let cancel = Cancellation::default();
    let mut toolbox = DevContainers::toolbox(fake());
    let row = toolbox.installed(&cancel).unwrap().remove(0);
    let details = toolbox.details(&row.id, &cancel).unwrap();
    assert!(details
        .description
        .starts_with("Made from registry.fedoraproject.org/fedora-toolbox:43 (image version 43) on 2026-09-28. Container 1b418630ab8e, status: Up 3 minutes."), "{}", details.description);
    assert!(details
        .description
        .contains("toolbox enter fedora-toolbox-43"));
    // Distrobox rows borrow the creation time from Podman when the ids match.
    let fake = fake();
    let mut distrobox = DevContainers::distrobox(fake.clone());
    let rows = distrobox.installed(&cancel).unwrap();
    let dbx = distrobox.details(&rows[1].id, &cancel).unwrap();
    assert!(
        dbx.description.contains(" on 2026-09-28."),
        "{}",
        dbx.description
    );
    assert!(dbx.description.contains("(image version 43)"));
    assert!(dbx.description.contains("distrobox upgrade"));
    // alpine-box's Podman id doesn't match the listed one, so nothing is borrowed.
    let alpine = distrobox.details(&rows[0].id, &cancel).unwrap();
    assert!(alpine
        .description
        .starts_with("Made from docker.io/library/alpine:3.22. Container 551e7da831c7"));
    let mut absent = rows[0].id.clone();
    absent.name = "nope".into();
    assert!(matches!(
        distrobox.details(&absent, &cancel),
        Err(EngineError::NotFound)
    ));
}

#[test]
fn distrobox_upgrade_runs_and_verifies() {
    let fake = fake();
    let mut distrobox = DevContainers::distrobox(fake.clone());
    let cancel = Cancellation::default();
    let rows = distrobox.installed(&cancel).unwrap();
    let mut messages = vec![];
    distrobox
        .execute(&Operation::Upgrade(rows[0].id.clone()), &cancel, &mut |p| {
            messages.push(p)
        })
        .unwrap();
    assert!(fake
        .calls
        .lock()
        .unwrap()
        .contains(&"write: distrobox upgrade alpine-box".into()));
    assert_eq!(
        messages.last(),
        Some(&Progress::Message("OK: 537 MiB in 376 packages".into()))
    );
    // A different container cannot prove the update succeeded even if
    // it reused the name or one row has the same ID with a new name.
    for changed in [
        "",
        "deadbeef1234 | dbx-fedora | Created | fedora:43\n",
        "d03cf38f6ad7 | renamed | Created | fedora:43\n",
    ] {
        let mut backend = DevContainers::distrobox(Fake {
            after_upgrade: Some(changed),
            ..self::fake()
        });
        let error = backend
            .execute(
                &Operation::Upgrade(rows[1].id.clone()),
                &cancel,
                &mut |_| {},
            )
            .expect_err("a replacement must not confirm the update");
        assert!(error.to_string().contains("no longer listed"), "{error}");
    }
    let deferred = Cancellation::default();
    let outcome = DevContainers::distrobox(Fake {
        cancel_on_write: true,
        ..self::fake()
    })
    .execute(
        &Operation::Upgrade(rows[0].id.clone()),
        &deferred,
        &mut |_| {},
    )
    .expect("verify the update that finished past cancellation");
    assert!(deferred.requested());
    assert!(outcome.cancellation_deferred);
    // Without output, nothing is repeated after the step itself.
    let mut messages = vec![];
    DevContainers::distrobox(Fake {
        silent: true,
        ..self::fake()
    })
    .execute(&Operation::Upgrade(rows[0].id.clone()), &cancel, &mut |p| {
        messages.push(p)
    })
    .unwrap();
    assert_eq!(
        messages,
        [Progress::Message(
            "Updating the packages in alpine-box with distrobox upgrade…".into()
        )]
    );
}

#[test]
fn toolbox_upgrade_uses_the_container_package_manager() {
    let cancel = Cancellation::default();
    for (manager, expected) in [
        ("dnf", vec!["sudo -S dnf -y upgrade --refresh"]),
        (
            "apt-get",
            vec![
                "sudo -S env DEBIAN_FRONTEND=noninteractive apt-get update",
                "sudo -S env DEBIAN_FRONTEND=noninteractive apt-get -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold upgrade",
            ],
        ),
        ("pacman", vec!["sudo -S pacman -Syu --noconfirm"]),
        ("zypper", vec!["sudo -S zypper --non-interactive update"]),
        ("apk", vec!["sudo -S apk upgrade --update-cache"]),
        ("xbps-install", vec!["sudo -S xbps-install -Suy"]),
    ] {
        let fake = Fake {
            manager: Some(manager),
            ..fake()
        };
        let mut toolbox = DevContainers::toolbox(fake.clone());
        let row = toolbox.installed(&cancel).unwrap().remove(0);
        toolbox
            .execute(&Operation::Upgrade(row.id), &cancel, &mut |_| {})
            .unwrap();
        let writes: Vec<String> = fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| {
                c.strip_prefix("write: toolbox run --container fedora-toolbox-43 ")
                    .map(Into::into)
            })
            .collect();
        assert_eq!(writes, expected, "{manager}");
    }
}

#[test]
fn toolbox_upgrade_refuses_unknown_managers_and_password_prompts() {
    let cancel = Cancellation::default();
    let fake = Fake {
        manager: None,
        ..fake()
    };
    let mut toolbox = DevContainers::toolbox(fake.clone());
    let row = toolbox.installed(&cancel).unwrap().remove(0);
    let error = toolbox
        .execute(&Operation::Upgrade(row.id.clone()), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(error.to_string().contains("no package manager"), "{error}");
    assert!(!fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c.starts_with("write:")));
    let failure = ExecutionError::Failed(done("toolbox could not enter the container\n", 126));
    let mut failed_probe = DevContainers::toolbox(Fake {
        probe_failure: Some(failure.clone()),
        ..self::fake()
    });
    assert_eq!(
        failed_probe.execute(&Operation::Upgrade(row.id.clone()), &cancel, &mut |_| {}),
        Err(EngineError::Execution(failure))
    );
    let mut toolbox = DevContainers::toolbox(Fake {
        password: true,
        ..super::tests::fake()
    });
    let error = toolbox
        .execute(&Operation::Upgrade(row.id), &cancel, &mut |_| {})
        .unwrap_err();
    assert!(error.to_string().contains("asks for a password"), "{error}");
}

#[test]
fn nothing_but_upgrades_and_removals_and_nothing_foreign_or_cancelled_runs() {
    let fake = fake();
    let mut distrobox = DevContainers::distrobox(fake.clone());
    assert!(!distrobox.capabilities().contains(&Capability::Install));
    assert!(distrobox.capabilities().contains(&Capability::Remove));
    let cancel = Cancellation::default();
    let row = distrobox.installed(&cancel).unwrap().remove(0);
    for operation in [
        Operation::Install(row.id.clone()),
        Operation::UpgradeAll {
            backend: "distrobox".into(),
        },
        Operation::Refresh {
            backend: "distrobox".into(),
        },
    ] {
        assert!(matches!(
            distrobox.execute(&operation, &cancel, &mut |_| {}),
            Err(EngineError::Unsupported { .. })
        ));
    }
    for operation in [Operation::Upgrade, Operation::Remove] {
        let mut foreign = row.id.clone();
        foreign.backend = "toolbox".into();
        assert!(distrobox
            .execute(&operation(foreign), &cancel, &mut |_| {})
            .unwrap_err()
            .to_string()
            .contains("foreign or invalid container"));
        // `--all` would remove every container.
        let mut option = row.id.clone();
        option.name = "--all".into();
        assert!(distrobox
            .execute(&operation(option), &cancel, &mut |_| {})
            .unwrap_err()
            .to_string()
            .contains("foreign or invalid container"));
        let mut absent = row.id.clone();
        absent.name = "missing-box".into();
        // `distrobox upgrade` offers to create a missing container, so it
        // must never run for one.
        assert!(matches!(
            distrobox.execute(&operation(absent), &cancel, &mut |_| {}),
            Err(EngineError::NotFound)
        ));
        let cancelled = Cancellation::default();
        cancelled.cancel();
        assert!(matches!(
            distrobox.execute(&operation(row.id.clone()), &cancelled, &mut |_| {}),
            Err(EngineError::Cancelled)
        ));
    }
    assert!(!fake
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c.starts_with("write:")));
}

#[test]
fn search_and_lookup_find_existing_containers_only() {
    let cancel = Cancellation::default();
    let mut distrobox = DevContainers::distrobox(fake());
    assert_eq!(
        names(&distrobox.search("BOX", &cancel).unwrap()),
        vec!["alpine-box"]
    );
    assert_eq!(
        names(&distrobox.lookup("dbx-fedora", &cancel).unwrap()),
        vec!["dbx-fedora"]
    );
    assert!(distrobox.lookup("dbx", &cancel).unwrap().is_empty());
    assert!(distrobox.lookup("-n", &cancel).unwrap().is_empty());
    assert!(distrobox.may_have("alpine-box"));
    assert!(!distrobox.may_have("bad name"));
}

#[test]
fn availability_follows_the_tool() {
    let cancel = Cancellation::default();
    let gone = || Fake {
        missing: true,
        ..fake()
    };
    let on = |linux: bool| {
        (
            DevContainers::toolbox(fake()).detect_on(linux, &cancel),
            DevContainers::distrobox(fake()).detect_on(linux, &cancel),
            DevContainers::distrobox(gone()).detect_on(linux, &cancel),
        )
    };
    assert_eq!(
        on(true),
        (
            Ok(Availability::Available),
            Ok(Availability::Available),
            Ok(Availability::Unavailable("distrobox not found".into()))
        )
    );
    // Each tool names itself. Off Linux neither one is probed.
    let off = Ok(Availability::Unavailable(
        "Distrobox containers run on Linux".into(),
    ));
    assert_eq!(
        on(false),
        (
            Ok(Availability::Unavailable(
                "Toolbx containers run on Linux".into()
            )),
            off.clone(),
            off
        )
    );
    // The backend asks for the system it runs on.
    let here = cfg!(target_os = "linux");
    assert_eq!(
        (
            DevContainers::toolbox(fake()).detect(&cancel),
            DevContainers::distrobox(fake()).detect(&cancel),
            DevContainers::distrobox(gone()).detect(&cancel),
        ),
        on(here)
    );
}

fn sudo_failure(stderr: &str) -> ExecutionError {
    let mut result = done("", 1);
    result.stderr = stderr.as_bytes().to_vec();
    ExecutionError::Failed(result)
}

#[test]
fn toolbox_sudo_refusals_are_told_apart_from_other_failures() {
    let cancel = Cancellation::default();
    let row = DevContainers::toolbox(fake())
        .installed(&cancel)
        .unwrap()
        .remove(0);
    for stderr in [
        "sudo: no password was provided\n",
        "sudo: 1 incorrect password attempt\n",
    ] {
        let mut toolbox = DevContainers::toolbox(Fake {
            run_failure: Some(sudo_failure(stderr)),
            ..fake()
        });
        let error = toolbox
            .execute(&Operation::Upgrade(row.id.clone()), &cancel, &mut ignore)
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("toolbox enter fedora-toolbox-43"),
            "{error}"
        );
    }
    for failure in [
        sudo_failure("sudo: unknown user dev\n"),
        ExecutionError::Io("toolbox crashed".into()),
    ] {
        let mut toolbox = DevContainers::toolbox(Fake {
            run_failure: Some(failure.clone()),
            ..fake()
        });
        assert_eq!(
            toolbox.execute(&Operation::Upgrade(row.id.clone()), &cancel, &mut ignore),
            Err(EngineError::Execution(failure))
        );
    }
}

#[test]
fn toolbox_cancellation_stops_before_the_next_step() {
    let row = DevContainers::toolbox(fake())
        .installed(&Cancellation::default())
        .unwrap()
        .remove(0);
    // Cancelled while looking for the manager: nothing is written.
    let probe = Fake {
        cancel_after_probe: true,
        ..fake()
    };
    let mut toolbox = DevContainers::toolbox(probe.clone());
    assert_eq!(
        toolbox.execute(
            &Operation::Upgrade(row.id.clone()),
            &Cancellation::default(),
            &mut ignore
        ),
        Err(EngineError::Cancelled)
    );
    assert!(!probe
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c.starts_with("write:")));
    // Cancelled during apt-get update: the upgrade step never starts, and
    // the finished step is reported as deferred.
    let apt = Fake {
        manager: Some("apt-get"),
        cancel_on_write: true,
        ..fake()
    };
    let mut toolbox = DevContainers::toolbox(apt.clone());
    let mut messages = vec![];
    let outcome = toolbox
        .execute(
            &Operation::Upgrade(row.id),
            &Cancellation::default(),
            &mut |progress| messages.push(progress),
        )
        .unwrap();
    assert!(outcome.cancellation_deferred);
    let writes = apt
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| c.starts_with("write:"))
        .count();
    assert_eq!(writes, 1);
    assert_eq!(
        messages.last(),
        Some(&Progress::Message("Complete!".into()))
    );
}

#[test]
fn failed_listings_are_errors_not_empty_lists() {
    let cancel = Cancellation::default();
    let mut toolbox = DevContainers::toolbox(Fake {
        podman: Some(done("", 125)),
        ..fake()
    });
    assert!(matches!(
        toolbox.installed(&cancel),
        Err(EngineError::Execution(ExecutionError::Failed(result))) if result.code == Some(125)
    ));
    let mut distrobox = DevContainers::distrobox(Fake {
        list_fails: true,
        ..fake()
    });
    assert!(matches!(
        distrobox.installed(&cancel),
        Err(EngineError::Execution(ExecutionError::Failed(result))) if result.code == Some(1)
    ));
    let failure = ExecutionError::Io("permission denied".into());
    let mut broken = DevContainers::toolbox(Fake {
        failure: Some(failure.clone()),
        ..fake()
    });
    assert_eq!(
        broken.detect_on(true, &cancel),
        Err(EngineError::Execution(failure))
    );
    assert_eq!(
        broken.detect_on(false, &cancel),
        Ok(Availability::Unavailable(
            "Toolbx containers run on Linux".into()
        ))
    );
}

#[test]
fn a_container_without_a_status_shows_its_state() {
    let podman = r#"[{"Id":"1b418630ab8e0776","Image":"registry.fedoraproject.org/fedora-toolbox:43",
            "Labels":{"com.github.containers.toolbox":"true"},"Names":["plain"],"State":"exited","Status":""}]"#;
    let mut toolbox = DevContainers::toolbox(Fake {
        podman: Some(done(podman, 0)),
        ..fake()
    });
    let cancel = Cancellation::default();
    let row = toolbox.installed(&cancel).unwrap().remove(0);
    let details = toolbox.details(&row.id, &cancel).unwrap();
    assert!(
        details
            .description
            .contains("Container 1b418630ab8e, status: exited."),
        "{}",
        details.description
    );
}

#[test]
fn plain_drops_escape_sequences_only() {
    assert_eq!(plain("\u{1b}[1;32mok\u{1b}[0m done"), "ok done");
    // A lone escape swallows the character after it and nothing more.
    assert_eq!(plain("a\u{1b}Xb"), "ab");
    assert_eq!(plain("tail\u{1b}"), "tail");
}

#[test]
fn distrobox_details_name_host_exports() {
    let home = std::env::temp_dir().join(format!("pkgdeck-dbx-details-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let bin = home.join(".local/bin");
    let apps = home.join(".local/share/applications");
    std::fs::create_dir_all(bin.join("not-a-script")).unwrap();
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(
        bin.join("busybox"),
        "#!/bin/sh\n# distrobox_binary\n# name: alpine-box\n",
    )
    .unwrap();
    // Oversized files are never read, even when they look like exports.
    let mut large = "#!/bin/sh\n# distrobox_binary\n# name: alpine-box\n".to_string();
    large.push_str(&"#".repeat(64 * 1024));
    std::fs::write(bin.join("huge"), large).unwrap();
    std::fs::write(
        apps.join("alpine-box-hello.desktop"),
        "[Desktop Entry]\nName=Hello (on alpine-box)\nExec=/usr/bin/distrobox-enter -n alpine-box -- hello\n",
    )
    .unwrap();
    let mut distrobox = DevContainers::distrobox(Fake {
        home: Some(home.clone()),
        ..fake()
    });
    let cancel = Cancellation::default();
    let row = distrobox.installed(&cancel).unwrap().remove(0);
    let details = distrobox.details(&row.id, &cancel).unwrap();
    assert!(
        details.description.contains(
            "Exported to the host: applications Hello; commands busybox in ~/.local/bin."
        ),
        "{}",
        details.description
    );
    std::fs::remove_file(apps.join("alpine-box-hello.desktop")).unwrap();
    let details = distrobox.details(&row.id, &cancel).unwrap();
    assert!(details
        .description
        .contains("Exported to the host: commands busybox in ~/.local/bin."));
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn removing_a_container_runs_the_tool_and_is_verified() {
    let cancel = Cancellation::default();
    for (kind, name, expected) in [
        (
            Kind::Toolbox,
            "fedora-toolbox-43",
            "write: toolbox rm --force fedora-toolbox-43",
        ),
        (
            Kind::Distrobox,
            "alpine-box",
            "write: distrobox rm --force alpine-box",
        ),
    ] {
        let fake = fake();
        let mut backend = DevContainers {
            transport: fake.clone(),
            kind,
        };
        let row = backend
            .installed(&cancel)
            .unwrap()
            .into_iter()
            .find(|row| row.id.name == name)
            .unwrap();
        let details = backend.details(&row.id, &cancel).unwrap();
        assert!(
            details.description.contains(&format!(
                "Removing runs `{} rm --force`, which deletes the container and everything installed in it",
                kind.id()
            )),
            "{}",
            details.description
        );
        assert_eq!(
            details.description.contains("what it exported to the host"),
            kind == Kind::Distrobox
        );
        let mut messages = vec![];
        backend
            .execute(&Operation::Remove(row.id.clone()), &cancel, &mut |p| {
                messages.push(p)
            })
            .unwrap();
        assert!(fake.calls.lock().unwrap().contains(&expected.into()));
        assert_eq!(
            messages,
            [Progress::Message(format!(
                "Removing the container {name} and everything installed in it with {} rm…",
                kind.id()
            ))]
        );
        assert!(!names(&backend.installed(&cancel).unwrap()).contains(&name));
        // Only that container went; the other Distrobox one stays.
        if kind == Kind::Distrobox {
            assert_eq!(names(&backend.installed(&cancel).unwrap()), ["dbx-fedora"]);
        }
    }
}

#[test]
fn failed_or_unverified_container_removals_are_errors() {
    let cancel = Cancellation::default();
    let row = DevContainers::toolbox(fake())
        .installed(&cancel)
        .unwrap()
        .remove(0);
    let failure = ExecutionError::Failed(done("", 1));
    let mut toolbox = DevContainers::toolbox(Fake {
        rm_failure: Some(failure.clone()),
        ..fake()
    });
    assert_eq!(
        toolbox.execute(&Operation::Remove(row.id.clone()), &cancel, &mut ignore),
        Err(EngineError::Execution(failure))
    );
    let mut toolbox = DevContainers::toolbox(Fake {
        rm_keeps: true,
        ..fake()
    });
    let error = toolbox
        .execute(&Operation::Remove(row.id), &cancel, &mut ignore)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("toolbox rm finished, but the container fedora-toolbox-43 is still there"),
        "{error}"
    );
}
